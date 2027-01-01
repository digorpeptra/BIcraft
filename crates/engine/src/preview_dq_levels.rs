//! Distinct counts a DirectQuery source computes for each cell of a visual (G10, BIcraft's own design, `preview_dq_agg.rs` and
//! docs/formats/model-objects.md "Distinct counts at the source").
//!
//! Role: count column value (direct-query)
//!
//! A distinct count does not add up: from the groups, `DISTINCTCOUNT(Sales[Client])` by category needs a group for each category and
//! client. The source counts the clients itself, one statement for the rows of the visual and one for each level of its totals
//! ([`levels`]): as many values as cells come back, whatever the number of clients.
//!
//! The groups are then the visual's own, with the number of rows of each; the counts of a level stand on the first group of
//! each of its cells, in hidden columns, beside the sum of the marks of that cell's groups ([`attach`]): each group has a mark, a
//! number drawn from its place. Over the copy of the model the measure becomes: of the levels whose count stands once here
//! and whose marks add up to those here, the count ([`Grouped::counts`]). Two different sets of groups do not add up to the
//! same (one chance in a thousand million where they hold the same first group), so a count is not given for other
//! rows than those it was computed of, whatever filters a cell has: a cell that no level is of is an error, and the visual is
//! answered as it was before. The number of rows would not tell: a year and the same days moved by one have as many
//! where each day has as many.
//!
//! The total of a table of several years reads, for last year's clients, the days of those years a year before, which is no cell
//! of the visual: a level is kept to such days ([`Within`]).

use bicraft_model::NameCase;
use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};

use super::super::super::filters::{Applied, CmpOp, Cond, Item, Operand, Val};
use super::super::super::general;
use super::super::super::plan;
use super::super::super::store::{ColData, LiteralTable, model_table};
use super::super::super::wider;
use super::super::{
    Fetched, Meta, Pushed, Shape, cache, conjuncts, key_of, m_text, run, runs_whole, single_column,
};
use super::{
    Func, Grouped, Joining, combinations, counted, data_column, dax_ref, dim_col, dim_key, factor, having,
    items, joined_query, joined_slowly, others, whole,
};
use crate::Session;

/// Fewest values of a column for which its distinct counts are asked of the source (fewer in the tests that ask for it).
const MANY: usize = 10_000;
/// Most statements the counts of one visual take.
const MOST: usize = 12;

/// What reads a distinct count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    /// A leaf of the visual's measures, by its place.
    Leaf(usize),
    /// A field of the visual, its own "Count (Distinct)", by its place.
    Field(usize),
}

/// What the source counts for each cell: the different combinations of some columns.
#[derive(Debug, Clone)]
pub(super) struct Asked<'m> {
    pub read: Reads,
    pub columns: Vec<&'m Column>,
    /// Of the rows with a value of this column only.
    pub valued: Option<&'m Column>,
    /// The hidden column whose sum is divided by the count.
    pub mean: Option<String>,
}

impl<'m> Asked<'m> {
    /// The different values of `c`, which `read` shows.
    pub(super) fn of(read: Reads, c: &'m Column) -> Self {
        Self {
            read,
            columns: vec![c],
            valued: None,
            mean: None,
        }
    }
}

/// The days a level is kept to, the first and the last of them, of a column of dates of a dimension.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Within {
    table: String,
    /// The column at the source, and as the grouped query names it.
    source: String,
    key: String,
    days: (i64, i64),
}

/// The cells of a visual that have a value for each combination of some of its columns.
#[derive(Debug)]
pub(super) struct Level {
    /// The columns, as the grouped query names them.
    pub keys: Vec<String>,
    pub within: Option<Within>,
    /// The hidden columns: the marks of each cell, and the count of each of [`Grouped::distinct`].
    pub rows: String,
    pub counts: Vec<String>,
}

/// The sets of columns the cells of `v` are computed by: its own, those of its totals, and that of a chart's line, number or
/// columns without its legend (`preview_wider.rs`).
fn levels<'v>(s: &Session, v: &'v Visual) -> Vec<Vec<(&'v str, &'v str)>> {
    let columns = |keep: &dyn Fn(&str) -> bool| -> Vec<(&'v str, &'v str)> {
        let of = v.fields.iter().filter(|f| keep(&f.role));
        of.filter_map(|f| match &f.field {
            FieldRef::Column { table, column } => Some((table.as_str(), column.as_str())),
            _ => None,
        })
        .collect()
    };
    let every = columns(&|_| true);
    let mut out = vec![every.clone()];
    match v.visual_type.as_deref() {
        Some("pivotTable") => {
            let (rows, across) = (columns(&|r| r != "Columns"), columns(&|r| r == "Columns"));
            for i in 0..=rows.len() {
                for j in 0..=across.len() {
                    let of = rows.iter().take(i).chain(across.iter().take(j));
                    out.push(of.copied().collect());
                }
            }
        }
        Some("tableEx") => out.push(Vec::new()),
        _ => out.extend(wider::columns_of(s, v)),
    }
    let mut seen: Vec<Vec<(&str, &str)>> = Vec::new();
    for l in out {
        if !seen.contains(&l) {
            seen.push(l);
        }
    }
    seen
}

/// Whether the distinct counts of `g` are worth asking of the source, whose values make its groups many. The key of a dimension
/// of the visual (the clients by country) makes one group for each of its values already, whatever is counted.
pub(super) fn worth(s: &Session, model: &SemanticModel, g: &Grouped<'_>) -> bool {
    let counted = &super::super::counted::values;
    let of_visual = |c: &Column| {
        let mut related = g.dims.iter().filter(|d| d.keyed && d.after.is_none());
        related.any(|d| std::ptr::eq(d.fk, c))
    };
    let many = |a: &Asked<'_>| {
        let of = a
            .columns
            .iter()
            .map(|c| counted(s, model, g.table, c).map(factor));
        of.product::<Option<f64>>().is_some_and(|n| n >= factor(MANY))
    };
    let of_visual = |a: &Asked<'_>| matches!(a.columns.as_slice(), [c] if of_visual(c));
    match s.direct_query.counted {
        true => !g.distinct.is_empty(),
        false => {
            !g.distinct.is_empty()
                && super::super::counted::large(s, model, g.table)
                && g.distinct.iter().any(|a| !of_visual(a) && many(a))
        }
    }
}

impl<'m> Grouped<'m> {
    /// The levels of `v` and the measures that read them, once it is known how each dimension is read; `None`: a column of the
    /// visual is not one of the groups', the source and the model do not tell the values counted apart alike, or the visual has too
    /// many levels.
    pub(super) fn counts(
        &mut self,
        s: &Session,
        model: &SemanticModel,
        (v, applied): (&Visual, &Applied),
        pushed: &[(&Table, Vec<Pushed>)],
    ) -> Option<()> {
        if self.dims.iter().any(|d| d.apart) {
            return None;
        }
        let t = self.table;
        if !self
            .distinct
            .iter()
            .all(|a| a.columns.iter().all(|c| having::one_spelling(s, model, t, c)))
        {
            return None;
        }
        // the groups the largest count of combinations makes: the cells of the visual by the combinations (the values of one
        // column are counted without groups where joins are slow)
        let values = |c: &Column| super::super::counted::values(s, model, t, c).map_or(1.0, factor);
        let mut groups = self.keys.iter().map(|c| values(c)).product::<f64>();
        let combined = |a: &Asked<'_>| a.columns.iter().map(|c| values(c)).product::<f64>();
        let several = self.distinct.iter().filter(|a| a.columns.len() > 1);
        groups *= several.map(combined).fold(1.0, f64::max);
        let joined = self.dims.iter().any(|d| d.keyed);
        for d in self.dims.iter().filter(|d| d.keyed && d.after.is_none()) {
            groups *= factor(combinations(d, &whole(s, model, d, pushed)?.0));
        }
        let of = super::super::counted::rows(s, model, t)?;
        if joined && joined_slowly(s, t, super::super::counted::likely(groups, factor(of)), of) {
            return None;
        }
        let rows = self.hidden(Func::Rows, None);
        let marks = dax_ref(&t.name, &marks_of(&rows));
        // a filter that is not sent keeps one value of its column in each cell, or the visual has another answer
        let mut kept: Vec<(String, &Cond)> = Vec::new();
        let plan = plan(applied);
        for it in &plan.items {
            let Item::Cond(c) = it else { return None };
            let mut found = Vec::new();
            conjuncts(c, &mut found);
            for c in found {
                let (table, column) = single_column(c)?;
                let t = model_table(model, table)?;
                if items::is_group(t) {
                    continue;
                }
                let of = data_column(t, column)?;
                let source = of.source_column.as_ref().unwrap_or(&of.name);
                let sent = pushed
                    .iter()
                    .any(|(x, p)| std::ptr::eq(*x, t) && p.iter().any(|p| p.column == *source));
                if !sent {
                    kept.push((self.name_of(table, column)?, c));
                }
            }
        }
        // (the cells of a calculation group's items are of the same rows)
        let group = |t: &str| model_table(model, t).is_some_and(items::is_group);
        let mut every = levels(s, v);
        every.iter_mut().for_each(|l| l.retain(|(t, _)| !group(t)));
        let mut levels: Vec<Vec<(&str, &str)>> = Vec::with_capacity(every.len());
        for l in every {
            if !levels.contains(&l) {
                levels.push(l);
            }
        }
        let mut asked: Vec<(Vec<String>, Option<Within>)> = Vec::new();
        for columns in &levels {
            let mut keys = self.names_of(columns)?;
            for (k, _) in &kept {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
            if !asked.iter().any(|(x, _)| *x == keys) {
                asked.push((keys, None));
            }
        }
        // the cells of several years, a year before
        for (columns, within) in self.spans(s, model, &levels, &kept, pushed) {
            let mut keys = self.names_of(columns)?;
            for (k, c) in &kept {
                let of_days = single_column(c).is_some_and(|(t, _)| t.eq_ignore_ascii_case(&within.table));
                if !of_days && !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
            asked.push((keys, Some(within)));
        }
        if !self.parts.columns.is_empty()
            && levels.len() > 1
            && kept.is_empty()
            && asked.len() == levels.len()
        {
            return None;
        }
        for (i, (keys, within)) in asked.into_iter().enumerate() {
            let counts = (0..self.distinct.len())
                .map(|k| format!("{rows}_l{i}_{k}"))
                .collect();
            self.levels.push(Level {
                keys,
                within,
                rows: format!("{rows}_l{i}"),
                counts,
            });
        }
        if self.levels.len().checked_mul(self.distinct.len())? > MOST {
            return None;
        }
        for (k, a) in self.distinct.clone().into_iter().enumerate() {
            let mut expr = "ERROR(\"bicraft\")".to_string();
            for l in self.levels.iter().rev() {
                let (n, count) = (dax_ref(&t.name, &l.rows), dax_ref(&t.name, l.counts.get(k)?));
                expr = format!("IF(COUNT({n}) = 1 && SUM({n}) = bicraft_n, SUM({count}), {expr})");
            }
            let mut expr = format!("VAR bicraft_n = SUM({marks}) RETURN IF(NOT(ISBLANK(bicraft_n)), {expr})");
            if let Some(of) = &a.mean {
                expr = format!("DIVIDE(SUM({of}), ({expr}))");
            }
            let leaf = match a.read {
                Reads::Leaf(leaf) => leaf,
                Reads::Field(field) => {
                    let name = a.columns.first().map_or("", |c| c.name.as_str());
                    self.swap(field, expr, format!("Count (Distinct) of {name}"), "int64");
                    continue;
                }
            };
            let activates = self.parts.leaves.get(leaf)?.simple.activates.as_deref();
            let expr = match activates {
                Some([(t1, c1), (t2, c2)]) => format!(
                    "CALCULATE(({expr}), USERELATIONSHIP({}, {}))",
                    dax_ref(t1, c1),
                    dax_ref(t2, c2)
                ),
                None => expr,
            };
            self.leaves.push((leaf, expr));
        }
        Some(())
    }

    /// The names the grouped query gives `columns`.
    fn names_of(&self, columns: &[(&str, &str)]) -> Option<Vec<String>> {
        let of = columns.iter().map(|(table, column)| self.name_of(table, column));
        of.collect()
    }

    /// The levels (of `levels`) with a cell of several years or none, each kept to the days that the functions of the measures
    /// move its own to, and to its own where the conditions `kept` leave some out: the days there are, when they are one run.
    fn spans<'v, 'l>(
        &self,
        s: &Session,
        model: &SemanticModel,
        levels: &'l [Vec<(&'v str, &'v str)>],
        kept: &[(String, &Cond)],
        pushed: &[(&Table, Vec<Pushed>)],
    ) -> Vec<(&'l [(&'v str, &'v str)], Within)> {
        let mut out: Vec<(&[(&str, &str)], Within)> = Vec::new();
        for shift in &self.parts.shifts {
            let (t, name) = &shift.dates;
            let conds: Vec<&Cond> = kept
                .iter()
                .map(|(_, c)| *c)
                .filter(|c| single_column(c).is_some_and(|(of, _)| of.eq_ignore_ascii_case(&t.name)))
                .collect();
            let Some((data, days)) = self.days(s, model, (t, name), &conds, pushed) else {
                continue;
            };
            let Some(key) = self.name_of(&t.name, name) else {
                continue;
            };
            let mut there: Vec<i64> = days.iter().flatten().copied().collect();
            there.sort_unstable();
            there.dedup();
            let mut runs = Vec::new();
            if let [run] = general::moved_dates(&shift.function, &there, shift.by, (12, 31)).as_slice() {
                runs.push(*run);
            }
            if let (false, Some(first), Some(last)) = (conds.is_empty(), there.first(), there.last())
                && i64::try_from(there.len()).is_ok_and(|n| last.checked_sub(*first) == n.checked_sub(1))
            {
                runs.push((*first, *last));
            }
            let source =
                data_column(t, name).map(|c| c.source_column.clone().unwrap_or_else(|| c.name.clone()));
            let Some(source) = source else { continue };
            for run in runs {
                let within = Within {
                    table: t.name.clone(),
                    source: source.clone(),
                    key: key.clone(),
                    days: run,
                };
                for l in levels {
                    let of_days = l.iter().filter(|(x, _)| x.eq_ignore_ascii_case(&t.name));
                    let columns: Vec<&str> = of_days.map(|(_, c)| *c).collect();
                    let new = !out.iter().any(|(x, w)| *x == l.as_slice() && *w == within);
                    if new && of_years(model, &data, &days, &columns) {
                        out.push((l, within.clone()));
                    }
                }
            }
        }
        out
    }

    /// The rows of the dimension `t` and the day each has in its column `name`, `None` for a row that `conds` leave out.
    fn days(
        &self,
        s: &Session,
        model: &SemanticModel,
        (t, name): (&Table, &str),
        conds: &[&Cond],
        pushed: &[(&Table, Vec<Pushed>)],
    ) -> Option<(LiteralTable, Vec<Option<i64>>)> {
        let d = self.dims.iter().find(|d| d.keyed && std::ptr::eq(d.table, t))?;
        let (data, _) = whole(s, model, d, pushed)?;
        let of = Arc::clone(data.columns.get(&name.to_lowercase())?);
        let mut days = Vec::with_capacity(data.rows);
        for r in 0..data.rows {
            let mut keeps = true;
            for c in conds {
                let (_, column) = single_column(c)?;
                let of = data.columns.get(&column.to_lowercase())?;
                keeps &= passes(c, &super::cell(of, r))?;
            }
            days.push(day(&super::cell(&of, r)).filter(|_| keeps));
        }
        Some((data, days))
    }

    /// The name the grouped query gives a column of the visual.
    fn name_of(&self, table: &str, column: &str) -> Option<String> {
        if self.table.name.same_name(table) {
            let c = self.keys.iter().find(|c| c.name.same_name(column))?;
            return Some(c.source_column.clone().unwrap_or_else(|| c.name.clone()));
        }
        let (j, d) = self
            .dims
            .iter()
            .enumerate()
            .find(|(_, d)| d.table.name.same_name(table))?;
        if d.key.name.same_name(column) {
            return Some(dim_key(d.pass, j));
        }
        let k = d.cols.iter().position(|c| c.name.same_name(column))?;
        Some(dim_col(d.pass, j, k))
    }
}

/// The day of a date, a time of the day left out.
pub(super) fn day(v: &CellValue) -> Option<i64> {
    match v {
        CellValue::DateTime(x) if x.abs() < 1e7 => Some(x.floor() as i64),
        _ => None,
    }
}

/// Whether `v`, of the one column `c` reads, passes; `None`: not told here (a condition of texts). The days it leaves are
/// only where a level is looked for: its marks tell whether it is the cell's.
fn passes(c: &Cond, v: &CellValue) -> Option<bool> {
    let number = |v: &CellValue| match v {
        CellValue::Int(n) => i32::try_from(*n).ok().map(f64::from),
        CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
        CellValue::Bool(b) => Some(f64::from(u8::from(*b))),
        CellValue::Null => Some(0.0),
        _ => None,
    };
    let value = |v: &Val| match v {
        Val::Num(x) | Val::Date(x) => Some(*x),
        Val::Whole(n) => i32::try_from(*n).ok().map(f64::from),
        Val::Bool(b) => Some(f64::from(u8::from(*b))),
        Val::Null | Val::Text(_) => None,
    };
    Some(match c {
        Cond::In { exprs, rows } if matches!(exprs.as_slice(), [Operand::Col { .. }]) => {
            let one = |of: &Vec<Val>| match (of.first(), v) {
                (Some(Val::Null), v) => *v == CellValue::Null,
                (Some(Val::Text(a)), CellValue::Text(b)) => a.to_lowercase() == b.to_lowercase(),
                (Some(a), v) => *v != CellValue::Null && value(a).is_some_and(|a| number(v) == Some(a)),
                (None, _) => false,
            };
            rows.iter().any(one)
        }
        Cond::Cmp { op, left: _, right } => {
            let (a, b) = (number(v)?, value(right)?);
            match op {
                CmpOp::Eq => a == b,
                CmpOp::Gt => a > b,
                CmpOp::Ge => a >= b,
                CmpOp::Lt => a < b,
                CmpOp::Le => a <= b,
            }
        }
        Cond::Not(c) => !passes(c, v)?,
        Cond::And(a, b) => passes(a, v)? && passes(b, v)?,
        Cond::Or(a, b) => passes(a, v)? || passes(b, v)?,
        Cond::In { .. } | Cond::Text { .. } => return None,
    })
}

/// Whether some value of `columns` (none: the only cell there is) stands on days of more than a year.
fn of_years(model: &SemanticModel, data: &LiteralTable, days: &[Option<i64>], columns: &[&str]) -> bool {
    let of: Option<Vec<&Arc<ColData>>> = columns
        .iter()
        .map(|c| data.columns.get(&c.to_lowercase()))
        .collect();
    let Some(of) = of else { return false };
    let ids = others::Ids::of(model);
    let mut cells: HashMap<Vec<Option<others::Id>>, (i64, i64)> = HashMap::new();
    for (r, day) in days.iter().enumerate() {
        let Some(day) = day else { continue };
        let key = of.iter().map(|c| ids.id(&super::cell(c, r))).collect();
        let (first, last) = cells.entry(key).or_insert((*day, *day));
        (*first, *last) = ((*first).min(*day), (*last).max(*day));
        if last.saturating_sub(*first) > 366 {
            return true;
        }
    }
    false
}

/// The hidden column of the marks of the groups, beside that of their rows.
fn marks_of(rows: &str) -> String {
    format!("{rows}_m")
}

/// The mark of the `r`-th of `rows` groups: a number drawn from its place, which a double holds the sum of.
fn mark(r: usize, rows: usize) -> Option<i64> {
    let most = (1_u64 << 53)
        .checked_div(u64::try_from(rows).ok()?.max(1))?
        .min(1 << 40);
    // (SplitMix64, of the public domain)
    let mut z = u64::try_from(r)
        .ok()?
        .wrapping_add(1)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    i64::try_from(z.checked_rem(most)?.checked_add(1)?).ok()
}

/// One count of one level: the cells' columns, then the count.
fn count(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    (level, asked): (&Level, &Asked<'_>),
    fetched: &[Column],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<Arc<Fetched>> {
    let t = g.table;
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    // the days of the level, and the rows with a value
    let mut sent: Vec<(&Table, Vec<Pushed>)> = pushed.to_vec();
    let mut also = |of: &Table, column: &str, m: String| -> Option<()> {
        let table = std::iter::once(g.table).chain(g.dims.iter().map(|d| d.table));
        let table = table.into_iter().find(|t| std::ptr::eq(*t, of))?;
        let one = Pushed {
            column: column.to_string(),
            m,
            roles: false,
        };
        match sent.iter_mut().find(|(x, _)| std::ptr::eq(*x, table)) {
            Some((_, conds)) => conds.push(one),
            None => sent.push((table, vec![one])),
        }
        Some(())
    };
    if let Some(w) = &level.within {
        let d = g.dims.iter().find(|d| d.table.name == w.table)?;
        let date = |day: i64| {
            let (y, m, d) = bicraft_locale::calendar::civil_from_serial(day);
            (1..=9999).contains(&y).then(|| format!("#date({y}, {m}, {d})"))
        };
        let (field, first, last) = (m_text(&w.source), date(w.days.0)?, date(w.days.1)?);
        also(
            d.table,
            &w.source,
            format!("[#{field}] >= {first} and [#{field}] <= {last}"),
        )?;
    }
    if let Some(c) = asked.valued {
        let name = source(c);
        also(t, &name, format!("[#{}] <> null", m_text(&name)))?;
    }
    let pushed = sent.as_slice();
    // the dimensions the level or a filter needs, and those they are joined through
    let mut needed: Vec<bool> = g
        .dims
        .iter()
        .enumerate()
        .map(|(j, d)| {
            let prefix = |k: &String| {
                *k == dim_key(d.pass, j) || (0..d.cols.len()).any(|i| *k == dim_col(d.pass, j, i))
            };
            level.keys.iter().any(prefix)
                || pushed
                    .iter()
                    .any(|(x, c)| std::ptr::eq(*x, d.table) && !c.is_empty())
        })
        .collect();
    for (j, d) in g.dims.iter().enumerate().rev() {
        if needed.get(j) == Some(&true)
            && let Some(before) = d.after.and_then(|p| needed.get_mut(p))
        {
            *before = true;
        }
    }
    let mut read: Vec<String> = Vec::new();
    for c in &asked.columns {
        let name = source(c);
        if !read.contains(&name) {
            read.push(name);
        }
    }
    let combined = read.clone();
    let own = g
        .keys
        .iter()
        .map(|c| source(c))
        .filter(|n| level.keys.contains(n));
    let related = g
        .dims
        .iter()
        .zip(&needed)
        .filter(|(d, needed)| **needed && d.via.is_none());
    for n in own.chain(related.map(|(d, _)| source(d.fk))) {
        if !read.contains(&n) {
            read.push(n);
        }
    }
    // (a condition reads its column of the table's before the columns are chosen)
    let conditions = pushed.iter().filter(|(x, _)| std::ptr::eq(*x, t));
    for p in conditions.flat_map(|(_, c)| c) {
        if !read.contains(&p.column) {
            read.push(p.column.clone());
        }
    }
    let mut only = level.keys.clone();
    only.extend(combined.into_iter().filter(|n| !level.keys.contains(n)));
    const COUNT: &str = "bicraft_dq_count";
    let keys: Vec<String> = level.keys.iter().map(|k| m_text(k)).collect();
    let group = format!(
        "{{{}}}, {{{{{}, each Table.RowCount(Table.Distinct(_))}}}}",
        keys.join(", "),
        m_text(COUNT)
    );
    let joining = Joining {
        inner: true,
        needed: Some(&needed),
        only: Some(&only),
    };
    let text = joined_query(g, &read, pushed, &group, &joining)?;
    if !runs_whole(s, model, t, &text) {
        return None;
    }
    let mut columns: Vec<Column> = level
        .keys
        .iter()
        .map(|k| {
            fetched
                .iter()
                .find(|c| c.source_column.as_ref().unwrap_or(&c.name) == k)
                .cloned()
        })
        .collect::<Option<_>>()?;
    columns.push(Column {
        name: COUNT.to_string(),
        data_type: DataType::Int64,
        source_column: Some(COUNT.to_string()),
        ..Column::default()
    });
    let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
    let key = key_of(s, t, &format!("{text}\n{names:?}"));
    let cached = cache(s).get(&key);
    if let Some(f) = cached {
        return Some(f);
    }
    let shape = Shape {
        path: "aggregate",
        ..Shape::rows(&columns)
    };
    let expr = crate::direct_query::source_query(t)?;
    let conds: Vec<Pushed> = Vec::new();
    let f = Arc::new(run(s, model, t, &expr, &text, &conds, &shape).ok()?);
    cache(s).put(key, Arc::clone(&f));
    Some(f)
}

/// The groups `f` of `g` with the counts of its levels and what was sent for them, and the hidden columns that hold them; `None`: the source does not count
/// them, or has other rows than when it made the groups.
pub(super) fn attach(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    f: &Fetched,
    fetched: &[Column],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<(Fetched, Vec<Column>)> {
    let data = &*f.data;
    let asked: Vec<(&Level, &Asked<'_>)> = g
        .levels
        .iter()
        .flat_map(|l| g.distinct.iter().map(move |a| (l, a)))
        .collect();
    let told = super::super::together(model, &asked, |one| count(s, model, g, *one, fetched, pushed));
    let mut meta = Meta {
        connectors: f.meta.connectors.clone(),
        queries: f.meta.queries.clone(),
        filters: f.meta.filters.clone(),
        ..*f.meta
    };
    for m in told.iter().flatten().map(|f| &f.meta) {
        meta.queries.extend(m.queries.iter().cloned());
        meta.rows = meta.rows.saturating_add(m.rows);
        meta.millis = meta.millis.saturating_add(m.millis);
        meta.read_at = meta.read_at.min(m.read_at);
    }
    let mut told = told.into_iter();
    let ids = others::Ids::of(model);
    let number = |c: &ColData, r: usize| counted(&super::cell(c, r)).and_then(|n| i64::try_from(n).ok());
    let marks: Vec<i64> = (0..data.rows)
        .map(|r| mark(r, data.rows))
        .collect::<Option<_>>()?;
    let mut columns = data.columns.clone();
    let mut added = Vec::new();
    let mut add = |name: &str, values: Vec<CellValue>| -> Option<()> {
        columns.insert(name.to_lowercase(), Arc::new(ColData::from_stored(values).ok()?));
        added.push(super::super::counted::number_column(name));
        Some(())
    };
    add(
        &marks_of(g.hidden_rows()?),
        marks.iter().map(|n| CellValue::Int(*n)).collect(),
    )?;
    for l in &g.levels {
        let name = |k: &String| {
            let c = fetched
                .iter()
                .find(|c| c.source_column.as_ref().unwrap_or(&c.name) == k)?;
            Some(c.name.to_lowercase())
        };
        let named: Vec<String> = l.keys.iter().map(name).collect::<Option<_>>()?;
        let days = match &l.within {
            Some(w) => Some((data.columns.get(&name(&w.key)?)?, w.days)),
            None => None,
        };
        let key = |of: &LiteralTable, r: usize| -> Option<Vec<Option<others::Id>>> {
            let cells = named
                .iter()
                .map(|n| Some(ids.id(&super::cell(of.columns.get(n)?, r))));
            cells.collect()
        };
        // each cell's first group, and its rows
        let mut cells: HashMap<Vec<Option<others::Id>>, (usize, i64)> = HashMap::new();
        for (r, n) in marks.iter().enumerate() {
            if let Some((of, (first, last))) = &days
                && !day(&super::cell(of, r)).is_some_and(|d| (*first..=*last).contains(&d))
            {
                continue;
            }
            let cell = cells.entry(key(data, r)?).or_insert((r, 0));
            cell.1 = cell.1.checked_add(*n)?;
        }
        let mut of_rows = vec![CellValue::Null; data.rows];
        for (first, n) in cells.values() {
            *of_rows.get_mut(*first)? = CellValue::Int(*n);
        }
        add(&l.rows, of_rows)?;
        for (name, asked) in l.counts.iter().zip(&g.distinct) {
            let of = Arc::clone(&told.next()??.data);
            let counts = of.columns.get("bicraft_dq_count")?;
            // (without a row, the total of none is one of 0)
            if of.rows != cells.len()
                && !(cells.is_empty() && of.rows <= 1)
                // (a cell whose rows have no value has no count)
                && !(asked.valued.is_some() && of.rows < cells.len())
            {
                return None;
            }
            let mut values = vec![CellValue::Null; data.rows];
            for r in 0..of.rows.min(cells.len()) {
                let (first, _) = cells.get(&key(&of, r)?)?;
                let at = values.get_mut(*first)?;
                if *at != CellValue::Null {
                    return None;
                }
                *at = CellValue::Int(number(counts, r)?);
            }
            add(name, values)?;
        }
    }
    let with = Fetched {
        data: Arc::new(LiteralTable::of(data.rows, columns)),
        meta: Arc::new(meta),
    };
    Some((with, added))
}

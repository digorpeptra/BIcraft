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
//! same, where a day and the next can have as many rows, so a count is not given for other rows than those it was computed of,
//! whatever filters a cell has: a cell that no level is of is an error, and the visual is answered as it was before.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};

use super::super::super::filters::{Applied, Item};
use super::super::super::plan;
use super::super::super::store::{ColData, LiteralTable, model_table};
use super::super::super::wider;
use super::super::{
    Fetched, Meta, Pushed, Shape, cache, conjuncts, key_of, m_text, run, runs_whole, single_column,
};
use super::{
    Func, Grouped, Joining, combinations, counted, data_column, dax_ref, dim_col, dim_key, factor, having,
    joined_query, joined_slowly, others, whole,
};
use crate::Session;

/// Fewest values of a column for which its distinct counts are asked of the source (fewer in the tests that ask for it).
const MANY: usize = 10_000;
/// Most statements the counts of one visual take.
const MOST: usize = 12;

/// The cells of a visual that have a value for each combination of some of its columns.
#[derive(Debug)]
pub(super) struct Level {
    /// The columns, as the grouped query names them.
    pub keys: Vec<String>,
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
    let many = |c: &Column| counted(s, model, g.table, c).is_some_and(|n| n >= MANY);
    match s.direct_query.counted {
        true => !g.distinct.is_empty(),
        false => {
            !g.distinct.is_empty()
                && super::super::counted::large(s, model, g.table)
                && g.distinct.iter().any(|(_, c)| !of_visual(c) && many(c))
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
            .all(|(_, c)| having::one_spelling(s, model, t, c))
        {
            return None;
        }
        // the groups the largest count makes: the cells of the visual by the values counted
        let values = |c: &Column| super::super::counted::values(s, model, t, c).map_or(1.0, factor);
        let mut groups = self.keys.iter().map(|c| values(c)).product::<f64>();
        groups *= self.distinct.iter().map(|(_, c)| values(c)).fold(1.0, f64::max);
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
        let mut kept: Vec<String> = Vec::new();
        for it in &plan(applied).items {
            let Item::Cond(c) = it else { return None };
            let mut found = Vec::new();
            conjuncts(c, &mut found);
            for c in found {
                let (table, column) = single_column(c)?;
                let t = model_table(model, table)?;
                let of = data_column(t, column)?;
                let source = of.source_column.as_ref().unwrap_or(&of.name);
                let sent = pushed
                    .iter()
                    .any(|(x, p)| std::ptr::eq(*x, t) && p.iter().any(|p| p.column == *source));
                if !sent {
                    kept.push(self.name_of(table, column)?);
                }
            }
        }
        let levels = levels(s, v);
        // (a year before several years is no cell of the visual)
        if !self.parts.columns.is_empty() && levels.len() > 1 && kept.is_empty() {
            return None;
        }
        for (i, columns) in levels.into_iter().enumerate() {
            let mut keys = columns
                .into_iter()
                .map(|(table, column)| self.name_of(table, column))
                .collect::<Option<Vec<_>>>()?;
            for k in &kept {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
            let counts = (0..self.distinct.len())
                .map(|k| format!("{rows}_l{i}_{k}"))
                .collect();
            self.levels.push(Level {
                keys,
                rows: format!("{rows}_l{i}"),
                counts,
            });
        }
        if self.levels.len().checked_mul(self.distinct.len())? > MOST {
            return None;
        }
        for (k, (leaf, _)) in self.distinct.iter().enumerate() {
            let mut expr = "ERROR(\"bicraft\")".to_string();
            for l in self.levels.iter().rev() {
                let (n, count) = (dax_ref(&t.name, &l.rows), dax_ref(&t.name, l.counts.get(k)?));
                expr = format!("IF(COUNT({n}) = 1 && SUM({n}) = bicraft_n, SUM({count}), {expr})");
            }
            let expr = format!("VAR bicraft_n = SUM({marks}) RETURN IF(NOT(ISBLANK(bicraft_n)), {expr})");
            let activates = self.parts.leaves.get(*leaf)?.simple.activates.as_deref();
            let expr = match activates {
                Some([(t1, c1), (t2, c2)]) => format!(
                    "CALCULATE(({expr}), USERELATIONSHIP({}, {}))",
                    dax_ref(t1, c1),
                    dax_ref(t2, c2)
                ),
                None => expr,
            };
            self.leaves.push((*leaf, expr));
        }
        Some(())
    }

    /// The name the grouped query gives a column of the visual.
    fn name_of(&self, table: &str, column: &str) -> Option<String> {
        if self.table.name.eq_ignore_ascii_case(table) {
            let c = self.keys.iter().find(|c| c.name.eq_ignore_ascii_case(column))?;
            return Some(c.source_column.clone().unwrap_or_else(|| c.name.clone()));
        }
        let (j, d) = self
            .dims
            .iter()
            .enumerate()
            .find(|(_, d)| d.table.name.eq_ignore_ascii_case(table))?;
        if d.key.name.eq_ignore_ascii_case(column) {
            return Some(dim_key(d.pass, j));
        }
        let k = d.cols.iter().position(|c| c.name.eq_ignore_ascii_case(column))?;
        Some(dim_col(d.pass, j, k))
    }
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
    (level, c): (&Level, &Column),
    fetched: &[Column],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<Arc<Fetched>> {
    let t = g.table;
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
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
    let name = source(c);
    let mut read: Vec<String> = vec![name.clone()];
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
    let mut only = level.keys.clone();
    if !only.contains(&name) {
        only.push(name);
    }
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
    let asked: Vec<(&Level, &Column)> = g
        .levels
        .iter()
        .flat_map(|l| g.distinct.iter().map(move |(_, c)| (l, *c)))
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
        let named: Vec<String> = l
            .keys
            .iter()
            .map(|k| {
                let c = fetched
                    .iter()
                    .find(|c| c.source_column.as_ref().unwrap_or(&c.name) == k)?;
                Some(c.name.to_lowercase())
            })
            .collect::<Option<_>>()?;
        let key = |of: &LiteralTable, r: usize| -> Option<Vec<Option<others::Id>>> {
            let cells = named
                .iter()
                .map(|n| Some(ids.id(&super::cell(of.columns.get(n)?, r))));
            cells.collect()
        };
        // each cell's first group, and its marks
        let mut cells: HashMap<Vec<Option<others::Id>>, (usize, i64)> = HashMap::new();
        for (r, n) in marks.iter().enumerate() {
            let cell = cells.entry(key(data, r)?).or_insert((r, 0));
            cell.1 = cell.1.checked_add(*n)?;
        }
        let mut of_rows = vec![CellValue::Null; data.rows];
        for (first, n) in cells.values() {
            *of_rows.get_mut(*first)? = CellValue::Int(*n);
        }
        add(&l.rows, of_rows)?;
        for name in &l.counts {
            let of = Arc::clone(&told.next()??.data);
            let counts = of.columns.get("bicraft_dq_count")?;
            // (without a row, the total of none is one of 0)
            if of.rows != cells.len() && !(cells.is_empty() && of.rows <= 1) {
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

//! Table functions of the DAX evaluator ([`super`]) that pick or complete rows:
//! `ADDMISSINGITEMS`, `SUBSTITUTEWITHINDEX`, `SAMPLE` and `TOPNSKIP`.
//!
//! Semantics from the public DAX reference (Microsoft Learn, `docs/formats/dax-functions.md`):
//! - `ADDMISSINGITEMS(show_all…, table, group_by… [, filter_table]…)`: the rows of `table`, then
//!   one row for each combination of the show-all columns (their existing combinations within a
//!   table, crossed between tables, under the filter tables: what `SUMMARIZECOLUMNS` of those
//!   columns returns) that no row of `table` has on the group-by columns; the new rows hold the
//!   combination in those columns and blank elsewhere. Without show-all columns nothing is added
//!   (Desktop 2.160). With `ROLLUPISSUBTOTAL(group, [is_subtotal]…)` (a group is a column or a
//!   `ROLLUPGROUP`), each group is a subtotal level whose rows have the table's `is_subtotal`
//!   column TRUE; the levels nest as `ROLLUPADDISSUBTOTAL` builds them, and the missing
//!   combinations of the show-all columns still grouped are added at every level, flagged as
//!   it (nothing where none is left grouped: a missing grand total row is not added). Its
//!   filter arguments are filter tables of one level, several of one level all applying:
//!   `grandTotalFilter` of the level where every group is rolled up, the
//!   `groupLevelFilter` after a group of the level where that group is the deepest one still
//!   grouped (a reading of the reference's "filter applied to the current level"). Several
//!   `ROLLUPISSUBTOTAL` are crossed, as `SUMMARIZECOLUMNS` crosses several
//!   `ROLLUPADDISSUBTOTAL`: every combination of their levels.
//! - `SUBSTITUTEWITHINDEX(table, name, index_table [, order_by [, order]]…)`: a left semijoin on
//!   the columns both tables have (same name, same kind of data type); the left rows without a
//!   match are dropped and the common columns are replaced, at the place of the first of them, by
//!   one integer column `name`: the 0-based position of the matching row of `index_table` sorted
//!   by the order keys (descending when the order is left out, as the reference says; ties keep
//!   the table's order).
//! - `SAMPLE(n, table, order_by [, order]…)`: `n` rows of `table` sorted by the keys: the first
//!   and the last and rows evenly spaced between them (row `round(i·(len−1)/(n−1))` for
//!   `i = 0…n−1`); all rows when `n` is at least the row count, the first row when `n` is 1, an
//!   empty table when `n` is 0 or less. The reference gives no default order: ascending here.
//!   Without an order key the reference describes a random sample; the engine refuses it
//!   (Desktop 2.160: at least 3 arguments), so it is an error here too.
//! - `TOPNSKIP(n, skip, table [, order_by [, order]]…)` (no Learn page; the engine's function
//!   list names its parameters): the rows after the first `skip` of `table` sorted by the keys
//!   (descending when the order is left out, as `TOPN`), at most `n` of them; unlike `TOPN`, rows
//!   that tie on the keys are not added, except rows identical to the last one kept. Rows that
//!   tie on a descending first key are taken last row first. The engine's ties (Desktop 2.160):
//!   with `DENSE`, or an order key that is not a column, the first `n` rows and the rows that
//!   tie with the last of them, and a `skip` above 0 is an error; `SKIP` is the default.
//!
//! Counts are truncated to whole rows; blank, negative and NaN counts are 0. Sorting is DAX's
//! order (`sort_cmp`), stable, so rows the keys do not tell apart keep the table's order.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use bicraft_scan::pool::Looking as _;

use super::super::Fail;
use super::tables::{sort_cmp, sort_rows, stored_row_key};
use super::{
    ColId, Engine, Scope, TCol, Tab, TabId, V, arg, dax_error, keyword, lineage_at, need, num, subset, truth,
    unsupported,
};

/// Most rows `ADDMISSINGITEMS` builds.
const MAX_ROWS: usize = 2_000_000;

/// Table functions this module evaluates.
pub(super) fn handles_table(up: &str) -> bool {
    matches!(
        up,
        "ADDMISSINGITEMS" | "SUBSTITUTEWITHINDEX" | "SAMPLE" | "TOPNSKIP"
    )
}

/// A row count: truncated; blank, negative and NaN are 0.
pub(super) fn count(x: Option<f64>) -> usize {
    match x {
        Some(v) if v >= 1.0 => v as usize,
        _ => 0,
    }
}

/// Positions of `n` rows out of `len` (`1 < n < len`): the first, the last and rows evenly spaced
/// between them (rounded half up).
fn sample_positions(n: usize, len: usize) -> Vec<usize> {
    let (n128, last) = (n as u128, len.saturating_sub(1) as u128);
    let gaps = n128.saturating_sub(1).max(1);
    (0..n128)
        .map(|i| {
            let p = (2 * i * last + gaps) / (2 * gaps);
            usize::try_from(p).unwrap_or(usize::MAX)
        })
        .collect()
}

/// The kind of a data type, for matching columns (`None`: not checked).
fn type_kind(t: Option<DataType>) -> Option<u8> {
    match t? {
        DataType::String => Some(0),
        DataType::Int64 | DataType::Double | DataType::Decimal => Some(1),
        DataType::DateTime => Some(2),
        DataType::Boolean => Some(3),
        DataType::Unknown | DataType::Binary | DataType::Variant => None,
    }
}

/// A modifier that rolls groups up; `is_grouping_modifier` also takes `NONVISUAL`, which does not.
fn is_rollup(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. } if matches!(
        name.to_ascii_uppercase().as_str(),
        "ROLLUPISSUBTOTAL" | "ROLLUPGROUP" | "ROLLUPADDISSUBTOTAL" | "ROLLUP"
    ))
}

/// The rows of `SAMPLE`, `n` of those in the order `order`.
pub(super) fn sampled(n: usize, order: Vec<usize>) -> Vec<usize> {
    let len = order.len();
    match n {
        0 => Vec::new(),
        n if n >= len => order,
        1 => order.into_iter().take(1).collect(),
        n => sample_positions(n, len)
            .into_iter()
            .filter_map(|p| order.get(p).copied())
            .collect(),
    }
}

/// The arguments of `ADDMISSINGITEMS` but its table.
pub(super) struct Missing {
    /// The columns whose items are all shown.
    show: Vec<(ColId, Expr)>,
    groups: Vec<(ColId, Expr)>,
    /// The levels of every `ROLLUPISSUBTOTAL`, one after the other, and for each of these
    /// (its first level, its level count, its grand total filters).
    levels: Vec<Level>,
    rollups: Vec<(usize, usize, Vec<Expr>)>,
    filters: Vec<Option<Expr>>,
}

/// The combinations that must be there at each level of subtotals.
pub(super) struct Stages {
    /// Where the table has the flag of each level.
    pub(super) at_flag: Vec<usize>,
    pub(super) of: Vec<Stage>,
}

pub(super) struct Stage {
    /// The arguments of the `SUMMARIZECOLUMNS` that lists them.
    pub(super) domain: Vec<Option<Expr>>,
    /// The flags of the rows of this level.
    pub(super) flags: Vec<bool>,
    /// Where the table has each column of the combinations.
    pub(super) at: Vec<usize>,
}

impl Engine<'_, '_> {
    pub(super) fn pick_table(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        match up {
            "SAMPLE" => self.sample(args, s),
            "TOPNSKIP" => self.top_n_skip(args, s),
            "SUBSTITUTEWITHINDEX" => self.substitute_with_index(args, s),
            "ADDMISSINGITEMS" => self.add_missing_items(args, s),
            _ => unsupported(format!("{up}()")),
        }
    }

    /// The `(order_by, descending)` keys from argument `from` on; an order argument is `ASC`,
    /// `DESC`, a number or a boolean after its expression.
    pub(super) fn order_args<'e>(
        &mut self,
        args: &'e [Option<Expr>],
        from: usize,
        default_desc: bool,
        s: &Scope,
    ) -> Result<Vec<(&'e Expr, bool)>, Fail> {
        let mut keys = Vec::new();
        let mut i = from;
        while let Some(e) = arg(args, i) {
            i = i.saturating_add(1);
            let mut desc = default_desc;
            if let Some(o) = arg(args, i) {
                let order = match o {
                    Expr::Name { .. } => match keyword(o).as_deref() {
                        Some("ASC") => Some(false),
                        Some("DESC") => Some(true),
                        _ => None,
                    },
                    Expr::Number { .. } | Expr::Bool { .. } => Some(!truth(&self.value_once(o, s)?)?),
                    _ => None,
                };
                if let Some(d) = order {
                    desc = d;
                    i = i.saturating_add(1);
                }
            }
            keys.push((e, desc));
        }
        Ok(keys)
    }

    /// The positions of the rows of `t` sorted by `keys` (stable; the table's order without keys).
    fn sorted_rows(&mut self, t: &Tab, keys: &[(&Expr, bool)], s: &Scope) -> Result<Vec<usize>, Fail> {
        Ok(self.sorted_rows_keyed(t, keys, s)?.0)
    }

    /// [`Engine::sorted_rows`], with the key values of each row (by row of `t`).
    fn sorted_rows_keyed(
        &mut self,
        t: &Tab,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<(Vec<usize>, Vec<Vec<V>>), Fail> {
        let mut order: Vec<usize> = (0..t.len()).collect();
        if keys.is_empty() {
            return Ok((order, vec![Vec::new(); t.len()]));
        }
        let vals = self.each_with(t, s, |eng, inner| {
            keys.iter()
                .map(|(e, _)| eng.scalar(e, inner))
                .collect::<Result<Vec<V>, Fail>>()
        })?;
        let at = |row: usize, k: usize| vals.get(row).and_then(|r| r.get(k)).unwrap_or(&V::Blank);
        let directions: Vec<(bool, bool)> = keys.iter().map(|(_, desc)| (*desc, false)).collect();
        sort_rows(self.lang, &mut order, &directions, &at);
        Ok((order, vals))
    }

    fn sample(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "SAMPLE";
        let n = count(num(&self.scalar(need(args, 0, f)?, s)?)?);
        let source = need(args, 1, f)?;
        // the engine wants at least one order key (Desktop 2.160): two arguments are an error
        if arg(args, 2).is_none() {
            return dax_error("SAMPLE() needs at least 3 arguments: an order key");
        }
        let keys = self.order_args(args, 2, false, s)?;
        let t = self.table(source, s)?;
        if n == 0 {
            return Ok(subset(&t, &[]));
        }
        let order = self.sorted_rows(&t, &keys, s)?;
        Ok(subset(&t, &sampled(n, order)))
    }

    fn top_n_skip(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "TOPNSKIP";
        let n = count(num(&self.scalar(need(args, 0, f)?, s)?)?);
        let skip = count(num(&self.scalar(need(args, 1, f)?, s)?)?);
        let source = need(args, 2, f)?;
        // a last argument `SKIP` or `DENSE` (a keyword, not a table or variable) is the ties mode
        let mut args = args;
        let mut ties: Option<bool> = None;
        if args.len() > 3
            && let Some(Some(a @ Expr::Name { name, .. })) = args.last()
            && self.table_id(name).is_none()
            && !s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
        {
            match keyword(a).as_deref() {
                Some("SKIP") => ties = Some(false),
                Some("DENSE") => ties = Some(true),
                _ => {}
            }
            if ties.is_some() {
                args = args.get(..args.len().saturating_sub(1)).unwrap_or_default();
            }
        }
        let keys = self.order_args(args, 3, true, s)?;
        // ties come along (as in TOPN) with DENSE or an order key that is not a column
        // (Desktop 2.160); the engine refuses to skip rows then
        let tied = ties == Some(true)
            || keys.iter().any(|(e, _)| match e {
                Expr::Column {
                    table,
                    name,
                    variation: None,
                    ..
                } => self.measure_def(table.as_deref(), name).is_some(),
                _ => true,
            });
        if tied && skip > 0 {
            return dax_error(
                "TOPNSKIP(): rows cannot be skipped when ties are kept (DENSE, or an order key that is not a column)",
            );
        }
        let mut skip = skip;
        let mut first = None;
        if let Some(page) = self.listed_page(skip, n, source, &keys, s)? {
            skip = skip.saturating_sub(page.before);
            first = Some(page.first);
        } else if n > 0 {
            // (with the rows that tie with the last)
            first = self.first_listed(skip.saturating_add(n) as f64, source, &keys, s)?;
        }
        let t = match first {
            Some(t) => t,
            None => self.table(source, s)?,
        };
        if n == 0 {
            return Ok(subset(&t, &[]));
        }
        let (order, kvals) = self.sorted_rows_keyed(&t, &keys, s)?;
        let desc = keys.first().is_some_and(|(_, desc)| *desc);
        self.page_of(&t, (order, &kvals), desc, tied, (skip, n))
    }

    /// The rows of `TOPNSKIP`: `n` after the first `skip` of `t` in the order `order`, by the keys `kvals` of each row, the
    /// first descending or not.
    pub(super) fn page_of(
        &mut self,
        t: &Tab,
        (mut order, kvals): (Vec<usize>, &[Vec<V>]),
        desc: bool,
        tied: bool,
        (skip, n): (usize, usize),
    ) -> Result<Tab, Fail> {
        let len = order.len();
        // keys tie as they sort (text without regard to case)
        let lang = self.lang;
        let same = |a: Option<&usize>, b: Option<&usize>| match (
            a.and_then(|r| kvals.get(*r)),
            b.and_then(|r| kvals.get(*r)),
        ) {
            (Some(a), Some(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|(x, y)| sort_cmp(lang, x, y) == Ordering::Equal)
            }
            _ => false,
        };
        // the engine orders rows that tie on a descending first key last row first
        if desc {
            let mut i = 0usize;
            while i < len {
                let mut j = i.saturating_add(1);
                while j < len && same(order.get(i), order.get(j)) {
                    j = j.saturating_add(1);
                }
                if let Some(run) = order.get_mut(i..j) {
                    run.reverse();
                }
                i = j;
            }
        }
        if tied {
            // the first n rows, then the rows that tie with the last of them
            let mut end = n.min(len);
            while end > 0 && end < len && same(order.get(end.saturating_sub(1)), order.get(end)) {
                end = end.saturating_add(1);
            }
            return Ok(subset(t, order.get(..end).unwrap_or_default()));
        }
        let start = skip.min(len);
        let mut end = start.saturating_add(n).min(len);
        // rows identical to the last one kept tie with it and come along
        if end > start && end < len {
            let vals = self.tab_values(t)?;
            let text_keys = self.text_keys();
            let key_at = |p: usize| {
                order
                    .get(p)
                    .and_then(|r| vals.get(*r))
                    .map(|r| stored_row_key(r, &text_keys))
            };
            let last = key_at(end.saturating_sub(1));
            while end < len && key_at(end) == last {
                end = end.saturating_add(1);
            }
        }
        let picked = order.get(start..end).unwrap_or_default();
        Ok(subset(t, picked))
    }

    /// The data type of a column of a table value, when known.
    fn tcol_type(&self, c: &TCol) -> Option<DataType> {
        c.ty.or_else(|| c.lin.and_then(|l| self.col_type(l)))
    }

    fn substitute_with_index(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let f = "SUBSTITUTEWITHINDEX";
        let left = self.table(need(args, 0, f)?, s)?;
        let Some(Expr::Str { value: name, .. }) = arg(args, 1) else {
            return unsupported(
                "SUBSTITUTEWITHINDEX() expects the index column name (a string) as argument 2",
            );
        };
        let right = self.table(need(args, 2, f)?, s)?;
        let keys = self.order_args(args, 3, true, s)?;
        let (lcols, rcols) = (self.tab_cols(&left), self.tab_cols(&right));
        let common = self.shared_columns(&lcols, &rcols)?;
        self.tick(left.len().saturating_add(right.len()))?;
        // the index of each combination of the right table (its first row in the sort order)
        let order = self.sorted_rows(&right, &keys, s)?;
        let cols = self.indexed_cols(&lcols, &common, name)?;
        let (left, right) = (self.tab_values(&left)?, self.tab_values(&right)?);
        let rows = self.indexed(&left, (&right, &order), &common);
        Ok(Tab::tuples(cols, rows))
    }

    /// The columns two tables of `SUBSTITUTEWITHINDEX` share: their places in the first and in the second.
    pub(super) fn shared_columns(
        &mut self,
        lcols: &[TCol],
        rcols: &[TCol],
    ) -> Result<Vec<(usize, usize)>, Fail> {
        // (left position, right position) of each common column
        let mut common: Vec<(usize, usize)> = Vec::new();
        for (ri, rc) in rcols.iter().enumerate() {
            let rn = self.tcol_name(rc);
            let Some(li) = lcols
                .iter()
                .position(|lc| self.tcol_name(lc).eq_ignore_ascii_case(&rn))
            else {
                continue;
            };
            let (lk, rk) = (
                type_kind(lcols.get(li).and_then(|c| self.tcol_type(c))),
                type_kind(self.tcol_type(rc)),
            );
            if matches!((lk, rk), (Some(a), Some(b)) if a != b) || common.iter().any(|(l, _)| *l == li) {
                continue;
            }
            common.push((li, ri));
        }
        if common.is_empty() {
            return dax_error("SUBSTITUTEWITHINDEX(): the tables have no column in common");
        }
        Ok(common)
    }

    /// The columns of `SUBSTITUTEWITHINDEX`: `name` in the place of the first of those shared.
    pub(super) fn indexed_cols(
        &mut self,
        lcols: &[TCol],
        common: &[(usize, usize)],
        name: &str,
    ) -> Result<Vec<TCol>, Fail> {
        let first = common.iter().map(|(l, _)| *l).min();
        let mut cols: Vec<TCol> = Vec::with_capacity(lcols.len());
        for (i, c) in lcols.iter().enumerate() {
            if Some(i) == first {
                cols.push(TCol::named(name.to_string(), Some(DataType::Int64)));
            }
            if !common.iter().any(|(l, _)| *l == i) {
                cols.push(c.clone());
            }
        }
        self.check_names(&cols, "SUBSTITUTEWITHINDEX")?;
        Ok(cols)
    }

    /// The rows of `SUBSTITUTEWITHINDEX`: those of `lvals` that `rvals` has in the columns `common`, with their place there
    /// in the order `order`.
    pub(super) fn indexed(
        &mut self,
        lvals: &[Vec<V>],
        (rvals, order): (&[Vec<V>], &[usize]),
        common: &[(usize, usize)],
    ) -> Vec<Vec<V>> {
        let first = common.iter().map(|(l, _)| *l).min().unwrap_or(0);
        let text_keys = self.text_keys();
        let key_of = |v: &V| v.stored_key(&text_keys);
        let mut index: HashMap<_, usize> = HashMap::new();
        for (pos, r) in order.iter().enumerate().looking() {
            let Some(row) = rvals.get(*r) else { continue };
            let key: Vec<_> = common
                .iter()
                .map(|(_, ri)| row.get(*ri).and_then(key_of))
                .collect();
            index.entry(key).or_insert(pos);
        }
        let is_common = |i: usize| common.iter().any(|(l, _)| *l == i);
        let mut rows: Vec<Vec<V>> = Vec::new();
        for row in lvals.iter().looking() {
            let key: Vec<_> = common
                .iter()
                .map(|(li, _)| row.get(*li).and_then(key_of))
                .collect();
            let Some(ix) = index.get(&key) else { continue };
            let mut out = Vec::with_capacity(row.len());
            for (i, v) in row.iter().enumerate() {
                if i == first {
                    out.push(V::Num(*ix as f64));
                }
                if !is_common(i) {
                    out.push(v.clone());
                }
            }
            rows.push(out);
        }
        rows
    }

    fn add_missing_items(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<Tab, Fail> {
        let (of, table) = self.missing_of(args, s)?;
        let t = self.table(table, s)?;
        let tcols = self.tab_cols(&t);
        let Some(stages) = self.missing_stages(&of, &tcols)? else {
            return Ok(t);
        };
        let mut domains = Vec::with_capacity(stages.of.len());
        for stage in &stages.of {
            let domain = self.summarize_columns(&stage.domain, s)?;
            domains.push(self.tab_values(&domain)?);
        }
        let tvals = self.tab_values(&t)?;
        let mut rows: Vec<Vec<V>> = tvals.to_vec();
        self.missing_rows(&stages, tcols.len(), &tvals, &domains, &mut rows)?;
        Ok(Tab::tuples(tcols, rows))
    }

    /// The arguments of `ADDMISSINGITEMS`, and the table it completes.
    pub(super) fn missing_of<'e>(
        &mut self,
        args: &'e [Option<Expr>],
        s: &Scope,
    ) -> Result<(Missing, &'e Expr), Fail> {
        let f = "ADDMISSINGITEMS";
        // the show-all columns, up to the table
        let mut show: Vec<(ColId, Expr)> = Vec::new();
        let mut i = 0usize;
        let table_expr = loop {
            let Some(a) = args.get(i) else {
                return unsupported("ADDMISSINGITEMS() without a table");
            };
            i = i.saturating_add(1);
            let Some(a) = a else { continue };
            if is_rollup(a) {
                return unsupported("ADDMISSINGITEMS() with a rollup function before its table");
            }
            match a {
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    let c = self.col_arg(a, &[], f)?;
                    show.push((c, a.clone()));
                }
                other => break other,
            }
        };
        // the group-by columns, the subtotal levels and the filter tables
        let mut groups: Vec<(ColId, Expr)> = Vec::new();
        // the levels of every ROLLUPISSUBTOTAL, one after the other, and for each of them
        // (its first level, its level count, its grand total filter)
        let mut levels: Vec<Level> = Vec::new();
        let mut rollups: Vec<(usize, usize, Vec<Expr>)> = Vec::new();
        let mut filters: Vec<Option<Expr>> = Vec::new();
        for a in args.iter().skip(i).flatten() {
            match a {
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    let c = self.col_arg(a, &[], f)?;
                    groups.push((c, a.clone()));
                }
                Expr::Call {
                    name, args: inner, ..
                } if name.eq_ignore_ascii_case("ROLLUPGROUP") => {
                    groups.extend(self.rollup_group_cols(inner)?);
                }
                Expr::Call {
                    name, args: inner, ..
                } if name.eq_ignore_ascii_case("ROLLUPISSUBTOTAL") => {
                    let (more, grand) = self.subtotal_levels(inner, s)?;
                    rollups.push((levels.len(), more.len(), grand));
                    levels.extend(more);
                }
                other if is_rollup(other) => {
                    return unsupported(format!(
                        "{}() in ADDMISSINGITEMS()",
                        match other {
                            Expr::Call { name, .. } => name.to_ascii_uppercase(),
                            _ => String::new(),
                        }
                    ));
                }
                other if self.is_table_expr(other, s.env) => filters.push(Some(other.clone())),
                _ => {
                    return unsupported("ADDMISSINGITEMS() argument that is not a column or a table");
                }
            }
        }
        let of = Missing {
            show,
            groups,
            levels,
            rollups,
            filters,
        };
        Ok((of, table_expr))
    }

    /// The combinations `ADDMISSINGITEMS` asks for beside a table of the columns `tcols`, level by level; `None`: it adds
    /// nothing.
    pub(super) fn missing_stages(&mut self, of: &Missing, tcols: &[TCol]) -> Result<Option<Stages>, Fail> {
        let f = "ADDMISSINGITEMS";
        let Missing {
            show,
            groups,
            levels,
            rollups,
            filters,
        } = of;
        // every group-by column, the subtotal levels' after the plain ones
        let mut all: Vec<(ColId, Expr)> = groups.clone();
        for l in levels {
            all.extend(l.cols.iter().cloned());
        }
        // without show-all columns nothing is added (Desktop 2.160)
        if all.is_empty() || show.is_empty() {
            return Ok(None);
        }
        let mut at_col: HashMap<ColId, usize> = HashMap::new();
        for (c, _) in &all {
            match lineage_at(tcols, *c) {
                Some(p) => {
                    at_col.insert(*c, p);
                }
                None => {
                    return dax_error(format!(
                        "ADDMISSINGITEMS(): the table has no column {}",
                        self.col_name(*c)
                    ));
                }
            }
        }
        let mut at_flag: Vec<usize> = Vec::with_capacity(levels.len());
        for l in levels {
            match tcols
                .iter()
                .position(|x| x.lin.is_none() && self.tcol_name(x).eq_ignore_ascii_case(&l.flag))
            {
                Some(p) => at_flag.push(p),
                None => {
                    return dax_error(format!("ADDMISSINGITEMS(): the table has no column [{}]", l.flag));
                }
            }
        }
        // no show-all column is a group-by column: nothing to add
        if !show.iter().any(|(c, _)| at_col.contains_key(c)) {
            return Ok(None);
        }
        // The levels of each ROLLUPISSUBTOTAL: the detail rows (no subtotal level rolled up),
        // then the rows with its last level rolled up, …, then the rows with every level rolled
        // up (the grand total of the rolled-up columns); its levels from `rolled` on are rolled
        // up, their flags TRUE. Several ROLLUPISSUBTOTAL: every combination of their states.
        let mut states: Vec<Vec<usize>> = vec![Vec::new()];
        for (_, n, _) in rollups {
            let mut next = Vec::new();
            for st in &states {
                for rolled in (0..=*n).rev() {
                    let mut x = st.clone();
                    x.push(rolled);
                    next.push(x);
                }
            }
            if next.len() > MAX_ROWS {
                return unsupported(format!("{f}() with too many subtotal levels"));
            }
            states = next;
        }
        let mut stages = Vec::with_capacity(states.len());
        for state in states {
            // levels still grouped, flags, and the filter tables of this state's levels
            let mut grouped = vec![false; levels.len()];
            let mut level_filters: Vec<Expr> = Vec::new();
            for ((start, n, grand), rolled) in rollups.iter().zip(&state) {
                for k in 0..*rolled {
                    if let Some(g) = grouped.get_mut(start.saturating_add(k)) {
                        *g = true;
                    }
                }
                match rolled.checked_sub(1) {
                    None => level_filters.extend(grand.iter().cloned()),
                    Some(k) if k < *n => {
                        if let Some(l) = levels.get(start.saturating_add(k)) {
                            level_filters.extend(l.filters.iter().cloned());
                        }
                    }
                    Some(_) => {}
                }
            }
            let active: HashSet<ColId> = groups
                .iter()
                .map(|(c, _)| *c)
                .chain(
                    levels
                        .iter()
                        .zip(&grouped)
                        .filter(|(_, g)| **g)
                        .flat_map(|(l, _)| l.cols.iter().map(|(c, _)| *c)),
                )
                .collect();
            let flags: Vec<bool> = grouped.iter().map(|g| !g).collect();
            // (position in the show-all columns, position in the table) of the active show-alls
            let pairs: Vec<(usize, usize)> = show
                .iter()
                .enumerate()
                .filter(|(_, (c, _))| active.contains(c))
                .filter_map(|(si, (c, _))| Some((si, *at_col.get(c)?)))
                .collect();
            if pairs.is_empty() {
                // no show-all column grouped at this level: nothing is added, not even a
                // missing grand total row (Desktop 2.160)
                continue;
            }
            // the combinations of the active show-all columns
            let mut domain: Vec<Option<Expr>> = pairs
                .iter()
                .filter_map(|(si, _)| show.get(*si).map(|(_, e)| Some(e.clone())))
                .collect();
            domain.extend(filters.iter().cloned());
            domain.extend(level_filters.iter().cloned().map(Some));
            // show-all columns of several tables: the combinations the data has, through
            // the table that relates them (Desktop 2.160 adds no region without sales for
            // a region and a product), not the cross join
            let cols: Vec<ColId> = pairs
                .iter()
                .filter_map(|(si, _)| show.get(*si).map(|(c, _)| *c))
                .collect();
            if let Some(rows) = self.relating_table(&cols)? {
                domain.push(bicraft_dax::parse_expression("\"__bicraft_rows\"").0);
                domain.push(Some(rows));
            }
            stages.push(Stage {
                domain,
                flags,
                at: pairs.into_iter().map(|(_, ti)| ti).collect(),
            });
        }
        Ok(Some(Stages { at_flag, of: stages }))
    }

    /// Adds to `rows` the combinations of `domains`, one of each stage, that no row of `tvals` has.
    pub(super) fn missing_rows(
        &mut self,
        stages: &Stages,
        width: usize,
        tvals: &[Vec<V>],
        domains: &[impl std::ops::Deref<Target = Vec<Vec<V>>>],
        rows: &mut Vec<Vec<V>>,
    ) -> Result<(), Fail> {
        let f = "ADDMISSINGITEMS";
        self.tick(tvals.len())?;
        let text_keys = self.text_keys();
        let key_of = |v: &V| v.stored_key(&text_keys);
        for (stage, combos) in stages.of.iter().zip(domains) {
            let of_level = |r: &[V]| -> Result<bool, Fail> {
                for (fi, want) in stages.at_flag.iter().zip(&stage.flags) {
                    let v = r.get(*fi).unwrap_or(&V::Blank);
                    let on = !matches!(v, V::Blank) && truth(v)?;
                    if on != *want {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let mut seen: HashSet<Vec<Option<super::super::store::Key>>> = HashSet::new();
            for r in tvals.iter() {
                if of_level(r)? {
                    seen.insert(stage.at.iter().map(|ti| r.get(*ti).and_then(key_of)).collect());
                }
            }
            self.tick(combos.len())?;
            for combo in combos.iter() {
                let key: Vec<_> = (0..stage.at.len())
                    .map(|k| combo.get(k).and_then(key_of))
                    .collect();
                if !seen.insert(key) {
                    continue;
                }
                let mut row = vec![V::Blank; width];
                for (k, ti) in stage.at.iter().enumerate() {
                    if let (Some(slot), Some(v)) = (row.get_mut(*ti), combo.get(k)) {
                        *slot = v.clone();
                    }
                }
                for (fi, on) in stages.at_flag.iter().zip(&stage.flags) {
                    if let Some(slot) = row.get_mut(*fi) {
                        *slot = V::Bool(*on);
                    }
                }
                rows.push(row);
                if rows.len() > MAX_ROWS {
                    return unsupported(format!("{f}() builds more than {MAX_ROWS} rows"));
                }
            }
        }
        Ok(())
    }

    /// `COUNTROWS(T)` for the table `T` whose expanded table holds every column of `cols`, when
    /// they belong to several tables (the first such table of the model); `None` for columns of
    /// one table or when no table relates them.
    fn relating_table(&mut self, cols: &[ColId]) -> Result<Option<Expr>, Fail> {
        let mut own: Vec<TabId> = Vec::new();
        for c in cols {
            let t = self.col_table(*c)?;
            if !own.contains(&t) {
                own.push(t);
            }
        }
        if own.len() < 2 {
            return Ok(None);
        }
        let found = (0..self.tabs.len()).find(|t| {
            let reach = self.expanded_cols(*t);
            cols.iter().all(|c| reach.contains(c))
        });
        let Some(name) = found
            .and_then(|t| self.tabs.get(t))
            .map(|t| t.name.replace('\'', "''"))
        else {
            return Ok(None);
        };
        Ok(bicraft_dax::parse_expression(&format!("COUNTROWS('{name}')")).0)
    }

    /// The columns of a `ROLLUPGROUP(column…)`.
    fn rollup_group_cols(&mut self, args: &[Option<Expr>]) -> Result<Vec<(ColId, Expr)>, Fail> {
        let mut out = Vec::new();
        for a in args.iter().flatten() {
            match a {
                Expr::Column { .. } => {
                    let c = self.col_arg(a, &[], "ROLLUPGROUP")?;
                    out.push((c, a.clone()));
                }
                _ => return dax_error("ROLLUPGROUP() takes columns only"),
            }
        }
        if out.is_empty() {
            return dax_error("ROLLUPGROUP() needs a column");
        }
        Ok(out)
    }

    /// The levels of a `ROLLUPISSUBTOTAL([grand_total_filter,] group, is_subtotal
    /// [, [level_filter,] group, is_subtotal]…)`: each group a column or a `ROLLUPGROUP`, each
    /// flag the name of a column of the table, each filter a table expression (the grand total
    /// filter before the first group, a level filter after its group's flag); returns the
    /// levels and the grand total filter.
    fn subtotal_levels(&mut self, args: &[Option<Expr>], s: &Scope) -> Result<(Vec<Level>, Vec<Expr>), Fail> {
        let mut levels: Vec<Level> = Vec::new();
        let mut grand: Vec<Expr> = Vec::new();
        let mut i = 0usize;
        while i < args.len() {
            let Some(a) = arg(args, i) else {
                i = i.saturating_add(1);
                continue;
            };
            i = i.saturating_add(1);
            let cols = match a {
                Expr::Column { table: Some(_), .. } => {
                    vec![(self.col_arg(a, &[], "ROLLUPISSUBTOTAL")?, a.clone())]
                }
                Expr::Call {
                    name, args: inner, ..
                } if name.eq_ignore_ascii_case("ROLLUPGROUP") => self.rollup_group_cols(inner)?,
                other if self.is_table_expr(other, s.env) => {
                    // several filters of one level all apply (Desktop 2.160)
                    match levels.last_mut() {
                        Some(l) => l.filters.push(other.clone()),
                        None => grand.push(other.clone()),
                    }
                    continue;
                }
                _ => return dax_error("ROLLUPISSUBTOTAL(): expected a group-by column or a filter table"),
            };
            let flag = match arg(args, i) {
                Some(Expr::Column {
                    table: None, name, ..
                }) => name.clone(),
                _ => {
                    return dax_error(
                        "ROLLUPISSUBTOTAL(): each group-by column is followed by its subtotal column ([Name])",
                    );
                }
            };
            i = i.saturating_add(1);
            levels.push(Level {
                cols,
                flag,
                filters: Vec::new(),
            });
        }
        if levels.is_empty() {
            return dax_error("ROLLUPISSUBTOTAL() needs a group-by column and its subtotal column");
        }
        Ok((levels, grand))
    }
}

/// One subtotal level of `ROLLUPISSUBTOTAL`: its group-by columns, the name of the table's
/// column that is TRUE on the rows where they are rolled up, and its level filters (table
/// expressions applied to the combinations added where this group is the deepest grouped).
struct Level {
    cols: Vec<(ColId, Expr)>,
    flag: String,
    filters: Vec<Expr>,
}

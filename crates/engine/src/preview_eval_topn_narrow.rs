//! The first rows of a grouping of many groups without making them all. A visual shows the first 500 rows
//! of a table ordered by its own columns; the table may have a million.
//!
//! - **The first values of the first key** ([`Engine::narrowed_groups`]): a scan grouped by that column alone
//!   tells which of its values have a row to show. The grouping then reads the rows of the first ones only.
//!   How many are enough is a guess, checked by counting the groups they gave.
//!   A sum, an average or a row count is taken by the grouping's own path ([`Engine::grouping_top`]); any other
//!   value that is blank without a row has its groups listed so, and is evaluated for them alone
//!   ([`Engine::narrowed_rows`]).
//! - **Key after key** ([`first_by_groups`]): only the groups that tie on the keys before are ordered by the
//!   next one.
//!
//! Role: sort row (fast-path)

use super::super::storage::pure_function;
use super::super::{TabId, tables};
use super::*;
use crate::preview::bound;

/// The first values of a key are read alone when it has this many times as many.
const TIMES: usize = 4;
/// The groups they are thought to have, for each that is wanted.
const MARGIN: usize = 8;
/// Fewest groups for that to be worth a scan more, and most rows that scan may read for each of them.
const GROUPS: usize = crate::preview::limit(1 << 17, 8);
/// Values of a column up to which those the filters leave are counted.
const COUNTED: usize = 1 << 14;
const ROWS_PER_GROUP: usize = 32;

/// Most expressions looked at to tell what a value reads ([`Engine::reads_its_rows`]).
const LOOKED_THROUGH: usize = 256;

/// How much of a grouping [`Engine::grouping_top`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads {
    /// As many values of the first key as are likely to have enough groups.
    Likely,
    /// So many of them.
    Values(usize),
    All,
}

impl Reads {
    /// What to read when `values` first values had `found` of the `n` groups wanted.
    pub(super) fn more(self, values: usize, found: usize, n: f64) -> Reads {
        match self {
            // (the next ones are as the first ones, or have a group each)
            Reads::Likely => {
                let as_found = values as f64 * n / found.max(1) as f64;
                Reads::Values((as_found.min(n).max(values as f64) * 2.0) as usize)
            }
            Reads::Values(_) | Reads::All => Reads::All,
        }
    }
}

/// The groups among `kept` that can be of the first `take` by the grouping columns that lead `keys`, in
/// order, and a number for each that sorts as its first key does (its texts are compared once).
pub(super) fn first_by_groups(
    lang: TextOrder,
    kept: Vec<u32>,
    combos: &Combos,
    columns: &[Arc<ColData>],
    keys: &[(KeyAt, bool)],
    take: usize,
) -> (Vec<u32>, Option<Vec<i64>>) {
    let mut turns: Option<Vec<(u32, i64)>> = None;
    // the groups before the last value kept of some key, and those that have it
    let mut before: Vec<u32> = Vec::new();
    let mut tied = kept;
    for (k, (at, desc)) in keys.iter().enumerate() {
        let KeyAt::Group(gi) = *at else {
            break;
        };
        let need = take.saturating_sub(before.len());
        if tied.len() <= need {
            break;
        }
        // (the threads share the codes, not the list that holds them)
        let (codes, width): (&[u32], usize) = (&combos.codes, combos.width);
        let code = |ci: u32| {
            let at = (ci as usize).checked_mul(width)?.checked_add(gi)?;
            codes.get(at).copied()
        };
        let data = columns.get(gi).map(|d| &**d);
        let (cands, key) = first_by_code(lang, &tied, data, code, need, *desc);
        let Some(key) = key else {
            tied = cands;
            break;
        };
        let by = |a: usize, b: usize| match desc {
            true => key.cmp_rows(b, a),
            false => key.cmp_rows(a, b),
        };
        let Some(last) = (0..cands.len()).max_by(|a, b| by(*a, *b)) else {
            break;
        };
        if k == 0 && cands.len() <= BLOCK {
            let mut order: Vec<usize> = (0..cands.len()).collect();
            order.sort_unstable_by(|a, b| by(*a, *b));
            let mut turn = 0i64;
            let mut own: Vec<(u32, i64)> = Vec::with_capacity(cands.len());
            for (i, j) in order.iter().enumerate() {
                let same = i.checked_sub(1).and_then(|i| order.get(i));
                if same.is_some_and(|p| by(*p, *j).is_ne()) {
                    turn = turn.saturating_add(if *desc { -1 } else { 1 });
                }
                own.extend(cands.get(*j).map(|ci| (*ci, turn)));
            }
            own.sort_unstable();
            turns = Some(own);
        }
        tied = Vec::new();
        for (j, ci) in cands.iter().enumerate() {
            match by(j, last) {
                Ordering::Less => before.push(*ci),
                _ => tied.push(*ci),
            }
        }
    }
    before.extend(tied);
    before.sort_unstable();
    let turns = turns.and_then(|t| {
        let of = |ci: &u32| {
            let at = t.binary_search_by_key(ci, |(ci, _)| *ci).ok()?;
            t.get(at).map(|(_, turn)| *turn)
        };
        before.iter().map(of).collect()
    });
    (before, turns)
}

/// Whether `rows` rows are few enough for all of them to be sorted where the first `take` are asked for.
pub(in super::super) fn few_to_order(rows: usize, take: usize) -> bool {
    rows <= take.saturating_mul(2 * TIMES).max(BLOCK)
}

/// [`top_rows`] of the rows `cands` ordered by `keys` (whether each is descending), `at(row, k)` a row's
/// `k`-th: by numbers when they are few enough for all of them to be sorted.
pub(in super::super) fn top_rows_by<'v>(
    lang: TextOrder,
    cands: Vec<usize>,
    take: usize,
    keys: &[bool],
    at: &dyn Fn(usize, usize) -> &'v V,
    cmp: &dyn Fn(usize, usize) -> Ordering,
) -> Vec<usize> {
    let blank: &'v V = &V::Blank;
    let places = few_to_order(cands.len(), take).then(|| {
        let keys: Vec<(bool, bool)> = keys.iter().map(|desc| (*desc, false)).collect();
        let of = |i: usize, k: usize| cands.get(i).map_or(blank, |r| at(*r, k));
        super::super::places::ordered(lang, cands.len(), &keys, &of)
    });
    let Some(order) = places.flatten() else {
        return top_rows(cands, take, cmp);
    };
    let mut rows = order.iter().filter_map(|i| cands.get(*i as usize).copied());
    let mut out: Vec<usize> = rows.by_ref().take(take).collect();
    if let Some(last) = out.last().copied() {
        out.extend(rows.take_while(|r| cmp(*r, last) == Ordering::Equal));
    }
    out
}

impl Engine<'_, '_> {
    /// The context `fc` with only the first values of the first of `keys`, a grouping column, that have
    /// groups for the first `n` rows, when that spares reading many groups, and how many values. `None`: read
    /// them all.
    pub(super) fn narrowed_groups(
        &mut self,
        n: f64,
        fc: &FCtx,
        groups: &[ColId],
        items: &[(Agg, ColId)],
        keys: &[(KeyAt, bool)],
        reads: Reads,
    ) -> Result<Option<(FCtx, usize)>, Fail> {
        let Some((KeyAt::Group(gi), desc)) = keys.first().copied() else {
            return Ok(None);
        };
        let Some(c) = groups.get(gi).copied() else {
            return Ok(None);
        };
        if reads == Reads::All || items.is_empty() {
            return Ok(None);
        }
        // the groups there may be: a combination of values, for the columns of one table one of its rows,
        // and in all a row of the values' own
        let mut of_tables: Vec<(usize, usize)> = Vec::new();
        for g in groups {
            let (t, values) = (self.col_table(*g)?, self.col(*g)?.values.len());
            match of_tables.iter_mut().find(|(x, _)| *x == t) {
                Some((_, n)) => *n = n.saturating_mul(values),
                None => of_tables.push((t, values)),
            }
        }
        let mut most = 1usize;
        for (t, n) in of_tables {
            most = most.saturating_mul(n.min(self.rows(t)?.saturating_add(1)));
        }
        let mut rows = 0usize;
        for (_, c) in items {
            let t = self.col_table(*c)?;
            rows = rows.max(self.rows(t)?);
        }
        let most = most.min(rows);
        if most < GROUPS || most < rows / ROWS_PER_GROUP || n >= (most / TIMES) as f64 {
            return Ok(None);
        }
        self.unless_refused(|eng| {
            let each = eng.groups_of_a_value(fc, c, groups)?;
            eng.first_values(n, fc, (c, desc), items, (most, each), reads)
        })
    }

    /// What `f` gives; `None` where the query's memory cap leaves no room for it: there is another way.
    pub(in super::super) fn unless_refused<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<Option<T>, Fail>,
    ) -> Result<Option<T>, Fail> {
        let refused = self.mem.refused;
        match f(self) {
            Err(_) if self.mem.refused > refused => {
                self.mem.refused = refused;
                Ok(None)
            }
            r => r,
        }
    }

    /// The most groups a value of `c`, one of `groups`, has under `fc`: a combination of the values the filters
    /// leave of the others.
    fn groups_of_a_value(&mut self, fc: &FCtx, c: ColId, groups: &[ColId]) -> Result<usize, Fail> {
        let mut of_tables: Vec<(usize, usize)> = Vec::new();
        for g in groups.iter().filter(|g| **g != c) {
            let (t, mut values) = (self.col_table(*g)?, self.col(*g)?.values.len());
            if values <= bound(COUNTED, 1) {
                values = self.combos(fc, &[*g], super::super::Narrowed::Own, None)?.len();
            }
            match of_tables.iter_mut().find(|(x, _)| *x == t) {
                Some((_, n)) => *n = n.saturating_mul(values),
                None => of_tables.push((t, values)),
            }
        }
        let mut most = 1usize;
        for (t, n) in of_tables {
            most = most.saturating_mul(n.min(self.rows(t)?.saturating_add(1)));
        }
        Ok(most.max(1))
    }

    /// [`Engine::narrowed_groups`] by the column `c` (from its last value on when `desc`), of a grouping of about
    /// `most` groups, at most `each` for a value.
    fn first_values(
        &mut self,
        n: f64,
        fc: &FCtx,
        (c, desc): (ColId, bool),
        items: &[(Agg, ColId)],
        (most, each): (usize, usize),
        reads: Reads,
    ) -> Result<Option<(FCtx, usize)>, Fail> {
        let column = self.col(c)?;
        let combos = self.combos(fc, &[c], super::super::Narrowed::Own, None)?;
        // the values to read when each has `each` groups
        let groups = (n as usize).saturating_mul(MARGIN);
        let of = |each: usize| match reads {
            Reads::Values(n) => n,
            _ => groups.div_ceil(each.max(1)).max(1),
        };
        let least = of(each);
        if combos.len() < least.saturating_mul(TIMES) {
            return Ok(None);
        }
        // (a sum or an average is blank where its values are; of any other item, the rows are counted)
        let mut plans = Vec::with_capacity(items.len());
        for (agg, item) in items {
            let agg = match (agg, self.col(*item)?.codes.known_blank()) {
                (_, Some(false)) => Agg::CountRows,
                (Agg::Sum | Agg::Avg, _) => Agg::Count,
                _ => Agg::CountRows,
            };
            match self.vector_plan(agg, *item, fc, &[c])? {
                Some(p) => plans.push(p),
                None => return Ok(None),
            }
        }
        self.tick(combos.len())?;
        let counted = |ci: u32| {
            let combo = combos.get(ci as usize).unwrap_or(&[]);
            plans
                .iter()
                .map(|p| p.rows_held(p.group_of(combo)).unwrap_or(0))
                .max()
        };
        // a value without one has no group that shows something
        let kept: Vec<u32> = (0..u32::try_from(combos.len()).unwrap_or(u32::MAX))
            .filter(|ci| counted(*ci).is_some_and(|n| n > 0))
            .collect();
        // the groups `ci` may have: its rows drawn among the combinations there may be
        let expected = |ci: &u32| {
            let rows = counted(*ci);
            let (rows, each) = (rows.unwrap_or(0) as f64, each as f64);
            (each * (1.0 - (-rows / each).exp())).max(1.0)
        };
        let (codes, width): (&[u32], usize) = (&combos.codes, combos.width);
        let code = |ci: u32| codes.get((ci as usize).checked_mul(width)?).copied();
        // (as if a value had as many groups as another)
        let mut take = of(each.min(most / kept.len().max(1)));
        let mut again = reads == Reads::Likely;
        let cands = loop {
            if kept.len() < take.saturating_mul(TIMES) {
                return Ok(None);
            }
            let (cands, _) = first_by_code(self.lang, &kept, Some(&column), code, take, desc);
            let found: f64 = cands.iter().map(expected).sum();
            if cands.len() > kept.len() / 2 || found > most as f64 / 2.0 {
                return Ok(None);
            }
            if !again || found >= groups as f64 {
                break cands;
            }
            // the first values have fewer rows than the others
            again = false;
            take = (take as f64 * 2.0 * groups as f64 / found.max(1.0)) as usize;
        };
        let codes: Vec<u32> = cands.iter().filter_map(|ci| code(*ci)).collect();
        let mut out = fc.child();
        out.filters.push(self.codes_filter(c, &codes)?);
        #[cfg(test)]
        NARROWED.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some((out, codes.len())))
    }

    /// Rows of `source`, a `SUMMARIZECOLUMNS` (or a variable of the query not evaluated yet), among which are
    /// the first `n` by `keys_of` with those that tie: every group of the first values of the first key, a
    /// grouping column. For values of any kind that are blank without a row; [`Engine::top_n_grouping`] takes
    /// those that are one aggregation. `None`: all the rows are needed.
    pub(in super::super) fn narrowed_rows(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        // (or its first groups are known already: `preview_eval_leading.rs`)
        if self.store.is_none() || self.led.is_some() {
            return Ok(None);
        }
        match source {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") => {
                self.unless_refused(|eng| eng.some_rows_of(n, args, keys_of, s))
            }
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let Some((_, Bind::L(l))) = s.env.iter().rev().find(|(x, _)| *x == lower) else {
                    return Ok(None);
                };
                let l = Rc::clone(l);
                if l.cell.get().is_some() || !matches!(l.expr, Expr::Call { .. }) {
                    return Ok(None);
                }
                // evaluated where the variable is defined: the query's top level
                let fc = FCtx::default();
                let scope = Scope {
                    fc: &fc,
                    rc: &[],
                    env: &l.env,
                    depth: 0,
                    mdepth: 0,
                };
                let saved = self.take_dynamic();
                let r = self.narrowed_rows(n, &l.expr, keys_of, &scope);
                self.restore_dynamic(saved);
                r
            }
            _ => Ok(None),
        }
    }

    fn some_rows_of(
        &mut self,
        n: f64,
        args: &[Option<Expr>],
        keys_of: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        let Some((
            Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            },
            desc,
        )) = keys_of.first().copied()
        else {
            return Ok(None);
        };
        if self.measure_def(Some(tn), name).is_some() {
            return Ok(None);
        }
        let first = self.col_id(tn, name);
        let mut groups: Vec<ColId> = Vec::new();
        let mut filters: Vec<Option<Expr>> = vec![None];
        let mut i = 0usize;
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    let Ok(c) = self.col_arg(a, &[], "SUMMARIZECOLUMNS") else {
                        return Ok(None);
                    };
                    groups.push(c);
                }
                other if !is_grouping_modifier(other) && self.is_table_expr(other, s.env) => {
                    filters.push(Some(other.clone()));
                }
                _ => return Ok(None),
            }
            i = i.saturating_add(1);
        }
        let (Some(gi), Ok(items)) = (
            groups.iter().position(|g| Some(*g) == first),
            pairs(args, i, "SUMMARIZECOLUMNS"),
        ) else {
            return Ok(None);
        };
        // (one under IGNORE keeps no row)
        let ignored = |e: &Expr| matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("IGNORE"));
        if items.is_empty() || items.iter().any(|(_, e)| ignored(e)) {
            return Ok(None);
        }
        if let Some(k) = self.table_cache_key("SUMMARIZECOLUMNS", args, s)?
            && self.cached_table(&k)?.is_some()
        {
            return Ok(None);
        }
        let scope = Scope { rc: &[], ..*s };
        let fc = match filters.len() > 1 {
            true => self.calc_ctx(&filters, &scope)?,
            false => s.fc.child(),
        };
        let values = items
            .iter()
            .map(|(_, e)| super::super::storage::cells::CellItem::Expr(e));
        let Some(behind) = self.rows_behind(values, s.env, &fc, &groups) else {
            return Ok(None);
        };
        // (not the row number of a stored table, which has no data here)
        let of = |t: &TabId| {
            let c = self.value_cols(*t).first().copied()?;
            self.col(c).is_ok().then_some((Agg::CountRows, c))
        };
        let Some(rows) = behind.iter().map(of).collect::<Option<Vec<(Agg, ColId)>>>() else {
            return Ok(None);
        };
        let mut left = LOOKED_THROUGH;
        let values = items
            .iter()
            .all(|(_, e)| self.reads_its_rows(e, s.env, &mut left));
        let keys = [(KeyAt::Group(gi), desc)];
        let mut reads = Reads::Likely;
        while let Some((mut some, values_read)) =
            self.narrowed_groups(n, &fc, &groups, &rows, &keys, reads)?
        {
            let Some(kept) = some.filters.pop() else {
                return super::super::internal();
            };
            let only = tables::Only { groups: kept, values };
            let (t, _) = self.summarize_columns_eval(args, s, Some(&only))?;
            if t.len() as f64 >= n {
                #[cfg(test)]
                SOME_ROWS.with(|c| c.set(c.get().saturating_add(1)));
                return Ok(Some(t));
            }
            reads = reads.more(values_read, t.len(), n);
        }
        Ok(None)
    }

    /// Whether the value of `e` in a cell is made of aggregations over the rows of that cell, and of pure
    /// functions of them (`left`: expressions still to look at).
    fn reads_its_rows(&mut self, e: &Expr, env: &Env, left: &mut usize) -> bool {
        let Some(less) = left.checked_sub(1) else {
            return false;
        };
        *left = less;
        if self.direct_agg(e, env, 0).is_some() {
            return true;
        }
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
            Expr::Unary { operand, .. } => self.reads_its_rows(operand, env, left),
            Expr::Binary { lhs, rhs, .. } => {
                self.reads_its_rows(lhs, env, left) && self.reads_its_rows(rhs, env, left)
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => match self.measure_def(table.as_deref(), name) {
                Some(def) => def
                    .expr
                    .as_ref()
                    .is_some_and(|e| self.reads_its_rows(e, &Env::new(), left)),
                None => false,
            },
            Expr::Call { name, args, .. } => {
                pure_function(&name.to_ascii_uppercase(), args.len())
                    && args.iter().flatten().all(|a| self.reads_its_rows(a, env, left))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many groupings read the first values of a key alone, and how many of any values were made in part.
    pub(in crate::preview) static NARROWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in crate::preview) static SOME_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

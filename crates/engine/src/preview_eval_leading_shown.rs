//! What the values of a visual let its first rows be made from ([`super`], G1078): the rows of the first values of its first
//! column alone, and how many rows it has without a value being made.
//! Role: count row visual (fast-path)

use super::super::super::some_ranks::Ranks;
use super::super::storage::cells::CellItem;
use super::super::{Narrowed, visible};
use super::*;

#[cfg(test)]
thread_local! {
    /// Tests: whether a crossing is told to be too large before its rows are read ([`Engine::surely_crossed`], [`Engine::walk_is_too_long`]).
    pub(in crate::preview) static TOLD_FIRST: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether it is told first: always, but in tests.
fn told_first() -> bool {
    #[cfg(test)]
    {
        TOLD_FIRST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// The rows of a code, `n` of the table's own, with its blank row where it is the blank's.
fn with_blank(code: u32, n: u64) -> u64 {
    n.saturating_add(u64::from(code == 0))
}

impl Engine<'_, '_> {
    /// Whether each of `items` is, in a cell, what the rows of the cell alone make, and an error in none: one more filter that
    /// keeps the rows of the cell changes nothing of it, and a cell that is not made hides no error.
    pub(in crate::preview::general) fn of_own_rows(&mut self, items: &[CellItem<'_>]) -> Result<bool, Fail> {
        let env = Env::new();
        for item in items {
            let fine = match item {
                CellItem::Agg(agg, c) => self.agg_of_own_rows(*agg, *c)?,
                CellItem::Expr(e) => self.expr_of_own_rows(e, &env)?,
                CellItem::Measure(def) => match &def.expr {
                    Some(e) => self.expr_of_own_rows(e, &env)?,
                    None => false,
                },
            };
            if !fine {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn expr_of_own_rows(&mut self, e: &Expr, env: &Env) -> Result<bool, Fail> {
        if let Some((agg, c)) = self.direct_agg(e, env, 0) {
            return self.agg_of_own_rows(agg, c);
        }
        let own = self.unmoved(e, env, &mut Vec::new(), 0)
            || self.no_other_rows(e, 0) && self.errs_nowhere(e, env, &mut Vec::new(), 0)?;
        Ok(own && self.all_within(std::iter::once(e), env)?)
    }

    /// Whether nothing in `e`, or in the measures it reads, changes the filters it is evaluated under.
    fn no_other_rows(&mut self, e: &Expr, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Name { .. } => true,
            Expr::Column { table, name, .. } => {
                let def = self.measure_def(table.as_deref(), name);
                def.is_none_or(|def| def.expr.as_ref().is_some_and(|e| self.no_other_rows(e, d)))
            }
            Expr::Unary { operand, .. } => self.no_other_rows(operand, d),
            Expr::Binary { lhs, rhs, .. } => self.no_other_rows(lhs, d) && self.no_other_rows(rhs, d),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().all(|b| self.no_other_rows(&b.value, d)) && self.no_other_rows(body, d)
            }
            Expr::Call { name, args, .. } => {
                let keeps = [
                    "BLANK",
                    "DIVIDE",
                    "COALESCE",
                    "IF",
                    "ISBLANK",
                    "NOT",
                    "SUMX",
                    "AVERAGEX",
                    "MINX",
                    "MAXX",
                    "SUM",
                    "AVERAGE",
                    "MIN",
                    "MAX",
                    "COUNT",
                    "COUNTA",
                    "COUNTROWS",
                    "DISTINCTCOUNT",
                ];
                keeps.iter().any(|k| name.eq_ignore_ascii_case(k))
                    && args.iter().flatten().all(|a| self.no_other_rows(a, d))
            }
            _ => false,
        }
    }

    fn agg_of_own_rows(&mut self, agg: Agg, c: ColId) -> Result<bool, Fail> {
        let number = matches!(
            self.col_type(c),
            Some(DataType::Int64 | DataType::Double | DataType::Decimal)
        );
        Ok(match agg {
            Agg::CountRows | Agg::Count => true,
            Agg::Min | Agg::Max => number,
            Agg::Sum | Agg::Avg if number => {
                let rows = u64::try_from(self.rows(self.col_table(c)?)?).unwrap_or(u64::MAX);
                let most = farthest(&*self.col(c)?).checked_mul(rows);
                most.is_some_and(|x| i64::try_from(x).is_ok())
            }
            _ => false,
        })
    }

    /// The rows of the tables `behind` that `fc` shows, by the code of `c` they lead to; `None`: a table is not reached by one path.
    pub(in crate::preview::general) fn rows_behind_codes(
        &mut self,
        behind: &[TabId],
        c: ColId,
        fc: &FCtx,
    ) -> Result<Option<Vec<(u32, u64)>>, Fail> {
        let mut counts = Vec::with_capacity(behind.len());
        for t in behind {
            match self.counted_col(*t) {
                Some(any) => counts.push((Agg::CountRows, any)),
                None => return Ok(None),
            }
        }
        self.rows_by_code(&counts, c, fc, false)
    }

    /// How many cells of `groups` show one of `items` in `fc`, where every combination that a row of the table `facts` holds does:
    /// one of these counts its rows, or aggregates a column that has a value in each. Past what is evaluated at once: some
    /// number past it. `None`: not known without the values.
    pub(in crate::preview::general) fn shown_cells(
        &mut self,
        items: &[CellItem<'_>],
        facts: TabId,
        groups: &[ColId],
        fc: &FCtx,
    ) -> Result<Option<usize>, Fail> {
        let env = Env::new();
        let mut sure = false;
        for item in items {
            let read = match item {
                CellItem::Agg(agg, c) => Some((*agg, *c)),
                CellItem::Expr(e) => self.direct_agg(e, &env, 0),
                CellItem::Measure(def) => def.expr.as_ref().and_then(|e| self.direct_agg(e, &env, 0)),
            };
            let Some((agg, c)) = read else { continue };
            sure = sure
                || self.col_table(c)? == facts
                    && (agg == Agg::CountRows
                        || matches!(agg, Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max)
                            && self.col(c)?.codes.known_blank() == Some(false));
        }
        // (the rows of a member that View as hides are shown under no name, or not at all)
        let mut hidden = self.hides_blank(facts) || self.loses_blank(facts)?;
        for g in groups {
            let t = self.col_table(*g)?;
            hidden = hidden || self.hides_blank(t) || self.loses_blank(t)?;
        }
        if !sure || hidden {
            return Ok(None);
        }
        self.rows_hold(facts, fc, groups, super::super::max_column_candidates())
    }

    /// Combinations that the crossing of `by_table` (each table of the grouping, the places of its columns in `groups`) surely has
    /// in `fc`, no row being read: the values of the column of each table that has most of them. None where a filter reaches one of
    /// the tables, or one may have no row: what is left of it is not known, and nothing may be.
    pub(in crate::preview::general) fn surely_crossed(
        &mut self,
        fc: &FCtx,
        groups: &[ColId],
        by_table: &[(TabId, Vec<usize>)],
    ) -> Result<usize, Fail> {
        if self.store.is_none() || !told_first() {
            return Ok(0);
        }
        let mut each = Vec::with_capacity(by_table.len());
        for (t, at) in by_table {
            let reach = self.reach(fc, *t)?;
            if (fc.filters.iter()).any(|f| f.table == *t || reach.get(f.table).copied().unwrap_or(true)) {
                return Ok(0);
            }
            let mut most = 0usize;
            for c in at.iter().filter_map(|g| groups.get(*g)) {
                // (each value of a column has a row)
                most = most.max(self.col(*c)?.values.present());
            }
            if most == 0 {
                return Ok(0);
            }
            each.push(most);
        }
        let mut crossed = 1usize;
        for most in each {
            crossed = crossed.saturating_mul(most);
            if crossed > self.max_candidates {
                // (as where they are listed: each is held by a row of the table)
                if most > self.max_candidates {
                    self.mem.many = most;
                }
                break;
            }
        }
        Ok(crossed)
    }

    /// Whether the first `wanted` combinations of a crossing that has as many surely take more than `work`, where the columns of a
    /// table come apart in its `order` (grouping column, descending): its rows are read for each combination of the columns before
    /// the last of them ([`Walk`]). Only the first values of its first column are met within that work, each with every
    /// combination of the tables in between, and a reading finds no more than the rows that one of them has.
    pub(in crate::preview::general) fn walk_is_too_long(
        &mut self,
        (base, narrowed): (&FCtx, Narrowed),
        groups: &[ColId],
        order: &[(usize, bool)],
        (wanted, work): (usize, u64),
    ) -> Result<bool, Fail> {
        let mut columns = Vec::with_capacity(order.len());
        for (g, desc) in order {
            let Some(c) = groups.get(*g).copied() else {
                return Ok(false);
            };
            columns.push((self.col_table(c)?, c, *desc));
        }
        // the columns whose table has others, not next to them, before them
        let apart = |i: &usize| {
            let t = columns.get(*i).map(|(t, ..)| *t);
            let before = columns.get(..*i).unwrap_or(&[]);
            before.last().map(|(x, ..)| *x) != t && before.iter().any(|(x, ..)| Some(*x) == t)
        };
        let apart: Vec<usize> = (0..columns.len()).filter(apart).collect();
        if apart.is_empty() || !told_first() {
            return Ok(false);
        }
        let mut masks: Vec<(TabId, Option<Arc<Vec<bool>>>)> = Vec::new();
        for (x, ..) in &columns {
            if masks.iter().any(|(y, _)| y == x) {
                continue;
            }
            let own = self.narrowed_to(base, *x, narrowed);
            let mask = self.mask(own.as_ref().unwrap_or(base), *x)?;
            // (with a table that shows no row there is no combination, which takes no time to find)
            if !(0..self.rows(*x)?).any(|row| visible(mask.as_ref(), row)) {
                return Ok(false);
            }
            masks.push((*x, mask));
        }
        for at in apart {
            if self.reads_too_much(&columns, at, &masks, (wanted, work))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`Engine::walk_is_too_long`], for the readings of the rows of the table whose columns come apart at the place `at` of `columns`
    /// (the table, the column, descending); `masks`: the rows each table shows.
    fn reads_too_much(
        &mut self,
        columns: &[(TabId, ColId, bool)],
        at: usize,
        masks: &[(TabId, Option<Arc<Vec<bool>>>)],
        (wanted, work): (usize, u64),
    ) -> Result<bool, Fail> {
        let Some((t, ..)) = columns.get(at).copied() else {
            return Ok(false);
        };
        let Some((from, (_, c, desc))) = (0..).zip(columns.iter().copied()).find(|(_, (x, ..))| *x == t)
        else {
            return Ok(false);
        };
        // the readings there is work for
        let rows = self.rows(t)?;
        let most = work / u64::try_from(rows.max(1)).unwrap_or(u64::MAX);
        let most = usize::try_from(most).unwrap_or(usize::MAX);
        // the combinations of the tables between the two columns, at least, and of those after them, at most, for each reading
        let (mut between, mut after) = (1usize, 1usize);
        let mut own = None;
        for (x, mask) in masks {
            if *x == t {
                own = mask.as_ref();
                continue;
            }
            let places = || (0usize..).zip(columns).filter(|(_, (y, ..))| y == x);
            let Some(first) = places().map(|(i, _)| i).next() else {
                continue;
            };
            if from < first && first < at {
                let mut members = 1usize;
                for (_, (_, c, _)) in places().filter(|(i, _)| *i < at) {
                    members = members.max(self.values_shown(*c, mask.as_ref())?);
                }
                between = between.saturating_mul(members);
            }
            if places().any(|(i, _)| i > at) {
                // (of a table met before: within the rows that a value of its first column has)
                let each = match columns.get(first).filter(|_| first < at) {
                    Some((_, c, _)) => {
                        let d = self.col(*c)?;
                        let counts = self.full_counts(&d)?;
                        counts.and_then(|counts| {
                            (0..)
                                .zip(counts.iter())
                                .map(|(code, n)| with_blank(code, *n))
                                .max()
                        })
                    }
                    None => None,
                };
                let all = self.rows(*x)?.saturating_add(1);
                after = after.saturating_mul(each.map_or(all, |n| usize::try_from(n).unwrap_or(usize::MAX)));
            }
        }
        // (and the one of the blank row, which may be among them)
        let met = most.div_ceil(between).max(1).saturating_add(1);
        let Some(found) = self.rows_of_first(c, desc, own, met)? else {
            return Ok(false);
        };
        let found = usize::try_from(found).unwrap_or(usize::MAX);
        Ok(most.saturating_mul(found).saturating_mul(after) < wanted)
    }

    /// How many values of `c` the rows that `mask` shows have, the blank aside.
    fn values_shown(&mut self, c: ColId, mask: Option<&Arc<Vec<bool>>>) -> Result<usize, Fail> {
        let d = self.col(c)?;
        if mask.is_none() {
            return Ok(d.values.present());
        }
        let n = d.codes.len();
        self.tick_scan(n)?;
        let mut met = vec![false; d.values.len()];
        for code in (0..n)
            .filter(|row| visible(mask, *row))
            .filter_map(|row| d.codes.get(row))
        {
            if let Some(met) = met.get_mut(code as usize) {
                *met = true;
            }
        }
        Ok(met.iter().skip(1).filter(|met| **met).count())
    }

    /// The most rows that `mask` shows of one of the `met` first values of `c`, in its order, that have some, the blank row among
    /// those without a value. `None`: not known.
    fn rows_of_first(
        &mut self,
        c: ColId,
        desc: bool,
        mask: Option<&Arc<Vec<bool>>>,
        met: usize,
    ) -> Result<Option<u64>, Fail> {
        let d = self.col(c)?;
        let counts = match mask {
            None => self.full_counts(&d)?,
            Some(_) => {
                let (n, card) = (d.codes.len(), d.values.len());
                let _held =
                    self.charge_bytes(&|| "a column's rows per value".into(), card.saturating_mul(8))?;
                self.tick_scan(n)?;
                let mut counts = vec![0u64; card];
                for code in (0..n)
                    .filter(|row| visible(mask, *row))
                    .filter_map(|row| d.codes.get(row))
                {
                    if let Some(count) = counts.get_mut(code as usize) {
                        *count = count.saturating_add(1);
                    }
                }
                Some(Arc::new(counts))
            }
        };
        let Some(counts) = counts else {
            return Ok(None);
        };
        let table = self.col_table(c)?;
        let table = self.tabs.get(table).map(|x| x.name.clone()).unwrap_or_default();
        let name = self.cols.get(c).map(|i| i.name.clone()).unwrap_or_default();
        let Some(ranks) = Ranks::all(self.ctx, &(table, name, d, desc)) else {
            return Ok(None);
        };
        let mut first: std::collections::BinaryHeap<(u32, u64)> = std::collections::BinaryHeap::new();
        for (code, rank) in ranks.each() {
            let own = counts.get(code as usize).copied().unwrap_or(0);
            let own = with_blank(code, own);
            if own == 0 || first.len() >= met && first.peek().is_some_and(|(last, _)| *last <= rank) {
                continue;
            }
            first.push((rank, own));
            if first.len() > met {
                first.pop();
            }
        }
        Ok(first.iter().map(|(_, rows)| *rows).max())
    }
}

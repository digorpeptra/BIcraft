//! A running total over the cells of a grouping by day (`docs/dev/engine.md`, "Running totals and shifted periods";
//! G490): `CALCULATE([Sales], FILTER(ALLSELECTED('Date'[Date]), 'Date'[Date] <=
//! MAX('Date'[Date])))` by `'Date'[Date]`.
//! Role: evaluate measure cell (fast-path)
//!
//! Each cell keeps every day up to its own, so evaluated alone it reads as many days as there are
//! before it: the square of the days for them all. The days kept do not depend on the cell but for
//! where they stop. So the evaluator's own filter is made once, for the last day of the cells, the
//! aggregation is one scan under it grouped by day, and the days are gone through in their order,
//! the total carried from one to the next. The other grouping columns each have totals of their own.
//!
//! What is carried is what adding the days together from the first would hold at that day
//! ([`Total`]): exact sums and counts, ranks, the rows of each value, or the ordered sums of doubles
//! where the days' codes are in the order of the days.

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::total::Total;
use super::{Agg, At, Cells, ColId, Done, Engine, Env, FCtx, Halt, Node, V};
use crate::preview::limit;

/// Fewest cells it is worth it for.
const MIN_CELLS: usize = limit(32, 2);

/// Days gone through for each cell, at most, when the other grouping columns make many totals of
/// few days each.
const DAYS_PER_CELL: usize = 8;

/// The largest number a day or another value of the axis may have, each then having a double of its
/// own.
const MAX_NUMBER: f64 = 9_007_199_254_740_992.0;

/// The column named by `e`.
fn column(eng: &Engine<'_, '_>, e: &Expr) -> Option<ColId> {
    match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => eng.col_id(t, name),
        _ => None,
    }
}

/// The arguments of `e` when it calls one of `functions`.
fn called<'e>(e: &'e Expr, functions: &[&str]) -> Option<&'e [Option<Expr>]> {
    match e {
        Expr::Call { name, args, .. } if functions.iter().any(|f| name.eq_ignore_ascii_case(f)) => Some(args),
        _ => None,
    }
}

/// The column `c` when `e` is `c <= MAX(c)` (or `MAX(c) >= c`, `ISONORAFTER(c, MAX(c), DESC)`).
fn up_to_its_last(eng: &Engine<'_, '_>, e: &Expr) -> Option<ColId> {
    let last = |x: &Expr| match called(x, &["MAX"])? {
        [Some(c)] => column(eng, c),
        _ => None,
    };
    let (c, of) = match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "<=" => (column(eng, lhs)?, last(rhs)?),
        Expr::Binary { op, lhs, rhs, .. } if op == ">=" => (column(eng, rhs)?, last(lhs)?),
        _ => match called(e, &["ISONORAFTER"])? {
            [Some(c), Some(x), Some(Expr::Name { name, .. })] if name.eq_ignore_ascii_case("DESC") => {
                (column(eng, c)?, last(x)?)
            }
            _ => return None,
        },
    };
    (c == of).then_some(c)
}

impl Engine<'_, '_> {
    /// The column `c` when `e`, an argument of `CALCULATE`, keeps the values of `c` (or the rows of its
    /// table) up to the last one in the context, among all of them.
    fn running_axis(&self, e: &Expr, env: &Env) -> Option<ColId> {
        let Some(args) = called(e, &["FILTER"]) else {
            return up_to_its_last(self, e);
        };
        let [Some(src), Some(cond)] = args else {
            return None;
        };
        let c = up_to_its_last(self, cond)?;
        match called(src, &["ALL", "ALLSELECTED"])? {
            [Some(Expr::Name { name, .. })] => {
                let table = !env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
                (table && self.table_id(name) == self.col_table(c).ok()).then_some(c)
            }
            [Some(x)] => (column(self, x) == Some(c)).then_some(c),
            _ => None,
        }
    }

    /// `CALCULATE(args)` in every cell when it is a running total of one aggregation along a grouping
    /// column; [`Halt::Leave`]: something else.
    pub(super) fn running_node(
        &mut self,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let [Some(body), Some(filter)] = args else {
            return Err(Halt::Leave);
        };
        let n = cells.combos.len();
        if n < MIN_CELLS || at.row.is_some() {
            return Err(Halt::Leave);
        }
        let axis = self.running_axis(filter, &at.names.env).ok_or(Halt::Leave)?;
        let (agg, col) = self.direct_agg(body, &at.names.env, 0).ok_or(Halt::Leave)?;
        let mut here = at.level.axes.iter().filter(|(c, _)| *c == axis);
        let (Some((_, p)), None) = (here.next(), here.next()) else {
            return Err(Halt::Leave);
        };
        let p = *p;
        // (no other grouping column decides which days there are)
        if self.touched(filter, true, at)? != [p] {
            return Err(Halt::Leave);
        }
        let order = self.in_number_order(axis)?;
        let mut place = vec![u32::MAX; order.len()];
        for (k, code) in (0u32..).zip(&order) {
            *place.get_mut(*code as usize).ok_or(Halt::Leave)? = k;
        }
        // (a day the context leaves out is not the last one of its cell)
        let mut seen = vec![false; order.len()];
        for code in self.values_codes(&at.level.fc, axis, true)? {
            *seen.get_mut(code as usize).ok_or(Halt::Leave)? = true;
        }
        let day_of = |i: usize| -> Option<u32> {
            let code = *cells.combos.get(i)?.get(p)? as usize;
            place.get(code).copied().filter(|_| seen.get(code) == Some(&true))
        };
        let days: Vec<u32> = (0..n).map(day_of).collect::<Option<_>>().ok_or(Halt::Leave)?;
        let last = (0..n).max_by_key(|i| days.get(*i)).ok_or(Halt::Leave)?;

        // the context of the last day, without the cell's own filters: its days are every cell's
        let (mut fc, own) = self.in_cell(&at.deeper(), cells, last, |eng, s, own| {
            Ok((eng.calc_ctx(args, s)?, own.to_vec()))
        })?;
        let mut axes = Vec::new();
        for ((c, q), cols) in at.level.axes.iter().zip(&own) {
            if let Some(k) = fc.filters.iter().position(|f| Arc::ptr_eq(&f.cols, cols)) {
                if *q == p {
                    return Err(Halt::Leave);
                }
                fc.filters.remove(k);
                axes.push((*c, *q));
            }
        }
        self.swept((agg, col), &fc, (axis, &order, &days), &axes, cells)
    }

    /// The codes of the values of `c` in the order of their numbers, a blank being 0, before them all;
    /// [`Halt::Leave`]: some are not positive numbers.
    fn in_number_order(&mut self, c: ColId) -> Done<Vec<u32>> {
        let nums = self.nums(c)?;
        self.tick(nums.len())?;
        let mut days = Vec::with_capacity(nums.len());
        for (code, x) in (0u32..).zip(nums.iter()) {
            days.push(match x {
                Some(x) if *x > 0.0 && *x < MAX_NUMBER => (*x, code),
                None if code == 0 => (0.0, code),
                _ => return Err(Halt::Leave),
            });
        }
        days.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(days.into_iter().map(|(_, code)| code).collect())
    }

    /// `agg(col)` in `fc` for each cell over the days of `axis` up to its own, in the cell's values of
    /// `axes`. `order`: the codes of the days; `days`: the place there of each cell's.
    fn swept(
        &mut self,
        (agg, col): (Agg, ColId),
        fc: &FCtx,
        (axis, order, days): (ColId, &[u32], &[u32]),
        axes: &[(ColId, usize)],
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let n = cells.combos.len();
        let t = self.col_table(col)?;
        let reach = self.reach(fc, t)?;
        let mut cols = vec![axis];
        cols.extend(axes.iter().map(|(c, _)| *c));
        for (i, c) in cols.iter().enumerate() {
            let reaches = reach.get(self.col_table(*c)?).copied().unwrap_or(true);
            // (a row of several days would be added several times)
            if i == 0 && !reaches || reaches && self.group_lut(fc, t, *c)?.is_none() {
                return Err(Halt::Leave);
            }
        }
        let others: Vec<usize> = axes.iter().map(|(_, p)| *p).collect();
        let own = self.keys(&others, cells)?;
        let most = days.iter().max().map_or(0, |k| *k as usize).saturating_add(1);
        let order = order.get(..most).unwrap_or(order);
        let work = own.count.saturating_mul(order.len());
        if work > n.saturating_mul(DAYS_PER_CELL).max(order.len()) {
            return Err(Halt::Leave);
        }
        let plan = self.vector_plan(agg, col, fc, &cols)?.ok_or(Halt::Leave)?;
        if !Total::carries(agg, &plan.entry.acc) {
            return Err(Halt::Leave);
        }
        self.hold(&plan.entry, cells)?;
        let charge = self.charge_bytes(
            &|| format!("the running totals of {n} combinations"),
            n.saturating_mul(std::mem::size_of::<V>().saturating_add(16)),
        )?;
        cells.charges.push(charge);
        self.tick(work)?;
        // the cells of each total, by day
        let mut asked: Vec<(usize, u32, usize)> =
            days.iter().enumerate().map(|(i, k)| (own.at(i), *k, i)).collect();
        asked.sort_unstable();
        let mut out = vec![V::Blank; n];
        let mut combo = vec![0u32; cols.len()];
        for cells_of in asked.chunk_by(|a, b| a.0 == b.0) {
            let mine = cells_of.first().and_then(|(_, _, i)| cells.combos.get(*i));
            let mine = mine.ok_or(Halt::Leave)?;
            for (o, p) in combo.iter_mut().skip(1).zip(&others) {
                *o = *mine.get(*p).ok_or(Halt::Leave)?;
            }
            let mut total = Total::new(&plan.entry.acc);
            let mut done = 0usize;
            for same in cells_of.chunk_by(|a, b| a.1 == b.1) {
                let to = same.first().map_or(0, |(_, k, _)| *k as usize).saturating_add(1);
                for code in order.get(done..to).unwrap_or_default() {
                    if let Some(first) = combo.first_mut() {
                        *first = *code;
                    }
                    if let Some(g) = plan.group_of(&combo) {
                        total.add(agg, &plan.entry.acc, g);
                    }
                }
                done = to;
                let v = self.total_value(&total, agg, col, &plan.d, &plan.entry.acc)?;
                for (_, _, i) in same {
                    *out.get_mut(*i).ok_or(Halt::Leave)? = v.clone();
                }
            }
        }
        swept();
        Ok(Node::Values(out, None))
    }
}

#[cfg(test)]
thread_local! {
    /// The running totals computed so on this thread, for the tests.
    static SWEPT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::preview::general) fn swept_totals() -> usize {
    SWEPT.with(std::cell::Cell::get)
}

fn swept() {
    #[cfg(test)]
    SWEPT.with(|s| s.set(s.get().saturating_add(1)));
}

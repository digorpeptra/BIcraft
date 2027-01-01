//! Rows between limits in cells of a few kinds, in the plan by blocks (`docs/dev/engine.md`, "Rows between two limits"): the
//! products of each family ahead of this one. What is compared depends on the cell, but on what many cells share, so the
//! rows are put in order once for each kind of cell, not once for each cell. And `SUMX(…, [Sales] - me)`: a value that takes
//! one number of the cell from each row is a sum of the rows less so many times that number.
//!
//! Role: filter table row (fast-path)

use bicraft_env::seams::Seam;

use super::between::{Between, Limit, WORTH, took};
use super::group::{Added, units_told};
use super::*;

/// Cells for each kind of them, fewest: the rows of fewer are written for each cell in about the same time.
const CELLS_A_KIND: Seam = crate::preview::seam("batch::kinds::CELLS_A_KIND", 4, 1);

/// Whole numbers that a double holds, and so do their differences.
const HELD: f64 = 1e15;

/// Numbers by row, as whole ones or amounts in units (`true`), and the blanks.
struct Held {
    of: Vec<i64>,
    blank: Option<Vec<bool>>,
    units: bool,
}

impl Held {
    /// The values of `v` in `n` rows; `None`: others, some of which a double may not hold.
    fn of(v: &Column, n: usize) -> Option<Held> {
        let (of, blank) = Added::of(v, n, false).filter(|_| !v.fails())?;
        let (of, units) = match of {
            Added::Units(x) => (x, true),
            Added::Real(x) if x.iter().all(|x| x.fract() == 0.0 && x.abs() < HELD) => {
                (x.iter().map(|x| *x as i64).collect(), false)
            }
            _ => return None,
        };
        Some(Held { of, blank, units })
    }

    fn at(&self, i: usize) -> Option<i64> {
        let blank = self.blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
        self.of.get(i).copied().filter(|_| !blank)
    }

    /// The largest of them, signs aside (a blank has any number in its place).
    fn most(&self) -> u128 {
        let each = (0..self.of.len()).filter_map(|i| self.at(i));
        each.map(|x| u128::from(x.unsigned_abs())).max().unwrap_or(0)
    }
}

impl Run<'_, '_, '_> {
    /// The runs of `t` that each row of `f` keeps, for a `body` computed in their rows `rows`.
    pub(super) fn runs_for(
        &mut self,
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Between>> {
        if self.of_member_alone(body, rows, f)?
            && let Some(b) = self.between(t, f)?
        {
            return Ok(Some(b));
        }
        self.between_by_kind(t, (rows, body), f)
    }

    /// The rows of the filter `t` as runs, its table, what its conditions compare in a row, and `body` being told by the row and by what
    /// many rows of `f` have in common. `None`: other conditions, cells that all differ, or an error.
    fn between_by_kind(&mut self, t: &T, (rows, body): (Rows, &X), f: &Rc<Frame>) -> Out<Option<Between>> {
        let T::Filter(src, own, tests) = t else {
            return Ok(None);
        };
        let mut each = Vec::new();
        tests.iter().for_each(|x| filters::each_of(x, &mut each, 0));
        let (mut limits, mut equal): (Vec<Limit<'_>>, Vec<Limit<'_>>) = (Vec::new(), Vec::new());
        for x in each {
            let X::Cmp(op, _, sides) = x else {
                return Ok(None);
            };
            match self.of_member_and_row(*own, op, sides) {
                Some((of_row, of_frame, "=")) => equal.push(("=", of_row, of_frame)),
                Some((of_row, of_frame, op)) => limits.push((op, of_row, of_frame)),
                None => return Ok(None),
            }
        }
        if limits.is_empty() {
            return Ok(None);
        }
        // what tells the cells apart: their table, and what is computed in its rows
        let in_rows = self.needs(|r, n| {
            n.own_rows.extend([*own, rows]);
            for (_, x, _) in limits.iter().chain(&equal) {
                r.needs_x(x, &HashSet::new(), n);
            }
            r.needs_x(body, &HashSet::new(), n);
        });
        let mut parts = Vec::new();
        if in_rows.shown || !self.apart_by(f, &in_rows, &mut parts)? {
            return Ok(None);
        }
        let most = f.n.checked_div(CELLS_A_KIND.get()).unwrap_or(0);
        if self.one_of_each(f, &parts)?.0.n > most {
            return Ok(None);
        }
        let made = self.table(src, f)?;
        let rows_a_table = made.rel.n.div_ceil(made.count.max(1));
        if made.err.is_some() || made.count > most || rows_a_table.saturating_mul(f.n) < WORTH.get() {
            return Ok(None);
        }
        let of = self.table_of_rows(&made, f.n);
        parts.push((Arc::clone(&of), made.count));
        let (few, map) = self.one_of_each(f, &parts)?;
        if map.is_none() || few.n > most {
            return Ok(None);
        }
        let of = match made.count {
            1 => None,
            _ => Some(self.moved(&of, &self.map(&few, f)?)?),
        };
        let made = Tables { of, ..made };
        let (inner, t) = self.opened(made, *own, &few, &in_rows)?;
        let of = through(&t.of, &map);
        let found = self.runs_within((inner, Tables { of, ..t }), (limits, equal, Vec::new()), f)?;
        if found.is_some() {
            took(3);
        }
        Ok(found)
    }

    /// The rows of `t`, one table for all the rows of `f`, as a run that is the same for each of them.
    fn every_row(&mut self, t: &T, (rows, own): (Rows, &X), f: &Rc<Frame>) -> Out<Option<Between>> {
        // (a filter with a condition on the cell is as many tables as cells)
        if !self.needs(|r, n| r.needs_t(t, &HashSet::new(), n)).none()
            || !self.of_member_alone(own, rows, f)?
        {
            return Ok(None);
        }
        let made = self.table(t, f)?;
        let n = made.rel.n;
        if made.count != 1 || made.err.is_some() || n.saturating_mul(f.n) < WORTH.get() {
            return Ok(None);
        }
        let (inner, t) = self.opened(made, rows, f, &Needs::default())?;
        Ok(Some(Between {
            t,
            inner,
            order: Arc::new(pool::table(n, row_number)),
            runs: vec![(0, row_number(n)); f.n],
            by: None,
        }))
    }

    /// `SUMX` of a number of the row with one of the cell added to it or taken from it, over runs of rows: amounts, or whole numbers.
    /// `None`: another value, or sums that one row at a time may not hold.
    pub(super) fn summed_beside(
        &mut self,
        (of, rows): (&'static str, Rows),
        t: &T,
        body: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        // (whole numbers of an expression that is an amount by its type are turned into one: amounts are already)
        let (amount, body) = match body {
            X::Fun(k, xs) if self.known.is_amount(k) => (true, xs.first().unwrap_or(body)),
            _ => (false, body),
        };
        let X::Cmp(op @ ("+" | "-"), _, sides) = body else {
            return Ok(None);
        };
        if of != "SUMX" {
            return Ok(None);
        }
        let [a, b] = sides.as_ref();
        let mut reads = |x: &X| {
            let n = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
            n.rows.iter().any(|(k, _)| *k == rows) || n.whole.contains(&rows)
        };
        // (the sign of the number of the row, then of that of the cell)
        let less = if *op == "-" { -1 } else { 1 };
        let (own, beside, signs) = match (reads(a), reads(b)) {
            (true, false) => (a, b, (1, less)),
            (false, true) => (b, a, (less, 1)),
            _ => return Ok(None),
        };
        // (one that is the same in every cell is told with the rest of the row)
        if self.of_member_alone(body, rows, f)? {
            return Ok(None);
        }
        let b = match t {
            T::Filter(..) | T::Top(..) | T::Window(..) | T::Calc(..) | T::Slot(_) => {
                self.runs_for(t, (rows, own), f)?
            }
            _ => None,
        };
        let b = match b {
            None => self.every_row(t, (rows, own), f)?,
            b => b,
        };
        let Some(b) = b else {
            return Ok(None);
        };
        self.set_rows(rows, &b.inner, b.t.rel.clone());
        let (v, h) = (self.scalar(own, &b.inner)?, self.scalar(beside, f)?);
        let (Some(v), Some(h)) = (Held::of(&v, b.t.rel.n), Held::of(&h, f.n)) else {
            return Ok(None);
        };
        // (no sum of them may pass what an amount, or a double, holds: whose error it is, each asked by itself tells)
        let most = v.most().saturating_add(h.most());
        let most = most.saturating_mul(b.order.len().max(1) as u128);
        let limit = if v.units { i64::MAX as u128 } else { HELD as u128 };
        if v.units != h.units || amount && !v.units || most >= limit {
            return Ok(None);
        }
        self.step(
            b.order.len().saturating_add(f.n),
            b.order
                .len()
                .saturating_mul(16)
                .saturating_add(f.n.saturating_mul(8)),
        )?;
        // how much the rows before each place add up to, and how many of them are not blank
        let mut before = Vec::with_capacity(b.order.len().saturating_add(1));
        let (mut sum, mut some) = (0i64, 0u32);
        before.push((sum, some));
        for r in b.order.iter().looking() {
            if let Some(x) = v.at(*r as usize) {
                sum = sum.saturating_add(x);
                some = some.saturating_add(1);
            }
            before.push((sum, some));
        }
        let at = |p: u32| before.get(p as usize).copied().unwrap_or_default();
        let units = v.units;
        let made = built(f.n, |i| {
            let (from, to) = b.runs.get(i).copied().unwrap_or_default();
            let ((x, k), (y, m)) = (at(from), at(to));
            let held = h.at(i);
            // (a blank less a blank is none)
            let n = match held {
                Some(_) => to.saturating_sub(from),
                None => m.saturating_sub(k),
            };
            if n == 0 {
                return Ok(V::Blank);
            }
            let own = i128::from(y.saturating_sub(x)).saturating_mul(signs.0);
            let beside = i128::from(held.unwrap_or(0)).saturating_mul(i128::from(n));
            let sum = own.saturating_add(beside.saturating_mul(signs.1));
            match units {
                true => units_told("SUMX", sum, n.into(), None),
                false => Ok(V::Num(sum as f64)),
            }
        });
        took(4);
        Ok(Some(made))
    }
}

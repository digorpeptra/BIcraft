//! `PERCENTILE.INC` and `PERCENTILE.EXC` of a column of numbers by group (`docs/dev/engine.md`,
//! "Rows per value, medians and percentiles"; G490): one scan gives the rows of each value in every group, as for
//! `MEDIAN`, and
//! each group's percentile is selected among its values, which are not sorted.
//! Role: aggregate column value (fast-path)
//!
//! The scan does not depend on which percentile is asked: the median, the quartiles and the last
//! decile of a visual read the same one. The place of a percentile among the rows, and the number
//! between the two rows around it, are the general evaluator's ([`Nth::place`], [`Nth::between`]).

use bicraft_dax::ast::Expr;

use super::{Agg, ColId, Engine, Fail, Miss, Scope, V, dax_error, num, number_order};
use crate::preview::Nth;

impl Nth {
    /// `up` (`PERCENTILE.INC`, `PERCENTILEX.EXC`, …) at `k`.
    pub(super) fn new(up: &str, k: f64) -> Nth {
        Nth {
            k: k.to_bits(),
            exclusive: up.ends_with("EXC"),
            iterated: up.starts_with("PERCENTILEX"),
        }
    }

    pub(super) fn function(self) -> &'static str {
        match (self.iterated, self.exclusive) {
            (false, false) => "PERCENTILE.INC",
            (false, true) => "PERCENTILE.EXC",
            (true, false) => "PERCENTILEX.INC",
            (true, true) => "PERCENTILEX.EXC",
        }
    }

    /// Among `n` rows in the order of their numbers, the one (from 0) the percentile is at or just
    /// after, and how far it is towards the next (Excel's interpolation); `None`: out of range.
    pub(super) fn place(self, n: u64) -> Option<(u64, f64)> {
        let (k, n) = (f64::from_bits(self.k), n as f64);
        if n == 0.0 || !(0.0..=1.0).contains(&k) {
            return None;
        }
        let rank = if self.exclusive {
            if k < 1.0 / (n + 1.0) || k > n / (n + 1.0) {
                return None;
            }
            k * (n + 1.0) - 1.0
        } else {
            k * (n - 1.0)
        };
        let row = rank.floor();
        Some((row as u64, rank - row))
    }

    /// The number `part` of the way from `a` to `b`.
    pub(super) fn between(a: f64, b: f64, part: f64) -> f64 {
        a + part * (b - a)
    }

    /// The percentile of sorted `xs`; `None`: out of range.
    pub(in crate::preview) fn of_sorted(self, xs: &[f64]) -> Option<f64> {
        let (row, part) = self.place(xs.len() as u64)?;
        let i = usize::try_from(row).ok()?;
        let a = *xs.get(i)?;
        let b = xs.get(i.saturating_add(1)).copied().unwrap_or(a);
        Some(Nth::between(a, b, part))
    }

    /// The percentile of `xs`, in any order, found without sorting them; `None`: out of range.
    pub(super) fn among(self, xs: &mut [f64]) -> Option<f64> {
        let (row, part) = self.place(xs.len() as u64)?;
        let i = usize::try_from(row).ok().filter(|i| *i < xs.len())?;
        let (_, a, after) = xs.select_nth_unstable_by(i, |a, b| super::number_order(*a, *b));
        let next = after.iter().copied().min_by(|a, b| super::number_order(*a, *b));
        Some(Nth::between(*a, next.unwrap_or(*a), part))
    }

    pub(super) fn out_of_range<T>(self) -> Result<T, Fail> {
        dax_error(format!("{}(): the percentile is out of range", self.function()))
    }

    /// The percentile of the numbers `items`, each counted for some rows; blank without any.
    pub(super) fn of(self, mut items: Vec<(f64, u64)>) -> Result<V, Fail> {
        let rows = items.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
        if rows == 0 {
            return Ok(V::Blank);
        }
        let Some((row, part)) = self.place(rows) else {
            return self.out_of_range();
        };
        let Some((a, b)) = two_from(&mut items, row) else {
            // (past the last row)
            return self.out_of_range();
        };
        Ok(V::Num(Nth::between(a, b, part)))
    }
}

/// The number of the `row`-th row (from 0) of `items` in the order of the numbers, and that of the
/// next row (the same after the last one). Selected: each step keeps one side of a middle item, so
/// that the items are read about three times, not sorted. Zeros of either sign are ties, whose order
/// is that of `items`: with a negative one, they are sorted.
pub(super) fn two_from(items: &mut [(f64, u64)], row: u64) -> Option<(f64, f64)> {
    let by = |a: &(f64, u64), b: &(f64, u64)| number_order(a.0, b.0);
    if items.iter().any(|(x, _)| *x == 0.0 && x.is_sign_negative()) {
        items.sort_by(by);
        let mut end = 0u64;
        let at = items.iter().position(|(_, n)| {
            end = end.saturating_add(*n);
            row < end
        })?;
        let x = items.get(at)?.0;
        let next = items
            .get(at.saturating_add(1))
            .filter(|_| row.saturating_add(1) >= end);
        return Some((x, next.map_or(x, |(x, _)| *x)));
    }
    let mut left = items;
    // rows before `left`, and the least number after it
    let mut before = 0u64;
    let mut after: Option<f64> = None;
    while !left.is_empty() {
        let (low, at, high) = left.select_nth_unstable_by(left.len() / 2, by);
        let (x, n) = *at;
        let first = low.iter().map(|(_, n)| *n).fold(before, u64::saturating_add);
        let end = first.saturating_add(n);
        if row < first {
            after = Some(x);
            left = low;
        } else if row >= end {
            before = end;
            left = high;
        } else {
            let next = if row.saturating_add(1) < end {
                x
            } else {
                let least = high.iter().map(|(x, _)| *x).min_by(|a, b| number_order(*a, *b));
                least.or(after).unwrap_or(x)
            };
            return Some((x, next));
        }
    }
    None
}

impl Engine<'_, '_> {
    /// The aggregation `up(T[c], k)` is when its percentile is written in it and the column holds
    /// numbers only (`c`: the column, `k`: the second argument).
    pub(super) fn percentile_agg(&mut self, up: &str, c: ColId, k: &Expr) -> Option<Agg> {
        if !matches!(up, "PERCENTILE.INC" | "PERCENTILE.EXC") || !self.has_numbers(c) {
            return None;
        }
        let k = written(k).filter(|k| (0.0..=1.0).contains(k))?;
        Some(Agg::Percentile(Nth::new(up, k)))
    }

    /// Whether the column holds whole, Currency and decimal numbers only (blanks aside).
    fn has_numbers(&mut self, c: ColId) -> bool {
        self.col(c).is_ok_and(|d| d.only_numbers())
    }

    /// `up` of the column `c` in the context of `s` through the grouped scans, at `k`;
    /// `None`: the general evaluator answers, with its errors.
    pub(super) fn percentile_stored(
        &mut self,
        up: &str,
        c: ColId,
        k: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        if self.store.is_none() || !self.has_numbers(c) {
            return Ok(None);
        }
        // (evaluated here before the values are read, there after: only what gives the same)
        let k = match written(k) {
            Some(k) => k,
            None if self.pure_exprs(&[k]) => match self.scalar(k, s) {
                Ok(v) => match num(&v) {
                    Ok(k) => k.unwrap_or(0.0),
                    Err(_) => return Ok(None),
                },
                Err(Fail::Miss(Miss::Error(_))) => return Ok(None),
                Err(e) => return Err(e),
            },
            None => return Ok(None),
        };
        match self.aggregate_storage(Agg::Percentile(Nth::new(up, k)), c, s.fc) {
            Err(Fail::Miss(Miss::Error(_))) => Ok(None),
            r => r,
        }
    }

    /// The column `PERCENTILEX`'s expression `body` is when its table `src` is the column's whole
    /// table.
    pub(super) fn percentile_column(&mut self, src: &Expr, body: &Expr, s: &Scope) -> Option<ColId> {
        let Expr::Name { name, .. } = src else {
            return None;
        };
        if s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return None;
        }
        let t = self.table_id(name)?;
        // (its blank row has no number)
        self.own_column(body, t)
    }
}

/// The number an expression is written as (`0.9`).
fn written(e: &Expr) -> Option<f64> {
    match e {
        Expr::Number { text, .. } => num(&V::literal(text)?).ok().flatten(),
        _ => None,
    }
}

//! Columns made of an expression of one other column (`docs/dev/column-store.md`, "Columns made of an expression"):
//! `SELECTCOLUMNS(Sales, "start", LEFT(Sales[Order], 2))`, `ADDCOLUMNS(…, "hour",
//! HOUR(Sales[At]))`. The expression has one answer for each different value of the column: it is computed once
//! for each of those the rows hold, by blocks on the worker pool ([`super::ofone`]), the answers are numbered as
//! the values of a loaded column are, and each row has a number instead of a value of its own. What groups,
//! filters or counts the rows reads the numbers.
//!
//! The values are taken in the order the rows first have them, so that of texts the store holds as one the
//! first row's is kept, as in a column written row by row.
//!
//! Role: create column (fast-path)

use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan::pool;

use super::super::store::Values;
use super::super::{Fail, limit};
use super::ofone::{Item, OfOne};
use super::tuples::BLANK;
use super::{ColId, Engine, Scope, TabId};

/// Values a task computes.
const BLOCK: usize = limit(1 << 15, 16);

/// Fewest rows whose columns are made this way.
pub(super) const MIN_ROWS: usize = limit(4096, 4);

/// Values tried first: an expression left to the evaluator for half of them is left to it for all.
const TRIED: usize = limit(1 << 10, 16);

/// The values the rows hold, each once in the order the rows first have them; of two columns, the pairs.
struct Met<'a> {
    columns: Vec<(&'a Values, Arc<Vec<u32>>)>,
}

impl Met<'_> {
    /// The values of the places `from..to` of the one column, doubles read together where codes that follow one another
    /// have them (a blank is [`BLANK`]), and whether they are dates.
    fn doubles(&self, from: usize, to: usize) -> Option<(Vec<f64>, bool)> {
        let [(values, codes)] = self.columns.as_slice() else {
            return None;
        };
        let codes = codes.get(from..to)?;
        let first = *codes.first()? as usize;
        let follow = codes.iter().zip(first..).all(|(c, at)| *c as usize == at);
        if !follow {
            return None;
        }
        let mut out = vec![f64::from_bits(BLANK); codes.len()];
        values.doubles(first, &mut out).map(|date| (out, date))
    }

    /// Gives `f` the value at the place `i` of the first column, then of the second.
    #[inline]
    fn with<R>(&self, i: usize, f: impl FnOnce(Option<Item<'_>>, Option<Item<'_>>) -> R) -> R {
        let code = |at: usize| {
            let (values, codes) = self.columns.get(at)?;
            Some((*values, codes.get(i).copied()? as usize))
        };
        match (code(0), code(1)) {
            (Some((values, c)), None) => read(values, c, |a| f(a, Some(Item::Blank))),
            (Some((values, c)), Some((others, d))) => read(values, c, |a| read(others, d, |b| f(a, b))),
            _ => f(None, None),
        }
    }
}

/// Gives `f` the value of `code`, a text where it is stored.
#[inline]
fn read<R>(values: &Values, code: usize, f: impl FnOnce(Option<Item<'_>>) -> R) -> R {
    match values.text_in_place(code) {
        Some(t) => f(Some(Item::stored(t))),
        None => values.with(code, |v| f(Item::of_cell(v))),
    }
}

impl Engine<'_, '_> {
    /// `e` as an expression of one column of the table `t`, and that column.
    fn of_one_of(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<Option<(OfOne, ColId)>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut found = None;
        let of = self.of_one_column(e, s, &mut |eng, x| {
            let c = eng.own_column(x, t)?;
            (*found.get_or_insert(c) == c).then_some(false)
        })?;
        Ok(of.zip(found))
    }

    /// Whether `e` in the rows of the table `t` is computed from the values of one column where they are stored.
    pub(super) fn is_of_one(&mut self, e: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        Ok(self.of_one_of(e, t, s)?.is_some())
    }

    /// What `keep` makes of the value of `e` in the rows of the table `t` for each code of the one column it reads,
    /// `None` where the evaluator is to be asked for it; `None`: it is no expression of one column, or is left to the
    /// evaluator for most of them.
    pub(super) fn answers_by_code<T: Copy + Send>(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        keep: impl Fn(Item<'_>) -> Option<T> + Sync,
    ) -> Result<Option<Vec<Option<T>>>, Fail> {
        let Some((of, c)) = self.of_one_of(e, t, s)? else {
            return Ok(None);
        };
        let d = self.col(c)?;
        let n = d.values.len();
        if n < MIN_ROWS || !d.values.ready() {
            return Ok(None);
        }
        self.tick_scan(n)?;
        let codes: Vec<u32> = (0..n).filter_map(|c| u32::try_from(c).ok()).collect();
        let met = Met {
            columns: vec![(&d.values, Arc::new(codes))],
        };
        let answers = |from: usize, to: usize| {
            let mut room = String::new();
            let mut out = Vec::with_capacity(to.saturating_sub(from));
            if let Some((nums, date)) = met.doubles(from, to) {
                for x in &nums {
                    let v = match x.to_bits() {
                        BLANK => Item::Blank,
                        _ => Item::double(*x, date),
                    };
                    out.push(of.of(v, &mut room, &keep).flatten());
                }
                return out;
            }
            for i in from..to {
                out.push(met.with(i, |v, _| of.of(v?, &mut room, &keep).flatten()));
            }
            out
        };
        let some = TRIED.min(n);
        if answers(0, some).iter().filter(|v| v.is_none()).count() > some / 2 {
            return Ok(None);
        }
        let parts = pool::map(n.div_ceil(BLOCK), |b| {
            let from = b.saturating_mul(BLOCK);
            answers(from, from.saturating_add(BLOCK).min(n))
        });
        self.tick(0)?;
        Ok(parts.map(|parts| {
            let mut all = Vec::with_capacity(n);
            for p in parts {
                all.extend_from_slice(&p);
            }
            all
        }))
    }

    /// Whether the condition `e` in the rows of the table `t` holds for each code of the one column it reads; `None`:
    /// the evaluator is to be asked for some of them.
    pub(super) fn truths_by_code(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let told = self.answers_by_code(e, t, s, |v| v.truth())?;
        Ok(told.and_then(|t| t.into_iter().collect()))
    }
}

#[cfg(test)]
thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(super) fn set_made_off(off: bool) {
    OFF.with(|o| o.set(off));
}

#[cfg(test)]
pub(super) fn off() -> bool {
    OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
pub(super) fn off() -> bool {
    false
}

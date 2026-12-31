//! A condition that keeps the numbers of a column between two (`docs/dev/storage-engine.md`, "Limits on a column of many
//! numbers"): told by its two ends, found by asking the condition of some thirty numbers, where a filter by codes asks it
//! of every value of the column and a scan then looks each row up. The scan compares the ids of the rows, which follow
//! the numbers, and passes over the parts whose statistics leave them out.
//!
//! Role: filter value (fast-path)

use std::sync::{Arc, OnceLock};

use super::V;
use crate::preview::bound;
use crate::preview::store::ColData;
use crate::preview::whole;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::CellValue;

/// Values of a column from which its limits are told by their ends: a table of fewer stays in a core's cache.
pub(super) fn from() -> usize {
    #[cfg(test)]
    if LOW.with(std::cell::Cell::get) {
        return 64;
    }
    bound(1 << 17, 64)
}

#[cfg(test)]
thread_local! {
    /// Limits told by their ends, and scans that added the rows as they judged them, since they were counted.
    pub(super) static TOLD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static ADDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Whether [`from`] is as low as the columns of the tests need: the plan's comparisons ask for it.
    pub(super) static LOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A column of whole numbers, or of amounts, whose rows have ids that follow them.
#[derive(Clone)]
pub(super) struct InRows {
    data: Arc<ColData>,
    /// Its numbers one a row, unless the column's own ids follow them.
    rows: Option<Arc<bicraft_scan::ByValue>>,
}

/// See the module.
pub(super) struct Limits {
    of: InRows,
    /// The least and the greatest kept, as the column holds them (whole numbers, or units of an amount); none is where
    /// the first is past the last.
    ends: (i64, i64),
    blank: bool,
    /// The codes kept, for who reads them.
    codes: OnceLock<Arc<Vec<bool>>>,
}

/// The ids of the rows of a column that follow its numbers: the first that is one, what the id 0 stands for and the step
/// from one to the next.
type Even<'d> = (&'d bicraft_scan::Packed, u32, i64, i64);

impl InRows {
    /// `None`: the column holds something else, or its numbers are held by value alone.
    pub(super) fn new(data: &Arc<ColData>) -> Option<InRows> {
        let (_, amounts, wholes) = data.kinds();
        if data.values.kinds().none() || !(amounts || wholes) {
            return None;
        }
        let rows = match data.codes.affine() {
            Some(_) => None,
            None => data.derived.get().by_value.get()?.clone(),
        };
        let data = Arc::clone(data);
        Some(InRows { data, rows }).filter(|r| r.even().is_some())
    }

    pub(super) fn even(&self) -> Option<Even<'_>> {
        let (ids, first, base, step) = match (self.data.codes.affine(), &self.rows) {
            (Some((ids, base, step)), _) => (ids, bicraft_vertipaq::FIRST_DATA_ID, base, step),
            (None, Some(rows)) => match rows.summed() {
                (ids, bicraft_scan::IdValues::Affine { first, base, step }) => (ids, first, base, step),
                _ => return None,
            },
            (None, None) => return None,
        };
        // (the ids of a column whose numbers go down as they go up are left to its codes)
        (step > 0).then_some((ids, first, base, step))
    }

    /// Whether they are units of an amount.
    pub(super) fn amounts(&self) -> bool {
        self.data.kinds().1
    }

    /// Whether some row has no number, or may have none.
    fn blank(&self) -> bool {
        match &self.rows {
            Some(rows) => rows.blank(),
            None => self.data.codes.known_blank() != Some(false),
        }
    }

    /// Whether a double holds each of the whole numbers, or they are amounts, which are compared as doubles anyway.
    pub(super) fn doubles(&self) -> bool {
        let Some((ids, first, base, step)) = self.even() else {
            return false;
        };
        let number = |id: u32| step.checked_mul(i64::from(id)).and_then(|x| x.checked_add(base));
        let small = |id: u32| number(id).is_some_and(whole::is_small);
        self.amounts() || small(first) && small(ids.max_id().max(first))
    }
}

impl std::fmt::Debug for Limits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Limits{:?}", self.told())
    }
}

impl Limits {
    /// The numbers of `data` that `keeps`, a comparison `op` with one value, holds of. `None`: the column has no ids that follow
    /// its numbers, or `keeps` fails.
    pub(super) fn new(data: &Arc<ColData>, op: &str, keeps: impl Fn(&V) -> Option<bool>) -> Option<Limits> {
        let of = InRows::new(data)?;
        let amounts = of.amounts();
        let (ids, first, base, step) = of.even()?;
        let number = |id: u32| base.checked_add(step.checked_mul(i64::from(id))?);
        let value = |id: u32| {
            number(id).map(|x| {
                V::of_cell(&match amounts {
                    true => CellValue::Decimal(x),
                    false => CellValue::Int(x),
                })
            })
        };
        let last = ids.max_id().max(first);
        // the first id from which `is` stays true: it is false before
        let from = |is: &dyn Fn(&V) -> Option<bool>| -> Option<Option<u32>> {
            let (mut lo, mut hi) = (first, last);
            if !is(&value(hi)?)? {
                return Some(None);
            }
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                match is(&value(mid)?)? {
                    true => hi = mid,
                    false => lo = mid.checked_add(1)?,
                }
            }
            Some(Some(lo))
        };
        let (least, most) = match op {
            ">" | ">=" => (from(&keeps)?, Some(last)),
            "<" | "<=" => match from(&|v| keeps(v).map(|k| !k))? {
                Some(past) => (Some(first), past.checked_sub(1).filter(|id| *id >= first)),
                None => (Some(first), Some(last)),
            },
            _ => return None,
        };
        let ends = match (least.map(number), most.map(number)) {
            (Some(a), Some(b)) => (a?, b?),
            _ => (1, 0),
        };
        let blank = keeps(&V::Blank)?;
        #[cfg(test)]
        TOLD.with(|n| n.set(n.get().saturating_add(1)));
        Some(Limits {
            of,
            ends,
            blank,
            codes: OnceLock::new(),
        })
    }

    /// What both keep, of one column. `None`: they are of two.
    pub(super) fn and(&self, other: &Limits) -> Option<Limits> {
        Arc::ptr_eq(&self.of.data, &other.of.data).then(|| Limits {
            of: self.of.clone(),
            ends: (self.ends.0.max(other.ends.0), self.ends.1.min(other.ends.1)),
            blank: self.blank && other.blank,
            codes: OnceLock::new(),
        })
    }

    /// The same, blanks left out.
    pub(super) fn without_blank(self) -> Limits {
        Limits { blank: false, ..self }
    }

    pub(super) fn amounts(&self) -> bool {
        self.of.amounts()
    }

    pub(super) fn blank(&self) -> bool {
        self.blank
    }

    /// What tells them from others on the same column.
    pub(super) fn told(&self) -> (i64, i64, bool) {
        (self.ends.0, self.ends.1, self.blank)
    }

    /// Whether every row has a number that is kept, or is a blank kept.
    pub(super) fn keep_all(&self) -> bool {
        let Some((ids, first, base, step)) = self.of.even() else {
            return false;
        };
        let (most, ids) = (ids.max_id(), self.span().map(|s| s.ends));
        // (the least of a column written by its numbers is that of its first id)
        let least = step
            .checked_mul(i64::from(first))
            .and_then(|x| x.checked_add(base));
        (self.blank || !self.of.blank())
            && least.is_some_and(|x| self.ends.0 <= x)
            && ids.is_some_and(|(_, hi)| hi >= most)
    }

    /// The ids of the rows kept, for a scan. `None`: the ids are no more told, and the codes say it.
    pub(super) fn span(&self) -> Option<bicraft_scan::Span<'_>> {
        let (ids, first, base, step) = self.of.even()?;
        let (least, most) = self.ends;
        let below = if self.blank { first } else { 0 };
        let none = bicraft_scan::Span {
            ids,
            ends: (1, 0),
            below,
        };
        if least > most {
            return Some(none);
        }
        // (of ids that are one a step, the first not before the least and the last not past the greatest)
        let place = |x: i64| i128::from(x) - i128::from(base);
        let step = i128::from(step);
        let lo = place(least).div_euclid(step) + i128::from(place(least).rem_euclid(step) != 0);
        let hi = place(most).div_euclid(step).min(i128::from(ids.max_id()));
        let lo = lo.max(i128::from(first));
        match (u32::try_from(lo), u32::try_from(hi)) {
            (Ok(lo), Ok(hi)) if lo <= hi => Some(bicraft_scan::Span {
                ids,
                ends: (lo, hi),
                below,
            }),
            _ => Some(none),
        }
    }

    /// The rows kept by the codes of the column.
    pub(super) fn pred(&self) -> bicraft_scan::Pred<'_> {
        bicraft_scan::Pred {
            codes: self.of.data.codes.col(),
            allowed: self.codes(),
        }
    }

    /// Whether each code of the column is kept, told once.
    pub(super) fn codes(&self) -> &Arc<Vec<bool>> {
        self.codes.once(|| {
            let values = &self.of.data.values;
            let (least, most) = self.ends;
            let mut all = bicraft_scan::pool::filled(values.len(), |from, out: &mut [bool]| {
                let mut read = vec![0i64; out.len()];
                if values.numbers(from, &mut read) {
                    for (o, x) in out.iter_mut().zip(read) {
                        *o = least <= x && x <= most;
                    }
                }
            });
            for code in self.of.data.blank_codes() {
                if let Some(k) = all.get_mut(code) {
                    *k = self.blank;
                }
            }
            Arc::new(all)
        })
    }
}

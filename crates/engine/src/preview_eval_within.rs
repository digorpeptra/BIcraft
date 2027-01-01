//! The rows of each cell in the order of a column (`docs/dev/engine.md`, "Ranks and places in a group"; G643): the
//! next call of the same person, the last report of each task.
//! Role: evaluate measure cell (fast-path)
//!
//! `CALCULATE(MIN(Stay[Admitted]), ALLEXCEPT(Stay, Stay[Patient]), Stay[Admitted] > Out)`, `Out` a value of
//! the cell, keeps other rows in every cell: a filter context, and a scan, for each. The cells
//! differ by the bound alone. So one scan is grouped by what else tells them apart (the patient) and by the
//! column compared, the groups of each patient are put in the order of that column, and a cell
//! finds the groups between its bounds by bisection. Counts and exact sums are read as the difference
//! of two running totals; the least and the greatest from the ends; anything else folds the groups
//! between the bounds.
//!
//! `MAXX(TOPN(1, Report, Report[Day], DESC), Report[Done])` is the last group of the same list.
//!
//! What a bound is compared with has to be numbers or dates; texts and booleans, a second column
//! compared, a comparison that is not of a column with a value: the cells are evaluated as
//! before ([`Halt::Leave`]).

use std::sync::Arc;

use super::super::super::num;
use super::super::super::whole;
use super::super::{PredSet, Quick};
use super::percell::shown;
use super::{Agg, ColId, Done, Engine, FCtx, Halt, Lut, V, VecPlan, scan};
use crate::preview::currency;
use crate::preview::general::limits::{self, InRows};
use crate::preview::store::Kinds;

/// Groups the limits are held for whatever the rows.
const MOST_FEW: usize = 1 << 16;
/// The value of a cell, when its scan holds it as a number.
#[derive(Clone, Copy, Default)]
enum Read {
    #[default]
    No,
    Is(Quick),
}

/// The limits of a group no cell reads.
const NO_ROW: (f64, f64) = (f64::INFINITY, f64::NEG_INFINITY);

/// The numbers of a column that conditions compare with limits.
pub(super) enum Numbers {
    /// By code; a NaN is within none.
    Codes(Vec<f64>),
    /// Those the column's sums keep, one a row, and whether a blank is compared, as zero.
    Rows(Arc<scan::RealValues>, bool),
    /// Whole numbers or amounts whose rows have ids that follow them, and whether a blank is compared, as zero.
    Even(InRows, bool),
}

impl Numbers {
    /// As a scan reads them, `col` having the codes.
    pub(super) fn of<'a>(&'a self, col: scan::Col<'a>) -> Done<scan::Beside<'a>> {
        Ok(match self {
            Numbers::Codes(v) => scan::Beside::Codes(col, v),
            Numbers::Rows(v, blank) => scan::Beside::Rows(v.by_rows(), *blank),
            Numbers::Even(of, blank) => {
                let (ids, first, base, step) = of.even().ok_or(Halt::Leave)?;
                scan::Beside::Even(scan::Even {
                    ids,
                    first,
                    line: (base, step),
                    scale: if of.amounts() { currency::SCALE } else { 1.0 },
                    blank: *blank,
                })
            }
        })
    }

    /// Bytes made for the question alone.
    fn bytes(&self) -> usize {
        match self {
            Numbers::Codes(v) => v.len().saturating_mul(8),
            Numbers::Rows(..) | Numbers::Even(..) => 0,
        }
    }
}

/// Columns that group rows, the numbers compared, the limits of each group, and the group of each cell.
type Grouped = (
    Vec<(ColId, Arc<Lut>)>,
    Numbers,
    Vec<(f64, f64)>,
    Vec<Option<usize>>,
);

impl Engine<'_, '_> {
    /// Whether each row of the table of `c` has a number (`xs`, by the codes of `on`) within the limits of the group that `keys` put it in.
    fn rows_in_limits(
        &mut self,
        c: ColId,
        (fc, keys): (&FCtx, &[(ColId, Arc<Lut>)]),
        on: ColId,
        xs: &Numbers,
        limits: &[(f64, f64)],
    ) -> Done<Vec<bool>> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let compared = self.col(own.col)?;
        let parts = keys.iter().zip(&datas).map(|((_, l), d)| scan::KeyPart {
            codes: d.codes.col(),
            lut: l.map_codes(),
            card: l.card,
        });
        let key = scan::Key::new(parts.collect()).ok_or(Halt::Leave)?;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        scan::rows_between(n, &key, xs.of(compared.codes.col())?, limits).ok_or(Halt::Leave)
    }

    /// `agg(c)` for each group of `group_of`, over the rows seen in `fc` whose column `on` has a number (`xs`, by
    /// code) within the limits, both kept, of the group `keys` put them in.
    fn rows_beside(
        &mut self,
        (agg, c): (Agg, ColId),
        (fc, keys): (&FCtx, &[(ColId, Arc<Lut>)]),
        on: ColId,
        xs: &Numbers,
        (limits, group_of): (&[(f64, f64)], &[Option<usize>]),
    ) -> Done<Option<Vec<V>>> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let reach = self.reach(fc, t)?;
        let count = group_of.len();
        let mut base = fc.child();
        base.filters
            .retain(|f| reach.get(f.table).copied().unwrap_or(true));
        let mut p = self.pred(&base, t)?.unwrap_or_else(|| PredSet::all(n));
        let kept = self.rows_in_limits(c, (fc, keys), on, xs, limits)?;
        p.mask(Arc::new(kept));
        let entry = self
            .compute_with(agg, c, &d, n, Some(p), keys)?
            .ok_or(Halt::Leave)?;
        beside_hit();
        self.tick(count)?;
        // (a number for each group, as most aggregations have: read by every thread)
        let plan = VecPlan {
            agg,
            c,
            d: Arc::clone(&d),
            entry: Arc::new(entry),
            pos: Vec::new(),
        };
        let group = |i: usize| group_of.get(i).copied().flatten();
        let quick = scan::pool::table(count, |i| plan.quick(group(i)).map_or(Read::No, Read::Is));
        if !quick.iter().any(|q| matches!(q, Read::No)) {
            let value = |q: Read| match q {
                Read::Is(q) => shown(q),
                Read::No => V::Blank,
            };
            return Ok(Some(quick.into_iter().map(value).collect()));
        }
        let entry = &plan.entry;
        let mut out = Vec::with_capacity(count);
        for g in group_of.iter().copied() {
            out.push(match g {
                Some(g) => self.value_of(agg, c, &d, entry, g)?,
                None => V::Blank,
            });
        }
        Ok(Some(out))
    }

    /// `agg(c)` in `fc` for each of the rows that have the codes `codes` of the columns `cols`, over the rows of its
    /// table whose own column `on` is within the limits, both kept, that go with the codes. `None`: two of them
    /// see the same rows, or a row is seen through several members, or the numbers are not those of doubles.
    pub(in crate::preview::general) fn aggregate_beside(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: ColId,
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<V>>, super::super::super::Fail> {
        self.aggregate_beside_numbers((agg, c), fc, (cols, codes), (on, None), own_limits)
    }

    /// [`Engine::aggregate_beside`], what is within the limits being the number `xs` gives for each code of `on` (`None`: its
    /// own; a NaN is within none).
    pub(in crate::preview::general) fn aggregate_beside_numbers(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<V>>, super::super::super::Fail> {
        match self.beside_codes((agg, c), fc, (cols, codes), on, own_limits) {
            Ok(v) => Ok(v),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// Which rows of the table of `c` have a member of `c` whose number, `numbers` by its code, is within the limits, both kept, of the
    /// one of `own_limits` whose codes `codes` of the columns `cols` they have. `None`: as [`Engine::aggregate_beside`] says.
    pub(in crate::preview::general) fn rows_of_members_within(
        &mut self,
        c: ColId,
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        numbers: Vec<f64>,
        own_limits: &[(f64, f64)],
    ) -> Result<Option<Vec<bool>>, super::super::super::Fail> {
        let made = self.grouped_beside(c, fc, (cols, codes), (c, Some(numbers)), own_limits);
        let made = made.and_then(|found| match found {
            Some((keys, xs, limits, _)) => self.rows_in_limits(c, (fc, &keys), c, &xs, &limits).map(Some),
            None => Ok(None),
        });
        match made {
            Ok(v) => Ok(v),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    fn beside_codes(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        on: (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Done<Option<Vec<V>>> {
        let column = on.0;
        match self.grouped_beside(c, fc, (cols, codes), on, own_limits)? {
            Some((keys, xs, limits, group_of)) => {
                self.rows_beside((agg, c), (fc, &keys), column, &xs, (&limits, &group_of))
            }
            None => Ok(None),
        }
    }

    /// The columns `cols` as they group the rows of the table of `c`, the numbers compared, the limits of each group and the group of
    /// each of `own_limits`.
    fn grouped_beside(
        &mut self,
        c: ColId,
        fc: &FCtx,
        (cols, codes): (&[ColId], &[Arc<Vec<u32>>]),
        (on, numbers): (ColId, Option<Vec<f64>>),
        own_limits: &[(f64, f64)],
    ) -> Done<Option<Grouped>> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        if self.col_table(on)? != t || cols.contains(&on) {
            return Ok(None);
        }
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::with_capacity(cols.len());
        for g in cols {
            let l = self.group_lut(fc, t, *g)?.filter(|l| !l.numbers_rows());
            keys.push((*g, l.ok_or(Halt::Leave)?));
        }
        let groups = keys
            .iter()
            .try_fold(1usize, |all, (_, l)| all.checked_mul(l.card.max(1)))
            .filter(|g| *g <= n.max(MOST_FEW))
            .ok_or(Halt::Leave)?;
        let numbers = match numbers {
            None => self.numbers_beside(on, None)?,
            Some(xs) => Some(Numbers::Codes(xs)),
        };
        let Some(xs) = numbers else {
            return Ok(None);
        };
        let what = move || format!("the limits of {groups} groups and the rows within them");
        let bytes = groups.saturating_mul(16).saturating_add(n);
        let _held = self.charge_bytes(&what, bytes.saturating_add(xs.bytes()))?;
        let mut limits = vec![NO_ROW; groups];
        let mut met = vec![false; groups];
        let mut group_of = Vec::with_capacity(own_limits.len());
        for (i, of) in own_limits.iter().enumerate() {
            let digits = keys
                .iter()
                .zip(codes)
                .map(|((_, l), k)| (l.card.max(1), k.get(i).copied().unwrap_or(0)));
            // (a code past its column's: no row has it)
            let group = key_of(digits).and_then(|k| usize::try_from(k).ok());
            group_of.push(group);
            if let Some(g) = group
                && let (Some(slot), Some(met)) = (limits.get_mut(g), met.get_mut(g))
            {
                if std::mem::replace(met, true) {
                    return Ok(None);
                }
                *slot = *of;
            }
        }
        Ok(Some((keys, xs, limits, group_of)))
    }

    /// The number a condition compares for each code of a column whose codes give those of `on` through
    /// `map`; `None`: not numbers a double holds.
    pub(super) fn numbers_beside(&mut self, on: ColId, map: Option<&[u32]>) -> Done<Option<Numbers>> {
        let d = self.col(on)?;
        if d.values.texts() {
            return Ok(None);
        }
        let of = self.col_table(on)?;
        // (a condition keeps values the column has: see [`Engine::within`])
        let blank = self.blank_code_kept(&d)? || self.has_blank_row(of)?;
        self.tick(d.values.len())?;
        d.values.ready();
        // (the numbers that the column's sums keep: one a row where a value is met about once)
        let (len, n) = (d.values.len(), d.codes.len());
        let kinds = d.values.kinds();
        let real = !kinds.none() && kinds.all(Kinds::REAL);
        if real && map.is_none() && scan::RealValues::by_row(n, len) {
            let alone = || d.values.blank_codes().iter().all(|c| *c == 0);
            if blank || alone() {
                let nums = self.nums(on)?;
                if let Some(rows) = self.real_values(&d, &nums, n)?.filter(|v| v.by_rows().len() == n) {
                    return Ok(Some(Numbers::Rows(rows, blank)));
                }
            }
        }
        // (of many whole numbers or amounts, no table of them all)
        if map.is_none()
            && !real
            && len >= limits::from()
            && (d.codes.affine().is_some() || self.numbers_in_rows(&d, n, 1))
            && let Some(of) = InRows::new(&d).filter(InRows::doubles)
        {
            return Ok(Some(Numbers::Even(of, blank)));
        }
        let number = |code: usize| match V::of_code(&d.values, u32::try_from(code).unwrap_or(0)) {
            V::Blank if code == 0 && !blank => f64::NAN,
            V::Blank => 0.0,
            v @ (V::Num(_) | V::Date(_) | V::Cur(_)) => num(&v).ok().flatten().unwrap_or(f64::NAN),
            _ => f64::NAN,
        };
        let xs: Vec<f64> = if kinds.numbers() && !kinds.none() && !kinds.any(Kinds::CURRENCY) {
            // (kept with the column too, sooner read than its values one by one)
            let nums = self.nums(on)?;
            scan::pool::table(len, |code| match nums.get(code).copied().flatten() {
                Some(x) if real || !whole::is_past(x) => x,
                Some(_) => f64::NAN,
                None if code == 0 && !blank => f64::NAN,
                None => 0.0,
            })
        } else {
            scan::pool::table(len, number)
        };
        if xs.iter().skip(1).any(|x| !x.is_finite()) {
            return Ok(None);
        }
        Ok(Some(Numbers::Codes(match map {
            None => xs,
            Some(map) => {
                let of = |code: &u32| xs.get(*code as usize).copied().unwrap_or(f64::NAN);
                map.iter().map(of).collect()
            }
        })))
    }
}

/// One number for codes, each below its column's number of codes.
fn key_of(codes: impl Iterator<Item = (usize, u32)>) -> Option<u64> {
    let mut key = 0u64;
    for (card, code) in codes {
        if code as usize >= card {
            return None;
        }
        key = key
            .checked_mul(u64::try_from(card).ok()?)?
            .checked_add(u64::from(code))?;
    }
    Some(key)
}

#[cfg(test)]
thread_local! {
    static BESIDE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Expressions whose rows were kept beside a value of their group so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn beside_hits() -> usize {
    BESIDE.with(std::cell::Cell::get)
}

/// One more expression.
fn beside_hit() {
    #[cfg(test)]
    BESIDE.with(|h| h.set(h.get() + 1));
}

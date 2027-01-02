//! What the aggregations that need every value of a group (a median, a percentile, a deviation, a
//! sum of doubles) read from the rows of each value (`docs/dev/column-store.md`, "Rows per value, medians and percentiles";
//! G490): a histogram, or lists where most of its places would be empty.
//! Role: aggregate column value (fast-path)
//!
//! The values are added in the order of their codes, as the general evaluator adds them, so to the
//! same bits whichever form holds them. The first cell that reads a scan computes every group's
//! result, by several threads, and they are kept with the scan: asked again, no value is read.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use bicraft_vertipaq::CellValue;

use super::super::{V, as_num, held_codes, spread};
use super::{Acc, Agg, ColData, ColId, Engine, Entry, Fail, Lut, VecPlan, hist_card, numbered, scan};
use crate::preview::{Nth, currency, limit};

/// Places of a histogram a core's cache holds, so that counting a row in one is nothing.
const CACHED_PLACES: usize = limit(1 << 19, 64);
/// Places whose allocation and reading take as long as lists of no row; two fewer a row.
const PLACES_ALONE: usize = limit(1 << 21, 256);
/// Codes of a column past which the histogram of one group is larger than the part of a scan that
/// is counted in cache.
const CACHED_CODES: usize = limit(1 << 15, 32);
/// Aggregations whose results a scan keeps: a parameter that moves a percentile asks for others.
const KEPT: usize = 8;
/// Values read by a task that computes results.
const TASK_VALUES: usize = 1 << 13;

/// Each group's result (`None`: an error, which the cell that reads it reports).
type Results = Arc<Vec<Option<V>>>;

/// The results kept with a scan, by aggregation.
#[derive(Debug, Default)]
pub(in crate::preview::general) struct Found(Mutex<Vec<(Agg, Results)>>);

impl Found {
    fn of(&self, agg: Agg) -> Option<Results> {
        let held = self.0.lock().ok()?;
        held.iter().find(|(a, _)| *a == agg).map(|(_, r)| Arc::clone(r))
    }

    fn keep(&self, agg: Agg, r: &Results) {
        if let Ok(mut held) = self.0.lock() {
            if held.len() >= KEPT {
                held.remove(0);
            }
            held.push((agg, Arc::clone(r)));
        }
    }
}

/// What a scan that gives [`Numbers`] is asked as: a percentile no query asks for, since a deviation reads
/// other states ([`Agg::state`]).
pub(super) const NUMBERS: Agg = Agg::Percentile(Nth {
    k: u64::MAX,
    exclusive: false,
    iterated: false,
    zeros: false,
});

/// The largest whole number whose sum with another such one a double holds.
const WHOLE: f64 = (1u64 << 52) as f64;

/// The numbers of each group in no order, as integers in the order of the numbers.
pub(in crate::preview::general) struct Numbers {
    values: scan::GroupedValues,
    /// They are Currency values (1/10 000 units), not the bits of doubles ([`ordered_bits`]).
    currency: bool,
}

/// The bits of `x` as an integer that orders doubles as they are ordered (an infinity too; no NaN, nor a
/// negative zero, which is before the other one here and its equal there).
fn ordered_bits(x: f64) -> i64 {
    let bits = x.to_bits() as i64;
    bits ^ (((bits >> 63) as u64) >> 1) as i64
}

/// The double of [`ordered_bits`].
fn of_ordered_bits(bits: i64) -> f64 {
    f64::from_bits((bits ^ (((bits >> 63) as u64) >> 1) as i64) as u64)
}

impl Numbers {
    pub(super) fn groups(&self) -> usize {
        self.values.groups()
    }

    pub(super) fn len(&self) -> usize {
        self.values.len()
    }

    pub(super) fn bytes(&self) -> usize {
        self.values.bytes()
    }

    pub(super) fn held(&self, g: usize) -> usize {
        self.values.held(g)
    }

    /// The median or the percentile `agg` of the groups `of` together, as [`spread`] computes it.
    pub(super) fn result(&self, agg: Agg, of: &[usize]) -> Result<V, Fail> {
        let mut lists: Vec<&[i64]> = Vec::with_capacity(of.len());
        of.iter().for_each(|g| self.values.lists(*g, &mut lists));
        let held = lists.iter().map(|l| l.len()).sum::<usize>() as u64;
        let two = placed(agg, held)?.and_then(|k| scan::nth_of(&lists, usize::try_from(k).ok()?));
        told(agg, self.currency, held, two)
    }
}

/// Among `rows` rows in the order of their numbers, the place of the one that the median or the percentile `agg` is at, or just
/// after; `None`: there are no rows.
fn placed(agg: Agg, rows: u64) -> Result<Option<u64>, Fail> {
    match agg {
        _ if rows == 0 => Ok(None),
        Agg::Median => Ok(Some(rows.saturating_sub(1) / 2)),
        Agg::Percentile(nth) => match nth.place(rows) {
            Some((row, _)) => Ok(Some(row)),
            None => nth.out_of_range(),
        },
        _ => super::internal(),
    }
}

/// The median or the percentile `agg` of `rows` rows, `two` the number at its place ([`placed`]) and the one after it: amounts in
/// units (`currency`), or doubles ([`ordered_bits`]).
fn told(agg: Agg, currency: bool, rows: u64, two: Option<(i64, i64)>) -> Result<V, Fail> {
    if rows == 0 {
        return Ok(V::Blank);
    }
    match agg {
        Agg::Median => {
            let odd = rows % 2 == 1;
            let Some((a, b)) = two else {
                return super::internal();
            };
            if currency {
                let x = match odd {
                    true => Some(i128::from(a)),
                    false => currency::div_wide(i128::from(a).saturating_add(i128::from(b)), 2),
                };
                return Ok(V::amount_of(x)?);
            }
            let (a, b) = (of_ordered_bits(a), of_ordered_bits(b));
            Ok(V::Num(if odd { a } else { (a + b) / 2.0 }))
        }
        Agg::Percentile(nth) => {
            let (Some((_, part)), Some((a, b))) = (nth.place(rows), two) else {
                return nth.out_of_range();
            };
            let number = |x: i64| match currency {
                true => as_num(&CellValue::Decimal(x)).unwrap_or(0.0),
                false => of_ordered_bits(x),
            };
            Ok(V::Num(Nth::between(number(a), number(b), part)))
        }
        _ => super::internal(),
    }
}

/// Codes of a column from which the median of the rows counted for each is looked for by every worker.
const MANY_CODES: usize = limit(1 << 16, 64);

/// [`spread`] of the rows that `counts` has for each code: a median or a percentile over many of them is selected on every
/// thread, without a list of them all.
pub(in crate::preview::general) fn spread_of(
    agg: Agg,
    d: &ColData,
    nums: Option<&[Option<f64>]>,
    counts: &[u64],
) -> Result<V, Fail> {
    let part = match agg {
        Agg::Median => Some(0.5),
        Agg::Percentile(nth) => Some(f64::from_bits(nth.k)),
        _ => None,
    };
    let Some(part) = part.filter(|_| counts.len() >= MANY_CODES) else {
        return spread(agg, d, nums, held_codes(counts));
    };
    // (a number whose place or sum these integers do not tell, as in [`Engine::numbers_by_group`])
    let (other, whole) = (AtomicBool::new(false), d.kinds().2);
    let item = |code: usize| {
        let rows = counts.get(code).copied().filter(|n| *n > 0)?;
        let x = match nums {
            Some(nums) => {
                let x = nums.get(code).copied().flatten()?;
                if is_other(x, whole) {
                    other.store(true, Relaxed);
                }
                ordered_bits(x)
            }
            None => match d.values.cell(code).as_ref() {
                CellValue::Decimal(x) => *x,
                CellValue::Null => return None,
                _ => {
                    other.store(true, Relaxed);
                    return None;
                }
            },
        };
        Some((x, rows))
    };
    let place = |rows: u64| placed(agg, rows).ok().flatten();
    let found = scan::nth_counted(counts.len(), item, part, place);
    if other.into_inner() {
        return spread(agg, d, nums, held_codes(counts));
    }
    let (rows, two) = found.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
    told(agg, nums.is_none(), rows, two)
}

/// Whether the integers that order doubles ([`ordered_bits`]) do not tell the place of `x` or its sum with another number: a NaN, a negative
/// zero, a whole number past 2^52 where the column holds some (`whole`).
fn is_other(x: f64, whole: bool) -> bool {
    x.is_nan() || (x == 0.0 && x.is_sign_negative()) || (whole && x.abs() > WHOLE)
}

/// Whether lists of the values each group holds cost less than a histogram of `groups` groups by
/// `card` codes over a table of `rows` rows (`counts_micro` in `bicraft-scan` times both). They do when
/// its places are more than a cache holds, and either most of them would be empty or the rows cannot
/// be counted a few groups at a time.
pub(super) fn lists_cost_less(groups: usize, card: usize, rows: usize) -> bool {
    let places = groups.saturating_mul(card);
    let alone = PLACES_ALONE.saturating_sub(rows.saturating_mul(2));
    places > CACHED_PLACES.max(alone) && (card > CACHED_CODES || places > rows)
}

/// The lists `k` of finer groups added into the histogram of `coarse` groups, `map` the group of
/// each; `None`: a scan of the rows costs less.
pub(super) fn lists_together(k: &scan::ValueCounts, map: &[usize], coarse: usize) -> Option<scan::Histogram> {
    let card = hist_card(coarse, k.card())?;
    if coarse.saturating_mul(card) > k.len().saturating_mul(2) {
        return None;
    }
    let mut out = scan::Histogram::new(coarse, card, usize::MAX)?;
    for (f, g) in map.iter().enumerate() {
        let from = g.checked_mul(card)?;
        let into = out.counts.get_mut(from..from.checked_add(card)?)?;
        for (code, n) in k.group(f) {
            if let Some(o) = into.get_mut(code as usize) {
                *o = o.wrapping_add(n);
            }
        }
    }
    Some(out)
}

impl Engine<'_, '_> {
    /// Whether `agg` of the column `d` of `rows` rows by `keys` is selected among the numbers of each
    /// group, where the rows of each value would be lists.
    pub(super) fn numbers_serve(
        &self,
        agg: Agg,
        d: &ColData,
        rows: usize,
        keys: &[(ColId, Arc<Lut>)],
    ) -> bool {
        if !matches!(agg, Agg::Median | Agg::Percentile(_)) || keys.is_empty() {
            return false;
        }
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        let groups = numbered::product(&cards).unwrap_or(usize::MAX);
        let card = d.values.len();
        let (some, all, _) = d.kinds();
        (hist_card(groups, card).is_none() || lists_cost_less(groups, card, rows))
            && if some { all } else { d.only_numbers() }
    }

    /// The numbers of `d`, the column `c`, in the groups of `key`; `None`: a value among them whose place or
    /// sum the integers they are read as do not tell (a NaN, a negative zero, a whole number past
    /// 2^52), or no room.
    pub(super) fn numbers_by_group(
        &mut self,
        (sel, key): (&scan::Selection<'_>, &scan::Key<'_>),
        c: ColId,
        d: &ColData,
        rows: usize,
    ) -> Result<Option<Numbers>, Fail> {
        let groups = key.groups();
        if rows.saturating_add(groups).saturating_mul(8) > super::MAX_ENTRY_BYTES {
            return Ok(None);
        }
        let what = move || format!("the numbers of {groups} groups over {rows} rows");
        let Some(_held) = self.room_for(&what, rows.saturating_mul(32)) else {
            return Ok(None);
        };
        let failed = || Fail::Unsupported("a storage scan failed".into());
        let (currency, _, whole) = d.kinds();
        let values = if currency {
            let Some(of) = self.cur_codes(d) else {
                return Ok(None);
            };
            scan::grouped_values(sel, key, d.codes.col(), |code| {
                of.get(code as usize).copied().flatten()
            })
        } else if groups == 1
            && let Some(held) = d.derived.get().reals.get().cloned().flatten()
            && held.rows() == rows
            && held.keeps_every_row()
            && (!whole || held.under(52))
        {
            // (one cell of numbers that their sums read one a row: no table of the column's values is looked into)
            scan::kept_values(sel, |from, len, some, out| {
                let mut numbers = Vec::with_capacity(len);
                let read = match some {
                    None => held.rows_at(from, len, &mut numbers),
                    Some(some) => {
                        held.gather_rows(from, len, some, &mut numbers);
                        numbers.as_slice()
                    }
                };
                let present = read.iter().filter_map(|x| scan::RealValues::present(*x));
                out.extend(present.map(ordered_bits));
            })
        } else {
            let of = self.nums(c)?;
            let other = AtomicBool::new(false);
            let values = scan::grouped_values(sel, key, d.codes.col(), |code| {
                let x = of.get(code as usize).copied().flatten()?;
                if is_other(x, whole) {
                    other.store(true, Relaxed);
                }
                Some(ordered_bits(x))
            });
            if other.into_inner() {
                return Ok(None);
            }
            values
        };
        let values = values.ok_or_else(failed)?;
        #[cfg(test)]
        super::NUMBERED.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some(Numbers { values, currency }))
    }

    /// The rows of each value of `d` in the groups of `key`, as lists; `None`: they do not fit in what
    /// the query may use, or in a kept scan.
    pub(super) fn value_lists(
        &mut self,
        (sel, key): (&scan::Selection<'_>, &scan::Key<'_>),
        d: &ColData,
        rows: usize,
    ) -> Result<Option<scan::ValueCounts>, Fail> {
        let groups = key.groups();
        let what = move || format!("the values of {groups} groups over {rows} rows");
        let Some(_held) = self.room_for(&what, rows.saturating_mul(24)) else {
            return Ok(None);
        };
        let counts = scan::value_counts(sel, key, d.codes.col(), d.values.len())
            .ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        if counts.bytes() > super::MAX_ENTRY_BYTES {
            return Ok(None);
        }
        #[cfg(test)]
        super::COUNTS.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some(counts))
    }

    /// `agg(c)` of group `g` of the scan `e`, whose state is the rows of each value: from the results
    /// kept with it, made for every group the first time.
    pub(super) fn found_value(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        e: &Entry,
        g: usize,
    ) -> Result<V, Fail> {
        let (groups, values, found) = match &e.acc {
            Acc::Hist(h, found) => (h.counts.len() / h.card.max(1), h.counts.len(), found),
            Acc::Counts(k, found) => (k.groups(), k.len(), found),
            Acc::Numbers(x, found) => (x.groups(), x.len(), found),
            _ => return super::internal(),
        };
        let known = match found.of(agg) {
            Some(r) => Some(r),
            None if groups < 2 => None,
            None => self.every_result(agg, c, d, &e.acc, (groups, values), found)?,
        };
        if let Some(Some(v)) = known.as_ref().and_then(|r| r.get(g)) {
            return Ok(v.clone());
        }
        let nums = self.spread_nums(agg, c, d)?;
        result(agg, d, nums.as_deref().map(Vec::as_slice), &e.acc, g)
    }

    /// The codes that group `g` of `plan` holds and the rows of each; `None`: its scan holds something else.
    pub(in crate::preview::general) fn codes_held(
        plan: &VecPlan,
        g: Option<usize>,
    ) -> Option<Vec<(u32, u64)>> {
        match (&plan.entry.acc, g) {
            (Acc::Hist(..) | Acc::Counts(..), None) => Some(Vec::new()),
            (Acc::Hist(h, _), Some(g)) => Some(held_codes(h.group(g)).collect()),
            (Acc::Counts(k, _), Some(g)) => Some(k.group(g).collect()),
            _ => None,
        }
    }

    /// Of each of `asks` its own aggregation of a group of `plan` (`None`: no group), where these are all read from the
    /// rows of every value: one scan for places that differ, and no group read for a place that it was not asked. `None`: its scan holds
    /// something else.
    pub(in crate::preview::general) fn groups_at(
        &mut self,
        plan: &VecPlan,
        asks: &[(Agg, Option<usize>)],
    ) -> Result<Option<Vec<Result<V, Fail>>>, Fail> {
        let (d, acc) = (&*plan.d, &plan.entry.acc);
        if !matches!(acc, Acc::Hist(..) | Acc::Counts(..) | Acc::Numbers(..)) {
            return Ok(None);
        }
        let Some((first, _)) = asks.first() else {
            return Ok(Some(Vec::new()));
        };
        let nums = self.spread_nums(*first, plan.c, d)?;
        let nums = nums.as_deref().map(Vec::as_slice);
        let values = match acc {
            Acc::Hist(h, _) => h.counts.len(),
            Acc::Counts(k, _) => k.len(),
            Acc::Numbers(x, _) => x.len(),
            _ => 0,
        };
        self.tick(values.saturating_add(asks.len()))?;
        let one = |(agg, g): &(Agg, Option<usize>)| match g {
            None => Ok(V::Blank),
            Some(g) => result(*agg, d, nums, acc, *g),
        };
        let tasks = (values / TASK_VALUES).clamp(1, asks.len());
        let step = asks.len().div_ceil(tasks);
        let parts = scan::pool::map(asks.len().div_ceil(step), |i| {
            let from = i.saturating_mul(step);
            let own = asks.get(from..from.saturating_add(step).min(asks.len()));
            own.unwrap_or_default()
                .iter()
                .map(|a| one(a).ok())
                .collect::<Vec<_>>()
        });
        let parts = parts.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        // (an error is made again where it is told)
        let made = parts.into_iter().flatten().zip(asks);
        Ok(Some(made.map(|(v, a)| v.map_or_else(|| one(a), Ok)).collect()))
    }

    /// The result of each of `groups` groups, kept in `found`; `None`: no room for them.
    fn every_result(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        acc: &Acc,
        (groups, values): (usize, usize),
        found: &Found,
    ) -> Result<Option<Results>, Fail> {
        let nums = self.spread_nums(agg, c, d)?;
        let bytes = groups.saturating_mul(std::mem::size_of::<Option<V>>());
        if !self.keep_soft(&move || format!("the results of {groups} groups"), bytes) {
            return Ok(None);
        }
        self.tick(values)?;
        let nums = nums.as_deref().map(Vec::as_slice);
        let tasks = (values / TASK_VALUES).clamp(1, groups);
        let step = groups.div_ceil(tasks);
        let parts = scan::pool::map(groups.div_ceil(step), |i| {
            let from = i.saturating_mul(step);
            (from..from.saturating_add(step).min(groups))
                .map(|g| result(agg, d, nums, acc, g).ok())
                .collect::<Vec<_>>()
        });
        let all: Results = Arc::new(
            parts
                .ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?
                .concat(),
        );
        found.keep(agg, &all);
        Ok(Some(all))
    }

    /// `agg(c)` of the rows of `groups` groups of `k` together.
    pub(super) fn lists_folded(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        k: &scan::ValueCounts,
        groups: &[usize],
    ) -> Result<V, Fail> {
        let held: usize = groups.iter().map(|g| k.held(*g)).sum();
        let nums = self.spread_nums(agg, c, d)?;
        let nums = nums.as_deref().map(Vec::as_slice);
        let all = groups.iter().flat_map(|g| k.group(*g));
        // few values beside the column's: sorted rather than counted in a table of all
        if held.saturating_mul(8) < d.values.len() {
            let mut pairs: Vec<(u32, u64)> = all.collect();
            pairs.sort_unstable_by_key(|(code, _)| *code);
            pairs.dedup_by(|b, a| {
                let same = a.0 == b.0;
                if same {
                    a.1 = a.1.saturating_add(b.1);
                }
                same
            });
            return spread(agg, d, nums, pairs.iter().copied());
        }
        let mut counts = vec![0u64; d.values.len()];
        for (code, n) in all {
            if let Some(c) = counts.get_mut(code as usize) {
                *c = c.saturating_add(n);
            }
        }
        spread_of(agg, d, nums, &counts)
    }
}

/// The sum or the average of decimal numbers, `held` the rows of each of their codes: those of [`spread`],
/// without its lists.
pub(super) fn added(agg: Agg, nums: &[Option<f64>], held: impl Iterator<Item = (u32, u64)>) -> V {
    let (mut total, mut rows) = (scan::RealSum::NEW, 0u64);
    for (code, n) in held {
        if let Some(x) = nums.get(code as usize).copied().flatten() {
            total.add_times(x, n);
            rows = rows.saturating_add(n);
        }
    }
    match (rows, agg) {
        (0, _) => V::Blank,
        (_, Agg::Avg) => V::Num(total.value() / rows as f64),
        _ => V::Num(total.value()),
    }
}

/// `agg` of group `g` of the scan `acc`.
fn result(agg: Agg, d: &ColData, nums: Option<&[Option<f64>]>, acc: &Acc, g: usize) -> Result<V, Fail> {
    if let (Agg::Sum | Agg::Avg, Some(nums), false) = (agg, nums, d.kinds().2) {
        match acc {
            Acc::Hist(h, _) => return Ok(added(agg, nums, held_codes(h.group(g)))),
            Acc::Counts(k, _) => return Ok(added(agg, nums, k.group(g))),
            _ => {}
        }
    }
    match acc {
        // (with the values that no row has, which add nothing: `variance_of`)
        Acc::Hist(h, _) if agg.is_deviation() && nums.is_some() => {
            spread(agg, d, nums, (0u32..).zip(h.group(g).iter().copied()))
        }
        Acc::Hist(h, _) => spread_of(agg, d, nums, h.group(g)),
        Acc::Counts(k, _) => spread(agg, d, nums, k.group(g)),
        Acc::Numbers(x, _) => x.result(agg, &[g]),
        _ => super::internal(),
    }
}

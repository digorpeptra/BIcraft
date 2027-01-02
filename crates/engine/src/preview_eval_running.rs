//! The distinct values, the median and what else reads every value (a percentile, a deviation, a sum of
//! doubles) of the rows of a running total (`docs/dev/column-store.md`,
//! "Running totals and shifted periods"; G235, G490): `CALCULATE([Customers], FILTER(ALL('Date'[Date]),
//! 'Date'[Date] <= MAX('Date'[Date])))` by day.
//! Role: aggregate column value (fast-path)
//!
//! One scan holds the values of each day. A cell adds the days of its period together, and those of
//! the next cell are nearly the same days: here the union of the last cell is kept as the number of
//! days (or of rows) that hold each value, and changed by the days that differ, those added and those
//! left out. A distinct count is the values held at least once; a median the middle one or two in the
//! order of the values, found through the rows held by blocks of [`SPAN`] values, and given to the
//! evaluator's own median (a percentile likewise). A deviation or a sum of doubles is that of the rows
//! held of each value, added in the order of the values' codes as the evaluator adds them: no number is
//! taken away from a total, which would change its last digits. The number is the one all the days
//! together give.

use std::borrow::Cow;
use std::sync::{Arc, Weak};

use bicraft_vertipaq::CellValue;

use super::super::{V, spread};
use super::{Acc, Agg, ColData, ColId, Engine, Entry, Fail};
use crate::preview::Nth;

/// Values whose rows are counted together.
const SPAN: usize = 1024;

/// Most values of a column whose unions are kept (4 bytes each).
pub(super) const MAX_VALUES: usize = 1 << 24;

/// Unions kept at once: a visual's few measures of one kind.
const KEPT: usize = 4;

/// The order of a column's values: (rank by code, code by rank).
type Order = Arc<(Vec<u32>, Vec<u32>)>;

/// What is kept of the rows held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The values, for how many there are.
    Values,
    /// The rows of each value, in the order of the values: the row at a place.
    Ordered,
    /// The rows of each value.
    Rows,
}

/// The groups of a scan last folded.
#[derive(Debug)]
pub(in crate::preview::general) struct Running {
    entry: Weak<Entry>,
    kind: Kind,
    /// Ascending.
    groups: Vec<usize>,
    held: Option<Held>,
}

/// What some groups hold together.
#[derive(Debug)]
struct Held {
    /// How many of the groups hold each code (or each data id: [`scan::Distinct::ids`]); for a median,
    /// the rows of each rank.
    counts: Vec<u32>,
    /// The values held.
    values: u64,
    /// For a median: the rows of each [`SPAN`] ranks, and all.
    spans: Vec<u64>,
    rows: u64,
    order: Option<Order>,
}

impl Held {
    fn new(card: usize, order: Option<Order>) -> Held {
        Held {
            counts: vec![0; card],
            values: 0,
            spans: match order {
                Some(_) => vec![0; card.div_ceil(SPAN)],
                None => Vec::new(),
            },
            rows: 0,
            order,
        }
    }

    /// Adds (`more`) or takes away `n` of the code `code`; `None`: more than there is, or can be.
    fn change(&mut self, code: u32, n: u32, more: bool) -> Option<()> {
        let at = match &self.order {
            Some(o) => *o.0.get(code as usize)? as usize,
            None => code as usize,
        };
        let count = self.counts.get_mut(at)?;
        let before = *count;
        *count = if more {
            before.checked_add(n)?
        } else {
            before.checked_sub(n)?
        };
        match (before, *count) {
            (0, after) if after > 0 => self.values = self.values.checked_add(1)?,
            (b, 0) if b > 0 => self.values = self.values.checked_sub(1)?,
            _ => {}
        }
        if self.order.is_some() {
            let span = self.spans.get_mut(at / SPAN)?;
            let n = u64::from(n);
            (*span, self.rows) = if more {
                (span.checked_add(n)?, self.rows.checked_add(n)?)
            } else {
                (span.checked_sub(n)?, self.rows.checked_sub(n)?)
            };
        }
        Some(())
    }

    /// Adds or takes away a group of the scan `acc`.
    fn group(&mut self, acc: &Acc, g: usize, more: bool) -> Option<()> {
        match acc {
            Acc::Sparse(s) => s.group(g).iter().try_for_each(|c| self.change(*c, 1, more)),
            Acc::Distinct(s) => {
                let from = g.checked_mul(s.words())?;
                let words = s.bits.get(from..from.checked_add(s.words())?)?;
                for (i, w) in words.iter().enumerate() {
                    let mut w = *w;
                    while w != 0 {
                        let code = i.checked_mul(64)?.checked_add(w.trailing_zeros() as usize)?;
                        self.change(u32::try_from(code).ok()?, 1, more)?;
                        w &= w.wrapping_sub(1);
                    }
                }
                Some(())
            }
            // (a blank is no number)
            Acc::Counts(k, _) => {
                let mut held = k.group(g).filter(|(c, _)| *c != 0);
                held.try_for_each(|(c, n)| self.change(c, u32::try_from(n).ok()?, more))
            }
            Acc::Hist(h, _) => {
                let mut held = h.group(g).iter().enumerate().skip(1).filter(|(_, n)| **n > 0);
                held.try_for_each(|(c, n)| self.change(u32::try_from(c).ok()?, u32::try_from(*n).ok()?, more))
            }
            _ => None,
        }
    }

    /// The code of the `k`-th row (from 0) in the order of the values.
    fn nth(&self, k: u64) -> Option<u32> {
        let mut left = k;
        for (i, span) in self.spans.iter().enumerate() {
            if left >= *span {
                left = left.checked_sub(*span)?;
                continue;
            }
            let from = i.checked_mul(SPAN)?;
            let to = from.checked_add(SPAN)?.min(self.counts.len());
            for (rank, n) in self.counts.get(from..to)?.iter().enumerate() {
                let n = u64::from(*n);
                if left < n {
                    let order = self.order.as_ref()?;
                    return order.1.get(from.checked_add(rank)?).copied();
                }
                left = left.checked_sub(n)?;
            }
            return None;
        }
        None
    }
}

/// What reading group `g` of a scan costs, in values.
fn size(acc: &Acc, g: usize) -> usize {
    match acc {
        Acc::Sparse(s) => s.group(g).len(),
        Acc::Distinct(s) => s.words(),
        Acc::Counts(k, _) => k.held(g),
        Acc::Hist(h, _) => h.card,
        _ => 0,
    }
}

/// The places of the values of a column of `card` codes in the scan `acc`: codes, or data ids, which
/// may go past them.
fn places(acc: &Acc, card: usize) -> usize {
    match acc {
        Acc::Distinct(s) => s.words().saturating_mul(64).max(card),
        Acc::Sparse(s) => s.card.max(card),
        _ => card,
    }
}

/// The groups of `to` that are not in `from`, and those of `from` that are not in `to` (both
/// ascending).
fn changes(from: &[usize], to: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let (mut added, mut left) = (Vec::new(), Vec::new());
    let (mut a, mut b) = (from.iter().copied().peekable(), to.iter().copied().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (Some(x), Some(y)) if x == y => {
                a.next();
                b.next();
            }
            (Some(x), y) if y.is_none_or(|y| x < y) => {
                left.push(x);
                a.next();
            }
            (_, Some(y)) => {
                added.push(y);
                b.next();
            }
            (_, None) => return (added, left),
        }
    }
}

impl Engine<'_, '_> {
    /// `agg(c)` over the rows of `groups` of the scan `e` together, from the last groups asked for
    /// when few differ; `None`: another aggregation, or the groups are folded afresh.
    pub(super) fn running(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        e: &Arc<Entry>,
        groups: &[usize],
    ) -> Result<Option<V>, Fail> {
        let kind = match (&e.acc, agg) {
            (Acc::Sparse(_) | Acc::Distinct(_), Agg::Distinct | Agg::DistinctNoBlank) => Kind::Values,
            (Acc::Counts(..) | Acc::Hist(..), Agg::Median | Agg::Percentile(_)) => Kind::Ordered,
            (Acc::Counts(..) | Acc::Hist(..), _) => Kind::Rows,
            _ => return Ok(None),
        };
        if off() || d.values.len() > MAX_VALUES || !groups.is_sorted_by(|a, b| a < b) {
            return Ok(None);
        }
        let known = self
            .running
            .iter()
            .position(|r| r.kind == kind && std::ptr::eq(r.entry.as_ptr(), Arc::as_ptr(e)));
        let Some(mut last) = known.map(|i| self.running.remove(i)) else {
            if self.running.len() >= KEPT {
                self.running.remove(0);
            }
            self.running.push(Running {
                entry: Arc::downgrade(e),
                kind,
                groups: groups.to_vec(),
                held: None,
            });
            return Ok(None);
        };
        let (added, left) = changes(&last.groups, groups);
        let cost = |of: &[usize]| of.iter().map(|g| size(&e.acc, *g)).fold(0, usize::saturating_add);
        let change = cost(&added).saturating_add(cost(&left));
        // (every value held is read again)
        let read = match kind {
            Kind::Rows => d.values.len(),
            Kind::Values | Kind::Ordered => 0,
        };
        // (as many to change as to add afresh: the union is not kept)
        let near = change.saturating_add(read).saturating_mul(2) <= cost(groups);
        last.groups = groups.to_vec();
        if !near {
            last.held = None;
            self.running.push(last);
            return Ok(None);
        }
        let mut held = last.held.take();
        let done = match &mut held {
            Some(h) => {
                self.tick(change)?;
                let left = left.iter().try_for_each(|g| h.group(&e.acc, *g, false));
                left.and_then(|()| added.iter().try_for_each(|g| h.group(&e.acc, *g, true)))
            }
            None => {
                self.tick(cost(groups))?;
                held = self.none_held(d, kind == Kind::Ordered, places(&e.acc, d.values.len()));
                let all = |h: &mut Held| groups.iter().try_for_each(|g| h.group(&e.acc, *g, true));
                held.as_mut().and_then(all)
            }
        };
        let (Some(h), Some(())) = (held, done) else {
            self.running.push(last);
            return Ok(None);
        };
        hits(1);
        let v = match (kind, agg) {
            (Kind::Values | Kind::Ordered, _) => self.told_by_held(agg, c, d, &h)?,
            (Kind::Rows, _) => {
                self.tick(read)?;
                let nums = self.spread_nums(agg, c, d)?;
                let held = (0u32..).zip(&h.counts).filter(|(_, n)| **n > 0);
                let held = held.map(|(code, n)| (code, u64::from(*n)));
                spread(agg, d, nums.as_deref().map(Vec::as_slice), held)?
            }
        };
        last.held = Some(h);
        self.running.push(last);
        Ok(Some(v))
    }

    /// The distinct count, the median or the percentile `agg` of what `h` holds of the column `c`.
    fn told_by_held(&mut self, agg: Agg, c: ColId, d: &ColData, h: &Held) -> Result<V, Fail> {
        match agg {
            Agg::Percentile(nth) => self.at(nth, c, h),
            Agg::Median => self.middle(c, d, h),
            _ => {
                let blank = h.counts.first().is_some_and(|n| *n > 0) && agg == Agg::DistinctNoBlank;
                Ok(match h.values.saturating_sub(u64::from(blank)) {
                    0 => V::Blank,
                    n => V::Num(n as f64),
                })
            }
        }
    }

    /// `agg(c)` over each of the stretches `runs` of the groups `groups` of the scan `acc`: what one holds is changed into what the
    /// next one does by the groups between their ends, the stretches being taken in the order that changes the fewest. The values
    /// come as the stretches do. `None`: another aggregation, or that costs no less than adding each afresh.
    pub(super) fn held_by_runs(
        &mut self,
        agg: Agg,
        (c, d): (ColId, &ColData),
        acc: &Acc,
        groups: &[(u32, usize)],
        runs: &[(usize, usize)],
    ) -> Result<Option<Vec<V>>, Fail> {
        let ordered = match (acc, agg) {
            (Acc::Sparse(_) | Acc::Distinct(_), Agg::Distinct | Agg::DistinctNoBlank) => false,
            (Acc::Counts(..) | Acc::Hist(..), Agg::Median | Agg::Percentile(_)) => true,
            _ => return Ok(None),
        };
        if off() || d.values.len() > MAX_VALUES || runs.len() < 2 {
            return Ok(None);
        }
        // (what the groups before each cost to read)
        let mut before = Vec::with_capacity(groups.len().saturating_add(1));
        let mut sum = 0usize;
        before.push(0usize);
        for (_, g) in groups {
            sum = sum.saturating_add(size(acc, *g));
            before.push(sum);
        }
        let upto = |i: usize| before.get(i).copied().unwrap_or(sum);
        let cost = |(a, b): (usize, usize)| upto(b).saturating_sub(upto(a));
        let change = |x: (usize, usize), y: (usize, usize)| match x.1 <= y.0 || y.1 <= x.0 {
            true => cost(x).saturating_add(cost(y)),
            false => upto(x.0)
                .abs_diff(upto(y.0))
                .saturating_add(upto(x.1).abs_diff(upto(y.1))),
        };
        let run = |i: &u32| runs.get(*i as usize).copied().unwrap_or((0, 0));
        let changed = |order: &[u32]| {
            let (mut last, mut all) = ((0, 0), 0usize);
            for r in order.iter().map(run) {
                all = all.saturating_add(change(last, r));
                last = r;
            }
            all
        };
        let n = u32::try_from(runs.len()).unwrap_or(u32::MAX);
        let mut by_start: Vec<u32> = (0..n).collect();
        by_start.sort_unstable_by_key(&run);
        // (those that begin in one part of the groups by where they end, down and up by turns: the ends then go through all
        // of the groups once for each part)
        let part = sum.checked_div(runs.len().isqrt().max(1)).unwrap_or(0).max(1);
        let mut by_parts = by_start.clone();
        by_parts.sort_unstable_by_key(|i| {
            let (a, b) = run(i);
            let p = upto(a).checked_div(part).unwrap_or(0);
            (
                p,
                if p % 2 == 0 {
                    b
                } else {
                    usize::MAX.saturating_sub(b)
                },
            )
        });
        let (one, other) = (changed(&by_start), changed(&by_parts));
        let (order, work) = match one <= other {
            true => (by_start, one),
            false => (by_parts, other),
        };
        let afresh = runs.iter().fold(0usize, |s, r| s.saturating_add(cost(*r)));
        if work.saturating_mul(2) > afresh {
            return Ok(None);
        }
        let Some(mut h) = self.none_held(d, ordered, places(acc, d.values.len())) else {
            return Ok(None);
        };
        let mut out = vec![V::Blank; runs.len()];
        let mut last = (0usize, 0usize);
        for i in &order {
            let r = run(i);
            self.tick(change(last, r).saturating_add(1))?;
            // (what comes is added before what goes is taken away)
            let (more, less) = match last.1 <= r.0 || r.1 <= last.0 {
                true => ([r, (0, 0)], [last, (0, 0)]),
                false => ([(r.0, last.0), (last.1, r.1)], [(last.0, r.0), (r.1, last.1)]),
            };
            for (of, add) in [(more, true), (less, false)] {
                for (a, b) in of.into_iter().filter(|(a, b)| a < b) {
                    for (_, g) in groups.get(a..b).unwrap_or_default() {
                        if h.group(acc, *g, add).is_none() {
                            return Ok(None);
                        }
                    }
                }
            }
            last = r;
            let v = self.told_by_held(agg, c, d, &h)?;
            if let Some(slot) = out.get_mut(*i as usize) {
                *slot = v;
            }
        }
        hits(runs.len());
        Ok(Some(out))
    }

    /// Nothing held of the column `d`, whose values have `card` places; `None`: a median of values
    /// whose order is not that of the numbers, or no memory left.
    fn none_held(&mut self, d: &ColData, median: bool, card: usize) -> Option<Held> {
        let number = |v: Cow<'_, CellValue>| match *v {
            CellValue::Null | CellValue::Int(_) | CellValue::Decimal(_) => true,
            CellValue::Real(x) | CellValue::DateTime(x) => !x.is_nan(),
            CellValue::Text(_) | CellValue::Bool(_) => false,
        };
        if median && !d.values.cells().all(number) {
            return None;
        }
        let what = move || format!("how many days hold each of {card} values");
        if !self.keep_soft(&what, card.saturating_mul(4)) {
            return None;
        }
        let order = median.then(|| self.rank_table(d));
        Some(Held::new(card, order))
    }

    /// The percentile `nth` of the rows held of the column `c`, as [`Nth::of`] finds it.
    fn at(&mut self, nth: Nth, c: ColId, h: &Held) -> Result<V, Fail> {
        let Some(last) = h.rows.checked_sub(1) else {
            return Ok(V::Blank);
        };
        let Some((row, part)) = nth.place(h.rows).filter(|(row, _)| *row <= last) else {
            return nth.out_of_range();
        };
        let nums = self.nums(c)?;
        let number = |row: u64| {
            let code = h.nth(row)?;
            nums.get(code as usize).copied().flatten()
        };
        match (number(row), number(row.saturating_add(1).min(last))) {
            (Some(a), Some(b)) => Ok(V::Num(Nth::between(a, b, part))),
            _ => super::internal(),
        }
    }

    /// The median of the rows held of the column `c`.
    fn middle(&mut self, c: ColId, d: &ColData, h: &Held) -> Result<V, Fail> {
        let Some(last) = h.rows.checked_sub(1) else {
            return Ok(V::Blank);
        };
        let (Some(lo), Some(hi)) = (h.nth(last / 2), h.nth(h.rows / 2)) else {
            return super::internal();
        };
        // the evaluator's own median, of the row in the middle or the two around it
        let two = [(lo, 1), (hi, 1)];
        let same = [(lo, if h.rows.is_multiple_of(2) { 2 } else { 1 })];
        let middle: &[(u32, u64)] = if lo == hi || h.rows % 2 == 1 { &same } else { &two };
        let nums = self.spread_nums(Agg::Median, c, d)?;
        spread(
            Agg::Median,
            d,
            nums.as_deref().map(Vec::as_slice),
            middle.iter().copied(),
        )
    }
}

#[cfg(test)]
thread_local! {
    /// The path turned off (every union afresh), and the unions changed or kept, for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_running_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// The cells answered so on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn running_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn off() -> bool {
    #[cfg(test)]
    {
        OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// `n` cells were answered so.
fn hits(_n: usize) {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(_n)));
}

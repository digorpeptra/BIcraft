//! Sums of doubles by many groups, the bits of [`scan_ordered`](crate::scan_ordered)'s.
//!
//! Role: group number (fast-path)
//!
//! [`FloatSums`](crate::FloatSums) over morsels merged in row order keeps one sink of every group
//! per morsel: nothing for the ten groups of a chart, 24 bytes × 200,000 customers × 153 morsels
//! for a table at 10 M rows. Here the rows are routed by ranges of groups, in their order, and each
//! range adds its rows with one state per group: the running total, and the sum of the morsel being
//! read, added to the total when the group's next row is of another morsel. A morsel without a
//! row of the group adds zero in the other form, which changes nothing, so both give the same
//! bits, on any number of threads.

use bicraft_env::seams::Seam;
use std::sync::Mutex;

use crate::{
    BLOCK, Col, Key, MORSEL, Plan, ROUTED_DEFAULT_BYTES, Scratch, Selection, compensated, configured_threads,
    each_selected, neumaier, pool,
};

/// Bytes a group's state takes while its rows are read.
pub const STATE_BYTES: usize = 48;
/// Fewest groups of a range: its states fit in a core's cache.
const RANGE_GROUPS: Seam = Seam::new("scan::ordered::RANGE_GROUPS", 1 << 12);
/// Most ranges the rows are routed to.
const MAX_RANGES: Seam = Seam::new("scan::ordered::MAX_RANGES", 1 << 10);

/// The sums of doubles by group, and the rows with a value.
#[derive(Debug, Clone, Default)]
pub struct FloatTotals {
    pub sums: Vec<f64>,
    pub counts: Vec<u64>,
}

/// The states of a range of groups.
struct Range {
    /// The total of the morsels read, and what its roundings lost.
    total: Vec<(f64, f64)>,
    /// The same of the morsel being read.
    now: Vec<(f64, f64)>,
    /// That morsel.
    of: Vec<u32>,
    counts: Vec<u64>,
}

impl Range {
    fn new(groups: usize) -> Range {
        Range {
            total: vec![(0.0, 0.0); groups],
            now: vec![(0.0, 0.0); groups],
            of: vec![0; groups],
            counts: vec![0; groups],
        }
    }

    #[inline]
    fn add(&mut self, g: usize, morsel: u32, x: f64) {
        if let (Some(now), Some(of), Some(n)) =
            (self.now.get_mut(g), self.of.get_mut(g), self.counts.get_mut(g))
        {
            if *of != morsel {
                if let Some(t) = self.total.get_mut(g) {
                    flush(t, now);
                }
                *of = morsel;
            }
            neumaier(&mut now.0, &mut now.1, x);
            *n = n.wrapping_add(1);
        }
    }
}

/// Adds the sum of a morsel to the total, as [`FloatSums`](crate::FloatSums) merges two sinks.
#[inline]
fn flush(total: &mut (f64, f64), now: &mut (f64, f64)) {
    neumaier(&mut total.0, &mut total.1, now.0);
    total.1 += now.1;
    *now = (0.0, 0.0);
}

/// Bytes [`float_sums`] holds at once over `rows` rows into `groups` groups: the rows routed at once,
/// the totals, and the states, of a few ranges when the rows are routed all at once.
pub fn float_sums_bytes(rows: usize, groups: usize) -> usize {
    let window = window(rows, groups);
    let states = match window < rows {
        true => groups,
        false => groups.min(range_groups(groups).saturating_mul(configured_threads())),
    };
    window
        .saturating_mul(ROUTED_BYTES)
        .saturating_add(states.saturating_mul(STATE_BYTES))
        .saturating_add(groups.saturating_mul(16))
}

/// Bytes a routed row takes, and a little more for where the ranges start.
const ROUTED_BYTES: usize = 9;

/// Rows routed at once: whole morsels; all of them when they take less than the states of every
/// group, which would be held from one window to the next.
fn window(rows: usize, groups: usize) -> usize {
    let w = (ROUTED_DEFAULT_BYTES.get() / ROUTED_BYTES).next_multiple_of(MORSEL.get());
    if rows.saturating_mul(ROUTED_BYTES) <= groups.saturating_mul(STATE_BYTES) {
        return rows.max(1);
    }
    w.min(rows.max(1))
}

/// Groups of a range.
fn range_groups(groups: usize) -> usize {
    groups
        .div_ceil(MAX_RANGES.get())
        .max(RANGE_GROUPS.get())
        .next_power_of_two()
}

/// The selected rows of a morsel by range of groups, in their order: one list as long as they are, not
/// one for each range that doubles as it grows.
struct Routed {
    /// The place of each row's group in its range, and its value's code.
    rows: Vec<(u32, u32)>,
    /// Where each range starts, and where the last one ends.
    starts: Vec<u32>,
}

impl Routed {
    /// `met`: each row's range, its group there and its value's code; `ranges`: how many there are.
    fn new(met: &[(u32, u32, u32)], ranges: usize) -> Routed {
        let mut starts = vec![0u32; ranges.saturating_add(1)];
        for (r, _, _) in met {
            if let Some(n) = starts.get_mut(*r as usize + 1) {
                *n = n.wrapping_add(1);
            }
        }
        let mut n = 0u32;
        for s in &mut starts {
            n = n.wrapping_add(*s);
            *s = n;
        }
        let mut next = starts.clone();
        let mut rows = vec![(0u32, 0u32); met.len()];
        for (r, g, v) in met {
            if let Some(at) = next.get_mut(*r as usize) {
                if let Some(row) = rows.get_mut(*at as usize) {
                    *row = (*g, *v);
                }
                *at = at.wrapping_add(1);
            }
        }
        Routed { rows, starts }
    }

    fn range(&self, r: usize) -> &[(u32, u32)] {
        let start = |r: usize| self.starts.get(r).map_or(0, |s| *s as usize);
        let of = start(r)..start(r.saturating_add(1));
        self.rows.get(of).unwrap_or_default()
    }
}

/// One range's states and where their totals go.
struct Part<'a> {
    state: &'a mut Option<Range>,
    sums: &'a mut [f64],
    counts: &'a mut [u64],
}

/// The sums of `per_code[value]` by group over the selected rows, and how many have a value: the
/// totals and counts of [`FloatSums`](crate::FloatSums) through
/// [`scan_ordered`](crate::scan_ordered), to the same bits. `None`: a worker failed.
pub fn float_sums(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    per_code: &[Option<f64>],
) -> Option<FloatTotals> {
    by_windows(sel, key, values, per_code, window(sel.rows, key.groups()))
}

/// [`float_sums`] whose rows are routed `step` at once, whole morsels.
pub(crate) fn by_windows(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    per_code: &[Option<f64>],
    step: usize,
) -> Option<FloatTotals> {
    let groups = key.groups();
    let per = range_groups(groups);
    let shift = per.trailing_zeros();
    let ranges = groups.div_ceil(per);
    let plan = Plan::new(sel, key);
    let mut states: Vec<Option<Range>> = (0..ranges).map(|_| None).collect();
    let mut out = FloatTotals {
        sums: vec![0.0; groups],
        counts: vec![0; groups],
    };
    for from in (0..sel.rows).step_by(step.max(1)) {
        let rows = step.min(sel.rows - from);
        let morsels = rows.div_ceil(MORSEL.get());
        // consecutive morsels per task, so that a range reads its rows in their order
        let tasks = configured_threads().saturating_mul(4).clamp(1, morsels);
        let share = morsels.div_ceil(tasks);
        let routed = pool::map(tasks, |task| {
            let mut met: Vec<(u32, u32, u32)> = Vec::with_capacity(MORSEL.get());
            let mut scr = Scratch::default();
            let first = task.saturating_mul(share);
            let own = first..first.saturating_add(share).min(morsels);
            own.map(|m| {
                let start = from.saturating_add(m.saturating_mul(MORSEL.get()));
                let end = start.saturating_add(MORSEL.get()).min(sel.rows);
                met.clear();
                for at in (start..end).step_by(BLOCK) {
                    pool::read(BLOCK);
                    let len = BLOCK.min(end - at);
                    each_selected(&plan, Some(values), at, len, &mut scr, |_, g, v| {
                        // (at most `MAX_RANGES`, and below `per`)
                        met.push(((g >> shift) as u32, (g & (per - 1)) as u32, v));
                    });
                }
                Routed::new(&met, ranges)
            })
            .collect::<Vec<Routed>>()
        })?;
        // (a morsel's number is its place among all: the windows are of whole ones)
        let first = u32::try_from(from / MORSEL.get()).ok()?;
        let last = from.saturating_add(rows) >= sel.rows;
        let totals = out.sums.chunks_mut(per).zip(out.counts.chunks_mut(per));
        let parts: Vec<Mutex<Option<Part<'_>>>> = states
            .iter_mut()
            .zip(totals)
            .map(|(state, (sums, counts))| Mutex::new(Some(Part { state, sums, counts })))
            .collect();
        let read = pool::map(parts.len(), |r| {
            let part = parts.get(r).and_then(|p| p.lock().ok()?.take());
            let rows = || (first..).zip(routed.iter().flatten().map(|m| m.range(r)));
            part.map(|p| p.add(rows, per_code, last)).is_some()
        })?;
        if read.iter().any(|ok| !ok) {
            return None;
        }
    }
    Some(out)
}

impl Part<'_> {
    /// Adds its `rows`, by morsel, to the states; after the `last` window, gives the totals.
    fn add<'r, I: Iterator<Item = (u32, &'r [(u32, u32)])>>(
        self,
        rows: impl Fn() -> I,
        per_code: &[Option<f64>],
        last: bool,
    ) {
        if self.state.is_some() || rows().any(|(_, of)| !of.is_empty()) {
            let state = self.state.get_or_insert_with(|| Range::new(self.sums.len()));
            for (morsel, of) in rows() {
                for (g, v) in of {
                    if let Some(Some(x)) = per_code.get(*v as usize) {
                        state.add(*g as usize, morsel, *x);
                    }
                }
            }
        }
        if last && let Some(mut s) = self.state.take() {
            for ((t, now), out) in s.total.iter_mut().zip(&mut s.now).zip(self.sums) {
                flush(t, now);
                *out = compensated(t.0, t.1);
            }
            self.counts
                .copy_from_slice(s.counts.get(..self.counts.len()).unwrap_or_default());
        }
    }
}

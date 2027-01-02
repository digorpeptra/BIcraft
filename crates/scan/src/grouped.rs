//! The numbers of each group side by side, in no order, for what is selected among them: a median, a
//! percentile (`docs/dev/column-store.md`, "Rows per value, medians and percentiles").
//!
//! [`value_counts`](crate::value_counts) sorts the rows of each group to count its values; a
//! number at a given place needs no order. The workers write each row's group and number to the
//! part its group falls in, the parts being ranges of groups that follow one another; then each part
//! puts its rows by group, a count per group first. [`nth`] reads a group about once: a sample of it
//! gives two numbers the one looked for lies between, and only those between them are ordered.
//!
//! Role: group value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;

use super::{
    BLOCK, Col, Key, Plan, Scratch, Selection, configured_threads, each_selected, list_rows, morsels, pool,
};

/// Parts the rows are written to: few enough for a worker to write to all of them at once.
const PARTS: Seam = Seam::new("scan::grouped::PARTS", 256);

/// Numbers of a group from which a sample says where to look.
const SAMPLED_FROM: Seam = Seam::new("scan::grouped::SAMPLED_FROM", 1 << 12);
/// Numbers of a sample, and how many of them are left on each side of the one looked for: a place among
/// `SAMPLE` drawn ones is within `sqrt(SAMPLE)` of its own, twice in three.
const SAMPLE: Seam = Seam::new("scan::grouped::SAMPLE", 1 << 10);
const MARGIN: Seam = Seam::new("scan::grouped::MARGIN", 80);
/// Numbers from which every worker looks for those that lie between the two, [`PIECE`] of them at a time. The sample is
/// sixteen times larger then, and the margin four times: a quarter as many are left for one thread to choose among.
const SHARED_FROM: Seam = Seam::new(
    "scan::grouped::SHARED_FROM",
    if cfg!(test) { 1 << 18 } else { 1 << 20 },
)
.or(1 << 20);
const PIECE: Seam = Seam::new("scan::grouped::PIECE", 1 << 15).of(BLOCK);

/// The numbers of each group, group after group.
#[derive(Debug, Clone)]
pub enum GroupedValues {
    /// Group `g`'s are `values[offsets[g]..offsets[g + 1]]`.
    Several { offsets: Vec<usize>, values: Vec<i64> },
    /// Those of the only group, as the workers found them ([`kept_values`]).
    One(Vec<Vec<i64>>),
}

impl GroupedValues {
    /// Adds to `out` the lists that hold the numbers of group `g`, in no order.
    pub fn lists<'v>(&'v self, g: usize, out: &mut Vec<&'v [i64]>) {
        match self {
            GroupedValues::Several { offsets, values } => {
                let at = offsets.get(g).zip(offsets.get(g.saturating_add(1)));
                out.extend(at.and_then(|(a, b)| values.get(*a..*b)));
            }
            GroupedValues::One(lists) if g == 0 => out.extend(lists.iter().map(Vec::as_slice)),
            GroupedValues::One(_) => {}
        }
    }

    /// How many numbers group `g` has.
    pub fn held(&self, g: usize) -> usize {
        let mut lists = Vec::new();
        self.lists(g, &mut lists);
        lists.iter().map(|l| l.len()).sum()
    }

    /// Its groups.
    pub fn groups(&self) -> usize {
        match self {
            GroupedValues::Several { offsets, .. } => offsets.len().saturating_sub(1),
            GroupedValues::One(_) => 1,
        }
    }

    /// The numbers of every group.
    pub fn len(&self) -> usize {
        match self {
            GroupedValues::Several { values, .. } => values.len(),
            GroupedValues::One(lists) => lists.iter().map(Vec::len).sum(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> usize {
        let places = match self {
            GroupedValues::Several { offsets, .. } => offsets.len(),
            GroupedValues::One(_) => 0,
        };
        self.len().saturating_add(places).saturating_mul(8)
    }
}

/// The numbers of the rows of `sel`, one group. `read` adds those of some rows to a list: of the rows from one on, how many, and
/// which of these where not all are kept, ascending; a row without a number adds none. Holds 8 bytes a row, up to twice that while the
/// lists grow. `None`: a worker failed.
pub fn kept_values(
    sel: &Selection<'_>,
    read: impl Fn(usize, usize, Option<&[u32]>, &mut Vec<i64>) + Sync,
) -> Option<GroupedValues> {
    let key = Key::single();
    let plan = Plan::new(sel, &key);
    let made = morsels(
        sel.rows,
        configured_threads(),
        || (Vec::new(), Scratch::default()),
        |(out, scr): &mut (Vec<i64>, Scratch), start, end| {
            for at in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end.saturating_sub(at));
                if plan.none {
                    return;
                }
                if !plan.filtered() {
                    read(at, len, None, out);
                    continue;
                }
                scr.ok.resize(len, false);
                match plan.block(at, &mut scr.ok, &mut scr.preds) {
                    0 => {}
                    kept if kept == len => read(at, len, None, out),
                    kept => {
                        list_rows(&scr.ok, kept, &mut scr.rows);
                        read(at, len, Some(&scr.rows), out);
                    }
                }
            }
        },
    )?;
    Some(GroupedValues::One(made.into_iter().map(|(out, _)| out).collect()))
}

/// [`kept_values`] of a column by its codes, `of` the number of each.
fn kept_by_code(
    sel: &Selection<'_>,
    values: Col<'_>,
    of: impl Fn(u32) -> Option<i64> + Sync,
) -> Option<GroupedValues> {
    kept_values(sel, |from, len, rows, out| {
        let mut room = Vec::with_capacity(len);
        let codes = match rows {
            None => values.block(from, len, &mut room),
            Some(rows) => {
                values.gather(from, len, rows, &mut room);
                room.as_slice()
            }
        };
        out.extend(codes.iter().filter_map(|c| of(*c)));
    })
}

/// The rows a worker wrote to a part: the group of each from the part's first one, and its number.
type Written = (Vec<u32>, Vec<i64>);

/// The numbers `of` the codes of `values` in each group of `key`, among the rows of `sel`; a code without one
/// is left out. Holds 12 bytes per selected row meanwhile, up to twice that while the parts grow, then 8.
/// `None`: a worker failed.
pub fn grouped_values(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    of: impl Fn(u32) -> Option<i64> + Sync,
) -> Option<GroupedValues> {
    let groups = key.groups().max(1);
    if groups == 1 {
        return kept_by_code(sel, values, of);
    }
    let per = groups.div_ceil(PARTS.get()).next_power_of_two().trailing_zeros();
    let size = 1usize.checked_shl(per)?;
    let count = groups.div_ceil(size);
    let low = size.wrapping_sub(1);
    let plan = Plan::new(sel, key);
    let threads = configured_threads();
    // (a fifth more than each worker writes to a part when the groups are as long and no row is left out)
    let room = match plan.filtered() {
        true => 0,
        false => sel.rows / threads.max(1) / count.max(1) * 6 / 5,
    };
    let part = || (Vec::with_capacity(room), Vec::with_capacity(room));
    let mut parts: Vec<Vec<Written>> = Vec::new();
    parts.resize_with(count, Vec::new);
    for (written, _) in morsels(
        sel.rows,
        threads,
        || {
            let parts: Vec<Written> = (0..count).map(|_| part()).collect();
            (parts, Scratch::default())
        },
        |(out, scr): &mut (Vec<Written>, Scratch), start, end| {
            for at in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end.saturating_sub(at));
                each_selected(&plan, Some(values), at, len, scr, |_, g, v| {
                    if let Some(x) = of(v)
                        && let Some((gs, xs)) = out.get_mut(g >> per)
                    {
                        gs.push((g & low) as u32);
                        xs.push(x);
                    }
                });
            }
        },
    )? {
        for (p, w) in parts.iter_mut().zip(written) {
            p.push(w);
        }
    }

    let held = |p: &Vec<Written>| p.iter().map(|(_, xs)| xs.len()).sum::<usize>();
    let mut out = vec![0i64; parts.iter().map(held).sum()];
    let mut work = Vec::with_capacity(count);
    let mut rest = out.as_mut_slice();
    for (i, p) in parts.into_iter().enumerate() {
        let (into, after) = std::mem::take(&mut rest).split_at_mut_checked(held(&p))?;
        rest = after;
        let first = i.saturating_mul(size);
        work.push((p, into, size.min(groups.saturating_sub(first))));
    }
    let lens: Vec<Mutex<Vec<usize>>> = (0..count).map(|_| Mutex::default()).collect();
    pool::each(work, |i, (written, into, n)| {
        let of = by_group(&written, into, n);
        if let Some(Ok(mut l)) = lens.get(i).map(Mutex::lock) {
            *l = of;
        }
    })
    .then_some(())?;

    let mut offsets = Vec::with_capacity(groups.saturating_add(1));
    let mut sum = 0usize;
    offsets.push(0);
    for l in lens {
        for n in l.into_inner().ok()? {
            sum = sum.saturating_add(n);
            offsets.push(sum);
        }
    }
    Some(GroupedValues::Several { offsets, values: out })
}

/// Puts the rows of a part of `n` groups in `into`, group after group: how many each has.
fn by_group(written: &[Written], into: &mut [i64], n: usize) -> Vec<usize> {
    if n == 1 {
        let mut at = into.iter_mut();
        for x in written.iter().flat_map(|(_, xs)| xs) {
            if let Some(o) = at.next() {
                *o = *x;
            }
        }
        return vec![into.len()];
    }
    let mut lens = vec![0usize; n];
    for g in written.iter().flat_map(|(gs, _)| gs) {
        if let Some(l) = lens.get_mut(*g as usize) {
            *l = l.saturating_add(1);
        }
    }
    let mut next = Vec::with_capacity(n);
    let mut sum = 0usize;
    for l in &lens {
        next.push(sum);
        sum = sum.saturating_add(*l);
    }
    for (gs, xs) in written {
        for (g, x) in gs.iter().zip(xs) {
            if let Some(at) = next.get_mut(*g as usize) {
                if let Some(o) = into.get_mut(*at) {
                    *o = *x;
                }
                *at = at.wrapping_add(1);
            }
        }
    }
    lens
}

/// The `k`-th of `values` (from 0) in their order, and the one after it (the same after the last).
pub fn nth(values: &[i64], k: usize) -> Option<(i64, i64)> {
    nth_of(&[values], k)
}

/// [`nth`] of the values of all `lists` together.
pub fn nth_of(lists: &[&[i64]], k: usize) -> Option<(i64, i64)> {
    let n = lists.iter().map(|l| l.len()).sum::<usize>();
    if k >= n {
        return None;
    }
    if n < SAMPLED_FROM.get() {
        return selected(lists.concat(), k);
    }
    // the two numbers looked for lie between two of a sample, but for bad luck
    let shared = n >= SHARED_FROM.get();
    let (size, margin) = match shared {
        true => (SAMPLE.get().saturating_mul(16), MARGIN.get().saturating_mul(4)),
        false => (SAMPLE.get(), MARGIN.get()),
    };
    let step = (n / size.max(1)).max(1);
    let mut sample = Vec::with_capacity(n / step + lists.len());
    let mut skipped = 0usize;
    for l in lists {
        // (every `step`-th of them all, whichever list it is in)
        sample.extend(l.iter().skip(skipped).step_by(step));
        let past = l.len().saturating_sub(skipped).next_multiple_of(step);
        skipped = skipped.saturating_add(past).saturating_sub(l.len());
    }
    sample.sort_unstable();
    let at = k / step;
    let least = at.checked_sub(margin).and_then(|i| sample.get(i)).copied();
    let most = sample.get(at.saturating_add(margin)).copied();
    let (low, high) = (least.unwrap_or(i64::MIN), most.unwrap_or(i64::MAX));
    let (below, between) = match shared {
        true => {
            let pieces: Vec<&[i64]> = lists.iter().flat_map(|l| l.chunks(PIECE.get())).collect();
            let one = |i: usize| between(pieces.get(i).copied().unwrap_or(&[]), low, high);
            let parts = pool::map(pieces.len(), one)?;
            let below = parts.iter().map(|(n, _)| *n).sum();
            let kept: Vec<Vec<i64>> = parts.into_iter().map(|(_, kept)| kept).collect();
            (below, pool::joined(kept))
        }
        false => lists.iter().fold((0usize, Vec::new()), |(below, mut all), l| {
            let (n, kept) = between(l, low, high);
            if all.is_empty() {
                return (below.saturating_add(n), kept);
            }
            all.extend_from_slice(&kept);
            (below.saturating_add(n), all)
        }),
    };
    let last = k.saturating_add(1).min(n.saturating_sub(1));
    if k >= below && last < below.saturating_add(between.len()) {
        return selected(between, k.saturating_sub(below));
    }
    selected(lists.concat(), k)
}

/// How many of `values` are under `low`, and those from `low` to `high`.
fn between(values: &[i64], low: i64, high: i64) -> (usize, Vec<i64>) {
    let mut below = 0usize;
    let mut between = Vec::new();
    let mut kept = [0i64; BLOCK];
    for part in values.chunks(BLOCK) {
        pool::read(BLOCK);
        let mut n = 0usize;
        for x in part {
            below = below.wrapping_add(usize::from(*x < low));
            // (written whatever it is, kept when it lies between: no branch to guess)
            if let Some(o) = kept.get_mut(n) {
                *o = *x;
            }
            n = n.wrapping_add(usize::from(*x >= low && *x <= high));
        }
        between.extend_from_slice(kept.get(..n).unwrap_or(&[]));
    }
    (below, between)
}

/// Of numbers each counted for some rows (`item` has that of each of `codes` codes, and its rows), how many rows there are and, for
/// the one that `place` says of so many, its number and that of the row after it (the same after the last), on every thread; `part`: about
/// where it is among them, from 0 to 1. `None`: a worker failed, or there is no such row.
pub fn nth_counted(
    codes: usize,
    item: impl Fn(usize) -> Option<(i64, u64)> + Sync,
    part: f64,
    place: impl Fn(u64) -> Option<u64>,
) -> Option<(u64, Option<(i64, i64)>)> {
    let rows = |of: &[(i64, u64)]| of.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
    let (size, margin) = (SAMPLE.get().saturating_mul(16), MARGIN.get().saturating_mul(4));
    let step = (codes / size.max(1)).max(1);
    let mut sample: Vec<(i64, u64)> = (0..codes).step_by(step).filter_map(&item).collect();
    sample.sort_unstable();
    let (before, mut met) = (rows(&sample) as f64 * part, 0u64);
    let at = sample.iter().position(|(_, n)| {
        met = met.saturating_add(*n);
        met as f64 >= before
    });
    let at = at.unwrap_or(sample.len());
    let of = |i: usize| sample.get(i).map(|(x, _)| *x);
    let low = at.checked_sub(margin).and_then(of).unwrap_or(i64::MIN);
    let high = of(at.saturating_add(margin)).unwrap_or(i64::MAX);
    for (low, high) in [(low, high), (i64::MIN, i64::MAX)] {
        let parts = pool::map(codes.div_ceil(PIECE.get()), |i| {
            let from = i.saturating_mul(PIECE.get());
            let to = from.saturating_add(PIECE.get()).min(codes);
            pool::read(to.saturating_sub(from));
            let (mut all, mut below, mut kept) = (0u64, 0u64, Vec::new());
            for (x, n) in (from..to).filter_map(&item) {
                all = all.saturating_add(n);
                if x < low {
                    below = below.saturating_add(n);
                } else if x <= high {
                    kept.push((x, n));
                }
            }
            (all, below, kept)
        })?;
        let all = parts.iter().map(|p| p.0).fold(0, u64::saturating_add);
        let mut met = parts.iter().map(|p| p.1).fold(0, u64::saturating_add);
        let Some(row) = place(all) else {
            return Some((all, None));
        };
        let next = row.saturating_add(1).min(all.saturating_sub(1));
        let held = parts.iter().map(|p| rows(&p.2)).fold(met, u64::saturating_add);
        if row < met || next >= held {
            continue;
        }
        let mut kept = pool::joined(parts.into_iter().map(|p| p.2).collect());
        pool::sort(&mut kept);
        let mut first = None;
        for (x, n) in kept {
            met = met.saturating_add(n);
            if first.is_none() && row < met {
                first = Some(x);
            }
            if next < met {
                return Some((all, first.map(|a| (a, x))));
            }
        }
    }
    None
}

/// [`nth`], the values being put in another order.
fn selected(mut values: Vec<i64>, k: usize) -> Option<(i64, i64)> {
    if k >= values.len() {
        return None;
    }
    let (_, x, after) = values.select_nth_unstable(k);
    let x = *x;
    Some((x, after.iter().min().copied().unwrap_or(x)))
}

#[cfg(test)]
#[path = "grouped_tests.rs"]
mod tests;

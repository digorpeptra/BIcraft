//! The numbers of each group side by side, in no order, for what is selected among them: a median, a
//! percentile (`docs/dev/storage-engine.md`, "Medians and percentiles by group").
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

use super::{BLOCK, Col, Key, Plan, Scratch, Selection, configured_threads, each_selected, morsels, pool};

/// Parts the rows are written to: few enough for a worker to write to all of them at once.
const PARTS: Seam = Seam::new("scan::grouped::PARTS", 256);

/// Numbers of a group from which a sample says where to look.
const SAMPLED_FROM: Seam = Seam::new("scan::grouped::SAMPLED_FROM", 1 << 12);
/// Numbers of a sample, and how many of them are left on each side of the one looked for: a place among
/// `SAMPLE` drawn ones is within `sqrt(SAMPLE)` of its own, twice in three.
const SAMPLE: Seam = Seam::new("scan::grouped::SAMPLE", 1 << 10);
const MARGIN: Seam = Seam::new("scan::grouped::MARGIN", 80);

/// The numbers of each group, group after group.
#[derive(Debug, Clone)]
pub struct GroupedValues {
    /// Group `g`'s are `values[offsets[g]..offsets[g + 1]]`.
    offsets: Vec<usize>,
    values: Vec<i64>,
}

impl GroupedValues {
    /// The numbers of group `g`, in no order.
    pub fn group(&self, g: usize) -> &[i64] {
        let at = self.offsets.get(g).zip(self.offsets.get(g.saturating_add(1)));
        at.and_then(|(a, b)| self.values.get(*a..*b)).unwrap_or(&[])
    }

    /// Its groups.
    pub fn groups(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// The numbers of every group.
    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn bytes(&self) -> usize {
        let places = self.values.len().saturating_add(self.offsets.len());
        places.saturating_mul(8)
    }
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
    Some(GroupedValues { offsets, values: out })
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
    if k >= values.len() {
        return None;
    }
    if values.len() < SAMPLED_FROM.get() {
        return selected(values.to_vec(), k);
    }
    // the two numbers looked for lie between two of a sample, but for bad luck
    let step = (values.len() / SAMPLE.get()).max(1);
    let mut sample: Vec<i64> = values.iter().step_by(step).copied().collect();
    sample.sort_unstable();
    let at = k / step;
    let least = at.checked_sub(MARGIN.get()).and_then(|i| sample.get(i)).copied();
    let most = sample.get(at.saturating_add(MARGIN.get())).copied();
    let (low, high) = (least.unwrap_or(i64::MIN), most.unwrap_or(i64::MAX));
    let mut below = 0usize;
    let mut between = Vec::with_capacity(values.len() / SAMPLE.get() * MARGIN.get() * 3);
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
    let last = k.saturating_add(1).min(values.len().saturating_sub(1));
    if k >= below && last < below.saturating_add(between.len()) {
        return selected(between, k.saturating_sub(below));
    }
    selected(values.to_vec(), k)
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

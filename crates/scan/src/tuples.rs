//! How many combinations of several columns' values the rows of each group hold (the rows of
//! `SUMMARIZE` over columns of the facts and of the tables they are related to;
//! `docs/dev/storage-engine.md`, "Distinct counts"), two ways:
//!
//! - [`combination_bits`]: a bitmap of every combination the columns could make per group, marked
//!   as [`distinct_bits`](crate::distinct_bits) marks the values of one column;
//! - [`combination_counts`]: where those bitmaps would hold far more places than there are rows,
//!   each row's group and combination as one number, routed by its hash to a part that one task
//!   counts in a table of its own. Neither the groups nor the combinations weigh on it, only the rows.
//!
//! Role: count value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use super::combined::{GROUPS_32, Reader, Scratches, halves};
use super::distinct::marked;
use super::{
    BLOCK, Distinct, Key, KeyPart, Plan, Read, Selection, Values, add_groups, configured_threads, morsels,
    pool, wide,
};

/// Rows of a part, about: its table then fits in a worker's cache.
const PART_ROWS: Seam = Seam::new("scan::tuples::PART_ROWS", 1 << 13);
/// Fewest and most parts the rows are routed to: more than a worker writes to at once without waiting for
/// memory cost more than the smaller tables save.
const PARTS: (usize, usize) = (1 << 4, 1 << 10);

/// The parts of `rows` rows, a power of two.
fn parts_for(rows: usize) -> usize {
    let (few, most) = PARTS;
    (rows / PART_ROWS.get()).next_power_of_two().clamp(few, most)
}

/// A row's combination read as one number, the sum of each column's code times its stride.
#[derive(Clone, Copy)]
struct Together<'p, 'a>(&'p Plan<'a>);

impl Values for Together<'_, '_> {
    #[inline]
    fn values<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32] {
        buf.clear();
        buf.resize(len, 0);
        let mut ids = [0u32; BLOCK];
        for (col, table, last) in &self.0.keys {
            // (a column read a second time is one of the plan's already: each is unpacked once)
            let ids = ids.get_mut(..len).unwrap_or(&mut []);
            let ids: &[u32] = match col {
                Read::Ids(p) => {
                    p.fill_places(start, ids);
                    ids
                }
                Read::Codes(c) => c.get(start..start.saturating_add(len)).unwrap_or(&[]),
            };
            wide(
                #[inline(always)]
                || add_groups(buf, ids, table, *last),
            );
        }
        buf
    }

    fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        let mut ids = Vec::new();
        self.0.groups_at(start, len, rows, &mut ids, out);
    }
}

/// The combinations of `values` that the rows of `sel` hold in each group of `key`, as a bitmap per
/// group. `None`: more bitmaps than fit in memory, or a worker failed.
pub fn combination_bits(sel: &Selection<'_>, key: &Key<'_>, values: &Key<'_>) -> Option<Distinct> {
    let plan = Plan::beside(sel.rows, values);
    marked(sel, key, Together(&plan), values.groups())
}

/// Whether [`combination_counts`] can number the combinations of columns of `cards` codes, those of the
/// grouping first.
pub fn combinations_fit(cards: &[usize]) -> bool {
    halves(cards).is_some()
}

/// Most bytes [`combination_counts`] holds at once over `rows` rows in `groups` groups.
pub fn combination_counts_bytes(rows: usize, groups: usize) -> usize {
    // (8 bytes a row, twice that while a part grows; then the tables of the parts being counted)
    rows.saturating_mul(16).saturating_add(groups.saturating_mul(12))
}

/// Spreads the numbers over the parts and the places of their tables.
#[inline]
fn mixed(k: u64) -> u64 {
    // (the odd number nearest 2^64 over the golden ratio: Knuth, TAOCP 3, 6.4)
    let h = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^ (h >> 32)
}

/// How many combinations of `values` the rows of `sel` hold in each group of `by`. `None`: they do not
/// fit ([`combinations_fit`]), too many groups, or a worker failed.
pub fn combination_counts(
    sel: &Selection<'_>,
    by: &[KeyPart<'_>],
    values: &[KeyPart<'_>],
) -> Option<Vec<u64>> {
    let product = |of: &[KeyPart<'_>]| {
        of.iter()
            .try_fold(1u64, |a, p| a.checked_mul(p.card.max(1) as u64))
    };
    let each = product(values)?;
    let groups = usize::try_from(product(by)?).ok().filter(|g| *g <= GROUPS_32)?;
    // (a group is read by a shift where its number and the combination's have their own bits, by a
    // division otherwise)
    let (read, shift) = match Reader::by_groups(sel, by, values) {
        Some((read, shift)) => (read, Some(shift)),
        None => {
            let all: Vec<KeyPart<'_>> = by.iter().chain(values).copied().collect();
            (Reader::new(sel, &all)?, None)
        }
    };
    let count = parts_for(sel.rows);
    let high = u64::BITS - count.trailing_zeros();
    let written = morsels(
        sel.rows,
        configured_threads(),
        || (vec![Vec::new(); count], Scratches::default()),
        |(out, scr): &mut (Vec<Vec<u64>>, Scratches), start, end| {
            for at in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                read.each(at, BLOCK.min(end.saturating_sub(at)), scr, |_, k| {
                    if let Some(p) = out.get_mut((mixed(k) >> high) as usize) {
                        p.push(k);
                    }
                });
            }
        },
    )?;
    let mut parts: Vec<Vec<Vec<u64>>> = Vec::new();
    parts.resize_with(count, Vec::new);
    for (w, _) in written {
        for (p, of) in parts.iter_mut().zip(w) {
            p.push(of);
        }
    }
    let parts: Vec<Mutex<Vec<Vec<u64>>>> = parts.into_iter().map(Mutex::new).collect();
    let threads = configured_threads().clamp(1, count);
    let share = count.div_ceil(threads.saturating_mul(4)).max(1);
    let tasks = count.div_ceil(share);
    // each task's share of the parts, every new combination of theirs told to `new`
    let each_part = |t: usize, new: &mut dyn FnMut(&[u64])| -> Option<()> {
        let mut table: Vec<u64> = Vec::new();
        let mut found: Vec<u64> = Vec::new();
        for p in (t.saturating_mul(share)..count).take(share) {
            // (freed as soon as they are counted)
            let rows = std::mem::take(&mut *parts.get(p)?.lock().ok()?);
            found.clear();
            list_new(&rows, &mut table, &mut found);
            new(&found);
        }
        Some(())
    };
    let group = |k: u64| match shift {
        Some(shift) => (k >> shift) as usize,
        None => (k / each) as usize,
    };
    if groups <= OWN_COUNTS.get() {
        // a task counts its own: several adding to the same few numbers would wait for one another
        let done = pool::map(tasks, |t| {
            let mut own = vec![0u64; groups];
            each_part(t, &mut |found| {
                if let [n] = own.as_mut_slice() {
                    *n = n.saturating_add(found.len() as u64);
                    return;
                }
                for k in found {
                    if let Some(n) = own.get_mut(group(*k)) {
                        *n = n.saturating_add(1);
                    }
                }
            })?;
            Some(own)
        })?;
        let mut counts = vec![0u64; groups];
        for own in done {
            for (n, more) in counts.iter_mut().zip(own?) {
                *n = n.saturating_add(more);
            }
        }
        return Some(counts);
    }
    let counts: Vec<AtomicU32> = std::iter::repeat_with(|| AtomicU32::new(0))
        .take(groups)
        .collect();
    let done = pool::map(tasks, |t| {
        each_part(t, &mut |found| {
            for n in found.iter().filter_map(|k| counts.get(group(*k))) {
                n.fetch_add(1, Ordering::Relaxed);
            }
        })
    })?;
    done.into_iter().collect::<Option<Vec<()>>>()?;
    Some(counts.into_iter().map(|n| u64::from(n.into_inner())).collect())
}

/// Groups up to which each task of [`combination_counts`] has counts of its own.
const OWN_COUNTS: Seam = Seam::new("scan::tuples::OWN_COUNTS", 1 << 12);

/// Lists in `new` each number of `rows` once; `table` is any room to reuse.
fn list_new(rows: &[Vec<u64>], table: &mut Vec<u64>, new: &mut Vec<u64>) {
    let n: usize = rows.iter().map(Vec::len).sum();
    let places = n.saturating_mul(2).next_power_of_two();
    let mask = places.wrapping_sub(1);
    table.clear();
    // (u64::MAX: a free place, which no combination reaches: 63 bits, or two halves below 2^32 - 1)
    table.resize(places, u64::MAX);
    for k in rows.iter().flatten() {
        // (the high bits chose the part)
        let mut at = mixed(*k) as usize & mask;
        while let Some(held) = table.get_mut(at) {
            if *held == *k {
                break;
            }
            if *held == u64::MAX {
                *held = *k;
                new.push(*k);
                break;
            }
            at = at.wrapping_add(1) & mask;
        }
    }
}

#[cfg(test)]
#[path = "tuples_tests.rs"]
mod tests;

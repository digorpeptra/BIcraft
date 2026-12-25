//! The order of many rows by keys that are dear to make (a text's collation key, a value found in
//! a map): each row's key is made twice at most, never once per comparison, and only a few
//! blocks' keys are held at a time, so sorting millions of rows needs no more memory than the
//! comparisons did. The rows are cut by sampled keys into blocks that follow one another, then
//! each block is sorted on the scan pool. The order is a stable sort's. A key may take the memory of
//! one no longer needed ([`Spare`]): an allocator with one lock for every thread (musl's, the container
//! image's) spends more on a text's key than making it takes.
//! Role: sort row

use std::cmp::Ordering;
use std::sync::{Mutex, PoisonError};

use bicraft_scan::pool;

use crate::preview::limit;

/// Rows sorted together, whose keys are held at once by one thread (few in tests, so that they
/// cross blocks).
pub(super) const BLOCK: usize = limit(4096, 32);

/// Rows sampled per block to choose where the blocks part.
const SAMPLES: usize = 16;

/// Parts [`first`] reads per thread, and the keys they may keep in all when that is more parts
/// than threads.
const PARTS: usize = 8;
const HELD: usize = 1 << 16;

/// A key no longer needed, whose memory the next one may take.
pub(super) type Spare<K> = Option<K>;

/// The positions `0..n` in the order a stable sort by `cmp` of their keys gives; `None` when a
/// row has no key (`key` gives `None` for one `cmp` cannot place among the others, a NaN), when
/// `n` is past 2^32 or when a worker failed: the caller then sorts by comparisons.
pub(super) fn sorted<K: Send + Sync>(
    n: usize,
    key: impl Fn(usize) -> Option<K> + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<u32>> {
    sorted_reusing(n, |i, _| key(i), cmp)
}

/// [`sorted`], `key` given a [`Spare`].
fn sorted_reusing<K: Send + Sync>(
    n: usize,
    key: impl Fn(usize, Spare<K>) -> Option<K> + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<u32>> {
    let end = u32::try_from(n).ok()?;
    // the keys of the blocks sorted, one set per thread at most
    let spares: Mutex<Vec<Vec<K>>> = Mutex::new(Vec::new());
    let held = || spares.lock().unwrap_or_else(PoisonError::into_inner);
    // ties go by position: a total order, the stable sort's
    let order = |a: &(K, u32), b: &(K, u32)| cmp(&a.0, &b.0).then(a.1.cmp(&b.1));
    let sort = |rows: &mut dyn Iterator<Item = u32>| -> Option<Vec<(K, u32)>> {
        let mut spare = held().pop().unwrap_or_default();
        let mut v = rows
            .map(|r| key(r as usize, spare.pop()).map(|k| (k, r)))
            .collect::<Option<Vec<_>>>()?;
        v.sort_unstable_by(order);
        Some(v)
    };
    let positions = |v: Vec<(K, u32)>| {
        let rows = v.iter().map(|(_, r)| *r).collect::<Vec<u32>>();
        held().push(v.into_iter().map(|(k, _)| k).collect());
        rows
    };
    let blocks = n.div_ceil(BLOCK);
    if blocks <= 1 {
        return sort(&mut (0..end)).map(positions);
    }
    // where the blocks part: every `SAMPLES`-th of the sampled keys, in order
    let step = (BLOCK / SAMPLES).max(1);
    let sample = sort(&mut (0..end).step_by(step))?;
    let every = sample.len().div_ceil(blocks).max(1);
    let parts: Vec<(K, u32)> = sample
        .into_iter()
        .enumerate()
        .filter(|(i, _)| *i > 0 && i.is_multiple_of(every))
        .map(|(_, x)| x)
        .collect();
    // the block of each row
    let block_of: Vec<Vec<u32>> = pool::map(blocks, |b| {
        let from = b.saturating_mul(BLOCK);
        let mut spare = None;
        (from..from.saturating_add(BLOCK).min(n))
            .map(|r| {
                let x = (key(r, spare.take())?, u32::try_from(r).ok()?);
                let at = parts.partition_point(|p| order(p, &x) != Ordering::Greater);
                spare = Some(x.0);
                u32::try_from(at).ok()
            })
            .collect::<Option<Vec<u32>>>()
    })?
    .into_iter()
    .collect::<Option<_>>()?;
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(); parts.len().saturating_add(1)];
    for (r, b) in (0..end).zip(block_of.iter().flatten()) {
        rows.get_mut(*b as usize)?.push(r);
    }
    drop((block_of, parts));
    let sorted = pool::map(rows.len(), |b| {
        sort(&mut rows.get(b)?.iter().copied()).map(positions)
    })?;
    let mut out = Vec::with_capacity(n);
    for block in sorted {
        out.extend(block?);
    }
    Some(out)
}

/// The positions `0..n` in the order a stable sort by `cmp` of their keys gives ([`sorted`], or by
/// comparisons when that fails).
pub(super) fn ordered<K: Send + Sync>(
    n: usize,
    key: impl Fn(usize) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Vec<u32> {
    ordered_reusing(n, |i, _| key(i), cmp)
}

/// [`ordered`], `key` given a [`Spare`].
pub(super) fn ordered_reusing<K: Send + Sync>(
    n: usize,
    key: impl Fn(usize, Spare<K>) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Vec<u32> {
    sorted_reusing(n, |i, spare| Some(key(i, spare)), &cmp).unwrap_or_else(|| {
        let mut all: Vec<u32> = (0..u32::try_from(n).unwrap_or(u32::MAX)).collect();
        all.sort_by(|a, b| cmp(&key(*a as usize, None), &key(*b as usize, None)));
        all
    })
}

/// Whether each of `order` (positions sorted by their keys) has the same key as the one before it;
/// `key` is given a [`Spare`].
pub(super) fn ties<K: Send + Sync>(
    order: &[u32],
    key: impl Fn(usize, Spare<K>) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Vec<bool> {
    let block = |b: usize| -> Vec<bool> {
        let from = b.saturating_mul(BLOCK);
        let at = |i: usize, spare: Spare<K>| order.get(i).map(|r| key(*r as usize, spare));
        let mut before = from.checked_sub(1).and_then(|i| at(i, None));
        let mut spare = None;
        (from..from.saturating_add(BLOCK).min(order.len()))
            .map(|i| {
                let k = at(i, spare.take());
                let tied = matches!((&before, &k), (Some(a), Some(b)) if cmp(a, b).is_eq());
                spare = std::mem::replace(&mut before, k);
                tied
            })
            .collect()
    };
    let blocks = order.len().div_ceil(BLOCK);
    pool::map(blocks, block)
        .unwrap_or_else(|| (0..blocks).map(block).collect())
        .concat()
}

/// The positions of `0..n`, in turn, whose key is not after the `take`-th in `cmp`'s order (those
/// tied with it included), without sorting the others. The keys are read by parts, more of them
/// than threads: rows already in some order have all their first keys, or their longest texts, in
/// a few parts. A key is made once, and twice only in a part that left out keys which may be tied
/// with the `take`-th of all. A part keeps `take` keys, and holds twice as many while it is read.
/// Fewer threads than there are work where `take` is not small beside what each would read.
/// `None` when `take` is 0 or not small beside `n`, or when a worker failed.
pub(super) fn first<K: Send + Sync>(
    n: usize,
    take: usize,
    key: impl Fn(usize) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<usize>> {
    first_by(n, take, take.checked_mul(4)?, key, cmp)
}

/// [`first`], where a thread reads `small` positions or more.
pub(super) fn first_by<K: Send + Sync>(
    n: usize,
    take: usize,
    small: usize,
    key: impl Fn(usize) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<usize>> {
    let blocks = n.div_ceil(BLOCK);
    let at = take.checked_sub(1)?;
    let most = n.checked_div(small)?;
    if n <= BLOCK || most == 0 {
        return None;
    }
    let shares = bicraft_scan::configured_threads().min(blocks).min(most).max(1);
    let parts = shares
        .saturating_mul(PARTS)
        .min(blocks)
        .min(most)
        .min(HELD / take)
        .max(shares);
    let size = n.div_ceil(parts);
    let part = |s: usize| {
        let from = s.saturating_mul(size).min(n);
        from..from.saturating_add(size).min(n)
    };
    // the first `take` keys of each part with their positions, the last of them at the end, and
    // whether others were left out
    let kept = pool::map(parts, |s| {
        let mut keys: Vec<(K, usize)> = Vec::new();
        let mut left = false;
        let cut = |keys: &mut Vec<(K, usize)>| {
            let more = keys.len() > take;
            if more {
                keys.select_nth_unstable_by(at, |a, b| cmp(&a.0, &b.0));
                keys.truncate(take);
            }
            more
        };
        for i in part(s) {
            let k = key(i);
            if left && keys.get(at).is_some_and(|w| cmp(&k, &w.0).is_ge()) {
                continue;
            }
            keys.push((k, i));
            if keys.len() > at.saturating_add(take) {
                left |= cut(&mut keys);
            }
        }
        left |= cut(&mut keys);
        (keys, left)
    })?;
    let mut all: Vec<&K> = kept.iter().flat_map(|(keys, _)| keys).map(|(k, _)| k).collect();
    if all.len() > take {
        all.select_nth_unstable_by(at, |a, b| cmp(a, b));
        all.truncate(take);
    }
    let bound = all.into_iter().max_by(|a, b| cmp(a, b))?;
    let out = pool::map(parts, |s| {
        let (keys, left) = kept.get(s)?;
        // (a key left out is not before the last one kept)
        if *left && keys.get(at).is_none_or(|w| cmp(&w.0, bound).is_le()) {
            return Some(part(s).filter(|i| cmp(&key(*i), bound).is_le()).collect());
        }
        let met = keys.iter().filter(|(k, _)| cmp(k, bound).is_le());
        let mut met: Vec<usize> = met.map(|(_, i)| *i).collect();
        met.sort_unstable();
        Some(met)
    })?;
    Some(out.into_iter().collect::<Option<Vec<_>>>()?.concat())
}

/// Puts `rows` in the order `order` lists them (each position once).
pub(super) fn arrange<T>(rows: &mut [T], mut order: Vec<u32>) {
    for start in 0..rows.len().min(order.len()) {
        let mut at = start;
        // the cycle through `start`: each place takes the row meant for it
        while let Some(slot) = order.get_mut(at) {
            let from = std::mem::replace(slot, u32::try_from(at).unwrap_or(u32::MAX)) as usize;
            if from == start || from >= rows.len() {
                break;
            }
            rows.swap(at, from);
            at = from;
        }
    }
}

/// Sorts `rows` as `rows.sort_by(general)` does, comparing keys made once by `key` ([`sorted`]);
/// `cmp` orders two keys as `general` orders their rows. A row without a key leaves the sort to
/// `general`. Rows in order already (what `TOPN` kept, sorted by the same columns) are compared once
/// each and no key is made.
pub(super) fn sort_by_keys<T: Sync, K: Send + Sync>(
    rows: &mut [T],
    key: impl Fn(&T) -> Option<K> + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
    mut general: impl FnMut(&T, &T) -> Ordering,
) {
    if rows.is_sorted_by(|a, b| general(a, b).is_le()) {
        return;
    }
    let all: &[T] = rows;
    match sorted(all.len(), |i| key(all.get(i)?), cmp) {
        Some(order) => arrange(rows, order),
        None => rows.sort_by(general),
    }
}

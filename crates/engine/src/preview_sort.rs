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

/// A value among numbers of one kind.
#[derive(Clone, Copy)]
pub(super) enum Number {
    Blank,
    Whole(i64),
    /// An amount, in ten-thousandths: of another kind than the whole numbers it may be beside.
    Amount(i64),
    Real(f64),
}

/// The parts of one that doubles are looked at as whole numbers of: units, hundredths, ten-thousandths, millionths, then the
/// seconds of a day.
const PARTS_OF_ONE: [f64; 5] = [1.0, 100.0, 10_000.0, 1_000_000.0, 86_400.0];

/// The positions `0..n` in the order of their numbers, blanks first, then what is no number, ties by position, and whether each of
/// them has the number of the one before it. No two are compared when a number and its position go in eight bytes, as whole numbers
/// near one another and amounts do: these are sorted. `None`: `number` gave none for a value, they are of two kinds, or few.
pub(super) fn numbers(
    n: usize,
    number: impl Fn(usize) -> Option<Number> + Sync,
) -> Option<(Vec<u32>, Vec<bool>)> {
    let end = u32::try_from(n).ok()?;
    if n <= BLOCK {
        return None;
    }
    let some = || (0..n).step_by(n.div_ceil(SAMPLED)).filter_map(&number);
    let real = some().any(|x| matches!(x, Number::Real(_)));
    let amounts = some().any(|x| matches!(x, Number::Amount(_)));
    let in_parts = |x: f64, parts: f64| {
        let whole = (x * parts).round();
        (whole.abs() < 1e15 && whole / parts == x).then_some(whole as i64)
    };
    let fits = |parts: &f64| {
        some().all(|x| match x {
            Number::Real(x) => in_parts(x, *parts).is_some(),
            _ => true,
        })
    };
    let parts = PARTS_OF_ONE.into_iter().find(fits);
    // (`Err`: no whole number stands for it; a blank is `None`)
    let whole = |i: usize| match (number(i), real) {
        (Some(Number::Blank), _) => Ok(None),
        (Some(Number::Whole(n)), false) if !amounts => Ok(Some(n)),
        (Some(Number::Amount(n)), false) if amounts => Ok(Some(n)),
        (Some(Number::Real(x)), true) => parts.and_then(|parts| in_parts(x, parts)).map(Some).ok_or(()),
        _ => Err(()),
    };
    let blocks = n.div_ceil(BLOCK);
    let ends = pool::map(blocks, |b| {
        let from = b.saturating_mul(BLOCK);
        let mut ends = (i64::MAX, i64::MIN);
        for i in from..from.saturating_add(BLOCK).min(n) {
            if let Some(n) = whole(i).ok()? {
                ends = (ends.0.min(n), ends.1.max(n));
            }
        }
        Some(ends)
    })?;
    let ends = ends.into_iter().collect::<Option<Vec<_>>>();
    let ends = ends.map(|e| {
        e.into_iter()
            .fold((i64::MAX, i64::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    });
    // the bits a position takes, and those that are left for a number, a blank being before the least
    let low = u32::BITS - end.leading_zeros();
    if let Some((least, most)) = ends
        && (least > most || most.abs_diff(least).saturating_add(1) <= u64::MAX >> low)
    {
        let mut keys: Vec<u64> = pool::filled(n, |from, out: &mut [u64]| {
            for (i, key) in (from..).zip(out) {
                let place = whole(i)
                    .ok()
                    .flatten()
                    .map_or(0, |n| n.abs_diff(least).saturating_add(1));
                *key = place << low | i as u64;
            }
        });
        pool::sort(&mut keys);
        let position = |key: u64| (key & ((1 << low) - 1)) as u32;
        let order = pool::filled(n, |from, out: &mut [u32]| {
            let keys = keys.get(from..).unwrap_or_default();
            out.iter_mut().zip(keys).for_each(|(o, key)| *o = position(*key));
        });
        let tied = pool::filled(n, |from, out: &mut [bool]| {
            let mut before = from
                .checked_sub(1)
                .and_then(|i| keys.get(i))
                .map(|key| key >> low);
            for (o, key) in out.iter_mut().zip(keys.get(from..).unwrap_or_default()) {
                *o = before == Some(key >> low);
                before = Some(key >> low);
            }
        });
        return Some((order, tied));
    }
    // numbers in the order of their bits, once those below zero are turned over
    let key = |i: usize| match (number(i)?, real) {
        (Number::Blank, _) => Some((0u8, 0u64)),
        (Number::Whole(n), false) if !amounts => Some((1, n.cast_unsigned() ^ 1 << 63)),
        (Number::Amount(n), false) if amounts => Some((1, n.cast_unsigned() ^ 1 << 63)),
        (Number::Real(x), true) if x.is_nan() => Some((1, 0)),
        (Number::Real(x), true) => {
            // (the two zeros are one number)
            let bits = if x == 0.0 { 0 } else { x.to_bits() };
            Some((1, if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }))
        }
        _ => None,
    };
    let order = sorted(n, key, Ord::cmp)?;
    let tied = ties(&order, |i, _| key(i).unwrap_or_default(), Ord::cmp);
    Some((order, tied))
}

/// The numbers looked at to choose a part of one.
const SAMPLED: usize = 512;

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
    // (no position is known to come after another but by its key)
    first_by(n, take, take.checked_mul(4)?, (key, cmp), (|_| (), |_, ()| false))
}

/// [`first`], where a thread reads `small` positions or more. `beyond` says at less cost than a key which positions come
/// after another, of which `bound` makes what is needed once: the last of the first ones met so far, by any thread.
pub(super) fn first_by<K: Send + Sync, B>(
    n: usize,
    take: usize,
    small: usize,
    (key, cmp): (impl Fn(usize) -> K + Sync, impl Fn(&K, &K) -> Ordering + Sync),
    (bound, beyond): (impl Fn(usize) -> B + Sync, impl Fn(usize, &B) -> bool + Sync),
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
    // the last of the first `take` keys of a part, the least of them: nothing after it is among the first of all
    let least: Mutex<Option<(K, usize)>> = Mutex::new(None);
    let shared = |last: usize| -> usize {
        let mut held = least.lock().unwrap_or_else(PoisonError::into_inner);
        let k = key(last);
        match &*held {
            Some((l, i)) if cmp(l, &k).is_le() => *i,
            _ => {
                *held = Some((k, last));
                last
            }
        }
    };
    // the first `take` keys of each part with their positions, the last of them at the end, and
    // whether others were left out that may tie with it
    let kept = pool::map(parts, |s| {
        let mut keys: Vec<(K, usize)> = Vec::new();
        let mut left = false;
        let mut last = None;
        let cut = |keys: &mut Vec<(K, usize)>| {
            let more = keys.len() > take;
            if more {
                keys.select_nth_unstable_by(at, |a, b| cmp(&a.0, &b.0));
                keys.truncate(take);
            }
            more
        };
        for i in part(s) {
            if last.as_ref().is_some_and(|b| beyond(i, b)) {
                continue;
            }
            let k = key(i);
            if left && keys.get(at).is_some_and(|w| cmp(&k, &w.0).is_ge()) {
                continue;
            }
            keys.push((k, i));
            if keys.len() > at.saturating_add(take) {
                left |= cut(&mut keys);
                last = keys.get(at).map(|(_, i)| bound(shared(*i)));
            }
        }
        left |= cut(&mut keys);
        (keys, left)
    })?;
    let mut all: Vec<&(K, usize)> = kept.iter().flat_map(|(keys, _)| keys).collect();
    if all.len() > take {
        all.select_nth_unstable_by(at, |a, b| cmp(&a.0, &b.0));
        all.truncate(take);
    }
    let (end, last) = all.into_iter().max_by(|a, b| cmp(&a.0, &b.0))?;
    let out = pool::map(parts, |s| {
        let (keys, left) = kept.get(s)?;
        // (a key left out is not before the last one kept)
        if *left && keys.get(at).is_none_or(|w| cmp(&w.0, end).is_le()) {
            let last = bound(*last);
            let some = part(s).filter(|i| !beyond(*i, &last));
            return Some(some.filter(|i| cmp(&key(*i), end).is_le()).collect());
        }
        let met = keys.iter().filter(|(k, _)| cmp(k, end).is_le());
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

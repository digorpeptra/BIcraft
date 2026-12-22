//! The order of many rows by keys that are dear to make (a text's collation key, a value found in
//! a map): each row's key is made twice at most, never once per comparison, and only a few
//! blocks' keys are held at a time, so sorting millions of rows needs no more memory than the
//! comparisons did. The rows are cut by sampled keys into blocks that follow one another, then
//! each block is sorted on the scan pool. The order is a stable sort's.
//! Role: sort row

use std::cmp::Ordering;

use bicraft_scan::pool;

/// Rows sorted together, whose keys are held at once by one thread (few in tests, so that they
/// cross blocks).
#[cfg(not(test))]
pub(super) const BLOCK: usize = 4096;
#[cfg(test)]
pub(super) const BLOCK: usize = 32;

/// Rows sampled per block to choose where the blocks part.
const SAMPLES: usize = 16;

/// The positions `0..n` in the order a stable sort by `cmp` of their keys gives; `None` when a
/// row has no key (`key` gives `None` for one `cmp` cannot place among the others, a NaN), when
/// `n` is past 2^32 or when a worker failed: the caller then sorts by comparisons.
pub(super) fn sorted<K: Send + Sync>(
    n: usize,
    key: impl Fn(usize) -> Option<K> + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<u32>> {
    let end = u32::try_from(n).ok()?;
    let keyed = |r: u32| key(r as usize).map(|k| (k, r));
    // ties go by position: a total order, the stable sort's
    let order = |a: &(K, u32), b: &(K, u32)| cmp(&a.0, &b.0).then(a.1.cmp(&b.1));
    let sort = |rows: &mut dyn Iterator<Item = u32>| -> Option<Vec<(K, u32)>> {
        let mut v = rows.map(&keyed).collect::<Option<Vec<_>>>()?;
        v.sort_unstable_by(order);
        Some(v)
    };
    let positions = |v: Vec<(K, u32)>| v.into_iter().map(|(_, r)| r).collect::<Vec<u32>>();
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
        (from..from.saturating_add(BLOCK).min(n))
            .map(|r| {
                let x = keyed(u32::try_from(r).ok()?)?;
                let at = parts.partition_point(|p| order(p, &x) != Ordering::Greater);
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
    sorted(n, |i| Some(key(i)), &cmp).unwrap_or_else(|| {
        let mut all: Vec<u32> = (0..u32::try_from(n).unwrap_or(u32::MAX)).collect();
        all.sort_by(|a, b| cmp(&key(*a as usize), &key(*b as usize)));
        all
    })
}

/// Whether each of `order` (positions sorted by their keys) has the same key as the one before it.
pub(super) fn ties<K: Send + Sync>(
    order: &[u32],
    key: impl Fn(usize) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Vec<bool> {
    let block = |b: usize| -> Vec<bool> {
        let from = b.saturating_mul(BLOCK);
        let at = |i: usize| order.get(i).map(|r| key(*r as usize));
        let mut before = from.checked_sub(1).and_then(at);
        (from..from.saturating_add(BLOCK).min(order.len()))
            .map(|i| {
                let k = at(i);
                let tied = matches!((&before, &k), (Some(a), Some(b)) if cmp(a, b).is_eq());
                before = k;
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
/// tied with it included), without sorting the others: each key is made twice, and each thread
/// holds at most `2 * take` of them. `None` when `take` is 0 or not small beside `n`, or when a
/// worker failed.
pub(super) fn first<K: Send + Sync>(
    n: usize,
    take: usize,
    key: impl Fn(usize) -> K + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
) -> Option<Vec<usize>> {
    let shares = bicraft_scan::configured_threads().min(n.div_ceil(BLOCK)).max(1);
    let at = take.checked_sub(1)?;
    if n <= BLOCK || take.checked_mul(4)?.checked_mul(shares)? > n {
        return None;
    }
    let size = n.div_ceil(shares);
    let share = |s: usize| {
        let from = s.saturating_mul(size).min(n);
        from..from.saturating_add(size).min(n)
    };
    let cut = |keys: &mut Vec<K>| {
        if keys.len() > take {
            keys.select_nth_unstable_by(at, &cmp);
            keys.truncate(take);
        }
    };
    let kept = pool::map(shares, |s| {
        let mut keys: Vec<K> = Vec::new();
        // the `take`-th of the keys met before the last cut, at the end of the kept ones
        let mut full = false;
        for k in share(s).map(&key) {
            if full && keys.get(at).is_some_and(|w| cmp(&k, w).is_ge()) {
                continue;
            }
            keys.push(k);
            if keys.len() >= take.saturating_mul(2) {
                cut(&mut keys);
                full = true;
            }
        }
        cut(&mut keys);
        keys
    })?;
    let mut kept: Vec<K> = kept.into_iter().flatten().collect();
    cut(&mut kept);
    let bound = kept.into_iter().max_by(&cmp)?;
    let out = pool::map(shares, |s| {
        share(s)
            .filter(|i| cmp(&key(*i), &bound).is_le())
            .collect::<Vec<usize>>()
    })?;
    Some(out.concat())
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
/// `general`.
pub(super) fn sort_by_keys<T: Sync, K: Send + Sync>(
    rows: &mut [T],
    key: impl Fn(&T) -> Option<K> + Sync,
    cmp: impl Fn(&K, &K) -> Ordering + Sync,
    general: impl FnMut(&T, &T) -> Ordering,
) {
    let all: &[T] = rows;
    match sorted(all.len(), |i| key(all.get(i)?), cmp) {
        Some(order) => arrange(rows, order),
        None => rows.sort_by(general),
    }
}

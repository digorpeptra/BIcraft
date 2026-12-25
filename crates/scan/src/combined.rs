//! The combinations of several grouping columns that some rows hold, numbered.
//!
//! Role: group row column (fast-path)
//!
//! A [`Key`](crate::Key) has a group for every combination its columns could make: 100,000
//! customers by 2,000 products are 200 million, of which a million sales hold at most a million.
//! [`Combined`] lists those the selected rows hold, in the order of their codes, and gives each
//! row the number of its own: a column of numbers like any other, by which every kernel groups.
//!
//! The rows are routed by ranges of combinations drawn from a sample of them, so the ranges are
//! about as long whatever the data; each range is sorted by one task, and the ranges follow one
//! another.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::{
    BLOCK, Col, FirstRow, Key, KeyPart, MORSEL, Plan, Scratch, Selection, configured_threads, pool,
    scan_groups, too_small,
};

/// Rows a range holds, about.
const RANGE_ROWS: usize = 1 << 14;
/// Most ranges.
const MAX_RANGES: usize = 1 << 10;
/// Rows of the sample per range.
const SAMPLED: usize = 32;
/// Bytes a routed row takes: its combination, and its place in its morsel.
const ROW_BYTES: usize = 10;

/// Most groups 32 bits number.
const GROUPS_32: usize = u32::MAX as usize;

/// The combinations of columns' codes that rows hold (see the module's notes).
#[derive(Debug, Clone, Default)]
pub struct Combined {
    /// The number of each row's combination; 0 for a row the selection leaves out.
    ids: Vec<u32>,
    /// The combinations, ascending: the sum of each code times its column's stride.
    keys: Vec<u64>,
    /// Codes of each column, and its stride.
    parts: Vec<(usize, u64)>,
    /// Where the combinations `k >> shift` start.
    starts: Vec<u32>,
    shift: u32,
    /// Rows the selection keeps.
    rows: usize,
}

/// The strides of columns of `cards` codes, the first varying slowest; `None`: more combinations
/// than 64 bits count.
fn strides(cards: &[usize]) -> Option<Vec<(usize, u64)>> {
    let mut stride = 1u64;
    let mut out = Vec::with_capacity(cards.len());
    for c in cards.iter().rev() {
        out.push((*c, stride));
        stride = stride.checked_mul(u64::try_from((*c).max(1)).ok()?)?;
    }
    out.reverse();
    Some(out)
}

/// The columns of a grouping read as two numbers of 32 bits: how many go to the first one.
/// `None`: they do not fit.
fn halves(cards: &[usize]) -> Option<usize> {
    let fits = |c: &[usize]| {
        let n = c.iter().try_fold(1u64, |a, c| a.checked_mul((*c).max(1) as u64));
        n.is_some_and(|n| n <= GROUPS_32 as u64)
    };
    (0..=cards.len()).find(|k| {
        let (hi, lo) = cards.split_at_checked(*k).unwrap_or((cards, &[]));
        fits(hi) && fits(lo)
    })
}

impl Combined {
    /// Whether [`Combined::of`] numbers the combinations of columns of `cards` codes.
    pub fn fits(cards: &[usize]) -> bool {
        halves(cards).is_some()
    }

    /// Bytes [`Combined::of`] holds at once for `kept` of `rows` rows.
    pub fn bytes_for(rows: usize, kept: usize) -> usize {
        // (the combinations of each range, then all of them together, or the rows' combinations)
        rows.saturating_mul(4)
            .saturating_add(kept.saturating_mul((ROW_BYTES + 8).max(16 + 2)))
    }

    /// The combinations of `parts` the `kept` rows `sel` selects hold (`kept`: about how many, to
    /// size the ranges). `None`: they do not fit in 64 bits ([`Combined::fits`]), or a worker
    /// failed.
    pub fn of(sel: &Selection<'_>, parts: &[KeyPart<'_>], kept: usize) -> Option<Combined> {
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        let (hi, lo) = parts.split_at_checked(halves(&cards)?)?;
        let read = Reader {
            hi: Plan::new(sel, &Key::within(hi.to_vec(), GROUPS_32)?),
            lo: Plan::new(&Selection::all(sel.rows), &Key::within(lo.to_vec(), GROUPS_32)?),
            step: lo
                .iter()
                .fold(1u64, |a, p| a.saturating_mul(p.card.max(1) as u64)),
        };
        // (a row is told by 32 bits)
        u32::try_from(sel.rows).ok()?;
        let morsels = sel.rows.div_ceil(MORSEL);
        let splits = read.splits(sel.rows, kept);
        let ranges = splits.len().saturating_add(1);
        let mut routed = pool_or_one(sel.rows, morsels, |m| {
            let start = m.saturating_mul(MORSEL);
            read.routed(start, start.saturating_add(MORSEL).min(sel.rows), &splits)
        })?;
        // each range's combinations; each of its rows is given the place of its own among them
        let ids: Vec<AtomicU32> = (0..sel.rows).map(|_| AtomicU32::new(0)).collect();
        let sorted = pool_or_one(sel.rows, ranges, |r| {
            let of = || routed.iter().enumerate().map(|(m, t)| (m, t.range(r)));
            let held = of().map(|(_, t)| t.clone().count()).sum();
            let rows = of().flat_map(|(m, t)| {
                let start = m.wrapping_mul(MORSEL) as u32;
                t.map(move |(k, at)| (*k, start.wrapping_add(u32::from(*at))))
            });
            let all = || of().flat_map(|(_, t)| t.map(|(k, _)| *k));
            let (low, high) = all().fold((u64::MAX, 0), |(l, h), k| (l.min(k), h.max(k)));
            let mut keys = Vec::new();
            let mut number = |k: u64, row: u32| {
                if keys.last() != Some(&k) {
                    keys.push(k);
                }
                if let Some(id) = ids.get(row as usize) {
                    id.store(keys.len().saturating_sub(1) as u32, Ordering::Relaxed);
                }
            };
            if high.wrapping_sub(low) <= u64::from(u32::MAX) {
                // a combination and its row in one number, which sorts twice as fast
                let mut both: Vec<u64> = Vec::with_capacity(held);
                both.extend(rows.map(|(k, row)| (k.wrapping_sub(low) << 32) | u64::from(row)));
                both.sort_unstable();
                for x in both {
                    number(low.wrapping_add(x >> 32), x as u32);
                }
            } else {
                let mut both: Vec<(u64, u32)> = Vec::with_capacity(held);
                both.extend(rows);
                both.sort_unstable_by_key(|(k, _)| *k);
                for (k, row) in both {
                    number(k, row);
                }
            }
            keys.shrink_to_fit();
            keys
        })?;
        // (let go of before the combinations are put together)
        for t in &mut routed {
            t.keys = Vec::new();
        }
        let count: usize = sorted.iter().map(Vec::len).sum();
        u32::try_from(count).ok()?;
        let mut from = Vec::with_capacity(ranges);
        let mut keys = Vec::with_capacity(count);
        for k in sorted {
            from.push(keys.len() as u32);
            keys.extend_from_slice(&k);
        }
        // the place in a range becomes the number among all
        pool_or_one(sel.rows, morsels, |m| {
            let (Some(t), Some(ids)) = (routed.get(m), ids.get(m.saturating_mul(MORSEL)..)) else {
                return;
            };
            for (r, from) in from.iter().enumerate().skip(1) {
                for at in t.rows_of(r) {
                    if let Some(id) = ids.get(usize::from(*at)) {
                        id.store(id.load(Ordering::Relaxed).wrapping_add(*from), Ordering::Relaxed);
                    }
                }
            }
        })?;
        let rows = routed.iter().map(|t| t.rows.len()).sum();
        let shift = shift_for(keys.last().copied().unwrap_or(0), keys.len());
        let mut out = Combined {
            ids: ids.into_iter().map(AtomicU32::into_inner).collect(),
            keys,
            parts: strides(&cards)?,
            starts: Vec::new(),
            shift,
            rows,
        };
        out.starts = out.index();
        Some(out)
    }

    /// Where the combinations of each `k >> shift` start.
    fn index(&self) -> Vec<u32> {
        let last = self.keys.last().map_or(0, |k| (k >> self.shift) as usize);
        let mut starts = vec![0u32; last.saturating_add(2)];
        for k in &self.keys {
            if let Some(n) = starts.get_mut((k >> self.shift) as usize + 1) {
                *n += 1;
            }
        }
        let mut n = 0u32;
        for s in &mut starts {
            n = n.wrapping_add(*s);
            *s = n;
        }
        starts
    }

    /// How many combinations there are.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The rows the selection kept.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The number of each row's combination (0 for a row left out).
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// The first row of each combination among those of `sel`, the rows it was made for, with the
    /// combinations' numbers. `None`: a worker failed.
    pub fn first_rows(&self, sel: &Selection<'_>) -> Option<(Vec<u32>, Vec<u32>)> {
        let key = Key::within(
            vec![KeyPart {
                codes: Col::Plain(&self.ids),
                lut: None,
                card: self.len(),
            }],
            GROUPS_32,
        )?;
        let first = scan_groups(sel, &key, None, 4, FirstRow::new)?;
        let met = |(_, row): &(u32, u32)| *row != u32::MAX;
        Some((0u32..).zip(first.0).filter(met).map(|(i, row)| (row, i)).unzip())
    }

    /// The combinations alone, without the rows' numbers.
    pub fn without_ids(self) -> Combined {
        Combined {
            ids: Vec::new(),
            ..self
        }
    }

    /// The number of the combination `codes` (one per column, in order); `None`: no row holds it.
    pub fn id(&self, codes: impl IntoIterator<Item = u32>) -> Option<usize> {
        let mut k = 0u64;
        let mut codes = codes.into_iter();
        for (card, stride) in &self.parts {
            let c = codes.next()?;
            if c as usize >= (*card).max(1) {
                return None;
            }
            k = k.checked_add(u64::from(c).checked_mul(*stride)?)?;
        }
        let at = usize::try_from(k >> self.shift).ok()?;
        let from = *self.starts.get(at)? as usize;
        let to = *self.starts.get(at.checked_add(1)?)? as usize;
        let i = self.keys.get(from..to)?.binary_search(&k).ok()?;
        from.checked_add(i)
    }

    /// The codes of combination `i`, one per column, into `out`.
    pub fn codes(&self, i: usize, out: &mut Vec<u32>) {
        out.clear();
        out.resize(self.parts.len(), 0);
        self.codes_into(i, out);
    }

    /// [`Combined::codes`] into as many places.
    pub fn codes_into(&self, i: usize, out: &mut [u32]) {
        let mut k = self.keys.get(i).copied().unwrap_or(0);
        for (o, (_, stride)) in out.iter_mut().zip(&self.parts) {
            let c = k / (*stride).max(1);
            k -= c * stride;
            *o = u32::try_from(c).unwrap_or(u32::MAX);
        }
    }

    pub fn bytes(&self) -> usize {
        self.ids
            .len()
            .saturating_add(self.starts.len())
            .saturating_mul(4)
            .saturating_add(self.keys.len().saturating_mul(8))
    }
}

/// The shift that leaves about two combinations per start, `last` being the greatest of `n`.
fn shift_for(last: u64, n: usize) -> u32 {
    let starts = (n as u64 / 2).max(1).next_power_of_two();
    let bits = u64::BITS - last.leading_zeros();
    bits.saturating_sub(starts.trailing_zeros())
}

/// `task(i)` for `i` in `0..n`: on this thread when `rows` are few.
fn pool_or_one<T: Send>(rows: usize, n: usize, task: impl Fn(usize) -> T + Sync) -> Option<Vec<T>> {
    if too_small(rows) || configured_threads() <= 1 {
        return Some((0..n).map(task).collect());
    }
    // a few tasks a thread, each of consecutive `i`
    let tasks = configured_threads().saturating_mul(4).min(n).max(1);
    let share = n.div_ceil(tasks).max(1);
    let parts = pool::map(n.div_ceil(share), |t| {
        let from = t.saturating_mul(share);
        (from..from.saturating_add(share).min(n))
            .map(&task)
            .collect::<Vec<T>>()
    })?;
    Some(parts.into_iter().flatten().collect())
}

/// The selected rows of a morsel by range of combinations, in their order: millions of rows hold no
/// more than they need, in two lists for each morsel.
struct Routed {
    /// Each row's combination.
    keys: Vec<u64>,
    /// Each row's place in the morsel.
    rows: Vec<u16>,
    /// Where each range starts, and where the last one ends.
    starts: Vec<u32>,
}

// (a row's place in its morsel fits)
const _: () = assert!(MORSEL <= 1 << 16);

impl Routed {
    /// Where the rows of range `r` are.
    fn at(&self, r: usize) -> std::ops::Range<usize> {
        let start = |r: usize| self.starts.get(r).map_or(0, |s| *s as usize);
        start(r)..start(r.saturating_add(1))
    }

    /// The combination and the place of each row of range `r`.
    fn range(&self, r: usize) -> impl Iterator<Item = (&u64, &u16)> + Clone {
        let keys = self.keys.get(self.at(r)).unwrap_or_default();
        keys.iter().zip(self.rows_of(r))
    }

    /// The place of each row of range `r`.
    fn rows_of(&self, r: usize) -> &[u16] {
        self.rows.get(self.at(r)).unwrap_or_default()
    }
}

#[derive(Default)]
struct Scratches {
    hi: Scratch,
    lo: Scratch,
}

/// Reads the combination of each selected row.
struct Reader<'a> {
    /// The first columns, and the selection.
    hi: Plan<'a>,
    /// The other columns.
    lo: Plan<'a>,
    /// Combinations of the other columns.
    step: u64,
}

impl Reader<'_> {
    /// Calls `f(row, combination)` for each selected row of `start..start + len`.
    fn each(&self, start: usize, len: usize, scr: &mut Scratches, mut f: impl FnMut(usize, u64)) {
        let hi = &mut scr.hi;
        if self.hi.none {
            return;
        }
        hi.ok.resize(len, false);
        if self.hi.block(start, &mut hi.ok, &mut hi.preds) == 0 {
            return;
        }
        self.hi.groups(start, len, &mut hi.keys, &mut hi.groups);
        self.lo.groups(start, len, &mut scr.lo.keys, &mut scr.lo.groups);
        for (i, ((ok, a), b)) in hi.ok.iter().zip(&hi.groups).zip(&scr.lo.groups).enumerate() {
            if *ok {
                f(
                    start.wrapping_add(i),
                    u64::from(*a).wrapping_mul(self.step).wrapping_add(u64::from(*b)),
                );
            }
        }
    }

    /// The selected rows of `start..end`, a morsel's, by the ranges `splits` part.
    fn routed(&self, start: usize, end: usize, splits: &[u64]) -> Routed {
        let mut scr = Scratches::default();
        let mut met: Vec<(u64, u16, u16)> = Vec::with_capacity(end.saturating_sub(start));
        let mut starts = vec![0u32; splits.len().saturating_add(2)];
        for at in (start..end).step_by(BLOCK) {
            self.each(at, BLOCK.min(end - at), &mut scr, |row, k| {
                // (at most `MAX_RANGES`)
                let r = splits.partition_point(|s| *s <= k);
                if let Some(n) = starts.get_mut(r.saturating_add(1)) {
                    *n = n.wrapping_add(1);
                }
                met.push((k, row.wrapping_sub(start) as u16, r as u16));
            });
        }
        let mut n = 0u32;
        for s in &mut starts {
            n = n.wrapping_add(*s);
            *s = n;
        }
        let mut next = starts.clone();
        let (mut keys, mut rows) = (vec![0u64; met.len()], vec![0u16; met.len()]);
        for (k, row, r) in met {
            let Some(at) = next.get_mut(usize::from(r)) else {
                continue;
            };
            if let (Some(key), Some(slot)) = (keys.get_mut(*at as usize), rows.get_mut(*at as usize)) {
                (*key, *slot) = (k, row);
            }
            *at = at.wrapping_add(1);
        }
        Routed { keys, rows, starts }
    }

    /// The first combination of each range but the first, from the combinations of blocks spread
    /// over the rows.
    fn splits(&self, rows: usize, kept: usize) -> Vec<u64> {
        let ranges = kept.div_ceil(RANGE_ROWS).clamp(1, MAX_RANGES);
        if ranges == 1 {
            return Vec::new();
        }
        // as many rows as `ranges * SAMPLED` selected ones need
        let read = (ranges * SAMPLED)
            .saturating_mul(rows.div_ceil(kept.max(1)))
            .min(rows);
        let blocks = read.div_ceil(BLOCK).max(ranges.min(rows.div_ceil(BLOCK)));
        let every = rows.div_ceil(BLOCK).div_ceil(blocks).max(1);
        let mut scr = Scratches::default();
        let mut sample = Vec::new();
        for at in (0..rows).step_by(BLOCK.saturating_mul(every)) {
            self.each(at, BLOCK.min(rows - at), &mut scr, |_, k| sample.push(k));
        }
        sample.sort_unstable();
        let mut out: Vec<u64> = (1..ranges)
            .filter_map(|r| sample.get(r.saturating_mul(sample.len()) / ranges).copied())
            .collect();
        out.dedup();
        out
    }
}

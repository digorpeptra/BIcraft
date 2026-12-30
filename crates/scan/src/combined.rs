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

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::{
    BLOCK, Col, FirstRow, Key, KeyPart, MORSEL, MORSEL_ROWS, MOST, Packed, Plan, Scratch, Selection,
    configured_threads, list_rows, pool, scan_groups, too_small,
};

/// Rows a range holds, about.
const RANGE_ROWS: Seam = Seam::new("scan::combined::RANGE_ROWS", 1 << 14);
/// Most ranges.
const MAX_RANGES: Seam = Seam::new("scan::combined::MAX_RANGES", 1 << 10);
/// Rows of the sample per range.
const SAMPLED: Seam = Seam::new("scan::combined::SAMPLED", 32);
/// Combinations the columns could make, for each row kept, up to which a bit for each tells those the rows
/// meet ([`Combined::met`]), and most of them: 32 MB.
const PLACES_PER_ROW: Seam = Seam::new("scan::combined::PLACES_PER_ROW", 8);
const MOST_PLACES: usize = 1 << 28;
/// Bytes a routed row takes: its combination, and its place in its morsel.
const ROW_BYTES: usize = 10;

/// Most groups 32 bits number.
pub(super) const GROUPS_32: usize = u32::MAX as usize;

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
pub(super) fn halves(cards: &[usize]) -> Option<usize> {
    let fits = |c: &[usize]| {
        let n = c.iter().try_fold(1u64, |a, c| a.checked_mul((*c).max(1) as u64));
        n.is_some_and(|n| n <= GROUPS_32 as u64)
    };
    (0..=cards.len()).find(|k| {
        let (hi, lo) = cards.split_at_checked(*k).unwrap_or((cards, &[]));
        fits(hi) && fits(lo)
    })
}

/// How many columns each number of 32 bits reads, in order, the fewest that read them all: two where they
/// do ([`halves`]), more for columns of many values each. `None`: their combinations pass 64 bits, or the
/// codes of one column 32.
fn shares(cards: &[usize]) -> Option<Vec<usize>> {
    if let Some(hi) = halves(cards) {
        return Some(vec![hi, cards.len().saturating_sub(hi)]);
    }
    strides(cards)?;
    let mut out = Vec::new();
    let (mut n, mut taken) = (1u64, 0usize);
    for c in cards {
        let c = u64::try_from((*c).max(1))
            .ok()
            .filter(|c| *c <= GROUPS_32 as u64)?;
        // (both within 32 bits)
        n = n.saturating_mul(c);
        if n > GROUPS_32 as u64 {
            out.push(taken);
            (n, taken) = (c, 0);
        }
        taken = taken.saturating_add(1);
    }
    out.push(taken);
    Some(out)
}

impl Combined {
    /// Whether [`Combined::of`] numbers the combinations of columns of `cards` codes.
    pub fn fits(cards: &[usize]) -> bool {
        shares(cards).is_some()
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
        let read = Reader::new(sel, parts)?;
        // (a row is told by 32 bits)
        u32::try_from(sel.rows).ok()?;
        let every = cards.iter().try_fold(1usize, |a, c| a.checked_mul((*c).max(1)));
        if let Some(every) =
            every.filter(|n| *n <= kept.saturating_mul(PLACES_PER_ROW.get()).min(MOST_PLACES))
        {
            return Combined::met(sel.rows, &read, every, &cards);
        }
        let morsels = sel.rows.div_ceil(MORSEL.get());
        let splits = read.splits(sel.rows, kept);
        let ranges = splits.len().saturating_add(1);
        let mut routed = pool_or_one(sel.rows, morsels, |m| {
            let start = m.saturating_mul(MORSEL.get());
            read.routed(start, start.saturating_add(MORSEL.get()).min(sel.rows), &splits)
        })?;
        // each range's combinations; each of its rows is given the place of its own among them
        let ids: Vec<AtomicU32> = (0..sel.rows).map(|_| AtomicU32::new(0)).collect();
        let sorted = pool_or_one(sel.rows, ranges, |r| {
            let of = || routed.iter().enumerate().map(|(m, t)| (m, t.range(r)));
            let held = of().map(|(_, t)| t.clone().count()).sum();
            let rows = of().flat_map(|(m, t)| {
                let start = m.wrapping_mul(MORSEL.get()) as u32;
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
            let (Some(t), Some(ids)) = (routed.get(m), ids.get(m.saturating_mul(MORSEL.get())..)) else {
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

    /// [`Combined::of`] columns that could make few combinations beside the rows, `every` of them: a bit for each
    /// tells those the rows meet, and how many are met before it gives its number. No row is sorted.
    fn met(rows: usize, read: &Reader<'_>, every: usize, cards: &[usize]) -> Option<Combined> {
        let met: Vec<AtomicU64> = std::iter::repeat_with(AtomicU64::default)
            .take(every.div_ceil(64))
            .collect();
        let blocks = |m: usize| {
            let start = m.saturating_mul(MORSEL.get());
            let end = start.saturating_add(MORSEL.get()).min(rows);
            (start..end)
                .step_by(BLOCK)
                .map(move |at| (at, BLOCK.min(end.saturating_sub(at))))
        };
        let morsels = rows.div_ceil(MORSEL.get());
        let kept = pool_or_one(rows, morsels, |m| {
            let (mut scr, mut kept) = (Scratches::default(), 0usize);
            for (at, len) in blocks(m) {
                read.each(at, len, &mut scr, |_, k| {
                    kept = kept.wrapping_add(1);
                    if let Some(w) = met.get((k / 64) as usize) {
                        let bit = 1u64 << (k % 64);
                        // (most rows meet one met before: nothing is written, and no thread waits for another)
                        if w.load(Ordering::Relaxed) & bit == 0 {
                            w.fetch_or(bit, Ordering::Relaxed);
                        }
                    }
                });
            }
            kept
        })?;
        // each word with how many combinations the words before it have
        let mut count = 0u32;
        let mut keys: Vec<u64> = Vec::new();
        let words: Vec<(u64, u32)> = (0u64..)
            .step_by(64)
            .zip(met)
            .map(|(first, w)| {
                let (w, before) = (w.into_inner(), count);
                count = count.wrapping_add(w.count_ones());
                let mut left = w;
                while left != 0 {
                    keys.push(first.wrapping_add(u64::from(left.trailing_zeros())));
                    left &= left - 1;
                }
                (w, before)
            })
            .collect();
        let ids: Vec<AtomicU32> = (0..rows).map(|_| AtomicU32::new(0)).collect();
        pool_or_one(rows, morsels, |m| {
            let mut scr = Scratches::default();
            for (at, len) in blocks(m) {
                read.each(at, len, &mut scr, |row, k| {
                    if let (Some((w, before)), Some(id)) = (words.get((k / 64) as usize), ids.get(row)) {
                        let lower = w & ((1u64 << (k % 64)) - 1);
                        id.store(before.wrapping_add(lower.count_ones()), Ordering::Relaxed);
                    }
                });
            }
        })?;
        let shift = shift_for(keys.last().copied().unwrap_or(0), keys.len());
        let mut out = Combined {
            ids: ids.into_iter().map(AtomicU32::into_inner).collect(),
            keys,
            parts: strides(cards)?,
            starts: Vec::new(),
            shift,
            rows: kept.iter().sum(),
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

    /// The codes of the last columns of combination `i`, as many as `out` has places, and what the columns
    /// before them make of it: the code of the one column there is, 0 for none.
    pub fn last_codes(&self, i: usize, out: &mut [u32]) -> u32 {
        let mut k = self.keys.get(i).copied().unwrap_or(0);
        let last = self.parts.len().saturating_sub(out.len());
        let mut before = 0;
        for (at, (_, stride)) in self.parts.iter().enumerate() {
            let c = k / (*stride).max(1);
            k -= c * stride;
            let c = u32::try_from(c).unwrap_or(u32::MAX);
            match at.checked_sub(last) {
                None => before = c,
                Some(at) => {
                    if let Some(o) = out.get_mut(at) {
                        *o = c;
                    }
                }
            }
        }
        before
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
    // (a few combinations of which one is numbered 2^63 or more: a number is moved by fewer bits than it has)
    bits.saturating_sub(starts.trailing_zeros()).min(u64::BITS - 1)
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
const _: () = assert!(MORSEL_ROWS <= 1 << 16);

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
pub(super) struct Scratches {
    hi: Scratch,
    lo: Scratch,
    /// The part of each row's combination that [`Reader::own`] gives.
    own: Vec<u64>,
    /// The groups of a plan of [`Reader::between`].
    between: Vec<u32>,
}

/// Reads the combination of each selected row.
pub(super) struct Reader<'a> {
    /// The first columns, and the selection.
    hi: Plan<'a>,
    /// The columns between them and the last ones, each plan with its stride: none where two numbers of 32
    /// bits read them all.
    between: Vec<(Plan<'a>, u64)>,
    /// The last columns.
    lo: Plan<'a>,
    /// Combinations of the columns after the first ones.
    step: u64,
    /// Columns read by their data ids, without a table of their codes.
    own: Vec<Own<'a>>,
}

/// A column whose distinct data ids are its distinct values: a table of its codes, as long as its values
/// are many, would only number them again.
#[derive(Clone, Copy)]
struct Own<'a> {
    column: &'a Packed,
    /// The largest id that holds no value: such ids are the blank, and below the others.
    blank: u32,
    /// Bits below the column's in a combination.
    shift: u32,
}

impl<'a> Own<'a> {
    /// The column of `p` read so, and the bits it takes.
    fn of(p: &KeyPart<'a>, shift: u32) -> Option<(Own<'a>, u32)> {
        let (Col::Packed(column), None) = (p.codes, p.lut) else {
            return None;
        };
        let places = column.places();
        if places < OWN_PLACES.get() || !column.knows_ids() {
            return None;
        }
        let held = column.value_ids()?;
        let first = held.iter().position(|w| *w != 0)?;
        let first = first * 64 + held.get(first)?.trailing_zeros() as usize;
        let values: usize = held.iter().map(|w| w.count_ones() as usize).sum();
        if values != places - first {
            return None;
        }
        // (ids far apart are told apart as they are: their places would be looked up row by row)
        let blank = column.last_blank_id();
        let bits = u32::BITS - column.max_id().max(blank).leading_zeros();
        Some((Own { column, blank, shift }, bits))
    }

    /// Adds the column's part to the combinations of the rows `rows` of `start..start + len` (every one
    /// when `None`).
    fn add(&self, (start, len): (usize, usize), rows: Option<&[u32]>, buf: &mut Vec<u32>, to: &mut [u64]) {
        match rows {
            Some(rows) => self.column.gather_ids(start, len, rows, buf),
            None => {
                buf.resize(len, 0);
                self.column.fill_ids(start, buf);
            }
        }
        for (k, id) in to.iter_mut().zip(buf.iter()) {
            *k |= u64::from((*id).max(self.blank)) << self.shift;
        }
    }
}

/// Adds `groups`, each times `stride`, to the combinations `to`.
fn add_strides(to: &mut [u64], groups: &[u32], stride: u64) {
    for (k, g) in to.iter_mut().zip(groups) {
        *k = k.wrapping_add(u64::from(*g).wrapping_mul(stride));
    }
}

/// Places of a column from which it is read by its ids: a shorter table costs nothing to make.
const OWN_PLACES: Seam = Seam::new("scan::combined::OWN_PLACES", 1 << 12);

impl<'a> Reader<'a> {
    /// `None`: the combinations of `parts` do not fit in 64 bits.
    pub(super) fn new(sel: &Selection<'a>, parts: &[KeyPart<'a>]) -> Option<Reader<'a>> {
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        let shares = shares(&cards)?;
        let (first, others) = shares.split_first()?;
        let (hi, mut rest) = parts.split_at_checked(*first)?;
        let made = |p: &[KeyPart<'a>]| p.iter().fold(1u64, |a, p| a.saturating_mul(p.card.max(1) as u64));
        let step = made(rest);
        let (_, others) = others.split_last()?;
        let mut between = Vec::with_capacity(others.len());
        for n in others {
            let (own, after) = rest.split_at_checked(*n)?;
            let plan = Plan::beside(sel.rows, &Key::within(own.to_vec(), GROUPS_32)?);
            between.push((plan, made(after)));
            rest = after;
        }
        Some(Reader {
            hi: Plan::new(sel, &Key::within(hi.to_vec(), GROUPS_32)?),
            between,
            lo: Plan::beside(sel.rows, &Key::within(rest.to_vec(), GROUPS_32)?),
            step,
            own: Vec::new(),
        })
    }

    /// The combinations of `values` in the groups of `by`: the group above the lowest bits, whose number
    /// is returned. `None`: they need more than 63.
    pub(super) fn by_groups(
        sel: &Selection<'a>,
        by: &[KeyPart<'a>],
        values: &[KeyPart<'a>],
    ) -> Option<(Reader<'a>, u32)> {
        let by_group = Key::within(by.to_vec(), GROUPS_32)?;
        let bits = |n: usize| usize::BITS - n.leading_zeros();
        let mut own = Vec::new();
        let mut lo: Vec<KeyPart<'a>> = Vec::new();
        let mut shift = 0u32;
        for p in values {
            match Own::of(p, shift) {
                Some((o, more)) => {
                    own.push(o);
                    shift = shift.saturating_add(more);
                }
                None => lo.push(*p),
            }
        }
        let lo = Key::within(lo, GROUPS_32)?;
        // (the columns read by a table lie below those read by their ids)
        let below = bits(lo.groups());
        for o in &mut own {
            o.shift = o.shift.saturating_add(below);
        }
        let shift = shift.saturating_add(below);
        if shift.saturating_add(bits(by_group.groups())) > 63 {
            return None;
        }
        let read = Reader {
            hi: Plan::new(sel, &by_group),
            between: Vec::new(),
            lo: Plan::beside(sel.rows, &lo),
            step: 1u64 << shift,
            own,
        };
        Some((read, shift))
    }

    /// Calls `f(row, combination)` for each selected row of `start..start + len`.
    pub(super) fn each(&self, start: usize, len: usize, scr: &mut Scratches, mut f: impl FnMut(usize, u64)) {
        let hi = &mut scr.hi;
        if self.hi.none {
            return;
        }
        hi.ok.resize(len, false);
        let kept = self.hi.block(start, &mut hi.ok, &mut hi.preds);
        if kept == 0 {
            return;
        }
        let of = |a: &u32, b: &u32| u64::from(*a).wrapping_mul(self.step).wrapping_add(u64::from(*b));
        if (len - kept).saturating_mul(MOST.get()) >= len {
            // the filters drop many rows: the others alone are read
            let Scratch {
                ok,
                rows,
                groups,
                keys,
                values,
                ..
            } = hi;
            list_rows(ok, kept, rows);
            keys.resize_with(keys.len().max(1), Vec::new);
            if let Some(buf) = keys.first_mut() {
                self.hi.groups_at(start, len, rows, buf, groups);
            }
            self.lo.groups_at(start, len, rows, values, &mut scr.lo.groups);
            let each = rows.iter().zip(groups.iter()).zip(&scr.lo.groups);
            if self.own.is_empty() && self.between.is_empty() {
                each.for_each(|((r, a), b)| f(start.wrapping_add(*r as usize), of(a, b)));
                return;
            }
            scr.own.clear();
            scr.own.resize(kept, 0);
            for o in &self.own {
                o.add((start, len), Some(rows), values, &mut scr.own);
            }
            for (plan, stride) in &self.between {
                plan.groups_at(start, len, rows, values, &mut scr.between);
                add_strides(&mut scr.own, &scr.between, *stride);
            }
            for (((r, a), b), own) in each.zip(&scr.own) {
                f(start.wrapping_add(*r as usize), of(a, b).wrapping_add(*own));
            }
            return;
        }
        self.hi.groups(start, len, &mut hi.keys, &mut hi.groups);
        self.lo.groups(start, len, &mut scr.lo.keys, &mut scr.lo.groups);
        let each = hi.ok.iter().zip(&hi.groups).zip(&scr.lo.groups).enumerate();
        if self.own.is_empty() && self.between.is_empty() {
            for (i, ((ok, a), b)) in each {
                if *ok {
                    f(start.wrapping_add(i), of(a, b));
                }
            }
            return;
        }
        scr.own.clear();
        scr.own.resize(len, 0);
        for o in &self.own {
            o.add((start, len), None, &mut scr.lo.values, &mut scr.own);
        }
        for (plan, stride) in &self.between {
            plan.groups(start, len, &mut scr.lo.keys, &mut scr.between);
            add_strides(&mut scr.own, &scr.between, *stride);
        }
        for ((i, ((ok, a), b)), own) in each.zip(&scr.own) {
            if *ok {
                f(start.wrapping_add(i), of(a, b).wrapping_add(*own));
            }
        }
    }

    /// The selected rows of `start..end`, a morsel's, by the ranges `splits` part.
    fn routed(&self, start: usize, end: usize, splits: &[u64]) -> Routed {
        let mut scr = Scratches::default();
        let mut met: Vec<(u64, u16, u16)> = Vec::with_capacity(end.saturating_sub(start));
        let mut starts = vec![0u32; splits.len().saturating_add(2)];
        for at in (start..end).step_by(BLOCK) {
            pool::read(BLOCK);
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
        let ranges = kept.div_ceil(RANGE_ROWS.get()).clamp(1, MAX_RANGES.get());
        if ranges == 1 {
            return Vec::new();
        }
        // as many rows as `ranges * SAMPLED` selected ones need
        let read = (ranges * SAMPLED.get())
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

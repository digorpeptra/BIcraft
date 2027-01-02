//! The distinct values of each group (`docs/dev/column-store.md`, "Distinct counts"), three ways:
//!
//! - [`distinct_bits`]: a bitmap of the column's values per group. A compressed column is read by
//!   its data ids, without looking up each row's code. Bitmaps too large for a worker's cache are
//!   cut in parts, whatever the groups: the workers write each row's bit number to its part, then
//!   each part, a piece of the bitmaps themselves, is marked by one task.
//! - [`distinct_lists`]: the values each group holds, for groups too many for a bitmap each. The
//!   workers write each row's group and code to the part they fall in, the parts being ranges of
//!   (group, code) that follow one another; then each part is sorted by one task: marked in a
//!   bitmap of the part when the rows are many enough for it ([`sorted_places`]), else by its bits,
//!   a few at a time, or its rows by group (a count per group), then the codes of each group.
//! - [`distinct_own`]: the groups are values of the counted column's own (the customers of each
//!   city, counted on the sales' customer key). A value is then in one group only, so the rows are
//!   scanned without the groups, and the values found are dealt out to them.
//!
//! Nothing is sorted or merged on one thread, and the parts are as many for two groups of a
//! million values as for a million groups of two.
//!
//! Role: group value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{
    BITMAP_UNION, BLOCK, Col, DataIds, Distinct, Key, KeyPart, MORSEL, NO_GROUP, Plan, RowSet, Scratch,
    Selection, SparseDistinct, Values, configured_threads, each_selected, kept_rows, morsels, pool, routes,
    scan_in, threads_for, too_small, wide,
};

/// Parts the rows are written to: enough for a part to be sorted in cache, few enough for a worker
/// to write to all of them at once.
const PARTS: Seam = Seam::new("scan::distinct::PARTS", 256);

/// A row's group and code.
type Pair = (u32, u32);

/// How (group, code) pairs are cut in ranges that follow one another: the codes of a group in
/// `ranges` ranges of `2^codes`, then `2^per` such ranges to a part.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cut {
    pub(super) ranges: usize,
    pub(super) codes: u32,
    pub(super) per: u32,
    pub(super) parts: usize,
}

/// `2^log2(n)` is the first power of two not below `n`.
fn log2(n: usize) -> u32 {
    n.max(1).next_power_of_two().trailing_zeros()
}

impl Cut {
    /// The cut of `groups` groups over `card` codes.
    pub(super) fn new(groups: usize, card: usize) -> Cut {
        let codes = log2(card.div_ceil((PARTS.get() / groups.max(1)).max(1)));
        let ranges = (card.saturating_sub(1) >> codes).saturating_add(1);
        let all = groups.saturating_mul(ranges).max(1);
        let per = log2(all.div_ceil(PARTS.get()));
        Cut {
            ranges,
            codes,
            per,
            parts: ((all - 1) >> per).saturating_add(1),
        }
    }

    #[inline]
    fn part(&self, group: usize, code: u32) -> usize {
        let range = group
            .wrapping_mul(self.ranges)
            .wrapping_add(code as usize >> self.codes);
        range >> self.per
    }

    /// The first group of part `p`, and the groups it reaches.
    fn groups(&self, p: usize, groups: usize) -> (usize, usize) {
        let first = (p << self.per) / self.ranges;
        let last = ((p.saturating_add(1) << self.per) - 1) / self.ranges;
        let last = last.min(groups.saturating_sub(1));
        (first, last.saturating_add(1).saturating_sub(first))
    }
}

/// A part's groups, from `first`: how many codes each has, and the codes, group after group.
struct Lists {
    first: usize,
    lens: Vec<u32>,
    codes: Vec<u32>,
}

impl Lists {
    /// Places not told apart by group yet.
    fn places(codes: Vec<u32>) -> Lists {
        Lists {
            first: 0,
            lens: Vec::new(),
            codes,
        }
    }

    fn into_pairs(self) -> Vec<Pair> {
        let of = (0u32..)
            .zip(&self.lens)
            .flat_map(|(g, n)| std::iter::repeat_n(g, *n as usize));
        let first = u32::try_from(self.first).unwrap_or(u32::MAX);
        of.map(|g| first.saturating_add(g)).zip(self.codes).collect()
    }
}

/// The pairs `from` of `n` groups from `first`, sorted and without repeats.
fn lists_of(from: &[Vec<Pair>], first: usize, n: usize) -> Lists {
    let mut bits = Vec::new();
    let base = u32::try_from(first).unwrap_or(u32::MAX);
    // the rows by group: how many each has, then where each group's codes start
    let mut at = vec![0usize; n.saturating_add(1)];
    for (g, _) in from.iter().flatten() {
        if let Some(k) = at.get_mut((g.wrapping_sub(base) as usize).saturating_add(1)) {
            *k = k.saturating_add(1);
        }
    }
    let mut sum = 0usize;
    for k in &mut at {
        sum = sum.saturating_add(*k);
        *k = sum;
    }
    let mut codes = vec![0u32; sum];
    let mut next = at.clone();
    for (g, v) in from.iter().flatten() {
        if let Some(i) = next.get_mut(g.wrapping_sub(base) as usize) {
            if let Some(c) = codes.get_mut(*i) {
                *c = *v;
            }
            *i = i.saturating_add(1);
        }
    }
    let mut lens = Vec::with_capacity(n);
    let mut kept = 0usize;
    for w in at.windows(2) {
        let (a, b) = (w.first().copied().unwrap_or(0), w.last().copied().unwrap_or(0));
        let list = codes.get_mut(a..b).unwrap_or(&mut []);
        let m = distinct(list, &mut bits);
        codes.copy_within(a..a.saturating_add(m), kept);
        kept = kept.saturating_add(m);
        lens.push(u32::try_from(m).unwrap_or(u32::MAX));
    }
    codes.truncate(kept);
    codes.shrink_to_fit();
    Lists { first, lens, codes }
}

/// Sorts `list`, its repeats left out, at its start: how many are left. Marked in a bitmap when
/// that costs less than a sort ([`BITMAP_UNION`]), over the range the codes are in.
fn distinct(list: &mut [u32], bits: &mut Vec<u64>) -> usize {
    let (lo, hi) = list
        .iter()
        .fold((u32::MAX, 0u32), |(lo, hi), c| (lo.min(*c), hi.max(*c)));
    let span = (hi.saturating_sub(lo) as usize).saturating_add(1);
    if list.len() < 32 || list.len().saturating_mul(BITMAP_UNION.get()) < span {
        list.sort_unstable();
        let mut n = 0usize;
        let mut last = None;
        for i in 0..list.len() {
            let c = list.get(i).copied();
            if c != last
                && let Some(o) = list.get_mut(n)
            {
                *o = c.unwrap_or(0);
                last = c;
                n = n.saturating_add(1);
            }
        }
        return n;
    }
    bits.clear();
    bits.resize(span.div_ceil(64), 0);
    for c in list.iter() {
        let x = c.wrapping_sub(lo);
        if let Some(w) = bits.get_mut((x / 64) as usize) {
            *w |= 1u64 << (x % 64);
        }
    }
    let mut out = list.iter_mut();
    let mut n = 0usize;
    for (i, w) in (0u32..).zip(bits.iter()) {
        let mut w = *w;
        while w != 0 {
            if let Some(o) = out.next() {
                *o = lo
                    .wrapping_add(i.wrapping_mul(64))
                    .wrapping_add(w.trailing_zeros());
                n = n.saturating_add(1);
            }
            w &= w - 1;
        }
    }
    n
}

/// Rows whose groups and codes [`distinct_lists`] holds at once: their lists are then made, and
/// taken up again with the rows that follow.
const LISTED_ROWS: Seam =
    Seam::new("scan::distinct::LISTED_ROWS", 1 << 25).among(&[2048, 4096, 10_240, 1 << 25]);

/// The distinct codes of `values`, of `card` codes, in each group of `key` among the rows of
/// `sel`. Holds 8 bytes per selected row (of [`LISTED_ROWS`] at most, or as many as the pairs
/// met), up to twice that while the parts grow, then 4 per value met. `None`: a worker failed.
pub fn distinct_lists(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    card: usize,
) -> Option<SparseDistinct> {
    lists(sel, key, values, card, LISTED_ROWS.get())
}

/// [`distinct_lists`], `most` rows at once.
fn lists(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    card: usize,
    most: usize,
) -> Option<SparseDistinct> {
    if let Col::Packed(p) = values
        && p.places() <= card.saturating_mul(2).saturating_add(64)
        && let Some(held) = p.value_ids()
    {
        // (one more: an id past the table, which reads as a blank)
        let card = p.places().saturating_add(1);
        let mut s = lists_in(sel, key, DataIds(p), card, most)?;
        s.blank_first(held);
        return Some(s);
    }
    lists_in(sel, key, values, card, most)
}

/// [`lists`] of what `values` reads, below `card`.
fn lists_in<W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: W,
    card: usize,
    most: usize,
) -> Option<SparseDistinct> {
    let (groups, card) = (key.groups(), card.max(1));
    let cut = Cut::new(groups, card);
    if cut.bits() <= 32 {
        return place_lists(sel, key, values, card, most);
    }
    // (the same clamp as `Distinct`)
    let last = u32::try_from(card - 1).unwrap_or(u32::MAX);
    let plan = Plan::new(sel, key);
    let mut held: Vec<Vec<Pair>> = Vec::new();
    let (mut from, mut window) = (0usize, most);
    loop {
        let to = from.saturating_add(window).min(sel.rows);
        let written = morsels(
            to.saturating_sub(from),
            configured_threads(),
            || (vec![Vec::new(); cut.parts], Scratch::default()),
            |(out, scr): &mut (Vec<Vec<Pair>>, Scratch), start, end| {
                for at in (start..end).step_by(BLOCK) {
                    pool::read(BLOCK);
                    let len = BLOCK.min(end.saturating_sub(at));
                    each_selected(
                        &plan,
                        Some(values),
                        from.saturating_add(at),
                        len,
                        scr,
                        |_, g, v| {
                            let v = v.min(last);
                            if let Some(p) = out.get_mut(cut.part(g, v)) {
                                p.push((g as u32, v));
                            }
                        },
                    );
                }
            },
        )?;
        let written = std::iter::once(held).chain(written.into_iter().map(|(w, _)| w));
        let lists = part_lists(written, &cut, groups)?;
        if to >= sel.rows {
            return Some(join(lists, groups, card));
        }
        // the rows read next are at least as many as the pairs they are sorted again with
        held = lists.into_iter().map(Lists::into_pairs).collect();
        window = held.iter().map(Vec::len).sum::<usize>().max(most);
        from = to;
    }
}

/// The lists of each part, from the pairs each worker wrote to the parts: freed as soon as they
/// are sorted.
fn part_lists(written: impl Iterator<Item = Vec<Vec<Pair>>>, cut: &Cut, groups: usize) -> Option<Vec<Lists>> {
    let mut parts: Vec<Vec<Vec<Pair>>> = Vec::new();
    parts.resize_with(cut.parts, Vec::new);
    for w in written {
        for (p, pairs) in parts.iter_mut().zip(w) {
            p.push(pairs);
        }
    }
    let parts: Vec<Mutex<Vec<Vec<Pair>>>> = parts.into_iter().map(Mutex::new).collect();
    let lists = pool::map(cut.parts, |p| {
        let pairs = std::mem::take(&mut *parts.get(p)?.lock().ok()?);
        let (first, n) = cut.groups(p, groups);
        Some(lists_of(&pairs, first, n))
    })?;
    lists.into_iter().collect()
}

/// The lists of every part, one after the other.
fn join(lists: Vec<Lists>, groups: usize, card: usize) -> SparseDistinct {
    let mut offsets = vec![0usize; groups.saturating_add(1)];
    for l in &lists {
        // (a group cut in several parts is in each)
        let ends = offsets.get_mut(l.first.saturating_add(1)..).unwrap_or(&mut []);
        for (o, n) in ends.iter_mut().zip(&l.lens) {
            *o = o.saturating_add(*n as usize);
        }
    }
    let codes: Vec<&[u32]> = lists.iter().map(|l| l.codes.as_slice()).collect();
    let codes = pool::concat(&codes);
    let mut sum = 0usize;
    for o in &mut offsets {
        sum = sum.saturating_add(*o);
        *o = sum;
    }
    SparseDistinct {
        card,
        offsets,
        codes,
        ids: false,
    }
}

/// Places of a part for each of its rows up to which they are marked in a bitmap of the part, not
/// sorted: reading 64 places back takes as long as marking a row or two.
const CLOSE: Seam = Seam::new("scan::distinct::CLOSE", 256);

/// Most bits of a place in a part whose places are marked: the bitmap stays in the second cache level.
const CLOSE_BITS: u32 = 24;

/// The place of a group's code among all of them, in the order of the groups, then of the codes: the
/// part it falls in above [`Cut::bits`] bits, its place in the part below.
#[derive(Debug, Clone, Copy)]
struct Places {
    cut: Cut,
}

impl Cut {
    /// Bits of a place in a part ([`Places`]).
    fn bits(&self) -> u32 {
        self.codes.saturating_add(self.per)
    }
}

impl Places {
    /// The bits of a place that tell the code in its range.
    #[inline]
    fn low(&self) -> u32 {
        1u32.checked_shl(self.cut.codes).unwrap_or(0).wrapping_sub(1)
    }

    #[inline]
    fn of(&self, group: usize, code: u32) -> (usize, u32) {
        let low = self.low();
        let range = group
            .wrapping_mul(self.cut.ranges)
            .wrapping_add(code as usize >> self.cut.codes);
        let in_part = (range & ((1 << self.cut.per) - 1)) as u32;
        (
            range >> self.cut.per,
            (((in_part as usize) << self.cut.codes) as u32) | (code & low),
        )
    }

    /// The groups and codes of the places `list` of part `p`, ascending.
    fn lists(&self, p: usize, mut list: Vec<u32>, groups: usize) -> Lists {
        let (first, n) = self.cut.groups(p, groups);
        let mut lens = vec![0u32; n];
        let from = p << self.cut.per;
        // (the places of a range of codes of one group follow one another)
        for same in list.chunk_by_mut(|a, b| *a as usize >> self.cut.codes == *b as usize >> self.cut.codes) {
            let range = from + same.first().map_or(0, |x| *x as usize >> self.cut.codes);
            let (group, range) = (range / self.cut.ranges, range % self.cut.ranges);
            if let Some(l) = lens.get_mut(group.wrapping_sub(first)) {
                *l = l.saturating_add(u32::try_from(same.len()).unwrap_or(u32::MAX));
            }
            let (above, low) = ((range << self.cut.codes) as u32, self.low());
            for x in same {
                *x = above | (*x & low);
            }
        }
        Lists {
            first,
            lens,
            codes: list,
        }
    }
}

/// Bits the places are sorted by at a time: a count for each of their values stays in the first cache
/// level.
const DIGIT: u32 = 11;

/// `all`, places below `2^bits`, in ascending order: written again by [`DIGIT`] bits at a time, the
/// lowest first.
fn in_order(mut all: Vec<u32>, bits: u32) -> Vec<u32> {
    if all.len() < 256 {
        all.sort_unstable();
        return all;
    }
    let mut out = vec![0u32; all.len()];
    for shift in (0..bits).step_by(DIGIT as usize) {
        let digit = |x: u32| (x >> shift) as usize % (1 << DIGIT);
        let mut at = [0usize; 1 << DIGIT];
        for x in &all {
            if let Some(n) = at.get_mut(digit(*x)) {
                *n = n.wrapping_add(1);
            }
        }
        let mut sum = 0usize;
        for n in &mut at {
            sum = sum.wrapping_add(std::mem::replace(n, sum));
        }
        for x in &all {
            if let Some(n) = at.get_mut(digit(*x)) {
                if let Some(o) = out.get_mut(*n) {
                    *o = *x;
                }
                *n = n.wrapping_add(1);
            }
        }
        std::mem::swap(&mut all, &mut out);
    }
    all
}

/// The places `from` holds, below `2^bits`, ascending and once each. `marks`: a bitmap kept from one
/// part to the next, all zero before and after.
fn sorted_places(from: &[Vec<u32>], bits: u32, marks: &mut Vec<u64>) -> Vec<u32> {
    let rows: usize = from.iter().map(Vec::len).sum();
    if bits > CLOSE_BITS || rows.saturating_mul(CLOSE.get()) < 1 << bits {
        let mut all = Vec::with_capacity(rows);
        from.iter().for_each(|f| all.extend_from_slice(f));
        let mut all = in_order(all, bits);
        all.dedup();
        return all;
    }
    marks.resize((1usize << bits).div_ceil(64), 0);
    for x in from.iter().flatten() {
        if let Some(w) = marks.get_mut((x / 64) as usize) {
            *w |= 1u64 << (x % 64);
        }
    }
    let held = marks.iter().map(|w| w.count_ones() as usize).sum();
    let mut out = Vec::with_capacity(held);
    for (first, word) in (0u32..).step_by(64).zip(marks) {
        let mut w = std::mem::take(word);
        while w != 0 {
            out.push(first | w.trailing_zeros());
            w &= w - 1;
        }
    }
    out
}

/// [`distinct_lists`] when a place in a part has 32 bits at most: a row is 4 bytes, not 8.
fn place_lists<W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: W,
    card: usize,
    most: usize,
) -> Option<SparseDistinct> {
    let groups = key.groups();
    let cut = Cut::new(groups, card);
    let (places, bits) = (Places { cut }, cut.bits());
    let last = u32::try_from(card - 1).unwrap_or(u32::MAX);
    let plan = Plan::new(sel, key);
    let threads = configured_threads();
    // the places met so far, by part
    let mut held: Vec<Vec<u32>> = vec![Vec::new(); cut.parts];
    let mut from = 0usize;
    loop {
        let to = from.saturating_add(most.max(1)).min(sel.rows);
        let rows = to.saturating_sub(from);
        // (a filter keeps fewer: pages no row is written to cost nothing)
        let each = rows / threads.max(1) / cut.parts;
        let each = each.saturating_add(each / 4);
        let written = morsels(
            rows,
            threads,
            || {
                let part = || Vec::with_capacity(each);
                let parts: Vec<Vec<u32>> = std::iter::repeat_with(part).take(cut.parts).collect();
                (parts, Scratch::default())
            },
            |(out, scr): &mut (Vec<Vec<u32>>, Scratch), start, end| {
                for at in (start..end).step_by(BLOCK) {
                    pool::read(BLOCK);
                    let len = BLOCK.min(end.saturating_sub(at));
                    let row = from.saturating_add(at);
                    each_selected(&plan, Some(values), row, len, scr, |_, g, v| {
                        let (part, place) = places.of(g, v.min(last));
                        if let Some(p) = out.get_mut(part) {
                            p.push(place);
                        }
                    });
                }
            },
        )?;
        let mut parts: Vec<Vec<Vec<u32>>> = held.into_iter().map(|h| vec![h]).collect();
        for (w, _) in written {
            for (p, rows) in parts.iter_mut().zip(w) {
                p.push(rows);
            }
        }
        let parts: Vec<Mutex<Vec<Vec<u32>>>> = parts.into_iter().map(Mutex::new).collect();
        let last_rows = to >= sel.rows;
        // each worker keeps its bitmap from one part to the next
        let next = AtomicUsize::new(0);
        let sorted = pool::map(threads.clamp(1, cut.parts), |_| {
            let mut marks = Vec::new();
            let mut out = Vec::new();
            loop {
                let p = next.fetch_add(1, Ordering::Relaxed);
                let Some(part) = parts.get(p) else {
                    return Some(out);
                };
                let rows = std::mem::take(&mut *part.lock().ok()?);
                let list = sorted_places(&rows, bits, &mut marks);
                out.push(match last_rows {
                    true => (p, places.lists(p, list, groups)),
                    false => (p, Lists::places(list)),
                });
            }
        })?;
        let sorted = sorted.into_iter().collect::<Option<Vec<_>>>()?;
        let mut sorted: Vec<(usize, Lists)> = sorted.into_iter().flatten().collect();
        sorted.sort_unstable_by_key(|(p, _)| *p);
        let sorted = sorted.into_iter().map(|(_, l)| l);
        if last_rows {
            return Some(join(sorted.collect(), groups, card));
        }
        held = sorted.map(|l| l.codes).collect();
        from = to;
    }
}

/// Bits of a part of the bitmaps: 256 KiB of them.
const PART_BITS: Seam = Seam::new("scan::distinct::PART_BITS", 21).among(&[6, 7, 9, 12, 21]);

/// Most bytes of bitmaps each worker holds of its own, whatever the rows: the marks of values in no
/// order then miss its cache.
const OWN_BYTES: Seam = Seam::new("scan::distinct::OWN_BYTES", 8 << 20);

/// Bytes of bitmaps for each row, those of all the workers together, up to which each holds its own.
const OWN_A_ROW: usize = 8;

/// Bytes of bitmaps each worker holds of its own to mark the rows of `sel`: beyond, they are cut in
/// parts. Merging the workers' takes a time for each byte of each, writing each row's bit to its part one
/// for each row: they cost the same at some 8 bytes a row, the workers' bitmaps together, which is also what the bits written to
/// parts take. The rows a filter keeps are taken to be as many as the codes it allows.
fn own_bytes(sel: &Selection<'_>) -> usize {
    let all = expected_rows(sel).saturating_mul(OWN_A_ROW);
    OWN_BYTES.get().min(all / configured_threads().max(1))
}

/// Bytes of bitmaps for each row from which rows in the order of their groups are looked for ([`marked_apart`]): under that,
/// merging the workers' costs less than looking.
const APART_ROWS: usize = 2;

/// The rows the filters of `sel` keep, were every code met as often as another.
fn expected_rows(sel: &Selection<'_>) -> usize {
    let kept = sel.preds.iter().fold(sel.rows, |rows, p| {
        let of = (kept_rows(p.allowed) as u128).saturating_mul(rows as u128);
        usize::try_from(of / p.allowed.len().max(1) as u128).unwrap_or(rows)
    });
    let kept = sel.spans.iter().fold(kept, |rows, s| {
        let ids = u128::from(s.ids.max_id()).saturating_add(1);
        let some = u128::from(s.ends.1.saturating_add(1).saturating_sub(s.ends.0)).min(ids);
        usize::try_from(some.saturating_mul(rows as u128) / ids).unwrap_or(rows)
    });
    sel.kept.map_or(kept, RowSet::len)
}

/// Shares of the rows for each worker where these follow the order of the groups ([`marked_apart`]).
const SHARES: Seam = Seam::new("scan::distinct::SHARES", 2);
/// Blocks of a share read first, to tell whether it meets few groups.
const TRIED_BLOCKS: Seam = Seam::new("scan::distinct::TRIED_BLOCKS", 8);

/// Whether `sel` keeps so many of a large table's rows that what is made once for all of them is worth it.
pub(super) fn reads_most(sel: &Selection<'_>) -> bool {
    !too_small(sel.rows) && expected_rows(sel) >= sel.rows / 4
}

/// Rows whose bits are written to the parts before those are marked: 4 bytes each.
const MARKED_ROWS: Seam =
    Seam::new("scan::distinct::MARKED_ROWS", 1 << 23).among(&[2048, 4096, 10_240, 1 << 23]);

/// The distinct values of the column `values`, of `card` codes, in each group of `key` among the
/// rows of `sel`, as a bitmap per group: of its data ids when it is compressed and each id has a
/// value of its own ([`Distinct::ids`]), of its codes otherwise. `None`: a worker failed.
pub fn distinct_bits(sel: &Selection<'_>, key: &Key<'_>, values: Col<'_>, card: usize) -> Option<Distinct> {
    if let Col::Packed(p) = values
        && p.places() <= card.saturating_mul(2).saturating_add(64)
        && let Some(held) = p.value_ids()
    {
        // (one more: an id past the table, which reads as a blank)
        let mut d = marked(sel, key, DataIds(p), p.places().saturating_add(1))?;
        d.blank_first(held);
        return Some(d);
    }
    marked(sel, key, values, card)
}

/// Most bytes [`distinct_bits`] holds at once, over the rows of `sel` in `groups` groups of a column
/// of `card` codes.
pub fn distinct_bits_bytes(sel: &Selection<'_>, groups: usize, card: usize) -> usize {
    let rows = sel.rows;
    // (as many data ids as twice the codes: [`distinct_bits`])
    let bytes = groups.saturating_mul(card.max(1).div_ceil(64).saturating_add(1).saturating_mul(16));
    if bytes <= own_bytes(sel).saturating_mul(2) || configured_threads() <= 1 || too_small(rows) {
        return bytes.saturating_mul(threads_for(rows, bytes));
    }
    // (4 bytes a row, twice that while a part grows)
    bytes.saturating_add(rows.min(MARKED_ROWS.get()).saturating_mul(8))
}

/// [`distinct_bits`] of what `values` reads, below `card`.
pub(super) fn marked<W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: W,
    card: usize,
) -> Option<Distinct> {
    marked_in(sel, key, values, card, (own_bytes(sel), MARKED_ROWS.get()))
}

/// [`marked`] with a worker's own bitmaps of at most `own` bytes, else in parts, `most` rows at once.
fn marked_in<W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: W,
    card: usize,
    (own, most): (usize, usize),
) -> Option<Distinct> {
    if reads_most(sel) {
        values.ready();
    }
    let new = || Distinct::new(key.groups(), card, usize::MAX);
    let bytes = key
        .groups()
        .checked_mul(card.max(1).div_ceil(64))?
        .checked_mul(8)?;
    let threads = configured_threads();
    let alone = threads <= 1 || too_small(sel.rows);
    // (the shares hold three times the bitmaps at most: no more than the rows' bits written to parts)
    if !alone
        && bytes > own.min(expected_rows(sel) / APART_ROWS)
        && bytes.saturating_mul(3) <= sel.rows.min(MARKED_ROWS.get()).saturating_mul(8)
        && let Some(all) = marked_apart(sel, key, values, card, threads)?
    {
        return Some(all);
    }
    if bytes <= own || alone {
        // (the pages no row marks are never written)
        let empty = || new().unwrap_or_else(|| Distinct::empty(card));
        let threads = threads_for(sel.rows, bytes);
        return scan_in::<Distinct, false, W>(sel, key, Some(values), threads, 0, usize::MAX, empty);
    }
    let mut all = new()?;
    let plan = Plan::new(sel, key);
    let group = all.words.saturating_mul(64);
    let last = all.card.saturating_sub(1);
    let parts: Vec<Mutex<&mut [u64]>> = all
        .bits
        .chunks_mut(1 << ((PART_BITS.get() as u32) - 6))
        .map(Mutex::new)
        .collect();
    let mut spare: Vec<Vec<Vec<u32>>> = Vec::new();
    for from in (0..sel.rows).step_by(most.max(1)) {
        let rows = most.min(sel.rows.saturating_sub(from));
        let buffers = Mutex::new(std::mem::take(&mut spare));
        let buffer = || {
            let held = buffers.lock().ok().and_then(|mut b| b.pop());
            held.unwrap_or_else(|| routes(parts.len(), rows.div_ceil(threads)))
        };
        let written = morsels(
            rows,
            threads,
            || (buffer(), Scratch::default()),
            |(out, scr): &mut (Vec<Vec<u32>>, Scratch), start, end| {
                for at in (start..end).step_by(BLOCK) {
                    pool::read(BLOCK);
                    let len = BLOCK.min(end.saturating_sub(at));
                    each_selected(
                        &plan,
                        Some(values),
                        from.saturating_add(at),
                        len,
                        scr,
                        |_, g, v| {
                            let bit = g.wrapping_mul(group).wrapping_add((v as usize).min(last));
                            if let Some(p) = out.get_mut(bit >> (PART_BITS.get() as u32)) {
                                p.push((bit & ((1 << (PART_BITS.get() as u32)) - 1)) as u32);
                            }
                        },
                    );
                }
            },
        )?;
        let done = pool::map(parts.len(), |p| {
            let mut bits = parts.get(p)?.lock().ok()?;
            for b in written.iter().filter_map(|(w, _)| w.get(p)).flatten() {
                if let Some(w) = bits.get_mut((b / 64) as usize) {
                    *w |= 1u64 << (b % 64);
                }
            }
            Some(())
        })?;
        done.into_iter().collect::<Option<Vec<()>>>()?;
        for (mut w, _) in written {
            w.iter_mut().for_each(Vec::clear);
            spare.push(w);
        }
    }
    drop(parts);
    Some(all)
}

/// The bitmaps of the groups that one share of the rows meets, in the order it meets them, and room for others.
struct Met {
    /// The place of each group's bitmap, `u32::MAX` for a group not met.
    place: Vec<u32>,
    bits: Vec<u64>,
    held: usize,
}

/// [`marked`] over rows in the order of their groups, or nearly (sales by month, in the order of their dates):
/// each worker takes rows that follow one another, and holds the bitmaps of the groups it meets alone, as one
/// thread holds them all. `Some(None)`: a share of the rows meets too many groups, told from blocks spread over
/// it before the others are read; `None`: a worker failed.
fn marked_apart<W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: W,
    card: usize,
    threads: usize,
) -> Option<Option<Distinct>> {
    let (groups, shares) = (key.groups(), threads.saturating_mul(SHARES.get()));
    if groups < shares.saturating_mul(2) {
        return Some(None);
    }
    let most = (groups / shares).saturating_mul(2).saturating_add(2);
    let mut all = Distinct::new(groups, card, usize::MAX)?;
    let (words, last) = (all.words, all.card.saturating_sub(1));
    let plan = Plan::new(sel, key);
    let share = sel.rows.div_ceil(shares).next_multiple_of(BLOCK).max(BLOCK);
    let spread = AtomicBool::new(false);
    let met = pool::map(sel.rows.div_ceil(share), |i| {
        let from = i.saturating_mul(share);
        let to = from.saturating_add(share).min(sel.rows);
        // (the room of them all at once: pages nobody writes cost nothing, where growing copies the bitmaps)
        let mut met = Met {
            place: vec![u32::MAX; groups],
            bits: vec![0; most.saturating_mul(words)],
            held: 0,
        };
        let mut scr = Scratch::default();
        let mut mark = |at: usize| {
            let len = BLOCK.min(to.saturating_sub(at));
            each_selected(&plan, Some(values), at, len, &mut scr, |_, g, v| {
                let Some(place) = met.place.get_mut(g) else {
                    return;
                };
                if *place == u32::MAX {
                    if met.held >= most {
                        spread.store(true, Ordering::Relaxed);
                        return;
                    }
                    *place = met.held as u32;
                    met.held = met.held.saturating_add(1);
                }
                let v = (v as usize).min(last);
                let at = (*place as usize).wrapping_mul(words).wrapping_add(v / 64);
                if let Some(w) = met.bits.get_mut(at) {
                    *w |= 1u64 << (v % 64);
                }
            });
            !spread.load(Ordering::Relaxed)
        };
        let some = share.div_ceil(TRIED_BLOCKS.get()).next_multiple_of(BLOCK);
        let done = (from..to).step_by(some).all(&mut mark) && (from..to).step_by(BLOCK).all(&mut mark);
        done.then_some(met)
    })?;
    let Some(met) = met.into_iter().collect::<Option<Vec<Met>>>() else {
        return Some(None);
    };
    let done = pool::each(
        all.bits.chunks_mut(words.max(1)).collect(),
        |g, bits: &mut [u64]| {
            for m in &met {
                let place = m.place.get(g).copied().unwrap_or(u32::MAX);
                if place != u32::MAX {
                    let at = (place as usize).saturating_mul(words);
                    add_bits(bits, m.bits.get(at..at.saturating_add(words)).unwrap_or(&[]));
                }
            }
        },
    );
    done.then_some(Some(all))
}

/// How many bits are set.
pub(super) fn ones(words: &[u64]) -> u64 {
    wide(
        #[inline(always)]
        || words.iter().map(|w| u64::from(w.count_ones())).sum(),
    )
}

/// Sets in `to` the bits of `from`.
pub(super) fn add_bits(to: &mut [u64], from: &[u64]) {
    #[inline(always)]
    fn each(to: &mut [u64], from: &[u64]) {
        for (a, b) in to.iter_mut().zip(from) {
            *a |= *b;
        }
    }
    wide(
        #[inline(always)]
        || each(to, from),
    );
}

/// Groups of a [`Distinct`] counted one by one before all of them are: a cell or a total alone does not
/// read every bitmap.
const ONE_BY_ONE: Seam = Seam::new("scan::distinct::ONE_BY_ONE", 4);

/// Words of bitmaps put together or counted from which the workers share them, some tens of microseconds of one thread: waking them
/// costs as much, and a few milliseconds where the system starts a woken worker on the caller's own processor.
const SHARED_WORDS: Seam = Seam::new("scan::distinct::SHARED_WORDS", 1 << 18);

/// Words of bitmaps one task reads at least.
const TASK_WORDS: Seam = Seam::new("scan::distinct::TASK_WORDS", 1 << 13);

/// The counts of the groups of a [`Distinct`], made by every worker once several are asked for.
#[derive(Debug, Default)]
pub(super) struct Counted {
    asked: AtomicU32,
    all: OnceLock<Vec<u32>>,
}

impl Clone for Counted {
    /// None: the copy's bits may change.
    fn clone(&self) -> Counted {
        Counted::default()
    }
}

impl Counted {
    /// The count of every group; `None`: too few were asked for, or another thread is making them. Whoever comes
    /// meanwhile counts its own group and waits for nothing: it may be a worker the loop below waits for.
    pub(super) fn all(&self, of: &Distinct) -> Option<&Vec<u32>> {
        if let Some(all) = self.all.get() {
            return Some(all);
        }
        if self.asked.fetch_add(1, Ordering::Relaxed) != (ONE_BY_ONE.get() as u32) {
            return None;
        }
        let made = || {
            let words = of.words.max(1);
            let count = |g: usize| u32::try_from(ones(of.group(g))).unwrap_or(u32::MAX);
            let groups = of.bits.len() / words;
            // (a task of enough words, whatever a group has)
            let per = TASK_WORDS.get().div_ceil(words);
            let tasks = groups.div_ceil(per);
            let part = |t: usize| {
                let from = t.saturating_mul(per);
                let to = from.saturating_add(per).min(groups);
                (from..to).map(count).collect::<Vec<u32>>()
            };
            if tasks > 1 && of.bits.len() >= SHARED_WORDS.get() && configured_threads() > 1 {
                let share = tasks.div_ceil(configured_threads().saturating_mul(4)).max(1);
                let made = pool::map(tasks.div_ceil(share), |s| {
                    let from = s.saturating_mul(share);
                    (from..from.saturating_add(share).min(tasks))
                        .flat_map(part)
                        .collect::<Vec<u32>>()
                });
                if let Some(made) = made {
                    return made.concat();
                }
            }
            (0..groups).map(count).collect()
        };
        let _ = self.all.set(made());
        self.all.get()
    }
}

impl Distinct {
    /// The groups merged by `map` (each group → one of `coarse`, or [`NO_GROUP`]: left out), within `max_bytes`; `None`: more
    /// bytes, a group past them, or a worker failed.
    pub fn coarsen(&self, map: &[usize], coarse: usize, max_bytes: usize) -> Option<Distinct> {
        let mut out = Distinct::new(coarse, self.card, max_bytes)?;
        out.ids = self.ids;
        let words = self.words.max(1);
        if self.bits.len() < map.len().checked_mul(words)? {
            return None;
        }
        // the groups of each coarse one: `fine[at[c]..at[c + 1]]`
        let mut at = vec![0usize; coarse.saturating_add(1)];
        for c in map.iter().filter(|c| **c != NO_GROUP) {
            let n = at.get_mut(c.saturating_add(1))?;
            *n = n.saturating_add(1);
        }
        let mut sum = 0usize;
        for n in &mut at {
            sum = sum.saturating_add(*n);
            *n = sum;
        }
        let mut next = at.clone();
        let mut fine = vec![0usize; map.len()];
        for (f, c) in map.iter().enumerate().filter(|(_, c)| **c != NO_GROUP) {
            let i = next.get_mut(*c)?;
            *fine.get_mut(*i)? = f;
            *i = i.saturating_add(1);
        }
        // the words `from..` of the bitmaps of consecutive coarse groups, `first` the first of them
        let merge = |first: usize, from: usize, part: &mut [u64]| {
            for (c, to) in (first..).zip(part.chunks_mut(words)) {
                let of = at.get(c).zip(at.get(c.saturating_add(1)));
                let of = of.and_then(|(a, b)| fine.get(*a..*b)).unwrap_or(&[]);
                for f in of {
                    let bits = self.group(*f);
                    add_bits(to, bits.get(from..).unwrap_or(&[]));
                }
            }
        };
        if sum.saturating_mul(words) < SHARED_WORDS.get() || configured_threads() <= 1 {
            merge(0, 0, &mut out.bits);
            return Some(out);
        }
        // tasks of about as many words, of several groups or of a part of one's
        let share = (out.bits.len() / configured_threads().saturating_mul(16)).max(64);
        let mut tasks: Vec<(usize, usize, &mut [u64])> = Vec::new();
        if share >= words {
            let groups = share / words;
            for (t, part) in out.bits.chunks_mut(groups.saturating_mul(words)).enumerate() {
                tasks.push((t.saturating_mul(groups), 0, part));
            }
        } else {
            for (c, group) in out.bits.chunks_mut(words).enumerate() {
                for (t, part) in group.chunks_mut(share).enumerate() {
                    tasks.push((c, t.saturating_mul(share), part));
                }
            }
        }
        let done = pool::each(tasks, |_, (first, from, part)| merge(first, from, part));
        done.then_some(out)
    }
}

/// Whether two columns are one, read from the same place.
fn same(a: &Col<'_>, b: &Col<'_>) -> bool {
    match (a, b) {
        (Col::Packed(a), Col::Packed(b)) => std::ptr::eq(*a, *b),
        (Col::Plain(a), Col::Plain(b)) => std::ptr::eq(*a, *b),
        _ => false,
    }
}

/// Most bytes [`distinct_own`] holds at once over the rows of `sel`; `None`: it does not apply.
pub fn distinct_own_bytes(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    card: usize,
    max_bytes: usize,
) -> Option<usize> {
    let rest = others(key, &values)?;
    let groups = rest
        .iter()
        .fold(1usize, |g, (p, _)| g.saturating_mul(p.card.max(1)));
    let bits = groups.checked_mul(card.max(1).div_ceil(64))?.checked_mul(8)?;
    // (a value of a group once, 8 bytes, twice that while the parts grow)
    let found = sel.rows.min(groups.saturating_mul(card));
    let bytes = distinct_bits_bytes(sel, groups, card).saturating_add(found.saturating_mul(16));
    (bits <= max_bytes).then_some(bytes)
}

/// The grouping columns not read through `values`; `None`: every one of them.
fn others<'k, 'a>(key: &'k Key<'a>, values: &Col<'_>) -> Option<Vec<&'k (KeyPart<'a>, usize)>> {
    let rest: Vec<_> = key
        .parts
        .iter()
        .filter(|(p, _)| !same(&p.codes, values))
        .collect();
    (rest.len() < key.parts.len()).then_some(rest)
}

/// The distinct codes of `values`, of `card` codes, in each group of `key` among the rows of
/// `sel`, when a grouping column is read through `values` itself: the rows are scanned by the
/// other grouping columns, then the codes found are dealt out to their groups. `None`: no such
/// column, bitmaps by the others of more than `max_bytes`, or a worker failed.
pub fn distinct_own(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    card: usize,
    max_bytes: usize,
) -> Option<SparseDistinct> {
    let other = others(key, &values)?;
    let own = key.parts.iter().filter(|(p, _)| same(&p.codes, &values));
    let (groups, card) = (key.groups(), card.max(1));
    let rest = Key::new(other.iter().map(|(p, _)| *p).collect())?;
    let words = card.div_ceil(64);
    if rest.groups().checked_mul(words)?.checked_mul(8)? > max_bytes {
        return None;
    }
    let found = marked(sel, &rest, values, card)?;
    let cut = Cut::new(groups, card);
    // a task per morsel of codes of a group of the others
    let per = MORSEL.get() / 64;
    let tasks = found.bits.len().div_ceil(per);
    let dealt = pool::map(tasks, |i| {
        let mut out: Vec<Vec<Pair>> = vec![Vec::new(); cut.parts];
        let first = i.saturating_mul(per);
        let bits = found.bits.get(first..).unwrap_or(&[]);
        let mut of = (usize::MAX, 0usize);
        for (at, w) in (first..).zip(bits.iter().take(per)) {
            let mut w = *w;
            let r = at / words;
            if w != 0 && of.0 != r {
                let codes = rest.codes(r);
                let g = codes
                    .iter()
                    .zip(&other)
                    .map(|(c, (_, stride))| *c as usize * stride);
                of = (r, g.sum());
            }
            while w != 0 {
                let code = ((at % words) * 64) as u32 + w.trailing_zeros();
                let g = own.clone().fold(of.1, |g, (p, stride)| {
                    g.wrapping_add(Key::part_code(p, code).wrapping_mul(*stride))
                });
                if let Some(p) = out.get_mut(cut.part(g, code)) {
                    p.push((g as u32, code));
                }
                w &= w - 1;
            }
        }
        out
    })?;
    Some(join(part_lists(dealt.into_iter(), &cut, groups)?, groups, card))
}

#[cfg(test)]
#[path = "distinct_tests.rs"]
mod tests;

//! Columns kept compressed: the VertiPaq segments of a column (bit-packed data ids, hybrid RLE
//! runs over a bit-packed sub-segment, or consecutive ids) and the table mapping each data id to
//! the column's code. Scans unpack a block of rows at a time ([`Col::block`]); nothing holds one
//! code per row.

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use crate::firstmet::Numbering;
use crate::idtable::IdTable;
use crate::lazy::Lazy;
use crate::pool::Once as _;
use crate::wide::{wide, wide_or, wide_within};

/// Rows of a block are read alone, each out of its word, where they are at most one in this many;
/// where they are more, unpacking them all costs less.
pub(crate) const ALONE: Seam = Seam::new("scan::packed::ALONE", 12);

/// Rows of one zone of a segment's zone map ([`Packed::zones`]): one morsel.
pub const ZONE_ROWS: usize = super::MORSEL_ROWS;

/// Data ids of a run of values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ids {
    /// `id = base + field`: `width`-bit fields, `64 / width` per word, low bits first, never
    /// straddling two words.
    Bits { width: u8, base: u32, words: Vec<u64> },
    /// `id = first + i`.
    Seq { first: u32 },
}

impl Ids {
    fn per(width: u8) -> usize {
        if width == 0 || width > 32 {
            0
        } else {
            64 / usize::from(width)
        }
    }

    /// The `i`-th id.
    pub fn get(&self, i: usize) -> u32 {
        match self {
            Ids::Seq { first } => first.wrapping_add(u32::try_from(i).unwrap_or(u32::MAX)),
            Ids::Bits { width, base, words } => {
                let per = Self::per(*width);
                if per == 0 {
                    return 0;
                }
                let word = words.get(i / per).copied().unwrap_or(0);
                let shift = (i % per) * usize::from(*width);
                let mask = if *width >= 32 {
                    u64::from(u32::MAX)
                } else {
                    (1u64 << width) - 1
                };
                base.wrapping_add(((word >> shift) & mask) as u32)
            }
        }
    }

    /// Ids `from..from + out.len()` into `out`.
    pub fn fill(&self, from: usize, out: &mut [u32]) {
        match self {
            Ids::Seq { first } => {
                let mut id = first.wrapping_add(u32::try_from(from).unwrap_or(u32::MAX));
                for o in out.iter_mut() {
                    *o = id;
                    id = id.wrapping_add(1);
                }
            }
            Ids::Bits { width, base, words } => {
                let (base, words) = (*base, words.as_slice());
                match width {
                    1 => unpack::<1, 64>(words, base, from, out),
                    2 => unpack::<2, 32>(words, base, from, out),
                    3 => unpack::<3, 21>(words, base, from, out),
                    4 => unpack::<4, 16>(words, base, from, out),
                    5 => unpack::<5, 12>(words, base, from, out),
                    6 => unpack::<6, 10>(words, base, from, out),
                    7 => unpack::<7, 9>(words, base, from, out),
                    8 => unpack::<8, 8>(words, base, from, out),
                    9 => unpack::<9, 7>(words, base, from, out),
                    10 => unpack::<10, 6>(words, base, from, out),
                    12 => unpack::<12, 5>(words, base, from, out),
                    16 => unpack::<16, 4>(words, base, from, out),
                    21 => unpack::<21, 3>(words, base, from, out),
                    32 => unpack::<32, 2>(words, base, from, out),
                    _ => Self::fill_any(*width, base, words, from, out),
                }
            }
        }
    }

    /// Ids `from + r` for each `r` of `rows` into `out`: only the words those rows are in are
    /// read.
    pub fn gather(&self, from: usize, rows: &[u32], out: &mut Vec<u32>) {
        out.clear();
        match self {
            Ids::Seq { first } => {
                let first = first.wrapping_add(u32::try_from(from).unwrap_or(u32::MAX));
                out.extend(rows.iter().map(|r| first.wrapping_add(*r)));
            }
            Ids::Bits { width, base, words } => {
                let (base, words) = (*base, words.as_slice());
                match width {
                    1 => pick::<1>(words, base, from, rows, out),
                    2 => pick::<2>(words, base, from, rows, out),
                    3 => pick::<3>(words, base, from, rows, out),
                    4 => pick::<4>(words, base, from, rows, out),
                    5 => pick::<5>(words, base, from, rows, out),
                    6 => pick::<6>(words, base, from, rows, out),
                    7 => pick::<7>(words, base, from, rows, out),
                    8 => pick::<8>(words, base, from, rows, out),
                    9 => pick::<9>(words, base, from, rows, out),
                    10 => pick::<10>(words, base, from, rows, out),
                    12 => pick::<12>(words, base, from, rows, out),
                    16 => pick::<16>(words, base, from, rows, out),
                    21 => pick::<21>(words, base, from, rows, out),
                    32 => pick::<32>(words, base, from, rows, out),
                    _ => out.extend(rows.iter().map(|r| self.get(from.saturating_add(*r as usize)))),
                }
            }
        }
    }

    /// [`Ids::fill`] of bit-packed ids at any width.
    fn fill_any(width: u8, base: u32, words: &[u64], from: usize, out: &mut [u32]) {
        {
            {
                let per = Self::per(width);
                if per == 0 {
                    out.fill(0);
                    return;
                }
                let w = usize::from(width);
                let mask = if width >= 32 {
                    u64::from(u32::MAX)
                } else {
                    (1u64 << width) - 1
                };
                let mut wi = from / per;
                let mut k = from % per;
                let mut word = words.get(wi).copied().unwrap_or(0) >> (k * w);
                for o in out.iter_mut() {
                    if k == per {
                        wi += 1;
                        k = 0;
                        word = words.get(wi).copied().unwrap_or(0);
                    }
                    *o = base.wrapping_add((word & mask) as u32);
                    word >>= w;
                    k += 1;
                }
            }
        }
    }
}

/// The `PER` ids of `W` bits a word holds (low bits first), each `base` more than its field.
#[inline(always)]
fn fields<const W: usize, const PER: usize>(word: u64, base: u32, out: &mut [u32; PER]) {
    let mask = u64::MAX >> (64 - W);
    if W == 21 {
        return each_field::<W, PER>(word, base, out);
    }
    // two at a time: a field in each half of a number, whose halves `base` is added to at once (the
    // sums stay under 2^32: `unpack`)
    let bases = u64::from(base) << 32 | u64::from(base);
    let mut word = word;
    let (pairs, last) = out.as_chunks_mut::<2>();
    for pair in pairs {
        let two = (word & mask) | ((word << (32 - W)) & (mask << 32));
        let two = two.wrapping_add(bases);
        *pair = [two as u32, (two >> 32) as u32];
        word = word.checked_shr(2 * W as u32).unwrap_or(0);
    }
    for o in last {
        *o = base.wrapping_add((word & mask) as u32);
    }
}

/// [`fields`], one by one.
#[inline(always)]
fn each_field<const W: usize, const PER: usize>(word: u64, base: u32, out: &mut [u32; PER]) {
    let mask = u64::MAX >> (64 - W);
    for (i, o) in out.iter_mut().enumerate() {
        *o = base.wrapping_add(((word >> (i * W)) & mask) as u32);
    }
}

/// [`fields`] written for vectors of 256 bits and more, whose lanes are shifted each by its own number of
/// bits: the form the compiler makes the fewest instructions of, for each width (measured).
#[inline(always)]
fn fields_wide<const W: usize, const PER: usize>(word: u64, base: u32, out: &mut [u32; PER]) {
    match W {
        1 | 2 => {
            // no field lies in both halves of the word
            let halves = [word as u32, (word >> 32) as u32];
            let mask = u32::MAX >> (32 - W);
            for (i, o) in out.iter_mut().enumerate() {
                let half = halves.get(i * W / 32).copied().unwrap_or(0);
                *o = base.wrapping_add((half >> (i * W % 32)) & mask);
            }
        }
        4 => {
            // the low field of each byte and the high one, side by side as bytes, then widened
            let low = (word & 0x0f0f_0f0f_0f0f_0f0f).to_le_bytes();
            let high = ((word >> 4) & 0x0f0f_0f0f_0f0f_0f0f).to_le_bytes();
            let mut both = [0u8; PER];
            for (o, (l, h)) in both
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(low.into_iter().zip(high))
            {
                *o = [l, h];
            }
            for (o, b) in out.iter_mut().zip(both) {
                *o = base.wrapping_add(u32::from(b));
            }
        }
        9 | 12 => each_field::<W, PER>(word, base, out),
        _ => fields::<W, PER>(word, base, out),
    }
}

/// Whether an id of `W` bits past `base` may pass 32 bits, and wrap as [`Ids::get`]'s: the ids of 32 bits do
/// where the segment's smallest is not 0. They are then read one field at a time ([`each_field`]).
fn wraps<const W: usize>(base: u32) -> bool {
    base > u32::MAX - (u64::MAX >> (64 - W)) as u32
}

/// The ids of whole words, on vectors of `bits` bits.
#[inline(always)]
fn unpack_words<const W: usize, const PER: usize>(
    words: &[u64],
    base: u32,
    bits: usize,
    out: &mut [[u32; PER]],
) {
    if wraps::<W>(base) {
        for (chunk, word) in out.iter_mut().zip(words) {
            each_field::<W, PER>(*word, base, chunk);
        }
        return;
    }
    for (chunk, word) in out.iter_mut().zip(words) {
        match bits {
            256.. => fields_wide::<W, PER>(*word, base, chunk),
            _ => fields::<W, PER>(*word, base, chunk),
        }
    }
}

/// `W`-bit ids `from..from + out.len()` (`PER` = `64 / W` per word, low bits first): whole words at
/// a time, the field loop unrolled for the width.
fn unpack<const W: usize, const PER: usize>(words: &[u64], base: u32, from: usize, out: &mut [u32]) {
    // up to the next word boundary
    let head = (from.next_multiple_of(PER) - from).min(out.len());
    let (first, rest) = out.split_at_mut_checked(head).unwrap_or_default();
    Ids::fill_any(W as u8, base, words, from, first);
    let words = words.get(from.div_ceil(PER)..).unwrap_or(&[]);
    let (whole, last) = rest.as_chunks_mut::<PER>();
    // (words missing in a malformed segment read as 0)
    let missing = whole.len().saturating_sub(words.len());
    let (held, past) = whole.split_at_mut(whole.len() - missing);
    match W {
        // (three times as fast as on vectors of 512 bits)
        4 => wide_within::<256, ()>(
            #[inline(always)]
            |bits| unpack_words::<W, PER>(words, base, bits, held),
        ),
        _ => wide_or(
            #[inline(always)]
            |bits| unpack_words::<W, PER>(words, base, bits, held),
        ),
    }
    for chunk in past {
        chunk.fill(base);
    }
    let mut chunk = [0u32; PER];
    each_field::<W, PER>(words.get(held.len()).copied().unwrap_or(0), base, &mut chunk);
    for (o, id) in last.iter_mut().zip(chunk) {
        *o = id;
    }
}

/// The entries `rows` of `all` into `out`.
#[inline(always)]
fn pick_rows(all: &[u32], rows: &[u32], out: &mut [u32]) {
    for (o, r) in out.iter_mut().zip(rows) {
        *o = all.get(*r as usize).copied().unwrap_or(0);
    }
}

/// The `W`-bit ids `from + r` for each `r` of `rows` ([`Ids::gather`]), its divisions by the
/// constant ids per word.
#[inline]
fn pick<const W: usize>(words: &[u64], base: u32, from: usize, rows: &[u32], out: &mut Vec<u32>) {
    let per = 64 / W;
    // (from the first row's word on, the places are below 2^32 and their divisions in 32 bits)
    let words = words.get(from / per..).unwrap_or(&[]);
    let first = (from % per) as u32;
    out.clear();
    out.resize(rows.len(), 0);
    wide(
        #[inline(always)]
        || pick_fields::<W>(words, base, first, rows, out),
    );
}

/// [`pick`] of rows counted from field `first` of `words`.
#[inline(always)]
fn pick_fields<const W: usize>(words: &[u64], base: u32, first: u32, rows: &[u32], out: &mut [u32]) {
    let (per, mask) = (64 / W as u32, u64::MAX >> (64 - W));
    for (o, r) in out.iter_mut().zip(rows) {
        let at = r.wrapping_add(first);
        let word = words.get((at / per) as usize).copied().unwrap_or(0);
        *o = base.wrapping_add(((word >> (at % per * W as u32)) & mask) as u32);
    }
}

/// Marks in each word, by the highest bit of each field of `W` bits, those between `lo` and `lo + span`,
/// without taking them apart: a subtraction and a comparison of every field of a word at once (Lamport,
/// CACM 1975; over bit-packed columns, Li and Patel, SIGMOD 2013).
#[inline(always)]
fn mark_fields<const W: usize>(words: &[u64], lo: u32, span: u32, marks: &mut [u64]) {
    // a one in each field
    let ones = (0..64 / W).fold(0u64, |all, i| all | 1 << (i * W));
    let high = ones << (W - 1);
    // (the other bits of the fields: what a malformed word holds above them is left out)
    let low = high - ones;
    let (lo, span) = (ones * u64::from(lo), ones * u64::from(span));
    for (m, word) in marks.iter_mut().zip(words) {
        // (the high bit of each field is set before it is taken from: none borrows from the next)
        let less = ((word | high) - (lo & low)) ^ ((word ^ !lo) & high);
        let within = (span | high) - (less & low);
        *m = ((span & !less) | (!(span ^ less) & within)) & high;
    }
}

/// [`mark_fields`] on the processor's vectors.
fn marked<const W: usize>(words: &[u64], lo: u32, span: u32, marks: &mut [u64]) {
    wide(
        #[inline(always)]
        || mark_fields::<W>(words, lo, span, marks),
    );
}

/// One run of a hybrid RLE segment: `len` rows from `start`, all with data id `id`, or (when
/// `packed`) the sub-segment's ids from position `id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub start: u32,
    pub len: u32,
    pub id: u32,
    pub packed: bool,
}

/// How a segment stores its data ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SegData {
    Plain(Ids),
    /// Runs covering the segment's rows in order, over a bit-packed sub-segment.
    Rle {
        runs: Vec<Run>,
        sub: Ids,
    },
}

/// One segment: `rows` rows, its data ids between `min_id` and `max_id` (statistics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub rows: usize,
    pub data: SegData,
    pub min_id: u32,
    pub max_id: u32,
}

/// The bytes a run takes.
const RUN: usize = size_of::<Run>();
/// The rows a run has at least, on average, where runs are kept: a scan goes from run to run, and through short ones
/// more slowly than through fields.
const LONG: usize = 64;

impl Segment {
    /// The segment of the rows that have `ids`, in the smallest of three forms: ids that follow one another, long runs,
    /// or fields of as many bits as they need.
    pub fn of_ids(ids: &[u32]) -> Segment {
        let (mut lo, mut hi) = (u32::MAX, 0u32);
        for id in ids {
            (lo, hi) = (lo.min(*id), hi.max(*id));
        }
        lo = lo.min(hi);
        let pairs = || ids.iter().zip(ids.get(1..).unwrap_or_default());
        let whole = |data: SegData| Segment {
            rows: ids.len(),
            data,
            min_id: lo,
            max_id: hi,
        };
        let first = ids.first().copied().unwrap_or(0);
        if ids.len() > 1 && pairs().all(|(a, b)| a.checked_add(1) == Some(*b)) {
            return whole(SegData::Plain(Ids::Seq { first }));
        }
        let width = width_of(hi - lo);
        let per = Ids::per(width).max(1);
        let words = ids.len().div_ceil(per);
        // (a segment has far fewer rows than 32 bits count)
        let changes: u32 = pairs().map(|(a, b)| u32::from(a != b)).sum();
        let runs = changes as usize + 1;
        if runs.saturating_mul(LONG) <= ids.len() && runs.saturating_mul(RUN) < words.saturating_mul(8) {
            let mut start = 0u32;
            let of_run = |run: &[u32]| {
                // (a segment has far fewer rows than 32 bits count)
                let len = run.len() as u32;
                let from = start;
                start = start.saturating_add(len);
                Run {
                    start: from,
                    len,
                    id: run.first().copied().unwrap_or(0),
                    packed: false,
                }
            };
            return whole(SegData::Rle {
                runs: ids.chunk_by(|a, b| a == b).map(of_run).collect(),
                sub: Ids::Seq { first: 0 },
            });
        }
        whole(SegData::Plain(Ids::Bits {
            width,
            base: lo,
            words: fields_of(ids, lo, width),
        }))
    }
}

/// The words of `ids`, each what it is above `lo` in `width` bits, as [`Ids::Bits`] has them.
fn fields_of(ids: &[u32], lo: u32, width: u8) -> Vec<u64> {
    fn pack<const W: usize, const PER: usize>(ids: &[u32], lo: u32) -> Vec<u64> {
        let word = |fields: &[u32]| {
            let fields = (0u32..).step_by(W).zip(fields);
            fields.fold(0u64, |word, (bit, id)| {
                word | u64::from(id.wrapping_sub(lo)).wrapping_shl(bit)
            })
        };
        let (whole, rest) = ids.as_chunks::<PER>();
        let mut words = Vec::with_capacity(whole.len().saturating_add(1));
        // (a loop of a length known beforehand: the shifts of a word are made at once)
        words.extend(whole.iter().map(|fields| word(fields)));
        if !rest.is_empty() {
            words.push(word(rest));
        }
        words
    }
    match width {
        1 => pack::<1, 64>(ids, lo),
        2 => pack::<2, 32>(ids, lo),
        3 => pack::<3, 21>(ids, lo),
        4 => pack::<4, 16>(ids, lo),
        5 => pack::<5, 12>(ids, lo),
        6 => pack::<6, 10>(ids, lo),
        7 => pack::<7, 9>(ids, lo),
        8 => pack::<8, 8>(ids, lo),
        9 => pack::<9, 7>(ids, lo),
        10 => pack::<10, 6>(ids, lo),
        12 => pack::<12, 5>(ids, lo),
        16 => pack::<16, 4>(ids, lo),
        21 => pack::<21, 3>(ids, lo),
        // (`width_of` gives no other)
        _ => pack::<32, 2>(ids, lo),
    }
}

/// The widths [`Ids::fill`] has a loop for.
const WIDTHS: [u8; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32];

/// The fewest bits of a field that holds up to `most`.
fn width_of(most: u32) -> u8 {
    let held = |w: &u8| most.checked_shr(u32::from(*w)).unwrap_or(0) == 0;
    WIDTHS.into_iter().find(held).unwrap_or(32)
}

impl Ids {
    /// The places `lut` gives the first `n` ids, all within `lo..=hi` (`None`: one is not).
    fn placed(&self, n: usize, lut: &IdTable, (lo, hi): (u32, u32)) -> Option<Ids> {
        let most = hi.checked_sub(lo)?;
        let width = width_of(most);
        let per = Self::per(width).max(1);
        let outside = AtomicBool::new(false);
        let words = super::pool::filled(n.div_ceil(per), |from, out: &mut [u64]| {
            let mut buf = [0u32; super::BLOCK];
            let mut at = from.saturating_mul(per);
            let mut other = false;
            for words in out.chunks_mut((super::BLOCK / per).max(1)) {
                let rows = words.len().saturating_mul(per).min(n.saturating_sub(at));
                let Some(places) = buf.get_mut(..rows) else {
                    return outside.store(true, Ordering::Relaxed);
                };
                self.fill(at, places);
                lut.places(places);
                for (word, fields) in words.iter_mut().zip(places.chunks(per)) {
                    *word = (0u32..)
                        .step_by(usize::from(width))
                        .zip(fields)
                        .fold(0, |all, (bit, p)| {
                            let field = p.wrapping_sub(lo);
                            other |= field > most;
                            all | u64::from(field).wrapping_shl(bit)
                        });
                }
                at = at.saturating_add(rows);
            }
            if other {
                outside.store(true, Ordering::Relaxed);
            }
        });
        (!outside.into_inner()).then_some(Ids::Bits {
            width,
            base: lo,
            words,
        })
    }
}

impl SegData {
    /// The data with the place `lut` gives each id in place of it, all within `within` (`None`: one is not).
    fn placed(&self, rows: usize, lut: &IdTable, within: (u32, u32)) -> Option<SegData> {
        match self {
            SegData::Plain(ids) => Some(SegData::Plain(ids.placed(rows, lut, within)?)),
            SegData::Rle { runs, sub } => {
                let ends = runs.iter().filter(|r| r.packed);
                let held = ends.map(|r| (r.id as usize).saturating_add(r.len as usize)).max();
                let place = |r: &Run| match r.packed {
                    true => *r,
                    false => Run {
                        id: lut.place(r.id),
                        ..*r
                    },
                };
                Some(SegData::Rle {
                    runs: runs.iter().map(place).collect(),
                    sub: sub.placed(held.unwrap_or(0), lut, within)?,
                })
            }
        }
    }

    fn run_at(runs: &[Run], at: usize) -> usize {
        let at = u32::try_from(at).unwrap_or(u32::MAX);
        runs.partition_point(|r| r.start.saturating_add(r.len) <= at)
    }

    fn get(&self, at: usize) -> u32 {
        match self {
            SegData::Plain(ids) => ids.get(at),
            SegData::Rle { runs, sub } => {
                let Some(r) = runs.get(Self::run_at(runs, at)) else {
                    return 0;
                };
                if r.packed {
                    sub.get((r.id as usize).saturating_add(at.saturating_sub(r.start as usize)))
                } else {
                    r.id
                }
            }
        }
    }

    /// The bit-packed ids rows `from..from + len` lie in, all of them, and the place of the first there.
    fn fields(&self, from: usize, len: usize) -> Option<(&Ids, usize)> {
        match self {
            SegData::Plain(ids) => Some((ids, from)),
            SegData::Rle { runs, sub } => {
                let r = runs.get(Self::run_at(runs, from)).filter(|r| r.packed)?;
                let before = from.checked_sub(r.start as usize)?;
                (before.saturating_add(len) <= r.len as usize)
                    .then(|| (sub, (r.id as usize).saturating_add(before)))
            }
        }
    }

    pub(crate) fn fill(&self, from: usize, out: &mut [u32]) {
        match self {
            SegData::Plain(ids) => ids.fill(from, out),
            SegData::Rle { runs, sub } => {
                let mut ri = Self::run_at(runs, from);
                let mut at = from;
                let mut done = 0usize;
                while done < out.len() {
                    let Some(r) = runs.get(ri) else {
                        if let Some(rest) = out.get_mut(done..) {
                            rest.fill(0);
                        }
                        return;
                    };
                    let end = (r.start as usize).saturating_add(r.len as usize);
                    let n = end.saturating_sub(at).min(out.len() - done);
                    // (a run of no row: a file may have some)
                    if n == 0 {
                        ri += 1;
                        continue;
                    }
                    let Some(slot) = out.get_mut(done..done.saturating_add(n).min(out.len())) else {
                        return;
                    };
                    if r.packed {
                        sub.fill(
                            (r.id as usize).saturating_add(at.saturating_sub(r.start as usize)),
                            slot,
                        );
                    } else {
                        slot.fill(r.id);
                    }
                    done = done.saturating_add(slot.len());
                    at = at.saturating_add(slot.len());
                    ri += 1;
                }
            }
        }
    }
}

/// A segment's statistics: the sum of its data ids, its rows of ids 0, 1 and 2, its largest id
/// ([`Packed::segment_stats`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegStats {
    pub(crate) sum: u64,
    pub(crate) low: [u64; 3],
    pub(crate) max: u32,
}

/// A column kept as its compressed segments, with the code of each data id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    rows: usize,
    segs: Arc<Vec<Segment>>,
    /// First row of each segment.
    starts: Vec<usize>,
    /// Data id → code (0: blank, or an id the column does not use).
    pub(crate) lut: Lut,
    /// Per segment, statistics read with the column (small materialized aggregates, Moerkotte,
    /// VLDB 1998), exact since computed from the data: the sum of its data ids, its rows of ids
    /// 0, 1 and 2 (the blank ids), and its largest id.
    id_sums: Vec<SegStats>,
    /// Per segment, the lowest and highest data id of each zone of [`ZONE_ROWS`] rows from the
    /// segment's start (a zone map, computed in the same pass as the statistics; empty for
    /// segments read on demand).
    zones: Vec<Vec<(u32, u32)>>,
    /// Segments read on demand (`docs/dev/memory-and-files.md`, "Segments on demand"): `segs` then hold only
    /// each
    /// segment's rows and id range, the data comes from here.
    lazy: Option<Arc<Lazy>>,
    value_ids: ValueIds,
    placed: Placed,
    in_order: InOrder,
}

/// The id table of a column: made with it, or when a code is first asked for.
#[derive(Debug, Clone)]
pub(crate) enum Lut {
    Made(Box<IdTable>),
    Later(Arc<Numbering>),
}

impl std::ops::Deref for Lut {
    type Target = IdTable;
    fn deref(&self) -> &IdTable {
        match self {
            Lut::Made(table) => table,
            Lut::Later(numbering) => numbering.table(),
        }
    }
}

impl PartialEq for Lut {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Lut {}

/// [`Packed::in_order`], told on first use from the id table: no part of what tells two columns apart.
#[derive(Debug, Clone, Default)]
struct InOrder(OnceLock<Option<usize>>, OnceLock<bool>);

impl PartialEq for InOrder {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for InOrder {}

/// [`Packed::value_ids`], made on first use from the id table: two equal columns are equal whether
/// it is made or not.
#[derive(Debug, Clone, Default)]
struct ValueIds(Box<OnceLock<Option<Vec<u64>>>>);

/// Per segment, its rows' places in place of their data ids ([`Packed::number`]), made on first use from
/// the data and the id table: no part of what tells two columns apart either.
#[derive(Debug, Default)]
struct Placed(Box<OnceLock<Option<Vec<SegData>>>>, Looked);

/// How many rows' ids were looked for among those held, by scans that found no places kept.
#[derive(Debug, Default)]
struct Looked(AtomicUsize);

impl Clone for Placed {
    fn clone(&self) -> Self {
        let looked = Looked(AtomicUsize::new(self.1.0.load(Ordering::Relaxed)));
        Placed(self.0.clone(), looked)
    }
}

impl PartialEq for Placed {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Placed {}

impl PartialEq for ValueIds {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for ValueIds {}

impl PartialEq for Lazy {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Lazy {}

/// A segment's data: in the column, or read on demand.
pub(crate) enum SegRef<'a> {
    Here(&'a SegData),
    Read(Arc<SegData>),
}

impl std::ops::Deref for SegRef<'_> {
    type Target = SegData;
    fn deref(&self) -> &SegData {
        match self {
            SegRef::Here(d) => d,
            SegRef::Read(d) => d,
        }
    }
}

impl Packed {
    /// A column of `segs` in order; `lut` maps data ids to codes. Reads each segment once for
    /// its statistics (several segments at a time).
    pub fn new(segs: Vec<Segment>, lut: Vec<u32>) -> Packed {
        Packed::with_ids(segs, lut.into())
    }

    /// [`Packed::new`] with the codes of data ids that may lie far apart.
    pub fn with_ids(segs: Vec<Segment>, lut: IdTable) -> Packed {
        Self::of(Arc::new(segs), Lut::Made(Box::new(lut)))
    }

    /// The column of the segments of `numbering`, whose codes are found when one is first asked for.
    pub fn numbered_later(numbering: Arc<Numbering>) -> Packed {
        Self::of(numbering.segs(), Lut::Later(numbering))
    }

    /// The codes found later, or since ([`Packed::numbered_later`]).
    pub fn numbering(&self) -> Option<&Arc<Numbering>> {
        match &self.lut {
            Lut::Made(_) => None,
            Lut::Later(numbering) => Some(numbering),
        }
    }

    fn of(segs: Arc<Vec<Segment>>, lut: Lut) -> Packed {
        let mut starts = Vec::with_capacity(segs.len());
        let mut rows = 0usize;
        for s in segs.iter() {
            starts.push(rows);
            rows = rows.saturating_add(s.rows);
        }
        let threads = super::configured_threads()
            .min(segs.len().max(1))
            .min(rows / (1 << 18) + 1);
        let serial = || segs.iter().map(Self::segment_scan).collect::<Vec<_>>();
        let scanned: Vec<(SegStats, Vec<(u32, u32)>)> = if threads <= 1 {
            serial()
        } else {
            let per = segs.len().div_ceil(threads).max(1);
            let chunks: Vec<&[Segment]> = segs.chunks(per).collect();
            // a failed worker: every segment again on this thread (never a partial answer)
            super::pool::map(chunks.len(), |i| {
                chunks
                    .get(i)
                    .map_or_else(Vec::new, |c| c.iter().map(Self::segment_scan).collect())
            })
            .map_or_else(serial, |parts| parts.concat())
        };
        let (id_sums, zones) = scanned.into_iter().unzip();
        Packed {
            rows,
            segs,
            starts,
            lut,
            id_sums,
            zones,
            lazy: None,
            value_ids: ValueIds::default(),
            placed: Placed::default(),
            in_order: InOrder::default(),
        }
    }

    /// A column whose segments are read on demand from `lazy` (`docs/dev/memory-and-files.md`, "Segments on demand",
    /// lot 3):
    /// `segs` give each segment's rows and id range (their data is not read: an empty
    /// placeholder), `stats` each segment's [`Packed::segment_stats`], computed when the column
    /// was read. `None` when the lengths disagree.
    pub fn new_lazy(
        segs: Vec<Segment>,
        lut: IdTable,
        stats: Vec<SegStats>,
        lazy: Arc<Lazy>,
    ) -> Option<Packed> {
        if stats.len() != segs.len() {
            return None;
        }
        let mut starts = Vec::with_capacity(segs.len());
        let mut rows = 0usize;
        for s in &segs {
            starts.push(rows);
            rows = rows.checked_add(s.rows)?;
        }
        Some(Packed {
            rows,
            segs: Arc::new(segs),
            starts,
            lut: Lut::Made(Box::new(lut)),
            id_sums: stats,
            zones: Vec::new(),
            lazy: Some(lazy),
            value_ids: ValueIds::default(),
            placed: Placed::default(),
            in_order: InOrder::default(),
        })
    }

    /// Each data id the column may hold, ascending, with its code.
    pub fn codes_by_id(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.lut.iter()
    }

    /// Whether the segments are read on demand.
    pub fn is_lazy(&self) -> bool {
        self.lazy.is_some()
    }

    /// Tests: where the segments are read from.
    #[cfg(test)]
    pub(crate) fn lazy_source(&self) -> Option<&Arc<Lazy>> {
        self.lazy.as_ref()
    }

    /// The data of segment `i`.
    pub(crate) fn data(&self, i: usize) -> Option<SegRef<'_>> {
        let s = self.segs.get(i)?;
        Some(match &self.lazy {
            Some(l) => SegRef::Read(l.get(i)),
            None => SegRef::Here(&s.data),
        })
    }

    /// A segment's statistics, as [`Packed::new`] computes them (one step per RLE run).
    pub fn segment_stats(s: &Segment) -> SegStats {
        Self::segment_scan(s).0
    }

    /// A segment's statistics and its zone map (one step per RLE run): the lowest and highest
    /// id of each [`ZONE_ROWS`] rows from its start.
    fn segment_scan(s: &Segment) -> (SegStats, Vec<(u32, u32)>) {
        /// The running statistics and zones of one segment.
        struct Acc {
            sum: u64,
            low: [u64; 3],
            max: u32,
            zones: Vec<(u32, u32)>,
        }
        impl Acc {
            fn add(&mut self, id: u32, n: u64) {
                if n > 0 {
                    self.max = self.max.max(id);
                }
                self.sum = self.sum.wrapping_add(u64::from(id).wrapping_mul(n));
                if let Some(l) = self.low.get_mut(id as usize) {
                    *l += n;
                }
            }
            /// [`Acc::add`] of each of `ids`, by loops the processor runs on several at once; the lowest and
            /// the highest of them.
            fn add_all(&mut self, ids: &[u32]) -> (u32, u32) {
                let (mut sum, mut lo, mut hi) = (0u64, u32::MAX, 0u32);
                for id in ids {
                    sum = sum.wrapping_add(u64::from(*id));
                    lo = lo.min(*id);
                    hi = hi.max(*id);
                }
                self.sum = self.sum.wrapping_add(sum);
                self.max = self.max.max(hi);
                for (id, rows) in (0u32..)
                    .zip(&mut self.low)
                    .filter(|(id, _)| lo <= *id && *id <= hi)
                {
                    let met: u32 = ids.iter().map(|i| u32::from(*i == id)).sum();
                    *rows += u64::from(met);
                }
                (lo, hi)
            }
            /// Ids `lo..=hi` met on rows `first..=last` of the segment.
            fn zone(&mut self, lo: u32, hi: u32, first: usize, last: usize) {
                let end = (last / ZONE_ROWS).min(self.zones.len().saturating_sub(1));
                for z in self.zones.get_mut(first / ZONE_ROWS..=end).unwrap_or(&mut []) {
                    z.0 = z.0.min(lo);
                    z.1 = z.1.max(hi);
                }
            }
        }
        let mut a = Acc {
            sum: 0,
            low: [0; 3],
            max: 0,
            zones: vec![(u32::MAX, 0); s.rows.div_ceil(ZONE_ROWS)],
        };
        let mut buf = vec![0u32; super::BLOCK];
        // `len` ids of `ids` from position `from`, on the segment's rows from `row`
        let mut ids = |a: &mut Acc, ids: &Ids, from: usize, row: usize, len: usize| {
            let mut done = 0usize;
            while done < len {
                let n = (len - done).min(buf.len());
                if let Some(b) = buf.get_mut(..n) {
                    ids.fill(from.saturating_add(done), b);
                    let at = row.saturating_add(done);
                    // by zone: a block of rows spans at most two
                    let split = (ZONE_ROWS - at % ZONE_ROWS).min(n);
                    let parts = [
                        (b.get(..split).unwrap_or(&[]), at),
                        (b.get(split..).unwrap_or(&[]), at.saturating_add(split)),
                    ];
                    for (part, start) in parts {
                        if !part.is_empty() {
                            let (lo, hi) = a.add_all(part);
                            a.zone(lo, hi, start, start.saturating_add(part.len() - 1));
                        }
                    }
                }
                done += n;
            }
        };
        match &s.data {
            SegData::Plain(i) => ids(&mut a, i, 0, 0, s.rows),
            SegData::Rle { runs, sub } => {
                for r in runs {
                    let (start, len) = (r.start as usize, r.len as usize);
                    if r.packed {
                        ids(&mut a, sub, r.id as usize, start, len);
                    } else if len > 0 {
                        a.add(r.id, u64::from(r.len));
                        a.zone(r.id, r.id, start, start.saturating_add(len - 1));
                    }
                }
            }
        }
        let Acc { sum, low, max, zones } = a;
        (SegStats { sum, low, max }, zones)
    }

    /// The zone map of segment `si`: the lowest and highest data id of each [`ZONE_ROWS`] rows
    /// from its start (a zone without rows: `(u32::MAX, 0)`); empty for segments read on demand.
    pub fn zones(&self, si: usize) -> &[(u32, u32)] {
        self.zones.get(si).map_or(&[], Vec::as_slice)
    }

    /// The sum of the data ids from `first` on (`first` at most 3) over rows `start..end`, and
    /// how many, from the segments' statistics when the rows cover whole segments; `None` when
    /// they do not (or `first` is above 3).
    pub fn id_sum(&self, start: usize, end: usize, first: u32) -> Option<(u64, u64)> {
        if first > 3 {
            return None;
        }
        let si = self.seg_of(start);
        if self.starts.get(si).copied() != Some(start) {
            return None;
        }
        let (mut sum, mut n) = (0u64, 0u64);
        let mut at = start;
        let mut k = si;
        while at < end {
            let (seg, st) = (self.segs.get(k)?, self.id_sums.get(k)?);
            let (s, low) = (&st.sum, &st.low);
            let seg_end = at.saturating_add(seg.rows);
            if seg_end > end {
                return None;
            }
            let mut sk = *s;
            let mut nk = seg.rows as u64;
            for (id, c) in low.iter().enumerate().take(first as usize) {
                sk = sk.wrapping_sub((id as u64).wrapping_mul(*c));
                nk = nk.saturating_sub(*c);
            }
            sum = sum.wrapping_add(sk);
            n = n.saturating_add(nk);
            at = seg_end;
            k += 1;
        }
        Some((sum, n))
    }

    /// Whether every row of `start..end` holds a data id from `first` on (`first` at most 3) and
    /// below `limit`, from the segments' statistics (exact: computed from the data). `false` when
    /// the rows reach past the column.
    pub fn ids_within(&self, start: usize, end: usize, first: u32, limit: usize) -> bool {
        if first > 3 {
            return false;
        }
        let mut k = self.seg_of(start);
        let mut at = start;
        while at < end {
            let (Some(st), Some(seg), Some(seg_start)) =
                (self.id_sums.get(k), self.segs.get(k), self.starts.get(k))
            else {
                return false;
            };
            if st.low.iter().take(first as usize).any(|c| *c > 0) || st.max as usize >= limit {
                return false;
            }
            at = at.max(seg_start.saturating_add(seg.rows));
            k += 1;
        }
        true
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segs
    }

    /// Rows held in runs of one id (RLE segments' unpacked runs).
    pub fn run_rows(&self) -> usize {
        (0..self.segs.len())
            .filter_map(|i| self.data(i))
            .map(|d| match &*d {
                SegData::Rle { runs, .. } => runs.iter().filter(|r| !r.packed).map(|r| r.len as usize).sum(),
                SegData::Plain(_) => 0,
            })
            .sum()
    }

    /// The code of each place of a data id ([`IdTable`]): of each id itself, unless they lie far
    /// apart ([`Packed::is_far`]).
    pub fn lut(&self) -> &[u32] {
        self.lut.codes()
    }

    /// The code of one place, as [`Packed::lut`] has it: the codes of all of them are not made for it.
    #[inline]
    pub fn code_at(&self, place: u32) -> u32 {
        self.lut.at(place)
    }

    /// Whether the data ids lie far apart, so that their places are not the ids themselves.
    pub fn is_far(&self) -> bool {
        match &self.lut {
            Lut::Made(table) => table.is_far(),
            Lut::Later(numbering) => numbering.is_far(),
        }
    }

    /// Keeps the place of each row's data id beside the ids, as they are kept, when they lie far apart: a
    /// scan then unpacks the places, where it would look for each id among those held. For the thread
    /// that starts a scan, before its workers read. Segments read on demand stay as they are.
    pub fn number(&self) {
        if self.is_far() && self.lazy.is_none() {
            self.placed.0.once(|| {
                let of = |s: &Segment| {
                    s.data
                        .placed(s.rows, &self.lut, self.places_within(s.min_id, s.max_id))
                };
                // (a search for each row: worth every thread)
                let made = super::pool::map(self.segs.len(), |i| self.segs.get(i).and_then(of));
                match made {
                    Some(made) => made.into_iter().collect(),
                    None => self.segs.iter().map(of).collect(),
                }
            });
        }
    }

    /// [`Packed::number`] once scans under filters looked for as many ids as it does: each pays for the rows it keeps alone, and
    /// those after them read the places.
    pub fn number_when_worn(&self) {
        if self.placed.1.0.load(Ordering::Relaxed) >= self.rows {
            self.number();
        }
    }

    /// Notes that the ids of so many rows were looked for.
    fn wear(&self, rows: usize) {
        if self.is_far() {
            self.placed.1.0.fetch_add(rows, Ordering::Relaxed);
        }
    }

    /// Whether the scans read the places as they are kept ([`Packed::number`]), or the ids are their
    /// own places.
    pub fn is_numbered(&self) -> bool {
        !self.is_far() || self.placed().is_some()
    }

    fn placed(&self) -> Option<&[SegData]> {
        self.placed.0.get()?.as_deref()
    }

    /// The code of data id `id`.
    pub fn code_of(&self, id: u32) -> u32 {
        self.lut.code(id)
    }

    /// The places of the ids `lo..=hi`: the first and the last (after it: none is held).
    pub(crate) fn places_within(&self, lo: u32, hi: u32) -> (u32, u32) {
        if !self.is_far() {
            return (lo, hi);
        }
        self.lut.places_within(lo, hi)
    }

    /// Places of the data ids: one more than the largest the id table knows.
    pub fn places(&self) -> usize {
        // (known before a code is asked for: it is not what numbers them)
        match &self.lut {
            Lut::Later(numbering) if !numbering.is_made() && !numbering.is_far() => {
                (numbering.max_id() as usize).saturating_add(1)
            }
            lut => lut.places_len(),
        }
    }

    /// The largest of the data ids below every one that holds a value: those ids are the blank.
    pub(crate) fn last_blank_id(&self) -> u32 {
        let blanks = self.lut.iter().take_while(|(_, code)| *code == 0);
        blanks.last().map_or(0, |(id, _)| id)
    }

    /// Whether the id table has a place for every row's data id.
    pub(crate) fn knows_ids(&self) -> bool {
        self.is_far() || self.numbering().is_some() || (self.max_id() as usize) < self.places()
    }

    /// The largest data id of a row, from the segments' statistics (0 without rows).
    pub fn max_id(&self) -> u32 {
        self.id_sums.iter().map(|s| s.max).max().unwrap_or(0)
    }

    /// The place whose code is 1, when the places from there on have the codes 1, 2, 3… and those before it
    /// the blank's: the ids of a column whose dictionary lists the values as the rows meet them.
    pub(crate) fn in_order(&self) -> Option<usize> {
        *self.in_order.0.once(|| {
            if let Some(below) = self.lut.above() {
                return Some((below as usize).saturating_add(1));
            }
            let first = self.lut().iter().position(|c| *c != 0)?;
            let codes = self.lut().get(first..).unwrap_or(&[]);
            let follow = codes.iter().zip(1u32..).all(|(c, want)| *c == want);
            follow.then_some(first)
        })
    }

    /// The place whose code is `code`, when the codes rise with the places, those that hold none (0) passed over: the
    /// ids of numbers far from one another, in the order the rows meet them. `None`: they do not;
    /// `Some(None)`: no place has it.
    pub(crate) fn place_among_rising(&self, code: u32) -> Option<Option<u32>> {
        if let Some(below) = self.lut.above() {
            let place = code
                .checked_add(below)
                .filter(|p| code != 0 && (*p as usize) < self.places());
            return Some(place);
        }
        let codes = self.lut();
        let rise = || {
            let mut last = 0u32;
            codes.iter().filter(|c| **c != 0).all(|c| {
                let more = *c > last;
                last = *c;
                more
            })
        };
        if !*self.in_order.1.once(rise) {
            return None;
        }
        let (mut from, mut to) = (0usize, codes.len());
        while from < to {
            let mid = from.midpoint(to);
            // (the first place from there on that has a code)
            let held = codes
                .get(mid..to)
                .and_then(|some| some.iter().position(|c| *c != 0));
            let Some(at) = held.map(|at| mid.saturating_add(at)) else {
                to = mid;
                continue;
            };
            match codes.get(at).copied().unwrap_or(0).cmp(&code) {
                std::cmp::Ordering::Equal => return Some(u32::try_from(at).ok()),
                std::cmp::Ordering::Less => from = at.saturating_add(1),
                std::cmp::Ordering::Greater => to = mid,
            }
        }
        Some(None)
    }

    /// The places of data ids that hold a value, one bit each, when no two of them hold the same one
    /// and place 0 holds none: distinct ids are then distinct codes.
    pub fn value_ids(&self) -> Option<&[u64]> {
        let make = || {
            if let Some(below) = self.lut.above() {
                // (every id above it, up to the last there is)
                let (first, end) = ((below as usize).saturating_add(1), self.places());
                let mut held = vec![u64::MAX; end.div_ceil(64)];
                for (w, bits) in held.iter_mut().enumerate() {
                    let start = w.saturating_mul(64);
                    let below = first.saturating_sub(start).min(64) as u32;
                    let past = start.saturating_add(64).saturating_sub(end) as u32;
                    *bits = bits.checked_shl(below).unwrap_or(0);
                    *bits &= u64::MAX.checked_shr(past).unwrap_or(0);
                }
                return Some(held);
            }
            if self.lut().first().is_none_or(|c| *c != 0) {
                return None;
            }
            let codes = self
                .lut()
                .iter()
                .max()
                .map_or(0, |c| *c as usize)
                .saturating_add(1);
            let mut met = vec![0u64; codes.div_ceil(64)];
            let mut held = vec![0u64; self.lut().len().div_ceil(64)];
            for (h, ids) in held.iter_mut().zip(self.lut().chunks(64)) {
                for (i, c) in ids.iter().enumerate().filter(|(_, c)| **c != 0) {
                    let w = met.get_mut((*c / 64) as usize)?;
                    let bit = 1u64 << (*c % 64);
                    if *w & bit != 0 {
                        return None;
                    }
                    *w |= bit;
                    *h |= 1 << i;
                }
            }
            Some(held)
        };
        self.value_ids.0.once(make).as_deref()
    }

    /// Bytes held (segments and id table; for segments read on demand, their statistics only:
    /// the data read is held by the session's [`crate::lazy::SegCache`]).
    pub fn bytes(&self) -> usize {
        if self.lazy.is_some() {
            return self
                .segs
                .len()
                .saturating_mul(std::mem::size_of::<Segment>() + std::mem::size_of::<SegStats>() + 8)
                .saturating_add(self.lut.bytes());
        }
        let segs: usize = self
            .segs
            .iter()
            .map(|s| {
                let ids = |i: &Ids| match i {
                    Ids::Bits { words, .. } => words.len() * 8,
                    Ids::Seq { .. } => 0,
                };
                match &s.data {
                    SegData::Plain(i) => ids(i),
                    SegData::Rle { runs, sub } => runs.len() * 13 + ids(sub),
                }
            })
            .sum();
        // (counted before they are made: what holds a column asks once)
        let (places, table) = match &self.lut {
            Lut::Later(n) if !n.is_made() => (self.rows, n.bytes()),
            lut => (lut.places_len(), lut.bytes()),
        };
        let placed = match self.is_far() {
            true => self
                .rows
                .div_ceil(Ids::per(width_of(places as u32)).max(1))
                .saturating_mul(8),
            false => 0,
        };
        segs.saturating_add(placed).saturating_add(table)
    }

    /// The segment holding `row`: (index, first row, rows).
    pub fn segment_at(&self, row: usize) -> Option<(usize, usize, usize)> {
        let si = self.seg_of(row);
        Some((si, *self.starts.get(si)?, self.segs.get(si)?.rows))
    }

    /// The first row of segment `i`.
    pub(crate) fn start(&self, i: usize) -> Option<usize> {
        self.starts.get(i).copied()
    }

    fn seg_of(&self, row: usize) -> usize {
        self.starts.partition_point(|s| *s <= row).saturating_sub(1)
    }

    /// The code of row `row` (0 past the end).
    pub fn get(&self, row: usize) -> u32 {
        if row >= self.rows {
            return 0;
        }
        let si = self.seg_of(row);
        let (Some(d), Some(start)) = (self.data(si), self.starts.get(si)) else {
            return 0;
        };
        super::count::value();
        let id = d.get(row - start);
        self.lut.code(id)
    }

    /// The data id of row `row` (0 past the end).
    pub fn get_id(&self, row: usize) -> u32 {
        if row >= self.rows {
            return 0;
        }
        super::count::value();
        let si = self.seg_of(row);
        match (self.data(si), self.starts.get(si)) {
            (Some(d), Some(start)) => d.get(row - start),
            _ => 0,
        }
    }

    /// The data id of rows `start..end` when they all lie in one run of one id (an RLE run).
    pub fn run_through(&self, start: usize, end: usize) -> Option<u32> {
        self.run_until(start).filter(|(_, e)| *e >= end).map(|(id, _)| id)
    }

    /// The data id of row `row` and the row its run ends before, when it lies in one (an RLE run).
    pub(crate) fn run_until(&self, row: usize) -> Option<(u32, usize)> {
        let si = self.seg_of(row);
        let (d, first) = (self.data(si)?, *self.starts.get(si)?);
        let SegData::Rle { runs, .. } = &*d else {
            return None;
        };
        let at = row.checked_sub(first)?;
        let r = runs.get(SegData::run_at(runs, at))?;
        let end = first
            .saturating_add(r.start as usize)
            .saturating_add(r.len as usize);
        (!r.packed && (r.start as usize) <= at).then_some((r.id, end))
    }

    /// The runs of one id covering rows `start..end`, as (offset from `start`, rows, place of the id)
    /// in `out`; `false` (and `out` unspecified) when some of those rows are bit-packed.
    pub fn runs_in(&self, start: usize, end: usize, out: &mut Vec<(u32, u32, u32)>) -> bool {
        out.clear();
        let mut at = start;
        while at < end {
            let si = self.seg_of(at);
            let placed = self.placed().and_then(|p| p.get(si)).map(SegRef::Here);
            let known = placed.is_some();
            let (Some(s), Some(first), Some(d)) = (
                self.segs.get(si),
                self.starts.get(si).copied(),
                placed.or_else(|| self.data(si)),
            ) else {
                return false;
            };
            let SegData::Rle { runs, .. } = &*d else {
                return false;
            };
            let seg_end = first.saturating_add(s.rows).min(end);
            let mut ri = SegData::run_at(runs, at.saturating_sub(first));
            while at < seg_end {
                let Some(r) = runs.get(ri) else {
                    return false;
                };
                if r.packed {
                    return false;
                }
                let run_end = first
                    .saturating_add(r.start as usize)
                    .saturating_add(r.len as usize)
                    .min(seg_end);
                if run_end <= at {
                    return false;
                }
                let (Ok(off), Ok(len)) = (u32::try_from(at - start), u32::try_from(run_end - at)) else {
                    return false;
                };
                out.push((off, len, if known { r.id } else { self.lut.place(r.id) }));
                at = run_end;
                ri += 1;
            }
        }
        true
    }

    /// The data ids of rows `from..from + out.len()` (0 past the end).
    pub fn fill_ids(&self, from: usize, out: &mut [u32]) {
        self.fill_of(from, out, |si| self.data(si));
    }

    /// [`Packed::fill_ids`] of what `data` gives for each segment.
    #[inline]
    fn fill_of<'a>(&'a self, from: usize, out: &mut [u32], data: impl Fn(usize) -> Option<SegRef<'a>>) {
        super::count::block(self, from, out.len());
        let mut si = self.seg_of(from);
        let mut at = from;
        let mut done = 0usize;
        while done < out.len() {
            let (Some(s), Some(start)) = (self.segs.get(si), self.starts.get(si)) else {
                if let Some(rest) = out.get_mut(done..) {
                    rest.fill(0);
                }
                return;
            };
            let off = at.saturating_sub(*start);
            let n = s.rows.saturating_sub(off).min(out.len() - done);
            if n == 0 {
                si += 1;
                continue;
            }
            if let (Some(slot), Some(d)) = (out.get_mut(done..done + n), data(si)) {
                d.fill(off, slot);
            }
            done += n;
            at += n;
            si += 1;
        }
    }

    /// The rows of `from..from + len` (at most [`BLOCK`](super::BLOCK)) whose place lies in `lo..=hi`, as
    /// offsets from `from` in `rows`, when they are few ([`ALONE`]), found without unpacking the ids. `None`: they
    /// are not few, not bit-packed in one place, or not numbered ([`Packed::is_numbered`]).
    pub(crate) fn few_within(
        &self,
        from: usize,
        len: usize,
        (lo, hi): (u32, u32),
        rows: &mut Vec<u32>,
    ) -> Option<()> {
        rows.clear();
        let (si, start, held) = self.segment_at(from)?;
        if start.saturating_add(held) < from.saturating_add(len) {
            return None;
        }
        let d = match self.is_far() {
            true => SegRef::Here(self.placed()?.get(si)?),
            false => self.data(si)?,
        };
        let (ids, at) = d.fields(from.checked_sub(start)?, len)?;
        let Ids::Bits { width, base, words } = ids else {
            return None;
        };
        let mark = match width {
            2 => marked::<2>,
            3 => marked::<3>,
            4 => marked::<4>,
            5 => marked::<5>,
            6 => marked::<6>,
            7 => marked::<7>,
            8 => marked::<8>,
            9 => marked::<9>,
            10 => marked::<10>,
            12 => marked::<12>,
            16 => marked::<16>,
            21 => marked::<21>,
            _ => return None,
        };
        let (w, per) = (usize::from(*width), Ids::per(*width));
        let most = (1u32 << width) - 1;
        // (ids that wrap are read one by one)
        base.checked_add(most)?;
        let lo = lo.saturating_sub(*base);
        let Some(span) = hi.checked_sub(*base).and_then(|hi| hi.min(most).checked_sub(lo)) else {
            return Some(());
        };
        let end = at.checked_add(len)?;
        let words = words.get(at / per..end.div_ceil(per))?;
        super::count::block(self, from, len);
        // (three fields to a word at least)
        let mut marks = [0u64; super::BLOCK / 3 + 2];
        let marks = marks.get_mut(..words.len())?;
        mark(words, lo, span, marks);
        // the fields of the first and last words that are other rows'
        let before = at % per;
        if let Some(m) = marks.first_mut() {
            *m &= u64::MAX << (before * w);
        }
        if let Some(m) = marks.last_mut().filter(|_| !end.is_multiple_of(per)) {
            *m &= (1u64 << (end % per * w)) - 1;
        }
        let kept = wide(
            #[inline(always)]
            || marks.iter().map(|m| u64::from(m.count_ones())).sum::<u64>() as usize,
        );
        if kept.saturating_mul(ALONE.get()) > len {
            return None;
        }
        if kept == 0 {
            return Some(());
        }
        for (first, marks) in (0..).step_by(8).zip(marks.chunks(8)) {
            // (most words hold none: eight are passed over at once)
            if marks.iter().fold(0, |any, m| any | m) == 0 {
                continue;
            }
            for (word, mut m) in (first..).zip(marks.iter().copied()) {
                while m != 0 {
                    let field = word * per + m.trailing_zeros() as usize / w;
                    rows.push(field.wrapping_sub(before) as u32);
                    m &= m - 1;
                }
            }
        }
        Some(())
    }

    /// The data ids of the rows `from + r` for each `r` of `rows` (ascending, below `len`) into
    /// `out`. A few rows of one bit-packed segment, or run of one, are read alone ([`ALONE`]); otherwise the `len`
    /// rows are read and the ones asked for kept.
    pub fn gather_ids(&self, from: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        self.gather_of(from, len, rows, out, |si| self.data(si));
    }

    /// [`Packed::gather_ids`] of what `data` gives for each segment.
    #[inline]
    fn gather_of<'a>(
        &'a self,
        from: usize,
        len: usize,
        rows: &[u32],
        out: &mut Vec<u32>,
        data: impl Fn(usize) -> Option<SegRef<'a>>,
    ) {
        let si = self.seg_of(from);
        if rows.len().saturating_mul(ALONE.get()) <= len
            && let (Some(s), Some(start)) = (self.segs.get(si), self.starts.get(si))
            && start.saturating_add(s.rows) >= from.saturating_add(len)
            && let Some(d) = data(si)
            && let Some((ids, at)) = d.fields(from.saturating_sub(*start), len)
        {
            super::count::block(self, from, rows.len());
            ids.gather(at, rows, out);
            return;
        }
        let mut all = [0u32; super::BLOCK];
        let mut more = Vec::new();
        let all = match all.get_mut(..len) {
            Some(all) => all,
            None => {
                more.resize(len, 0);
                more.as_mut_slice()
            }
        };
        self.fill_of(from, all, data);
        out.resize(rows.len(), 0);
        wide(
            #[inline(always)]
            || pick_rows(all, rows, out),
        );
    }

    /// [`Packed::fill_ids`] with the place of each data id.
    pub(crate) fn fill_places(&self, from: usize, out: &mut [u32]) {
        match self.placed() {
            Some(p) => self.fill_of(from, out, |si| p.get(si).map(SegRef::Here)),
            None => {
                self.fill_ids(from, out);
                self.lut.places(out);
                self.wear(out.len());
            }
        }
    }

    /// [`Packed::gather_ids`] with the place of each data id.
    pub(crate) fn gather_places(&self, from: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        match self.placed() {
            Some(p) => self.gather_of(from, len, rows, out, |si| p.get(si).map(SegRef::Here)),
            None => {
                self.gather_ids(from, len, rows, out);
                self.lut.places(out);
                self.wear(out.len());
            }
        }
    }

    /// The place of the data id of row `row` (0 past the end).
    pub(crate) fn get_place(&self, row: usize) -> u32 {
        self.lut.place(self.get_id(row))
    }

    /// [`Packed::run_through`] with the place of the data id.
    pub(crate) fn place_through(&self, start: usize, end: usize) -> Option<u32> {
        self.run_through(start, end).map(|id| self.lut.place(id))
    }

    /// The codes of rows `from..from + out.len()` (0 past the end).
    pub fn fill(&self, from: usize, out: &mut [u32]) {
        self.fill_places(from, out);
        self.lut.codes_at(out);
    }

    /// Rows per code over the whole column (`card` codes), from the runs of RLE segments
    /// (one step per run) and blocks of the others, shared by at most `threads` workers.
    pub fn counts_parallel(&self, card: usize, threads: usize) -> Vec<u64> {
        self.number();
        // each worker holds a table of `card` counts
        let bytes = card.max(1).saturating_mul(8);
        let threads = threads
            .min((256usize << 20) / bytes)
            .min(super::threads_for(self.rows, bytes))
            .max(1);
        let pieces = self.pieces();
        let next = AtomicUsize::new(0);
        let count = || {
            let mut out = Counted::new(card, self.places());
            let mut buf = vec![0u32; super::BLOCK];
            while let Some(p) = pieces.get(next.fetch_add(1, Ordering::Relaxed)) {
                self.count_piece(p, &mut buf, &mut out);
            }
            super::Counts(out.total(self.lut()))
        };
        if threads > 1
            && let Some(all) = super::pool::map(threads, |_| count())
            && let Some(Some(all)) = super::merged(all)
        {
            return all.0;
        }
        // one worker, or a failed one: the whole column on this thread (never a partial answer)
        next.store(0, Ordering::Relaxed);
        count().0
    }

    /// Rows per code over the whole column (`card` codes), from the runs of RLE segments
    /// (one step per run) and blocks of the others.
    pub fn counts(&self, card: usize) -> Vec<u64> {
        self.counts_parallel(card, 1)
    }

    /// [`Packed::counts`], `goes_on` asked before each piece of the column: work nobody waits for stops there for what
    /// somebody does. `None`: it said no.
    pub fn counts_while(&self, card: usize, goes_on: &mut dyn FnMut() -> bool) -> Option<Vec<u64>> {
        self.number();
        let mut out = Counted::new(card, self.places());
        let mut buf = vec![0u32; super::BLOCK];
        for p in &self.pieces() {
            if !goes_on() {
                return None;
            }
            self.count_piece(p, &mut buf, &mut out);
        }
        Some(out.total(self.lut()))
    }

    /// The column in pieces of about a morsel's work: the rows of a segment, or its runs.
    fn pieces(&self) -> Vec<(usize, std::ops::Range<usize>)> {
        let mut out = Vec::new();
        for (i, s) in self.segs.iter().enumerate() {
            // (runs read on demand are cut by the rows they may be)
            let (n, step) = match &s.data {
                SegData::Rle { runs, .. } if self.lazy.is_none() => (runs.len(), RUNS.get()),
                _ => (s.rows, super::MORSEL.get()),
            };
            out.extend(
                (0..n)
                    .step_by(step)
                    .map(|a| (i, a..a.saturating_add(step).min(n))),
            );
        }
        out
    }

    /// Adds the rows of a piece ([`Packed::pieces`]) to `to`, by code.
    fn count_piece(&self, (i, of): &(usize, std::ops::Range<usize>), buf: &mut [u32], to: &mut Counted) {
        // (the places kept beside the ids have their runs: [`Packed::number`])
        let placed = self.placed().and_then(|p| p.get(*i)).map(SegRef::Here);
        let known = placed.is_some();
        let mut packed = |ids: &Ids, row: usize, (from, rows): (usize, usize), to: &mut Counted| {
            let mut done = 0usize;
            while done < rows {
                let n = (rows - done).min(buf.len());
                let Some(b) = buf.get_mut(..n).filter(|b| !b.is_empty()) else {
                    return;
                };
                super::count::block(self, row.saturating_add(done), n);
                ids.fill(from.saturating_add(done), b);
                if !known {
                    self.lut.places(b);
                }
                match to.copies.is_empty() {
                    true => count_codes(b, self.lut(), &mut to.rows),
                    false => count_in_copies(b, &mut to.copies),
                }
                done = done.saturating_add(n);
            }
        };
        let Some(d) = placed.or_else(|| self.data(*i)) else {
            return;
        };
        let code_of = |id: u32| match known {
            true => self.lut.at(id),
            false => self.lut.code(id),
        };
        let first = self.starts.get(*i).copied().unwrap_or(0);
        match &*d {
            SegData::Rle { runs, sub } => {
                // (all of the runs, once, when they were not known)
                let runs = match self.lazy.is_none() {
                    true => runs.get(of.clone()).unwrap_or(&[]),
                    false if of.start == 0 => runs.as_slice(),
                    false => &[],
                };
                for r in runs {
                    if r.packed {
                        let row = first.saturating_add(r.start as usize);
                        packed(sub, row, (r.id as usize, r.len as usize), to);
                    } else if let Some(c) = to.rows.get_mut(code_of(r.id) as usize) {
                        *c = c.wrapping_add(u64::from(r.len));
                    }
                }
            }
            SegData::Plain(ids) => packed(ids, first.saturating_add(of.start), (of.start, of.len()), to),
        }
    }
}

/// Runs of a piece of a segment ([`Packed::pieces`]).
const RUNS: Seam = Seam::new("scan::packed::RUNS", 1 << 12);

/// Most places whose rows are counted in four copies ([`Counted`]).
const COUNT_COPIES: Seam = Seam::new("scan::packed::COUNT_COPIES", 1 << 10);

/// The rows of each code a worker has counted. Rows of one value often follow each other: each of four
/// adds to its own copy of the counts, so that none waits for the one before through memory (where they
/// are few enough to stay in cache). They count places, whose codes are read once at the end; the last
/// count is of ids without a place.
struct Counted {
    rows: Vec<u64>,
    copies: Vec<[u64; 4]>,
}

impl Counted {
    fn new(card: usize, places: usize) -> Counted {
        let copied = if places <= COUNT_COPIES.get() {
            places.saturating_add(1)
        } else {
            0
        };
        Counted {
            rows: vec![0; card.max(1)],
            copies: vec![[0; 4]; copied],
        }
    }

    /// The rows of each code (`lut`: the code of each place), the copies added together.
    fn total(mut self, lut: &[u32]) -> Vec<u64> {
        for (place, c) in self.copies.iter().enumerate() {
            let code = lut.get(place).copied().unwrap_or(0);
            if let Some(o) = self.rows.get_mut(code as usize) {
                *o = c.iter().fold(*o, |n, c| n.wrapping_add(*c));
            }
        }
        self.rows
    }
}

/// Counts the rows of each code (`lut`: the code of each place), a row at a time.
fn count_codes(places: &[u32], lut: &[u32], out: &mut [u64]) {
    for place in places {
        let code = lut.get(*place as usize).copied().unwrap_or(0);
        if let Some(c) = out.get_mut(code as usize) {
            *c = c.wrapping_add(1);
        }
    }
}

/// Counts the rows of each place, row `i` in copy `i % 4`; those past the last place with it.
fn count_in_copies(places: &[u32], copies: &mut [[u64; 4]]) {
    let last = copies.len().saturating_sub(1);
    let mut add = |place: u32, copy: usize| {
        if let Some(c) = copies
            .get_mut((place as usize).min(last))
            .and_then(|c| c.get_mut(copy))
        {
            *c = c.wrapping_add(1);
        }
    };
    let (fours, rest) = places.as_chunks::<4>();
    for [a, b, c, d] in fours {
        add(*a, 0);
        add(*b, 1);
        add(*c, 2);
        add(*d, 3);
    }
    for place in rest {
        add(*place, 0);
    }
}

/// A column's codes for a scan: one per row in memory, or compressed segments.
#[derive(Debug, Clone, Copy)]
pub enum Col<'a> {
    Plain(&'a [u32]),
    Packed(&'a Packed),
}

impl<'a> Col<'a> {
    pub fn len(&self) -> usize {
        match self {
            Col::Plain(c) => c.len(),
            Col::Packed(p) => p.rows(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The code of `row` (0 past the end).
    #[inline]
    pub fn get(&self, row: usize) -> u32 {
        match self {
            Col::Plain(c) => {
                super::count::value();
                c.get(row).copied().unwrap_or(0)
            }
            Col::Packed(p) => p.get(row),
        }
    }

    /// The codes of rows `start..start + len`: a slice of the column, or unpacked into `buf`.
    #[inline]
    pub fn block<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32] {
        match self {
            Col::Plain(c) => match c.get(start..start.saturating_add(len)) {
                Some(s) => {
                    super::count::block(*c, start, len);
                    s
                }
                None => {
                    buf.clear();
                    buf.extend((start..start.saturating_add(len)).map(|r| c.get(r).copied().unwrap_or(0)));
                    buf
                }
            },
            Col::Packed(p) => {
                buf.resize(len, 0);
                p.fill(start, buf);
                buf
            }
        }
    }
    /// The codes of the rows `start + r` for each `r` of `rows` (ascending, below `len`), into
    /// `out`.
    pub fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        match self {
            Col::Plain(c) => {
                super::count::block(*c, start, rows.len());
                out.clear();
                out.extend(
                    rows.iter()
                        .map(|r| c.get(start.saturating_add(*r as usize)).copied().unwrap_or(0)),
                );
            }
            Col::Packed(p) => {
                p.gather_places(start, len, rows, out);
                p.lut.codes_at(out);
            }
        }
    }
}

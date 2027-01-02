//! A column's compressed segments with only some of its rows: what a role keeps of a table
//! (`docs/dev/column-store.md`, "Rows the roles keep"). The rows stay in their order and keep their
//! data ids, so what the column knows of its ids (values, an affine encoding) still holds; no
//! trace of the rows left out remains in the segments.
//! Role: filter column row (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::packed::{Col, Ids, Packed, Run, SegData, Segment};
use crate::pool;
use crate::{Added, Key, MORSEL, Plan};

/// Rows read at a time.
const BLOCK: usize = 2048;

/// Rows a task reads for the codes of those kept ([`RowSet::codes_of`]).
const GATHERED: Seam = Seam::new("scan::keep::GATHERED", 1 << 17).of(2048);

/// Words of rows a task counts the bits of.
const COUNTED_WORDS: Seam = Seam::new("scan::keep::COUNTED_WORDS", 1 << 16);

/// Rows of one segment made of codes ([`RowSet::segments_of_codes`]).
const CODE_ROWS: Seam = Seam::new("scan::keep::CODE_ROWS", 1 << 20).of(2048);

/// Fewest rows a run holds on average for its segment to stay run-length encoded.
const MIN_RUN: Seam = Seam::new("scan::keep::MIN_RUN", 4);

/// The field widths the kernels read a word at a time.
const WIDTHS: [u8; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32];

/// The rows a scan's filters keep, noted while it reads them: the next scan under the same filters
/// reads a bit a row in place of the filters' columns.
#[derive(Debug)]
pub struct Found {
    rows: usize,
    words: Vec<AtomicU64>,
    /// The blocks noted, a bit for each: a scan may leave some out, or read some twice.
    blocks: Vec<AtomicU64>,
    /// A block was not one of the table's.
    spoiled: AtomicBool,
}

impl Found {
    /// Nothing noted yet of `rows` rows.
    pub fn new(rows: usize) -> Found {
        let zeros = |n: usize| (0..n).map(|_| AtomicU64::new(0)).collect();
        Found {
            rows,
            words: zeros(rows.div_ceil(64)),
            blocks: zeros(rows.div_ceil(BLOCK).div_ceil(64)),
            spoiled: AtomicBool::new(false),
        }
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.words
            .len()
            .saturating_add(self.blocks.len())
            .saturating_mul(8)
    }

    /// Rows of the table.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The rows from `start` on that `ok` keeps, some (`any`) or none.
    pub(crate) fn note(&self, start: usize, ok: &[bool], any: bool) {
        let end = start.saturating_add(ok.len());
        if !start.is_multiple_of(BLOCK) || end > self.rows || (ok.len() != BLOCK && end != self.rows) {
            self.spoiled.store(true, Ordering::Relaxed);
            return;
        }
        // (the words of a block without a row are zeros already: whoever notes it notes the same)
        if any {
            for (w, ok) in self.words.iter().skip(start / 64).zip(ok.chunks(64)) {
                w.store(crate::word_of(ok), Ordering::Relaxed);
            }
        }
        let block = start / BLOCK;
        if let Some(b) = self.blocks.get(block / 64) {
            // (whoever sees the bit sees the words)
            b.fetch_or(1 << (block % 64), Ordering::Release);
        }
    }

    /// The rows kept, once every block is noted.
    pub fn set(&self) -> Option<RowSet> {
        let noted: usize = self
            .blocks
            .iter()
            .map(|b| b.load(Ordering::Acquire).count_ones() as usize)
            .sum();
        if self.spoiled.load(Ordering::Relaxed) || noted != self.rows.div_ceil(BLOCK) {
            return None;
        }
        let words = pool::table(self.words.len(), |i| {
            self.words.get(i).map_or(0, |w| w.load(Ordering::Relaxed))
        });
        Some(RowSet::of_words(self.rows, words))
    }
}

/// Which of `rows` rows are of a group of `key` that `allowed` is true for, with room for `more` entries after
/// them. `None`: a worker failed.
pub fn rows_of_groups(rows: usize, key: &Key<'_>, allowed: &[bool], more: usize) -> Option<Vec<bool>> {
    let plan = Plan::beside(rows, key);
    let mut out = Vec::with_capacity(rows.saturating_add(more));
    out.resize(rows, false);
    let done = pool::each(out.chunks_mut(MORSEL.get()).collect(), |m, out: &mut [bool]| {
        let (mut keys, mut groups) = (Vec::new(), Vec::new());
        for (k, out) in out.chunks_mut(BLOCK).enumerate() {
            pool::read(BLOCK);
            let from = m
                .saturating_mul(MORSEL.get())
                .saturating_add(k.saturating_mul(BLOCK));
            plan.groups(from, out.len(), &mut keys, &mut groups);
            for (o, g) in out.iter_mut().zip(&groups) {
                *o = allowed.get(*g as usize).copied().unwrap_or(false);
            }
        }
    });
    done.then_some(out)
}

/// Some of the rows of a table, a bit for each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowSet {
    rows: usize,
    kept: usize,
    words: Vec<u64>,
}

impl RowSet {
    /// The rows `mask` is true for.
    pub fn of_mask(mask: &[bool]) -> RowSet {
        let words: Vec<u64> = mask
            .chunks(64)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0u64, |w, (i, k)| w | (u64::from(*k) << i))
            })
            .collect();
        RowSet::of_words(mask.len(), words)
    }

    /// Each of `rows` rows.
    pub fn all(rows: usize) -> RowSet {
        let word = |i: usize| match rows.saturating_sub(i.saturating_mul(64)) {
            left @ 0..64 => (1u64 << left) - 1,
            _ => u64::MAX,
        };
        RowSet {
            rows,
            kept: rows,
            words: (0..rows.div_ceil(64)).map(word).collect(),
        }
    }

    /// The rows whose bits are set in `words`.
    fn of_words(rows: usize, words: Vec<u64>) -> RowSet {
        let ones = |words: &[u64]| words.iter().map(|w| w.count_ones() as usize).sum::<usize>();
        let parts: Vec<&[u64]> = words.chunks(COUNTED_WORDS.get()).collect();
        let counted = match parts.len() {
            0 | 1 => None,
            n => pool::map(n, |i| parts.get(i).map_or(0, |p| ones(p))),
        };
        RowSet {
            rows,
            kept: counted.map_or_else(|| ones(&words), |c| c.iter().sum()),
            words,
        }
    }

    /// Those of its rows that `keep` keeps, told their place among them.
    pub fn among(&self, mut keep: impl FnMut(usize) -> bool) -> RowSet {
        let mut at = 0usize;
        let word = |w: &u64| {
            let (mut left, mut out) = (*w, 0u64);
            while left != 0 {
                let bit = left & left.wrapping_neg();
                if keep(at) {
                    out |= bit;
                }
                at += 1;
                left ^= bit;
            }
            out
        };
        let words: Vec<u64> = self.words.iter().map(word).collect();
        RowSet::of_words(self.rows, words)
    }

    /// Rows of the table.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Rows kept.
    pub fn len(&self) -> usize {
        self.kept
    }

    pub fn is_empty(&self) -> bool {
        self.kept == 0
    }

    /// Whether every row of the table is kept.
    pub fn is_all(&self) -> bool {
        self.kept == self.rows
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.words.len().saturating_mul(8)
    }

    /// The rows kept, in order.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(i, w)| {
            let mut w = *w;
            std::iter::from_fn(move || {
                let bit = w.trailing_zeros() as usize;
                w &= w.wrapping_sub(1);
                (bit < 64).then(|| i.saturating_mul(64).saturating_add(bit))
            })
        })
    }

    /// The bits of the up to 64 rows from `at`, before row `end`.
    fn bits(&self, at: usize, end: usize) -> u64 {
        let (word, shift) = (at / 64, (at % 64) as u32);
        let low = self.words.get(word).copied().unwrap_or(0) >> shift;
        let high = if shift == 0 {
            0
        } else {
            self.words.get(word.saturating_add(1)).copied().unwrap_or(0) << (64 - shift)
        };
        let n = end.saturating_sub(at);
        let mask = if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
        (low | high) & mask
    }

    /// Marks in `ok` which of the rows from `start` on are kept; `true`: all of them.
    pub fn fill(&self, start: usize, ok: &mut [bool]) -> bool {
        let end = start.saturating_add(ok.len());
        let mut all = true;
        for (at, ok) in (start..).step_by(64).zip(ok.chunks_mut(64)) {
            let bits = self.bits(at, end);
            all &= bits.count_ones() as usize == ok.len();
            if bits == 0 || bits == u64::MAX {
                ok.fill(bits != 0);
                continue;
            }
            for (ok, byte) in ok.chunks_mut(8).zip(bits.to_le_bytes()) {
                // (each byte of the word keeps one of the eight bits, then says whether it is set)
                let each = u64::from(byte).wrapping_mul(0x0101_0101_0101_0101) & 0x8040_2010_0804_0201;
                let set = (each + 0x7f7f_7f7f_7f7f_7f7f) >> 7;
                for (o, b) in ok.iter_mut().zip(set.to_le_bytes()) {
                    *o = b & 1 != 0;
                }
            }
        }
        all
    }

    /// The codes of `col` in the rows kept, in order; `None`: a worker failed.
    pub fn codes_of(&self, col: Col<'_>) -> Option<Vec<u32>> {
        let parts = pool::map(self.rows.div_ceil(GATHERED.get()), |i| {
            let from = i.saturating_mul(GATHERED.get());
            let to = from.saturating_add(GATHERED.get()).min(self.rows);
            let mut out = Vec::with_capacity(self.count(from, to));
            let (mut rows, mut codes) = (Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK));
            for start in (from..to).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(to.saturating_sub(start));
                rows.clear();
                for (first, at) in (0u32..)
                    .step_by(64)
                    .zip((start..start.saturating_add(len)).step_by(64))
                {
                    let mut bits = self.bits(at, to);
                    while bits != 0 {
                        rows.push(first + bits.trailing_zeros());
                        bits &= bits - 1;
                    }
                }
                if !rows.is_empty() {
                    col.gather(start, len, &rows, &mut codes);
                    out.extend_from_slice(&codes);
                }
            }
            out
        })?;
        Some(parts.concat())
    }

    /// How many of the rows `from..to` are kept.
    fn count(&self, from: usize, to: usize) -> usize {
        (from..to)
            .step_by(64)
            .map(|at| self.bits(at, to).count_ones() as usize)
            .sum()
    }

    /// The items of `ids` (rows `at..`) that are kept, given to `out`.
    fn select(&self, at: usize, ids: &[u32], out: &mut impl FnMut(u32)) {
        let end = at.saturating_add(ids.len());
        for (i, part) in ids.chunks(64).enumerate() {
            let mut bits = self.bits(at.saturating_add(i.saturating_mul(64)), end);
            if bits.count_ones() as usize == part.len() {
                part.iter().for_each(|id| out(*id));
                continue;
            }
            while bits != 0 {
                if let Some(id) = part.get(bits.trailing_zeros() as usize) {
                    out(*id);
                }
                bits &= bits - 1;
            }
        }
    }

    /// The segments of `col` with only these rows, several segments at a time; `None`: the
    /// column has another number of rows, or a worker failed.
    pub fn segments_of(&self, col: &Packed) -> Option<Vec<Segment>> {
        if col.rows() != self.rows {
            return None;
        }
        let done = pool::map(col.segments().len(), |i| {
            let seg = col.segments().get(i)?;
            let start = col.start(i)?;
            let kept = self.count(start, start.saturating_add(seg.rows));
            let data = match kept {
                0 => SegData::Plain(Ids::Seq { first: 0 }),
                _ => self.keep_data(&*col.data(i)?, seg, start, kept),
            };
            Some(Segment {
                rows: kept,
                data,
                min_id: seg.min_id,
                max_id: seg.max_id,
            })
        })?;
        let segs = done.into_iter().collect::<Option<Vec<_>>>()?;
        Some(segs.into_iter().filter(|s| s.rows > 0).collect())
    }

    /// The segments of a column of `codes`, one a row, with only these rows: the data id of code
    /// `c` is `c + shift`. `None`: another number of rows, an id over 32 bits, or a worker failed.
    pub fn segments_of_codes(&self, codes: &[u32], shift: u32) -> Option<Vec<Segment>> {
        if codes.len() != self.rows {
            return None;
        }
        let parts: Vec<&[u32]> = codes.chunks(CODE_ROWS.get()).collect();
        let done = pool::map(parts.len(), |i| {
            let part = parts.get(i)?;
            let max = part.iter().copied().max().unwrap_or(0).checked_add(shift)?;
            let mut out = Packer::new(shift, max);
            self.select(i.saturating_mul(CODE_ROWS.get()), part, &mut |c| {
                out.push(c.wrapping_add(shift));
            });
            Some(Segment {
                rows: out.len,
                data: SegData::Plain(out.finish()),
                min_id: shift,
                max_id: max,
            })
        })?;
        let segs = done.into_iter().collect::<Option<Vec<_>>>()?;
        Some(segs.into_iter().filter(|s| s.rows > 0).collect())
    }

    /// The data of a segment whose first row is `start`, with only the `kept` rows of the set.
    fn keep_data(&self, data: &SegData, seg: &Segment, start: usize, kept: usize) -> SegData {
        if kept == seg.rows {
            return data.clone();
        }
        let plain = |ids: &Ids| {
            let mut out = Packer::like(ids, seg);
            self.keep_ids(ids, 0, start, seg.rows, &mut out);
            SegData::Plain(out.finish())
        };
        let (runs, sub) = match data {
            SegData::Plain(ids) => return plain(ids),
            SegData::Rle { runs, sub } => (runs, sub),
        };
        let mut out = Packer::like(sub, seg);
        let mut made: Vec<Run> = Vec::new();
        let mut at = 0usize;
        for r in runs {
            let from = start.saturating_add(r.start as usize);
            let to = from.saturating_add(r.len as usize);
            let n = self.count(from, to);
            let (Ok(len), Ok(first), Ok(place)) =
                (u32::try_from(n), u32::try_from(at), u32::try_from(out.len))
            else {
                continue;
            };
            if n == 0 {
                continue;
            }
            if r.packed {
                self.keep_ids(sub, r.id as usize, from, r.len as usize, &mut out);
            }
            match made.last_mut() {
                // two runs that meet once the rows between them are gone
                Some(l) if l.packed == r.packed && (r.packed || l.id == r.id) => {
                    l.len = l.len.saturating_add(len);
                }
                _ => made.push(Run {
                    start: first,
                    len,
                    id: if r.packed { place } else { r.id },
                    packed: r.packed,
                }),
            }
            at = at.saturating_add(n);
        }
        let rle = SegData::Rle {
            runs: made,
            sub: out.finish(),
        };
        match &rle {
            SegData::Rle { runs, .. } if kept / runs.len().max(1) < MIN_RUN.get() => {
                // hardly a run left: an id for each row
                let mut ids = vec![0u32; kept];
                rle.fill(0, &mut ids);
                let (min, max) = ids
                    .iter()
                    .fold((u32::MAX, 0), |(lo, hi), id| (lo.min(*id), hi.max(*id)));
                let mut out = Packer::new(min, max);
                ids.iter().for_each(|id| out.push(*id));
                SegData::Plain(out.finish())
            }
            _ => rle,
        }
    }

    /// The ids `from..from + len` of `ids`, on the rows from `row`, that are kept, added to `out`.
    fn keep_ids(&self, ids: &Ids, from: usize, row: usize, len: usize, out: &mut Packer) {
        let mut buf = vec![0u32; BLOCK.min(len)];
        let mut done = 0usize;
        while done < len {
            let n = (len - done).min(BLOCK);
            let at = row.saturating_add(done);
            if self.count(at, at.saturating_add(n)) > 0 {
                let b = buf.get_mut(..n).unwrap_or_default();
                ids.fill(from.saturating_add(done), b);
                self.select(at, b, &mut |id| out.push(id));
            }
            done = done.saturating_add(n);
        }
    }
}

/// A column of whole numbers written again with a number a row, each less the smallest one, in the order of
/// the rows: where a column has nearly as many values as rows, their table is past every cache, and each row
/// of a sum would wait for its own place in it.
#[derive(Debug, Clone)]
pub struct ByValue {
    packed: Packed,
    /// What the id 0 would stand for.
    base: i64,
    /// What an id adds to it.
    step: i64,
    /// The greatest id a number may have.
    last: u32,
    /// Some row has no number.
    blank: bool,
}

/// The largest number that both are multiples of; the other one when one is 0.
fn common(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The largest number that every difference between two of `values` is a multiple of (1 when there is none): amounts
/// in cents, held in ten-thousandths, are a hundred apart.
fn step_of(values: &[Option<i64>]) -> i64 {
    const SHARE: Seam = Seam::new("scan::keep::SHARE", 1 << 14);
    let Some(first) = values.iter().flatten().next() else {
        return 1;
    };
    let shares = pool::map(values.len().div_ceil(SHARE.get()), |i| {
        let from = i.saturating_mul(SHARE.get());
        let own = values.get(from..from.saturating_add(SHARE.get()).min(values.len()));
        let mut step = 0u64;
        for v in own.unwrap_or(&[]).iter().flatten() {
            step = common(step, v.abs_diff(*first));
            if step == 1 {
                break;
            }
        }
        step
    });
    let step = shares.unwrap_or_default().into_iter().fold(0, common);
    i64::try_from(step).unwrap_or(1).max(1)
}

impl ByValue {
    /// Ids below hold no value, as in a value-encoded column.
    pub const FIRST: u32 = 3;

    /// Most bytes one of `rows` rows takes.
    pub fn bytes_for(rows: usize) -> usize {
        rows.saturating_mul(4)
    }

    /// The numbers of the rows of `col`, `by_code` giving that of each code (`None`: a blank). `None`: they are too far
    /// apart for 32 bits, or a worker failed.
    pub fn new(col: Col<'_>, by_code: &[Option<i64>]) -> Option<ByValue> {
        let numbers = || by_code.iter().flatten().copied();
        let (least, most) = (numbers().min()?, numbers().max()?);
        let step = step_of(by_code);
        let apart = u64::try_from(step).ok().filter(|s| *s > 0)?;
        let base = least.checked_sub(step.checked_mul(i64::from(Self::FIRST))?)?;
        let place = |v: i64| {
            let id = u32::try_from(v.abs_diff(least) / apart).ok()?;
            id.checked_add(Self::FIRST).filter(|id| *id < u32::MAX)
        };
        let max = place(most)?;
        // (divided once for each value, not for each row)
        let of_code = |code: usize| by_code.get(code).copied().flatten().and_then(place).unwrap_or(0);
        let ids = pool::table(by_code.len(), of_code);
        Self::packed_of(col.len(), (base, step, max), |from, out, buf| {
            let codes = col.block(from, out.len(), buf);
            for (o, code) in out.iter_mut().zip(codes) {
                *o = ids.get(*code as usize).copied().unwrap_or(0);
            }
            true
        })
    }

    /// The numbers of `rows` rows, none below or above `ends`, those from a row on put in a block by `read`,
    /// [`Added::NO_WHOLE`] for a blank. `None`: they are too far apart for 32 bits, or a worker failed.
    pub fn of_read(
        rows: usize,
        (least, most): (i64, i64),
        read: impl Fn(usize, &mut [i64]) + Sync,
    ) -> Option<ByValue> {
        let over = |v: i64| v.wrapping_sub(least) as u64;
        // (what the first ones say, asked of the others while they are written)
        let mut some = vec![Added::NO_WHOLE; rows.min(BLOCK)];
        read(0, &mut some);
        let far = some.iter().filter(|v| **v != Added::NO_WHOLE).map(|v| over(*v));
        let first = far.fold(over(most), common).max(1);
        let with = |step: u64| {
            let max = u32::try_from(over(most) / step).ok()?.checked_add(Self::FIRST)?;
            let own = i64::try_from(step).ok()?;
            let base = least.checked_sub(own.checked_mul(i64::from(Self::FIRST))?)?;
            // (32 bits are divided several times faster than 64)
            let near = u32::try_from(over(most)).ok().zip(u32::try_from(step).ok());
            Self::packed_of(
                rows,
                (base, own, Some(max).filter(|max| *max < u32::MAX)?),
                |from, out, _| {
                    let mut some = [0i64; BLOCK];
                    let some = some.get_mut(..out.len()).unwrap_or_default();
                    read(from, some);
                    let mut whole = true;
                    for (o, v) in out.iter_mut().zip(some.iter()) {
                        let (id, back) = match near {
                            Some((_, 1)) => (over(*v) as u32, over(*v)),
                            Some((_, step)) => {
                                let id = over(*v) as u32 / step;
                                (id, u64::from(id) * u64::from(step))
                            }
                            None => {
                                let id = over(*v) / step;
                                (id as u32, id.wrapping_mul(step))
                            }
                        };
                        let blank = *v == Added::NO_WHOLE;
                        whole &= blank || back == over(*v);
                        *o = if blank { 0 } else { id.wrapping_add(Self::FIRST) };
                    }
                    whole
                },
            )
        };
        with(first).or_else(|| if first > 1 { with(1) } else { None })
    }

    /// `rows` rows whose ids `fill` puts in a block from a row on; `None`: it could not, or a worker failed.
    fn packed_of(
        rows: usize,
        (base, step, max): (i64, i64, u32),
        fill: impl Fn(usize, &mut [u32], &mut Vec<u32>) -> bool + Sync,
    ) -> Option<ByValue> {
        let done = pool::map(rows.div_ceil(CODE_ROWS.get()), |i| {
            let from = i.saturating_mul(CODE_ROWS.get());
            let to = from.saturating_add(CODE_ROWS.get()).min(rows);
            let mut out = Packer::new(0, max);
            let (mut buf, mut low, mut high) = (Vec::new(), u32::MAX, 0u32);
            let mut some = [0u32; BLOCK];
            for at in (from..to).step_by(BLOCK) {
                pool::read(BLOCK);
                let some = some
                    .get_mut(..BLOCK.min(to.saturating_sub(at)))
                    .unwrap_or_default();
                if !fill(at, some, &mut buf) {
                    return None;
                }
                for id in some.iter() {
                    (low, high) = (low.min(*id), high.max(*id));
                    out.push(*id);
                }
            }
            Some(Segment {
                rows: out.len,
                data: SegData::Plain(out.finish()),
                min_id: low,
                max_id: high,
            })
        })?;
        let done = done.into_iter().collect::<Option<Vec<Segment>>>()?;
        Some(ByValue {
            blank: done.iter().any(|s| s.rows > 0 && s.min_id < Self::FIRST),
            packed: Packed::new(done, Vec::new()),
            base,
            step,
            last: max,
        })
    }

    /// The ids of the rows from `from` on, those below [`ByValue::FIRST`] of the rows without a number.
    pub fn fill(&self, from: usize, out: &mut [u32]) {
        self.packed.fill_ids(from, out);
    }

    /// The id of row `row`.
    #[inline]
    pub fn id(&self, row: usize) -> u32 {
        self.packed.get_id(row)
    }

    /// The number of row `row`, when it has one.
    #[inline]
    pub fn get(&self, row: usize) -> Option<i64> {
        self.number(self.id(row))
    }

    /// The number of an id, when it is one's.
    #[inline(always)]
    pub fn number(&self, id: u32) -> Option<i64> {
        (id >= Self::FIRST).then(|| self.base.wrapping_add(self.step.wrapping_mul(i64::from(id))))
    }

    /// `(a, b)`: the number of an id is `a + b` times it.
    pub fn line(&self) -> (i64, i64) {
        (self.base, self.step)
    }

    /// The greatest id a number may have.
    pub fn last(&self) -> u32 {
        self.last
    }

    /// Rows a group of a sum of them takes before it is emptied ([`crate::SumScan`]).
    pub fn rows_a_word(&self) -> u64 {
        crate::sums::part_rows(u64::from(self.last))
    }

    /// Whether some row has no number.
    pub fn blank(&self) -> bool {
        self.blank
    }

    /// The column, and what its sums read its ids as.
    pub fn summed(&self) -> (&Packed, crate::IdValues<'_>) {
        let vals = crate::IdValues::Affine {
            first: Self::FIRST,
            base: self.base,
            step: self.step,
        };
        (&self.packed, vals)
    }

    pub fn bytes(&self) -> usize {
        Self::bytes_for(self.packed.rows())
    }
}

/// Ids being written in fields of one width.
struct Packer {
    width: u8,
    per: usize,
    base: u32,
    words: Vec<u64>,
    word: u64,
    /// Fields in `word`.
    held: usize,
    len: usize,
}

impl Packer {
    /// For ids of `base..=max`.
    fn new(base: u32, max: u32) -> Packer {
        let need = 32 - max.saturating_sub(base).leading_zeros();
        let width = WIDTHS.into_iter().find(|w| u32::from(*w) >= need).unwrap_or(32);
        Packer {
            width,
            per: 64 / usize::from(width),
            base,
            words: Vec::new(),
            word: 0,
            held: 0,
            len: 0,
        }
    }

    /// With the fields of `ids`, a part of the segment `seg`.
    fn like(ids: &Ids, seg: &Segment) -> Packer {
        match ids {
            Ids::Bits { width, base, .. } if (1..=32).contains(width) => Packer {
                width: *width,
                per: 64 / usize::from(*width),
                ..Packer::new(*base, *base)
            },
            Ids::Bits { base, .. } => Packer::new(*base, *base),
            Ids::Seq { first } => {
                let last = first.saturating_add(u32::try_from(seg.rows).unwrap_or(u32::MAX));
                Packer::new(*first, last)
            }
        }
    }

    #[inline]
    fn push(&mut self, id: u32) {
        let shift = self.held.wrapping_mul(usize::from(self.width)) as u32;
        self.word |= u64::from(id.wrapping_sub(self.base)).wrapping_shl(shift);
        self.held += 1;
        self.len += 1;
        if self.held == self.per {
            self.words.push(self.word);
            (self.word, self.held) = (0, 0);
        }
    }

    fn finish(mut self) -> Ids {
        if self.held > 0 {
            self.words.push(self.word);
        }
        self.words.shrink_to_fit();
        Ids::Bits {
            width: self.width,
            base: self.base,
            words: self.words,
        }
    }
}

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;

//! A column's compressed segments with only some of its rows: what a role keeps of a table
//! (`docs/storage-engine.md`, "Row-level security"). The rows stay in their order and keep their
//! data ids, so what the column knows of its ids (values, an affine encoding) still holds; no
//! trace of the rows left out remains in the segments.
//! Role: filter column row (fast-path)

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::packed::{Col, Ids, Packed, Run, SegData, Segment};
use crate::pool;

/// Rows read at a time.
const BLOCK: usize = 2048;

/// Rows a task reads for the codes of those kept ([`RowSet::codes_of`]).
const GATHERED: usize = 1 << 17;

/// Rows of one segment made of codes ([`RowSet::segments_of_codes`]).
const CODE_ROWS: usize = 1 << 20;

/// Fewest rows a run holds on average for its segment to stay run-length encoded.
const MIN_RUN: usize = 4;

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

    /// The rows from `start` on that `ok` keeps.
    pub(crate) fn note(&self, start: usize, ok: &[bool]) {
        let end = start.saturating_add(ok.len());
        if !start.is_multiple_of(BLOCK) || end > self.rows || (ok.len() != BLOCK && end != self.rows) {
            self.spoiled.store(true, Ordering::Relaxed);
            return;
        }
        // (the words of a block without a row are zeros already: whoever notes it notes the same)
        if ok.iter().any(|x| *x) {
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
        let words: Vec<u64> = self.words.iter().map(|w| w.load(Ordering::Relaxed)).collect();
        Some(RowSet {
            rows: self.rows,
            kept: words.iter().map(|w| w.count_ones() as usize).sum(),
            words,
        })
    }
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
        RowSet {
            rows: mask.len(),
            kept: words.iter().map(|w| w.count_ones() as usize).sum(),
            words,
        }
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
    pub(crate) fn fill(&self, start: usize, ok: &mut [bool]) -> bool {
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
        let parts = pool::map(self.rows.div_ceil(GATHERED), |i| {
            let from = i.saturating_mul(GATHERED);
            let to = from.saturating_add(GATHERED).min(self.rows);
            let mut out = Vec::with_capacity(self.count(from, to));
            let (mut rows, mut codes) = (Vec::with_capacity(BLOCK), Vec::with_capacity(BLOCK));
            for start in (from..to).step_by(BLOCK) {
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
        let parts: Vec<&[u32]> = codes.chunks(CODE_ROWS).collect();
        let done = pool::map(parts.len(), |i| {
            let part = parts.get(i)?;
            let max = part.iter().copied().max().unwrap_or(0).checked_add(shift)?;
            let mut out = Packer::new(shift, max);
            self.select(i.saturating_mul(CODE_ROWS), part, &mut |c| {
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
            SegData::Rle { runs, .. } if kept / runs.len().max(1) < MIN_RUN => {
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

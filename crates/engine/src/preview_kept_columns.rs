//! The columns of a table kept between sessions ([`super`]), as the store holds them: the words of each
//! segment of codes, the numbers eight bytes each and the texts block by block, so that reading a column back is
//! reading bytes (gap G904). Its small dictionaries hold their values one by one, each with its kind.
//!
//! Role: serialize table column
//!
//! Everything read is hostile: a count is checked against the bytes left before room is made for it, and a
//! column is made ([`Raw::made`]) only once the file's CRC-32 was that of what was read.

use std::io::{Read, Write};

use bicraft_scan::{Ids, Run, SegData, Segment};
use bicraft_vertipaq::{CellValue, NumberKind, NumberPool, TextPool};

use super::super::crc_file::{In, Out};
use super::super::store::{Codes, ColData, Derived, Held, SEGMENT, Values};

/// Bytes read or written at once.
const PIECE: usize = 1 << 18;
/// The texts of a block, and the bytes after which it ends.
const BLOCK_TEXTS: usize = 1 << 16;
const BLOCK_BYTES: usize = 1 << 24;

// how the values are written
const CELLS: u8 = 0;
const TEXTS: u8 = 1;
const NUMBERS: [(u8, NumberKind); 4] = [
    (2, NumberKind::Int),
    (3, NumberKind::Decimal),
    (4, NumberKind::Real),
    (5, NumberKind::DateTime),
];
// how the codes are written
const ONE_EACH: u8 = 0;
const SEGMENTS: u8 = 1;
// the forms of a segment
const FOLLOWING: u8 = 0;
const FIELDS: u8 = 1;
const RUNS: u8 = 2;

/// Bytes `column` takes in the file, about.
pub(super) fn bytes(column: &ColData) -> u64 {
    let codes = match column.codes.loaded_segments(column.values.len()) {
        Some(segments) => segments.iter().map(segment_bytes).sum(),
        None => column.codes.len().saturating_mul(width(column.values.len())),
    };
    codes.saturating_add(column.values.base_bytes()) as u64
}

fn segment_bytes(s: &Segment) -> usize {
    match &s.data {
        SegData::Plain(Ids::Bits { words, .. }) => words.len().saturating_mul(8),
        SegData::Plain(Ids::Seq { .. }) => 4,
        SegData::Rle { runs, .. } => runs.len().saturating_mul(8),
    }
}

/// Bytes of one code of a column of `values` values.
fn width(values: usize) -> usize {
    match values {
        0..=0x100 => 1,
        0x101..=0x1_0000 => 2,
        _ => 4,
    }
}

/// Writes `items` of `N` bytes each, many at once.
fn packed<W: Write, T, const N: usize>(
    w: &mut Out<W>,
    items: impl Iterator<Item = T>,
    of: impl Fn(T) -> [u8; N],
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(PIECE.saturating_add(N));
    for item in items {
        buf.extend_from_slice(&of(item));
        if buf.len() >= PIECE {
            w.bytes(&buf)?;
            buf.clear();
        }
    }
    w.bytes(&buf)
}

/// Writes `column`, of `rows` rows.
pub(super) fn write<W: Write>(w: &mut Out<W>, column: &ColData, rows: usize) -> std::io::Result<()> {
    if column.codes.len() != rows {
        return Err(std::io::Error::other("a column without its rows"));
    }
    let count = column.values.len();
    w.u64(count as u64)?;
    match column.values.held() {
        Held::Numbers(numbers) => {
            let kind = NUMBERS.iter().find(|(_, k)| *k == numbers.kind());
            w.bytes(&[kind.map_or(CELLS, |(code, _)| *code)])?;
            for piece in numbers.numbers().chunks(PIECE / 8) {
                w.bytes(piece.as_flattened())?;
            }
        }
        Held::Texts(texts) => {
            w.bytes(&[TEXTS])?;
            write_texts(w, texts)?;
        }
        Held::Cells => {
            w.bytes(&[CELLS])?;
            for v in column.values.cells() {
                write_cell(w, v.as_ref())?;
            }
        }
    }
    if let Some(segments) = column.codes.loaded_segments(count) {
        w.bytes(&[SEGMENTS])?;
        w.u64(segments.len() as u64)?;
        return segments.iter().try_for_each(|s| write_segment(w, s));
    }
    w.bytes(&[ONE_EACH])?;
    let (width, codes) = (width(count), column.codes.col());
    let (mut from, mut read, mut buf) = (0usize, Vec::new(), Vec::with_capacity(PIECE));
    while from < rows {
        let n = (rows - from).min(1 << 11);
        buf.clear();
        for code in codes.block(from, n, &mut read) {
            buf.extend(code.to_le_bytes().iter().take(width));
        }
        w.bytes(&buf)?;
        from = from.saturating_add(n);
    }
    Ok(())
}

fn write_cell<W: Write>(w: &mut Out<W>, v: &CellValue) -> std::io::Result<()> {
    let (tag, bytes) = match v {
        CellValue::Null => return w.bytes(&[0]),
        CellValue::Text(s) => {
            w.bytes(&[6])?;
            return w.str(s);
        }
        CellValue::Bool(b) => return w.bytes(&[5, u8::from(*b)]),
        CellValue::Int(n) => (1, n.to_le_bytes()),
        CellValue::Real(x) => (2, x.to_le_bytes()),
        CellValue::Decimal(n) => (3, n.to_le_bytes()),
        CellValue::DateTime(x) => (4, x.to_le_bytes()),
    };
    w.bytes(&[tag])?;
    w.bytes(&bytes)
}

/// The texts of `texts`, by blocks: how many, their bytes, where each ends in the block, then the bytes.
fn write_texts<W: Write>(w: &mut Out<W>, texts: &TextPool) -> std::io::Result<()> {
    let mut block = String::new();
    let mut ends: Vec<u32> = Vec::with_capacity(BLOCK_TEXTS.min(texts.len()));
    let mut left = texts.len();
    for text in texts.iter() {
        block.push_str(text);
        ends.push(u32::try_from(block.len()).map_err(|_| std::io::Error::other("a text too long"))?);
        left = left.saturating_sub(1);
        if left == 0 || ends.len() >= BLOCK_TEXTS || block.len() >= BLOCK_BYTES {
            w.u64(ends.len() as u64)?;
            w.u64(block.len() as u64)?;
            packed(w, ends.iter(), |end| end.to_le_bytes())?;
            w.bytes(block.as_bytes())?;
            ends.clear();
            block.clear();
        }
    }
    Ok(())
}

fn write_segment<W: Write>(w: &mut Out<W>, s: &Segment) -> std::io::Result<()> {
    w.u64(s.rows as u64)?;
    w.bytes(&s.min_id.to_le_bytes())?;
    w.bytes(&s.max_id.to_le_bytes())?;
    match &s.data {
        SegData::Plain(Ids::Seq { .. }) => w.bytes(&[FOLLOWING]),
        SegData::Plain(Ids::Bits { width, words, .. }) => {
            w.bytes(&[FIELDS, *width])?;
            packed(w, words.iter(), |word| word.to_le_bytes())
        }
        SegData::Rle { runs, .. } => {
            if runs.iter().any(|r| r.packed) {
                return Err(std::io::Error::other("a segment no load makes"));
            }
            w.bytes(&[RUNS])?;
            w.u64(runs.len() as u64)?;
            packed(w, runs.iter(), |r| {
                (u64::from(r.id) << 32 | u64::from(r.len)).to_le_bytes()
            })
        }
    }
}

/// A column as the file has it.
pub(super) struct Raw {
    count: usize,
    values: RawValues,
    codes: RawCodes,
}

enum RawValues {
    Cells(Vec<CellValue>),
    Texts(Vec<(Vec<u8>, Vec<u32>)>),
    Numbers(NumberPool),
}

enum RawCodes {
    /// One a row, each of `width` bytes.
    Each(Vec<u8>, usize),
    Segments(Vec<Segment>),
}

/// `n` items of `N` bytes, whose bytes are left in the file.
fn items<const N: usize, T>(r: &mut In<impl Read>, n: usize, of: impl Fn([u8; N]) -> T) -> Option<Vec<T>> {
    let mut left = n.checked_mul(N)?;
    if left as u64 > r.left() {
        return None;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(n).ok()?;
    let mut buf = vec![0u8; left.min(PIECE.next_multiple_of(N))];
    while left > 0 {
        let b = buf.get_mut(..left.min(PIECE.next_multiple_of(N)))?;
        r.bytes(b)?;
        left = left.saturating_sub(b.len());
        out.extend(b.as_chunks::<N>().0.iter().map(|item| of(*item)));
    }
    Some(out)
}

/// The next `n` bytes of the file.
fn some_bytes(r: &mut In<impl Read>, n: usize) -> Option<Vec<u8>> {
    if n as u64 > r.left() {
        return None;
    }
    let mut out = vec![0u8; n];
    r.bytes(&mut out)?;
    Some(out)
}

/// The next column, of `rows` rows.
pub(super) fn read(r: &mut In<impl Read>, rows: usize) -> Option<Raw> {
    let count = r.count(1).filter(|n| *n > 0)?;
    let [form] = r.array()?;
    let values = match form {
        CELLS => RawValues::Cells(read_cells(r, count)?),
        TEXTS => RawValues::Texts(read_texts(r, count.checked_sub(1)?)?),
        _ => {
            let (_, kind) = NUMBERS.iter().find(|(code, _)| *code == form)?;
            let n = count.checked_sub(1)?;
            if n.checked_mul(8)? as u64 > r.left() {
                return None;
            }
            let mut numbers = vec![[0u8; 8]; n];
            for piece in numbers.chunks_mut(PIECE / 8) {
                r.bytes(piece.as_flattened_mut())?;
            }
            RawValues::Numbers(NumberPool::of_bytes(*kind, numbers))
        }
    };
    let codes = match r.array()? {
        [ONE_EACH] => {
            let width = width(count);
            RawCodes::Each(some_bytes(r, rows.checked_mul(width)?)?, width)
        }
        [SEGMENTS] => {
            let n = r.count(17)?;
            let mut segments = Vec::with_capacity(n);
            let mut left = rows;
            for _ in 0..n {
                let s = read_segment(r)?;
                left = left.checked_sub(s.rows)?;
                segments.push(s);
            }
            if left > 0 {
                return None;
            }
            RawCodes::Segments(segments)
        }
        _ => return None,
    };
    Some(Raw { count, values, codes })
}

fn read_cells(r: &mut In<impl Read>, count: usize) -> Option<Vec<CellValue>> {
    // a value takes more room in memory than its byte in a damaged file: grown as it is read
    let mut values = Vec::with_capacity(count.min(1 << 16));
    for i in 0..count {
        let [tag] = r.array::<1>()?;
        let v = match tag {
            0 => CellValue::Null,
            1 => CellValue::Int(i64::from_le_bytes(r.array()?)),
            2 => CellValue::Real(f64::from_le_bytes(r.array()?)),
            3 => CellValue::Decimal(i64::from_le_bytes(r.array()?)),
            4 => CellValue::DateTime(f64::from_le_bytes(r.array()?)),
            5 => CellValue::Bool(r.array::<1>()? != [0]),
            6 => CellValue::Text(r.str()?),
            _ => return None,
        };
        // code 0 is the blank, and only it
        if (i == 0) != (v == CellValue::Null) {
            return None;
        }
        values.push(v);
    }
    Some(values)
}

fn read_texts(r: &mut In<impl Read>, count: usize) -> Option<Vec<(Vec<u8>, Vec<u32>)>> {
    let mut blocks = Vec::new();
    let mut left = count;
    while left > 0 {
        let n = r.count(4).filter(|n| *n > 0)?;
        let bytes = r.count(1)?;
        left = left.checked_sub(n)?;
        let ends = items(r, n, u32::from_le_bytes)?;
        blocks.push((some_bytes(r, bytes)?, ends));
    }
    Some(blocks)
}

fn read_segment(r: &mut In<impl Read>) -> Option<Segment> {
    let rows = usize::try_from(r.u64()?).ok()?;
    if rows == 0 || rows > SEGMENT.get() {
        return None;
    }
    let min_id = u32::from_le_bytes(r.array()?);
    let max_id = u32::from_le_bytes(r.array()?);
    let data = match r.array()? {
        [FOLLOWING] => SegData::Plain(Ids::Seq { first: min_id }),
        [FIELDS] => {
            let [width] = r.array()?;
            let per = 64usize.checked_div(usize::from(width)).filter(|_| width <= 32)?;
            let words = items(r, rows.div_ceil(per), u64::from_le_bytes)?;
            // (nothing past the fields, nor past the last row)
            let bits = |fields: usize| fields.saturating_mul(usize::from(width));
            let past = |word: u64, bits: usize| u32::try_from(bits).ok().and_then(|b| word.checked_shr(b));
            let rest = rows - (rows - 1) / per * per;
            let all = words.iter().fold(0, |all, word| all | word);
            if past(all, bits(per)).unwrap_or(0) != 0 || past(*words.last()?, bits(rest)).unwrap_or(0) != 0 {
                return None;
            }
            SegData::Plain(Ids::Bits {
                width,
                base: min_id,
                words,
            })
        }
        [RUNS] => {
            let n = r.count(8)?;
            let mut start = 0u32;
            let mut runs = Vec::with_capacity(n);
            for run in items(r, n, u64::from_le_bytes)? {
                let len = run as u32;
                runs.push(Run {
                    start,
                    len,
                    id: (run >> 32) as u32,
                    packed: false,
                });
                start = start.checked_add(len).filter(|_| len > 0)?;
            }
            if start as usize != rows {
                return None;
            }
            SegData::Rle {
                runs,
                sub: Ids::Seq { first: 0 },
            }
        }
        _ => return None,
    };
    Some(Segment {
        rows,
        data,
        min_id,
        max_id,
    })
}

impl Raw {
    /// The column, held as a load holds it; `None` when some code is no value's or some text is not one.
    pub(super) fn made(self) -> Option<ColData> {
        let values = match self.values {
            RawValues::Cells(cells) => cells.into(),
            RawValues::Numbers(numbers) => Values::numbered(numbers),
            RawValues::Texts(blocks) => {
                let blocks: Vec<_> = blocks
                    .into_iter()
                    .map(|b| std::sync::Mutex::new(Some(b)))
                    .collect();
                let text = |i: usize| {
                    let mut block = blocks
                        .get(i)?
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let (bytes, ends) = block.take()?;
                    Some((String::from_utf8(bytes).ok()?, ends))
                };
                let texts = bicraft_scan::pool::map(blocks.len(), text)?;
                let texts = texts.into_iter().collect::<Option<Vec<_>>>()?;
                Values::pooled(&std::sync::Arc::new(TextPool::of_blocks(texts)?))
            }
        };
        let codes = match self.codes {
            RawCodes::Segments(segments) => Codes::from_loaded_segments(segments, self.count)?,
            RawCodes::Each(bytes, width) => {
                let code = |b: &[u8]| b.iter().rev().fold(0u32, |x, byte| (x << 8) | u32::from(*byte));
                let codes: Vec<u32> = bytes.chunks_exact(width).map(code).collect();
                if codes.iter().any(|c| *c as usize >= self.count) {
                    return None;
                }
                Codes::Plain(codes)
            }
        };
        let column = ColData {
            codes,
            values,
            derived: Derived::default(),
        };
        Some(column.into_loaded())
    }
}

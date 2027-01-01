//! The rows of a column of BIcraft's data file (version 2), some thousands at a time: each piece is made, compressed, read
//! back and decompressed by itself, so that several threads do as many at once (gap G438).
//!
//! Role: compress column (streaming)
//!
//! | First byte | The rows of the piece |
//! |---|---|
//! | 0 | the tagged cells of version 1 |
//! | 1, 3 | whole numbers, fixed decimals ×10 000: blanks, the least (`i64`), the bytes of each over it (`u8`, 0 to 8), then those bytes |
//! | 2, 4 | doubles, dates: blanks, then the eight bytes of each |
//! | 6 | texts: the length of each in four bytes, all ones for a blank, then the texts |
//! | 7 | few values: how many there are (`u32`), the bytes of a code (`u8`, 1 or 2), the code of each row, 0 for a blank, then the values as the rows of a piece of another kind |
//!
//! *Blanks* is 0 when there is none, else 1 and a byte a row. Numbers of several bytes are written byte by byte: the lowest
//! of every row, then the next. What follows one another is then alike, which compresses better and sooner.

use std::collections::HashMap;

use bicraft_vertipaq::{CellRef, CodedColumn, GrowingColumn, KeptRows, OverLeast, Rows, TextRows};

use super::{Reader, bad, on_pool, put_cells, read_cells, refused};
use crate::Error;

const CELLS: u8 = 0;
const INT: u8 = 1;
const REAL: u8 = 2;
const DECIMAL: u8 = 3;
const DATE: u8 = 4;
const TEXTS: u8 = 6;
const FEW: u8 = 7;

/// How hard the compressor looks for what repeats: past this it takes several times as long for a few hundredths.
const LEVEL: u8 = 4;

/// Some rows, compressed.
#[derive(Debug, Clone)]
pub(super) struct Piece {
    pub bytes: Vec<u8>,
    /// Their bytes once decompressed.
    pub raw: u64,
}

impl Piece {
    /// Its bytes, and those once decompressed.
    pub fn sizes(&self) -> (u64, u64) {
        (self.bytes.len() as u64, self.raw)
    }
}

/// The `n` rows of `rows` from `from` on.
pub(super) fn pack(rows: &CodedColumn, from: usize, n: usize) -> Result<Piece, Error> {
    let mut raw = Vec::new();
    let n = n.min(rows.len().saturating_sub(from));
    let mut codes = vec![0u32; n];
    rows.codes().copy_to(from, &mut codes);
    match few(&codes, rows.distinct_len()) {
        Some((values, own)) => {
            raw.push(FEW);
            raw.extend_from_slice(&(values.len() as u32).to_le_bytes());
            if values.len() < 256 {
                raw.push(1);
                raw.extend(own.iter().map(|c| *c as u8));
            } else {
                raw.push(2);
                by_bytes(&mut raw, 2, &own, |c| u64::from(*c));
            }
            put(&mut raw, rows, &values)?;
        }
        None => put(&mut raw, rows, &codes)?,
    }
    Ok(Piece {
        raw: raw.len() as u64,
        bytes: miniz_oxide::deflate::compress_to_vec(&raw, LEVEL),
    })
}

/// The codes in `codes` but the blank's, in the order they come, and the place of each row's among them, from 1 on: when
/// they are few beside the rows. `of`: the codes there may be.
fn few(codes: &[u32], of: usize) -> Option<(Vec<u32>, Vec<u16>)> {
    let most = (codes.len() / 4).min(usize::from(u16::MAX));
    let (mut values, mut own) = (Vec::new(), Vec::with_capacity(codes.len()));
    let mut place = |code: u32, known: Option<u16>| -> Option<(u16, bool)> {
        if let Some(at) = known {
            return Some((at, false));
        }
        values.push(code);
        (values.len() <= most).then_some((values.len() as u16, true))
    };
    if of <= 1 << 16 {
        let mut places = vec![0u16; of];
        for code in codes {
            let Some(slot) = places.get_mut(*code as usize).filter(|_| *code != 0) else {
                own.push(0);
                continue;
            };
            let (at, new) = place(*code, Some(*slot).filter(|at| *at != 0))?;
            if new {
                *slot = at;
            }
            own.push(at);
        }
    } else {
        let mut places: HashMap<u32, u16> = HashMap::new();
        for code in codes {
            if *code == 0 {
                own.push(0);
                continue;
            }
            let (at, new) = place(*code, places.get(code).copied())?;
            if new {
                places.insert(*code, at);
            }
            own.push(at);
        }
    }
    Some((values, own))
}

/// The values of `codes`, in the narrowest form that holds them.
fn put(out: &mut Vec<u8>, rows: &CodedColumn, codes: &[u32]) -> Result<(), Error> {
    let value = |code: &u32| rows.value(*code).unwrap_or(CellRef::Null);
    let kind = codes.iter().map(value).find(|v| !matches!(v, CellRef::Null));
    fn all<'c, T: Default>(
        cells: impl Iterator<Item = CellRef<'c>>,
        of: impl Fn(CellRef<'c>) -> Option<T>,
    ) -> Option<(Vec<T>, Vec<bool>)> {
        let mut blank = Vec::with_capacity(cells.size_hint().0);
        let values = cells.map(|v| {
            blank.push(matches!(v, CellRef::Null));
            match v {
                CellRef::Null => Some(T::default()),
                v => of(v),
            }
        });
        let values = values.collect::<Option<Vec<T>>>()?;
        Some((values, blank))
    }
    let cells = codes.iter().map(value);
    let whole = |out: &mut Vec<u8>, tag: u8, (numbers, blank): (Vec<i64>, Vec<bool>)| {
        out.push(tag);
        put_blanks(out, &blank);
        let held = || numbers.iter().zip(&blank).filter(|(_, b)| !**b).map(|(n, _)| *n);
        let (least, most) = (held().min().unwrap_or(0), held().max().unwrap_or(0));
        let bits = u64::BITS - most.abs_diff(least).leading_zeros();
        let width = bits.div_ceil(8) as u8;
        out.extend_from_slice(&least.to_le_bytes());
        out.push(width);
        let over: Vec<u64> = numbers
            .iter()
            .zip(&blank)
            .map(|(n, b)| if *b { 0 } else { n.wrapping_sub(least) as u64 })
            .collect();
        by_bytes(out, width, &over, |n| *n);
    };
    let real = |out: &mut Vec<u8>, tag: u8, (bits, blank): (Vec<u64>, Vec<bool>)| {
        out.push(tag);
        put_blanks(out, &blank);
        by_bytes(out, 8, &bits, |n| *n);
    };
    let done = match kind {
        Some(CellRef::Int(_)) => all(cells, |v| match v {
            CellRef::Int(n) => Some(n),
            _ => None,
        })
        .map(|rows| whole(out, INT, rows)),
        Some(CellRef::Decimal(_)) => all(cells, |v| match v {
            CellRef::Decimal(n) => Some(n),
            _ => None,
        })
        .map(|rows| whole(out, DECIMAL, rows)),
        Some(CellRef::Real(_)) => all(cells, |v| match v {
            CellRef::Real(x) => Some(x.to_bits()),
            _ => None,
        })
        .map(|rows| real(out, REAL, rows)),
        Some(CellRef::DateTime(_)) => all(cells, |v| match v {
            CellRef::DateTime(x) => Some(x.to_bits()),
            _ => None,
        })
        .map(|rows| real(out, DATE, rows)),
        Some(CellRef::Text(_)) => {
            let texts = all(cells, |v| match v {
                // (as long as the mark of a blank: told by its cell)
                CellRef::Text(t) if t.len() < u32::MAX as usize => Some(t),
                _ => None,
            });
            texts.map(|(texts, blank)| {
                out.push(TEXTS);
                let len = |(t, blank): (&&str, &bool)| if *blank { u32::MAX } else { t.len() as u32 };
                let lens: Vec<u32> = texts.iter().zip(&blank).map(len).collect();
                by_bytes(out, 4, &lens, |n| u64::from(*n));
                texts.iter().for_each(|t| out.extend_from_slice(t.as_bytes()));
            })
        }
        _ => None,
    };
    if done.is_none() {
        out.push(CELLS);
        put_cells(out, rows, codes)?;
    }
    Ok(())
}

fn put_blanks(out: &mut Vec<u8>, blank: &[bool]) {
    let any = blank.contains(&true);
    out.push(u8::from(any));
    if any {
        out.extend(blank.iter().map(|b| u8::from(*b)));
    }
}

/// The `width` low bytes of each number, the lowest of them all first.
fn by_bytes<T>(out: &mut Vec<u8>, width: u8, numbers: &[T], of: impl Fn(&T) -> u64) {
    for byte in 0..u32::from(width) {
        out.extend(numbers.iter().map(|n| (of(n) >> (8 * byte)) as u8));
    }
}

/// Numbers written by [`by_bytes`].
fn numbers(r: &mut Reader<'_>, rows: usize, width: u8) -> Result<Vec<u64>, Error> {
    if width > 8 {
        return Err(bad("the bytes of a number"));
    }
    // (read before room is made for them: a file may say any number of rows)
    let bytes = r.take(rows.saturating_mul(usize::from(width)))?;
    let mut out = vec![0u64; rows];
    for (byte, all) in (0u32..).zip(bytes.chunks_exact(rows.max(1))) {
        for (n, b) in out.iter_mut().zip(all) {
            *n |= u64::from(*b) << (8 * byte);
        }
    }
    Ok(out)
}

/// The blanks among `rows` rows; none when there are none.
fn blanks(r: &mut Reader<'_>, rows: usize) -> Result<Vec<bool>, Error> {
    match r.u8()? {
        0 => Ok(Vec::new()),
        1 => Ok(r.take(rows)?.iter().map(|b| *b != 0).collect()),
        _ => Err(bad("blanks")),
    }
}

/// The rows of a piece, decompressed.
pub(super) enum Read {
    Rows(Rows),
    Kept(KeptRows),
    /// Of several kinds, or kinds that are not held so.
    Column(Box<GrowingColumn>),
}

impl Read {
    pub fn append_to(self, column: &mut GrowingColumn) -> Result<(), Error> {
        match self {
            Read::Rows(rows) => column.append_later(rows, &on_pool),
            Read::Kept(rows) => column.append_kept(rows, &on_pool),
            Read::Column(rows) => rows
                .finish(&on_pool)
                .and_then(|rows| column.append_coded_later(rows, &on_pool)),
        }
        .map_err(refused)
    }
}

/// The `rows` rows of a piece of `raw` bytes once decompressed, its texts of at most `cell` bytes.
pub(super) fn unpack(bytes: &[u8], raw: u64, rows: usize, cell: usize) -> Result<Read, Error> {
    let raw = usize::try_from(raw).map_err(|_| bad("a piece too large"))?;
    let made = miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, raw);
    let made = made.map_err(|_| bad("rows that do not decompress"))?;
    if made.len() != raw {
        return Err(bad("rows cut short"));
    }
    let mut r = Reader::of(&made);
    let read = read(&mut r, rows, cell)?;
    match r.ended()? {
        true => Ok(read),
        false => Err(bad("bytes after the rows")),
    }
}

fn read(r: &mut Reader<'_>, rows: usize, cell: usize) -> Result<Read, Error> {
    let tag = r.u8()?;
    if tag != FEW {
        return plain(r, tag, rows, cell);
    }
    let count = r.u32()? as usize;
    // (the writer's own rule: a file cannot ask for more room than its rows take)
    if count > rows {
        return Err(bad("more values than rows"));
    }
    let width = r.u8()?;
    let codes = match width {
        1 => OverLeast::One(r.take(rows)?.to_vec()),
        2 => OverLeast::Two(numbers(r, rows, 2)?.into_iter().map(|n| n as u16).collect()),
        _ => return Err(bad("the bytes of a code")),
    };
    let code = |at: usize| match &codes {
        OverLeast::One(c) => c.get(at).map_or(0, |c| u32::from(*c)),
        OverLeast::Two(c) => c.get(at).map_or(0, |c| u32::from(*c)),
        OverLeast::Four(c) => c.get(at).copied().unwrap_or(0),
    };
    let none = || bad("a code without a value");
    let tag = r.u8()?;
    match plain(r, tag, count, cell)? {
        Read::Rows(Rows::Texts(texts)) if texts.texts().len() == count => {
            if let Some(kept) = KeptRows::of_few_texts(texts.texts(), codes.clone()) {
                return Ok(Read::Kept(kept));
            }
            // (few rows, which are looked up one by one)
            let of: Vec<&str> = texts.texts().collect();
            let mut out = TextRows::with_capacity(rows);
            for at in 0..rows {
                match (code(at) as usize).checked_sub(1) {
                    None => out.push_blank(),
                    Some(place) => {
                        if !out.push(of.get(place).ok_or_else(none)?) {
                            return Err(Error::LimitExceeded("texts over 4 GiB".into()));
                        }
                    }
                }
            }
            Ok(Read::Rows(Rows::Texts(out)))
        }
        Read::Rows(Rows::Texts(_)) => Err(bad("a value twice")),
        Read::Rows(values) => KeptRows::of_few_indexed(values, codes)
            .map(Read::Kept)
            .ok_or_else(none),
        Read::Column(values) => {
            let values = values.finish(&on_pool).map_err(refused)?;
            // (the blank is the first of a column's own values, which these then follow)
            if values.distinct_len() != count.saturating_add(1) {
                return Err(bad("a value twice"));
            }
            let codes = (0..rows).map(code).collect();
            let all = CodedColumn::from_codes(values.distinct().iter().skip(1).cloned().collect(), codes);
            let mut column = GrowingColumn::default();
            column
                .append_coded_later(all.map_err(refused)?, &on_pool)
                .map_err(refused)?;
            Ok(Read::Column(Box::new(column)))
        }
        Read::Kept(_) => Err(bad("values in values")),
    }
}

/// The rows of a piece whose first byte was `tag`, each with its value.
fn plain(r: &mut Reader<'_>, tag: u8, rows: usize, cell: usize) -> Result<Read, Error> {
    Ok(Read::Rows(match tag {
        INT | DECIMAL => {
            let blank = blanks(r, rows)?;
            let least = r.u64()? as i64;
            let width = r.u8()?;
            let over = numbers(r, rows, width)?;
            let of = over.into_iter().map(|n| least.wrapping_add(n as i64)).collect();
            match tag {
                INT => Rows::Int(of, blank),
                _ => Rows::Decimal(of, blank),
            }
        }
        REAL | DATE => {
            let blank = blanks(r, rows)?;
            let of = numbers(r, rows, 8)?.into_iter().map(f64::from_bits).collect();
            match tag {
                REAL => Rows::Real(of, blank),
                _ => Rows::DateTime(of, blank),
            }
        }
        TEXTS => {
            let lens = numbers(r, rows, 4)?;
            let mut out = TextRows::with_capacity(rows);
            for len in lens {
                if len == u64::from(u32::MAX) {
                    out.push_blank();
                    continue;
                }
                let len = usize::try_from(len).unwrap_or(usize::MAX);
                if len > cell {
                    return Err(Error::LimitExceeded(format!(
                        "bicraft data file: a text of {len} bytes"
                    )));
                }
                let t = std::str::from_utf8(r.take(len)?).map_err(|_| bad("text is not UTF-8"))?;
                if !out.push(t) {
                    return Err(Error::LimitExceeded("texts over 4 GiB".into()));
                }
            }
            Rows::Texts(out.shared())
        }
        CELLS => {
            let mut column = GrowingColumn::default();
            read_cells(r, rows, cell, &mut column)?;
            return Ok(Read::Column(Box::new(column)));
        }
        _ => return Err(bad("a kind of rows")),
    }))
}

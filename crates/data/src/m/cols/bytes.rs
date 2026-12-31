//! A column's cells as bytes, for the rows a query sets aside in a temporary file (G50;
//! docs/formats/data-sources.md, *Rows set aside on the disk*).
//!
//! Role: write table column (streaming)
//!
//! The cells come back as they were, the kind of each number included: tags, bits and texts are written as they are
//! held, the bits less the smallest of them and in as few bytes as the largest needs. A value that has no cell
//! ([`tag::ODD`]) stays in memory beside the bytes.

use std::sync::Arc;

use super::{Builder, Cells, Flat, Tags, tag};

/// How the texts are written.
const NO_TEXT: u8 = 0;
/// The column's buffer, and where each text is in it: texts that repeat are there once.
const PLACED: u8 = 1;
/// The texts one after the other, and their lengths.
const IN_TURN: u8 = 2;

fn put_fixed<const W: usize>(out: &mut Vec<u8>, values: impl Iterator<Item = u64>) {
    for v in values {
        if let Some(b) = v.to_le_bytes().first_chunk::<W>() {
            out.extend_from_slice(b);
        }
    }
}

/// Appends `values`: the smallest, how many low bytes none has, how many are left, then these.
fn put_numbers(out: &mut Vec<u8>, values: &[u64]) {
    let least = values.iter().copied().min().unwrap_or(0);
    let used = values.iter().fold(0u64, |u, v| u | v.wrapping_sub(least));
    let low = if used == 0 { 0 } else { used.trailing_zeros() / 8 };
    let width = (64 - (used >> (low * 8)).leading_zeros()).div_ceil(8);
    out.extend_from_slice(&least.to_le_bytes());
    out.push(low as u8);
    out.push(width as u8);
    out.reserve(values.len().saturating_mul(width as usize));
    let of = values.iter().map(|v| v.wrapping_sub(least) >> (low * 8));
    match width {
        0 => {}
        1 => put_fixed::<1>(out, of),
        2 => put_fixed::<2>(out, of),
        3 => put_fixed::<3>(out, of),
        4 => put_fixed::<4>(out, of),
        5 => put_fixed::<5>(out, of),
        6 => put_fixed::<6>(out, of),
        7 => put_fixed::<7>(out, of),
        _ => put_fixed::<8>(out, of),
    }
}

/// What is left to read.
struct Bytes<'b>(&'b [u8]);

impl<'b> Bytes<'b> {
    fn take(&mut self, n: usize) -> Option<&'b [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn number(&mut self) -> Option<u64> {
        self.take(8)?.first_chunk::<8>().map(|b| u64::from_le_bytes(*b))
    }

    fn size(&mut self) -> Option<usize> {
        usize::try_from(self.number()?).ok()
    }

    fn fixed<const W: usize>(&mut self, n: usize, least: u64, low: u32) -> Option<Vec<u64>> {
        let (chunks, _) = self.take(n.checked_mul(W)?)?.as_chunks::<W>();
        let one = |c: &[u8; W]| {
            let mut whole = [0u8; 8];
            if let Some(b) = whole.first_chunk_mut::<W>() {
                *b = *c;
            }
            (u64::from_le_bytes(whole) << low).wrapping_add(least)
        };
        Some(chunks.iter().map(one).collect())
    }

    /// `n` numbers [`put_numbers`] wrote.
    fn numbers(&mut self, n: usize) -> Option<Vec<u64>> {
        let least = self.number()?;
        let low = u32::from(self.byte()?.min(7)) * 8;
        match self.byte()? {
            0 => Some(vec![least; n]),
            1 => self.fixed::<1>(n, least, low),
            2 => self.fixed::<2>(n, least, low),
            3 => self.fixed::<3>(n, least, low),
            4 => self.fixed::<4>(n, least, low),
            5 => self.fixed::<5>(n, least, low),
            6 => self.fixed::<6>(n, least, low),
            7 => self.fixed::<7>(n, least, low),
            8 => self.fixed::<8>(n, least, low),
            _ => None,
        }
    }
}

impl Flat {
    /// Its cells as bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match &self.tags {
            Tags::All(t) => out.extend_from_slice(&[0, *t]),
            Tags::Each(tags) => {
                out.push(1);
                out.extend_from_slice(tags);
            }
        }
        let some = match &self.tags {
            Tags::All(t) => *t == tag::TEXT,
            Tags::Each(tags) => tags.contains(&tag::TEXT),
        };
        if !some {
            out.push(NO_TEXT);
            put_numbers(&mut out, &self.bits);
            return out;
        }
        if self.text.len() <= self.text_bytes() {
            out.push(PLACED);
            out.extend_from_slice(&(self.text.len() as u64).to_le_bytes());
            out.extend_from_slice(self.text.as_bytes());
            put_numbers(&mut out, &self.bits);
            return out;
        }
        out.push(IN_TURN);
        let view = self.view();
        let is = |row: usize| view.tag(row) == tag::TEXT;
        let lengths: Vec<u64> = (0..self.bits.len())
            .map(|row| {
                if is(row) {
                    view.text(row).len() as u64
                } else {
                    view.bits(row)
                }
            })
            .collect();
        put_numbers(&mut out, &lengths);
        for row in (0..self.bits.len()).filter(|&row| is(row)) {
            out.extend_from_slice(view.text(row).as_bytes());
        }
        out
    }

    /// The `rows` cells of `bytes`; `None` when these are not what [`Self::to_bytes`] gave.
    pub fn from_bytes(bytes: &[u8], rows: usize) -> Option<Self> {
        let mut from = Bytes(bytes);
        let tags = match from.byte()? {
            0 => Tags::All(from.byte()?),
            _ => Tags::Each(from.take(rows)?.to_vec()),
        };
        let text = |b: &[u8]| Some(Arc::new(std::str::from_utf8(b).ok()?.to_string()));
        match from.byte()? {
            NO_TEXT => Some(Flat::new(tags, from.numbers(rows)?, Arc::default())),
            PLACED => {
                let len = from.size()?;
                let text = text(from.take(len)?)?;
                Some(Flat::new(tags, from.numbers(rows)?, text))
            }
            IN_TURN => {
                let mut bits = from.numbers(rows)?;
                let mut at = 0usize;
                for (row, b) in bits.iter_mut().enumerate() {
                    let is = match &tags {
                        Tags::All(t) => *t == tag::TEXT,
                        Tags::Each(tags) => tags.get(row) == Some(&tag::TEXT),
                    };
                    if is {
                        let len = usize::try_from(*b).ok()?;
                        *b = super::span(at, len)?;
                        at = at.checked_add(len)?;
                    }
                }
                Some(Flat::new(tags, bits, text(from.take(at)?)?))
            }
            _ => None,
        }
    }
}

/// `rows` whole numbers as cells.
pub(crate) fn whole_numbers(rows: impl Iterator<Item = u64>) -> Cells {
    let mut out = Builder::default();
    for n in rows {
        out.put(tag::DOUBLE, (n as f64).to_bits());
    }
    Cells::new(Arc::new(out.finish()), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::cols::Joined;
    use crate::m::value::Value;

    /// Cells of every kind, alone or mixed, come back the same: values, tags and texts.
    #[test]
    fn cells_read_back_are_those_written() {
        let long = "é".repeat(300);
        let kinds: Vec<Vec<Value>> = vec![
            vec![Value::Null],
            vec![Value::Logical(true), Value::Logical(false)],
            vec![
                Value::num(0.0),
                Value::num(-0.0),
                Value::num(1e300),
                Value::num(f64::NAN),
            ],
            vec![Value::num(3.0), Value::num(1024.0)],
            vec![Value::Date(-5), Value::Date(i64::MAX), Value::Date(i64::MIN)],
            vec![Value::DateTime(1), Value::Time(2), Value::Duration(-3)],
            vec![Value::text(""), Value::text("a"), Value::text(long.as_str())],
            vec![Value::list(vec![Value::Null])],
        ];
        for mix in 0..(1usize << kinds.len()) {
            let of: Vec<&Value> = (0..)
                .zip(&kinds)
                .filter(|(k, _)| mix >> k & 1 == 1)
                .flat_map(|(_, v)| v)
                .collect();
            let mut out = Joined::default();
            for i in 0..if of.is_empty() { 0 } else { 41 } {
                out.push(of[i * 7 % of.len()]);
            }
            let cells = out.finish();
            // some of the rows of a larger buffer too
            let few: Vec<u32> = (0..cells.len() as u32).step_by(5).collect();
            for c in [&cells, &cells.gather(&few)] {
                let flat = Flat::from_bytes(&c.flat().to_bytes(), c.len()).unwrap();
                let back = Cells::new(Arc::new(flat), c.odd().to_vec());
                assert_eq!(back.len(), c.len());
                for row in 0..c.len() {
                    assert_eq!(back.view().tag(row), c.view().tag(row));
                    assert_eq!(format!("{:?}", back.value(row)), format!("{:?}", c.value(row)));
                }
            }
        }
        let bytes = whole_numbers(0..9).flat().to_bytes();
        assert!((0..bytes.len()).all(|n| Flat::from_bytes(&bytes[..n], 9).is_none()));
    }
}

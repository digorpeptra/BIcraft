//! A bounded reader (and, for the test writer, a writer) of the Thrift compact protocol
//! (apache/thrift, `doc/specs/thrift-compact-protocol.md`), the encoding of Parquet's footer and
//! page headers.
//!
//! The reader decodes structs field by field through a callback and skips what the caller does
//! not ask for, so unknown fields cost no memory. Nesting is capped ([`MAX_DEPTH`]); a list
//! announcing more elements than bytes left is refused before anything is allocated.

use crate::{Error, Result};

/// Deepest struct, list or map nesting read (Parquet's own metadata nests about six deep).
pub const MAX_DEPTH: u32 = 64;

/// Compact protocol type ids.
pub mod ty {
    pub const STOP: u8 = 0;
    pub const TRUE: u8 = 1;
    pub const FALSE: u8 = 2;
    pub const BYTE: u8 = 3;
    pub const I16: u8 = 4;
    pub const I32: u8 = 5;
    pub const I64: u8 = 6;
    pub const DOUBLE: u8 = 7;
    pub const BINARY: u8 = 8;
    pub const LIST: u8 = 9;
    pub const SET: u8 = 10;
    pub const MAP: u8 = 11;
    pub const STRUCT: u8 = 12;
    pub const UUID: u8 = 13;
}

fn bad(what: &str) -> Error {
    Error::Malformed(format!("Thrift metadata: {what}"))
}

/// A reader over one buffer.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    depth: u32,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            depth: 0,
        }
    }

    /// Bytes consumed so far.
    pub fn position(&self) -> usize {
        self.pos
    }

    fn left(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub fn byte(&mut self) -> Result<u8> {
        let b = *self.buf.get(self.pos).ok_or_else(|| bad("truncated"))?;
        self.pos += 1;
        Ok(b)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or_else(|| bad("length overflow"))?;
        let s = self.buf.get(self.pos..end).ok_or_else(|| bad("truncated"))?;
        self.pos = end;
        Ok(s)
    }

    pub fn varint(&mut self) -> Result<u64> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = self.byte()?;
            out |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(bad("varint longer than 10 bytes"))
    }

    pub fn i64(&mut self) -> Result<i64> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }

    pub fn i32(&mut self) -> Result<i32> {
        i32::try_from(self.i64()?).map_err(|_| bad("i32 out of range"))
    }

    pub fn binary(&mut self) -> Result<&'a [u8]> {
        let n = usize::try_from(self.varint()?).map_err(|_| bad("length out of range"))?;
        if n > self.left() {
            return Err(bad("binary longer than the metadata"));
        }
        self.take(n)
    }

    pub fn string(&mut self) -> Result<String> {
        Ok(String::from_utf8_lossy(self.binary()?).into_owned())
    }

    /// An `i32` field value (also read from `byte` and `i16` fields).
    pub fn int_field(&mut self, t: u8) -> Result<i32> {
        match t {
            ty::BYTE => Ok(i32::from(self.byte()? as i8)),
            ty::I16 | ty::I32 => self.i32(),
            _ => Err(bad("integer field of another type")),
        }
    }

    pub fn i64_field(&mut self, t: u8) -> Result<i64> {
        match t {
            ty::BYTE => Ok(i64::from(self.byte()? as i8)),
            ty::I16 | ty::I32 | ty::I64 => self.i64(),
            _ => Err(bad("integer field of another type")),
        }
    }

    pub fn bool_field(&mut self, t: u8) -> Result<bool> {
        match t {
            ty::TRUE => Ok(true),
            ty::FALSE => Ok(false),
            _ => Err(bad("boolean field of another type")),
        }
    }

    pub fn string_field(&mut self, t: u8) -> Result<String> {
        if t != ty::BINARY {
            return Err(bad("string field of another type"));
        }
        self.string()
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(bad("nested too deeply"));
        }
        Ok(())
    }

    /// Reads a struct: `f(reader, field id, type)` must read or [`Reader::skip`] each field's
    /// value.
    pub fn read_struct(&mut self, mut f: impl FnMut(&mut Self, i16, u8) -> Result<()>) -> Result<()> {
        self.enter()?;
        let mut last: i16 = 0;
        loop {
            let h = self.byte()?;
            let t = h & 0x0f;
            if t == ty::STOP {
                break;
            }
            let delta = h >> 4;
            let id = if delta == 0 {
                i16::try_from(self.i64()?).map_err(|_| bad("field id out of range"))?
            } else {
                last.checked_add(i16::from(delta))
                    .ok_or_else(|| bad("field id out of range"))?
            };
            last = id;
            f(self, id, t)?;
        }
        self.depth -= 1;
        Ok(())
    }

    /// A struct field's value as a struct.
    pub fn struct_field(&mut self, t: u8, f: impl FnMut(&mut Self, i16, u8) -> Result<()>) -> Result<()> {
        if t != ty::STRUCT {
            return Err(bad("struct field of another type"));
        }
        self.read_struct(f)
    }

    /// A list (or set) header: element count and type. The count is checked against the bytes
    /// left (every element takes at least one byte).
    pub fn list_header(&mut self) -> Result<(usize, u8)> {
        let h = self.byte()?;
        let n = match h >> 4 {
            15 => usize::try_from(self.varint()?).map_err(|_| bad("list size out of range"))?,
            n => usize::from(n),
        };
        if n > self.left() {
            return Err(bad("list longer than the metadata"));
        }
        Ok((n, h & 0x0f))
    }

    /// A list field: `f(reader, element type)` once per element.
    pub fn list_field(&mut self, t: u8, mut f: impl FnMut(&mut Self, u8) -> Result<()>) -> Result<()> {
        if t != ty::LIST && t != ty::SET {
            return Err(bad("list field of another type"));
        }
        self.enter()?;
        let (n, et) = self.list_header()?;
        for _ in 0..n {
            f(self, et)?;
        }
        self.depth -= 1;
        Ok(())
    }

    /// A list element that is a struct.
    pub fn struct_elem(&mut self, et: u8, f: impl FnMut(&mut Self, i16, u8) -> Result<()>) -> Result<()> {
        self.struct_field(et, f)
    }

    /// Skips a value of type `t` (a field's, or a list element's).
    pub fn skip(&mut self, t: u8) -> Result<()> {
        match t {
            ty::TRUE | ty::FALSE => Ok(()),
            ty::BYTE => self.byte().map(|_| ()),
            ty::I16 | ty::I32 | ty::I64 => self.varint().map(|_| ()),
            ty::DOUBLE => self.take(8).map(|_| ()),
            ty::BINARY => self.binary().map(|_| ()),
            ty::UUID => self.take(16).map(|_| ()),
            ty::LIST | ty::SET => {
                self.enter()?;
                let (n, et) = self.list_header()?;
                for _ in 0..n {
                    self.skip_elem(et)?;
                }
                self.depth -= 1;
                Ok(())
            }
            ty::MAP => {
                self.enter()?;
                let n = usize::try_from(self.varint()?).map_err(|_| bad("map size out of range"))?;
                if n > self.left() {
                    return Err(bad("map longer than the metadata"));
                }
                if n > 0 {
                    let kv = self.byte()?;
                    for _ in 0..n {
                        self.skip_elem(kv >> 4)?;
                        self.skip_elem(kv & 0x0f)?;
                    }
                }
                self.depth -= 1;
                Ok(())
            }
            ty::STRUCT => self.read_struct(|r, _, t| r.skip(t)),
            _ => Err(bad("unknown type id")),
        }
    }

    /// Skips a list or map element (booleans take one byte there).
    fn skip_elem(&mut self, t: u8) -> Result<()> {
        match t {
            ty::TRUE | ty::FALSE => self.byte().map(|_| ()),
            _ => self.skip(t),
        }
    }
}

/// A writer of the compact protocol, for the test writer ([`crate::write`]).
#[derive(Default)]
pub struct Writer {
    pub out: Vec<u8>,
    last: Vec<i16>,
}

impl Writer {
    pub fn varint(&mut self, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                self.out.push(b);
                return;
            }
            self.out.push(b | 0x80);
        }
    }

    fn zigzag(&mut self, v: i64) {
        self.varint(((v << 1) ^ (v >> 63)) as u64);
    }

    fn header(&mut self, id: i16, t: u8) {
        let last = self.last.last().copied().unwrap_or(0);
        let delta = id - last;
        if (1..=15).contains(&delta) {
            self.out.push(((delta as u8) << 4) | t);
        } else {
            self.out.push(t);
            self.zigzag(i64::from(id));
        }
        if let Some(l) = self.last.last_mut() {
            *l = id;
        }
    }

    pub fn begin(&mut self) {
        self.last.push(0);
    }

    pub fn end(&mut self) {
        self.out.push(ty::STOP);
        self.last.pop();
    }

    pub fn i32(&mut self, id: i16, v: i32) {
        self.header(id, ty::I32);
        self.zigzag(i64::from(v));
    }

    pub fn i64(&mut self, id: i16, v: i64) {
        self.header(id, ty::I64);
        self.zigzag(v);
    }

    pub fn byte(&mut self, id: i16, v: i8) {
        self.header(id, ty::BYTE);
        self.out.push(v as u8);
    }

    pub fn bool(&mut self, id: i16, v: bool) {
        self.header(id, if v { ty::TRUE } else { ty::FALSE });
    }

    pub fn bin(&mut self, id: i16, v: &[u8]) {
        self.header(id, ty::BINARY);
        self.varint(v.len() as u64);
        self.out.extend_from_slice(v);
    }

    /// Starts a struct field (end it with [`Writer::end`]).
    pub fn field_struct(&mut self, id: i16) {
        self.header(id, ty::STRUCT);
        self.begin();
    }

    /// Starts a list field of `n` elements of type `t`.
    pub fn list(&mut self, id: i16, t: u8, n: usize) {
        self.header(id, ty::LIST);
        if n < 15 {
            self.out.push(((n as u8) << 4) | t);
        } else {
            self.out.push(0xf0 | t);
            self.varint(n as u64);
        }
    }

    /// A list element that is an i32.
    pub fn elem_i32(&mut self, v: i32) {
        self.zigzag(i64::from(v));
    }

    pub fn elem_bin(&mut self, v: &[u8]) {
        self.varint(v.len() as u64);
        self.out.extend_from_slice(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_writer_writes_and_skips_unknown_fields() {
        let mut w = Writer::default();
        w.begin();
        w.i32(1, -7);
        w.i64(20, 1 << 40); // long delta: a zigzag id
        w.bool(21, true);
        w.bin(22, b"abc");
        w.list(23, ty::I32, 20);
        for i in 0..20 {
            w.elem_i32(i);
        }
        w.field_struct(24);
        w.i32(1, 5);
        w.end();
        w.i32(25, 9);
        w.end();
        let mut r = Reader::new(&w.out);
        let mut seen = Vec::new();
        r.read_struct(|r, id, t| {
            match id {
                1 => seen.push(i64::from(r.int_field(t)?)),
                20 => seen.push(r.i64_field(t)?),
                21 => seen.push(i64::from(r.bool_field(t)?)),
                25 => seen.push(i64::from(r.int_field(t)?)),
                _ => r.skip(t)?,
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, [-7, 1 << 40, 1, 9]);
        assert_eq!(r.position(), w.out.len());
    }

    #[test]
    fn hostile_nesting_and_sizes_are_refused() {
        // struct in struct in struct … beyond the depth cap
        let deep: Vec<u8> = std::iter::repeat_n(0x1c, 200).collect();
        assert!(Reader::new(&deep).read_struct(|r, _, t| r.skip(t)).is_err());
        // a list announcing 2^40 elements
        let mut big = vec![0x19, 0xf5];
        big.extend([0x80, 0x80, 0x80, 0x80, 0x80, 0x20]);
        assert!(Reader::new(&big).read_struct(|r, _, t| r.skip(t)).is_err());
        // an 11-byte varint
        let long = [
            0x15, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
        ];
        assert!(Reader::new(&long).read_struct(|r, _, t| r.skip(t)).is_err());
    }
}

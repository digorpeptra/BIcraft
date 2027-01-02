//! The FD:OCA data a Db2 server sends (The Open Group, *DRDA Version 5*, Volume 1, "SQLCARD",
//! "SQLDARD", "QRYDSC", "QRYDTA", and Volume 2 *FD:OCA*): the SQL communication area of a
//! statement (`SQLCAGRP`), the description of a statement's columns (`SQLDARD`: precision,
//! scale, length, SQL type, CCSID and name of each), the query answer's descriptor (`QRYDSC`: the
//! DRDA type and length of each column, in FD:OCA triplets) and its rows (`QRYDTA`: per row a
//! null indicator and, when present, an SQLCA, then a null indicator and the columns, each
//! nullable one preceded by its own). Numbers follow the server's representation, named by the
//! `TYPDEFNAM` of its `ACCRDBRM`: `QTDSQLX86` is little-endian, the other ones big-endian, and
//! `QTDSQL370`'s floating-point numbers are IBM hexadecimal ones. Then each value becomes an M
//! value ([`RemoteValue`]): its M type comes from the column's SQL type ([`remote`]).
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ValueWriter, ticks_below};

use crate::ccsid;

/// The DRDA types of the query answer descriptor (DRDA Volume 1, "DRDA Types"; the odd code of
/// each is its nullable form).
pub mod drda {
    pub const INTEGER: u8 = 0x02;
    pub const SMALL: u8 = 0x04;
    pub const ONE_BYTE_INT: u8 = 0x06;
    pub const FLOAT16: u8 = 0x08;
    pub const FLOAT8: u8 = 0x0A;
    pub const FLOAT4: u8 = 0x0C;
    pub const DECIMAL: u8 = 0x0E;
    pub const ZDECIMAL: u8 = 0x10;
    pub const NUMERIC_CHAR: u8 = 0x12;
    pub const INTEGER8: u8 = 0x16;
    pub const DATE: u8 = 0x20;
    pub const TIME: u8 = 0x22;
    pub const TIMESTAMP: u8 = 0x24;
    pub const FIXBYTE: u8 = 0x26;
    pub const VARBYTE: u8 = 0x28;
    pub const LONGVARBYTE: u8 = 0x2A;
    pub const CHAR: u8 = 0x30;
    pub const VARCHAR: u8 = 0x32;
    pub const LONG: u8 = 0x34;
    pub const GRAPHIC: u8 = 0x36;
    pub const VARGRAPH: u8 = 0x38;
    pub const LONGRAPH: u8 = 0x3A;
    pub const MIX: u8 = 0x3C;
    pub const VARMIX: u8 = 0x3E;
    pub const LONGMIX: u8 = 0x40;
    pub const BOOLEAN: u8 = 0xBE;
    pub const LOBBYTES: u8 = 0xC8;
    pub const LOBCSBCS: u8 = 0xCA;
    pub const LOBCDBCS: u8 = 0xCC;
    pub const LOBCMIXED: u8 = 0xCE;
}

/// Db2's SQL types (the `SQLTYPE` of `SQLDARD`; the odd code of each is its nullable form).
pub mod sqltype {
    pub const DATE: u16 = 384;
    pub const TIME: u16 = 388;
    pub const TIMESTAMP: u16 = 392;
    pub const BLOB: u16 = 404;
    pub const CLOB: u16 = 408;
    pub const DBCLOB: u16 = 412;
    pub const VARCHAR: u16 = 448;
    pub const CHAR: u16 = 452;
    pub const LONG: u16 = 456;
    pub const CSTR: u16 = 460;
    pub const VARGRAPH: u16 = 464;
    pub const GRAPHIC: u16 = 468;
    pub const LONGRAPH: u16 = 472;
    pub const LSTR: u16 = 476;
    pub const FLOAT: u16 = 480;
    pub const DECIMAL: u16 = 484;
    pub const ZONED: u16 = 488;
    pub const BIGINT: u16 = 492;
    pub const INTEGER: u16 = 496;
    pub const SMALL: u16 = 500;
    pub const NUMERIC: u16 = 504;
    pub const VARBINARY: u16 = 908;
    pub const BINARY: u16 = 912;
    pub const XML: u16 = 988;
    pub const DECFLOAT: u16 = 996;
    pub const BOOLEAN: u16 = 2436;
}

/// How the server writes numbers and text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rep {
    pub little: bool,
    /// IBM hexadecimal floating point (`QTDSQL370`).
    pub hex_float: bool,
    /// The CCSIDs of single-byte, mixed and double-byte (graphic) text.
    pub sbcs: u16,
    pub mixed: u16,
    pub graphic: u16,
}

impl Rep {
    /// The representation `TYPDEFNAM` names, with the CCSIDs of `TYPDEFOVR` (`None`: the
    /// representation's usual one).
    pub fn new(
        typdef: &str,
        sbcs: Option<u16>,
        mixed: Option<u16>,
        graphic: Option<u16>,
    ) -> Result<Self, String> {
        let (little, hex_float, ebcdic) = match typdef.trim() {
            "QTDSQLX86" => (true, false, false),
            "QTDSQLASC" | "QTDSQLJVM" => (false, false, false),
            "QTDSQL400" => (false, false, true),
            "QTDSQL370" => (false, true, true),
            other => {
                return Err(format!(
                    "the server's data representation `{}` is not one bicraft reads",
                    other.chars().take(20).collect::<String>()
                ));
            }
        };
        let base = if ebcdic { 37 } else { ccsid::UTF8 };
        Ok(Self {
            little,
            hex_float,
            sbcs: sbcs.unwrap_or(base),
            mixed: mixed.unwrap_or(base),
            graphic: graphic.unwrap_or(ccsid::UTF16),
        })
    }

    /// The representation bicraft asks the server to read its own data in (`QTDSQLASC`, UTF-8).
    pub fn client() -> Self {
        Self {
            little: false,
            hex_float: false,
            sbcs: ccsid::UTF8,
            mixed: ccsid::UTF8,
            graphic: ccsid::UTF16,
        }
    }
}

/// Why a read stopped: the data ends before the item does (`More`; in a query block, the rest
/// comes with the next one), or the data is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Short {
    More,
    Bad(String),
}

impl From<String> for Short {
    fn from(s: String) -> Self {
        Short::Bad(s)
    }
}

/// A reader of FD:OCA data in a representation.
#[derive(Debug, Clone)]
pub struct Fd<'a> {
    pub b: &'a [u8],
    pub pos: usize,
    pub rep: Rep,
}

impl<'a> Fd<'a> {
    pub fn new(b: &'a [u8], rep: Rep) -> Self {
        Self { b, pos: 0, rep }
    }

    pub fn rest(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Short> {
        let end = self.pos.checked_add(n).ok_or(Short::More)?;
        let s = self.b.get(self.pos..end).ok_or(Short::More)?;
        self.pos = end;
        Ok(s)
    }

    pub fn u8(&mut self) -> Result<u8, Short> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Short> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        if self.rep.little {
            a.reverse();
        }
        Ok(a)
    }

    pub fn i16(&mut self) -> Result<i16, Short> {
        Ok(i16::from_be_bytes(self.array()?))
    }

    pub fn u16(&mut self) -> Result<u16, Short> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub fn i32(&mut self) -> Result<i32, Short> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    pub fn i64(&mut self) -> Result<i64, Short> {
        Ok(i64::from_be_bytes(self.array()?))
    }

    /// A null indicator: `false` for data (0x00), `true` for null (0x80 and above).
    pub fn null(&mut self) -> Result<bool, Short> {
        match self.u8()? {
            0 => Ok(false),
            0x80..=0xFF => Ok(true),
            x => Err(Short::Bad(format!("a null indicator of 0x{x:02X}"))),
        }
    }

    /// The 2-byte count before varying-length data, big-endian whatever the representation of the numbers
    /// (observed on Db2 11.5.8 for Linux, `QTDSQLX86`, 2026-12-24).
    fn length(&mut self) -> Result<usize, Short> {
        let b = self.take(2)?;
        Ok(b.iter().fold(0, |n, x| n << 8 | usize::from(*x)))
    }

    /// A varying-length string (`VCM`/`VCS`): a 2-byte byte count, then the text.
    fn vcs(&mut self, ccsid: u16) -> Result<String, Short> {
        let n = self.length()?;
        let b = self.take(n)?;
        Ok(ccsid::decode(ccsid, b).unwrap_or_else(|_| String::from_utf8_lossy(b).into_owned()))
    }

    /// A pair of mixed and single-byte strings (`_m`, `_s`): the one that is not empty.
    fn names(&mut self) -> Result<String, Short> {
        let m = self.vcs(self.rep.mixed)?;
        let s = self.vcs(self.rep.sbcs)?;
        Ok(if m.is_empty() { s } else { m })
    }

    /// Fixed single-byte characters.
    fn fcs(&mut self, n: usize) -> Result<String, Short> {
        let b = self.take(n)?;
        Ok(ccsid::decode(self.rep.sbcs, b).unwrap_or_else(|_| ccsid::ddm_text(b)))
    }
}

/// An SQL communication area.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sqlca {
    pub code: i32,
    pub state: String,
    /// The message tokens (`SQLERRMSG`), separated by 0xFF in the data, here by `, `.
    pub tokens: String,
    /// `SQLERRD3`: the rows a statement changed or fetched.
    pub rows: i32,
}

/// `SQLCAGRP`: `None` for a null SQLCA (the usual row of a query answer).
pub fn sqlca(r: &mut Fd<'_>) -> Result<Option<Sqlca>, Short> {
    if r.null()? {
        return Ok(None);
    }
    let code = r.i32()?;
    let state = r.fcs(5)?;
    let _proc = r.take(8)?;
    let mut ca = Sqlca {
        code,
        state: state.trim().to_string(),
        ..Sqlca::default()
    };
    // SQLCAXGRP
    if !r.null()? {
        let mut errd = [0i32; 6];
        for e in &mut errd {
            *e = r.i32()?;
        }
        ca.rows = errd[2];
        let _warn = r.take(11)?;
        let _rdb = r.vcs(r.rep.sbcs)?;
        let m = r.vcs(r.rep.mixed)?;
        let s = r.vcs(r.rep.sbcs)?;
        let tokens = if m.is_empty() { s } else { m };
        ca.tokens = tokens
            .split(['\u{FF}', '\u{FFFD}'])
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
            .chars()
            .take(2000)
            .collect();
    }
    // SQLDIAGGRP
    if !r.null()? {
        return Err(Short::Bad(
            "an SQLCA with extended diagnostics, which bicraft does not read".into(),
        ));
    }
    Ok(Some(ca))
}

/// A column of a statement, from `SQLDARD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    pub name: String,
    /// The SQL type without its nullable bit.
    pub sqltype: u16,
    pub nullable: bool,
    pub precision: i16,
    pub scale: i16,
    pub length: i64,
    pub ccsid: u16,
}

/// Most columns of a statement.
pub const MAX_COLUMNS: usize = 4096;

/// A CCSID as the server wrote it: in its byte order, or big-endian when only that reads as a
/// known code page (the field is a byte string in some descriptions of the format).
fn ccsid_of(r: &mut Fd<'_>) -> Result<u16, Short> {
    let v = r.u16()?;
    if v == 0 || v == 0xFFFF || ccsid::known(v) {
        return Ok(v);
    }
    let swapped = v.swap_bytes();
    Ok(if ccsid::known(swapped) { swapped } else { v })
}

/// `SQLDARD`: the SQLCA, then the columns of a statement (none for a statement without rows).
pub fn sqldard(r: &mut Fd<'_>) -> Result<(Option<Sqlca>, Vec<Described>), Short> {
    let ca = sqlca(r)?;
    if ca.as_ref().is_some_and(|c| c.code < 0) {
        return Ok((ca, Vec::new()));
    }
    // SQLDHROW
    if !r.null()? {
        for _ in 0..6 {
            r.i16()?;
        }
        r.vcs(r.rep.sbcs)?;
        r.names()?;
    }
    let n = usize::from(r.u16()?);
    if n > MAX_COLUMNS {
        return Err(Short::Bad(format!("a statement of {n} columns")));
    }
    let mut cols = Vec::with_capacity(n);
    for i in 0..n {
        let precision = r.i16()?;
        let scale = r.i16()?;
        let length = r.i64()?;
        let ty = r.u16()?;
        let ccsid = ccsid_of(r)?;
        let mut name = String::new();
        // SQLDOPTGRP
        if !r.null()? {
            r.i16()?;
            name = r.names()?;
            let _label = r.names()?;
            let _comments = r.names()?;
            // SQLUDTGRP
            if !r.null()? {
                r.i32()?;
                r.vcs(r.rep.sbcs)?;
                r.names()?;
                r.names()?;
            }
            // SQLDXGRP
            if !r.null()? {
                for _ in 0..4 {
                    r.i16()?;
                }
                r.vcs(r.rep.sbcs)?;
                for _ in 0..4 {
                    r.names()?;
                }
            }
        }
        if name.is_empty() {
            name = format!("Column{}", i + 1);
        }
        cols.push(Described {
            name,
            sqltype: ty & !1,
            nullable: ty & 1 == 1,
            precision,
            scale,
            length,
            ccsid,
        });
    }
    Ok((ca, cols))
}

/// A column of a query answer, from `QRYDSC`: its DRDA type (without the nullable bit), whether
/// a null indicator precedes it, and its length field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wire {
    pub ty: u8,
    pub nullable: bool,
    pub len: u16,
}

/// The columns of a query answer descriptor: the entries of its group data array of
/// `SQLDTAGRP` (local id 0xD0) and of the continuation triplets that follow it; the other
/// triplets (metadata, row layouts) are skipped.
pub fn qrydsc(b: &[u8]) -> Result<Vec<Wire>, String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut in_group = false;
    while i < b.len() {
        let len = usize::from(*b.get(i).unwrap_or(&0));
        let ty = *b.get(i + 1).ok_or("a truncated FD:OCA triplet")?;
        let id = *b.get(i + 2).ok_or("a truncated FD:OCA triplet")?;
        if len < 3 {
            return Err("an FD:OCA triplet shorter than its header".into());
        }
        let data = b.get(i + 3..i + len).ok_or("a truncated FD:OCA triplet")?;
        let entries = match ty {
            // NGDA of SQLDTAGRP
            0x76 if id == 0xD0 => {
                in_group = true;
                true
            }
            // continuation of the group
            0x7F => in_group,
            _ => {
                in_group = false;
                false
            }
        };
        if entries {
            if !data.len().is_multiple_of(3) {
                return Err("a group data array entry is not 3 bytes".into());
            }
            for e in data.as_chunks::<3>().0 {
                if out.len() >= MAX_COLUMNS {
                    return Err("a query answer of too many columns".into());
                }
                out.push(Wire {
                    ty: e[0] & !1,
                    nullable: e[0] & 1 == 1,
                    len: u16::from_be_bytes([e[1], e[2]]),
                });
            }
        }
        i += len;
    }
    Ok(out)
}

/// How a column's values are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Int1,
    Int2,
    Int4,
    Int8,
    Float4,
    Float8,
    Packed {
        precision: u8,
        scale: u8,
    },
    Zoned {
        precision: u8,
        scale: u8,
    },
    /// Characters of a date, a time or a timestamp, of this many bytes.
    Date(usize),
    Time(usize),
    Timestamp(usize),
    /// Fixed-length text of `bytes` bytes in `ccsid`.
    FixText {
        bytes: usize,
        ccsid: u16,
    },
    /// Text after a 2-byte count of `unit` bytes each.
    VarText {
        unit: usize,
        ccsid: u16,
    },
    FixBytes(usize),
    VarBytes,
    Logical,
    /// A large object: its length in `size` bytes here, its `unit`-byte characters in `ccsid` (bytes when `None`) in an
    /// object of its own after the block ([`Row::Waiting`]).
    Lob {
        size: usize,
        unit: usize,
        ccsid: Option<u16>,
    },
}

/// A large object a row waits for: the place of its value, and how it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub at: usize,
    pub bytes: usize,
    /// A null indicator precedes its data.
    pub nullable: bool,
    pub ccsid: Option<u16>,
}

impl Due {
    /// The value in `data`, an `EXTDTA` object's.
    pub fn read(&self, data: &[u8]) -> Result<RemoteValue, Short> {
        let data = match (self.nullable, data.split_first()) {
            (false, _) => data,
            (true, Some((0, rest))) => rest,
            (true, Some(_)) => return Ok(RemoteValue::Null),
            (true, None) => return Err(Short::Bad("a large object without its null indicator".into())),
        };
        if data.len() != self.bytes {
            return Err(Short::Bad(format!(
                "a large object of {} bytes where its row says {}",
                data.len(),
                self.bytes
            )));
        }
        Ok(match self.ccsid {
            Some(c) => RemoteValue::Text(text_of(c, data)?),
            None => RemoteValue::Binary(data.to_vec()),
        })
    }
}

/// Whether a column of `d` holds bytes rather than text (`FOR BIT DATA`, CCSID 0 or 65535).
fn bit_data(d: &Described) -> bool {
    matches!(d.ccsid, 0 | 0xFFFF)
}

/// What the values of a column are, from its wire descriptor and its description; `Err`: a
/// type bicraft does not read (the message names it).
pub fn kind(w: Wire, d: &Described, rep: Rep) -> Result<Kind, String> {
    let text_ccsid = |default: u16| {
        if d.ccsid == 0 || d.ccsid == 0xFFFF {
            default
        } else {
            d.ccsid
        }
    };
    let bytes = usize::from(w.len);
    let decimal = || {
        let [p, s] = w.len.to_be_bytes();
        if p == 0 || p > 63 || s > p {
            Err(format!("a decimal of precision {p} and scale {s}"))
        } else {
            Ok((p, s))
        }
    };
    Ok(match w.ty {
        drda::ONE_BYTE_INT => Kind::Int1,
        drda::SMALL => Kind::Int2,
        drda::INTEGER => Kind::Int4,
        drda::INTEGER8 => Kind::Int8,
        drda::FLOAT4 => Kind::Float4,
        drda::FLOAT8 => Kind::Float8,
        drda::DECIMAL => {
            let (precision, scale) = decimal()?;
            Kind::Packed { precision, scale }
        }
        drda::ZDECIMAL => {
            let (precision, scale) = decimal()?;
            Kind::Zoned { precision, scale }
        }
        drda::DATE => Kind::Date(if bytes == 0 { 10 } else { bytes }),
        drda::TIME => Kind::Time(if bytes == 0 { 8 } else { bytes }),
        drda::TIMESTAMP => Kind::Timestamp(if bytes == 0 { 26 } else { bytes }),
        drda::BOOLEAN => Kind::Logical,
        drda::FIXBYTE => Kind::FixBytes(bytes),
        drda::VARBYTE | drda::LONGVARBYTE => Kind::VarBytes,
        drda::CHAR | drda::MIX if bit_data(d) => Kind::FixBytes(bytes),
        drda::VARCHAR | drda::LONG | drda::VARMIX | drda::LONGMIX if bit_data(d) => Kind::VarBytes,
        drda::CHAR => Kind::FixText {
            bytes,
            ccsid: text_ccsid(rep.sbcs),
        },
        drda::MIX => Kind::FixText {
            bytes,
            ccsid: text_ccsid(rep.mixed),
        },
        drda::GRAPHIC => Kind::FixText {
            bytes: bytes.saturating_mul(2),
            ccsid: text_ccsid(rep.graphic),
        },
        drda::VARCHAR | drda::LONG => Kind::VarText {
            unit: 1,
            ccsid: text_ccsid(rep.sbcs),
        },
        drda::VARMIX | drda::LONGMIX => Kind::VarText {
            unit: 1,
            ccsid: text_ccsid(rep.mixed),
        },
        drda::VARGRAPH | drda::LONGRAPH => Kind::VarText {
            unit: 2,
            ccsid: text_ccsid(rep.graphic),
        },
        drda::LOBBYTES | drda::LOBCSBCS | drda::LOBCDBCS | drda::LOBCMIXED => {
            // (the high bit: a length that stands for the data, which follow in an object of their own)
            let size = usize::from(w.len & 0x7FFF);
            if w.len & 0x8000 == 0 || !matches!(size, 1..=8) {
                return Err(format!(
                    "a large object laid out as 0x{:04X}, which bicraft does not read",
                    w.len
                ));
            }
            let (unit, ccsid) = match w.ty {
                drda::LOBBYTES => (1, None),
                drda::LOBCSBCS => (1, Some(text_ccsid(rep.sbcs))),
                drda::LOBCMIXED => (1, Some(text_ccsid(rep.mixed))),
                _ => (2, Some(text_ccsid(rep.graphic))),
            };
            Kind::Lob { size, unit, ccsid }
        }
        drda::FLOAT16 => {
            return Err("a DECFLOAT(34) value, which bicraft does not read yet: CAST it to DECIMAL or DOUBLE in the query".into());
        }
        other => {
            return Err(format!(
                "the DRDA type 0x{other:02X}, which bicraft does not read"
            ));
        }
    })
}

/// The M type of a described column, whether Db2 compares its values as M does (folded filters,
/// sorts and groups) and whether it is text compared up to trailing blanks. Text is never
/// comparable: a database's collation may ignore case, and Db2 pads `CHAR` comparisons.
pub fn remote(d: &Described) -> (RemoteType, bool, bool) {
    use sqltype::*;
    let text = || {
        if bit_data(d) {
            RemoteType::Binary
        } else {
            RemoteType::Text
        }
    };
    match d.sqltype {
        SMALL => (RemoteType::Int16, true, false),
        INTEGER => (RemoteType::Int32, true, false),
        BIGINT => (RemoteType::Int64, true, false),
        FLOAT if d.length == 4 => (RemoteType::Single, false, false),
        FLOAT => (RemoteType::Double, true, false),
        DECIMAL | ZONED | NUMERIC => (RemoteType::Decimal, true, false),
        DECFLOAT => (RemoteType::Double, false, false),
        DATE => (RemoteType::Date, true, false),
        TIME => (RemoteType::Time, false, false),
        TIMESTAMP => (RemoteType::DateTime, false, false),
        BOOLEAN => (RemoteType::Logical, true, false),
        VARCHAR | CHAR | LONG | CSTR | LSTR => (text(), false, false),
        VARGRAPH | GRAPHIC | LONGRAPH | CLOB | DBCLOB | XML => (RemoteType::Text, false, false),
        BLOB | VARBINARY | BINARY => (RemoteType::Binary, false, false),
        _ => (RemoteType::Any, false, false),
    }
}

/// The column of a description.
pub fn column(d: &Described) -> RemoteColumn {
    let (ty, comparable, padded_text) = remote(d);
    RemoteColumn {
        name: d.name.clone(),
        ty,
        comparable,
        padded_text,
        binary_collation: None,
    }
}

fn bad(what: &str, b: &[u8]) -> Short {
    Short::Bad(format!(
        "unexpected {what} value `{}`",
        String::from_utf8_lossy(b).chars().take(40).collect::<String>()
    ))
}

/// The decimal text of a packed decimal (two digits a byte, the sign in the last half-byte).
fn packed(b: &[u8], scale: u8) -> Result<String, Short> {
    let mut digits = String::with_capacity(b.len() * 2);
    let mut negative = false;
    for (i, x) in b.iter().enumerate() {
        let (hi, lo) = (x >> 4, x & 0x0F);
        if hi > 9 {
            return Err(Short::Bad("a packed decimal with a digit above 9".into()));
        }
        digits.push(char::from(b'0' + hi));
        if i + 1 == b.len() {
            negative = matches!(lo, 0x0B | 0x0D);
            if lo < 0x0A {
                return Err(Short::Bad("a packed decimal without its sign".into()));
            }
        } else if lo > 9 {
            return Err(Short::Bad("a packed decimal with a digit above 9".into()));
        } else {
            digits.push(char::from(b'0' + lo));
        }
    }
    Ok(decimal_text(&digits, scale, negative))
}

/// The decimal text of a zoned decimal (a digit a byte, the sign in the last byte's zone).
fn zoned(b: &[u8], scale: u8) -> Result<String, Short> {
    let mut digits = String::with_capacity(b.len());
    let mut negative = false;
    for (i, x) in b.iter().enumerate() {
        let d = x & 0x0F;
        if d > 9 {
            return Err(Short::Bad("a zoned decimal with a digit above 9".into()));
        }
        digits.push(char::from(b'0' + d));
        if i + 1 == b.len() {
            negative = matches!(x >> 4, 0x0B | 0x0D);
        }
    }
    Ok(decimal_text(&digits, scale, negative))
}

/// `digits` with `scale` of them after the point, without leading zeros.
fn decimal_text(digits: &str, scale: u8, negative: bool) -> String {
    let scale = usize::from(scale).min(digits.len());
    let (int, frac) = digits.split_at(digits.len() - scale);
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let zero = int == "0" && frac.bytes().all(|c| c == b'0');
    let sign = if negative && !zero { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{frac}")
    }
}

/// An IBM hexadecimal floating-point number of 4 or 8 bytes (big-endian).
fn hex_float(b: &[u8]) -> f64 {
    let Some((first, rest)) = b.split_first() else {
        return 0.0;
    };
    let negative = first & 0x80 != 0;
    let exp = i32::from(first & 0x7F) - 64;
    let fraction = rest.iter().fold(0u64, |acc, x| (acc << 8) | u64::from(*x));
    let bits = i32::try_from(rest.len() * 8).unwrap_or(56);
    let v = fraction as f64 * 2f64.powi(-bits) * 16f64.powi(exp);
    if negative { -v } else { v }
}

/// The numbers of a date or time text, its separators any of `-`, `.`, `:`, ` ` and `T`
/// (DRDA sends ISO forms: `yyyy-mm-dd`, `hh.mm.ss`, `yyyy-mm-dd-hh.mm.ss.ffffff`); the last
/// part of a timestamp is its fraction.
fn parts(t: &str) -> Option<Vec<&str>> {
    let v: Vec<&str> = t.trim().split(['-', '.', ':', ' ', 'T']).collect();
    v.iter()
        .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        .then_some(v)
}

fn date_of(p: &[&str]) -> Option<(i32, u8, u8)> {
    let (y, m, d): (i32, u8, u8) = (
        p.first()?.parse().ok()?,
        p.get(1)?.parse().ok()?,
        p.get(2)?.parse().ok()?,
    );
    ((1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

fn millis_of(p: &[&str]) -> Option<u32> {
    let (h, m, s): (u32, u32, u32) = (
        p.first()?.parse().ok()?,
        p.get(1)?.parse().ok()?,
        p.get(2)?.parse().ok()?,
    );
    // Db2 allows 24.00.00 for the end of a day: the next day's midnight is not a time of day
    if h > 23 || m > 59 || s > 59 {
        return None;
    }
    let frac = p.get(3).copied().unwrap_or("0");
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(h * 3_600_000 + m * 60_000 + s * 1000 + ms)
}

/// The digits below the millisecond of the time whose parts are `p`.
fn below(p: &[&str]) -> u16 {
    ticks_below(&format!(".{}", p.get(3).copied().unwrap_or_default()))
}

/// The text of fixed or varying characters in `ccsid`, trailing blanks kept.
fn text_of(ccsid: u16, b: &[u8]) -> Result<String, Short> {
    ccsid::decode(ccsid, b).map_err(Short::Bad)
}

/// Reads one value of a column of kind `k` into `out`; `max_value`: largest value read.
pub fn value(r: &mut Fd<'_>, k: Kind, max_value: usize, out: &mut dyn ValueWriter) -> Result<(), Short> {
    let rep = r.rep;
    let float = |r: &mut Fd<'_>, n: usize| -> Result<f64, Short> {
        let b = r.take(n)?;
        let mut a = [0u8; 8];
        let a = a.get_mut(..n).ok_or(Short::More)?;
        a.copy_from_slice(b);
        if rep.hex_float {
            return Ok(hex_float(a));
        }
        if rep.little {
            a.reverse();
        }
        Ok(match a {
            [x, y, z, w] => f64::from(f32::from_be_bytes([*x, *y, *z, *w])),
            _ => {
                let mut e = [0u8; 8];
                e.copy_from_slice(a);
                f64::from_be_bytes(e)
            }
        })
    };
    let v = match k {
        Kind::Int1 => RemoteValue::Int(i64::from(r.u8()? as i8)),
        Kind::Int2 => RemoteValue::Int(i64::from(r.i16()?)),
        Kind::Int4 => RemoteValue::Int(i64::from(r.i32()?)),
        Kind::Int8 => RemoteValue::Int(r.i64()?),
        Kind::Float4 | Kind::Float8 => {
            let x = float(r, if k == Kind::Float4 { 4 } else { 8 })?;
            if !x.is_finite() {
                return Err(Short::Bad("a floating-point value that is not finite".into()));
            }
            RemoteValue::Double(x)
        }
        Kind::Packed { precision, scale } => {
            let b = r.take(usize::from(precision) / 2 + 1)?;
            out.decimal(&packed(b, scale)?);
            return Ok(());
        }
        Kind::Zoned { precision, scale } => {
            let b = r.take(usize::from(precision))?;
            out.decimal(&zoned(b, scale)?);
            return Ok(());
        }
        Kind::Date(n) | Kind::Time(n) | Kind::Timestamp(n) => {
            let b = r.take(n)?;
            let t = text_of(rep.sbcs, b)?;
            let p = parts(&t).ok_or_else(|| bad("date or time", b))?;
            match k {
                Kind::Date(_) => {
                    let (year, month, day) = date_of(&p).ok_or_else(|| bad("DATE", b))?;
                    RemoteValue::Date { year, month, day }
                }
                Kind::Time(_) => RemoteValue::Time {
                    millis: millis_of(&p).ok_or_else(|| bad("TIME", b))?,
                }
                .finer(below(&p)),
                _ => {
                    let (year, month, day) = date_of(&p).ok_or_else(|| bad("TIMESTAMP", b))?;
                    let time = p.get(3..).unwrap_or_default();
                    let millis = millis_of(time).ok_or_else(|| bad("TIMESTAMP", b))?;
                    RemoteValue::DateTime {
                        year,
                        month,
                        day,
                        millis,
                    }
                    .finer(below(time))
                }
            }
        }
        Kind::Logical => RemoteValue::Logical(r.u8()? != 0),
        Kind::FixText { bytes, ccsid } => {
            let b = r.take(bytes)?;
            out.text(&text_of(ccsid, b)?);
            return Ok(());
        }
        Kind::VarText { unit, ccsid } => {
            let n = r.length()?.saturating_mul(unit);
            if n > max_value {
                return Err(Short::Bad("a value larger than the cap".into()));
            }
            let b = r.take(n)?;
            out.text(&text_of(ccsid, b)?);
            return Ok(());
        }
        Kind::FixBytes(n) => RemoteValue::Binary(r.take(n)?.to_vec()),
        Kind::VarBytes => {
            let n = r.length()?;
            if n > max_value {
                return Err(Short::Bad("a value larger than the cap".into()));
            }
            RemoteValue::Binary(r.take(n)?.to_vec())
        }
        Kind::Lob { .. } => return Err(Short::Bad("a large object outside a row".into())),
    };
    out.value(v);
    Ok(())
}

/// A column of a query answer, ready to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub kind: Kind,
    pub nullable: bool,
}

/// What a row of a query block held.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A row of values.
    Values(Vec<RemoteValue>),
    /// A row whose large objects follow, in this order: null until then.
    Waiting(Vec<RemoteValue>, Vec<Due>),
    /// The end of the answer (SQLCODE +100).
    End,
    /// A warning without data: nothing to hand over.
    Skip,
    /// An error (a negative SQLCODE) ends the answer.
    Error(Sqlca),
}

/// Reads one row of a query block (`Short::More`: the block ends inside it; the reader's
/// position is then where the row starts).
pub fn row(r: &mut Fd<'_>, slots: &[Slot], max_value: usize) -> Result<Row, Short> {
    let start = r.pos;
    let got = row_inner(r, slots, max_value);
    if got.is_err() {
        r.pos = start;
    }
    got
}

fn row_inner(r: &mut Fd<'_>, slots: &[Slot], max_value: usize) -> Result<Row, Short> {
    let ca = sqlca(r)?;
    let no_data = r.null()?;
    if let Some(ca) = ca {
        if ca.code == 100 || ca.state == "02000" {
            return Ok(Row::End);
        }
        if ca.code < 0 {
            return Ok(Row::Error(ca));
        }
    }
    if no_data {
        return Ok(Row::Skip);
    }
    let mut values = Vec::with_capacity(slots.len());
    let mut due = Vec::new();
    for s in slots {
        if s.nullable && r.null()? {
            values.push(RemoteValue::Null);
            continue;
        }
        let Kind::Lob { size, unit, ccsid } = s.kind else {
            value(r, s.kind, max_value, &mut values)?;
            continue;
        };
        let n = r.take(size)?.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        let bytes = usize::try_from(n).unwrap_or(usize::MAX).saturating_mul(unit);
        if bytes > max_value {
            return Err(Short::Bad("a value larger than the cap".into()));
        }
        if bytes == 0 {
            // nothing follows for an empty one
            values.push(ccsid.map_or(RemoteValue::Binary(Vec::new()), |_| {
                RemoteValue::Text(String::new())
            }));
            continue;
        }
        due.push(Due {
            at: values.len(),
            bytes,
            nullable: s.nullable,
            ccsid,
        });
        values.push(RemoteValue::Null);
    }
    Ok(if due.is_empty() {
        Row::Values(values)
    } else {
        Row::Waiting(values, due)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_representation() {
        let x86 = Rep::new("QTDSQLX86", None, None, None).unwrap();
        let asc = Rep::new("QTDSQLASC", Some(1208), None, None).unwrap();
        assert!(Rep::new("QTDSQLVAX", None, None, None).is_err());
        assert_eq!(Fd::new(&[1, 0, 0, 0], x86).i32(), Ok(1));
        assert_eq!(Fd::new(&[0, 0, 0, 1], asc).i32(), Ok(1));
        assert_eq!(Fd::new(&[0, 0], asc).i32(), Err(Short::More));
        let mut got: Vec<RemoteValue> = Vec::new();
        let mut r = Fd::new(&[0x12, 0x34, 0x5D], asc);
        value(
            &mut r,
            Kind::Packed {
                precision: 5,
                scale: 2,
            },
            100,
            &mut got,
        )
        .unwrap();
        let mut r = Fd::new(&[0x00, 0x0C], asc);
        value(
            &mut r,
            Kind::Packed {
                precision: 3,
                scale: 3,
            },
            100,
            &mut got,
        )
        .unwrap();
        let mut r = Fd::new(&[0xF1, 0xD2], asc);
        value(
            &mut r,
            Kind::Zoned {
                precision: 2,
                scale: 0,
            },
            100,
            &mut got,
        )
        .unwrap();
        let hfp = Rep::new("QTDSQL370", None, None, None).unwrap();
        // 1.0 in hexadecimal floating point: 0x41 0x10 …
        let mut r = Fd::new(&[0x41, 0x10, 0, 0, 0, 0, 0, 0], hfp);
        value(&mut r, Kind::Float8, 100, &mut got).unwrap();
        let b = (-2.5f64).to_le_bytes();
        let mut r = Fd::new(&b, x86);
        value(&mut r, Kind::Float8, 100, &mut got).unwrap();
        assert_eq!(
            got,
            [
                RemoteValue::Decimal("-123.45".into()),
                RemoteValue::Decimal("0.000".into()),
                RemoteValue::Decimal("-12".into()),
                RemoteValue::Double(1.0),
                RemoteValue::Double(-2.5),
            ]
        );
        assert!(packed(&[0x1A, 0x0C], 0).is_err() && packed(&[0x12], 0).is_err());
    }

    #[test]
    fn dates_and_times_read_their_iso_forms() {
        let asc = Rep::new("QTDSQLASC", None, None, None).unwrap();
        let read = |k: Kind, t: &str| {
            let mut got: Vec<RemoteValue> = Vec::new();
            value(&mut Fd::new(t.as_bytes(), asc), k, 100, &mut got).map(|()| got)
        };
        assert_eq!(
            read(Kind::Date(10), "2026-12-11").unwrap(),
            [RemoteValue::Date {
                year: 2026,
                month: 12,
                day: 11
            }]
        );
        assert_eq!(
            read(Kind::Time(8), "13.45.30").unwrap(),
            [RemoteValue::Time { millis: 49_530_000 }]
        );
        assert_eq!(
            read(Kind::Timestamp(26), "2026-12-11-13.45.30.123456").unwrap(),
            [RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 11,
                millis: 49_530_123
            }
            .finer(4560)]
        );
        assert!(read(Kind::Date(10), "2026-13-11").is_err() && read(Kind::Time(8), "24.00.00").is_err());
        assert_eq!(read(Kind::Date(10), "2026-12"), Err(Short::More));
    }

    /// The message tokens stand apart whatever code page the server writes them in: the 0xFF between two
    /// is not a character of UTF-8.
    #[test]
    fn message_tokens_are_told_apart() {
        let x86 = Rep::new("QTDSQLX86", None, None, None).unwrap();
        let mut b = vec![0];
        b.extend((-206i32).to_le_bytes());
        b.extend(b"42703SQLRI01F");
        b.push(0);
        b.extend([0; 24]);
        b.extend([b' '; 11]);
        b.extend([0, 0]);
        let tokens = b"A.X\xFFB.Y";
        b.extend([0, tokens.len() as u8]);
        b.extend(tokens);
        b.extend([0, 0, 0xFF]);
        let ca = sqlca(&mut Fd::new(&b, x86)).unwrap().unwrap();
        assert_eq!(ca.tokens, "A.X, B.Y");
    }
}

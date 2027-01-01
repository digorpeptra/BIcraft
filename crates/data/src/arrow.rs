//! Arrow IPC files and streams (`Arrow.Document`, `Arrow.FromBinary`, `Arrow.ToBinary`): the flat
//! columns of record batches, read and written from the public Apache Arrow columnar format
//! specification ("Serialization and Interprocess Communication", `Schema.fbs`, `Message.fbs`;
//! `docs/formats/arrow.md`). No Arrow crate: the FlatBuffers tables the format uses are read
//! and written here, every offset checked.
//!
//! Role: parse arrow

use std::fmt;

/// A malformed, unsupported or too large Arrow file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowError {
    Malformed(String),
    Unsupported(String),
    Limit(String),
}

impl fmt::Display for ArrowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArrowError::Malformed(m) => write!(f, "not a valid Arrow file: {m}"),
            ArrowError::Unsupported(m) => write!(f, "{m}"),
            ArrowError::Limit(m) => write!(f, "{m}"),
        }
    }
}

type R<T> = Result<T, ArrowError>;

fn bad<T>(m: impl Into<String>) -> R<T> {
    Err(ArrowError::Malformed(m.into()))
}

fn unsupported<T>(m: impl Into<String>) -> R<T> {
    Err(ArrowError::Unsupported(m.into()))
}

/// A time unit's ticks per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Second,
    Milli,
    Micro,
    Nano,
}

impl Unit {
    fn from_code(c: i16) -> R<Unit> {
        Ok(match c {
            0 => Unit::Second,
            1 => Unit::Milli,
            2 => Unit::Micro,
            3 => Unit::Nano,
            _ => return bad(format!("time unit {c}")),
        })
    }

    fn code(self) -> i16 {
        match self {
            Unit::Second => 0,
            Unit::Milli => 1,
            Unit::Micro => 2,
            Unit::Nano => 3,
        }
    }

    /// `v` of this unit in ticks of 100 ns, rounded down; one past what they hold is the last there is, which no date is.
    fn ticks(self, v: i64) -> i64 {
        match self {
            Unit::Second => v.saturating_mul(10_000_000),
            Unit::Milli => v.saturating_mul(10_000),
            Unit::Micro => v.saturating_mul(10),
            Unit::Nano => v.div_euclid(100),
        }
    }

    /// `ticks` of 100 ns in this unit, rounded down.
    fn of_ticks(self, ticks: i64) -> Option<i64> {
        match self {
            Unit::Second => Some(ticks.div_euclid(10_000_000)),
            Unit::Milli => Some(ticks.div_euclid(10_000)),
            Unit::Micro => Some(ticks.div_euclid(10)),
            Unit::Nano => ticks.checked_mul(100),
        }
    }

    /// The longest unit from the millisecond down that keeps all of `ticks`: a nanosecond, which only holds the years 1677 to
    /// 2262, when it holds them, else a microsecond.
    pub fn keeping(ticks: impl Iterator<Item = i64> + Clone) -> Unit {
        let whole = |of: i64| ticks.clone().all(|t| t.checked_rem(of) == Some(0));
        if whole(10_000) {
            Unit::Milli
        } else if whole(10) || ticks.clone().any(|t| t.checked_mul(100).is_none()) {
            Unit::Micro
        } else {
            Unit::Nano
        }
    }
}

/// The flat column types read and written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArrowType {
    Null,
    Bool,
    Int {
        bits: u8,
        signed: bool,
    },
    /// 16, 32 or 64 bits.
    Float {
        bits: u8,
    },
    Decimal {
        precision: i32,
        scale: i32,
        bits: i32,
    },
    /// Days since 1970-01-01 (`Date32`), or milliseconds (`Date64`).
    Date {
        millis: bool,
    },
    Time {
        unit: Unit,
        bits: i32,
    },
    /// Since 1970-01-01T00:00; UTC when it has a time zone.
    Timestamp {
        unit: Unit,
        zoned: bool,
    },
    Duration {
        unit: Unit,
    },
    Utf8 {
        large: bool,
    },
    Binary {
        large: bool,
    },
    FixedBinary {
        width: usize,
    },
}

/// One value, in the units the M values use.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    /// `unscaled / 10^scale`.
    Decimal {
        unscaled: i128,
        scale: u32,
    },
    /// Days since 1970-01-01.
    Date(i64),
    /// Ticks of 100 ns since midnight.
    Time(i64),
    /// Ticks of 100 ns since 1970-01-01T00:00.
    Timestamp(i64),
    /// Ticks of 100 ns.
    Duration(i64),
    Text(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    pub ty: ArrowType,
}

/// A whole file's rows: its fields and one list of values per field, every list as long.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Batch {
    pub fields: Vec<Field>,
    pub columns: Vec<Vec<Cell>>,
}

/// What a read may hold.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    pub max_rows: usize,
    pub max_columns: usize,
    /// Text and binary bytes in all.
    pub max_bytes: usize,
}

// ---------------------------------------------------------------------------------------------
// FlatBuffers, read: a table is an `soffset` to its vtable then its fields; a vtable lists each
// field's offset in the table (0: absent). Offsets to strings, vectors and tables are relative
// to where they are stored.

fn le<const N: usize>(b: &[u8], at: usize) -> R<[u8; N]> {
    at.checked_add(N)
        .and_then(|end| b.get(at..end))
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| ArrowError::Malformed("an offset lies outside the metadata".into()))
}

fn u32_at(b: &[u8], at: usize) -> R<usize> {
    usize::try_from(u32::from_le_bytes(le(b, at)?)).map_err(|_| ArrowError::Malformed("offset".into()))
}

#[derive(Clone, Copy)]
struct Table<'a> {
    b: &'a [u8],
    pos: usize,
    vt: usize,
    vt_len: usize,
}

impl<'a> Table<'a> {
    fn root(b: &'a [u8]) -> R<Table<'a>> {
        Table::at(b, u32_at(b, 0)?)
    }

    fn at(b: &'a [u8], pos: usize) -> R<Table<'a>> {
        let so = i64::from(i32::from_le_bytes(le(b, pos)?));
        let vt = i64::try_from(pos)
            .ok()
            .and_then(|p| p.checked_sub(so))
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| ArrowError::Malformed("a vtable lies outside the metadata".into()))?;
        let vt_len = usize::from(u16::from_le_bytes(le(b, vt)?));
        if vt_len < 4 || vt.checked_add(vt_len).is_none_or(|e| e > b.len()) {
            return bad("a vtable is cut short");
        }
        Ok(Table { b, pos, vt, vt_len })
    }

    /// Where field `i` is stored, when present.
    fn field(&self, i: usize) -> R<Option<usize>> {
        let o = 4 + 2 * i;
        if o + 2 > self.vt_len {
            return Ok(None);
        }
        let f = usize::from(u16::from_le_bytes(le(self.b, self.vt + o)?));
        Ok(if f == 0 { None } else { self.pos.checked_add(f) })
    }

    fn scalar<const N: usize>(&self, i: usize) -> R<Option<[u8; N]>> {
        match self.field(i)? {
            Some(p) => Ok(Some(le(self.b, p)?)),
            None => Ok(None),
        }
    }

    fn u8(&self, i: usize, d: u8) -> R<u8> {
        Ok(self.scalar::<1>(i)?.map_or(d, |b| b[0]))
    }

    fn i16(&self, i: usize, d: i16) -> R<i16> {
        Ok(self.scalar(i)?.map_or(d, i16::from_le_bytes))
    }

    fn i32(&self, i: usize, d: i32) -> R<i32> {
        Ok(self.scalar(i)?.map_or(d, i32::from_le_bytes))
    }

    fn i64(&self, i: usize, d: i64) -> R<i64> {
        Ok(self.scalar(i)?.map_or(d, i64::from_le_bytes))
    }

    /// The position an offset field points to.
    fn target(&self, i: usize) -> R<Option<usize>> {
        match self.field(i)? {
            Some(p) => Ok(Some(
                p.checked_add(u32_at(self.b, p)?)
                    .ok_or_else(|| ArrowError::Malformed("offset".into()))?,
            )),
            None => Ok(None),
        }
    }

    fn table(&self, i: usize) -> R<Option<Table<'a>>> {
        self.target(i)?.map(|p| Table::at(self.b, p)).transpose()
    }

    /// A vector's first element and length.
    fn vector(&self, i: usize) -> R<Option<(usize, usize)>> {
        match self.target(i)? {
            Some(p) => Ok(Some((p + 4, u32_at(self.b, p)?))),
            None => Ok(None),
        }
    }

    fn string(&self, i: usize) -> R<Option<&'a str>> {
        match self.vector(i)? {
            Some((start, len)) => {
                let bytes = start
                    .checked_add(len)
                    .and_then(|e| self.b.get(start..e))
                    .ok_or_else(|| ArrowError::Malformed("a string is cut short".into()))?;
                std::str::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| ArrowError::Malformed("a name is not UTF-8".into()))
            }
            None => Ok(None),
        }
    }

    fn tables(&self, i: usize) -> R<Vec<Table<'a>>> {
        let Some((start, len)) = self.vector(i)? else {
            return Ok(Vec::new());
        };
        if len > self.b.len() / 4 {
            return bad("a vector is longer than the metadata");
        }
        (0..len)
            .map(|k| {
                let at = start + 4 * k;
                let p = at
                    .checked_add(u32_at(self.b, at)?)
                    .ok_or_else(|| ArrowError::Malformed("offset".into()))?;
                Table::at(self.b, p)
            })
            .collect()
    }

    /// A vector of structs of two `i64`s (`FieldNode`, `Buffer`).
    fn pairs(&self, i: usize) -> R<Vec<(i64, i64)>> {
        let Some((start, len)) = self.vector(i)? else {
            return Ok(Vec::new());
        };
        if len > self.b.len() / 16 {
            return bad("a vector is longer than the metadata");
        }
        (0..len)
            .map(|k| {
                let at = start + 16 * k;
                Ok((
                    i64::from_le_bytes(le(self.b, at)?),
                    i64::from_le_bytes(le(self.b, at + 8)?),
                ))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Reading.

/// `MessageHeader` and `Type` union codes.
const SCHEMA: u8 = 1;
const DICTIONARY_BATCH: u8 = 2;
const RECORD_BATCH: u8 = 3;

/// A dictionary's id and the type of the integers that name its values.
type Coding = (i64, ArrowType);

/// A field of the schema: its type, and the dictionary its values come from.
struct SchemaField {
    field: Field,
    dictionary: Option<Coding>,
}

fn field_type(f: &Table<'_>) -> R<ArrowType> {
    let code = f.u8(2, 0)?;
    let t = f.table(3)?;
    let name = || f.string(0).map(|n| n.unwrap_or_default().to_string());
    let get = |i: usize, d: i32| t.map_or(Ok(d), |t| t.i32(i, d));
    let get16 = |i: usize, d: i16| t.map_or(Ok(d), |t| t.i16(i, d));
    Ok(match code {
        1 => ArrowType::Null,
        2 => {
            let bits = get(0, 0)?;
            let signed = t.map_or(Ok(0), |t| t.u8(1, 0))? != 0;
            match bits {
                8 | 16 | 32 | 64 => ArrowType::Int {
                    bits: bits as u8,
                    signed,
                },
                _ => return bad(format!("an integer of {bits} bits")),
            }
        }
        3 => ArrowType::Float {
            bits: match get16(0, 0)? {
                0 => 16,
                1 => 32,
                2 => 64,
                p => return bad(format!("float precision {p}")),
            },
        },
        4 => ArrowType::Binary { large: false },
        5 => ArrowType::Utf8 { large: false },
        6 => ArrowType::Bool,
        7 => {
            let bits = get(2, 128)?;
            if !matches!(bits, 32 | 64 | 128) {
                return unsupported(format!("Arrow decimals of {bits} bits (column `{}`)", name()?));
            }
            ArrowType::Decimal {
                precision: get(0, 0)?,
                scale: get(1, 0)?,
                bits,
            }
        }
        8 => ArrowType::Date {
            millis: get16(0, 1)? == 1,
        },
        9 => {
            let bits = get(1, 32)?;
            if !matches!(bits, 32 | 64) {
                return bad(format!("a time of {bits} bits"));
            }
            ArrowType::Time {
                unit: Unit::from_code(get16(0, 1)?)?,
                bits,
            }
        }
        10 => ArrowType::Timestamp {
            unit: Unit::from_code(get16(0, 0)?)?,
            zoned: t
                .map_or(Ok(None), |t| t.string(1))?
                .is_some_and(|z| !z.is_empty()),
        },
        15 => ArrowType::FixedBinary {
            width: usize::try_from(get(0, 0)?).map_err(|_| ArrowError::Malformed("byte width".into()))?,
        },
        18 => ArrowType::Duration {
            unit: Unit::from_code(get16(0, 1)?)?,
        },
        19 => ArrowType::Binary { large: true },
        20 => ArrowType::Utf8 { large: true },
        11 | 12 | 13 | 14 | 16 | 17 | 21..=26 => {
            let kind = match code {
                11 => "intervals",
                12 | 16 | 21 | 25 | 26 => "lists",
                13 => "structs",
                14 => "unions",
                17 => "maps",
                22 => "run-end encoded columns",
                _ => "view columns",
            };
            return unsupported(format!(
                "Arrow {kind} (column `{}`): only flat columns are read",
                name()?
            ));
        }
        c => return bad(format!("type code {c}")),
    })
}

fn schema(s: &Table<'_>, caps: &Caps) -> R<Vec<SchemaField>> {
    if s.i16(0, 0)? != 0 {
        return unsupported("big-endian Arrow files");
    }
    let fields = s.tables(1)?;
    if fields.len() > caps.max_columns {
        return Err(ArrowError::Limit(format!(
            "the Arrow file has more than {} columns",
            caps.max_columns
        )));
    }
    fields
        .iter()
        .map(|f| {
            let ty = field_type(f)?;
            let dictionary = match f.table(4)? {
                Some(d) => {
                    let index = match d.table(1)? {
                        Some(i) => ArrowType::Int {
                            bits: match i.i32(0, 0)? {
                                b @ (8 | 16 | 32 | 64) => b as u8,
                                b => return bad(format!("a dictionary index of {b} bits")),
                            },
                            signed: i.u8(1, 0)? != 0,
                        },
                        None => ArrowType::Int {
                            bits: 32,
                            signed: true,
                        },
                    };
                    Some((d.i64(0, 0)?, index))
                }
                None => None,
            };
            Ok(SchemaField {
                field: Field {
                    name: f.string(0)?.unwrap_or_default().to_string(),
                    ty,
                },
                dictionary,
            })
        })
        .collect()
}

/// The bytes of one buffer of a message body.
fn buffer(body: &[u8], (offset, length): (i64, i64)) -> R<&[u8]> {
    let start = usize::try_from(offset).map_err(|_| ArrowError::Malformed("buffer offset".into()))?;
    let len = usize::try_from(length).map_err(|_| ArrowError::Malformed("buffer length".into()))?;
    start
        .checked_add(len)
        .and_then(|e| body.get(start..e))
        .ok_or_else(|| ArrowError::Malformed("a buffer lies outside its message".into()))
}

fn bit(bytes: &[u8], i: usize) -> R<bool> {
    bytes
        .get(i / 8)
        .map(|b| b >> (i % 8) & 1 == 1)
        .ok_or_else(|| ArrowError::Malformed("a bitmap is cut short".into()))
}

fn fixed<const N: usize>(values: &[u8], i: usize) -> R<[u8; N]> {
    i.checked_mul(N)
        .and_then(|s| Some(s..s.checked_add(N)?))
        .and_then(|r| values.get(r))
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| ArrowError::Malformed("a value buffer is cut short".into()))
}

/// The integer at `i` of an integer column.
fn int_at(values: &[u8], i: usize, bits: u8, signed: bool) -> R<i128> {
    Ok(match (bits, signed) {
        (8, true) => i128::from(i8::from_le_bytes(fixed(values, i)?)),
        (8, false) => i128::from(u8::from_le_bytes(fixed(values, i)?)),
        (16, true) => i128::from(i16::from_le_bytes(fixed(values, i)?)),
        (16, false) => i128::from(u16::from_le_bytes(fixed(values, i)?)),
        (32, true) => i128::from(i32::from_le_bytes(fixed(values, i)?)),
        (32, false) => i128::from(u32::from_le_bytes(fixed(values, i)?)),
        (64, true) => i128::from(i64::from_le_bytes(fixed(values, i)?)),
        _ => i128::from(u64::from_le_bytes(fixed(values, i)?)),
    })
}

/// A half-precision float (IEEE 754 binary16).
fn half(bits: u16) -> f64 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1f);
    let frac = f64::from(bits & 0x3ff);
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 if frac == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        e => (1.0 + frac / 1024.0) * 2f64.powi(e - 15),
    }
}

/// One value of a record batch read in place: a text or binary value still in the file's bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CellRef<'a> {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    /// `unscaled / 10^scale`.
    Decimal {
        unscaled: i128,
        scale: u32,
    },
    /// Days since 1970-01-01.
    Date(i64),
    /// Ticks of 100 ns since midnight.
    Time(i64),
    /// Ticks of 100 ns since 1970-01-01T00:00.
    Timestamp(i64),
    /// Ticks of 100 ns.
    Duration(i64),
    Text(&'a str),
    Bytes(&'a [u8]),
}

impl<'a> CellRef<'a> {
    fn owned(self) -> Cell {
        match self {
            CellRef::Null => Cell::Null,
            CellRef::Bool(b) => Cell::Bool(b),
            CellRef::Int(i) => Cell::Int(i),
            CellRef::Float(x) => Cell::Float(x),
            CellRef::Decimal { unscaled, scale } => Cell::Decimal { unscaled, scale },
            CellRef::Date(d) => Cell::Date(d),
            CellRef::Time(t) => Cell::Time(t),
            CellRef::Timestamp(t) => Cell::Timestamp(t),
            CellRef::Duration(t) => Cell::Duration(t),
            CellRef::Text(t) => Cell::Text(t.to_string()),
            CellRef::Bytes(b) => Cell::Bytes(b.to_vec()),
        }
    }

    fn of(c: &'a Cell) -> Self {
        match c {
            Cell::Null => CellRef::Null,
            Cell::Bool(b) => CellRef::Bool(*b),
            Cell::Int(i) => CellRef::Int(*i),
            Cell::Float(x) => CellRef::Float(*x),
            Cell::Decimal { unscaled, scale } => CellRef::Decimal {
                unscaled: *unscaled,
                scale: *scale,
            },
            Cell::Date(d) => CellRef::Date(*d),
            Cell::Time(t) => CellRef::Time(*t),
            Cell::Timestamp(t) => CellRef::Timestamp(*t),
            Cell::Duration(t) => CellRef::Duration(*t),
            Cell::Text(t) => CellRef::Text(t),
            Cell::Bytes(b) => CellRef::Bytes(b),
        }
    }
}

/// The buffers of one column of a record batch.
struct ColumnView<'a> {
    ty: ArrowType,
    rows: usize,
    /// Empty: every value is there.
    validity: &'a [u8],
    /// Of a text or binary column.
    offsets: &'a [u8],
    values: &'a [u8],
    /// The values the column's integers name.
    dictionary: Option<&'a [Cell]>,
}

impl<'a> ColumnView<'a> {
    /// The value at `i` (a row of the batch).
    fn cell(&self, i: usize) -> R<CellRef<'a>> {
        if self.ty == ArrowType::Null || (!self.validity.is_empty() && !bit(self.validity, i)?) {
            return Ok(CellRef::Null);
        }
        let cell = match &self.ty {
            ArrowType::Utf8 { large } => {
                let bytes = self.bytes(i, *large)?;
                CellRef::Text(
                    std::str::from_utf8(bytes)
                        .map_err(|_| ArrowError::Malformed("a text value is not UTF-8".into()))?,
                )
            }
            ArrowType::Binary { large } => CellRef::Bytes(self.bytes(i, *large)?),
            ty => value(ty, self.values, i)?,
        };
        match self.dictionary {
            None => Ok(cell),
            Some(dictionary) => match cell {
                CellRef::Int(k) => usize::try_from(k)
                    .ok()
                    .and_then(|k| dictionary.get(k))
                    .map(CellRef::of)
                    .ok_or_else(|| ArrowError::Malformed("a dictionary index".into())),
                _ => Ok(CellRef::Null),
            },
        }
    }

    fn bytes(&self, i: usize, large: bool) -> R<&'a [u8]> {
        let off = |i: usize| -> R<usize> {
            let v = if large {
                i64::from_le_bytes(fixed(self.offsets, i)?)
            } else {
                i64::from(i32::from_le_bytes(fixed(self.offsets, i)?))
            };
            usize::try_from(v).map_err(|_| ArrowError::Malformed("a negative offset".into()))
        };
        let (start, end) = (off(i)?, off(i.saturating_add(1))?);
        self.values
            .get(start..end)
            .ok_or_else(|| ArrowError::Malformed("a value lies outside its data buffer".into()))
    }

    /// Adds every value to `out`, copied; text and binary bytes counted in `spent`, those a dictionary
    /// repeats each time: a small file can name one long text in every row.
    fn copy_to(&self, out: &mut Vec<Cell>, spent: &mut usize, caps: &Caps) -> R<()> {
        // the rows were held to the caps
        out.reserve(self.rows);
        for i in 0..self.rows {
            let cell = self.cell(i)?;
            let bytes = match cell {
                CellRef::Text(t) => t.len(),
                CellRef::Bytes(b) => b.len(),
                _ => 0,
            };
            if bytes > 0 {
                *spent = spent.saturating_add(bytes);
                if *spent > caps.max_bytes {
                    return Err(ArrowError::Limit(format!(
                        "the Arrow file holds more than {} bytes of text and binary values",
                        caps.max_bytes
                    )));
                }
            }
            out.push(cell.owned());
        }
        Ok(())
    }
}

/// The value at `i` of a fixed-width column.
fn value<'a>(ty: &ArrowType, values: &'a [u8], i: usize) -> R<CellRef<'a>> {
    Ok(match ty {
        ArrowType::Bool => CellRef::Bool(bit(values, i)?),
        ArrowType::Int { bits, signed } => CellRef::Int(int_at(values, i, *bits, *signed)?),
        ArrowType::Float { bits: 16 } => CellRef::Float(half(u16::from_le_bytes(fixed(values, i)?))),
        ArrowType::Float { bits: 32 } => CellRef::Float(f64::from(f32::from_le_bytes(fixed(values, i)?))),
        ArrowType::Float { .. } => CellRef::Float(f64::from_le_bytes(fixed(values, i)?)),
        ArrowType::Decimal { scale, bits, .. } => {
            let unscaled = match bits {
                32 => i128::from(i32::from_le_bytes(fixed(values, i)?)),
                64 => i128::from(i64::from_le_bytes(fixed(values, i)?)),
                _ => i128::from_le_bytes(fixed(values, i)?),
            };
            match u32::try_from(*scale) {
                Ok(scale) => CellRef::Decimal { unscaled, scale },
                // a negative scale: whole tens
                Err(_) => CellRef::Decimal {
                    unscaled: 10i128
                        .checked_pow(scale.unsigned_abs())
                        .and_then(|p| unscaled.checked_mul(p))
                        .ok_or_else(|| ArrowError::Unsupported("an Arrow decimal is out of range".into()))?,
                    scale: 0,
                },
            }
        }
        ArrowType::Date { millis: false } => CellRef::Date(i64::from(i32::from_le_bytes(fixed(values, i)?))),
        ArrowType::Date { millis: true } => {
            CellRef::Date(i64::from_le_bytes(fixed(values, i)?).div_euclid(86_400_000))
        }
        ArrowType::Time { unit, bits } => {
            let v = if *bits == 32 {
                i64::from(i32::from_le_bytes(fixed(values, i)?))
            } else {
                i64::from_le_bytes(fixed(values, i)?)
            };
            CellRef::Time(unit.ticks(v))
        }
        ArrowType::Timestamp { unit, .. } => {
            CellRef::Timestamp(unit.ticks(i64::from_le_bytes(fixed(values, i)?)))
        }
        ArrowType::Duration { unit } => CellRef::Duration(unit.ticks(i64::from_le_bytes(fixed(values, i)?))),
        ArrowType::FixedBinary { width } => {
            let start = i
                .checked_mul(*width)
                .ok_or_else(|| ArrowError::Malformed("width".into()))?;
            CellRef::Bytes(
                start
                    .checked_add(*width)
                    .and_then(|e| values.get(start..e))
                    .ok_or_else(|| ArrowError::Malformed("a value buffer is cut short".into()))?,
            )
        }
        ArrowType::Null | ArrowType::Utf8 { .. } | ArrowType::Binary { .. } => CellRef::Null,
    })
}

/// The columns of a `RecordBatch` table, typed by `types`: each its node and as many buffers as
/// its type has.
fn record_batch<'a>(
    rb: &Table<'_>,
    body: &'a [u8],
    types: &[ArrowType],
    rows_cap: usize,
) -> R<Vec<ColumnView<'a>>> {
    if rb.table(3)?.is_some() {
        return unsupported("compressed Arrow record batches (LZ4, ZSTD)");
    }
    let mut nodes = rb.pairs(1)?.into_iter();
    let mut buffers = rb.pairs(2)?.into_iter();
    let mut next_buffer = || {
        let b = buffers
            .next()
            .ok_or_else(|| ArrowError::Malformed("a record batch has too few buffers".into()))?;
        buffer(body, b)
    };
    types
        .iter()
        .map(|ty| {
            let (length, _) = nodes
                .next()
                .ok_or_else(|| ArrowError::Malformed("a record batch has too few field nodes".into()))?;
            let rows = usize::try_from(length).map_err(|_| ArrowError::Malformed("field length".into()))?;
            if rows > rows_cap {
                return Err(ArrowError::Limit(format!(
                    "the Arrow file has more than {rows_cap} rows"
                )));
            }
            let mut c = ColumnView {
                ty: ty.clone(),
                rows,
                validity: &[],
                offsets: &[],
                values: &[],
                dictionary: None,
            };
            if *ty != ArrowType::Null {
                c.validity = next_buffer()?;
                if matches!(ty, ArrowType::Utf8 { .. } | ArrowType::Binary { .. }) {
                    c.offsets = next_buffer()?;
                }
                c.values = next_buffer()?;
            }
            Ok(c)
        })
        .collect()
}

/// A record batch read in place ([`read_batches`]).
pub struct BatchView<'a> {
    columns: Vec<ColumnView<'a>>,
    rows: usize,
}

impl<'a> BatchView<'a> {
    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn columns(&self) -> usize {
        self.columns.len()
    }

    /// The value at `row` of column `column`.
    pub fn cell(&self, column: usize, row: usize) -> R<CellRef<'a>> {
        match self.columns.get(column) {
            Some(c) if row < c.rows => c.cell(row),
            _ => bad("a value outside its record batch"),
        }
    }
}

/// Reads an Arrow IPC file (`ARROW1` …) or stream: its schema and every record batch, in order,
/// dictionary-encoded columns replaced by their values.
pub fn read(bytes: &[u8], caps: &Caps) -> R<Batch> {
    let mut columns: Vec<Vec<Cell>> = Vec::new();
    let mut spent = 0usize;
    let fields = messages(bytes, caps, &mut spent, |_, batch, spent| {
        columns.resize_with(batch.columns.len(), Vec::new);
        for (all, c) in columns.iter_mut().zip(&batch.columns) {
            c.copy_to(all, spent, caps)?;
        }
        Ok::<(), ArrowError>(())
    })?;
    columns.resize_with(fields.len(), Vec::new);
    Ok(Batch { fields, columns })
}

/// Reads an Arrow IPC file or stream as [`read`] does, handing each record batch to `each` with
/// the schema's fields, its values left where they are; the fields. The caller bounds the
/// texts it copies: [`Caps::max_bytes`] counts the dictionaries' only.
pub fn read_batches<E: From<ArrowError>>(
    bytes: &[u8],
    caps: &Caps,
    mut each: impl FnMut(&[Field], &BatchView<'_>) -> Result<(), E>,
) -> Result<Vec<Field>, E> {
    messages(bytes, caps, &mut 0, |fields, batch, _| each(fields, batch))
}

/// The messages of an Arrow IPC file or stream, each record batch given to `each` with the
/// schema's fields and the bytes of text copied so far; the fields.
fn messages<E: From<ArrowError>>(
    bytes: &[u8],
    caps: &Caps,
    spent: &mut usize,
    mut each: impl FnMut(&[Field], &BatchView<'_>, &mut usize) -> Result<(), E>,
) -> Result<Vec<Field>, E> {
    const MAGIC: &[u8] = b"ARROW1";
    let (mut pos, end) = if bytes.starts_with(MAGIC) {
        // the stream part ends where the footer starts
        let footer = bytes
            .len()
            .checked_sub(10)
            .filter(|_| bytes.ends_with(MAGIC))
            .and_then(|at| Some((at, i32::from_le_bytes(le(bytes, at).ok()?))))
            .and_then(|(at, len)| at.checked_sub(usize::try_from(len).ok()?));
        (8usize, footer.unwrap_or(bytes.len()))
    } else {
        (0, bytes.len())
    };
    // the fields, and beside them the dictionary each takes its values from
    let mut schema_read: Option<(Vec<Field>, Vec<Option<Coding>>)> = None;
    let mut dictionaries: Vec<(i64, Vec<Cell>)> = Vec::new();
    let mut rows = 0usize;
    while pos.checked_add(4).is_some_and(|e| e <= end) {
        let mut len = i32::from_le_bytes(le(bytes, pos)?);
        pos += 4;
        if len == -1 {
            len = i32::from_le_bytes(le(bytes, pos)?);
            pos += 4;
        }
        if len == 0 {
            break;
        }
        let len = usize::try_from(len).map_err(|_| ArrowError::Malformed("a message length".into()))?;
        let meta = pos
            .checked_add(len)
            .and_then(|e| bytes.get(pos..e))
            .ok_or_else(|| ArrowError::Malformed("a message is cut short".into()))?;
        pos += len;
        let msg = Table::root(meta)?;
        let body_len =
            usize::try_from(msg.i64(3, 0)?).map_err(|_| ArrowError::Malformed("body length".into()))?;
        let body = pos
            .checked_add(body_len)
            .and_then(|e| bytes.get(pos..e))
            .ok_or_else(|| ArrowError::Malformed("a message body is cut short".into()))?;
        pos += body_len;
        let header = msg
            .table(2)?
            .ok_or_else(|| ArrowError::Malformed("a message without its header".into()))?;
        match msg.u8(1, 0)? {
            SCHEMA => {
                if schema_read.is_some() {
                    return Err(ArrowError::Malformed("a second schema".into()).into());
                }
                let of = schema(&header, caps)?;
                schema_read = Some(of.into_iter().map(|s| (s.field, s.dictionary)).unzip());
            }
            DICTIONARY_BATCH => {
                let Some((fields, coded)) = &schema_read else {
                    return Err(ArrowError::Malformed("a dictionary before the schema".into()).into());
                };
                let id = header.i64(0, 0)?;
                let ty = fields
                    .iter()
                    .zip(coded)
                    .find(|(_, d)| d.as_ref().is_some_and(|(i, _)| *i == id))
                    .map(|(f, _)| f.ty.clone())
                    .ok_or_else(|| ArrowError::Malformed(format!("dictionary {id} has no field")))?;
                let data = header
                    .table(1)?
                    .ok_or_else(|| ArrowError::Malformed("a dictionary without its data".into()))?;
                let mut values = Vec::new();
                for c in record_batch(&data, body, &[ty], caps.max_rows)? {
                    c.copy_to(&mut values, spent, caps)?;
                }
                let delta = header.u8(2, 0)? != 0;
                match dictionaries.iter_mut().find(|(i, _)| *i == id) {
                    Some((_, v)) if delta => v.extend(values),
                    Some((_, v)) => *v = values,
                    None => dictionaries.push((id, values)),
                }
            }
            RECORD_BATCH => {
                let Some((fields, coded)) = &schema_read else {
                    return Err(ArrowError::Malformed("a record batch before the schema".into()).into());
                };
                let types: Vec<ArrowType> = fields
                    .iter()
                    .zip(coded)
                    .map(|(f, d)| d.as_ref().map_or_else(|| f.ty.clone(), |(_, i)| i.clone()))
                    .collect();
                let mut columns = record_batch(&header, body, &types, caps.max_rows.saturating_sub(rows))?;
                let n = columns.first().map_or(0, |c| c.rows);
                if columns.iter().any(|c| c.rows != n) {
                    return Err(ArrowError::Malformed(
                        "the columns of a record batch differ in length".into(),
                    )
                    .into());
                }
                for (c, d) in columns.iter_mut().zip(coded) {
                    if let Some((id, _)) = d {
                        let values = dictionaries.iter().find(|(i, _)| i == id);
                        c.dictionary =
                            Some(values.map(|(_, v)| v.as_slice()).ok_or_else(|| {
                                ArrowError::Malformed(format!("dictionary {id} is missing"))
                            })?);
                    }
                }
                rows += n;
                each(fields, &BatchView { columns, rows: n }, spent)?;
            }
            4 | 5 => return Err(ArrowError::Unsupported("Arrow tensors".into()).into()),
            h => return Err(ArrowError::Malformed(format!("message header {h}")).into()),
        }
    }
    match schema_read {
        Some((fields, _)) => Ok(fields),
        None => Err(ArrowError::Malformed("no schema".into()).into()),
    }
}

// ---------------------------------------------------------------------------------------------
// FlatBuffers, written front to back: a table's vtable, then the table (its offsets to fill),
// then what the offsets point to, so every offset points forward as the format requires.

/// A field value of a table being written.
enum Fv {
    U8(u8),
    I16(i16),
    I32(i32),
    I64(i64),
    Table(Obj),
    Str(String),
    Tables(Vec<Obj>),
    /// A vector of structs of two `i64`s.
    Pairs(Vec<(i64, i64)>),
}

/// A table: its fields by vtable index.
struct Obj(Vec<(usize, Fv)>);

#[derive(Default)]
struct Writer {
    b: Vec<u8>,
}

impl Writer {
    fn align(&mut self, n: usize) {
        while !self.b.len().is_multiple_of(n) {
            self.b.push(0);
        }
    }

    /// Writes `bytes` over the buffer at `at` (always inside it: the caller made the room).
    fn put(&mut self, at: usize, bytes: &[u8]) {
        if let Some(s) = at.checked_add(bytes.len()).and_then(|e| self.b.get_mut(at..e)) {
            s.copy_from_slice(bytes);
        }
    }

    fn patch(&mut self, at: usize, target: usize) {
        let off = u32::try_from(target.saturating_sub(at)).unwrap_or(u32::MAX);
        self.put(at, &off.to_le_bytes());
    }

    /// Writes a table and what it points to; its position.
    fn table(&mut self, obj: Obj) -> usize {
        let slots = obj.0.iter().map(|(i, _)| i + 1).max().unwrap_or(0);
        // the table's layout: the vtable offset, then each field aligned to its size
        let mut offsets = vec![0u16; slots];
        let mut at = 4usize;
        let mut layout = Vec::with_capacity(obj.0.len());
        for (i, v) in &obj.0 {
            let size = match v {
                Fv::U8(_) => 1,
                Fv::I16(_) => 2,
                Fv::I64(_) => 8,
                _ => 4,
            };
            at = at.div_ceil(size) * size;
            if let Some(o) = offsets.get_mut(*i) {
                *o = u16::try_from(at).unwrap_or(0);
            }
            layout.push(at);
            at += size;
        }
        let table_len = at;
        self.align(2);
        let vt = self.b.len();
        let vt_len = 4 + 2 * slots;
        self.b
            .extend_from_slice(&u16::try_from(vt_len).unwrap_or(0).to_le_bytes());
        self.b
            .extend_from_slice(&u16::try_from(table_len).unwrap_or(0).to_le_bytes());
        for o in &offsets {
            self.b.extend_from_slice(&o.to_le_bytes());
        }
        self.align(8);
        let pos = self.b.len();
        self.b.resize(pos + table_len, 0);
        let so = i32::try_from(pos - vt).unwrap_or(0);
        self.put(pos, &so.to_le_bytes());
        let mut children = Vec::new();
        for ((_, v), rel) in obj.0.into_iter().zip(layout) {
            let p = pos + rel;
            match v {
                Fv::U8(x) => self.put(p, &[x]),
                Fv::I16(x) => self.put(p, &x.to_le_bytes()),
                Fv::I32(x) => self.put(p, &x.to_le_bytes()),
                Fv::I64(x) => self.put(p, &x.to_le_bytes()),
                other => children.push((p, other)),
            }
        }
        for (p, v) in children {
            let target = match v {
                Fv::Table(o) => self.table(o),
                Fv::Str(s) => {
                    self.align(4);
                    let t = self.b.len();
                    self.b
                        .extend_from_slice(&u32::try_from(s.len()).unwrap_or(0).to_le_bytes());
                    self.b.extend_from_slice(s.as_bytes());
                    self.b.push(0);
                    t
                }
                Fv::Tables(list) => {
                    self.align(4);
                    let t = self.b.len();
                    self.b
                        .extend_from_slice(&u32::try_from(list.len()).unwrap_or(0).to_le_bytes());
                    let first = self.b.len();
                    self.b.resize(first + 4 * list.len(), 0);
                    for (k, o) in list.into_iter().enumerate() {
                        let at = self.table(o);
                        self.patch(first + 4 * k, at);
                    }
                    t
                }
                Fv::Pairs(list) => {
                    // the elements 8-aligned, after the length
                    self.align(8);
                    self.b.extend_from_slice(&[0; 4]);
                    let t = self.b.len();
                    self.b
                        .extend_from_slice(&u32::try_from(list.len()).unwrap_or(0).to_le_bytes());
                    for (a, c) in list {
                        self.b.extend_from_slice(&a.to_le_bytes());
                        self.b.extend_from_slice(&c.to_le_bytes());
                    }
                    t
                }
                Fv::U8(_) | Fv::I16(_) | Fv::I32(_) | Fv::I64(_) => continue,
            };
            self.patch(p, target);
        }
        pos
    }

    /// A root table's buffer, its length a multiple of 8.
    fn finish(root: Obj) -> Vec<u8> {
        let mut w = Writer { b: vec![0; 8] };
        let at = w.table(root);
        w.patch(0, at);
        w.align(8);
        w.b
    }
}

/// The `Type` union code and table of a type.
fn type_obj(t: &ArrowType) -> R<(u8, Obj)> {
    Ok(match t {
        ArrowType::Null => (1, Obj(vec![])),
        ArrowType::Int { bits, signed } => (
            2,
            Obj(vec![
                (0, Fv::I32(i32::from(*bits))),
                (1, Fv::U8(u8::from(*signed))),
            ]),
        ),
        ArrowType::Float { bits: 32 } => (3, Obj(vec![(0, Fv::I16(1))])),
        ArrowType::Float { bits: 64 } => (3, Obj(vec![(0, Fv::I16(2))])),
        ArrowType::Decimal {
            precision,
            scale,
            bits: 128,
        } => (
            7,
            Obj(vec![
                (0, Fv::I32(*precision)),
                (1, Fv::I32(*scale)),
                (2, Fv::I32(128)),
            ]),
        ),
        ArrowType::Utf8 { large: false } => (5, Obj(vec![])),
        ArrowType::Binary { large: false } => (4, Obj(vec![])),
        ArrowType::Bool => (6, Obj(vec![])),
        ArrowType::Date { millis: false } => (8, Obj(vec![(0, Fv::I16(0))])),
        ArrowType::Time { unit, bits } => (9, Obj(vec![(0, Fv::I16(unit.code())), (1, Fv::I32(*bits))])),
        ArrowType::Timestamp { unit, zoned } => {
            let mut f = vec![(0, Fv::I16(unit.code()))];
            if *zoned {
                f.push((1, Fv::Str("UTC".into())));
            }
            (10, Obj(f))
        }
        ArrowType::Duration { unit } => (18, Obj(vec![(0, Fv::I16(unit.code()))])),
        other => return unsupported(format!("writing Arrow {other:?} columns")),
    })
}

/// An encapsulated message: the continuation marker, the metadata's length, the metadata (the
/// whole 8-aligned), then the body.
fn message(out: &mut Vec<u8>, header_type: u8, header: Obj, body: &[u8]) -> R<()> {
    let body_len =
        i64::try_from(body.len()).map_err(|_| ArrowError::Limit("an Arrow body is too large".into()))?;
    let meta = Writer::finish(Obj(vec![
        (0, Fv::I16(4)),
        (1, Fv::U8(header_type)),
        (2, Fv::Table(header)),
        (3, Fv::I64(body_len)),
    ]));
    let len =
        i32::try_from(meta.len()).map_err(|_| ArrowError::Limit("an Arrow schema is too large".into()))?;
    out.extend_from_slice(&(-1i32).to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&meta);
    out.extend_from_slice(body);
    Ok(())
}

/// A body buffer, padded to 8 bytes; its `(offset, length)`.
fn push_buffer(body: &mut Vec<u8>, bytes: &[u8]) -> (i64, i64) {
    let at = body.len();
    body.extend_from_slice(bytes);
    while !body.len().is_multiple_of(8) {
        body.push(0);
    }
    (at as i64, bytes.len() as i64)
}

fn bitmap(bits: impl Iterator<Item = bool>, n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n.div_ceil(8)];
    for (i, b) in bits.enumerate() {
        if b && let Some(byte) = out.get_mut(i / 8) {
            *byte |= 1 << (i % 8);
        }
    }
    out
}

/// Writes `batch` as an Arrow IPC stream: the schema, one record batch, the end marker. Columns
/// are Null, Bool, signed Int, 32- or 64-bit Float, 128-bit Decimal, Date32, Time (32 bits in
/// milliseconds, else 64), Duration, Timestamp, Utf8 or Binary; every field is nullable.
pub fn write_stream(batch: &Batch) -> R<Vec<u8>> {
    let mut out = Vec::new();
    let fields = batch
        .fields
        .iter()
        .map(|f| {
            let (code, t) = type_obj(&f.ty)?;
            Ok(Obj(vec![
                (0, Fv::Str(f.name.clone())),
                (1, Fv::U8(1)),
                (2, Fv::U8(code)),
                (3, Fv::Table(t)),
                (5, Fv::Tables(Vec::new())),
            ]))
        })
        .collect::<R<Vec<_>>>()?;
    message(
        &mut out,
        SCHEMA,
        Obj(vec![(0, Fv::I16(0)), (1, Fv::Tables(fields))]),
        &[],
    )?;
    let n = batch.columns.first().map_or(0, Vec::len);
    let mut body = Vec::new();
    let mut nodes = Vec::new();
    let mut buffers = Vec::new();
    let wrong =
        |f: &Field| ArrowError::Unsupported(format!("a value of column `{}` is not of its type", f.name));
    for (f, col) in batch.fields.iter().zip(&batch.columns) {
        if col.len() != n {
            return bad("the columns differ in length");
        }
        let nulls = col.iter().filter(|c| **c == Cell::Null).count();
        nodes.push((n as i64, nulls as i64));
        if f.ty == ArrowType::Null {
            continue;
        }
        buffers.push(push_buffer(
            &mut body,
            &bitmap(col.iter().map(|c| *c != Cell::Null), n),
        ));
        match &f.ty {
            ArrowType::Utf8 { .. } | ArrowType::Binary { .. } => {
                let mut offsets: Vec<u8> = Vec::with_capacity(4 * (n + 1));
                let mut data: Vec<u8> = Vec::new();
                offsets.extend_from_slice(&0i32.to_le_bytes());
                for c in col {
                    match c {
                        Cell::Text(t) => data.extend_from_slice(t.as_bytes()),
                        Cell::Bytes(b) => data.extend_from_slice(b),
                        Cell::Null => {}
                        _ => return Err(wrong(f)),
                    }
                    let end = i32::try_from(data.len())
                        .map_err(|_| ArrowError::Limit("an Arrow column holds more than 2 GiB".into()))?;
                    offsets.extend_from_slice(&end.to_le_bytes());
                }
                buffers.push(push_buffer(&mut body, &offsets));
                buffers.push(push_buffer(&mut body, &data));
            }
            ArrowType::Bool => {
                let bits = col.iter().map(|c| matches!(c, Cell::Bool(true)));
                buffers.push(push_buffer(&mut body, &bitmap(bits, n)));
            }
            ty => {
                let mut values = Vec::new();
                for c in col {
                    match (ty, c) {
                        (ArrowType::Int { bits, signed: true }, Cell::Int(v)) => match bits {
                            8 => values
                                .extend_from_slice(&i8::try_from(*v).map_err(|_| wrong(f))?.to_le_bytes()),
                            16 => values
                                .extend_from_slice(&i16::try_from(*v).map_err(|_| wrong(f))?.to_le_bytes()),
                            32 => values
                                .extend_from_slice(&i32::try_from(*v).map_err(|_| wrong(f))?.to_le_bytes()),
                            _ => values
                                .extend_from_slice(&i64::try_from(*v).map_err(|_| wrong(f))?.to_le_bytes()),
                        },
                        (ArrowType::Float { bits: 32 }, Cell::Float(x)) => {
                            values.extend_from_slice(&(*x as f32).to_le_bytes())
                        }
                        (
                            ArrowType::Decimal { scale, bits: 128, .. },
                            Cell::Decimal { unscaled, scale: s },
                        ) if i64::from(*scale) == i64::from(*s) => {
                            values.extend_from_slice(&unscaled.to_le_bytes())
                        }
                        (ArrowType::Float { bits: 64 }, Cell::Float(x)) => {
                            values.extend_from_slice(&x.to_le_bytes())
                        }
                        (ArrowType::Date { millis: false }, Cell::Date(d)) => {
                            let d = i32::try_from(*d).map_err(|_| wrong(f))?;
                            values.extend_from_slice(&d.to_le_bytes());
                        }
                        (
                            ArrowType::Time {
                                unit: Unit::Milli,
                                bits: 32,
                            },
                            Cell::Time(t),
                        ) => {
                            let ms = Unit::Milli.of_ticks(*t).and_then(|ms| i32::try_from(ms).ok());
                            values.extend_from_slice(&ms.ok_or_else(|| wrong(f))?.to_le_bytes());
                        }
                        (ArrowType::Timestamp { unit, .. }, Cell::Timestamp(t))
                        | (ArrowType::Time { unit, bits: 64 }, Cell::Time(t))
                        | (ArrowType::Duration { unit }, Cell::Duration(t)) => {
                            let t = unit.of_ticks(*t).ok_or_else(|| wrong(f))?;
                            values.extend_from_slice(&t.to_le_bytes());
                        }
                        (_, Cell::Null) => {
                            let width = match ty {
                                ArrowType::Date { .. }
                                | ArrowType::Time { bits: 32, .. }
                                | ArrowType::Float { bits: 32 } => 4,
                                ArrowType::Int { bits, .. } => usize::from(*bits / 8),
                                ArrowType::Decimal { .. } => 16,
                                _ => 8,
                            };
                            values.extend(std::iter::repeat_n(0u8, width));
                        }
                        _ => return Err(wrong(f)),
                    }
                }
                buffers.push(push_buffer(&mut body, &values));
            }
        }
    }
    let header = Obj(vec![
        (0, Fv::I64(n as i64)),
        (1, Fv::Pairs(nodes)),
        (2, Fv::Pairs(buffers)),
    ]);
    message(&mut out, RECORD_BATCH, header, &body)?;
    out.extend_from_slice(&(-1i32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: Caps = Caps {
        max_rows: 1000,
        max_columns: 100,
        max_bytes: 1 << 20,
    };

    fn field(name: &str, code: u8, t: Obj, dictionary: Option<Obj>) -> Obj {
        let mut f = vec![
            (0, Fv::Str(name.into())),
            (1, Fv::U8(1)),
            (2, Fv::U8(code)),
            (3, Fv::Table(t)),
        ];
        if let Some(d) = dictionary {
            f.push((4, Fv::Table(d)));
        }
        Obj(f)
    }

    fn schema_obj(fields: Vec<Obj>) -> Obj {
        Obj(vec![(1, Fv::Tables(fields))])
    }

    fn batch_obj(n: i64, nodes: Vec<(i64, i64)>, buffers: Vec<(i64, i64)>) -> Obj {
        Obj(vec![
            (0, Fv::I64(n)),
            (1, Fv::Pairs(nodes)),
            (2, Fv::Pairs(buffers)),
        ])
    }

    /// A message without the continuation marker (streams written before Arrow 0.15).
    fn legacy(out: &mut Vec<u8>, header_type: u8, header: Obj, body: &[u8]) {
        let meta = Writer::finish(Obj(vec![
            (0, Fv::I16(3)),
            (1, Fv::U8(header_type)),
            (2, Fv::Table(header)),
            (3, Fv::I64(body.len() as i64)),
        ]));
        out.extend_from_slice(&(meta.len() as i32).to_le_bytes());
        out.extend_from_slice(&meta);
        out.extend_from_slice(body);
    }

    #[test]
    fn files_with_dictionaries_and_narrow_types_are_read() {
        let int32 = || Obj(vec![(0, Fv::I32(32)), (1, Fv::U8(1))]);
        let fields = vec![
            field("k", 2, int32(), None),
            field(
                "c",
                5,
                Obj(vec![]),
                Some(Obj(vec![
                    (0, Fv::I64(7)),
                    (1, Fv::Table(Obj(vec![(0, Fv::I32(8)), (1, Fv::U8(1))]))),
                ])),
            ),
            field("h", 3, Obj(vec![(0, Fv::I16(0))]), None),
            field(
                "ts",
                10,
                Obj(vec![(0, Fv::I16(2)), (1, Fv::Str("+01:00".into()))]),
                None,
            ),
            field("dec", 7, Obj(vec![(0, Fv::I32(10)), (1, Fv::I32(2))]), None),
        ];
        let mut out = b"ARROW1\0\0".to_vec();
        message(&mut out, SCHEMA, schema_obj(fields), &[]).unwrap();
        // the dictionary: "x", "y"
        let mut body = Vec::new();
        let dict_buffers = vec![
            push_buffer(&mut body, &[]),
            push_buffer(&mut body, &[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]),
            push_buffer(&mut body, b"xy"),
        ];
        let dict = Obj(vec![
            (0, Fv::I64(7)),
            (1, Fv::Table(batch_obj(2, vec![(2, 0)], dict_buffers))),
        ]);
        message(&mut out, DICTIONARY_BATCH, dict, &body).unwrap();
        // three rows; the second k is null
        let mut body = Vec::new();
        let mut buffers = vec![push_buffer(&mut body, &[0b101])];
        let ks: Vec<u8> = [1i32, 0, -3].iter().flat_map(|v| v.to_le_bytes()).collect();
        buffers.push(push_buffer(&mut body, &ks));
        buffers.push(push_buffer(&mut body, &[]));
        buffers.push(push_buffer(&mut body, &[1, 0, 1]));
        buffers.push(push_buffer(&mut body, &[]));
        // 1.5, -2, infinity in half precision
        let hs: Vec<u8> = [0x3E00u16, 0xC000, 0x7C00]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        buffers.push(push_buffer(&mut body, &hs));
        buffers.push(push_buffer(&mut body, &[]));
        let ts: Vec<u8> = [1_500i64, -1_500, 86_400_000_000]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        buffers.push(push_buffer(&mut body, &ts));
        buffers.push(push_buffer(&mut body, &[]));
        let decs: Vec<u8> = [12_345i128, -5, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        buffers.push(push_buffer(&mut body, &decs));
        let nodes = vec![(3, 1), (3, 0), (3, 0), (3, 0), (3, 0)];
        message(&mut out, RECORD_BATCH, batch_obj(3, nodes, buffers), &body).unwrap();
        out.extend_from_slice(&(-1i32).to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        // a footer this reader does not need, its length, the magic
        out.extend_from_slice(&[0xAB; 8]);
        out.extend_from_slice(&8i32.to_le_bytes());
        out.extend_from_slice(b"ARROW1");
        // the texts of the dictionary (2 bytes) and those its three rows repeat
        let held = |max_bytes| read(&out, &Caps { max_bytes, ..CAPS });
        assert!(held(5).is_ok() && matches!(held(4), Err(ArrowError::Limit(_))));
        let got = read(&out, &CAPS).unwrap();
        let types: Vec<ArrowType> = got.fields.iter().map(|f| f.ty.clone()).collect();
        assert_eq!(
            types,
            [
                ArrowType::Int {
                    bits: 32,
                    signed: true
                },
                ArrowType::Utf8 { large: false },
                ArrowType::Float { bits: 16 },
                ArrowType::Timestamp {
                    unit: Unit::Micro,
                    zoned: true
                },
                ArrowType::Decimal {
                    precision: 10,
                    scale: 2,
                    bits: 128
                },
            ]
        );
        assert_eq!(got.columns[0], [Cell::Int(1), Cell::Null, Cell::Int(-3)]);
        let text = |s: &str| Cell::Text(s.into());
        assert_eq!(got.columns[1], [text("y"), text("x"), text("y")]);
        assert_eq!(
            got.columns[2],
            [Cell::Float(1.5), Cell::Float(-2.0), Cell::Float(f64::INFINITY)]
        );
        assert_eq!(
            got.columns[3],
            [
                Cell::Timestamp(15_000),
                Cell::Timestamp(-15_000),
                Cell::Timestamp(864_000_000_000)
            ]
        );
        assert_eq!(
            got.columns[4][0],
            Cell::Decimal {
                unscaled: 12_345,
                scale: 2
            }
        );
    }

    #[test]
    fn legacy_streams_and_written_streams_are_read() {
        let mut out = Vec::new();
        let f = field("n", 3, Obj(vec![(0, Fv::I16(2))]), None);
        legacy(&mut out, SCHEMA, schema_obj(vec![f]), &[]);
        let mut body = Vec::new();
        let buffers = vec![
            push_buffer(&mut body, &[]),
            push_buffer(&mut body, &2.5f64.to_le_bytes()),
        ];
        legacy(&mut out, RECORD_BATCH, batch_obj(1, vec![(1, 0)], buffers), &body);
        out.extend_from_slice(&0i32.to_le_bytes());
        let got = read(&out, &CAPS).unwrap();
        assert_eq!(got.columns, [vec![Cell::Float(2.5)]]);
        // what the writer writes reads back
        let batch = Batch {
            fields: vec![
                Field {
                    name: "t".into(),
                    ty: ArrowType::Utf8 { large: false },
                },
                Field {
                    name: "z".into(),
                    ty: ArrowType::Null,
                },
                Field {
                    name: "b".into(),
                    ty: ArrowType::Bool,
                },
            ],
            columns: vec![
                vec![Cell::Text("é".into()), Cell::Null, Cell::Text(String::new())],
                vec![Cell::Null; 3],
                vec![Cell::Bool(true), Cell::Bool(false), Cell::Null],
            ],
        };
        assert_eq!(read(&write_stream(&batch).unwrap(), &CAPS).unwrap(), batch);
    }

    #[test]
    fn hostile_and_unsupported_files_are_refused() {
        let batch = Batch {
            fields: vec![Field {
                name: "i".into(),
                ty: ArrowType::Int {
                    bits: 64,
                    signed: true,
                },
            }],
            columns: vec![vec![Cell::Int(1), Cell::Int(2), Cell::Null]],
        };
        let bytes = write_stream(&batch).unwrap();
        // every cut and every flipped byte gives an error or a table, never a panic
        for n in 0..bytes.len() {
            let _ = read(&bytes[..n], &CAPS);
            let mut b = bytes.clone();
            b[n] ^= 0xFF;
            let _ = read(&b, &CAPS);
        }
        let few = Caps { max_rows: 2, ..CAPS };
        assert!(matches!(read(&bytes, &few), Err(ArrowError::Limit(_))));
        // a list column, a compressed batch, a big-endian schema
        let mut out = Vec::new();
        message(
            &mut out,
            SCHEMA,
            schema_obj(vec![field("l", 12, Obj(vec![]), None)]),
            &[],
        )
        .unwrap();
        assert!(matches!(read(&out, &CAPS), Err(ArrowError::Unsupported(m)) if m.contains("lists")));
        let mut out = Vec::new();
        let f = field("n", 3, Obj(vec![(0, Fv::I16(2))]), None);
        message(&mut out, SCHEMA, schema_obj(vec![f]), &[]).unwrap();
        let mut rb = batch_obj(0, vec![(0, 0)], vec![(0, 0), (0, 0)]);
        rb.0.push((3, Fv::Table(Obj(vec![(0, Fv::U8(0))]))));
        message(&mut out, RECORD_BATCH, rb, &[]).unwrap();
        assert!(matches!(read(&out, &CAPS), Err(ArrowError::Unsupported(m)) if m.contains("compressed")));
        let mut out = Vec::new();
        message(
            &mut out,
            SCHEMA,
            Obj(vec![(0, Fv::I16(1)), (1, Fv::Tables(vec![]))]),
            &[],
        )
        .unwrap();
        assert!(matches!(read(&out, &CAPS), Err(ArrowError::Unsupported(_))));
        assert!(matches!(read(b"", &CAPS), Err(ArrowError::Malformed(_))));
    }
}

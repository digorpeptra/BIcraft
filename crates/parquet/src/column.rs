//! The flat schema's leaves, their types (`docs/formats/parquet.md`, *Types*) and the pages of
//! their column chunks.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::codec;
use crate::encoding::{self as enc, Cur, Phys, PhysType};
use crate::meta::{self, ChunkMeta, FileMeta, Logical, SchemaElement, Unit};
use crate::typed::Validity;
use crate::{Budget, Caps, ColumnType, Error, Pages, Result, Source, Value};

/// How physical values become [`Value`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conv {
    Bool,
    /// Signed integers as they are.
    Int,
    /// An `INT32` read as unsigned.
    UInt32,
    /// An `INT64` read as unsigned (an exact decimal).
    UInt64,
    Float,
    /// Two bytes, the low one first.
    Half,
    Decimal(u32),
    Date,
    Time(Unit),
    Timestamp(Unit),
    Int96,
    Text,
    Bytes,
    Uuid,
    Null,
}

/// A leaf column of the flat schema.
#[derive(Debug, Clone)]
pub struct Leaf {
    pub name: String,
    pub phys: PhysType,
    pub optional: bool,
    pub ty: ColumnType,
    pub conv: Conv,
}

/// Adds the column's name to an error.
pub fn name_error(e: Error, column: &str) -> Error {
    match e {
        Error::Malformed(m) => Error::Malformed(format!("column '{column}': {m}")),
        Error::Unsupported(m) => Error::Unsupported(format!("column '{column}': {m}")),
        Error::Limit(m) => Error::Limit(m),
    }
}

fn unsupported(what: impl Into<String>) -> Error {
    Error::Unsupported(what.into())
}

pub(crate) fn phys_type(e: &SchemaElement) -> Result<PhysType> {
    Ok(match e.ty {
        Some(0) => PhysType::Boolean,
        Some(1) => PhysType::Int32,
        Some(2) => PhysType::Int64,
        Some(3) => PhysType::Int96,
        Some(4) => PhysType::Float,
        Some(5) => PhysType::Double,
        Some(6) => PhysType::ByteArray,
        Some(7) => PhysType::Fixed(
            e.type_length
                .and_then(|l| usize::try_from(l).ok())
                .ok_or_else(|| Error::Malformed("a FIXED_LEN_BYTE_ARRAY without a length".into()))?,
        ),
        _ => return Err(Error::Malformed("an unknown physical type".into())),
    })
}

fn scale(s: i32) -> Result<u32> {
    u32::try_from(s)
        .ok()
        .filter(|s| *s <= 76)
        .ok_or_else(|| Error::Malformed("a decimal scale out of range".into()))
}

/// The column type and conversion of a leaf, from its logical type, else its converted type,
/// else its physical type.
pub(crate) fn leaf_type(e: &SchemaElement, p: PhysType) -> Result<(ColumnType, Conv)> {
    use ColumnType as T;
    use PhysType as P;
    let ints = matches!(p, P::Int32 | P::Int64);
    let int_conv = |p| if p == P::Int32 { T::Int32 } else { T::Int64 };
    let plain = || match p {
        P::Boolean => (T::Logical, Conv::Bool),
        P::Int32 | P::Int64 => (int_conv(p), Conv::Int),
        P::Int96 => (T::DateTime, Conv::Int96),
        P::Float => (T::Single, Conv::Float),
        P::Double => (T::Double, Conv::Float),
        P::ByteArray | P::Fixed(_) => (T::Binary, Conv::Bytes),
    };
    let (t, c) = if let Some(l) = e.logical {
        match l {
            Logical::String | Logical::Enum | Logical::Json => (T::Text, Conv::Text),
            Logical::Bson => (T::Binary, Conv::Bytes),
            Logical::Decimal { scale: s, .. } => (T::Decimal, Conv::Decimal(scale(s)?)),
            Logical::Date => (T::Date, Conv::Date),
            Logical::Time { unit, .. } => (T::Time, Conv::Time(unit)),
            Logical::Timestamp { utc, unit } => (
                if utc { T::DateTimeZone } else { T::DateTime },
                Conv::Timestamp(unit),
            ),
            Logical::Integer { bits, signed } => match (bits, signed) {
                (8, true) => (T::Int8, Conv::Int),
                (16, true) => (T::Int16, Conv::Int),
                (32, true) => (T::Int32, Conv::Int),
                (64, true) => (T::Int64, Conv::Int),
                (8, false) => (T::Byte, Conv::UInt32),
                (16 | 32, false) => (T::Int64, Conv::UInt32),
                (64, false) => (T::Decimal, Conv::UInt64),
                _ => return Err(Error::Malformed(format!("an integer of {bits} bits"))),
            },
            Logical::Unknown => (T::Null, Conv::Null),
            Logical::Uuid => (T::Text, Conv::Uuid),
            Logical::Float16 => (T::Single, Conv::Half),
            Logical::Map | Logical::List => {
                return Err(unsupported("nested columns (MAP, LIST) are not read"));
            }
            // (the format: a reader ignores an annotation it does not know)
            Logical::Other(_) => plain(),
        }
    } else if let Some(ct) = e.converted {
        match ct {
            0 | 4 | 19 => (T::Text, Conv::Text),
            20 => (T::Binary, Conv::Bytes),
            5 => (T::Decimal, Conv::Decimal(scale(e.scale.unwrap_or(0))?)),
            6 => (T::Date, Conv::Date),
            7 => (T::Time, Conv::Time(Unit::Millis)),
            8 => (T::Time, Conv::Time(Unit::Micros)),
            9 => (T::DateTimeZone, Conv::Timestamp(Unit::Millis)),
            10 => (T::DateTimeZone, Conv::Timestamp(Unit::Micros)),
            11 => (T::Byte, Conv::UInt32),
            12 | 13 => (T::Int64, Conv::UInt32),
            14 => (T::Decimal, Conv::UInt64),
            15 => (T::Int8, Conv::Int),
            16 => (T::Int16, Conv::Int),
            17 => (T::Int32, Conv::Int),
            18 => (T::Int64, Conv::Int),
            1..=3 => return Err(unsupported("nested columns (MAP, LIST) are not read")),
            21 => return Err(unsupported("INTERVAL values are not read")),
            other => return Err(unsupported(format!("converted type {other} is not read"))),
        }
    } else {
        plain()
    };
    // the physical types each conversion reads
    let fits = match c {
        Conv::Bool => p == P::Boolean,
        Conv::Int => ints,
        Conv::UInt32 | Conv::Date => p == P::Int32,
        Conv::UInt64 => p == P::Int64,
        Conv::Float => matches!(p, P::Float | P::Double),
        Conv::Half => p == P::Fixed(2),
        Conv::Decimal(_) => ints || matches!(p, P::ByteArray | P::Fixed(_)),
        Conv::Time(Unit::Millis) => p == P::Int32,
        Conv::Time(_) | Conv::Timestamp(_) => p == P::Int64,
        Conv::Int96 => p == P::Int96,
        Conv::Text | Conv::Bytes => matches!(p, P::ByteArray | P::Fixed(_)),
        Conv::Uuid => p == P::Fixed(16),
        Conv::Null => true,
    };
    if !fits && e.logical.is_some() {
        return Ok(plain());
    }
    if !fits {
        return Err(Error::Malformed(
            "a logical type on a physical type that cannot hold it".into(),
        ));
    }
    Ok((t, c))
}

/// A column of the root that is not one leaf of a value a row: its name, and why it is not read.
#[derive(Debug, Clone)]
pub struct Aside {
    pub name: String,
    /// Its first leaf's place among the row groups' column chunks.
    pub chunk: usize,
    why: &'static str,
}

impl Aside {
    /// The error of a reader of flat columns.
    pub fn refused(&self) -> Error {
        unsupported(format!(
            "column '{}' {}; only flat columns are read",
            self.name, self.why
        ))
    }
}

/// A file's columns.
#[derive(Debug, Default)]
pub struct Columns {
    /// Those that hold one value a row, each with its place among the row groups' column chunks.
    pub flat: Vec<(usize, Leaf)>,
    /// The nested groups and repeated fields.
    pub nested: Vec<Aside>,
    /// The leaves of both: a row group's column chunks.
    pub chunks: usize,
}

/// The elements after the first `count` fields of `rest`, and the leaves among those.
fn after(rest: &[SchemaElement], count: i32) -> Result<(&[SchemaElement], usize)> {
    let (mut rest, mut left, mut leaves) = (rest, i64::from(count), 0usize);
    while left > 0 {
        let short = || Error::Malformed("a group counts more fields than the schema holds".into());
        let (e, more) = rest.split_first().ok_or_else(short)?;
        rest = more;
        left -= 1;
        match e.ty {
            Some(_) => leaves += 1,
            None => left = left.saturating_add(i64::from(e.num_children.unwrap_or(0).max(0))),
        }
    }
    Ok((rest, leaves))
}

/// The columns of a file's root.
pub fn columns(meta: &FileMeta) -> Result<Columns> {
    let (root, mut rest) = meta
        .schema
        .split_first()
        .ok_or_else(|| Error::Malformed("an empty schema".into()))?;
    let mut out = Columns::default();
    let mut fields = 0i64;
    while let Some((e, more)) = rest.split_first() {
        fields += 1;
        let group = e.num_children.is_some_and(|n| n > 0) || e.ty.is_none();
        if group || e.repetition == Some(2) {
            out.nested.push(Aside {
                name: e.name.clone(),
                chunk: out.chunks,
                why: if group { "is a nested group" } else { "is repeated" },
            });
            let (next, leaves) = after(more, if group { e.num_children.unwrap_or(0) } else { 0 })?;
            out.chunks += if group { leaves } else { 1 };
            rest = next;
            continue;
        }
        let phys = phys_type(e).map_err(|err| name_error(err, &e.name))?;
        let (ty, conv) = leaf_type(e, phys).map_err(|err| name_error(err, &e.name))?;
        let leaf = Leaf {
            name: e.name.clone(),
            phys,
            optional: e.repetition == Some(1),
            ty,
            conv,
        };
        out.flat.push((out.chunks, leaf));
        out.chunks += 1;
        rest = more;
    }
    if i64::from(root.num_children.unwrap_or(0)) != fields {
        return Err(Error::Malformed(
            "the schema's root counts another number of columns".into(),
        ));
    }
    Ok(out)
}

fn bad(what: &str) -> Error {
    Error::Malformed(what.to_string())
}

const TICKS_PER_DAY: i64 = 864_000_000_000;
/// The ticks of a thousandth of a second.
pub(crate) const TICKS_PER_MS: i64 = 10_000;

/// `v` of this unit in ticks of 100 ns, rounded down; one past what they hold is the last there is, which no date is.
#[inline]
pub(crate) fn to_ticks(v: i64, unit: Unit) -> i64 {
    match unit {
        Unit::Millis => v.saturating_mul(TICKS_PER_MS),
        Unit::Micros => v.saturating_mul(10),
        Unit::Nanos => v.div_euclid(100),
    }
}

pub(crate) fn time(v: i64, unit: Unit) -> Result<Value> {
    let ticks = to_ticks(v, unit);
    if !(0..TICKS_PER_DAY).contains(&ticks) {
        return Err(bad("a time of day out of range"));
    }
    Ok(Value::Time(ticks))
}

/// A half-precision number (IEEE 754 `binary16`), the low byte first; `None` for another length.
pub(crate) fn half(b: &[u8]) -> Option<f64> {
    let bits = u16::from_le_bytes(b.try_into().ok()?);
    let (exponent, fraction) = (i32::from(bits >> 10 & 0x1f), f64::from(bits & 0x3ff));
    let size = match exponent {
        0 => fraction * 2f64.powi(-24),
        31 if fraction == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        e => (1024.0 + fraction) * 2f64.powi(e - 25),
    };
    Some(if bits >> 15 == 1 { -size } else { size })
}

/// A big-endian two's complement unscaled decimal.
pub(crate) fn decimal_bytes(b: &[u8], scale: u32) -> Value {
    if b.len() <= 16 {
        let neg = b.first().is_some_and(|x| x & 0x80 != 0);
        let mut v: i128 = if neg { -1 } else { 0 };
        for x in b {
            v = (v << 8) | i128::from(*x);
        }
        return Value::Decimal { unscaled: v, scale };
    }
    // wider than 128 bits: the double
    let neg = b.first().is_some_and(|x| x & 0x80 != 0);
    let mut f = 0f64;
    for x in b {
        let x = if neg { !*x } else { *x };
        f = f * 256.0 + f64::from(x);
    }
    if neg {
        f = -(f + 1.0);
    }
    Value::Double(f / 10f64.powi(i32::try_from(scale).unwrap_or(i32::MAX)))
}

pub(crate) fn uuid(b: &[u8]) -> String {
    let mut s = String::with_capacity(36);
    for (i, x) in b.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{x:02x}"));
    }
    s
}

pub(crate) fn int96(b: &[u8; 12]) -> Result<Value> {
    let (nanos, day) = b.split_at(8);
    let nanos = i64::from_le_bytes(nanos.try_into().map_err(|_| bad("bad INT96"))?);
    let day = i64::from(u32::from_le_bytes(day.try_into().map_err(|_| bad("bad INT96"))?));
    // Julian day 2440588 is 1970-01-01
    let ticks = (day - 2_440_588)
        .saturating_mul(TICKS_PER_DAY)
        .saturating_add(nanos.div_euclid(100));
    Ok(Value::Timestamp(ticks))
}

/// Converts decoded physical values.
pub fn convert(p: Phys, c: Conv, budget: &mut Budget) -> Result<Vec<Value>> {
    let ints = |p: Phys| -> Result<Vec<i64>> {
        match p {
            Phys::I32(v) => Ok(v.into_iter().map(i64::from).collect()),
            Phys::I64(v) => Ok(v),
            _ => Err(bad("values of another physical type")),
        }
    };
    Ok(match c {
        Conv::Null => vec![Value::Null; p.len()],
        Conv::Bool => match p {
            Phys::Bool(v) => v.into_iter().map(Value::Bool).collect(),
            _ => return Err(bad("values of another physical type")),
        },
        Conv::Int => ints(p)?.into_iter().map(Value::Int).collect(),
        Conv::UInt32 => ints(p)?
            .into_iter()
            .map(|v| Value::Int(i64::from(v as u32)))
            .collect(),
        Conv::UInt64 => ints(p)?
            .into_iter()
            .map(|v| Value::Decimal {
                unscaled: i128::from(v as u64),
                scale: 0,
            })
            .collect(),
        Conv::Float => match p {
            Phys::F32(v) => v.into_iter().map(|x| Value::Double(f64::from(x))).collect(),
            Phys::F64(v) => v.into_iter().map(Value::Double).collect(),
            _ => return Err(bad("values of another physical type")),
        },
        Conv::Half => match p {
            Phys::Bytes(v) => {
                let halves = v.iter().map(|b| half(b).map(Value::Double));
                let halves: Option<Vec<Value>> = halves.collect();
                halves.ok_or_else(|| bad("a half-precision number of another length"))?
            }
            _ => return Err(bad("values of another physical type")),
        },
        Conv::Decimal(s) => match p {
            Phys::Bytes(v) => v.iter().map(|b| decimal_bytes(b, s)).collect(),
            other => ints(other)?
                .into_iter()
                .map(|v| Value::Decimal {
                    unscaled: i128::from(v),
                    scale: s,
                })
                .collect(),
        },
        Conv::Date => ints(p)?
            .into_iter()
            .map(|v| i32::try_from(v).map(Value::Date).map_err(|_| bad("bad date")))
            .collect::<Result<_>>()?,
        Conv::Time(u) => ints(p)?.into_iter().map(|v| time(v, u)).collect::<Result<_>>()?,
        Conv::Timestamp(u) => ints(p)?
            .into_iter()
            .map(|v| Value::Timestamp(to_ticks(v, u)))
            .collect(),
        Conv::Int96 => match p {
            Phys::I96(v) => v.iter().map(int96).collect::<Result<_>>()?,
            _ => return Err(bad("values of another physical type")),
        },
        Conv::Text | Conv::Bytes | Conv::Uuid => match p {
            Phys::Bytes(v) => {
                let mut out = Vec::with_capacity(v.len());
                for b in v {
                    budget.value(b.len())?;
                    out.push(match c {
                        Conv::Text => Value::Text(match String::from_utf8(b) {
                            Ok(s) => s,
                            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
                        }),
                        Conv::Uuid => Value::Text(uuid(&b)),
                        _ => Value::Bytes(b),
                    });
                }
                out
            }
            _ => return Err(bad("values of another physical type")),
        },
    })
}

/// `n` values of a data page's value section.
pub(crate) fn values(
    cur: &mut Cur,
    encoding: i32,
    leaf: &Leaf,
    n: usize,
    dict: Option<&[Value]>,
    budget: &mut Budget,
) -> Result<Vec<Value>> {
    if n == 0 {
        return Ok(Vec::new());
    }
    if matches!(encoding, enc::PLAIN_DICTIONARY | enc::RLE_DICTIONARY) {
        let dict = dict.ok_or_else(|| bad("a dictionary-encoded page without a dictionary page"))?;
        let w = *cur.take(1)?.first().ok_or_else(|| bad("truncated"))?;
        let idx = enc::hybrid(cur, u32::from(w), n)?;
        let mut out = Vec::with_capacity(n);
        for i in idx {
            let v = dict
                .get(i as usize)
                .ok_or_else(|| bad("a dictionary index out of range"))?;
            if let Value::Text(s) = v {
                budget.value(s.len())?;
            } else if let Value::Bytes(b) = v {
                budget.value(b.len())?;
            }
            out.push(v.clone());
        }
        return Ok(out);
    }
    if leaf.conv == Conv::Null {
        // (always null, whatever the page holds: the typed columns read nothing of it either)
        return Ok(vec![Value::Null; n]);
    }
    convert(page_phys(cur, encoding, leaf.phys, n, budget)?, leaf.conv, budget)
}

/// `n` values of a page encoded without a dictionary.
pub(crate) fn page_phys(
    cur: &mut Cur,
    encoding: i32,
    phys: PhysType,
    n: usize,
    budget: &mut Budget,
) -> Result<Phys> {
    Ok(match encoding {
        enc::PLAIN => enc::plain(phys, cur, n)?,
        enc::RLE if phys == PhysType::Boolean => {
            let len = cur.u32_le()? as usize;
            let mut sub = Cur::new(cur.take(len)?);
            Phys::Bool(enc::hybrid(&mut sub, 1, n)?.into_iter().map(|b| b == 1).collect())
        }
        enc::DELTA_BINARY_PACKED if phys == PhysType::Int32 || phys == PhysType::Int64 => {
            let v = enc::delta_binary_packed(cur, n)?;
            if v.len() != n {
                return Err(bad("a page holds another number of values than it says"));
            }
            if phys == PhysType::Int32 {
                Phys::I32(v.into_iter().map(|x| x as i32).collect())
            } else {
                Phys::I64(v)
            }
        }
        enc::DELTA_LENGTH_BYTE_ARRAY if phys == PhysType::ByteArray => {
            Phys::Bytes(enc::delta_length(cur, n)?)
        }
        enc::DELTA_BYTE_ARRAY if matches!(phys, PhysType::ByteArray | PhysType::Fixed(_)) => {
            let v = enc::delta_byte_array(cur, n, budget)?;
            if let PhysType::Fixed(l) = phys
                && v.iter().any(|b| b.len() != l)
            {
                return Err(bad("a fixed-length value of another length"));
            }
            Phys::Bytes(v)
        }
        enc::BYTE_STREAM_SPLIT => enc::byte_stream_split(phys, cur, n)?,
        other => {
            return Err(unsupported(format!(
                "{} values of this type are not read",
                enc::name(other)
            )));
        }
    })
}

/// Appends `vals` to `out`, putting nulls where the definition levels say.
fn interleave(out: &mut Vec<Value>, levels: Option<&Validity>, vals: Vec<Value>) -> Result<()> {
    match levels {
        None => out.extend(vals),
        Some(levels) => {
            let mut it = vals.into_iter();
            for defined in levels.iter() {
                out.push(if defined {
                    it.next()
                        .ok_or_else(|| bad("fewer values than definition levels"))?
                } else {
                    Value::Null
                });
            }
        }
    }
    Ok(())
}

/// Which of the `n` values of a page its definition levels say are defined; `None` when every one is (the
/// pages' common case).
fn levels(cur: &mut Cur, n: usize) -> Result<Option<Validity>> {
    let mut out = Validity::default();
    while out.rows() < n {
        if cur.left() == 0 {
            return Err(bad("an RLE run is truncated"));
        }
        let header = cur.uleb()?;
        let count = usize::try_from(header >> 1).unwrap_or(usize::MAX);
        let want = n.saturating_sub(out.rows());
        if header & 1 == 0 {
            // a run of one level
            let word = match cur.take(1)? {
                [0] => 0,
                [1] => u64::MAX,
                _ => return Err(bad("a definition level over the maximum")),
            };
            let mut left = count.min(want);
            while left > 0 {
                let rows = left.min(64);
                out.push_bits(
                    if rows == 64 {
                        word
                    } else {
                        word & ((1 << rows) - 1)
                    },
                    rows,
                );
                left -= rows;
            }
            continue;
        }
        // groups of eight levels, one bit each; the last run may stop short of its padding
        let data = cur.take(count.min(cur.left()))?;
        if data.is_empty() {
            return Err(bad("an RLE run is truncated"));
        }
        let mut left = data.len().saturating_mul(8).min(want);
        for bytes in data.chunks(8) {
            let mut word = [0u8; 8];
            for (to, from) in word.iter_mut().zip(bytes) {
                *to = *from;
            }
            let rows = left.min(bytes.len() * 8);
            let word = u64::from_le_bytes(word);
            out.push_bits(
                if rows == 64 {
                    word
                } else {
                    word & ((1 << rows) - 1)
                },
                rows,
            );
            left -= rows;
            if left == 0 {
                break;
            }
        }
    }
    Ok((out.nulls() > 0).then_some(out))
}

pub(crate) fn size(v: i32, caps: &Caps) -> Result<usize> {
    let n = usize::try_from(v).map_err(|_| bad("a negative page size"))?;
    if n > caps.max_page_bytes {
        return Err(Error::Limit(format!(
            "a Parquet page is larger than {} bytes",
            caps.max_page_bytes
        )));
    }
    Ok(n)
}

/// Where a column chunk lies in the file: its offset and length.
pub fn chunk_range(chunk: &ChunkMeta) -> Result<(u64, usize)> {
    if chunk.file_path.is_some() {
        return Err(unsupported("the column is stored in another file"));
    }
    if !chunk.has_meta {
        return Err(bad("a column chunk without metadata"));
    }
    let start = match chunk.dictionary_page_offset {
        Some(d) if d > 0 => d.min(chunk.data_page_offset),
        _ => chunk.data_page_offset,
    };
    let start = u64::try_from(start).map_err(|_| bad("a negative page offset"))?;
    let len = usize::try_from(chunk.total_compressed).map_err(|_| bad("a negative chunk size"))?;
    start
        .checked_add(len as u64)
        .ok_or_else(|| bad("a chunk past the end"))?;
    Ok((start, len))
}

/// What a column chunk's pages are decoded into: [`Value`]s (the reader's [`read_chunk`]), or
/// typed buffers ([`read_chunk_typed`]).
pub(crate) trait Target {
    type Dict;
    /// The rows appended so far.
    fn len(&self) -> usize;
    /// Whether [`Target::plain_dictionary`] reads some dictionaries.
    const PLAIN: bool = false;
    /// The dictionary of the `n` `PLAIN` values of a page, `None` when [`Target::dictionary`] makes it of
    /// them.
    fn plain_dictionary(
        &mut self,
        _bytes: &[u8],
        _n: usize,
        _leaf: &Leaf,
        _budget: &mut Budget,
    ) -> Result<Option<Self::Dict>> {
        Ok(None)
    }
    /// The dictionary page's values.
    fn dictionary(&mut self, phys: Phys, leaf: &Leaf, budget: &mut Budget) -> Result<Self::Dict>;
    /// One data page: `nn` defined values among the rows `levels` describes.
    fn page(
        &mut self,
        cur: &mut Cur,
        encoding: i32,
        levels: Option<&Validity>,
        nn: usize,
        dict: Option<&Self::Dict>,
        budget: &mut Budget,
    ) -> Result<()>;
    /// [`Target::page`] of a page of its own, its values from `at` on, whose buffer may be kept: it is given
    /// back, and nothing is read, when it is not.
    fn take_page(
        &mut self,
        page: Vec<u8>,
        _at: usize,
        _encoding: i32,
        _levels: Option<&Validity>,
        _nn: usize,
        _budget: &mut Budget,
    ) -> Result<Option<Vec<u8>>> {
        Ok(Some(page))
    }
    /// Keeps the first `rows` rows.
    fn truncate(&mut self, rows: usize);
}

/// The [`Value`]s of a column chunk: the reader's own API. They are appended after the `first`
/// values `out` held before.
struct AsValues<'a> {
    out: &'a mut Vec<Value>,
    first: usize,
    leaf: &'a Leaf,
}

impl Target for AsValues<'_> {
    type Dict = Vec<Value>;

    fn len(&self) -> usize {
        self.out.len().saturating_sub(self.first)
    }

    fn dictionary(&mut self, phys: Phys, leaf: &Leaf, budget: &mut Budget) -> Result<Vec<Value>> {
        convert(phys, leaf.conv, budget)
    }

    fn page(
        &mut self,
        cur: &mut Cur,
        encoding: i32,
        levels: Option<&Validity>,
        nn: usize,
        dict: Option<&Vec<Value>>,
        budget: &mut Budget,
    ) -> Result<()> {
        let vals = values(cur, encoding, self.leaf, nn, dict.map(Vec::as_slice), budget)?;
        interleave(self.out, levels, vals)
    }

    fn truncate(&mut self, rows: usize) {
        self.out.truncate(self.first.saturating_add(rows));
    }
}

/// Reads the first `take` values of one column chunk of `rows` rows (`data`: the chunk's bytes,
/// [`chunk_range`]; `(rows, take)`), appending them to `out`; the pages after them are not
/// decoded. `with`: the caps, and the buffers pages are decompressed in.
pub fn read_chunk(
    data: &[u8],
    chunk: &ChunkMeta,
    leaf: &Leaf,
    (rows, take): (usize, usize),
    with: (&Caps, &Pages),
    budget: &mut Budget,
    out: &mut Vec<Value>,
) -> Result<()> {
    read_chunk_into(
        data,
        chunk,
        leaf,
        (rows, take),
        with,
        budget,
        &mut AsValues {
            first: out.len(),
            out,
            leaf,
        },
    )
}

/// [`read_chunk`] into typed buffers (G136, [`crate::typed::ColumnValues`]).
pub fn read_chunk_typed(
    data: &[u8],
    chunk: &ChunkMeta,
    leaf: &Leaf,
    (rows, take): (usize, usize),
    with: (&Caps, &Pages),
    budget: &mut Budget,
) -> Result<crate::typed::ColumnValues> {
    let mut target = crate::typed::AsTyped::new(leaf, take.min(rows), false);
    read_chunk_into(data, chunk, leaf, (rows, take), with, budget, &mut target)?;
    Ok(target.finish())
}

/// One data page of a [`Pieces`].
#[derive(Debug)]
struct PageAt {
    header: meta::PageHeader,
    body: Range<usize>,
    /// Its rows in the chunk.
    rows: Range<usize>,
    /// The dictionary page came before it.
    coded: bool,
}

/// The bytes of a column chunk held once it is open: a longer one is read again page by page (few in
/// tests, as [`HEADER`]).
const HELD: usize = if cfg!(test) { 200 } else { 1 << 20 };
/// The bytes read at the start of each page of a longer one, to find its header.
const HEADER: usize = if cfg!(test) { 8 } else { 4 << 10 };

/// Where the bytes of a column chunk are: from `start` of its source on.
pub(crate) struct Place {
    pub(crate) start: u64,
    pub(crate) len: usize,
}

/// A column chunk whose pages are found and whose dictionary is decoded, so that any thread can decode
/// any range of its rows ([`Pieces::read`]).
pub(crate) struct Pieces {
    place: Place,
    /// The whole chunk, when it is short.
    data: Option<Vec<u8>>,
    codec: i32,
    pages: Vec<PageAt>,
    dict: Option<crate::typed::Dict>,
    /// By page, its bytes once decompressed, from the range of rows that ends in it to the next one, which
    /// starts there.
    begun: Vec<Mutex<Option<Vec<u8>>>>,
}

/// The buffers used again, of bytes read and of pages.
pub(crate) type Buffers<'a> = (&'a Pages, &'a Pages);

/// `len` bytes of the chunk at `place` from `at` on, read into `spare`.
fn read_bytes(
    src: &mut impl Source,
    place: &Place,
    at: usize,
    len: usize,
    spare: Vec<u8>,
) -> Result<Vec<u8>> {
    let outside = || bad("a column chunk lies outside the file");
    let start = place.start.checked_add(at as u64).ok_or_else(outside)?;
    src.read_into(start, len, spare).map_err(|_| outside())
}

impl Pieces {
    /// The pages of the chunk at `place` of `src`, of `rows` rows.
    pub(crate) fn new(
        src: &mut impl Source,
        place: Place,
        (chunk, leaf): (&ChunkMeta, &Leaf),
        rows: usize,
        (caps, (reads, buffers)): (&Caps, Buffers<'_>),
        budget: &mut Budget,
    ) -> Result<Self> {
        check_chunk(chunk, leaf, rows)?;
        let whole = place.len <= HELD;
        // what is read of the chunk, from `from` on
        let mut held = read_bytes(
            src,
            &place,
            0,
            if whole { place.len } else { HEADER },
            reads.take(),
        )?;
        let mut from = 0usize;
        let mut pages = Vec::new();
        let mut dict = None;
        let (mut pos, mut row) = (0usize, 0usize);
        while row < rows {
            let mut ahead = HEADER;
            let (h, at) = loop {
                let rest = pos
                    .checked_sub(from)
                    .and_then(|at| held.get(at..))
                    .unwrap_or_default();
                let page = page_at(rest, pos, place.len, caps);
                let left = place.len.saturating_sub(pos);
                // a header may go on after the bytes read
                if whole || page.is_ok() || rest.len() >= left {
                    break page?;
                }
                ahead = ahead.saturating_mul(if rest.is_empty() { 1 } else { 4 });
                held = read_bytes(src, &place, pos, ahead.min(left), held)?;
                from = pos;
            };
            pos = at.end;
            if h.ty == meta::DICTIONARY_PAGE {
                if dict.is_some() {
                    return Err(bad("a second dictionary page"));
                }
                let unc = size(h.uncompressed, caps)?;
                let read;
                let body = if whole {
                    held.get(at).unwrap_or_default()
                } else {
                    read = read_bytes(src, &place, at.start, at.len(), reads.take())?;
                    &read
                };
                let mut target = crate::typed::AsTyped::new(leaf, 0, false);
                dict = Some(dictionary(
                    &h,
                    chunk.codec,
                    body,
                    unc,
                    leaf,
                    buffers,
                    budget,
                    &mut target,
                )?);
                continue;
            }
            let n = page_rows(&h, rows.saturating_sub(row))?;
            if n > 0 {
                pages.push(PageAt {
                    header: h,
                    body: at,
                    rows: row..row.saturating_add(n),
                    coded: dict.is_some(),
                });
                row = row.saturating_add(n);
            }
        }
        let data = if whole {
            Some(held)
        } else {
            reads.give(held);
            None
        };
        Ok(Self {
            place,
            data,
            codec: chunk.codec,
            begun: pages.iter().map(|_| Mutex::new(None)).collect(),
            pages,
            dict,
        })
    }

    /// The first row of each page.
    pub(crate) fn starts(&self) -> impl Iterator<Item = usize> {
        self.pages.iter().map(|p| p.rows.start)
    }

    /// The bytes of the pages once decompressed.
    pub(crate) fn size(&self) -> usize {
        let sizes = self.pages.iter().map(|p| p.header.uncompressed);
        sizes.fold(0, |sum, n| sum.saturating_add(usize::try_from(n).unwrap_or(0)))
    }

    /// The place where the bytes of page `at` wait for the next range.
    fn waiting(&self, at: usize) -> Option<MutexGuard<'_, Option<Vec<u8>>>> {
        let page = self.begun.get(at)?;
        // (a buffer is put or taken whole)
        Some(page.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The buffer of the bytes held, for the next chunk's.
    pub(crate) fn into_data(self) -> Option<Vec<u8>> {
        self.data
    }

    /// The values of `rows`, `src` being the chunk's source; `coded`: a column of numbers may be given by
    /// its codes; `marked`: texts may be left as the pages have them, with what it says of them.
    pub(crate) fn read(
        &self,
        src: &mut impl Source,
        leaf: &Leaf,
        rows: Range<usize>,
        (caps, (reads, buffers)): (&Caps, Buffers<'_>),
        budget: &mut Budget,
        (coded, marked, few): (bool, Option<(crate::typed::Marks, bool)>, Option<crate::Few>),
    ) -> Result<crate::typed::ColumnValues> {
        let first = self.pages.partition_point(|p| p.rows.end <= rows.start);
        let after = self.pages.partition_point(|p| p.rows.start < rows.end);
        let pages = self.pages.get(first..after).unwrap_or_default();
        // the page the range before this one ended in, if that one is done
        let mut ready = pages
            .first()
            .filter(|p| p.rows.start < rows.start)
            .and_then(|_| self.waiting(first)?.take());
        let to = pages.last().map_or(0, |p| p.body.end);
        let from = pages.get(usize::from(ready.is_some()));
        let from = from.map_or(to, |p| p.body.start);
        let read = match &self.data {
            Some(_) => None,
            None if from == to => None,
            None => Some(read_bytes(
                src,
                &self.place,
                from,
                to.saturating_sub(from),
                reads.take(),
            )?),
        };
        let mut target = crate::typed::AsTyped::new(leaf, rows.len(), coded);
        if let Some((marked, several)) = marked {
            target.mark_texts(marked, several);
        }
        if let Some(few) = few {
            target.keep_few(few, rows.len());
        }
        if let Some(dict) = self
            .dict
            .as_ref()
            .filter(|_| pages.first().is_some_and(|p| p.coded))
        {
            target.start_codes(dict);
        }
        // (a file may say more than it holds)
        let texts = pages
            .iter()
            .map(|p| usize::try_from(p.header.uncompressed).unwrap_or(0));
        let texts = texts.fold(0usize, usize::saturating_add);
        if matches!(pages, [page] if page.rows.start >= rows.start) {
            target.one_page();
        }
        let plain = |p: &PageAt| {
            let data = p.header.data.as_ref().map(|d| d.encoding);
            data.or(p.header.v2.as_ref().map(|d| d.encoding)) == Some(enc::PLAIN)
        };
        if self.dict.is_some() && pages.iter().any(plain) {
            target.dictionary_given_up();
        }
        target.expect_bytes(texts.min(to.saturating_sub(from).saturating_mul(8)));
        let mut spare = buffers.take();
        for (at, page) in (first..).zip(pages) {
            let body = match (&self.data, &read) {
                (Some(data), _) => data.get(page.body.clone()),
                (None, Some(read)) => {
                    let at = |at: usize| at.checked_sub(from);
                    at(page.body.start)
                        .zip(at(page.body.end))
                        .and_then(|(a, b)| read.get(a..b))
                }
                _ => None,
            };
            let dict = self.dict.as_ref().filter(|_| page.coded);
            let n = page.rows.len();
            let wanted = rows.end.saturating_sub(page.rows.start).min(n);
            let (page_of, of) = ((&page.header, body.unwrap_or_default()), (self.codec, leaf));
            let ready = ready.take();
            // (only the first page may start before the rows)
            target.pass(rows.start.saturating_sub(page.rows.start));
            spare = data_page(
                page_of,
                ready,
                (n, wanted),
                of,
                caps,
                spare,
                dict,
                budget,
                &mut target,
            )?;
            if page.rows.end > rows.end
                && !spare.is_empty()
                && self.codec != codec::UNCOMPRESSED
                // (the levels of the other form are not in the part decompressed)
                && page.header.ty == meta::DATA_PAGE
                && let Some(mut page) = self.waiting(at)
            {
                *page = Some(std::mem::replace(&mut spare, buffers.take()));
            }
            let before = target.still_ahead();
            if before > 0 {
                target.skip(before, budget);
            }
        }
        target.truncate(rows.len());
        buffers.give(spare);
        if let Some(read) = read {
            reads.give(read);
        }
        Ok(target.finish())
    }
}

/// The buffer of a page that was decompressed.
fn used(page: Cow<'_, [u8]>) -> Vec<u8> {
    match page {
        Cow::Owned(buffer) => buffer,
        Cow::Borrowed(_) => Vec::new(),
    }
}

/// Refuses a column chunk of another physical type than its leaf's.
pub(crate) fn check_type(chunk: &ChunkMeta, leaf: &Leaf) -> Result<()> {
    let phys_code = match leaf.phys {
        PhysType::Boolean => 0,
        PhysType::Int32 => 1,
        PhysType::Int64 => 2,
        PhysType::Int96 => 3,
        PhysType::Float => 4,
        PhysType::Double => 5,
        PhysType::ByteArray => 6,
        PhysType::Fixed(_) => 7,
    };
    if chunk.ty != phys_code {
        return Err(bad("the column chunk's type differs from the schema's"));
    }
    Ok(())
}

/// The dictionary `target` makes of a dictionary page's `body`, whose header is `h`.
#[allow(clippy::too_many_arguments)]
fn dictionary<T: Target>(
    h: &meta::PageHeader,
    codec: i32,
    body: &[u8],
    unc: usize,
    leaf: &Leaf,
    pages: &Pages,
    budget: &mut Budget,
    target: &mut T,
) -> Result<T::Dict> {
    let n = dictionary_count(h, leaf.phys)?;
    if T::PLAIN {
        // straight from the page
        let bytes = codec::decompress(codec, body, unc, pages.take())?;
        let dict = target.plain_dictionary(&bytes, n, leaf, budget)?;
        pages.give(used(bytes));
        if let Some(dict) = dict {
            return Ok(dict);
        }
    }
    let (p, buffer) = dictionary_page(h, codec, body, unc, leaf.phys, pages.take())?;
    pages.give(buffer);
    target.dictionary(p, leaf, budget)
}

/// The values of a dictionary page's `body`, whose header is `h`.
pub(crate) fn dictionary_page(
    h: &meta::PageHeader,
    codec: i32,
    body: &[u8],
    unc: usize,
    phys: PhysType,
    spare: Vec<u8>,
) -> Result<(Phys, Vec<u8>)> {
    let n = dictionary_count(h, phys)?;
    let bytes = codec::decompress(codec, body, unc, spare)?;
    let values = enc::plain(phys, &mut Cur::new(&bytes), n)?;
    Ok((values, used(bytes)))
}

/// How many values a dictionary page of header `h` holds.
fn dictionary_count(h: &meta::PageHeader, phys: PhysType) -> Result<usize> {
    let d = h
        .dict
        .as_ref()
        .ok_or_else(|| bad("a dictionary page without its header"))?;
    if d.encoding != enc::PLAIN && d.encoding != enc::PLAIN_DICTIONARY {
        return Err(unsupported(format!(
            "{} dictionary pages are not read",
            enc::name(d.encoding)
        )));
    }
    let n = usize::try_from(d.num_values).map_err(|_| bad("a negative value count"))?;
    // its values differ, and take nothing of the page: no other count is checked against its size
    if phys == PhysType::Fixed(0) && n > 1 {
        return Err(bad("a dictionary of more than one empty value"));
    }
    Ok(n)
}

/// How many of the `n` rows of a page are decoded when the first `wanted` are: those, in an encoding
/// read from its start on; else all of them, which a page of more rows than the caps is not.
fn decoded(n: usize, wanted: usize, encoding: i32, caps: &Caps) -> Result<usize> {
    if matches!(
        encoding,
        enc::PLAIN | enc::PLAIN_DICTIONARY | enc::RLE_DICTIONARY | enc::RLE
    ) {
        return Ok(n.min(wanted));
    }
    let most = usize::try_from(caps.max_cells).map_or(caps.max_rows, |c| c.min(caps.max_rows));
    if n > wanted && n > most {
        return Err(Error::Limit(format!("a Parquet page of more than {most} rows")));
    }
    Ok(n)
}

/// Refuses a column chunk of another type or of another number of values than its row group's `rows`.
fn check_chunk(chunk: &ChunkMeta, leaf: &Leaf, rows: usize) -> Result<()> {
    check_type(chunk, leaf)?;
    if usize::try_from(chunk.num_values).ok() != Some(rows) {
        return Err(bad(
            "the column chunk's value count differs from its row group's rows",
        ));
    }
    Ok(())
}

/// The page at `pos` of a column chunk of `len` bytes, of which `rest` are those from `pos` on: its header
/// and where its body lies in the chunk.
fn page_at(rest: &[u8], pos: usize, len: usize, caps: &Caps) -> Result<(meta::PageHeader, Range<usize>)> {
    if rest.is_empty() {
        return Err(bad("the column chunk ends before all its values"));
    }
    let (h, hlen) = meta::page_header(rest)?;
    size(h.uncompressed, caps)?;
    let comp = size(h.compressed, caps)?;
    let start = pos.checked_add(hlen).ok_or_else(|| bad("bad page"))?;
    let end = start.checked_add(comp).ok_or_else(|| bad("bad page"))?;
    if end > len {
        return Err(bad("a page past its chunk"));
    }
    Ok((h, start..end))
}

/// The rows of a page, none for one that holds no data; `left`: the rows of its chunk after the pages
/// before it.
fn page_rows(h: &meta::PageHeader, left: usize) -> Result<usize> {
    let n = match h.ty {
        meta::DATA_PAGE => h.data.as_ref().map(|d| d.num_values),
        meta::DATA_PAGE_V2 => h.v2.as_ref().map(|d| d.num_values),
        // index pages and page types this reader does not know
        _ => return Ok(0),
    };
    let n = n.ok_or_else(|| bad("a data page without its header"))?;
    let n = usize::try_from(n).map_err(|_| bad("a negative value count"))?;
    if n > left {
        return Err(bad("a page holds more values than its column chunk"));
    }
    Ok(n)
}

/// Decodes into `target` the first `wanted` of the `n` rows of a data page (or some more, see
/// [`decoded`]); gives back the buffer of the page, which was decompressed in `spare`, or before: `ready`
/// is then what this gave back.
#[allow(clippy::too_many_arguments)]
fn data_page<T: Target>(
    (h, body): (&meta::PageHeader, &[u8]),
    ready: Option<Vec<u8>>,
    (n, wanted): (usize, usize),
    (codec, leaf): (i32, &Leaf),
    caps: &Caps,
    spare: Vec<u8>,
    dict: Option<&T::Dict>,
    budget: &mut Budget,
    target: &mut T,
) -> Result<Vec<u8>> {
    let unc = size(h.uncompressed, caps)?;
    let all = n;
    if let Some(d) = &h.data
        && h.ty == meta::DATA_PAGE
    {
        let n = decoded(n, wanted, d.encoding, caps)?;
        let bytes = match ready {
            Some(bytes) => Cow::Owned(bytes),
            None => codec::decompress(codec, body, unc, spare)?,
        };
        let mut cur = Cur::new(&bytes);
        let lv = if leaf.optional {
            if d.def_encoding != enc::RLE {
                return Err(unsupported(format!(
                    "{} definition levels are not read",
                    enc::name(d.def_encoding)
                )));
            }
            let len = cur.u32_le()? as usize;
            levels(&mut Cur::new(cur.take(len)?), n)?
        } else {
            None
        };
        let nn = lv.as_ref().map_or(n, |l| n.saturating_sub(l.nulls()));
        let at = cur.pos;
        return page_values(
            target,
            (bytes, at),
            d.encoding,
            lv.as_ref(),
            nn,
            (dict, n == all),
            budget,
        );
    }
    let Some(d) = h.v2.as_ref().filter(|_| h.ty == meta::DATA_PAGE_V2) else {
        return Ok(spare);
    };
    let n = decoded(n, wanted, d.encoding, caps)?;
    let length = |n: i32| usize::try_from(n).map_err(|_| bad("a negative level length"));
    // (some writers give the repetition levels of a flat column, all 0)
    let (rep_len, def_len) = (length(d.rep_len)?, length(d.def_len)?);
    let (lv_bytes, vals_bytes) = body
        .split_at_checked(rep_len)
        .and_then(|(_, rest)| rest.split_at_checked(def_len))
        .ok_or_else(|| bad("levels longer than their page"))?;
    let lv = if leaf.optional {
        levels(&mut Cur::new(lv_bytes), n)?
    } else {
        None
    };
    let vsize = unc
        .checked_sub(rep_len)
        .and_then(|left| left.checked_sub(def_len))
        .ok_or_else(|| bad("levels longer than their page"))?;
    let bytes: Cow<[u8]> = if d.compressed {
        codec::decompress(codec, vals_bytes, vsize, spare)?
    } else if vals_bytes.len() == vsize {
        Cow::Borrowed(vals_bytes)
    } else {
        return Err(bad("an uncompressed page of another size than its header's"));
    };
    let nn = lv.as_ref().map_or(n, |l| n.saturating_sub(l.nulls()));
    if n == all && usize::try_from(d.num_nulls).ok() != Some(n - nn) {
        return Err(bad("a page's null count differs from its levels"));
    }
    page_values(
        target,
        (bytes, 0),
        d.encoding,
        lv.as_ref(),
        nn,
        (dict, n == all),
        budget,
    )
}

/// Decodes into `target` the `nn` values of a page, from `at` on in `bytes`; `whole`: they are all of its.
/// Gives back the buffer of a page that was decompressed, unless `target` kept it.
fn page_values<T: Target>(
    target: &mut T,
    (bytes, at): (Cow<'_, [u8]>, usize),
    encoding: i32,
    levels: Option<&Validity>,
    nn: usize,
    (dict, whole): (Option<&T::Dict>, bool),
    budget: &mut Budget,
) -> Result<Vec<u8>> {
    let bytes = match bytes {
        Cow::Owned(page) if whole => match target.take_page(page, at, encoding, levels, nn, budget)? {
            Some(page) => Cow::Owned(page),
            None => return Ok(Vec::new()),
        },
        bytes => bytes,
    };
    let mut cur = Cur::new(&bytes);
    cur.take(at)?;
    target.page(&mut cur, encoding, levels, nn, dict, budget)?;
    Ok(used(bytes))
}

fn read_chunk_into<T: Target>(
    data: &[u8],
    chunk: &ChunkMeta,
    leaf: &Leaf,
    (rows, take): (usize, usize),
    (caps, pages): (&Caps, &Pages),
    budget: &mut Budget,
    target: &mut T,
) -> Result<()> {
    check_chunk(chunk, leaf, rows)?;
    let stop = take.min(rows);
    let mut pos = 0usize;
    let mut dict: Option<T::Dict> = None;
    // the last page's buffer, for the next one
    let mut spare = pages.take();
    while target.len() < stop {
        let rest = data.get(pos..).unwrap_or_default();
        let (h, at) = page_at(rest, pos, data.len(), caps)?;
        pos = at.end;
        let body = data.get(at).unwrap_or_default();
        if h.ty == meta::DICTIONARY_PAGE {
            if dict.is_some() {
                return Err(bad("a second dictionary page"));
            }
            let unc = size(h.uncompressed, caps)?;
            dict = Some(dictionary(
                &h,
                chunk.codec,
                body,
                unc,
                leaf,
                pages,
                budget,
                target,
            )?);
            continue;
        }
        let n = page_rows(&h, rows.saturating_sub(target.len()))?;
        if n == 0 {
            continue;
        }
        let wanted = stop.saturating_sub(target.len());
        let of = (chunk.codec, leaf);
        spare = data_page(
            (&h, body),
            None,
            (n, wanted),
            of,
            caps,
            spare,
            dict.as_ref(),
            budget,
            target,
        )?;
    }
    target.truncate(stop);
    pages.give(spare);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Definition levels written as runs, as most writers do: `(level, rows)` each.
    fn runs(runs: &[(u8, u8)]) -> Vec<u8> {
        runs.iter()
            .flat_map(|(level, rows)| [rows << 1, *level])
            .collect()
    }

    #[test]
    fn levels_written_as_runs() {
        let read = |bytes: &[u8], n| {
            let levels = levels(&mut Cur::new(bytes), n)?;
            Ok::<_, Error>(levels.map(|l| l.iter().map(u32::from).collect::<Vec<_>>()))
        };
        // every row has a value, in one run (that may go on past the page) or in several
        assert_eq!(read(&runs(&[(1, 60)]), 60).unwrap(), None);
        assert_eq!(read(&runs(&[(1, 60)]), 59).unwrap(), None);
        assert_eq!(read(&runs(&[(1, 40), (1, 20)]), 60).unwrap(), None);
        // a first run of values that does not cover the page
        let some = read(&runs(&[(1, 40), (0, 20)]), 60).unwrap().unwrap();
        assert_eq!(some.iter().position(|l| *l == 0), Some(40));
        assert_eq!(some.len(), 60);
        assert!(read(&runs(&[(1, 40)]), 60).is_err());
        // no row has one
        assert_eq!(read(&runs(&[(0, 60)]), 60).unwrap(), Some(vec![0; 60]));
        assert!(read(&runs(&[(2, 60)]), 60).is_err());
        // runs of any length between groups of eight levels, wherever a word of them ends
        let mut seed = 7usize;
        for _ in 0..300 {
            let (mut bytes, mut want) = (Vec::new(), Vec::new());
            for _ in 0..6 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                let n = 1 + (seed >> 8) % 90;
                if seed & 1 << 20 == 0 {
                    let level = (seed >> 21 & 1) as u8;
                    let mut v = n << 1;
                    while v >= 0x80 {
                        bytes.push(v as u8 | 0x80);
                        v >>= 7;
                    }
                    bytes.extend([v as u8, level]);
                    want.extend(vec![u32::from(level); n]);
                } else {
                    let groups = 1 + n % 20;
                    bytes.push((groups << 1 | 1) as u8);
                    for g in 0..groups {
                        let b = (seed >> (g % 16)) as u8;
                        bytes.push(b);
                        want.extend((0..8).map(|k| u32::from(b >> k & 1)));
                    }
                }
            }
            for n in [want.len(), want.len() - 1, want.len() / 2] {
                let got = read(&bytes, n).unwrap().unwrap_or_else(|| vec![1; n]);
                assert_eq!(got, want[..n]);
            }
            assert!(read(&bytes, want.len() + 1).is_err());
        }
    }

    /// A page of the thrift field `field` (5 a data page, 7 a dictionary page) saying that it holds `n`
    /// values in `encoding`.
    fn page(kind: u8, field: u8, n: u64, encoding: u8, body: &[u8]) -> Vec<u8> {
        let varint = |mut v: u64| {
            let mut out = Vec::new();
            while v >= 0x80 {
                out.push(v as u8 | 0x80);
                v >>= 7;
            }
            out.push(v as u8);
            out
        };
        let size = varint(body.len() as u64 * 2);
        let mut out = vec![0x15, kind * 2, 0x15];
        out.extend(&size);
        out.push(0x15);
        out.extend(&size);
        out.extend([(field - 3) << 4 | 0x0C, 0x15]);
        out.extend(varint(n * 2));
        out.extend([0x15, encoding * 2]);
        if field == 5 {
            out.extend([0x15, 6, 0x15, 6]);
        }
        out.extend([0, 0]);
        out.extend(body);
        out
    }

    fn first(data: &[u8], phys: PhysType, n: usize, take: usize) -> Result<Vec<Value>> {
        let chunk = ChunkMeta {
            ty: if phys == PhysType::Int32 { 1 } else { 7 },
            num_values: n as i64,
            ..ChunkMeta::default()
        };
        let leaf = Leaf {
            name: "c".into(),
            phys,
            optional: true,
            ty: ColumnType::Int32,
            conv: if phys == PhysType::Int32 {
                Conv::Int
            } else {
                Conv::Bytes
            },
        };
        let mut out = Vec::new();
        let caps = Caps::default();
        let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
        let with = (&caps, &Pages::default());
        read_chunk(data, &chunk, &leaf, (n, take), with, &mut budget, &mut out)?;
        Ok(out)
    }

    /// The first rows of a page are read without the others, however many a few bytes say it has.
    #[test]
    fn the_first_rows_of_a_huge_page_cost_what_they_are() {
        const HUGE: usize = 2_000_000_000;
        // one run of `HUGE` rows at the level 0, or 1; its length first
        let levels = |defined: u8| {
            let run = [0x80, 0xD0, 0xAC, 0xF3, 0x0E, defined];
            [&6u32.to_le_bytes()[..], &run].concat()
        };
        let nulls = page(0, 5, HUGE as u64, 0, &levels(0));
        assert_eq!(
            first(&nulls, PhysType::Int32, HUGE, 10).unwrap(),
            vec![Value::Null; 10]
        );
        let numbers = [&levels(1)[..], &[7, 0, 0, 0, 8, 0, 0, 0]].concat();
        let numbers = page(0, 5, HUGE as u64, 0, &numbers);
        assert_eq!(
            first(&numbers, PhysType::Int32, HUGE, 2).unwrap(),
            [Value::Int(7), Value::Int(8)]
        );
        assert!(first(&numbers, PhysType::Int32, HUGE, 3).is_err());
        // an encoding whose values are read together
        let packed = page(0, 5, HUGE as u64, 5, &levels(0));
        assert!(matches!(
            first(&packed, PhysType::Int32, HUGE, 10),
            Err(Error::Limit(_))
        ));
    }

    /// Values of no byte take none of the page: a dictionary of many is not one.
    #[test]
    fn a_dictionary_of_empty_values_holds_one() {
        let dictionary = page(2, 7, i32::MAX as u64, 0, &[]);
        assert!(matches!(
            first(&dictionary, PhysType::Fixed(0), 10, 10),
            Err(Error::Malformed(_))
        ));
    }
}

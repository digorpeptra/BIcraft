//! The flat schema's leaves, their types (`docs/formats/parquet.md`, *Types*) and the pages of
//! their column chunks.

use std::borrow::Cow;

use crate::codec;
use crate::encoding::{self as enc, Cur, Phys, PhysType};
use crate::meta::{self, ChunkMeta, FileMeta, Logical, SchemaElement, Unit};
use crate::{Budget, Caps, ColumnType, Error, Pages, Result, Value};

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
            Logical::Float16 => return Err(unsupported("FLOAT16 values are not read")),
            Logical::Map | Logical::List => {
                return Err(unsupported("nested columns (MAP, LIST) are not read"));
            }
            Logical::Other(id) => return Err(unsupported(format!("logical type {id} is not read"))),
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
        match p {
            P::Boolean => (T::Logical, Conv::Bool),
            P::Int32 | P::Int64 => (int_conv(p), Conv::Int),
            P::Int96 => (T::DateTime, Conv::Int96),
            P::Float => (T::Single, Conv::Float),
            P::Double => (T::Double, Conv::Float),
            P::ByteArray | P::Fixed(_) => (T::Binary, Conv::Bytes),
        }
    };
    // the physical types each conversion reads
    let fits = match c {
        Conv::Bool => p == P::Boolean,
        Conv::Int => ints,
        Conv::UInt32 | Conv::Date => p == P::Int32,
        Conv::UInt64 => p == P::Int64,
        Conv::Float => matches!(p, P::Float | P::Double),
        Conv::Decimal(_) => ints || matches!(p, P::ByteArray | P::Fixed(_)),
        Conv::Time(Unit::Millis) => p == P::Int32,
        Conv::Time(_) | Conv::Timestamp(_) => p == P::Int64,
        Conv::Int96 => p == P::Int96,
        Conv::Text | Conv::Bytes => matches!(p, P::ByteArray | P::Fixed(_)),
        Conv::Uuid => p == P::Fixed(16),
        Conv::Null => true,
    };
    if !fits {
        return Err(Error::Malformed(
            "a logical type on a physical type that cannot hold it".into(),
        ));
    }
    Ok((t, c))
}

/// The leaves of a flat schema; a nested group or a repeated field is refused, naming it.
pub fn leaves(meta: &FileMeta) -> Result<Vec<Leaf>> {
    let (root, rest) = meta
        .schema
        .split_first()
        .ok_or_else(|| Error::Malformed("an empty schema".into()))?;
    let mut out = Vec::with_capacity(rest.len());
    for e in rest {
        if e.num_children.is_some_and(|n| n > 0) || e.ty.is_none() {
            return Err(unsupported(format!(
                "column '{}' is a nested group; only flat columns are read",
                e.name
            )));
        }
        if e.repetition == Some(2) {
            return Err(unsupported(format!(
                "column '{}' is repeated; only flat columns are read",
                e.name
            )));
        }
        let phys = phys_type(e).map_err(|err| name_error(err, &e.name))?;
        let (ty, conv) = leaf_type(e, phys).map_err(|err| name_error(err, &e.name))?;
        out.push(Leaf {
            name: e.name.clone(),
            phys,
            optional: e.repetition == Some(1),
            ty,
            conv,
        });
    }
    if root.num_children.unwrap_or(0) as i64 != out.len() as i64 {
        return Err(Error::Malformed(
            "the schema's root counts another number of columns".into(),
        ));
    }
    Ok(out)
}

fn bad(what: &str) -> Error {
    Error::Malformed(what.to_string())
}

const MS_PER_DAY: i64 = 86_400_000;

pub(crate) fn to_millis(v: i64, unit: Unit) -> i64 {
    match unit {
        Unit::Millis => v,
        Unit::Micros => v.div_euclid(1000),
        Unit::Nanos => v.div_euclid(1_000_000),
    }
}

pub(crate) fn time(v: i64, unit: Unit) -> Result<Value> {
    let ms = to_millis(v, unit);
    if !(0..MS_PER_DAY).contains(&ms) {
        return Err(bad("a time of day out of range"));
    }
    Ok(Value::Time(ms))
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
    (day - 2_440_588)
        .checked_mul(MS_PER_DAY)
        .and_then(|d| d.checked_add(nanos.div_euclid(1_000_000)))
        .map(Value::Timestamp)
        .ok_or_else(|| bad("an INT96 timestamp out of range"))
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
            .map(|v| Value::Timestamp(to_millis(v, u)))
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
fn interleave(out: &mut Vec<Value>, levels: Option<&[u32]>, vals: Vec<Value>) -> Result<()> {
    match levels {
        None => out.extend(vals),
        Some(levels) => {
            let mut it = vals.into_iter();
            for l in levels {
                out.push(if *l == 1 {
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

/// The definition levels of a page; `None` when every value is defined (no per-value
/// interleaving then, the pages' common case).
fn levels(cur: &mut Cur, n: usize) -> Result<Option<Vec<u32>>> {
    // every value defined, written as one run: nothing to unpack
    let mut run = Cur::new(cur.buf.get(cur.pos..).unwrap_or_default());
    if let (Ok(header), Ok([1])) = (run.uleb(), run.take(1))
        && header & 1 == 0
        && usize::try_from(header >> 1).is_ok_and(|count| count >= n)
    {
        return Ok(None);
    }
    let l = enc::hybrid(cur, 1, n)?;
    if l.iter().any(|x| *x > 1) {
        return Err(bad("a definition level over the maximum"));
    }
    Ok((!l.iter().all(|x| *x == 1)).then_some(l))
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
    /// The dictionary page's values.
    fn dictionary(&mut self, phys: Phys, leaf: &Leaf, budget: &mut Budget) -> Result<Self::Dict>;
    /// One data page: `nn` defined values among the rows `levels` describes.
    fn page(
        &mut self,
        cur: &mut Cur,
        encoding: i32,
        levels: Option<&[u32]>,
        nn: usize,
        dict: Option<&Self::Dict>,
        budget: &mut Budget,
    ) -> Result<()>;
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
        levels: Option<&[u32]>,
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
    coded: bool,
) -> Result<crate::typed::ColumnValues> {
    let mut target = crate::typed::AsTyped::new(leaf, take.min(rows), coded);
    read_chunk_into(data, chunk, leaf, (rows, take), with, budget, &mut target)?;
    Ok(target.finish())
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

/// The values of a dictionary page's `body`, whose header is `h`.
pub(crate) fn dictionary_page(
    h: &meta::PageHeader,
    codec: i32,
    body: &[u8],
    unc: usize,
    phys: PhysType,
    spare: Vec<u8>,
) -> Result<(Phys, Vec<u8>)> {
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
    let bytes = codec::decompress(codec, body, unc, spare)?;
    let values = enc::plain(phys, &mut Cur::new(&bytes), n)?;
    Ok((values, used(bytes)))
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

fn read_chunk_into<T: Target>(
    data: &[u8],
    chunk: &ChunkMeta,
    leaf: &Leaf,
    (rows, take): (usize, usize),
    (caps, pages): (&Caps, &Pages),
    budget: &mut Budget,
    target: &mut T,
) -> Result<()> {
    check_type(chunk, leaf)?;
    if usize::try_from(chunk.num_values).ok() != Some(rows) {
        return Err(bad(
            "the column chunk's value count differs from its row group's rows",
        ));
    }
    let stop = take.min(rows);
    let goal = rows;
    let mut pos = 0usize;
    let mut dict: Option<T::Dict> = None;
    // the last page's buffer, for the next one
    let mut spare = pages.take();
    while target.len() < stop {
        let rest = data
            .get(pos..)
            .filter(|r| !r.is_empty())
            .ok_or_else(|| bad("the column chunk ends before all its values"))?;
        let (h, hlen) = meta::page_header(rest)?;
        let unc = size(h.uncompressed, caps)?;
        let comp = size(h.compressed, caps)?;
        let body_start = pos.checked_add(hlen).ok_or_else(|| bad("bad page"))?;
        let body_end = body_start.checked_add(comp).ok_or_else(|| bad("bad page"))?;
        let body = data
            .get(body_start..body_end)
            .ok_or_else(|| bad("a page past its chunk"))?;
        pos = body_end;
        let left = goal.saturating_sub(target.len());
        let wanted = stop.saturating_sub(target.len());
        match h.ty {
            meta::DICTIONARY_PAGE => {
                if dict.is_some() {
                    return Err(bad("a second dictionary page"));
                }
                let (p, buffer) =
                    dictionary_page(&h, chunk.codec, body, unc, leaf.phys, std::mem::take(&mut spare))?;
                dict = Some(target.dictionary(p, leaf, budget)?);
                spare = buffer;
            }
            meta::DATA_PAGE => {
                let d = h.data.ok_or_else(|| bad("a data page without its header"))?;
                let n = usize::try_from(d.num_values).map_err(|_| bad("a negative value count"))?;
                if n > left {
                    return Err(bad("a page holds more values than its column chunk"));
                }
                let n = decoded(n, wanted, d.encoding, caps)?;
                let bytes = codec::decompress(chunk.codec, body, unc, std::mem::take(&mut spare))?;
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
                let nn = lv.as_ref().map_or(n, |l| l.iter().filter(|x| **x == 1).count());
                target.page(&mut cur, d.encoding, lv.as_deref(), nn, dict.as_ref(), budget)?;
                spare = used(bytes);
            }
            meta::DATA_PAGE_V2 => {
                let d = h.v2.ok_or_else(|| bad("a data page without its header"))?;
                let n = usize::try_from(d.num_values).map_err(|_| bad("a negative value count"))?;
                if n > left {
                    return Err(bad("a page holds more values than its column chunk"));
                }
                if d.rep_len != 0 {
                    return Err(bad("repetition levels in a flat column"));
                }
                let all = n;
                let n = decoded(n, wanted, d.encoding, caps)?;
                let def_len = usize::try_from(d.def_len).map_err(|_| bad("a negative level length"))?;
                let (lv_bytes, vals_bytes) = body
                    .split_at_checked(def_len)
                    .ok_or_else(|| bad("levels longer than their page"))?;
                let lv = if leaf.optional {
                    levels(&mut Cur::new(lv_bytes), n)?
                } else {
                    None
                };
                let vsize = unc
                    .checked_sub(def_len)
                    .ok_or_else(|| bad("levels longer than their page"))?;
                let bytes: Cow<[u8]> = if d.compressed {
                    codec::decompress(chunk.codec, vals_bytes, vsize, std::mem::take(&mut spare))?
                } else if vals_bytes.len() == vsize {
                    Cow::Borrowed(vals_bytes)
                } else {
                    return Err(bad("an uncompressed page of another size than its header's"));
                };
                let nn = lv.as_ref().map_or(n, |l| l.iter().filter(|x| **x == 1).count());
                if n == all && usize::try_from(d.num_nulls).ok() != Some(n - nn) {
                    return Err(bad("a page's null count differs from its levels"));
                }
                target.page(
                    &mut Cur::new(&bytes),
                    d.encoding,
                    lv.as_deref(),
                    nn,
                    dict.as_ref(),
                    budget,
                )?;
                spare = used(bytes);
            }
            // index pages and page types this reader does not know
            _ => {}
        }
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
        let read = |bytes: &[u8], n| levels(&mut Cur::new(bytes), n);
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

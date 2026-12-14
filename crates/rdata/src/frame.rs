//! Data frames from R's items: the columns of a `data.frame` list as typed values, R's missing
//! values as `None`, strings decoded from their encoding marks (`docs/formats/rdata.md`, *Data
//! frames*).
//!
//! Role: convert rdata

use crate::sexp::{Enc, Obj, RStr, Value};
use crate::{Caps, Error, Result};

/// A data frame: its row count and columns.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub rows: usize,
    pub columns: Vec<Column>,
}

/// A column of a data frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub data: ColumnData,
}

/// A column's values, one per row; `None` is R's `NA`.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnData {
    Logical(Vec<Option<bool>>),
    Integer(Vec<Option<i32>>),
    /// Doubles; a NaN that is not R's `NA` stays a NaN.
    Double(Vec<Option<f64>>),
    /// Character vectors, and factors as their levels' text.
    Text(Vec<Option<String>>),
    /// Class `Date`: days since 1970-01-01, possibly fractional or not finite.
    Date(Vec<Option<f64>>),
    /// Class `POSIXct`: seconds since 1970-01-01T00:00:00 UTC, possibly not finite.
    DateTime(Vec<Option<f64>>),
    /// A column this reader does not read (a list, complex numbers, raw bytes, a matrix, text in
    /// an encoding it does not decode): why. Every cell is that error.
    Error(String),
}

impl ColumnData {
    /// The number of values (`None` for [`ColumnData::Error`]).
    pub fn count(&self) -> Option<usize> {
        Some(match self {
            ColumnData::Logical(v) => v.len(),
            ColumnData::Integer(v) => v.len(),
            ColumnData::Double(v) | ColumnData::Date(v) | ColumnData::DateTime(v) => v.len(),
            ColumnData::Text(v) => v.len(),
            ColumnData::Error(_) => return None,
        })
    }
}

/// The native encoding of a stream's unmarked strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Native {
    Utf8,
    Latin1,
    Cp1252,
    /// Version 2 streams declare none.
    Undeclared,
    /// Another declared encoding (its name), not decoded.
    Other(String),
}

pub(crate) fn native(name: Option<&str>) -> Native {
    let Some(name) = name else {
        return Native::Undeclared;
    };
    let key: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "utf8" => Native::Utf8,
        "latin1" | "iso88591" => Native::Latin1,
        "cp1252" | "windows1252" => Native::Cp1252,
        _ => Native::Other(name.to_string()),
    }
}

/// R's `NA` for doubles: a NaN whose low 32 bits are 1954 (`rdata`'s `R_FLOAT_NA` is
/// `0x7FF00000000007A2`; a quieted NaN keeps the payload).
pub(crate) fn is_na_real(x: f64) -> bool {
    x.is_nan() && (x.to_bits() & 0xFFFF_FFFF) == 1954
}

/// R's `NA` for integers and logicals.
const NA_INT: i32 = i32::MIN;

/// The code points of Windows-1252's bytes 0x80 to 0x9F (the five it leaves undefined keep
/// their C1 control).
const CP1252_HIGH: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152,
    0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122,
    0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn cp1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => CP1252_HIGH
                .get(usize::from(b - 0x80))
                .and_then(|&u| char::from_u32(u32::from(u)))
                .unwrap_or(char::REPLACEMENT_CHARACTER),
            _ => char::from(b),
        })
        .collect()
}

/// A string's text, or `None` when its encoding is not one this reader decodes (or its bytes
/// are not valid in it).
pub(crate) fn decode(s: &RStr, native: &Native) -> Option<String> {
    let utf8 = || String::from_utf8(s.bytes.clone()).ok();
    match s.enc {
        Enc::Ascii | Enc::Utf8 | Enc::Bytes => utf8(),
        Enc::Latin1 => Some(latin1(&s.bytes)),
        Enc::Native => match native {
            Native::Utf8 | Native::Undeclared => utf8(),
            Native::Latin1 => Some(latin1(&s.bytes)),
            Native::Cp1252 => Some(cp1252(&s.bytes)),
            Native::Other(_) => s.bytes.is_ascii().then(utf8).flatten(),
        },
    }
}

/// A name's text, invalid bytes replaced.
pub(crate) fn decode_lossy(s: &RStr, native: &Native) -> String {
    decode(s, native).unwrap_or_else(|| String::from_utf8_lossy(&s.bytes).into_owned())
}

/// What a string's encoding is, for the error of a column that does not decode.
fn encoding_name(s: &RStr, native: &Native) -> String {
    match (s.enc, native) {
        (Enc::Native, Native::Other(name)) => format!("the native encoding {name}"),
        (Enc::Native, _) => "an undeclared native encoding".into(),
        (Enc::Bytes, _) => "raw bytes".into(),
        (Enc::Ascii, _) => "ASCII".into(),
        _ => "UTF-8".into(),
    }
}

fn strings(obj: Option<&Obj>, native: &Native) -> Vec<String> {
    match obj.map(|o| &o.value) {
        Some(Value::Str(v)) => v
            .iter()
            .map(|s| s.as_ref().map(|s| decode_lossy(s, native)).unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether an item is a data frame: a list whose class includes `data.frame`.
pub(crate) fn is_data_frame(obj: &Obj) -> bool {
    matches!(obj.value, Value::List(_))
        && strings(obj.attr("class"), &Native::Utf8)
            .iter()
            .any(|c| c == "data.frame")
}

/// A data frame's columns, or why it does not read (a column of the wrong length); rows over
/// [`Caps::max_rows`] are [`Error::Limit`].
pub(crate) fn frame(obj: &Obj, native: &Native, caps: &Caps) -> Result<std::result::Result<Frame, String>> {
    let Value::List(cols) = &obj.value else {
        return Ok(Err("it is not a list".into()));
    };
    let names = strings(obj.attr("names"), native);
    let columns: Vec<Column> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| Column {
            name: match names.get(i) {
                Some(n) if !n.is_empty() => n.clone(),
                _ => format!("Column{}", i + 1),
            },
            data: column(c, native),
        })
        .collect();
    let rows = match obj.attr("row.names").map(|o| &o.value) {
        // the compact form: NA, then the row count (negative when R made the names)
        Some(Value::Int(v)) if v.len() == 2 && v.first() == Some(&NA_INT) => {
            v.get(1).map_or(0, |n| n.unsigned_abs() as usize)
        }
        Some(Value::Int(v)) => v.len(),
        Some(Value::Real(v)) => v.len(),
        Some(Value::Str(v)) => v.len(),
        _ => columns.iter().find_map(|c| c.data.count()).unwrap_or(0),
    };
    if rows > caps.max_rows {
        return Err(Error::Limit(format!(
            "a data frame of {rows} rows (max {})",
            caps.max_rows
        )));
    }
    if let Some(c) = columns.iter().find(|c| c.data.count().is_some_and(|n| n != rows)) {
        return Ok(Err(format!(
            "its column `{}` has {} values for {rows} rows",
            c.name,
            c.data.count().unwrap_or(0)
        )));
    }
    Ok(Ok(Frame { rows, columns }))
}

fn ints(v: &[i32]) -> impl Iterator<Item = Option<i32>> + '_ {
    v.iter().map(|&x| (x != NA_INT).then_some(x))
}

fn reals(v: &[f64]) -> Vec<Option<f64>> {
    v.iter().map(|&x| (!is_na_real(x)).then_some(x)).collect()
}

/// A column's values from its item and class.
fn column(obj: &Obj, native: &Native) -> ColumnData {
    if obj.attr("dim").is_some() {
        return ColumnData::Error("matrix columns are not read".into());
    }
    let class = strings(obj.attr("class"), native);
    let has = |c: &str| class.iter().any(|x| x == c);
    match &obj.value {
        Value::Int(v) if has("factor") => factor(v, obj.attr("levels"), native),
        Value::Int(v) if has("Date") => ColumnData::Date(ints(v).map(|x| x.map(f64::from)).collect()),
        Value::Real(v) if has("Date") => ColumnData::Date(reals(v)),
        Value::Int(v) if has("POSIXct") => ColumnData::DateTime(ints(v).map(|x| x.map(f64::from)).collect()),
        Value::Real(v) if has("POSIXct") => ColumnData::DateTime(reals(v)),
        Value::Real(_) if has("integer64") => {
            ColumnData::Error("64-bit integers (class integer64) are not read".into())
        }
        Value::Logical(v) => ColumnData::Logical(ints(v).map(|x| x.map(|x| x != 0)).collect()),
        Value::Int(v) => ColumnData::Integer(ints(v).collect()),
        Value::Real(v) => ColumnData::Double(reals(v)),
        Value::Str(v) => text(v, native),
        Value::List(_) => ColumnData::Error("list columns are not read".into()),
        Value::Other(what) => ColumnData::Error(format!("columns of {what} are not read")),
        Value::Null | Value::Symbol(_) | Value::Char(_) | Value::Pairlist(_) => {
            ColumnData::Error("this column is not a vector".into())
        }
    }
}

fn text(v: &[Option<RStr>], native: &Native) -> ColumnData {
    let mut out = Vec::with_capacity(v.len());
    for s in v {
        match s {
            None => out.push(None),
            Some(s) => match decode(s, native) {
                Some(t) => out.push(Some(t)),
                None => {
                    return ColumnData::Error(format!("text in {} is not read", encoding_name(s, native)));
                }
            },
        }
    }
    ColumnData::Text(out)
}

/// A factor's codes (1-based into its levels) as the levels' text.
fn factor(codes: &[i32], levels: Option<&Obj>, native: &Native) -> ColumnData {
    let levels = match levels.map(|o| &o.value) {
        Some(Value::Str(l)) => match text(l, native) {
            ColumnData::Text(t) => t,
            other => return other,
        },
        _ => return ColumnData::Error("a factor without levels".into()),
    };
    let mut out = Vec::with_capacity(codes.len());
    for code in ints(codes) {
        match code {
            None => out.push(None),
            Some(c) => match usize::try_from(c)
                .ok()
                .and_then(|c| c.checked_sub(1))
                .and_then(|i| levels.get(i))
            {
                Some(level) => out.push(level.clone()),
                None => return ColumnData::Error(format!("a factor code ({c}) outside its levels")),
            },
        }
    }
    ColumnData::Text(out)
}

//! HiveServer2's types (`TTypeId`) as M types, and the values of a column-based row set
//! (`TRowSet.columns`: one `TColumn` per column, its values and a null bitmap) as rows. Text
//! forms come from the servers' documented output: decimals as plain digits, dates
//! `yyyy-mm-dd`, timestamps `yyyy-mm-dd hh:mm:ss[.fffffffff]`. See docs/formats/hiveserver2.md.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};

use crate::cli::ColumnDesc;
use crate::thrift::{Fields, Val};

/// `TTypeId`.
pub mod id {
    pub const BOOLEAN: i32 = 0;
    pub const TINYINT: i32 = 1;
    pub const SMALLINT: i32 = 2;
    pub const INT: i32 = 3;
    pub const BIGINT: i32 = 4;
    pub const FLOAT: i32 = 5;
    pub const DOUBLE: i32 = 6;
    pub const STRING: i32 = 7;
    pub const TIMESTAMP: i32 = 8;
    pub const BINARY: i32 = 9;
    pub const ARRAY: i32 = 10;
    pub const MAP: i32 = 11;
    pub const STRUCT: i32 = 12;
    pub const UNION: i32 = 13;
    pub const USER_DEFINED: i32 = 14;
    pub const DECIMAL: i32 = 15;
    pub const NULL: i32 = 16;
    pub const DATE: i32 = 17;
    pub const VARCHAR: i32 = 18;
    pub const CHAR: i32 = 19;
    pub const INTERVAL_YEAR_MONTH: i32 = 20;
    pub const INTERVAL_DAY_TIME: i32 = 21;
    pub const TIMESTAMP_LOCAL_TZ: i32 = 22;
}

/// The M type of a column.
pub fn remote_type(c: &ColumnDesc) -> RemoteType {
    match c.type_id {
        Some(id::BOOLEAN) => RemoteType::Logical,
        Some(id::TINYINT) => RemoteType::Int8,
        Some(id::SMALLINT) => RemoteType::Int16,
        Some(id::INT) => RemoteType::Int32,
        Some(id::BIGINT) => RemoteType::Int64,
        Some(id::FLOAT) => RemoteType::Single,
        Some(id::DOUBLE) => RemoteType::Double,
        Some(id::DECIMAL) => RemoteType::Decimal,
        Some(id::DATE) => RemoteType::Date,
        Some(id::TIMESTAMP) => RemoteType::DateTime,
        Some(id::BINARY) => RemoteType::Binary,
        Some(id::NULL) => RemoteType::Any,
        // strings and everything the servers send as text (complex types, intervals, …)
        _ => RemoteType::Text,
    }
}

/// The column as the evaluator sees it: integers, doubles, decimals, dates, logicals and texts compare
/// as M does; a `CHAR`, which a server compares without the spaces at its end, single floats and timestamps do not.
pub fn column(c: &ColumnDesc) -> RemoteColumn {
    let ty = remote_type(c);
    RemoteColumn {
        name: c.name.clone(),
        ty,
        comparable: matches!(
            ty,
            RemoteType::Logical
                | RemoteType::Int8
                | RemoteType::Int16
                | RemoteType::Int32
                | RemoteType::Int64
                | RemoteType::Double
                | RemoteType::Decimal
                | RemoteType::Date
        ) || matches!(c.type_id, Some(id::STRING | id::VARCHAR)),
        padded_text: false,
        binary_collation: None,
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A decimal's text (`-12.340`), checked.
pub fn decimal(t: &str) -> Result<String, String> {
    let t = t.trim();
    let body = t.strip_prefix('-').unwrap_or(t);
    let ok = match body.split_once('.') {
        Some((i, f)) => digits(i) && digits(f),
        None => digits(body),
    };
    if !ok || t.len() > 100 {
        return Err(format!("`{}` is not a decimal number", clip(t)));
    }
    Ok(t.to_string())
}

fn clip(t: &str) -> String {
    t.chars().take(40).collect()
}

fn num<T: std::str::FromStr>(s: Option<&str>, what: &str, t: &str) -> Result<T, String> {
    s.filter(|s| digits(s))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("`{}` is not a {what}", clip(t)))
}

/// `yyyy-mm-dd`: year, month, day.
pub fn date(t: &str) -> Result<(i32, u8, u8), String> {
    let mut p = t.trim().split('-');
    let year: i32 = num(p.next(), "date", t)?;
    let month: u8 = num(p.next(), "date", t)?;
    let day: u8 = num(p.next(), "date", t)?;
    if p.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) || year > 9999 {
        return Err(format!("`{}` is not a date", clip(t)));
    }
    Ok((year, month, day))
}

/// `yyyy-mm-dd hh:mm:ss[.fffffffff]` (or with a `T`): the date and the milliseconds since
/// midnight, finer digits cut.
pub fn timestamp(t: &str) -> Result<(i32, u8, u8, u32), String> {
    let s = t.trim();
    let (d, time) = s
        .split_once([' ', 'T'])
        .ok_or_else(|| format!("`{}` is not a timestamp", clip(t)))?;
    let (year, month, day) = date(d)?;
    let (hms, frac) = match time.split_once('.') {
        Some((a, f)) => (a, f),
        None => (time, ""),
    };
    let mut p = hms.split(':');
    let h: u32 = num(p.next(), "timestamp", t)?;
    let m: u32 = num(p.next(), "timestamp", t)?;
    let sec: u32 = num(p.next(), "timestamp", t)?;
    if p.next().is_some()
        || h > 23
        || m > 59
        || sec > 59
        || frac.len() > 9
        || !(frac.is_empty() || digits(frac))
    {
        return Err(format!("`{}` is not a timestamp", clip(t)));
    }
    let ms: u32 = frac
        .bytes()
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0, |a, b| a * 10 + u32::from(b - b'0'));
    Ok((year, month, day, ((h * 60 + m) * 60 + sec) * 1000 + ms))
}

/// The values of one `TColumn`, whatever its member.
enum Values<'a> {
    Bools(&'a [bool]),
    Ints(Vec<i64>),
    Doubles(&'a [f64]),
    Bins(&'a [Vec<u8>]),
}

impl Values<'_> {
    fn len(&self) -> usize {
        match self {
            Values::Bools(v) => v.len(),
            Values::Ints(v) => v.len(),
            Values::Doubles(v) => v.len(),
            Values::Bins(v) => v.len(),
        }
    }
}

/// The values and null bitmap of a `TColumn` union.
fn values_of(col: &Fields) -> Result<(Values<'_>, &[u8]), String> {
    let (_, v) = col
        .union()
        .ok_or("a column of a row set that is not one member")?;
    let Val::Struct(inner) = v else {
        return Err("a column of a row set that is not a struct".into());
    };
    let nulls = inner.bin(2).unwrap_or(&[]);
    let values = match inner.get(1) {
        Some(Val::Bools(v)) => Values::Bools(v),
        Some(Val::I8s(v)) => Values::Ints(v.iter().map(|&n| i64::from(n)).collect()),
        Some(Val::I16s(v)) => Values::Ints(v.iter().map(|&n| i64::from(n)).collect()),
        Some(Val::I32s(v)) => Values::Ints(v.iter().map(|&n| i64::from(n)).collect()),
        Some(Val::I64s(v)) => Values::Ints(v.clone()),
        Some(Val::Doubles(v)) => Values::Doubles(v),
        Some(Val::Bins(v)) => Values::Bins(v),
        Some(Val::List(_, l)) if l.is_empty() => Values::Bins(&[]),
        _ => return Err("a column of a row set without its values".into()),
    };
    Ok((values, nulls))
}

fn is_null(nulls: &[u8], i: usize) -> bool {
    nulls.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0)
}

fn value(ty: RemoteType, v: &Values<'_>, i: usize) -> Result<RemoteValue, String> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    Ok(match (ty, v) {
        (RemoteType::Any, _) => RemoteValue::Null,
        (RemoteType::Logical, Values::Bools(b)) => RemoteValue::Logical(b.get(i).copied().unwrap_or(false)),
        (RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64, Values::Ints(n)) => {
            RemoteValue::Int(n.get(i).copied().unwrap_or(0))
        }
        (RemoteType::Single | RemoteType::Double, Values::Doubles(d)) => {
            RemoteValue::Double(d.get(i).copied().unwrap_or(0.0))
        }
        (_, Values::Bins(b)) => {
            let raw = b.get(i).map(Vec::as_slice).unwrap_or(&[]);
            match ty {
                RemoteType::Binary => RemoteValue::Binary(raw.to_vec()),
                RemoteType::Decimal => RemoteValue::Decimal(decimal(&text(raw))?),
                RemoteType::Date => {
                    let (year, month, day) = date(&text(raw))?;
                    RemoteValue::Date { year, month, day }
                }
                RemoteType::DateTime => {
                    let t = text(raw);
                    let (year, month, day, millis) = timestamp(&t)?;
                    RemoteValue::DateTime {
                        year,
                        month,
                        day,
                        millis,
                    }
                    .finer(ticks_below(&t))
                }
                RemoteType::Text => RemoteValue::Text(text(raw)),
                _ => return Err("text values in a column of another type".into()),
            }
        }
        _ => return Err("values of another type than the column's".into()),
    })
}

/// The rows of a row set (`TRowSet`) of the columns `columns`, row-major; every column must
/// hold as many values as the first.
pub fn rows(columns: &[RemoteColumn], rowset: &Fields) -> Result<Vec<Vec<RemoteValue>>, String> {
    let cols = match rowset.structs(3) {
        Some(c) => c,
        None if rowset.structs(2).is_some_and(|r| !r.is_empty()) => {
            return Err("a row-based row set (protocol before V6), which BIcraft does not read".into());
        }
        None if rowset.get(4).is_some() => {
            return Err("a compressed row set (binaryColumns), which BIcraft does not read".into());
        }
        None => return Ok(Vec::new()),
    };
    if cols.is_empty() {
        return Ok(Vec::new());
    }
    if cols.len() != columns.len() {
        return Err(format!(
            "a row set of {} columns for {} described",
            cols.len(),
            columns.len()
        ));
    }
    let decoded: Vec<(Values<'_>, &[u8])> = cols.iter().map(|c| values_of(c)).collect::<Result<_, _>>()?;
    let n = decoded.first().map_or(0, |(v, _)| v.len());
    if decoded.iter().any(|(v, _)| v.len() != n) {
        return Err("columns of one row set with different numbers of values".into());
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mut row = Vec::with_capacity(columns.len());
        for ((v, nulls), c) in decoded.iter().zip(columns) {
            if is_null(nulls, i) {
                row.push(RemoteValue::Null);
                continue;
            }
            row.push(value(c.ty, v, i).map_err(|e| format!("column `{}`: {e}", c.name))?);
        }
        out.push(row);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_parse_strictly() {
        assert_eq!(decimal(" -12.340 ").unwrap(), "-12.340");
        for bad in ["", "1e5", "1.", ".5", "--1", "1,5", "NaN"] {
            assert!(decimal(bad).is_err(), "{bad}");
        }
        assert_eq!(date("2026-02-28"), Ok((2026, 2, 28)));
        for bad in ["2026-13-01", "2026-1", "x-1-1", "2026-01-01-1", "10000-01-01"] {
            assert!(date(bad).is_err(), "{bad}");
        }
        assert_eq!(
            timestamp("2026-01-02 03:04:05.678912"),
            Ok((2026, 1, 2, 11_045_678))
        );
        assert_eq!(timestamp("2026-01-02T00:00:01"), Ok((2026, 1, 2, 1000)));
        assert_eq!(timestamp("2026-01-02 00:00:00.5"), Ok((2026, 1, 2, 500)));
        for bad in [
            "2026-01-02",
            "2026-01-02 24:00:00",
            "2026-01-02 1:2",
            "2026-01-02 00:00:00.1234567890",
        ] {
            assert!(timestamp(bad).is_err(), "{bad}");
        }
    }
}

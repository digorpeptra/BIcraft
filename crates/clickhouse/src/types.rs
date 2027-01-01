//! ClickHouse type names → the M types the connector gives a column, and the JSON values of
//! ClickHouse's `JSONCompactEachRowWithNamesAndTypes` format → [`RemoteValue`]s.
//!
//! The rules (ClickHouse documentation, *Data types* and *Formats*; docs/formats/clickhouse.md):
//! `Nullable(T)` and `LowCardinality(T)` are `T`; `String` text; `FixedString(N)`, `Enum8/16`,
//! `UUID`, `IPv4`, `IPv6` text that SQL does not compare as M does (NUL padding, enum order,
//! numeric order); `Bool` logical; `Int8`–`Int64` whole numbers of their width; `UInt8` →
//! `Int16`, `UInt16` → `Int32`, `UInt32` → `Int64` (the next signed width); `UInt64` an exact
//! decimal (it passes `Int64.Type`); `Int128`–`UInt256` text (beyond M's decimals);
//! `Float32` single, `Float64` double; `Decimal(P, S)` and `Decimal32/64/128/256(S)` decimal;
//! `Date` and `Date32` dates; `DateTime[(tz)]` and `DateTime64(p[, tz])` date-times on the
//! column's clock (the zone is not applied); `Time`/`Time64` times; `Nothing` (a `NULL`
//! column) no type; anything else (arrays, maps, tuples, `JSON`, `Variant`, intervals) the JSON
//! text of its value.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::Value;

/// Deepest nesting of `Nullable(…)`/`LowCardinality(…)` read.
const MAX_WRAPS: usize = 4;

/// The base of a type name: wrappers removed, the name before `(`, and its arguments' text.
fn base(type_name: &str) -> (&str, &str) {
    let mut t = type_name.trim();
    for _ in 0..MAX_WRAPS {
        let inner = ["Nullable(", "LowCardinality("]
            .iter()
            .find_map(|w| t.strip_prefix(w).and_then(|r| r.strip_suffix(')')));
        match inner {
            Some(i) => t = i.trim(),
            None => break,
        }
    }
    match t.split_once('(') {
        Some((name, args)) => (name.trim(), args.strip_suffix(')').unwrap_or(args)),
        None => (t, ""),
    }
}

/// The M type of a ClickHouse column, and whether SQL compares its values exactly as M does.
pub fn column(name: &str, type_name: &str) -> RemoteColumn {
    let (base, _) = base(type_name);
    let (ty, comparable) = match base {
        "String" => (RemoteType::Text, true),
        "FixedString" | "Enum8" | "Enum16" | "Enum" | "UUID" | "IPv4" | "IPv6" => (RemoteType::Text, false),
        "Bool" | "Boolean" => (RemoteType::Logical, true),
        "Int8" => (RemoteType::Int8, true),
        "Int16" | "UInt8" => (RemoteType::Int16, true),
        "Int32" | "UInt16" => (RemoteType::Int32, true),
        "Int64" | "UInt32" => (RemoteType::Int64, true),
        "UInt64" => (RemoteType::Decimal, true),
        "Int128" | "UInt128" | "Int256" | "UInt256" => (RemoteType::Text, false),
        // SQL compares a Float32 with a constant in single precision; M in double
        "Float32" => (RemoteType::Single, false),
        "Float64" => (RemoteType::Double, true),
        "Decimal" | "Decimal32" | "Decimal64" | "Decimal128" | "Decimal256" => (RemoteType::Decimal, true),
        "Date" | "Date32" => (RemoteType::Date, true),
        // a filter's constant is a date, which ClickHouse compares at midnight of the column's
        // zone; M compares a date-time with a date not at all
        "DateTime" | "DateTime64" => (RemoteType::DateTime, false),
        "Time" | "Time64" => (RemoteType::Time, false),
        "Nothing" => (RemoteType::Any, false),
        _ => (RemoteType::Text, false),
    };
    RemoteColumn {
        name: name.to_string(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: None,
    }
}

/// A cell of a row.
pub fn value(cell: &Value, ty: RemoteType) -> Result<RemoteValue, String> {
    let text: std::borrow::Cow<'_, str> = match cell {
        Value::Null => return Ok(RemoteValue::Null),
        Value::String(s) => s.as_str().into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => n.to_string().into(),
        // arrays, maps, tuples and JSON values as their JSON text
        other => other.to_string().into(),
    };
    let t = text.as_ref();
    let bad = || format!("unexpected {ty:?} value `{}`", bicraft_data::remote_sql::short(t));
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(t.to_string())
        }
        RemoteType::Logical => match t {
            "true" | "1" => RemoteValue::Logical(true),
            "false" | "0" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            RemoteValue::Int(t.parse::<i64>().map_err(|_| bad())?)
        }
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(float(t).ok_or_else(bad)?),
        RemoteType::Decimal => {
            let digits = t.strip_prefix('-').unwrap_or(t);
            let ok = !digits.is_empty()
                && digits.len() <= 80
                && digits.bytes().filter(|b| *b == b'.').count() <= 1
                && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && digits.bytes().any(|b| b.is_ascii_digit());
            if !ok {
                return Err(bad());
            }
            RemoteValue::Decimal(t.to_string())
        }
        RemoteType::Date => {
            let (year, month, day) = date(t).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::DateTime => {
            let (d, clock) = t.split_once(' ').ok_or_else(bad)?;
            let (year, month, day) = date(d).ok_or_else(bad)?;
            let millis = time(clock).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(ticks_below(clock))
        }
        RemoteType::Time => RemoteValue::Time {
            millis: time(t).ok_or_else(bad)?,
        }
        .finer(ticks_below(t)),
        RemoteType::DateTimeZone | RemoteType::Binary => return Err(bad()),
    })
}

/// A float as ClickHouse writes it in JSON (`nan`, `inf` and `-inf` as strings with
/// `output_format_json_quote_denormals`).
fn float(t: &str) -> Option<f64> {
    match t {
        "nan" | "-nan" => Some(f64::NAN),
        "inf" | "+inf" => Some(f64::INFINITY),
        "-inf" => Some(f64::NEG_INFINITY),
        s => s.parse::<f64>().ok().filter(|x| x.is_finite()),
    }
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD`.
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let d: u8 = num(it.next()?, 2)?;
    if it.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// `hh:mm:ss[.f…]` as milliseconds since midnight (fractions past milliseconds truncated).
fn time(s: &str) -> Option<u32> {
    let (clock, frac) = match s.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
        Some(_) => return None,
        None => (s, ""),
    };
    let mut it = clock.split(':');
    let h: u32 = num(it.next()?, 2)?;
    let m: u32 = num(it.next()?, 2)?;
    let sec: u32 = num(it.next()?, 2)?;
    if it.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn type_names() {
        let ty = |t: &str| {
            let c = column("c", t);
            (c.ty, c.comparable)
        };
        assert_eq!(ty("Nullable(String)"), (RemoteType::Text, true));
        assert_eq!(ty("LowCardinality(Nullable(String))"), (RemoteType::Text, true));
        assert_eq!(ty("FixedString(4)"), (RemoteType::Text, false));
        assert_eq!(ty("Enum8('a' = 1, 'b' = 2)"), (RemoteType::Text, false));
        assert_eq!(ty("UInt8"), (RemoteType::Int16, true));
        assert_eq!(ty("UInt32"), (RemoteType::Int64, true));
        assert_eq!(ty("UInt64"), (RemoteType::Decimal, true));
        assert_eq!(ty("Int256"), (RemoteType::Text, false));
        assert_eq!(ty("Decimal(18, 4)"), (RemoteType::Decimal, true));
        assert_eq!(ty("Nullable(Decimal128(6))"), (RemoteType::Decimal, true));
        assert_eq!(ty("DateTime64(3, 'Europe/Paris')"), (RemoteType::DateTime, false));
        assert_eq!(ty("Date32"), (RemoteType::Date, true));
        assert_eq!(ty("Nullable(Nothing)"), (RemoteType::Any, false));
        assert_eq!(ty("Array(Int32)"), (RemoteType::Text, false));
        assert_eq!(ty("Float32"), (RemoteType::Single, false));
    }

    #[test]
    fn values() {
        let v = |j: Value, t: RemoteType| value(&j, t);
        assert_eq!(
            v(json!("18446744073709551615"), RemoteType::Decimal).unwrap(),
            RemoteValue::Decimal("18446744073709551615".into())
        );
        assert_eq!(
            v(json!("-9223372036854775808"), RemoteType::Int64).unwrap(),
            RemoteValue::Int(i64::MIN)
        );
        assert_eq!(v(json!(7), RemoteType::Int16).unwrap(), RemoteValue::Int(7));
        assert!(
            v(json!("nan"), RemoteType::Double)
                .is_ok_and(|x| matches!(x, RemoteValue::Double(d) if d.is_nan()))
        );
        assert_eq!(
            v(json!(true), RemoteType::Logical).unwrap(),
            RemoteValue::Logical(true)
        );
        assert_eq!(
            v(json!("2026-01-05 10:20:30.123456"), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_123
            }
            .finer(4560)
        );
        assert_eq!(
            v(json!([1, 2]), RemoteType::Text).unwrap(),
            RemoteValue::Text("[1,2]".into())
        );
        for (bad, t) in [
            (json!("1e3"), RemoteType::Int64),
            (json!("2026-13-01"), RemoteType::Date),
            (json!("2026-01-01T00:00:00"), RemoteType::DateTime),
            (json!("1.2.3"), RemoteType::Decimal),
            (json!("yes"), RemoteType::Logical),
            (json!("24:00:00"), RemoteType::Time),
        ] {
            assert!(v(bad.clone(), t).is_err(), "{bad} {t:?}");
        }
    }
}

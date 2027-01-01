//! Kusto's scalar types → the M types the connector gives a column, and the JSON values of the
//! REST API's answers → [`RemoteValue`]s.
//!
//! The rules (Microsoft Learn, *Scalar data types* and the REST API's *Query V2 HTTP response*;
//! docs/formats/kusto.md): `bool` logical; `int` a 32-bit and `long` a 64-bit whole number;
//! `real` a double; `decimal` an exact decimal; `string` text (Kusto's strings are never null:
//! an empty one stays an empty text); `datetime` a date-time on UTC's clock (100 ns ticks
//! truncated to milliseconds); `timespan`, `guid` and `dynamic` text (a dynamic value's JSON
//! text, a string as itself) that SQL-like filters do not compare as M does. A v1 answer
//! without a `ColumnType` is typed by its .NET `DataType`.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::Value;

/// The M type of a Kusto column of type `kql_type` (or of the .NET type name `data_type` when
/// the type is empty), and whether KQL compares its values exactly as M does.
pub fn column(name: &str, kql_type: &str, data_type: &str) -> RemoteColumn {
    let t = kql_type.trim().to_ascii_lowercase();
    let t = if t.is_empty() {
        match data_type.trim().trim_start_matches("System.") {
            "Boolean" | "SByte" => "bool",
            "Int32" => "int",
            "Int64" => "long",
            "Double" | "Single" => "real",
            "Decimal" | "Data.SqlTypes.SqlDecimal" => "decimal",
            "String" => "string",
            "DateTime" => "datetime",
            "TimeSpan" => "timespan",
            "Guid" => "guid",
            _ => "dynamic",
        }
        .to_string()
    } else {
        t
    };
    let (ty, comparable) = match t.as_str() {
        "bool" | "boolean" => (RemoteType::Logical, true),
        "int" => (RemoteType::Int32, true),
        "long" => (RemoteType::Int64, true),
        "real" | "double" => (RemoteType::Double, true),
        "decimal" => (RemoteType::Decimal, true),
        // `==` compares strings case-sensitively (Learn, Azure Data Explorer connector)
        "string" => (RemoteType::Text, true),
        // a filter's constant is a date, which M never compares with a date-time
        "datetime" | "date" => (RemoteType::DateTime, false),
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
        // a dynamic value's JSON text
        other => other.to_string().into(),
    };
    let t = text.as_ref();
    let bad = || format!("unexpected {ty:?} value `{}`", bicraft_data::remote_sql::short(t));
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(t.to_string())
        }
        RemoteType::Logical => match t {
            "true" | "True" | "1" => RemoteValue::Logical(true),
            "false" | "False" | "0" => RemoteValue::Logical(false),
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
        RemoteType::DateTime => {
            let (year, month, day, millis) = datetime(t).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(ticks_below(t))
        }
        RemoteType::Date | RemoteType::Time | RemoteType::DateTimeZone | RemoteType::Binary => {
            return Err(bad());
        }
    })
}

/// A real as the REST API writes it: a JSON number, or `NaN`, `Infinity` and `-Infinity` as
/// text.
fn float(t: &str) -> Option<f64> {
    match t {
        "NaN" | "nan" => Some(f64::NAN),
        "Infinity" | "+Infinity" | "inf" => Some(f64::INFINITY),
        "-Infinity" | "-inf" => Some(f64::NEG_INFINITY),
        s => s.parse::<f64>().ok().filter(|x| x.is_finite()),
    }
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD[(T| )hh:mm[:ss[.fffffff]]][Z]` (years 1 to 9999): the date and the
/// milliseconds since midnight (finer ticks left to [`ticks_below`]).
fn datetime(s: &str) -> Option<(i32, u8, u8, u32)> {
    let s = s.strip_suffix('Z').unwrap_or(s);
    let (d, clock) = match s.split_once(['T', ' ']) {
        Some((d, c)) => (d, c),
        None => (s, "00:00:00"),
    };
    let mut it = d.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let day: u8 = num(it.next()?, 2)?;
    if it.next().is_some() || y < 1 || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let (hms, frac) = match clock.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
        Some(_) => return None,
        None => (clock, ""),
    };
    let mut it = hms.split(':');
    let h: u32 = num(it.next()?, 2)?;
    let min: u32 = num(it.next()?, 2)?;
    let sec: u32 = match it.next() {
        Some(x) => num(x, 2)?,
        None => 0,
    };
    if it.next().is_some() || h > 23 || min > 59 || sec > 59 {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some((y, m, day, ((h * 60 + min) * 60 + sec) * 1000 + ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn type_names() {
        let ty = |t: &str, d: &str| {
            let c = column("c", t, d);
            (c.ty, c.comparable)
        };
        assert_eq!(ty("long", ""), (RemoteType::Int64, true));
        assert_eq!(ty("Int", ""), (RemoteType::Int32, true));
        assert_eq!(ty("real", ""), (RemoteType::Double, true));
        assert_eq!(ty("decimal", ""), (RemoteType::Decimal, true));
        assert_eq!(ty("string", ""), (RemoteType::Text, true));
        assert_eq!(ty("datetime", ""), (RemoteType::DateTime, false));
        assert_eq!(ty("timespan", ""), (RemoteType::Text, false));
        assert_eq!(ty("guid", ""), (RemoteType::Text, false));
        assert_eq!(ty("dynamic", ""), (RemoteType::Text, false));
        assert_eq!(ty("", "System.Int64"), (RemoteType::Int64, true));
        assert_eq!(ty("", "SByte"), (RemoteType::Logical, true));
        assert_eq!(ty("", "System.Object"), (RemoteType::Text, false));
    }

    #[test]
    fn values() {
        let v = |j: Value, t: RemoteType| value(&j, t);
        assert_eq!(
            v(json!(9_223_372_036_854_775_807_i64), RemoteType::Int64).unwrap(),
            RemoteValue::Int(i64::MAX)
        );
        assert!(
            v(json!("NaN"), RemoteType::Double)
                .is_ok_and(|x| matches!(x, RemoteValue::Double(d) if d.is_nan()))
        );
        assert_eq!(
            v(json!("12.3400"), RemoteType::Decimal).unwrap(),
            RemoteValue::Decimal("12.3400".into())
        );
        assert_eq!(
            v(json!("2026-01-05T10:20:30.1234567Z"), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_123
            }
            .finer(4567)
        );
        assert_eq!(
            v(json!({"a": [1, 2]}), RemoteType::Text).unwrap(),
            RemoteValue::Text("{\"a\":[1,2]}".into())
        );
        assert_eq!(
            v(json!(""), RemoteType::Text).unwrap(),
            RemoteValue::Text(String::new())
        );
        assert_eq!(
            v(json!(false), RemoteType::Logical).unwrap(),
            RemoteValue::Logical(false)
        );
        for (bad, t) in [
            (json!(1.5), RemoteType::Int64),
            (json!("2026-13-01T00:00:00Z"), RemoteType::DateTime),
            (json!("0000-01-01T00:00:00Z"), RemoteType::DateTime),
            (json!("2026-01-01T24:00:00Z"), RemoteType::DateTime),
            (json!("1e5"), RemoteType::Decimal),
            (json!("yes"), RemoteType::Logical),
        ] {
            assert!(v(bad.clone(), t).is_err(), "{bad} {t:?}");
        }
    }
}

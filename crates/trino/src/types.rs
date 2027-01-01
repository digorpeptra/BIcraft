//! Trino type names → the M types the connector gives a column, and the JSON values of Trino's
//! client protocol (the `data` rows of each page) → [`RemoteValue`]s.
//!
//! The rules (Trino documentation, *Data types*; docs/formats/trino.md): `varchar[(n)]` text;
//! `char(n)` text that SQL compares padded with spaces, so not as M does; `boolean` logical;
//! `tinyint`, `smallint`, `integer`, `bigint` whole numbers of their width; `decimal(p, s)` an
//! exact decimal (sent as a JSON string); `double` double; `real` single (SQL compares it in
//! single precision); `date` a date; `time(p)` a time; `timestamp(p)` a date-time;
//! `timestamp(p) with time zone` a date-time with its offset (`UTC` or `±hh:mm`; a value in a
//! named zone such as `Europe/Paris` is refused, as BIcraft has no zone database here);
//! `varbinary` binary (sent in base64); `json`, `uuid`, `ipaddress`, `time with time zone`,
//! intervals, `array`, `map`, `row` and any other type the JSON text of the value; `unknown`
//! (a `NULL` column) no type. The protocol page does not list how each value is written; these
//! shapes are BIcraft's reading of Trino's answers; the numbers, texts, dates and moments were
//! checked on a real Trino 484, the others against BIcraft's fake server only.
//!
//! Role: parse value type

use base64::Engine;
use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::Value;

/// The base of a type name: lower case, the name before `(`, with `with time zone` kept apart.
fn base(type_name: &str) -> (String, bool) {
    let t = type_name.trim().to_ascii_lowercase();
    let zoned = t.ends_with(" with time zone");
    let name = t.split(['(', ' ']).next().unwrap_or_default().to_string();
    (name, zoned)
}

/// The M type of a Trino column, and whether SQL compares its values exactly as M does.
pub fn column(name: &str, type_name: &str) -> RemoteColumn {
    let (base, zoned) = base(type_name);
    let (ty, comparable) = match base.as_str() {
        "varchar" => (RemoteType::Text, true),
        // padded with spaces to its length and compared so
        "char" => (RemoteType::Text, false),
        "boolean" => (RemoteType::Logical, true),
        "tinyint" => (RemoteType::Int8, true),
        "smallint" => (RemoteType::Int16, true),
        "integer" | "int" => (RemoteType::Int32, true),
        "bigint" => (RemoteType::Int64, true),
        "decimal" => (RemoteType::Decimal, true),
        "double" => (RemoteType::Double, true),
        // SQL compares a real with a constant in single precision; M in double
        "real" => (RemoteType::Single, false),
        "date" => (RemoteType::Date, true),
        "time" if zoned => (RemoteType::Text, false),
        "time" => (RemoteType::Time, false),
        // a filter's date constant is compared at midnight by Trino; M compares a date-time
        // with a date not at all
        "timestamp" if zoned => (RemoteType::DateTimeZone, false),
        "timestamp" => (RemoteType::DateTime, false),
        "varbinary" => (RemoteType::Binary, false),
        "unknown" => (RemoteType::Any, false),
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

/// Longest base64 text of a `varbinary` value decoded (64 MiB of bytes).
const MAX_BINARY_TEXT: usize = (64 << 20) / 3 * 4;

/// A cell of a row.
pub fn value(cell: &Value, ty: RemoteType) -> Result<RemoteValue, String> {
    let text: std::borrow::Cow<'_, str> = match cell {
        Value::Null => return Ok(RemoteValue::Null),
        Value::String(s) => s.as_str().into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => n.to_string().into(),
        // arrays, maps and rows as their JSON text
        other => other.to_string().into(),
    };
    let t = text.as_ref();
    let bad = || format!("unexpected {ty:?} value `{}`", bicraft_data::remote_sql::short(t));
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(t.to_string())
        }
        RemoteType::Logical => match cell {
            Value::Bool(b) => RemoteValue::Logical(*b),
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
        RemoteType::DateTimeZone => {
            let (d, rest) = t.split_once(' ').ok_or_else(bad)?;
            let (year, month, day) = date(d).ok_or_else(bad)?;
            let (clock, zone) = rest.split_once(' ').ok_or_else(bad)?;
            let millis = time(clock).ok_or_else(bad)?;
            let offset_minutes = offset(zone).ok_or_else(|| {
                format!(
                    "the time zone `{}` is not an offset (UTC or ±hh:mm); convert the column in \
                     the source (AT TIME ZONE 'UTC')",
                    bicraft_data::remote_sql::short(zone)
                )
            })?;
            RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis,
                offset_minutes,
            }
            .finer(ticks_below(clock))
        }
        RemoteType::Time => RemoteValue::Time {
            millis: time(t).ok_or_else(bad)?,
        }
        .finer(ticks_below(t)),
        RemoteType::Binary => {
            if t.len() > MAX_BINARY_TEXT {
                return Err("a varbinary value is larger than 64 MiB".into());
            }
            RemoteValue::Binary(
                base64::engine::general_purpose::STANDARD
                    .decode(t)
                    .map_err(|_| bad())?,
            )
        }
    })
}

/// A float as Trino writes it in JSON: a number, or `NaN`, `Infinity` and `-Infinity` as strings.
fn float(t: &str) -> Option<f64> {
    match t {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        s => s.parse::<f64>().ok().filter(|x| x.is_finite()),
    }
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD` (years 0000–9999; Trino's wider dates are refused).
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

/// `hh:mm:ss[.f…]` (up to 12 fractional digits, `time(12)`) as milliseconds since midnight
/// (fractions past milliseconds truncated).
fn time(s: &str) -> Option<u32> {
    let (clock, frac) = match s.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 12 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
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

/// A zone written as an offset: `UTC`, `Z` or `±hh:mm`, in minutes east of UTC.
fn offset(zone: &str) -> Option<i16> {
    if matches!(zone, "UTC" | "Z" | "GMT") {
        return Some(0);
    }
    let (sign, rest) = match zone.as_bytes().first()? {
        b'+' => (1i16, zone.get(1..)?),
        b'-' => (-1i16, zone.get(1..)?),
        _ => return None,
    };
    let (h, m) = rest.split_once(':')?;
    let h: i16 = num(h, 2)?;
    let m: i16 = num(m, 2)?;
    if h > 18 || m > 59 {
        return None;
    }
    Some(sign * (h * 60 + m))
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
        assert_eq!(ty("varchar"), (RemoteType::Text, true));
        assert_eq!(ty("varchar(10)"), (RemoteType::Text, true));
        assert_eq!(ty("char(3)"), (RemoteType::Text, false));
        assert_eq!(ty("tinyint"), (RemoteType::Int8, true));
        assert_eq!(ty("smallint"), (RemoteType::Int16, true));
        assert_eq!(ty("integer"), (RemoteType::Int32, true));
        assert_eq!(ty("bigint"), (RemoteType::Int64, true));
        assert_eq!(ty("decimal(18,4)"), (RemoteType::Decimal, true));
        assert_eq!(ty("real"), (RemoteType::Single, false));
        assert_eq!(ty("double"), (RemoteType::Double, true));
        assert_eq!(ty("time(3)"), (RemoteType::Time, false));
        assert_eq!(ty("time(3) with time zone"), (RemoteType::Text, false));
        assert_eq!(ty("timestamp(6)"), (RemoteType::DateTime, false));
        assert_eq!(
            ty("timestamp(3) with time zone"),
            (RemoteType::DateTimeZone, false)
        );
        assert_eq!(ty("varbinary"), (RemoteType::Binary, false));
        assert_eq!(ty("array(row(a integer, b varchar))"), (RemoteType::Text, false));
        assert_eq!(ty("map(varchar, bigint)"), (RemoteType::Text, false));
        assert_eq!(ty("uuid"), (RemoteType::Text, false));
        assert_eq!(ty("unknown"), (RemoteType::Any, false));
    }

    #[test]
    fn values() {
        let v = |j: Value, t: RemoteType| value(&j, t);
        assert_eq!(
            v(json!("-12.3400"), RemoteType::Decimal).unwrap(),
            RemoteValue::Decimal("-12.3400".into())
        );
        assert_eq!(
            v(json!(-9_223_372_036_854_775_808i64), RemoteType::Int64).unwrap(),
            RemoteValue::Int(i64::MIN)
        );
        assert!(
            v(json!("NaN"), RemoteType::Double)
                .is_ok_and(|x| matches!(x, RemoteValue::Double(d) if d.is_nan()))
        );
        assert_eq!(
            v(json!("-Infinity"), RemoteType::Double).unwrap(),
            RemoteValue::Double(f64::NEG_INFINITY)
        );
        assert_eq!(
            v(json!("2026-01-05 10:20:30.123456789012"), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_123
            }
            .finer(4567)
        );
        assert_eq!(
            v(json!("2026-01-05 10:20:30.500 -05:30"), RemoteType::DateTimeZone).unwrap(),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_500,
                offset_minutes: -330
            }
        );
        assert_eq!(
            v(json!("AAEC"), RemoteType::Binary).unwrap(),
            RemoteValue::Binary(vec![0, 1, 2])
        );
        assert_eq!(
            v(json!({"a": [1, 2]}), RemoteType::Text).unwrap(),
            RemoteValue::Text("{\"a\":[1,2]}".into())
        );
        for (bad, t) in [
            (json!(1.5), RemoteType::Int64),
            (json!("2026-13-01"), RemoteType::Date),
            (json!("+12345-01-01"), RemoteType::Date),
            (json!("2026-01-01T00:00:00"), RemoteType::DateTime),
            (
                json!("2026-01-01 00:00:00 Europe/Paris"),
                RemoteType::DateTimeZone,
            ),
            (json!("1.2.3"), RemoteType::Decimal),
            (json!("true"), RemoteType::Logical),
            (json!("24:00:00"), RemoteType::Time),
            (json!("not base64!"), RemoteType::Binary),
        ] {
            assert!(v(bad.clone(), t).is_err(), "{bad} {t:?}");
        }
    }
}

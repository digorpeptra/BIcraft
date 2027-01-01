//! Snowflake column types → the M types the connector gives a column, and the `jsonv2` values of
//! the SQL API → [`RemoteValue`]s.
//!
//! The result metadata names each column's type (`resultSetMetaData.rowType[i].type`: `fixed`,
//! `real`, `text`, `boolean`, `date`, `time`, `timestamp_ltz`, `timestamp_ntz`, `timestamp_tz`,
//! `binary`, `variant`, `object`, `array`, …) with its `precision`, `scale` and `collation`. Every
//! value is a JSON string or `null`: numbers as decimal text, a date as days since 1970-01-01, a
//! time as seconds since midnight, a timestamp as seconds since the epoch (with a fraction), a
//! `timestamp_tz` followed by a space and its offset in minutes plus 1440, binary as hex
//! (Snowflake, "SQL API reference", *Getting the data from the results*).

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue};
use bicraft_locale::calendar::civil_from_days;
use serde_json::Value;

/// The M type of a Snowflake column, and whether SQL compares its values exactly as M does.
pub(crate) fn column(
    name: &str,
    type_name: &str,
    precision: Option<i64>,
    scale: Option<i64>,
    collation: Option<&str>,
) -> RemoteColumn {
    let lower = type_name.trim().to_ascii_lowercase();
    let (ty, comparable) = match lower.as_str() {
        "fixed" => {
            // NUMBER(p, 0) with at most 18 digits always fits an Int64; wider whole numbers
            // (the default NUMBER is NUMBER(38, 0)) and fractions stay exact decimals.
            if scale.unwrap_or(0) == 0 && precision.is_some_and(|p| (1..=18).contains(&p)) {
                (RemoteType::Int64, true)
            } else {
                (RemoteType::Decimal, true)
            }
        }
        // FLOAT, DOUBLE, REAL: all double precision in Snowflake.
        "real" => (RemoteType::Double, true),
        // A collation (`en-ci`, …) changes what `=` means.
        "text" => (RemoteType::Text, collation.is_none_or(|c| c.trim().is_empty())),
        "boolean" => (RemoteType::Logical, true),
        "date" => (RemoteType::Date, true),
        "time" => (RemoteType::Time, false),
        "timestamp_ntz" | "timestamp_ltz" => (RemoteType::DateTime, false),
        "timestamp_tz" => (RemoteType::DateTimeZone, false),
        "binary" => (RemoteType::Binary, false),
        // VARIANT, OBJECT, ARRAY, GEOGRAPHY, GEOMETRY, VECTOR, …: their text (JSON).
        _ => (RemoteType::Text, false),
    };
    // a text under a collation compares exactly as a copy under `utf8`, the comparison of its
    // UTF-8 bytes (Snowflake, "Collation support"; the `COLLATE` function changes the collation,
    // not the string)
    let text = lower == "text" && !comparable;
    RemoteColumn {
        name: name.to_string(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: text.then_some("utf8"),
    }
}

/// A cell of the API's `data`.
pub(crate) fn value(cell: &Value, ty: RemoteType) -> Result<RemoteValue, String> {
    let text: std::borrow::Cow<'_, str> = match cell {
        Value::Null => return Ok(RemoteValue::Null),
        Value::String(s) => s.as_str().into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        other => other.to_string().into(),
    };
    let t = text.as_ref().trim();
    let bad = || format!("unexpected {ty:?} value `{}`", bicraft_data::remote_sql::short(t));
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(text.into_owned())
        }
        RemoteType::Logical => match t.to_ascii_lowercase().as_str() {
            "true" | "1" => RemoteValue::Logical(true),
            "false" | "0" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            RemoteValue::Int(t.parse::<i64>().map_err(|_| bad())?)
        }
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(float(t).ok_or_else(bad)?),
        RemoteType::Decimal => {
            let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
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
            let days: i64 = whole(t).ok_or_else(bad)?;
            let (year, month, day) = ymd(days).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::Time => {
            let (ms, below) = millis(t).ok_or_else(bad)?;
            if !(0..MS_PER_DAY).contains(&ms) {
                return Err(bad());
            }
            RemoteValue::Time {
                millis: u32::try_from(ms).map_err(|_| bad())?,
            }
            .finer(below)
        }
        RemoteType::DateTime => {
            let (ms, below) = millis(t).ok_or_else(bad)?;
            let (year, month, day, millis) = split(ms).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(below)
        }
        RemoteType::DateTimeZone => {
            let (secs, off) = t.split_once(' ').ok_or_else(bad)?;
            let off: i64 = whole(off.trim()).ok_or_else(bad)?;
            let offset = off
                .checked_sub(1440)
                .filter(|o| (-1440..=1440).contains(o))
                .ok_or_else(bad)?;
            let (ms, below) = millis(secs).ok_or_else(bad)?;
            let local = offset
                .checked_mul(60_000)
                .and_then(|o| ms.checked_add(o))
                .ok_or_else(bad)?;
            let (year, month, day, millis) = split(local).ok_or_else(bad)?;
            RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis,
                offset_minutes: i16::try_from(offset).map_err(|_| bad())?,
            }
            .finer(below)
        }
        RemoteType::Binary => RemoteValue::Binary(hex(t).ok_or_else(bad)?),
    })
}

fn float(t: &str) -> Option<f64> {
    match t.to_ascii_lowercase().as_str() {
        "nan" => Some(f64::NAN),
        "inf" | "+inf" | "infinity" | "+infinity" => Some(f64::INFINITY),
        "-inf" | "-infinity" => Some(f64::NEG_INFINITY),
        s => s.parse::<f64>().ok().filter(|x| x.is_finite()),
    }
}

/// An optionally signed decimal integer of at most 18 digits.
fn whole(t: &str) -> Option<i64> {
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
    if digits.is_empty() || digits.len() > 18 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok()
}

const MS_PER_DAY: i64 = 86_400_000;
/// Seconds of 0001-01-01 and 10000-01-01 from the epoch: the range of M dates (with a day of
/// margin for offsets).
const MIN_SECS: i64 = -62_135_596_800 - 86_400;
const MAX_SECS: i64 = 253_402_300_800 + 86_400;

/// `[-]seconds[.fraction]` → milliseconds and the ticks of 100 ns after them, both rounded down (fractions beyond the tick
/// are dropped toward the earlier instant).
fn millis(t: &str) -> Option<(i64, u16)> {
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty() || int.len() > 12 || !int.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs: i64 = int.parse().ok()?;
    if secs > MAX_SECS {
        return None;
    }
    // Whole ticks of the magnitude, and whether a fraction of one is left (nanoseconds from 0001 to 9999 do not fit an
    // i64).
    let mut part: i64 = 0;
    for b in frac.bytes().chain(std::iter::repeat(b'0')).take(7) {
        part = part * 10 + i64::from(b - b'0');
    }
    let below_tick = frac.bytes().skip(7).any(|b| b != b'0');
    let total = secs.checked_mul(10_000_000)?.checked_add(part)?;
    let total = if neg {
        total.checked_neg()?.checked_sub(i64::from(below_tick))?
    } else {
        total
    };
    let s = total.div_euclid(10_000_000);
    if !(MIN_SECS..=MAX_SECS).contains(&s) {
        return None;
    }
    Some((
        total.div_euclid(10_000),
        u16::try_from(total.rem_euclid(10_000)).ok()?,
    ))
}

fn ymd(days: i64) -> Option<(i32, u8, u8)> {
    if !(MIN_SECS / 86_400..=MAX_SECS / 86_400).contains(&days) {
        return None;
    }
    let (y, m, d) = civil_from_days(days);
    Some((
        i32::try_from(y).ok()?,
        u8::try_from(m).ok()?,
        u8::try_from(d).ok()?,
    ))
}

/// Milliseconds since the epoch → date and milliseconds of the day.
fn split(ms: i64) -> Option<(i32, u8, u8, u32)> {
    let (y, m, d) = ymd(ms.div_euclid(MS_PER_DAY))?;
    Some((y, m, d, u32::try_from(ms.rem_euclid(MS_PER_DAY)).ok()?))
}

/// Hex text (Snowflake's default `BINARY_OUTPUT_FORMAT`).
fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    s.as_bytes()
        .chunks(2)
        .map(|p| Some((nibble(*p.first()?)? << 4) | nibble(*p.get(1)?)?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dt(year: i32, month: u8, day: u8, millis: u32) -> RemoteValue {
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        }
    }

    #[test]
    fn column_types() {
        let c = |t: &str, p: Option<i64>, s: Option<i64>, coll: Option<&str>| {
            let c = column("c", t, p, s, coll);
            (c.ty, c.comparable)
        };
        assert_eq!(c("FIXED", Some(18), Some(0), None), (RemoteType::Int64, true));
        assert_eq!(c("fixed", Some(38), Some(0), None), (RemoteType::Decimal, true));
        assert_eq!(c("fixed", Some(12), Some(2), None), (RemoteType::Decimal, true));
        assert_eq!(c("fixed", None, None, None), (RemoteType::Decimal, true));
        assert_eq!(c("real", None, None, None), (RemoteType::Double, true));
        assert_eq!(c("text", None, None, None), (RemoteType::Text, true));
        assert_eq!(c("text", None, None, Some("en-ci")), (RemoteType::Text, false));
        assert_eq!(
            c("timestamp_tz", None, Some(9), None),
            (RemoteType::DateTimeZone, false)
        );
        assert_eq!(c("variant", None, None, None), (RemoteType::Text, false));
        // a collated text groups under `utf8`; JSON text has no collation to undo
        let binary = |t: &str, coll: Option<&str>| column("c", t, None, None, coll).binary_collation;
        assert_eq!(binary("text", Some("en-ci")), Some("utf8"));
        assert_eq!(binary("text", None), None);
        assert_eq!(binary("variant", None), None);
    }

    #[test]
    fn values() {
        let v = |c: Value, t| value(&c, t).unwrap();
        assert_eq!(v(json!(null), RemoteType::Int64), RemoteValue::Null);
        assert_eq!(v(json!("42"), RemoteType::Int64), RemoteValue::Int(42));
        assert_eq!(v(json!("1"), RemoteType::Logical), RemoteValue::Logical(true));
        assert_eq!(
            v(json!("FALSE"), RemoteType::Logical),
            RemoteValue::Logical(false)
        );
        assert_eq!(
            v(json!("-12.50"), RemoteType::Decimal),
            RemoteValue::Decimal("-12.50".into())
        );
        assert_eq!(
            v(json!("1.5e10"), RemoteType::Double),
            RemoteValue::Double(1.5e10)
        );
        assert!(matches!(v(json!("NaN"), RemoteType::Double), RemoteValue::Double(x) if x.is_nan()));
        assert_eq!(
            v(json!("-inf"), RemoteType::Double),
            RemoteValue::Double(f64::NEG_INFINITY)
        );
        // 20458 days after 1970-01-01
        assert_eq!(
            v(json!("20458"), RemoteType::Date),
            RemoteValue::Date {
                year: 2026,
                month: 1,
                day: 5
            }
        );
        assert_eq!(
            v(json!("-1"), RemoteType::Date),
            RemoteValue::Date {
                year: 1969,
                month: 12,
                day: 31
            }
        );
        assert_eq!(
            v(json!("49510.123456789"), RemoteType::Time),
            RemoteValue::Time { millis: 49_510_123 }.finer(4567)
        );
        assert_eq!(
            v(json!("1767620710.123000000"), RemoteType::DateTime),
            dt(2026, 1, 5, 49_510_123)
        );
        // before the epoch: rounded toward the earlier instant
        assert_eq!(
            v(json!("-0.0005"), RemoteType::DateTime),
            dt(1969, 12, 31, 86_399_999).finer(5000)
        );
        // 960 = 1440 - 480: UTC-08:00, the local clock 8 hours earlier
        assert_eq!(
            v(json!("1767620710.000000000 960"), RemoteType::DateTimeZone),
            RemoteValue::DateTimeZone {
                year: 2026,
                month: 1,
                day: 5,
                millis: 49_510_000 - 8 * 3_600_000,
                offset_minutes: -480
            }
        );
        assert_eq!(
            v(json!("48656C6c6f"), RemoteType::Binary),
            RemoteValue::Binary(b"Hello".to_vec())
        );
        assert_eq!(
            v(json!("{\n  \"a\": 1\n}"), RemoteType::Text),
            RemoteValue::Text("{\n  \"a\": 1\n}".into())
        );
        for (c, t) in [
            (json!("x"), RemoteType::Int64),
            (json!("1e3"), RemoteType::Decimal),
            (json!("99999999999999999"), RemoteType::Date),
            (json!("86400"), RemoteType::Time),
            (json!("1.0000000001"), RemoteType::DateTime),
            (json!("999999999999.5"), RemoteType::DateTime),
            (json!("1767620710.0 3000"), RemoteType::DateTimeZone),
            (json!("1767620710.0"), RemoteType::DateTimeZone),
            (json!("yes"), RemoteType::Logical),
            (json!("abc"), RemoteType::Binary),
            (json!("zz"), RemoteType::Binary),
        ] {
            assert!(value(&c, t).is_err(), "{c} as {t:?}");
        }
    }

    /// Regression (found by the fuzz smoke test's seeds): timestamps before 1677-09-21 or after
    /// 2262-04-11, out of an i64 of nanoseconds, were refused although M dates reach 0001 and
    /// 9999.
    #[test]
    fn timestamps_cover_the_m_date_range() {
        let v = |c: &str, t| value(&json!(c), t).unwrap();
        assert_eq!(v("-62135596800.000000000", RemoteType::DateTime), dt(1, 1, 1, 0));
        assert_eq!(
            v("253402300799.999999999", RemoteType::DateTime),
            dt(9999, 12, 31, 86_399_999).finer(9999)
        );
        assert_eq!(
            v("-62135596799.9995", RemoteType::DateTime),
            dt(1, 1, 1, 0).finer(5000)
        );
        assert_eq!(
            v("-11676096000.5", RemoteType::DateTime),
            dt(1599, 12, 31, 86_399_500)
        );
        assert_eq!(
            v("-11676096000.0005", RemoteType::DateTime),
            dt(1599, 12, 31, 86_399_999).finer(5000)
        );
        assert_eq!(
            v("-11676096000.000000000 1440", RemoteType::DateTimeZone),
            RemoteValue::DateTimeZone {
                year: 1600,
                month: 1,
                day: 1,
                millis: 0,
                offset_minutes: 0
            }
        );
    }
}

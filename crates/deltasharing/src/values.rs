//! The values of a shared table: the Power Query type of each Delta type (BIcraft's reading, the
//! one its Databricks connector gives the same Delta tables: `timestamp` and `timestamp_ntz` as
//! a date and time, the former as its UTC clock), the cells of the Parquet files converted to the
//! column's type, and the partition values of the file actions, which the protocol serializes as
//! text (an empty text or `null` is null; dates `yyyy-mm-dd`, timestamps `yyyy-mm-dd hh:mm:ss`).
//! A type BIcraft does not read (`array`, `map`, `struct`, `variant`, and `binary` as a
//! partition column) is refused by its name. See docs/formats/delta-sharing.md, *Types*.
//!
//! Role: convert value (import-mode)

use bicraft_data::connect::{RemoteType, RemoteValue};
use bicraft_parquet::{ColumnType, Value as P};

use crate::answer::DeltaType;

/// The Power Query type of a Delta type; `Err` names a type BIcraft does not read.
pub fn remote_type(t: &DeltaType) -> Result<RemoteType, String> {
    Ok(match t {
        DeltaType::String => RemoteType::Text,
        DeltaType::Long => RemoteType::Int64,
        DeltaType::Integer => RemoteType::Int32,
        DeltaType::Short => RemoteType::Int16,
        DeltaType::Byte => RemoteType::Int8,
        DeltaType::Float => RemoteType::Single,
        DeltaType::Double => RemoteType::Double,
        DeltaType::Decimal { .. } => RemoteType::Decimal,
        DeltaType::Boolean => RemoteType::Logical,
        DeltaType::Binary => RemoteType::Binary,
        DeltaType::Date => RemoteType::Date,
        DeltaType::Timestamp | DeltaType::TimestampNtz => RemoteType::DateTime,
        DeltaType::Other(name) => return Err(format!("the Delta type `{name}`")),
    })
}

/// Whether a Parquet column of type `c` holds values of a column of type `t` (a column of no
/// type, `UNKNOWN`, holds nulls only).
pub fn fits(t: RemoteType, c: ColumnType) -> bool {
    use ColumnType as C;
    let integer = matches!(c, C::Int8 | C::Int16 | C::Int32 | C::Int64 | C::Byte);
    c == C::Null
        || match t {
            RemoteType::Text => c == C::Text,
            RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => integer,
            RemoteType::Single => c == C::Single,
            RemoteType::Double => matches!(c, C::Double | C::Single),
            RemoteType::Decimal => c == C::Decimal || integer,
            RemoteType::Logical => c == C::Logical,
            RemoteType::Binary => matches!(c, C::Binary | C::Text),
            RemoteType::Date => c == C::Date,
            RemoteType::DateTime => matches!(c, C::DateTime | C::DateTimeZone),
            _ => false,
        }
}

/// `unscaled / 10^scale` as exact decimal text (`-123.4500`).
pub fn decimal_text(unscaled: i128, scale: u32) -> String {
    let digits = unscaled.unsigned_abs().to_string();
    let sign = if unscaled < 0 { "-" } else { "" };
    let s = usize::try_from(scale).unwrap_or(usize::MAX);
    if s == 0 {
        return format!("{sign}{digits}");
    }
    let padded = if digits.len() <= s {
        format!(
            "{}{digits}",
            "0".repeat(s.saturating_add(1).saturating_sub(digits.len()))
        )
    } else {
        digits
    };
    let cut = padded.len().saturating_sub(s);
    let (int, frac) = padded.split_at(cut);
    format!("{sign}{int}.{frac}")
}

fn date(d: jiff::civil::Date) -> RemoteValue {
    RemoteValue::Date {
        year: i32::from(d.year()),
        month: u8::try_from(d.month()).unwrap_or(1),
        day: u8::try_from(d.day()).unwrap_or(1),
    }
}

fn date_time(dt: jiff::civil::DateTime) -> RemoteValue {
    let millis = i64::from(dt.hour()) * 3_600_000
        + i64::from(dt.minute()) * 60_000
        + i64::from(dt.second()) * 1000
        + i64::from(dt.subsec_nanosecond()) / 1_000_000;
    RemoteValue::DateTime {
        year: i32::from(dt.year()),
        month: u8::try_from(dt.month()).unwrap_or(1),
        day: u8::try_from(dt.day()).unwrap_or(1),
        millis: u32::try_from(millis).unwrap_or(0),
    }
    .finer(u16::try_from(dt.subsec_nanosecond() % 1_000_000 / 100).unwrap_or(0))
}

/// A date `days` after 1970-01-01.
fn epoch_date(days: i64) -> Result<RemoteValue, String> {
    let span = jiff::Span::new()
        .try_days(days)
        .map_err(|_| "a date is out of range".to_string())?;
    jiff::civil::date(1970, 1, 1)
        .checked_add(span)
        .map(date)
        .map_err(|_| "a date is out of range".to_string())
}

/// The UTC date and time `ticks` of 100 ns after 1970-01-01T00:00.
fn epoch_ticks(ticks: i64) -> Result<RemoteValue, String> {
    // (a `Timestamp` ends before the last day of 9999)
    const SECOND: i64 = 10_000_000;
    let nanos = i32::try_from(ticks.rem_euclid(SECOND) * 100).unwrap_or(0);
    jiff::civil::date(1970, 1, 1)
        .at(0, 0, 0, 0)
        .checked_add(jiff::SignedDuration::new(ticks.div_euclid(SECOND), nanos))
        .map(date_time)
        .map_err(|_| "a timestamp is out of range".to_string())
}

/// One cell of a Parquet file, of a column whose type is `t` and whose Parquet type [`fits`] it.
pub fn cell(v: P, t: RemoteType) -> Result<RemoteValue, String> {
    Ok(match v {
        P::Null => RemoteValue::Null,
        P::Bool(b) => RemoteValue::Logical(b),
        P::Int(i) if t == RemoteType::Decimal => RemoteValue::Decimal(i.to_string()),
        P::Int(i) => RemoteValue::Int(i),
        P::Double(x) => RemoteValue::Double(x),
        P::Decimal { unscaled, scale } => RemoteValue::Decimal(decimal_text(unscaled, scale)),
        P::Date(d) => epoch_date(i64::from(d))?,
        P::Timestamp(t) => epoch_ticks(t)?,
        P::Time(t) => RemoteValue::Time {
            millis: u32::try_from(t / 10_000).map_err(|_| "a time is out of range".to_string())?,
        }
        .finer(u16::try_from(t.rem_euclid(10_000)).unwrap_or(0)),
        P::Text(s) if t == RemoteType::Binary => RemoteValue::Binary(s.into_bytes()),
        P::Text(s) => RemoteValue::Text(s),
        P::Bytes(b) => RemoteValue::Binary(b),
    })
}

/// Exact decimal text: an optional `-`, digits, an optional `.` and digits.
fn decimal_literal(t: &str) -> Option<String> {
    let body = t.strip_prefix('-').unwrap_or(t);
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let ok = !int.is_empty()
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && (frac.is_empty() || !body.ends_with('.'))
        && body.len() <= 80;
    ok.then(|| t.to_string())
}

/// A partition value as the protocol serializes it, read as a value of the Delta type `t`
/// (`None`, or an empty text: null).
pub fn partition(text: Option<&str>, t: &DeltaType) -> Result<RemoteValue, String> {
    let Some(text) = text.filter(|t| !t.is_empty()) else {
        return Ok(RemoteValue::Null);
    };
    let bad = || {
        format!(
            "the partition value `{}` is not a {}",
            text.chars().take(80).collect::<String>(),
            match t {
                DeltaType::Date => "date (yyyy-mm-dd)",
                DeltaType::Timestamp | DeltaType::TimestampNtz => "timestamp (yyyy-mm-dd hh:mm:ss)",
                DeltaType::Boolean => "logical (true or false)",
                DeltaType::Decimal { .. } => "decimal number",
                _ => "number",
            }
        )
    };
    let int = |min: i64, max: i64| {
        text.trim()
            .parse::<i64>()
            .ok()
            .filter(|i| (min..=max).contains(i))
            .map(RemoteValue::Int)
            .ok_or_else(bad)
    };
    match t {
        DeltaType::String => Ok(RemoteValue::Text(text.to_string())),
        DeltaType::Long => int(i64::MIN, i64::MAX),
        DeltaType::Integer => int(i64::from(i32::MIN), i64::from(i32::MAX)),
        DeltaType::Short => int(i64::from(i16::MIN), i64::from(i16::MAX)),
        DeltaType::Byte => int(i64::from(i8::MIN), i64::from(i8::MAX)),
        DeltaType::Float | DeltaType::Double => text
            .trim()
            .parse::<f64>()
            .map(RemoteValue::Double)
            .map_err(|_| bad()),
        DeltaType::Decimal { .. } => decimal_literal(text.trim())
            .map(RemoteValue::Decimal)
            .ok_or_else(bad),
        DeltaType::Boolean => match text.trim().to_ascii_lowercase().as_str() {
            "true" => Ok(RemoteValue::Logical(true)),
            "false" => Ok(RemoteValue::Logical(false)),
            _ => Err(bad()),
        },
        DeltaType::Date => text
            .trim()
            .parse::<jiff::civil::Date>()
            .map(date)
            .map_err(|_| bad()),
        DeltaType::Timestamp | DeltaType::TimestampNtz => {
            // a timestamp with its offset (`…Z`, `…+01:00`) is read as its UTC clock
            bicraft_locale::calendar::utc_clock(text)
                .map(date_time)
                .ok_or_else(bad)
        }
        DeltaType::Binary => Err("a partition column of the Delta type `binary`".into()),
        DeltaType::Other(name) => Err(format!("the Delta type `{name}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_dates_and_partitions() {
        assert_eq!(decimal_text(-12345, 2), "-123.45");
        assert_eq!(decimal_text(5, 3), "0.005");
        assert_eq!(decimal_text(7, 0), "7");
        assert_eq!(
            cell(P::Date(1), RemoteType::Date).unwrap(),
            RemoteValue::Date {
                year: 1970,
                month: 1,
                day: 2
            }
        );
        assert_eq!(
            cell(P::Timestamp(864_000_000_000 + 15_000_007), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 1970,
                month: 1,
                day: 2,
                millis: 1500
            }
            .finer(7)
        );
        assert!(cell(P::Date(i32::MAX), RemoteType::Date).is_err());
        assert!(cell(P::Timestamp(i64::MAX), RemoteType::DateTime).is_err());
        assert_eq!(partition(Some(""), &DeltaType::Long).unwrap(), RemoteValue::Null);
        assert_eq!(partition(None, &DeltaType::String).unwrap(), RemoteValue::Null);
        assert_eq!(
            partition(Some("300"), &DeltaType::Short).unwrap(),
            RemoteValue::Int(300)
        );
        assert!(partition(Some("300"), &DeltaType::Byte).is_err());
        assert_eq!(
            partition(Some("2026-12-16 08:30:01"), &DeltaType::Timestamp).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 16,
                millis: 30_601_000
            }
        );
        assert_eq!(
            partition(Some("2026-12-16T08:30:01+01:00"), &DeltaType::Timestamp).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 16,
                millis: 27_001_000
            }
        );
        assert_eq!(
            partition(
                Some("-1.50"),
                &DeltaType::Decimal {
                    precision: 5,
                    scale: 2
                }
            )
            .unwrap(),
            RemoteValue::Decimal("-1.50".into())
        );
        for (v, t) in [
            (
                "1e3",
                DeltaType::Decimal {
                    precision: 5,
                    scale: 0,
                },
            ),
            ("2026-13-01", DeltaType::Date),
            ("yes", DeltaType::Boolean),
            ("x", DeltaType::Binary),
        ] {
            assert!(partition(Some(v), &t).is_err(), "{v}");
        }
        assert!(fits(RemoteType::Int64, ColumnType::Int32));
        assert!(!fits(RemoteType::Text, ColumnType::Int64));
        assert!(
            remote_type(&DeltaType::Other("map".into()))
                .unwrap_err()
                .contains("map")
        );
    }

    /// The last day a date may be, which tables hold for no end.
    #[test]
    fn the_last_day_is_itself() {
        let last = RemoteValue::DateTime {
            year: 9999,
            month: 12,
            day: 31,
            millis: 0,
        };
        assert_eq!(epoch_ticks(2_534_022_144_000_000_000).unwrap(), last);
        assert_eq!(
            partition(Some("9999-12-31T00:00:00Z"), &DeltaType::Timestamp).unwrap(),
            last
        );
    }
}

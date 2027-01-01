//! Exasol's data types (`dataType` of a result set's column: `type` and its `precision`,
//! `scale`, `size`, `withLocalTimeZone`) mapped to M types, and the JSON values of a result set
//! to typed values. The mapping is BIcraft's reading (no Power BI Desktop observation):
//!
//! | Exasol | M | value |
//! |---|---|---|
//! | `DECIMAL(p, 0)`, p ≤ 18 | `Int64.Type` | a JSON number or its text |
//! | other `DECIMAL(p, s)` | `Decimal.Type` | exact text |
//! | `DOUBLE` | `Number.Type` | a JSON number or its text |
//! | `BOOLEAN` | `Logical.Type` | `true` / `false` |
//! | `CHAR`, `VARCHAR` | `Text.Type` | the text |
//! | `DATE` | `Date.Type` | `yyyy-mm-dd` |
//! | `TIMESTAMP` (with local time zone too) | `DateTime.Type` | `yyyy-mm-dd hh:mm:ss[.fff…]`, kept to the millisecond |
//! | `INTERVAL …`, `HASHTYPE`, `GEOMETRY`, any other | `Text.Type` | the text Exasol sends |
//!
//! Text columns are not [`RemoteColumn::comparable`]: Exasol stores an empty string as NULL, so
//! a filter on text would not keep the rows M keeps.
//!
//! Role: parse value type

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use bicraft_locale::calendar;

use crate::json::Json;

/// What an Exasol column holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Decimal {
        precision: u32,
        scale: u32,
    },
    Double,
    Boolean,
    Char,
    Varchar,
    Date,
    Timestamp,
    /// Any other type (intervals, `HASHTYPE`, `GEOMETRY`, …): read as text, its name kept.
    Other(String),
}

/// A column's type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataType {
    pub kind: Kind,
}

fn small(v: Option<&Json>) -> Option<u32> {
    match v {
        Some(Json::Num(n)) => n.parse().ok(),
        _ => None,
    }
}

impl DataType {
    /// Reads a column's `dataType`.
    pub fn parse(v: &Json) -> Result<Self, String> {
        let name = v
            .get("type")
            .and_then(Json::as_str)
            .ok_or("a data type without its name")?;
        let kind = match name.trim().to_ascii_uppercase().as_str() {
            "DECIMAL" => {
                let precision = small(v.get("precision")).ok_or("a DECIMAL without its precision")?;
                let scale = small(v.get("scale")).unwrap_or(0);
                if precision == 0 || precision > 36 || scale > precision {
                    return Err(format!("a DECIMAL({precision}, {scale})"));
                }
                Kind::Decimal { precision, scale }
            }
            "DOUBLE" | "DOUBLE PRECISION" => Kind::Double,
            "BOOLEAN" => Kind::Boolean,
            "CHAR" => Kind::Char,
            "VARCHAR" => Kind::Varchar,
            "DATE" => Kind::Date,
            "TIMESTAMP" | "TIMESTAMP WITH LOCAL TIME ZONE" => Kind::Timestamp,
            other => Kind::Other(other.chars().take(60).collect()),
        };
        Ok(Self { kind })
    }

    /// The M type of the column.
    pub fn remote(&self) -> RemoteType {
        match &self.kind {
            Kind::Decimal { precision, scale: 0 } if *precision <= 18 => RemoteType::Int64,
            Kind::Decimal { .. } => RemoteType::Decimal,
            Kind::Double => RemoteType::Double,
            Kind::Boolean => RemoteType::Logical,
            Kind::Date => RemoteType::Date,
            Kind::Timestamp => RemoteType::DateTime,
            Kind::Char | Kind::Varchar | Kind::Other(_) => RemoteType::Text,
        }
    }
}

/// The column `name` of type `ty`.
pub fn column(name: &str, ty: &DataType) -> RemoteColumn {
    let remote = ty.remote();
    RemoteColumn {
        name: name.to_string(),
        ty: remote,
        comparable: !matches!(remote, RemoteType::Text),
        padded_text: false,
        binary_collation: None,
    }
}

fn clip(t: &str) -> String {
    t.chars().take(40).collect()
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A number's text: a JSON number or a string.
fn number_text<'a>(v: &'a Json, what: &str) -> Result<&'a str, String> {
    match v {
        Json::Num(n) | Json::Str(n) => Ok(n.trim()),
        _ => Err(format!("a {what} value that is not a number")),
    }
}

/// An exact decimal's text (`-12.340`), checked.
fn decimal(t: &str) -> Result<String, String> {
    let body = t.strip_prefix('-').unwrap_or(t);
    let ok = match body.split_once('.') {
        Some((i, f)) => digits(i) && digits(f),
        None => digits(body),
    };
    if !ok || t.len() > 80 {
        return Err(format!("`{}` is not a decimal number", clip(t)));
    }
    Ok(t.to_string())
}

fn num<T: std::str::FromStr>(s: &str, t: &str, what: &str) -> Result<T, String> {
    if !digits(s) {
        return Err(format!("`{}` is not a {what}", clip(t)));
    }
    s.parse().map_err(|_| format!("`{}` is not a {what}", clip(t)))
}

/// `yyyy-mm-dd`, checked against the calendar.
fn date(t: &str) -> Result<(i32, u8, u8), String> {
    let mut it = t.splitn(3, '-');
    let (y, m, d) = (
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
    );
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(format!("`{}` is not a date", clip(t)));
    }
    let (y, m, d): (i32, u8, u8) = (num(y, t, "date")?, num(m, t, "date")?, num(d, t, "date")?);
    if y < 1
        || !(1..=12).contains(&m)
        || d < 1
        || i64::from(d) > calendar::days_in_month(i64::from(y), i64::from(m))
    {
        return Err(format!("`{}` is not a date", clip(t)));
    }
    Ok((y, m, d))
}

/// `hh:mm:ss[.fff…]` → milliseconds, the fraction cut to the millisecond.
fn time(t: &str, all: &str) -> Result<u32, String> {
    let mut it = t.splitn(3, ':');
    let (h, m, s) = (
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
        it.next().unwrap_or_default(),
    );
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if h.len() != 2
        || m.len() != 2
        || whole.len() != 2
        || frac.len() > 9
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!("`{}` is not a timestamp", clip(all)));
    }
    let (h, m, sec): (u32, u32, u32) = (
        num(h, all, "timestamp")?,
        num(m, all, "timestamp")?,
        num(whole, all, "timestamp")?,
    );
    if h > 23 || m > 59 || sec > 59 {
        return Err(format!("`{}` is not a timestamp", clip(all)));
    }
    let ms: u32 = format!("{frac:0<3}")
        .get(..3)
        .and_then(|f| f.parse().ok())
        .unwrap_or(0);
    Ok(h * 3_600_000 + m * 60_000 + sec * 1000 + ms)
}

/// The value `v` of a column of type `ty`; a text longer than `max_value` bytes is refused.
pub fn value(ty: &DataType, v: &Json, max_value: usize) -> Result<RemoteValue, String> {
    if *v == Json::Null {
        return Ok(RemoteValue::Null);
    }
    if let Json::Str(s) = v
        && s.len() > max_value
    {
        return Err(format!("a value of {} bytes (more than {max_value})", s.len()));
    }
    Ok(match &ty.kind {
        Kind::Decimal { .. } if ty.remote() == RemoteType::Int64 => {
            let t = number_text(v, "DECIMAL")?;
            let body = t.strip_prefix('-').unwrap_or(t);
            if !digits(body) {
                return Err(format!("`{}` is not an integer", clip(t)));
            }
            RemoteValue::Int(t.parse().map_err(|_| format!("`{}` is out of range", clip(t)))?)
        }
        Kind::Decimal { .. } => RemoteValue::Decimal(decimal(number_text(v, "DECIMAL")?)?),
        Kind::Double => {
            let t = number_text(v, "DOUBLE")?;
            let x: f64 = t
                .parse()
                .ok()
                .filter(|x: &f64| x.is_finite())
                .filter(|_| {
                    t.bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
                })
                .ok_or_else(|| format!("`{}` is not a number", clip(t)))?;
            RemoteValue::Double(x)
        }
        Kind::Boolean => match v {
            Json::Bool(b) => RemoteValue::Logical(*b),
            Json::Str(s) if s.eq_ignore_ascii_case("true") => RemoteValue::Logical(true),
            Json::Str(s) if s.eq_ignore_ascii_case("false") => RemoteValue::Logical(false),
            _ => return Err("a BOOLEAN value that is not true or false".into()),
        },
        Kind::Date => {
            let t = v.as_str().ok_or("a DATE value that is not text")?;
            let (year, month, day) = date(t.trim())?;
            RemoteValue::Date { year, month, day }
        }
        Kind::Timestamp => {
            let t = v.as_str().ok_or("a TIMESTAMP value that is not text")?.trim();
            let (d, tm) = t.split_once([' ', 'T']).unwrap_or((t, "00:00:00"));
            let (year, month, day) = date(d)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: time(tm, t)?,
            }
            .finer(ticks_below(tm))
        }
        Kind::Char | Kind::Varchar | Kind::Other(_) => match v {
            Json::Str(s) => RemoteValue::Text(s.clone()),
            Json::Num(n) => RemoteValue::Text(n.clone()),
            Json::Bool(b) => RemoteValue::Text(b.to_string()),
            _ => return Err("a text value that is not text".into()),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn ty(t: &str) -> DataType {
        DataType::parse(&json::parse(t).unwrap()).unwrap()
    }

    #[test]
    fn types_and_values_map() {
        let int = ty(r#"{"type":"DECIMAL","precision":18,"scale":0}"#);
        let dec = ty(r#"{"type":"DECIMAL","precision":36,"scale":2}"#);
        let wide = ty(r#"{"type":"DECIMAL","precision":36,"scale":0}"#);
        assert_eq!(int.remote(), RemoteType::Int64);
        assert_eq!(dec.remote(), RemoteType::Decimal);
        assert_eq!(wide.remote(), RemoteType::Decimal);
        let n = |s: &str| Json::Num(s.into());
        let s = |t: &str| Json::Str(t.into());
        assert_eq!(value(&int, &n("-42"), 100), Ok(RemoteValue::Int(-42)));
        assert_eq!(value(&int, &s("7"), 100), Ok(RemoteValue::Int(7)));
        assert!(value(&int, &n("1.5"), 100).is_err());
        assert!(value(&int, &n("99999999999999999999"), 100).is_err());
        assert_eq!(
            value(&wide, &n("123456789012345678901234567890"), 100),
            Ok(RemoteValue::Decimal("123456789012345678901234567890".into()))
        );
        assert!(value(&dec, &n("1E5"), 100).is_err());
        let dbl = ty(r#"{"type":"DOUBLE"}"#);
        assert_eq!(value(&dbl, &n("1.5E2"), 100), Ok(RemoteValue::Double(150.0)));
        assert!(value(&dbl, &s("NaN"), 100).is_err());
        assert!(value(&dbl, &s("inf"), 100).is_err());
        let ts = ty(r#"{"type":"TIMESTAMP","withLocalTimeZone":true}"#);
        assert_eq!(
            value(&ts, &s("2026-12-13 23:59:58.123456789"), 100),
            Ok(RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 13,
                millis: 86_398_123
            }
            .finer(4567))
        );
        for bad in [
            "2026-02-30 00:00:00",
            "2026-12-13 24:00:00",
            "26-12-13 00:00:00",
            "2026-12-13 1:2:3",
        ] {
            assert!(value(&ts, &s(bad), 100).is_err(), "{bad}");
        }
        let date = ty(r#"{"type":"DATE"}"#);
        assert_eq!(
            value(&date, &s("2000-02-29"), 100),
            Ok(RemoteValue::Date {
                year: 2000,
                month: 2,
                day: 29
            })
        );
        assert!(value(&date, &s("1900-02-29"), 100).is_err());
        let iv = ty(r#"{"type":"INTERVAL DAY TO SECOND","precision":2,"fraction":3}"#);
        assert_eq!(iv.remote(), RemoteType::Text);
        assert_eq!(
            value(&iv, &s("+04 03:02:01.000"), 100),
            Ok(RemoteValue::Text("+04 03:02:01.000".into()))
        );
        let text = ty(r#"{"type":"VARCHAR","size":2000000,"characterSet":"UTF8"}"#);
        assert!(value(&text, &s(&"x".repeat(101)), 100).is_err());
        assert!(!column("T", &text).comparable && column("N", &int).comparable);
        for bad in [
            r#"{"type":"DECIMAL"}"#,
            r#"{"type":"DECIMAL","precision":40,"scale":0}"#,
            r#"{"type":"DECIMAL","precision":5,"scale":6}"#,
            r#"{"precision":5}"#,
        ] {
            assert!(DataType::parse(&json::parse(bad).unwrap()).is_err(), "{bad}");
        }
    }
}

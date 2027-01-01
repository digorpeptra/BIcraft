//! Salesforce's field types as M types, and the JSON values of the REST and Analytics REST APIs
//! as M values.
//!
//! An sObject field's `type` (its describe, Salesforce's REST API reference) and a report
//! column's `dataType` (the Analytics REST API's `detailColumnInfo`) use the same names. Text
//! types (`id`, `reference`, `string`, `picklist`, `multipicklist`, `combobox`, `textarea`,
//! `email`, `phone`, `url`, `encryptedstring`, `html`, `anyType`, and `base64`, whose query value
//! is the URL of the body) are `Text.Type`; `boolean` is `Logical.Type`; `int` and `long` are
//! `Int64.Type`; `double`, `percent` and `currency` are `Number.Type`; `date` is `Date.Type`;
//! `datetime` is `DateTimeZone.Type` at the offset the API writes (`+0000`); `time` is
//! `Time.Type`; the compound `address` and `location` fields are records of their parts. A type
//! the connector does not know is read as text.
//!
//! Role: convert value connector

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::Value;

/// The M type of a Salesforce field type (case ignored).
pub fn remote_type(ty: &str) -> RemoteType {
    match ty.to_ascii_lowercase().as_str() {
        "boolean" => RemoteType::Logical,
        "int" | "long" => RemoteType::Int64,
        "double" | "percent" | "currency" => RemoteType::Double,
        "date" => RemoteType::Date,
        "datetime" => RemoteType::DateTimeZone,
        "time" => RemoteType::Time,
        "address" | "location" => RemoteType::Record,
        _ => RemoteType::Text,
    }
}

/// A column of `ty`. Nothing folds on it but null tests ([`crate`] filters locally), so it is
/// never `comparable`.
pub fn column(name: &str, ty: &str) -> RemoteColumn {
    RemoteColumn {
        name: name.to_string(),
        ty: remote_type(ty),
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// Deepest nesting of a JSON value turned into text or a record.
const MAX_DEPTH: usize = 16;

/// A JSON value as text: a string as itself, anything else as its JSON.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `v` as an M value of type `ty`, or why it cannot be.
pub fn value(v: &Value, ty: RemoteType) -> Result<RemoteValue, String> {
    value_at(v, ty, 0)
}

fn value_at(v: &Value, ty: RemoteType, depth: usize) -> Result<RemoteValue, String> {
    if v.is_null() {
        return Ok(RemoteValue::Null);
    }
    let bad = || format!("`{}` is not a {}", clip(&text(v)), name(ty));
    Ok(match ty {
        RemoteType::Logical => match v {
            Value::Bool(b) => RemoteValue::Logical(*b),
            Value::String(s) if s.eq_ignore_ascii_case("true") => RemoteValue::Logical(true),
            Value::String(s) if s.eq_ignore_ascii_case("false") => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int64 => match v {
            Value::Number(n) => match n.as_i64() {
                Some(i) => RemoteValue::Int(i),
                None => match n.as_f64() {
                    Some(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => RemoteValue::Int(f as i64),
                    _ => return Err(bad()),
                },
            },
            Value::String(s) => RemoteValue::Int(s.trim().parse().map_err(|_| bad())?),
            _ => return Err(bad()),
        },
        RemoteType::Double => match v {
            Value::Number(n) => RemoteValue::Double(n.as_f64().ok_or_else(bad)?),
            Value::String(s) => match s.trim().parse::<f64>() {
                Ok(f) if f.is_finite() => RemoteValue::Double(f),
                _ => return Err(bad()),
            },
            // a report's currency cell: `{"amount": 12.5, "currency": "USD"}`
            Value::Object(o) if o.contains_key("amount") => {
                value_at(o.get("amount").unwrap_or(&Value::Null), ty, depth)?
            }
            _ => return Err(bad()),
        },
        RemoteType::Date => {
            let (year, month, day) = v.as_str().and_then(date).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::DateTimeZone => v.as_str().and_then(datetime).ok_or_else(bad)?,
        RemoteType::Time => {
            let s = v.as_str().ok_or_else(bad)?;
            let s = s.strip_suffix('Z').unwrap_or(s);
            RemoteValue::Time {
                millis: time(s).ok_or_else(bad)?,
            }
            .finer(ticks_below(s))
        }
        RemoteType::Record => match v {
            Value::Object(o) if depth < MAX_DEPTH => {
                let mut fields = Vec::with_capacity(o.len());
                for (k, x) in o {
                    let part = match x {
                        Value::Bool(b) => RemoteValue::Logical(*b),
                        Value::Number(n) => n.as_f64().map_or(RemoteValue::Null, RemoteValue::Double),
                        Value::Null => RemoteValue::Null,
                        Value::Object(_) => value_at(x, RemoteType::Record, depth + 1)?,
                        other => RemoteValue::Text(text(other)),
                    };
                    fields.push((k.clone(), part));
                }
                RemoteValue::Record(fields)
            }
            _ => return Err(bad()),
        },
        _ => RemoteValue::Text(text(v)),
    })
}

fn name(ty: RemoteType) -> &'static str {
    match ty {
        RemoteType::Logical => "logical",
        RemoteType::Int64 => "whole number",
        RemoteType::Double => "number",
        RemoteType::Date => "date (YYYY-MM-DD)",
        RemoteType::DateTimeZone => "date and time",
        RemoteType::Time => "time",
        RemoteType::Record => "compound value",
        _ => "value",
    }
}

fn clip(s: &str) -> String {
    s.chars().take(80).collect()
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD`, a real day of years 0001 to 9999.
pub fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let d: u8 = num(it.next()?, 2)?;
    if it.next().is_some()
        || y == 0
        || !(1..=12).contains(&m)
        || d == 0
        || i64::from(d) > bicraft_locale::calendar::days_in_month(i64::from(y), i64::from(m))
    {
        return None;
    }
    Some((y, m, d))
}

/// `hh:mm:ss[.f…]` as milliseconds since midnight (fractions past milliseconds truncated).
pub fn time(s: &str) -> Option<u32> {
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

/// `YYYY-MM-DDThh:mm:ss[.fff]` then `Z`, `±hhmm` or `±hh:mm` (the REST API writes `+0000`).
pub fn datetime(s: &str) -> Option<RemoteValue> {
    let (d, rest) = s.split_once('T')?;
    let (year, month, day) = date(d)?;
    let (clock, offset_minutes) = if let Some(c) = rest.strip_suffix('Z') {
        (c, 0i16)
    } else {
        let at = rest.rfind(['+', '-'])?;
        let (c, off) = rest.split_at(at);
        let sign: i16 = if off.starts_with('-') { -1 } else { 1 };
        let digits: String = off.get(1..)?.chars().filter(|c| *c != ':').collect();
        let h: i16 = num(digits.get(..2)?, 2)?;
        let m: i16 = num(digits.get(2..)?, 2)?;
        if h > 18 || m > 59 {
            return None;
        }
        (c, sign * (h * 60 + m))
    };
    let whole = RemoteValue::DateTimeZone {
        year,
        month,
        day,
        millis: time(clock)?,
        offset_minutes,
    };
    Some(whole.finer(ticks_below(clock)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn types_and_values_follow_the_api() {
        assert_eq!(remote_type("Currency"), RemoteType::Double);
        assert_eq!(remote_type("reference"), RemoteType::Text);
        assert_eq!(remote_type("address"), RemoteType::Record);
        let v = |x: Value, t| value(&x, t);
        assert_eq!(
            v(json!("2024-02-29T23:59:59.250+0000"), RemoteType::DateTimeZone),
            Ok(RemoteValue::DateTimeZone {
                year: 2024,
                month: 2,
                day: 29,
                millis: 86_399_250,
                offset_minutes: 0
            })
        );
        assert_eq!(
            v(
                json!("2024-01-01T00:00:00.0001234-05:30"),
                RemoteType::DateTimeZone
            ),
            Ok(RemoteValue::DateTimeZone {
                year: 2024,
                month: 1,
                day: 1,
                millis: 0,
                offset_minutes: -330
            }
            .finer(1234))
        );
        assert!(v(json!("2023-02-29"), RemoteType::Date).is_err());
        assert_eq!(
            v(json!("10:20:30.5001Z"), RemoteType::Time),
            Ok(RemoteValue::Time { millis: 37_230_500 }.finer(1000))
        );
        assert_eq!(
            v(json!({"amount": 12.5, "currency": "USD"}), RemoteType::Double),
            Ok(RemoteValue::Double(12.5))
        );
        assert_eq!(v(json!(7.0), RemoteType::Int64), Ok(RemoteValue::Int(7)));
        assert!(v(json!(1e300), RemoteType::Int64).is_err());
        assert!(v(json!("x"), RemoteType::Logical).is_err());
        assert_eq!(v(json!(3), RemoteType::Text), Ok(RemoteValue::Text("3".into())));
        assert_eq!(
            v(json!({"latitude": 1.5, "city": "Lyon"}), RemoteType::Record),
            Ok(RemoteValue::Record(vec![
                ("latitude".into(), RemoteValue::Double(1.5)),
                ("city".into(), RemoteValue::Text("Lyon".into())),
            ]))
        );
    }
}

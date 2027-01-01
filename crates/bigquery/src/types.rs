//! BigQuery's table schemas → the M types the connector gives a column, and the cells of the
//! REST API's rows (`{"f": [{"v": …}, …]}`) → [`RemoteValue`]s.
//!
//! The rules (Google's BigQuery REST reference, `TableFieldSchema` and `TableRow`, and the
//! GoogleSQL data types; docs/formats/bigquery.md): every scalar arrives as JSON text.
//! `STRING` text (compared as M compares, unless the column has a collation); `BYTES` binary
//! (the text is base64); `INTEGER`/`INT64` 64-bit whole numbers; `FLOAT`/`FLOAT64` doubles
//! (`NaN`, `Infinity`, `-Infinity` spelled out); `NUMERIC` exact decimals, `BIGNUMERIC` decimals
//! that SQL does not compare as M does (76 digits); `BOOLEAN`/`BOOL` logicals; `DATE` dates;
//! `DATETIME` date-times (`2026-01-05T10:20:30.123456`); `TIME` times; `TIMESTAMP` date-times in
//! UTC (offset 0), whose text is the seconds since 1970 as a decimal, possibly with an exponent
//! (`1.7000000001E9`); `GEOGRAPHY` (WKT), `JSON`, `INTERVAL` and `RANGE` their text; a `RECORD`
//! (`STRUCT`) or a `REPEATED` field (`ARRAY`) the JSON text of its value (a record an object by
//! field name, an array an array), as Learn says Desktop loads nested fields. Fractions of a
//! second past the millisecond are truncated.
//!
//! Role: parse value type

use base64::Engine as _;
use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue, ticks_below};
use serde_json::Value;

/// Deepest nesting of `RECORD` fields read (BigQuery allows 15 levels).
pub const MAX_DEPTH: usize = 16;
/// Most fields of a schema, nested ones included.
pub const MAX_FIELDS: usize = 100_000;

/// A field of a table's or an answer's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// The type name in capitals (`STRING`, `INTEGER`, `RECORD`, …).
    pub ty: String,
    /// Mode `REPEATED`: an array of `ty`.
    pub repeated: bool,
    /// A `RECORD`'s fields.
    pub fields: Vec<Field>,
    /// A `STRING` column's collation (`und:ci`), when it has one.
    pub collation: Option<String>,
}

/// The fields of a schema object (`{"fields": [...]}`).
pub fn fields(schema: &Value) -> Result<Vec<Field>, String> {
    let mut count = 0usize;
    list(schema.get("fields").unwrap_or(&Value::Null), 0, &mut count)
}

fn list(v: &Value, depth: usize, count: &mut usize) -> Result<Vec<Field>, String> {
    let arr = match v {
        Value::Null => return Ok(Vec::new()),
        Value::Array(a) => a,
        _ => return Err("a schema's fields are not a list".into()),
    };
    if depth > MAX_DEPTH {
        return Err(format!("a schema nests records deeper than {MAX_DEPTH} levels"));
    }
    let mut out = Vec::with_capacity(arr.len().min(1024));
    for f in arr {
        *count = count.saturating_add(1);
        if *count > MAX_FIELDS {
            return Err(format!("a schema has more than {MAX_FIELDS} fields"));
        }
        let name = f
            .get("name")
            .and_then(Value::as_str)
            .ok_or("a schema field has no name")?
            .to_string();
        let ty = f
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("STRING")
            .to_ascii_uppercase();
        let repeated = f
            .get("mode")
            .and_then(Value::as_str)
            .is_some_and(|m| m.eq_ignore_ascii_case("REPEATED"));
        let fields = list(f.get("fields").unwrap_or(&Value::Null), depth + 1, count)?;
        let collation = f
            .get("collation")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        out.push(Field {
            name,
            ty,
            repeated,
            fields,
            collation,
        });
    }
    Ok(out)
}

/// The M type of a field, and whether SQL compares its values exactly as M does.
pub fn column(f: &Field) -> RemoteColumn {
    let (ty, comparable) = if f.repeated {
        (RemoteType::Text, false)
    } else {
        match f.ty.as_str() {
            // a collation (`und:ci`) compares otherwise than M
            "STRING" => (RemoteType::Text, f.collation.is_none()),
            "BYTES" => (RemoteType::Binary, false),
            "INTEGER" | "INT64" => (RemoteType::Int64, true),
            "FLOAT" | "FLOAT64" => (RemoteType::Double, true),
            "NUMERIC" | "DECIMAL" => (RemoteType::Decimal, true),
            // 76 digits: beyond M's decimals
            "BIGNUMERIC" | "BIGDECIMAL" => (RemoteType::Decimal, false),
            "BOOLEAN" | "BOOL" => (RemoteType::Logical, true),
            "DATE" => (RemoteType::Date, true),
            // a filter's constant is a date, which M never compares with a date-time
            "DATETIME" => (RemoteType::DateTime, false),
            "TIME" => (RemoteType::Time, false),
            "TIMESTAMP" => (RemoteType::DateTimeZone, false),
            _ => (RemoteType::Text, false),
        }
    };
    RemoteColumn {
        name: f.name.clone(),
        ty,
        comparable,
        padded_text: false,
        binary_collation: None,
    }
}

/// A top-level cell of a row (`v` of `{"v": …}`) of field `f`, of type `ty`.
pub fn value(cell: &Value, f: &Field, ty: RemoteType) -> Result<RemoteValue, String> {
    if cell.is_null() {
        return Ok(RemoteValue::Null);
    }
    if f.repeated || matches!(f.ty.as_str(), "RECORD" | "STRUCT") {
        return Ok(RemoteValue::Text(nested(cell, f, f.repeated, 0)?.to_string()));
    }
    let Value::String(t) = cell else {
        return Err(format!("a {} value is not text", f.ty));
    };
    let t = t.as_str();
    let bad = || {
        format!(
            "unexpected {} value `{}`",
            f.ty,
            bicraft_data::remote_sql::short(t)
        )
    };
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(t.to_string())
        }
        RemoteType::Binary => RemoteValue::Binary(
            base64::engine::general_purpose::STANDARD
                .decode(t)
                .map_err(|_| bad())?,
        ),
        RemoteType::Logical => match t {
            "true" | "TRUE" | "True" => RemoteValue::Logical(true),
            "false" | "FALSE" | "False" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            RemoteValue::Int(t.parse::<i64>().map_err(|_| bad())?)
        }
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(float(t).ok_or_else(bad)?),
        RemoteType::Decimal => RemoteValue::Decimal(plain_decimal(t).ok_or_else(bad)?),
        RemoteType::Date => {
            let (year, month, day) = date(t).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::DateTime => {
            let (d, clock) = t.split_once(['T', ' ']).ok_or_else(bad)?;
            let (year, month, day) = date(d).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: time(clock).ok_or_else(bad)?,
            }
            .finer(ticks_below(clock))
        }
        RemoteType::Time => RemoteValue::Time {
            millis: time(t).ok_or_else(bad)?,
        }
        .finer(ticks_below(t)),
        RemoteType::DateTimeZone => timestamp(t).ok_or_else(bad)?,
    })
}

/// A nested cell as plain JSON: a record an object by field name, an array an array (the
/// cell's `{"v": …}` wrappers removed), numbers and logicals as JSON numbers and logicals where
/// they are exact, every other scalar its text.
fn nested(cell: &Value, f: &Field, repeated: bool, depth: usize) -> Result<Value, String> {
    if depth > MAX_DEPTH {
        return Err("a value nests deeper than its schema allows".into());
    }
    if cell.is_null() {
        return Ok(Value::Null);
    }
    if repeated {
        let Value::Array(items) = cell else {
            return Err(format!("the array `{}` is not a list", f.name));
        };
        return items
            .iter()
            .map(|i| nested(i.get("v").unwrap_or(&Value::Null), f, false, depth + 1))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array);
    }
    if matches!(f.ty.as_str(), "RECORD" | "STRUCT") {
        let Some(Value::Array(cells)) = cell.get("f") else {
            return Err(format!("the record `{}` has no fields", f.name));
        };
        if cells.len() != f.fields.len() {
            return Err(format!("the record `{}` has the wrong number of fields", f.name));
        }
        let mut out = serde_json::Map::new();
        for (c, sub) in cells.iter().zip(&f.fields) {
            let v = nested(c.get("v").unwrap_or(&Value::Null), sub, sub.repeated, depth + 1)?;
            out.insert(sub.name.clone(), v);
        }
        return Ok(Value::Object(out));
    }
    let Value::String(t) = cell else {
        return Err(format!("a {} value is not text", f.ty));
    };
    Ok(match f.ty.as_str() {
        "INTEGER" | "INT64" => t
            .parse::<i64>()
            .map_or_else(|_| Value::String(t.clone()), Value::from),
        "FLOAT" | "FLOAT64" => t
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::String(t.clone()), Value::Number),
        "BOOLEAN" | "BOOL" => match t.as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(t.clone()),
        },
        "JSON" => serde_json::from_str(t).unwrap_or_else(|_| Value::String(t.clone())),
        _ => Value::String(t.clone()),
    })
}

/// A FLOAT64 as the API writes it.
fn float(t: &str) -> Option<f64> {
    match t {
        "NaN" => Some(f64::NAN),
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        s => s.parse::<f64>().ok().filter(|x| x.is_finite()),
    }
}

/// Largest exponent of a decimal read.
const MAX_EXPONENT: i64 = 100;

/// A decimal text (`-12.5`, `1.25E-3`, `.5`) as plain text without an exponent (`-0.00125`),
/// exactly; `None` for anything else.
pub fn plain_decimal(t: &str) -> Option<String> {
    if t.is_empty() || t.len() > 200 {
        return None;
    }
    let (neg, rest) = match t.as_bytes().first()? {
        b'-' => (true, t.get(1..)?),
        b'+' => (false, t.get(1..)?),
        _ => (false, t),
    };
    let (mantissa, exp) = match rest.split_once(['e', 'E']) {
        Some((m, e)) => {
            let e: i64 = e.parse().ok()?;
            if e.abs() > MAX_EXPONENT {
                return None;
            }
            (m, e)
        }
        None => (rest, 0),
    };
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if (int.is_empty() && frac.is_empty())
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{int}{frac}");
    // the position of the point among `digits`
    let point = i64::try_from(int.len()).ok()?.checked_add(exp)?;
    let len = i64::try_from(digits.len()).ok()?;
    let (whole, fraction) = if point <= 0 {
        let zeros = usize::try_from(-point).ok()?;
        ("0".to_string(), format!("{}{digits}", "0".repeat(zeros)))
    } else if point >= len {
        let zeros = usize::try_from(point - len).ok()?;
        (format!("{digits}{}", "0".repeat(zeros)), String::new())
    } else {
        let p = usize::try_from(point).ok()?;
        (digits.get(..p)?.to_string(), digits.get(p..)?.to_string())
    };
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    let fraction = fraction.trim_end_matches('0');
    let sign = if neg && (whole != "0" || !fraction.is_empty()) {
        "-"
    } else {
        ""
    };
    Some(if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    })
}

/// A TIMESTAMP's text, the microseconds since 1970-01-01 00:00:00 UTC (`useInt64Timestamp`), or its seconds written with a
/// point or an exponent, as a date-time at offset 0 (exact to the tick of 100 ns, truncated toward the past).
fn timestamp(t: &str) -> Option<RemoteValue> {
    let micros = t
        .strip_prefix('-')
        .unwrap_or(t)
        .bytes()
        .all(|b| b.is_ascii_digit());
    let plain = plain_decimal(&if micros { format!("{t}E-6") } else { t.to_string() })?;
    let (neg, digits) = match plain.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, plain.as_str()),
    };
    let (secs, frac) = digits.split_once('.').unwrap_or((digits, ""));
    // GoogleSQL's timestamps span years 1 to 9999: about 2.6e11 seconds either way
    if secs.len() > 12 {
        return None;
    }
    let secs: i64 = secs.parse().ok()?;
    let part: i64 = format!("{frac:0<7}").get(..7)?.parse().ok()?;
    let exact = frac.len() <= 7;
    let mut total = secs.checked_mul(10_000_000)?.checked_add(part)?;
    if neg {
        total = -total;
        // a fraction past the tick moves a negative instant further back
        if !exact {
            total = total.checked_sub(1)?;
        }
    }
    let below = u16::try_from(total.rem_euclid(10_000)).ok()?;
    let total = total.div_euclid(10_000);
    let day = total.div_euclid(86_400_000);
    let millis = u32::try_from(total.rem_euclid(86_400_000)).ok()?;
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(day);
    let whole = RemoteValue::DateTimeZone {
        year: i32::try_from(y).ok()?,
        month: u8::try_from(m).ok()?,
        day: u8::try_from(d).ok()?,
        millis,
        offset_minutes: 0,
    };
    Some(whole.finer(below))
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD` (years 0001 to 9999).
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let d: u8 = num(it.next()?, 2)?;
    if it.next().is_some() || y == 0 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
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

    fn field(ty: &str) -> Field {
        Field {
            name: "c".into(),
            ty: ty.into(),
            repeated: false,
            fields: Vec::new(),
            collation: None,
        }
    }

    #[test]
    fn schemas_map_to_m_types() {
        let fs = fields(&json!({"fields": [
            {"name": "s", "type": "STRING"},
            {"name": "ci", "type": "STRING", "collation": "und:ci"},
            {"name": "i", "type": "INTEGER", "mode": "NULLABLE"},
            {"name": "n", "type": "NUMERIC"},
            {"name": "b", "type": "BIGNUMERIC"},
            {"name": "ts", "type": "TIMESTAMP"},
            {"name": "tags", "type": "STRING", "mode": "REPEATED"},
            {"name": "r", "type": "RECORD", "fields": [{"name": "x", "type": "INT64"}]},
            {"name": "g", "type": "GEOGRAPHY"}
        ]}))
        .unwrap();
        let ty: Vec<(RemoteType, bool)> = fs
            .iter()
            .map(|f| {
                let c = column(f);
                (c.ty, c.comparable)
            })
            .collect();
        assert_eq!(
            ty,
            vec![
                (RemoteType::Text, true),
                (RemoteType::Text, false),
                (RemoteType::Int64, true),
                (RemoteType::Decimal, true),
                (RemoteType::Decimal, false),
                (RemoteType::DateTimeZone, false),
                (RemoteType::Text, false),
                (RemoteType::Text, false),
                (RemoteType::Text, false),
            ]
        );
        // a schema nested past the bound is refused, not followed
        let mut deep = json!({"name": "x", "type": "INT64"});
        for _ in 0..40 {
            deep = json!({"name": "r", "type": "RECORD", "fields": [deep]});
        }
        assert!(fields(&json!({"fields": [deep]})).is_err());
        assert!(fields(&json!({"fields": [{"type": "INT64"}]})).is_err());
    }

    #[test]
    fn values_follow_the_rest_encodings() {
        let v = |cell: Value, ty: &str| {
            let f = field(ty);
            let c = column(&f);
            value(&cell, &f, c.ty)
        };
        assert_eq!(
            v(json!("-9223372036854775808"), "INT64").unwrap(),
            RemoteValue::Int(i64::MIN)
        );
        assert_eq!(
            v(json!("12.340000000"), "NUMERIC").unwrap(),
            RemoteValue::Decimal("12.34".into())
        );
        assert_eq!(v(json!("true"), "BOOL").unwrap(), RemoteValue::Logical(true));
        assert!(matches!(v(json!("NaN"), "FLOAT64").unwrap(), RemoteValue::Double(d) if d.is_nan()));
        assert_eq!(
            v(json!("-Infinity"), "FLOAT").unwrap(),
            RemoteValue::Double(f64::NEG_INFINITY)
        );
        assert_eq!(
            v(json!("AQID"), "BYTES").unwrap(),
            RemoteValue::Binary(vec![1, 2, 3])
        );
        assert_eq!(
            v(json!("2026-01-05T10:20:30.123456"), "DATETIME").unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_123
            }
            .finer(4560)
        );
        // 2023-11-14 22:13:20.125 UTC, in both of the API's spellings
        let ts = RemoteValue::DateTimeZone {
            year: 2023,
            month: 11,
            day: 14,
            millis: 80_000_125,
            offset_minutes: 0,
        };
        assert_eq!(v(json!("1700000000.125"), "TIMESTAMP").unwrap(), ts);
        assert_eq!(v(json!("1.700000000125E9"), "TIMESTAMP").unwrap(), ts);
        assert_eq!(
            v(json!("-0.0005"), "TIMESTAMP").unwrap(),
            RemoteValue::DateTimeZone {
                year: 1969,
                month: 12,
                day: 31,
                millis: 86_399_999,
                offset_minutes: 0
            }
            .finer(5000)
        );
        assert_eq!(v(Value::Null, "STRING").unwrap(), RemoteValue::Null);
        let r = Field {
            name: "r".into(),
            ty: "RECORD".into(),
            repeated: true,
            fields: vec![
                field("INT64"),
                Field {
                    name: "d".into(),
                    ..field("JSON")
                },
            ],
            collation: None,
        };
        let cell =
            json!([{"v": {"f": [{"v": "7"}, {"v": "{\"a\":1}"}]}}, {"v": {"f": [{"v": null}, {"v": null}]}}]);
        assert_eq!(
            value(&cell, &r, RemoteType::Text).unwrap(),
            RemoteValue::Text(r#"[{"c":7,"d":{"a":1}},{"c":null,"d":null}]"#.into())
        );
        for (bad, ty) in [
            (json!("1e3"), "INT64"),
            (json!("2026-13-01"), "DATE"),
            (json!("0000-01-01"), "DATE"),
            (json!("1.2.3"), "NUMERIC"),
            (json!("1e999"), "NUMERIC"),
            (json!("yes"), "BOOL"),
            (json!("24:00:00"), "TIME"),
            (json!("!!"), "BYTES"),
            (json!("1e400"), "TIMESTAMP"),
            (json!(7), "INT64"),
        ] {
            assert!(v(bad.clone(), ty).is_err(), "{bad} {ty}");
        }
        assert_eq!(plain_decimal("-1.25E-3").as_deref(), Some("-0.00125"));
        assert_eq!(plain_decimal("1.5e2").as_deref(), Some("150"));
        assert_eq!(plain_decimal("-0.000").as_deref(), Some("0"));
        assert_eq!(plain_decimal(".5").as_deref(), Some("0.5"));
        assert!(plain_decimal(".").is_none() && plain_decimal("-").is_none());
    }

    /// A moment comes as whole microseconds, which a double of seconds does not hold in far years.
    #[test]
    fn the_last_moment_is_itself() {
        let last = RemoteValue::DateTimeZone {
            year: 9999,
            month: 12,
            day: 31,
            millis: 86_399_999,
            offset_minutes: 0,
        };
        assert_eq!(timestamp("253402300799999999"), Some(last.finer(9990)));
    }
}

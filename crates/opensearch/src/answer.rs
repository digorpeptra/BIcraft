//! The SQL answers of the two dialects (crate root, [`Dialect`]). OpenSearch's SQL plugin answers
//! in its JDBC format (OpenSearch documentation, *SQL and PPL API* and *Response formats*): a
//! first page `{"schema": [{"name", "type"}], "datarows": [[…]], "total", "size", "status",
//! "cursor"?}`, later pages `{"datarows", "cursor"?}`. Elasticsearch's SQL API answers in its JSON
//! format (Elastic documentation, *Response data formats* and *Paginating through a large
//! response*): a first page `{"columns": [{"name", "type"}], "rows": [[…]], "cursor"?}`, later
//! pages `{"rows", "cursor"?}`. In both, only the first page has the columns and the last page
//! has no cursor. Error answers are `{"error": {"type", "reason", "details"?, "root_cause"?},
//! "status"}`.
//!
//! The type names map to M types ([`remote_type`]); a type BIcraft does not map (`object`,
//! `nested`, `geo_point`, `binary`, …) keeps its name, and reading a value of it is refused by
//! that name. Every input is bounded: columns, rows of a page, the cursor's length, the texts of
//! names and types; anything else is an error, never a panic.
//!
//! Role: read response

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, RemoteColumn, RemoteType, RemoteValue, ticks_below,
};
use serde_json::Value;

use crate::Dialect;

/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 10_000;
/// Longest cursor accepted (bytes).
pub const MAX_CURSOR: usize = 64 << 10;
/// Longest column name or type name accepted (characters).
const MAX_NAME: usize = 4096;

pub(crate) fn protocol(d: Dialect, message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(d.product(), message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub(crate) fn stopped(d: Dialect, message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(d.product(), message)
}

/// One page of an answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// The columns' names and type names (first page only).
    pub schema: Option<Vec<(String, String)>>,
    /// The rows, one JSON value per column.
    pub rows: Vec<Vec<Value>>,
    /// The cursor of the next page; none on the last page.
    pub cursor: Option<String>,
}

/// An error answer's text: its type, reason and details, as given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErrorAnswer {
    pub kind: String,
    pub reason: String,
    pub details: String,
}

fn short(t: &str) -> String {
    t.chars().take(300).collect()
}

/// Reads one page of OpenSearch's JDBC format, at most `max_rows` rows.
pub fn read_page(bytes: &[u8], max_rows: usize) -> Result<Page, ConnectError> {
    read_page_of(Dialect::OpenSearch, bytes, max_rows)
}

/// Reads one page of `d`'s answer format, at most `max_rows` rows.
pub fn read_page_of(d: Dialect, bytes: &[u8], max_rows: usize) -> Result<Page, ConnectError> {
    let (columns_key, rows_key) = match d {
        Dialect::OpenSearch => ("schema", "datarows"),
        Dialect::Elasticsearch => ("columns", "rows"),
    };
    let v: Value =
        serde_json::from_slice(bytes).map_err(|e| protocol(d, format!("the answer is not JSON: {e}")))?;
    let Value::Object(o) = v else {
        return Err(protocol(d, "the answer is not a JSON object"));
    };
    if let Some(e) = o.get("error") {
        let e = error_of(e);
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{}: {}", d.product(), e.text()),
        ));
    }
    let schema = match o.get(columns_key) {
        None | Some(Value::Null) => None,
        Some(Value::Array(cols)) => {
            if cols.len() > MAX_COLUMNS {
                return Err(stopped(
                    d,
                    format!("the answer has more than {MAX_COLUMNS} columns"),
                ));
            }
            let mut out = Vec::with_capacity(cols.len());
            for c in cols {
                let text = |k: &str| match c.get(k) {
                    Some(Value::String(s)) if s.chars().count() <= MAX_NAME => Some(s.clone()),
                    _ => None,
                };
                let name = text("alias")
                    .filter(|a| !a.is_empty())
                    .or_else(|| text("name"))
                    .ok_or_else(|| protocol(d, format!("a column of {columns_key} has no name")))?;
                let ty = text("type")
                    .ok_or_else(|| protocol(d, format!("the column `{}` has no type", short(&name))))?;
                out.push((name, ty));
            }
            Some(out)
        }
        Some(_) => return Err(protocol(d, format!("{columns_key} is not a list"))),
    };
    let rows = match o.get(rows_key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(rows)) => {
            if rows.len() > max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{}: a page has more than {max_rows} rows", d.product()),
                ));
            }
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                match r {
                    Value::Array(cells) if cells.len() <= MAX_COLUMNS => out.push(cells.clone()),
                    _ => {
                        return Err(protocol(
                            d,
                            format!("a row of {rows_key} is not a list of values"),
                        ));
                    }
                }
            }
            out
        }
        Some(_) => return Err(protocol(d, format!("{rows_key} is not a list"))),
    };
    let cursor = match o.get("cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(c)) if c.is_empty() => None,
        Some(Value::String(c)) if c.len() <= MAX_CURSOR && c.bytes().all(|b| b.is_ascii_graphic()) => {
            Some(c.clone())
        }
        Some(_) => return Err(protocol(d, "the cursor is not a short text")),
    };
    Ok(Page { schema, rows, cursor })
}

impl ErrorAnswer {
    /// `type: reason: details`, the parts that are given.
    pub fn text(&self) -> String {
        [&self.kind, &self.reason, &self.details]
            .iter()
            .filter(|t| !t.is_empty())
            .map(|t| short(t))
            .collect::<Vec<_>>()
            .join(": ")
    }
}

fn error_of(e: &Value) -> ErrorAnswer {
    let text = |k: &str| match e.get(k) {
        Some(Value::String(s)) => short(s),
        _ => String::new(),
    };
    match e {
        Value::String(s) => ErrorAnswer {
            reason: short(s),
            ..ErrorAnswer::default()
        },
        _ => ErrorAnswer {
            kind: text("type"),
            reason: text("reason"),
            details: text("details"),
        },
    }
}

/// The error of an error answer's body (`{"error": …}`, or AWS's `{"message": …}`); `None` when
/// the body is neither.
pub fn read_error(bytes: &[u8]) -> Option<ErrorAnswer> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    if let Some(e) = v.get("error") {
        return Some(error_of(e));
    }
    match v.get("message").or_else(|| v.get("Message")) {
        Some(Value::String(m)) => Some(ErrorAnswer {
            reason: short(m),
            ..ErrorAnswer::default()
        }),
        _ => None,
    }
}

/// The M type of a JDBC type name (case ignored), `None` for a type BIcraft does not read.
/// An index's `date` field is a timestamp in the SQL plugin (*Data types*), so `date` is a date
/// and time too.
pub fn remote_type(os_type: &str) -> Option<RemoteType> {
    Some(match os_type.trim().to_ascii_lowercase().as_str() {
        "text" | "keyword" | "string" | "varchar" | "char" | "ip" => RemoteType::Text,
        "long" | "bigint" => RemoteType::Int64,
        "integer" | "int" => RemoteType::Int32,
        "short" | "smallint" => RemoteType::Int16,
        "byte" | "tinyint" => RemoteType::Int8,
        "double" | "scaled_float" => RemoteType::Double,
        "float" | "half_float" | "real" => RemoteType::Single,
        "boolean" => RemoteType::Logical,
        "date" | "timestamp" | "datetime" | "date_nanos" => RemoteType::DateTime,
        "time" => RemoteType::Time,
        _ => return None,
    })
}

/// A column of `os_type` (comparable: false, so no comparison folds into the SQL). One of a type
/// BIcraft does not read ([`unread`]) is `any`, a `binary` field `binary`: both are listed, and a
/// query that leaves them out runs.
pub fn column(name: &str, os_type: &str) -> RemoteColumn {
    RemoteColumn {
        name: name.to_string(),
        ty: remote_type(os_type).unwrap_or(if os_type.trim().eq_ignore_ascii_case("binary") {
            RemoteType::Binary
        } else {
            RemoteType::Any
        }),
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// Whether BIcraft does not read the values of a column of [`column`].
pub fn unread(c: &RemoteColumn) -> bool {
    matches!(c.ty, RemoteType::Any | RemoteType::Binary)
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

/// `hh:mm[:ss[.f…]]` as milliseconds since midnight (fractions past milliseconds truncated).
fn time(s: &str) -> Option<u32> {
    let (clock, frac) = match s.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
        Some(_) => return None,
        None => (s, ""),
    };
    let mut it = clock.split(':');
    let h: u32 = num(it.next()?, 2)?;
    let m: u32 = num(it.next()?, 2)?;
    let sec: u32 = match it.next() {
        Some(x) => num(x, 2)?,
        None => 0,
    };
    if it.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// `YYYY-MM-DD`, `YYYY-MM-DD hh:mm:ss[.f…]` or the same with `T` and a trailing `Z`.
fn date_time(s: &str) -> Option<(i32, u8, u8, u32)> {
    let s = s.strip_suffix('Z').unwrap_or(s);
    let (d, clock) = match s.split_once([' ', 'T']) {
        Some((d, c)) => (d, Some(c)),
        None => (s, None),
    };
    let (y, m, day) = date(d)?;
    let millis = match clock {
        Some(c) => time(c)?,
        None => 0,
    };
    Some((y, m, day, millis))
}

/// The M value of one JSON cell of a column of type `ty`, `os_type` its JDBC type name.
pub fn value(ty: RemoteType, os_type: &str, v: &Value) -> Result<RemoteValue, String> {
    if v.is_null() {
        return Ok(RemoteValue::Null);
    }
    let bad = || format!("unexpected {} value `{}`", short(os_type), short(&v.to_string()));
    Ok(match ty {
        RemoteType::Text => match v {
            Value::String(s) => RemoteValue::Text(s.clone()),
            // a multi-valued or other field: its JSON text
            other => RemoteValue::Text(other.to_string()),
        },
        RemoteType::Logical => match v {
            Value::Bool(b) => RemoteValue::Logical(*b),
            Value::String(s) if s.eq_ignore_ascii_case("true") => RemoteValue::Logical(true),
            Value::String(s) if s.eq_ignore_ascii_case("false") => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
            let n = match v {
                Value::Number(n) => n.as_i64(),
                Value::String(s) => s.trim().parse::<i64>().ok(),
                _ => None,
            };
            RemoteValue::Int(n.ok_or_else(bad)?)
        }
        RemoteType::Single | RemoteType::Double => {
            let x = match v {
                Value::Number(n) => n.as_f64(),
                Value::String(s) => match s.trim() {
                    "NaN" => Some(f64::NAN),
                    "Infinity" => Some(f64::INFINITY),
                    "-Infinity" => Some(f64::NEG_INFINITY),
                    t => t.parse::<f64>().ok().filter(|x| x.is_finite()),
                },
                _ => None,
            };
            RemoteValue::Double(x.ok_or_else(bad)?)
        }
        RemoteType::DateTime => {
            let (year, month, day, millis) = v.as_str().and_then(date_time).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            }
            .finer(ticks_below(v.as_str().unwrap_or_default()))
        }
        RemoteType::Time => RemoteValue::Time {
            millis: v.as_str().and_then(time).ok_or_else(bad)?,
        }
        .finer(ticks_below(v.as_str().unwrap_or_default())),
        _ => {
            return Err(format!(
                "the type `{}` is not read by BIcraft (remove the column before loading)",
                short(os_type)
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_binary_field_is_typed_so_that_a_load_leaves_it_out() {
        let c = column("photo", "binary");
        assert_eq!(c.ty, RemoteType::Binary);
        assert!(unread(&c) && !unread(&column("n", "long")));
    }

    #[test]
    fn pages_and_errors() {
        let p = read_page(
            br#"{"schema":[{"name":"a","type":"keyword"},{"name":"b","alias":"B","type":"long"}],
                "datarows":[["x",1],[null,2]],"total":2,"size":2,"status":200,"cursor":"c1"}"#,
            10,
        )
        .unwrap();
        assert_eq!(
            p.schema.unwrap(),
            [("a".into(), "keyword".into()), ("B".into(), "long".into())]
        );
        assert_eq!((p.rows.len(), p.cursor.as_deref()), (2, Some("c1")));
        let p = read_page(br#"{"datarows":[[1]]}"#, 10).unwrap();
        assert!(p.schema.is_none() && p.cursor.is_none());
        let e = read_page(
            br#"{"error":{"reason":"Invalid SQL query","details":"no such index [x]","type":"IndexNotFoundException"},"status":404}"#,
            10,
        )
        .unwrap_err();
        assert!(e.message.contains("no such index [x]"), "{}", e.message);
        assert!(read_page(br#"{"datarows":[[1],[2]]}"#, 1).is_err());
        for bad in [
            &b"[]"[..],
            b"{",
            br#"{"datarows":[1]}"#,
            br#"{"schema":[{"type":"x"}]}"#,
            br#"{"cursor":7}"#,
        ] {
            assert!(read_page(bad, 10).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert_eq!(read_error(br#"{"message":"denied"}"#).unwrap().reason, "denied");
        // Elasticsearch's JSON format: `columns` and `rows`; the OpenSearch keys are not read
        let es = |b: &[u8]| read_page_of(Dialect::Elasticsearch, b, 10);
        let p =
            es(br#"{"columns":[{"name":"a","type":"half_float"}],"rows":[[0.5]],"cursor":"c2"}"#).unwrap();
        assert_eq!(p.schema.unwrap(), [("a".into(), "half_float".into())]);
        assert_eq!((p.rows.len(), p.cursor.as_deref()), (1, Some("c2")));
        assert!(es(br#"{"datarows":[[1]]}"#).unwrap().rows.is_empty());
        assert!(es(br#"{"rows":[1]}"#).is_err());
        let e = es(br#"{"error":{"root_cause":[],"type":"verification_exception","reason":"Unknown index [x]"},"status":400}"#)
            .unwrap_err();
        assert!(
            e.message.starts_with("Elasticsearch: verification_exception"),
            "{}",
            e.message
        );
    }

    #[test]
    fn values_by_type() {
        let v = |os: &str, j: Value| value(remote_type(os).unwrap_or(RemoteType::Any), os, &j);
        assert_eq!(v("keyword", json!("a")).unwrap(), RemoteValue::Text("a".into()));
        assert_eq!(
            v("long", json!(9007199254740993_i64)).unwrap(),
            RemoteValue::Int(9007199254740993)
        );
        assert_eq!(v("float", json!(1.5)).unwrap(), RemoteValue::Double(1.5));
        assert_eq!(v("boolean", json!(true)).unwrap(), RemoteValue::Logical(true));
        assert_eq!(
            v("timestamp", json!("2026-01-02 03:04:05.678")).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 2,
                millis: ((3 * 60 + 4) * 60 + 5) * 1000 + 678
            }
        );
        assert_eq!(
            v("date", json!("2026-01-02")).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 2,
                millis: 0
            }
        );
        assert_eq!(v("integer", json!(null)).unwrap(), RemoteValue::Null);
        assert!(v("integer", json!(1.5)).is_err());
        assert!(v("timestamp", json!("2026-13-01 00:00:00")).is_err());
        let e = v("geo_point", json!({"lat": 1, "lon": 2})).unwrap_err();
        assert!(e.contains("geo_point"), "{e}");
    }
}

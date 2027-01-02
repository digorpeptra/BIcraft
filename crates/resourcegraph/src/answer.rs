//! Readers of Resource Graph's answers (Microsoft Learn, *Resources - Resources*: `QueryResponse`,
//! and *Work with large data sets*): one page's `data` in the table format (`columns` with
//! `name` and `type`, `rows` of cells), or in the object-array format (each object's properties,
//! the columns in the order they first appear, untyped), its `$skipToken`, `count`,
//! `totalRecords` and `resultTruncated` (`"true"`/`"false"`, or a JSON logical), and an error
//! body's `error.code`, `error.message` and `error.details`. Each reader takes at most a given
//! number of rows and never panics on any input (`tests/fuzz_smoke.rs`, fuzz target
//! `resourcegraph_answers`).
//!
//! Column types (Resource Graph's `ColumnDataType`) become M types: `string` text, `integer` a
//! 64-bit whole number, `number` a double, `boolean` logical, `datetime` a date-time on UTC's
//! clock (ISO 8601, to the millisecond), anything else (`object`, or no type) values as the JSON
//! holds them: objects records, arrays lists, at most [`MAX_DEPTH`] levels deep.
//!
//! Role: read response

use bicraft_data::connect::{RemoteColumn, RemoteType, RemoteValue};
use serde_json::{Map, Value};

/// Most levels of objects and arrays a cell may nest.
pub const MAX_DEPTH: usize = 64;
/// Most columns of an answer.
pub const MAX_COLUMNS: usize = 4096;

/// A column of the answer: its name and Resource Graph type (empty when the format gives none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: String,
}

/// One page of an answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub columns: Vec<Column>,
    /// The cells of each row, one per column (`null` where an object lacks the property).
    pub rows: Vec<Vec<Value>>,
    /// The token of the next page.
    pub skip_token: Option<String>,
    pub total_records: Option<u64>,
    /// `resultTruncated`: the service did not return every record and cannot page the rest.
    pub truncated: bool,
}

fn object(data: &[u8]) -> Result<Map<String, Value>, String> {
    match serde_json::from_slice::<Value>(data) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("the answer is not a JSON object".into()),
        Err(e) => Err(format!("the answer is not JSON: {e}")),
    }
}

fn short(s: &str) -> String {
    s.chars().take(80).collect()
}

/// One page, at most `max_rows` rows (more is an error saying `more than`).
pub fn read_page(data: &[u8], max_rows: usize) -> Result<Page, String> {
    let mut o = object(data)?;
    let skip_token = match o.remove("$skipToken") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.is_empty() => None,
        Some(Value::String(t)) => Some(t),
        Some(_) => return Err("`$skipToken` is not text".into()),
    };
    let total_records = o.get("totalRecords").and_then(Value::as_u64);
    let truncated = match o.get("resultTruncated") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("true") => true,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("false") => false,
        Some(_) => return Err("`resultTruncated` is not true or false".into()),
    };
    let (columns, rows) = match o.remove("data") {
        Some(Value::Object(mut table)) => table_data(&mut table, max_rows)?,
        Some(Value::Array(items)) => object_array(items, max_rows)?,
        Some(_) => return Err("`data` is neither a table nor an array of objects".into()),
        None => return Err("the answer has no `data`".into()),
    };
    Ok(Page {
        columns,
        rows,
        skip_token,
        total_records,
        truncated,
    })
}

/// `data` in the table format.
fn table_data(
    table: &mut Map<String, Value>,
    max_rows: usize,
) -> Result<(Vec<Column>, Vec<Vec<Value>>), String> {
    let columns = match table.remove("columns") {
        Some(Value::Array(c)) => c,
        _ => return Err("the table has no `columns` array".into()),
    };
    if columns.len() > MAX_COLUMNS {
        return Err(format!("more than {MAX_COLUMNS} columns"));
    }
    let columns: Vec<Column> = columns
        .iter()
        .map(|c| {
            let name = c
                .get("name")
                .and_then(Value::as_str)
                .ok_or("a column has no text `name`")?;
            let ty = c.get("type").and_then(Value::as_str).unwrap_or("");
            Ok(Column {
                name: name.to_string(),
                ty: ty.to_string(),
            })
        })
        .collect::<Result<_, String>>()?;
    let rows = match table.remove("rows") {
        Some(Value::Array(r)) => r,
        None | Some(Value::Null) => Vec::new(),
        Some(_) => return Err("the table's `rows` is not an array".into()),
    };
    if rows.len() > max_rows {
        return Err(format!("more than {max_rows} rows"));
    }
    let rows = rows
        .into_iter()
        .map(|r| match r {
            Value::Array(cells) if cells.len() == columns.len() => Ok(cells),
            Value::Array(cells) => Err(format!(
                "a row has {} cells for {} columns",
                cells.len(),
                columns.len()
            )),
            _ => Err("a row is not an array".into()),
        })
        .collect::<Result<_, String>>()?;
    Ok((columns, rows))
}

/// `data` in the object-array format: the columns in the order their names first appear.
fn object_array(items: Vec<Value>, max_rows: usize) -> Result<(Vec<Column>, Vec<Vec<Value>>), String> {
    if items.len() > max_rows {
        return Err(format!("more than {max_rows} rows"));
    }
    let mut names: Vec<String> = Vec::new();
    let mut objects = Vec::with_capacity(items.len());
    for item in items {
        let Value::Object(o) = item else {
            return Err("an item of `data` is not an object".into());
        };
        for k in o.keys() {
            if !names.iter().any(|n| n == k) {
                if names.len() >= MAX_COLUMNS {
                    return Err(format!("more than {MAX_COLUMNS} columns"));
                }
                names.push(k.clone());
            }
        }
        objects.push(o);
    }
    let rows = objects
        .into_iter()
        .map(|mut o| names.iter().map(|n| o.remove(n).unwrap_or(Value::Null)).collect())
        .collect();
    let columns = names
        .into_iter()
        .map(|name| Column {
            name,
            ty: String::new(),
        })
        .collect();
    Ok((columns, rows))
}

/// An error body's code and message, with its details' (`error.details`, at most 5), when it
/// is a JSON object with an `error` object.
pub fn read_error(data: &[u8]) -> Option<String> {
    let o = object(data).ok()?;
    Some(error_text(o.get("error")?))
}

/// The code and message of the `error` object `e`, with its details'; of an error of another shape, its JSON.
pub(crate) fn error_text(e: &Value) -> String {
    let part = |v: &Value| {
        let text = |n: &str| {
            v.get(n)
                .and_then(Value::as_str)
                .map(|s| s.chars().take(300).collect::<String>())
                .unwrap_or_default()
        };
        match (text("code"), text("message")) {
            (c, m) if c.is_empty() => m,
            (c, m) if m.is_empty() => c,
            (c, m) => format!("{c}: {m}"),
        }
    };
    let mut out = part(e);
    let details: Vec<String> = e
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(5)
        .map(part)
        .filter(|d| !d.is_empty())
        .collect();
    if !details.is_empty() {
        out = format!("{out} ({})", details.join("; "));
    }
    if out.is_empty() {
        out = e.to_string().chars().take(300).collect();
    }
    out
}

/// The M column of a Resource Graph column.
pub fn column(c: &Column) -> RemoteColumn {
    RemoteColumn {
        name: c.name.clone(),
        ty: remote_type(&c.ty),
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// The M type of a Resource Graph column type.
pub fn remote_type(ty: &str) -> RemoteType {
    match ty.trim().to_ascii_lowercase().as_str() {
        "string" => RemoteType::Text,
        "integer" => RemoteType::Int64,
        "number" => RemoteType::Double,
        "boolean" => RemoteType::Logical,
        "datetime" => RemoteType::DateTime,
        _ => RemoteType::Any,
    }
}

/// A cell of a column of type `ty`.
pub fn cell(v: Value, ty: RemoteType) -> Result<RemoteValue, String> {
    let bad = |v: &Value| {
        format!(
            "unexpected {} value `{}`",
            match ty {
                RemoteType::Text => "string",
                RemoteType::Int64 => "integer",
                RemoteType::Double => "number",
                RemoteType::Logical => "boolean",
                RemoteType::DateTime => "datetime",
                _ => "object",
            },
            short(&v.to_string())
        )
    };
    Ok(match (ty, v) {
        (_, Value::Null) => RemoteValue::Null,
        (RemoteType::Text, Value::String(s)) => RemoteValue::Text(s),
        (RemoteType::Int64, Value::Number(n)) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => return Err(bad(&Value::Number(n))),
        },
        (RemoteType::Double, Value::Number(n)) => match n.as_f64() {
            Some(x) => RemoteValue::Double(x),
            None => return Err(bad(&Value::Number(n))),
        },
        (RemoteType::Logical, Value::Bool(b)) => RemoteValue::Logical(b),
        (RemoteType::DateTime, Value::String(s)) => match iso_date(&s) {
            Some(d) => d,
            None => return Err(bad(&Value::String(s))),
        },
        (RemoteType::Any, v) => value(v)?,
        (_, v) => return Err(bad(&v)),
    })
}

/// An ISO 8601 date-time (`2026-12-15T09:30:05.1234567Z`) on UTC's clock, to 100 ns; a
/// value without an offset is read as UTC.
pub fn iso_date(text: &str) -> Option<RemoteValue> {
    let dt = bicraft_locale::calendar::utc_clock(text)?;
    let (Ok(month), Ok(day)) = (u8::try_from(dt.month()), u8::try_from(dt.day())) else {
        return None;
    };
    let secs = i64::from(dt.hour()) * 3600 + i64::from(dt.minute()) * 60 + i64::from(dt.second());
    let millis = secs * 1000 + i64::from(dt.millisecond());
    let whole = RemoteValue::DateTime {
        year: i32::from(dt.year()),
        month,
        day,
        millis: u32::try_from(millis).ok()?,
    };
    Some(whole.finer(u16::try_from(dt.subsec_nanosecond() % 1_000_000 / 100).unwrap_or(0)))
}

/// A JSON value as an M value: objects records, arrays lists, numbers whole numbers when they
/// fit 64 bits (else floating point).
pub fn value(v: Value) -> Result<RemoteValue, String> {
    value_at(v, 0)
}

fn value_at(v: Value, depth: usize) -> Result<RemoteValue, String> {
    Ok(match v {
        Value::Null => RemoteValue::Null,
        Value::Bool(b) => RemoteValue::Logical(b),
        Value::Number(n) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => n.as_f64().map_or(RemoteValue::Null, RemoteValue::Double),
        },
        Value::String(s) => RemoteValue::Text(s),
        Value::Array(_) | Value::Object(_) if depth >= MAX_DEPTH => {
            return Err(format!(
                "a value nests objects or arrays more than {MAX_DEPTH} levels deep"
            ));
        }
        Value::Array(a) => RemoteValue::List(
            a.into_iter()
                .map(|x| value_at(x, depth.saturating_add(1)))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(o) => RemoteValue::Record(
            o.into_iter()
                .map(|(k, x)| Ok((k, value_at(x, depth.saturating_add(1))?)))
                .collect::<Result<_, String>>()?,
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pages_in_both_formats() {
        let t = br#"{"totalRecords":3,"count":2,"resultTruncated":"false","$skipToken":"n1","data":{"columns":[{"name":"name","type":"string"},{"name":"n","type":"integer"}],"rows":[["a",1],["b",null]]},"facets":[]}"#;
        let p = read_page(t, 10).unwrap();
        assert_eq!(p.columns.len(), 2);
        assert_eq!(p.rows.len(), 2);
        assert_eq!(p.skip_token.as_deref(), Some("n1"));
        assert_eq!((p.total_records, p.truncated), (Some(3), false));
        assert!(read_page(t, 1).unwrap_err().contains("more than"));
        let a = br#"{"count":2,"resultTruncated":true,"data":[{"id":"x","tags":{"a":"b"}},{"name":"y","id":"z"}]}"#;
        let p = read_page(a, 10).unwrap();
        let names: Vec<&str> = p.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["id", "tags", "name"]);
        assert_eq!(p.rows[1], [json!("z"), Value::Null, json!("y")]);
        assert!(p.truncated);
        for bad in [
            &br#"{"data":{"columns":[{"name":"a"}],"rows":[[1,2]]}}"#[..],
            br#"{"data":3}"#,
            br#"{"count":1}"#,
            br#"[1]"#,
        ] {
            assert!(read_page(bad, 10).is_err());
        }
    }

    #[test]
    fn errors_with_details() {
        let e = br#"{"error":{"code":"BadRequest","message":"Please provide below info when asking for support","details":[{"code":"InvalidQuery","message":"Query is invalid."}]}}"#;
        let m = read_error(e).unwrap();
        assert!(m.starts_with("BadRequest: Please provide"), "{m}");
        assert!(m.contains("InvalidQuery: Query is invalid."), "{m}");
        assert_eq!(read_error(b"<html>"), None);
    }

    #[test]
    fn typed_cells() {
        assert_eq!(
            cell(json!("a"), RemoteType::Text).unwrap(),
            RemoteValue::Text("a".into())
        );
        assert_eq!(cell(json!(5), RemoteType::Int64).unwrap(), RemoteValue::Int(5));
        assert!(cell(json!(5.5), RemoteType::Int64).is_err());
        assert!(cell(json!("5"), RemoteType::Int64).is_err());
        assert_eq!(
            cell(json!("2026-12-15T09:30:05.1234567Z"), RemoteType::DateTime).unwrap(),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 15,
                millis: 34_205_123
            }
            .finer(4567)
        );
        assert!(cell(json!("yesterday"), RemoteType::DateTime).is_err());
        assert_eq!(
            cell(json!({"a": [1, null]}), RemoteType::Any).unwrap(),
            RemoteValue::Record(vec![(
                "a".into(),
                RemoteValue::List(vec![RemoteValue::Int(1), RemoteValue::Null])
            )])
        );
        let mut deep = json!(1);
        for _ in 0..=MAX_DEPTH {
            deep = json!([deep]);
        }
        assert!(value(deep).is_err());
    }

    /// .NET's greatest date, which services write for no end.
    #[test]
    fn the_last_moment_is_itself() {
        let last = RemoteValue::DateTime {
            year: 9999,
            month: 12,
            day: 31,
            millis: 86_399_999,
        };
        assert_eq!(iso_date("9999-12-31T23:59:59.9999999Z"), Some(last.finer(9999)));
    }
}

//! Readers of the Azure Cosmos DB REST API's answers (Microsoft Learn, *List Databases*, *List
//! Collections*, *Query Documents*): the `Databases`, `DocumentCollections` or `Documents` array
//! of one page, and an error body's `code` and `message`. Each reader takes at most a given
//! number of items and never panics on any input (`tests/fuzz_smoke.rs`, fuzz target
//! `cosmosdb_answers`).
//!
//! A document becomes an M record with every property the service returned, its system
//! properties (`_rid`, `_self`, `_etag`, `_attachments`, `_ts`) included: objects are records,
//! arrays lists, numbers whole numbers when they fit 64 bits (else floating point), at most
//! [`MAX_DEPTH`] levels deep.
//!
//! Role: read response

use bicraft_data::connect::RemoteValue;
use serde_json::Value;

/// Most levels of objects and arrays a document may nest.
pub const MAX_DEPTH: usize = 64;

/// The items of one page and how many the page said it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub items: Vec<Value>,
}

fn object(data: &[u8]) -> Result<serde_json::Map<String, Value>, String> {
    match serde_json::from_slice::<Value>(data) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("the answer is not a JSON object".into()),
        Err(e) => Err(format!("the answer is not JSON: {e}")),
    }
}

/// The array `field` (`Databases`, `DocumentCollections`, `Documents`) of a page, at most `max`
/// items (more is an error saying `more than`).
pub fn read_page(data: &[u8], field: &str, max: usize) -> Result<Page, String> {
    let mut o = object(data)?;
    let items = match o.remove(field) {
        Some(Value::Array(a)) => a,
        Some(_) => return Err(format!("`{field}` is not an array")),
        None => return Err(format!("the answer has no `{field}`")),
    };
    if items.len() > max {
        return Err(format!("more than {max} items"));
    }
    Ok(Page { items })
}

/// The `id` of a database or collection (a string), if it has one.
pub fn id(item: &Value) -> Option<&str> {
    item.get("id").and_then(Value::as_str)
}

/// The ids of a page of databases or collections, every item with a text `id`.
pub fn read_ids(data: &[u8], field: &str, max: usize) -> Result<Vec<String>, String> {
    read_page(data, field, max)?
        .items
        .iter()
        .map(|i| {
            id(i)
                .map(str::to_string)
                .ok_or_else(|| format!("an item of `{field}` has no text `id`"))
        })
        .collect()
}

/// An error body's `code` and `message` (either may be empty), when it is a JSON object with one
/// of them.
pub fn read_error(data: &[u8]) -> Option<(String, String)> {
    let o = object(data).ok()?;
    let text = |n: &str| {
        o.get(n)
            .and_then(Value::as_str)
            .map(|s| s.chars().take(300).collect::<String>())
    };
    let (code, message) = (text("code"), text("message"));
    if code.is_none() && message.is_none() {
        return None;
    }
    Some((code.unwrap_or_default(), message.unwrap_or_default()))
}

/// A JSON value of a document as an M value.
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
                "a document nests objects or arrays more than {MAX_DEPTH} levels deep"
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

    #[test]
    fn pages_and_errors() {
        let d = br#"{"_rid":"","Databases":[{"id":"Sales","_rid":"a=="},{"id":"HR"}],"_count":2}"#;
        assert_eq!(read_ids(d, "Databases", 10).unwrap(), ["Sales", "HR"]);
        assert!(read_ids(d, "Databases", 1).unwrap_err().contains("more than"));
        assert!(read_ids(br#"{"Databases":[{"id":1}]}"#, "Databases", 10).is_err());
        assert!(read_page(d, "Documents", 10).is_err());
        assert_eq!(
            read_error(br#"{"code":"Unauthorized","message":"bad"}"#),
            Some(("Unauthorized".into(), "bad".into()))
        );
        assert_eq!(read_error(b"<html>"), None);
    }

    #[test]
    fn documents_keep_their_shape() {
        let v =
            value(serde_json::json!({"id": "1", "n": 3, "x": 1.5, "tags": ["a", null], "a": {"b": true}}))
                .unwrap();
        let RemoteValue::Record(f) = v else {
            panic!("{v:?}")
        };
        let names: Vec<&str> = f.iter().map(|(n, _)| n.as_str()).collect();
        // the document's order (the workspace's serde_json preserves it)
        assert_eq!(names, ["id", "n", "x", "tags", "a"]);
        let get = |n: &str| f.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("n"), RemoteValue::Int(3));
        assert_eq!(get("x"), RemoteValue::Double(1.5));
        assert_eq!(
            get("tags"),
            RemoteValue::List(vec![RemoteValue::Text("a".into()), RemoteValue::Null])
        );
        let mut deep = serde_json::json!(1);
        for _ in 0..=MAX_DEPTH {
            deep = serde_json::json!([deep]);
        }
        assert!(value(deep).is_err());
    }
}

//! The answers of the Storage REST API read into plain values (Microsoft Learn, *List
//! Containers*, *List Blobs*, *Path - List*, *Query Tables*, *Query Entities*, *Payload format
//! for Table service operations*, *Status and error codes*): the XML listings of the Blob
//! service (`EnumerationResults` with `Containers` or `Blobs` and a `NextMarker`), the JSON
//! listing of the Data Lake service (`{"paths": [...]}`), the Table service's JSON listings
//! (`{"value": [...]}`: tables by `TableName`, entities typed by their `<name>@odata.type`
//! annotations), and the error bodies of all three (XML `Error` with `Code` and `Message`, JSON
//! `error` with `code` and `message`, the Table service's `odata.error`).
//!
//! The readers take untrusted bytes: no DTD, a node cap, an item cap; a body that is not what
//! is expected is an `Err`, never a panic. Dates stay text here ([`http_date`] reads them).
//!
//! Role: read response

use bicraft_data::connect::RemoteValue;
use serde_json::Value;

/// Most XML nodes of one listing page read (a page lists at most 5000 items).
const MAX_NODES: u32 = 1 << 20;

/// A container of the Blob service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub name: String,
}

/// A blob of a container listing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Blob {
    pub name: String,
    pub size: Option<i64>,
    pub content_type: Option<String>,
    /// `Creation-Time` and `Last-Modified`, RFC 1123 text.
    pub created: Option<String>,
    pub modified: Option<String>,
    /// A directory of an account with a hierarchical namespace (`ResourceType` `directory`).
    pub directory: bool,
}

/// A path of a Data Lake listing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DataLakePath {
    /// The path from the filesystem's root (`folder/file.csv`).
    pub name: String,
    pub directory: bool,
    pub size: Option<i64>,
    /// `lastModified`, RFC 1123 text.
    pub modified: Option<String>,
    /// `creationTime` (API version 2020-06-12 and later): a Windows file time in decimal, as
    /// written.
    pub created: Option<String>,
}

/// An entity of a Table service listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    pub partition_key: Option<String>,
    pub row_key: Option<String>,
    /// A datetime (UTC), or null.
    pub timestamp: RemoteValue,
    /// The other properties, in the answer's order, typed.
    pub properties: Vec<(String, RemoteValue)>,
}

/// One page of a listing: its items and the marker of the next page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

fn utf8(body: &[u8]) -> Result<&str, String> {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    std::str::from_utf8(body).map_err(|_| "the answer is not UTF-8 text".to_string())
}

fn document(text: &str) -> Result<roxmltree::Document<'_>, String> {
    if !bicraft_opc::xml_fits(text) {
        return Err("the answer has too many XML attributes or namespaces".into());
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..roxmltree::ParsingOptions::default()
    };
    roxmltree::Document::parse_with_options(text, opts).map_err(|e| format!("the answer is not XML: {e}"))
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn child_text(n: roxmltree::Node<'_, '_>, name: &str) -> Option<String> {
    child(n, name)
        .and_then(|c| c.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// The `Name` of a listed item, percent-decoded when it says `Encoded="true"`.
fn item_name(n: roxmltree::Node<'_, '_>) -> Option<String> {
    let c = child(n, "Name")?;
    let text = c.text().unwrap_or("");
    let name = if c.attribute("Encoded") == Some("true") {
        crate::decode_segment(text)
    } else {
        text.to_string()
    };
    (!name.is_empty()).then_some(name)
}

/// The listing's root, its list element `list`, and its `NextMarker`.
fn listing<'a, 'i>(
    doc: &'a roxmltree::Document<'i>,
    list: &str,
) -> Result<(Option<roxmltree::Node<'a, 'i>>, Option<String>), String> {
    let root = doc.root_element();
    if root.tag_name().name() != "EnumerationResults" {
        return Err(format!(
            "the answer is not a listing (its root is `{}`)",
            root.tag_name().name().chars().take(64).collect::<String>()
        ));
    }
    Ok((child(root, list), child_text(root, "NextMarker")))
}

fn too_many(max: usize) -> String {
    format!("the listing has more than {max} items")
}

/// A *List Containers* page, at most `max_items` containers.
pub fn read_containers(body: &[u8], max_items: usize) -> Result<Page<Container>, String> {
    let text = utf8(body)?;
    let doc = document(text)?;
    let (list, next) = listing(&doc, "Containers")?;
    let mut items = Vec::new();
    for c in list
        .into_iter()
        .flat_map(|l| l.children())
        .filter(|c| c.is_element() && c.tag_name().name() == "Container")
    {
        let Some(name) = item_name(c) else { continue };
        if items.len() >= max_items {
            return Err(too_many(max_items));
        }
        items.push(Container { name });
    }
    Ok(Page { items, next })
}

fn number(t: Option<String>) -> Option<i64> {
    t.and_then(|t| t.parse::<i64>().ok()).filter(|n| *n >= 0)
}

/// A *List Blobs* page (flat listing), at most `max_items` blobs.
pub fn read_blobs(body: &[u8], max_items: usize) -> Result<Page<Blob>, String> {
    let text = utf8(body)?;
    let doc = document(text)?;
    let (list, next) = listing(&doc, "Blobs")?;
    let mut items = Vec::new();
    for b in list
        .into_iter()
        .flat_map(|l| l.children())
        .filter(|c| c.is_element() && c.tag_name().name() == "Blob")
    {
        let Some(name) = item_name(b) else { continue };
        if items.len() >= max_items {
            return Err(too_many(max_items));
        }
        let mut blob = Blob {
            name,
            ..Blob::default()
        };
        if let Some(p) = child(b, "Properties") {
            blob.size = number(child_text(p, "Content-Length"));
            blob.content_type = child_text(p, "Content-Type");
            blob.created = child_text(p, "Creation-Time");
            blob.modified = child_text(p, "Last-Modified");
            blob.directory =
                child_text(p, "ResourceType").is_some_and(|t| t.eq_ignore_ascii_case("directory"));
        }
        items.push(blob);
    }
    Ok(Page { items, next })
}

/// A JSON member that may be written as a string (`"true"`, `"42"`), as the service does, or as
/// the JSON value.
fn flag(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn count(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
    .filter(|n| *n >= 0)
}

/// A *Path - List* page, at most `max_items` paths (the next page's token is the
/// `x-ms-continuation` header, not in the body).
pub fn read_paths(body: &[u8], max_items: usize) -> Result<Vec<DataLakePath>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("the answer is not JSON: {e}"))?;
    let paths = v
        .get("paths")
        .and_then(Value::as_array)
        .ok_or("the answer has no `paths` list")?;
    if paths.len() > max_items {
        return Err(too_many(max_items));
    }
    Ok(paths
        .iter()
        .filter_map(|p| {
            let name = p.get("name").and_then(Value::as_str)?.trim_matches('/');
            (!name.is_empty()).then(|| DataLakePath {
                name: name.to_string(),
                directory: flag(p.get("isDirectory")),
                size: count(p.get("contentLength")),
                modified: p.get("lastModified").and_then(Value::as_str).map(str::to_string),
                created: match p.get("creationTime") {
                    Some(Value::String(t)) => Some(t.clone()),
                    Some(Value::Number(n)) => Some(n.to_string()),
                    _ => None,
                },
            })
        })
        .collect())
}

/// The `value` list of a Table service answer, at most `max_items` long.
fn table_values(body: &[u8], max_items: usize) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| format!("the answer is not JSON: {e}"))?;
    let Value::Object(mut o) = v else {
        return Err("the answer is not a JSON object".into());
    };
    let Some(Value::Array(items)) = o.shift_remove("value") else {
        return Err("the answer has no `value` list".into());
    };
    if items.len() > max_items {
        return Err(too_many(max_items));
    }
    Ok(items)
}

/// A *Query Tables* page: the tables' names (`TableName`), at most `max_items` (the next page's
/// name is the `x-ms-continuation-NextTableName` header).
pub fn read_tables(body: &[u8], max_items: usize) -> Result<Vec<String>, String> {
    Ok(table_values(body, max_items)?
        .iter()
        .filter_map(|t| t.get("TableName").and_then(Value::as_str))
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect())
}

/// Most properties of one entity read (the Table service allows 255).
const MAX_PROPERTIES: usize = 1024;

/// An `Edm.DateTime` value (`2013-08-22T00:20:16.3134645Z`) as a UTC datetime, to the
/// millisecond; a value without an offset is read as UTC.
pub fn iso_date(text: &str) -> Option<RemoteValue> {
    clock(bicraft_locale::calendar::utc_clock(text)?)
}

/// A property's value as the Table service writes it in JSON, typed by its `odata.type`
/// annotation, else by its JSON type (Learn: `Edm.Int32`, `Edm.Double`, `Edm.Boolean` and
/// `Edm.String` are not annotated).
fn typed(name: &str, v: &Value, ty: Option<&str>) -> Result<RemoteValue, String> {
    let bad = |what: &str| {
        format!(
            "the property `{}` is not {what}",
            name.chars().take(64).collect::<String>()
        )
    };
    Ok(match (ty, v) {
        (_, Value::Null) => RemoteValue::Null,
        (None | Some("Edm.String"), Value::String(t)) => RemoteValue::Text(t.clone()),
        (None | Some("Edm.Boolean"), Value::Bool(b)) => RemoteValue::Logical(*b),
        (None, Value::Number(n)) => match n.as_i64() {
            Some(i) => RemoteValue::Int(i),
            None => RemoteValue::Double(n.as_f64().ok_or_else(|| bad("a number"))?),
        },
        (Some("Edm.Int32"), Value::Number(n)) => RemoteValue::Int(
            n.as_i64()
                .filter(|i| i32::try_from(*i).is_ok())
                .ok_or_else(|| bad("an Edm.Int32"))?,
        ),
        (Some("Edm.Int64"), Value::String(t)) => {
            RemoteValue::Int(t.trim().parse::<i64>().map_err(|_| bad("an Edm.Int64"))?)
        }
        (Some("Edm.Int64"), Value::Number(n)) => {
            RemoteValue::Int(n.as_i64().ok_or_else(|| bad("an Edm.Int64"))?)
        }
        (Some("Edm.Double"), Value::Number(n)) => {
            RemoteValue::Double(n.as_f64().ok_or_else(|| bad("an Edm.Double"))?)
        }
        (Some("Edm.Double"), Value::String(t)) => RemoteValue::Double(match t.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => t.trim().parse::<f64>().map_err(|_| bad("an Edm.Double"))?,
        }),
        (Some("Edm.DateTime"), Value::String(t)) => iso_date(t).ok_or_else(|| bad("an Edm.DateTime"))?,
        (Some("Edm.Guid"), Value::String(t)) => RemoteValue::Text(t.clone()),
        (Some("Edm.Binary"), Value::String(t)) => RemoteValue::Binary(
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, t.trim())
                .map_err(|_| bad("an Edm.Binary (base64)"))?,
        ),
        (Some(t), _) => {
            return Err(bad(&format!(
                "a value of the type `{}`",
                t.chars().take(32).collect::<String>()
            )));
        }
        (None, _) => return Err(bad("a Table service value")),
    })
}

/// A *Query Entities* page: its entities, at most `max_items` (the next page's keys are the
/// `x-ms-continuation-NextPartitionKey` and `-NextRowKey` headers). Annotations (`odata.*`,
/// `<name>@odata.type`) type the properties and are left out.
pub fn read_entities(body: &[u8], max_items: usize) -> Result<Vec<Entity>, String> {
    let items = table_values(body, max_items)?;
    let mut out = Vec::with_capacity(items.len());
    for item in &items {
        let Value::Object(o) = item else {
            return Err("an entity is not a JSON object".into());
        };
        if o.len() > 2 * MAX_PROPERTIES {
            return Err(format!("an entity has more than {MAX_PROPERTIES} properties"));
        }
        let mut e = Entity {
            partition_key: None,
            row_key: None,
            timestamp: RemoteValue::Null,
            properties: Vec::new(),
        };
        for (name, v) in o {
            if name.starts_with("odata.") || name.contains("@odata.") {
                continue;
            }
            let ty = o.get(&format!("{name}@odata.type")).and_then(Value::as_str);
            match name.as_str() {
                "PartitionKey" => e.partition_key = v.as_str().map(str::to_string),
                "RowKey" => e.row_key = v.as_str().map(str::to_string),
                "Timestamp" => {
                    e.timestamp = v.as_str().and_then(iso_date).unwrap_or(RemoteValue::Null);
                }
                _ => e.properties.push((name.clone(), typed(name, v, ty)?)),
            }
        }
        out.push(e);
    }
    Ok(out)
}

fn clip(t: &str) -> String {
    t.trim().chars().take(500).collect()
}

/// The code and message of an error body, XML (Blob) or JSON (Data Lake, and the Table
/// service's `{"odata.error": {"code", "message": {"lang", "value"}}}`).
pub fn read_error(body: &[u8]) -> Option<(String, String)> {
    let text = utf8(body).ok()?.trim_start();
    if text.starts_with('{') {
        let v: Value = serde_json::from_str(text).ok()?;
        let e = v.get("error").or_else(|| v.get("odata.error"))?;
        let s = |k: &str| e.get(k).and_then(Value::as_str).map(clip).unwrap_or_default();
        let message = match e.get("message") {
            Some(Value::Object(m)) => m
                .get("value")
                .and_then(Value::as_str)
                .map(clip)
                .unwrap_or_default(),
            _ => s("message"),
        };
        return Some((s("code"), message));
    }
    let doc = document(text).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "Error" {
        return None;
    }
    Some((
        child_text(root, "Code").map(|t| clip(&t)).unwrap_or_default(),
        child_text(root, "Message").map(|t| clip(&t)).unwrap_or_default(),
    ))
}

/// 100-nanosecond intervals from 1601-01-01 to 1970-01-01 (Windows file times).
const FILE_TIME_EPOCH: i64 = 116_444_736_000_000_000;

/// A date of the service as a UTC datetime: RFC 1123 (`Mon, 14 Dec 2026 09:30:05 GMT`), or a
/// Windows file time in decimal (Data Lake's `creationTime`: 100-nanosecond intervals since
/// 1601-01-01 UTC, `0` meaning none); null when it does not read.
pub fn http_date(text: Option<&str>) -> RemoteValue {
    let Some(t) = text.map(str::trim) else {
        return RemoteValue::Null;
    };
    if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
        let ts = t
            .parse::<i64>()
            .ok()
            .filter(|ticks| *ticks > 0)
            .and_then(|ticks| ticks.checked_sub(FILE_TIME_EPOCH))
            .and_then(|since| since.checked_mul(100))
            .and_then(|nanos| jiff::Timestamp::from_nanosecond(i128::from(nanos)).ok());
        return ts.and_then(utc).unwrap_or(RemoteValue::Null);
    }
    jiff::fmt::rfc2822::parse(t)
        .ok()
        .and_then(|z| utc(z.timestamp()))
        .unwrap_or(RemoteValue::Null)
}

/// A timestamp as a UTC datetime, to 100 ns.
fn utc(ts: jiff::Timestamp) -> Option<RemoteValue> {
    clock(jiff::tz::TimeZone::UTC.to_datetime(ts))
}

fn clock(dt: jiff::civil::DateTime) -> Option<RemoteValue> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults ServiceEndpoint="https://a.blob.core.windows.net/"><Containers><Container><Name>raw</Name><Properties><Last-Modified>Mon, 14 Dec 2026 09:30:05 GMT</Last-Modified></Properties></Container><Container><Name></Name></Container></Containers><NextMarker>m2</NextMarker></EnumerationResults>"#;
        let p = read_containers(xml, 10).unwrap();
        assert_eq!(p.items, [Container { name: "raw".into() }]);
        assert_eq!(p.next.as_deref(), Some("m2"));
        let xml = r#"<EnumerationResults><Blobs><BlobPrefix><Name>d/</Name></BlobPrefix><Blob><Name Encoded="true">a%20%26b.csv</Name><Properties><Content-Length>12</Content-Length><Content-Type>text/csv</Content-Type><ResourceType>file</ResourceType></Properties></Blob><Blob><Name>d</Name><Properties><ResourceType>directory</ResourceType></Properties></Blob></Blobs><NextMarker /></EnumerationResults>"#;
        let p = read_blobs(xml.as_bytes(), 10).unwrap();
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.items[0].name, "a &b.csv");
        assert_eq!(p.items[0].size, Some(12));
        assert!(p.items[1].directory);
        assert_eq!(p.next, None);
        assert!(read_blobs(xml.as_bytes(), 1).is_err());
        assert!(read_blobs(b"<!DOCTYPE x [<!ENTITY a \"b\">]><EnumerationResults/>", 10).is_err());
        assert!(read_blobs(b"<Error/>", 10).is_err());
        let json = br#"{"paths":[{"name":"d","isDirectory":"true"},{"name":"d/a.csv","contentLength":"7","lastModified":"Mon, 14 Dec 2026 09:30:05 GMT"},{"name":"","contentLength":1}]}"#;
        let p = read_paths(json, 10).unwrap();
        assert_eq!(p.len(), 2);
        assert!(p[0].directory);
        assert_eq!(p[1].size, Some(7));
        assert!(read_paths(json, 2).is_err());
    }

    #[test]
    fn errors_and_dates() {
        let xml = b"<?xml version=\"1.0\"?><Error><Code>AuthenticationFailed</Code><Message>Server failed to authenticate the request.</Message></Error>";
        assert_eq!(read_error(xml).unwrap().0, "AuthenticationFailed");
        let json = br#"{"error":{"code":"PathNotFound","message":"The specified path does not exist."}}"#;
        assert_eq!(read_error(json).unwrap().0, "PathNotFound");
        assert_eq!(read_error(b"garbage"), None);
        assert_eq!(
            http_date(Some("Mon, 14 Dec 2026 09:30:05 GMT")),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 14,
                millis: 34_205_000
            }
        );
        assert_eq!(http_date(Some("yesterday")), RemoteValue::Null);
        // a Windows file time (Data Lake's creationTime), 0 being none
        assert_eq!(
            http_date(Some("134416224000000000")),
            http_date(Some("Sun, 13 Dec 2026 08:00:00 GMT"))
        );
        for none in ["0", "99999999999999999999", "1"] {
            assert_eq!(http_date(Some(none)), RemoteValue::Null, "{none}");
        }
    }

    #[test]
    fn table_answers() {
        // Learn's samples: no metadata and minimal metadata
        assert_eq!(
            read_tables(br#"{"value":[{"TableName":"mytable"}]}"#, 10).unwrap(),
            ["mytable"]
        );
        let minimal = br#"{"odata.metadata":"https://myaccount.table.core.windows.net/$metadata#Customers","value":[{"PartitionKey":"Customer","RowKey":"Name","Timestamp":"2013-08-22T00:20:16.3134645Z","CustomerSince@odata.type":"Edm.DateTime","CustomerSince":"2008-10-01T15:25:05.2852025Z"}]}"#;
        let e = read_entities(minimal, 10).unwrap();
        assert_eq!(e[0].partition_key.as_deref(), Some("Customer"));
        // (the seven digits the service writes)
        let digits = |v: &RemoteValue| {
            v.coarse()
                .map(|(whole, below)| (matches!(whole, RemoteValue::DateTime { year: 2013, .. }), below))
        };
        assert_eq!(digits(&e[0].timestamp), Some((true, 4645)));
        assert_eq!(e[0].properties.len(), 1);
        assert!(matches!(
            e[0].properties[0].1.coarse(),
            Some((
                RemoteValue::DateTime {
                    year: 2008,
                    millis: 55_505_285,
                    ..
                },
                2025
            ))
        ));
        assert!(read_entities(minimal, 0).is_err());
        // a value that is not of its annotated type, an unknown type, a nested value
        for bad in [
            r#"{"value":[{"N@odata.type":"Edm.Int64","N":"x"}]}"#,
            r#"{"value":[{"N@odata.type":"Edm.Int32","N":3000000000}]}"#,
            r#"{"value":[{"N@odata.type":"Edm.Unknown","N":"x"}]}"#,
            r#"{"value":[{"N":[1]}]}"#,
            r#"{"value":[1]}"#,
            r#"{"items":[]}"#,
            "not json",
        ] {
            assert!(read_entities(bad.as_bytes(), 10).is_err(), "{bad}");
        }
        let odata = br#"{"odata.error":{"code":"ResourceNotFound","message":{"lang":"en-US","value":"The specified resource does not exist."}}}"#;
        assert_eq!(
            read_error(odata).unwrap(),
            (
                "ResourceNotFound".into(),
                "The specified resource does not exist.".into()
            )
        );
    }

    /// .NET's greatest date, which the Table service takes and gives.
    #[test]
    fn the_last_moment_is_itself() {
        let last = iso_date("9999-12-31T23:59:59.9999999Z").unwrap();
        assert!(format!("{last:?}").contains("9999"), "{last:?}");
        // (before it, as any other)
        assert!(iso_date("2013-08-22T00:20:16.3134645Z").is_some());
        assert!(iso_date("2013-08-22T00:20:16").is_some());
    }
}

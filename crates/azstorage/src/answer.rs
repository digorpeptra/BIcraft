//! The answers of the Storage REST API read into plain values (Microsoft Learn, *List
//! Containers*, *List Blobs*, *Path - List*, *Status and error codes*): the XML listings of the
//! Blob service (`EnumerationResults` with `Containers` or `Blobs` and a `NextMarker`), the JSON
//! listing of the Data Lake service (`{"paths": [...]}`), and the error bodies of both (XML
//! `Error` with `Code` and `Message`, JSON `error` with `code` and `message`).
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
            })
        })
        .collect())
}

fn clip(t: &str) -> String {
    t.trim().chars().take(500).collect()
}

/// The code and message of an error body, XML (Blob) or JSON (Data Lake).
pub fn read_error(body: &[u8]) -> Option<(String, String)> {
    let text = utf8(body).ok()?.trim_start();
    if text.starts_with('{') {
        let v: Value = serde_json::from_str(text).ok()?;
        let e = v.get("error")?;
        let s = |k: &str| e.get(k).and_then(Value::as_str).map(clip).unwrap_or_default();
        return Some((s("code"), s("message")));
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

/// An RFC 1123 date of the service (`Mon, 14 Dec 2026 09:30:05 GMT`) as a UTC datetime; null
/// when it does not read.
pub fn http_date(text: Option<&str>) -> RemoteValue {
    let Some(t) = text else {
        return RemoteValue::Null;
    };
    let Ok(ts) = jiff::fmt::rfc2822::parse(t.trim()).map(|z| z.timestamp()) else {
        return RemoteValue::Null;
    };
    let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
    let (Ok(month), Ok(day)) = (u8::try_from(dt.month()), u8::try_from(dt.day())) else {
        return RemoteValue::Null;
    };
    let secs = i64::from(dt.hour()) * 3600 + i64::from(dt.minute()) * 60 + i64::from(dt.second());
    let millis = secs * 1000 + i64::from(dt.millisecond());
    match u32::try_from(millis) {
        Ok(millis) => RemoteValue::DateTime {
            year: i32::from(dt.year()),
            month,
            day,
            millis,
        },
        Err(_) => RemoteValue::Null,
    }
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
    }
}

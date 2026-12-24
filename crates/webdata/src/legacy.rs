//! OData v2 and v3 payloads that are not JSON light (G69, 2026-12-01): Atom feeds and AtomPub
//! service documents (XML), and the verbose JSON format (`{"d": …}`). Each is rewritten as the
//! JSON light shape [`crate::odata`] reads (`odata.metadata`, `value`, `odata.nextLink`), so the
//! rest of the connector is the same for every format.
//!
//! From the public OData v2/v3 protocol documents (*Atom Format*, *JSON Verbose Format*) and
//! RFC 4287/5023 (Atom, AtomPub), in our words in docs/formats/odata.md. The XML is read with
//! no DTD, a node cap and a depth check; complex values and entries expanded in one another nest
//! at most [`MAX_NESTED`] deep.

use serde_json::{Map, Value, json};

use crate::csdl;
use crate::http;

/// Most XML nodes a payload may have.
const MAX_NODES: u32 = 8_000_000;

/// Deepest nesting of complex values and of entries expanded inside one another.
const MAX_NESTED: usize = 32;

/// What the `rel` of an entry's navigation links starts with, before the property's name.
const RELATED: &str = "http://schemas.microsoft.com/ado/2007/08/dataservices/related/";

/// The namespace of an Atom payload's property metadata (`m:properties`, `m:type`, `m:null`).
const METADATA_NS: &str = "http://schemas.microsoft.com/ado/2007/08/dataservices/metadata";

/// The URL as a base for relative URLs: without query, ending with `/`.
fn base(url: &str) -> String {
    let mut b = url.split(['?', '#']).next().unwrap_or(url).to_string();
    if !b.ends_with('/') {
        b.push('/');
    }
    b
}

/// The folder of a URL (up to the last `/` of its path).
fn folder(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let host_end = path
        .find("://")
        .map(|i| i + 3)
        .and_then(|i| path.get(i..).and_then(|r| r.find('/')).map(|j| i + j));
    match (host_end, path.rfind('/')) {
        (Some(h), Some(last)) if last >= h => path.get(..=last).unwrap_or(path).to_string(),
        _ => format!("{path}/"),
    }
}

/// The entity set a URL names: its last path segment without key or query
/// (`…/Products(1)?$top=2` → `Products`).
fn set_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    let last = path.rsplit('/').next().unwrap_or(path);
    let last = last.split('(').next().unwrap_or(last);
    http::decode_component(last)
}

/// `href` resolved against `xml_base`, else `fallback`.
fn resolve(href: &str, xml_base: Option<&str>, fallback: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    let b = xml_base.map_or_else(|| fallback.to_string(), base);
    if href.starts_with('/') {
        format!("{}{href}", http::origin(&b))
    } else {
        format!("{b}{href}")
    }
}

/// Whether a body (after a byte order mark and white space) is XML.
pub fn is_xml(body: &[u8]) -> bool {
    let body = body.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(body);
    body.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'<')
}

/// An Atom feed, entry or service document at `url` as JSON light.
pub fn from_atom(body: &[u8], url: &str) -> Result<Value, String> {
    let text = std::str::from_utf8(body).map_err(|_| "the Atom payload is not UTF-8 text".to_string())?;
    let text = text.trim_start_matches('\u{feff}');
    if !csdl::shallow(text) {
        return Err("the Atom payload nests elements too deep".into());
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opts)
        .map_err(|e| format!("the payload is neither JSON nor Atom XML: {e}"))?;
    let root = doc.root_element();
    let xml_base = root.attribute(("http://www.w3.org/XML/1998/namespace", "base"));
    let metadata = format!("{}$metadata", xml_base.map_or_else(|| base(url), base));
    let el = |n: &roxmltree::Node, name: &str| n.is_element() && n.tag_name().name() == name;
    // an error the service met after it had begun its answer
    if let Some(m) = root
        .children()
        .find(|n| el(n, "error") && n.tag_name().namespace() == Some(METADATA_NS))
    {
        let text = m
            .children()
            .find(|n| el(n, "message"))
            .and_then(|n| n.text())
            .unwrap_or("no message");
        return Ok(json!({"value": [], "error": {"message": text}}));
    }
    match root.tag_name().name() {
        "service" => {
            let mut sets = Vec::new();
            for c in root
                .children()
                .filter(|n| el(n, "workspace"))
                .flat_map(|w| w.children().filter(|n| el(n, "collection")))
                .take(bicraft_data::m::navigate::MAX_ITEMS)
            {
                let Some(href) = c.attribute("href") else { continue };
                let title = c
                    .children()
                    .find(|n| el(n, "title"))
                    .and_then(|t| t.text())
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map_or_else(|| set_of(href), str::to_string);
                // a service document's collections are relative to the service root
                sets.push(
                    json!({"name": title, "url": resolve(href, xml_base, &base(url)), "kind": "EntitySet"}),
                );
            }
            Ok(json!({"odata.metadata": metadata, "value": sets}))
        }
        "feed" | "entry" => {
            let entries: Vec<roxmltree::Node> = if root.tag_name().name() == "entry" {
                vec![root]
            } else {
                root.children().filter(|n| el(n, "entry")).collect()
            };
            let mut rows = Vec::with_capacity(entries.len());
            for e in entries {
                rows.push(Value::Object(entity(e, xml_base, url, 0)?));
            }
            let set = root
                .children()
                .find(|n| el(n, "link") && n.attribute("rel") == Some("self"))
                .and_then(|l| l.attribute("href"))
                .map_or_else(|| set_of(url), set_of);
            let mut out = Map::new();
            out.insert("odata.metadata".into(), json!(format!("{metadata}#{set}")));
            out.insert("value".into(), Value::Array(rows));
            if let Some(next) = root
                .children()
                .find(|n| el(n, "link") && n.attribute("rel") == Some("next"))
                .and_then(|l| l.attribute("href"))
            {
                out.insert(
                    "odata.nextLink".into(),
                    json!(resolve(next, xml_base, &folder(url))),
                );
            }
            Ok(Value::Object(out))
        }
        other => Err(format!(
            "an XML payload with a `{other}` root is not an OData feed"
        )),
    }
}

/// An Atom entry of a page read at `url`: its properties, its own URL (its `edit` link) and its
/// navigation links, each with the entry or the feed expanded in it, if any.
fn entity(
    entry: roxmltree::Node,
    xml_base: Option<&str>,
    url: &str,
    depth: usize,
) -> Result<Map<String, Value>, String> {
    if depth > MAX_NESTED {
        return Err(format!("entries are expanded more than {MAX_NESTED} deep"));
    }
    let mut out = properties(entry)?;
    let el = |n: &roxmltree::Node, name: &str| n.is_element() && n.tag_name().name() == name;
    let absolute = |href: &str| resolve(href, xml_base, &folder(url));
    for link in entry.children().filter(|n| el(n, "link")) {
        let (Some(rel), Some(href)) = (link.attribute("rel"), link.attribute("href")) else {
            continue;
        };
        if rel == "edit" || (rel == "self" && !out.contains_key("odata.id")) {
            out.insert("odata.id".into(), json!(absolute(href)));
            continue;
        }
        let Some(name) = rel.strip_prefix(RELATED) else {
            continue;
        };
        out.insert(format!("{name}@odata.navigationLinkUrl"), json!(absolute(href)));
        let Some(inline) = link.children().find(|n| el(n, "inline")) else {
            continue;
        };
        if let Some(feed) = inline.children().find(|n| el(n, "feed")) {
            let mut rows = Vec::new();
            for e in feed.children().filter(|n| el(n, "entry")) {
                rows.push(Value::Object(entity(e, xml_base, url, depth + 1)?));
            }
            out.insert(name.to_string(), Value::Array(rows));
            if let Some(next) = feed
                .children()
                .find(|n| el(n, "link") && n.attribute("rel") == Some("next"))
                .and_then(|l| l.attribute("href"))
            {
                out.insert(format!("{name}@odata.nextLink"), json!(absolute(next)));
            }
        } else if let Some(e) = inline.children().find(|n| el(n, "entry")) {
            out.insert(
                name.to_string(),
                Value::Object(entity(e, xml_base, url, depth + 1)?),
            );
        } else {
            // expanded, and nothing there
            let many = link.attribute("type").is_some_and(|t| t.contains("type=feed"));
            out.insert(name.to_string(), if many { json!([]) } else { Value::Null });
        }
    }
    Ok(out)
}

/// The value of a property's element: null, a boolean, the items of a collection, the
/// properties of a complex value, else its text.
fn property(p: roxmltree::Node, depth: usize) -> Result<Value, String> {
    if p.attribute((METADATA_NS, "null")) == Some("true") {
        return Ok(Value::Null);
    }
    if depth > MAX_NESTED {
        return Err(format!("values nest more than {MAX_NESTED} deep"));
    }
    let ty = p.attribute((METADATA_NS, "type")).unwrap_or("");
    let parts: Vec<roxmltree::Node> = p.children().filter(roxmltree::Node::is_element).collect();
    if ty.starts_with("Collection(") {
        let items: Result<Vec<Value>, String> = parts.into_iter().map(|c| property(c, depth + 1)).collect();
        return items.map(Value::Array);
    }
    if !parts.is_empty() || !(ty.is_empty() || ty.starts_with("Edm.")) {
        let mut out = Map::new();
        for c in parts {
            out.insert(c.tag_name().name().to_string(), property(c, depth + 1)?);
        }
        // a value of a type without properties here is a text (an enumeration's)
        return Ok(match p.text().map(str::trim) {
            Some(t) if out.is_empty() && !t.is_empty() => json!(t),
            _ => Value::Object(out),
        });
    }
    let text: String = p.children().filter_map(|c| c.text()).collect();
    Ok(match (ty, text.trim()) {
        ("Edm.Boolean", "true") => Value::Bool(true),
        ("Edm.Boolean", "false") => Value::Bool(false),
        _ => Value::String(text),
    })
}

/// The properties of an Atom entry (`m:properties` in its `content`, or directly in the entry
/// for a media entry).
fn properties(entry: roxmltree::Node) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    let is_props = |n: &roxmltree::Node| {
        n.is_element() && n.tag_name().name() == "properties" && n.tag_name().namespace() == Some(METADATA_NS)
    };
    let holders = entry
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "content")
        .flat_map(|c| c.children().filter(is_props))
        .chain(entry.children().filter(is_props));
    for props in holders {
        for p in props.children().filter(roxmltree::Node::is_element) {
            out.insert(p.tag_name().name().to_string(), property(p, 0)?);
        }
    }
    Ok(out)
}

/// A verbose JSON payload (`{"d": …}`) at `url` as JSON light; any other JSON as it is.
pub fn from_verbose(v: Value, url: &str) -> Value {
    if v.get("@odata.context").is_some() || v.get("odata.metadata").is_some() || v.get("value").is_some() {
        return v;
    }
    let Some(d) = v.get("d") else { return v };
    if let Some(sets) = d.get("EntitySets").and_then(Value::as_array) {
        let value: Vec<Value> = sets
            .iter()
            .filter_map(Value::as_str)
            .take(bicraft_data::m::navigate::MAX_ITEMS)
            .map(|s| json!({"name": s, "url": s, "kind": "EntitySet"}))
            .collect();
        return json!({"odata.metadata": format!("{}$metadata", base(url)), "value": value});
    }
    let (rows, next) = match d {
        Value::Array(a) => (a.clone(), None),
        Value::Object(o) => match o.get("results") {
            Some(Value::Array(a)) => (a.clone(), o.get("__next").and_then(Value::as_str)),
            _ => return v,
        },
        _ => return v,
    };
    let mut out = Map::new();
    out.insert(
        "odata.metadata".into(),
        json!(format!("{}$metadata#{}", folder(url), set_of(url))),
    );
    out.insert("value".into(), Value::Array(rows));
    if let Some(n) = next {
        out.insert("odata.nextLink".into(), json!(n));
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atom_feed_and_service() {
        let feed = r#"<?xml version="1.0" encoding="utf-8"?>
<feed xml:base="http://h/svc/" xmlns="http://www.w3.org/2005/Atom"
  xmlns:d="http://schemas.microsoft.com/ado/2007/08/dataservices"
  xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata">
  <title type="text">Products</title><link rel="self" title="Products" href="Products" />
  <entry><link rel="edit" title="Product" href="Products(1)" />
   <link rel="http://schemas.microsoft.com/ado/2007/08/dataservices/related/Category" href="Products(1)/Category"
    type="application/atom+xml;type=entry"><m:inline><entry><content><m:properties><d:ID>9</d:ID></m:properties></content></entry></m:inline></link>
   <link rel="http://schemas.microsoft.com/ado/2007/08/dataservices/related/Orders" href="Products(1)/Orders"
    type="application/atom+xml;type=feed"><m:inline><feed><entry><content><m:properties><d:ID>7</d:ID></m:properties></content></entry>
     <link rel="next" href="Orders?$skiptoken=7" /></feed></m:inline></link>
   <content type="application/xml"><m:properties>
    <d:ID m:type="Edm.Int32">1</d:ID><d:Name>Chai &amp; co</d:Name>
    <d:Ok m:type="Edm.Boolean">true</d:Ok><d:Note m:null="true" />
    <d:Addr m:type="NS.Address"><d:City>X</d:City></d:Addr>
    <d:Tags m:type="Collection(Edm.String)"><d:element>a</d:element><d:element>b</d:element></d:Tags>
  </m:properties></content></entry>
  <entry><m:properties><d:ID m:type="Edm.Int32">2</d:ID></m:properties></entry>
  <link rel="next" href="Products?$skiptoken=2" />
</feed>"#;
        let v = from_atom(feed.as_bytes(), "http://h/svc/Products").unwrap();
        assert_eq!(
            v,
            json!({
                "odata.metadata": "http://h/svc/$metadata#Products",
                "value": [
                    {"ID": "1", "Name": "Chai & co", "Ok": true, "Note": null, "Addr": {"City": "X"},
                     "Tags": ["a", "b"], "odata.id": "http://h/svc/Products(1)",
                     "Category@odata.navigationLinkUrl": "http://h/svc/Products(1)/Category",
                     "Category": {"ID": "9"},
                     "Orders@odata.navigationLinkUrl": "http://h/svc/Products(1)/Orders",
                     "Orders": [{"ID": "7"}], "Orders@odata.nextLink": "http://h/svc/Orders?$skiptoken=7"},
                    {"ID": "2"},
                ],
                "odata.nextLink": "http://h/svc/Products?$skiptoken=2",
            })
        );
        let svc = r#"<service xmlns="http://www.w3.org/2007/app" xmlns:atom="http://www.w3.org/2005/Atom">
  <workspace><atom:title>Default</atom:title>
  <collection href="Products"><atom:title>Products</atom:title></collection>
  <collection href="http://h/svc/Orders"><atom:title /></collection></workspace></service>"#;
        let v = from_atom(svc.as_bytes(), "http://h/svc").unwrap();
        assert_eq!(
            v,
            json!({"odata.metadata": "http://h/svc/$metadata", "value": [
                {"name": "Products", "url": "http://h/svc/Products", "kind": "EntitySet"},
                {"name": "Orders", "url": "http://h/svc/Orders", "kind": "EntitySet"},
            ]})
        );
        // an error in the middle of a feed is not the end of it
        let v = from_atom(
            br#"<feed xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata"><entry/>
                <m:error><m:code/><m:message>lost</m:message></m:error></feed>"#,
            "http://h/svc/A",
        )
        .unwrap();
        assert_eq!(v["error"]["message"], "lost");
        let deep = format!(
            "<feed><entry><content><m:properties xmlns:m=\"{METADATA_NS}\">{}</m:properties></content></entry></feed>",
            "<a>".repeat(60) + &"</a>".repeat(60)
        );
        assert!(from_atom(deep.as_bytes(), "http://h/").is_err());
        for bad in [
            "<x/>",
            "<feed>",
            "<!DOCTYPE feed [<!ENTITY a \"b\">]><feed/>",
            "\u{0}",
        ] {
            assert!(from_atom(bad.as_bytes(), "http://h/").is_err(), "{bad}");
        }
    }

    #[test]
    fn verbose_json() {
        let v = from_verbose(json!({"d": {"EntitySets": ["A", "B"]}}), "http://h/svc");
        assert_eq!(v["odata.metadata"], "http://h/svc/$metadata");
        assert_eq!(v["value"][1]["url"], "B");
        let v = from_verbose(
            json!({"d": {"results": [{"__metadata": {}, "ID": 1}], "__next": "http://h/svc/A?$skiptoken=1"}}),
            "http://h/svc/A?$top=5",
        );
        assert_eq!(v["odata.metadata"], "http://h/svc/$metadata#A");
        assert_eq!(v["value"][0]["ID"], 1);
        assert_eq!(v["odata.nextLink"], "http://h/svc/A?$skiptoken=1");
        let v = from_verbose(json!({"d": [{"ID": 2}]}), "http://h/svc/B");
        assert_eq!(v["value"][0]["ID"], 2);
        // JSON light and other shapes are left alone
        let light = json!({"value": [], "d": 1});
        assert_eq!(from_verbose(light.clone(), "http://h/"), light);
        assert_eq!(from_verbose(json!({"d": 1}), "http://h/"), json!({"d": 1}));
    }
}

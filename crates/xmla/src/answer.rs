//! The SOAP answers of an XML for Analysis endpoint ([MS-SSAS] 3.1.4.2.2.2 `DiscoverResponse`,
//! 3.1.4.3.2.2 `ExecuteResponse`) read into [`RemoteRows`]: the rowset ([MS-SSAS] 2.2.4.1.3,
//! `xmla-rs:rowset`) has its columns in its inline XML Schema (the `row` complex type, one
//! `xsd:element` per column with its `xsd` type and, in `sql:field`, the column's own name), then
//! one `row` element per row, one child element per column; a cell the row leaves out (its schema
//! element has `minOccurs="0"`) is null. An `Exception` anywhere in the answer, with the `Error`
//! elements of its `Messages` ([MS-SSAS] 2.2.4.1.5), and a SOAP fault (`soap:Fault`: its
//! `detail`'s `Error` elements when it has some, else its `faultstring`) become a catchable
//! `DataSource.Error`; an empty result ([MS-SSAS] 2.2.4.1.2) has no columns; any other unreadable
//! answer is a protocol error. The `xsd` types map to M types as docs/formats/xmla.md lists.
//!
//! The answer of a cube view's MDX query is a multidimensional data set instead ([MS-SSAS]
//! 2.2.4.1.4 `mddataset`, [`read_mddataset`]): its axes' tuples of members, then its non-empty
//! cells by ordinal.
//!
//! The answer is held whole (at most the connector's byte cap) and parsed without a DTD, its
//! node count capped by [`MAX_NODES`], its columns by [`MAX_COLUMNS`], its rows by the caller.
//!
//! Role: parse response

use base64::Engine;
use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteType, RemoteValue, ticks_below,
};
use roxmltree::Node;

/// How the connector names itself in its errors.
pub const PRODUCT: &str = "Analysis Services";
/// Most XML nodes of one answer (elements, attributes are not nodes, texts).
pub const MAX_NODES: u32 = 16_000_000;
/// Most columns of a rowset.
pub const MAX_COLUMNS: usize = 10_000;

const NS_SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const NS_XSD: &str = "http://www.w3.org/2001/XMLSchema";
const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const NS_SQL: &str = "urn:schemas-microsoft-com:xml-sql";
const NS_EXCEPTION: &str = "urn:schemas-microsoft-com:xml-analysis:exception";

fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// The error the server reports: a catchable `DataSource.Error`.
fn refused(message: String) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {message}"))
}

fn short(s: &str, n: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", s.get(..i).unwrap_or(s)),
        None => s.to_string(),
    }
}

/// The first child element of `n` with the local name `name`.
fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

/// The descendant element of `n` with the local name `name` nearest the top, at most `depth`
/// levels down.
fn find<'a, 'i>(n: Node<'a, 'i>, name: &str, depth: usize) -> Option<Node<'a, 'i>> {
    let mut level: Vec<Node<'a, 'i>> = vec![n];
    for _ in 0..depth {
        let mut next = Vec::new();
        for p in level {
            for c in p.children().filter(Node::is_element) {
                if c.tag_name().name() == name {
                    return Some(c);
                }
                next.push(c);
            }
        }
        level = next;
    }
    None
}

/// The text of the error elements under `n` (`Error` elements with a `Description`, [MS-SSAS]
/// 2.2.4.1.5.2.2), with their codes.
fn errors(n: Node<'_, '_>) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for e in n
        .descendants()
        .filter(|e| e.is_element() && e.tag_name().name() == "Error")
        .take(8)
    {
        let text = e.attribute("Description").unwrap_or_default();
        if text.trim().is_empty() {
            continue;
        }
        out.push(match e.attribute("ErrorCode") {
            Some(code) if !code.trim().is_empty() => {
                format!("{} (error code {})", short(text, 2000), short(code, 20))
            }
            _ => short(text, 2000),
        });
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// The error of a `soap:Fault`: its `detail` errors, else its `faultstring`.
fn fault(f: Node<'_, '_>) -> ConnectError {
    if let Some(e) = child(f, "detail").and_then(errors) {
        return refused(e);
    }
    let text = child(f, "faultstring")
        .and_then(|s| s.text())
        .map(|s| short(s, 2000))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "the server reported a fault without a message".into());
    refused(text)
}

/// The column name an element name stands for, when the schema gives no `sql:field`: `_xHHHH_`
/// escapes decoded (the escape of characters an XML name cannot hold, `[` or a space, in the
/// mapping of SQL identifiers to XML names of ISO/IEC 9075-14).
pub fn decode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(i) = rest.find("_x") {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let code = tail
            .get(2..6)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .filter(|_| tail.as_bytes().get(6) == Some(&b'_'))
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32);
        match code {
            Some(c) => {
                out.push(c);
                rest = tail.get(7..).unwrap_or_default();
            }
            None => {
                out.push_str("_x");
                rest = tail.get(2..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// The M type of an `xsd` type name (without its prefix); `None` when the schema gives none.
fn column_type(xsd: Option<&str>) -> RemoteType {
    match xsd.map(|t| t.rsplit(':').next().unwrap_or(t)) {
        Some("string" | "normalizedString" | "token" | "anyURI" | "duration" | "QName") => RemoteType::Text,
        Some("boolean") => RemoteType::Logical,
        Some("byte") => RemoteType::Int8,
        Some("unsignedByte" | "short") => RemoteType::Int16,
        Some("unsignedShort") => RemoteType::Int32,
        Some("int") => RemoteType::Int32,
        Some("unsignedInt" | "long" | "integer") => RemoteType::Int64,
        Some("unsignedLong" | "decimal") => RemoteType::Decimal,
        Some("float") => RemoteType::Single,
        Some("double") => RemoteType::Double,
        Some("dateTime") => RemoteType::DateTime,
        Some("date") => RemoteType::Date,
        Some("time") => RemoteType::Time,
        Some("base64Binary" | "hexBinary") => RemoteType::Binary,
        // a column without a type (a DAX column of mixed values, xsd:anyType): each cell's
        // `xsi:type` types it
        _ => RemoteType::Any,
    }
}

/// A cell's text as a value of `ty` (`xsi` the cell's own type, for an untyped column).
pub fn value(text: &str, ty: RemoteType, xsi: Option<&str>) -> Result<RemoteValue, String> {
    let ty = match (ty, xsi) {
        (RemoteType::Any, Some(t)) => column_type(Some(t)),
        (RemoteType::Any, None) => RemoteType::Text,
        (t, _) => t,
    };
    let t = text.trim();
    let bad = || format!("unexpected {ty:?} value `{}`", short(t, 40));
    Ok(match ty {
        RemoteType::Text | RemoteType::Any | RemoteType::Record | RemoteType::Table => {
            RemoteValue::Text(text.to_string())
        }
        RemoteType::Logical => match t {
            "true" | "1" => RemoteValue::Logical(true),
            "false" | "0" => RemoteValue::Logical(false),
            _ => return Err(bad()),
        },
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => RemoteValue::Int(
            t.strip_prefix('+')
                .unwrap_or(t)
                .parse::<i64>()
                .map_err(|_| bad())?,
        ),
        RemoteType::Single | RemoteType::Double => RemoteValue::Double(match t {
            "NaN" => f64::NAN,
            "INF" | "+INF" => f64::INFINITY,
            "-INF" => f64::NEG_INFINITY,
            _ => t.parse::<f64>().ok().filter(|x| x.is_finite()).ok_or_else(bad)?,
        }),
        RemoteType::Decimal => {
            let digits = t.strip_prefix(['-', '+']).unwrap_or(t);
            let ok = !digits.is_empty()
                && digits.len() <= 80
                && digits.bytes().filter(|b| *b == b'.').count() <= 1
                && digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && digits.bytes().any(|b| b.is_ascii_digit());
            if !ok {
                return Err(bad());
            }
            RemoteValue::Decimal(t.strip_prefix('+').unwrap_or(t).to_string())
        }
        RemoteType::DateTime => {
            let (d, clock) = t.split_once('T').ok_or_else(bad)?;
            let (year, month, day) = date(d).ok_or_else(bad)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: time(clock.strip_suffix('Z').unwrap_or(clock)).ok_or_else(bad)?,
            }
            .finer(ticks_below(clock))
        }
        RemoteType::Date => {
            let (year, month, day) = date(t.strip_suffix('Z').unwrap_or(t)).ok_or_else(bad)?;
            RemoteValue::Date { year, month, day }
        }
        RemoteType::Time => RemoteValue::Time {
            millis: time(t.strip_suffix('Z').unwrap_or(t)).ok_or_else(bad)?,
        }
        .finer(ticks_below(t)),
        RemoteType::Binary => {
            let compact: String = t.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            let bytes = if xsi.is_some_and(|x| x.ends_with("hexBinary")) {
                hex(&compact).ok_or_else(bad)?
            } else {
                base64::engine::general_purpose::STANDARD
                    .decode(compact.as_bytes())
                    .map_err(|_| bad())?
            };
            RemoteValue::Binary(bytes)
        }
        RemoteType::DateTimeZone => return Err(bad()),
    })
}

fn hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok()))
        .collect()
}

fn num<T: std::str::FromStr>(s: &str, len: usize) -> Option<T> {
    if s.len() != len || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `YYYY-MM-DD`, years 1 to 9999.
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.split('-');
    let y: i32 = num(it.next()?, 4)?;
    let m: u8 = num(it.next()?, 2)?;
    let d: u8 = num(it.next()?, 2)?;
    if it.next().is_some() || y < 1 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// `hh:mm:ss[.fffffff]`: milliseconds since midnight (finer digits truncated).
fn time(s: &str) -> Option<u32> {
    let (hms, frac) = match s.split_once('.') {
        Some((c, f)) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => (c, f),
        Some(_) => return None,
        None => (s, ""),
    };
    let mut it = hms.split(':');
    let h: u32 = num(it.next()?, 2)?;
    let m: u32 = num(it.next()?, 2)?;
    let sec: u32 = num(it.next()?, 2)?;
    if it.next().is_some() || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let ms: u32 = format!("{frac:0<3}").get(..3)?.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// A column of the rowset's schema: its element name and its column.
struct Col {
    element: String,
    column: RemoteColumn,
}

/// The columns of the `row` complex type of the rowset's inline schema.
fn schema(root: Node<'_, '_>) -> Result<Vec<Col>, ConnectError> {
    let Some(schema) = root.children().find(|c| {
        c.is_element() && c.tag_name().name() == "schema" && c.tag_name().namespace() == Some(NS_XSD)
    }) else {
        return Err(protocol("the rowset has no XML Schema"));
    };
    let Some(row) = schema.children().find(|c| {
        c.is_element() && c.tag_name().name() == "complexType" && c.attribute("name") == Some("row")
    }) else {
        return Err(protocol("the rowset's schema has no `row` type"));
    };
    let mut out: Vec<Col> = Vec::new();
    // the elements of its sequence (or `all`), at most two levels down
    let elements = row.children().filter(Node::is_element).flat_map(|g| {
        g.children()
            .filter(|e| e.is_element() && e.tag_name().name() == "element")
    });
    for e in elements {
        if out.len() >= MAX_COLUMNS {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: the rowset has more than {MAX_COLUMNS} columns"),
            ));
        }
        let Some(element) = e.attribute("name").filter(|n| !n.is_empty()) else {
            return Err(protocol("a column of the rowset's schema has no name"));
        };
        let name = match e.attribute((NS_SQL, "field")) {
            Some(f) if !f.is_empty() => f.to_string(),
            _ => decode_name(element),
        };
        // a column whose type is a simple type of its own (`xsd:simpleType` with a restriction)
        let ty = e.attribute("type").or_else(|| {
            e.descendants()
                .find(|r| r.is_element() && r.tag_name().name() == "restriction")
                .and_then(|r| r.attribute("base"))
        });
        let ty = column_type(ty);
        out.push(Col {
            element: element.to_string(),
            column: RemoteColumn {
                name,
                ty,
                comparable: false,
                padded_text: false,
                binary_collation: None,
            },
        });
    }
    Ok(out)
}

/// The answer as an XML document, without a DTD and at most [`MAX_NODES`] nodes.
fn document(bytes: &[u8]) -> Result<roxmltree::Document<'_>, ConnectError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| protocol("the answer is not UTF-8 text"))?
        .trim_start_matches('\u{feff}');
    if !bicraft_opc::xml_fits(text) {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the answer has too many XML attributes or namespaces"),
        ));
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..roxmltree::ParsingOptions::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opts).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: the answer has more than {MAX_NODES} XML nodes"),
        ),
        e => protocol(format!("the answer is not XML: {}", short(&e.to_string(), 200))),
    })?;
    Ok(doc)
}

/// The result element of a `DiscoverResponse` or `ExecuteResponse` (`return`'s first element,
/// `None` when it has none); a fault or an exception anywhere is a `DataSource` error.
fn result<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> Result<Option<Node<'a, 'i>>, ConnectError> {
    let envelope = doc.root_element();
    if envelope.tag_name().name() != "Envelope" || envelope.tag_name().namespace() != Some(NS_SOAP) {
        return Err(protocol("the answer is not a SOAP envelope"));
    }
    let Some(body) = child(envelope, "Body") else {
        return Err(protocol("the SOAP envelope has no body"));
    };
    if let Some(f) = child(body, "Fault") {
        return Err(fault(f));
    }
    // DiscoverResponse/return/root or ExecuteResponse/return/root
    let Some(ret) = find(body, "return", 2) else {
        return Err(protocol("the answer has no `return` element"));
    };
    let Some(root) = ret.children().find(Node::is_element) else {
        return Ok(None);
    };
    // an exception may come at any point of the answer, the server closing the elements open
    // there ([MS-SSAS] 2.2.4.1.5.1)
    if doc.descendants().any(|n| {
        n.is_element() && n.tag_name().name() == "Exception" && n.tag_name().namespace() == Some(NS_EXCEPTION)
    }) {
        let message = errors(doc.root_element())
            .unwrap_or_else(|| "the server reported an exception without a message".into());
        return Err(refused(message));
    }
    if root.tag_name().name() != "root" {
        return Err(protocol(format!(
            "the result is a `{}`, not a rowset or a data set",
            short(root.tag_name().name(), 40)
        )));
    }
    Ok(Some(root))
}

/// Reads an answer: the rowset of a `DiscoverResponse` or `ExecuteResponse` (with `Content`
/// `SchemaData` or `Schema`), at most `max_rows` rows (more is [`ConnectErrorKind::Limit`]); an
/// empty result has no columns. A fault or an exception is a `DataSource` error.
pub fn read_answer(bytes: &[u8], max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let doc = document(bytes)?;
    let Some(root) = result(&doc)? else {
        return Ok(RemoteRows {
            columns: Vec::new(),
            rows: Vec::new(),
        });
    };
    let has_schema = root
        .children()
        .any(|c| c.is_element() && c.tag_name().name() == "schema");
    if !has_schema {
        // an empty result ([MS-SSAS] 2.2.4.1.2): no rowset
        return Ok(RemoteRows {
            columns: Vec::new(),
            rows: Vec::new(),
        });
    }
    let cols = schema(root)?;
    let mut rows: Vec<Vec<RemoteValue>> = Vec::new();
    for r in root
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "row")
    {
        if rows.len() >= max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: the answer has more than {max_rows} rows"),
            ));
        }
        let mut row = vec![RemoteValue::Null; cols.len()];
        for cell in r.children().filter(Node::is_element) {
            let name = cell.tag_name().name();
            let Some(i) = cols.iter().position(|c| c.element == name) else {
                return Err(protocol(format!(
                    "a row has the cell `{}`, which the schema does not declare",
                    short(name, 60)
                )));
            };
            if cell.attribute((NS_XSI, "nil")) == Some("true") {
                continue;
            }
            let (Some(slot), Some(col)) = (row.get_mut(i), cols.get(i)) else {
                continue;
            };
            let text: String = cell
                .children()
                .filter(Node::is_text)
                .filter_map(|t| t.text())
                .collect();
            *slot = value(&text, col.column.ty, cell.attribute((NS_XSI, "type")))
                .map_err(|e| protocol(format!("column `{}`: {e}", short(&col.column.name, 60))))?;
        }
        rows.push(row);
    }
    Ok(RemoteRows {
        columns: cols.into_iter().map(|c| c.column).collect(),
        rows,
    })
}

/// A member of a tuple of a data set's axis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// `UName`.
    pub unique_name: String,
    /// `Caption`.
    pub caption: String,
}

/// A cell of a data set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    /// `Value`'s text and its `xsi:type`.
    Value { text: String, xsi: Option<String> },
    /// The cell's error ([MS-SSAS] 2.2.4.1.5.2.2), its description.
    Error(String),
}

/// A multidimensional data set: axis 0's tuples, axis 1's (`None` when the query has no axis 1)
/// and the cells present, by ordinal (`row × axis 0's tuple count + column`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataSet {
    pub columns: Vec<Vec<Member>>,
    pub rows: Option<Vec<Vec<Member>>>,
    pub cells: std::collections::HashMap<u64, Cell>,
}

fn text_of(n: Node<'_, '_>) -> String {
    n.children()
        .filter(Node::is_text)
        .filter_map(|t| t.text())
        .collect()
}

/// The tuples of an axis (its `Tuples`' `Tuple` elements, each a list of `Member`s), at most
/// `max` (more is a limit error naming `what`).
fn tuples(axis: Node<'_, '_>, max: usize, what: &str) -> Result<Vec<Vec<Member>>, ConnectError> {
    let mut out: Vec<Vec<Member>> = Vec::new();
    let Some(list) = child(axis, "Tuples") else {
        return Ok(out);
    };
    for t in list
        .children()
        .filter(|t| t.is_element() && t.tag_name().name() == "Tuple")
    {
        if out.len() >= max {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: the answer has more than {max} {what}"),
            ));
        }
        let mut members = Vec::new();
        for m in t
            .children()
            .filter(|m| m.is_element() && m.tag_name().name() == "Member")
        {
            members.push(Member {
                unique_name: child(m, "UName").map(text_of).unwrap_or_default(),
                caption: child(m, "Caption").map(text_of).unwrap_or_default(),
            });
        }
        out.push(members);
    }
    Ok(out)
}

/// Reads the answer of an MDX query asked as a multidimensional data set ([MS-SSAS] 2.2.4.1.4):
/// axis 0 at most [`MAX_COLUMNS`] tuples, axis 1 at most `max_rows` (more is
/// [`ConnectErrorKind::Limit`]), each cell's ordinal within the axes. A fault or an exception is
/// a `DataSource` error; an answer that is not a data set is a protocol error.
pub fn read_mddataset(bytes: &[u8], max_rows: usize) -> Result<DataSet, ConnectError> {
    let doc = document(bytes)?;
    let Some(root) = result(&doc)? else {
        return Err(protocol("the query returned no data set"));
    };
    let Some(axes) = child(root, "Axes") else {
        return Err(protocol("the query's answer is not a data set (it has no axes)"));
    };
    let mut set = DataSet::default();
    let mut seen0 = false;
    for axis in axes
        .children()
        .filter(|a| a.is_element() && a.tag_name().name() == "Axis")
    {
        match axis.attribute("name") {
            Some("Axis0") if !seen0 => {
                set.columns = tuples(axis, MAX_COLUMNS, "columns")?;
                seen0 = true;
            }
            Some("Axis1") if set.rows.is_none() => set.rows = Some(tuples(axis, max_rows, "rows")?),
            Some("SlicerAxis") => {}
            Some(other) => {
                return Err(protocol(format!(
                    "the data set has an unexpected axis `{}`",
                    short(other, 40)
                )));
            }
            None => return Err(protocol("an axis of the data set has no name")),
        }
    }
    if !seen0 {
        return Err(protocol("the data set has no axis 0"));
    }
    let row_count = set.rows.as_ref().map_or(1, Vec::len);
    let cells = u64::try_from(set.columns.len())
        .ok()
        .zip(u64::try_from(row_count).ok())
        .and_then(|(c, r)| c.checked_mul(r))
        .ok_or_else(|| protocol("the data set's cell count overflows"))?;
    if let Some(data) = child(root, "CellData") {
        for c in data
            .children()
            .filter(|c| c.is_element() && c.tag_name().name() == "Cell")
        {
            let ordinal = c
                .attribute("CellOrdinal")
                .and_then(|o| o.trim().parse::<u64>().ok())
                .filter(|o| *o < cells)
                .ok_or_else(|| protocol("a cell of the data set has no ordinal within its axes"))?;
            let Some(v) = child(c, "Value") else {
                continue;
            };
            let cell = match child(v, "Error") {
                Some(e) => {
                    let text = child(e, "Description")
                        .map(text_of)
                        .or_else(|| e.attribute("Description").map(str::to_string))
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| "a cell holds an error without a message".into());
                    Cell::Error(short(&text, 2000))
                }
                None => Cell::Value {
                    text: text_of(v),
                    xsi: v.attribute((NS_XSI, "type")).map(str::to_string),
                },
            };
            if set.cells.insert(ordinal, cell).is_some() {
                return Err(protocol(format!("the data set has cell {ordinal} twice")));
            }
        }
    }
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENV: &str = r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body>"#;
    const END: &str = "</soap:Body></soap:Envelope>";

    fn execute(root: &str) -> String {
        format!(
            r#"{ENV}<ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return>{root}</return></ExecuteResponse>{END}"#
        )
    }

    #[test]
    fn rowset_types_names_and_nulls() {
        let root = r#"<root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql">
<xsd:schema targetNamespace="urn:schemas-microsoft-com:xml-analysis:rowset"><xsd:complexType name="row"><xsd:sequence>
<xsd:element name="Sales_x005B_Region_x005D_" sql:field="Sales[Region]" type="xsd:string" minOccurs="0"/>
<xsd:element name="_x005B_Total_x005D_" type="xsd:double" minOccurs="0"/>
<xsd:element name="n" type="xsd:long" minOccurs="0"/>
<xsd:element name="d" type="xsd:decimal" minOccurs="0"/>
<xsd:element name="at" type="xsd:dateTime" minOccurs="0"/>
<xsd:element name="ok" type="xsd:boolean" minOccurs="0"/>
<xsd:element name="v" minOccurs="0"/>
</xsd:sequence></xsd:complexType></xsd:schema>
<row><Sales_x005B_Region_x005D_>Nord &amp; Est</Sales_x005B_Region_x005D_><_x005B_Total_x005D_>1.5E3</_x005B_Total_x005D_><n>-9007199254740993</n><d>12.3400</d><at>2026-01-05T10:20:30.125</at><ok>true</ok><v xsi:type="xsd:long">7</v></row>
<row><_x005B_Total_x005D_>INF</_x005B_Total_x005D_><v xsi:type="xsd:string">x</v></row>
</root>"#;
        let rows = read_answer(execute(root).as_bytes(), 10).unwrap();
        let names: Vec<&str> = rows.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Sales[Region]", "[Total]", "n", "d", "at", "ok", "v"]);
        assert_eq!(rows.columns[6].ty, RemoteType::Any);
        assert_eq!(rows.rows[0][0], RemoteValue::Text("Nord & Est".into()));
        assert_eq!(rows.rows[0][1], RemoteValue::Double(1500.0));
        assert_eq!(rows.rows[0][2], RemoteValue::Int(-9_007_199_254_740_993));
        assert_eq!(rows.rows[0][3], RemoteValue::Decimal("12.3400".into()));
        assert_eq!(
            rows.rows[0][4],
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_125
            }
        );
        assert_eq!(rows.rows[0][6], RemoteValue::Int(7));
        assert_eq!(rows.rows[1][0], RemoteValue::Null);
        assert_eq!(rows.rows[1][1], RemoteValue::Double(f64::INFINITY));
        assert_eq!(rows.rows[1][6], RemoteValue::Text("x".into()));
        let e = read_answer(execute(root).as_bytes(), 1).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    }

    #[test]
    fn faults_and_exceptions_are_data_source_errors() {
        let f = format!(
            r#"{ENV}<soap:Fault><faultcode>XMLAnalysisError.0xc10a0004</faultcode><faultstring>outer</faultstring><detail><Error ErrorCode="3238658052" Description="Query (1, 10) The syntax for 'x' is incorrect." Source="fake"/></detail></soap:Fault>{END}"#
        );
        let e = read_answer(f.as_bytes(), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(
            e.message.contains("syntax for 'x'") && e.message.contains("3238658052"),
            "{e:?}"
        );
        let x = execute(
            r#"<root xmlns="urn:schemas-microsoft-com:xml-analysis:empty"><Exception xmlns="urn:schemas-microsoft-com:xml-analysis:exception"/><Messages xmlns="urn:schemas-microsoft-com:xml-analysis:exception"><Error ErrorCode="1" Description="The database does not exist."/></Messages></root>"#,
        );
        let e = read_answer(x.as_bytes(), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(e.message.contains("does not exist"), "{e:?}");
        // after rows, the elements open there closed
        let mid = execute(
            r#"<root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="a" type="xsd:long"/></xsd:sequence></xsd:complexType></xsd:schema><row><a>1</a></row><row><Exception xmlns="urn:schemas-microsoft-com:xml-analysis:exception"/></row><Messages xmlns="urn:schemas-microsoft-com:xml-analysis:exception"><Error ErrorCode="2" Description="Memory error: the query ran out of memory."/></Messages></root>"#,
        );
        let e = read_answer(mid.as_bytes(), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
        assert!(e.message.contains("ran out of memory"), "{e:?}");
        for bad in [
            "",
            "<a/>",
            "not xml",
            "<!DOCTYPE x [<!ENTITY a \"b\">]><x/>",
            &format!("{ENV}{END}"),
        ] {
            let e = read_answer(bad.as_bytes(), 10).unwrap_err();
            assert_eq!(e.kind, ConnectErrorKind::Network, "{bad}: {e:?}");
        }
    }

    #[test]
    fn names_and_values() {
        assert_eq!(decode_name("_x005B_A_x0020_B_x005D_"), "[A B]");
        assert_eq!(decode_name("a_xZZ_b_x"), "a_xZZ_b_x");
        assert_eq!(
            value("0001-01-01", RemoteType::Date, None).unwrap(),
            RemoteValue::Date {
                year: 1,
                month: 1,
                day: 1
            }
        );
        assert_eq!(
            value("AQI=", RemoteType::Binary, None).unwrap(),
            RemoteValue::Binary(vec![1, 2])
        );
        for (bad, t) in [
            ("1.5", RemoteType::Int64),
            ("2026-13-01T00:00:00", RemoteType::DateTime),
            ("2026-01-01T24:00:00", RemoteType::DateTime),
            ("1e5", RemoteType::Decimal),
            ("yes", RemoteType::Logical),
            ("1e999", RemoteType::Double),
            ("%%", RemoteType::Binary),
        ] {
            assert!(value(bad, t, None).is_err(), "{bad} {t:?}");
        }
    }
}

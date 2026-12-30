//! A scripted XML for Analysis endpoint on 127.0.0.1 for tests (feature `fake-server`): it reads
//! each `POST` as `msmdpump.dll` does (a SOAP `Discover` or `Execute` envelope, the credential in
//! `Authorization`), refuses a wrong or missing credential with HTTP 401, and answers what the
//! script gives: a rowset (its inline schema, then its rows; the schema alone when the request
//! asks for `Content` `Schema`), a SOAP fault with HTTP 500, an exception inside the result, any
//! raw answer, rows that never end, or headers and then silence. Written for these tests from
//! [MS-SSAS]; no real Analysis Services server is involved.
//!
//! [`Cube`] is a small synthetic cube the script may answer from: the schema rowsets of its
//! database (`MDSCHEMA_CUBES`, `_DIMENSIONS`, `_LEVELS`, `_MEASURES`) and the MDX queries the
//! connector writes for its views (the shapes of `crate::cube::plan` only, evaluated over the
//! cube's facts with sums, `NON EMPTY` and MDX's case-insensitive caption comparison), answered
//! as multidimensional data sets.
//!
//! As an AtScale XMLA endpoint (its URL [`FakeServer::atscale_url`], `/xmla/default`, and a
//! [`Script::bearer`] or [`Script::basic`] sign-in), the cube also answers the `SELECT <columns>
//! FROM $system.<rowset>` statements of AtScale's Data Catalog API with the same rowsets, over
//! all its views (each row naming its `CUBE_NAME`), as AtScale documents them unrestricted.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;

/// One request as the server read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// `Discover` or `Execute`.
    pub method: String,
    /// The `SOAPAction` header.
    pub soap_action: String,
    /// The `X-Transport-Caps-Negotiation-Flags` header.
    pub negotiation: String,
    /// A `Discover`'s `RequestType`.
    pub request_type: String,
    /// An `Execute`'s `Command/Statement`.
    pub statement: String,
    /// The `PropertyList`, in order.
    pub properties: Vec<(String, String)>,
    /// A `Discover`'s `RestrictionList`, in order.
    pub restrictions: Vec<(String, String)>,
}

impl Request {
    /// The value of the property `name` (empty when absent).
    pub fn property(&self, name: &str) -> &str {
        self.properties
            .iter()
            .find(|(n, _)| n == name)
            .map_or("", |(_, v)| v.as_str())
    }

    /// The value of the restriction `name` (empty when absent).
    pub fn restriction(&self, name: &str) -> &str {
        self.restrictions
            .iter()
            .find(|(n, _)| n == name)
            .map_or("", |(_, v)| v.as_str())
    }
}

/// What the server answers to one request.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Columns (name, `xsd` type or none) and rows (a missing cell is `None`).
    Rowset {
        columns: Vec<(String, Option<String>)>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// A SOAP fault (HTTP 500) with one error.
    Fault { code: u32, text: String },
    /// HTTP 200 with an exception and its error inside the result.
    Exception { text: String },
    /// Any status and body.
    Raw { status: u16, body: String },
    /// The rowset's start, then the same row again and again until the client hangs up.
    Endless {
        columns: Vec<(String, Option<String>)>,
        row: Vec<Option<String>>,
    },
    /// The headers of a 200, then nothing until the client hangs up.
    Stall,
}

impl Reply {
    /// `columns` as `(name, xsd type)`, then `rows` (every cell present).
    pub fn rowset(columns: &[(&str, &str)], rows: &[Vec<&str>]) -> Self {
        Reply::Rowset {
            columns: columns
                .iter()
                .map(|(n, t)| (n.to_string(), (!t.is_empty()).then(|| t.to_string())))
                .collect(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| Some(c.to_string())).collect())
                .collect(),
        }
    }
}

/// Answers a request.
pub type Answer = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

/// The credential the server lets in and its answers.
#[derive(Clone)]
pub struct Script {
    /// The `Authorization` header expected (`None`: anonymous requests are let in).
    pub authorization: Option<String>,
    pub answer: Answer,
}

impl Script {
    /// A server letting in HTTP Basic `user` / `password`.
    pub fn basic(user: &str, password: &str, answer: Answer) -> Self {
        let pair = format!("{user}:{password}");
        Self {
            authorization: Some(format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(pair.as_bytes())
            )),
            answer,
        }
    }

    /// A server letting in the bearer token `token`.
    pub fn bearer(token: &str, answer: Answer) -> Self {
        Self {
            authorization: Some(format!("Bearer {token}")),
            answer,
        }
    }
}

/// One request the server saw.
#[derive(Debug, Clone)]
pub struct Seen {
    pub request: Request,
    /// Whether its credential was right.
    pub authorized: bool,
    /// The request's path.
    pub path: String,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The endpoint's URL as a query writes it (`https://`; the tests turn encryption off).
    pub fn url(&self) -> String {
        format!("https://127.0.0.1:{}/olap/msmdpump.dll", self.port)
    }

    /// The endpoint's URL as an AtScale XMLA endpoint (`/xmla/<organization>`, its organization
    /// `default`).
    pub fn atscale_url(&self) -> String {
        format!("https://127.0.0.1:{}/xmla/default", self.port)
    }

    pub fn seen(&self) -> Vec<Seen> {
        match self.seen.lock() {
            Ok(s) => s.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }
}

/// Starts a server answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s2 = Arc::clone(&seen);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (script.clone(), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

/// The request an envelope holds.
fn parse(body: &str, soap_action: &str, negotiation: &str) -> Request {
    let mut r = Request {
        soap_action: soap_action.to_string(),
        negotiation: negotiation.to_string(),
        ..Request::default()
    };
    let Ok(doc) = roxmltree::Document::parse(body) else {
        return r;
    };
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        let text = || n.text().unwrap_or_default().to_string();
        match n.tag_name().name() {
            "Discover" | "Execute" => r.method = n.tag_name().name().to_string(),
            "RequestType" => r.request_type = text(),
            "Statement" => r.statement = text(),
            _ => {}
        }
        if n.parent_element()
            .is_some_and(|p| p.tag_name().name() == "PropertyList")
        {
            r.properties.push((n.tag_name().name().to_string(), text()));
        }
        if n.parent_element()
            .is_some_and(|p| p.tag_name().name() == "RestrictionList")
        {
            r.restrictions.push((n.tag_name().name().to_string(), text()));
        }
    }
    r
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Vec<Seen>>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        loop {
            let mut l = String::new();
            if r.read_line(&mut l)? == 0 || l.trim().is_empty() || headers.len() > 100 {
                break;
            }
            if let Some((n, v)) = l.split_once(':') {
                headers.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
            }
        }
        let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let len = header("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(16 << 20);
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let request = parse(
            &String::from_utf8_lossy(&body),
            &header("soapaction").unwrap_or_default(),
            &header("x-transport-caps-negotiation-flags").unwrap_or_default(),
        );
        let authorized = header("authorization") == script.authorization;
        let reply = if authorized {
            (script.answer)(&request)
        } else {
            Reply::Raw {
                status: 401,
                body: "Unauthorized".into(),
            }
        };
        let schema_only = request.property("Content") == "Schema";
        match seen.lock() {
            Ok(mut s) => s.push(Seen {
                request,
                authorized,
                path,
            }),
            Err(p) => p.into_inner().push(Seen {
                request,
                authorized,
                path,
            }),
        }
        if !send(&mut out, &reply, schema_only)? {
            return Ok(());
        }
    }
}

fn escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The XML name of a column: characters a name cannot hold as `_xHHHH_`.
fn element(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_alphabetic() || c == '_' || (i > 0 && (c.is_ascii_digit() || c == '-' || c == '.')) {
            out.push(c);
        } else {
            out.push_str(&format!("_x{:04X}_", u32::from(c)));
        }
    }
    out
}

const ENVELOPE: &str = "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body>";
const END: &str = "</soap:Body></soap:Envelope>";

/// The start of a rowset answer: the envelope, the response and the schema.
fn head(columns: &[(String, Option<String>)]) -> String {
    let mut s = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>{ENVELOPE}<ExecuteResponse xmlns=\"urn:schemas-microsoft-com:xml-analysis\"><return>\
         <root xmlns=\"urn:schemas-microsoft-com:xml-analysis:rowset\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:sql=\"urn:schemas-microsoft-com:xml-sql\">\
         <xsd:schema targetNamespace=\"urn:schemas-microsoft-com:xml-analysis:rowset\" elementFormDefault=\"qualified\">\
         <xsd:element name=\"root\"><xsd:complexType><xsd:sequence minOccurs=\"0\" maxOccurs=\"unbounded\">\
         <xsd:element name=\"row\" type=\"row\"/></xsd:sequence></xsd:complexType></xsd:element>\
         <xsd:complexType name=\"row\"><xsd:sequence>"
    );
    for (name, ty) in columns {
        s.push_str(&format!(
            "<xsd:element minOccurs=\"0\" name=\"{}\" sql:field=\"{}\"{}/>",
            element(name),
            escape(name),
            ty.as_ref().map(|t| format!(" type=\"{t}\"")).unwrap_or_default()
        ));
    }
    s.push_str("</xsd:sequence></xsd:complexType></xsd:schema>");
    s
}

fn row(columns: &[(String, Option<String>)], cells: &[Option<String>]) -> String {
    let mut s = String::from("<row>");
    for ((name, _), cell) in columns.iter().zip(cells) {
        if let Some(v) = cell {
            let e = element(name);
            s.push_str(&format!("<{e}>{}</{e}>", escape(v)));
        }
    }
    s.push_str("</row>");
    s
}

const TAIL: &str = "</root></return></ExecuteResponse></soap:Body></soap:Envelope>";

/// Writes `reply`; false when the connection is to be closed after it.
fn send(out: &mut TcpStream, reply: &Reply, schema_only: bool) -> std::io::Result<bool> {
    let fixed = |out: &mut TcpStream, status: u16, body: &str| -> std::io::Result<bool> {
        out.write_all(
            format!(
                "HTTP/1.1 {status} {}\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: {}\r\n{}\r\n",
                if status == 200 { "OK" } else { "Error" },
                body.len(),
                if status == 401 {
                    "WWW-Authenticate: Basic realm=\"fake\"\r\n"
                } else {
                    ""
                }
            )
            .as_bytes(),
        )?;
        out.write_all(body.as_bytes())?;
        Ok(true)
    };
    let open = "HTTP/1.1 200 OK\r\nContent-Type: text/xml; charset=utf-8\r\nConnection: close\r\n\r\n";
    match reply {
        Reply::Rowset { columns, rows } => {
            let mut body = head(columns);
            if !schema_only {
                for r in rows {
                    body.push_str(&row(columns, r));
                }
            }
            body.push_str(TAIL);
            fixed(out, 200, &body)
        }
        Reply::Fault { code, text } => fixed(
            out,
            500,
            &format!(
                "{ENVELOPE}<soap:Fault xmlns=\"http://schemas.xmlsoap.org/soap/envelope/\"><faultcode>XMLAnalysisError.0x{code:08x}</faultcode>\
                 <faultstring>{}</faultstring><detail><Error ErrorCode=\"{code}\" Description=\"{}\" Source=\"fake\" HelpFile=\"\"/></detail></soap:Fault>{END}",
                escape(text),
                escape(text)
            ),
        ),
        Reply::Exception { text } => fixed(
            out,
            200,
            &format!(
                "{ENVELOPE}<ExecuteResponse xmlns=\"urn:schemas-microsoft-com:xml-analysis\"><return><root xmlns=\"urn:schemas-microsoft-com:xml-analysis:empty\">\
                 <Exception xmlns=\"urn:schemas-microsoft-com:xml-analysis:exception\"/><Messages xmlns=\"urn:schemas-microsoft-com:xml-analysis:exception\">\
                 <Error ErrorCode=\"3238658057\" Description=\"{}\" Source=\"fake\" HelpFile=\"\"/></Messages></root></return></ExecuteResponse>{END}",
                escape(text)
            ),
        ),
        Reply::Raw { status, body } => fixed(out, *status, body),
        Reply::Endless { columns, row: cells } => {
            out.write_all(open.as_bytes())?;
            out.write_all(head(columns).as_bytes())?;
            let block = row(columns, cells).repeat(256);
            loop {
                if out.write_all(block.as_bytes()).is_err() {
                    return Ok(false);
                }
            }
        }
        Reply::Stall => {
            out.write_all(open.as_bytes())?;
            std::thread::sleep(Duration::from_secs(60));
            Ok(false)
        }
    }
}

/// A level of a [`Cube`]'s dimension, its members in the hierarchy's order.
#[derive(Debug, Clone)]
pub struct Level {
    pub dimension: String,
    pub hierarchy: String,
    pub unique_name: String,
    pub members: Vec<String>,
}

/// A measure of a [`Cube`]: its unique name, name, OLE DB `DATA_TYPE`, the `xsd` type of its
/// cells (`xsd:long` sums written as whole numbers) and its display folder (empty: none).
#[derive(Debug, Clone)]
pub struct Measure {
    pub unique_name: String,
    pub name: String,
    pub data_type: i64,
    pub xsd: String,
    pub folder: String,
}

/// A row of a [`Cube`]'s facts: one member caption per level (in the cube's level order), one
/// value per measure (`None`: empty).
#[derive(Debug, Clone)]
pub struct Fact {
    pub members: Vec<String>,
    pub values: Vec<Option<f64>>,
}

/// A synthetic cube of the database `catalog`, with its perspectives (each showing the whole
/// cube).
#[derive(Debug, Clone)]
pub struct Cube {
    pub catalog: String,
    pub name: String,
    pub perspectives: Vec<String>,
    pub levels: Vec<Level>,
    pub measures: Vec<Measure>,
    pub facts: Vec<Fact>,
}

/// The bracketed names of `text` (`[a].[b]` is one name), in order.
fn names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    let mut joined = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            // skip a string
            while let Some(d) = chars.next() {
                if d == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                    } else {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '[' {
            if !joined && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            cur.push('[');
            while let Some(d) = chars.next() {
                cur.push(d);
                if d == ']' {
                    if chars.peek() == Some(&']') {
                        chars.next();
                        cur.push(']');
                    } else {
                        break;
                    }
                }
            }
            joined = false;
            if chars.peek() == Some(&'.') {
                chars.next();
                if chars.peek() == Some(&'[') {
                    cur.push('.');
                    joined = true;
                } else {
                    // `.MEMBERS`, `.DefaultMember`, …
                    cur.push('.');
                    while let Some(d) = chars.peek() {
                        if d.is_ascii_alphabetic() {
                            cur.push(*d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
            }
            continue;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The MDX strings of `text`, in order.
fn strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(d) = chars.next() {
                if d == '"' {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        s.push('"');
                    } else {
                        break;
                    }
                } else {
                    s.push(d);
                }
            }
            out.push(s);
        }
    }
    out
}

/// A schema rowset: its columns (name, `xsd` type), then its rows.
type Schema = (Vec<(&'static str, &'static str)>, Vec<Vec<String>>);

/// One set of axis 1: a level and the captions a filter keeps (`None`: every member).
struct AxisSet {
    level: usize,
    keep: Option<Vec<String>>,
}

fn fault(text: String) -> Reply {
    Reply::Fault {
        code: 3_238_658_052,
        text,
    }
}

impl Cube {
    fn views(&self) -> Vec<&str> {
        std::iter::once(self.name.as_str())
            .chain(self.perspectives.iter().map(String::as_str))
            .collect()
    }

    fn dimensions(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for l in &self.levels {
            if !out.contains(&l.dimension.as_str()) {
                out.push(&l.dimension);
            }
        }
        out
    }

    /// A schema rowset of the cube's database over all its views: its columns (name, `xsd` type)
    /// and rows; the dimensions', levels' and measures' rows start with their view's `CUBE_NAME`.
    fn schema(&self, request_type: &str) -> Option<Schema> {
        let s = |x: &str| x.to_string();
        let mut rows: Vec<Vec<String>> = Vec::new();
        let columns = match request_type {
            "DBSCHEMA_CATALOGS" => {
                rows.push(vec![self.catalog.clone()]);
                vec![("CATALOG_NAME", "xsd:string")]
            }
            "MDSCHEMA_CUBES" => {
                rows.push(vec![self.name.clone(), s("CUBE"), String::new()]);
                for p in &self.perspectives {
                    rows.push(vec![p.clone(), s("CUBE"), self.name.clone()]);
                }
                rows.push(vec![s("$Dimension"), s("DIMENSION"), String::new()]);
                vec![
                    ("CUBE_NAME", "xsd:string"),
                    ("CUBE_TYPE", "xsd:string"),
                    ("BASE_CUBE_NAME", "xsd:string"),
                ]
            }
            "MDSCHEMA_DIMENSIONS" => {
                for v in self.views() {
                    rows.push(vec![s(v), s("[Measures]"), s("2")]);
                    for d in self.dimensions() {
                        rows.push(vec![s(v), s(d), s("3")]);
                    }
                }
                vec![
                    ("CUBE_NAME", "xsd:string"),
                    ("DIMENSION_UNIQUE_NAME", "xsd:string"),
                    ("DIMENSION_TYPE", "xsd:short"),
                ]
            }
            "MDSCHEMA_LEVELS" => {
                for v in self.views() {
                    let mut alls: Vec<String> = Vec::new();
                    for l in &self.levels {
                        let all = format!("{}.[(All)]", l.hierarchy);
                        if !alls.contains(&all) {
                            alls.push(all.clone());
                            rows.push(vec![s(v), l.dimension.clone(), l.hierarchy.clone(), all, s("1")]);
                        }
                        rows.push(vec![
                            s(v),
                            l.dimension.clone(),
                            l.hierarchy.clone(),
                            l.unique_name.clone(),
                            s("0"),
                        ]);
                    }
                }
                vec![
                    ("CUBE_NAME", "xsd:string"),
                    ("DIMENSION_UNIQUE_NAME", "xsd:string"),
                    ("HIERARCHY_UNIQUE_NAME", "xsd:string"),
                    ("LEVEL_UNIQUE_NAME", "xsd:string"),
                    ("LEVEL_TYPE", "xsd:int"),
                ]
            }
            "MDSCHEMA_MEASURES" => {
                for v in self.views() {
                    for m in &self.measures {
                        rows.push(vec![
                            s(v),
                            m.name.clone(),
                            m.unique_name.clone(),
                            m.data_type.to_string(),
                            m.name.clone(),
                            m.folder.clone(),
                        ]);
                    }
                }
                vec![
                    ("CUBE_NAME", "xsd:string"),
                    ("MEASURE_NAME", "xsd:string"),
                    ("MEASURE_UNIQUE_NAME", "xsd:string"),
                    ("DATA_TYPE", "xsd:unsignedShort"),
                    ("MEASURE_CAPTION", "xsd:string"),
                    ("MEASURE_DISPLAY_FOLDER", "xsd:string"),
                ]
            }
            _ => return None,
        };
        Some((columns, rows))
    }

    /// The answer to `r` when it is one of this cube's (its database's schema rowsets, by
    /// `Discover` or by AtScale's `SELECT … FROM $system.<rowset>`; an MDX query of one of its
    /// views); `None` otherwise.
    pub fn answer(&self, r: &Request) -> Option<Reply> {
        let reply = |columns: &[(&str, &str)], rows: &[Vec<String>]| {
            let rows: Vec<Vec<&str>> = rows
                .iter()
                .map(|r| r.iter().map(String::as_str).collect())
                .collect();
            Reply::rowset(columns, &rows)
        };
        if r.method == "Discover" {
            if r.restriction("CATALOG_NAME") != self.catalog {
                return None;
            }
            let view = r.restriction("CUBE_NAME");
            let mine = self.views().contains(&view);
            let Some((columns, rows)) = self
                .schema(&r.request_type)
                .filter(|_| mine || r.request_type == "MDSCHEMA_CUBES")
            else {
                return Some(fault(format!(
                    "the fake cube cannot answer the rowset {} of {view}",
                    r.request_type
                )));
            };
            let rows: Vec<Vec<String>> = if r.request_type == "MDSCHEMA_CUBES" {
                rows
            } else {
                rows.into_iter()
                    .filter(|row| row.first().map(String::as_str) == Some(view))
                    .collect()
            };
            return Some(reply(&columns, &rows));
        }
        // AtScale's Data Catalog API: `SELECT <columns> FROM $system.<rowset>`, in the Catalog
        if r.method == "Execute"
            && let Some((list, rowset)) = r
                .statement
                .strip_prefix("SELECT ")
                .and_then(|s| s.split_once(" FROM $system."))
        {
            if rowset != "DBSCHEMA_CATALOGS" && r.property("Catalog") != self.catalog {
                return None;
            }
            let Some((columns, rows)) = self.schema(rowset) else {
                return Some(fault(format!("the fake cube has no rowset {rowset}")));
            };
            let mut picked: Vec<usize> = Vec::new();
            for name in list.split(',').map(str::trim) {
                match columns.iter().position(|(n, _)| *n == name) {
                    Some(i) => picked.push(i),
                    None => return Some(fault(format!("the rowset {rowset} has no column {name}"))),
                }
            }
            let columns: Vec<(&str, &str)> = picked.iter().filter_map(|i| columns.get(*i).copied()).collect();
            let rows: Vec<Vec<String>> = rows
                .iter()
                .map(|row| picked.iter().filter_map(|i| row.get(*i).cloned()).collect())
                .collect();
            return Some(reply(&columns, &rows));
        }
        if r.method == "Execute"
            && r.property("Catalog") == self.catalog
            && r.property("Format") == "Multidimensional"
        {
            return Some(self.query(&r.statement).unwrap_or_else(fault));
        }
        None
    }

    /// Evaluates one of the MDX shapes the connector writes.
    fn query(&self, mdx: &str) -> Result<Reply, String> {
        let bad = || format!("Query (1, 1) the fake cube cannot parse `{mdx}`");
        let rest = mdx.strip_prefix("SELECT {").ok_or_else(bad)?;
        let (axis0, rest) = rest.split_once("} ON 0").ok_or_else(bad)?;
        let (axis1, from) = match rest.strip_prefix(", NON EMPTY ") {
            Some(r) => {
                let (a, f) = r.rsplit_once(" ON 1 FROM ").ok_or_else(bad)?;
                (Some(a), f)
            }
            None => (None, rest.strip_prefix(" FROM ").ok_or_else(bad)?),
        };
        let view = from
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .ok_or_else(bad)?
            .replace("]]", "]");
        if !self.views().contains(&view.as_str()) {
            return Err(format!("The cube '{view}' does not exist."));
        }
        // axis 0: the measures
        let mut measures: Vec<usize> = Vec::new();
        for n in names(axis0) {
            if n == "[Measures].DefaultMember" {
                measures.push(0);
                continue;
            }
            let i = self
                .measures
                .iter()
                .position(|m| m.unique_name == n)
                .ok_or_else(|| format!("The member '{n}' was not found in the cube."))?;
            measures.push(i);
        }
        // axis 1: the levels' sets, cross-joined
        let mut sets: Vec<AxisSet> = Vec::new();
        if let Some(a) = axis1 {
            for part in a.split("} * {") {
                let part = part.trim_start_matches('{').trim_end_matches('}');
                if part.is_empty() {
                    sets.push(AxisSet {
                        level: usize::MAX,
                        keep: Some(Vec::new()),
                    });
                    continue;
                }
                let first = names(part).into_iter().next().ok_or_else(bad)?;
                let unique = first.strip_suffix(".MEMBERS").ok_or_else(bad)?;
                let level = self
                    .levels
                    .iter()
                    .position(|l| l.unique_name == unique)
                    .ok_or_else(|| format!("The level '{unique}' was not found in the cube."))?;
                let keep = part.starts_with("FILTER(").then(|| strings(part));
                sets.push(AxisSet { level, keep });
            }
        }
        let mut tuples: Vec<Vec<usize>> = vec![Vec::new()];
        for s in &sets {
            let members: Vec<usize> = match self.levels.get(s.level) {
                Some(l) => (0..l.members.len())
                    .filter(|m| {
                        s.keep.as_ref().is_none_or(|k| {
                            k.iter()
                                .any(|t| l.members.get(*m).is_some_and(|c| c.eq_ignore_ascii_case(t)))
                        })
                    })
                    .collect(),
                None => Vec::new(),
            };
            tuples = tuples
                .iter()
                .flat_map(|t| {
                    members.iter().map(move |m| {
                        let mut t = t.clone();
                        t.push(*m);
                        t
                    })
                })
                .collect();
        }
        // each tuple's sums
        let mut rows: Vec<(Vec<usize>, Vec<Option<f64>>)> = Vec::new();
        for t in tuples {
            let mut sums: Vec<Option<f64>> = vec![None; measures.len()];
            for f in &self.facts {
                let hit = sets.iter().zip(&t).all(|(s, m)| {
                    let caption = self.levels.get(s.level).and_then(|l| l.members.get(*m));
                    caption.is_some() && f.members.get(s.level) == caption
                });
                if !hit {
                    continue;
                }
                for (sum, at) in sums.iter_mut().zip(&measures) {
                    if let Some(Some(v)) = f.values.get(*at) {
                        *sum = Some(sum.unwrap_or(0.0) + v);
                    }
                }
            }
            if axis1.is_none() || sums.iter().any(Option::is_some) {
                rows.push((t, sums));
            }
        }
        // the data set
        let member = |hierarchy: &str, unique: &str, caption: &str| {
            format!(
                "<Member Hierarchy=\"{}\"><UName>{}</UName><Caption>{}</Caption><LName/><LNum>1</LNum><DisplayInfo>0</DisplayInfo></Member>",
                escape(hierarchy),
                escape(unique),
                escape(caption)
            )
        };
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>{ENVELOPE}<ExecuteResponse xmlns=\"urn:schemas-microsoft-com:xml-analysis\"><return>\
             <root xmlns=\"urn:schemas-microsoft-com:xml-analysis:mddataset\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\" \
             xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><OlapInfo/><Axes><Axis name=\"Axis0\"><Tuples>"
        );
        for i in &measures {
            let m = self.measures.get(*i).ok_or_else(bad)?;
            body.push_str(&format!(
                "<Tuple>{}</Tuple>",
                member("[Measures]", &m.unique_name, &m.name)
            ));
        }
        body.push_str("</Tuples></Axis>");
        if axis1.is_some() {
            body.push_str("<Axis name=\"Axis1\"><Tuples>");
            for (t, _) in &rows {
                body.push_str("<Tuple>");
                for (s, m) in sets.iter().zip(t) {
                    let l = self.levels.get(s.level).ok_or_else(bad)?;
                    let caption = l.members.get(*m).ok_or_else(bad)?;
                    body.push_str(&member(
                        &l.hierarchy,
                        &format!("{}.&[{caption}]", l.unique_name),
                        caption,
                    ));
                }
                body.push_str("</Tuple>");
            }
            body.push_str("</Tuples></Axis>");
        }
        body.push_str("<Axis name=\"SlicerAxis\"><Tuples><Tuple/></Tuples></Axis></Axes><CellData>");
        for (r, (_, sums)) in rows.iter().enumerate() {
            for (c, (v, at)) in sums.iter().zip(&measures).enumerate() {
                let (Some(v), Some(m)) = (v, self.measures.get(*at)) else {
                    continue;
                };
                let text = if m.xsd == "xsd:long" {
                    format!("{}", v.round() as i64)
                } else {
                    format!("{v}")
                };
                body.push_str(&format!(
                    "<Cell CellOrdinal=\"{}\"><Value xsi:type=\"{}\">{text}</Value><FmtValue>{text}</FmtValue></Cell>",
                    r * measures.len() + c,
                    m.xsd
                ));
            }
        }
        body.push_str("</CellData></root></return></ExecuteResponse>");
        body.push_str(END);
        Ok(Reply::Raw { status: 200, body })
    }
}

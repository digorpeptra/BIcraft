//! A scripted XML for Analysis endpoint on 127.0.0.1 for tests (feature `fake-server`): it reads
//! each `POST` as `msmdpump.dll` does (a SOAP `Discover` or `Execute` envelope, the credential in
//! `Authorization`), refuses a wrong or missing credential with HTTP 401, and answers what the
//! script gives: a rowset (its inline schema, then its rows; the schema alone when the request
//! asks for `Content` `Schema`), a SOAP fault with HTTP 500, an exception inside the result, any
//! raw answer, rows that never end, or headers and then silence. Written for these tests from
//! [MS-SSAS]; no real Analysis Services server is involved.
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
}

impl Request {
    /// The value of the property `name` (empty when absent).
    pub fn property(&self, name: &str) -> &str {
        self.properties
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
            std::thread::spawn(move || {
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

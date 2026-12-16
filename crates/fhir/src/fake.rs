//! A scripted FHIR server on 127.0.0.1 for tests (feature `fake-server`), its base
//! `http://127.0.0.1:<port>/fhir`: `GET /fhir/metadata` answers a CapabilityStatement of the
//! script's resource types (each searchable, and `Binary`, read only); `GET /fhir/<Type>?…`
//! answers a searchset Bundle of the script's resources of that type whose top-level text
//! elements equal every other parameter (`gender=female`), `_count` at a time (the script's page
//! size when the search sets none), each page's `next` link carrying `_offset`. With a token,
//! every request must carry `Authorization: Bearer <token>`, else 401 with an OperationOutcome
//! that repeats the token it was given (so a client that shows server messages must mask it).
//! Hostile modes answer a `next` link to another host, the same `next` link again, a `next` link
//! on every page, or text that is not JSON. Written for these tests from the HL7 FHIR R4
//! specification; no real FHIR server is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// The first page's `next` link is on another host.
    OtherHost,
    /// Every page's `next` link is the first page's.
    SameLink,
    /// Every page has a `next` link, to a page further on.
    Endless,
    /// Every answer is text that is not JSON.
    Garbage,
}

/// The server's sign-in, resources and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    /// `None`: anonymous access.
    pub token: Option<String>,
    /// The searchable resource types of the CapabilityStatement.
    pub types: Vec<String>,
    /// The resources, each a JSON object with `resourceType`.
    pub resources: Vec<Value>,
    /// Resources per page when the search sets no `_count`.
    pub page_size: usize,
    pub hostile: Option<Hostile>,
}

impl Script {
    pub fn new(token: Option<&str>, types: &[&str], resources: Vec<Value>) -> Self {
        Self {
            token: token.map(str::to_string),
            types: types.iter().map(|t| t.to_string()).collect(),
            resources,
            page_size: 1000,
            hostile: None,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub path: String,
    /// The query parameters, decoded, in order.
    pub query: Vec<(String, String)>,
    /// It carried an `Authorization` header.
    pub bearer: bool,
    pub authorized: bool,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl FakeServer {
    /// `http://127.0.0.1:<port>/fhir`: the server's base URL, the `url` of `Fhir.Contents`.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/fhir", self.port)
    }

    pub fn requests(&self) -> Vec<Request> {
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
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&s2));
            std::thread::spawn(move || {
                let _ = serve(conn, &script, &seen, port);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn send(out: &mut TcpStream, status: u16, body: &[u8]) -> std::io::Result<()> {
    write!(
        out,
        "HTTP/1.1 {status} X\r\nContent-Type: application/fhir+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(body)?;
    out.flush()
}

fn outcome(out: &mut TcpStream, status: u16, code: &str, text: &str) -> std::io::Result<()> {
    let body = json!({"resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": code, "diagnostics": text}]});
    send(out, status, body.to_string().as_bytes())
}

fn capability(script: &Script) -> Value {
    let mut resources: Vec<Value> = script
        .types
        .iter()
        .map(|t| json!({"type": t, "interaction": [{"code": "read"}, {"code": "search-type"}]}))
        .collect();
    resources.push(json!({"type": "Binary", "interaction": [{"code": "read"}]}));
    json!({"resourceType": "CapabilityStatement", "status": "active", "kind": "instance",
        "fhirVersion": "4.0.1", "format": ["json"],
        "rest": [{"mode": "server", "resource": resources}]})
}

fn search(script: &Script, ty: &str, req: &Request, port: u16) -> Value {
    let param = |n: &str| req.query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let count = param("_count")
        .and_then(|c| c.parse().ok())
        .unwrap_or(script.page_size)
        .max(1);
    let offset: usize = param("_offset").and_then(|c| c.parse().ok()).unwrap_or(0);
    let matched: Vec<&Value> = script
        .resources
        .iter()
        .filter(|r| r["resourceType"] == ty)
        .filter(|r| {
            req.query
                .iter()
                .filter(|(k, _)| !k.starts_with('_'))
                .all(|(k, v)| r[k.as_str()].as_str() == Some(v.as_str()))
        })
        .collect();
    let entries: Vec<Value> = matched
        .iter()
        .skip(offset)
        .take(count)
        .map(|r| {
            json!({"fullUrl": format!("http://127.0.0.1:{port}/fhir/{ty}/{}", r["id"].as_str().unwrap_or("")),
            "resource": r, "search": {"mode": "match"}})
        })
        .collect();
    let kept: Vec<String> = req
        .query
        .iter()
        .filter(|(k, _)| k != "_offset")
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    let link = |at: usize, host: &str| {
        let mut q = kept.clone();
        q.push(format!("_offset={at}"));
        format!("http://{host}/fhir/{ty}?{}", q.join("&"))
    };
    let here = format!("127.0.0.1:{port}");
    let next = match script.hostile {
        Some(Hostile::OtherHost) => Some(link(offset + count, "evil.example")),
        Some(Hostile::SameLink) => Some(link(0, &here)),
        Some(Hostile::Endless) => Some(link(offset + count, &here)),
        _ => (offset + count < matched.len()).then(|| link(offset + count, &here)),
    };
    let mut links = vec![json!({"relation": "self", "url": link(offset, &here)})];
    if let Some(n) = next {
        links.push(json!({"relation": "next", "url": n}));
    }
    json!({"resourceType": "Bundle", "type": "searchset", "total": matched.len(),
        "link": links, "entry": entries})
}

fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Vec<Request>>, port: u16) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
    let mut presented = None;
    for _ in 0..100 {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() {
            break;
        }
        if let Some((n, v)) = l.split_once(':')
            && n.trim().eq_ignore_ascii_case("authorization")
        {
            presented = Some(v.trim().to_string());
        }
    }
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let query: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(n), decode(v))
        })
        .collect();
    let authorized = match &script.token {
        None => true,
        Some(t) => presented.as_deref() == Some(format!("Bearer {t}").as_str()),
    };
    let req = Request {
        path: decode(raw_path),
        query,
        bearer: presented.is_some(),
        authorized,
    };
    match seen.lock() {
        Ok(mut s) => s.push(req.clone()),
        Err(p) => p.into_inner().push(req.clone()),
    }
    if !authorized {
        let given = presented
            .as_deref()
            .and_then(|p| p.strip_prefix("Bearer "))
            .unwrap_or("");
        return outcome(
            &mut out,
            401,
            "login",
            &format!("the bearer token {given} is not valid for this server"),
        );
    }
    if script.hostile == Some(Hostile::Garbage) {
        return send(&mut out, 200, b"<html>not json</html>");
    }
    let rest = req.path.strip_prefix("/fhir/").unwrap_or("");
    if rest == "metadata" {
        return send(&mut out, 200, capability(script).to_string().as_bytes());
    }
    if script.types.iter().any(|t| t == rest) {
        let body = search(script, rest, &req, port);
        return send(&mut out, 200, body.to_string().as_bytes());
    }
    outcome(&mut out, 404, "not-supported", "unknown resource type")
}

//! A scripted Azure Cosmos DB server on 127.0.0.1 for tests (feature `fake-server`): it answers
//! *List Databases* (`GET /dbs`), *List Collections* (`GET /dbs/<db>/colls`) and *Query
//! Documents* (`POST /dbs/<db>/colls/<coll>/docs`) from an in-memory account, in pages of the
//! script's size linked by `x-ms-continuation`. It checks each request's master-key token as the
//! service does, recomputing the signature here from the request it received (its own string to
//! sign, so a bug of the client's signer is not repeated), and a query's headers
//! (`x-ms-documentdb-isquery`, `Content-Type: application/query+json`, cross-partition); it
//! answers HTTP 401 or 400 otherwise, and 404 for a database or collection it does not hold.
//! A throttling script answers its first requests HTTP 429 (or 408 or 412), with or without
//! `x-ms-retry-after-ms`.
//! Hostile modes send an answer that never ends, a huge announced length, a continuation that
//! never changes, or a body that is not JSON. Written for these tests from Microsoft Learn's REST
//! API pages; no real account is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

/// A collection of the fake account: its id and documents.
pub type Collection = (String, Vec<Value>);

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// Answers stream forever (no `Content-Length`, the JSON never closes).
    Endless,
    /// Answers announce a `Content-Length` of 1 TiB, then send a few bytes.
    HugeLength,
    /// Answers always carry the same continuation.
    SameContinuation,
    /// Answers are not JSON.
    Garbage,
}

/// The server's account and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    /// The account key, base64.
    pub key: String,
    pub databases: Vec<(String, Vec<Collection>)>,
    /// Items per page.
    pub page_size: usize,
    pub hostile: Option<Hostile>,
    /// The first this many requests are answered HTTP 429, with this `x-ms-retry-after-ms`
    /// (milliseconds) if any.
    pub throttle: Option<(usize, Option<u64>)>,
    /// The status of those answers: 429, or 408 and 412, which the v2 connector also retries.
    pub throttle_status: u16,
}

impl Script {
    pub fn new(key: &str, databases: Vec<(String, Vec<Collection>)>) -> Self {
        Self {
            key: key.into(),
            databases,
            page_size: 1000,
            hostile: None,
            throttle: None,
            throttle_status: 429,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    /// The path, decoded (`/dbs/Sales/colls`).
    pub path: String,
    pub continuation: Option<String>,
    /// The query's body (a POST).
    pub body: String,
    pub authorized: bool,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<Request>,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The endpoint URL that reaches it (`http://127.0.0.1:<port>/`).
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    pub fn seen(&self) -> Seen {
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
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = Arc::clone(&seen);
    let script = Arc::new(script);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (script, seen) = (Arc::clone(&script), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

/// `%xx` sequences decoded (a stray `%` kept).
fn decode(t: &str) -> String {
    let b = t.as_bytes();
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

/// The resource type and link Learn's access-control page signs for a path: the last `dbs`,
/// `colls` or `docs` segment is the type; the link is the path before it (a listing or query
/// signs its parent).
fn resource(path: &str) -> (String, String) {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let n = parts.len();
    let ty = parts.last().copied().unwrap_or("").to_string();
    let link = parts.get(..n.saturating_sub(1)).unwrap_or(&[]).join("/");
    (ty, decode(&link))
}

fn authorized(script: &Script, method: &str, raw_path: &str, headers: &[(String, String)]) -> bool {
    let get = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let (Some(auth), Some(date)) = (get("authorization"), get("x-ms-date")) else {
        return false;
    };
    let auth = decode(auth);
    let Some(sig) = auth.strip_prefix("type=master&ver=1.0&sig=") else {
        return false;
    };
    let Ok(key) = base64::engine::general_purpose::STANDARD.decode(&script.key) else {
        return false;
    };
    let (ty, link) = resource(raw_path);
    let sts = format!(
        "{}\n{}\n{}\n{}\n\n",
        method.to_lowercase(),
        ty.to_lowercase(),
        link,
        date.to_lowercase()
    );
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &key);
    let want =
        base64::engine::general_purpose::STANDARD.encode(aws_lc_rs::hmac::sign(&k, sts.as_bytes()).as_ref());
    get("x-ms-version").is_some() && sig == want
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, script: &Script, seen: &Mutex<Seen>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut words = line.split_whitespace();
        let method = words.next().unwrap_or("").to_string();
        let target = words.next().unwrap_or("").to_string();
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
        let get = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let length = get("content-length")
            .and_then(|l| l.parse::<usize>().ok())
            .unwrap_or(0)
            .min(1 << 20);
        let mut body = vec![0; length];
        r.read_exact(&mut body)?;
        let raw_path = target.split('?').next().unwrap_or("").to_string();
        let req = Request {
            method: method.clone(),
            path: decode(&raw_path),
            continuation: get("x-ms-continuation"),
            body: String::from_utf8_lossy(&body).into_owned(),
            authorized: authorized(script, &method, &raw_path, &headers),
        };
        let n = match seen.lock() {
            Ok(mut s) => {
                s.requests.push(req.clone());
                s.requests.len()
            }
            Err(p) => {
                let mut s = p.into_inner();
                s.requests.push(req.clone());
                s.requests.len()
            }
        };
        let keep = if let Some((_, wait)) = script.throttle.filter(|(count, _)| n <= *count) {
            let body = json!({"code": "TooManyRequests", "message": "Request rate is large."}).to_string();
            let extra: Vec<(&str, String)> = wait
                .map(|w| ("x-ms-retry-after-ms", w.to_string()))
                .into_iter()
                .collect();
            send(&mut out, script.throttle_status, body.as_bytes(), &extra)?
        } else if !req.authorized {
            error(
                &mut out,
                401,
                "Unauthorized",
                "The input authorization token can't serve the request.",
            )?
        } else {
            answer(&mut out, script, &req, &headers)?
        };
        if !keep {
            return Ok(());
        }
    }
}

fn send(out: &mut TcpStream, status: u16, body: &[u8], extra: &[(&str, String)]) -> std::io::Result<bool> {
    let mut h = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        if status < 300 { "OK" } else { "Error" },
        body.len()
    );
    for (n, v) in extra {
        h.push_str(&format!("{n}: {v}\r\n"));
    }
    h.push_str("\r\n");
    out.write_all(h.as_bytes())?;
    out.write_all(body)?;
    Ok(true)
}

fn error(out: &mut TcpStream, status: u16, code: &str, message: &str) -> std::io::Result<bool> {
    let body = json!({"code": code, "message": message}).to_string();
    send(out, status, body.as_bytes(), &[])
}

/// One page of `items` from the continuation `from` (an index): the page and the next one.
fn page<T: Clone>(items: &[T], from: Option<&str>, size: usize) -> (Vec<T>, Option<String>) {
    let start = from
        .and_then(|m| m.strip_prefix("+RID:").and_then(|m| m.parse::<usize>().ok()))
        .unwrap_or(0);
    let end = start.saturating_add(size.max(1)).min(items.len());
    let next = (end < items.len()).then(|| format!("+RID:{end}"));
    (items.get(start..end).map(<[T]>::to_vec).unwrap_or_default(), next)
}

/// The answer to an authorized request; false when the connection is to be closed.
fn answer(
    out: &mut TcpStream,
    script: &Script,
    req: &Request,
    headers: &[(String, String)],
) -> std::io::Result<bool> {
    match script.hostile {
        Some(Hostile::Endless) => {
            out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n")?;
            out.write_all(b"{\"Databases\":[")?;
            let block = "{\"id\":\"x\"},".repeat(256);
            while out.write_all(block.as_bytes()).is_ok() {}
            return Ok(false);
        }
        Some(Hostile::HugeLength) => {
            let h = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{{}}",
                1u64 << 40
            );
            out.write_all(h.as_bytes())?;
            return Ok(false);
        }
        Some(Hostile::Garbage) => return send(out, 200, b"\x00\x01 not an answer", &[]),
        _ => {}
    }
    let same = script.hostile == Some(Hostile::SameContinuation);
    let parts: Vec<&str> = req.path.trim_matches('/').split('/').collect();
    let (field, items): (&str, Vec<Value>) = match (req.method.as_str(), parts.as_slice()) {
        ("GET", ["dbs"]) => (
            "Databases",
            script
                .databases
                .iter()
                .map(|(id, _)| json!({"id": id, "_rid": "AAAA", "_self": format!("dbs/{id}/"), "_ts": 1_765_000_000}))
                .collect(),
        ),
        ("GET", ["dbs", db, "colls"]) => {
            let Some((_, colls)) = script.databases.iter().find(|(id, _)| id == db) else {
                return error(out, 404, "NotFound", "Resource Not Found");
            };
            (
                "DocumentCollections",
                colls.iter().map(|(id, _)| json!({"id": id, "_rid": "AAAAAA=="})).collect(),
            )
        }
        ("POST", ["dbs", db, "colls", coll, "docs"]) => {
            let h = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.to_ascii_lowercase());
            if h("x-ms-documentdb-isquery").as_deref() != Some("true")
                || h("content-type").as_deref() != Some("application/query+json")
                || h("x-ms-documentdb-query-enablecrosspartition").as_deref() != Some("true")
                || serde_json::from_str::<Value>(&req.body).ok().and_then(|b| b.get("query").cloned()).is_none()
            {
                return error(out, 400, "BadRequest", "The query is malformed or its headers are missing.");
            }
            let docs = script
                .databases
                .iter()
                .find(|(id, _)| id == db)
                .and_then(|(_, colls)| colls.iter().find(|(id, _)| id == coll));
            let Some((_, docs)) = docs else {
                return error(out, 404, "NotFound", "Resource Not Found");
            };
            ("Documents", docs.clone())
        }
        _ => return error(out, 404, "NotFound", "Resource Not Found"),
    };
    let (items, next) = page(&items, req.continuation.as_deref(), script.page_size);
    let next = if same { Some("+RID:0".to_string()) } else { next };
    let body = json!({"_rid": "", field: items, "_count": items.len()}).to_string();
    let extra: Vec<(&str, String)> = next.map(|n| ("x-ms-continuation", n)).into_iter().collect();
    send(out, 200, body.as_bytes(), &extra)
}

//! A scripted Azure Resource Graph endpoint on 127.0.0.1 for tests (feature `fake-server`): it
//! answers `POST /providers/Microsoft.ResourceGraph/resources?api-version=2024-04-01` with the
//! script's table, in pages of at most the request's `$top` and the script's page size linked by
//! `$skipToken`, in the table format only (another `resultFormat` is a 400). It checks the
//! bearer token (401 otherwise) and the body's `query` (400 for a query starting with
//! `invalid`), records the scope (`subscriptions`, `managementGroups`) each request names, and
//! can throttle the first requests (HTTP 429 with `x-ms-user-quota-remaining: 0` and
//! `x-ms-user-quota-resets-after`), answer a query it cannot page (`resultTruncated` true, no
//! skip token), or misbehave (an answer that never ends, a huge announced length, the same skip
//! token again, a body that is not JSON). Written for these tests from Microsoft Learn's REST API
//! and throttling pages; no real tenant is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

pub mod cost;

/// A misbehaving answer, for the bounds of the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// Answers stream forever (no `Content-Length`, the JSON never closes).
    Endless,
    /// Answers announce a `Content-Length` of 1 TiB, then send a few bytes.
    HugeLength,
    /// Answers always carry the same skip token.
    SameToken,
    /// Answers are not JSON.
    Garbage,
}

/// The server's table and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    /// The bearer token requests must carry.
    pub token: String,
    /// Each column's name and Resource Graph type.
    pub columns: Vec<(String, String)>,
    pub rows: Vec<Vec<Value>>,
    /// Records per page at most.
    pub page_size: usize,
    /// The first requests answered HTTP 429, and the `x-ms-user-quota-resets-after` they carry.
    pub throttle: Option<(usize, String)>,
    /// Answer the first page only, marked truncated, without a skip token.
    pub no_paging: bool,
    pub hostile: Option<Hostile>,
}

impl Script {
    pub fn new(token: &str, columns: &[(&str, &str)], rows: Vec<Vec<Value>>) -> Self {
        Self {
            token: token.into(),
            columns: columns
                .iter()
                .map(|(n, t)| ((*n).to_string(), (*t).to_string()))
                .collect(),
            rows,
            page_size: 1000,
            throttle: None,
            no_paging: false,
            hostile: None,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// The path and query string.
    pub target: String,
    pub authorized: bool,
    /// The JSON body (`Null` when it is not JSON).
    pub body: Value,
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

    /// The endpoint that reaches it (`http://127.0.0.1:<port>`), Azure Resource Manager's URL
    /// for the connector's settings.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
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
        let req = Request {
            target: target.clone(),
            authorized: get("authorization").as_deref() == Some(format!("Bearer {}", script.token).as_str()),
            body: serde_json::from_slice(&body).unwrap_or(Value::Null),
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
        let keep = if method != "POST"
            || target != "/providers/Microsoft.ResourceGraph/resources?api-version=2024-04-01"
        {
            error(
                &mut out,
                404,
                "NotFound",
                "no such resource on the fake endpoint",
                &[],
            )?
        } else if !req.authorized {
            error(
                &mut out,
                401,
                "AuthenticationFailed",
                "the fake endpoint refused the token",
                &[],
            )?
        } else if let Some((_, resets)) = script.throttle.as_ref().filter(|(times, _)| n <= *times) {
            error(
                &mut out,
                429,
                "RateLimiting",
                "the fake endpoint throttled this request",
                &[
                    ("x-ms-user-quota-remaining", "0".to_string()),
                    ("x-ms-user-quota-resets-after", resets.clone()),
                ],
            )?
        } else {
            answer(&mut out, script, &req.body)?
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

fn error(
    out: &mut TcpStream,
    status: u16,
    code: &str,
    message: &str,
    extra: &[(&str, String)],
) -> std::io::Result<bool> {
    let body = json!({"error": {"code": code, "message": message}}).to_string();
    send(out, status, body.as_bytes(), extra)
}

/// The answer to an authorized request; false when the connection is to be closed.
fn answer(out: &mut TcpStream, script: &Script, body: &Value) -> std::io::Result<bool> {
    match script.hostile {
        Some(Hostile::Endless) => {
            out.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n")?;
            out.write_all(b"{\"data\":{\"columns\":[{\"name\":\"a\",\"type\":\"string\"}],\"rows\":[")?;
            let block = "[\"x\"],".repeat(256);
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
    let query = body.get("query").and_then(Value::as_str).unwrap_or("");
    if query.trim().is_empty() || query.starts_with("invalid") {
        let body = json!({"error": {"code": "BadRequest", "message": "the fake endpoint refused the query",
            "details": [{"code": "InvalidQuery", "message": "the query is not valid"}]}})
        .to_string();
        return send(out, 400, body.as_bytes(), &[]);
    }
    let options = body.get("options").cloned().unwrap_or(Value::Null);
    if options.get("resultFormat").and_then(Value::as_str) != Some("table") {
        return error(
            out,
            400,
            "BadRequest",
            "the fake endpoint answers in the table format only",
            &[],
        );
    }
    let top = options
        .get("$top")
        .and_then(Value::as_u64)
        .and_then(|t| usize::try_from(t).ok())
        .unwrap_or(100)
        .clamp(1, 1000);
    let start = options
        .get("$skipToken")
        .and_then(Value::as_str)
        .and_then(|t| t.strip_prefix("skip:"))
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(0);
    let end = start
        .saturating_add(top.min(script.page_size.max(1)))
        .min(script.rows.len());
    let rows = script.rows.get(start..end).map(<[_]>::to_vec).unwrap_or_default();
    let more = end < script.rows.len();
    let token = match script.hostile {
        Some(Hostile::SameToken) => Some("skip:0".to_string()),
        _ if more && !script.no_paging => Some(format!("skip:{end}")),
        _ => None,
    };
    let columns: Vec<Value> = script
        .columns
        .iter()
        .map(|(n, t)| json!({"name": n, "type": t}))
        .collect();
    let mut answer = json!({
        "totalRecords": script.rows.len(),
        "count": rows.len(),
        // Learn: true when records are left that no skip token reaches
        "resultTruncated": if more && token.is_none() { "true" } else { "false" },
        "data": {"columns": columns, "rows": rows},
        "facets": [],
    });
    if let (Some(t), Some(o)) = (token, answer.as_object_mut()) {
        o.insert("$skipToken".into(), json!(t));
    }
    send(
        out,
        200,
        answer.to_string().as_bytes(),
        &[
            ("x-ms-user-quota-remaining", "14".to_string()),
            ("x-ms-user-quota-resets-after", "00:00:05".to_string()),
        ],
    )
}

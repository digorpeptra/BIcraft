//! A scripted Azure Cost Management endpoint on 127.0.0.1 for tests (feature `fake-server`): it
//! answers `GET <billing account or profile>/providers/Microsoft.Consumption/<list>?api-version=2026-06-01`
//! with the script's items of that list, in pages of the script's size linked by an absolute
//! `nextLink` (`$skiptoken=N`), `balances` with the first item alone. It checks the bearer token
//! (401), the method and the api-version (400 otherwise), records every request's target, can
//! throttle the first requests (HTTP 429 with `x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after`),
//! and misbehave (a `nextLink` off the endpoint, the same `nextLink` again, a body that is not
//! JSON). Written for these tests from Microsoft Learn's Microsoft.Consumption reference and its
//! automation page; no real billing account is involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::{error, send};

/// A misbehaving answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hostile {
    /// `nextLink` points at another host.
    OffBase,
    /// `nextLink` is always the first page's link.
    SameLink,
    /// Answers are not JSON.
    Garbage,
}

/// The server's lists and how it answers.
#[derive(Debug, Clone)]
pub struct Script {
    /// The bearer token requests must carry.
    pub token: String,
    /// Each list's items' `properties`, by the list's name in the path (`reservationTransactions`).
    pub lists: HashMap<String, Vec<Value>>,
    /// Items per page at most.
    pub page_size: usize,
    /// The first requests answered HTTP 429, and the seconds their retry header names.
    pub throttle: Option<(usize, u64)>,
    pub hostile: Option<Hostile>,
}

impl Script {
    pub fn new(token: &str) -> Self {
        Self {
            token: token.into(),
            lists: HashMap::new(),
            page_size: 1000,
            throttle: None,
            hostile: None,
        }
    }

    /// The script with `items` as the list `name`.
    pub fn list(mut self, name: &str, items: Vec<Value>) -> Self {
        self.lists.insert(name.into(), items);
        self
    }
}

/// What the server saw: each request's path and query string, and whether its token was right.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<(String, bool)>,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    seen: Arc<Mutex<Seen>>,
}

impl FakeServer {
    /// The endpoint that reaches it, Azure Resource Manager's URL for the connector's settings.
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
                let _ = serve(conn, port, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

fn serve(conn: TcpStream, port: u16, script: &Script, seen: &Mutex<Seen>) -> std::io::Result<()> {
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
        let mut authorized = false;
        let mut headers = 0;
        loop {
            let mut l = String::new();
            if r.read_line(&mut l)? == 0 || l.trim().is_empty() || headers > 100 {
                break;
            }
            headers += 1;
            if let Some((n, v)) = l.split_once(':')
                && n.trim().eq_ignore_ascii_case("authorization")
            {
                authorized = v.trim() == format!("Bearer {}", script.token);
            }
        }
        let n = {
            let mut s = match seen.lock() {
                Ok(s) => s,
                Err(p) => p.into_inner(),
            };
            s.requests.push((target.clone(), authorized));
            s.requests.len()
        };
        let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
        let params: Vec<(&str, &str)> = query.split('&').filter_map(|p| p.split_once('=')).collect();
        let param = |k: &str| params.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
        let list = path
            .split_once("/providers/Microsoft.Consumption/")
            .filter(|(scope, _)| scope.starts_with("/providers/Microsoft.Billing/billingAccounts/"))
            .map(|(_, list)| list.to_string());
        if method != "GET" || param("api-version") != Some(crate::cost::API_VERSION) {
            error(
                &mut out,
                400,
                "BadRequest",
                "the fake endpoint takes GET with api-version 2026-06-01",
                &[],
            )?;
        } else if !authorized {
            error(
                &mut out,
                401,
                "AuthenticationFailed",
                "the fake endpoint refused the token",
                &[],
            )?;
        } else if let Some((_, wait)) = script.throttle.filter(|(times, _)| n <= *times) {
            error(
                &mut out,
                429,
                "TooManyRequests",
                "the fake endpoint throttled this request",
                &[(
                    "x-ms-ratelimit-microsoft.costmanagement-qpu-retry-after",
                    wait.to_string(),
                )],
            )?;
        } else if script.hostile == Some(Hostile::Garbage) {
            send(&mut out, 200, b"\x00 not an answer", &[])?;
        } else {
            let Some(items) = list.as_ref().and_then(|l| script.lists.get(l)) else {
                error(
                    &mut out,
                    404,
                    "NotFound",
                    "no such list on the fake endpoint",
                    &[],
                )?;
                continue;
            };
            let wrap = |p: &Value| json!({"id": "fake", "name": "fake", "type": "fake", "properties": p});
            if list.as_deref() == Some("balances") {
                let body = items.first().map(wrap).unwrap_or(Value::Null).to_string();
                send(&mut out, 200, body.as_bytes(), &[])?;
                continue;
            }
            let start = param("$skiptoken")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let end = start.saturating_add(script.page_size.max(1)).min(items.len());
            let page: Vec<Value> = items
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .map(wrap)
                .collect();
            let base: String = params
                .iter()
                .filter(|(k, _)| *k != "$skiptoken")
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");
            let link = |at: usize| format!("http://127.0.0.1:{port}{path}?{base}&$skiptoken={at}");
            let next = match script.hostile {
                Some(Hostile::OffBase) => Some(format!("http://other.example.com{path}?{base}")),
                Some(Hostile::SameLink) => Some(link(0)),
                _ => (end < items.len()).then(|| link(end)),
            };
            let mut body = json!({"value": page});
            if let (Some(l), Some(o)) = (next, body.as_object_mut()) {
                o.insert("nextLink".into(), json!(l));
            }
            send(&mut out, 200, body.to_string().as_bytes(), &[])?;
        }
        out.flush()?;
    }
}

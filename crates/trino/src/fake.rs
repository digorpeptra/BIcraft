//! A scripted Trino coordinator on 127.0.0.1 for tests (feature `fake-server`): it reads each
//! `POST /v1/statement` as Trino's client protocol does (the SQL in the body, the user in
//! `X-Trino-User`, the password in a basic `Authorization` header, or an access token in a bearer
//! one, which then names the user), refuses a wrong sign-in with HTTP 401, answers `SET ROLE r`
//! at once with `X-Trino-Set-Role` (its own value, `system=ROLE{r}`), notes the `X-Trino-Role` of
//! each request, and answers the statement in pages: a first page with a `nextUri` and no rows (the
//! query queued), then the pages of what the script gives, each followed with a `GET` on its
//! `nextUri`: rows a few at a time, a failed query's `error`, pages that never end (with or
//! without rows), a page sent one byte at a time, a `nextUri` on another host, a `503` before
//! the answer. A `DELETE` on a `nextUri` is noted as a cancellation. Written for these tests
//! from Trino's public documentation; no real Trino or Starburst server is involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde_json::{Value, json};

/// What the server answers to one statement.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Column names and Trino type names, then the rows, `per_page` rows a page.
    Rows {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
        per_page: usize,
    },
    /// A failed query: its error name and message.
    Error { name: String, message: String },
    /// Pages of `row` again and again, each with a `nextUri`.
    Endless {
        columns: Vec<(String, String)>,
        row: Vec<Value>,
    },
    /// Pages without rows, each with a `nextUri`, forever.
    Stalled,
    /// The answer's pages, each byte `gap` after the last.
    Drip { reply: Box<Reply>, gap: Duration },
    /// A first page whose `nextUri` is on another host.
    Foreign,
    /// `times` answers `503` before the answer.
    Busy { times: usize, reply: Box<Reply> },
}

impl Reply {
    /// `columns` as `(name, type)`, then `rows`, two rows a page.
    pub fn rows(columns: &[(&str, &str)], rows: &[Vec<Value>]) -> Self {
        Reply::Rows {
            columns: columns
                .iter()
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect(),
            rows: rows.to_vec(),
            per_page: 2,
        }
    }

    /// A failed query.
    pub fn error(name: &str, message: &str) -> Self {
        Reply::Error {
            name: name.into(),
            message: message.into(),
        }
    }
}

/// Answers a statement.
pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// The server's user, its password (empty: no password asked), the access token it also
/// accepts (none: basic authentication only) and its answers.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    pub token: Option<String>,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            token: None,
            answer,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub target: String,
    /// `X-Trino-User`.
    pub user: String,
    /// `X-Trino-Catalog`, when sent.
    pub catalog: Option<String>,
    /// `X-Trino-Source`.
    pub source: String,
    /// Whether an `Authorization` header came, and whether it held the right user and password
    /// (or the right bearer token).
    pub authorization: Option<bool>,
    /// Whether that header was a bearer token.
    pub bearer: bool,
    /// `X-Trino-Role`, when sent.
    pub role: Option<String>,
    /// `X-Trino-Client-Capabilities`, when sent.
    pub capabilities: Option<String>,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The statements that passed the sign-in.
    pub queries: Vec<String>,
    /// Every request, in order.
    pub requests: Vec<Request>,
    /// The `nextUri` paths cancelled with `DELETE`.
    pub cancels: Vec<String>,
}

/// A query in progress: its reply and the next page to send.
struct Query {
    reply: Reply,
    page: usize,
}

struct State {
    seen: Seen,
    queries: HashMap<String, Query>,
    next_id: usize,
}

/// A running server (it stops with the test process).
pub struct FakeServer {
    port: u16,
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    match state.lock() {
        Ok(s) => s,
        Err(p) => p.into_inner(),
    }
}

impl FakeServer {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn seen(&self) -> Seen {
        lock(&self.state).seen.clone()
    }
}

/// Starts a server answering with `script`.
pub fn start(script: Script) -> std::io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(Mutex::new(State {
        seen: Seen::default(),
        queries: HashMap::new(),
        next_id: 0,
    }));
    let s2 = Arc::clone(&state);
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            // no wait for the client's delayed acknowledgement between the parts of a reply
            let _ = conn.set_nodelay(true);
            let (script, state) = (script.clone(), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &state, port);
            });
        }
    });
    Ok(FakeServer { port, state })
}

/// Serves the requests of one connection.
fn serve(conn: TcpStream, script: &Script, state: &Mutex<State>, port: u16) -> std::io::Result<()> {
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
        let header = |n: &str| headers.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone());
        let len = header("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .min(16 << 20);
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let user = header("x-trino-user").unwrap_or_default();
        let bearer = header("authorization").is_some_and(|a| a.starts_with("Bearer "));
        let authorization = header("authorization").map(|a| match a.strip_prefix("Bearer ") {
            Some(t) => script.token.as_deref() == Some(t),
            None => {
                let want = format!("{}:{}", script.user, script.password);
                a.strip_prefix("Basic ")
                    .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok())
                    .is_some_and(|b| b == want.as_bytes())
            }
        });
        // a bearer token names the user itself
        let ok = match (bearer, authorization) {
            (true, good) => good == Some(true),
            (false, Some(good)) => good && user == script.user,
            (false, None) => user == script.user && script.password.is_empty(),
        };
        lock(state).seen.requests.push(Request {
            method: method.clone(),
            target: target.clone(),
            user,
            catalog: header("x-trino-catalog"),
            source: header("x-trino-source").unwrap_or_default(),
            authorization,
            bearer,
            role: header("x-trino-role"),
            capabilities: header("x-trino-client-capabilities"),
        });
        if !ok {
            let text = "Unauthorized";
            out.write_all(head(401, text.len()).as_bytes())?;
            out.write_all(text.as_bytes())?;
            continue;
        }
        let keep = match method.as_str() {
            "POST"
                if target == "/v1/statement" && String::from_utf8_lossy(&body).starts_with("SET ROLE ") =>
            {
                let sql = String::from_utf8_lossy(&body).into_owned();
                let role = sql.trim_start_matches("SET ROLE ").trim_matches('"').to_string();
                lock(state).seen.queries.push(sql);
                let page = json!({"id": "role", "stats": {"state": "FINISHED"}, "updateType": "SET ROLE"})
                    .to_string();
                let head = head(200, page.len());
                let head = head.replacen(
                    "\r\n\r\n",
                    &format!("\r\nX-Trino-Set-Role: system=ROLE{{{role}}}\r\n\r\n"),
                    1,
                );
                out.write_all(head.as_bytes())?;
                out.write_all(page.as_bytes())?;
                true
            }
            "POST" if target == "/v1/statement" => {
                let sql = String::from_utf8_lossy(&body).into_owned();
                let reply = (script.answer)(&sql);
                let id = {
                    let mut st = lock(state);
                    st.seen.queries.push(sql);
                    st.next_id += 1;
                    let id = format!("q{}", st.next_id);
                    st.queries.insert(id.clone(), Query { reply, page: 0 });
                    id
                };
                let page = json!({
                    "id": id,
                    "infoUri": format!("http://127.0.0.1:{port}/ui/query.html?{id}"),
                    "nextUri": format!("http://127.0.0.1:{port}/v1/statement/queued/{id}/1"),
                    "stats": {"state": "QUEUED"},
                });
                send(&mut out, 200, &page.to_string(), None)?
            }
            "GET" => next_page(&mut out, state, &target, port)?,
            "DELETE" => {
                lock(state).seen.cancels.push(target.clone());
                out.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")?;
                true
            }
            _ => send(&mut out, 404, "not found", None)?,
        };
        if !keep {
            return Ok(());
        }
    }
}

fn head(status: u16, len: usize) -> String {
    format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\n\r\n",
        if status == 200 { "OK" } else { "Error" }
    )
}

/// Writes one answer, each byte `gap` after the last when given; false when the connection is
/// to be closed.
fn send(out: &mut TcpStream, status: u16, body: &str, gap: Option<Duration>) -> std::io::Result<bool> {
    out.write_all(head(status, body.len()).as_bytes())?;
    match gap {
        None => out.write_all(body.as_bytes())?,
        Some(g) => {
            for b in body.as_bytes() {
                std::thread::sleep(g);
                if out.write_all(std::slice::from_ref(b)).is_err() {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

fn columns_json(columns: &[(String, String)]) -> Value {
    Value::Array(
        columns
            .iter()
            .map(|(n, t)| json!({"name": n, "type": t}))
            .collect(),
    )
}

/// The page of `reply` numbered `page` (from 0): its JSON, whether another follows, and the
/// gap between its bytes. `None`: answer `503`.
fn page_of(reply: &Reply, page: usize) -> Option<(Value, bool, Option<Duration>)> {
    Some(match reply {
        Reply::Rows {
            columns,
            rows,
            per_page,
        } => {
            let per = (*per_page).max(1);
            let start = page.saturating_mul(per).min(rows.len());
            let end = start.saturating_add(per).min(rows.len());
            let more = end < rows.len();
            let data: Vec<Value> = rows
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .map(|r| Value::Array(r.clone()))
                .collect();
            (
                json!({"columns": columns_json(columns), "data": data, "stats": {"state": "RUNNING"}}),
                more,
                None,
            )
        }
        Reply::Error { name, message } => (
            json!({"error": {"message": message, "errorCode": 1, "errorName": name, "errorType": "USER_ERROR"},
                   "stats": {"state": "FAILED"}}),
            false,
            None,
        ),
        Reply::Endless { columns, row } => (
            json!({"columns": columns_json(columns), "data": [row], "stats": {"state": "RUNNING"}}),
            true,
            None,
        ),
        Reply::Stalled => {
            // as a coordinator's long poll would, a little later
            std::thread::sleep(Duration::from_millis(5));
            (json!({"stats": {"state": "RUNNING"}}), true, None)
        }
        Reply::Drip { reply, gap } => {
            let (v, more, _) = page_of(reply, page)?;
            (v, more, Some(*gap))
        }
        Reply::Foreign => (json!({"stats": {"state": "RUNNING"}}), true, None),
        Reply::Busy { times, reply } => {
            if page < *times {
                return None;
            }
            return page_of(reply, page - *times);
        }
    })
}

/// Answers a `GET` on a `nextUri`: the next page of its query.
fn next_page(out: &mut TcpStream, state: &Mutex<State>, target: &str, port: u16) -> std::io::Result<bool> {
    let id = target
        .strip_prefix("/v1/statement/")
        .and_then(|r| r.split('/').nth(1))
        .unwrap_or_default()
        .to_string();
    let (reply, page) = {
        let mut st = lock(state);
        match st.queries.get_mut(&id) {
            Some(q) => {
                q.page += 1;
                (q.reply.clone(), q.page - 1)
            }
            None => return send(out, 404, "no such query", None),
        }
    };
    let Some((mut v, more, gap)) = page_of(&reply, page) else {
        return send(out, 503, "busy", None);
    };
    if let Some(o) = v.as_object_mut() {
        o.insert("id".into(), json!(id));
        if more {
            let host = if matches!(reply, Reply::Foreign) {
                "198.51.100.7"
            } else {
                "127.0.0.1"
            };
            o.insert(
                "nextUri".into(),
                json!(format!(
                    "http://{host}:{port}/v1/statement/executing/{id}/{}",
                    page + 2
                )),
            );
        }
    }
    send(out, 200, &v.to_string(), gap)
}

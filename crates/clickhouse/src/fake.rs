//! A scripted ClickHouse HTTP server on 127.0.0.1 for tests (feature `fake-server`): it reads
//! each `POST /` as ClickHouse's HTTP interface does (the SQL in the body, the user and password
//! in `X-ClickHouse-User` / `X-ClickHouse-Key`), refuses a wrong sign-in with code 516, and
//! answers the statement with what the script gives: rows in `JSONCompactEachRowWithNamesAndTypes`,
//! an error text with its HTTP status, an error in the middle of the rows, rows that never end,
//! or an answer sent one byte at a time. Written for these tests from ClickHouse's public
//! documentation; no real ClickHouse server is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

/// What the server answers to one statement.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Column names and ClickHouse type names, then the rows.
    Rows {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
    },
    /// An error: its HTTP status and text (`Code: 60. DB::Exception: …`).
    Error { status: u16, text: String },
    /// The rows, then an error text in the middle of the answer (HTTP 200 already sent).
    Broken {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
        text: String,
    },
    /// The column lines, then the same row again and again until the client hangs up.
    Endless {
        columns: Vec<(String, String)>,
        row: Vec<Value>,
    },
    /// The rows' answer, each byte `gap` after the last.
    Drip { reply: Box<Reply>, gap: Duration },
}

impl Reply {
    /// `columns` as `(name, type)`, then `rows`.
    pub fn rows(columns: &[(&str, &str)], rows: &[Vec<Value>]) -> Self {
        Reply::Rows {
            columns: columns
                .iter()
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect(),
            rows: rows.to_vec(),
        }
    }

    /// The error ClickHouse gives with `code` (its symbolic `name`) and `message`, with the
    /// HTTP status its interface maps the code to.
    pub fn error(code: u32, name: &str, message: &str) -> Self {
        let status = match code {
            192..=194 | 516 => 401,
            60 | 81 => 404,
            62 | 47 => 400,
            _ => 500,
        };
        Reply::Error {
            status,
            text: format!("Code: {code}. DB::Exception: {message}. ({name}) (version 0.0.0.fake)\n"),
        }
    }
}

/// Answers a statement.
pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// The server's user, its password and its answers.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    pub answer: Answer,
    /// A setting this server is too old for: a request that names it is refused.
    pub unknown_setting: Option<&'static str>,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            answer,
            unknown_setting: None,
        }
    }
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// The statements that passed the sign-in.
    pub queries: Vec<String>,
    /// Each request's target (path and query string).
    pub targets: Vec<String>,
    /// Each request's user, and whether its password was right.
    pub sign_ins: Vec<(String, bool)>,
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
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            // no wait for the client's delayed acknowledgement between the parts of a reply
            let _ = conn.set_nodelay(true);
            let (script, seen) = (script.clone(), Arc::clone(&s2));
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &script, &seen);
            });
        }
    });
    Ok(FakeServer { port, seen })
}

fn note(seen: &Mutex<Seen>, f: impl FnOnce(&mut Seen)) {
    match seen.lock() {
        Ok(mut s) => f(&mut s),
        Err(p) => f(&mut p.into_inner()),
    }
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
        let target = line.split_whitespace().nth(1).unwrap_or("").to_string();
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
        let header = |n: &str| {
            headers
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let len = header("content-length")
            .parse::<usize>()
            .unwrap_or(0)
            .min(16 << 20);
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let sql = String::from_utf8_lossy(&body).into_owned();
        let user = header("x-clickhouse-user");
        let ok = user == script.user && header("x-clickhouse-key") == script.password;
        note(seen, |s| {
            s.targets.push(target.clone());
            s.sign_ins.push((user.clone(), ok));
            if ok {
                s.queries.push(sql.clone());
            }
        });
        let refused = script
            .unknown_setting
            .filter(|s| target.contains(&format!("&{s}=")));
        let reply = if let Some(s) = refused {
            Reply::error(
                115,
                "UNKNOWN_SETTING",
                &format!(
                    "Setting {s} is neither a builtin setting nor started with the prefix 'SQL_' registered for user-defined settings"
                ),
            )
        } else if ok {
            (script.answer)(&sql)
        } else {
            Reply::error(
                516,
                "AUTHENTICATION_FAILED",
                &format!(
                    "{user}: Authentication failed: password is incorrect, or there is no user with such name"
                ),
            )
        };
        if !send(&mut out, &reply)? {
            return Ok(());
        }
    }
}

fn lines(columns: &[(String, String)], rows: &[Vec<Value>]) -> Vec<u8> {
    let names: Vec<&str> = columns.iter().map(|(n, _)| n.as_str()).collect();
    let types: Vec<&str> = columns.iter().map(|(_, t)| t.as_str()).collect();
    let mut out = format!("{}\n{}\n", Value::from(names), Value::from(types));
    for r in rows {
        out.push_str(&Value::Array(r.clone()).to_string());
        out.push('\n');
    }
    out.into_bytes()
}

/// Writes `reply`; false when the connection is to be closed after it.
fn send(out: &mut TcpStream, reply: &Reply) -> std::io::Result<bool> {
    let head = |status: u16, len: Option<usize>| {
        let mut h = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: text/plain; charset=UTF-8\r\n",
            if status == 200 { "OK" } else { "Error" }
        );
        match len {
            Some(n) => h.push_str(&format!("Content-Length: {n}\r\n")),
            None => h.push_str("Connection: close\r\n"),
        }
        h.push_str("\r\n");
        h
    };
    match reply {
        Reply::Rows { columns, rows } => {
            let body = lines(columns, rows);
            out.write_all(head(200, Some(body.len())).as_bytes())?;
            out.write_all(&body)?;
            Ok(true)
        }
        Reply::Error { status, text } => {
            out.write_all(head(*status, Some(text.len())).as_bytes())?;
            out.write_all(text.as_bytes())?;
            Ok(true)
        }
        Reply::Broken { columns, rows, text } => {
            out.write_all(head(200, None).as_bytes())?;
            out.write_all(&lines(columns, rows))?;
            out.write_all(text.as_bytes())?;
            Ok(false)
        }
        Reply::Endless { columns, row } => {
            out.write_all(head(200, None).as_bytes())?;
            out.write_all(&lines(columns, &[]))?;
            let line = format!("{}\n", Value::Array(row.clone()));
            let block = line.repeat(256);
            loop {
                if out.write_all(block.as_bytes()).is_err() {
                    return Ok(false);
                }
            }
        }
        Reply::Drip { reply, gap } => {
            let body = match &**reply {
                Reply::Rows { columns, rows } => lines(columns, rows),
                Reply::Error { text, .. } => text.clone().into_bytes(),
                _ => Vec::new(),
            };
            out.write_all(head(200, Some(body.len())).as_bytes())?;
            for b in &body {
                std::thread::sleep(*gap);
                out.write_all(std::slice::from_ref(b))?;
            }
            Ok(true)
        }
    }
}

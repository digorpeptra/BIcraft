//! A scripted Kusto REST server on 127.0.0.1 for tests (feature `fake-server`): it reads each
//! `POST /v2/rest/query` and `POST /v1/rest/mgmt` as the REST API does (a JSON body with `db`,
//! `csl` and `properties`, the token in `Authorization: Bearer …`), refuses a wrong token with
//! HTTP 401, and answers with what the script gives: rows (v2 frames for a query, a v1 table for
//! a command), progressive frames, an HTTP error, rows then a failed `DataSetCompletion` or an
//! error among the rows, frames that never end, or an answer sent one byte at a time. Written for
//! these tests from Microsoft Learn's REST API pages; no real cluster is involved.
//!
//! Role: serve connector (test)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// What the server answers to one request.
#[derive(Debug, Clone)]
pub enum Reply {
    /// Column names and Kusto type names, then the rows.
    Rows {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
    },
    /// The same rows as progressive frames (`TableHeader`, one `TableFragment` per row,
    /// `TableCompletion`).
    Progressive {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
    },
    /// An HTTP error status and the service's error code and message.
    Error {
        status: u16,
        code: String,
        message: String,
    },
    /// The rows, then a `DataSetCompletion` with `HasErrors` and this error (HTTP 200).
    Partial {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
        code: String,
        message: String,
    },
    /// The rows, then an error object among them, and no completion.
    Broken {
        columns: Vec<(String, String)>,
        rows: Vec<Vec<Value>>,
        code: String,
        message: String,
    },
    /// The header and the start of the table, then the same row again and again until the
    /// client hangs up.
    Endless {
        columns: Vec<(String, String)>,
        row: Vec<Value>,
    },
    /// The answer, each byte `gap` after the last.
    Drip { reply: Box<Reply>, gap: Duration },
}

fn owned(columns: &[(&str, &str)]) -> Vec<(String, String)> {
    columns
        .iter()
        .map(|(n, t)| (n.to_string(), t.to_string()))
        .collect()
}

impl Reply {
    /// `columns` as `(name, type)`, then `rows`.
    pub fn rows(columns: &[(&str, &str)], rows: &[Vec<Value>]) -> Self {
        Reply::Rows {
            columns: owned(columns),
            rows: rows.to_vec(),
        }
    }

    /// An HTTP 400 with the service's error.
    pub fn error(code: &str, message: &str) -> Self {
        Reply::Error {
            status: 400,
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Answers a request: its database (empty when none), its text, and whether it is a
/// management command.
pub type Answer = Arc<dyn Fn(&str, &str, bool) -> Reply + Send + Sync>;

/// The server's token and its answers.
#[derive(Clone)]
pub struct Script {
    pub token: String,
    pub answer: Answer,
}

impl Script {
    pub fn new(token: &str, answer: Answer) -> Self {
        Self {
            token: token.into(),
            answer,
        }
    }
}

/// One request the server read.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub path: String,
    pub db: String,
    pub csl: String,
    /// The `properties` member as JSON text.
    pub properties: String,
    pub request_id: String,
    /// Whether the bearer token was right.
    pub authorized: bool,
}

/// What the server saw.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub requests: Vec<Request>,
}

impl Seen {
    /// The texts of the authorized requests.
    pub fn queries(&self) -> Vec<String> {
        self.requests
            .iter()
            .filter(|r| r.authorized)
            .map(|r| r.csl.clone())
            .collect()
    }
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

    /// The cluster argument that reaches it (`127.0.0.1:port`).
    pub fn cluster(&self) -> String {
        format!("127.0.0.1:{}", self.port)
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
            let (script, seen) = (script.clone(), Arc::clone(&s2));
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
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let authorized = header("authorization") == format!("Bearer {}", script.token);
        let req = Request {
            path: path.clone(),
            db: text("db"),
            csl: text("csl"),
            properties: body.get("properties").map(Value::to_string).unwrap_or_default(),
            request_id: header("x-ms-client-request-id"),
            authorized,
        };
        match seen.lock() {
            Ok(mut s) => s.requests.push(req.clone()),
            Err(p) => p.into_inner().requests.push(req.clone()),
        }
        let mgmt = path.starts_with("/v1/rest/mgmt");
        let reply = if !authorized {
            Reply::Error {
                status: 401,
                code: "Unauthorized".into(),
                message: "The token is not valid for this cluster".into(),
            }
        } else if !(mgmt || path.starts_with("/v2/rest/query")) {
            Reply::Error {
                status: 404,
                code: "NotFound".into(),
                message: format!("no endpoint {path}"),
            }
        } else {
            (script.answer)(&req.db, &req.csl, mgmt)
        };
        if !send(&mut out, &reply, mgmt)? {
            return Ok(());
        }
    }
}

fn column_defs(columns: &[(String, String)]) -> Value {
    Value::Array(
        columns
            .iter()
            .map(|(n, t)| json!({"ColumnName": n, "ColumnType": t}))
            .collect(),
    )
}

const HEADER: &str = r#"{"FrameType":"DataSetHeader","IsProgressive":false,"Version":"v2.0"}"#;
const COMPLETION: &str = r#"{"FrameType":"DataSetCompletion","HasErrors":false,"Cancelled":false}"#;

fn error_object(code: &str, message: &str) -> Value {
    json!({"error": {"code": code, "message": "Request is invalid and cannot be executed.", "@type": "Kusto.Data.Exceptions.FakeException", "@message": message, "@permanent": true}})
}

/// The body of a reply that is not an endless or dripping one.
fn body(reply: &Reply, mgmt: bool) -> (u16, Vec<u8>) {
    let table = |kind: &str, columns: &[(String, String)], rows: &[Vec<Value>]| {
        json!({"FrameType": "DataTable", "TableId": 1, "TableKind": kind, "TableName": "PrimaryResult",
               "Columns": column_defs(columns), "Rows": rows})
    };
    let props = json!({"FrameType": "DataTable", "TableId": 0, "TableKind": "QueryProperties",
                       "TableName": "@ExtendedProperties", "Columns": [{"ColumnName": "Value", "ColumnType": "dynamic"}],
                       "Rows": [[{"Visualization": null}]]});
    match reply {
        Reply::Rows { columns, rows } if mgmt => {
            let defs: Vec<Value> = columns
                .iter()
                .map(|(n, t)| json!({"ColumnName": n, "DataType": "String", "ColumnType": t}))
                .collect();
            let v = json!({"Tables": [{"TableName": "Table_0", "Columns": defs, "Rows": rows}]});
            (200, v.to_string().into_bytes())
        }
        Reply::Rows { columns, rows } => {
            let body = format!(
                "[{HEADER},\n{props},\n{},\n{COMPLETION}]",
                table("PrimaryResult", columns, rows)
            );
            (200, body.into_bytes())
        }
        Reply::Progressive { columns, rows } => {
            let mut frames = vec![
                HEADER.to_string(),
                json!({"FrameType": "TableHeader", "TableId": 0, "TableKind": "PrimaryResult",
                       "TableName": "PrimaryResult", "Columns": column_defs(columns)})
                .to_string(),
            ];
            for r in rows {
                frames.push(
                    json!({"FrameType": "TableFragment", "TableFragmentType": "DataAppend", "TableId": 0, "Rows": [r]})
                        .to_string(),
                );
                frames.push(
                    json!({"FrameType": "TableProgress", "TableId": 0, "TableProgress": 50.0}).to_string(),
                );
            }
            frames.push(
                json!({"FrameType": "TableCompletion", "TableId": 0, "RowCount": rows.len()}).to_string(),
            );
            frames.push(COMPLETION.to_string());
            (200, format!("[{}]", frames.join(",\n")).into_bytes())
        }
        Reply::Error {
            status,
            code,
            message,
        } => (*status, error_object(code, message).to_string().into_bytes()),
        Reply::Partial {
            columns,
            rows,
            code,
            message,
        } => {
            let done = json!({"FrameType": "DataSetCompletion", "HasErrors": true, "Cancelled": false,
                              "OneApiErrors": [error_object(code, message)]});
            let body = format!("[{HEADER},\n{},\n{done}]", table("PrimaryResult", columns, rows));
            (200, body.into_bytes())
        }
        Reply::Broken {
            columns,
            rows,
            code,
            message,
        } => {
            let mut all: Vec<Value> = rows.iter().map(|r| Value::Array(r.clone())).collect();
            all.push(json!({"OneApiErrors": [error_object(code, message)]}));
            let body = format!(
                "[{HEADER},\n{}",
                json!({"FrameType": "DataTable", "TableId": 1, "TableKind": "PrimaryResult",
                       "TableName": "PrimaryResult", "Columns": column_defs(columns), "Rows": all})
            );
            (200, body.into_bytes())
        }
        Reply::Endless { .. } | Reply::Drip { .. } => (500, Vec::new()),
    }
}

/// Writes `reply`; false when the connection is to be closed after it.
fn send(out: &mut TcpStream, reply: &Reply, mgmt: bool) -> std::io::Result<bool> {
    let head = |status: u16, len: Option<usize>| {
        let mut h = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\n",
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
        Reply::Endless { columns, row } => {
            out.write_all(head(200, None).as_bytes())?;
            let start = format!(
                "[{HEADER},\n{{\"FrameType\":\"DataTable\",\"TableId\":1,\"TableKind\":\"PrimaryResult\",\"TableName\":\"PrimaryResult\",\"Columns\":{},\"Rows\":[{}",
                column_defs(columns),
                Value::Array(row.clone())
            );
            out.write_all(start.as_bytes())?;
            let block = format!(",{}", Value::Array(row.clone())).repeat(256);
            loop {
                if out.write_all(block.as_bytes()).is_err() {
                    return Ok(false);
                }
            }
        }
        Reply::Drip { reply, gap } => {
            let (status, bytes) = body(reply, mgmt);
            out.write_all(head(status, Some(bytes.len())).as_bytes())?;
            for b in &bytes {
                std::thread::sleep(*gap);
                out.write_all(std::slice::from_ref(b))?;
            }
            Ok(true)
        }
        Reply::Broken { .. } => {
            let (status, bytes) = body(reply, mgmt);
            out.write_all(head(status, None).as_bytes())?;
            out.write_all(&bytes)?;
            Ok(false)
        }
        other => {
            let (status, bytes) = body(other, mgmt);
            out.write_all(head(status, Some(bytes.len())).as_bytes())?;
            out.write_all(&bytes)?;
            Ok(true)
        }
    }
}

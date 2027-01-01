//! A scripted Exasol server on 127.0.0.1 for tests (feature `fake-server`): with TLS (a test
//! certificate for `localhost` and `127.0.0.1`, signed by [`CA_PEM`]) or plain TCP, it answers
//! the WebSocket opening handshake, then the commands of Exasol's WebSocket API as text frames:
//! `login` with its test RSA key ([`PUBLIC_KEY_PEM`]), the sign-in (decrypting the password and
//! refusing a wrong one with `08004`), `execute` through its script (columns and the first rows
//! in the answer, a handle when more remain), `fetch` by handle and position, `closeResultSet`
//! and `disconnect`. It can also misbehave as its script says (raw bytes, endless frames, pings
//! between frames). Everything is written by hand from docs/formats/exasol.md; no real Exasol
//! server is involved.
//!
//! Role: serve connector (test)

use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::json::{self, Json, num, obj, text};
use crate::ws::{self, op};

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");
/// The fake server's RSA key for the password (`n=`, `e=`, `d=` in hexadecimal).
const LOGIN_KEY: &str = include_str!("../testdata/login-key.txt");
/// The same public key in PEM, as `publicKeyPem` sends it.
pub const PUBLIC_KEY_PEM: &str = include_str!("../testdata/login-pub.pem");

/// The session id the fake server opens.
pub const SESSION: i64 = 1_234_567_890_123;

fn key_part(name: &str) -> &'static str {
    LOGIN_KEY
        .lines()
        .find_map(|l| l.strip_prefix(name).and_then(|r| r.strip_prefix('=')))
        .unwrap_or_default()
}

/// A column of a fake answer: its name and its `dataType` as JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    pub data_type: String,
}

impl Col {
    pub fn new(name: &str, data_type: &str) -> Self {
        Self {
            name: name.into(),
            data_type: data_type.into(),
        }
    }

    /// `DECIMAL(precision, scale)`.
    pub fn decimal(name: &str, precision: u32, scale: u32) -> Self {
        Self::new(
            name,
            &format!(r#"{{"type":"DECIMAL","precision":{precision},"scale":{scale}}}"#),
        )
    }

    /// `VARCHAR(size)`.
    pub fn varchar(name: &str) -> Self {
        Self::new(name, r#"{"type":"VARCHAR","size":2000000,"characterSet":"UTF8"}"#)
    }

    /// A type with no attributes (`BOOLEAN`, `DATE`, `DOUBLE`, `TIMESTAMP`, …).
    pub fn of(name: &str, ty: &str) -> Self {
        Self::new(name, &format!(r#"{{"type":"{ty}"}}"#))
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of JSON values (as JSON text, `null` for NULL).
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<String>>,
    },
    /// A row count (a statement that returns no rows).
    Count(u64),
    /// An error: SQL code and text.
    Error(String, String),
    /// These bytes, sent as they are in place of the answer (hostile servers); the server then
    /// closes the connection.
    Raw(Vec<u8>),
    /// Frames without end: a text frame without its final bit, then continuations forever.
    Endless,
    /// Pong frames without end, never an answer.
    Pongs,
    /// No answer: the statement runs until it is aborted.
    Runs,
}

impl Reply {
    /// Rows from `&str` cells (JSON text each).
    pub fn rows(columns: &[Col], rows: &[&[&str]]) -> Self {
        Reply::Rows {
            columns: columns.to_vec(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.to_string()).collect())
                .collect(),
        }
    }

    pub fn error(code: &str, text: &str) -> Self {
        Reply::Error(code.into(), text.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    /// TLS from the first byte, else plain TCP.
    pub tls: bool,
    /// Rows per message: the answer holds the first ones, `fetch` the others.
    pub block: usize,
    /// A ping frame before each answer (the client must answer it with a pong).
    pub ping: bool,
    /// Send each answer in fragments of this many bytes (0: one frame).
    pub fragment: usize,
    /// The `Sec-WebSocket-Accept` value is wrong.
    pub bad_accept: bool,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            tls: true,
            block: 1000,
            ping: false,
            fragment: 0,
            bad_accept: false,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The statements run, in order.
    pub queries: Vec<String>,
    /// The users of the sign-ins.
    pub logins: Vec<String>,
    /// How each sign-in ended: `ok` or `refused`.
    pub auth: Vec<String>,
    /// The `protocolVersion` of each `login`.
    pub versions: Vec<i64>,
    /// The `attributes` of each sign-in, as JSON text.
    pub attributes: Vec<String>,
    /// Each `fetch`'s handle, start position and byte count.
    pub fetches: Vec<(i64, u64, u64)>,
    /// `closeResultSet` and `disconnect` commands.
    pub closes: usize,
    pub disconnects: usize,
    /// `abortQuery` messages.
    pub aborts: usize,
    /// Pongs the client sent.
    pub pongs: usize,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `Exasol.Database` for it: `127.0.0.1:<port>`.
    pub fn server(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// The SHA-256 fingerprint of the fake server's certificate (upper-case hexadecimal).
pub fn fingerprint() -> String {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    CertificateDer::pem_slice_iter(CERT_PEM)
        .next()
        .and_then(Result::ok)
        .map(|c| crate::tls::fingerprint_of(c.as_ref()))
        .unwrap_or_default()
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Starts a server with `script` on an ephemeral port of 127.0.0.1.
pub fn start(script: Script) -> io::Result<FakeServer> {
    let tls = bicraft_data::wire::fake::server_config(CERT_PEM, KEY_PEM, false)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        seen: l.seen,
        _thread: l.thread,
    })
}

fn note(seen: &Mutex<Seen>, f: impl FnOnce(&mut Seen)) {
    if let Ok(mut s) = seen.lock() {
        f(&mut s);
    }
}

fn serve(stream: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    if script.tls {
        let conn = ServerConnection::new(tls).map_err(other)?;
        let mut s = StreamOwned::new(conn, stream);
        session(&mut s, script, seen)
    } else {
        let mut s = stream;
        session(&mut s, script, seen)
    }
}

/// The open result sets of a session: handle → (columns, rows).
type Open = Vec<(i64, Vec<Col>, Vec<Vec<String>>)>;

fn send<S: Write>(s: &mut S, script: &Script, message: &str) -> io::Result<()> {
    if script.ping {
        s.write_all(&ws::frame(op::PING, true, b"beat", None))?;
    }
    let b = message.as_bytes();
    if script.fragment == 0 || b.len() <= script.fragment {
        s.write_all(&ws::frame(op::TEXT, true, b, None))?;
    } else {
        let parts: Vec<&[u8]> = b.chunks(script.fragment).collect();
        for (i, p) in parts.iter().enumerate() {
            let opcode = if i == 0 { op::TEXT } else { op::CONTINUATION };
            s.write_all(&ws::frame(opcode, i + 1 == parts.len(), p, None))?;
        }
    }
    s.flush()
}

fn ok(data: Json) -> String {
    obj(vec![("status", text("ok")), ("responseData", data)]).to_text()
}

fn error(code: &str, message: &str) -> String {
    obj(vec![
        ("status", text("error")),
        (
            "exception",
            obj(vec![("text", text(message)), ("sqlCode", text(code))]),
        ),
    ])
    .to_text()
}

/// The rows `rows` column by column.
fn data(columns: usize, rows: &[Vec<String>]) -> io::Result<Json> {
    let mut cols = vec![Vec::with_capacity(rows.len()); columns];
    for r in rows {
        for (c, v) in cols.iter_mut().zip(r) {
            c.push(json::parse(v).map_err(other)?);
        }
    }
    Ok(Json::Arr(cols.into_iter().map(Json::Arr).collect()))
}

fn session<S: Read + Write>(s: &mut S, script: &Script, seen: &Mutex<Seen>) -> io::Result<()> {
    // the opening handshake
    let key = {
        let mut r = BufReader::with_capacity(1, &mut *s);
        let lines = ws::read_head(&mut r).map_err(other)?;
        ws::header(&lines, "Sec-WebSocket-Key")
            .map(str::to_string)
            .ok_or_else(|| other("no key"))?
    };
    let accept = if script.bad_accept {
        "AAAA".to_string()
    } else {
        ws::accept_of(&key)
    };
    s.write_all(
        format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        )
        .as_bytes(),
    )?;
    s.flush()?;
    let mut open: Open = Vec::new();
    let mut next_handle = 1i64;
    loop {
        let f = match ws::read_frame(s, 64 << 20, true) {
            Ok(f) => f,
            Err(_) => return Ok(()),
        };
        match f.opcode {
            op::CLOSE => return Ok(()),
            op::PONG => {
                note(seen, |n| n.pongs += 1);
                continue;
            }
            op::PING => continue,
            _ => {}
        }
        let request = json::parse(&String::from_utf8_lossy(&f.payload)).map_err(other)?;
        let command = request.get("command").and_then(Json::as_str);
        let reply = match command {
            Some("login") => {
                let v = request.get("protocolVersion").and_then(Json::as_i64).unwrap_or(0);
                note(seen, |n| n.versions.push(v));
                ok(obj(vec![
                    ("publicKeyPem", text(PUBLIC_KEY_PEM)),
                    ("publicKeyModulus", text(key_part("n"))),
                    ("publicKeyExponent", text(key_part("e"))),
                ]))
            }
            None if request.get("username").is_some() => {
                let user = request.get("username").and_then(Json::as_str).unwrap_or_default();
                let cipher = request.get("password").and_then(Json::as_str).unwrap_or_default();
                let attrs = request.get("attributes").map(Json::to_text).unwrap_or_default();
                let password = crate::rsa::decrypt(key_part("n"), key_part("d"), cipher);
                let right = user == script.user && password.as_deref() == Some(script.password.as_bytes());
                note(seen, |n| {
                    n.logins.push(user.to_string());
                    n.auth.push(if right { "ok" } else { "refused" }.to_string());
                    n.attributes.push(attrs);
                });
                if right {
                    ok(obj(vec![
                        ("sessionId", num(SESSION)),
                        ("protocolVersion", num(3)),
                        ("releaseVersion", text("8.0.0")),
                        ("databaseName", text("FAKE")),
                        ("productName", text("Exasol")),
                        ("maxDataMessageSize", num(64 << 20)),
                        ("identifierQuoteString", text("\"")),
                    ]))
                } else {
                    let r = error("08004", "Connection exception - authentication failed.");
                    send(s, script, &r)?;
                    return Ok(());
                }
            }
            Some("execute") => {
                let sql = request.get("sqlText").and_then(Json::as_str).unwrap_or_default();
                note(seen, |n| n.queries.push(sql.to_string()));
                match (script.answer)(sql) {
                    Reply::Rows { columns, rows } => {
                        let first: Vec<Vec<String>> = rows.iter().take(script.block).cloned().collect();
                        let cols = Json::Arr(
                            columns
                                .iter()
                                .map(|c| {
                                    Ok(obj(vec![
                                        ("name", text(&c.name)),
                                        ("dataType", json::parse(&c.data_type).map_err(other)?),
                                    ]))
                                })
                                .collect::<io::Result<_>>()?,
                        );
                        let mut rs = vec![
                            ("numColumns", num(columns.len() as i64)),
                            ("numRows", num(rows.len() as i64)),
                            ("numRowsInMessage", num(first.len() as i64)),
                            ("columns", cols),
                            ("data", data(columns.len(), &first)?),
                        ];
                        if rows.len() > first.len() {
                            rs.push(("resultSetHandle", num(next_handle)));
                            open.push((next_handle, columns.clone(), rows.clone()));
                            next_handle += 1;
                        }
                        ok(obj(vec![
                            ("numResults", num(1)),
                            (
                                "results",
                                Json::Arr(vec![obj(vec![
                                    ("resultType", text("resultSet")),
                                    ("resultSet", obj(rs)),
                                ])]),
                            ),
                        ]))
                    }
                    Reply::Count(n) => ok(obj(vec![
                        ("numResults", num(1)),
                        (
                            "results",
                            Json::Arr(vec![obj(vec![
                                ("resultType", text("rowCount")),
                                ("rowCount", Json::Num(n.to_string())),
                            ])]),
                        ),
                    ])),
                    Reply::Error(code, message) => error(&code, &message),
                    Reply::Runs => continue,
                    Reply::Raw(bytes) => {
                        s.write_all(&bytes)?;
                        s.flush()?;
                        return Ok(());
                    }
                    Reply::Endless => {
                        s.write_all(&ws::frame(op::TEXT, false, b"{", None))?;
                        let chunk = ws::frame(op::CONTINUATION, false, &[b' '; 4096], None);
                        loop {
                            s.write_all(&chunk)?;
                        }
                    }
                    Reply::Pongs => {
                        let pong = ws::frame(op::PONG, true, b"", None);
                        loop {
                            s.write_all(&pong)?;
                        }
                    }
                }
            }
            Some("fetch") => {
                let handle = request.get("resultSetHandle").and_then(Json::as_i64).unwrap_or(0);
                let start = request
                    .get("startPosition")
                    .and_then(Json::as_i64)
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0);
                let bytes = request
                    .get("numBytes")
                    .and_then(Json::as_i64)
                    .and_then(|v| u64::try_from(v).ok())
                    .unwrap_or(0);
                note(seen, |n| n.fetches.push((handle, start, bytes)));
                match open.iter().find(|(h, _, _)| *h == handle) {
                    Some((_, columns, rows)) => {
                        let part: Vec<Vec<String>> = rows
                            .iter()
                            .skip(usize::try_from(start).unwrap_or(usize::MAX))
                            .take(script.block)
                            .cloned()
                            .collect();
                        ok(obj(vec![
                            ("numRows", num(part.len() as i64)),
                            ("data", data(columns.len(), &part)?),
                        ]))
                    }
                    None => error("42000", "invalid result set handle"),
                }
            }
            Some("closeResultSet") => {
                note(seen, |n| n.closes += 1);
                if let Some(h) = request
                    .get("resultSetHandles")
                    .and_then(Json::as_array)
                    .and_then(|a| a.first())
                    .and_then(Json::as_i64)
                {
                    open.retain(|(x, _, _)| *x != h);
                }
                ok(Json::Null)
            }
            Some("abortQuery") => {
                note(seen, |n| n.aborts += 1);
                continue;
            }
            Some("disconnect") => {
                note(seen, |n| n.disconnects += 1);
                send(s, script, &ok(Json::Null))?;
                return Ok(());
            }
            _ => error("42000", "unknown command"),
        };
        send(s, script, &reply)?;
    }
}

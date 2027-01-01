//! A scripted HiveServer2 server on 127.0.0.1 for tests (feature `fake-server`): with TLS (a
//! test certificate for `localhost` and `127.0.0.1`, signed by [`CA_PEM`]) or plain TCP, it
//! speaks Thrift's binary protocol in SASL frames (checking the `PLAIN` user and password of its
//! script, refusing others with `BAD`), as bare messages (`NOSASL`), or over HTTP (checking the
//! basic authentication, refusing others with 401). It answers `OpenSession`,
//! `ExecuteStatement` through its script (a number of `RUNNING` polls first), `GetSchemas` and
//! `GetTables` from its table list, `GetOperationStatus`, `GetResultSetMetadata`,
//! `FetchResults` (at most the `maxRows` asked for; `hasMoreRows` always false, as Hive sends
//! it), `CancelOperation`, `CloseOperation` and `CloseSession`. Everything is written by hand
//! from docs/formats/hiveserver2.md; no real server is involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use base64::Engine as _;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::cli::{PROTOCOL_V10, method, state, status};
use crate::conn::{plain_response, sasl, sasl_message};
use crate::thrift::{self, Fields, Val, kind, ty};
use crate::types::id;

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// How the fake server takes its messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Sasl,
    NoSasl,
    Http,
}

/// A column of a fake answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    /// Its `TTypeId`.
    pub type_id: i32,
    pub precision: Option<i32>,
    pub scale: Option<i32>,
    /// Described as a complex type (an array entry) rather than a primitive one.
    pub complex: bool,
}

impl Col {
    pub fn new(name: &str, type_id: i32) -> Self {
        Self {
            name: name.into(),
            type_id,
            precision: None,
            scale: None,
            complex: false,
        }
    }

    /// A `DECIMAL(precision, scale)` column.
    pub fn decimal(name: &str, precision: i32, scale: i32) -> Self {
        Self {
            precision: Some(precision),
            scale: Some(scale),
            ..Self::new(name, id::DECIMAL)
        }
    }

    /// An `ARRAY` column, its values sent as text.
    pub fn array(name: &str) -> Self {
        Self {
            complex: true,
            ..Self::new(name, id::ARRAY)
        }
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of values in text form (`None`: NULL): numbers as digits, booleans
    /// `true`/`false`, binary values as hexadecimal digits, everything else as the server's text.
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// `ExecuteStatement` fails: error code, SQL state, message.
    Error(i32, String, String),
    /// The statement starts, then ends in `ERROR_STATE` with this message.
    FailLater(String),
    /// These bytes, sent as they are in place of the `ExecuteStatement` reply (in a frame for
    /// SASL, as the HTTP body); the server then stops.
    Raw(Vec<u8>),
}

impl Reply {
    /// Rows from `&str` cells.
    pub fn rows(columns: &[Col], rows: &[&[Option<&str>]]) -> Self {
        Reply::Rows {
            columns: columns.to_vec(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.map(str::to_string)).collect())
                .collect(),
        }
    }

    pub fn error(code: i32, state: &str, message: &str) -> Self {
        Reply::Error(code, state.into(), message.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub mode: Mode,
    pub tls: bool,
    pub user: String,
    pub password: String,
    /// The `TProtocolVersion` it answers (V10 by default).
    pub protocol: i32,
    /// `RUNNING` answers to `GetOperationStatus` before `FINISHED`.
    pub polls: u32,
    /// How long each of them is held back, as HiveServer2 and Spark hold theirs (5 s, unless the
    /// operation ends before).
    pub held: Duration,
    /// Every other fetch has no row ready yet and says that more come, as Impala answers past
    /// `FETCH_ROWS_TIMEOUT_MS`.
    pub idle: bool,
    /// Most bytes of a SASL frame: a longer reply is in several, as Impala's.
    pub frame: usize,
    /// It hangs up on a wrong password, as Impala does, without a word.
    pub silent: bool,
    /// Names of result columns come in lower case, as Hive's.
    pub lower_names: bool,
    /// Schema, name and `TABLE_TYPE` of each table `GetTables` lists.
    pub tables: Vec<(String, String, String)>,
    /// Schema, table and columns of each table `GetColumns` describes.
    pub columns: Vec<(String, String, Vec<Col>)>,
    /// The `GetInfo` answers for the DBMS name (and the server name) and version.
    pub dbms: (String, String),
    pub answer: Answer,
}

impl Script {
    pub fn new(mode: Mode, user: &str, password: &str, answer: Answer) -> Self {
        Self {
            mode,
            tls: true,
            user: user.into(),
            password: password.into(),
            protocol: PROTOCOL_V10,
            polls: 1,
            held: Duration::ZERO,
            idle: false,
            frame: usize::MAX,
            silent: false,
            lower_names: false,
            tables: Vec::new(),
            columns: Vec::new(),
            dbms: ("Apache Hive".into(), "3.1.3".into()),
            answer,
        }
    }

    /// With the tables of `GetTables`.
    pub fn tables(mut self, tables: &[(&str, &str, &str)]) -> Self {
        self.tables = tables
            .iter()
            .map(|(s, n, t)| (s.to_string(), n.to_string(), t.to_string()))
            .collect();
        self
    }

    /// With the columns `GetColumns` describes for `schema.table`.
    pub fn columns(mut self, schema: &str, table: &str, columns: &[Col]) -> Self {
        self.columns.push((schema.into(), table.into(), columns.to_vec()));
        self
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The statements run, in order.
    pub statements: Vec<String>,
    /// The users of `OpenSession` (`""` when none was sent).
    pub users: Vec<String>,
    /// The users the transport signed in (SASL `PLAIN`, basic authentication).
    pub logins: Vec<String>,
    /// Sign-ins refused.
    pub refused: usize,
    /// The configuration of the last `OpenSession`.
    pub configuration: Vec<(String, String)>,
    /// The `maxRows` of each `FetchResults`.
    pub fetches: Vec<i64>,
    /// `GetOperationStatus` calls.
    pub polls: usize,
    /// The schema patterns of `GetTables`.
    pub table_patterns: Vec<String>,
    pub closed_operations: usize,
    pub canceled_operations: usize,
    pub closed_sessions: usize,
    /// Every call's method name, in order (those it does not answer too).
    pub calls: Vec<String>,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    mode: Mode,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text for it: `127.0.0.1:<port>`, or for HTTP
    /// `http://127.0.0.1:<port>/cliservice`.
    pub fn server(&self) -> String {
        match self.mode {
            Mode::Http => format!("http://127.0.0.1:{}/cliservice", self.port),
            _ => format!("127.0.0.1:{}", self.port),
        }
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Starts a server with `script` on an ephemeral port of 127.0.0.1.
pub fn start(script: Script) -> io::Result<FakeServer> {
    let mode = script.mode;
    let tls = bicraft_data::wire::fake::server_config(CERT_PEM, KEY_PEM, false)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        mode,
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
        let s = StreamOwned::new(conn, stream);
        session(BufReader::new(s), script, seen)
    } else {
        session(BufReader::new(stream), script, seen)
    }
}

/// What one reply does.
enum Out {
    Reply(Vec<u8>),
    /// Send these bytes, then stop.
    Raw(Vec<u8>),
}

fn session<S: Read + Write>(mut s: BufReader<S>, script: &Script, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut st = State::default();
    match script.mode {
        Mode::Sasl => {
            let mut head = [0u8; 5];
            s.read_exact(&mut head)?;
            let mut mech = vec![0u8; u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize];
            s.read_exact(&mut mech)?;
            s.read_exact(&mut head)?;
            let mut response = vec![0u8; u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize];
            s.read_exact(&mut response)?;
            // the response frame is COMPLETE from BIcraft's client, OK from Power BI Desktop's
            // Spark driver (docs/formats/desktop-connectors.md)
            let ok = (head[0] == sasl::COMPLETE || head[0] == sasl::OK)
                && mech == b"PLAIN"
                && response == plain_response(&script.user, &script.password);
            let user = response.split(|b| *b == 0).nth(1).unwrap_or_default();
            let user = String::from_utf8_lossy(user).into_owned();
            if !ok {
                note(seen, |n| n.refused += 1);
                if script.silent {
                    return Ok(());
                }
                let w = s.get_mut();
                w.write_all(&sasl_message(sasl::BAD, b"Error validating the login"))?;
                return w.flush();
            }
            note(seen, |n| n.logins.push(user));
            let w = s.get_mut();
            w.write_all(&sasl_message(sasl::COMPLETE, b""))?;
            w.flush()?;
            loop {
                let mut len = [0u8; 4];
                if s.read_exact(&mut len).is_err() {
                    return Ok(());
                }
                let mut frame = vec![0u8; u32::from_be_bytes(len) as usize];
                s.read_exact(&mut frame)?;
                let out = handle(&mut frame.as_slice(), script, seen, &mut st)?;
                let (bytes, stop) = match out {
                    Out::Reply(b) => (b, false),
                    Out::Raw(b) => (b, true),
                };
                let w = s.get_mut();
                for part in bytes.chunks(script.frame) {
                    w.write_all(&u32::try_from(part.len()).map_err(other)?.to_be_bytes())?;
                    w.write_all(part)?;
                }
                w.flush()?;
                if stop {
                    return Ok(());
                }
            }
        }
        Mode::NoSasl => loop {
            if s.fill_buf()?.is_empty() {
                return Ok(());
            }
            let out = handle(&mut s, script, seen, &mut st)?;
            let w = s.get_mut();
            match out {
                Out::Reply(b) => {
                    w.write_all(&b)?;
                    w.flush()?;
                }
                Out::Raw(b) => {
                    w.write_all(&b)?;
                    return w.flush();
                }
            }
        },
        Mode::Http => {
            let expected = format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD
                    .encode(format!("{}:{}", script.user, script.password))
            );
            loop {
                let mut length = 0usize;
                let mut authorization = String::new();
                let mut first = true;
                loop {
                    let mut line = String::new();
                    if s.read_line(&mut line)? == 0 {
                        return Ok(());
                    }
                    let line = line.trim_end();
                    if line.is_empty() {
                        if first {
                            continue;
                        }
                        break;
                    }
                    first = false;
                    if let Some((k, v)) = line.split_once(':') {
                        match k.trim().to_ascii_lowercase().as_str() {
                            "content-length" => length = v.trim().parse().map_err(other)?,
                            "authorization" => authorization = v.trim().to_string(),
                            _ => {}
                        }
                    }
                }
                let mut body = vec![0u8; length];
                s.read_exact(&mut body)?;
                if authorization != expected {
                    note(seen, |n| n.refused += 1);
                    let w = s.get_mut();
                    w.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")?;
                    w.flush()?;
                    continue;
                }
                if st.opened == 0 {
                    note(seen, |n| n.logins.push(script.user.clone()));
                }
                let out = handle(&mut body.as_slice(), script, seen, &mut st)?;
                let (bytes, stop) = match out {
                    Out::Reply(b) => (b, false),
                    Out::Raw(b) => (b, true),
                };
                let w = s.get_mut();
                write!(
                    w,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-thrift\r\nContent-Length: {}\r\n\r\n",
                    bytes.len()
                )?;
                w.write_all(&bytes)?;
                w.flush()?;
                if stop {
                    return Ok(());
                }
            }
        }
    }
}

/// An operation of the session.
struct Op {
    columns: Vec<Col>,
    rows: Vec<Vec<Option<String>>>,
    polls_left: u32,
    fail: Option<String>,
    fetched: usize,
}

#[derive(Default)]
struct State {
    /// The last fetch had no row ready.
    idle: bool,
    opened: usize,
    next: u8,
    ops: HashMap<Vec<u8>, Op>,
}

/// The `TGetInfoType` values the fake answers.
mod info_type {
    pub const SERVER_NAME: i32 = 13;
    pub const DBMS_NAME: i32 = 17;
    pub const DBMS_VER: i32 = 18;
}

fn ok() -> Val {
    Val::Struct(Fields::new().with(1, Val::I32(status::SUCCESS)))
}

fn handle_id(n: u8) -> Val {
    Val::Struct(
        Fields::new()
            .with(1, Val::Bin(vec![n; 16]))
            .with(2, Val::Bin(vec![0xA5; 16])),
    )
}

fn guid_of(op: Option<&Fields>) -> Vec<u8> {
    op.and_then(|o| o.strct(1))
        .and_then(|h| h.bin(1))
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

/// Whether `text` matches the `GetTables` pattern `p` (`%` any run, `_` any one character).
fn like(p: &[char], text: &[char]) -> bool {
    match p.split_first() {
        None => text.is_empty(),
        Some(('%', rest)) => (0..=text.len()).any(|i| like(rest, text.get(i..).unwrap_or_default())),
        Some((c, rest)) => match text.split_first() {
            Some((t, trest)) if *c == '_' || c == t => like(rest, trest),
            _ => false,
        },
    }
}

fn handle<R: Read>(r: &mut R, script: &Script, seen: &Mutex<Seen>, st: &mut State) -> io::Result<Out> {
    let m = thrift::read_message(r, 64 << 20).map_err(other)?;
    let arg = m.body.strct(1).cloned().unwrap_or_default();
    let mut resp = Fields::new();
    note(seen, |n| n.calls.push(m.name.clone()));
    // results are read only once the operation finished, as HiveServer2 requires
    if matches!(
        m.name.as_str(),
        method::GET_RESULT_SET_METADATA | method::FETCH_RESULTS
    ) && st
        .ops
        .get(&guid_of(arg.strct(1)))
        .is_some_and(|o| o.polls_left > 0 || o.fail.is_some())
    {
        let e = Fields::new().with(
            1,
            Val::Struct(
                Fields::new()
                    .with(1, Val::I32(status::ERROR))
                    .with(5, Val::text("Expected state FINISHED, but found RUNNING")),
            ),
        );
        return thrift::message(
            &m.name,
            kind::REPLY,
            m.seq,
            &Fields::new().with(0, Val::Struct(e)),
        )
        .map(Out::Reply)
        .map_err(other);
    }
    let new_op = |st: &mut State, op: Op| {
        st.next = st.next.wrapping_add(1);
        st.ops.insert(vec![st.next; 16], op);
        Val::Struct(
            Fields::new()
                .with(1, handle_id(st.next))
                .with(2, Val::I32(0))
                .with(3, Val::Bool(true)),
        )
    };
    match m.name.as_str() {
        method::OPEN_SESSION => {
            st.opened += 1;
            let user = arg.text(2).unwrap_or_default();
            let conf = match arg.get(4) {
                Some(Val::Map(_, _, pairs)) => pairs
                    .iter()
                    .filter_map(|(k, v)| match (k, v) {
                        (Val::Bin(k), Val::Bin(v)) => Some((
                            String::from_utf8_lossy(k).into_owned(),
                            String::from_utf8_lossy(v).into_owned(),
                        )),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            note(seen, |n| {
                n.users.push(user);
                n.configuration = conf;
            });
            resp = resp
                .with(1, ok())
                .with(2, Val::I32(script.protocol))
                .with(3, Val::Struct(Fields::new().with(1, handle_id(0xEE))));
        }
        method::EXECUTE_STATEMENT => {
            let sql = arg.text(2).unwrap_or_default();
            note(seen, |n| n.statements.push(sql.clone()));
            match (script.answer)(&sql) {
                Reply::Rows { mut columns, rows } => {
                    if script.lower_names {
                        for c in &mut columns {
                            c.name = c.name.to_lowercase();
                        }
                    }
                    let h = new_op(
                        st,
                        Op {
                            columns,
                            rows,
                            polls_left: script.polls,
                            fail: None,
                            fetched: 0,
                        },
                    );
                    resp = resp.with(1, ok()).with(2, h);
                }
                Reply::FailLater(message) => {
                    let h = new_op(
                        st,
                        Op {
                            columns: Vec::new(),
                            rows: Vec::new(),
                            polls_left: script.polls,
                            fail: Some(message),
                            fetched: 0,
                        },
                    );
                    resp = resp.with(1, ok()).with(2, h);
                }
                Reply::Error(code, state, message) => {
                    resp = resp.with(
                        1,
                        Val::Struct(
                            Fields::new()
                                .with(1, Val::I32(status::ERROR))
                                .with(3, Val::text(&state))
                                .with(4, Val::I32(code))
                                .with(5, Val::text(&message)),
                        ),
                    );
                }
                Reply::Raw(bytes) => return Ok(Out::Raw(bytes)),
            }
        }
        "GetInfo" => {
            // TGetInfoReq: 2 the TGetInfoType; TGetInfoResp: 2 the TGetInfoValue union (1 text)
            let info = match arg.get(2) {
                Some(Val::I32(n)) => *n,
                _ => -1,
            };
            let text = match info {
                info_type::SERVER_NAME | info_type::DBMS_NAME => Some(&script.dbms.0),
                info_type::DBMS_VER => Some(&script.dbms.1),
                _ => None,
            };
            resp = match text {
                Some(t) => resp
                    .with(1, ok())
                    .with(2, Val::Struct(Fields::new().with(1, Val::text(t)))),
                None => resp.with(
                    1,
                    Val::Struct(
                        Fields::new()
                            .with(1, Val::I32(status::ERROR))
                            .with(5, Val::text(&format!("Unrecognized GetInfoType value: {info}"))),
                    ),
                ),
            };
        }
        method::GET_SCHEMAS => {
            let mut schemas: Vec<String> = script.tables.iter().map(|t| t.0.clone()).collect();
            schemas.dedup();
            let op = Op {
                columns: vec![
                    Col::new("TABLE_SCHEM", id::STRING),
                    Col::new("TABLE_CATALOG", id::STRING),
                ],
                rows: schemas.into_iter().map(|s| vec![Some(s), None]).collect(),
                polls_left: 0,
                fail: None,
                fetched: 0,
            };
            let h = new_op(st, op);
            resp = resp.with(1, ok()).with(2, h);
        }
        method::GET_TABLES => {
            let pattern = arg.text(3).unwrap_or_else(|| "%".into());
            note(seen, |n| n.table_patterns.push(pattern.clone()));
            let p: Vec<char> = pattern.chars().collect();
            let op = Op {
                columns: ["TABLE_CAT", "TABLE_SCHEM", "TABLE_NAME", "TABLE_TYPE", "REMARKS"]
                    .iter()
                    .map(|n| Col::new(n, id::STRING))
                    .collect(),
                rows: script
                    .tables
                    .iter()
                    .filter(|t| like(&p, &t.0.chars().collect::<Vec<_>>()))
                    .map(|(s, n, t)| vec![None, Some(s.clone()), Some(n.clone()), Some(t.clone()), None])
                    .collect(),
                polls_left: 0,
                fail: None,
                fetched: 0,
            };
            let h = new_op(st, op);
            resp = resp.with(1, ok()).with(2, h);
        }
        "GetColumns" => {
            // TGetColumnsReq: 3 schema pattern, 4 table pattern, 5 column pattern (absent: all);
            // the answer has the columns of JDBC's `getColumns`
            let pattern = |i: i16| {
                arg.text(i)
                    .unwrap_or_else(|| "%".into())
                    .chars()
                    .collect::<Vec<_>>()
            };
            let (sp, tp, cp) = (pattern(3), pattern(4), pattern(5));
            let chars = |t: &str| t.chars().collect::<Vec<_>>();
            let mut rows = Vec::new();
            for (schema, table, cols) in &script.columns {
                if !like(&sp, &chars(schema)) || !like(&tp, &chars(table)) {
                    continue;
                }
                for (i, c) in cols
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| like(&cp, &chars(&c.name)))
                {
                    let (jdbc, name, size) = jdbc_type(c);
                    let n = |v: i32| Some(v.to_string());
                    rows.push(vec![
                        None,
                        Some(schema.clone()),
                        Some(table.clone()),
                        Some(c.name.clone()),
                        n(jdbc),
                        Some(name),
                        size.and_then(n),
                        None,
                        c.scale.and_then(n),
                        n(10),
                        n(1),
                        Some(String::new()),
                        None,
                        None,
                        None,
                        None,
                        n(i32::try_from(i).unwrap_or(0).saturating_add(1)),
                        Some("YES".into()),
                        None,
                        None,
                        None,
                        None,
                        Some("NO".into()),
                    ]);
                }
            }
            let int = [4usize, 6, 8, 9, 10, 13, 14, 15, 16];
            let columns = [
                "TABLE_CAT",
                "TABLE_SCHEM",
                "TABLE_NAME",
                "COLUMN_NAME",
                "DATA_TYPE",
                "TYPE_NAME",
                "COLUMN_SIZE",
                "BUFFER_LENGTH",
                "DECIMAL_DIGITS",
                "NUM_PREC_RADIX",
                "NULLABLE",
                "REMARKS",
                "COLUMN_DEF",
                "SQL_DATA_TYPE",
                "SQL_DATETIME_SUB",
                "CHAR_OCTET_LENGTH",
                "ORDINAL_POSITION",
                "IS_NULLABLE",
                "SCOPE_CATALOG",
                "SCOPE_SCHEMA",
                "SCOPE_TABLE",
                "SOURCE_DATA_TYPE",
                "IS_AUTO_INCREMENT",
            ]
            .iter()
            .enumerate()
            .map(|(i, name)| match i {
                7 => Col::new(name, id::TINYINT),
                21 => Col::new(name, id::SMALLINT),
                i if int.contains(&i) => Col::new(name, id::INT),
                _ => Col::new(name, id::STRING),
            })
            .collect();
            let op = Op {
                columns,
                rows,
                polls_left: 0,
                fail: None,
                fetched: 0,
            };
            let h = new_op(st, op);
            resp = resp.with(1, ok()).with(2, h);
        }
        method::GET_OPERATION_STATUS => {
            note(seen, |n| n.polls += 1);
            let op = st.ops.get_mut(&guid_of(arg.strct(1)));
            resp = resp.with(1, ok());
            match op {
                Some(op) if op.polls_left > 0 => {
                    op.polls_left -= 1;
                    std::thread::sleep(script.held);
                    resp = resp.with(2, Val::I32(state::RUNNING));
                }
                Some(Op {
                    fail: Some(message), ..
                }) => {
                    resp = resp
                        .with(2, Val::I32(state::ERROR))
                        .with(3, Val::text("42000"))
                        .with(4, Val::I32(40000))
                        .with(5, Val::text(message));
                }
                Some(_) => resp = resp.with(2, Val::I32(state::FINISHED)),
                None => {
                    resp = Fields::new().with(
                        1,
                        Val::Struct(
                            Fields::new()
                                .with(1, Val::I32(status::INVALID_HANDLE))
                                .with(5, Val::text("Invalid OperationHandle")),
                        ),
                    );
                }
            }
        }
        method::GET_RESULT_SET_METADATA => {
            let cols = st
                .ops
                .get(&guid_of(arg.strct(1)))
                .map(|o| o.columns.clone())
                .unwrap_or_default();
            let descs: Vec<Val> = cols
                .iter()
                .enumerate()
                .map(|(i, c)| Val::Struct(column_desc(c, i)))
                .collect();
            resp = resp.with(1, ok()).with(
                2,
                Val::Struct(Fields::new().with(1, Val::List(ty::STRUCT, descs))),
            );
        }
        method::FETCH_RESULTS => {
            let max = match arg.get(3) {
                Some(Val::I64(n)) => *n,
                _ => 0,
            };
            note(seen, |n| n.fetches.push(max));
            let op = st
                .ops
                .get_mut(&guid_of(arg.strct(1)))
                .ok_or_else(|| other("fetch of an unknown operation"))?;
            let from = op.fetched;
            let idle = script.idle && !st.idle && from < op.rows.len();
            st.idle = idle;
            let to = match idle {
                true => from,
                false => from
                    .saturating_add(usize::try_from(max.max(0)).unwrap_or(0))
                    .min(op.rows.len()),
            };
            op.fetched = to;
            let part = op.rows.get(from..to).unwrap_or_default();
            let columns: Vec<Val> = op
                .columns
                .iter()
                .enumerate()
                .map(|(i, c)| column_values(c, part.iter().map(|r| r.get(i).cloned().flatten())))
                .collect();
            let rowset = Fields::new()
                .with(1, Val::I64(i64::try_from(from).unwrap_or(0)))
                .with(2, Val::List(ty::STRUCT, Vec::new()))
                .with(3, Val::List(ty::STRUCT, columns));
            resp = resp
                .with(1, ok())
                .with(2, Val::Bool(idle))
                .with(3, Val::Struct(rowset));
        }
        method::CLOSE_OPERATION => {
            st.ops.remove(&guid_of(arg.strct(1)));
            note(seen, |n| n.closed_operations += 1);
            resp = resp.with(1, ok());
        }
        method::CANCEL_OPERATION => {
            note(seen, |n| n.canceled_operations += 1);
            resp = resp.with(1, ok());
        }
        method::CLOSE_SESSION => {
            note(seen, |n| n.closed_sessions += 1);
            resp = resp.with(1, ok());
        }
        other_name => {
            let e = Fields::new()
                .with(1, Val::text(&format!("Invalid method name: '{other_name}'")))
                .with(2, Val::I32(1));
            return thrift::message(other_name, kind::EXCEPTION, m.seq, &e)
                .map(Out::Reply)
                .map_err(other);
        }
    }
    thrift::message(
        &m.name,
        kind::REPLY,
        m.seq,
        &Fields::new().with(0, Val::Struct(resp)),
    )
    .map(Out::Reply)
    .map_err(other)
}

/// A column's JDBC type code, type name and size, as `GetColumns` gives them.
fn jdbc_type(c: &Col) -> (i32, String, Option<i32>) {
    match (c.complex, c.type_id) {
        (true, _) => (2003, "ARRAY<STRING>".into(), None),
        (_, id::BOOLEAN) => (16, "BOOLEAN".into(), None),
        (_, id::TINYINT) => (-6, "TINYINT".into(), Some(3)),
        (_, id::SMALLINT) => (5, "SMALLINT".into(), Some(5)),
        (_, id::INT) => (4, "INT".into(), Some(10)),
        (_, id::BIGINT) => (-5, "BIGINT".into(), Some(19)),
        (_, id::FLOAT) => (6, "FLOAT".into(), Some(7)),
        (_, id::DOUBLE) => (8, "DOUBLE".into(), Some(15)),
        (_, id::TIMESTAMP) => (93, "TIMESTAMP".into(), Some(29)),
        (_, id::BINARY) => (-2, "BINARY".into(), None),
        (_, id::DECIMAL) => (
            3,
            format!("DECIMAL({},{})", c.precision.unwrap_or(10), c.scale.unwrap_or(0)),
            c.precision,
        ),
        (_, id::DATE) => (91, "DATE".into(), Some(10)),
        _ => (12, "STRING".into(), Some(i32::MAX)),
    }
}

/// The `TColumnDesc` of a column.
fn column_desc(c: &Col, position: usize) -> Fields {
    let entry = if c.complex {
        Fields::new().with(2, Val::Struct(Fields::new().with(1, Val::I32(1))))
    } else {
        let mut prim = Fields::new().with(1, Val::I32(c.type_id));
        if let (Some(p), Some(s)) = (c.precision, c.scale) {
            let q = |n: i32| Val::Struct(Fields::new().with(1, Val::I32(n)));
            prim = prim.with(
                2,
                Val::Struct(Fields::new().with(
                    1,
                    Val::Map(
                        ty::STRING,
                        ty::STRUCT,
                        vec![(Val::text("precision"), q(p)), (Val::text("scale"), q(s))],
                    ),
                )),
            );
        }
        Fields::new().with(1, Val::Struct(prim))
    };
    Fields::new()
        .with(1, Val::text(&c.name))
        .with(
            2,
            Val::Struct(Fields::new().with(1, Val::List(ty::STRUCT, vec![Val::Struct(entry)]))),
        )
        .with(3, Val::I32(i32::try_from(position + 1).unwrap_or(0)))
}

fn hex(t: &str) -> Vec<u8> {
    (0..t.len() / 2)
        .filter_map(|i| {
            t.get(i * 2..i * 2 + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        })
        .collect()
}

/// The `TColumn` of a column's values.
fn column_values(c: &Col, values: impl Iterator<Item = Option<String>>) -> Val {
    let values: Vec<Option<String>> = values.collect();
    let mut nulls = vec![0u8; values.len().div_ceil(8)];
    for (i, v) in values.iter().enumerate() {
        if v.is_none()
            && let Some(b) = nulls.get_mut(i / 8)
        {
            *b |= 1 << (i % 8);
        }
    }
    let int = |v: &Option<String>| v.as_deref().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
    let (member, list) = match (c.complex, c.type_id) {
        (false, id::BOOLEAN) => (
            1,
            Val::Bools(values.iter().map(|v| v.as_deref() == Some("true")).collect()),
        ),
        (false, id::TINYINT) => (2, Val::I8s(values.iter().map(|v| int(v) as i8).collect())),
        (false, id::SMALLINT) => (3, Val::I16s(values.iter().map(|v| int(v) as i16).collect())),
        (false, id::INT) => (4, Val::I32s(values.iter().map(|v| int(v) as i32).collect())),
        (false, id::BIGINT) => (5, Val::I64s(values.iter().map(int).collect())),
        (false, id::FLOAT | id::DOUBLE) => (
            6,
            Val::Doubles(
                values
                    .iter()
                    .map(|v| v.as_deref().and_then(|t| t.parse().ok()).unwrap_or(0.0))
                    .collect(),
            ),
        ),
        (false, id::BINARY) => (
            8,
            Val::Bins(
                values
                    .iter()
                    .map(|v| v.as_deref().map(hex).unwrap_or_default())
                    .collect(),
            ),
        ),
        _ => (
            7,
            Val::Bins(
                values
                    .iter()
                    .map(|v| v.as_deref().unwrap_or_default().as_bytes().to_vec())
                    .collect(),
            ),
        ),
    };
    Val::Struct(Fields::new().with(
        member,
        Val::Struct(Fields::new().with(1, list).with(2, Val::Bin(nulls))),
    ))
}

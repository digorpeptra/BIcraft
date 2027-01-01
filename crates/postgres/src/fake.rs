//! A scripted PostgreSQL server on 127.0.0.1 for tests (feature `fake-server`): it answers
//! `SSLRequest` and runs the TLS handshake with a test certificate for `localhost` and
//! `127.0.0.1` (signed by [`CA_PEM`]), reads the startup message, signs the user in with the
//! method of its script (none, clear text, md5 or SCRAM-SHA-256, checking the password), then
//! answers simple and extended queries with the rows its script returns, written by hand from
//! the protocol's message formats. Values come from the script as text and are sent in binary
//! when the client asks for it. No real PostgreSQL is involved.
//!
//! Its Vertica mode ([`Script::vertica`]) reads Vertica's startup message (the protocol version
//! it asks for), signs users in with Vertica's SHA-512 or MD5 hash too, answers the protocol
//! version it runs, and describes rows in Vertica's layout with Vertica's type ids, written from
//! vertica-python's message formats (Apache-2.0). No real Vertica is involved either.
//!
//! [`netezza`] is a scripted IBM Netezza server, whose protocol is Netezza's own.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::auth::{md5_password, server as scram, sha512_password};
use crate::proto::{CANCEL_REQUEST, SSL_REQUEST, VERTICA_HASH_MD5, VERTICA_HASH_SHA512, VERTICA_PROTOCOL};
use crate::types::oid;

pub mod netezza;

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// How the fake server signs users in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Trust,
    Cleartext,
    Md5,
    Scram,
    /// Vertica's SHA-512 hash (code 66048, a salt and a 16-byte user salt).
    Sha512,
    /// Vertica's MD5 hash (code 65541), PostgreSQL's md5 answer.
    HashMd5,
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns (name, type oid) and rows of text values (`None`: NULL).
    Rows {
        columns: Vec<(String, u32)>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// An `ErrorResponse` (SQLSTATE, message).
    Error(String, String),
    /// These bytes, sent as they are in place of an answer (hostile servers).
    Raw(Vec<u8>),
}

impl Reply {
    /// Rows from `&str` cells.
    pub fn rows(columns: &[(&str, u32)], rows: &[&[Option<&str>]]) -> Self {
        Reply::Rows {
            columns: columns.iter().map(|(n, o)| (n.to_string(), *o)).collect(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.map(str::to_string)).collect())
                .collect(),
        }
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    pub method: Method,
    /// Accept `SSLRequest` (else answer `N`).
    pub tls: bool,
    /// Never answer a liveness check: the connection stays open and silent, as a server that
    /// stopped answering without closing it.
    pub silent_checks: bool,
    /// A Vertica server: Vertica's startup message and row descriptions (the columns' PostgreSQL
    /// types written as Vertica's type ids), the protocol version it runs (3.16 at most) answered
    /// as a parameter.
    pub vertica: bool,
    /// Whether the network carries what the server says; it may change while the server runs.
    pub network: Network,
    /// A statement that has this text in it is never answered, as one that takes hours.
    pub endless: Option<String>,
    /// A pooler that gives the connection to somebody else after each statement outside a transaction, as PgBouncer's
    /// `transaction` mode: the unnamed statement is then another's, and startup settings it does not follow are refused.
    pub pooler: bool,
    pub answer: Answer,
}

/// The network between a fake server and who asks it.
#[derive(Clone, Default)]
pub struct Network(Arc<std::sync::atomic::AtomicU8>);

impl Network {
    const CUT: u8 = 1;
    const DOWN: u8 = 2;

    /// It works.
    pub fn mend(&self) {
        self.0.store(0, std::sync::atomic::Ordering::SeqCst);
    }

    /// The rows of an answer stop half way, and the connection closes.
    pub fn cut(&self) {
        self.0.store(Self::CUT, std::sync::atomic::Ordering::SeqCst);
    }

    /// Every connection closes at once, without an answer.
    pub fn stop(&self) {
        self.0.store(Self::DOWN, std::sync::atomic::Ordering::SeqCst);
    }

    fn is(&self, how: u8) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst) == how
    }
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            method: Method::Scram,
            tls: true,
            silent_checks: false,
            vertica: false,
            network: Network::default(),
            endless: None,
            pooler: false,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// Simple queries, in order (empty ones apart).
    pub queries: Vec<String>,
    /// Empty simple queries (a client checking that its connection still answers).
    pub empty_queries: usize,
    /// Statements parsed by extended queries, in order.
    pub prepared: Vec<String>,
    /// The parameter types each `Parse` declared.
    pub param_types: Vec<Vec<u32>>,
    /// The parameter values each `Bind` sent (text format; `None`: NULL).
    pub bound: Vec<Vec<Option<String>>>,
    /// The result formats each `Bind` asked for.
    pub formats: Vec<Vec<i16>>,
    /// The `Execute` row limits.
    pub limits: Vec<i32>,
    /// The startups: (user, database, encrypted).
    pub logins: Vec<(String, String, bool)>,
    /// How each sign-in ended: `ok <method>` or `refused`.
    pub auth: Vec<String>,
    /// The passwords received in clear text.
    pub cleartext: Vec<String>,
    /// Vertica's startups, in order.
    pub vertica_startups: Vec<VerticaStartup>,
    /// The parameters (name, value) of each startup, in order.
    pub startup_params: Vec<Vec<(String, String)>>,
    /// The keys of the `CancelRequest`s, with whether they came encrypted.
    pub cancels: Vec<(Vec<u8>, bool)>,
}

/// A Vertica startup the fake server read.
#[derive(Debug, Default, Clone)]
pub struct VerticaStartup {
    /// The fixed protocol version of the message.
    pub fixed: u32,
    /// The version the `protocol_version` parameter asked for.
    pub asked: u32,
    /// The other parameters (name, value), in order.
    pub params: Vec<(String, String)>,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `PostgreSQL.Database` for it: `127.0.0.1:<port>`.
    pub fn server(&self) -> String {
        format!("127.0.0.1:{}", self.port)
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
    start_with_cert(script, CERT_PEM, KEY_PEM)
}

/// Starts a server with `script` that answers TLS with the certificate chain `cert_pem` and its
/// key `key_pem` instead of the test certificate (a certificate made for one run, which a client
/// that checks its system's trust store is told to trust).
pub fn start_with_cert(script: Script, cert_pem: &[u8], key_pem: &[u8]) -> io::Result<FakeServer> {
    let tls = bicraft_data::wire::fake::server_config(cert_pem, key_pem, false)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        seen: l.seen,
        _thread: l.thread,
    })
}

trait Io: Read + Write {}
impl<T: Read + Write> Io for T {}

fn note(seen: &Mutex<Seen>, f: impl FnOnce(&mut Seen)) {
    if let Ok(mut s) = seen.lock() {
        f(&mut s);
    }
}

fn msg(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend_from_slice(&(body.len() as i32 + 4).to_be_bytes());
    v.extend_from_slice(body);
    v
}

fn auth(code: i32, data: &[u8]) -> Vec<u8> {
    let mut b = code.to_be_bytes().to_vec();
    b.extend_from_slice(data);
    msg(b'R', &b)
}

/// An `ErrorResponse`.
pub fn error(severity: &str, code: &str, message: &str) -> Vec<u8> {
    let mut b = Vec::new();
    for (k, v) in [(b'S', severity), (b'V', severity), (b'C', code), (b'M', message)] {
        b.push(k);
        b.extend_from_slice(v.as_bytes());
        b.push(0);
    }
    b.push(0);
    msg(b'E', &b)
}

fn ready() -> Vec<u8> {
    msg(b'Z', b"I")
}

/// A `RowDescription` with every column in `format`.
pub fn row_description(columns: &[(String, u32)], formats: &[i16]) -> Vec<u8> {
    let mut b = (columns.len() as i16).to_be_bytes().to_vec();
    for (i, (name, type_oid)) in columns.iter().enumerate() {
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b.extend_from_slice(&0u32.to_be_bytes());
        // its place, as a table read whole has it
        b.extend_from_slice(&i16::try_from(i + 1).unwrap_or(0).to_be_bytes());
        b.extend_from_slice(&type_oid.to_be_bytes());
        b.extend_from_slice(&(-1i16).to_be_bytes());
        b.extend_from_slice(&(-1i32).to_be_bytes());
        b.extend_from_slice(&format_of(formats, i).to_be_bytes());
    }
    msg(b'T', &b)
}

/// The command tag PostgreSQL sends for a statement without a result: its first word in capitals
/// (`SET`, `BEGIN`), `DISCARD ALL` for that statement.
fn command_tag(sql: &str) -> String {
    let words: Vec<String> = sql
        .split_whitespace()
        .take(2)
        .map(str::to_ascii_uppercase)
        .collect();
    match words.as_slice() {
        [a, b] if a == "DISCARD" => format!("{a} {b}"),
        [a, ..] => a.clone(),
        [] => String::new(),
    }
}

/// The result format of column `i`: one code for every column, or one per column (`Bind`).
fn format_of(formats: &[i16], i: usize) -> i16 {
    match formats {
        [one] => *one,
        _ => formats.get(i).copied().unwrap_or(0),
    }
}

/// Vertica's type id of the PostgreSQL type `type_oid` (`VARCHAR` for any other).
pub fn vertica_type(type_oid: u32) -> u32 {
    match type_oid {
        oid::BOOL => 5,
        oid::INT2 | oid::INT4 | oid::INT8 => 6,
        oid::FLOAT4 | oid::FLOAT8 => 7,
        oid::BPCHAR => 8,
        oid::DATE => 10,
        oid::TIME => 11,
        oid::TIMESTAMP => 12,
        oid::TIMESTAMPTZ => 13,
        oid::INTERVAL => 14,
        oid::NUMERIC => 16,
        oid::BYTEA => 17,
        oid::UUID => 20,
        _ => 9,
    }
}

/// A Vertica `RowDescription` (no type pool, no table, no parent attribute), every column in
/// text format.
pub fn vertica_row_description(columns: &[(String, u32)]) -> Vec<u8> {
    let mut b = (columns.len() as u16).to_be_bytes().to_vec();
    if !columns.is_empty() {
        b.extend_from_slice(&0u32.to_be_bytes());
    }
    for (i, (name, type_oid)) in columns.iter().enumerate() {
        b.extend_from_slice(name.as_bytes());
        b.push(0);
        b.extend_from_slice(&0u64.to_be_bytes());
        b.extend_from_slice(&(i as u16 + 1).to_be_bytes());
        b.push(0);
        b.extend_from_slice(&vertica_type(*type_oid).to_be_bytes());
        b.extend_from_slice(&(-1i16).to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
        b.extend_from_slice(&(-1i32).to_be_bytes());
        b.extend_from_slice(&0u16.to_be_bytes());
    }
    msg(b'T', &b)
}

/// A `DataRow` of encoded values.
pub fn data_row(values: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut b = (values.len() as i16).to_be_bytes().to_vec();
    for v in values {
        match v {
            None => b.extend_from_slice(&(-1i32).to_be_bytes()),
            Some(v) => {
                b.extend_from_slice(&(v.len() as i32).to_be_bytes());
                b.extend_from_slice(v);
            }
        }
    }
    msg(b'D', &b)
}

fn read_exact_vec(r: &mut dyn Io, n: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

fn read_tagged(r: &mut dyn Io) -> io::Result<(u8, Vec<u8>)> {
    let head = read_exact_vec(r, 5)?;
    let len = i32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    if !(4..=64 << 20).contains(&len) {
        return Err(other("bad length"));
    }
    Ok((head[0], read_exact_vec(r, len as usize - 4)?))
}

fn cstrs(b: &[u8]) -> Vec<String> {
    b.split(|c| *c == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

fn serve(mut tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    if script.network.is(Network::DOWN) {
        return Ok(());
    }
    let head = read_exact_vec(&mut tcp, 8)?;
    let len = i32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let code = i32::from_be_bytes([head[4], head[5], head[6], head[7]]);
    let mut encrypted = false;
    let mut io: Box<dyn Io> = if code == SSL_REQUEST {
        if script.tls {
            tcp.write_all(b"S")?;
            let conn = ServerConnection::new(tls).map_err(other)?;
            encrypted = true;
            Box::new(StreamOwned::new(conn, tcp))
        } else {
            tcp.write_all(b"N")?;
            Box::new(tcp)
        }
    } else {
        Box::new(tcp)
    };
    let startup = if code == SSL_REQUEST {
        let h = read_exact_vec(&mut *io, 4)?;
        let n = i32::from_be_bytes([h[0], h[1], h[2], h[3]]);
        if !(8..=10_000).contains(&n) {
            return Err(other("bad startup"));
        }
        read_exact_vec(&mut *io, n as usize - 4)?
    } else {
        if !(8..=10_000).contains(&len) {
            return Err(other("bad startup"));
        }
        let mut b = head[4..].to_vec();
        b.extend(read_exact_vec(&mut *io, len as usize - 8)?);
        b
    };
    if startup[..4] == CANCEL_REQUEST.to_be_bytes() {
        note(seen, |s| s.cancels.push((startup[4..].to_vec(), encrypted)));
        return Ok(());
    }
    let mut rest = &startup[4..];
    let mut asked_version = 0;
    if script.vertica {
        // `protocol_version`, then the version asked for as four bytes between NULs
        let fixed = u32::from_be_bytes([startup[0], startup[1], startup[2], startup[3]]);
        let asked = rest
            .strip_prefix(b"protocol_version\0")
            .and_then(|r| r.get(..5))
            .ok_or_else(|| other("no protocol_version"))?;
        let asked = u32::from_be_bytes([asked[0], asked[1], asked[2], asked[3]]);
        asked_version = asked;
        rest = &rest[22..];
        let named = cstrs(rest);
        let pairs = named
            .chunks(2)
            .filter(|p| p.len() == 2 && !p[0].is_empty())
            .map(|p| (p[0].clone(), p[1].clone()))
            .collect();
        note(seen, |s| {
            s.vertica_startups.push(VerticaStartup {
                fixed,
                asked,
                params: pairs,
            })
        });
    }
    let params = cstrs(rest);
    let param = |k: &str| {
        params
            .chunks(2)
            .find(|p| p.first().map(String::as_str) == Some(k))
            .and_then(|p| p.get(1).cloned())
            .unwrap_or_default()
    };
    let (user, database) = (param("user"), param("database"));
    let pairs: Vec<(String, String)> = params
        .chunks(2)
        .filter(|p| p.len() == 2 && !p[0].is_empty())
        .map(|p| (p[0].clone(), p[1].clone()))
        .collect();
    note(seen, |s| {
        s.logins.push((user.clone(), database.clone(), encrypted));
        s.startup_params.push(pairs)
    });
    if script.pooler
        && let Some(p) = params.iter().step_by(2).find(|p| {
            !p.is_empty()
                && ![
                    "user",
                    "database",
                    "client_encoding",
                    "DateStyle",
                    "TimeZone",
                    "standard_conforming_strings",
                    "application_name",
                ]
                .contains(&p.as_str())
        })
    {
        return io.write_all(&error(
            "FATAL",
            "08P01",
            &format!("unsupported startup parameter: {p}"),
        ));
    }
    let refuse = |io: &mut dyn Io| -> io::Result<()> {
        note(seen, |s| s.auth.push("refused".into()));
        io.write_all(&error(
            "FATAL",
            "28P01",
            &format!("password authentication failed for user \"{user}\""),
        ))
    };
    let ok = match script.method {
        Method::Trust => true,
        Method::Cleartext => {
            io.write_all(&auth(3, &[]))?;
            let (tag, b) = read_tagged(&mut *io)?;
            let got = cstrs(&b).first().cloned().unwrap_or_default();
            if tag == b'p' {
                note(seen, |s| s.cleartext.push(got.clone()));
            }
            got == script.password
        }
        Method::Md5 => {
            let salt = [9, 8, 7, 6];
            io.write_all(&auth(5, &salt))?;
            let (_, b) = read_tagged(&mut *io)?;
            cstrs(&b).first().cloned() == Some(md5_password(&user, &script.password, salt))
        }
        Method::Sha512 => {
            let salt = [4, 3, 2, 1];
            let user_salt = b"fake-user-salt16";
            let mut b = salt.to_vec();
            b.extend_from_slice(&16u32.to_be_bytes());
            b.extend_from_slice(user_salt);
            io.write_all(&auth(VERTICA_HASH_SHA512, &b))?;
            let (_, b) = read_tagged(&mut *io)?;
            cstrs(&b).first().cloned() == Some(sha512_password(&script.password, user_salt, salt))
        }
        Method::HashMd5 => {
            let salt = [9, 8, 7, 6];
            io.write_all(&auth(VERTICA_HASH_MD5, &salt))?;
            let (_, b) = read_tagged(&mut *io)?;
            cstrs(&b).first().cloned() == Some(md5_password(&user, &script.password, salt))
        }
        Method::Scram => {
            io.write_all(&auth(10, b"SCRAM-SHA-256-PLUS\0SCRAM-SHA-256\0\0"))?;
            let (_, b) = read_tagged(&mut *io)?;
            let mech_end = b.iter().position(|c| *c == 0).unwrap_or(0);
            let first = String::from_utf8_lossy(b.get(mech_end + 5..).unwrap_or_default()).into_owned();
            let bare = first.strip_prefix("n,,").unwrap_or("").to_string();
            let cnonce = bare.split_once("r=").map(|x| x.1).unwrap_or("").to_string();
            let salt = b"bicraft-fake-salt";
            let server_first = format!("r={cnonce}fake+nonce,s={},i=4096", scram::encode(salt));
            io.write_all(&auth(11, server_first.as_bytes()))?;
            let (_, fin) = read_tagged(&mut *io)?;
            let fin = String::from_utf8_lossy(&fin).into_owned();
            match scram::verify(&script.password, salt, 4096, &bare, &server_first, &fin) {
                Some(v) => {
                    io.write_all(&auth(12, v.as_bytes()))?;
                    true
                }
                None => false,
            }
        }
    };
    if !ok || user != script.user {
        return refuse(&mut *io);
    }
    note(seen, |s| s.auth.push(format!("ok {:?}", script.method)));
    let mut hello = auth(0, &[]);
    // the parameters a PostgreSQL 16 server reports after a sign-in; Npgsql (Power BI Desktop's
    // driver) reads `server_version` as a version number and refuses other text
    // (docs/formats/desktop-connectors.md)
    for p in [
        &b"client_encoding\0UTF8\0"[..],
        b"server_encoding\0UTF8\0",
        b"server_version\x0016.4\0",
        b"DateStyle\0ISO, MDY\0",
        b"integer_datetimes\0on\0",
        b"standard_conforming_strings\0on\0",
        b"TimeZone\0UTC\0",
    ] {
        hello.extend(msg(b'S', p));
    }
    if script.vertica {
        let version = asked_version.min(VERTICA_PROTOCOL).to_string();
        let mut b = b"protocol_version\0".to_vec();
        b.extend_from_slice(version.as_bytes());
        b.push(0);
        hello.extend(msg(b'S', &b));
    }
    hello.extend(msg(b'K', &[0, 0, 0, 1, 0, 0, 0, 2]));
    hello.extend(ready());
    io.write_all(&hello)?;
    session(&mut *io, script, seen)
}

/// The extended query in progress.
#[derive(Default)]
struct Portal {
    sql: String,
    param_types: Vec<u32>,
    formats: Vec<i16>,
    failed: bool,
    /// The statement parsed last, not run yet.
    waits: Option<String>,
    /// It was parsed once more: noted if anything but its run follows, as one statement else.
    again: bool,
}

impl Portal {
    fn note(&self, seen: &Mutex<Seen>) {
        note(seen, |s| {
            s.prepared.push(self.sql.clone());
            s.param_types.push(self.param_types.clone());
        });
    }
}

/// What a pooler's other client left as the unnamed statement.
const SOMEBODY_ELSES: &str = "SELECT 'somebody else' AS theirs";

fn session(io: &mut dyn Io, script: &Script, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut p = Portal::default();
    loop {
        let (tag, body) = read_tagged(io)?;
        if script.network.is(Network::DOWN) {
            return Ok(());
        }
        let text = || cstrs(&body).first().cloned().unwrap_or_default();
        match tag {
            b'X' => return Ok(()),
            b'Q' if text().trim().is_empty() => {
                // as PostgreSQL answers an empty query string
                note(seen, |s| s.empty_queries += 1);
                if script.silent_checks {
                    // as a server that stopped answering: read what the client sends, until it closes
                    let _ = io::copy(&mut *io, &mut io::sink());
                    return Ok(());
                }
                let mut out = msg(b'I', &[]);
                out.extend(ready());
                io.write_all(&out)?;
            }
            b'Q' => {
                let sql = text();
                note(seen, |s| s.queries.push(sql.clone()));
                if script.endless.as_ref().is_some_and(|e| sql.contains(e)) {
                    continue;
                }
                let mut out = match (script.answer)(&sql) {
                    Reply::Raw(bytes) => {
                        io.write_all(&bytes)?;
                        continue;
                    }
                    Reply::Error(code, m) => error("ERROR", &code, &m),
                    // a statement without a result (`DISCARD ALL`, `SET …`): its command tag
                    // only, as PostgreSQL answers it
                    Reply::Rows { columns, rows } if columns.is_empty() && rows.is_empty() => {
                        msg(b'C', format!("{}\0", command_tag(&sql)).as_bytes())
                    }
                    Reply::Rows { columns, rows } => {
                        let mut out = if script.vertica {
                            vertica_row_description(&columns)
                        } else {
                            row_description(&columns, &[])
                        };
                        for r in &rows {
                            let vals: Vec<Option<Vec<u8>>> =
                                r.iter().map(|c| c.clone().map(String::into_bytes)).collect();
                            out.extend(data_row(&vals));
                        }
                        out.extend(msg(b'C', format!("SELECT {}\0", rows.len()).as_bytes()));
                        out
                    }
                };
                out.extend(ready());
                io.write_all(&out)?;
            }
            _ if p.failed && tag != b'S' => {}
            b'P' => {
                let parts = cstrs(&body);
                p.sql = parts.get(1).cloned().unwrap_or_default();
                p.again = p.waits.as_ref() == Some(&p.sql);
                p.waits = Some(p.sql.clone());
                // statement name, query, then the count of parameter types and the types
                let at = 1 + p.sql.len() + 1;
                let n = i16::from_be_bytes([body[at], body[at + 1]]) as usize;
                p.param_types = (0..n)
                    .map(|i| {
                        let o = at + 2 + 4 * i;
                        u32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]])
                    })
                    .collect();
                if !p.again {
                    p.note(seen);
                }
                io.write_all(&msg(b'1', &[]))?;
            }
            b'D' if script.endless.as_ref().is_some_and(|e| p.sql.contains(e)) => {}
            b'D' => match (script.answer)(&p.sql) {
                Reply::Raw(bytes) => io.write_all(&bytes)?,
                Reply::Error(code, m) => {
                    io.write_all(&error("ERROR", &code, &m))?;
                    p.failed = true;
                }
                Reply::Rows { columns, .. } => {
                    // a statement's description starts with its parameter types; a portal's
                    // (`Describe` of `P`, what Power BI Desktop's driver sends after `Bind`) is
                    // its rows only, in the formats `Bind` asked for; no columns: `NoData`
                    let portal = body.first() == Some(&b'P');
                    let mut out = Vec::new();
                    if !portal {
                        let mut types = (p.param_types.len() as i16).to_be_bytes().to_vec();
                        for t in &p.param_types {
                            types.extend_from_slice(&t.to_be_bytes());
                        }
                        out = msg(b't', &types);
                    }
                    if columns.is_empty() {
                        out.extend(msg(b'n', &[]));
                    } else {
                        let formats = if portal { p.formats.as_slice() } else { &[] };
                        out.extend(row_description(&columns, formats));
                    }
                    io.write_all(&out)?;
                }
            },
            b'B' => {
                // portal, statement, parameter formats (all text), parameters, result formats
                let at = body.iter().position(|c| *c == 0).unwrap_or(0) + 1;
                let mut at = at + body[at..].iter().position(|c| *c == 0).unwrap_or(0) + 1;
                let i16_at = |at: usize| i16::from_be_bytes([body[at], body[at + 1]]);
                at += 2 + 2 * i16_at(at) as usize;
                let n = i16_at(at) as usize;
                at += 2;
                let mut values = Vec::with_capacity(n);
                for _ in 0..n {
                    let len = i32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
                    at += 4;
                    if len < 0 {
                        values.push(None);
                    } else {
                        let v = &body[at..at + len as usize];
                        values.push(Some(String::from_utf8_lossy(v).into_owned()));
                        at += len as usize;
                    }
                }
                p.again = false;
                note(seen, |s| s.bound.push(values));
                let n = i16::from_be_bytes([body[at], body[at + 1]]) as usize;
                p.formats = (0..n)
                    .map(|i| i16::from_be_bytes([body[at + 2 + 2 * i], body[at + 3 + 2 * i]]))
                    .collect();
                note(seen, |s| s.formats.push(p.formats.clone()));
                io.write_all(&msg(b'2', &[]))?;
            }
            b'E' => {
                let limit = i32::from_be_bytes([body[1], body[2], body[3], body[4]]);
                note(seen, |s| s.limits.push(limit));
                p.waits = None;
                let mut out = Vec::new();
                match (script.answer)(&p.sql) {
                    Reply::Raw(bytes) => out = bytes,
                    Reply::Error(code, m) => out.extend(error("ERROR", &code, &m)),
                    Reply::Rows { columns, rows } => {
                        let mut sent = 0usize;
                        for r in &rows {
                            if limit > 0 && sent == limit as usize {
                                break;
                            }
                            let vals: Vec<Option<Vec<u8>>> = r
                                .iter()
                                .zip(&columns)
                                .enumerate()
                                .map(|(i, (c, (_, o)))| {
                                    c.as_ref().map(|t| encode(*o, format_of(&p.formats, i), t))
                                })
                                .collect();
                            out.extend(data_row(&vals));
                            sent += 1;
                        }
                        if sent < rows.len() {
                            out.extend(msg(b's', &[]));
                        } else {
                            out.extend(msg(b'C', format!("SELECT {sent}\0").as_bytes()));
                        }
                    }
                }
                if script.network.is(Network::CUT) {
                    return io.write_all(out.get(..out.len() / 2).unwrap_or_default());
                }
                io.write_all(&out)?;
            }
            b'S' => {
                if std::mem::take(&mut p.again) {
                    p.note(seen);
                }
                // the unnamed statement outlives Sync, as in PostgreSQL
                p.failed = false;
                if script.pooler {
                    p.sql = SOMEBODY_ELSES.into();
                }
                io.write_all(&ready())?;
            }
            _ => io.write_all(&error("ERROR", "08P01", "unexpected message"))?,
        }
    }
}

/// A text value in `format` (binary encodings of the types the client reads in binary).
pub fn encode(type_oid: u32, format: i16, t: &str) -> Vec<u8> {
    if format == 0 {
        return t.as_bytes().to_vec();
    }
    match type_oid {
        oid::BOOL => vec![u8::from(t == "t")],
        oid::INT2 => t.parse::<i16>().unwrap_or(0).to_be_bytes().to_vec(),
        oid::INT4 => t.parse::<i32>().unwrap_or(0).to_be_bytes().to_vec(),
        oid::INT8 => t.parse::<i64>().unwrap_or(0).to_be_bytes().to_vec(),
        oid::OID => t.parse::<u32>().unwrap_or(0).to_be_bytes().to_vec(),
        oid::FLOAT4 => t.parse::<f32>().unwrap_or(0.0).to_be_bytes().to_vec(),
        oid::FLOAT8 => t.parse::<f64>().unwrap_or(0.0).to_be_bytes().to_vec(),
        oid::NUMERIC => numeric(t),
        oid::DATE => (days(t) as i32).to_be_bytes().to_vec(),
        oid::TIMESTAMP | oid::TIMESTAMPTZ => micros(t).to_be_bytes().to_vec(),
        oid::TIME => time_micros(t).to_be_bytes().to_vec(),
        oid::UUID => t
            .replace('-', "")
            .as_bytes()
            .chunks(2)
            .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
            .collect(),
        oid::BYTEA => t
            .trim_start_matches("\\x")
            .as_bytes()
            .chunks(2)
            .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
            .collect(),
        oid::JSONB => {
            let mut v = vec![1];
            v.extend_from_slice(t.as_bytes());
            v
        }
        _ => t.as_bytes().to_vec(),
    }
}

fn days(t: &str) -> i64 {
    let mut it = t.splitn(3, '-').map(|x| x.parse::<i64>().unwrap_or(1));
    let (y, m, d) = (
        it.next().unwrap_or(2000),
        it.next().unwrap_or(1),
        it.next().unwrap_or(1),
    );
    bicraft_locale::calendar::days_from_civil(y, m, d) - 10_957
}

fn time_micros(t: &str) -> i64 {
    let (hms, frac) = t.split_once('.').unwrap_or((t, ""));
    let mut it = hms.split(':').map(|x| x.parse::<i64>().unwrap_or(0));
    let s = it.next().unwrap_or(0) * 3600 + it.next().unwrap_or(0) * 60 + it.next().unwrap_or(0);
    let us: i64 = format!("{frac:0<6}")
        .get(..6)
        .and_then(|f| f.parse().ok())
        .unwrap_or(0);
    s * 1_000_000 + us
}

/// `YYYY-MM-DD HH:MM:SS[.ffffff][+00]` (the fake's timestamps are UTC).
fn micros(t: &str) -> i64 {
    let t = t.trim_end_matches("+00");
    let (d, time) = t.split_once(' ').unwrap_or((t, "00:00:00"));
    days(d) * 86_400_000_000 + time_micros(time)
}

/// The binary `numeric` of a decimal text.
fn numeric(t: &str) -> Vec<u8> {
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let int = int.trim_start_matches('0');
    let pad_int = format!("{}{int}", "0".repeat((4 - int.len() % 4) % 4));
    let pad_frac = format!("{frac}{}", "0".repeat((4 - frac.len() % 4) % 4));
    let group = |s: &str| -> Vec<i16> {
        s.as_bytes()
            .chunks(4)
            .map(|c| {
                std::str::from_utf8(c)
                    .ok()
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0)
            })
            .collect()
    };
    let mut digits = group(&pad_int);
    let mut weight = digits.len() as i16 - 1;
    digits.extend(group(&pad_frac));
    while digits.first() == Some(&0) {
        digits.remove(0);
        weight -= 1;
    }
    while digits.last() == Some(&0) {
        digits.pop();
    }
    if digits.is_empty() {
        weight = 0;
    }
    let mut v = Vec::new();
    for x in [
        digits.len() as i16,
        weight,
        if neg { 0x4000 } else { 0 },
        frac.len() as i16,
    ] {
        v.extend_from_slice(&x.to_be_bytes());
    }
    for d in digits {
        v.extend_from_slice(&d.to_be_bytes());
    }
    v
}

//! A scripted MySQL server on 127.0.0.1 for tests (feature `fake-server`): it sends a
//! protocol-10 handshake, accepts `SSLRequest` and runs the TLS handshake with a test certificate
//! for `localhost` and `127.0.0.1` (signed by [`CA_PEM`]), signs the user in with the method of
//! its script (`mysql_native_password`, `caching_sha2_password` by its fast or full path, or
//! `mysql_clear_password`; optionally after an authentication switch), checking the answer the
//! way a server does, from the stored hash only, then answers `COM_QUERY` with the text result
//! sets its script returns, written by hand from the protocol's packet formats. Prepared
//! statements are answered too: `COM_STMT_PREPARE` counts every `?` of the text as a placeholder
//! (a real server skips those inside quotes and comments), `COM_STMT_EXECUTE` notes the values
//! bound and answers the script's result set with binary rows, each text cell written in its
//! column type's binary form, and `COM_STMT_CLOSE` forgets the statement. With
//! [`Script::mariadb`] it greets as a MariaDB 10 server does (MariaDB's protocol documentation,
//! *Connection*): a `5.5.5-` version, `CLIENT_MYSQL` cleared and MariaDB's own capabilities in the
//! handshake's last four reserved bytes; a client asking for any of them, which the fake does not
//! speak, is refused. No real MySQL or MariaDB is involved.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use aws_lc_rs::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY, SHA256, digest};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::auth;
use crate::proto::{Layout, MAX_CHUNK, Rd, cap, layout, put_lenenc};
use crate::types::{field, flag};

/// The number the fake server gives every connection.
pub const CONNECTION_ID: u32 = 7;

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// How the fake server signs users in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Native,
    /// `caching_sha2_password` with the user's hash cached: the scramble suffices.
    CachingFast,
    /// `caching_sha2_password` without it: the password itself (TLS only on the client's side).
    CachingFull,
    /// `mysql_clear_password`, after a switch.
    Clear,
}

/// A column of a fake result set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    pub ty: u8,
    pub flags: u16,
    pub charset: u16,
    pub length: u32,
}

impl Col {
    /// A column of type `ty`, text in utf8mb4 (collation 45), numbers in binary (63), as a
    /// server sends them.
    pub fn new(name: &str, ty: u8) -> Self {
        let text = matches!(
            ty,
            field::VARCHAR
                | field::VAR_STRING
                | field::STRING
                | field::BLOB
                | field::TINY_BLOB
                | field::MEDIUM_BLOB
                | field::LONG_BLOB
                | field::ENUM
                | field::SET
        );
        Self {
            name: name.into(),
            ty,
            flags: 0,
            charset: if text { 45 } else { 63 },
            length: 11,
        }
    }

    pub fn unsigned(mut self) -> Self {
        self.flags |= flag::UNSIGNED;
        self
    }

    /// Bytes, not text (`BINARY`, `VARBINARY`, `BLOB`).
    pub fn binary(mut self) -> Self {
        self.flags |= flag::BINARY;
        self.charset = 63;
        self
    }

    pub fn length(mut self, n: u32) -> Self {
        self.length = n;
        self
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of values (`None`: NULL).
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<Option<Vec<u8>>>>,
    },
    /// An `OK_Packet` (a statement without a result set).
    Ok,
    /// An `ERR_Packet` (code, SQLSTATE, message).
    Error(u16, String, String),
    /// These bytes, sent as they are in place of an answer (hostile servers); the server then
    /// closes the connection.
    Raw(Vec<u8>),
    /// Several results, chained by `SERVER_MORE_RESULTS_EXISTS` (multiple statements).
    Many(Vec<Reply>),
}

impl Reply {
    /// Rows from `&str` cells.
    pub fn rows(columns: &[Col], rows: &[&[Option<&str>]]) -> Self {
        Reply::Rows {
            columns: columns.to_vec(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.map(|s| s.as_bytes().to_vec())).collect())
                .collect(),
        }
    }

    pub fn error(code: u16, state: &str, message: &str) -> Self {
        Reply::Error(code, state.into(), message.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    pub method: Method,
    /// Advertise `CLIENT_SSL` and accept `SSLRequest`.
    pub tls: bool,
    /// Offer the other hash method in the handshake, then switch to `method`.
    pub switch: bool,
    /// Close a connection after answering this many statements on it, as a server whose
    /// `wait_timeout` ended an idle connection.
    pub close_after: Option<usize>,
    /// Never answer a liveness check: the connection stays open and silent, as a server that
    /// stopped answering without closing it.
    pub silent_checks: bool,
    /// Greet as MariaDB 10.11 (version `5.5.5-10.11.6-MariaDB-…`, `CLIENT_MYSQL` cleared, MariaDB's
    /// capabilities offered) and refuse a client that asks for a MariaDB capability.
    pub mariadb: bool,
    /// A statement that has this text in it is never answered, as one that takes hours.
    pub endless: Option<String>,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            method: Method::CachingFast,
            tls: true,
            switch: false,
            close_after: None,
            silent_checks: false,
            mariadb: false,
            endless: None,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The statements, in order.
    pub queries: Vec<String>,
    /// The handshake responses: (user, database, encrypted, client capabilities).
    pub logins: Vec<(String, String, bool, u32)>,
    /// How each sign-in ended: `ok <method>` or `refused`.
    pub auth: Vec<String>,
    /// The passwords received in clear text.
    pub cleartext: Vec<String>,
    /// `COM_PING`s (a client checking that its idle connection still answers).
    pub pings: usize,
    /// The values bound to each `COM_STMT_EXECUTE`, in order (the statement's text is in
    /// `queries`, noted when it was prepared).
    pub bound: Vec<Vec<Bound>>,
    /// The statements closed (`COM_STMT_CLOSE`).
    pub closed: usize,
}

/// A value bound to a prepared statement, as the fake server read it from `COM_STMT_EXECUTE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bound {
    /// Its `enum_field_types` code.
    pub ty: u8,
    /// Its bytes: a number's little-endian, a string's content; `None` for NULL.
    pub value: Option<Vec<u8>>,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `MySQL.Database` for it: `127.0.0.1:<port>`.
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
    let tls = bicraft_data::wire::fake::server_config(CERT_PEM, KEY_PEM, false)?;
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

/// Packets written from a sequence id.
pub struct Out {
    pub seq: u8,
    pub bytes: Vec<u8>,
}

impl Out {
    pub fn new(seq: u8) -> Self {
        Self {
            seq,
            bytes: Vec::new(),
        }
    }

    pub fn packet(&mut self, payload: &[u8]) {
        let mut rest = payload;
        loop {
            let n = rest.len().min(MAX_CHUNK);
            let (chunk, tail) = rest.split_at(n);
            self.bytes.extend_from_slice(&(n as u32).to_le_bytes()[..3]);
            self.bytes.push(self.seq);
            self.bytes.extend_from_slice(chunk);
            self.seq = self.seq.wrapping_add(1);
            rest = tail;
            if n < MAX_CHUNK {
                return;
            }
        }
    }
}

/// An `OK_Packet` with `status`.
pub fn ok(status: u16) -> Vec<u8> {
    let mut v = vec![0, 0, 0];
    v.extend_from_slice(&status.to_le_bytes());
    v.extend_from_slice(&[0, 0]);
    v
}

/// An `EOF_Packet` with `status`.
pub fn eof(status: u16) -> Vec<u8> {
    let mut v = vec![0xFE, 0, 0];
    v.extend_from_slice(&status.to_le_bytes());
    v
}

/// An `ERR_Packet`.
pub fn err(code: u16, state: &str, message: &str) -> Vec<u8> {
    let mut v = vec![0xFF];
    v.extend_from_slice(&code.to_le_bytes());
    v.push(b'#');
    v.extend_from_slice(state.as_bytes());
    v.extend_from_slice(message.as_bytes());
    v
}

fn lenenc_str(out: &mut Vec<u8>, s: &[u8]) {
    put_lenenc(out, s.len() as u64);
    out.extend_from_slice(s);
}

/// A `ColumnDefinition41`.
pub fn column_definition(c: &Col) -> Vec<u8> {
    let mut v = Vec::new();
    for s in [&b"def"[..], b"shop", b"t", b"t"] {
        lenenc_str(&mut v, s);
    }
    lenenc_str(&mut v, c.name.as_bytes());
    lenenc_str(&mut v, c.name.as_bytes());
    v.push(0x0c);
    v.extend_from_slice(&c.charset.to_le_bytes());
    v.extend_from_slice(&c.length.to_le_bytes());
    v.push(c.ty);
    v.extend_from_slice(&c.flags.to_le_bytes());
    v.push(0);
    v.extend_from_slice(&[0, 0]);
    v
}

/// A text row.
pub fn text_row(values: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut v = Vec::new();
    for x in values {
        match x {
            None => v.push(0xFB),
            Some(b) => lenenc_str(&mut v, b),
        }
    }
    v
}

/// A text cell in the binary form of its column's type: numbers little-endian, dates and times
/// as their fields after a length byte, the rest length-encoded as it is. A cell that does not
/// read as its type is written as zero.
pub fn binary_value(c: &Col, cell: &[u8]) -> Vec<u8> {
    let t = std::str::from_utf8(cell).unwrap_or_default();
    let int = |w: usize| {
        let v: i128 = t.parse().unwrap_or(0);
        v.to_le_bytes().get(..w).unwrap_or_default().to_vec()
    };
    let num = |s: &str| s.parse::<u32>().unwrap_or(0);
    match c.ty {
        field::TINY => int(1),
        field::SHORT | field::YEAR => int(2),
        field::LONG | field::INT24 => int(4),
        field::LONGLONG => int(8),
        field::FLOAT => t.parse::<f32>().unwrap_or(0.0).to_le_bytes().to_vec(),
        field::DOUBLE => t.parse::<f64>().unwrap_or(0.0).to_le_bytes().to_vec(),
        field::DATE
        | field::NEWDATE
        | field::DATETIME
        | field::DATETIME2
        | field::TIMESTAMP
        | field::TIMESTAMP2 => {
            let (date, time) = t.split_once(' ').unwrap_or((t, "00:00:00"));
            let d: Vec<u32> = date.split('-').map(num).collect();
            let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
            let h: Vec<u32> = hms.split(':').map(num).collect();
            let us = num(&format!("{frac:0<6}"));
            let at = |v: &[u32], i: usize| v.get(i).copied().unwrap_or(0);
            let mut v = Vec::new();
            v.extend_from_slice(&(at(&d, 0) as u16).to_le_bytes());
            v.extend_from_slice(&[at(&d, 1) as u8, at(&d, 2) as u8]);
            v.extend_from_slice(&[at(&h, 0) as u8, at(&h, 1) as u8, at(&h, 2) as u8]);
            v.extend_from_slice(&us.to_le_bytes());
            // the shortest length that keeps every field that is not zero
            let n = if v.iter().all(|b| *b == 0) {
                0
            } else if us != 0 {
                11
            } else if v.get(4..7).is_some_and(|x| x.iter().any(|b| *b != 0)) {
                7
            } else {
                4
            };
            v.truncate(n);
            v.insert(0, n as u8);
            v
        }
        field::TIME | field::TIME2 => {
            let (neg, t) = t.strip_prefix('-').map_or((0u8, t), |r| (1, r));
            let (hms, frac) = t.split_once('.').unwrap_or((t, ""));
            let h: Vec<u32> = hms.split(':').map(num).collect();
            let at = |i: usize| h.get(i).copied().unwrap_or(0);
            let us = num(&format!("{frac:0<6}"));
            let mut v = vec![neg];
            v.extend_from_slice(&(at(0) / 24).to_le_bytes());
            v.extend_from_slice(&[(at(0) % 24) as u8, at(1) as u8, at(2) as u8]);
            v.extend_from_slice(&us.to_le_bytes());
            let n = if v.iter().all(|b| *b == 0) {
                0
            } else if us != 0 {
                12
            } else {
                8
            };
            v.truncate(n);
            v.insert(0, n as u8);
            v
        }
        _ => {
            let mut v = Vec::new();
            lenenc_str(&mut v, cell);
            v
        }
    }
}

/// A binary row: `0x00`, the null bitmap (bits from 2), then each value that is not null in its
/// column type's binary form ([`binary_value`]).
pub fn binary_row(columns: &[Col], values: &[Option<Vec<u8>>]) -> Vec<u8> {
    let mut nulls = vec![0u8; (columns.len() + 9) / 8];
    let mut tail = Vec::new();
    for (i, (c, x)) in columns.iter().zip(values).enumerate() {
        match x {
            None => {
                if let Some(b) = nulls.get_mut((i + 2) / 8) {
                    *b |= 1 << ((i + 2) % 8);
                }
            }
            Some(cell) => tail.extend_from_slice(&binary_value(c, cell)),
        }
    }
    let mut v = vec![0];
    v.extend_from_slice(&nulls);
    v.extend_from_slice(&tail);
    v
}

/// The packets of a whole result set with rows written by `row`; its last packet carries
/// `status`.
fn rows_set(
    out: &mut Out,
    columns: &[Col],
    rows: &[Vec<Option<Vec<u8>>>],
    status: u16,
    row: impl Fn(&[Col], &[Option<Vec<u8>>]) -> Vec<u8>,
) {
    let mut count = Vec::new();
    put_lenenc(&mut count, columns.len() as u64);
    out.packet(&count);
    for c in columns {
        out.packet(&column_definition(c));
    }
    out.packet(&eof(2));
    for r in rows {
        out.packet(&row(columns, r));
    }
    out.packet(&eof(status));
}

/// The packets of a whole text result set; its last packet carries `status`.
pub fn result_set(out: &mut Out, columns: &[Col], rows: &[Vec<Option<Vec<u8>>>], status: u16) {
    rows_set(out, columns, rows, status, |_, r| text_row(r));
}

/// The packets of a whole binary result set (an execution's); its last packet carries `status`.
pub fn binary_result_set(out: &mut Out, columns: &[Col], rows: &[Vec<Option<Vec<u8>>>], status: u16) {
    rows_set(out, columns, rows, status, binary_row);
}

/// `r` written to `out`, its rows binary when `binary` (an execution's).
fn reply(out: &mut Out, r: &Reply, more: bool, binary: bool) {
    let status = if more { 2 | crate::proto::MORE_RESULTS } else { 2 };
    match r {
        Reply::Rows { columns, rows } if binary => binary_result_set(out, columns, rows, status),
        Reply::Rows { columns, rows } => result_set(out, columns, rows, status),
        Reply::Ok => out.packet(&ok(status)),
        Reply::Error(code, state, m) => out.packet(&err(*code, state, m)),
        Reply::Raw(b) => out.bytes.extend_from_slice(b),
        Reply::Many(v) => {
            for (i, r) in v.iter().enumerate() {
                reply(out, r, more || i + 1 < v.len(), binary);
            }
        }
    }
}

/// A `COM_STMT_PREPARE_OK` of statement `id`, then its parameters' and columns' definitions.
fn prepared(out: &mut Out, id: u32, params: u16, columns: &[Col]) {
    let mut v = vec![0];
    v.extend_from_slice(&id.to_le_bytes());
    v.extend_from_slice(&(columns.len() as u16).to_le_bytes());
    v.extend_from_slice(&params.to_le_bytes());
    v.extend_from_slice(&[0, 0, 0]);
    out.packet(&v);
    if params > 0 {
        for _ in 0..params {
            out.packet(&column_definition(&Col::new("?", field::VAR_STRING)));
        }
        out.packet(&eof(2));
    }
    if !columns.is_empty() {
        for c in columns {
            out.packet(&column_definition(c));
        }
        out.packet(&eof(2));
    }
}

/// The values a `COM_STMT_EXECUTE` binds to a statement of `count` parameters; `None` when the
/// packet does not read as one.
fn bound_values(p: &[u8], count: usize) -> Option<Vec<Bound>> {
    // after the command, the statement id, the flags and the iteration count
    let mut r = Rd(p.get(10..)?);
    if count == 0 {
        return r.is_empty().then(Vec::new);
    }
    let nulls = r.bytes(count.div_ceil(8)).ok()?;
    if r.u8().ok()? != 1 {
        return None;
    }
    let mut types = Vec::with_capacity(count);
    for _ in 0..count {
        types.push((r.u8().ok()?, r.u8().ok()?));
    }
    let mut out = Vec::with_capacity(count);
    for (i, (ty, _flags)) in types.into_iter().enumerate() {
        let null = nulls.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0);
        let value = match (null, layout(ty)?) {
            (true, _) => None,
            // a NULL type without its bit in the null bitmap is malformed
            (false, Layout::Null) => return None,
            (false, Layout::Fixed(n)) => Some(r.bytes(n).ok()?.to_vec()),
            (false, Layout::LenEnc) => Some(r.lenenc_bytes().ok()??.to_vec()),
            (false, Layout::Temporal) => {
                let n = usize::from(r.u8().ok()?);
                Some(r.bytes(n).ok()?.to_vec())
            }
        };
        out.push(Bound { ty, value });
    }
    r.is_empty().then_some(out)
}

fn read_packet(r: &mut dyn Io) -> io::Result<(u8, Vec<u8>)> {
    let mut h = [0u8; 4];
    r.read_exact(&mut h)?;
    let len = usize::from(h[0]) | (usize::from(h[1]) << 8) | (usize::from(h[2]) << 16);
    let mut v = vec![0u8; len];
    r.read_exact(&mut v)?;
    Ok((h[3], v))
}

const NONCE: &[u8; 20] = b"abcdefghij0123456789";
const NONCE2: &[u8; 20] = b"zyxwvutsrqPONMLKJIHG";

fn plugin_of(m: Method) -> &'static str {
    match m {
        Method::Native => auth::NATIVE,
        Method::CachingFast | Method::CachingFull => auth::CACHING_SHA2,
        Method::Clear => auth::CLEAR,
    }
}

fn handshake(script: &Script) -> Vec<u8> {
    let plugin = match (script.switch, script.method) {
        (false, Method::Clear) | (true, Method::CachingFast | Method::CachingFull) => auth::NATIVE,
        (false, m) => plugin_of(m),
        (true, _) => auth::CACHING_SHA2,
    };
    if script.mariadb {
        mariadb_greeting(script.tls, plugin)
    } else {
        greeting(script.tls, plugin)
    }
}

/// MariaDB's own capabilities a MariaDB 10.11 server offers, in the handshake's extended part
/// (bits 32 and up of MariaDB's flags: `MARIADB_CLIENT_PROGRESS`, `_STMT_BULK_OPERATIONS`,
/// `_EXTENDED_METADATA`, `_CACHE_METADATA`).
pub const MARIADB_EXTENDED: u32 = 1 | 1 << 2 | 1 << 3 | 1 << 4;

/// A MariaDB 10.11 server's `Protocol::HandshakeV10`: as [`greeting`]'s, with the `5.5.5-` version
/// prefix, `CLIENT_MYSQL` (MySQL's `CLIENT_LONG_PASSWORD`) cleared and [`MARIADB_EXTENDED`] in the
/// last four of the ten reserved bytes.
pub fn mariadb_greeting(tls: bool, plugin: &str) -> Vec<u8> {
    let mut v = greeting(tls, plugin);
    let version = b"8.4.0-bicraft-fake";
    let mariadb = b"5.5.5-10.11.6-MariaDB-bicraft-fake";
    v.splice(1..1 + version.len(), mariadb.iter().copied());
    // the lower capability bytes follow the version, its NUL, the thread id, 8 nonce bytes and a
    // filler
    let at = 1 + mariadb.len() + 1 + 4 + 8 + 1;
    if let Some(b) = v.get_mut(at) {
        *b &= !(cap::LONG_PASSWORD as u8);
    }
    // then the collation, the status, the upper capabilities, the nonce length and 6 + 4 reserved
    // bytes
    let ext = at + 2 + 1 + 2 + 2 + 1 + 6;
    if let Some(r) = v.get_mut(ext..ext + 4) {
        r.copy_from_slice(&MARIADB_EXTENDED.to_le_bytes());
    }
    v
}

/// A `Protocol::HandshakeV10` offering `plugin`, with `CLIENT_SSL` when `tls`.
pub fn greeting(tls: bool, plugin: &str) -> Vec<u8> {
    let mut caps = cap::LONG_PASSWORD
        | cap::LONG_FLAG
        | cap::CONNECT_WITH_DB
        | cap::LOCAL_FILES
        | cap::PROTOCOL_41
        | cap::TRANSACTIONS
        | cap::SECURE_CONNECTION
        | cap::MULTI_STATEMENTS
        | cap::MULTI_RESULTS
        | cap::PLUGIN_AUTH
        | cap::PLUGIN_AUTH_LENENC_CLIENT_DATA
        | cap::DEPRECATE_EOF;
    if tls {
        caps |= cap::SSL;
    }
    let mut v = vec![10];
    v.extend_from_slice(b"8.4.0-bicraft-fake\0");
    v.extend_from_slice(&CONNECTION_ID.to_le_bytes());
    v.extend_from_slice(&NONCE[..8]);
    v.push(0);
    v.extend_from_slice(&((caps & 0xFFFF) as u16).to_le_bytes());
    v.push(255);
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
    v.push(21);
    v.extend_from_slice(&[0; 10]);
    v.extend_from_slice(&NONCE[8..]);
    v.push(0);
    v.extend_from_slice(plugin.as_bytes());
    v.push(0);
    v
}

fn xor(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b).map(|(x, y)| x ^ y).collect()
}

/// The server's check of a `mysql_native_password` answer, from `SHA1(SHA1(password))` only.
fn native_ok(password: &str, nonce: &[u8], answer: &[u8]) -> bool {
    if password.is_empty() {
        return answer.is_empty();
    }
    let stored = digest(
        &SHA1_FOR_LEGACY_USE_ONLY,
        digest(&SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes()).as_ref(),
    );
    let mut c = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    c.update(nonce);
    c.update(stored.as_ref());
    let h1 = xor(answer, c.finish().as_ref());
    answer.len() == 20 && digest(&SHA1_FOR_LEGACY_USE_ONLY, &h1).as_ref() == stored.as_ref()
}

/// The server's check of a `caching_sha2_password` scramble, from `SHA256(SHA256(password))`.
fn caching_ok(password: &str, nonce: &[u8], answer: &[u8]) -> bool {
    if password.is_empty() {
        return answer.is_empty();
    }
    let stored = digest(&SHA256, digest(&SHA256, password.as_bytes()).as_ref());
    let mut c = Context::new(&SHA256);
    c.update(stored.as_ref());
    c.update(nonce);
    let h1 = xor(answer, c.finish().as_ref());
    answer.len() == 32 && digest(&SHA256, &h1).as_ref() == stored.as_ref()
}

fn cstr(b: &[u8]) -> (String, &[u8]) {
    let i = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    (
        String::from_utf8_lossy(&b[..i]).into_owned(),
        b.get(i + 1..).unwrap_or_default(),
    )
}

fn serve(mut tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut out = Out::new(0);
    out.packet(&handshake(script));
    tcp.write_all(&out.bytes)?;
    let (_, mut resp) = read_packet(&mut tcp)?;
    let mut encrypted = false;
    let mut io: Box<dyn Io> = Box::new(tcp.try_clone()?);
    let mut seq = 2u8;
    if resp.len() == 32 {
        let caps = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
        if caps & cap::SSL == 0 || !script.tls {
            return Err(other("an SSLRequest the server did not offer"));
        }
        let conn = ServerConnection::new(tls).map_err(other)?;
        io = Box::new(StreamOwned::new(conn, tcp));
        encrypted = true;
        let (_, r) = read_packet(&mut *io)?;
        resp = r;
        seq = 3;
    }
    if resp.len() < 33 {
        return Err(other("a short handshake response"));
    }
    let caps = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
    // MariaDB: the client's own capabilities are the last four of the 23 reserved bytes
    let extended = u32::from_le_bytes([resp[28], resp[29], resp[30], resp[31]]);
    if script.mariadb && (caps & cap::LONG_PASSWORD != 0 || extended != 0) {
        return Err(other("a MariaDB capability the fake does not speak"));
    }
    let (user, rest) = cstr(&resp[32..]);
    // the answer's length: one byte (a length-encoded integer below 251 is the same byte)
    let n = usize::from(*rest.first().unwrap_or(&0));
    let (answer, rest) = (
        rest.get(1..1 + n).unwrap_or_default().to_vec(),
        rest.get(1 + n..).unwrap_or_default(),
    );
    let (database, rest) = if caps & cap::CONNECT_WITH_DB != 0 {
        cstr(rest)
    } else {
        (String::new(), rest)
    };
    let (client_plugin, _) = cstr(rest);
    note(seen, |s| {
        s.logins.push((user.clone(), database.clone(), encrypted, caps))
    });
    let mut out = Out::new(seq);
    let send = |io: &mut dyn Io, out: &mut Out, payload: &[u8]| -> io::Result<()> {
        out.bytes.clear();
        out.packet(payload);
        io.write_all(&out.bytes)
    };
    // the answer to check, and its nonce: after a switch, the client's next packet
    let offered = plugin_of(script.method);
    let (answer, nonce): (Vec<u8>, &[u8]) = if client_plugin != offered {
        let mut sw = vec![0xFE];
        sw.extend_from_slice(offered.as_bytes());
        sw.push(0);
        if script.method != Method::Clear {
            sw.extend_from_slice(NONCE2);
            sw.push(0);
        }
        send(&mut *io, &mut out, &sw)?;
        let (s, a) = read_packet(&mut *io)?;
        out.seq = s.wrapping_add(1);
        (a, NONCE2)
    } else {
        (answer, NONCE)
    };
    let pw = &script.password;
    let ok_auth = match script.method {
        Method::Native => native_ok(pw, nonce, &answer),
        Method::CachingFast => {
            let good = caching_ok(pw, nonce, &answer);
            if good {
                send(&mut *io, &mut out, &[1, 3])?;
            }
            good
        }
        Method::CachingFull | Method::Clear => {
            let given = if script.method == Method::CachingFull {
                send(&mut *io, &mut out, &[1, 4])?;
                let (s, a) = read_packet(&mut *io)?;
                out.seq = s.wrapping_add(1);
                a
            } else {
                answer
            };
            let (text, _) = cstr(&given);
            note(seen, |s| s.cleartext.push(text.clone()));
            text == *pw
        }
    };
    if !ok_auth || user != script.user {
        note(seen, |s| s.auth.push("refused".into()));
        let m = format!("Access denied for user '{user}'@'localhost' (using password: YES)");
        return send(&mut *io, &mut out, &err(1045, "28000", &m));
    }
    note(seen, |s| s.auth.push(format!("ok {:?}", script.method)));
    send(&mut *io, &mut out, &ok(2))?;
    let mut answered = 0usize;
    // the prepared statements: their text and parameter count, by id
    let mut statements: HashMap<u32, (String, u16)> = HashMap::new();
    let mut next_id = 0u32;
    loop {
        if script.close_after.is_some_and(|n| answered >= n) {
            // the server ends the idle connection: the client sees it closed
            return Ok(());
        }
        let (_, p) = read_packet(&mut *io)?;
        let mut out = Out::new(1);
        match p.first() {
            Some(&crate::proto::COM_QUIT) | None => return Ok(()),
            Some(&crate::proto::COM_PING) => {
                note(seen, |s| s.pings += 1);
                if script.silent_checks {
                    // as a server that stopped answering: read what the client sends, until it closes
                    let _ = io::copy(&mut *io, &mut io::sink());
                    return Ok(());
                }
                out.packet(&ok(2));
            }
            Some(&crate::proto::COM_QUERY) => {
                let sql = String::from_utf8_lossy(&p[1..]).into_owned();
                note(seen, |s| s.queries.push(sql.clone()));
                if script.endless.as_ref().is_some_and(|e| sql.contains(e)) {
                    continue;
                }
                answered += 1;
                let r = (script.answer)(&sql);
                reply(&mut out, &r, false, false);
                if matches!(r, Reply::Raw(_)) {
                    // a hostile answer ends the connection
                    return io.write_all(&out.bytes);
                }
            }
            Some(&crate::proto::COM_STMT_PREPARE) => {
                let sql = String::from_utf8_lossy(&p[1..]).into_owned();
                note(seen, |s| s.queries.push(sql.clone()));
                match (script.answer)(&sql) {
                    Reply::Error(code, state, m) => out.packet(&err(code, &state, &m)),
                    r => {
                        next_id += 1;
                        let params = sql.matches('?').count() as u16;
                        let columns = match r {
                            Reply::Rows { columns, .. } => columns,
                            _ => Vec::new(),
                        };
                        prepared(&mut out, next_id, params, &columns);
                        statements.insert(next_id, (sql, params));
                    }
                }
            }
            Some(&crate::proto::COM_STMT_EXECUTE) => {
                let id = p
                    .get(1..5)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                match statements.get(&id) {
                    None => out.packet(&err(1243, "HY000", "Unknown prepared statement handler")),
                    Some((sql, count)) => match bound_values(&p, usize::from(*count)) {
                        None => out.packet(&err(1210, "HY000", "Incorrect arguments to EXECUTE")),
                        Some(values) => {
                            note(seen, |s| s.bound.push(values));
                            answered += 1;
                            let r = (script.answer)(sql);
                            reply(&mut out, &r, false, true);
                            if matches!(r, Reply::Raw(_)) {
                                return io.write_all(&out.bytes);
                            }
                        }
                    },
                }
            }
            Some(&crate::proto::COM_STMT_CLOSE) => {
                let id = p
                    .get(1..5)
                    .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                statements.remove(&id);
                note(seen, |s| s.closed += 1);
            }
            Some(_) => out.packet(&err(1047, "08S01", "Unknown command")),
        }
        io.write_all(&out.bytes)?;
    }
}

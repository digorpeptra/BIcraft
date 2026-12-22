//! A scripted IBM Netezza server on 127.0.0.1 for tests (feature `fake-server`), written by hand
//! from the message formats IBM's drivers nzpy (Apache-2.0) and nzgo (MIT) read: it agrees on
//! the handshake version (proposing an older one when its script says so), reads the database,
//! answers the encryption request (TLS with the test certificate of [`super::CA_PEM`]), reads the
//! client's information, signs the user in with its script's method (clear text, MD5 or SHA-256
//! with a 2-byte salt, checking the answer; a refusal never repeats the password), then answers
//! queries with rows as binary records or text rows. No real Netezza is involved.
//!
//! Role: serve connector (test)

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use base64::Engine as _;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::nz_proto::{self as p, auth, nz, op};

/// How the fake server signs users in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Cleartext,
    Md5,
    Sha256,
    /// A Kerberos request (code 2), which the client refuses.
    Kerberos,
}

/// A column type of a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Col {
    Int1,
    Int2,
    Int4,
    Int8,
    Float8,
    Bool,
    Date,
    Time,
    Timestamp,
    /// `NUMERIC(precision, scale)`.
    Numeric(i32, i32),
    /// `CHAR(n)`.
    Char(usize),
    Varchar,
    NVarchar,
}

impl Col {
    /// (type object id, record type id, record size, fixed).
    fn layout(self) -> (u32, i32, usize, bool) {
        match self {
            Col::Int1 => (p::oid::INT1, nz::INT1, 1, true),
            Col::Int2 => (21, nz::INT2, 2, true),
            Col::Int4 => (23, nz::INT, 4, true),
            Col::Int8 => (20, nz::INT8, 8, true),
            Col::Float8 => (701, nz::DOUBLE, 8, true),
            Col::Bool => (16, nz::BOOL, 1, true),
            Col::Date => (1082, nz::DATE, 4, true),
            Col::Time => (1083, nz::TIME, 8, true),
            Col::Timestamp => (p::oid::TIMESTAMP, nz::TIMESTAMP, 8, true),
            Col::Numeric(precision, _) => (1700, nz::NUMERIC, numeric_words(precision) * 4, true),
            Col::Char(n) => (1042, nz::CHAR, n, true),
            Col::Varchar => (1043, nz::VARCHAR, 0, false),
            Col::NVarchar => (p::oid::NVARCHAR, nz::NVARCHAR, 0, false),
        }
    }

    /// The size word of the record description (a numeric's precision and scale).
    fn size_word(self) -> i32 {
        match self {
            Col::Numeric(precision, scale) => (precision << 8) | scale,
            other => i32::try_from(other.layout().2).unwrap_or(0),
        }
    }
}

fn numeric_words(precision: i32) -> usize {
    match precision {
        0..=9 => 1,
        10..=18 => 2,
        _ => 4,
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of text values (`None`: NULL), sent as binary records (`X`, `Y`).
    Records {
        columns: Vec<(String, Col)>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// The same sent as text rows (`D`), as catalogue queries are.
    Text {
        columns: Vec<(String, Col)>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// A statement without rows.
    Done,
    /// An error with this text.
    Error(String),
    /// These bytes, sent as they are in place of an answer (hostile servers).
    Raw(Vec<u8>),
}

type Cells<'a> = &'a [&'a [Option<&'a str>]];
/// Named columns and their text rows, owned.
type Owned = (Vec<(String, Col)>, Vec<Vec<Option<String>>>);

fn owned(columns: &[(&str, Col)], rows: Cells<'_>) -> Owned {
    (
        columns.iter().map(|(n, c)| (n.to_string(), *c)).collect(),
        rows.iter()
            .map(|r| r.iter().map(|c| c.map(str::to_string)).collect())
            .collect(),
    )
}

impl Reply {
    /// Binary records from `&str` cells.
    pub fn records(columns: &[(&str, Col)], rows: Cells<'_>) -> Self {
        let (columns, rows) = owned(columns, rows);
        Reply::Records { columns, rows }
    }

    /// Text rows from `&str` cells.
    pub fn text(columns: &[(&str, Col)], rows: Cells<'_>) -> Self {
        let (columns, rows) = owned(columns, rows);
        Reply::Text { columns, rows }
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    pub method: Method,
    /// Accept TLS when the client asks for it (else answer `N`).
    pub tls: bool,
    /// The newest handshake version it runs (it proposes this one to a newer client).
    pub version: i16,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            method: Method::Sha256,
            tls: true,
            version: p::HANDSHAKE_VERSION,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The handshake versions the client asked for, in order.
    pub versions: Vec<i16>,
    /// The databases named.
    pub databases: Vec<String>,
    /// The security levels asked for.
    pub levels: Vec<i32>,
    /// The users named.
    pub users: Vec<String>,
    /// The client information opcodes, in order.
    pub information: Vec<i16>,
    /// How each sign-in ended: `ok <method>` or `refused`.
    pub auth: Vec<String>,
    /// The password answers received.
    pub answers: Vec<String>,
    /// The queries, in order, with their command numbers.
    pub queries: Vec<(i32, String)>,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `Netezza.Database` for it: `127.0.0.1:<port>`.
    pub fn server(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Starts a server with `script` on an ephemeral port of 127.0.0.1.
pub fn start(script: Script) -> io::Result<FakeServer> {
    let tls = bicraft_data::wire::fake::server_config(super::CERT_PEM, super::KEY_PEM, false)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        seen: l.seen,
        _thread: l.thread,
    })
}

trait Io: Read + Write {}
impl<T: Read + Write> Io for T {}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn note(seen: &Mutex<Seen>, f: impl FnOnce(&mut Seen)) {
    if let Ok(mut s) = seen.lock() {
        f(&mut s);
    }
}

fn exact(r: &mut dyn Io, n: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

fn word(b: &[u8]) -> i32 {
    let mut a = [0u8; 4];
    for (d, s) in a.iter_mut().zip(b) {
        *d = *s;
    }
    i32::from_be_bytes(a)
}

fn half(b: &[u8]) -> i16 {
    let mut a = [0u8; 2];
    for (d, s) in a.iter_mut().zip(b) {
        *d = *s;
    }
    i16::from_be_bytes(a)
}

/// A handshake message: (opcode, value).
fn read_handshake(r: &mut dyn Io) -> io::Result<(i16, Vec<u8>)> {
    let len = word(&exact(r, 4)?);
    if !(6..=4096).contains(&len) {
        return Err(other("bad handshake message"));
    }
    let body = exact(r, usize::try_from(len - 4).map_err(other)?)?;
    Ok((half(&body), body.get(2..).unwrap_or_default().to_vec()))
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(b.get(..end).unwrap_or_default()).into_owned()
}

/// A message after the handshake: the tag, a command number, the length, the body.
pub fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    v.extend_from_slice(&0i32.to_be_bytes());
    v.extend_from_slice(&i32::try_from(body.len()).unwrap_or(0).to_be_bytes());
    v.extend_from_slice(body);
    v
}

/// A binary record message (`Y`): the length, the record's length, the record.
pub fn record_message(record: &[u8]) -> Vec<u8> {
    let n = i32::try_from(record.len()).unwrap_or(0);
    let mut v = vec![b'Y'];
    v.extend_from_slice(&0i32.to_be_bytes());
    v.extend_from_slice(&(n + 4).to_be_bytes());
    v.extend_from_slice(&n.to_be_bytes());
    v.extend_from_slice(record);
    v
}

/// A `T` body.
pub fn row_description(columns: &[(String, Col)]) -> Vec<u8> {
    let mut v = i16::try_from(columns.len()).unwrap_or(0).to_be_bytes().to_vec();
    for (name, c) in columns {
        v.extend_from_slice(name.as_bytes());
        v.push(0);
        v.extend_from_slice(&c.layout().0.to_be_bytes());
        v.extend_from_slice(&0i16.to_be_bytes());
        v.extend_from_slice(&(-1i32).to_be_bytes());
        v.push(0);
    }
    v
}

/// The record layout of `columns`: the header (length and null bitmap), then the fixed fields
/// in order, then the variable ones.
struct Layout {
    /// Each column's fixed offset, or its index among the variable fields.
    offsets: Vec<usize>,
    fixed_end: usize,
}

fn layout(columns: &[(String, Col)]) -> Layout {
    let header = 2 + columns.len().div_ceil(8);
    let (mut at, mut var) = (header, 0usize);
    let mut offsets = Vec::new();
    for (_, c) in columns {
        let (_, _, size, fixed) = c.layout();
        if fixed {
            offsets.push(at);
            at += size;
        } else {
            offsets.push(var);
            var += 1;
        }
    }
    Layout {
        offsets,
        fixed_end: at,
    }
}

/// An `X` body for `columns`.
pub fn dbos_description(columns: &[(String, Col)]) -> Vec<u8> {
    let l = layout(columns);
    let n = i32::try_from(columns.len()).unwrap_or(0);
    let fixed = columns.iter().filter(|(_, c)| c.layout().3).count();
    let i = |x: usize| i32::try_from(x).unwrap_or(0);
    let mut v = Vec::new();
    for x in [1, 1, 0, 0, i(fixed), n - i(fixed), i(l.fixed_end), 65_535, n] {
        v.extend_from_slice(&x.to_be_bytes());
    }
    for (k, (_, c)) in columns.iter().enumerate() {
        let (_, ty, size, is_fixed) = c.layout();
        for x in [
            ty,
            c.size_word(),
            i(size),
            i(l.offsets.get(k).copied().unwrap_or(0)),
            i(k),
            i(k),
            1,
            i32::from(is_fixed),
            0,
        ] {
            v.extend_from_slice(&x.to_be_bytes());
        }
    }
    v.extend_from_slice(&[0; 8]);
    v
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

/// A numeric's words (most significant first, each little-endian) of a decimal text.
fn numeric(t: &str, precision: i32, scale: i32) -> Vec<u8> {
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let scale = usize::try_from(scale).unwrap_or(0);
    let frac = format!("{frac:0<scale$}");
    let digits = format!("{int}{}", frac.get(..scale).unwrap_or_default());
    let v: i128 = digits.parse().unwrap_or(0);
    let words = numeric_words(precision);
    let mut out = Vec::new();
    for w in (0..words).rev() {
        let word = (v >> (32 * w)) as u32;
        out.extend_from_slice(&word.to_le_bytes());
    }
    out
}

fn latin1(t: &str) -> Vec<u8> {
    t.chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect()
}

/// A `Y` record of one row.
pub fn record(columns: &[(String, Col)], row: &[Option<String>]) -> Vec<u8> {
    let l = layout(columns);
    let mut r = vec![0u8; l.fixed_end];
    let mut var = Vec::new();
    for (k, (_, c)) in columns.iter().enumerate() {
        let (_, _, size, fixed) = c.layout();
        let Some(t) = row.get(k).cloned().flatten() else {
            if let Some(b) = r.get_mut(2 + k / 8) {
                *b |= 1 << (k % 8);
            }
            if !fixed {
                var.extend_from_slice(&2u16.to_le_bytes());
            }
            continue;
        };
        let bytes = match c {
            Col::Int1 | Col::Int2 | Col::Int4 | Col::Int8 => {
                let v: i64 = t.parse().unwrap_or(0);
                v.to_le_bytes().get(..size).unwrap_or_default().to_vec()
            }
            Col::Float8 => t.parse::<f64>().unwrap_or(0.0).to_le_bytes().to_vec(),
            Col::Bool => vec![u8::from(t == "t" || t == "true")],
            Col::Date => i32::try_from(days(&t)).unwrap_or(0).to_le_bytes().to_vec(),
            Col::Time => time_micros(&t).to_le_bytes().to_vec(),
            Col::Timestamp => {
                let (d, time) = t.split_once(' ').unwrap_or((&t, "00:00:00"));
                (days(d) * 86_400_000_000 + time_micros(time))
                    .to_le_bytes()
                    .to_vec()
            }
            Col::Numeric(precision, scale) => numeric(&t, *precision, *scale),
            Col::Char(n) => {
                let mut b = latin1(&t);
                b.resize(*n, b' ');
                b
            }
            Col::Varchar | Col::NVarchar => {
                let b = if *c == Col::Varchar {
                    latin1(&t)
                } else {
                    t.into_bytes()
                };
                let len = u16::try_from(b.len() + 2).unwrap_or(u16::MAX);
                var.extend_from_slice(&len.to_le_bytes());
                var.extend_from_slice(&b);
                if len % 2 == 1 {
                    var.push(0);
                }
                continue;
            }
        };
        let at = l.offsets.get(k).copied().unwrap_or(0);
        if let Some(dst) = r.get_mut(at..at + bytes.len()) {
            dst.copy_from_slice(&bytes);
        }
    }
    r.extend_from_slice(&var);
    let n = u16::try_from(r.len()).unwrap_or(u16::MAX).to_le_bytes();
    if let Some(dst) = r.get_mut(..2) {
        dst.copy_from_slice(&n);
    }
    r
}

/// A `D` body of one row: the bitmap of present values, then each one's length and text.
pub fn text_row(row: &[Option<String>]) -> Vec<u8> {
    let mut v = vec![0u8; row.len().div_ceil(8)];
    for (k, c) in row.iter().enumerate() {
        if c.is_some()
            && let Some(b) = v.get_mut(k / 8)
        {
            *b |= 0x80 >> (k % 8);
        }
    }
    for t in row.iter().flatten() {
        v.extend_from_slice(&i32::try_from(t.len() + 4).unwrap_or(0).to_be_bytes());
        v.extend_from_slice(t.as_bytes());
    }
    v
}

fn error_frame(text: &str) -> Vec<u8> {
    let mut b = text.as_bytes().to_vec();
    b.push(0);
    frame(b'E', &b)
}

fn serve(mut tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    // the handshake version
    loop {
        let (code, v) = read_handshake(&mut tcp)?;
        if code != op::CLIENT_BEGIN {
            return Err(other("no handshake"));
        }
        let asked = half(&v);
        note(seen, |s| s.versions.push(asked));
        if asked <= script.version {
            tcp.write_all(b"N")?;
            break;
        }
        tcp.write_all(&[b'M', b'0' + u8::try_from(script.version).unwrap_or(2)])?;
    }
    let (code, db) = read_handshake(&mut tcp)?;
    if code != op::DB {
        return Err(other("no database"));
    }
    note(seen, |s| s.databases.push(cstr(&db)));
    tcp.write_all(b"N")?;
    let (code, level) = read_handshake(&mut tcp)?;
    if code != op::SSL_NEGOTIATE {
        return Err(other("no security negotiation"));
    }
    let level = word(&level);
    note(seen, |s| s.levels.push(level));
    let mut io: Box<dyn Io> = if level == p::ONLY_SECURED && script.tls {
        tcp.write_all(b"S")?;
        let (code, _) = read_handshake(&mut tcp)?;
        if code != op::SSL_CONNECT {
            return Err(other("no secured connect"));
        }
        let mut s = StreamOwned::new(ServerConnection::new(tls).map_err(other)?, tcp);
        s.write_all(b"N")?;
        Box::new(s)
    } else {
        tcp.write_all(b"N")?;
        Box::new(tcp)
    };
    // the client's information
    for _ in 0..32 {
        let (code, v) = read_handshake(&mut *io)?;
        note(seen, |s| s.information.push(code));
        if code == op::CLIENT_DONE {
            break;
        }
        if code == op::USER {
            note(seen, |s| s.users.push(cstr(&v)));
        }
        io.write_all(b"N")?;
    }
    // the sign-in
    let salt = *b"q7";
    let (code, label) = match script.method {
        Method::Cleartext => (auth::PASSWORD, "cleartext"),
        Method::Md5 => (auth::MD5, "md5"),
        Method::Sha256 => (auth::SHA256, "sha256"),
        Method::Kerberos => (auth::KRB5, "kerberos"),
    };
    let mut request = vec![b'R'];
    request.extend_from_slice(&code.to_be_bytes());
    if matches!(script.method, Method::Md5 | Method::Sha256) {
        request.extend_from_slice(&salt);
    }
    io.write_all(&request)?;
    if script.method == Method::Kerberos {
        return Ok(());
    }
    let len = word(&exact(&mut *io, 4)?);
    if !(5..=20_000).contains(&len) {
        return Err(other("bad password message"));
    }
    let answer = cstr(&exact(&mut *io, usize::try_from(len - 4).map_err(other)?)?);
    note(seen, |s| s.answers.push(answer.clone()));
    // the answer worked out here from the drivers' description (the digest of the salt then
    // the password, Base64 without padding), not with the client's own functions
    let salted = [salt.as_slice(), script.password.as_bytes()].concat();
    let b64 = |d: &[u8]| base64::engine::general_purpose::STANDARD_NO_PAD.encode(d);
    let expected = match script.method {
        Method::Md5 => b64(&md5::compute(&salted).0),
        Method::Sha256 => b64(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &salted).as_ref()),
        _ => script.password.clone(),
    };
    let user_ok = seen
        .lock()
        .map(|s| s.users.last().is_some_and(|u| *u == script.user))
        .unwrap_or(false);
    if answer != expected || !user_ok {
        note(seen, |s| s.auth.push("refused".into()));
        io.write_all(&error_frame(&format!(
            "FATAL 1:  password authentication failed for user '{}'",
            script.user
        )))?;
        return Ok(());
    }
    note(seen, |s| s.auth.push(format!("ok {label}")));
    let mut ok = vec![b'R'];
    ok.extend_from_slice(&auth::OK.to_be_bytes());
    io.write_all(&ok)?;
    io.write_all(&frame(b'K', &[0, 0, 0, 7, 0, 0, 0, 9]))?;
    io.write_all(&frame(b'Z', &[]))?;
    // queries
    loop {
        let tag = exact(&mut *io, 1)?;
        if tag.first() == Some(&b'X') {
            return Ok(());
        }
        if tag.first() != Some(&b'P') {
            return Err(other("not a query"));
        }
        let command = word(&exact(&mut *io, 4)?);
        let mut sql = Vec::new();
        loop {
            let b = exact(&mut *io, 1)?;
            match b.first() {
                Some(0) | None => break,
                Some(c) => sql.push(*c),
            }
            if sql.len() > 1 << 20 {
                return Err(other("query too long"));
            }
        }
        let sql = String::from_utf8_lossy(&sql).into_owned();
        note(seen, |s| s.queries.push((command, sql.clone())));
        let reply = if sql.to_ascii_lowercase().starts_with("set ") {
            Reply::Done
        } else {
            (script.answer)(&sql)
        };
        let mut out = frame(b'P', b"\0");
        match reply {
            Reply::Records { columns, rows } => {
                out.extend(frame(b'T', &row_description(&columns)));
                out.extend(frame(b'X', &dbos_description(&columns)));
                for r in &rows {
                    out.extend(record_message(&record(&columns, r)));
                }
                out.extend(frame(b'C', b"SELECT\0"));
            }
            Reply::Text { columns, rows } => {
                out.extend(frame(b'T', &row_description(&columns)));
                for r in &rows {
                    out.extend(frame(b'D', &text_row(r)));
                }
                out.extend(frame(b'C', b"SELECT\0"));
            }
            Reply::Done => out.extend(frame(b'C', b"SET VARIABLE\0")),
            Reply::Error(text) => out.extend(error_frame(&format!("ERROR:  {text}"))),
            Reply::Raw(bytes) => {
                io.write_all(&bytes)?;
                io.flush()?;
                continue;
            }
        }
        out.extend(frame(b'Z', &[]));
        io.write_all(&out)?;
        io.flush()?;
    }
}

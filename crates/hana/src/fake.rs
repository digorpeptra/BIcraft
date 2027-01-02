//! A scripted SAP HANA server on 127.0.0.1 for tests (feature `fake-server`): with TLS (a test
//! certificate for `localhost` and `127.0.0.1`, signed by [`CA_PEM`]) or plain TCP, it answers the
//! initialization request, `AUTHENTICATE` with the SCRAM method of its script and `CONNECT`
//! (checking the proof against the password of its script, refusing a wrong one with SQL error
//! 10, and sending its own proof back, right, wrong or missing as its script says), then runs
//! `EXECUTEDIRECT` through its script: the result-set metadata, the result set id and the rows in
//! packets of the script's size, more on each `FETCHNEXT`, until `CLOSERESULTSET` or
//! `DISCONNECT`. Everything is written by hand from docs/formats/hana.md; no real SAP HANA server
//! is involved.
//!
//! Role: serve connector (test)

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::auth::{self, SCRAMPBKDF2SHA256, ServerData};
use crate::cesu;
use crate::proto::{self, Head, OptValue, Part, ServerError, attr, function, message, part, segment};
use crate::types::{self, code};

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// The session id the fake server opens.
pub const SESSION: i64 = 0x4849_414E_4100_0001;

/// A column of a fake answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    pub code: u8,
    pub nullable: bool,
    pub fraction: i16,
    pub length: i16,
}

impl Col {
    /// A nullable column of type `code`.
    pub fn new(name: &str, code: u8) -> Self {
        Self {
            name: name.into(),
            code,
            nullable: true,
            fraction: 0,
            length: 0,
        }
    }

    /// A `DECIMAL(precision, scale)` column.
    pub fn decimal(name: &str, precision: i16, scale: i16) -> Self {
        Self {
            fraction: scale,
            length: precision,
            ..Self::new(name, code::DECIMAL)
        }
    }

    pub fn not_null(mut self) -> Self {
        self.nullable = false;
        self
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of values in text form (`None`: NULL): numbers and decimals as digits,
    /// dates `yyyy-mm-dd`, times `hh:mm:ss[.fff]`, timestamps `yyyy-mm-dd hh:mm:ss[.fff]`,
    /// booleans `true`/`false`, binary values as hexadecimal digits.
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// An SQL error: code, SQL state and text.
    Error(i32, String, String),
    /// These bytes, sent as they are in place of the answer (hostile servers); the server then
    /// closes the connection.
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

    pub fn error(code: i32, state: &str, text: &str) -> Self {
        Reply::Error(code, state.into(), text.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    /// The sign-in method it picks ([`SCRAMSHA256`] or [`SCRAMPBKDF2SHA256`]).
    pub method: &'static str,
    /// PBKDF2 iterations of [`SCRAMPBKDF2SHA256`].
    pub iterations: u32,
    /// TLS from the first byte, else plain TCP.
    pub tls: bool,
    /// Rows per packet: more come with `FETCHNEXT`.
    pub block: usize,
    /// Close a result set with its last packet (`RESULTSETCLOSED`), else wait for
    /// `CLOSERESULTSET`.
    pub close_at_end: bool,
    /// The server's proof in the connect reply.
    pub server_proof: ServerProof,
    /// Most units of a large object sent at a time.
    pub piece: usize,
    pub answer: Answer,
}

/// What the fake server sends as its own proof in the connect reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerProof {
    /// The proof computed from the password it holds.
    Right,
    /// 32 bytes that are not the proof (a server that does not know the password).
    Wrong,
    /// No proof at all.
    Missing,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            method: SCRAMPBKDF2SHA256,
            iterations: 15_000,
            tls: true,
            block: 32,
            close_at_end: false,
            server_proof: ServerProof::Right,
            piece: 100_000,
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
    /// The methods each `AUTHENTICATE` offered.
    pub offered: Vec<Vec<String>>,
    /// The connect options of the last `CONNECT`.
    pub options: Vec<(u8, OptValue)>,
    /// The session ids of the statements.
    pub sessions: Vec<i64>,
    /// `FETCHNEXT` and `CLOSERESULTSET` requests.
    pub fetches: usize,
    /// `READLOB` requests.
    pub pieces: usize,
    pub closes: usize,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `SapHana.Database` for it: `127.0.0.1:<port>`.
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

/// `(year, month, day)` of `yyyy-mm-dd`.
fn ymd(t: &str) -> Result<(i64, i64, i64), String> {
    let mut p = t
        .splitn(3, '-')
        .map(|x| x.parse::<i64>().map_err(|e| format!("`{t}`: {e}")));
    match (p.next(), p.next(), p.next()) {
        (Some(y), Some(m), Some(d)) => Ok((y?, m?, d?)),
        _ => Err(format!("`{t}` is not a date")),
    }
}

/// Milliseconds since midnight of `hh:mm:ss[.fff]`.
fn hms(t: &str) -> Result<i64, String> {
    let (main, frac) = t.split_once('.').unwrap_or((t, "0"));
    let mut p = main
        .splitn(3, ':')
        .map(|x| x.parse::<i64>().map_err(|e| format!("`{t}`: {e}")));
    let ms: i64 = format!("{frac:0<3}")
        .get(..3)
        .ok_or("bad fraction")?
        .parse()
        .map_err(|e| format!("`{t}`: {e}"))?;
    match (p.next(), p.next(), p.next()) {
        (Some(h), Some(m), Some(s)) => Ok(((h? * 60 + m?) * 60 + s?) * 1000 + ms),
        _ => Err(format!("`{t}` is not a time")),
    }
}

/// Days since 0001-01-01 and milliseconds since midnight of `yyyy-mm-dd[ hh:mm:ss[.fff]]`.
fn stamp(t: &str) -> Result<(i64, i64), String> {
    let (d, tm) = t.split_once(' ').unwrap_or((t, "00:00:00"));
    let (y, m, dd) = ymd(d)?;
    let days = types::days_of(y, m, dd).ok_or_else(|| format!("`{t}` is not a date"))?;
    Ok((days, hms(tm)?))
}

/// The decimal128 (binary integer form) of a decimal text.
pub fn decimal_bytes(t: &str) -> Result<[u8; 16], String> {
    let (negative, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let coefficient: u128 = format!("{int}{frac}")
        .parse()
        .map_err(|e| format!("`{t}`: {e}"))?;
    let exponent = 6176u128 - u128::try_from(frac.len()).map_err(|e| e.to_string())?;
    Ok((coefficient | (exponent << 113) | (u128::from(negative) << 127)).to_le_bytes())
}

fn var(out: &mut Vec<u8>, b: &[u8]) -> Result<(), String> {
    match b.len() {
        n @ 0..=245 => out.push(n as u8),
        n if n <= i16::MAX as usize => {
            out.push(246);
            out.extend_from_slice(&(n as i16).to_le_bytes());
        }
        n => {
            out.push(247);
            out.extend_from_slice(&i32::try_from(n).map_err(|e| e.to_string())?.to_le_bytes());
        }
    }
    out.extend_from_slice(b);
    Ok(())
}

fn hex(t: &str) -> Result<Vec<u8>, String> {
    (0..t.len())
        .step_by(2)
        .map(|i| {
            t.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| format!("`{t}` is not hexadecimal"))
        })
        .collect()
}

/// One value of `col` from its text, `None` for NULL.
pub fn encode_value(out: &mut Vec<u8>, col: &Col, value: Option<&str>) -> Result<(), String> {
    use code::*;
    let n = |t: &str| t.parse::<i64>().map_err(|e| format!("`{t}`: {e}"));
    let f = |t: &str| t.parse::<f64>().map_err(|e| format!("`{t}`: {e}"));
    match (col.code, value) {
        (TINYINT | SMALLINT | INT | BIGINT, None) => out.push(0),
        (TINYINT, Some(t)) => {
            out.push(1);
            out.push(u8::try_from(n(t)?).map_err(|e| e.to_string())?);
        }
        (SMALLINT, Some(t)) => {
            out.push(1);
            out.extend_from_slice(&i16::try_from(n(t)?).map_err(|e| e.to_string())?.to_le_bytes());
        }
        (INT, Some(t)) => {
            out.push(1);
            out.extend_from_slice(&i32::try_from(n(t)?).map_err(|e| e.to_string())?.to_le_bytes());
        }
        (BIGINT, Some(t)) => {
            out.push(1);
            out.extend_from_slice(&n(t)?.to_le_bytes());
        }
        (DECIMAL | SMALLDECIMAL, None) => {
            let mut b = [0u8; 16];
            b[15] = 0x70;
            out.extend_from_slice(&b);
        }
        (DECIMAL | SMALLDECIMAL, Some(t)) => out.extend_from_slice(&decimal_bytes(t)?),
        (REAL, None) => out.extend_from_slice(&[0xFF; 4]),
        (REAL, Some(t)) => out.extend_from_slice(&(f(t)? as f32).to_le_bytes()),
        (DOUBLE, None) => out.extend_from_slice(&[0xFF; 8]),
        (DOUBLE, Some(t)) => out.extend_from_slice(&f(t)?.to_le_bytes()),
        (
            CHAR | VARCHAR | NCHAR | NVARCHAR | STRING | NSTRING | SHORTTEXT | ALPHANUM | BINARY | VARBINARY
            | BSTRING,
            None,
        ) => out.push(255),
        (CHAR | VARCHAR | NCHAR | NVARCHAR | STRING | NSTRING | SHORTTEXT | ALPHANUM, Some(t)) => {
            var(out, &cesu::encode(t))?
        }
        (BINARY | VARBINARY | BSTRING, Some(t)) => var(out, &hex(t)?)?,
        (DATE, None) => out.extend_from_slice(&[0; 4]),
        (DATE, Some(t)) => {
            let (y, m, d) = ymd(t)?;
            out.extend_from_slice(&(u16::try_from(y).map_err(|e| e.to_string())? | 0x8000).to_le_bytes());
            out.push(u8::try_from(m - 1).map_err(|e| e.to_string())?);
            out.push(u8::try_from(d).map_err(|e| e.to_string())?);
        }
        (TIME, None) => out.extend_from_slice(&[0; 4]),
        (TIME, Some(t)) => time_bytes(out, hms(t)?)?,
        (TIMESTAMP, None) => out.extend_from_slice(&[0; 8]),
        (TIMESTAMP, Some(t)) => {
            let (d, tm) = t.split_once(' ').unwrap_or((t, "00:00:00"));
            encode_value(out, &Col::new("", DATE), Some(d))?;
            time_bytes(out, hms(tm)?)?;
        }
        (LONGDATE, None) => out.extend_from_slice(&types::LONGDATE_NULL.to_le_bytes()),
        (LONGDATE, Some(t)) => {
            let (days, ms) = stamp(t)?;
            let below = i64::from(bicraft_data::connect::ticks_below(t));
            out.extend_from_slice(&((days * 86_400_000 + ms) * 10_000 + below + 1).to_le_bytes());
        }
        (SECONDDATE, None) => out.extend_from_slice(&types::SECONDDATE_NULL.to_le_bytes()),
        (SECONDDATE, Some(t)) => {
            let (days, ms) = stamp(t)?;
            out.extend_from_slice(&(days * 86_400 + ms / 1000 + 1).to_le_bytes());
        }
        (DAYDATE, None) => out.extend_from_slice(&types::DAYDATE_NULL.to_le_bytes()),
        (DAYDATE, Some(t)) => {
            let (days, _) = stamp(t)?;
            out.extend_from_slice(&i32::try_from(days + 1).map_err(|e| e.to_string())?.to_le_bytes());
        }
        (SECONDTIME, None) => out.extend_from_slice(&types::SECONDTIME_NULL.to_le_bytes()),
        (SECONDTIME, Some(t)) => out.extend_from_slice(
            &i32::try_from(hms(t)? / 1000 + 1)
                .map_err(|e| e.to_string())?
                .to_le_bytes(),
        ),
        (BOOLEAN, None) => out.push(1),
        (BOOLEAN, Some(t)) => out.push(if t == "true" { 2 } else { 0 }),
        (CLOB | NCLOB | BLOB | TEXT | BINTEXT, None) => out.extend_from_slice(&[0, 0x01]),
        (CLOB | NCLOB | BLOB | TEXT | BINTEXT, Some(t)) => return large_value(out, col.code, t),
        (c, _) => return Err(format!("the fake writes no value of type code {c}")),
    }
    Ok(())
}

/// The bytes of a large object, and its source type.
fn large_bytes(code: u8, t: &str) -> Result<(u8, Vec<u8>), String> {
    Ok(match code {
        code::BLOB => (1, hex(t)?),
        code::CLOB => (2, t.as_bytes().to_vec()),
        _ => (3, cesu::encode(t)),
    })
}

/// The bytes of a large object from its `at`th unit (from 1), `n` units at most: bytes, or the UTF-16 units of a text.
fn piece(source: u8, data: &[u8], at: usize, n: usize) -> Vec<u8> {
    let mut unit = 0;
    let kept = data.iter().filter(|b| {
        unit += usize::from(source != 3 || **b & 0xC0 != 0x80);
        (at..at.saturating_add(n)).contains(&unit)
    });
    kept.copied().collect()
}

/// A large object in a row: its descriptor and its first [`IN_ROW`] units.
fn large_value(out: &mut Vec<u8>, code: u8, t: &str) -> Result<(), String> {
    let (source, data) = large_bytes(code, t)?;
    let units = if source == 3 {
        t.encode_utf16().count()
    } else {
        data.len()
    };
    let first = piece(source, &data, 1, IN_ROW);
    let last = if units <= IN_ROW { 0x04 } else { 0 };
    out.extend_from_slice(&[source, 0x02 | last, 0, 0]);
    for n in [units, data.len()] {
        out.extend_from_slice(&i64::try_from(n).map_err(|e| e.to_string())?.to_le_bytes());
    }
    out.extend_from_slice(&locator(source, &data));
    out.extend_from_slice(
        &i32::try_from(first.len())
            .map_err(|e| e.to_string())?
            .to_le_bytes(),
    );
    out.extend(first);
    Ok(())
}

/// How many units of a large object its row holds.
const IN_ROW: usize = 1024;

/// The identifier the fake gives a large object: the same content has the same one.
fn locator(source: u8, data: &[u8]) -> [u8; 8] {
    let mut all = vec![source];
    all.extend_from_slice(data);
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &all);
    let mut id = [0; 8];
    id.copy_from_slice(d.as_ref().get(..8).unwrap_or(&[0; 8]));
    id
}

fn time_bytes(out: &mut Vec<u8>, ms: i64) -> Result<(), String> {
    let h = u8::try_from(ms / 3_600_000).map_err(|e| e.to_string())?;
    let m = u8::try_from(ms / 60_000 % 60).map_err(|e| e.to_string())?;
    let rest = u16::try_from(ms % 60_000).map_err(|e| e.to_string())?;
    out.push(h | 0x80);
    out.push(m);
    out.extend_from_slice(&rest.to_le_bytes());
    Ok(())
}

/// The `RESULTSETMETADATA` part of `columns`: descriptors, then the names (each column's name as
/// its column and display name).
pub fn metadata_part(columns: &[Col]) -> Part {
    let mut desc = Vec::new();
    let mut names = Vec::new();
    for c in columns {
        let offset = u32::try_from(names.len()).unwrap_or(u32::MAX);
        let b = cesu::encode(&c.name);
        let b = b.get(..b.len().min(255)).unwrap_or_default();
        names.push(b.len() as u8);
        names.extend_from_slice(b);
        desc.push(if c.nullable { 0x02 } else { 0x01 });
        desc.push(c.code);
        desc.extend_from_slice(&c.fraction.to_le_bytes());
        desc.extend_from_slice(&c.length.to_le_bytes());
        desc.extend_from_slice(&0i16.to_le_bytes());
        desc.extend_from_slice(&u32::MAX.to_le_bytes());
        desc.extend_from_slice(&u32::MAX.to_le_bytes());
        desc.extend_from_slice(&offset.to_le_bytes());
        desc.extend_from_slice(&offset.to_le_bytes());
    }
    desc.extend_from_slice(&names);
    Part::new(
        part::RESULT_SET_METADATA,
        i32::try_from(columns.len()).unwrap_or(0),
        desc,
    )
}

/// The `RESULTSET` part of `rows`.
pub fn rows_part(columns: &[Col], rows: &[Vec<Option<String>>], attributes: u8) -> Result<Part, String> {
    let mut data = Vec::new();
    for r in rows {
        for (c, v) in columns.iter().zip(r) {
            encode_value(&mut data, c, v.as_deref())?;
        }
    }
    let mut p = Part::new(
        part::RESULT_SET,
        i32::try_from(rows.len()).map_err(|e| e.to_string())?,
        data,
    );
    p.attributes = attributes;
    Ok(p)
}

/// An open result set: its columns and the rows not sent yet.
type Pending = (Vec<Col>, VecDeque<Vec<Option<String>>>);

fn send<S: Write>(s: &mut S, session: i64, packet: i32, head: Head, parts: &[Part]) -> io::Result<()> {
    let b = proto::encode(session, packet, head, parts).map_err(other)?;
    s.write_all(&b)?;
    s.flush()
}

fn reply(function: u16) -> Head {
    Head::Reply {
        kind: segment::REPLY,
        function,
    }
}

fn error<S: Write>(
    s: &mut S,
    session: i64,
    packet: i32,
    code: i32,
    state: &str,
    text: &str,
) -> io::Result<()> {
    let e = ServerError {
        code,
        position: 0,
        level: 1,
        state: state.into(),
        text: text.into(),
    };
    let head = Head::Reply {
        kind: segment::ERROR,
        function: function::NIL,
    };
    send(s, session, packet, head, &[proto::error_part(&[e])])
}

/// The salted password and client key of the script's method, computed here step by step from
/// docs/formats/hana.md rather than with the client's [`auth`] functions, so a change of the
/// client's side shows.
fn keys(script: &Script, d: &ServerData) -> io::Result<(Vec<u8>, Vec<u8>)> {
    use aws_lc_rs::{digest, hmac, pbkdf2};
    let password = script.password.as_bytes();
    let salted: Vec<u8> = match d.iterations {
        Some(n) => {
            let n = std::num::NonZeroU32::new(n).ok_or_else(|| other("no iterations"))?;
            let mut out = [0u8; 32];
            pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, n, &d.salt, password, &mut out);
            out.to_vec()
        }
        None => hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, password), &d.salt)
            .as_ref()
            .to_vec(),
    };
    let key = digest::digest(&digest::SHA256, &salted).as_ref().to_vec();
    Ok((salted, key))
}

/// The proof field list the server expects: a count of 1 written big-endian, the length 32, the
/// proof.
fn expected_proof(script: &Script, d: &ServerData, client_challenge: &[u8]) -> io::Result<Vec<u8>> {
    use aws_lc_rs::{digest, hmac};
    let (_, key) = keys(script, d)?;
    let stored = digest::digest(&digest::SHA256, &key);
    let mut message = d.salt.clone();
    message.extend_from_slice(&d.challenge);
    message.extend_from_slice(client_challenge);
    let sig = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, stored.as_ref()), &message);
    let mut out = vec![0, 1, 32];
    out.extend(sig.as_ref().iter().zip(&key).map(|(s, k)| s ^ k));
    Ok(out)
}

/// The server's own proof: `HMAC(HMAC(salted password, salt), client challenge ‖ salt ‖ server
/// challenge)`.
fn own_proof(script: &Script, d: &ServerData, client_challenge: &[u8]) -> io::Result<Vec<u8>> {
    use aws_lc_rs::hmac;
    let (salted, _) = keys(script, d)?;
    let server_key = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &salted), &d.salt);
    let mut message = client_challenge.to_vec();
    message.extend_from_slice(&d.salt);
    message.extend_from_slice(&d.challenge);
    Ok(
        hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, server_key.as_ref()), &message)
            .as_ref()
            .to_vec(),
    )
}

/// The next packet of rows of the result set `id`, and whether it was the last.
fn block(pending: &mut HashMap<u64, Pending>, id: u64, script: &Script) -> io::Result<Part> {
    let Some((cols, rows)) = pending.get_mut(&id) else {
        return Err(other("no such result set"));
    };
    let n = script.block.max(1).min(rows.len());
    let now: Vec<Vec<Option<String>>> = rows.drain(..n).collect();
    let last = rows.is_empty();
    let mut attributes = if last { attr::LAST_PACKET } else { 0 };
    if last && script.close_at_end {
        attributes |= attr::RESULT_SET_CLOSED;
    }
    let p = rows_part(cols, &now, attributes).map_err(other)?;
    if last && script.close_at_end {
        pending.remove(&id);
    }
    Ok(p)
}

fn session<S: Read + Write>(s: &mut S, script: &Script, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut init = [0u8; 14];
    s.read_exact(&mut init)?;
    if init.get(..4) != Some(&[0xFF; 4][..]) {
        return Err(other("not an initialization request"));
    }
    s.write_all(&[4, 20, 0, 4, 1, 0, 0, 0])?;
    s.flush()?;
    let mut challenge: Vec<u8> = Vec::new();
    let data = ServerData {
        salt: vec![0x5A; 16],
        challenge: vec![0xC3; 48],
        iterations: (script.method == SCRAMPBKDF2SHA256).then_some(script.iterations),
    };
    let mut session_id = 0i64;
    let mut pending: HashMap<u64, Pending> = HashMap::new();
    let mut large: HashMap<[u8; 8], (u8, Vec<u8>)> = HashMap::new();
    let mut next_id = 1u64;
    loop {
        let Ok(m) = proto::read(s, 1 << 26) else {
            return Ok(());
        };
        let packet = m.packet;
        let Head::Request { message_type, .. } = m.head else {
            return Ok(());
        };
        match message_type {
            message::AUTHENTICATE => {
                let p = m
                    .part(part::AUTHENTICATION)
                    .ok_or_else(|| other("no authentication part"))?;
                let f = proto::parse_fields(&p.data).map_err(other)?;
                let user = cesu::decode(f.first().copied().unwrap_or_default()).map_err(other)?;
                let mut offered = Vec::new();
                for pair in f.get(1..).unwrap_or_default().chunks(2) {
                    if let [method, c] = pair {
                        let method = String::from_utf8_lossy(method).to_string();
                        if method == script.method {
                            challenge = c.to_vec();
                        }
                        offered.push(method);
                    }
                }
                note(seen, |n| {
                    n.logins.push(user);
                    n.offered.push(offered.clone());
                });
                if !offered.iter().any(|o| o == script.method) {
                    error(s, 0, packet, 10, "28000", "authentication failed")?;
                    return Ok(());
                }
                let server = auth::server_data_fields(&data).map_err(other)?;
                let fields = proto::fields(&[script.method.as_bytes(), &server]).map_err(other)?;
                send(
                    s,
                    0,
                    packet,
                    reply(function::NIL),
                    &[Part::new(part::AUTHENTICATION, 1, fields)],
                )?;
            }
            message::CONNECT => {
                let p = m
                    .part(part::AUTHENTICATION)
                    .ok_or_else(|| other("no authentication part"))?;
                let f = proto::parse_fields(&p.data).map_err(other)?;
                let want = expected_proof(script, &data, &challenge)?;
                let ok = f.first().copied() == Some(script.user.as_bytes())
                    && f.get(1).copied() == Some(script.method.as_bytes())
                    && f.get(2).copied() == Some(want.as_slice());
                if let Some(o) = m.part(part::CONNECT_OPTIONS)
                    && let Ok(options) = proto::parse_options(&o.data, o.args)
                {
                    note(seen, |n| n.options = options);
                }
                note(seen, |n| n.auth.push(if ok { "ok" } else { "refused" }.into()));
                if !ok {
                    error(s, 0, packet, 10, "28000", "authentication failed")?;
                    return Ok(());
                }
                session_id = SESSION;
                let parts = match script.server_proof {
                    ServerProof::Missing => Vec::new(),
                    proof => {
                        let proof = match proof {
                            ServerProof::Wrong => vec![0x11; 32],
                            _ => own_proof(script, &data, &challenge)?,
                        };
                        let proof = proto::fields(&[&proof]).map_err(other)?;
                        let fields = proto::fields(&[script.method.as_bytes(), &proof]).map_err(other)?;
                        vec![Part::new(part::AUTHENTICATION, 1, fields)]
                    }
                };
                send(s, session_id, packet, reply(function::CONNECT), &parts)?;
            }
            message::EXECUTE_DIRECT => {
                let text = m
                    .part(part::COMMAND)
                    .map(|p| cesu::decode(&p.data).unwrap_or_default())
                    .unwrap_or_default();
                note(seen, |n| {
                    n.queries.push(text.clone());
                    n.sessions.push(m.session);
                });
                match (script.answer)(&text) {
                    Reply::Rows { columns, rows } => {
                        let id = next_id;
                        next_id += 1;
                        let meta = metadata_part(&columns);
                        for (c, t) in rows.iter().flat_map(|r| columns.iter().zip(r)) {
                            if let (
                                code::CLOB | code::NCLOB | code::BLOB | code::TEXT | code::BINTEXT,
                                Some(t),
                            ) = (c.code, t)
                            {
                                let (source, data) = large_bytes(c.code, t).map_err(other)?;
                                large.insert(locator(source, &data), (source, data));
                            }
                        }
                        pending.insert(id, (columns, rows.into()));
                        let first = block(&mut pending, id, script)?;
                        let parts = [
                            meta,
                            Part::new(part::RESULT_SET_ID, 1, id.to_le_bytes().to_vec()),
                            first,
                        ];
                        send(s, session_id, packet, reply(function::SELECT), &parts)?;
                    }
                    Reply::Error(code, state, text) => error(s, session_id, packet, code, &state, &text)?,
                    Reply::Raw(bytes) => {
                        s.write_all(&bytes)?;
                        s.flush()?;
                        return Ok(());
                    }
                }
            }
            message::FETCH_NEXT => {
                note(seen, |n| n.fetches += 1);
                let id = m
                    .part(part::RESULT_SET_ID)
                    .and_then(|p| <[u8; 8]>::try_from(p.data.as_slice()).ok())
                    .map(u64::from_le_bytes)
                    .unwrap_or(0);
                if pending.contains_key(&id) {
                    let p = block(&mut pending, id, script)?;
                    send(s, session_id, packet, reply(function::FETCH), &[p])?;
                } else {
                    error(
                        s,
                        session_id,
                        packet,
                        600,
                        "HY000",
                        "failed routed execution: no result set",
                    )?;
                }
            }
            message::READ_LOB => {
                note(seen, |n| n.pieces += 1);
                let p = m
                    .part(part::READ_LOB_REQUEST)
                    .ok_or_else(|| other("no request of a large object"))?;
                let mut r = proto::Rd::new(&p.data);
                let (id, at) = (r.array().map_err(other)?, r.i64().map_err(other)?);
                let asked = r.i32().map_err(other)?;
                let (source, data) = large.get(&id).ok_or_else(|| other("no such large object"))?;
                let (at, n) = (
                    usize::try_from(at).map_err(other)?,
                    usize::try_from(asked).map_err(other)?,
                );
                // (a server may send less than it is asked)
                let b = piece(*source, data, at, n.min(script.piece));
                let last = piece(*source, data, at + script.piece.min(n), 1).is_empty();
                let mut out = id.to_vec();
                out.push(if last { 0x06 } else { 0x02 });
                out.extend_from_slice(&i32::try_from(b.len()).map_err(other)?.to_le_bytes());
                out.extend_from_slice(&[0; 3]);
                out.extend(b);
                send(
                    s,
                    session_id,
                    packet,
                    reply(function::READ_LOB),
                    &[Part::new(part::READ_LOB_REPLY, 1, out)],
                )?;
            }
            message::CLOSE_RESULT_SET => {
                note(seen, |n| n.closes += 1);
                if let Some(id) = m
                    .part(part::RESULT_SET_ID)
                    .and_then(|p| <[u8; 8]>::try_from(p.data.as_slice()).ok())
                {
                    pending.remove(&u64::from_le_bytes(id));
                }
                send(s, session_id, packet, reply(function::CLOSE_CURSOR), &[])?;
            }
            message::DISCONNECT => {
                send(s, session_id, packet, reply(function::DISCONNECT), &[])?;
                return Ok(());
            }
            t => error(
                s,
                session_id,
                packet,
                7,
                "HY000",
                &format!("feature not supported: message type {t}"),
            )?,
        }
    }
}

//! A scripted Oracle Database on 127.0.0.1 for tests (feature `fake-server`): with TLS (a test
//! certificate for `localhost` and `127.0.0.1`, signed by [`CA_PEM`]) or plain TCP, it answers the
//! connect packet (refusing an unknown service, or redirecting once to itself, as its script
//! says), the protocol and data-types messages, the two O5LOGON phases with the verifier of its
//! script (checking the password, refusing a wrong one with ORA-01017, and proving the session key
//! right or wrong), then runs each execute call through its script: the column descriptions and
//! the rows in blocks of the script's size, more on each fetch call, with bit vectors for values
//! repeated from the previous row when the script asks; an error comes as an error message, or
//! after a break marker. Everything is written by hand from docs/formats/oracle.md; no real Oracle
//! server is involved.
//!
//! Role: serve connector (test)

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use bicraft_locale::calendar;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::auth::{self, Verifier};
use crate::proto::{self, Rd, Ttc, Wr, ccap, exec, func, msg, packet};
use crate::types::{CS_IMPLICIT, CS_NCHAR, ora};

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// The SDU the fake server agrees to.
const SDU: usize = 8192;

/// A column of a fake answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    pub ora: u8,
    pub csfrm: u8,
    pub precision: i8,
    pub scale: i8,
    /// 0: every value is null and none is sent.
    pub buffer_size: u32,
}

impl Col {
    /// A column of Oracle type `ora`.
    pub fn new(name: &str, ora: u8) -> Self {
        let text = matches!(ora, ora::VARCHAR | ora::CHAR | ora::LONG | ora::CLOB);
        Self {
            name: name.into(),
            ora,
            csfrm: if text { CS_IMPLICIT } else { 0 },
            precision: 0,
            scale: 0,
            buffer_size: 4000,
        }
    }

    /// An `NVARCHAR2` column (the national character set).
    pub fn national(name: &str) -> Self {
        Self {
            csfrm: CS_NCHAR,
            ..Self::new(name, ora::VARCHAR)
        }
    }

    /// An `NCLOB` column.
    pub fn national_large(name: &str) -> Self {
        Self {
            csfrm: CS_NCHAR,
            ..Self::new(name, ora::CLOB)
        }
    }

    /// A column of `SELECT NULL`: no value is ever sent.
    pub fn always_null(name: &str) -> Self {
        Self {
            buffer_size: 0,
            ..Self::new(name, ora::VARCHAR)
        }
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of values in text form (`None`: NULL): numbers as decimal digits, dates
    /// and timestamps `yyyy-mm-dd hh:mm:ss[.fffffffff]` (with ` +hh:mm` for a time zone),
    /// booleans `true`/`false`, binary values as hexadecimal digits.
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// A server error: its number and message (`ORA-…: …`).
    Error(u32, String),
    /// These bytes, sent as they are in a data packet in place of the answer (hostile servers);
    /// the server then closes the connection.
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

    pub fn error(number: u32, message: &str) -> Self {
        Reply::Error(number, message.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server sends as its proof of the session key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerProof {
    Right,
    /// Bytes that are not the proof (a server that does not know the password).
    Wrong,
}

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    /// The password verifier ([`auth::VERIFIER_12C`] or [`auth::VERIFIER_11G_1`]).
    pub verifier: u32,
    /// The TTC field version it announces (13: 19c; 24: 23ai).
    pub field_version: u8,
    /// TLS from the first byte, else plain TCP.
    pub tls: bool,
    /// The service it serves (`None`: any).
    pub service: Option<String>,
    /// Redirect each first connect packet to itself.
    pub redirect: bool,
    /// Rows per answer: more come with each fetch call.
    pub block: usize,
    /// Send a bit vector for values the same as the previous row's.
    pub dedupe: bool,
    /// Send errors after a break marker.
    pub marker_errors: bool,
    /// Its national character set (2000: AL16UTF16; 873: AL32UTF8).
    pub ncharset: u16,
    pub server_proof: ServerProof,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            verifier: auth::VERIFIER_12C,
            field_version: ccap::FIELD_VERSION_19_1_EXT_1,
            tls: false,
            service: None,
            redirect: false,
            block: 32,
            dedupe: false,
            marker_errors: false,
            ncharset: proto::CHARSET_AL16UTF16,
            server_proof: ServerProof::Right,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The services of the connect packets.
    pub services: Vec<String>,
    /// The statements run, in order.
    pub queries: Vec<String>,
    /// The users of the sign-ins.
    pub logins: Vec<String>,
    /// How each sign-in ended: `ok` or `refused`.
    pub auth: Vec<String>,
    /// The field version each data-types message announced.
    pub field_versions: Vec<u8>,
    /// Fetch calls, and the cursors the client closed.
    pub fetches: usize,
    pub closed: Vec<u32>,
    /// Reset markers the client sent.
    pub resets: usize,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `Oracle.Database` for it: `127.0.0.1:<port>/FAKEPDB` (with `tcps://` when
    /// it speaks TLS).
    pub fn server(&self, tls: bool) -> String {
        let scheme = if tls { "tcps://" } else { "" };
        format!("{scheme}127.0.0.1:{}/FAKEPDB", self.port)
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
    let port = stream.local_addr()?.port();
    if script.tls {
        let conn = ServerConnection::new(tls).map_err(other)?;
        let mut s = StreamOwned::new(conn, stream);
        Session::new(&mut s, script, seen, port).run()
    } else {
        let mut s = stream;
        Session::new(&mut s, script, seen, port).run()
    }
}

/// An open cursor: its columns, its rows and the next row to send.
type Cursor = (Vec<Col>, Vec<Vec<Option<String>>>, usize);

/// A date-time text's parts: year, month, day, hour, minute, second, nanosecond, and its offset in
/// minutes.
type Stamp = (i64, i64, i64, i64, i64, i64, u32, Option<i64>);

struct Session<'a, S: Read + Write> {
    io: &'a mut S,
    script: &'a Script,
    seen: &'a Mutex<Seen>,
    port: u16,
    fv: u8,
    /// The sign-in's state: the server's half, the hash and the salt.
    auth: Option<(Vec<u8>, Vec<u8>, Vec<u8>)>,
    csk_salt: Vec<u8>,
    cursors: HashMap<u32, Cursor>,
    next_cursor: u32,
}

fn read_packet<R: Read>(r: &mut R, large: bool) -> io::Result<(u8, u8, Vec<u8>)> {
    let mut h = [0u8; 8];
    r.read_exact(&mut h)?;
    let len = proto::packet_len(&h, large, 1 << 24).map_err(other)?;
    let mut body = vec![0u8; len - 8];
    r.read_exact(&mut body)?;
    Ok((h[4], h[5], body))
}

/// `(year, month, day, hour, minute, second, nanosecond, offset minutes)` of a date-time text.
fn parse_stamp(t: &str) -> Result<Stamp, String> {
    let mut parts = t.split(' ');
    let date = parts.next().ok_or("no date")?;
    let time = parts.next().unwrap_or("00:00:00");
    let zone = parts.next();
    let n = |x: &str| x.parse::<i64>().map_err(|e| format!("`{t}`: {e}"));
    let d: Vec<&str> = date.splitn(3, '-').collect();
    let (main, frac) = time.split_once('.').unwrap_or((time, "0"));
    let tm: Vec<&str> = main.splitn(3, ':').collect();
    let (Some(y), Some(mo), Some(da), Some(h), Some(mi), Some(s)) =
        (d.first(), d.get(1), d.get(2), tm.first(), tm.get(1), tm.get(2))
    else {
        return Err(format!("`{t}` is not a date-time"));
    };
    let ns: u32 = format!("{frac:0<9}")
        .get(..9)
        .ok_or("bad fraction")?
        .parse()
        .map_err(|e| format!("`{t}`: {e}"))?;
    let offset = match zone {
        None => None,
        Some(z) => {
            let (sign, rest) = match z.strip_prefix('-') {
                Some(r) => (-1, r),
                None => (1, z.trim_start_matches('+')),
            };
            let (hh, mm) = rest.split_once(':').ok_or("bad offset")?;
            Some(sign * (n(hh)? * 60 + n(mm)?))
        }
    };
    Ok((n(y)?, n(mo)?, n(da)?, n(h)?, n(mi)?, n(s)?, ns, offset))
}

/// The bytes of an Oracle `DATE` (`fraction` false) or `TIMESTAMP`, with the time zone bytes
/// when the text has an offset (the date-time then in UTC).
pub fn encode_stamp(t: &str, fraction: bool) -> Result<Vec<u8>, String> {
    let (y, mo, d, h, mi, s, ns, offset) = parse_stamp(t)?;
    let (mut y, mut mo, mut d, mut h, mut mi) = (y, mo, d, h, mi);
    if let Some(o) = offset {
        let total = calendar::days_from_civil(y, mo, d) * 1440 + h * 60 + mi - o;
        let (yy, mm, dd) = calendar::civil_from_days(total.div_euclid(1440));
        let m = total.rem_euclid(1440);
        (y, mo, d, h, mi) = (yy, mm, dd, m / 60, m % 60);
    }
    let b = |v: i64| u8::try_from(v).map_err(|e| e.to_string());
    let mut out = vec![
        b(y / 100 + 100)?,
        b(y % 100 + 100)?,
        b(mo)?,
        b(d)?,
        b(h + 1)?,
        b(mi + 1)?,
        b(s + 1)?,
    ];
    if fraction || offset.is_some() {
        out.extend_from_slice(&ns.to_be_bytes());
    }
    if let Some(o) = offset {
        out.push(b(o.div_euclid(60) + 20)?);
        out.push(b(o.rem_euclid(60) + 60)?);
    }
    Ok(out)
}

/// The bytes of an Oracle `NUMBER` of a decimal text.
pub fn encode_number(t: &str) -> Result<Vec<u8>, String> {
    let (negative, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    if !int.chars().chain(frac.chars()).all(|c| c.is_ascii_digit()) {
        return Err(format!("`{t}` is not a number"));
    }
    let int = int.trim_start_matches('0');
    let frac = frac.trim_end_matches('0');
    if int.is_empty() && frac.is_empty() {
        return Ok(vec![0x80]);
    }
    let int = if int.len() % 2 == 1 {
        format!("0{int}")
    } else {
        int.to_string()
    };
    let frac = if frac.len() % 2 == 1 {
        format!("{frac}0")
    } else {
        frac.to_string()
    };
    let digits = format!("{int}{frac}");
    let mut pairs: Vec<u8> = digits
        .as_bytes()
        .chunks(2)
        .map(|p| {
            (p.first().copied().unwrap_or(b'0') - b'0') * 10 + (p.get(1).copied().unwrap_or(b'0') - b'0')
        })
        .collect();
    let mut exponent = i32::try_from(int.len() / 2).map_err(|e| e.to_string())? - 1;
    while pairs.first() == Some(&0) {
        pairs.remove(0);
        exponent -= 1;
    }
    while pairs.last() == Some(&0) {
        pairs.pop();
    }
    if pairs.len() > 20 {
        return Err(format!("`{t}` has more than 40 digits"));
    }
    let first = u8::try_from(exponent + 193).map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(pairs.len() + 2);
    if negative {
        out.push(!first);
        out.extend(pairs.iter().map(|p| 101 - p));
        if pairs.len() < 20 {
            out.push(102);
        }
    } else {
        out.push(first);
        out.extend(pairs.iter().map(|p| p + 1));
    }
    Ok(out)
}

fn float_bytes(mut b: Vec<u8>, negative: bool) -> Vec<u8> {
    if negative {
        b.iter_mut().for_each(|x| *x = !*x);
    } else if let Some(f) = b.first_mut() {
        *f |= 0x80;
    }
    b
}

fn unhex(t: &str) -> Result<Vec<u8>, String> {
    (0..t.len())
        .step_by(2)
        .map(|i| {
            t.get(i..i + 2)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| format!("`{t}` is not hexadecimal"))
        })
        .collect()
}

/// The wire bytes of one value of `col` from its text.
pub fn encode_value(col: &Col, t: &str, ncharset: u16) -> Result<Vec<u8>, String> {
    Ok(match col.ora {
        ora::NUMBER | ora::BINARY_INTEGER => encode_number(t)?,
        ora::BINARY_DOUBLE => {
            let x: f64 = t.parse().map_err(|e| format!("`{t}`: {e}"))?;
            float_bytes(x.to_be_bytes().to_vec(), x.is_sign_negative())
        }
        ora::BINARY_FLOAT => {
            let x: f32 = t.parse().map_err(|e| format!("`{t}`: {e}"))?;
            float_bytes(x.to_be_bytes().to_vec(), x.is_sign_negative())
        }
        ora::DATE => encode_stamp(t, false)?,
        ora::TIMESTAMP | ora::TIMESTAMP_LTZ | ora::TIMESTAMP_TZ => encode_stamp(t, true)?,
        ora::RAW | ora::LONG_RAW => unhex(t)?,
        ora::BOOLEAN => {
            if t == "true" {
                vec![1, 1]
            } else {
                vec![0]
            }
        }
        _ if col.csfrm == CS_NCHAR && ncharset == proto::CHARSET_AL16UTF16 => {
            t.encode_utf16().flat_map(u16::to_be_bytes).collect()
        }
        _ => t.as_bytes().to_vec(),
    })
}

/// An error message (number 0 at the end of rows that go on, 1403 at their end).
pub fn error_message(w: &mut Wr, fv: u8, number: u32, cursor: u32, message: &str) {
    w.u8(msg::ERROR)
        .ub4(0)
        .ub2(0)
        .ub4(0)
        .ub2(0)
        .ub2(0)
        .ub2(0)
        .ub2(u16::try_from(cursor).unwrap_or(0))
        .ub2(0);
    w.raw(&[0; 6]);
    w.ub4(0).ub2(0).u8(0).ub4(0).ub2(0);
    w.ub4(0).raw(&[0, 0]).ub2(0).ub4(0).ub4(0);
    w.ub2(0).ub4(0).ub2(0);
    w.ub4(number).ub8(0);
    if fv >= ccap::FIELD_VERSION_20_1 {
        w.ub4(0).ub4(0);
    }
    if number != 0 {
        w.bytes(message.as_bytes());
    }
}

/// A describe message of `columns`.
pub fn describe_message(w: &mut Wr, fv: u8, columns: &[Col]) {
    w.u8(msg::DESCRIBE_INFO).u8(0).ub4(8000);
    w.ub4(u32::try_from(columns.len()).unwrap_or(0));
    if !columns.is_empty() {
        w.u8(0);
    }
    for (i, c) in columns.iter().enumerate() {
        w.u8(c.ora)
            .u8(0)
            .u8(c.precision as u8)
            .u8(c.scale as u8)
            .ub4(c.buffer_size)
            .ub4(0)
            .ub8(0)
            .ub4(0)
            .ub2(0)
            .ub2(if c.csfrm == CS_NCHAR { 2000 } else { 873 })
            .u8(c.csfrm)
            .ub4(c.buffer_size);
        if fv >= ccap::FIELD_VERSION_12_2 {
            w.ub4(0);
        }
        w.u8(1).u8(0).bytes_with_two_lengths(Some(c.name.as_bytes()));
        w.ub4(0).ub4(0).ub2(u16::try_from(i + 1).unwrap_or(0)).ub4(0);
        if fv >= ccap::FIELD_VERSION_23_1 {
            w.ub4(0).ub4(0);
        }
        if fv >= ccap::FIELD_VERSION_23_1_EXT_3 {
            w.ub4(0);
        }
        if fv >= ccap::FIELD_VERSION_23_4 {
            w.ub4(0).u8(0).u8(0);
        }
    }
    w.ub4(0).ub4(0).ub4(0).ub4(0).ub4(0).ub4(0);
}

/// Session data of the first sign-in phase: key, value and flags (the verifier type for
/// `AUTH_VFR_DATA`).
fn parameters(w: &mut Wr, pairs: &[(&str, String, u32)]) {
    w.u8(msg::PARAMETER).ub2(u16::try_from(pairs.len()).unwrap_or(0));
    for (k, v, f) in pairs {
        w.bytes_with_two_lengths(Some(k.as_bytes()));
        w.bytes_with_two_lengths(Some(v.as_bytes()));
        w.ub4(*f);
    }
}

fn status(w: &mut Wr) {
    w.u8(msg::STATUS).ub4(0).ub2(0);
}

impl<'a, S: Read + Write> Session<'a, S> {
    fn new(io: &'a mut S, script: &'a Script, seen: &'a Mutex<Seen>, port: u16) -> Self {
        Self {
            io,
            script,
            seen,
            port,
            fv: script.field_version,
            auth: None,
            csk_salt: Vec::new(),
            cursors: HashMap::new(),
            next_cursor: 1,
        }
    }

    fn send(&mut self, ptype: u8, flags: u8, body: &[u8], large: bool) -> io::Result<()> {
        let p = proto::packet(ptype, flags, body, large).map_err(other)?;
        self.io.write_all(&p)?;
        self.io.flush()
    }

    /// Sends a TTC answer in data packets of the agreed size.
    fn answer(&mut self, payload: &[u8]) -> io::Result<()> {
        for chunk in payload.chunks(SDU - 10) {
            let mut body = vec![0u8, 0];
            body.extend_from_slice(chunk);
            self.send(packet::DATA, 0, &body, true)?;
        }
        Ok(())
    }

    fn run(mut self) -> io::Result<()> {
        if !self.connect()? {
            return Ok(());
        }
        loop {
            // a request: data packets until one that is not full
            let mut req = Vec::new();
            loop {
                let (ptype, _, body) = match read_packet(self.io, true) {
                    Ok(p) => p,
                    Err(_) => return Ok(()),
                };
                match ptype {
                    packet::DATA => {
                        req.extend_from_slice(body.get(2..).unwrap_or_default());
                        if body.len() + 8 < SDU {
                            break;
                        }
                    }
                    packet::MARKER => note(self.seen, |s| s.resets += 1),
                    _ => return Ok(()),
                }
            }
            if !self.request(&req)? {
                return Ok(());
            }
        }
    }

    /// The connect packet: false when the connection ends (refused or redirected).
    fn connect(&mut self) -> io::Result<bool> {
        let (ptype, flags, body) = read_packet(self.io, false)?;
        if ptype != packet::CONNECT {
            return Ok(false);
        }
        let len = usize::from(u16::from_be_bytes([
            body.get(16).copied().unwrap_or(0),
            body.get(17).copied().unwrap_or(0),
        ]));
        let data = if len <= proto::MAX_CONNECT_DATA {
            body.get(66..66 + len).unwrap_or_default().to_vec()
        } else {
            let (_, _, d) = read_packet(self.io, false)?;
            d.get(2..).unwrap_or_default().to_vec()
        };
        let data = String::from_utf8_lossy(&data).into_owned();
        let service = data
            .split("(SERVICE_NAME=")
            .nth(1)
            .and_then(|r| r.split(')').next())
            .unwrap_or_default()
            .to_string();
        note(self.seen, |s| s.services.push(service.clone()));
        if let Some(want) = &self.script.service
            && !want.eq_ignore_ascii_case(&service)
        {
            let text = b"(DESCRIPTION=(TMP=)(VSNNUM=0)(ERR=12514)(ERROR_STACK=(ERROR=(CODE=12514)(EMFI=4))))";
            let mut b = vec![0u8, 0];
            b.extend_from_slice(&u16::try_from(text.len()).unwrap_or(0).to_be_bytes());
            b.extend_from_slice(text);
            self.send(packet::REFUSE, 0, &b, false)?;
            return Ok(false);
        }
        if self.script.redirect && flags & packet::FLAG_REDIRECT == 0 {
            let target = format!(
                "(ADDRESS=(PROTOCOL=tcp)(HOST=127.0.0.1)(PORT={}))\0{data}",
                self.port
            );
            let mut b = Vec::new();
            b.extend_from_slice(&u16::try_from(target.len()).unwrap_or(0).to_be_bytes());
            b.extend_from_slice(target.as_bytes());
            self.send(packet::REDIRECT, 0, &b, false)?;
            return Ok(false);
        }
        let mut a = Wr::new();
        a.u16be(proto::VERSION_DESIRED)
            .u16be(0)
            .raw(&[0; 10])
            .u8(0)
            .raw(&[0; 9]);
        a.u32be(u32::try_from(SDU).unwrap_or(0)).raw(&[0; 8]);
        self.send(packet::ACCEPT, 0, &a.0, false)?;
        Ok(true)
    }

    /// One request; false when the connection ends.
    fn request(&mut self, req: &[u8]) -> io::Result<bool> {
        let mut r = Rd::new(req);
        let bad = |_| other("a malformed request");
        match r.u8().map_err(bad)? {
            msg::PROTOCOL => {
                let mut fdo = vec![0u8; 11];
                fdo[9] = (self.script.ncharset >> 8) as u8;
                fdo[10] = (self.script.ncharset & 0xff) as u8;
                let mut caps = proto::compile_caps(self.script.field_version);
                caps.truncate(ccap::MAX);
                let mut w = Wr::new();
                w.u8(msg::PROTOCOL)
                    .u8(6)
                    .u8(0)
                    .raw(b"Fake Oracle\0")
                    .u16le(873)
                    .u8(0)
                    .u16le(0);
                w.u16be(11).raw(&fdo).bytes(&caps).bytes(&proto::runtime_caps());
                self.answer(&w.0)?;
            }
            msg::DATA_TYPES => {
                r.skip(5).map_err(bad)?;
                let caps = r.bytes(1024).map_err(bad)?.unwrap_or_default();
                let fv = caps.get(ccap::FIELD_VERSION).copied().unwrap_or(0);
                note(self.seen, |s| s.field_versions.push(fv));
                self.fv = fv;
                let mut w = Wr::new();
                w.u8(msg::DATA_TYPES).u16be(2).u16be(0).u16be(0);
                self.answer(&w.0)?;
            }
            msg::PIGGYBACK | msg::FUNCTION => {
                let mut kind = req.first().copied().unwrap_or(0);
                let mut r = Rd::new(req);
                loop {
                    r.u8().map_err(bad)?;
                    let code = r.u8().map_err(bad)?;
                    r.u8().map_err(bad)?;
                    if self.fv >= ccap::FIELD_VERSION_23_1_EXT_1 {
                        r.ub8().map_err(bad)?;
                    }
                    if kind == msg::FUNCTION {
                        return self.function(code, &mut r);
                    }
                    // closing cursors
                    r.u8().map_err(bad)?;
                    let n = r.ub4().map_err(bad)?;
                    for _ in 0..n {
                        let id = r.ub4().map_err(bad)?;
                        self.cursors.remove(&id);
                        note(self.seen, |s| s.closed.push(id));
                    }
                    let mut peek = r.clone();
                    kind = peek.u8().map_err(bad)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn pairs(r: &mut Rd<'_>, n: u32) -> io::Result<HashMap<String, String>> {
        let bad = |_| other("malformed pairs");
        let mut out = HashMap::new();
        for _ in 0..n {
            let k = r.str_with_length(1 << 16).map_err(bad)?.unwrap_or_default();
            let v = r.str_with_length(1 << 16).map_err(bad)?.unwrap_or_default();
            r.ub4().map_err(bad)?;
            out.insert(k, v);
        }
        Ok(out)
    }

    fn function(&mut self, code: u8, r: &mut Rd<'_>) -> io::Result<bool> {
        let bad = |_| other("a malformed call");
        match code {
            func::AUTH_PHASE_ONE | func::AUTH_PHASE_TWO => {
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                let n = r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.u8().map_err(bad)?;
                let user = r.bytes(1024).map_err(bad)?.unwrap_or_default();
                let user = String::from_utf8_lossy(&user).into_owned();
                let pairs = Self::pairs(r, n)?;
                if code == func::AUTH_PHASE_ONE {
                    note(self.seen, |s| s.logins.push(user));
                    self.phase_one()?;
                } else {
                    self.phase_two(&user, &pairs)?;
                }
            }
            func::EXECUTE => {
                let options = r.ub4().map_err(bad)?;
                let cursor = r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                let rows = r.ub4().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.skip(6).map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.skip(3).map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                r.ub4().map_err(bad)?;
                r.u8().map_err(bad)?;
                if self.fv >= ccap::FIELD_VERSION_12_2 {
                    r.u8().map_err(bad)?;
                    r.ub4().map_err(bad)?;
                    r.u8().map_err(bad)?;
                    r.ub4().map_err(bad)?;
                    r.u8().map_err(bad)?;
                    if self.fv >= ccap::FIELD_VERSION_12_2_EXT1 {
                        r.u8().map_err(bad)?;
                        r.ub4().map_err(bad)?;
                    }
                }
                if options & exec::DEFINE != 0 {
                    return self.define(cursor, r);
                }
                let sql = r.bytes(1 << 24).map_err(bad)?.unwrap_or_default();
                for _ in 0..13 {
                    r.ub4().map_err(bad)?;
                }
                let sql = String::from_utf8_lossy(&sql).into_owned();
                note(self.seen, |s| s.queries.push(sql.clone()));
                let reply = (self.script.answer)(&sql);
                return self.execute(reply, rows);
            }
            func::FETCH => {
                let cursor = r.ub4().map_err(bad)?;
                let rows = r.ub4().map_err(bad)?;
                note(self.seen, |s| s.fetches += 1);
                let mut w = Wr::new();
                self.rows(&mut w, cursor, rows)?;
                self.answer(&w.0)?;
            }
            func::LOGOFF => {
                let mut w = Wr::new();
                status(&mut w);
                self.answer(&w.0)?;
                return Ok(false);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn verifier(&self) -> io::Result<Verifier> {
        Verifier::of(self.script.verifier).map_err(other)
    }

    fn phase_one(&mut self) -> io::Result<()> {
        // a verifier type the client does not know still gets a 12c challenge, under its number
        let v = self.verifier().unwrap_or(Verifier::V12c);
        let salt = auth::random(16).map_err(other)?;
        let (hash, _) =
            auth::password_hash(v, self.script.password.as_bytes(), &salt, 4096).map_err(other)?;
        let half = auth::random(if v == Verifier::V12c { 32 } else { 48 }).map_err(other)?;
        let sesskey = auth::hex(&auth::encrypt_blocks(&hash, &half).map_err(other)?);
        self.csk_salt = auth::random(16).map_err(other)?;
        let mut pairs = vec![
            ("AUTH_SESSKEY", sesskey, 1),
            ("AUTH_VFR_DATA", auth::hex(&salt), self.script.verifier),
        ];
        if v == Verifier::V12c {
            pairs.push(("AUTH_PBKDF2_CSK_SALT", auth::hex(&self.csk_salt), 0));
            pairs.push(("AUTH_PBKDF2_VGEN_COUNT", "4096".into(), 0));
            pairs.push(("AUTH_PBKDF2_SDER_COUNT", "3".into(), 0));
        }
        self.auth = Some((half, hash, salt));
        let mut w = Wr::new();
        parameters(&mut w, &pairs);
        status(&mut w);
        self.answer(&w.0)
    }

    fn phase_two(&mut self, user: &str, pairs: &HashMap<String, String>) -> io::Result<()> {
        let v = self.verifier()?;
        let Some((half, hash, _)) = self.auth.take() else {
            return Err(other("a second phase without the first"));
        };
        let client = pairs
            .get("AUTH_SESSKEY")
            .ok_or_else(|| other("no AUTH_SESSKEY"))?;
        let b = auth::decrypt(&hash, &auth::unhex(client).map_err(other)?).map_err(other)?;
        let key = auth::session_key(v, &half, &b, Some(&self.csk_salt), 3).map_err(other)?;
        let password = pairs
            .get("AUTH_PASSWORD")
            .and_then(|p| auth::decrypt_password(&key, p).ok())
            .unwrap_or_default();
        let ok = user == self.script.user && password == self.script.password.as_bytes();
        note(self.seen, |s| {
            s.auth.push(if ok { "ok" } else { "refused" }.into())
        });
        let mut w = Wr::new();
        if !ok {
            error_message(
                &mut w,
                self.fv,
                1017,
                0,
                "ORA-01017: invalid credential or not authorized; logon denied",
            );
            return self.answer(&w.0);
        }
        let proof = match self.script.server_proof {
            ServerProof::Right => {
                let mut p = auth::random(16).map_err(other)?;
                p.extend_from_slice(auth::SERVER_TO_CLIENT);
                auth::hex(&auth::encrypt(&key, &p).map_err(other)?)
            }
            ServerProof::Wrong => auth::hex(&auth::random(48).map_err(other)?),
        };
        parameters(
            &mut w,
            &[
                ("AUTH_SVR_RESPONSE", proof, 0),
                ("AUTH_SESSION_ID", "1".into(), 0),
            ],
        );
        status(&mut w);
        self.answer(&w.0)
    }

    /// The types an open cursor's columns are to be sent in: a large object as a long value only.
    fn define(&mut self, cursor: u32, r: &mut Rd<'_>) -> io::Result<bool> {
        let bad = |_| other("a definition cut short");
        for _ in 0..13 {
            r.ub4().map_err(bad)?;
        }
        let (columns, ..) = self
            .cursors
            .get_mut(&cursor)
            .ok_or_else(|| other("a definition of no cursor"))?;
        for c in columns.iter_mut() {
            let ora = r.u8().map_err(bad)?;
            r.skip(3).map_err(bad)?;
            for _ in 0..2 {
                r.ub4().map_err(bad)?;
            }
            r.ub8().map_err(bad)?;
            r.ub4().map_err(bad)?;
            r.ub2().map_err(bad)?;
            let charset = r.ub2().map_err(bad)?;
            let csfrm = r.u8().map_err(bad)?;
            r.ub4().map_err(bad)?;
            if self.fv >= ccap::FIELD_VERSION_12_2 {
                r.ub4().map_err(bad)?;
            }
            let long = match c.ora {
                ora::CLOB => ora::LONG,
                ora::BLOB => ora::LONG_RAW,
                o => o,
            };
            if ora != long || csfrm != c.csfrm || (charset == 0) != (csfrm == 0) {
                return Err(other(format!("the column {} defined as {ora}", c.name)));
            }
            c.ora = ora;
        }
        let mut w = Wr::new();
        error_message(&mut w, self.fv, 0, cursor, "");
        self.answer(&w.0)?;
        Ok(true)
    }

    fn execute(&mut self, reply: Reply, rows: u32) -> io::Result<bool> {
        match reply {
            Reply::Rows { columns, rows: all } => {
                let id = self.next_cursor;
                self.next_cursor += 1;
                let mut w = Wr::new();
                describe_message(&mut w, self.fv, &columns);
                self.cursors.insert(id, (columns, all, 0));
                self.rows(&mut w, id, rows)?;
                self.answer(&w.0)?;
            }
            Reply::Error(number, message) => {
                let mut w = Wr::new();
                error_message(&mut w, self.fv, number, 0, &message);
                if self.script.marker_errors {
                    self.send(packet::MARKER, 0, &[1, 0, packet::MARKER_BREAK], true)?;
                    loop {
                        let (ptype, _, body) = read_packet(self.io, true)?;
                        if ptype == packet::MARKER && body.get(2) == Some(&packet::MARKER_RESET) {
                            note(self.seen, |s| s.resets += 1);
                            break;
                        }
                    }
                    self.send(packet::MARKER, 0, &[1, 0, packet::MARKER_RESET], true)?;
                }
                self.answer(&w.0)?;
            }
            Reply::Raw(bytes) => {
                self.answer(&bytes)?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The next rows of `cursor`, then the error message saying whether more come.
    fn rows(&mut self, w: &mut Wr, cursor: u32, count: u32) -> io::Result<()> {
        let (fv, ncharset, dedupe) = (self.fv, self.script.ncharset, self.script.dedupe);
        let block = self
            .script
            .block
            .min(usize::try_from(count).unwrap_or(usize::MAX))
            .max(1);
        let Some((columns, all, next)) = self.cursors.get_mut(&cursor) else {
            error_message(w, fv, 1001, 0, "ORA-01001: invalid cursor");
            return Ok(());
        };
        // (no row comes with a statement's answer while its large objects are not defined)
        let waits = !all.is_empty() && columns.iter().any(|c| matches!(c.ora, ora::CLOB | ora::BLOB));
        if waits {
            error_message(w, fv, 0, cursor, "");
            return Ok(());
        }
        let end = (*next + block).min(all.len());
        for i in *next..end {
            let row = all.get(i).cloned().unwrap_or_default();
            let prev = if i > *next { all.get(i - 1) } else { None };
            let mut sent = vec![true; columns.len()];
            if dedupe && let Some(p) = prev {
                for (j, s) in sent.iter_mut().enumerate() {
                    *s = row.get(j) != p.get(j);
                }
                let mut bits = vec![0u8; columns.len().div_ceil(8)];
                for (j, s) in sent.iter().enumerate() {
                    if *s {
                        bits[j / 8] |= 1 << (j % 8);
                    }
                }
                w.u8(msg::BIT_VECTOR)
                    .ub2(u16::try_from(sent.iter().filter(|s| **s).count()).unwrap_or(0))
                    .raw(&bits);
            }
            w.u8(msg::ROW_DATA);
            for (j, c) in columns.iter().enumerate() {
                if !sent.get(j).copied().unwrap_or(true) || c.buffer_size == 0 {
                    continue;
                }
                match row.get(j).cloned().flatten() {
                    None => {
                        w.u8(0);
                    }
                    Some(t) => {
                        let b = encode_value(c, &t, ncharset).map_err(other)?;
                        w.bytes(&b);
                    }
                }
                if matches!(c.ora, ora::LONG | ora::LONG_RAW) {
                    w.ub4(0).ub4(0);
                }
            }
        }
        *next = end;
        if end >= all.len() {
            error_message(w, fv, 1403, cursor, "ORA-01403: no data found");
        } else {
            error_message(w, fv, 0, cursor, "");
        }
        Ok(())
    }
}

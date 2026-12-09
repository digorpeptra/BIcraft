//! A scripted MySQL server on 127.0.0.1 for tests (feature `fake-server`): it sends a
//! protocol-10 handshake, accepts `SSLRequest` and runs the TLS handshake with a test certificate
//! for `localhost` and `127.0.0.1` (signed by [`CA_PEM`]), signs the user in with the method of
//! its script (`mysql_native_password`, `caching_sha2_password` by its fast or full path, or
//! `mysql_clear_password`; optionally after an authentication switch), checking the answer the
//! way a server does, from the stored hash only, then answers `COM_QUERY` with the text result
//! sets its script returns, written by hand from the protocol's packet formats. No real MySQL is
//! involved.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY, SHA256, digest};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::auth;
use crate::proto::{MAX_CHUNK, cap, put_lenenc};
use crate::types::{field, flag};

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

fn config() -> io::Result<Arc<ServerConfig>> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(CERT_PEM)
        .collect::<Result<_, _>>()
        .map_err(|e| other(format!("{e:?}")))?;
    let key = PrivateKeyDer::from_pem_slice(KEY_PEM).map_err(|e| other(format!("{e:?}")))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let c = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(other)?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(other)?;
    Ok(Arc::new(c))
}

/// Starts a server with `script` on an ephemeral port of 127.0.0.1.
pub fn start(script: Script) -> io::Result<FakeServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let tls = config()?;
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s2 = Arc::clone(&seen);
    let thread = std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (script, tls, seen) = (script.clone(), Arc::clone(&tls), Arc::clone(&s2));
            std::thread::spawn(move || {
                let _ = serve(stream, &script, tls, &seen);
            });
        }
    });
    Ok(FakeServer {
        port,
        seen,
        _thread: thread,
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

/// The packets of a whole text result set; its last packet carries `status`.
pub fn result_set(out: &mut Out, columns: &[Col], rows: &[Vec<Option<Vec<u8>>>], status: u16) {
    let mut count = Vec::new();
    put_lenenc(&mut count, columns.len() as u64);
    out.packet(&count);
    for c in columns {
        out.packet(&column_definition(c));
    }
    out.packet(&eof(2));
    for r in rows {
        out.packet(&text_row(r));
    }
    out.packet(&eof(status));
}

fn reply(out: &mut Out, r: &Reply, more: bool) {
    let status = if more { 2 | crate::proto::MORE_RESULTS } else { 2 };
    match r {
        Reply::Rows { columns, rows } => result_set(out, columns, rows, status),
        Reply::Ok => out.packet(&ok(status)),
        Reply::Error(code, state, m) => out.packet(&err(*code, state, m)),
        Reply::Raw(b) => out.bytes.extend_from_slice(b),
        Reply::Many(v) => {
            for (i, r) in v.iter().enumerate() {
                reply(out, r, more || i + 1 < v.len());
            }
        }
    }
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
    greeting(script.tls, plugin)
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
    v.extend_from_slice(&7u32.to_le_bytes());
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
    let (user, rest) = cstr(&resp[32..]);
    // the answer's length: one byte (a length-encoded integer below 251 is the same byte)
    let n = usize::from(*rest.first().unwrap_or(&0));
    let (answer, rest) = (
        rest.get(1..1 + n).unwrap_or_default().to_vec(),
        rest.get(1 + n..).unwrap_or_default(),
    );
    let (database, rest) = cstr(rest);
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
                answered += 1;
                let r = (script.answer)(&sql);
                reply(&mut out, &r, false);
                if matches!(r, Reply::Raw(_)) {
                    // a hostile answer ends the connection
                    return io.write_all(&out.bytes);
                }
            }
            Some(_) => out.packet(&err(1047, "08S01", "Unknown command")),
        }
        io.write_all(&out.bytes)?;
    }
}

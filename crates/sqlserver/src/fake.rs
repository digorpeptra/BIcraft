//! A scripted TDS server on 127.0.0.1 for tests (feature `fake-server`): it answers `PRELOGIN`,
//! runs the TLS handshake inside `PRELOGIN` packets with a test certificate for `localhost` and
//! `127.0.0.1` (signed by [`CA_PEM`]), checks `LOGIN7`'s login and password, then answers each
//! SQL batch with the token stream its script returns, written by hand from [MS-TDS] with the
//! builders of [`tok`]. No real SQL Server is involved.

use std::io::{self, Read};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::login::unscramble;
/// The `PRELOGIN` encryption values of [`Script::encryption`].
pub use crate::login::{ENCRYPT_NOT_SUP, ENCRYPT_OFF, ENCRYPT_ON, ENCRYPT_REQ};
use crate::packet::{self, ATTENTION, LOGIN7, PRELOGIN, REPLY, SQL_BATCH};
use crate::wire::utf16;

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const V1_PEM: &[u8] = include_bytes!("../testdata/self_signed_v1.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// The answer to a batch: a token stream (without `DONE`, added after it), or `None` for
/// "Invalid object name".
pub type Answer = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Accepts or refuses a Microsoft Entra access token.
pub type TokenCheck = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// The Windows logins the fake server accepts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowsLogin {
    /// The NTLM exchange checked by Windows' own SSPI on this machine (the signed-in user
    /// logging in to itself): Windows only.
    ThisMachine,
    /// An account (domain, user): the server sends an NTLM `CHALLENGE` of its own and accepts
    /// an `AUTHENTICATE` naming that account with an NTLMv2 response. The response itself is not
    /// checked (no password hash here).
    Account { domain: String, user: String },
}

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    /// Accept `FEDAUTH` logins whose token this accepts.
    pub token: Option<TokenCheck>,
    /// Accept Windows (SSPI) logins.
    pub windows: Option<WindowsLogin>,
    /// Close a connection after answering this many batches on it (liveness checks apart), as
    /// a server or a network device ending an idle connection.
    pub close_after: Option<usize>,
    /// Never answer a liveness check: the connection stays open and silent, as a server that
    /// stopped answering without closing it.
    pub silent_checks: bool,
    /// The `PRELOGIN` encryption answer (`ENCRYPT_ON` by default); `ENCRYPT_OFF`: a server that
    /// does not force encryption, answering what the client asks (all, the login only or no TLS).
    pub encryption: u8,
    /// Show a self-signed X.509 version 1 certificate, as a SQL Server given none.
    pub self_signed: bool,
    /// A statement that has this text in it is never answered, as one that takes hours.
    pub endless: Option<String>,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            token: None,
            windows: None,
            close_after: None,
            silent_checks: false,
            encryption: ENCRYPT_ON,
            self_signed: false,
            endless: None,
            answer,
        }
    }
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The SQL batches, in order.
    pub batches: Vec<String>,
    /// The logins tried: (login, database).
    pub logins: Vec<(String, String)>,
    /// How each login authenticated: `sql`, `token`, `windows <DOMAIN\user>`, or `refused`.
    pub auth: Vec<String>,
    /// The `FEDAUTHREQUIRED` echo bit of each token login.
    pub fedauth_echo: Vec<bool>,
    /// Liveness checks (`SELECT 1` batches) of a client about to reuse its idle connection.
    pub pings: usize,
    /// The batches cancelled by an attention.
    pub attentions: usize,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `Sql.Database` for it: `127.0.0.1,<port>`.
    pub fn server(&self) -> String {
        format!("127.0.0.1,{}", self.port)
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
    let cert = if script.self_signed { V1_PEM } else { CERT_PEM };
    let tls = bicraft_data::wire::fake::server_config(cert, KEY_PEM, true)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        seen: l.seen,
        _thread: l.thread,
    })
}

fn read_message<R: Read>(r: &mut R, types: &'static [u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    packet::Message::new(r, types, 64 << 20).read_to_end(&mut out)?;
    Ok(out)
}

/// The server's `PRELOGIN` answer, with `FEDAUTHREQUIRED` = 1 when it takes tokens.
fn prelogin_answer(encryption: u8, fedauth: bool) -> Vec<u8> {
    // VERSION (16.0.1000), ENCRYPTION, [FEDAUTHREQUIRED], then the terminator
    let options = if fedauth { 3u8 } else { 2 };
    let head = options * 5 + 1;
    let mut v = vec![0, 0, head, 0, 6, 1, 0, head + 6, 0, 1];
    if fedauth {
        v.extend_from_slice(&[crate::login::PL_FEDAUTHREQUIRED, 0, head + 7, 0, 1]);
    }
    v.push(0xFF);
    v.extend_from_slice(&[16, 0, 0x03, 0xE8, 0, 0]);
    v.push(encryption);
    if fedauth {
        v.push(1);
    }
    v
}

/// What a `LOGIN7` carries, as the fake server reads it ([MS-TDS] 2.2.6.4).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ParsedLogin {
    pub user: String,
    pub password: String,
    pub database: String,
    /// The first SSPI token (`fIntSecurity` set).
    pub sspi: Option<Vec<u8>>,
    /// The `FEDAUTH` feature: (options byte, token).
    pub fedauth: Option<(u8, String)>,
}

/// Reads a `LOGIN7` payload; `None` when it is malformed.
pub fn parse_login(login: &[u8]) -> Option<ParsedLogin> {
    let u16_at = |at: usize| -> Option<usize> {
        Some(usize::from(u16::from_le_bytes([
            *login.get(at)?,
            *login.get(at + 1)?,
        ])))
    };
    let u32_at = |at: usize| -> Option<usize> {
        let b = login.get(at..at + 4)?;
        usize::try_from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok()
    };
    let field = |at: usize, scrambled: bool| -> Option<String> {
        let (off, n) = (u16_at(at)?, u16_at(at + 2)?);
        let b = login.get(off..off + n * 2)?;
        Some(utf16(&if scrambled { unscramble(b) } else { b.to_vec() }))
    };
    let flags2 = *login.get(25)?;
    let flags3 = *login.get(27)?;
    let mut out = ParsedLogin {
        user: field(40, false)?,
        password: field(44, true)?,
        database: field(68, false)?,
        ..ParsedLogin::default()
    };
    if flags2 & crate::login::INT_SECURITY != 0 {
        let (off, short) = (u16_at(78)?, u16_at(80)?);
        let n = if short == 0xFFFF { u32_at(90)? } else { short };
        out.sspi = Some(login.get(off..off + n)?.to_vec());
    }
    if flags3 & crate::login::EXTENSION != 0 {
        let at = u16_at(56)?;
        let mut p = u32_at(at)?;
        for _ in 0..16 {
            let id = *login.get(p)?;
            if id == crate::login::FEATURE_TERMINATOR {
                break;
            }
            let len = u32_at(p + 1)?;
            let data = login.get(p + 5..p + 5 + len)?;
            if id == crate::login::FEATURE_FEDAUTH {
                let options = *data.first()?;
                let n = usize::try_from(u32::from_le_bytes(data.get(1..5)?.try_into().ok()?)).ok()?;
                out.fedauth = Some((options, utf16(data.get(5..5 + n)?)));
            }
            p += 5 + len;
        }
    }
    Some(out)
}

/// An NTLM `CHALLENGE` ([MS-NLMP] 2.2.1.2) of the fake server: the flags an NTLMv2 client asks
/// for, a fixed server challenge, the target name `FAKE` and target information with the server's DNS name.
fn ntlm_challenge() -> Vec<u8> {
    // UNICODE, NTLM, SEAL, ALWAYS_SIGN, EXTENDED_SESSIONSECURITY, TARGET_INFO, 128, KEY_EXCH
    let flags: u32 = 0x1 | 0x200 | 0x20 | 0x8000 | 0x8_0000 | 0x80_0000 | 0x2000_0000 | 0x4000_0000;
    let name: Vec<u8> = crate::wire::to_utf16("fake.example");
    let mut info = Vec::new();
    info.extend_from_slice(&3u16.to_le_bytes()); // MsvAvDnsComputerName
    info.extend_from_slice(&(name.len() as u16).to_le_bytes());
    info.extend_from_slice(&name);
    info.extend_from_slice(&[0, 0, 0, 0]); // MsvAvEOL
    let mut m = b"NTLMSSP\0".to_vec();
    m.extend_from_slice(&2u32.to_le_bytes());
    let target = crate::wire::to_utf16("FAKE");
    m.extend_from_slice(&(target.len() as u16).to_le_bytes());
    m.extend_from_slice(&(target.len() as u16).to_le_bytes());
    m.extend_from_slice(&48u32.to_le_bytes()); // the target name at 48, the target information after it
    m.extend_from_slice(&flags.to_le_bytes());
    m.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]); // server challenge
    m.extend_from_slice(&[0; 8]);
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&(48 + target.len() as u32).to_le_bytes());
    m.extend_from_slice(&target);
    m.extend_from_slice(&info);
    m
}

/// The (domain, user, NT response length) of an NTLM `AUTHENTICATE` ([MS-NLMP] 2.2.1.3).
fn ntlm_authenticate(m: &[u8]) -> Option<(String, String, usize)> {
    if m.get(..8)? != b"NTLMSSP\0" || m.get(8..12)? != [3, 0, 0, 0] {
        return None;
    }
    let field = |at: usize| -> Option<&[u8]> {
        let n = usize::from(u16::from_le_bytes([*m.get(at)?, *m.get(at + 1)?]));
        let off = usize::try_from(u32::from_le_bytes(m.get(at + 4..at + 8)?.try_into().ok()?)).ok()?;
        m.get(off..off + n)
    };
    Some((utf16(field(28)?), utf16(field(36)?), field(20)?.len()))
}

/// An `SSPI` token.
fn sspi_token(data: &[u8]) -> Vec<u8> {
    let mut t = vec![0xED];
    t.extend_from_slice(&(data.len() as u16).to_le_bytes());
    t.extend_from_slice(data);
    t
}

/// Runs the Windows login's NTLM exchange; the identity it proved, or `None`.
fn windows_login<S: io::Read + io::Write>(
    s: &mut S,
    how: &WindowsLogin,
    first: &[u8],
) -> io::Result<Option<String>> {
    match how {
        WindowsLogin::Account { domain, user } => {
            if first.get(..8) != Some(b"NTLMSSP\0") {
                return Ok(None);
            }
            packet::write_message(s, REPLY, &sspi_token(&ntlm_challenge()), 4096)?;
            let answer = read_message(s, &[crate::packet::SSPI_MESSAGE])?;
            Ok(ntlm_authenticate(&answer)
                .filter(|(d, u, nt)| {
                    d.eq_ignore_ascii_case(domain) && u.eq_ignore_ascii_case(user) && *nt > 24
                })
                .map(|(d, u, _)| format!("{d}\\{u}")))
        }
        #[cfg(windows)]
        WindowsLogin::ThisMachine => {
            use winauth::NextBytes;
            let mut server = winauth::windows::NtlmSspiBuilder::new().inbound().build()?;
            let Some(challenge) = server.next_bytes(Some(first))? else {
                return Ok(None);
            };
            packet::write_message(s, REPLY, &sspi_token(&challenge), 4096)?;
            let answer = read_message(s, &[crate::packet::SSPI_MESSAGE])?;
            match server.next_bytes(Some(&answer)) {
                Ok(_) => Ok(Some(server.client_identity()?)),
                Err(_) => Ok(None),
            }
        }
        #[cfg(not(windows))]
        WindowsLogin::ThisMachine => Ok(None),
    }
}

fn serve(mut tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    let hello = read_message(&mut tcp, &[PRELOGIN])?;
    // ENCRYPT_ON or ENCRYPT_REQ: every byte after `PRELOGIN` goes through TLS. ENCRYPT_OFF: a
    // server that does not force encryption answers what the client asked ([MS-TDS] 2.2.6.5):
    // ON (all through TLS), OFF (only `LOGIN7` through TLS) or NOT_SUP (nothing through TLS), as
    // Power BI Desktop's unencrypted retry asks (docs/formats/desktop-connectors.md).
    let asked = crate::login::prelogin_encryption(&hello).unwrap_or(ENCRYPT_ON);
    let answer = match script.encryption {
        ENCRYPT_OFF => match asked {
            ENCRYPT_ON | ENCRYPT_REQ => ENCRYPT_ON,
            ENCRYPT_NOT_SUP => ENCRYPT_NOT_SUP,
            _ => ENCRYPT_OFF,
        },
        other => other,
    };
    packet::write_message(
        &mut tcp,
        REPLY,
        &prelogin_answer(answer, script.token.is_some()),
        4096,
    )?;
    if answer == ENCRYPT_NOT_SUP && script.encryption == ENCRYPT_OFF {
        let login = read_message(&mut tcp, &[LOGIN7])?;
        return session(&mut tcp, &login, script, seen);
    }
    if answer != ENCRYPT_ON && answer != ENCRYPT_REQ && answer != ENCRYPT_OFF {
        return Ok(());
    }
    let mut conn = ServerConnection::new(tls).map_err(other)?;
    while conn.is_handshaking() {
        let msg = read_message(&mut tcp, &[PRELOGIN])?;
        let mut rd = msg.as_slice();
        while !rd.is_empty() {
            conn.read_tls(&mut rd)?;
            conn.process_new_packets().map_err(other)?;
        }
        if conn.wants_write() {
            let mut out = Vec::new();
            while conn.wants_write() {
                conn.write_tls(&mut out)?;
            }
            packet::write_message(&mut tcp, PRELOGIN, &out, 4096)?;
        }
    }
    let mut s = StreamOwned::new(conn, tcp);
    let login = read_message(&mut s, &[LOGIN7])?;
    if answer == ENCRYPT_OFF {
        // only the login went through TLS: the rest is plain TDS
        let (_, mut tcp) = s.into_parts();
        return session(&mut tcp, &login, script, seen);
    }
    session(&mut s, &login, script, seen)
}

/// The sign-in of the `LOGIN7` payload `login`, then the batches, on `s`.
fn session<S: io::Read + io::Write>(
    s: &mut S,
    login: &[u8],
    script: &Script,
    seen: &Mutex<Seen>,
) -> io::Result<()> {
    let l = parse_login(login).ok_or_else(|| other("malformed LOGIN7"))?;
    if let Ok(mut g) = seen.lock() {
        g.logins.push((l.user.clone(), l.database.clone()));
    }
    let (accepted, how, shown) = match (&l.fedauth, &l.sspi) {
        (Some((options, token)), _) => {
            if let Ok(mut g) = seen.lock() {
                g.fedauth_echo.push(options & 1 == 1);
            }
            let ok = options >> 1 == crate::login::FEDAUTH_LIBRARY_SECURITY_TOKEN
                && script.token.as_ref().is_some_and(|check| check(token));
            (
                ok,
                "token".to_string(),
                "<token-identified principal>".to_string(),
            )
        }
        (None, Some(first)) => match &script.windows {
            Some(w) => match windows_login(s, w, first)? {
                Some(identity) => (true, format!("windows {identity}"), identity),
                None => (false, String::new(), String::new()),
            },
            None => (false, String::new(), String::new()),
        },
        (None, None) => (
            l.user == script.user && l.password == script.password,
            "sql".to_string(),
            l.user.clone(),
        ),
    };
    if let Ok(mut g) = seen.lock() {
        g.auth.push(if accepted { how } else { "refused".into() });
    }
    if !accepted {
        let mut t = tok::error(18456, 14, &format!("Login failed for user '{shown}'."));
        t.extend_from_slice(&tok::done_error());
        return packet::write_message(s, REPLY, &t, 4096);
    }
    let mut t = tok::envchange_database("master");
    if l.fedauth.is_some() {
        // FEATUREEXTACK of FEDAUTH (no data for a security token without a nonce)
        t.extend_from_slice(&[0xAE, crate::login::FEATURE_FEDAUTH, 0, 0, 0, 0, 0xFF]);
    }
    t.extend_from_slice(&tok::loginack());
    t.extend_from_slice(&tok::done(0));
    packet::write_message(s, REPLY, &t, 4096)?;
    let mut answered = 0usize;
    loop {
        if script.close_after.is_some_and(|n| answered >= n) {
            // the server ends the idle connection: the client sees it closed
            return Ok(());
        }
        let batch = read_message(s, &[SQL_BATCH, ATTENTION])?;
        if batch.is_empty() {
            if let Ok(mut g) = seen.lock() {
                g.attentions += 1;
            }
            return Ok(());
        }
        let headers = batch
            .get(..4)
            .and_then(|h| <[u8; 4]>::try_from(h).ok())
            .map_or(0, |h| u32::from_le_bytes(h) as usize);
        let sql = utf16(batch.get(headers..).unwrap_or_default());
        if sql == crate::conn::PING {
            if let Ok(mut g) = seen.lock() {
                g.pings += 1;
            }
            if script.silent_checks {
                // as a server that stopped answering: read what the client sends, until it closes
                let _ = io::copy(s, &mut io::sink());
                return Ok(());
            }
            let mut t = tok::columns(&[("", &[0x38])]);
            t.extend_from_slice(&tok::row(&[&1i32.to_le_bytes()]));
            t.extend_from_slice(&tok::done(1));
            packet::write_message(s, REPLY, &t, 4096)?;
            continue;
        }
        if let Ok(mut g) = seen.lock() {
            g.batches.push(sql.clone());
        }
        if script.endless.as_ref().is_some_and(|e| sql.contains(e)) {
            continue;
        }
        answered += 1;
        let reply = match (script.answer)(&sql) {
            Some(mut t) => {
                t.extend_from_slice(&tok::done(0));
                t
            }
            None => {
                let mut t = tok::error(208, 16, "Invalid object name 'x'.");
                t.extend_from_slice(&tok::done_error());
                t
            }
        };
        packet::write_message(s, REPLY, &reply, 4096)?;
    }
}

/// Token stream builders ([MS-TDS] 2.2.7).
pub mod tok {
    use crate::wire::to_utf16;

    fn us_varchar(out: &mut Vec<u8>, s: &str) {
        let b = to_utf16(s);
        out.extend_from_slice(&((b.len() / 2) as u16).to_le_bytes());
        out.extend_from_slice(&b);
    }

    fn b_varchar(out: &mut Vec<u8>, s: &str) {
        let b = to_utf16(s);
        out.push((b.len() / 2) as u8);
        out.extend_from_slice(&b);
    }

    /// `COLMETADATA`: each column's name and `TYPE_INFO` bytes.
    pub fn columns(cols: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = vec![0x81];
        out.extend_from_slice(&(cols.len() as u16).to_le_bytes());
        for (name, ty) in cols {
            out.extend_from_slice(&[0, 0, 0, 0, 0x01, 0x00]);
            out.extend_from_slice(ty);
            b_varchar(&mut out, name);
        }
        out
    }

    /// `ROW` of value bytes (each value already length-prefixed as its type needs).
    pub fn row(values: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0xD1];
        for v in values {
            out.extend_from_slice(v);
        }
        out
    }

    /// `DONE` (final, with a row count).
    pub fn done(rows: u64) -> Vec<u8> {
        let mut out = vec![0xFD, 0x10, 0x00, 0xC1, 0x00];
        out.extend_from_slice(&rows.to_le_bytes());
        out
    }

    pub fn done_error() -> Vec<u8> {
        let mut out = vec![0xFD, 0x02, 0x00, 0x00, 0x00];
        out.extend_from_slice(&0u64.to_le_bytes());
        out
    }

    /// `ERROR`.
    pub fn error(number: i32, class: u8, text: &str) -> Vec<u8> {
        let mut body = number.to_le_bytes().to_vec();
        body.extend_from_slice(&[1, class]);
        us_varchar(&mut body, text);
        b_varchar(&mut body, "fake");
        b_varchar(&mut body, "");
        body.extend_from_slice(&1i32.to_le_bytes());
        let mut out = vec![0xAA];
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub fn loginack() -> Vec<u8> {
        let mut body = vec![1];
        body.extend_from_slice(&0x7400_0004u32.to_be_bytes());
        b_varchar(&mut body, "fake");
        body.extend_from_slice(&[16, 0, 0x03, 0xE8]);
        let mut out = vec![0xAD];
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub fn envchange_database(name: &str) -> Vec<u8> {
        let mut body = vec![1];
        b_varchar(&mut body, name);
        b_varchar(&mut body, "");
        let mut out = vec![0xE3];
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    /// `TYPE_INFO` of common types.
    pub const INT: &[u8] = &[0x26, 4];
    pub const BIGINT: &[u8] = &[0x26, 8];
    pub const BIT: &[u8] = &[0x68, 1];
    pub const FLOAT: &[u8] = &[0x6D, 8];
    pub const DATE: &[u8] = &[0x28];
    /// `nvarchar(100)`, `Latin1_General_CI_AS`.
    pub const NVARCHAR: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0xD0, 0x00, 0x34];
    /// `varchar(50)`, `SQL_Latin1_General_CP1_CI_AS`.
    pub const VARCHAR: &[u8] = &[0xA7, 50, 0, 0x09, 0x04, 0xD0, 0x00, 0x34];
    /// `decimal(18, 2)`.
    pub const DECIMAL: &[u8] = &[0x6A, 9, 18, 2];
    /// `datetime2(7)`.
    pub const DATETIME2: &[u8] = &[0x2A, 7];

    pub fn int(v: Option<i32>) -> Vec<u8> {
        match v {
            Some(v) => [&[4u8][..], &v.to_le_bytes()].concat(),
            None => vec![0],
        }
    }

    pub fn bigint(v: i64) -> Vec<u8> {
        [&[8u8][..], &v.to_le_bytes()].concat()
    }

    pub fn bit(v: bool) -> Vec<u8> {
        vec![1, u8::from(v)]
    }

    pub fn float(v: f64) -> Vec<u8> {
        [&[8u8][..], &v.to_le_bytes()].concat()
    }

    pub fn nvarchar(v: Option<&str>) -> Vec<u8> {
        match v {
            Some(s) => {
                let b = to_utf16(s);
                [&(b.len() as u16).to_le_bytes()[..], &b].concat()
            }
            None => vec![0xFF, 0xFF],
        }
    }

    /// Days since 0001-01-01.
    pub fn date(days: u32) -> Vec<u8> {
        let d = days.to_le_bytes();
        vec![3, d[0], d[1], d[2]]
    }

    /// `decimal(18, 2)` of `cents / 100`.
    pub fn decimal(cents: i64) -> Vec<u8> {
        let mut out = vec![9, u8::from(cents >= 0)];
        out.extend_from_slice(&cents.unsigned_abs().to_le_bytes());
        out
    }
}

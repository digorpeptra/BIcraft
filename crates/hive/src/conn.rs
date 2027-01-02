//! One HiveServer2 session: the transport (SASL `PLAIN` frames or bare messages on TCP, TLS
//! unless turned off, or Thrift over HTTP with basic authentication), `OpenSession`, each
//! statement run asynchronously and polled to its end, its columns from
//! `GetResultSetMetadata`, its rows from `FetchResults` until a row set comes back empty, then
//! `CloseOperation`; `CloseSession` when the connection is dropped. On TCP, each statement must
//! finish within the command timeout, and the sign-in within the connect and command timeouts,
//! however slowly the server sends ([`Timed`]); over HTTP, each request is bounded by the
//! command timeout. See docs/formats/hiveserver2.md.
//!
//! Role: connect connector

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::cli::{self, Status, method, state};
use crate::thrift::{self, Fields, kind};
use crate::types;

/// How the messages travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// SASL frames on TCP, signing in with `PLAIN`.
    Sasl,
    /// The messages alone on TCP (`NOSASL`), no sign-in.
    NoSasl,
    /// Each message the body of an HTTP `POST`, with basic authentication.
    Http,
}

/// SASL negotiation status bytes (Thrift SASL specification).
pub mod sasl {
    pub const START: u8 = 1;
    pub const OK: u8 = 2;
    pub const BAD: u8 = 3;
    pub const ERROR: u8 = 4;
    pub const COMPLETE: u8 = 5;
}

/// TLS of the HTTP transport.
#[derive(Debug, Clone, Default)]
pub struct HttpTls {
    pub trust_any: bool,
    /// CA certificates (DER) replacing the bundled roots, when not empty.
    pub roots: Vec<Vec<u8>>,
}

/// What [`open`] needs.
pub struct Target<'a> {
    pub product: &'static str,
    pub transport: Transport,
    pub host: &'a str,
    pub port: u16,
    /// The HTTP path.
    pub path: &'a str,
    /// `None`: anonymous (only with [`Transport::NoSasl`]).
    pub user: Option<&'a str>,
    pub password: Option<&'a str>,
    /// Encrypt with TLS: the TCP transports' configuration.
    pub tls: Option<Arc<ClientConfig>>,
    /// For HTTP: `Some` to use `https`.
    pub http_tls: Option<HttpTls>,
    pub configuration: &'a [(&'a str, &'a str)],
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_reply: usize,
    /// Rows asked for by each fetch.
    pub batch: i64,
    /// Whether the server keeps a session, and what it runs, when its connection is gone.
    pub lingers: bool,
}

/// The bytes of the SASL frames of one answer: a server may send it in several (Impala a large one, observed on
/// 2027-01-01).
struct Frames<'a, R> {
    io: &'a mut R,
    /// What is left of the frame at hand, and of what one answer may have.
    left: usize,
    allowed: usize,
}

impl<R: Read> Read for Frames<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.left == 0 && !buf.is_empty() {
            let mut len = [0u8; 4];
            self.io.read_exact(&mut len)?;
            self.left = u32::from_be_bytes(len) as usize;
            self.allowed = self.allowed.checked_sub(self.left).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "more bytes than one answer may have",
                )
            })?;
        }
        let want = buf.len().min(self.left);
        let n = self.io.read(buf.get_mut(..want).unwrap_or_default())?;
        self.left -= n;
        Ok(n)
    }
}

/// Longest wait for the server to take a cancellation.
const CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

enum Inner {
    Plain(Timed<TcpStream>),
    Tls(Box<StreamOwned<ClientConnection, Timed<TcpStream>>>),
}

impl Inner {
    fn tcp(&self) -> &TcpStream {
        match self {
            Inner::Plain(s) => s.get_ref(),
            Inner::Tls(s) => s.sock.get_ref(),
        }
    }

    fn timed(&mut self) -> &mut Timed<TcpStream> {
        match self {
            Inner::Plain(s) => s,
            Inner::Tls(s) => &mut s.sock,
        }
    }
}

impl Read for Inner {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Inner::Plain(s) => s.read(buf),
            Inner::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Inner {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Inner::Plain(s) => s.write(buf),
            Inner::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Inner::Plain(s) => s.flush(),
            Inner::Tls(s) => s.flush(),
        }
    }
}

enum Wire {
    Tcp {
        io: BufReader<Inner>,
        framed: bool,
    },
    Http {
        agent: ureq::Agent,
        quick: ureq::Agent,
        url: String,
        authorization: Option<String>,
    },
}

/// An open session.
pub struct Conn {
    product: &'static str,
    wire: Wire,
    seq: i32,
    session: Fields,
    max_reply: usize,
    batch: i64,
    command_timeout: Duration,
    /// Whether the session still needs `CloseSession`.
    open: bool,
    /// Whether the server keeps a session, and what it runs, when its connection is gone.
    lingers: bool,
}

/// Receives each row as it arrives, with the answer's columns; an error it returns stops the
/// read (the connection is then not reused).
pub type RowSink<'a> = &'a mut dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError>;

/// What a server's message says, without the Java stack trace Spark 4.3 sends after it (observed on
/// 2026-12-31).
fn said(message: &str) -> &str {
    let at = message.find("\n\tat ").unwrap_or(message.len());
    message.get(..at).unwrap_or(message).trim_end()
}

/// A failed `TStatus` as the M error Power Query shows (`DataSource.Error`, "Spark: error …");
/// SQL state class 28 is a credentials error.
pub fn status_error(product: &str, s: &Status) -> ConnectError {
    let kind = if s.sql_state.starts_with("28") {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    let message = if s.message.trim().is_empty() {
        "the server refused the request".to_string()
    } else {
        said(&s.message).chars().take(4000).collect()
    };
    let state = if s.sql_state.is_empty() {
        String::new()
    } else {
        format!(" ({})", s.sql_state)
    };
    ConnectError::new(
        kind,
        format!("{product}: error {}{state}: {message}", s.error_code),
    )
}

fn credentials(product: &str, message: impl Into<String>) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Credentials,
        format!("{product}: {}", message.into()),
    )
}

/// Reads a SASL negotiation message: its status and payload (at most 64 KiB).
fn sasl_read<R: Read>(r: &mut R) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 5];
    r.read_exact(&mut head)?;
    let [status, a, b, c, d] = head;
    let n = u32::from_be_bytes([a, b, c, d]) as usize;
    if n > 64 << 10 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "a SASL message longer than 64 KiB",
        ));
    }
    let mut payload = vec![0u8; n];
    r.read_exact(&mut payload)?;
    Ok((status, payload))
}

/// A SASL negotiation message.
pub fn sasl_message(status: u8, payload: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(5 + payload.len());
    m.push(status);
    m.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(u32::MAX).to_be_bytes());
    m.extend_from_slice(payload);
    m
}

/// The `PLAIN` initial response (RFC 4616): no authorization identity, the user, the password.
pub fn plain_response(user: &str, password: &str) -> Vec<u8> {
    let mut r = Vec::with_capacity(2 + user.len() + password.len());
    r.push(0);
    r.extend_from_slice(user.as_bytes());
    r.push(0);
    r.extend_from_slice(password.as_bytes());
    r
}

fn http_agent(t: &Target<'_>, timeout: Duration) -> ureq::Agent {
    let mut tls = ureq::tls::TlsConfig::builder();
    if let Some(h) = &t.http_tls {
        if h.trust_any {
            tls = tls.disable_verification(true);
        } else if !h.roots.is_empty() {
            let certs: Vec<ureq::tls::Certificate<'static>> = h
                .roots
                .iter()
                .map(|d| ureq::tls::Certificate::from_der(d).to_owned())
                .collect();
            tls = tls.root_certs(ureq::tls::RootCerts::new_with_certs(&certs));
        }
    }
    bicraft_data::reach::http_agent(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .https_only(t.http_tls.is_some())
            .max_redirects(0)
            .proxy(None)
            .timeout_connect(Some(t.connect_timeout))
            .timeout_global(Some(timeout))
            .tls_config(tls.build())
            .user_agent(concat!("bicraft/", env!("CARGO_PKG_VERSION")))
            .build(),
    )
}

/// Connects, signs in and opens a session.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let p = t.product;
    let io_err = |e: &std::io::Error| wire::io_error(p, e);
    let wire = match t.transport {
        Transport::Http => {
            let host = if t.host.contains(':') {
                format!("[{}]", t.host)
            } else {
                t.host.to_string()
            };
            let scheme = if t.http_tls.is_some() { "https" } else { "http" };
            let authorization = match (t.user, t.password) {
                (Some(u), pw) => Some(format!(
                    "Basic {}",
                    base64::engine::general_purpose::STANDARD.encode(format!("{u}:{}", pw.unwrap_or("")))
                )),
                (None, _) => None,
            };
            Wire::Http {
                agent: http_agent(t, t.command_timeout),
                quick: http_agent(t, CANCEL_TIMEOUT),
                url: format!("{scheme}://{host}:{}{}", t.port, t.path),
                authorization,
            }
        }
        Transport::Sasl | Transport::NoSasl => {
            let tcp = wire::tcp(p, t.host, t.port, t.connect_timeout)?;
            let _ = tcp.set_nodelay(true);
            tcp.set_read_timeout(Some(t.connect_timeout))
                .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
                .map_err(|e| io_err(&e))?;
            let mut tcp = Timed::new(tcp);
            tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
            let product = bicraft_data::wire::tls::Product {
                name: p,
                env: crate::env_prefix(p),
            };
            let inner = match &t.tls {
                Some(cfg) => Inner::Tls(Box::new(product.handshake(tcp, Arc::clone(cfg), t.host)?)),
                None => Inner::Plain(tcp),
            };
            let mut io = BufReader::with_capacity(64 << 10, inner);
            let framed = t.transport == Transport::Sasl;
            if framed {
                let user = t
                    .user
                    .ok_or_else(|| credentials(p, "a user name is needed to sign in"))?;
                let w = io.get_mut();
                w.write_all(&sasl_message(sasl::START, b"PLAIN"))
                    .and_then(|()| {
                        w.write_all(&sasl_message(
                            sasl::COMPLETE,
                            &plain_response(user, t.password.unwrap_or("")),
                        ))
                    })
                    .and_then(|()| w.flush())
                    .map_err(|e| io_err(&e))?;
                // (Impala hangs up on a password it does not take, without a word: observed on 2027-01-01)
                let (status, payload) = sasl_read(&mut io).map_err(|e| match e.kind() {
                    std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset => credentials(
                        p,
                        "the server refused the sign-in: it closed the connection when it got the user name and \
                         the password (one that asks for none does so too)",
                    ),
                    _ => io_err(&e),
                })?;
                match status {
                    sasl::COMPLETE => {}
                    sasl::BAD | sasl::ERROR => {
                        let why = String::from_utf8_lossy(&payload)
                            .chars()
                            .take(400)
                            .collect::<String>();
                        return Err(credentials(
                            p,
                            if why.trim().is_empty() {
                                "the server refused the sign-in".to_string()
                            } else {
                                format!("the server refused the sign-in: {why}")
                            },
                        ));
                    }
                    other => {
                        return Err(wire::protocol(
                            p,
                            format!("an unexpected SASL answer ({other}) to PLAIN"),
                        ));
                    }
                }
            }
            let tcp = io.get_ref().tcp();
            tcp.set_read_timeout(Some(t.command_timeout))
                .and_then(|()| tcp.set_write_timeout(Some(t.command_timeout)))
                .map_err(|e| io_err(&e))?;
            Wire::Tcp { io, framed }
        }
    };
    let mut c = Conn {
        product: p,
        wire,
        seq: 0,
        session: Fields::new(),
        max_reply: t.max_reply,
        batch: t.batch,
        command_timeout: t.command_timeout,
        open: false,
        lingers: t.lingers,
    };
    let password = if t.transport == Transport::NoSasl {
        t.password
    } else {
        None
    };
    let r = c.call(
        method::OPEN_SESSION,
        cli::open_session(t.user, password, t.configuration),
    )?;
    c.check(&r)?;
    let version = r
        .i32(2)
        .ok_or_else(|| c.protocol("a session without its protocol version"))?;
    if version < cli::PROTOCOL_V6 {
        return Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!(
                "{p}: the server speaks HiveServer2 protocol V{}; BIcraft needs V6 or later (column-based results)",
                i64::from(version) + 1
            ),
        ));
    }
    c.session = r
        .strct(3)
        .cloned()
        .ok_or_else(|| c.protocol("the server opened no session"))?;
    c.open = true;
    Ok(c)
}

/// Why an answer could not be read: its time or its reader's is over, else `why`.
fn unread(p: &str, io: &mut BufReader<Inner>, why: String) -> ConnectError {
    match io.get_mut().timed().check() {
        Err(over) => wire::io_error(p, &over),
        Ok(()) => wire::protocol(p, why),
    }
}

/// Most bytes of answers nobody waits for that are let go by.
const LEAVE_BYTES: u64 = 64 << 20;

/// A request as it is sent: in a SASL frame, or as it is.
fn framed_request(request: &[u8], framed: bool) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(4 + request.len());
    if framed {
        out.extend_from_slice(
            &u32::try_from(request.len())
                .map_err(std::io::Error::other)?
                .to_be_bytes(),
        );
    }
    out.extend_from_slice(request);
    Ok(out)
}

impl Conn {
    fn protocol(&self, message: impl Into<String>) -> ConnectError {
        wire::protocol(self.product, message)
    }

    /// Fails with the reply's status when it says the call failed.
    fn check(&self, reply: &Fields) -> Result<(), ConnectError> {
        let s = cli::status_of(reply).map_err(|e| self.protocol(e))?;
        if s.failed() {
            return Err(status_error(self.product, &s));
        }
        Ok(())
    }

    /// The bytes of the reply to `request`.
    fn exchange(&mut self, request: &[u8], quick: bool) -> Result<thrift::Message, ConnectError> {
        let p = self.product;
        let max = self.max_reply;
        match &mut self.wire {
            Wire::Tcp { io, framed } => {
                let w = io.get_mut();
                // (in one piece: a request whose time is over is sent whole or not at all)
                let sent = framed_request(request, *framed).and_then(|r| w.write_all(&r));
                sent.and_then(|()| w.flush()).map_err(|e| wire::io_error(p, &e))?;
                if *framed {
                    // the length of the first frame: its errors are those of the connection
                    let mut len = [0u8; 4];
                    io.read_exact(&mut len).map_err(|e| wire::io_error(p, &e))?;
                    let left = u32::from_be_bytes(len) as usize;
                    let Some(allowed) = max.checked_sub(left) else {
                        return Err(wire::stopped(
                            p,
                            format!("a reply of {left} bytes, more than the {max} allowed"),
                        ));
                    };
                    let mut frames = Frames { io, left, allowed };
                    let m = thrift::read_message(&mut frames, max);
                    let whole = frames.left == 0;
                    let m = m.map_err(|e| unread(p, io, e))?;
                    if !whole {
                        return Err(wire::protocol(p, "bytes after the reply in its frame"));
                    }
                    Ok(m)
                } else {
                    thrift::read_message(io, max).map_err(|e| unread(p, io, e))
                }
            }
            Wire::Http {
                agent,
                quick: quick_agent,
                url,
                authorization,
            } => {
                let a = if quick { quick_agent } else { agent };
                let mut req = a
                    .post(url.as_str())
                    .header("Content-Type", "application/x-thrift")
                    .header("Accept", "application/x-thrift");
                if let Some(h) = authorization {
                    req = req.header("Authorization", h.as_str());
                }
                let resp = req
                    .send(request)
                    .map_err(|e| wire::network(format!("{p}: the request to {url} failed: {e}")))?;
                let status = resp.status().as_u16();
                match status {
                    200..=299 => {}
                    401 | 403 => {
                        return Err(credentials(
                            p,
                            format!("the server refused the sign-in (HTTP {status})"),
                        ));
                    }
                    _ => {
                        return Err(wire::network(format!("{p}: {url} answered HTTP {status}")));
                    }
                }
                let body = resp
                    .into_body()
                    .into_with_config()
                    .limit(u64::try_from(max).unwrap_or(u64::MAX))
                    .read_to_vec()
                    .map_err(|e| wire::network(format!("{p}: reading the answer of {url} failed: {e}")))?;
                thrift::read_message(&mut body.as_slice(), max).map_err(|e| wire::protocol(p, e))
            }
        }
    }

    fn call_with(&mut self, name: &str, request: Fields, quick: bool) -> Result<Fields, ConnectError> {
        self.seq = self.seq.wrapping_add(1);
        let body = Fields::new().with(1, thrift::Val::Struct(request));
        let bytes = thrift::message(name, kind::CALL, self.seq, &body).map_err(|e| self.protocol(e))?;
        let m = match self.exchange(&bytes, quick) {
            Ok(m) => m,
            Err(e) => {
                // the stream may stop in the middle of an answer: no CloseSession on it (each HTTP
                // request has an answer of its own)
                self.open = self.open && matches!(self.wire, Wire::Http { .. });
                return Err(e);
            }
        };
        if m.kind == kind::EXCEPTION {
            let why = m.body.text(1).unwrap_or_default();
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "{}: the server failed {name}: {}",
                    self.product,
                    said(&why).chars().take(4000).collect::<String>()
                ),
            ));
        }
        if m.kind != kind::REPLY || m.name != name || m.seq != self.seq {
            return Err(self.protocol(format!("an answer that is not the reply to {name}")));
        }
        m.body
            .strct(0)
            .cloned()
            .ok_or_else(|| self.protocol(format!("a reply to {name} without its result")))
    }

    /// Calls `name` with `request`: the reply struct.
    pub fn call(&mut self, name: &str, request: Fields) -> Result<Fields, ConnectError> {
        self.call_with(name, request, false)
    }

    /// The operation handle of a reply that started one (field 2), its status checked.
    fn operation(&self, reply: &Fields) -> Result<Fields, ConnectError> {
        self.check(reply)?;
        reply
            .strct(2)
            .cloned()
            .ok_or_else(|| self.protocol("a reply without its operation"))
    }

    /// Waits for the operation `op` to finish, polling its status; one nobody waits for any more is cancelled.
    /// A server may hold an answer back until the operation ends (HiveServer2 and Spark for 5 s, observed on
    /// 2026-12-31), so the time is mostly over in the middle of one.
    fn wait(&mut self, op: &Fields) -> Result<(), ConnectError> {
        let deadline = Instant::now().checked_add(self.command_timeout);
        let is_late = || deadline.is_some_and(|d| Instant::now() >= d);
        let Err(e) = self.wait_for(op, &is_late) else {
            return Ok(());
        };
        let late = is_late() && matches!(e.kind, ConnectErrorKind::Network);
        // (over TCP, a call whose answer was not read leaves the connection in the middle of it: closing it
        // ends the session and what it runs)
        if matches!(self.wire, Wire::Http { .. }) {
            let mut cancel = || {
                let _ = self.call_with(method::CANCEL_OPERATION, cli::on_operation(op), true);
            };
            match bicraft_env::deadline::passed() {
                true => bicraft_env::deadline::tell_stopped(cancel),
                false if late => cancel(),
                false => {}
            }
        }
        Err(if late && !bicraft_env::deadline::passed() {
            self.too_long()
        } else {
            e
        })
    }

    fn too_long(&self) -> ConnectError {
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!(
                "{}: the query did not finish within {} s (CommandTimeout)",
                self.product,
                self.command_timeout.as_secs()
            ),
        )
    }

    fn wait_for(&mut self, op: &Fields, is_late: &dyn Fn() -> bool) -> Result<(), ConnectError> {
        let mut delay = Duration::from_millis(10);
        loop {
            let r = self.call(method::GET_OPERATION_STATUS, cli::on_operation(op))?;
            self.check(&r)?;
            match r.i32(2) {
                Some(state::FINISHED) => return Ok(()),
                Some(state::INITIALIZED | state::RUNNING | state::PENDING) | None => {}
                Some(s) => {
                    let st = Status {
                        code: s,
                        sql_state: r.text(3).unwrap_or_default(),
                        error_code: r.i32(4).unwrap_or(0),
                        message: r.text(5).unwrap_or_else(|| match s {
                            state::CANCELED => "the query was canceled".into(),
                            state::CLOSED => "the query was closed".into(),
                            state::TIMEDOUT => "the query timed out on the server".into(),
                            _ => "the query failed".into(),
                        }),
                    };
                    return Err(status_error(self.product, &st));
                }
            }
            if is_late() {
                self.begin(CANCEL_TIMEOUT);
                let _ = self.call_with(method::CANCEL_OPERATION, cli::on_operation(op), true);
                return Err(self.too_long());
            }
            bicraft_env::deadline::sleep(delay);
            delay = (delay * 2).min(Duration::from_secs(1));
        }
    }

    /// Starts a statement's clock (on TCP): its calls must be answered within the command
    /// timeout.
    fn begin(&mut self, limit: Duration) {
        if let Wire::Tcp { io, .. } = &mut self.wire {
            io.get_mut().timed().start(limit);
        }
    }

    /// Reads the answer of the operation `op`: its columns, and each row handed to `sink`.
    fn read_op(
        &mut self,
        op: &Fields,
        names: &[&str],
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.wait(op)?;
        if op.bool(3) == Some(false) {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{}: the statement returned no rows", self.product),
            ));
        }
        let r = self.call(method::GET_RESULT_SET_METADATA, cli::on_operation(op))?;
        self.check(&r)?;
        let desc = cli::schema_of(&r).map_err(|e| self.protocol(e))?;
        if desc.is_empty() {
            return Err(self.protocol("a result set without columns"));
        }
        let mut columns: Vec<RemoteColumn> = desc.iter().map(types::column).collect();
        crate::sql::rename(&mut columns, names);
        let mut kept = 0usize;
        let waits = self.command_timeout;
        let mut late = Instant::now().checked_add(waits);
        loop {
            let r = self.call(method::FETCH_RESULTS, cli::fetch(op, self.batch))?;
            self.check(&r)?;
            let rows = match r.strct(3) {
                Some(rs) => types::rows(&columns, rs).map_err(|e| self.protocol(e))?,
                None => Vec::new(),
            };
            if rows.is_empty() {
                // (HiveServer2 never says that more come; Impala does where no row is ready in time)
                let more = r.bool(2) == Some(true)
                    || cli::status_of(&r).is_ok_and(|s| s.code == cli::status::STILL_EXECUTING);
                if !more {
                    break;
                }
                if late.is_some_and(|d| Instant::now() >= d) {
                    return Err(self.too_long());
                }
                bicraft_env::deadline::sleep(Duration::from_millis(10));
                continue;
            }
            late = Instant::now().checked_add(waits);
            for row in rows {
                if kept >= max_rows {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{}: the query returned more than {max_rows} rows", self.product),
                    ));
                }
                kept += 1;
                sink(&columns, row)?;
            }
        }
        let r = self.call(method::CLOSE_OPERATION, cli::on_operation(op))?;
        self.check(&r)?;
        Ok(columns)
    }

    /// Runs `sql`, whose columns it names `names` ([`crate::sql::given`]), handing each row to `sink`: the
    /// columns.
    pub fn query_each(
        &mut self,
        sql: &str,
        names: &[&str],
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.begin(self.command_timeout);
        let r = self.call(method::EXECUTE_STATEMENT, cli::execute(&self.session, sql))?;
        let op = self.operation(&r)?;
        self.read_op(&op, names, max_rows, sink)
    }

    /// Runs `sql`: its columns and rows, at most `max_rows` (more is [`ConnectErrorKind::Limit`]).
    pub fn query(
        &mut self,
        sql: &str,
        names: &[&str],
        max_rows: usize,
    ) -> Result<(Vec<RemoteColumn>, Vec<Vec<RemoteValue>>), ConnectError> {
        let mut rows = Vec::new();
        let cols = self.query_each(sql, names, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok((cols, rows))
    }

    /// The rows of a catalog operation (`GetSchemas`, `GetTables`).
    fn catalog(
        &mut self,
        name: &str,
        request: Fields,
        max_rows: usize,
    ) -> Result<(Vec<RemoteColumn>, Vec<Vec<RemoteValue>>), ConnectError> {
        self.begin(self.command_timeout);
        let r = self.call(name, request)?;
        let op = self.operation(&r)?;
        let mut rows = Vec::new();
        let cols = self.read_op(&op, &[], max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok((cols, rows))
    }

    /// The schemas (databases).
    pub fn schemas(&mut self, max_rows: usize) -> Result<Vec<String>, ConnectError> {
        let req = cli::get_schemas(&self.session);
        let (cols, rows) = self.catalog(method::GET_SCHEMAS, req, max_rows)?;
        let i =
            position(&cols, "TABLE_SCHEM").ok_or_else(|| self.protocol("GetSchemas without TABLE_SCHEM"))?;
        Ok(rows.iter().filter_map(|r| text_at(r, i)).collect())
    }

    /// The tables of schemas matching `schema` (`%`: all): schema, name and whether it is a view.
    pub fn tables(
        &mut self,
        schema: &str,
        max_rows: usize,
    ) -> Result<Vec<(String, String, bool)>, ConnectError> {
        let req = cli::get_tables(&self.session, schema);
        let (cols, rows) = self.catalog(method::GET_TABLES, req, max_rows)?;
        let (Some(s), Some(n)) = (position(&cols, "TABLE_SCHEM"), position(&cols, "TABLE_NAME")) else {
            return Err(self.protocol("GetTables without TABLE_SCHEM and TABLE_NAME"));
        };
        let t = position(&cols, "TABLE_TYPE");
        Ok(rows
            .iter()
            .filter_map(|r| {
                let view = t
                    .and_then(|t| text_at(r, t))
                    .is_some_and(|k| k.to_ascii_uppercase().contains("VIEW"));
                Some((text_at(r, s)?, text_at(r, n)?, view))
            })
            .collect())
    }

    /// Ends a session the server would keep, with what it runs, whatever state the connection is in: the request
    /// goes after the one whose answer was not read, and the answers are let go by until the server hangs up.
    fn take_leave(&mut self) {
        if self.session.0.is_empty() || !std::mem::take(&mut self.lingers) {
            return;
        }
        self.open = false;
        self.begin(CANCEL_TIMEOUT);
        let body = Fields::new().with(1, thrift::Val::Struct(cli::close_session(&self.session)));
        let last = thrift::message(method::CLOSE_SESSION, kind::CALL, self.seq.wrapping_add(1), &body);
        if let (Wire::Tcp { io, framed }, Ok(last)) = (&mut self.wire, last) {
            let _ = io.get_ref().tcp().set_read_timeout(Some(CANCEL_TIMEOUT));
            let w = io.get_mut();
            let sent = framed_request(&last, *framed).and_then(|r| w.write_all(&r));
            let _ = sent.and_then(|()| w.flush());
            let _ = w.tcp().shutdown(std::net::Shutdown::Write);
            let _ = std::io::copy(&mut io.take(LEAVE_BYTES), &mut std::io::sink());
        }
    }

    /// Closes the session (best effort, with a short wait).
    pub fn close(&mut self) {
        if self.lingers && matches!(self.wire, Wire::Tcp { .. }) {
            bicraft_env::deadline::tell(|| self.take_leave());
            return;
        }
        if !self.open {
            return;
        }
        self.open = false;
        if let Wire::Tcp { io, .. } = &self.wire {
            let tcp = io.get_ref().tcp();
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(2)));
        }
        self.begin(Duration::from_secs(2));
        let req = cli::close_session(&self.session);
        let _ = self.call_with(method::CLOSE_SESSION, req, true);
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.close();
    }
}

fn position(cols: &[RemoteColumn], name: &str) -> Option<usize> {
    cols.iter().position(|c| c.name.eq_ignore_ascii_case(name))
}

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

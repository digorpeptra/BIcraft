//! An LDAP v3 connection (RFC 4511): TCP, then TLS at once (LDAPS) or after StartTLS's extended
//! operation (RFC 4511 section 4.14, RFC 4513 section 3), a simple bind with a user name and a
//! password (RFC 4513 section 5.1.3) that is refused on a connection without TLS, searches read
//! page by page with the Simple Paged Results control (RFC 2696), and an unbind.
//!
//! Every message read is bounded ([`Limits`]), every exchange has a deadline (the socket's
//! timeouts bound each wait, [`Timed`] their sum), and a search stops at its page and entry
//! caps. A Notice of Disconnection, an answer to another message or a cookie sent back
//! with an empty page is an error. Errors never carry the password or the user name.
//!
//! Role: connect connector

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::message::{self, Entry, LdapResult, Limits, Paging, Response, Search};
use crate::{PRODUCT, Password, Security};

enum Io {
    Plain(Timed<TcpStream>),
    Tls(Box<StreamOwned<ClientConnection, Timed<TcpStream>>>),
}

impl Io {
    fn timed(&mut self) -> &mut Timed<TcpStream> {
        match self {
            Io::Plain(t) => t,
            Io::Tls(s) => &mut s.sock,
        }
    }
}

impl Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Io::Plain(t) => t.read(buf),
            Io::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Io {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Io::Plain(t) => t.write(buf),
            Io::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Io::Plain(t) => t.flush(),
            Io::Tls(s) => s.flush(),
        }
    }
}

pub(crate) fn protocol(message: impl Into<String>) -> ConnectError {
    wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub(crate) fn stopped(message: impl Into<String>) -> ConnectError {
    wire::stopped(PRODUCT, message)
}

fn malformed(e: crate::ber::Malformed) -> ConnectError {
    protocol(format!("a malformed answer ({e})"))
}

/// Where and how to connect.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub security: Security,
    pub tls: Arc<ClientConfig>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub limits: Limits,
}

/// An open connection.
pub struct Conn {
    io: Io,
    next_id: i64,
    limits: Limits,
    command_timeout: Duration,
}

/// Short text from the server, for an error: at most 200 characters, control characters dropped.
fn shown(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// The name of a result code (RFC 4511 appendix A).
fn code_name(code: i64) -> &'static str {
    match code {
        0 => "success",
        1 => "operationsError",
        2 => "protocolError",
        3 => "timeLimitExceeded",
        4 => "sizeLimitExceeded",
        7 => "authMethodNotSupported",
        8 => "strongerAuthRequired",
        10 => "referral",
        11 => "adminLimitExceeded",
        12 => "unavailableCriticalExtension",
        13 => "confidentialityRequired",
        32 => "noSuchObject",
        34 => "invalidDNSyntax",
        48 => "inappropriateAuthentication",
        49 => "invalidCredentials",
        50 => "insufficientAccessRights",
        51 => "busy",
        52 => "unavailable",
        53 => "unwillingToPerform",
        _ => "other",
    }
}

/// An error of `kind` for a result that is not success.
fn failed(kind: ConnectErrorKind, what: &str, r: &LdapResult) -> ConnectError {
    let mut m = format!("{PRODUCT}: {what} failed ({}, {})", code_name(r.code), r.code);
    let diag = shown(&r.message);
    if !diag.is_empty() {
        m.push_str(": ");
        m.push_str(&diag);
    }
    ConnectError::new(kind, m)
}

/// Writes `bytes` and flushes.
fn send(io: &mut Io, bytes: &[u8]) -> Result<(), ConnectError> {
    io.write_all(bytes)
        .and_then(|()| io.flush())
        .map_err(|e| wire::io_error(PRODUCT, &e))
}

/// Reads one message, at most `limits.max_message` bytes.
fn receive(io: &mut Io, limits: &Limits) -> Result<Vec<u8>, ConnectError> {
    let io_err = |e: std::io::Error| wire::io_error(PRODUCT, &e);
    let mut buf = vec![0u8; 2];
    io.read_exact(&mut buf).map_err(io_err)?;
    let total = loop {
        match crate::ber::element_len(&buf, limits.max_message).map_err(malformed)? {
            Some(t) => break t,
            None => {
                // a long length: its bytes, one at a time (at most four)
                let mut b = [0u8; 1];
                io.read_exact(&mut b).map_err(io_err)?;
                buf.push(b[0]);
                if buf.len() > 6 {
                    return Err(protocol("a malformed message header"));
                }
            }
        }
    };
    let have = buf.len();
    if total < have {
        return Err(protocol("a malformed message header"));
    }
    buf.resize(total, 0);
    if let Some(body) = buf.get_mut(have..) {
        io.read_exact(body).map_err(io_err)?;
    }
    Ok(buf)
}

/// The answer to message `id`: a Notice of Disconnection, or an answer to another message, is
/// an error.
fn answer(io: &mut Io, id: i64, limits: &Limits) -> Result<Response, ConnectError> {
    let bytes = receive(io, limits)?;
    let (got, r) = message::read_response(&bytes, limits).map_err(malformed)?;
    if got == 0
        && let Response::Extended(result, _) = &r
    {
        return Err(ConnectError::new(
            ConnectErrorKind::Network,
            format!(
                "{PRODUCT}: the server closed the connection ({}, {}: {})",
                code_name(result.code),
                result.code,
                shown(&result.message)
            ),
        ));
    }
    if got != id {
        return Err(protocol(format!(
            "an answer to message {got} where {id} was expected"
        )));
    }
    Ok(r)
}

impl Conn {
    /// Connects to `t`: LDAPS, StartTLS then TLS, or (tests of the refusal only) plain LDAP.
    pub fn connect(t: &Target<'_>) -> Result<Conn, ConnectError> {
        let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
        tcp.set_read_timeout(Some(t.connect_timeout))
            .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
            .map_err(|e| wire::io_error(PRODUCT, &e))?;
        let mut tcp = Timed::new(tcp);
        tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
        let tls = crate::tls::TLS;
        let mut next_id = 1;
        let io = match t.security {
            Security::Ldaps => Io::Tls(Box::new(tls.handshake(tcp, Arc::clone(&t.tls), t.host)?)),
            Security::StartTls => {
                let mut plain = Io::Plain(tcp);
                send(&mut plain, &message::start_tls_request(next_id))?;
                match answer(&mut plain, next_id, &t.limits)? {
                    Response::Extended(r, _) if r.code == 0 => {}
                    Response::Extended(r, _) => {
                        return Err(failed(ConnectErrorKind::Network, "StartTLS", &r));
                    }
                    _ => return Err(protocol("an unexpected answer to StartTLS")),
                }
                next_id += 1;
                let Io::Plain(tcp) = plain else {
                    return Err(stopped("StartTLS on a connection already secured"));
                };
                Io::Tls(Box::new(tls.handshake(tcp, Arc::clone(&t.tls), t.host)?))
            }
            Security::Plain => Io::Plain(tcp),
        };
        let mut conn = Conn {
            io,
            next_id,
            limits: t.limits,
            command_timeout: t.command_timeout,
        };
        let sock = conn.io.timed().get_ref();
        sock.set_read_timeout(Some(t.command_timeout))
            .and_then(|()| sock.set_write_timeout(Some(t.command_timeout)))
            .map_err(|e| wire::io_error(PRODUCT, &e))?;
        Ok(conn)
    }

    /// Whether the connection is encrypted.
    pub fn is_tls(&self) -> bool {
        matches!(self.io, Io::Tls(_))
    }

    fn id(&mut self) -> i64 {
        let id = self.next_id;
        self.next_id = if id >= i64::from(i32::MAX) { 1 } else { id + 1 };
        self.io.timed().start(self.command_timeout);
        id
    }

    /// A simple bind as `name` with `password`: refused, before anything is sent, on a
    /// connection without TLS and with an empty name or password (an unauthenticated bind, RFC
    /// 4513 section 5.1.2).
    pub fn simple_bind(&mut self, name: &str, password: &Password) -> Result<(), ConnectError> {
        if !self.is_tls() {
            return Err(ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!(
                    "{PRODUCT}: bicraft never sends a password over a plain LDAP connection; use LDAPS (port 636) or \
                     StartTLS"
                ),
            ));
        }
        if name.trim().is_empty() || password.text().is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!(
                    "{PRODUCT}: a user name and a password are required (a bind without them is an unauthenticated \
                     bind, which bicraft refuses)"
                ),
            ));
        }
        let id = self.id();
        send(
            &mut self.io,
            &message::bind_request(id, name, password.text().as_bytes()),
        )?;
        match answer(&mut self.io, id, &self.limits)? {
            Response::Bind(r) if r.code == 0 => Ok(()),
            Response::Bind(r) => Err(failed(ConnectErrorKind::Credentials, "the sign-in", &r)),
            _ => Err(protocol("an unexpected answer to the bind")),
        }
    }

    /// Runs `search` page by page (`page_size` entries a page), handing each entry to `entry`:
    /// at most `max_pages` pages and `max_entries` entries (more is [`ConnectErrorKind::Limit`]).
    /// Continuation references are skipped. Returns the number of entries.
    pub fn search(
        &mut self,
        search: &Search,
        page_size: i64,
        max_pages: usize,
        max_entries: usize,
        entry: &mut dyn FnMut(Entry) -> Result<(), ConnectError>,
    ) -> Result<usize, ConnectError> {
        let mut cookie: Vec<u8> = Vec::new();
        let mut seen = 0usize;
        for _ in 0..max_pages {
            let before = seen;
            let id = self.id();
            let paging = Paging {
                size: page_size,
                cookie: cookie.clone(),
            };
            send(&mut self.io, &message::search_request(id, search, Some(&paging)))?;
            let next = loop {
                match answer(&mut self.io, id, &self.limits)? {
                    Response::Entry(e) => {
                        seen += 1;
                        if seen > max_entries {
                            return Err(ConnectError::new(
                                ConnectErrorKind::Limit,
                                format!("{PRODUCT}: more than {max_entries} entries"),
                            ));
                        }
                        entry(e)?;
                    }
                    Response::Reference => {}
                    Response::Done(r, p) if r.code == 0 => break p.map(|p| p.cookie).unwrap_or_default(),
                    Response::Done(r, _) => {
                        return Err(failed(ConnectErrorKind::DataSource, "a search", &r));
                    }
                    _ => return Err(protocol("an unexpected answer to a search")),
                }
            };
            if next.is_empty() {
                return Ok(seen);
            }
            // the cookie is the server's own (RFC 2696): some name the search by it and send the same one with every page
            if next == cookie && seen == before {
                return Err(protocol(
                    "the server sent an empty page and the same paged results cookie twice",
                ));
            }
            cookie = next;
        }
        Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: a search of more than {max_pages} pages"),
        ))
    }

    /// Ends the session: an unbind, then TLS's closure. Failures are ignored.
    pub fn unbind(mut self) {
        let id = self.id();
        let _ = send(&mut self.io, &message::unbind_request(id));
        if let Io::Tls(s) = &mut self.io {
            s.conn.send_close_notify();
            let _ = s.conn.complete_io(&mut s.sock);
        }
    }
}

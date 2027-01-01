//! One IBM Netezza connection (docs/formats/netezza.md): TCP, the handshake (version, database,
//! TLS, user and client information), the sign-in, the session's setup statements, then queries
//! whose rows come as text rows or binary records ([`crate::nz_proto`]).
//!
//! Every read is bounded: a message longer than the connection's cap, a record that does not fit
//! its description, more than a million messages in one answer, or an unknown message is an
//! error, and the connection is then dropped. The password never appears in an error.
//!
//! Role: connect connector

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::ClientConfig;

use crate::conn::{Inner, ResultSet, RowSink};
use crate::nz_proto::{self as p, PRODUCT, auth, op, protocol, stopped};

/// What [`open`] needs.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: &'a str,
    /// As sent (upper case unless `NormalizeDatabaseName = false`).
    pub database: &'a str,
    /// `None`: no encryption (the caller turned it off).
    pub tls: Option<Arc<ClientConfig>>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_message: usize,
    pub max_value: usize,
}

/// The TLS of the connector: PostgreSQL's settings, Netezza's name in its errors.
const TLS: bicraft_data::wire::tls::Product = bicraft_data::wire::tls::Product {
    name: PRODUCT,
    env: "BICRAFT_POSTGRESQL",
};

/// The TLS configuration of the PostgreSQL settings, kept in `slot`.
pub fn tls_config(
    slot: &std::sync::Mutex<Option<Arc<ClientConfig>>>,
    extra_roots: &[Vec<u8>],
    trust_any: bool,
) -> Result<Arc<ClientConfig>, ConnectError> {
    TLS.cached_config(slot, extra_roots, trust_any)
}

fn io_error(e: &std::io::Error) -> ConnectError {
    wire::io_error(PRODUCT, e)
}

/// An open, signed-in connection.
pub struct NzConn {
    io: BufReader<Inner>,
    max_message: usize,
    max_value: usize,
    command_timeout: Duration,
    /// The last command number sent ([`p::SETUP_COMMAND`] during setup).
    command: i32,
}

/// A message read after the handshake.
struct Message {
    tag: u8,
    body: Vec<u8>,
}

fn byte<R: Read>(r: &mut R) -> Result<u8, ConnectError> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b).map_err(|e| io_error(&e))?;
    Ok(b[0])
}

fn word<R: Read>(r: &mut R) -> Result<i32, ConnectError> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|e| io_error(&e))?;
    Ok(i32::from_be_bytes(b))
}

fn send<W: Write>(w: &mut W, bytes: &[u8]) -> Result<(), ConnectError> {
    w.write_all(bytes)
        .and_then(|()| w.flush())
        .map_err(|e| io_error(&e))
}

/// Sends a handshake message and reads the server's one-byte answer, which must be `N`.
fn agreed<S: Read + Write>(s: &mut S, message: &[u8], what: &str) -> Result<(), ConnectError> {
    send(s, message)?;
    match byte(s)? {
        b'N' => Ok(()),
        b'E' => Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{PRODUCT}: the server refused the {what}"),
        )),
        other => Err(protocol(format!("unexpected answer 0x{other:02X} to the {what}"))),
    }
}

/// The handshake version the server agrees to, from 6 down to what it proposes.
fn negotiate(tcp: &mut Timed<TcpStream>) -> Result<i16, ConnectError> {
    let mut version = p::HANDSHAKE_VERSION;
    for _ in 0..8 {
        send(tcp, &p::handshake(op::CLIENT_BEGIN, &version.to_be_bytes()))?;
        match byte(tcp)? {
            b'N' => return Ok(version),
            b'M' => {
                let proposed = i16::from(byte(tcp)?) - i16::from(b'0');
                if !(p::OLDEST_HANDSHAKE_VERSION..p::HANDSHAKE_VERSION).contains(&proposed) {
                    return Err(protocol(format!(
                        "the server proposed handshake version {proposed}"
                    )));
                }
                version = proposed;
            }
            b'E' => {
                return Err(protocol("the server refused every handshake version"));
            }
            other => {
                return Err(protocol(format!(
                    "unexpected answer 0x{other:02X} to the handshake"
                )));
            }
        }
    }
    Err(protocol("the handshake version was not agreed"))
}

/// The session's security: TLS when `tls` (only secured, never falling back), else only
/// unsecured.
fn secure(
    mut tcp: Timed<TcpStream>,
    tls: Option<&Arc<ClientConfig>>,
    host: &str,
) -> Result<Inner, ConnectError> {
    let level = if tls.is_some() {
        p::ONLY_SECURED
    } else {
        p::ONLY_UNSECURED
    };
    send(&mut tcp, &p::handshake(op::SSL_NEGOTIATE, &level.to_be_bytes()))?;
    match (byte(&mut tcp)?, tls) {
        (b'S', Some(config)) => {
            send(&mut tcp, &p::handshake(op::SSL_CONNECT, &level.to_be_bytes()))?;
            let mut stream = TLS.handshake(tcp, Arc::clone(config), host)?;
            match byte(&mut stream)? {
                b'N' => Ok(Inner::Tls(Box::new(stream))),
                _ => Err(wire::network(format!(
                    "{PRODUCT}: the server did not confirm the encrypted session"
                ))),
            }
        }
        (b'N', None) => Ok(Inner::Plain(tcp)),
        (b'N' | b'E', Some(_)) => Err(wire::network(format!(
            "{PRODUCT}: the server does not accept encrypted connections; bicraft connects only with \
             encryption unless BICRAFT_POSTGRESQL_ENCRYPT=0 turns it off"
        ))),
        (b'S' | b'E', None) => Err(wire::network(format!(
            "{PRODUCT}: the server takes encrypted connections only (BICRAFT_POSTGRESQL_ENCRYPT=0 turned \
             encryption off)"
        ))),
        (other, _) => Err(protocol(format!(
            "unexpected answer 0x{other:02X} to the encryption request"
        ))),
    }
}

/// Connects, runs the handshake, signs in and sets the session up.
pub fn open(t: &Target<'_>) -> Result<NzConn, ConnectError> {
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let timeouts = tcp.try_clone().map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let version = negotiate(&mut tcp)?;
    // the database goes first: the server picks its security rules by it
    agreed(
        &mut tcp,
        &p::handshake_text(op::DB, t.database, "database name")?,
        "database",
    )?;
    let inner = secure(tcp, t.tls.as_ref(), t.host)?;
    let mut c = NzConn {
        io: BufReader::with_capacity(64 << 10, inner),
        max_message: t.max_message,
        max_value: t.max_value,
        command_timeout: t.command_timeout,
        command: p::SETUP_COMMAND,
    };
    c.client_information(version, t.user)?;
    c.sign_in(t.password, t.tls.is_some())?;
    timeouts
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| timeouts.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    // the drivers' setup: UTF-8 text and ISO dates in text rows
    c.execute("set nz_encoding to 'utf8'")?;
    c.execute("set DateStyle to 'ISO'")?;
    c.command = 0;
    Ok(c)
}

impl Drop for NzConn {
    fn drop(&mut self) {
        self.begin();
        let _ = self.io.get_mut().write_all(&p::terminate());
        let _ = self.io.get_mut().flush();
    }
}

impl NzConn {
    fn begin(&mut self) {
        self.io.get_mut().timed().start(self.command_timeout);
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), ConnectError> {
        send(self.io.get_mut(), bytes)
    }

    /// The user and what the client tells about itself (its name, its system's kind, no host or
    /// user name, no process id), the data protocol and client type, each answered `N`; then
    /// `CLIENT_DONE`, which is not answered.
    fn client_information(&mut self, version: i16, user: &str) -> Result<(), ConnectError> {
        let mut steps = vec![p::handshake_text(op::USER, user, "user name")?];
        if matches!(version, 4 | 6) {
            steps.push(p::handshake_text(op::APPNAME, "bicraft", "application name")?);
            steps.push(p::handshake_text(op::CLIENT_OS, std::env::consts::OS, "system")?);
            steps.push(p::handshake_text(op::CLIENT_HOST_NAME, "", "host name")?);
            steps.push(p::handshake_text(op::CLIENT_OS_USER, "", "system user")?);
        }
        steps.push(p::handshake_protocol());
        steps.push(p::handshake(op::REMOTE_PID, &0i32.to_be_bytes()));
        steps.push(p::handshake(op::CLIENT_TYPE, &p::CLIENT_TYPE.to_be_bytes()));
        if matches!(version, 5 | 6) {
            steps.push(p::handshake(op::VARLENA_64BIT, &p::IPS_CLIENT.to_be_bytes()));
        }
        for s in &steps {
            agreed(self.io.get_mut(), s, "client information")?;
        }
        self.send(&p::handshake(op::CLIENT_DONE, &[]))
    }

    /// The sign-in: the server's request, the answer it asks for, then its messages up to
    /// `ReadyForQuery`. A refusal is a credentials error with the server's words.
    fn sign_in(&mut self, password: &str, encrypted: bool) -> Result<(), ConnectError> {
        let tag = byte(&mut self.io)?;
        if tag == b'E' {
            let m = self.read_after_tag(tag)?;
            return Err(credentials(&m.body));
        }
        if tag != b'R' {
            return Err(protocol(format!(
                "unexpected message `{}` before the sign-in",
                char::from(tag)
            )));
        }
        let code = word(&mut self.io)?;
        let mut salt = [0u8; 2];
        let answer = match code {
            auth::OK => None,
            auth::PASSWORD if encrypted => Some(password.to_string()),
            auth::PASSWORD => {
                return Err(ConnectError::new(
                    ConnectErrorKind::Credentials,
                    format!(
                        "{PRODUCT}: the server asks for the password in clear text, which bicraft sends only \
                         over an encrypted connection"
                    ),
                ));
            }
            auth::MD5 | auth::SHA256 => {
                self.io.read_exact(&mut salt).map_err(|e| io_error(&e))?;
                Some(if code == auth::MD5 {
                    p::md5_answer(&salt, password)
                } else {
                    p::sha256_answer(&salt, password)
                })
            }
            auth::KRB4 | auth::KRB5 => return Err(unsupported_sign_in("Kerberos")),
            auth::CRYPT => return Err(unsupported_sign_in("crypt")),
            other => return Err(unsupported_sign_in(&format!("method {other}"))),
        };
        if let Some(a) = answer {
            self.begin();
            let m = p::password(&a)?;
            self.send(&m)?;
        }
        for _ in 0..1000 {
            let tag = byte(&mut self.io)?;
            if tag == b'R' {
                if word(&mut self.io)? != auth::OK {
                    return Err(protocol("a second sign-in request"));
                }
                continue;
            }
            let m = self.read_after_tag(tag)?;
            match m.tag {
                b'Z' => return Ok(()),
                b'E' => return Err(credentials(&m.body)),
                b'K' | b'N' | b'S' => {}
                other => {
                    return Err(protocol(format!(
                        "unexpected message `{}` during the sign-in",
                        char::from(other)
                    )));
                }
            }
        }
        Err(stopped("the sign-in did not finish"))
    }

    /// The rest of a message whose tag was read: the command number, then the length and body (a
    /// binary row: the length, the record's length and the record).
    fn read_after_tag(&mut self, tag: u8) -> Result<Message, ConnectError> {
        let _command = word(&mut self.io)?;
        let mut len = word(&mut self.io)?;
        if tag == b'Y' {
            len = word(&mut self.io)?;
        }
        let len = usize::try_from(len).map_err(|_| protocol("a message with a negative length"))?;
        if len > self.max_message {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{PRODUCT}: a message is larger than the cap"),
            ));
        }
        let mut body = Vec::new();
        (&mut self.io)
            .take(len as u64)
            .read_to_end(&mut body)
            .map_err(|e| io_error(&e))?;
        if body.len() != len {
            return Err(protocol("a message is cut short"));
        }
        Ok(Message { tag, body })
    }

    fn next(&mut self) -> Result<Message, ConnectError> {
        let tag = byte(&mut self.io)?;
        self.read_after_tag(tag)
    }

    /// Sends a statement under the next command number.
    fn start(&mut self, sql: &str) -> Result<(), ConnectError> {
        self.begin();
        if self.command != p::SETUP_COMMAND {
            self.command = if self.command >= p::MAX_COMMAND {
                1
            } else {
                self.command.saturating_add(1)
            };
        }
        let q = p::query(self.command, sql)?;
        self.send(&q)
    }

    /// Runs a setup statement (no rows).
    fn execute(&mut self, sql: &str) -> Result<(), ConnectError> {
        self.start(sql)?;
        let mut error = None;
        for _ in 0..1_000_000 {
            let m = self.next()?;
            match m.tag {
                b'Z' => return error.map_or(Ok(()), Err),
                b'E' => {
                    error.get_or_insert(server_error(&m.body));
                }
                b'C' | b'N' | b'I' | b'P' | b'T' | b'D' | b'X' | b'Y' => {}
                other => return Err(unexpected(other)),
            }
        }
        Err(protocol("the server did not finish its answer"))
    }

    /// Runs `sql` and keeps its first result set: at most `max_rows` rows.
    pub fn query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let mut rows = Vec::new();
        let columns = self.query_each(sql, max_rows, &mut |_, r| {
            rows.push(r);
            Ok(())
        })?;
        Ok(ResultSet { columns, rows })
    }

    /// Runs `sql`, handing each row of its first result set to `sink` as it arrives; at most
    /// `max_rows` rows (more is a [`ConnectErrorKind::Limit`] error). Returns the columns.
    pub fn query_each(
        &mut self,
        sql: &str,
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.start(sql)?;
        let mut fields: Option<Vec<p::Field>> = None;
        let mut columns: Vec<RemoteColumn> = Vec::new();
        let mut dbos: Option<p::DbosDesc> = None;
        let mut collecting = false;
        let mut count = 0usize;
        let mut error: Option<ConnectError> = None;
        loop {
            let m = self.next()?;
            match m.tag {
                b'T' => {
                    if fields.is_none() {
                        let f = p::row_description(&m.body)?;
                        columns = f.iter().map(p::column).collect();
                        fields = Some(f);
                        collecting = true;
                    }
                }
                b'X' if collecting => {
                    let d = p::dbos_description(&m.body)?;
                    if d.fields.len() != columns.len() {
                        return Err(protocol("a record description does not have the row's columns"));
                    }
                    dbos = Some(d);
                }
                b'Y' | b'D' if collecting => {
                    let values = match (m.tag, &dbos, &fields) {
                        (b'Y', Some(d), _) => d.values(&m.body).map_err(|e| value_error(&e)),
                        (b'D', _, Some(f)) => self.text_values(f, &m.body)?,
                        _ => return Err(protocol("a row came before its description")),
                    };
                    match values {
                        Ok(v) => {
                            if count >= max_rows {
                                return Err(ConnectError::new(
                                    ConnectErrorKind::Limit,
                                    format!("{PRODUCT}: the query returned more than {max_rows} rows"),
                                ));
                            }
                            count += 1;
                            sink(&columns, v)?;
                        }
                        Err(e) => {
                            collecting = false;
                            error.get_or_insert(e);
                        }
                    }
                }
                b'X' | b'Y' | b'D' => {}
                b'C' => collecting = false,
                b'E' => {
                    error.get_or_insert(server_error(&m.body));
                }
                b'Z' => break,
                b'N' | b'I' | b'P' => {}
                other => return Err(unexpected(other)),
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        if fields.is_none() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{PRODUCT}: the statement returned no rows"),
            ));
        }
        Ok(columns)
    }

    /// The values of a text row: `Ok(Err(…))` for a value that does not decode (the row's
    /// error), `Err` for a malformed message.
    fn text_values(
        &self,
        fields: &[p::Field],
        body: &[u8],
    ) -> Result<Result<Vec<RemoteValue>, ConnectError>, ConnectError> {
        let mut values = Vec::with_capacity(fields.len());
        let mut first: Option<ConnectError> = None;
        let mut at = 0usize;
        let max_value = self.max_value;
        p::text_row(body, fields.len(), &mut |v| {
            let f = fields.get(at);
            at += 1;
            let value = match (v, f) {
                (None, _) | (_, None) => Ok(RemoteValue::Null),
                (Some(b), _) if b.len() > max_value => Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: a value is larger than the cap"),
                )),
                (Some(b), Some(f)) => {
                    let text = match std::str::from_utf8(b) {
                        Ok(t) => std::borrow::Cow::Borrowed(t.as_bytes()),
                        // not UTF-8: Latin-1, as the drivers read `CHAR` data
                        Err(_) => std::borrow::Cow::Owned(
                            b.iter().map(|c| char::from(*c)).collect::<String>().into_bytes(),
                        ),
                    };
                    crate::types::decode(p::pg_type(f.type_oid), 0, &text).map_err(|e| value_error(&e))
                }
            };
            match value {
                Ok(v) => values.push(v),
                Err(e) => {
                    first.get_or_insert(e);
                }
            }
        })?;
        Ok(first.map_or(Ok(values), Err))
    }
}

/// A server error, a data source error with the server's words.
fn server_error(body: &[u8]) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::DataSource,
        format!("{PRODUCT}: {}", p::message_text(body)),
    )
}

/// A refused sign-in, a credentials error with the server's words.
fn credentials(body: &[u8]) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Credentials,
        format!("{PRODUCT}: the sign-in was refused: {}", p::message_text(body)),
    )
}

fn unsupported_sign_in(what: &str) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Unsupported,
        format!(
            "{PRODUCT}: the server asks for a {what} sign-in, which bicraft does not support (it signs in \
             with a user name and password: clear text inside TLS, MD5 or SHA-256)"
        ),
    )
}

fn value_error(e: &str) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {e}"))
}

fn unexpected(tag: u8) -> ConnectError {
    match tag {
        b'u' | b'U' | b'l' | b'e' | b'x' => stopped("external table transfers are not supported"),
        other => protocol(format!("unexpected message 0x{other:02X} in an answer")),
    }
}

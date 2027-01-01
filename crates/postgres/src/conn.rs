//! One connection (PostgreSQL documentation, "Message Flow"): TCP, `SSLRequest` and the TLS
//! handshake, the startup message, authentication, then queries: simple queries (`Query`, values
//! in text format) for navigation and native SQL, and extended queries (`Parse`, `Describe`,
//! `Bind`, `Execute`, `Sync`, values in binary format where BIcraft reads it) for folded
//! queries and native SQL with bound parameters.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    CHUNK_ROWS, ChunkMaker, ColumnChunks, ConnectError, ConnectErrorKind, MadeChunks, RemoteColumn,
    RemoteValue, ValueWriter,
};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth::{SCRAM_SHA_256, Scram, md5_password, sha512_password};
use bicraft_data::wire::{self, Timed, network};

use crate::proto::{
    self, Auth, Backend, DATA_VIRTUALITY, Field, PRODUCT, Param, ServerError, io_error, protocol,
};
use crate::types;

/// What [`open`] needs.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: &'a str,
    pub database: &'a str,
    /// `None`: no encryption (the caller turned it off).
    pub tls: Option<Arc<ClientConfig>>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_message: usize,
    pub max_value: usize,
    /// Amazon Redshift: no `bytea_output` at startup (it has no `bytea`, and its PostgreSQL
    /// predates the setting) and every result value asked for in text format (binary results
    /// are not documented).
    pub redshift: bool,
    /// Vertica: its startup message and parameters, its SHA-512 sign-in and row descriptions,
    /// simple queries only (values in text format).
    pub vertica: bool,
    /// Data Virtuality: PostgreSQL's startup with `user`, `database` and `client_encoding`
    /// only (the settings its emulation accepts are not documented); the caller sends simple
    /// queries only.
    pub datavirtuality: bool,
}

/// What a Vertica server said about the protocol it runs (its `protocol_version` and
/// `request_complex_types` parameters).
#[derive(Debug, Clone, Copy, Default)]
struct Vertica {
    version: u32,
    complex_types: bool,
}

impl Vertica {
    /// Whether row descriptions carry each column's parent ([`proto::VERTICA_COMPLEX_TYPES`]).
    fn complex(self) -> bool {
        self.complex_types && self.version >= proto::VERTICA_COMPLEX_TYPES
    }
}

/// The connection's stream, plain or inside TLS (Netezza's connection uses it too).
pub(crate) enum Inner {
    Plain(Timed<TcpStream>),
    Tls(Box<StreamOwned<ClientConnection, Timed<TcpStream>>>),
}

impl Read for Inner {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Inner::Plain(s) => s.read(buf),
            Inner::Tls(s) => s.read(buf),
        }
    }
}

impl Inner {
    /// The socket under the connection.
    pub(crate) fn tcp(&self) -> &TcpStream {
        match self {
            Inner::Plain(s) => s.get_ref(),
            Inner::Tls(s) => s.sock.get_ref(),
        }
    }

    /// The socket's statement clock.
    pub(crate) fn timed(&mut self) -> &mut Timed<TcpStream> {
        match self {
            Inner::Plain(s) => s,
            Inner::Tls(s) => &mut s.sock,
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

/// An open, authenticated connection.
pub struct Conn {
    io: BufReader<Inner>,
    max_message: usize,
    max_value: usize,
    /// How long a read or a write waits, outside a liveness check.
    command_timeout: Duration,
    /// The last message's body; its allocation is reused.
    buf: Vec<u8>,
    /// A binary `numeric`'s digits as text; its allocation is reused.
    scratch: String,
    /// The server's last word was `ReadyForQuery` outside a transaction and nothing was sent
    /// since: the connection waits for a statement and may be reused (`bicraft_data::pool`).
    idle: bool,
    /// Ask for every result value in text format ([`Target::redshift`], [`Target::vertica`]).
    text_results: bool,
    /// The server's major version, when it says one.
    version: Option<u32>,
    /// A Vertica server's protocol ([`Target::vertica`]).
    vertica: Option<Vertica>,
    /// The server in its errors: PostgreSQL, or Vertica.
    product: &'static str,
    /// How the statement that runs is cancelled: its server, and what it gave at sign-in.
    cancel: Cancel,
}

/// Cancelling a connection's statement ("Canceling Requests in Progress" in the PostgreSQL documentation, "Message
/// Flow"): on a connection of its own, encrypted when the first one is.
struct Cancel {
    key: Option<[u8; 8]>,
    at: Option<SocketAddr>,
    host: String,
    tls: Option<Arc<ClientConfig>>,
}

impl Cancel {
    /// Asks the server, which says nothing back.
    fn ask(&self) -> Option<()> {
        let key = self.key?;
        let wait = Some(bicraft_env::deadline::TELL_FOR);
        let open = bicraft_data::reach::open(&self.host, &[self.at?]).ok()?;
        let to = TcpStream::connect_timeout(open.first()?, bicraft_env::deadline::TELL_FOR).ok()?;
        to.set_read_timeout(wait).ok()?;
        to.set_write_timeout(wait).ok()?;
        let to = Timed::new(to);
        let mut to = match &self.tls {
            Some(config) => start_tls(to, Arc::clone(config), &self.host).ok()?,
            None => Inner::Plain(to),
        };
        to.write_all(&proto::cancel_request(key)).ok()?;
        to.flush().ok()?;
        // (it closes the connection once it has heard)
        let _ = to.read(&mut [0u8]);
        Some(())
    }
}

/// A message read by [`Conn::next_reply`].
enum Reply {
    Message(Backend),
    /// A data row, its body in `Conn::buf`.
    Row,
}

/// Where the rows of an answer go.
enum Rows<'s, 'c> {
    /// One value per column, the row handed to a sink.
    Each(RowSink<'s>),
    /// Each value written into its column.
    Columns(&'s mut ColumnChunks<'c>),
}

/// A row decoded for [`Rows`]: its values, or (written into columns) nothing to keep.
type Decoded = Result<Option<Vec<RemoteValue>>, ConnectError>;

impl Rows<'_, '_> {
    /// Hands a decoded row over.
    fn hand_over(
        &mut self,
        columns: &[RemoteColumn],
        row: Option<Vec<RemoteValue>>,
    ) -> Result<(), ConnectError> {
        match self {
            Rows::Each(sink) => sink(columns, row.unwrap_or_default()),
            Rows::Columns(out) => out.end_row(),
        }
    }
}

/// The first result set of a query.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<RemoteValue>>,
}

/// Receives each row of a query's first result set as it arrives, with the set's columns. An
/// error it returns stops the read; the connection is then in the middle of an answer and must
/// not be reused.
pub type RowSink<'a> = &'a mut dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError>;

impl ResultSet {
    /// A sink that keeps every row.
    fn keep(&mut self) -> impl FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError> + '_ {
        |_, row| {
            self.rows.push(row);
            Ok(())
        }
    }
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "PostgreSQL: …", or
/// the `product` the server is); a refused sign-in (SQLSTATE class 28) is a credentials error.
pub fn server_error(product: &str, e: &ServerError) -> ConnectError {
    let kind = if e.code.starts_with("28") {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    let mut text = format!("{product}: {}: {}", e.code, e.message);
    if !e.detail.is_empty() {
        text.push_str(&format!(" ({})", e.detail));
    }
    ConnectError::new(kind, text)
}

/// `SSLRequest`, then the TLS handshake on the bare stream.
fn start_tls(
    mut tcp: Timed<TcpStream>,
    config: Arc<ClientConfig>,
    host: &str,
) -> Result<Inner, ConnectError> {
    tcp.write_all(&proto::ssl_request()).map_err(|e| io_error(&e))?;
    let mut answer = [0u8; 1];
    tcp.read_exact(&mut answer).map_err(|e| io_error(&e))?;
    match answer[0] {
        b'S' => {}
        b'N' => {
            return Err(network(
                "PostgreSQL: the server does not accept encrypted connections; bicraft connects \
                 only with encryption unless BICRAFT_POSTGRESQL_ENCRYPT=0 turns it off",
            ));
        }
        other => {
            return Err(protocol(format!(
                "unexpected answer 0x{other:02X} to the encryption request"
            )));
        }
    }
    // Nothing the server sent before the handshake is read as plain text: the next bytes go to
    // the TLS layer, which refuses anything but a handshake record.
    let stream = crate::tls::TLS.handshake(tcp, config, host)?;
    Ok(Inner::Tls(Box::new(stream)))
}

/// The settings a connection asks for as it starts that a pooler refuses, unless it was told of them: PgBouncer
/// takes only those it follows from one client to the next (its documentation, `ignore_startup_parameters`).
const UNKNOWN_TO_POOLERS: [&str; 2] = ["bytea_output", "extra_float_digits"];

/// Connects and authenticates.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let mut c = match start(t, true) {
        Err(e) if e.message.contains("08P01") && e.message.contains("startup parameter") => start(t, false)?,
        started => return started,
    };
    // (since version 12 a double's text is exact as it is, and bytes are hexadecimal since 9.0)
    if c.version.is_some_and(|v| v < 12) {
        c.simple_query("SET extra_float_digits = 3; SELECT 1 AS ok", 1)?;
    }
    Ok(c)
}

/// [`open`], with the settings poolers refuse or without them.
fn start(t: &Target<'_>, every_setting: bool) -> Result<Conn, ConnectError> {
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let timeouts = tcp.try_clone().map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let encrypted = t.tls.is_some();
    let inner = match &t.tls {
        Some(c) => start_tls(tcp, Arc::clone(c), t.host)?,
        None => Inner::Plain(tcp),
    };
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, inner),
        max_message: t.max_message,
        max_value: t.max_value,
        command_timeout: t.command_timeout,
        buf: Vec::new(),
        scratch: String::new(),
        idle: false,
        text_results: t.redshift || t.vertica,
        version: None,
        vertica: t.vertica.then(Vertica::default),
        product: if t.vertica {
            "Vertica"
        } else if t.datavirtuality {
            DATA_VIRTUALITY
        } else {
            PRODUCT
        },
        cancel: Cancel {
            key: None,
            at: timeouts.peer_addr().ok(),
            host: t.host.to_string(),
            tls: t.tls.clone(),
        },
    };
    if t.vertica {
        // the parameters vertica-python sends, without the machine's name, user or process:
        // each statement commits (a statement waiting is then outside a transaction, so the
        // connection may be reused), text results, no complex types (arrays and rows as text)
        let startup = [
            ("user", t.user),
            ("database", t.database),
            ("client_label", "bicraft"),
            ("client_type", "bicraft"),
            ("client_version", env!("CARGO_PKG_VERSION")),
            ("autocommit", "on"),
            ("binary_data_protocol", "0"),
            ("protocol_features", "{\"request_complex_types\":false}"),
            ("protocol_compat", "VER"),
            ("auth_category", "User"),
        ];
        c.send(&proto::vertica_startup(&startup)?)?;
    } else {
        let mut startup = vec![
            ("user", t.user),
            ("database", t.database),
            ("client_encoding", "UTF8"),
            ("DateStyle", "ISO, MDY"),
            ("bytea_output", "hex"),
            ("extra_float_digits", "3"),
            ("application_name", "bicraft"),
        ];
        if t.redshift {
            startup.retain(|(name, _)| *name != "bytea_output");
        }
        if !every_setting {
            startup.retain(|(name, _)| !UNKNOWN_TO_POOLERS.contains(name));
        }
        if t.datavirtuality {
            startup.retain(|(name, _)| matches!(*name, "user" | "database" | "client_encoding"));
        }
        c.send(&proto::startup(&startup)?)?;
    }
    c.authenticate(t.user, t.password, encrypted)?;
    timeouts
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| timeouts.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

/// How often a server is asked to stop a statement, and how long it then has to say that it is over.
const CANCELS: usize = 4;
const SAYS_WITHIN: Duration = Duration::from_millis(150);

impl Drop for Conn {
    fn drop(&mut self) {
        if !self.idle && self.io.get_mut().timed().is_over() {
            // the server goes on with a statement whose connection is closed until it has rows to send
            bicraft_env::deadline::tell(|| {
                // (one that has not begun the statement yet passes over the request: it is asked until it says something)
                for _ in 0..CANCELS {
                    if self.cancel.ask().is_none() || self.says_something() || bicraft_env::deadline::passed()
                    {
                        break;
                    }
                }
            });
        }
        // a fresh clock: a connection idle in the pool still says goodbye
        self.begin();
        let _ = self.io.get_mut().write_all(&proto::terminate());
        let _ = self.io.get_mut().flush();
    }
}

impl Conn {
    /// Whether the server says something, or closes the connection, soon.
    fn says_something(&self) -> bool {
        let own = self.io.get_ref().tcp();
        own.set_read_timeout(Some(SAYS_WITHIN)).is_ok() && own.peek(&mut [0; 1]).is_ok()
    }

    /// Runs `f` with at most `time` for each statement.
    pub(crate) fn within<T>(
        &mut self,
        time: Duration,
        f: impl FnOnce(&mut Self) -> Result<T, ConnectError>,
    ) -> Result<T, ConnectError> {
        let usual = self.command_timeout;
        self.command_timeout = time.min(usual);
        let done = self.bound_wait(None).and_then(|()| f(self));
        self.command_timeout = usual;
        self.bound_wait(None)?;
        done
    }

    /// Starts a statement's clock: its answer must be read within the command timeout.
    fn begin(&mut self) {
        self.io.get_mut().timed().start(self.command_timeout);
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), ConnectError> {
        self.idle = false;
        let w = self.io.get_mut();
        w.write_all(bytes)
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))
    }

    fn next(&mut self) -> Result<Backend, ConnectError> {
        Ok(match self.next_reply(false)? {
            Reply::Message(m) => m,
            Reply::Row => return Err(protocol("a data row was read unasked")),
        })
    }

    /// The next message; with `rows`, a data row is left in `self.buf` for
    /// [`Conn::decode_row`].
    fn next_reply(&mut self, rows: bool) -> Result<Reply, ConnectError> {
        let mut body = std::mem::take(&mut self.buf);
        // a large message's allocation is not kept
        if body.capacity() > 1 << 20 {
            body = Vec::new();
        }
        let read = proto::read_message_into(&mut self.io, self.max_message, &mut body);
        let reply = match read {
            Ok(b'D') if rows => Ok(Reply::Row),
            Ok(tag) => {
                let m = proto::Message { tag, body };
                let parsed = match self.vertica {
                    Some(v) => Backend::parse_vertica(&m, v.complex()),
                    None => Backend::parse(&m),
                };
                body = m.body;
                // `I`: not inside a transaction block
                self.idle = matches!(parsed, Ok(Backend::ReadyForQuery(b'I')));
                parsed.map(Reply::Message)
            }
            Err(e) => Err(e),
        };
        self.buf = body;
        reply
    }

    fn authenticate(&mut self, user: &str, password: &str, encrypted: bool) -> Result<(), ConnectError> {
        let mut scram: Option<Scram> = None;
        let mut scram_done = false;
        // the exchange takes at most a few messages; a server that keeps talking is refused
        for _ in 0..64 {
            match self.next()? {
                Backend::Auth(Auth::Ok) => {
                    if scram.is_some() && !scram_done {
                        return Err(protocol("the server ended SCRAM authentication early"));
                    }
                    return self.wait_ready();
                }
                Backend::Auth(Auth::Cleartext) => {
                    if !encrypted {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Credentials,
                            format!(
                                "{}: the server asks for the password in clear text over an \
                                 unencrypted connection; bicraft does not send it",
                                self.product
                            ),
                        ));
                    }
                    self.send(&proto::password(password)?)?;
                }
                Backend::Auth(Auth::Md5(salt)) => {
                    self.send(&proto::password(&md5_password(user, password, salt))?)?;
                }
                Backend::Auth(Auth::Sha512 { salt, user_salt }) => {
                    self.send(&proto::password(&sha512_password(password, &user_salt, salt))?)?;
                }
                // Vertica: an expired password (9), or one in its grace period (11, a warning)
                Backend::Auth(Auth::Other(9)) if self.vertica.is_some() => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Credentials,
                        "Vertica: the password has expired; change it on the server",
                    ));
                }
                Backend::Auth(Auth::Other(11)) if self.vertica.is_some() => {}
                Backend::ParameterStatus { name, value } if self.vertica.is_some() => {
                    self.note_parameter(&name, &value);
                }
                Backend::Auth(Auth::Sasl(mechanisms)) => {
                    if !mechanisms.iter().any(|m| m == SCRAM_SHA_256) {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Unsupported,
                            format!(
                                "PostgreSQL: the server offers SASL mechanisms bicraft does not use ({})",
                                mechanisms.join(", ")
                            ),
                        ));
                    }
                    let s = Scram::new()?;
                    self.send(&proto::sasl_initial(SCRAM_SHA_256, &s.client_first())?)?;
                    scram = Some(s);
                }
                Backend::Auth(Auth::SaslContinue(data)) => {
                    let s = scram
                        .as_mut()
                        .ok_or_else(|| protocol("a SASL message outside a SASL exchange"))?;
                    let fin = s.client_final(&data, password)?;
                    self.send(&proto::sasl_response(&fin)?)?;
                }
                Backend::Auth(Auth::SaslFinal(data)) => {
                    let s = scram
                        .as_ref()
                        .ok_or_else(|| protocol("a SASL message outside a SASL exchange"))?;
                    s.verify(&data)?;
                    scram_done = true;
                }
                Backend::Auth(Auth::Other(code)) => {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Unsupported,
                        format!(
                            "{}: the server asks for an authentication bicraft does not support \
                             (code {code}: Kerberos, GSSAPI or SSPI); use a password",
                            self.product
                        ),
                    ));
                }
                Backend::Error(e) => return Err(server_error(self.product, &e)),
                Backend::Notice(_) | Backend::NegotiateProtocol { .. } => {}
                other => return Err(protocol(format!("unexpected message during sign-in: {other:?}"))),
            }
        }
        Err(protocol("the sign-in did not finish"))
    }

    /// Keeps what a Vertica server says of its protocol: the version it runs (decimal) and
    /// whether complex types are on.
    fn note_parameter(&mut self, name: &str, value: &str) {
        if let Some(v) = &mut self.vertica {
            match name {
                "protocol_version" => v.version = value.trim().parse().unwrap_or(0),
                "request_complex_types" => v.complex_types = value.eq_ignore_ascii_case("on"),
                _ => {}
            }
        }
    }

    /// After `AuthenticationOk`: parameters, key data, then `ReadyForQuery`.
    fn wait_ready(&mut self) -> Result<(), ConnectError> {
        for _ in 0..10_000 {
            match self.next()? {
                Backend::ReadyForQuery(_) => return Ok(()),
                Backend::ParameterStatus { name, value } => {
                    self.note_parameter(&name, &value);
                    if name == "server_version" {
                        let major = value.split(|c: char| !c.is_ascii_digit()).next();
                        self.version = major.and_then(|v| v.parse().ok());
                    }
                    if name == "client_encoding" && !value.eq_ignore_ascii_case("UTF8") {
                        return Err(protocol(format!(
                            "the server kept the client encoding {value}, not UTF8"
                        )));
                    }
                }
                Backend::Error(e) => return Err(server_error(self.product, &e)),
                Backend::BackendKeyData(key) => self.cancel.key = key,
                Backend::Notice(_) | Backend::NegotiateProtocol { .. } => {}
                other => return Err(protocol(format!("unexpected message after sign-in: {other:?}"))),
            }
        }
        Err(protocol("the server sent too many startup messages"))
    }

    /// The data row in `self.buf` decoded for `rows` (each value in order): the body's framing
    /// error, else the row's own (a row of another width, a value over the cap, a value that
    /// does not decode: the first in order) or its values when `rows` keeps them.
    fn decode_row(
        &mut self,
        fields: &[Field],
        formats: &[i16],
        rows: &mut Rows<'_, '_>,
    ) -> Result<Decoded, ConnectError> {
        let mut values = Vec::new();
        let out: &mut dyn ValueWriter = match rows {
            Rows::Each(_) => {
                values.reserve(fields.len());
                &mut values
            }
            Rows::Columns(out) => &mut **out,
        };
        let read = Row {
            max_value: self.max_value,
            fields,
            formats,
        };
        let done = read.decode(&self.buf, out, &mut self.scratch)?;
        Ok(done.map(|()| matches!(rows, Rows::Each(_)).then_some(values)))
    }

    /// Reads to `ReadyForQuery` after an error, keeping the connection usable.
    fn drain<T>(&mut self, error: ConnectError) -> Result<T, ConnectError> {
        for _ in 0..1_000_000 {
            if let Backend::ReadyForQuery(_) = self.next()? {
                return Err(error);
            }
        }
        Err(protocol("the server did not finish its answer"))
    }

    /// Whether the connection waits for a statement outside a transaction (its last answer read
    /// to the end).
    pub fn is_idle(&self) -> bool {
        self.idle
    }

    /// Bounds how long a read or a write waits: `bound`, or the command timeout when `None`.
    pub fn bound_wait(&mut self, bound: Option<Duration>) -> Result<(), ConnectError> {
        let t = Some(bound.unwrap_or(self.command_timeout));
        let tcp = self.io.get_ref().tcp();
        tcp.set_read_timeout(t)
            .and_then(|()| tcp.set_write_timeout(t))
            .map_err(|e| io_error(&e))
    }

    /// Checks that an idle connection still answers: an empty query, whose answer is
    /// `EmptyQueryResponse` then `ReadyForQuery` outside a transaction. Anything else (a closed
    /// connection, the rest of an earlier answer) is an error, and the connection is not used.
    pub fn ping(&mut self) -> Result<(), ConnectError> {
        self.begin();
        self.send(&proto::query("")?)?;
        let mut empty = false;
        for _ in 0..64 {
            match self.next()? {
                Backend::EmptyQuery if !empty => empty = true,
                Backend::Notice(_) | Backend::ParameterStatus { .. } | Backend::Notification => {}
                Backend::ReadyForQuery(b'I') if empty => return Ok(()),
                other => {
                    return Err(protocol(format!(
                        "unexpected answer to an empty query: {other:?}"
                    )));
                }
            }
        }
        Err(protocol("the server did not answer an empty query"))
    }

    /// A simple query: the first result set (values in text format), at most `max_rows` rows
    /// (more is [`ConnectErrorKind::Limit`]; the connection is then not reused).
    pub fn simple_query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let mut out = ResultSet::default();
        let columns = self.simple_query_each(sql, max_rows, &mut out.keep())?;
        out.columns = columns;
        Ok(out)
    }

    /// [`Conn::simple_query`] handing each row to `sink` as it arrives: the columns.
    pub fn simple_query_each(
        &mut self,
        sql: &str,
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.simple_query_rows(sql, max_rows, Rows::Each(sink))
    }

    /// [`Conn::simple_query`] writing each value into its column as it arrives (G139): the
    /// columns.
    pub fn simple_query_columns(
        &mut self,
        sql: &str,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.simple_query_rows(sql, max_rows, Rows::Columns(out))
    }

    fn simple_query_rows(
        &mut self,
        sql: &str,
        max_rows: usize,
        mut rows: Rows<'_, '_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.begin();
        self.send(&proto::query(sql)?)?;
        let mut fields: Option<Vec<Field>> = None;
        let mut formats: Vec<i16> = Vec::new();
        let mut collecting = false;
        let mut columns: Vec<RemoteColumn> = Vec::new();
        let mut count = 0usize;
        let mut error: Option<ConnectError> = None;
        loop {
            let message = match self.next_reply(fields.is_some() && collecting)? {
                Reply::Message(m) => m,
                Reply::Row => {
                    let Some(f) = &fields else {
                        continue;
                    };
                    let row = self.decode_row(f, &formats, &mut rows)?;
                    if count >= max_rows {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("{}: the query returned more than {max_rows} rows", self.product),
                        ));
                    }
                    match row {
                        Ok(r) => {
                            count += 1;
                            rows.hand_over(&columns, r)?;
                        }
                        Err(e) if e.kind == ConnectErrorKind::DataSource => {
                            collecting = false;
                            error.get_or_insert(e);
                        }
                        Err(e) => return Err(e),
                    }
                    continue;
                }
            };
            match message {
                Backend::RowDescription(f) => {
                    if fields.is_none() {
                        formats = f.iter().map(|x| x.format).collect();
                        columns = f.iter().map(|x| types::column(&x.name, x.type_oid)).collect();
                        if let Rows::Columns(out) = &mut rows {
                            out.begin(&columns)?;
                        }
                        fields = Some(f);
                        collecting = true;
                    }
                }
                Backend::DataRow(_) => {}
                Backend::CommandComplete(_) => collecting = false,
                Backend::Error(e) => {
                    error.get_or_insert(server_error(self.product, &e));
                }
                Backend::ReadyForQuery(_) => break,
                Backend::Copy => return Err(protocol("COPY statements are not supported")),
                Backend::EmptyQuery
                | Backend::Notice(_)
                | Backend::ParameterStatus { .. }
                | Backend::Notification
                | Backend::BackendKeyData(_) => {}
                other => {
                    return Err(protocol(format!(
                        "unexpected message in a query's answer: {other:?}"
                    )));
                }
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        if fields.is_none() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                "PostgreSQL: the statement returned no rows",
            ));
        }
        Ok(columns)
    }

    /// The row description of `sql`, prepared as the unnamed statement with the types of
    /// `params` but not run; a statement taking more parameters is refused.
    pub fn describe(&mut self, sql: &str, params: &[Param]) -> Result<Vec<Field>, ConnectError> {
        self.begin();
        self.described(sql, params)
    }

    /// [`Conn::describe`] on the statement's running clock.
    fn described(&mut self, sql: &str, params: &[Param]) -> Result<Vec<Field>, ConnectError> {
        let mut msg = proto::parse(sql, params)?;
        msg.extend_from_slice(&proto::describe(b'S')?);
        msg.extend_from_slice(&proto::sync());
        self.send(&msg)?;
        let mut fields = None;
        let mut error = None;
        loop {
            match self.next()? {
                Backend::ParseComplete
                | Backend::Notice(_)
                | Backend::ParameterStatus { .. }
                | Backend::Notification => {}
                Backend::ParameterDescription(p) => {
                    if p.len() > params.len() {
                        error.get_or_insert(ConnectError::new(
                            ConnectErrorKind::Unsupported,
                            "PostgreSQL: the statement takes parameters",
                        ));
                    }
                }
                Backend::RowDescription(f) => fields = Some(f),
                Backend::NoData => fields = Some(Vec::new()),
                Backend::Error(e) => {
                    error.get_or_insert(server_error(self.product, &e));
                }
                Backend::ReadyForQuery(_) => break,
                other => {
                    return Err(protocol(format!(
                        "unexpected message in a description: {other:?}"
                    )));
                }
            }
        }
        if let Some(e) = error {
            return Err(e);
        }
        fields.ok_or_else(|| protocol("the server did not describe the statement"))
    }

    /// An extended query: `sql` described, then run with each column in binary format when
    /// BIcraft reads that type's binary form; at most `max_rows` rows (more is
    /// [`ConnectErrorKind::Limit`]; the connection is then not reused).
    ///
    /// `Execute` asks for every row and the cap is counted here: a row count in `Execute` tells
    /// the server the portal may be suspended, and PostgreSQL then never plans the query in
    /// parallel (its documentation, *When Can Parallel Query Be Used?*).
    ///
    /// `params` are bound to the statement's `$1`, `$2`…, their values sent apart from its text.
    pub fn extended_query(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
    ) -> Result<ResultSet, ConnectError> {
        let mut out = ResultSet::default();
        let columns = self.extended_query_each(sql, params, max_rows, &mut out.keep())?;
        out.columns = columns;
        Ok(out)
    }

    /// [`Conn::extended_query`] handing each row to `sink` as it arrives: the columns.
    pub fn extended_query_each(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.extended_query_rows(sql, params, max_rows, Rows::Each(sink))
    }

    /// [`Conn::extended_query`] writing each value into its column as it arrives (G139): the
    /// columns.
    pub fn extended_query_columns(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.extended_query_rows(sql, params, max_rows, Rows::Columns(out))
    }

    fn extended_query_rows(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        mut rows: Rows<'_, '_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.begin();
        let fields = self.described(sql, params)?;
        let formats: Vec<i16> = fields
            .iter()
            .map(|f| i16::from(!self.text_results && types::binary(f.type_oid)))
            .collect();
        // (parsed again: between two of its messages a pooler may give the connection to somebody else, whose
        // unnamed statement would be the one that runs)
        let mut msg = proto::parse(sql, params)?;
        msg.extend_from_slice(&proto::bind(params, &formats)?);
        msg.extend_from_slice(&proto::execute(0)?);
        msg.extend_from_slice(&proto::sync());
        self.send(&msg)?;
        let columns: Vec<RemoteColumn> = fields
            .iter()
            .map(|f| types::column(&f.name, f.type_oid))
            .collect();
        if let Rows::Columns(out) = &mut rows {
            out.begin(&columns)?;
        }
        let mut answer = Answer {
            row: Row {
                max_value: self.max_value,
                fields: &fields,
                formats: &formats,
            },
            max_rows,
            count: 0,
            error: None,
        };
        let mut done = false;
        while !done {
            let alone = !matches!(rows, Rows::Columns(_)) || answer.count < READ_ALONE;
            if let (false, Rows::Columns(out)) = (alone, &mut rows) {
                self.rows_on_threads(&mut answer, out)?;
                break;
            }
            let message = match self.next_reply(answer.error.is_none())? {
                Reply::Message(m) => m,
                Reply::Row => {
                    let row = self.decode_row(&fields, &formats, &mut rows)?;
                    if answer.count >= max_rows {
                        return Err(self.too_many(max_rows));
                    }
                    match row {
                        Ok(r) => {
                            answer.count += 1;
                            rows.hand_over(&columns, r)?;
                        }
                        Err(e) if e.kind == ConnectErrorKind::DataSource => answer.error = Some(e),
                        Err(e) => return Err(e),
                    }
                    continue;
                }
            };
            done = self.other_message(message, &mut answer)?;
        }
        match answer.error {
            Some(e) => Err(e),
            None => Ok(columns),
        }
    }

    fn too_many(&self, max_rows: usize) -> ConnectError {
        ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{}: the query returned more than {max_rows} rows", self.product),
        )
    }

    /// A message of an answer that is no row; `true` for its last one.
    fn other_message(&mut self, message: Backend, answer: &mut Answer<'_>) -> Result<bool, ConnectError> {
        match message {
            Backend::ParseComplete
            | Backend::BindComplete
            | Backend::CommandComplete(_)
            | Backend::EmptyQuery
            | Backend::Notice(_)
            | Backend::ParameterStatus { .. }
            | Backend::Notification
            | Backend::DataRow(_) => {}
            Backend::PortalSuspended => {
                let e = self.too_many(answer.max_rows);
                return self.drain(e);
            }
            Backend::Error(e) => {
                answer.error.get_or_insert_with(|| server_error(self.product, &e));
            }
            Backend::ReadyForQuery(_) => return Ok(true),
            Backend::Copy => return Err(protocol("COPY statements are not supported")),
            other => {
                return Err(protocol(format!(
                    "unexpected message in a query's answer: {other:?}"
                )));
            }
        }
        Ok(false)
    }

    /// Reads the rest of an answer of many rows: this thread takes the rows from the server, others decode
    /// them. The chunks, the errors and which comes first are those of [`Conn::extended_query_rows`].
    fn rows_on_threads(
        &mut self,
        answer: &mut Answer<'_>,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let row = answer.row;
        let maker = out.maker();
        let decode = |batch: &Batch| {
            std::panic::catch_unwind(AssertUnwindSafe(|| batch.decode(&maker, row)))
                .unwrap_or_else(|_| Err(stopped()))
        };
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get() / 2)
            .clamp(1, 4);
        let (work, given) = sync_channel::<(usize, Batch)>(threads);
        let given = Mutex::new(given);
        std::thread::scope(|scope| {
            let (made, done) = channel();
            let (decode, given) = (&decode, &given);
            let started = (0..threads)
                .filter_map(|_| {
                    let made = made.clone();
                    let one = move || {
                        loop {
                            let next = given.lock().unwrap_or_else(PoisonError::into_inner).recv();
                            let Ok((at, batch)) = next else { return };
                            if made.send((at, decode(&batch))).is_err() {
                                return;
                            }
                        }
                    };
                    let thread = std::thread::Builder::new().name("bicraft-rows".into());
                    bicraft_env::threads::let_go_in(scope, thread, one).ok()
                })
                .count();
            drop(made);
            let mut decoders = Decoders {
                work: (started > 0).then_some(work),
                done,
                here: decode,
                given: 0,
                handed: 0,
                ahead: BTreeMap::new(),
                most: threads.saturating_add(1),
            };
            let mut batch = Batch::default();
            // an error of a row stops the rows, not the answer, which is read to its end
            let failed = |r: Result<(), ConnectError>, answer: &mut Answer<'_>| match r {
                Err(e) if e.kind == ConnectErrorKind::DataSource => {
                    answer.error.get_or_insert(e);
                    Ok(())
                }
                r => r,
            };
            loop {
                let reply = self.next_reply(answer.error.is_none())?;
                let over = matches!(reply, Reply::Row) && answer.count >= answer.max_rows;
                if matches!(reply, Reply::Row) && !over {
                    answer.count += 1;
                    batch.push(&self.buf);
                    if batch.is_full() {
                        failed(decoders.give(std::mem::take(&mut batch), out), answer)?;
                    }
                    continue;
                }
                // what the rows before it say comes first
                if answer.error.is_none() {
                    let given = decoders.give(std::mem::take(&mut batch), out);
                    failed(given.and_then(|()| decoders.hand_over(0, out)), answer)?;
                }
                match reply {
                    Reply::Row if answer.error.is_none() => return Err(self.too_many(answer.max_rows)),
                    Reply::Row => {}
                    Reply::Message(m) => {
                        if self.other_message(m, answer)? {
                            return Ok(());
                        }
                    }
                }
            }
        })
    }
}

/// A range of a table's pages, read by [`Conn::range`].
pub(crate) struct Range<'a> {
    pub(crate) statement: &'a str,
    /// The columns of its rows, as the whole statement was described.
    pub(crate) fields: &'a [Field],
    /// When the read of the whole table began: the command timeout is the table's.
    pub(crate) begun: Instant,
    pub(crate) stop: &'a AtomicBool,
}

/// Bytes of rows past which a chunk is handed over before it is full: long texts do not pile up.
const CHUNK_BYTES: usize = 16 << 20;

impl Conn {
    /// Another handle of the connection's socket.
    pub(crate) fn socket(&self) -> Option<TcpStream> {
        self.io.get_ref().tcp().try_clone().ok()
    }

    /// The columns of the rows of `sql`, and those as the load knows them.
    pub(crate) fn columns_of(&mut self, sql: &str) -> Result<(Vec<Field>, Vec<RemoteColumn>), ConnectError> {
        let fields = self.describe(sql, &[])?;
        let columns = fields
            .iter()
            .map(|f| types::column(&f.name, f.type_oid))
            .collect();
        Ok((fields, columns))
    }

    /// Reads the rows of a range, values in binary format, each decoded where the socket left it, and gives
    /// their chunks. After an error the connection is in the middle of an answer.
    pub(crate) fn range(
        &mut self,
        range: &Range<'_>,
        maker: &ChunkMaker,
        give: &mut dyn FnMut(MadeChunks) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let left = self.command_timeout.saturating_sub(range.begun.elapsed());
        self.io.get_mut().timed().start(left);
        let formats: Vec<i16> = range
            .fields
            .iter()
            .map(|f| i16::from(types::binary(f.type_oid)))
            .collect();
        let mut msg = proto::parse(range.statement, &[])?;
        msg.extend_from_slice(&proto::bind(&[], &formats)?);
        msg.extend_from_slice(&proto::execute(0)?);
        msg.extend_from_slice(&proto::sync());
        self.send(&msg)?;
        let row = Row {
            max_value: self.max_value,
            fields: range.fields,
            formats: &formats,
        };
        let mut answer = Answer {
            row,
            max_rows: usize::MAX,
            count: 0,
            error: None,
        };
        let mut scratch = String::new();
        maker.each(give, |out| {
            let mut bytes = 0usize;
            loop {
                // the rows whole in the buffer, without a copy
                while let Some(body) = proto::buffered_row(self.io.buffer()) {
                    let used = body.len();
                    row.decode(body, out, &mut scratch)??;
                    out.end_row()?;
                    self.io.consume(used.saturating_add(proto::HEAD));
                    bytes = bytes.saturating_add(used);
                }
                if range.stop.load(Ordering::Relaxed) {
                    return Err(stopped());
                }
                if bytes > CHUNK_BYTES {
                    out.hand_over()?;
                    bytes = 0;
                }
                match self.next_reply(true)? {
                    Reply::Row => {
                        row.decode(&self.buf, out, &mut scratch)??;
                        out.end_row()?;
                        bytes = bytes.saturating_add(self.buf.len());
                    }
                    Reply::Message(m) => {
                        let done = self.other_message(m, &mut answer)?;
                        if let Some(e) = answer.error.take() {
                            return Err(e);
                        }
                        if done {
                            return Ok(());
                        }
                    }
                }
            }
        })
    }
}

/// The answer to a query while it is read.
struct Answer<'f> {
    row: Row<'f>,
    max_rows: usize,
    /// Rows so far.
    count: usize,
    error: Option<ConnectError>,
}

/// How the values of a data row are read.
#[derive(Clone, Copy)]
struct Row<'f> {
    max_value: usize,
    fields: &'f [Field],
    formats: &'f [i16],
}

impl Row<'_> {
    /// Writes the values of the data row `body` to `out`; the outer error ends the read, the inner one
    /// is the row's.
    fn decode(
        self,
        body: &[u8],
        out: &mut dyn ValueWriter,
        scratch: &mut String,
    ) -> Result<Result<(), ConnectError>, ConnectError> {
        let mut count = 0usize;
        let mut first: Option<ConnectError> = None;
        proto::data_row(body, &mut |v| {
            let at = count;
            count = count.saturating_add(1);
            if first.is_some() {
                return;
            }
            let (Some(f), Some(fmt)) = (self.fields.get(at), self.formats.get(at)) else {
                return;
            };
            if let Err(e) = decode_value(self.max_value, f, *fmt, v, out, scratch) {
                first = Some(e);
            }
        })?;
        if count != self.fields.len() {
            return Ok(Err(protocol("a row does not have its description's columns")));
        }
        Ok(first.map_or(Ok(()), Err))
    }
}

/// Data rows as the server sent them, one after the other, decoded together.
#[derive(Default)]
struct Batch {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

/// Rows and bytes of a full [`Batch`].
const BATCH_ROWS: usize = CHUNK_ROWS;
const BATCH_BYTES: usize = 4 << 20;
/// Rows read before threads are started for those that follow.
const READ_ALONE: usize = CHUNK_ROWS;

impl Batch {
    fn push(&mut self, body: &[u8]) {
        self.bytes.extend_from_slice(body);
        self.ends.push(self.bytes.len());
    }

    fn is_full(&self) -> bool {
        self.ends.len() >= BATCH_ROWS || self.bytes.len() >= BATCH_BYTES
    }

    fn decode(&self, maker: &ChunkMaker, row: Row<'_>) -> Result<MadeChunks, ConnectError> {
        maker.make(self.ends.len(), |out| {
            let mut scratch = String::new();
            let mut from = 0usize;
            for &to in &self.ends {
                let body = self
                    .bytes
                    .get(from..to)
                    .ok_or_else(|| protocol("a row out of its batch"))?;
                row.decode(body, out, &mut scratch)??;
                out.end_row()?;
                from = to;
            }
            Ok(())
        })
    }
}

/// The threads that decode the batches of an answer, and the batches they have.
struct Decoders<'w> {
    /// `None`: no thread started, each batch is decoded when it is given.
    work: Option<SyncSender<(usize, Batch)>>,
    done: Receiver<(usize, Result<MadeChunks, ConnectError>)>,
    here: &'w dyn Fn(&Batch) -> Result<MadeChunks, ConnectError>,
    /// Batches given, handed over, and made before the one that is next.
    given: usize,
    handed: usize,
    ahead: BTreeMap<usize, Result<MadeChunks, ConnectError>>,
    most: usize,
}

impl Decoders<'_> {
    /// Gives `batch` to a thread, then hands over the chunks made, in the rows' order, waiting while too
    /// many batches are on their way.
    fn give(&mut self, batch: Batch, out: &mut ColumnChunks<'_>) -> Result<(), ConnectError> {
        if batch.ends.is_empty() {
            return Ok(());
        }
        let at = self.given;
        self.given = at.saturating_add(1);
        match &self.work {
            Some(work) => work.send((at, batch)).map_err(|_| stopped())?,
            None => {
                self.ahead.insert(at, (self.here)(&batch));
            }
        }
        self.hand_over(self.most, out)
    }

    /// Hands over until at most `left` batches are on their way.
    fn hand_over(&mut self, left: usize, out: &mut ColumnChunks<'_>) -> Result<(), ConnectError> {
        loop {
            while let Ok((at, made)) = self.done.try_recv() {
                self.ahead.insert(at, made);
            }
            if let Some(made) = self.ahead.remove(&self.handed) {
                self.handed = self.handed.saturating_add(1);
                out.hand_made(made?)?;
            } else if self.given.saturating_sub(self.handed) > left {
                let (at, made) = self.done.recv().map_err(|_| stopped())?;
                self.ahead.insert(at, made);
            } else {
                return Ok(());
            }
        }
    }
}

pub(crate) fn stopped() -> ConnectError {
    protocol("a thread that decodes the rows stopped")
}

/// One value of column `f` in format `fmt` (`None`: NULL) written to `out`: a value over the
/// cap, or one that does not decode, is the row's error.
fn decode_value(
    max_value: usize,
    f: &Field,
    fmt: i16,
    v: Option<&[u8]>,
    out: &mut dyn ValueWriter,
    scratch: &mut String,
) -> Result<(), ConnectError> {
    match v {
        None => {
            out.value(RemoteValue::Null);
            Ok(())
        }
        Some(b) if b.len() > max_value => Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!(
                "PostgreSQL: a value of column `{}` is larger than the cap",
                f.name
            ),
        )),
        Some(b) => types::decode_into(f.type_oid, fmt, b, out, scratch).map_err(|e| {
            ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("PostgreSQL: {e} (column `{}`)", f.name),
            )
        }),
    }
}

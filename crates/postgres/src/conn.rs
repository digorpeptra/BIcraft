//! One connection (PostgreSQL documentation, "Message Flow"): TCP, `SSLRequest` and the TLS
//! handshake, the startup message, authentication, then queries: simple queries (`Query`, values
//! in text format) for navigation and native SQL, and extended queries (`Parse`, `Describe`,
//! `Bind`, `Execute`, `Sync`, values in binary format where BIcraft reads it) for folded
//! queries.

use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth::{SCRAM_SHA_256, Scram, md5_password};
use crate::proto::{self, Auth, Backend, Field, ServerError, io_error, protocol};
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
}

enum Inner {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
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

/// An open, authenticated connection.
pub struct Conn {
    io: BufReader<Inner>,
    max_message: usize,
    max_value: usize,
}

/// The first result set of a query.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<RemoteValue>>,
}

fn network(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "PostgreSQL: …"); a
/// refused sign-in (SQLSTATE class 28) is a credentials error.
pub fn server_error(e: &ServerError) -> ConnectError {
    let kind = if e.code.starts_with("28") {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    let mut text = format!("PostgreSQL: {}: {}", e.code, e.message);
    if !e.detail.is_empty() {
        text.push_str(&format!(" ({})", e.detail));
    }
    ConnectError::new(kind, text)
}

fn tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ConnectError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| network(format!("PostgreSQL: cannot resolve `{host}` ({e})")))?
        .take(16)
        .collect();
    let mut last = None;
    for a in &addrs {
        match TcpStream::connect_timeout(a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(network(match last {
        Some(e) => format!("PostgreSQL: cannot connect to {host}:{port} ({e})"),
        None => format!("PostgreSQL: `{host}` has no address"),
    }))
}

/// `SSLRequest`, then the TLS handshake on the bare stream.
fn start_tls(mut tcp: TcpStream, config: Arc<ClientConfig>, host: &str) -> Result<Inner, ConnectError> {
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
    let name = ServerName::try_from(host.to_string()).map_err(|_| {
        ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("PostgreSQL: `{host}` is not a host name"),
        )
    })?;
    let conn = ClientConnection::new(config, name).map_err(|e| crate::tls::tls_error(&e))?;
    let mut stream = StreamOwned::new(conn, tcp);
    for _ in 0..64 {
        if !stream.conn.is_handshaking() {
            return Ok(Inner::Tls(Box::new(stream)));
        }
        stream.conn.complete_io(&mut stream.sock).map_err(|e| {
            match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
                Some(t) => crate::tls::tls_error(t),
                None => io_error(&e),
            }
        })?;
    }
    Err(protocol("the TLS handshake did not finish"))
}

/// Connects and authenticates.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let tcp = tcp(t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let timeouts = tcp.try_clone().map_err(|e| io_error(&e))?;
    let encrypted = t.tls.is_some();
    let inner = match &t.tls {
        Some(c) => start_tls(tcp, Arc::clone(c), t.host)?,
        None => Inner::Plain(tcp),
    };
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, inner),
        max_message: t.max_message,
        max_value: t.max_value,
    };
    c.send(&proto::startup(&[
        ("user", t.user),
        ("database", t.database),
        ("client_encoding", "UTF8"),
        ("DateStyle", "ISO, MDY"),
        ("bytea_output", "hex"),
        ("extra_float_digits", "3"),
        ("application_name", "bicraft"),
    ])?)?;
    c.authenticate(t.user, t.password, encrypted)?;
    timeouts
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| timeouts.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.io.get_mut().write_all(&proto::terminate());
        let _ = self.io.get_mut().flush();
    }
}

impl Conn {
    fn send(&mut self, bytes: &[u8]) -> Result<(), ConnectError> {
        let w = self.io.get_mut();
        w.write_all(bytes)
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))
    }

    fn next(&mut self) -> Result<Backend, ConnectError> {
        let m = proto::read_message(&mut self.io, self.max_message)?;
        Backend::parse(&m)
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
                            "PostgreSQL: the server asks for the password in clear text over an \
                             unencrypted connection; bicraft does not send it",
                        ));
                    }
                    self.send(&proto::password(password)?)?;
                }
                Backend::Auth(Auth::Md5(salt)) => {
                    self.send(&proto::password(&md5_password(user, password, salt))?)?;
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
                            "PostgreSQL: the server asks for an authentication bicraft does not support \
                             (code {code}: Kerberos, GSSAPI or SSPI); use a password"
                        ),
                    ));
                }
                Backend::Error(e) => return Err(server_error(&e)),
                Backend::Notice(_) | Backend::NegotiateProtocol { .. } => {}
                other => return Err(protocol(format!("unexpected message during sign-in: {other:?}"))),
            }
        }
        Err(protocol("the sign-in did not finish"))
    }

    /// After `AuthenticationOk`: parameters, key data, then `ReadyForQuery`.
    fn wait_ready(&mut self) -> Result<(), ConnectError> {
        for _ in 0..10_000 {
            match self.next()? {
                Backend::ReadyForQuery(_) => return Ok(()),
                Backend::ParameterStatus { name, value } => {
                    if name == "client_encoding" && !value.eq_ignore_ascii_case("UTF8") {
                        return Err(protocol(format!(
                            "the server kept the client encoding {value}, not UTF8"
                        )));
                    }
                }
                Backend::Error(e) => return Err(server_error(&e)),
                Backend::BackendKeyData | Backend::Notice(_) | Backend::NegotiateProtocol { .. } => {}
                other => return Err(protocol(format!("unexpected message after sign-in: {other:?}"))),
            }
        }
        Err(protocol("the server sent too many startup messages"))
    }

    fn decode_row(
        &self,
        fields: &[Field],
        formats: &[i16],
        values: Vec<Option<Vec<u8>>>,
    ) -> Result<Vec<RemoteValue>, ConnectError> {
        if values.len() != fields.len() {
            return Err(protocol("a row does not have its description's columns"));
        }
        values
            .into_iter()
            .zip(fields)
            .zip(formats)
            .map(|((v, f), fmt)| match v {
                None => Ok(RemoteValue::Null),
                Some(b) if b.len() > self.max_value => Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!(
                        "PostgreSQL: a value of column `{}` is larger than the cap",
                        f.name
                    ),
                )),
                Some(b) => types::decode(f.type_oid, *fmt, &b).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("PostgreSQL: {e} (column `{}`)", f.name),
                    )
                }),
            })
            .collect()
    }

    /// Reads to `ReadyForQuery` after an error, keeping the connection usable.
    fn drain(&mut self, error: ConnectError) -> Result<ResultSet, ConnectError> {
        for _ in 0..1_000_000 {
            if let Backend::ReadyForQuery(_) = self.next()? {
                return Err(error);
            }
        }
        Err(protocol("the server did not finish its answer"))
    }

    /// A simple query: the first result set (values in text format), at most `max_rows` rows
    /// (more is [`ConnectErrorKind::Limit`]; the connection is then not reused).
    pub fn simple_query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        self.send(&proto::query(sql)?)?;
        let mut fields: Option<Vec<Field>> = None;
        let mut formats: Vec<i16> = Vec::new();
        let mut collecting = false;
        let mut out = ResultSet::default();
        let mut error: Option<ConnectError> = None;
        loop {
            match self.next()? {
                Backend::RowDescription(f) => {
                    if fields.is_none() {
                        formats = f.iter().map(|x| x.format).collect();
                        out.columns = f.iter().map(|x| types::column(&x.name, x.type_oid)).collect();
                        fields = Some(f);
                        collecting = true;
                    }
                }
                Backend::DataRow(values) => {
                    if collecting && let Some(f) = &fields {
                        if out.rows.len() >= max_rows {
                            return Err(ConnectError::new(
                                ConnectErrorKind::Limit,
                                format!("PostgreSQL: the query returned more than {max_rows} rows"),
                            ));
                        }
                        let row = self.decode_row(f, &formats, values);
                        match row {
                            Ok(r) => out.rows.push(r),
                            Err(e) if e.kind == ConnectErrorKind::DataSource => {
                                collecting = false;
                                error.get_or_insert(e);
                            }
                            Err(e) => return Err(e),
                        }
                    }
                }
                Backend::CommandComplete(_) => collecting = false,
                Backend::Error(e) => {
                    error.get_or_insert(server_error(&e));
                }
                Backend::ReadyForQuery(_) => break,
                Backend::Copy => return Err(protocol("COPY statements are not supported")),
                Backend::EmptyQuery
                | Backend::Notice(_)
                | Backend::ParameterStatus { .. }
                | Backend::Notification
                | Backend::BackendKeyData => {}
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
        Ok(out)
    }

    /// The row description of `sql`, prepared as the unnamed statement but not run.
    pub fn describe(&mut self, sql: &str) -> Result<Vec<Field>, ConnectError> {
        let mut msg = proto::parse(sql)?;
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
                    if !p.is_empty() {
                        error.get_or_insert(ConnectError::new(
                            ConnectErrorKind::Unsupported,
                            "PostgreSQL: the statement takes parameters",
                        ));
                    }
                }
                Backend::RowDescription(f) => fields = Some(f),
                Backend::NoData => fields = Some(Vec::new()),
                Backend::Error(e) => {
                    error.get_or_insert(server_error(&e));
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
    /// [`ConnectErrorKind::Limit`]).
    pub fn extended_query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let fields = self.describe(sql)?;
        let formats: Vec<i16> = fields
            .iter()
            .map(|f| i16::from(types::binary(f.type_oid)))
            .collect();
        let limit = max_rows
            .checked_add(1)
            .and_then(|n| i32::try_from(n).ok())
            .unwrap_or(0);
        let mut msg = proto::bind(&formats)?;
        msg.extend_from_slice(&proto::execute(limit)?);
        msg.extend_from_slice(&proto::sync());
        self.send(&msg)?;
        let mut out = ResultSet {
            columns: fields
                .iter()
                .map(|f| types::column(&f.name, f.type_oid))
                .collect(),
            rows: Vec::new(),
        };
        let mut error = None;
        loop {
            match self.next()? {
                Backend::BindComplete
                | Backend::CommandComplete(_)
                | Backend::EmptyQuery
                | Backend::Notice(_)
                | Backend::ParameterStatus { .. }
                | Backend::Notification => {}
                Backend::DataRow(values) => {
                    if error.is_some() {
                        continue;
                    }
                    if out.rows.len() >= max_rows {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("PostgreSQL: the query returned more than {max_rows} rows"),
                        ));
                    }
                    match self.decode_row(&fields, &formats, values) {
                        Ok(r) => out.rows.push(r),
                        Err(e) if e.kind == ConnectErrorKind::DataSource => error = Some(e),
                        Err(e) => return Err(e),
                    }
                }
                Backend::PortalSuspended => {
                    let e = ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("PostgreSQL: the query returned more than {max_rows} rows"),
                    );
                    return self.drain(e);
                }
                Backend::Error(e) => {
                    error.get_or_insert(server_error(&e));
                }
                Backend::ReadyForQuery(_) => break,
                Backend::Copy => return Err(protocol("COPY statements are not supported")),
                other => {
                    return Err(protocol(format!(
                        "unexpected message in a query's answer: {other:?}"
                    )));
                }
            }
        }
        match error {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }
}

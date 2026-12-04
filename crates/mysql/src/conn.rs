//! One connection (MySQL Source Code Documentation, *Connection Phase* and *Command Phase*):
//! TCP, the server's handshake, `SSLRequest` and the TLS handshake, the handshake response and
//! the sign-in exchange (authentication switches and `caching_sha2_password`'s fast and full
//! paths), then `COM_QUERY` statements answered as text result sets.

use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth;
use crate::proto::{self, Column, ServerError, cap, io_error, protocol};
use crate::types::{self, Kind, ReadOptions};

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
    pub max_packet: usize,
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
    seq: u8,
    max_packet: usize,
    max_value: usize,
}

/// The first result set of a statement.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<RemoteValue>>,
}

/// Receives each row of a statement's first result set as it arrives, with the set's columns.
/// An error it returns stops the read; the connection is then in the middle of an answer and
/// must not be reused.
pub type RowSink<'a> = &'a mut dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError>;

fn network(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "MySQL: …"); a refused
/// sign-in (SQLSTATE class 28, error 1045) is a credentials error.
pub fn server_error(e: &ServerError) -> ConnectError {
    let kind = if e.state.starts_with("28") || e.code == 1045 {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    ConnectError::new(kind, format!("MySQL: {} ({}): {}", e.code, e.state, e.message))
}

fn tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ConnectError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| network(format!("MySQL: cannot resolve `{host}` ({e})")))?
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
        Some(e) => format!("MySQL: cannot connect to {host}:{port} ({e})"),
        None => format!("MySQL: `{host}` has no address"),
    }))
}

/// The TLS handshake on the bare stream, after `SSLRequest` was sent.
fn start_tls(tcp: TcpStream, config: Arc<ClientConfig>, host: &str) -> Result<Inner, ConnectError> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| {
        ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("MySQL: `{host}` is not a host name"),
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

/// The capabilities BIcraft asks for, among the server's. `LOCAL_FILES` is never asked for: the
/// server could otherwise ask for a local file.
const WANTED: u32 = cap::LONG_PASSWORD
    | cap::LONG_FLAG
    | cap::CONNECT_WITH_DB
    | cap::PROTOCOL_41
    | cap::TRANSACTIONS
    | cap::SECURE_CONNECTION
    | cap::MULTI_STATEMENTS
    | cap::MULTI_RESULTS
    | cap::PLUGIN_AUTH
    | cap::PLUGIN_AUTH_LENENC_CLIENT_DATA;

/// Connects and authenticates.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let tcp = tcp(t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let timeouts = tcp.try_clone().map_err(|e| io_error(&e))?;
    let mut tcp = tcp;
    let mut seq = 0u8;
    // read unbuffered: nothing after the handshake may be taken from the stream before TLS
    let hello = proto::read_packet(&mut tcp, &mut seq, t.max_packet.min(1 << 16))?;
    if hello.first() == Some(&0xFF) {
        return Err(server_error(&proto::parse_err(&hello)?));
    }
    let hs = proto::parse_handshake(&hello)?;
    let required = cap::PROTOCOL_41 | cap::SECURE_CONNECTION | cap::PLUGIN_AUTH;
    if hs.capabilities & required != required {
        return Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!(
                "MySQL: the server ({}) is too old: bicraft needs MySQL 5.5 or later",
                hs.server_version
            ),
        ));
    }
    let mut caps = WANTED & hs.capabilities;
    let encrypted = t.tls.is_some();
    let inner = match &t.tls {
        Some(config) => {
            if hs.capabilities & cap::SSL == 0 {
                return Err(network(
                    "MySQL: the server does not accept encrypted connections; bicraft connects only \
                     with encryption unless BICRAFT_MYSQL_ENCRYPT=0 turns it off",
                ));
            }
            caps |= cap::SSL;
            tcp.write_all(&proto::frame(&proto::ssl_request(caps), &mut seq))
                .map_err(|e| io_error(&e))?;
            // the next bytes go to the TLS layer, which refuses anything but a handshake record
            start_tls(tcp, Arc::clone(config), t.host)?
        }
        None => Inner::Plain(tcp),
    };
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, inner),
        seq,
        max_packet: t.max_packet,
        max_value: t.max_value,
    };
    let plugin = if hs.plugin.is_empty() {
        auth::NATIVE.to_string()
    } else {
        hs.plugin.clone()
    };
    // a method BIcraft does not answer gets an empty answer; the server then switches methods
    // or refuses
    let first = auth::answer(&plugin, t.password, &hs.nonce, encrypted).unwrap_or_default();
    c.send(&proto::handshake_response(
        caps, t.user, &first, t.database, &plugin,
    )?)?;
    c.authenticate(t.password, plugin, encrypted)?;
    timeouts
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| timeouts.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

impl Drop for Conn {
    fn drop(&mut self) {
        let mut seq = 0;
        let _ = self
            .io
            .get_mut()
            .write_all(&proto::frame(&[proto::COM_QUIT], &mut seq));
        let _ = self.io.get_mut().flush();
    }
}

impl Conn {
    fn send(&mut self, payload: &[u8]) -> Result<(), ConnectError> {
        let bytes = proto::frame(payload, &mut self.seq);
        let w = self.io.get_mut();
        w.write_all(&bytes)
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))
    }

    fn read(&mut self) -> Result<Vec<u8>, ConnectError> {
        proto::read_packet(&mut self.io, &mut self.seq, self.max_packet)
    }

    fn authenticate(
        &mut self,
        password: &str,
        mut plugin: String,
        encrypted: bool,
    ) -> Result<(), ConnectError> {
        // a sign-in takes a few packets; a server that keeps asking is refused
        for _ in 0..16 {
            let p = self.read()?;
            match p.first() {
                Some(0x00) => return Ok(()),
                Some(0xFF) => return Err(server_error(&proto::parse_err(&p)?)),
                Some(0xFE) => {
                    // an authentication switch: the method and its nonce
                    let mut r = proto::Rd(p.get(1..).unwrap_or_default());
                    plugin = String::from_utf8_lossy(r.nul_bytes()).chars().take(64).collect();
                    let mut nonce = r.rest().to_vec();
                    if nonce.last() == Some(&0) {
                        nonce.pop();
                    }
                    let Some(a) = auth::answer(&plugin, password, &nonce, encrypted) else {
                        return Err(refused_method(&plugin, encrypted));
                    };
                    self.send(&a)?;
                }
                Some(0x01) if plugin == auth::CACHING_SHA2 => match p.get(1..) {
                    // fast path: the OK follows
                    Some([3]) => {}
                    // full path: the password itself, inside TLS only
                    Some([4]) => {
                        if !encrypted {
                            return Err(ConnectError::new(
                                ConnectErrorKind::Credentials,
                                "MySQL: the server asks for the password itself (caching_sha2_password's full \
                                 authentication) over an unencrypted connection; bicraft sends it only over TLS. \
                                 Turn encryption on, or sign in once with another client so the server caches the user",
                            ));
                        }
                        self.send(&auth::clear(password))?;
                    }
                    _ => return Err(protocol("an unexpected caching_sha2_password message")),
                },
                Some(0x01) => {
                    return Err(protocol(format!(
                        "an unexpected authentication message for {plugin}"
                    )));
                }
                _ => return Err(protocol("an unexpected packet during sign-in")),
            }
        }
        Err(protocol("the sign-in did not finish"))
    }

    fn decode_row(
        &self,
        columns: &[Column],
        kinds: &[Kind],
        p: &[u8],
    ) -> Result<Vec<RemoteValue>, ConnectError> {
        let values = proto::parse_row(p, columns.len())?;
        values
            .into_iter()
            .zip(columns.iter().zip(kinds))
            .map(|(v, (c, k))| match v {
                None => Ok(RemoteValue::Null),
                Some(b) if b.len() > self.max_value => Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("MySQL: a value of column `{}` is larger than the cap", c.name),
                )),
                Some(b) => types::decode(*k, b).map_err(|e| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        format!("MySQL: {e} (column `{}`)", c.name),
                    )
                }),
            })
            .collect()
    }

    /// Runs `sql` (one statement or several): the first result set, at most `max_rows` rows (more
    /// is [`ConnectErrorKind::Limit`]; the connection is then not reused). A statement without
    /// a result set is skipped; an error ends the answer.
    pub fn query(&mut self, sql: &str, max_rows: usize, o: ReadOptions) -> Result<ResultSet, ConnectError> {
        let mut rows = Vec::new();
        let columns = self.query_each(sql, max_rows, o, &mut |_, row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(ResultSet { columns, rows })
    }

    /// [`Conn::query`] handing each row of the first result set to `sink` as it arrives: its
    /// columns.
    pub fn query_each(
        &mut self,
        sql: &str,
        max_rows: usize,
        o: ReadOptions,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.seq = 0;
        self.send(&proto::query(sql))?;
        let mut out: Option<Vec<RemoteColumn>> = None;
        let mut error: Option<ConnectError> = None;
        // each result: an OK, an error, or a result set; SERVER_MORE_RESULTS_EXISTS chains them
        for _ in 0..100_000 {
            let p = self.read()?;
            let more = match p.first() {
                Some(0x00) => proto::status(&p) & proto::MORE_RESULTS != 0,
                Some(0xFF) => {
                    error.get_or_insert(server_error(&proto::parse_err(&p)?));
                    false
                }
                Some(0xFB) => {
                    return Err(protocol(
                        "the server asked for a local file (LOAD DATA LOCAL), which bicraft never sends",
                    ));
                }
                Some(_) => {
                    let count = proto::Rd(&p)
                        .lenenc()?
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| (1..=4096).contains(n))
                        .ok_or_else(|| protocol("a result set with an invalid column count"))?;
                    let keep = out.is_none() && error.is_none();
                    let r = self.result_set(count, max_rows, keep, o, &mut *sink)?;
                    match r {
                        (Ok(set), more) => {
                            if keep {
                                out = Some(set);
                            }
                            more
                        }
                        (Err(e), more) => {
                            error.get_or_insert(e);
                            more
                        }
                    }
                }
                None => return Err(protocol("an empty packet")),
            };
            if !more {
                if let Some(e) = error {
                    return Err(e);
                }
                return out.ok_or_else(|| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        "MySQL: the statement returned no rows",
                    )
                });
            }
        }
        Err(protocol("the server sent too many results"))
    }

    /// One result set after its column count: the column definitions, an EOF, the rows, the
    /// closing EOF (or an error). Returns the set (or the error that ended it) and whether more
    /// results follow.
    fn result_set(
        &mut self,
        count: usize,
        max_rows: usize,
        keep: bool,
        o: ReadOptions,
        sink: RowSink<'_>,
    ) -> Result<(Result<Vec<RemoteColumn>, ConnectError>, bool), ConnectError> {
        let mut columns = Vec::with_capacity(count);
        for _ in 0..count {
            columns.push(proto::parse_column(&self.read()?)?);
        }
        let eof = self.read()?;
        if !proto::is_eof(&eof) {
            return Err(protocol("the column definitions do not end with an EOF packet"));
        }
        let kinds: Vec<Kind> = columns.iter().map(|c| types::kind(c, o)).collect();
        let set: Vec<RemoteColumn> = columns.iter().map(|c| types::column(c, o)).collect();
        let mut kept = 0usize;
        let mut error: Option<ConnectError> = None;
        loop {
            let p = self.read()?;
            if proto::is_eof(&p) {
                let more = proto::status(&p) & proto::MORE_RESULTS != 0;
                return Ok((error.map_or(Ok(set), Err), more));
            }
            if p.first() == Some(&0xFF) {
                let e = server_error(&proto::parse_err(&p)?);
                return Ok((Err(error.unwrap_or(e)), false));
            }
            if !keep || error.is_some() {
                proto::parse_row(&p, count)?;
                continue;
            }
            if kept >= max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("MySQL: the query returned more than {max_rows} rows"),
                ));
            }
            match self.decode_row(&columns, &kinds, &p) {
                Ok(r) => {
                    kept += 1;
                    sink(&set, r)?;
                }
                Err(e) if e.kind == ConnectErrorKind::DataSource => error = Some(e),
                Err(e) => return Err(e),
            }
        }
    }
}

fn refused_method(plugin: &str, encrypted: bool) -> ConnectError {
    let text = match plugin {
        auth::SHA256_PASSWORD | auth::CLEAR if !encrypted => format!(
            "MySQL: the server asks for the password itself ({plugin}) over an unencrypted connection; \
             bicraft sends it only over TLS"
        ),
        _ => format!(
            "MySQL: the server asks for an authentication bicraft does not support ({}); use \
             caching_sha2_password or mysql_native_password",
            plugin.chars().take(64).collect::<String>()
        ),
    };
    ConnectError::new(ConnectErrorKind::Unsupported, text)
}

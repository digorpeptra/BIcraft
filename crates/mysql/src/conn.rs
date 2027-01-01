//! One connection (MySQL Source Code Documentation, *Connection Phase* and *Command Phase*):
//! TCP, the server's handshake, `SSLRequest` and the TLS handshake, the handshake response and
//! the sign-in exchange (authentication switches and `caching_sha2_password`'s fast and full
//! paths), then `COM_QUERY` statements answered as text result sets, or, for a statement with
//! values bound to its `?`, a prepared statement (`COM_STMT_PREPARE`, `COM_STMT_EXECUTE`,
//! `COM_STMT_CLOSE`) answered as binary result sets.

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    ColumnChunks, ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue, ValueWriter,
};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth;
use bicraft_data::wire::{self, Timed, network};

use crate::proto::{self, Column, PRODUCT, Param, ServerError, cap, io_error, protocol, stopped};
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
    fn tcp(&self) -> &TcpStream {
        match self {
            Inner::Plain(s) => s.get_ref(),
            Inner::Tls(s) => s.sock.get_ref(),
        }
    }

    /// The socket's statement clock.
    fn timed(&mut self) -> &mut Timed<TcpStream> {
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
    seq: u8,
    max_packet: usize,
    max_value: usize,
    /// How long a read or a write waits, outside a liveness check.
    command_timeout: Duration,
    /// The last row's packet; its allocation is reused.
    buf: Vec<u8>,
    /// The last answer was read to its end without an error, outside a transaction, and
    /// nothing was sent since: the connection waits for a statement and may be reused
    /// (`bicraft_data::pool`).
    idle: bool,
    /// The server's number of this connection, which `KILL CONNECTION` names.
    id: u32,
    /// [`Conn::has_windows`].
    windows: bool,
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

/// Where the rows of an answer go.
enum Rows<'s, 'c> {
    /// One value per column, the row handed to a sink.
    Each(RowSink<'s>),
    /// Each value written into its column.
    Columns(&'s mut ColumnChunks<'c>),
}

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

/// The TLS handshake on the bare stream, after `SSLRequest` was sent.
fn start_tls(tcp: Timed<TcpStream>, config: Arc<ClientConfig>, host: &str) -> Result<Inner, ConnectError> {
    let stream = crate::tls::TLS.handshake(tcp, config, host)?;
    Ok(Inner::Tls(Box::new(stream)))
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
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let timeouts = tcp.try_clone().map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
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
    if t.database.is_empty() {
        // no database to select (`MariaDB.Contents` browsing its databases)
        caps &= !cap::CONNECT_WITH_DB;
    }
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
        command_timeout: t.command_timeout,
        buf: Vec::new(),
        idle: false,
        id: hs.connection_id,
        windows: has_windows(&hs.server_version),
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
    c.idle = true;
    timeouts
        .set_read_timeout(Some(t.command_timeout))
        .and_then(|()| timeouts.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

impl Drop for Conn {
    fn drop(&mut self) {
        // a fresh clock: a connection idle in the pool still says goodbye
        self.begin();
        let mut seq = 0;
        let _ = self
            .io
            .get_mut()
            .write_all(&proto::frame(&[proto::COM_QUIT], &mut seq));
        let _ = self.io.get_mut().flush();
    }
}

/// How an answer's values are read.
#[derive(Debug, Clone, Copy)]
pub struct Reading<'a> {
    pub options: ReadOptions,
    /// The columns that are `TINYINT(1)` in their table: a `UNION ALL` gives them the width 4, in
    /// MySQL 8.4 and MariaDB 10.11 alike (observed on 2026-12-23), so its answer does not say it.
    pub logical: &'a [String],
}

impl Conn {
    /// Whether the server has window functions.
    pub fn has_windows(&self) -> bool {
        self.windows
    }

    /// The server's number of this connection while it runs a statement given up; `None`: it runs none.
    pub fn given_up(&mut self) -> Option<u32> {
        (!self.idle && self.io.get_mut().timed().is_over()).then_some(self.id)
    }

    fn send(&mut self, payload: &[u8]) -> Result<(), ConnectError> {
        self.idle = false;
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
        Err(stopped("the sign-in did not finish"))
    }

    /// Runs `sql` (one statement or several): the first result set, at most `max_rows` rows (more
    /// is [`ConnectErrorKind::Limit`]; the connection is then not reused). A statement without
    /// a result set is skipped; an error ends the answer. With `params`, `sql` is one statement
    /// prepared, run with them bound to its `?`, then closed.
    pub fn query(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        o: Reading<'_>,
    ) -> Result<ResultSet, ConnectError> {
        let mut rows = Vec::new();
        let columns = self.query_each(sql, params, max_rows, o, &mut |_, row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(ResultSet { columns, rows })
    }

    /// Starts a statement's clock: its answer must be read within the command timeout.
    fn begin(&mut self) {
        self.io.get_mut().timed().start(self.command_timeout);
    }

    /// Whether the connection waits for a statement outside a transaction, its last answer
    /// read to the end without an error.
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

    /// Checks that an idle connection still answers: `COM_PING`, whose answer is an `OK_Packet`
    /// outside a transaction. Anything else (a closed connection, the rest of an earlier answer)
    /// is an error, and the connection is not used.
    pub fn ping(&mut self) -> Result<(), ConnectError> {
        self.begin();
        self.seq = 0;
        self.send(&[proto::COM_PING])?;
        let p = self.read()?;
        if p.first() != Some(&0x00) {
            return Err(protocol("an unexpected answer to COM_PING"));
        }
        self.idle = proto::status(&p) & proto::IN_TRANS == 0;
        Ok(())
    }

    /// [`Conn::query`] handing each row of the first result set to `sink` as it arrives: its
    /// columns.
    pub fn query_each(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        o: Reading<'_>,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.query_rows(sql, params, max_rows, o, Rows::Each(sink))
    }

    /// [`Conn::query`] writing each value of the first result set into its column as it
    /// arrives (G139): its columns.
    pub fn query_columns(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        o: Reading<'_>,
        out: &mut ColumnChunks<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.query_rows(sql, params, max_rows, o, Rows::Columns(out))
    }

    fn query_rows(
        &mut self,
        sql: &str,
        params: &[Param],
        max_rows: usize,
        o: Reading<'_>,
        mut rows: Rows<'_, '_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.begin();
        if params.is_empty() {
            self.seq = 0;
            self.send(&proto::query(sql))?;
            return self.answer(max_rows, o, false, &mut rows);
        }
        let id = self.prepare(sql, params.len())?;
        let execute = match proto::execute(id, params) {
            Ok(e) => e,
            Err(e) => {
                self.close_statement(id)?;
                return Err(e);
            }
        };
        self.seq = 0;
        self.send(&execute)?;
        let read = self.answer(max_rows, o, true, &mut rows);
        // closed once its answer was read to the end (a server error or a value that does not
        // decode ends it too); otherwise the connection is not reused, and goes with it
        if read
            .as_ref()
            .is_err_and(|e| e.kind != ConnectErrorKind::DataSource)
        {
            return read;
        }
        let closed = self.close_statement(id);
        read.and_then(|columns| closed.map(|()| columns))
    }

    /// `COM_STMT_PREPARE`: the statement's id, after its parameter and column definitions
    /// (unused: the execution's answer has the columns). A server that counts other than `count`
    /// placeholders gets the statement closed, and the query is refused.
    fn prepare(&mut self, sql: &str, count: usize) -> Result<u32, ConnectError> {
        self.seq = 0;
        self.send(&proto::prepare(sql))?;
        let p = self.read()?;
        if p.first() == Some(&0xFF) {
            return Err(server_error(&proto::parse_err(&p)?));
        }
        let prepared = proto::parse_prepared(&p)?;
        for n in [prepared.params, prepared.columns] {
            if n == 0 {
                continue;
            }
            for _ in 0..n {
                proto::parse_column(&self.read()?)?;
            }
            if !proto::is_eof(&self.read()?) {
                return Err(protocol(
                    "the definitions of a prepared statement do not end with an EOF packet",
                ));
            }
        }
        if usize::from(prepared.params) != count {
            self.close_statement(prepared.id)?;
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!(
                    "MySQL: the server counts {} parameters in the query, bicraft binds {count}",
                    prepared.params
                ),
            ));
        }
        Ok(prepared.id)
    }

    /// `COM_STMT_CLOSE` of statement `id`, which the server does not answer: the connection stays
    /// as idle as it was.
    fn close_statement(&mut self, id: u32) -> Result<(), ConnectError> {
        let idle = self.idle;
        self.seq = 0;
        self.send(&proto::close(id))?;
        self.idle = idle;
        Ok(())
    }

    /// The answer to a statement, its rows in the binary format when `binary` (an execution's).
    fn answer(
        &mut self,
        max_rows: usize,
        o: Reading<'_>,
        binary: bool,
        rows: &mut Rows<'_, '_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        let mut out: Option<Vec<RemoteColumn>> = None;
        let mut error: Option<ConnectError> = None;
        // each result: an OK, an error, or a result set; SERVER_MORE_RESULTS_EXISTS chains them
        for _ in 0..100_000 {
            let p = self.read()?;
            // the status flags of the result's last packet (none after an error)
            let mut status = 0;
            let more = match p.first() {
                Some(0x00) => {
                    status = proto::status(&p);
                    status & proto::MORE_RESULTS != 0
                }
                Some(0xFF) => {
                    error.get_or_insert(server_error(&proto::parse_err(&p)?));
                    false
                }
                Some(0xFB) => {
                    return Err(stopped(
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
                    let (r, s) = self.result_set(count, max_rows, keep, o, binary, rows)?;
                    status = s;
                    match r {
                        Ok(set) => {
                            if keep {
                                out = Some(set);
                            }
                        }
                        Err(e) => {
                            error.get_or_insert(e);
                        }
                    }
                    status & proto::MORE_RESULTS != 0
                }
                None => return Err(protocol("an empty packet")),
            };
            if !more {
                if let Some(e) = error {
                    return Err(e);
                }
                let columns = out.ok_or_else(|| {
                    ConnectError::new(
                        ConnectErrorKind::DataSource,
                        "MySQL: the statement returned no rows",
                    )
                })?;
                self.idle = status & proto::IN_TRANS == 0;
                return Ok(columns);
            }
        }
        Err(protocol("the server sent too many results"))
    }

    /// One result set after its column count: the column definitions, an EOF, the rows (binary
    /// when `binary`), the closing EOF (or an error). Returns the set (or the error that ended it)
    /// and the status flags of the closing EOF (0 after an error).
    fn result_set(
        &mut self,
        count: usize,
        max_rows: usize,
        keep: bool,
        o: Reading<'_>,
        binary: bool,
        rows: &mut Rows<'_, '_>,
    ) -> Result<(Result<Vec<RemoteColumn>, ConnectError>, u16), ConnectError> {
        let mut columns = Vec::with_capacity(count);
        for _ in 0..count {
            let mut c = proto::parse_column(&self.read()?)?;
            if c.ty == types::field::TINY && o.logical.contains(&c.name) {
                c.length = 1;
            }
            columns.push(c);
        }
        let eof = self.read()?;
        if !proto::is_eof(&eof) {
            return Err(protocol("the column definitions do not end with an EOF packet"));
        }
        // a binary row's values are laid out by their column types: an unknown one is refused
        if binary && let Some(c) = columns.iter().find(|c| proto::layout(c.ty).is_none()) {
            return Err(ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!(
                    "MySQL: the column `{}` has the type {}, whose binary values bicraft does not read",
                    c.name, c.ty
                ),
            ));
        }
        let kinds: Vec<Kind> = columns.iter().map(|c| types::kind(c, o.options)).collect();
        let set: Vec<RemoteColumn> = columns.iter().map(|c| types::column(c, o.options)).collect();
        if keep && let Rows::Columns(out) = rows {
            out.begin(&set)?;
        }
        let mut kept = 0usize;
        let mut error: Option<ConnectError> = None;
        let mut p = std::mem::take(&mut self.buf);
        let read = loop {
            if let Err(e) = proto::read_packet_into(&mut self.io, &mut self.seq, self.max_packet, &mut p) {
                break Err(e);
            }
            if proto::is_eof(&p) {
                break Ok((error.map_or(Ok(set), Err), proto::status(&p)));
            }
            if p.first() == Some(&0xFF) {
                break proto::parse_err(&p).map(|e| (Err(error.unwrap_or(server_error(&e))), 0));
            }
            if !keep || error.is_some() {
                if let Err(e) = row_values(binary, &p, &columns) {
                    break Err(e);
                }
                continue;
            }
            if kept >= max_rows {
                break Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("MySQL: the query returned more than {max_rows} rows"),
                ));
            }
            let decoded = match decode_row(self.max_value, &columns, &kinds, binary, &p, rows) {
                Ok(d) => d,
                Err(e) => break Err(e),
            };
            match decoded {
                Ok(r) => {
                    kept += 1;
                    if let Err(e) = rows.hand_over(&set, r) {
                        break Err(e);
                    }
                }
                Err(e) if e.kind == ConnectErrorKind::DataSource => error = Some(e),
                Err(e) => break Err(e),
            }
        };
        // a large packet's allocation is not kept
        if p.capacity() <= 1 << 20 {
            self.buf = p;
        }
        read
    }
}

/// The values of a row packet, text or binary.
fn row_values<'p>(
    binary: bool,
    p: &'p [u8],
    columns: &[Column],
) -> Result<Vec<Option<&'p [u8]>>, ConnectError> {
    if binary {
        proto::parse_binary_row(p, columns)
    } else {
        proto::parse_row(p, columns.len())
    }
}

/// A row's values decoded for `rows`, each in order (the first value over the cap or that does
/// not decode is the row's error), after the whole row is read: the packet's framing error,
/// else the row's own error or its values when `rows` keeps them.
fn decode_row(
    max_value: usize,
    columns: &[Column],
    kinds: &[Kind],
    binary: bool,
    p: &[u8],
    rows: &mut Rows<'_, '_>,
) -> Result<Result<Option<Vec<RemoteValue>>, ConnectError>, ConnectError> {
    let values = row_values(binary, p, columns)?;
    let mut kept = Vec::new();
    let out: &mut dyn ValueWriter = match rows {
        Rows::Each(_) => {
            kept.reserve(columns.len());
            &mut kept
        }
        Rows::Columns(out) => &mut **out,
    };
    for (v, (c, k)) in values.into_iter().zip(columns.iter().zip(kinds)) {
        let decoded = match v {
            None => {
                out.value(RemoteValue::Null);
                Ok(())
            }
            Some(b) if b.len() > max_value => Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("MySQL: a value of column `{}` is larger than the cap", c.name),
            )),
            Some(b) => if binary {
                types::decode_binary_into(*k, c, b, out)
            } else {
                types::decode_into(*k, b, out)
            }
            .map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("MySQL: {e} (column `{}`)", c.name),
                )
            }),
        };
        if let Err(e) = decoded {
            return Ok(Err(e));
        }
    }
    Ok(Ok(match rows {
        Rows::Each(_) => Some(kept),
        Rows::Columns(_) => None,
    }))
}

/// Whether a server of this version has window functions: MySQL from 8.0, MariaDB from 10.2 (which says
/// `5.5.5-10.11.6-MariaDB`, or its own version alone).
fn has_windows(version: &str) -> bool {
    let maria = version.contains("MariaDB");
    let own = version
        .strip_prefix("5.5.5-")
        .filter(|_| maria)
        .unwrap_or(version);
    let mut parts = own.split(['.', '-']).map_while(|p| p.parse::<u32>().ok());
    let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    version >= if maria { (10, 2) } else { (8, 0) }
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

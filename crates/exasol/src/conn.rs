//! One connection to an Exasol cluster (Exasol's WebSocket API): TCP to the first host of the
//! server text that answers, TLS when the query asks for it ([`crate::tls`]), the WebSocket
//! opening handshake ([`ws`]), then the sign-in in two messages (`login` gets the server's RSA
//! key; the user and the password encrypted with it, [`crate::rsa`]). Each statement runs with
//! `execute` (auto-commit); the rows of its result set come in its answer and, when it has a
//! handle, from `fetch` calls of at most [`Target::fetch_bytes`] each, until the result set's row
//! count; the handle is then closed (`closeResultSet`). Each statement must finish within the
//! command timeout, and the sign-in within the connect and command timeouts, however slowly the
//! server sends ([`wire::Timed`] under TLS); each message is capped at [`Target::max_reply`]
//! bytes. See docs/formats/exasol.md.
//!
//! Role: connect connector

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::json::Json;
use crate::proto::{self, PRODUCT, Reply, io_error, protocol};
use crate::rsa::PublicKey;
use crate::server::Server;
use crate::types;
use crate::ws::{self, FrameError, Message};

/// What [`open`] needs.
pub struct Target<'a> {
    pub server: &'a Server,
    pub user: &'a str,
    pub password: &'a str,
    /// `None`: no encryption (the query's `encrypted` is "No").
    pub tls: Option<Arc<ClientConfig>>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    /// Largest message read (bytes).
    pub max_reply: usize,
    /// Largest single value read (bytes).
    pub max_value: usize,
    /// `numBytes` of each `fetch`.
    pub fetch_bytes: u64,
}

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

/// The buffered reader with writes going to the stream below.
struct Io(BufReader<Inner>);

impl Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Io {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.get_mut().write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.get_mut().flush()
    }
}

/// An open, signed-in connection.
pub struct Conn {
    io: Io,
    max_reply: usize,
    max_value: usize,
    fetch_bytes: u64,
    command_timeout: Duration,
}

/// The rows of a statement, held whole.
#[derive(Debug, Default)]
pub struct ResultSet {
    pub columns: Vec<RemoteColumn>,
    pub rows: Vec<Vec<RemoteValue>>,
}

/// Receives each row as it arrives, with the answer's columns; an error it returns stops the
/// read (the connection is then not reused).
pub type RowSink<'a> = &'a mut dyn FnMut(&[RemoteColumn], Vec<RemoteValue>) -> Result<(), ConnectError>;

fn frame_error(e: FrameError, max: usize) -> ConnectError {
    match e {
        FrameError::Io(e) => io_error(&e),
        FrameError::Protocol(m) => protocol(m),
        FrameError::TooLarge(_) => ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: a message of the server is larger than {max} bytes"),
        ),
        FrameError::Closed(code, reason) => protocol(format!(
            "the server closed the connection ({}{}{reason})",
            code.map_or(String::new(), |c| c.to_string()),
            if reason.is_empty() { "" } else { ": " }
        )),
    }
}

/// The TCP connection to the first host that accepts it, and that host's name and fingerprint.
fn first_host(server: &Server, timeout: Duration) -> Result<(TcpStream, &crate::server::Host), ConnectError> {
    let mut last = None;
    for h in &server.hosts {
        match wire::tcp(PRODUCT, &h.name, server.port, timeout) {
            Ok(s) => return Ok((s, h)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| protocol("the server text names no host")))
}

/// Connects, opens the WebSocket and signs in.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let (tcp, host) = first_host(t.server, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let inner = match (&t.tls, &host.fingerprint) {
        (Some(_), Some(fp)) => Inner::Tls(Box::new(crate::tls::TLS.handshake(
            tcp,
            crate::tls::pinned(fp)?,
            &host.name,
        )?)),
        (Some(cfg), None) => Inner::Tls(Box::new(crate::tls::TLS.handshake(
            tcp,
            Arc::clone(cfg),
            &host.name,
        )?)),
        (None, _) => Inner::Plain(tcp),
    };
    let mut c = Conn {
        io: Io(BufReader::with_capacity(64 << 10, inner)),
        max_reply: t.max_reply,
        max_value: t.max_value,
        fetch_bytes: t.fetch_bytes,
        command_timeout: t.command_timeout,
    };
    c.upgrade(&format!("{}:{}", host.name, t.server.port))?;
    c.sign_in(t.user, t.password, t.command_timeout)?;
    let tcp = c.io.0.get_ref().tcp();
    tcp.set_read_timeout(Some(t.command_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

impl Conn {
    fn upgrade(&mut self, host_header: &str) -> Result<(), ConnectError> {
        let key = ws::new_key().map_err(protocol)?;
        self.io
            .write_all(ws::request(host_header, &key).as_bytes())
            .and_then(|()| self.io.flush())
            .map_err(|e| io_error(&e))?;
        let lines = ws::read_head(&mut self.io.0).map_err(protocol)?;
        ws::check_answer(&lines, &key).map_err(protocol)
    }

    /// Sends one command and reads its answer: its `responseData`, or its error.
    fn call(&mut self, command: &str) -> Result<Json, ConnectError> {
        let answer = self.answer(command);
        if answer.is_err() && self.io.0.get_mut().timed().is_over() {
            // the cluster goes on with a statement nobody waits for any more
            bicraft_env::deadline::tell(|| {
                self.io.0.get_mut().timed().start(bicraft_env::deadline::TELL_FOR);
                if let Ok(b) = ws::client_frame(ws::op::TEXT, proto::abort_query().as_bytes()) {
                    let _ = self.io.write_all(&b).and_then(|()| self.io.flush());
                }
            });
        }
        answer
    }

    fn answer(&mut self, command: &str) -> Result<Json, ConnectError> {
        let frame = ws::client_frame(ws::op::TEXT, command.as_bytes()).map_err(protocol)?;
        self.io
            .write_all(&frame)
            .and_then(|()| self.io.flush())
            .map_err(|e| io_error(&e))?;
        let text = match ws::read_message(&mut self.io, self.max_reply)
            .map_err(|e| frame_error(e, self.max_reply))?
        {
            Message::Text(t) => t,
            Message::Binary(_) => return Err(protocol("a binary message (compression was not asked for)")),
        };
        match proto::reply(&text).map_err(protocol)? {
            Reply::Ok(data) => Ok(data),
            Reply::Error(e) => Err(proto::sql_error(&e)),
        }
    }

    fn sign_in(&mut self, user: &str, password: &str, timeout: Duration) -> Result<(), ConnectError> {
        let data = self.call(&proto::login())?;
        let (n, e) = proto::public_key(&data).map_err(protocol)?;
        let key = PublicKey::from_hex(&n, &e).map_err(protocol)?;
        let encrypted = key
            .encrypt_password(password)
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, format!("{PRODUCT}: {m}")))?;
        let answer = self.call(&proto::credentials(user, &encrypted, timeout.as_secs()));
        let data = match answer {
            Ok(d) => d,
            // any refusal of the user and password is a credentials error
            Err(e) if e.kind == ConnectErrorKind::DataSource => {
                return Err(ConnectError::new(ConnectErrorKind::Credentials, e.message));
            }
            Err(e) => return Err(e),
        };
        if data.get("sessionId").is_none() {
            return Err(protocol("the server opened no session"));
        }
        Ok(())
    }

    /// Runs `sql` (a statement that returns no rows, e.g. `… WHERE 1 = 0`): its columns. A row is
    /// [`ConnectErrorKind::Limit`].
    pub fn describe(&mut self, sql: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.query_each(sql, 0, &mut |_, _| Ok(()))
    }

    /// Runs `sql`: its rows, at most `max_rows` (more is [`ConnectErrorKind::Limit`]).
    pub fn query(&mut self, sql: &str, max_rows: usize) -> Result<ResultSet, ConnectError> {
        let mut rows = Vec::new();
        let columns = self.query_each(sql, max_rows, &mut |_, row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(ResultSet { columns, rows })
    }

    /// [`Conn::query`] handing each row to `sink` as it arrives: the columns.
    pub fn query_each(
        &mut self,
        sql: &str,
        max_rows: usize,
        sink: RowSink<'_>,
    ) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.io.0.get_mut().timed().start(self.command_timeout);
        let data = self.call(&proto::execute(sql))?;
        let rs = proto::result_set(&data).map_err(|m| {
            if m == "the statement returned no rows" {
                ConnectError::new(ConnectErrorKind::DataSource, format!("{PRODUCT}: {m}"))
            } else {
                protocol(m)
            }
        })?;
        let columns: Vec<RemoteColumn> = rs.columns.iter().map(|c| types::column(&c.name, &c.ty)).collect();
        let types: Vec<&types::DataType> = rs.columns.iter().map(|c| &c.ty).collect();
        let mut kept = 0u64;
        let mut block = rs.data;
        loop {
            let n = block.first().map_or(0, Vec::len) as u64;
            let mut its: Vec<_> = block.into_iter().map(Vec::into_iter).collect();
            for _ in 0..n {
                if kept >= max_rows as u64 {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{PRODUCT}: the query returned more than {max_rows} rows"),
                    ));
                }
                let mut row = Vec::with_capacity(types.len());
                for (it, ty) in its.iter_mut().zip(&types) {
                    let v = it.next().unwrap_or(Json::Null);
                    row.push(types::value(ty, &v, self.max_value).map_err(protocol)?);
                }
                kept += 1;
                sink(&columns, row)?;
            }
            if kept >= rs.num_rows {
                break;
            }
            let Some(handle) = rs.handle else {
                return Err(protocol("rows are missing and the result set has no handle"));
            };
            let data = self.call(&proto::fetch(handle, kept, self.fetch_bytes))?;
            let (got, cols) = proto::fetched(&data, columns.len()).map_err(protocol)?;
            if got == 0 {
                return Err(protocol(
                    "a fetch answered no rows before the end of the result set",
                ));
            }
            if kept.saturating_add(got) > rs.num_rows {
                return Err(protocol("a fetch answered more rows than the result set holds"));
            }
            block = cols;
        }
        if let Some(handle) = rs.handle {
            self.call(&proto::close_result_set(handle))?;
        }
        Ok(columns)
    }

    /// Ends the session (`disconnect`), as far as the server answers within two seconds.
    pub fn disconnect(&mut self) {
        let quick = Duration::from_secs(2);
        let inner = self.io.0.get_mut();
        let _ = inner.tcp().set_read_timeout(Some(quick));
        inner.timed().start(quick);
        let _ = self.call(&proto::disconnect());
        if let Ok(b) = ws::client_frame(ws::op::CLOSE, &1000u16.to_be_bytes()) {
            let _ = self.io.write_all(&b).and_then(|()| self.io.flush());
        }
    }
}

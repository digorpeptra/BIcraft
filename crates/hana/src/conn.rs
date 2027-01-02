//! One connection to an SAP HANA server (SAP HANA SQL Command Network Protocol Reference,
//! "Connection", "Authentication", "Statement Execution", "Fetching Result Sets"): TCP and
//! TLS (unless turned off), the initialization request, `AUTHENTICATE` and `CONNECT` with a SCRAM
//! proof (the server's own proof checked for `SCRAMPBKDF2SHA256`), then each statement run with
//! `EXECUTEDIRECT` (auto-commit), its rows read from the first reply and from `FETCHNEXT` until
//! the server says the last packet came, its result set closed with `CLOSERESULTSET` unless the
//! server closed it. Each statement must finish within the command timeout, and the sign-in
//! within the connect and command timeouts, however slowly the server sends
//! ([`wire::Timed`]). See docs/formats/hana.md.
//!
//! Role: connect connector

use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth::{self, SCRAMPBKDF2SHA256, SCRAMSHA256};
use crate::cesu;
use crate::proto::{
    self, Head, Message, OptValue, PRODUCT, Part, Rd, ServerError, attr, io_error, message, part, protocol,
};
use crate::types::{self, Large, Meta};

/// What [`open`] needs.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: &'a str,
    /// `None`: no encryption (the caller turned it off).
    pub tls: Option<Arc<ClientConfig>>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_reply: usize,
    pub max_value: usize,
}

/// Rows asked for by each `FETCHNEXT`.
pub const FETCH_SIZE: i32 = 1000;
/// Most of a large object asked for at a time, in the units of its positions.
const LOB_PIECE: i32 = 1 << 18;
/// The client id BIcraft sends.
pub const CLIENT_ID: &str = "bicraft";
/// The data format version asked for (`DATAFORMATVERSION2`).
pub const DATA_FORMAT: i32 = 4;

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

/// An open, authenticated connection.
pub struct Conn {
    io: BufReader<Inner>,
    session: i64,
    packet: i32,
    max_reply: usize,
    max_value: usize,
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

/// A server error as the M error Power Query shows (`DataSource.Error`, "SAP HANA: SQL error
/// …"); a refused sign-in (error 10, SQL state class 28) is a credentials error.
pub fn sql_error(e: &ServerError) -> ConnectError {
    let kind = if e.code == 10 || e.state.starts_with("28") {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    ConnectError::new(
        kind,
        format!("{PRODUCT}: SQL error {} ({}): {}", e.code, e.state, e.text),
    )
}

/// The first error (not a warning) of a reply.
fn error_of(m: &Message) -> Result<Option<ConnectError>, ConnectError> {
    let Some(p) = m.part(part::ERROR) else {
        return Ok(if m.is_error() {
            Some(protocol("an error answer without its error"))
        } else {
            None
        });
    };
    let errors = proto::parse_errors(&p.data, p.args).map_err(protocol)?;
    Ok(errors
        .iter()
        .find(|e| e.level >= 1 || m.is_error())
        .map(sql_error))
}

/// Connects, initializes and signs in.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let inner = match &t.tls {
        Some(cfg) => Inner::Tls(Box::new(crate::tls::TLS.handshake(
            tcp,
            Arc::clone(cfg),
            t.host,
        )?)),
        None => Inner::Plain(tcp),
    };
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, inner),
        session: 0,
        packet: 0,
        max_reply: t.max_reply,
        max_value: t.max_value,
        command_timeout: t.command_timeout,
    };
    c.initialize()?;
    c.sign_in(t.user, t.password)?;
    let tcp = c.io.get_ref().tcp();
    tcp.set_read_timeout(Some(t.command_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

impl Conn {
    fn initialize(&mut self) -> Result<(), ConnectError> {
        let w = self.io.get_mut();
        w.write_all(&proto::init_request())
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))?;
        let mut reply = [0u8; 8];
        self.io.read_exact(&mut reply).map_err(|e| io_error(&e))?;
        let (_, (major, _)) = proto::init_reply(&reply);
        if major < 4 {
            return Err(ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!("{PRODUCT}: the server speaks protocol version {major}; BIcraft needs version 4"),
            ));
        }
        Ok(())
    }

    /// Sends a request of one segment.
    fn send(&mut self, message_type: u8, commit: bool, parts: &[Part]) -> Result<(), ConnectError> {
        let head = Head::Request { message_type, commit };
        let bytes = proto::encode(self.session, self.packet, head, parts).map_err(protocol)?;
        self.packet = self.packet.wrapping_add(1);
        let w = self.io.get_mut();
        w.write_all(&bytes)
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))
    }

    /// The reply to the last request, failed with its error if it carries one.
    fn reply(&mut self) -> Result<Message, ConnectError> {
        let m = proto::read(&mut self.io, self.max_reply)?;
        match error_of(&m)? {
            Some(e) => Err(e),
            None => Ok(m),
        }
    }

    fn sign_in(&mut self, user: &str, password: &str) -> Result<(), ConnectError> {
        let challenge = auth::client_challenge().map_err(protocol)?;
        let user_b = cesu::encode(user);
        let fields = proto::fields(&[
            &user_b,
            SCRAMPBKDF2SHA256.as_bytes(),
            &challenge,
            SCRAMSHA256.as_bytes(),
            &challenge,
        ])
        .map_err(protocol)?;
        self.send(
            message::AUTHENTICATE,
            false,
            &[Part::new(part::AUTHENTICATION, 1, fields)],
        )?;
        let r = self.reply()?;
        let p = r
            .part(part::AUTHENTICATION)
            .ok_or_else(|| protocol("no answer to the sign-in (AUTHENTICATION)"))?;
        let f = proto::parse_fields(&p.data).map_err(protocol)?;
        let (Some(method), Some(data)) = (f.first(), f.get(1)) else {
            return Err(protocol("a sign-in answer without its method and data"));
        };
        let method = match *method {
            m if m == SCRAMSHA256.as_bytes() => SCRAMSHA256,
            m if m == SCRAMPBKDF2SHA256.as_bytes() => SCRAMPBKDF2SHA256,
            m => {
                return Err(ConnectError::new(
                    ConnectErrorKind::Unsupported,
                    format!(
                        "{PRODUCT}: the server asks for the sign-in method `{}`; BIcraft signs in with \
                         SCRAMSHA256 or SCRAMPBKDF2SHA256",
                        String::from_utf8_lossy(m).chars().take(40).collect::<String>()
                    ),
                ));
            }
        };
        let server = auth::server_data(method, data).map_err(protocol)?;
        let proof = auth::client_proof(method, password, &server, &challenge).map_err(protocol)?;
        let fields = proto::fields(&[&user_b, method.as_bytes(), &proof]).map_err(protocol)?;
        let options = proto::options(&[
            (proto::option::CLIENT_LOCALE, OptValue::Text("en_US".into())),
            (proto::option::DATA_FORMAT_VERSION2, OptValue::Int(DATA_FORMAT)),
        ]);
        let parts = [
            Part::new(part::AUTHENTICATION, 1, fields),
            Part::new(part::CLIENT_ID, 1, CLIENT_ID.as_bytes().to_vec()),
            Part::new(part::CONNECT_OPTIONS, 2, options),
        ];
        self.send(message::CONNECT, false, &parts)?;
        let r = self.reply()?;
        let reply = r.part(part::AUTHENTICATION).map(|p| p.data.as_slice());
        auth::check_server(method, password, &server, &challenge, reply).map_err(|e| {
            ConnectError::new(
                ConnectErrorKind::Credentials,
                format!("{PRODUCT}: the server could not be authenticated ({e})"),
            )
        })?;
        if r.session == 0 {
            return Err(protocol("the server opened no session"));
        }
        self.session = r.session;
        Ok(())
    }

    /// The value of a large object: what its row does not hold is asked for, [`LOB_PIECE`] at a time.
    fn large(&mut self, mut l: Large) -> Result<RemoteValue, ConnectError> {
        while !l.whole() {
            let mut request = l.id.to_vec();
            request.extend_from_slice(&l.next.to_le_bytes());
            request.extend_from_slice(&LOB_PIECE.to_le_bytes());
            request.extend_from_slice(&[0; 4]);
            self.send(
                message::READ_LOB,
                false,
                &[Part::new(part::READ_LOB_REQUEST, 1, request)],
            )?;
            let reply = self.reply()?;
            let p = reply
                .part(part::READ_LOB_REPLY)
                .ok_or_else(|| protocol("no answer to the reading of a large object (READLOBREPLY)"))?;
            let mut r = Rd::new(&p.data);
            let before = l.next;
            let read = |r: &mut Rd<'_>, l: &mut Large| -> Result<(), String> {
                if r.array::<8>()? != l.id {
                    return Err("a piece of another large object".into());
                }
                let options = r.u8()?;
                let n = usize::try_from(r.i32()?).map_err(|_| "a negative length")?;
                r.skip(3)?;
                l.piece(r.bytes(n)?, options, self.max_value)
            };
            read(&mut r, &mut l).map_err(protocol)?;
            if l.next == before && !l.whole() {
                return Err(protocol("a large object whose next piece is empty"));
            }
        }
        l.value().map_err(protocol)
    }

    /// Runs `sql` (a statement that returns no rows, e.g. `SELECT * FROM t LIMIT 0`): its
    /// columns, those of a type BIcraft does not read too (a query that leaves them out runs).
    /// A row is [`ConnectErrorKind::Limit`], so the answer is one reply at most.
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
        self.io.get_mut().timed().start(self.command_timeout);
        let text = cesu::encode(sql);
        self.send(
            message::EXECUTE_DIRECT,
            true,
            &[Part::new(part::COMMAND, 1, text)],
        )?;
        let mut reply = self.reply()?;
        let meta: Vec<Meta> = match reply.part(part::RESULT_SET_METADATA) {
            Some(p) => types::metadata(&p.data, p.args).map_err(protocol)?,
            None => {
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: the statement returned no rows"),
                ));
            }
        };
        if meta.is_empty() {
            // rows of no columns would take no bytes: a count of them could be any size
            return Err(protocol("a result set without columns"));
        }
        let columns: Vec<RemoteColumn> = meta.iter().map(types::column).collect();
        let id: [u8; 8] = reply
            .part(part::RESULT_SET_ID)
            .and_then(|p| <[u8; 8]>::try_from(p.data.as_slice()).ok())
            .ok_or_else(|| protocol("a result set without its id"))?;
        // no row is asked for: only the columns are described (`Conn::describe`)
        for m in meta.iter().filter(|_| max_rows > 0) {
            if let Some(why) = types::refused(m.code) {
                // the result set stays open: the caller drops the connection on this error
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!(
                        "{PRODUCT}: column `{}` is {why}, which BIcraft does not read yet",
                        m.name
                    ),
                ));
            }
        }
        let mut kept = 0usize;
        loop {
            let (rows, attributes) = match reply.part(part::RESULT_SET) {
                Some(p) => (Some(p), p.attributes),
                None => (None, attr::LAST_PACKET),
            };
            let mut count = 0i32;
            if let Some(p) = rows {
                let mut r = Rd::new(&p.data);
                for _ in 0..p.args {
                    let (mut row, large) = types::row(&mut r, &meta, self.max_value).map_err(protocol)?;
                    if kept >= max_rows {
                        return Err(ConnectError::new(
                            ConnectErrorKind::Limit,
                            format!("{PRODUCT}: the query returned more than {max_rows} rows"),
                        ));
                    }
                    kept += 1;
                    count += 1;
                    for l in large {
                        let at = l.at;
                        let v = self.large(l)?;
                        if let Some(cell) = row.get_mut(at) {
                            *cell = v;
                        }
                    }
                    sink(&columns, row)?;
                }
            }
            if attributes & attr::RESULT_SET_CLOSED != 0 {
                return Ok(columns);
            }
            if attributes & attr::LAST_PACKET != 0 {
                break;
            }
            if count == 0 {
                return Err(protocol("a fetch answered no rows and no end"));
            }
            let parts = [
                Part::new(part::RESULT_SET_ID, 1, id.to_vec()),
                Part::new(part::FETCH_SIZE, 1, FETCH_SIZE.to_le_bytes().to_vec()),
            ];
            self.send(message::FETCH_NEXT, false, &parts)?;
            reply = self.reply()?;
        }
        self.send(
            message::CLOSE_RESULT_SET,
            false,
            &[Part::new(part::RESULT_SET_ID, 1, id.to_vec())],
        )?;
        self.reply()?;
        Ok(columns)
    }
}

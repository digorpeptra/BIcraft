//! One connection to an Oracle Database (docs/formats/oracle.md): TCP, or TLS for `tcps://`,
//! then the TNS connect packet (following the listener's redirects and resend requests), the TTC
//! protocol and data-types messages, the O5LOGON sign-in in two phases (the server's proof of the
//! session key checked), then each statement run with one execute call (parse, execute and the
//! first rows) and fetch calls until the server says no more rows come. Cursors are closed with
//! the next call. A marker packet in the middle of an answer resets the connection and reads the
//! error that follows. Each statement must finish within the command timeout, and the sign-in
//! within the connect and command timeouts, however slowly the server sends ([`wire::Timed`]).
//!
//! Role: connect connector

use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::auth;
use crate::proto::{
    self, ERR_INVALID_SERVICE_NAME, ERR_INVALID_SID, ERR_NO_DATA_FOUND, Fault, MAX_LONG, PRODUCT, Ttc, Wr,
    bad, ccap, exec, func, io_error, msg, packet, protocol, unsupported,
};
use crate::server::{self, Server};
use crate::types::{self, Column};

/// What [`open`] needs.
pub struct Target<'a> {
    pub server: &'a Server,
    pub user: &'a str,
    pub password: &'a str,
    /// `Some` for `tcps://`.
    pub tls: Option<Arc<ClientConfig>>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_value: usize,
}

/// Rows asked for by the execute call and by each fetch.
pub const FETCH_ROWS: u32 = 500;
/// The driver name BIcraft gives the server.
pub const DRIVER_NAME: &str = "BIcraft";
/// The TTC field version BIcraft speaks (23.4); the server's own, when lower, is used.
pub const FIELD_VERSION: u8 = ccap::FIELD_VERSION_MAX;
/// Most redirects and resend requests followed while connecting.
const MAX_HOPS: usize = 8;
/// Most columns of an answer (Oracle allows 4096 since 23ai).
const MAX_COLUMNS: u32 = 4096;
/// Most packets skipped while waiting for the reset marker.
const MAX_RESET_PACKETS: usize = 100_000;
/// Longest error or name text read.
const MAX_TEXT: usize = 1 << 16;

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

/// One packet: its type, flags and body.
fn read_packet<R: Read>(r: &mut R, large: bool) -> Result<(u8, u8, Vec<u8>), ConnectError> {
    let mut h = [0u8; 8];
    r.read_exact(&mut h).map_err(|e| io_error(&e))?;
    let len = proto::packet_len(&h, large, proto::MAX_SDU as usize)?;
    let mut body = vec![0u8; len - 8];
    r.read_exact(&mut body).map_err(|e| io_error(&e))?;
    Ok((h[4], h[5], body))
}

fn write_all<W: Write>(w: &mut W, bytes: &[u8]) -> Result<(), ConnectError> {
    w.write_all(bytes)
        .and_then(|()| w.flush())
        .map_err(|e| io_error(&e))
}

/// A TCP connection to `host:port`, with TLS when `tls` is given.
fn dial(
    host: &str,
    port: u16,
    tls: Option<&Arc<ClientConfig>>,
    t: &Target<'_>,
) -> Result<Inner, ConnectError> {
    let tcp = wire::tcp(PRODUCT, host, port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    Ok(match tls {
        Some(cfg) => Inner::Tls(Box::new(crate::tls::TLS.handshake(tcp, Arc::clone(cfg), host)?)),
        None => Inner::Plain(tcp),
    })
}

/// Sends the connect packet and follows the listener until it accepts: the stream and what the
/// accept packet says.
fn connect(t: &Target<'_>) -> Result<(Inner, proto::Accept), ConnectError> {
    let mut host = t.server.host.clone();
    let mut port = t.server.port;
    let mut data = server::connect_data(t.server, &host, port);
    let mut flags = 0u8;
    let mut io = dial(&host, port, t.tls.as_ref(), t)?;
    for _ in 0..MAX_HOPS {
        let body = proto::connect_body(data.as_bytes(), proto::SDU)?;
        write_all(&mut io, &proto::packet(packet::CONNECT, flags, &body, false)?)?;
        if data.len() > proto::MAX_CONNECT_DATA {
            let mut d = vec![0u8, 0];
            d.extend_from_slice(data.as_bytes());
            write_all(&mut io, &proto::packet(packet::DATA, 0, &d, false)?)?;
        }
        let (ptype, pflags, body) = read_packet(&mut io, false)?;
        match ptype {
            packet::ACCEPT => {
                let a = proto::accept(&body)?;
                if a.version < proto::VERSION_MIN_ACCEPTED {
                    return Err(unsupported(format!(
                        "{PRODUCT}: the server speaks TNS version {}; BIcraft needs Oracle Database 12.1 or later",
                        a.version
                    )));
                }
                if a.needs_nna {
                    return Err(unsupported(format!(
                        "{PRODUCT}: the server requires Oracle native network encryption, which BIcraft does not \
                         speak; connect with TLS (tcps://) instead"
                    )));
                }
                return Ok((io, a));
            }
            packet::REFUSE => {
                let (code, text) = proto::refuse_code(&body);
                let why = match code {
                    ERR_INVALID_SERVICE_NAME => format!(
                        "the listener does not know the service `{}` (ORA-12514)",
                        t.server.service
                    ),
                    ERR_INVALID_SID => "the listener does not know the SID (ORA-12505)".to_string(),
                    0 => format!(
                        "the listener refused the connection ({})",
                        text.chars().take(200).collect::<String>()
                    ),
                    c => format!("the listener refused the connection (ORA-{c:05})"),
                };
                return Err(ConnectError::new(
                    ConnectErrorKind::Network,
                    format!("{PRODUCT}: {why}"),
                ));
            }
            packet::REDIRECT => {
                let mut r = proto::Rd::new(&body);
                let len = usize::from(r.u16be().map_err(Fault::into_error)?);
                let mut target = body.get(2..).unwrap_or_default().to_vec();
                if target.len() < len {
                    let (pt, _, more) = read_packet(&mut io, false)?;
                    if pt != packet::DATA {
                        return Err(protocol("a redirect without its address"));
                    }
                    target.extend_from_slice(more.get(2..).unwrap_or_default());
                }
                target.truncate(len);
                let (h, p, d) = proto::redirect_target(&target)?;
                host = h;
                port = p;
                data = d;
                flags = packet::FLAG_REDIRECT;
                io = dial(&host, port, t.tls.as_ref(), t)?;
            }
            packet::RESEND => {
                if pflags & packet::FLAG_TLS_RENEG != 0 {
                    // the listener asks for a new TLS handshake on the same connection
                    let (Inner::Tls(s), Some(cfg)) = (io, t.tls.as_ref()) else {
                        return Err(protocol("a TLS renegotiation on a connection without TLS"));
                    };
                    let (_, tcp) = s.into_parts();
                    io = Inner::Tls(Box::new(crate::tls::TLS.handshake(
                        tcp,
                        Arc::clone(cfg),
                        &host,
                    )?));
                }
            }
            other => {
                return Err(protocol(format!(
                    "a packet of type {other} answered the connect packet"
                )));
            }
        }
    }
    Err(crate::proto::stopped("too many redirects"))
}

/// A server error of an answer.
#[derive(Debug, Clone, Default)]
pub struct ServerError {
    pub number: u32,
    pub cursor_id: u32,
    pub message: String,
}

/// A server error as the M error Power Query shows (`DataSource.Error`, "Oracle: ORA-00942: …");
/// a refused sign-in (ORA-01017, locked or expired account) is a credentials error.
pub fn sql_error(e: &ServerError) -> ConnectError {
    let kind = match e.number {
        1017 | 1005 | 28000 | 28001 | 1045 => ConnectErrorKind::Credentials,
        _ => ConnectErrorKind::DataSource,
    };
    let text = e.message.trim();
    let text = if text.is_empty() {
        format!("ORA-{:05}", e.number)
    } else {
        text.chars().take(2000).collect()
    };
    ConnectError::new(kind, format!("{PRODUCT}: {text}"))
}

/// An open, authenticated connection.
pub struct Conn {
    io: BufReader<Inner>,
    sdu: usize,
    /// The data packet being read, after its data flags.
    buf: Vec<u8>,
    pos: usize,
    seq: u8,
    fv: u8,
    ncharset: u16,
    /// Cursors to close with the next call.
    to_close: Vec<u32>,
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

/// Connects, negotiates and signs in.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let (io, accept) = connect(t)?;
    let sdu = usize::try_from(accept.sdu)
        .unwrap_or(0)
        .clamp(512, proto::MAX_SDU as usize);
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, io),
        sdu,
        buf: Vec::new(),
        pos: 0,
        seq: 0,
        fv: FIELD_VERSION,
        ncharset: proto::CHARSET_AL16UTF16,
        to_close: Vec::new(),
        max_value: t.max_value,
        command_timeout: t.command_timeout,
    };
    c.negotiate()?;
    c.sign_in(t.user, t.password)?;
    let tcp = c.io.get_ref().tcp();
    tcp.set_read_timeout(Some(t.command_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

/// What a message handler did with a message.
enum Step {
    /// Read; more messages follow.
    More,
    /// Read; the answer ends.
    End,
    /// Not this handler's message.
    Skip,
}

impl Ttc for Conn {
    fn u8(&mut self) -> Result<u8, Fault> {
        if self.pos >= self.buf.len() {
            self.next_data()?;
        }
        let v = *self
            .buf
            .get(self.pos)
            .ok_or_else(|| bad("the answer ended early"))?;
        self.pos += 1;
        Ok(v)
    }

    fn take_into(&mut self, n: usize, out: &mut Vec<u8>) -> Result<(), Fault> {
        let mut left = n;
        while left > 0 {
            if self.pos >= self.buf.len() {
                self.next_data()?;
            }
            let avail = left.min(self.buf.len().saturating_sub(self.pos));
            let s = self
                .buf
                .get(self.pos..self.pos + avail)
                .ok_or_else(|| bad("the answer ended early"))?;
            out.extend_from_slice(s);
            self.pos += avail;
            left -= avail;
        }
        Ok(())
    }

    fn skip(&mut self, n: usize) -> Result<(), Fault> {
        let mut left = n;
        while left > 0 {
            if self.pos >= self.buf.len() {
                self.next_data()?;
            }
            let avail = left.min(self.buf.len().saturating_sub(self.pos));
            self.pos += avail;
            left -= avail;
        }
        Ok(())
    }
}

impl Conn {
    fn packet(&mut self) -> Result<(u8, u8, Vec<u8>), ConnectError> {
        read_packet(&mut self.io, true)
    }

    /// Reads the next data packet into the buffer.
    fn next_data(&mut self) -> Result<(), Fault> {
        loop {
            let (ptype, _, body) = self.packet()?;
            match ptype {
                packet::DATA => {
                    let mut r = proto::Rd::new(&body);
                    let flags = r.u16be()?;
                    if flags & packet::DATA_EOF != 0 {
                        return Err(Fault::Error(ConnectError::new(
                            ConnectErrorKind::Network,
                            format!("{PRODUCT}: the server closed the session"),
                        )));
                    }
                    self.buf = body;
                    self.pos = 2;
                    if self.buf.len() > 2 {
                        return Ok(());
                    }
                }
                packet::MARKER => return Err(Fault::Marker),
                packet::CONTROL => self.control(&body)?,
                other => return Err(bad(format!("a packet of type {other} in an answer"))),
            }
        }
    }

    /// A control packet: an in-band notification of a session ending is an error; others are
    /// ignored.
    fn control(&mut self, body: &[u8]) -> Result<(), Fault> {
        let mut r = proto::Rd::new(body);
        if r.u16be()? == 8 {
            r.skip(4)?;
            let number = r.u32be()?;
            if number != 0 {
                return Err(Fault::Error(ConnectError::new(
                    ConnectErrorKind::Network,
                    format!("{PRODUCT}: the server ended the session (ORA-{number:05})"),
                )));
            }
        }
        Ok(())
    }

    /// Answers a break marker: sends a reset marker, skips packets until the server's reset
    /// marker and the markers after it, and keeps the first data packet that follows.
    fn reset(&mut self) -> Result<(), ConnectError> {
        let reset = proto::packet(packet::MARKER, 0, &[1, 0, packet::MARKER_RESET], true)?;
        write_all(self.io.get_mut(), &reset)?;
        let mut seen = 0usize;
        loop {
            let (ptype, _, body) = self.packet()?;
            if ptype == packet::MARKER && body.get(2) == Some(&packet::MARKER_RESET) {
                break;
            }
            seen += 1;
            if seen > MAX_RESET_PACKETS {
                return Err(protocol("no reset marker came"));
            }
        }
        loop {
            let (ptype, _, body) = self.packet()?;
            match ptype {
                packet::MARKER => {}
                packet::DATA => {
                    self.buf = body;
                    self.pos = 2;
                    return Ok(());
                }
                other => return Err(protocol(format!("a packet of type {other} after a reset"))),
            }
        }
    }

    /// Sends a request in data packets of at most the agreed size.
    fn send(&mut self, payload: &[u8]) -> Result<(), ConnectError> {
        self.buf.clear();
        self.pos = 0;
        let room = self.sdu.saturating_sub(10).max(1);
        let w = self.io.get_mut();
        for chunk in payload.chunks(room) {
            let mut body = Vec::with_capacity(chunk.len() + 2);
            body.extend_from_slice(&[0, 0]);
            body.extend_from_slice(chunk);
            w.write_all(&proto::packet(packet::DATA, 0, &body, true)?)
                .map_err(|e| io_error(&e))?;
        }
        w.flush().map_err(|e| io_error(&e))
    }

    fn next_seq(&mut self) -> u8 {
        self.seq = self.seq.wrapping_add(1);
        if self.seq == 0 {
            self.seq = 1;
        }
        self.seq
    }

    /// The header of a function call, after the piggybacked closing of open cursors.
    fn function(&mut self, w: &mut Wr, code: u8) {
        if !self.to_close.is_empty() {
            let ids = std::mem::take(&mut self.to_close);
            let seq = self.next_seq();
            w.u8(msg::PIGGYBACK).u8(func::CLOSE_CURSORS).u8(seq);
            if self.fv >= ccap::FIELD_VERSION_23_1_EXT_1 {
                w.ub8(0);
            }
            w.u8(1).ub4(u32::try_from(ids.len()).unwrap_or(0));
            for id in ids {
                w.ub4(id);
            }
        }
        let seq = self.next_seq();
        w.u8(msg::FUNCTION).u8(code).u8(seq);
        if self.fv >= ccap::FIELD_VERSION_23_1_EXT_1 {
            w.ub8(0);
        }
    }

    /// Reads an answer, handing each message to `on` first: its error message, if it ends with one
    /// (number 0 when it is none, as at the end of a query's rows). A marker resets the connection
    /// once and reads on.
    fn answer<F>(&mut self, mut on: F) -> Result<Option<ServerError>, ConnectError>
    where
        F: FnMut(&mut Self, u8) -> Result<Step, Fault>,
    {
        let mut reset = false;
        loop {
            match self.messages(&mut on) {
                Ok(e) => return Ok(e),
                Err(Fault::Marker) if !reset => {
                    reset = true;
                    self.reset()?;
                }
                Err(f) => return Err(f.into_error()),
            }
        }
    }

    fn messages<F>(&mut self, on: &mut F) -> Result<Option<ServerError>, Fault>
    where
        F: FnMut(&mut Self, u8) -> Result<Step, Fault>,
    {
        loop {
            let t = self.u8()?;
            match on(self, t)? {
                Step::More => continue,
                Step::End => return Ok(None),
                Step::Skip => {}
            }
            let fv = self.fv;
            if let Some(end) = common(self, t, fv)? {
                return Ok(end);
            }
        }
    }

    /// The protocol and data-types messages: the server's national character set and TTC field
    /// version.
    fn negotiate(&mut self) -> Result<(), ConnectError> {
        let mut w = Wr::new();
        w.u8(msg::PROTOCOL).u8(6).u8(0).raw(DRIVER_NAME.as_bytes()).u8(0);
        self.send(&w.0)?;
        let mut server_fv = None;
        let e = self.answer(|c, t| {
            if t != msg::PROTOCOL {
                return Ok(Step::Skip);
            }
            c.u8()?; // server version
            c.u8()?;
            c.until_nul(MAX_TEXT)?; // banner
            c.u16le()?; // character set
            c.u8()?; // flags
            let n = c.u16le()?;
            c.skip(usize::from(n) * 5)?;
            let len = usize::from(c.u16be()?);
            let fdo = c.take(len)?;
            let ix = 6 + usize::from(*fdo.get(5).unwrap_or(&0)) + usize::from(*fdo.get(6).unwrap_or(&0));
            let (Some(hi), Some(lo)) = (fdo.get(ix + 3), fdo.get(ix + 4)) else {
                return Err(bad("a protocol answer without the national character set"));
            };
            c.ncharset = u16::from_be_bytes([*hi, *lo]);
            let caps = c.bytes(MAX_TEXT)?.unwrap_or_default();
            server_fv = caps.get(ccap::FIELD_VERSION).copied();
            c.bytes(MAX_TEXT)?; // runtime capabilities
            Ok(Step::End)
        })?;
        if let Some(e) = e.filter(|e| e.number != 0) {
            return Err(sql_error(&e));
        }
        let fv = server_fv.ok_or_else(|| protocol("a protocol answer without the server's capabilities"))?;
        if fv < ccap::FIELD_VERSION_12_2 {
            return Err(unsupported(format!(
                "{PRODUCT}: the server's TTC field version {fv} is older than Oracle Database 12.2's; \
                 BIcraft needs 12.2 or later"
            )));
        }
        self.fv = fv.min(FIELD_VERSION);
        let mut w = Wr::new();
        w.u8(msg::DATA_TYPES)
            .u16le(proto::CHARSET_AL32UTF8)
            .u16le(proto::CHARSET_AL32UTF8)
            .u8(1 | 2)
            .bytes(&proto::compile_caps(self.fv))
            .bytes(&proto::runtime_caps());
        for &(dt, conv, rep) in proto::DATA_TYPES {
            w.u16be(dt).u16be(conv).u16be(rep).u16be(0);
        }
        w.u16be(0);
        self.send(&w.0)?;
        let e = self.answer(|c, t| {
            if t != msg::DATA_TYPES {
                return Ok(Step::Skip);
            }
            for _ in 0..4096 {
                if c.u16be()? == 0 {
                    return Ok(Step::End);
                }
                if c.u16be()? != 0 {
                    c.skip(4)?;
                }
            }
            Err(bad("a data-types answer without its end"))
        })?;
        match e.filter(|e| e.number != 0) {
            Some(e) => Err(sql_error(&e)),
            None => Ok(()),
        }
    }

    /// A sign-in call's answer: its parameters.
    fn auth_answer(&mut self) -> Result<HashMap<String, String>, ConnectError> {
        let mut params = HashMap::new();
        let mut verifier = None;
        let e = self.answer(|c, t| {
            if t != msg::PARAMETER {
                return Ok(Step::Skip);
            }
            let n = c.ub2()?;
            for _ in 0..n {
                let key = c.str_with_length(MAX_TEXT)?.unwrap_or_default();
                let value = c.str_with_length(MAX_TEXT)?.unwrap_or_default();
                if key == "AUTH_VFR_DATA" {
                    verifier = Some(c.ub4()?);
                } else {
                    c.ub4()?;
                }
                if params.len() < 1024 {
                    params.insert(key, value);
                }
            }
            Ok(Step::More)
        })?;
        if let Some(e) = e.filter(|e| e.number != 0) {
            return Err(sql_error(&e));
        }
        if let Some(v) = verifier {
            params.insert("bicraft.verifier".into(), v.to_string());
        }
        Ok(params)
    }

    fn sign_in(&mut self, user: &str, password: &str) -> Result<(), ConnectError> {
        if user.is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!("{PRODUCT}: no user name"),
            ));
        }
        let mut w = Wr::new();
        self.function(&mut w, func::AUTH_PHASE_ONE);
        let user_len =
            u32::try_from(user.len()).map_err(|_| crate::proto::stopped("a user name too long"))?;
        w.u8(1)
            .ub4(user_len)
            .ub4(1)
            .u8(1)
            .ub4(5)
            .u8(1)
            .u8(1)
            .bytes(user.as_bytes());
        w.key_value("AUTH_TERMINAL", "unknown", 0)
            .key_value("AUTH_PROGRAM_NM", "bicraft", 0)
            .key_value("AUTH_MACHINE", "bicraft", 0)
            .key_value("AUTH_PID", "1", 0)
            .key_value("AUTH_SID", "bicraft", 0);
        self.send(&w.0)?;
        let params = self.auth_answer()?;
        let code = params
            .get("bicraft.verifier")
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or_else(|| protocol("a sign-in answer without the password verifier's type"))?;
        let challenge = auth::Challenge::of(code, &params)
            .map_err(|e| ConnectError::new(ConnectErrorKind::Unsupported, format!("{PRODUCT}: {e}")))?;
        let a = auth::answer(&challenge, password.as_bytes()).map_err(protocol)?;
        let mut pairs: Vec<(&str, String, u32)> = vec![("AUTH_SESSKEY", a.client_key.clone(), 1)];
        if let Some(k) = &a.speedy_key {
            pairs.push(("AUTH_PBKDF2_SPEEDY_KEY", k.clone(), 0));
        }
        pairs.push(("AUTH_PASSWORD", a.password.clone(), 0));
        pairs.push(("SESSION_CLIENT_CHARSET", "873".into(), 0));
        pairs.push(("SESSION_CLIENT_DRIVER_NAME", DRIVER_NAME.into(), 0));
        pairs.push(("SESSION_CLIENT_VERSION", client_version().to_string(), 0));
        pairs.push((
            "AUTH_ALTER_SESSION",
            "ALTER SESSION SET TIME_ZONE='+00:00'\0".into(),
            1,
        ));
        let mut w = Wr::new();
        self.function(&mut w, func::AUTH_PHASE_TWO);
        w.u8(1)
            .ub4(user_len)
            .ub4(1 | 0x100)
            .u8(1)
            .ub4(u32::try_from(pairs.len()).unwrap_or(0))
            .u8(1)
            .u8(1)
            .bytes(user.as_bytes());
        for (k, v, f) in &pairs {
            w.key_value(k, v, *f);
        }
        self.send(&w.0)?;
        let params = self.auth_answer()?;
        if !auth::server_proves(
            &a.session_key,
            params.get("AUTH_SVR_RESPONSE").map(String::as_str),
        ) {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                format!("{PRODUCT}: the server could not prove it knows the password; the sign-in stopped"),
            ));
        }
        Ok(())
    }

    /// Sends an execution of `sql`, which gives its first rows; or, of the open `cursor`, the types its columns are to
    /// be read in (`defined`), which its rows then come in.
    fn execute(&mut self, cursor: u32, sql: &str, defined: &[Column]) -> Result<(), ConnectError> {
        let parse = cursor == 0;
        let sql_len = u32::try_from(sql.len()).map_err(|_| crate::proto::stopped("a statement too long"))?;
        let columns = u32::try_from(defined.len()).map_err(|_| crate::proto::stopped("too many columns"))?;
        let mut w = Wr::new();
        self.function(&mut w, func::EXECUTE);
        w.ub4(if parse {
            exec::PARSE | exec::EXECUTE | exec::FETCH | exec::NOT_PLSQL
        } else {
            exec::DEFINE | exec::NOT_PLSQL
        })
        .ub4(cursor)
        .u8(u8::from(parse))
        .ub4(sql_len)
        .u8(1)
        .ub4(13)
        .u8(0)
        .u8(0)
        .ub4(0)
        .ub4(FETCH_ROWS)
        .ub4(MAX_LONG)
        .u8(0)
        .ub4(0) // binds
        .u8(0)
        .u8(0)
        .u8(0)
        .u8(0)
        .u8(0)
        .u8(u8::from(!defined.is_empty()))
        .ub4(columns)
        .ub4(0) // registration id (low)
        .u8(0)
        .u8(1)
        .u8(0)
        .ub4(0)
        .u8(0)
        .ub4(0)
        .ub4(0) // registration id (high)
        .u8(0)
        .ub4(0)
        .u8(0);
        if self.fv >= ccap::FIELD_VERSION_12_2 {
            w.u8(0).ub4(0).u8(0).ub4(0).u8(0);
            if self.fv >= ccap::FIELD_VERSION_12_2_EXT1 {
                w.u8(0).ub4(0);
            }
        }
        if parse {
            w.bytes(sql.as_bytes());
        }
        // al8i4: parse, execution count, …, is a query, …, execute flags
        let (count, flags) = if parse {
            (0, exec::FLAG_IMPLICIT_RESULTSET)
        } else {
            (FETCH_ROWS, 0)
        };
        for v in [u32::from(parse), count, 0, 0, 0, 0, 0, 1, 0, flags, 0, 0, 0] {
            w.ub4(v);
        }
        for c in defined {
            types::define(&mut w, c, self.fv);
        }
        self.send(&w.0)
    }

    /// Runs `sql` (a statement that returns no rows, e.g. `SELECT * FROM t WHERE 1 = 0`): its
    /// columns, those of a type BIcraft does not read too: a query that leaves them out runs.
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
        self.execute(0, sql, &[])?;
        let mut q = Query::new(max_rows);
        let mut cursor = 0u32;
        let mut first = true;
        loop {
            if !first {
                let mut w = Wr::new();
                self.function(&mut w, func::FETCH);
                w.ub4(cursor).ub4(FETCH_ROWS);
                self.send(&w.0)?;
            }
            let (ncharset, max_value) = (self.ncharset, self.max_value);
            let fv = self.fv;
            let e = self.answer(|c, t| q.message(c, t, fv, ncharset, max_value, sink))?;
            let e = e.ok_or_else(|| protocol("a query's answer without its end"))?;
            if e.cursor_id != 0 {
                cursor = e.cursor_id;
            }
            if e.number != 0 && e.number != ERR_NO_DATA_FOUND {
                if cursor != 0 {
                    self.to_close.push(cursor);
                }
                return Err(sql_error(&e));
            }
            if !q.described {
                if cursor != 0 {
                    self.to_close.push(cursor);
                }
                return Err(ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: the statement returned no rows"),
                ));
            }
            if e.number == ERR_NO_DATA_FOUND {
                break;
            }
            if cursor == 0 {
                return Err(protocol("an open query without its cursor"));
            }
            if first && q.columns.iter().any(Column::is_large) {
                // its large objects are asked for in their rows, before the first of them
                q.columns = std::mem::take(&mut q.columns)
                    .into_iter()
                    .map(Column::defined)
                    .collect();
                self.execute(cursor, "", &q.columns)?;
                let e = self.answer(|c, t| q.message(c, t, fv, ncharset, max_value, sink))?;
                match e {
                    None => {}
                    Some(e) if e.number == 0 => {}
                    Some(e) if e.number == ERR_NO_DATA_FOUND => break,
                    Some(e) => {
                        self.to_close.push(cursor);
                        return Err(sql_error(&e));
                    }
                }
            }
            first = false;
        }
        if cursor != 0 {
            self.to_close.push(cursor);
        }
        Ok(q.remote)
    }
}

/// The messages every answer may hold: `Some` with the answer's error message, if any, when it
/// ends the answer, `None` when more messages follow.
fn common<T: Ttc + ?Sized>(r: &mut T, t: u8, fv: u8) -> Result<Option<Option<ServerError>>, Fault> {
    Ok(match t {
        msg::ERROR => Some(Some(error_info(r, fv)?)),
        msg::STATUS => {
            r.ub4()?; // call status
            r.ub2()?; // sequence number
            Some(None)
        }
        msg::END_OF_RESPONSE => Some(None),
        msg::WARNING => {
            r.ub2()?; // number
            let len = r.ub2()?;
            r.ub2()?; // flags
            if len > 0 {
                r.bytes(MAX_TEXT)?;
            }
            None
        }
        msg::SERVER_SIDE_PIGGYBACK => {
            server_piggyback(r)?;
            None
        }
        msg::TOKEN => {
            r.ub8()?;
            None
        }
        msg::RENEGOTIATE => {
            return Err(Fault::Error(unsupported(format!(
                "{PRODUCT}: the server asked to renegotiate the session, which BIcraft does not do"
            ))));
        }
        msg::IMPLICIT_RESULTSET => {
            return Err(Fault::Error(unsupported(format!(
                "{PRODUCT}: the statement returned implicit results (PL/SQL), which BIcraft does not read"
            ))));
        }
        other => return Err(bad(format!("an answer message of type {other}"))),
    })
}

/// Reads one answer of a query from `r` (TTC bytes of the field version `fv`): its column
/// descriptions, its rows handed to `sink` (at most `max_rows`), and its closing error message,
/// if any (number 0 when more rows come, 1403 when none). The connection reads its answers the
/// same way; this form reads any byte source (fuzzing).
pub fn read_answer<T: Ttc + ?Sized>(
    r: &mut T,
    fv: u8,
    ncharset: u16,
    max_value: usize,
    max_rows: usize,
    sink: RowSink<'_>,
) -> Result<Option<ServerError>, Fault> {
    let mut q = Query::new(max_rows);
    loop {
        let t = r.u8()?;
        match q.message(r, t, fv, ncharset, max_value, sink)? {
            Step::More => continue,
            Step::End => return Ok(None),
            Step::Skip => {}
        }
        if let Some(end) = common(r, t, fv)? {
            return Ok(end);
        }
    }
}

/// An error message (also sent, with number 0 or 1403, at the end of a query's rows).
pub fn error_info<T: Ttc + ?Sized>(r: &mut T, fv: u8) -> Result<ServerError, Fault> {
    r.ub4()?; // call status
    r.ub2()?; // sequence number
    r.ub4()?; // current row
    r.ub2()?; // error number
    r.ub2()?; // array element errors
    r.ub2()?;
    let cursor_id = u32::from(r.ub2()?);
    r.sb2()?; // error position
    r.skip(6)?; // SQL type, fatal, flags, cursor options, UPI parameter, warning flags
    // the row id
    r.ub4()?;
    r.ub2()?;
    r.skip(1)?;
    r.ub4()?;
    r.ub2()?;
    r.ub4()?; // OS error
    r.skip(2)?; // statement and call numbers
    r.ub2()?; // padding
    r.ub4()?; // successful iterations
    r.bytes_with_length(MAX_TEXT)?;
    // batch errors: codes, offsets, messages
    let n = r.ub2()?;
    if n > 0 {
        let first = r.u8()?;
        for _ in 0..n {
            if first == proto::LONG_LENGTH {
                r.ub4()?;
            }
            r.ub2()?;
        }
        if first == proto::LONG_LENGTH {
            r.skip(1)?;
        }
    }
    let n = r.ub4()?;
    if n > 0 {
        if n > 65_535 {
            return Err(bad("too many batch error offsets"));
        }
        let first = r.u8()?;
        for _ in 0..n {
            if first == proto::LONG_LENGTH {
                r.ub4()?;
            }
            r.ub4()?;
        }
        if first == proto::LONG_LENGTH {
            r.skip(1)?;
        }
    }
    let n = r.ub2()?;
    if n > 0 {
        r.skip(1)?;
        for _ in 0..n {
            r.ub2()?;
            r.bytes(MAX_TEXT)?;
            r.skip(2)?;
        }
    }
    let number = r.ub4()?;
    r.ub8()?; // row count
    if fv >= ccap::FIELD_VERSION_20_1 {
        r.ub4()?; // SQL type
        r.ub4()?; // server checksum
    }
    let message = if number != 0 {
        r.bytes(MAX_TEXT)?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    Ok(ServerError {
        number,
        cursor_id,
        message,
    })
}

fn server_piggyback<T: Ttc + ?Sized>(r: &mut T) -> Result<(), Fault> {
    match r.u8()? {
        1 | 3 => {}
        2 => {
            r.ub2()?;
            r.bytes(MAX_TEXT)?;
        }
        4 => {
            r.ub2()?;
            r.skip(1)?;
            let n = r.ub2()?;
            if n > 0 {
                r.skip(1)?;
                for _ in 0..n {
                    if r.ub2()? > 0 {
                        r.bytes(MAX_TEXT)?;
                    }
                    if r.ub2()? > 0 {
                        r.bytes(MAX_TEXT)?;
                    }
                    r.ub2()?;
                }
            }
            r.ub4()?; // session flags
            r.ub4()?; // session id
            r.ub2()?; // serial number
        }
        5 => {
            r.ub2()?;
            r.skip(1)?;
            let n = r.ub2()?;
            r.skip(1)?;
            keyword_pairs(r, n)?;
            r.ub4()?;
        }
        7 => {
            r.bytes_with_length(MAX_TEXT)?;
        }
        8 => {
            r.ub2()?;
            r.skip(1)?;
            r.ub4()?;
            r.ub4()?;
            r.skip(1)?;
            r.bytes_with_length(MAX_TEXT)?;
        }
        9 => {
            r.ub2()?;
            r.skip(1)?;
        }
        10 => {
            r.ub2()?;
            r.skip(1)?;
            r.ub8()?;
            r.ub8()?;
            r.ub8()?;
        }
        other => return Err(bad(format!("a server piggyback of type {other}"))),
    }
    Ok(())
}

fn keyword_pairs<T: Ttc + ?Sized>(r: &mut T, n: u16) -> Result<(), Fault> {
    for _ in 0..n {
        if r.ub2()? > 0 {
            r.bytes(MAX_TEXT)?;
        }
        if r.ub2()? > 0 {
            r.bytes(MAX_TEXT)?;
        }
        r.ub2()?;
    }
    Ok(())
}

/// The client version BIcraft reports: its own version packed as a driver's (major << 24 |
/// minor << 20 | patch << 12).
fn client_version() -> u32 {
    let part = |s: Option<&str>| s.and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let mut v = env!("CARGO_PKG_VERSION").split('.');
    let (major, minor, patch) = (part(v.next()), part(v.next()), part(v.next()));
    (major.min(255) << 24) | (minor.min(15) << 20) | (patch.min(255) << 12)
}

/// The state of a query's answers.
struct Query {
    columns: Vec<Column>,
    remote: Vec<RemoteColumn>,
    described: bool,
    /// The columns the next row sends (the others repeat the previous row's value).
    bits: Option<Vec<u8>>,
    last: Vec<RemoteValue>,
    kept: usize,
    max_rows: usize,
}

impl Query {
    fn new(max_rows: usize) -> Self {
        Self {
            columns: Vec::new(),
            remote: Vec::new(),
            described: false,
            bits: None,
            last: Vec::new(),
            kept: 0,
            max_rows,
        }
    }

    fn message<T: Ttc + ?Sized>(
        &mut self,
        c: &mut T,
        t: u8,
        fv: u8,
        ncharset: u16,
        max_value: usize,
        sink: RowSink<'_>,
    ) -> Result<Step, Fault> {
        match t {
            msg::DESCRIBE_INFO => {
                c.bytes(MAX_TEXT)?;
                c.ub4()?; // largest row
                let n = c.ub4()?;
                if n > MAX_COLUMNS {
                    return Err(bad(format!("an answer of {n} columns")));
                }
                if n > 0 {
                    c.u8()?;
                }
                let mut columns = Vec::with_capacity(usize::try_from(n).unwrap_or(0));
                for _ in 0..n {
                    columns.push(types::describe_column(c, fv)?);
                }
                c.bytes_with_length(MAX_TEXT)?;
                for _ in 0..4 {
                    c.ub4()?;
                }
                c.bytes_with_length(MAX_TEXT)?;
                if columns.is_empty() {
                    return Err(bad("an answer without columns"));
                }
                // no row is asked for: only the columns are described (`Conn::describe`)
                let read = columns.iter().filter(|_| self.max_rows > 0);
                for col in read {
                    if let Some(why) = types::refused(col.ora) {
                        return Err(Fault::Error(ConnectError::new(
                            ConnectErrorKind::DataSource,
                            format!(
                                "{PRODUCT}: column `{}` is {why}, which BIcraft does not read yet",
                                col.name
                            ),
                        )));
                    }
                }
                self.remote = columns.iter().map(types::column).collect();
                self.last = vec![RemoteValue::Null; columns.len()];
                self.columns = columns;
                self.described = true;
                Ok(Step::More)
            }
            msg::ROW_HEADER => {
                c.u8()?;
                c.ub2()?;
                c.ub4()?;
                c.ub4()?;
                c.ub2()?;
                let n = c.ub4()?;
                if n > 0 {
                    c.u8()?;
                    let len = usize::try_from(n).map_err(|_| bad("a bit vector too long"))?;
                    if len > self.columns.len().div_ceil(8).max(1) {
                        return Err(bad("a bit vector longer than the columns"));
                    }
                    self.bits = Some(c.take(len)?);
                }
                c.bytes_with_length(MAX_TEXT)?;
                Ok(Step::More)
            }
            msg::BIT_VECTOR => {
                c.ub2()?;
                let len = self.columns.len().div_ceil(8);
                self.bits = Some(c.take(len)?);
                Ok(Step::More)
            }
            msg::ROW_DATA => {
                if !self.described {
                    return Err(bad("a row before its columns"));
                }
                if self.columns.iter().any(Column::is_large) {
                    return Err(bad("a row with a large object before its type was asked for"));
                }
                let bits = self.bits.take();
                let mut row = Vec::with_capacity(self.columns.len());
                for (i, col) in self.columns.iter().enumerate() {
                    let sent = match &bits {
                        None => true,
                        Some(b) => b.get(i / 8).is_some_and(|x| x & (1 << (i % 8)) != 0),
                    };
                    row.push(if sent {
                        types::value(c, col, ncharset, max_value)?
                    } else {
                        self.last.get(i).cloned().unwrap_or(RemoteValue::Null)
                    });
                }
                if self.kept >= self.max_rows {
                    return Err(Fault::Error(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{PRODUCT}: the query returned more than {} rows", self.max_rows),
                    )));
                }
                self.kept += 1;
                self.last.clone_from(&row);
                sink(&self.remote, row)?;
                Ok(Step::More)
            }
            msg::PARAMETER => {
                let n = c.ub2()?;
                for _ in 0..n {
                    c.ub4()?;
                }
                let n = c.ub2()?;
                c.skip(usize::from(n))?;
                let n = c.ub2()?;
                keyword_pairs(c, n)?;
                let n = c.ub2()?;
                c.skip(usize::from(n))?;
                Ok(Step::More)
            }
            msg::IO_VECTOR => Err(bad("an I/O vector, which answers PL/SQL binds")),
            _ => Ok(Step::Skip),
        }
    }
}

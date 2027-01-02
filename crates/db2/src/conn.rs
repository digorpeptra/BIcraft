//! One DRDA connection to a Db2 server (The Open Group, *DRDA Version 5*, Volume 1, "Connection
//! flows" and "SQL statement flows"; Volume 3 *DDM* for each command): TCP and TLS, then
//!
//! 1. `EXCSAT`: the managers and levels both sides speak (SQL application manager level 7 at
//!    least; the Unicode manager 1208 makes DDM's own character parameters UTF-8, else they are
//!    EBCDIC);
//! 2. `ACCSEC` and `SECCHK`: the security mechanism of a user id and a password (`USRIDPWD`),
//!    sent inside TLS only, and the server's verdict (`SECCHKCD`);
//! 3. `ACCRDB`: the database, bicraft's data representation (`QTDSQLASC`, UTF-8 text) and the
//!    server's, which its answers are read in;
//!
//! then each statement is prepared in a section of the dynamic SQL package `NULLID.SYSSH200`
//! (`PRPSQLSTT`, which returns its column descriptions, `SQLDARD`), opened as a query
//! (`OPNQRY`: the answer's descriptor `QRYDSC` and its first query blocks `QRYDTA`), continued
//! (`CNTQRY`) until the end of its rows, closed (`CLSQRY`, unless the server closed it with
//! `ENDQRYRM`) and committed (`RDBCMM`), so it holds no lock. Each statement must finish within
//! the command timeout, and the sign-in within the connect and command timeouts, however slowly
//! the server sends ([`Timed`]); a continuation must bring rows or the end.
//!
//! Role: connect connector

use std::collections::VecDeque;
use std::io::{BufReader, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteColumn, RemoteValue};
use bicraft_data::wire::{self, Timed};
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::ccsid;
use crate::ddm::{self, Ddm, PRODUCT, cp, dss, io_error, protocol};
use crate::types::{self, Described, Due, Fd, Kind, Rep, Row, Short, Slot, Sqlca};

/// What [`open`] needs.
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub user: &'a str,
    pub password: &'a str,
    pub database: &'a str,
    /// The package collection of the dynamic SQL packages (`NULLID`).
    pub collection: &'a str,
    pub tls: Arc<ClientConfig>,
    pub connect_timeout: Duration,
    pub command_timeout: Duration,
    pub max_reply: usize,
    pub max_value: usize,
}

type Stream = StreamOwned<ClientConnection, Timed<TcpStream>>;

/// bicraft's product id (`PRDID`: three letters, version, release, modification).
pub const PRDID: &str = "BIC00500";
/// The dynamic SQL package statements are prepared in: small, `WITH HOLD`, cursor stability.
pub const PACKAGE: &str = "SYSSH200";
/// The consistency token of Db2's dynamic SQL packages.
pub const CONSISTENCY_TOKEN: &[u8; 8] = b"SYSLVL01";
/// The query block size asked for.
pub const BLOCK: u32 = 32767;

/// `RTNEXTDTA`: the large objects of all the rows of a block come with it.
const RTNEXTALL: u8 = 0x02;

/// An open, authenticated connection.
pub struct Conn {
    io: BufReader<Box<Stream>>,
    corr: u16,
    /// DDM character parameters in UTF-8 (the Unicode manager was agreed), else EBCDIC.
    utf8: bool,
    rep: Rep,
    /// `PKGNAMCSN` of the statements' section.
    package: Vec<u8>,
    /// The server's product id (`SQL` Db2 for Linux, UNIX and Windows, `DSN` Db2 for z/OS, `QSQ`
    /// Db2 for i).
    pub product: String,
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

/// The objects of a reply chain: code point and data.
type Reply = Vec<(u16, Vec<u8>)>;

fn unsupported(m: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, m.into())
}

/// An SQLCA's error as the M error Power Query shows (`DataSource.Error`, "Db2: SQLCODE …"); a
/// security failure (SQLSTATE class 28, SQLCODE -30082) is a credentials error.
pub fn sql_error(ca: &Sqlca) -> ConnectError {
    let kind = if ca.state.starts_with("28") || ca.code == -30082 {
        ConnectErrorKind::Credentials
    } else {
        ConnectErrorKind::DataSource
    };
    let tokens = if ca.tokens.is_empty() {
        String::new()
    } else {
        format!(": {}", ca.tokens)
    };
    ConnectError::new(
        kind,
        format!("{PRODUCT}: SQLCODE {}, SQLSTATE {}{tokens}", ca.code, ca.state),
    )
}

/// The text of a refused sign-in (`SECCHKCD`).
fn secchk_reason(code: u8) -> String {
    let why = match code {
        0x01 => "the security mechanism is not supported",
        0x0A | 0x0B => "the server's security service failed",
        0x0E => "the password has expired",
        0x0F => "the password is not valid",
        0x10 => "the password is missing",
        0x12 => "the user id is missing",
        0x13 => "the user id is not valid",
        0x14 => "the user id is revoked",
        _ => "the sign-in was refused",
    };
    format!("{PRODUCT}: {why} (SECCHKCD 0x{code:02X})")
}

fn rep_error(e: Short) -> ConnectError {
    match e {
        Short::More => protocol("a message ended early"),
        Short::Bad(m) => protocol(m),
    }
}

/// `name` padded with blanks to 18 bytes of DDM characters (`RDBNAM`, the package names).
fn padded(bytes: Vec<u8>, blank: u8, what: &str) -> Result<Vec<u8>, ConnectError> {
    if bytes.len() > 18 {
        return Err(unsupported(format!(
            "{PRODUCT}: the {what} is longer than 18 bytes, which bicraft does not send yet"
        )));
    }
    let mut v = bytes;
    v.resize(18, blank);
    Ok(v)
}

/// Connects, signs in and accesses the database.
pub fn open(t: &Target<'_>) -> Result<Conn, ConnectError> {
    let tcp = wire::tcp(PRODUCT, t.host, t.port, t.connect_timeout)?;
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(t.connect_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.connect_timeout)))
        .map_err(|e| io_error(&e))?;
    let mut tcp = Timed::new(tcp);
    tcp.start(t.connect_timeout.saturating_add(t.command_timeout));
    let stream = crate::tls::TLS.handshake(tcp, Arc::clone(&t.tls), t.host)?;
    let mut c = Conn {
        io: BufReader::with_capacity(64 << 10, Box::new(stream)),
        corr: 0,
        utf8: false,
        rep: Rep::client(),
        package: Vec::new(),
        product: String::new(),
        max_reply: t.max_reply,
        max_value: t.max_value,
        command_timeout: t.command_timeout,
    };
    c.exchange_attributes()?;
    let rdb = c.rdbnam(t.database)?;
    c.sign_in(&rdb, t.user, t.password)?;
    c.access(&rdb)?;
    let blank = if c.utf8 { b' ' } else { 0x40 };
    let mut package = rdb;
    package.extend(padded(c.ddm(t.collection)?, blank, "package collection")?);
    package.extend(padded(c.ddm(PACKAGE)?, blank, "package")?);
    package.extend_from_slice(CONSISTENCY_TOKEN);
    package.extend_from_slice(&1u16.to_be_bytes());
    c.package = package;
    let tcp = c.io.get_ref().sock.get_ref();
    tcp.set_read_timeout(Some(t.command_timeout))
        .and_then(|()| tcp.set_write_timeout(Some(t.command_timeout)))
        .map_err(|e| io_error(&e))?;
    Ok(c)
}

/// The rows of an open query, handed on as their bytes arrive: a row may span two blocks, and waits for its large
/// objects, which follow its block. One row's large objects are held at a time.
struct Rows {
    /// A column holds large objects.
    large: bool,
    slots: Vec<Slot>,
    rep: Rep,
    max_value: usize,
    max_rows: usize,
    /// The start of a row whose end comes with the next block.
    pending: Vec<u8>,
    /// Rows read and not handed on: the first waits for the next large object.
    waiting: VecDeque<(Vec<RemoteValue>, VecDeque<Due>)>,
    kept: usize,
    /// The end of the answer was read.
    ended: bool,
}

impl Rows {
    /// A query block (`QRYDTA`).
    fn block(
        &mut self,
        data: &[u8],
        columns: &[RemoteColumn],
        sink: RowSink<'_>,
    ) -> Result<(), ConnectError> {
        self.pending.extend_from_slice(data);
        let mut fd = Fd::new(&self.pending, self.rep);
        while fd.rest() > 0 && !self.ended {
            let (row, due) = match types::row(&mut fd, &self.slots, self.max_value) {
                Ok(Row::Values(v)) => (v, Vec::new()),
                Ok(Row::Waiting(v, due)) => (v, due),
                Ok(Row::Skip) => continue,
                Ok(Row::End) => {
                    self.ended = true;
                    continue;
                }
                Ok(Row::Error(ca)) => return Err(sql_error(&ca)),
                Err(Short::More) => break,
                Err(Short::Bad(m)) => return Err(protocol(m)),
            };
            if self.kept >= self.max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: the query returned more than {} rows", self.max_rows),
                ));
            }
            self.kept += 1;
            if due.is_empty() && self.waiting.is_empty() {
                sink(columns, row)?;
            } else {
                self.waiting.push_back((row, due.into()));
            }
        }
        let used = fd.pos;
        self.pending.drain(..used.min(self.pending.len()));
        Ok(())
    }

    /// A large object (`EXTDTA`): the next one the first row waits for.
    fn object(
        &mut self,
        data: &[u8],
        columns: &[RemoteColumn],
        sink: RowSink<'_>,
    ) -> Result<(), ConnectError> {
        let Some((row, due)) = self.waiting.front_mut() else {
            return Err(protocol("a large object (EXTDTA) no row waits for"));
        };
        if let Some(d) = due.pop_front()
            && let Some(cell) = row.get_mut(d.at)
        {
            *cell = d.read(data).map_err(rep_error)?;
        }
        while self.waiting.front().is_some_and(|(_, due)| due.is_empty()) {
            if let Some((row, _)) = self.waiting.pop_front() {
                sink(columns, row)?;
            }
        }
        Ok(())
    }
}

impl Conn {
    /// DDM characters of `text`: UTF-8 once the Unicode manager is agreed, else EBCDIC.
    fn ddm(&self, text: &str) -> Result<Vec<u8>, ConnectError> {
        if self.utf8 {
            Ok(text.as_bytes().to_vec())
        } else {
            ccsid::ebcdic(text).map_err(|e| unsupported(format!("{PRODUCT}: {e}")))
        }
    }

    fn rdbnam(&self, database: &str) -> Result<Vec<u8>, ConnectError> {
        let blank = if self.utf8 { b' ' } else { 0x40 };
        padded(self.ddm(database)?, blank, "database name")
    }

    /// Sends a command, and the object that goes with it in the same chain.
    fn send(&mut self, command: &Ddm, object: Option<&Ddm>) -> Result<(), ConnectError> {
        self.corr = self.corr.wrapping_add(1).max(1);
        let flags = if object.is_some() {
            dss::CHAINED | dss::SAME_CORRELATOR
        } else {
            0
        };
        let mut bytes = ddm::frame(dss::REQUEST, flags, self.corr, &command.encode());
        if let Some(o) = object {
            bytes.extend(ddm::frame(dss::OBJECT, 0, self.corr, &o.encode()));
        }
        let w = self.io.get_mut();
        w.write_all(&bytes)
            .and_then(|()| w.flush())
            .map_err(|e| io_error(&e))
    }

    /// The objects of the reply chain to the last command.
    fn reply(&mut self) -> Result<Reply, ConnectError> {
        self.reply_to(&mut |_, data| Ok(Some(data)))
    }

    /// [`Conn::reply`] showing each object to `taken` as it arrives: what it returns is kept in the reply, and only
    /// that counts towards the largest one.
    fn reply_to(
        &mut self,
        taken: &mut dyn FnMut(u16, Vec<u8>) -> Result<Option<Vec<u8>>, ConnectError>,
    ) -> Result<Reply, ConnectError> {
        let mut out = Vec::new();
        let mut total = 0usize;
        // (an object taken is counted by who takes it: a server cannot send more than it waits for)
        let mut structures = 0usize;
        while structures < 100_000 {
            let d = ddm::read_dss(&mut self.io, self.max_reply)?;
            if !matches!(d.kind, dss::REPLY | dss::OBJECT) {
                return Err(protocol("a data stream structure that is not a reply"));
            }
            if d.corr != self.corr {
                return Err(protocol("a reply to another request"));
            }
            let kept = out.len();
            for (code, data) in ddm::objects(&d.data)? {
                let Some(data) = taken(code, data.to_vec())? else {
                    continue;
                };
                total = total.saturating_add(data.len());
                if total > self.max_reply {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{PRODUCT}: an answer larger than {} bytes", self.max_reply),
                    ));
                }
                out.push((code, data));
            }
            if !d.chained {
                return Ok(out);
            }
            structures += usize::from(out.len() > kept || d.data.is_empty());
        }
        Err(protocol("a reply chain that does not end"))
    }

    /// The error a reply carries: the first SQLCA with a negative SQLCODE, else the first reply
    /// message of severity ERROR or worse.
    fn error_of(&self, reply: &Reply) -> Result<Option<ConnectError>, ConnectError> {
        for (code, data) in reply {
            if *code == cp::SQLCARD
                && let Some(ca) = types::sqlca(&mut Fd::new(data, self.rep)).map_err(rep_error)?
                && ca.code < 0
            {
                return Ok(Some(sql_error(&ca)));
            }
        }
        for (code, data) in reply {
            if matches!(
                *code,
                cp::SQLCARD | cp::SQLDARD | cp::QRYDSC | cp::QRYDTA | cp::EXTDTA
            ) {
                continue;
            }
            let severity = ddm::param_u16(data, cp::SVRCOD)?.unwrap_or(0);
            if severity >= 8 {
                let kind = match *code {
                    cp::RDBATHRM => ConnectErrorKind::Credentials,
                    cp::RDBNFNRM | cp::RDBAFLRM | cp::SQLERRRM | cp::OPNQFLRM => ConnectErrorKind::DataSource,
                    _ => ConnectErrorKind::Network,
                };
                return Ok(Some(ConnectError::new(
                    kind,
                    format!(
                        "{PRODUCT}: the server answered {} (severity {severity})",
                        ddm::reply_name(*code)
                    ),
                )));
            }
        }
        Ok(None)
    }

    /// The reply to the last command, failed with its error if it carries one.
    fn checked_reply(&mut self) -> Result<Reply, ConnectError> {
        let r = self.reply()?;
        self.checked(r)
    }

    /// `r`, failed with its error if it carries one.
    fn checked(&self, r: Reply) -> Result<Reply, ConnectError> {
        match self.error_of(&r)? {
            Some(e) => Err(e),
            None => Ok(r),
        }
    }

    fn exchange_attributes(&mut self) -> Result<(), ConnectError> {
        let mut levels = Vec::new();
        for (manager, level) in [
            (cp::AGENT, 7u16),
            (cp::SQLAM, 7),
            (cp::RDB, 7),
            (cp::SECMGR, 7),
            (cp::CMNTCPIP, 5),
            (cp::UNICODEMGR, ccsid::UTF8),
        ] {
            levels.extend_from_slice(&manager.to_be_bytes());
            levels.extend_from_slice(&level.to_be_bytes());
        }
        let e = |t: &str| ccsid::ebcdic(t).unwrap_or_default();
        let excsat = Ddm::new(cp::EXCSAT)
            .bytes(cp::EXTNAM, &e("bicraft"))
            .bytes(cp::MGRLVLLS, &levels)
            .bytes(cp::SRVCLSNM, &e("BICRAFT"))
            .bytes(cp::SRVNAM, &e("bicraft"))
            .bytes(cp::SRVRLSLV, &e(PRDID));
        self.send(&excsat, None)?;
        let r = self.checked_reply()?;
        let data = r
            .iter()
            .find(|(c, _)| *c == cp::EXCSATRD)
            .map(|(_, d)| d.as_slice())
            .ok_or_else(|| protocol("no answer to the exchange of server attributes (EXCSATRD)"))?;
        let mut sqlam = None;
        if let Some(list) = ddm::param(data, cp::MGRLVLLS)? {
            for [m0, m1, l0, l1] in list.as_chunks::<4>().0 {
                let manager = u16::from_be_bytes([*m0, *m1]);
                let level = u16::from_be_bytes([*l0, *l1]);
                match manager {
                    cp::SQLAM => sqlam = Some(level),
                    cp::UNICODEMGR => self.utf8 = level == ccsid::UTF8,
                    _ => {}
                }
            }
        }
        match sqlam {
            Some(l) if l >= 7 => Ok(()),
            l => {
                let class = ddm::param(data, cp::SRVCLSNM)?
                    .map(ccsid::ddm_text)
                    .unwrap_or_default();
                Err(unsupported(format!(
                    "{PRODUCT}: the server ({}) speaks SQL application manager level {}; bicraft needs level 7 or later",
                    class.trim(),
                    l.map_or("none".to_string(), |l| l.to_string())
                )))
            }
        }
    }

    fn sign_in(&mut self, rdb: &[u8], user: &str, password: &str) -> Result<(), ConnectError> {
        let accsec = Ddm::new(cp::ACCSEC)
            .u16(cp::SECMEC, ddm::USRIDPWD)
            .bytes(cp::RDBNAM, rdb);
        self.send(&accsec, None)?;
        let r = self.checked_reply()?;
        let data = r
            .iter()
            .find(|(c, _)| *c == cp::ACCSECRD)
            .map(|(_, d)| d.as_slice())
            .ok_or_else(|| protocol("no answer to the security mechanism (ACCSECRD)"))?;
        let offered: Vec<u16> = ddm::param(data, cp::SECMEC)?
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_be_bytes(*p))
            .collect();
        if let Some([code]) = ddm::param(data, cp::SECCHKCD)?
            && *code != 0
        {
            return Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                secchk_reason(*code),
            ));
        }
        if !offered.contains(&ddm::USRIDPWD) {
            let list: Vec<String> = offered.iter().map(u16::to_string).collect();
            return Err(unsupported(format!(
                "{PRODUCT}: the server accepts only the security mechanisms {} ; bicraft signs in with a user id and \
                 password (USRIDPWD, 3) inside TLS",
                list.join(", ")
            )));
        }
        let user = self.ddm(user)?;
        let password = self.ddm(password)?;
        let secchk = Ddm::new(cp::SECCHK)
            .u16(cp::SECMEC, ddm::USRIDPWD)
            .bytes(cp::RDBNAM, rdb)
            .bytes(cp::USRID, &user)
            .bytes(cp::PASSWORD, &password);
        self.send(&secchk, None)?;
        // a refusal is SECCHKRM at severity 8: its verdict says why, before any other error
        let r = self.reply()?;
        let Some(data) = r
            .iter()
            .find(|(c, _)| *c == cp::SECCHKRM)
            .map(|(_, d)| d.as_slice())
        else {
            return Err(self
                .error_of(&r)?
                .unwrap_or_else(|| protocol("no answer to the sign-in (SECCHKRM)")));
        };
        match ddm::param(data, cp::SECCHKCD)? {
            Some([0]) => Ok(()),
            Some([code]) => Err(ConnectError::new(
                ConnectErrorKind::Credentials,
                secchk_reason(*code),
            )),
            _ => Err(protocol("a sign-in answer without its verdict (SECCHKCD)")),
        }
    }

    fn access(&mut self, rdb: &[u8]) -> Result<(), ConnectError> {
        let overrides = Ddm::new(cp::TYPDEFOVR)
            .u16(cp::CCSIDSBC, ccsid::UTF8)
            .u16(cp::CCSIDDBC, ccsid::UTF16)
            .u16(cp::CCSIDMBC, ccsid::UTF8);
        let accrdb = Ddm::new(cp::ACCRDB)
            .bytes(cp::RDBNAM, rdb)
            .u16(cp::RDBACCCL, cp::SQLAM)
            .bytes(cp::PRDID, &self.ddm(PRDID)?)
            .bytes(cp::TYPDEFNAM, &self.ddm("QTDSQLASC")?)
            .object(&overrides);
        self.send(&accrdb, None)?;
        let r = self.reply()?;
        let Some(data) = r.iter().find(|(c, _)| *c == cp::ACCRDBRM).map(|(_, d)| d.clone()) else {
            return Err(self
                .error_of(&r)?
                .unwrap_or_else(|| protocol("no answer to the database access (ACCRDBRM)")));
        };
        let typdef = ddm::param(&data, cp::TYPDEFNAM)?
            .map(ccsid::ddm_text)
            .ok_or_else(|| protocol("a database access answer without the server's data representation"))?;
        let (mut sbcs, mut mixed, mut graphic) = (None, None, None);
        if let Some(ovr) = ddm::param(&data, cp::TYPDEFOVR)? {
            sbcs = ddm::param_u16(ovr, cp::CCSIDSBC)?;
            mixed = ddm::param_u16(ovr, cp::CCSIDMBC)?;
            graphic = ddm::param_u16(ovr, cp::CCSIDDBC)?;
        }
        self.rep =
            Rep::new(&typdef, sbcs, mixed, graphic).map_err(|e| unsupported(format!("{PRODUCT}: {e}")))?;
        self.product = ddm::param(&data, cp::PRDID)?
            .map(ccsid::ddm_text)
            .unwrap_or_default()
            .trim()
            .to_string();
        if let Some(e) = self.error_of(&r)? {
            return Err(e);
        }
        Ok(())
    }

    /// Prepares `sql`: its columns (none for a statement without rows).
    pub fn describe(&mut self, sql: &str) -> Result<Vec<Described>, ConnectError> {
        self.io.get_mut().sock.start(self.command_timeout);
        self.described(sql)
    }

    /// [`Conn::describe`] on the statement's running clock.
    fn described(&mut self, sql: &str) -> Result<Vec<Described>, ConnectError> {
        let prepare = Ddm::new(cp::PRPSQLSTT)
            .bytes(cp::PKGNAMCSN, &self.package)
            .u8(cp::RTNSQLDA, ddm::TRUE)
            .u8(cp::TYPSQLDA, 0);
        // SQLSTT: the statement as nullable mixed characters (a 4-byte count, then UTF-8), the
        // single-byte form null
        let text = sql.as_bytes();
        let n = u32::try_from(text.len())
            .map_err(|_| unsupported(format!("{PRODUCT}: the statement is too long")))?;
        let mut stt = Vec::with_capacity(text.len() + 6);
        stt.push(0);
        stt.extend_from_slice(&n.to_be_bytes());
        stt.extend_from_slice(text);
        stt.push(0xFF);
        let stt = Ddm {
            cp: cp::SQLSTT,
            data: stt,
        };
        self.send(&prepare, Some(&stt))?;
        let r = self.checked_reply()?;
        let data = r
            .iter()
            .find(|(c, _)| *c == cp::SQLDARD)
            .map(|(_, d)| d.as_slice())
            .ok_or_else(|| protocol("no description of the statement (SQLDARD)"))?;
        let (ca, cols) = types::sqldard(&mut Fd::new(data, self.rep)).map_err(rep_error)?;
        if let Some(ca) = ca.filter(|c| c.code < 0) {
            return Err(sql_error(&ca));
        }
        Ok(cols)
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
        self.io.get_mut().sock.start(self.command_timeout);
        let described = self.described(sql)?;
        if described.is_empty() {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                format!("{PRODUCT}: the statement returned no rows"),
            ));
        }
        let columns: Vec<RemoteColumn> = described.iter().map(types::column).collect();
        let open = Ddm::new(cp::OPNQRY)
            .bytes(cp::PKGNAMCSN, &self.package)
            .u32(cp::QRYBLKSZ, BLOCK)
            .u16(cp::MAXBLKEXT, 0xFFFF)
            .u8(cp::QRYCLSIMP, 1);
        self.send(&open, None)?;
        let r = self.checked_reply()?;
        let instance = r
            .iter()
            .find(|(c, _)| *c == cp::OPNQRYRM)
            .map(|(_, d)| ddm::param(d, cp::QRYINSID).map(|p| p.map(<[u8]>::to_vec)))
            .transpose()?
            .flatten();
        if !r.iter().any(|(c, _)| *c == cp::OPNQRYRM) {
            return Err(protocol("no answer to the opening of the query (OPNQRYRM)"));
        }
        let descriptor: Vec<u8> = r
            .iter()
            .filter(|(c, _)| *c == cp::QRYDSC)
            .flat_map(|(_, d)| d.iter().copied())
            .collect();
        let wires = types::qrydsc(&descriptor).map_err(protocol)?;
        if wires.len() != described.len() {
            return Err(protocol(format!(
                "the query's descriptor has {} columns, its description {}",
                wires.len(),
                described.len()
            )));
        }
        let mut slots = Vec::with_capacity(wires.len());
        for (w, d) in wires.iter().zip(&described) {
            let kind = types::kind(*w, d, self.rep).map_err(|e| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("{PRODUCT}: column `{}` is {e}", d.name),
                )
            })?;
            slots.push(Slot {
                kind,
                nullable: w.nullable,
            });
        }
        let mut rows = Rows {
            large: slots.iter().any(|s| matches!(s.kind, Kind::Lob { .. })),
            slots,
            rep: self.rep,
            max_value: self.max_value,
            max_rows,
            pending: Vec::new(),
            waiting: VecDeque::new(),
            kept: 0,
            ended: false,
        };
        let mut closed = false;
        for (code, data) in &r {
            match *code {
                cp::QRYDTA => rows.block(data, &columns, sink)?,
                cp::EXTDTA => rows.object(data, &columns, sink)?,
                cp::ENDQRYRM => closed = true,
                _ => {}
            }
        }
        loop {
            if closed && !rows.ended && !rows.pending.is_empty() {
                return Err(protocol("a message ended early"));
            }
            if !rows.waiting.is_empty() {
                return Err(protocol("a row without its large object (EXTDTA)"));
            }
            if rows.ended || closed {
                break;
            }
            if rows.pending.len() > self.max_reply {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{PRODUCT}: a row larger than {} bytes", self.max_reply),
                ));
            }
            let mut more = Ddm::new(cp::CNTQRY)
                .bytes(cp::PKGNAMCSN, &self.package)
                .u32(cp::QRYBLKSZ, BLOCK);
            if let Some(id) = &instance {
                more = more.bytes(cp::QRYINSID, id);
            }
            more = more.u16(cp::MAXBLKEXT, 0xFFFF);
            if rows.large {
                // (those of every row of the block; by default a block would hold one row)
                more = more.u8(cp::RTNEXTDTA, RTNEXTALL);
            }
            self.send(&more, None)?;
            let mut moved = false;
            let reply = self.reply_to(&mut |code, data| {
                match code {
                    cp::QRYDTA if data.is_empty() => return Ok(Some(data)),
                    cp::QRYDTA => {
                        moved = true;
                        rows.block(&data, &columns, sink)?;
                    }
                    cp::EXTDTA => rows.object(&data, &columns, sink)?,
                    _ => return Ok(Some(data)),
                }
                Ok(None)
            })?;
            let reply = self.checked(reply)?;
            closed = reply.iter().any(|(c, _)| *c == cp::ENDQRYRM);
            // an empty block would have the client ask again forever
            if !closed && !moved {
                return Err(protocol("a continued query without data or end"));
            }
        }
        if !closed {
            let mut close = Ddm::new(cp::CLSQRY).bytes(cp::PKGNAMCSN, &self.package);
            if let Some(id) = &instance {
                close = close.bytes(cp::QRYINSID, id);
            }
            self.send(&close, None)?;
            let r = self.reply()?;
            // a query the server already closed is not an error here
            if !r.iter().any(|(c, _)| *c == cp::QRYNOPRM)
                && let Some(e) = self.error_of(&r)?
            {
                return Err(e);
            }
        }
        self.commit()?;
        Ok(columns)
    }

    /// Ends the unit of work, so the statement holds no lock.
    fn commit(&mut self) -> Result<(), ConnectError> {
        self.send(&Ddm::new(cp::RDBCMM), None)?;
        self.checked_reply().map(|_| ())
    }
}

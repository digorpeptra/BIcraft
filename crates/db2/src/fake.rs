//! A scripted DRDA server on 127.0.0.1 for tests (feature `fake-server`): it accepts TLS with a
//! test certificate for `localhost` and `127.0.0.1` (signed by [`CA_PEM`]), answers `EXCSAT`,
//! `ACCSEC`, `SECCHK` (checking the user id and password of its script) and `ACCRDB` as a Db2
//! server does, in the data representation of its script (little-endian `QTDSQLX86` or
//! big-endian `QTDSQLASC`), then prepares, opens, continues, closes and commits the statements
//! its script answers: column descriptions (`SQLDARD`), the answer's descriptor (`QRYDSC`) and
//! its rows in query blocks (`QRYDTA`) of the script's size, so a row may span two blocks, all
//! written by hand from the formats of DRDA Volume 1. No real Db2 server is involved.
//!
//! [`Script::informix`] plays an IBM Informix server's DRDA listener: the database keeps the
//! case it is given, the product id is the fake's own `IFX…`, and a statement holding a
//! construct of Db2's SQL that Informix's documentation does not describe (`FETCH FIRST`,
//! `NULLS FIRST`/`LAST`, `DATE('…')`, `DOUBLE`, Db2's catalog views) fails as a syntax error
//! (SQLCODE -201), so a test sees the client write Informix's SQL. No real Informix server is
//! involved either.
//!
//! Role: serve connector (test)

use std::collections::VecDeque;
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::ccsid;
use crate::ddm::{self, Ddm, cp, dss};
use crate::types::{drda, sqltype};

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// A column of a fake answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Col {
    pub name: String,
    /// The SQL type without its nullable bit ([`sqltype`]).
    pub sqltype: u16,
    pub nullable: bool,
    /// Characters of a text column, bytes of a binary one, 4 or 8 for `FLOAT`.
    pub length: u16,
    pub precision: u8,
    pub scale: u8,
    /// 0: `FOR BIT DATA`.
    pub ccsid: u16,
}

impl Col {
    /// A nullable column of `sqltype`, with the usual length of its type, text in UTF-8.
    pub fn new(name: &str, sqltype: u16) -> Self {
        let length = match sqltype {
            sqltype::SMALL => 2,
            sqltype::INTEGER => 4,
            sqltype::BIGINT | sqltype::FLOAT => 8,
            sqltype::DATE => 10,
            sqltype::TIME => 8,
            sqltype::TIMESTAMP => 26,
            sqltype::BOOLEAN => 1,
            _ => 40,
        };
        let ccsid = match sqltype {
            sqltype::VARGRAPH | sqltype::GRAPHIC | sqltype::DBCLOB => ccsid::UTF16,
            sqltype::CHAR | sqltype::VARCHAR | sqltype::LONG | sqltype::CLOB => ccsid::UTF8,
            _ => 0,
        };
        Self {
            name: name.into(),
            sqltype,
            nullable: true,
            length,
            precision: 0,
            scale: 0,
            ccsid,
        }
    }

    /// A `DECIMAL(precision, scale)` column.
    pub fn decimal(name: &str, precision: u8, scale: u8) -> Self {
        Self {
            precision,
            scale,
            ..Self::new(name, sqltype::DECIMAL)
        }
    }

    pub fn not_null(mut self) -> Self {
        self.nullable = false;
        self
    }

    pub fn length(mut self, n: u16) -> Self {
        self.length = n;
        self
    }

    pub fn ccsid(mut self, c: u16) -> Self {
        self.ccsid = c;
        self
    }

    /// The DRDA type and length the answer's descriptor gives the column.
    fn wire(&self) -> (u8, u16) {
        let bin = self.ccsid == 0;
        let (ty, len) = match self.sqltype {
            sqltype::SMALL => (drda::SMALL, 2),
            sqltype::INTEGER => (drda::INTEGER, 4),
            sqltype::BIGINT => (drda::INTEGER8, 8),
            sqltype::FLOAT if self.length == 4 => (drda::FLOAT4, 4),
            sqltype::FLOAT => (drda::FLOAT8, 8),
            sqltype::DECIMAL => (drda::DECIMAL, u16::from_be_bytes([self.precision, self.scale])),
            sqltype::DATE => (drda::DATE, 10),
            sqltype::TIME => (drda::TIME, 8),
            sqltype::TIMESTAMP => (drda::TIMESTAMP, self.length),
            sqltype::BOOLEAN => (drda::BOOLEAN, 1),
            sqltype::CHAR if bin => (drda::FIXBYTE, self.length),
            sqltype::CHAR => (drda::CHAR, self.length),
            sqltype::VARCHAR | sqltype::LONG if bin => (drda::VARBYTE, self.length),
            sqltype::VARCHAR | sqltype::LONG if self.ccsid == ccsid::UTF8 => (drda::VARMIX, self.length),
            sqltype::VARCHAR | sqltype::LONG => (drda::VARCHAR, self.length),
            sqltype::GRAPHIC => (drda::GRAPHIC, self.length),
            sqltype::VARGRAPH => (drda::VARGRAPH, self.length),
            sqltype::BLOB => (drda::LOBBYTES, 0x8004),
            sqltype::CLOB => (drda::LOBCMIXED, 0x8004),
            sqltype::DBCLOB => (drda::LOBCDBCS, 0x8004),
            sqltype::DECFLOAT => (drda::FLOAT16, 16),
            _ => (0x7E, self.length),
        };
        (ty | u8::from(self.nullable), len)
    }
}

/// The answer to a statement.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Columns and rows of values in text form (`None`: NULL): numbers and decimals as digits,
    /// dates and times in Db2's ISO forms, binary values as hexadecimal digits.
    Rows {
        columns: Vec<Col>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// An SQL error: SQLCODE, SQLSTATE and message tokens.
    Error(i32, String, String),
    /// These bytes, sent as they are in place of the statement's description (hostile servers);
    /// the server then closes the connection.
    Raw(Vec<u8>),
    /// As [`Reply::Raw`], with the request's correlation number written in bytes 4 and 5 (the
    /// first header's), so the answer reaches the parser of what it holds.
    Framed(Vec<u8>),
}

impl Reply {
    /// Rows from `&str` cells.
    pub fn rows(columns: &[Col], rows: &[&[Option<&str>]]) -> Self {
        Reply::Rows {
            columns: columns.to_vec(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(|c| c.map(str::to_string)).collect())
                .collect(),
        }
    }

    pub fn error(code: i32, state: &str, tokens: &str) -> Self {
        Reply::Error(code, state.into(), tokens.into())
    }
}

pub type Answer = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

/// What the fake server does.
#[derive(Clone)]
pub struct Script {
    pub user: String,
    pub password: String,
    /// The database it serves (upper case).
    pub database: String,
    /// Little-endian `QTDSQLX86` (Db2 on x86), else big-endian `QTDSQLASC`.
    pub little: bool,
    /// Agree on the Unicode manager (DDM characters in UTF-8), else keep EBCDIC.
    pub unicode: bool,
    /// The security mechanisms it accepts.
    pub mechanisms: Vec<u16>,
    /// Its product id (`SQL11055`: Db2 11.5 for Linux, UNIX and Windows).
    pub product: String,
    /// Its SQL application manager level.
    pub sqlam: u16,
    /// Bytes of rows per query block: a row may span two blocks.
    pub block: usize,
    /// Close a query at its end (`ENDQRYRM`), else wait for `CLSQRY`.
    pub implicit_close: bool,
    /// Play an Informix server ([`Script::informix`]).
    pub informix: bool,
    /// Never end a query (a hostile server): its rows without the end, then an empty query block
    /// for each `CNTQRY`.
    pub endless: bool,
    /// Bytes left out of the end of a query's data, which ends all the same (a hostile server).
    pub cut: usize,
    /// Keep the last large object of a query (a hostile server).
    pub lose_object: bool,
    /// Run the TLS handshake first, else speak DRDA on the bare connection (a listener without
    /// TLS, the port Db2's and Informix's DRDA listeners use by default).
    pub tls: bool,
    pub answer: Answer,
}

impl Script {
    pub fn new(user: &str, password: &str, database: &str, answer: Answer) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
            database: database.to_ascii_uppercase(),
            little: true,
            unicode: true,
            mechanisms: vec![ddm::USRIDPWD],
            product: "SQL11055".into(),
            sqlam: 7,
            block: 32_000,
            implicit_close: true,
            informix: false,
            endless: false,
            cut: 0,
            lose_object: false,
            tls: true,
            answer,
        }
    }

    /// An Informix server's DRDA listener serving `database` (its case kept).
    pub fn informix(user: &str, password: &str, database: &str, answer: Answer) -> Self {
        Self {
            database: database.into(),
            product: "IFX14100".into(),
            informix: true,
            ..Self::new(user, password, database, answer)
        }
    }
}

/// Constructs of Db2's SQL that Informix's SQL documentation does not describe.
const NOT_INFORMIX: &[&str] = &[
    "FETCH FIRST",
    "NULLS FIRST",
    "NULLS LAST",
    "DATE('",
    "AS DOUBLE)",
    "SYSCAT.",
    "SYSIBM.",
    "QSYS2.",
];

/// Whether an Informix server refuses `sql` for a construct it does not have.
pub fn not_informix(sql: &str) -> bool {
    let upper = sql.to_ascii_uppercase();
    NOT_INFORMIX.iter().any(|c| upper.contains(c))
}

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
pub struct Seen {
    /// The statements prepared, in order.
    pub queries: Vec<String>,
    /// The sign-ins: (user id, database).
    pub logins: Vec<(String, String)>,
    /// How each sign-in ended: `ok` or `refused`.
    pub auth: Vec<String>,
    /// The package collections of the prepared statements.
    pub collections: Vec<String>,
    /// `CNTQRY`, `CLSQRY` and `RDBCMM` commands.
    pub continues: usize,
    pub closes: usize,
    pub commits: usize,
    /// `RDBRLLBCK` commands (a client resetting its unit of work).
    pub rollbacks: usize,
    /// The code points of the commands it answered as not supported (`CMDNSPRM`).
    pub unsupported: Vec<u16>,
}

/// A running fake server; it stops with the test process.
pub struct FakeServer {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    _thread: JoinHandle<()>,
}

impl FakeServer {
    /// The server text of `DB2.Database` for it: `127.0.0.1:<port>`.
    pub fn server(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// Starts a server with `script` on an ephemeral port of 127.0.0.1.
pub fn start(script: Script) -> io::Result<FakeServer> {
    let tls = bicraft_data::wire::fake::server_config(CERT_PEM, KEY_PEM, false)?;
    let l = bicraft_data::wire::fake::listen(script, tls, serve)?;
    Ok(FakeServer {
        port: l.port,
        seen: l.seen,
        _thread: l.thread,
    })
}

fn note(seen: &Mutex<Seen>, f: impl FnOnce(&mut Seen)) {
    if let Ok(mut s) = seen.lock() {
        f(&mut s);
    }
}

/// FD:OCA data in the server's byte order.
struct Out {
    little: bool,
    v: Vec<u8>,
}

impl Out {
    fn num(&mut self, be: &[u8]) {
        if self.little {
            self.v.extend(be.iter().rev());
        } else {
            self.v.extend_from_slice(be);
        }
    }

    fn u16(&mut self, n: u16) {
        self.num(&n.to_be_bytes());
    }

    /// The 2-byte count before varying-length data: big-endian whatever the numbers, as Db2 11.5.8 for
    /// Linux writes it.
    fn length(&mut self, n: u16) {
        self.v.extend_from_slice(&n.to_be_bytes());
    }

    /// A varying-length string: a 2-byte byte count, then UTF-8.
    fn vcs(&mut self, t: &str) {
        self.length(u16::try_from(t.len()).unwrap_or(0));
        self.v.extend_from_slice(t.as_bytes());
    }
}

/// An SQLCA (`SQLCAGRP`) with `code`, `state` and the message tokens `tokens`.
pub fn sqlca(little: bool, code: i32, state: &str, tokens: &str) -> Vec<u8> {
    let mut o = Out { little, v: vec![0] };
    o.num(&code.to_be_bytes());
    let mut st = state.as_bytes().to_vec();
    st.resize(5, b' ');
    o.v.extend_from_slice(&st);
    o.v.extend_from_slice(b"SQLRI01F");
    // SQLCAXGRP
    o.v.push(0);
    for _ in 0..6 {
        o.num(&0i32.to_be_bytes());
    }
    o.v.extend_from_slice(&[b' '; 11]);
    o.vcs("SAMPLE");
    o.vcs(tokens);
    o.vcs("");
    // SQLDIAGGRP
    o.v.push(0xFF);
    o.v
}

/// `SQLDARD`: a null SQLCA, then each column's description.
pub fn sqldard(little: bool, columns: &[Col]) -> Vec<u8> {
    let mut o = Out {
        little,
        v: vec![0xFF, 0xFF],
    };
    o.u16(u16::try_from(columns.len()).unwrap_or(0));
    for c in columns {
        o.num(&i16::from(c.precision).to_be_bytes());
        o.num(&i16::from(c.scale).to_be_bytes());
        o.num(&i64::from(c.length).to_be_bytes());
        o.u16(c.sqltype | u16::from(c.nullable));
        o.length(c.ccsid);
        // SQLDOPTGRP: unnamed, the name, an empty label and comments, no UDT, no extended group
        o.v.push(0);
        o.num(&0i16.to_be_bytes());
        o.vcs(&c.name);
        for _ in 0..5 {
            o.vcs("");
        }
        o.v.extend_from_slice(&[0xFF, 0xFF]);
    }
    o.v
}

/// `QRYDSC`: a metadata triplet, the group data array of the columns (continued past 84 of
/// them), and the row layouts.
pub fn qrydsc(columns: &[Col]) -> Vec<u8> {
    let mut v = vec![0x07, 0x78, 0x00, 0x05, 0x02, 0x01, 0xD0];
    for (i, chunk) in columns.chunks(84).enumerate() {
        v.push(u8::try_from(3 + 3 * chunk.len()).unwrap_or(0));
        if i == 0 {
            v.extend_from_slice(&[0x76, 0xD0]);
        } else {
            v.extend_from_slice(&[0x7F, 0x00]);
        }
        for c in chunk {
            let (ty, len) = c.wire();
            v.push(ty);
            v.extend_from_slice(&len.to_be_bytes());
        }
    }
    v.extend_from_slice(&[0x09, 0x71, 0xE0, 0x54, 0x00, 0x01, 0xD0, 0x00, 0x01]);
    v.extend_from_slice(&[0x06, 0x71, 0xF0, 0xE0, 0x00, 0x00]);
    v
}

fn hex(t: &str) -> Result<Vec<u8>, String> {
    let t = t.trim_start_matches("0x");
    (0..t.len() / 2)
        .map(|i| u8::from_str_radix(t.get(2 * i..2 * i + 2).unwrap_or("zz"), 16).map_err(|e| e.to_string()))
        .collect()
}

/// A packed decimal of `precision` digits, `scale` after the point.
fn packed(t: &str, precision: u8, scale: u8) -> Result<Vec<u8>, String> {
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let mut frac = frac.to_string();
    frac.truncate(usize::from(scale));
    while frac.len() < usize::from(scale) {
        frac.push('0');
    }
    let mut digits = format!("{int}{frac}");
    // an odd number of digits fills the bytes with the sign
    let n = usize::from(precision) / 2 * 2 + 1;
    while digits.len() < n {
        digits.insert(0, '0');
    }
    let mut nibbles: Vec<u8> = digits.bytes().map(|b| b.wrapping_sub(b'0')).collect();
    if nibbles.iter().any(|d| *d > 9) {
        return Err(format!("`{t}` is not a decimal"));
    }
    nibbles.push(if neg { 0x0D } else { 0x0C });
    Ok(nibbles
        .chunks(2)
        .map(|p| (p[0] << 4) | p.get(1).copied().unwrap_or(0))
        .collect())
}

/// One value of column `c` in the data of a row.
fn value(o: &mut Out, c: &Col, t: &str) -> Result<(), String> {
    let num = |t: &str| t.parse::<i64>().map_err(|e| e.to_string());
    let text = |c: &Col, t: &str| ccsid::encode(if c.ccsid == 0 { ccsid::UTF8 } else { c.ccsid }, t);
    match c.wire().0 & !1 {
        drda::SMALL => o.num(&i16::try_from(num(t)?).map_err(|e| e.to_string())?.to_be_bytes()),
        drda::INTEGER => o.num(&i32::try_from(num(t)?).map_err(|e| e.to_string())?.to_be_bytes()),
        drda::INTEGER8 => o.num(&num(t)?.to_be_bytes()),
        drda::FLOAT8 => o.num(&t.parse::<f64>().map_err(|e| e.to_string())?.to_be_bytes()),
        drda::FLOAT4 => o.num(&t.parse::<f32>().map_err(|e| e.to_string())?.to_be_bytes()),
        drda::DECIMAL => o.v.extend(packed(t, c.precision, c.scale)?),
        drda::BOOLEAN => o.v.push(u8::from(t == "true" || t == "1")),
        drda::DATE | drda::TIME | drda::TIMESTAMP => {
            let mut b = t.as_bytes().to_vec();
            b.resize(usize::from(c.wire().1), b' ');
            o.v.extend(b);
        }
        drda::CHAR => {
            let mut b = text(c, t)?;
            b.resize(usize::from(c.length), b' ');
            o.v.extend(b);
        }
        drda::GRAPHIC => {
            let mut b = text(c, t)?;
            b.resize(2 * usize::from(c.length), 0);
            o.v.extend(b);
        }
        drda::FIXBYTE => {
            let mut b = hex(t)?;
            b.resize(usize::from(c.length), 0);
            o.v.extend(b);
        }
        drda::VARBYTE => {
            let b = hex(t)?;
            o.length(u16::try_from(b.len()).map_err(|e| e.to_string())?);
            o.v.extend(b);
        }
        drda::VARGRAPH => {
            let b = text(c, t)?;
            o.length(u16::try_from(b.len() / 2).map_err(|e| e.to_string())?);
            o.v.extend(b);
        }
        drda::LOBBYTES | drda::LOBCDBCS | drda::LOBCMIXED => {
            let b = if c.ccsid == 0 { hex(t)? } else { text(c, t)? };
            let unit = if c.sqltype == sqltype::DBCLOB { 2 } else { 1 };
            let n = u32::try_from(b.len() / unit).map_err(|e| e.to_string())?;
            o.v.extend_from_slice(&n.to_be_bytes());
        }
        _ => {
            let b = text(c, t)?;
            o.length(u16::try_from(b.len()).map_err(|e| e.to_string())?);
            o.v.extend(b);
        }
    }
    Ok(())
}

/// The rows of an answer as query block data, ended by the SQLCA of SQLCODE +100.
pub fn rows_data(little: bool, columns: &[Col], rows: &[Vec<Option<String>>]) -> Result<Vec<u8>, String> {
    let mut o = Out {
        little,
        v: Vec::new(),
    };
    for r in rows {
        // no SQLCA, then the data group
        o.v.extend_from_slice(&[0xFF, 0x00]);
        for (c, cell) in columns.iter().zip(r) {
            match cell {
                None if c.nullable => o.v.push(0xFF),
                None => return Err(format!("a null in the non-null column {}", c.name)),
                Some(t) => {
                    if c.nullable {
                        o.v.push(0);
                    }
                    value(&mut o, c, t)?;
                }
            }
        }
    }
    o.v.extend(sqlca(little, 100, "02000", ""));
    o.v.push(0xFF);
    Ok(o.v)
}

/// The large objects of the rows, in order, each with the place its row ends at in the rows' data, as Db2 11.5.8 sends
/// them (`EXTDTA`): an empty one and a null one are not sent, and a nullable column's has its null indicator first.
fn objects_data(
    little: bool,
    columns: &[Col],
    rows: &[Vec<Option<String>>],
) -> Result<VecDeque<(usize, Vec<u8>)>, String> {
    let end = rows_data(little, columns, &[])?.len();
    let (mut out, mut at) = (VecDeque::new(), 0);
    for r in rows {
        at += rows_data(little, columns, std::slice::from_ref(r))?.len() - end;
        for (c, cell) in columns.iter().zip(r) {
            let (sqltype::BLOB | sqltype::CLOB | sqltype::DBCLOB, Some(t)) = (c.sqltype, cell) else {
                continue;
            };
            let data = if c.ccsid == 0 {
                hex(t)?
            } else {
                ccsid::encode(c.ccsid, t)?
            };
            if !data.is_empty() {
                let mut b = vec![0u8; usize::from(c.nullable)];
                b.extend(data);
                out.push_back((at, b));
            }
        }
    }
    Ok(out)
}

trait Io: io::Read + Write {}
impl<T: io::Read + Write> Io for T {}

/// Writes a reply chain: each `(is_object, object)` in its own DSS, chained but the last.
fn send(io: &mut dyn Io, corr: u16, parts: &[(bool, Vec<u8>)]) -> io::Result<()> {
    let mut bytes = Vec::new();
    for (i, (object, data)) in parts.iter().enumerate() {
        let kind = if *object { dss::OBJECT } else { dss::REPLY };
        let flags = if i + 1 < parts.len() { dss::CHAINED } else { 0 };
        bytes.extend(ddm::frame(kind, flags, corr, data));
    }
    io.write_all(&bytes)?;
    io.flush()
}

fn rm(code: u16, severity: u16) -> Ddm {
    Ddm::new(code).u16(cp::SVRCOD, severity)
}

/// A request chain: its correlation number and objects.
/// DDM objects: each code point and its data.
type Objects = Vec<(u16, Vec<u8>)>;

/// The rows of a prepared statement's answer: its columns and their values.
type Prepared = (Vec<Col>, Vec<Vec<Option<String>>>);

fn request(io: &mut dyn Io) -> io::Result<(u16, Objects)> {
    let mut objects = Vec::new();
    loop {
        let d = ddm::read_dss(io, 16 << 20).map_err(|e| other(e.message))?;
        for (c, data) in ddm::objects(&d.data).map_err(|e| other(e.message))? {
            objects.push((c, data.to_vec()));
        }
        if !d.chained {
            return Ok((d.corr, objects));
        }
    }
}

/// The text of a DDM character parameter.
fn ddm_text(unicode: bool, b: &[u8]) -> String {
    if unicode {
        String::from_utf8_lossy(b).into_owned()
    } else {
        ccsid::decode(500, b).unwrap_or_default()
    }
}

/// The query of the open statement.
struct Open {
    /// The rows' data not sent yet.
    rest: Vec<u8>,
    /// The bytes of the rows' data sent.
    sent: usize,
    /// The large objects not sent: each goes after the block that ends its row ([`objects_data`]).
    large: VecDeque<(usize, Vec<u8>)>,
}

fn serve(tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut plain;
    let mut stream;
    let io: &mut dyn Io = if script.tls {
        let conn = ServerConnection::new(tls).map_err(other)?;
        stream = StreamOwned::new(conn, tcp);
        &mut stream
    } else {
        plain = tcp;
        &mut plain
    };
    let little = script.little;
    let ddm_s = |t: &str| -> Vec<u8> {
        if script.unicode {
            t.as_bytes().to_vec()
        } else {
            ccsid::ebcdic(t).unwrap_or_default()
        }
    };
    let mut statement: Option<Prepared> = None;
    let mut open: Option<Open> = None;
    let mut signed_in = false;
    loop {
        let Ok((corr, objects)) = request(io) else {
            return Ok(());
        };
        let Some((command, params)) = objects.first().cloned() else {
            return Ok(());
        };
        let param = |c: u16| ddm::param(&params, c).ok().flatten().map(<[u8]>::to_vec);
        match command {
            cp::EXCSAT => {
                let mut levels = Vec::new();
                levels.extend_from_slice(&cp::SQLAM.to_be_bytes());
                levels.extend_from_slice(&script.sqlam.to_be_bytes());
                if script.unicode {
                    levels.extend_from_slice(&cp::UNICODEMGR.to_be_bytes());
                    levels.extend_from_slice(&ccsid::UTF8.to_be_bytes());
                }
                let r = Ddm::new(cp::EXCSATRD)
                    .bytes(cp::EXTNAM, &ccsid::ebcdic("DB2FAKE").unwrap_or_default())
                    .bytes(cp::MGRLVLLS, &levels)
                    .bytes(
                        cp::SRVCLSNM,
                        &ccsid::ebcdic("QDB2/LINUXX8664").unwrap_or_default(),
                    )
                    .bytes(cp::SRVRLSLV, &ccsid::ebcdic(&script.product).unwrap_or_default());
                send(io, corr, &[(false, r.encode())])?;
            }
            cp::ACCSEC => {
                let mut list = Vec::new();
                for m in &script.mechanisms {
                    list.extend_from_slice(&m.to_be_bytes());
                }
                send(
                    io,
                    corr,
                    &[(false, Ddm::new(cp::ACCSECRD).bytes(cp::SECMEC, &list).encode())],
                )?;
            }
            cp::SECCHK => {
                let user = ddm_text(script.unicode, &param(cp::USRID).unwrap_or_default());
                let password = ddm_text(script.unicode, &param(cp::PASSWORD).unwrap_or_default());
                let rdb = ddm_text(script.unicode, &param(cp::RDBNAM).unwrap_or_default());
                note(seen, |s| s.logins.push((user.clone(), rdb.trim().to_string())));
                let ok = user == script.user && password == script.password;
                note(seen, |s| s.auth.push(if ok { "ok" } else { "refused" }.into()));
                signed_in = ok;
                let r = rm(cp::SECCHKRM, if ok { 0 } else { 8 }).u8(cp::SECCHKCD, if ok { 0 } else { 0x0F });
                send(io, corr, &[(false, r.encode())])?;
            }
            cp::ACCRDB => {
                let rdb = ddm_text(script.unicode, &param(cp::RDBNAM).unwrap_or_default());
                if !signed_in || rdb.trim() != script.database {
                    let r = rm(cp::RDBNFNRM, 8).bytes(cp::RDBNAM, &param(cp::RDBNAM).unwrap_or_default());
                    send(io, corr, &[(false, r.encode())])?;
                    continue;
                }
                let ovr = Ddm::new(cp::TYPDEFOVR)
                    .u16(cp::CCSIDSBC, ccsid::UTF8)
                    .u16(cp::CCSIDMBC, ccsid::UTF8)
                    .u16(cp::CCSIDDBC, ccsid::UTF16);
                let r = rm(cp::ACCRDBRM, 0)
                    .bytes(cp::PRDID, &ddm_s(&script.product))
                    .bytes(
                        cp::TYPDEFNAM,
                        &ddm_s(if little { "QTDSQLX86" } else { "QTDSQLASC" }),
                    )
                    .object(&ovr);
                send(io, corr, &[(false, r.encode())])?;
            }
            cp::PRPSQLSTT => {
                let stt = objects
                    .iter()
                    .find(|(c, _)| *c == cp::SQLSTT)
                    .map(|(_, d)| d.clone())
                    .unwrap_or_default();
                // nullable mixed: indicator, 4-byte count, UTF-8
                let n = stt
                    .get(1..5)
                    .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                    .unwrap_or(0);
                let sql = String::from_utf8_lossy(stt.get(5..5 + n).unwrap_or_default()).into_owned();
                let pkg = param(cp::PKGNAMCSN).unwrap_or_default();
                let collection = ddm_text(script.unicode, pkg.get(18..36).unwrap_or_default());
                note(seen, |s| {
                    s.queries.push(sql.clone());
                    s.collections.push(collection.trim().to_string());
                });
                statement = None;
                open = None;
                let reply = if script.informix && not_informix(&sql) {
                    Reply::error(-201, "42000", "")
                } else {
                    (script.answer)(&sql)
                };
                match reply {
                    Reply::Rows { columns, rows } => {
                        let d = Ddm {
                            cp: cp::SQLDARD,
                            data: sqldard(little, &columns),
                        };
                        send(io, corr, &[(true, d.encode())])?;
                        statement = Some((columns, rows));
                    }
                    Reply::Error(code, state, tokens) => {
                        let ca = Ddm {
                            cp: cp::SQLCARD,
                            data: sqlca(little, code, &state, &tokens),
                        };
                        send(
                            io,
                            corr,
                            &[(false, rm(cp::SQLERRRM, 8).encode()), (true, ca.encode())],
                        )?;
                    }
                    Reply::Raw(b) => {
                        io.write_all(&b)?;
                        return io.flush();
                    }
                    Reply::Framed(mut b) => {
                        if let Some(c) = b.get_mut(4..6) {
                            c.copy_from_slice(&corr.to_be_bytes());
                        }
                        io.write_all(&b)?;
                        return io.flush();
                    }
                }
            }
            cp::OPNQRY | cp::CNTQRY => {
                let mut parts = Vec::new();
                if command == cp::OPNQRY {
                    let Some((columns, rows)) = &statement else {
                        send(io, corr, &[(false, rm(cp::OPNQFLRM, 8).encode())])?;
                        continue;
                    };
                    let mut data = rows_data(little, columns, rows).map_err(other)?;
                    if script.endless {
                        let end = rows_data(little, columns, &[]).map_err(other)?.len();
                        data.truncate(data.len().saturating_sub(end));
                    }
                    if script.cut > 0 {
                        let end = rows_data(little, columns, &[]).map_err(other)?.len();
                        data.truncate(data.len().saturating_sub(end + script.cut));
                    }
                    let mut large = objects_data(little, columns, rows).map_err(other)?;
                    if script.lose_object {
                        large.pop_back();
                    }
                    open = Some(Open {
                        rest: data,
                        sent: 0,
                        large,
                    });
                    let opened = rm(cp::OPNQRYRM, 0)
                        .u16(cp::QRYPRCTYP, cp::LMTBLKPRC)
                        .bytes(cp::QRYINSID, &[0, 0, 0, 0, 0, 0, 0, 1]);
                    parts.push((false, opened.encode()));
                    parts.push((
                        true,
                        Ddm {
                            cp: cp::QRYDSC,
                            data: qrydsc(columns),
                        }
                        .encode(),
                    ));
                } else {
                    note(seen, |s| s.continues += 1);
                    if param(cp::QRYINSID).as_deref() != Some(&[0, 0, 0, 0, 0, 0, 0, 1][..]) {
                        send(io, corr, &[(false, rm(cp::QRYNOPRM, 8).encode())])?;
                        continue;
                    }
                }
                let Some(o) = open.as_mut() else {
                    send(io, corr, &[(false, rm(cp::QRYNOPRM, 8).encode())])?;
                    continue;
                };
                // (the answer to the opening of a query with large objects has no row, as Db2 11.5.8 has it)
                let waits = command == cp::OPNQRY && !o.large.is_empty();
                let n = if waits {
                    0
                } else {
                    o.rest.len().min(script.block.max(1))
                };
                let block: Vec<u8> = o.rest.drain(..n).collect();
                parts.push((
                    true,
                    Ddm {
                        cp: cp::QRYDTA,
                        data: block,
                    }
                    .encode(),
                ));
                o.sent += n;
                while let Some((_, data)) = o.large.pop_front_if(|(at, _)| *at <= o.sent) {
                    parts.push((true, Ddm { cp: cp::EXTDTA, data }.encode()));
                }
                if o.rest.is_empty() && script.implicit_close && !script.endless {
                    open = None;
                    parts.push((false, rm(cp::ENDQRYRM, 4).encode()));
                    parts.push((
                        true,
                        Ddm {
                            cp: cp::SQLCARD,
                            data: sqlca(little, 100, "02000", ""),
                        }
                        .encode(),
                    ));
                }
                send(io, corr, &parts)?;
            }
            cp::CLSQRY => {
                note(seen, |s| s.closes += 1);
                if open.take().is_none() {
                    send(io, corr, &[(false, rm(cp::QRYNOPRM, 8).encode())])?;
                } else {
                    let ca = Ddm {
                        cp: cp::SQLCARD,
                        data: vec![0xFF],
                    };
                    send(io, corr, &[(true, ca.encode())])?;
                }
            }
            cp::RDBCMM | cp::RDBRLLBCK => {
                // the unit of work's disposition (UOWDSP): 1 committed, 2 rolled back
                let disposition = if command == cp::RDBCMM {
                    note(seen, |s| s.commits += 1);
                    1
                } else {
                    note(seen, |s| s.rollbacks += 1);
                    2
                };
                let ca = Ddm {
                    cp: cp::SQLCARD,
                    data: vec![0xFF],
                };
                send(
                    io,
                    corr,
                    &[
                        (false, rm(cp::ENDUOWRM, 4).u8(0x2115, disposition).encode()),
                        (true, ca.encode()),
                    ],
                )?;
            }
            _ => {
                note(seen, |s| s.unsupported.push(command));
                send(io, corr, &[(false, rm(cp::CMDNSPRM, 8).encode())])?;
            }
        }
    }
}

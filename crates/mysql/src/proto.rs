//! The packets of MySQL's client/server protocol (MySQL Source Code Documentation, *Client/Server
//! Protocol*: *MySQL Packets*, *Basic Data Types*, *Connection Phase*, *Text Protocol*, *Prepared
//! Statements*, *Binary Protocol Resultset*): the packets BIcraft sends, built here, and the
//! packets it reads, framed by [`read_packet`] and parsed by the functions below.
//!
//! Every packet is a 3-byte little-endian payload length, a sequence id, and the payload; a
//! payload of 2^24 − 1 bytes continues in the next packet. The length is checked against a cap
//! before anything is read for it, the buffer grows only with bytes that arrived, and the parsers
//! read through [`Rd`], whose every read is checked: a malformed or hostile packet is an error,
//! never a panic.

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::types::field;

/// Capability flags (*Capabilities Flags*).
pub mod cap {
    pub const LONG_PASSWORD: u32 = 1;
    pub const LONG_FLAG: u32 = 1 << 2;
    pub const CONNECT_WITH_DB: u32 = 1 << 3;
    pub const LOCAL_FILES: u32 = 1 << 7;
    pub const PROTOCOL_41: u32 = 1 << 9;
    pub const SSL: u32 = 1 << 11;
    pub const TRANSACTIONS: u32 = 1 << 13;
    pub const SECURE_CONNECTION: u32 = 1 << 15;
    pub const MULTI_STATEMENTS: u32 = 1 << 16;
    pub const MULTI_RESULTS: u32 = 1 << 17;
    pub const PLUGIN_AUTH: u32 = 1 << 19;
    pub const PLUGIN_AUTH_LENENC_CLIENT_DATA: u32 = 1 << 21;
    pub const DEPRECATE_EOF: u32 = 1 << 24;
}

/// `SERVER_MORE_RESULTS_EXISTS` of the status flags.
pub const MORE_RESULTS: u16 = 0x0008;
/// `SERVER_STATUS_IN_TRANS` of the status flags: a transaction is open.
pub const IN_TRANS: u16 = 0x0001;
/// The largest payload of one packet; a longer payload continues in the next packet.
pub const MAX_CHUNK: usize = 0xFF_FFFF;
/// The collation BIcraft asks for: `utf8mb4_general_ci` (id 45), known to MySQL 5.5.3 and later
/// and to MariaDB; results then come in utf8mb4.
pub const UTF8MB4: u8 = 45;
/// `COM_QUIT`, `COM_QUERY` and `COM_PING`.
pub const COM_QUIT: u8 = 0x01;
pub const COM_QUERY: u8 = 0x03;
pub const COM_PING: u8 = 0x0E;
/// `COM_STMT_PREPARE`, `COM_STMT_EXECUTE` and `COM_STMT_CLOSE` (*Prepared Statements*).
pub const COM_STMT_PREPARE: u8 = 0x16;
pub const COM_STMT_EXECUTE: u8 = 0x17;
pub const COM_STMT_CLOSE: u8 = 0x19;

/// The connector's name in its errors.
pub(crate) const PRODUCT: &str = "MySQL";

/// A protocol error (a malformed or truncated packet): the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

/// A limit met on this side, or what the connector does not do: `message` says it whole.
pub fn stopped(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::stopped(PRODUCT, message)
}

pub fn io_error(e: &std::io::Error) -> ConnectError {
    bicraft_data::wire::io_error(PRODUCT, e)
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Unsupported,
        format!("MySQL: {}", message.into()),
    )
}

// ---------------------------------------------------------------------------------------------
// Framing

/// Reads one payload (its packets joined), at most `cap` bytes, checking that each packet has
/// the sequence id `*seq` and advancing it.
pub fn read_packet<R: Read>(r: &mut R, seq: &mut u8, cap: usize) -> Result<Vec<u8>, ConnectError> {
    let mut out = Vec::new();
    read_packet_into(r, seq, cap, &mut out)?;
    Ok(out)
}

/// [`read_packet`] into `out` (cleared first), so a reader reuses one allocation.
pub fn read_packet_into<R: Read>(
    r: &mut R,
    seq: &mut u8,
    cap: usize,
    out: &mut Vec<u8>,
) -> Result<(), ConnectError> {
    out.clear();
    // a payload of n chunks of 2^24 − 1 bytes; the cap bounds n
    loop {
        let mut head = [0u8; 4];
        r.read_exact(&mut head).map_err(|e| io_error(&e))?;
        let len = usize::from(head[0]) | (usize::from(head[1]) << 8) | (usize::from(head[2]) << 16);
        if head[3] != *seq {
            return Err(protocol(format!(
                "a packet out of order (sequence {}, expected {})",
                head[3], *seq
            )));
        }
        *seq = seq.wrapping_add(1);
        if out.len().saturating_add(len) > cap {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("MySQL: a packet is larger than the cap of {cap} bytes"),
            ));
        }
        let want = u64::try_from(len).map_err(|_| protocol("a packet length out of range"))?;
        let got = r.by_ref().take(want).read_to_end(out).map_err(|e| io_error(&e))?;
        if got != len {
            return Err(protocol("the server's answer ended early"));
        }
        if len < MAX_CHUNK {
            return Ok(());
        }
    }
}

/// `payload` framed as packets from the sequence id `*seq` (advanced).
pub fn frame(payload: &[u8], seq: &mut u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 4);
    let mut rest = payload;
    loop {
        let n = rest.len().min(MAX_CHUNK);
        let (chunk, tail) = rest.split_at(n);
        out.extend_from_slice(&[
            (n & 0xFF) as u8,
            ((n >> 8) & 0xFF) as u8,
            ((n >> 16) & 0xFF) as u8,
            *seq,
        ]);
        out.extend_from_slice(chunk);
        *seq = seq.wrapping_add(1);
        rest = tail;
        if n < MAX_CHUNK {
            return out;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Reading

/// A checked reader over a payload.
#[derive(Debug, Clone, Copy)]
pub struct Rd<'a>(pub &'a [u8]);

impl<'a> Rd<'a> {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], ConnectError> {
        if n > self.0.len() {
            return Err(protocol("a packet is cut short"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    pub fn u8(&mut self) -> Result<u8, ConnectError> {
        Ok(self.bytes(1)?.first().copied().unwrap_or(0))
    }

    pub fn uint(&mut self, n: usize) -> Result<u64, ConnectError> {
        let b = self.bytes(n)?;
        Ok(b.iter().rev().fold(0u64, |acc, x| (acc << 8) | u64::from(*x)))
    }

    pub fn u16(&mut self) -> Result<u16, ConnectError> {
        u16::try_from(self.uint(2)?).map_err(|_| protocol("a number out of range"))
    }

    pub fn u32(&mut self) -> Result<u32, ConnectError> {
        u32::try_from(self.uint(4)?).map_err(|_| protocol("a number out of range"))
    }

    /// A length-encoded integer; `None` for `0xFB`, the NULL of a text row.
    pub fn lenenc(&mut self) -> Result<Option<u64>, ConnectError> {
        Ok(Some(match self.u8()? {
            n @ 0..=0xFA => u64::from(n),
            0xFB => return Ok(None),
            0xFC => self.uint(2)?,
            0xFD => self.uint(3)?,
            0xFE => self.uint(8)?,
            _ => return Err(protocol("an invalid length-encoded integer (0xFF)")),
        }))
    }

    /// A length-encoded string; `None` for NULL.
    pub fn lenenc_bytes(&mut self) -> Result<Option<&'a [u8]>, ConnectError> {
        match self.lenenc()? {
            None => Ok(None),
            Some(n) => {
                let n = usize::try_from(n).map_err(|_| protocol("a value longer than memory"))?;
                self.bytes(n).map(Some)
            }
        }
    }

    pub fn lenenc_text(&mut self) -> Result<String, ConnectError> {
        let b = self.lenenc_bytes()?.unwrap_or_default();
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    /// A NUL-terminated string (or the rest when there is no NUL).
    pub fn nul_bytes(&mut self) -> &'a [u8] {
        match self.0.iter().position(|c| *c == 0) {
            Some(i) => {
                let (a, b) = self.0.split_at(i);
                self.0 = b.get(1..).unwrap_or_default();
                a
            }
            None => std::mem::take(&mut self.0),
        }
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.0)
    }
}

/// The initial handshake packet (`Protocol::HandshakeV10`).
#[derive(Debug, Clone)]
pub struct Handshake {
    /// The server's number of the connection.
    pub connection_id: u32,
    pub server_version: String,
    pub capabilities: u32,
    /// The scramble (20 bytes from a current server), without its trailing NUL.
    pub nonce: Vec<u8>,
    /// The authentication method of `nonce` (empty without `CLIENT_PLUGIN_AUTH`).
    pub plugin: String,
}

/// An `ERR_Packet`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    pub code: u16,
    /// The SQLSTATE (`HY000` when the packet has none).
    pub state: String,
    pub message: String,
}

/// Parses an `ERR_Packet` (its `0xFF` included).
pub fn parse_err(p: &[u8]) -> Result<ServerError, ConnectError> {
    let mut r = Rd(p);
    if r.u8()? != 0xFF {
        return Err(protocol("not an error packet"));
    }
    let code = r.u16()?;
    let state = if r.0.first() == Some(&b'#') {
        let s = r.bytes(6)?;
        String::from_utf8_lossy(s.get(1..).unwrap_or_default()).into_owned()
    } else {
        "HY000".to_string()
    };
    let message: String = String::from_utf8_lossy(r.rest()).chars().take(2000).collect();
    Ok(ServerError { code, state, message })
}

/// Parses the server's first packet (protocol version 10).
pub fn parse_handshake(p: &[u8]) -> Result<Handshake, ConnectError> {
    let mut r = Rd(p);
    match r.u8()? {
        10 => {}
        v => {
            return Err(unsupported(format!(
                "the server speaks protocol version {v}, not 10"
            )));
        }
    }
    let server_version: String = String::from_utf8_lossy(r.nul_bytes()).chars().take(200).collect();
    let connection_id = r.u32()?;
    let mut nonce = r.bytes(8)?.to_vec();
    let _filler = r.u8()?;
    let mut capabilities = u32::from(r.u16()?);
    let mut plugin = String::new();
    if !r.is_empty() {
        let _charset = r.u8()?;
        let _status = r.u16()?;
        capabilities |= u32::from(r.u16()?) << 16;
        let data_len = usize::from(r.u8()?);
        let _reserved = r.bytes(10)?;
        if capabilities & cap::SECURE_CONNECTION != 0 {
            let n = data_len.saturating_sub(8).max(13);
            let part2 = r.bytes(n.min(r.0.len()))?;
            nonce.extend_from_slice(part2);
            if nonce.last() == Some(&0) {
                nonce.pop();
            }
        }
        if capabilities & cap::PLUGIN_AUTH != 0 {
            plugin = String::from_utf8_lossy(r.nul_bytes()).chars().take(64).collect();
        }
    }
    Ok(Handshake {
        connection_id,
        server_version,
        capabilities,
        nonce,
        plugin,
    })
}

// ---------------------------------------------------------------------------------------------
// Writing

/// The first 32 bytes of a handshake response: capabilities, largest packet, collation, filler.
fn response_head(capabilities: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(128);
    out.extend_from_slice(&capabilities.to_le_bytes());
    out.extend_from_slice(&(1u32 << 24).to_le_bytes());
    out.push(UTF8MB4);
    out.extend_from_slice(&[0u8; 23]);
    out
}

/// `Protocol::SSLRequest`: the head of a handshake response with `CLIENT_SSL`.
pub fn ssl_request(capabilities: u32) -> Vec<u8> {
    response_head(capabilities | cap::SSL)
}

fn nul(out: &mut Vec<u8>, s: &[u8], what: &str) -> Result<(), ConnectError> {
    if s.contains(&0) {
        return Err(unsupported(format!("the {what} contains a NUL character")));
    }
    out.extend_from_slice(s);
    out.push(0);
    Ok(())
}

/// A length-encoded integer.
pub fn put_lenenc(out: &mut Vec<u8>, n: u64) {
    match n {
        0..=0xFA => out.push(n as u8),
        0xFB..=0xFFFF => {
            out.push(0xFC);
            out.extend_from_slice(&(n as u16).to_le_bytes());
        }
        0x1_0000..=0xFF_FFFF => {
            out.push(0xFD);
            out.extend_from_slice(&(n as u32).to_le_bytes()[..3]);
        }
        _ => {
            out.push(0xFE);
            out.extend_from_slice(&n.to_le_bytes());
        }
    }
}

/// `Protocol::HandshakeResponse41`; the database only with `CLIENT_CONNECT_WITH_DB`.
pub fn handshake_response(
    capabilities: u32,
    user: &str,
    auth: &[u8],
    database: &str,
    plugin: &str,
) -> Result<Vec<u8>, ConnectError> {
    let mut out = response_head(capabilities);
    nul(&mut out, user.as_bytes(), "user name")?;
    put_lenenc(&mut out, auth.len() as u64);
    out.extend_from_slice(auth);
    if capabilities & cap::CONNECT_WITH_DB != 0 {
        nul(&mut out, database.as_bytes(), "database name")?;
    }
    nul(&mut out, plugin.as_bytes(), "authentication method")?;
    Ok(out)
}

/// `COM_QUERY` with the statement text.
pub fn query(sql: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(sql.len() + 1);
    out.push(COM_QUERY);
    out.extend_from_slice(sql.as_bytes());
    out
}

// ---------------------------------------------------------------------------------------------
// Prepared statements

/// A value bound to a prepared statement's `?` (`COM_STMT_EXECUTE`), with the type it is sent as.
#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    /// `MYSQL_TYPE_NULL`, its bit set in the null bitmap, no value.
    Null,
    /// `MYSQL_TYPE_TINY`: 1 or 0, as MySQL's `TRUE` and `FALSE`.
    Logical(bool),
    /// `MYSQL_TYPE_LONGLONG`, 8 bytes.
    Int(i64),
    /// `MYSQL_TYPE_DOUBLE`, 8 bytes.
    Double(f64),
    /// `MYSQL_TYPE_VAR_STRING`, length-encoded, in the connection's character set (utf8mb4).
    Text(String),
    /// `MYSQL_TYPE_BLOB`, length-encoded.
    Binary(Vec<u8>),
}

impl Param {
    /// The `enum_field_types` code it is sent as.
    fn type_code(&self) -> u8 {
        match self {
            Param::Null => field::NULL,
            Param::Logical(_) => field::TINY,
            Param::Int(_) => field::LONGLONG,
            Param::Double(_) => field::DOUBLE,
            Param::Text(_) => field::VAR_STRING,
            Param::Binary(_) => field::BLOB,
        }
    }
}

/// `COM_STMT_PREPARE` with the statement text.
pub fn prepare(sql: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(sql.len() + 1);
    out.push(COM_STMT_PREPARE);
    out.extend_from_slice(sql.as_bytes());
    out
}

/// A `COM_STMT_PREPARE_OK`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prepared {
    pub id: u32,
    /// The column definitions that follow (then an EOF), and the parameter definitions before
    /// them (then an EOF).
    pub columns: u16,
    pub params: u16,
}

/// Parses a `COM_STMT_PREPARE_OK` (its `0x00` included).
pub fn parse_prepared(p: &[u8]) -> Result<Prepared, ConnectError> {
    let mut r = Rd(p);
    if r.u8()? != 0x00 {
        return Err(protocol("not an answer to COM_STMT_PREPARE"));
    }
    let id = r.u32()?;
    let columns = r.u16()?;
    let params = r.u16()?;
    Ok(Prepared { id, columns, params })
}

/// `COM_STMT_EXECUTE` of statement `id`, without a cursor, once, with `params` bound: the null
/// bitmap, the types (sent with each execution), then the values that are not null.
pub fn execute(id: u32, params: &[Param]) -> Result<Vec<u8>, ConnectError> {
    let mut out = vec![COM_STMT_EXECUTE];
    out.extend_from_slice(&id.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&1u32.to_le_bytes());
    if params.is_empty() {
        return Ok(out);
    }
    if params.len() > usize::from(u16::MAX) {
        return Err(unsupported("a statement takes at most 65,535 parameters"));
    }
    let mut nulls = vec![0u8; params.len().div_ceil(8)];
    for (i, p) in params.iter().enumerate() {
        if let (Param::Null, Some(b)) = (p, nulls.get_mut(i / 8)) {
            *b |= 1 << (i % 8);
        }
    }
    out.extend_from_slice(&nulls);
    // the types follow
    out.push(1);
    for p in params {
        out.extend_from_slice(&[p.type_code(), 0]);
    }
    for p in params {
        match p {
            Param::Null => {}
            Param::Logical(b) => out.push(u8::from(*b)),
            Param::Int(n) => out.extend_from_slice(&n.to_le_bytes()),
            Param::Double(x) => out.extend_from_slice(&x.to_le_bytes()),
            Param::Text(t) => {
                put_lenenc(&mut out, t.len() as u64);
                out.extend_from_slice(t.as_bytes());
            }
            Param::Binary(b) => {
                put_lenenc(&mut out, b.len() as u64);
                out.extend_from_slice(b);
            }
        }
    }
    Ok(out)
}

/// `COM_STMT_CLOSE` of statement `id` (the server does not answer it).
pub fn close(id: u32) -> Vec<u8> {
    let mut out = vec![COM_STMT_CLOSE];
    out.extend_from_slice(&id.to_le_bytes());
    out
}

/// How a value of a column type is laid out in a binary row (and in `COM_STMT_EXECUTE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// A little-endian number of this many bytes.
    Fixed(usize),
    /// A length byte (0, 4, 7 or 11 for a date, 0, 8 or 12 for a time), then the fields.
    Temporal,
    /// A length-encoded string: decimals as digits, text, bytes, `BIT` big-endian.
    LenEnc,
    /// `MYSQL_TYPE_NULL`: never a value.
    Null,
}

/// The layout of `enum_field_types` `ty`; `None` for a type BIcraft does not know.
pub fn layout(ty: u8) -> Option<Layout> {
    use field::*;
    Some(match ty {
        TINY => Layout::Fixed(1),
        SHORT | YEAR => Layout::Fixed(2),
        LONG | INT24 | FLOAT => Layout::Fixed(4),
        LONGLONG | DOUBLE => Layout::Fixed(8),
        DATE | NEWDATE | DATETIME | DATETIME2 | TIMESTAMP | TIMESTAMP2 | TIME | TIME2 => Layout::Temporal,
        DECIMAL | NEWDECIMAL | VARCHAR | BIT | VECTOR | JSON | ENUM | SET | TINY_BLOB | MEDIUM_BLOB
        | LONG_BLOB | BLOB | VAR_STRING | STRING | GEOMETRY => Layout::LenEnc,
        NULL => Layout::Null,
        _ => return None,
    })
}

/// The values of a binary row (`0x00`, a null bitmap whose bits start at 2, then each value that
/// is not null in its column type's [`Layout`]), each as its bytes: a number's, a date's or a
/// time's fields after their length byte, a string's content.
pub fn parse_binary_row<'a>(p: &'a [u8], columns: &[Column]) -> Result<Vec<Option<&'a [u8]>>, ConnectError> {
    let mut r = Rd(p);
    if r.u8()? != 0x00 {
        return Err(protocol("a binary row does not start with 0x00"));
    }
    let nulls = r.bytes(columns.len().saturating_add(9) / 8)?;
    let mut out = Vec::with_capacity(columns.len().min(4096));
    for (i, c) in columns.iter().enumerate() {
        let bit = i.saturating_add(2);
        if nulls.get(bit / 8).is_some_and(|b| b & (1 << (bit % 8)) != 0) {
            out.push(None);
            continue;
        }
        let v = match layout(c.ty) {
            Some(Layout::Fixed(n)) => r.bytes(n)?,
            Some(Layout::Temporal) => {
                let n = usize::from(r.u8()?);
                r.bytes(n)?
            }
            Some(Layout::LenEnc) => r
                .lenenc_bytes()?
                .ok_or_else(|| protocol("a binary row value with the length 0xFB"))?,
            Some(Layout::Null) | None => {
                return Err(protocol(format!(
                    "a binary row has a value for column `{}` of type {}",
                    c.name, c.ty
                )));
            }
        };
        out.push(Some(v));
    }
    if !r.is_empty() {
        return Err(protocol("a binary row has more values than columns"));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Result sets

/// A column definition (`Protocol::ColumnDefinition41`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The collation id of the values sent (63: binary).
    pub charset: u16,
    /// The column's maximum length (display width for numbers, bits for `BIT`).
    pub length: u32,
    /// `enum_field_types`.
    pub ty: u8,
    pub flags: u16,
    pub decimals: u8,
}

pub fn parse_column(p: &[u8]) -> Result<Column, ConnectError> {
    let mut r = Rd(p);
    for _ in 0..4 {
        // catalog, schema, table, org_table
        r.lenenc_bytes()?;
    }
    let name = r.lenenc_text()?;
    r.lenenc_bytes()?; // org_name
    match r.lenenc()? {
        Some(n) if n >= 12 => {}
        _ => return Err(protocol("a column definition without its fixed fields")),
    }
    Ok(Column {
        name,
        charset: r.u16()?,
        length: r.u32()?,
        ty: r.u8()?,
        flags: r.u16()?,
        decimals: r.u8()?,
    })
}

/// Whether `p` is an `EOF_Packet` (`0xFE`, shorter than 9 bytes: a row starting with `0xFE` is a
/// value of at least 2^24 bytes).
pub fn is_eof(p: &[u8]) -> bool {
    p.first() == Some(&0xFE) && p.len() < 9
}

/// The status flags of an `EOF_Packet` or an `OK_Packet` (0 when absent).
pub fn status(p: &[u8]) -> u16 {
    let mut r = Rd(p);
    match r.u8() {
        Ok(0xFE) if p.len() < 9 => {
            let _warnings = r.u16();
            r.u16().unwrap_or(0)
        }
        Ok(0x00 | 0xFE) => {
            let _ = r.lenenc();
            let _ = r.lenenc();
            r.u16().unwrap_or(0)
        }
        _ => 0,
    }
}

/// The values of a text row: `count` length-encoded strings, `0xFB` for NULL.
pub fn parse_row(p: &[u8], count: usize) -> Result<Vec<Option<&[u8]>>, ConnectError> {
    let mut r = Rd(p);
    let mut out = Vec::with_capacity(count.min(4096));
    for _ in 0..count {
        out.push(r.lenenc_bytes()?);
    }
    if !r.is_empty() {
        return Err(protocol("a row has more values than columns"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_frame_and_split() {
        let mut seq = 0;
        let small = frame(b"abc", &mut seq);
        assert_eq!(small, [3, 0, 0, 0, b'a', b'b', b'c']);
        let mut s = 0;
        assert_eq!(read_packet(&mut small.as_slice(), &mut s, 100).unwrap(), b"abc");
        assert_eq!(s, 1);
        // out of order
        let mut s = 5;
        assert!(read_packet(&mut small.as_slice(), &mut s, 100).is_err());
        // over the cap
        let mut s = 0;
        assert_eq!(
            read_packet(&mut small.as_slice(), &mut s, 2).unwrap_err().kind,
            ConnectErrorKind::Limit
        );
        // a payload of exactly 2^24 - 1 bytes is followed by an empty packet
        let big = vec![7u8; MAX_CHUNK];
        let mut seq = 0;
        let framed = frame(&big, &mut seq);
        assert_eq!(seq, 2);
        assert_eq!(framed.len(), MAX_CHUNK + 8);
        let mut s = 0;
        assert_eq!(
            read_packet(&mut framed.as_slice(), &mut s, 1 << 25)
                .unwrap()
                .len(),
            MAX_CHUNK
        );
        // announced but missing bytes
        let mut s = 0;
        assert!(read_packet(&mut &[9u8, 0, 0, 0, 1][..], &mut s, 100).is_err());
    }

    #[test]
    fn lenenc_round_trips() {
        for n in [0u64, 250, 251, 0xFFFF, 0x1_0000, 0xFF_FFFF, 0x100_0000, u64::MAX] {
            let mut b = Vec::new();
            put_lenenc(&mut b, n);
            assert_eq!(Rd(&b).lenenc().unwrap(), Some(n), "{n}");
        }
        assert_eq!(Rd(&[0xFB]).lenenc().unwrap(), None);
        assert!(Rd(&[0xFF]).lenenc().is_err());
        assert!(Rd(&[0xFE, 1]).lenenc().is_err());
    }

    #[test]
    fn executions_carry_nulls_types_and_values() {
        let e = execute(
            7,
            &[
                Param::Int(-2),
                Param::Null,
                Param::Text("a'\\".into()),
                Param::Logical(true),
            ],
        )
        .unwrap();
        let mut want = vec![COM_STMT_EXECUTE, 7, 0, 0, 0, 0, 1, 0, 0, 0];
        // the second parameter null, the types bound, then the values but the null
        want.extend_from_slice(&[0b10, 1, field::LONGLONG, 0, field::NULL, 0]);
        want.extend_from_slice(&[field::VAR_STRING, 0, field::TINY, 0]);
        want.extend_from_slice(&(-2i64).to_le_bytes());
        want.extend_from_slice(&[3, b'a', b'\'', b'\\', 1]);
        assert_eq!(e, want);
        assert_eq!(execute(1, &[]).unwrap().len(), 10);
        assert!(execute(1, &vec![Param::Null; 65_536]).is_err());
    }

    fn col(ty: u8) -> Column {
        Column {
            name: "c".into(),
            charset: 63,
            length: 11,
            ty,
            flags: 0,
            decimals: 0,
        }
    }

    #[test]
    fn binary_rows_read_by_their_column_types() {
        let cols = [
            col(field::LONG),
            col(field::VAR_STRING),
            col(field::DATETIME),
            col(field::TINY),
        ];
        // the second column null (bit 3)
        let row = [0, 0b1000, 5, 0, 0, 0, 4, 0xE9, 0x07, 12, 2, 9];
        let v = parse_binary_row(&row, &cols).unwrap();
        assert_eq!(
            v,
            [
                Some(&[5, 0, 0, 0][..]),
                None,
                Some(&[0xE9, 0x07, 12, 2][..]),
                Some(&[9][..])
            ]
        );
        // hostile rows are errors
        for bad in [
            &[1, 0b1000, 5, 0, 0, 0, 4, 0xE9, 0x07, 12, 2, 9][..],
            &[0, 0b1000, 5, 0, 0][..],
            &[0, 0b1000, 5, 0, 0, 0, 11, 0xE9, 0x07, 12, 2, 9][..],
            &[0, 0b1000, 5, 0, 0, 0, 4, 0xE9, 0x07, 12, 2, 9, 0][..],
            &[0][..],
        ] {
            assert!(parse_binary_row(bad, &cols).is_err(), "{bad:?}");
        }
        // a value of type NULL, or of a type without a known layout
        assert!(parse_binary_row(&[0, 0, 1], &[col(field::NULL)]).is_err());
        assert!(parse_binary_row(&[0, 0, 1], &[col(20)]).is_err());
        assert_eq!(
            parse_binary_row(&[0, 0b100], &[col(field::NULL)]).unwrap(),
            [None]
        );
        // a string marked NULL by its length
        assert!(parse_binary_row(&[0, 0, 0xFB], &[col(field::BLOB)]).is_err());
        assert_eq!(
            parse_prepared(&[0, 9, 0, 0, 0, 2, 0, 1, 0, 0, 0, 0]).unwrap(),
            Prepared {
                id: 9,
                columns: 2,
                params: 1
            }
        );
        assert!(
            parse_prepared(&[0, 9, 0, 0]).is_err()
                && parse_prepared(&[0xFF, 0, 0, 0, 0, 0, 0, 0, 0]).is_err()
        );
    }

    #[test]
    fn errors_parse() {
        let e = parse_err(b"\xff\x15\x04#28000Access denied").unwrap();
        assert_eq!(
            (e.code, e.state.as_str(), e.message.as_str()),
            (1045, "28000", "Access denied")
        );
        let e = parse_err(b"\xff\x10\x04Too many connections").unwrap();
        assert_eq!((e.code, e.state.as_str()), (1040, "HY000"));
        assert!(parse_err(b"\xff\x10").is_err());
    }
}

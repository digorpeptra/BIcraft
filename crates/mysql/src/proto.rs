//! The packets of MySQL's client/server protocol (MySQL Source Code Documentation, *Client/Server
//! Protocol*: *MySQL Packets*, *Basic Data Types*, *Connection Phase*, *Text Protocol*): the
//! packets BIcraft sends, built here, and the packets it reads, framed by [`read_packet`] and
//! parsed by the functions below.
//!
//! Every packet is a 3-byte little-endian payload length, a sequence id, and the payload; a
//! payload of 2^24 − 1 bytes continues in the next packet. The length is checked against a cap
//! before anything is read for it, the buffer grows only with bytes that arrived, and the parsers
//! read through [`Rd`], whose every read is checked: a malformed or hostile packet is an error,
//! never a panic.

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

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

/// A protocol error (a malformed or truncated packet): the connection is not reused.
pub fn protocol(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, format!("MySQL: {}", message.into()))
}

pub fn io_error(e: &std::io::Error) -> ConnectError {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::UnexpectedEof => protocol("the server's answer ended early"),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => protocol("the server did not answer in time"),
        _ => protocol(format!("connection failed: {e}")),
    }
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
    let _thread = r.u32()?;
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

/// `Protocol::HandshakeResponse41`.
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
    nul(&mut out, database.as_bytes(), "database name")?;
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

//! The messages of SAP HANA's SQL Command Network Protocol (SAP HANA SQL Command Network Protocol
//! Reference: "Initialization", "Message Header", "Segment Header", "Part Header", the part
//! kinds, the field lists of the authentication part, option parts, the error part): the
//! initialization request, messages of segments and parts written and read back with every
//! length checked against what was read. Integers are little-endian, the byte order BIcraft
//! asks for. See docs/formats/hana.md.
//!
//! Role: parse connector

use std::io::Read;

use bicraft_data::connect::{ConnectError, ConnectErrorKind};

use crate::cesu;

/// The connector in messages.
pub const PRODUCT: &str = "SAP HANA";

pub const MESSAGE_HEADER: usize = 32;
pub const SEGMENT_HEADER: usize = 24;
pub const PART_HEADER: usize = 16;

/// Message types of a request segment.
pub mod message {
    pub const EXECUTE_DIRECT: u8 = 2;
    pub const READ_LOB: u8 = 16;
    pub const AUTHENTICATE: u8 = 65;
    pub const CONNECT: u8 = 66;
    pub const CLOSE_RESULT_SET: u8 = 69;
    pub const FETCH_NEXT: u8 = 71;
    pub const DISCONNECT: u8 = 77;
}

/// Segment kinds.
pub mod segment {
    pub const REQUEST: u8 = 1;
    pub const REPLY: u8 = 2;
    pub const ERROR: u8 = 5;
}

/// Part kinds.
pub mod part {
    pub const COMMAND: u8 = 3;
    pub const RESULT_SET: u8 = 5;
    pub const ERROR: u8 = 6;
    pub const ROWS_AFFECTED: u8 = 12;
    pub const RESULT_SET_ID: u8 = 13;
    pub const READ_LOB_REQUEST: u8 = 17;
    pub const READ_LOB_REPLY: u8 = 18;
    pub const AUTHENTICATION: u8 = 33;
    pub const CLIENT_ID: u8 = 35;
    pub const CONNECT_OPTIONS: u8 = 42;
    pub const FETCH_SIZE: u8 = 45;
    pub const RESULT_SET_METADATA: u8 = 48;
}

/// Part attributes.
pub mod attr {
    pub const LAST_PACKET: u8 = 1;
    pub const NEXT_PACKET: u8 = 2;
    pub const FIRST_PACKET: u8 = 4;
    pub const ROW_NOT_FOUND: u8 = 8;
    pub const RESULT_SET_CLOSED: u8 = 16;
}

/// Function codes of a reply segment.
pub mod function {
    pub const NIL: u16 = 0;
    pub const SELECT: u16 = 5;
    pub const FETCH: u16 = 10;
    pub const CONNECT: u16 = 14;
    pub const READ_LOB: u16 = 16;
    pub const DISCONNECT: u16 = 18;
    pub const CLOSE_CURSOR: u16 = 19;
}

/// Connect option ids and the type codes of option values.
pub mod option {
    pub const CLIENT_LOCALE: u8 = 3;
    pub const DATA_FORMAT_VERSION: u8 = 12;
    pub const DATA_FORMAT_VERSION2: u8 = 23;
    pub const TYPE_INT: u8 = 3;
    pub const TYPE_BIGINT: u8 = 4;
    pub const TYPE_DOUBLE: u8 = 7;
    pub const TYPE_BOOLEAN: u8 = 28;
    pub const TYPE_STRING: u8 = 29;
}

/// The client's product version (4.20) and protocol version (4.1).
pub const PRODUCT_VERSION: (u8, u16) = (4, 20);
pub const PROTOCOL_VERSION: (u8, u16) = (4, 1);

pub fn protocol(message: impl Into<String>) -> ConnectError {
    bicraft_data::wire::protocol(PRODUCT, message)
}

pub fn io_error(e: &std::io::Error) -> ConnectError {
    bicraft_data::wire::io_error(PRODUCT, e)
}

/// The 14 bytes that open a connection: a filler, the versions, and one option, the byte order
/// (1: little-endian).
pub fn init_request() -> [u8; 14] {
    let (pm, pn) = PRODUCT_VERSION;
    let (rm, rn) = PROTOCOL_VERSION;
    let [p0, p1] = pn.to_le_bytes();
    let [r0, r1] = rn.to_le_bytes();
    [0xFF, 0xFF, 0xFF, 0xFF, pm, p0, p1, rm, r0, r1, 0, 1, 1, 1]
}

/// The server's product and protocol versions from its 8-byte initialization reply.
pub fn init_reply(b: &[u8; 8]) -> ((u8, u16), (u8, u16)) {
    (
        (b[0], u16::from_le_bytes([b[1], b[2]])),
        (b[3], u16::from_le_bytes([b[4], b[5]])),
    )
}

/// A cursor over received bytes: every read checks what is left.
pub struct Rd<'a> {
    pub b: &'a [u8],
    pub pos: usize,
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }

    pub fn rest(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("a length past the end")?;
        let s = self
            .b
            .get(self.pos..end)
            .ok_or("a value past the end of its part")?;
        self.pos = end;
        Ok(s)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let s = self.bytes(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }

    pub fn u8(&mut self) -> Result<u8, String> {
        Ok(self.array::<1>()?[0])
    }

    pub fn i16(&mut self) -> Result<i16, String> {
        self.array().map(i16::from_le_bytes)
    }

    pub fn u16(&mut self) -> Result<u16, String> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn i32(&mut self) -> Result<i32, String> {
        self.array().map(i32::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn i64(&mut self) -> Result<i64, String> {
        self.array().map(i64::from_le_bytes)
    }

    pub fn skip(&mut self, n: usize) -> Result<(), String> {
        self.bytes(n).map(|_| ())
    }
}

/// A part: its kind, attributes, argument count and buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub kind: u8,
    pub attributes: u8,
    pub args: i32,
    pub data: Vec<u8>,
}

impl Part {
    pub fn new(kind: u8, args: i32, data: Vec<u8>) -> Self {
        Self {
            kind,
            attributes: 0,
            args,
            data,
        }
    }
}

/// What a segment header says beside its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Head {
    /// A request: its message type and whether the server commits after it.
    Request { message_type: u8, commit: bool },
    /// A reply ([`segment::REPLY`] or [`segment::ERROR`]) and its function code.
    Reply { kind: u8, function: u16 },
}

/// A message of one or more segments, their parts in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub session: i64,
    pub packet: i32,
    /// The first segment's header; an error segment anywhere wins.
    pub head: Head,
    pub parts: Vec<Part>,
}

impl Message {
    pub fn part(&self, kind: u8) -> Option<&Part> {
        self.parts.iter().find(|p| p.kind == kind)
    }

    pub fn is_error(&self) -> bool {
        matches!(
            self.head,
            Head::Reply {
                kind: segment::ERROR,
                ..
            }
        )
    }
}

fn len32(n: usize, what: &str) -> Result<u32, String> {
    u32::try_from(n).map_err(|_| format!("{what} is larger than 4 GiB"))
}

/// The varpart size a client announces: the room it has for a reply.
pub const VARPART_SIZE: u32 = (1 << 20) - MESSAGE_HEADER as u32;

/// A message of one segment holding `parts`.
pub fn encode(session: i64, packet: i32, head: Head, parts: &[Part]) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    for p in parts {
        let (count, big) = match i16::try_from(p.args) {
            Ok(n) => (n, 0i32),
            Err(_) => (-1i16, p.args),
        };
        let len = i32::try_from(p.data.len()).map_err(|_| "a part is larger than 2 GiB")?;
        body.push(p.kind);
        body.push(p.attributes);
        body.extend_from_slice(&count.to_le_bytes());
        body.extend_from_slice(&big.to_le_bytes());
        body.extend_from_slice(&len.to_le_bytes());
        body.extend_from_slice(&len.to_le_bytes());
        body.extend_from_slice(&p.data);
        let pad = (8 - p.data.len() % 8) % 8;
        body.resize(body.len() + pad, 0);
    }
    let seg_len = body
        .len()
        .checked_add(SEGMENT_HEADER)
        .ok_or("a segment is too large")?;
    let nparts = i16::try_from(parts.len()).map_err(|_| "too many parts")?;
    let mut seg = Vec::with_capacity(seg_len);
    seg.extend_from_slice(&len32(seg_len, "a segment")?.to_le_bytes());
    seg.extend_from_slice(&0i32.to_le_bytes());
    seg.extend_from_slice(&nparts.to_le_bytes());
    seg.extend_from_slice(&1i16.to_le_bytes());
    match head {
        Head::Request { message_type, commit } => {
            seg.push(segment::REQUEST);
            seg.push(message_type);
            seg.push(u8::from(commit));
            seg.push(0);
        }
        Head::Reply { kind, function } => {
            seg.push(kind);
            seg.push(0);
            seg.extend_from_slice(&function.to_le_bytes());
        }
    }
    seg.extend_from_slice(&[0u8; 8]);
    seg.extend_from_slice(&body);
    let varpart = len32(seg.len(), "a message")?;
    let mut out = Vec::with_capacity(MESSAGE_HEADER + seg.len());
    out.extend_from_slice(&session.to_le_bytes());
    out.extend_from_slice(&packet.to_le_bytes());
    out.extend_from_slice(&varpart.to_le_bytes());
    out.extend_from_slice(&varpart.max(VARPART_SIZE).to_le_bytes());
    out.extend_from_slice(&1i16.to_le_bytes());
    out.extend_from_slice(&[0u8; 10]);
    out.extend_from_slice(&seg);
    Ok(out)
}

/// The session id, packet count and varpart length of a 32-byte message header, and its number
/// of segments.
pub fn header(h: &[u8; MESSAGE_HEADER]) -> Result<(i64, i32, usize, usize), String> {
    let mut r = Rd::new(h);
    let session = r.i64()?;
    let packet = r.i32()?;
    let varpart = r.u32()?;
    let _size = r.u32()?;
    let segments = r.i16()?;
    let segments = usize::try_from(segments).map_err(|_| "a negative number of segments")?;
    let varpart = usize::try_from(varpart).map_err(|_| "a message too large for this computer")?;
    Ok((session, packet, varpart, segments))
}

/// The segments of a message body (after its header).
pub fn parse(session: i64, packet: i32, segments: usize, body: &[u8]) -> Result<Message, String> {
    if segments == 0 {
        return Err("a message without segments".into());
    }
    let mut r = Rd::new(body);
    let mut head = None;
    let mut parts = Vec::new();
    for _ in 0..segments {
        let start = r.pos;
        let mut s = Rd::new(r.bytes(SEGMENT_HEADER)?);
        let len = usize::try_from(s.i32()?).map_err(|_| "a negative segment length")?;
        let _offset = s.i32()?;
        let nparts = usize::try_from(s.i16()?).map_err(|_| "a negative number of parts")?;
        let _number = s.i16()?;
        let kind = s.u8()?;
        let this = if kind == segment::REQUEST {
            let message_type = s.u8()?;
            let commit = s.u8()? != 0;
            Head::Request { message_type, commit }
        } else {
            let _ = s.u8()?;
            let function = s.u16()?;
            Head::Reply { kind, function }
        };
        if len < SEGMENT_HEADER {
            return Err("a segment shorter than its header".into());
        }
        let end = start.checked_add(len).ok_or("a segment past the end")?;
        if end > body.len() {
            return Err("a segment longer than its message".into());
        }
        let mut p = Rd::new(body.get(r.pos..end).ok_or("a segment past the end")?);
        for _ in 0..nparts {
            let mut h = Rd::new(p.bytes(PART_HEADER)?);
            let kind = h.u8()?;
            let attributes = h.u8()?;
            let count = h.i16()?;
            let big = h.i32()?;
            let len = usize::try_from(h.i32()?).map_err(|_| "a negative part length")?;
            let args = if count == -1 { big } else { i32::from(count) };
            if args < 0 {
                return Err("a negative argument count".into());
            }
            let data = p.bytes(len)?.to_vec();
            let pad = (8 - len % 8) % 8;
            p.skip(pad.min(p.rest()))?;
            parts.push(Part {
                kind,
                attributes,
                args,
                data,
            });
        }
        r.pos = end;
        head = match (head, this) {
            (None, h) => Some(h),
            (
                Some(_),
                h @ Head::Reply {
                    kind: segment::ERROR, ..
                },
            ) => Some(h),
            (h, _) => h,
        };
    }
    let head = head.ok_or("a message without segments")?;
    Ok(Message {
        session,
        packet,
        head,
        parts,
    })
}

/// Reads one message, at most `max` bytes after its header.
pub fn read<R: Read>(r: &mut R, max: usize) -> Result<Message, ConnectError> {
    let mut h = [0u8; MESSAGE_HEADER];
    r.read_exact(&mut h).map_err(|e| io_error(&e))?;
    let (session, packet, varpart, segments) = header(&h).map_err(protocol)?;
    if varpart > max {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{PRODUCT}: an answer larger than {max} bytes"),
        ));
    }
    // grown as bytes arrive, so a header that lies about its length allocates nothing
    let mut body = Vec::new();
    let want = u64::try_from(varpart).map_err(|_| protocol("a message too large"))?;
    r.take(want).read_to_end(&mut body).map_err(|e| io_error(&e))?;
    if body.len() != varpart {
        return Err(protocol("a message ended early"));
    }
    parse(session, packet, segments, &body).map_err(protocol)
}

/// A field list (the authentication part): a count int2, then each field's length and bytes.
/// The length is one byte up to 245, else `F6` and an int2 (as SAP's own client writes it).
pub fn fields(list: &[&[u8]]) -> Result<Vec<u8>, String> {
    let n = i16::try_from(list.len()).map_err(|_| "too many fields")?;
    let mut out = n.to_le_bytes().to_vec();
    for f in list {
        match f.len() {
            l @ 0..=245 => out.push(l as u8),
            l => {
                let l = i16::try_from(l).map_err(|_| "a field longer than 32767 bytes")?;
                out.push(0xF6);
                out.extend_from_slice(&l.to_le_bytes());
            }
        }
        out.extend_from_slice(f);
    }
    Ok(out)
}

/// The fields of a field list. A length byte up to 245 is the length; `F6` is followed by an
/// int2, `F7` by an int4, `FF` by a big-endian int2; `F8` to `FE` are refused.
pub fn parse_fields(b: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut r = Rd::new(b);
    let n = usize::try_from(r.i16()?).map_err(|_| "a negative field count")?;
    let mut out = Vec::with_capacity(n.min(64));
    for _ in 0..n {
        let len = match r.u8()? {
            l @ 0..=245 => usize::from(l),
            0xF6 => usize::from(r.u16()?),
            0xF7 => usize::try_from(r.u32()?).map_err(|_| "a field too long for this computer")?,
            0xFF => usize::from(u16::from_be_bytes(r.array()?)),
            l => return Err(format!("a field length indicator {l}")),
        };
        out.push(r.bytes(len)?);
    }
    Ok(out)
}

/// An option value.
#[derive(Debug, Clone, PartialEq)]
pub enum OptValue {
    Int(i32),
    BigInt(i64),
    Double(f64),
    Bool(bool),
    Text(String),
}

/// An option list: each option's id, type code and value.
pub fn options(list: &[(u8, OptValue)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, v) in list {
        out.push(*id);
        match v {
            OptValue::Int(n) => {
                out.push(option::TYPE_INT);
                out.extend_from_slice(&n.to_le_bytes());
            }
            OptValue::BigInt(n) => {
                out.push(option::TYPE_BIGINT);
                out.extend_from_slice(&n.to_le_bytes());
            }
            OptValue::Double(x) => {
                out.push(option::TYPE_DOUBLE);
                out.extend_from_slice(&x.to_le_bytes());
            }
            OptValue::Bool(b) => {
                out.push(option::TYPE_BOOLEAN);
                out.push(u8::from(*b));
            }
            OptValue::Text(t) => {
                let b = cesu::encode(t);
                let b = b.get(..b.len().min(i16::MAX as usize)).unwrap_or_default();
                out.push(option::TYPE_STRING);
                out.extend_from_slice(&(b.len() as i16).to_le_bytes());
                out.extend_from_slice(b);
            }
        }
    }
    out
}

/// The `count` options of an option list.
pub fn parse_options(b: &[u8], count: i32) -> Result<Vec<(u8, OptValue)>, String> {
    let mut r = Rd::new(b);
    let mut out = Vec::new();
    for _ in 0..count {
        let id = r.u8()?;
        let v = match r.u8()? {
            option::TYPE_INT => OptValue::Int(r.i32()?),
            option::TYPE_BIGINT => OptValue::BigInt(r.i64()?),
            option::TYPE_DOUBLE => OptValue::Double(f64::from_le_bytes(r.array()?)),
            option::TYPE_BOOLEAN => OptValue::Bool(r.u8()? != 0),
            option::TYPE_STRING => {
                let n = usize::try_from(r.i16()?).map_err(|_| "a negative option length")?;
                OptValue::Text(cesu::decode(r.bytes(n)?)?)
            }
            t => return Err(format!("an option of type code {t}")),
        };
        out.push((id, v));
    }
    Ok(out)
}

/// An error or warning of an error part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerError {
    pub code: i32,
    pub position: i32,
    /// 0 warning, 1 error, 2 fatal.
    pub level: u8,
    pub state: String,
    pub text: String,
}

/// The `count` errors of an error part.
pub fn parse_errors(b: &[u8], count: i32) -> Result<Vec<ServerError>, String> {
    let mut r = Rd::new(b);
    let mut out = Vec::new();
    for _ in 0..count {
        let start = r.pos;
        let code = r.i32()?;
        let position = r.i32()?;
        let len = usize::try_from(r.i32()?).map_err(|_| "a negative error text length")?;
        let level = r.u8()?;
        let state = String::from_utf8_lossy(r.bytes(5)?).trim_end().to_string();
        let text = cesu::decode(r.bytes(len)?).unwrap_or_else(|_| "(unreadable text)".into());
        let used = r.pos - start;
        r.skip(((8 - used % 8) % 8).min(r.rest()))?;
        out.push(ServerError {
            code,
            position,
            level,
            state,
            text,
        });
    }
    Ok(out)
}

/// The error part of `errors`.
pub fn error_part(errors: &[ServerError]) -> Part {
    let mut data = Vec::new();
    for e in errors {
        let text = cesu::encode(&e.text);
        let start = data.len();
        data.extend_from_slice(&e.code.to_le_bytes());
        data.extend_from_slice(&e.position.to_le_bytes());
        data.extend_from_slice(&i32::try_from(text.len()).unwrap_or(0).to_le_bytes());
        data.push(e.level);
        let mut st = e.state.as_bytes().to_vec();
        st.resize(5, b' ');
        data.extend_from_slice(&st);
        data.extend_from_slice(&text);
        let used = data.len() - start;
        data.resize(data.len() + (8 - used % 8) % 8, 0);
    }
    Part::new(part::ERROR, i32::try_from(errors.len()).unwrap_or(0), data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_and_lists_round_trip() {
        let parts = [
            Part::new(part::COMMAND, 1, b"SELECT 1 FROM DUMMY".to_vec()),
            Part::new(part::FETCH_SIZE, 1, 1000i32.to_le_bytes().to_vec()),
        ];
        let head = Head::Request {
            message_type: message::EXECUTE_DIRECT,
            commit: true,
        };
        let b = encode(7, 3, head, &parts).unwrap();
        assert_eq!(b.len() % 8, 0);
        let h: [u8; 32] = b[..32].try_into().unwrap();
        let (session, packet, varpart, segments) = header(&h).unwrap();
        assert_eq!((session, packet, varpart, segments), (7, 3, b.len() - 32, 1));
        let m = parse(session, packet, segments, &b[32..]).unwrap();
        assert_eq!(m.head, head);
        assert_eq!(m.parts, parts);
        // a truncated body is an error, never a panic
        for cut in 0..b.len() - 32 {
            let _ = parse(7, 3, 1, &b[32..32 + cut]);
        }

        let long = vec![7u8; 300];
        let f = fields(&[b"USER", &long, b""]).unwrap();
        assert_eq!(parse_fields(&f).unwrap(), vec![&b"USER"[..], &long[..], &b""[..]]);
        assert!(parse_fields(&f[..f.len() - 1]).is_err());
        // the long forms SAP's client reads: F6 (int2), F7 (int4), FF (big-endian int2)
        assert_eq!(
            parse_fields(&[1, 0, 0xF6, 2, 0, 7, 8]).unwrap(),
            vec![&[7u8, 8][..]]
        );
        assert_eq!(
            parse_fields(&[1, 0, 0xF7, 1, 0, 0, 0, 9]).unwrap(),
            vec![&[9u8][..]]
        );
        assert_eq!(parse_fields(&[1, 0, 0xFF, 0, 1, 9]).unwrap(), vec![&[9u8][..]]);
        assert!(parse_fields(&[1, 0, 0xF8, 9]).is_err());

        let o = options(&[
            (option::CLIENT_LOCALE, OptValue::Text("en_US".into())),
            (option::DATA_FORMAT_VERSION2, OptValue::Int(4)),
            (1, OptValue::Bool(true)),
        ]);
        assert_eq!(
            parse_options(&o, 3).unwrap(),
            vec![
                (option::CLIENT_LOCALE, OptValue::Text("en_US".into())),
                (option::DATA_FORMAT_VERSION2, OptValue::Int(4)),
                (1, OptValue::Bool(true)),
            ]
        );

        let errs = vec![
            ServerError {
                code: 259,
                position: 14,
                level: 1,
                state: "HY000".into(),
                text: "invalid table name: Could not find table/view NOPE".into(),
            },
            ServerError {
                code: 1,
                position: 0,
                level: 0,
                state: "01000".into(),
                text: "w".into(),
            },
        ];
        let p = error_part(&errs);
        assert_eq!(parse_errors(&p.data, p.args).unwrap(), errs);
        assert_eq!(init_request().len(), 14);
        assert_eq!(init_reply(&[4, 20, 0, 4, 1, 0, 0, 0]), ((4, 20), (4, 1)));
    }
}

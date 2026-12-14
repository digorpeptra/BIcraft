//! Thrift's binary protocol (Apache Thrift, `doc/specs/thrift-binary-protocol.md`): messages
//! with the strict header, structs as typed field ids, lists, sets and maps, all integers
//! big-endian. Values decode into a tree of [`Val`]; lists of numbers and strings decode into
//! packed vectors (a `TColumn`'s values), so a reply takes about as much memory as its bytes.
//!
//! The decoder reads within a budget: the reply's bytes, plus [`NODE_COST`] for every struct,
//! string and collection element it builds, and refuses to nest deeper than [`MAX_DEPTH`], so a
//! hostile reply can neither exhaust memory nor the stack. See docs/formats/hiveserver2.md.
//!
//! Role: parse connector

use std::io::Read;

/// Field and element types.
pub mod ty {
    pub const STOP: u8 = 0;
    pub const BOOL: u8 = 2;
    pub const I8: u8 = 3;
    pub const DOUBLE: u8 = 4;
    pub const I16: u8 = 6;
    pub const I32: u8 = 8;
    pub const I64: u8 = 10;
    pub const STRING: u8 = 11;
    pub const STRUCT: u8 = 12;
    pub const MAP: u8 = 13;
    pub const SET: u8 = 14;
    pub const LIST: u8 = 15;
    pub const UUID: u8 = 16;
}

/// Message types.
pub mod kind {
    pub const CALL: u8 = 1;
    pub const REPLY: u8 = 2;
    pub const EXCEPTION: u8 = 3;
}

/// Deepest nesting of structs and collections decoded.
pub const MAX_DEPTH: usize = 64;
/// The budget a struct, string or collection element costs beside its bytes.
pub const NODE_COST: usize = 24;
/// Longest method name read.
const MAX_NAME: usize = 256;

/// A decoded value.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Bool(bool),
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    Double(f64),
    /// A string or binary value.
    Bin(Vec<u8>),
    Struct(Fields),
    Uuid([u8; 16]),
    /// A list or set of structs, collections or UUIDs, with the element type.
    List(u8, Vec<Val>),
    /// A map: key type, value type, pairs.
    Map(u8, u8, Vec<(Val, Val)>),
    Bools(Vec<bool>),
    I8s(Vec<i8>),
    I16s(Vec<i16>),
    I32s(Vec<i32>),
    I64s(Vec<i64>),
    Doubles(Vec<f64>),
    Bins(Vec<Vec<u8>>),
}

impl Val {
    /// The field type of the value.
    pub fn ty(&self) -> u8 {
        match self {
            Val::Bool(_) => ty::BOOL,
            Val::I8(_) => ty::I8,
            Val::I16(_) => ty::I16,
            Val::I32(_) => ty::I32,
            Val::I64(_) => ty::I64,
            Val::Double(_) => ty::DOUBLE,
            Val::Bin(_) => ty::STRING,
            Val::Struct(_) => ty::STRUCT,
            Val::Uuid(_) => ty::UUID,
            Val::Map(..) => ty::MAP,
            _ => ty::LIST,
        }
    }

    /// A string value.
    pub fn text(t: &str) -> Val {
        Val::Bin(t.as_bytes().to_vec())
    }
}

/// The fields of a struct (or union), by id, in the order they came.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fields(pub Vec<(i16, Val)>);

impl Fields {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds a field.
    pub fn with(mut self, id: i16, v: Val) -> Self {
        self.0.push((id, v));
        self
    }

    pub fn get(&self, id: i16) -> Option<&Val> {
        self.0.iter().find(|(i, _)| *i == id).map(|(_, v)| v)
    }

    pub fn i32(&self, id: i16) -> Option<i32> {
        match self.get(id) {
            Some(Val::I32(n)) => Some(*n),
            _ => None,
        }
    }

    pub fn bool(&self, id: i16) -> Option<bool> {
        match self.get(id) {
            Some(Val::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn bin(&self, id: i16) -> Option<&[u8]> {
        match self.get(id) {
            Some(Val::Bin(b)) => Some(b),
            _ => None,
        }
    }

    /// A string field, invalid UTF-8 replaced.
    pub fn text(&self, id: i16) -> Option<String> {
        self.bin(id).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    pub fn strct(&self, id: i16) -> Option<&Fields> {
        match self.get(id) {
            Some(Val::Struct(f)) => Some(f),
            _ => None,
        }
    }

    /// A list of structs (an empty list of any element type is empty).
    pub fn structs(&self, id: i16) -> Option<Vec<&Fields>> {
        match self.get(id) {
            Some(Val::List(_, l)) => Some(
                l.iter()
                    .filter_map(|v| match v {
                        Val::Struct(f) => Some(f),
                        _ => None,
                    })
                    .collect(),
            ),
            Some(v) if is_empty_list(v) => Some(Vec::new()),
            _ => None,
        }
    }

    /// The single field of a union.
    pub fn union(&self) -> Option<(i16, &Val)> {
        match self.0.as_slice() {
            [(id, v)] => Some((*id, v)),
            _ => None,
        }
    }
}

/// Whether `v` is a list of no elements, whatever its element type.
fn is_empty_list(v: &Val) -> bool {
    match v {
        Val::List(_, l) => l.is_empty(),
        Val::Bools(l) => l.is_empty(),
        Val::I8s(l) => l.is_empty(),
        Val::I16s(l) => l.is_empty(),
        Val::I32s(l) => l.is_empty(),
        Val::I64s(l) => l.is_empty(),
        Val::Doubles(l) => l.is_empty(),
        Val::Bins(l) => l.is_empty(),
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// Encoding

fn len32(n: usize) -> Result<[u8; 4], String> {
    i32::try_from(n)
        .map(i32::to_be_bytes)
        .map_err(|_| "a Thrift value longer than 2 GiB".to_string())
}

fn put_val(out: &mut Vec<u8>, v: &Val) -> Result<(), String> {
    fn list_head(out: &mut Vec<u8>, elem: u8, n: usize) -> Result<(), String> {
        out.push(elem);
        out.extend_from_slice(&len32(n)?);
        Ok(())
    }
    match v {
        Val::Bool(b) => out.push(u8::from(*b)),
        Val::I8(n) => out.extend_from_slice(&n.to_be_bytes()),
        Val::I16(n) => out.extend_from_slice(&n.to_be_bytes()),
        Val::I32(n) => out.extend_from_slice(&n.to_be_bytes()),
        Val::I64(n) => out.extend_from_slice(&n.to_be_bytes()),
        Val::Double(x) => out.extend_from_slice(&x.to_bits().to_be_bytes()),
        Val::Bin(b) => {
            out.extend_from_slice(&len32(b.len())?);
            out.extend_from_slice(b);
        }
        Val::Struct(f) => put_struct(out, f)?,
        Val::Uuid(u) => out.extend_from_slice(u),
        Val::List(elem, l) => {
            list_head(out, *elem, l.len())?;
            for x in l {
                if x.ty() != *elem {
                    return Err("a Thrift list of mixed types".into());
                }
                put_val(out, x)?;
            }
        }
        Val::Map(k, t, pairs) => {
            out.push(*k);
            out.push(*t);
            out.extend_from_slice(&len32(pairs.len())?);
            for (a, b) in pairs {
                if a.ty() != *k || b.ty() != *t {
                    return Err("a Thrift map of mixed types".into());
                }
                put_val(out, a)?;
                put_val(out, b)?;
            }
        }
        Val::Bools(l) => {
            list_head(out, ty::BOOL, l.len())?;
            out.extend(l.iter().map(|b| u8::from(*b)));
        }
        Val::I8s(l) => {
            list_head(out, ty::I8, l.len())?;
            out.extend(l.iter().map(|n| n.to_be_bytes()[0]));
        }
        Val::I16s(l) => {
            list_head(out, ty::I16, l.len())?;
            l.iter().for_each(|n| out.extend_from_slice(&n.to_be_bytes()));
        }
        Val::I32s(l) => {
            list_head(out, ty::I32, l.len())?;
            l.iter().for_each(|n| out.extend_from_slice(&n.to_be_bytes()));
        }
        Val::I64s(l) => {
            list_head(out, ty::I64, l.len())?;
            l.iter().for_each(|n| out.extend_from_slice(&n.to_be_bytes()));
        }
        Val::Doubles(l) => {
            list_head(out, ty::DOUBLE, l.len())?;
            l.iter()
                .for_each(|x| out.extend_from_slice(&x.to_bits().to_be_bytes()));
        }
        Val::Bins(l) => {
            list_head(out, ty::STRING, l.len())?;
            for b in l {
                out.extend_from_slice(&len32(b.len())?);
                out.extend_from_slice(b);
            }
        }
    }
    Ok(())
}

fn put_struct(out: &mut Vec<u8>, f: &Fields) -> Result<(), String> {
    for (id, v) in &f.0 {
        out.push(v.ty());
        out.extend_from_slice(&id.to_be_bytes());
        put_val(out, v)?;
    }
    out.push(ty::STOP);
    Ok(())
}

/// A message: the strict header (version 1), the method `name`, the message `kind`, the
/// sequence id, then `body` as a struct.
pub fn message(name: &str, kind: u8, seq: i32, body: &Fields) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&[0x80, 0x01, 0x00, kind & 0x07]);
    out.extend_from_slice(&len32(name.len())?);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    put_struct(&mut out, body)?;
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Decoding

/// A decoded message.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub name: String,
    pub kind: u8,
    pub seq: i32,
    pub body: Fields,
}

struct Dec<'a, R: Read> {
    r: &'a mut R,
    left: usize,
}

impl<R: Read> Dec<'_, R> {
    fn charge(&mut self, n: usize) -> Result<(), String> {
        self.left = self
            .left
            .checked_sub(n)
            .ok_or("a Thrift reply larger than the size allowed")?;
        Ok(())
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.charge(N)?;
        let mut b = [0u8; N];
        self.r.read_exact(&mut b).map_err(io)?;
        Ok(b)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes::<1>()?[0])
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(i16::from_be_bytes(self.bytes()?))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_be_bytes(self.bytes()?))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(i64::from_be_bytes(self.bytes()?))
    }

    fn size(&mut self) -> Result<usize, String> {
        usize::try_from(self.i32()?).map_err(|_| "a negative Thrift size".to_string())
    }

    /// `n` bytes, grown as they arrive (a hostile length allocates no more than what came).
    fn take(&mut self, n: usize) -> Result<Vec<u8>, String> {
        self.charge(n)?;
        let mut v = Vec::with_capacity(n.min(64 << 10));
        let got = (&mut *self.r).take(n as u64).read_to_end(&mut v).map_err(io)?;
        if got != n {
            return Err("the server's answer ended early".into());
        }
        Ok(v)
    }

    fn bin(&mut self) -> Result<Vec<u8>, String> {
        let n = self.size()?;
        self.charge(NODE_COST)?;
        self.take(n)
    }

    fn val(&mut self, t: u8, depth: usize) -> Result<Val, String> {
        if depth > MAX_DEPTH {
            return Err("Thrift values nested too deeply".into());
        }
        Ok(match t {
            ty::BOOL => Val::Bool(self.u8()? != 0),
            ty::I8 => Val::I8(i8::from_be_bytes(self.bytes()?)),
            ty::DOUBLE => Val::Double(f64::from_bits(u64::from_be_bytes(self.bytes()?))),
            ty::I16 => Val::I16(self.i16()?),
            ty::I32 => Val::I32(self.i32()?),
            ty::I64 => Val::I64(self.i64()?),
            ty::STRING => Val::Bin(self.bin()?),
            ty::UUID => Val::Uuid(self.bytes()?),
            ty::STRUCT => Val::Struct(self.strct(depth + 1)?),
            ty::LIST | ty::SET => self.list(depth + 1)?,
            ty::MAP => {
                let k = self.u8()?;
                let v = self.u8()?;
                let n = self.size()?;
                let mut pairs = Vec::with_capacity(n.min(self.left / 2 + 1).min(1 << 16));
                for _ in 0..n {
                    self.charge(NODE_COST)?;
                    let a = self.val(k, depth + 1)?;
                    let b = self.val(v, depth + 1)?;
                    pairs.push((a, b));
                }
                Val::Map(k, v, pairs)
            }
            t => return Err(format!("unknown Thrift type {t}")),
        })
    }

    fn list(&mut self, depth: usize) -> Result<Val, String> {
        let elem = self.u8()?;
        let n = self.size()?;
        // every element takes at least one byte: never reserve more than what is left
        let cap = n.min(self.left).min(1 << 20);
        macro_rules! packed {
            ($variant:ident, $read:expr) => {{
                let mut v = Vec::with_capacity(cap);
                for _ in 0..n {
                    v.push($read(self)?);
                }
                Val::$variant(v)
            }};
        }
        Ok(match elem {
            ty::BOOL => packed!(Bools, |d: &mut Self| d.u8().map(|b| b != 0)),
            ty::I8 => packed!(I8s, |d: &mut Self| d.bytes::<1>().map(i8::from_be_bytes)),
            ty::I16 => packed!(I16s, |d: &mut Self| d.i16()),
            ty::I32 => packed!(I32s, |d: &mut Self| d.i32()),
            ty::I64 => packed!(I64s, |d: &mut Self| d.i64()),
            ty::DOUBLE => packed!(Doubles, |d: &mut Self| d
                .bytes::<8>()
                .map(|b| f64::from_bits(u64::from_be_bytes(b)))),
            ty::STRING => packed!(Bins, |d: &mut Self| d.bin()),
            _ => {
                let mut v = Vec::with_capacity(cap.min(1 << 12));
                for _ in 0..n {
                    self.charge(NODE_COST)?;
                    v.push(self.val(elem, depth)?);
                }
                Val::List(elem, v)
            }
        })
    }

    fn strct(&mut self, depth: usize) -> Result<Fields, String> {
        if depth > MAX_DEPTH {
            return Err("Thrift values nested too deeply".into());
        }
        self.charge(NODE_COST)?;
        let mut f = Vec::new();
        loop {
            let t = self.u8()?;
            if t == ty::STOP {
                return Ok(Fields(f));
            }
            let id = self.i16()?;
            self.charge(NODE_COST)?;
            let v = self.val(t, depth)?;
            f.push((id, v));
        }
    }
}

fn io(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::UnexpectedEof => "the server's answer ended early".into(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
            "the server did not answer in time".into()
        }
        _ => format!("connection failed: {e}"),
    }
}

/// Reads one message from `r`, at most `max` bytes (with [`NODE_COST`]s): the strict header or
/// the old one, then the body struct.
pub fn read_message<R: Read>(r: &mut R, max: usize) -> Result<Message, String> {
    let mut d = Dec { r, left: max };
    let first = d.i32()?;
    let (name, kind, seq) = if first < 0 {
        // strict: version 1 in the high 16 bits (top bit set), the type in the low byte
        if (first as u32) & 0xFFFF_0000 != 0x8001_0000 {
            return Err(format!("a Thrift message of unknown version {first:#010x}"));
        }
        let kind = (first & 0xFF) as u8;
        let n = d.size()?;
        if n > MAX_NAME {
            return Err("a Thrift method name too long".into());
        }
        let name = d.take(n)?;
        (name, kind, d.i32()?)
    } else {
        let n = usize::try_from(first).map_err(|_| "a negative Thrift size".to_string())?;
        if n > MAX_NAME {
            return Err("a Thrift method name too long".into());
        }
        let name = d.take(n)?;
        let kind = d.u8()?;
        (name, kind, d.i32()?)
    };
    let body = d.strct(0)?;
    Ok(Message {
        name: String::from_utf8_lossy(&name).into_owned(),
        kind,
        seq,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip_and_stay_within_their_budget() {
        let body = Fields::new().with(
            1,
            Val::Struct(
                Fields::new()
                    .with(1, Val::I32(-7))
                    .with(2, Val::text("é"))
                    .with(3, Val::I64s(vec![1, -2, i64::MAX]))
                    .with(4, Val::Bools(vec![true, false]))
                    .with(5, Val::Bins(vec![b"a".to_vec(), Vec::new()]))
                    .with(6, Val::Doubles(vec![0.5]))
                    .with(
                        7,
                        Val::Map(ty::STRING, ty::STRING, vec![(Val::text("k"), Val::text("v"))]),
                    )
                    .with(8, Val::List(ty::STRUCT, vec![Val::Struct(Fields::new())]))
                    .with(9, Val::I16s(vec![3]))
                    .with(10, Val::I8s(vec![-1]))
                    .with(11, Val::I32s(vec![]))
                    .with(12, Val::Bool(true))
                    .with(13, Val::Double(-1.25))
                    .with(14, Val::I16(9))
                    .with(15, Val::I8(4)),
            ),
        );
        let bytes = message("ExecuteStatement", kind::CALL, 42, &body).unwrap();
        assert_eq!(&bytes[..4], &[0x80, 0x01, 0x00, 0x01]);
        let m = read_message(&mut bytes.as_slice(), 1 << 20).unwrap();
        assert_eq!(
            (m.name.as_str(), m.kind, m.seq),
            ("ExecuteStatement", kind::CALL, 42)
        );
        assert_eq!(m.body, body);
        let inner = m.body.strct(1).unwrap();
        assert_eq!(inner.i32(1), Some(-7));
        assert_eq!(inner.text(2).as_deref(), Some("é"));
        assert_eq!(inner.structs(8).map(|l| l.len()), Some(1));
        assert_eq!(inner.structs(11).map(|l| l.len()), Some(0));
        // the same message with a budget smaller than it is refused, never read past
        assert!(read_message(&mut bytes.as_slice(), bytes.len()).is_err());
        assert!(read_message(&mut &bytes[..bytes.len() - 1], 1 << 20).is_err());
        // the old header: name length, name, type, sequence id
        let mut old = vec![0, 0, 0, 1, b'x', kind::REPLY, 0, 0, 0, 5];
        old.push(ty::STOP);
        let m = read_message(&mut old.as_slice(), 64).unwrap();
        assert_eq!((m.name.as_str(), m.kind, m.seq), ("x", kind::REPLY, 5));
    }

    #[test]
    fn hostile_sizes_and_depths_are_refused() {
        // a list claiming 2^31 - 1 strings in a few bytes
        let mut b = vec![0x80, 0x01, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 1];
        b.extend_from_slice(&[ty::LIST, 0, 1, ty::STRING, 0x7F, 0xFF, 0xFF, 0xFF]);
        assert!(read_message(&mut b.as_slice(), 1 << 30).is_err());
        // structs nested past the limit
        let mut deep = vec![0x80, 0x01, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 1];
        for _ in 0..200 {
            deep.extend_from_slice(&[ty::STRUCT, 0, 1]);
        }
        assert!(read_message(&mut deep.as_slice(), 1 << 20).is_err());
        // a negative length and an unknown version
        let neg = [0x80, 0x01, 0x00, 0x02, 0xFF, 0xFF, 0xFF, 0xFF];
        assert!(read_message(&mut neg.as_slice(), 64).is_err());
        let v2 = [0x80, 0x02, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(read_message(&mut v2.as_slice(), 64).is_err());
    }
}

//! Binary readers of G108 (2026-11-30): the `BinaryFormat.*` combinators, plus
//! `Binary.Compress` and `Lines.ToBinary`. A binary format is a function that reads a value from
//! the start of a binary value; the combinators build readers of lists, records, length-limited
//! parts, choices and transformed values from the number, text and binary readers. The behaviour
//! is the one the public Power Query M reference pages describe, written in our words in
//! `docs/formats/data-sources.md` ("Added in G108"); none was compared with Desktop.

use std::rc::Rc;

use super::misc::{binary, decode, text_to_binary};
use super::{Builtin, arg, b, conv_err, count, func, items, native, opt_number, record, text};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, values_equal, whole};
use crate::m::value::{Func, Native, Num, Res, Value, err, expr_err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("BinaryFormat.Byte", 1, 1, read_byte),
    b("BinaryFormat.SignedInteger16", 1, 1, read_i16),
    b("BinaryFormat.SignedInteger32", 1, 1, read_i32),
    b("BinaryFormat.SignedInteger64", 1, 1, read_i64),
    b("BinaryFormat.UnsignedInteger16", 1, 1, read_u16),
    b("BinaryFormat.UnsignedInteger32", 1, 1, read_u32),
    b("BinaryFormat.UnsignedInteger64", 1, 1, read_u64),
    b("BinaryFormat.Single", 1, 1, read_single),
    b("BinaryFormat.Double", 1, 1, read_double),
    b("BinaryFormat.Decimal", 1, 1, read_decimal),
    b("BinaryFormat.Group", 2, 4, make_group),
    b("BinaryFormat.Null", 1, 1, read_null),
    b("BinaryFormat.7BitEncodedSignedInteger", 1, 1, read_7bit_signed),
    b(
        "BinaryFormat.7BitEncodedUnsignedInteger",
        1,
        1,
        read_7bit_unsigned,
    ),
    b("BinaryFormat.Binary", 0, 1, make_binary),
    b("BinaryFormat.Text", 1, 2, make_text),
    b("BinaryFormat.List", 1, 2, make_list),
    b("BinaryFormat.Record", 1, 1, make_record),
    b("BinaryFormat.Choice", 2, 4, make_choice),
    b("BinaryFormat.Length", 2, 2, make_length),
    b("BinaryFormat.Transform", 2, 2, make_transform),
    b("BinaryFormat.ByteOrder", 2, 2, make_byte_order),
    b("Binary.Compress", 2, 2, compress),
    b("Lines.ToBinary", 1, 4, lines_to_binary),
];

/// How deep formats may nest, and how deep reading may go (a choice can pick a format that
/// chooses again).
const MAX_DEPTH: usize = 200;

/// The readers of single values.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Prim {
    Byte,
    I16,
    I32,
    I64,
    U16,
    U32,
    U64,
    Single,
    Double,
    Decimal,
    Null,
    Seven { signed: bool },
}

/// A length or count: fixed, or read from the data by a format.
#[derive(Debug)]
pub(crate) enum Len {
    Fixed(usize),
    Read(Rc<Fmt>),
}

/// Where a list ends.
#[derive(Debug)]
pub(crate) enum End {
    /// At the end of the data.
    Rest,
    /// After a number of items.
    Count(Len),
    /// After the first item the condition is false for (that item kept).
    While(Value),
}

#[derive(Debug)]
pub(crate) enum Node {
    Prim(Prim),
    Binary(Option<Len>),
    Text(Len, Option<f64>),
    List(Rc<Fmt>, End),
    Record(Vec<(Rc<str>, Field)>),
    /// A format, the function that picks the next one, and the one that combines the two values.
    Choice(Rc<Fmt>, Value, Option<Value>),
    Length(Rc<Fmt>, Len),
    Transform(Rc<Fmt>, Value),
    /// Little-endian (true) or big-endian (false) numbers inside.
    Order(Rc<Fmt>, bool),
    Group(Group),
}

/// A field of `BinaryFormat.Record`.
#[derive(Debug)]
pub(crate) enum Field {
    Read(Rc<Fmt>),
    /// A value that is not a format: it is the field's value, and reads nothing.
    Echo(Value),
}

/// `BinaryFormat.Group`: items each introduced by a key.
#[derive(Debug)]
pub(crate) struct Group {
    key: Rc<Fmt>,
    items: Vec<GroupItem>,
    /// The format for the value after an unexpected key, from the key; `None`: an error.
    extra: Option<Value>,
    /// The key that ends the group.
    last: Option<Value>,
}

#[derive(Debug)]
pub(crate) struct GroupItem {
    key: Value,
    fmt: Rc<Fmt>,
    occurrence: Occurrence,
    default: Value,
    transform: Option<Value>,
}

/// `BinaryOccurrence.Optional` (0), `Required` (1), `Repeating` (2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Occurrence {
    Optional,
    Required,
    Repeating,
}

/// A binary format: what it reads, and how deeply it nests.
#[derive(Debug)]
pub(crate) struct Fmt {
    node: Node,
    depth: usize,
}

fn prim_of(name: &str) -> Option<Prim> {
    Some(match name {
        "BinaryFormat.Byte" => Prim::Byte,
        "BinaryFormat.SignedInteger16" => Prim::I16,
        "BinaryFormat.SignedInteger32" => Prim::I32,
        "BinaryFormat.SignedInteger64" => Prim::I64,
        "BinaryFormat.UnsignedInteger16" => Prim::U16,
        "BinaryFormat.UnsignedInteger32" => Prim::U32,
        "BinaryFormat.UnsignedInteger64" => Prim::U64,
        "BinaryFormat.Single" => Prim::Single,
        "BinaryFormat.Double" => Prim::Double,
        "BinaryFormat.Decimal" => Prim::Decimal,
        "BinaryFormat.Null" => Prim::Null,
        "BinaryFormat.7BitEncodedSignedInteger" => Prim::Seven { signed: true },
        "BinaryFormat.7BitEncodedUnsignedInteger" => Prim::Seven { signed: false },
        _ => return None,
    })
}

/// The binary format a function value is, if it is one.
fn as_fmt(v: &Value) -> Option<Rc<Fmt>> {
    let Value::Function(f) = v else { return None };
    match &**f {
        Func::Builtin(b) => prim_of(b.name).map(|p| {
            Rc::new(Fmt {
                node: Node::Prim(p),
                depth: 1,
            })
        }),
        Func::Native(Native::BinaryFormat(f)) => Some(f.clone()),
        _ => None,
    }
}

fn fmt_arg(v: &Value) -> Res<Rc<Fmt>> {
    match as_fmt(v) {
        Some(f) => Ok(f),
        None if matches!(v, Value::Function(_)) => expr_err("The function is not a binary format."),
        None => conv_err(v, "Function"),
    }
}

fn len_arg(v: &Value) -> Res<Len> {
    match v {
        Value::Number(_) => Ok(Len::Fixed(count(v)?)),
        _ => Ok(Len::Read(fmt_arg(v)?)),
    }
}

fn len_depth(l: &Len) -> usize {
    match l {
        Len::Fixed(_) => 0,
        Len::Read(f) => f.depth,
    }
}

/// A new format over its parts, refused when it nests too deeply.
fn build(node: Node, inner: usize) -> Res<Value> {
    let depth = inner.saturating_add(1);
    if depth > MAX_DEPTH {
        return expr_err(format!("Binary formats cannot nest more than {MAX_DEPTH} deep."));
    }
    Ok(native(Native::BinaryFormat(Rc::new(Fmt { node, depth }))))
}

fn make_binary(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let len = match arg(a, 0) {
        Value::Null => None,
        v => Some(len_arg(v)?),
    };
    let d = len.as_ref().map_or(0, len_depth);
    build(Node::Binary(len), d)
}

fn make_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let len = len_arg(arg(a, 0))?;
    let d = len_depth(&len);
    build(Node::Text(len, opt_number(arg(a, 1))?), d)
}

fn make_list(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let item = fmt_arg(arg(a, 0))?;
    let end = match arg(a, 1) {
        Value::Null => End::Rest,
        v @ Value::Number(_) => End::Count(Len::Fixed(count(v)?)),
        v => match as_fmt(v) {
            Some(f) => End::Count(Len::Read(f)),
            None => End::While(func(v)?.clone()),
        },
    };
    let d = match &end {
        End::Count(l) => len_depth(l),
        _ => 0,
    };
    build(Node::List(item.clone(), end), d.max(item.depth))
}

fn make_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let r = record(arg(a, 0))?.clone();
    let mut fields = Vec::with_capacity(r.names.len());
    let mut d = 0;
    for (n, v) in r.names.iter().zip(r.values.iter()) {
        let v = v.clone().check()?;
        let f = match as_fmt(&v) {
            Some(f) => {
                d = d.max(f.depth);
                Field::Read(f)
            }
            None => Field::Echo(v),
        };
        fields.push((n.clone(), f));
    }
    build(Node::Record(fields), d)
}

fn make_choice(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = fmt_arg(arg(a, 0))?;
    let choose = func(arg(a, 1))?.clone();
    let combine = match arg(a, 3) {
        Value::Null => None,
        g => Some(func(g)?.clone()),
    };
    let d = f.depth;
    build(Node::Choice(f, choose, combine), d)
}

fn make_length(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = fmt_arg(arg(a, 0))?;
    let len = len_arg(arg(a, 1))?;
    let d = f.depth.max(len_depth(&len));
    build(Node::Length(f, len), d)
}

fn make_transform(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = fmt_arg(arg(a, 0))?;
    let g = func(arg(a, 1))?.clone();
    let d = f.depth;
    build(Node::Transform(f, g), d)
}

/// `BinaryFormat.Group(keyFormat, items, extra, lastKey)`: each item a list `{key, format,
/// occurrence, default, transform}` (the last two optional).
fn make_group(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let key = fmt_arg(arg(a, 0))?;
    let mut d = key.depth;
    let mut group = Vec::new();
    for item in items(arg(a, 1))? {
        let parts = items(&item)?;
        if !(3..=5).contains(&parts.len()) {
            return expr_err("Each item of a binary group is a list of 3 to 5 values.");
        }
        let get = |i: usize| parts.get(i).cloned().unwrap_or(Value::Null);
        let fmt = fmt_arg(&get(1))?;
        d = d.max(fmt.depth);
        let occurrence = match opt_number(&get(2))? {
            Some(0.0) => Occurrence::Optional,
            Some(1.0) => Occurrence::Required,
            Some(2.0) => Occurrence::Repeating,
            _ => return expr_err("The occurrence must be a BinaryOccurrence value."),
        };
        let transform = match get(4) {
            Value::Null => None,
            v => Some(func(&v)?.clone()),
        };
        group.push(GroupItem {
            key: get(0),
            fmt,
            occurrence,
            default: get(3),
            transform,
        });
    }
    let extra = match arg(a, 2) {
        Value::Null => None,
        v => Some(func(v)?.clone()),
    };
    let last = match arg(a, 3) {
        Value::Null => None,
        v => Some(v.clone()),
    };
    build(
        Node::Group(Group {
            key,
            items: group,
            extra,
            last,
        }),
        d,
    )
}

/// `ByteOrder.LittleEndian` is 0, `ByteOrder.BigEndian` 1 (the default of every format).
fn make_byte_order(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let f = fmt_arg(arg(a, 0))?;
    let little = match opt_number(arg(a, 1))? {
        Some(0.0) => true,
        Some(1.0) => false,
        _ => return expr_err("The byte order must be ByteOrder.LittleEndian or ByteOrder.BigEndian."),
    };
    let d = f.depth;
    build(Node::Order(f, little), d)
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

struct Cur {
    data: Rc<Vec<u8>>,
    pos: usize,
    end: usize,
    little: bool,
    depth: usize,
}

fn ended<T>() -> Res<T> {
    err(
        "DataFormat.Error",
        "The binary data ended before the value was read.",
    )
}

impl Cur {
    fn take(&mut self, n: usize) -> Res<&[u8]> {
        let stop = match self.pos.checked_add(n) {
            Some(s) if s <= self.end => s,
            _ => return ended(),
        };
        let start = self.pos;
        self.pos = stop;
        match self.data.get(start..stop) {
            Some(b) => Ok(b),
            None => ended(),
        }
    }

    /// `N` bytes as a big-endian array (reversed when the order is little-endian).
    fn bytes<const N: usize>(&mut self) -> Res<[u8; N]> {
        let little = self.little;
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        if little {
            out.reverse();
        }
        Ok(out)
    }
}

/// Reads with a format from the start of a binary value (a format called as a function).
pub(crate) fn call(interp: &mut Interp, fmt: &Rc<Fmt>, args: &[Value]) -> Res<Value> {
    if args.len() != 1 {
        return expr_err(format!(
            "{} arguments were passed to a function which expects 1.",
            args.len()
        ));
    }
    let data = binary(&arg(args, 0).clone().check()?)?;
    let end = data.len();
    let mut cur = Cur {
        data,
        pos: 0,
        end,
        little: false,
        depth: 0,
    };
    read(interp, fmt, &mut cur)
}

fn run_prim(interp: &mut Interp, p: Prim, a: &[Value]) -> Res<Value> {
    let f = Rc::new(Fmt {
        node: Node::Prim(p),
        depth: 1,
    });
    call(interp, &f, a)
}

macro_rules! prim_readers {
    ($($name:ident => $p:expr),* $(,)?) => {
        $(fn $name(interp: &mut Interp, a: &[Value]) -> Res<Value> {
            run_prim(interp, $p, a)
        })*
    };
}

prim_readers! {
    read_byte => Prim::Byte,
    read_i16 => Prim::I16,
    read_i32 => Prim::I32,
    read_i64 => Prim::I64,
    read_u16 => Prim::U16,
    read_u32 => Prim::U32,
    read_u64 => Prim::U64,
    read_single => Prim::Single,
    read_double => Prim::Double,
    read_decimal => Prim::Decimal,
    read_null => Prim::Null,
    read_7bit_signed => Prim::Seven { signed: true },
    read_7bit_unsigned => Prim::Seven { signed: false },
}

fn int(i: i128) -> Value {
    Value::Number(Num::int(i))
}

fn read_prim(cur: &mut Cur, p: Prim) -> Res<Value> {
    Ok(match p {
        Prim::Byte => int(i128::from(cur.bytes::<1>()?[0])),
        Prim::I16 => int(i128::from(i16::from_be_bytes(cur.bytes()?))),
        Prim::I32 => int(i128::from(i32::from_be_bytes(cur.bytes()?))),
        Prim::I64 => int(i128::from(i64::from_be_bytes(cur.bytes()?))),
        Prim::U16 => int(i128::from(u16::from_be_bytes(cur.bytes()?))),
        Prim::U32 => int(i128::from(u32::from_be_bytes(cur.bytes()?))),
        Prim::U64 => int(i128::from(u64::from_be_bytes(cur.bytes()?))),
        Prim::Single => Value::num(f64::from(f32::from_be_bytes(cur.bytes()?))),
        Prim::Double => Value::num(f64::from_be_bytes(cur.bytes()?)),
        Prim::Decimal => read_dotnet_decimal(cur)?,
        Prim::Null => Value::Null,
        Prim::Seven { signed } => {
            // seven bits a byte, lowest first; a set high bit means another byte follows
            let mut v: u64 = 0;
            let mut shift = 0u32;
            loop {
                let [byte] = cur.bytes::<1>()?;
                if shift >= 64 {
                    return err("DataFormat.Error", "The 7-bit encoded integer is too long.");
                }
                v |= u64::from(byte & 0x7F) << shift;
                shift += 7;
                if byte & 0x80 == 0 {
                    break;
                }
            }
            if signed {
                int(i128::from(v as i64))
            } else {
                int(i128::from(v))
            }
        }
    })
}

/// A .NET decimal as it is stored in 16 bytes: the 96-bit mantissa as three 32-bit parts, lowest
/// first, then a 32-bit word holding the scale (bits 16 to 23) and the sign (bit 31), every part
/// little-endian whatever the format's byte order. Other bits set, or a scale above 28, is a
/// `DataFormat.Error`.
fn read_dotnet_decimal(cur: &mut Cur) -> Res<Value> {
    let b = cur.take(16)?;
    let word = |i: usize| -> u32 {
        let mut w = [0u8; 4];
        if let Some(s) = b.get(i * 4..i * 4 + 4) {
            w.copy_from_slice(s);
        }
        u32::from_le_bytes(w)
    };
    let mant = u128::from(word(0)) | (u128::from(word(1)) << 32) | (u128::from(word(2)) << 64);
    let flags = word(3);
    let scale = (flags >> 16) & 0xFF;
    let bad = flags & 0x7F00_FFFF != 0;
    match Dec::from_parts(mant, scale, flags & 0x8000_0000 != 0) {
        Some(d) if !bad => Ok(Value::Number(Num::classify(d, || None))),
        _ => err("DataFormat.Error", "The bytes are not a valid decimal value."),
    }
}

fn read_len(interp: &mut Interp, l: &Len, cur: &mut Cur) -> Res<usize> {
    match l {
        Len::Fixed(n) => Ok(*n),
        Len::Read(f) => {
            let v = read(interp, f, cur)?;
            match &v {
                Value::Number(n) => match whole(n.f()) {
                    Some(i) if i >= 0 => Ok(usize::try_from(i).unwrap_or(usize::MAX)),
                    _ => expr_err(format!(
                        "The length {} must be a non-negative whole number.",
                        n.f()
                    )),
                },
                other => conv_err(other, "Number"),
            }
        }
    }
}

fn read(interp: &mut Interp, fmt: &Fmt, cur: &mut Cur) -> Res<Value> {
    cur.depth += 1;
    if cur.depth > MAX_DEPTH {
        return fatal(crate::Error::LimitExceeded(format!(
            "binary formats read more than {MAX_DEPTH} levels deep"
        )));
    }
    let r = read_inner(interp, fmt, cur);
    cur.depth = cur.depth.saturating_sub(1);
    r
}

fn read_inner(interp: &mut Interp, fmt: &Fmt, cur: &mut Cur) -> Res<Value> {
    interp.tick(1)?;
    match &fmt.node {
        Node::Prim(p) => read_prim(cur, *p),
        Node::Binary(len) => {
            let n = match len {
                Some(l) => read_len(interp, l, cur)?,
                None => cur.end.saturating_sub(cur.pos),
            };
            interp.tick((n / 64) as u64)?;
            Ok(Value::bytes(cur.take(n)?.to_vec()))
        }
        Node::Text(len, encoding) => {
            let n = read_len(interp, len, cur)?;
            interp.check_text(n)?;
            let s = decode(cur.take(n)?, *encoding)?;
            Ok(Value::text(s))
        }
        Node::List(item, end) => {
            let mut out = Vec::new();
            match end {
                End::Rest => {
                    while cur.pos < cur.end {
                        let before = cur.pos;
                        out.push(read(interp, item, cur)?);
                        interp.check_rows(out.len())?;
                        if cur.pos == before {
                            // an item that reads no byte would repeat forever
                            break;
                        }
                    }
                }
                End::Count(l) => {
                    let n = read_len(interp, l, cur)?;
                    interp.check_rows(n)?;
                    for _ in 0..n {
                        out.push(read(interp, item, cur)?);
                    }
                }
                End::While(cond) => {
                    while cur.pos < cur.end {
                        let v = read(interp, item, cur)?;
                        let go = interp.call(cond, vec![v.clone()])?;
                        out.push(v);
                        interp.check_rows(out.len())?;
                        match go {
                            Value::Logical(true) => {}
                            Value::Logical(false) => break,
                            other => return conv_err(&other, "Logical"),
                        }
                    }
                }
            }
            Ok(Value::list(out))
        }
        Node::Record(fields) => {
            let mut out = Vec::with_capacity(fields.len());
            for (n, f) in fields {
                let v = match f {
                    Field::Read(f) => read(interp, f, cur)?,
                    Field::Echo(v) => v.clone(),
                };
                out.push((n.clone(), v));
            }
            Ok(Value::Record(Rc::new(crate::m::value::Record::new(out))))
        }
        Node::Choice(f, choose, combine) => {
            let v = read(interp, f, cur)?;
            let chosen = interp.call(choose, vec![v.clone()])?;
            let g = fmt_arg(&chosen)?;
            let second = read(interp, &g, cur)?;
            match combine {
                Some(c) => interp.call(c, vec![v, second]),
                None => Ok(second),
            }
        }
        Node::Length(f, len) => {
            let n = read_len(interp, len, cur)?;
            let stop = match cur.pos.checked_add(n) {
                Some(s) if s <= cur.end => s,
                _ => return ended(),
            };
            let outer = cur.end;
            cur.end = stop;
            let r = read(interp, f, cur);
            cur.end = outer;
            cur.pos = stop;
            r
        }
        Node::Transform(f, g) => {
            let v = read(interp, f, cur)?;
            interp.call(g, vec![v])
        }
        Node::Order(f, little) => {
            let outer = cur.little;
            cur.little = *little;
            let r = read(interp, f, cur);
            cur.little = outer;
            r
        }
        Node::Group(g) => read_group(interp, g, cur),
    }
}

/// Reads keys and their items to the end of the data (or to the last key): an item read twice
/// that does not repeat, or a key the group does not list, has its value read with the format
/// `extra` gives for the key and dropped (without `extra`, an error). Then one value per item,
/// in the group's order: a repeating item the list of its values, a missing one its default
/// (`{}` for a repeating item, null otherwise), a missing required item an error; an item's
/// transform applies only to values that were read.
fn read_group(interp: &mut Interp, g: &Group, cur: &mut Cur) -> Res<Value> {
    let mut found: Vec<Vec<Value>> = g.items.iter().map(|_| Vec::new()).collect();
    while cur.pos < cur.end {
        let before = cur.pos;
        let key = read(interp, &g.key, cur)?;
        if let Some(last) = &g.last
            && values_equal(&key, last)
        {
            break;
        }
        let slot = g
            .items
            .iter()
            .position(|it| values_equal(&it.key, &key))
            .filter(|&i| {
                g.items
                    .get(i)
                    .is_some_and(|it| it.occurrence == Occurrence::Repeating)
                    || found.get(i).is_some_and(Vec::is_empty)
            });
        match slot {
            Some(i) => {
                let Some(it) = g.items.get(i) else { break };
                let v = read(interp, &it.fmt, cur)?;
                if let Some(vals) = found.get_mut(i) {
                    vals.push(v);
                    interp.check_rows(vals.len())?;
                }
            }
            None => {
                let Some(extra) = &g.extra else {
                    return err(
                        "DataFormat.Error",
                        "The binary group holds a key it does not expect.",
                    );
                };
                let f = fmt_arg(&interp.call(extra, vec![key])?)?;
                read(interp, &f, cur)?;
            }
        }
        if cur.pos == before {
            // a key and value that read no byte would repeat forever
            break;
        }
    }
    let mut out = Vec::with_capacity(g.items.len());
    for (it, vals) in g.items.iter().zip(found) {
        if vals.is_empty() {
            out.push(match it.occurrence {
                Occurrence::Required => {
                    return err(
                        "DataFormat.Error",
                        "A required item of the binary group is missing.",
                    );
                }
                Occurrence::Repeating if it.default.is_null() => Value::list(Vec::new()),
                _ => it.default.clone(),
            });
            continue;
        }
        let v = match it.occurrence {
            Occurrence::Repeating => Value::list(vals),
            _ => vals.into_iter().next().unwrap_or(Value::Null),
        };
        out.push(match &it.transform {
            Some(f) => interp.call(f, vec![v])?,
            None => v,
        });
    }
    Ok(Value::list(out))
}

// ---------------------------------------------------------------------------------------------
// Binary.Compress, Lines.ToBinary
// ---------------------------------------------------------------------------------------------

/// CRC-32 (the polynomial gzip uses), bit by bit.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// `Binary.Compress(binary, Compression.Deflate | Compression.GZip)`: our own deflate encoder,
/// so the bytes need not be those another engine writes; `Binary.Decompress` reads them back.
fn compress(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let data = match arg(a, 0) {
        Value::Null => return Ok(Value::Null),
        v => binary(v)?,
    };
    let kind = opt_number(arg(a, 1))?;
    if kind == Some(-1.0) {
        return Ok(arg(a, 0).clone());
    }
    let kind = kind.unwrap_or(f64::NAN);
    if kind != 0.0 && kind != 1.0 {
        return unsupported("a `Binary.Compress` compression other than Deflate or GZip");
    }
    interp.tick((data.len() / 16) as u64)?;
    let body = miniz_oxide::deflate::compress_to_vec(&data, 6);
    if kind == 1.0 {
        return Ok(Value::bytes(body));
    }
    // GZip (RFC 1952): a minimal header, the deflate body, CRC-32 and the size modulo 2^32
    let mut out = Vec::with_capacity(body.len() + 18);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff]);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&data).to_le_bytes());
    out.extend_from_slice(&((data.len() & 0xFFFF_FFFF) as u32).to_le_bytes());
    Ok(Value::bytes(out))
}

/// `Lines.ToBinary(lines, separator, encoding, includeByteOrderMark)`: each line followed by the
/// separator (CR LF by default), encoded (UTF-8 by default), with the encoding's byte order
/// mark first when asked.
fn lines_to_binary(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let sep = match arg(a, 1) {
        Value::Null => "\r\n",
        v => text(v)?,
    };
    let mut s = String::new();
    for l in items(arg(a, 0))? {
        s.push_str(text(&l)?);
        s.push_str(sep);
        interp.check_text(s.len())?;
    }
    let encoded = text_to_binary(interp, &[Value::text(s), arg(a, 2).clone()])?;
    if !matches!(arg(a, 3), Value::Logical(true)) {
        return Ok(encoded);
    }
    let bom: &[u8] = match opt_number(arg(a, 2))?.map(|c| c as i64) {
        None | Some(65001) => &[0xEF, 0xBB, 0xBF],
        Some(1200) => &[0xFF, 0xFE],
        Some(1201) => &[0xFE, 0xFF],
        Some(_) => &[],
    };
    let mut out = bom.to_vec();
    out.extend_from_slice(&binary(&encoded)?);
    Ok(Value::bytes(out))
}

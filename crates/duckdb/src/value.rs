//! Column types as the catalog declares them, the physical layout each one is stored in, and
//! the cell values the reader returns (docs/formats/duckdb.md, *Types*).
//!
//! Role: parse duckdb type value

use crate::serial::Node;
use crate::{Result, corrupt, unsupported};

/// A column's type as the catalog declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Boolean,
    TinyInt,
    SmallInt,
    Integer,
    BigInt,
    HugeInt,
    UTinyInt,
    USmallInt,
    UInteger,
    UBigInt,
    UHugeInt,
    Float,
    Double,
    /// DECIMAL(width, scale).
    Decimal {
        width: u8,
        scale: u8,
    },
    Varchar,
    Blob,
    Date,
    /// TIME, microseconds since midnight.
    Time,
    /// TIME_NS, nanoseconds since midnight.
    TimeNs,
    /// TIME WITH TIME ZONE: microseconds since midnight and an offset from UTC.
    TimeTz,
    /// TIMESTAMP (and TIMESTAMP_S, TIMESTAMP_MS, read as microseconds).
    Timestamp,
    /// TIMESTAMP WITH TIME ZONE, microseconds since 1970 in UTC.
    TimestampTz,
    /// TIMESTAMP_NS, nanoseconds since 1970.
    TimestampNs,
    /// TIMESTAMPTZ_NS (DuckDB 2.0), nanoseconds since 1970 in UTC.
    TimestampTzNs,
    /// INTERVAL: months, days and microseconds.
    Interval,
    Uuid,
    /// BIT, a string of bits.
    Bit,
    /// A GEOMETRY, read as its well-known text.
    Geometry,
    /// BIGNUM, an integer of any size.
    BigNum,
    /// ENUM, with its values in dictionary order.
    Enum(Vec<String>),
    /// LIST of a type (`T[]`).
    List(Box<Type>),
    /// ARRAY of a type with a fixed size (`T[size]`).
    Array(Box<Type>, u32),
    /// STRUCT: its fields' names and types.
    Struct(Vec<(String, Type)>),
    /// MAP of a key type to a value type.
    Map(Box<Type>, Box<Type>),
    /// UNION: its members' names and types.
    Union(Vec<(String, Type)>),
    /// VARIANT: each row's value has a type of its own, lists and objects (read as STRUCTs) among them.
    Variant,
    /// A type this reader does not decode, with its DuckDB name.
    Unsupported(String),
}

impl Type {
    /// The type's SQL name, as DuckDB spells it.
    pub fn name(&self) -> String {
        match self {
            Type::Boolean => "BOOLEAN".into(),
            Type::TinyInt => "TINYINT".into(),
            Type::SmallInt => "SMALLINT".into(),
            Type::Integer => "INTEGER".into(),
            Type::BigInt => "BIGINT".into(),
            Type::HugeInt => "HUGEINT".into(),
            Type::UTinyInt => "UTINYINT".into(),
            Type::USmallInt => "USMALLINT".into(),
            Type::UInteger => "UINTEGER".into(),
            Type::UBigInt => "UBIGINT".into(),
            Type::UHugeInt => "UHUGEINT".into(),
            Type::Float => "FLOAT".into(),
            Type::Double => "DOUBLE".into(),
            Type::Decimal { width, scale } => format!("DECIMAL({width},{scale})"),
            Type::Varchar => "VARCHAR".into(),
            Type::Blob => "BLOB".into(),
            Type::Date => "DATE".into(),
            Type::Time => "TIME".into(),
            Type::TimeNs => "TIME_NS".into(),
            Type::TimeTz => "TIME WITH TIME ZONE".into(),
            Type::Timestamp => "TIMESTAMP".into(),
            Type::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
            Type::TimestampNs => "TIMESTAMP_NS".into(),
            Type::TimestampTzNs => "TIMESTAMPTZ_NS".into(),
            Type::Interval => "INTERVAL".into(),
            Type::Uuid => "UUID".into(),
            Type::Bit => "BIT".into(),
            Type::Geometry => "GEOMETRY".into(),
            Type::BigNum => "BIGNUM".into(),
            Type::Enum(values) => {
                let quoted: Vec<String> = values
                    .iter()
                    .map(|v| format!("'{}'", v.replace('\'', "''")))
                    .collect();
                format!("ENUM({})", quoted.join(", "))
            }
            Type::List(child) => format!("{}[]", child.name()),
            Type::Array(child, size) => format!("{}[{size}]", child.name()),
            Type::Struct(fields) => format!("STRUCT({})", fields_name(fields)),
            Type::Map(key, value) => format!("MAP({}, {})", key.name(), value.name()),
            Type::Union(members) => format!("UNION({})", fields_name(members)),
            Type::Variant => "VARIANT".into(),
            Type::Unsupported(name) => name.clone(),
        }
    }

    /// Whether the reader decodes this type, nested types with every type inside them.
    pub fn is_supported(&self) -> bool {
        match self {
            Type::Unsupported(_) => false,
            Type::List(child) | Type::Array(child, _) => child.is_supported(),
            Type::Map(key, value) => key.is_supported() && value.is_supported(),
            Type::Struct(fields) | Type::Union(fields) => fields.iter().all(|(_, t)| t.is_supported()),
            _ => true,
        }
    }
}

fn fields_name(fields: &[(String, Type)]) -> String {
    let parts: Vec<String> = fields.iter().map(|(n, t)| format!("{n} {}", t.name())).collect();
    parts.join(", ")
}

/// A cell.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    /// TINYINT to BIGINT.
    Int(i64),
    /// UTINYINT to UBIGINT.
    UInt(u64),
    Int128(i128),
    UInt128(u128),
    Float(f32),
    Double(f64),
    /// A DECIMAL: `value / 10^scale`.
    Decimal {
        value: i128,
        scale: u8,
    },
    Text(String),
    Blob(Vec<u8>),
    /// Days since 1970-01-01 (DuckDB writes ±infinity as `i32::MAX` and `-i32::MAX`).
    Date(i32),
    /// Microseconds since midnight.
    Time(i64),
    /// Nanoseconds since midnight.
    TimeNs(i64),
    /// A TIME WITH TIME ZONE: microseconds since midnight, as written, and the offset from UTC
    /// in seconds (east positive, at most 15:59:59 either way).
    TimeTz {
        micros: i64,
        offset: i32,
    },
    /// Microseconds since 1970-01-01 00:00:00 (±infinity as `i64::MAX` and `-i64::MAX`).
    Timestamp(i64),
    /// Microseconds since 1970-01-01 00:00:00 UTC.
    TimestampTz(i64),
    /// Nanoseconds since 1970-01-01 00:00:00 (±infinity as `i64::MAX` and `-i64::MAX`).
    TimestampNs(i64),
    /// Nanoseconds since 1970-01-01 00:00:00 UTC (±infinity as `i64::MAX` and `-i64::MAX`).
    TimestampTzNs(i64),
    /// An INTERVAL: DuckDB keeps months, days and microseconds apart.
    Interval {
        months: i32,
        days: i32,
        micros: i64,
    },
    /// A UUID, its 128 bits in the order they are written (`0x0011…ff` for
    /// `00112233-…-ff`).
    Uuid(u128),
    /// A BIT string, its bits as `0` and `1` in order, as DuckDB prints it.
    Bit(String),
    /// A BIGNUM: its sign and its magnitude's bytes, most significant first.
    BigNum {
        negative: bool,
        magnitude: Vec<u8>,
    },
    /// A LIST or an ARRAY.
    List(Vec<Value>),
    /// A STRUCT: its fields' names and values.
    Struct(Vec<(String, Value)>),
    /// A MAP: its entries' keys and values, in order.
    Map(Vec<(Value, Value)>),
}

/// How values of a type are laid out in storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phys {
    Bool,
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
    F32,
    F64,
    Varchar,
    Interval,
    List,
    Struct,
    Array,
    /// GEOMETRY: strings of bytes or columns of coordinates (`geometry.rs`).
    Geometry,
    /// VARIANT: a store of values and columns of some of them (`variant.rs`).
    Variant,
    /// A layout this reader cannot even skip.
    Other,
}

impl Phys {
    /// The bytes one value takes in a fixed-size segment.
    pub(crate) fn size(self) -> Option<usize> {
        Some(match self {
            Phys::Bool | Phys::I8 | Phys::U8 => 1,
            Phys::I16 | Phys::U16 => 2,
            Phys::I32 | Phys::U32 | Phys::F32 => 4,
            Phys::I64 | Phys::U64 | Phys::F64 => 8,
            Phys::I128 | Phys::U128 | Phys::Interval => 16,
            _ => return None,
        })
    }

    /// The integers a DECIMAL of `width` digits is stored as.
    pub(crate) fn of_decimal(width: u8) -> Phys {
        match width {
            0..=4 => Phys::I16,
            5..=9 => Phys::I32,
            10..=18 => Phys::I64,
            _ => Phys::I128,
        }
    }

    /// Integers, whose statistics and constants are written as varints.
    pub(crate) fn is_numeric(self) -> bool {
        !matches!(
            self,
            Phys::Varchar
                | Phys::Interval
                | Phys::List
                | Phys::Struct
                | Phys::Array
                | Phys::Geometry
                | Phys::Variant
                | Phys::Other
        )
    }
}

/// A column type with what reading it needs.
#[derive(Debug, Clone)]
pub(crate) struct Ty {
    pub(crate) ty: Type,
    pub(crate) phys: Phys,
    /// A LIST's, MAP's or ARRAY's element type, or a STRUCT's or UNION's field types (a UNION's
    /// first field is its tag).
    pub(crate) children: Vec<Ty>,
    /// For timestamps: the factor to microseconds.
    pub(crate) scale_to_us: i64,
}

fn unsupported_name(id: u64) -> String {
    match id {
        100 => "STRUCT",
        101 => "LIST",
        102 => "MAP",
        105 => "AGGREGATE_STATE",
        107 => "UNION",
        108 => "ARRAY",
        _ => return format!("type id {id}"),
    }
    .into()
}

const MAX_TYPE_DEPTH: u32 = 64;

/// The type a LogicalType node names.
pub(crate) fn ty_of(node: &Node) -> Ty {
    ty_at(node, 0)
}

fn ty_at(node: &Node, depth: u32) -> Ty {
    let id = node.fu(100);
    let extra = node.field(101).filter(|e| !e.is_null());
    let deeper = |t: &Node| -> Ty {
        if depth > MAX_TYPE_DEPTH {
            Ty {
                ty: Type::Unsupported("a type nested too deeply".into()),
                phys: Phys::Other,
                children: Vec::new(),
                scale_to_us: 1,
            }
        } else {
            ty_at(t, depth + 1)
        }
    };
    // a LIST's, MAP's or ARRAY's element type
    let element = || extra.and_then(|e| e.field(200)).map(deeper);
    // a STRUCT's or UNION's fields: {0 name, 1 type}
    let fields = || -> Vec<(String, Ty)> {
        extra
            .map(|e| e.fl(200))
            .unwrap_or(&[])
            .iter()
            .filter_map(|pair| Some((pair.fs(0), deeper(pair.field(1)?))))
            .collect()
    };
    let plain = |ty: Type, phys: Phys| Ty {
        ty,
        phys,
        children: Vec::new(),
        scale_to_us: 1,
    };
    let other = |phys: Phys, children: Vec<Ty>| Ty {
        ty: Type::Unsupported(unsupported_name(id)),
        phys,
        children,
        scale_to_us: 1,
    };
    match id {
        10 => plain(Type::Boolean, Phys::Bool),
        11 => plain(Type::TinyInt, Phys::I8),
        12 => plain(Type::SmallInt, Phys::I16),
        13 => plain(Type::Integer, Phys::I32),
        14 => plain(Type::BigInt, Phys::I64),
        15 => plain(Type::Date, Phys::I32),
        16 => plain(Type::Time, Phys::I64),
        17 => Ty {
            scale_to_us: 1_000_000,
            ..plain(Type::Timestamp, Phys::I64)
        },
        18 => Ty {
            scale_to_us: 1_000,
            ..plain(Type::Timestamp, Phys::I64)
        },
        19 => plain(Type::Timestamp, Phys::I64),
        21 => {
            let width = extra.map(|e| e.fu(200)).unwrap_or(18);
            let scale = extra.map(|e| e.fu(201)).unwrap_or(3);
            match (u8::try_from(width), u8::try_from(scale)) {
                (Ok(width), Ok(scale)) if width <= 38 && scale <= width => {
                    plain(Type::Decimal { width, scale }, Phys::of_decimal(width))
                }
                _ => other(Phys::Other, Vec::new()),
            }
        }
        22 => plain(Type::Float, Phys::F32),
        23 => plain(Type::Double, Phys::F64),
        24 | 25 => plain(Type::Varchar, Phys::Varchar),
        // GEOMETRY before storage version 1.5's: a BLOB by that name
        26 if extra.is_some_and(|e| e.fs(101) == "GEOMETRY") => plain(Type::Geometry, Phys::Geometry),
        26 => plain(Type::Blob, Phys::Varchar),
        28 => plain(Type::UTinyInt, Phys::U8),
        29 => plain(Type::USmallInt, Phys::U16),
        30 => plain(Type::UInteger, Phys::U32),
        31 => plain(Type::UBigInt, Phys::U64),
        32 => plain(Type::TimestampTz, Phys::I64),
        49 => plain(Type::UHugeInt, Phys::U128),
        50 => plain(Type::HugeInt, Phys::I128),
        20 => Ty {
            ty: Type::TimestampNs,
            ..plain(Type::Timestamp, Phys::I64)
        },
        33 => plain(Type::TimestampTzNs, Phys::I64),
        27 => plain(Type::Interval, Phys::Interval),
        54 => plain(Type::Uuid, Phys::I128),
        104 => {
            let values: Vec<String> = extra
                .map(|e| e.fl(201))
                .unwrap_or(&[])
                .iter()
                .filter_map(Node::str)
                .collect();
            // the index's width follows the dictionary's size (`EnumTypeInfo::DictType`)
            let phys = if values.len() <= 255 {
                Phys::U8
            } else if values.len() <= 65_535 {
                Phys::U16
            } else {
                Phys::U32
            };
            plain(Type::Enum(values), phys)
        }
        101 => match element() {
            Some(child) => Ty {
                children: vec![child.clone()],
                ..plain(Type::List(Box::new(child.ty)), Phys::List)
            },
            None => other(Phys::List, Vec::new()),
        },
        108 => match element() {
            Some(child) => {
                let size = extra.map(|e| e.fu(201)).unwrap_or(0);
                match u32::try_from(size) {
                    Ok(size) if size > 0 => Ty {
                        children: vec![child.clone()],
                        ..plain(Type::Array(Box::new(child.ty), size), Phys::Array)
                    },
                    _ => other(Phys::Array, vec![child]),
                }
            }
            None => other(Phys::Array, Vec::new()),
        },
        // a MAP is a LIST of STRUCT(key, value)
        102 => match element() {
            Some(entry) => match entry.children.as_slice() {
                [key, value] if entry.phys == Phys::Struct => Ty {
                    ty: Type::Map(Box::new(key.ty.clone()), Box::new(value.ty.clone())),
                    phys: Phys::List,
                    children: vec![entry.clone()],
                    scale_to_us: 1,
                },
                _ => other(Phys::List, vec![entry]),
            },
            None => other(Phys::List, Vec::new()),
        },
        100 => {
            let fields = fields();
            let ty = Type::Struct(fields.iter().map(|(n, t)| (n.clone(), t.ty.clone())).collect());
            Ty {
                children: fields.into_iter().map(|(_, t)| t).collect(),
                ..plain(ty, Phys::Struct)
            }
        }
        // a UNION is a STRUCT whose first field is the tag, then one field per member
        107 => {
            let fields = fields();
            match fields.split_first() {
                Some(((_, tag), members)) if tag.phys == Phys::U8 && !members.is_empty() => {
                    let ty = Type::Union(members.iter().map(|(n, t)| (n.clone(), t.ty.clone())).collect());
                    Ty {
                        children: fields.into_iter().map(|(_, t)| t).collect(),
                        ..plain(ty, Phys::Struct)
                    }
                }
                _ => other(Phys::Struct, fields.into_iter().map(|(_, t)| t).collect()),
            }
        }
        34 => plain(Type::TimeTz, Phys::U64),
        35 => plain(Type::TimeNs, Phys::I64),
        36 => plain(Type::Bit, Phys::Varchar),
        39 => plain(Type::BigNum, Phys::Varchar),
        60 => plain(Type::Geometry, Phys::Geometry),
        109 => plain(Type::Variant, Phys::Variant),
        _ => other(Phys::Other, Vec::new()),
    }
}

/// A value stored as a string (VARCHAR, BLOB, BIT, BIGNUM) from its bytes. A BIT string's text
/// takes eight times its bytes, which `text_left` (the bytes of text a column may still decode
/// to) pays for.
pub(crate) fn string_cell(ty: &Type, s: Vec<u8>, what: &str, text_left: &mut usize) -> Result<Value> {
    Ok(match ty {
        Type::Blob => Value::Blob(s),
        Type::Bit => {
            let bits = bit_text(&s).ok_or_else(|| corrupt(format!("a BIT string of {what}")))?;
            *text_left = text_left.checked_sub(bits.len()).ok_or_else(|| {
                unsupported(format!(
                    "{what} holds more text in one row group than BIcraft reads at once"
                ))
            })?;
            Value::Bit(bits)
        }
        Type::BigNum => {
            let (negative, magnitude) =
                bignum_parts(&s).ok_or_else(|| corrupt(format!("a BIGNUM of {what}")))?;
            Value::BigNum { negative, magnitude }
        }
        _ => Value::Text(
            String::from_utf8(s).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        ),
    })
}

/// A BIT string's bits (`bit.cpp`): a first byte counts the padding bits (fewer than 8) at the
/// top of the next byte, then the bits, most significant first.
fn bit_text(s: &[u8]) -> Option<String> {
    let (&padding, bytes) = s.split_first()?;
    if padding >= 8 || (bytes.is_empty() && padding != 0) {
        return None;
    }
    let mut out = String::with_capacity(bytes.len().saturating_mul(8));
    for (i, b) in bytes.iter().enumerate() {
        let from = if i == 0 { padding } else { 0 };
        for bit in from..8 {
            out.push(if b & (0x80 >> bit) != 0 { '1' } else { '0' });
        }
    }
    Some(out)
}

/// A BIGNUM's sign and magnitude (`bignum.cpp`): a three-byte header holding the magnitude's
/// length with its top bit set, then the magnitude, most significant byte first; a negative
/// number has the header and the magnitude bitwise inverted.
fn bignum_parts(s: &[u8]) -> Option<(bool, Vec<u8>)> {
    let (header, data) = s.split_first_chunk::<3>()?;
    let negative = header[0] & 0x80 == 0;
    let mut h = u32::from_be_bytes([0, header[0], header[1], header[2]]);
    if negative {
        h = !h & 0x00FF_FFFF;
    }
    let len = usize::try_from(h & 0x007F_FFFF).ok()?;
    if data.is_empty() || len != data.len() {
        return None;
    }
    let magnitude = if negative {
        data.iter().map(|b| !b).collect()
    } else {
        data.to_vec()
    };
    Some((negative, magnitude))
}

/// The longest BIGNUM magnitude, in bytes, [`bignum_decimal`] writes out: 2,467 digits, far past
/// any number M holds.
pub const MAX_DECIMAL_BIGNUM_BYTES: usize = 1024;

/// A BIGNUM in decimal as DuckDB prints it (`-` before a negative one), or `None` past
/// [`MAX_DECIMAL_BIGNUM_BYTES`] significant bytes.
pub fn bignum_decimal(negative: bool, magnitude: &[u8]) -> Option<String> {
    const BASE: u64 = 1_000_000_000;
    let start = magnitude.iter().position(|&b| b != 0).unwrap_or(magnitude.len());
    let significant = magnitude.get(start..).unwrap_or_default();
    if significant.len() > MAX_DECIMAL_BIGNUM_BYTES {
        return None;
    }
    // base-10^9 digits, least significant first
    let mut digits: Vec<u64> = Vec::new();
    for &b in significant {
        let mut carry = u64::from(b);
        for d in digits.iter_mut() {
            let t = *d * 256 + carry;
            *d = t % BASE;
            carry = t / BASE;
        }
        while carry > 0 {
            digits.push(carry % BASE);
            carry /= BASE;
        }
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    let mut it = digits.iter().rev();
    out.push_str(&it.next().copied().unwrap_or(0).to_string());
    for d in it {
        out.push_str(&format!("{d:09}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_bit_strings_and_bignums_are_refused() {
        assert_eq!(
            bit_text(&[3, 0b0001_0110, 0xff]).as_deref(),
            Some("1011011111111")
        );
        // padding of 8 bits or more, padding without bits, no padding byte
        for bad in [&[8, 0][..], &[1], &[]] {
            assert_eq!(bit_text(bad), None, "{bad:?}");
        }
        // 2^8 + 1 and its negative, then a length that disagrees with the bytes, no magnitude
        assert_eq!(bignum_parts(&[0x80, 0, 2, 1, 1]), Some((false, vec![1, 1])));
        assert_eq!(
            bignum_parts(&[0x7f, 0xff, 0xfd, 0xfe, 0xfe]),
            Some((true, vec![1, 1]))
        );
        for bad in [&[0x80, 0, 3, 1, 1][..], &[0x80, 0, 0], &[0x80, 0]] {
            assert_eq!(bignum_parts(bad), None, "{bad:?}");
        }
        assert_eq!(bignum_decimal(true, &[0, 1, 1]).as_deref(), Some("-257"));
        assert_eq!(bignum_decimal(false, &[0]).as_deref(), Some("0"));
        assert_eq!(bignum_decimal(false, &[1; MAX_DECIMAL_BIGNUM_BYTES + 1]), None);
    }
}

//! Column types as the catalog declares them, the physical layout each one is stored in, and
//! the cell values the reader returns (docs/formats/duckdb.md, *Types*).
//!
//! Role: parse duckdb type value

use crate::serial::Node;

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
    /// TIMESTAMP (and TIMESTAMP_S, TIMESTAMP_MS, read as microseconds).
    Timestamp,
    /// TIMESTAMP WITH TIME ZONE, microseconds since 1970 in UTC.
    TimestampTz,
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
            Type::Timestamp => "TIMESTAMP".into(),
            Type::TimestampTz => "TIMESTAMP WITH TIME ZONE".into(),
            Type::Unsupported(name) => name.clone(),
        }
    }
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
    /// Microseconds since 1970-01-01 00:00:00 (±infinity as `i64::MAX` and `-i64::MAX`).
    Timestamp(i64),
    /// Microseconds since 1970-01-01 00:00:00 UTC.
    TimestampTz(i64),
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
    /// A layout this reader cannot even skip (geometry and variant statistics).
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

    /// Integers, whose statistics and constants are written as varints.
    pub(crate) fn is_numeric(self) -> bool {
        !matches!(
            self,
            Phys::Varchar | Phys::Interval | Phys::List | Phys::Struct | Phys::Array | Phys::Other
        )
    }
}

/// A column type with what reading it needs.
#[derive(Debug, Clone)]
pub(crate) struct Ty {
    pub(crate) ty: Type,
    pub(crate) phys: Phys,
    pub(crate) children: Vec<Ty>,
    /// For timestamps: the factor to microseconds.
    pub(crate) scale_to_us: i64,
}

fn unsupported_name(id: u64) -> String {
    match id {
        20 => "TIMESTAMP_NS",
        27 => "INTERVAL",
        34 => "TIME WITH TIME ZONE",
        35 => "TIME_NS",
        36 => "BIT",
        39 => "BIGNUM",
        54 => "UUID",
        60 => "GEOMETRY",
        100 => "STRUCT",
        101 => "LIST",
        102 => "MAP",
        104 => "ENUM",
        105 => "AGGREGATE_STATE",
        107 => "UNION",
        108 => "ARRAY",
        109 => "VARIANT",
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
    let child = |field: u16| -> Vec<Ty> {
        if depth > MAX_TYPE_DEPTH {
            return Vec::new();
        }
        extra
            .and_then(|e| e.field(field))
            .map(|t| vec![ty_at(t, depth + 1)])
            .unwrap_or_default()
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
            let phys = match width {
                0..=4 => Phys::I16,
                5..=9 => Phys::I32,
                10..=18 => Phys::I64,
                _ => Phys::I128,
            };
            match (u8::try_from(width), u8::try_from(scale)) {
                (Ok(width), Ok(scale)) if width <= 38 && scale <= width => {
                    plain(Type::Decimal { width, scale }, phys)
                }
                _ => other(Phys::Other, Vec::new()),
            }
        }
        22 => plain(Type::Float, Phys::F32),
        23 => plain(Type::Double, Phys::F64),
        24 | 25 => plain(Type::Varchar, Phys::Varchar),
        26 => plain(Type::Blob, Phys::Varchar),
        28 => plain(Type::UTinyInt, Phys::U8),
        29 => plain(Type::USmallInt, Phys::U16),
        30 => plain(Type::UInteger, Phys::U32),
        31 => plain(Type::UBigInt, Phys::U64),
        32 => plain(Type::TimestampTz, Phys::I64),
        49 => plain(Type::UHugeInt, Phys::U128),
        50 => plain(Type::HugeInt, Phys::I128),
        // stored like their physical types, but not read yet
        20 | 35 => other(Phys::I64, Vec::new()),
        34 => other(Phys::U64, Vec::new()),
        27 => other(Phys::Interval, Vec::new()),
        36 | 39 => other(Phys::Varchar, Vec::new()),
        54 => other(Phys::I128, Vec::new()),
        104 => {
            let count = extra.map(|e| e.fu(200)).unwrap_or(0);
            let phys = if count <= 255 {
                Phys::U8
            } else if count <= 65_535 {
                Phys::U16
            } else {
                Phys::U32
            };
            other(phys, Vec::new())
        }
        101 | 102 => other(Phys::List, child(200)),
        108 => other(Phys::Array, child(200)),
        100 | 107 => {
            let children = if depth > MAX_TYPE_DEPTH {
                Vec::new()
            } else {
                extra
                    .map(|e| e.fl(200))
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|pair| pair.field(1))
                    .map(|t| ty_at(t, depth + 1))
                    .collect()
            };
            other(Phys::Struct, children)
        }
        _ => other(Phys::Other, Vec::new()),
    }
}

//! DuckDB's binary serialization, read field by field: 16-bit field ids, LEB128 varints,
//! length-prefixed strings, nullable pointers, lists and maps, objects closed by 0xFFFF
//! (docs/formats/duckdb.md, *Serialization*). The format names no types, so each class's fields
//! are listed here; a field or subclass that is not listed stops the read with its name.
//!
//! Role: parse duckdb

use crate::block::MetaReader;
use crate::{Result, corrupt, unsupported};

/// A value read from a serialized stream.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Node {
    U(u64),
    I(i64),
    S(Vec<u8>),
    B(bool),
    F(f64),
    Hi(i128),
    Obj(Vec<(u16, Node)>),
    List(Vec<Node>),
    Null,
}

impl Node {
    pub(crate) fn field(&self, id: u16) -> Option<&Node> {
        match self {
            Node::Obj(fields) => fields.iter().find(|(f, _)| *f == id).map(|(_, n)| n),
            _ => None,
        }
    }

    /// The node itself, or what a present nullable pointer holds.
    pub(crate) fn u(&self) -> Option<u64> {
        match self {
            Node::U(v) => Some(*v),
            Node::I(v) => u64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub(crate) fn i(&self) -> Option<i64> {
        match self {
            Node::I(v) => Some(*v),
            Node::U(v) => i64::try_from(*v).ok(),
            _ => None,
        }
    }

    pub(crate) fn str(&self) -> Option<String> {
        match self {
            Node::S(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    pub(crate) fn bool(&self) -> Option<bool> {
        match self {
            Node::B(b) => Some(*b),
            _ => None,
        }
    }

    pub(crate) fn list(&self) -> &[Node] {
        match self {
            Node::List(items) => items,
            _ => &[],
        }
    }

    pub(crate) fn is_null(&self) -> bool {
        matches!(self, Node::Null)
    }

    /// A field's unsigned value, 0 when the field was left out (DuckDB omits default values).
    pub(crate) fn fu(&self, id: u16) -> u64 {
        self.field(id).and_then(Node::u).unwrap_or(0)
    }

    pub(crate) fn fs(&self, id: u16) -> String {
        self.field(id).and_then(Node::str).unwrap_or_default()
    }

    pub(crate) fn fb(&self, id: u16) -> bool {
        self.field(id).and_then(Node::bool).unwrap_or(false)
    }

    pub(crate) fn fl(&self, id: u16) -> &[Node] {
        self.field(id).map(Node::list).unwrap_or(&[])
    }

    /// The schema and name of an object: storage version 69 writes them as one path in field
    /// `path` (`qualified_name.cpp`: the catalog, the schema with the schemas it lies in, the
    /// name), earlier ones as two fields.
    pub(crate) fn qualified(&self, path: u16, schema: u16, name: u16) -> (String, String) {
        match self.field(path).map(|p| p.fl(100)) {
            Some(path) if !path.is_empty() => path_names(path),
            _ => (self.fs(schema), self.fs(name)),
        }
    }
}

/// The schema and the name a qualified name's path holds, from its end: the name, then the
/// schemas down to the one that holds it, joined by dots (DuckDB 2.0 nests schemas), the first
/// part being the catalog (written empty when the statement named none).
pub(crate) fn path_names(path: &[Node]) -> (String, String) {
    let parts: Vec<String> = path.iter().filter_map(Node::str).collect();
    match parts.as_slice() {
        [] => Default::default(),
        [name] => (String::new(), name.clone()),
        [schema, name] => (schema.clone(), name.clone()),
        [_, schemas @ .., name] => (schemas.join("."), name.clone()),
    }
}

/// How a field is written.
#[derive(Clone, Copy, Debug)]
pub(crate) enum K {
    /// An unsigned varint (also enums and booleans written as numbers).
    U,
    /// A signed varint.
    I,
    /// A string or blob: a varint length, then the bytes.
    S,
    /// A boolean byte.
    B,
    /// A raw little-endian double.
    F64,
    /// A Value object: its type, its null flag and its value written by its physical type.
    Val,
    /// An object of a class.
    O(C),
    /// A nullable pointer: a presence byte, then the value.
    P(&'static K),
    /// A list: a varint count, then the items.
    L(&'static K),
    /// A map: a list of objects {0 key, 1 value}.
    M(&'static K, &'static K),
    /// A pair: an object {0 first, 1 second}.
    Pair(&'static K, &'static K),
}

/// The classes the catalog writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum C {
    Catalog,
    Entry,
    MetaBlockPointer,
    BlockPointer,
    IndexStorageInfo,
    FixedSizeAllocatorInfo,
    CreateInfo,
    ColumnList,
    ColumnDefinition,
    DependencyList,
    Dependency,
    CatalogEntryInfo,
    LogicalType,
    ExtraTypeInfo,
    ExtensionTypeInfo,
    TypeModifier,
    Constraint,
    Expr,
    CaseCheck,
    OrderBy,
    QualifiedName,
    Path,
    Literal,
    DependencyFlags,
    FunctionArgument,
    OnConflict,
    UpdateSet,
    Modifier,
    Select,
    QueryNode,
    CteMap,
    CteInfo,
    Sample,
    TableRef,
    AtClause,
    PivotColumn,
    PivotEntry,
    Macro,
    Interval,
    Children,
    RowGroup,
    Distinct,
    Hll,
    TableSample,
    Reservoir,
    SampleChunk,
    AlterInfo,
}

const S: K = K::S;
const U: K = K::U;
const I: K = K::I;
const B: K = K::B;
const VAL: K = K::Val;
const LT: K = K::O(C::LogicalType);
const PE: K = K::P(&K::O(C::Expr));
const LS: K = K::L(&K::S);
const LU: K = K::L(&K::U);
const LP: K = K::L(&PE);
const LLT: K = K::L(&LT);
const PSEL: K = K::P(&K::O(C::Select));
const PQN: K = K::P(&K::O(C::QueryNode));
const PREF: K = K::P(&K::O(C::TableRef));
const PATH: K = K::O(C::Path);
const PSAMPLE: K = K::P(&K::O(C::Sample));
const ORDERS: K = K::L(&K::O(C::OrderBy));
const MSS: K = K::M(&K::S, &K::S);
const MSV: K = K::M(&K::S, &K::Val);

type Fields = &'static [(u16, K)];
/// A polymorphic class's subclass fields, by the value of its kind field.
type Subclass = fn(u64) -> Option<Fields>;
/// A subclass's own subclass fields, by the values of both kind fields.
type SubSubclass = fn(u64, u64) -> Option<Fields>;

struct Class {
    name: &'static str,
    fields: Fields,
    /// The field that names the subclass, and the subclass's own fields by that value.
    poly: Option<(u16, Subclass)>,
    /// A field of the subclass that names a further subclass, whose fields depend on both
    /// values.
    then: Option<(u16, SubSubclass)>,
}

const fn plain(name: &'static str, fields: Fields) -> Class {
    Class {
        name,
        fields,
        poly: None,
        then: None,
    }
}

fn class(c: C) -> Class {
    match c {
        C::Catalog => plain("catalog", &[(100, K::L(&K::O(C::Entry)))]),
        C::Entry => Class {
            name: "catalog entry",
            fields: &[(99, U), (100, K::P(&K::O(C::CreateInfo)))],
            poly: Some((99, entry_kind)),
            then: None,
        },
        C::MetaBlockPointer => plain("metadata pointer", &[(100, U), (101, U)]),
        C::BlockPointer => plain("block pointer", &[(100, I), (101, U)]),
        C::IndexStorageInfo => plain(
            "index storage",
            &[
                (100, S),
                (101, U),
                (102, K::L(&K::O(C::FixedSizeAllocatorInfo))),
                (103, MSV),
            ],
        ),
        C::FixedSizeAllocatorInfo => plain(
            "index allocator",
            &[
                (100, U),
                (101, LU),
                (102, K::L(&K::O(C::BlockPointer))),
                (103, LU),
                (104, LU),
                (105, LU),
            ],
        ),
        C::CreateInfo => Class {
            name: "catalog entry",
            fields: &[
                (100, U),
                (101, S),
                (102, S),
                (103, B),
                (104, B),
                (105, U),
                (106, S),
                (107, VAL),
                (108, MSS),
                (109, K::O(C::DependencyList)),
                (110, S),
                (111, PATH),
            ],
            poly: Some((100, create_kind)),
            then: None,
        },
        C::ColumnList => plain("column list", &[(100, K::L(&K::O(C::ColumnDefinition)))]),
        C::ColumnDefinition => plain(
            "column",
            &[
                (100, S),
                (101, LT),
                (102, PE),
                (103, U),
                (104, U),
                (105, VAL),
                (106, MSS),
            ],
        ),
        C::DependencyList => plain("dependency list", &[(100, K::L(&K::O(C::Dependency)))]),
        C::Dependency => plain(
            "dependency",
            &[
                (100, K::O(C::CatalogEntryInfo)),
                (101, S),
                (102, K::O(C::DependencyFlags)),
            ],
        ),
        C::DependencyFlags => plain("dependency flags", &[(100, U)]),
        C::CatalogEntryInfo => plain(
            "catalog entry name",
            &[(100, U), (101, S), (102, S), (103, LS), (104, S)],
        ),
        C::LogicalType => plain("type", &[(100, U), (101, K::P(&K::O(C::ExtraTypeInfo)))]),
        C::ExtraTypeInfo => Class {
            name: "type details",
            fields: &[
                (100, U),
                (101, S),
                (102, K::L(&VAL)),
                (103, K::P(&K::O(C::ExtensionTypeInfo))),
            ],
            poly: Some((100, extra_type_kind)),
            then: None,
        },
        C::ExtensionTypeInfo => plain(
            "extension type",
            &[(100, K::L(&K::O(C::TypeModifier))), (101, MSV)],
        ),
        C::TypeModifier => plain("type modifier", &[(100, VAL), (101, S)]),
        C::Constraint => Class {
            name: "constraint",
            fields: &[(100, U)],
            poly: Some((100, constraint_kind)),
            then: None,
        },
        C::Expr => Class {
            name: "expression",
            fields: &[(100, U), (101, U), (102, S), (103, U), (104, U)],
            poly: Some((100, expr_kind)),
            then: None,
        },
        C::CaseCheck => plain("CASE branch", &[(100, PE), (101, PE)]),
        C::OrderBy => plain("ORDER BY item", &[(100, U), (101, U), (102, PE)]),
        C::QualifiedName => plain("column name", &[(100, S), (101, S), (102, S), (103, S)]),
        C::Path => plain("qualified name", &[(100, LS)]),
        C::Literal => plain("literal", &[(100, U), (101, S)]),
        C::FunctionArgument => plain("function argument", &[(100, S), (101, PE)]),
        C::OnConflict => plain(
            "ON CONFLICT clause",
            &[(100, U), (101, LS), (102, K::P(&K::O(C::UpdateSet))), (103, PE)],
        ),
        C::UpdateSet => plain("UPDATE's SET clause", &[(100, PE), (101, LS), (102, LP)]),
        C::Modifier => Class {
            name: "query modifier",
            fields: &[(100, U)],
            poly: Some((100, modifier_kind)),
            then: None,
        },
        C::Select => plain("SELECT statement", &[(100, PQN), (101, K::M(&K::S, &K::U))]),
        C::QueryNode => Class {
            name: "query",
            fields: &[
                (100, U),
                (101, K::L(&K::P(&K::O(C::Modifier)))),
                (102, K::O(C::CteMap)),
            ],
            poly: Some((100, query_kind)),
            then: None,
        },
        C::CteMap => plain("WITH clause", &[(100, K::M(&K::S, &K::P(&K::O(C::CteInfo))))]),
        C::CteInfo => plain(
            "WITH item",
            &[(100, LS), (101, PSEL), (102, U), (103, LP), (104, LP), (105, PQN)],
        ),
        C::Sample => plain(
            "sample",
            &[(100, VAL), (101, B), (102, U), (103, I), (104, B), (105, K::F64)],
        ),
        C::TableRef => Class {
            name: "FROM item",
            fields: &[(100, U), (101, S), (102, PSAMPLE), (103, U), (104, U)],
            poly: Some((100, table_ref_kind)),
            then: None,
        },
        C::AtClause => plain("AT clause", &[(1, S), (2, PE)]),
        C::PivotColumn => plain(
            "PIVOT column",
            &[(100, LP), (101, LS), (102, K::L(&K::O(C::PivotEntry))), (103, S)],
        ),
        C::PivotEntry => plain("PIVOT value", &[(100, K::L(&VAL)), (101, PE), (102, S)]),
        C::Macro => Class {
            name: "macro",
            fields: &[(100, U), (101, LP), (102, K::M(&K::S, &PE)), (103, LLT)],
            poly: Some((100, macro_kind)),
            then: None,
        },
        C::AlterInfo => Class {
            name: "ALTER statement",
            fields: &[
                (100, U),
                (200, U),
                (201, S),
                (202, S),
                (203, S),
                (204, U),
                (205, B),
                (206, PATH),
            ],
            poly: Some((200, alter_kind)),
            then: Some((300, alter_sub_kind)),
        },
        C::Interval => plain("interval", &[(1, I), (2, I), (3, I)]),
        C::Children => plain("nested value", &[(100, K::L(&K::Val))]),
        C::RowGroup => plain(
            "row group",
            &[
                (100, U),
                (101, U),
                (102, K::L(&K::O(C::MetaBlockPointer))),
                (103, K::L(&K::O(C::MetaBlockPointer))),
                (104, B),
                (105, LU),
                (106, B),
                (107, LU),
            ],
        ),
        C::Distinct => plain(
            "distinct count",
            &[(100, U), (101, U), (102, K::P(&K::O(C::Hll)))],
        ),
        C::Hll => plain("distinct count sketch", &[(100, U), (101, S)]),
        C::TableSample => plain(
            "table sample",
            &[
                (100, K::P(&K::O(C::Reservoir))),
                (101, U),
                (102, B),
                (200, U),
                (201, K::P(&K::O(C::SampleChunk))),
            ],
        ),
        C::Reservoir => plain(
            "table sample state",
            &[
                (100, U),
                (101, K::F64),
                (102, U),
                (103, U),
                (104, U),
                (105, K::L(&K::Pair(&K::F64, &K::U))),
            ],
        ),
        // The sampled rows themselves: not decoded yet, so any field is refused by name.
        C::SampleChunk => plain("table sample's rows", &[]),
    }
}

/// ALTER statements (`AlterInfo`, field 200: DuckDB's AlterType) whose second kind (field 300)
/// BIcraft reads: tables (1) and views (2).
fn alter_kind(kind: u64) -> Option<Fields> {
    match kind {
        1 | 2 => Some(&[(300, U)]),
        _ => None,
    }
}

/// The fields of an ALTER TABLE (`AlterTableType`) or ALTER VIEW (`AlterViewType`) by its kind
/// (`serialize_parse_info.cpp`).
fn alter_sub_kind(alter: u64, kind: u64) -> Option<Fields> {
    match (alter, kind) {
        // RENAME COLUMN: old and new name
        (1, 1) => Some(&[(300, U), (400, S), (401, S)]),
        // RENAME TO; RENAME VIEW
        (1, 2) | (2, 1) => Some(&[(300, U), (400, S)]),
        // ADD COLUMN: the column, IF NOT EXISTS
        (1, 3) => Some(&[
            (300, U),
            (400, K::O(C::ColumnDefinition)),
            (401, B),
            (402, B),
            (403, B),
        ]),
        // DROP COLUMN: the name, IF EXISTS, CASCADE
        (1, 4) => Some(&[(300, U), (400, S), (401, B), (402, B)]),
        // ALTER COLUMN TYPE: the name, the type, the USING expression
        (1, 5) => Some(&[(300, U), (400, S), (401, LT), (402, PE), (403, LS)]),
        // SET DEFAULT / DROP DEFAULT
        (1, 6) => Some(&[(300, U), (400, S), (401, PE), (402, LS)]),
        // SET NOT NULL, DROP NOT NULL
        (1, 8) | (1, 9) => Some(&[(300, U), (400, S), (401, LS)]),
        // ADD CONSTRAINT
        (1, 11) => Some(&[(300, U), (400, K::P(&K::O(C::Constraint)))]),
        _ => None,
    }
}

/// Catalog entry kinds (DuckDB's CatalogType) with their own fields.
fn entry_kind(kind: u64) -> Option<Fields> {
    match kind {
        // table: its data pointer, row count, index pointers, index storage
        1 => Some(&[
            (101, K::O(C::MetaBlockPointer)),
            (102, U),
            (103, K::L(&K::O(C::BlockPointer))),
            (104, K::L(&K::O(C::IndexStorageInfo))),
            (105, U),
        ]),
        // index: its root
        4 => Some(&[(101, K::O(C::BlockPointer))]),
        // schema, view, sequence, type, trigger, macro, table macro
        2 | 3 | 6 | 8 | 11 | 30 | 31 => Some(&[]),
        _ => None,
    }
}

fn create_kind(kind: u64) -> Option<Fields> {
    match kind {
        // table
        1 => Some(&[
            (200, S),
            (201, K::O(C::ColumnList)),
            (202, K::L(&K::P(&K::O(C::Constraint)))),
            (203, PSEL),
            (204, LP),
            (205, LP),
            (206, K::M(&K::S, &PE)),
        ]),
        // schema
        2 => Some(&[(200, K::M(&K::S, &PE))]),
        // view
        3 => Some(&[
            (200, S),
            (201, LS),
            (202, LLT),
            (203, PSEL),
            (204, LS),
            (205, K::L(&VAL)),
            (206, MSV),
            (207, U),
        ]),
        // index
        4 => Some(&[
            (200, S),
            (201, S),
            (202, U),
            (203, U),
            (204, LP),
            (205, LLT),
            (206, LS),
            (207, LU),
            (208, MSV),
            (209, S),
        ]),
        // sequence
        6 => Some(&[
            (200, S),
            (201, U),
            (202, I),
            (203, I),
            (204, I),
            (205, I),
            (206, B),
            (207, K::P(&K::I)),
        ]),
        // type
        8 => Some(&[(200, S), (201, LT)]),
        // trigger
        11 => Some(&[
            (200, S),
            (201, PREF),
            (204, U),
            (205, U),
            (206, LS),
            (207, U),
            (208, PQN),
            (209, S),
            (210, S),
        ]),
        // macro, table macro
        30 | 31 => Some(&[
            (200, S),
            (201, K::P(&K::O(C::Macro))),
            (202, K::L(&K::P(&K::O(C::Macro)))),
        ]),
        _ => None,
    }
}

fn extra_type_kind(kind: u64) -> Option<Fields> {
    match kind {
        0 | 1 => Some(&[]),
        2 => Some(&[(200, U), (201, U)]),
        3 | 12 => Some(&[(200, S)]),
        4 => Some(&[(200, LT)]),
        5 => Some(&[(200, K::L(&K::Pair(&K::S, &LT)))]),
        6 => Some(&[(200, U), (201, LS)]),
        7 => Some(&[(200, S), (201, S), (202, S), (203, K::L(&VAL)), (204, PE)]),
        8 => Some(&[(200, S), (201, LT), (202, LLT)]),
        9 | 10 => Some(&[(200, LT), (201, U)]),
        11 => Some(&[(200, VAL)]),
        _ => None,
    }
}

fn constraint_kind(kind: u64) -> Option<Fields> {
    match kind {
        1 => Some(&[(200, U)]),
        2 => Some(&[(200, PE)]),
        3 => Some(&[(200, B), (201, U), (202, LS)]),
        4 => Some(&[
            (200, LS),
            (201, LS),
            (202, U),
            (203, S),
            (204, S),
            (205, LU),
            (206, LU),
            (207, PATH),
        ]),
        _ => None,
    }
}

fn expr_kind(kind: u64) -> Option<Fields> {
    match kind {
        // CASE
        2 => Some(&[(200, K::L(&K::O(C::CaseCheck))), (201, PE)]),
        // CAST
        3 => Some(&[(200, PE), (201, LT), (202, B), (203, PE)]),
        // column reference
        4 => Some(&[(200, LS)]),
        // comparison
        5 => Some(&[(200, PE), (201, PE)]),
        // AND / OR
        6 => Some(&[(200, LP)]),
        // constant
        7 => Some(&[(200, VAL), (201, K::O(C::Literal))]),
        // DEFAULT
        8 => Some(&[]),
        // function call
        9 => Some(&[
            (200, S),
            (201, S),
            (202, LP),
            (203, PE),
            (204, K::P(&K::O(C::Modifier))),
            (205, B),
            (206, B),
            (207, B),
            (208, S),
            (209, K::L(&K::O(C::FunctionArgument))),
            (210, PATH),
            (211, B),
        ]),
        // operator
        10 => Some(&[(200, LP)]),
        // star
        11 => Some(&[
            (200, S),
            (201, LS),
            (202, K::M(&K::S, &PE)),
            (203, B),
            (204, PE),
            (205, B),
            (206, K::L(&K::O(C::QualifiedName))),
            (207, K::M(&K::O(C::QualifiedName), &K::S)),
        ]),
        // subquery
        13 => Some(&[(200, U), (201, PSEL), (202, PE), (203, U)]),
        // window function
        14 => Some(&[
            (200, S),
            (201, S),
            (202, S),
            (203, LP),
            (204, LP),
            (205, ORDERS),
            (206, U),
            (207, U),
            (208, PE),
            (209, PE),
            (210, PE),
            (211, PE),
            (212, B),
            (213, PE),
            (214, U),
            (215, B),
            (216, ORDERS),
            (217, B),
            (218, K::L(&K::O(C::FunctionArgument))),
            (219, PATH),
            (220, B),
        ]),
        // parameter
        15 => Some(&[(200, S)]),
        // COLLATE
        16 => Some(&[(200, PE), (201, S)]),
        // lambda
        17 => Some(&[(200, PE), (201, PE), (202, U)]),
        // positional reference
        18 => Some(&[(200, U)]),
        // BETWEEN
        19 => Some(&[(200, PE), (201, PE), (202, PE)]),
        // lambda reference
        20 => Some(&[(200, U), (201, S)]),
        // type expression
        21 => Some(&[(200, S), (201, S), (202, S), (203, LP), (204, PATH)]),
        _ => None,
    }
}

fn modifier_kind(kind: u64) -> Option<Fields> {
    match kind {
        1 | 4 => Some(&[(200, PE), (201, PE), (202, U)]),
        2 => Some(&[(200, ORDERS)]),
        3 => Some(&[(200, LP)]),
        _ => None,
    }
}

fn query_kind(kind: u64) -> Option<Fields> {
    match kind {
        // SELECT
        1 => Some(&[
            (200, LP),
            (201, PREF),
            (202, PE),
            (203, LP),
            (204, K::L(&LU)),
            (205, U),
            (206, PE),
            (207, PSAMPLE),
            (208, PE),
        ]),
        // UNION, EXCEPT, INTERSECT
        2 => Some(&[(200, U), (201, PQN), (202, PQN), (203, B), (204, K::L(&PQN))]),
        // recursive WITH
        4 => Some(&[(200, S), (201, B), (202, PQN), (203, PQN), (204, LS), (205, LP)]),
        // UPDATE, DELETE and INSERT, the actions of a trigger
        7 => Some(&[
            (200, PREF),
            (201, PREF),
            (202, LP),
            (203, K::P(&K::O(C::UpdateSet))),
            (204, B),
        ]),
        8 => Some(&[(200, PE), (201, PREF), (202, K::L(&PREF)), (203, LP)]),
        9 => Some(&[
            (200, PSEL),
            (201, LS),
            (202, S),
            (203, S),
            (204, S),
            (205, LP),
            (206, K::P(&K::O(C::OnConflict))),
            (207, PREF),
            (208, B),
            (209, U),
            (210, PATH),
        ]),
        // WITH
        5 => Some(&[(200, S), (201, PQN), (202, PQN), (203, LS), (204, U)]),
        _ => None,
    }
}

fn table_ref_kind(kind: u64) -> Option<Fields> {
    match kind {
        // table
        1 => Some(&[
            (200, S),
            (201, S),
            (202, LS),
            (203, S),
            (204, K::P(&K::O(C::AtClause))),
            (205, PATH),
        ]),
        // subquery
        2 => Some(&[(200, PSEL), (201, LS)]),
        // join
        3 => Some(&[
            (200, PREF),
            (201, PREF),
            (202, PE),
            (203, U),
            (204, U),
            (205, LS),
            (206, B),
            (207, LP),
            (208, B),
            (209, PE),
            (210, U),
            (211, U),
            (212, B),
        ]),
        // table function
        5 => Some(&[(200, PE), (201, LS), (202, U)]),
        // VALUES
        6 => Some(&[(200, LS), (201, LLT), (202, K::L(&LP))]),
        // no FROM
        8 => Some(&[]),
        // PIVOT
        9 => Some(&[
            (200, PREF),
            (201, LP),
            (202, LS),
            (203, K::L(&K::O(C::PivotColumn))),
            (204, LS),
            (205, LS),
            (206, B),
        ]),
        // SHOW
        10 => Some(&[(200, S), (201, PQN), (202, U), (203, S), (204, S), (205, PATH)]),
        _ => None,
    }
}

fn macro_kind(kind: u64) -> Option<Fields> {
    match kind {
        // table macro
        1 => Some(&[(200, PQN)]),
        // scalar macro
        2 => Some(&[(200, PE)]),
        _ => None,
    }
}

/// How deep objects may nest: deeper means a hostile file (DuckDB's own queries stay far below).
const MAX_DEPTH: u32 = 200;
/// How many values one stream may hold.
const MAX_NODES: u64 = 1 << 24;

/// A reader of serialized objects over a metadata stream.
pub(crate) struct De<'r, 'a> {
    pub(crate) r: &'r mut MetaReader<'a>,
    depth: u32,
    nodes: u64,
}

/// How a Value's payload (field 102) is written, from its type.
#[derive(Clone, Copy)]
enum ValPhys {
    Bool,
    Int,
    UInt,
    Hi,
    UHi,
    F32,
    F64,
    Str,
    Interval,
    Nested,
    Type,
}

fn val_phys(ty: &Node) -> Result<ValPhys> {
    let id = ty.fu(100);
    let extra = ty.field(101);
    Ok(match id {
        10 => ValPhys::Bool,
        1 | 11..=20 | 32 | 33 | 35 => ValPhys::Int,
        21 => {
            let width = extra.map(|e| e.fu(200)).unwrap_or(18);
            if width > 18 { ValPhys::Hi } else { ValPhys::Int }
        }
        22 => ValPhys::F32,
        23 => ValPhys::F64,
        24..=26 | 37 | 39 => ValPhys::Str,
        27 => ValPhys::Interval,
        28..=31 | 34 | 51 | 104 => ValPhys::UInt,
        49 => ValPhys::UHi,
        50 | 54 => ValPhys::Hi,
        100..=102 | 107 | 108 => ValPhys::Nested,
        6 => ValPhys::Type,
        other => return Err(unsupported(format!("a stored value of type id {other}"))),
    })
}

impl<'r, 'a> De<'r, 'a> {
    pub(crate) fn new(r: &'r mut MetaReader<'a>) -> Self {
        De {
            r,
            depth: 0,
            nodes: 0,
        }
    }

    fn count(&mut self) -> Result<()> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(corrupt("too many values in one metadata stream"));
        }
        Ok(())
    }

    pub(crate) fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..70).step_by(7) {
            let b = self.r.u8()?;
            if shift == 63 && b > 1 {
                return Err(corrupt("a varint overflows 64 bits"));
            }
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(corrupt("a varint longer than 10 bytes"))
    }

    pub(crate) fn svarint(&mut self) -> Result<i64> {
        let mut v = 0i64;
        let mut shift = 0u32;
        loop {
            let b = self.r.u8()?;
            if shift >= 64 {
                return Err(corrupt("a signed varint longer than 10 bytes"));
            }
            v |= i64::from(b & 0x7f).wrapping_shl(shift);
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && b & 0x40 != 0 {
                    v |= -1i64 << shift;
                }
                return Ok(v);
            }
        }
    }

    /// A field id; `None` at the end of an object.
    pub(crate) fn field_id(&mut self) -> Result<Option<u16>> {
        let id = self.r.u16()?;
        Ok((id != 0xFFFF).then_some(id))
    }

    fn string(&mut self) -> Result<Vec<u8>> {
        let n = self.varint()?;
        self.r.bytes(n)
    }

    pub(crate) fn read(&mut self, k: K) -> Result<Node> {
        self.count()?;
        Ok(match k {
            K::U => Node::U(self.varint()?),
            K::I => Node::I(self.svarint()?),
            K::S => Node::S(self.string()?),
            K::B => Node::B(self.r.u8()? != 0),
            K::F64 => Node::F(f64::from_bits(self.r.u64()?)),
            K::Val => self.value()?,
            K::O(c) => self.object(c)?,
            K::P(inner) => {
                if self.r.u8()? != 0 {
                    self.read(*inner)?
                } else {
                    Node::Null
                }
            }
            K::L(inner) => {
                let n = self.varint()?;
                let mut items = Vec::new();
                for _ in 0..n {
                    items.push(self.read(*inner)?);
                }
                Node::List(items)
            }
            K::M(key, val) => {
                let n = self.varint()?;
                let mut items = Vec::new();
                for _ in 0..n {
                    items.push(self.pair(*key, *val)?);
                }
                Node::List(items)
            }
            K::Pair(a, b) => self.pair(*a, *b)?,
        })
    }

    fn pair(&mut self, a: K, b: K) -> Result<Node> {
        let mut out = Vec::new();
        while let Some(id) = self.field_id()? {
            let node = match id {
                0 => self.read(a)?,
                1 => self.read(b)?,
                _ => return Err(corrupt(format!("field {id} in a map entry"))),
            };
            out.push((id, node));
        }
        Ok(Node::Obj(out))
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(corrupt("objects nest too deeply"));
        }
        Ok(())
    }

    pub(crate) fn object(&mut self, c: C) -> Result<Node> {
        self.enter()?;
        let cls = class(c);
        let mut sub: Fields = &[];
        let mut first = u64::MAX;
        let mut out = Vec::new();
        while let Some(id) = self.field_id()? {
            let kind = cls
                .fields
                .iter()
                .chain(sub.iter())
                .find(|(f, _)| *f == id)
                .map(|(_, k)| *k)
                .ok_or_else(|| {
                    unsupported(format!("field {id} of a {} (a newer DuckDB feature)", cls.name))
                })?;
            let node = self.read(kind)?;
            if let Some((pid, of)) = cls.poly
                && pid == id
            {
                let v = node.u().unwrap_or(u64::MAX);
                sub = of(v).ok_or_else(|| unsupported(format!("a {} of kind {v}", cls.name)))?;
                first = v;
            }
            if let Some((tid, of)) = cls.then
                && tid == id
            {
                let v = node.u().unwrap_or(u64::MAX);
                sub = of(first, v)
                    .ok_or_else(|| unsupported(format!("a {} of kinds {first} and {v}", cls.name)))?;
            }
            out.push((id, node));
        }
        self.depth -= 1;
        Ok(Node::Obj(out))
    }

    /// A Value: {100 type, 101 is_null, 102 the value written by its physical type}.
    fn value(&mut self) -> Result<Node> {
        self.enter()?;
        let mut out = Vec::new();
        let mut phys = None;
        while let Some(id) = self.field_id()? {
            let node = match id {
                100 => {
                    let ty = self.object(C::LogicalType)?;
                    phys = Some(val_phys(&ty)?);
                    ty
                }
                101 => Node::B(self.r.u8()? != 0),
                102 => {
                    let p = phys.ok_or_else(|| unsupported("a stored value without its type"))?;
                    self.payload(p)?
                }
                _ => return Err(corrupt(format!("field {id} in a stored value"))),
            };
            out.push((id, node));
        }
        self.depth -= 1;
        Ok(Node::Obj(out))
    }

    fn payload(&mut self, p: ValPhys) -> Result<Node> {
        Ok(match p {
            ValPhys::Bool => Node::B(self.r.u8()? != 0),
            ValPhys::Int => Node::I(self.svarint()?),
            ValPhys::UInt => Node::U(self.varint()?),
            ValPhys::Hi => {
                let upper = self.svarint()?;
                let lower = self.varint()?;
                Node::Hi((i128::from(upper) << 64) | i128::from(lower))
            }
            ValPhys::UHi => {
                let upper = self.varint()?;
                let lower = self.varint()?;
                Node::Hi(((u128::from(upper) << 64) | u128::from(lower)) as i128)
            }
            ValPhys::F32 => Node::F(f64::from(f32::from_bits(self.r.u32()?))),
            ValPhys::F64 => Node::F(f64::from_bits(self.r.u64()?)),
            ValPhys::Str => Node::S(self.string()?),
            ValPhys::Interval => self.object(C::Interval)?,
            ValPhys::Nested => self.object(C::Children)?,
            ValPhys::Type => self.object(C::LogicalType)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::Image;

    /// A one-sub-block image holding `bytes` as a metadata stream, for the varint tests.
    fn stream_of(bytes: &[u8]) -> Vec<u8> {
        crate::block::tests::image_with_meta(bytes)
    }

    #[test]
    fn signed_varints_sign_extend() {
        let file = stream_of(&[
            0x7f, 0x80, 0x7f, 0x2a, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00,
        ]);
        let Ok((img, _)) = Image::open(file.into()) else {
            panic!("image");
        };
        let mut r = MetaReader::new(&img, 0, 0).unwrap();
        let mut de = De::new(&mut r);
        assert_eq!(de.svarint().unwrap(), -1);
        assert_eq!(de.svarint().unwrap(), -128);
        assert_eq!(de.svarint().unwrap(), 42);
        assert_eq!(de.svarint().unwrap(), i64::MAX);
    }
}

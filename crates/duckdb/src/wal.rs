//! A DuckDB `.wal` file replayed over the checkpointed database: its version entry, its
//! checksummed entries, the transactions each WAL_FLUSH commits, and their changes to the
//! catalog and to tables' rows (docs/formats/duckdb.md, *Write-ahead log*). An entry kind that
//! changes what BIcraft reads and that it does not apply is refused by name.
//!
//! Role: apply duckdb table

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::block::{Image, MetaReader, le_u64};
use crate::catalog::{Database, TableInfo, ViewInfo, column, table_info, view_info};
use crate::geometry;
use crate::serial::{C, De, K, Node};
use crate::table::{cell, column_data, decode_column, map_entry};
use crate::value::{Phys, Ty, Type, Value, string_cell, ty_of};
use crate::variant::{self, Store};
use crate::{Result, corrupt, unsupported};

/// The WAL version DuckDB 1.1 to 2.0 write (3 is an encrypted log).
const WAL_VERSION: u64 = 2;
/// The most values (nested ones included) a `.wal` may add or change.
const MAX_VALUES: usize = 1 << 24;
/// The most text a `.wal` may add or change.
const MAX_TEXT_BYTES: usize = 256 << 20;
/// The most rows one serialized chunk may claim.
const MAX_CHUNK_ROWS: u64 = 1 << 20;

/// Entry kinds (`wal_type.hpp`).
const FLUSH: u64 = 100;
const CHECKPOINT: u64 = 99;
const VERSION: u64 = 98;

/// What a replayed `.wal` changed in one table. Row ids below the table's checkpointed row
/// count are the file's rows; the ones after are `appended`, in order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Changes {
    /// The file's rows deleted.
    pub(crate) deleted: HashSet<u64>,
    /// The rows updated, the file's and the added ones, applied when they are read: the stored
    /// column and the change, in the log's order.
    pub(crate) updated: HashMap<u64, Vec<(usize, Patch)>>,
    /// The rows added, every stored column, as inserted; `None` once deleted.
    pub(crate) appended: Vec<Option<Vec<Value>>>,
    /// Once an ALTER changed the table's columns: where each stored column now comes from.
    pub(crate) layout: Option<Layout>,
}

/// One UPDATE_TUPLE change to a cell: a value, or a NULL mask, at a path into a STRUCT column.
#[derive(Debug, Clone)]
pub(crate) struct Patch {
    /// The fields from the column down, by index (empty for the column itself).
    pub(crate) path: Vec<usize>,
    pub(crate) op: PatchOp,
}

#[derive(Debug, Clone)]
pub(crate) enum PatchOp {
    /// The value at the path (NULL too: a NULL mask on a field that is not a STRUCT).
    Set(Value),
    /// A STRUCT's own NULL mask: whether the STRUCT at the path is valid.
    Valid(bool),
}

/// The file's stored columns and, for each of the table's stored columns after the `.wal`'s
/// ALTER statements, where its values come from in the file's rows.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    pub(crate) file: Vec<Ty>,
    pub(crate) slots: Vec<Slot>,
}

#[derive(Debug, Clone)]
pub(crate) enum Slot {
    /// The file's column `at`, converted to each of `casts` in turn.
    File { at: usize, casts: Vec<Ty> },
    /// A column added by ADD COLUMN: its default in every row of the file.
    Fill(Value),
}

/// An ALTER statement BIcraft replays.
enum Alter {
    RenameTable(String),
    RenameView(String),
    RenameColumn(String, String),
    /// The column's definition and its value in the rows the table already holds.
    AddColumn(Node, Value),
    DropColumn(String, bool),
    /// The column and its new type.
    ChangeType(String, Ty),
}

fn kind_name(kind: u64) -> String {
    match kind {
        1 => "CREATE_TABLE",
        2 => "DROP_TABLE",
        3 => "CREATE_SCHEMA",
        4 => "DROP_SCHEMA",
        5 => "CREATE_VIEW",
        6 => "DROP_VIEW",
        8 => "CREATE_SEQUENCE",
        9 => "DROP_SEQUENCE",
        10 => "SEQUENCE_VALUE",
        11 => "CREATE_MACRO",
        12 => "DROP_MACRO",
        13 => "CREATE_TYPE",
        14 => "DROP_TYPE",
        20 => "ALTER_INFO",
        21 => "CREATE_TABLE_MACRO",
        22 => "DROP_TABLE_MACRO",
        23 => "CREATE_INDEX",
        24 => "DROP_INDEX",
        25 => "USE_TABLE",
        26 => "INSERT_TUPLE",
        27 => "DELETE_TUPLE",
        28 => "UPDATE_TUPLE",
        29 => "ROW_GROUP_DATA",
        30 => "CREATE_TRIGGER",
        31 => "DROP_TRIGGER",
        98 => "WAL_VERSION",
        99 => "CHECKPOINT",
        100 => "WAL_FLUSH",
        _ => return format!("of kind {kind}"),
    }
    .into()
}

/// DuckDB's checksum of a `.wal` entry: the block checksum over its whole 64-bit words, XORed
/// with a hash of the 1 to 7 bytes left (`checksum.cpp`, `ChecksumRemainder`).
pub(crate) fn wal_checksum(data: &[u8]) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let (words, rest) = data.as_chunks::<8>();
    let mut sum = 5381u64;
    for w in words {
        sum ^= u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    }
    if !rest.is_empty() {
        let mut h = 0xe17a_1465u64 ^ (rest.len() as u64).wrapping_mul(M);
        for (i, &b) in rest.iter().enumerate() {
            h ^= u64::from(b) << (8 * i);
        }
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        sum ^= h;
    }
    sum
}

/// The version entry: {100 kind 98, 101 version, 102 the database's identifier, 103 its
/// checkpoint count}, not framed.
struct Head {
    version: u64,
    identifier: Option<Vec<u8>>,
    iteration: Option<u64>,
}

fn head(de: &mut De) -> Result<Head> {
    let mut out = Head {
        version: 0,
        identifier: None,
        iteration: None,
    };
    let mut first = true;
    while let Some(id) = de.field_id()? {
        match id {
            100 => {
                if de.varint()? != VERSION || !first {
                    return Err(unsupported(
                        "a .wal that does not start with its version entry (written by a DuckDB release before 1.1)",
                    ));
                }
            }
            _ if first => {
                return Err(unsupported(
                    "a .wal that does not start with its version entry (written by a DuckDB release before 1.1)",
                ));
            }
            101 => out.version = de.varint()?,
            102 => {
                let n = de.varint()?;
                if n != 16 {
                    return Err(corrupt(format!("a .wal database identifier of {n} bytes")));
                }
                let mut bytes = Vec::with_capacity(16);
                for _ in 0..n {
                    bytes
                        .push(u8::try_from(de.varint()?).map_err(|_| corrupt("a .wal database identifier"))?);
                }
                out.identifier = Some(bytes);
            }
            103 => out.iteration = Some(de.varint()?),
            _ => return Err(unsupported(format!("field {id} of a .wal's version entry"))),
        }
        first = false;
    }
    Ok(out)
}

/// One change, read from an entry before it is applied.
enum Op {
    CreateTable(TableInfo),
    DropTable(String, String),
    CreateSchema(String),
    DropSchema(String),
    CreateView(ViewInfo),
    DropView(String, String),
    Use(String, String),
    Insert(Vec<Vec<Value>>),
    Delete(Vec<i64>),
    /// A column's new values; with `mask`, its NULL mask's (true where a row holds a value).
    Update {
        column: u64,
        /// The STRUCT fields below the column, by index.
        fields: Vec<usize>,
        mask: bool,
        pairs: Vec<(i64, Value)>,
    },
    /// An ALTER of the table or view `schema.name`.
    Alter {
        schema: String,
        name: String,
        alter: Alter,
    },
    /// Sequences, macros, types and indexes: nothing BIcraft reads changes.
    Nothing,
}

/// What a `.wal` may still decode to.
struct Budget {
    values: usize,
    text: usize,
}

impl Budget {
    fn values(&mut self, n: usize) -> Result<()> {
        self.values = self.values.checked_sub(n).ok_or_else(too_much)?;
        Ok(())
    }

    fn text(&mut self, n: usize) -> Result<()> {
        self.text = self.text.checked_sub(n).ok_or_else(too_much)?;
        Ok(())
    }
}

fn too_much() -> crate::Error {
    unsupported(
        "a .wal that adds or changes more rows than BIcraft replays at once: run CHECKPOINT in DuckDB first",
    )
}

/// The next field, which must be `want`.
fn expect(de: &mut De, want: u16, what: &str) -> Result<()> {
    match de.field_id()? {
        Some(id) if id == want => Ok(()),
        Some(id) => Err(corrupt(format!(
            "field {id} where {what} (field {want}) is expected"
        ))),
        None => Err(corrupt(format!("{what} (field {want}) is missing"))),
    }
}

fn end(de: &mut De, what: &str) -> Result<()> {
    match de.field_id()? {
        None => Ok(()),
        Some(id) => Err(unsupported(format!("field {id} of {what}"))),
    }
}

fn text(de: &mut De) -> Result<String> {
    match de.read(K::S)? {
        Node::S(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        _ => Err(corrupt("a .wal string")),
    }
}

/// A blob: a varint length, then the bytes.
fn blob(de: &mut De) -> Result<Vec<u8>> {
    match de.read(K::S)? {
        Node::S(b) => Ok(b),
        _ => Err(corrupt("a .wal blob")),
    }
}

/// A DataChunk: {100 rows, 101 types, 102 one vector per column}, as columns of values.
fn chunk(de: &mut De, budget: &mut Budget) -> Result<Vec<Vec<Value>>> {
    expect(de, 100, "a chunk's row count")?;
    let rows = de.varint()?;
    if rows > MAX_CHUNK_ROWS {
        return Err(corrupt(format!("a .wal chunk of {rows} rows")));
    }
    let rows = rows as usize;
    expect(de, 101, "a chunk's types")?;
    let types: Vec<Ty> = de
        .read(K::L(&K::O(C::LogicalType)))?
        .list()
        .iter()
        .map(ty_of)
        .collect();
    expect(de, 102, "a chunk's columns")?;
    let n = de.varint()?;
    if usize::try_from(n).ok() != Some(types.len()) {
        return Err(corrupt(format!(
            "a .wal chunk of {n} columns and {} types",
            types.len()
        )));
    }
    let mut columns = Vec::with_capacity(types.len());
    for ty in &types {
        columns.push(vector(de, ty, rows, budget, 0)?);
    }
    end(de, "a .wal chunk")?;
    Ok(columns)
}

/// One serialized vector of `count` values (`Vector::Serialize`): flat, or one constant, a
/// dictionary and its selection, or a sequence of integers.
fn vector(de: &mut De, ty: &Ty, count: usize, budget: &mut Budget, depth: u32) -> Result<Vec<Value>> {
    if depth > 64 {
        return Err(corrupt("a .wal vector nests too deeply"));
    }
    let mut id = de.field_id()?;
    let mut kind = 0;
    if id == Some(90) {
        kind = de.varint()?;
        id = de.field_id()?;
        // a constant, dictionary or sequence vector still yields `count` values
        budget.values(count)?;
    }
    match kind {
        0 => flat(de, ty, count, id, budget, depth),
        2 => {
            let one = flat(de, ty, 1, id, budget, depth)?;
            let v = one.into_iter().next().unwrap_or_default();
            Ok(vec![v; count])
        }
        3 => {
            if id != Some(91) {
                return Err(corrupt("a dictionary vector without its selection"));
            }
            let sel = blob(de)?;
            if Some(sel.len()) != count.checked_mul(4) {
                return Err(corrupt("a dictionary vector's selection of the wrong size"));
            }
            expect(de, 92, "a dictionary vector's size")?;
            let size = usize::try_from(de.varint()?).map_err(|_| corrupt("a dictionary size"))?;
            let first = de.field_id()?;
            let dict = flat(de, ty, size, first, budget, depth)?;
            sel.as_chunks::<4>()
                .0
                .iter()
                .map(|i| {
                    dict.get(u32::from_le_bytes(*i) as usize)
                        .cloned()
                        .ok_or_else(|| corrupt("a dictionary vector selects past its dictionary"))
                })
                .collect()
        }
        4 => {
            if id != Some(91) {
                return Err(corrupt("a sequence vector without its start"));
            }
            let start = de.svarint()?;
            expect(de, 92, "a sequence vector's increment")?;
            let step = de.svarint()?;
            end(de, "a sequence vector")?;
            (0..count)
                .map(|i| {
                    let v = start.wrapping_add(step.wrapping_mul(i as i64));
                    cell(ty, v as i128 as u128, "a .wal sequence")
                })
                .collect()
        }
        1 => Err(unsupported("an FSST-compressed vector in a .wal")),
        other => Err(corrupt(format!("a .wal vector of kind {other}"))),
    }
}

/// A flat vector from its field `first` on: {100 has a NULL mask, 101 the mask, then 102 the
/// fixed-size values or the strings (107 to 109 from storage version 69 on), 103 a STRUCT's fields or an ARRAY's size, 104 a LIST's
/// element count or an ARRAY's elements, 105 a LIST's (offset, length) entries, 106 its
/// elements}.
fn flat(
    de: &mut De,
    ty: &Ty,
    n: usize,
    first: Option<u16>,
    budget: &mut Budget,
    depth: u32,
) -> Result<Vec<Value>> {
    budget.values(n)?;
    let is_geometry = ty.phys == Phys::Geometry;
    // the layout of a GEOMETRY vector (99), the `spatial` extension's when left out
    let mut layout = is_geometry.then_some(geometry::Layout::Spatial);
    let mut first = first;
    if is_geometry && first == Some(99) {
        layout = Some(geometry::Layout::of(de.varint()?)?);
        if matches!(layout, Some(geometry::Layout::Coordinates { .. })) {
            return Err(unsupported("a GEOMETRY vector of coordinates in a .wal"));
        }
        first = de.field_id()?;
    }
    let string = |s: Vec<u8>, text: &mut usize| match &layout {
        Some(layout) => geometry::cell(layout, &s, "a .wal value", text),
        None => string_cell(&ty.ty, s, "a .wal value", text),
    };
    match first {
        Some(100) => {}
        Some(id) => {
            return Err(corrupt(format!(
                "field {id} where a vector's NULL flag is expected"
            )));
        }
        None => return Err(corrupt("a vector without its NULL flag")),
    }
    let has_mask = de.r.u8()? != 0;
    let mut valid = vec![true; n];
    let mut id = de.field_id()?;
    if has_mask {
        if id != Some(101) {
            return Err(corrupt("a vector without its NULL mask"));
        }
        let mask = blob(de)?;
        if mask.len() != n.div_ceil(64) * 8 {
            return Err(corrupt("a vector's NULL mask of the wrong size"));
        }
        for (i, v) in valid.iter_mut().enumerate() {
            *v = mask.get(i / 8).is_some_and(|b| b & (1 << (i % 8)) != 0);
        }
        id = de.field_id()?;
    }
    let what = "a .wal value";
    let values: Vec<Value> = match ty.phys {
        // from storage version 69 on: 107 the bytes of text, 108 each string's `u32` length (0 for
        // a NULL), 109 the strings end to end
        Phys::Varchar | Phys::Geometry if id == Some(107) => {
            let total = de.varint()?;
            expect(de, 108, "a string vector's lengths")?;
            let lengths = blob(de)?;
            if Some(lengths.len()) != n.checked_mul(4) {
                return Err(corrupt("a string vector's lengths of the wrong size"));
            }
            expect(de, 109, "a string vector's text")?;
            let bytes = blob(de)?;
            if u64::try_from(bytes.len()).ok() != Some(total) {
                return Err(corrupt("a string vector's text of the wrong size"));
            }
            budget.text(bytes.len())?;
            let mut rest = bytes.as_slice();
            let mut out = Vec::with_capacity(n);
            for (ok, len) in valid.iter().zip(lengths.as_chunks::<4>().0) {
                let (s, after) = rest
                    .split_at_checked(u32::from_le_bytes(*len) as usize)
                    .ok_or_else(|| corrupt("a string vector's lengths past its text"))?;
                rest = after;
                out.push(if *ok {
                    string(s.to_vec(), &mut budget.text)?
                } else {
                    Value::Null
                });
            }
            out
        }
        Phys::Varchar | Phys::Geometry => {
            if id != Some(102) {
                return Err(corrupt("a string vector without its strings"));
            }
            let m = de.varint()?;
            if usize::try_from(m).ok() != Some(n) {
                return Err(corrupt("a string vector of the wrong length"));
            }
            let mut out = Vec::with_capacity(n);
            for ok in &valid {
                let s = blob(de)?;
                budget.text(s.len())?;
                out.push(if *ok {
                    string(s, &mut budget.text)?
                } else {
                    Value::Null
                });
            }
            out
        }
        Phys::Struct => {
            if id != Some(103) {
                return Err(corrupt("a STRUCT vector without its fields"));
            }
            let k = de.varint()?;
            if usize::try_from(k).ok() != Some(ty.children.len()) {
                return Err(corrupt("a STRUCT vector with the wrong number of fields"));
            }
            let mut fields = Vec::with_capacity(ty.children.len());
            for child in &ty.children {
                fields.push(vector(de, child, n, budget, depth + 1)?.into_iter());
            }
            let mut out = Vec::with_capacity(n);
            for ok in &valid {
                let mut row: Vec<Value> = fields.iter_mut().map(|f| f.next().unwrap_or_default()).collect();
                out.push(match &ty.ty {
                    _ if !ok => Value::Null,
                    Type::Struct(names) => {
                        Value::Struct(names.iter().map(|(n, _)| n.clone()).zip(row).collect())
                    }
                    Type::Union(_) => {
                        let member = match row.first() {
                            Some(Value::UInt(tag)) => {
                                usize::try_from(*tag).ok().and_then(|t| t.checked_add(1))
                            }
                            _ => None,
                        };
                        match member.and_then(|m| row.get_mut(m)) {
                            Some(v) => std::mem::take(v),
                            None => return Err(corrupt("a .wal UNION tag names no member")),
                        }
                    }
                    _ => return Err(corrupt("a .wal STRUCT vector of another type")),
                });
            }
            out
        }
        // a VARIANT is the STRUCT of its store
        Phys::Variant => {
            if id != Some(103) {
                return Err(corrupt("a VARIANT vector without its parts"));
            }
            let parts = &variant::store_ty().children;
            if usize::try_from(de.varint()?).ok() != Some(parts.len()) {
                return Err(corrupt("a VARIANT vector with the wrong number of parts"));
            }
            let parts = parts.iter().map(|part| vector(de, part, n, budget, depth + 1));
            let store = Store::of_values(parts.collect::<Result<_>>()?, what)?;
            let paid = |budget: &mut Budget, row| {
                store.value(row, 0, what, (&mut budget.values, &mut budget.text), 0)
            };
            let values = valid.iter().enumerate();
            values
                .map(|(row, ok)| if *ok { paid(budget, row) } else { Ok(Value::Null) })
                .collect::<Result<_>>()?
        }
        Phys::List => {
            if id != Some(104) {
                return Err(corrupt("a LIST vector without its element count"));
            }
            let size = usize::try_from(de.varint()?).map_err(|_| corrupt("a LIST element count"))?;
            if size > budget.values {
                return Err(too_much());
            }
            expect(de, 105, "a LIST vector's entries")?;
            let m = de.varint()?;
            if usize::try_from(m).ok() != Some(n) {
                return Err(corrupt("a LIST vector of the wrong length"));
            }
            let mut entries = Vec::with_capacity(n);
            for _ in 0..n {
                expect(de, 100, "a list entry's offset")?;
                let offset = de.varint()?;
                expect(de, 101, "a list entry's length")?;
                let length = de.varint()?;
                end(de, "a list entry")?;
                entries.push((offset, length));
            }
            expect(de, 106, "a LIST vector's elements")?;
            let child = ty
                .children
                .first()
                .ok_or_else(|| corrupt("a LIST type without its element type"))?;
            let elements = vector(de, child, size, budget, depth + 1)?;
            let is_map = matches!(ty.ty, Type::Map(..));
            let mut out = Vec::with_capacity(n);
            for (ok, (offset, length)) in valid.iter().zip(entries) {
                if !ok {
                    out.push(Value::Null);
                    continue;
                }
                let items = usize::try_from(offset)
                    .ok()
                    .zip(usize::try_from(length).ok())
                    .and_then(|(o, l)| elements.get(o..o.checked_add(l)?))
                    .ok_or_else(|| corrupt("a .wal list entry past its elements"))?;
                budget.values(items.len())?;
                out.push(if is_map {
                    Value::Map(items.iter().cloned().map(map_entry).collect())
                } else {
                    Value::List(items.to_vec())
                });
            }
            out
        }
        Phys::Array => {
            let Type::Array(_, size) = ty.ty else {
                return Err(corrupt("a .wal ARRAY vector of another type"));
            };
            if id != Some(103) {
                return Err(corrupt("an ARRAY vector without its size"));
            }
            if de.varint()? != u64::from(size) {
                return Err(corrupt("an ARRAY vector of another size than its type"));
            }
            let size = usize::try_from(size).map_err(|_| corrupt("an ARRAY size"))?;
            let total = n
                .checked_mul(size)
                .filter(|&t| t <= budget.values)
                .ok_or_else(too_much)?;
            expect(de, 104, "an ARRAY vector's elements")?;
            let child = ty
                .children
                .first()
                .ok_or_else(|| corrupt("an ARRAY type without its element type"))?;
            let mut elements = vector(de, child, total, budget, depth + 1)?.into_iter();
            valid
                .iter()
                .map(|&ok| {
                    let items: Vec<Value> = elements.by_ref().take(size).collect();
                    if ok { Value::List(items) } else { Value::Null }
                })
                .collect()
        }
        phys => {
            let size = phys
                .size()
                .ok_or_else(|| unsupported(format!("a .wal column of type {}", ty.ty.name())))?;
            if id != Some(102) {
                return Err(corrupt("a vector without its values"));
            }
            let data = blob(de)?;
            if Some(data.len()) != n.checked_mul(size) {
                return Err(corrupt("a vector's values of the wrong size"));
            }
            let mut out = Vec::with_capacity(n);
            for (ok, bytes) in valid.iter().zip(data.chunks(size)) {
                let mut raw = [0u8; 16];
                if let Some(dst) = raw.get_mut(..bytes.len()) {
                    dst.copy_from_slice(bytes);
                }
                out.push(if *ok {
                    cell(ty, u128::from_le_bytes(raw), what)?
                } else {
                    Value::Null
                });
            }
            out
        }
    };
    end(de, "a .wal vector")?;
    Ok(values)
}

/// Columns of values, as rows.
fn rows_of(columns: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    let n = columns.first().map_or(0, Vec::len);
    let mut rows: Vec<Vec<Value>> = (0..n).map(|_| Vec::with_capacity(columns.len())).collect();
    for column in columns {
        for (row, v) in rows.iter_mut().zip(column) {
            row.push(v);
        }
    }
    rows
}

/// A CreateInfo entry field (a nullable pointer).
fn create_info(de: &mut De) -> Result<Node> {
    expect(de, 101, "an entry's description")?;
    let info = de.read(K::P(&K::O(C::CreateInfo)))?;
    if info.is_null() {
        return Err(corrupt("a .wal entry without its description"));
    }
    Ok(info)
}

/// A schema and a name, fields 101 and 102, or from storage version 69 on field 103, their path.
fn names(de: &mut De) -> Result<(String, String)> {
    match de.field_id()? {
        Some(101) => {}
        // the schemas down to the one that holds it, then the name, with no catalog
        Some(103) => {
            let mut path = path(de)?;
            let name = path.pop().unwrap_or_default();
            return Ok((path.join("."), name));
        }
        _ => return Err(corrupt("a .wal entry without its schema and name")),
    }
    let schema = text(de)?;
    expect(de, 102, "a name")?;
    Ok((schema, text(de)?))
}

/// A qualified name's parts.
fn path(de: &mut De) -> Result<Vec<String>> {
    let path = de.object(C::Path)?;
    Ok(path.fl(100).iter().filter_map(Node::str).collect())
}

/// A schema's name: field 101, or from storage version 69 on field 102, its path.
fn schema(de: &mut De) -> Result<String> {
    match de.field_id()? {
        Some(101) => text(de),
        Some(102) => Ok(path(de)?.join(".")),
        _ => Err(corrupt("a .wal entry without its schema")),
    }
}

/// Reads one entry (after its kind) into the change it makes.
fn read_op(img: &Image, de: &mut De, kind: u64, body: &[u8], budget: &mut Budget) -> Result<Op> {
    let op = match kind {
        // the statement is all BIcraft needs; an index's storage may follow it
        20 => return read_alter(de, body, img),
        1 => Op::CreateTable(table_info(&create_info(de)?, (u64::MAX, 0), 0)),
        2 => {
            let (s, n) = names(de)?;
            Op::DropTable(s, n)
        }
        3 => Op::CreateSchema(schema(de)?),
        4 => Op::DropSchema(schema(de)?),
        5 => Op::CreateView(view_info(&create_info(de)?)),
        6 => {
            let (s, n) = names(de)?;
            Op::DropView(s, n)
        }
        // sequences, macros, types, indexes and triggers (whose own changes the log also holds)
        // change no table's rows: the entry is skipped whole
        8..=14 | 21..=24 | 30 | 31 => return Ok(Op::Nothing),
        25 => {
            let (s, n) = names(de)?;
            Op::Use(s, n)
        }
        26 => {
            expect(de, 101, "an insert's chunk")?;
            Op::Insert(rows_of(chunk(de, budget)?))
        }
        27 => {
            expect(de, 101, "a delete's chunk")?;
            let columns = chunk(de, budget)?;
            let [ids] = columns.as_slice() else {
                return Err(corrupt("a .wal delete without its row ids"));
            };
            Op::Delete(ids.iter().map(row_id).collect::<Result<_>>()?)
        }
        28 => {
            expect(de, 101, "an update's column")?;
            let path = de.read(K::L(&K::U))?;
            // a column, then a STRUCT's fields (child f + 1 is field f) down to the one updated;
            // a last child 0 is the NULL mask, which DuckDB updates apart from the values
            let path = path
                .list()
                .iter()
                .map(|n| n.u().ok_or_else(|| corrupt("a .wal update's column path")))
                .collect::<Result<Vec<u64>>>()?;
            let (column, rest) = path
                .split_first()
                .ok_or_else(|| corrupt("a .wal update without its column"))?;
            let (mask, rest) = match rest.split_last() {
                Some((0, rest)) => (true, rest),
                _ => (false, rest),
            };
            let fields = rest
                .iter()
                .map(|&f| {
                    f.checked_sub(1)
                        .and_then(|f| usize::try_from(f).ok())
                        .ok_or_else(|| corrupt("a .wal update's path with a NULL mask inside it"))
                })
                .collect::<Result<Vec<usize>>>()?;
            let column = *column;
            expect(de, 102, "an update's chunk")?;
            let columns = chunk(de, budget)?;
            let [values, ids] = columns.as_slice() else {
                return Err(corrupt("a .wal update without its values and row ids"));
            };
            let pairs = ids
                .iter()
                .zip(values)
                .map(|(id, v)| Ok((row_id(id)?, v.clone())))
                .collect::<Result<_>>()?;
            Op::Update {
                column,
                fields,
                mask,
                pairs,
            }
        }
        29 => {
            expect(de, 101, "the row groups")?;
            Op::Insert(row_groups(img, de, budget)?)
        }
        _ => return Err(refused(kind)),
    };
    end(de, &format!("a .wal {} entry", kind_name(kind)))?;
    Ok(op)
}

/// What an ALTER statement does, named for a refusal (`AlterType`, `AlterTableType`).
fn alter_name(alter: u64, sub: u64) -> String {
    let name = match (alter, sub) {
        (1, 1) => "RENAME COLUMN",
        (1, 2) => "RENAME TO",
        (1, 3) => "ADD COLUMN",
        (1, 4) => "DROP COLUMN",
        (1, 5) => "ALTER COLUMN TYPE",
        (1, 6) => "SET DEFAULT",
        (1, 7) => "a FOREIGN KEY",
        (1, 8) => "SET NOT NULL",
        (1, 9) => "DROP NOT NULL",
        (1, 10) => "a column comment",
        (1, 11) => "ADD CONSTRAINT",
        (1, 12) => "SET PARTITIONED BY",
        (1, 13) => "SET SORTED BY",
        (1, 14) => "ADD FIELD (to a STRUCT column)",
        (1, 15) => "DROP FIELD (of a STRUCT column)",
        (1, 16) => "RENAME FIELD (of a STRUCT column)",
        (1, 17) => "SET table options",
        (1, 18) => "RESET table options",
        (1, _) => return format!("ALTER TABLE of kind {sub}"),
        (2, 1) => "RENAME VIEW",
        (2, _) => return format!("ALTER VIEW of kind {sub}"),
        _ => return format!("ALTER of kind {alter}"),
    };
    format!("ALTER TABLE {name}").replace("ALTER TABLE RENAME VIEW", "ALTER VIEW RENAME")
}

fn alter_refused(what: &str) -> crate::Error {
    unsupported(format!(
        "a .wal ALTER_INFO entry ({what}) that BIcraft does not replay: run CHECKPOINT in DuckDB first"
    ))
}

/// An ALTER_INFO entry: {101 the statement (`AlterInfo`), then, for ADD PRIMARY KEY, the index's
/// storage}. Statements that change no row BIcraft reads (comments, constraints, defaults, NOT
/// NULL, table options, sequences, functions, owners, the database's name) apply as nothing.
fn read_alter(de: &mut De, body: &[u8], img: &Image) -> Result<Op> {
    // the statement's kinds first, from fields that come before any the reader must know
    let (alter, sub) = {
        let mut r = MetaReader::flat(img, body);
        let mut de = De::new(&mut r);
        expect(&mut de, 100, "an entry's kind")?;
        de.varint()?;
        expect(&mut de, 101, "an ALTER statement")?;
        if de.r.u8()? == 0 {
            return Err(corrupt("a .wal ALTER_INFO entry without its statement"));
        }
        let (mut alter, mut sub) = (0, 0);
        while let Some(id) = de.field_id()? {
            match id {
                100 | 204 => {
                    de.varint()?;
                }
                200 => alter = de.varint()?,
                201..=203 => {
                    text(&mut de)?;
                }
                205 => {
                    de.r.u8()?;
                }
                206 => {
                    de.object(C::Path)?;
                }
                300 => {
                    sub = de.varint()?;
                    break;
                }
                _ => break,
            }
        }
        (alter, sub)
    };
    match (alter, sub) {
        (1, 1..=5) | (2, 1) => {}
        (1, 6..=13 | 17 | 18) | (3..=9, _) => return Ok(Op::Nothing),
        _ => return Err(alter_refused(&alter_name(alter, sub))),
    }
    expect(de, 101, "an ALTER statement")?;
    let info = de.read(K::P(&K::O(C::AlterInfo)))?;
    let (schema, name) = info.qualified(206, 202, 203);
    let alter = match (alter, sub) {
        (1, 1) => Alter::RenameColumn(info.fs(400), info.fs(401)),
        (1, 2) => Alter::RenameTable(info.fs(400)),
        (2, 1) => Alter::RenameView(info.fs(400)),
        (1, 3) => {
            let def = info.field(400).cloned().unwrap_or(Node::Null);
            if def.fu(103) != 0 {
                return Err(alter_refused("ADD COLUMN of a generated column"));
            }
            let ty = def.field(101).map(ty_of).unwrap_or_else(|| ty_of(&Node::Null));
            let fill = match def.field(102).filter(|e| !e.is_null()) {
                None => Value::Null,
                Some(e) => default_value(e, &ty)?,
            };
            Alter::AddColumn(def, fill)
        }
        (1, 4) => Alter::DropColumn(info.fs(400), info.fb(401)),
        _ => {
            let column = info.fs(400);
            let to = info.field(401).map(ty_of).unwrap_or_else(|| ty_of(&Node::Null));
            // the conversion DuckDB writes when there is no USING: a cast of the column itself
            let plain = match info.field(402).filter(|e| !e.is_null()) {
                None => true,
                Some(e) => {
                    let inner = if e.fu(100) == 3 && e.fu(101) == 12 {
                        e.field(200).filter(|c| !c.is_null())
                    } else {
                        Some(e)
                    };
                    inner.is_some_and(|c| {
                        c.fu(100) == 4
                            && matches!(c.fl(200).last().and_then(Node::str), Some(n) if n.eq_ignore_ascii_case(&column))
                    })
                }
            };
            if !plain {
                return Err(alter_refused("ALTER COLUMN TYPE with a USING expression"));
            }
            Alter::ChangeType(column, to)
        }
    };
    Ok(Op::Alter { schema, name, alter })
}

/// The value of an added column's default in the rows the table already holds: a constant, or
/// a constant cast to a type, converted to the column's type.
fn default_value(e: &Node, ty: &Ty) -> Result<Value> {
    let refused = || alter_refused("ADD COLUMN with a default that is not a constant");
    let (constant, cast) = match (e.fu(100), e.fu(101)) {
        // CAST(constant AS type)
        (3, 12) => (
            e.field(200).filter(|c| !c.is_null()).ok_or_else(refused)?,
            // the type's name from storage version 69 on, the type itself before
            match e.field(203).filter(|t| !t.is_null()) {
                Some(named) => Some(named_type(named).ok_or_else(refused)?),
                None => e.field(201).map(ty_of),
            },
        ),
        _ => (e, None),
    };
    if constant.fu(100) != 7 {
        return Err(refused());
    }
    let (mut v, lit_ty) = match constant.field(201) {
        Some(lit) => written_literal(lit).ok_or_else(refused)?,
        None => {
            let lit = constant.field(200).ok_or_else(refused)?;
            let ty = lit.field(100).map(ty_of).unwrap_or_else(|| ty_of(&Node::Null));
            (literal(lit, &ty).ok_or_else(refused)?, ty)
        }
    };
    let mut from = &lit_ty.ty;
    for to in cast.iter().chain([ty]) {
        if !convertible(from, &to.ty) && !matches!(v, Value::Null) {
            return Err(refused());
        }
        v = convert(v, to)?;
        from = &to.ty;
    }
    Ok(v)
}

fn plain_type(id: u64) -> Ty {
    ty_of(&Node::Obj(vec![(100, Node::U(id))]))
}

/// The type a type expression names (class 21: 202 its name, 203 its arguments), of the types a
/// default is cast to: whole numbers, DOUBLE, FLOAT, BOOLEAN and VARCHAR.
fn named_type(e: &Node) -> Option<Ty> {
    if e.fu(100) != 21 || !e.fl(203).is_empty() {
        return None;
    }
    Some(plain_type(match e.fs(202).to_ascii_uppercase().as_str() {
        "BOOLEAN" | "BOOL" | "LOGICAL" => 10,
        "TINYINT" | "INT1" => 11,
        "SMALLINT" | "INT2" | "INT16" | "SHORT" => 12,
        "INTEGER" | "INT" | "INT4" | "INT32" | "SIGNED" => 13,
        "BIGINT" | "INT8" | "INT64" | "LONG" => 14,
        "FLOAT" | "FLOAT4" | "REAL" => 22,
        "DOUBLE" | "FLOAT8" => 23,
        "VARCHAR" | "TEXT" | "STRING" | "CHAR" | "BPCHAR" => 25,
        "UTINYINT" | "UINT8" => 28,
        "USMALLINT" | "UINT16" => 29,
        "UINTEGER" | "UINT32" => 30,
        "UBIGINT" | "UINT64" => 31,
        "HUGEINT" | "INT128" => 50,
        _ => return None,
    }))
}

/// A literal as storage version 69 writes it, {100 its kind, 101 its text} (`literal.hpp`), with
/// the type DuckDB gives it: NULL, a boolean, the narrowest of INTEGER, BIGINT and HUGEINT, a
/// DECIMAL of the digits written, or a text.
fn written_literal(lit: &Node) -> Option<(Value, Ty)> {
    let text = lit.fs(101);
    Some(match lit.fu(100) {
        1 => (Value::Null, plain_type(1)),
        2 => (Value::Bool(text.eq_ignore_ascii_case("true")), plain_type(10)),
        3 => {
            let v: i128 = text.replace('_', "").parse().ok()?;
            match i64::try_from(v) {
                Ok(i) if i32::try_from(i).is_ok() => (Value::Int(i), plain_type(13)),
                Ok(i) => (Value::Int(i), plain_type(14)),
                Err(_) => (Value::Int128(v), plain_type(50)),
            }
        }
        4 => {
            let digits = text.replace('_', "");
            if digits.contains(['e', 'E']) {
                return Some((Value::Double(digits.parse().ok()?), plain_type(23)));
            }
            let (whole, fraction) = digits.split_once('.')?;
            let value: i128 = format!("{whole}{fraction}").parse().ok()?;
            let width = whole.trim_start_matches(['-', '0']).len() + fraction.len();
            let (width, scale) = (
                u8::try_from(width.max(1)).ok()?,
                u8::try_from(fraction.len()).ok()?,
            );
            let ty = Ty {
                ty: Type::Decimal { width, scale },
                phys: Phys::I128,
                ..plain_type(50)
            };
            (Value::Decimal { value, scale }, ty)
        }
        5 => (Value::Text(text), plain_type(25)),
        _ => return None,
    })
}

/// A Value node {100 type, 101 is NULL, 102 the value} of the types a default may be written in.
fn literal(lit: &Node, ty: &Ty) -> Option<Value> {
    if lit.fb(101) {
        return Some(Value::Null);
    }
    let v = lit.field(102)?;
    Some(match (&ty.ty, v) {
        (Type::Boolean, Node::B(b)) => Value::Bool(*b),
        (Type::TinyInt | Type::SmallInt | Type::Integer | Type::BigInt, n) => Value::Int(n.i()?),
        (Type::UTinyInt | Type::USmallInt | Type::UInteger | Type::UBigInt, n) => Value::UInt(n.u()?),
        (Type::HugeInt, Node::Hi(h)) => Value::Int128(*h),
        (Type::UHugeInt, Node::Hi(h)) => Value::UInt128(*h as u128),
        (Type::Float, Node::F(f)) => Value::Float(*f as f32),
        (Type::Double, Node::F(f)) => Value::Double(*f),
        (Type::Decimal { scale, .. }, Node::Hi(h)) => Value::Decimal {
            value: *h,
            scale: *scale,
        },
        (Type::Decimal { scale, .. }, n) => Value::Decimal {
            value: i128::from(n.i()?),
            scale: *scale,
        },
        (Type::Varchar, Node::S(b)) => Value::Text(String::from_utf8_lossy(b).into_owned()),
        (Type::Blob, Node::S(b)) => Value::Blob(b.clone()),
        _ => return None,
    })
}

fn is_int(t: &Type) -> bool {
    matches!(
        t,
        Type::TinyInt
            | Type::SmallInt
            | Type::Integer
            | Type::BigInt
            | Type::HugeInt
            | Type::UTinyInt
            | Type::USmallInt
            | Type::UInteger
            | Type::UBigInt
            | Type::UHugeInt
    )
}

/// Whether BIcraft converts values of type `from` to `to` as DuckDB's cast does: the type
/// itself, integers to integers (a committed change held every value in range), to FLOAT,
/// DOUBLE, DECIMAL, BOOLEAN and VARCHAR, BOOLEAN to integers and VARCHAR, FLOAT to DOUBLE, a
/// DECIMAL to one of the same or a larger scale, or to DOUBLE while its digits are few enough
/// that one division of exact doubles gives the nearest one.
pub(crate) fn convertible(from: &Type, to: &Type) -> bool {
    if from == to {
        return true;
    }
    match (from, to) {
        (f, t) if is_int(f) => {
            is_int(t)
                || matches!(
                    t,
                    Type::Float | Type::Double | Type::Decimal { .. } | Type::Boolean | Type::Varchar
                )
        }
        (Type::Boolean, t) => is_int(t) || *t == Type::Varchar,
        (Type::Float, Type::Double) => true,
        (Type::Decimal { scale: a, .. }, Type::Decimal { scale: b, .. }) => b >= a,
        (Type::Decimal { width, .. }, Type::Double) => *width <= 15,
        _ => false,
    }
}

/// A value converted to `to` (see [`convertible`]); a value out of `to`'s range is an error.
pub(crate) fn convert(v: Value, to: &Ty) -> Result<Value> {
    let range = |v: &dyn std::fmt::Display| {
        corrupt(format!(
            "a .wal type change of the value {v} to {}, out of its range",
            to.ty.name()
        ))
    };
    let int = match &v {
        Value::Null => return Ok(Value::Null),
        Value::Int(i) => Some(i128::from(*i)),
        Value::UInt(u) => Some(i128::from(*u)),
        Value::Int128(i) => Some(*i),
        Value::UInt128(u) => Some(i128::try_from(*u).map_err(|_| range(u))?),
        Value::Bool(b) if to.ty != Type::Varchar => Some(i128::from(*b)),
        _ => None,
    };
    if let Some(i) = int {
        let fits = |lo: i128, hi: i128| (lo..=hi).contains(&i);
        return Ok(match &to.ty {
            Type::TinyInt if fits(i8::MIN.into(), i8::MAX.into()) => Value::Int(i as i64),
            Type::SmallInt if fits(i16::MIN.into(), i16::MAX.into()) => Value::Int(i as i64),
            Type::Integer if fits(i32::MIN.into(), i32::MAX.into()) => Value::Int(i as i64),
            Type::BigInt if fits(i64::MIN.into(), i64::MAX.into()) => Value::Int(i as i64),
            Type::HugeInt => Value::Int128(i),
            Type::UTinyInt if fits(0, u8::MAX.into()) => Value::UInt(i as u64),
            Type::USmallInt if fits(0, u16::MAX.into()) => Value::UInt(i as u64),
            Type::UInteger if fits(0, u32::MAX.into()) => Value::UInt(i as u64),
            Type::UBigInt if fits(0, u64::MAX.into()) => Value::UInt(i as u64),
            Type::UHugeInt if i >= 0 => Value::UInt128(i as u128),
            // a 64-bit integer rounds to the nearest float, as C++'s conversion does
            Type::Float if fits(i64::MIN.into(), u64::MAX.into()) => Value::Float(i as f32),
            Type::Double if fits(i64::MIN.into(), u64::MAX.into()) => Value::Double(i as f64),
            Type::Boolean => Value::Bool(i != 0),
            Type::Varchar => Value::Text(i.to_string()),
            Type::Decimal { width, scale } => {
                let limit = 10i128.checked_pow(u32::from(*width));
                let value = 10i128
                    .checked_pow(u32::from(*scale))
                    .and_then(|f| i.checked_mul(f))
                    .filter(|v| limit.is_some_and(|l| v.abs() < l))
                    .ok_or_else(|| range(&i))?;
                Value::Decimal { value, scale: *scale }
            }
            t if is_int(t) || matches!(t, Type::Float | Type::Double) => return Err(range(&i)),
            _ => return Err(not_converted(&v, to)),
        });
    }
    Ok(match (v, &to.ty) {
        (Value::Bool(b), Type::Varchar) => Value::Text(b.to_string()),
        (Value::Float(f), Type::Double) => Value::Double(f64::from(f)),
        (Value::Decimal { value, scale }, Type::Double) if value.unsigned_abs() < 1 << 53 && scale <= 22 => {
            Value::Double(value as f64 / 10f64.powi(i32::from(scale)))
        }
        (v @ Value::Float(_), Type::Float)
        | (v @ Value::Double(_), Type::Double)
        | (v @ Value::Text(_), Type::Varchar) => v,
        (
            Value::Decimal { value, scale },
            Type::Decimal {
                width,
                scale: to_scale,
            },
        ) => {
            let limit = 10i128.checked_pow(u32::from(*width));
            let value = to_scale
                .checked_sub(scale)
                .and_then(|d| 10i128.checked_pow(u32::from(d)))
                .and_then(|f| value.checked_mul(f))
                .filter(|v| limit.is_some_and(|l| v.abs() < l))
                .ok_or_else(|| range(&value))?;
            Value::Decimal {
                value,
                scale: *to_scale,
            }
        }
        (v, _) => return Err(not_converted(&v, to)),
    })
}

fn not_converted(v: &Value, to: &Ty) -> crate::Error {
    let what = match v {
        Value::Text(_) => "a text",
        Value::Blob(_) => "a BLOB",
        Value::Float(_) | Value::Double(_) => "a floating-point",
        Value::Decimal { .. } => "a DECIMAL",
        Value::List(_) | Value::Struct(_) | Value::Map(_) => "a nested",
        _ => "a",
    };
    unsupported(format!(
        "a .wal type change of {what} value to {}, which BIcraft does not convert",
        to.ty.name()
    ))
}

fn refused(kind: u64) -> crate::Error {
    unsupported(format!(
        "a .wal entry {} that BIcraft does not replay: run CHECKPOINT in DuckDB first",
        kind_name(kind)
    ))
}

fn row_id(v: &Value) -> Result<i64> {
    match v {
        Value::Int(id) if *id >= 0 => Ok(*id),
        _ => Err(corrupt("a .wal row id")),
    }
}

/// PersistentCollectionData: {100 row groups, each {100 types, 101 column data, 102 start, 103
/// rows}}, the row groups DuckDB wrote to the file for a large insert, as rows.
fn row_groups(img: &Image, de: &mut De, budget: &mut Budget) -> Result<Vec<Vec<Value>>> {
    expect(de, 100, "the row groups")?;
    let groups = de.varint()?;
    let mut rows = Vec::new();
    for _ in 0..groups {
        expect(de, 100, "a row group's types")?;
        let types: Vec<Ty> = de
            .read(K::L(&K::O(C::LogicalType)))?
            .list()
            .iter()
            .map(ty_of)
            .collect();
        expect(de, 101, "a row group's columns")?;
        let n = de.varint()?;
        if usize::try_from(n).ok() != Some(types.len()) {
            return Err(corrupt("a .wal row group with more columns than types"));
        }
        let mut data = Vec::with_capacity(types.len());
        for ty in &types {
            data.push(column_data(de, Some(ty), "a .wal row group", 0)?);
        }
        expect(de, 102, "a row group's start")?;
        de.varint()?;
        expect(de, 103, "a row group's rows")?;
        let count = de.varint()?;
        if count > crate::MAX_ROW_GROUP_ROWS {
            return Err(corrupt(format!("a .wal row group of {count} rows")));
        }
        end(de, "a .wal row group")?;
        let count = count as usize;
        // the row groups decode from the file's blocks, which several entries may name: they
        // count against the log's budget like its own values
        budget.values(count.saturating_mul(types.len()))?;
        let mut columns = Vec::with_capacity(types.len());
        for (d, ty) in data.iter().zip(&types) {
            let column = decode_column(img, d, ty, "a .wal row group", count)?;
            budget.text(column.iter().map(text_bytes).fold(0, usize::saturating_add))?;
            columns.push(column);
        }
        rows.extend(rows_of(columns));
    }
    end(de, "the .wal row groups")?;
    Ok(rows)
}

/// The bytes of text and BLOB a value holds, nested ones included.
pub(crate) fn text_bytes(v: &Value) -> usize {
    let mut stack = vec![v];
    let mut n = 0usize;
    while let Some(v) = stack.pop() {
        match v {
            Value::Text(t) => n = n.saturating_add(t.len()),
            Value::Blob(b) => n = n.saturating_add(b.len()),
            Value::List(l) => stack.extend(l),
            Value::Struct(f) => stack.extend(f.iter().map(|(_, v)| v)),
            Value::Map(m) => stack.extend(m.iter().flat_map(|(k, v)| [k, v])),
            _ => {}
        }
    }
    n
}

fn find_table(db: &Database, schema: &str, name: &str) -> Option<usize> {
    db.tables
        .iter()
        .position(|t| t.schema.eq_ignore_ascii_case(schema) && t.name.eq_ignore_ascii_case(name))
}

/// Applies one change; `current` is the table the last USE_TABLE named.
fn apply(
    db: &mut Database,
    op: Op,
    current: &mut Option<(String, String)>,
    budget: &mut Budget,
) -> Result<()> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    match op {
        Op::Nothing => {}
        Op::Alter { schema, name, alter } => alter_table(db, &schema, &name, alter, budget)?,
        Op::CreateTable(t) => {
            db.tables
                .retain(|o| !(same(&o.schema, &t.schema) && same(&o.name, &t.name)));
            db.tables.push(t);
        }
        Op::DropTable(s, n) => db.tables.retain(|t| !(same(&t.schema, &s) && same(&t.name, &n))),
        Op::CreateSchema(s) => {
            if !db.schemas.iter().any(|o| same(o, &s)) {
                db.schemas.push(s);
            }
        }
        Op::DropSchema(s) => {
            db.schemas.retain(|o| !same(o, &s));
            db.tables.retain(|t| !same(&t.schema, &s));
            db.views.retain(|v| !same(&v.schema, &s));
        }
        Op::CreateView(v) => {
            db.views
                .retain(|o| !(same(&o.schema, &v.schema) && same(&o.name, &v.name)));
            db.views.push(v);
        }
        Op::DropView(s, n) => db.views.retain(|v| !(same(&v.schema, &s) && same(&v.name, &n))),
        Op::Use(s, n) => {
            if find_table(db, &s, &n).is_none() {
                return Err(corrupt(format!(
                    "the .wal changes table {s}.{n}, which the database does not hold"
                )));
            }
            *current = Some((s, n));
        }
        Op::Insert(rows) => {
            let t = table(db, current)?;
            let stored = t.columns.iter().filter(|c| c.stored.is_some()).count();
            if rows.iter().any(|r| r.len() != stored) {
                return Err(corrupt(format!(
                    "the .wal adds rows of another width than table {}",
                    t.name
                )));
            }
            t.rows = t.rows.saturating_add(rows.len() as u64);
            Arc::make_mut(&mut t.changes)
                .appended
                .extend(rows.into_iter().map(Some));
        }
        Op::Delete(ids) => {
            let t = table(db, current)?;
            let (total, base, name) = (t.end_row_id(), t.next_row_id, t.name.clone());
            let changes = Arc::make_mut(&mut t.changes);
            for id in ids {
                let id = id as u64;
                if id >= total {
                    return Err(corrupt(format!(
                        "the .wal deletes row {id} of table {name}, past its rows"
                    )));
                }
                match id.checked_sub(base) {
                    Some(i) => {
                        if let Some(row) = changes.appended.get_mut(i as usize) {
                            *row = None;
                        }
                    }
                    None => {
                        changes.deleted.insert(id);
                    }
                }
            }
        }
        Op::Update {
            column,
            fields,
            mask,
            pairs,
        } => {
            let t = table(db, current)?;
            let (column, ty) = usize::try_from(column)
                .ok()
                .and_then(|c| {
                    let col = t.columns.iter().filter(|c| c.stored.is_some()).nth(c)?;
                    Some((c, &col.ty))
                })
                .ok_or_else(|| {
                    corrupt(format!(
                        "the .wal updates column {column} of table {}, past its columns",
                        t.name
                    ))
                })?;
            // the type the path leads to: only a STRUCT's fields are updated in place (DuckDB
            // rewrites a row whose LIST, ARRAY, MAP or UNION changes as a delete and an insert)
            let mut target = ty;
            for &f in &fields {
                target = match target {
                    Type::Struct(members) => members.get(f).map(|(_, t)| t).ok_or_else(|| {
                        corrupt(format!("the .wal updates field {f} of a STRUCT, past its fields"))
                    })?,
                    other => {
                        return Err(unsupported(format!(
                            "a .wal UPDATE_TUPLE entry that updates inside a column of type {}",
                            other.name()
                        )));
                    }
                };
            }
            let is_struct = matches!(target, Type::Struct(_));
            let (total, name) = (t.end_row_id(), t.name.clone());
            let changes = Arc::make_mut(&mut t.changes);
            for (id, value) in pairs {
                let id = id as u64;
                if id >= total {
                    return Err(corrupt(format!(
                        "the .wal updates row {id} of table {name}, past its rows"
                    )));
                }
                // a mask update says which rows are NULL by its own NULL mask (its BOOLEAN bytes
                // mean nothing): it clears those, and the values' update sets the others; a
                // STRUCT's own mask, which no values' update follows, also makes rows valid
                let op = match (mask, value) {
                    (false, v) => PatchOp::Set(v),
                    (true, v) if is_struct => PatchOp::Valid(!matches!(v, Value::Null)),
                    (true, Value::Null) => PatchOp::Set(Value::Null),
                    (true, _) => continue,
                };
                let cells = changes.updated.entry(id).or_default();
                // what this change replaces whole no longer matters
                cells.retain(|(c, p)| {
                    *c != column
                        || match op {
                            PatchOp::Set(_) => !p.path.starts_with(&fields),
                            PatchOp::Valid(_) => p.path != fields || matches!(p.op, PatchOp::Set(_)),
                        }
                });
                cells.push((
                    column,
                    Patch {
                        path: fields.clone(),
                        op,
                    },
                ));
            }
        }
    }
    Ok(())
}

/// A cell's value after the `.wal`'s changes to it, in order. A STRUCT is rebuilt as a tree whose
/// NULL STRUCTs keep their fields, so that a field set while its STRUCT is NULL shows once the
/// STRUCT is made valid, whichever DuckDB logs first.
pub(crate) fn patched<'p>(value: Value, ty: &Type, patches: impl Iterator<Item = &'p Patch>) -> Value {
    let mut tree = Tree::of(value, ty);
    for p in patches {
        tree.apply(ty, &p.path, &p.op);
    }
    tree.value()
}

enum Tree {
    Leaf(Value),
    Struct {
        valid: bool,
        fields: Vec<(String, Tree)>,
    },
}

impl Tree {
    fn of(value: Value, ty: &Type) -> Tree {
        let Type::Struct(members) = ty else {
            return Tree::Leaf(value);
        };
        let (valid, mut values) = match value {
            Value::Struct(values) => (true, values.into_iter().map(|(_, v)| v).collect()),
            Value::Null => (false, Vec::new()),
            other => return Tree::Leaf(other),
        };
        values.resize(members.len(), Value::Null);
        let fields = members
            .iter()
            .zip(values)
            .map(|((name, t), v)| (name.clone(), Tree::of(v, t)))
            .collect();
        Tree::Struct { valid, fields }
    }

    fn apply(&mut self, ty: &Type, path: &[usize], op: &PatchOp) {
        match (path.split_first(), op) {
            (None, PatchOp::Set(v)) => *self = Tree::of(v.clone(), ty),
            (None, PatchOp::Valid(b)) => {
                if let Tree::Struct { valid, .. } = self {
                    *valid = *b;
                }
            }
            (Some((&f, rest)), _) => {
                if let (Tree::Struct { fields, .. }, Type::Struct(members)) = (self, ty)
                    && let (Some((_, child)), Some((_, t))) = (fields.get_mut(f), members.get(f))
                {
                    child.apply(t, rest, op);
                }
            }
        }
    }

    fn value(self) -> Value {
        match self {
            Tree::Leaf(v) => v,
            Tree::Struct { valid: false, .. } => Value::Null,
            Tree::Struct { fields, .. } => {
                Value::Struct(fields.into_iter().map(|(n, t)| (n, t.value())).collect())
            }
        }
    }
}

/// The table's layout, made from its stored columns at the first ALTER that changes them.
fn layout<'c>(columns: &[crate::catalog::ColumnInfo], changes: &'c mut Changes) -> &'c mut Layout {
    changes.layout.get_or_insert_with(|| {
        let file: Vec<Ty> = columns
            .iter()
            .filter(|c| c.stored.is_some())
            .map(|c| c.ty_full.clone())
            .collect();
        let slots = (0..file.len())
            .map(|at| Slot::File {
                at,
                casts: Vec::new(),
            })
            .collect();
        Layout { file, slots }
    })
}

/// Applies an ALTER to the catalog, and to the rows the table holds and the `.wal` added or
/// updated.
fn alter_table(db: &mut Database, schema: &str, name: &str, alter: Alter, budget: &mut Budget) -> Result<()> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    if let Alter::RenameView(new) = alter {
        let view = db
            .views
            .iter_mut()
            .find(|v| same(&v.schema, schema) && same(&v.name, name))
            .ok_or_else(|| {
                corrupt(format!(
                    "the .wal renames view {schema}.{name}, which the database does not hold"
                ))
            })?;
        view.name = new;
        return Ok(());
    }
    let i = find_table(db, schema, name).ok_or_else(|| {
        corrupt(format!(
            "the .wal alters table {schema}.{name}, which the database does not hold"
        ))
    })?;
    let t = db.tables.get_mut(i).ok_or_else(|| corrupt("a .wal table"))?;
    let column_of = |t: &TableInfo, c: &str| t.columns.iter().position(|col| same(&col.name, c));
    match alter {
        Alter::RenameView(_) => {}
        // DuckDB names the table again (USE_TABLE) before the rows a transaction changes after
        // its catalog changes
        Alter::RenameTable(new) => t.name = new,
        Alter::RenameColumn(old, new) => {
            let c = column_of(t, &old).ok_or_else(|| {
                corrupt(format!(
                    "the .wal renames column {old} of table {name}, which it does not hold"
                ))
            })?;
            if let Some(col) = t.columns.get_mut(c) {
                col.name = new;
            }
        }
        Alter::AddColumn(def, fill) => {
            let mut stored = t.columns.iter().filter(|c| c.stored.is_some()).count();
            let col = column(&def, &mut stored);
            let changes = Arc::make_mut(&mut t.changes);
            layout(&t.columns, changes).slots.push(Slot::Fill(fill.clone()));
            let added = changes.appended.iter().flatten().count();
            budget.values(added)?;
            budget.text(text_bytes(&fill).saturating_mul(added))?;
            for row in changes.appended.iter_mut().flatten() {
                row.push(fill.clone());
            }
            t.columns.push(col);
        }
        Alter::DropColumn(c, if_exists) => {
            let Some(c) = column_of(t, &c) else {
                if if_exists {
                    return Ok(());
                }
                return Err(corrupt(format!(
                    "the .wal drops column {c} of table {name}, which it does not hold"
                )));
            };
            let changes = Arc::make_mut(&mut t.changes);
            layout(&t.columns, changes);
            let col = t.columns.remove(c);
            let Some(s) = col.stored else {
                return Ok(());
            };
            for later in &mut t.columns {
                if let Some(at) = later.stored.as_mut()
                    && *at > s
                {
                    *at -= 1;
                }
            }
            if let Some(l) = changes.layout.as_mut()
                && s < l.slots.len()
            {
                l.slots.remove(s);
            }
            for row in changes.appended.iter_mut().flatten() {
                if s < row.len() {
                    row.remove(s);
                }
            }
            for cells in changes.updated.values_mut() {
                cells.retain(|(at, _)| *at != s);
                for (at, _) in cells.iter_mut() {
                    if *at > s {
                        *at -= 1;
                    }
                }
            }
        }
        Alter::ChangeType(c, to) => {
            let c = column_of(t, &c).ok_or_else(|| {
                corrupt(format!(
                    "the .wal changes the type of column {c} of table {name}, which it does not hold"
                ))
            })?;
            let col = t.columns.get(c).ok_or_else(|| corrupt("a .wal column"))?;
            let Some(s) = col.stored else {
                return Err(alter_refused("ALTER COLUMN TYPE of a generated column"));
            };
            if col.ty_full.ty == to.ty {
                return Ok(());
            }
            if !convertible(&col.ty_full.ty, &to.ty) {
                return Err(alter_refused(&format!(
                    "ALTER COLUMN TYPE from {} to {}",
                    col.ty_full.ty.name(),
                    to.ty.name()
                )));
            }
            let changes = Arc::make_mut(&mut t.changes);
            let l = layout(&t.columns, changes);
            match l.slots.get_mut(s) {
                Some(Slot::File { casts, .. }) => casts.push(to.clone()),
                Some(Slot::Fill(v)) => *v = convert(std::mem::take(v), &to)?,
                None => return Err(corrupt("a .wal column past the table's")),
            }
            for row in changes.appended.iter_mut().flatten() {
                if let Some(v) = row.get_mut(s) {
                    *v = convert(std::mem::take(v), &to)?;
                }
            }
            for cells in changes.updated.values_mut() {
                for (at, p) in cells.iter_mut() {
                    // a column whose type changes holds no STRUCT, so its changes are values
                    if *at == s
                        && let PatchOp::Set(v) = &mut p.op
                    {
                        *v = convert(std::mem::take(v), &to)?;
                    }
                }
            }
            if let Some(col) = t.columns.get_mut(c) {
                col.ty = to.ty.clone();
                col.ty_full = to;
            }
        }
    }
    Ok(())
}

fn table<'d>(db: &'d mut Database, current: &Option<(String, String)>) -> Result<&'d mut TableInfo> {
    let (s, n) = current
        .as_ref()
        .ok_or_else(|| corrupt("a .wal changes rows before naming their table"))?;
    let i = find_table(db, s, n)
        .ok_or_else(|| corrupt(format!("the .wal changes table {s}.{n}, which was dropped")))?;
    db.tables.get_mut(i).ok_or_else(|| corrupt("a .wal table"))
}

/// The kind of a framed entry (its field 100).
fn kind_of(img: &Image, body: &[u8]) -> Result<u64> {
    let mut r = MetaReader::flat(img, body);
    let mut de = De::new(&mut r);
    expect(&mut de, 100, "an entry's kind")?;
    de.varint()
}

/// Applies the log, then the checkpoint's log where DuckDB's recovery would, or nothing: on an
/// error the catalog and the tables' changes are put back as they were.
pub(crate) fn replay(db: &mut Database, wal: &[u8], checkpoint: &[u8]) -> Result<()> {
    let mut budget = Budget {
        values: MAX_VALUES,
        text: MAX_TEXT_BYTES,
    };
    let before = (db.schemas.clone(), db.tables.clone(), db.views.clone());
    let out = replay_within(db, wal, checkpoint, &mut budget);
    if out.is_err() {
        (db.schemas, db.tables, db.views) = before;
    }
    out
}

/// DuckDB's recovery of a database opened read-only (`wal_replay.cpp`, `ReplayLog`): a `.wal`
/// without a checkpoint marker is replayed and `<file>.wal.checkpoint` ignored; with a marker,
/// the log a finished checkpoint already wrote to the file is skipped, an unfinished one's is
/// replayed, and then the checkpoint's own log, which took the commits made while it ran.
fn replay_within(db: &mut Database, wal: &[u8], checkpoint: &[u8], budget: &mut Budget) -> Result<()> {
    let Some(main) = read_log(db, wal)? else {
        return Ok(());
    };
    let iteration = db.header.iteration;
    let Some(clean) = main.marker else {
        if let Some(i) = main.head.iteration
            && i != iteration
        {
            return Err(other_checkpoint(i, iteration));
        }
        return apply_log(db, main, budget);
    };
    // a finished checkpoint has moved the file on by one
    if let Some(i) = main.head.iteration
        && i != iteration
        && !(clean && i.checked_add(1) == Some(iteration))
    {
        return Err(other_checkpoint(i, iteration));
    }
    let next = read_log(db, checkpoint).map_err(in_checkpoint)?;
    if let Some(next) = &next {
        if next.marker.is_some() {
            return Err(corrupt("a .wal.checkpoint holding a checkpoint marker"));
        }
        // written for the checkpoint under way: one past the file's, or the file's once done
        if let Some(i) = next.head.iteration
            && i != iteration
            && i.checked_sub(1) != Some(iteration)
        {
            return Err(in_checkpoint(other_checkpoint(i, iteration)));
        }
    }
    if !clean {
        // DuckDB goes on to the checkpoint's log only when the `.wal` ended on the flush
        // after its marker
        let flushed = main.flushed;
        apply_log(db, main, budget)?;
        if !flushed {
            return Ok(());
        }
    }
    match next {
        Some(next) => apply_log(db, next, budget).map_err(in_checkpoint),
        None => Ok(()),
    }
}

fn other_checkpoint(log: u64, file: u64) -> crate::Error {
    corrupt(format!(
        "the .wal was written for checkpoint {log} of the database, whose file is at checkpoint {file}"
    ))
}

/// An error in `<file>.wal.checkpoint`, said so.
fn in_checkpoint(e: crate::Error) -> crate::Error {
    match e {
        crate::Error::Corrupt(m) => corrupt(format!("in the .wal.checkpoint: {m}")),
        crate::Error::Unsupported(m) => unsupported(format!("in the .wal.checkpoint: {m}")),
        other => other,
    }
}

/// A `.wal`'s version entry, its whole entries (an entry cut short ends it: a write that never
/// finished), when it ends with a checkpoint marker whether that checkpoint finished, and
/// whether its last bytes are a whole flush.
struct Log<'w> {
    head: Head,
    entries: Vec<(u64, &'w [u8])>,
    marker: Option<bool>,
    flushed: bool,
}

fn read_log<'w>(db: &Database, wal: &'w [u8]) -> Result<Option<Log<'w>>> {
    if wal.is_empty() {
        return Ok(None);
    }
    // the version entry, then entries framed as {u64 size, u64 checksum, bytes}
    let (head, mut at) = {
        let mut r = MetaReader::flat(&db.img, wal);
        let head = head(&mut De::new(&mut r))?;
        (head, r.position())
    };
    match head.version {
        WAL_VERSION => {}
        3 => return Err(unsupported("an encrypted .wal")),
        v => {
            return Err(unsupported(format!(
                "a .wal of version {v} (BIcraft replays version {WAL_VERSION})"
            )));
        }
    }
    if head
        .identifier
        .as_deref()
        .is_some_and(|id| id != db.header.identifier)
    {
        return Err(corrupt("the .wal belongs to another database file"));
    }
    let mut entries: Vec<(u64, &[u8])> = Vec::new();
    while let (Some(size), Some(sum)) = (le_u64(wal, at), le_u64(wal, at + 8)) {
        let Some(body) = usize::try_from(size)
            .ok()
            .and_then(|size| wal.get(at + 16..(at + 16).checked_add(size)?))
        else {
            break;
        };
        if wal_checksum(body) != sum {
            return Err(corrupt(format!(
                "the checksum of the .wal entry at byte {at} does not match"
            )));
        }
        entries.push((kind_of(&db.img, body)?, body));
        at += 16 + body.len();
    }
    let flushed = at == wal.len() && entries.last().is_some_and(|(k, _)| *k == FLUSH);
    // DuckDB writes the marker of a checkpoint it starts, then a flush: only that flush, ending
    // the log, or an entry cut short may follow
    let marker = entries.iter().position(|(k, _)| *k == CHECKPOINT);
    let marker = match marker {
        None => None,
        Some(m) => {
            let last = entries.len().saturating_sub(1);
            if m != last && !(m + 1 == last && flushed) {
                return Err(corrupt("a .wal checkpoint marker before the end of the log"));
            }
            let body = entries.get(m).map(|(_, b)| *b).unwrap_or_default();
            let mut r = MetaReader::flat(&db.img, body);
            let mut de = De::new(&mut r);
            expect(&mut de, 100, "an entry's kind")?;
            de.varint()?;
            expect(&mut de, 101, "a checkpoint's catalog")?;
            // finished when the file's catalog is the one it wrote
            Some(de.object(C::MetaBlockPointer)?.fu(100) == db.header.meta_block)
        }
    };
    Ok(Some(Log {
        head,
        entries,
        marker,
        flushed,
    }))
}

/// Applies the transactions a log committed.
fn apply_log(db: &mut Database, log: Log, budget: &mut Budget) -> Result<()> {
    if log.entries.iter().any(|(k, _)| *k == 29) {
        db.img.extend_to_file();
    }
    let mut current = None;
    let mut pending: Vec<(u64, &[u8])> = Vec::new();
    for (kind, body) in log.entries {
        match kind {
            // each flush commits the entries before it; those after the last never committed
            FLUSH => {
                for (kind, body) in pending.drain(..) {
                    let op = {
                        let mut r = MetaReader::flat(&db.img, body);
                        let mut de = De::new(&mut r);
                        expect(&mut de, 100, "an entry's kind")?;
                        de.varint()?;
                        read_op(&db.img, &mut de, kind, body, budget)?
                    };
                    apply(db, op, &mut current, budget)?;
                }
            }
            VERSION => return Err(corrupt("a second .wal version entry")),
            // the marker read above
            CHECKPOINT => {}
            _ => pending.push((kind, body)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_struct_made_valid_shows_the_fields_set_while_it_was_null() {
        // DuckDB logs a STRUCT's own NULL mask before its fields within a row; applied in the
        // other order, the fields set while the STRUCT was NULL still show once it is valid
        let ty = Type::Struct(vec![
            ("a".into(), Type::Integer),
            ("b".into(), Type::Struct(vec![("x".into(), Type::Varchar)])),
        ]);
        let patch = |path: Vec<usize>, op| Patch { path, op };
        let patches = [
            patch(vec![0], PatchOp::Set(Value::Int(1))),
            patch(vec![1, 0], PatchOp::Set(Value::Text("t".into()))),
            patch(vec![1], PatchOp::Valid(true)),
            patch(vec![], PatchOp::Valid(true)),
        ];
        let b = Value::Struct(vec![("x".into(), Value::Text("t".into()))]);
        assert_eq!(
            patched(Value::Null, &ty, patches.iter()),
            Value::Struct(vec![("a".into(), Value::Int(1)), ("b".into(), b)])
        );
        // a STRUCT made NULL hides them, and one whose own mask the log does not change stays
        // NULL, as DuckDB keeps it
        let null = [patch(vec![], PatchOp::Valid(false))];
        assert_eq!(
            patched(Value::Null, &ty, patches.iter().chain(&null)),
            Value::Null
        );
        assert_eq!(patched(Value::Null, &ty, patches.iter().take(2)), Value::Null);
    }

    #[test]
    fn the_checksum_hashes_the_bytes_past_the_last_word() {
        // a whole word: the block checksum alone
        assert_eq!(wal_checksum(&[0; 8]), 5381);
        // each byte past the last word changes the checksum
        let base = wal_checksum(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_ne!(base, wal_checksum(&[1, 2, 3, 4, 5, 6, 7, 8, 10]));
        assert_ne!(base, wal_checksum(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 0]));
    }

    fn gunzip(gz: &[u8]) -> Vec<u8> {
        miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap()
    }

    #[test]
    fn row_groups_a_log_names_count_against_its_budget() {
        // the fixture's table bulk: 5,000 rows of a BIGINT and a 6-byte text, written to the
        // file as row groups; the log's other entries hold far fewer values and bytes
        let db = gunzip(include_bytes!("../tests/fixtures/wal.duckdb.gz"));
        let wal = gunzip(include_bytes!("../tests/fixtures/wal.duckdb.wal.gz"));
        let replay = |values, text| {
            let mut db = Database::open(db.clone()).unwrap();
            replay_within(&mut db, &wal, &[], &mut Budget { values, text })
        };
        assert!(replay(MAX_VALUES, MAX_TEXT_BYTES).is_ok());
        for (values, text) in [(9_999, MAX_TEXT_BYTES), (MAX_VALUES, 29_999)] {
            let Err(crate::Error::Unsupported(why)) = replay(values, text) else {
                panic!("a log past its budget is refused");
            };
            assert!(why.contains("CHECKPOINT"), "{why}");
        }
    }
}

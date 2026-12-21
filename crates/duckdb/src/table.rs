//! A table's data: its statistics, its row groups, each column's segments and NULL mask, and
//! the rows deleted since (docs/formats/duckdb.md, *Table data*). Rows come out one row group
//! at a time, with the changes a replayed `.wal` made applied.
//!
//! Role: parse duckdb table

use std::collections::VecDeque;
use std::sync::Arc;

use crate::block::{Image, MetaReader, VECTOR_SIZE};
use crate::catalog::TableInfo;
use crate::compress::{self, Segment};
use crate::serial::{C, De, K, Node};
use crate::value::{Phys, Ty, Type, Value, string_cell};
use crate::wal::{Changes, Slot, convert, patched, text_bytes};
use crate::{MAX_ROW_GROUP_ROWS, Result, corrupt, unsupported};

/// The most text one column of one row group may decode to.
const MAX_TEXT_BYTES: usize = 256 << 20;
/// The most values one column of one row group may decode to, a nested column's elements and
/// fields included.
const MAX_VALUES: usize = 1 << 24;

/// What a segment's statistics say.
struct Stats {
    has_null: bool,
    /// The smallest value, as a raw bit pattern (Constant segments repeat it).
    min: Option<u128>,
}

/// A segment as a data pointer describes it.
struct Pointer {
    count: u64,
    block: i64,
    offset: u64,
    compression: u64,
    stats: Stats,
}

/// A raw fixed-size value read from a varint or raw float, masked to its width.
fn phys_value(de: &mut De, phys: Phys) -> Result<u128> {
    let size = phys.size().unwrap_or(16);
    let mask = if size >= 16 {
        u128::MAX
    } else {
        (1u128 << (size * 8)) - 1
    };
    Ok(match phys {
        Phys::Bool => u128::from(de.r.u8()?),
        Phys::I8 | Phys::I16 | Phys::I32 | Phys::I64 => (i128::from(de.svarint()?) as u128) & mask,
        Phys::U8 | Phys::U16 | Phys::U32 | Phys::U64 => u128::from(de.varint()?) & mask,
        Phys::I128 => {
            let upper = de.svarint()?;
            let lower = de.varint()?;
            ((i128::from(upper) << 64) as u128) | u128::from(lower)
        }
        Phys::U128 => {
            let upper = de.varint()?;
            let lower = de.varint()?;
            (u128::from(upper) << 64) | u128::from(lower)
        }
        Phys::F32 => u128::from(de.r.u32()?),
        Phys::F64 => u128::from(de.r.u64()?),
        _ => return Err(corrupt("a numeric statistic of a non-numeric type")),
    })
}

fn unknown(id: u16, what: &str) -> crate::Error {
    unsupported(format!("field {id} of {what} (a newer DuckDB feature)"))
}

/// BaseStatistics: {100 has_null, 101 has_no_null, 102 distinct count, 103 typed statistics}.
/// `ty` is `None` for a NULL mask, whose statistics have no typed part.
fn stats(de: &mut De, ty: Option<&Ty>, depth: u32) -> Result<Stats> {
    if depth > 64 {
        return Err(corrupt("statistics nest too deeply"));
    }
    let mut out = Stats {
        has_null: false,
        min: None,
    };
    while let Some(id) = de.field_id()? {
        match id {
            100 => out.has_null = de.r.u8()? != 0,
            101 => {
                de.r.u8()?;
            }
            102 => {
                de.varint()?;
            }
            103 => typed_stats(de, ty, &mut out, depth)?,
            _ => return Err(unknown(id, "column statistics")),
        }
    }
    Ok(out)
}

fn typed_stats(de: &mut De, ty: Option<&Ty>, out: &mut Stats, depth: u32) -> Result<()> {
    let phys = ty.map(|t| t.phys);
    while let Some(id) = de.field_id()? {
        match (phys, id) {
            // numeric: 200 holds the minimum, 201 the maximum, each {100 has_value, 101 value}
            (Some(p), 200 | 201) if p.is_numeric() => {
                while let Some(f) = de.field_id()? {
                    match f {
                        100 => {
                            de.r.u8()?;
                        }
                        101 => {
                            let v = phys_value(de, p)?;
                            if id == 200 {
                                out.min = Some(v);
                            }
                        }
                        _ => return Err(unknown(f, "a numeric statistic")),
                    }
                }
            }
            (Some(Phys::Varchar | Phys::Geometry), 200 | 201) => {
                let n = de.varint()?;
                de.r.bytes(n)?;
            }
            (Some(Phys::Varchar | Phys::Geometry), 202 | 203) => {
                de.r.u8()?;
            }
            (Some(Phys::Varchar | Phys::Geometry), 204) => {
                de.varint()?;
            }
            (Some(Phys::List | Phys::Array), 200) => {
                let child = ty.and_then(|t| t.children.first());
                stats(de, child, depth + 1)?;
            }
            (Some(Phys::Struct), 200) => {
                let n = de.varint()?;
                let children = ty.map(|t| t.children.as_slice()).unwrap_or_default();
                for i in 0..n {
                    let child = usize::try_from(i).ok().and_then(|i| children.get(i));
                    if child.is_none() {
                        return Err(corrupt("statistics for more struct fields than the type has"));
                    }
                    stats(de, child, depth + 1)?;
                }
            }
            // GEOMETRY from serialization version 7 (`geometry_stats.cpp`): its extent, eight
            // doubles, then the kinds of geometry it holds and its flags, as varints
            (Some(Phys::Geometry), 300) => {
                while let Some(f) = de.field_id()? {
                    match f {
                        101..=108 => {
                            de.r.u64()?;
                        }
                        _ => return Err(unknown(f, "a geometry's extent")),
                    }
                }
            }
            (Some(Phys::Geometry), 301) => {
                while let Some(f) = de.field_id()? {
                    match f {
                        101..=104 => {
                            de.varint()?;
                        }
                        _ => return Err(unknown(f, "a geometry's kinds")),
                    }
                }
            }
            (Some(Phys::Geometry), 302) => {
                de.varint()?;
            }
            (Some(Phys::Other), _) => return Err(unsupported("statistics of this column's type")),
            _ => return Err(unknown(id, "typed column statistics")),
        }
    }
    Ok(())
}

/// The table's statistics, which come before its row groups: one entry per stored column, then
/// an optional sample. Only their length matters here.
fn skip_table_stats(de: &mut De, stored: &[&Ty]) -> Result<()> {
    while let Some(id) = de.field_id()? {
        match id {
            100 => {
                let n = de.varint()?;
                if usize::try_from(n).ok() != Some(stored.len()) {
                    return Err(corrupt(
                        "statistics for a different number of columns than the table has",
                    ));
                }
                for ty in stored {
                    if de.r.u8()? == 0 {
                        continue;
                    }
                    while let Some(f) = de.field_id()? {
                        match f {
                            100 => {
                                stats(de, Some(ty), 0)?;
                            }
                            101 => {
                                de.read(K::P(&K::O(C::Distinct)))?;
                            }
                            _ => return Err(unknown(f, "column statistics")),
                        }
                    }
                }
            }
            101 => {
                de.read(K::P(&K::O(C::TableSample)))?;
            }
            _ => return Err(unknown(id, "table statistics")),
        }
    }
    Ok(())
}

/// DataPointer: {100 row start, 101 rows, 102 block pointer, 103 compression, 104 statistics,
/// 105 segment state}.
fn pointer(de: &mut De, ty: Option<&Ty>) -> Result<Pointer> {
    let mut p = Pointer {
        count: 0,
        block: -1,
        offset: 0,
        compression: 0,
        stats: Stats {
            has_null: false,
            min: None,
        },
    };
    while let Some(id) = de.field_id()? {
        match id {
            100 => {
                de.varint()?;
            }
            101 => p.count = de.varint()?,
            102 => {
                let bp = de.object(C::BlockPointer)?;
                p.block = bp.field(100).and_then(Node::i).unwrap_or(-1);
                p.offset = bp.fu(101);
            }
            103 => p.compression = de.varint()?,
            104 => p.stats = stats(de, ty, 0)?,
            105 => {
                if de.r.u8()? != 0 {
                    // uncompressed strings list their overflow blocks; reading follows the chain
                    while let Some(f) = de.field_id()? {
                        match f {
                            1 => {
                                de.read(K::L(&K::I))?;
                            }
                            _ => return Err(unknown(f, "a segment's state")),
                        }
                    }
                }
            }
            _ => return Err(unknown(id, "a segment pointer")),
        }
    }
    Ok(p)
}

/// A column's stored parts: its segments, its NULL mask's segments, and its children's (a
/// LIST's, MAP's or ARRAY's elements, a STRUCT's or UNION's fields).
pub(crate) struct ColumnData {
    data: Vec<Pointer>,
    validity: Vec<Pointer>,
    children: Vec<ColumnData>,
}

/// PersistentColumnData: {99 extra data, 100 segments, 101 the NULL mask's column data, 102 a
/// LIST's or ARRAY's element column, or a STRUCT's field columns}. `ty` is `None` for a NULL
/// mask.
pub(crate) fn column_data(de: &mut De, ty: Option<&Ty>, what: &str, depth: u32) -> Result<ColumnData> {
    if depth > 64 {
        return Err(corrupt("column data nests too deeply"));
    }
    let mut out = ColumnData {
        data: Vec::new(),
        validity: Vec::new(),
        children: Vec::new(),
    };
    while let Some(id) = de.field_id()? {
        match id {
            99 => {
                if de.r.u8()? != 0 {
                    return Err(unsupported(format!("extra column data in {what}")));
                }
            }
            100 => {
                let n = de.varint()?;
                for _ in 0..n {
                    out.data.push(pointer(de, ty)?);
                }
            }
            101 => out.validity = column_data(de, None, what, depth + 1)?.data,
            102 => match ty {
                Some(
                    t @ Ty {
                        phys: Phys::List | Phys::Array,
                        ..
                    },
                ) => {
                    let child = t
                        .children
                        .first()
                        .ok_or_else(|| corrupt(format!("the elements of {what} without their type")))?;
                    out.children.push(column_data(de, Some(child), what, depth + 1)?);
                }
                Some(
                    t @ Ty {
                        phys: Phys::Struct, ..
                    },
                ) => {
                    let n = de.varint()?;
                    if usize::try_from(n).ok() != Some(t.children.len()) {
                        return Err(corrupt(format!(
                            "{what} stores {n} fields where its type has {}",
                            t.children.len()
                        )));
                    }
                    for child in &t.children {
                        out.children.push(column_data(de, Some(child), what, depth + 1)?);
                    }
                }
                _ => return Err(unknown(id, "column data")),
            },
            _ => return Err(unknown(id, "column data")),
        }
    }
    Ok(out)
}

/// The rows of one row group that were deleted, from its delete information.
fn deleted_rows(img: &Image, at: &Node, rows: usize) -> Result<Vec<bool>> {
    let mut deleted = vec![false; rows];
    let ptr = at.fu(100);
    if ptr == u64::MAX {
        return Ok(deleted);
    }
    let mut r = MetaReader::new(img, ptr, at.fu(101))?;
    let chunks = r.u64()?;
    let vector = usize::try_from(VECTOR_SIZE).unwrap_or(2048);
    if chunks > MAX_ROW_GROUP_ROWS / VECTOR_SIZE + 1 {
        return Err(corrupt("more deletion entries than a row group has vectors"));
    }
    let set = |row: usize, deleted: &mut Vec<bool>| {
        if let Some(d) = deleted.get_mut(row) {
            *d = true;
        }
    };
    for _ in 0..chunks {
        let index = usize::try_from(r.u64()?).map_err(|_| corrupt("a deletion entry"))?;
        let base = index
            .checked_mul(vector)
            .filter(|b| *b < rows.max(1))
            .ok_or_else(|| corrupt("a deletion entry past its row group"))?;
        match r.u8()? {
            // the whole vector
            0 => {
                r.u64()?;
                for i in 0..vector {
                    set(base + i, &mut deleted);
                }
            }
            // some rows: a mask where set means deleted
            1 => {
                r.u64()?;
                match r.u8()? {
                    0 => {
                        let mut mask = vec![0u8; vector / 8];
                        r.read(&mut mask)?;
                        for (i, byte) in mask.iter().enumerate() {
                            for bit in 0..8 {
                                if byte >> bit & 1 == 1 {
                                    set(base + i * 8 + bit, &mut deleted);
                                }
                            }
                        }
                    }
                    flag @ (1 | 2) => {
                        let n = r.u32()?;
                        if n as usize > vector {
                            return Err(corrupt("a deletion list longer than its vector"));
                        }
                        let mut listed = vec![false; vector];
                        for _ in 0..n {
                            let i = usize::from(r.u16()?);
                            if let Some(l) = listed.get_mut(i) {
                                *l = true;
                            }
                        }
                        for (i, l) in listed.iter().enumerate() {
                            // 1: the listed rows are deleted; 2: all but the listed rows are
                            if *l == (flag == 1) {
                                set(base + i, &mut deleted);
                            }
                        }
                    }
                    f => return Err(corrupt(format!("a deletion mask of kind {f}"))),
                }
            }
            // nothing deleted
            2 => {}
            t => return Err(corrupt(format!("a deletion entry of kind {t}"))),
        }
    }
    Ok(deleted)
}

/// The largest offset from UTC a TIME WITH TIME ZONE holds, in seconds: 15:59:59.
const TIME_TZ_MAX_OFFSET: i32 = 16 * 60 * 60 - 1;

fn sign_extend(raw: u128, size: usize) -> i128 {
    let shift = 128 - 8 * size as u32;
    ((raw << shift) as i128) >> shift
}

pub(crate) fn cell(ty: &Ty, raw: u128, what: &str) -> Result<Value> {
    let size = ty.phys.size().unwrap_or(16);
    let signed = sign_extend(raw, size);
    let infinite_or = |v: i64, scaled: i64| {
        if v == i64::MAX || v == -i64::MAX {
            v
        } else {
            scaled
        }
    };
    Ok(match &ty.ty {
        Type::Boolean => Value::Bool(raw != 0),
        Type::TinyInt | Type::SmallInt | Type::Integer | Type::BigInt => Value::Int(signed as i64),
        Type::HugeInt => Value::Int128(raw as i128),
        Type::UTinyInt | Type::USmallInt | Type::UInteger | Type::UBigInt => Value::UInt(raw as u64),
        Type::UHugeInt => Value::UInt128(raw),
        Type::Float => Value::Float(f32::from_bits(raw as u32)),
        Type::Double => Value::Double(f64::from_bits(raw as u64)),
        Type::Decimal { scale, .. } => Value::Decimal {
            value: signed,
            scale: *scale,
        },
        Type::Date => Value::Date(signed as i32),
        Type::Time => Value::Time(signed as i64),
        Type::TimeNs => Value::TimeNs(signed as i64),
        // the time in its top 40 bits, then 15:59:59 minus the offset (`dtime_tz_t`)
        Type::TimeTz => Value::TimeTz {
            micros: (raw as u64 >> 24) as i64,
            offset: TIME_TZ_MAX_OFFSET - (raw as u64 & 0x00FF_FFFF) as i32,
        },
        Type::Timestamp => {
            let v = signed as i64;
            // ±infinity stay as written
            Value::Timestamp(infinite_or(v, v.saturating_mul(ty.scale_to_us)))
        }
        Type::TimestampTz => Value::TimestampTz(signed as i64),
        Type::TimestampNs => Value::TimestampNs(signed as i64),
        // months, days, then microseconds
        Type::Interval => Value::Interval {
            months: raw as u32 as i32,
            days: (raw >> 32) as u32 as i32,
            micros: (raw >> 64) as u64 as i64,
        },
        // DuckDB flips the top bit so that UUIDs sort as signed 128-bit integers (`uuid.cpp`)
        Type::Uuid => Value::Uuid(raw ^ (1u128 << 127)),
        Type::Enum(values) => {
            let text = usize::try_from(raw)
                .ok()
                .and_then(|i| values.get(i))
                .ok_or_else(|| {
                    corrupt(format!(
                        "an ENUM value {raw} past the {} values of {what}",
                        values.len()
                    ))
                })?;
            Value::Text(text.clone())
        }
        Type::Varchar
        | Type::Blob
        | Type::Bit
        | Type::BigNum
        | Type::List(_)
        | Type::Array(..)
        | Type::Struct(_)
        | Type::Map(..)
        | Type::Union(_)
        | Type::Unsupported(_) => Value::Null,
    })
}

/// What one column of one row group may still decode to: the values (nested ones included) and
/// the bytes of text.
struct Budget {
    values: usize,
    text: usize,
}

/// A MAP entry, stored as STRUCT(key, value).
pub(crate) fn map_entry(entry: Value) -> (Value, Value) {
    match entry {
        Value::Struct(fields) => {
            let mut it = fields.into_iter().map(|(_, v)| v);
            let key = it.next().unwrap_or_default();
            (key, it.next().unwrap_or_default())
        }
        _ => (Value::Null, Value::Null),
    }
}

/// The `rows` values of a column a `.wal` names in a row group it wrote to the file.
pub(crate) fn decode_column(
    img: &Image,
    data: &ColumnData,
    ty: &Ty,
    what: &str,
    rows: usize,
) -> Result<Vec<Value>> {
    let reader = Rows {
        img,
        r: MetaReader::empty(img),
        columns: Vec::new(),
        stored: 0,
        groups_left: 0,
        ready: VecDeque::new(),
        changes: Arc::default(),
        next_id: 0,
        appended: 0,
        base: 0,
    };
    let mut budget = Budget {
        values: MAX_VALUES,
        text: MAX_TEXT_BYTES,
    };
    reader.values(data, ty, what, rows, &mut budget, 0)
}

/// A requested column: its position among the table's stored columns (the `.wal`'s rows and
/// updates use it) and where its values come from in the file.
struct Wanted {
    name: String,
    stored: usize,
    /// The column's type now, after the `.wal`'s ALTER statements.
    ty: Type,
    source: Source,
}

enum Source {
    /// The file's stored column `at`, read as `ty`, then converted to each of `casts` in turn
    /// (the type changes a `.wal` made).
    File { at: usize, ty: Ty, casts: Vec<Ty> },
    /// The value a column a `.wal` added has in every row of the file.
    Fill(Value),
}

/// The rows of a table, read one row group at a time, then the rows a `.wal` added.
pub struct Rows<'a> {
    img: &'a Image,
    r: MetaReader<'a>,
    columns: Vec<Wanted>,
    stored: usize,
    groups_left: u64,
    ready: VecDeque<Vec<Value>>,
    /// The rows a `.wal` deleted, updated or added.
    changes: Arc<Changes>,
    /// The row id of the next row read from the file.
    next_id: u64,
    /// The next added row to yield.
    appended: usize,
    /// The row id of the first added row.
    base: u64,
}

impl<'a> Rows<'a> {
    pub(crate) fn open(img: &'a Image, table: &TableInfo, columns: &[usize]) -> Result<Rows<'a>> {
        let mut wanted = Vec::new();
        for &c in columns {
            let col = table
                .columns
                .get(c)
                .ok_or_else(|| corrupt(format!("column {c} is not in table {}", table.name)))?;
            if let Some(why) = &col.unsupported {
                return Err(unsupported(why.clone()));
            }
            let at = col
                .stored
                .ok_or_else(|| unsupported(format!("generated column {}", col.name)))?;
            // the file's own column, unless a `.wal` changed the table's columns
            let source = match table.changes.layout.as_ref() {
                None => Source::File {
                    at,
                    ty: col.ty_full.clone(),
                    casts: Vec::new(),
                },
                Some(layout) => match layout.slots.get(at) {
                    Some(Slot::File { at, casts }) => Source::File {
                        at: *at,
                        ty: layout
                            .file
                            .get(*at)
                            .cloned()
                            .ok_or_else(|| corrupt("a .wal column past the file's"))?,
                        casts: casts.clone(),
                    },
                    Some(Slot::Fill(v)) => Source::Fill(v.clone()),
                    None => return Err(corrupt("a .wal column past the table's")),
                },
            };
            wanted.push(Wanted {
                name: col.name.clone(),
                stored: at,
                ty: col.ty.clone(),
                source,
            });
        }
        let stored: Vec<&Ty> = match table.changes.layout.as_ref() {
            Some(layout) => layout.file.iter().collect(),
            None => table
                .columns
                .iter()
                .filter(|c| c.stored.is_some())
                .map(|c| &c.ty_full)
                .collect(),
        };
        let base = table.rows.saturating_sub(table.changes.appended.len() as u64);
        let (ptr, offset) = table.pointer;
        if ptr == u64::MAX {
            // a table that never held rows
            return Ok(Rows {
                img,
                r: MetaReader::empty(img),
                columns: wanted,
                stored: stored.len(),
                groups_left: 0,
                ready: VecDeque::new(),
                changes: table.changes.clone(),
                next_id: 0,
                appended: 0,
                base,
            });
        }
        let mut r = MetaReader::new(img, ptr, offset)?;
        let groups = {
            let mut de = De::new(&mut r);
            skip_table_stats(&mut de, &stored)?;
            r.u64()?
        };
        if groups > 1 << 24 {
            return Err(corrupt(format!("{groups} row groups")));
        }
        Ok(Rows {
            img,
            r,
            columns: wanted,
            stored: stored.len(),
            groups_left: groups,
            ready: VecDeque::new(),
            changes: table.changes.clone(),
            next_id: 0,
            appended: 0,
            base,
        })
    }

    fn next_group(&mut self) -> Result<()> {
        self.groups_left -= 1;
        let group = De::new(&mut self.r).object(C::RowGroup)?;
        let count = group.fu(101);
        if count > MAX_ROW_GROUP_ROWS {
            return Err(corrupt(format!("a row group of {count} rows")));
        }
        let rows = usize::try_from(count).map_err(|_| corrupt("a row group size"))?;
        let pointers = group.fl(102);
        if pointers.len() != self.stored {
            return Err(corrupt(
                "a row group with a different number of columns than its table",
            ));
        }
        let deleted = match group.fl(103).first() {
            Some(at) => deleted_rows(self.img, at, rows)?,
            None => vec![false; rows],
        };
        let mut cols: Vec<Vec<Value>> = Vec::with_capacity(self.columns.len());
        for w in &self.columns {
            match &w.source {
                Source::File { at, ty, casts } => {
                    let p = pointers.get(*at).ok_or_else(|| corrupt("a column pointer"))?;
                    let mut values = self.column(p, ty, &w.name, rows)?;
                    for to in casts {
                        for v in &mut values {
                            *v = convert(std::mem::take(v), to)?;
                        }
                    }
                    cols.push(values);
                }
                Source::Fill(v) => {
                    if text_bytes(v).saturating_mul(rows) > MAX_TEXT_BYTES {
                        return Err(corrupt(format!(
                            "column {} added by the .wal decodes to more text than BIcraft reads in a row group",
                            w.name
                        )));
                    }
                    cols.push(vec![v.clone(); rows]);
                }
            }
        }
        for row in 0..rows {
            let id = self.next_id + row as u64;
            if deleted.get(row).copied().unwrap_or(false) || self.changes.deleted.contains(&id) {
                continue;
            }
            let out = cols
                .iter_mut()
                .map(|col| col.get_mut(row).map(std::mem::take).unwrap_or(Value::Null))
                .collect();
            self.ready.push_back(self.updated(id, out));
        }
        self.next_id += rows as u64;
        Ok(())
    }

    /// A row's wanted cells with the `.wal`'s updates to them applied.
    fn updated(&self, id: u64, mut out: Vec<Value>) -> Vec<Value> {
        if let Some(updates) = self.changes.updated.get(&id) {
            for (cell, w) in out.iter_mut().zip(&self.columns) {
                let mut mine = updates
                    .iter()
                    .filter(|(stored, _)| *stored == w.stored)
                    .map(|(_, p)| p)
                    .peekable();
                if mine.peek().is_some() {
                    *cell = patched(std::mem::take(cell), &w.ty, mine);
                }
            }
        }
        out
    }

    fn column(&self, at: &Node, ty: &Ty, name: &str, rows: usize) -> Result<Vec<Value>> {
        let what = format!("column {name}");
        let mut r = MetaReader::new(self.img, at.fu(100), at.fu(101))?;
        let data = column_data(&mut De::new(&mut r), Some(ty), &what, 0)?;
        let mut budget = Budget {
            values: MAX_VALUES,
            text: MAX_TEXT_BYTES,
        };
        self.values(&data, ty, &what, rows, &mut budget, 0)
    }

    /// The `rows` values of a column (or of a nested column's elements or fields), NULL where
    /// its mask says so.
    fn values(
        &self,
        data: &ColumnData,
        ty: &Ty,
        what: &str,
        rows: usize,
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Value>> {
        if depth > 64 {
            return Err(corrupt("column data nests too deeply"));
        }
        budget.values = budget.values.checked_sub(rows).ok_or_else(|| {
            unsupported(format!(
                "{what} holds more values in one row group than BIcraft reads at once"
            ))
        })?;
        let valid = self.validity(&data.validity, what, rows)?;
        let values = match ty.phys {
            Phys::List => self.lists(data, ty, what, &valid, budget, depth)?,
            Phys::Array => self.arrays(data, ty, what, &valid, budget, depth)?,
            Phys::Struct => self.structs(data, ty, what, &valid, budget, depth)?,
            _ => self.flat(&data.data, ty, what, &valid, budget)?,
        };
        if values.len() != rows {
            return Err(corrupt(format!(
                "{what} holds {} values where {rows} are expected",
                values.len()
            )));
        }
        Ok(values)
    }

    /// Which of `rows` rows hold a value; all of them when the column has no NULL mask.
    fn validity(&self, pointers: &[Pointer], what: &str, rows: usize) -> Result<Vec<bool>> {
        if pointers.is_empty() {
            return Ok(vec![true; rows]);
        }
        let mut valid = Vec::with_capacity(rows);
        for p in pointers {
            let seg = self.segment(p, rows, valid.len())?;
            valid.extend(compress::validity(&seg, p.stats.has_null, what)?);
        }
        if valid.len() != rows {
            return Err(corrupt(format!(
                "the NULL mask of {what} covers {} rows of {rows}",
                valid.len()
            )));
        }
        Ok(valid)
    }

    /// Fixed-size values as raw bit patterns, from a column's segments.
    fn raw(&self, pointers: &[Pointer], phys: Phys, what: &str, rows: usize) -> Result<Vec<u128>> {
        let mut out = Vec::with_capacity(rows);
        for p in pointers {
            let seg = self.segment(p, rows, out.len())?;
            out.extend(compress::fixed(&seg, phys, p.stats.min, what)?);
        }
        Ok(out)
    }

    /// A column of strings or of fixed-size values.
    fn flat(
        &self,
        pointers: &[Pointer],
        ty: &Ty,
        what: &str,
        valid: &[bool],
        budget: &mut Budget,
    ) -> Result<Vec<Value>> {
        let rows = valid.len();
        let mut values: Vec<Value> = Vec::with_capacity(rows);
        if ty.phys == Phys::Varchar {
            for p in pointers {
                let seg = self.segment(p, rows, values.len())?;
                for s in compress::strings(&seg, what, &mut budget.text)? {
                    let s = match s {
                        Some(s) if valid.get(values.len()).copied().unwrap_or(true) => s,
                        _ => {
                            values.push(Value::Null);
                            continue;
                        }
                    };
                    values.push(string_cell(&ty.ty, s, what, &mut budget.text)?);
                }
            }
        } else {
            for (i, raw) in self.raw(pointers, ty.phys, what, rows)?.into_iter().enumerate() {
                values.push(if valid.get(i).copied().unwrap_or(true) {
                    cell(ty, raw, what)?
                } else {
                    Value::Null
                });
            }
        }
        Ok(values)
    }

    /// LIST and MAP values: per row the end of its elements in the element column, then the
    /// elements (`list_column_data.cpp`). A MAP's elements are STRUCT(key, value) entries.
    fn lists(
        &self,
        data: &ColumnData,
        ty: &Ty,
        what: &str,
        valid: &[bool],
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Value>> {
        let rows = valid.len();
        let ends = self.raw(&data.data, Phys::U64, what, rows)?;
        let total = ends.last().copied().unwrap_or(0);
        let total = usize::try_from(total)
            .ok()
            .filter(|&t| t <= budget.values)
            .ok_or_else(|| {
                unsupported(format!(
                    "{what} holds more values in one row group than BIcraft reads at once"
                ))
            })?;
        let (child, child_ty) = data
            .children
            .first()
            .zip(ty.children.first())
            .ok_or_else(|| corrupt(format!("the elements of {what} are missing")))?;
        let mut elements = self
            .values(child, child_ty, what, total, budget, depth + 1)?
            .into_iter();
        let is_map = matches!(ty.ty, Type::Map(..));
        let mut out = Vec::with_capacity(rows);
        let mut start = 0u128;
        for (row, &end) in ends.iter().enumerate() {
            let n = end
                .checked_sub(start)
                .and_then(|n| usize::try_from(n).ok())
                .ok_or_else(|| corrupt(format!("the list ends of {what} go backwards")))?;
            start = end;
            let items: Vec<Value> = elements.by_ref().take(n).collect();
            out.push(if !valid.get(row).copied().unwrap_or(true) {
                Value::Null
            } else if is_map {
                Value::Map(items.into_iter().map(map_entry).collect())
            } else {
                Value::List(items)
            });
        }
        Ok(out)
    }

    /// ARRAY values: `size` elements per row, NULL rows included.
    fn arrays(
        &self,
        data: &ColumnData,
        ty: &Ty,
        what: &str,
        valid: &[bool],
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Value>> {
        let rows = valid.len();
        let Type::Array(_, size) = ty.ty else {
            return Err(corrupt(format!("{what} is not an ARRAY")));
        };
        let size = usize::try_from(size).map_err(|_| corrupt("an ARRAY size"))?;
        let total = rows
            .checked_mul(size)
            .filter(|&t| t <= budget.values)
            .ok_or_else(|| {
                unsupported(format!(
                    "{what} holds more values in one row group than BIcraft reads at once"
                ))
            })?;
        let (child, child_ty) = data
            .children
            .first()
            .zip(ty.children.first())
            .ok_or_else(|| corrupt(format!("the elements of {what} are missing")))?;
        let mut elements = self
            .values(child, child_ty, what, total, budget, depth + 1)?
            .into_iter();
        Ok(valid
            .iter()
            .map(|&ok| {
                let items: Vec<Value> = elements.by_ref().take(size).collect();
                if ok { Value::List(items) } else { Value::Null }
            })
            .collect())
    }

    /// STRUCT values, one field column each; a UNION's first field is its tag, and its value
    /// the member the tag names.
    fn structs(
        &self,
        data: &ColumnData,
        ty: &Ty,
        what: &str,
        valid: &[bool],
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Value>> {
        let rows = valid.len();
        if data.children.len() != ty.children.len() {
            return Err(corrupt(format!("the fields of {what} are missing")));
        }
        let mut fields = Vec::with_capacity(ty.children.len());
        for (child, child_ty) in data.children.iter().zip(&ty.children) {
            fields.push(
                self.values(child, child_ty, what, rows, budget, depth + 1)?
                    .into_iter(),
            );
        }
        let mut out = Vec::with_capacity(rows);
        for &ok in valid {
            let mut row: Vec<Value> = fields.iter_mut().map(|f| f.next().unwrap_or_default()).collect();
            out.push(match &ty.ty {
                _ if !ok => Value::Null,
                Type::Struct(names) => Value::Struct(names.iter().map(|(n, _)| n.clone()).zip(row).collect()),
                Type::Union(_) => {
                    let member = match row.first() {
                        Some(Value::UInt(tag)) => usize::try_from(*tag).ok().and_then(|t| t.checked_add(1)),
                        _ => None,
                    };
                    match member.and_then(|m| row.get_mut(m)) {
                        Some(v) => std::mem::take(v),
                        None => return Err(corrupt(format!("a UNION tag of {what} names no member"))),
                    }
                }
                _ => return Err(corrupt(format!("{what} is not a STRUCT"))),
            });
        }
        Ok(out)
    }

    fn segment(&self, p: &Pointer, rows: usize, done: usize) -> Result<Segment<'a>> {
        let count = usize::try_from(p.count).map_err(|_| corrupt("a segment size"))?;
        if count > rows.saturating_sub(done) {
            return Err(corrupt("a segment holds more rows than its row group"));
        }
        Ok(Segment {
            img: self.img,
            block: p.block,
            offset: p.offset,
            count,
            compression: p.compression,
        })
    }
}

impl Iterator for Rows<'_> {
    type Item = Result<Vec<Value>>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.ready.is_empty() {
            if self.groups_left == 0 {
                // then the rows the `.wal` added and did not delete
                while let Some(row) = self.changes.appended.get(self.appended) {
                    self.appended += 1;
                    if let Some(row) = row {
                        let out = self
                            .columns
                            .iter()
                            .map(|w| row.get(w.stored).cloned().unwrap_or_default())
                            .collect();
                        let id = self.base.saturating_add((self.appended as u64).saturating_sub(1));
                        return Some(Ok(self.updated(id, out)));
                    }
                }
                return None;
            }
            if let Err(e) = self.next_group() {
                self.groups_left = 0;
                self.appended = usize::MAX;
                return Some(Err(e));
            }
        }
        self.ready.pop_front().map(Ok)
    }
}

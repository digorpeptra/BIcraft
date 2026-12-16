//! A table's data: its statistics, its row groups, each column's segments and NULL mask, and
//! the rows deleted since (docs/formats/duckdb.md, *Table data*). Rows come out one row group
//! at a time.
//!
//! Role: parse duckdb table

use std::collections::VecDeque;

use crate::block::{Image, MetaReader, VECTOR_SIZE};
use crate::catalog::TableInfo;
use crate::compress::{self, Segment};
use crate::serial::{C, De, K, Node};
use crate::value::{Phys, Ty, Type, Value};
use crate::{MAX_ROW_GROUP_ROWS, Result, corrupt, unsupported};

/// The most text one column of one row group may decode to.
const MAX_TEXT_BYTES: usize = 256 << 20;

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
            (Some(Phys::Varchar), 200 | 201) => {
                let n = de.varint()?;
                de.r.bytes(n)?;
            }
            (Some(Phys::Varchar), 202 | 203) => {
                de.r.u8()?;
            }
            (Some(Phys::Varchar), 204) => {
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

/// PersistentColumnData: {99 extra data, 100 segments, 101 the NULL mask's column data}.
fn column_data(de: &mut De, ty: Option<&Ty>, what: &str) -> Result<(Vec<Pointer>, Vec<Pointer>)> {
    let mut data = Vec::new();
    let mut validity = Vec::new();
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
                    data.push(pointer(de, ty)?);
                }
            }
            101 => {
                let (v, _) = column_data(de, None, what)?;
                validity = v;
            }
            _ => return Err(unknown(id, "column data")),
        }
    }
    Ok((data, validity))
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

fn sign_extend(raw: u128, size: usize) -> i128 {
    let shift = 128 - 8 * size as u32;
    ((raw << shift) as i128) >> shift
}

fn cell(ty: &Ty, raw: u128) -> Value {
    let size = ty.phys.size().unwrap_or(16);
    let signed = sign_extend(raw, size);
    match &ty.ty {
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
        Type::Timestamp => {
            let v = signed as i64;
            // ±infinity stay as written
            let us = if v == i64::MAX || v == -i64::MAX {
                v
            } else {
                v.saturating_mul(ty.scale_to_us)
            };
            Value::Timestamp(us)
        }
        Type::TimestampTz => Value::TimestampTz(signed as i64),
        Type::Varchar | Type::Blob | Type::Unsupported(_) => Value::Null,
    }
}

/// The rows of a table, read one row group at a time.
pub struct Rows<'a> {
    img: &'a Image,
    r: MetaReader<'a>,
    /// For each requested column: its type and its position among the stored columns.
    columns: Vec<(Ty, usize, String)>,
    stored: usize,
    groups_left: u64,
    ready: VecDeque<Vec<Value>>,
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
            wanted.push((col.ty_full.clone(), at, col.name.clone()));
        }
        let stored: Vec<&Ty> = table
            .columns
            .iter()
            .filter(|c| c.stored.is_some())
            .map(|c| &c.ty_full)
            .collect();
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
        for (ty, at, name) in &self.columns {
            let p = pointers.get(*at).ok_or_else(|| corrupt("a column pointer"))?;
            cols.push(self.column(p, ty, name, rows)?);
        }
        for row in 0..rows {
            if deleted.get(row).copied().unwrap_or(false) {
                continue;
            }
            let mut out = Vec::with_capacity(cols.len());
            for col in &mut cols {
                out.push(col.get_mut(row).map(std::mem::take).unwrap_or(Value::Null));
            }
            self.ready.push_back(out);
        }
        Ok(())
    }

    fn column(&self, at: &Node, ty: &Ty, name: &str, rows: usize) -> Result<Vec<Value>> {
        let what = format!("column {name}");
        let mut r = MetaReader::new(self.img, at.fu(100), at.fu(101))?;
        let (data, validity) = column_data(&mut De::new(&mut r), Some(ty), &what)?;
        let mut values: Vec<Value> = Vec::with_capacity(rows);
        let mut budget = MAX_TEXT_BYTES;
        for p in &data {
            let seg = self.segment(p, rows, values.len())?;
            if ty.phys == Phys::Varchar {
                let blob = ty.ty == Type::Blob;
                for s in compress::strings(&seg, &what, &mut budget)? {
                    values.push(if blob {
                        Value::Blob(s)
                    } else {
                        Value::Text(
                            String::from_utf8(s)
                                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                        )
                    });
                }
            } else {
                for raw in compress::fixed(&seg, ty.phys, p.stats.min, &what)? {
                    values.push(cell(ty, raw));
                }
            }
        }
        if values.len() != rows {
            return Err(corrupt(format!(
                "{what} holds {} rows in a row group of {rows}",
                values.len()
            )));
        }
        let mut done = 0usize;
        for p in &validity {
            let seg = self.segment(p, rows, done)?;
            let mask = compress::validity(&seg, p.stats.has_null, &what)?;
            for (i, valid) in mask.into_iter().enumerate() {
                if !valid && let Some(v) = values.get_mut(done + i) {
                    *v = Value::Null;
                }
            }
            done += seg.count;
        }
        if !validity.is_empty() && done != rows {
            return Err(corrupt(format!(
                "the NULL mask of {what} covers {done} rows of {rows}"
            )));
        }
        Ok(values)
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
                return None;
            }
            if let Err(e) = self.next_group() {
                self.groups_left = 0;
                return Some(Err(e));
            }
        }
        self.ready.pop_front().map(Ok)
    }
}

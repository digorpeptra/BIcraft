//! `Parquet.Document`: the flat subset of Parquet files, read by `bicraft-parquet` and typed as
//! `docs/formats/parquet.md` (*Types*) says.

use std::rc::Rc;

use bicraft_parquet::{ColumnType, Error as PqError};

use super::misc::binary;
use super::table::{MANY_RECORDS, make, make_rows};
use super::{Builtin, arg, b, conv_err};
use crate::m::cols::{Cell, Joined, Rows};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY, TICKS_PER_MS, in_range};
use crate::m::value::{Column, Facet, Flow, Kind, MType, Num, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("Parquet.Document", 1, 2, parquet_document)];

/// Days from 1899-12-30 (M's day 0) to 1970-01-01 (Parquet's).
pub(crate) const UNIX_DAY: i64 = 25_569;

pub(crate) fn m_type(t: ColumnType) -> MType {
    let num = |f| MType::facet(Kind::Number, f);
    match t {
        ColumnType::Logical => MType::prim(Kind::Logical),
        ColumnType::Int8 => num(Facet::Int8),
        ColumnType::Int16 => num(Facet::Int16),
        ColumnType::Int32 => num(Facet::Int32),
        ColumnType::Int64 => num(Facet::Int64),
        ColumnType::Byte => num(Facet::Byte),
        ColumnType::Decimal => num(Facet::Decimal),
        ColumnType::Single => num(Facet::Single),
        ColumnType::Double => num(Facet::Double),
        ColumnType::Date => MType::prim(Kind::Date),
        ColumnType::Time => MType::prim(Kind::Time),
        ColumnType::DateTime => MType::prim(Kind::DateTime),
        ColumnType::DateTimeZone => MType::prim(Kind::DateTimeZone),
        ColumnType::Text => MType::prim(Kind::Text),
        ColumnType::Binary => MType::prim(Kind::Binary),
        ColumnType::Null => MType::any(),
    }
}

/// A date or datetime outside years 1–9999 becomes an error in its cell.
pub(crate) fn ranged(v: Value) -> Res<Value> {
    in_cell(in_range(v))
}

/// A value error as the cell's value.
pub(super) fn in_cell(v: Res<Value>) -> Res<Value> {
    match v {
        Ok(v) => Ok(v),
        Err(Flow::Err(e)) => Ok(Value::Error(e)),
        Err(f) => Err(f),
    }
}

pub(crate) fn m_value(v: bicraft_parquet::Value, t: ColumnType) -> Res<Value> {
    use bicraft_parquet::Value as P;
    let epoch = UNIX_DAY * TICKS_PER_DAY;
    Ok(match v {
        P::Null => Value::Null,
        P::Bool(b) => Value::Logical(b),
        P::Int(i) => Value::Number(Num::int(i128::from(i))),
        P::Double(x) => Value::num(x),
        P::Decimal { unscaled, scale } => {
            match Dec::from_parts(unscaled.unsigned_abs(), scale, unscaled < 0) {
                Some(d) => Value::dec(d),
                None => Value::num(unscaled as f64 / 10f64.powi(i32::try_from(scale).unwrap_or(i32::MAX))),
            }
        }
        P::Date(d) => ranged(Value::Date(i64::from(d) + UNIX_DAY))?,
        P::Time(ms) => match ms.checked_mul(TICKS_PER_MS) {
            Some(t) => Value::Time(t),
            None => return err("DataFormat.Error", "A Parquet time is out of range."),
        },
        P::Timestamp(ms) => {
            // (past the ticks an integer holds, far out of range: an error in its cell too)
            let local = ms.saturating_mul(TICKS_PER_MS).saturating_add(epoch);
            ranged(if t == ColumnType::DateTimeZone {
                Value::DateTimeZone(local, 0)
            } else {
                Value::DateTime(local)
            })?
        }
        P::Text(s) => Value::text(s),
        P::Bytes(b) => Value::bytes(b),
    })
}

/// The reader's caps from the evaluator's: rows and columns as the evaluator's, a page at most
/// [`crate::Limits::max_bytes`], the texts kept at most four times that. The file's own size is
/// not capped: it is read column chunk by column chunk.
pub(crate) fn caps(limits: &crate::Limits) -> bicraft_parquet::Caps {
    bicraft_parquet::Caps {
        max_rows: limits.max_rows,
        max_columns: limits.max_columns,
        max_page_bytes: limits.max_bytes,
        max_value_bytes: limits.max_cell_bytes,
        max_value_total: limits.max_bytes.saturating_mul(4),
        ..bicraft_parquet::Caps::default()
    }
}

/// A reader error as the evaluator's.
pub(crate) fn pq_err<T>(e: PqError) -> Res<T> {
    match e {
        PqError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        PqError::Unsupported(m) => unsupported(format!("Parquet files: {m}")),
        e @ PqError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// The bytes of a Parquet file: in memory, or a file not read yet, read range by range.
pub(crate) enum Source {
    Memory(Rc<Vec<u8>>),
    File(bicraft_parquet::FileSource),
}

impl bicraft_parquet::Source for Source {
    fn size(&self) -> u64 {
        match self {
            Source::Memory(b) => b.len() as u64,
            Source::File(f) => f.size(),
        }
    }

    fn read_at(&mut self, offset: u64, len: usize) -> bicraft_parquet::Result<std::borrow::Cow<'_, [u8]>> {
        match self {
            Source::Memory(b) => {
                let range = usize::try_from(offset)
                    .ok()
                    .and_then(|start| Some(start..start.checked_add(len)?));
                range
                    .and_then(|r| b.get(r))
                    .map(std::borrow::Cow::Borrowed)
                    .ok_or_else(|| PqError::Malformed("a range lies outside the file".into()))
            }
            Source::File(f) => f.read_at(offset, len),
        }
    }
}

/// The bytes of a binary value: a file read range by range, or the bytes in memory.
pub(crate) fn source(v: &Value) -> Res<Source> {
    let Value::Binary(bin) = v else {
        return conv_err(v, "Binary");
    };
    let src = match bin.file_path() {
        Some(path) => match bicraft_parquet::FileSource::open(path) {
            Ok(f) => Source::File(f),
            Err(e) => {
                return err(
                    "DataSource.Error",
                    format!("Could not read file '{}': {e}.", path.display()),
                );
            }
        },
        None => Source::Memory(binary(v)?),
    };
    Ok(src)
}

/// Opens the Parquet file of a binary value.
pub(crate) fn open(interp: &Interp, v: &Value) -> Res<bicraft_parquet::Reader<Source>> {
    match bicraft_parquet::Reader::open(source(v)?, &caps(&interp.limits)) {
        Ok(r) => Ok(r),
        Err(e) => pq_err(e),
    }
}

/// Opens the file a binary value names, for the fast path (`fastparquet`): a file read range by
/// range, never a binary already in memory (whose bytes the evaluator reads).
pub(crate) fn open_file(
    interp: &Interp,
    path: &std::path::Path,
) -> Res<bicraft_parquet::Reader<bicraft_parquet::FileSource>> {
    let src = match bicraft_parquet::FileSource::open(path) {
        Ok(f) => f,
        Err(e) => {
            return err(
                "DataSource.Error",
                format!("Could not read file '{}': {e}.", path.display()),
            );
        }
    };
    match bicraft_parquet::Reader::open(src, &caps(&interp.limits)) {
        Ok(r) => Ok(r),
        Err(e) => pq_err(e),
    }
}

/// `Parquet.Document`'s options: none is read.
pub(crate) fn check_options(v: &Value) -> Res<()> {
    match v {
        Value::Null => Ok(()),
        Value::Record(r) => match r.names.first() {
            Some(name) => unsupported(format!("`Parquet.Document` option `{name}`")),
            None => Ok(()),
        },
        other => conv_err(other, "Record"),
    }
}

/// The M columns of a file's columns.
pub(crate) fn m_columns(cols: &[(String, ColumnType)]) -> Vec<Column> {
    cols.iter()
        .map(|(name, ty)| Column {
            name: Rc::from(name.as_str()),
            ty: m_type(*ty),
        })
        .collect()
}

fn parquet_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    // the first rows only under `Table.FirstN` (`eval::prefix`): the first row groups
    let max = interp.row_hint.take();
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    check_options(arg(a, 1))?;
    let mut reader = open(interp, arg(a, 0))?;
    let columns = m_columns(&reader.columns());
    let doc = match reader.read_rows(max) {
        Ok(d) => d,
        Err(e) => return pq_err(e),
    };
    interp.tick((doc.rows as u64).saturating_mul(doc.columns.len() as u64))?;
    if doc.rows >= MANY_RECORDS && !interp.by_rows {
        let mut cols = Vec::with_capacity(doc.columns.len());
        for c in doc.columns {
            let mut out = Joined::with_capacity(doc.rows);
            for v in c.values {
                match v {
                    bicraft_parquet::Value::Text(s) => out.push_cell(&Cell::Text(s.into())),
                    v => out.push(&m_value(v, c.ty)?),
                }
            }
            cols.push(out);
        }
        return make_rows(interp, columns, Rows::of_joined(doc.rows, cols));
    }
    let mut rows: Vec<Vec<Value>> = (0..doc.rows)
        .map(|_| Vec::with_capacity(doc.columns.len()))
        .collect();
    for c in doc.columns {
        for (row, v) in rows.iter_mut().zip(c.values) {
            row.push(m_value(v, c.ty)?);
        }
    }
    make(interp, columns, rows)
}

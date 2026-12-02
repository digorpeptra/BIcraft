//! `Parquet.Document`: the flat subset of Parquet files, read by `bicraft-parquet` and typed as
//! `docs/formats/parquet.md` (*Types*) says.

use std::rc::Rc;

use bicraft_parquet::{ColumnType, Error as PqError};

use super::misc::binary;
use super::table::make;
use super::{Builtin, arg, b, conv_err};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, MS_PER_DAY, in_range};
use crate::m::value::{Column, Facet, Flow, Kind, MType, Num, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("Parquet.Document", 1, 2, parquet_document)];

/// Days from 1899-12-30 (M's day 0) to 1970-01-01 (Parquet's).
const UNIX_DAY: i64 = 25_569;

fn m_type(t: ColumnType) -> MType {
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
fn ranged(v: Value) -> Res<Value> {
    match in_range(v) {
        Ok(v) => Ok(v),
        Err(Flow::Err(e)) => Ok(Value::Error(e)),
        Err(f) => Err(f),
    }
}

fn m_value(v: bicraft_parquet::Value, t: ColumnType) -> Res<Value> {
    use bicraft_parquet::Value as P;
    let epoch_ms = UNIX_DAY * MS_PER_DAY;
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
        P::Time(ms) => Value::Time(ms),
        P::Timestamp(ms) => {
            let Some(local) = ms.checked_add(epoch_ms) else {
                return err("DataFormat.Error", "A Parquet timestamp is out of range.");
            };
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

fn parquet_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let bytes = binary(arg(a, 0))?;
    match arg(a, 1) {
        Value::Null => {}
        Value::Record(r) => {
            if let Some(name) = r.names.first() {
                return unsupported(format!("`Parquet.Document` option `{name}`"));
            }
        }
        other => return conv_err(other, "Record"),
    }
    let limits = &interp.limits;
    let caps = bicraft_parquet::Caps {
        max_rows: limits.max_rows,
        max_columns: limits.max_columns,
        max_page_bytes: limits.max_bytes,
        max_value_bytes: limits.max_cell_bytes,
        max_value_total: limits.max_bytes.saturating_mul(4),
        ..bicraft_parquet::Caps::default()
    };
    let doc = match bicraft_parquet::read(&bytes, &caps) {
        Ok(d) => d,
        Err(PqError::Limit(m)) => return fatal(crate::Error::LimitExceeded(m)),
        Err(PqError::Unsupported(m)) => return unsupported(format!("Parquet files: {m}")),
        Err(e @ PqError::Malformed(_)) => {
            return err("DataFormat.Error", format!("The file is {e}."));
        }
    };
    interp.tick((doc.rows as u64).saturating_mul(doc.columns.len() as u64))?;
    let mut columns = Vec::with_capacity(doc.columns.len());
    let mut rows: Vec<Vec<Value>> = (0..doc.rows)
        .map(|_| Vec::with_capacity(doc.columns.len()))
        .collect();
    for c in doc.columns {
        for (row, v) in rows.iter_mut().zip(c.values) {
            row.push(m_value(v, c.ty)?);
        }
        columns.push(Column {
            name: Rc::from(c.name),
            ty: m_type(c.ty),
        });
    }
    make(interp, columns, rows)
}

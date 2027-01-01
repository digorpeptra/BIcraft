//! `Arrow.Document`, `Arrow.FromBinary` and `Arrow.ToBinary`: tables from and to the Arrow IPC
//! format (`crate::arrow`; `docs/formats/arrow.md`). The public M reference describes none of
//! the three, so their shapes are BIcraft's reading: the two readers take an IPC file or stream
//! alike, and the writer gives a stream.
//!
//! Role: convert arrow table

use std::rc::Rc;

use super::misc::binary;
use super::parquet::{UNIX_DAY, in_cell, ranged};
use super::table::make;
use super::{Builtin, arg, b, conv_err, tbl};
use crate::arrow::{ArrowError, ArrowType, Batch, Caps, Cell, Field, Unit};
use crate::m::convert::utc_ticks;
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY};
use crate::m::value::{Column, Facet, Kind, MType, Num, Res, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Arrow.Document", 1, 2, read),
    b("Arrow.FromBinary", 1, 2, read),
    b("Arrow.ToBinary", 1, 2, write),
];

fn arrow_err<T>(e: ArrowError) -> Res<T> {
    match e {
        ArrowError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        ArrowError::Unsupported(m) => unsupported(format!("Arrow files: {m}")),
        e @ ArrowError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// The options record: none is read.
pub(super) fn check_options(name: &str, v: &Value) -> Res<()> {
    match v {
        Value::Null => Ok(()),
        Value::Record(r) => match r.names.first() {
            Some(field) => unsupported(format!("`{name}` option `{field}`")),
            None => Ok(()),
        },
        other => conv_err(other, "Record"),
    }
}

/// The M type of an Arrow column.
fn m_type(t: &ArrowType) -> MType {
    let num = |f| MType::facet(Kind::Number, f);
    match t {
        ArrowType::Null => MType::any(),
        ArrowType::Bool => MType::prim(Kind::Logical),
        ArrowType::Int {
            bits: 8,
            signed: true,
        } => num(Facet::Int8),
        ArrowType::Int {
            bits: 8,
            signed: false,
        } => num(Facet::Byte),
        ArrowType::Int {
            bits: 16,
            signed: true,
        } => num(Facet::Int16),
        ArrowType::Int {
            bits: 16,
            signed: false,
        }
        | ArrowType::Int {
            bits: 32,
            signed: true,
        } => num(Facet::Int32),
        ArrowType::Int {
            bits: 32,
            signed: false,
        }
        | ArrowType::Int {
            bits: 64,
            signed: true,
        } => num(Facet::Int64),
        ArrowType::Int { .. } => MType::prim(Kind::Number),
        ArrowType::Float { bits: 64 } => num(Facet::Double),
        ArrowType::Float { .. } => num(Facet::Single),
        ArrowType::Decimal { .. } => num(Facet::Decimal),
        ArrowType::Date { .. } => MType::prim(Kind::Date),
        ArrowType::Time { .. } => MType::prim(Kind::Time),
        ArrowType::Timestamp { zoned: true, .. } => MType::prim(Kind::DateTimeZone),
        ArrowType::Timestamp { .. } => MType::prim(Kind::DateTime),
        ArrowType::Duration { .. } => MType::prim(Kind::Duration),
        ArrowType::Utf8 { .. } => MType::prim(Kind::Text),
        ArrowType::Binary { .. } | ArrowType::FixedBinary { .. } => MType::prim(Kind::Binary),
    }
}

/// The M value of a cell of a column of type `t`; a date or time out of M's range is an error
/// in its cell.
fn m_value(c: Cell, t: &ArrowType) -> Res<Value> {
    let epoch = UNIX_DAY * TICKS_PER_DAY;
    let range = || in_cell(err("DataFormat.Error", "An Arrow date or time is out of range."));
    Ok(match c {
        Cell::Null => Value::Null,
        Cell::Bool(b) => Value::Logical(b),
        Cell::Int(i) => Value::Number(Num::int(i)),
        Cell::Float(x) => Value::num(x),
        Cell::Decimal { unscaled, scale } => {
            match Dec::from_parts(unscaled.unsigned_abs(), scale, unscaled < 0) {
                Some(d) => Value::dec(d),
                None => Value::num(unscaled as f64 / 10f64.powi(i32::try_from(scale).unwrap_or(i32::MAX))),
            }
        }
        Cell::Date(d) => match d.checked_add(UNIX_DAY) {
            Some(d) => ranged(Value::Date(d))?,
            None => range()?,
        },
        Cell::Time(t) if (0..TICKS_PER_DAY).contains(&t) => Value::Time(t),
        Cell::Time(_) => range()?,
        Cell::Timestamp(since) => match since.checked_add(epoch) {
            Some(local) if matches!(t, ArrowType::Timestamp { zoned: true, .. }) => {
                ranged(Value::DateTimeZone(local, 0))?
            }
            Some(local) => ranged(Value::DateTime(local))?,
            None => range()?,
        },
        // (one past what they hold)
        Cell::Duration(i64::MIN | i64::MAX) => range()?,
        Cell::Duration(t) => Value::Duration(t),
        Cell::Text(s) => Value::text(s),
        Cell::Bytes(b) => Value::bytes(b),
    })
}

/// `Arrow.Document(binary, options)` and `Arrow.FromBinary(binary, options)`: the rows of an
/// Arrow IPC file or stream, each column typed by its Arrow type.
fn read(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    check_options("Arrow.Document", arg(a, 1))?;
    let bytes = binary(arg(a, 0))?;
    let caps = Caps {
        max_rows: interp.limits.max_rows,
        max_columns: interp.limits.max_columns,
        max_bytes: interp.limits.max_bytes.saturating_mul(4),
    };
    let batch = match crate::arrow::read(&bytes, &caps) {
        Ok(b) => b,
        Err(e) => return arrow_err(e),
    };
    let rows_n = batch.columns.first().map_or(0, Vec::len);
    interp.tick((rows_n as u64).saturating_mul(batch.fields.len() as u64))?;
    let columns: Vec<Column> = batch
        .fields
        .iter()
        .map(|f| Column {
            name: Rc::from(f.name.as_str()),
            ty: m_type(&f.ty),
        })
        .collect();
    let mut rows: Vec<Vec<Value>> = (0..rows_n).map(|_| Vec::with_capacity(columns.len())).collect();
    for (f, cells) in batch.fields.iter().zip(batch.columns) {
        for (row, c) in rows.iter_mut().zip(cells) {
            row.push(m_value(c, &f.ty)?);
        }
    }
    make(interp, columns, rows)
}

/// The Arrow type a column is written as: from its type, else from its values' kind.
fn column_type(name: &str, ty: &MType, values: &[Value]) -> Res<ArrowType> {
    let kind = match ty.kind {
        Kind::Any | Kind::AnyNonNull | Kind::Null | Kind::None => {
            let mut kinds = values.iter().filter(|v| !v.is_null()).map(|v| v.kind());
            let Some(first) = kinds.next() else {
                return Ok(ArrowType::Null);
            };
            if kinds.any(|k| k != first) {
                return unsupported(format!(
                    "`Arrow.ToBinary`: column `{name}` holds values of several kinds"
                ));
            }
            first
        }
        k => k,
    };
    Ok(match kind {
        Kind::Logical => ArrowType::Bool,
        Kind::Number
            if matches!(
                ty.facet,
                Facet::Int64 | Facet::Int32 | Facet::Int16 | Facet::Int8 | Facet::Byte
            ) =>
        {
            ArrowType::Int {
                bits: 64,
                signed: true,
            }
        }
        Kind::Number => ArrowType::Float { bits: 64 },
        Kind::Text => ArrowType::Utf8 { large: false },
        Kind::Date => ArrowType::Date { millis: false },
        Kind::DateTime => ArrowType::Timestamp {
            unit: Unit::Milli,
            zoned: false,
        },
        Kind::DateTimeZone => ArrowType::Timestamp {
            unit: Unit::Milli,
            zoned: true,
        },
        Kind::Time => ArrowType::Time {
            unit: Unit::Milli,
            bits: 32,
        },
        Kind::Duration => ArrowType::Duration { unit: Unit::Milli },
        Kind::Binary => ArrowType::Binary { large: false },
        k => {
            return unsupported(format!(
                "`Arrow.ToBinary`: column `{name}` holds {k:?} values, which Arrow's flat columns do not"
            ));
        }
    })
}

/// The cell of value `v` in a column of type `t`.
fn cell(name: &str, t: &ArrowType, v: &Value) -> Res<Cell> {
    let epoch = UNIX_DAY * TICKS_PER_DAY;
    let wrong = || {
        err::<Cell>(
            "Expression.Error",
            format!("`Arrow.ToBinary`: a value of column `{name}` is not of the column's type"),
        )
    };
    Ok(match (t, v) {
        (_, Value::Null) => Cell::Null,
        (ArrowType::Bool, Value::Logical(b)) => Cell::Bool(*b),
        (ArrowType::Int { .. }, Value::Number(n)) => {
            let x = n.f();
            if x.fract() != 0.0 || !(-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(&x) {
                return wrong();
            }
            Cell::Int(x as i128)
        }
        (ArrowType::Float { .. }, Value::Number(n)) => Cell::Float(n.f()),
        (ArrowType::Utf8 { .. }, Value::Text(s)) => Cell::Text(s.to_string()),
        (ArrowType::Date { .. }, Value::Date(d)) => Cell::Date(d - UNIX_DAY),
        (ArrowType::Timestamp { zoned: false, .. }, Value::DateTime(t)) => {
            Cell::Timestamp(t.saturating_sub(epoch))
        }
        (ArrowType::Timestamp { zoned: true, .. }, Value::DateTimeZone(t, off)) => {
            Cell::Timestamp(utc_ticks(*t, *off).saturating_sub(epoch))
        }
        (ArrowType::Time { .. }, Value::Time(t)) => Cell::Time(*t),
        (ArrowType::Duration { .. }, Value::Duration(t)) => Cell::Duration(*t),
        (ArrowType::Binary { .. }, Value::Binary(_)) => Cell::Bytes(binary(v)?.to_vec()),
        _ => return wrong(),
    })
}

/// `ty` of a column of `cells`, its moments in the unit that keeps the digits they have.
fn finest(ty: ArrowType, cells: &[Cell]) -> ArrowType {
    let unit = Unit::keeping(cells.iter().filter_map(|c| match c {
        Cell::Time(t) | Cell::Timestamp(t) | Cell::Duration(t) => Some(*t),
        _ => None,
    }));
    match ty {
        ArrowType::Timestamp { zoned, .. } => ArrowType::Timestamp { unit, zoned },
        ArrowType::Duration { .. } => ArrowType::Duration { unit },
        ArrowType::Time { .. } => ArrowType::Time {
            unit,
            bits: if unit == Unit::Milli { 32 } else { 64 },
        },
        ty => ty,
    }
}

/// `Arrow.ToBinary(table, options)`: the table as an Arrow IPC stream of one record batch.
/// Numbers of a whole-number type are 64-bit integers, other numbers 64-bit floats, datetimes
/// timestamps (datetimezones in UTC), times and durations in milliseconds, or in the shorter unit
/// that keeps their digits ([`finest`]); a column without a type takes its values' kind, and one of nulls only is Null.
fn write(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    check_options("Arrow.ToBinary", arg(a, 1))?;
    interp.tick((t.rows.len() as u64).saturating_mul(t.columns.len() as u64))?;
    let mut batch = Batch::default();
    for (i, c) in t.columns.iter().enumerate() {
        let values = t
            .rows
            .iter()
            .map(|r| r.get(i).cloned().unwrap_or(Value::Null).check())
            .collect::<Res<Vec<Value>>>()?;
        let ty = column_type(&c.name, &c.ty, &values)?;
        let cells = values
            .iter()
            .map(|v| cell(&c.name, &ty, v))
            .collect::<Res<Vec<Cell>>>()?;
        let ty = finest(ty, &cells);
        batch.fields.push(Field {
            name: c.name.to_string(),
            ty,
        });
        batch.columns.push(cells);
    }
    match crate::arrow::write_stream(&batch) {
        Ok(bytes) if bytes.len() <= interp.limits.max_bytes => Ok(Value::bytes(bytes)),
        Ok(_) => fatal(crate::Error::LimitExceeded(format!(
            "`Arrow.ToBinary` would write more than {} bytes",
            interp.limits.max_bytes
        ))),
        Err(e) => arrow_err(e),
    }
}

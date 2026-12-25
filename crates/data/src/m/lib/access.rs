//! `Access.Database`: an Access database file's tables and saved queries as a navigation table,
//! read by `bicraft-access` (`docs/formats/access.md`, *In Power Query*).
//!
//! Role: convert access table

use std::rc::Rc;

use bicraft_access::{ColumnType, Error as AccessError, ObjectKind};

use super::misc::binary;
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err};
use crate::m::decimal::Dec;
use crate::m::value::{
    Column, Facet, Flow, Kind, LazyTable, MType, Num, Res, Table, Value, err, fatal, unsupported,
};

pub(crate) static FUNCS: &[Builtin] = &[b("Access.Database", 1, 2, access_database)];

fn access_err<T>(e: AccessError) -> Res<T> {
    match e {
        AccessError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        AccessError::Unsupported(m) => unsupported(format!("Access databases: {m}")),
        e @ AccessError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// An error kept in a cell (reading it raises it).
pub(super) fn error_cell(reason: &str, message: impl Into<String>) -> Res<Value> {
    match err::<Value>(reason, message) {
        Err(Flow::Err(e)) => Ok(Value::Error(e)),
        other => other,
    }
}

/// The options: `CreateNavigationProperties` is accepted (BIcraft's tables carry no navigation
/// properties, true or false); `NavigationPropertyNameGenerator` and any other option are
/// refused.
fn check_options(v: &Value) -> Res<()> {
    let r = match v {
        Value::Null => return Ok(()),
        Value::Record(r) => r,
        other => return conv_err(other, "Record"),
    };
    for (name, value) in r.names.iter().zip(&r.values) {
        match (&**name, value) {
            ("CreateNavigationProperties", Value::Logical(_) | Value::Null) => {}
            ("CreateNavigationProperties", other) => return conv_err(other, "Logical"),
            _ => return unsupported(format!("`Access.Database` option `{name}`")),
        }
    }
    Ok(())
}

fn m_type(t: ColumnType) -> MType {
    let num = |f| MType::facet(Kind::Number, f);
    match t {
        ColumnType::Bool => MType::prim(Kind::Logical),
        ColumnType::Byte => num(Facet::Byte),
        ColumnType::Int16 => num(Facet::Int16),
        ColumnType::Int32 => num(Facet::Int32),
        ColumnType::Int64 => num(Facet::Int64),
        ColumnType::Single => num(Facet::Single),
        ColumnType::Double => num(Facet::Double),
        ColumnType::Currency => num(Facet::Currency),
        ColumnType::Decimal { .. } => num(Facet::Decimal),
        ColumnType::DateTime => MType::prim(Kind::DateTime),
        ColumnType::Guid | ColumnType::Text | ColumnType::Memo => MType::prim(Kind::Text),
        ColumnType::Binary => MType::prim(Kind::Binary),
        _ => MType::any(),
    }
}

fn m_value(v: bicraft_access::Value) -> Res<Value> {
    use bicraft_access::Value as A;
    Ok(match v {
        A::Null => Value::Null,
        A::Bool(b) => Value::Logical(b),
        A::Byte(i) => Value::Number(Num::int(i128::from(i))),
        A::Int16(i) => Value::Number(Num::int(i128::from(i))),
        A::Int32(i) => Value::Number(Num::int(i128::from(i))),
        A::Int64(i) => Value::Number(Num::int(i128::from(i))),
        A::Single(x) => Value::num(f64::from(x)),
        A::Double(x) => Value::num(x),
        A::Currency(c) => match Dec::from_parts(c.unsigned_abs().into(), 4, c < 0) {
            Some(d) => Value::dec(d),
            None => Value::num(c as f64 / 10_000.0),
        },
        A::Decimal {
            magnitude,
            scale,
            negative,
        } => match Dec::from_parts(magnitude, u32::from(scale), negative) {
            Some(d) => Value::dec(d),
            None => return error_cell("DataFormat.Error", "An Access decimal is out of range."),
        },
        A::DateTime(ms) => {
            match crate::m::eval::in_range(Value::DateTime(ms.saturating_mul(crate::m::eval::TICKS_PER_MS))) {
                Ok(v) => v,
                Err(Flow::Err(e)) => Value::Error(e),
                Err(f) => return Err(f),
            }
        }
        // written as `Guid.From` writes GUIDs
        A::Guid(g) => {
            let hex: String = g.iter().map(|b| format!("{b:02x}")).collect();
            let part = |r: std::ops::Range<usize>| hex.get(r).unwrap_or_default();
            Value::text(format!(
                "{}-{}-{}-{}-{}",
                part(0..8),
                part(8..12),
                part(12..16),
                part(16..20),
                part(20..32)
            ))
        }
        A::Text(t) => Value::text(t),
        A::Binary(b) => Value::bytes(b),
        A::Error(why) => return error_cell("DataSource.Error", why),
    })
}

/// A table or saved query of the database as an M table, or the error saying why it is not read.
fn read_table(
    interp: &mut crate::m::eval::Interp,
    bytes: &[u8],
    caps: &bicraft_access::Caps,
    object: &bicraft_access::Object,
) -> Res<Rc<Table>> {
    let read = bicraft_access::Database::open(bytes, caps).and_then(|db| db.read(object));
    let table = match read {
        Ok(t) => t,
        Err(AccessError::Limit(m)) => return fatal(crate::Error::LimitExceeded(m)),
        Err(e @ AccessError::Unsupported(_)) => {
            return err(
                "DataSource.Error",
                format!("BIcraft does not read this item: {e}."),
            );
        }
        Err(e @ AccessError::Malformed(_)) => {
            return err("DataFormat.Error", format!("The table `{}` is {e}.", object.name));
        }
    };
    interp.tick((table.rows.len() as u64).saturating_mul(table.columns.len() as u64))?;
    let columns: Vec<Column> = table
        .columns
        .iter()
        .map(|c| col(Rc::from(c.name.as_str()), m_type(c.ty)))
        .collect();
    let mut rows = Vec::with_capacity(table.rows.len());
    for row in table.rows {
        rows.push(row.into_iter().map(m_value).collect::<Res<Vec<Value>>>()?);
    }
    match make(interp, columns, rows)? {
        Value::Table(t) => Ok(t),
        other => conv_err(&other, "Table"),
    }
}

/// `Access.Database(database, options)`: a row per user table (`Kind` "Table") and saved query
/// (`Kind` "View"), with `Name`, `Data`, `Schema` (empty: Access has no schemas) and `Item` (the
/// name). Each `Data` is read the first time it is used, so listing the database reads only its
/// catalog and a table that does not read fails only where it is used. A simple saved query's
/// `Data` is its rows (`bicraft-access` runs it); another query's is an error saying why, with
/// its SQL rebuilt from the file.
pub(super) fn access_database(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    check_options(arg(a, 1))?;
    let bytes = binary(arg(a, 0))?;
    interp.tick((bytes.len() / 64) as u64)?;
    let caps = bicraft_access::Caps {
        max_rows: interp.limits.max_rows,
        max_value_bytes: interp.limits.max_cell_bytes,
        max_total_bytes: interp.limits.max_bytes.saturating_mul(4),
    };
    let db = match bicraft_access::Database::open(&bytes, &caps) {
        Ok(db) => db,
        Err(e) => return access_err(e),
    };
    let objects = match db.objects() {
        Ok(o) => o,
        Err(e) => return access_err(e),
    };
    let mut rows = Vec::with_capacity(objects.len());
    for object in &objects {
        let kind = match object.kind {
            ObjectKind::Query => "View",
            ObjectKind::Table | ObjectKind::LinkedTable => "Table",
        };
        let (bytes, caps, item) = (Rc::clone(&bytes), caps.clone(), object.clone());
        let data = Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
            read_table(interp, &bytes, &caps, &item)
        }))));
        let name = Value::text(object.name.as_str());
        rows.push(vec![name.clone(), data, Value::text(""), name, Value::text(kind)]);
    }
    make(
        interp,
        vec![
            col("Name", MType::prim(Kind::Text)),
            col("Data", MType::prim(Kind::Table)),
            col("Schema", MType::prim(Kind::Text)),
            col("Item", MType::prim(Kind::Text)),
            col("Kind", MType::prim(Kind::Text)),
        ],
        rows,
    )
}

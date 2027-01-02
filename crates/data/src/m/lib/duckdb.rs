//! `Odbc.DataSource` and `Odbc.Query` over a DuckDB database file, when the connection string
//! names DuckDB's ODBC driver (`sources::DUCKDB_DRIVERS`): BIcraft reads the file itself with
//! `bicraft-duckdb`, no driver needed (docs/formats/duckdb.md, *As a data source*).
//!
//! Role: load duckdb connector
//!
//! The file is read like `File.Contents` reads one: under the allowed file roots, within the
//! byte cap, stamped for the refresh cache and under the privacy firewall as a file. The changes
//! its `.wal` file still holds are applied, read the same way, with the `.wal.checkpoint` of a
//! checkpoint DuckDB stopped in, as DuckDB's recovery replays them; a log holding a change
//! BIcraft does not replay is refused rather than giving stale rows.
//! With `HierarchicalNavigation=true` the navigation goes database, schema, then tables and
//! views; without it, one flat table of every table and view with its schema.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bicraft_duckdb::{Database, Error as DuckError, TableInfo, Type, ViewInfo};

use super::conv_err;
use super::files::{database_companion, database_file, file_to_stream, unread};
use super::generated;
use super::misc::binary;
use super::odbc::{as_data_error, view_error};
use super::parquet::{UNIX_DAY, ranged};
use super::table::{col, make, make_rows};
use crate::m::cols::{Cell, Joined, Rows};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY};
use crate::m::local_sql::ast::TableRef;
use crate::m::local_sql::collate::Coll;
use crate::m::local_sql::exec::{
    Catalog, ColMeta, Fam, Found, Rel, RowsOf, TableKey, ViewDef, query_table, to_table, view_table,
};
use crate::m::local_sql::store::Store;
use crate::m::local_sql::val::{IntTy, Val};
use crate::m::local_sql::{Dialect, parse, parse_view, view_path};
use crate::m::value::{
    Facet, Flow, Kind, LazyTable, MType, Num, Record, Res, Stored, Table, Value, err, unsupported,
};

/// The options `Odbc.DataSource` takes over a DuckDB file, and whether navigation is
/// hierarchical (logical values only).
fn options(function: &str, v: &Value, allowed: &[&str]) -> Res<bool> {
    let r = match v {
        Value::Null => return Ok(false),
        Value::Record(r) => r,
        other => return conv_err(other, "Record"),
    };
    let mut hierarchical = false;
    for (name, value) in r.names.iter().zip(&r.values) {
        if !allowed.contains(&&**name) {
            return unsupported(format!("`{function}` option `{name}` with the DuckDB driver"));
        }
        match value {
            Value::Logical(b) if &**name == "HierarchicalNavigation" => hierarchical = *b,
            Value::Logical(_) | Value::Null => {}
            other => return conv_err(other, "Logical"),
        }
    }
    Ok(hierarchical)
}

/// The database at `path`, with the changes its `.wal` file still holds applied, and those of the
/// `.wal.checkpoint` a checkpoint DuckDB stopped in left next to it; refused when a log holds a
/// change BIcraft does not replay.
fn open(interp: &mut Interp, path: &str) -> Res<Database> {
    let (full, _) = file_to_stream(interp, path)?;
    let beside = |suffix: &str| {
        let mut p = full.clone().into_os_string();
        p.push(suffix);
        PathBuf::from(p)
    };
    let filled = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0);
    // stamped even when missing, so a log that appears later is not hidden by the cache; the
    // `.wal.recovery` DuckDB writes while it merges the two is a scratch copy it never reads
    let wal = beside(".wal");
    let checkpoint = beside(".wal.checkpoint");
    interp.mark_source(crate::stamp::SourceKind::File, &wal);
    interp.mark_source(crate::stamp::SourceKind::File, &checkpoint);
    let file = database_file(interp, path)?;
    if file.get(8, 4).or_else(|e| unread(path, e))?.as_deref() != Some(b"DUCK") {
        return err("DataFormat.Error", format!("'{path}' is not a DuckDB database."));
    }
    let mut db = match Database::open_paged(file) {
        Ok(db) => db,
        Err(DuckError::Io(e)) => return unread(path, e),
        Err(e @ DuckError::Unsupported(_)) => {
            return err(
                "DataSource.Error",
                format!("BIcraft does not read the DuckDB database '{path}': {e}."),
            );
        }
        Err(e) => {
            return err(
                "DataFormat.Error",
                format!("'{path}' is not a readable DuckDB database: {e}."),
            );
        }
    };
    if filled(&wal) {
        // read like the database, under the allowed roots and the byte cap, as part of the
        // database's own source (the privacy firewall sees the database file only)
        let log = binary(&database_companion(interp, &format!("{path}.wal"))?)?;
        let next = if filled(&checkpoint) {
            binary(&database_companion(interp, &format!("{path}.wal.checkpoint"))?)?
        } else {
            Rc::new(Vec::new())
        };
        match db.replay_wal_with_checkpoint(&log, &next) {
            Ok(()) => {}
            Err(e @ DuckError::Unsupported(_)) => {
                return err(
                    "DataSource.Error",
                    format!(
                        "BIcraft does not replay the write-ahead log of the DuckDB database \
                         '{path}' ('{}'): {e}. Open it in DuckDB and run CHECKPOINT (or close \
                         DuckDB), then refresh.",
                        wal.to_string_lossy()
                    ),
                );
            }
            Err(e) => {
                return err(
                    "DataFormat.Error",
                    format!(
                        "The write-ahead log of the DuckDB database '{path}' ('{}') is not \
                         readable: {e}.",
                        wal.to_string_lossy()
                    ),
                );
            }
        }
    }
    Ok(db)
}

/// The M type of a column (docs/formats/duckdb.md, *Types*); `any` for a column BIcraft does not
/// read, whose cells are errors.
pub(in crate::m) fn m_type(t: &Type) -> MType {
    let num = |f| MType::facet(Kind::Number, f);
    match t {
        Type::Boolean => MType::prim(Kind::Logical),
        Type::TinyInt => num(Facet::Int8),
        Type::SmallInt => num(Facet::Int16),
        Type::Integer | Type::USmallInt => num(Facet::Int32),
        Type::BigInt | Type::UInteger => num(Facet::Int64),
        Type::UTinyInt => num(Facet::Byte),
        Type::HugeInt | Type::UBigInt | Type::UHugeInt | Type::BigNum => MType::prim(Kind::Number),
        Type::Float => num(Facet::Single),
        Type::Double => num(Facet::Double),
        Type::Decimal { .. } => num(Facet::Decimal),
        Type::Varchar => MType::prim(Kind::Text),
        Type::Blob => MType::prim(Kind::Binary),
        Type::Date => MType::prim(Kind::Date),
        // TIME WITH TIME ZONE as the time written, without its offset (M times have none)
        Type::Time | Type::TimeNs | Type::TimeTz => MType::prim(Kind::Time),
        Type::Timestamp | Type::TimestampNs => MType::prim(Kind::DateTime),
        Type::TimestampTz | Type::TimestampTzNs => MType::prim(Kind::DateTimeZone),
        Type::Interval => MType::prim(Kind::Duration),
        // GEOMETRY as its well-known text
        Type::Uuid | Type::Enum(_) | Type::Bit | Type::Geometry => MType::prim(Kind::Text),
        Type::List(_) | Type::Array(..) | Type::Map(..) => MType::prim(Kind::List),
        Type::Struct(_) => MType::prim(Kind::Record),
        // a UNION's members, a VARIANT's rows may each have their own type
        Type::Union(_) | Type::Variant | Type::Unsupported(_) => MType::any(),
    }
}

/// A UUID as DuckDB prints it: lowercase hexadecimal, grouped 8-4-4-4-12.
fn uuid_text(u: u128) -> String {
    let hex = format!("{u:032x}");
    let part = |a: usize, b: usize| hex.get(a..b).unwrap_or_default();
    format!(
        "{}-{}-{}-{}-{}",
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32)
    )
}

/// An INTERVAL as an M duration, to the tick: a month counts 30 days, as DuckDB counts
/// one when it turns an interval into a length of time (`Interval::DAYS_PER_MONTH`).
fn interval_ticks(months: i32, days: i32, micros: i64) -> Option<i64> {
    let days = i128::from(months) * 30 + i128::from(days);
    i64::try_from(days * i128::from(TICKS_PER_DAY) + i128::from(micros) * i128::from(TICKS_PER_US)).ok()
}

/// M ticks in a microsecond.
pub(in crate::m) const TICKS_PER_US: i64 = 10;

/// A DuckDB timestamp (microseconds since 1970) as M ticks since 1899-12-30.
fn us_ticks(us: i64) -> Option<i64> {
    us.checked_mul(TICKS_PER_US)?
        .checked_add(UNIX_DAY * TICKS_PER_DAY)
}

/// The same of nanoseconds, floored.
fn ns_ticks(ns: i64) -> Option<i64> {
    ns.div_euclid(100).checked_add(UNIX_DAY * TICKS_PER_DAY)
}

/// What DuckDB writes for a TIMESTAMP_NS of -infinity.
const NEG_INFINITY: i64 = -i64::MAX;

/// A BIGNUM as an M number: exact while it fits 128 bits, as HUGEINT is, else the nearest double;
/// past a double's range, an error cell.
fn bignum_value(negative: bool, magnitude: &[u8]) -> Value {
    let significant = magnitude.iter().skip_while(|&&b| b == 0).count();
    let start = magnitude.len().saturating_sub(significant);
    let small = magnitude
        .get(start..)
        .filter(|m| m.len() <= 16)
        .map(|m| m.iter().fold(0u128, |acc, &b| (acc << 8) | u128::from(b)));
    let exact = small
        .and_then(|u| i128::try_from(u).ok())
        .map(|i| if negative { -i } else { i });
    if let Some(i) = exact {
        return Value::Number(Num::int(i));
    }
    match bicraft_duckdb::bignum_decimal(negative, magnitude).and_then(|d| d.parse::<f64>().ok()) {
        Some(x) if x.is_finite() => Value::num(x),
        _ => cell_error("A DuckDB BIGNUM is outside the range of M numbers.".into()),
    }
}

pub(in crate::m) fn cell_error(message: String) -> Value {
    match err::<Value>("DataFormat.Error", message) {
        Err(Flow::Err(e)) => Value::Error(e),
        _ => Value::Null,
    }
}

pub(in crate::m) fn m_value(v: bicraft_duckdb::Value) -> Res<Value> {
    use bicraft_duckdb::Value as D;
    let out_of_range = || cell_error("A DuckDB date or time is outside the range of M values.".into());
    Ok(match v {
        D::Null => Value::Null,
        D::Bool(b) => Value::Logical(b),
        D::Int(i) => Value::Number(Num::int(i128::from(i))),
        D::UInt(u) => Value::Number(Num::int(i128::from(u))),
        D::Int128(i) => Value::Number(Num::int(i)),
        D::UInt128(u) => match i128::try_from(u) {
            Ok(i) => Value::Number(Num::int(i)),
            Err(_) => Value::num(u as f64),
        },
        D::Float(x) => Value::num(f64::from(x)),
        D::Double(x) => Value::num(x),
        D::Decimal { value, scale } => {
            match Dec::from_parts(value.unsigned_abs(), u32::from(scale), value < 0) {
                Some(d) => Value::dec(d),
                None => Value::num(value as f64 / 10f64.powi(i32::from(scale))),
            }
        }
        D::Text(s) => Value::text(s),
        D::Blob(b) => Value::bytes(b),
        D::Date(d) => ranged(Value::Date(i64::from(d) + UNIX_DAY))?,
        D::Time(us) if (0..TICKS_PER_DAY / TICKS_PER_US).contains(&us) => Value::Time(us * TICKS_PER_US),
        D::Time(_) => out_of_range(),
        D::TimeNs(ns) if (0..TICKS_PER_DAY * 100).contains(&ns) => Value::Time(ns / 100),
        D::TimeNs(_) => out_of_range(),
        D::TimeTz { micros, .. } if (0..TICKS_PER_DAY / TICKS_PER_US).contains(&micros) => {
            Value::Time(micros * TICKS_PER_US)
        }
        D::TimeTz { .. } => out_of_range(),
        D::Bit(bits) => Value::text(bits),
        D::BigNum { negative, magnitude } => bignum_value(negative, &magnitude),
        D::Timestamp(us) => match us_ticks(us) {
            Some(t) => ranged(Value::DateTime(t))?,
            None => out_of_range(),
        },
        D::TimestampTz(us) => match us_ticks(us) {
            Some(t) => ranged(Value::DateTimeZone(t, 0))?,
            None => out_of_range(),
        },
        // ±infinity, like any value outside M's years, are error cells
        D::TimestampNs(i64::MAX | NEG_INFINITY) | D::TimestampTzNs(i64::MAX | NEG_INFINITY) => out_of_range(),
        D::TimestampNs(ns) => match ns_ticks(ns) {
            Some(t) => ranged(Value::DateTime(t))?,
            None => out_of_range(),
        },
        D::TimestampTzNs(ns) => match ns_ticks(ns) {
            Some(t) => ranged(Value::DateTimeZone(t, 0))?,
            None => out_of_range(),
        },
        D::Interval { months, days, micros } => match interval_ticks(months, days, micros) {
            Some(t) => Value::Duration(t),
            None => cell_error("A DuckDB interval is outside the range of M durations.".into()),
        },
        D::Uuid(u) => Value::text(uuid_text(u)),
        D::List(items) => Value::list(items.into_iter().map(m_value).collect::<Res<_>>()?),
        D::Struct(fields) => Value::Record(Rc::new(Record::new(
            fields
                .into_iter()
                .map(|(name, v)| Ok((Rc::from(name.as_str()), m_value(v)?)))
                .collect::<Res<_>>()?,
        ))),
        // a MAP's entries as records [Key, Value]: their keys need not be text
        D::Map(entries) => Value::list(
            entries
                .into_iter()
                .map(|(k, v)| Ok(Value::record(vec![("Key", m_value(k)?), ("Value", m_value(v)?)])))
                .collect::<Res<_>>()?,
        ),
    })
}

fn read_err<T>(table: &str, e: DuckError) -> Res<T> {
    match e {
        e @ DuckError::Unsupported(_) => err(
            "DataSource.Error",
            format!("BIcraft does not read the DuckDB table `{table}`: {e}."),
        ),
        e => err(
            "DataFormat.Error",
            format!("The DuckDB table `{table}` is unreadable: {e}."),
        ),
    }
}

/// A table's rows as an M table, typed by its columns; a column BIcraft does not read keeps its
/// place, each cell an error that says why.
fn read_table(interp: &mut Interp, db: &Database, t: &TableInfo) -> Res<Rc<Table>> {
    if t.columns.iter().any(|c| c.generated.is_some()) {
        let rel = read_rel(interp, db, t)?;
        return to_table(interp, rel);
    }
    let shown = format!("{}.{}", t.schema, t.name);
    let readable: Vec<usize> = (0..t.columns.len())
        .filter(|&i| t.columns.get(i).is_some_and(|c| c.unsupported.is_none()))
        .collect();
    let errors: Vec<Option<Value>> = t
        .columns
        .iter()
        .map(|c| {
            c.unsupported
                .as_ref()
                .map(|why| cell_error(format!("BIcraft does not read this DuckDB column: {why}.")))
        })
        .collect();
    let rows_iter = match db.rows(t, &readable) {
        Ok(r) => r,
        Err(e) => return read_err(&shown, e),
    };
    let width = t.columns.len() as u64;
    let mut cols: Vec<Joined> = t.columns.iter().map(|_| Joined::default()).collect();
    let mut rows = 0usize;
    for row in rows_iter {
        let row = match row {
            Ok(r) => r,
            Err(e) => return read_err(&shown, e),
        };
        rows += 1;
        interp.check_rows(rows)?;
        interp.tick(width.max(1))?;
        let mut cells = row.into_iter();
        for (col, e) in cols.iter_mut().zip(&errors) {
            if let Some(e) = e {
                col.push(e);
                continue;
            }
            // a text and a whole number, without making an M value
            match cells.next().unwrap_or_default() {
                bicraft_duckdb::Value::Text(t) => col.push_cell(&Cell::Text(Cow::Owned(t))),
                bicraft_duckdb::Value::Int(i) => col.push_int(i),
                v => col.push(&m_value(v)?),
            }
        }
    }
    let columns = t
        .columns
        .iter()
        .map(|c| col(Rc::from(c.name.as_str()), m_type(&c.ty)))
        .collect();
    match make_rows(interp, columns, Rows::of_joined(rows, cols))? {
        Value::Table(t) => Ok(t),
        other => conv_err(&other, "Table"),
    }
}

fn lazy_table(db: &Rc<Database>, schema: &str, name: &str) -> Value {
    let (db, schema, name) = (Rc::clone(db), schema.to_string(), name.to_string());
    let stored = Stored::Duckdb {
        db: Rc::clone(&db),
        schema: schema.clone(),
        name: name.clone(),
    };
    let make = Box::new(move |interp: &mut Interp| {
        let t = match db.table(&schema, &name) {
            Ok(t) => t,
            Err(e) => return err("DataSource.Error", format!("{e}.")),
        };
        read_table(interp, &db, t)
    });
    Value::Lazy(Rc::new(LazyTable::of(stored, make)))
}

/// A view's `Data`: its query, run with BIcraft's SQL subset the first time it is used, or the
/// error naming the SQL BIcraft does not run. A view whose SQL DuckDB did not record loads its
/// table when it is `SELECT * FROM` one table.
fn view_data(db: &Rc<Database>, path: &str, v: &ViewInfo) -> Value {
    let shown = format!("{}.{}", v.schema, v.name);
    if v.sql.trim().is_empty() {
        return match db.view_table(v) {
            Some(t) => lazy_table(db, &t.schema, &t.name),
            None => view_error(&shown, "DuckDB recorded no SQL for it"),
        };
    }
    if let Err(e) = parse_view(&v.sql, Dialect::Duckdb) {
        return view_error(&shown, &e.to_string());
    }
    let def = ViewDef {
        schema: v.schema.clone(),
        name: v.name.clone(),
        sql: v.sql.clone(),
        columns: v.columns.clone(),
    };
    let (db, path) = (Rc::clone(db), path.to_string());
    Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
        let cat = DuckCatalog::new(&db, &path);
        as_data_error(view_table(interp, &cat, &def))
    }))))
}

/// The SQL family of a column type.
fn fam(t: &Type) -> Fam {
    match t {
        Type::Boolean => Fam::Bool,
        Type::TinyInt
        | Type::SmallInt
        | Type::Integer
        | Type::BigInt
        | Type::HugeInt
        | Type::UTinyInt
        | Type::USmallInt
        | Type::UInteger
        | Type::UBigInt
        | Type::UHugeInt => Fam::Int,
        Type::Float => Fam::Float,
        Type::Double => Fam::Double,
        Type::Decimal { .. } => Fam::Dec,
        Type::Varchar => Fam::Text,
        Type::Blob => Fam::Blob,
        Type::Date => Fam::Date,
        Type::Time => Fam::Time,
        Type::Timestamp => Fam::Ts,
        Type::TimestampTz => Fam::TsTz,
        Type::Interval => Fam::Interval,
        _ => Fam::Other,
    }
}

fn int_ty(t: &Type) -> IntTy {
    let (bits, signed) = match t {
        Type::TinyInt => (8, true),
        Type::SmallInt => (16, true),
        Type::Integer => (32, true),
        Type::HugeInt => (128, true),
        Type::UTinyInt => (8, false),
        Type::USmallInt => (16, false),
        Type::UInteger => (32, false),
        Type::UBigInt => (64, false),
        Type::UHugeInt => (128, false),
        _ => (64, true),
    };
    IntTy { bits, signed }
}

/// A stored value for the SQL evaluator; values it does not compute with pass through as M.
fn sql_value(v: bicraft_duckdb::Value, t: &Type) -> Res<Val> {
    use bicraft_duckdb::Value as D;
    let other = |v: D, name: &'static str| -> Res<Val> { Ok(Val::Other(m_value(v)?, name)) };
    Ok(match (v, t) {
        (D::Null, _) => Val::Null,
        (v, Type::Variant) => other(v, "VARIANT")?,
        (D::Bool(b), _) => Val::Bool(b),
        (D::Int(i), t) => Val::Int(i128::from(i), int_ty(t), false),
        (D::UInt(u), t) => Val::Int(i128::from(u), int_ty(t), false),
        (D::Int128(i), t) => Val::Int(i, int_ty(t), false),
        (D::UInt128(u), t) => match i128::try_from(u) {
            Ok(i) => Val::Int(i, int_ty(t), false),
            Err(_) => return other(D::UInt128(u), "UHUGEINT"),
        },
        (D::Float(x), _) => Val::Float(x),
        // (a row group gives its FLOATs so)
        (D::Double(x), Type::Float) => Val::Float(x as f32),
        (D::Double(x), _) => Val::Real(x),
        (D::Decimal { value, scale }, _) => Val::Dec(value, scale),
        (D::Text(s), Type::Enum(_)) => other(D::Text(s), "ENUM")?,
        (D::Text(s), Type::Geometry) => other(D::Text(s), "GEOMETRY")?,
        (D::Text(s), _) => Val::Text(Rc::from(s)),
        (D::Blob(b), _) => Val::Blob(Rc::from(b)),
        // ±infinity stay M values (error cells), not dates to compute with
        (D::Date(d), _) if d == i32::MAX || d == -i32::MAX => other(D::Date(d), "DATE")?,
        (D::Date(d), _) => Val::Date(d),
        (D::Time(us), _) => Val::Time(us),
        (D::Timestamp(us), _) if us == i64::MAX || us == -i64::MAX => other(D::Timestamp(us), "TIMESTAMP")?,
        (D::Timestamp(us), _) => Val::Ts(us),
        (D::TimestampTz(us), _) => Val::TsTz(us),
        (v @ D::TimestampNs(_), _) => other(v, "TIMESTAMP_NS")?,
        (v @ D::TimeNs(_), _) => other(v, "TIME_NS")?,
        (v @ D::TimeTz { .. }, _) => other(v, "TIME WITH TIME ZONE")?,
        (v @ D::Bit(_), _) => other(v, "BIT")?,
        (v @ D::BigNum { .. }, _) => other(v, "BIGNUM")?,
        (D::Interval { months, days, micros }, _) => {
            Val::Interval([i64::from(months), i64::from(days), micros])
        }
        (v @ D::Uuid(_), _) => other(v, "UUID")?,
        (v, _) => other(v, "nested")?,
    })
}

/// A table's rows for the SQL evaluator, in order; a column BIcraft does not read keeps its place,
/// each cell an error value.
fn sql_rows<'d>(db: &'d Database, t: &'d TableInfo) -> Res<impl Iterator<Item = Res<Vec<Val>>> + 'd> {
    let shown = format!("{}.{}", t.schema, t.name);
    let readable: Vec<usize> = (0..t.columns.len())
        .filter(|&i| t.columns.get(i).is_some_and(|c| c.unsupported.is_none()))
        .collect();
    let rows = match db.rows(t, &readable) {
        Ok(r) => r,
        Err(e) => return read_err(&shown, e),
    };
    Ok(rows.map(move |row| match row {
        Ok(r) => placed(t, r),
        Err(e) => read_err(&shown, e),
    }))
}

/// A row of the columns read, each in its place among the table's.
fn placed(t: &TableInfo, row: Vec<bicraft_duckdb::Value>) -> Res<Vec<Val>> {
    let mut cells = row.into_iter();
    let mut values = Vec::with_capacity(t.columns.len());
    for c in &t.columns {
        values.push(match &c.unsupported {
            Some(why) => Val::Other(
                cell_error(format!("BIcraft does not read this DuckDB column: {why}.")),
                "unreadable",
            ),
            None => sql_value(cells.next().unwrap_or_default(), &c.ty)?,
        });
    }
    Ok(values)
}

/// A table's rows and columns for the SQL evaluator.
fn read_rel(interp: &mut Interp, db: &Database, t: &TableInfo) -> Res<Rel> {
    let width = t.columns.len() as u64;
    let mut rows = Store::new(t.columns.len());
    for row in sql_rows(db, t)? {
        let row = row?;
        interp.check_rows(rows.len().saturating_add(1))?;
        interp.tick(width.max(1))?;
        rows.push(&row);
    }
    compute(interp, t, Rel { cols: metas(t), rows })
}

/// The places of the columns whose values are in the file and read.
pub(in crate::m) fn stored(t: &TableInfo) -> Vec<usize> {
    let places = t.columns.iter().enumerate();
    places
        .filter(|(_, c)| c.unsupported.is_none())
        .map(|(at, _)| at)
        .collect()
}

/// Rows of the [`stored`] columns of a table, with its other columns computed or error cells, as [`read_rel`] has them.
pub(in crate::m) fn computed_rows(
    interp: &mut Interp,
    t: &TableInfo,
    rows: Vec<Vec<bicraft_duckdb::Value>>,
) -> Res<Rel> {
    let mut held = Store::new(t.columns.len());
    for row in rows {
        held.push(&placed(t, row)?);
    }
    let rows = held;
    compute(interp, t, Rel { cols: metas(t), rows })
}

/// Fills the generated columns of `t`'s rows.
fn compute(interp: &mut Interp, t: &TableInfo, rel: Rel) -> Res<Rel> {
    let computed = t.columns.iter().enumerate().filter_map(|(at, c)| {
        // (DuckDB gives the column the type it declares)
        let sql = c.generated.as_ref()?.as_ref().map_err(Clone::clone);
        Some(generated::Generated {
            at,
            name: &c.name,
            sql: sql.map(|sql| format!("CAST({sql} AS {})", c.ty.name())),
        })
    });
    generated::compute(interp, Dialect::Duckdb, computed.collect(), rel, &|_, v| Ok(v))
}

/// Whether a column has values: in the file, or computed.
pub(in crate::m) fn has_values(c: &bicraft_duckdb::ColumnInfo) -> bool {
    c.unsupported.is_none() || c.generated.is_some() && c.ty.is_supported()
}

/// A table's columns for the SQL evaluator.
fn metas(t: &TableInfo) -> Vec<ColMeta> {
    t.columns
        .iter()
        .map(|c| ColMeta {
            name: Rc::from(c.name.as_str()),
            ty: m_type(&c.ty),
            typed: true,
            aff: ' ',
            fam: if has_values(c) { fam(&c.ty) } else { Fam::Other },
            int: (has_values(c) && fam(&c.ty) == Fam::Int).then(|| int_ty(&c.ty)),
            dec: match &c.ty {
                Type::Decimal { scale, .. } if has_values(c) => Some(*scale),
                _ => None,
            },
            unnamed: None,
            // BIcraft follows none of DuckDB's collations: comparing by one is refused
            coll: c.collation.as_ref().map(|_| Coll::Unknown),
            merged: false,
            filled: false,
        })
        .collect()
}

/// The tables and views of a DuckDB file, as the SQL evaluator reads them: an unqualified name
/// is looked up in the schema of the view being expanded, then in `main`.
/// A name with its database is this file's when the database is the file's name, or one its
/// views were created under (DuckDB records their statements as typed, with the name the file was
/// attached as); any other names another database, which the file does not hold.
struct DuckCatalog {
    db: Rc<Database>,
    names: Vec<String>,
}

impl DuckCatalog {
    fn new(db: &Rc<Database>, path: &str) -> DuckCatalog {
        let mut names = vec![catalog_name(path)];
        for v in db.views() {
            let path = view_path(&v.sql, Dialect::Duckdb);
            let database = match path.as_slice() {
                [database, _, _] => database,
                [database, _] if !database.eq_ignore_ascii_case(&v.schema) => database,
                _ => continue,
            };
            if !names.iter().any(|n| n.eq_ignore_ascii_case(database)) {
                names.push(database.clone());
            }
        }
        DuckCatalog {
            db: Rc::clone(db),
            names,
        }
    }

    fn is_this(&self, database: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(database))
    }

    fn find_in(&self, schema: &str, name: &str) -> Option<Found> {
        if let Ok(t) = self.db.table(schema, name) {
            return Some(Found::Table(TableKey {
                schema: t.schema.clone(),
                name: t.name.clone(),
            }));
        }
        self.db
            .views()
            .iter()
            .find(|v| v.schema.eq_ignore_ascii_case(schema) && v.name.eq_ignore_ascii_case(name))
            .map(|v| {
                Found::View(ViewDef {
                    schema: v.schema.clone(),
                    name: v.name.clone(),
                    sql: v.sql.clone(),
                    columns: v.columns.clone(),
                })
            })
    }
}

impl Catalog for DuckCatalog {
    fn dialect(&self) -> Dialect {
        Dialect::Duckdb
    }

    fn find(&self, t: &TableRef, scope: Option<&str>) -> Res<Found> {
        let (schema, name) = (t.schema.as_deref(), t.name.as_str());
        let found = match (t.catalog.as_deref(), schema) {
            // `outer.inner.table` too, a table of a schema inside another
            (Some(c), Some(s)) => match self.find_in(&format!("{c}.{s}"), name) {
                None if !self.is_this(c) => {
                    return err(
                        "DataSource.Error",
                        format!(
                            "`{c}.{s}.{name}` is in another database than the DuckDB file: BIcraft reads one file at a time."
                        ),
                    );
                }
                None => self.find_in(s, name),
                found => found,
            },
            (_, Some(s)) => self
                .find_in(s, name)
                .or_else(|| self.is_this(s).then(|| self.find_in("main", name)).flatten()),
            (_, None) => scope
                .and_then(|s| self.find_in(s, name))
                .or_else(|| self.find_in("main", name)),
        };
        match found {
            Some(f) => Ok(f),
            None => err(
                "DataSource.Error",
                format!(
                    "The DuckDB database has no table or view `{}{name}`.",
                    schema.map(|s| format!("{s}.")).unwrap_or_default()
                ),
            ),
        }
    }

    fn read(&self, interp: &mut Interp, key: &TableKey) -> Res<Rel> {
        match self.db.table(&key.schema, &key.name) {
            Ok(t) => read_rel(interp, &self.db, t),
            Err(e) => err("DataSource.Error", format!("{e}.")),
        }
    }

    fn columns(&self, key: &TableKey) -> Option<Vec<ColMeta>> {
        self.db.table(&key.schema, &key.name).ok().map(metas)
    }

    fn rows(&self, key: &TableKey) -> Option<RowsOf<'_>> {
        let t = self.db.table(&key.schema, &key.name).ok()?;
        // (computed on rows that are held)
        if t.columns.iter().any(|c| c.generated.is_some()) {
            return None;
        }
        Some(Box::new(sql_rows(&self.db, t).ok()?))
    }
}

/// The name DuckDB gives the database of a file: the file name without its extension.
fn catalog_name(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "database".into())
}

fn nav_table(interp: &mut Interp, rows: Vec<Vec<Value>>, with_item: bool) -> Res<Value> {
    let mut columns = vec![
        col("Name", MType::prim(Kind::Text)),
        col("Data", MType::prim(Kind::Table)),
    ];
    if with_item {
        columns.push(col("Schema", MType::prim(Kind::Text)));
        columns.push(col("Item", MType::prim(Kind::Text)));
    }
    columns.push(col("Kind", MType::prim(Kind::Text)));
    make(interp, columns, rows)
}

/// `Odbc.DataSource` over a DuckDB file: with hierarchical navigation, the database (`Kind`
/// "Database"), its schemas ("Schema"), then their tables ("Table") and views ("View"); without,
/// one table of every table and view with `Name`, `Data`, `Schema`, `Item` and `Kind`. Each
/// `Data` is read the first time it is used.
pub(super) fn source(interp: &mut Interp, function: &str, path: &str, opts: &Value) -> Res<Value> {
    let hierarchical = options(
        function,
        opts,
        &["HierarchicalNavigation", "CreateNavigationProperties"],
    )?;
    let db = Rc::new(open(interp, path)?);
    let items = |schema: &str| -> Vec<Vec<Value>> {
        let tables = db
            .tables()
            .iter()
            .filter(|t| t.schema == schema)
            .map(|t| (t.name.as_str(), "Table", lazy_table(&db, &t.schema, &t.name)));
        let views = db
            .views()
            .iter()
            .filter(|v| v.schema == schema)
            .map(|v| (v.name.as_str(), "View", view_data(&db, path, v)));
        tables
            .chain(views)
            .map(|(name, kind, data)| {
                vec![
                    Value::text(name),
                    data,
                    Value::text(schema),
                    Value::text(name),
                    Value::text(kind),
                ]
            })
            .collect()
    };
    if !hierarchical {
        let rows = db.schemas().iter().flat_map(|s| items(s)).collect();
        return nav_table(interp, rows, true);
    }
    let mut schemas = Vec::new();
    for s in db.schemas() {
        let data = nav_table(interp, items(s), true)?;
        schemas.push(vec![Value::text(s.as_str()), data, Value::text("Schema")]);
    }
    let schemas = nav_table(interp, schemas, false)?;
    nav_table(
        interp,
        vec![vec![
            Value::text(catalog_name(path)),
            schemas,
            Value::text("Database"),
        ]],
        false,
    )
}

/// `Odbc.Query` over a DuckDB file: runs the statement with BIcraft's SQL subset
/// (docs/formats/local-sql.md); SQL outside it is refused by name.
pub(super) fn query(interp: &mut Interp, function: &str, path: &str, sql: &str, opts: &Value) -> Res<Value> {
    options(function, opts, &[])?;
    let q = match parse(sql, Dialect::Duckdb) {
        Ok(q) => q,
        Err(e) => return unsupported(format!("`{function}` over a DuckDB file: {e}")),
    };
    let db = Rc::new(open(interp, path)?);
    Ok(Value::Table(query_table(
        interp,
        &DuckCatalog::new(&db, path),
        &q,
    )?))
}

/// A statement over a DuckDB file, as the SQL evaluator's rows (the tests compare them with
/// DuckDB's recorded answers).
#[cfg(test)]
pub(crate) fn sql_rel(interp: &mut Interp, path: &str, sql: &str) -> Res<Rel> {
    use crate::m::local_sql::exec::run_query;
    let q = match parse(sql, Dialect::Duckdb) {
        Ok(q) => q,
        Err(e) => return unsupported(e.to_string()),
    };
    let db = Rc::new(open(interp, path)?);
    run_query(interp, &DuckCatalog::new(&db, path), &q)
}

/// Whether a statement over a DuckDB file is run row by row into columns.
#[cfg(test)]
pub(crate) fn sql_streams(interp: &mut Interp, path: &str, sql: &str) -> bool {
    let (Ok(q), Ok(db)) = (parse(sql, Dialect::Duckdb), open(interp, path)) else {
        return false;
    };
    let cat = DuckCatalog::new(&Rc::new(db), path);
    crate::m::local_sql::exec::streamed(interp, &cat, &q, None, &[]).is_some()
}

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

use std::path::{Path, PathBuf};
use std::rc::Rc;

use bicraft_duckdb::{Database, Error as DuckError, TableInfo, Type, ViewInfo};

use super::conv_err;
use super::files::{companion_contents, file_contents, file_to_stream};
use super::misc::binary;
use super::odbc::{as_data_error, view_error};
use super::parquet::{UNIX_DAY, ranged};
use super::table::{col, make};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, MS_PER_DAY};
use crate::m::local_sql::exec::{
    Catalog, ColMeta, Fam, Found, Rel, TableKey, ViewDef, run_query, run_view, to_table,
};
use crate::m::local_sql::val::{IntTy, Val};
use crate::m::local_sql::{Dialect, parse, parse_view};
use crate::m::value::{
    Facet, Flow, Kind, LazyTable, MType, Num, Record, Res, Table, Value, err, unsupported,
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
    let bytes = binary(&file_contents(interp, &[Value::text(path)])?)?;
    if bytes.get(8..12) != Some(b"DUCK") {
        return err("DataFormat.Error", format!("'{path}' is not a DuckDB database."));
    }
    let bytes = Rc::try_unwrap(bytes).unwrap_or_else(|b| (*b).clone());
    let mut db = match Database::open(bytes) {
        Ok(db) => db,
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
        let log = binary(&companion_contents(interp, &format!("{path}.wal"))?)?;
        let next = if filled(&checkpoint) {
            binary(&companion_contents(interp, &format!("{path}.wal.checkpoint"))?)?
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
fn m_type(t: &Type) -> MType {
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
        Type::TimestampTz => MType::prim(Kind::DateTimeZone),
        Type::Interval => MType::prim(Kind::Duration),
        Type::Uuid | Type::Enum(_) | Type::Bit => MType::prim(Kind::Text),
        Type::List(_) | Type::Array(..) | Type::Map(..) => MType::prim(Kind::List),
        Type::Struct(_) => MType::prim(Kind::Record),
        // a UNION's members may each have their own type
        Type::Union(_) | Type::Unsupported(_) => MType::any(),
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

/// An INTERVAL as an M duration, to the millisecond: a month counts 30 days, as DuckDB counts
/// one when it turns an interval into a length of time (`Interval::DAYS_PER_MONTH`).
fn interval_millis(months: i32, days: i32, micros: i64) -> Option<i64> {
    let days = i128::from(months) * 30 + i128::from(days);
    let micros = days * i128::from(MS_PER_DAY) * 1000 + i128::from(micros);
    i64::try_from(micros / 1000).ok()
}

/// A DuckDB timestamp (microseconds since 1970) as M milliseconds since 1899-12-30, floored.
fn m_millis(us: i64) -> Option<i64> {
    us.div_euclid(1000).checked_add(UNIX_DAY * MS_PER_DAY)
}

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

fn cell_error(message: String) -> Value {
    match err::<Value>("DataFormat.Error", message) {
        Err(Flow::Err(e)) => Value::Error(e),
        _ => Value::Null,
    }
}

fn m_value(v: bicraft_duckdb::Value) -> Res<Value> {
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
        D::Time(us) if (0..MS_PER_DAY * 1000).contains(&us) => Value::Time(us / 1000),
        D::Time(_) => out_of_range(),
        D::TimeNs(ns) if (0..MS_PER_DAY * 1_000_000).contains(&ns) => Value::Time(ns / 1_000_000),
        D::TimeNs(_) => out_of_range(),
        D::TimeTz { micros, .. } if (0..MS_PER_DAY * 1000).contains(&micros) => Value::Time(micros / 1000),
        D::TimeTz { .. } => out_of_range(),
        D::Bit(bits) => Value::text(bits),
        D::BigNum { negative, magnitude } => bignum_value(negative, &magnitude),
        D::Timestamp(us) => match m_millis(us) {
            Some(ms) => ranged(Value::DateTime(ms))?,
            None => out_of_range(),
        },
        D::TimestampTz(us) => match m_millis(us) {
            Some(ms) => ranged(Value::DateTimeZone(ms, 0))?,
            None => out_of_range(),
        },
        // ±infinity, like any value outside M's years, are error cells
        D::TimestampNs(ns) if ns == i64::MAX || ns == -i64::MAX => out_of_range(),
        D::TimestampNs(ns) => match m_millis(ns.div_euclid(1000)) {
            Some(ms) => ranged(Value::DateTime(ms))?,
            None => out_of_range(),
        },
        D::Interval { months, days, micros } => match interval_millis(months, days, micros) {
            Some(ms) => Value::Duration(ms),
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
    let mut rows = Vec::new();
    for row in rows_iter {
        let row = match row {
            Ok(r) => r,
            Err(e) => return read_err(&shown, e),
        };
        interp.check_rows(rows.len().saturating_add(1))?;
        interp.tick(width.max(1))?;
        let mut cells = row.into_iter();
        let mut values = Vec::with_capacity(t.columns.len());
        for e in &errors {
            values.push(match e {
                Some(e) => e.clone(),
                None => m_value(cells.next().unwrap_or_default())?,
            });
        }
        rows.push(values);
    }
    let columns = t
        .columns
        .iter()
        .map(|c| col(Rc::from(c.name.as_str()), m_type(&c.ty)))
        .collect();
    match make(interp, columns, rows)? {
        Value::Table(t) => Ok(t),
        other => conv_err(&other, "Table"),
    }
}

fn lazy_table(db: &Rc<Database>, schema: &str, name: &str) -> Value {
    let (db, schema, name) = (Rc::clone(db), schema.to_string(), name.to_string());
    Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
        let t = match db.table(&schema, &name) {
            Ok(t) => t,
            Err(e) => return err("DataSource.Error", format!("{e}.")),
        };
        read_table(interp, &db, t)
    }))))
}

/// A view's `Data`: its query, run with BIcraft's SQL subset the first time it is used, or the
/// error naming the SQL BIcraft does not run. A view whose SQL DuckDB did not record loads its
/// table when it is `SELECT * FROM` one table.
fn view_data(db: &Rc<Database>, v: &ViewInfo) -> Value {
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
    let cat = DuckCatalog(Rc::clone(db));
    Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
        as_data_error(run_view(interp, &cat, &def).and_then(|rel| to_table(interp, rel)))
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
        (D::Bool(b), _) => Val::Bool(b),
        (D::Int(i), t) => Val::Int(i128::from(i), int_ty(t), false),
        (D::UInt(u), t) => Val::Int(i128::from(u), int_ty(t), false),
        (D::Int128(i), t) => Val::Int(i, int_ty(t), false),
        (D::UInt128(u), t) => match i128::try_from(u) {
            Ok(i) => Val::Int(i, int_ty(t), false),
            Err(_) => return other(D::UInt128(u), "UHUGEINT"),
        },
        (D::Float(x), _) => Val::Float(x),
        (D::Double(x), _) => Val::Real(x),
        (D::Decimal { value, scale }, _) => Val::Dec(value, scale),
        (D::Text(s), Type::Enum(_)) => other(D::Text(s), "ENUM")?,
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
        (v @ D::Interval { .. }, _) => other(v, "INTERVAL")?,
        (v @ D::Uuid(_), _) => other(v, "UUID")?,
        (v, _) => other(v, "nested")?,
    })
}

/// A table's rows and columns for the SQL evaluator; a column BIcraft does not read keeps its
/// place, each cell an error value.
fn read_rel(interp: &mut Interp, db: &Database, t: &TableInfo) -> Res<Rel> {
    let shown = format!("{}.{}", t.schema, t.name);
    let readable: Vec<usize> = (0..t.columns.len())
        .filter(|&i| t.columns.get(i).is_some_and(|c| c.unsupported.is_none()))
        .collect();
    let rows_iter = match db.rows(t, &readable) {
        Ok(r) => r,
        Err(e) => return read_err(&shown, e),
    };
    let width = t.columns.len() as u64;
    let mut rows = Vec::new();
    for row in rows_iter {
        let row = match row {
            Ok(r) => r,
            Err(e) => return read_err(&shown, e),
        };
        interp.check_rows(rows.len().saturating_add(1))?;
        interp.tick(width.max(1))?;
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
        rows.push(values);
    }
    let cols = t
        .columns
        .iter()
        .map(|c| ColMeta {
            name: Rc::from(c.name.as_str()),
            ty: m_type(&c.ty),
            typed: true,
            aff: ' ',
            fam: if c.unsupported.is_some() {
                Fam::Other
            } else {
                fam(&c.ty)
            },
            int: (c.unsupported.is_none() && fam(&c.ty) == Fam::Int).then(|| int_ty(&c.ty)),
            unnamed: None,
        })
        .collect();
    Ok(Rel { cols, rows })
}

/// The tables and views of a DuckDB file, as the SQL evaluator reads them: an unqualified name
/// is looked up in the schema of the view being expanded, then in `main`.
struct DuckCatalog(Rc<Database>);

impl DuckCatalog {
    fn find_in(&self, schema: &str, name: &str) -> Option<Found> {
        if let Ok(t) = self.0.table(schema, name) {
            return Some(Found::Table(TableKey {
                schema: t.schema.clone(),
                name: t.name.clone(),
            }));
        }
        self.0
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

    fn find(&self, schema: Option<&str>, name: &str, scope: Option<&str>) -> Res<Found> {
        let found = match schema {
            Some(s) => self.find_in(s, name),
            None => scope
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
        match self.0.table(&key.schema, &key.name) {
            Ok(t) => read_rel(interp, &self.0, t),
            Err(e) => err("DataSource.Error", format!("{e}.")),
        }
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
            .map(|v| (v.name.as_str(), "View", view_data(&db, v)));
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
    let rel = run_query(interp, &DuckCatalog(db), &q)?;
    Ok(Value::Table(to_table(interp, rel)?))
}

/// A statement over a DuckDB file, as the SQL evaluator's rows (the tests compare them with
/// DuckDB's recorded answers).
#[cfg(test)]
pub(crate) fn sql_rel(interp: &mut Interp, path: &str, sql: &str) -> Res<Rel> {
    let q = match parse(sql, Dialect::Duckdb) {
        Ok(q) => q,
        Err(e) => return unsupported(e.to_string()),
    };
    let db = Rc::new(open(interp, path)?);
    run_query(interp, &DuckCatalog(db), &q)
}

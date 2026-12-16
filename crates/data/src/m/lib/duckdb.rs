//! `Odbc.DataSource` and `Odbc.Query` over a DuckDB database file, when the connection string
//! names DuckDB's ODBC driver (`sources::DUCKDB_DRIVERS`): BIcraft reads the file itself with
//! `bicraft-duckdb`, no driver needed (docs/formats/duckdb.md, *As a data source*).
//!
//! Role: load duckdb connector
//!
//! The file is read like `File.Contents` reads one: under the allowed file roots, within the
//! byte cap, stamped for the refresh cache and under the privacy firewall as a file. A database
//! whose `.wal` file still holds changes is refused, since its rows are not all in the file yet.
//! With `HierarchicalNavigation=true` the navigation goes database, schema, then tables and
//! views; without it, one flat table of every table and view with its schema.

use std::path::Path;
use std::rc::Rc;

use bicraft_duckdb::{Database, Error as DuckError, TableInfo, Type, ViewInfo};

use super::conv_err;
use super::files::{file_contents, file_to_stream};
use super::misc::binary;
use super::parquet::{UNIX_DAY, ranged};
use super::table::{col, make};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, MS_PER_DAY};
use crate::m::value::{Facet, Flow, Kind, LazyTable, MType, Num, Res, Table, Value, err, unsupported};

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

/// The database at `path`; refused while its write-ahead log holds changes.
fn open(interp: &mut Interp, path: &str) -> Res<Database> {
    let (full, _) = file_to_stream(interp, path)?;
    let mut wal = full.into_os_string();
    wal.push(".wal");
    let wal = std::path::PathBuf::from(wal);
    // stamped even when missing, so a log that appears later is not hidden by the cache
    interp.mark_source(crate::stamp::SourceKind::File, &wal);
    if std::fs::metadata(&wal).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return err(
            "DataSource.Error",
            format!(
                "The DuckDB database '{path}' has changes still in its write-ahead log ('{}'): open it \
                 in DuckDB and run CHECKPOINT (or close DuckDB), then refresh.",
                wal.to_string_lossy()
            ),
        );
    }
    let bytes = binary(&file_contents(interp, &[Value::text(path)])?)?;
    if bytes.get(8..12) != Some(b"DUCK") {
        return err("DataFormat.Error", format!("'{path}' is not a DuckDB database."));
    }
    let bytes = Rc::try_unwrap(bytes).unwrap_or_else(|b| (*b).clone());
    match Database::open(bytes) {
        Ok(db) => Ok(db),
        Err(e @ DuckError::Unsupported(_)) => err(
            "DataSource.Error",
            format!("BIcraft does not read the DuckDB database '{path}': {e}."),
        ),
        Err(e) => err(
            "DataFormat.Error",
            format!("'{path}' is not a readable DuckDB database: {e}."),
        ),
    }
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
        Type::HugeInt | Type::UBigInt | Type::UHugeInt => MType::prim(Kind::Number),
        Type::Float => num(Facet::Single),
        Type::Double => num(Facet::Double),
        Type::Decimal { .. } => num(Facet::Decimal),
        Type::Varchar => MType::prim(Kind::Text),
        Type::Blob => MType::prim(Kind::Binary),
        Type::Date => MType::prim(Kind::Date),
        Type::Time => MType::prim(Kind::Time),
        Type::Timestamp => MType::prim(Kind::DateTime),
        Type::TimestampTz => MType::prim(Kind::DateTimeZone),
        Type::Unsupported(_) => MType::any(),
    }
}

/// A DuckDB timestamp (microseconds since 1970) as M milliseconds since 1899-12-30, floored.
fn m_millis(us: i64) -> Option<i64> {
    us.div_euclid(1000).checked_add(UNIX_DAY * MS_PER_DAY)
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
        D::Timestamp(us) => match m_millis(us) {
            Some(ms) => ranged(Value::DateTime(ms))?,
            None => out_of_range(),
        },
        D::TimestampTz(us) => match m_millis(us) {
            Some(ms) => ranged(Value::DateTimeZone(ms, 0))?,
            None => out_of_range(),
        },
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

/// A view's `Data`: the table it reads when it is `SELECT * FROM` one table, else the error
/// saying BIcraft does not run its SQL.
fn view_data(db: &Rc<Database>, v: &ViewInfo) -> Value {
    match db.view_table(v) {
        Some(t) => lazy_table(db, &t.schema, &t.name),
        None => match err::<Value>(
            "DataSource.Error",
            format!(
                "BIcraft does not run SQL views: `{}.{}` is not loadable (load the tables it reads and \
                 rebuild it in Power Query).",
                v.schema, v.name
            ),
        ) {
            Err(Flow::Err(e)) => Value::Error(e),
            _ => Value::Null,
        },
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

/// `Odbc.Query` over a DuckDB file: runs only `SELECT * FROM [schema.]table` (BIcraft has no
/// SQL engine); any other statement is refused. `table` is what [`super::odbc`] read from the
/// statement.
pub(super) fn query(
    interp: &mut Interp,
    function: &str,
    path: &str,
    table: Option<(Option<String>, String)>,
    opts: &Value,
) -> Res<Value> {
    options(function, opts, &[])?;
    let Some((schema, name)) = table else {
        return unsupported(format!(
            "`{function}` over a DuckDB file runs only `SELECT * FROM <table>` (BIcraft has no SQL \
             engine); load the table with Odbc.DataSource and shape it in Power Query"
        ));
    };
    let db = open(interp, path)?;
    let schema = schema.unwrap_or_else(|| "main".into());
    let t = match db.table(&schema, &name) {
        Ok(t) => t.clone(),
        Err(_) => match db
            .views()
            .iter()
            .find(|v| v.schema.eq_ignore_ascii_case(&schema) && v.name.eq_ignore_ascii_case(&name))
            .and_then(|v| db.view_table(v))
        {
            Some(t) => t.clone(),
            None => {
                return err(
                    "DataSource.Error",
                    format!("The DuckDB database has no table `{schema}.{name}` BIcraft reads."),
                );
            }
        },
    };
    Ok(Value::Table(read_table(interp, &db, &t)?))
}

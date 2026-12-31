//! `Odbc.DataSource` and `Odbc.Query`: over a SQLite database file when the connection string
//! names a SQLite ODBC driver (`sources::SQLITE_DRIVERS`), which BIcraft reads itself with
//! `bicraft-sqlite`, no driver needed (docs/formats/sqlite.md, *As a data source*); over a
//! DuckDB database file when it names DuckDB's driver, read by [`super::duckdb`]; through
//! BIcraft's own SQL Server, PostgreSQL, MySQL, MariaDB, Snowflake, ClickHouse, Databricks,
//! Spark, Db2, Impala, Hive LLAP, Informix, Exasol, Vertica or SAP HANA connector when it names
//! one of their drivers (`odbc_drivers`,
//! docs/formats/odbc.md). Any other ODBC connection reads a database BIcraft
//! never opens: it raises the external-source error, naming the DSN or driver.
//!
//! Role: load sqlite connector
//!
//! The file is read like `File.Contents` reads one: under the allowed file roots (a relative path
//! from the first root), within the byte cap, stamped for the refresh cache and under the
//! privacy firewall as a file. A WAL-mode database has the committed frames of its `-wal` file
//! applied, so the rows are those SQLite would read.

use std::borrow::Cow;
use std::rc::Rc;

use bicraft_sqlite::{Affinity, ColumnInfo, Database, Error as SqlError, Generated, TableInfo};

use crate::m::local_sql::ast::TableRef;
use crate::m::local_sql::collate::Coll;
use crate::m::local_sql::exec::{
    Catalog, ColMeta, Fam, Found, Rel, RowsOf, TableKey, ViewDef, query_table, run_query as run_sql,
    to_table, view_table,
};
use crate::m::local_sql::val::{self, Val};
use crate::m::local_sql::{Dialect, parse, parse_view};

use super::files::{database_companion, database_contents, file_to_stream};
use super::misc::binary;
use super::table::{col, make, make_rows};
use super::{Builtin, arg, b, conv_err};
use crate::m::cols::{Cell, Joined, Rows};
use crate::m::odbc_drivers::{self, Family, Param, Reach, Statement, Target};
use crate::m::sources::{duckdb_file_of, is_duckdb_driver, is_sqlite_driver, sqlite_file_of};
use crate::m::value::{
    Facet, Flow, Kind, LazyTable, MType, Num, Res, Stored, Table, Value, err, fatal, unsupported,
};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Odbc.DataSource", 1, 2, odbc_data_source),
    b("Odbc.Query", 2, 3, odbc_query),
];

/// The `key=value` pairs of a connection string, or of a connection record (text or number
/// values, as Learn documents the record form).
fn pairs_of(v: &Value) -> Res<Vec<(String, String)>> {
    match v {
        Value::Text(t) => match odbc_drivers::parse(t) {
            Ok(p) => Ok(p),
            Err(e) => err("DataSource.Error", format!("{e}.")),
        },
        Value::Record(r) => record_pairs(r),
        other => conv_err(other, "Text"),
    }
}

/// The properties of a connection record: its fields, text or numbers (the record form Learn
/// documents for `Odbc.DataSource` and `OleDb.DataSource`).
pub(super) fn record_pairs(r: &crate::m::value::Record) -> Res<Vec<(String, String)>> {
    let mut out = Vec::with_capacity(r.values.len());
    for (name, value) in r.names.iter().zip(&r.values) {
        match value {
            Value::Text(t) => out.push((name.to_string(), t.to_string())),
            Value::Number(n) => out.push((name.to_string(), n.f().to_string())),
            other => return conv_err(other, "Text"),
        }
    }
    Ok(out)
}

/// What a connection string reaches.
enum Conn {
    /// A SQLite database file.
    Sqlite(String),
    /// A DuckDB database file.
    Duckdb(String),
    /// A database of a driver BIcraft stands in for.
    Mapped(Target),
}

/// The SQLite file or the connector call the connection names; a DSN or any other driver is an
/// external source, refused with its name.
fn connection(function: &str, pairs: Vec<(String, String)>) -> Res<Conn> {
    if let Some(path) = sqlite_file_of(&pairs) {
        return Ok(Conn::Sqlite(path));
    }
    if odbc_drivers::get(&pairs, "driver").is_some_and(is_sqlite_driver) {
        return err(
            "DataSource.Error",
            "The SQLite connection string names no database file (database=…).",
        );
    }
    if let Some(path) = duckdb_file_of(&pairs) {
        return Ok(Conn::Duckdb(path));
    }
    if odbc_drivers::get(&pairs, "driver").is_some_and(is_duckdb_driver) {
        return err(
            "DataSource.Error",
            "The DuckDB connection string names no database file (database=…; BIcraft reads no \
             in-memory database).",
        );
    }
    match odbc_drivers::reach(&pairs) {
        Ok(Reach::Mapped(t)) => Ok(Conn::Mapped(t)),
        Ok(Reach::External(why)) => fatal(crate::Error::ExternalSource(format!(
            "`{function}`: {why} (the query is kept as written)"
        ))),
        Err(why) => unsupported(format!("`{function}`: {why}")),
    }
}

/// The options of an ODBC (or OLE DB) call over a mapped driver forwarded to its connector's
/// function (`ConnectionTimeout`, `CommandTimeout`, and `HierarchicalNavigation` for SQL Server);
/// those that change nothing here
/// (`CreateNavigationProperties`; `SqlCompatibleWindowsAuth`, which shapes a Windows sign-in
/// BIcraft does not make) are dropped, any other is refused.
fn mapped_options(function: &str, v: &Value, t: &Target) -> Res<Vec<(Rc<str>, Value)>> {
    let r = match v {
        Value::Null => return Ok(Vec::new()),
        Value::Record(r) => r,
        other => return conv_err(other, "Record"),
    };
    let navigation = function.ends_with(".DataSource");
    let mut out = Vec::new();
    for (name, value) in r.names.iter().zip(&r.values) {
        let value = value.clone().check()?;
        match &**name {
            "ConnectionTimeout" | "CommandTimeout" if t.takes_options => out.push((Rc::clone(name), value)),
            "SqlCompatibleWindowsAuth" => {}
            "CreateNavigationProperties" if navigation => {}
            "HierarchicalNavigation" if navigation && t.family == Family::SqlServer => {
                out.push((Rc::clone(name), value));
            }
            "HierarchicalNavigation"
                if navigation && matches!(value, Value::Logical(false) | Value::Null) => {}
            n => {
                return unsupported(format!(
                    "`{function}` option `{n}` over BIcraft's {} connector",
                    t.kind
                ));
            }
        }
    }
    Ok(out)
}

/// The node the connector call a mapped driver stands for reaches: the navigation root of
/// `Sql.Database`, `PostgreSQL.Database`, `Snowflake.Databases`, … with the arguments the
/// connection string names, under that connector's credentials and privacy level, then the
/// database and schema the string names ([`Target::path`]). `query` is the statement of
/// `Odbc.Query` when it runs as the function's `Query` option. Without the connector allowed,
/// the database is an external source, as the function's own call would be.
fn open_mapped(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    t: &Target,
    mut options: Vec<(Rc<str>, Value)>,
    query: Option<&str>,
) -> Res<Value> {
    if interp.connector(t.function).is_none() {
        return fatal(crate::Error::ExternalSource(format!(
            "`{function}` reaches its database through BIcraft's {} connector, which this \
             evaluation does not allow (allow_connectors: [\"{}\"]); the query is kept as written",
            t.kind, t.kind
        )));
    }
    let mut args = vec![Value::text(t.server.as_str())];
    for p in &t.args {
        args.push(match p {
            Param::Text(s) => Value::text(s.as_str()),
            Param::Number(n) => Value::Number(Num::int(i128::from(*n))),
            Param::Null => Value::Null,
        });
    }
    for (name, value) in &t.options {
        options.push((Rc::from(*name), Value::text(value.as_str())));
    }
    if let Some(q) = query {
        options.push((Rc::from("Query"), Value::text(q)));
    }
    if !options.is_empty() {
        if !t.takes_options {
            return unsupported(format!(
                "`{function}` options with the {} ODBC driver ({} takes none)",
                t.kind, t.function
            ));
        }
        args.push(Value::Record(Rc::new(crate::m::value::Record::new(options))));
    }
    let mut node = crate::m::remote::open(interp, t.function, &args)?;
    for (name, kind) in &t.path {
        let Value::Remote(r) = &node else {
            return conv_err(&node, "Table");
        };
        let key = crate::m::value::Record::new(vec![
            (Rc::from("Name"), Value::text(name.as_str())),
            (Rc::from("Kind"), Value::text(*kind)),
        ]);
        let data = crate::m::remote::lookup(interp, r, &key)?.and_then(|row| match row {
            Value::Record(row) => row.get("Data").cloned(),
            _ => None,
        });
        node = match data {
            Some(d) => d,
            None => {
                return err(
                    "DataSource.Error",
                    format!(
                        "The {} ODBC connection string names the {} `{name}`, which the server does not list.",
                        t.kind,
                        kind.to_ascii_lowercase()
                    ),
                );
            }
        };
    }
    Ok(node)
}

/// Accepts the options record when it holds only `allowed` options with logical values.
fn check_options(function: &str, v: &Value, allowed: &[&str]) -> Res<()> {
    let r = match v {
        Value::Null => return Ok(()),
        Value::Record(r) => r,
        other => return conv_err(other, "Record"),
    };
    for (name, value) in r.names.iter().zip(&r.values) {
        if !allowed.contains(&&**name) {
            return unsupported(format!("`{function}` option `{name}` with a SQLite driver"));
        }
        if !matches!(value, Value::Logical(_) | Value::Null) {
            return conv_err(value, "Logical");
        }
    }
    Ok(())
}

/// The database at `path`, with its WAL's committed frames applied.
fn open(interp: &mut crate::m::eval::Interp, path: &str) -> Res<Database> {
    let (full, _) = file_to_stream(interp, path)?;
    let bytes = binary(&database_contents(interp, path)?)?;
    if !bytes.starts_with(b"SQLite format 3\0") {
        return err("DataFormat.Error", format!("'{path}' is not a SQLite database."));
    }
    // read and write versions 2: a WAL-mode database (fileformat2 §1.3.3)
    let wal_mode = bytes.get(18) == Some(&2) || bytes.get(19) == Some(&2);
    let mut image = Rc::try_unwrap(bytes).unwrap_or_else(|b| (*b).clone());
    if wal_mode {
        let mut wal = full.clone().into_os_string();
        wal.push("-wal");
        let wal = std::path::PathBuf::from(wal);
        // stamped even when missing, so a WAL that appears later is not hidden by the cache
        interp.mark_source(crate::stamp::SourceKind::File, &wal);
        if std::fs::metadata(&wal).is_ok_and(|m| m.is_file() && m.len() > 0) {
            let shown = wal.to_string_lossy().to_string();
            let log = binary(&database_companion(interp, &shown)?)?;
            image = match bicraft_sqlite::apply_wal(&image, &log) {
                Ok(i) => i,
                Err(e) => {
                    return err(
                        "DataFormat.Error",
                        format!("The write-ahead log '{shown}' is {e}."),
                    );
                }
            };
        }
    }
    if !wal_mode {
        image = roll_back(interp, &full, image)?;
    }
    match Database::open(image) {
        Ok(db) => Ok(db),
        Err(e) => err(
            "DataFormat.Error",
            format!("'{path}' is not a readable SQLite database: {e}."),
        ),
    }
}

/// The database image without the changes of a transaction that never committed, when its
/// `-journal` still stands next to the file (SQLite undoes it the next time it opens the file).
fn roll_back(interp: &mut crate::m::eval::Interp, full: &std::path::Path, image: Vec<u8>) -> Res<Vec<u8>> {
    let mut journal = full.as_os_str().to_owned();
    journal.push("-journal");
    let journal = std::path::PathBuf::from(journal);
    // stamped even when missing, so a journal that appears later is not hidden by the cache
    interp.mark_source(crate::stamp::SourceKind::File, &journal);
    if !std::fs::metadata(&journal).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Ok(image);
    }
    let shown = journal.to_string_lossy().to_string();
    let bytes = binary(&database_companion(interp, &shown)?)?;
    match bicraft_sqlite::apply_journal(&image, &bytes) {
        Ok(None) => Ok(image),
        Ok(Some(image)) => Ok(image),
        Err(e @ SqlError::Unsupported(_)) => err(
            "DataSource.Error",
            format!("BIcraft does not undo '{shown}': {e}. Open the database in SQLite once, then refresh."),
        ),
        Err(e) => err(
            "DataFormat.Error",
            format!("The rollback journal '{shown}' is {e}."),
        ),
    }
}

/// The M type of a column, from its declared type (docs/formats/sqlite.md, *Types*): INTEGER
/// affinity `Int64.Type`, REAL `number`, TEXT `text`, a declared BLOB `binary`, NUMERIC
/// `number`; no declared type, or a date, time or boolean name, `any` (SQLite keeps those as text,
/// numbers or both, so the values stay as stored).
pub(in crate::m) fn m_type(c: &ColumnInfo) -> MType {
    let decl = c.decl_type.to_ascii_uppercase();
    match c.affinity {
        Affinity::Integer => MType::facet(Kind::Number, Facet::Int64),
        Affinity::Real => MType::prim(Kind::Number),
        Affinity::Text => MType::prim(Kind::Text),
        Affinity::Blob if decl.is_empty() => MType::any(),
        Affinity::Blob => MType::prim(Kind::Binary),
        Affinity::Numeric if ["DATE", "TIME", "BOOL"].iter().any(|w| decl.contains(w)) => MType::any(),
        // a STRICT table's type for any value (https://www.sqlite.org/stricttables.html)
        Affinity::Numeric if decl == "ANY" => MType::any(),
        Affinity::Numeric => MType::prim(Kind::Number),
    }
}

/// A stored value for the SQL evaluator: each keeps its own storage class.
fn sql_value(v: bicraft_sqlite::Value) -> Val {
    use bicraft_sqlite::Value as S;
    match v {
        S::Null => Val::Null,
        S::Integer(i) => val::int64(i),
        S::Real(r) => Val::Real(r),
        S::Text(t) => Val::Text(Rc::from(t)),
        S::Blob(b) => Val::Blob(Rc::from(b)),
    }
}

/// SQLite's affinity letter of a column (`i`, `r`, `n`, `t`, or `b` for BLOB, which is none).
fn affinity_letter(a: Affinity) -> char {
    match a {
        Affinity::Integer => 'i',
        Affinity::Real => 'r',
        Affinity::Numeric => 'n',
        Affinity::Text => 't',
        Affinity::Blob => 'b',
    }
}

fn read_err<T>(table: &str, e: SqlError) -> Res<T> {
    match e {
        e @ (SqlError::Unsupported(_) | SqlError::Schema { .. }) => err(
            "DataSource.Error",
            format!("BIcraft does not read the SQLite table `{table}`: {e}."),
        ),
        e => err(
            "DataFormat.Error",
            format!("The SQLite table `{table}` is unreadable: {e}."),
        ),
    }
}

/// The columns of table `name` and an iterator over its rows.
fn table_rows<'d>(db: &'d Database, name: &str) -> Res<(Vec<ColumnInfo>, bicraft_sqlite::Rows<'d>)> {
    let Some(info) = db.table(name) else {
        return err(
            "DataSource.Error",
            format!("The SQLite database has no table `{name}`."),
        );
    };
    match db.rows(name) {
        Ok(rows) => Ok((info.columns.clone(), rows)),
        Err(e) => read_err(name, e),
    }
}

/// Whether some of a table's columns are computed when it is read.
fn computed(columns: &[ColumnInfo]) -> bool {
    columns.iter().any(|c| c.generated == Some(Generated::Virtual))
}

/// A table's columns, typed as declared, for the SQL evaluator.
fn metas(columns: &[ColumnInfo]) -> Vec<ColMeta> {
    columns
        .iter()
        .map(|c| ColMeta {
            name: Rc::from(c.name.as_str()),
            ty: m_type(c),
            typed: true,
            aff: affinity_letter(c.affinity),
            fam: Fam::Any,
            int: None,
            dec: None,
            unnamed: None,
            coll: c
                .collation
                .as_deref()
                .map(|n| Coll::named(n).unwrap_or(Coll::Unknown)),
            merged: false,
            filled: false,
        })
        .collect()
}

/// A table's rows for the SQL evaluator, `width` values each.
fn sql_rows<'d>(
    name: &'d str,
    width: usize,
    rows: bicraft_sqlite::Rows<'d>,
) -> impl Iterator<Item = Res<Vec<Val>>> + 'd {
    rows.map(move |row| match row {
        Ok(r) => {
            let mut values: Vec<Val> = r.values.into_iter().map(sql_value).collect();
            values.resize(width, Val::Null);
            Ok(values)
        }
        Err(e) => read_err(name, e),
    })
}

/// A table's rows and columns, typed by its declared columns, for the SQL evaluator.
fn read_rel(interp: &mut crate::m::eval::Interp, db: &Database, name: &str) -> Res<Rel> {
    let (columns, rows_iter) = table_rows(db, name)?;
    let width = columns.len();
    let mut rows = Vec::new();
    for row in sql_rows(name, width, rows_iter) {
        let row = row?;
        interp.check_rows(rows.len().saturating_add(1))?;
        interp.tick(width.max(1) as u64)?;
        rows.push(row);
    }
    let rel = Rel {
        cols: metas(&columns),
        rows,
    };
    match db.table(name) {
        Some(info) if computed(&columns) => compute(interp, info, rel),
        _ => Ok(rel),
    }
}

/// Stored rows of a table with its `VIRTUAL` columns computed ([`compute`]).
pub(in crate::m) fn computed_rows(
    interp: &mut crate::m::eval::Interp,
    info: &TableInfo,
    rows: Vec<Vec<Val>>,
) -> Res<Rel> {
    let cols = metas(&info.columns);
    compute(interp, info, Rel { cols, rows })
}

/// A table's rows as an M table, typed by its declared columns: the one [`read_rel`]'s rows make
/// (`local_sql::exec::to_table`), each value written into its column as it is read.
fn read_table(interp: &mut crate::m::eval::Interp, db: &Database, name: &str) -> Res<Rc<Table>> {
    use bicraft_sqlite::Value as S;
    let (columns, rows_iter) = table_rows(db, name)?;
    if computed(&columns) {
        let rel = read_rel(interp, db, name)?;
        return to_table(interp, rel);
    }
    let width = columns.len();
    let steps = width.max(1) as u64;
    let mut cols: Vec<Joined> = columns.iter().map(|_| Joined::default()).collect();
    let mut rows = 0usize;
    for row in rows_iter {
        let row = match row {
            Ok(r) => r,
            Err(e) => return read_err(name, e),
        };
        rows += 1;
        interp.check_rows(rows)?;
        interp.tick(steps)?;
        let mut values = row.values.into_iter();
        for col in &mut cols {
            match values.next().unwrap_or(S::Null) {
                S::Null => col.push_cell(&Cell::Null),
                S::Integer(i) => col.push_int(i),
                S::Real(x) => col.push_cell(&Cell::Double(x)),
                S::Text(t) => col.push_cell(&Cell::Text(Cow::Owned(t))),
                S::Blob(b) => col.push(&Value::bytes(b)),
            }
        }
    }
    // the rows' steps as a table
    interp.tick(steps.saturating_mul(rows as u64))?;
    let columns = columns
        .iter()
        .map(|c| col(Rc::from(c.name.as_str()), m_type(c)))
        .collect();
    match make_rows(interp, columns, Rows::of_joined(rows, cols))? {
        Value::Table(t) => Ok(t),
        other => conv_err(&other, "Table"),
    }
}

/// The tables and views of a SQLite file, as the SQL evaluator reads them.
struct SqliteCatalog(Rc<Database>);

/// A table's rows under the name a generated column's statement reads them by.
struct Computed(Rel);

impl Catalog for Computed {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn find(&self, t: &TableRef, _scope: Option<&str>) -> Res<Found> {
        Ok(Found::Table(TableKey {
            schema: "main".into(),
            name: t.name.clone(),
        }))
    }

    fn read(&self, _: &mut crate::m::eval::Interp, _: &TableKey) -> Res<Rel> {
        Ok(self.0.clone())
    }
}

/// Fills the `VIRTUAL` generated columns of `info`'s rows, which SQLite computes when it reads
/// them (<https://www.sqlite.org/gencol.html>), with BIcraft's SQL subset: each after those its
/// expression reads. A cell whose value is outside the subset is an error naming why, and so is the
/// whole column when its expression is.
fn compute(interp: &mut crate::m::eval::Interp, info: &TableInfo, mut rel: Rel) -> Res<Rel> {
    let mut left: Vec<(usize, &ColumnInfo)> = info
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.generated == Some(Generated::Virtual))
        .collect();
    while !left.is_empty() {
        let before = left.len();
        let mut waiting = Vec::new();
        for (at, c) in left.iter().copied() {
            let sql = c.expression.as_deref().unwrap_or("NULL");
            let q = parse(&format!("SELECT ({sql}) AS v FROM t"), Dialect::Sqlite);
            let reads_one_left = |q: &crate::m::local_sql::ast::Query| {
                left.iter()
                    .any(|(i, o)| *i != at && crate::m::local_sql::collate::names_column(q, &o.name))
            };
            let values: Vec<Val> = match q {
                Ok(q) if reads_one_left(&q) => {
                    waiting.push((at, c));
                    continue;
                }
                Ok(q) => computed_cells(interp, &c.name, &q, &rel)?,
                Err(e) => vec![not_computed(&c.name, &e.to_string()); rel.rows.len()],
            };
            for (row, v) in rel.rows.iter_mut().zip(values) {
                if let Some(cell) = row.get_mut(at) {
                    *cell = val::sqlite_column_affinity(v, affinity_letter(c.affinity))
                        .unwrap_or_else(|why| not_computed(&c.name, &why));
                }
            }
        }
        // columns that read each other: SQLite refuses them, so no file SQLite wrote has them
        if waiting.len() == before {
            for (at, c) in waiting {
                for row in &mut rel.rows {
                    if let Some(cell) = row.get_mut(at) {
                        *cell = not_computed(&c.name, "it reads itself");
                    }
                }
            }
            break;
        }
        left = waiting;
    }
    Ok(rel)
}

/// The value of the statement `q` for each row of `rel`. Rows it fails on are halved until the one
/// that fails is alone: it reads its own row only, so the others keep their values.
fn computed_cells(
    interp: &mut crate::m::eval::Interp,
    column: &str,
    q: &crate::m::local_sql::ast::Query,
    rel: &Rel,
) -> Res<Vec<Val>> {
    let mut cells = Vec::with_capacity(rel.rows.len());
    // the parts still to compute, the first one last
    let mut parts: Vec<&[Vec<Val>]> = vec![&rel.rows];
    while let Some(part) = parts.pop() {
        interp.tick(1)?;
        let rows = Computed(Rel {
            cols: rel.cols.clone(),
            rows: part.to_vec(),
        });
        let why = match run_sql(interp, &rows, q) {
            Ok(out) => {
                cells.extend(out.rows.into_iter().filter_map(|r| r.into_iter().next()));
                continue;
            }
            Err(Flow::Fatal(crate::Error::UnsupportedSource(m))) => {
                crate::Error::UnsupportedSource(m).to_string()
            }
            Err(Flow::Fatal(e)) => return Err(Flow::Fatal(e)),
            Err(Flow::Err(e)) => e.message.to_string(),
        };
        match part.split_at_checked(part.len() / 2) {
            Some((first, second)) if !first.is_empty() => parts.extend([second, first]),
            _ => cells.extend(part.iter().map(|_| not_computed(column, &why))),
        }
    }
    Ok(cells)
}

/// The cell of a generated column BIcraft does not compute: an error saying why.
fn not_computed(column: &str, why: &str) -> Val {
    let message = format!("BIcraft does not compute the generated column `{column}`: {why}.");
    match err::<Value>("DataSource.Error", message) {
        Err(Flow::Err(e)) => Val::Other(Value::Error(e), "unreadable"),
        _ => Val::Null,
    }
}

impl Catalog for SqliteCatalog {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn find(&self, t: &TableRef, _scope: Option<&str>) -> Res<Found> {
        let name = t.name.as_str();
        if let Some(s) = t.schema.as_deref()
            && !s.eq_ignore_ascii_case("main")
        {
            return unsupported(format!(
                "BIcraft's SQL subset does not run the schema `{s}` (a SQLite file has `main` only)"
            ));
        }
        for e in self.0.schema() {
            if !e.name.eq_ignore_ascii_case(name) {
                continue;
            }
            match e.kind.as_str() {
                "table" => {
                    return Ok(Found::Table(TableKey {
                        schema: "main".into(),
                        name: e.name.clone(),
                    }));
                }
                "view" => {
                    return Ok(Found::View(ViewDef {
                        schema: "main".into(),
                        name: e.name.clone(),
                        sql: e.sql.clone(),
                        columns: Vec::new(),
                    }));
                }
                _ => {}
            }
        }
        err(
            "DataSource.Error",
            format!("The SQLite database has no table or view `{name}`."),
        )
    }

    fn read(&self, interp: &mut crate::m::eval::Interp, key: &TableKey) -> Res<Rel> {
        read_rel(interp, &self.0, &key.name)
    }

    fn columns(&self, key: &TableKey) -> Option<Vec<ColMeta>> {
        let columns = &self.0.table(&key.name)?.columns;
        (!computed(columns)).then(|| metas(columns))
    }

    fn rows(&self, key: &TableKey) -> Option<RowsOf<'_>> {
        let info = self.0.table(&key.name)?;
        let rows = self.0.rows(&key.name).ok()?;
        Some(Box::new(sql_rows(&info.name, info.columns.len(), rows)))
    }
}

/// A view or statement refused or failed inside a `Data` value: a catchable error, so the
/// Navigator lists the view as not loadable.
pub(super) fn as_data_error<T>(r: Res<T>) -> Res<T> {
    match r {
        Err(Flow::Fatal(crate::Error::UnsupportedSource(m))) => err("DataSource.Error", format!("{m}.")),
        other => other,
    }
}

/// The error kept in the `Data` of a view BIcraft does not run, naming why.
pub(super) fn view_error(name: &str, why: &str) -> Value {
    match err::<Value>(
        "DataSource.Error",
        format!(
            "BIcraft does not run the SQL view `{name}`: {why}. Load the tables it reads and \
             rebuild it in Power Query."
        ),
    ) {
        Err(Flow::Err(e)) => Value::Error(e),
        _ => Value::Null,
    }
}

/// A view's `Data`: its query, run the first time it is used, or the error naming the SQL
/// BIcraft does not run.
fn view_data(db: &Rc<Database>, name: &str, sql: &str) -> Value {
    if let Err(e) = parse_view(sql, Dialect::Sqlite) {
        return view_error(name, &e.to_string());
    }
    let def = ViewDef {
        schema: "main".into(),
        name: name.to_string(),
        sql: sql.to_string(),
        columns: Vec::new(),
    };
    let cat = SqliteCatalog(Rc::clone(db));
    Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
        as_data_error(view_table(interp, &cat, &def))
    }))))
}

/// `Odbc.DataSource(connectionString, options)` with a SQLite driver: the database's tables
/// (`Kind` "Table") and views ("View") as a navigation table with `Name`, `Data`, `Schema`
/// (null: SQLite has none), `Item` (the name) and `Kind`, navigated as Desktop's ODBC Navigator
/// writes it, `Source{[Name=…,Kind="Table"]}[Data]`. Each `Data` is read the first time it is
/// used. SQLite's own tables (`sqlite_…`) are left out.
fn odbc_data_source(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    let pairs = pairs_of(arg(a, 0))?;
    run_source(interp, "Odbc.DataSource", pairs, arg(a, 1))
}

/// The navigation table of an ODBC connection's attributes, for `function` (`Odbc.DataSource`,
/// or `OleDb.DataSource` through the provider for ODBC).
pub(super) fn run_source(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    pairs: Vec<(String, String)>,
    options: &Value,
) -> Res<Value> {
    let path = match connection(function, pairs)? {
        Conn::Sqlite(path) => path,
        Conn::Duckdb(path) => return super::duckdb::source(interp, function, &path, options),
        Conn::Mapped(t) => return mapped_source(interp, function, &t, options),
    };
    check_options(
        function,
        options,
        &["HierarchicalNavigation", "CreateNavigationProperties"],
    )?;
    let db = Rc::new(open(interp, &path)?);
    let mut rows = Vec::new();
    for e in db.schema() {
        let kind = match e.kind.as_str() {
            "table" => "Table",
            "view" => "View",
            _ => continue,
        };
        if e.name.to_ascii_lowercase().starts_with("sqlite_") {
            continue;
        }
        let data = match kind {
            "View" => view_data(&db, &e.name, &e.sql),
            // a virtual table's `Data` is the error saying BIcraft does not read it
            _ => lazy(&db, e.name.clone()),
        };
        let name = Value::text(e.name.as_str());
        rows.push(vec![name.clone(), data, Value::Null, name, Value::text(kind)]);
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

/// The navigation root of a mapped connector call, for `function`; `OleDb.DataSource` over SQL
/// Server navigates hierarchically unless its options say otherwise (Learn documents
/// `HierarchicalNavigation` true by default for it, false for `Odbc.DataSource`).
pub(super) fn mapped_source(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    t: &Target,
    options: &Value,
) -> Res<Value> {
    let mut options = mapped_options(function, options, t)?;
    if function == "OleDb.DataSource"
        && t.family == Family::SqlServer
        && !options.iter().any(|(n, _)| &**n == "HierarchicalNavigation")
    {
        options.push((Rc::from("HierarchicalNavigation"), Value::Logical(true)));
    }
    open_mapped(interp, function, t, options, None)
}

fn lazy(db: &Rc<Database>, table: String) -> Value {
    let db = Rc::clone(db);
    let stored = Stored::Sqlite {
        db: Rc::clone(&db),
        name: table.clone(),
    };
    let make = Box::new(move |interp: &mut crate::m::eval::Interp| read_table(interp, &db, &table));
    Value::Lazy(Rc::new(LazyTable::of(stored, make)))
}

/// `Odbc.Query(connectionString, query, options)` with a SQLite driver: runs the statement with
/// BIcraft's SQL subset (docs/formats/local-sql.md); SQL outside it is refused by name.
fn odbc_query(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    let pairs = pairs_of(arg(a, 0))?;
    run_query(interp, "Odbc.Query", pairs, arg(a, 1), arg(a, 2))
}

/// A statement over an ODBC connection's attributes, for `function` (`Odbc.Query`, or the OLE DB
/// functions through the provider for ODBC).
pub(super) fn run_query(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    pairs: Vec<(String, String)>,
    query: &Value,
    options: &Value,
) -> Res<Value> {
    let conn = connection(function, pairs)?;
    let query = match query {
        Value::Text(q) => q.to_string(),
        other => return conv_err(other, "Text"),
    };
    let path = match conn {
        Conn::Sqlite(path) => path,
        Conn::Duckdb(path) => return super::duckdb::query(interp, function, &path, &query, options),
        Conn::Mapped(t) => return mapped_query(interp, function, &t, &query, options),
    };
    check_options(function, options, &[])?;
    let q = match parse(&query, Dialect::Sqlite) {
        Ok(q) => q,
        Err(e) => return unsupported(format!("`{function}` over a SQLite file: {e}")),
    };
    let db = Rc::new(open(interp, &path)?);
    Ok(Value::Table(query_table(interp, &SqliteCatalog(db), &q)?))
}

/// A statement over a mapped connector call, for `function`: as `Value.NativeQuery` over its
/// node, or as its function's `Query` option, or refused with the reason.
pub(super) fn mapped_query(
    interp: &mut crate::m::eval::Interp,
    function: &str,
    t: &Target,
    query: &str,
    options: &Value,
) -> Res<Value> {
    let options = mapped_options(function, options, t)?;
    match &t.statement {
        Statement::Refused(why) => unsupported(format!("`{function}`: {why}")),
        Statement::QueryOption => open_mapped(interp, function, t, options, Some(query)),
        Statement::Native => {
            let node = open_mapped(interp, function, t, options, None)?;
            let Value::Remote(r) = &node else {
                return conv_err(&node, "Table");
            };
            crate::m::remote::native_query(interp, r, &[node.clone(), Value::text(query)])
        }
    }
}

/// A statement over a SQLite file, as the SQL evaluator's rows (the tests compare them with
/// SQLite's own answers).
#[cfg(test)]
pub(crate) fn sql_rel(interp: &mut crate::m::eval::Interp, path: &str, sql: &str) -> Res<Rel> {
    let q = match parse(sql, Dialect::Sqlite) {
        Ok(q) => q,
        Err(e) => return unsupported(e.to_string()),
    };
    let db = Rc::new(open(interp, path)?);
    run_sql(interp, &SqliteCatalog(db), &q)
}

/// Whether a statement over a SQLite file is run row by row into columns.
#[cfg(test)]
pub(crate) fn sql_streams(interp: &mut crate::m::eval::Interp, path: &str, sql: &str) -> bool {
    let (Ok(q), Ok(db)) = (parse(sql, Dialect::Sqlite), open(interp, path)) else {
        return false;
    };
    let cat = SqliteCatalog(Rc::new(db));
    crate::m::local_sql::exec::streamed(interp, &cat, &q, None, &[]).is_some()
}

#[cfg(test)]
mod tests {
    use crate::m::local_sql::{Dialect, parse, parse_view};

    #[test]
    fn statements_outside_one_select_are_refused() {
        let ok = |s: &str| parse(s, Dialect::Sqlite).is_ok();
        assert!(ok("select * from people"));
        assert!(ok("SELECT * FROM \"my table\";"));
        assert!(ok("SELECT * FROM main.[x]"));
        assert!(ok("SELECT * FROM t -- all\n"));
        assert!(!ok("SELECT * FROM t; DROP TABLE t"));
        assert!(!ok("SELECT * FROM \"open"));
        assert!(!ok("DELETE FROM t"));
        assert!(parse_view("CREATE VIEW v(a) AS SELECT * FROM people", Dialect::Sqlite).is_ok());
    }
}

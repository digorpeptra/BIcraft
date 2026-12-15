//! `Odbc.DataSource` and `Odbc.Query` over a SQLite database file: when the connection string
//! names a SQLite ODBC driver (`sources::SQLITE_DRIVERS`), BIcraft reads the file itself with
//! `bicraft-sqlite`, no driver needed (docs/formats/sqlite.md, *As a data source*). Any other
//! ODBC connection reads a database BIcraft never opens: it raises the external-source error.
//!
//! Role: load sqlite connector
//!
//! The file is read like `File.Contents` reads one: under the allowed file roots (a relative path
//! from the first root), within the byte cap, stamped for the refresh cache and under the
//! privacy firewall as a file. A WAL-mode database has the committed frames of its `-wal` file
//! applied, so the rows are those SQLite would read.

use std::rc::Rc;

use bicraft_sqlite::{Affinity, ColumnInfo, Database, Error as SqlError};

use super::files::{external_error, file_contents, file_to_stream};
use super::misc::binary;
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err};
use crate::m::sources::{connection_pairs, is_sqlite_driver, sqlite_file_of};
use crate::m::value::{Facet, Flow, Kind, LazyTable, MType, Num, Res, Table, Value, err, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Odbc.DataSource", 1, 2, odbc_data_source),
    b("Odbc.Query", 2, 3, odbc_query),
];

/// The `key=value` pairs of a connection string, or of a connection record (text values).
fn pairs_of(v: &Value) -> Res<Vec<(String, String)>> {
    match v {
        Value::Text(t) => Ok(connection_pairs(t)),
        Value::Record(r) => {
            let mut out = Vec::with_capacity(r.values.len());
            for (name, value) in r.names.iter().zip(&r.values) {
                match value {
                    Value::Text(t) => out.push((name.to_string(), t.to_string())),
                    other => return conv_err(other, "Text"),
                }
            }
            Ok(out)
        }
        other => conv_err(other, "Text"),
    }
}

/// The SQLite file the connection names; any other driver is an external source.
fn sqlite_path(function: &str, connection: &Value) -> Res<String> {
    let pairs = pairs_of(connection)?;
    if let Some(path) = sqlite_file_of(&pairs) {
        return Ok(path);
    }
    let sqlite = pairs
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("driver"))
        .is_some_and(|(_, d)| is_sqlite_driver(d));
    if sqlite {
        return err(
            "DataSource.Error",
            "The SQLite connection string names no database file (database=…).",
        );
    }
    fatal(external_error(function, "a database or analytical server"))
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
    let bytes = binary(&file_contents(interp, &[Value::text(path)])?)?;
    if !bytes.starts_with(b"SQLite format 3\0") {
        return err("DataFormat.Error", format!("'{path}' is not a SQLite database."));
    }
    // read and write versions 2: a WAL-mode database (fileformat2 §1.3.3)
    let wal_mode = bytes.get(18) == Some(&2) || bytes.get(19) == Some(&2);
    let mut image = bytes.to_vec();
    if wal_mode {
        let mut wal = full.clone().into_os_string();
        wal.push("-wal");
        let wal = std::path::PathBuf::from(wal);
        // stamped even when missing, so a WAL that appears later is not hidden by the cache
        interp.mark_source(crate::stamp::SourceKind::File, &wal);
        if std::fs::metadata(&wal).is_ok_and(|m| m.is_file() && m.len() > 0) {
            let shown = wal.to_string_lossy().to_string();
            let (wal, len) = file_to_stream(interp, &shown)?;
            if len > interp.limits.max_bytes as u64 {
                return fatal(crate::Error::LimitExceeded(format!(
                    "file `{shown}` is larger than {} bytes",
                    interp.limits.max_bytes
                )));
            }
            interp.tick(len / 64)?;
            let log = match std::fs::read(&wal) {
                Ok(b) => b,
                Err(e) => return err("DataSource.Error", format!("Could not read file '{shown}': {e}.")),
            };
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
    match Database::open(image) {
        Ok(db) => Ok(db),
        Err(e) => err(
            "DataFormat.Error",
            format!("'{path}' is not a readable SQLite database: {e}."),
        ),
    }
}

/// The M type of a column, from its declared type (docs/formats/sqlite.md, *Types*): INTEGER
/// affinity `Int64.Type`, REAL `number`, TEXT `text`, a declared BLOB `binary`, NUMERIC
/// `number`; no declared type, or a date, time or boolean name, `any` (SQLite keeps those as text,
/// numbers or both, so the values stay as stored).
fn m_type(c: &ColumnInfo) -> MType {
    let decl = c.decl_type.to_ascii_uppercase();
    match c.affinity {
        Affinity::Integer => MType::facet(Kind::Number, Facet::Int64),
        Affinity::Real => MType::prim(Kind::Number),
        Affinity::Text => MType::prim(Kind::Text),
        Affinity::Blob if decl.is_empty() => MType::any(),
        Affinity::Blob => MType::prim(Kind::Binary),
        Affinity::Numeric if ["DATE", "TIME", "BOOL"].iter().any(|w| decl.contains(w)) => MType::any(),
        Affinity::Numeric => MType::prim(Kind::Number),
    }
}

/// A stored value as M: each keeps its own storage class (no coercion to the column's type).
fn m_value(v: bicraft_sqlite::Value) -> Value {
    use bicraft_sqlite::Value as S;
    match v {
        S::Null => Value::Null,
        S::Integer(i) => Value::Number(Num::int(i128::from(i))),
        S::Real(r) => Value::num(r),
        S::Text(t) => Value::text(t),
        S::Blob(b) => Value::bytes(b),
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

/// A table's rows as an M table, typed by its declared columns.
fn read_table(interp: &mut crate::m::eval::Interp, db: &Database, name: &str) -> Res<Rc<Table>> {
    let Some(info) = db.table(name) else {
        return err(
            "DataSource.Error",
            format!("The SQLite database has no table `{name}`."),
        );
    };
    let rows_iter = match db.rows(name) {
        Ok(r) => r,
        Err(e) => return read_err(name, e),
    };
    let width = info.columns.len() as u64;
    let mut rows = Vec::new();
    for row in rows_iter {
        let row = match row {
            Ok(r) => r,
            Err(e) => return read_err(name, e),
        };
        interp.check_rows(rows.len().saturating_add(1))?;
        interp.tick(width.max(1))?;
        let mut values: Vec<Value> = row.values.into_iter().map(m_value).collect();
        values.resize(info.columns.len(), Value::Null);
        rows.push(values);
    }
    let columns = info
        .columns
        .iter()
        .map(|c| col(Rc::from(c.name.as_str()), m_type(c)))
        .collect();
    match make(interp, columns, rows)? {
        Value::Table(t) => Ok(t),
        other => conv_err(&other, "Table"),
    }
}

/// Words, quoted identifiers and punctuation of a short SQL statement (`--` and `/* */`
/// comments skipped); `None` when a quote is not closed.
fn sql_tokens(sql: &str) -> Option<Vec<(bool, String)>> {
    let mut out = Vec::new();
    let mut it = sql.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            c if c.is_whitespace() => {}
            '-' if it.peek().map(|&(_, c)| c) == Some('-') => {
                for (_, c) in it.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '/' if it.peek().map(|&(_, c)| c) == Some('*') => {
                it.next();
                let rest = sql.get(i + 2..)?;
                let end = rest.find("*/")?;
                while it.peek().is_some_and(|&(j, _)| j < i + 2 + end + 2) {
                    it.next();
                }
            }
            '"' | '[' | '`' => {
                let close = if c == '[' { ']' } else { c };
                let mut name = String::new();
                loop {
                    let (_, d) = it.next()?;
                    if d == close {
                        if close != ']' && it.peek().map(|&(_, n)| n) == Some(close) {
                            it.next();
                            name.push(close);
                            continue;
                        }
                        break;
                    }
                    name.push(d);
                }
                out.push((true, name));
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut word = String::from(c);
                while let Some(&(_, d)) = it.peek() {
                    if d.is_alphanumeric() || d == '_' || d == '$' {
                        word.push(d);
                        it.next();
                    } else {
                        break;
                    }
                }
                out.push((false, word));
            }
            c => out.push((false, c.to_string())),
        }
    }
    Some(out)
}

/// The table of `SELECT * FROM <table>` (the name may be quoted and prefixed by `main.`; one
/// trailing `;`), from the tokens of a statement.
fn select_star(t: &[(bool, String)]) -> Option<String> {
    let kw = |i: usize, w: &str| t.get(i).is_some_and(|(q, s)| !q && s.eq_ignore_ascii_case(w));
    if !(kw(0, "SELECT") && kw(1, "*") && kw(2, "FROM")) {
        return None;
    }
    let mut rest = t.get(3..)?;
    if let [(_, schema), (false, dot), tail @ ..] = rest
        && dot == "."
        && schema.eq_ignore_ascii_case("main")
    {
        rest = tail;
    }
    let ((quoted, name), tail) = rest.split_first()?;
    let is_name = *quoted || name.starts_with(|c: char| c.is_alphanumeric() || c == '_');
    match tail {
        [] if is_name => Some(name.clone()),
        [(false, semi)] if is_name && semi == ";" => Some(name.clone()),
        _ => None,
    }
}

/// The table a view reads when it is just `SELECT * FROM <table>` (no column list).
fn trivial_view(sql: &str) -> Option<String> {
    let t = sql_tokens(sql)?;
    let as_at = t.iter().position(|(q, s)| !q && s.eq_ignore_ascii_case("AS"))?;
    // CREATE [TEMP] VIEW [IF NOT EXISTS] name AS …: a `(` before AS is a column list
    if t.get(..as_at)?.iter().any(|(q, s)| !q && s == "(") {
        return None;
    }
    select_star(t.get(as_at + 1..)?)
}

/// The error kept in the `Data` of a view BIcraft does not run.
fn view_error(name: &str) -> Value {
    match err::<Value>(
        "DataSource.Error",
        format!(
            "BIcraft does not run SQL views: `{name}` is not loadable (load the tables it reads \
             and rebuild it in Power Query)."
        ),
    ) {
        Err(Flow::Err(e)) => Value::Error(e),
        _ => Value::Null,
    }
}

/// `Odbc.DataSource(connectionString, options)` with a SQLite driver: the database's tables
/// (`Kind` "Table") and views ("View") as a navigation table with `Name`, `Data`, `Schema`
/// (null: SQLite has none), `Item` (the name) and `Kind`, navigated as Desktop's ODBC Navigator
/// writes it, `Source{[Name=…,Kind="Table"]}[Data]`. Each `Data` is read the first time it is
/// used. SQLite's own tables (`sqlite_…`) are left out.
fn odbc_data_source(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    let path = sqlite_path("Odbc.DataSource", arg(a, 0))?;
    check_options(
        "Odbc.DataSource",
        arg(a, 1),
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
            "View" => match trivial_view(&e.sql) {
                Some(target) => lazy(&db, target),
                None => view_error(&e.name),
            },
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

fn lazy(db: &Rc<Database>, table: String) -> Value {
    let db = Rc::clone(db);
    Value::Lazy(Rc::new(LazyTable::new(Box::new(move |interp| {
        read_table(interp, &db, &table)
    }))))
}

/// `Odbc.Query(connectionString, query, options)` with a SQLite driver: runs only
/// `SELECT * FROM <table>` (BIcraft has no SQL engine); any other query is refused.
fn odbc_query(interp: &mut crate::m::eval::Interp, a: &[Value]) -> Res<Value> {
    let path = sqlite_path("Odbc.Query", arg(a, 0))?;
    let query = match arg(a, 1) {
        Value::Text(q) => q.to_string(),
        other => return conv_err(other, "Text"),
    };
    check_options("Odbc.Query", arg(a, 2), &[])?;
    let Some(table) = sql_tokens(&query).and_then(|t| select_star(&t)) else {
        return unsupported(
            "`Odbc.Query` over a SQLite file runs only `SELECT * FROM <table>` (BIcraft has no SQL \
             engine); load the table with Odbc.DataSource and shape it in Power Query",
        );
    };
    let db = open(interp, &path)?;
    Ok(Value::Table(read_table(interp, &db, &table)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_select_star_is_run() {
        let t = |s: &str| sql_tokens(s).and_then(|t| select_star(&t));
        assert_eq!(t("select * from people").as_deref(), Some("people"));
        assert_eq!(t("SELECT * FROM \"my table\";").as_deref(), Some("my table"));
        assert_eq!(t("SELECT * FROM main.[x]").as_deref(), Some("x"));
        assert_eq!(t("SELECT * FROM t -- all\n").as_deref(), Some("t"));
        assert_eq!(t("SELECT a FROM t"), None);
        assert_eq!(t("SELECT * FROM t WHERE a = 1"), None);
        assert_eq!(t("SELECT * FROM t; DROP TABLE t"), None);
        assert_eq!(t("SELECT * FROM \"open"), None);
        assert_eq!(
            trivial_view("CREATE VIEW v AS SELECT * FROM people").as_deref(),
            Some("people")
        );
        assert_eq!(trivial_view("CREATE VIEW v(a) AS SELECT * FROM people"), None);
        assert_eq!(
            trivial_view("CREATE VIEW adults AS SELECT * FROM people WHERE age >= 18"),
            None
        );
    }
}

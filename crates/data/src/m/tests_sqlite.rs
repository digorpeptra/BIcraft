//! `Odbc.DataSource` and `Odbc.Query` over SQLite database files (issue #22): databases written
//! by SQLite itself (the `rusqlite` dev-dependency), read by BIcraft without any ODBC driver. The
//! navigation shape follows Desktop's ODBC Navigator as documented; it was not compared with
//! Desktop (no SQLite ODBC driver installed).

use crate::{CellValue, Error, SourceOptions};

/// A folder the evaluator may read, holding `shop.db` written by SQLite; returns the M text of
/// the connection string.
fn setup(label: &str) -> (crate::tempdir::TempDir, SourceOptions, std::path::PathBuf) {
    let dir = crate::tempdir::TempDir::new(label);
    let path = dir.join("shop.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, score REAL, born DATE,
                              misc, amount NUMERIC(10, 2));
         INSERT INTO people VALUES (1, 'Ann', 2.5, '1990-04-01', 7, 12.5);
         INSERT INTO people VALUES (2, 'Bob', 3, NULL, 'x', NULL);
         INSERT INTO people VALUES (3, 'Ćao', NULL, 2451545.0, NULL, 4);
         CREATE TABLE files (name TEXT, photo BLOB);
         INSERT INTO files VALUES ('a', x'0102');
         CREATE TABLE mixed (amount NUMERIC);
         INSERT INTO mixed VALUES (12.5), ('n/a');
         CREATE TABLE kv (k TEXT, n INTEGER, PRIMARY KEY (n, k)) WITHOUT ROWID;
         INSERT INTO kv VALUES ('b', 2), ('a', 1);
         CREATE TABLE seq (id INTEGER PRIMARY KEY AUTOINCREMENT, v);
         INSERT INTO seq (v) VALUES (10);
         CREATE VIEW everyone AS SELECT * FROM people;
         CREATE VIEW adults AS SELECT name FROM people WHERE score > 2;
         CREATE INDEX people_name ON people(name);",
    )
    .unwrap();
    drop(con);
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    (dir, opts, path)
}

fn conn(path: &std::path::Path) -> String {
    let c = super::navigate::sqlite_connection(path.to_str().unwrap());
    super::sources::text_literal(&c)
}

/// `actual = expected` is true.
fn eq(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = super::load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

#[test]
fn odbc_with_a_sqlite_driver_reads_the_file() {
    let (_dir, opts, path) = setup("mq-sqlite");
    let db = format!(
        "Odbc.DataSource({}, [HierarchicalNavigation = true])",
        conn(&path)
    );
    // tables then views in schema order; SQLite's own tables and indexes are left out
    eq(
        &opts,
        &format!("{db}[Name]"),
        "{\"people\", \"files\", \"mixed\", \"kv\", \"seq\", \"everyone\", \"adults\"}",
    );
    eq(
        &opts,
        &format!("{db}[Kind]"),
        "{\"Table\", \"Table\", \"Table\", \"Table\", \"Table\", \"View\", \"View\"}",
    );
    eq(
        &opts,
        &format!("Table.ColumnNames({db})"),
        "{\"Name\", \"Data\", \"Schema\", \"Item\", \"Kind\"}",
    );
    // the navigation step of Desktop's ODBC Navigator
    let people = format!("{db}{{[Name = \"people\", Kind = \"Table\"]}}[Data]");
    eq(
        &opts,
        &format!("Table.Schema({people})[TypeName]"),
        "{\"Int64.Type\", \"Text.Type\", \"Number.Type\", \"Any.Type\", \"Any.Type\", \
         \"Number.Type\"}",
    );
    eq(
        &opts,
        &format!("{people}{{0}}"),
        "[id = 1, name = \"Ann\", score = 2.5, born = \"1990-04-01\", misc = 7, amount = 12.5]",
    );
    eq(
        &opts,
        &format!("{db}{{[Name = \"files\", Kind = \"Table\"]}}[Data]"),
        "#table(type table [name = text, photo = binary], {{\"a\", #binary({1, 2})}})",
    );
    // a value that does not fit its column keeps its own type; REAL reads stored integers as
    // numbers, text stays text
    eq(
        &opts,
        &format!("{db}{{[Name = \"mixed\", Kind = \"Table\"]}}[Data][amount]"),
        "{12.5, \"n/a\"}",
    );
    eq(&opts, &format!("{people}{{1}}[score]"), "3");
    eq(&opts, &format!("{people}{{2}}[born]"), "2451545");
    eq(&opts, &format!("{people}{{2}}[name]"), "\"Ćao\"");
    // a WITHOUT ROWID table, in key order
    eq(
        &opts,
        &format!("{db}{{[Name = \"kv\", Kind = \"Table\"]}}[Data]"),
        "#table(type table [k = text, n = Int64.Type], {{\"a\", 1}, {\"b\", 2}})",
    );
    // views load: their SQL runs (m/tests_local_sql.rs has the rest)
    eq(
        &opts,
        &format!("Table.RowCount({db}{{[Name = \"everyone\", Kind = \"View\"]}}[Data])"),
        "3",
    );
    eq(
        &opts,
        &format!("{db}{{[Name = \"adults\", Kind = \"View\"]}}[Data][name]"),
        "{\"Ann\", \"Bob\"}",
    );
    // Odbc.Query runs a statement of the SQL subset
    eq(
        &opts,
        &format!(
            "Table.RowCount(Odbc.Query({}, \"select * from [people];\"))",
            conn(&path)
        ),
        "3",
    );
    eq(
        &opts,
        &format!(
            "Odbc.Query({}, \"SELECT name FROM people ORDER BY id DESC\")[name]",
            conn(&path)
        ),
        "{\"Ćao\", \"Bob\", \"Ann\"}",
    );
    let e = super::load_m_with(
        &format!(
            "Odbc.Query({}, \"SELECT name FROM people WHERE name GLOB 'A*'\")",
            conn(&path)
        ),
        &opts,
    )
    .unwrap_err();
    assert!(e.to_string().contains("GLOB"), "{e}");
    // a connection record, and a path relative to the first file root
    eq(
        &opts,
        "Table.RowCount(Odbc.DataSource([driver = \"SQLite ODBC Driver\", database = \"shop.db\"])\
         {[Name = \"seq\", Kind = \"Table\"]}[Data])",
        "1",
    );
}

#[test]
fn committed_frames_of_the_wal_are_read() {
    let (_dir, opts, path) = setup("mq-sqlite-wal");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;
         PRAGMA wal_checkpoint(TRUNCATE);
         INSERT INTO kv VALUES ('c', 3);",
    )
    .unwrap();
    // the connection stays open: the new row is only in shop.db-wal
    let kv = format!(
        "Odbc.DataSource({}){{[Name = \"kv\", Kind = \"Table\"]}}[Data]",
        conn(&path)
    );
    eq(&opts, &format!("Table.RowCount({kv})"), "3");
    drop(con);
}

#[test]
fn other_drivers_and_bad_files_are_refused() {
    let (dir, opts, path) = setup("mq-sqlite-bad");
    // any other driver, or a DSN, reads a database BIcraft never opens, and says which; a driver
    // BIcraft stands in for needs its connector allowed
    for (c, named) in [
        ("\"dsn=Shop\"", "`Shop`"),
        (
            "\"driver={SQL Server};server=x;database=y\"",
            "allow_connectors: [\"sqlserver\"]",
        ),
        (
            "\"driver={Some ODBC Driver};database=shop.db\"",
            "`Some ODBC Driver`",
        ),
    ] {
        for f in [
            format!("Odbc.DataSource({c})"),
            format!("Odbc.Query({c}, \"select 1\")"),
        ] {
            match super::load_m_with(&f, &opts) {
                Err(Error::ExternalSource(why)) => assert!(why.contains(named), "{f}: {why}"),
                r => panic!("{f}: {r:?}"),
            }
        }
    }
    // a password in the connection string is refused before any connector, never shown
    let r = super::load_m_with(
        "Odbc.DataSource(\"driver={PostgreSQL ANSI};server=x;database=y;pwd={Hunter2}\")",
        &opts,
    );
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(why)) if !why.contains("Hunter2")),
        "{r:?}"
    );
    // a malformed connection string is a catchable error that does not repeat it
    eq(
        &opts,
        "(try Odbc.DataSource(\"driver={SQL Server;pwd=Hunter2\"))[Error][Message]",
        "\"the braced value of attribute 1 of the ODBC connection string is not closed.\"",
    );
    // a missing file, a file that is not SQLite, a file outside the roots
    let missing = conn(&dir.join("missing.db"));
    eq(
        &opts,
        &format!("(try Odbc.DataSource({missing}))[Error][Reason]"),
        "\"DataSource.Error\"",
    );
    std::fs::write(dir.join("text.db"), "not a database").unwrap();
    eq(
        &opts,
        &format!(
            "(try Odbc.DataSource({}))[Error][Reason]",
            conn(&dir.join("text.db"))
        ),
        "\"DataFormat.Error\"",
    );
    let other = crate::tempdir::TempDir::new("mq-sqlite-outside");
    std::fs::copy(&path, other.join("shop.db")).unwrap();
    let r = super::load_m_with(
        &format!("Odbc.DataSource({})", conn(&other.join("shop.db"))),
        &opts,
    );
    assert!(matches!(r, Err(Error::UnsupportedSource(_))), "{r:?}");
    // a damaged file is an error, never a crash
    let mut bytes = std::fs::read(&path).unwrap();
    for i in (100..bytes.len()).step_by(61) {
        bytes[i] ^= 0xa5;
    }
    std::fs::write(dir.join("damaged.db"), &bytes).unwrap();
    let db = format!("Odbc.DataSource({})", conn(&dir.join("damaged.db")));
    let _ = super::load_m_with(&format!("Table.Combine({db}[Data])"), &opts);
}

#[test]
fn the_navigator_lists_tables_and_views() {
    use super::navigate::{NavKind, NavOptions, navigate};
    let (_dir, opts, path) = setup("mq-sqlite-nav");
    let p = path.to_str().unwrap();
    assert_eq!(NavKind::from_extension(p), Some(NavKind::Sqlite));
    let items = navigate(NavKind::Sqlite, p, &opts, &NavOptions::default()).unwrap();
    let listed: Vec<(&str, &str)> = items.iter().map(|i| (i.name.as_str(), i.kind.as_str())).collect();
    assert_eq!(
        listed,
        [
            ("people", "Table"),
            ("files", "Table"),
            ("mixed", "Table"),
            ("kv", "Table"),
            ("seq", "Table"),
            ("everyone", "View"),
            ("adults", "View")
        ]
    );
    let people = &items[0];
    assert!(people.error.is_none(), "{people:?}");
    assert!(
        people
            .m
            .contains("Odbc.DataSource(\"driver={SQLite3 ODBC Driver};database=")
            && people.m.contains("[HierarchicalNavigation=true])")
            && people
                .m
                .contains(r#"people_Table = Source{[Name="people",Kind="Table"]}[Data]"#)
            && !people.m.contains("TransformColumnTypes"),
        "{}",
        people.m
    );
    // the query loads as written
    let t = super::load_m_with(&people.m, &opts).unwrap();
    assert_eq!(t.row_count(), 3);
    // a BLOB column does not load into the model, as any binary column
    assert!(
        items[1].error.as_deref().is_some_and(|e| e.contains("binary")),
        "{:?}",
        items[1]
    );
    // nor does text in a NUMERIC column: the value is not coerced
    assert!(
        items[2].error.as_deref().is_some_and(|e| e.contains("n/a")),
        "{:?}",
        items[2]
    );
    assert!(items[5].error.is_none(), "{:?}", items[5]);
    assert!(items[6].error.is_none(), "{:?}", items[6]);
}

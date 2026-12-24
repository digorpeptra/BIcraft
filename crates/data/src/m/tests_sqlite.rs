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
    // the cap of a text source is not the log's, as it is not the database's
    let small = SourceOptions {
        limits: crate::Limits {
            max_bytes: 1000,
            ..opts.limits
        },
        ..opts.clone()
    };
    eq(&small, &format!("Table.RowCount({kv})"), "3");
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
    // a BLOB column is left out of the load, as any binary column
    assert!(items[1].error.is_none(), "{:?}", items[1]);
    let files = super::load_m_with(&items[1].m, &opts).unwrap();
    assert!(!files.left_out().is_empty() && files.row_count() > 0);
    assert!(files.left_out().iter().all(|n| files.column(n).is_none()));
    // nor does text in a NUMERIC column: the value is not coerced
    assert!(
        items[2].error.as_deref().is_some_and(|e| e.contains("n/a")),
        "{:?}",
        items[2]
    );
    assert!(items[5].error.is_none(), "{:?}", items[5]);
    assert!(items[6].error.is_none(), "{:?}", items[6]);
}

/// A folder holding `made.db`, written by SQLite from `sql`.
fn made(label: &str, sql: &str) -> (crate::tempdir::TempDir, SourceOptions, rusqlite::Connection) {
    let dir = crate::tempdir::TempDir::new(label);
    let con = rusqlite::Connection::open(dir.join("made.db")).unwrap();
    con.execute_batch(sql).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    (dir, opts, con)
}

/// The `Data` of an item of `made.db`.
fn item(dir: &crate::tempdir::TempDir, name: &str, kind: &str) -> String {
    let db = conn(&dir.join("made.db"));
    format!("Odbc.DataSource({db}){{[Name = \"{name}\", Kind = \"{kind}\"]}}[Data]")
}

#[test]
fn virtual_generated_columns_are_computed() {
    let (dir, opts, _con) = made(
        "mq-sqlite-generated",
        // `next` reads `twice`, declared after it; `half` has REAL affinity, `whole` INTEGER
        "CREATE TABLE t (a INTEGER, b TEXT, next AS (twice + 1), twice INTEGER AS (a * 2) VIRTUAL,
                         label TEXT GENERATED ALWAYS AS (upper(b) || '-' || a), half REAL AS (a / 2),
                         whole INTEGER AS (a / 2.0), kept INTEGER AS (a + 100) STORED,
                         odd AS (json_array(a)), txt TEXT AS (a));
         INSERT INTO t (a, b) VALUES (1, 'x'), (4, NULL), (NULL, 'z');
         CREATE VIEW v AS SELECT twice, label FROM t WHERE twice > 2;",
    );
    let t = item(&dir, "t", "Table");
    for (column, values) in [
        ("twice", "{2, 8, null}"),
        ("next", "{3, 9, null}"),
        ("label", "{\"X-1\", null, null}"),
        ("half", "{0, 2, null}"),
        ("whole", "{0.5, 2, null}"),
        ("kept", "{101, 104, null}"),
        ("txt", "{\"1\", \"4\", null}"),
    ] {
        eq(&opts, &format!("{t}[{column}]"), values);
    }
    // an expression outside the SQL subset: error cells naming the column and why, not blanks
    eq(
        &opts,
        &format!(
            "let m = (try {t}{{0}}[odd])[Error][Message] in {{Text.Contains(m, \"`odd`\"), Text.Contains(m, \"JSON_ARRAY\")}}"
        ),
        "{true, true}",
    );
    eq(
        &opts,
        &format!("Table.ToRows({})", item(&dir, "v", "View")),
        "{{8, null}}",
    );
}

#[test]
fn a_transaction_that_never_committed_is_not_read() {
    let (dir, opts, con) = made(
        "mq-sqlite-journal",
        "PRAGMA page_size = 1024; PRAGMA cache_size = 5; CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 800)
         INSERT INTO t SELECT i, printf('%0100d', i) FROM n;
         BEGIN; UPDATE t SET s = 'changed';",
    );
    // the files as a crash at this point leaves them
    let left = crate::tempdir::TempDir::new("mq-sqlite-journal-left");
    for f in ["made.db", "made.db-journal"] {
        std::fs::copy(dir.join(f), left.join(f)).unwrap();
    }
    con.execute_batch("ROLLBACK").unwrap();
    let opts = SourceOptions {
        file_roots: vec![left.to_path_buf()],
        ..opts
    };
    let t = item(&left, "t", "Table");
    eq(&opts, &format!("List.Contains({t}[s], \"changed\")"), "false");
    eq(&opts, &format!("Table.RowCount({t})"), "800");
}

#[test]
fn full_text_and_strict_tables_load() {
    let (dir, opts, _con) = made(
        "mq-sqlite-fts",
        "CREATE VIRTUAL TABLE notes USING fts5(title, body);
         INSERT INTO notes VALUES ('one', 'first'), ('two', NULL);
         CREATE VIEW titles AS SELECT title FROM notes WHERE body IS NULL;
         CREATE TABLE s (a INTEGER, c ANY) STRICT; INSERT INTO s VALUES (1, 'x'), (2, 2.5);",
    );
    eq(
        &opts,
        &format!("Table.ToRows({})", item(&dir, "notes", "Table")),
        "{{\"one\", \"first\"}, {\"two\", null}}",
    );
    eq(
        &opts,
        &format!("{}[title]", item(&dir, "titles", "View")),
        "{\"two\"}",
    );
    // a STRICT table's ANY keeps each value as it was given
    let q = item(&dir, "s", "Table");
    let t = super::load_m_with(&q, &opts).unwrap();
    assert_eq!(
        t.columns()[1].values,
        [CellValue::Text("x".into()), CellValue::Text("2.5".into())]
    );
}

#[test]
fn views_over_a_collated_column_compare_it_as_sqlite_does() {
    let (dir, opts, con) = made(
        "mq-sqlite-collate",
        "CREATE TABLE t (k TEXT COLLATE NOCASE, n INTEGER, b TEXT COLLATE BINARY);
         INSERT INTO t VALUES ('B', 1, 'x'), ('a', 2, 'X'), ('A', 3, 'x');
         CREATE VIEW ok_all AS SELECT * FROM t WHERE n > 1;
         CREATE VIEW ok_text AS SELECT upper(k) AS u, n FROM t WHERE b = 'x' ORDER BY n;
         CREATE VIEW by_where AS SELECT n FROM t WHERE k = 'a';
         CREATE VIEW by_order AS SELECT k AS z, n FROM t ORDER BY 1;
         CREATE VIEW by_group AS SELECT k, count(*) AS c FROM t GROUP BY k;
         CREATE VIEW by_distinct AS SELECT DISTINCT * FROM t;
         CREATE VIEW by_max AS SELECT max(k) AS m FROM t;
         CREATE VIEW by_in AS SELECT n FROM t WHERE 'a' IN (SELECT k FROM t);
         CREATE VIEW by_in_star AS SELECT n FROM t WHERE 'a' IN (SELECT * FROM named);
         CREATE VIEW named (p) AS SELECT k FROM t;
         CREATE VIEW by_named AS SELECT p FROM named WHERE p = 'A';
         CREATE VIEW by_inner AS SELECT n FROM (SELECT k AS q, n FROM t) WHERE q = 'a';",
    );
    let views: Vec<String> = con
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'view'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(views.len(), 12);
    let answer = |v: &str| -> Vec<Vec<CellValue>> {
        let mut st = con.prepare(&format!("SELECT * FROM {v}")).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        let mut out = Vec::new();
        while let Some(r) = rows.next().unwrap() {
            let cell = |i| match r.get_ref(i).unwrap() {
                rusqlite::types::ValueRef::Integer(i) => CellValue::Int(i),
                rusqlite::types::ValueRef::Text(t) => CellValue::Text(String::from_utf8(t.to_vec()).unwrap()),
                other => panic!("{other:?}"),
            };
            out.push((0..n).map(cell).collect());
        }
        out
    };
    for v in &views {
        let got = super::load_m_with(&item(&dir, v, "View"), &opts).unwrap();
        let rows: Vec<Vec<CellValue>> = (0..got.row_count())
            .map(|r| got.columns().iter().map(|c| c.values[r].clone()).collect())
            .collect();
        assert_eq!(rows, answer(v), "{v}");
    }
    // a collation of the application's own, which SQLite alone does not know
    con.execute_batch(
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_schema SET sql = replace(sql, 'NOCASE', 'french') WHERE name = 't';",
    )
    .unwrap();
    for v in &views {
        let got = super::load_m_with(&item(&dir, v, "View"), &opts);
        if v.starts_with("by_") {
            let e = got.unwrap_err().to_string();
            assert!(e.contains("does not follow"), "{v}: {e}");
        } else {
            assert!(got.is_ok(), "{v}");
        }
    }
}

/// A table read straight into columns is the one the SQL evaluator's rows make, whatever each cell
/// stores: whole numbers of every length, reals, texts, blobs and blanks, rows shorter than the table.
#[test]
fn a_table_read_by_column_is_the_one_its_rows_make() {
    let dir = crate::tempdir::TempDir::new("mq-sqlite-columns");
    let path = dir.join("any.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, a, r REAL, n NUMERIC, s TEXT)")
        .unwrap();
    let mut rng = super::tests_fastexcel::Rng(0x0123_4567_89ab_cdef);
    let mut value = || match rng.below(7) {
        0 => "NULL".to_string(),
        1 => (rng.next() as i64 >> rng.below(64)).to_string(),
        2 => rng
            .pick(&["999999999999999", "-1000000000000000", "9007199254740993"])
            .into(),
        3 => format!("{}.5", rng.below(1000)),
        4 => format!("'é{}'", rng.below(50)),
        5 => "''".into(),
        _ => format!("x'{:02x}'", rng.below(256)),
    };
    con.execute_batch("BEGIN").unwrap();
    for i in 0..600 {
        if i == 300 {
            // the rows before hold no value for it
            con.execute_batch("ALTER TABLE t ADD COLUMN later DEFAULT 7")
                .unwrap();
        }
        let row = [value(), value(), value(), value()].join(", ");
        con.execute_batch(&format!("INSERT INTO t (a, r, n, s) VALUES ({row})"))
            .unwrap();
    }
    con.execute_batch("COMMIT").unwrap();
    drop(con);
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let read = format!("Odbc.DataSource({}){{[Name = \"t\"]}}[Data]", conn(&path));
    let query = format!("Odbc.Query({}, \"SELECT * FROM t\")", conn(&path));
    // the values, and the texts that tell a decimal from a double
    let shown = "each List.Transform(Table.ToRows(_), each List.Transform(_, each if _ is binary then \
                 Binary.ToText(_) else {_, Text.From(_)}))";
    eq(
        &opts,
        &format!("({shown})({read})"),
        &format!("({shown})({query})"),
    );
    eq(
        &opts,
        &format!("Table.Schema({read})[[Name], [TypeName]]"),
        &format!("Table.Schema({query})[[Name], [TypeName]]"),
    );
    eq(&opts, &format!("Table.RowCount({read})"), "600");
}

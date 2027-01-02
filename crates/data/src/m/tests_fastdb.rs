//! The fast path of a database file's table (`fastdb.rs`) against the evaluator: the DuckDB
//! fixtures DuckDB wrote (types, compressions, deleted, updated and added rows) and SQLite files
//! SQLite wrote, loaded both ways, with and without a type step, must give the same table or
//! the same error.

use super::tests_fastexcel::{Rng, TYPES, compare};
use super::*;
use crate::tempdir::TempDir;

fn db_fast(
    main: &ast::Expr,
    interp: &mut eval::Interp,
    opts: &SourceOptions,
    sink: Option<fastcsv::CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    fastdb::try_load_into(main, interp, opts, sink)
}

fn options(dir: &TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    }
}

/// The Navigator's query over table `schema.table` of a DuckDB file, or `table` of a SQLite one
/// (`schema` empty).
fn query(path: &std::path::Path, schema: &str, table: &str, types: Option<&str>) -> String {
    let file = path.to_str().unwrap();
    let mut q = if schema.is_empty() {
        let c = sources::text_literal(&navigate::sqlite_connection(file));
        format!(
            "let Source = Odbc.DataSource({c}, [HierarchicalNavigation=true]), \
             T = Source{{[Name=\"{table}\",Kind=\"Table\"]}}[Data]"
        )
    } else {
        let c = sources::text_literal(&navigate::duckdb_connection(file));
        let name = path.file_stem().unwrap().to_str().unwrap();
        format!(
            "let Source = Odbc.DataSource({c}, [HierarchicalNavigation=true]), \
             D = Source{{[Name=\"{name}\",Kind=\"Database\"]}}[Data], \
             S = D{{[Name=\"{schema}\",Kind=\"Schema\"]}}[Data], \
             T = S{{[Name=\"{table}\",Kind=\"Table\"]}}[Data]"
        )
    };
    match types {
        Some(t) => q.push_str(&format!(", Typed = Table.TransformColumnTypes(T, {t}) in Typed")),
        None => q.push_str(" in T"),
    }
    q
}

/// The kinds of column the chunks of `q` hold through a sink that takes packed ones.
fn kinds(q: &str, opts: &SourceOptions) -> Vec<&'static str> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut sink = |c: crate::Chunk| {
        seen = c
            .columns()
            .iter()
            .map(|c| match c.values {
                crate::Values::Cells(_) => "cells",
                crate::Values::Coded(_) | crate::Values::Indexed(_) => "coded",
                crate::Values::Texts(_) => "texts",
                crate::Values::Kept(_) => "kept",
                crate::Values::Int { .. } => "int",
                crate::Values::Decimal { .. } => "decimal",
                crate::Values::Real { .. } => "real",
                crate::Values::DateTime { .. } => "date",
            })
            .collect();
        Ok(())
    };
    let r = fast_chunks(q, opts, &mut sink).unwrap();
    assert!(matches!(r, Chunked::Streamed { .. }), "{q}");
    seen
}

/// A type step's list: any type over about half of the columns.
fn steps<S: AsRef<str>>(rng: &mut Rng, names: &[S]) -> String {
    let mut out = Vec::new();
    for n in names {
        if rng.below(2) == 0 {
            out.push(format!("{{\"{}\", {}}}", n.as_ref(), rng.pick(TYPES)));
        }
    }
    format!("{{{}}}", out.join(", "))
}

fn duckdb_fixture(dir: &TempDir, name: &str) -> std::path::PathBuf {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures");
    let gunzip = |file: &str| {
        let gz = std::fs::read(fixtures.join(file)).ok()?;
        miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).ok()
    };
    let path = dir.join(format!("{name}.duckdb"));
    std::fs::write(&path, gunzip(&format!("{name}.duckdb.gz")).unwrap()).unwrap();
    if let Some(wal) = gunzip(&format!("{name}.duckdb.wal.gz")) {
        std::fs::write(dir.join(format!("{name}.duckdb.wal")), wal).unwrap();
    }
    path
}

#[test]
fn duckdb_tables_load_as_the_evaluator_loads_them() {
    let dir = TempDir::new("mq-fastdb-duckdb");
    let opts = options(&dir);
    let mut rng = Rng(11);
    let (mut taken, mut typed) = (0, 0);
    for (name, schema, tables) in [
        ("storage69", "main", &["t"][..]),
        ("storage69", "sales", &["orders"]),
        ("storage68", "main", &["t"]),
        ("alp", "main", &["a", "rd", "del"]),
        ("rowgroups", "main", &["big", "del"]),
        ("wal", "main", &["t", "bulk"]),
        // a generated column
        ("v2", "main", &["kept", "audit", "parent"]),
        // many, some of whose cells are errors
        ("generated", "main", &["g"]),
        ("v2", "outside.inside", &["t"]),
        ("walschema", "main", &["q"]),
        ("moretypes", "main", &["geo"]),
        ("geometry", "main", &["mixed", "points"]),
        ("dictionary", "main", &["c"]),
        ("fsst", "main", &["c"]),
        ("bitpacking128", "main", &["h"]),
    ] {
        let path = duckdb_fixture(&dir, name);
        for table in tables {
            let q = query(&path, schema, table, None);
            let took = compare(db_fast, &q, &opts, false);
            taken += usize::from(took);
            // a type step over some columns, any type over any column
            let names: Vec<String> = evaluate_with(&q, &opts, false).map_or_else(
                |_| Vec::new(),
                |t| t.columns().iter().map(|c| c.name.clone()).collect(),
            );
            for _ in 0..3 {
                let steps = steps(&mut rng, &names);
                let q = query(&path, schema, table, Some(&steps));
                typed += usize::from(compare(db_fast, &q, &opts, true));
            }
        }
    }
    assert!(taken >= 17, "{taken}");
    // most of the type steps load by blocks too
    assert!(typed >= 25, "{typed}");
    // nested columns do not load: with them removed, the others load by blocks
    let path = duckdb_fixture(&dir, "nested");
    let q = query(&path, "main", "kinds", None);
    assert!(!compare(db_fast, &q, &opts, true));
    let removed = "Table.RemoveColumns(T, {\"l\", \"ls\", \"ll\", \"s\", \"sl\", \"m\", \"a\", \"un\"})";
    let q = q.replace(" in T", &format!(", R = {removed} in R"));
    assert!(compare(db_fast, &q, &opts, false));
}

#[test]
fn sqlite_tables_load_as_the_evaluator_loads_them() {
    let dir = TempDir::new("mq-fastdb-sqlite");
    let opts = options(&dir);
    let mut rng = Rng(5);
    let mut stepped = 0;
    for encoding in ["UTF-8", "UTF-16le"] {
        let path = dir.join(format!("{encoding}.db"));
        let con = rusqlite::Connection::open(&path).unwrap();
        // small pages, so that a few thousand rows are several blocks (`blocks.rs`)
        con.execute_batch(&format!(
            "PRAGMA encoding = '{encoding}'; PRAGMA page_size = 512;
             CREATE TABLE typed (id INTEGER PRIMARY KEY, n INTEGER, x REAL, t TEXT, d DATE, m NUMERIC(10,2));
             CREATE TABLE loose (a, b, c DATETIME, big);
             CREATE TABLE late (n INTEGER, x REAL, u);
             CREATE TABLE empty (a INTEGER, b);
             CREATE TABLE halved (a INTEGER, t TEXT);
             CREATE TABLE photo (a INTEGER, b BLOB); INSERT INTO photo VALUES (1, x'00');
             CREATE TABLE kv (v INTEGER, k TEXT, x REAL, p INTEGER, PRIMARY KEY (k, p DESC)) WITHOUT ROWID;
             CREATE TABLE made (a INTEGER, b INTEGER GENERATED ALWAYS AS (a * 2), t TEXT, u TEXT AS (upper(t) || c),
                 c AS (CASE WHEN a % 2 THEN a / 4.0 ELSE t END), s AS (a + 1) STORED, bad AS (hex(a)));
             WITH RECURSIVE r(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM r WHERE i < 3999)
             INSERT INTO typed SELECT i * 3, CASE WHEN i % 7 THEN i * 1000003 END,
                 CASE i % 5 WHEN 0 THEN NULL WHEN 1 THEN -0.0 WHEN 2 THEN i ELSE i / 3.0 END,
                 CASE i % 6 WHEN 0 THEN NULL WHEN 1 THEN '' WHEN 2 THEN printf('%0900d', i) ELSE 'é' || (i % 40) END,
                 date('2024-01-01', (i % 400) || ' days'),
                 CASE i % 4 WHEN 0 THEN i WHEN 1 THEN i / 8.0 WHEN 2 THEN 9007199254740993 END FROM r;
             INSERT INTO loose SELECT n, CASE WHEN n % 2 THEN n ELSE 'x' || n END, 5, 9000000000000000 + id FROM typed;
             INSERT INTO late SELECT n, x, id FROM typed; INSERT INTO late VALUES (1, 'n/a', 'last');
             INSERT INTO halved SELECT id, t FROM typed; DELETE FROM halved WHERE a % 2;
             ALTER TABLE halved ADD COLUMN later INTEGER DEFAULT 42;
             INSERT INTO kv SELECT n, coalesce(t, 'none'), id, id FROM typed; DELETE FROM kv WHERE p % 5 = 0;
             ALTER TABLE kv ADD COLUMN later INTEGER DEFAULT 7;
             INSERT INTO made (a, t) SELECT id, t FROM typed;"
        ))
        .unwrap();
        drop(con);
        for (table, fast) in [
            ("typed", true),
            ("loose", true),
            ("late", false),
            ("empty", true),
            ("halved", true),
            ("photo", false),
            ("kv", true),
            ("made", true),
        ] {
            let q = query(&path, "", table, None);
            assert_eq!(compare(db_fast, &q, &opts, !fast), fast, "{q}");
            let names: &[&str] = match table {
                "typed" => &["id", "n", "x", "t", "d", "m"],
                "loose" => &["a", "b", "c", "big"],
                "kv" => &["v", "k", "x", "p", "later"],
                "made" => &["a", "b", "u", "c", "s"],
                _ => continue,
            };
            for _ in 0..12 {
                let steps = steps(&mut rng, names);
                let q = query(&path, "", table, Some(&steps));
                stepped += usize::from(compare(db_fast, &q, &opts, true));
            }
        }
        // columns chosen before or after the type step; those left are read by blocks still
        let typed = query(
            &path,
            "",
            "made",
            Some("{{\"b\", type text}, {\"a\", type number}}"),
        );
        for (step, fast) in [
            ("Table.SelectColumns(Typed, {\"u\", \"b\"})", true),
            ("Table.SelectColumns(Typed, \"b\")", true),
            (
                "Table.RemoveColumns(Table.RemoveColumns(Typed, {\"u\", \"bad\"}), {\"t\"})",
                true,
            ),
            ("Table.SelectColumns(Typed, {\"zz\"})", false),
            ("Table.SelectColumns(Typed, {\"b\", \"b\"})", false),
            ("Table.RemoveColumns(Typed, {\"zz\"}, MissingField.Ignore)", false),
        ] {
            let q = typed.replace(" in Typed", &format!(", Chosen = {step} in Chosen"));
            assert_eq!(compare(db_fast, &q, &opts, !fast), fast, "{q}");
        }
        let q =
            query(&path, "", "photo", None).replace(" in T", ", R = Table.RemoveColumns(T, {\"b\"}) in R");
        compare(db_fast, &q, &opts, false);
        // text among numbers in the last row only: the error names it, whatever was streamed
        let e = fast_chunks(&query(&path, "", "late", None), &opts, &mut |_| Ok(()));
        assert!(e.is_err_and(|e| e.to_string().contains("row 4001")));
        assert_eq!(
            kinds(&query(&path, "", "typed", None), &opts),
            ["int", "int", "real", "texts", "texts", "real"]
        );
        assert_eq!(
            kinds(&query(&path, "", "typed", Some("{{\"d\", type date}}")), &opts)[4],
            "date"
        );
        // currencies of whole numbers, of doubles with and without more than four decimals and past
        // their range; dates and times of texts met many times
        for steps in [
            "{{\"id\", Currency.Type}, {\"n\", Currency.Type}, {\"x\", Currency.Type}, {\"d\", type date}}",
            "{{\"m\", Currency.Type}, {\"d\", type datetime}, {\"t\", type date}}",
        ] {
            compare(db_fast, &query(&path, "", "typed", Some(steps)), &opts, true);
        }
    }
    assert!(stepped >= 60, "{stepped}");
}

/// A generated column BIcraft's SQL does not compute for one row is an error in that row alone, read
/// by blocks or by the evaluator.
#[test]
fn blocks_agree_on_a_computed_column() {
    let dir = TempDir::new("mq-fastdb-computed");
    let opts = options(&dir);
    let path = dir.join("dates.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "PRAGMA page_size = 512;
         CREATE TABLE d (id INTEGER PRIMARY KEY, ts TEXT, pad TEXT, day TEXT AS (date(ts)) VIRTUAL);
         WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 9000)
         INSERT INTO d (ts, pad) SELECT '2024-05-01 10:00:00.123456', printf('%0400d', i) FROM r;",
    )
    .unwrap();
    // (a row a page: more than one block)
    let q = query(&path, "", "d", None);
    assert!(compare(db_fast, &q, &opts, false));
    let day = |r: usize| {
        let t = load_m_with(&q, &opts).unwrap();
        t.column("day").unwrap().values[r].clone()
    };
    assert_eq!(day(8999), CellValue::Text("2024-05-01".into()));
    con.execute_batch("UPDATE d SET ts = '2024-05-01T10:00:00Z' WHERE id = 1500")
        .unwrap();
    assert!(compare(db_fast, &q, &opts, false));
    let read = CellValue::Text("2024-05-01".into());
    assert_eq!(
        (day(0), day(1498), day(1499), day(1500), day(8999)),
        (read.clone(), read.clone(), CellValue::Null, read.clone(), read)
    );
    con.execute_batch("UPDATE d SET ts = '2024-05-01T10:00:00Z'")
        .unwrap();
    assert!(compare(db_fast, &q, &opts, false));
}

/// The pass that finds the type of a column without one stops at the row cap, as the load does.
#[test]
fn the_pass_that_types_a_column_stops_at_the_row_cap() {
    let dir = TempDir::new("mq-fastdb-cap");
    let mut opts = options(&dir);
    let path = dir.join("loose.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE TABLE loose (a);
         WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 3000)
         INSERT INTO loose SELECT i FROM r;",
    )
    .unwrap();
    let q = query(&path, "", "loose", None);
    assert!(compare(db_fast, &q, &opts, false));
    opts.limits.max_rows = 100;
    assert!(!compare(db_fast, &q, &opts, true));
    let e = load_m_with(&q, &opts).unwrap_err();
    assert!(e.to_string().contains("100 rows"), "{e}");
}

/// Blocks given on cost a step for 64 cells, as a Parquet file's: a table whose cells are more than the steps allowed is
/// loaded, one column's type found first or not, and a statement over it too. Held whole, each cell is a step.
#[test]
fn blocks_given_on_are_counted_by_64_cells() {
    let dir = TempDir::new("mq-fastdb-steps");
    let mut opts = options(&dir);
    let path = dir.join("wide.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE TABLE wide (a INT, b INT, c INT, d INT, e INT, f INT, g INT, h TEXT);
         CREATE TABLE loose (a INT, b INT, c INT, d INT, e INT, f INT, g INT, h);
         WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 4000)
         INSERT INTO wide SELECT i, i, i, i, i, i, i, 't' FROM r;
         INSERT INTO loose SELECT * FROM wide;
         CREATE VIEW seen AS SELECT * FROM wide WHERE a > 0;",
    )
    .unwrap();
    let count = |q: &str, opts: &SourceOptions| {
        let mut read = 0;
        let mut sink = |c: crate::Chunk| {
            read += c.row_count();
            Ok(())
        };
        fast_chunks(q, opts, &mut sink).map(|c| match c {
            Chunked::Whole(t) => t.row_count(),
            Chunked::Streamed { .. } => read,
        })
    };
    // (those of the file's bytes too)
    opts.limits.max_steps = 20_000;
    for table in ["wide", "loose"] {
        assert_eq!(
            count(&query(&path, "", table, None), &opts).unwrap(),
            4_000,
            "{table}"
        );
    }
    let q = query(&path, "", "wide", None);
    assert!(load_m_with(&q, &opts).unwrap_err().to_string().contains("steps"));
    let view = query(&path, "", "seen", None).replace("Kind=\"Table\"", "Kind=\"View\"");
    assert_eq!(count(&view, &opts).unwrap(), 4_000);
}

#[test]
fn duckdb_columns_are_packed_and_other_queries_are_the_evaluators() {
    let dir = TempDir::new("mq-fastdb-kinds");
    let mut opts = options(&dir);
    let path = duckdb_fixture(&dir, "storage69");
    let q = query(&path, "main", "t", None);
    assert_eq!(
        kinds(&q, &opts),
        ["int", "coded", "coded", "coded", "coded", "real"]
    );
    // a view, a step after the table, another item of the navigation
    for other in [
        query(&path, "main", "v", None).replace("Table\"]}[Data] in", "View\"]}[Data] in"),
        q.replace(" in T", ", F = Table.FirstN(T, 5) in F"),
        q.replace(" in T", ", F = D[Name] in F"),
    ] {
        let main = parser::parse(&other, &opts.limits).unwrap();
        let mut interp = eval::Interp::new(&opts, Vec::new());
        assert!(db_fast(&main, &mut interp, &opts, None).is_none(), "{other}");
    }
    // the row cap stops the load, and a database over the memory a load may take is refused
    opts.limits.max_rows = 2999;
    compare(db_fast, &q, &opts, false);
    opts.limits = crate::Limits {
        max_load_bytes: 50_000,
        ..crate::Limits::default()
    };
    let e = load_m_with(&q, &opts).unwrap_err();
    assert!(e.to_string().contains("load budget"), "{e}");
    // the cap of text sources is not a database's
    opts.limits = crate::Limits {
        max_bytes: 50_000,
        ..crate::Limits::default()
    };
    assert_eq!(load_m_with(&q, &opts).unwrap().row_count(), 3000);
}

/// A table of a database file larger than the memory a load may take is read from the disk, both ways, without the
/// rest of the file.
#[test]
fn a_table_of_a_database_larger_than_the_memory_loads() {
    let dir = TempDir::new("mq-fastdb-large");
    let mut opts = options(&dir);
    opts.limits.max_load_bytes = 36 << 20;
    let path = dir.join("large.sqlite");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE TABLE before (b BLOB); CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO before VALUES (zeroblob(40000000));
         WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 2000)
         INSERT INTO t SELECT i, 'name ' || (i % 50) FROM r;",
    )
    .unwrap();
    drop(con);
    let q = query(&path, "", "t", None);
    compare(db_fast, &q, &opts, true);
    assert_eq!(load_m_with(&q, &opts).unwrap().row_count(), 2000);
    // (a file DuckDB cut shorter in its header keeps its length)
    let duck = duckdb_fixture(&dir, "localsql");
    let file = std::fs::OpenOptions::new().write(true).open(&duck).unwrap();
    file.set_len(40 << 20).unwrap();
    let q = query(&duck, "main", "people", None);
    compare(db_fast, &q, &opts, true);
    assert_eq!(load_m_with(&q, &opts).unwrap().row_count(), 6);
}

//! `Odbc.DataSource` and `Odbc.Query` over DuckDB database files (issue #30): the files DuckDB
//! wrote for `crates/duckdb`'s tests (`crates/duckdb/tests/fixtures`), read by BIcraft without
//! any ODBC driver. The navigation shape follows Desktop's ODBC Navigator with hierarchical
//! navigation as documented; it was not compared with Desktop (no DuckDB ODBC driver installed).

use crate::{CellValue, Error, SourceOptions};

/// The DuckDB fixture `name`, gunzipped (`gzip -9 -n`: a 10-byte header, an 8-byte trailer).
fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../duckdb/tests/fixtures")
        .join(format!("{name}.duckdb.gz"));
    let gz = std::fs::read(p).unwrap();
    miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap()
}

/// A folder the evaluator may read, holding the fixture `name` as `<name>.duckdb`.
fn setup(label: &str, name: &str) -> (crate::tempdir::TempDir, SourceOptions, std::path::PathBuf) {
    let dir = crate::tempdir::TempDir::new(label);
    let path = dir.join(format!("{name}.duckdb"));
    std::fs::write(&path, fixture(name)).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    (dir, opts, path)
}

fn conn(path: &std::path::Path) -> String {
    let c = super::navigate::duckdb_connection(path.to_str().unwrap());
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
fn odbc_with_the_duckdb_driver_navigates_database_schema_then_tables() {
    let (_dir, opts, path) = setup("mq-duckdb", "catalog");
    let src = format!(
        "Odbc.DataSource({}, [HierarchicalNavigation = true])",
        conn(&path)
    );
    eq(&opts, &format!("{src}[Name]"), "{\"catalog\"}");
    eq(&opts, &format!("{src}[Kind]"), "{\"Database\"}");
    let db = format!("{src}{{[Name = \"catalog\", Kind = \"Database\"]}}[Data]");
    eq(&opts, &format!("{db}[Name]"), "{\"main\", \"sales\"}");
    let main = format!("{db}{{[Name = \"main\", Kind = \"Schema\"]}}[Data]");
    eq(
        &opts,
        &format!("{main}[Name]"),
        "{\"measures\", \"people\", \"visits\", \"adults\", \"all_people\", \"totals\"}",
    );
    eq(
        &opts,
        &format!("{main}[Kind]"),
        "{\"Table\", \"Table\", \"Table\", \"View\", \"View\", \"View\"}",
    );
    let people = format!("{main}{{[Name = \"people\", Kind = \"Table\"]}}[Data]");
    eq(
        &opts,
        &format!("Table.SelectColumns({people}, {{\"id\", \"name\", \"age\"}})"),
        "#table(type table [id = Int32.Type, name = text, age = Int32.Type], \
         {{1, \"Ada\", 36}, {2, \"Bob\", null}, {3, \"Cy\", 7}})",
    );
    // a column BIcraft does not read keeps its place, each cell an error saying why
    eq(
        &opts,
        &format!("Table.ColumnNames({people})"),
        "{\"id\", \"name\", \"age\", \"twice\", \"feeling\", \"tags\", \"place\", \"span\", \"uid\"}",
    );
    for (column, word) in [("twice", "generated"), ("feeling", "ENUM"), ("span", "INTERVAL")] {
        eq(
            &opts,
            &format!("Text.Contains((try {people}{{0}}[{column}])[Error][Message], \"{word}\")"),
            "true",
        );
    }
    // another schema, a decimal column
    let orders = format!(
        "{db}{{[Name = \"sales\", Kind = \"Schema\"]}}[Data]{{[Name = \"orders\", Kind = \"Table\"]}}[Data]"
    );
    eq(&opts, &format!("{orders}[amount]"), "{9.99, 100, 0.5}");
    eq(
        &opts,
        &format!("Table.Schema({orders})[TypeName]{{2}}"),
        "\"Decimal.Type\"",
    );
    // a view that is SELECT * FROM a table loads it; another is listed but not loadable
    eq(
        &opts,
        &format!("Table.RowCount({main}{{[Name = \"all_people\", Kind = \"View\"]}}[Data])"),
        "3",
    );
    eq(
        &opts,
        &format!(
            "Text.Contains((try {main}{{[Name = \"adults\", Kind = \"View\"]}}[Data])[Error][Message], \
             \"does not run SQL views\")"
        ),
        "true",
    );
    // without hierarchical navigation: one flat table with the schema of each item
    let flat = format!("Odbc.DataSource({})", conn(&path));
    eq(
        &opts,
        &format!("Table.ColumnNames({flat})"),
        "{\"Name\", \"Data\", \"Schema\", \"Item\", \"Kind\"}",
    );
    eq(
        &opts,
        &format!("Table.RowCount({flat}{{[Schema = \"sales\", Item = \"orders\"]}}[Data])"),
        "3",
    );
    // Odbc.Query runs SELECT * FROM [schema.]table only
    eq(
        &opts,
        &format!(
            "Table.RowCount(Odbc.Query({}, \"select * from sales.\"\"orders\"\";\"))",
            conn(&path)
        ),
        "3",
    );
    eq(
        &opts,
        &format!(
            "Table.RowCount(Odbc.Query({}, \"SELECT * FROM all_people\"))",
            conn(&path)
        ),
        "3",
    );
    let e = super::load_m_with(
        &format!("Odbc.Query({}, \"SELECT name FROM people\")", conn(&path)),
        &opts,
    )
    .unwrap_err();
    assert!(e.to_string().contains("SELECT * FROM <table>"), "{e}");
}

#[test]
fn duckdb_types_map_to_m_types_and_values() {
    let (_dir, opts, path) = setup("mq-duckdb-types", "types");
    let t = format!(
        "Odbc.DataSource({}){{[Schema = \"main\", Item = \"types\"]}}[Data]",
        conn(&path)
    );
    eq(
        &opts,
        &format!("Table.Schema({t})[TypeName]"),
        "{\"Logical.Type\", \"Int8.Type\", \"Int16.Type\", \"Int32.Type\", \"Int64.Type\", \
         \"Number.Type\", \"Byte.Type\", \"Int32.Type\", \"Int64.Type\", \"Number.Type\", \
         \"Number.Type\", \"Single.Type\", \"Double.Type\", \"Decimal.Type\", \"Decimal.Type\", \
         \"Decimal.Type\", \"Decimal.Type\", \"Text.Type\", \"Binary.Type\", \"Date.Type\", \
         \"Time.Type\", \"Datetime.Type\", \"Datetimezone.Type\", \"Datetime.Type\", \"Datetime.Type\"}",
    );
    let cols = "{\"b\", \"ti\", \"bi\", \"ub\", \"fl\", \"dec4\", \"dec9\", \"s\", \"bl\", \"dt\", \"tm\", \
                \"ts\", \"tz\", \"ts_s\", \"ts_ms\"}";
    eq(
        &opts,
        &format!("Record.FieldValues(Record.SelectFields({t}{{0}}, {cols}))"),
        "{true, -128, -9223372036854775808, 0, -1.5, -999.9, -9999999.99, \"\", #binary({0, 255}), \
         #date(1900, 1, 1), #time(0, 0, 0), #datetime(1900, 1, 1, 0, 0, 0), \
         #datetimezone(1970, 1, 1, 0, 0, 0, 0, 0), #datetime(1900, 1, 1, 0, 0, 0), \
         #datetime(1900, 1, 1, 0, 0, 0.001)}",
    );
    eq(
        &opts,
        &format!("Record.FieldValues(Record.SelectFields({t}{{1}}, {cols}))"),
        "{false, 127, 9223372036854775807, 18446744073709551615, 3.5, 12.3, 1234.56, \
         \"héllo, wörld\", #binary({97, 98, 99}), #date(2024, 2, 29), #time(23, 59, 59.999), \
         #datetime(2024, 2, 29, 12, 34, 56.789), #datetimezone(2024, 2, 29, 12, 34, 56.789, 0, 0), \
         #datetime(2024, 2, 29, 12, 34, 56), #datetime(2024, 2, 29, 12, 34, 56.789)}",
    );
    eq(&opts, &format!("{t}{{1}}[dec38]"), "1.5");
    eq(
        &opts,
        &format!("List.MatchesAll(Record.FieldValues({t}{{2}}), each _ = null)"),
        "true",
    );
}

#[test]
fn alp_tables_load_and_a_pending_write_ahead_log_is_refused_by_name() {
    let (dir, opts, path) = setup("mq-duckdb-bad", "alp");
    let m = format!(
        "Odbc.DataSource({}){{[Schema = \"main\", Item = \"a\"]}}[Data]",
        conn(&path)
    );
    // ALP doubles and floats load, with their NULLs (every 13th x, every 17th f)
    eq(&opts, &format!("Table.RowCount({m})"), "5000");
    eq(
        &opts,
        &format!("Table.RowCount(Table.SelectRows({m}, each [x] = null or [f] = null))"),
        "385 + 295 - 23",
    );
    // a write-ahead log with changes: checkpoint first
    let wal = dir.join("alp.duckdb.wal");
    std::fs::write(&wal, b"pending").unwrap();
    let e = super::load_m_with(&format!("Table.RowCount({m})"), &opts)
        .unwrap_err()
        .to_string();
    assert!(e.contains("CHECKPOINT") && e.contains("write-ahead log"), "{e}");
    // an empty log is no change: the file's three tables a, del and rd
    std::fs::write(&wal, b"").unwrap();
    eq(
        &opts,
        &format!("Table.RowCount(Odbc.DataSource({}))", conn(&path)),
        "3",
    );
    // a newer storage version is refused with its number
    std::fs::write(dir.join("newer.duckdb"), fixture("newer")).unwrap();
    eq(
        &opts,
        &format!(
            "Text.Contains((try Odbc.DataSource({}))[Error][Message], \"storage version 65\")",
            conn(&dir.join("newer.duckdb"))
        ),
        "true",
    );
    // a file that is not DuckDB, an in-memory database, a damaged file
    std::fs::write(dir.join("text.duckdb"), "not a database").unwrap();
    eq(
        &opts,
        &format!(
            "(try Odbc.DataSource({}))[Error][Reason]",
            conn(&dir.join("text.duckdb"))
        ),
        "\"DataFormat.Error\"",
    );
    eq(
        &opts,
        "Text.Contains((try Odbc.DataSource(\"driver={DuckDB Driver};database=:memory:\"))[Error][Message], \"in-memory\")",
        "true",
    );
    let mut bytes = fixture("catalog");
    for i in (12_288..bytes.len()).step_by(61) {
        bytes[i] ^= 0xa5;
    }
    std::fs::write(dir.join("damaged.duckdb"), &bytes).unwrap();
    let r = super::load_m_with(
        &format!("Odbc.DataSource({})", conn(&dir.join("damaged.duckdb"))),
        &opts,
    );
    assert!(matches!(r, Err(Error::Evaluation { .. })), "{r:?}");
}

#[test]
fn the_navigator_lists_each_schemas_tables_and_views() {
    use super::navigate::{NavKind, NavOptions, navigate};
    let (_dir, opts, path) = setup("mq-duckdb-nav", "catalog");
    let p = path.to_str().unwrap();
    assert_eq!(NavKind::from_extension(p), Some(NavKind::DuckDb));
    let items = navigate(NavKind::DuckDb, p, &opts, &NavOptions::default()).unwrap();
    let listed: Vec<(&str, &str)> = items.iter().map(|i| (i.name.as_str(), i.kind.as_str())).collect();
    assert_eq!(
        listed,
        [
            ("measures", "Table"),
            ("people", "Table"),
            ("visits", "Table"),
            ("adults", "View"),
            ("all_people", "View"),
            ("totals", "View"),
            ("orders", "Table"),
            ("all_orders", "View"),
        ]
    );
    let orders = &items[6];
    assert!(orders.error.is_none(), "{orders:?}");
    assert!(
        orders
            .m
            .contains("Odbc.DataSource(\"driver={DuckDB Driver};database=")
            && orders.m.contains("[HierarchicalNavigation=true])")
            && orders
                .m
                .contains(r#"catalog_Database = Source{[Name="catalog",Kind="Database"]}[Data]"#)
            && orders
                .m
                .contains(r#"sales_Schema = catalog_Database{[Name="sales",Kind="Schema"]}[Data]"#)
            && orders
                .m
                .contains(r#"orders_Table = sales_Schema{[Name="orders",Kind="Table"]}[Data]"#)
            && !orders.m.contains("TransformColumnTypes"),
        "{}",
        orders.m
    );
    let t = super::load_m_with(&orders.m, &opts).unwrap();
    assert_eq!(t.row_count(), 3);
    assert!(
        items[3]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("does not run SQL views")),
        "{:?}",
        items[3]
    );
}

//! `Odbc.DataSource` and `Odbc.Query` over DuckDB database files (issue #30): the files DuckDB
//! wrote for `crates/duckdb`'s tests (`crates/duckdb/tests/fixtures`), read by BIcraft without
//! any ODBC driver. The navigation shape follows Desktop's ODBC Navigator with hierarchical
//! navigation as documented; it was not compared with Desktop (no DuckDB ODBC driver installed).

use crate::{CellValue, Error, SourceOptions};

/// The DuckDB fixture `name`, gunzipped.
fn fixture(name: &str) -> Vec<u8> {
    gunzip(&format!("{name}.duckdb.gz"))
}

/// A DuckDB fixture file, gunzipped (`gzip -9 -n`: a 10-byte header, an 8-byte trailer).
fn gunzip(file: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../duckdb/tests/fixtures")
        .join(file);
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
    // the generated column is computed
    eq(
        &opts,
        &format!("Table.ColumnNames({people})"),
        "{\"id\", \"name\", \"age\", \"twice\", \"feeling\", \"tags\", \"place\", \"span\", \"uid\"}",
    );
    eq(
        &opts,
        &format!("Table.SelectColumns({people}, {{\"age\", \"twice\"}})"),
        "#table(type table [age = Int32.Type, twice = Int32.Type], {{36, 72}, {null, null}, {7, 14}})",
    );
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
    // views load: their SQL runs (m/tests_local_sql.rs has the rest)
    eq(
        &opts,
        &format!("Table.RowCount({main}{{[Name = \"all_people\", Kind = \"View\"]}}[Data])"),
        "3",
    );
    eq(
        &opts,
        &format!("{main}{{[Name = \"adults\", Kind = \"View\"]}}[Data][name]"),
        "{\"Ada\"}",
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
    // Odbc.Query runs a statement of the SQL subset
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
    eq(
        &opts,
        &format!(
            "Odbc.Query({}, \"SELECT name FROM people ORDER BY id DESC\")[name]",
            conn(&path)
        ),
        "{\"Cy\", \"Bob\", \"Ada\"}",
    );
    let e = super::load_m_with(
        &format!(
            "Odbc.Query({}, \"SELECT name FROM people QUALIFY id > 1\")",
            conn(&path)
        ),
        &opts,
    )
    .unwrap_err();
    assert!(e.to_string().contains("QUALIFY"), "{e}");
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
         \"Time.Type\", \"DateTime.Type\", \"DateTimeZone.Type\", \"DateTime.Type\", \"DateTime.Type\"}",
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
         \"héllo, wörld\", #binary({97, 98, 99}), #date(2024, 2, 29), #time(23, 59, 59.999999), \
         #datetime(2024, 2, 29, 12, 34, 56.789012), #datetimezone(2024, 2, 29, 12, 34, 56.789012, 0, 0), \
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
fn duckdb_nested_and_other_types_load_as_m_lists_records_durations_and_text() {
    let (_dir, opts, path) = setup("mq-duckdb-nested", "nested");
    let item = |name: &str| {
        format!(
            "Odbc.DataSource({}){{[Schema = \"main\", Item = \"{name}\"]}}[Data]",
            conn(&path)
        )
    };
    let t = item("kinds");
    eq(
        &opts,
        &format!("Table.Schema({t})[TypeName]"),
        "{\"Int32.Type\", \"Text.Type\", \"Text.Type\", \"Duration.Type\", \"Text.Type\", \
         \"DateTime.Type\", \"List.Type\", \"List.Type\", \"List.Type\", \"Record.Type\", \
         \"List.Type\", \"List.Type\", \"List.Type\", \"Any.Type\"}",
    );
    eq(&opts, &format!("Table.RowCount({t})"), "2300");
    // row 2 as make.sql computes it; a MAP's entries are records [Key, Value]
    eq(
        &opts,
        &format!("{t}{{2}}"),
        "[n = 2, e = \"happy\", e2 = \"v14\", iv = #duration(62, 0, 0, -2.498), \
         u = \"00000000-0000-4000-8000-000000002002\", tns = #datetime(1938, 4, 26, 22, 13, 20.0000002), \
         l = {20, 21}, ls = {\"s2-0\", \"s2-1\"}, ll = {{}, {1}}, s = [a = 2, b = \"b2\"], \
         sl = {[k = \"k0\", v = {}], [k = \"k1\", v = {2}]}, \
         m = {[Key = \"m0\", Value = 0], [Key = \"m1\", Value = null]}, a = {2, 3, 4}, un = 2]",
    );
    eq(&opts, &format!("{t}{{2049}}[un]"), "\"t2049\"");
    eq(&opts, &format!("{t}{{2049}}[l]"), "{20490}");
    // the edge rows: an infinite TIMESTAMP_NS is an error cell; a BIT[] column is not read
    let e = item("edge");
    eq(&opts, &format!("(try {e}{{0}}[tns])[HasError]"), "true");
    eq(
        &opts,
        &format!("{e}{{2}}[tns]"),
        "#datetime(1969, 12, 31, 23, 59, 59.9999999)",
    );
    eq(&opts, &format!("{e}{{0}}[iv]"), "#duration(-362, 0, 0, 0)");
    eq(
        &opts,
        &format!("{e}{{0}}[u]"),
        "\"ffffffff-ffff-ffff-ffff-ffffffffffff\"",
    );
    eq(
        &opts,
        &format!("{e}{{0}}[s]"),
        "[x = {1, null}, y = [z = \"deep\"]]",
    );
    eq(&opts, &format!("{e}[bits]"), "{{\"101\"}, null, {}}");
}

#[test]
fn duckdb_time_ns_time_tz_bit_and_bignum_load_as_m_times_text_and_numbers() {
    let (dir, opts, path) = setup("mq-duckdb-moretypes", "moretypes");
    std::fs::write(
        dir.join("moretypes.duckdb.wal"),
        gunzip("moretypes.duckdb.wal.gz"),
    )
    .unwrap();
    let item = |name: &str| {
        format!(
            "Odbc.DataSource({}){{[Schema = \"main\", Item = \"{name}\"]}}[Data]",
            conn(&path)
        )
    };
    let t = item("m");
    eq(
        &opts,
        &format!("Table.Schema({t})[TypeName]"),
        "{\"Int32.Type\", \"Time.Type\", \"Time.Type\", \"Text.Type\", \"Number.Type\", \
         \"List.Type\", \"Record.Type\"}",
    );
    eq(&opts, &format!("Table.RowCount({t})"), "2104");
    // row 1 as DuckDB answers it (moretypes.csv): times to the tick, a TIME WITH TIME ZONE
    // as written (its offset, -01:03:07, dropped), BIT as its bits, BIGNUM as a number
    eq(
        &opts,
        &format!("{t}{{1}}"),
        "[k = 1, tn = #time(1, 7, 13.1234567), tz = #time(5, 11, 17.004321), b = \"110\", n = 21, \
         lb = {\"1\"}, s = [t = #time(1, 7, 13.1234567), z = #time(5, 11, 17.004321), n = 21]]",
    );
    // past 128 bits a BIGNUM is the nearest double; past a double's range, an error cell
    eq(&opts, &format!("{t}{{69}}[n]"), "7.1e70");
    eq(&opts, &format!("{t}{{2100}}[n]"), "0");
    eq(&opts, &format!("{t}{{2100}}[s][n]"), "-1");
    eq(&opts, &format!("(try {t}{{2101}}[n])[HasError]"), "true");
    eq(&opts, &format!("{t}{{2101}}[tn]"), "#time(23, 59, 59.9999999)");
    eq(&opts, &format!("{t}{{2101}}[b]"), "\"0101010101010101\"");
    // 24:00:00, which DuckDB allows, is past M's times
    eq(&opts, &format!("(try {t}{{2102}}[tn])[HasError]"), "true");
    // GEOMETRY as its well-known text; a VARIANT as its value
    let g = item("geo");
    eq(&opts, &format!("List.Sum({g}[k])"), "45");
    eq(
        &opts,
        &format!("List.FirstN({g}[g], 2)"),
        "{null, \"POINT (1 1)\"}",
    );
    eq(
        &opts,
        &format!("List.FirstN({}[v], 4)", item("var")),
        "{null, 1, 2, null}",
    );
}

#[test]
fn a_variant_is_a_record_a_list_or_a_value_of_its_own_type() {
    for name in ["variant", "variant2"] {
        let (_dir, opts, path) = setup("mq-duckdb-variant", name);
        let t = format!(
            "Odbc.DataSource({}){{[Schema = \"main\", Item = \"v\"]}}[Data]",
            conn(&path)
        );
        eq(
            &opts,
            &format!("{t}{{6}}[x]"),
            "[id = 6, name = \"n6\", price = 1.5, tags = {6, 7}, deep = [on = true, day = #date(2024, 1, 7)]]",
        );
        eq(&opts, &format!("{t}{{2049}}[x]"), "\"text 2049\"");
        eq(&opts, &format!("{t}{{2052}}[x]"), "{1, 2, 2052}");
        eq(&opts, &format!("{t}{{4097}}[x]"), "4097000");
        eq(
            &opts,
            &format!(
                "Table.SelectColumns(Table.ExpandRecordColumn(Table.FirstN({t}, 3), \"x\", {{\"price\"}}), {{\"price\"}})"
            ),
            "#table({\"price\"}, {{0}, {0.25}, {0.5}})",
        );
        // the columns beside it load as those of any table
        eq(&opts, &format!("List.Sum({t}[k])"), "19124020");
        let sql = |q: &str| format!("Odbc.Query({}, \"{q}\")", conn(&path));
        eq(
            &opts,
            &format!("{}{{0}}[x][id]", sql("SELECT x FROM v WHERE k = 9")),
            "9",
        );
        // SQL does not compute with a value of any type
        let refused = super::load_m_with(&sql("SELECT k FROM v WHERE x = 1"), &opts);
        assert!(refused.is_err_and(|e| e.to_string().contains("comparisons")));
    }
}

#[test]
fn alp_tables_load_and_a_write_ahead_log_bicraft_does_not_replay_is_refused_by_name() {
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
    // a write-ahead log BIcraft does not replay (here, without the version entry DuckDB writes
    // since 1.1): checkpoint first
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
    // a storage version past those BIcraft reads is refused with its number: version 65 with
    // its number made 70 and the main header's checksum made right
    let mut newer = fixture("newer");
    newer[12..20].copy_from_slice(&70u64.to_le_bytes());
    let sum = newer[8..4096].as_chunks::<8>().0.iter().fold(5381u64, |h, w| {
        h ^ u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9)
    });
    newer[..8].copy_from_slice(&sum.to_le_bytes());
    std::fs::write(dir.join("newer.duckdb"), newer).unwrap();
    eq(
        &opts,
        &format!(
            "Text.Contains((try Odbc.DataSource({}))[Error][Message], \"storage version 70\")",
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
fn a_write_ahead_log_is_replayed() {
    let (dir, opts, path) = setup("mq-duckdb-wal", "wal");
    std::fs::write(dir.join("wal.duckdb.wal"), gunzip("wal.duckdb.wal.gz")).unwrap();
    let src = format!("Odbc.DataSource({})", conn(&path));
    let t = format!("{src}{{[Schema = \"main\", Item = \"t\"]}}[Data]");
    // the file's 3000 rows, then the log's: 10 added, 31 deleted, some updated
    eq(&opts, &format!("Table.RowCount({t})"), "2978");
    eq(&opts, &format!("{t}{{[id = 3]}}[name]"), "\"updated 3\"");
    eq(&opts, &format!("{t}{{[id = 5]}}[x]"), "null");
    eq(&opts, &format!("{t}{{[id = 3001]}}[name]"), "null");
    eq(&opts, &format!("{t}{{[id = 3002]}}[name]"), "\"new 2\"");
    eq(
        &opts,
        &format!("Table.RowCount({src}{{[Schema = \"main\", Item = \"bulk\"]}}[Data])"),
        "5000",
    );
    // the catalog the log left: `gone` dropped, `s.n` created
    eq(
        &opts,
        &format!("Table.RowCount(Table.SelectRows({src}, each [Item] = \"gone\"))"),
        "0",
    );
    eq(
        &opts,
        &format!("Table.RowCount({src}{{[Schema = \"s\", Item = \"n\"]}}[Data])"),
        "3",
    );
    // a .wal.checkpoint or .wal.recovery beside a log without a checkpoint marker: DuckDB
    // ignores both, and so does BIcraft
    std::fs::write(dir.join("wal.duckdb.wal.checkpoint"), b"pending").unwrap();
    std::fs::write(dir.join("wal.duckdb.wal.recovery"), b"scratch").unwrap();
    eq(&opts, &format!("Table.RowCount({t})"), "2978");
}

#[test]
fn an_interrupted_checkpoint_is_replayed_with_its_own_log() {
    // cpheader: a checkpoint DuckDB stopped before writing the file's header, so its .wal is
    // replayed (row 100 added, row 3 deleted)
    let (dir, opts, path) = setup("mq-duckdb-cp", "cpheader");
    let wal = gunzip("cpheader.duckdb.wal.gz");
    std::fs::write(dir.join("cpheader.duckdb.wal"), &wal).unwrap();
    let t = format!(
        "Odbc.DataSource({}){{[Schema = \"main\", Item = \"t\"]}}[Data]",
        conn(&path)
    );
    eq(&opts, &format!("Table.RowCount({t})"), "100");
    // the .wal.checkpoint is stamped even before it exists, so that the refresh cache sees one
    // appear
    let trace = crate::stamp::Trace::new();
    let traced = SourceOptions {
        trace: Some(trace.clone()),
        ..opts.clone()
    };
    super::load_m_with(&t, &traced).unwrap();
    let stamped = trace.sources();
    assert!(
        stamped.iter().any(|(_, p, _)| p
            .file_name()
            .is_some_and(|n| n == "cpheader.duckdb.wal.checkpoint")),
        "{stamped:?}"
    );
    // then the commits made while it ran, in its .wal.checkpoint, built as crates/duckdb's
    // tests build it: the .wal's version entry with the next checkpoint count, then the entries
    // DuckDB's shell wrote to cpsrc's log (row 100 updated, row 101 added)
    let head = wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut next = wal[..head].to_vec();
    next[head - 3] += 1;
    let src = gunzip("cpsrc.duckdb.wal.gz");
    next.extend_from_slice(&src[src.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2..]);
    std::fs::write(dir.join("cpheader.duckdb.wal.checkpoint"), next).unwrap();
    eq(&opts, &format!("Table.RowCount({t})"), "101");
    eq(&opts, &format!("{t}{{[i = 100]}}[s]"), "\"concurrent\"");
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
    assert!(items[3].error.is_none(), "{:?}", items[3]);
}

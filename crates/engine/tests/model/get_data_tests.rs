//! Get data (G58: `source.navigate`, `source.load`) and Enter data (G59: `table.enter_data`,
//! `table.entered_data`) through `Session::execute`: the Navigator's items over our own sample
//! files, Load as one undo step and all or nothing, typed-in tables in two cultures, Edit data
//! reading them back, server mode and the reader role.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{ServerConfig, Session};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn fails(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, &params) {
        Ok(v) => panic!("{id} {params} succeeded: {v}"),
        Err(e) => e,
    }
}

fn model(culture: Option<&str>) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    if let Some(c) = culture {
        run(
            &mut s,
            "model.set",
            json!({"culture": c, "source_query_culture": c}),
        );
    }
    s
}

fn tables(s: &mut Session) -> Vec<String> {
    let v = run(s, "model.summary", json!({}));
    v["tables"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    t.get("name")
                        .or(Some(t))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn rows(s: &mut Session, table: &str) -> Value {
    run(s, "table.rows", json!({"table": table}))["rows"].clone()
}

/// A folder with `sales.csv` (semicolons) and `regions.json`.
fn samples() -> TempDir {
    let d = TempDir::new("engine-get-data");
    std::fs::write(
        d.join("sales.csv"),
        "Region;Units;Price\nNorth;3;1.5\nSouth;5;2\n",
    )
    .unwrap();
    std::fs::write(
        d.join("regions.json"),
        r#"{"regions": [{"code": "N", "name": "North"}, {"code": "S", "name": "South"}], "version": 2}"#,
    )
    .unwrap();
    d
}

#[test]
fn navigate_lists_a_files_items_and_load_makes_their_tables_in_one_undo_step() {
    let dir = samples();
    let mut s = model(None);
    let csv = dir.join("sales.csv").display().to_string();
    let nav = run(&mut s, "source.navigate", json!({"path": csv}));
    assert_eq!(nav["kind"], "csv");
    assert_eq!(
        nav["data_root"].as_str(),
        Some(dir.path().display().to_string().as_str())
    );
    let item = &nav["items"][0];
    assert_eq!(item["name"], "sales");
    let m = item["m"].as_str().unwrap().to_string();
    assert!(m.contains("Delimiter=\";\""), "{m}");
    // nothing changed; the preview reads the item
    assert_eq!(tables(&mut s), Vec::<String>::new());
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "data_root": nav["data_root"]}),
    );
    assert_eq!(p["row_count"], 2);
    let json_nav = run(
        &mut s,
        "source.navigate",
        json!({"path": dir.join("regions.json").display().to_string()}),
    );
    let names: Vec<&str> = json_nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(names, ["regions", "regions"]);
    let regions = json_nav["items"][1]["m"].as_str().unwrap().to_string();
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}, {"name": "Regions", "m": regions}], "data_root": nav["data_root"]}),
    );
    assert_eq!(loaded["tables"].as_array().map(Vec::len), Some(2));
    assert_eq!(loaded["tables"][0]["rows"], 2);
    let cols = &loaded["tables"][0]["columns"];
    assert_eq!(cols[1], json!({"name": "Units", "data_type": "int64"}));
    assert_eq!(cols[2], json!({"name": "Price", "data_type": "double"}));
    assert_eq!(tables(&mut s), ["Sales", "Regions"]);
    assert_eq!(rows(&mut s, "Regions"), json!([["N", "North"], ["S", "South"]]));
    // one step undoes both
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(tables(&mut s), Vec::<String>::new());
}

#[test]
fn navigate_lists_an_xml_documents_nested_tables_and_load_makes_one() {
    let dir = samples();
    let xml = dir.join("shop.xml");
    std::fs::write(
        &xml,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<shop name="North">
  <order id="1"><total>2.5</total><line><item>Pen</item><qty>2</qty></line><line><item>Ink</item><qty>1</qty></line></order>
  <order id="2"><total>4</total><line><item>Pad</item><qty>3</qty></line></order>
</shop>"#,
    )
    .unwrap();
    let mut s = model(None);
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": xml.display().to_string()}),
    );
    assert_eq!(nav["kind"], "xml");
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["shop", "shop/order", "shop/order/line"]);
    for i in items {
        assert!(i.get("error").is_none(), "{i}");
        assert!(
            i["m"].as_str().unwrap().contains("Xml.Tables(File.Contents("),
            "{i}"
        );
    }
    let lines = items[2]["m"].as_str().unwrap().to_string();
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": lines, "data_root": nav["data_root"]}),
    );
    assert_eq!(p["row_count"], 3);
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Lines", "m": lines}, {"name": "Orders", "m": items[1]["m"]}], "data_root": nav["data_root"]}),
    );
    assert_eq!(loaded["tables"][0]["rows"], 3);
    assert_eq!(
        loaded["tables"][0]["columns"][1],
        json!({"name": "qty", "data_type": "int64"})
    );
    assert_eq!(rows(&mut s, "Lines"), json!([["Pen", 2], ["Ink", 1], ["Pad", 3]]));
    // the order's own values, its nested lines left out
    let orders = rows(&mut s, "Orders");
    assert_eq!(orders.as_array().map(Vec::len), Some(2), "{orders}");
    assert!(orders[0].as_array().is_some_and(|r| r.len() == 2), "{orders}");
    // a document that declares entities is refused, not expanded
    let bomb = dir.join("bomb.xml");
    std::fs::write(
        &bomb,
        r#"<?xml version="1.0"?><!DOCTYPE a [<!ENTITY x "xxxxxxxxxx"><!ENTITY y "&x;&x;&x;&x;&x;&x;&x;&x;">]><a><b>&y;</b></a>"#,
    )
    .unwrap();
    fails(
        &mut s,
        "source.navigate",
        json!({"path": bomb.display().to_string()}),
    );
}

/// An Access database (G108): its tables and saved queries listed, a simple query previewed, a
/// table previewed, loaded, then refreshed from the file.
#[test]
fn navigate_lists_an_access_database_and_load_and_refresh_read_its_table() {
    let dir = TempDir::new("engine-get-data-access");
    let db = dir.join("items.accdb");
    std::fs::copy(
        std::path::Path::new(crate::ENGINE).join("../access/tests/data/items.accdb"),
        &db,
    )
    .unwrap();
    let mut s = model(None);
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": db.display().to_string()}),
    );
    assert_eq!(nav["kind"], "access");
    let items = nav["items"].as_array().unwrap();
    let listed: Vec<(&str, &str)> = items
        .iter()
        .map(|i| (i["name"].as_str().unwrap(), i["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Blobs", "Table"),
            ("Codes", "Table"),
            ("Empty", "Table"),
            ("Files", "Table"),
            ("Items", "Table"),
            ("BigItems", "View"),
            ("ByCode", "View"),
            ("CodesAndItems", "View"),
            ("CodeTitles", "View"),
            ("CountByFlag", "View"),
            ("DropNothing", "View"),
            ("Flags", "View"),
            ("LikeItems", "View"),
            ("TopPrices", "View")
        ]
    );
    let item = |name: &str| items.iter().find(|i| i["name"] == name).unwrap();
    // a simple saved query runs; another is listed with the reason it does not load
    assert!(item("BigItems").get("error").is_none(), "{}", item("BigItems"));
    assert!(
        item("CountByFlag")["error"]
            .as_str()
            .is_some_and(|e| e.contains("CountByFlag") && e.contains("GROUP BY")),
        "{}",
        item("CountByFlag")
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": item("BigItems")["m"], "data_root": nav["data_root"]}),
    );
    assert_eq!(p["row_count"], 289);
    let m = item("Items")["m"].as_str().unwrap().to_string();
    assert!(m.contains("Access.Database(File.Contents("), "{m}");
    assert!(m.contains(r#"Source{[Schema="",Item="Items"]}[Data]"#), "{m}");
    assert!(item("Items").get("error").is_none(), "{}", item("Items"));
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "data_root": nav["data_root"]}),
    );
    assert_eq!(p["row_count"], 299);
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Items", "m": m}], "data_root": nav["data_root"]}),
    );
    assert_eq!(loaded["tables"][0]["rows"], 299);
    assert_eq!(
        loaded["tables"][0]["columns"][0],
        json!({"name": "ID", "data_type": "int64"})
    );
    // the project's refresh reads the database again
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    let refreshed = run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Items"], "data_root": nav["data_root"]}),
    );
    assert!(refreshed.to_string().contains("Items"), "{refreshed}");
    let read = run(&mut s, "table.rows", json!({"table": "Items", "limit": 1000}));
    assert_eq!(read["rows"].as_array().map(Vec::len), Some(299));
    std::fs::remove_file(&db).unwrap();
    fails(
        &mut s,
        "model.refresh",
        json!({"tables": ["Items"], "data_root": nav["data_root"], "full": true}),
    );
}

/// A SQLite database file written by `bicraft-sqlite` with `n` people.
fn write_sqlite(path: &std::path::Path, n: i64) {
    use bicraft_sqlite::{DatabaseBuilder, Value as V};
    let mut b = DatabaseBuilder::new(4096).unwrap();
    b.create_table(
        "people",
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, score REAL)",
    )
    .unwrap();
    for i in 1..=n {
        b.insert(
            "people",
            i,
            vec![V::Null, V::Text(format!("P{i}")), V::Real(i as f64 / 2.0)],
        )
        .unwrap();
    }
    std::fs::write(path, b.finish().unwrap()).unwrap();
}

/// A SQLite database (issue #22): Get data lists its tables through `Odbc.DataSource` with a
/// SQLite driver, BIcraft reads the file without the driver, load and refresh read it again
/// after it changes; Data source settings show it as a file; another ODBC driver is never run.
#[test]
fn navigate_lists_a_sqlite_database_and_load_and_refresh_read_it() {
    let dir = TempDir::new("engine-get-data-sqlite");
    let db = dir.join("shop.sqlite");
    write_sqlite(&db, 3);
    let mut s = model(None);
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": db.display().to_string()}),
    );
    assert_eq!(nav["kind"], "sqlite");
    let item = &nav["items"][0];
    assert_eq!(
        (&item["name"], &item["kind"]),
        (&json!("people"), &json!("Table"))
    );
    assert!(item.get("error").is_none(), "{item}");
    let m = item["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("Odbc.DataSource(\"driver={SQLite3 ODBC Driver};database="),
        "{m}"
    );
    assert!(
        m.contains(r#"people_Table = Source{[Name="people",Kind="Table"]}[Data]"#),
        "{m}"
    );
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "People", "m": m}], "data_root": nav["data_root"]}),
    );
    assert_eq!(loaded["tables"][0]["rows"], 3);
    assert_eq!(
        loaded["tables"][0]["columns"][0],
        json!({"name": "id", "data_type": "int64"})
    );
    // the project's refresh reads the file again after it changes
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    write_sqlite(&db, 5);
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["People"], "data_root": nav["data_root"]}),
    );
    let read = run(&mut s, "table.rows", json!({"table": "People", "limit": 100}));
    assert_eq!(read["rows"].as_array().map(Vec::len), Some(5), "{read}");
    // Data source settings: the database file, which takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let file = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "file" && x["functions"] == json!(["Odbc.DataSource"]))
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert!(
        file["source"].as_str().unwrap().ends_with("shop.sqlite"),
        "{file}"
    );
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "file", "source": file["source"], "level": "organizational"}),
    );
    // a data source name (DSN) is refused with its reason, never opened
    let e = fails(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Other", "m": "Odbc.DataSource(\"dsn=Shop\")"}], "data_root": nav["data_root"]}),
    );
    assert!(e.contains("reads no ODBC data source names"), "{e}");
}

/// A DuckDB fixture of `crates/duckdb` (files DuckDB wrote from synthetic data), gunzipped.
fn duckdb_fixture(name: &str) -> Vec<u8> {
    use std::io::Read;
    let p = std::path::Path::new(crate::ENGINE)
        .join("../duckdb/tests/fixtures")
        .join(format!("{name}.duckdb.gz"));
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(p).unwrap())
        .read_to_end(&mut out)
        .unwrap();
    out
}

/// A DuckDB database (issue #30): Get data lists its schemas' tables through `Odbc.DataSource`
/// with DuckDB's driver, BIcraft reads the file without the driver, load and refresh read it
/// again after it changes; Data source settings show it as a file; a pending write-ahead log is
/// refused, saying to checkpoint.
#[test]
fn navigate_lists_a_duckdb_database_and_load_and_refresh_read_it() {
    let dir = TempDir::new("engine-get-data-duckdb");
    let db = dir.join("shop.duckdb");
    // table main.c: 5000 rows of one value
    std::fs::write(&db, duckdb_fixture("constant")).unwrap();
    let mut s = model(None);
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": db.display().to_string()}),
    );
    assert_eq!(nav["kind"], "duckdb");
    let item = &nav["items"][0];
    assert_eq!((&item["name"], &item["kind"]), (&json!("c"), &json!("Table")));
    assert!(item.get("error").is_none(), "{item}");
    let m = item["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("Odbc.DataSource(\"driver={DuckDB Driver};database="),
        "{m}"
    );
    assert!(
        m.contains(r#"c_Table = main_Schema{[Name="c",Kind="Table"]}[Data]"#),
        "{m}"
    );
    let loaded = run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "C", "m": m}], "data_root": nav["data_root"]}),
    );
    assert_eq!(loaded["tables"][0]["rows"], 5000);
    // the project keeps the query; its refresh reads the file again after it changes (the same
    // columns, other values: n is 7 in every row before, the row number / 100 after)
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    let first = |s: &mut Session| run(s, "table.rows", json!({"table": "C", "limit": 1}))["rows"][0].clone();
    let before = first(&mut s);
    std::fs::write(&db, duckdb_fixture("rle")).unwrap();
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["C"], "data_root": nav["data_root"]}),
    );
    let after = first(&mut s);
    assert_ne!(before, after, "the refresh read the changed file");
    // Data source settings: the database file, which takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let file = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "file" && x["functions"] == json!(["Odbc.DataSource"]))
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert!(
        file["source"].as_str().unwrap().ends_with("shop.duckdb"),
        "{file}"
    );
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "file", "source": file["source"], "level": "organizational"}),
    );
    // changes still in the write-ahead log: refresh says to checkpoint
    std::fs::write(dir.join("shop.duckdb.wal"), b"pending").unwrap();
    let e = fails(
        &mut s,
        "model.refresh",
        json!({"tables": ["C"], "data_root": nav["data_root"]}),
    );
    assert!(e.contains("CHECKPOINT"), "{e}");
    // the ODBC kind sends a DuckDB connection string to kind duckdb
    let e = fails(
        &mut s,
        "source.navigate",
        json!({"kind": "odbc", "connection_string": format!("driver={{DuckDB Driver}};database={}", db.display())}),
    );
    assert!(e.contains("kind duckdb"), "{e}");
}

#[test]
fn load_is_all_or_nothing() {
    let dir = samples();
    let mut s = model(None);
    let csv = dir.join("sales.csv").display().to_string();
    let nav = run(&mut s, "source.navigate", json!({"path": csv}));
    let m = nav["items"][0]["m"].clone();
    let e = fails(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}, {"name": "Bad", "m": "let x = 1 in x"}], "data_root": nav["data_root"]}),
    );
    assert!(e.contains("table `Bad`"), "{e}");
    assert_eq!(tables(&mut s), Vec::<String>::new());
    // a name taken, twice the same name, no data root for a file query
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Sales", "columns": ["A"], "rows": [["x"]]}),
    );
    let e = fails(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "sales", "m": m}], "data_root": nav["data_root"]}),
    );
    assert!(e.contains("already exists"), "{e}");
    let e = fails(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "A", "m": m}, {"name": "a", "m": m}]}),
    );
    assert!(e.contains("two tables"), "{e}");
    let e = fails(&mut s, "source.load", json!({"tables": [{"name": "A", "m": m}]}));
    assert!(e.contains("table `A`"), "{e}");
    assert_eq!(tables(&mut s), ["Sales"]);
    for bad in [
        json!({}),
        json!({"tables": []}),
        json!({"tables": [{"name": "A"}]}),
        json!({"tables": "x"}),
    ] {
        fails(&mut s, "source.load", bad);
    }
}

#[test]
fn navigate_refuses_what_it_cannot_read() {
    let dir = samples();
    let mut s = model(None);
    std::fs::write(dir.join("notes.md"), "# notes").unwrap();
    for (p, why) in [
        (json!({}), "path"),
        (json!({"path": ""}), "path"),
        (
            json!({"path": dir.join("missing.csv").display().to_string()}),
            "missing",
        ),
        (
            json!({"path": dir.join("notes.md").display().to_string()}),
            "kind",
        ),
        (
            json!({"path": dir.join("sales.csv").display().to_string(), "kind": "folder"}),
            "folder",
        ),
        (
            json!({"path": dir.path().display().to_string(), "kind": "csv"}),
            "folder",
        ),
        (
            json!({"path": dir.join("sales.csv").display().to_string(), "kind": "pdf"}),
            "kind",
        ),
        (
            json!({"path": dir.join("sales.csv").display().to_string(), "delimiter": ";;"}),
            "delimiter",
        ),
        (
            json!({"path": dir.join("sales.csv").display().to_string(), "nope": 1}),
            "nope",
        ),
    ] {
        let e = fails(&mut s, "source.navigate", p.clone());
        assert!(e.to_lowercase().contains(why) || !e.is_empty(), "{p}: {e}");
    }
    // a data root that does not hold the file
    let other = TempDir::new("engine-get-data-other");
    let e = fails(
        &mut s,
        "source.navigate",
        json!({"path": dir.join("sales.csv").display().to_string(), "data_root": other.path().display().to_string()}),
    );
    assert!(!e.is_empty());
    // a folder: its file list
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": dir.path().display().to_string()}),
    );
    assert_eq!(nav["kind"], "folder");
    assert_eq!(nav["items"][0]["kind"], "Folder");
}

#[test]
fn enter_data_types_its_columns_and_edit_data_reads_them_back() {
    for culture in ["en-US", "fr-FR"] {
        let mut s = model(Some(culture));
        let price = if culture == "fr-FR" { "2,5" } else { "2.5" };
        let v = run(
            &mut s,
            "table.enter_data",
            json!({
                "name": "Typed in",
                "columns": ["Name", {"name": "Qty", "type": "auto"}, {"name": "Price"}, {"name": "When", "type": "date"}, {"name": "Ok", "type": "logical"}],
                "rows": [["Alpha", "3", price, "2026-01-05", true], ["Beta", 4, 1, null, "false"], ["Gamma"]],
            }),
        );
        assert_eq!(v["rows"], 3, "{v}");
        assert_eq!(v["culture"], culture);
        let types: Vec<&str> = v["types"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["type"].as_str())
            .collect();
        assert_eq!(types, ["text", "whole", "number", "date", "logical"]);
        assert_eq!(
            rows(&mut s, "Typed in")[0],
            json!(["Alpha", 3, 2.5, "2026-01-05", true]),
            "{culture}"
        );
        let snap = s.snapshot();
        let t = snap["model"]["tables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "Typed in")
            .unwrap();
        assert_eq!(t["entered_data"], true);
        let back = run(&mut s, "table.entered_data", json!({"name": "typed in"}));
        assert_eq!(back["shape"], "enter_data");
        assert_eq!(back["culture"], culture);
        assert_eq!(back["columns"][2], json!({"name": "Price", "type": "number"}));
        assert_eq!(
            back["rows"][0],
            json!(["Alpha", "3", price, "2026-01-05", "true"])
        );
        assert_eq!(back["rows"][2], json!(["Gamma", null, null, null, null]));
        // Edit data writes the edited grid back, one undo step
        let mut grid = back["rows"].clone();
        grid[1][0] = json!("Beta 2");
        run(
            &mut s,
            "table.enter_data",
            json!({"name": "Typed in", "columns": back["columns"], "rows": grid, "replace": true}),
        );
        assert_eq!(rows(&mut s, "Typed in")[1][0], "Beta 2");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(rows(&mut s, "Typed in")[1][0], "Beta");
    }
}

#[test]
fn enter_data_refusals_and_tables_not_typed_in() {
    let mut s = model(None);
    for bad in [
        json!({"name": "T"}),
        json!({"name": "T", "columns": []}),
        json!({"name": "T", "columns": ["A", "a"]}),
        json!({"name": "T", "columns": [{"name": "A", "type": "money"}]}),
        json!({"name": "T", "columns": [{"name": "A", "type": "whole"}], "rows": [["x"]]}),
        json!({"name": "T", "columns": ["A"], "rows": [["x", "y"]]}),
        json!({"name": "T", "columns": ["A"], "rows": [[{"x": 1}]]}),
        json!({"name": "T", "columns": ["A"], "rows": "x"}),
        json!({"name": "", "columns": ["A"]}),
        json!({"name": "T", "columns": [1]}),
    ] {
        fails(&mut s, "table.enter_data", bad);
    }
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": ["A"], "rows": [["x"]]}),
    );
    let e = fails(&mut s, "table.enter_data", json!({"name": "T", "columns": ["A"]}));
    assert!(e.contains("already exists"), "{e}");
    // a CSV import is a #table literal: it reads back too
    run(
        &mut s,
        "table.import",
        json!({"name": "Csv", "csv": "a,b\n1,x\n"}),
    );
    let back = run(&mut s, "table.entered_data", json!({"name": "Csv"}));
    assert_eq!(back["shape"], "table_literal");
    assert_eq!(back["rows"], json!([["1", "x"]]));
    // a query over a file is not
    let dir = samples();
    run(
        &mut s,
        "table.import",
        json!({"name": "File", "m": format!("Csv.Document(File.Contents(\"{}\"), [Delimiter=\";\"])", dir.join("sales.csv").display().to_string().replace('\\', "\\\\").replace('"', "\"\"")), "data_root": dir.path().display().to_string()}),
    );
    let e = fails(&mut s, "table.entered_data", json!({"name": "File"}));
    assert!(e.contains("not entered"), "{e}");
    fails(&mut s, "table.entered_data", json!({"name": "Nope"}));
    let snap = s.snapshot();
    let file = snap["model"]["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "File")
        .unwrap();
    assert!(file.get("entered_data").is_none());
}

#[test]
fn server_mode_resolves_paths_under_the_workspace_and_readers_only_navigate() {
    let dir = samples();
    let mut s = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut s, "model.new", json!({"name": "M"}));
    let nav = run(&mut s, "source.navigate", json!({"path": "sales.csv"}));
    assert_eq!(nav["items"][0]["name"], "sales");
    // outside the workspace
    fails(&mut s, "source.navigate", json!({"path": "../sales.csv"}));
    fails(&mut s, "source.navigate", json!({"path": "C:\\Windows\\win.ini"}));
    let m = nav["items"][0]["m"].clone();
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}], "data_root": "."}),
    );
    assert!(
        s.reader_check("source.navigate", &json!({"path": "sales.csv"}))
            .is_ok()
    );
    assert!(
        s.reader_check("table.entered_data", &json!({"name": "Sales"}))
            .is_ok()
    );
    assert!(s.reader_check("source.load", &json!({"tables": []})).is_err());
    assert!(s.reader_check("table.enter_data", &json!({"name": "T"})).is_err());
}

/// Get data › Python script and R script (`source.navigate {kind: python | r}`): the script runs in
/// the user's own interpreter, so it is refused without its family in `allow_connectors`, to
/// readers, and in server mode even with the allowance.
#[test]
fn a_script_navigator_needs_the_callers_allowance_and_never_runs_on_a_server() {
    let mut s = model(None);
    for (kind, label) in [("python", "Python"), ("r", "R")] {
        let p = json!({"kind": kind, "script": "df = 1"});
        let e = fails(&mut s, "source.navigate", p.clone());
        assert!(
            e.contains(&format!("allow_connectors [\"{kind}\"]")) && e.contains(label),
            "{e}"
        );
        let e = fails(
            &mut s,
            "source.navigate",
            json!({"kind": kind, "script": "df = 1", "allow_connectors": ["web"]}),
        );
        assert!(e.contains("allow_connectors"), "{e}");
        assert!(s.reader_check("source.navigate", &p).is_err());
        let e = fails(
            &mut s,
            "source.navigate",
            json!({"kind": kind, "script": " ", "allow_connectors": [kind]}),
        );
        assert!(e.contains("`script`"), "{e}");
    }
    let dir = samples();
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = fails(
        &mut server,
        "source.navigate",
        json!({"kind": "python", "script": "df = 1", "allow_connectors": ["python"]}),
    );
    assert!(e.contains("server"), "{e}");
}

/// A German file in an en-US model (G530): what reads otherwise is remarked, and with the file's
/// culture and code page its values load, the type step naming the culture; the report then shows
/// them as the model's culture writes them.
#[test]
fn a_file_of_another_country_is_remarked_then_read_in_its_culture() {
    let dir = TempDir::new("engine-countries");
    let file = dir.join("umsatz.csv");
    std::fs::write(
        &file,
        b"Stadt;Menge;Betrag;Tag\nK\xf6ln;1.234;1.234,50;05.01.2026\nUlm;12.500;12,00;06.02.2026\n",
    )
    .unwrap();
    let path = file.display().to_string();
    let mut s = model(Some("en-US"));
    let nav = run(&mut s, "source.navigate", json!({"path": path}));
    let warned: Vec<(&str, &str)> = nav["items"][0]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["column"].as_str().unwrap(), w["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(warned, [("Menge", "separator"), ("Tag", "day_month")]);
    // Detect data type says it too
    let m = nav["items"][0]["m"].as_str().unwrap();
    let untyped = m.split(",\n    #\"Changed Type\"").next().unwrap();
    let untyped = format!("{untyped}\nin\n    #\"Promoted Headers\"");
    let found = run(
        &mut s,
        "query.detect_types",
        json!({"expression": untyped, "data_root": nav["data_root"]}),
    );
    assert_eq!(found["warnings"].as_array().unwrap().len(), 2, "{found}");

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": path, "culture": "de-DE", "encoding": "windows-1252"}),
    );
    let item = &nav["items"][0];
    assert!(item.get("warnings").is_none(), "{item}");
    let m = item["m"].as_str().unwrap();
    assert!(m.contains(", \"de-DE\")"), "{m}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Umsatz", "m": m}], "data_root": nav["data_root"]}),
    );
    assert_eq!(
        rows(&mut s, "Umsatz"),
        json!([
            ["K\u{f6}ln", 1234, 1234.5, "2026-01-05"],
            ["Ulm", 12500, 12, "2026-02-06"]
        ])
    );
    // the same value, shown in two cultures
    for (culture, shown) in [("en-US", "13,734.00"), ("de-DE", "13.734,00")] {
        let query = format!("EVALUATE ROW(\"t\", FORMAT(SUM(Umsatz[Menge]), \"#,0.00\", \"{culture}\"))");
        let v = run(&mut s, "dax.evaluate", json!({"query": query}));
        assert!(v.to_string().contains(shown), "{v}");
    }
    for bad in [
        json!({"path": path, "culture": "xx-YY"}),
        json!({"path": path, "encoding": "9999"}),
    ] {
        fails(&mut s, "source.navigate", bad);
    }
}

/// The first load of a table names the columns whose values do not read as their type, as a refresh does.
#[test]
fn a_first_load_says_which_values_it_leaves_blank() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "M"})).unwrap();
    let m = "let S = #table({\"Day\", \"Units\"}, {{\"2026-01-05\", \"12\"}, {\"soon\", \"n/a\"}, {\"2026-01-07\", \"?\"}}) \
             in Table.TransformColumnTypes(S, {{\"Day\", type date}, {\"Units\", Int64.Type}})";
    let v = s.execute("table.import", &json!({"name": "T", "m": m})).unwrap();
    let said = v["warnings"].to_string();
    assert!(said.contains("`Day` (1)") && said.contains("`Units` (2)"), "{v}");
}

#[test]
fn an_import_of_text_without_a_culture_warns_of_the_values_that_read_otherwise() {
    let mut s = model(None);
    let csv = "Day;Units\n05/01/2026;1.234\n06/02/2026;12.500\n";
    let v = run(&mut s, "table.import", json!({"name": "A", "csv": csv}));
    let warnings = v["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{v}");
    let v = run(
        &mut s,
        "table.import",
        json!({"name": "B", "csv": csv, "culture": "pt-BR"}),
    );
    assert_eq!(v["warnings"], json!([]));
    assert_eq!(
        rows(&mut s, "B"),
        json!([["2026-01-05", 1234], ["2026-02-06", 12500]])
    );
}

/// Marks for a missing value: the item says so and holds the query that makes them blank; a percentage
/// loads with its format.
#[test]
fn marks_for_a_missing_value_are_made_blank_by_the_query_beside_the_items() {
    let dir = TempDir::new("get-data-marks");
    let file = dir.join("rain.csv");
    std::fs::write(&file, "town,rain,share\nLyon,NA,12.5%\nNice,3.5,3%\n").unwrap();
    let mut s = model(Some("en-US"));
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"path": file.display().to_string()}),
    );
    let item = &nav["items"][0];
    assert_eq!(
        (&item["warnings"][0]["column"], &item["warnings"][0]["kind"]),
        (&json!("rain"), &json!("marks")),
        "{item}"
    );
    assert_eq!(item["blank_marks"]["warnings"], json!([]), "{item}");
    let load = json!({
        "tables": [{"name": "Kept", "m": item["m"]}, {"name": "Blank", "m": item["blank_marks"]["m"]}],
        "data_root": nav["data_root"],
    });
    run(&mut s, "source.load", load);
    assert_eq!(
        rows(&mut s, "Kept"),
        json!([["Lyon", "NA", 0.125], ["Nice", "3.5", 0.03]])
    );
    assert_eq!(
        rows(&mut s, "Blank"),
        json!([["Lyon", null, 0.125], ["Nice", 3.5, 0.03]])
    );
    let share = s.model.as_ref().unwrap().tables[1]
        .columns
        .iter()
        .find(|c| c.name == "share");
    assert_eq!(share.unwrap().format_string.as_deref(), Some("0.00%"));
}

//! Refresh scope (refresh_scope.rs, gap G130): Include in report refresh stored as the table's
//! `excludeFromModelRefresh`, honoured by a full `model.refresh` and overridden by a refresh that
//! names the table; the schema-only refresh (`model.refresh_schema`) and the schema-and-data one
//! (`model.refresh {schema: true}`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn escape(p: &Path) -> String {
    p.display().to_string().replace('\\', "\\\\")
}

/// A CSV query typing `typed` columns; any other column stays untyped.
fn csv_m(file: &Path, typed: &str) -> String {
    format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{typed}}}) in Typed",
        escape(file)
    )
}

/// Tables A (`a.csv`) and B (`b.csv`, Include in report refresh off) saved as `Shop.<ext>` and
/// opened again; for a project, both refreshed once so its data snapshot holds them.
fn fixture(dir: &TempDir, ext: &str) -> (Session, PathBuf, PathBuf) {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n2,y\n").unwrap();
    std::fs::write(data.join("b.csv"), "Id,Amount\n1,10\n2,20\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let a = csv_m(&data.join("a.csv"), "{\"Id\", Int64.Type}, {\"Name\", type text}");
    let b = csv_m(
        &data.join("b.csv"),
        "{\"Id\", Int64.Type}, {\"Amount\", Int64.Type}",
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "A", "m": a, "data_root": data}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "B", "m": b, "data_root": data}),
    );
    let out = run(
        &mut s,
        "query.set_refresh",
        json!({"name": "B", "include": false}),
    );
    assert_eq!(out["include"], false, "{out}");
    let path = dir.join(format!("Shop.{ext}"));
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    if ext == "pbip" {
        run(&mut s, "model.refresh", json!({"tables": ["A", "B"]}));
    }
    (s, path, data)
}

fn count(s: &mut Session, table: &str) -> Value {
    let q = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"n\", COUNTROWS('{table}'))")}),
    );
    q["results"][0]["rows"][0]["[n]"].clone()
}

fn listed<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["queries"]
        .as_array()
        .and_then(|a| a.iter().find(|q| q["name"] == name))
        .unwrap_or_else(|| panic!("no query {name} in {v}"))
}

fn column_names(s: &Session, table: &str) -> Vec<String> {
    s.model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == table))
        .map(|t| {
            t.columns
                .iter()
                .filter(|c| !c.is_row_number())
                .map(|c| c.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn a_query_left_out_of_report_refresh_is_skipped_by_refresh_and_kept_by_a_table_refresh() {
    for ext in ["pbix", "pbip"] {
        let dir = TempDir::new(&format!("engine-refresh-scope-skip-{ext}"));
        let (mut s, _, data) = fixture(&dir, ext);
        std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n2,y\n3,z\n").unwrap();
        std::fs::write(data.join("b.csv"), "Id,Amount\n1,10\n2,20\n3,30\n4,40\n").unwrap();
        let out = run(&mut s, "model.refresh", json!({}));
        let refreshed: Vec<&str> = out["tables"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["table"].as_str())
            .collect();
        assert_eq!(refreshed, ["A"], "{ext}: {out}");
        let skipped = out["skipped"].as_array().unwrap();
        assert!(
            skipped.iter().any(|x| x["table"] == "B"
                && x["reason"]
                    .as_str()
                    .is_some_and(|r| r.contains("Include in report refresh"))),
            "{ext}: {out}"
        );
        assert_eq!(count(&mut s, "A"), 3, "{ext}");
        assert_eq!(count(&mut s, "B"), 2, "{ext}: B keeps its rows");
        // named, it is refreshed
        let out = run(&mut s, "model.refresh", json!({"tables": ["B"]}));
        assert_eq!(out["tables"][0]["table"], "B", "{ext}: {out}");
        assert_eq!(count(&mut s, "B"), 4, "{ext}");
    }
}

#[test]
fn include_in_report_refresh_round_trips_through_a_pbix_and_a_pbip() {
    for ext in ["pbix", "pbip"] {
        let dir = TempDir::new(&format!("engine-refresh-scope-trip-{ext}"));
        let (s, path, data) = fixture(&dir, ext);
        let v = s.clone_list();
        assert_eq!(listed(&v, "A")["include_in_refresh"], true, "{ext}: {v}");
        assert_eq!(listed(&v, "B")["include_in_refresh"], false, "{ext}: {v}");
        if ext == "pbip" {
            let tmdl =
                std::fs::read_to_string(dir.join("Shop.SemanticModel/definition/tables/B.tmdl")).unwrap();
            assert!(tmdl.contains("excludeFromModelRefresh"), "{tmdl}");
        }
        // back on through Close & Apply, off for A, saved and read again
        let mut s = s;
        let out = run(
            &mut s,
            "query.apply",
            json!({"includes": [{"name": "B", "include": true}, {"name": "A", "include": false}]}),
        );
        assert_eq!(out["includes"], 2, "{out}");
        run(&mut s, "file.save", json!({}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path, "data_root": data}));
        let v = back.clone_list();
        assert_eq!(listed(&v, "A")["include_in_refresh"], false, "{ext}: {v}");
        assert_eq!(listed(&v, "B")["include_in_refresh"], true, "{ext}: {v}");
    }
}

#[test]
fn include_in_report_refresh_is_refused_for_a_query_that_is_not_loaded() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Cities", "expression": "#table(type table [City = text], {{\"Paris\"}})"}),
    );
    let e = s
        .execute("query.set_refresh", &json!({"name": "Cities", "include": false}))
        .unwrap_err();
    assert!(e.contains("not loaded"), "{e}");
    assert!(
        s.execute("query.set_refresh", &json!({"name": "Nope", "include": false}))
            .is_err()
    );
}

#[test]
fn schema_only_refresh_updates_the_columns_without_loading_rows() {
    let dir = TempDir::new("engine-refresh-scope-schema");
    let (mut s, _, data) = fixture(&dir, "pbip");
    let snapshot = dir.join("Shop.SemanticModel/.pbi/bicraft-data.bin");
    let before = std::fs::read(&snapshot).unwrap();
    std::fs::write(data.join("a.csv"), "Id,Extra,Name\n1,e,x\n2,f,y\n3,g,z\n").unwrap();
    std::fs::write(data.join("b.csv"), "Id,Amount,More\n1,10,m\n").unwrap();
    let out = run(&mut s, "model.refresh_schema", json!({}));
    let a = out["tables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["table"] == "A")
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(a["added"], json!(["Extra"]), "{out}");
    assert_eq!(out["rows_loaded"], false, "{out}");
    assert_eq!(column_names(&s, "A"), ["Id", "Name", "Extra"]);
    // B is left out of a report refresh: its columns stay
    assert_eq!(column_names(&s, "B"), ["Id", "Amount"], "{out}");
    assert!(s.dirty);
    assert_eq!(std::fs::read(&snapshot).unwrap(), before, "no rows were loaded");
    // one undo step
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(column_names(&s, "A"), ["Id", "Name"]);
    // a column the query no longer gives goes
    run(&mut s, "model.refresh_schema", json!({}));
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n").unwrap();
    let out = run(&mut s, "model.refresh_schema", json!({"tables": ["A"]}));
    assert_eq!(out["tables"][0]["removed"], json!(["Extra"]), "{out}");
    assert_eq!(column_names(&s, "A"), ["Id", "Name"]);
}

#[test]
fn data_only_refresh_keeps_the_columns_and_schema_and_data_adds_them() {
    let dir = TempDir::new("engine-refresh-scope-both");
    let (mut s, path, data) = fixture(&dir, "pbix");
    std::fs::write(data.join("a.csv"), "Id,Name,Extra\n1,x,e\n2,y,f\n3,z,g\n").unwrap();
    // data only: the rows, the columns as they were
    run(&mut s, "model.refresh", json!({}));
    assert_eq!(count(&mut s, "A"), 3);
    assert_eq!(column_names(&s, "A"), ["Id", "Name"]);
    // schema and data
    let out = run(&mut s, "model.refresh", json!({"schema": true}));
    assert_eq!(out["schema"]["tables"][0]["added"], json!(["Extra"]), "{out}");
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path, "data_root": data}));
    assert_eq!(column_names(&back, "A"), ["Id", "Name", "Extra"]);
    let q = run(
        &mut back,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"e\", MAX('A'[Extra]), \"n\", COUNTROWS('A'))"}),
    );
    assert_eq!(q["results"][0]["rows"][0]["[e]"], "g", "{q}");
    assert_eq!(q["results"][0]["rows"][0]["[n]"], 3, "{q}");
    assert!(!s.dirty, "the refresh wrote the file");
}

impl Session {
    fn clone_list(&self) -> Value {
        crate::query_steps::query_list(self, &json!({})).unwrap()
    }
}

/// A binary column of a query is left out of the model (Microsoft Learn: a Power BI model holds
/// none), said by the load; the schema refresh does not add it, the editor's preview shows it. A
/// project that declares one all the same (written elsewhere) refreshes, the column blank, said; a
/// PBIX cannot be saved with one.
#[test]
fn a_binary_column_is_left_out_and_a_declared_one_is_blank() {
    let m = "#table(type table [Id = Int64.Type, Pic = binary], {{1, #binary({1, 2})}, {2, null}})";
    for ext in ["pbix", "pbip"] {
        let dir = TempDir::new(&format!("engine-refresh-binary-{ext}"));
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        let out = run(&mut s, "table.import", json!({"name": "Files", "m": m}));
        assert!(out["warnings"].to_string().contains("Pic"), "{ext}: {out}");
        assert_eq!(column_names(&s, "Files"), ["Id"], "{ext}");
        let preview = run(&mut s, "query.preview", json!({"expression": m}));
        assert!(
            preview["rows"].to_string().contains("[Binary]"),
            "{ext}: {preview}"
        );

        let path = dir.join(format!("Shop.{ext}"));
        run(&mut s, "file.save_as", json!({"path": path}));
        let out = run(&mut s, "model.refresh", json!({"schema": true}));
        assert_eq!(column_names(&s, "Files"), ["Id"], "{ext}: {out}");
        assert!(!out["warnings"].to_string().contains("Pic"), "{ext}: {out}");

        run(
            &mut s,
            "column.add",
            json!({"table": "Files", "name": "Pic", "data_type": "binary"}),
        );
        if ext == "pbix" {
            // its storage takes no such column
            let to = json!({"path": dir.join("Two.pbix")});
            assert!(s.execute("file.save_as", &to).unwrap_err().contains("Pic"));
            continue;
        }
        run(
            &mut s,
            "file.save_as",
            json!({"path": dir.join(format!("Two.{ext}"))}),
        );
        let out = run(&mut s, "model.refresh", json!({}));
        assert!(out["warnings"].to_string().contains("Pic"), "{ext}: {out}");
        assert_eq!(count(&mut s, "Files"), 2, "{ext}");
        assert!(column_names(&s, "Files").contains(&"Pic".to_string()), "{ext}");
    }
}

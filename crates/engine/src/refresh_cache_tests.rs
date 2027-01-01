//! The cache between refreshes (refresh_cache.rs, gap G126): a project's second refresh reuses
//! the rows of a query whose definition, options and files did not change, and runs it again
//! when its file, its M, a parameter it reads or `full` says otherwise; a query reading the clock
//! always runs.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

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

/// Table `A` reads `a.csv` and keeps the rows above the parameter `MinId`; table `Clock` reads the
/// local clock. Saved as a project, opened again and refreshed once.
fn fixture(dir: &TempDir) -> (Session, PathBuf) {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n2,y\n3,z\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "MinId", "expression": "0 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]"}),
    );
    let a = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}}}), \
         Kept = Table.SelectRows(Typed, each [Id] > MinId) in Kept",
        escape(&data.join("a.csv"))
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "A", "m": a, "data_root": data}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Clock", "m": "let Source = #table(type table [At = datetime], {{DateTime.LocalNow()}}) in Source"}),
    );
    let path = dir.join("Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    let first = run(&mut s, "model.refresh", json!({}));
    assert_eq!(first["reused"], json!([]), "{first}");
    (s, data)
}

fn reused(out: &Value) -> Vec<String> {
    out["reused"]
        .as_array()
        .unwrap_or_else(|| panic!("no `reused` in {out}"))
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn count(s: &mut Session, table: &str) -> Value {
    let q = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"n\", COUNTROWS('{table}'))")}),
    );
    q["results"][0]["rows"][0]["[n]"].clone()
}

#[test]
fn a_second_refresh_with_nothing_changed_reuses_the_query_and_the_clock_query_runs() {
    let dir = TempDir::new("refresh-cache-same");
    let (mut s, _) = fixture(&dir);
    let out = run(&mut s, "model.refresh", json!({}));
    // the clock is no stamp: that query always runs
    assert_eq!(reused(&out), ["A"], "{out}");
    let row = |name: &str| {
        out["tables"]
            .as_array()
            .and_then(|a| a.iter().find(|t| t["table"] == name))
            .cloned()
            .unwrap_or_else(|| panic!("no {name} in {out}"))
    };
    assert_eq!(row("A")["reused"], true);
    assert_eq!(row("Clock")["reused"], false);
    assert_eq!(count(&mut s, "A"), json!(3));
    // and again: the entry travels with the snapshot it describes
    let again = run(&mut s, "model.refresh", json!({}));
    assert_eq!(reused(&again), ["A"], "{again}");
}

#[test]
fn a_touched_file_an_edited_query_a_new_parameter_or_full_runs_it_again() {
    let dir = TempDir::new("refresh-cache-changed");
    let (mut s, data) = fixture(&dir);
    let file = data.join("a.csv");

    // the same bytes, a newer modification time
    let f = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    drop(f);
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(reused(&out), Vec::<String>::new(), "touched: {out}");
    assert_eq!(reused(&run(&mut s, "model.refresh", json!({}))), ["A"]);

    // new rows in the file
    std::fs::write(&file, "Id,Name\n1,x\n2,y\n3,z\n4,w\n").unwrap();
    let out = run(&mut s, "model.refresh", json!({}));
    assert!(reused(&out).is_empty(), "rewritten: {out}");
    assert_eq!(count(&mut s, "A"), json!(4));

    // the parameter the query reads
    run(
        &mut s,
        "expression.set",
        json!({"name": "MinId", "expression": "2 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]"}),
    );
    let out = run(&mut s, "model.refresh", json!({}));
    assert!(reused(&out).is_empty(), "parameter: {out}");
    assert_eq!(count(&mut s, "A"), json!(2));

    // the query's own M
    let m = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .find(|t| t.name == "A")
        .unwrap()
        .partitions[0]
        .expression
        .clone()
        .unwrap()
        .replace("[Id] > MinId", "[Id] >= MinId");
    run(&mut s, "partition.set", json!({"table": "A", "expression": m}));
    let out = run(&mut s, "model.refresh", json!({}));
    assert!(reused(&out).is_empty(), "edited M: {out}");
    assert_eq!(count(&mut s, "A"), json!(3));
    assert_eq!(reused(&run(&mut s, "model.refresh", json!({}))), ["A"]);

    // a full refresh runs every query
    let out = run(&mut s, "model.refresh", json!({"full": true}));
    assert!(reused(&out).is_empty(), "full: {out}");
    assert_eq!(reused(&run(&mut s, "model.refresh", json!({}))), ["A"]);
}

#[test]
fn a_missing_source_or_a_refresh_of_other_tables_never_reuses_stale_rows() {
    let dir = TempDir::new("refresh-cache-missing");
    let (mut s, data) = fixture(&dir);
    // a refresh of another table keeps A and what its rows were read from
    run(&mut s, "model.refresh", json!({"tables": ["Clock"]}));
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(reused(&out), ["A"], "{out}");
    assert_eq!(out["written"], true, "the clock query ran: {out}");
    // only A, unchanged: the snapshot already holds it and is not written again
    let snapshot = std::path::PathBuf::from(out["path"].as_str().unwrap());
    let before = std::fs::metadata(&snapshot).unwrap().modified().unwrap();
    let out = run(&mut s, "model.refresh", json!({"tables": ["A"]}));
    assert_eq!(
        (reused(&out), &out["written"]),
        (vec!["A".to_string()], &json!(false)),
        "{out}"
    );
    assert_eq!(std::fs::metadata(&snapshot).unwrap().modified().unwrap(), before);
    assert_eq!(count(&mut s, "A"), json!(3));
    // the file gone: the query runs again (and fails), nothing is reused
    std::fs::remove_file(data.join("a.csv")).unwrap();
    assert!(s.execute("model.refresh", &json!({})).is_err());
}

#[test]
fn a_pbix_keeps_the_storage_of_an_unchanged_query_and_is_not_written_when_nothing_changed() {
    let dir = TempDir::new("refresh-cache-pbix");
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let file = data.join("a.csv");
    std::fs::write(&file, "Id,Name\n1,x\n2,y\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let a = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}}}) in Typed",
        escape(&file)
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "A", "m": a, "data_root": data}),
    );
    let path = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path, "data_root": data}));
    let first = run(&mut s, "model.refresh", json!({}));
    assert_eq!(first["reused"], json!([]), "{first}");
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();
    // (the clock of a refresh is whole seconds)
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(reused(&out), ["A"], "{out}");
    let second = |v: &Value| v["refreshed_at"].as_str().unwrap()[..19].to_string();
    assert_eq!(second(&out), second(&first), "when the rows were read");
    assert_eq!(out["tables"], json!([]), "{out}");
    assert_eq!(out["written"], false, "{out}");
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        written,
        "not written"
    );
    assert_eq!(count(&mut s, "A"), json!(2));
    // new rows: the query runs again
    std::fs::write(&file, "Id,Name\n1,x\n2,y\n3,z\n").unwrap();
    let out = run(&mut s, "model.refresh", json!({}));
    assert!(reused(&out).is_empty(), "{out}");
    assert_eq!(count(&mut s, "A"), json!(3));
    assert_eq!(reused(&run(&mut s, "model.refresh", json!({}))), ["A"]);
    let out = run(&mut s, "model.refresh", json!({"full": true}));
    assert!(reused(&out).is_empty(), "full: {out}");
}

/// A refresh whose caller has gone writes nothing: the project's snapshot and the PBIX keep the
/// last good data (G518).
#[test]
fn a_cancelled_refresh_leaves_the_last_data() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let dir = TempDir::new("refresh-cancelled");
    let (mut s, data) = fixture(&dir);
    let pbix = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    for path in [dir.join("Shop.pbip"), pbix.clone()] {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path, "data_root": data}));
        let stored = if path == pbix {
            pbix.clone()
        } else {
            dir.join("Shop.SemanticModel")
                .join(".pbi")
                .join(crate::refresh::SNAPSHOT_FILE)
        };
        let before = std::fs::read(&stored).unwrap();
        s.set_cancel(Some(Arc::new(AtomicBool::new(true))));
        let e = s
            .execute("model.refresh", &json!({"full": true}))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("nothing was refreshed") && e.contains(crate::CANCELLED),
            "{e}"
        );
        assert!(std::fs::read(&stored).unwrap() == before, "{}", path.display());
        s.set_cancel(None);
        run(&mut s, "model.refresh", json!({"full": true}));
    }
}

/// A column typed as whole numbers from its first rows: the refresh that meets a decimal says which column it
/// rounds, and so does the load of a new table.
#[test]
fn a_load_says_which_columns_lose_their_decimals() {
    let dir = TempDir::new("refresh-cache-decimals");
    let (mut s, data) = fixture(&dir);
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n2.5,y\n3,z\n").unwrap();
    let said = |out: &Value| {
        let all = out["warnings"].as_array().cloned().unwrap_or_default();
        let one = |w: &Value| {
            w.as_str()
                .is_some_and(|w| w.contains("`Id`") && w.contains("2.5"))
        };
        all.iter().filter(|w| one(w)).count()
    };
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(said(&out), 1, "{out}");
    // the rows kept are those that were rounded: said again
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!((said(&out), out["reused"][0].as_str()), (1, Some("A")), "{out}");
    let m = "Table.TransformColumnTypes(#table({\"Id\"}, {{1}, {2.5}}), {{\"Id\", Int64.Type}})";
    let out = run(&mut s, "table.import", json!({"name": "B", "m": m}));
    assert_eq!(said(&out), 1, "{out}");
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n2.0,y\n").unwrap();
    let out = run(&mut s, "model.refresh", json!({"tables": ["A"]}));
    assert!(!out.to_string().contains("rounded"), "{out}");
}

/// A code with zeros in front met after the rows its column was typed from: the load says the column and the code.
#[test]
fn a_load_says_which_codes_lose_their_zeros() {
    let dir = TempDir::new("refresh-cache-zeros");
    let (mut s, data) = fixture(&dir);
    std::fs::write(data.join("a.csv"), "Id,Name\n1,x\n00123,y\n3,0007\n").unwrap();
    let out = run(&mut s, "model.refresh", json!({}));
    let all = out["warnings"].as_array().cloned().unwrap_or_default();
    let told = |w: &&Value| w.as_str().is_some_and(|w| w.contains("`Id` (00123 is one)"));
    assert_eq!(all.iter().filter(told).count(), 1, "{out}");
    assert!(!out.to_string().contains("0007"), "{out}");
}

/// A table without a column has no row, before the save that takes them out of the file as after it.
#[test]
fn a_table_whose_columns_are_removed_has_no_row() {
    let dir = TempDir::new("refresh-cache-no-column");
    let path = dir.join("Shop.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for name in ["A", "B"] {
        let m = "#table(type table [x = text], {{\"p\"}, {\"q\"}})";
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    run(&mut s, "column.remove", json!({"table": "A", "name": "x"}));
    let asked = |s: &mut Session| {
        let rows = |s: &mut Session, q: &str| {
            run(s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"].clone()
        };
        let q = "EVALUATE ROW(\"n\", COUNTROWS('A'), \"m\", COUNTROWS('B'))";
        (rows(s, "EVALUATE 'A'"), rows(s, q))
    };
    let before = asked(&mut s);
    assert_eq!(before, (json!([]), json!([{"[n]": null, "[m]": 2}])));
    run(&mut s, "file.save", json!({}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(asked(&mut s), before);
}

//! What undo gives back once the project has been saved, and what a PBIX shows between an edit and
//! its save: one test per cause the property test of `tests/commands/undo_tests.rs` found.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{HistoryLimits, Session, author};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn undo(s: &mut Session) {
    run(s, "edit.undo", json!({}));
}

fn save(s: &mut Session) {
    run(s, "file.save", json!({}));
}

/// Sales(Key, Amount, Qty) with calculated columns and a measure, Product(Key, Name), the
/// calculated table Keys and a blank report, saved as `file` in `dir` and opened again.
fn shop(dir: &Path, file: &str) -> (Session, PathBuf) {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Key,Amount,Qty\n1,10,3\n2,20,4\n"}),
        ),
        (
            "table.import",
            json!({"name": "Product", "csv": "Key,Name\n1,Bike\n2,Car\n"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Key]", "to": "Product[Key]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Twice", "data_type": "int64", "expression": "Sales[Amount] * 2"}),
        ),
        (
            "table.add",
            json!({"name": "Keys", "partition": {"source_type": "calculated", "expression": "DISTINCT(Sales[Key])"}}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let path = dir.join(file);
    run(&mut s, "file.save_as", json!({"path": path}));
    (open(&path), path)
}

/// The rows of a DAX query, without the column names.
fn rows(s: &mut Session, query: &str) -> Vec<Vec<Value>> {
    let v = run(s, "dax.evaluate", json!({"query": format!("EVALUATE {query}")}));
    assert!(v["error"].is_null(), "{query}: {v}");
    v["results"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| match r {
            Value::Array(cells) => cells.clone(),
            Value::Object(cells) => cells.values().cloned().collect(),
            x => vec![x.clone()],
        })
        .collect()
}

/// The first column of a query's rows.
fn first(s: &mut Session, query: &str) -> Vec<Value> {
    rows(s, query).into_iter().map(|r| r[0].clone()).collect()
}

fn sorted(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by_key(Value::to_string);
    v
}

/// The files of a project folder, or the parts of a PBIX, by name.
fn files(path: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    if path.extension().is_some_and(|e| e == "pbix") {
        let p = bicraft_opc::Package::open(path).unwrap();
        return p.parts.into_iter().map(|p| (p.name, p.data)).collect();
    }
    let mut out = std::collections::BTreeMap::new();
    let mut dirs = vec![path.parent().unwrap().to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else {
                out.insert(p.to_string_lossy().into_owned(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

// ---- the files kept beside the model ----------------------------------------------------------

#[test]
fn a_diagram_and_editor_settings_undone_past_a_save_leave_the_file() {
    for file in ["shop.pbip", "shop.pbix"] {
        let dir = TempDir::new("engine-undo-beside");
        let (mut s, path) = shop(dir.path(), file);
        if file == "shop.pbix" {
            // a package without them, as other tools write it
            let mut p = bicraft_opc::Package::open(&path).unwrap();
            p.parts
                .retain(|x| !["DiagramLayout", "Settings"].contains(&x.name.as_str()));
            std::fs::write(&path, p.to_bytes().unwrap()).unwrap();
            s = open(&path);
        }
        run(
            &mut s,
            "measure.set",
            json!({"name": "Total", "description": "Net"}),
        );
        save(&mut s);
        let mut before = files(&path);
        run(
            &mut s,
            "diagram.add",
            json!({"name": "Second", "tables": ["Sales"]}),
        );
        run(&mut s, "model.set", json!({"relationship_import": true}));
        save(&mut s);
        assert!(files(&path).len() > before.len(), "{file}");
        undo(&mut s);
        undo(&mut s);
        save(&mut s);
        let mut after = files(&path);
        // written at another time
        before.remove("DataModel");
        after.remove("DataModel");
        assert!(after == before, "{file}: {:?}", after.keys());
    }
}

#[test]
fn a_new_project_takes_the_diagram_and_the_editor_settings() {
    let dir = TempDir::new("engine-undo-new-project");
    let (mut s, _) = shop(dir.path(), "shop.pbip");
    run(
        &mut s,
        "diagram.add",
        json!({"name": "Second", "tables": ["Sales"]}),
    );
    run(&mut s, "model.set", json!({"relationship_import": true}));
    let want = s.snapshot()["model"].clone();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("copy"), "name": "Copy"}),
    );
    let got = open(&dir.join("copy").join("Copy.pbip")).snapshot()["model"].clone();
    assert_eq!(got["diagram"], want["diagram"]);
    assert_eq!(got["relationship_import"], true);
}

#[test]
fn a_failed_batch_that_opened_another_file_keeps_what_was_saved() {
    let dir = TempDir::new("engine-undo-failed-batch");
    let (mut s, _) = shop(dir.path(), "shop.pbip");
    run(
        &mut s,
        "diagram.add",
        json!({"name": "Second", "tables": ["Sales"]}),
    );
    save(&mut s);
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let (_, other) = shop(&other, "other.pbip");
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "N", "expression": "1"}),
    );
    s.batch_atomic(&[
        ("file.open".to_string(), json!({"path": other})),
        ("measure.remove".to_string(), json!({"name": "No such measure"})),
    ])
    .unwrap_err();
    undo(&mut s);
    assert!(!s.dirty, "the diagram is the saved one, not the other file's");
}

// ---- what is a step ---------------------------------------------------------------------------

#[test]
fn a_save_that_reads_the_file_back_is_no_undo_step() {
    let dir = TempDir::new("engine-undo-save-step");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    let tables = |s: &Session| -> Vec<String> {
        let m = s.model.as_ref().unwrap();
        m.tables.iter().map(|t| t.name.clone()).collect()
    };
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Sales", "csv": "Key,Amount,Qty\n5,1,1\n"}),
    );
    let before = tables(&s);
    save(&mut s);
    assert_ne!(
        tables(&s),
        before,
        "the file numbers its tables as they are added"
    );
    let steps = run(&mut s, "edit.history", json!({}))["undo"].clone();
    assert_eq!(steps.as_array().unwrap().len(), 1, "{steps}");
    undo(&mut s);
    assert_eq!(first(&mut s, "ROW(\"v\", [Total])"), [json!(30)]);
}

#[test]
fn undo_takes_back_the_confirmation_to_ignore_the_privacy_levels() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let confirmed = |s: &Session| s.snapshot()["model"]["ignore_privacy_levels_confirmed"].clone();
    let before = confirmed(&s);
    run(&mut s, "source.firewall", json!({"ignore_privacy_levels": true}));
    assert_eq!(confirmed(&s), true);
    undo(&mut s);
    assert_eq!(confirmed(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(confirmed(&s), true);
}

#[test]
fn view_as_follows_a_role_whose_new_name_is_undone() {
    let dir = TempDir::new("engine-undo-view-as");
    let (mut s, _) = shop(dir.path(), "shop.pbip");
    run(&mut s, "role.add", json!({"name": "North"}));
    run(&mut s, "role.add", json!({"name": "South"}));
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["South"]}),
    );
    run(&mut s, "role.rename", json!({"name": "South", "new_name": "Sud"}));
    let viewed = |s: &Session| s.interactions.view_as().unwrap().roles.clone();
    assert_eq!(viewed(&s), ["Sud"]);
    undo(&mut s);
    assert_eq!(viewed(&s), ["South"]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(viewed(&s), ["Sud"]);
}

// ---- the rows of a PBIX with unsaved edits ------------------------------------------------------

#[test]
fn a_pbix_reads_its_rows_under_the_names_an_edit_gave() {
    let dir = TempDir::new("engine-undo-pbix-names");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    run(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "Orders"}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Orders", "name": "Amount", "new_name": "Net"}),
    );
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Orders[Net]))"), [json!(30)]);
    // a name that another column had reads the column it was given to
    run(
        &mut s,
        "column.rename",
        json!({"table": "Orders", "name": "Qty", "new_name": "Amount"}),
    );
    assert_eq!(
        rows(&mut s, "ROW(\"a\", SUM(Orders[Amount]), \"n\", SUM(Orders[Net]))"),
        [[json!(7), json!(30)]]
    );
    for _ in 0..3 {
        undo(&mut s);
    }
    assert_eq!(
        rows(&mut s, "ROW(\"a\", SUM(Sales[Amount]), \"q\", SUM(Sales[Qty]))"),
        [[json!(30), json!(7)]]
    );
}

/// A command that changes nothing leaves the session unsaved, over the same file.
#[test]
fn a_pbix_reads_a_renamed_column_after_a_command_that_changed_nothing() {
    let dir = TempDir::new("engine-undo-pbix-nothing");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    let before = s.model.clone();
    run(
        &mut s,
        "measure.set",
        json!({"name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    assert_eq!(s.model, before);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Qty", "new_name": "Units"}),
    );
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Sales[Units]))"), [json!(7)]);
}

#[test]
fn a_pbix_shows_the_rows_of_the_state_undo_and_redo_give() {
    let dir = TempDir::new("engine-undo-pbix-rows");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    let total = "ROW(\"v\", [Total])";
    let keys = "Keys";
    assert_eq!(first(&mut s, total), [json!(30)]);
    run(
        &mut s,
        "table.set_data",
        json!({"name": "Sales", "csv": "Key,Amount,Qty\n5,1,1\n6,2,1\n"}),
    );
    // new data, not saved yet: the table, and the calculated table and column that read it
    assert_eq!(first(&mut s, total), [json!(3)]);
    assert_eq!(sorted(first(&mut s, keys)), [json!(5), json!(6)]);
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Sales[Twice]))"), [json!(6)]);
    save(&mut s);
    assert_eq!(first(&mut s, total), [json!(3)]);
    // undone past the save, before the next one
    undo(&mut s);
    assert_eq!(first(&mut s, total), [json!(30)]);
    assert_eq!(sorted(first(&mut s, keys)), [json!(1), json!(2)]);
    save(&mut s);
    assert_eq!(first(&mut s, total), [json!(30)]);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(first(&mut s, total), [json!(3)]);
}

#[test]
fn a_pbix_evaluates_a_changed_calculation_before_its_save() {
    let dir = TempDir::new("engine-undo-pbix-calc");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Twice", "expression": "Sales[Amount] * 100"}),
    );
    run(
        &mut s,
        "partition.set",
        json!({"table": "Keys", "expression": "TOPN(1, DISTINCT(Sales[Key]), Sales[Key])", "kind": "calculated"}),
    );
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Sales[Twice]))"), [json!(3000)]);
    assert_eq!(first(&mut s, "Keys"), [json!(2)]);
    undo(&mut s);
    undo(&mut s);
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Sales[Twice]))"), [json!(60)]);
    assert_eq!(sorted(first(&mut s, "Keys")), [json!(1), json!(2)]);
}

#[test]
fn a_pbix_reads_a_column_added_to_its_source_table() {
    let dir = TempDir::new("engine-undo-pbix-added");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Again", "data_type": "int64", "source_column": "Amount"}),
    );
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Sales[Again]))"), [json!(30)]);
}

#[test]
fn a_relationship_renamed_along_with_a_new_column_is_saved() {
    let dir = TempDir::new("engine-undo-pbix-rename");
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    let name = |s: &Session| s.model.as_ref().unwrap().relationships[0].name.clone();
    let before = name(&s);
    run(
        &mut s,
        "relationship.set",
        json!({"name": before, "new_name": "by product"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Half", "data_type": "double", "expression": "DIVIDE(Sales[Amount], 2)"}),
    );
    save(&mut s);
    let bikes = "ROW(\"v\", CALCULATE([Total], Product[Name] = \"Bike\"))";
    let mut saved = open(&path);
    assert_eq!(name(&saved), "by product");
    assert_eq!(first(&mut saved, bikes), [json!(10)]);
    run(&mut s, "edit.undo", json!({"steps": 2}));
    save(&mut s);
    let mut saved = open(&path);
    assert_eq!(name(&saved), before);
    assert_eq!(first(&mut saved, bikes), [json!(10)]);
}

/// The rows of a table whose source is gone are in the file only: a save that drops them leaves them
/// for the steps before it, and saving the undone state writes them again.
#[test]
fn undo_past_a_save_gives_back_rows_no_source_gives() {
    let dir = TempDir::new("engine-undo-pbix-lost");
    let csv = dir.join("stock.csv");
    std::fs::write(&csv, "Item,Units\nA,4\nB,7\n").unwrap();
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Up = Table.PromoteHeaders(Source), \
         Typed = Table.TransformColumnTypes(Up, {{{{\"Units\", Int64.Type}}}}) in Typed",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Stock", "m": m, "data_root": dir.path()}),
    );
    save(&mut s);
    std::fs::remove_file(&csv).unwrap();
    let units = "ROW(\"v\", SUM(Stock[Units]))";
    let mut s = open(&path);
    assert_eq!(first(&mut s, units), [json!(11)]);
    let before = files(&path)["DataModel"].len();

    run(&mut s, "table.remove", json!({"name": "Stock"}));
    save(&mut s);
    assert!(files(&path)["DataModel"].len() < before);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
    );
    save(&mut s);
    run(&mut s, "edit.undo", json!({"steps": 2}));
    assert_eq!(first(&mut s, units), [json!(11)]);
    save(&mut s);
    assert_eq!(first(&mut open(&path), units), [json!(11)]);
    // and forward: the table goes again, the measure comes back
    run(&mut s, "edit.redo", json!({"steps": 2}));
    save(&mut s);
    let mut again = open(&path);
    assert_eq!(first(&mut again, "ROW(\"v\", [Lines])"), [json!(2)]);
    assert!(again.model.unwrap().table("Stock").is_none());
}

/// Two editors of one PBIX on a server: one undoes their change past the other's save, over the rows
/// that save dropped, and the other's change stays; made again, the session is the file once more.
#[test]
fn undo_past_the_others_save_gives_back_rows_no_source_gives() {
    let dir = TempDir::new("engine-undo-two-editors");
    let csv = dir.join("stock.csv");
    std::fs::write(&csv, "Item,Units\nA,4\nB,7\n").unwrap();
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Up = Table.PromoteHeaders(Source), \
         Typed = Table.TransformColumnTypes(Up, {{{{\"Units\", Int64.Type}}}}) in Typed",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Stock", "m": m, "data_root": dir.path()}),
    );
    save(&mut s);
    std::fs::remove_file(&csv).unwrap();
    let units = "ROW(\"v\", SUM(Stock[Units]))";
    let lines = "ROW(\"v\", [Lines])";
    let mut s = open(&path);
    let by = |s: &mut Session, who: &str, id: &str, params: Value| {
        let _author = author(Some(who));
        run(s, id, params)
    };

    by(&mut s, "ada", "table.remove", json!({"name": "Stock"}));
    by(
        &mut s,
        "bob",
        "measure.add",
        json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
    );
    by(&mut s, "bob", "file.save", json!({}));
    let saved = files(&path);

    by(&mut s, "ada", "edit.undo", json!({}));
    assert!(s.dirty);
    assert_eq!(first(&mut s, units), [json!(11)]);
    assert_eq!(first(&mut s, lines), [json!(2)], "bob's measure stays");
    // made again: the session is the file, with the file's rows, and saving writes it as it was
    by(&mut s, "ada", "edit.redo", json!({}));
    assert!(!s.dirty);
    assert_eq!(first(&mut s, lines), [json!(2)]);
    by(&mut s, "bob", "file.save", json!({}));
    assert!(files(&path) == saved);

    by(&mut s, "ada", "edit.undo", json!({}));
    by(&mut s, "bob", "file.save", json!({}));
    let mut again = open(&path);
    assert_eq!(first(&mut again, units), [json!(11)]);
    assert_eq!(first(&mut again, lines), [json!(2)]);
}

/// A table of a source that is gone, in a file whose data is large enough to stay in the file (2 MB): the units of
/// `Stock` add up to what is given back.
fn large_stock(dir: &Path) -> (Session, PathBuf, i64) {
    let csv = dir.join("stock.csv");
    let (mut text, mut units, mut x) = (String::from("Item,Units\n"), 0i64, 1u64);
    for _ in 0..250_000 {
        // xorshift: numbers no compression makes small
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let (item, n) = (x >> 16, (x & 0xff_ffff) as i64);
        units += n;
        text.push_str(&format!("{item},{n}\n"));
    }
    std::fs::write(&csv, text).unwrap();
    let (mut s, path) = shop(dir, "shop.pbix");
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Up = Table.PromoteHeaders(Source), \
         Typed = Table.TransformColumnTypes(Up, {{{{\"Item\", Int64.Type}}, {{\"Units\", Int64.Type}}}}) in Typed",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Stock", "m": m, "data_root": dir}),
    );
    save(&mut s);
    std::fs::remove_file(&csv).unwrap();
    assert!(files(&path)["DataModel"].len() > 2 << 20, "left in its file");
    (open(&path), path, units)
}

/// The data of a file of 2 MB or more is left in it, and a save puts another file there: the rows it drops are still
/// undone, saved again, and made again, whatever was saved in between.
#[test]
fn undo_past_a_save_gives_back_the_rows_of_a_large_file() {
    let dir = TempDir::new("engine-undo-pbix-large");
    let (mut s, path, units) = large_stock(dir.path());
    let sum = "ROW(\"v\", SUM(Stock[Units]))";
    let total = "ROW(\"v\", [Total])";
    run(&mut s, "table.remove", json!({"name": "Stock"}));
    save(&mut s);
    let edit = |s: &mut Session, name: &str| {
        let m = json!({"table": "Sales", "name": name, "expression": "COUNTROWS(Sales)"});
        run(s, "measure.add", m);
    };
    // (two saves: the backup is not the file of before any more)
    edit(&mut s, "Lines");
    save(&mut s);
    let undone = run(&mut s, "edit.undo", json!({"steps": 2}));
    assert!(undone["warnings"].is_null(), "{undone}");
    assert_eq!(first(&mut s, sum), [json!(units)]);
    run(&mut s, "edit.redo", json!({"steps": 2}));
    assert_eq!(first(&mut s, total), [json!(30)]);
    run(&mut s, "edit.undo", json!({"steps": 2}));
    save(&mut s);
    assert_eq!(first(&mut s, sum), [json!(units)]);
    assert_eq!(first(&mut open(&path), sum), [json!(units)]);
    // forward, over the file that the undone state replaced
    run(&mut s, "edit.redo", json!({"steps": 2}));
    assert_eq!(first(&mut s, "ROW(\"v\", [Lines])"), [json!(2)]);
    save(&mut s);
    assert_eq!(first(&mut open(&path), total), [json!(30)]);
    // and under another name, the first file being written by someone else
    let other = dir.join("other.pbix");
    run(&mut s, "file.save_as", json!({"path": other}));
    std::fs::write(&path, b"another").unwrap();
    run(&mut s, "edit.undo", json!({"steps": 2}));
    assert_eq!(first(&mut s, sum), [json!(units)]);
    save(&mut s);
    assert_eq!(first(&mut open(&other), sum), [json!(units)]);
}

/// A PBIX saved as a project or a model.bim is left for it, with the rows of what was removed before: an undo gives the
/// table back without them, and says so, with the file that has them. Nothing is said of a table that has its rows.
#[test]
fn undo_past_a_save_as_another_kind_of_file_says_which_rows_stay_behind() {
    for name in ["shop.pbip", "shop.bim"] {
        let dir = TempDir::new("engine-undo-left");
        let (mut s, _, _) = large_stock(dir.path());
        run(&mut s, "table.remove", json!({"name": "Stock"}));
        let new = dir.join("new").join(name);
        run(&mut s, "file.save_as", json!({"path": new}));
        let undone = run(&mut s, "edit.undo", json!({}));
        assert!(s.model.as_ref().unwrap().table("Stock").is_some());
        let said = undone["warnings"].to_string();
        for of in ["Stock", "shop.pbix"] {
            assert!(said.contains(of), "{name}, {of}: {undone}");
        }
        assert!(!said.contains("Sales"), "{said}");
        let redone = run(&mut s, "edit.redo", json!({}));
        assert!(redone["warnings"].is_null(), "{name}: {redone}");
        // a step that touches no row has nothing to say
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
        );
        let undone = run(&mut s, "edit.undo", json!({}));
        assert!(undone["warnings"].is_null(), "{name}: {undone}");
    }
}

/// The rows a save dropped count in the history's memory, and go before its steps.
#[test]
fn rows_kept_for_undo_go_before_the_steps() {
    let dir = TempDir::new("engine-undo-pbix-limit");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    run(&mut s, "table.remove", json!({"name": "Keys"}));
    let bytes = |s: &mut Session| run(s, "edit.history", json!({}))["bytes"].as_u64().unwrap() as usize;
    let edits = bytes(&mut s);
    save(&mut s);
    let kept = bytes(&mut s);
    assert!(kept > edits);
    s.set_history_limits(HistoryLimits {
        max_bytes: kept - 1,
        ..HistoryLimits::default()
    });
    assert!(bytes(&mut s) < kept);
    let steps = run(&mut s, "edit.history", json!({}))["undo"].clone();
    assert_eq!(steps.as_array().unwrap().len(), 1, "{steps}");
    undo(&mut s);
    assert!(s.model.unwrap().table("Keys").is_some());
}

/// A refresh loads the rows of every state: undo does not go back to those of before.
#[test]
fn undo_past_a_refresh_keeps_the_new_rows() {
    let dir = TempDir::new("engine-undo-pbix-refresh");
    let csv = dir.join("stock.csv");
    std::fs::write(&csv, "Item,Units\nA,4\nB,7\n").unwrap();
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         Up = Table.PromoteHeaders(Source), \
         Typed = Table.TransformColumnTypes(Up, {{{{\"Units\", Int64.Type}}}}) in Typed",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Stock", "m": m, "data_root": dir.path()}),
    );
    save(&mut s);
    let mut s = Session::new();
    run(
        &mut s,
        "file.open",
        json!({"path": path, "data_root": dir.path()}),
    );
    run(&mut s, "table.remove", json!({"name": "Keys"}));
    save(&mut s);
    std::fs::write(&csv, "Item,Units\nA,5\nB,8\n").unwrap();
    run(&mut s, "model.refresh", json!({"tables": ["Stock"]}));
    undo(&mut s);
    assert_eq!(first(&mut s, "ROW(\"v\", SUM(Stock[Units]))"), [json!(13)]);
}

// ---- the report ----------------------------------------------------------------------------------

#[test]
fn a_rule_on_a_visuals_border_shows_at_once_and_goes_with_undo() {
    let dir = TempDir::new("engine-undo-rule");
    let (mut s, _) = shop(dir.path(), "shop.pbip");
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Colour", "expression": "\"#ff0000\""}),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    let name = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    let styles =
        |s: &Session| s.snapshot()["report"]["pages"][0]["visuals"][0]["data"]["visual_styles"].clone();
    let before = styles(&s);
    run(
        &mut s,
        "visual.conditional",
        json!({"page": page, "visual": name, "target": "border_color",
               "rule": {"field_value": {"field": "[Colour]"}}}),
    );
    let with = styles(&s);
    assert!(with.to_string().to_lowercase().contains("ff0000"), "{with}");
    undo(&mut s);
    assert_eq!(styles(&s), before);
}

#[test]
fn a_bookmark_group_goes_with_its_last_bookmark() {
    let dir = TempDir::new("engine-undo-bookmark-group");
    let (mut s, path) = shop(dir.path(), "shop.pbip");
    run(&mut s, "bookmark.capture", json!({"display_name": "One"}));
    let one = s.report.as_ref().unwrap().bookmarks[0].name.clone();
    run(
        &mut s,
        "bookmark.group",
        json!({"display_name": "Both", "bookmarks": [one]}),
    );
    run(&mut s, "bookmark.remove", json!({"bookmark": one}));
    let list = run(&mut s, "bookmark.list", json!({}));
    save(&mut s);
    assert_eq!(list, run(&mut open(&path), "bookmark.list", json!({})));
}

#[test]
fn a_missing_field_counts_once_in_an_open_report_as_in_a_built_one() {
    let dir = TempDir::new("engine-undo-usage");
    let (mut s, path) = shop(dir.path(), "shop.pbip");
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    run(&mut s, "measure.remove", json!({"name": "Total", "force": true}));
    let warnings = |s: &mut Session| run(s, "model.unused", json!({}))["warnings"].clone();
    let built = warnings(&mut s);
    assert!(built.to_string().contains("1 report reference"), "{built}");
    save(&mut s);
    assert_eq!(warnings(&mut open(&path)), built);
}

// ---- the session says what the file it saves will -------------------------------------------------

#[test]
fn the_items_left_of_a_calculation_group_close_up() {
    let dir = TempDir::new("engine-undo-items");
    let (mut s, path) = shop(dir.path(), "shop.pbip");
    run(&mut s, "calculation_group.add", json!({"name": "Show as"}));
    for (name, dax) in [
        ("Now", "SELECTEDMEASURE()"),
        ("Half", "SELECTEDMEASURE() / 2"),
        ("Twice", "SELECTEDMEASURE() * 2"),
    ] {
        run(
            &mut s,
            "calculation_item.add",
            json!({"group": "Show as", "name": name, "expression": dax}),
        );
    }
    run(
        &mut s,
        "calculation_item.remove",
        json!({"group": "Show as", "name": "Now"}),
    );
    let items = |s: &mut Session| rows(s, "'Show as'");
    let here = items(&mut s);
    assert_eq!(here.len(), 2);
    save(&mut s);
    assert_eq!(items(&mut open(&path)), here);
}

#[test]
fn an_empty_text_is_none_as_in_the_file() {
    let dir = TempDir::new("engine-undo-empty-text");
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)",
               "description": "", "display_folder": "", "format_string": ""}),
    );
    let texts = |s: &Session| {
        let (_, m) = s.model.as_ref().unwrap().measure("Lines").unwrap();
        [
            m.description.clone(),
            m.display_folder.clone(),
            m.format_string.clone(),
        ]
    };
    let before = texts(&s);
    save(&mut s);
    assert_eq!(texts(&open(&path)), before);
}

#[test]
fn a_field_a_visual_no_longer_shows_is_not_a_missing_one() {
    let dir = TempDir::new("engine-undo-stale-query");
    let (mut s, path) = shop(dir.path(), "shop.pbip");
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Category", "field": "Product[Name]"}, {"role": "Y", "field": "[Total]"}]}),
    );
    save(&mut s);
    let mut s = open(&path);
    let visual = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    run(
        &mut s,
        "report.apply",
        json!({"spec": {"pages": [{"name": page, "visuals": [{"name": visual, "type": "clusteredColumnChart",
               "fields": [{"role": "Category", "field": "Product[Name]"}, {"role": "Y", "field": "Sum(Sales[Qty])"}]}]}]}}),
    );
    let used = run(&mut s, "model.unused", json!({}))["unused"].clone();
    assert!(used.to_string().contains("Total"), "{used}");
    run(&mut s, "measure.remove", json!({"name": "Total"}));
    let v = run(&mut s, "report.validate", json!({}));
    assert_eq!(v["valid"], true, "{v}");
}

#[test]
fn a_measure_moved_to_the_table_it_is_in_stays_put() {
    let dir = TempDir::new("engine-undo-move");
    let (mut s, _) = shop(dir.path(), "shop.pbip");
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
    );
    let before = s.model.clone();
    run(
        &mut s,
        "measure.move",
        json!({"name": "Total", "to_table": "Sales"}),
    );
    assert_eq!(s.model, before);
}

#[test]
fn a_matrix_drills_by_the_fields_it_has_now() {
    let dir = TempDir::new("engine-undo-drill");
    let (mut s, path) = shop(dir.path(), "shop.pbip");
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "pivotTable", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Rows", "field": "Product[Name]"}, {"role": "Rows", "field": "Product[Key]"},
                          {"role": "Values", "field": "[Total]"}]}),
    );
    let visual = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    let at = |more: Value| {
        let mut p = json!({"page": page, "visual": visual});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        p
    };
    run(
        &mut s,
        "visual.expand",
        at(json!({"all": true, "collapse": true})),
    );
    save(&mut s);
    let drill = |s: &Session| s.snapshot()["report"]["pages"][0]["visuals"][0]["drill"].clone();
    let before = drill(&s);
    run(
        &mut s,
        "visual.move_field",
        at(json!({"role": "Rows", "index": 0, "to_index": 1})),
    );
    let moved = drill(&s);
    assert_ne!(moved, before);
    save(&mut s);
    assert_eq!(drill(&open(&path)), moved);
}

/// The names of every list of the model that holds no stored rows, in its order.
fn lists(s: &Session) -> Vec<(&'static str, Vec<String>)> {
    let m = s.model.as_ref().unwrap();
    let names = |key: &str, name: &str| -> Vec<String> {
        let list = m.extra.get(key).and_then(Value::as_array).into_iter().flatten();
        list.map(|x| x[name].as_str().unwrap().to_string()).collect()
    };
    let sales = m.tables.iter().find(|t| t.name == "Sales").unwrap();
    vec![
        (
            "expression",
            m.expressions.iter().map(|e| e.name.clone()).collect(),
        ),
        ("measure", sales.measures.iter().map(|x| x.name.clone()).collect()),
        ("role", m.roles.iter().map(|r| r.name.clone()).collect()),
        ("query_group", names("queryGroups", "folder")),
        ("function", names("functions", "name")),
        ("culture", names("cultures", "name")),
        ("perspective", names("perspectives", "name")),
    ]
}

/// A PBIX lists its objects by the numbers they have: one taken away by a save and given back by an
/// undo was numbered after all the others, and the redo of an earlier step found it elsewhere.
#[test]
fn a_pbix_gives_back_an_object_in_its_place() {
    let dir = TempDir::new("engine-undo-pbix-order");
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    for n in ["A", "B", "C"] {
        for (id, p) in [
            (
                "expression.add",
                json!({"name": format!("Query {n}"), "expression": "1"}),
            ),
            (
                "measure.add",
                json!({"table": "Sales", "name": format!("Measure {n}"), "expression": "1"}),
            ),
            ("role.add", json!({"name": format!("Role {n}")})),
            ("query_group.add", json!({"folder": format!("Group {n}")})),
            (
                "function.add",
                json!({"name": format!("Lib.{n}"), "expression": "(x) => x"}),
            ),
            (
                "perspective.add",
                json!({"name": format!("View {n}"), "tables": ["Sales"]}),
            ),
        ] {
            run(&mut s, id, p);
        }
    }
    for n in ["fr-FR", "de-DE", "es-ES"] {
        run(&mut s, "culture.add", json!({"name": n}));
    }
    save(&mut s);
    let start = lists(&s);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut moved = Vec::new();
    // two side by side, each removed by a save of its own
    let measures = ["Measure A", "Measure B"];
    for n in measures {
        run(&mut s, "measure.remove", json!({"name": n}));
        save(&mut s);
    }
    for _ in measures {
        undo(&mut s);
        save(&mut s);
    }
    if lists(&open(&path)) != start {
        moved.push(format!("two measures: {:?}", lists(&open(&path))));
    }
    for (list, id, p) in [
        ("expression", "expression.remove", json!({"name": "Query A"})),
        ("measure", "measure.remove", json!({"name": "Measure B"})),
        ("role", "role.remove", json!({"name": "Role A"})),
        ("query_group", "query_group.remove", json!({"folder": "Group B"})),
        ("function", "function.remove", json!({"name": "Lib.A"})),
        ("culture", "culture.remove", json!({"name": "de-DE"})),
        ("perspective", "perspective.remove", json!({"name": "View B"})),
    ] {
        // a step of the report alone, then the removal, each saved
        run(&mut s, "page.rename", json!({"page": page, "display_name": id}));
        save(&mut s);
        run(&mut s, id, p);
        save(&mut s);
        for _ in 0..2 {
            undo(&mut s);
            save(&mut s);
        }
        run(&mut s, "edit.redo", json!({}));
        let (session, file) = (lists(&s), lists(&open(&path)));
        if session != start || file != start {
            moved.push(format!("{list}: {session:?}, in the file {file:?}"));
        }
        // back to the start, whatever this one did
        undo(&mut s);
        save(&mut s);
    }
    assert!(moved.is_empty(), "{start:?}\n{}", moved.join("\n"));
}

/// A parameter taken away makes the rows of a PBIX older than its model until a refresh: the save writes what
/// they were read by, and who opens the file is told too (G978). Undone past it, the model is that of the rows.
#[test]
fn undo_past_a_save_does_not_call_the_rows_older() {
    let dir = TempDir::new("engine-undo-older-rows");
    let (mut s, _) = shop(dir.path(), "shop.pbix");
    let least =
        |n: i64| format!("{n} meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]");
    let rows = "Table.SelectRows(#table(type table [N = Int64.Type], {{1}, {2}}), each [N] >= Least)";
    run(
        &mut s,
        "expression.add",
        json!({"name": "Least", "expression": least(1)}),
    );
    run(&mut s, "table.import", json!({"name": "Log", "m": rows}));
    save(&mut s);
    let older = |s: &mut Session| {
        let v = run(s, "dax.evaluate", json!({"query": "EVALUATE Log"}));
        v["older_rows"].is_array()
    };
    assert!(!older(&mut s));
    run(
        &mut s,
        "expression.remove",
        json!({"name": "Least", "force": true}),
    );
    assert!(older(&mut s), "the rows are those the parameter gave");
    // (another value of a parameter that loaded tables read is refused as such on a PBIX)
    let given = |s: &mut Session, n: i64| {
        run(s, "expression.remove", json!({"name": "Least", "force": true}));
        run(
            s,
            "expression.add",
            json!({"name": "Least", "expression": least(n)}),
        );
    };
    let opened = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": dir.join("shop.pbix")}));
        s
    };
    save(&mut s);
    assert!(older(&mut s) && older(&mut opened()), "saved");
    // the window's status bar has it from the snapshot
    assert_eq!(opened().snapshot()["model"]["older_rows"], true);
    undo(&mut s);
    assert!(!older(&mut s), "undone");
    save(&mut s);
    run(&mut s, "edit.redo", json!({}));
    assert!(older(&mut s), "redone");
    run(
        &mut s,
        "expression.add",
        json!({"name": "Least", "expression": least(3)}),
    );
    assert!(older(&mut s), "another value");
    save(&mut s);
    // the value the rows were read with, in a file saved with another
    let mut s = opened();
    assert!(older(&mut s), "opened");
    given(&mut s, 1);
    assert!(!older(&mut s), "back to the value of the rows");
    save(&mut s);
    assert!(!older(&mut opened()));
    // a refresh reads them
    given(&mut s, 2);
    save(&mut s);
    assert!(older(&mut s) && older(&mut opened()));
    run(&mut s, "model.refresh", json!({}));
    assert!(!older(&mut s) && !older(&mut opened()), "refreshed");
    assert!(s.snapshot()["model"].get("older_rows").is_none());
    let rows = run(&mut s, "dax.evaluate", json!({"query": "EVALUATE Log"}));
    assert_eq!(rows["results"][0]["row_count"], 1, "{rows}");
}

/// A model without a table has no rows to tell the age of: a session over a `model.bim` that is given a report, and one
/// over the project it is saved in, say so alike (G622).
#[test]
fn a_report_over_no_table_reopens_the_same() {
    let dir = TempDir::new("engine-no-table");
    let model = |s: &Session| s.snapshot()["model"].clone();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Empty"}));
    let path = dir.join("Empty.bim");
    run(&mut s, "file.save_as", json!({"path": path}));
    run(&mut s, "report.new", json!({}));
    let made = model(&s);
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("project"), "name": "Empty"}),
    );
    let project = open(&dir.join("project").join("Empty.pbip"));
    for (which, now) in [("saved", model(&s)), ("opened", model(&project))] {
        assert_eq!(made.get("data_state"), now.get("data_state"), "{which}");
    }
}

/// A PBIX saved after a parameter changed says in a new session too that its rows are older than its
/// model, until a refresh; a table that does not read the parameter is not named.
#[test]
fn a_saved_pbix_says_its_rows_are_older_when_opened_again() {
    let dir = TempDir::new("engine-older-rows-reopened");
    let (mut s, path) = shop(dir.path(), "shop.pbix");
    let least =
        |n: i64| format!("{n} meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]");
    run(
        &mut s,
        "expression.add",
        json!({"name": "Least", "expression": least(1)}),
    );
    for (name, read) in [("Log", "Least"), ("Other", "1")] {
        let m = format!(
            "Table.SelectRows(#table(type table [N = Int64.Type], {{{{1}}, {{2}}}}), each [N] >= {read})"
        );
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    save(&mut s);
    let tables = json!({"tables": ["Log", "Other"]});
    run(&mut s, "model.refresh", tables.clone());
    let open = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        s
    };
    let older = |s: &mut Session, table: &str| {
        let v = run(s, "dax.evaluate", json!({"query": format!("EVALUATE {table}")}));
        v["older_rows"].clone()
    };
    assert!(older(&mut s, "Log").is_null() && older(&mut open(), "Log").is_null());
    run(
        &mut s,
        "expression.remove",
        json!({"name": "Least", "force": true}),
    );
    run(
        &mut s,
        "expression.add",
        json!({"name": "Least", "expression": least(2)}),
    );
    for again in ["changed", "saved", "opened again"] {
        assert_eq!(older(&mut s, "Log"), json!(["Log"]), "{again}");
        assert!(older(&mut s, "Other").is_null(), "{again}");
        match again {
            "changed" => save(&mut s),
            _ => s = open(),
        }
    }
    run(&mut s, "model.refresh", tables);
    assert!(older(&mut s, "Log").is_null() && older(&mut open(), "Log").is_null());
}

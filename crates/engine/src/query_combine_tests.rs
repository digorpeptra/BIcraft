//! `query.combine_files`: folders of our own files of several kinds, combined, applied to a model and
//! loaded, against the rows written; and what it says when it cannot.

use std::path::Path;

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A folder of `files` and a session whose query `Files` lists it.
fn folder(files: &[(&str, &[u8])]) -> (TempDir, Session) {
    let dir = TempDir::new("combine");
    for (name, bytes) in files {
        let path = dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Combined"}));
    let m = format!(
        "let\n    Source = Folder.Files({})\nin\n    Source",
        text(dir.path())
    );
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Files", "expression": m}], "loads": [{"name": "Files", "load": false}]}),
    );
    (dir, s)
}

fn text(path: &Path) -> String {
    bicraft_data::m::transform::text(&path.display().to_string())
}

fn combine(s: &mut Session, dir: &TempDir, more: Value) -> Result<Value, String> {
    let mut p = json!({"name": "Files", "data_root": dir.path()});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("query.combine_files", &p)
}

/// The first rows of the query of `v` with the queries made beside it, as drafts.
fn rows(s: &mut Session, dir: &TempDir, v: &Value) -> Value {
    run(
        s,
        "query.preview",
        json!({"expression": v["expression"], "queries": drafts(v), "data_root": dir.path()}),
    )
}

fn drafts(v: &Value) -> Vec<Value> {
    let made = v["queries"].as_array().unwrap();
    made.iter()
        .map(|q| json!({"name": q["name"], "expression": q["expression"]}))
        .collect()
}

fn names(p: &Value) -> Vec<&str> {
    let columns = p["columns"].as_array().unwrap();
    columns.iter().map(|c| c["name"].as_str().unwrap()).collect()
}

/// `query.apply` of what `v` made, as its answer says.
fn applied(s: &mut Session, dir: &TempDir, v: &Value) -> Value {
    let made = v["queries"].as_array().unwrap();
    let mut queries = vec![json!({"name": "Files", "expression": v["expression"]})];
    for q in made {
        let mut e = json!({"name": q["name"], "expression": q["expression"]});
        if q["function_of"].is_string() {
            e["function_of"] = q["function_of"].clone();
        }
        queries.push(e);
    }
    let of = |key: &str| -> Vec<Value> {
        made.iter()
            .map(|q| json!({"name": q["name"], key: q[key]}))
            .collect()
    };
    let mut loads = of("load");
    loads.push(json!({"name": "Files", "load": true}));
    run(
        s,
        "query.apply",
        json!({"queries": queries, "loads": loads, "moves": of("group"), "data_root": dir.path()}),
    )
}

const JANUARY: &[u8] = b"Day,City,Units\n2024-01-05,Lyon,3\n2024-01-09,Paris,4\n";
const FEBRUARY: &[u8] = b"Day,City,Units\n2024-02-02,Nice,5\n";

#[test]
fn csv_files_are_read_as_the_example_and_loaded_with_their_names() {
    let (dir, mut s) = folder(&[("a jan.csv", JANUARY), ("b feb.csv", FEBRUARY)]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    let made: Vec<&str> = v["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        made,
        [
            "Parameter1",
            "Sample File",
            "Transform File",
            "Transform Sample File"
        ]
    );
    assert_eq!(v["files"].as_array().unwrap().len(), 2);
    assert_eq!(v["warnings"], json!([]));
    let p = rows(&mut s, &dir, &v);
    assert_eq!(names(&p), ["Source.Name", "Day", "City", "Units"]);
    assert_eq!(p["rows"].as_array().unwrap().len(), 3);
    assert_eq!(p["rows"][2][0], "b feb.csv");
    // typed over the files put together
    assert_eq!(p["columns"][3]["data_type"], "int64", "{p}");

    // Close & Apply: the table has every row, the function is tied to its sample
    applied(&mut s, &dir, &v);
    let loaded = run(&mut s, "table.rows", json!({"table": "Files"}));
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 3, "{loaded}");
    let list = run(&mut s, "query.list", json!({}));
    let of = |n: &str| {
        let all = list["queries"].as_array().unwrap();
        all.iter().find(|q| q["name"] == n).unwrap().clone()
    };
    assert_eq!(of("Transform File")["function_of"], "Transform Sample File");
    assert_eq!(
        of("Transform File")["group"],
        "Transform File from Files\\Helper Queries"
    );
    assert_eq!(of("Files")["load"], true);
}

#[test]
fn a_change_to_the_sample_reaches_every_file_even_in_the_same_apply() {
    let (dir, mut s) = folder(&[("a.csv", JANUARY), ("b.csv", FEBRUARY)]);
    let mut v = combine(&mut s, &dir, json!({"detect_types": false})).unwrap();
    // the sample changed in the window, the function sent as it was made
    let sample = v["queries"][3]["expression"].clone();
    let less = run(
        &mut s,
        "query.apply_step",
        json!({"expression": sample, "step": {"kind": "keep_columns", "columns": ["City"]}}),
    );
    v["queries"][3]["expression"] = less["expression"].clone();
    applied(&mut s, &dir, &v);
    let loaded = run(&mut s, "table.rows", json!({"table": "Files"}));
    assert_eq!(names(&loaded), ["Source.Name", "City"]);
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn files_of_other_kinds_and_shapes_are_combined() {
    let json_file = |n: i64| {
        format!(
            "[{{\"Id\": {n}, \"Who\": \"x{n}\"}}, {{\"Id\": {}, \"Who\": null}}]",
            n + 1
        )
    };
    let (one, two) = (json_file(1), json_file(7));
    let (dir, mut s) = folder(&[("1.json", one.as_bytes()), ("2.json", two.as_bytes())]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    let p = rows(&mut s, &dir, &v);
    assert_eq!(names(&p), ["Source.Name", "Id", "Who"]);
    assert_eq!(p["rows"].as_array().unwrap().len(), 4);
    assert_eq!(p["rows"][3][1], 8);

    // workbooks: the sheet of the example in each
    let book = crate::refresh_pbix::tests::xlsx;
    let (a, b) = (
        book(&[vec!["Shop", "Qty"], vec!["x", "1"]]),
        book(&[vec!["Shop", "Qty"], vec!["y", "2"], vec!["z", "3"]]),
    );
    let (dir, mut s) = folder(&[("a.xlsx", &a), ("b.xlsx", &b)]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["item"], "Sales");
    let p = rows(&mut s, &dir, &v);
    assert_eq!(names(&p), ["Source.Name", "Shop", "Qty"]);
    assert_eq!(p["rows"][2], json!(["b.xlsx", "z", 3]));

    // semicolons, and a file that lacks a column of the example: blank there
    let (dir, mut s) = folder(&[
        ("a.csv", b"Source.Name;Qty\nx;1,5\ny;2,5\n"),
        ("sub/b.csv", b"Source.Name\nz\n"),
    ]);
    let v = combine(&mut s, &dir, json!({"culture": "fr-FR"})).unwrap();
    let p = rows(&mut s, &dir, &v);
    // the file's name gives way to the files' own column of that name
    assert_eq!(names(&p), ["Source.Name.1", "Source.Name", "Qty"]);
    let last = p["rows"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last, json!(["b.csv", "z", null]));

    // the example named: the other file's columns lead
    let named = combine(&mut s, &dir, json!({"file": "b.csv"})).unwrap();
    assert_eq!(
        names(&rows(&mut s, &dir, &named)),
        ["Source.Name.1", "Source.Name"]
    );
}

#[test]
fn a_file_that_cannot_be_read_fails_or_is_left_out() {
    let good = b"[{\"Id\": 1}]".as_slice();
    let (dir, mut s) = folder(&[("a.json", good), ("b.json", b"{ not json"), ("c.json", good)]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["warnings"][0]["kind"], "not_combined", "{v}");
    let v = combine(&mut s, &dir, json!({"skip_errors": true})).unwrap();
    assert_eq!(v["warnings"], json!([]));
    let p = rows(&mut s, &dir, &v);
    assert_eq!(p["rows"], json!([["a.json", 1], ["c.json", 1]]));
}

#[test]
fn what_cannot_be_combined_says_why() {
    let (dir, mut s) = folder(&[
        ("a.csv", JANUARY),
        ("b.xyz", b"?"),
        ("c.zip", b"PK"),
        ("d.sqlite", b"?"),
    ]);
    let refused = |s: &mut Session, more: Value, why: &str| {
        let e = combine(s, &dir, more.clone()).expect_err(why);
        assert!(e.contains(why), "{more}: {e}");
    };
    refused(&mut s, json!({"column": "Name"}), "no column `Name` of files");
    refused(&mut s, json!({"column": "None"}), "no column `None` of files");
    refused(&mut s, json!({"file": "d.csv"}), "no file `d.csv`");
    refused(&mut s, json!({"file": "b.xyz"}), "filter the list");
    refused(&mut s, json!({"file": "c.zip"}), "archive");
    refused(&mut s, json!({"file": "d.sqlite"}), "d.sqlite");
    refused(&mut s, json!({"item": "Sheet9"}), "no item `Sheet9`");
    let (empty, mut s) = folder(&[]);
    let e = combine(&mut s, &empty, json!({})).unwrap_err();
    assert!(e.contains("nothing to combine") || e.contains("no column"), "{e}");
}

#[test]
fn names_already_taken_are_left_alone() {
    let (dir, mut s) = folder(&[("a.csv", JANUARY)]);
    let v = combine(
        &mut s,
        &dir,
        json!({"names": ["Files", "sample file"], "ui_language": "fr"}),
    )
    .unwrap();
    assert_eq!(v["queries"][0]["name"], "Parameter2");
    assert_eq!(v["queries"][1]["name"], "Sample File (2)");
    assert_eq!(rows(&mut s, &dir, &v)["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn a_folder_list_loads_without_its_files_contents() {
    let (dir, mut s) = folder(&[("a.csv", JANUARY)]);
    let m = format!("let Source = Folder.Files({}) in Source", text(dir.path()));
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "List", "expression": m}], "data_root": dir.path()}),
    );
    let loaded = run(&mut s, "table.rows", json!({"table": "List"}));
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 1);
}

#[test]
fn a_column_only_another_file_has_is_told_or_kept() {
    let (dir, mut s) = folder(&[
        ("a.csv", b"Day,Qty\n2024-01-05,3\n"),
        ("b.csv", b"Day,Qty,Discount\n2024-02-05,4,9\n"),
        ("c.csv", b"Day,qty,Discount\n2024-03-05,5,8\n"),
        ("d.csv", b"Day,Qty\n2024-04-05,6\n"),
    ]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["other_columns"], json!(["Discount", "qty"]), "{v}");
    assert_eq!(v["files_compared"], 3);
    let told = |kind: &str| -> Vec<(String, usize)> {
        let all = v["warnings"].as_array().unwrap().iter();
        all.filter(|w| w["kind"] == kind)
            .map(|w| {
                let column = w["column"].as_str().unwrap().to_string();
                assert!(w["message"].as_str().unwrap().contains(&column));
                (column, w["files"].as_array().unwrap().len())
            })
            .collect()
    };
    assert_eq!(
        told("left_out"),
        [("Discount".to_string(), 2), ("qty".to_string(), 1)]
    );
    assert_eq!(told("blank"), [("Qty".to_string(), 1)]);

    // kept: no value of any file is lost, and the names differ by more than their case
    let v = combine(&mut s, &dir, json!({"all_columns": true})).unwrap();
    assert!(!v["warnings"].to_string().contains("left_out"), "{v}");
    let p = rows(&mut s, &dir, &v);
    assert_eq!(names(&p), ["Source.Name", "Day", "Qty", "Discount", "qty.1"]);
    assert_eq!(p["rows"][1][3], 9);
    assert_eq!(
        p["rows"][2].as_array().unwrap()[2..],
        [Value::Null, json!(8), json!(5)]
    );
    applied(&mut s, &dir, &v);
    let loaded = run(&mut s, "table.rows", json!({"table": "Files"}));
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 4);
}

#[test]
fn files_past_the_limit_are_counted_as_not_compared() {
    let many: Vec<String> = (0..crate::query_combine::COMPARED_FILES + 5)
        .map(|i| format!("{i:04}.csv"))
        .collect();
    let files: Vec<(&str, &[u8])> = many.iter().map(|n| (n.as_str(), b"A\n1\n".as_slice())).collect();
    let (dir, mut s) = folder(&files);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["files_compared"], crate::query_combine::COMPARED_FILES);
    assert_eq!(v["warnings"][0]["kind"], "not_compared", "{v}");
}

/// Archives of a folder, each holding one file under a name of its own, and database files, which are read by
/// their path: every one is read as the example, in the preview and in the model.
#[test]
fn archives_and_database_files_are_combined() {
    let zip = |name: &str, csv: &[u8]| {
        let mut p = bicraft_opc::Package::default();
        p.put(name, csv.to_vec(), false);
        p.to_bytes().unwrap()
    };
    let (one, two) = (zip("jan.csv", JANUARY), zip("other name.csv", FEBRUARY));
    let (dir, mut s) = folder(&[("a.zip", &one), ("b.zip", &two)]);
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["warnings"], json!([]), "{v}");
    let p = rows(&mut s, &dir, &v);
    assert_eq!(names(&p), ["Source.Name", "Day", "City", "Units"]);
    assert_eq!(p["rows"][2][2], "Nice", "{p}");
    applied(&mut s, &dir, &v);
    let loaded = run(&mut s, "table.rows", json!({"table": "Files"}));
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 3);

    let (dir, mut s) = folder(&[]);
    // (a brace in the name, which a connection string writes twice)
    for (file, more, city) in [("a.sqlite", "", "Lyon"), ("b}.sqlite", ", tax REAL", "Nice")] {
        let con = rusqlite::Connection::open(dir.path().join(file)).unwrap();
        let sql = format!("CREATE TABLE sales (city TEXT, units INTEGER{more});");
        con.execute_batch(&sql).unwrap();
        con.execute("INSERT INTO sales (city, units) VALUES (?1, 4)", [city])
            .unwrap();
    }
    let v = combine(&mut s, &dir, json!({})).unwrap();
    assert_eq!(v["item"], "sales");
    assert_eq!(v["other_columns"], json!(["tax"]), "{v}");
    let p = rows(&mut s, &dir, &v);
    assert_eq!(
        p["rows"],
        json!([["a.sqlite", "Lyon", 4], ["b}.sqlite", "Nice", 4]])
    );
    applied(&mut s, &dir, &v);
    let loaded = run(&mut s, "table.rows", json!({"table": "Files"}));
    assert_eq!(loaded["rows"].as_array().unwrap().len(), 2);
}

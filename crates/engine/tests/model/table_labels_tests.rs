//! A table's key column and row label (`table.set {key_column, row_label}`, the Model view's
//! Properties pane): one column each, moved in one undo step, the key checked against the data,
//! shown by the snapshot (`is_key`, `is_default_label`) and kept by TMDL, TMSL and PBIX.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Product(Code, Name, Colour) with unique codes and a repeated colour.
fn shop() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Product", "csv": "Code,Name,Colour\n1,Pen,Red\n2,Ink,Red\n3,Pad,Blue\n"}),
    );
    s
}

/// The columns of `table` the snapshot flags with `flag`.
fn flagged(s: &Session, table: &str, flag: &str) -> Vec<String> {
    let snap = s.snapshot();
    let tables = snap["model"]["tables"].as_array().cloned().unwrap_or_default();
    let t = tables
        .iter()
        .find(|t| t["name"] == table)
        .cloned()
        .unwrap_or(Value::Null);
    t["columns"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|c| c[flag] == true)
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn key_column_and_row_label_move_in_one_undo_step() {
    let mut s = shop();
    let v = run(
        &mut s,
        "table.set",
        json!({"name": "product", "key_column": "code", "row_label": "name"}),
    );
    assert_eq!(v["key_column"], "Code");
    assert_eq!(v["row_label"], "Name");
    assert_eq!(flagged(&s, "Product", "is_key"), ["Code"]);
    assert_eq!(flagged(&s, "Product", "is_default_label"), ["Name"]);
    // another column takes the row label from the first
    run(
        &mut s,
        "table.set",
        json!({"name": "Product", "row_label": "Colour"}),
    );
    assert_eq!(flagged(&s, "Product", "is_default_label"), ["Colour"]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(flagged(&s, "Product", "is_default_label"), ["Name"]);
    // null clears both
    run(
        &mut s,
        "table.set",
        json!({"name": "Product", "key_column": null, "row_label": null}),
    );
    assert!(flagged(&s, "Product", "is_key").is_empty());
    assert!(flagged(&s, "Product", "is_default_label").is_empty());
}

#[test]
fn a_key_column_needs_unique_values_and_both_need_a_column_of_the_table() {
    let mut s = shop();
    let err = s
        .execute("table.set", &json!({"name": "Product", "key_column": "Colour"}))
        .err()
        .unwrap_or_default();
    assert!(err.contains("\"Red\""), "{err}");
    assert!(flagged(&s, "Product", "is_key").is_empty());
    for p in [
        json!({"name": "Product", "row_label": "Size"}),
        json!({"name": "Product", "key_column": "Size"}),
        json!({"name": "Product", "row_label": 3}),
    ] {
        assert!(s.execute("table.set", &p).is_err(), "{p}");
    }
    assert!(flagged(&s, "Product", "is_default_label").is_empty());
}

#[test]
fn key_column_and_row_label_are_saved_to_tmdl_tmsl_and_pbix() {
    let tmp = TempDir::new("engine-table-labels-save");
    for (format, file) in [
        ("pbip-tmdl", "Tmdl.pbip"),
        ("pbip-tmsl", "Tmsl.pbip"),
        ("pbix", "shop.pbix"),
    ] {
        let mut s = shop();
        run(
            &mut s,
            "table.set",
            json!({"name": "Product", "key_column": "Code", "row_label": "Name"}),
        );
        let path = tmp.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert_eq!(back.model_error, None, "{format}");
        assert_eq!(flagged(&back, "Product", "is_key"), ["Code"], "{format}");
        assert_eq!(
            flagged(&back, "Product", "is_default_label"),
            ["Name"],
            "{format}"
        );
        // changed after the round trip, saved again in place
        run(
            &mut back,
            "table.set",
            json!({"name": "Product", "row_label": "Colour"}),
        );
        run(&mut back, "file.save", json!({}));
        let mut again = Session::new();
        run(&mut again, "file.open", json!({"path": path}));
        assert_eq!(again.model_error, None, "{format}");
        assert_eq!(
            flagged(&again, "Product", "is_default_label"),
            ["Colour"],
            "{format}"
        );
        assert_eq!(flagged(&again, "Product", "is_key"), ["Code"], "{format}");
    }
}

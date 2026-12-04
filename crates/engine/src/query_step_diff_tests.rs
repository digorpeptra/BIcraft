//! `query.step_diff` (`query_step_diff.rs`): a step compared with the step before it.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const M: &str = "let\n    Source = #table({\"Product\", \"Qty\", \"City\"}, {{\"Bike\", \"2\", \"Paris\"}, {\"Car\", \"5\", \"Lyon\"}, {\"Pen\", \"9\", \"Nice\"}, {\"Kite\", \"1\", \"Paris\"}}),\n    Typed = Table.TransformColumnTypes(Source, {{\"Qty\", Int64.Type}}),\n    Kept = Table.SelectRows(Typed, each [Qty] > 1),\n    Renamed = Table.RenameColumns(Kept, {{\"City\", \"Town\"}}),\n    Upper = Table.TransformColumns(Renamed, {{\"Town\", Text.Upper}}),\n    Added = Table.AddColumn(Upper, \"Twice\", each [Qty] * 2),\n    More = Table.Combine({Added, #table({\"Product\", \"Qty\", \"Town\", \"Twice\"}, {{\"Cup\", 3, \"LYON\", 6}})}),\n    Sorted = Table.Sort(More, {{\"Qty\", Order.Descending}})\nin\n    Sorted";

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s
}

fn diff(s: &mut Session, step: &str) -> Value {
    run(s, "query.step_diff", json!({"expression": M, "step": step}))
}

fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| c["column"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_filter_step_removes_rows_and_a_type_change_retypes_a_column() {
    let mut s = session();
    let v = diff(&mut s, "Kept");
    assert_eq!(v["previous"], "Typed");
    assert_eq!(v["rows"]["removed"]["count"], 1);
    assert_eq!(v["rows"]["removed"]["first"][0]["values"][0], "Kite");
    assert_eq!(v["rows"]["added"]["count"], 0);
    assert_eq!(v["rows"]["order_kept"], true);
    assert!(v["rows"]["changed"].is_null());
    assert_eq!(v["bounded"], false);
    assert!(v["note"].is_null());
    let v = diff(&mut s, "Typed");
    assert_eq!(
        v["columns"]["retyped"][0],
        json!({"column": "Qty", "before": "string", "after": "int64"})
    );
    // the retyped column is left out of the row match: no row changed
    assert_eq!(v["rows"]["removed"]["count"], 0);
}

#[test]
fn renamed_added_and_changed_in_place_columns_and_rows() {
    let mut s = session();
    let v = diff(&mut s, "Renamed");
    assert_eq!(
        v["columns"]["renamed"][0],
        json!({"before": "City", "after": "Town", "position": 2})
    );
    assert!(v["columns"]["added"].as_array().unwrap().is_empty());
    assert_eq!(v["rows"]["removed"]["count"], 0);
    // a column changed in place: the same rows, their cells listed
    let v = diff(&mut s, "Upper");
    let c = &v["rows"]["changed"];
    assert_eq!((c["rows"].clone(), c["cells"].clone()), (json!(3), json!(3)));
    assert_eq!(c["columns"][0], json!({"column": "Town", "count": 3}));
    assert_eq!(
        c["first"][0],
        json!({"row": 0, "column": "Town", "before": "Paris", "after": "PARIS"})
    );
    assert_eq!(v["rows"]["removed"]["count"], 0);
    let v = diff(&mut s, "Added");
    assert_eq!(names(&v["columns"]["added"]), ["Twice"]);
    assert!(v["columns"]["renamed"].as_array().unwrap().is_empty());
    // rows appended
    let v = diff(&mut s, "More");
    assert_eq!(v["rows"]["added"]["count"], 1);
    assert_eq!(v["rows"]["added"]["first"][0]["row"], 3);
    assert_eq!(v["rows"]["removed"]["count"], 0);
    // a sort keeps every row and changes the order
    let v = diff(&mut s, "Sorted");
    assert_eq!(
        (
            v["rows"]["removed"]["count"].clone(),
            v["rows"]["added"]["count"].clone()
        ),
        (json!(0), json!(0))
    );
    assert_eq!(v["rows"]["order_kept"], false);
    // the default step is the result
    let v = run(&mut s, "query.step_diff", json!({"expression": M}));
    assert_eq!(v["step"], "Sorted");
}

#[test]
fn rows_are_compared_over_a_bound_and_say_so() {
    let mut s = session();
    let m = "let Source = Table.FromColumns({List.Numbers(1, 50)}, {\"N\"}), \
             Kept = Table.SelectRows(Source, each Number.Mod([N], 2) = 0) in Kept";
    let v = run(&mut s, "query.step_diff", json!({"expression": m, "limit": 10}));
    assert_eq!(v["bounded"], true);
    assert!(v["note"].as_str().unwrap().contains("10"));
    assert_eq!(v["before"]["rows"], 10);
    assert_eq!(v["rows"]["removed"]["first"].as_array().unwrap().len(), 5);
}

#[test]
fn hostile_step_diff_params_are_errors() {
    let mut s = session();
    for bad in [
        json!({}),
        json!({"expression": M, "step": "Source"}),
        json!({"expression": M, "step": "Nope"}),
        json!({"expression": "1 + 1"}),
        json!({"expression": M, "limit": 0}),
        json!({"expression": M, "limit": 100_001}),
        json!({"expression": M, "other": 1}),
        json!({"expression": "let in"}),
    ] {
        assert!(s.execute("query.step_diff", &bad).is_err(), "{bad}");
    }
}

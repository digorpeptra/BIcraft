//! `query.check` (`query_check.rs`): a query's output compared with an expected shape.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, params: Value) -> Value {
    s.execute("query.check", &params)
        .unwrap_or_else(|e| panic!("query.check {params}: {e}"))
}

/// Qty has an error at the Typed step (text "x" typed as a number); Kept drops that row.
const SALES: &str = "let\n    Source = #table({\"Product\", \"Qty\", \"City\"}, {{\"Bike\", \"2\", \"Paris\"}, {\"Car\", \"x\", \"Lyon\"}, {\"Pen\", \"9.5\", \"Nice\"}}),\n    Typed = Table.TransformColumnTypes(Source, {{\"Product\", type text}, {\"Qty\", type number}, {\"City\", type text}}),\n    Kept = Table.SelectRows(Typed, each [Product] <> \"Car\")\nin\n    Kept";

fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute("expression.add", &json!({"name": "Sales", "expression": SALES}))
        .unwrap();
    s
}

fn kinds(v: &Value) -> Vec<String> {
    v["differences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_query_that_has_the_expected_shape_checks_ok() {
    let mut s = session();
    let v = run(
        &mut s,
        json!({
            "name": "Sales",
            "columns": ["Product", {"name": "Qty", "type": "number"}, {"name": "City", "type": "string"}],
            "min_rows": 1,
            "max_rows": 2,
            "rows": [{"index": 0, "values": {"Product": "Bike", "Qty": 2.0}}, {"index": 1, "values": {"Qty": 9.5, "City": "Nice"}}],
        }),
    );
    assert_eq!(v["ok"], true, "{v}");
    assert!(kinds(&v).is_empty(), "{v}");
    assert_eq!(v["rows_read"], 2);
}

#[test]
fn each_mismatch_is_reported_with_its_place_and_both_values() {
    let mut s = session();
    let v = run(
        &mut s,
        json!({
            "name": "Sales",
            "columns": [{"name": "Qty", "type": "text"}, "Product", "Region"],
            "max_rows": 1,
            "rows": [{"index": 1, "values": {"City": "Lyon"}}, {"index": 5, "values": {"City": "Paris"}}],
        }),
    );
    assert_eq!(v["ok"], false, "{v}");
    let k = kinds(&v);
    for want in [
        "column_type",
        "column_missing",
        "column_unexpected",
        "column_order",
        "row_count",
        "value",
        "row_missing",
    ] {
        assert!(k.iter().any(|x| x == want), "no {want}: {v}");
    }
    let value = v["differences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["kind"] == "value")
        .unwrap();
    assert_eq!(value["location"], json!({"row": 1, "column": "City"}));
    assert_eq!(
        (&value["expected"], &value["actual"]),
        (&json!("Lyon"), &json!("Nice"))
    );
}

#[test]
fn columns_as_a_set_ignore_their_order() {
    let mut s = session();
    let cols = json!(["City", "Qty", "Product"]);
    let ordered = run(&mut s, json!({"name": "Sales", "columns": cols}));
    assert_eq!(ordered["ok"], false, "{ordered}");
    let set = run(
        &mut s,
        json!({"name": "Sales", "columns": cols, "ordered": false}),
    );
    assert_eq!(set["ok"], true, "{set}");
}

#[test]
fn error_cells_are_differences_unless_allowed_and_a_step_is_checked() {
    let mut s = session();
    let v = run(&mut s, json!({"name": "Sales", "step": "Typed"}));
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(kinds(&v), vec!["errors"]);
    assert_eq!(v["differences"][0]["location"], json!({"column": "Qty"}));
    let allowed = run(
        &mut s,
        json!({"name": "Sales", "step": "Typed", "no_errors": false}),
    );
    assert_eq!(allowed["ok"], true, "{allowed}");
}

#[test]
fn more_rows_than_read_break_a_maximum_and_bad_bounds_are_refused() {
    let mut s = session();
    let v = run(&mut s, json!({"name": "Sales", "limit": 1, "max_rows": 1}));
    assert_eq!(v["truncated"], true);
    assert_eq!(kinds(&v), vec!["row_count"]);
    for bad in [
        json!({"name": "Sales", "min_rows": 3, "max_rows": 2}),
        json!({"name": "Sales", "limit": 1, "min_rows": 2}),
        json!({"name": "Sales", "limit": 2, "rows": [{"index": 2, "values": {"Qty": 1}}]}),
        json!({"name": "Sales", "columns": ["Qty", "Qty"]}),
        json!({"name": "Sales", "rows": [{"index": 0, "values": {}}]}),
    ] {
        assert!(s.execute("query.check", &bad).is_err(), "{bad}");
    }
}

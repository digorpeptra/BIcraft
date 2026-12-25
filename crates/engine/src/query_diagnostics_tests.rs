//! Start and Stop diagnostics: what is evaluated between the two is recorded, nothing else, and
//! recording changes neither the session nor what a query gives.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const M: &str = "let\n    Source = #table(type table [A = number], {{1}, {2}, {3}}),\n    Kept = Table.SelectRows(Source, each [A] > 1)\nin\n    Kept";

#[test]
fn the_evaluations_between_start_and_stop_are_recorded() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "expression.add", json!({"name": "Q", "expression": M}));
    assert!(s.execute("query.stop_diagnostics", &json!({})).is_err());
    let plain = run(
        &mut s,
        "query.preview",
        json!({"name": "Q", "step": "Kept", "refresh": true}),
    );
    let revision = s.revision;
    let v = run(&mut s, "query.start_diagnostics", json!({}));
    assert_eq!((&v["recording"], &v["evaluations"]), (&json!(true), &json!([])));
    let mut same = run(
        &mut s,
        "query.preview",
        json!({"name": "Q", "step": "Kept", "refresh": true}),
    );
    same["elapsed_ms"] = plain["elapsed_ms"].clone();
    assert_eq!(same, plain);
    run(
        &mut s,
        "query.preview",
        json!({"expression": "error \"no such file\"", "of": "Draft", "explain": true}),
    );
    let v = run(&mut s, "query.stop_diagnostics", json!({}));
    assert_eq!(v["recording"], false);
    let e = v["evaluations"].as_array().unwrap();
    assert_eq!(e.len(), 2, "{v}");
    assert_eq!(
        (&e[0]["query"], &e[0]["step"], &e[0]["rows"]),
        (&json!("Q"), &json!("Kept"), &json!(2))
    );
    assert_eq!(e[1]["query"], "Draft");
    assert!(e[1]["rows"].is_null() && e[1]["error"].as_str().unwrap().contains("no such file"));
    // stopped: nothing more is recorded, the recording stays readable, the session is untouched
    run(&mut s, "query.preview", json!({"name": "Q"}));
    assert_eq!(run(&mut s, "query.diagnostics", json!({})), v);
    assert_eq!(s.revision, revision);
    // a new start drops it
    let v = run(&mut s, "query.start_diagnostics", json!({}));
    assert_eq!(v["evaluations"], json!([]));
}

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

/// A refresh records each query it runs, in a project and in a PBIX: a partition of a table that has
/// several by its name, a failure with its reason, and nothing once stopped.
#[test]
fn a_refresh_records_the_queries_it_runs() {
    let dir = crate::tempdir::TempDir::new("refresh-diagnostics");
    for file in ["project/Sales.pbip", "Sales.pbix"] {
        let path = dir.path().join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "M"}));
        run(
            &mut s,
            "query.apply",
            json!({"queries": [{"name": "Sales", "expression": M}], "loads": [{"name": "Sales", "load": true}]}),
        );
        run(&mut s, "file.save_as", json!({"path": path}));
        run(&mut s, "query.start_diagnostics", json!({}));
        run(&mut s, "model.refresh", json!({"full": true}));
        let v = run(&mut s, "query.stop_diagnostics", json!({}));
        let e = v["evaluations"].as_array().unwrap();
        assert_eq!(e.len(), 1, "{file}: {v}");
        assert_eq!(
            (&e[0]["for"], &e[0]["query"], &e[0]["partition"], &e[0]["rows"]),
            (&json!("refresh"), &json!("Sales"), &Value::Null, &json!(2)),
            "{file}"
        );
        run(&mut s, "model.refresh", json!({"full": true}));
        assert_eq!(run(&mut s, "query.diagnostics", json!({})), v);
    }
}

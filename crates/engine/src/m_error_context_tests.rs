//! The context around an M error (`m_error_context.rs`, G124): the step where it starts, the
//! cell and value, the step's M, a suggested fix; the M message itself unchanged.

use serde_json::{Value, json};

use super::*;

fn session(queries: &[(&str, &str)]) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    for (name, m) in queries {
        s.execute("expression.add", &json!({"name": name, "expression": m}))
            .unwrap();
    }
    s
}

fn preview(s: &mut Session, params: Value) -> Value {
    let mut p = params;
    p["explain"] = json!(true);
    s.execute("query.preview", &p)
        .unwrap_or_else(|e| panic!("query.preview {p}: {e}"))
}

/// The `error` of a preview that fails with an M error.
fn explained(s: &mut Session, params: Value) -> Value {
    preview(s, params)["error"].clone()
}

/// The first column's error values of a preview: `{column, count, context}`.
fn cell_errors(s: &mut Session, params: Value) -> Value {
    let v = preview(s, params);
    assert!(v["error"].is_null(), "{v}");
    v["errors"][0].clone()
}

/// Qty is typed as a number at step Typed; its second value is "x". Later steps keep the rows.
const TYPED: &str = "let\n    Source = #table({\"Product\", \"Qty\"}, {{\"Bike\", \"2\"}, {\"Car\", \"x\"}, {\"Pen\", \"9\"}}),\n    Typed = Table.TransformColumnTypes(Source, {{\"Qty\", type number}}),\n    Upper = Table.TransformColumns(Typed, {{\"Product\", Text.Upper}})\nin\n    Upper";

#[test]
fn a_type_change_over_text_names_the_step_row_column_value_and_a_fix() {
    let mut s = session(&[("Sales", TYPED)]);
    // the error value shows as null in the rows: the preview counts and locates it
    let e = cell_errors(&mut s, json!({"name": "Sales"}));
    assert_eq!(e["column"], "Qty", "{e}");
    assert_eq!(e["count"], 1, "{e}");
    let c = &e["context"];
    assert_eq!(c["step"], "Typed", "{e}");
    assert_eq!(c["row"], 1, "{e}");
    assert_eq!(c["column"], "Qty", "{e}");
    assert_eq!(c["value"], "x", "{e}");
    assert_eq!(c["reason"], "DataFormat.Error", "{e}");
    assert!(
        c["expression"].as_str().unwrap().contains("TransformColumnTypes"),
        "{e}"
    );
    // the span points at the step's M in the query
    let (start, end) = (
        c["span"]["start"].as_u64().unwrap(),
        c["span"]["end"].as_u64().unwrap(),
    );
    assert!(
        TYPED
            .get(start as usize..end as usize)
            .unwrap()
            .starts_with("Table.TransformColumnTypes")
    );
    assert_eq!(c["span"]["line"], 3, "{e}");
    assert_eq!(c["suggestion"]["kind"], "type_change", "{e}");
    assert_eq!(c["suggestion"]["type"], "Number", "{e}");
}

#[test]
fn the_error_text_is_unchanged_and_the_context_follows_it() {
    let m = "let
    Source = #table({\"A\"}, {{1}}),
    Renamed = Table.RenameColumns(Source, {{\"B\", \"C\"}})
in
    Renamed";
    let mut s = session(&[("Sales", m)]);
    let e = explained(&mut s, json!({"name": "Sales"}));
    let message = e["message"].as_str().unwrap();
    // the M message as the evaluator raised it, unchanged
    assert!(message.contains(e["context"]["message"].as_str().unwrap()), "{e}");
    let err = s.execute("query.preview", &json!({"name": "Sales"})).unwrap_err();
    assert!(err.starts_with(message), "{err}");
    assert!(err.contains("at step `Renamed`"), "{err}");
}

#[test]
fn a_column_renamed_upstream_names_the_closest_column() {
    let m = "let\n    Source = #table({\"Amount USD\", \"City\"}, {{1, \"Paris\"}}),\n    Renamed = Table.RenameColumns(Source, {{\"Amount\", \"Total\"}}),\n    Sorted = Table.Sort(Renamed, {{\"City\", Order.Ascending}})\nin\n    Sorted";
    let mut s = session(&[("Sales", m)]);
    let e = explained(&mut s, json!({"name": "Sales"}));
    let c = &e["context"];
    assert_eq!(c["step"], "Renamed", "{e}");
    assert!(c.get("row").is_none(), "a step error has no cell: {e}");
    assert_eq!(c["suggestion"]["kind"], "missing_column", "{e}");
    assert_eq!(c["suggestion"]["column"], "Amount", "{e}");
    assert_eq!(c["suggestion"]["closest"], "Amount USD", "{e}");
}

#[test]
fn a_missing_file_is_said_with_its_path() {
    let dir = crate::tempdir::TempDir::new("m-error");
    let m = "let\n    Source = Csv.Document(File.Contents(\"gone.csv\")),\n    Promoted = Table.PromoteHeaders(Source)\nin\n    Promoted";
    let mut s = session(&[("Sales", m)]);
    let e = explained(
        &mut s,
        json!({"name": "Sales", "data_root": dir.to_string_lossy()}),
    );
    let c = &e["context"];
    assert_eq!(c["step"], "Source", "{e}");
    assert_eq!(c["reason"], "DataSource.Error", "{e}");
    assert_eq!(c["suggestion"]["kind"], "missing_file", "{e}");
    assert!(
        c["suggestion"]["path"].as_str().unwrap().contains("gone.csv"),
        "{e}"
    );
}

#[test]
fn a_key_that_matches_no_row_is_said() {
    let m = "let\n    Source = #table({\"Name\", \"Data\"}, {{\"Sheet1\", #table({\"A\"}, {{1}})}}),\n    Sheet = Source{[Name = \"Sheet2\"]}[Data]\nin\n    Sheet";
    let mut s = session(&[("Book", m)]);
    let e = explained(&mut s, json!({"name": "Book"}));
    let c = &e["context"];
    assert_eq!(c["step"], "Sheet", "{e}");
    assert_eq!(c["suggestion"]["kind"], "key_not_found", "{e}");
}

/// An earlier step's other error (an error value of a type change) is not where a later step's
/// error starts: the walk back stops at the step that raises the error the query raised.
#[test]
fn an_earlier_steps_other_error_is_not_where_the_error_starts() {
    let m = "let\n    Source = #table({\"Qty\", \"Ref\"}, {{\"x\", \"a\"}}),\n    Typed = Table.TransformColumnTypes(Source, {{\"Qty\", type number}}),\n    Looked = Typed{[Ref = \"z\"]}\nin\n    Looked";
    let mut s = session(&[("Sales", m)]);
    let e = explained(&mut s, json!({"name": "Sales"}));
    let c = &e["context"];
    assert_eq!(c["step"], "Looked", "{e}");
    assert!(c.get("row").is_none(), "a step error has no cell: {e}");
    assert_eq!(c["suggestion"]["kind"], "key_not_found", "{e}");
}

#[test]
fn a_missing_record_field_in_a_cell_names_the_row_and_the_closest_column() {
    let m = "let\n    Source = #table({\"Name\", \"Qty\"}, {{\"Bike\", 2}, {\"Car\", 3}}),\n    Added = Table.AddColumn(Source, \"Twice\", each [Qyt] * 2)\nin\n    Added";
    let mut s = session(&[("Sales", m)]);
    let e = cell_errors(&mut s, json!({"name": "Sales"}));
    let c = &e["context"];
    assert_eq!(c["step"], "Added", "{e}");
    assert_eq!(c["row"], 0, "{e}");
    assert_eq!(c["column"], "Twice", "{e}");
    assert_eq!(c["suggestion"]["kind"], "key_not_found", "{e}");
    assert_eq!(c["suggestion"]["closest"], "Qty", "{e}");
}

#[test]
fn query_check_explains_a_failing_query_and_each_columns_error_values() {
    let mut s = session(&[("Sales", TYPED)]);
    let v = s
        .execute(
            "query.check",
            &json!({"name": "Sales", "explain": true, "step": "Source"}),
        )
        .unwrap();
    assert_eq!(v["ok"], true, "{v}");
    // the error values are counted (not a failure) and located
    let v = s
        .execute("query.check", &json!({"name": "Sales", "explain": true}))
        .unwrap();
    let d = v["differences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["kind"] == "errors")
        .cloned()
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(d["context"]["step"], "Typed", "{v}");
    assert_eq!(d["context"]["row"], 1, "{v}");
    assert_eq!(d["context"]["value"], "x", "{v}");
    // a query that raises an M error is a difference with its context
    let m = "let\n    Source = #table({\"A\"}, {{1}}),\n    Renamed = Table.RenameColumns(Source, {{\"B\", \"C\"}})\nin\n    Renamed";
    s.execute("expression.add", &json!({"name": "Bad", "expression": m}))
        .unwrap();
    let v = s
        .execute("query.check", &json!({"name": "Bad", "explain": true}))
        .unwrap();
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["differences"][0]["kind"], "error", "{v}");
    assert_eq!(v["differences"][0]["location"]["step"], "Renamed", "{v}");
    // without explain the call fails as before
    assert!(s.execute("query.check", &json!({"name": "Bad"})).is_err());
}

/// A file each reader refuses is said with what to do, whatever the part of its format that is wrong.
#[test]
fn a_damaged_file_is_said_with_what_to_do() {
    let dir = crate::tempdir::TempDir::new("m-damaged");
    // the first bytes of each kind, then nothing of use
    for (name, head, read) in [
        (
            "a.parquet",
            &b"PAR1"[..],
            "Parquet.Document(File.Contents(\"a.parquet\"))",
        ),
        ("a.pdf", b"%PDF-1.7", "Pdf.Tables(File.Contents(\"a.pdf\"))"),
        (
            "a.xlsx",
            b"PK\x03\x04",
            "Excel.Workbook(File.Contents(\"a.xlsx\"))",
        ),
        (
            "a.accdb",
            b"\x00\x01\x00\x00Standard ACE DB",
            "Access.Database(File.Contents(\"a.accdb\"))",
        ),
    ] {
        let mut bytes = head.to_vec();
        bytes.extend_from_slice(&[7; 400]);
        std::fs::write(dir.path().join(name), bytes).unwrap();
        let m = format!("let\n    Source = {read}\nin\n    Source");
        let mut s = session(&[("Sales", m.as_str())]);
        let e = explained(
            &mut s,
            json!({"name": "Sales", "data_root": dir.to_string_lossy()}),
        );
        let said = &e["context"]["suggestion"];
        assert_eq!(said["kind"], "damaged_file", "{name}: {e}");
        assert!(
            said["text"].as_str().unwrap().contains("copy it again"),
            "{name}: {e}"
        );
    }
}

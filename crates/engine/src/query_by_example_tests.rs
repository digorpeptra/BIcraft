//! `query.column_from_examples`: the formula found gives the examples through the evaluator, is
//! read back by the editor as a custom column, and nothing is said found when nothing fits.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const PEOPLE: &str = "let\n    Source = #table(type table [First = text, Last = text, Mail = text, Born = date, Seen = datetime, Qty = number, Price = number], {\
    {\"Ada\", \"Lovelace\", \"ada.l@north.example\", #date(1815, 12, 10), #datetime(2024, 1, 31, 8, 5, 0), 23, 1.5}, \
    {\"Alan\", \"Turing\", \"alan.t@south.example\", #date(1912, 6, 23), #datetime(2024, 2, 29, 17, 45, 0), 7, 2.25}, \
    {\"Grace\", \"Hopper\", \"grace.h@west.example\", #date(1906, 1, 9), #datetime(2023, 7, 1, 0, 0, 0), 140, 3}, \
    {null, \"Nobody\", null, null, null, null, null}})\nin\n    Source";

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "People"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "People", "expression": PEOPLE}),
    );
    s
}

fn find(s: &mut Session, examples: Value, columns: Value) -> Value {
    run(
        s,
        "query.column_from_examples",
        json!({"name": "People", "examples": examples, "columns": columns}),
    )
}

/// Adds the column found with `query.apply_step` and previews it.
fn added(s: &mut Session, found: &Value) -> (Value, Vec<Value>) {
    let v = run(
        s,
        "query.apply_step",
        json!({"name": "People", "step": found["apply"]}),
    );
    let p = run(s, "query.preview", json!({"expression": v["expression"]}));
    let last = p["columns"].as_array().unwrap().len() - 1;
    assert_eq!(p["columns"][last]["name"], found["new_name"]);
    let rows = p["rows"].as_array().unwrap();
    (v, rows.iter().map(|r| r[last].clone()).collect())
}

/// One case of each family: the formula fits the example, what it gives on the other rows is
/// what the example means, and the step it writes loads to the values shown.
#[test]
fn each_family_finds_the_formula_the_examples_mean() {
    let mut s = session();
    let cases = [
        // part of a text, another case, a join of two texts and fixed text
        (
            json!([{"row": 0, "value": "north"}]),
            json!(["Mail"]),
            json!(["north", "south", "west"]),
        ),
        (
            json!([{"row": 1, "value": "TURING"}]),
            json!([]),
            json!(["LOVELACE", "TURING", "HOPPER"]),
        ),
        (
            json!([{"row": 0, "value": "Lovelace, Ada"}]),
            json!([]),
            json!(["Lovelace, Ada", "Turing, Alan", "Hopper, Grace"]),
        ),
        (
            json!([{"row": 0, "value": "A. Lovelace"}]),
            json!(["First", "Last"]),
            json!(["A. Lovelace", "A. Turing", "G. Hopper"]),
        ),
        // parts of dates
        (
            json!([{"row": 0, "value": "1815"}]),
            json!([]),
            json!([1815, 1912, 1906]),
        ),
        (
            json!([{"row": 0, "value": "2024-01"}]),
            json!(["Seen"]),
            json!(["2024-01", "2024-02", "2023-07"]),
        ),
        (
            json!([{"row": 1, "value": "2024 Q1"}]),
            json!(["Seen"]),
            json!(["2024 Q1", "2024 Q1", "2023 Q3"]),
        ),
        (
            json!([{"row": 1, "value": "2024-02-01"}]),
            json!(["Seen"]),
            json!(["2024-01-01", "2024-02-01", "2023-07-01"]),
        ),
        // numbers: ranges, padding, two columns, a constant from two examples
        (
            json!([{"row": 0, "value": "20-29"}]),
            json!(["Qty"]),
            json!(["20-29", "0-9", "140-149"]),
        ),
        (
            json!([{"row": 0, "value": "21 to 30"}]),
            json!(["Qty"]),
            json!(["21 to 30", "1 to 10", "131 to 140"]),
        ),
        (
            json!([{"row": 1, "value": "0007"}]),
            json!(["Qty"]),
            json!(["0023", "0007", "0140"]),
        ),
        (
            json!([{"row": 0, "value": "1.50"}]),
            json!(["Price"]),
            json!(["1.50", "2.25", "3.00"]),
        ),
        (
            json!([{"row": 1, "value": 15.75}]),
            json!(["Qty", "Price"]),
            json!([34.5, 15.75, 420]),
        ),
        (
            json!([{"row": 0, "value": 46}, {"row": 1, "value": "14"}]),
            json!(["Qty"]),
            json!([46, 14, 280]),
        ),
    ];
    for (examples, columns, want) in cases {
        let v = find(&mut s, examples.clone(), columns);
        assert_eq!(v["found"], true, "{examples}: {v}");
        let values = v["values"].as_array().unwrap();
        assert_eq!(json!(values[..3]), want, "{examples}: {}", v["formula"]);
        let (step, loaded) = added(&mut s, &v);
        let row = step["steps"].as_array().unwrap().last().unwrap().clone();
        assert!(row["settings"].is_object(), "the gear reads it back: {row}");
        let near = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
            (Some(a), Some(b)) => (a - b).abs() < 1e-9,
            _ => a == b,
        };
        for (a, b) in values.iter().zip(&loaded) {
            assert!(near(a, b), "{examples}: {values:?} {loaded:?}");
        }
    }
}

/// Nothing fits: said, with what was tried; no formula, no step.
#[test]
fn examples_no_formula_gives_are_said_so() {
    let mut s = session();
    for examples in [
        json!([{"row": 0, "value": "zebra 42"}]),
        // each alone fits, the two together do not
        json!([{"row": 0, "value": "Ada"}, {"row": 1, "value": "Turing"}]),
    ] {
        let v = find(&mut s, examples, json!([]));
        assert_eq!(v["found"], false, "{v}");
        assert!(v["reason"].as_str().unwrap().contains("delimiters"), "{v}");
        assert!(v.get("formula").is_none() && v.get("apply").is_none());
    }
}

/// Two formulas that fit one example but part on other rows: said, and a second example settles
/// it.
#[test]
fn a_formula_that_fits_by_chance_is_said_ambiguous() {
    let mut s = session();
    let m = "#table(type table [Code = text], {{\"AB-1\"}, {\"C-22\"}, {\"DEF-3\"}})";
    run(
        &mut s,
        "expression.add",
        json!({"name": "Codes", "expression": m}),
    );
    let ask = |s: &mut Session, examples: Value| {
        run(
            s,
            "query.column_from_examples",
            json!({"name": "Codes", "examples": examples}),
        )
    };
    let v = ask(&mut s, json!([{"row": 0, "value": "AB"}]));
    assert_eq!(v["ambiguous"], true, "{v}");
    let v = ask(
        &mut s,
        json!([{"row": 0, "value": "AB"}, {"row": 1, "value": "C"}]),
    );
    assert_eq!(v["values"], json!(["AB", "C", "DEF"]));
    assert_eq!(v["ambiguous"], false, "{v}");
}

/// The query keeps its own names: shared queries of the model are read where the draft and its
/// step name them, and the wrong examples are refused with the reason.
#[test]
fn a_draft_is_read_at_its_step_and_bad_examples_are_refused() {
    let mut s = session();
    let draft = "let\n    Source = People,\n    Kept = Table.SelectRows(Source, each [Qty] > 10),\n    Cut = Table.SelectColumns(Kept, {\"Last\"}) // the end\nin\n    Cut";
    let v = run(
        &mut s,
        "query.column_from_examples",
        json!({"expression": draft, "step": "Kept", "examples": [{"row": 1, "value": "gr"}]}),
    );
    assert_eq!(v["rows_read"], 2);
    assert_eq!(v["values"][1], "gr", "{v}");
    for (p, why) in [
        (json!({"name": "People", "examples": []}), "examples"),
        (
            json!({"name": "People", "examples": [{"row": 99, "value": "x"}]}),
            "row",
        ),
        (
            json!({"name": "People", "examples": [{"row": 0, "value": ""}]}),
            "value",
        ),
        (
            json!({"name": "People", "examples": [{"row": 0, "value": "a"}, {"row": 0, "value": "b"}]}),
            "two examples",
        ),
        (
            json!({"name": "People", "columns": ["Nope"], "examples": [{"row": 0, "value": "a"}]}),
            "Nope",
        ),
        (
            json!({"name": "People", "new_name": "Last", "examples": [{"row": 0, "value": "Ada"}]}),
            "already",
        ),
    ] {
        let e = s.execute("query.column_from_examples", &p).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
}

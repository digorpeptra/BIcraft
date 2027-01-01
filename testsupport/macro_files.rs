//! Damaged macro files: the body of the `macro_files` cargo-fuzz target and of its smoke test
//! (docs/dev/checks.md, "Fuzzing"), and its seeds: macros of ours that reach every kind of target and question.

use bicraft_engine::Session;
use serde_json::{Value, json};

/// A small report to play them on.
pub fn report() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Day,Amount\n2024-01-01,1\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Two", "key": "two"})),
        (
            "visual.add",
            json!({"page": "Two", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
                   "key": "card", "fields": [{"role": "Values", "field": "[Total]"}]}),
        ),
    ] {
        if let Err(e) = s.execute(id, &p) {
            panic!("{id}: {e}");
        }
    }
    s
}

/// Plays the macro of `data`, if it is one: what a run changes, one Undo takes back whole, and a
/// run that is refused changes nothing.
pub fn exercise(data: &[u8], s: &mut Session) {
    let Ok(m) = serde_json::from_slice::<Value>(data) else {
        return;
    };
    let (model, report) = (s.model.clone(), s.report.clone());
    let p = json!({"macro": m, "page": "Two", "visuals": ["card"]});
    let told = s.execute("macro.check", &p);
    assert!(
        s.model == model && s.report == report,
        "a check changed the report"
    );
    let steps = |s: &mut Session| {
        let h = s.execute("edit.history", &json!({})).unwrap_or_default();
        h["undo"].as_array().map_or(0, Vec::len)
    };
    let before = steps(s);
    let done = s.execute("macro.run", &p);
    if let (Ok(told), Err(e)) = (&told, &done) {
        assert!(told["applies"] == json!(false), "told that it applies: {e}");
    }
    let changed = s.model != model || s.report != report;
    assert!(done.is_ok() || !changed, "changed by halves");
    if steps(s) > before {
        assert_eq!(steps(s), before + 1, "more than one step of undo");
        s.execute("edit.undo", &json!({}))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    assert!(s.model == model && s.report == report, "not undone whole");
}

/// The seeds.
pub fn seeds() -> Vec<Vec<u8>> {
    let step = |command: &str, params: Value, target: Value| json!({"command": command, "params": params, "target": target});
    let of = |ask: Value, steps: Value| {
        json!({"bicraft_macro": 1, "name": "M", "ask": ask, "steps": steps})
            .to_string()
            .into_bytes()
    };
    vec![
        of(
            json!([{"id": "c", "kind": "column", "default": "Sales[Amount]"}, {"id": "n", "kind": "text", "default": "New"},
                   {"id": "m", "kind": "measure", "default": "[Total]"}, {"id": "t", "kind": "table", "default": "Sales"}]),
            json!([{"command": "measure.add", "params": {"table": "{{c:table}}", "name": "{{n}} {{c:name}}",
                                                         "expression": "MAX({{c:dax}}) + {{m:dax}}"}},
                   {"command": "table.set", "params": {"name": "{{t}}", "description": "{{{{x}} {{n}}"}}]),
        ),
        of(
            json!([]),
            json!([
                step(
                    "visual.set_title",
                    json!({"title": "T"}),
                    json!({"object": "visual", "which": "selected"})
                ),
                step(
                    "visual.format",
                    json!({"header": false}),
                    json!({"object": "visual", "which": "each", "type": "card", "page": "all"})
                ),
                step(
                    "page.format",
                    json!({"background_color": "#112233"}),
                    json!({"object": "page", "which": "each"})
                ),
                step(
                    "column.set",
                    json!({"display_folder": "{{target:name}}"}),
                    json!({"object": "column", "which": "each", "table": "S*", "name": "?a*"})
                ),
            ]),
        ),
        of(
            json!([]),
            json!([{"command": "page.add", "params": {"display_name": "P"}, "makes": ["p"]},
                   {"command": "textbox.add", "params": {"page": "{{p}}", "x": 1, "y": 1, "width": 90, "height": 40, "text": "a"},
                    "makes": ["b"]},
                   {"command": "visual.set_position", "params": {"page": "{{p}}", "visual": "{{b}}", "x": 5, "y": 5}}]),
        ),
    ]
}

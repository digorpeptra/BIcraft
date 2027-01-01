//! Every step the query editor's windows and buttons write, on tables drawn at random: the step is applied, its
//! query runs, and what a window asked for is read back from the step's own M as it was given.

use serde_json::{Value, json};

use super::*;
use crate::Session;

/// The kinds of `query_steps.rs`; those of [`super::KINDS`] come beside them.
const OTHERS: [&str; 19] = [
    "filter_rows",
    "filter_values",
    "remove_columns",
    "keep_columns",
    "rename_columns",
    "change_type",
    "promote_headers",
    "sort",
    "remove_duplicates",
    "replace_values",
    "group_by",
    "merge",
    "expand",
    "append",
    "add_column",
    "split_column",
    "unpivot",
    "pivot",
    "custom",
];

/// The kinds no window asks anything for: nothing is read back.
const PLAIN: [&str; 24] = [
    "remove_columns",
    "rename_columns",
    "promote_headers",
    "sort",
    "remove_duplicates",
    "unpivot",
    "custom",
    "count_rows",
    "to_list",
    "remove_blank_rows",
    "remove_errors",
    "keep_errors",
    "fill_down",
    "fill_up",
    "reverse_rows",
    "transpose",
    "demote_headers",
    "reorder_columns",
    "duplicate_column",
    // read back as the custom column it is
    "column_arithmetic",
    "calculate",
    "statistics",
    // (without a culture, its menu writes it)
    "change_type",
    "column_op",
];

struct Draw(u64);

impl Draw {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len() as u64) as usize]
    }
}

/// A table of texts, numbers and dates, with nulls and names M has to quote.
fn table(d: &mut Draw) -> String {
    let rows = 3 + d.below(9);
    let mut out = Vec::new();
    for i in 0..rows {
        let text = d.of(&[
            "\"a-b-c\"",
            "\"red12Green\"",
            "\"\"",
            "null",
            "\"é \"\"q\"\"\"",
            "\"x\"",
            "\"12-7\"",
        ]);
        let key = d.of(&["\"K1\"", "\"K2\"", "\"K3\""]);
        let number = d.of(&["1", "2.5", "-3", "null", "40"]);
        let day = d.below(28) + 1;
        out.push(format!(
            "{{{}, {key}, {text}, {number}, #date(2026, {}, {day})}}",
            i + 1,
            d.below(12) + 1
        ));
    }
    format!(
        "let\n    Source = #table(type table [Id = Int64.Type, Key = text, #\"The text\" = text, N = number, Day = date], \
         {{{}}})\nin\n    Source",
        out.join(", ")
    )
}

/// Steps of `kind`, each choice of its window drawn or taken in turn.
fn steps(kind: &str, d: &mut Draw) -> Vec<Value> {
    let text = "The text";
    let n = d.below(3) + 1;
    let all = |v: Vec<Value>| v;
    let one = |v: Value| vec![v];
    match kind {
        "filter_rows" => all(vec![
            json!({"column": text, "op": d.of(&["contains", "begins_with", "ends_with", "equals", "not_equals"]), "value": "a"}),
            json!({"column": "N", "op": "greater", "value": 1, "and": {"op": "less_or_equal", "value": 40}}),
            json!({"column": text, "op": d.of(&["is_null", "is_not_null"])}),
        ]),
        "filter_values" => one(json!({"column": "Key", "values": ["K1", "K3"], "exclude": d.below(2) == 0})),
        "remove_columns" | "keep_columns" | "remove_duplicates" | "fill_down" | "fill_up"
        | "remove_errors" | "keep_errors" => one(json!({"columns": [text, "N"]})),
        "rename_columns" => one(json!({"renames": [{"column": text, "new_name": "New \"name\""}]})),
        "change_type" => all(vec![
            json!({"columns": [{"column": "N", "type": "text"}]}),
            json!({"columns": [{"column": text, "type": d.of(&["text", "any"])}], "culture": d.of(&["fr-FR", "en-US", "ja-JP"])}),
        ]),
        "sort" => one(json!({"columns": [{"column": "Key", "descending": true}, {"column": "Id"}]})),
        "replace_values" => one(json!({"columns": [text], "find": "a", "replace": "b\"c"})),
        "group_by" => one(
            json!({"keys": ["Key"], "aggregations": [{"name": "Rows", "op": "count"},
            {"name": "All", "op": d.of(&["sum", "average", "median", "min", "max"]), "column": "N"}]}),
        ),
        "merge" => one(
            json!({"other": "Other", "keys": ["Key"], "other_keys": ["Key"], "column": "Other",
            "join": d.of(&["left_outer", "right_outer", "full_outer", "inner", "left_anti", "right_anti"])}),
        ),
        "append" => one(json!({"others": ["Other"]})),
        "add_column" => one(json!({"name": "New", "formula": "[Id] * 2", "type": "whole"})),
        "split_column" => all(["each", "first", "last"]
            .into_iter()
            .flat_map(|at| {
                [true, false]
                    .map(|rows| json!({"column": text, "delimiter": "-", "at": at, "rows": rows, "parts": n}))
            })
            .collect()),
        "split_length" => all(["each", "each_from_end", "first", "last"]
            .into_iter()
            .flat_map(|at| {
                [true, false]
                    .map(|rows| json!({"column": text, "length": n, "at": at, "rows": rows, "parts": 3}))
            })
            .collect()),
        "split_positions" => all([true, false]
            .map(|rows| json!({"column": text, "positions": [0, n, n + 2], "rows": rows}))
            .to_vec()),
        "split_transition" => all([
            "lower_to_upper",
            "upper_to_lower",
            "digit_to_non_digit",
            "non_digit_to_digit",
        ]
        .map(|t| json!({"column": text, "transition": t, "rows": n == 1, "parts": n}))
        .to_vec()),
        "unpivot" => one(json!({"columns": ["Id"], "other": true})),
        "pivot" => one(json!({"column": "Key", "values": "N", "aggregate": d.of(&["sum", "count", "max"])})),
        "to_list" => one(json!({"column": "Key"})),
        "calculate" => one(json!({"op": "add", "columns": ["Id", "N"]})),
        "remove_top_rows" | "remove_bottom_rows" | "keep_top_rows" | "keep_bottom_rows" => {
            one(json!({"count": n}))
        }
        "keep_range" => one(json!({"first": n, "count": 2})),
        "remove_alternate_rows" => one(json!({"first": n, "remove": 1, "keep": 2})),
        "replace_errors" => one(json!({"columns": ["N"], "value": 0})),
        "reorder_columns" => one(json!({"columns": ["Day", "N", text, "Key", "Id"]})),
        "duplicate_column" => one(json!({"column": text})),
        "add_index" => one(json!({"name": "Row", "start": n, "step": 2})),
        "merge_columns" => all(vec![
            json!({"columns": ["Key", text], "delimiter": ";", "name": "Both", "add": false}),
            json!({"columns": ["Key", text], "delimiter": ";", "name": "Both", "add": true}),
        ]),
        "conditional_column" => one(json!({"name": "Size", "otherwise": "small",
            "rules": [{"column": "N", "op": "greater", "value": 2, "output": "large"}]})),
        "column_op" => all(vec![
            json!({"op": "upper", "columns": [text]}),
            json!({"op": "first_chars", "count": n, "columns": [text]}),
        ]),
        "statistics" => one(json!({"op": "sum", "columns": ["N"], "add": false})),
        "column_arithmetic" => one(json!({"op": "multiply", "columns": ["Id", "N"]})),
        "invoke_function" => {
            one(json!({"function": "Twice", "arguments": [{"column": "Id"}], "name": "Double"}))
        }
        // (its column of tables comes from a merge: below)
        "expand" => one(json!({"column": "Other", "columns": ["Rate"], "prefix": n > 1})),
        "promote_headers" | "custom" | "count_rows" | "remove_blank_rows" | "reverse_rows" | "transpose"
        | "demote_headers" => one(json!({})),
        other => panic!("{other}: a kind without a try: add it here"),
    }
}

#[test]
fn every_window_is_tried_on_tables_drawn_at_random_and_read_back() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| -> Result<Value, String> { s.execute(id, &p) };
    run(&mut s, "model.new", json!({"name": "M"})).unwrap();
    let other = "let\n    Source = #table(type table [Key = text, Rate = number], {{\"K1\", 0.1}, {\"K3\", 0.2}, {\"K9\", 0.3}})\nin\n    Source";
    for (name, m) in [("Other", other), ("Twice", "(x as number) as number => x * 2")] {
        run(&mut s, "expression.add", json!({"name": name, "expression": m})).unwrap();
    }
    let merged = json!({"kind": "merge", "other": "Other", "keys": ["Key"], "other_keys": ["Key"]});
    let mut failed = Vec::new();
    for seed in 1..=5u64 {
        let mut d = Draw(seed.wrapping_mul(0x9e37_79b9));
        for kind in OTHERS.into_iter().chain(KINDS) {
            for mut step in steps(kind, &mut d) {
                step["kind"] = json!(kind);
                let mut m = table(&mut d);
                if kind == "expand" {
                    let v = run(
                        &mut s,
                        "query.apply_step",
                        json!({"expression": m, "step": merged}),
                    )
                    .unwrap();
                    m = v["expression"].as_str().unwrap().to_string();
                }
                let mut wrong = |why: String| failed.push(format!("seed {seed}: {step}: {why}\n{m}"));
                let v = match run(&mut s, "query.apply_step", json!({"expression": m, "step": step})) {
                    Ok(v) => v,
                    Err(e) => {
                        wrong(format!("not applied: {e}"));
                        continue;
                    }
                };
                let text = v["expression"].clone();
                let preview = json!({"expression": text, "scalar": true});
                if let Err(e) = run(&mut s, "query.preview", preview) {
                    wrong(format!("does not run: {e}\n{text}"));
                }
                let last = v["steps"].as_array().unwrap().last().unwrap();
                let settings = &last["settings"];
                // (two conditions come from a bar of the profile, not from a window)
                let asked =
                    (!PLAIN.contains(&kind) || step.get("culture").is_some() || step.get("count").is_some())
                        && step.get("and").is_none();
                if settings.is_null() {
                    if asked {
                        wrong(format!("nothing read back: {text}"));
                    }
                    continue;
                }
                // what was read writes the same M again (under another name for a custom column that adds two others)
                let written = |v: &Value| {
                    let steps = v["steps"].as_array().unwrap();
                    steps.last().unwrap()["expression"].clone()
                };
                match run(
                    &mut s,
                    "query.apply_step",
                    json!({"expression": m, "step": settings}),
                ) {
                    Ok(again) if written(&again) == written(&v) => {}
                    Ok(again) => wrong(format!(
                        "read back as {settings}: {}\nnot {}",
                        written(&again),
                        written(&v)
                    )),
                    Err(e) => wrong(format!("read back as {settings}: {e}")),
                }
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} of them:\n{}",
        failed.len(),
        failed.join("\n\n")
    );
}

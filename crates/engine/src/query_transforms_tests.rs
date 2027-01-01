//! `query.apply_step`'s row, column, text, number and date kinds (`query_transforms.rs`): each
//! step evaluates in `query.preview` to the table its M function describes; dates filter as
//! `#date` / `#datetime` literals and previews give a date/time column's M type.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const SALES: &str = "let\n    Source = #table(type table [Product = text, Qty = Int64.Type, City = text], {{\"Bike\", 2, \"Paris\"}, {\"Car\", 1, \"Lyon\"}, {\"Pen\", 9, \"Paris\"}}),\n    Kept = Table.SelectRows(Source, each [Qty] > 0)\nin\n    Kept";

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": SALES}));
    s
}

/// Adds `step` after the last step of Sales and previews the result.
fn step_preview(s: &mut Session, step: Value) -> (Value, Value) {
    let v = run(s, "query.apply_step", json!({"name": "Sales", "step": step}));
    let p = run(
        s,
        "query.preview",
        json!({"expression": v["expression"], "limit": 10}),
    );
    (v, p)
}

fn column(p: &Value, name: &str) -> Vec<Value> {
    let at = p["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no column {name}: {p}"));
    p["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[at].clone())
        .collect()
}

#[test]
fn row_column_and_value_transforms_evaluate() {
    let mut s = session();
    let (v, p) = step_preview(&mut s, json!({"kind": "remove_top_rows", "count": 1}));
    assert_eq!(v["step"], "Removed Top Rows");
    assert_eq!(v["kind"], "remove_top_rows");
    assert_eq!(p["row_count"], 2);
    let (_, p) = step_preview(&mut s, json!({"kind": "keep_range", "first": 2, "count": 1}));
    assert_eq!(column(&p, "Product"), [json!("Car")]);
    let (_, p) = step_preview(&mut s, json!({"kind": "reverse_rows"}));
    assert_eq!(column(&p, "Qty"), [json!(9), json!(1), json!(2)]);
    let (_, p) = step_preview(&mut s, json!({"kind": "add_index", "start": 1}));
    assert_eq!(column(&p, "Index"), [json!(1), json!(2), json!(3)]);
    let (v, p) = step_preview(&mut s, json!({"kind": "duplicate_column", "column": "City"}));
    assert_eq!(v["step"], "Duplicated Column");
    assert_eq!(column(&p, "City - Copy")[1], json!("Lyon"));
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "merge_columns", "columns": ["Product", "City"], "delimiter": " @ "}),
    );
    assert_eq!(column(&p, "Merged")[0], json!("Bike @ Paris"));
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "conditional_column", "name": "Size", "rules": [
            {"column": "Qty", "op": "greater", "value": 5, "output": "big"}], "otherwise": "small"}),
    );
    assert_eq!(column(&p, "Size"), [json!("small"), json!("small"), json!("big")]);
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "conditional_column", "name": "Named", "rules": [
            {"column": "City", "op": "contains", "value": {"column": "City"}, "output": {"column": "Product"}}],
            "otherwise": {"column": "City"}}),
    );
    assert_eq!(column(&p, "Named"), column(&p, "Product"));
    let (v, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "upper", "columns": ["City"]}),
    );
    assert_eq!(v["step"], "Uppercased Text");
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("Table.TransformColumns(Kept,{{\"City\", Text.Upper, type text}})"),
        "{v}"
    );
    assert_eq!(column(&p, "City")[1], json!("LYON"));
    let (v, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "first_chars", "count": 2, "columns": ["Product"], "add": true}),
    );
    assert_eq!(v["step"], "Inserted First Characters");
    assert_eq!(column(&p, "First Characters")[0], json!("Bi"));
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "multiply", "number": 10, "columns": ["Qty"]}),
    );
    assert_eq!(column(&p, "Qty")[2], json!(90));
    let (_, p) = step_preview(&mut s, json!({"kind": "fill_up", "columns": ["City"]}));
    assert_eq!(p["row_count"], 3);
    for bad in [
        json!({"kind": "remove_top_rows"}),
        json!({"kind": "remove_top_rows", "count": 0}),
        json!({"kind": "keep_range", "count": -1}),
        json!({"kind": "fill_down", "columns": []}),
        json!({"kind": "merge_columns", "columns": ["City"]}),
        json!({"kind": "conditional_column", "rules": []}),
        json!({"kind": "conditional_column", "rules": [{"column": "Qty", "op": "bad", "output": 1}]}),
        json!({"kind": "column_op", "op": "prefix", "columns": ["City"]}),
        json!({"kind": "column_op", "op": "upper", "columns": ["City", "Product"], "add": true}),
        json!({"kind": "column_op", "op": "nope", "columns": ["City"]}),
        json!({"kind": "column_op", "op": "divide", "number": 0, "columns": ["Qty"]}),
        json!({"kind": "column_op", "op": "round", "count": 99, "columns": ["Qty"]}),
        json!({"kind": "reverse_rows", "extra": 1}),
    ] {
        assert!(
            s.execute("query.apply_step", &json!({"name": "Sales", "step": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn dates_filter_as_date_literals_and_previews_say_the_date_kind() {
    let mut s = session();
    let m = "let Source = #table(type table [Day = date, At = datetime], {{#date(2024, 1, 31), #datetime(2024, 1, 31, 0, 0, 0)}, {#date(2024, 2, 1), #datetime(2024, 2, 1, 8, 30, 0)}}) in Source";
    let p = run(&mut s, "query.preview", json!({"expression": m, "limit": 10}));
    assert_eq!(p["columns"][0]["date_kind"], "date", "{p}");
    assert_eq!(p["columns"][1]["date_kind"], "datetime", "{p}");
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_values", "column": "Day", "values": [{"date": "2024-02-01"}]}}),
    );
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("[Day] = #date(2024, 2, 1)"),
        "{v}"
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": v["expression"], "limit": 10}),
    );
    assert_eq!(p["row_count"], 1);
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_rows", "column": "At", "op": "greater", "value": {"datetime": "2024-01-31T00:00:00"}}}),
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": v["expression"], "limit": 10}),
    );
    assert_eq!(p["row_count"], 1);
    assert!(
        s.execute(
            "query.apply_step",
            &json!({"expression": m, "step": {"kind": "filter_values", "column": "Day", "values": [{"date": "2024-02-30"}]}})
        )
        .is_err()
    );
}

#[test]
fn duration_columns_keep_their_m_type_and_filters_write_duration_literals() {
    let mut s = session();
    let m = "let Source = #table(type table [D = duration], {{#duration(1, 12, 0, 0)}, {#duration(0, 6, 0, 0)}, {#duration(3, 0, 0, 0)}}) in Source";
    let p = run(&mut s, "query.preview", json!({"expression": m, "limit": 10}));
    assert_eq!(p["columns"][0]["data_type"], "double", "{p}");
    assert_eq!(p["columns"][0]["date_kind"], "duration", "{p}");
    // the number filter the editor writes on such a column becomes a duration comparison
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_rows", "column": "D", "op": "greater_or_equal", "value": 1.5}}),
    );
    let text = v["expression"].as_str().unwrap();
    assert!(text.contains("[D] >= #duration(1, 12, 0, 0)"), "{text}");
    let p = run(&mut s, "query.preview", json!({"expression": text, "limit": 10}));
    assert_eq!(p["row_count"], 2, "{p}");
    // the step's settings read back as the days the editor typed
    let st = run(&mut s, "query.steps", json!({"expression": text}));
    assert_eq!(st["steps"][1]["settings"]["value"], 1.5, "{st}");
    // the histogram range, still a number range from `query.profile`
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_rows", "column": "D", "op": "greater_or_equal", "value": 0.5, "and": {"op": "less", "value": 3.0}}}),
    );
    let text = v["expression"].as_str().unwrap();
    assert!(text.contains("#duration(0, 12, 0, 0)"), "{text}");
    assert!(text.contains("#duration(3, 0, 0, 0)"), "{text}");
    let p = run(&mut s, "query.preview", json!({"expression": text, "limit": 10}));
    assert_eq!(p["row_count"], 1, "{p}");
    // the value list of the filter menu compares durations too
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_values", "column": "D", "values": [0.25, 3.0]}}),
    );
    let text = v["expression"].as_str().unwrap();
    assert!(text.contains("[D] = #duration(0, 6, 0, 0)"), "{text}");
    let p = run(&mut s, "query.preview", json!({"expression": text, "limit": 10}));
    assert_eq!(p["row_count"], 2, "{p}");
    // the settings gear rewrites the step from the same days
    let edited = run(
        &mut s,
        "query.edit_step",
        json!({"expression": text, "step": "Filtered Rows", "settings": {"kind": "filter_values", "column": "D", "values": [1.5], "exclude": false}}),
    );
    let edited = edited["expression"].as_str().unwrap();
    assert!(edited.contains("[D] = #duration(1, 12, 0, 0)"), "{edited}");
    // an explicit duration value is written as it is given
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "filter_rows", "column": "D", "op": "less", "value": {"duration": 0.5}}}),
    );
    let text = v["expression"].as_str().unwrap();
    assert!(text.contains("[D] < #duration(0, 12, 0, 0)"), "{text}");
}

/// Each transform that asks values reads back from its step as the settings that wrote it, and
/// the gear's new settings write the step anew over the step it read.
#[test]
fn step_settings_read_back_and_rewrite_the_step() {
    let mut s = session();
    let cases = [
        json!({"kind": "filter_rows", "column": "City", "op": "equals", "value": "Paris"}),
        json!({"kind": "filter_rows", "column": "Qty", "op": "greater_or_equal", "value": 2.0}),
        json!({"kind": "filter_rows", "column": "City", "op": "not_contains", "value": "y"}),
        json!({"kind": "filter_rows", "column": "City", "op": "is_null"}),
        json!({"kind": "filter_rows", "column": "City", "op": "equals", "value": {"date": "2024-01-31"}}),
        json!({"kind": "replace_values", "columns": ["City"], "find": "Paris", "replace": "Lutèce"}),
        json!({"kind": "group_by", "keys": ["City"], "aggregations": [
            {"name": "Count", "op": "count"}, {"name": "Total", "op": "sum", "column": "Qty"}]}),
        json!({"kind": "merge", "other": "Sales", "keys": ["City"], "other_keys": ["City"],
            "join": "inner", "column": "Other"}),
        json!({"kind": "split_column", "column": "City", "delimiter": "a", "parts": 3}),
        json!({"kind": "remove_top_rows", "count": 2}),
        json!({"kind": "remove_bottom_rows", "count": 1}),
        json!({"kind": "keep_top_rows", "count": 5}),
        json!({"kind": "keep_bottom_rows", "count": 5}),
        json!({"kind": "keep_range", "first": 2, "count": 4}),
        json!({"kind": "remove_alternate_rows", "first": 2, "remove": 1, "keep": 3}),
        json!({"kind": "replace_errors", "columns": ["Qty", "City"], "value": 0.0}),
        json!({"kind": "add_index", "name": "Index", "start": 1, "step": 2}),
        json!({"kind": "merge_columns", "columns": ["Product", "City"], "delimiter": "-", "name": "M", "add": false}),
        json!({"kind": "merge_columns", "columns": ["Product", "City"], "delimiter": " ", "name": "M", "add": true}),
        json!({"kind": "conditional_column", "name": "Size", "rules": [
            {"column": "Qty", "op": "greater", "value": 5.0, "output": "big"},
            {"column": "City", "op": "is_null", "output": null}], "otherwise": "small"}),
        json!({"kind": "conditional_column", "name": "Most", "rules": [
            {"column": "Qty", "op": "less", "value": {"column": "Limit, or not"}, "output": {"column": "Qty"}},
            {"column": "City", "op": "begins_with", "value": {"column": "Product"}, "output": "x"}],
            "otherwise": {"column": "City"}}),
        json!({"kind": "column_op", "op": "prefix", "text": "x-", "columns": ["City", "Product"], "add": false}),
        json!({"kind": "column_op", "op": "suffix", "text": "!", "columns": ["City"], "add": true, "name": "S"}),
        json!({"kind": "column_op", "op": "first_chars", "count": 2, "columns": ["City"], "add": false}),
        json!({"kind": "column_op", "op": "text_range", "start": 1, "count": 2, "columns": ["City"], "add": false}),
        json!({"kind": "column_op", "op": "before_delimiter", "text": ",", "columns": ["City"], "add": true, "name": "B"}),
        json!({"kind": "column_op", "op": "round", "count": 2, "columns": ["Qty"], "add": false}),
        json!({"kind": "column_op", "op": "multiply", "number": 1.5, "columns": ["Qty"], "add": false}),
        json!({"kind": "column_op", "op": "subtract", "number": -3.0, "columns": ["Qty"], "add": true, "name": "D"}),
        json!({"kind": "keep_columns", "columns": ["City", "Qty"]}),
        json!({"kind": "filter_values", "column": "City", "values": ["Paris", null], "exclude": false}),
        json!({"kind": "filter_values", "column": "Qty", "values": [1.0, 2.0], "exclude": true}),
        json!({"kind": "column_op", "op": "is_even", "columns": ["Qty"], "add": true, "name": "Even"}),
        json!({"kind": "add_column", "name": "Twice", "formula": "[Qty] + [Qty]"}),
        json!({"kind": "add_column", "name": "Label", "formula": "Text.Upper([City]) & \"!\"", "type": "text"}),
    ];
    for step in cases {
        let v = run(&mut s, "query.apply_step", json!({"name": "Sales", "step": step}));
        let added = v["steps"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(added["settings"], step, "{}", added["expression"]);
    }
    // steps BIcraft has no settings for: edited as M
    let v = run(&mut s, "query.steps", json!({"name": "Sales"}));
    assert_eq!(v["steps"][0]["settings"], Value::Null);
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "column_op", "op": "upper", "columns": ["City"]}}),
    );
    assert_eq!(v["steps"][2]["settings"], Value::Null);
    // the gear: Kept's filter becomes another, still reading Source; the next step follows
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "remove_top_rows", "count": 1}}),
    );
    let m = v["expression"].clone();
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"expression": m, "step": "Kept", "settings": {"kind": "filter_rows", "column": "City", "op": "equals", "value": "Paris"}}),
    );
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("Kept = Table.SelectRows(Source, each [City] = \"Paris\")"),
        "{v}"
    );
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(p["row_count"], 1, "Paris twice, then the top row removed");
    for bad in [
        json!({"expression": m, "step": "Kept", "settings": {"kind": "nope"}}),
        json!({"expression": m, "step": "Kept", "settings": {"kind": "remove_top_rows", "count": 1}, "formula": "1"}),
        json!({"expression": m, "step": "Source", "settings": {"kind": "remove_top_rows", "count": 1}}),
    ] {
        assert!(s.execute("query.edit_step", &bad).is_err(), "{bad}");
    }
}

#[test]
fn previews_read_the_other_queries_drafts() {
    let mut s = session();
    // the model's Sales, then the editor's draft of it
    let m = "let Source = Table.RowCount(Sales) in #table({\"n\"}, {{Source}})";
    let p = run(&mut s, "query.preview", json!({"expression": m}));
    assert_eq!(p["rows"], json!([[3]]));
    let draft = "let Source = #table({\"Product\"}, {{\"Bike\"}}) in Source";
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "queries": [{"name": "Sales", "expression": draft}]}),
    );
    assert_eq!(p["rows"], json!([[1]]));
    // a new query of the editor, not in the model yet
    let q = "let Source = Query1 in Source";
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": q, "queries": [{"name": "Query1", "expression": draft}]}),
    );
    assert_eq!(p["rows"], json!([["Bike"]]));
    let p = run(
        &mut s,
        "query.profile",
        json!({"expression": q, "queries": [{"name": "Query1", "expression": draft}]}),
    );
    assert_eq!(p["rows"], 1);
    for bad in [
        json!({"expression": m, "queries": "Sales"}),
        json!({"expression": m, "queries": [{"name": "Sales"}]}),
        json!({"expression": m, "queries": [{"name": "Sales", "expression": draft, "x": 1}]}),
    ] {
        assert!(s.execute("query.preview", &bad).is_err(), "{bad}");
    }
}

#[test]
fn number_date_duration_and_text_operations_evaluate_and_read_back() {
    let mut s = session();
    let (v, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "integer_divide", "number": 2, "columns": ["Qty"]}),
    );
    assert_eq!(v["step"], "Integer-Divided Column");
    assert_eq!(column(&p, "Qty"), [json!(1), json!(0), json!(4)]);
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "is_odd", "columns": ["Qty"], "add": true}),
    );
    assert_eq!(column(&p, "Is Odd"), [json!(false), json!(true), json!(true)]);
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "factorial", "columns": ["Qty"], "add": true, "name": "F"}),
    );
    assert_eq!(column(&p, "F")[0], json!(2));
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "column_op", "op": "between_delimiters", "text": "B", "end": "e",
            "columns": ["Product"], "add": true}),
    );
    assert_eq!(column(&p, "Text Between Delimiters")[0], json!("ik"));
    // the gear reads the operations with a value back
    for step in [
        json!({"kind": "column_op", "op": "integer_divide", "number": 2.0, "columns": ["Qty"], "add": false}),
        json!({"kind": "column_op", "op": "modulo", "number": 3.0, "columns": ["Qty"], "add": true, "name": "M"}),
        json!({"kind": "column_op", "op": "power", "number": 2.0, "columns": ["Qty"], "add": false}),
        json!({"kind": "column_op", "op": "between_delimiters", "text": "[", "end": "]",
            "columns": ["City"], "add": false}),
    ] {
        let v = run(&mut s, "query.apply_step", json!({"name": "Sales", "step": step}));
        let added = v["steps"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(added["settings"], step, "{}", added["expression"]);
    }
    for bad in [
        json!({"kind": "column_op", "op": "integer_divide", "number": 0, "columns": ["Qty"]}),
        json!({"kind": "column_op", "op": "modulo", "columns": ["Qty"]}),
        json!({"kind": "column_op", "op": "percent_of", "number": 0, "columns": ["Qty"]}),
        json!({"kind": "column_op", "op": "power", "number": "2", "columns": ["Qty"]}),
        json!({"kind": "column_op", "op": "between_delimiters", "text": "[", "columns": ["City"]}),
        json!({"kind": "column_op", "op": "between_delimiters", "text": "[", "end": 5, "columns": ["City"]}),
        json!({"kind": "column_op", "op": "age", "columns": []}),
    ] {
        assert!(
            s.execute("query.apply_step", &json!({"name": "Sales", "step": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

#[test]
fn statistics_steps_give_a_value_or_a_column() {
    let mut s = session();
    // Transform › Statistics: the query's value becomes the column's statistic
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "statistics", "op": "sum", "columns": ["Qty"]}}),
    );
    assert_eq!(v["step"], "Calculated Sum");
    assert_eq!(v["kind"], "statistics");
    let m = v["expression"].as_str().unwrap().to_string();
    assert!(m.contains("List.Sum(Kept[Qty])"), "{m}");
    // a value previews as one cell only when the caller asks for it
    assert!(s.execute("query.preview", &json!({"expression": m})).is_err());
    let p = run(&mut s, "query.preview", json!({"expression": m, "scalar": true}));
    assert_eq!(p["scalar"], true);
    assert_eq!(p["row_count"], 1);
    assert_eq!(number(&p["rows"][0][0]), 12.0);
    let table = run(&mut s, "query.preview", json!({"name": "Sales", "scalar": true}));
    assert_eq!(table["scalar"], false);
    // Qty is 2, 1, 9; City is Paris, Lyon, Paris
    for (op, column, want) in [
        ("min", "Qty", 1.0),
        ("max", "Qty", 9.0),
        ("median", "Qty", 2.0),
        ("average", "Qty", 4.0),
        ("count", "City", 3.0),
        ("count_distinct", "City", 2.0),
    ] {
        let v = run(
            &mut s,
            "query.apply_step",
            json!({"name": "Sales", "step": {"kind": "statistics", "op": op, "columns": [column]}}),
        );
        let p = run(
            &mut s,
            "query.preview",
            json!({"expression": v["expression"], "scalar": true}),
        );
        assert_eq!(number(&p["rows"][0][0]), want, "{op}: {}", v["expression"]);
    }
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "statistics", "op": "standard_deviation", "columns": ["Qty"]}}),
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": v["expression"], "scalar": true}),
    );
    // spread around the mean 4: wider than the smallest gap, narrower than the range
    let sd = number(&p["rows"][0][0]);
    assert!(sd > 2.0 && sd < 8.0, "{sd}");
    // Add column › Statistics: a value per row over the columns picked
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "add_index", "start": 10}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "statistics", "op": "max",
            "columns": ["Qty", "Index"], "add": true}}),
    );
    assert_eq!(v["step"], "Inserted Maximum");
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    let max: Vec<f64> = column(&p, "Maximum").iter().map(number).collect();
    assert_eq!(max, [10.0, 11.0, 12.0]);
    for bad in [
        json!({"kind": "statistics", "op": "sum", "columns": ["Qty", "Product"]}),
        json!({"kind": "statistics", "op": "sum", "columns": []}),
        json!({"kind": "statistics", "op": "mode", "columns": ["Qty"]}),
        json!({"kind": "statistics", "op": "sum", "columns": ["Qty"], "name": ""}),
        json!({"kind": "statistics", "columns": ["Qty"]}),
    ] {
        assert!(
            s.execute("query.apply_step", &json!({"name": "Sales", "step": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn parse_xml_reads_each_text_as_tables() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "let
    Source = #table(type table [X = text], {{\"<r><a>1</a></r>\"}})
in
    Source";
    run(&mut s, "table.import", json!({"name": "Docs", "m": m}));
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Docs", "step": {"kind": "column_op", "op": "parse_xml", "columns": ["X"]}}),
    );
    assert_eq!(v["step"], "Parsed XML");
    assert!(v["expression"].as_str().unwrap().contains("Xml.Tables"), "{v}");
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(column(&p, "X"), [json!("[Table]")]);
}

#[test]
fn parse_json_reads_each_text_as_a_value() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "let\n    Source = #table(type table [J = text], {{\"{\"\"a\"\": 1}\"}, {\"[1, 2]\"}})\nin\n    Source";
    run(&mut s, "table.import", json!({"name": "Docs", "m": m}));
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Docs", "step": {"kind": "column_op", "op": "parse_json", "columns": ["J"]}}),
    );
    assert_eq!(v["step"], "Parsed JSON");
    assert!(v["expression"].as_str().unwrap().contains("Json.Document"), "{v}");
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(column(&p, "J"), [json!("[Record]"), json!("[List]")]);
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Docs", "step": {"kind": "column_op", "op": "parse_json", "columns": ["J"], "add": true}}),
    );
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(column(&p, "J")[1], json!("[1, 2]"));
    assert_eq!(column(&p, "JSON"), [json!("[Record]"), json!("[List]")]);
}

/// Add column › Standard with several columns picked: each operation between the row's values in
/// the columns' order, a blank where one is.
#[test]
fn standard_over_several_columns_adds_a_column() {
    let mut s = session();
    let m = "#table(type table [A = number, B = number, C = number], {{7, 2, 10}, {9, null, 1}})";
    let add = |s: &mut Session, op: &str, columns: Value| {
        s.execute(
            "query.apply_step",
            &json!({"expression": m, "step": {"kind": "column_arithmetic", "op": op, "columns": columns}}),
        )
    };
    for (op, name, want) in [
        ("add", "Addition", 9.0),
        ("subtract", "Subtraction", 5.0),
        ("multiply", "Multiplication", 14.0),
        ("divide", "Division", 3.5),
        ("integer_divide", "Integer-Division", 3.0),
        ("modulo", "Modulo", 1.0),
        ("percentage", "Percentage", 0.14),
        ("percent_of", "Percent Of", 350.0),
    ] {
        let v = add(&mut s, op, json!(["A", "B"])).unwrap();
        let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
        let got = column(&p, name);
        assert!((got[0].as_f64().unwrap() - want).abs() < 1e-9, "{op}: {got:?}");
        assert_eq!(got[1], Value::Null, "{op}");
        // the gear opens it as the custom column it is
        let settings = &v["steps"][1]["settings"];
        assert_eq!(
            (&settings["kind"], &settings["name"]),
            (&json!("add_column"), &json!(name))
        );
    }
    let v = add(&mut s, "add", json!(["C", "A", "B"])).unwrap();
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(column(&p, "Addition")[0], json!(19));
    for (op, columns) in [
        ("divide", json!(["A", "B", "C"])),
        ("add", json!(["A"])),
        ("power", json!(["A", "B"])),
    ] {
        assert!(add(&mut s, op, columns).is_err(), "{op}");
    }
}

/// Invoke custom function: the functions among the queries with their parameters, and a column
/// calling one for each row with columns and values, read back by the settings gear.
#[test]
fn a_custom_function_is_invoked_as_a_column() {
    let mut s = session();
    for (name, m) in [
        (
            "Label it",
            "let\n    Source = (product as text, qty as nullable number, optional unit) => product & \" x\" & Text.From(qty) & (unit ?? \"\")\nin\n    Source",
        ),
        ("Two", "2"),
    ] {
        run(&mut s, "expression.add", json!({"name": name, "expression": m}));
    }
    let v = run(
        &mut s,
        "query.functions",
        json!({"queries": [{"name": "Broken", "expression": "let in"}, {"name": "Draft", "expression": "() => 1"}]}),
    );
    assert_eq!(
        v["functions"],
        json!([
            {"name": "Draft", "parameters": []},
            {"name": "Label it", "parameters": [
                {"name": "product", "type": "text", "nullable": false, "optional": false},
                {"name": "qty", "type": "number", "nullable": true, "optional": false},
                {"name": "unit", "type": "any", "nullable": true, "optional": true}]}
        ])
    );
    let step = json!({"kind": "invoke_function", "function": "Label it", "name": "Label",
        "arguments": [{"column": "Product"}, {"column": "Qty"}, {"value": " pcs"}]});
    let (v, p) = step_preview(&mut s, step.clone());
    assert_eq!(v["step"], "Invoked Custom Function");
    assert_eq!(
        column(&p, "Label")[..2],
        [json!("Bike x2 pcs"), json!("Car x1 pcs")]
    );
    assert_eq!(v["steps"].as_array().unwrap().last().unwrap()["settings"], step);
    for bad in [
        json!({"kind": "invoke_function", "function": "", "arguments": []}),
        json!({"kind": "invoke_function", "function": "F", "arguments": [{"column": "A", "value": 1}]}),
        json!({"kind": "invoke_function", "function": "F", "arguments": "A"}),
    ] {
        assert!(
            s.execute("query.apply_step", &json!({"name": "Sales", "step": bad}))
                .is_err(),
            "{bad}"
        );
    }
    // a function of the library is a formula, not a query to invoke
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "add_column", "name": "X", "formula": "Text.Remove([City], \"a\")"}}),
    );
    assert_eq!(
        v["steps"].as_array().unwrap().last().unwrap()["settings"]["kind"],
        "add_column"
    );
}

#[test]
fn a_list_a_count_and_operations_between_columns_preview() {
    let mut s = session();
    let value = |s: &mut Session, step: Value| {
        let v = run(s, "query.apply_step", json!({"name": "Sales", "step": step}));
        let p = json!({"expression": v["expression"], "limit": 2, "scalar": true});
        (v, run(s, "query.preview", p))
    };
    let (_, p) = value(&mut s, json!({"kind": "count_rows"}));
    assert_eq!(p["rows"], json!([[3]]));
    // a list previews as a column of its first values, not as one `[List]`
    let (v, p) = value(&mut s, json!({"kind": "to_list", "column": "City"}));
    assert_eq!(v["step"], "City");
    assert_eq!(p["rows"], json!([["Paris"], ["Lyon"]]), "{p}");
    assert_eq!(p["truncated"], true);
    let (_, p) = step_preview(
        &mut s,
        json!({"kind": "calculate", "op": "multiply", "columns": ["Qty", "Qty"], "name": "Square"}),
    );
    assert_eq!(column(&p, "Square"), [json!(4), json!(1), json!(81)]);
    for bad in [
        json!({"kind": "to_list"}),
        json!({"kind": "split_length", "column": "City", "length": 0}),
        json!({"kind": "split_positions", "column": "City", "positions": []}),
        json!({"kind": "split_positions", "column": "City", "positions": [4, 2]}),
        json!({"kind": "split_positions", "column": "City", "positions": [0, -1]}),
        json!({"kind": "split_transition", "column": "City", "transition": "up"}),
        json!({"kind": "split_length", "column": "City", "length": 1, "parts": 100000}),
        json!({"kind": "calculate", "op": "power", "columns": ["Qty", "Qty"]}),
        json!({"kind": "calculate", "op": "divide", "columns": ["Qty"]}),
        json!({"kind": "invoke_function", "function": ""}),
        json!({"kind": "invoke_function", "function": "F", "args": [{"column": "Qty", "value": 1}]}),
        json!({"kind": "invoke_function", "function": "F", "args": [{}]}),
    ] {
        let p = json!({"name": "Sales", "step": bad});
        assert!(s.execute("query.apply_step", &p).is_err(), "{bad}");
    }
}

#[test]
fn an_invoked_function_query_reads_the_rows_columns() {
    let mut s = session();
    run(
        &mut s,
        "expression.add",
        json!({"name": "Label of", "expression": "(city as text, optional mark) => city & \"/\" & mark"}),
    );
    let list = run(&mut s, "query.list", json!({}));
    let of = |n: &str| {
        let q = list["queries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|q| q["name"] == n);
        q.unwrap()["function_parameters"].clone()
    };
    assert_eq!(
        of("Label of"),
        json!([{"name": "city", "type": "text"}, {"name": "mark", "type": "any"}])
    );
    assert_eq!(of("Sales"), Value::Null);
    let (v, p) = step_preview(
        &mut s,
        json!({"kind": "invoke_function", "function": "Label of", "name": "Label",
            "args": [{"column": "City"}, {"value": "x"}]}),
    );
    assert_eq!(v["step"], "Invoked Custom Function");
    assert_eq!(column(&p, "Label")[1], json!("Lyon/x"));
}

#[test]
fn types_are_detected_from_the_values_of_the_columns_asked() {
    let mut s = session();
    let m = "let Source = #table({\"N\", \"X\", \"D\", \"T\", \"In\"}, {{\"1\", \"1.5\", \"2024-01-31\", \"a\", [a = 1]}, {\"2\", \"3\", \"2024-02-01\", \"4\", null}}), Next = Table.RemoveColumns(Source, {\"N\"}) in Next";
    let v = run(
        &mut s,
        "query.detect_types",
        json!({"expression": m, "step": "Source"}),
    );
    assert_eq!(
        v["columns"],
        json!([{"column": "N", "type": "whole"}, {"column": "X", "type": "decimal"},
            {"column": "D", "type": "date"}, {"column": "T", "type": "text"}]),
        "{v}"
    );
    // a column of records has no type to give
    assert_eq!(v["left_out"], json!(["In"]));
    // the step it answers is one query.apply_step takes
    let e = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "after": "Source", "step": v["change_type"]}),
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": e["expression"], "step": e["step"]}),
    );
    assert_eq!(p["columns"][0]["data_type"], "int64", "{p}");
    let one = run(
        &mut s,
        "query.detect_types",
        json!({"expression": m, "columns": ["X"]}),
    );
    assert_eq!(one["columns"], json!([{"column": "X", "type": "decimal"}]));
    for bad in [
        json!({"expression": m, "columns": ["N"]}),
        json!({"expression": "1"}),
        json!({"expression": m, "columns": []}),
    ] {
        assert!(s.execute("query.detect_types", &bad).is_err(), "{bad}");
    }
}

#[test]
fn a_column_becomes_a_new_query_named_after_it() {
    let mut s = session();
    let p = json!({"kind": "column", "of": "Sales", "column": "City", "step": "Source"});
    let v = run(&mut s, "query.new", p);
    assert_eq!(v["name"], "City");
    let m = v["expression"].as_str().unwrap();
    // the steps up to the one shown only
    assert!(!m.contains("Kept"), "{m}");
    let p = run(&mut s, "query.preview", json!({"expression": m, "scalar": true}));
    assert_eq!(p["rows"], json!([["Paris"], ["Lyon"], ["Paris"]]));
    let v = run(
        &mut s,
        "query.new",
        json!({"kind": "column", "of": "Sales", "column": "City", "names": ["Sales", "city"]}),
    );
    assert_eq!(v["name"], "City (2)");
    for bad in [
        json!({"kind": "column", "of": "Sales"}),
        json!({"kind": "column", "of": "Sales", "column": "City", "step": "Nope"}),
        json!({"kind": "duplicate", "of": "Sales", "column": "City"}),
    ] {
        assert!(s.execute("query.new", &bad).is_err(), "{bad}");
    }
}

/// The start and the end of an hour or a day have the type of the column they are read from, in place or
/// as a new column, and the step's settings are read back.
#[test]
fn the_start_of_an_hour_has_the_type_of_its_column() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "#table(type table [T = time, D = date, W = datetime], \
             {{#time(9, 45, 0), #date(2024, 3, 5), #datetime(2024, 3, 5, 9, 45, 0)}})";
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    for (op, column, ty) in [
        ("start_of_hour", "T", "time"),
        ("end_of_hour", "T", "time"),
        ("start_of_hour", "W", "datetime"),
        ("start_of_day", "D", "date"),
        ("end_of_day", "W", "datetime"),
    ] {
        for add in [false, true] {
            let mut step = json!({"kind": "column_op", "op": op, "columns": [column]});
            if add {
                step["add"] = json!(true);
                step["name"] = json!("New");
            }
            let (v, p) = step_preview(&mut s, step);
            let name = if add { "New" } else { column };
            let columns = p["columns"].as_array().unwrap();
            let c = columns.iter().find(|c| c["name"] == name).unwrap();
            assert_eq!(c["date_kind"], ty, "{op} {column}: {c} {v}");
            if add {
                let steps = run(&mut s, "query.steps", json!({"expression": v["expression"]}));
                let last = steps["steps"].as_array().unwrap().last().unwrap();
                assert_eq!(last["settings"]["op"], op, "{last}");
            }
        }
    }
    let several = json!({"kind": "column_op", "op": "start_of_hour", "columns": ["T", "W"]});
    let e = s
        .execute("query.apply_step", &json!({"name": "Sales", "step": several}))
        .unwrap_err();
    assert!(e.contains("several types"), "{e}");
}

//! The Power Query editor's commands (`query_steps.rs`): the queries listed, steps read, added,
//! edited and removed on drafts without touching the model, the preview at a step, and Close &
//! Apply writing the queries back and reloading their tables as one undo step.

use serde_json::{Value, json};

use super::*;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The Sales table's query, with a comment and spacing of its own.
const SALES: &str = "let\n    // typed in\n    Source = #table(type table [Product = text, Qty = Int64.Type, City = text], {{\"Bike\", 2, \"Paris\"}, {\"Car\", 1, \"Lyon\"}, {\"Pen\", 9, \"Paris\"}}),\n    Kept   = Table.SelectRows(Source, each [Qty] > 0)\nin\n    Kept";

/// A model with table Sales (its partition renamed) and shared query Cities.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": SALES}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Cities", "expression": "#table(type table [City = text, Country = text], {{\"Paris\", \"FR\"}, {\"Lyon\", \"FR\"}})"}),
    );
    if let Some(t) = s
        .model
        .as_mut()
        .and_then(|m| m.tables.iter_mut().find(|t| t.name == "Sales"))
        && let Some(p) = t.partitions.first_mut()
    {
        p.name = "Sales-main".into();
    }
    s
}

fn partition_text(s: &Session, table: &str) -> String {
    s.model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == table))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap_or_default()
}

fn columns(s: &Session, table: &str) -> Vec<String> {
    s.model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == table))
        .map(|t| {
            t.columns
                .iter()
                .filter(|c| !c.is_row_number())
                .map(|c| c.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

fn step_names(v: &Value) -> Vec<String> {
    v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn list_shows_tables_and_shared_queries_with_their_m() {
    let mut s = session();
    let v = run(&mut s, "query.list", json!({}));
    let q = v["queries"].as_array().unwrap();
    assert_eq!(q.len(), 2);
    assert_eq!(q[0]["name"], "Sales");
    assert_eq!(q[0]["source"], "table");
    assert_eq!(q[0]["partition"], "Sales-main");
    assert_eq!(q[0]["expression"], SALES);
    assert_eq!(q[1]["name"], "Cities");
    assert_eq!(q[1]["source"], "query");
}

#[test]
fn steps_of_a_query_by_name_or_text() {
    let mut s = session();
    let v = run(&mut s, "query.steps", json!({"name": "Sales"}));
    assert_eq!(step_names(&v), ["Source", "Kept"]);
    assert_eq!(v["result_step"], "Kept");
    assert_eq!(v["steps"][1]["function"], "Table.SelectRows");
    assert_eq!(v["source"], "table");
    let v = run(&mut s, "query.steps", json!({"name": "Cities"}));
    assert_eq!(step_names(&v), ["Source"]);
    assert_eq!(v["is_let"], false);
    assert!(
        s.execute("query.steps", &json!({"expression": "let A = in A"}))
            .is_err()
    );
}

#[test]
fn steps_are_added_on_the_draft_and_the_model_is_untouched() {
    let mut s = session();
    let before = s.revision;
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "filter_rows", "column": "City", "op": "equals", "value": "Paris"}}),
    );
    assert_eq!(v["step"], "Filtered Rows");
    assert_eq!(v["kind"], "filter_rows");
    let m = v["expression"].as_str().unwrap().to_string();
    assert!(m.starts_with("let\n    // typed in\n    Source = #table("), "{m}");
    assert!(m.contains("    Kept   = Table.SelectRows(Source, each [Qty] > 0),\n    #\"Filtered Rows\" = Table.SelectRows(Kept, each [City] = \"Paris\")\nin\n    #\"Filtered Rows\""), "{m}");
    assert_eq!(partition_text(&s, "Sales"), SALES);
    assert_eq!(s.revision, before, "a step on a draft is read-only");
    // the next transforms chain on the draft
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": m, "step": {"kind": "remove_columns", "columns": ["City"]}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "rename_columns", "renames": [{"column": "Qty", "new_name": "Quantity"}]}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "change_type", "columns": [{"column": "Quantity", "type": "decimal"}]}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "sort", "columns": [{"column": "Quantity", "descending": true}]}}),
    );
    assert_eq!(
        step_names(&v),
        [
            "Source",
            "Kept",
            "Filtered Rows",
            "Removed Columns",
            "Renamed Columns",
            "Changed Type",
            "Sorted Rows"
        ]
    );
    // the preview at each step
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": v["expression"], "step": "Kept"}),
    );
    assert_eq!(p["row_count"], 3);
    assert_eq!(p["step"], "Kept");
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    let cols: Vec<&str> = p["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(cols, ["Product", "Quantity"]);
    assert_eq!(p["rows"], json!([["Pen", 9], ["Bike", 2]]));
    assert!(
        s.execute(
            "query.preview",
            &json!({"expression": v["expression"], "step": "Nope"})
        )
        .is_err()
    );
}

#[test]
fn group_merge_append_and_promote_evaluate() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "merge", "other": "Cities", "keys": ["City"], "other_keys": ["City"]}}),
    );
    // the merge's table column previews as [Table]
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(p["rows"][0], json!(["Bike", 2, "Paris", "[Table]"]), "{p}");
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "expand", "column": "Cities", "columns": ["Country"]}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "group_by", "keys": ["Cities.Country"],
            "aggregations": [{"name": "Total", "op": "sum", "column": "Qty"}, {"name": "Rows", "op": "count"}]}}),
    );
    assert_eq!(
        step_names(&v)[2..],
        ["Merged Queries", "Expanded Cities", "Grouped Rows"]
    );
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(p["rows"], json!([["FR", 12, 3]]));
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "append", "others": ["Sales"]}, "after": "Source"}),
    );
    // inserted after Source: Kept now reads the new step
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("Kept   = Table.SelectRows(#\"Appended Query\", each [Qty] > 0)")
    );
    let raw = "let Source = #table({\"Column1\"}, {{\"Name\"}, {\"x\"}}) in Source";
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": raw, "step": {"kind": "promote_headers"}}),
    );
    let p = run(&mut s, "query.preview", json!({"expression": v["expression"]}));
    assert_eq!(p["columns"][0]["name"], "Name");
}

#[test]
fn edit_rename_and_remove_steps() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"name": "Sales", "step": "Kept", "formula": "= Table.SelectRows(Source, each [Qty] > 5)"}),
    );
    assert_eq!(
        v["expression"],
        SALES.replace("each [Qty] > 0)", "each [Qty] > 5)")
    );
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"expression": v["expression"], "step": "Source", "new_name": "Typed in"}),
    );
    assert_eq!(step_names(&v), ["Typed in", "Kept"]);
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("Table.SelectRows(#\"Typed in\", each [Qty] > 5)")
    );
    let v = run(
        &mut s,
        "query.remove_step",
        json!({"expression": v["expression"], "step": "Kept"}),
    );
    assert_eq!(step_names(&v), ["Typed in"]);
    assert_eq!(v["result_step"], "Typed in");
    for bad in [
        json!({"name": "Sales", "step": "Kept"}),
        json!({"name": "Sales", "step": "Nope", "formula": "1"}),
        json!({"name": "Sales", "step": "Kept", "formula": "Table.SelectRows("}),
        json!({"name": "Sales", "step": "Kept", "new_name": "Source"}),
    ] {
        assert!(s.execute("query.edit_step", &bad).is_err(), "{bad}");
    }
    assert!(
        s.execute("query.remove_step", &json!({"name": "Sales", "step": "Source"}))
            .is_err()
    );
    for bad in [
        json!({"name": "Sales"}),
        json!({"name": "Sales", "step": {"kind": "explode"}}),
        json!({"name": "Sales", "step": {"kind": "filter_rows", "column": "City", "op": "contains", "value": 3}}),
        json!({"name": "Sales", "step": {"kind": "remove_columns", "columns": []}}),
        json!({"name": "Sales", "step": {"kind": "group_by", "keys": [], "aggregations": [{"name": "S", "op": "sum"}]}}),
        json!({"name": "Sales", "step": {"kind": "sort", "columns": [{"column": "Qty", "extra": 1}]}}),
        json!({"name": "Sales", "step": {"kind": "custom"}, "after": "Nope"}),
        json!({"name": "Nope", "step": {"kind": "custom"}}),
    ] {
        assert!(s.execute("query.apply_step", &bad).is_err(), "{bad}");
    }
}

#[test]
fn move_steps_and_delete_until_end() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "remove_columns", "columns": ["City"]}}),
    );
    let m = v["expression"].clone();
    assert_eq!(step_names(&v), ["Source", "Kept", "Removed Columns"]);
    // Move up and Move down say where each step goes
    let flags: Vec<(bool, bool)> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (x["move_up"] == true, x["move_down"] == true))
        .collect();
    assert_eq!(flags, [(false, false), (false, true), (true, false)]);
    let v = run(
        &mut s,
        "query.move_step",
        json!({"expression": m, "step": "Removed Columns", "to": "up"}),
    );
    assert_eq!(step_names(&v), ["Source", "Removed Columns", "Kept"]);
    assert_eq!(v["step"], "Removed Columns");
    assert_eq!(v["result_step"], "Kept");
    let text = v["expression"].as_str().unwrap();
    assert!(
        text.contains("Table.RemoveColumns(Source,")
            && text.contains("Table.SelectRows(#\"Removed Columns\","),
        "{text}"
    );
    let back = run(
        &mut s,
        "query.move_step",
        json!({"expression": v["expression"], "step": "Removed Columns", "to": 2}),
    );
    assert_eq!(back["expression"], m);
    // refused: Kept reads Source, the first step; past the ends; a bad `to`
    for bad in [
        json!({"expression": m, "step": "Kept", "to": "up"}),
        json!({"expression": m, "step": "Source", "to": "up"}),
        json!({"expression": m, "step": "Removed Columns", "to": "down"}),
        json!({"expression": m, "step": "Kept", "to": 9}),
        json!({"expression": m, "step": "Kept", "to": "left"}),
        json!({"expression": m, "step": "Kept"}),
    ] {
        assert!(s.execute("query.move_step", &bad).is_err(), "{bad}");
    }
    let e = s
        .execute(
            "query.move_step",
            &json!({"expression": m, "step": "Kept", "to": 0}),
        )
        .unwrap_err();
    assert!(e.contains("`Kept` reads `Source`"), "{e}");
    // Delete until end: Kept and the step after it, in one call
    let v = run(
        &mut s,
        "query.remove_step",
        json!({"expression": m, "step": "Kept", "until_end": true}),
    );
    assert_eq!(step_names(&v), ["Source"]);
    assert_eq!(v["result_step"], "Source");
    assert!(
        s.execute(
            "query.remove_step",
            &json!({"expression": m, "step": "Source", "until_end": true})
        )
        .is_err()
    );
    // nothing in the model changed
    assert_eq!(partition_text(&s, "Sales"), SALES);
}

#[test]
fn extract_previous_convert_to_parameter_and_create_function() {
    let mut s = session();
    // Extract previous on Kept: Source goes to Query1, which Sales then reads
    let v = run(
        &mut s,
        "query.extract_previous",
        json!({"name": "Sales", "step": "Kept"}),
    );
    assert_eq!(v["extracted"]["name"], "Query1");
    assert_eq!(step_names(&v), ["Source", "Kept"]);
    let rest = v["expression"].as_str().unwrap().to_string();
    assert!(rest.contains("Source = Query1,"), "{rest}");
    let head = v["extracted"]["expression"].as_str().unwrap().to_string();
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Query1", "expression": head}, {"name": "Sales", "expression": rest}],
            "loads": [{"name": "Query1", "load": false}]}),
    );
    assert_eq!(out["queries"][1]["rows"], 3, "{out}");
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "City"]);
    assert!(
        s.execute(
            "query.extract_previous",
            &json!({"name": "Sales", "step": "Source"})
        )
        .is_err()
    );
    // Convert to parameter and back
    let v = run(
        &mut s,
        "query.convert_parameter",
        json!({"expression": "let\n    Source = \"Paris\"\nin\n    Source", "to": "parameter"}),
    );
    let param = v["expression"].as_str().unwrap().to_string();
    assert_eq!(
        param,
        "\"Paris\" meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]"
    );
    let v = run(
        &mut s,
        "query.convert_parameter",
        json!({"expression": param, "to": "query"}),
    );
    assert_eq!(v["expression"], "\"Paris\"");
    for bad in [
        json!({"name": "Sales", "to": "parameter"}),
        json!({"name": "Sales", "to": "query"}),
        json!({"expression": "1", "to": "table"}),
    ] {
        assert!(s.execute("query.convert_parameter", &bad).is_err(), "{bad}");
    }
    // Create function: the parameter the query reads (a draft) becomes the function's
    let q =
        "let\n    Source = Query1,\n    Kept = Table.SelectRows(Source, each [City] = City)\nin\n    Kept";
    let v = run(
        &mut s,
        "query.create_function",
        json!({"expression": q, "queries": [{"name": "City", "expression": param}],
            "new_name": "Of city"}),
    );
    assert_eq!(v["name"], "Of city");
    assert_eq!(v["parameters"], json!(["City"]));
    assert_eq!(
        v["expression"],
        format!("let\n    Source = (City as text) => {q}\nin\n    Source")
    );
    // no parameter read: a function of no parameter, named as a new query
    let v = run(&mut s, "query.create_function", json!({"name": "Sales"}));
    assert_eq!(v["name"], "Query2");
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .starts_with("let\n    Source = () => let")
    );
    for bad in [
        json!({"expression": param}),
        json!({"expression": "(x) => x"}),
        json!({"name": "Sales", "new_name": "Query1"}),
    ] {
        assert!(s.execute("query.create_function", &bad).is_err(), "{bad}");
    }
}

#[test]
fn close_and_apply_writes_reloads_and_undoes_in_one_step() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "remove_columns", "columns": ["City"]}}),
    );
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"expression": v["expression"], "step": {"kind": "add_column", "name": "Double", "formula": "[Qty] * 2"}}),
    );
    let m = v["expression"].as_str().unwrap().to_string();
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": m}]}),
    );
    assert_eq!(out["refreshed"], true);
    assert_eq!(out["queries"][0]["reloaded"], true);
    assert_eq!(out["queries"][0]["rows"], 3);
    assert_eq!(partition_text(&s, "Sales"), m);
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "Double"]);
    let part = &s.model.as_ref().unwrap().tables[0].partitions[0];
    assert_eq!(part.name, "Sales-main", "the partition keeps its name");
    let rows = run(&mut s, "table.rows", json!({"table": "Sales"}));
    assert_eq!(rows["rows"][2], json!(["Pen", 9, 18]));
    // one undo step back to the table as it was
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(partition_text(&s, "Sales"), SALES);
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "City"]);
    // a query left as it was is skipped
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": SALES}]}),
    );
    assert_eq!(out["queries"], json!([]));
}

#[test]
fn close_and_apply_of_a_shared_query_reloads_its_users_and_new_queries_load() {
    let mut s = session();
    let merged = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "merge", "other": "Cities", "keys": ["City"], "other_keys": ["City"]}}),
    );
    let merged = run(
        &mut s,
        "query.apply_step",
        json!({"expression": merged["expression"], "step": {"kind": "expand", "column": "Cities", "columns": ["Country"], "prefix": false}}),
    );
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": merged["expression"]}]}),
    );
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "City", "Country"]);
    let cities =
        "#table(type table [City = text, Country = text], {{\"Paris\", \"France\"}, {\"Lyon\", \"France\"}})";
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [
            {"name": "Cities", "expression": cities},
            {"name": "Stock", "expression": "#table({\"Item\"}, {{\"Bike\"}})"}
        ]}),
    );
    let names: Vec<&str> = out["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Cities", "Stock", "Sales"], "{out}");
    let rows = run(&mut s, "table.rows", json!({"table": "Sales"}));
    assert_eq!(rows["rows"][0][3], "France");
    assert_eq!(columns(&s, "Stock"), ["Item"]);
    // all or nothing: a failing query leaves the model as it was
    let before = s.model.clone();
    let r = s.execute(
        "query.apply",
        &json!({"queries": [
            {"name": "Cities", "expression": "#table({\"City\"}, {{\"Nice\"}})"},
            {"name": "Sales", "expression": "let Source = Nope in Source"}
        ]}),
    );
    assert!(r.is_err());
    assert_eq!(s.model, before);
    for bad in [
        json!({}),
        json!({"queries": []}),
        json!({"queries": [{"name": "Sales"}]}),
        json!({"queries": [{"name": "Sales", "expression": " "}]}),
        json!({"queries": [{"name": "Sales", "expression": "1"}, {"name": "sales", "expression": "2"}]}),
        json!({"queries": [{"name": "Sales", "expression": "1", "x": 1}]}),
    ] {
        assert!(s.execute("query.apply", &bad).is_err(), "{bad}");
    }
}

#[test]
fn close_and_apply_without_refresh_writes_the_text_only() {
    let mut s = session();
    let m = SALES.replace("each [Qty] > 0)", "each [Qty] > 1)");
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": m}], "refresh": false}),
    );
    assert_eq!(out["queries"][0]["reloaded"], false);
    assert_eq!(partition_text(&s, "Sales"), m);
    assert_eq!(
        s.model.as_ref().unwrap().tables[0].partitions[0].name,
        "Sales-main"
    );
}

#[test]
fn filter_values_keeps_or_drops_the_values_ticked() {
    let mut s = session();
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "filter_values", "column": "City", "values": ["Lyon", null]}}),
    );
    assert_eq!(v["step"], "Filtered Rows");
    assert_eq!(v["kind"], "filter_values");
    assert!(
        v["expression"]
            .as_str()
            .unwrap()
            .contains("Table.SelectRows(Kept, each ([City] = \"Lyon\" or [City] = null))"),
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
        json!({"name": "Sales", "step": {"kind": "filter_values", "column": "Qty", "values": [9], "exclude": true}}),
    );
    assert!(v["expression"].as_str().unwrap().contains("each ([Qty] <> 9))"));
    for bad in [
        json!({"kind": "filter_values", "column": "City", "values": []}),
        json!({"kind": "filter_values", "column": "City"}),
        json!({"kind": "filter_values", "column": "City", "values": [[1]]}),
        json!({"kind": "filter_values", "values": ["a"]}),
        json!({"kind": "filter_values", "column": "City", "values": ["a"], "exclude": "yes"}),
    ] {
        assert!(
            s.execute("query.apply_step", &json!({"name": "Sales", "step": bad}))
                .is_err(),
            "{bad}"
        );
    }
}

#[test]
fn new_queries_are_blank_duplicates_or_references_with_the_editors_names() {
    let mut s = session();
    let before = s.model.clone();
    let v = run(&mut s, "query.new", json!({}));
    assert_eq!(v["name"], "Query1");
    assert_eq!(v["expression"], "let\n    Source = \"\"\nin\n    Source");
    let v = run(
        &mut s,
        "query.new",
        json!({"kind": "blank", "names": ["Sales", "query1"]}),
    );
    assert_eq!(v["name"], "Query2");
    let v = run(&mut s, "query.new", json!({"kind": "duplicate", "of": "Sales"}));
    assert_eq!(v["name"], "Sales (2)");
    assert_eq!(v["expression"], SALES);
    let v = run(
        &mut s,
        "query.new",
        json!({"kind": "duplicate", "of": "Sales", "expression": "let A = 1 in A", "names": ["Sales", "Sales (2)"]}),
    );
    assert_eq!(v["name"], "Sales (3)");
    assert_eq!(v["expression"], "let A = 1 in A");
    let v = run(
        &mut s,
        "query.new",
        json!({"kind": "reference", "of": "Order Lines"}),
    );
    assert_eq!(v["name"], "Order Lines (2)");
    assert_eq!(
        v["expression"],
        "let\n    Source = #\"Order Lines\"\nin\n    Source"
    );
    assert_eq!(s.model, before, "nothing in the model changes");
    for bad in [
        json!({"kind": "explode"}),
        json!({"kind": "duplicate"}),
        json!({"kind": "duplicate", "of": "Nope"}),
        json!({"kind": "duplicate", "of": "Sales", "expression": "let A = in A"}),
        json!({"kind": "reference", "of": "Sales", "expression": "1"}),
        json!({"kind": "blank", "of": "Sales"}),
        json!({"names": "Sales"}),
        json!({"x": 1}),
    ] {
        assert!(s.execute("query.new", &bad).is_err(), "{bad}");
    }
}

#[test]
fn rename_follows_in_the_drafts_and_close_and_apply_renames_and_deletes_in_one_undo_step() {
    let mut s = session();
    let merged = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "merge", "other": "Cities", "keys": ["City"], "other_keys": ["City"]}}),
    );
    let merged = run(
        &mut s,
        "query.apply_step",
        json!({"expression": merged["expression"], "step": {"kind": "expand", "column": "Cities", "columns": ["Country"], "prefix": false}}),
    );
    let drafts = json!([
        {"name": "Sales", "expression": merged["expression"]},
        {"name": "Cities", "expression": "#table({\"City\"}, {{\"Paris\"}})"},
    ]);
    let v = run(
        &mut s,
        "query.rename",
        json!({"name": "Cities", "new_name": "Towns List", "queries": drafts}),
    );
    assert_eq!(v["name"], "Towns List");
    let q = v["queries"].as_array().unwrap();
    assert_eq!(q.len(), 1, "{v}");
    assert_eq!(q[0]["name"], "Sales");
    let sales = q[0]["expression"].as_str().unwrap().to_string();
    assert!(sales.contains("#\"Towns List\""), "{sales}");
    for bad in [
        json!({"name": "Cities", "new_name": "sales", "queries": drafts}),
        json!({"name": "Cities", "new_name": " x", "queries": drafts}),
        json!({"name": "Nope", "new_name": "X", "queries": drafts}),
        json!({"name": "Cities", "new_name": "X"}),
    ] {
        assert!(s.execute("query.rename", &bad).is_err(), "{bad}");
    }
    // Close & Apply: the shared query renamed (the model's M follows), Sales written
    let out = run(
        &mut s,
        "query.apply",
        json!({"renamed": [{"name": "Cities", "new_name": "Towns List"}],
            "queries": [{"name": "Sales", "expression": sales}]}),
    );
    assert_eq!(out["renamed"][0]["new_name"], "Towns List");
    let m = s.model.as_ref().unwrap();
    assert_eq!(m.expressions[0].name, "Towns List");
    assert_eq!(partition_text(&s, "Sales"), sales);
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "City", "Country"]);
    run(&mut s, "edit.undo", json!({}));
    let m = s.model.as_ref().unwrap();
    assert_eq!(m.expressions[0].name, "Cities");
    assert_eq!(partition_text(&s, "Sales"), SALES);
    // a table query renamed: the model's other M follows
    run(
        &mut s,
        "expression.set",
        json!({"name": "Cities", "expression": "let Source = Sales in Source"}),
    );
    run(
        &mut s,
        "query.apply",
        json!({"renamed": [{"name": "Sales", "new_name": "Orders"}], "refresh": false}),
    );
    let m = s.model.as_ref().unwrap();
    assert!(m.tables.iter().any(|t| t.name == "Orders"));
    assert_eq!(m.expressions[0].expression, "let Source = Orders in Source");
    // a query another reads cannot go; once nothing reads it, it goes in the same step
    let before = s.model.clone();
    assert!(s.execute("query.apply", &json!({"removed": ["Orders"]})).is_err());
    assert_eq!(s.model, before);
    let out = run(&mut s, "query.apply", json!({"removed": ["Cities", "Orders"]}));
    assert_eq!(out["removed"], json!(["Cities", "Orders"]));
    let m = s.model.as_ref().unwrap();
    assert!(m.tables.iter().all(|t| t.name != "Orders"));
    assert!(m.expressions.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert!(
        s.model
            .as_ref()
            .unwrap()
            .tables
            .iter()
            .any(|t| t.name == "Orders")
    );
    for bad in [
        json!({"removed": ["Nope"]}),
        json!({"renamed": [{"name": "Nope", "new_name": "X"}]}),
        json!({"renamed": [{"name": "Orders"}]}),
        json!({"renamed": "Orders"}),
        json!({"removed": ["Cities"], "queries": [{"name": "Cities", "expression": "1"}]}),
    ] {
        assert!(s.execute("query.apply", &bad).is_err(), "{bad}");
    }
}

fn listed<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["queries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["name"] == name)
        .unwrap_or_else(|| panic!("query {name} in {v}"))
}

fn folders(v: &Value) -> Vec<String> {
    v["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["folder"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn query_groups_are_created_renamed_removed_and_queries_move_between_them() {
    let mut s = session();
    run(
        &mut s,
        "query_group.add",
        json!({"folder": "Staging", "description": "raw"}),
    );
    assert!(
        s.execute("query_group.add", &json!({"folder": "staging"}))
            .is_err()
    );
    // a table's query and a shared query; a group named only by a move is created, its parent too
    run(
        &mut s,
        "query.set_group",
        json!({"name": "Sales", "group": "staging"}),
    );
    run(
        &mut s,
        "query.set_group",
        json!({"name": "Cities", "group": r"Staging\Lookups"}),
    );
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(listed(&v, "Sales")["group"], "Staging");
    assert_eq!(listed(&v, "Cities")["group"], r"Staging\Lookups");
    assert_eq!(folders(&v), ["Staging", r"Staging\Lookups"]);
    assert_eq!(v["groups"][0]["description"], "raw");
    // renamed: the queries and the subgroup follow
    let out = run(
        &mut s,
        "query_group.rename",
        json!({"folder": "Staging", "new_folder": "Raw"}),
    );
    assert_eq!(out["queries"].as_array().unwrap().len(), 2, "{out}");
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(listed(&v, "Sales")["group"], "Raw");
    assert_eq!(listed(&v, "Cities")["group"], r"Raw\Lookups");
    assert_eq!(folders(&v), ["Raw", r"Raw\Lookups"]);
    assert!(
        s.execute(
            "query_group.rename",
            &json!({"folder": "Raw", "new_folder": r"Raw\Lookups"})
        )
        .is_err()
    );
    // removed: its queries and subgroups move up a level, none is deleted
    let out = run(&mut s, "query_group.remove", json!({"folder": "Raw"}));
    assert_eq!(out["moved_to"], Value::Null);
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(listed(&v, "Sales")["group"], Value::Null);
    assert_eq!(listed(&v, "Cities")["group"], "Lookups");
    assert_eq!(folders(&v), ["Lookups"]);
    assert_eq!(v["queries"].as_array().unwrap().len(), 2);
    // out of every group; each change is one undo step
    run(
        &mut s,
        "query.set_group",
        json!({"name": "Cities", "group": null}),
    );
    assert_eq!(
        listed(&run(&mut s, "query.list", json!({})), "Cities")["group"],
        Value::Null
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        listed(&run(&mut s, "query.list", json!({})), "Cities")["group"],
        "Lookups"
    );
    for (id, bad) in [
        ("query_group.add", json!({"folder": ""})),
        ("query_group.add", json!({"folder": r"A\\B"})),
        ("query_group.rename", json!({"folder": "Nope", "new_folder": "X"})),
        ("query_group.remove", json!({"folder": "Nope"})),
        ("query.set_group", json!({"name": "Nope", "group": "X"})),
        ("query.set_group", json!({"name": "Sales"})),
    ] {
        assert!(s.execute(id, &bad).is_err(), "{id} {bad}");
    }
}

#[test]
fn query_groups_round_trip_through_a_pbip_and_a_pbix() {
    for ext in ["pbip", "pbix"] {
        let dir = crate::tempdir::TempDir::new(&format!("engine-query-groups-{ext}"));
        let mut s = session();
        run(
            &mut s,
            "query.set_group",
            json!({"name": "Sales", "group": "Facts"}),
        );
        run(
            &mut s,
            "query.set_group",
            json!({"name": "Cities", "group": "Lookups"}),
        );
        let path = dir.join(format!("Shop.{ext}"));
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        let v = run(&mut back, "query.list", json!({}));
        assert_eq!(listed(&v, "Sales")["group"], "Facts", "{ext}: {v}");
        assert_eq!(listed(&v, "Cities")["group"], "Lookups", "{ext}: {v}");
    }
}

#[test]
fn enable_load_turns_a_table_into_a_shared_query_and_back() {
    let mut s = session();
    run(
        &mut s,
        "query.set_group",
        json!({"name": "Sales", "group": "Facts"}),
    );
    let out = run(&mut s, "query.set_load", json!({"name": "Sales", "load": false}));
    assert_eq!(out["changed"], true);
    let m = s.model.as_ref().unwrap();
    assert!(m.tables.iter().all(|t| t.name != "Sales"));
    let e = m.expressions.iter().find(|e| e.name == "Sales").unwrap();
    assert_eq!(e.expression, SALES, "the text is kept as written");
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(listed(&v, "Sales")["load"], false);
    assert_eq!(listed(&v, "Sales")["group"], "Facts");
    // load on: a table again, its rows run, the group kept
    let out = run(&mut s, "query.set_load", json!({"name": "Sales", "load": true}));
    assert_eq!(out["rows"], 3, "{out}");
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(listed(&v, "Sales")["load"], true);
    assert_eq!(listed(&v, "Sales")["group"], "Facts");
    assert_eq!(columns(&s, "Sales"), ["Product", "Qty", "City"]);
    // the shared query too; one undo step each
    run(&mut s, "query.set_load", json!({"name": "Cities", "load": true}));
    assert!(s.model.as_ref().unwrap().expressions.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model.as_ref().unwrap().expressions.len(), 1);
    // a table the model uses stays loaded; a parameter is not loaded; a query that is no
    // table changes nothing
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Units", "expression": "SUM(Sales[Qty])"}),
    );
    let before = s.model.clone();
    let err = s
        .execute("query.set_load", &json!({"name": "Sales", "load": false}))
        .unwrap_err();
    assert!(err.contains("Units"), "{err}");
    assert_eq!(s.model, before);
    run(
        &mut s,
        "expression.add",
        json!({"name": "Limit", "expression": "3 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]"}),
    );
    run(
        &mut s,
        "expression.add",
        json!({"name": "Answer", "expression": "42"}),
    );
    let before = s.model.clone();
    for name in ["Limit", "Answer", "Nope"] {
        assert!(
            s.execute("query.set_load", &json!({"name": name, "load": true}))
                .is_err(),
            "{name}"
        );
        assert_eq!(s.model, before, "{name}");
    }
}

/// Sales with a second M partition of its own rows.
fn two_partitions() -> Session {
    let mut s = session();
    run(
        &mut s,
        "partition.add",
        json!({"table": "Sales", "name": "Sales-old", "kind": "m",
            "expression": "#table(type table [Product = text, Qty = Int64.Type, City = text], {{\"Cup\", 4, \"Nice\"}})"}),
    );
    s
}

#[test]
fn close_and_apply_reloads_a_table_of_several_partitions() {
    let mut s = two_partitions();
    // the first partition's query changed: every partition runs, the rows add up
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "filter_rows", "column": "Qty", "op": "greater", "value": 1}}),
    );
    let filtered = v["expression"].as_str().unwrap().to_string();
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": filtered}]}),
    );
    assert_eq!(out["queries"][0]["reloaded"], true, "{out}");
    assert_eq!(
        out["queries"][0]["rows"], 3,
        "2 rows of the first partition, 1 of the other: {out}"
    );
    assert_eq!(out["warnings"], json!([]));
    let t = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .find(|t| t.name == "Sales")
        .unwrap();
    let names: Vec<&str> = t.partitions.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Sales-main", "Sales-old"], "the partitions are kept");
    assert_eq!(t.partitions[0].expression.as_deref(), Some(filtered.as_str()));
    // a column the other partition does not give: refused, nothing changed
    let v = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "remove_columns", "columns": ["City"]}}),
    );
    let before = s.model.clone();
    let err = s
        .execute(
            "query.apply",
            &json!({"queries": [{"name": "Sales", "expression": v["expression"]}]}),
        )
        .unwrap_err();
    assert!(err.contains("different columns"), "{err}");
    assert_eq!(s.model, before);
}

#[test]
fn a_french_editor_names_its_steps_in_french() {
    let mut s = session();
    let promote = json!({"name": "Sales", "step": {"kind": "change_type", "columns": [{"column": "Qty", "type": "whole"}]}});
    let mut fr = promote.clone();
    fr["ui_language"] = json!("fr-FR");
    let v = run(&mut s, "query.apply_step", fr.clone());
    assert_eq!(v["step"], "Type modifié");
    // a second one gets a number, as the English names do
    let mut again = fr;
    again["expression"] = v["expression"].clone();
    again.as_object_mut().unwrap().remove("name");
    assert_eq!(run(&mut s, "query.apply_step", again)["step"], "Type modifié1");
    // without a language (or another one), the English names
    assert_eq!(
        run(&mut s, "query.apply_step", promote.clone())["step"],
        "Changed Type"
    );
    let mut de = promote;
    de["ui_language"] = json!("de-DE");
    assert_eq!(run(&mut s, "query.apply_step", de)["step"], "Changed Type");
}

#[test]
fn close_and_apply_writes_the_groups_moves_and_loads_in_one_undo_step() {
    let mut s = session();
    let before = s.model.clone();
    let out = run(
        &mut s,
        "query.apply",
        json!({
            "queries": [{"name": "Lookup", "expression": "#table({\"K\"}, {{1}})"}],
            "groups": [{"op": "add", "folder": "Staging"}, {"op": "add", "folder": "Old"},
                       {"op": "rename", "folder": "Old", "new_folder": "Archive"}],
            "moves": [{"name": "Sales", "group": "Staging"}, {"name": "Lookup", "group": "Archive"}],
            "loads": [{"name": "Cities", "load": true}, {"name": "Lookup", "load": false}]
        }),
    );
    assert_eq!(
        (
            out["groups"].as_u64(),
            out["moves"].as_u64(),
            out["loads"].as_u64()
        ),
        (Some(3), Some(2), Some(2))
    );
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(folders(&v), ["Staging", "Archive"]);
    assert_eq!(listed(&v, "Sales")["group"], "Staging");
    assert_eq!(listed(&v, "Cities")["load"], true);
    // a new query not loaded: a shared query, in its group, no table
    assert_eq!(listed(&v, "Lookup")["load"], false);
    assert_eq!(listed(&v, "Lookup")["group"], "Archive");
    assert!(columns(&s, "Lookup").is_empty());
    assert_eq!(columns(&s, "Cities"), ["City", "Country"]);
    // one undo step brings everything back
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model, before);
    // all or nothing: a failing move leaves the groups as they were
    let e = s
        .execute(
            "query.apply",
            &json!({"groups": [{"op": "add", "folder": "Staging"}],
                    "moves": [{"name": "Nope", "group": "Staging"}]}),
        )
        .unwrap_err();
    assert!(e.contains("Nope"), "{e}");
    assert_eq!(s.model, before);
    for bad in [
        json!({"groups": [{"op": "move", "folder": "A"}]}),
        json!({"groups": [{"op": "rename", "folder": "A"}]}),
        json!({"moves": [{"name": "Sales"}]}),
        json!({"loads": [{"name": "Sales"}]}),
        json!({"loads": [{"name": "Sales", "load": true}, {"name": "sales", "load": false}]}),
        json!({"groups": "Staging"}),
    ] {
        assert!(s.execute("query.apply", &bad).is_err(), "{bad}");
    }
}

/// A table loaded by a query filtered on RangeStart and RangeEnd (the model's parameters: 2025),
/// with two incremental refresh range partitions (2023, 2024) and the policy keeping the query.
fn ranged() -> (Session, String) {
    let q = "let\n    Source = #table(type table [D = datetime, Qty = Int64.Type], {{#datetime(2023, 6, 1, 0, 0, 0), 1}, {#datetime(2024, 6, 1, 0, 0, 0), 2}, {#datetime(2025, 6, 1, 0, 0, 0), 4}}),\n    Kept = Table.SelectRows(Source, each [D] >= RangeStart and [D] < RangeEnd)\nin\n    Kept";
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, y) in [("RangeStart", 2025), ("RangeEnd", 2026)] {
        run(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!("#datetime({y}, 1, 1, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
        );
    }
    run(&mut s, "table.import", json!({"name": "Sales", "m": q}));
    let t = s
        .model
        .as_mut()
        .and_then(|m| m.tables.iter_mut().find(|t| t.name == "Sales"))
        .unwrap();
    for (name, start, end) in [
        ("2023", "2023-01-01", "2024-01-01T00:00:00"),
        ("2024", "2024-01-01T00:00:00", "2025-01-01"),
    ] {
        let mut p = bicraft_model::Partition {
            name: name.into(),
            source_type: "policyRange".into(),
            ..Default::default()
        };
        p.source_extra.insert("start".into(), json!(start));
        p.source_extra.insert("end".into(), json!(end));
        p.source_extra.insert("granularity".into(), json!("year"));
        t.partitions.push(p);
    }
    t.extra.insert(
        "refreshPolicy".into(),
        json!({"policyType": "basic", "sourceExpression": q}),
    );
    (s, q.to_string())
}

#[test]
fn close_and_apply_reloads_incremental_refresh_ranges_over_their_dates() {
    let (mut s, q) = ranged();
    let edited = q.replace("each [D] >=", "each [Qty] > 0 and [D] >=");
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": edited}]}),
    );
    assert_eq!(out["queries"][0]["reloaded"], true, "{out}");
    assert_eq!(
        out["queries"][0]["rows"], 3,
        "one row per range (2023, 2024) and the 2025 one of the M partition: {out}"
    );
    let t = s
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .find(|t| t.name == "Sales")
        .unwrap();
    assert_eq!(t.partitions.len(), 3, "the ranges are kept");
    assert_eq!(t.extra["refreshPolicy"]["sourceExpression"], json!(edited));
}

#[test]
fn close_and_apply_refuses_to_reload_a_table_with_a_dax_partition() {
    let mut s = session();
    let t = s
        .model
        .as_mut()
        .and_then(|m| m.tables.iter_mut().find(|t| t.name == "Sales"))
        .unwrap();
    t.partitions.push(bicraft_model::Partition {
        name: "Calc".into(),
        source_type: "calculated".into(),
        expression: Some("ROW(\"Product\", \"Cup\")".into()),
        ..Default::default()
    });
    let before = s.model.clone();
    let m = SALES.replace("each [Qty] > 0)", "each [Qty] > 1)");
    let e = s
        .execute(
            "query.apply",
            &json!({"queries": [{"name": "Sales", "expression": m}]}),
        )
        .unwrap_err();
    assert!(e.contains("cannot reload"), "{e}");
    assert!(e.contains("`Calc`") && e.contains("DAX"), "{e}");
    assert_eq!(s.model, before);
    // the text alone is still written with refresh off
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": m}], "refresh": false}),
    );
    assert_eq!(partition_text(&s, "Sales"), m);
}

#[test]
fn expand_offers_the_nested_columns_read_from_the_data() {
    let mut s = session();
    let merged = run(
        &mut s,
        "query.apply_step",
        json!({"name": "Sales", "step": {"kind": "merge", "other": "Cities", "keys": ["City"], "other_keys": ["City"]}}),
    );
    let m = merged["expression"].as_str().unwrap().to_string();
    let v = run(
        &mut s,
        "query.expand_columns",
        json!({"expression": m, "column": "Cities"}),
    );
    assert_eq!(v["columns"], json!(["City", "Country"]), "{v}");
    assert_eq!(v["kind"], "table");
    assert_eq!(v["complete"], true);
    // a column of records: the fields of every record, in the order first seen
    let rec = "let\n    Source = #table({\"Id\", \"R\"}, {{1, [a = 1, b = 2]}, {2, [b = 3, c = 4]}, {3, null}})\nin\n    Source";
    let v = run(
        &mut s,
        "query.expand_columns",
        json!({"expression": rec, "column": "R"}),
    );
    assert_eq!(v["columns"], json!(["a", "b", "c"]), "{v}");
    assert_eq!(v["kind"], "record");
    // the first value only: the list may be incomplete
    let v = run(
        &mut s,
        "query.expand_columns",
        json!({"expression": rec, "column": "R", "limit": 1}),
    );
    assert_eq!(v["columns"], json!(["a", "b"]), "{v}");
    assert_eq!(v["complete"], false);
    // expanded as records, then previewed
    let e = run(
        &mut s,
        "query.apply_step",
        json!({"expression": rec, "step": {"kind": "expand", "column": "R", "columns": ["a", "c"], "record": true}}),
    );
    let p = run(&mut s, "query.preview", json!({"expression": e["expression"]}));
    let names: Vec<&str> = p["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Id", "R.a", "R.c"], "{p}");
    // the step reads back for the settings gear
    let steps = e["steps"].as_array().unwrap();
    assert_eq!(
        steps.last().unwrap()["settings"],
        json!({"kind": "expand", "column": "R", "columns": ["a", "c"], "prefix": true, "record": true})
    );
    assert_eq!(p["rows"][1], json!([2, null, 4]));
    // plain values offer nothing; a missing column is said
    let v = run(
        &mut s,
        "query.expand_columns",
        json!({"expression": rec, "column": "Id"}),
    );
    assert_eq!(v["kind"], "none");
    assert_eq!(v["columns"], json!([]));
    let e = s
        .execute(
            "query.expand_columns",
            &json!({"expression": rec, "column": "Nope"}),
        )
        .unwrap_err();
    assert!(e.contains("no column `Nope`"), "{e}");
}

/// The `PBI_QueryGroupOrder` annotation of group `folder`.
fn group_order(s: &Session, folder: &str) -> Option<String> {
    let g = s.model.as_ref()?.extra.get("queryGroups")?.as_array()?;
    let g = g.iter().find(|g| g["folder"] == folder)?;
    g.get("annotations")?
        .as_array()?
        .iter()
        .find(|a| a["name"] == "PBI_QueryGroupOrder")
        .and_then(|a| a["value"].as_str())
        .map(str::to_string)
}

#[test]
fn query_groups_keep_the_order_they_are_given() {
    let mut s = session();
    for f in ["A", "B", "C", r"B\X", r"B\Y"] {
        run(&mut s, "query_group.add", json!({"folder": f}));
    }
    // a subgroup is listed under its parent
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(folders(&v), ["A", "B", r"B\X", r"B\Y", "C"]);
    run(&mut s, "query_group.order", json!({"folder": "C", "position": 0}));
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(folders(&v), ["C", "A", "B", r"B\X", r"B\Y"]);
    assert_eq!(group_order(&s, "C").as_deref(), Some("0"));
    assert_eq!(group_order(&s, "B").as_deref(), Some("2"));
    // among its siblings only; a position past the end is the last
    run(
        &mut s,
        "query_group.order",
        json!({"folder": r"b\x", "position": 9}),
    );
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(folders(&v), ["C", "A", "B", r"B\Y", r"B\X"]);
    // one undo step
    run(&mut s, "edit.undo", json!({}));
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(folders(&v), ["C", "A", "B", r"B\X", r"B\Y"]);
    // kept through a PBIP
    let dir = crate::tempdir::TempDir::new("engine-query-group-order");
    let path = dir.join("Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path}));
    let v = run(&mut back, "query.list", json!({}));
    assert_eq!(folders(&v), ["C", "A", "B", r"B\X", r"B\Y"]);
    // Close & Apply writes an order the editor held
    let out = run(
        &mut back,
        "query.apply",
        json!({"groups": [{"op": "order", "folder": "A", "position": 0}]}),
    );
    assert_eq!(out["groups"], 1);
    let v = run(&mut back, "query.list", json!({}));
    assert_eq!(folders(&v), ["A", "C", "B", r"B\X", r"B\Y"]);
    for bad in [
        json!({"folder": "Nope", "position": 0}),
        json!({"folder": "A"}),
        json!({"folder": "A", "position": -1}),
        json!({"folder": "A", "position": "first"}),
    ] {
        assert!(s.execute("query_group.order", &bad).is_err(), "{bad}");
    }
    assert!(
        s.execute(
            "query.apply",
            &json!({"groups": [{"op": "order", "folder": "A"}]})
        )
        .is_err()
    );
}

#[test]
fn close_and_apply_recalculates_the_calculated_tables_that_read_a_reloaded_table() {
    let mut s = session();
    run(
        &mut s,
        "table.import",
        json!({"name": "Big", "dax": "FILTER(Sales, Sales[Qty] > 1)"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Other", "dax": "ROW(\"N\", 1)"}),
    );
    // a PBIX keeps the calculated tables' rows
    let dir = crate::tempdir::TempDir::new("engine-query-apply-calculated");
    let path = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let rows = |s: &mut Session, t: &str| {
        run(s, "table.rows", json!({"table": t}))["rows"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(rows(&mut s, "Big"), 2);
    let m = SALES.replace("each [Qty] > 0)", "each [Qty] > 5)");
    let before = s.model.clone();
    let out = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": m}]}),
    );
    // one undo step
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model, before);
    run(&mut s, "edit.redo", json!({}));
    // the rows are written with the file
    let saved = dir.join("Shop2.pbix");
    run(&mut s, "file.save_as", json!({"path": saved}));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": saved}));
    assert_eq!(rows(&mut back, "Sales"), 1);
    assert_eq!(rows(&mut back, "Big"), 1, "{out}");
    let big = out["queries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["name"] == "Big")
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(big["source"], "calculated");
    assert_eq!(big["recalculated"], true);
    // a calculated table that reads no reloaded table is left as it is
    assert!(
        !out["queries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["name"] == "Other"),
        "{out}"
    );
}

fn query_names_of(v: &Value) -> Vec<String> {
    v["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["name"].as_str().unwrap().to_string())
        .collect()
}

/// The model's `PBI_QueryOrder` annotation.
fn query_order_annotation(s: &Session) -> Vec<String> {
    let m = s.model.as_ref().unwrap();
    let a = m.annotations.iter().find(|a| a.name == "PBI_QueryOrder").unwrap();
    serde_json::from_str(&a.value).unwrap()
}

#[test]
fn queries_move_in_their_group_and_keep_their_descriptions() {
    let mut s = session();
    for (n, m) in [("Rate", "1"), ("Codes", "2")] {
        run(&mut s, "expression.add", json!({"name": n, "expression": m}));
    }
    let list = |s: &mut Session| query_names_of(&run(s, "query.list", json!({})));
    assert_eq!(list(&mut s), ["Sales", "Cities", "Rate", "Codes"]);
    // Move up: the order the editor lists, kept in PBI_QueryOrder
    let out = run(&mut s, "query.move", json!({"name": "codes", "to": "up"}));
    assert_eq!(
        (out["query"].clone(), out["position"].clone()),
        (json!("Codes"), json!(2))
    );
    assert_eq!(list(&mut s), ["Sales", "Cities", "Codes", "Rate"]);
    assert_eq!(query_order_annotation(&s), list(&mut s));
    // within a group: Rate passes Cities only, the others keep their places
    for n in ["Cities", "Rate"] {
        run(&mut s, "query.set_group", json!({"name": n, "group": "G"}));
    }
    run(&mut s, "query.move", json!({"name": "Rate", "to": 0}));
    assert_eq!(list(&mut s), ["Sales", "Rate", "Codes", "Cities"]);
    // one undo step
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(list(&mut s), ["Sales", "Cities", "Codes", "Rate"]);
    run(&mut s, "query.move", json!({"name": "Cities", "to": "down"}));
    assert_eq!(list(&mut s), ["Sales", "Rate", "Codes", "Cities"]);
    // refused at the ends of the group, for a query the model does not have, a bad `to`
    for bad in [
        json!({"name": "Rate", "to": "up"}),
        json!({"name": "Cities", "to": "down"}),
        json!({"name": "Codes", "to": "down"}),
        json!({"name": "Nope", "to": "up"}),
        json!({"name": "Rate", "to": "left"}),
        json!({"name": "Rate", "to": -1}),
        json!({"name": "Rate"}),
    ] {
        assert!(s.execute("query.move", &bad).is_err(), "{bad}");
    }
    // Close & Apply writes the editor's order and its queries' descriptions
    let out = run(
        &mut s,
        "query.apply",
        json!({"order": ["Codes", "Sales"], "descriptions": [
            {"name": "Sales", "description": "What was sold"},
            {"name": "cities", "description": "Where"}]}),
    );
    assert_eq!(
        (out["order"].clone(), out["descriptions"].clone()),
        (json!(true), json!(2))
    );
    let v = run(&mut s, "query.list", json!({}));
    assert_eq!(query_names_of(&v), ["Codes", "Sales", "Rate", "Cities"]);
    let described: Vec<Value> = v["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["description"].clone())
        .collect();
    assert_eq!(
        described,
        [Value::Null, json!("What was sold"), Value::Null, json!("Where")]
    );
    run(
        &mut s,
        "query.apply",
        json!({"descriptions": [{"name": "Sales", "description": null}]}),
    );
    assert_eq!(
        run(&mut s, "query.list", json!({}))["queries"][1]["description"],
        Value::Null
    );
    for bad in [
        json!({"order": "Sales"}),
        json!({"order": ["Sales", "sales"]}),
        json!({"order": [1]}),
        json!({"descriptions": [{"name": "Sales"}]}),
        json!({"descriptions": [{"name": "Sales", "description": 2}]}),
        json!({"descriptions": [{"name": "Nope", "description": "x"}]}),
    ] {
        assert!(s.execute("query.apply", &bad).is_err(), "{bad}");
    }
    // a step's description: the `//` lines above it, read and written
    let v = run(&mut s, "query.steps", json!({"name": "Sales"}));
    assert_eq!(v["steps"][0]["description"], "typed in");
    assert_eq!(v["steps"][1]["description"], Value::Null);
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"name": "Sales", "step": "Kept", "description": "Sold ones"}),
    );
    assert_eq!(v["steps"][1]["description"], "Sold ones");
    let m = v["expression"].as_str().unwrap().to_string();
    assert!(m.contains("\n    // Sold ones\n    Kept   ="), "{m}");
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"expression": m, "step": "Kept", "description": null}),
    );
    assert_eq!(v["expression"], SALES);
    assert!(
        s.execute(
            "query.edit_step",
            &json!({"name": "Sales", "step": "Kept", "description": 3})
        )
        .is_err()
    );
    // Paste: a blank query with the text pasted, which must be M
    let v = run(
        &mut s,
        "query.new",
        json!({"kind": "blank", "expression": SALES, "names": ["Query1"]}),
    );
    assert_eq!(
        (v["name"].clone(), v["expression"].clone()),
        (json!("Query2"), json!(SALES))
    );
    assert!(
        s.execute("query.new", &json!({"expression": "let A = in"}))
            .is_err()
    );
}

/// What Power BI Desktop 2.161.851.0's French editor named each step it added on our synthetic
/// query (2026-12-19, `tests/desktop/pq_step_names_fr.json`, G67).
const STEP_NAMES_FR: &str = include_str!("../tests/desktop/pq_step_names_fr.json");

#[test]
fn a_french_editor_names_each_step_as_desktops_french_editor_does() {
    let c: Value = serde_json::from_str(STEP_NAMES_FR).expect("pq_step_names_fr.json parses");
    let mut s = Session::new();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for st in c["steps"].as_array().expect("steps") {
        let Some(step) = st.get("step").filter(|x| !x.is_null()) else {
            continue;
        };
        let v = run(
            &mut s,
            "query.apply_step",
            json!({"expression": c["query"], "step": step, "ui_language": c["ui_culture"]}),
        );
        checked += 1;
        if v["step"] != st["name"] {
            wrong.push(format!(
                "{}: {} where Desktop wrote {}",
                st["action"], v["step"], st["name"]
            ));
        }
    }
    assert!(checked > 80, "{checked} steps checked");
    assert!(
        wrong.is_empty(),
        "{} of {checked} steps:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// A table all of whose partitions are ranges of its refresh policy has its query in the policy alone: the editor
/// lists it, previews it, groups it and writes it there, and its ranges run what was written.
#[test]
fn a_table_of_ranges_alone_is_a_query_of_the_editor() {
    let (mut s, q) = ranged();
    let sales = |s: &Session| {
        let m = s.model.as_ref().unwrap();
        m.tables.iter().find(|t| t.name == "Sales").unwrap().clone()
    };
    let t = s
        .model
        .as_mut()
        .unwrap()
        .tables
        .iter_mut()
        .find(|t| t.name == "Sales")
        .unwrap();
    t.partitions.retain(|p| p.source_type == "policyRange");
    let listed = |s: &mut Session| {
        let v = run(s, "query.list", json!({}));
        let all = v["queries"].as_array().unwrap().clone();
        all.into_iter()
            .find(|x| x["name"] == "Sales")
            .expect("Sales is listed")
    };
    let v = listed(&mut s);
    assert_eq!(
        (&v["expression"], &v["partitions"], &v["load"]),
        (&json!(q), &json!(2), &json!(true))
    );
    let v = run(&mut s, "query.preview", json!({"name": "Sales"}));
    assert!(!v["rows"].as_array().unwrap().is_empty(), "{v}");
    let v = run(&mut s, "query.dependencies", json!({}));
    assert!(v.to_string().contains("Sales"), "{v}");
    let v = run(
        &mut s,
        "model.lineage",
        json!({"table": "Sales", "column": "Qty"}),
    );
    assert_eq!(v["tree"]["children"][0]["kind"], "query_column", "{v}");

    run(&mut s, "query_group.add", json!({"folder": "Facts"}));
    run(
        &mut s,
        "query.set_group",
        json!({"name": "Sales", "group": "Facts"}),
    );
    assert_eq!(listed(&mut s)["group"], "Facts");
    run(
        &mut s,
        "query.set_refresh",
        json!({"name": "Sales", "include": false}),
    );

    // written without running it, then run over its ranges
    let edited = q.replace("each [D] >=", "each [Qty] > 0 and [D] >=");
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": edited}], "refresh": false}),
    );
    assert_eq!(
        sales(&s).extra["refreshPolicy"]["sourceExpression"],
        json!(edited)
    );
    let v = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Sales", "expression": q}]}),
    );
    assert_eq!(
        (&v["queries"][0]["reloaded"], &v["queries"][0]["rows"]),
        (&json!(true), &json!(2)),
        "{v}"
    );
    let t = sales(&s);
    assert_eq!(t.extra["refreshPolicy"]["sourceExpression"], json!(q));
    assert!(t.partitions.len() == 2 && t.partitions.iter().all(|p| p.source_type == "policyRange"));
}

/// `source.load {expand_records}`: a column for each field of the records, those inside them too; without it such a
/// table does not load, and a column that holds other values beside records is never expanded.
#[test]
fn a_load_makes_columns_of_the_records_fields() {
    let query = |mixed: &str| {
        format!(
            "let\n    Source = #table({{\"Id\", \"Doc\"}}, {{{{1, [a = 1, b = [c = \"x\"]]}}, {{2, null}}, {{3, [b = null, d = 2]}}{mixed}}})\nin\n    Source"
        )
    };
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    let load = |s: &mut Session, m: String, expand: bool| {
        let tables = json!([{"name": "T", "m": m}]);
        s.execute(
            "source.load",
            &json!({"tables": tables, "expand_records": expand}),
        )
    };
    assert!(load(&mut s, query(""), false).is_err());
    assert!(load(&mut s, query(", {4, 5}"), true).is_err());
    load(&mut s, query(""), true).unwrap();
    let v = run(&mut s, "table.rows", json!({"table": "T"}));
    let names: Vec<&str> = v["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let cell = |row: usize, name: &str| {
        let at = names
            .iter()
            .position(|n| *n == name)
            .unwrap_or_else(|| panic!("{name}: {v}"));
        v["rows"][row][at].clone()
    };
    assert_eq!((cell(0, "Doc.b.c"), cell(2, "Doc.d")), (json!("x"), json!(2)));
    assert_eq!((cell(1, "Doc.a"), cell(0, "Doc.a")), (Value::Null, json!(1)));
}

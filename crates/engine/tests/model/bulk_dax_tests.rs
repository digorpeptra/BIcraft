//! Bulk model edits (G144): `model.replace_dax` (find and replace in the model's DAX, preview,
//! validation, scope, one undo step) and `measure.from_template` (one measure per base measure
//! from a template, name collisions, the date table).

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Amount, Cost, Qty) with [Total], [Cost Total] (folder Money), [Units] (folder Volume) and
/// the calculated column Sales[Margin]; Calendar, a calculated table of dates.
fn shop() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,Cost,Qty\n1.5,1,2\n2,1,3\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])",
                   "display_folder": "Money", "format_string": "#,0.00"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Cost Total", "expression": "SUM(Sales[Cost])",
                   "display_folder": "Money\\Costs"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Units", "expression": "SUM(Sales[Qty])",
                   "display_folder": "Volume"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Margin", "expression": "Sales[Amount] - Sales[Cost]"}),
        ),
        (
            "table.import",
            json!({"name": "Calendar", "dax": "CALENDAR(DATE(2024, 1, 1), DATE(2024, 12, 31))"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn measure(s: &Session, name: &str) -> Option<Value> {
    s.snapshot()["model"]["tables"]
        .as_array()?
        .iter()
        .flat_map(|t| t["measures"].as_array().cloned().unwrap_or_default())
        .find(|m| m["name"] == name)
}

fn expression(s: &Session, name: &str) -> String {
    measure(s, name)
        .and_then(|m| m["expression"].as_str().map(str::to_string))
        .unwrap_or_else(|| panic!("no measure {name}"))
}

fn undo_steps(s: &mut Session) -> usize {
    run(s, "edit.history", json!({}))["undo"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn a_regex_with_groups_rewrites_each_match() {
    let mut s = shop();
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": r"SUM\((\w+)\[(\w+)\]\)", "replace": "SUMX($1, $1[$2])", "regex": true}),
    );
    assert_eq!(v["changed"], 3);
    assert_eq!(expression(&s, "Total"), "SUMX(Sales, Sales[Amount])");
    assert_eq!(expression(&s, "Units"), "SUMX(Sales, Sales[Qty])");
    // a calculated column without SUM is left alone
    let objs: Vec<&str> = v["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["kind"].as_str().unwrap())
        .collect();
    assert!(objs.iter().all(|k| *k == "measure"), "{objs:?}");
}

#[test]
fn whole_word_skips_a_match_inside_a_longer_word() {
    let mut s = shop();
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount]) // Amounts"}),
    );
    let mut probe = |whole: bool| -> String {
        let v = run(
            &mut s,
            "model.replace_dax",
            json!({"find": "amount", "replace": "Cost", "whole_word": whole, "preview": true,
                   "scope": {"name": "Total"}}),
        );
        v["objects"][0]["after"].as_str().unwrap().to_string()
    };
    assert_eq!(probe(true), "SUM(Sales[Cost]) // Amounts");
    assert_eq!(probe(false), "SUM(Sales[Cost]) // Costs");
}

#[test]
fn match_case_and_the_scope_choose_the_objects() {
    let mut s = shop();
    // display folder Money (and Money\Costs inside it), measures only: the column stays
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "Sales[", "replace": "'Sales'[", "preview": true,
               "scope": {"display_folders": ["money"], "kinds": ["measure", "calculated_column"]}}),
    );
    let names: Vec<&str> = v["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Total", "Cost Total"]);
    // a table scope with every kind reaches the calculated column, not the other table
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "sales", "replace": "Sales", "preview": true, "match_case": true,
               "scope": {"tables": ["Sales"], "kinds": ["calculated_column"]}}),
    );
    assert_eq!(v["objects"].as_array().unwrap().len(), 0, "{v}");
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "sales", "replace": "Sales", "preview": true,
               "scope": {"tables": ["Sales"], "kinds": ["calculated_column"]}}),
    );
    assert_eq!(v["objects"][0]["name"], "Margin");
    assert_eq!(v["objects"][0]["matches"], 2);
    // `objects` keeps only the ticked entries of a preview
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "SUM(", "replace": "SUMX(", "preview": true,
               "objects": [{"kind": "measure", "table": "Sales", "name": "Units"}]}),
    );
    assert_eq!(v["objects"].as_array().unwrap().len(), 1);
    assert_eq!(v["objects"][0]["name"], "Units");
}

#[test]
fn a_preview_changes_nothing() {
    let mut s = shop();
    let rev = run(&mut s, "session.revision", json!({}))["revision"].clone();
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "Amount", "replace": "Cost", "preview": true}),
    );
    assert_eq!(v["objects"][0]["before"], "SUM(Sales[Amount])");
    assert_eq!(v["objects"][0]["after"], "SUM(Sales[Cost])");
    assert_eq!(v["objects"][0]["valid"], true);
    assert_eq!(expression(&s, "Total"), "SUM(Sales[Amount])");
    assert_eq!(run(&mut s, "session.revision", json!({}))["revision"], rev);
}

#[test]
fn an_invalid_result_is_refused_naming_the_objects_unless_forced() {
    let mut s = shop();
    let e = s
        .execute("model.replace_dax", &json!({"find": "Amount", "replace": "Nope"}))
        .unwrap_err();
    assert!(
        e.contains("measure `Sales`[Total]") || e.contains("[Total]"),
        "{e}"
    );
    assert!(e.contains("Margin"), "{e}");
    assert!(e.contains("nothing was changed"), "{e}");
    assert_eq!(expression(&s, "Total"), "SUM(Sales[Amount])");
    // the preview flags them
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "Amount", "replace": "Nope", "preview": true}),
    );
    assert_eq!(v["invalid"], 2);
    assert_eq!(v["objects"][0]["valid"], false);
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "Amount", "replace": "Nope", "force": true}),
    );
    assert_eq!(v["changed"], 2);
    assert_eq!(expression(&s, "Total"), "SUM(Sales[Nope])");
}

#[test]
fn apply_is_one_undo_step() {
    let mut s = shop();
    let before = undo_steps(&mut s);
    run(
        &mut s,
        "model.replace_dax",
        json!({"find": "SUM(", "replace": "SUMX(Sales, "}),
    );
    assert_ne!(expression(&s, "Total"), "SUM(Sales[Amount])");
    assert_eq!(undo_steps(&mut s), before + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(expression(&s, "Total"), "SUM(Sales[Amount])");
    assert_eq!(expression(&s, "Units"), "SUM(Sales[Qty])");
}

#[test]
fn hostile_searches_are_refused() {
    let mut s = shop();
    for p in [
        json!({"find": "", "replace": "x"}),
        json!({"find": "(", "replace": "x", "regex": true}),
        json!({"find": "a{1000}{1000}{1000}", "replace": "x", "regex": true}),
        json!({"find": "x", "replace": "x", "scope": {"kinds": ["nothing"]}}),
        json!({"find": "x", "replace": "x", "objects": [1]}),
    ] {
        assert!(s.execute("model.replace_dax", &p).is_err(), "{p}");
    }
    // a pattern that matches the empty string changes nothing
    let v = run(
        &mut s,
        "model.replace_dax",
        json!({"find": "z*", "replace": "!", "regex": true}),
    );
    assert_eq!(v["changed"], 0);
}

#[test]
fn a_template_over_three_measures_is_one_undo_step() {
    let mut s = shop();
    let before = undo_steps(&mut s);
    let v = run(
        &mut s,
        "measure.from_template",
        json!({"measures": ["Total", "[Cost Total]", "Units"], "template": "ytd",
               "date_column": "Calendar[Date]"}),
    );
    assert_eq!(v["created"].as_array().unwrap().len(), 3, "{v}");
    assert_eq!(
        expression(&s, "Total YTD"),
        "CALCULATE([Total], DATESYTD('Calendar'[Date]))"
    );
    let units = measure(&s, "Units YTD").unwrap();
    assert_eq!(units["display_folder"], "Volume");
    assert_eq!(measure(&s, "Total YTD").unwrap()["format_string"], "#,0.00");
    assert!(measure(&s, "Cost Total YTD").is_some());
    assert_eq!(undo_steps(&mut s), before + 1);
    run(&mut s, "edit.undo", json!({}));
    assert!(measure(&s, "Total YTD").is_none());
    assert!(measure(&s, "Units YTD").is_none());
}

#[test]
fn a_custom_template_sets_the_folder_and_format() {
    let mut s = shop();
    let v = run(
        &mut s,
        "measure.from_template",
        json!({"measures": ["Total", "Units"],
               "expression": "DIVIDE([{measure}], COUNTROWS('{table}'))",
               "name": "{measure} per row", "display_folder": "Ratios", "format_string": "0.0"}),
    );
    assert_eq!(v["created"].as_array().unwrap().len(), 2);
    assert_eq!(
        expression(&s, "Units per row"),
        "DIVIDE([Units], COUNTROWS('Sales'))"
    );
    let m = measure(&s, "Total per row").unwrap();
    assert_eq!(m["display_folder"], "Ratios");
    assert_eq!(m["format_string"], "0.0");
}

#[test]
fn template_name_collisions_are_refused_or_skipped() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Units PY", "expression": "0"}),
    );
    let p = json!({"measures": ["Total", "Units"], "template": "previous_year",
                   "date_column": "'Calendar'[Date]"});
    let e = s.execute("measure.from_template", &p).unwrap_err();
    assert!(e.contains("Units PY") && e.contains("nothing was created"), "{e}");
    assert!(measure(&s, "Total PY").is_none());
    let mut skip = p.clone();
    skip["on_conflict"] = json!("skip");
    let v = run(&mut s, "measure.from_template", skip);
    assert_eq!(v["created"].as_array().unwrap().len(), 1);
    assert_eq!(v["skipped"][0]["measure"], "Units PY");
    assert!(measure(&s, "Total PY").is_some());
    assert_eq!(expression(&s, "Units PY"), "0");
    // two base measures giving the same name collide with each other
    let e = s
        .execute(
            "measure.from_template",
            &json!({"measures": ["Total", "Units"], "expression": "[{measure}]", "name": "Same"}),
        )
        .unwrap_err();
    assert!(e.contains("{measure}"), "{e}");
}

#[test]
fn a_template_finds_the_marked_date_table_or_asks_for_one() {
    let mut s = shop();
    let p = json!({"measures": ["Total"], "template": "year_over_year_percent"});
    let e = s.execute("measure.from_template", &p).unwrap_err();
    assert!(e.contains("date_column"), "{e}");
    run(
        &mut s,
        "table.set",
        json!({"name": "Calendar", "data_category": "Time", "key_column": "Date"}),
    );
    let v = run(&mut s, "measure.from_template", p);
    assert_eq!(v["created"][0]["measure"], "Total YoY %");
    assert!(
        expression(&s, "Total YoY %").contains("SAMEPERIODLASTYEAR('Calendar'[Date])"),
        "{v}"
    );
    assert_eq!(measure(&s, "Total YoY %").unwrap()["format_string"], "0.0%");
}

#[test]
fn an_invalid_template_is_refused_unless_forced() {
    let mut s = shop();
    let p = json!({"measures": ["Total"], "expression": "[{measure}] + [Missing]", "name": "{measure} X"});
    let e = s.execute("measure.from_template", &p).unwrap_err();
    assert!(e.contains("Total X") && e.contains("nothing was created"), "{e}");
    let mut forced = p.clone();
    forced["force"] = json!(true);
    run(&mut s, "measure.from_template", forced);
    assert!(measure(&s, "Total X").is_some());
}

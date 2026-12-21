//! The Power Query editor's commands against what Power BI Desktop 2.161.851.0 (Store) showed and
//! saved on our synthetic model PqCheck (2026-12-18, `tests/desktop/pq_g67.json`): Create
//! function tied to its sample query, the query groups' `PBI_QueryGroupOrder`, Move up's
//! `PBI_QueryOrder`, a step's description, and the settings gear of the steps BIcraft writes.

use serde_json::{Value, json};

use super::*;

const CORPUS: &str = include_str!("../tests/desktop/pq_g67.json");

fn corpus() -> Value {
    serde_json::from_str(CORPUS).expect("pq_g67.json parses")
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// M with its whitespace collapsed: Desktop lays out the text it writes anew its own way.
fn tokens(m: &str) -> String {
    m.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The corpus model's sample: Sales, the parameter Threshold and BigSales, which reads it.
fn sample_session(c: &Value) -> Session {
    let f = &c["create_function"];
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "PqCheck"}));
    run(
        &mut s,
        "query.apply",
        json!({"queries": [
            {"name": "Sales", "expression": "#table(type table [Region = text, Qty = Int64.Type], {{\"North\", 3}, {\"South\", 1}})"},
            {"name": "Threshold", "expression": f["parameters"]["Threshold"]},
            {"name": "BigSales", "expression": f["of_m"]},
        ], "loads": [{"name": "Threshold", "load": false}]}),
    );
    s
}

fn expression<'s>(s: &'s Session, name: &str) -> &'s bicraft_model::NamedExpression {
    s.model
        .as_ref()
        .and_then(|m| m.expressions.iter().find(|e| e.name == name))
        .unwrap_or_else(|| panic!("no query {name}"))
}

#[test]
fn create_function_writes_desktops_function_and_ties_it_to_its_sample() {
    let c = corpus();
    let f = &c["create_function"];
    let mut s = sample_session(&c);
    let v = run(
        &mut s,
        "query.create_function",
        json!({"name": f["of"], "new_name": f["name"]}),
    );
    // the text Desktop saved, its parameter the one its dialog listed
    assert_eq!(v["expression"], f["function_m"]);
    assert_eq!(v["parameters"], f["dialog_parameters"]);
    assert_eq!(v["m_attributes"], f["m_attributes"]);
    // Desktop's new group, named after the function, with the sample and its parameter
    assert_eq!(v["group"], f["group"]);
    assert_eq!(v["grouped"], f["grouped"]);
    // Close & Apply ties it: the model keeps Desktop's mAttributes
    let name = text(&f["name"]);
    let moves: Vec<Value> = f["grouped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| json!({"name": q, "group": f["group"]}))
        .collect();
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": name, "expression": v["expression"], "function_of": f["of"]}],
            "loads": [{"name": name, "load": false}], "moves": moves}),
    );
    assert_eq!(
        expression(&s, name).extra.get("mAttributes"),
        Some(&f["m_attributes"])
    );
    let list = run(&mut s, "query.list", json!({}));
    let q = list["queries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["name"] == name)
        .unwrap();
    assert_eq!(q["function_of"], f["of"]);
    assert_eq!(q["group"], f["group"]);
}

#[test]
fn a_tied_function_follows_its_sample_as_desktop_rewrote_it() {
    let c = corpus();
    let f = &c["create_function"];
    let name = text(&f["name"]);
    let mut s = sample_session(&c);
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": name, "expression": f["function_m"], "function_of": f["of"]}],
            "loads": [{"name": name, "load": false}]}),
    );
    // Desktop's sample edit: its last step deleted; the function follows in the same apply
    let after = &f["after_sample_edit"];
    let v = run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": f["of"], "expression": after["of_m"]}]}),
    );
    assert_eq!(v["functions"], json!([name]));
    assert_eq!(
        tokens(&expression(&s, name).expression),
        tokens(text(&after["function_m"]))
    );
    // a rename of the sample follows into the binding
    run(
        &mut s,
        "query.apply",
        json!({"queries": [], "renamed": [{"name": f["of"], "new_name": "Big2"}]}),
    );
    let attrs = expression(&s, name).extra.get("mAttributes").cloned();
    assert_eq!(
        attrs
            .as_ref()
            .and_then(Value::as_str)
            .and_then(query_function::exemplar),
        Some("Big2".to_string())
    );
    // the function's own text changed: it no longer follows
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": name, "expression": "let\n    Source = () => 1\nin\n    Source"}]}),
    );
    assert!(expression(&s, name).extra.get("mAttributes").is_none());
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Big2", "expression": f["of_m"]}]}),
    );
    assert_eq!(
        expression(&s, name).expression,
        "let\n    Source = () => 1\nin\n    Source"
    );
}

/// The `PBI_QueryGroupOrder` of each listed group.
fn group_orders(s: &Session) -> Value {
    let mut out = serde_json::Map::new();
    for g in s
        .model
        .as_ref()
        .and_then(|m| m.extra.get("queryGroups"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let order = g["annotations"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"] == "PBI_QueryGroupOrder")
            .map(|a| a["value"].clone());
        out.insert(text(&g["folder"]).to_string(), order.unwrap_or(Value::Null));
    }
    Value::Object(out)
}

#[test]
fn new_query_groups_are_numbered_as_desktop_saves_them() {
    let c = corpus();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "PqCheck"}));
    for g in ["Sources", "Shaped", "Shaped\\More"] {
        run(&mut s, "query_group.add", json!({"folder": g}));
    }
    assert_eq!(group_orders(&s), c["saved"]["group_order"]);
}

#[test]
fn move_up_writes_the_order_desktop_saved() {
    let c = corpus();
    let saved = &c["saved"];
    let order: Vec<&str> = saved["query_order_bicraft"]
        .as_array()
        .unwrap()
        .iter()
        .map(text)
        .collect();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "PqCheck"}));
    let queries: Vec<Value> = order
        .iter()
        .map(|n| json!({"name": n, "expression": "let\n    Source = 1\nin\n    Source"}))
        .collect();
    let loads: Vec<Value> = order.iter().map(|n| json!({"name": n, "load": false})).collect();
    // Desktop's pane: the moved query and the one above it in group Shaped
    let moves: Vec<Value> = order
        .iter()
        .filter(|n| n.starts_with("T_"))
        .map(|n| json!({"name": n, "group": "Shaped"}))
        .collect();
    run(
        &mut s,
        "query.apply",
        json!({"queries": queries, "loads": loads, "moves": moves, "refresh": false,
            "order": order}),
    );
    run(
        &mut s,
        "query.move",
        json!({"name": saved["move_up"], "to": "up"}),
    );
    let m = s.model.as_ref().unwrap();
    assert_eq!(json!(crate::mquery::query_order(m)), saved["query_order_desktop"]);
}

#[test]
fn step_descriptions_read_and_write_as_desktop_saved_them() {
    let c = corpus();
    let d = &c["saved"]["step_description"];
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "PqCheck"}));
    // Desktop's two `//` lines read as one description of two lines
    let v = run(&mut s, "query.steps", json!({"expression": d["m"]}));
    let step = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == d["step"])
        .unwrap();
    assert_eq!(step["description"], d["typed"]);
    // and the description typed is written as Desktop wrote it
    let bare: String = text(&d["m"])
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let v = run(
        &mut s,
        "query.edit_step",
        json!({"expression": bare, "step": d["step"], "description": d["typed"]}),
    );
    assert_eq!(v["expression"], d["m"]);
}

/// Every step BIcraft wrote that Desktop's editor opened a settings gear on (Pivot column,
/// Append, Choose columns, a value-list filter, Year, Month name and Is even added as columns,
/// Custom column…) has settings in BIcraft too, naming the step it reads.
#[test]
fn steps_desktop_opens_a_gear_on_offer_their_settings() {
    let c = corpus();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "PqCheck"}));
    let mut seen = 0;
    for (query, m) in c["transforms"].as_object().unwrap() {
        let v = run(&mut s, "query.steps", json!({"expression": m}));
        for desktop in c["opened"]["steps"][query].as_array().unwrap() {
            if desktop["gear"] != true {
                continue;
            }
            let ours = v["steps"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == desktop["name"])
                .unwrap();
            assert!(ours["settings"].is_object(), "{query}: {ours}");
            assert!(ours["input"].is_string(), "{query}: {ours}");
            seen += 1;
        }
    }
    assert!(seen >= 20, "{seen}");
}

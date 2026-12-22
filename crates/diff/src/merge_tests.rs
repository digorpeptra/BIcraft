//! Tests of the three-way JSON merge on `model.bim` and PBIR shapes.

use serde_json::{Value, json};

use super::*;

fn pretty(v: &Value) -> String {
    let mut s = serde_json::to_string_pretty(v).unwrap();
    s.push('\n');
    s
}

fn bim() -> Value {
    json!({
        "name": "Model",
        "compatibilityLevel": 1567,
        "model": {
            "culture": "en-US",
            "tables": [
                {"name": "Sales", "lineageTag": "t-sales",
                 "columns": [
                    {"name": "Amount", "dataType": "int64", "sourceColumn": "Amount", "lineageTag": "c-amount"},
                    {"name": "Qty", "dataType": "int64", "sourceColumn": "Qty", "lineageTag": "c-qty"}
                 ],
                 "measures": [
                    {"name": "Total", "expression": "SUM(Sales[Amount])", "lineageTag": "m-total"},
                    {"name": "Count", "expression": "COUNTROWS(Sales)", "lineageTag": "m-count"}
                 ]},
                {"name": "Date", "lineageTag": "t-date", "columns": [{"name": "Date", "dataType": "dateTime", "sourceColumn": "Date"}]}
            ]
        }
    })
}

fn measures(v: &Value) -> &Vec<Value> {
    v["model"]["tables"][0]["measures"].as_array().unwrap()
}

fn merged(b: &Value, o: &Value, t: &Value) -> (Value, Vec<Conflict>, String) {
    let m = merge_json(&pretty(b), &pretty(o), &pretty(t)).unwrap();
    let v: Value = serde_json::from_str(&m.text).unwrap();
    (v, m.conflicts, m.text)
}

#[test]
fn measures_added_on_both_sides_merge_clean() {
    let b = bim();
    let (mut o, mut t) = (b.clone(), b.clone());
    o["model"]["tables"][0]["measures"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Margin", "expression": "1"}));
    t["model"]["tables"][0]["measures"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Profit", "expression": "2"}));
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    let names: Vec<&str> = measures(&v).iter().filter_map(|m| m["name"].as_str()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    for want in ["Total", "Count", "Margin", "Profit"] {
        assert!(names.contains(&want), "{names:?}");
    }
}

#[test]
fn one_expression_changed_on_both_sides_is_a_conflict_and_ours_stays() {
    let b = bim();
    let (mut o, mut t) = (b.clone(), b.clone());
    o["model"]["tables"][0]["measures"][0]["expression"] = json!("SUM(Sales[Amount]) * 2");
    t["model"]["tables"][0]["measures"][0]["expression"] = json!("SUM(Sales[Amount]) + 1");
    t["model"]["tables"][0]["measures"][1]["expression"] = json!("COUNTROWS(Sales) + 0");
    let (v, conflicts, _) = merged(&b, &o, &t);
    let [c] = conflicts.as_slice() else {
        panic!("{conflicts:?}");
    };
    assert_eq!(c.path, "model.tables[Sales].measures[Total]");
    assert_eq!(c.property, "expression");
    assert_eq!(c.base, Some(json!("SUM(Sales[Amount])")));
    assert_eq!(c.ours, Some(json!("SUM(Sales[Amount]) * 2")));
    assert_eq!(c.theirs, Some(json!("SUM(Sales[Amount]) + 1")));
    assert_eq!(measures(&v)[0]["expression"], "SUM(Sales[Amount]) * 2");
    assert_eq!(measures(&v)[1]["expression"], "COUNTROWS(Sales) + 0");
}

#[test]
fn a_reorder_on_one_side_and_an_edit_on_the_other_merge_clean_in_ours_order() {
    let b = bim();
    let mut reordered = b.clone();
    reordered["model"]["tables"].as_array_mut().unwrap().reverse();
    reordered["model"]["tables"][1]["columns"]
        .as_array_mut()
        .unwrap()
        .reverse();
    let mut edited = b.clone();
    edited["model"]["tables"][0]["measures"][0]["formatString"] = json!("#,0");
    for (o, t) in [(&reordered, &edited), (&edited, &reordered)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let tables: Vec<&str> = v["model"]["tables"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        let want_first = o["model"]["tables"][0]["name"].as_str().unwrap();
        assert_eq!(tables.first(), Some(&want_first), "ours' order");
        let sales = v["model"]["tables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "Sales")
            .unwrap();
        assert_eq!(sales["measures"][0]["formatString"], "#,0");
    }
    // a reorder alone against an unchanged side is ours, byte for byte
    let m = merge_json(&pretty(&b), &pretty(&reordered), &pretty(&b)).unwrap();
    assert_eq!(m.text, pretty(&reordered));
}

#[test]
fn a_rename_by_lineage_tag_and_an_edit_on_the_other_side_both_apply() {
    let b = bim();
    let mut renamed = b.clone();
    renamed["model"]["tables"][0]["measures"][0]["name"] = json!("Total Sales");
    let mut edited = b.clone();
    edited["model"]["tables"][0]["measures"][0]["expression"] = json!("SUMX(Sales, Sales[Amount])");
    for (o, t) in [(&renamed, &edited), (&edited, &renamed)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let ms = measures(&v);
        assert_eq!(ms.len(), 2, "{ms:?}");
        assert_eq!(ms[0]["name"], "Total Sales");
        assert_eq!(ms[0]["expression"], "SUMX(Sales, Sales[Amount])");
    }
}

#[test]
fn identical_sides_and_formatting_follow_ours() {
    let b = bim();
    let mut o = b.clone();
    o["model"]["culture"] = json!("fr-FR");
    let ours = pretty(&o).replace('\n', "\r\n");
    assert_eq!(merge_json(&pretty(&b), &ours, &ours).unwrap().text, ours);
    // a merge that changes something keeps ours' CRLF, final newline and indentation
    let mut t = b.clone();
    t["compatibilityLevel"] = json!(1600);
    let ours4 = {
        let mut buf = Vec::new();
        let f = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, f);
        serde::Serialize::serialize(&o, &mut ser).unwrap();
        String::from_utf8(buf).unwrap().replace('\n', "\r\n") + "\r\n"
    };
    let m = merge_json(&pretty(&b), &ours4, &pretty(&t)).unwrap();
    assert!(
        m.text.contains("\r\n    \"compatibilityLevel\": 1600,\r\n"),
        "{}",
        m.text
    );
    assert!(m.text.ends_with("}\r\n"));
    assert!(!m.text.replace("\r\n", "").contains('\n'));
}

#[test]
fn a_visual_moved_on_one_side_and_retitled_on_the_other_merges_clean() {
    let b = json!({
        "$schema": "https://example.invalid/visualContainer/2.0.0/schema.json",
        "name": "v1",
        "position": {"x": 10, "y": 20, "z": 0, "width": 300, "height": 200},
        "visual": {
            "visualType": "clusteredColumnChart",
            "visualContainerObjects": {
                "title": [{"properties": {"text": {"expr": {"Literal": {"Value": "'Sales'"}}}}}]
            }
        }
    });
    let mut moved = b.clone();
    moved["position"]["x"] = json!(110);
    moved["position"]["y"] = json!(220);
    let mut retitled = b.clone();
    retitled["visual"]["visualContainerObjects"]["title"][0]["properties"]["text"]["expr"]["Literal"]["Value"] =
        json!("'Revenue'");
    retitled["$schema"] = json!("https://example.invalid/visualContainer/2.1.0/schema.json");
    moved["$schema"] = json!("https://example.invalid/visualContainer/2.2.0/schema.json");
    let (v, conflicts, _) = merged(&b, &moved, &retitled);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(v["position"]["x"], 110);
    assert_eq!(
        v["visual"]["visualContainerObjects"]["title"][0]["properties"]["text"]["expr"]["Literal"]["Value"],
        "'Revenue'"
    );
    // the schema URL changed on both sides: ours', not a conflict
    assert_eq!(v["$schema"], moved["$schema"]);
}

#[test]
fn page_order_merges_as_a_set_and_deletions_follow_the_rules() {
    let b = json!({"pageOrder": ["a", "b", "c"], "activePageName": "a"});
    let o = json!({"pageOrder": ["a", "b", "c", "d"], "activePageName": "a"});
    let t = json!({"pageOrder": ["a", "e", "b"], "activePageName": "a"});
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(v["pageOrder"], json!(["a", "e", "b", "d"]));
    // an item deleted on one side and changed on the other
    let b = bim();
    let mut gone = b.clone();
    gone["model"]["tables"][0]["measures"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    let mut changed = b.clone();
    changed["model"]["tables"][0]["measures"][1]["expression"] = json!("1");
    for (o, t, kept) in [(&gone, &changed, 1), (&changed, &gone, 2)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(conflicts[0].path, "model.tables[Sales].measures[Count]");
        assert_eq!(conflicts[0].property, "object");
        assert_eq!(measures(&v).len(), kept);
    }
    // deleted on one side, unchanged on the other: deleted
    let (v, conflicts, _) = merged(&b, &b.clone(), &gone);
    assert!(conflicts.is_empty());
    assert_eq!(measures(&v).len(), 1);
}

#[test]
fn hostile_input_is_an_error_or_bounded() {
    assert!(merge_json("{}", "{", "{\"a\": 1}").is_err());
    assert!(merge_json("{}", "[]", &"x".repeat(MAX_BYTES + 1)).is_err());
    // nesting past MAX_DEPTH is compared whole: a conflict, not a stack overflow
    let nest = |leaf: &str| format!("{}{leaf}{}", "{\"a\":".repeat(100), "}".repeat(100));
    let m = merge_json(&nest("0"), &nest("1"), &nest("2")).unwrap();
    assert_eq!(m.conflicts.len(), 1);
    // duplicate names fall back to merging index by index
    let b = json!({"items": [{"name": "x", "v": 0}, {"name": "x", "v": 0}]});
    let o = json!({"items": [{"name": "x", "v": 1}, {"name": "x", "v": 0}]});
    let t = json!({"items": [{"name": "x", "v": 0}, {"name": "x", "v": 2}]});
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(v["items"], json!([{"name": "x", "v": 1}, {"name": "x", "v": 2}]));
}

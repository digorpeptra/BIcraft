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

/// The values of `v` at `path` (`a/b/0/c`).
fn at<'v>(v: &'v Value, path: &str) -> &'v Value {
    v.pointer(&format!("/{path}"))
        .unwrap_or_else(|| panic!("no {path} in {v}"))
}

#[test]
fn an_expression_changed_on_both_sides_is_one_value() {
    // a colour bound to a measure on one side, to a column on the other: merged key by key the
    // result would hold both kinds, which no reader takes
    let color = |expr: Value| {
        json!({"objects": {"card": [{"properties": {"color": {"expr": expr}}}]},
               "query": {"field": {"Column": {"Property": "A"}}}})
    };
    let b = color(json!({"Literal": {"Value": "'#112233'"}}));
    let o = color(json!({"Measure": {"Property": "Colour"}}));
    let t = color(json!({"Column": {"Property": "Colour"}}));
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].property, "expr");
    assert_eq!(
        at(&v, "objects/card/0/properties/color/expr"),
        &json!({"Measure": {"Property": "Colour"}})
    );
}

#[test]
fn formatting_added_on_both_sides_is_matched_by_its_selector() {
    let point = |member: &str, color: &str| {
        json!({"selector": {"metadata": member},
               "properties": {"fill": {"expr": {"Literal": {"Value": color}}}}})
    };
    let b = json!({"objects": {"dataPoint": [point("a", "'1'")]}});
    let o = json!({"objects": {"dataPoint": [point("a", "'1'"), point("b", "'2'")]}});
    let t = json!({"objects": {"dataPoint": [point("c", "'3'"), point("a", "'9'")]}});
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let list = v["objects"]["dataPoint"].as_array().unwrap();
        assert_eq!(list.len(), 3, "{list:?}");
        for want in [point("a", "'9'"), point("b", "'2'"), point("c", "'3'")] {
            assert!(list.contains(&want), "{want} in {list:?}");
        }
    }
}

#[test]
fn fields_added_to_one_visual_on_both_sides_are_all_there() {
    let field = |r: &str| json!({"field": {"Measure": {"Property": r}}, "queryRef": r});
    let state = |refs: &[&str]| {
        let p: Vec<Value> = refs.iter().map(|r| field(r)).collect();
        json!({"visual": {"query": {"queryState": {"Values": {"projections": p}}}}})
    };
    let refs = |v: &Value| -> Vec<String> {
        at(v, "visual/query/queryState/Values/projections")
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["queryRef"].as_str().unwrap().to_string())
            .collect()
    };
    let b = state(&["A", "B"]);
    let o = state(&["A", "B", "C"]);
    let t = state(&["A", "B", "D"]);
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    let (w, _, _) = merged(&b, &t, &o);
    assert_eq!(refs(&v), refs(&w), "the same columns in the same order");
    assert_eq!(refs(&v).len(), 4);
    // columns reordered on one side, one added on the other
    let moved = state(&["B", "A"]);
    for (x, y) in [(&moved, &o), (&o, &moved)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(refs(&v), ["B", "C", "A"]);
    }
}

#[test]
fn a_page_order_changed_on_one_side_survives_a_page_added_on_the_other() {
    let order = |l: &[&str]| json!({"pageOrder": l, "activePageName": l[0]});
    let b = order(&["a", "b", "c"]);
    let moved = order(&["c", "a", "b"]);
    let added = order(&["a", "b", "c", "d"]);
    for (o, t) in [(&moved, &added), (&added, &moved)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(v["pageOrder"], json!(["c", "d", "a", "b"]));
    }
    // two different orders: a conflict, ours' stays
    let other = order(&["b", "a", "c"]);
    let (v, conflicts, _) = merged(&b, &moved, &other);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].property, "pageOrder");
    assert_eq!(v["pageOrder"], json!(["c", "a", "b"]));
}

#[test]
fn queries_added_on_both_sides_are_all_in_the_query_order() {
    let model = |order: &str, tool: &str| {
        json!({"model": {"annotations": [
            {"name": "PBI_QueryOrder", "value": order},
            {"name": "PBI_ProTooling", "value": tool},
            {"name": "PBIDesktopVersion", "value": tool}]}})
    };
    let b = model(r#"["Sales","Date"]"#, "1");
    let o = model(r#"["Sales","Date","Stores"]"#, "2");
    let t = model(r#"["Sales","Budget","Date"]"#, "3");
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(
        at(&v, "model/annotations/0/value"),
        r#"["Sales","Budget","Date","Stores"]"#
    );
    // the tool's own stamps are not a conflict
    assert_eq!(at(&v, "model/annotations/1/value"), "2");
}

#[test]
fn unchanged_values_keep_the_digits_and_escapes_of_ours() {
    let text = |x: &str, title: &str| {
        [
            "{",
            &format!("  \"x\": {x},"),
            "  \"y\": 330.90909090909093,",
            "  \"n\": 123456789012345678901234567890,",
            "  \"e\": \"it\\u0027s\",",
            &format!("  \"title\": \"{title}\""),
            "}\n",
        ]
        .join("\n")
    };
    let m = merge_json(&text("1.0", "a"), &text("2.50", "a"), &text("1.0", "b")).unwrap();
    assert!(m.conflicts.is_empty());
    assert_eq!(m.text, text("2.50", "b"));
}

#[test]
fn a_file_added_on_both_sides_has_no_base() {
    // git hands its driver an empty file for the missing base
    let o = json!({"name": "e", "entities": [{"name": "Sales", "measures": [{"name": "A"}]}]});
    let t = json!({"name": "e", "entities": [{"name": "Sales", "measures": [{"name": "B"}]}]});
    let m = merge_json("", &pretty(&o), &pretty(&t)).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let v: Value = serde_json::from_str(&m.text).unwrap();
    assert_eq!(at(&v, "entities/0/measures").as_array().unwrap().len(), 2);
}

#[test]
fn one_measure_added_on_both_sides_with_two_lineage_tags_is_one_measure() {
    let b = bim();
    let with = |tag: &str| {
        let mut v = b.clone();
        v["model"]["tables"][0]["measures"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "Margin", "expression": "1", "lineageTag": tag}));
        v
    };
    let (v, conflicts, _) = merged(&b, &with("x"), &with("y"));
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(measures(&v).len(), 3);
    assert_eq!(measures(&v)[2]["lineageTag"], "x");
}

#[test]
fn a_renamed_object_is_followed_past_a_new_one_of_its_old_name() {
    let b = bim();
    // ours renames Total and gives its name to a new measure; theirs edits Total
    let mut o = b.clone();
    o["model"]["tables"][0]["measures"][0]["name"] = json!("Total Sales");
    o["model"]["tables"][0]["measures"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "Total", "expression": "[Total Sales] + 1", "lineageTag": "m-new"}));
    let mut t = b.clone();
    t["model"]["tables"][0]["measures"][0]["expression"] = json!("SUMX(Sales, Sales[Amount])");
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert!(conflicts.is_empty(), "{conflicts:?}");
    let by = |n: &str| measures(&v).iter().find(|m| m["name"] == n).unwrap().clone();
    assert_eq!(by("Total Sales")["expression"], "SUMX(Sales, Sales[Amount])");
    assert_eq!(by("Total")["expression"], "[Total Sales] + 1");
}

#[test]
fn a_legacy_visual_moved_and_retitled_merges_inside_its_configuration() {
    // the legacy report.json holds each visual's configuration as JSON text
    let visual = |name: &str, x: i64, title: &str| {
        json!({"x": x, "y": 0, "filters": "[]", "config": serde_json::to_string(&json!({
            "name": name,
            "layouts": [{"id": 0, "position": {"x": x, "y": 0}}],
            "singleVisual": {"visualType": "card", "title": title}
        })).unwrap()})
    };
    let report = |v: Vec<Value>| json!({"sections": [{"name": "p", "visualContainers": v}]});
    let b = report(vec![visual("v1", 0, "One"), visual("v2", 0, "Two")]);
    // ours moves v1; theirs retitles it, moves v2 and adds v3 in front
    let o = report(vec![visual("v1", 50, "One"), visual("v2", 0, "Two")]);
    let t = report(vec![
        visual("v3", 7, "Three"),
        visual("v1", 0, "Uno"),
        visual("v2", 90, "Two"),
    ]);
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let list = at(&v, "sections/0/visualContainers").as_array().unwrap();
        assert_eq!(list.len(), 3);
        for want in [
            visual("v1", 50, "Uno"),
            visual("v2", 90, "Two"),
            visual("v3", 7, "Three"),
        ] {
            assert!(list.contains(&want), "{want}\nin {list:#?}");
        }
    }
    // the title changed on both sides: one conflict, named by its place in the configuration
    let o = report(vec![visual("v1", 50, "Un"), visual("v2", 0, "Two")]);
    let (v, conflicts, _) = merged(&b, &o, &t);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].property, "title");
    assert_eq!(
        (&conflicts[0].ours, &conflicts[0].theirs),
        (&Some(json!("Un")), &Some(json!("Uno")))
    );
    let list = at(&v, "sections/0/visualContainers").as_array().unwrap();
    assert!(list.contains(&visual("v1", 50, "Un")));
}

#[test]
fn the_higher_format_version_is_kept_whichever_side_has_it() {
    let doc =
        |v: &str| json!({"$schema": format!("https://example.invalid/page/{v}/schema.json"), "version": v});
    let b = doc("2.0.0");
    let (o, t) = (doc("2.9.0"), doc("2.10.0"));
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(v, t);
    }
}

/// The document who keeps one part of every conflict is left with.
fn keep(marked: &str, theirs: bool) -> String {
    let (mut out, mut part) = (Vec::new(), None);
    for l in marked.lines() {
        match l {
            MARKER_OURS => part = Some(false),
            MARKER_SPLIT => part = Some(true),
            MARKER_THEIRS => part = None,
            _ if part.is_none_or(|p| p == theirs) => out.push(l),
            _ => {}
        }
    }
    out.join("\n")
}

#[test]
fn a_conflict_is_marked_where_it_is_and_either_part_leaves_a_document() {
    let b = json!({"name": "v", "position": {"x": 1, "y": 2}, "gone": {"k": 1}, "last": 1});
    let o = json!({"name": "v", "position": {"x": 5, "y": 2}, "gone": {"k": 2}});
    let t = json!({"name": "v", "position": {"x": 7, "y": 3}, "last": 2});
    let m = merge_json(&pretty(&b), &pretty(&o), &pretty(&t)).unwrap();
    assert_eq!(m.conflicts.len(), 3, "{:?}", m.conflicts);
    let value = |s: &str| serde_json::from_str::<Value>(s).unwrap_or_else(|e| panic!("{e}\n{s}"));
    let ours = json!({"name": "v", "position": {"x": 5, "y": 3}, "gone": {"k": 2}});
    let theirs = json!({"name": "v", "position": {"x": 7, "y": 3}, "last": 2});
    assert_eq!(value(&m.text), ours);
    assert_eq!(value(m.theirs()), theirs);
    assert_eq!(value(&keep(m.marked(), false)), ours, "{}", m.marked());
    assert_eq!(value(&keep(m.marked(), true)), theirs, "{}", m.marked());
    // around the two lines of `x` only
    let lines: Vec<&str> = m.marked().lines().collect();
    let open = lines.iter().position(|l| *l == MARKER_OURS).unwrap();
    assert_eq!(
        &lines[open..open + 5],
        &[
            MARKER_OURS,
            "    \"x\": 5,",
            MARKER_SPLIT,
            "    \"x\": 7,",
            MARKER_THEIRS
        ]
    );
    // without a conflict there is nothing to mark
    let clean = merge_json(&pretty(&b), &pretty(&b), &pretty(&t)).unwrap();
    assert_eq!(
        (clean.marked(), clean.theirs()),
        (clean.text.as_str(), clean.text.as_str())
    );
}

#[test]
fn calculation_items_added_on_both_sides_are_numbered_apart() {
    let group = |items: &[(&str, u64)]| {
        let items: Vec<Value> = items
            .iter()
            .map(|(n, i)| json!({"name": n, "ordinal": i}))
            .collect();
        json!({"calculationGroup": {"calculationItems": items}})
    };
    let b = group(&[("Now", 0), ("YTD", 1)]);
    let o = group(&[("Now", 0), ("YTD", 1), ("PY", 2)]);
    // theirs puts its own first
    let t = group(&[("Now", 1), ("YTD", 2), ("MTD", 0)]);
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let items = at(&v, "calculationGroup/calculationItems").as_array().unwrap();
        let mut order: Vec<(u64, &str)> = items
            .iter()
            .map(|i| (i["ordinal"].as_u64().unwrap(), i["name"].as_str().unwrap()))
            .collect();
        order.sort_unstable();
        assert_eq!(order, [(0, "MTD"), (1, "Now"), (2, "YTD"), (3, "PY")]);
    }
}

#[test]
fn one_relationship_added_on_both_sides_is_one_relationship() {
    let model = |r: Vec<Value>| json!({"model": {"relationships": r}});
    let rel = |name: &str, to: &str| json!({"name": name, "fromTable": "Sales", "fromColumn": "K", "toTable": to, "toColumn": "K"});
    let b = model(vec![rel("r0", "Date")]);
    let o = model(vec![rel("r0", "Date"), rel("r1", "Stores")]);
    let t = model(vec![
        rel("r0", "Date"),
        rel("r2", "stores"),
        rel("r3", "Products"),
    ]);
    let (v, conflicts, _) = merged(&b, &o, &t);
    // the same columns, spelt in two ways: said, not doubled
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    let names: Vec<&str> = at(&v, "model/relationships")
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(names.contains(&"r1") && !names.contains(&"r2"), "{names:?}");
}

#[test]
fn a_page_a_conflict_keeps_stays_in_the_page_order() {
    let b = json!({"pageOrder": ["a", "b", "c"]});
    let t = json!({"pageOrder": ["a"]});
    let keep = |list: &str, page: &str| list == "pageOrder" && page == "b";
    for (o, t) in [(&b, &t), (&t, &b)] {
        let m = merge_json_keeping(&pretty(&b), &pretty(o), &pretty(t), &keep).unwrap();
        let v: Value = serde_json::from_str(&m.text).unwrap();
        assert_eq!(v["pageOrder"], json!(["a", "b"]));
        assert!(m.conflicts.is_empty());
    }
}

#[test]
fn a_file_saved_again_says_the_same() {
    let a = json!({"$schema": "x/1.0.0/schema.json", "name": "p", "filters": [{"name": "f"}, {"name": "g"}]});
    let b = json!({"filters": [{"name": "g"}, {"name": "f"}], "name": "p", "$schema": "x/2.0.0/schema.json"});
    assert!(same_json(&pretty(&a), &b.to_string()));
    let c = json!({"name": "q", "filters": [{"name": "f"}, {"name": "g"}]});
    assert!(!same_json(&pretty(&a), &pretty(&c)));
    assert!(!same_json("{", "{}"));
}

#[test]
fn a_list_emptied_on_one_side_takes_what_the_other_side_adds() {
    // the writers leave an empty list out, so its last item takes it with it
    let model = |names: &[&str]| {
        let mut v = json!({"model": {"culture": "en-US"}});
        if !names.is_empty() {
            v["model"]["relationships"] = names
                .iter()
                .map(|n| json!({"name": n, "isActive": n.len() == 2}))
                .collect();
        }
        v
    };
    let (b, gone, added) = (model(&["r1", "r2"]), model(&[]), model(&["r1", "r2", "r3"]));
    for (o, t) in [(&gone, &added), (&added, &gone)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(v, model(&["r3"]));
    }
    // each side deletes one of the two
    let (v, conflicts, _) = merged(&b, &model(&["r1"]), &model(&["r2"]));
    assert!(conflicts.is_empty(), "{conflicts:?}");
    assert_eq!(v, gone);
    // one of the items changed on the other side is a conflict on that item alone
    let mut edited = b.clone();
    edited["model"]["relationships"][1]["isActive"] = json!(false);
    let (v, conflicts, _) = merged(&b, &gone, &edited);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(conflicts[0].path, "model.relationships[r2]");
    assert_eq!(v, gone, "no list where nothing is left of it");
    let m = merge_json(&pretty(&b), &pretty(&gone), &pretty(&edited)).unwrap();
    let value = |s: &str| serde_json::from_str::<Value>(s).unwrap_or_else(|e| panic!("{e}\n{s}"));
    assert_eq!(value(&keep(m.marked(), false)), gone);
    assert_eq!(value(&keep(m.marked(), true)), value(m.theirs()));
    assert_eq!(
        value(m.theirs())["model"]["relationships"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // formatting: the last entry gone on one side, another card formatted on the other
    let visual = |cards: Value| {
        let mut v = json!({"visual": {"visualType": "card"}});
        if cards != json!({}) {
            v["visual"]["objects"] = cards;
        }
        v
    };
    let entry = json!([{"properties": {"show": 1}}]);
    let (b, gone) = (visual(json!({"title": entry})), visual(json!({})));
    let added = visual(json!({"title": entry, "border": entry}));
    for (o, t) in [(&gone, &added), (&added, &gone)] {
        let (v, conflicts, _) = merged(&b, o, t);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(v, visual(json!({"border": entry})));
    }
}

#[test]
fn pages_added_to_a_legacy_report_on_both_sides_have_places_of_their_own() {
    let report = |pages: &[(&str, u64)]| {
        let pages: Vec<Value> = pages
            .iter()
            .map(|(n, i)| json!({"name": n, "ordinal": i}))
            .collect();
        json!({"sections": pages})
    };
    let b = report(&[("a", 0), ("b", 1)]);
    let (o, t) = (
        report(&[("a", 0), ("b", 1), ("mine", 2)]),
        report(&[("a", 1), ("b", 0), ("yours", 2)]),
    );
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        let mut order: Vec<(u64, String)> = at(&v, "sections")
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["ordinal"].as_u64().unwrap(),
                    p["name"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        order.sort();
        let names: Vec<&str> = order.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["b", "mine", "a", "yours"]);
        assert_eq!(order.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }
    // a page deleted on one side, its place alone changed on the other: deleted
    let gone = report(&[("b", 0)]);
    for (x, y) in [(&gone, &t), (&t, &gone)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(at(&v, "sections").as_array().unwrap().len(), 2);
    }
}

#[test]
fn the_indentation_is_the_step_between_levels() {
    // a compact document around a part laid out on its own lines, three levels deep
    let ours =
        "{\"a\":1,\"l\":[{\n      \"name\": \"x\",\n      \"o\": {\n        \"k\": 1\n      }\n    }]}";
    let base = ours.replace("\"a\":1", "\"a\":0");
    let theirs = base.replace("\"k\": 1", "\"k\": 2");
    let m = merge_json(&base, ours, &theirs).unwrap();
    assert!(
        m.text.starts_with("{\n  \"a\": 1,\n  \"l\": [\n    {\n"),
        "{}",
        m.text
    );
    let tabs = "{\n\t\"a\": {\n\t\t\"b\": 1\n\t},\n\t\"c\": 1\n}";
    let m = merge_json(
        &tabs.replace("\"c\": 1", "\"c\": 0"),
        tabs,
        &tabs
            .replace("\"b\": 1", "\"b\": 2")
            .replace("\"c\": 1", "\"c\": 0"),
    )
    .unwrap();
    assert_eq!(m.text, tabs.replace("\"b\": 1", "\"b\": 2"));
}

#[test]
fn fields_added_to_one_legacy_visual_on_both_sides_are_all_there() {
    // a legacy visual lists its fields by role, and selects each in its query
    let visual = |fields: &[&str]| {
        let refs: Vec<Value> = fields.iter().map(|f| json!({"queryRef": f})).collect();
        let select: Vec<Value> = fields
            .iter()
            .map(|f| json!({"Name": f, "Measure": {"Property": f}}))
            .collect();
        let config = json!({"name": "v", "singleVisual": {
            "projections": {"Values": refs}, "prototypeQuery": {"Version": 2, "Select": select}}});
        json!({"sections": [{"name": "p", "visualContainers": [{"x": 1, "config": config.to_string()}]}]})
    };
    let (b, o, t) = (visual(&["A"]), visual(&["A", "B"]), visual(&["A", "C"]));
    for (x, y) in [(&o, &t), (&t, &o)] {
        let (v, conflicts, _) = merged(&b, x, y);
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(v, visual(&["A", "B", "C"]));
    }
    // moved on one side, one more on the other
    let (v, conflicts, _) = merged(
        &visual(&["A", "B"]),
        &visual(&["B", "A"]),
        &visual(&["A", "B", "C"]),
    );
    assert!(conflicts.is_empty(), "{conflicts:?}");
    let config: Value =
        serde_json::from_str(at(&v, "sections/0/visualContainers/0/config").as_str().unwrap()).unwrap();
    assert_eq!(
        at(&config, "singleVisual/projections/Values"),
        &json!([{"queryRef": "B"}, {"queryRef": "C"}, {"queryRef": "A"}])
    );
}

/// A conflict on one level leaves the others numbered apart, with either side's way out of it.
#[test]
fn levels_beside_a_conflict_are_numbered_apart() {
    let level = |n: &str, i: usize, c: &str| json!({"name": n, "ordinal": i, "column": c});
    let doc = |levels: Vec<Value>| {
        pretty(&json!({"model": {"tables": [{"name": "T",
        "hierarchies": [{"name": "H", "levels": levels}]}]}}))
    };
    let base = doc(vec![level("A", 0, "a"), level("B", 1, "b"), level("C", 2, "c")]);
    let ours = doc(vec![
        level("A", 0, "a"),
        level("B", 1, "other"),
        level("C", 2, "c"),
        level("X", 3, "x"),
    ]);
    let theirs = doc(vec![level("A", 0, "a"), level("C", 1, "c"), level("Y", 2, "y")]);
    for (o, t) in [(&ours, &theirs), (&theirs, &ours)] {
        let m = merge_json(&base, o, t).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        for text in [
            &m.text,
            m.theirs(),
            &keep(m.marked(), false),
            &keep(m.marked(), true),
        ] {
            let v: Value = serde_json::from_str(text).unwrap();
            let levels = v["model"]["tables"][0]["hierarchies"][0]["levels"]
                .as_array()
                .unwrap();
            let numbers: Vec<u64> = levels.iter().map(|l| l["ordinal"].as_u64().unwrap()).collect();
            assert!(numbers.is_sorted_by(|a, b| a < b), "{numbers:?} {text}");
        }
    }
}

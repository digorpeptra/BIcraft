//! The viewer's interactions (`view.interact`) on a synthetic model with literal tables: slicer
//! clicks, cross-filtering with `visualInteractions`, Ctrl+click, "Apply all slicers", "Clear
//! all slicers", page navigation, and the rule that nothing reaches the report.

use bicraft_report::Report;
use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Product, Amount, Qty) many-to-one Product(Product, Category). Total = 1162.5;
/// Wheels = 1150.5 (Bike 150.5, Car 1000), Toys = 5, Kite (no product row) = 7.
fn shop() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Product", "Amount", "Qty"}, {{"Bike", 100, 1}, {"Bike", 50.5, 2}, {"Car", 1000, 1}, {"Ball", 5, 10}, {"Kite", 7, 1}})"#;
    let product =
        r#"#table({"Product", "Category"}, {{"Bike", "Wheels"}, {"Car", "Wheels"}, {"Ball", "Toys"}})"#;
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "table.add",
            json!({"name": "Product", "partition": {"source_type": "m", "expression": product}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Qty", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Category", "data_type": "string"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.add", json!({"display_name": "Second"})),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

fn add_visual(s: &mut Session, page: &str, visual_type: &str, fields: Value) -> String {
    let r = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": visual_type, "x": 0, "y": 0, "width": 100, "height": 100,
               "fields": fields}),
    );
    r.get("visual")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no visual name in {r}"))
}

fn page_name(s: &Session, display: &str) -> String {
    s.report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.display_name == display))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| panic!("no page {display}"))
}

/// Edits the report directly (what Desktop would have written).
fn edit(s: &mut Session, f: impl FnOnce(&mut Report)) {
    if let Some(r) = s.report.as_mut() {
        f(r);
    }
    s.revision += 1;
}

fn visual_json(snap: &Value, visual: &str) -> Value {
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == visual {
                return v;
            }
        }
    }
    panic!("visual {visual} not in the snapshot")
}

fn rows_of(snap: &Value, visual: &str) -> Vec<Value> {
    let d = visual_json(snap, visual)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    d["rows"].as_array().cloned().unwrap_or_default()
}

fn rows(s: &Session, visual: &str) -> Vec<Value> {
    rows_of(&s.snapshot(), visual)
}

fn act(s: &mut Session, p: Value) -> Value {
    run(s, "view.interact", p)
}

#[test]
fn slicer_clicks_follow_desktop_and_never_touch_the_report() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let stored = s.report.clone();
    let (revision, dirty) = (s.revision, (s.dirty, s.report_dirty));
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);

    // a click selects that item alone
    let r = act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    assert_eq!(r["changed"], true);
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1150.5])]);
    assert_eq!(
        visual_json(&snap, &slicer)["slicer"]["selected"],
        json!(["Wheels"])
    );
    // the slicer is not filtered by its own selection; its blank item is the sales of Kite, which has
    // no product row (`VALUES`, docs/dev/interaction-oracle.md rule 3)
    assert_eq!(
        rows_of(&snap, &slicer),
        vec![json!([null]), json!(["Toys"]), json!(["Wheels"])]
    );
    // Ctrl+click adds an item; a plain click on another one replaces the selection
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys", "ctrl": true}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1155.5])]);
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "toys"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([5])]);
    // a click on the only selected item clears the selection
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    // a blank item is selectable
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": null}),
    );
    assert_eq!(rows(&s, &card), vec![json!([7])]);
    // "Select all" clears it
    act(
        &mut s,
        json!({"action": "slicer_select_all", "page": main, "visual": slicer}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);

    // the report, the dirty flags and the revision never move
    assert_eq!(s.report, stored);
    assert_eq!(s.revision, revision);
    assert_eq!((s.dirty, s.report_dirty), dirty);
    assert!(s.execute("view.interact", &json!({"action": "nope"})).is_err());
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "slicer_toggle", "page": main, "visual": card, "value": 1})
        )
        .is_err()
    );
}

#[test]
fn single_select_and_ctrl_free_multi_select() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let set = |s: &mut Session, prop: &str, value: &str| {
        let (sl, prop, value) = (slicer.clone(), prop.to_string(), value.to_string());
        edit(s, |r| {
            for p in &mut r.pages {
                for v in &mut p.visuals {
                    if v.name == sl {
                        let o = v.visual_extra.entry("objects".to_string()).or_insert(json!({}));
                        o["selection"] = json!([{"properties": {prop.as_str(): {"expr": {"Literal": {"Value": value.as_str()}}}}}]);
                    }
                }
            }
        });
    };
    // single select: Ctrl+click still selects one item, a re-click keeps it
    set(&mut s, "strictSingleSelect", "true");
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys", "ctrl": true}),
    );
    assert_eq!(rows(&s, &card), vec![json!([5])]);
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([5])]);
    // "Multi-select with Ctrl" off: a plain click toggles
    act(&mut s, json!({"action": "reset"}));
    set(&mut s, "singleSelect", "false");
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1155.5])]);
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([5])]);
}

#[test]
fn stored_selections_are_the_starting_point() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let sl = slicer.clone();
    edit(&mut s, |r| {
        for p in &mut r.pages {
            for v in &mut p.visuals {
                if v.name == sl {
                    let f = json!({"Version": 2, "From": [{"Name": "p", "Entity": "Product", "Type": 0}],
                        "Where": [{"Condition": {"In": {"Expressions": [{"Column": {"Expression": {"SourceRef": {"Source": "p"}}, "Property": "Category"}}],
                                                         "Values": [[{"Literal": {"Value": "'Wheels'"}}]]}}}]});
                    let o = v.visual_extra.entry("objects".to_string()).or_insert(json!({}));
                    o["general"] = json!([{"properties": {"filter": {"filter": f}}}]);
                }
            }
        }
    });
    assert_eq!(rows(&s, &card), vec![json!([1150.5])]);
    // Ctrl+click adds to the stored selection; clicking the stored item alone clears it
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys", "ctrl": true}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1155.5])]);
    act(&mut s, json!({"action": "reset"}));
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
}

#[test]
fn range_text_and_relative_slicers() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let range = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Sales[Qty]"}]),
    );
    let text = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Sales[Product]"}]),
    );
    let lines = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Lines]"}]),
    );
    act(
        &mut s,
        json!({"action": "slicer_range", "page": main, "visual": range, "from": 2, "to": 10}),
    );
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &lines), vec![json!([2])]);
    let shown = &visual_json(&snap, &range)["slicer"]["range"];
    assert_eq!(
        (shown["from"].as_f64(), shown["to"].as_f64()),
        (Some(2.0), Some(10.0)),
        "{shown}"
    );
    // an open bound
    act(
        &mut s,
        json!({"action": "slicer_range", "page": main, "visual": range, "from": null, "to": 1}),
    );
    assert_eq!(rows(&s, &lines), vec![json!([3])]);
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "slicer_range", "page": main, "visual": range, "from": "x"})
        )
        .is_err()
    );
    act(
        &mut s,
        json!({"action": "slicer_clear", "page": main, "visual": range}),
    );
    assert_eq!(rows(&s, &lines), vec![json!([5])]);
    // a text slicer: contains, without case
    act(
        &mut s,
        json!({"action": "slicer_text", "page": main, "visual": text, "text": "i"}),
    );
    assert_eq!(rows(&s, &lines), vec![json!([3])]);
    act(
        &mut s,
        json!({"action": "slicer_text", "page": main, "visual": text, "text": ""}),
    );
    assert_eq!(rows(&s, &lines), vec![json!([5])]);
    // relative dates need a date column
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "slicer_relative", "page": main, "visual": range,
                                           "range": "last", "duration": 0, "period": "days"})
        )
        .is_err()
    );
}

#[test]
fn data_points_cross_filter_the_page_by_visual_interactions() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let chart = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let other = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Lines]"}]),
    );
    let products = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Product]"}]),
    );
    let all = rows(&s, &chart);

    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let snap = s.snapshot();
    // the other visuals are filtered, slicers too; the source keeps every point
    assert_eq!(rows_of(&snap, &card), vec![json!([1150.5])]);
    assert_eq!(rows_of(&snap, &other), vec![json!([3])]);
    assert_eq!(rows_of(&snap, &products), vec![json!(["Bike"]), json!(["Car"])]);
    assert_eq!(rows_of(&snap, &chart), all);
    let selected = &visual_json(&snap, &chart)["interaction"]["selected"];
    let at = all.iter().position(|r| r[0] == "Wheels").unwrap();
    assert_eq!(selected["rows"], json!([at]));
    assert_eq!(
        visual_json(&snap, &card)["interaction"]["filtered_by"],
        json!(chart)
    );
    assert_eq!(snap["interaction"]["seq"].as_u64(), Some(1));

    // Ctrl+click adds a point, Ctrl+click on it again removes it
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Toys"}], "ctrl": true}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1155.5])]);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Toys"}], "ctrl": true}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1150.5])]);

    // NoFilter turns one target off; HighlightFilter on a card (which cannot highlight) filters
    let (src, a, b) = (chart.clone(), card.clone(), other.clone());
    edit(&mut s, |r| {
        if let Some(p) = r.pages.iter_mut().find(|p| p.display_name == "Main") {
            p.extra.insert(
                "visualInteractions".into(),
                json!([{"source": src, "target": a, "type": "NoFilter"},
                       {"source": src, "target": b, "type": "HighlightFilter"}]),
            );
        }
    });
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
    assert!(visual_json(&snap, &card)["interaction"].is_null());
    assert_eq!(rows_of(&snap, &other), vec![json!([3])]);
    assert_eq!(visual_json(&snap, &other)["interaction"]["mode"], "filter");

    // a click on the only selected point clears it; a click on the background too
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    assert_eq!(rows(&s, &other), vec![json!([5])]);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Toys"}]}),
    );
    assert_eq!(rows(&s, &other), vec![json!([1])]);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": null}),
    );
    assert_eq!(rows(&s, &other), vec![json!([5])]);
    // a measure column is not a grouping value
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 1, "v": 5}]})
        )
        .is_err()
    );
}

#[test]
fn points_over_several_tables_and_slicers_together() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let table = add_visual(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "Sales[Product]"},
               {"role": "Values", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Sales[Qty]"}]),
    );
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": table,
               "point": [{"c": 0, "v": "Wheels"}, {"c": 1, "v": "Bike"}]}),
    );
    assert_eq!(rows(&s, &card), vec![json!([150.5])]);
    // a slicer and the selection both filter the card
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": 2}),
    );
    assert_eq!(rows(&s, &card), vec![json!([50.5])]);
    // and the slicer filters the table the selection came from
    assert_eq!(rows(&s, &table).len(), 1);
}

/// Sales(Product, Region, Amount) many-to-one Product(Product, Category) and Region(Region,
/// Country): two dimensions. Wheels & FR = 1100 (Bike 100, Car 1000), Wheels & DE = 50.5,
/// Toys & DE = 5, Toys & FR = 3.
fn two_dimensions() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Product", "Region", "Amount"}, {{"Bike", "Paris", 100}, {"Bike", "Berlin", 50.5}, {"Car", "Paris", 1000}, {"Ball", "Berlin", 5}, {"Ball", "Paris", 3}})"#;
    let product =
        r#"#table({"Product", "Category"}, {{"Bike", "Wheels"}, {"Car", "Wheels"}, {"Ball", "Toys"}})"#;
    let region = r#"#table({"Region", "Country"}, {{"Paris", "FR"}, {"Berlin", "DE"}})"#;
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "table.add",
            json!({"name": "Product", "partition": {"source_type": "m", "expression": product}}),
        ),
        (
            "table.add",
            json!({"name": "Region", "partition": {"source_type": "m", "expression": region}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Region", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Region", "name": "Country", "data_type": "string"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Region]", "to": "Region[Region]"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

#[test]
fn points_over_several_tables_select_exactly_the_clicked_points() {
    // G29: Ctrl+click (Wheels, FR) then (Toys, DE) in a matrix whose fields come from two
    // tables: the card and the chart see those two points only, not every combination of
    // {Wheels, Toys} x {FR, DE} (1158.5)
    let mut s = two_dimensions();
    let main = page_name(&s, "Main");
    let matrix = add_visual(
        &mut s,
        "Main",
        "pivotTable",
        json!([{"role": "Rows", "field": "Product[Category]"}, {"role": "Columns", "field": "Region[Country]"},
               {"role": "Values", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let chart = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let all = rows(&s, &chart);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": matrix,
               "point": [{"c": 0, "v": "Wheels"}, {"c": 1, "v": "FR"}]}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1100])]);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": matrix, "ctrl": true,
               "point": [{"c": 0, "v": "Toys"}, {"c": 1, "v": "DE"}]}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1105])]);
    // the chart highlights each category's part of the two points, never more than its total
    let snap = s.snapshot();
    let v = visual_json(&snap, &chart);
    assert_eq!(v["interaction"]["mode"], "highlight");
    assert!(v["data"]["note"].is_null(), "{}", v["data"]);
    assert_eq!(rows_of(&snap, &chart), all);
    let hl = v["data"]["highlights"].as_array().cloned().unwrap();
    for (r, h) in all.iter().zip(&hl) {
        let (full, part) = (r[1].as_f64().unwrap(), h[1].as_f64().unwrap());
        assert!(part <= full, "{r} {h}");
        let want = if r[0] == "Wheels" { 1100.0 } else { 5.0 };
        assert_eq!(part, want, "{r}");
    }
}

#[test]
fn points_over_tables_no_one_table_reaches_keep_each_tables_part_of_the_tuples() {
    // G29: a matrix over Product[Category], a disconnected Channel[Name] and Region[Country]:
    // no table reaches all three, so Sales is filtered by the clicked tuples' (Category,
    // Country) parts, (Wheels, FR) and (Toys, DE): 1105, not every combination (1158.5)
    let mut s = two_dimensions();
    let channel = r#"#table({"Name"}, {{"Web"}, {"Shop"}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Channel", "partition": {"source_type": "m", "expression": channel}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Channel", "name": "Name", "data_type": "string"}),
    );
    let main = page_name(&s, "Main");
    let matrix = add_visual(
        &mut s,
        "Main",
        "pivotTable",
        json!([{"role": "Rows", "field": "Product[Category]"}, {"role": "Rows", "field": "Channel[Name]"},
               {"role": "Columns", "field": "Region[Country]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": matrix,
               "point": [{"c": 0, "v": "Wheels"}, {"c": 1, "v": "Web"}, {"c": 2, "v": "FR"}]}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1100])]);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": matrix, "ctrl": true,
               "point": [{"c": 0, "v": "Toys"}, {"c": 1, "v": "Shop"}, {"c": 2, "v": "DE"}]}),
    );
    let snap = s.snapshot();
    assert!(
        visual_json(&snap, &card)["data"]["note"].is_null(),
        "{}",
        visual_json(&snap, &card)["data"]
    );
    assert_eq!(rows(&s, &card), vec![json!([1105])]);
}

#[test]
fn apply_and_clear_all_slicers_buttons() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let apply = add_visual(&mut s, "Main", "actionButton", json!([]));
    let clear = add_visual(&mut s, "Main", "actionButton", json!([]));
    let (a, c) = (apply.clone(), clear.clone());
    edit(&mut s, |r| {
        for p in &mut r.pages {
            for v in &mut p.visuals {
                let kind = if v.name == a {
                    "ApplyAllSlicers"
                } else if v.name == c {
                    "ClearAllSlicers"
                } else {
                    continue;
                };
                v.visual_extra.insert(
                    "visualContainerObjects".into(),
                    json!({"visualLink": [{"properties": {
                        "show": {"expr": {"Literal": {"Value": "true"}}},
                        "type": {"expr": {"Literal": {"Value": format!("'{kind}'")}}}}}]}),
                );
            }
        }
    });
    // the snapshot says what each button does
    let snap = s.snapshot();
    assert_eq!(
        visual_json(&snap, &apply)["interaction"]["button"]["kind"],
        "ApplyAllSlicers"
    );
    assert_eq!(snap["interaction"]["apply_pages"], json!([main]));
    // with an "Apply all slicers" button the change waits
    let r = act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r["pending"], true);
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
    assert_eq!(visual_json(&snap, &slicer)["slicer"]["selected"], json!(["Toys"]));
    assert_eq!(visual_json(&snap, &slicer)["slicer"]["pending"], true);
    assert_eq!(snap["interaction"]["pending_pages"], json!([main]));
    // the button applies it
    act(&mut s, json!({"action": "button", "page": main, "visual": apply}));
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([5])]);
    assert!(visual_json(&snap, &slicer)["slicer"]["pending"].is_null());
    // "Clear all slicers" clears applied and pending selections at once
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels", "ctrl": true}),
    );
    act(&mut s, json!({"action": "button", "page": main, "visual": clear}));
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
    assert!(visual_json(&snap, &slicer)["slicer"]["selected"].is_null());
    // a button without an action is refused
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "button", "page": main, "visual": card})
        )
        .is_err()
    );
}

#[test]
fn navigation_keeps_each_pages_state() {
    let mut s = shop();
    let (main, second) = (page_name(&s, "Main"), page_name(&s, "Second"));
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let card2 = add_visual(
        &mut s,
        "Second",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let nav = add_visual(&mut s, "Main", "actionButton", json!([]));
    let (n, target, home) = (nav.clone(), second.clone(), main.clone());
    edit(&mut s, |r| {
        r.active_page = Some(home);
        for p in &mut r.pages {
            for v in &mut p.visuals {
                if v.name == n {
                    v.visual_extra.insert(
                        "visualContainerObjects".into(),
                        json!({"visualLink": [{"properties": {
                            "type": {"expr": {"Literal": {"Value": "'PageNavigation'"}}},
                            "navigationSection": {"expr": {"Literal": {"Value": format!("'{target}'")}}}}}]}),
                    );
                }
            }
        }
    });
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
    );
    act(&mut s, json!({"action": "button", "page": main, "visual": nav}));
    let snap = s.snapshot();
    assert_eq!(snap["report"]["active_page"], json!(second));
    // a slicer filters its own page only
    assert_eq!(rows_of(&snap, &card2), vec![json!([1162.5])]);
    act(&mut s, json!({"action": "back"}));
    let snap = s.snapshot();
    assert_eq!(snap["report"]["active_page"], json!(main));
    assert_eq!(rows_of(&snap, &card), vec![json!([5])]);
    // by display name, and the state listing
    act(&mut s, json!({"action": "page", "page": "Second"}));
    let st = run(&mut s, "view.interactions", json!({}));
    assert_eq!(st["page"], json!(second));
    assert_eq!(st["slicers"][0]["values"], json!(["Toys"]));
    assert!(
        s.execute("view.interact", &json!({"action": "page", "page": "Nope"}))
            .is_err()
    );
    // reset drops everything
    act(&mut s, json!({"action": "reset"}));
    let snap = s.snapshot();
    assert_eq!(snap["report"]["active_page"], json!(main));
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
}

#[test]
fn charts_that_can_highlight_get_full_and_highlighted_values() {
    // oracle rules 9, 11, 14: a column chart and a pie highlight by default, keep their full values
    // and get the highlighted part; DataFilter makes the pie filter instead
    let mut s = shop();
    let main = page_name(&s, "Main");
    let bar = add_visual(
        &mut s,
        "Main",
        "clusteredBarChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let col = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let pie = add_visual(
        &mut s,
        "Main",
        "pieChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let all = rows(&s, &col);
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": bar, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let snap = s.snapshot();
    let v = visual_json(&snap, &col);
    assert_eq!(v["interaction"]["mode"], "highlight");
    // the full values stay; the highlighted part of each row, null where nothing is highlighted
    assert_eq!(rows_of(&snap, &col), all);
    let hl = v["data"]["highlights"].as_array().cloned().unwrap();
    for (r, h) in all.iter().zip(&hl) {
        let want = match r[0].as_str() {
            Some("Bike") => json!([null, 150.5]),
            Some("Car") => json!([null, 1000]),
            _ => json!([null, null]),
        };
        assert_eq!(h, &want, "{r}");
    }
    assert!(visual_json(&snap, &pie)["data"]["highlights"].is_array());
    // a slicer is filtered by the selection, never highlighted
    let sl = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Sales[Product]"}]),
    );
    let snap = s.snapshot();
    assert_eq!(visual_json(&snap, &sl)["interaction"]["mode"], "filter");
    assert!(visual_json(&snap, &sl)["data"]["highlights"].is_null());
    assert_eq!(rows_of(&snap, &sl), vec![json!(["Bike"]), json!(["Car"])]);
    // DataFilter: the pie is filtered (only the Wheels products), without highlights
    let (src, dst) = (bar.clone(), pie.clone());
    edit(&mut s, |r| {
        if let Some(p) = r.pages.iter_mut().find(|p| p.display_name == "Main") {
            p.extra.insert(
                "visualInteractions".into(),
                json!([{"source": src, "target": dst, "type": "DataFilter"}]),
            );
        }
    });
    let snap = s.snapshot();
    let p = visual_json(&snap, &pie);
    assert_eq!(p["interaction"]["mode"], "filter");
    assert!(p["data"]["highlights"].is_null());
    assert_eq!(rows_of(&snap, &pie).len(), 2);
}

#[test]
fn synced_slicers_follow_a_click_on_every_page() {
    // oracle rule 6: a click on a synced slicer reaches its copies (hidden ones too)
    let mut s = shop();
    let (main, second) = (page_name(&s, "Main"), page_name(&s, "Second"));
    let a = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let b = add_visual(
        &mut s,
        "Second",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card2 = add_visual(
        &mut s,
        "Second",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let (x, y) = (a.clone(), b.clone());
    edit(&mut s, |r| {
        for p in &mut r.pages {
            for v in &mut p.visuals {
                if v.name == x || v.name == y {
                    v.visual_extra.insert(
                        "syncGroup".into(),
                        json!({"groupName": "cat", "fieldChanges": true, "filterChanges": true}),
                    );
                    v.is_hidden = v.name == y;
                }
            }
        }
    });
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": a, "value": "Toys"}),
    );
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card2), vec![json!([5])]);
    assert_eq!(visual_json(&snap, &b)["slicer"]["selected"], json!(["Toys"]));
    let _ = second;
}

#[test]
fn private_view_states_over_one_session_never_mix() {
    // a server keeps one view state per viewer over a shared session (`interact_view`,
    // `snapshot_view`): one viewer's slicer changes neither the session nor another viewer
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let (revision, last) = (s.revision, s.last_command.clone());
    let mut a = bicraft_engine::Interactions::default();
    let b = bicraft_engine::Interactions::default();
    let r = s
        .interact_view(
            &mut a,
            &json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Toys"}),
        )
        .unwrap();
    assert_eq!(r["changed"], true);
    assert!(!a.is_empty());
    assert_eq!(rows_of(&s.snapshot_view(&a), &card), vec![json!([5])]);
    assert_eq!(rows_of(&s.snapshot_view(&b), &card), vec![json!([1162.5])]);
    // the session's own state, revision and last command are untouched
    assert!(s.interactions.is_empty());
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    assert_eq!((s.revision, s.last_command.clone()), (revision, last));
    // a refused action leaves the private state as it was
    let before = a.state_json();
    assert!(s.interact_view(&mut a, &json!({"action": "nope"})).is_err());
    assert_eq!(a.state_json(), before);
    // view.interact on the session still works on the session's own state
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Wheels"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1150.5])]);
    assert_eq!(rows_of(&s.snapshot_view(&a), &card), vec![json!([5])]);
}

#[test]
fn the_report_can_cross_filter_by_default() {
    // Desktop's report option "Change default visual interaction from cross highlighting to
    // cross filtering" (settings.defaultFilterActionIsDataFilter): visuals that can highlight are
    // filtered unless their rule says HighlightFilter; the other rules are unchanged
    let mut s = shop();
    let main = page_name(&s, "Main");
    let bar = add_visual(
        &mut s,
        "Main",
        "clusteredBarChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let col = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let pie = add_visual(
        &mut s,
        "Main",
        "pieChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let snap = s.snapshot();
    assert_eq!(snap["report"]["settings"]["default_interaction"], "highlight");
    assert_eq!(
        visual_json(&snap, &col)["interactivity"],
        json!({"target": true, "highlight": true, "slicer": false})
    );
    assert_eq!(visual_json(&snap, &card)["interactivity"]["highlight"], false);
    let out = run(
        &mut s,
        "report.settings",
        json!({"default_interaction": "filter"}),
    );
    assert_eq!(out["changed"], true);
    assert_eq!(
        s.report.as_ref().unwrap().extra["settings"]["defaultFilterActionIsDataFilter"],
        json!(true)
    );
    // asking again changes nothing; no parameters reads the settings
    assert_eq!(
        run(
            &mut s,
            "report.settings",
            json!({"default_interaction": "filter"})
        )["changed"],
        false
    );
    assert_eq!(
        run(&mut s, "report.settings", json!({}))["default_interaction"],
        "filter"
    );
    run(
        &mut s,
        "page.interactions",
        json!({"page": main, "rules": [{"source": bar, "target": pie, "type": "highlight"}]}),
    );
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": bar, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let snap = s.snapshot();
    assert_eq!(snap["report"]["settings"]["default_interaction"], "filter");
    let pg = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == main.as_str())
        .cloned()
        .unwrap();
    assert_eq!(
        pg["interactions"],
        json!([{"source": bar, "target": pie, "type": "highlight"}])
    );
    let c = visual_json(&snap, &col);
    assert_eq!(c["interaction"]["mode"], "filter");
    assert!(c["data"]["highlights"].is_null());
    assert_eq!(rows_of(&snap, &col).len(), 2, "only the Wheels products");
    let p = visual_json(&snap, &pie);
    assert_eq!(p["interaction"]["mode"], "highlight", "an explicit rule wins");
    assert!(p["data"]["highlights"].is_array());
    assert_eq!(visual_json(&snap, &card)["interaction"]["mode"], "filter");
    // back to highlighting: the setting is removed from the file
    run(
        &mut s,
        "report.settings",
        json!({"default_interaction": "highlight", "drill_filters_other_visuals": true}),
    );
    let r = s.report.as_ref().unwrap();
    assert!(
        r.extra["settings"]
            .get("defaultFilterActionIsDataFilter")
            .is_none()
    );
    assert_eq!(r.extra["settings"]["defaultDrillFilterOtherVisuals"], json!(true));
    let snap = s.snapshot();
    assert_eq!(visual_json(&snap, &col)["interaction"]["mode"], "highlight");
    assert_eq!(snap["report"]["settings"]["drill_filters_other_visuals"], true);
    // one undo step each
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        s.report.as_ref().unwrap().extra["settings"]["defaultFilterActionIsDataFilter"],
        json!(true)
    );
    for bad in [
        json!({"default_interaction": "none"}),
        json!({"drill_filters_other_visuals": "yes"}),
        json!({"x": 1}),
    ] {
        assert!(s.execute("report.settings", &bad).is_err(), "{bad}");
    }
}

/// Sets `selection.strictSingleSelect` on visual `visual` (single select, as Desktop writes it).
fn set_strict_single(s: &mut Session, visual: &str) {
    let name = visual.to_string();
    edit(s, |r| {
        for p in &mut r.pages {
            for v in &mut p.visuals {
                if v.name == name {
                    let o = v.visual_extra.entry("objects".to_string()).or_insert(json!({}));
                    o["selection"] = json!([{"properties": {"strictSingleSelect": {"expr": {"Literal": {"Value": "true"}}}}}]);
                }
            }
        }
    });
}

/// Stores `Product[Category] = value` (`None`: the blank item) as visual `visual`'s selection (what
/// Desktop saves).
fn store_category(s: &mut Session, visual: &str, value: Option<&str>) {
    let (name, value) = (
        visual.to_string(),
        value.map_or("null".to_string(), |v| format!("'{v}'")),
    );
    edit(s, |r| {
        for p in &mut r.pages {
            for v in &mut p.visuals {
                if v.name == name {
                    let f = json!({"Version": 2, "From": [{"Name": "p", "Entity": "Product", "Type": 0}],
                        "Where": [{"Condition": {"In": {"Expressions": [{"Column": {"Expression": {"SourceRef": {"Source": "p"}}, "Property": "Category"}}],
                                                         "Values": [[{"Literal": {"Value": value}}]]}}}]});
                    let o = v.visual_extra.entry("objects".to_string()).or_insert(json!({}));
                    o["general"] = json!([{"properties": {"filter": {"filter": f}}}]);
                }
            }
        }
    });
}

/// The number of rows `visual.export_data` writes for visual `visual`.
fn exported_rows(s: &mut Session, visual: &str) -> u64 {
    let r = run(
        s,
        "visual.export_data",
        json!({"visual": visual, "format": "csv"}),
    );
    r["rows"]
        .as_u64()
        .unwrap_or_else(|| panic!("no row count in {r}"))
}

/// Desktop 2.161.732.0 (docs/dev/render.md, "Slicers"):
/// a single-select slicer with nothing selected selects its first item, and the page's other
/// visuals show only that item's rows, in the snapshot and in the export alike. A multi-select
/// slicer with nothing selected filters nothing; a reader's click replaces the item; the report
/// is never written.
#[test]
fn single_select_with_nothing_selected_filters_the_page_by_its_first_item() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let table = add_visual(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    // multi select with nothing selected: nothing is filtered
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
    let all_rows = rows_of(&snap, &table).len();
    let all_exported = exported_rows(&mut s, &table);
    assert!(visual_json(&snap, &slicer)["slicer"]["selected"].is_null());

    set_strict_single(&mut s, &slicer);
    let stored = s.report.clone();
    let snap = s.snapshot();
    let items = rows_of(&snap, &slicer);
    assert!(items.len() >= 2, "{items:?}");
    let first = items[0][0].clone();
    let second = items[1][0].clone();
    // the slicer shows its first item selected, and still lists every item
    assert_eq!(visual_json(&snap, &slicer)["slicer"]["selected"], json!([first]));
    // the other visuals show only that item's rows
    let total_v = rows_of(&snap, &card)[0][0].clone();
    let total = total_v.as_f64().unwrap();
    assert!(total < 1162.5, "{total}");
    let shown = rows_of(&snap, &table).len();
    assert!(shown < all_rows, "{shown} of {all_rows}");
    // the export agrees with what the table shows
    let exported = exported_rows(&mut s, &table);
    assert!(exported < all_exported, "{exported} of {all_exported}");
    // the same rows as a reader's click on that item
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": first}),
    );
    assert_eq!(rows(&s, &card), vec![json!([total_v])]);
    // a click on another item replaces it
    act(
        &mut s,
        json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": second}),
    );
    let snap = s.snapshot();
    assert_eq!(visual_json(&snap, &slicer)["slicer"]["selected"], json!([second]));
    assert_ne!(rows_of(&snap, &card), vec![json!([total_v])]);
    // cleared, or after a reset and on every later snapshot, the first item comes back
    act(
        &mut s,
        json!({"action": "slicer_clear", "page": main, "visual": slicer}),
    );
    assert_eq!(rows(&s, &card), vec![json!([total_v])]);
    act(&mut s, json!({"action": "reset"}));
    for _ in 0..2 {
        let snap = s.snapshot();
        assert_eq!(rows_of(&snap, &card), vec![json!([total_v])]);
        assert_eq!(visual_json(&snap, &slicer)["slicer"]["selected"], json!([first]));
    }
    // a viewing state: the report is not written
    assert_eq!(s.report, stored);
}

/// A selection saved in the file wins over single select's first item.
#[test]
fn a_saved_selection_wins_over_single_selects_first_item() {
    let mut s = shop();
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    set_strict_single(&mut s, &slicer);
    let items = rows(&s, &slicer);
    let first_total = rows(&s, &card);
    // the saved item is not the first one
    let saved = items
        .iter()
        .filter_map(|r| r[0].as_str())
        .find(|x| Some(*x) != items[0][0].as_str())
        .unwrap()
        .to_string();
    store_category(&mut s, &slicer, Some(&saved));
    let snap = s.snapshot();
    assert_eq!(visual_json(&snap, &slicer)["slicer"]["selected"], json!([saved]));
    let want = if saved == "Wheels" {
        json!(1150.5)
    } else {
        json!(5)
    };
    assert_eq!(rows_of(&snap, &card), vec![json!([want])]);
    assert_ne!(rows_of(&snap, &card), first_total);
}

/// A single-select slicer that shows no item filters nothing.
#[test]
fn a_single_select_slicer_without_items_filters_nothing() {
    let mut s = shop();
    for (id, p) in [
        (
            "table.add",
            json!({"name": "Empty", "partition": {"source_type": "m", "expression": r#"#table({"X"}, {})"#}}),
        ),
        (
            "column.add",
            json!({"table": "Empty", "name": "X", "data_type": "string"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let slicer = add_visual(
        &mut s,
        "Main",
        "slicer",
        json!([{"role": "Values", "field": "Empty[X]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    set_strict_single(&mut s, &slicer);
    let snap = s.snapshot();
    assert_eq!(rows_of(&snap, &card), vec![json!([1162.5])]);
    assert!(visual_json(&snap, &slicer)["slicer"]["selected"].is_null());
}

/// The renderer draws single select's first item selected, in the list, drop-down and tile
/// styles: the page looks as it does when the file saves that item as the selection.
#[test]
fn single_selects_first_item_is_drawn_selected() {
    use std::collections::HashMap;
    let render = |s: &Session, page: usize| {
        let fonts = bicraft_render::FontBook::bundled_only();
        let o = bicraft_render::RenderOptions {
            system_fonts: false,
            ..bicraft_render::RenderOptions::default()
        };
        bicraft_render::render_page(
            &s.snapshot(),
            page,
            &HashMap::<String, Vec<u8>>::new(),
            &fonts,
            &o,
        )
        .unwrap()
        .png
    };
    let mut not_drawn = Vec::new();
    for style in ["list", "dropdown", "tile"] {
        let mut s = shop();
        let main = page_name(&s, "Main");
        let page = s
            .report
            .as_ref()
            .unwrap()
            .pages
            .iter()
            .position(|p| p.name == main)
            .unwrap();
        let visual_type = if style == "tile" {
            "advancedSlicerVisual"
        } else {
            "slicer"
        };
        let slicer = add_visual(
            &mut s,
            "Main",
            visual_type,
            json!([{"role": "Values", "field": "Product[Category]"}]),
        );
        if style == "dropdown" {
            let name = slicer.clone();
            edit(&mut s, |r| {
                for p in &mut r.pages {
                    for v in &mut p.visuals {
                        if v.name == name {
                            let o = v.visual_extra.entry("objects".to_string()).or_insert(json!({}));
                            o["data"] = json!([{"properties": {"mode": {"expr": {"Literal": {"Value": "'Dropdown'"}}}}}]);
                        }
                    }
                }
            });
        }
        set_strict_single(&mut s, &slicer);
        assert_eq!(visual_json(&s.snapshot(), &slicer)["slicer"]["mode"], style);
        let first = rows(&s, &slicer)[0][0].clone();
        let automatic = render(&s, page);
        store_category(&mut s, &slicer, first.as_str());
        let saved = render(&s, page);
        if automatic != saved {
            not_drawn.push(style);
        }
    }
    assert!(
        not_drawn.is_empty(),
        "the first item is not drawn selected: {not_drawn:?}"
    );
}

/// G646: an identifier past 2^53 that the HTML page gives as its digits, since a number of the page is
/// the nearest double, selects its own row and not the one that shares that double.
#[test]
fn a_long_identifier_given_as_its_digits_selects_its_row() {
    let mut s = Session::new();
    let ids = r#"#table(type table [Id = Int64.Type, Amount = Int64.Type], {{9007199254740992, 1}, {9007199254740993, 20}, {9007199254740994, 300}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Ids"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": ids}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "Id", "data_type": "int64", "summarize_by": "none"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "Amount", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let main = page_name(&s, "Main");
    let table = add_visual(
        &mut s,
        "Main",
        "tableEx",
        json!([{"role": "Values", "field": "T[Id]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": table, "point": [{"c": 0, "v": "9007199254740993"}]}),
    );
    assert_eq!(rows(&s, &card), vec![json!([20])]);
}

/// A blank member of a tree has the cells of the member above it: each row is lit by its own part all the same.
#[test]
fn a_trees_blank_member_is_lit_by_its_own_part() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let by = |role: &str, field: &str| json!({"role": role, "field": field});
    let chart = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([by("Category", "Sales[Product]"), by("Y", "[Total]")]),
    );
    let tree = add_visual(
        &mut s,
        "Main",
        "decompositionTreeVisual",
        json!([
            by("Analyze", "[Total]"),
            by("ExplainBy", "Product[Category]"),
            by("ExplainBy", "Product[Product]")
        ]),
    );
    edit(&mut s, |r| {
        let mut visuals = r.pages.iter_mut().flat_map(|p| &mut p.visuals);
        let v = visuals.find(|v| v.name == tree).unwrap();
        let level = |f: &str| json!({"queryRefs": [format!("Product.{f}")], "isPinned": true});
        let blank = json!({"identityValues": [{"Literal": {"Value": "null"}}], "isToggled": true});
        v.visual_extra.insert(
            "expansionStates".into(),
            json!([{"roles": ["ExplainBy"], "levels": [level("Category"), level("Product")],
                    "root": {"children": [blank]}}]),
        );
    });
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": chart, "point": [{"c": 0, "v": "Bike"}]}),
    );
    let snap = s.snapshot();
    let lit = visual_json(&snap, &tree)["data"]["highlights"].clone();
    let rows = rows_of(&snap, &tree);
    // the root, Wheels, the blank category, Toys, then the blank product of the blank category
    assert_eq!(rows.len(), 5, "{rows:?}");
    for (r, h) in rows.iter().zip(lit.as_array().unwrap()) {
        let want = if r[0] == 1162.5 || r[1] == "Wheels" {
            json!(150.5)
        } else {
            Value::Null
        };
        assert_eq!(h[0], want, "{r}");
    }
}

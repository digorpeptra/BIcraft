//! The reader's drill, matrix expansion, drillthrough and report-page tooltips (`view.interact`
//! drill_*, matrix_*, drillthrough, tooltip; `view.keep_drill`), on a synthetic model with a
//! literal table. Behaviour from Microsoft Learn's drill, drillthrough and tooltip pages
//! (documented, not measured in Desktop); the drilled values are checked against `dax.evaluate`.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn act(s: &mut Session, p: Value) -> Value {
    run(s, "view.interact", p)
}

/// Sales(Category, Product, Amount): Wheels = 1150.5 (Bike 150.5, Car 1000), Toys = 12 (Ball 5,
/// Kite 7); Total = 1162.5.
fn shop() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Product", "Amount"}, {{"Wheels", "Bike", 100}, {"Wheels", "Bike", 50.5}, {"Wheels", "Car", 1000}, {"Toys", "Ball", 5}, {"Toys", "Kite", 7}})"#;
    let steps = [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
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
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Sales", "name": "Products", "levels": ["Category", "Product"]}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.add", json!({"display_name": "Detail"})),
        ("page.add", json!({"display_name": "Tip"})),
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
        json!({"page": page, "visual_type": visual_type, "x": 0, "y": 0, "width": 300, "height": 200,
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

/// The visual's rows, sorted (the order is not what these tests check).
fn norm(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => Value::Array(a.into_iter().map(norm).collect()),
        other => other,
    }
}

fn rows(s: &Session, visual: &str) -> Vec<Value> {
    let d = visual_json(&s.snapshot(), visual)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    let mut r = d["rows"].as_array().cloned().unwrap_or_default();
    r = r.into_iter().map(norm).collect();
    r.sort_by_key(|x| x.to_string());
    r
}

/// `EVALUATE` rows as `[group…, value]` arrays, sorted.
fn dax(s: &mut Session, query: &str) -> Vec<Value> {
    let r = run(s, "dax.evaluate", json!({"query": query}));
    let t = &r["results"][0];
    let names: Vec<String> = t["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect();
    let mut out: Vec<Value> = t["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| norm(Value::Array(names.iter().map(|n| row[n].clone()).collect())))
        .collect();
    out.sort_by_key(|x| x.to_string());
    out
}

fn chart(s: &mut Session) -> (String, String) {
    let main = page_name(s, "Main");
    let v = add_visual(s, "Main", "clusteredColumnChart", json!([]));
    // a hierarchy on the axis as Desktop binds it: the first level active
    run(
        s,
        "visual.bind_hierarchy",
        json!({"page": main, "visual": v, "role": "Category", "table": "Sales", "hierarchy": "Products"}),
    );
    run(
        s,
        "visual.bind",
        json!({"page": main, "visual": v, "role": "Y", "field": "[Total]"}),
    );
    (main, v)
}

#[test]
fn drill_down_up_next_level_and_expand_follow_the_hierarchy() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let stored = s.report.clone();
    let revision = s.revision;

    // the top level, as Desktop shows a new hierarchy (the first level active)
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!(d["levels"], json!(["Category", "Product"]), "{d}");
    assert_eq!((d["top"].clone(), d["bottom"].clone()), (json!(0), json!(0)));
    assert_eq!(
        (d["can_up"].clone(), d["can_down"].clone()),
        (json!(false), json!(true))
    );
    let top = dax(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Category], \"T\", [Total])",
    );
    assert_eq!(rows(&s, &v), top);
    assert_eq!(top, vec![json!(["Toys", 12.0]), json!(["Wheels", 1150.5])]);

    // drill down on Wheels: its products only, labelled with their category as Desktop
    // 2.160.1151.0 draws them (the level drilled into stays active)
    let r = act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    assert_eq!(r["changed"], true);
    let wheels = dax(
        &mut s,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Category], Sales[Product], \"T\", [Total]), Sales[Category] = \"Wheels\")",
    );
    assert_eq!(rows(&s, &v), wheels);
    assert_eq!(
        wheels,
        vec![json!(["Wheels", "Bike", 150.5]), json!(["Wheels", "Car", 1000.0])]
    );
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!(d["path"], json!([{"level": 0, "value": "Wheels"}]), "{d}");
    assert_eq!(
        (d["can_up"].clone(), d["can_down"].clone()),
        (json!(true), json!(false))
    );
    // at the lowest level, no further drill down
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Car"}]})
        )
        .is_err()
    );

    // drill up: back to the categories
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert_eq!(rows(&s, &v), top);

    // go to the next level: every product, no filter
    act(&mut s, json!({"action": "drill_next", "page": main, "visual": v}));
    let products = dax(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Product], \"T\", [Total])",
    );
    assert_eq!(rows(&s, &v), products);
    assert_eq!(products.len(), 4);
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));

    // expand all down one level: both levels, grouped by both
    act(
        &mut s,
        json!({"action": "drill_expand", "page": main, "visual": v}),
    );
    let both = dax(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Category], Sales[Product], \"T\", [Total])",
    );
    assert_eq!(rows(&s, &v), both);
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!((d["top"].clone(), d["bottom"].clone()), (json!(0), json!(1)));
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert_eq!(rows(&s, &v), top);
    // the top level has nothing above it
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drill_up", "page": main, "visual": v})
        )
        .is_err()
    );

    // drill mode: a click drills instead of selecting; at the lowest level it does nothing
    // (Desktop 2.161.851.0, tests/desktop/drill_g51.json `chart.mode_lowest`)
    act(&mut s, json!({"action": "drill_mode", "page": main, "visual": v}));
    let r = act(
        &mut s,
        json!({"action": "select", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}]}),
    );
    assert_eq!(r["drilled"], true, "{r}");
    assert_eq!(
        rows(&s, &v),
        vec![json!(["Toys", "Ball", 5.0]), json!(["Toys", "Kite", 7.0])]
    );
    let r = act(
        &mut s,
        json!({"action": "select", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}, {"c": 1, "v": "Ball"}]}),
    );
    assert_eq!(r["drilled"], false, "{r}");
    assert_eq!(r["state"]["selections"], json!([]), "{r}");

    // nothing reached the report
    assert_eq!(s.report, stored);
    assert_eq!(s.revision, revision);
    // a visual without a hierarchy has no drill
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    assert!(visual_json(&s.snapshot(), &card).get("drill").is_none());
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drill_next", "page": main, "visual": card})
        )
        .is_err()
    );
}

#[test]
fn drilling_filters_other_visuals_only_when_turned_on() {
    let mut s = shop();
    // a new report says "Drilling filters other visuals" (Desktop writes it on); turned off here
    run(
        &mut s,
        "report.settings",
        json!({"drill_filters_other_visuals": false}),
    );
    let (main, v) = chart(&mut s);
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    // the setting off: drilling does not filter the page
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    if let Some(x) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.name == main))
        .and_then(|p| p.visuals.iter_mut().find(|x| x.name == v))
    {
        x.visual_extra
            .insert("drillFilterOtherVisuals".into(), json!(true));
    }
    s.revision += 1;
    assert_eq!(rows(&s, &card), vec![json!([1150.5])]);
    // "Apply drill down filters to": the visual only, then the report's default
    run(
        &mut s,
        "visual.drill_filter",
        json!({"page": main, "visual": v, "apply_to": "visual"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    let r = run(
        &mut s,
        "visual.drill_filter",
        json!({"page": main, "visual": v, "apply_to": "default"}),
    );
    assert_eq!(r["filters_other_visuals"], false);
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    run(
        &mut s,
        "report.settings",
        json!({"drill_filters_other_visuals": true}),
    );
    // the report's setting is not read for a visual without its own (Desktop 2.160.1151.0)
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    run(
        &mut s,
        "visual.drill_filter",
        json!({"page": main, "visual": v, "apply_to": "page"}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1150.5])]);
    // a NoFilter interaction stops it
    let target = card.clone();
    if let Some(p) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.name == main))
    {
        p.extra.insert(
            "visualInteractions".into(),
            json!([{"source": v, "target": target, "type": "NoFilter"}]),
        );
    }
    s.revision += 1;
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
}

#[test]
fn keep_drill_writes_desktops_fields_and_reads_them_back() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let drilled = rows(&s, &v);
    let r = run(&mut s, "view.keep_drill", json!({}));
    assert_eq!(r["kept"], json!([{"page": main, "visual": v}]), "{r}");
    assert!(s.report_dirty);
    let vis = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.name == main))
        .and_then(|p| p.visuals.iter().find(|x| x.name == v))
        .cloned()
        .unwrap_or_else(|| panic!("visual"));
    // the level drilled into stays active, as Desktop 2.160.1151.0 saves it
    let ps = &vis.visual_extra["query"]["queryState"]["Category"]["projections"];
    assert_eq!(
        (ps[0]["active"].clone(), ps[1]["active"].clone()),
        (json!(true), json!(true))
    );
    let f = &vis.filter_config.as_ref().unwrap_or_else(|| panic!("filters"))["filters"][0];
    assert_eq!(f["howCreated"], "Drill");
    assert!(
        !f["name"].as_str().unwrap_or_default().starts_with("bicraft"),
        "{f}"
    );
    // the reader state is gone, the saved state shows the same thing
    assert_eq!(run(&mut s, "view.interactions", json!({}))["drills"], json!([]));
    assert_eq!(rows(&s, &v), drilled);
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!(d["path"], json!([{"level": 0, "value": "Wheels"}]), "{d}");
    // and drilling up from the saved state works
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert_eq!(rows(&s, &v).len(), 2);
    assert_eq!(rows(&s, &v)[0], json!(["Toys", 12.0]));
}

#[test]
fn matrix_rows_expand_and_collapse() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let m = add_visual(&mut s, "Main", "pivotTable", json!([]));
    run(
        &mut s,
        "visual.bind_hierarchy",
        json!({"page": main, "visual": m, "role": "Rows", "table": "Sales", "hierarchy": "Products"}),
    );
    run(
        &mut s,
        "visual.bind",
        json!({"page": main, "visual": m, "role": "Values", "field": "[Total]"}),
    );
    let data = |s: &Session| visual_json(&s.snapshot(), &m)["data"].clone();
    assert!(data(&s).get("row_expansion").is_none());
    // +: one member, the next level appears with only that member open
    act(
        &mut s,
        json!({"action": "matrix_expand", "page": main, "visual": m, "path": ["Wheels"]}),
    );
    let d = data(&s);
    assert_eq!(
        d["row_expansion"],
        json!({"open": [false, false], "toggled": [["Wheels"]]}),
        "{d}"
    );
    let leaf: Vec<Value> = d["rows"].as_array().cloned().unwrap_or_default();
    assert_eq!(leaf.len(), 4, "{d}");
    // −: back to collapsed
    act(
        &mut s,
        json!({"action": "matrix_collapse", "page": main, "visual": m, "path": ["Wheels"]}),
    );
    assert_eq!(
        data(&s)["row_expansion"],
        json!({"open": [false, false], "toggled": []})
    );
    // entire level
    act(
        &mut s,
        json!({"action": "matrix_expand", "page": main, "visual": m, "level": 0}),
    );
    assert_eq!(
        data(&s)["row_expansion"],
        json!({"open": [true, false], "toggled": []})
    );
    act(
        &mut s,
        json!({"action": "matrix_collapse", "page": main, "visual": m, "path": ["Toys"]}),
    );
    assert_eq!(
        data(&s)["row_expansion"],
        json!({"open": [true, false], "toggled": [["Toys"]]})
    );
    // Collapse > All: the product level is no longer shown at all (Desktop 2.161.851.0 saves it
    // inactive, tests/desktop/drill_g51.json `matrix.collapse_all`)
    act(
        &mut s,
        json!({"action": "matrix_collapse", "page": main, "visual": m, "all": true}),
    );
    let d = data(&s);
    assert!(d.get("row_expansion").is_none(), "{d}");
    assert_eq!(rows(&s, &m).len(), 2);
    // a member deeper than the levels shown is refused; charts have no +/-
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "matrix_expand", "page": main, "visual": m, "path": ["Wheels", "Bike", "x"]})
        )
        .is_err()
    );
    let (_, c) = chart(&mut s);
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "matrix_expand", "page": main, "visual": c, "level": 0})
        )
        .is_err()
    );
    // drill on a matrix: at the top level once collapsed, nothing to drill up; next level shows
    // the products
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drill_up", "page": main, "visual": m})
        )
        .is_err()
    );
    act(&mut s, json!({"action": "drill_next", "page": main, "visual": m}));
    assert_eq!(rows(&s, &m).len(), 4);
}

/// A drillthrough page on Sales[Category] with a card and a Back button; a slicer on Main.
fn with_drillthrough(s: &mut Session, keep_all: bool) -> (String, String, String, String) {
    let (main, v) = chart(s);
    let detail = page_name(s, "Detail");
    run(
        s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Product]"],
               "keep_all_filters": keep_all, "back_button": true}),
    );
    let card = add_visual(
        s,
        "Detail",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    (main, v, detail, card)
}

#[test]
fn drillthrough_opens_the_page_filtered_and_back_returns() {
    let mut s = shop();
    let (main, v, detail, card) = with_drillthrough(&mut s, true);
    // the chart at its top level shows no product: no drillthrough from it
    let snap = s.snapshot();
    assert!(
        visual_json(&snap, &v)["interaction"]
            .get("drillthrough")
            .is_none()
    );
    act(&mut s, json!({"action": "drill_next", "page": main, "visual": v}));
    let snap = s.snapshot();
    let dt = visual_json(&snap, &v)["interaction"]["drillthrough"].clone();
    assert_eq!(dt[0]["page"], json!(detail), "{dt}");
    assert_eq!(dt[0]["columns"], json!([0]));
    assert_eq!(dt[0]["cross_report"], false);

    let r = act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Car"}],
               "target": detail}),
    );
    assert_eq!(r["page"], json!(detail));
    let snap = s.snapshot();
    assert_eq!(snap["report"]["active_page"], json!(detail));
    assert_eq!(snap["interaction"]["can_go_back"], true);
    assert_eq!(rows(&s, &card), vec![json!([1000.0])]);
    // the Back button returns to the source page
    let back = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.name == detail))
        .and_then(|p| {
            p.visuals
                .iter()
                .find(|x| x.visual_type.as_deref() == Some("actionButton"))
        })
        .map(|x| x.name.clone())
        .unwrap_or_else(|| panic!("back button"));
    act(
        &mut s,
        json!({"action": "button", "page": detail, "visual": back}),
    );
    assert_eq!(s.snapshot()["report"]["active_page"], json!(main));
    // a point without the drillthrough field, and a page that is not one, are refused
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}],
                    "target": detail})
        )
        .is_err()
    );
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}],
                    "target": main})
        )
        .is_err()
    );
}

#[test]
fn keep_all_filters_carries_the_source_visuals_filters() {
    for keep in [true, false] {
        let mut s = shop();
        let (main, v) = chart(&mut s);
        let detail = page_name(&s, "Detail");
        run(
            &mut s,
            "page.set_type",
            json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Category]"], "keep_all_filters": keep}),
        );
        let card = add_visual(
            &mut s,
            "Detail",
            "card",
            json!([{"role": "Values", "field": "[Total]"}]),
        );
        // a slicer on Main keeps Bike: the chart shows Wheels = 150.5
        let slicer = add_visual(
            &mut s,
            "Main",
            "slicer",
            json!([{"role": "Values", "field": "Sales[Product]"}]),
        );
        act(
            &mut s,
            json!({"action": "slicer_toggle", "page": main, "visual": slicer, "value": "Bike"}),
        );
        assert_eq!(rows(&s, &v), vec![json!(["Wheels", 150.5])]);
        act(
            &mut s,
            json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}],
                   "target": detail}),
        );
        // kept: Wheels and Bike; not kept: Wheels only
        let want = if keep { 150.5 } else { 1150.5 };
        assert_eq!(rows(&s, &card), vec![json!([want])], "keep_all {keep}");
        let st = run(&mut s, "view.interactions", json!({}));
        let kept = st["drillthrough"][0]["kept_filters"].as_u64().unwrap_or(0);
        assert_eq!(kept > 0, keep, "keep_all {keep}: {st}");
    }
}

/// The first item a single-select slicer takes by itself filters the page as a click does: a drillthrough
/// that keeps every filter carries it.
#[test]
fn keep_all_filters_carries_the_item_a_single_select_takes_by_itself() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let detail = page_name(&s, "Detail");
    run(
        &mut s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Category]"], "keep_all_filters": true}),
    );
    let fields = json!([{"role": "Values", "field": "[Total]"}]);
    let card = add_visual(&mut s, "Detail", "card", fields);
    let fields = json!([{"role": "Values", "field": "Sales[Amount]"}]);
    let slicer = add_visual(&mut s, "Main", "slicer", fields);
    let strict = json!({"selection": [{"properties": {"strictSingleSelect": {"expr": {"Literal": {"Value": "true"}}}}}]});
    let pages = &mut s.report.as_mut().unwrap().pages;
    let found = pages
        .iter_mut()
        .flat_map(|p| &mut p.visuals)
        .find(|x| x.name == slicer);
    found.unwrap().visual_extra.insert("objects".into(), strict);
    s.revision += 1;
    // the least amount, the ball's
    let shown = rows(&s, &v);
    assert!(shown.contains(&json!(["Toys", 5.0])), "{shown:?}");
    act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}],
               "target": detail}),
    );
    assert_eq!(rows(&s, &card), vec![json!([5.0])]);
}

#[test]
fn cross_report_drillthrough_is_refused() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let detail = page_name(&s, "Detail");
    run(
        &mut s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Category]"], "cross_report": true}),
    );
    let snap = s.snapshot();
    assert_eq!(
        visual_json(&snap, &v)["interaction"]["drillthrough"][0]["cross_report"],
        true
    );
    let e = s
        .execute(
            "view.interact",
            &json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}],
                    "target": detail}),
        )
        .err()
        .unwrap_or_default();
    assert!(e.contains("cross-report"), "{e}");
}

#[test]
fn report_page_tooltips_get_the_hovered_points_context() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let tip = page_name(&s, "Tip");
    run(&mut s, "page.set_type", json!({"page": tip, "type": "tooltip"}));
    let card = add_visual(
        &mut s,
        "Tip",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    // no tooltip page set and no tooltip fields: the default tooltip
    assert!(
        visual_json(&s.snapshot(), &v)["interaction"]
            .get("tooltip_page")
            .is_none()
    );
    run(
        &mut s,
        "visual.tooltip_page",
        json!({"page": main, "visual": v, "tooltip_page": tip}),
    );
    assert_eq!(
        visual_json(&s.snapshot(), &v)["interaction"]["tooltip_page"],
        json!(tip)
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    act(
        &mut s,
        json!({"action": "tooltip", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}]}),
    );
    let snap = s.snapshot();
    assert_eq!(snap["interaction"]["tooltip"]["target"], json!(tip));
    assert_eq!(rows(&s, &card), vec![json!([12.0])]);
    // the same point again changes nothing; null hides it
    let r = act(
        &mut s,
        json!({"action": "tooltip", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}]}),
    );
    assert_eq!(r["changed"], false);
    act(
        &mut s,
        json!({"action": "tooltip", "page": main, "visual": v, "point": null}),
    );
    assert_eq!(rows(&s, &card), vec![json!([1162.5])]);
    assert_eq!(s.snapshot()["interaction"]["tooltip"], Value::Null);

    // "Auto": a visual that uses a tooltip field of the page shows it without being told
    run(
        &mut s,
        "page.set_type",
        json!({"page": tip, "type": "tooltip", "fields": ["Sales[Category]"]}),
    );
    let other = add_visual(
        &mut s,
        "Main",
        "clusteredBarChart",
        json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    assert_eq!(
        visual_json(&s.snapshot(), &other)["interaction"]["tooltip_page"],
        json!(tip)
    );
    let none = add_visual(
        &mut s,
        "Main",
        "clusteredBarChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    assert!(
        visual_json(&s.snapshot(), &none)["interaction"]
            .get("tooltip_page")
            .is_none()
    );
    // a visual without a tooltip page refuses the action
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "tooltip", "page": main, "visual": none, "point": [{"c": 0, "v": "Bike"}]})
        )
        .is_err()
    );
}

#[test]
fn a_drillthrough_button_drills_through_the_selected_point() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let detail = page_name(&s, "Detail");
    run(
        &mut s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Category]"]}),
    );
    let card = add_visual(
        &mut s,
        "Detail",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let button = add_visual(&mut s, "Main", "actionButton", json!([]));
    let lit = |x: &str| json!({"expr": {"Literal": {"Value": x}}});
    if let Some(b) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.iter_mut().find(|p| p.name == main))
        .and_then(|p| p.visuals.iter_mut().find(|x| x.name == button))
    {
        b.visual_extra.insert(
            "visualContainerObjects".into(),
            json!({"visualLink": [{"properties": {"show": lit("true"), "type": lit("'Drillthrough'"),
                                                   "drillthroughSection": lit(&format!("'{detail}'"))}}]}),
        );
    }
    s.revision += 1;
    // without a selected point the button does nothing (Desktop greys it)
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "button", "page": main, "visual": button})
        )
        .is_err()
    );
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}]}),
    );
    let r = act(
        &mut s,
        json!({"action": "button", "page": main, "visual": button}),
    );
    assert_eq!(r["button"], "Drillthrough");
    assert_eq!(s.snapshot()["report"]["active_page"], json!(detail));
    assert_eq!(rows(&s, &card), vec![json!([12.0])]);
}

/// A bookmark captures the reader's drill (G55): the visual's active levels in
/// `singleVisual.activeProjections` and the drilled value in a `filters.byExpr` entry made by a
/// drill (`howCreated` 2); applying it restores the drill in the reader and with
/// `bookmark.apply`, and a bookmark taken without a drill resets it.
#[test]
fn a_bookmark_captures_and_restores_the_drill() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    // a bookmark holds the page shown: the reader is on the chart's
    act(&mut s, json!({"action": "page", "page": main}));
    let top = rows(&s, &v);
    let plain = run(&mut s, "bookmark.capture", json!({"display_name": "Top"}))["bookmark"]
        .as_str()
        .unwrap()
        .to_string();
    act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let wheels = rows(&s, &v);
    assert_ne!(wheels, top);
    let bm = run(&mut s, "bookmark.capture", json!({"display_name": "Wheels"}))["bookmark"]
        .as_str()
        .unwrap()
        .to_string();
    let doc = s
        .report
        .as_ref()
        .unwrap()
        .bookmarks
        .last()
        .unwrap()
        .document
        .clone();
    let c = doc["explorationState"]["sections"][&main]["visualContainers"][&v].clone();
    let active = c["singleVisual"]["activeProjections"].clone();
    assert!(active.as_object().is_some_and(|o| !o.is_empty()), "{c}");
    assert!(active.to_string().contains("Product"), "{active}");
    let f = &c["filters"]["byExpr"][0];
    assert_eq!(f["howCreated"], 2, "{c}");
    assert!(f["filter"].to_string().contains("Wheels"), "{f}");

    // back to the top, then the bookmark drills again
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert_eq!(rows(&s, &v), top);
    act(&mut s, json!({"action": "bookmark", "bookmark": bm}));
    assert_eq!(rows(&s, &v), wheels, "view.interact bookmark");
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!(d["path"], json!([{"level": 0, "value": "Wheels"}]), "{d}");

    // a bookmark taken at the top level drills up
    act(&mut s, json!({"action": "bookmark", "bookmark": plain}));
    assert_eq!(rows(&s, &v), top, "the plain bookmark resets the drill");

    // bookmark.apply restores it too
    run(&mut s, "bookmark.apply", json!({"bookmark": bm}));
    assert_eq!(rows(&s, &v), wheels, "bookmark.apply");
    run(&mut s, "bookmark.apply", json!({"bookmark": plain}));
    assert_eq!(rows(&s, &v), top);
}

/// A bookmark does not hold a visual's drill mode (G55): Power BI Desktop 2.160.1151.0 saved
/// none in a bookmark taken with it on, and applying a bookmark left the mode as it was, on or
/// off (2026-12-01). BIcraft writes nothing for it and keeps the mode when applying.
#[test]
fn a_bookmark_leaves_the_drill_mode_as_it_was() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    act(&mut s, json!({"action": "page", "page": main}));
    let mode = |s: &Session| visual_json(&s.snapshot(), &v)["drill"]["mode"].clone();
    let off = run(&mut s, "bookmark.capture", json!({"display_name": "Off"}))["bookmark"]
        .as_str()
        .unwrap()
        .to_string();
    act(
        &mut s,
        json!({"action": "drill_mode", "page": main, "visual": v, "on": true}),
    );
    assert_eq!(mode(&s), json!(true));
    let on = run(&mut s, "bookmark.capture", json!({"display_name": "On"}))["bookmark"]
        .as_str()
        .unwrap()
        .to_string();
    let report = s.report.as_ref().unwrap();
    let doc = &report.bookmarks.last().unwrap().document;
    let c = &doc["explorationState"]["sections"][&main]["visualContainers"][&v];
    assert!(c.is_object(), "the bookmark holds the chart");
    assert!(c.pointer("/singleVisual/objects").is_none(), "{c}");
    let issues: Vec<_> = bicraft_pbir::validate_documents(&bicraft_pbir::write_documents(report))
        .into_iter()
        .filter(|i| i.path.contains("bookmarks"))
        .collect();
    assert!(issues.is_empty(), "{issues:?}");

    // a bookmark taken with the mode off leaves it on
    act(&mut s, json!({"action": "bookmark", "bookmark": off}));
    assert_eq!(mode(&s), json!(true), "view.interact bookmark");
    run(&mut s, "bookmark.apply", json!({"bookmark": off}));
    assert_eq!(mode(&s), json!(true), "bookmark.apply");
    // one taken with it on leaves it off
    act(
        &mut s,
        json!({"action": "drill_mode", "page": main, "visual": v, "on": false}),
    );
    act(&mut s, json!({"action": "bookmark", "bookmark": on}));
    assert_eq!(mode(&s), json!(false), "view.interact bookmark");
    run(&mut s, "bookmark.apply", json!({"bookmark": on}));
    assert_eq!(mode(&s), json!(false), "bookmark.apply");
}

/// A chart drilled into a value as Power BI Desktop 2.160.1151.0 saves it (G55, 2026-12-01):
/// the level drilled into stays `active` above the shown one, with a `Drill` filter on it, and
/// a bookmark lists both levels in `activeProjections`. BIcraft writes that shape and reads it
/// back as the drill (the products of Wheels, labelled with their category, as Desktop draws
/// them), not as both levels expanded.
#[test]
fn a_drill_reads_and_writes_desktops_saved_shape() {
    let mut s = shop();
    let (main, v) = chart(&mut s);
    // a bookmark holds the page shown: the reader is on the chart's
    act(&mut s, json!({"action": "page", "page": main}));
    act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let bm = run(&mut s, "bookmark.capture", json!({"display_name": "Wheels"}));
    assert!(bm["bookmark"].is_string(), "{bm}");
    let doc = s
        .report
        .as_ref()
        .unwrap()
        .bookmarks
        .last()
        .unwrap()
        .document
        .clone();
    let c = &doc["explorationState"]["sections"][&main]["visualContainers"][&v];
    let levels: Vec<Option<Value>> = c["singleVisual"]["activeProjections"]["Category"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            f.pointer("/HierarchyLevel/Level")
                .or_else(|| f.pointer("/Column/Property"))
                .cloned()
        })
        .collect();
    assert_eq!(
        levels,
        vec![Some(json!("Category")), Some(json!("Product"))],
        "{c}"
    );

    run(&mut s, "view.keep_drill", json!({}));
    let vis = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.name == main))
        .and_then(|p| p.visuals.iter().find(|x| x.name == v))
        .cloned()
        .unwrap_or_else(|| panic!("visual"));
    let ps = &vis.visual_extra["query"]["queryState"]["Category"]["projections"];
    assert_eq!(
        (ps[0]["active"].clone(), ps[1]["active"].clone()),
        (json!(true), json!(true))
    );
    let d = visual_json(&s.snapshot(), &v)["drill"].clone();
    assert_eq!(d["path"], json!([{"level": 0, "value": "Wheels"}]), "{d}");
    assert_eq!(
        (d["top"].clone(), d["bottom"].clone()),
        (json!(1), json!(1)),
        "{d}"
    );
    let wheels = dax(
        &mut s,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Category], Sales[Product], \"T\", [Total]), Sales[Category] = \"Wheels\")",
    );
    assert_eq!(rows(&s, &v), wheels);
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    assert_eq!(
        rows(&s, &v),
        vec![json!(["Toys", 12.0]), json!(["Wheels", 1150.5])]
    );
}

#[test]
fn a_summarized_drillthrough_field_is_offered_where_the_visual_summarizes_it() {
    let mut s = shop();
    let main = page_name(&s, "Main");
    let detail = page_name(&s, "Detail");
    // Detail drills through on Amount "summarized" (asAggregation), not used as category
    run(
        &mut s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sum(Sales[Amount])"], "keep_all_filters": false}),
    );
    let card = add_visual(
        &mut s,
        "Detail",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let summed = add_visual(
        &mut s,
        "Main",
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    // a chart of the measure does not summarize Amount: no drillthrough to Detail from it
    let (_, by_measure) = chart(&mut s);
    let snap = s.snapshot();
    let dt = visual_json(&snap, &summed)["interaction"]["drillthrough"].clone();
    assert_eq!(dt[0]["page"], json!(detail), "{dt}");
    assert_eq!(dt[0]["columns"], json!([0]), "the category carries the point");
    assert!(
        visual_json(&snap, &by_measure)["interaction"]
            .get("drillthrough")
            .is_none()
    );

    let all = rows(&s, &card);
    act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": summed, "point": [{"c": 0, "v": "Wheels"}],
               "target": detail}),
    );
    // the point's category filters the page, though no drillthrough field takes a value
    let want = dax(
        &mut s,
        "EVALUATE ROW(\"t\", CALCULATE([Total], Sales[Category] = \"Wheels\"))",
    );
    let got = rows(&s, &card);
    assert_eq!(got, want);
    assert_ne!(got, all, "the drillthrough filters the page");
    let st = run(&mut s, "view.interactions", json!({}));
    assert_eq!(st["drillthrough"][0]["values"], json!([]), "{st}");
    assert_eq!(st["drillthrough"][0]["point_filters"], json!(1), "{st}");
}

/// A PBIP project of the shop in `dir`: with `source`, the hierarchy chart on Main and the
/// cross-report drillthrough setting as given; else Detail is a cross-report drillthrough page
/// on Sales[Category] with a card of [Total] and a Back button.
fn shop_project(dir: &std::path::Path, name: &str, source: Option<bool>) -> std::path::PathBuf {
    let mut s = shop();
    match source {
        Some(allow) => {
            chart(&mut s);
            run(
                &mut s,
                "report.settings",
                json!({"cross_report_drillthrough": allow}),
            );
        }
        None => {
            let detail = page_name(&s, "Detail");
            run(
                &mut s,
                "page.set_type",
                json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Category]"],
                       "cross_report": true, "back_button": true}),
            );
            add_visual(
                &mut s,
                "Detail",
                "card",
                json!([{"role": "Values", "field": "[Total]"}]),
            );
        }
    }
    let path = dir.join(format!("{name}.pbip"));
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

fn opened(path: &std::path::Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn visual_of(s: &Session, page: &str, visual_type: &str) -> String {
    s.report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.display_name == page))
        .and_then(|p| {
            p.visuals
                .iter()
                .find(|v| v.visual_type.as_deref() == Some(visual_type))
        })
        .map(|v| v.name.clone())
        .unwrap_or_else(|| panic!("no {visual_type} on {page}"))
}

#[test]
fn cross_report_drillthrough_opens_the_other_reports_page_filtered() {
    let dir = crate::tempdir::TempDir::new("cross-drillthrough");
    let source_path = shop_project(&dir, "Source", Some(true));
    let target_path = shop_project(&dir, "Target", None);

    // the source lists the target's page, found in its folder
    let mut s = opened(&source_path);
    let main = page_name(&s, "Main");
    let v = visual_of(&s, "Main", "clusteredColumnChart");
    let snap = s.snapshot();
    let dt = visual_json(&snap, &v)["interaction"]["drillthrough"].clone();
    let entry = dt
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["report"].is_string())
        .cloned()
        .unwrap_or_else(|| panic!("no cross-report target in {dt}"));
    assert_eq!(entry["cross_report"], true);
    assert_eq!(entry["report_label"], "Target.pbip");
    assert_eq!(entry["columns"], json!([0]));

    // the drillthrough answers a handoff and leaves the source as it was
    let before = s.snapshot()["report"]["active_page"].clone();
    let r = act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}],
               "target": entry["page"], "report": entry["report"]}),
    );
    assert_eq!(r["changed"], false);
    let h = r["cross_report"].clone();
    assert_eq!(h["page"], entry["page"]);
    assert_eq!(h["values"].as_array().map(Vec::len), Some(1), "{h}");
    assert_eq!(s.snapshot()["report"]["active_page"], before, "the source stays");

    // the target report applies it: its page shows Wheels only
    let target = std::path::PathBuf::from(h["report"].as_str().unwrap_or_default());
    assert_eq!(
        std::fs::canonicalize(&target).ok(),
        std::fs::canonicalize(&target_path).ok()
    );
    let mut t = opened(&target);
    let card = visual_of(&t, "Detail", "card");
    let all = dax(&mut t, "EVALUATE ROW(\"t\", [Total])");
    let a = act(
        &mut t,
        json!({"action": "drillthrough_apply", "target": h["page"], "values": h["values"],
               "point": h["point"], "context": h["context"], "source": h["source"]}),
    );
    assert_eq!(a["dropped_filters"], 0, "{a}");
    let snap = t.snapshot();
    assert_eq!(snap["report"]["active_page"], h["page"]);
    assert_eq!(snap["interaction"]["can_go_back"], true);
    let got = rows(&t, &card);
    assert_ne!(got, all, "the page is filtered");
    assert_eq!(
        got,
        dax(
            &mut t,
            "EVALUATE ROW(\"t\", CALCULATE([Total], Sales[Category] = \"Wheels\"))"
        )
    );
    // Back leads to the source report's page
    let b = act(&mut t, json!({"action": "back"}));
    assert_eq!(b["cross_back"]["page"], json!(main), "{b}");
    assert_eq!(
        std::fs::canonicalize(b["cross_back"]["report"].as_str().unwrap_or_default()).ok(),
        std::fs::canonicalize(&source_path).ok()
    );
}

/// The same from the reports' own folder, the file named without it (G513): the test runs itself
/// again there.
#[test]
fn a_report_opened_by_its_bare_name_finds_the_reports_beside_it() {
    const INSIDE: &str = "BICRAFT_TEST_BARE_NAME";
    if std::env::var_os(INSIDE).is_some() {
        let mut s = opened(std::path::Path::new("Source.pbip"));
        let main = page_name(&s, "Main");
        let v = visual_of(&s, "Main", "clusteredColumnChart");
        let snap = s.snapshot();
        let dt = visual_json(&snap, &v)["interaction"]["drillthrough"].clone();
        let entry = dt
            .as_array()
            .into_iter()
            .flatten()
            .find(|t| t["report"].is_string())
            .cloned()
            .unwrap_or_else(|| panic!("no cross-report target in {dt}"));
        assert_eq!(entry["report_label"], "Target.pbip");
        let r = act(
            &mut s,
            json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}],
                   "target": entry["page"], "report": entry["report"]}),
        );
        assert_eq!(r["cross_report"]["page"], entry["page"], "{r}");
        return;
    }
    let dir = crate::tempdir::TempDir::new("cross-drillthrough-bare");
    shop_project(&dir, "Source", Some(true));
    shop_project(&dir, "Target", None);
    let (_, module) = module_path!().split_once("::").unwrap();
    let name = format!("{module}::a_report_opened_by_its_bare_name_finds_the_reports_beside_it");
    let o = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name])
        .current_dir(&*dir)
        .env(INSIDE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success() && said.contains("1 passed"), "{said}");
}

#[test]
fn cross_report_drillthrough_needs_the_source_reports_setting() {
    let dir = crate::tempdir::TempDir::new("cross-drillthrough-off");
    let source_path = shop_project(&dir, "Source", Some(false));
    let target_path = shop_project(&dir, "Target", None);
    let mut s = opened(&source_path);
    let main = page_name(&s, "Main");
    let v = visual_of(&s, "Main", "clusteredColumnChart");
    let snap = s.snapshot();
    let listed = visual_json(&snap, &v)["interaction"]["drillthrough"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|t| t["report"].is_string());
    assert!(!listed, "no other report's page without the setting");
    let e = s
        .execute(
            "view.interact",
            &json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}],
                    "target": "Detail", "report": target_path}),
        )
        .err()
        .unwrap_or_default();
    assert!(e.contains("cross_report_drillthrough"), "{e}");
}

#[test]
fn the_header_drill_down_drills_the_selected_point_only() {
    // G51: with drill mode off, the header's drill down on a selected point drills into that
    // point (Desktop), not every point
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let down = json!({"action": "drill_down", "page": main, "visual": v});
    // nothing selected: the point is required
    assert!(s.execute("view.interact", &down).is_err());
    act(
        &mut s,
        json!({"action": "select", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    let r = act(&mut s, down.clone());
    assert_eq!(r["changed"], true);
    let wheels = dax(
        &mut s,
        "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Product], \"T\", [Total]), Sales[Category] = \"Wheels\")",
    );
    let all = dax(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Sales[Product], \"T\", [Total])",
    );
    // Desktop keeps the level drilled into active beside the shown one (G55): each row carries
    // its category before the product
    let shown = rows(&s, &v);
    let with_category: Vec<_> = wheels
        .iter()
        .map(|r| {
            let mut row = vec![json!("Wheels")];
            row.extend(r.as_array().cloned().unwrap_or_default());
            Value::Array(row)
        })
        .collect();
    assert_eq!(shown, with_category);
    assert!(shown.len() < all.len(), "only the selected point's products");
    // the selection named a level no longer shown: it is gone
    assert!(
        r["state"]["selections"].as_array().is_some_and(Vec::is_empty),
        "{r}"
    );
    // several points selected: which one is ambiguous
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    for c in ["Wheels", "Toys"] {
        act(
            &mut s,
            json!({"action": "select", "page": main, "visual": v, "point": [{"c": 0, "v": c}], "ctrl": true}),
        );
    }
    assert!(s.execute("view.interact", &down).is_err());
}

/// Sales(Category, Product, Year, Quarter, Amount) with hierarchies Products and Dates, and a
/// matrix with Products on Rows, Dates on Columns and Total in Values: (session, page, matrix).
fn matrix_both_axes() -> (Session, String, String) {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Product", "Year", "Quarter", "Amount"}, {{"Wheels", "Bike", 2025, "Q1", 100}, {"Wheels", "Car", 2025, "Q2", 1000}, {"Toys", "Ball", 2026, "Q1", 5}, {"Toys", "Kite", 2026, "Q3", 7}})"#;
    let mut steps = vec![
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
    ];
    for (c, t) in [
        ("Category", "string"),
        ("Product", "string"),
        ("Year", "int64"),
        ("Quarter", "string"),
        ("Amount", "double"),
    ] {
        steps.push(("column.add", json!({"table": "Sales", "name": c, "data_type": t})));
    }
    steps.extend([
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Sales", "name": "Products", "levels": ["Category", "Product"]}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Sales", "name": "Dates", "levels": ["Year", "Quarter"]}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ]);
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    let main = page_name(&s, "Main");
    let m = add_visual(&mut s, "Main", "pivotTable", json!([]));
    for (role, h) in [("Rows", "Products"), ("Columns", "Dates")] {
        run(
            &mut s,
            "visual.bind_hierarchy",
            json!({"page": main, "visual": m, "role": role, "table": "Sales", "hierarchy": h}),
        );
    }
    run(
        &mut s,
        "visual.bind",
        json!({"page": main, "visual": m, "role": "Values", "field": "[Total]"}),
    );
    (s, main, m)
}

#[test]
fn a_matrix_drills_its_columns_from_the_canvas() {
    // G51: a matrix with hierarchies on Rows and Columns offers both ("Drill on"), each with
    // its own icons' state; drilling the Columns leaves the Rows as they are
    let (mut s, main, m) = matrix_both_axes();
    let role = |s: &Session, r: &str| -> Value {
        let d = visual_json(&s.snapshot(), &m)["drill"].clone();
        d["roles"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["role"] == r).cloned())
            .unwrap_or_else(|| panic!("no role {r} in {d}"))
    };
    for r in ["Rows", "Columns"] {
        assert_eq!(role(&s, r)["can_up"], false);
        assert_eq!(role(&s, r)["can_down"], true);
    }
    let before = visual_json(&s.snapshot(), &m)["data"].clone();
    act(
        &mut s,
        json!({"action": "drill_next", "page": main, "visual": m, "role": "Columns"}),
    );
    assert_eq!(role(&s, "Columns")["can_up"], true);
    assert_eq!(role(&s, "Columns")["can_down"], false);
    assert_eq!(role(&s, "Rows")["can_up"], false, "the rows are not drilled");
    let after = visual_json(&s.snapshot(), &m)["data"].clone();
    assert_ne!(before, after, "the columns show the next level");
    // a chart has one drill role: no choice to offer
    let (_, c) = chart(&mut s);
    assert!(visual_json(&s.snapshot(), &c)["drill"].get("roles").is_none());
}

/// A matrix drilled on its rows and on its columns: a bookmark holds both, applied to the reader's view
/// or to the report; the filters saved with the drill have a name each.
#[test]
fn a_bookmark_holds_the_drill_of_both_axes_of_a_matrix() {
    let (mut s, main, m) = matrix_both_axes();
    act(&mut s, json!({"action": "page", "page": main}));
    let data = |s: &Session| visual_json(&s.snapshot(), &m)["data"].clone();
    let top = data(&s);
    let plain = run(&mut s, "bookmark.capture", json!({"display_name": "Top"}))["bookmark"].clone();
    // (`c`: the place of the level among the fields shown)
    for (role, c, value) in [("Columns", 1, json!(2025)), ("Rows", 0, json!("Wheels"))] {
        act(
            &mut s,
            json!({"action": "drill_down", "page": main, "visual": m, "role": role, "point": [{"c": c, "v": value}]}),
        );
    }
    act(
        &mut s,
        json!({"action": "drill_mode", "page": main, "visual": m, "role": "Columns", "on": true}),
    );
    let both = data(&s);
    assert!(
        both.to_string().contains("Bike") && both.to_string().contains("Q2"),
        "{both}"
    );
    let bm = run(&mut s, "bookmark.capture", json!({"display_name": "Both"}))["bookmark"].clone();
    for way in ["view", "report"] {
        for (b, want) in [(&plain, &top), (&bm, &both)] {
            if way == "view" {
                act(&mut s, json!({"action": "bookmark", "bookmark": b}));
            } else {
                run(&mut s, "bookmark.apply", json!({"bookmark": b}));
            }
            assert_eq!(&data(&s), want, "{way}");
            let roles = visual_json(&s.snapshot(), &m)["drill"]["roles"].clone();
            assert_eq!(
                roles[1]["mode"], true,
                "the drill mode stays on the columns: {roles}"
            );
        }
    }
    run(&mut s, "view.keep_drill", json!({}));
    let v = &s.report.as_ref().unwrap();
    let v = v.pages.iter().flat_map(|p| &p.visuals).find(|v| v.name == m);
    let names: std::collections::BTreeSet<String> = v.unwrap().filter_config.as_ref().unwrap()["filters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].to_string())
        .collect();
    assert_eq!(names.len(), 2);
}

#[test]
fn see_records_as_a_reader_action_matches_the_command() {
    // G51: page.html's right-click See records goes through view.interact; it answers what
    // visual.records answers and leaves the reader's state as it is
    let mut s = shop();
    let (main, v) = chart(&mut s);
    let point = json!([{"c": 0, "v": "Toys"}]);
    let direct = run(
        &mut s,
        "visual.records",
        json!({"page": main, "visual": v, "point": point}),
    );
    let r = act(
        &mut s,
        json!({"action": "records", "page": main, "visual": v, "point": point}),
    );
    assert_eq!(r["changed"], false);
    assert_eq!(r["records"], direct);
    let all = run(&mut s, "visual.records", json!({"page": main, "visual": v}));
    let n = |x: &Value| x["rows"].as_array().map_or(0, Vec::len);
    assert!(n(&direct) > 0 && n(&direct) < n(&all), "{direct}");
}

/// What Power BI Desktop 2.160.1151.0 showed on 2026-12-01 for the same model and report built
/// by `bicraft-cli` (docs/formats/drill-desktop.md): a column chart over the Category > Product
/// hierarchy, a card, two drillthrough pages (Category, Product) and a tooltip page.
#[test]
fn drill_drillthrough_tooltip_and_view_as_agree_with_desktop() {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Product", "Amount"}, {{"Wheels", "Bike", 100}, {"Wheels", "Bike", 50.5}, {"Wheels", "Car", 1000}, {"Toys", "Ball", 5}, {"Toys", "Kite", 7}, {"Garden", "Hose", 30}, {"Garden", "Rake", 21}, {"Garden", "Seeds", 4}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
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
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Sales", "name": "Products", "levels": ["Category", "Product"]}),
        ),
        ("role.add", json!({"name": "ToysOnly"})),
        (
            "role.set_filter",
            json!({"role": "ToysOnly", "table": "Sales", "filter_expression": "Sales[Category] = \"Toys\""}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.add", json!({"display_name": "ByProduct"})),
        ("page.add", json!({"display_name": "ByCategory"})),
        ("page.add", json!({"display_name": "Tip"})),
    ] {
        run(&mut s, id, p);
    }
    let (main, v) = chart(&mut s);
    // the chart Desktop opened carried no `drillFilterOtherVisuals` (BIcraft then wrote none on
    // a new visual): its drill stayed in the chart
    run(
        &mut s,
        "visual.drill_filter",
        json!({"page": main, "visual": v, "apply_to": "default"}),
    );
    let card = add_visual(
        &mut s,
        "Main",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let (by_product, by_category, tip) = (
        page_name(&s, "ByProduct"),
        page_name(&s, "ByCategory"),
        page_name(&s, "Tip"),
    );
    for (page, field) in [(&by_product, "Sales[Product]"), (&by_category, "Sales[Category]")] {
        run(
            &mut s,
            "page.set_type",
            json!({"page": page, "type": "drillthrough", "fields": [field],
                   "keep_all_filters": false, "back_button": true}),
        );
    }
    run(&mut s, "page.set_type", json!({"page": tip, "type": "tooltip"}));
    let p_card = add_visual(
        &mut s,
        "ByProduct",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let c_card = add_visual(
        &mut s,
        "ByCategory",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    let t_card = add_visual(
        &mut s,
        "Tip",
        "card",
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.tooltip_page",
        json!({"page": main, "visual": v, "tooltip_page": tip}),
    );
    let offered = |s: &Session| -> Vec<Value> {
        let mut p: Vec<Value> = visual_json(&s.snapshot(), &v)["interaction"]["drillthrough"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|d| d["page"].clone())
            .collect();
        p.sort_by_key(|x| x.to_string());
        p
    };
    let back = |s: &mut Session, page: &str| {
        let b = s
            .report
            .as_ref()
            .and_then(|r| r.pages.iter().find(|p| p.name == page))
            .and_then(|p| {
                p.visuals
                    .iter()
                    .find(|x| x.visual_type.as_deref() == Some("actionButton"))
            })
            .map(|x| x.name.clone())
            .unwrap_or_else(|| panic!("back button"));
        act(s, json!({"action": "button", "page": page, "visual": b}));
    };
    let total = vec![json!([1217.5])];

    // the top level: Garden 55, Toys 12, Wheels 1150.5; only the Category page is offered
    assert_eq!(
        rows(&s, &v),
        vec![
            json!(["Garden", 55.0]),
            json!(["Toys", 12.0]),
            json!(["Wheels", 1150.5])
        ]
    );
    assert_eq!(visual_json(&s.snapshot(), &v)["auto_title"], "Total by Category");
    assert_eq!(offered(&s), vec![json!(by_category)]);

    // drill through on Wheels to the Category page (1.15K), Back returns
    act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}],
               "target": by_category}),
    );
    assert_eq!(rows(&s, &c_card), vec![json!([1150.5])]);
    back(&mut s, &by_category);
    assert_eq!(s.snapshot()["report"]["active_page"], json!(main));

    // drill down on Wheels: Bike 150.5, Car 1000; the card keeps the total; both pages offered
    act(
        &mut s,
        json!({"action": "drill_down", "page": main, "visual": v, "point": [{"c": 0, "v": "Wheels"}]}),
    );
    assert_eq!(
        rows(&s, &v),
        vec![json!(["Wheels", "Bike", 150.5]), json!(["Wheels", "Car", 1000.0])]
    );
    assert_eq!(
        visual_json(&s.snapshot(), &v)["auto_title"],
        "Total by Category and Product"
    );
    assert_eq!(rows(&s, &card), total);
    let mut both = vec![json!(by_category), json!(by_product)];
    both.sort_by_key(|x| x.to_string());
    assert_eq!(offered(&s), both);

    // drill through on Car to the Product page (1.00K); Back keeps the drill
    act(
        &mut s,
        json!({"action": "drillthrough", "page": main, "visual": v,
               "point": [{"c": 0, "v": "Wheels"}, {"c": 1, "v": "Car"}], "target": by_product}),
    );
    assert_eq!(rows(&s, &p_card), vec![json!([1000.0])]);
    back(&mut s, &by_product);
    assert_eq!(
        rows(&s, &v),
        vec![json!(["Wheels", "Bike", 150.5]), json!(["Wheels", "Car", 1000.0])]
    );

    // drill up, then the next level: the seven products, titled by Product only
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    act(&mut s, json!({"action": "drill_next", "page": main, "visual": v}));
    assert_eq!(rows(&s, &v).len(), 7);
    assert_eq!(visual_json(&s.snapshot(), &v)["auto_title"], "Total by Product");
    assert_eq!(rows(&s, &card), total);

    // drill up, then expand: every category and product pair
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));
    act(
        &mut s,
        json!({"action": "drill_expand", "page": main, "visual": v}),
    );
    assert_eq!(rows(&s, &v).len(), 7);
    assert_eq!(
        visual_json(&s.snapshot(), &v)["auto_title"],
        "Total by Category and Product"
    );
    act(&mut s, json!({"action": "drill_up", "page": main, "visual": v}));

    // the tooltip page under Toys: 12.00
    act(
        &mut s,
        json!({"action": "tooltip", "page": main, "visual": v, "point": [{"c": 0, "v": "Toys"}]}),
    );
    assert_eq!(rows(&s, &t_card), vec![json!([12.0])]);
    act(
        &mut s,
        json!({"action": "tooltip", "page": main, "visual": v, "point": null}),
    );

    // View as ToysOnly: the chart shows Toys only and the card 12.00
    act(&mut s, json!({"action": "view_as", "roles": ["ToysOnly"]}));
    assert_eq!(rows(&s, &v), vec![json!(["Toys", 12.0])]);
    assert_eq!(rows(&s, &card), vec![json!([12.0])]);
}

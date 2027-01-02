//! What the commands write of a measure of the report is what they write of one of the model, with the report as its source, and
//! shows the same (G1453).

use bicraft_engine::Session;
use bicraft_report::Report;
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Sales by city, `[Sold]` in the model, and `[Plus]`, `[Color]` and `[Link]` in the report (`own`) or in the model.
fn sold(own: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sold"}));
    let rows = "DATATABLE(\"City\", STRING, \"Year\", INTEGER, \"Amount\", INTEGER, {{\"Oslo\", 2024, 10}, {\"Oslo\", 2025, 4}, \
                {\"Rome\", 2024, 3}, {\"Rome\", 2025, 8}, {\"Lima\", 2025, 9}})";
    let made = json!({"source_type": "calculated", "expression": rows});
    run(&mut s, "table.add", json!({"name": "T", "partition": made}));
    let sold = json!({"table": "T", "name": "Sold", "expression": "SUM(T[Amount])"});
    run(&mut s, "measure.add", sold);
    run(&mut s, "report.new", json!({"pages": ["Main"]}));
    let add = if own { "report_measure.add" } else { "measure.add" };
    for (name, dax) in [
        ("Plus", "20 - [Sold]"),
        ("Color", "IF([Sold] > 10, \"#FF0000\", \"#00FF00\")"),
        ("Link", "\"https://example.com/\" & [Sold]"),
    ] {
        run(
            &mut s,
            add,
            json!({"table": "T", "name": name, "expression": dax}),
        );
    }
    s
}

fn table(s: &mut Session) -> String {
    let fields = json!([{"role": "Values", "field": "T[City]"}, {"role": "Values", "field": "[Sold]"}]);
    let p = json!({"page": "Main", "visual_type": "tableEx", "fields": fields, "x": 0, "y": 0, "width": 400, "height": 300});
    run(s, "visual.add", p)["visual"].as_str().unwrap().to_string()
}

fn data(s: &Session, visual: &str) -> Value {
    let snap = s.snapshot();
    let list = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    list.iter().find(|v| v["name"] == visual).unwrap()["data"].clone()
}

/// The report as JSON, without the sources of its own measures and the random names.
fn bare(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.shift_remove("Schema");
            if o.contains_key("field") && o.contains_key("type") {
                o.shift_remove("name");
            }
            o.values_mut().for_each(bare);
        }
        Value::Array(l) => l.iter_mut().for_each(bare),
        _ => {}
    }
}

fn visual(r: &Report, name: &str) -> Value {
    let v = r.pages[0].visuals.iter().find(|v| v.name == name).unwrap();
    json!({"filters": v.filter_config, "extra": v.visual_extra, "fields": v.fields})
}

/// The edits that name a measure, each on a visual of its own.
fn edits() -> Vec<(&'static str, Value)> {
    vec![
        ("visual.filter", json!({"field": "[Plus]", "op": ">", "value": 8})),
        (
            "visual.filter",
            json!({"field": "T[Plus]", "conditions": [{"op": ">", "value": 6}, {"op": "<", "value": 10}]}),
        ),
        ("visual.set_sort", json!({"field": "[Plus]", "direction": "desc"})),
        (
            "visual.set_sort",
            json!({"field": "[Sold]", "then": [{"field": "[Plus]"}]}),
        ),
        (
            "visual.format",
            json!({"conditional": [{"target": "background", "series": "[Sold]",
            "rule": {"gradient": {"field": "[Plus]", "min": "#FFFFFF", "max": "#0000FF"}}}]}),
        ),
        (
            "visual.format",
            json!({"conditional": [{"target": "font_color", "series": "[Sold]",
            "rule": {"field_value": {"field": "[Color]"}}}]}),
        ),
        (
            "visual.format",
            json!({"conditional": [{"target": "title_text", "rule": {"field_value": {"field": "[Link]"}}}]}),
        ),
        ("visual.add_sparkline", json!({"y": "[Plus]", "x": "T[Year]"})),
    ]
}

/// Each command that names a measure writes one of the report as one of the model, but for its source, which a file must have;
/// and it shows the same.
#[test]
fn a_command_takes_a_measure_of_the_report_as_one_of_the_model() {
    let (mut own, mut model) = (sold(true), sold(false));
    for (id, p) in edits() {
        let mut written = Vec::new();
        for s in [&mut own, &mut model] {
            let name = table(s);
            let mut p = p.clone();
            (p["page"], p["visual"]) = (json!("Main"), json!(name));
            let out = run(s, id, p);
            let seen = (visual(s.report.as_ref().unwrap(), &name), data(s, &name));
            written.push((seen.0, seen.1, out["props"].clone()));
        }
        let [(of_own, shown, props), (of_model, same, as_model)] = <[_; 2]>::try_from(written).unwrap();
        let text = of_own.to_string();
        assert!(text.contains("\"Schema\":\"extension\""), "{id} {p}: {text}");
        let (mut a, mut b) = (of_own.clone(), of_model);
        bare(&mut a);
        bare(&mut b);
        assert_eq!(a["filters"], b["filters"], "{id} {p}");
        assert_eq!(a["extra"], b["extra"], "{id} {p}");
        assert_eq!(shown["status"], "ok", "{id} {p}: {shown}");
        assert_eq!(shown, same, "{id} {p}");
        assert_eq!(props, as_model, "{id} {p}: read back");
    }
    let issues = run(&mut own, "report.validate", json!({}));
    assert_eq!(issues["valid"], true, "{issues}");
}

fn rows(s: &Session, visual: &str) -> Value {
    let d = data(s, visual);
    assert_eq!(d["status"], "ok", "{d}");
    d["rows"].clone()
}

/// The first towns by a measure of the report: the table is read for its column and for the measure, by an alias for each, for
/// one alone is the report's.
#[test]
fn a_column_and_a_measure_of_the_report_have_an_alias_each() {
    let mut s = sold(true);
    let v = table(&mut s);
    let p = json!({"page": "Main", "visual": v, "field": "T[City]", "top": 1, "by": "[Plus]"});
    run(&mut s, "visual.filter", p);
    // (20 less 9 is the most)
    assert_eq!(rows(&s, &v), json!([["Lima", 9]]));
    let of = visual(s.report.as_ref().unwrap(), &v);
    let query = &of["filters"]["filters"][0]["filter"]["From"][0]["Expression"]["Subquery"]["Query"];
    let from = query["From"].as_array().unwrap();
    assert_eq!(from.len(), 2, "{query}");
    assert_eq!(
        (from[0].get("Schema"), &from[1]["Schema"]),
        (None, &json!("extension"))
    );
    assert_eq!(
        query["OrderBy"][0]["Expression"]["Measure"]["Expression"]["SourceRef"]["Source"],
        from[1]["Name"]
    );
    assert_eq!(
        query["Select"][0]["Column"]["Expression"]["SourceRef"]["Source"],
        from[0]["Name"]
    );
    // another edit of the card keeps it so
    let p = json!({"page": "Main", "visual": v, "field": "T[City]", "top": 2, "by": "[Plus]", "direction": "bottom"});
    run(&mut s, "visual.filter", p);
    assert_eq!(rows(&s, &v).as_array().unwrap().len(), 2);
}

/// A card set, changed, and taken away; a name that a measure of the model has too is the model's.
#[test]
fn a_card_on_a_measure_of_the_report_is_edited_as_any() {
    let mut s = sold(true);
    let v = table(&mut s);
    let at = |p: Value| {
        let mut p = p;
        (p["page"], p["visual"]) = (json!("Main"), json!(v));
        p
    };
    run(
        &mut s,
        "visual.filter",
        at(json!({"field": "[Plus]", "op": ">", "value": 8})),
    );
    run(
        &mut s,
        "visual.filter",
        at(json!({"field": "[plus]", "op": "<", "value": 8, "locked": true})),
    );
    let of = visual(s.report.as_ref().unwrap(), &v);
    let cards = of["filters"]["filters"].as_array().unwrap();
    assert_eq!(cards.len(), 1, "one card for the measure: {cards:?}");
    assert_eq!(cards[0]["filter"]["From"][0]["Schema"], "extension");
    assert_eq!(rows(&s, &v), json!([["Oslo", 14]]));
    // beside another card, which is edited alone
    run(
        &mut s,
        "visual.filter",
        at(json!({"field": "T[City]", "in": ["Oslo", "Lima"]})),
    );
    assert_eq!(rows(&s, &v), json!([["Oslo", 14]]));
    run(&mut s, "visual.clear_filters", at(json!({"field": "[Plus]"})));
    assert_eq!(rows(&s, &v).as_array().unwrap().len(), 2);
    let sold = s.execute(
        "visual.filter",
        &at(json!({"field": "[Gone]", "op": ">", "value": 8})),
    );
    assert!(sold.unwrap_err().contains("no measure named"));
    // a page takes columns alone
    let p = json!({"page": "Main", "field": "[Plus]", "op": ">", "value": 8});
    let why = s.execute("page.filter", &p).unwrap_err();
    assert!(why.contains("is filtered on a visual"), "{why}");
}

/// What is extracted of a report is applied again without a change, and to a visual without its filters.
#[test]
fn an_extracted_filter_on_a_measure_of_the_report_applies_again() {
    let mut s = sold(true);
    let v = table(&mut s);
    for (id, p) in [
        ("visual.filter", json!({"field": "[Plus]", "op": ">", "value": 8})),
        ("visual.set_sort", json!({"field": "[Plus]"})),
    ] {
        let mut p = p;
        (p["page"], p["visual"]) = (json!("Main"), json!(v));
        run(&mut s, id, p);
    }
    let before = s.report.clone();
    let spec = run(&mut s, "report.extract", json!({}));
    assert!(spec.to_string().contains("[Plus]"), "{spec}");
    let spec = spec.get("spec").cloned().unwrap_or(spec);
    run(&mut s, "report.apply", json!({"spec": spec}));
    assert_eq!(s.report, before);
}

/// A reader sorts by a measure of the report in their own view.
#[test]
fn a_reader_sorts_by_a_measure_of_the_report() {
    let mut s = sold(true);
    let fields = json!([{"role": "Values", "field": "T[City]"}, {"role": "Values", "field": "[Plus]"}]);
    let p = json!({"page": "Main", "visual_type": "tableEx", "fields": fields, "x": 0, "y": 0, "width": 400, "height": 300});
    let v = run(&mut s, "visual.add", p)["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let first = |s: &Session| rows(s, &v)[0][0].clone();
    for (direction, city) in [("desc", "Lima"), ("asc", "Oslo")] {
        let p =
            json!({"action": "sort", "page": "Main", "visual": v, "field": "[Plus]", "direction": direction});
        run(&mut s, "view.interact", p);
        assert_eq!(first(&s), city, "{direction}");
    }
    let p =
        json!({"action": "filter", "page": "Main", "visual": v, "field": "[Plus]", "op": ">", "value": 8});
    run(&mut s, "view.interact", p);
    assert_eq!(rows(&s, &v).as_array().unwrap().len(), 2);
}

/// The author of a report over a published model has no model here, and measures of the report alone.
#[test]
fn a_measure_of_the_report_is_named_without_a_model() {
    let mut s = sold(true);
    let v = table(&mut s);
    s.model = None;
    for (id, p) in edits() {
        let mut p = p;
        if p.to_string().contains("[Sold]") && id == "visual.format" {
            p = serde_json::from_str(&p.to_string().replace("[Sold]", "T[City]")).unwrap();
        }
        (p["page"], p["visual"]) = (json!("Main"), json!(v));
        run(&mut s, id, p);
    }
    let text = visual(s.report.as_ref().unwrap(), &v).to_string();
    for m in ["Plus", "Color", "Link"] {
        let at = format!("\"Schema\":\"extension\",\"Entity\":\"T\"}}}},\"Property\":\"{m}\"");
        assert!(text.contains(&at), "{m}: {text}");
    }
    let p = json!({"page": "Main", "visual": v, "field": "[Other]", "op": ">", "value": 8});
    let why = s.execute("visual.filter", &p).unwrap_err();
    assert!(why.contains("no model is open"), "{why}");
}

/// What the page shows of a visual, its name and the sources of the report's measures apart.
fn shown(s: &Session, visual: &str) -> Value {
    let snap = s.snapshot();
    let list = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let mut v = list.iter().find(|x| x["name"] == visual).unwrap().clone();
    v.as_object_mut().unwrap().remove("name");
    bare(&mut v);
    v
}

/// A button's link, a figure in a text box, a title, an end of an axis and a colour of BIcraft's visuals, which a measure of the
/// report gives, are those that one of the model gives.
#[test]
fn a_property_that_a_measure_of_the_report_gives_is_shown() {
    let drawn = |own: bool| {
        let mut s = sold(own);
        let of = json!({"page": "Main", "kind": "blank", "x": 0, "y": 0, "width": 100, "height": 40});
        let button = run(&mut s, "button.add", of)["visual"].clone();
        let p = json!({"page": "Main", "visual": button, "type": "web_url", "destination_field": "[Link]"});
        run(&mut s, "visual.set_action", p);
        let paragraphs = json!([{"runs": [{"value": "[Plus]"}]}]);
        let of =
            json!({"page": "Main", "paragraphs": paragraphs, "x": 0, "y": 50, "width": 100, "height": 40});
        let text = run(&mut s, "textbox.add", of)["visual"].clone();
        let of = json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 0, "y": 100, "width": 400, "height": 300,
                        "fields": [{"role": "Category", "field": "T[City]"}, {"role": "Y", "field": "[Sold]"}]});
        let chart = run(&mut s, "visual.add", of)["visual"].clone();
        let title = json!([{"target": "title_text", "rule": {"field_value": {"field": "[Link]"}}}]);
        let p = json!({"page": "Main", "visual": chart, "conditional": title});
        run(&mut s, "visual.format", p);
        let p = json!({"page": "Main", "visual": chart, "axis": "y", "max_measure": "[Plus]"});
        run(&mut s, "visual.axis", p);
        let of = json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 500, "y": 100, "width": 400, "height": 300,
                        "fields": [{"role": "Category", "field": "T[City]"}, {"role": "Y", "field": "[Sold]"}]});
        let ours = run(&mut s, "visual.add", of)["visual"].clone();
        let options = json!({"colors": {"value": {"measure": "[Color]"}}});
        let p = json!({"page": "Main", "visual": ours, "kind": "bullet", "options": options});
        run(&mut s, "visual.set_bicraft_visual", p);
        [button, text, chart, ours].map(|v| shown(&s, v.as_str().unwrap()))
    };
    let (own, model) = (drawn(true), drawn(false));
    assert_eq!(
        own[0]["action"]["dynamic_destination"], "https://example.com/34",
        "{}",
        own[0]
    );
    assert!(own[1]["text"].to_string().contains("-14"), "{}", own[1]);
    assert_eq!(own[2]["title"], "https://example.com/34", "{}", own[2]);
    assert!(own[3].to_string().contains("#FF0000"), "{}", own[3]);
    for (a, b) in own.iter().zip(&model) {
        assert_eq!(a, b);
    }
}

/// A goal line and error bars by measures of the report are those by measures of the model.
#[test]
fn a_goal_line_and_error_bars_read_a_measure_of_the_report() {
    let lines =
        json!([{"kind": "constant", "value_measure": "[Plus]"}, {"kind": "error_bars", "upper": "[Plus]"}]);
    let drawn = |own: bool| {
        let mut s = sold(own);
        let fields = json!([{"role": "Category", "field": "T[City]"}, {"role": "Y", "field": "[Sold]"}]);
        let p = json!({"page": "Main", "visual_type": "clusteredColumnChart", "fields": fields,
                       "x": 0, "y": 0, "width": 400, "height": 300});
        let v = run(&mut s, "visual.add", p)["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let p = json!({"page": "Main", "visual": v, "lines": lines});
        let out = run(&mut s, "visual.analytics", p);
        (out["props"]["analytics"].clone(), shown(&s, &v))
    };
    let own = drawn(true);
    assert_eq!(own.1["data"]["status"], "ok", "{}", own.1);
    assert_eq!(own, drawn(false));
}

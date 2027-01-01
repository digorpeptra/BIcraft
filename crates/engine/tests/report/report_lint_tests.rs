//! The report rules of `model.analyze` (`report_lint.rs`): references a synthetic report makes
//! to objects renamed or removed in its model, each with its place, severity and, where an
//! existing command removes it, the fix (which is run and checked).

use bicraft_report::{FieldBinding, FieldRef, NamedDocument, Page, Position, Report, Visual};
use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn col(t: &str, c: &str) -> Value {
    json!({"Column": {"Expression": {"SourceRef": {"Entity": t}}, "Property": c}})
}

fn meas(t: &str, m: &str) -> Value {
    json!({"Measure": {"Expression": {"SourceRef": {"Entity": t}}, "Property": m}})
}

fn filter(name: &str, field: Value) -> Value {
    json!({"name": name, "field": field, "type": "Categorical"})
}

fn binding(role: &str, field: FieldRef) -> FieldBinding {
    FieldBinding {
        role: role.into(),
        field,
        display_name: None,
        show_as: None,
    }
}

fn column(t: &str, c: &str) -> FieldRef {
    FieldRef::Column {
        table: t.into(),
        column: c.into(),
    }
}

fn measure(t: &str, m: &str) -> FieldRef {
    FieldRef::Measure {
        table: t.into(),
        measure: m.into(),
    }
}

const SIZE: Position = Position {
    x: 0.0,
    y: 0.0,
    z: 0.0,
    width: 300.0,
    height: 200.0,
    tab_order: None,
};

/// Sales(Region, Amount, Cost) with [Total] and [Margin]; a chart, a card and a table on page
/// "Overview", a drillthrough page "Details", report, page and visual filters, a bookmark.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.add", json!({"name": "Sales"})),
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
            json!({"table": "Sales", "name": "Cost", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Margin", "expression": "[Total] - SUM(Sales[Cost])"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let mut chart = Visual {
        name: "chart".into(),
        position: SIZE,
        visual_type: Some("clusteredColumnChart".into()),
        fields: vec![
            binding("Category", column("Sales", "Region")),
            binding("Y", measure("Sales", "Total")),
        ],
        filter_config: Some(json!({"filters": [filter("f1", col("Sales", "Cost"))]})),
        ..Default::default()
    };
    chart.visual_extra.insert(
        "objects".into(),
        json!({"dataPoint": [{"properties": {"fill": {"solid": {"color": {"expr": {"Measure": {
            "Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Margin"}}}}}}}]}),
    );
    let card = Visual {
        name: "card".into(),
        position: SIZE,
        visual_type: Some("card".into()),
        fields: vec![binding("Values", measure("Sales", "Margin"))],
        ..Default::default()
    };
    let details = Page {
        name: "p2".into(),
        display_name: "Details".into(),
        width: 1280.0,
        height: 720.0,
        filter_config: Some(json!({"filters": [{"name": "d1", "field": col("Sales", "Region"),
            "type": "Categorical", "howCreated": "Drillthrough"}]})),
        ..Default::default()
    };
    s.report = Some(Report {
        filter_config: Some(json!({"filters": [filter("r1", col("Sales", "Region"))]})),
        pages: vec![
            Page {
                name: "p1".into(),
                display_name: "Overview".into(),
                width: 1280.0,
                height: 720.0,
                filter_config: Some(json!({"filters": [filter("pf", col("Sales", "Cost"))]})),
                visuals: vec![chart, card],
                ..Default::default()
            },
            details,
        ],
        bookmarks: vec![NamedDocument {
            name: "Bookmark1".into(),
            document: json!({"name": "Bookmark1", "displayName": "Bookmark 1", "explorationState": {"version": "1.0.0", "activeSection": "p1", "sections": {"p1": {"visualContainers": {},
                "filters": {"byExpr": [{"name": "b1", "expression": meas("Sales", "Margin")}]}}}}}).into(),
        }],
        ..Default::default()
    });
    s
}

fn report_findings(v: &Value) -> Vec<Value> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["category"] == "Report references")
        .cloned()
        .collect()
}

fn analyze(s: &mut Session) -> Vec<Value> {
    let v = run(s, "model.analyze", json!({"default_rules": false}));
    report_findings(&v)
}

#[test]
fn a_clean_report_has_no_report_finding_and_every_rule_is_listed() {
    let mut s = session();
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "all_rules": true}),
    );
    assert!(report_findings(&v).is_empty(), "{:#}", v["findings"]);
    let rules: Vec<&str> = v["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["source"] == "bicraft report rules")
        .map(|r| r["rule_id"].as_str().unwrap())
        .collect();
    assert_eq!(rules.len(), 11, "{rules:?}");
    assert!(rules.contains(&"REPORT_BROKEN_FILTER"));
    assert!(
        v["rules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "evaluated")
    );
    // off on request; a model alone has none of them
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "report_rules": false, "model_rules": false}),
    );
    assert_eq!(v["summary"]["rules"], 0);
    s.report = None;
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "model_rules": false}),
    );
    assert_eq!(v["summary"]["rules"], 0);
}

#[test]
fn a_removed_measure_is_found_in_every_place_with_its_location() {
    let mut s = session();
    // removed without the report following: the card, the chart's formatting and the bookmark
    // still name it
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let f = analyze(&mut s);
    let by_rule = |id: &str| f.iter().filter(|x| x["rule_id"] == id).collect::<Vec<_>>();
    let visual = by_rule("REPORT_BROKEN_VISUAL_FIELD");
    assert_eq!(visual.len(), 1, "{f:#?}");
    let card = visual[0];
    assert_eq!(card["severity"], "error");
    assert_eq!(card["object"], "'Sales'[Margin]");
    assert_eq!(
        card["location"],
        json!({"kind": "visual", "page": "Overview", "page_name": "p1", "visual": "card",
               "visual_type": "card", "role": "Values"})
    );
    assert!(
        card["message"].as_str().unwrap().contains("visual \"card\""),
        "{card}"
    );
    assert_eq!(
        card["fix"],
        json!({"command": "visual.unbind", "params": {"page": "p1", "visual": "card", "role": "Values", "index": 0}})
    );
    let fmt = by_rule("REPORT_BROKEN_FORMATTING");
    assert_eq!(fmt.len(), 1, "{f:#?}");
    assert_eq!(fmt[0]["location"]["visual"], "chart");
    assert_eq!(
        fmt[0]["fix"],
        json!({"command": "report.remove_reference", "params": {"field": "'Sales'[Margin]",
               "place": "formatting", "page": "p1", "visual": "chart"}})
    );
    let bm = by_rule("REPORT_BROKEN_BOOKMARK");
    assert_eq!(bm.len(), 1, "{f:#?}");
    assert_eq!(bm[0]["severity"], "warning");
    assert_eq!(bm[0]["location"]["bookmark"], "Bookmark1");
    assert_eq!(
        bm[0]["fix"],
        json!({"command": "report.remove_reference", "params": {"field": "'Sales'[Margin]",
               "place": "bookmark", "bookmark": "Bookmark1"}})
    );
    // the fix runs and the finding goes
    let fix = card["fix"].clone();
    run(&mut s, fix["command"].as_str().unwrap(), fix["params"].clone());
    let f = analyze(&mut s);
    assert!(
        !f.iter().any(|x| x["rule_id"] == "REPORT_BROKEN_VISUAL_FIELD"),
        "{f:#?}"
    );
    // the formatting fix drops the fill rule (and its entry, left empty), the bookmark fix its
    // filter; one undo step brings a fix back
    let fmt = f
        .iter()
        .find(|x| x["rule_id"] == "REPORT_BROKEN_FORMATTING")
        .unwrap();
    run_fix(&mut s, fmt);
    let chart = &s.report.as_ref().unwrap().pages[0].visuals[0];
    assert!(
        chart.visual_extra.get("objects").is_none(),
        "{:?}",
        chart.visual_extra
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(
        analyze(&mut s)
            .iter()
            .any(|x| x["rule_id"] == "REPORT_BROKEN_FORMATTING")
    );
    let rest = fix_all(&mut s);
    assert!(rest.is_empty(), "{rest:#?}");
    let doc = &s.report.as_ref().unwrap().bookmarks[0].document;
    assert_eq!(
        doc["explorationState"]["sections"]["p1"]["filters"]["byExpr"],
        json!([])
    );
    assert_valid(&mut s);
    // asked again, the commands refuse and change nothing
    for p in [
        json!({"field": "'Sales'[Margin]", "place": "formatting", "page": "p1", "visual": "chart"}),
        json!({"field": "'Sales'[Margin]", "place": "bookmark", "bookmark": "Bookmark1"}),
        json!({"field": "'Sales'[Margin]", "place": "drillthrough", "page": "Details"}),
        json!({"field": "'Sales'[Margin]", "place": "elsewhere"}),
    ] {
        assert!(s.execute("report.remove_reference", &p).is_err(), "{p}");
    }
}

/// A PBIR bookmark's visual filter card, as `bookmark.capture` writes it: keyed by name under
/// `filters.byName`, its field named through the query's `From` alias (found in Desktop checks,
/// 2026-11-23: the bookmark fix said "nothing at that place refers").
#[test]
fn a_bookmark_filter_card_by_name_is_removed() {
    let mut s = session();
    if let Some(r) = s.report.as_mut() {
        std::sync::Arc::make_mut(&mut r.bookmarks[0].document)["explorationState"]["sections"]["p1"]["visualContainers"] = json!({
            "chart": {"filters": {"byName": {"vf": {"name": "vf", "type": "Advanced", "filter": {
                "Version": 2, "From": [{"Name": "s", "Entity": "Sales", "Type": 0}],
                "Where": [{"Condition": {"Comparison": {"ComparisonKind": 1,
                    "Left": {"Measure": {"Expression": {"SourceRef": {"Source": "s"}}, "Property": "Margin"}},
                    "Right": {"Literal": {"Value": "0L"}}}}}]}}}}}});
    }
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let v = run(
        &mut s,
        "report.remove_reference",
        json!({"field": "'Sales'[Margin]", "place": "bookmark", "bookmark": "Bookmark1"}),
    );
    assert_eq!(v["removed"], 2, "{v}");
    let doc = &s.report.as_ref().unwrap().bookmarks[0].document;
    assert_eq!(
        doc["explorationState"]["sections"]["p1"]["visualContainers"]["chart"]["filters"]["byName"],
        json!({})
    );
    assert!(
        !analyze(&mut s)
            .iter()
            .any(|x| x["rule_id"] == "REPORT_BROKEN_BOOKMARK")
    );
}

/// A bookmark that holds the state of every page is told, and its fix keeps its own page's: applied, it then
/// leaves the other pages alone.
#[test]
fn a_bookmark_that_holds_every_page_is_shortened() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "report.new", json!({"pages": ["One", "Two", "Three"]}));
    run(&mut s, "bookmark.capture", json!({"display_name": "Short"}));
    run(&mut s, "bookmark.capture", json!({"display_name": "Long"}));
    let r = s.report.as_mut().unwrap();
    let names: Vec<String> = r.pages.iter().map(|p| p.name.clone()).collect();
    let doc = std::sync::Arc::make_mut(&mut r.bookmarks[1].document);
    let own = doc["explorationState"]["activeSection"]
        .as_str()
        .unwrap()
        .to_string();
    let state = doc["explorationState"]["sections"][&own].clone();
    for n in &names {
        doc["explorationState"]["sections"][n] = state.clone();
    }
    let f = analyze(&mut s);
    let long = of_rule(&f, "REPORT_LONG_BOOKMARK");
    assert_eq!(long.len(), 1, "{f:#?}");
    assert_eq!(
        (&long[0]["object"], &long[0]["severity"]),
        (&json!("Long"), &json!("info"))
    );
    run_fix(&mut s, &long[0]);
    let doc = &s.report.as_ref().unwrap().bookmarks[1].document;
    let left: Vec<&String> = doc["explorationState"]["sections"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(left, [&own]);
    assert!(of_rule(&analyze(&mut s), "REPORT_LONG_BOOKMARK").is_empty());
}

fn run_fix(s: &mut Session, finding: &Value) {
    let fix = &finding["fix"];
    assert!(fix.is_object(), "no fix: {finding:#}");
    run(s, fix["command"].as_str().unwrap(), fix["params"].clone());
}

/// Runs the first offered fix until none is left (each must remove its finding); returns what
/// remains.
fn fix_all(s: &mut Session) -> Vec<Value> {
    for _ in 0..32 {
        let f = analyze(s);
        let Some(x) = f.iter().find(|x| x.get("fix").is_some()) else {
            return f;
        };
        let before = f.len();
        run_fix(s, x);
        let after = analyze(s).len();
        assert!(after < before, "{x:#} left {after} of {before} findings");
    }
    panic!("fixes do not converge: {:#?}", analyze(s));
}

fn assert_valid(s: &mut Session) {
    let v = run(s, "report.validate", json!({}));
    assert_eq!(v["error_count"], 0, "{v:#}");
}

#[test]
fn a_renamed_column_breaks_filters_drillthrough_and_the_axis_with_a_suggestion() {
    let mut s = session();
    // renamed in the model only (update_report defaults to false)
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Region", "new_name": "Regions"}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Cost", "new_name": "Unit Cost"}),
    );
    let f = analyze(&mut s);
    let kinds: Vec<(String, String)> = f
        .iter()
        .map(|x| {
            (
                x["rule_id"].as_str().unwrap().to_string(),
                x["location"]["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    for want in [
        ("REPORT_BROKEN_VISUAL_FIELD", "visual"),
        ("REPORT_BROKEN_FILTER", "visual filter"),
        ("REPORT_BROKEN_FILTER", "page filter"),
        ("REPORT_BROKEN_FILTER", "report filter"),
        ("REPORT_BROKEN_DRILLTHROUGH", "drillthrough"),
    ] {
        assert!(
            kinds.contains(&(want.0.to_string(), want.1.to_string())),
            "{want:?} not in {kinds:?}"
        );
    }
    let axis = f.iter().find(|x| x["location"]["kind"] == "visual").unwrap();
    assert_eq!(axis["suggestion"], "'Sales'[Regions]");
    assert!(
        axis["message"]
            .as_str()
            .unwrap()
            .contains("did you mean 'Sales'[Regions]?")
    );
    let cost = f.iter().find(|x| x["object"] == "'Sales'[Cost]").unwrap();
    assert_eq!(cost["suggestion"], "'Sales'[Unit Cost]");
    let drill = f
        .iter()
        .find(|x| x["location"]["kind"] == "drillthrough")
        .unwrap();
    assert_eq!(drill["location"]["page"], "Details");
    assert_eq!(drill["object_type"], "Page");
    // a near field: every fix re-binds to it
    assert_eq!(
        drill["fix"],
        json!({"command": "report.rebind", "params": {"from": "'Sales'[Region]", "to": "'Sales'[Regions]"}})
    );
    assert!(f.iter().all(|x| x["fix"]["command"] == "report.rebind"), "{f:#?}");
    // one re-bind fixes every reference to the field, and is one undo step
    run_fix(&mut s, drill);
    let after = analyze(&mut s);
    assert!(after.iter().all(|x| x["object"] == "'Sales'[Cost]"), "{after:#?}");
    let r = s.report.as_ref().unwrap();
    assert_eq!(r.pages[0].visuals[0].fields[0].field, column("Sales", "Regions"));
    assert_eq!(
        r.pages[1].filter_config.as_ref().unwrap()["filters"][0]["field"],
        col("Sales", "Regions")
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(analyze(&mut s).len(), f.len());
    let rest = fix_all(&mut s);
    assert!(rest.is_empty(), "{rest:#?}");
    assert_valid(&mut s);
    // the field is now in the model: refused; so is a target of another kind or not in the model
    for p in [
        json!({"from": "Sales[Regions]", "to": "Sales[Amount]"}),
        json!({"from": "Sales[Nothing]", "to": "Sales[Amount]"}),
        json!({"from": "Sales[Region]", "to": "Sales[Nope]"}),
        json!({"from": "[Region]", "to": "Sales[Amount]"}),
        json!({"from": "Sales[Region]", "to": "Sum(Sales[Amount])"}),
    ] {
        assert!(s.execute("report.rebind", &p).is_err(), "{p}");
    }
}

#[test]
fn a_drillthrough_field_without_a_near_name_is_removed_from_the_page() {
    let mut s = session();
    // a drillthrough page as page.set_type writes it: filter cards and binding parameters
    run(
        &mut s,
        "page.set_type",
        json!({"page": "Details", "type": "drillthrough", "fields": ["Sales[Region]", "Sales[Cost]"]}),
    );
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Region", "new_name": "Zone"}),
    );
    let f = analyze(&mut s);
    let drill: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_BROKEN_DRILLTHROUGH")
        .collect();
    assert!(!drill.is_empty(), "{f:#?}");
    assert!(drill.iter().all(|x| x.get("suggestion").is_none()), "{drill:#?}");
    assert_eq!(
        drill[0]["fix"],
        json!({"command": "report.remove_reference", "params": {"field": "'Sales'[Region]",
               "place": "drillthrough", "page": "p2"}})
    );
    run_fix(&mut s, drill[0]);
    let page = &s.report.as_ref().unwrap().pages[1];
    let binding = &page.extra["pageBinding"];
    assert_eq!(binding["type"], "Drillthrough");
    assert_eq!(binding["parameters"].as_array().unwrap().len(), 1, "{binding:#}");
    let filters = page.filter_config.as_ref().unwrap()["filters"]
        .as_array()
        .unwrap();
    assert_eq!(filters.len(), 1);
    assert_eq!(filters[0]["field"], col("Sales", "Cost"));
    assert!(
        !analyze(&mut s)
            .iter()
            .any(|x| x["rule_id"] == "REPORT_BROKEN_DRILLTHROUGH")
    );
    let rest = fix_all(&mut s);
    assert!(rest.is_empty(), "{rest:#?}");
    assert_valid(&mut s);
}

#[test]
fn a_removed_table_is_named_as_such() {
    let mut s = session();
    if let Some(r) = s.report.as_mut() {
        r.pages[0].visuals[1].fields = vec![binding("Values", measure("Budget", "Plan"))];
    }
    let f = analyze(&mut s);
    assert_eq!(f.len(), 1, "{f:#?}");
    assert!(
        f[0]["message"]
            .as_str()
            .unwrap()
            .contains("the model has no table 'Budget'"),
        "{}",
        f[0]
    );
}

#[test]
fn stale_query_refs_selectors_and_interactions() {
    let mut s = session();
    if let Some(r) = s.report.as_mut() {
        let chart = &mut r.pages[0].visuals[0];
        chart.visual_extra.insert(
            "query".into(),
            json!({"queryState": {
                "Category": {"projections": [{"field": col("Sales", "Region"), "queryRef": "Sales.Region"}]},
                "Y": {"projections": [{"field": meas("Sales", "Total"), "queryRef": "Sales.Old Total"}]}}}),
        );
        chart.visual_extra.insert(
            "objects".into(),
            json!({"dataPoint": [{"properties": {"fill": {"solid": {"color": {"expr": {"Literal": {"Value": "'#FF0000'"}}}}}},
                                  "selector": {"metadata": "Sales.Old Total"}},
                                 {"properties": {"fill": {"solid": {"color": {"expr": {"Literal": {"Value": "'#00FF00'"}}}}}},
                                  "selector": {"metadata": "Sales.Totl"}}]}),
        );
        r.pages[0].extra.insert(
            "visualInteractions".into(),
            json!([{"source": "chart", "target": "gone", "type": "NoFilter"},
                   {"source": "chart", "target": "card", "type": "NoFilter"}]),
        );
    }
    let f = analyze(&mut s);
    let stale: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_STALE_QUERYREF")
        .collect();
    assert_eq!(stale.len(), 1, "{f:#?}");
    assert_eq!(stale[0]["location"]["query_ref"], "Sales.Old Total");
    assert_eq!(stale[0]["suggestion"], "Sales.Total");
    assert_eq!(stale[0]["location"]["role"], "Y");
    let sel: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_STALE_SELECTOR")
        .collect();
    assert_eq!(sel.len(), 1, "{f:#?}");
    assert_eq!(sel[0]["object"], "Sales.Totl");
    assert_eq!(sel[0]["location"]["object"], "dataPoint");
    let dangling: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_DANGLING_INTERACTION")
        .collect();
    assert_eq!(dangling.len(), 1, "{f:#?}");
    assert_eq!(dangling[0]["object"], "gone");
    assert_eq!(dangling[0]["location"]["end"], "target");
    // the queryRef fix renames the projection and the selector keyed to it
    assert_eq!(
        stale[0]["fix"],
        json!({"command": "visual.fix_query_refs", "params": {"page": "p1", "visual": "chart"}})
    );
    run_fix(&mut s, stale[0]);
    let chart = &s.report.as_ref().unwrap().pages[0].visuals[0];
    assert_eq!(
        chart.visual_extra["query"]["queryState"]["Y"]["projections"][0]["queryRef"],
        "Sales.Total"
    );
    assert_eq!(
        chart.visual_extra["objects"]["dataPoint"][0]["selector"]["metadata"],
        "Sales.Total"
    );
    let f = analyze(&mut s);
    assert!(
        !f.iter().any(|x| x["rule_id"] == "REPORT_STALE_QUERYREF"),
        "{f:#?}"
    );
    assert_valid(&mut s);
    assert!(
        s.execute("visual.fix_query_refs", &json!({"page": "p1", "visual": "chart"}))
            .is_err()
    );
}

#[test]
fn a_stale_query_ref_whose_own_name_is_taken_has_no_fix() {
    let mut s = session();
    if let Some(r) = s.report.as_mut() {
        r.pages[0].visuals[0].visual_extra.insert(
            "query".into(),
            json!({"queryState": {
                "Category": {"projections": [{"field": col("Sales", "Region"), "queryRef": "Sales.Total"}]},
                "Y": {"projections": [{"field": meas("Sales", "Total"), "queryRef": "Sales.Region"}]}}}),
        );
    }
    let f = analyze(&mut s);
    let stale: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_STALE_QUERYREF")
        .collect();
    assert_eq!(stale.len(), 2, "{f:#?}");
    assert!(stale.iter().all(|x| x.get("fix").is_none()), "{stale:#?}");
}

#[test]
fn a_field_parameter_listing_a_removed_measure() {
    let mut s = session();
    run(
        &mut s,
        "parameter.fields",
        json!({"name": "Metric", "fields": ["[Total]", "[Margin]"], "add_slicer": false}),
    );
    assert!(analyze(&mut s).is_empty());
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let f = analyze(&mut s);
    let fp: Vec<&Value> = f
        .iter()
        .filter(|x| x["rule_id"] == "REPORT_BROKEN_FIELD_PARAMETER")
        .collect();
    assert_eq!(fp.len(), 1, "{f:#?}");
    assert_eq!(fp[0]["location"]["field_parameter"], "Metric");
    assert_eq!(fp[0]["severity"], "error");
    // no near measure: the row goes (the card and bookmark are fixed too)
    let fp0 = fp[0].clone();
    assert_eq!(fp0["fix"]["command"], "parameter.fix_field");
    assert!(fp0["fix"]["params"].get("to").is_none(), "{fp0:#}");
    run_fix(&mut s, &fp0);
    let expr = metric_expression(&s);
    assert!(
        expr.contains("NAMEOF('Sales'[Total])") && !expr.contains("Margin"),
        "{expr}"
    );
    let rest = fix_all(&mut s);
    assert!(rest.is_empty(), "{rest:#?}");
    assert_valid(&mut s);
    // the only field left cannot go
    assert!(
        s.execute(
            "parameter.fix_field",
            &json!({"name": "Metric", "field": "'Sales'[Total]"})
        )
        .is_err()
    );
}

fn metric_expression(s: &Session) -> String {
    s.model.as_ref().unwrap().table("Metric").unwrap().partitions[0]
        .expression
        .clone()
        .unwrap()
}

#[test]
fn a_field_parameter_field_is_pointed_at_the_near_measure() {
    let mut s = session();
    run(
        &mut s,
        "parameter.fields",
        json!({"name": "Metric", "fields": ["[Total]", "[Margin]"], "add_slicer": false}),
    );
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Margins", "expression": "[Total] - SUM(Sales[Cost])"}),
    );
    let f = analyze(&mut s);
    let fp = f
        .iter()
        .find(|x| x["rule_id"] == "REPORT_BROKEN_FIELD_PARAMETER")
        .unwrap();
    assert_eq!(fp["fix"]["params"]["to"], "'Sales'[Margins]", "{fp:#}");
    run_fix(&mut s, fp);
    let expr = metric_expression(&s);
    assert!(expr.contains("NAMEOF('Sales'[Margins])"), "{expr}");
    assert!(expr.contains("\"Margin\""), "the label stays: {expr}");
    // one undo step puts it back
    run(&mut s, "edit.undo", json!({}));
    assert!(metric_expression(&s).contains("[Margin])"));
    let rest = fix_all(&mut s);
    assert!(rest.is_empty(), "{rest:#?}");
    assert_valid(&mut s);
}

#[test]
fn filters_by_rule_id_severity_and_cap() {
    let mut s = session();
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "rule_ids": ["report_broken_bookmark"]}),
    );
    assert_eq!(v["summary"]["rules"], 1);
    assert_eq!(report_findings(&v).len(), 1);
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "severity_min": "error"}),
    );
    assert!(report_findings(&v).iter().all(|x| x["severity"] == "error"));
    let v = run(
        &mut s,
        "model.analyze",
        json!({"default_rules": false, "max_findings": 1}),
    );
    assert_eq!(report_findings(&v).len(), 1);
    assert!(v["findings_omitted"].as_u64().unwrap() >= 2, "{v}");
    assert!(
        s.execute("model.analyze", &json!({"report_rules": "yes"}))
            .is_err()
    );
}

fn level(t: &str, h: &str, l: &str) -> Value {
    json!({"HierarchyLevel": {"Expression": {"Hierarchy": {
        "Expression": {"SourceRef": {"Entity": t}}, "Hierarchy": h}}, "Level": l}})
}

/// The findings of a rule, after its fixes were checked: each says what it changes, or nothing
/// when nothing shown changes.
fn of_rule(f: &[Value], id: &str) -> Vec<Value> {
    f.iter().filter(|x| x["rule_id"] == id).cloned().collect()
}

/// Every offered fix, run alone on the session as it is: its finding goes, `report.validate` and
/// `model.validate` find nothing new, and one undo brings the report back.
fn check_each_fix(s: &mut Session) {
    let errors = |s: &mut Session| {
        run(s, "report.validate", json!({}))["error_count"]
            .as_u64()
            .unwrap()
    };
    let (found, broken) = (analyze(s), errors(s));
    let before = s.report.clone();
    for x in found.iter().filter(|x| x.get("fix").is_some()) {
        run_fix(s, x);
        let left = analyze(s);
        assert!(!left.contains(x), "still there after its fix: {x:#}");
        assert!(left.len() < found.len(), "{x:#}");
        assert!(errors(s) <= broken, "{x:#}");
        assert_eq!(run(s, "model.validate", json!({}))["valid"], true, "{x:#}");
        run(s, "edit.undo", json!({}));
        assert_eq!(s.report, before, "one undo step: {x:#}");
    }
}

/// `session()` with the hierarchy Sales[Geo] (Country, Region), a matrix on both levels sorted by
/// [Margin] with expanded rows, a filter card on a level at each scope, a drillthrough card.
fn with_levels() -> Session {
    let mut s = session();
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Country", "data_type": "string"}),
    );
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Sales", "name": "Geo", "levels": ["Country", "Region"]}),
    );
    let country = level("Sales", "Geo", "Country");
    let region = level("Sales", "Geo", "Region");
    let r = s.report.as_mut().unwrap();
    let mut matrix = Visual {
        name: "matrix".into(),
        position: SIZE,
        visual_type: Some("pivotTable".into()),
        fields: vec![
            binding("Rows", FieldRef::Other { raw: country.clone() }),
            binding("Rows", FieldRef::Other { raw: region.clone() }),
            binding("Values", measure("Sales", "Total")),
        ],
        filter_config: Some(json!({"filters": [filter("vl", region.clone())]})),
        ..Default::default()
    };
    matrix.visual_extra.insert(
        "query".into(),
        json!({"queryState": {
            "Rows": {"projections": [
                {"field": country, "queryRef": "Sales.Geo.Country", "nativeQueryRef": "Geo Country"},
                {"field": region, "queryRef": "Sales.Geo.Region", "nativeQueryRef": "Geo Region"}]},
            "Values": {"projections": [
                {"field": meas("Sales", "Total"), "queryRef": "Sales.Total", "nativeQueryRef": "Total"}]}},
            "sortDefinition": {"sort": [{"field": meas("Sales", "Margin"), "direction": "Descending"}]}}),
    );
    matrix.visual_extra.insert(
        "expansionStates".into(),
        json!([{"roles": ["Rows"], "levels": [
            {"queryRefs": ["Sales.Geo.Country"], "isCollapsed": true, "identityKeys": [level("Sales", "Geo", "Country")]},
            {"queryRefs": ["Sales.Geo.Region"], "isCollapsed": true}],
            "root": {"children": [{"identityValues": [{"Literal": {"Value": "'France'"}}], "isToggled": true}]}}]),
    );
    r.pages[0].visuals.push(matrix);
    let push = |c: &mut Option<Value>, name: &str| {
        c.as_mut().unwrap()["filters"]
            .as_array_mut()
            .unwrap()
            .push(filter(name, level("Sales", "Geo", "Region")));
    };
    push(&mut r.pages[0].filter_config, "pl");
    push(&mut r.filter_config, "rl");
    s
}

fn set_hierarchy(s: &mut Session, levels: &[(&str, &str)]) {
    let list: Vec<Value> = levels
        .iter()
        .enumerate()
        .map(|(i, (name, column))| json!({"ordinal": i, "name": name, "column": column}))
        .collect();
    let t = s.model.as_mut().unwrap().table_mut("Sales").unwrap();
    t.extra.get_mut("hierarchies").unwrap()[0]["levels"] = json!(list);
}

#[test]
fn a_renamed_hierarchy_level_is_re_bound_everywhere() {
    let mut s = with_levels();
    assert!(analyze(&mut s).is_empty(), "{:#?}", analyze(&mut s));
    set_hierarchy(&mut s, &[("Country", "Country"), ("Regions", "Region")]);
    let f = analyze(&mut s);
    assert!(f.len() >= 4, "{f:#?}");
    let fix = json!({"command": "report.rebind", "params": {
        "from": "'Sales'[Geo].[Region]", "to": "'Sales'[Geo].[Regions]"}});
    for x in &f {
        assert_eq!(x["object"], "'Sales'[Geo].[Region]");
        assert_eq!(x["suggestion"], "'Sales'[Geo].[Regions]");
        assert_eq!(x["fix"], fix);
        assert!(x["fix_changes"].as_str().unwrap().contains("[Regions]"), "{x:#}");
    }
    check_each_fix(&mut s);
    run_fix(&mut s, &f[0]);
    assert!(analyze(&mut s).is_empty());
    let v = s.report.as_ref().unwrap().pages[0].visuals.last().unwrap();
    // the stored queryRef follows, and what names it
    assert_eq!(
        v.visual_extra["query"]["queryState"]["Rows"]["projections"][1]["queryRef"],
        "Sales.Geo.Regions"
    );
    assert_eq!(
        v.visual_extra["expansionStates"][0]["levels"][1]["queryRefs"],
        json!(["Sales.Geo.Regions"])
    );
    for p in [
        json!({"from": "Sales[Geo].[Regions]", "to": "Sales[Geo].[Country]"}),
        json!({"from": "Sales[Geo].[Nothing]", "to": "Sales[Geo].[Country]"}),
        json!({"from": "Sales[Geo].[Region]", "to": "Sales[Country]"}),
        json!({"from": "Sales[Geo].[Region]", "to": "Sales[Geo].[Town]"}),
    ] {
        assert!(s.execute("report.rebind", &p).is_err(), "{p}");
    }
}

#[test]
fn a_removed_hierarchy_level_leaves_each_place_by_its_own_fix() {
    let mut s = with_levels();
    set_hierarchy(&mut s, &[("Region", "Region")]);
    let f = analyze(&mut s);
    // the visual has the only level left already: nothing to re-bind to
    assert!(f.iter().all(|x| x["fix"]["command"] != "report.rebind"), "{f:#?}");
    let property = of_rule(&f, "REPORT_BROKEN_PROPERTY");
    assert_eq!(property.len(), 1, "{f:#?}");
    assert_eq!(property[0]["fix"]["params"]["place"], "property");
    check_each_fix(&mut s);
    assert!(fix_all(&mut s).is_empty());
    let v = s.report.as_ref().unwrap().pages[0].visuals.last().unwrap();
    assert_eq!(v.fields.len(), 2);
    assert!(v.visual_extra.get("expansionStates").is_none());

    // the other level: its filter cards at the three scopes go, the others stay
    let mut s = with_levels();
    set_hierarchy(&mut s, &[("Country", "Country")]);
    let filters = of_rule(&analyze(&mut s), "REPORT_BROKEN_FILTER");
    assert_eq!(filters.len(), 3, "{filters:#?}");
    assert!(
        filters.iter().all(|x| x["fix"]["params"]["place"] == "filter"
            && x["fix_changes"].as_str().unwrap().contains("filter"))
    );
    check_each_fix(&mut s);
    assert!(fix_all(&mut s).is_empty());
    let r = s.report.as_ref().unwrap();
    assert_eq!(r.filter_config.as_ref().unwrap()["filters"][0]["name"], "r1");
    assert_eq!(
        r.pages[0].filter_config.as_ref().unwrap()["filters"][0]["name"],
        "pf"
    );
    assert_valid(&mut s);
}

#[test]
fn a_sort_on_a_removed_measure_goes_back_to_the_default() {
    let mut s = with_levels();
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let f = analyze(&mut s);
    let sort = f.iter().find(|x| x["location"]["kind"] == "sort").unwrap();
    assert_eq!(
        sort["fix"],
        json!({"command": "report.remove_reference", "params": {"field": "'Sales'[Margin]",
               "place": "sort", "page": "p1", "visual": "matrix"}})
    );
    assert_eq!(sort["fix_changes"], "the visual takes its default sort");
    check_each_fix(&mut s);
    assert!(fix_all(&mut s).is_empty());
    assert_valid(&mut s);
}

#[test]
fn what_names_nothing_goes_without_changing_the_report_s_look() {
    let mut s = session();
    let red = json!({"fill": {"solid": {"color": {"expr": {"Literal": {"Value": "'#FF0000'"}}}}}});
    let r = s.report.as_mut().unwrap();
    let chart = &mut r.pages[0].visuals[0];
    chart.visual_extra.insert(
        "query".into(),
        json!({"queryState": {
            "Category": {"projections": [{"field": col("Sales", "Region"), "queryRef": "Sales.Region"}]},
            "Y": {"projections": [{"field": meas("Sales", "Total"), "queryRef": "Sales.Total"}]}}}),
    );
    chart.visual_extra.insert(
        "objects".into(),
        json!({"dataPoint": [{"properties": red.clone(), "selector": {"metadata": "Sales.Gone"}},
                             {"properties": red.clone(), "selector": {"metadata": "Sales.Total"}}],
               "labels": [{"properties": red, "selector": {"metadata": "Sales.Gone"}}]}),
    );
    r.pages[0].extra.insert(
        "visualInteractions".into(),
        json!([{"source": "gone", "target": "card", "type": "NoFilter"},
               {"source": "chart", "target": "gone", "type": "NoFilter"}]),
    );
    let f = analyze(&mut s);
    assert_eq!(of_rule(&f, "REPORT_STALE_SELECTOR").len(), 2, "{f:#?}");
    assert_eq!(of_rule(&f, "REPORT_DANGLING_INTERACTION").len(), 2, "{f:#?}");
    // nothing a reader sees changes, so the findings announce no change
    assert!(f.iter().all(|x| x.get("fix_changes").is_none()), "{f:#?}");
    check_each_fix(&mut s);
    // what still applies is refused
    for p in [
        json!({"place": "selector", "page": "p1", "visual": "chart", "query_ref": "Sales.Total"}),
        json!({"place": "interaction", "page": "p1", "visual": "chart"}),
        json!({"place": "interaction", "page": "p2", "visual": "gone"}),
        json!({"place": "selector", "page": "p1", "visual": "chart"}),
        json!({"place": "sort", "page": "p1", "visual": "chart"}),
    ] {
        assert!(s.execute("report.remove_reference", &p).is_err(), "{p}");
    }
    assert!(fix_all(&mut s).is_empty());
    let page = &s.report.as_ref().unwrap().pages[0];
    assert!(page.extra.get("visualInteractions").is_none());
    let objects = &page.visuals[0].visual_extra["objects"];
    assert_eq!(objects["dataPoint"].as_array().unwrap().len(), 1);
    assert!(objects.get("labels").is_none());
    assert_valid(&mut s);
}

/// A filter's query names its table by an alias its other fields share: a field re-bound to another table gets
/// an alias of its own, and the old one goes once nothing uses it.
#[test]
fn a_reference_through_a_query_alias_is_re_bound_to_another_table() {
    let mut s = session();
    run(&mut s, "table.add", json!({"name": "Towns"}));
    run(
        &mut s,
        "column.add",
        json!({"table": "Towns", "name": "Area", "data_type": "string"}),
    );
    let of = |alias: &str, name: &str| json!({"Column": {"Expression": {"SourceRef": {"Source": alias}}, "Property": name}});
    let is = |left: Value| {
        let value = if left.to_string().contains("Cost") {
            "5D"
        } else {
            "'North'"
        };
        json!({"Condition": {"Comparison": {"ComparisonKind": 0, "Left": left, "Right": {"Literal": {"Value": value}}}}})
    };
    let query = |conditions: Value| json!({"Version": 2, "From": [{"Name": "s", "Entity": "Sales", "Type": 0}], "Where": conditions});
    let shared = query(json!([is(of("s", "Region")), is(of("s", "Cost"))]));
    let alone = query(json!([is(of("s", "Region"))]));
    if let Some(r) = s.report.as_mut() {
        r.filter_config = Some(json!({"filters": [
            {"name": "a", "field": col("Sales", "Region"), "type": "Advanced", "filter": shared},
            {"name": "b", "field": col("Sales", "Region"), "type": "Advanced", "filter": alone},
        ]}));
    }
    run(
        &mut s,
        "report.rebind",
        json!({"from": "Sales[Region]", "to": "Towns[Area]", "replace": true}),
    );
    let filters = &s.report.as_ref().unwrap().filter_config.as_ref().unwrap()["filters"];
    assert_eq!(filters[0]["field"], col("Towns", "Area"));
    let (towns, sales) = (
        json!({"Name": "t", "Entity": "Towns", "Type": 0}),
        json!({"Name": "s", "Entity": "Sales", "Type": 0}),
    );
    assert_eq!(filters[0]["filter"]["From"], json!([sales, towns]));
    assert_eq!(
        filters[0]["filter"]["Where"],
        json!([is(of("t", "Area")), is(of("s", "Cost"))])
    );
    assert_eq!(filters[1]["filter"]["From"][0]["Entity"], "Towns", "{filters:#}");
    assert_eq!(filters[1]["filter"]["From"].as_array().unwrap().len(), 1);
    assert!(
        !s.report
            .as_ref()
            .unwrap()
            .filter_config
            .as_ref()
            .unwrap()
            .to_string()
            .contains("Region")
    );
    assert_valid(&mut s);
}

/// A property that is no list of entries has its fix too: what names the field goes, the rest stays.
#[test]
fn a_property_that_is_no_list_has_its_fix() {
    let mut s = session();
    if let Some(r) = s.report.as_mut() {
        let chart = &mut r.pages[0].visuals[0];
        chart.visual_extra.insert(
            "future".into(),
            json!({"look": {"size": 3, "by": {"expr": meas("Sales", "Margin")}}, "kept": true}),
        );
        chart
            .visual_extra
            .insert("alone".into(), json!({"expr": meas("Sales", "Margin")}));
        r.pages[0]
            .extra
            .insert("objects".into(), json!({"odd": {"by": meas("Sales", "Margin")}}));
    }
    run(&mut s, "measure.remove", json!({"name": "Margin", "force": true}));
    let left = fix_all(&mut s);
    assert!(
        !left.iter().any(|f| f.to_string().contains("Margin")),
        "{left:#?}"
    );
    let chart = &s.report.as_ref().unwrap().pages[0].visuals[0].visual_extra;
    assert_eq!(chart["future"], json!({"look": {"size": 3}, "kept": true}));
    assert!(chart.get("alone").is_none(), "{chart:?}");
}

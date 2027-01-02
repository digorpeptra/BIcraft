//! Tests of the data preview (`visual.data`), on synthetic models with literal tables.

use serde_json::{Value, json};

use super::store::{ColData, Key};
use super::{Ir, Op, Out, eval, ole_to_iso};
use crate::Session;
use bicraft_vertipaq::CellValue;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Product, Amount, Qty) and Product(Product, Category) as M `#table` literals, related
/// many-to-one, with measures of every supported shape and one unsupported.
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
            "measure.add",
            json!({"table": "Sales", "name": "Per Line", "expression": "DIVIDE([Total], [Lines])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Calc", "expression": "VAR t = [Total] RETURN (t - 5) * 2 + MAX(Sales[Qty])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Hard", "expression": "USEROBJECTID()"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ];
    for (id, p) in steps {
        run(&mut s, id, p);
    }
    s
}

fn add_visual(s: &mut Session, visual_type: &str, fields: Value) -> String {
    let r = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": visual_type, "x": 0, "y": 0, "width": 100, "height": 100,
               "fields": fields}),
    );
    r.get("visual")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| panic!("no visual name in {r}"))
}

/// The `data` of a visual in a fresh snapshot.
fn data(s: &Session, visual: &str) -> Value {
    find(&s.snapshot(), visual)
}

/// The `data` of a visual in `snap`.
fn find(snap: &Value, visual: &str) -> Value {
    let pages = snap["report"]["pages"].as_array().cloned().unwrap_or_default();
    for p in pages {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == visual {
                return v["data"].clone();
            }
        }
    }
    panic!("visual {visual} not in the snapshot")
}

fn rows(d: &Value) -> Vec<Value> {
    assert_eq!(d["status"], "ok", "{d}");
    d["rows"].as_array().cloned().unwrap_or_default()
}

#[test]
fn card_with_a_simple_measure() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let d = data(&s, &v);
    assert_eq!(rows(&d), vec![json!([1162.5])]);
    assert_eq!(d["columns"][0]["name"], "Total");
    assert_eq!(d["columns"][0]["kind"], "measure");
    assert_eq!(d["truncated"], false);
}

#[test]
fn group_by_a_column_of_the_same_table() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"},
               {"role": "Values", "field": "[Per Line]"}, {"role": "Values", "field": "Sum(Sales[Qty])"}]),
    );
    let d = data(&s, &v);
    // tables sort by their columns, ascending
    assert_eq!(
        rows(&d),
        vec![
            json!(["Ball", 5, 5, 10]),
            json!(["Bike", 150.5, 75.25, 3]),
            json!(["Car", 1000, 1000, 1]),
            json!(["Kite", 7, 7, 1]),
        ]
    );
    assert_eq!(d["columns"][3]["kind"], "aggregation");
    assert_eq!(d["columns"][0]["data_type"], "string");
}

/// Regression: the same aggregation in two roles of a scatter chart got a second queryRef
/// suffixed `1`, and Power BI Desktop 2.158 failed the visual's query. Both roles now share one
/// queryRef (one selected field), through `visual.add` and `visual.bind`.
#[test]
fn a_field_in_two_roles_shares_one_query_ref() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "scatterChart",
        json!([{"role": "Category", "field": "Product[Category]"},
               {"role": "X", "field": "Sum(Sales[Amount])"},
               {"role": "Y", "field": "Sum(Sales[Qty])"},
               {"role": "Size", "field": "Sum(Sales[Qty])"}]),
    );
    assert_eq!(query_ref(&s, &v, 2), "Sum(Sales.Qty)");
    assert_eq!(query_ref(&s, &v, 3), "Sum(Sales.Qty)");
    run(
        &mut s,
        "visual.bind",
        json!({"page": "Main", "visual": v, "role": "Tooltips", "field": "Sum(Sales[Amount])"}),
    );
    assert_eq!(query_ref(&s, &v, 4), "Sum(Sales.Amount)");
    assert_eq!(data(&s, &v)["status"], "ok");
}

#[test]
fn group_through_a_many_to_one_relationship() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
    );
    // without a sortDefinition, by category (as Desktop); the unmatched "Kite" row is the blank
    // group, first
    assert_eq!(
        rows(&data(&s, &v)),
        vec![json!([null, 7]), json!(["Toys", 5]), json!(["Wheels", 1150.5])]
    );
}

#[test]
fn measures_with_vars_and_arithmetic() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Calc]"}]));
    // (1162.5 - 5) * 2 + 10
    assert_eq!(rows(&data(&s, &v)), vec![json!([2325])]);
}

#[test]
fn column_only_visuals_list_distinct_values() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "slicer",
        json!([{"role": "Values", "field": "Product[Category]"}]),
    );
    // Kite, sold, has no product row: a slicer offers it as its blank item
    assert_eq!(
        rows(&data(&s, &v)),
        vec![json!([null]), json!(["Toys"]), json!(["Wheels"])]
    );
}

#[test]
fn unsupported_measures_and_missing_data() {
    let mut s = shop();
    let hard = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Hard]"}]));
    let d = data(&s, &hard);
    assert_eq!(d["status"], "unsupported", "{d}");
    assert!(d["reason"].as_str().unwrap().contains("USEROBJECTID"), "{d}");

    // a table without a partition has no data
    run(&mut s, "table.add", json!({"name": "Empty"}));
    run(
        &mut s,
        "column.add",
        json!({"table": "Empty", "name": "X", "data_type": "string"}),
    );
    let v = add_visual(&mut s, "slicer", json!([{"role": "Values", "field": "Empty[X]"}]));
    let d = data(&s, &v);
    assert_eq!(d["status"], "unavailable", "{d}");

    // visuals without fields carry no data
    let t = add_visual(&mut s, "textbox", json!([]));
    assert_eq!(data(&s, &t), Value::Null);
}

#[test]
fn results_are_cached_and_follow_model_edits() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    assert_eq!(rows(&data(&s, &v)), vec![json!([1162.5])]);
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Qty])"}),
    );
    assert_eq!(rows(&data(&s, &v)), vec![json!([15])]);
    // a second snapshot at the same revision is served from the cache
    let a = s.snapshot();
    let b = s.snapshot();
    assert_eq!(a, b);
}

#[test]
fn rows_are_capped() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Amount]"}]),
    );
    let limits = crate::SnapshotLimits {
        data_rows_per_visual: 2,
        ..crate::SnapshotLimits::default()
    };
    let d = &find(&s.snapshot_with(&limits), &v);
    assert_eq!(d["rows"].as_array().unwrap().len(), 2);
    assert_eq!(d["truncated"], true);
    assert_eq!(d["total_rows"], 5);
}

#[test]
fn zero_budget_computes_nothing_new() {
    let mut s = shop();
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let limits = crate::SnapshotLimits {
        data_budget_ms: 0,
        ..crate::SnapshotLimits::default()
    };
    assert_eq!(find(&s.snapshot_with(&limits), &v), Value::Null);
    // once computed, the cached result is served whatever the budget
    assert_eq!(rows(&data(&s, &v)), vec![json!([1162.5])]);
    assert_eq!(find(&s.snapshot_with(&limits), &v)["status"], "ok");
}

#[test]
fn blank_arithmetic_follows_dax() {
    let eval = |ir: &Ir, leaves: &[Out], kinds: &[super::currency::Kind]| eval(ir, leaves, kinds).unwrap();
    let leaf = |i| Box::new(Ir::Leaf(i));
    let v = [Out::Blank, Out::Num(4.0)];
    assert_eq!(eval(&Ir::Bin(Op::Add, leaf(0), leaf(1)), &v, &[]), Out::Num(4.0));
    assert_eq!(eval(&Ir::Bin(Op::Add, leaf(0), leaf(0)), &v, &[]), Out::Blank);
    assert_eq!(eval(&Ir::Bin(Op::Mul, leaf(0), leaf(1)), &v, &[]), Out::Blank);
    assert_eq!(eval(&Ir::Bin(Op::Div, leaf(0), leaf(1)), &v, &[]), Out::Blank);
    assert_eq!(eval(&Ir::Divide(leaf(1), leaf(0), None), &v, &[]), Out::Blank);
    assert_eq!(
        eval(
            &Ir::Divide(leaf(1), Box::new(Ir::Const(0.0)), Some(Box::new(Ir::Const(-1.0)))),
            &v,
            &[]
        ),
        Out::Num(-1.0)
    );
    assert_eq!(eval(&Ir::Neg(leaf(1)), &v, &[]), Out::Num(-4.0));
}

#[test]
fn currency_kinds_round_fast_path_results() {
    use super::currency::Kind;
    let eval = |ir: &Ir, leaves: &[Out], kinds: &[super::currency::Kind]| eval(ir, leaves, kinds).unwrap();
    let leaf = |i| Box::new(Ir::Leaf(i));
    // SUM of a Currency column (37.5005) and a row count (4)
    let v = [Out::Num(37.5005), Out::Num(4.0), Out::Blank];
    let k = [Kind::Currency, Kind::Int, Kind::Currency];
    assert_eq!(
        eval(&Ir::Divide(leaf(0), leaf(1), None), &v, &k),
        Out::Num(9.3751)
    );
    assert_eq!(
        eval(&Ir::Bin(Op::Div, leaf(0), leaf(1)), &v, &k),
        Out::Num(9.3751)
    );
    assert_eq!(
        eval(&Ir::Bin(Op::Mul, leaf(0), Box::new(Ir::Const(1.1111))), &v, &k),
        Out::Num(41.6668)
    );
    // Currency + double stays a double; Currency / Currency too
    assert_eq!(
        eval(&Ir::Bin(Op::Add, leaf(0), Box::new(Ir::Const(0.00001))), &v, &k),
        Out::Num(37.5005 + 0.00001)
    );
    assert_eq!(eval(&Ir::Bin(Op::Div, leaf(0), leaf(0)), &v, &k), Out::Num(1.0));
    // BLANK + Currency is Currency; without kinds nothing is rounded
    assert_eq!(
        eval(&Ir::Bin(Op::Add, leaf(2), leaf(0)), &v, &k),
        Out::Num(37.5005)
    );
    assert_eq!(
        eval(&Ir::Divide(leaf(0), leaf(1), None), &v, &[]),
        Out::Num(37.5005 / 4.0)
    );
    // nested: (SUM / 3) * 2 rounds at each Currency step, like the engine
    let third = Ir::Bin(Op::Div, leaf(0), Box::new(Ir::Const(3.0)));
    assert_eq!(
        eval(
            &Ir::Bin(Op::Mul, Box::new(third), Box::new(Ir::Const(2.0))),
            &v,
            &k
        ),
        Out::Num(25.0004)
    );
}

#[test]
fn dates_and_codes() {
    assert_eq!(ole_to_iso(45_658.0).as_deref(), Some("2025-01-01"));
    assert_eq!(ole_to_iso(45_658.5).as_deref(), Some("2025-01-01T12:00:00"));
    assert_eq!(ole_to_iso(f64::NAN), None);
    let c = ColData::from_values(vec![
        CellValue::Text("a".into()),
        CellValue::Null,
        CellValue::Text("A".into()),
        CellValue::Text("b".into()),
    ])
    .unwrap();
    // text keys are case-insensitive, blank is code 0
    assert_eq!(c.codes.plain(), &[1, 0, 1, 2]);
    assert_eq!(Key::of(&CellValue::Int(2)), Key::of(&CellValue::Real(2.0)));
    assert_eq!(Key::of(&CellValue::Null), None);
}

/// Regression: a top N filter on a column of the table a visual groups, beside a condition on
/// that table, was dropped by the fast path (every row shown, while the total row, from the
/// general evaluator, was the top N's): scoring the top N memoized the table's visible rows in the
/// filter context before the top N joined it.
#[test]
fn a_top_n_filter_beside_a_condition_keeps_its_rows() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    for f in [
        json!({"page": "Main", "visual": v, "field": "Sales[Qty]", "op": ">=", "value": 1}),
        json!({"page": "Main", "visual": v, "field": "Sales[Product]", "top": 2, "by": "[Total]"}),
    ] {
        run(&mut s, "visual.filter", f);
    }
    let d = data(&s, &v);
    assert_eq!(
        rows(&d),
        vec![json!(["Bike", 150.5]), json!(["Car", 1000])],
        "{d}"
    );
}

/// A top N filter over more values than are evaluated one by one (20,000): it was left out, with a
/// note, and every row shown. By a measure of several aggregations, by an aggregation, the lowest
/// too, ties at the last place kept.
#[test]
fn a_top_n_filter_ranks_more_values_than_are_evaluated_one_by_one() {
    let mut s = shop();
    let many = "SELECTCOLUMNS(GENERATESERIES(1, 30000), \"Key\", [Value], \"Amount\", INT(ABS([Value] - 20000) / 2))";
    run(&mut s, "table.import", json!({"name": "Many", "dax": many}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Many", "name": "Ratio", "expression": "DIVIDE(SUM(Many[Amount]), COUNTROWS(Many))"}),
    );
    let by = |s: &mut Session, filter: Value| {
        let v = add_visual(s, "tableEx", json!([{"role": "Values", "field": "Many[Key]"}]));
        let mut p = json!({"page": "Main", "visual": v, "field": "Many[Key]"});
        p.as_object_mut()
            .unwrap()
            .extend(filter.as_object().unwrap().clone());
        run(s, "visual.filter", p);
        let d = data(s, &v);
        assert!(d["filters_ignored_reason"].is_null(), "{d}");
        rows(&d)
            .iter()
            .map(|r| r[0].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    // amounts 9999 at 1 and 2, then 9998 at 3 and 4: the third place is tied
    for measure in ["[Ratio]", "Sum(Many[Amount])"] {
        assert_eq!(by(&mut s, json!({"top": 3, "by": measure})), [1, 2, 3, 4]);
    }
    // 0 at 19999, 20000 and 20001
    assert_eq!(
        by(&mut s, json!({"top": 2, "by": "[Ratio]", "direction": "bottom"})),
        [19_999, 20_000, 20_001]
    );
}

#[test]
fn ties_of_the_sort_follow_the_next_columns() {
    let mut s = shop();
    let log = r#"#table({"Day", "Name"}, {{1, "BRAVOX"}, {2, "x"}, {1, "ALPHA"}, {1, "Bravo"}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Log", "partition": {"source_type": "m", "expression": log}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Log", "name": "Day", "data_type": "int64"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Log", "name": "Name", "data_type": "string"}),
    );
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Log[Day]"}, {"role": "Values", "field": "Log[Name]"}]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "Log[Day]", "direction": "desc"}),
    );
    // rows of one day: by the next column, A to Z, case-insensitive (Desktop 2.158)
    assert_eq!(
        rows(&data(&s, &v)),
        vec![
            json!([2, "x"]),
            json!([1, "ALPHA"]),
            json!([1, "Bravo"]),
            json!([1, "BRAVOX"]),
        ]
    );
}

/// Sets the `active` flag of each projection of `role` (a drill hierarchy on a chart axis).
fn set_active(s: &mut Session, visual: &str, role: &str, flags: &[Option<bool>]) {
    if let Some(r) = s.report.as_mut() {
        for v in r.pages.iter_mut().flat_map(|p| p.visuals.iter_mut()) {
            if v.name != visual {
                continue;
            }
            // a visual added by a command holds its query only once saved
            if let Some(q) = bicraft_report::query::regenerate(v.visual_extra.get("query"), &v.fields) {
                v.visual_extra.insert("query".into(), q);
            }
            let ps = v
                .visual_extra
                .get_mut("query")
                .and_then(|q| q.get_mut("queryState"))
                .and_then(|q| q.get_mut(role))
                .and_then(|r| r.get_mut("projections"))
                .and_then(Value::as_array_mut)
                .unwrap();
            for (p, f) in ps.iter_mut().zip(flags) {
                if let (Some(o), Some(f)) = (p.as_object_mut(), f) {
                    o.insert("active".into(), json!(f));
                }
            }
        }
    }
    s.revision += 1;
}

fn visual_of(s: &Session, visual: &str) -> Value {
    let snap = s.snapshot();
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == visual {
                return v;
            }
        }
    }
    panic!("visual {visual} not in the snapshot")
}

#[test]
fn hierarchical_axis_is_queried_and_titled_at_its_drill_level() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredBarChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Category", "field": "Product[Product]"},
               {"role": "Y", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "[Total]", "direction": "desc"}),
    );
    // no drill state: the top level only, sorted by its own totals
    set_active(&mut s, &v, "Category", &[Some(true), Some(false)]);
    let o = visual_of(&s, &v);
    assert_eq!(
        rows(&o["data"]),
        vec![json!(["Wheels", 1150.5]), json!([null, 7]), json!(["Toys", 5])]
    );
    assert_eq!(o["auto_title"], "Total by Category");
    assert_eq!(o["fields"].as_array().map(Vec::len), Some(3));

    // drilled down: the second level
    set_active(&mut s, &v, "Category", &[Some(false), Some(true)]);
    let o = visual_of(&s, &v);
    assert_eq!(rows(&o["data"]).first(), Some(&json!(["Car", 1000])));
    assert_eq!(o["auto_title"], "Total by Product");

    // expanded to all levels, or no flags (a visual written by a tool): every field
    set_active(&mut s, &v, "Category", &[Some(true), Some(true)]);
    assert_eq!(visual_of(&s, &v)["auto_title"], "Total by Category and Product");
}

#[test]
fn tables_ignore_active_flags() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": "Product[Product]"}]),
    );
    set_active(&mut s, &v, "Values", &[Some(true), Some(false)]);
    assert_eq!(
        rows(&data(&s, &v))
            .first()
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
}

/// The `queryRef` of the `i`-th projection of `visual` (in field order).
fn query_ref(s: &Session, visual: &str, i: usize) -> String {
    let r = s.report.as_ref().unwrap();
    let mut v = r.pages.iter().find_map(|p| p.visual(visual)).unwrap().clone();
    let q = bicraft_report::query::effective(&v).unwrap();
    v.visual_extra.insert("query".into(), q);
    crate::visual_series::projections(&v)[i].1.clone()
}

/// Sets the visual's `objects` (its query written out, as a saved visual has it).
fn set_objects(s: &mut Session, visual: &str, objects: Value) {
    let r = s.report.as_mut().unwrap();
    let v = r
        .pages
        .iter_mut()
        .flat_map(|p| p.visuals.iter_mut())
        .find(|v| v.name == visual)
        .unwrap();
    let q = bicraft_report::query::effective(v).unwrap();
    v.visual_extra.insert("query".into(), q);
    v.visual_extra.insert("objects".into(), objects);
}

/// Desktop 2.158 names a matrix color scale's input by `SelectRef` (the value's queryRef): the
/// scale is applied to the cells.
#[test]
fn color_scales_named_by_select_ref_are_applied() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let r = query_ref(&s, &v, 1);
    let color = |c: &str| json!({"color": {"Literal": {"Value": format!("'{c}'")}}});
    set_objects(
        &mut s,
        &v,
        json!({"values": [{"properties": {"backColor": {"solid": {"color": {"expr": {"FillRule": {
            "Input": {"SelectRef": {"ExpressionName": r}},
            "FillRule": {"linearGradient2": {"min": color("#000000"), "max": color("#FFFFFF"),
                "nullColoringStrategy": {"strategy": {"Literal": {"Value": "'noColor'"}}}}}}}}}}},
            "selector": {"data": [{"dataViewWildcard": {"matchingOption": 1}}], "metadata": r}}]}),
    );
    let d = data(&s, &v);
    // rows: Ball 5, Bike 150.5, Car 1000, Kite 7
    let styles = d["cell_styles"].as_array().cloned().unwrap_or_default();
    let at = |row: u64| {
        styles
            .iter()
            .find(|x| x["r"] == row && x["c"] == 1)
            .map(|x| x["bg"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(at(0), "#000000", "{d}");
    assert_eq!(at(2), "#FFFFFF", "{d}");
    // the visual keeps Desktop's form
    let r = s.report.as_ref().unwrap();
    let props = crate::visual_props::extract_props(r.pages.iter().find_map(|p| p.visual(&v)).unwrap());
    assert!(props.get("conditional").is_none(), "{props}");
}

/// A new card's figure, label, fill, border and bar take a colour by rule, for all its cards: written in
/// the entry of their state, read back, and evaluated at the total.
#[test]
fn a_new_cards_elements_take_a_conditional_colour() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "cardVisual",
        json!([{"role": "Data", "field": "[Total]"}]),
    );
    let rule =
        json!({"rules": {"field": "[Total]", "cases": [{"op": ">", "value": 1000, "color": "#00AA00"}]}});
    let names = ["value", "label", "fill", "outline", "bar"].map(|n| format!("card_{n}_color"));
    let list: Vec<Value> = names.iter().map(|n| json!({"target": n, "rule": rule})).collect();
    let p = json!({"page": "Main", "visual": v, "conditional": list});
    run(&mut s, "visual.conditional", p);
    let r = s.report.as_ref().unwrap();
    let card = r.pages.iter().find_map(|p| p.visual(&v)).unwrap();
    assert_eq!(
        card.visual_extra["objects"]["value"][0]["selector"],
        json!({"id": "default"})
    );
    let props = crate::visual_props::extract_props(card);
    assert_eq!(props["conditional"].as_array().map(Vec::len), Some(5), "{props}");
    let d = data(&s, &v);
    for n in &names {
        assert_eq!(d["visual_styles"][n], "#00AA00", "{d}");
    }
    let p = json!({"page": "Main", "visual": v, "conditional": [{"target": names[0], "rule": null}]});
    run(&mut s, "visual.conditional", p);
    assert!(data(&s, &v)["visual_styles"][&names[0]].is_null());
}

/// The whole-visual conditional formats (title text and colour, background, border) are
/// evaluated once in the visual's filter context (`data.visual_styles`); a chart's data label
/// colour by rule is evaluated per point (`cell_styles` `label`).
#[test]
fn container_and_label_conditional_formats_are_evaluated() {
    let mut s = shop();
    for (name, e) in [("Caption", r#""Top products""#), ("Hue", r##""#123456""##)] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "conditional": [
            {"target": "title_text", "rule": {"field_value": {"field": "[Caption]"}}},
            {"target": "title_color", "rule": {"rules": {"field": "[Total]",
                "cases": [{"op": ">", "value": 1000, "color": "#00AA00"}], "else": "#AA0000"}}},
            {"target": "visual_background", "rule": {"field_value": {"field": "[Hue]"}}},
            {"target": "border_color", "rule": {"gradient": {"field": "[Total]",
                "min": {"color": "#000000", "value": 0}, "max": {"color": "#FFFFFF", "value": 2000}}}},
            {"target": "label_color", "rule": {"rules": {"field": "[Total]",
                "cases": [{"op": ">=", "value": 100, "color": "#FF0000"}], "else": "#0000FF"}}}]}),
    );
    let d = data(&s, &v);
    // the total over every product: 1162.5
    assert_eq!(
        d["visual_styles"],
        json!({"title_text": "Top products", "title_color": "#00AA00",
               "visual_background": "#123456", "border_color": "#949494"}),
        "{d}"
    );
    let labels: Vec<(u64, Value)> = d["cell_styles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|x| x.get("label").is_some())
        .map(|x| (x["r"].as_u64().unwrap(), x["label"].clone()))
        .collect();
    let rows = rows(&d);
    assert_eq!(labels.len(), rows.len(), "{d}");
    for (r, c) in labels {
        let total = rows[r as usize][1].as_f64().unwrap();
        assert_eq!(c, if total >= 100.0 { "#FF0000" } else { "#0000FF" }, "{d}");
    }
}

/// `format.table`: the grid's row padding and font sizes (theme or visual), the visual's
/// column widths and sort.
#[test]
fn table_layout_reaches_the_snapshot() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "[Total]", "direction": "desc"}),
    );
    let r = query_ref(&s, &v, 0);
    set_objects(
        &mut s,
        &v,
        json!({"columnWidth": [{"properties": {"value": {"expr": {"Literal": {"Value": "96D"}}}}, "selector": {"metadata": r}}],
               "grid": [{"properties": {"rowPadding": {"expr": {"Literal": {"Value": "3D"}}}}}],
               "values": [{"properties": {"fontSize": {"expr": {"Literal": {"Value": "11D"}}}}}]}),
    );
    let snap = s.snapshot();
    let vis = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|x| x["name"] == v)
        .unwrap();
    let t = &vis["format"]["table"];
    assert_eq!(t["row_padding"], 3, "{t}");
    assert_eq!(t["font_size"], 11, "{t}");
    assert_eq!(t["column_widths"], json!([{"column": 0, "width": 96.0}]), "{t}");
    assert_eq!(t["sort"], json!([{"column": 1, "descending": true}]), "{t}");
}

/// A column's `columnFormatting.alignment` (selector `metadata`) reaches the snapshot's column
/// styles.
#[test]
fn column_alignment_reaches_the_snapshot() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let r = query_ref(&s, &v, 1);
    set_objects(
        &mut s,
        &v,
        json!({"columnFormatting": [{"properties": {"alignment": {"expr": {"Literal": {"Value": "'Left'"}}}}, "selector": {"metadata": r}}]}),
    );
    let snap = s.snapshot();
    let vis = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|x| x["name"] == v)
        .unwrap();
    let st = &vis["format"]["column_styles"];
    assert_eq!(st, &json!([{"column": 1, "align": "left"}]), "{st}");
}

/// G54: a gradient's Percent stops sit at that percent of the points' range: a point at or
/// below the lowest stop takes its colour, at or above the highest the highest's, between them a
/// mix, so the producer's colours follow each point's place in the range.
#[test]
fn gradient_percent_stops_are_evaluated() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "target": "data_color", "rule": {"gradient": {
            "field": "[Total]",
            "min": {"color": "#FF0000", "value": 10, "percent": true},
            "max": {"color": "#0000FF", "value": 90, "percent": true}}}}),
    );
    let d = data(&s, &v);
    let rows = rows(&d);
    let totals: Vec<f64> = rows.iter().filter_map(|r| r[1].as_f64()).collect();
    let lo = totals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = totals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert!(hi > lo, "{d}");
    let fills: Vec<(f64, String)> = d["cell_styles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|x| {
            let r = usize::try_from(x["r"].as_u64()?).ok()?;
            Some((rows.get(r)?[1].as_f64()?, x["fill"].as_str()?.to_string()))
        })
        .collect();
    assert_eq!(fills.len(), rows.len(), "{d}");
    for (x, c) in fills {
        let p = (x - lo) / (hi - lo) * 100.0;
        if p <= 10.0 {
            assert_eq!(c, "#FF0000", "{x} at {p} %: {d}");
        } else if p >= 90.0 {
            assert_eq!(c, "#0000FF", "{x} at {p} %: {d}");
        } else {
            assert!(c != "#FF0000" && c != "#0000FF", "{x} at {p} %: {c}");
        }
    }
}

/// G146: a chart whose data colours follow a gradient carries the range and colours of its
/// legend (`data.gradient_legend`): the rule field's lowest and highest value and the gradient's
/// colours at those ends, for the legend Desktop 2.161.732.0 drew under such a chart.
#[test]
fn a_gradient_data_colour_gives_its_legend_range() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    assert!(data(&s, &v).get("gradient_legend").is_none());
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "target": "data_color", "rule": {"gradient": {
            "field": "[Total]", "min": "#DEEFFF", "max": "#0B5394"}}}),
    );
    let d = data(&s, &v);
    let totals: Vec<f64> = rows(&d).iter().filter_map(|r| r[1].as_f64()).collect();
    let g = &d["gradient_legend"];
    let lo = totals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = totals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    assert_eq!(g["min"].as_f64(), Some(lo), "{d}");
    assert_eq!(g["max"].as_f64(), Some(hi), "{d}");
    let colors = g["colors"].as_array().unwrap();
    assert_eq!(colors.first(), Some(&json!("#DEEFFF")), "{g}");
    assert_eq!(colors.last(), Some(&json!("#0B5394")), "{g}");
}

/// G54: the axes', legend's, gauge's and KPI's whole-visual colours are evaluated once
/// (`data.visual_styles`), and Percent rule bounds are read over the points' range.
#[test]
fn whole_visual_colours_and_percent_rules_are_evaluated() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Hue", "expression": r##""#123456""##}),
    );
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "conditional": [
            {"target": "category_axis_color", "rule": {"rules": {"field": "[Total]",
                "cases": [{"op": ">", "value": 1000, "color": "#00AA00"}], "else": "#AA0000"}}},
            {"target": "value_title_color", "rule": {"field_value": {"field": "[Hue]"}}},
            {"target": "legend_color", "rule": {"field_value": {"field": "[Hue]"}}},
            {"target": "data_color", "rule": {"rules": {"field": "[Total]",
                "cases": [{"op": ">=", "value": 50, "percent": true, "color": "#FF0000"}],
                "else": "#0000FF"}}}]}),
    );
    let d = data(&s, &v);
    // the total over every product: 1162.5
    assert_eq!(
        d["visual_styles"],
        json!({"category_axis_color": "#00AA00", "value_title_color": "#123456",
               "legend_color": "#123456"}),
        "{d}"
    );
    // 50 % of the range 5..1000 is 502.5: only the car's 1000 meets it
    let rows = rows(&d);
    let fills: Vec<(u64, Value)> = d["cell_styles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|x| x.get("fill").is_some())
        .map(|x| (x["r"].as_u64().unwrap(), x["fill"].clone()))
        .collect();
    assert_eq!(fills.len(), rows.len(), "{d}");
    for (r, c) in fills {
        let total = rows[r as usize][1].as_f64().unwrap();
        assert_eq!(c, if total >= 502.5 { "#FF0000" } else { "#0000FF" }, "{d}");
    }
    let k = add_visual(
        &mut s,
        "kpi",
        json!([{"role": "Indicator", "field": "[Total]"}, {"role": "TrendLine", "field": "Sales[Product]"}]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": k, "conditional": [
            {"target": "good_color", "rule": {"field_value": {"field": "[Hue]"}}},
            {"target": "goal_color", "rule": {"rules": {"field": "[Total]",
                "cases": [{"op": "<", "value": 0, "color": "#00AA00"}], "else": "#AA0000"}}}]}),
    );
    assert_eq!(
        data(&s, &k)["visual_styles"],
        json!({"good_color": "#123456", "goal_color": "#AA0000"})
    );
}

/// R22: a grouping column with a model sort-by column carries its values' sort keys, so the
/// renderer orders legend series and matrix column groups by them.
#[test]
fn sort_by_keys_reach_the_snapshot() {
    let mut s = shop();
    run(
        &mut s,
        "column.set",
        json!({"table": "Product", "name": "Product", "sort_by_column": "Category"}),
    );
    let v = add_visual(
        &mut s,
        "stackedColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Series", "field": "Product[Product]"},
               {"role": "Y", "field": "[Total]"}]),
    );
    let d = data(&s, &v);
    let keys = d["columns"][1]["sort_keys"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(keys.contains(&json!(["Ball", "Toys"])), "{d}");
    assert!(keys.contains(&json!(["Car", "Wheels"])), "{d}");
    // a column without a sort-by column has none
    assert!(d["columns"][0].get("sort_keys").is_none(), "{d}");
}

/// R48: a one-series chart's data colours (written without a series, as Desktop writes them)
/// colour the measure's bars also when the axis is a number column (a continuous axis): the
/// first numeric column is then the axis, not the measure.
#[test]
fn one_series_data_colours_colour_the_measure_on_a_numeric_axis() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Qty]"}, {"role": "Y", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "target": "data_color", "rule": {"rules": {"field": "[Total]",
            "cases": [{"op": ">", "value": 100, "color": "#FF0000"}], "else": "#0000FF"}}}),
    );
    let d = data(&s, &v);
    let rows = rows(&d);
    let fills: Vec<(u64, u64)> = d["cell_styles"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|x| x.get("fill").is_some())
        .map(|x| (x["r"].as_u64().unwrap_or(99), x["c"].as_u64().unwrap_or(99)))
        .collect();
    assert_eq!(fills.len(), rows.len(), "{d}");
    assert!(
        fills.iter().all(|(_, c)| *c == 1),
        "the fills are on the axis column: {d}"
    );
}

/// What is evaluated for one reader answers those of every language, but where a value reads the
/// language: then each has their own, the last shown of a paused report too.
#[test]
fn readers_of_every_language_share_the_answers_that_do_not_read_it() {
    use crate::{UiLanguage, reader_language};
    let clock = |s: &Session, tag: &str| {
        let _reader = reader_language(Some(UiLanguage::parse(tag).unwrap()));
        let limits = super::rls::unlimited(s);
        super::clock_key(
            s,
            &super::PreviewLimits {
                now: 45_000.5,
                ..limits
            },
        )
    };
    let mut s = shop();
    let plain = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    assert_eq!(clock(&s, "fr-FR"), clock(&s, "ja-JP"));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Hello",
               "expression": "SWITCH(LEFT(USERCULTURE(), 2), \"fr\", \"Bonjour\", \"Hello\")"}),
    );
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Hello]"}]));
    assert_ne!(clock(&s, "fr-FR"), clock(&s, "ja-JP"));
    let shown = |s: &Session, tag: &str, v: &str| {
        let _reader = reader_language(Some(UiLanguage::parse(tag).unwrap()));
        assert_eq!(s.snapshot()["ui"]["language"], tag);
        data(s, v)
    };
    for (tag, word) in [("fr-FR", "Bonjour"), ("ja-JP", "Hello"), ("fr-FR", "Bonjour")] {
        assert_eq!(rows(&shown(&s, tag, &v)), vec![json!([word])], "{tag}");
        assert_eq!(rows(&shown(&s, tag, &plain)), vec![json!([1162.5])], "{tag}");
    }
    // the session's language is its own again, and a render's goes before the reader's
    assert_eq!(s.snapshot()["ui"]["language"], "en-US");
    {
        let _reader = reader_language(Some(UiLanguage::parse("fr-FR").unwrap()));
        let _render = crate::call_scope::view(Some(UiLanguage::parse("de-DE").unwrap()), None, None);
        assert_eq!(s.snapshot()["ui"]["language"], "de-DE");
    }
    // paused, on another state: what one reader was shown is not given to one of another language
    assert_eq!(rows(&shown(&s, "fr-FR", &v)), vec![json!(["Bonjour"])]);
    run(&mut s, "report.pause_visuals", json!({}));
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Hello",
               "expression": "SWITCH(LEFT(USERCULTURE(), 2), \"fr\", \"Salut\", \"Hi\")"}),
    );
    let late = shown(&s, "ja-JP", &v).to_string();
    assert!(!late.contains("Bonjour") && !late.contains("Salut"), "{late}");
}

/// `USERCULTURE()` is the language the reader chose, in a visual whose answer is kept too; what is
/// computed for every reader, a role's rows or a calculated table, has none (G442).
#[test]
fn the_culture_of_the_reader_follows_the_language_chosen() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Hello",
               "expression": "SWITCH(LEFT(USERCULTURE(), 2), \"fr\", \"Bonjour\", \"Hello\")"}),
    );
    let v = add_visual(&mut s, "card", json!([{"role": "Values", "field": "[Hello]"}]));
    for (tag, word) in [
        ("en-US", "Hello"),
        ("fr-CA", "Bonjour"),
        ("de-DE", "Hello"),
        ("fr-CA", "Bonjour"),
    ] {
        run(&mut s, "view.set_language", json!({"ui_language": tag}));
        assert_eq!(rows(&data(&s, &v)), vec![json!([word])], "{tag}");
        let r = run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"c\", USERCULTURE())"}),
        );
        assert_eq!(r["results"][0]["rows"][0]["[c]"], tag);
    }
    // a call of its own language, whose answer is not the session's
    {
        let _fr = crate::call_scope::view(Some(crate::UiLanguage::parse("en-GB").unwrap()), None, None);
        assert_eq!(rows(&data(&s, &v)), vec![json!(["Hello"])]);
    }
    assert_eq!(rows(&data(&s, &v)), vec![json!(["Bonjour"])]);
    // the language of the translations shown is the reader's first
    {
        let _de = crate::call_scope::view(None, Some(Some("de-DE".into())), None);
        assert_eq!(rows(&data(&s, &v)), vec![json!(["Hello"])]);
    }
    // a language without a country is not a locale
    run(&mut s, "view.set_language", json!({"ui_language": "fr"}));
    let d = data(&s, &v);
    assert_eq!(d["status"], "unsupported", "{d}");
    assert!(d["reason"].as_str().unwrap().contains("fr-FR"), "{d}");
    run(&mut s, "view.set_language", json!({"ui_language": "fr-FR"}));

    run(
        &mut s,
        "table.add",
        json!({"name": "Words", "partition": {"source_type": "calculated", "expression": "{USERCULTURE()}"}}),
    );
    let e = s
        .execute("dax.evaluate", &json!({"query": "EVALUATE Words"}))
        .unwrap_err();
    assert!(e.contains("calculated table"), "{e}");
    run(&mut s, "role.add", json!({"name": "French"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "French", "table": "Sales", "filter_expression": "LEFT(USERCULTURE(), 2) = \"fr\""}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["French"]}),
    );
    let e = s
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Sales))"}),
        )
        .unwrap_err();
    assert!(e.contains("row filter"), "{e}");
}

/// What a table is when a call leaves it out, or takes away its filters: a calculated column's own, and
/// with the blank row of a sale without a product where the filters kept leave it (Power BI Desktop 2.161.851.0).
#[test]
fn a_table_left_out_is_the_columns_own_and_one_without_its_filters_has_the_blank_row() {
    let mut s = shop();
    run(
        &mut s,
        "column.add",
        json!({"table": "Product", "name": "Of", "expression": "COUNTROWS()"}),
    );
    let mut ask = |x: &str| {
        s.execute(
            "dax.evaluate",
            &json!({"query": format!("EVALUATE ROW(\"v\", {x})")}),
        )
        .map(|r| r["results"][0]["rows"][0]["[v]"].clone())
    };
    let n = ask("COUNTROWS(Product)").unwrap();
    assert_eq!(ask("MAX(Product[Of])").unwrap(), n);
    assert!(ask("COUNTROWS()").unwrap_err().contains("without a table"));
    // the blank row is left where there is no filter, and not by one on the column kept
    let kept = "COUNTROWS(ALLEXCEPT(Product, Product[Category]))";
    assert_eq!(ask(kept).unwrap(), ask("COUNTROWS(ALL(Product))").unwrap());
    assert_eq!(
        ask(&format!("CALCULATE({kept}, Product[Category] = \"Toys\")")).unwrap(),
        ask("CALCULATE(COUNTROWS(Product), Product[Category] = \"Toys\")").unwrap()
    );
}

/// A chart whose axis has several levels and no `active` flag shows the first one, as Desktop does
/// (docs/formats/pbir.md, "A chart without `active` flags"): it drew every level.
#[test]
fn an_axis_of_several_levels_without_flags_shows_the_first() {
    let mut s = shop();
    let v = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Category", "field": "Product[Product]"},
               {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Lines]"}]),
    );
    // both measures, of the first level alone
    assert_eq!(
        rows(&data(&s, &v)),
        vec![
            json!([null, 7, 1]),
            json!(["Toys", 5, 1]),
            json!(["Wheels", 1150.5, 3])
        ]
    );
    let report = s.report.as_ref().unwrap();
    let visual = report.pages.iter().flat_map(|p| &p.visuals).next().unwrap();
    let hier = crate::interact::drill::hierarchy(s.model.as_ref(), visual, None).unwrap();
    let d = crate::interact::drill::stored(visual, &hier);
    assert_eq!((d.top, d.bottom), (0, 0), "the drill buttons go by it too");
}

/// A slicer over several tables of one chain, and one sorted downwards of which the first rows alone
/// are read, offer the blank item of the rows no product matches, as any slicer does.
#[test]
fn every_slicer_offers_the_blank_item() {
    let mut s = shop();
    let region = r##"#table({"Category", "Region"}, {{"Wheels", "North"}, {"Toys", "South"}})"##;
    for (id, p) in [
        (
            "table.add",
            json!({"name": "Area", "partition": {"source_type": "m", "expression": region}}),
        ),
        (
            "column.add",
            json!({"table": "Area", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Area", "name": "Region", "data_type": "string"}),
        ),
        (
            "relationship.add",
            json!({"from": "Product[Category]", "to": "Area[Category]"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let two = add_visual(
        &mut s,
        "slicer",
        json!([{"role": "Values", "field": "Area[Region]"}, {"role": "Values", "field": "Product[Product]"}]),
    );
    assert_eq!(
        rows(&data(&s, &two)),
        vec![
            json!([null, null]),
            json!(["North", "Bike"]),
            json!(["North", "Car"]),
            json!(["South", "Ball"])
        ]
    );
    let down = add_visual(
        &mut s,
        "slicer",
        json!([{"role": "Values", "field": "Product[Product]"}]),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": down, "field": "Product[Product]", "direction": "desc"}),
    );
    // read two by two, and whole
    super::set_first_rows(Some(true));
    let mut shown = Vec::new();
    for offset in [0, 2, 4] {
        let p = json!({"page": "Main", "visual": down, "offset": offset, "limit": 2});
        let r = run(&mut s, "visual.rows", p);
        assert_eq!(r["data"]["total_rows"], 4, "{offset}: {r}");
        shown.extend(rows(&r["data"]));
    }
    super::set_first_rows(None);
    assert_eq!(
        shown,
        vec![json!(["Car"]), json!(["Bike"]), json!(["Ball"]), json!([null])]
    );
}

/// Every colour rule of a wide table is applied: those past the fiftieth were left out without a word.
#[test]
fn every_rule_of_a_wide_table_is_applied() {
    let mut s = shop();
    let measures: Vec<String> = (0..60).map(|i| format!("M{i}")).collect();
    for m in &measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": m, "expression": "SUM(Sales[Qty])"}),
        );
    }
    let fields: Vec<Value> = std::iter::once(json!({"role": "Values", "field": "Sales[Product]"}))
        .chain(
            measures
                .iter()
                .map(|m| json!({"role": "Values", "field": format!("[{m}]")})),
        )
        .collect();
    let v = add_visual(&mut s, "tableEx", json!(fields));
    let rules: Vec<Value> = measures
        .iter()
        .map(|m| {
            json!({"series": format!("[{m}]"), "target": "font_color",
                   "rule": {"rules": {"field": format!("[{m}]"),
                                      "cases": [{"op": ">=", "value": 0, "color": "#FF0000"}]}}})
        })
        .collect();
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "conditional": rules}),
    );
    let d = data(&s, &v);
    let styles = d["cell_styles"].as_array().unwrap();
    for column in 1..=60 {
        let has = styles.iter().any(|x| x["r"] == 0 && x["c"] == column);
        assert!(has, "column {column}: {styles:?}");
    }
}

/// The snapshot gives a KPI every step of its trend, whose last one is its value: it gave the first 1,000.
/// Its direction, *Low is good*, reaches the drawing.
#[test]
fn a_kpi_has_its_last_step_and_its_direction() {
    let mut s = shop();
    let m = "#table({\"Step\", \"V\"}, List.Transform({1..1500}, each {_, _ * 2}))";
    run(
        &mut s,
        "table.add",
        json!({"name": "Trend", "partition": {"source_type": "m", "expression": m}}),
    );
    for c in ["Step", "V"] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Trend", "name": c, "data_type": "int64"}),
        );
    }
    let k = add_visual(
        &mut s,
        "kpi",
        json!([{"role": "Indicator", "field": "Sum(Trend[V])"}, {"role": "TrendLine", "field": "Trend[Step]"}]),
    );
    let d = data(&s, &k);
    assert_eq!(
        rows(&d).last(),
        Some(&json!([3000, 1500])),
        "{} rows",
        rows(&d).len()
    );
    let low = |s: &Session| {
        let snap = s.snapshot();
        let visuals = snap["report"]["pages"][1]["visuals"].as_array().unwrap().clone();
        let v = visuals.iter().find(|v| v["name"] == json!(k)).unwrap().clone();
        v["format"]["kpi"]["low_is_good"].clone()
    };
    assert_eq!(low(&s), Value::Null);
    let word =
        |w: &str| json!({"status": [{"properties": {"direction": {"expr": {"Literal": {"Value": w}}}}}]});
    for (written, want) in [("'Negative'", json!(true)), ("'Positive'", Value::Null)] {
        set_objects(&mut s, &k, word(written));
        assert_eq!(low(&s), want, "{written}");
    }
}

/// The levels of a tree past those drawn, and a visual's formats past those applied, are said.
#[test]
fn levels_and_formats_past_the_limits_are_said() {
    let mut s = shop();
    let fields =
        json!([{"role": "Analyze", "field": "[Total]"}, {"role": "ExplainBy", "field": "Product[Category]"}]);
    let tree = add_visual(&mut s, "decompositionTreeVisual", fields);
    let level = json!({"queryRefs": ["Product.Category"], "isPinned": true});
    let states = |n: usize| json!([{"roles": ["ExplainBy"], "levels": vec![level.clone(); n], "root": {}}]);
    let lacks = |s: &mut Session, n: usize| {
        let mut visuals = s
            .report
            .as_mut()
            .unwrap()
            .pages
            .iter_mut()
            .flat_map(|p| &mut p.visuals);
        let v = visuals.find(|x| x.name == tree).unwrap();
        v.visual_extra.insert("expansionStates".into(), states(n));
        data(s, &tree)["cut_short"].clone()
    };
    assert!(lacks(&mut s, 16).is_null());
    let said = lacks(&mut s, 19);
    assert_eq!(said[0]["what"], "items", "{said}");
    assert!(said[0]["why"].as_str().unwrap().contains("3 more"), "{said}");
}

/// A decomposition tree's level of more members than it reads says so: it was cut at 1,000 without a word.
#[test]
fn a_cut_level_of_a_decomposition_tree_is_said() {
    let mut s = shop();
    for (table, members) in [("Few", 40), ("Many", 1_200)] {
        let m = format!("#table({{\"Who\", \"V\"}}, List.Transform({{1..{members}}}, each {{_, 1}}))");
        run(
            &mut s,
            "table.add",
            json!({"name": table, "partition": {"source_type": "m", "expression": m}}),
        );
        for c in ["Who", "V"] {
            run(
                &mut s,
                "column.add",
                json!({"table": table, "name": c, "data_type": "int64"}),
            );
        }
        let v = add_visual(
            &mut s,
            "decompositionTreeVisual",
            json!([{"role": "Analyze", "field": format!("Sum({table}[V])")},
                   {"role": "ExplainBy", "field": format!("{table}[Who]")}]),
        );
        let level = json!({"queryRefs": [format!("{table}.Who")], "isPinned": true});
        let mut visuals = s
            .report
            .as_mut()
            .unwrap()
            .pages
            .iter_mut()
            .flat_map(|p| &mut p.visuals);
        visuals.find(|x| x.name == v).unwrap().visual_extra.insert(
            "expansionStates".into(),
            json!([{"roles": ["ExplainBy"], "levels": [level], "root": {}}]),
        );
        let d = data(&s, &v);
        let shown = d["decomp"]["levels"][0]["nodes"].as_array().map(Vec::len);
        // the root, and the members read
        assert_eq!(shown, Some(members.min(1_000)), "{d}");
        assert_eq!(d["truncated"], members > 1_000);
        assert_eq!(d["total_rows"], members + 1);
    }
}

/// A calculated column or table that no save has written is computed again when an edit changes what it reads, through a
/// measure, another column or a relationship, and by no other edit (G1124). What it shows is always what a session that
/// had never computed it shows.
#[test]
fn an_edit_computes_again_what_reads_it_alone() {
    let mut s = shop();
    let column = |name: &str, dax: &str| json!({"table": "Sales", "name": name, "expression": dax});
    for (name, dax) in [
        ("Twice", "Sales[Amount] * 2"),
        ("Four", "Sales[Twice] * 2"),
        ("Share", "DIVIDE(Sales[Amount], CALCULATE([Total], ALL(Sales)))"),
        ("Of", "RELATED(Product[Category])"),
    ] {
        run(&mut s, "column.add", column(name, dax));
    }
    let rows = "SELECTCOLUMNS(FILTER(Sales, Sales[Amount] > 40), \"P\", Sales[Product])";
    let big = json!({"name": "Big", "partition": {"source_type": "calculated", "expression": rows}});
    run(&mut s, "table.add", big);
    let q = "EVALUATE ROW(\"four\", SUM(Sales[Four]), \"share\", SUM(Sales[Share]), \"of\", COUNTA(Sales[Of]), \"big\", COUNTROWS(Big))";
    let ask = |s: &mut Session| {
        let before = super::COLUMNS_COMPUTED.with(std::cell::Cell::get);
        let got = run(s, "dax.evaluate", json!({"query": q}))["results"].clone();
        let computed = super::COLUMNS_COMPUTED.with(std::cell::Cell::get) - before;
        let mut other = Session::new();
        other.model = s.model.clone();
        assert_eq!(
            run(&mut other, "dax.evaluate", json!({"query": q}))["results"],
            got
        );
        computed
    };
    // (the columns of the text, and those they read)
    assert_eq!(ask(&mut s), 4);
    let measure = |name: &str, dax: &str| json!({"table": "Sales", "name": name, "expression": dax});
    for (id, params, computed) in [
        ("measure.set", measure("Lines", "COUNTROWS(Sales) + 1"), 0),
        ("measure.add", measure("New", "1"), 0),
        // read by [Share]
        ("measure.set", measure("Total", "SUM(Sales[Amount]) * 2"), 1),
        // read by [Four], and by [Share], whose row turned into filters holds every column
        (
            "column.set",
            json!({"table": "Sales", "name": "Twice", "expression": "Sales[Amount] * 3"}),
            3,
        ),
    ] {
        run(&mut s, id, params);
        assert_eq!(ask(&mut s), computed, "{id}");
    }
    let r = s.model.as_ref().unwrap().relationships[0].name.clone();
    run(&mut s, "relationship.remove", json!({"name": r}));
    // (without it, no category is related)
    assert!(s.execute("dax.evaluate", &json!({"query": q})).is_err());
}

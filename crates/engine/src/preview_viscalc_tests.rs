//! Tests of visual calculations and hidden fields: the commands (`visual.calculation.add`,
//! `.set`, `.remove`), the values the preview computes over the visual matrix, the PBIR / PBIX
//! round trips and hostile parameters.
//!
//! The expected values are computed by hand from the semantics Microsoft Learn documents
//! ("Visual calculations overview" and the function pages), except `calculations_match_the_engine`,
//! which reads the engine's recorded answers (docs/dev/dax-oracle.md).

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn fails(s: &mut Session, id: &str, params: Value) -> String {
    let before = s.report.clone();
    let err = s
        .execute(id, &params)
        .expect_err(&format!("{id} {params} should fail"));
    assert_eq!(s.report, before, "{id} changed the report although it failed");
    err
}

/// Sales(Product, Region, Amount) and Product(Product, Category), many-to-one: Wheels sells
/// Bike 100 North and 50 South, Car 300 North; Toys sells Ball 50 South.
fn shop() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Product", "Region", "Amount"}, {{"Bike", "North", 100}, {"Bike", "South", 50}, {"Car", "North", 300}, {"Ball", "South", 50}})"#;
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
        json!({"page": "Main", "visual_type": visual_type, "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    );
    r["visual"].as_str().unwrap_or_default().to_string()
}

fn calc(s: &mut Session, v: &str, name: &str, expression: &str) -> Value {
    run(
        s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": v, "name": name, "expression": expression}),
    )
}

fn visual(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == name {
                return v;
            }
        }
    }
    panic!("visual {name} not in the snapshot")
}

fn data(s: &Session, name: &str) -> Value {
    let d = visual(s, name)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    d
}

/// The column of `d` named `name`.
fn col(d: &Value, name: &str) -> usize {
    d["columns"]
        .as_array()
        .and_then(|c| c.iter().position(|x| x["name"] == name))
        .unwrap_or_else(|| panic!("no column {name} in {}", d["columns"]))
}

/// `(first n cells joined, cell at)` of every row, sorted.
fn cells(rows: &Value, n: usize, at: usize) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = rows
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let a = r.as_array().cloned().unwrap_or_default();
            let k: Vec<String> = a
                .iter()
                .take(n)
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string))
                .collect();
            (k.join("/"), a.get(at).cloned().unwrap_or(Value::Null))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn approx(v: &Value, x: f64) -> bool {
    v.as_f64().is_some_and(|y| (y - x).abs() < 1e-9)
}

fn assert_cells(got: &[(String, Value)], want: &[(&str, Option<f64>)], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: {got:?}");
    for ((k, v), (wk, wv)) in got.iter().zip(want) {
        assert_eq!(k, wk, "{what}: {got:?}");
        match wv {
            Some(x) => assert!(approx(v, *x), "{what} {k}: {v} instead of {x} ({got:?})"),
            None => assert!(v.is_null(), "{what} {k}: {v} instead of blank"),
        }
    }
}

/// A table by product: Ball 50, Bike 150, Car 300 (total 500).
fn table(s: &mut Session) -> String {
    add_visual(
        s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Product]"},
               {"role": "Values", "field": "Sum(Sales[Amount])"}]),
    )
}

#[test]
fn window_shortcuts_walk_the_rows_of_a_table() {
    let mut s = shop();
    let t = table(&mut s);
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    calc(
        &mut s,
        &t,
        "Versus previous",
        "[Sum of Amount] - PREVIOUS([Sum of Amount])",
    );
    calc(&mut s, &t, "Next", "NEXT([Sum of Amount])");
    calc(&mut s, &t, "First", "FIRST([Sum of Amount])");
    calc(&mut s, &t, "Last", "LAST([Sum of Amount])");
    calc(&mut s, &t, "Moving", "MOVINGAVERAGE([Sum of Amount], 2)");
    calc(
        &mut s,
        &t,
        "Moving before",
        "MOVINGAVERAGE([Sum of Amount], 2, FALSE)",
    );
    calc(&mut s, &t, "Range", "AVERAGEX(RANGE(-1), [Sum of Amount])");
    calc(
        &mut s,
        &t,
        "Range sum",
        "CALCULATE(SUM([Sum of Amount]), RANGE(1, FALSE, ROWS))",
    );
    calc(
        &mut s,
        &t,
        "Share",
        "DIVIDE([Sum of Amount], COLLAPSEALL([Sum of Amount], ROWS))",
    );
    calc(&mut s, &t, "Level", "IF(ISATLEVEL([Product]), 1, 0)");
    // a calculation over another one
    calc(&mut s, &t, "Double running", "[Running] * 2");
    let d = data(&s, &t);
    let at = |n: &str| col(&d, n);
    let want = |name: &str, w: [Option<f64>; 3]| {
        let got = cells(&d["rows"], 1, at(name));
        assert_cells(&got, &[("Ball", w[0]), ("Bike", w[1]), ("Car", w[2])], name);
    };
    want("Running", [Some(50.0), Some(200.0), Some(500.0)]);
    want("Versus previous", [Some(50.0), Some(100.0), Some(150.0)]);
    want("Next", [Some(150.0), Some(300.0), None]);
    want("First", [Some(50.0); 3]);
    want("Last", [Some(300.0); 3]);
    want("Moving", [Some(50.0), Some(100.0), Some(225.0)]);
    want("Moving before", [None, Some(50.0), Some(100.0)]);
    want("Range", [Some(50.0), Some(100.0), Some(225.0)]);
    want("Range sum", [Some(150.0), Some(300.0), None]);
    want("Share", [Some(0.1), Some(0.3), Some(0.6)]);
    want("Level", [Some(1.0); 3]);
    want("Double running", [Some(100.0), Some(400.0), Some(1000.0)]);
    // the total row is the top level: a partition of one cell, not on the Product level
    let totals = d["totals"].as_array().cloned().unwrap_or_default();
    assert!(approx(&totals[at("Running")], 500.0), "{totals:?}");
    assert!(approx(&totals[at("Share")], 1.0), "{totals:?}");
    assert!(approx(&totals[at("Level")], 0.0), "{totals:?}");
    assert_eq!(d["columns"][at("Running")]["kind"], "visual_calculation");
    assert!(
        d["visual_calculations"]
            .as_array()
            .is_some_and(|a| a.iter().all(|x| x.get("reason").is_none())),
        "{d}"
    );
}

/// G317: a chain of operators too long to nest is calculated from left to right.
#[test]
fn a_long_chain_is_calculated_over_the_visual() {
    let mut s = shop();
    let t = table(&mut s);
    let amount = vec!["[Sum of Amount]"; 1000];
    calc(&mut s, &t, "Long", &amount.join(" + "));
    calc(&mut s, &t, "Less", &amount.join(" - "));
    // powers, and comparisons, whose value is a boolean for the next one
    calc(
        &mut s,
        &t,
        "Power",
        &format!("[Sum of Amount]{}", " ^ 1".repeat(500)),
    );
    let fifty = format!("IF([Sum of Amount] = 50{}, 1, 0)", " = TRUE".repeat(500));
    calc(&mut s, &t, "Fifty", &fifty);
    let d = data(&s, &t);
    assert_cells(
        &cells(&d["rows"], 1, col(&d, "Power")),
        &[("Ball", Some(50.0)), ("Bike", Some(150.0)), ("Car", Some(300.0))],
        "Power",
    );
    assert_cells(
        &cells(&d["rows"], 1, col(&d, "Fifty")),
        &[("Ball", Some(1.0)), ("Bike", Some(0.0)), ("Car", Some(0.0))],
        "Fifty",
    );
    for (name, times) in [("Long", 1000.0), ("Less", -998.0)] {
        assert_cells(
            &cells(&d["rows"], 1, col(&d, name)),
            &[
                ("Ball", Some(50.0 * times)),
                ("Bike", Some(150.0 * times)),
                ("Car", Some(300.0 * times)),
            ],
            name,
        );
    }
}

/// A matrix: Rows Category then Product, Columns Region, Values Sum(Amount).
fn matrix(s: &mut Session) -> String {
    add_visual(
        s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Product[Category]"},
               {"role": "Rows", "field": "Sales[Product]"},
               {"role": "Columns", "field": "Sales[Region]"},
               {"role": "Values", "field": "Sum(Sales[Amount])"}]),
    )
}

#[test]
fn axes_resets_and_navigation_follow_the_matrix() {
    let mut s = shop();
    let m = matrix(&mut s);
    calc(
        &mut s,
        &m,
        "Parent",
        "DIVIDE([Sum of Amount], COLLAPSE([Sum of Amount], ROWS))",
    );
    calc(&mut s, &m, "Down", "RUNNINGSUM([Sum of Amount])");
    calc(&mut s, &m, "Across", "RUNNINGSUM([Sum of Amount], COLUMNS)");
    calc(
        &mut s,
        &m,
        "By category",
        "RUNNINGSUM([Sum of Amount], HIGHESTPARENT)",
    );
    calc(&mut s, &m, "By field", "RUNNINGSUM([Sum of Amount], [Category])");
    calc(&mut s, &m, "Children", "EXPAND(AVERAGE([Sum of Amount]), ROWS)");
    calc(&mut s, &m, "Both", "RUNNINGSUM([Sum of Amount], ROWS COLUMNS)");
    let d = data(&s, &m);
    let at = |n: &str| col(&d, n);
    let leaf = |name: &str| cells(&d["rows"], 3, at(name));
    // leaf cells: Toys/Ball/South 50, Wheels/Bike/North 100, Wheels/Bike/South 50, Wheels/Car/North 300
    let keys = [
        "Toys/Ball/South",
        "Wheels/Bike/North",
        "Wheels/Bike/South",
        "Wheels/Car/North",
    ];
    let want = |name: &str, w: [f64; 4]| {
        let pairs: Vec<(&str, Option<f64>)> = keys.iter().copied().zip(w.iter().map(|x| Some(*x))).collect();
        assert_cells(&leaf(name), &pairs, name);
    };
    // parent: the category's cell in the same column (Wheels North 400, Wheels South 50, Toys South 50)
    want("Parent", [1.0, 0.25, 1.0, 0.75]);
    // down each column, ordered by category then product (North: Wheels Bike, Wheels Car;
    // South: Toys Ball, Wheels Bike)
    want("Down", [50.0, 100.0, 100.0, 400.0]);
    // across each row: North then South
    want("Across", [50.0, 100.0, 150.0, 300.0]);
    // reset by category (HIGHESTPARENT or the field itself)
    want("By category", [50.0, 100.0, 50.0, 400.0]);
    want("By field", [50.0, 100.0, 50.0, 400.0]);
    // rows then columns: North (Bike 100, Car 300) then South (Ball 50, Bike 50)
    want("Both", [450.0, 100.0, 500.0, 400.0]);
    // the category level (a subtotal): its children's average, its share of the column total
    let sub = d["subtotals"]
        .as_array()
        .and_then(|l| l.iter().find(|x| x["rows"] == 1 && x["columns"] == 1))
        .map(|x| x["data"].clone())
        .unwrap_or_else(|| panic!("no Category × Region subtotal in {d}"));
    let pick = |name: &str| -> Vec<(String, Value)> {
        cells(&sub, 3, at(name))
            .into_iter()
            .map(|(k, v)| (k.replace("/null", ""), v))
            .collect()
    };
    assert_cells(
        &pick("Children"),
        &[
            ("Toys/South", Some(50.0)),
            ("Wheels/North", Some(200.0)),
            ("Wheels/South", Some(50.0)),
        ],
        "Children",
    );
    assert_cells(
        &pick("Parent"),
        &[
            ("Toys/South", Some(0.5)),
            ("Wheels/North", Some(1.0)),
            ("Wheels/South", Some(0.5)),
        ],
        "Parent at the category level",
    );
}

#[test]
fn hidden_fields_stay_in_the_matrix() {
    let mut s = shop();
    let t = table(&mut s);
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    let r = run(
        &mut s,
        "visual.calculation.set",
        json!({"page": "Main", "visual": t, "name": "Sum of Amount", "hidden": true}),
    );
    assert_eq!(r["hidden"], true);
    let v = visual(&s, &t);
    assert_eq!(v["fields"][1]["hidden"], true, "{}", v["fields"]);
    assert_eq!(v["fields"][2]["kind"], "visual_calculation");
    let d = data(&s, &t);
    assert_eq!(d["columns"][1]["hidden"], true, "{}", d["columns"]);
    // the running sum still reads the hidden field
    let got = cells(&d["rows"], 1, col(&d, "Running"));
    assert_cells(
        &got,
        &[("Ball", Some(50.0)), ("Bike", Some(200.0)), ("Car", Some(500.0))],
        "Running",
    );
    run(
        &mut s,
        "visual.calculation.set",
        json!({"page": "Main", "visual": t, "name": "Sum of Amount", "hidden": false}),
    );
    assert!(data(&s, &t)["columns"][1].get("hidden").is_none());
}

/// Power BI Desktop 2.160.1233.0 (2026-12-13, `oracle-gen viscalc`, page Hidden;
/// docs/formats/visual-calculations.md "Resets and hidden fields"): a matrix whose row grouping
/// field or column grouping field is hidden draws it as if it were not; a hidden value is still
/// left out.
#[test]
fn a_matrix_draws_its_hidden_grouping_fields() {
    let mut s = shop();
    let m = matrix(&mut s);
    calc(&mut s, &m, "Running", "RUNNINGSUM([Sum of Amount])");
    for name in ["Category", "Region", "Sum of Amount"] {
        run(
            &mut s,
            "visual.calculation.set",
            json!({"page": "Main", "visual": m, "name": name, "hidden": true}),
        );
    }
    let v = visual(&s, &m);
    assert_eq!(v["fields"][0]["hidden"], true, "the flag stays on the field");
    let d = data(&s, &m);
    for name in ["Category", "Region"] {
        assert!(
            d["columns"][col(&d, name)].get("hidden").is_none(),
            "{name}: {}",
            d["columns"]
        );
    }
    assert_eq!(d["columns"][col(&d, "Sum of Amount")]["hidden"], true);
}

#[test]
fn the_commands_edit_and_refuse() {
    let mut s = shop();
    let t = table(&mut s);
    // default names, the value role
    let a = run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": t, "expression": "[Sum of Amount] * 2"}),
    );
    assert_eq!(a["name"], "Calculation");
    assert_eq!(a["role"], "Values");
    let b = run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": t, "expression": "[Calculation] + 1"}),
    );
    assert_eq!(b["name"], "Calculation 2");
    // what is refused, the report unchanged
    let base = json!({"page": "Main", "visual": t});
    let with = |extra: Value| {
        let mut p = base.clone();
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        p
    };
    for (id, p, says) in [
        (
            "visual.calculation.add",
            with(json!({"expression": "Sales[Amount]"})),
            "visual's fields",
        ),
        (
            "visual.calculation.add",
            with(json!({"expression": "[Nope]"})),
            "no field named",
        ),
        (
            "visual.calculation.add",
            with(json!({"expression": "1", "name": "Calculation"})),
            "already has",
        ),
        (
            "visual.calculation.add",
            with(json!({"expression": "  "})),
            "empty",
        ),
        (
            "visual.calculation.add",
            with(json!({"expression": "1", "name": "a]b"})),
            "brackets",
        ),
        (
            "visual.calculation.set",
            with(json!({"name": "Calculation"})),
            "nothing to change",
        ),
        (
            "visual.calculation.set",
            with(json!({"name": "Calculation", "expression": "[Calculation 2]"})),
            "itself",
        ),
        (
            "visual.calculation.set",
            with(json!({"name": "Calculation", "new_name": "X"})),
            "used by",
        ),
        (
            "visual.calculation.set",
            with(json!({"name": "Product", "expression": "1"})),
            "not a visual calculation",
        ),
        (
            "visual.calculation.set",
            with(json!({"name": "Ghost", "hidden": true})),
            "no field",
        ),
        (
            "visual.calculation.remove",
            with(json!({"name": "Calculation"})),
            "used by",
        ),
        (
            "visual.calculation.remove",
            with(json!({"name": "Product"})),
            "not a visual calculation",
        ),
    ] {
        let e = fails(&mut s, id, p.clone());
        assert!(e.contains(says), "{id} {p}: {e}");
    }
    // rename and change
    let r = run(
        &mut s,
        "visual.calculation.set",
        json!({"page": "Main", "visual": t, "name": "Calculation 2", "new_name": "Plus one",
               "expression": "[Calculation] + 10"}),
    );
    assert_eq!(r["name"], "Plus one");
    assert_eq!(r["expression"], "[Calculation] + 10");
    let d = data(&s, &t);
    let got = cells(&d["rows"], 1, col(&d, "Plus one"));
    assert_cells(
        &got,
        &[("Ball", Some(110.0)), ("Bike", Some(310.0)), ("Car", Some(610.0))],
        "Plus one",
    );
    // force keeps an invalid expression, its diagnostics in warnings; the preview says why
    let w = run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": t, "name": "Broken", "expression": "[Nope]", "force": true}),
    );
    assert!(!w["warnings"].as_array().is_none_or(Vec::is_empty), "{w}");
    let d = data(&s, &t);
    assert!(
        d["columns"][col(&d, "Broken")]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("Nope")),
        "{}",
        d["columns"]
    );
    // a construct BIcraft does not evaluate: a blank column with its reason
    calc(
        &mut s,
        &t,
        "Lookup",
        "LOOKUP([Sum of Amount], [Sum of Amount], 50)",
    );
    let d = data(&s, &t);
    assert!(
        d["columns"][col(&d, "Lookup")]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("no axis")),
        "{}",
        d["columns"]
    );
    // remove: forced over a referrer, then the rest
    run(
        &mut s,
        "visual.calculation.remove",
        json!({"page": "Main", "visual": t, "name": "Calculation", "force": true}),
    );
    for n in ["Plus one", "Broken", "Lookup"] {
        run(
            &mut s,
            "visual.calculation.remove",
            json!({"page": "Main", "visual": t, "name": n}),
        );
    }
    assert_eq!(visual(&s, &t)["fields"].as_array().map(Vec::len), Some(2));
    // slicers have none
    let sl = add_visual(
        &mut s,
        "slicer",
        json!([{"role": "Values", "field": "Sales[Region]"}]),
    );
    let e = fails(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": sl, "expression": "1"}),
    );
    assert!(e.contains("cannot have visual calculations"), "{e}");
    // undo restores the calculation
    calc(&mut s, &t, "Again", "1");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(visual(&s, &t)["fields"].as_array().map(Vec::len), Some(2));
}

#[test]
fn calculations_and_hidden_fields_survive_pbip_and_pbix() {
    let mut s = shop();
    let t = table(&mut s);
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    run(
        &mut s,
        "visual.calculation.set",
        json!({"page": "Main", "visual": t, "name": "Sum of Amount", "hidden": true}),
    );
    let dir = crate::tempdir::TempDir::new("engine-viscalc");
    let pbip = dir.path().join("Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": pbip.to_string_lossy()}));
    // the PBIR projection as written: NativeVisualCalculation, queryRef and nativeQueryRef its name
    let text = walk(dir.path())
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|n| n == "visual.json"))
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .find(|t| t.contains("NativeVisualCalculation"))
        .unwrap_or_else(|| panic!("no visual.json with the calculation"));
    let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    let ps = &doc["visual"]["query"]["queryState"]["Values"]["projections"];
    assert_eq!(ps[1]["hidden"], true, "{ps}");
    assert_eq!(
        ps[2],
        json!({"field": {"NativeVisualCalculation": {"Language": "dax", "Expression": "RUNNINGSUM([Sum of Amount])",
                                                       "Name": "Running"}},
               "queryRef": "Running", "nativeQueryRef": "Running"}),
        "{ps}"
    );
    let pbix = dir.path().join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix.to_string_lossy()}));
    let orig = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().flat_map(|p| &p.visuals).find(|v| v.name == t))
        .map(|v| v.fields.clone());
    for file in [pbip, pbix] {
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": file.to_string_lossy()}));
        let v = back
            .report
            .as_ref()
            .and_then(|r| r.pages.iter().flat_map(|p| &p.visuals).find(|v| v.name == t))
            .cloned()
            .unwrap_or_else(|| panic!("no visual {t} in {}", file.display()));
        assert_eq!(Some(v.fields.clone()), orig, "{}", file.display());
        assert!(crate::visual_calcs::hidden(&v, 1), "{}", file.display());
        let d = data(&back, &t);
        assert_eq!(d["columns"][1]["hidden"], true, "{}", file.display());
        let got = cells(&d["rows"], 1, col(&d, "Running"));
        assert_cells(
            &got,
            &[("Ball", Some(50.0)), ("Bike", Some(200.0)), ("Car", Some(500.0))],
            &file.display().to_string(),
        );
    }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

/// The rows of a table (by their first cell) and its total row, for calculation `name`.
fn table_values(d: &Value, name: &str) -> (Vec<(String, Value)>, Value) {
    let at = col(d, name);
    let total = d["totals"]
        .as_array()
        .and_then(|t| t.get(at))
        .cloned()
        .unwrap_or(Value::Null);
    (cells(&d["rows"], 1, at), total)
}

#[test]
fn rankx_ranks_the_cells_of_a_window() {
    let mut s = shop();
    let t = table(&mut s);
    // Ball 50, Bike 150, Car 300 along the rows; the window from the second row leaves Ball out
    for (name, expr) in [
        ("Down", "RANKX(WINDOW(1, ABS, -1, ABS, ROWS), [Sum of Amount])"),
        (
            "Up",
            "RANKX(WINDOW(1, ABS, -1, ABS, ROWS), [Sum of Amount], , ASC, DENSE)",
        ),
        (
            "Of a value",
            "RANKX(WINDOW(1, ABS, -1, ABS, ROWS), [Sum of Amount], 200)",
        ),
        (
            "Big",
            "RANKX(WINDOW(1, ABS, -1, ABS, ROWS), IF([Sum of Amount] > 100, 1, 0), , ASC, SKIP)",
        ),
        (
            "Big dense",
            "RANKX(WINDOW(1, ABS, -1, ABS, ROWS), IF([Sum of Amount] > 100, 1, 0), , DESC, DENSE)",
        ),
        (
            "From second",
            "RANKX(WINDOW(2, ABS, -1, ABS, ROWS), [Sum of Amount])",
        ),
    ] {
        calc(&mut s, &t, name, expr);
    }
    let d = data(&s, &t);
    for (name, w) in [
        ("Down", [3.0, 2.0, 1.0]),
        ("Up", [1.0, 2.0, 3.0]),
        ("Of a value", [2.0, 2.0, 2.0]),
        ("Big", [1.0, 2.0, 2.0]),
        ("Big dense", [2.0, 1.0, 1.0]),
        ("From second", [3.0, 2.0, 1.0]),
    ] {
        let reason = d["columns"][col(&d, name)].get("reason");
        assert!(reason.is_none_or(Value::is_null), "{name}: {reason:?}");
        let (rows, _) = table_values(&d, name);
        let want = [
            ("Ball", w.first().copied()),
            ("Bike", w.get(1).copied()),
            ("Car", w.get(2).copied()),
        ];
        assert_cells(&rows, &want, name);
    }
}

#[test]
fn lookup_and_window_functions_walk_a_table() {
    let mut s = shop();
    let t = table(&mut s);
    // Ball 50, Bike 150, Car 300 along the rows (ordered by product); total 500
    for (name, expr) in [
        ("Offset", "CALCULATE(SUM([Sum of Amount]), OFFSET(-1, ROWS))"),
        ("Last", "CALCULATE(SUM([Sum of Amount]), INDEX(-1))"),
        ("Second", "SUMX(INDEX(2, ROWS), [Sum of Amount])"),
        ("Zero", "CALCULATE(SUM([Sum of Amount]), INDEX(0))"),
        ("Running", "SUMX(WINDOW(1, ABS, 0, REL), [Sum of Amount])"),
        ("Around", "SUMX(WINDOW(-1, 1), [Sum of Amount])"),
        ("Tail", "SUMX(WINDOW(-2, ABS, -1, ABS, ROWS), [Sum of Amount])"),
        ("Rank", "RANK(DENSE, ORDERBY([Sum of Amount], DESC))"),
        (
            "Rank big skip",
            "RANK(SKIP, ORDERBY([Sum of Amount] > 100, DESC))",
        ),
        (
            "Rank big dense",
            "RANK(DENSE, ORDERBY([Sum of Amount] > 100, DESC))",
        ),
        ("Row", "ROWNUMBER()"),
        ("Row desc", "ROWNUMBER(ROWS, ORDERBY([Product], DESC))"),
        ("Bike", "LOOKUP([Sum of Amount], [Product], \"Bike\")"),
        (
            "Bike explicit",
            "LOOKUP([Sum of Amount], [Product], \"bike\", EXPLICIT)",
        ),
        (
            "Car total",
            "LOOKUPWITHTOTALS([Sum of Amount], [Product], \"Car\")",
        ),
        ("Grand total", "LOOKUPWITHTOTALS([Sum of Amount])"),
        ("Missing", "LOOKUP([Sum of Amount], [Product], \"Kite\")"),
    ] {
        calc(&mut s, &t, name, expr);
    }
    let d = data(&s, &t);
    let want = |name: &str, w: [Option<f64>; 3], total: Option<f64>| {
        let (got, tot) = table_values(&d, name);
        assert_cells(&got, &[("Ball", w[0]), ("Bike", w[1]), ("Car", w[2])], name);
        match total {
            Some(x) => assert!(approx(&tot, x), "{name} total: {tot}"),
            None => assert!(tot.is_null(), "{name} total: {tot}"),
        }
    };
    want("Offset", [None, Some(50.0), Some(150.0)], None);
    // the total row is a partition of one cell: INDEX(-1) is itself, INDEX(2) is outside
    want("Last", [Some(300.0); 3], Some(500.0));
    want("Second", [Some(150.0); 3], None);
    want("Zero", [None; 3], None);
    want("Running", [Some(50.0), Some(200.0), Some(500.0)], Some(500.0));
    want("Around", [Some(200.0), Some(500.0), Some(450.0)], Some(500.0));
    // the second last and last rows; on the total row the window is cut to its one cell
    want("Tail", [Some(450.0); 3], Some(500.0));
    // 1 on the total (the engine, 2026-12-02)
    want("Rank", [Some(3.0), Some(2.0), Some(1.0)], Some(1.0));
    // Bike and Car tie (above 100): SKIP leaves rank 2 out, DENSE does not
    want("Rank big skip", [Some(3.0), Some(1.0), Some(1.0)], Some(1.0));
    want("Rank big dense", [Some(2.0), Some(1.0), Some(1.0)], Some(1.0));
    want("Row", [Some(1.0), Some(2.0), Some(3.0)], Some(1.0));
    want("Row desc", [Some(3.0), Some(2.0), Some(1.0)], Some(1.0));
    // the total row takes LOOKUP's filter too (it keeps no other field)
    want("Bike", [Some(150.0); 3], Some(150.0));
    want("Bike explicit", [Some(150.0); 3], Some(150.0));
    want("Car total", [Some(300.0); 3], Some(300.0));
    want("Grand total", [Some(500.0); 3], Some(500.0));
    // no cell matches: an error in each cell, so blank; the calculation itself has no reason
    want("Missing", [None; 3], None);
    assert!(
        d["visual_calculations"]
            .as_array()
            .is_some_and(|a| a.iter().all(|x| x.get("reason").is_none())),
        "{}",
        d["visual_calculations"]
    );
}

#[test]
fn lookup_and_window_functions_follow_the_matrix() {
    let mut s = shop();
    let m = matrix(&mut s);
    for (name, expr) in [
        ("North", "LOOKUP([Sum of Amount], [Region], \"North\")"),
        ("Wheels", "LOOKUP([Sum of Amount], [Category], \"Wheels\")"),
        (
            "Wheels total",
            "LOOKUPWITHTOTALS([Sum of Amount], [Category], \"Wheels\")",
        ),
        (
            "Wheels South",
            "LOOKUPWITHTOTALS([Sum of Amount], [Category], \"Wheels\", [Region], \"South\")",
        ),
        (
            "Rank in category",
            "RANK(DENSE, ORDERBY([Sum of Amount], DESC), PARTITIONBY([Category]))",
        ),
        (
            "First in category",
            "CALCULATE(SUM([Sum of Amount]), INDEX(1, ROWS, HIGHESTPARENT))",
        ),
        (
            "Next column",
            "CALCULATE(SUM([Sum of Amount]), OFFSET(1, COLUMNS))",
        ),
        ("Row in column", "ROWNUMBER(ROWS)"),
    ] {
        calc(&mut s, &m, name, expr);
    }
    let d = data(&s, &m);
    let keys = [
        "Toys/Ball/South",
        "Wheels/Bike/North",
        "Wheels/Bike/South",
        "Wheels/Car/North",
    ];
    let want = |name: &str, w: [Option<f64>; 4]| {
        let pairs: Vec<(&str, Option<f64>)> = keys.iter().copied().zip(w).collect();
        assert_cells(&cells(&d["rows"], 3, col(&d, name)), &pairs, name);
    };
    // the same product and category in the North column (Ball has none there)
    want("North", [None, Some(100.0), Some(100.0), Some(300.0)]);
    // the same product and region under Wheels (no Ball under Wheels)
    want("Wheels", [None, Some(100.0), Some(50.0), Some(300.0)]);
    // the Wheels row total (400 North + 50 South), every other field at its total
    want("Wheels total", [Some(450.0); 4]);
    want("Wheels South", [Some(50.0); 4]);
    // within each category and column: North Wheels Car 300 before Bike 100
    want("Rank in category", [Some(1.0), Some(2.0), Some(1.0), Some(1.0)]);
    // the first product of each category in each column
    want(
        "First in category",
        [Some(50.0), Some(100.0), Some(50.0), Some(100.0)],
    );
    // the next region of the same row (Bike North, then Bike South)
    want("Next column", [None, Some(50.0), None, None]);
    // down each column: North Bike 1, Car 2; South Ball 1, Bike 2
    // the matrix is densified (the engine, 2026-12-02): Ball/North and Car/South are blank cells
    // that take part in the walk
    want("Row in column", [Some(1.0), Some(2.0), Some(2.0), Some(3.0)]);
}

#[test]
fn rowpages_walks_the_small_multiples() {
    let mut s = shop();
    let c = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"},
               {"role": "Rows", "field": "Sales[Region]"},
               {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    calc(&mut s, &c, "Rows", "RUNNINGSUM([Sum of Amount])");
    calc(&mut s, &c, "Pages", "RUNNINGSUM([Sum of Amount], ROWPAGES)");
    calc(&mut s, &c, "Both", "RUNNINGSUM([Sum of Amount], ROWS ROWPAGES)");
    calc(&mut s, &c, "Collapse", "COLLAPSE([Sum of Amount], ROWPAGES)");
    let d = data(&s, &c);
    let product = col(&d, "Product");
    let region = col(&d, "Region");
    let got = |name: &str| -> Vec<(String, Value)> {
        let at = col(&d, name);
        let mut out: Vec<(String, Value)> = d["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let k = format!(
                    "{}/{}",
                    r[region].as_str().unwrap_or_default(),
                    r[product].as_str().unwrap_or_default()
                );
                (k, r[at].clone())
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    let keys = ["North/Bike", "North/Car", "South/Ball", "South/Bike"];
    let want = |name: &str, w: [f64; 4]| {
        let pairs: Vec<(&str, Option<f64>)> = keys.iter().copied().zip(w.map(Some)).collect();
        assert_cells(&got(name), &pairs, name);
    };
    // each small multiple apart
    want("Rows", [100.0, 400.0, 50.0, 100.0]);
    // across the small multiples, per product: Bike North 100, then South 150
    want("Pages", [100.0, 300.0, 50.0, 150.0]);
    // the rows, then the small multiples: North Bike, North Car, South Ball, South Bike
    want("Both", [100.0, 400.0, 450.0, 500.0]);
    // the product across the small multiples
    want("Collapse", [100.0 + 50.0, 300.0, 50.0, 150.0]);
}

/// A column chart by product (Category) with a small multiple per region: North (Bike 100,
/// Car 300) and South (Ball 50, Bike 50).
fn multiples(s: &mut Session) -> String {
    add_visual(
        s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"},
               {"role": "Rows", "field": "Sales[Region]"},
               {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    )
}

/// `(region/product, cell)` of every row of `d` for calculation `name`, sorted.
fn by_page(d: &Value, name: &str) -> Vec<(String, Value)> {
    let (product, region, at) = (col(d, "Product"), col(d, "Region"), col(d, name));
    let mut out: Vec<(String, Value)> = d["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let k = format!(
                "{}/{}",
                r[region].as_str().unwrap_or_default(),
                r[product].as_str().unwrap_or_default()
            );
            (k, r[at].clone())
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn rowpages_navigates_across_the_small_multiples() {
    let mut s = shop();
    let c = multiples(&mut s);
    for (name, expr) in [
        ("Running", "RUNNINGSUM([Sum of Amount])"),
        ("Previous", "PREVIOUS([Sum of Amount])"),
        ("Across", "COLLAPSE([Sum of Amount], ROWPAGES)"),
        (
            "Share",
            "DIVIDE([Sum of Amount], COLLAPSEALL([Sum of Amount], ROWPAGES))",
        ),
        ("To field", "COLLAPSE([Sum of Amount], [Region])"),
        (
            "Children",
            "COLLAPSE(EXPAND(SUM([Sum of Amount]), ROWPAGES), ROWPAGES)",
        ),
        ("Grand", "COLLAPSEALL([Sum of Amount], ROWS ROWPAGES)"),
        (
            "Bike total",
            "LOOKUPWITHTOTALS([Sum of Amount], [Product], \"Bike\")",
        ),
        (
            "South total",
            "LOOKUPWITHTOTALS([Sum of Amount], [Region], \"South\")",
        ),
        ("At page", "IF(ISATLEVEL([Region]), 1, 0)"),
    ] {
        calc(&mut s, &c, name, expr);
    }
    let d = data(&s, &c);
    let keys = ["North/Bike", "North/Car", "South/Ball", "South/Bike"];
    let want = |name: &str, w: [Option<f64>; 4]| {
        let pairs: Vec<(&str, Option<f64>)> = keys.iter().copied().zip(w).collect();
        assert_cells(&by_page(&d, name), &pairs, name);
    };
    // each small multiple is a page of its own: the running sum restarts, PREVIOUS is blank on
    // a page's first row
    want("Running", [Some(100.0), Some(400.0), Some(50.0), Some(100.0)]);
    want("Previous", [None, Some(100.0), None, Some(50.0)]);
    // up the small multiples: the product over every region
    want("Across", [Some(150.0), Some(300.0), Some(50.0), Some(150.0)]);
    want("To field", [Some(150.0), Some(300.0), Some(50.0), Some(150.0)]);
    want(
        "Share",
        [Some(100.0 / 150.0), Some(1.0), Some(1.0), Some(50.0 / 150.0)],
    );
    // down again from there: every region's cell of the product
    want("Children", [Some(150.0), Some(300.0), Some(50.0), Some(150.0)]);
    want("Grand", [Some(500.0); 4]);
    // the fields not given are at their total, the small multiples included
    want("Bike total", [Some(150.0); 4]);
    want("South total", [Some(100.0); 4]);
    want("At page", [Some(1.0); 4]);
    assert!(
        d["visual_calculations"]
            .as_array()
            .is_some_and(|a| a.iter().all(|x| x.get("reason").is_none())),
        "{d}"
    );
}

#[test]
fn the_axis_follows_the_sort_by_column() {
    let mut s = shop();
    // Item[Item] sorted by Item[Order]: Car 1, Ball 2, Bike 3
    let items =
        r#"#table({"Item", "Order", "Amount"}, {{"Bike", 3, 150}, {"Car", 1, 300}, {"Ball", 2, 50}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Item", "partition": {"source_type": "m", "expression": items}}),
    );
    for (name, ty) in [("Item", "string"), ("Order", "int64"), ("Amount", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Item", "name": name, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "column.set",
        json!({"table": "Item", "name": "Item", "sort_by_column": "Order"}),
    );
    let t = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Item[Item]"},
               {"role": "Values", "field": "Sum(Item[Amount])"}]),
    );
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    calc(&mut s, &t, "Previous", "PREVIOUS([Item])");
    calc(&mut s, &t, "Row", "ROWNUMBER()");
    let d = data(&s, &t);
    let (running, _) = table_values(&d, "Running");
    assert_cells(
        &running,
        &[("Ball", Some(350.0)), ("Bike", Some(500.0)), ("Car", Some(300.0))],
        "Running",
    );
    let (rows, _) = table_values(&d, "Row");
    assert_cells(
        &rows,
        &[("Ball", Some(2.0)), ("Bike", Some(3.0)), ("Car", Some(1.0))],
        "Row",
    );
    let (prev, _) = table_values(&d, "Previous");
    assert_eq!(
        prev,
        vec![
            ("Ball".to_string(), json!("Car")),
            ("Bike".to_string(), json!("Ball")),
            ("Car".to_string(), Value::Null),
        ]
    );
}

/// `ORDERBY` of a field whose model column has a sort-by column orders it by its own values, not
/// by that column (Power BI Desktop 2.160.1233.0 walked `ORDERBY([Month])` alphabetically, Apr to
/// May, while the axis without `ORDERBY` follows the month number; desktop_shown.json).
#[test]
fn orderby_of_a_field_orders_by_its_values_not_its_sort_by_column() {
    let mut s = shop();
    let months = r#"#table({"Month", "No", "Amount"}, {{"Feb", 2, 20}, {"Jan", 1, 10}, {"Mar", 3, 30}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Month", "partition": {"source_type": "m", "expression": months}}),
    );
    for (name, ty) in [("Month", "string"), ("No", "int64"), ("Amount", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Month", "name": name, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "column.set",
        json!({"table": "Month", "name": "Month", "sort_by_column": "No"}),
    );
    let t = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Month[Month]"},
               {"role": "Values", "field": "Sum(Month[Amount])"}]),
    );
    calc(&mut s, &t, "Previous", "PREVIOUS([Month], ORDERBY([Month]))");
    calc(&mut s, &t, "Row", "ROWNUMBER(ORDERBY([Month], DESC))");
    let d = data(&s, &t);
    let (prev, _) = table_values(&d, "Previous");
    assert_eq!(
        prev,
        vec![
            ("Feb".to_string(), Value::Null),
            ("Jan".to_string(), json!("Feb")),
            ("Mar".to_string(), json!("Jan")),
        ]
    );
    let (rows, _) = table_values(&d, "Row");
    assert_cells(
        &rows,
        &[("Feb", Some(3.0)), ("Jan", Some(2.0)), ("Mar", Some(1.0))],
        "Row",
    );
}

/// Without `ORDERBY` a calculation walks the axis by its fields' values (Learn's pages of
/// `RUNNINGSUM` and `PREVIOUS`), not in the visual's own sort: a table sorted by its value,
/// descending, shows its rows so and keeps the running sum in product order.
#[test]
fn the_visual_sort_leaves_the_axis_order() {
    let mut s = shop();
    let t = table(&mut s);
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": t, "field": "Sum(Sales[Amount])", "direction": "desc"}),
    );
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    let d = data(&s, &t);
    assert_eq!(d["rows"][0][0], "Car", "the rows follow the visual's sort: {d}");
    let (running, _) = table_values(&d, "Running");
    assert_cells(
        &running,
        &[("Ball", Some(50.0)), ("Bike", Some(200.0)), ("Car", Some(500.0))],
        "Running",
    );
}

/// The rows past the visual's row limit are in the visual matrix: the calculations of the rows
/// shown see them (Learn lists data limits among what visual calculations do not support).
#[test]
fn calculations_see_the_rows_past_the_row_limit() {
    let mut s = shop();
    let t = table(&mut s);
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": t, "field": "Sum(Sales[Amount])", "direction": "desc"}),
    );
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    calc(&mut s, &t, "First", "FIRST([Product])");
    let limits = crate::SnapshotLimits {
        data_rows_per_visual: 2,
        ..crate::SnapshotLimits::default()
    };
    let snap = s.snapshot_with(&limits);
    let d = snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == t.as_str())
        .map(|v| v["data"].clone())
        .unwrap_or_default();
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["truncated"], true, "{d}");
    assert!(d.get(crate::preview::every::EVERY).is_none(), "{d}");
    // Car 300 and Bike 150 shown; Ball 50, past the limit, comes first along the axis
    let (running, _) = table_values(&d, "Running");
    assert_cells(
        &running,
        &[("Bike", Some(200.0)), ("Car", Some(500.0))],
        "Running",
    );
    let (first, _) = table_values(&d, "First");
    assert_eq!(
        first,
        vec![
            ("Bike".to_string(), json!("Ball")),
            ("Car".to_string(), json!("Ball")),
        ]
    );
}

#[test]
fn window_arguments_out_of_reach_give_reasons() {
    let mut s = shop();
    let t = table(&mut s);
    for (name, expr, says) in [
        ("Scalar offset", "OFFSET(1, ROWS)", "returns cells"),
        (
            "Value filter",
            "LOOKUP([Sum of Amount], [Sum of Amount], 50)",
            "no axis",
        ),
        (
            "Match",
            "RANK(DENSE, ROWS, ORDERBY([Sum of Amount]), DEFAULT, MATCHBY([Sum of Amount] + 1))",
            "MATCHBY",
        ),
    ] {
        calc(&mut s, &t, name, expr);
        let d = data(&s, &t);
        let reason = d["columns"][col(&d, name)]["reason"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(reason.contains(says), "{name}: {reason}");
        run(
            &mut s,
            "visual.calculation.remove",
            json!({"page": "Main", "visual": t, "name": name}),
        );
    }
    // huge positions are capped, never an overflow
    calc(
        &mut s,
        &t,
        "Far",
        "SUMX(WINDOW(-1000000000000000, ABS, 1000000000000000, REL), [Sum of Amount])",
    );
    let (far, total) = table_values(&data(&s, &t), "Far");
    assert_cells(
        &far,
        &[("Ball", Some(500.0)), ("Bike", Some(500.0)), ("Car", Some(500.0))],
        "Far",
    );
    assert!(approx(&total, 500.0), "{total}");
}

#[test]
fn matchby_is_refused_and_lookup_inferred_follows_the_matrix() {
    let mut s = shop();
    let m = matrix(&mut s);
    for (name, expr) in [
        // the engine refuses MATCHBY of the visual's fields on any axis (tests/visual_calculations)
        (
            "Row by product",
            "ROWNUMBER(ROWS, ORDERBY([Product]), MATCHBY([Product]))",
        ),
        (
            "Rank matched",
            "RANK(DENSE, ROWS, ORDERBY([Sum of Amount], DESC), DEFAULT, PARTITIONBY([Category]), MATCHBY([Product]))",
        ),
        // EXPLICIT: the category comes from the current row
        ("Bike explicit", "LOOKUP([Sum of Amount], [Product], \"Bike\")"),
        // INFERRED: Bike determines its category (Wheels) on the row axis; the region, on the
        // other axis, still comes from the current cell
        (
            "Bike inferred",
            "LOOKUP([Sum of Amount], [Product], \"Bike\", INFERRED)",
        ),
        // a supplied value that conflicts with the inferred one matches nothing: blank
        (
            "Bike in Toys",
            "LOOKUP([Sum of Amount], [Product], \"Bike\", [Category], \"Toys\", INFERRED)",
        ),
    ] {
        calc(&mut s, &m, name, expr);
    }
    let d = data(&s, &m);
    let keys = [
        "Toys/Ball/South",
        "Wheels/Bike/North",
        "Wheels/Bike/South",
        "Wheels/Car/North",
    ];
    let want = |name: &str, w: [Option<f64>; 4]| {
        let pairs: Vec<(&str, Option<f64>)> = keys.iter().copied().zip(w).collect();
        assert_cells(&cells(&d["rows"], 3, col(&d, name)), &pairs, name);
    };
    for name in ["Row by product", "Rank matched"] {
        want(name, [None; 4]);
        let why = d["columns"][col(&d, name)]["reason"].as_str().unwrap_or_default();
        assert!(why.contains("MATCHBY"), "{name}: {why}");
    }
    want("Bike explicit", [None, Some(100.0), Some(50.0), Some(100.0)]);
    want(
        "Bike inferred",
        [Some(50.0), Some(100.0), Some(50.0), Some(100.0)],
    );
    want("Bike in Toys", [None; 4]);
    for name in ["Bike explicit", "Bike inferred", "Bike in Toys"] {
        assert!(
            d["columns"][col(&d, name)].get("reason").is_none(),
            "{name}: {}",
            d["columns"]
        );
    }
}

/// RANK and ROWNUMBER with a reset, at the leaves, the subtotals and the totals of a matrix
/// (Learn's RANK and ROWNUMBER pages: an absolute reset evaluated at or above its level resets
/// for each element; a reset goes with neither ORDERBY nor PARTITIONBY). The engine's ranks
/// without a reset at every level are in `calculations_match_the_engine`.
#[test]
fn rank_and_rownumber_reset_at_the_subtotals() {
    let mut s = shop();
    let m = matrix(&mut s);
    for (name, expr) in [
        ("RowNo HP", "ROWNUMBER(ROWS, HIGHESTPARENT)"),
        ("Rank field", "RANK(SKIP, ROWS, [Category])"),
        (
            "Reset and order",
            "RANK(DENSE, ROWS, ORDERBY([Sum of Amount], DESC), DEFAULT, , , HIGHESTPARENT)",
        ),
        (
            "Reset and partition",
            "ROWNUMBER(ROWS, , , PARTITIONBY([Category]), , LOWESTPARENT)",
        ),
    ] {
        calc(&mut s, &m, name, expr);
    }
    let d = data(&s, &m);
    // the leaves: by product within each category and region (Wheels North: Bike, Car)
    for name in ["RowNo HP", "Rank field"] {
        assert_cells(
            &cells(&d["rows"], 3, col(&d, name)),
            &[
                ("Toys/Ball/South", Some(1.0)),
                ("Wheels/Bike/North", Some(1.0)),
                ("Wheels/Bike/South", Some(1.0)),
                ("Wheels/Car/North", Some(2.0)),
            ],
            name,
        );
        // the category level is the reset's level: every subtotal restarts, and so do the totals
        let mut seen = 0usize;
        for sub in d["subtotals"].as_array().into_iter().flatten() {
            for (k, v) in cells(&sub["data"], 3, col(&d, name)) {
                assert!(approx(&v, 1.0), "{name} at {k} ({sub}): {v}");
                seen += 1;
            }
        }
        assert!(seen >= 6, "{name}: {seen} subtotal cells");
    }
    for name in ["Reset and order", "Reset and partition"] {
        assert_cells(
            &cells(&d["rows"], 3, col(&d, name)),
            &[
                ("Toys/Ball/South", None),
                ("Wheels/Bike/North", None),
                ("Wheels/Bike/South", None),
                ("Wheels/Car/North", None),
            ],
            name,
        );
        let why = d["columns"][col(&d, name)]["reason"].as_str().unwrap_or_default();
        assert!(why.contains("reset"), "{name}: {why}");
    }
}

#[test]
fn a_preview_evaluates_the_calculation_without_changing_the_report() {
    let mut s = shop();
    let t = table(&mut s);
    let before = s.report.clone();
    let revision = s.revision;
    let r = run(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": t, "name": "Running",
               "expression": "RUNNINGSUM([Sum of Amount])", "preview": true}),
    );
    assert_eq!(s.report, before, "a preview changed the report");
    assert_eq!(s.revision, revision, "a preview is a new revision");
    let d = &r["data"];
    assert_eq!(d["status"], "ok", "{d}");
    assert_cells(
        &cells(&d["rows"], 1, col(d, "Running")),
        &[("Ball", Some(50.0)), ("Bike", Some(200.0)), ("Car", Some(500.0))],
        "previewed running sum",
    );
    // an expression that does not bind is refused, still without a change
    let err = fails(
        &mut s,
        "visual.calculation.add",
        json!({"page": "Main", "visual": t, "expression": "RUNNINGSUM([Nope])", "preview": true}),
    );
    assert!(err.contains("Nope"), "{err}");
    // an edit's preview: the new expression's values, the stored one still on the visual
    calc(&mut s, &t, "Running", "RUNNINGSUM([Sum of Amount])");
    let before = s.report.clone();
    let r = run(
        &mut s,
        "visual.calculation.set",
        json!({"page": "Main", "visual": t, "name": "Running",
               "expression": "[Sum of Amount] * 2", "preview": true}),
    );
    assert_eq!(s.report, before, "a preview changed the report");
    let d = &r["data"];
    assert_cells(
        &cells(&d["rows"], 1, col(d, "Running")),
        &[("Ball", Some(100.0)), ("Bike", Some(300.0)), ("Car", Some(600.0))],
        "previewed edit",
    );
    let stored = data(&s, &t);
    assert_cells(
        &cells(&stored["rows"], 1, col(&stored, "Running")),
        &[("Ball", Some(50.0)), ("Bike", Some(200.0)), ("Car", Some(500.0))],
        "the visual after a preview",
    );
}

/// The engine's values for the calculations of tables, matrices and charts with a legend and
/// small multiples (`tests/visual_calculations`, Power BI Desktop 2.160.1151.0 and 2.160.1233.0,
/// docs/dev/dax-oracle.md "Visual calculations"): every cell the visual shows (rows, subtotals,
/// total) agrees with the engine's row of the same members, and a calculation the engine refuses
/// has no value and a reason. The engine also returns its densified cells (member combinations
/// without data) and the levels a collapsed matrix or a chart does not show; the visual has no
/// cell there.
#[test]
fn calculations_match_the_engine() {
    let doc: Value = serde_json::from_str(include_str!("../tests/visual_calculations/expected.json"))
        .unwrap_or_else(|e| panic!("expected.json: {e}"));
    let dir = crate::tempdir::TempDir::new("engine-viscalc-oracle");
    let models = [
        ("shop", include_str!("../tests/visual_calculations/shop.bim")),
        ("trend", include_str!("../tests/visual_calculations/trend.bim")),
        ("resets", include_str!("../tests/visual_calculations/resets.bim")),
    ];
    for (name, text) in models {
        std::fs::write(dir.path().join(format!("{name}.bim")), text).unwrap();
    }
    let mut wrong = Vec::new();
    let (mut agree, mut hidden) = (0usize, 0usize);
    for q in doc["queries"].as_array().into_iter().flatten() {
        let id = q["id"].as_str().unwrap_or_default();
        let model = q["model"].as_str().unwrap_or_default();
        assert!(models.iter().any(|(n, _)| *n == model), "{id}: model {model}");
        let path = dir.path().join(format!("{model}.bim"));
        let mut s = Session::new();
        run(&mut s, "file.open", json!({ "path": path }));
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let v = add_visual(
            &mut s,
            q["visual_type"].as_str().unwrap_or_default(),
            q["fields"].clone(),
        );
        let calcs: Vec<(String, String)> = q["calculations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                (
                    c[0].as_str().unwrap_or_default().into(),
                    c[1].as_str().unwrap_or_default().into(),
                )
            })
            .collect();
        for (n, e) in &calcs {
            calc(&mut s, &v, n, e);
        }
        // a matrix expanded to its leaves, so that the leaf rows' cells under the column total
        // (and every subtotal level the engine recorded) are drawn and compared
        if q["visual_type"] == "pivotTable" {
            for role in ["Rows", "Columns"] {
                let n = q["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|f| f["role"] == role)
                    .count();
                if n > 1 {
                    run(
                        &mut s,
                        "visual.expand",
                        json!({"page": "Main", "visual": v, "role": role, "all": true}),
                    );
                }
            }
        }
        for h in q["hidden"].as_array().into_iter().flatten() {
            run(
                &mut s,
                "visual.calculation.set",
                json!({"page": "Main", "visual": v, "name": h, "hidden": true}),
            );
        }
        let d = data(&s, &v);
        // the engine refused the query: the calculation has no value, and says why
        if q["error"] == true {
            for (n, _) in &calcs {
                let c = &d["columns"][col(&d, n)];
                if c["reason"].as_str().is_none_or(str::is_empty) {
                    wrong.push(format!("{id} {n}: a value, the engine refuses it"));
                } else {
                    agree += 1;
                }
            }
            continue;
        }
        let keys: Vec<String> = q["keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        // our cells by member key: the leaf rows, every subtotal level, the total row (a key
        // field is blank at the levels without it, as in the engine's rows)
        let at: Vec<usize> = keys.iter().map(|k| col(&d, k)).collect();
        let mut ours: std::collections::HashMap<String, Vec<Value>> = Default::default();
        let mut add = |rows: &Value| {
            for r in rows.as_array().into_iter().flatten() {
                let a = r.as_array().cloned().unwrap_or_default();
                let k: Vec<Value> = at
                    .iter()
                    .map(|i| a.get(*i).cloned().unwrap_or(Value::Null))
                    .collect();
                ours.insert(serde_json::to_string(&k).unwrap_or_default(), a);
            }
        };
        add(&d["rows"]);
        for sub in d["subtotals"].as_array().into_iter().flatten() {
            add(&sub["data"]);
        }
        if d["totals"].is_array() {
            add(&json!([d["totals"].clone()]));
        }
        let result = &q["results"][0];
        for row in result["rows"].as_array().into_iter().flatten() {
            let k: Vec<Value> = keys.iter().map(|n| row[format!("__V[{n}]")].clone()).collect();
            let key = serde_json::to_string(&k).unwrap_or_default();
            // the engine's densified cells, and the levels a collapsed matrix does not show
            let Some(cells) = ours.get(&key) else {
                hidden += 1;
                continue;
            };
            for (n, _) in &calcs {
                let want = &row[format!("__V[{n}]")];
                let got = cells.get(col(&d, n)).cloned().unwrap_or(Value::Null);
                let same = match (got.as_f64(), want.as_f64()) {
                    (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0),
                    _ => got == *want,
                };
                if same {
                    agree += 1;
                } else {
                    wrong.push(format!("{id} {key} {n}: {got}, engine {want}"));
                }
            }
        }
    }
    println!("visual calculations oracle: {agree} cells agree, {hidden} engine cells not shown");
    assert!(agree > 200, "only {agree} cells compared");
    assert!(
        wrong.is_empty(),
        "{} cells differ from the engine:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Power BI Desktop 2.160.1233.0 (2026-12-13, `oracle-gen charts`, page Calcs;
/// docs/formats/visual-calculations.md "What Desktop shows"): an error in one cell of a visual
/// calculation (`ERROR` on one row through `IF`), in every cell, or in one cell of a chart puts
/// the whole visual in Desktop's data-retrieval error, its details naming the calculation; a
/// division by zero is a blank cell; a column chart with a legend and a second value (the
/// calculation) shows Desktop's error that its Legend well has too many fields, and draws once
/// the legend is gone. The preview keeps the data and adds the visual's `error`.
#[test]
fn a_calculation_error_or_a_legend_with_two_values_puts_the_visual_in_error() {
    let mut s = shop();
    let kind = |s: &Session, v: &str| visual(s, v)["data"]["error"]["kind"].clone();
    for expr in [
        r#"IF([Product] = "Bike", ERROR("x"), [Sum of Amount])"#,
        r#"ERROR("x")"#,
    ] {
        let t = table(&mut s);
        calc(&mut s, &t, "Broken", expr);
        assert_eq!(
            kind(&s, &t),
            "visual_calculation",
            "{expr}: {}",
            visual(&s, &t)["data"]
        );
        assert_eq!(visual(&s, &t)["data"]["error"]["name"], "Broken");
    }
    let chart = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"},
               {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    calc(
        &mut s,
        &chart,
        "Broken",
        r#"IF([Product] = "Bike", ERROR("x"), [Sum of Amount])"#,
    );
    assert_eq!(kind(&s, &chart), "visual_calculation");
    // a division by zero is blank, not an error
    let t = table(&mut s);
    calc(
        &mut s,
        &t,
        "Ratio",
        r#"DIVIDE([Sum of Amount], IF([Product] = "Bike", 0, 1))"#,
    );
    assert!(kind(&s, &t).is_null(), "{}", visual(&s, &t)["data"]);
    // a legend and a second value
    let legend = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"},
               {"role": "Series", "field": "Sales[Region]"},
               {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    calc(&mut s, &legend, "Running", "RUNNINGSUM([Sum of Amount])");
    assert_eq!(
        kind(&s, &legend),
        "legend_values",
        "{}",
        visual(&s, &legend)["data"]
    );
    let plain = add_visual(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"},
               {"role": "Y", "field": "Sum(Sales[Amount])"}]),
    );
    calc(&mut s, &plain, "Running", "RUNNINGSUM([Sum of Amount])");
    assert!(kind(&s, &plain).is_null(), "{}", visual(&s, &plain)["data"]);
}

/// The data of visual `name` in a snapshot showing at most `rows` rows per visual.
fn limited(s: &Session, name: &str, rows: usize) -> Value {
    let limits = crate::SnapshotLimits {
        data_rows_per_visual: rows,
        ..crate::SnapshotLimits::default()
    };
    let snap = s.snapshot_with(&limits);
    let d = snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == name)
        .map(|v| v["data"].clone())
        .unwrap_or_default();
    assert_eq!(d["status"], "ok", "{d}");
    d
}

#[test]
fn window_functions_walk_a_hundred_thousand_rows() {
    use super::{Calc, Matrix, Split, V};
    // a table's visual matrix (the test build's grouping stops at 50,000 groups): N from 1 to
    // 100,000 in a scrambled row order, V = N × 7919 mod 1000 (every value 0 to 999, repeated)
    const N: usize = 100_000;
    let v_of = |n: usize| ((n * 7919) % 1000) as f64;
    let calcs = [
        ("Running", "RUNNINGSUM([Sum of V])"),
        ("Moving", "MOVINGAVERAGE([Sum of V], 3)"),
        ("Rank", "RANK(DENSE, ORDERBY([Sum of V], DESC))"),
        ("Window", "SUMX(WINDOW(1, ABS, 0, REL), [Sum of V])"),
        ("Wide", "AVERAGEX(WINDOW(-2000, REL, 0, REL), [Sum of V])"),
        ("Count", "COUNTROWS(WINDOW(1, ABS, 0, REL))"),
        ("Before", "LOOKUP([Sum of V], [N], [N] - 1)"),
        ("Least", "MINX(WINDOW(1, ABS, 0, REL), 5 - [Sum of V])"),
        ("Greatest", "CALCULATE(MAX([Sum of V]), WINDOW(1, ABS, 0, REL))"),
        ("Held", "CALCULATE(COUNTA([Sum of V]), WINDOW(1, ABS, 0, REL))"),
        ("Top", "MAXX(WINDOW(1, ABS, 0, REL), [Sum of V])"),
        ("Low", "MINX(WINDOW(-3000, REL, -1500, REL), [Sum of V])"),
        ("Ahead", "MAXX(WINDOW(5, REL, -1, ABS), [Sum of V] * 2)"),
    ];
    let width = 2 + calcs.len();
    let mut names = vec![vec!["N".to_string()], vec!["Sum of V".to_string()]];
    names.extend(calcs.iter().map(|(n, _)| vec![(*n).to_string()]));
    let sp = Split {
        base: bicraft_report::Visual::default(),
        full: bicraft_report::Visual::default(),
        map: (0..width).map(|i| (i < 2).then_some(i)).collect(),
        calcs: calcs
            .iter()
            .enumerate()
            .map(|(k, (name, e))| Calc {
                at: 2 + k,
                name: (*name).to_string(),
                expression: (*e).to_string(),
            })
            .collect(),
        names: names.clone(),
        hidden: vec![false; width],
        roles: vec!["Values".to_string(); width],
    };
    let mut m = Matrix {
        rows: vec![0],
        one_row_level: true,
        names,
        ..Matrix::default()
    };
    let n_at = |i: usize| (i * 7) % N + 1;
    let leaves: Vec<Vec<V>> = (0..N)
        .map(|i| {
            let mut r = vec![V::Blank; width];
            r[0] = V::Num(n_at(i) as f64);
            r[1] = V::Num(v_of(n_at(i)));
            r
        })
        .collect();
    m.add((1, 0, 0), leaves);
    let (results, _) = evaluated(&mut m, &sp.calcs);
    // the reference, computed straightforwardly along N
    let v: Vec<f64> = (1..=N).map(v_of).collect();
    let mut running = Vec::with_capacity(N);
    let mut acc = 0.0;
    for x in &v {
        acc += x;
        running.push(acc);
    }
    let mut most = v.clone();
    for i in 1..N {
        most[i] = most[i].max(most[i - 1]);
    }
    // those of the rows from each one on
    let mut ahead = v.clone();
    for i in (0..N - 1).rev() {
        ahead[i] = ahead[i].max(ahead[i + 1]);
    }
    let least = |lo: usize, hi: usize| v[lo..=hi].iter().copied().fold(f64::INFINITY, f64::min);
    let mut distinct: Vec<u64> = v.iter().map(|x| *x as u64).collect();
    distinct.sort_unstable();
    distinct.dedup();
    let mean = |lo: usize, hi: usize| v[lo..=hi].iter().sum::<f64>() / (hi - lo + 1) as f64;
    let mut got: Vec<Vec<V>> = Vec::new();
    for (k, (name, _)) in calcs.iter().enumerate() {
        match &results[k] {
            Ok(()) => got.push((0..N).map(|r| m.cell((1, 0, 0), r, 2 + k)).collect()),
            Err(why) => panic!("{name}: {why}"),
        }
    }
    let num = |x: &V| match x {
        V::Num(y) => *y,
        // (no row before the first)
        V::Blank => -1.0,
        other => panic!("{other:?}"),
    };
    // a sample of the rows, the last ones along the axis included
    for row in (0..N).step_by(97).chain(N - 50..N) {
        let i = n_at(row) - 1;
        let want = [
            running[i],
            mean(i.saturating_sub(2), i),
            (1 + distinct.iter().filter(|x| **x as f64 > v[i]).count()) as f64,
            running[i],
            mean(i.saturating_sub(2000), i),
            (i + 1) as f64,
            i.checked_sub(1).map_or(-1.0, |i| v[i]),
            5.0 - most[i],
            most[i],
            (i + 1) as f64,
            most[i],
            i.checked_sub(1500)
                .map_or(-1.0, |hi| least(i.saturating_sub(3000), hi)),
            ahead.get(i + 5).map_or(-1.0, |x| x * 2.0),
        ];
        for (k, w) in want.iter().enumerate() {
            let x = num(&got[k][row]);
            assert!(
                (x - w).abs() < 1e-6,
                "{} at N = {}: {x} instead of {w}",
                calcs[k].0,
                i + 1
            );
        }
    }
}

/// The index `LOOKUP` finds its rows with gives the rows that hold the values one by one, for fields of one kind or of several
/// and for values of every kind; where it does not answer, the rows are read.
#[test]
fn rows_looked_up_are_those_that_hold_the_values() {
    use super::{Matrix, V, found, lookup_eq};
    let text = |t: &str| V::Text(t.to_string());
    let texts = vec![
        text("Bike"),
        text("bike"),
        text("2025"),
        text(""),
        text("é"),
        V::Blank,
    ];
    let numbers = vec![
        V::Num(0.0),
        V::Num(-0.0),
        V::Num(2025.0),
        V::Cur(20_250_000),
        V::Date(2025.0),
        V::Blank,
        V::Num(-1.5),
    ];
    let mut mixed = [texts.clone(), numbers.clone()].concat();
    mixed.extend([V::Bool(true), V::Whole(9_007_199_254_740_993), V::Num(f64::NAN)]);
    let mut answered = 0;
    for (field, of_one_kind) in [(&texts, true), (&numbers, true), (&mixed, false)] {
        let mut m = Matrix {
            rows: vec![0, 1],
            names: vec![vec!["A".into()], vec!["B".into()]],
            ..Matrix::default()
        };
        let rows = (0..40).map(|i| vec![field[i % field.len()].clone(), texts[i / 7].clone()]);
        m.add((2, 0, 0), rows.collect());
        let level = &m.levels[&(2, 0, 0)];
        let index = found::Found::of(&m.words, level, &[0, 1]);
        assert_eq!(index.is_some(), of_one_kind);
        let Some(index) = index else { continue };
        for a in &mixed {
            for b in &texts {
                let Some(got) = index.rows(&[(0, a.clone()), (1, b.clone())]) else {
                    continue;
                };
                let holds = |r: usize, f: usize, v: &V| lookup_eq(&m.words.value(level.cell(r, f)), v);
                let want: Vec<u32> = (0..level.len())
                    .filter(|r| holds(*r, 0, a) && holds(*r, 1, b))
                    .map(|r| r as u32)
                    .collect();
                assert_eq!(got, want, "{a:?} {b:?}");
                answered += usize::from(!want.is_empty());
            }
        }
    }
    assert!(answered > 20, "{answered}");
}

#[test]
fn subtotal_levels_hold_the_rows_past_the_row_limit() {
    let mut s = shop();
    let m = matrix(&mut s);
    calc(
        &mut s,
        &m,
        "Cells",
        "COUNTROWS(WINDOW(1, ABS, -1, ABS, ROWS COLUMNS))",
    );
    let d = limited(&s, &m, 1);
    assert_eq!(d["truncated"], true, "{d}");
    // each level's cells, densified: Category × Region 2 × 2, Category 2, Region 2
    let want = |r: u64, c: u64| -> Option<f64> {
        match (r, c) {
            (1, 1) => Some(4.0),
            (1, 0) | (0, 1) => Some(2.0),
            _ => None,
        }
    };
    let at = col(&d, "Cells");
    let mut seen = 0usize;
    for level in d["subtotals"].as_array().into_iter().flatten() {
        let (r, c) = (
            level["rows"].as_u64().unwrap_or(9),
            level["columns"].as_u64().unwrap_or(9),
        );
        let Some(x) = want(r, c) else { continue };
        for row in level["data"].as_array().into_iter().flatten() {
            assert!(
                approx(&row[at], x),
                "level {r}×{c}, {row}: {} cells instead of {x}",
                row[at]
            );
            seen += 1;
        }
    }
    assert!(seen >= 3, "{d}");
}

/// What Power BI Desktop 2.160.1233.0 showed (`tests/visual_calculations/desktop_shown.json`,
/// `cargo xtask oracle-gen settle`, docs/formats/visual-calculations.md "Sort and row limit"):
/// tables and matrices sorted by their measure or by their grouping column, descending, `ORDERBY`
/// of a column with a sort-by column, more rows than the visual's row limit, and `LOOKUP` /
/// `LOOKUPWITHTOTALS` on an expanded matrix with subtotals. Every cell Desktop showed agrees.
#[test]
fn calculations_match_what_desktop_shows() {
    let doc: Value = serde_json::from_str(include_str!("../tests/visual_calculations/desktop_shown.json"))
        .unwrap_or_else(|e| panic!("desktop_shown.json: {e}"));
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Settle"}));
    let mut keys = vec!["Key,Value".to_string()];
    keys.extend((1..=1200).map(|i| format!("K{i:04},{i}")));
    for (name, csv) in [
        ("Reg", doc["tables"]["Reg"].as_str().unwrap().to_string()),
        ("Mon", doc["tables"]["Mon"].as_str().unwrap().to_string()),
        ("Keys", keys.join("\n") + "\n"),
    ] {
        run(
            &mut s,
            "table.import",
            json!({"name": name, "csv": csv, "types": {"Value": "double", "MonthNo": "int64"}}),
        );
    }
    run(
        &mut s,
        "column.set",
        json!({"table": "Mon", "name": "Month", "sort_by_column": "MonthNo"}),
    );
    for (t, n, e) in [
        ("Reg", "Total", "SUM(Reg[Value])"),
        ("Mon", "MTotal", "SUM(Mon[Value])"),
        ("Keys", "KTotal", "SUM(Keys[Value])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": t, "name": n, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut wrong = Vec::new();
    let mut agree = 0usize;
    for q in doc["visuals"].as_array().into_iter().flatten() {
        let id = q["id"].as_str().unwrap_or_default();
        let v = add_visual(
            &mut s,
            q["visual_type"].as_str().unwrap_or_default(),
            q["fields"].clone(),
        );
        if let Some(sort) = q["sort"].as_object() {
            run(
                &mut s,
                "visual.set_sort",
                json!({"page": "Main", "visual": v, "field": sort["field"], "direction": sort["direction"]}),
            );
        }
        let calcs: Vec<String> = q["calculations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                calc(&mut s, &v, c[0].as_str().unwrap(), c[1].as_str().unwrap());
                c[0].as_str().unwrap().to_string()
            })
            .collect();
        if q["expand"] == true {
            run(
                &mut s,
                "visual.expand",
                json!({"page": "Main", "visual": v, "role": "Rows", "all": true}),
            );
        }
        let d = data(&s, &v);
        // our cells by their members: the rows, every subtotal level, the total row
        let mut ours: Vec<Vec<Value>> = d["rows"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r.as_array().cloned())
            .collect();
        for sub in d["subtotals"].as_array().into_iter().flatten() {
            ours.extend(
                sub["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.as_array().cloned()),
            );
        }
        if let Some(t) = d["totals"].as_array() {
            ours.push(t.clone());
        }
        for cell in q["cells"].as_array().into_iter().flatten() {
            let at = cell["at"].as_object().cloned().unwrap_or_default();
            let found = ours.iter().find(|r| {
                at.iter()
                    .all(|(k, want)| r.get(col(&d, k)).cloned().unwrap_or(Value::Null) == *want)
            });
            let Some(row) = found else {
                wrong.push(format!("{id} {at:?}: no such cell"));
                continue;
            };
            for n in &calcs {
                let want = &cell["values"][n.as_str()];
                let got = row.get(col(&d, n)).cloned().unwrap_or(Value::Null);
                let same = match (got.as_f64(), want.as_f64()) {
                    (Some(a), Some(b)) => (a - b).abs() < 1e-9,
                    _ => got == *want,
                };
                if same {
                    agree += 1;
                } else {
                    wrong.push(format!("{id} {at:?} {n}: {got}, Desktop {want}"));
                }
            }
        }
        run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
    }
    assert!(agree > 100, "only {agree} cells compared");
    assert!(
        wrong.is_empty(),
        "{} cells differ from Desktop:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// The calculations `calcs` over `m`, with the evaluator of an empty model.
pub(super) fn evaluated(m: &mut super::Matrix, calcs: &[super::Calc]) -> (super::Results, Vec<bool>) {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Empty"})).unwrap();
    let limits = super::super::PreviewLimits {
        rows_per_visual: 10,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: 1_000,
        fallback_rows: 1_000,
        budget: std::time::Duration::from_secs(3600),
        now: 0.0,
        utc_offset: 0.0,
    };
    let mut st = s.preview.acquire(&s);
    let mut ctx = super::Ctx {
        s: &s,
        st: &mut st,
        model: s.model.as_ref().unwrap(),
        limits: &limits,
    };
    super::calculated::with_evaluator(&mut ctx, |e| super::evaluate(m, calcs, e))
}

/// The running sum and the average of decimal numbers are those of a measure over the same rows, to the last bit: rounded once,
/// not at each cell; over a window as over the first rows.
#[test]
fn sums_of_cells_are_rounded_once() {
    let mut s = Session::new();
    let n = 1_400;
    let of = |i: i64| (i * 7_919 % 1_000) as f64 / 10.0 + if i % 97 == 0 { 1.0e9 } else { 0.0 };
    let rows: Vec<String> = (1..=n).map(|i| format!("{{{i}, {:?}}}", of(i))).collect();
    let m = format!(
        "#table(type table [k = Int64.Type, d = number], {{{}}})",
        rows.join(", ")
    );
    for (id, p) in [
        ("model.new", json!({"name": "Sums"})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let v = add_visual(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "T[k]"}, {"role": "Values", "field": "Sum(T[d])"}]),
    );
    calc(&mut s, &v, "Run", "RUNNINGSUM([Sum of d])");
    calc(&mut s, &v, "Mean", "MOVINGAVERAGE([Sum of d], 1200)");
    let q = "EVALUATE ADDCOLUMNS(T, \"r\", SUMX(FILTER(ALL(T), T[k] <= EARLIER(T[k])), T[d]), \
         \"a\", AVERAGEX(FILTER(ALL(T), T[k] <= EARLIER(T[k]) && T[k] > EARLIER(T[k]) - 1200), T[d])) ORDER BY T[k]";
    let want = run(&mut s, "dax.evaluate", json!({"query": q, "max_rows": 2_000}));
    let page = s.report.as_ref().unwrap().pages[1].name.clone();
    let mut window = |offset: i64| {
        let p = json!({"page": page, "visual": v, "offset": offset, "limit": 1_000});
        run(&mut s, "visual.rows", p)["data"].clone()
    };
    let (got, rest) = (window(0), window(1_000));
    let held = [&got, &rest].map(|w| w["rows"].as_array().unwrap().len() as i64);
    assert_eq!(held.iter().sum::<i64>(), n);
    let (run_at, mean_at) = (col(&got, "Run"), col(&got, "Mean"));
    let mut wrong = Vec::new();
    for (g, w) in got["rows"]
        .as_array()
        .unwrap()
        .iter()
        .chain(rest["rows"].as_array().unwrap())
        .zip(want["results"][0]["rows"].as_array().unwrap())
    {
        for (at, name) in [(run_at, "[r]"), (mean_at, "[a]")] {
            if g[at].as_f64() != w[name].as_f64() {
                wrong.push(format!("{} {name}: {} for {}", g[0], g[at], w[name]));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {n}: {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(5)]
    );
}

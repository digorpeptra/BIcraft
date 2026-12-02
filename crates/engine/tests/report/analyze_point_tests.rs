//! `visual.analyze` (G62) and `visual.explain_anomaly` (G56): on a small synthetic star, the field
//! planted to explain a change, a different distribution or an anomaly ranks first, through the
//! model's relationships; points that cannot be analyzed are refused with a reason.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Product(Key, Color) 1—* Sales(Year, Region, Channel, ProductKey, Amount) with `rows`, and a
/// visual of [Total] by `axis`.
fn star(rows: &str, visual_type: &str, axis: &str) -> (Session, String, String) {
    let mut s = Session::new();
    let product = r#"#table(type table [Key = Int64.Type, Color = text], {{1, "Red"}, {2, "Blue"}})"#;
    let sales = format!(
        "#table(type table [Year = Int64.Type, Region = text, Channel = text, ProductKey = Int64.Type, Amount = number], {{{rows}}})"
    );
    for (id, p) in [
        ("model.new", json!({"name": "Star"})),
        (
            "table.add",
            json!({"name": "Product", "partition": {"source_type": "m", "expression": product}}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Key", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Color", "data_type": "string"}),
        ),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Year", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Channel", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "ProductKey", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[ProductKey]", "to": "Product[Key]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": visual_type, "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": axis}, {"role": "Y", "field": "[Total]"}]}),
    );
    let visual = v["visual"].as_str().unwrap().to_string();
    (s, page, visual)
}

/// The candidates' fields, best first, and their scores.
fn ranking(v: &Value) -> Vec<(String, f64)> {
    v["candidates"]
        .as_array()
        .unwrap_or_else(|| panic!("no candidates: {v}"))
        .iter()
        .map(|c| {
            (
                c["field"].as_str().unwrap().to_string(),
                c["score"].as_f64().unwrap(),
            )
        })
        .collect()
}

/// The North region grows from 2023 to 2024 on both channels and both products; South falls
/// from 2024 to 2025. The other regions stay flat.
const CHANGE: &str = r#"{2023, "North", "Web", 1, 10}, {2023, "North", "Shop", 2, 10},
    {2023, "South", "Web", 1, 10}, {2023, "South", "Shop", 2, 10},
    {2023, "East", "Web", 1, 10}, {2023, "East", "Shop", 2, 10},
    {2024, "North", "Web", 1, 40}, {2024, "North", "Shop", 2, 40},
    {2024, "South", "Web", 1, 10}, {2024, "South", "Shop", 2, 10},
    {2024, "East", "Web", 1, 10}, {2024, "East", "Shop", 2, 10},
    {2025, "North", "Web", 1, 40}, {2025, "North", "Shop", 2, 40},
    {2025, "South", "Web", 1, 2}, {2025, "South", "Shop", 2, 2},
    {2025, "East", "Web", 1, 10}, {2025, "East", "Shop", 2, 10}"#;

#[test]
fn the_planted_field_explains_an_increase_and_a_decrease() {
    let (mut s, page, visual) = star(CHANGE, "lineChart", "Sales[Year]");
    let up = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}]}),
    );
    assert_eq!(up["kind"], "change", "{up}");
    assert_eq!(up["change"]["direction"], "increase", "{up}");
    assert_eq!(up["change"]["previous_point"], 2023, "{up}");
    let r = ranking(&up);
    assert_eq!(r[0].0, "Sales[Region]", "{up}");
    assert_eq!(up["candidates"][0]["member"], "North", "{up}");
    // the related table's column is a candidate, and explains less than the planted field
    let color = r
        .iter()
        .find(|(f, _)| f == "Product[Color]")
        .unwrap_or_else(|| panic!("{up}"));
    assert!(color.1 < r[0].1, "{up}");
    let channel = r
        .iter()
        .find(|(f, _)| f == "Sales[Channel]")
        .unwrap_or_else(|| panic!("{up}"));
    assert!(channel.1 < r[0].1, "{up}");
    // the axis itself is never a candidate
    assert!(r.iter().all(|(f, _)| f != "Sales[Year]"), "{up}");

    let down = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2025}]}),
    );
    assert_eq!(down["change"]["direction"], "decrease", "{down}");
    assert_eq!(ranking(&down)[0].0, "Sales[Region]", "{down}");
    assert_eq!(down["candidates"][0]["member"], "South", "{down}");
    assert!(
        down["candidates"][0]["member_change"].as_f64().unwrap() < 0.0,
        "{down}"
    );

    // the candidates can be named; `top` cuts the list
    let named = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}],
               "fields": ["Product[Color]", "Sales[Region]"], "top": 1}),
    );
    assert_eq!(ranking(&named).len(), 1, "{named}");
    assert_eq!(ranking(&named)[0].0, "Sales[Region]", "{named}");
}

/// North sells only on the web; the other regions sell on both channels, half each. Products
/// are split the same way everywhere.
const DISTRIBUTION: &str = r#"{2024, "North", "Web", 1, 30}, {2024, "North", "Web", 2, 30},
    {2024, "South", "Web", 1, 15}, {2024, "South", "Shop", 2, 15},
    {2024, "East", "Web", 1, 15}, {2024, "East", "Shop", 2, 15}"#;

#[test]
fn the_planted_field_shows_where_the_distribution_differs() {
    let (mut s, page, visual) = star(DISTRIBUTION, "clusteredColumnChart", "Sales[Region]");
    let v = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": "North"}]}),
    );
    assert_eq!(v["kind"], "distribution", "{v}");
    let r = ranking(&v);
    assert_eq!(r[0].0, "Sales[Channel]", "{v}");
    assert_eq!(v["candidates"][0]["member"], "Web", "{v}");
    let top = &v["candidates"][0];
    assert!(
        top["share_at_point"].as_f64() > top["share_elsewhere"].as_f64(),
        "{v}"
    );
    let color = r
        .iter()
        .find(|(f, _)| f == "Product[Color]")
        .unwrap_or_else(|| panic!("{v}"));
    assert!(color.1 < r[0].1, "{v}");
}

#[test]
fn points_that_cannot_be_analyzed_are_refused() {
    let (mut s, page, visual) = star(CHANGE, "lineChart", "Sales[Year]");
    for bad in [
        // the first point has no previous one
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2023}]}),
        // no point
        json!({"page": page, "visual": visual}),
        // a point the visual does not show
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 1999}]}),
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "kind": "nope"}),
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "fields": ["[Total]"]}),
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "top": 0}),
    ] {
        assert!(s.execute("visual.analyze", &bad).is_err(), "{bad}");
    }
    // a change on a categorical axis
    let (mut s, page, visual) = star(DISTRIBUTION, "clusteredColumnChart", "Sales[Region]");
    let e = s
        .execute(
            "visual.analyze",
            &json!({"page": page, "visual": visual, "point": [{"c": 0, "v": "North"}], "kind": "change"}),
        )
        .unwrap_err();
    assert!(e.contains("categorical"), "{e}");
}

/// Twelve years, each region selling 10 on the web (product 1) and 10 in shops (product 2); in
/// year 7 South sells 110 on each: the line's one anomaly, planted in the region.
fn spike() -> String {
    let mut rows = Vec::new();
    for year in 1..=12 {
        for region in ["North", "South", "East"] {
            let amount = if year == 7 && region == "South" { 110 } else { 10 };
            rows.push(format!(r#"{{{year}, "{region}", "Web", 1, {amount}}}"#));
            rows.push(format!(r#"{{{year}, "{region}", "Shop", 2, {amount}}}"#));
        }
    }
    rows.join(", ")
}

/// The spike's line chart of [Total] by year, its anomalies found.
fn anomalous() -> (Session, String, String) {
    let (mut s, page, visual) = star(&spike(), "lineChart", "Sales[Year]");
    run(
        &mut s,
        "visual.analytics",
        json!({"page": page, "visual": visual, "lines": [{"kind": "anomaly_detection"}]}),
    );
    (s, page, visual)
}

#[test]
fn the_planted_field_explains_an_anomaly() {
    let (mut s, page, visual) = anomalous();
    // no point: the anomaly furthest outside its range, the only one here
    let v = run(
        &mut s,
        "visual.explain_anomaly",
        json!({"page": page, "visual": visual}),
    );
    assert_eq!(v["compare"], "expected", "{v}");
    assert_eq!(v["anomaly"]["at"], 7, "{v}");
    assert_eq!(v["anomaly"]["direction"], "above", "{v}");
    assert!(
        v["anomaly"]["value"].as_f64() > v["anomaly"]["high"].as_f64(),
        "{v}"
    );
    assert_eq!(v["anomalies"], json!([7]), "{v}");
    let r = ranking(&v);
    assert_eq!(r[0].0, "Sales[Region]", "{v}");
    assert_eq!(v["candidates"][0]["member"], "South", "{v}");
    assert!(
        v["candidates"][0]["member_deviation"].as_f64().unwrap() > 0.0,
        "{v}"
    );
    for other in ["Sales[Channel]", "Product[Color]"] {
        let o = r
            .iter()
            .find(|(f, _)| f == other)
            .unwrap_or_else(|| panic!("{other}: {v}"));
        assert!(o.1 < r[0].1, "{other} explains less: {v}");
    }
    assert!(r.iter().all(|(f, _)| f != "Sales[Year]"), "{v}");
    assert!(v["estimate"].as_str().unwrap().contains("BIcraft"), "{v}");
    // the clicked anomaly gives the same answer
    let at = run(
        &mut s,
        "visual.explain_anomaly",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 7}]}),
    );
    assert_eq!(ranking(&at), r, "{at}");
    // against the previous point: visual.analyze's change, the same field first
    let prev = run(
        &mut s,
        "visual.explain_anomaly",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 7}], "compare": "previous"}),
    );
    assert_eq!(prev["compare"], "previous", "{prev}");
    assert_eq!(prev["change"]["previous_point"], 6, "{prev}");
    assert_eq!(ranking(&prev)[0].0, "Sales[Region]", "{prev}");
    assert_eq!(prev["anomaly"]["at"], 7, "{prev}");
}

#[test]
fn what_is_not_an_anomaly_is_not_explained() {
    let (mut s, page, visual) = anomalous();
    for bad in [
        // an ordinary point
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 3}]}),
        // a point the visual does not show
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 1999}]}),
        json!({"page": page, "visual": visual, "compare": "nope"}),
        json!({"page": page, "visual": visual, "top": 0}),
        json!({"page": page, "visual": visual, "fields": ["[Total]"]}),
        json!({"page": page, "visual": visual, "extra": 1}),
    ] {
        assert!(s.execute("visual.explain_anomaly", &bad).is_err(), "{bad}");
    }
    let e = s
        .execute(
            "visual.explain_anomaly",
            &json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 3}]}),
        )
        .unwrap_err();
    assert!(e.contains("not an anomaly"), "{e}");
    // a line without anomaly detection
    let (mut s, page, visual) = star(&spike(), "lineChart", "Sales[Year]");
    let e = s
        .execute("visual.explain_anomaly", &json!({"page": page, "visual": visual}))
        .unwrap_err();
    assert!(e.contains("Find anomalies"), "{e}");
}

/// A visual's binding of `role` as text (`Sales[Region]`, `[Total]`).
fn bound(s: &Session, page: &str, visual: &str, role: &str) -> Vec<String> {
    let p = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .find(|p| p.name == page)
        .unwrap();
    let v = p.visuals.iter().find(|v| v.name == visual).unwrap();
    v.fields
        .iter()
        .filter(|b| b.role == role)
        .map(|b| match &b.field {
            bicraft_report::FieldRef::Column { table, column } => format!("{table}[{column}]"),
            bicraft_report::FieldRef::Measure { measure, .. } => format!("[{measure}]"),
            other => format!("{other:?}"),
        })
        .collect()
}

/// G62: other measures are candidates (named, or the visual's other values) and the measure
/// analyzed can be chosen; pairs of the best columns are scored on request.
#[test]
fn measures_and_pairs_are_candidates() {
    let (mut s, page, visual) = star(CHANGE, "lineChart", "Sales[Year]");
    for (name, region) in [("North Sales", "North"), ("East Sales", "East")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name,
                   "expression": format!("CALCULATE(SUM(Sales[Amount]), Sales[Region] = \"{region}\")")}),
        );
    }
    let v = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}],
               "fields": ["[North Sales]", "[East Sales]", "Sales[Channel]"]}),
    );
    let north = v["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["field"] == "[North Sales]")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(north["kind"], "measure", "{v}");
    assert_eq!(north["same_direction"], true, "{v}");
    assert!(north["measure_change"].as_f64().unwrap() > 0.0, "{v}");
    // a measure that did not move is skipped with its reason
    assert!(
        v["skipped"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["field"] == "[East Sales]"),
        "{v}"
    );
    // the measure analyzed can be another one; it cannot explain itself
    let other = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "measure": "[North Sales]"}),
    );
    assert_eq!(other["measure"], "[North Sales]", "{other}");
    assert!(
        other["change"]["current"].as_f64() > other["change"]["previous"].as_f64(),
        "{other}"
    );
    assert!(
        s.execute(
            "visual.analyze",
            &json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}],
                    "measure": "[North Sales]", "fields": ["[North Sales]"]}),
        )
        .is_err()
    );
    // pairs only on request: the planted region with each other column
    let single = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "top": 100}),
    );
    assert!(
        single["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["kind"] != "pair"),
        "{single}"
    );
    let paired = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "pairs": true, "top": 100}),
    );
    let pair = paired["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| {
            c["kind"] == "pair"
                && c["fields"].as_array().unwrap().contains(&json!("Sales[Region]"))
                && c["fields"].as_array().unwrap().contains(&json!("Sales[Channel]"))
        })
        .unwrap_or_else(|| panic!("{paired}"));
    assert!(
        pair["member"].as_array().unwrap().contains(&json!("North")),
        "{pair}"
    );
}

/// Sales(Year, Size, Amount): in 2024 only the largest sizes sell more.
fn sized() -> (Session, String, String) {
    let mut rows = Vec::new();
    for year in [2023, 2024] {
        for i in 1..=10 {
            let amount = if year == 2024 && i >= 9 { 50 } else { 10 };
            rows.push(format!("{{{year}, {i}.5, {amount}}}"));
        }
    }
    let m = format!(
        "#table(type table [Year = Int64.Type, Size = number, Amount = number], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Sized"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Year", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Size", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": "Sales[Year]"}, {"role": "Y", "field": "[Total]"}]}),
    );
    let visual = v["visual"].as_str().unwrap().to_string();
    (s, page, visual)
}

/// G62: a decimal column is cut into equal ranges, each evaluated under its own filter; the range
/// that carries the increase ranks first. `bins: 0` leaves decimal columns out, as before.
#[test]
fn numeric_columns_are_grouped_into_bins() {
    let (mut s, page, visual) = sized();
    let v = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}]}),
    );
    let top = &v["candidates"][0];
    assert_eq!(top["field"], "Sales[Size]", "{v}");
    assert_eq!(top["kind"], "binned", "{v}");
    assert_eq!(top["bins"]["bins"], 5, "{v}");
    let member = top["member"].as_str().unwrap_or_else(|| panic!("{v}"));
    assert!(member.ends_with("10.5"), "the largest range: {v}");
    assert!(top["score"].as_f64().unwrap() > 0.9, "{v}");
    // the measure's own column is no candidate
    assert!(
        v["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["field"] != "Sales[Amount]"),
        "{v}"
    );
    let off = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "bins": 0}),
    );
    assert!(
        off["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["field"] != "Sales[Size]"),
        "{off}"
    );
    for bad in [json!(1), json!(21), json!("5")] {
        assert!(
            s.execute(
                "visual.analyze",
                &json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "bins": bad}),
            )
            .is_err(),
            "{bad}"
        );
    }
}

/// G62: a binned explanation is added as a visual through a bin group column of as many equal
/// ranges, made in the same edit; a second visual reuses the column.
#[test]
fn a_binned_explanation_is_added_with_its_bin_column() {
    let (mut s, page, visual) = sized();
    let columns = |s: &Session| s.model.as_ref().unwrap().table("Sales").unwrap().columns.len();
    let visuals = |s: &Session| s.report.as_ref().unwrap().pages[0].visuals.len();
    let (c0, v0) = (columns(&s), visuals(&s));
    let out = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}]}),
    );
    assert_eq!(out["explanation"]["kind"], "binned", "{out}");
    assert_eq!(out["bin_column"]["column"], "Sales[Size (5 bins)]", "{out}");
    assert_eq!(out["bin_column"]["added"], true, "{out}");
    assert_eq!((columns(&s), visuals(&s)), (c0 + 1, v0 + 1), "{out}");
    let added = out["visual"].as_str().unwrap().to_string();
    assert_eq!(
        bound(&s, &page, &added, "Category"),
        ["Sales[Size (5 bins)]"],
        "{out}"
    );
    assert_eq!(bound(&s, &page, &added, "Series"), ["Sales[Year]"], "{out}");
    // the new visual has data: the bins hold the points' totals
    let snap = s.snapshot_with(&bicraft_engine::SnapshotLimits {
        data_budget_ms: 60_000,
        ..Default::default()
    });
    let data = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == added.as_str())
        .map(|v| v["data"].clone())
        .unwrap();
    assert_eq!(data["status"], "ok", "{data}");
    assert!(data["rows"].as_array().unwrap().len() >= 2, "{data}");
    // one edit: the column and the visual go together
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((columns(&s), visuals(&s)), (c0, v0));
    run(&mut s, "edit.redo", json!({}));
    let again = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "rank": 1}),
    );
    // the bin column is reused (or, itself a candidate now, shown as it is): no new column
    let second = again["visual"].as_str().unwrap().to_string();
    assert_eq!(
        bound(&s, &page, &second, "Category"),
        ["Sales[Size (5 bins)]"],
        "{again}"
    );
    assert_ne!(again["bin_column"]["added"], true, "{again}");
    assert_eq!((columns(&s), visuals(&s)), (c0 + 1, v0 + 2), "{again}");
}

/// G62: the explanation chosen is added to the page as a new visual in one edit: a change as the
/// field by the axis filtered to the two points, a distribution as the axis with the field as a
/// 100% stacked legend.
#[test]
fn the_explanation_is_added_as_a_visual_in_one_edit() {
    let (mut s, page, visual) = star(CHANGE, "lineChart", "Sales[Year]");
    let visuals = |s: &Session| s.report.as_ref().unwrap().pages[0].visuals.len();
    let before = visuals(&s);
    let out = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}]}),
    );
    assert_eq!(visuals(&s), before + 1, "{out}");
    let added = out["visual"].as_str().unwrap().to_string();
    assert_eq!(out["visual_type"], "clusteredColumnChart", "{out}");
    assert_eq!(bound(&s, &page, &added, "Category"), ["Sales[Region]"], "{out}");
    assert_eq!(bound(&s, &page, &added, "Series"), ["Sales[Year]"], "{out}");
    assert_eq!(bound(&s, &page, &added, "Y"), ["[Total]"], "{out}");
    let r = s.report.as_ref().unwrap();
    let v = r.pages[0].visuals.iter().find(|v| v.name == added).unwrap();
    let filters = v.filter_config.as_ref().map(Value::to_string).unwrap_or_default();
    assert!(filters.contains("2023") && filters.contains("2024"), "{filters}");
    // the new visual does not overlap the analyzed one
    let a = &r.pages[0].visuals[0].position;
    let b = &v.position;
    assert!(b.x >= a.x + a.width || b.y >= a.y + a.height, "{out}");
    // one edit
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(visuals(&s), before);
    // another rank, and one the analysis does not have
    let second = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "rank": 2}),
    );
    assert_ne!(second["explanation"]["field"], "Sales[Region]", "{second}");
    assert!(
        s.execute(
            "visual.add_analysis",
            &json!({"page": page, "visual": visual, "point": [{"c": 0, "v": 2024}], "rank": 100}),
        )
        .is_err()
    );
    // a distribution
    let (mut s, page, visual) = star(DISTRIBUTION, "clusteredColumnChart", "Sales[Region]");
    let out = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": visual, "point": [{"c": 0, "v": "North"}]}),
    );
    let added = out["visual"].as_str().unwrap().to_string();
    assert_eq!(out["visual_type"], "hundredPercentStackedColumnChart", "{out}");
    assert_eq!(bound(&s, &page, &added, "Category"), ["Sales[Region]"], "{out}");
    assert_eq!(bound(&s, &page, &added, "Series"), ["Sales[Channel]"], "{out}");
}

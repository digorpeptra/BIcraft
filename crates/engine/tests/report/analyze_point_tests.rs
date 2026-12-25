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

/// A point is the value the engine groups by: in en-US `École` and `école` are two, `EAST` and `East`
/// one (G293).
#[test]
fn a_point_is_told_apart_as_the_engine_groups() {
    let rows = r#"{2024, "École", "Web", 1, 40}, {2024, "école", "Shop", 1, 10},
        {2024, "East", "Web", 1, 15}, {2024, "East", "Shop", 1, 15}"#;
    let (mut s, page, visual) = star(rows, "clusteredColumnChart", "Sales[Region]");
    for (region, value, member) in [
        ("École", 40, Some("Web")),
        ("école", 10, Some("Shop")),
        ("EAST", 30, None),
    ] {
        let v = run(
            &mut s,
            "visual.analyze",
            json!({"page": page, "visual": visual, "point": [{"c": 0, "v": region}],
                   "fields": ["Sales[Channel]"]}),
        );
        assert_eq!(v["value"].as_f64(), Some(f64::from(value)), "{region}: {v}");
        if let Some(m) = member {
            assert_eq!(v["candidates"][0]["member"], m, "{region}: {v}");
        }
    }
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

/// G62: the added visual's filter on a date axis holds exactly the point and the one before it.
#[test]
fn the_added_visual_filters_a_date_axis_to_its_two_points() {
    let (mut s, page, _) = star(CHANGE, "lineChart", "Sales[Year]");
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Day", "data_type": "dateTime", "expression": "DATE(Sales[Year], 7, 14)"}),
    );
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 420, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": "Sales[Day]"}, {"role": "Y", "field": "[Total]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let data = |s: &mut Session, name: &str| {
        let snap = s.snapshot();
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == name)
            .unwrap()["data"]
            .clone()
    };
    // the second day as the viewer sends it
    let day = data(&mut s, &v)["rows"][1][0].clone();
    assert!(day.as_str().unwrap().starts_with("2024-07-14"), "{day}");
    let out = run(
        &mut s,
        "visual.add_analysis",
        json!({"page": page, "visual": v, "point": [{"c": 0, "v": day}], "fields": ["Sales[Region]"]}),
    );
    let d = data(&mut s, out["visual"].as_str().unwrap());
    assert_eq!(d["status"], "ok", "{d}");
    // CHANGE by hand: 20 a region in 2023; in 2024 North 80, the others 20; nothing of 2025
    let mut rows: Vec<(String, String, f64)> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let text = |i: usize| {
                r[i].as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(10)
                    .collect::<String>()
            };
            (text(0), text(1), r[2].as_f64().unwrap())
        })
        .collect();
    rows.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
    let want: Vec<(String, String, f64)> = [
        ("East", "2023-07-14", 20.0),
        ("North", "2023-07-14", 20.0),
        ("South", "2023-07-14", 20.0),
        ("East", "2024-07-14", 20.0),
        ("North", "2024-07-14", 80.0),
        ("South", "2024-07-14", 20.0),
    ]
    .map(|(r, d, x)| (r.to_string(), d.to_string(), x))
    .to_vec();
    assert_eq!(rows, want, "{d}");
}

/// The date `n` days after the first of 2023, by counting the months' days.
fn day_after(n: u32) -> (u32, u32, u32) {
    let (mut y, mut m, mut left) = (2023, 1, n);
    loop {
        let days = match m {
            2 if y % 4 == 0 => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        };
        if left < days {
            return (y, m, left + 1);
        }
        left -= days;
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
}

/// BIcraft's own times on a million synthetic rows (docs/gaps-open.md G56): a line chart of 1,000
/// days with error bars, with anomalies and with a forecast by legend, `visual.analyze` and the
/// key influencers estimate.
#[test]
#[ignore = "measure: cargo test -p bicraft-engine-tests --test report a_million_rows -- --ignored --nocapture"]
fn a_million_rows_are_analyzed_in_seconds() {
    let mut s = Session::new();
    let mut csv = String::from("Id,Day,Region,Channel,Age,Amount\n");
    for i in 0..1_000_000u32 {
        let (y, m, d) = day_after(i % 1000);
        let amount = 10 + i * 17 % 23 + if i % 7 == 3 { 5 } else { 0 } + i % 1000 / 100;
        csv.push_str(&format!(
            "{i},{y}-{m:02}-{d:02},R{},C{},{},{amount}\n",
            i % 7,
            i / 7 % 4,
            18 + u64::from(i) * 31 % 60
        ));
    }
    let t = std::time::Instant::now();
    run(&mut s, "model.new", json!({"name": "Big"}));
    run(&mut s, "table.import", json!({"name": "F", "csv": csv}));
    for (name, e) in [
        ("Total", "SUM(F[Amount])"),
        ("Mean", "AVERAGE(F[Amount])"),
        ("High", "MAX(F[Amount])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "F", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    // as a reader meets them: saved, then opened from the file
    let dir = crate::tempdir::TempDir::new("million-rows");
    let path = dir.path().join("big.pbix");
    let path = path.to_str().unwrap();
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    println!(
        "a million rows built, saved and opened in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let line = |s: &mut Session, legend: bool, lines: Value| {
        let mut fields = vec![
            json!({"role": "Category", "field": "F[Day]"}),
            json!({"role": "Y", "field": "[Mean]"}),
        ];
        if legend {
            fields.push(json!({"role": "Series", "field": "F[Channel]"}));
        }
        let v = run(
            s,
            "visual.add",
            json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 300, "fields": fields}),
        )["visual"]
            .clone();
        run(
            s,
            "visual.analytics",
            json!({"page": page, "visual": v, "lines": lines}),
        );
        let limits = bicraft_engine::SnapshotLimits {
            data_budget_ms: 600_000,
            // the checks of the file read every row: not part of a chart's time
            validate: false,
            ..bicraft_engine::SnapshotLimits::default()
        };
        // the time of this visual alone: the others' data is kept from their own snapshots
        let t = std::time::Instant::now();
        let snap = s.snapshot_with(&limits);
        let d = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == v)
            .unwrap()["data"]
            .clone();
        assert_eq!(d["status"], "ok", "{}", d["reason"]);
        (v, d, t.elapsed().as_secs_f64())
    };
    let (plain, _, a) = line(&mut s, false, json!([]));
    let (_, d, b) = line(&mut s, false, json!([{"kind": "error_bars", "upper": "[High]"}]));
    assert!(d["error_bars"].is_array());
    let (_, d, c) = line(&mut s, false, json!([{"kind": "anomaly_detection"}]));
    assert!(d["anomalies"].is_object());
    let (_, d, e) = line(
        &mut s,
        true,
        json!([{"kind": "forecast", "seasonality": 7, "length": 30}]),
    );
    assert_eq!(
        d["forecast"]["series"].as_array().map(Vec::len),
        Some(4),
        "{}",
        d["analytics_limits"]
    );
    println!(
        "visual data: plain {a:.2} s, error bars {b:.2} s, anomalies {c:.2} s, forecast of 4 series {e:.2} s"
    );
    let t = std::time::Instant::now();
    let r = run(
        &mut s,
        "visual.analyze",
        json!({"page": page, "visual": plain, "point": [{"c": 0, "v": "2024-06-01"}], "measure": "[Total]"}),
    );
    println!(
        "visual.analyze: {:.2} s, {} candidates",
        t.elapsed().as_secs_f64(),
        r["found"]
    );
    let ki = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "keyDriversVisual", "x": 0, "y": 320, "width": 400, "height": 300,
               "fields": [{"role": "Target", "field": "Sum(F[Amount])"}, {"role": "ExplainBy", "field": "F[Region]"},
                          {"role": "ExplainBy", "field": "F[Channel]"}, {"role": "ExplainBy", "field": "F[Age]"}]}),
    )["visual"]
        .clone();
    let t = std::time::Instant::now();
    run(
        &mut s,
        "view.interact",
        json!({"action": "key_influencers", "mode": "estimate"}),
    );
    let snap = s.snapshot_with(&bicraft_engine::SnapshotLimits {
        data_budget_ms: 600_000,
        validate: false,
        ..bicraft_engine::SnapshotLimits::default()
    });
    let e = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == ki)
        .unwrap()["key_influencers"]["estimate"]
        .clone();
    println!(
        "key influencers: {:.2} s, {}",
        t.elapsed().as_secs_f64(),
        e["status"]
    );
}

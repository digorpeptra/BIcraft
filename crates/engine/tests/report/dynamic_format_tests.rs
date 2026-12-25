//! Dynamic format strings on the drawn page (G345): each value of a measure whose format string
//! is a DAX expression is written with the format that expression gives in the value's own
//! context, wherever it shows: tables, matrices, cards, KPIs, data labels, tooltips, titles and
//! the CSV export; under a calculation item, with the item's format. The behaviour is the one
//! learn.microsoft.com/power-bi/create-reports/desktop-dynamic-format-strings describes. Also the
//! labels that do not read on their bars, in what `report.validate` says (G334).

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// k€ under a million, M€ from there.
const BY_SIZE: &str = r##"IF(SELECTEDMEASURE() < 1000000, "#,0, ""k€""", "#,0.0,, ""M€""")"##;

/// Sales(Region, Kind, Unit, Amount) with `[CA]`, formatted by `format`:
///
/// | Region | Kind | Unit | Amount    |
/// |--------|------|------|-----------|
/// | North  | A    | kg   | 250 000   |
/// | North  | B    | kg   | 500 000   |
/// | South  | A    | L    | 2 500 000 |
/// | South  | B    | L    | 100 000   |
fn shop(format: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop", "culture": "en-US"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Region,Kind,Unit,Amount\nNorth,A,kg,250000\nNorth,B,kg,500000\nSouth,A,L,2500000\nSouth,B,L,100000\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "CA", "expression": "SUM(Sales[Amount])",
               "format_string_definition": format}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, kind: &str, fields: Value) -> String {
    let p = json!({"page": page(s), "visual_type": kind, "x": 0, "y": 0, "width": 700, "height": 420,
                   "fields": fields});
    run(s, "visual.add", p)["visual"].as_str().unwrap().to_string()
}

/// The texts drawn on the page.
fn drawn(s: &mut Session) -> Vec<String> {
    let r = run(
        s,
        "report.render",
        json!({"page": 0, "system_fonts": false, "text_dump": true}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().replace('\u{a0}', " "))
        .collect()
}

fn count(texts: &[String], t: &str) -> usize {
    texts.iter().filter(|x| x.as_str() == t).count()
}

/// Every tooltip value of the page.
fn tips(s: &Session) -> Vec<String> {
    let fonts = bicraft_render::FontBook::bundled_only();
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    let opts = bicraft_render::RenderOptions {
        hits: true,
        raw: true,
        ..Default::default()
    };
    let page = bicraft_render::render_page(&s.snapshot(), 0, &assets, &fonts, &opts).unwrap();
    page.hits
        .iter()
        .flat_map(|h| h.tip.iter().map(|(_, v)| v.replace('\u{a0}', " ")))
        .collect()
}

fn data(s: &Session) -> Value {
    s.snapshot()["report"]["pages"][0]["visuals"][0]["data"].clone()
}

#[test]
fn a_tables_cells_and_total_each_have_their_format() {
    let mut s = shop(BY_SIZE);
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "Sales[Kind]"},
               {"role": "Values", "field": "[CA]"}]),
    );
    let t = drawn(&mut s);
    for x in ["250 k€", "500 k€", "2.5 M€", "100 k€", "3.4 M€"] {
        assert_eq!(count(&t, x), 1, "{x} in {t:?}");
    }
    assert!(data(&s).get("formats_reason").is_none());
}

#[test]
fn a_matrixs_subtotals_are_formatted_in_their_own_context() {
    let mut s = shop(BY_SIZE);
    add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Columns", "field": "Sales[Kind]"},
               {"role": "Values", "field": "[CA]"}]),
    );
    let t = drawn(&mut s);
    // cells; North 750 k€ and South 2.6 M€; A 2.8 M€ and B 600 k€; the grand total
    for x in [
        "250 k€", "500 k€", "2.5 M€", "100 k€", "750 k€", "2.6 M€", "2.8 M€", "600 k€", "3.4 M€",
    ] {
        assert_eq!(count(&t, x), 1, "{x} in {t:?}");
    }
}

/// A format read from the rows of the cell: each region has its unit, the whole has none.
#[test]
fn a_format_reads_the_filters_of_its_cell() {
    let mut s = shop(r##""#,0 """ & SELECTEDVALUE(Sales[Unit], "mixed") & """""##);
    let v = add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
    );
    let t = drawn(&mut s);
    for x in ["750,000 kg", "2,600,000 L", "3,350,000 mixed"] {
        assert_eq!(count(&t, x), 1, "{x} in {t:?}");
    }
    // under a filter of the visual, the total is one region's
    let on = page(&s);
    run(
        &mut s,
        "visual.filter",
        json!({"page": on, "visual": v, "field": "Sales[Region]", "in": ["South"]}),
    );
    let t = drawn(&mut s);
    assert_eq!(count(&t, "2,600,000 L"), 2, "{t:?}");
}

/// Cards, a KPI, a gauge and the labels of the charts write a dynamic format as they write the
/// same static one, without display units (Power BI's page asks for None too).
#[test]
fn cards_and_labels_draw_as_with_the_same_static_format() {
    let visuals = [
        ("card", json!([{"role": "Values", "field": "[CA]"}])),
        ("cardVisual", json!([{"role": "Data", "field": "[CA]"}])),
        (
            "multiRowCard",
            json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
        ),
        (
            "kpi",
            json!([{"role": "Indicator", "field": "[CA]"}, {"role": "TrendLine", "field": "Sales[Region]"},
                   {"role": "Goal", "field": "[CA]"}]),
        ),
        ("gauge", json!([{"role": "Y", "field": "[CA]"}])),
        (
            "clusteredColumnChart",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
        ),
        (
            "lineChart",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
        ),
        (
            "funnel",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
        ),
        (
            "waterfallChart",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
        ),
        (
            "treemap",
            json!([{"role": "Group", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
        ),
        (
            "donutChart",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
        ),
    ];
    const F: &str = "\"~\"0.000";
    let mut unlike = Vec::new();
    for (kind, fields) in visuals {
        let mut texts = Vec::new();
        for m in ["dynamic", "static", "none"] {
            let mut s = shop("BLANK()");
            let p = match m {
                "dynamic" => json!({"name": "CA", "format_string_definition": "\"\"\"~\"\"0.000\""}),
                "static" => json!({"name": "CA", "format_string_definition": null, "format_string": F}),
                _ => json!({"name": "CA", "format_string_definition": null}),
            };
            run(&mut s, "measure.set", p);
            let v = add(&mut s, kind, fields.clone());
            let object = match kind {
                "cardVisual" => "value",
                "gauge" => "calloutValue",
                _ => "labels",
            };
            if !matches!(kind, "multiRowCard" | "kpi") {
                let on = page(&s);
                let mut objects =
                    vec![json!({"object": object, "property": "labelDisplayUnits", "value": 1})];
                if !matches!(kind, "card" | "cardVisual" | "gauge") {
                    objects.push(json!({"object": object, "property": "show", "value": true}));
                }
                run(
                    &mut s,
                    "visual.format",
                    json!({"page": on, "visual": v, "objects": objects}),
                );
            }
            let mut t = drawn(&mut s);
            // the axes keep the measure's static format
            t.retain(|x| !x.is_empty());
            texts.push((t, tips(&s)));
        }
        let own = |k: usize| {
            let (t, tip): &(Vec<String>, Vec<String>) = &texts[k];
            let mut x: Vec<String> = t.iter().chain(tip).filter(|x| x.contains('~')).cloned().collect();
            x.sort();
            x.dedup();
            x
        };
        if own(0).is_empty() || own(0).iter().any(|x| !own(1).contains(x)) || !own(2).is_empty() {
            unlike.push(format!("{kind}: {:?} / {:?} / {:?}", texts[0], own(1), own(2)));
        }
    }
    assert!(unlike.is_empty(), "{}", unlike.join("\n"));
}

/// With automatic display units, a card abbreviates the value as for a static format, currency
/// kept.
#[test]
fn a_card_with_automatic_units_keeps_the_currency_of_the_format() {
    let mut s = shop(BY_SIZE);
    add(&mut s, "card", json!([{"role": "Values", "field": "[CA]"}]));
    let t = drawn(&mut s);
    assert!(t.iter().any(|x| x.starts_with("3.") && x.contains('€')), "{t:?}");
}

#[test]
fn tooltips_and_the_csv_file_write_each_values_format() {
    let mut s = shop(BY_SIZE);
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
    );
    let t = tips(&s);
    assert!(
        t.contains(&"750 k€".into()) && t.contains(&"2.6 M€".into()),
        "{t:?}"
    );
    let dir = crate::tempdir::TempDir::new("dynamic-format");
    let out = dir.path().join("out.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"visual": v, "out": out.display().to_string()}),
    );
    let csv = std::fs::read_to_string(&out).unwrap();
    assert!(
        csv.contains("North,750 k€") && csv.contains("South,2.6 M€"),
        "{csv}"
    );
}

/// A legend's series and small multiples find the format of their own point.
#[test]
fn each_point_of_a_split_chart_has_its_format() {
    // (`Rows` is the well of the small multiples)
    for extra in ["Series", "Rows"] {
        let mut s = shop(BY_SIZE);
        add(
            &mut s,
            "clusteredColumnChart",
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": extra, "field": "Sales[Kind]"},
                   {"role": "Y", "field": "[CA]"}]),
        );
        let t = tips(&s);
        for x in ["250 k€", "500 k€", "2.5 M€", "100 k€"] {
            assert_eq!(count(&t, x), 1, "{extra}: {x} in {t:?}");
        }
    }
}

#[test]
fn a_calculation_items_format_applies_to_the_measures_it_changes() {
    let mut s = shop(BY_SIZE);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Rows", "expression": "COUNTROWS(Sales)", "format_string": "0"}),
    );
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "Calc", "column": "Item"}),
    );
    for p in [
        json!({"group": "Calc", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        json!({"group": "Calc", "name": "Share", "expression": "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALL(Sales)))",
               "format_string_expression": "\"0.0%\""}),
        json!({"group": "Calc", "name": "Tenfold", "expression": "SELECTEDMEASURE() * 10",
               "format_string_expression": "SELECTEDMEASUREFORMATSTRING() & \" \"\"x\"\"\""}),
    ] {
        run(&mut s, "calculation_item.add", p);
    }
    add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Columns", "field": "Calc[Item]"},
               {"role": "Values", "field": "[CA]"}, {"role": "Values", "field": "[Rows]"}]),
    );
    let t = drawn(&mut s);
    // North: 750 000 of 3 350 000, two rows of four; the tenfold keeps the format of the
    // measure it multiplies (750 000: k€)
    for x in [
        "750 k€",
        "22.4%",
        "50.0%",
        "7,500 k€ x",
        "20 x",
        "2.6 M€",
        "77.6%",
        "26.0 M€ x",
    ] {
        assert!(count(&t, x) >= 1, "{x} in {t:?}");
    }
}

#[test]
fn functions_of_the_model_and_single_quotes_work_in_a_format() {
    let mut s = shop("BLANK()");
    run(
        &mut s,
        "function.add",
        json!({"name": "BySize", "expression": "(v) => IF(v < 1000000, \"'small'\", \"'large'\")"}),
    );
    run(
        &mut s,
        "measure.set",
        json!({"name": "CA", "format_string_definition": "BySize(SELECTEDMEASURE())"}),
    );
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
    );
    let t = drawn(&mut s);
    assert!(count(&t, "small") == 1 && count(&t, "large") == 2, "{t:?}");
}

#[test]
fn a_format_that_cannot_be_evaluated_is_said() {
    let mut s = shop("BLANK()");
    run(
        &mut s,
        "measure.set",
        json!({"name": "CA", "format_string_definition": "NOSUCHFUNCTION(1)", "force": true}),
    );
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
    );
    let d = data(&s);
    assert!(
        d["formats_reason"].as_str().is_some_and(|r| r.contains("[CA]")),
        "{d}"
    );
    assert_eq!(d["rows"].as_array().map(Vec::len), Some(2));
    let r = run(&mut s, "report.render", json!({"page": 0, "system_fonts": false}));
    let v = &r["pages"][0]["visuals"][0];
    assert_eq!(v["status"], "preview", "{v}");
    assert!(
        v["note"].as_str().is_some_and(|n| n.contains("dynamic format")),
        "{v}"
    );
}

/// A text bound to a measure (here a new card's reference label) has the measure's format.
#[test]
fn a_text_bound_to_a_measure_takes_its_format() {
    let mut s = shop(BY_SIZE);
    let v = add(&mut s, "cardVisual", json!([{"role": "Data", "field": "[CA]"}]));
    let on = page(&s);
    let field =
        json!({"expr": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "CA"}}});
    run(
        &mut s,
        "visual.format",
        json!({"page": on, "visual": v, "objects": [
            {"object": "referenceLabel", "property": "value", "value": field}]}),
    );
    let snap = s.snapshot();
    let label = snap["report"]["pages"][0]["visuals"][0]["format"]["card"]["reference_labels"][0]["value"]
        .as_str()
        .unwrap_or_default()
        .replace('\u{a0}', " ");
    assert_eq!(label, "3.4 M€");
}

/// What a chart writes without a value of the data: its axis takes the format of the whole visual
/// when every value has the same unit, else plain numbers; the total of a waterfall and of a donut is the whole's.
#[test]
fn an_axis_and_the_totals_worked_out_take_the_format_of_the_whole() {
    let unit = r##""#,0 """ & SELECTEDVALUE(Sales[Unit], "mixed") & """""##;
    let fields = json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]);
    // (an axis' display units leave a currency sign, not other text)
    let mut s = shop(r##"IF(SELECTEDVALUE(Sales[Unit]) = "L", "$#,0", "€#,0")"##);
    let v = add(&mut s, "clusteredColumnChart", fields.clone());
    let with = |t: &[String], sign: &str| t.iter().any(|x| x.contains(sign));
    let t = drawn(&mut s);
    assert!(with(&t, "2M") && !with(&t, "$") && !with(&t, "€"), "{t:?}");
    let on = page(&s);
    run(
        &mut s,
        "visual.filter",
        json!({"page": on, "visual": v, "field": "Sales[Region]", "in": ["South"]}),
    );
    let t = drawn(&mut s);
    assert!(with(&t, "$2M"), "{t:?}");

    for (kind, format, want) in [
        (
            "waterfallChart",
            unit,
            ["750,000 kg", "2,600,000 L", "3,350,000 mixed"],
        ),
        // (the total in the hole)
        (
            "donutChart",
            BY_SIZE,
            ["750 k€ (22.39%)", "2.6 M€ (77.61%)", "3.4 M€"],
        ),
    ] {
        let mut s = shop(format);
        let v = add(&mut s, kind, fields.clone());
        let on = page(&s);
        let label =
            |property: &str, value: Value| json!({"object": "labels", "property": property, "value": value});
        run(
            &mut s,
            "visual.format",
            json!({"page": on, "visual": v, "objects": [label("show", json!(true)), label("labelDisplayUnits", json!(1))]}),
        );
        let t = drawn(&mut s);
        for x in want {
            assert_eq!(count(&t, x), 1, "{kind}: {x} in {t:?}");
        }
    }
}

/// Without a dynamic format nothing is added to the data.
#[test]
fn other_measures_carry_no_format() {
    let mut s = shop("BLANK()");
    run(
        &mut s,
        "measure.set",
        json!({"name": "CA", "format_string_definition": null, "format_string": "#,0"}),
    );
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[CA]"}]),
    );
    let d = data(&s);
    assert!(
        d.get("formats").is_none() && d.get("formats_reason").is_none(),
        "{d}"
    );
}

/// Sales by country and product, each country with its currency's format, and an empty report.
fn currencies() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Sales", "columns": ["Country", "Product", "Money", {"name": "Amount", "type": "whole"}],
            "rows": [["Japan", "Bike", "¥#,0", 30], ["Japan", "Helmet", "¥#,0", 5],
                     ["France", "Bike", "#,0.0 €", 20], ["France", "Helmet", "#,0.0 €", 4]]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])",
               "format_string_definition": "SELECTEDVALUE(Sales[Money], \"0 'mixed'\")"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Load", "expression": "SUM(Sales[Amount])",
               "format_string_definition": "IF(SELECTEDMEASURE() >= 24, \"0 'high'\", \"0 'low'\")"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

/// The texts drawn on the page and the note of its last visual.
fn noted(s: &mut Session) -> (Vec<String>, Value) {
    let r = run(
        s,
        "report.render",
        json!({"page": 0, "system_fonts": false, "text_dump": true, "format_culture": "en-US"}),
    );
    let p = &r["pages"][0];
    let texts = p["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().trim().replace('\u{a0}', " "))
        .collect();
    let note = p["visuals"].as_array().unwrap().last().unwrap()["note"].clone();
    (texts, note)
}

fn check(s: &mut Session, what: &str, want: &[&str]) {
    let (texts, note) = noted(s);
    assert_eq!(note, Value::Null, "{what}");
    for w in want {
        assert!(texts.iter().any(|t| t == w), "{what}: no `{w}` in {texts:?}");
    }
}

/// The format expression is evaluated in each value's context, wherever the value is drawn: a
/// card, a table's cells and total, a matrix's cells, subtotals and totals, a chart's labels,
/// whether the expression reads a column or the measure itself.
#[test]
fn a_dynamic_format_is_evaluated_for_every_value_drawn() {
    let country = json!({"role": "Values", "field": "Sales[Country]"});
    let mut s = currencies();
    add(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    check(&mut s, "card", &["59 mixed"]);

    let mut s = currencies();
    add(
        &mut s,
        "tableEx",
        json!([country, {"role": "Values", "field": "[Total]"}, {"role": "Values", "field": "[Load]"}]),
    );
    let table = ["¥35", "24.0 €", "59 mixed", "35 high", "24 high", "59 high"];
    check(&mut s, "table", &table);

    let mut s = currencies();
    add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Product]"}, {"role": "Columns", "field": "Sales[Country]"},
               {"role": "Values", "field": "[Total]"}]),
    );
    let matrix = [
        "¥30", "20.0 €", "50 mixed", "¥5", "4.0 €", "9 mixed", "¥35", "24.0 €", "59 mixed",
    ];
    check(&mut s, "matrix", &matrix);

    for ty in ["clusteredColumnChart", "barChart", "lineChart"] {
        let mut s = currencies();
        let v = add(
            &mut s,
            ty,
            json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Load]"}]),
        );
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [{"object": "labels", "property": "show", "value": true}]}),
        );
        check(&mut s, ty, &["50 high", "9 low"]);
    }
}

/// The format in force under a filter is that context's, and a calculation item's format wins
/// over the measure's.
#[test]
fn a_dynamic_format_follows_filters_and_calculation_items() {
    let mut s = currencies();
    add(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let filter = json!({"page": page, "field": "Sales[Country]", "in": ["Japan"]});
    run(&mut s, "page.filter", filter);
    check(&mut s, "filtered card", &["¥35"]);

    let mut s = currencies();
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "View", "column": "Item"}),
    );
    for (name, dax, format) in [
        ("Now", "SELECTEDMEASURE()", Value::Null),
        ("Twice", "2 * SELECTEDMEASURE()", json!("\"0 'twice'\"")),
    ] {
        let mut item = json!({"group": "View", "name": name, "expression": dax});
        if !format.is_null() {
            item["format_string_expression"] = format;
        }
        run(&mut s, "calculation_item.add", item);
    }
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "View[Item]"}, {"role": "Values", "field": "[Load]"}]),
    );
    check(&mut s, "calculation items", &["59 high", "118 twice"]);
}

/// A format that cannot be evaluated is said in the render's notes, the value still drawn.
#[test]
fn a_dynamic_format_that_fails_is_said() {
    let mut s = currencies();
    let m = s.model.as_mut().unwrap();
    for t in &mut m.tables {
        for x in t.measures.iter_mut().filter(|x| x.name == "Total") {
            x.extra.insert(
                "formatStringDefinition".into(),
                json!({"expression": "ERROR(\"no format\")"}),
            );
        }
    }
    add(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let (texts, note) = noted(&mut s);
    assert!(texts.iter().any(|t| t == "59"), "{texts:?}");
    let note = note.as_str().unwrap_or_default();
    assert!(
        note.starts_with("dynamic format strings:") && note.contains("no format"),
        "{note}"
    );
}

/// `report.validate` warns once for each series whose labels lie inside their bars without 4.5:1
/// of contrast: white on the default theme's blue (3.35:1), not on its navy.
#[test]
fn labels_that_do_not_read_on_their_bars_are_a_warning() {
    let mut s = currencies();
    let v = add(
        &mut s,
        "barChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Series", "field": "Sales[Country]"},
               {"role": "Y", "field": "[Total]"}]),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut faint = |labels: bool| -> Vec<Value> {
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [{"object": "labels", "property": "show", "value": labels}]}),
        );
        let out = run(&mut s, "report.validate", json!({}));
        assert_eq!(out["labels_not_checked"], Value::Null);
        out["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i.get("ratio").is_some())
            .cloned()
            .collect()
    };
    assert_eq!(faint(false), Vec::<Value>::new());
    let found = faint(true);
    let [one] = found.as_slice() else {
        panic!("one warning for one series: {found:?}");
    };
    assert_eq!(
        (&one["severity"], &one["series"]),
        (&json!("warning"), &json!("France")),
        "{one}"
    );
    let ratio = one["ratio"].as_f64().unwrap();
    assert!((1.0..4.5).contains(&ratio), "{one}");
}

/// BIcraft's own visuals write each value with its own format, on the marks and in the tooltips.
#[test]
fn bicrafts_visuals_write_each_value_with_its_own_format() {
    let by_region = |category: &str, value: &str| json!([{"role": category, "field": "Sales[Region]"}, {"role": value, "field": "[CA]"}]);
    // the values of the regions: 750 k€ and 2.6 M€
    let want = ["750 k€", "2.6 M€"];
    for (kind, fields, drawn_too) in [
        ("bicraftCard", by_region("category", "values"), true),
        ("bicraftWaterfallPlus", by_region("category", "values"), true),
        ("bicraftOrgChart", by_region("id", "value"), true),
        ("bicraftMarimekko", by_region("category", "value"), false),
        ("bicraftBullet", by_region("category", "value"), true),
        ("bicraftDumbbell", by_region("category", "end"), true),
        ("bicraftGaugeKpi", by_region("multiples", "value"), true),
    ] {
        let mut s = shop(BY_SIZE);
        let v = add(&mut s, kind, fields);
        // the bullet's labels are off until asked for
        if kind == "bicraftBullet" {
            let page = s.report.as_ref().unwrap().pages[0].name.clone();
            let on = json!([{"object": "labels", "property": "show", "value": true}]);
            run(
                &mut s,
                "visual.format",
                json!({"page": page, "visual": v, "objects": on}),
            );
        }
        let (d, texts, tips) = (data(&s), drawn(&mut s), tips(&s));
        assert!(
            d["formats"].is_object() && d["formats_reason"].is_null(),
            "{kind}: {d}"
        );
        for x in want {
            assert!(
                !drawn_too || texts.iter().any(|t| t.contains(x)),
                "{kind}: {x} in {texts:?}"
            );
            assert!(tips.iter().any(|t| t.contains(x)), "{kind}: {x} in {tips:?}");
        }
    }
}

/// A Line / Area+ label and a Spec visual's text mark, which write numbers without the field's
/// format, take the value's own.
#[test]
fn labels_without_a_format_take_the_values_own() {
    let mut s = shop(BY_SIZE);
    let v = add(
        &mut s,
        "bicraftLineAreaPlus",
        json!([{"role": "axis", "field": "Sales[Region]"}, {"role": "value", "field": "[CA]"}]),
    );
    let page = page(&s);
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": v, "objects": [{"object": "labels", "property": "mode", "value": "all"}]}),
    );
    let t = drawn(&mut s);
    assert!(count(&t, "750 k€") == 1 && count(&t, "2.6 M€") == 1, "{t:?}");
    let mut s = shop(BY_SIZE);
    let v = add(
        &mut s,
        "columnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[CA]"}]),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let spec = json!({"version": 1, "marks": [{"type": "bar", "y": "value"}, {"type": "text", "y": "value", "label": "value"}]});
    run(
        &mut s,
        "visual.set_spec",
        json!({"page": page, "visual": v, "spec": spec}),
    );
    let t = drawn(&mut s);
    assert!(count(&t, "750 k€") == 1 && count(&t, "2.6 M€") == 1, "{t:?}");
}

/// A decomposition tree writes its root and each member with the format of its own context: the
/// members under a selected one, with that one's filter too.
#[test]
fn a_decomposition_trees_nodes_have_their_own_format() {
    let by_place = r##"IF(HASONEVALUE(Sales[Kind]), "#,0 ""in " & SELECTEDVALUE(Sales[Region], "all") & """", IF(SELECTEDMEASURE() < 1000000, "#,0, ""k€""", "#,0.0,, ""M€"""))"##;
    let mut s = shop(by_place);
    let v = add(
        &mut s,
        "decompositionTreeVisual",
        json!([{"role": "Analyze", "field": "[CA]"}, {"role": "ExplainBy", "field": "Sales[Region]"},
               {"role": "ExplainBy", "field": "Sales[Kind]"}]),
    );
    let refs = ["Sales.Region", "Sales.Kind"];
    let levels: Vec<Value> = refs
        .iter()
        .map(|r| json!({"queryRefs": [r], "isPinned": true}))
        .collect();
    let literal = json!({"Literal": {"Value": "'South'"}});
    let report = s.report.as_mut().unwrap();
    let visual = report.pages[0].visuals.iter_mut().find(|x| x.name == v).unwrap();
    visual.visual_extra.insert(
        "expansionStates".into(),
        json!([{"roles": ["ExplainBy"], "levels": levels,
                "root": {"children": [{"identityValues": [literal], "isToggled": true}]}}]),
    );
    let t = drawn(&mut s);
    for x in [
        "3.4 M€",
        "750 k€",
        "2.6 M€",
        "2,500,000 in South",
        "100,000 in South",
    ] {
        assert_eq!(count(&t, x), 1, "{x} in {t:?}");
    }
    assert!(data(&s)["formats_reason"].is_null());
}

/// The expression of a calculation item, not its format string's alone, calls the model's functions.
#[test]
fn a_calculation_items_expression_calls_the_models_functions() {
    let mut s = shop("\"0\"");
    run(
        &mut s,
        "function.add",
        json!({"name": "Half", "expression": "(x) => x / 2"}),
    );
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "View", "column": "Item"}),
    );
    run(
        &mut s,
        "calculation_item.add",
        json!({"group": "View", "name": "Halved", "expression": "Half(SELECTEDMEASURE())"}),
    );
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "View[Item]"}, {"role": "Values", "field": "[CA]"}]),
    );
    let t = drawn(&mut s);
    assert!(count(&t, "1675000") >= 1, "{t:?}");
}

/// BIcraft's own matrix writes each value, subtotals and totals too, with the format of its context,
/// as the built-in one does (G377).
#[test]
fn bicrafts_matrix_writes_its_totals_with_their_own_format() {
    let mut s = currencies();
    let v = add(
        &mut s,
        "bicraftMatrix",
        json!([{"role": "Rows", "field": "Sales[Country]"}, {"role": "Columns", "field": "Sales[Product]"},
               {"role": "Values", "field": "[Total]"}]),
    );
    assert!(!v.is_empty());
    check(
        &mut s,
        "BIcraft Matrix",
        &[
            "¥30", "¥35", "20.0 €", "24.0 €", "50 mixed", "9 mixed", "59 mixed",
        ],
    );
}

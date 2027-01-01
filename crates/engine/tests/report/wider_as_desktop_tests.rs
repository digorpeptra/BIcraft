//! Charts that show a value of a wider group than their rows, or one row for each of deeper groups, beside the
//! figures Power BI Desktop 2.161.851.0 showed on 2026-12-29 (G1180): the line of a combo chart under a click, the
//! "Other" step of a waterfall, the number of a donut, an axis of five levels, a category without a column, a line
//! chart on its secondary axis alone. For a sum, a distinct count, an average and a percentage; in the renderer and
//! in the HTML viewer's page. The rows are ours, made to give the figures read there.

use bicraft_engine::Session;
use bicraft_render::PageImage;
use serde_json::{Value, json};

use crate::wider_tests::{add, alone, answer, by_page, drawn, page, run};

/// The measures: a sum, a distinct count, an average and a percentage.
const MEASURES: [&str; 4] = ["Total", "Products", "Average", "Bikes"];

/// What a mark says, one text a line of its tooltip.
type Tips = Vec<Vec<String>>;

/// A report on `rows`, each the texts of `columns` then an amount.
fn session(columns: &[&str], rows: &[(Vec<String>, f64)]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let row = |(texts, amount): &(Vec<String>, f64)| {
        let texts: Vec<String> = texts.iter().map(|t| format!("\"{t}\"")).collect();
        format!("{{{}, {amount}}}", texts.join(", "))
    };
    let types: Vec<String> = columns.iter().map(|c| format!("{c} = text")).collect();
    let rows: Vec<String> = rows.iter().map(row).collect();
    let m = format!(
        "#table(type table [{}, Amount = number], {{{}}})",
        types.join(", "),
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    let bikes = "CALCULATE(SUM(Sales[Amount]), Sales[Product] = \"P01\")";
    for (name, expression, format) in [
        ("Total", "SUM(Sales[Amount])".to_string(), "0"),
        ("Products", "DISTINCTCOUNT(Sales[Product])".into(), "0"),
        ("Average", "AVERAGE(Sales[Amount])".into(), "0.00"),
        ("Bikes", format!("DIVIDE({bikes}, SUM(Sales[Amount]))"), "0.0%"),
        ("Bike Sales", bikes.into(), "0"),
        ("High", "MAX(Sales[Amount])".into(), "0"),
    ] {
        let p = json!({"table": "Sales", "name": name, "expression": expression, "format_string": format});
        run(&mut s, "measure.add", p);
    }
    run(&mut s, "report.new", json!({"base_theme": "fluent2"}));
    s
}

/// The products sold by quarter and channel, those of Lyon marked: 8, 11, 12 and 10 in all, 2, 2, 3 and 3 in Lyon.
fn quarters() -> Session {
    let sold: [(&str, &str, &[u32], &[u32]); 12] = [
        ("Q1", "Phone", &[1, 2, 3], &[1]),
        ("Q1", "Store", &[4, 5], &[4]),
        ("Q1", "Web", &[6, 7, 8], &[]),
        ("Q2", "Phone", &[1, 2, 3], &[1]),
        ("Q2", "Store", &[4, 5, 6, 7, 8], &[5]),
        ("Q2", "Web", &[5, 6, 7, 8, 9, 10, 11], &[5]),
        ("Q3", "Phone", &[1, 2, 3, 4, 5, 6, 7], &[1, 2]),
        ("Q3", "Store", &[3, 4, 5, 6, 7, 8, 9, 10], &[]),
        ("Q3", "Web", &[10, 11, 12], &[12]),
        ("Q4", "Phone", &[1, 2, 3, 4], &[1]),
        ("Q4", "Store", &[4, 5, 6, 7, 8], &[5]),
        ("Q4", "Web", &[8, 9, 10], &[9]),
    ];
    let mut rows = Vec::new();
    for (quarter, channel, products, lyon) in sold {
        for p in products {
            let city = match lyon.contains(p) {
                true => "Lyon",
                false => ["Berlin", "Oslo"][(p % 2) as usize],
            };
            let site = ["North", "South"][(p / 2 % 2) as usize];
            let texts = [quarter, channel, city, site].map(String::from).to_vec();
            let texts = texts.into_iter().chain([format!("P{p:02}")]).collect();
            rows.push((texts, f64::from(3 + p * 7 % 19)));
        }
    }
    session(&["Quarter", "Channel", "City", "Site", "Product"], &rows)
}

fn words(measure: &str, x: &Value) -> String {
    let x = x.as_f64().unwrap_or_else(|| panic!("{measure}: {x}"));
    match measure {
        // (halves away from zero)
        "Average" => format!("{:.2}", (x * 100.0).round() / 100.0),
        "Bikes" => format!("{:.1}%", (x * 1000.0).round() / 10.0),
        _ => format!("{x:.0}"),
    }
}

/// The engine's rows of `query`: their members, then the value of `measure` in words; none of a blank one.
fn asked(s: &mut Session, query: &str, measure: &str) -> Tips {
    let mut out = Vec::new();
    for r in answer(s, query) {
        let (value, members) = r.split_last().unwrap();
        if !value.is_null() {
            let mut t: Vec<String> = members.iter().map(|x| x.as_str().unwrap().to_string()).collect();
            t.push(words(measure, value));
            out.push(t);
        }
    }
    out.sort();
    out
}

/// What the marks of the visual of `snap` say in the renderer, then in the HTML viewer's page (without node, the renderer
/// alone), the marks that `is` one kept.
fn said(snap: &Value, kind: &str, is: &dyn Fn(&[String]) -> bool) -> Vec<(&'static str, Tips)> {
    let of_hits = |img: &PageImage| -> Tips {
        let tips = img.hits.iter().map(|h| {
            let rows = h.tip.iter().map(|(_, x)| x.clone());
            h.tip_head.iter().cloned().chain(rows).collect()
        });
        tips.collect()
    };
    let mut out = vec![("renderer", of_hits(&drawn(snap)))];
    if let Some(p) = by_page(snap, kind) {
        let tips = p["tips"].as_array().unwrap_or_else(|| panic!("{p}")).iter();
        let says = |t: &Value| {
            let says = t["says"].as_array().unwrap().iter();
            says.map(|x| x.as_str().unwrap().to_string()).collect()
        };
        out.push(("page", tips.map(says).collect()));
    }
    for (_, tips) in &mut out {
        tips.retain(|t| !t.is_empty() && is(t));
        tips.sort();
        tips.dedup();
    }
    out
}

fn click(s: &mut Session, visual: &str, member: &str) {
    let p = json!({"action": "select", "page": page(s), "visual": visual, "point": [{"c": 0, "v": member}]});
    run(s, "view.interact", p);
}

/// Sets a slicer, a role or nothing over the whole page; the same as a DAX table filter.
fn filtered(s: &mut Session, which: &str) -> &'static str {
    match which {
        "a slicer" => {
            let slicer = add(s, "slicer", &[("Values", "Sales[Site]")]);
            let p = json!({"action": "slicer_toggle", "page": page(s), "visual": slicer, "value": "North"});
            run(s, "view.interact", p);
            "TREATAS({\"North\"}, Sales[Site])"
        }
        "a role" => {
            run(s, "role.add", json!({"name": "South"}));
            let p =
                json!({"role": "South", "table": "Sales", "filter_expression": "Sales[Site] = \"South\""});
            run(s, "role.set_filter", p);
            run(
                s,
                "view.interact",
                json!({"action": "view_as", "roles": ["South"], "user": null}),
            );
            "TREATAS({\"South\"}, Sales[Site])"
        }
        _ => "ALL(Sales[Site])",
    }
}

fn differ(what: &str, got: Vec<(&'static str, Tips)>, want: &Tips, wrong: &mut Vec<String>) {
    for (surface, got) in got {
        if got != *want {
            wrong.push(format!("{what}, {surface}: {got:?}, not {want:?}"));
        }
    }
}

/// Point 6. Under a click in another visual the line of a combo with a legend goes through the values lit, alone in
/// its tooltip; the next click takes its own, and without a click the line is whole again.
#[test]
fn the_line_of_a_combo_with_a_legend_goes_through_the_values_lit() {
    let mut wrong = Vec::new();
    for (ty, kind) in [
        ("lineStackedColumnComboChart", "comboS"),
        ("lineClusteredColumnComboChart", "combo"),
    ] {
        for measure in MEASURES {
            for which in ["none", "a slicer", "a role"] {
                let mut s = quarters();
                let field = format!("[{measure}]");
                let fields = [
                    ("Category", "Sales[Quarter]"),
                    ("Series", "Sales[Channel]"),
                    ("Y", "[High]"),
                    ("Y2", &field),
                ];
                let v = add(&mut s, ty, &fields);
                let cities = add(
                    &mut s,
                    "barChart",
                    &[("Category", "Sales[City]"), ("Y", "[Total]")],
                );
                let filter = filtered(&mut s, which);
                // (Oslo again: the click is taken back)
                for (city, lit) in [("Lyon", "Lyon"), ("Oslo", "Oslo"), ("Oslo", "")] {
                    click(&mut s, &cities, city);
                    let of = match lit {
                        "" => "ALL(Sales[City])".to_string(),
                        lit => format!("TREATAS({{\"{lit}\"}}, Sales[City])"),
                    };
                    let query = format!(
                        "EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], {filter}, {of}, \"v\", [{measure}])"
                    );
                    let want = asked(&mut s, &query, measure);
                    if (measure, which, lit) == ("Products", "none", "Lyon") {
                        let figures: Vec<&str> = want.iter().map(|t| t[1].as_str()).collect();
                        assert_eq!(figures, ["2", "2", "3", "3"]);
                    }
                    if (measure, which, lit) == ("Products", "none", "") {
                        let figures: Vec<&str> = want.iter().map(|t| t[1].as_str()).collect();
                        assert_eq!(figures, ["8", "11", "12", "10"]);
                    }
                    let line =
                        |t: &[String]| !t.iter().any(|x| ["Phone", "Store", "Web"].contains(&x.as_str()));
                    let what = format!("{ty} of [{measure}] under {which}, lit by {lit:?}");
                    differ(&what, said(&alone(&s, &v), kind, &line), &want, &mut wrong);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A window of a chart's categories (`visual.rows`) has the lit part of its rows as the snapshot has it, its
/// columns' and its line's, sorted by the category or by the value.
#[test]
fn a_window_of_a_chart_keeps_the_part_lit() {
    for by_value in [false, true] {
        let mut s = quarters();
        let fields = [
            ("Category", "Sales[Quarter]"),
            ("Series", "Sales[Channel]"),
            ("Y", "[High]"),
            ("Y2", "[Products]"),
        ];
        let v = add(&mut s, "lineStackedColumnComboChart", &fields);
        if by_value {
            let p = json!({"page": page(&s), "visual": v, "field": "[High]", "direction": "desc"});
            run(&mut s, "visual.set_sort", p);
        }
        let cities = add(
            &mut s,
            "barChart",
            &[("Category", "Sales[City]"), ("Y", "[Total]")],
        );
        click(&mut s, &cities, "Lyon");
        let whole = alone(&s, &v)["report"]["pages"][0]["visuals"][0]["data"].clone();
        let p = json!({"page": page(&s), "visual": v, "offset": 1, "limit": 2});
        let window = run(&mut s, "visual.rows", p)["data"].clone();
        let lit = |d: &Value| -> Vec<(Value, Value)> {
            let list = |k: &str| d[k].as_array().cloned().unwrap_or_default();
            list("rows").into_iter().zip(list("highlights")).collect()
        };
        let (all, got) = (lit(&whole), lit(&window));
        assert!(!got.is_empty() && got.len() < all.len(), "{window}");
        assert!(got.iter().all(|r| all.contains(r)), "{got:?}, not of {all:?}");
        assert!(
            got.iter()
                .any(|(_, h)| h.as_array().is_some_and(|h| h.iter().any(|x| !x.is_null())))
        );
        let line = |d: &Value| d["line_highlights"].as_array().cloned().unwrap_or_default();
        assert_eq!(line(&window).len(), 2, "{window}");
        assert!(line(&window).iter().all(|r| line(&whole).contains(r)));
    }
}

/// The same in small multiples, and where the lit rows have no column: the line has its value there.
#[test]
fn the_lit_line_has_its_values_in_multiples_and_without_a_lit_column() {
    let mut wrong = Vec::new();
    for measure in MEASURES {
        for multiples in [false, true] {
            let mut s = quarters();
            let field = format!("[{measure}]");
            let mut fields = vec![
                ("Category", "Sales[Quarter]"),
                ("Series", "Sales[Channel]"),
                ("Y", "[Bike Sales]"),
                ("Y2", &field),
            ];
            let mut by = "Sales[Quarter]".to_string();
            if multiples {
                (fields[2].1, by) = ("[High]", "Sales[Site], Sales[Quarter]".into());
                fields.push(("Rows", "Sales[Site]"));
            }
            let v = add(&mut s, "lineClusteredColumnComboChart", &fields);
            let cities = add(
                &mut s,
                "barChart",
                &[("Category", "Sales[City]"), ("Y", "[Total]")],
            );
            // (no bike is sold in Berlin)
            click(&mut s, &cities, "Berlin");
            let query = format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{\"Berlin\"}}, Sales[City]), \"v\", [{measure}])"
            );
            let mut want = asked(&mut s, &query, measure);
            assert!(want.len() >= 4 || measure == "Bikes", "{want:?}");
            for t in want.iter_mut().filter(|_| multiples) {
                t.remove(0);
            }
            want.sort();
            want.dedup();
            let line = |t: &[String]| !t.iter().any(|x| ["Phone", "Store", "Web"].contains(&x.as_str()));
            // (a panel's tooltip may name the panel)
            let mut got = said(&alone(&s, &v), "combo", &line);
            for (_, tips) in got.iter_mut().filter(|_| multiples) {
                for t in tips.iter_mut() {
                    t.retain(|x| !["North", "South"].contains(&x.as_str()));
                }
                tips.sort();
                tips.dedup();
            }
            let what = format!("[{measure}], multiples: {multiples}");
            differ(&what, got, &want, &mut wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The texts of the visual of `snap` of the size of a donut's number, in the renderer and in the page.
fn holes(snap: &Value) -> Vec<(&'static str, Vec<String>)> {
    let texts = drawn(snap).texts;
    let texts = texts.iter().filter(|t| (t.size - 28.0).abs() < 0.5);
    let mut out = vec![("renderer", texts.map(|t| t.text.clone()).collect())];
    if let Some(p) = by_page(snap, "donut") {
        let spans = p["spans"].as_array().unwrap().iter();
        let large = spans.filter(|t| (t["px"].as_f64().unwrap_or(0.0) - 28.0).abs() < 0.5);
        out.push((
            "page",
            large.map(|t| t["text"].as_str().unwrap().to_string()).collect(),
        ));
    }
    out
}

/// Point 3. The number of a donut of several values without a category is the first one.
#[test]
fn the_number_of_a_donut_of_several_values_is_the_first() {
    // 14 products, of 62 sales in 18 cities
    let rows: Vec<(Vec<String>, f64)> = (0..62u32)
        .map(|i| {
            (
                vec![format!("P{:02}", i % 14 + 1), format!("C{:02}", i % 18)],
                f64::from(i % 9 + 4),
            )
        })
        .collect();
    let mut s = session(&["Product", "City"], &rows);
    for (name, expression) in [
        ("Sales Count", "COUNTROWS(Sales)"),
        ("Cities", "DISTINCTCOUNT(Sales[City])"),
    ] {
        let p = json!({"table": "Sales", "name": name, "expression": expression, "format_string": "0"});
        run(&mut s, "measure.add", p);
    }
    let mut wrong = Vec::new();
    let mut cases = vec![
        (vec!["Products", "Average", "Bikes"], Some("14")),
        (vec!["Sales Count", "Cities"], Some("62")),
    ];
    for first in ["Average", "Bikes", "Total"] {
        cases.push((vec![first, "Products"], None));
    }
    for (values, desktop) in cases {
        let fields: Vec<String> = values.iter().map(|m| format!("[{m}]")).collect();
        let fields: Vec<(&str, &str)> = fields.iter().map(|f| ("Y", f.as_str())).collect();
        let v = add(&mut s, "donutChart", &fields);
        let row = answer(
            &mut s,
            &format!("EVALUATE ROW(\"v\", CALCULATE([{}]))", values[0]),
        );
        let want = words(values[0], &row[0][0]);
        assert!(desktop.is_none_or(|d| d == want), "{want}");
        for (surface, got) in holes(&alone(&s, &v)) {
            if got != [want.clone()] {
                wrong.push(format!("{values:?}, {surface}: {got:?}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Point 2. The number of a donut with a negative slice, which is not drawn, is the measure over everything: 360, where
/// the slices are 506.
#[test]
fn the_number_of_a_donut_counts_a_negative_slice() {
    let row = |city: &str, product: &str, x: f64| (vec![product.to_string(), city.to_string()], x);
    let rows = [
        row("Berlin", "P01", 100.0),
        row("Berlin", "P02", 200.0),
        row("Lyon", "P02", 206.0),
        row("Oslo", "P03", -145.9),
    ];
    let mut wrong = Vec::new();
    for measure in MEASURES {
        let mut s = session(&["Product", "City"], &rows);
        let field = format!("[{measure}]");
        let v = add(
            &mut s,
            "donutChart",
            &[("Category", "Sales[City]"), ("Y", &field)],
        );
        let whole = answer(&mut s, &format!("EVALUATE ROW(\"v\", CALCULATE([{measure}]))"));
        let want = words(measure, &whole[0][0]);
        assert!(measure != "Total" || want == "360", "{want}");
        for (surface, got) in holes(&alone(&s, &v)) {
            if got != [want.clone()] {
                wrong.push(format!("[{measure}], {surface}: {got:?}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Point 1. Two items kept: "Other" takes the rest, so the steps end where the next column does; of equal changes the
/// first in the order of the field is kept (Bern, not Oslo, whose rows come first).
#[test]
fn the_other_step_of_a_waterfall_ends_at_the_next_column() {
    let sold: [(&str, &str, &[u32]); 7] = [
        ("Q1", "Oslo", &[1]),
        ("Q1", "Berlin", &[1]),
        ("Q1", "Lyon", &[1, 2, 3, 4, 5, 6, 7, 8]),
        ("Q2", "Oslo", &[1, 2, 3]),
        ("Q2", "Berlin", &[4, 5, 6, 7]),
        ("Q2", "Bern", &[8, 9]),
        ("Q2", "Lyon", &[1, 2, 3, 4, 5, 10, 11]),
    ];
    let mut rows = Vec::new();
    for (quarter, city, products) in sold {
        for p in products {
            let texts = vec![quarter.to_string(), city.to_string(), format!("P{p:02}")];
            rows.push((texts, f64::from(3 + p * 7 % 19)));
        }
    }
    let mut wrong = Vec::new();
    for measure in MEASURES {
        let mut s = session(&["Quarter", "City", "Product"], &rows);
        let field = format!("[{measure}]");
        let fields = [
            ("Category", "Sales[Quarter]"),
            ("Breakdown", "Sales[City]"),
            ("Y", &field),
        ];
        let v = add(&mut s, "waterfallChart", &fields);
        let two = json!([{"object": "breakdown", "property": "maxBreakdowns", "value": {"literal": "2L"}}]);
        let p = json!({"page": page(&s), "visual": v, "objects": two});
        run(&mut s, "visual.format", p);
        // the changes of the items, blank as 0, from the engine
        let value = |s: &mut Session, quarter: &str, city: Option<&str>| {
            let city = city.map_or(String::new(), |c| format!(", Sales[City] = \"{c}\""));
            let query =
                format!("EVALUATE ROW(\"v\", CALCULATE([{measure}], Sales[Quarter] = \"{quarter}\"{city}))");
            answer(s, &query)[0][0].as_f64().unwrap_or(0.0)
        };
        let mut changes: Vec<(&str, f64)> = Vec::new();
        for city in ["Berlin", "Bern", "Lyon", "Oslo"] {
            changes.push((
                city,
                value(&mut s, "Q2", Some(city)) - value(&mut s, "Q1", Some(city)),
            ));
        }
        changes.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        changes.truncate(2);
        let whole = value(&mut s, "Q2", None) - value(&mut s, "Q1", None);
        changes.push(("Other", whole - changes[0].1 - changes[1].1));
        let mut want: Tips = changes
            .iter()
            .map(|(name, x)| vec!["Q2".into(), name.to_string(), words(measure, &json!(x))])
            .collect();
        want.sort();
        if measure == "Products" {
            let desktop = [["Q2", "Berlin", "3"], ["Q2", "Bern", "2"], ["Q2", "Other", "-2"]];
            assert_eq!(want, desktop);
        }
        let steps = |t: &[String]| t.len() == 3;
        differ(
            &format!("[{measure}]"),
            said(&alone(&s, &v), "waterfall", &steps),
            &want,
            &mut wrong,
        );
        // a window of the steps counts them alike: two columns and three steps
        let p = json!({"page": page(&s), "visual": v, "offset": 0, "limit": 100});
        let window = run(&mut s, "visual.rows", p);
        let all = window["data"]["categories"]["steps"]["all"].clone();
        if all != json!(5) {
            wrong.push(format!("[{measure}], steps of a window: {all}, not 5"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Point 7. An axis of five levels shown at once has a mark for each member of the fifth.
#[test]
fn an_axis_of_five_levels_has_a_mark_for_each_member_of_the_last() {
    let mut rows = Vec::new();
    for (city, kind, products, amount) in [
        ("Lyon", "Bike", 1..2u32, 3.0),
        ("Lyon", "Gear", 2..5, 21.0),
        ("Oslo", "Bike", 1..2, 8.0),
        ("Oslo", "Gear", 1..3, 8.0),
    ] {
        for p in products {
            let texts = ["2026", "Q1", "France", city, kind].map(String::from);
            rows.push((texts.into_iter().chain([format!("P{p:02}")]).collect(), amount));
        }
    }
    let levels = ["Year", "Quarter", "Country", "City", "Kind"];
    let columns: Vec<&str> = levels.iter().copied().chain(["Product"]).collect();
    let mut wrong = Vec::new();
    for (ty, kind) in [("clusteredColumnChart", "col"), ("lineChart", "line")] {
        for measure in MEASURES {
            let mut s = session(&columns, &rows);
            let field = format!("[{measure}]");
            let by: Vec<String> = levels.iter().map(|l| format!("Sales[{l}]")).collect();
            let mut fields: Vec<(&str, &str)> = by.iter().map(|f| ("Category", f.as_str())).collect();
            fields.push(("Y", &field));
            let v = add(&mut s, ty, &fields);
            for _ in 1..levels.len() {
                let p = json!({"action": "drill_expand", "page": page(&s), "visual": v});
                run(&mut s, "view.interact", p);
            }
            let query = format!("EVALUATE SUMMARIZECOLUMNS({}, \"v\", [{measure}])", by.join(", "));
            let mut want: Tips = Vec::new();
            for t in asked(&mut s, &query, measure) {
                want.push(vec![t[..5].join(" "), t[5].clone()]);
            }
            want.sort();
            assert_eq!(want.len(), if measure == "Bikes" { 3 } else { 4 }, "{want:?}");
            if measure == "Products" {
                let lyon: Vec<&str> = want[..2].iter().map(|t| t[1].as_str()).collect();
                assert_eq!(lyon, ["1", "3"]);
            }
            let mut got = said(&alone(&s, &v), kind, &|t| t.len() == 2);
            for (_, tips) in &mut got {
                tips.retain(|t| !t[1].contains("Blank"));
            }
            differ(&format!("{ty} of [{measure}]"), got, &want, &mut wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Point 5. A category whose line has a value and whose columns have none is on the axis without a legend, not with one,
/// in the drawing as in the rows of the visual.
#[test]
fn a_category_without_a_column_is_on_the_axis_without_a_legend_alone() {
    let sold: [(&str, &str, &[u32]); 5] = [
        ("Q1", "Web", &[1, 2]),
        ("Q2", "Phone", &[1, 3, 4]),
        ("Q2", "Web", &[2, 5]),
        ("Q3", "Web", &[2, 3, 4]),
        ("Q4", "Phone", &[1, 6]),
    ];
    let mut rows = Vec::new();
    for (quarter, channel, products) in sold {
        for p in products {
            let texts = vec![quarter.to_string(), channel.to_string(), format!("P{p:02}")];
            rows.push((texts, f64::from(3 + p * 7 % 19)));
        }
    }
    let mut wrong = Vec::new();
    for measure in MEASURES {
        for legend in [false, true] {
            let mut s = session(&["Quarter", "Channel", "Product"], &rows);
            let field = format!("[{measure}]");
            let mut fields = vec![
                ("Category", "Sales[Quarter]"),
                ("Y", "[Bike Sales]"),
                ("Y2", &field),
            ];
            if legend {
                fields.push(("Series", "Sales[Channel]"));
            }
            let v = add(&mut s, "lineStackedColumnComboChart", &fields);
            let query = format!("EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], \"v\", [{measure}])");
            let mut want = asked(&mut s, &query, measure);
            want.retain(|t| !(legend && t[0] == "Q3"));
            // (the columns' value has another name, and with a legend one text more)
            let columns = asked(
                &mut s,
                "EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], \"v\", [Bike Sales])",
                "Bike Sales",
            );
            if !legend {
                want.extend(columns);
                want.sort();
                want.dedup();
            }
            let what = format!("[{measure}], legend: {legend}");
            let snap = alone(&s, &v);
            let point = |t: &[String]| t.len() == 2 && !t[1].contains("Blank");
            differ(&what, said(&snap, "comboS", &point), &want, &mut wrong);
            let p = json!({"page": page(&s), "visual": v, "offset": 0, "limit": 100});
            let window = run(&mut s, "visual.rows", p)["data"]["rows"].clone();
            let here = &snap["report"]["pages"][0]["visuals"][0]["data"]["rows"];
            for (surface, rows) in [("snapshot", here), ("window", &window)] {
                let third = rows.as_array().unwrap().iter().any(|r| r[0] == "Q3");
                // (a percentage of no bike is blank: without a column nor a point there is no row)
                if third != (!legend && measure != "Bikes") {
                    wrong.push(format!("{what}, rows of the {surface}: {rows}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Point 4. A line chart with a legend and its values on the secondary axis alone draws a line for each member of
/// the legend, its axis on the right.
#[test]
fn a_line_chart_on_its_second_axis_alone_has_a_line_for_each_member_of_the_legend() {
    let mut wrong = Vec::new();
    for measure in MEASURES {
        let mut s = quarters();
        let field = format!("[{measure}]");
        let fields = [
            ("Category", "Sales[Quarter]"),
            ("Series", "Sales[Channel]"),
            ("Y2", field.as_str()),
        ];
        let v = add(&mut s, "lineChart", &fields);
        let query = format!("EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], Sales[Channel], \"v\", [{measure}])");
        let want = asked(&mut s, &query, measure);
        if measure == "Products" {
            let figures: Vec<&str> = want.iter().map(|t| t[2].as_str()).collect();
            assert_eq!(
                figures,
                ["3", "2", "3", "3", "5", "7", "7", "8", "3", "4", "5", "3"]
            );
        }
        let snap = alone(&s, &v);
        let what = format!("[{measure}]");
        differ(&what, said(&snap, "line", &|t| !t.is_empty()), &want, &mut wrong);
        // the ticks: right of every quarter's name
        let texts = drawn(&snap).texts;
        let x_of = |is: &dyn Fn(&str) -> bool| -> Vec<f32> {
            texts.iter().filter(|t| is(&t.text)).map(|t| t.x).collect()
        };
        let quarters = x_of(&|t| t.starts_with('Q'));
        let ticks = x_of(&|t| t.starts_with(|c: char| c.is_ascii_digit()));
        let last = quarters.iter().copied().fold(0.0, f32::max);
        if quarters.len() != 4 || ticks.len() < 2 || ticks.iter().any(|x| *x < last) {
            wrong.push(format!("{what}: ticks at {ticks:?}, quarters at {quarters:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

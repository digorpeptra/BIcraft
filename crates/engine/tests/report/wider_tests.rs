//! What a chart draws for a wider group than its rows is the engine's answer for that group, asked directly: the line
//! of a combo chart beside a legend and its error bars, the number in a donut, the columns of a waterfall with a
//! breakdown (G1170). For a sum, a distinct count, an average and a percentage; in the renderer and in the HTML
//! viewer's page; under each kind of filter.

use std::collections::{BTreeMap, HashMap};

use bicraft_engine::Session;
use bicraft_render::{FontBook, PageImage, RenderOptions};
use serde_json::{Value, json};

use crate::viewer_page::draw_with_node;

pub(crate) fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The measures: a sum, a distinct count, an average and a percentage.
const MEASURES: [&str; 4] = ["Total", "Products", "Average", "Bikes"];

/// Sales of three quarters by channel, on two sites: a product is sold in several channels and quarters.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let mut rows = Vec::new();
    for i in 0..60u32 {
        let quarter = ["Q1", "Q2", "Q3"][(i % 3) as usize];
        let channel = ["Web", "Shop", "Phone"][(i / 3 % 3) as usize];
        let product = ["Bike", "Helmet", "Lamp", "Lock", "Pump"][(i * i % 5 + i / 20) as usize % 5];
        let site = ["North", "South"][(i / 9 % 2) as usize];
        rows.push(format!(
            "{{\"{quarter}\", \"{channel}\", \"{product}\", \"{site}\", {}}}",
            4 + i * 7 % 19
        ));
    }
    let m = format!(
        "#table(type table [Quarter = text, Channel = text, Product = text, Site = text, Amount = number], {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    for (name, expression, format) in [
        ("Total", "SUM(Sales[Amount])", "0"),
        ("Products", "DISTINCTCOUNT(Sales[Product])", "0"),
        ("Average", "AVERAGE(Sales[Amount])", "0.00"),
        (
            "Bikes",
            "DIVIDE(CALCULATE(SUM(Sales[Amount]), Sales[Product] = \"Bike\"), SUM(Sales[Amount]))",
            "0.0%",
        ),
        ("High", "MAX(Sales[Amount])", "0"),
        ("Low", "MIN(Sales[Amount])", "0"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expression, "format_string": format}),
        );
    }
    run(&mut s, "report.new", json!({"base_theme": "fluent2"}));
    s
}

pub(crate) fn add(s: &mut Session, ty: &str, fields: &[(&str, &str)]) -> String {
    let page = s.snapshot()["report"]["pages"][0]["name"].clone();
    let fields: Vec<Value> = fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    let v = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 700, "height": 420, "fields": fields}),
    );
    v["visual"].as_str().unwrap().to_string()
}

pub(crate) fn page(s: &Session) -> Value {
    s.snapshot()["report"]["pages"][0]["name"].clone()
}

/// The snapshot of the page with visual `name` alone.
pub(crate) fn alone(s: &Session, name: &str) -> Value {
    let mut snap = s.snapshot();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap();
    visuals.retain(|v| v["name"] == name);
    snap
}

pub(crate) fn drawn(snap: &Value) -> PageImage {
    let opts = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    bicraft_render::render_page(snap, 0, &none, &FontBook::bundled_only(), &opts).unwrap()
}

/// What each surface says of the values named `measure` that no `Channel` splits, by the text before them (the quarter).
pub(crate) type Said = BTreeMap<String, String>;

pub(crate) fn said_by_renderer(img: &PageImage, measure: &str) -> Said {
    let tips = img.hits.iter().map(|h| &h.tip);
    let tips = tips.filter(|t| !t.iter().any(|(k, _)| k == "Channel"));
    let value = |t: &Vec<(String, String)>| {
        let v = t.iter().find(|(k, _)| k == measure)?.1.clone();
        Some((t.first()?.1.clone(), v))
    };
    tips.filter_map(value).collect()
}

/// The page's drawing of `snap`'s one visual: its tooltips' words, and its texts. `None` without node.
pub(crate) fn by_page(snap: &Value, kind: &str) -> Option<Value> {
    let mut v = snap["report"]["pages"][0]["visuals"][0].clone();
    // the page reads the measures' formats from the model, which it is not given here
    for c in v["data"]["columns"].as_array_mut().unwrap() {
        match c["name"].as_str() {
            Some("Total") => c["format_string"] = json!("0"),
            Some("Average") => c["format_string"] = json!("0.00"),
            Some("Bikes") => c["format_string"] = json!("0.0%"),
            _ => {}
        }
    }
    let theme = &snap["report"]["theme"];
    let out = draw_with_node(&json!([{"kind": kind, "visual": v, "theme": theme}]))?;
    Some(out[0].clone())
}

/// The rows the engine answers `query` with, their cells in the order of the columns.
pub(crate) fn answer(s: &mut Session, query: &str) -> Vec<Vec<Value>> {
    let r = run(s, "dax.evaluate", json!({"query": query}));
    let r = &r["results"][0];
    let names: Vec<&str> = r["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let cells = |row: &Value| names.iter().map(|n| row[*n].clone()).collect();
    r["rows"].as_array().unwrap().iter().map(cells).collect()
}

/// The answer of the engine to `query`, each row's first cell and its second as `format` writes it.
fn asked(s: &mut Session, query: &str, measure: &str) -> Said {
    let rows = answer(s, query);
    let text = |x: &Value| {
        let x = x.as_f64().unwrap_or_else(|| panic!("{x}"));
        match measure {
            // (halves away from zero)
            "Average" => format!("{:.2}", (x * 100.0).round() / 100.0),
            "Bikes" => format!("{:.1}%", x * 100.0),
            _ => format!("{x:.0}"),
        }
    };
    rows.iter()
        .map(|r| match r.as_slice() {
            [k, v] => (k.as_str().unwrap().to_string(), text(v)),
            [v] => (String::new(), text(v)),
            _ => panic!("{r:?}"),
        })
        .collect()
}

const FILTERS: [&str; 6] = ["none", "a slicer", "its own", "a top N", "a measure", "a role"];

/// Sets the filter `which` on visual `v`, which groups by the columns `by`; the same as a DAX table filter. A filter on
/// a measure keeps the groups that `v` shows, those where `shown` has a value (as a table's total does: G1181).
fn filtered(s: &mut Session, v: &str, which: &str, by: &str, shown: &str) -> String {
    let page = page(s);
    let mut own = |field: &str, more: Value| {
        let mut p = json!({"page": page, "visual": v, "field": field});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run(s, "visual.filter", p);
    };
    match which {
        "none" => String::new(),
        "its own" => {
            own("Sales[Product]", json!({"in": ["Bike", "Lamp"]}));
            "TREATAS({\"Bike\", \"Lamp\"}, Sales[Product])".into()
        }
        "a top N" => {
            own("Sales[Product]", json!({"top": 2, "by": "[Total]"}));
            "TOPN(2, ALL(Sales[Product]), [Total])".into()
        }
        // (the groups it keeps, as Desktop's query filters a total by them)
        "a measure" => {
            own("[Low]", json!({"op": ">", "value": 5}));
            format!("FILTER(SUMMARIZE(Sales, {by}), [Low] > 5 && NOT ISBLANK([{shown}]))")
        }
        "a slicer" => {
            let slicer = add(s, "slicer", &[("Values", "Sales[Site]")]);
            let p = json!({"action": "slicer_toggle", "page": page, "visual": slicer, "value": "North"});
            run(s, "view.interact", p);
            "TREATAS({\"North\"}, Sales[Site])".into()
        }
        _ => {
            run(s, "role.add", json!({"name": "South"}));
            let p =
                json!({"role": "South", "table": "Sales", "filter_expression": "Sales[Site] = \"South\""});
            run(s, "role.set_filter", p);
            let p = json!({"action": "view_as", "roles": ["South"], "user": null});
            run(s, "view.interact", p);
            "TREATAS({\"South\"}, Sales[Site])".into()
        }
    }
}

/// `measure` by `by` (nothing: in all) under the table filter `filter`, asked of the engine.
fn direct(s: &mut Session, by: &str, filter: &str, measure: &str) -> Said {
    // (the filter's rows are found once, outside the groups)
    let filter = if filter.is_empty() { "ALL(Sales)" } else { filter };
    let value = format!("CALCULATE([{measure}], KEEPFILTERS(f))");
    let query = match by {
        "" => format!("EVALUATE VAR f = {filter} RETURN ROW(\"v\", {value})"),
        by => format!(
            "EVALUATE VAR f = {filter} RETURN FILTER(ADDCOLUMNS(VALUES({by}), \"v\", {value}), NOT ISBLANK([v]))"
        ),
    };
    asked(s, &query, measure)
}

/// Whether what is drawn differs from the engine's answer: `what`, on `surface`.
fn differs(what: &str, surface: &str, got: &Said, want: &Said) -> Option<String> {
    (got != want).then(|| format!("{what}, {surface}: {got:?}, not {want:?}"))
}

#[test]
fn the_line_of_a_combo_with_a_legend_is_the_engines_value_of_each_category() {
    let mut wrong = Vec::new();
    for ty in ["lineStackedColumnComboChart", "lineClusteredColumnComboChart"] {
        for measure in MEASURES {
            for f in FILTERS {
                let mut s = session();
                let field = format!("[{measure}]");
                let v = add(
                    &mut s,
                    ty,
                    &[
                        ("Category", "Sales[Quarter]"),
                        ("Series", "Sales[Channel]"),
                        ("Y", "[High]"),
                        ("Y2", &field),
                    ],
                );
                let by = filtered(&mut s, &v, f, "Sales[Quarter], Sales[Channel]", "High");
                let snap = alone(&s, &v);
                let what = format!("{ty} of [{measure}] under {f}");
                let want = direct(&mut s, "Sales[Quarter]", &by, measure);
                assert!(want.len() > 1, "{what}");
                wrong.extend(differs(
                    &what,
                    "renderer",
                    &said_by_renderer(&drawn(&snap), measure),
                    &want,
                ));
                let kind = if ty.contains("Stacked") { "comboS" } else { "combo" };
                let Some(p) = by_page(&snap, kind) else { continue };
                let tips = p["tips"].as_array().unwrap();
                let tips = tips.iter().map(|t| t["says"].as_array().unwrap());
                // (its columns' have the channel too)
                let got: Said = tips
                    .filter(|t| t.len() == 2)
                    .map(|t| (t[0].as_str().unwrap().into(), t[1].as_str().unwrap().into()))
                    .collect();
                wrong.extend(differs(&what, "page", &got, &want));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_number_of_a_donut_is_the_engines_value_of_the_whole_visual() {
    let mut wrong = Vec::new();
    for measure in MEASURES {
        for f in FILTERS {
            let mut s = session();
            let field = format!("[{measure}]");
            let v = add(
                &mut s,
                "donutChart",
                &[("Category", "Sales[Channel]"), ("Y", &field)],
            );
            let by = filtered(&mut s, &v, f, "Sales[Channel]", measure);
            let snap = alone(&s, &v);
            let want = direct(&mut s, "", &by, measure)[""].clone();
            let what = format!("donut of [{measure}] under {f}");
            let img = drawn(&snap);
            // the one text of its size
            let hole = |texts: &[(String, f64)]| -> Vec<String> {
                let large = texts.iter().filter(|t| (t.1 - 28.0).abs() < 0.5);
                large.map(|t| t.0.clone()).collect()
            };
            let of_page = |p: Value| -> Vec<(String, f64)> {
                let spans = p["spans"].as_array().unwrap().clone();
                let text = |t: &Value| {
                    (
                        t["text"].as_str().unwrap().to_string(),
                        t["px"].as_f64().unwrap_or(0.0),
                    )
                };
                spans.iter().map(text).collect()
            };
            let texts: Vec<(String, f64)> = img
                .texts
                .iter()
                .map(|t| (t.text.clone(), f64::from(t.size)))
                .collect();
            let mut surfaces = vec![("renderer", hole(&texts))];
            surfaces.extend(by_page(&snap, "donut").map(|p| ("page", hole(&of_page(p)))));
            for (surface, got) in surfaces {
                if got != [want.clone()] {
                    wrong.push(format!("{what}, {surface}: {got:?}, not {want}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_columns_of_a_waterfall_with_a_breakdown_are_the_engines_value_of_each_category() {
    let mut wrong = Vec::new();
    for measure in MEASURES {
        for f in FILTERS {
            let mut s = session();
            let field = format!("[{measure}]");
            let v = add(
                &mut s,
                "waterfallChart",
                &[
                    ("Category", "Sales[Quarter]"),
                    ("Breakdown", "Sales[Channel]"),
                    ("Y", &field),
                ],
            );
            let by = filtered(&mut s, &v, f, "Sales[Quarter], Sales[Channel]", measure);
            let snap = alone(&s, &v);
            let want = direct(&mut s, "Sales[Quarter]", &by, measure);
            let what = format!("waterfall of [{measure}] under {f}");
            wrong.extend(differs(
                &what,
                "renderer",
                &said_by_renderer(&drawn(&snap), measure),
                &want,
            ));
            let Some(p) = by_page(&snap, "waterfall") else {
                continue;
            };
            let tips = p["tips"].as_array().unwrap();
            let got: Said = tips
                .iter()
                .map(|t| t["says"].as_array().unwrap())
                .filter(|t| t.len() == 2)
                .map(|t| (t[0].as_str().unwrap().into(), t[1].as_str().unwrap().into()))
                .collect();
            wrong.extend(differs(&what, "page", &got, &want));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The line's error bars are the bounds of the category, in each small multiple too.
#[test]
fn the_error_bars_and_the_multiples_of_a_combo_have_the_values_of_each_category() {
    let mut s = session();
    let fields = [
        ("Category", "Sales[Quarter]"),
        ("Series", "Sales[Channel]"),
        ("Y", "[Total]"),
        ("Y2", "[Average]"),
        ("Rows", "Sales[Site]"),
    ];
    let v = add(&mut s, "lineClusteredColumnComboChart", &fields);
    let p = json!({"page": page(&s), "visual": v, "lines": [{"kind": "error_bars", "measure": "[Average]",
        "upper": "[High]", "lower": "[Low]", "tooltip": true}]});
    run(&mut s, "visual.analytics", p);
    let snap = alone(&s, &v);
    let query = "EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], Sales[Site], \"a\", [Average], \"h\", [High], \"l\", [Low])";
    let mut want: Vec<Vec<String>> = Vec::new();
    for r in answer(&mut s, query) {
        let n = |i: usize| r[i].as_f64().unwrap();
        want.push(vec![
            r[0].as_str().unwrap().to_string(),
            format!("{:.2}", n(2)),
            format!("{:.2}", n(3)),
            format!("{:.2}", n(4)),
        ]);
    }
    assert_eq!(want.len(), 6);
    want.sort();
    let img = drawn(&snap);
    let tips = img
        .hits
        .iter()
        .map(|h| &h.tip)
        .filter(|t| t.iter().any(|(k, _)| k == "Average"));
    let mut got: Vec<Vec<String>> = tips.map(|t| t.iter().map(|(_, v)| v.clone()).collect()).collect();
    got.sort();
    assert_eq!(got, want, "renderer");
    if let Some(p) = by_page(&snap, "combo") {
        let tips = p["tips"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["says"].as_array().unwrap());
        let line = tips.map(|t| {
            t.iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        });
        // (a column's tip has the channel after the quarter)
        let mut got: Vec<Vec<String>> = line.filter(|t| t.len() == 4 && t[1].contains('.')).collect();
        got.sort();
        assert_eq!(got, want, "page");
    }
}

/// A value that adds up is drawn from the rows, without one more question: its data has no level apart. A window of the
/// chart (`visual.rows`) has the values of its own categories.
#[test]
fn a_sum_is_asked_nothing_more_and_a_window_has_its_values() {
    let mut s = session();
    let combo = |s: &mut Session, y2: &str| {
        let fields = [
            ("Category", "Sales[Product]"),
            ("Series", "Sales[Channel]"),
            ("Y", "[Total]"),
            ("Y2", y2),
        ];
        add(s, "lineStackedColumnComboChart", &fields)
    };
    let data = |s: &Session, v: &str| alone(s, v)["report"]["pages"][0]["visuals"][0]["data"].clone();
    let sum = combo(&mut s, "[Total]");
    let sum = data(&s, &sum);
    assert!(sum["rows"].is_array() && sum["subtotals"].is_null(), "{sum}");
    let count = combo(&mut s, "[Products]");
    let whole = data(&s, &count);
    assert_eq!(
        whole["subtotals"][0]["data"].as_array().map(Vec::len),
        Some(5),
        "{whole}"
    );
    let p = json!({"page": page(&s), "visual": count, "offset": 1, "limit": 2});
    let window = run(&mut s, "visual.rows", p);
    let window = if window["data"].is_object() {
        window["data"].clone()
    } else {
        window
    };
    let categories = |rows: &Value| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in rows.as_array().unwrap() {
            let c = r[0].as_str().unwrap().to_string();
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    };
    let level = &window["subtotals"][0]["data"];
    assert_eq!(categories(level).len(), 2, "{window}");
    assert_eq!(categories(level), categories(&window["rows"]));
    for r in level.as_array().unwrap() {
        assert!(
            whole["subtotals"][0]["data"].as_array().unwrap().contains(r),
            "{r}"
        );
    }
}

/// A pie or a donut with a field in Details draws a slice for each member of it in each of the legend's, with the
/// engine's value (G1182): not the first member's alone.
#[test]
fn every_member_of_the_details_of_a_pie_has_its_slice() {
    let mut wrong = Vec::new();
    for (ty, kind) in [("pieChart", "pie"), ("donutChart", "donut")] {
        for measure in ["Total", "Products"] {
            let mut s = session();
            let field = format!("[{measure}]");
            let fields = [
                ("Category", "Sales[Quarter]"),
                ("Series", "Sales[Channel]"),
                ("Y", &field),
            ];
            let v = add(&mut s, ty, &fields);
            let query =
                format!("EVALUATE SUMMARIZECOLUMNS(Sales[Quarter], Sales[Channel], \"v\", [{measure}])");
            let mut want: Vec<Vec<String>> = Vec::new();
            for r in answer(&mut s, &query) {
                let text = |i: usize| r[i].as_str().unwrap().to_string();
                want.push(vec![text(0), text(1), format!("{:.0}", r[2].as_f64().unwrap())]);
            }
            assert_eq!(want.len(), 9);
            want.sort();
            // (a slice's tooltip: the quarter, the channel, the value)
            let snap = alone(&s, &v);
            let img = drawn(&snap);
            let tips = img.hits.iter().map(|h| h.tip.iter().map(|(_, x)| x.clone()));
            let mut surfaces = vec![(
                "renderer",
                tips.map(Iterator::collect).collect::<Vec<Vec<String>>>(),
            )];
            if let Some(p) = by_page(&snap, kind) {
                let tips = p["tips"].as_array().unwrap().iter();
                let says = |t: &Value| t["says"].as_array().unwrap().clone();
                let words = |x: &Value| x.as_str().unwrap().to_string();
                let tips = tips.map(|t| says(t).iter().map(words).collect());
                surfaces.push(("page", tips.collect()));
            }
            for (surface, mut got) in surfaces {
                got.retain(|t| t.len() == 3);
                got.sort();
                if got != want {
                    wrong.push(format!("{ty} of [{measure}], {surface}: {got:?}, not {want:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A pie of thousands of slices in the page keeps the labels that have room, as the renderer does: past a hundred
/// too many, all the others' lines covered it (G1087).
#[test]
fn the_lines_of_a_pies_labels_do_not_cover_it_in_the_page() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "Table.FromList({1..900}, each {\"Item \" & Text.From(_), 100 + _}, type table [Item = text, N = Int64.Type])";
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Sold", "expression": "SUM(Sales[N])"}),
    );
    // (a report without a base theme draws its labels as older reports do)
    run(&mut s, "report.new", json!({"base_theme": "none"}));
    for ty in ["pieChart", "donutChart"] {
        let v = add(&mut s, ty, &[("Category", "Sales[Item]"), ("Y", "[Sold]")]);
        let Some(out) = draw_with_node(&json!([{"marks": alone(&s, &v)}])) else {
            eprintln!("note: node is not on the PATH; the page's pie is not drawn (development check)");
            return;
        };
        let slices = out[0]["shapes"].as_array().unwrap().iter();
        let slices = slices.filter(|x| x["fill"].is_array()).count();
        assert!(slices >= 900, "{ty}: {slices} slices drawn");
        // a label's line: from its slice, bent once, then across
        let lines: Vec<Vec<[f64; 2]>> = out[0]["shapes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["stroke"].is_array())
            .filter_map(|x| {
                let ends = x["path"].as_str()?.strip_prefix('M')?.split(" L");
                let at = |p: &str| -> Option<[f64; 2]> {
                    let (x, y) = p.split_once(' ')?;
                    Some([x.parse().ok()?, y.parse().ok()?])
                };
                ends.map(at).collect::<Option<Vec<_>>>().filter(|l| l.len() == 3)
            })
            .collect();
        for right in [false, true] {
            let mut ends: Vec<f64> = lines
                .iter()
                .filter(|l| (l[2][0] > l[1][0]) == right)
                .map(|l| l[2][1])
                .collect();
            ends.sort_by(f64::total_cmp);
            assert!(ends.len() > 1, "{ty}: labels are drawn, {}", lines.len());
            let near = ends.windows(2).map(|w| w[1] - w[0]).fold(f64::MAX, f64::min);
            assert!(near > 5.0, "{ty}: {} lines, {near} px apart", ends.len());
            let (first, last) = (ends[0], ends[ends.len() - 1]);
            assert!(
                first > 0.0 && last < 420.0,
                "{ty}: {} lines, from {first} to {last} px",
                ends.len()
            );
        }
    }
}

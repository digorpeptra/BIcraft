//! The groups that a filter on a measure keeps where the visual does not show it, and the part that a click lights up under
//! a filter on the first N, as Power BI Desktop 2.161.851.0 gave them on 2026-12-29 (G1181, G1183). The figures are its
//! own, or follow from its query where a sum is asked; the sales are written here so that they give each figure it showed.

use std::collections::BTreeMap;

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;
use crate::wider_tests::{Said, add, alone, by_page, drawn, page, run, said_by_renderer};

/// Each quarter and channel, what it sold: products (`A` to `C` bikes, the others gear) and amounts.
const SOLD: [(&str, &str, &str); 12] = [
    ("Q1", "Phone", "G3 30, G4 28, G7 34"),
    ("Q1", "Store", "G9 40, G10 28"),
    ("Q1", "Web", "A 8, G1 2, G2 30, G1 14, G2 21"),
    ("Q2", "Phone", "G3 40, G5 30, G6 32"),
    ("Q2", "Store", "A 20, C 35, G10 41, G1 25, G2 28"),
    ("Q2", "Web", "G4 3, G7 20, G1 33, G2 18, G3 27, G1 16, A 12, B 19"),
    (
        "Q3",
        "Phone",
        "G1 10, G2 20, G3 30, G4 40, G1 15, G2 25, A 4, B 30, C 20, A 22",
    ),
    (
        "Q3",
        "Store",
        "G5 2, G6 20, G7 30, G8 25, G9 31, G1 18, A 22, B 9, A 17",
    ),
    ("Q3", "Web", "B 50, G1 30, G2 40"),
    ("Q4", "Phone", "G5 20, G6 45, G7 30, G8 40, G5 30"),
    ("Q4", "Store", "A 12, B 30, G1 25, G2 35, G9 20"),
    ("Q4", "Web", "A 3, G9 50, G3 40, A 13"),
];

/// The model of the rows `rows` of `Sales`, whose columns are texts and an amount, with the `measures` of it.
fn model(columns: &[&str], rows: &[String], measures: &[(&str, &str, &str)]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let typed: Vec<String> = columns.iter().map(|c| format!("{c} = text")).collect();
    let m = format!(
        "#table(type table [{}, Amount = number], {{{}}})",
        typed.join(", "),
        rows.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    for (name, expression, format) in measures {
        let of = json!({"table": "Sales", "name": name, "expression": expression, "format_string": format});
        run(&mut s, "measure.add", of);
    }
    run(&mut s, "report.new", json!({"base_theme": "fluent2"}));
    s
}

/// The 62 sales. `… Five`: nothing under five sales.
fn session() -> Session {
    let mut rows = Vec::new();
    for (quarter, channel, sold) in SOLD {
        for sale in sold.split(", ") {
            let (product, amount) = sale.split_once(' ').unwrap();
            let kind = if product.starts_with('G') { "Gear" } else { "Bike" };
            rows.push(format!(
                "{{\"{quarter}\", \"{channel}\", \"{product}\", \"{kind}\", {amount}}}"
            ));
        }
    }
    assert_eq!(rows.len(), 62);
    let measures = [
        ("Total", "SUM(Sales[Amount])", "0"),
        ("Products", "DISTINCTCOUNT(Sales[Product])", "0"),
        ("Average", "AVERAGE(Sales[Amount])", "0.00"),
        (
            "Bikes",
            "DIVIDE(CALCULATE(COUNTROWS(Sales), Sales[Kind] = \"Bike\"), COUNTROWS(Sales))",
            "0.0%",
        ),
        ("Total Five", "IF(COUNTROWS(Sales) >= 5, [Total])", "0"),
        ("Products Five", "IF(COUNTROWS(Sales) >= 5, [Products])", "0"),
        ("Average Five", "IF(COUNTROWS(Sales) >= 5, [Average])", "0.00"),
        ("Lowest Sale", "MIN(Sales[Amount])", "0"),
    ];
    model(&["Quarter", "Channel", "Product", "Kind"], &rows, &measures)
}

fn above_five(s: &mut Session, v: &str) {
    let of = json!({"page": page(s), "visual": v, "field": "[Lowest Sale]", "op": ">", "value": 5});
    run(s, "visual.filter", of);
}

/// The figures of a visual's data: each row of its cells, then of each level of its totals, as `members: value`.
fn figures(d: &Value) -> Vec<String> {
    assert_eq!(d["status"], "ok", "{d}");
    let groups = |c: &&Value| c["kind"] == "column";
    let n = d["columns"].as_array().unwrap().iter().filter(groups).count();
    let levels = d["subtotals"].as_array().into_iter().flatten();
    let rows = std::iter::once(&d["rows"]).chain(levels.map(|l| &l["data"]));
    let mut out = Vec::new();
    for r in rows.flat_map(|r| r.as_array().unwrap()) {
        let r = r.as_array().unwrap();
        // (a cell without a value is not drawn)
        let Some(x) = r[n].as_f64() else { continue };
        let of: Vec<&str> = r[..n].iter().filter_map(Value::as_str).collect();
        out.push(format!("{}: {}", of.join(" "), (x * 100.0).round() / 100.0));
    }
    out.sort();
    out
}

fn data(s: &Session, v: &str) -> Value {
    alone(s, v)["report"]["pages"][0]["visuals"][0]["data"].clone()
}

/// A matrix with a field in its columns, filtered by a measure it does not show: the measure is worked out over the cells
/// that have a value, and the groups of the rows that pass keep all their cells in the totals. Ours had no row in the
/// first, for the lowest sale of Q4, 3, is in the cell of Web, blank.
#[test]
fn a_matrix_filtered_by_a_measure_it_hides_keeps_the_rows_whose_shown_cells_pass() {
    let quarters = (&["Quarter"][..], &["Channel"][..]);
    let by_kind = (&["Channel", "Quarter"][..], &["Kind"][..]);
    let channels = (&["Channel"][..], &["Kind", "Quarter"][..]);
    let cases = [
        (quarters, "Products Five", "Q4 Phone: 4, Q4 Store: 5, Q4: 10"),
        (
            quarters,
            "Average Five",
            "Q4 Phone: 33, Q4 Store: 24.4, Q4: 28.07",
        ),
        (quarters, "Total Five", "Q4 Phone: 165, Q4 Store: 122, Q4: 393"),
        // (blank elsewhere: no row passes)
        (quarters, "Bikes", ""),
        (quarters, "Products", ""),
        (
            by_kind,
            "Products Five",
            "Phone Q3 Gear: 4, Phone Q4 Gear: 4, Phone Q3: 7, Phone Q4: 4, Gear: 8, : 11",
        ),
        (
            channels,
            "Products Five",
            "Phone Gear Q3: 4, Phone Gear Q4: 4, Phone: 11",
        ),
    ];
    for ((rows, columns), measure, want) in cases {
        let mut s = session();
        let names = |of: &[&str]| -> Vec<String> { of.iter().map(|c| format!("Sales[{c}]")).collect() };
        let (rows, columns, value) = (names(rows), names(columns), format!("[{measure}]"));
        let mut fields: Vec<(&str, &str)> = rows.iter().map(|f| ("Rows", f.as_str())).collect();
        fields.extend(columns.iter().map(|f| ("Columns", f.as_str())));
        fields.push(("Values", &value));
        let v = add(&mut s, "pivotTable", &fields);
        above_five(&mut s, &v);
        // (closed at its first level it asks the same groups)
        let closed = figures(&data(&s, &v));
        assert_eq!(
            closed.is_empty(),
            want.is_empty(),
            "{measure} by {rows:?}: {closed:?}"
        );
        if rows.len() > 1 {
            let on = page(&s);
            run(
                &mut s,
                "visual.expand",
                json!({"page": on, "visual": v, "step": "expand_all"}),
            );
        }
        let d = data(&s, &v);
        let got = figures(&d);
        for x in want.split(", ").filter(|x| !x.is_empty()) {
            assert!(got.iter().any(|g| g == x), "{measure} by {rows:?}, {x}: {got:?}");
        }
        let shown: Vec<&str> = d["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r[0].as_str())
            .collect();
        let only = want.split([' ', ':']).next().unwrap_or_default();
        assert!(shown.iter().all(|x| *x == only), "{measure} by {rows:?}: {got:?}");
        assert_eq!(
            shown.is_empty(),
            want.is_empty(),
            "{measure} by {rows:?}: {got:?}"
        );
    }
}

/// A table, and a matrix of two row fields, so filtered, have the total of the rows shown, as they had.
#[test]
fn a_table_filtered_by_a_measure_it_hides_has_the_total_of_its_rows() {
    for (measure, total, second) in [
        ("Products Five", 11.0, Some(5.0)),
        ("Average Five", 29.07, None),
        ("Bikes", 0.38, None),
    ] {
        let mut s = session();
        let value = format!("[{measure}]");
        let fields = |role| {
            [
                (role, "Sales[Quarter]"),
                (role, "Sales[Channel]"),
                ("Values", value.as_str()),
            ]
        };
        let table = add(&mut s, "tableEx", &fields("Values"));
        let matrix = add(&mut s, "pivotTable", &fields("Rows"));
        above_five(&mut s, &table);
        above_five(&mut s, &matrix);
        let got = data(&s, &table)["totals"][2].as_f64().unwrap();
        assert!((got - total).abs() < 0.006, "{measure}: {got}, not {total}");
        let got = figures(&data(&s, &matrix));
        assert!(got.contains(&format!(": {total}")), "{measure}: {got:?}");
        if let Some(second) = second {
            assert!(got.contains(&format!("Q2: {second}")), "{measure}: {got:?}");
        }
    }
}

/// The same matrix wherever it is read: drawn by the renderer and by the HTML viewer's page, exported, by a window of its rows,
/// and opened again from a file.
#[test]
fn every_surface_shows_the_rows_of_a_matrix_filtered_by_a_measure_it_hides() {
    let mut s = session();
    let fields = [
        ("Rows", "Sales[Quarter]"),
        ("Columns", "Sales[Channel]"),
        ("Values", "[Average Five]"),
    ];
    let v = add(&mut s, "pivotTable", &fields);
    above_five(&mut s, &v);
    let says = |what: &str, texts: &[String], figures: [&str; 3]| {
        for x in ["Q4"].iter().chain(&figures) {
            assert!(texts.iter().any(|t| t == x), "{what}, {x}: {texts:?}");
        }
        assert!(!texts.iter().any(|t| t == "Q2"), "{what}: {texts:?}");
    };
    let snap = alone(&s, &v);
    let texts: Vec<String> = drawn(&snap).texts.into_iter().map(|t| t.text).collect();
    says("renderer", &texts, ["33.00", "24.40", "28.07"]);
    if let Some(p) = by_page(&snap, "matrix") {
        let of = |t: &Value| t["text"].as_str().unwrap().to_string();
        let texts: Vec<String> = p["spans"].as_array().unwrap().iter().map(of).collect();
        // (the page is not given the formats of the measures here)
        says("page", &texts, ["33", "24.4", "28.07"]);
    }
    let d = data(&s, &v);
    let on = page(&s);
    let window = run(
        &mut s,
        "visual.rows",
        json!({"page": on, "visual": v, "offset": 0, "limit": 50}),
    );
    assert_eq!(window["data"]["rows"], d["rows"], "{window}");
    let dir = TempDir::new("measure-filter");
    let csv = dir.path().join("matrix.csv");
    run(
        &mut s,
        "visual.export_data",
        json!({"page": on, "visual": v, "format": "csv", "out": csv}),
    );
    let csv = std::fs::read_to_string(&csv).unwrap();
    let lines: Vec<&str> = csv.lines().skip(1).filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, ["Q4,Phone,33.00", "Q4,Store,24.40"], "{csv}");
    let file = dir.path().join("matrix.pbix");
    run(&mut s, "file.save_as", json!({"path": file}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": file}));
    assert_eq!(figures(&data(&again, &v)), figures(&d));
}

/// A combo with a legend, filtered by a measure it does not show: its groups are found with the measures of the columns
/// alone, and its line is of them. Ours had 5 products in Q1, where no bike passes, then 8, 3 and 9.
#[test]
fn the_line_of_a_filtered_combo_is_of_the_groups_that_have_a_column() {
    let cases = [
        (
            "Bikes",
            "Products",
            [("Q2", "5"), ("Q3", "3"), ("Q4", "5")].as_slice(),
        ),
        (
            "Bikes",
            "Average",
            &[("Q2", "29.80"), ("Q3", "40.00"), ("Q4", "24.40")],
        ),
        ("Bikes", "Total", &[("Q2", "149"), ("Q3", "120"), ("Q4", "122")]),
        ("Products Five", "Bikes", &[("Q2", "40.0%"), ("Q4", "20.0%")]),
    ];
    for ty in ["lineStackedColumnComboChart", "lineClusteredColumnComboChart"] {
        for (column, line, want) in cases {
            let mut s = session();
            let (y, y2) = (format!("[{column}]"), format!("[{line}]"));
            let fields = [
                ("Category", "Sales[Quarter]"),
                ("Series", "Sales[Channel]"),
                ("Y", y.as_str()),
                ("Y2", y2.as_str()),
            ];
            let v = add(&mut s, ty, &fields);
            above_five(&mut s, &v);
            let want: Said = want.iter().map(|(q, x)| (q.to_string(), x.to_string())).collect();
            let snap = alone(&s, &v);
            assert_eq!(
                said_by_renderer(&drawn(&snap), line),
                want,
                "{ty}, {line}: renderer"
            );
            let dir = TempDir::new("measure-filter");
            let csv = dir.path().join("combo.csv");
            let of = json!({"page": page(&s), "visual": v, "format": "csv", "out": csv});
            run(&mut s, "visual.export_data", of);
            let csv = std::fs::read_to_string(&csv).unwrap();
            let quarters: Vec<&str> = csv.lines().skip(1).filter_map(|l| l.split(',').next()).collect();
            let shown = |q: &str| want.contains_key(q);
            assert!(
                quarters.len() >= want.len() && quarters.iter().all(|q| shown(q)),
                "{ty}: {csv}"
            );
            let kind = if ty.contains("Stacked") { "comboS" } else { "combo" };
            let Some(p) = by_page(&snap, kind) else { continue };
            let tips = p["tips"].as_array().unwrap().iter();
            let tips = tips
                .map(|t| t["says"].as_array().unwrap())
                .filter(|t| t.len() == 2);
            let got: Said = tips
                .map(|t| (t[0].as_str().unwrap().into(), t[1].as_str().unwrap().into()))
                .collect();
            assert_eq!(got, want, "{ty}, {line}: page");
        }
    }
}

/// What a click in another visual lights up in a chart of its two largest cities: they stay Lyon and Oslo, and the part of
/// Lyon is lit. Ours looked for the two largest of what is lit, Berlin and Bern, and lit nothing.
#[test]
fn a_click_lights_up_a_part_of_the_largest_items_as_they_were() {
    let rows = [
        ("Berlin", "Bike B", 95),
        ("Bern", "Bike B", 17),
        ("Lyon", "Bike B", 4),
        ("Lyon", "Bike B", 6),
        ("Lyon", "Helmet", 190),
        ("Oslo", "Helmet", 130),
        ("Oslo", "Bike C", 20),
        ("Berlin", "Helmet", 20),
    ];
    let rows: Vec<String> = rows
        .iter()
        .map(|(c, p, x)| format!("{{\"{c}\", \"{p}\", {x}}}"))
        .collect();
    let measures = [
        ("Total", "SUM(Sales[Amount])", "0"),
        ("Products", "DISTINCTCOUNT(Sales[Product])", "0"),
        ("Average", "AVERAGE(Sales[Amount])", "0.00"),
        (
            "Bikes",
            "DIVIDE(CALCULATE(COUNTROWS(Sales), Sales[Product] IN {\"Bike B\", \"Bike C\"}), COUNTROWS(Sales))",
            "0.0%",
        ),
    ];
    let mut s = model(&["City", "Product"], &rows, &measures);
    let from = add(
        &mut s,
        "clusteredColumnChart",
        &[("Category", "Sales[Product]"), ("Y", "[Total]")],
    );
    let mut charts = BTreeMap::new();
    for (name, _, _) in measures {
        let y = format!("[{name}]");
        let v = add(
            &mut s,
            "clusteredColumnChart",
            &[("Category", "Sales[City]"), ("Y", &y)],
        );
        let top = json!({"page": page(&s), "visual": v, "field": "Sales[City]", "top": 2, "by": "[Total]"});
        run(&mut s, "visual.filter", top);
        charts.insert(name, v);
    }
    let click =
        json!({"action": "select", "page": page(&s), "visual": from, "point": [{"c": 0, "v": "Bike B"}]});
    run(&mut s, "view.interact", click);
    for (name, lit, said) in [
        ("Total", json!(10), "10"),
        ("Products", json!(1), "1"),
        ("Average", json!(5), "5.00"),
        ("Bikes", json!(1), "100.0%"),
    ] {
        let v = &charts[name];
        let d = data(&s, v);
        let (rows, parts) = (d["rows"].as_array().unwrap(), d["highlights"].as_array().unwrap());
        let got: BTreeMap<&str, &Value> = rows
            .iter()
            .zip(parts)
            .map(|(r, h)| (r[0].as_str().unwrap(), &h[1]))
            .collect();
        assert_eq!(
            got,
            BTreeMap::from([("Lyon", &lit), ("Oslo", &Value::Null)]),
            "{name}: {d}"
        );
        let snap = alone(&s, v);
        let tips: Vec<_> = drawn(&snap).hits.into_iter().map(|h| h.tip).collect();
        let has = |of: &str, x: &str| tips.iter().flatten().any(|(k, v)| k.contains(of) && v == x);
        assert!(has("Highlighted", said), "{name}: {tips:?}");
        let Some(p) = by_page(&snap, "col") else {
            continue;
        };
        let tips = p["tips"].to_string();
        assert!(tips.contains(&format!("\"{said}\"")), "{name}: {tips}");
    }
    // the rows behind the part lit
    let of = json!({"page": page(&s), "visual": charts["Total"], "point": [{"c": 0, "v": "Lyon"}]});
    let r = run(&mut s, "visual.records", of);
    assert_eq!(r["rows"].as_array().map(Vec::len), Some(2), "{r}");
}

/// The records of a visual, how many of each quarter and channel.
fn records(s: &mut Session, v: &str) -> BTreeMap<String, usize> {
    let on = page(s);
    let r = run(s, "visual.records", json!({"page": on, "visual": v}));
    assert_eq!(r["not_applied"].as_array().map_or(0, Vec::len), 0, "{r}");
    let names: Vec<&str> = r["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    let at = |n: &str| {
        names
            .iter()
            .position(|c| c.contains(n))
            .unwrap_or_else(|| panic!("{n}: {names:?}"))
    };
    let (quarter, channel) = (at("Quarter"), at("Channel"));
    let mut out = BTreeMap::new();
    for row in r["rows"].as_array().unwrap() {
        let key = format!(
            "{} {}",
            row[quarter].as_str().unwrap(),
            row[channel].as_str().unwrap()
        );
        *out.entry(key).or_default() += 1;
    }
    out
}

/// The groups that the query of the performance analyzer for `v` gives a value.
fn asked_by_its_query(s: &mut Session, v: &str) -> Vec<String> {
    let on = page(s);
    run(s, "perf.start", json!({}));
    let r = run(s, "perf.refresh", json!({"page": on, "visual": v}));
    let event = &r["visuals"][0];
    assert_eq!(event["query_notes"].as_array().map_or(0, Vec::len), 0, "{event}");
    let query = event["query"].as_str().unwrap().to_string();
    let r = run(s, "dax.evaluate", json!({"query": query}));
    let mut out: Vec<String> = Vec::new();
    for row in r["results"][0]["rows"].as_array().unwrap() {
        let row = row.as_object().unwrap();
        let of = |n: &str| row[n].as_str().unwrap().to_string();
        let mut values = row.iter().filter(|(k, _)| !k.starts_with("Sales["));
        if values.any(|(_, x)| !x.is_null()) {
            out.push(format!("{} {}", of("Sales[Quarter]"), of("Sales[Channel]")));
        }
    }
    out.sort();
    out
}

/// A title that a measure gives, See records and the performance analyzer's query are of the groups that such a visual shows,
/// as its totals are: the whole rows of a matrix with a cell that passes, the pairs of a combo that have a column. They were
/// of each pair that passes by itself.
#[test]
fn a_title_the_records_and_the_query_are_of_the_groups_shown() {
    let sales = |of: &[&str]| -> BTreeMap<String, usize> {
        let sold = SOLD
            .iter()
            .map(|(q, c, s)| (format!("{q} {c}"), s.split(", ").count()));
        sold.filter(|(k, _)| of.iter().any(|o| k.starts_with(o)))
            .collect()
    };
    let matrix = [
        ("Rows", "Sales[Quarter]"),
        ("Columns", "Sales[Channel]"),
        ("Values", "[Products Five]"),
    ];
    let combo = [
        ("Category", "Sales[Quarter]"),
        ("Series", "Sales[Channel]"),
        ("Y", "[Bikes]"),
        ("Y2", "[Products]"),
    ];
    let cases = [
        (
            "pivotTable",
            matrix.as_slice(),
            "10",
            ["Q4"].as_slice(),
            ["Q4 Phone", "Q4 Store"].as_slice(),
        ),
        (
            "lineStackedColumnComboChart",
            &combo,
            // (A, B, C and four of the gear)
            "7",
            &["Q2 Store", "Q3 Web", "Q4 Store"],
            &["Q2 Store", "Q3 Web", "Q4 Store"],
        ),
    ];
    for (ty, fields, title, kept, valued) in cases {
        let mut s = session();
        let v = add(&mut s, ty, fields);
        above_five(&mut s, &v);
        assert_eq!(records(&mut s, &v), sales(kept), "{ty}");
        assert_eq!(asked_by_its_query(&mut s, &v), valued, "{ty}");
        assert_eq!(titled(&mut s, &v), title, "{ty}");
    }
}

/// A matrix filtered by a measure that it shows keeps the whole rows that pass, and so do its records and its query.
#[test]
fn a_matrix_filtered_by_a_measure_it_shows_has_the_records_of_its_rows() {
    let mut s = session();
    let fields = [
        ("Rows", "Sales[Quarter]"),
        ("Columns", "Sales[Channel]"),
        ("Values", "[Lowest Sale]"),
    ];
    let v = add(&mut s, "pivotTable", &fields);
    let of = json!({"page": page(&s), "visual": v, "field": "[Lowest Sale]", "op": ">", "value": 2});
    run(&mut s, "visual.filter", of);
    // (2 is the least of Q1 and of Q3)
    let shown: Vec<String> = figures(&data(&s, &v))
        .iter()
        .filter_map(|f| f.split(':').next().map(str::to_string))
        .collect();
    let quarters: Vec<String> = records(&mut s, &v).into_keys().collect();
    assert_eq!(quarters.len(), 6);
    assert!(
        quarters.iter().all(|q| shown.contains(q)),
        "{quarters:?} {shown:?}"
    );
    assert_eq!(asked_by_its_query(&mut s, &v), quarters);
}

/// The title of `v` once it is `[Products]`: every place of the snapshot that says it, the one drawn too, says the same.
fn titled(s: &mut Session, v: &str) -> String {
    let of = json!({"table": "Sales", "name": "Said", "expression": "\"kept \" & [Products] & \".\""});
    run(s, "measure.add", of);
    let text =
        json!({"expr": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Said"}}});
    let shown =
        json!({"title": [{"properties": {"show": {"expr": {"Literal": {"Value": "true"}}}, "text": text}}]});
    let visuals = &mut s.report.as_mut().unwrap().pages[0].visuals;
    let visual = visuals.iter_mut().find(|x| x.name == v).unwrap();
    visual.visual_extra.insert("visualContainerObjects".into(), shown);
    let snap = alone(s, v);
    let drawn = drawn(&snap).texts.into_iter().map(|t| t.text);
    let drawn = drawn.filter(|t| t.starts_with("kept ")).collect::<Vec<_>>();
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    let snap = snap.to_string();
    let said = snap
        .match_indices("kept ")
        .filter_map(|(i, _)| snap[i..].split('.').next());
    let said: Vec<&str> = said
        .filter(|t| t["kept ".len()..].parse::<u32>().is_ok())
        .collect();
    assert!(!said.is_empty(), "{snap}");
    let one = drawn[0].trim_end_matches('.').to_string();
    assert!(said.iter().all(|t| *t == one), "{said:?}, drawn {one}");
    one["kept ".len()..].to_string()
}

/// The title of a table filtered by a measure it does not show is of its rows, as its total is (Power BI Desktop's: 11, where
/// the groups that pass have 13 products); it was of every sale.
#[test]
fn the_title_of_a_filtered_table_is_of_its_rows() {
    let mut s = session();
    let fields = [
        ("Values", "Sales[Quarter]"),
        ("Values", "Sales[Channel]"),
        ("Values", "[Products Five]"),
    ];
    let v = add(&mut s, "tableEx", &fields);
    above_five(&mut s, &v);
    let total = data(&s, &v)["totals"][2].clone();
    assert_eq!(titled(&mut s, &v), total.to_string());
    assert_eq!(total, 11);
}

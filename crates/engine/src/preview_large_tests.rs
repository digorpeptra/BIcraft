//! Results past the rows the engine writes one by one (G165): tables, matrices and charts of more
//! rows give, window by window, the values, the order, the calculations and what dresses their
//! rows that a smaller result gives, and what is past the rows read is said. The caps are lowered
//! by the tests' own switches (`visual_rows::set_caps`).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::grid_tests::{add, model, run};
use crate::Session;
use crate::visual_rows::set_caps;

/// The rows of the tests' table: past the 1,000 the lowered cap writes, and the snapshot's.
const ROWS: usize = 3_000;

/// [`super::grid_tests::model`] on page `Main`, with `Sales[Key]` (a text per row), `[Marked]` (a
/// measure whose format depends on its value) and the bounds of error bars.
fn sales() -> Session {
    let mut s = model(ROWS);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let marked = r##"IF(SUM(Sales[Qty]) > 6, "0.00", "#,0"" u""")"##;
    for (id, p) in [
        ("page.rename", json!({"page": page, "display_name": "Main"})),
        (
            "column.add",
            json!({"table": "Sales", "name": "Key", "data_type": "string",
                   "expression": "\"K\" & FORMAT(Sales[Id], \"0000\")"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Marked", "expression": "SUM(Sales[Qty])"}),
        ),
        (
            "measure.set",
            json!({"name": "Marked", "format_string_definition": marked}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Low", "expression": "[Units] - 1"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "High", "expression": "[Units] * 2"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

/// A visual to compare: its type, its fields (`role: field`) and the commands run on it.
struct Case {
    kind: &'static str,
    fields: &'static [(&'static str, &'static str)],
    steps: Vec<(&'static str, Value)>,
}

fn case(
    kind: &'static str,
    fields: &'static [(&'static str, &'static str)],
    steps: Vec<(&'static str, Value)>,
) -> Case {
    Case { kind, fields, steps }
}

/// Adds `c` to page `Main`: its name.
fn made(s: &mut Session, c: &Case) -> String {
    let fields: Vec<Value> = c
        .fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    let v = add(s, "Main", c.kind, json!(fields));
    for (id, p) in &c.steps {
        let mut p = p.clone();
        p["page"] = json!("Main");
        p["visual"] = json!(v);
        run(s, id, p);
    }
    v
}

fn window(s: &mut Session, v: &str, offset: usize, limit: usize) -> Value {
    let p = json!({"page": "Main", "visual": v, "offset": offset, "limit": limit});
    run(s, "visual.rows", p)["data"].clone()
}

const LEAVES: [(&str, &str); 3] = [
    ("Rows", "Product[Category]"),
    ("Rows", "Sales[Id]"),
    ("Values", "[Units]"),
];

fn expanded(mut steps: Vec<(&'static str, Value)>) -> Vec<(&'static str, Value)> {
    steps.insert(0, ("visual.expand", json!({"all": true})));
    steps
}

fn calculation(name: &str, e: &str) -> (&'static str, Value) {
    ("visual.calculation.add", json!({"name": name, "expression": e}))
}

fn share(role: &str, index: usize, of: &str) -> (&'static str, Value) {
    (
        "visual.show_value_as",
        json!({"role": role, "index": index, "as": of}),
    )
}

fn format(target: &str, series: &str, rule: Value) -> (&'static str, Value) {
    let more = (target == "background").then_some("values_and_totals");
    let p = json!({"target": target, "series": series, "rule": rule, "apply_to": more});
    ("visual.conditional", p)
}

fn scale(field: &str) -> Value {
    json!({"gradient": {"field": field, "min": "#ffffff", "mid": "#ffff00", "max": "#ff0000"}})
}

fn cases() -> Vec<Case> {
    let bars = json!({"data_bars": {"positive": "#118dff", "negative": "#ff0000"}});
    let icons = json!({"icons": {"field": "[Units]", "preset": "traffic", "thresholds": [3, 6]}});
    let rules =
        json!({"rules": {"field": "[Units]", "cases": [{"op": ">", "value": 5, "color": "#00ff00"}]}});
    let grand = "percent_of_grand_total";
    vec![
        case("pivotTable", &LEAVES, expanded(vec![])),
        // one member open, which the report spells otherwise than the model
        case(
            "pivotTable",
            &LEAVES,
            vec![("visual.expand", json!({"path": ["c2"]}))],
        ),
        case(
            "pivotTable",
            &[
                ("Rows", "Product[Product]"),
                ("Rows", "Sales[Id]"),
                ("Columns", "Sales[Region]"),
                ("Values", "[Units]"),
                ("Values", "[Total]"),
            ],
            expanded(vec![
                share("Values", 0, "percent_of_row_total"),
                share("Values", 1, "percent_of_column_total"),
            ]),
        ),
        case("pivotTable", &LEAVES, expanded(vec![share("Values", 0, grand)])),
        case(
            "pivotTable",
            &LEAVES,
            expanded(vec![
                calculation("Running", "RUNNINGSUM([Units], ROWS, HIGHESTPARENT)"),
                calculation("Of parent", "DIVIDE([Units], COLLAPSE([Units], ROWS))"),
                calculation("Before", "PREVIOUS([Units])"),
            ]),
        ),
        case(
            "pivotTable",
            &[
                ("Rows", "Product[Category]"),
                ("Rows", "Sales[Id]"),
                ("Values", "[Units]"),
                ("Values", "[Total]"),
                ("Values", "[Marked]"),
            ],
            expanded(vec![
                format("background", "[Total]", scale("[Total]")),
                format("data_bars", "[Units]", bars.clone()),
                format("icon", "[Marked]", icons.clone()),
            ]),
        ),
        case(
            "tableEx",
            &[
                ("Values", "Sales[Id]"),
                ("Values", "Product[Category]"),
                ("Values", "[Units]"),
                ("Values", "[Marked]"),
                ("Values", "[Total]"),
            ],
            vec![
                share("Values", 4, grand),
                calculation("Running", "RUNNINGSUM([Units])"),
                calculation("Mean", "MOVINGAVERAGE([Units], 5)"),
                calculation("Place", "RANK(DENSE, ORDERBY([Units], DESC))"),
                format("background", "[Marked]", scale("[Units]")),
                format("font_color", "[Units]", rules),
                format("data_bars", "[Units]", bars),
                format("icon", "[Marked]", icons),
                (
                    "visual.set_sort",
                    json!({"field": "[Units]", "direction": "desc"}),
                ),
            ],
        ),
        case(
            "clusteredColumnChart",
            &[("Category", "Sales[Key]"), ("Y", "[Units]")],
            vec![
                format("data_color", "[Units]", scale("[Total]")),
                (
                    "visual.analytics",
                    json!({"lines": [{"kind": "average"}, {"kind": "percentile", "percentile": 90},
                                      {"kind": "error_bars", "measure": "[Units]", "upper": "[High]", "lower": "[Low]"}]}),
                ),
            ],
        ),
        case(
            "barChart",
            &[
                ("Category", "Sales[Key]"),
                ("Series", "Sales[Region]"),
                ("Y", "[Marked]"),
            ],
            vec![share("Y", 0, grand)],
        ),
        case(
            "columnChart",
            &[("Category", "Sales[Key]"), ("Y", "[Units]"), ("Y", "[Total]")],
            vec![calculation("Running", "RUNNINGSUM([Units])")],
        ),
        case(
            "lineChart",
            &[
                ("Category", "Product[Product]"),
                ("Category", "Sales[Key]"),
                ("Y", "[Units]"),
            ],
            vec![],
        ),
        case(
            "columnChart",
            &[("Category", "Sales[Region]"), ("Y", "[Units]")],
            vec![("visual.small_multiples", json!({"field": "Sales[Key]"}))],
        ),
        case(
            "waterfallChart",
            &[
                ("Category", "Sales[Key]"),
                ("Breakdown", "Sales[Region]"),
                ("Y", "[Units]"),
            ],
            vec![],
        ),
        case(
            "lineChart",
            &[
                ("Category", "Sales[Id]"),
                ("Series", "Sales[Region]"),
                ("Y", "[Units]"),
            ],
            vec![],
        ),
        case(
            "slicer",
            &[("Values", "Sales[Key]"), ("Values", "Sales[Region]")],
            vec![],
        ),
    ]
}

/// Every kind of visual read in windows gives the same windows from a result held as columns past
/// the rows written one by one as from the smaller result written: rows, order, totals and
/// subtotals, percentages, visual calculations, conditional and dynamic formats, error bars and
/// lines. Written, the windows past the cap were refused.
#[test]
fn results_past_the_rows_written_give_the_windows_of_a_smaller_one() {
    let mut s = sales();
    let mut refused = 0;
    let mut other: Vec<String> = Vec::new();
    let all = cases();
    for (k, c) in all.iter().enumerate() {
        let v = made(&mut s, c);
        for (offset, limit) in [(0, 40), (990, 60), (1_700, 1_000), (2_980, 50), (50_000, 5)] {
            let mut read = |columns: bool, caps: (Option<usize>, Option<usize>)| {
                super::columns::set_columns_off(!columns);
                set_caps(caps.0, caps.1);
                let d = window(&mut s, &v, offset, limit);
                super::columns::set_columns_off(false);
                set_caps(None, None);
                d
            };
            let written = read(false, (None, None));
            let held = read(true, (Some(10_000), Some(1_000)));
            let past = read(false, (Some(1_000), Some(1_000)));
            refused += usize::from(past["status"] != "ok" || past.get("unread").is_some());
            // (the keys in one order; no style written is no style)
            let text = |d: &Value| {
                let d = d.as_object().into_iter().flatten();
                let keys: BTreeMap<&String, &Value> = d
                    .filter(|(k, v)| *k != "cell_styles" || **v != json!([]))
                    .collect();
                json!(keys).to_string()
            };
            let (a, b) = (text(&written), text(&held));
            if written["status"] != "ok" || a != b {
                let at = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
                let near = |t: &str| {
                    t.chars()
                        .skip(at.saturating_sub(60))
                        .take(200)
                        .collect::<String>()
                };
                other.push(format!(
                    "{k} {} from {offset}, at {at}:\n  written {}\n  held    {}",
                    c.kind,
                    near(&a),
                    near(&b)
                ));
            }
        }
    }
    assert!(other.is_empty(), "{}", other.join("\n"));
    assert!(refused > all.len(), "{refused}");
}

/// The texts and each visual's note of page `Main` as `report.render` draws it, with the visuals
/// scrolled to `scroll`.
fn drawn(s: &mut Session, scroll: Value) -> (Vec<String>, Vec<(String, String)>) {
    let p = json!({"page": "Main", "text_dump": true, "system_fonts": false, "scroll": scroll});
    let r = run(s, "report.render", p);
    let list = |k: &str| r["pages"][0][k].as_array().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let notes = list("visuals")
        .iter()
        .map(|v| (text(&v["name"]), text(&v["note"])))
        .collect();
    (list("texts").iter().map(|t| text(&t["t"])).collect(), notes)
}

/// A matrix, a chart or a table with visual calculations of more rows than are held is refused with
/// the reason, and drawn from its first rows says so on itself and in its note.
#[test]
fn a_visual_refused_past_the_rows_held_says_so() {
    let mut s = sales();
    let chart = made(
        &mut s,
        &case(
            "clusteredColumnChart",
            &[("Category", "Sales[Key]"), ("Y", "[Units]")],
            vec![],
        ),
    );
    let matrix = made(&mut s, &case("pivotTable", &LEAVES, expanded(vec![])));
    let sums = made(
        &mut s,
        &case(
            "tableEx",
            &[("Values", "Sales[Id]"), ("Values", "[Units]")],
            vec![calculation("Running", "RUNNINGSUM([Units])")],
        ),
    );
    let all = [&chart, &matrix, &sums];
    let (texts, notes) = drawn(&mut s, json!({}));
    assert!(
        !texts.iter().any(|t| t.starts_with("First rows only")),
        "{texts:?}"
    );
    assert!(notes.iter().all(|(_, n)| n.is_empty()), "{notes:?}");
    set_caps(Some(2_000), Some(2_000));
    for v in all {
        for offset in [0, 1_500] {
            let d = window(&mut s, v, offset, 1_000);
            assert_eq!(d["status"], "unsupported", "{d}");
            assert!(d["reason"].as_str().is_some_and(|r| !r.is_empty()), "{d}");
        }
    }
    let (texts, notes) = drawn(&mut s, json!({}));
    set_caps(None, None);
    let note = |v: &String| notes.iter().find(|(n, _)| n == v).map_or("", |(_, t)| t);
    for v in [&chart, &matrix] {
        assert!(note(v).contains("only the first 1000 rows"), "{notes:?}");
    }
    let said = texts
        .iter()
        .filter(|t| t.starts_with("First rows only: 1,000"))
        .count();
    assert_eq!(said, 2, "{texts:?}");
    // (it has no first rows either: none is right without the others)
    assert!(note(&sums).contains("more than 2000 rows"), "{notes:?}");
}

/// A table of more rows than the evaluators hold is read up to the last row written, says so, and
/// is drawn there wherever the reader scrolled past it.
#[test]
fn a_table_past_the_evaluators_is_read_up_to_the_rows_written() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model(60_000);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    let v = made(
        &mut s,
        &case(
            "tableEx",
            &[("Values", "Sales[Id]"), ("Values", "[Units]")],
            vec![],
        ),
    );
    super::set_cells_off(true);
    set_caps(None, Some(3_000));
    let [near, at, past] = [2_000, 2_600, 50_000].map(|offset| window(&mut s, &v, offset, 1_000));
    let (texts, notes) = drawn(&mut s, json!({&v: 50_000}));
    set_caps(None, None);
    super::set_cells_off(false);
    for d in [&near, &at, &past] {
        assert_eq!(d["status"], "ok", "{d}");
    }
    let ids = |d: &Value| -> Vec<i64> {
        let rows = d["rows"].as_array().into_iter().flatten();
        rows.filter_map(|r| r[0].as_f64()).map(|n| n as i64).collect()
    };
    assert_eq!(ids(&near), (2_001..=3_000).collect::<Vec<_>>());
    assert_eq!(ids(&at), (2_601..=3_000).collect::<Vec<_>>());
    assert_eq!(ids(&past), Vec::<i64>::new());
    for d in [&at, &past] {
        assert_eq!(d["unread"]["from"], 3_000, "{}", d["unread"]);
        assert!(
            d["unread"]["why"].as_str().is_some_and(|w| !w.is_empty()),
            "{}",
            d["unread"]
        );
    }
    assert!(texts.iter().any(|t| t.replace(',', "") == "3000"), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.starts_with("First rows only: 3,000")),
        "{texts:?}"
    );
    assert!(
        notes.iter().any(|(_, n)| n.contains("only the first 3000 rows")),
        "{notes:?}"
    );
}

/// A table of more groups than are evaluated at once gives each of its windows, and its rows are listed once for
/// each evaluation, not again for each way tried (G1068: ten million were listed four times, then the time of a visual was over
/// and the window was empty).
#[test]
fn a_window_of_too_many_groups_lists_them_once() {
    use super::general::storage::LISTINGS;
    let mut s = model(12_000);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    const FIELDS: [(&str, &str); 3] = [
        ("Values", "Sales[Region]"),
        ("Values", "Sales[Id]"),
        ("Values", "[Units]"),
    ];
    let v = made(&mut s, &case("tableEx", &FIELDS, vec![]));
    // the second is past the rows held of a table of too many: it is evaluated on its own, after them
    for (offset, evaluated) in [(0, 1), (5_000, 2)] {
        let whole = window(&mut s, &v, offset, 100);
        super::set_export_caps(Some(1_000), None);
        run(&mut s, "dax.clear_cache", json!({}));
        let before = LISTINGS.with(std::cell::Cell::get);
        let capped = window(&mut s, &v, offset, 100);
        let listed = LISTINGS.with(std::cell::Cell::get) - before;
        super::set_export_caps(None, None);
        assert_eq!(whole["rows"].as_array().map(Vec::len), Some(100), "{whole}");
        assert_eq!(whole["rows"], capped["rows"], "from {offset}");
        assert!(capped.get("stopped_after_s").is_none(), "{capped}");
        assert_eq!(listed, evaluated, "from {offset}");
    }
}

/// Budgets that hold the first rows and not the whole.
const LARGE_KB: [u32; 9] = [128, 192, 256, 384, 512, 640, 768, 1_024, 4_096];

/// The first rows of a table by several columns of many values are made where a grouping of every row has no room
/// (G1068: thirty million rows under 2 GB): only their own rows are added up.
#[test]
fn the_first_rows_of_many_groups_are_made_where_all_of_them_do_not_fit() {
    let mut s = model(12_000);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "Main"}),
    );
    const FIELDS: [(&str, &str); 3] = [
        ("Values", "Sales[Id]"),
        ("Values", "Sales[Region]"),
        ("Values", "[Units]"),
    ];
    // (a value of other rows too: how many rows the table has is not told without it, so that the whole is asked for first, G1154)
    const OTHERS: [(&str, &str); 3] = [
        ("Values", "Sales[Id]"),
        ("Values", "Sales[Region]"),
        ("Values", "[Region's]"),
    ];
    let e = "CALCULATE([Units], ALL(Sales[Id]))";
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Region's", "expression": e}),
    );
    for fields in [&FIELDS, &OTHERS] {
        let v = made(&mut s, &case("tableEx", fields, vec![]));
        let whole = window(&mut s, &v, 0, 100);
        assert_eq!(whole["status"], "ok", "{whole}");
        for cap in [Some(1_000), None] {
            super::set_export_caps(cap, None);
            for kb in LARGE_KB {
                run(&mut s, "dax.clear_cache", json!({}));
                run(&mut s, "dax.memory", json!({"query_budget": format!("{kb}K")}));
                let d = window(&mut s, &v, 0, 100);
                assert_eq!(d["rows"], whole["rows"], "{cap:?}, {kb} KB: {}", d["reason"]);
            }
            super::set_export_caps(None, None);
            run(&mut s, "dax.memory", json!({"query_budget": null}));
        }
    }
}

/// A window anywhere in a table of columns alone, of more rows than are kept whole, has the rows the whole result has there, and how many there
/// are in all: rows that several rows of the table share are one. The rows are gone through whole once for all the windows.
#[test]
fn a_window_deep_in_a_table_of_columns_is_the_one_of_the_whole_result() {
    let sorted = |by: &str| ("visual.set_sort", json!({"field": by, "direction": "desc"}));
    let filter = (
        "visual.filter",
        json!({"field": "Sales[Qty]", "op": ">", "value": 1}),
    );
    let shared: &[_] = &[
        ("Values", "Product[Category]"),
        ("Values", "Sales[Qty]"),
        ("Values", "Sales[Region]"),
    ];
    let each: &[_] = &[
        ("Values", "Sales[Region]"),
        ("Values", "Sales[Qty]"),
        ("Values", "Sales[Key]"),
    ];
    for (fields, steps) in [
        (each, vec![]),
        (each, vec![sorted("Sales[Qty]"), filter]),
        (shared, vec![sorted("Sales[Region]")]),
    ] {
        let c = case("tableEx", fields, steps);
        let mut s = sales();
        let v = made(&mut s, &c);
        let whole: Vec<Value> = (0..3)
            .flat_map(|k| {
                window(&mut s, &v, k * 1_000, 1_000)["rows"]
                    .as_array()
                    .unwrap()
                    .clone()
            })
            .collect();
        let all = whole.len();
        let mut s = sales();
        let v = made(&mut s, &c);
        let before = super::window_rows::COUNTED.with(std::cell::Cell::get);
        let most = all / 4;
        set_caps(Some(most), Some(most));
        let at = [most + 1, all / 2, all - 7, all / 3, all + 5];
        let got = at.map(|offset| window(&mut s, &v, offset, 20));
        set_caps(None, None);
        for (offset, d) in at.iter().zip(&got) {
            assert_eq!(d["status"], "ok", "{d}");
            let want = whole.iter().skip(*offset).take(20).cloned().collect::<Vec<_>>();
            assert_eq!(d["rows"], json!(want), "{fields:?} {offset}");
            assert_eq!(d["total_rows"], all, "{fields:?} {offset}");
            assert!(d["unread"].is_null(), "{d}");
        }
        let counted = super::window_rows::COUNTED.with(std::cell::Cell::get) - before;
        assert_eq!(counted, 1, "{fields:?}");
    }
}

/// A matrix window's subtotals keep the dynamic formats of their own rows: the first row of a window
/// is not the first of the result.
#[test]
fn a_matrix_windows_subtotals_keep_their_own_formats() {
    let mut s = sales();
    let v = made(
        &mut s,
        &case(
            "pivotTable",
            &[
                ("Rows", "Sales[Id]"),
                ("Rows", "Sales[Region]"),
                ("Values", "[Marked]"),
            ],
            expanded(vec![]),
        ),
    );
    for columns in [true, false] {
        super::columns::set_columns_off(!columns);
        let d = window(&mut s, &v, 3_001, 40);
        super::columns::set_columns_off(false);
        let levels = d["subtotals"].as_array().cloned().unwrap_or_default();
        let at = levels.iter().position(|l| l["rows"] == 1).unwrap();
        let rows = levels[at]["data"].as_array().cloned().unwrap_or_default();
        assert!(rows.len() >= 20, "{d}");
        let formats = &d["formats"];
        let of = |list: &Value| -> Vec<String> {
            let texts = |i: &Value| formats["texts"][i.as_u64().unwrap() as usize].clone();
            let list = list.as_array().into_iter().flatten();
            list.map(|i| texts(i).as_str().unwrap().to_string()).collect()
        };
        let want = |rows: &[Value]| -> Vec<&str> {
            let units = rows.iter().map(|r| r[2].as_f64().unwrap_or(f64::NAN));
            units
                .map(|u| if u > 6.0 { "0.00" } else { "#,0\" u\"" })
                .collect()
        };
        let column = &formats["columns"][0];
        assert_eq!(column["c"], 2, "{formats}");
        let got = of(&column["subtotals"][at]);
        assert_eq!(got, want(&rows), "columns {columns}: {rows:?}");
        assert!(got.iter().any(|f| *f != got[0]), "one format only: {got:?}");
        let leaves = d["rows"].as_array().cloned().unwrap_or_default();
        assert_eq!(
            of(&column["rows"]),
            want(&leaves),
            "columns {columns}: {leaves:?}"
        );
    }
}

/// With questions evaluated by blocks, whatever a visual shows is as without: its values, its formats, what its filters
/// by a measure and its first N keep, its calculations, the first rows of a long list; and none of it asks the evaluator.
#[test]
fn nothing_a_visual_shows_asks_the_evaluator_by_blocks() {
    let top = |of: &str, n: u32, by: &str| ("visual.filter", json!({"field": of, "top": n, "by": by}));
    let mut all = cases();
    let table: &[_] = &[
        ("Values", "Sales[Key]"),
        ("Values", "[Units]"),
        ("Values", "[Marked]"),
    ];
    all.push(case("tableEx", table, vec![top("Sales[Key]", 40, "[Total]")]));
    all.push(case(
        "tableEx",
        table,
        vec![top("Sales[Region]", 2, "Sum(Sales[Qty])")],
    ));
    all.push(case(
        "tableEx",
        table,
        vec![(
            "visual.filter",
            json!({"field": "[Total]", "op": ">", "value": 60}),
        )],
    ));
    all.push(case(
        "card",
        &[("Values", "[Marked]")],
        vec![top("Product[Category]", 2, "[Units]")],
    ));
    all.push(case(
        "tableEx",
        table,
        vec![(
            "visual.set_sort",
            json!({"field": "[Marked]", "direction": "desc"}),
        )],
    ));
    all.push(case(
        "pivotTable",
        &[
            ("Rows", "Sales[Region]"),
            ("Columns", "Product[Category]"),
            ("Values", "[Coded]"),
            ("Values", "[Middle]"),
        ],
        vec![],
    ));
    // (the format of its cells reads their context; an expression no other way answers over many cells)
    let coded = r##"IF(COUNTROWS(Sales) > 60, "0.0", FORMAT(SELECTEDMEASURE(), "0") & """ of """)"##;
    let more = |s: &mut Session| {
        for (id, p) in [
            (
                "measure.add",
                json!({"table": "Sales", "name": "Coded", "expression": "SUM(Sales[Qty])"}),
            ),
            (
                "measure.set",
                json!({"name": "Coded", "format_string_definition": coded}),
            ),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Middle",
                       "expression": "MEDIANX(FILTER(VALUES(Sales[Id]), [Units] > 2), [Total])"}),
            ),
        ] {
            run(s, id, p);
        }
    };
    let read = |c: &Case| -> Vec<Value> {
        let mut s = sales();
        more(&mut s);
        let v = made(&mut s, c);
        let out = [(0, 40), (990, 60), (2_980, 50)].map(|(offset, limit)| window(&mut s, &v, offset, limit));
        out.into()
    };
    let mut other = Vec::new();
    for (k, c) in all.iter().enumerate() {
        let before = read(c);
        super::general::entered::met();
        let (now, _) = super::general::batch::by_plan(|| read(c));
        let asked = super::general::entered::met();
        if before != now {
            let at = before.iter().zip(&now).find(|(a, b)| a != b);
            other.push(format!("{k} {}: {at:?}", c.kind));
        }
        if !asked.is_empty() {
            other.push(format!("{k} {}: asked from {asked:?}", c.kind));
        }
    }
    assert!(other.is_empty(), "{}", other.join("\n"));
}

/// By blocks, the values of every level of a matrix are made with those of its cells, whatever the measures: they are the ones each level
/// has when it is asked by itself.
#[test]
fn the_levels_of_a_matrix_are_made_with_its_cells() {
    let more = |s: &mut Session| {
        for (name, dax) in [
            ("Weighed", "SUMX(Sales, Sales[Qty] * 0.1)"),
            ("Different", "DISTINCTCOUNT(Sales[Qty])"),
            ("Scoped", "IF(ISINSCOPE(Product[Category]), [Total], -1)"),
            ("Most", "MAXX(FILTER(Sales, Sales[Qty] > 1), Sales[Qty] / 3)"),
        ] {
            run(
                s,
                "measure.add",
                json!({"table": "Sales", "name": name, "expression": dax}),
            );
        }
    };
    let fields: &[_] = &[
        ("Rows", "Sales[Region]"),
        ("Rows", "Sales[Key]"),
        ("Columns", "Product[Category]"),
        ("Columns", "Sales[Qty]"),
        ("Values", "[Weighed]"),
        ("Values", "[Different]"),
        ("Values", "[Scoped]"),
        ("Values", "[Most]"),
    ];
    let filter = (
        "visual.filter",
        json!({"field": "Sales[Qty]", "op": ">", "value": 1}),
    );
    for with in [vec![], vec![filter]] {
        let c = case("pivotTable", fields, with);
        let read = || {
            let mut s = sales();
            more(&mut s);
            let v = made(&mut s, &c);
            for role in ["Rows", "Columns"] {
                let all = json!({"page": "Main", "visual": v, "role": role, "all": true});
                run(&mut s, "visual.expand", all);
            }
            [(0, 40), (400, 60)].map(|(offset, limit)| window(&mut s, &v, offset, limit))
        };
        let before = read();
        let taken = super::general::level_values::taken();
        let (now, why) = super::general::batch::by_plan(read);
        assert!(why.is_none(), "{why:?}");
        // (each of three levels of rows by three of columns, but the cells)
        assert!(super::general::level_values::taken() >= taken + 8);
        assert!(!before[0]["subtotals"].is_null(), "{}", before[0]);
        assert_eq!(before, now);
    }
}

/// With questions evaluated by blocks, nothing else that evaluates DAX asks the evaluator either: a query's order by an
/// expression and where it starts, its own tables and columns, filters of every shape, calculated tables and columns, the
/// rows of the Data view, the filters of roles, an export past what is evaluated at once. The answers are the same.
#[test]
fn nothing_the_product_evaluates_asks_the_evaluator_by_blocks() {
    let ordered = "EVALUATE SUMMARIZECOLUMNS(Sales[Region], Product[Category], \"u\", [Units]) \
                   ORDER BY [u] * 2 + LEN(Sales[Region]), Product[Category] & \"x\" DESC";
    let queries = [
        ordered.to_string(),
        format!("{ordered} START AT 700"),
        "EVALUATE TOPN(5, VALUES(Sales[Id]), Sales[Id]) ORDER BY MOD(Sales[Id], 7), Sales[Id]".into(),
        "EVALUATE VALUES(Sales[Region]) ORDER BY [Units]".into(),
        "DEFINE VAR some = TREATAS({\"R1\", \"R2\"}, Sales[Region]) VAR few = FILTER(KEEPFILTERS(VALUES(Sales[Qty])), Sales[Qty] > 3) \
         TABLE T = SELECTCOLUMNS(Product, \"p\", Product[Product]) COLUMN T[l] = LEN(T[p]) \
         EVALUATE SUMMARIZECOLUMNS(Product[Category], some, few, \"u\", [Units]) EVALUATE T ORDER BY T[l] + 1, [p]"
            .into(),
        "EVALUATE ROW(\"a\", CALCULATE([Units], Sales[Qty] IN {1, 2}, KEEPFILTERS(Sales[Region] <> \"R3\")), \
         \"b\", CALCULATE([Units], ALL(Sales[Qty]), Sales[Qty] > 2 && Sales[Qty] < 7 || Sales[Qty] = 9), \
         \"c\", CALCULATE([Units], FILTER(ALL(Sales[Qty], Sales[Region]), Sales[Qty] > 5 || Sales[Region] = \"R1\")), \
         \"d\", CALCULATE([Units], ALLEXCEPT(Sales, Sales[Qty]), CROSSJOIN({1}, TREATAS({3, 4}, Sales[Qty]))), \
         \"e\", CALCULATE([Units], SEARCH(\"1\", Sales[Product], 1, 0) > 0, ISBLANK(Sales[Region])), \
         \"f\", COUNTROWS(ALL(Sales)), \"g\", COUNTROWS(ALLNOBLANKROW(Product[Category])), \
         \"h\", CONCATENATEX({(2, \"b\"), (1, \"a\")}, [Value2], \"-\", [Value1]))"
            .into(),
        // functions without a kernel, of values and of constants
        "EVALUATE ADDCOLUMNS(VALUES(Sales[Qty]), \"a\", NORM.DIST(Sales[Qty], 4, 2, TRUE()), \"b\", PMT(0.01, Sales[Qty] + 1, 100), \
         \"c\", COMBIN(10, Sales[Qty]), \"d\", PATHITEM(\"a|b|c\", Sales[Qty]), \"e\", IFERROR(FACT(Sales[Qty] - 5), -1), \
         \"f\", YEARFRAC(DATE(2024, 1, 1), DATE(2024, Sales[Qty], 1)), \"g\", FIXED(Sales[Qty] / 3, 1), \
         \"h\", ISAFTER(Sales[Qty], 4, ASC, 1, 2, DESC), \"i\", CONVERT(Sales[Qty], STRING) & GCD(12, 18))"
            .into(),
    ];
    let steps = |s: &mut Session| {
        let more = [
            (
                "table.add",
                json!({"name": "Made", "partition": {"source_type": "calculated", "expression":
                "ADDCOLUMNS(FILTER(ALL(Sales[Region], Sales[Qty]), Sales[Qty] > 2), \"u\", [Units], \"n\", RANKX(ALL(Sales[Region]), [Units]))"}}),
            ),
            (
                "column.add",
                json!({"table": "Sales", "name": "Band", "data_type": "string",
                "expression": "IF(Sales[Qty] > AVERAGE(Sales[Qty]), \"high\", \"low\") & RELATED(Product[Category])"}),
            ),
            ("role.add", json!({"name": "Some"})),
            (
                "role.set_filter",
                json!({"role": "Some", "table": "Sales",
                "filter_expression": "Sales[Qty] > 2 && LEFT(Sales[Region], 1) = \"R\" && RELATED(Product[Category]) <> \"C1\""}),
            ),
        ];
        for (id, p) in more {
            run(s, id, p);
        }
    };
    let read = || -> Vec<(String, Value)> {
        let mut s = sales();
        steps(&mut s);
        let mut out = Vec::new();
        let mut ask = |s: &mut Session, id: &str, p: Value| {
            let mut v = s.execute(id, &p).unwrap_or_else(|e| json!({"error": e}));
            if let Some(o) = v.as_object_mut() {
                o.remove("elapsed_ms");
            }
            out.push((format!("{id} {p}"), v));
        };
        for table in ["Made", "Sales"] {
            ask(&mut s, "table.rows", json!({"table": table, "limit": 60}));
        }
        for role in [false, true] {
            if role {
                run(
                    &mut s,
                    "view.interact",
                    json!({"action": "view_as", "roles": ["Some"]}),
                );
            }
            for q in &queries {
                ask(&mut s, "dax.evaluate", json!({"query": q}));
            }
        }
        out
    };
    let before = read();
    super::general::entered::met();
    let (now, _) = super::general::batch::by_plan(read);
    let asked = super::general::entered::met();
    for ((q, a), (_, b)) in before.iter().zip(&now) {
        assert!(a.get("error").is_none(), "{q}: {a}");
        assert_eq!(a, b, "{q}");
    }
    assert!(asked.is_empty(), "{asked:#?}");
}

/// By blocks, the rows of a list over columns of several tables past the caps are those of the whole result, and are found
/// among the combinations the facts hold: every crossing of a sale with every product was evaluated in turn, so that a
/// table of 10 million rows stopped at its 1,736th and its export at two minutes.
#[test]
fn a_list_over_several_tables_past_the_caps_reads_the_combinations_its_rows_hold() {
    let list: &[(&str, &str)] = &[
        ("Values", "Sales[Id]"),
        ("Values", "Product[Product]"),
        ("Values", "Product[Category]"),
        ("Values", "[Units]"),
    ];
    let sorted = |field: &str, direction: &str| {
        vec![("visual.set_sort", json!({"field": field, "direction": direction}))]
    };
    let kept = json!({"field": "Product[Category]", "not_in": ["C1"]});
    let all = [
        case("tableEx", list, vec![]),
        case("tableEx", list, sorted("Product[Product]", "desc")),
        case("tableEx", list, vec![("visual.filter", kept)]),
    ];
    for (i, c) in all.iter().enumerate() {
        let read = |capped: bool| {
            let mut s = sales();
            let v = made(&mut s, c);
            super::set_export_caps(capped.then_some(1), None);
            let windows = [(0, 40), (990, 60), (1_500, 50)].map(|(from, n)| window(&mut s, &v, from, n));
            super::set_export_caps(None, None);
            windows.map(|w| w["rows"].clone())
        };
        let (whole, _) = super::general::batch::by_plan(|| read(false));
        assert!(
            whole
                .iter()
                .all(|rows| rows.as_array().is_some_and(|r| r.len() >= 40)),
            "{i}: {whole:?}"
        );
        super::general::first::ASKED.with(|n| n.set(0));
        let (first, _) = super::general::batch::by_plan(|| read(true));
        assert_eq!(first, whole, "{i}");
        let asked = super::general::first::ASKED.with(std::cell::Cell::get);
        assert!((1..=ROWS * 3).contains(&asked), "{i}: {asked} combinations asked");
    }
}

//! BIcraft's table pack (docs/formats/table-pack.md, G274): the renderer's Rust layouts against
//! `table_pack_golden.json` (a case for each option and direction, hostile inputs), the visuals'
//! TypeScript layouts against the Rust under Node (a development check that prints a note and
//! passes when Node is missing), the packaged visuals run under Node with a stand-in host, and the
//! visuals in a report: added by name, drawn by `report.render`, clicked, and kept through PBIX and
//! PBIP. `BICRAFT_BLESS=1` rewrites the golden file from the Rust layouts.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{capabilities, find, install, package_bytes};
use bicraft_engine::table_pack::layout_script;
use bicraft_render::chart_pack;
use serde_json::{Map, Value, json};

use crate::chart_pack_tests::{DOM, has_node, package_json, same};
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A golden case: name, kind, input, width and height.
pub(crate) type Case = (&'static str, &'static str, Value, f64, f64);

const LONG: &str =
    "A name much longer than any card, button or column of this visual can ever hold on one line";

// ---------------------------------------------------------------------------------------------
// Golden layouts
// ---------------------------------------------------------------------------------------------

/// `rows` of cards over the measures Sales and Margin of the category `category` ("": none).
fn cards(rows: Value, category: &str) -> Value {
    json!({"rows": rows, "categoryName": category, "names": ["Sales", "Margin"], "formats": ["", "#,0", "0.0%"]})
}

/// `n` regions with their sales and margin.
fn regions(n: usize) -> Value {
    (0..n)
        .map(|i| json!([format!("Region {}", i + 1), 1250 * (i + 1), 0.05 * (i % 7) as f64]))
        .collect()
}

/// `input` with more keys.
fn with(mut input: Value, more: Value) -> Value {
    for (k, v) in more.as_object().unwrap() {
        input[k] = v.clone();
    }
    input
}

fn card_cases() -> Vec<Case> {
    let arabic = || {
        json!([
            ["الرياض", 125000, 0.21],
            ["جدة", 98000, 0.18],
            ["תל אביב (12)", 5200, -0.04],
            [null, null, null]
        ])
    };
    vec![
        (
            "card_one",
            "card",
            json!({"rows": [[null, 1234567]], "categoryName": "", "names": ["Sales"], "formats": ["", "#,0"]}),
            260.0,
            140.0,
        ),
        (
            "card_one_options",
            "card",
            json!({"rows": [[null, 1234567]], "categoryName": "", "names": ["Sales"], "formats": ["", "#,0"], "lang": "fr",
                   "text": {"labels": {"units": 1000000, "decimals": 2, "size": 28, "color": "#aa0000", "italic": true}},
                   "options": {"headingText": "Year to date", "headingColor": "#123456", "headingFamily": "Georgia",
                               "labelPosition": "above", "labelSize": 15, "labelColor": "#008000", "cardAlign": "end"}}),
            300.0,
            160.0,
        ),
        // each value's own dynamic format, the field's for one without
        (
            "card_own_formats",
            "card",
            json!({"rows": [["A", 1250000], ["B", -40], ["C", 7]], "categoryName": "K", "names": ["Sales"], "formats": ["", "#,0"],
                   "own": [null, ["#,0.0,,\" M€\"", "$#,0.00", null]]}),
            420.0,
            200.0,
        ),
        // no category: a card per field
        (
            "card_fields",
            "card",
            cards(json!([[null, 1250, 0.21]]), ""),
            420.0,
            120.0,
        ),
        (
            "card_fields_tall",
            "card",
            cards(json!([[null, 1250, 0.21]]), ""),
            140.0,
            320.0,
        ),
        ("card_rows", "card", cards(regions(6), "Region"), 640.0, 320.0),
        (
            "card_rows_columns",
            "card",
            with(
                cards(regions(5), "Region"),
                json!({"options": {"cardColumns": 2, "cardAlign": "center", "stylePreset": "minimal",
                                   "cardTitleColor": "#0000aa", "cardTitleSize": 16, "cardTitleFamily": "Georgia"}}),
            ),
            420.0,
            300.0,
        ),
        // more cards than room: by rows from the one the reader scrolled to
        (
            "card_scroll",
            "card",
            with(cards(regions(40), "Region"), json!({"first": 7})),
            420.0,
            260.0,
        ),
        (
            "card_scroll_end",
            "card",
            with(cards(regions(40), "Region"), json!({"first": 900})),
            200.0,
            260.0,
        ),
        (
            "card_rtl",
            "card",
            with(
                cards(arabic(), "المنطقة"),
                json!({"options": {"styleDirection": "rtl"}}),
            ),
            520.0,
            260.0,
        ),
        (
            "card_rtl_scroll",
            "card",
            with(
                cards(regions(40), "Region"),
                json!({"locale": "he-IL", "options": {"styleDirection": "auto", "headingText": "מכירות"}}),
            ),
            420.0,
            260.0,
        ),
        (
            "card_no_values",
            "card",
            with(
                cards(regions(3), "Region"),
                json!({"text": {"labels": {"show": false}}, "options": {"stylePreset": "bold"}}),
            ),
            420.0,
            160.0,
        ),
        (
            "card_long",
            "card",
            json!({"rows": [[LONG, LONG, true]], "categoryName": "C", "names": [LONG, ""], "formats": []}),
            180.0,
            110.0,
        ),
        (
            "text_card",
            "card",
            with(
                cards(regions(3), "Region"),
                json!({"text": crate::chart_pack_tests::text_set()}),
            ),
            520.0,
            160.0,
        ),
        (
            "text_card_hidden",
            "card",
            with(
                cards(regions(3), "Region"),
                json!({"text": crate::chart_pack_tests::text_hidden()}),
            ),
            520.0,
            160.0,
        ),
        ("card_small", "card", cards(regions(3), "Region"), 60.0, 40.0),
        (
            "card_hostile",
            "card",
            json!({"rows": [[{"a": 1}, "x\u{0}\ny", []], 5, null, [], ["2024-02-01T00:00:00", -0.0, 1e300]], "categoryName": "C",
                   "names": ["a", 5], "formats": [7, "0.0", "0.0E"], "first": -3, "text": 9,
                   "options": {"cardColumns": 1e9, "cardAlign": 7, "headingText": ["x"], "labelSize": 900}}),
            300.0,
            300.0,
        ),
        (
            "empty_card_fields",
            "card",
            json!({"rows": [[1, 2]], "names": []}),
            300.0,
            200.0,
        ),
        ("empty_card_tiny", "card", cards(regions(3), "Region"), 12.0, 12.0),
        ("empty_card_input", "card", json!(null), 300.0, 200.0),
    ]
}

/// The format options the built-in card, slicer and matrix have too (G151): a case per visual and
/// shape, each colour its own so that a test finds what drew it.
fn option_cases() -> Vec<Case> {
    let text = |prefix: &str, color: &str| {
        json!({format!("{prefix}Bold"): true, format!("{prefix}Italic"): true, format!("{prefix}Underline"): true,
               format!("{prefix}Color"): color})
    };
    let all = |parts: &[Value]| {
        let mut o = json!({});
        for p in parts {
            o = with(o, p.clone());
        }
        json!({"options": o})
    };
    let looks = json!({"cardFill": "#F0F8FF", "accentShow": true, "accentColor": "#C00001", "cardGap": 20, "cardPadding": 14,
                       "outlineShow": true, "outlineColor": "#00C002", "outlineWidth": 2});
    let one =
        json!({"rows": [[null, 1234567]], "categoryName": "", "names": ["Sales"], "formats": ["", "#,0"]});
    let items: Value = (0..9).map(|i| json!([format!("Item {i}")])).collect();
    let slicer = json!({"rows": items, "selected": ["Item 1"]});
    let own = json!({"itemChosenText": "#C00003", "itemBack": "#F0FFF0", "itemEdge": "#00C004", "itemGap": 10, "itemPadding": 20});
    let areas = [("North", 2), ("South", 0), ("West", 1)];
    let cells = json!({"valueFill": "#F0F0FF", "valueAlign": "start", "colHeadAlign": "center", "rowHeadFill": "#FFF0F5", "rowIndent": 30,
                       "totalColor": "#C00005", "verticalShow": true, "gridColor": "#00C006", "gridWidth": 2, "gridStyle": "dotted"});
    vec![
        (
            "option_card",
            "card",
            with(
                cards(regions(4), "Region"),
                all(&[
                    looks.clone(),
                    text("cardTitle", "#0000C1"),
                    text("label", "#0000C2"),
                ]),
            ),
            520.0,
            260.0,
        ),
        // the values in a colour of their own, and one a measure gives its row
        (
            "option_card_values",
            "card",
            with(
                cards(regions(3), "Region"),
                json!({"options": {"valueColor": "#AA0001"}, "fills": {"cards.valueColor": [null, "#00AA02", "no colour"]}}),
            ),
            520.0,
            260.0,
        ),
        (
            "option_card_values_ranked",
            "card",
            with(
                cards(regions(3), "Region"),
                json!({"options": {"valueColor": "#AA0001", "rankShow": true}, "fills": {"cards.valueColor": [null, "#00AA02"]}}),
            ),
            520.0,
            260.0,
        ),
        (
            "option_card_one",
            "card",
            with(one.clone(), all(std::slice::from_ref(&looks))),
            260.0,
            140.0,
        ),
        (
            "option_card_one_minimal",
            "card",
            with(
                one,
                all(&[
                    looks,
                    json!({"stylePreset": "minimal"}),
                    text("heading", "#0000C3"),
                    json!({"headingText": "Year"}),
                ]),
            ),
            260.0,
            140.0,
        ),
        (
            "option_slicer",
            "slicer",
            with(slicer.clone(), all(&[own.clone(), text("item", "#0000C4")])),
            220.0,
            200.0,
        ),
        (
            "option_slicer_buttons",
            "slicer",
            with(slicer, all(&[own, json!({"slicerMode": "buttons"})])),
            420.0,
            200.0,
        ),
        (
            "option_matrix",
            "matrix",
            with(
                matrix(&areas, 2, &["Sales", "Margin"]),
                all(&[
                    cells.clone(),
                    text("colHead", "#0000C5"),
                    text("rowHead", "#0000C6"),
                ]),
            ),
            680.0,
            260.0,
        ),
        (
            "option_matrix_bands_rtl",
            "matrix",
            with(
                matrix(&areas, 2, &["Sales"]),
                json!({"options": {"bands": true, "bandColor": "#FFFFE1", "colHeadAlign": "start", "valueAlign": "center",
                                   "verticalShow": true, "styleDirection": "rtl"}}),
            ),
            480.0,
            240.0,
        ),
    ]
}

/// Each of these options draws what it says (G151).
#[test]
fn the_options_of_the_card_the_slicer_and_the_matrix_reach_their_drawing() {
    let all = option_cases();
    let of = |name: &str| -> Vec<Value> {
        let (_, kind, input, w, h) = all.iter().find(|c| c.0 == name).unwrap();
        let out = chart_pack::layout(kind, input, *w, *h).json_scrolled();
        out["prims"].as_array().unwrap().clone()
    };
    let mut errors = Vec::new();
    for (name, key, value, at_least) in [
        ("option_card", "fill", "#F0F8FF", 4),
        ("option_card", "fill", "#C00001", 4),
        ("option_card", "stroke", "#00C002", 4),
        ("option_card_one", "fill", "#F0F8FF", 1),
        ("option_card_one", "fill", "#C00001", 1),
        ("option_card_one", "stroke", "#00C002", 1),
        ("option_card_one_minimal", "fill", "#F0F8FF", 1),
        ("option_card_one_minimal", "stroke", "#00C002", 1),
        ("option_slicer", "fill", "#F0FFF0", 4),
        ("option_slicer", "fill", "#C00003", 1),
        ("option_slicer_buttons", "fill", "#F0FFF0", 5),
        ("option_slicer_buttons", "stroke", "#00C004", 5),
        ("option_slicer_buttons", "fill", "#C00003", 1),
        ("option_matrix", "fill", "#F0F0FF", 6),
        ("option_matrix", "fill", "#FFF0F5", 6),
        ("option_matrix", "fill", "#C00005", 7),
        ("option_matrix", "stroke", "#00C006", 6),
        ("option_matrix_bands_rtl", "fill", "#FFFFE1", 3),
    ] {
        let n = of(name).iter().filter(|p| p[key] == value).count();
        if n < at_least {
            errors.push(format!(
                "{name}: {n} of {key} {value}, at least {at_least} expected"
            ));
        }
    }
    for (name, color) in [
        ("option_card", "#0000C1"),
        ("option_card", "#0000C2"),
        ("option_card_one_minimal", "#0000C3"),
        ("option_slicer", "#0000C4"),
        ("option_matrix", "#0000C5"),
        ("option_matrix", "#0000C6"),
    ] {
        let l = of(name);
        let texts: Vec<&Value> = l
            .iter()
            .filter(|p| p["t"] == "text" && p["fill"] == color)
            .collect();
        let styled = |p: &&&Value| p["weight"] == 700 && p["italic"] == true && p["underline"] == true;
        if texts.is_empty() || texts.iter().filter(styled).count() != texts.len() {
            errors.push(format!(
                "{name}: the texts in {color} are not bold, italic and underlined"
            ));
        }
    }
    // a level's members stand further in by the indent set
    let matrix = of("option_matrix");
    let x = |s: &str| {
        matrix
            .iter()
            .find(|p| p["text"] == s)
            .and_then(|p| p["x"].as_f64())
    };
    if !matches!((x("North"), x("North 1")), (Some(a), Some(b)) if b - a > 25.0) {
        errors.push("option_matrix: the indent".into());
    }
    assert!(errors.is_empty(), "{}", errors.join("; "));
}

/// A list closes up, and buttons take more columns, rather than scroll when everything can fit;
/// with too many items, or a padding set, they scroll.
#[test]
fn a_slicer_scrolls_only_when_its_items_cannot_fit() {
    let scrolls = |n: usize, options: Value| {
        let rows: Vec<Value> = (0..n).map(|i| json!([format!("Item {i}")])).collect();
        let out = chart_pack::layout("slicer", &json!({"rows": rows, "options": options}), 300.0, 200.0);
        let shown = out.hits.iter().filter(|h| h["part"] == "item").count();
        (!out.scroll.is_empty(), shown)
    };
    assert_eq!(scrolls(9, json!({})), (false, 9));
    assert!(scrolls(9, json!({"itemPadding": 14})).0);
    assert!(scrolls(30, json!({})).0);
    assert_eq!(scrolls(16, json!({"slicerMode": "buttons"})), (false, 16));
}

fn slicer_cases() -> Vec<Case> {
    let items = |n: usize| -> Value { (0..n).map(|i| json!([format!("Item {i}")])).collect() };
    let hebrew = || json!([["الرياض"], ["جدة"], [null], ["תל אביב (12)"], ["جدة"], [LONG]]);
    vec![
        (
            "slicer_list",
            "slicer",
            json!({"rows": items(5), "selected": ["ITEM 1", "Item 3"]}),
            200.0,
            200.0,
        ),
        (
            "slicer_list_options",
            "slicer",
            json!({"rows": items(40), "selected": ["Item 1"], "inverted": true, "first": 12, "lang": "fr", "options": {
                "selectAll": true, "searchBox": true, "itemSize": 15, "itemColor": "#003366", "itemFamily": "Georgia",
                "itemFill": "#aa0000", "headingText": "Région"}}),
            220.0,
            260.0,
        ),
        // a search: the items that hold it, whatever the letters' case, without "Select all"
        (
            "slicer_search",
            "slicer",
            json!({"rows": items(40), "query": " EM 1", "options": {"searchBox": true, "selectAll": true}}),
            200.0,
            260.0,
        ),
        (
            // typed without its accents
            "slicer_search_marks",
            "slicer",
            json!({"rows": [["Évreux"], ["Łódź"], ["Paris"]], "query": "evr", "options": {"searchBox": true}}),
            160.0,
            200.0,
        ),
        (
            "slicer_search_nothing",
            "slicer",
            json!({"rows": items(4), "query": "zz", "options": {"searchBox": true}}),
            200.0,
            200.0,
        ),
        (
            "slicer_single",
            "slicer",
            json!({"rows": items(4), "selected": ["Item 2"], "options": {"single": true, "selectAll": true, "stylePreset": "minimal"}}),
            200.0,
            160.0,
        ),
        (
            "slicer_buttons",
            "slicer",
            json!({"rows": items(30), "selected": ["Item 0", "Item 4"], "first": 5, "options": {"slicerMode": "buttons", "selectAll": true}}),
            420.0,
            150.0,
        ),
        (
            "slicer_buttons_rtl",
            "slicer",
            json!({"rows": hebrew(), "selected": ["جدة"], "options": {"slicerMode": "buttons", "slicerColumns": 2, "styleDirection": "rtl", "stylePreset": "bold"}}),
            300.0,
            160.0,
        ),
        (
            "slicer_rtl",
            "slicer",
            json!({"rows": hebrew(), "selected": ["جدة", null], "locale": "ar-SA", "options": {"styleDirection": "auto", "selectAll": true, "searchBox": true}}),
            200.0,
            170.0,
        ),
        (
            "slicer_values",
            "slicer",
            json!({"rows": [[2024], [2025.5], [true], ["2024-02-01T00:00:00"], [-0.0], [0]], "formats": [""], "selected": [2024, 0, true]}),
            200.0,
            220.0,
        ),
        (
            "slicer_hostile",
            "slicer",
            json!({"rows": [5, null, [], [{"a": 1}], [[1]], ["x\u{0}\ny"]], "selected": {"a": 1}, "query": 7, "first": "x",
                   "options": {"slicerMode": 9, "slicerColumns": -4, "itemSize": 1e9, "searchBox": 1}}),
            90.0,
            60.0,
        ),
        // a choice spelled otherwise, found in the model's language
        (
            "slicer_turkish",
            "slicer",
            json!({"rows": [["ilik"], ["ılık"], ["soğuk"]], "selected": ["ILIK"], "options": {"modelLanguage": "tr-TR"}}),
            200.0,
            120.0,
        ),
        ("slicer_no_row", "slicer", json!({"rows": []}), 200.0, 100.0),
        (
            "empty_slicer_tiny",
            "slicer",
            json!({"rows": items(3)}),
            20.0,
            20.0,
        ),
    ]
}

/// A matrix's input: `areas` with `cities` each (an area without any closed), `years` as columns
/// with a total, over the values `names`.
fn matrix(areas: &[(&str, usize)], years: usize, names: &[&str]) -> Value {
    let mut cols = Vec::new();
    for y in 0..=years {
        let (path, id) = if y == years {
            (json!("Total"), 1_000_000_000)
        } else {
            (json!((2020 + y).to_string()), y)
        };
        for v in 0..names.len() {
            cols.push(json!({"path": [path], "ids": [id], "v": v}));
        }
    }
    let n = cols.len();
    let cells = |k: usize| -> Value {
        (0..n)
            .map(|c| {
                if (k + c) % 9 == 5 {
                    Value::Null
                } else {
                    json!((k * 731 + c * 97) % 50_000)
                }
            })
            .collect()
    };
    let mut body = Vec::new();
    for (area, cities) in areas {
        let state = if *cities > 0 { "open" } else { "closed" };
        body.push(
            json!({"depth": 0, "label": area, "state": state, "total": false, "cells": cells(body.len())}),
        );
        for c in 0..*cities {
            body.push(json!({"depth": 1, "label": format!("{area} {}", c + 1), "state": "", "total": false, "cells": cells(body.len())}));
        }
    }
    body.push(json!({"depth": 0, "label": "Total", "state": "", "total": true, "cells": cells(body.len())}));
    json!({"body": body, "cols": cols, "names": names, "formats": ["#,0", "0.0"], "rowName": "Area"})
}

/// `rows` regions over `n` months and their total: some months blank, some regions under zero.
fn months(rows: usize, n: usize) -> Value {
    let mut cols: Vec<Value> = (0..n)
        .map(|m| {
            let day = format!("2025-{:02}-01T00:00:00", m + 1);
            json!({"path": [format!("{:02}/2025", m + 1)], "ids": [m], "v": 0, "at": day})
        })
        .collect();
    cols.push(json!({"path": ["Total"], "ids": [1_000_000_000], "v": 0}));
    let line = |r: usize, total: bool| {
        let mut cells: Vec<Value> = (0..n)
            .map(|m| match (r * 5 + m) % 7 {
                3 if r == 1 => Value::Null,
                k => json!(k * 10 + r),
            })
            .collect();
        cells.push(json!(if r == 2 { -140 } else { 1200 - 90 * r as i64 }));
        let label = if total {
            "Total".to_string()
        } else {
            format!("Region {}", r + 1)
        };
        json!({"depth": 0, "label": label, "state": "", "total": total, "cells": cells})
    };
    let mut body: Vec<Value> = (0..rows).map(|r| line(r, false)).collect();
    body.push(line(rows, true));
    json!({"body": body, "cols": cols, "names": ["Sales"], "formats": ["#,0"], "rowName": "Region"})
}

/// The columns share the width there is, from edge to edge; a bar is as long as its value, on one
/// scale down the column, and stops before the figures; the months are one line for each row, broken
/// at a blank; the total stands under a stroke.
#[test]
fn a_matrix_uses_its_width_and_draws_bars_and_lines() {
    let w = 480.0;
    let out = chart_pack::layout(
        "matrix",
        &with(
            months(4, 12),
            json!({"options": {"barsShow": true, "lineShow": true}}),
        ),
        w,
        260.0,
    )
    .json();
    let prims = out["prims"].as_array().unwrap();
    let hits = out["hits"].as_array().unwrap();
    let num = |p: &Value, k: &str| p[k].as_f64().unwrap();
    let of = |r: u64, part: &str| {
        let h = hits.iter().find(|h| h["r"] == r && h["part"] == part).unwrap();
        let with: Vec<&Value> = h["with"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &prims[i.as_u64().unwrap() as usize])
            .collect();
        (&prims[h["prim"].as_u64().unwrap() as usize], with)
    };
    let (zone, _) = of(0, "cell");
    assert!(num(zone, "x") + num(zone, "w") > w - 10.0, "{zone}");
    let bar = |r: u64| {
        let (_, with) = of(r, "cell");
        let (bar, text) = (with[0], with[1]);
        let figures = text["text"].as_str().unwrap().len() as f64 * num(text, "size") * 0.55;
        assert!(
            num(bar, "x") + num(bar, "w") <= num(text, "x") - figures,
            "{bar} {text}"
        );
        (num(bar, "x"), num(bar, "w"))
    };
    let (a, b, under) = (bar(0), bar(1), bar(2));
    assert!((a.1 / b.1 - 1200.0 / 1110.0).abs() < 0.01, "{a:?} {b:?}");
    assert!(
        (under.0 + under.1 - a.0).abs() < 0.05,
        "one under zero ends where the others start"
    );
    let paths = |r: u64| of(r, "line").1.iter().filter(|p| p["t"] == "path").count();
    assert_eq!(paths(0), 1);
    assert!(paths(1) > 1, "broken at the blank months");
    let grey = prims.iter().filter(|p| p["role"] == "band").count();
    assert_eq!(grey, 1, "the headers alone have a ground");
}

/// A width set for a value's columns is theirs, the others share what is left; the one width for all
/// gives way to it (G274).
#[test]
fn the_columns_of_a_value_take_the_width_set_for_them() {
    let of = |options: Value| -> Vec<f64> {
        let input = with(
            matrix(&[("North", 1), ("South", 0)], 2, &["Sales", "Margin"]),
            json!({"options": options}),
        );
        let out = chart_pack::layout("matrix", &input, 700.0, 240.0).json();
        let row = |h: &&Value| h["r"] == 0 && h["part"] == "cell";
        let hits = out["hits"].as_array().unwrap().iter().filter(row);
        let zone = |h: &Value| out["prims"][h["prim"].as_u64().unwrap() as usize]["w"].as_f64();
        hits.map(|h| zone(h).unwrap()).collect()
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1.5;
    let one = of(json!({"columnWidths": "margin = 60"}));
    // (the last cell is blank)
    assert_eq!(one.len(), 5, "{one:?}");
    for (i, w) in one.iter().enumerate() {
        assert!(if i % 2 == 1 { near(*w, 60.0) } else { *w > 100.0 }, "{one:?}");
    }
    let over = of(json!({"columnWidths": "Margin = 60", "columnWidth": 85}));
    assert!(near(over[0], 85.0) && near(over[1], 60.0), "{over:?}");
}

fn matrix_cases() -> Vec<Case> {
    let few = [("North", 2), ("South", 0), ("West", 1)];
    let many = [("North", 12), ("South", 0), ("West", 25), ("East", 4)];
    let mut one = matrix(&few, 0, &["Sales"]);
    one["cols"] = json!([{"path": [], "ids": [], "v": 0}]);
    let mut dynamic = matrix(&few, 2, &["Sales"]);
    dynamic["body"][0]["formats"] = json!([null, "#,0.0 \"kg\"", 5]);
    dynamic["body"][4]["formats"] = json!(["\"total\" 0", "", "0.0,,\" M\""]);
    let two_levels = json!({
        "body": [{"depth": 0, "label": "", "state": "", "total": false, "cells": [1, 2, 3, 4, 5]}],
        "cols": [{"path": ["2024", "Q1"], "ids": [0, 1], "v": 0}, {"path": ["2024", "Q2"], "ids": [0, 2], "v": 0},
                 {"path": ["2024", "Total"], "ids": [0, 1_000_000_000], "v": 0}, {"path": ["2025"], "ids": [3], "v": 0},
                 {"path": ["Total"], "ids": [1_000_000_000], "v": 0}],
        "names": ["Sales"], "formats": ["#,0"], "rowName": ""
    });
    vec![
        (
            "matrix_small",
            "matrix",
            matrix(&few, 2, &["Sales"]),
            480.0,
            240.0,
        ),
        ("matrix_no_columns", "matrix", one, 300.0, 200.0),
        ("matrix_two_levels", "matrix", two_levels, 480.0, 120.0),
        (
            "matrix_scrolled",
            "matrix",
            with(
                matrix(&many, 8, &["Sales", "Margin"]),
                json!({"first": 9, "firstAcross": 3}),
            ),
            480.0,
            240.0,
        ),
        (
            "matrix_scrolled_end",
            "matrix",
            with(
                matrix(&many, 8, &["Sales", "Margin"]),
                json!({"first": 9000, "firstAcross": 9000}),
            ),
            480.0,
            240.0,
        ),
        (
            "matrix_options",
            "matrix",
            with(
                matrix(&few, 3, &["Sales", "Margin"]),
                json!({
                    "text": {"labels": {"units": 1000, "decimals": 1, "size": 14, "color": "#003366"}},
                    "options": {"rowHeadWidth": 150, "columnWidth": 60, "rowPadding": 4, "bands": true, "gridColor": "#ff0000",
                                "gridWidth": 2, "gridStyle": "dashed", "axisColor": "#00aa00", "colHeadFill": "#ddeeff",
                                "colHeadColor": "#112233", "colHeadSize": 15, "colHeadFamily": "Georgia", "rowHeadColor": "#332211",
                                "rowHeadSize": 13, "totalFill": "#ffeedd", "headingText": "Sales by area", "stylePreset": "minimal"}
                }),
            ),
            620.0,
            260.0,
        ),
        // formats of their own for some values (a dynamic format), the column's for the others
        ("matrix_formats", "matrix", dynamic, 480.0, 240.0),
        (
            "matrix_rtl",
            "matrix",
            with(
                matrix(
                    &[("الرياض", 2), ("ירושלים (12)", 0), (LONG, 1)],
                    3,
                    &["المبيعات", "ממוצע"],
                ),
                json!({"options": {"styleDirection": "rtl", "bands": true}}),
            ),
            620.0,
            260.0,
        ),
        (
            "matrix_rtl_scrolled",
            "matrix",
            with(
                matrix(&many, 8, &["Sales", "Margin"]),
                json!({"first": 9, "firstAcross": 3, "locale": "he-IL", "options": {"styleDirection": "auto"}}),
            ),
            480.0,
            240.0,
        ),
        (
            "matrix_narrow",
            "matrix",
            matrix(&many, 2, &["Sales"]),
            90.0,
            90.0,
        ),
        ("matrix_low", "matrix", matrix(&many, 2, &["Sales"]), 300.0, 44.0),
        // room for one row under the headers: the first rows, and the total by scrolling
        (
            "matrix_one_row",
            "matrix",
            matrix(&many, 2, &["Sales"]),
            300.0,
            66.0,
        ),
        (
            "matrix_one_row_end",
            "matrix",
            with(matrix(&many, 2, &["Sales"]), json!({"first": 9000})),
            300.0,
            66.0,
        ),
        (
            "matrix_value_widths",
            "matrix",
            with(
                matrix(&few, 2, &["Sales", "Margin"]),
                json!({"options": {"columnWidths": " sales = 110; Gone = 5; Margin = 40x; Margin = 45; Margin = 200; = 3"}}),
            ),
            620.0,
            240.0,
        ),
        (
            "text_matrix",
            "matrix",
            with(
                matrix(&few, 2, &["Sales"]),
                json!({"text": crate::chart_pack_tests::text_set()}),
            ),
            480.0,
            240.0,
        ),
        (
            "text_matrix_hidden",
            "matrix",
            with(
                matrix(&few, 2, &["Sales"]),
                json!({"text": crate::chart_pack_tests::text_hidden()}),
            ),
            480.0,
            240.0,
        ),
        (
            "matrix_hostile",
            "matrix",
            json!({"body": [null, 5, {"depth": 1e9, "label": 7, "state": "ajar", "cells": {"0": 1}},
                            {"depth": -2, "label": "x\u{0}y", "state": "open", "total": "yes", "cells": [[1], {"a": 1}, "text", true, 1e300]}],
                   "cols": [null, {"path": "x"}, {"path": [1, null, "a", "b", "c", "d", "e", "f", "g", "h"], "ids": [-1, 1e300], "v": 99},
                            {"path": [], "v": -1}, 7],
                   "names": {"0": "a"}, "formats": 3, "rowName": [], "first": [], "firstAcross": -5,
                   "options": {"rowHeadWidth": 1e9, "columnWidth": -3, "rowPadding": "a"}}),
            300.0,
            320.0,
        ),
        // bars in the cells of a value, some under zero, and a line for each row over its months
        (
            "matrix_bars_line",
            "matrix",
            with(
                months(4, 12),
                json!({"options": {"barsShow": true, "lineShow": true}}),
            ),
            480.0,
            260.0,
        ),
        (
            "matrix_bars_line_rtl_dark",
            "matrix",
            with(
                months(4, 12),
                json!({"theme": {"colors": ["#8BBAFF"], "background": "#1F1F1F"}, "options": {
                    "barsShow": true, "barsValue": " sales ", "lineShow": true, "styleDirection": "rtl",
                    "barsColor": "#5588CC", "barsNegative": "#CC5555", "lineColor": "#55CC88"}}),
            ),
            480.0,
            260.0,
        ),
        (
            "matrix_bars_columns",
            "matrix",
            with(
                matrix(&few, 3, &["Sales", "Margin"]),
                json!({"options": {"barsShow": true, "barsValue": "Margin", "valueAlign": "start"}}),
            ),
            900.0,
            260.0,
        ),
        (
            "matrix_line_no_date",
            "matrix",
            with(
                matrix(&few, 3, &["Sales"]),
                json!({"options": {"lineShow": true, "barsShow": true, "barsValue": "Profit"}}),
            ),
            620.0,
            260.0,
        ),
        (
            "matrix_line_one_month",
            "matrix",
            with(months(2, 1), json!({"options": {"lineShow": true}})),
            300.0,
            200.0,
        ),
        (
            "matrix_line_scrolled",
            "matrix",
            with(
                months(900, 12),
                json!({"first": 400, "firstAcross": 1, "options": {"lineShow": true, "barsShow": true}}),
            ),
            200.0,
            200.0,
        ),
        (
            "empty_matrix",
            "matrix",
            json!({"body": [], "cols": []}),
            300.0,
            200.0,
        ),
        (
            "empty_matrix_tiny",
            "matrix",
            matrix(&few, 2, &["Sales"]),
            20.0,
            20.0,
        ),
    ]
}

pub(crate) fn cases() -> Vec<Case> {
    let mut l = card_cases();
    l.extend(slicer_cases());
    l.extend(matrix_cases());
    l.extend(option_cases());
    l.extend(crate::story_tests::card_cases());
    l
}

fn golden_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/table_pack_golden.json")
}

/// The golden file's text: one primitive, hit or scroll bar per line.
fn golden_text(got: &Map<String, Value>) -> String {
    let list = |v: &Value| {
        let items: Vec<String> = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| format!("      {x}"))
            .collect();
        if items.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n{}\n    ]", items.join(",\n"))
        }
    };
    let cases: Vec<String> = got
        .iter()
        .map(|(k, v)| {
            format!(
                "  {}: {{\n    \"prims\": {},\n    \"hits\": {},\n    \"scroll\": {}\n  }}",
                json!(k),
                list(&v["prims"]),
                list(&v["hits"]),
                list(&v["scroll"])
            )
        })
        .collect();
    format!("{{\n{}\n}}\n", cases.join(",\n"))
}

fn rust_results() -> Map<String, Value> {
    cases()
        .into_iter()
        .map(|(name, kind, input, w, h)| {
            (
                name.to_string(),
                chart_pack::layout(kind, &input, w, h).json_scrolled(),
            )
        })
        .collect()
}

#[test]
fn the_rust_layouts_match_the_golden_file() {
    let got = rust_results();
    let path = golden_path();
    if bicraft_env::var_os("BICRAFT_BLESS").is_some() {
        std::fs::write(&path, golden_text(&got)).unwrap();
    }
    let want: Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (BICRAFT_BLESS=1 writes it)", path.display())),
    )
    .unwrap();
    same(&Value::Object(got.clone()), &want, "golden").unwrap();
    for (name, v) in &got {
        let n = v["prims"].as_array().unwrap().len() as u64;
        // (no word has room in 12 x 12 px)
        assert!(
            n > 0 || name == "empty_card_tiny",
            "{name}: an empty box without a word"
        );
        assert_eq!(
            crate::chart_pack_tests::draws_nothing(&v["prims"]),
            // (one low enough for its headers alone says that it has no room)
            name.starts_with("empty") || name == "matrix_low",
            "{name}: {n} primitives"
        );
        // every hit names drawn primitives
        for h in v["hits"].as_array().unwrap() {
            let with = h["with"].as_array().cloned().unwrap_or_default();
            for p in with.iter().chain([&h["prim"]]) {
                assert!(p.as_u64().unwrap() < n, "{name}: {h}");
            }
        }
    }
}

/// Runs `script` under Node and returns the JSON it writes to its second argument, its first
/// `given`.
fn node(name: &str, script: &str, given: &Value) -> Value {
    let dir = TempDir::new(name);
    let (path, input, out) = (dir.join("run.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&path, script).unwrap();
    std::fs::write(&input, given.to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&path, &input, &out])
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap()
}

#[test]
fn the_typescript_layouts_match_the_rust_ones() {
    if !has_node() {
        eprintln!(
            "note: node is not on the PATH; the TypeScript layouts are not compared (development check)"
        );
        return;
    }
    let given: Vec<Value> = cases()
        .into_iter()
        .map(|(name, kind, input, w, h)| json!({"name": name, "kind": kind, "input": input, "w": w, "h": h}))
        .collect();
    let script = format!(
        "var M = {}\nvar fs = require('fs'), out = {{}};\n\
         JSON.parse(fs.readFileSync(process.argv[2], 'utf8')).forEach(function (c) {{\n\
           var o = M.layout(c.kind, c.input, c.w, c.h);\n\
           out[c.name] = {{prims: o.prims, hits: o.hits, scroll: o.scroll}};\n\
         }});\nfs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
        layout_script().unwrap()
    );
    let ts = node("table-pack-ts", &script, &Value::Array(given));
    let errors: Vec<String> = rust_results()
        .iter()
        .filter_map(|(name, v)| same(v, &ts[name], name).err())
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// A text's left and right ends, its width estimated as the layouts do.
fn ends(p: &Value) -> (f64, f64) {
    let (x, size) = (p["x"].as_f64().unwrap(), p["size"].as_f64().unwrap());
    let wd = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.55;
    match p["anchor"].as_str().unwrap() {
        "start" => (x, x + wd),
        "end" => (x - wd, x),
        _ => (x - wd / 2.0, x + wd / 2.0),
    }
}

/// Every text stays inside the visual and every number drawn is finite, whatever the input.
#[test]
fn texts_stay_inside_and_numbers_are_finite() {
    let mut errors = Vec::new();
    for (name, _, _, w, h) in cases() {
        let out = &rust_results()[name];
        for p in out["prims"].as_array().unwrap() {
            assert!(!p.to_string().contains("null"), "{name}: {p}");
            if p["t"] == "text" {
                let (l, r) = ends(p);
                let (y, size) = (p["y"].as_f64().unwrap(), p["size"].as_f64().unwrap());
                if l < -0.02 || r > w + 0.02 || y - size / 2.0 < -0.5 || y + size / 2.0 > h + 0.5 {
                    errors.push(format!("{name}: {p} outside {w}x{h}"));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn laid(name: &str) -> Value {
    rust_results()[name].clone()
}

/// The texts drawn, in order.
fn texts(v: &Value) -> Vec<String> {
    v["prims"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["text"].as_str().map(str::to_string))
        .collect()
}

/// More cards than room scroll by rows from the reader's card; a visual read from right to left
/// has its first card, its texts' anchors and its scroll bar on the other side.
#[test]
fn cards_scroll_and_turn() {
    let s = laid("card_scroll");
    let bar = &s["scroll"][0];
    let (first, per) = (bar["first"].as_u64().unwrap(), bar["per"].as_u64().unwrap());
    assert!(
        per >= 2 && first.is_multiple_of(per) && first <= 7 && first + per > 7,
        "{bar}"
    );
    assert!(texts(&s).contains(&format!("Region {}", first + 1)));
    assert!(!texts(&s).contains(&"Region 1".to_string()));
    assert!(texts(&laid("card_scroll_end")).contains(&"Region 40".to_string()));
    let (ltr, rtl) = (laid("card_scroll"), laid("card_rtl_scroll"));
    let x = |v: &Value| v["scroll"][0]["bar"][0].as_f64().unwrap();
    assert!(x(&ltr) > 400.0 && x(&rtl) < 1.0);
    let at = |v: &Value, t: &str| {
        let l = v["prims"].as_array().unwrap();
        ends(l.iter().find(|p| p["text"] == t).unwrap()).0
    };
    assert!(at(&rtl, "Region 1") > at(&rtl, "Region 2"));
    assert!(at(&ltr, "Region 7") < at(&ltr, "Region 8"));
}

/// A list slicer's marks: how many items are chosen, where they stand and what a search leaves.
#[test]
fn a_slicer_shows_its_choice_and_its_search() {
    let states = |v: &Value| -> Vec<(String, u64)> {
        v["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["part"] != "search")
            .map(|h| {
                (
                    h["label"].as_str().unwrap().to_string(),
                    h["state"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let on = |v: &Value| -> Vec<String> { states(v).into_iter().filter(|s| s.1 == 1).map(|s| s.0).collect() };
    assert_eq!(on(&laid("slicer_list")), ["Item 1", "Item 3"]);
    // the left out value's filter: every other item is chosen
    let inverted = laid("slicer_list_options");
    assert!(
        on(&inverted).len() > 5 && states(&inverted).iter().all(|s| s.1 == 1),
        "{inverted}"
    );
    // Select all is mixed while some items are chosen, and over every value, not those in view
    assert_eq!(states(&laid("slicer_buttons_rtl")).len(), 5);
    assert_eq!(states(&laid("slicer_rtl"))[0], ("Select all".to_string(), 2));
    let found = states(&laid("slicer_search"));
    assert!(
        !found.is_empty() && found.iter().all(|s| s.0.starts_with("Item 1")),
        "{found:?}"
    );
    assert!(texts(&laid("slicer_search_marks")).contains(&"Évreux".to_string()));
    assert!(texts(&laid("slicer_search_nothing")).contains(&"No item".to_string()));
    // one choice only: no "Select all", round marks
    let single = laid("slicer_single");
    assert_eq!(states(&single).len(), 4);
    assert!(
        single["prims"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["t"] == "circle")
    );
    // equal numbers are one item
    assert_eq!(states(&laid("slicer_values")).len(), 5);
    // the check mark keeps its shape from right to left: it still rises to the right
    let mark = laid("slicer_rtl");
    let path = mark["prims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["t"] == "path")
        .unwrap()
        .clone();
    let x = |i: usize| path["points"][i][0].as_f64().unwrap();
    assert!(x(0) < x(1) && x(1) < x(2), "{path}");
}

/// The matrix's headers and grand total stay in place while its rows and columns scroll, and
/// from right to left its row names stand at the right, the first column beside them.
#[test]
fn a_matrix_keeps_its_headers_in_place_and_turns() {
    let find = |v: &Value, t: &str| -> Option<(f64, f64)> {
        let l = v["prims"].as_array().unwrap();
        let p = l.iter().find(|p| p["text"] == t)?;
        Some((p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
    };
    let (top, mid, end) = (
        laid("matrix_small"),
        laid("matrix_scrolled"),
        laid("matrix_scrolled_end"),
    );
    for v in [&top, &mid, &end] {
        assert!(find(v, "Area").is_some() && find(v, "Sales").is_some() == (v != &top));
    }
    assert_eq!(find(&mid, "Area"), find(&end, "Area"));
    let foot = |v: &Value| {
        let l = v["hits"].as_array().unwrap();
        let h = l.iter().rfind(|h| h["part"] == "row").unwrap().clone();
        (
            h["label"].clone(),
            v["prims"][h["prim"].as_u64().unwrap() as usize]["y"].clone(),
        )
    };
    assert_eq!(foot(&mid).0, "Total");
    assert_eq!(foot(&mid), foot(&end));
    assert!(find(&mid, "North 9").is_some() && find(&mid, "North 1").is_none());
    assert!(find(&end, "East 4").is_some());
    // whole columns only, the last ones at the end
    let heads = |v: &Value| -> Vec<u64> {
        let l = v["hits"].as_array().unwrap();
        l.iter()
            .filter(|h| h["part"] == "col" && h["level"] == 1)
            .map(|h| h["c"].as_u64().unwrap())
            .collect()
    };
    assert_eq!(heads(&mid)[0], 3);
    assert_eq!(heads(&end).last(), Some(&17));
    // a member stands over its two values; a member with its own members over all of them
    let (year, q1, q2) = (laid("matrix_two_levels"), "Q1", "Q2");
    let (x, q1, q2) = (
        find(&year, "2024").unwrap().0,
        find(&year, q1).unwrap().0,
        find(&year, q2).unwrap().0,
    );
    assert!(q1 < q2 && x > q1 - 40.0 && x < q2 + 40.0);
    // from right to left
    let (ltr, rtl) = (mid, laid("matrix_rtl_scrolled"));
    assert!(find(&ltr, "Area").unwrap().0 < find(&ltr, "2022").unwrap().0);
    assert!(find(&rtl, "Area").unwrap().0 > find(&rtl, "2022").unwrap().0);
    assert!(find(&rtl, "2022").unwrap().0 > find(&rtl, "2023").unwrap().0);
    let thumb = |v: &Value| {
        v["scroll"][1]["thumb"][0].as_f64().unwrap() + v["scroll"][1]["thumb"][1].as_f64().unwrap() / 2.0
    };
    let len = ltr["scroll"][1]["bar"][2].as_f64().unwrap();
    assert!(
        (thumb(&ltr) + thumb(&rtl) - len).abs() < 0.1,
        "the sideways thumb is on the other side"
    );
}

// ---------------------------------------------------------------------------------------------
// The packaged visuals under Node
// ---------------------------------------------------------------------------------------------

/// Runs the packaged visual of kind `kind` as `V` over the chart pack's stand-in document and host
/// (`crate::chart_pack_tests::DOM`), with focus and helpers of this file's own; `body` fills `r`.
fn visual_run(kind: &str, body: &str) -> Value {
    let d = find(kind).unwrap();
    let pkg = package_json(d.guid, &package_bytes(d).unwrap());
    let script = format!(
        "{DOM}{HELPERS}\n{}\nvar V = {}.default; var r = {{}};\n{body}\n\
         require('fs').writeFileSync(process.argv[3], JSON.stringify(r));\n",
        pkg["content"]["js"].as_str().unwrap(),
        d.guid
    );
    node(&format!("table-pack-{kind}"), &script, &Value::Null)
}

const HELPERS: &str = r##"
El.prototype.focus = function () { document.activeElement = this; fire(this, "focusin"); };
El.prototype.contains = function (e) { while (e) { if (e === this) { return true; } e = e.parentNode; } return false; };
// one visual: `v`, its host, its element and what it draws
function make(locale, contrast) {
  var o = { el: new El("div"), host: makeHost(locale, contrast) };
  o.v = V.create({ element: o.el, host: o.host });
  o.update = function (dv, w, h, more) { o.v.update(Object.assign({ dataViews: dv ? [dv] : [], viewport: { width: w, height: h } }, more || {})); return o; };
  o.svg = function () { return o.el.all("svg")[0]; };
  o.points = function () { return o.svg().children.filter(function (e) { return e.attrs.tabindex !== undefined && "data-key" in e.attrs; }); };
  o.bar = function () { return o.svg().children.filter(function (e) { return e.attrs.role === "scrollbar"; })[0]; };
  o.texts = function () { return o.svg().all("text").map(function (t) { return t.textContent; }); };
  o.says = function () { return o.el.all("p").map(function (p) { return p.textContent; }).join("|"); };
  o.cards = function () { return o.v.getFormattingModel().cards; };
  return o;
}
// data views no visual may throw on, each drawn at several sizes
function hostile(o, good) {
  var long = new Array(5000).join("long ");
  [null, {}, { metadata: null }, { metadata: { columns: [null, 5, { roles: null }] } }, { metadata: { columns: good.metadata.columns } },
   { metadata: { columns: good.metadata.columns }, categorical: { categories: [null], values: [null, {}] }, matrix: { rows: null, columns: 5 } },
   { metadata: { columns: good.metadata.columns, objects: { style: 5, labels: [], layout: { columns: long } } }, categorical: { categories: [{ source: null, values: [long, {}, NaN] }], values: { length: 1e9 } }, matrix: { rows: { root: { children: [null, { value: long, children: 7 }], identity: 3 } }, columns: { root: null }, valueSources: [null] } },
   good].forEach(function (dv) {
    [[400, 300], [0, 0], [5, 900], [NaN, 10], [30, 30]].forEach(function (s) { o.update(dv, s[0], s[1]); o.v.getFormattingModel(); });
  });
  o.v.update({}); o.v.getFormattingModel();
}
"##;

/// The card in Power BI: landing page, one point per card with its tooltip, selection dims the
/// other cards with their texts, the wheel, the bar and the keys scroll and keep the focus, high
/// contrast, the format pane, and data views of any shape.
#[test]
fn the_packaged_card_runs_under_node() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the card is not run (development check)");
        return;
    }
    let got = visual_run(
        "card",
        r##"
var n = 40, names = [], sales = [];
for (var i = 1; i <= n; i++) { names.push(i === 3 ? null : "Region " + i); sales.push(1000 * i); }
var cats = [col("Region", "category", names)], vals = [col("Sales", "values", sales, "#,0"), col("Units", "tooltips", sales, "0")];
r.landing = make("en-US").update({ metadata: { columns: [] } }, 300, 200).says();
r.missing = make("fr-FR").update(dataView(cats, []), 300, 200).says();
var o = make("en-US"); o.update(dataView(cats, vals), 420, 260);
r.first = o.points().length; r.label = o.points()[0].attrs["aria-label"]; r.blank = o.texts().indexOf("(Blank)") >= 0;
fire(o.points()[1], "mousemove"); r.tip = o.host.items.map(function (x) { return x.value; });
fire(o.points()[1], "click"); r.selected = o.host.sel.map(function (s) { return s.k; });
r.faded = o.svg().all("text").filter(function (t) { return t.attrs.opacity === "0.4"; }).length;
fire(o.points()[0], "contextmenu"); r.menu = o.host.log[o.host.log.length - 1];
function shown() { return o.texts().filter(function (t) { return /^Region/.test(t); }); }
r.before = shown()[0];
fire(o.points()[0], "wheel", { deltaY: 400, deltaX: 0, deltaMode: 0 }); r.wheeled = shown()[0];
var last = o.points()[o.points().length - 1]; last.focus(); var key = +last.attrs["data-key"];
fire(last, "keydown", { key: "ArrowDown" }); r.arrow = +document.activeElement.attrs["data-key"] - key;
fire(document.activeElement, "keydown", { key: "End" }); r.end = shown().pop();
o.bar().focus(); fire(o.bar(), "keydown", { key: "Home" }); r.home = shown()[0];
r.bar = [o.bar().attrs["aria-valuenow"], o.bar().attrs["aria-label"], +o.bar().attrs.x > 400];
var one = make("en-US").update(dataView([], [col("Sales", "values", [1234.5], "#,0.0")]), 200, 120);
r.own = make("en-US").update(dataView([col("Region", "category", ["A", "B"])], [Object.assign(col("Sales", "values", [1500, 20], "#,0"), { objects: [{ general: { formatString: "0.0,'k€'" } }] })]), 420, 260).texts();
r.one = one.texts(); fire(one.points()[0], "click"); r.none = one.host.sel.length;
var rtl = make("ar-SA"); rtl.update(dataView(cats, vals, { style: { direction: "auto" }, heading: { text: "العنوان" } }), 420, 260);
r.rtl = [+rtl.bar().attrs.x < 5, rtl.svg().all("text")[0].attrs.direction, +rtl.points()[0].attrs.x > +rtl.points()[1].attrs.x];
var hc = make("en-US", true).update(dataView(cats, vals), 420, 260);
r.contrast = hc.svg().all("text")[0].attrs.fill;
r.cards = o.cards().map(function (c) { return [c.uid, c.displayName]; });
r.fr = make("fr-FR").update(dataView(cats, vals), 420, 260).cards().map(function (c) { return c.displayName; });
// the values' colour: set, by a rule card by card, and none of them in high contrast
function values(dv, contrast) { var c = make("en-US", contrast).update(dv, 420, 260), l = c.svg().all("text").filter(function (t) { return /^\d,000$/.test(t.textContent); }); return l.slice(0, 2).map(function (t) { return t.attrs.fill; }); }
function ruled() { var c = col("Region", "category", ["A", "B"]); c.objects = [{ cards: { valueColor: { solid: { color: "#00AA02" } } } }]; return dataView([c], [col("Sales", "values", [1000, 2000], "#,0")], { cards: { valueColor: { solid: { color: "#AA0001" } } } }); }
r.inked = [values(ruled()), values(ruled(), true)];
function selector(o) { var s; o.cards().forEach(function (c) { (c.groups || []).forEach(function (g) { g.slices.forEach(function (x) { var d = x.control.properties.descriptor; if (d && d.propertyName === "valueColor") { s = d.selector; } }); }); }); return s; }
r.asked = [selector(o), selector(one)];
// the switches that have no default of their own, as the report sets them: the accent bar, and a bold text
function accented(on) { return make("en-US").update(dataView(cats, vals, { cards: { accentShow: on, accentColor: { solid: { color: "#C22A12" } } } }), 420, 260).svg().children.filter(function (e) { return e.attrs.fill === "#C22A12"; }).length; }
function weight(objects) { var c = make("en-US").update(dataView(cats, vals, objects), 420, 260), t = c.svg().all("text").filter(function (e) { return e.textContent === "Region 1"; })[0]; return t.attrs["font-weight"]; }
r.accented = [accented(true), accented(false)];
r.bolder = weight({ cardTitle: { bold: true } }) !== weight({ cardTitle: { bold: false } });
hostile(make("en-US"), dataView(cats, vals));
"##,
    );
    let want = json!({
        "inked": [["#00AA02", "#AA0001"], ["#FFFF00", "#FFFF00"]],
        "asked": [{"data": [{"dataViewWildcard": {"matchingOption": 0}}]}, null],
        "accented": [6, 0], "bolder": true,
        "landing": "BIcraft Card|No data yet. This visual is drawn from fields in Values.",
        "missing": "Ajoutez des champs dans Valeurs pour dessiner ce visuel.",
        "first": 6, "label": "Region: Region 1, Sales: 1,000, Units: 1000", "blank": true,
        "tip": ["Region 2", "2,000", "2000"], "selected": ["Region 2"], "faded": 15, "menu": ["menu", "Region 1"],
        "before": "Region 1", "wheeled": "Region 9", "arrow": 1, "end": "Region 40", "home": "Region 1",
        "bar": ["0", "Scroll", true], "own": ["A", "1.5k€", "Sales", "B", "20", "Sales"], "one": ["1,234.5", "Sales"], "none": 0,
        "rtl": [true, "rtl", true], "contrast": "#FFFF00",
        "cards": [["layout", "Layout"], ["idFills", "Fill"], ["idEdges", "Outline and shadow"], ["idValues", "All values"], ["idNames", "All names"], ["idGround", "Background and lines"], ["idIcons", "Icons"], ["idTitleZone", "Title zone"], ["idChartZone", "Chart zone"], ["idNoticeZone", "Notice zone"], ["cards", "Cards"], ["ranking", "Ranking"], ["outline", "Outline"], ["heading", "Title"], ["cardTitle", "Card titles"], ["labels", "Value"], ["categoryLabels", "Labels"], ["style", "Style"]],
        "fr": ["Disposition", "Remplissage", "Contour et ombre", "Toutes les valeurs", "Tous les noms", "Fond et lignes", "Icônes", "Zone du titre", "Zone du graphique", "Zone de l'avis", "Cartes", "Classement", "Contour", "Titre", "Titres des cartes", "Valeur", "Étiquettes", "Style"]
    });
    check(&got, &want);
}

/// The list slicer in Power BI: its choices are filters set, changed and cleared through the
/// host's filter API and read back from an update, the search box keeps the focus while it filters
/// the items, one choice only, buttons, both directions, high contrast and data of any shape.
#[test]
fn the_packaged_slicer_runs_under_node() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the slicer is not run (development check)");
        return;
    }
    let got = visual_run(
        "slicer",
        r##"
var items = []; for (var i = 0; i < 40; i++) { items.push("Item " + i); }
function view(objects, values) { return dataView([col("Kind", "field", values || items)], [], objects); }
function on(o) { return o.points().filter(function (p) { return p.attrs["aria-checked"] === "true"; }).map(function (p) { return p.attrs["aria-label"]; }); }
function slicer(objects, more, locale, contrast) {
  var o = make(locale || "en-US", contrast); o.filters = [];
  o.host.applyJsonFilter = function (f, object, property, action) { o.filters.push([f && [f.target.table, f.target.column, f.operator, f.values], object, property, action]); };
  return o.update(view(objects), 200, 260, more);
}
var all = { selection: { selectAllCheckboxEnabled: true }, search: { show: true } };
r.landing = make("en-US").update({ metadata: { columns: [] } }, 300, 200).says();
var o = slicer(all); var p = o.points().filter(function (x) { return x.attrs.role === "checkbox"; });
r.items = p.slice(0, 3).map(function (x) { return x.attrs["aria-label"]; }); r.group = [o.svg().attrs.role, o.svg().attrs["aria-label"]];
fire(p[2], "click"); fire(o.points()[4], "click", { ctrlKey: true }); r.two = on(o);
fire(o.points()[4], "click", { ctrlKey: true }); fire(o.points()[3], "click"); fire(o.points()[3], "click"); r.none = on(o);
fire(o.points()[2], "keydown", { key: " " }); fire(o.points()[0], "click"); r.filters = o.filters;
// a bookmark's filter, then none, with the same data
var kept = { dataViews: [view(all)], viewport: { width: 200, height: 260 } };
o.v.update(Object.assign({ jsonFilters: [{ operator: "NotIn", values: ["Item 0"] }] }, kept)); r.left_out = on(o)[0];
o.v.update(Object.assign({ jsonFilters: [] }, kept)); r.cleared = on(o).length;
// a value the filter spells otherwise is ticked, and a click takes it away
o.v.update(Object.assign({ jsonFilters: [{ operator: "In", values: ["ITEM 0", "Item 1"] }] }, kept)); r.spelled = on(o);
// in the model's language, where the report says it (`own_language.rs`)
r.turkish = ["", "en-US", "tr-TR", "no language"].map(function (l) {
  var q = make("en-US"); q.v.update({ dataViews: [view(l ? { model: { language: l } } : {}, ["ilik", "ılık"])], viewport: { width: 200, height: 260 }, jsonFilters: [{ operator: "In", values: ["ILIK"] }] }); return on(q);
});
fire(o.points()[1], "click", { ctrlKey: true }); r.spelled.push(o.filters.pop()[0][3]);
o.v.update(Object.assign({ jsonFilters: [] }, kept));
// the text box: typing filters the items and scrolls back to the first
var t = o.el.all("input")[0]; fire(o.points()[2], "wheel", { deltaY: 300, deltaX: 0, deltaMode: 0 });
t.value = "m 3"; fire(t, "input"); r.found = o.points().filter(function (x) { return x.attrs.role === "checkbox"; }).map(function (x) { return x.attrs["aria-label"]; }).slice(0, 2);
fire(t, "keydown", { key: "ArrowDown" }); r.entered = document.activeElement.attrs["aria-label"];
fire(t, "keydown", { key: "Escape" }); r.emptied = t.value;
var hidden = slicer({}); r.box = [t.style.display, hidden.el.all("input")[0].style.display];
var one = slicer({ selection: { strictSingleSelect: true, selectAllCheckboxEnabled: true } });
fire(one.points()[1], "click"); fire(one.points()[2], "click", { ctrlKey: true }); fire(one.points()[2], "click"); r.one = [on(one), one.svg().attrs.role, one.points()[0].attrs.role, one.points()[0].attrs["aria-label"]];
var plain = slicer({ selection: { singleSelect: false } }); fire(plain.points()[0], "click"); fire(plain.points()[1], "click"); r.added = on(plain);
var fixed = slicer({}); fixed.host.hostCapabilities = { allowInteractions: false }; fire(fixed.points()[0], "click"); r.fixed = fixed.filters.length;
var rtl = slicer({ style: { direction: "rtl" }, items: { mode: "buttons", columns: 2 } }); r.rtl = +rtl.points()[0].attrs.x > +rtl.points()[1].attrs.x;
var hc = slicer({ items: { mode: "buttons" } }, { jsonFilters: [{ operator: "In", values: ["Item 0"] }] }, "en-US", true);
r.contrast = [hc.points()[0].attrs.fill, hc.svg().all("text")[0].attrs.fill, hc.svg().all("text")[1].attrs.fill];
r.cards = make("fr-FR").update(view(all), 200, 260).cards().map(function (c) { return [c.uid, c.displayName]; });
var h = make("en-US"); h.host.applyJsonFilter = function () { throw new Error("no"); }; hostile(h, view(all, [null, new Date(2024, 1, 1), 5, NaN, true, {}]));
h.update(view(all), 200, 260).points().forEach(function (x) { fire(x, "click"); });
"##,
    );
    let set = |op: &str, values: Value| json!([["T", "Kind", op, values], "general", "filter", 0]);
    let clear = json!([null, "general", "filter", 0]);
    let want = json!({
        "turkish": [["ilik"], ["ilik"], ["ılık"], ["ilik"]],
        "landing": "BIcraft List slicer|No data yet. This visual is drawn from fields in Field.",
        "items": ["Select all", "Item 0", "Item 1"], "group": ["group", "Kind"],
        "two": ["Item 1", "Item 3"], "none": [],
        "filters": [set("In", json!(["Item 1"])), set("In", json!(["Item 1", "Item 3"])), set("In", json!(["Item 1"])),
                    set("In", json!(["Item 2"])), clear, set("In", json!(["Item 1"])), clear],
        "left_out": "Item 1", "cleared": 0, "spelled": ["Item 0", "Item 1", ["Item 1"]], "found": ["Item 3", "Item 30"], "entered": "Item 3", "emptied": "",
        "box": ["block", "none"], "one": [["Item 2"], "radiogroup", "radio", "Item 0"], "added": ["Item 0", "Item 1"],
        "fixed": 0, "rtl": true, "contrast": ["#00FFFF", "#000000", "#FFFF00"],
        "cards": [["selection", "Sélection"], ["idFills", "Remplissage"], ["idEdges", "Contour et ombre"], ["idValues", "Toutes les valeurs"], ["idNames", "Tous les noms"], ["idGround", "Fond et lignes"], ["idIcons", "Icônes"], ["idTitleZone", "Zone du titre"], ["idChartZone", "Zone du graphique"], ["idNoticeZone", "Zone de l'avis"], ["items", "Éléments"], ["search", "Zone de recherche"], ["heading", "Titre"], ["style", "Style"]]
    });
    check(&got, &want);
}

/// The matrix in Power BI: the matrix data view read as rows and columns with their subtotals, its
/// buttons asking the host to expand and collapse, selection by row and column members, the
/// arrows from cell to cell, widths dragged and kept, both directions, high contrast and data of
/// any shape.
#[test]
fn the_packaged_matrix_runs_under_node() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the matrix is not run (development check)");
        return;
    }
    let got = visual_run(
        "matrix",
        r##"
var drag = {}; document.addEventListener = function (t, f) { drag[t] = f; }; document.removeEventListener = function (t) { delete drag[t]; };
function role(name, r, format) { var o = {}; o[r] = true; return { displayName: name, queryName: "F." + name, roles: o, format: format || "" }; }
function cells(l) { var o = {}; l.forEach(function (v, i) { o[i] = { value: v }; }); return o; }
// two areas, North open over two cities, South closed; two years and their total
function view(objects) {
  var area = role("Area", "Rows"), city = role("City", "Rows"), year = role("Year", "Columns"), sales = role("Sales", "Values", "#,0");
  var rows = [
    { level: 0, value: "North", identity: {}, isCollapsed: false, children: [
      { level: 1, value: "Oslo", identity: {}, values: cells([1000, 2000, 3000]) }, { level: 1, value: null, identity: {}, values: cells([null, 5, 5]) },
      { level: 1, isSubtotal: true, values: cells([1000, 2005, 3005]) }] },
    { level: 0, value: "South", identity: {}, isCollapsed: true, values: cells([7, 8, 15]) },
    { level: 0, isSubtotal: true, values: cells([1007, 2013, 3020]) }];
  return { metadata: { columns: [area, city, year, sales], objects: objects || {} }, matrix: { valueSources: [sales],
    rows: { levels: [{ sources: [area], canBeExpanded: true }, { sources: [city] }], root: { children: rows } },
    columns: { levels: [{ sources: [year] }], root: { children: [{ level: 0, value: 2024, identity: {} }, { level: 0, value: 2025, identity: {} }, { level: 0, isSubtotal: true }] } } } };
}
function matrix(objects, locale, contrast, w, h) {
  var o = make(locale || "en-US", contrast); o.log = [];
  var manager = o.host.createSelectionManager;
  o.host.createSelectionIdBuilder = function () { var l = []; var b = { withMatrixNode: function (n) { l.push(n.value); return b; }, createSelectionId: function () { return fakeId(l.join("|")); } }; return b; };
  o.host.createSelectionManager = function () { var m = manager(); m.toggleExpandCollapse = function (id) { o.log.push(["toggle", id.k]); }; m.showContextMenu = function (id, at, role) { o.log.push(["menu", id.k, role]); }; return m; };
  o.host.persistProperties = function (c) { o.log.push(["widths", c.merge[0].objectName, c.merge[0].properties]); };
  o.v = V.create({ element: o.el, host: o.host }); o.el.children.shift();
  return o.update(view(objects), w || 480, h || 240);
}
function key(o, k) { return o.points().filter(function (p) { return p.attrs["data-key"] === k; })[0]; }
r.landing = make("en-US").update({ metadata: { columns: [] } }, 300, 200).says();
var o = matrix(); r.texts = o.texts();
r.tip = (fire(key(o, "cell|1|North\u001fOslo"), "mousemove"), o.host.items.map(function (x) { return x.displayName + "=" + x.value; }));
fire(key(o, "cell|1|North\u001fOslo"), "click"); r.cell = o.host.sel.map(function (s) { return s.k; });
fire(key(o, "cell|2|North"), "click"); r.subtotal = o.host.sel.map(function (s) { return s.k; });
fire(key(o, "col|0|0"), "click"); r.column = o.host.sel.map(function (s) { return s.k; });
var b = o.points().filter(function (p) { return p.attrs.role === "button"; });
r.buttons = b.map(function (p) { return [p.attrs["aria-label"], p.attrs["aria-expanded"]]; });
fire(b[1], "click"); fire(key(o, "row|-1|South"), "contextmenu");
// the keyboard: Right expands a closed row, then goes to its cells; Left on an open one collapses it
var south = key(o, "row|-1|South"); south.focus(); fire(south, "keydown", { key: "ArrowRight" });
var oslo = key(o, "row|-1|North\u001fOslo"); oslo.focus(); fire(oslo, "keydown", { key: "ArrowRight" }); r.right = document.activeElement.attrs["data-key"];
fire(document.activeElement, "keydown", { key: "ArrowDown" }); r.past_blank = document.activeElement.attrs["data-key"];
fire(document.activeElement, "keydown", { key: "ArrowDown" }); r.foot = document.activeElement.attrs["data-key"];
var edge = o.svg().children.filter(function (e) { return e.attrs["data-widen"] === "rowHead"; })[0];
fire(edge, "mousedown", { clientX: 100 }); drag.mousemove({ clientX: 130 }); drag.mouseup({ clientX: 130 });
r.log = o.log; r.widened = +o.log[o.log.length - 1][2].rowHead > +edge.attrs["data-w"];
var rtl = matrix({ style: { direction: "rtl" } }); var first = key(rtl, "row|-1|North\u001fOslo"); first.focus(); fire(first, "keydown", { key: "ArrowLeft" });
r.rtl = [+first.attrs.x > +key(rtl, "cell|0|North\u001fOslo").attrs.x, document.activeElement.attrs["data-key"]];
r.named = matrix({ subTotals: { label: "المجموع" } }).texts().filter(function (t) { return t === "المجموع"; }).length; r.no_totals = matrix({ subTotals: { rowSubtotals: false } }).texts().indexOf("3,020");
var low = matrix({}, "fr-FR", false, 480, 90); r.scrolls = [low.bar().attrs["aria-orientation"], low.texts().indexOf("Total") >= 0]; fire(low.points()[0], "wheel", { deltaY: 200, deltaX: 0, deltaMode: 0 }); r.scrolled = low.texts().indexOf("South") >= 0;
var hc = matrix({}, "en-US", true); r.contrast = hc.svg().all("text")[0].attrs.fill;
var own = make("de-DE"), dv = view(); dv.matrix.rows.root.children[2].values[1].objects = { general: { formatString: "#,0.0 'mixed'" } };
own.v = V.create({ element: own.el, host: own.host }); own.el.children.shift(); own.update(dv, 480, 240);
r.own = own.texts().slice(-3); fire(key(own, "cell|1|=total"), "mousemove"); r.own_tip = own.host.items[own.host.items.length - 1].value;
// no column field: the columns' one level is the measure's own, a node without a value (seen in Desktop, G984)
var alone = view(); alone.matrix.columns = { levels: [{ sources: [Object.assign({ isMeasure: true }, alone.matrix.valueSources[0])] }], root: { children: [{ level: 0 }] } };
alone.matrix.rows.root.children = [{ level: 0, value: "South", identity: {}, values: cells([15]) }];
r.alone = make("en-US").update(alone, 480, 240).texts();
r.cards = matrix({}, "fr-FR").cards().map(function (c) { return [c.uid, c.displayName]; });
// the value drawn as bars is chosen among the matrix's; the one written stays when no value has its name
r.barred = ["", "Sales", "Gone"].map(function (n) {
  var c = matrix({ bars: { value: n } }).cards().filter(function (c) { return c.uid === "bars"; })[0], out = null;
  c.groups.forEach(function (g) { g.slices.forEach(function (s) { if (s.uid === "bars_value") { out = s.control; } }); });
  return [out.type, out.properties.value.value, out.properties.items.map(function (i) { return i.displayName; })];
});
// two values on rows: each member's row, then one for each value; a cell keeps its member, its column and its value
function two(objects) {
  var v = view(objects), margin = role("Margin", "Values", "0.0"); v.metadata.columns.push(margin); v.matrix.valueSources.push(margin);
  v.matrix.rows.root.children = [{ level: 0, value: "South", identity: {}, values: cells([7, 1, 8, 2, 15, 3]) }, { level: 0, isSubtotal: true, values: cells([70, 10, 80, 20, 150, 30]) }];
  v.matrix.rows.levels = [{ sources: [v.metadata.columns[0]] }];
  v.matrix.columns = { levels: [{ sources: [v.metadata.columns[2]] }, { sources: v.matrix.valueSources }], root: { children: [2024, 2025, null].map(function (y) {
    return { level: 0, value: y === null ? undefined : y, identity: {}, isSubtotal: y === null, children: [{ level: 1, levelSourceIndex: 0 }, { level: 1, levelSourceIndex: 1 }] }; }) } };
  return v;
}
function drawn(objects, w) { var o = matrix({}); o.update(two(objects), w || 480, 240); return o; }
r.by_column = drawn({}).texts(); var turned = drawn({ labels: { onRows: true } }); r.on_rows = turned.texts();
fire(key(turned, "cell|1|1|South"), "mousemove"); r.on_rows_tip = turned.host.items.map(function (x) { return x.displayName + "=" + x.value; });
fire(key(turned, "cell|1|1|South"), "click"); r.on_rows_cell = turned.host.sel.map(function (s) { return s.k; });
r.on_rows_foot = turned.points().filter(function (p) { return /=total$/.test(p.attrs["data-key"]) && /^cell/.test(p.attrs["data-key"]); }).length;
r.widths = (function () { var c = drawn({ widths: { byValue: "Margin = 50" } }, 700); return [0, 1].map(function (i) { return +key(c, "cell|" + i + "|South").attrs.width; }); })().map(function (w) { return w > 60; });
// a click on the header of a value, or of the rows, asks the host to sort by it, and selects nothing
r.sorts = (function () {
  var c = matrix({}), dv = two({}); c.host.applyCustomSort = function (a) { c.log.push(a.sortDescriptors.map(function (d) { return [d.queryName, d.sortDirection]; })[0]); };
  dv.matrix.valueSources[1].sort = 2; c.update(dv, 480, 240); c.log.length = 0;
  ["col|0|1", "col|1|1", "corner|-1|="].forEach(function (k) { fire(key(c, k), "click"); });
  return c.log.concat([(c.host.sel || []).length]);
})();
hostile(make("en-US"), view()); hostile(make("en-US"), two({ labels: { onRows: true } }));
"##,
    );
    let mut want = json!({
        "barred": [["Dropdown", "Sales", ["Sales"]], ["Dropdown", "Sales", ["Sales"]], ["Dropdown", "Gone", ["Sales", "Gone"]]],
        "landing": "BIcraft Matrix|No data yet. This visual is drawn from fields in Values.",
        "texts": ["Area", "2024", "2025", "Total", "North", "1,000", "2,005", "3,005", "Oslo", "1,000", "2,000", "3,000",
                  "(Blank)", "5", "5", "South", "7", "8", "15", "Total", "1,007", "2,013", "3,020"],
        "tip": ["Area=North", "City=Oslo", "Year=2025", "Sales=2,000"], "cell": ["North|Oslo|2025"], "subtotal": ["North"], "column": ["2024"],
        "buttons": [["Collapse North", "true"], ["Expand South", "false"]],
        "log": [["toggle", "South"], ["menu", "South", "Rows"], ["toggle", "South"], ["widths", "widths", got["log"][3][2]]],
        "right": "cell|0|North\u{1f}Oslo", "past_blank": "cell|0|South", "foot": "cell|0|=total", "widened": true,
        "rtl": [true, "cell|0|North\u{1f}Oslo"], "named": 2, "no_totals": -1, "alone": ["Area", "Sales", "South", "15"], "scrolls": ["vertical", true], "scrolled": true,
        "own": ["1.007", "2.013,0 mixed", "3.020"], "own_tip": "2.013,0 mixed", "contrast": "#FFFF00",
        "cards": [["heading", "Titre"], ["idBars", "Barres"], ["idFills", "Remplissage"], ["idEdges", "Contour et ombre"], ["idValues", "Toutes les valeurs"], ["idNames", "Tous les noms"], ["idGround", "Fond et lignes"], ["idIcons", "Icônes"], ["idTitleZone", "Zone du titre"], ["idChartZone", "Zone du graphique"], ["idNoticeZone", "Zone de l'avis"], ["columnHeaders", "En-têtes de colonnes"], ["rowHeaders", "En-têtes de lignes"], ["labels", "Valeurs"], ["subTotals", "Sous-totaux et totaux"], ["widths", "Largeurs des colonnes"], ["bars", "Barres dans les cellules"], ["rules", "Couleurs et icônes selon une règle"], ["rowLine", "Une courbe par ligne"], ["grid", "Grille"], ["style", "Style"]]
    });
    let two = json!({
        "by_column": ["Area", "2024", "2025", "Total", "Sales", "Margin", "Sales", "Margin", "Sales", "Margin",
                      "South", "7", "1.0", "8", "2.0", "15", "3.0", "Total", "70", "10.0", "80", "20.0", "150", "30.0"],
        "on_rows": ["Area", "2024", "2025", "Total", "South", "Sales", "7", "8", "15", "Margin", "1.0", "2.0", "3.0",
                    "Total", "Sales", "70", "80", "150", "Margin", "10.0", "20.0", "30.0"], "on_rows_tip": ["Area=South", "Year=2025", "Margin=2.0"], "on_rows_cell": ["South|2025"], "on_rows_foot": 6,
        "widths": [true, false], "sorts": [["F.Sales", 2], ["F.Margin", 1], ["F.Area", 1], 0]
    });
    for (k, v) in two.as_object().unwrap() {
        want[k] = v.clone();
    }
    check(&got, &want);
}

/// Power BI refuses a field past what a role's conditions allow: the matrix takes as many levels and values as it draws
/// (Desktop refused a second measure, G984).
#[test]
fn a_matrix_asks_for_every_level_and_value_it_draws() {
    let caps = capabilities(find("matrix").unwrap());
    let most = &caps["dataViewMappings"][0]["conditions"][0];
    for role in ["Rows", "Columns", "Values"] {
        assert!(most[role]["max"].as_u64().unwrap() > 1, "{role}: {most}");
    }
}

/// Compares what a run gives, every difference at once.
fn check(got: &Value, want: &Value) {
    let errors: Vec<String> = want
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, v)| got[*k] != **v)
        .map(|(k, v)| format!("{k}: got {}, want {v}", got[k]))
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

// ---------------------------------------------------------------------------------------------
// In a report
// ---------------------------------------------------------------------------------------------

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Tables"}));
    let rows: Vec<String> = (0..40)
        .map(|i| {
            format!(
                "{{\"City {:02}\", \"{}\", {}}}",
                i,
                ["North", "South"][i % 2],
                i + 1
            )
        })
        .collect();
    run(
        &mut s,
        "table.import",
        json!({"name": "F", "m": format!(
            "let Source = #table(type table [City = text, Area = text, Amount = Int64.Type], {{{}}}) in Source",
            rows.join(", ")
        )}),
    );
    for (name, e) in [("Sales", "SUM(F[Amount])"), ("Mean", "AVERAGE(F[Amount])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "F", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, name: &str, y: i64, fields: Value) -> String {
    let p = page(s);
    let out = run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": name, "x": 10, "y": y, "width": 420, "height": 240, "fields": fields}),
    );
    out["visual"].as_str().unwrap().to_string()
}

fn snap_visual(s: &Session, name: &str) -> Value {
    s.snapshot()["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap()
}

/// The hits of visual `v` drawn with the reader at item `first`.
fn hits(s: &Session, v: &str, first: usize) -> Vec<bicraft_render::hits::Hit> {
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        scroll: [(v.to_string(), first)].into_iter().collect(),
        ..bicraft_render::RenderOptions::default()
    };
    let fonts = bicraft_render::FontBook::bundled_only();
    let none = std::collections::HashMap::<String, Vec<u8>>::new();
    bicraft_render::render_page(&s.snapshot(), 0, &none, &fonts, &o)
        .unwrap()
        .hits
        .into_iter()
        .filter(|h| h.visual == v)
        .collect()
}

/// The first tooltip line's value of each hit with one.
fn firsts(l: &[bicraft_render::hits::Hit]) -> Vec<String> {
    l.iter()
        .filter_map(|h| h.tip.first().map(|t| t.1.clone()))
        .collect()
}

/// The scroll bar the app lays over the visual.
fn bar_of(l: &[bicraft_render::hits::Hit]) -> Option<Value> {
    l.iter().find_map(|h| match &h.action {
        bicraft_render::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" => Some(m.clone()),
        _ => None,
    })
}

/// Draws the page, exports it as PDF, saves it as PBIX and PBIP and opens it again: the visuals
/// are drawn each time, with the format options `want` of visual `v`.
fn kept(s: &mut Session, kind: &str, v: &str, want: &Value) {
    let drawn = |s: &mut Session, what: &str| {
        let p = page(s);
        let r = run(s, "report.render", json!({"page": p, "system_fonts": false}));
        for x in r["pages"][0]["visuals"].as_array().unwrap() {
            assert_eq!(x["status"], "drawn", "{what}: {x}");
        }
        assert_eq!(&snap_visual(s, v)["chart_pack"]["options"], want, "{what}");
    };
    drawn(s, "as built");
    let dir = TempDir::new("table-pack-rt");
    let r = run(
        s,
        "report.export_pdf",
        json!({"out": dir.join("r.pdf"), "system_fonts": false}),
    );
    for x in r["pages"][0]["visuals"].as_array().unwrap() {
        assert_eq!(x["status"], "drawn", "pdf {x}");
    }
    for file in ["t.pbip", "t.pbix"] {
        let path = dir.join(file);
        run(s, "file.save_as", json!({"path": path}));
        let mut t = Session::new();
        run(&mut t, "file.open", json!({"path": path}));
        assert!(!install(&mut t, kind).unwrap(), "{file}: the package was kept");
        drawn(&mut t, file);
    }
}

/// The card in a report: added by name, one card per city scrolled by the app's bar, a click
/// filtering the page by the card's city, its options kept in the files.
#[test]
fn a_card_is_added_scrolled_clicked_and_kept() {
    let mut s = session();
    let v = add(
        &mut s,
        "bicraftCard",
        0,
        json!([{"role": "category", "field": "F[City]"}, {"role": "values", "field": "[Sales]"},
               {"role": "values", "field": "[Mean]"}]),
    );
    let table = add(
        &mut s,
        "tableEx",
        260,
        json!([{"role": "Values", "field": "F[City]"}]),
    );
    let l = hits(&s, &v, 0);
    let bar = bar_of(&l).unwrap();
    assert_eq!(
        (bar["unit"].as_str(), bar["first"].as_u64()),
        (Some("cards"), Some(0))
    );
    assert_eq!(firsts(&l).first().map(String::as_str), Some("City 00"));
    let per = bar["per"].as_u64().unwrap() as usize;
    let l = hits(&s, &v, 2 * per);
    assert_eq!(firsts(&l).first(), Some(&format!("City {:02}", 2 * per)));
    // a click on the first card in view
    let action = l
        .iter()
        .find_map(|h| match &h.action {
            bicraft_render::hits::HitAction::Send { action, .. } => Some(Value::clone(action)),
            _ => None,
        })
        .unwrap();
    run(&mut s, "view.interact", action);
    assert_eq!(
        snap_visual(&s, &table)["data"]["rows"],
        json!([[format!("City {:02}", 2 * per)]])
    );
    // a selection elsewhere filters the card, as it does a built-in one
    run(&mut s, "view.interact", json!({"action": "reset"}));
    let p = page(&s);
    run(
        &mut s,
        "view.interact",
        json!({"action": "select", "page": p, "visual": table, "point": [{"c": 0, "v": "City 07"}]}),
    );
    assert_eq!(snap_visual(&s, &v)["data"]["rows"], json!([["City 07", 8, 8]]));
    run(&mut s, "view.interact", json!({"action": "reset"}));
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [
            {"object": "layout", "property": "columns", "value": 3},
            {"object": "layout", "property": "align", "value": "center"},
            {"object": "heading", "property": "text", "value": "מכירות"},
            {"object": "categoryLabels", "property": "position", "value": "above"},
            {"object": "style", "property": "direction", "value": "rtl"}
        ]}),
    );
    let want = json!({"cardColumns": 3.0, "cardAlign": "center", "headingText": "מכירות", "labelPosition": "above", "styleDirection": "rtl"});
    kept(&mut s, "card", &v, &want);
}

/// The list slicer in a report: a click on an item filters the page as a built-in slicer's does, the
/// app reads its items as check boxes with their place, "Select all" clears it, and its saved filter
/// and options are kept in the files.
#[test]
fn a_list_slicer_filters_the_page_and_is_kept() {
    use bicraft_render::hits::HitAction;
    let mut s = session();
    let v = add(
        &mut s,
        "bicraftListSlicer",
        0,
        json!([{"role": "field", "field": "F[City]"}]),
    );
    let table = add(
        &mut s,
        "tableEx",
        260,
        json!([{"role": "Values", "field": "F[City]"}, {"role": "Values", "field": "[Sales]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [
            {"object": "selection", "property": "selectAllCheckboxEnabled", "value": true},
            {"object": "search", "property": "show", "value": true},
            {"object": "style", "property": "direction", "value": "rtl"}
        ]}),
    );
    let checks = |s: &Session, first: usize| -> Vec<(String, u8, usize, usize, Value)> {
        hits(s, &v, first)
            .into_iter()
            .filter_map(|h| {
                let c = h.check?;
                let HitAction::Send { action, .. } = h.action else {
                    return None;
                };
                Some((c.label, c.state, c.index, c.count, Value::clone(&action)))
            })
            .collect()
    };
    let l = checks(&s, 0);
    assert_eq!((l[0].0.as_str(), l[0].2, l[0].3), ("Select all", 0, 41));
    assert_eq!(l[1].0, "City 00");
    assert_eq!(bar_of(&hits(&s, &v, 0)).unwrap()["unit"], "items");
    // scrolled, then a click and a Ctrl+click
    let l = checks(&s, 21);
    assert_eq!(l[0].0, "City 20");
    run(&mut s, "view.interact", l[0].4.clone());
    let mut more = l[2].4.clone();
    more["ctrl"] = json!(true);
    run(&mut s, "view.interact", more);
    let cities = |s: &Session| -> Vec<String> {
        let d = snap_visual(s, &table);
        let l = d["data"]["rows"].as_array().unwrap();
        l.iter().map(|r| r[0].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(cities(&s), ["City 20", "City 22"]);
    let l = checks(&s, 21);
    assert_eq!((l[0].1, l[1].1, l[2].1), (1, 0, 1));
    assert_eq!(checks(&s, 0)[0].1, 2, "Select all is mixed");
    // the slicer's own list keeps every item; the search box opens it with a search
    let list = hits(&s, &v, 0).into_iter().find_map(|h| match h.action {
        HitAction::Popup(p) => Some(p),
        _ => None,
    });
    let list = list.unwrap();
    assert_eq!(
        (list["kind"].as_str(), list["items"].as_array().map(Vec::len)),
        (Some("dropdown"), Some(40))
    );
    let all = checks(&s, 0)[0].4.clone();
    run(&mut s, "view.interact", all);
    assert_eq!(cities(&s).len(), 40);
    let want = json!({"selectAll": true, "searchBox": true, "styleDirection": "rtl"});
    kept(&mut s, "slicer", &v, &want);
}

/// A click on a header of the matrix sorts by it: a value from its highest first, then the other way; the rows' field from its first.
#[test]
fn a_matrix_sorts_by_its_headers() {
    use bicraft_render::hits::HitAction;
    let mut s = session();
    let v = add(
        &mut s,
        "bicraftMatrix",
        0,
        json!([{"role": "Rows", "field": "F[Area]"}, {"role": "Values", "field": "[Sales]"}, {"role": "Values", "field": "[Mean]"}]),
    );
    let sorts = |s: &Session| -> Vec<Value> {
        let all = hits(s, &v, 0).into_iter();
        all.filter_map(|h| match h.action {
            HitAction::Send { action: a, .. } if a["action"] == "sort" => Some(Value::clone(&a)),
            _ => None,
        })
        .collect()
    };
    let areas = |s: &Session| -> Vec<String> {
        let d = snap_visual(s, &v);
        let rows = d["data"]["rows"].as_array().unwrap().clone();
        rows.iter().map(|r| r[0].as_str().unwrap().to_string()).collect()
    };
    let l = sorts(&s);
    let asked: Vec<(&str, &str)> = l
        .iter()
        .map(|a| (a["field"].as_str().unwrap(), a["direction"].as_str().unwrap()))
        .collect();
    assert_eq!(
        asked,
        [("F[Area]", "asc"), ("[Sales]", "desc"), ("[Mean]", "desc")]
    );
    assert_eq!(areas(&s), ["North", "South"]);
    run(&mut s, "view.interact", l[1].clone());
    assert_eq!(areas(&s), ["South", "North"]);
    // sorted by it from the highest: from the lowest next
    let again = sorts(&s)[1].clone();
    assert_eq!(again["direction"], "asc");
    run(&mut s, "view.interact", again);
    assert_eq!(areas(&s), ["North", "South"]);
}

/// The matrix in a report: subtotals evaluated at their own level (an average is no sum), a row
/// expanded by its button as the built-in matrix's, a cell's click filtering the page, and the
/// options and expansion kept in the files.
#[test]
fn a_matrix_expands_totals_and_is_kept() {
    use bicraft_render::hits::HitAction;
    let mut s = session();
    let v = add(
        &mut s,
        "bicraftMatrix",
        0,
        json!([{"role": "Rows", "field": "F[Area]"}, {"role": "Rows", "field": "F[City]"}, {"role": "Values", "field": "[Sales]"},
               {"role": "Values", "field": "[Mean]"}]),
    );
    let table = add(
        &mut s,
        "tableEx",
        260,
        json!([{"role": "Values", "field": "F[City]"}]),
    );
    let sends = |s: &Session, action: &str| -> Vec<(Vec<String>, Value)> {
        hits(s, &v, 0)
            .into_iter()
            .filter_map(|h| match h.action {
                HitAction::Send { action: a, .. } if a["action"] == action => {
                    Some((h.tip.iter().map(|t| t.1.clone()).collect(), Value::clone(&a)))
                }
                _ => None,
            })
            .collect()
    };
    // closed at first: each area's own total and mean, then the grand total
    let cells = |s: &Session| -> Vec<Vec<String>> { sends(s, "select").into_iter().map(|c| c.0).collect() };
    assert_eq!(
        cells(&s),
        [
            ["North", "400"],
            ["North", "20"],
            ["South", "420"],
            ["South", "21"]
        ]
        .map(|l| l.map(str::to_string).to_vec())
    );
    let open = sends(&s, "matrix_expand");
    assert_eq!(open.len(), 2);
    assert_eq!(open[1].1["path"], json!(["South"]));
    run(&mut s, "view.interact", open[1].1.clone());
    let l = cells(&s);
    assert!(
        l.contains(&["South", "City 01", "2"].map(str::to_string).to_vec()),
        "{l:?}"
    );
    assert!(
        !l.iter().any(|c| c.contains(&"City 00".to_string())),
        "North stays closed: {l:?}"
    );
    assert_eq!(sends(&s, "matrix_collapse").len(), 1);
    assert_eq!(bar_of(&hits(&s, &v, 0)).unwrap()["unit"], "rows");
    // a city's cell filters the page
    let city = sends(&s, "select")
        .into_iter()
        .find(|c| c.0.contains(&"City 03".to_string()))
        .unwrap();
    run(&mut s, "view.interact", city.1);
    assert_eq!(snap_visual(&s, &table)["data"]["rows"], json!([["City 03"]]));
    run(&mut s, "view.interact", json!({"action": "reset"}));
    // the author's expansion is saved as the built-in matrix's is
    let p = page(&s);
    run(
        &mut s,
        "visual.expand",
        json!({"page": p, "visual": v, "role": "Rows", "path": ["North"]}),
    );
    assert!(cells(&s).contains(&["North", "City 00", "1"].map(str::to_string).to_vec()));
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [
            {"object": "subTotals", "property": "rowSubtotals", "value": false},
            {"object": "subTotals", "property": "label", "value": "סה\"כ"},
            {"object": "widths", "property": "rowHead", "value": 120},
            {"object": "style", "property": "direction", "value": "rtl"}
        ]}),
    );
    let want =
        json!({"rowSubtotals": false, "totalLabel": "סה\"כ", "rowHeadWidth": 120.0, "styleDirection": "rtl"});
    kept(&mut s, "matrix", &v, &want);
    // the pane lists the values that may be drawn as bars, by the names the matrix shows
    let named = |s: &Session| {
        let v = snap_visual(s, &v);
        let cards = v["chart_pack"]["cards"].as_array().unwrap().clone();
        let bars = cards.iter().find(|c| c["object"] == "bars").unwrap();
        let row = bars["props"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "value");
        let row = row.unwrap();
        assert_eq!(row["control"], "choice");
        row["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i[0].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(named(&s), [json!("Sales"), json!("Mean")]);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [{"object": "bars", "property": "value", "value": "Gone"}]}),
    );
    assert_eq!(named(&s), [json!("Sales"), json!("Mean"), json!("Gone")]);
}

/// The visuals that find a value by its name are told the language of the model with the edit that makes them or
/// changes it, and undo takes it back with it; no Format pane shows it, no other visual has it (G420).
#[test]
fn our_visuals_are_told_the_language_of_the_model() {
    let mut s = session();
    let slicer = add(
        &mut s,
        "bicraftListSlicer",
        0,
        json!([{"role": "field", "field": "F[Area]"}]),
    );
    let card = add(
        &mut s,
        "bicraftCard",
        260,
        json!([{"role": "values", "field": "[Sales]"}]),
    );
    let said = |s: &Session, v: &str| -> Value {
        let l = &s.report.as_ref().unwrap().pages[0].visuals;
        let v = l.iter().find(|x| x.name == v).unwrap();
        let set = v.visual_extra.get("objects").and_then(|o| o.get("model"));
        set.cloned().unwrap_or_default()
    };
    let of =
        |l: &str| json!([{"properties": {"language": {"expr": {"Literal": {"Value": format!("'{l}'")}}}}}]);
    assert_eq!(said(&s, &slicer), of("en-US"));
    assert!(said(&s, &card).is_null());
    let shown = snap_visual(&s, &slicer)["chart_pack"]["cards"].clone();
    assert!(!shown.to_string().contains("\"model\""), "{shown}");
    run(&mut s, "model.set", json!({"culture": "tr-TR"}));
    assert_eq!(said(&s, &slicer), of("tr-TR"));
    let dir = TempDir::new("model-language");
    run(&mut s, "file.save_as", json!({"path": dir.join("b.pbix")}));
    let mut t = Session::new();
    run(&mut t, "file.open", json!({"path": dir.join("b.pbix")}));
    assert_eq!(said(&t, &slicer), of("tr-TR"));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(said(&s, &slicer), of("en-US"));
}

/// The matrix's values on rows in a report: the app draws what the packaged visual does
/// (`the_packaged_matrix_runs_under_node`), and a cell tells and selects its own value (G274).
#[test]
fn a_matrixs_values_stand_on_rows() {
    let mut s = session();
    let fields = json!([{"role": "Rows", "field": "F[Area]"}, {"role": "Values", "field": "[Sales]"}, {"role": "Values", "field": "[Mean]"}]);
    let v = add(&mut s, "bicraftMatrix", 0, fields);
    let p = page(&s);
    run(
        &mut s,
        "visual.move",
        json!({"page": p, "visuals": [{"visual": v, "height": 400}]}),
    );
    let tips = |s: &Session| -> Vec<Vec<(String, String)>> {
        let mut l: Vec<_> = hits(s, &v, 0).into_iter().map(|h| h.tip).collect();
        l.retain(|t| t.len() > 1);
        l
    };
    let before = tips(&s);
    assert_eq!(before.len(), 6, "{before:?}");
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": [{"object": "labels", "property": "onRows", "value": true}]}),
    );
    assert_eq!(tips(&s), before, "the same values, each with its name");
    let mut places: Vec<(i64, i64)> = hits(&s, &v, 0)
        .iter()
        .filter(|h| h.tip.len() > 1)
        .map(|h| h.shape.bounds())
        .map(|b| (b.0 as i64, b.1 as i64))
        .collect();
    places.dedup();
    assert_eq!(places.len(), 6, "{places:?}");
    assert!(
        places.iter().all(|a| a.0 == places[0].0),
        "one column: {places:?}"
    );
    kept(&mut s, "matrix", &v, &json!({"valuesOnRows": true}));
}

/// A colour a measure gives: the card's values card by card or, for one card, once; the ring's parts row by row,
/// in the report's drawing too (G151).
#[test]
fn a_cards_values_and_a_rings_parts_take_a_measures_colour() {
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "Colour", "expression": "SWITCH(SELECTEDVALUE(F[Area]), \"North\", \"#AA0001\", \"South\", \"#00AA02\", \"#0000AA\")"}),
    );
    let colour = json!({"solid": {"color": {"expr": {"Measure": {
        "Expression": {"SourceRef": {"Entity": "F"}}, "Property": "Colour"}}}}});
    let mut ruled = |kind: &str, fields: Value, object: &str, property: &str, each: bool| -> Value {
        let v = add(&mut s, kind, 0, fields);
        let mut edit = json!({"object": object, "property": property, "value": colour});
        if each {
            edit["selector"] = json!({"data": [{"dataViewWildcard": {"matchingOption": 0}}]});
        }
        let p = page(&s);
        run(
            &mut s,
            "visual.format",
            json!({"page": p, "visual": v, "objects": [edit]}),
        );
        snap_visual(&s, &v)
    };
    let sales = json!({"role": "values", "field": "[Sales]"});
    let areas = json!([{"role": "category", "field": "F[Area]"}, sales]);
    let sv = ruled("bicraftCard", areas, "cards", "valueColor", true);
    let both = json!(["#AA0001", "#00AA02"]);
    assert_eq!(
        sv["data"]["row_colors"]["cards.valueColor"], both,
        "{}",
        sv["data"]
    );
    let sv = ruled("bicraftCard", json!([sales]), "cards", "valueColor", false);
    assert_eq!(
        sv["chart_pack"]["options"]["valueColor"], "#0000AA",
        "{}",
        sv["chart_pack"]
    );
    let parts = json!([{"role": "category", "field": "F[Area]"}, {"role": "value", "field": "[Sales]"}]);
    let sv = ruled("bicraftRing", parts, "colors", "default", true);
    let mut got = sv["data"]["row_colors"]["colors.default"]
        .as_array()
        .unwrap()
        .clone();
    got.sort_by_key(|c| c.to_string());
    assert_eq!(json!(got), json!(["#00AA02", "#AA0001"]));
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        raw: true,
        ..bicraft_render::RenderOptions::default()
    };
    let none = std::collections::HashMap::<String, Vec<u8>>::new();
    let mut shot = s.snapshot();
    shot["report"]["pages"][0]["visuals"] = json!([sv]);
    let img = bicraft_render::render_page(&shot, 0, &none, &fonts, &o).unwrap();
    for c in [[0xAA, 0, 1, 255], [0, 0xAA, 2, 255]] {
        let n = img.rgba.as_chunks::<4>().0.iter().filter(|p| **p == c).count();
        assert!(n > 200, "{n} pixels of {c:?}");
    }
}

/// A matrix with two levels of columns shows both, each column's total evaluated at its level.
#[test]
fn a_matrixs_columns_are_all_open_with_their_totals() {
    let mut s = session();
    run(
        &mut s,
        "table.import",
        json!({"name": "G", "m": "let Source = #table(type table [K = text, Y = Int64.Type, Q = text, N = Int64.Type], {{\"a\", 2024, \"Q1\", 1}, {\"a\", 2024, \"Q2\", 3}, {\"b\", 2024, \"Q1\", 5}, {\"b\", 2025, \"Q1\", 11}}) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "G", "name": "Mid", "expression": "AVERAGE(G[N])"}),
    );
    let v = add(
        &mut s,
        "bicraftMatrix",
        0,
        json!([{"role": "Rows", "field": "G[K]"}, {"role": "Columns", "field": "G[Y]"}, {"role": "Columns", "field": "G[Q]"},
               {"role": "Values", "field": "[Mid]"}]),
    );
    let tips = |s: &Session| -> Vec<Vec<String>> {
        hits(s, &v, 0)
            .into_iter()
            .filter(|h| h.tip.last().is_some_and(|t| t.0 == "Mid"))
            .map(|h| h.tip.iter().map(|t| t.1.clone()).collect())
            .collect()
    };
    let all = tips(&s);
    for want in [
        vec!["a", "2024", "Q1", "1"],
        vec!["a", "2024", "Total", "2"],
        vec!["a", "Total", "2"],
        vec!["b", "2025", "Q1", "11"],
        // under the innermost columns, the total row needs their own level: 3 is the average of
        // 1 and 5, not their sum
        vec!["Total", "2024", "Q1", "3"],
        vec!["Total", "2024", "Total", "3"],
        vec!["Total", "Total", "5"],
    ] {
        assert!(all.iter().any(|t| *t == want), "{want:?} not in {all:?}");
    }
    // the totals take the reader's own word
    let p = page(&s);
    let label = json!([{"object": "subTotals", "property": "label", "value": "الكل"}]);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": label}),
    );
    let named = tips(&s);
    assert!(named.iter().any(|t| *t == ["الكل", "الكل", "5"]), "{named:?}");
}

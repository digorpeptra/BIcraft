//! The room a chart's plot takes under Fluent 2 against what Power BI Desktop recorded: overflowing
//! charts (`crates/engine/tests/desktop/overflow_g165.json`, G227), waterfalls (`rendertest.json`)
//! and one captured page (G334, docs/formats/chart-labels.md), on invented data.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

/// `v` alone on a page, drawn under the Fluent 2 base theme with the padding it gives.
fn draw(mut v: Value) -> PageImage {
    if v["format"]["padding"].is_null() {
        v["format"]["padding"] = json!({"top": 14, "bottom": 16, "left": 16, "right": 16});
    }
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": {"fluent2": true},
            "pages": [{"name": "p", "width": 1280, "height": 720, "visuals": [v]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let assets = HashMap::<String, Vec<u8>>::new();
    render_page(&snap, 0, &assets, &FontBook::bundled_only(), &o).unwrap()
}

/// The bars drawn, as x, y, width and height, in their drawing order.
fn bars(img: &PageImage) -> Vec<(f32, f32, f32, f32)> {
    img.hits
        .iter()
        .filter(|h| h.action_for(false).is_some_and(|a| a["point"].is_array()))
        .map(|h| h.shape.bounds())
        .collect()
}

fn num(v: &Value, k: &str) -> f32 {
    v[k].as_f64().unwrap() as f32
}

fn close(a: f32, b: f32, by: f32) -> bool {
    (a - b).abs() <= by
}

/// The sixteen column and line charts of more categories than room, 240 and 300 px wide, take
/// Desktop's plot, show its number of categories and turn their names 90° as it did, at a smaller
/// text size too: a scrolling chart's angle follows its least category width.
#[test]
fn overflowing_charts_take_desktops_plot_and_label_angle() {
    let rec: Value =
        serde_json::from_str(include_str!("../../engine/tests/desktop/overflow_g165.json")).unwrap();
    let mut wrong = Vec::new();
    for c in rec["categorical"].as_array().unwrap() {
        let n = c["categories"].as_u64().unwrap().min(1000) as usize;
        let rows: Vec<Value> = (1..=n).map(|k| json!([format!("K{k:04}"), k])).collect();
        // Desktop's columns leave half a band between them, its lines the default gap
        let gap = if c["type"] == "lineChart" { 0.2 } else { 0.5 };
        for pt in [9.0, 8.0] {
            let img = draw(json!({"name": "v", "type": c["type"], "x": 0, "y": 0,
                "width": c["width"], "height": c["height"],
                "format": {"title": {"show": false},
                    "x_axis": {"inner_padding": gap * 100.0, "font_size": pt}},
                "data": {"status": "ok",
                    "columns": [{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Y", "role": "Y", "kind": "measure", "format_string": "0"}],
                    "rows": rows}}));
            let names: Vec<_> = img.texts.iter().filter(|t| t.text.starts_with('K')).collect();
            let mid = |k: usize| names[k].x + names[k].w / 2.0;
            let k = names.len();
            let step = (mid(k - 1) - mid(0)) / (k - 1) as f32;
            let plot = step * (k as f32 + 0.8 - gap as f32);
            // Desktop wrote the axis of 1,000 without the separator BIcraft writes
            let by = if c["value_top"] == 1000 { 3.1 } else { 0.6 };
            let turned = names.iter().all(|t| t.rotate == -90.0);
            if json!(k) != c["shown"] || !close(plot, num(c, "plot_px"), by) || !turned {
                wrong.push(format!("{c} at {pt} pt: {k} on {plot} px, {}°", names[0].rotate));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A waterfall whose first turned label moves its plot puts its bars where Desktop put them, from
/// 480 to 720 px wide. The others are left out: their place follows the value axis' labels, which
/// BIcraft writes 6 px wider ("0.10M") or narrower than Desktop did.
#[test]
fn waterfall_bars_stand_where_desktop_drew_them() {
    let rec: Value = serde_json::from_str(include_str!("../tests/desktop/rendertest.json")).unwrap();
    let ft = &rec["fluent2_layout"]["waterfall_labels"]["first_turned"];
    let (mut wrong, mut read) = (Vec::new(), 0);
    for case in ft["cases"].as_array().unwrap() {
        if case["plot_left"] != 45.0 {
            continue;
        }
        read += 1;
        let mut rows = Vec::new();
        for (r, amounts) in ft["amounts"].as_array().unwrap().iter().enumerate() {
            let region = if r == 0 {
                &case["first"]
            } else {
                &ft["regions"][r - 1]
            };
            for (k, a) in amounts.as_array().unwrap().iter().enumerate() {
                let x = a.as_f64().unwrap() * case["scale"].as_f64().unwrap();
                rows.push(json!([region, ft["categories"][k], x]));
            }
        }
        let img = draw(json!({"name": "v", "type": "waterfallChart", "x": 0, "y": 0,
            "width": case["width"], "height": 330, "format": {"x_axis": {"inner_padding": 50}},
            "data": {"status": "ok",
                "columns": [{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Category", "role": "Breakdown", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Y", "kind": "measure", "format_string": "#,0"}],
                "rows": rows}}));
        let at: Vec<f32> = bars(&img).iter().map(|b| b.0).collect();
        let (x0, x1) = at
            .iter()
            .fold((f32::INFINITY, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
        let step = (x1 - x0) / (at.len() - 1) as f32;
        // the plot box starts 16.23 px into the visual
        if !close(x0, num(case, "bar_left") + 16.23, 0.3) || !close(step, num(case, "step"), 0.05) {
            wrong.push(format!("{case}: first bar at {x0}, {step} px apart"));
        }
    }
    assert!(read > 15, "{read}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A ribbon chart takes the plot of a column chart of the same data, as Desktop's did (both 329 px
/// in 400 px visuals): their categories spread over it by their own gaps.
#[test]
fn a_ribbon_takes_a_column_charts_plot() {
    let rows: Vec<Value> = (0..5)
        .flat_map(|k| ["a", "b"].map(|s| json!([format!("K{k}"), s, 40 + 10 * k])))
        .collect();
    let plot = |ty: &str, gap: f32, padding: Value| {
        let img = draw(
            json!({"name": "v", "type": ty, "x": 0, "y": 0, "width": 400, "height": 330,
            "format": {"x_axis": {"inner_padding": padding}, "legend": {"show": false}},
            "data": {"status": "ok",
                "columns": [{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                            {"name": "Y", "role": "Y", "kind": "measure", "format_string": "0"}],
                "rows": rows}}),
        );
        let mid = |s: &str| {
            let t = img.texts.iter().find(|t| t.text == s).unwrap();
            t.x + t.w / 2.0
        };
        (mid("K4") - mid("K0")) / 4.0 * (5.8 - gap)
    };
    let (ribbon, columns) = (
        plot("ribbonChart", 0.6, Value::Null),
        plot("columnChart", 0.5, json!(50)),
    );
    assert!(close(ribbon, columns, 0.6), "{ribbon} and {columns}");
}

/// Two series over `names`, labels on, 14 px text, the value axis hidden and no padding.
fn two_series(ty: &str, (w, h): (f64, f64), names: &[&str], rows: &[[f64; 2]]) -> PageImage {
    draw(
        json!({"name": "v", "type": ty, "x": 0, "y": 0, "width": w, "height": h,
        "format": {"padding": {"top": 0, "bottom": 0, "left": 0, "right": 0}, "title": {"show": false},
            "legend": {"show": false}, "labels": {"show": true, "font_size": 10.5, "display_units": 1},
            "x_axis": {"font_size": 10.5, "inner_padding": 15}, "y_axis": {"show": false}},
        "data": {"status": "ok",
            "columns": [{"name": "Place", "role": "Category", "kind": "column", "data_type": "string"},
                        {"name": "Before", "role": "Y", "kind": "measure", "format_string": "#,0"},
                        {"name": "Now", "role": "Y", "kind": "measure", "format_string": "#,0"}],
            "rows": names.iter().zip(rows).map(|(n, c)| json!([n, c[0], c[1]])).collect::<Vec<_>>()}}),
    )
}

/// Bars without a value axis start 21.4 px after their names' width (156.9 px for names 135.5 px
/// wide in Desktop) and their axis ends no more than a label's width before the content's edge
/// (51.3 px for labels 53 px wide).
#[test]
fn bars_keep_desktops_room_beside_their_names_and_labels() {
    let names = ["Alder works", "Birch depot", "The longest of names"];
    let rows = [[29000.0, 27000.0], [19000.0, 24000.0], [600.0, 300.0]];
    let img = two_series("clusteredBarChart", (560.0, 480.0), &names, &rows);
    let text = |s: &str| img.texts.iter().find(|t| t.text == s).unwrap();
    let first = bars(&img)[0];
    let beside = first.0 - text(names[2]).w;
    assert!(close(beside, 156.9 - 135.5, 0.6), "{beside} px beside the names");
    let end = first.0 + first.2 / 29000.0 * 30000.0;
    let past = 560.0 - end - text("29,000").w;
    assert!(close(past, 51.3 - 53.0, 1.8), "{past} px past the labels' width");
}

/// Columns without a value axis start 0.4 of a category from the content's edge, a pair's gap is
/// a tenth of the distance between its two columns, their labels stand 14.9 px over them and the
/// names 8 px under the plot, by the middle of the text.
#[test]
fn columns_labels_and_names_stand_where_desktop_drew_them() {
    let names = ["A", "B", "C", "D", "E", "F", "G", "H"];
    let img = two_series(
        "clusteredColumnChart",
        (1138.0, 480.0),
        &names,
        &[[10000.0, 9000.0]; 8],
    );
    let b = bars(&img);
    let (pitch, step) = (b[1].0 - b[0].0, b[2].0 - b[0].0);
    assert!(close(b[0].0, 0.4 * step, 0.1), "{} for {step}", b[0].0);
    let gap = (pitch - b[0].2) / pitch;
    assert!(close(gap, 6.36 / 63.59, 0.002), "{gap}");
    let mid = |s: &str| {
        let t = img.texts.iter().find(|t| t.text == s).unwrap();
        t.y + t.h / 2.0
    };
    let over = b[0].1 - mid("10,000");
    assert!(close(over, 14.9, 0.6), "{over} px over the column");
    let under = mid("A") - (b[0].1 + b[0].3);
    assert!(close(under, 8.0, 0.6), "{under} px under the plot");
}

/// A card's accent bar is cut to the card's rounded corners, on each side it can take.
#[test]
fn a_cards_accent_bar_is_clipped_to_its_corners() {
    for side in ["left", "right", "top", "bottom"] {
        let img = draw(
            json!({"name": "v", "type": "cardVisual", "x": 0, "y": 0, "width": 200, "height": 100,
            "format": {"padding": {"top": 0, "bottom": 0, "left": 0, "right": 0},
                "background": {"show": false}, "border": {"show": false},
                "card": {"accent_bar": {"show": true, "color": "#000000", "width": 4, "position": side}}},
            "data": {"status": "ok", "columns": [{"name": "T", "role": "Data", "kind": "measure"}],
                "rows": [[5]]}}),
        );
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let dark = |x: f32, y: f32| {
            let p = pm.pixel((x * img.scale) as u32, (y * img.scale) as u32).unwrap();
            p.red() < 40
        };
        let (middle, corners) = match side {
            "left" => ((2.0, 50.0), [(1.0, 1.0), (1.0, 98.5)]),
            "right" => ((198.0, 50.0), [(198.5, 1.0), (198.5, 98.5)]),
            "top" => ((100.0, 2.0), [(1.0, 1.0), (198.5, 1.0)]),
            _ => ((100.0, 98.0), [(1.0, 98.5), (198.5, 98.5)]),
        };
        assert!(dark(middle.0, middle.1), "{side}: no bar");
        for (x, y) in corners {
            assert!(!dark(x, y), "{side}: the bar fills the corner at {x}, {y}");
        }
    }
}

/// The secondary axis of a combo on a plot of 525 px: one value is widened by a fifth as on the
/// shorter plots, so 15 of the 20 recorded axes tick as Desktop drew them; the other five are
/// listed.
#[test]
fn tall_secondary_axes_widen_a_lone_value_as_desktop() {
    let rec: Value = serde_json::from_str(include_str!(
        "../../engine/tests/desktop/combo_secondary_g196.json"
    ))
    .unwrap();
    let (mut read, mut differ) = (0, Vec::new());
    for c in rec["cases"].as_array().unwrap() {
        let Some(want) = c["desktop"]["700"].as_array() else {
            continue;
        };
        read += 1;
        let v: Vec<f64> = c["values"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        let (lo, hi) = v
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        let got = axes::secondary(lo, hi, 525.0, 12.0, None).ticks;
        let same = got.len() == want.len()
            && got
                .iter()
                .zip(want)
                .all(|(g, w)| (g - w.as_f64().unwrap()).abs() < 1e-6);
        if !same {
            differ.push((lo, hi));
        }
    }
    assert_eq!(read, 20);
    let left = [
        (95.0, 140.0),
        (120.0, 120.0),
        (-3.0, -3.0),
        (-0.45, 0.95),
        (-0.2, 0.9),
    ];
    assert_eq!(differ, left);
}

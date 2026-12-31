//! A visual that reads from right to left (`rtl` in the snapshot, docs/dev/right-to-left.md): what is
//! at the left is drawn at the right, texts stay readable, and the hits follow the drawing.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;
use crate::hits::{Hit, HitAction, HitShape};

const W: f32 = 640.0;

fn page(visual: Value, rtl: bool) -> Value {
    let mut v = json!({"name": "v", "x": 0, "y": 0, "width": W, "height": 360, "title": "Heading"});
    let o = v.as_object_mut().unwrap();
    o.extend(visual.as_object().unwrap().clone());
    if rtl {
        o.insert("rtl".into(), json!(true));
    }
    json!({"version": 1, "model": {"culture": "en-US"},
           "report": {"pages": [{"name": "p", "display_name": "P", "width": W, "height": 360, "visuals": [v]}]}})
}

fn draw(visual: &Value, rtl: bool) -> PageImage {
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let assets = HashMap::<String, Vec<u8>>::new();
    let snap = page(visual.clone(), rtl);
    let img = render_page(&snap, 0, &assets, &FontBook::bundled_only(), &o).unwrap();
    // look at the pictures: BICRAFT_MIRROR_SHOTS=DIR cargo test -p bicraft-render --lib mirror
    if let Ok(dir) = std::env::var("BICRAFT_MIRROR_SHOTS") {
        let side = if rtl { "rtl" } else { "ltr" };
        let t = visual["type"].as_str().unwrap();
        std::fs::write(format!("{dir}/{t}-{side}.png"), &img.png).unwrap();
        let pdf = render_pdf(&snap, &[0], &assets, &FontBook::bundled_only(), &o, t).unwrap();
        std::fs::write(format!("{dir}/{t}-{side}.pdf"), &pdf.bytes).unwrap();
    }
    img
}

/// The middle of the first text drawn as `text`.
fn middle(img: &PageImage, text: &str) -> f32 {
    let r = img.texts.iter().find(|r| r.text == text);
    let r = r.unwrap_or_else(|| panic!("`{text}` is not drawn: {:?}", img.texts));
    r.x + r.w / 2.0
}

fn rows(cols: Value, rows: Value) -> Value {
    json!({"status": "ok", "columns": cols, "rows": rows})
}

fn table() -> Value {
    json!({"type": "tableEx", "data": rows(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        json!([["North", 120], ["South", 80]]))})
}

fn chart(kind: &str) -> Value {
    json!({"type": kind, "format": {"legend": {"show": true, "position": "Right"}}, "data": rows(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "First", "role": "Y", "kind": "measure"},
               {"name": "Second", "role": "Y", "kind": "measure"}]),
        json!([["North", 120, 60], ["South", 80, 110], ["West", 45, 168]]))})
}

/// `a` is left of `b` read from left to right, right of it from right to left.
fn swaps(visual: &Value, a: &str, b: &str) {
    let (ltr, rtl) = (draw(visual, false), draw(visual, true));
    let t = &visual["type"];
    assert!(middle(&ltr, a) < middle(&ltr, b), "{t}: {a} before {b}");
    assert!(middle(&rtl, a) > middle(&rtl, b), "{t}: {a} after {b}");
}

#[test]
fn a_tables_first_column_and_a_title_are_at_the_right() {
    swaps(&table(), "Region", "Total");
    swaps(&table(), "North", "120");
    let titled = chart("clusteredColumnChart");
    let (ltr, rtl) = (draw(&titled, false), draw(&titled, true));
    assert!(middle(&ltr, "Heading") < W / 2.0 && middle(&rtl, "Heading") > W / 2.0);
}

#[test]
fn a_matrixs_row_headers_are_at_the_right() {
    let m = json!({"type": "pivotTable", "data": rows(
        json!([{"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
               {"name": "Year", "role": "Columns", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        json!([["North", "2024", 120], ["North", "2025", 130], ["South", "2024", 80], ["South", "2025", 95]]))});
    swaps(&m, "North", "120");
    swaps(&m, "2024", "2025");
}

#[test]
fn a_charts_legend_axes_and_categories_change_sides() {
    for kind in ["clusteredColumnChart", "lineChart", "areaChart"] {
        swaps(&chart(kind), "North", "First");
        swaps(&chart(kind), "North", "West");
        // the value axis
        swaps(&chart(kind), "100", "North");
    }
    swaps(&chart("clusteredBarChart"), "North", "First");
    swaps(&chart("clusteredBarChart"), "0", "50");
}

#[test]
fn a_slicers_labels_are_left_of_their_boxes_and_the_hits_follow() {
    let s = json!({"type": "slicer", "data": rows(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]),
        json!([["North"], ["South"]]))});
    let (ltr, rtl) = (draw(&s, false), draw(&s, true));
    assert!(middle(&ltr, "North") < W / 2.0 && middle(&rtl, "North") > W / 2.0);
    for img in [&ltr, &rtl] {
        let r = img.texts.iter().find(|r| r.text == "South").unwrap();
        let hit = hits::hit_at(&img.hits, r.x + r.w / 2.0, r.y + r.h / 2.0).unwrap();
        let HitAction::Send { action, .. } = &hit.action else {
            panic!("{hit:?}");
        };
        assert_eq!(action["value"], "South");
    }
}

/// Each cell's hit is under its text, in both directions.
#[test]
fn the_cells_hits_are_under_their_texts() {
    for rtl in [false, true] {
        let img = draw(&table(), rtl);
        for text in ["North", "120", "South", "80"] {
            let r = img.texts.iter().find(|r| r.text == text).unwrap();
            let hit = hits::hit_at(&img.hits, r.x + r.w / 2.0, r.y + r.h / 2.0).unwrap();
            assert_eq!(hit.cell.as_ref().map(|c| c.text.as_str()), Some(text), "{rtl}");
        }
    }
}

/// The legend of a map starts at the right, a mark before its name; the places stay where they are.
#[test]
fn a_maps_legend_is_turned_and_its_places_are_not() {
    let map = json!({"type": "map", "format": {"legend": {"show": true}}, "data": rows(
        json!([{"name": "City", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Country", "role": "Series", "kind": "column", "data_type": "string"},
               {"name": "Lat", "role": "Y", "kind": "column", "data_type": "double"},
               {"name": "Lon", "role": "X", "kind": "column", "data_type": "double"}]),
        json!([["Rabat", "First", 34.0, -6.8], ["Cairo", "Second", 30.0, 31.2]]))});
    swaps(&map, "First", "Second");
    let places = |rtl: bool| {
        let hits = draw(&map, rtl).hits;
        let at = |h: &Hit| match h.shape {
            HitShape::Circle { cx, .. } => Some(cx),
            _ => None,
        };
        hits.iter().filter_map(at).collect::<Vec<f32>>()
    };
    let west_to_east = places(false);
    assert!(west_to_east.len() >= 2, "{west_to_east:?}");
    assert_eq!(west_to_east, places(true));
}

/// A map's places, a picture's pixels and a shape keep their left and right.
#[test]
fn a_shape_is_not_turned() {
    let shape = json!({"type": "shape", "title": "", "shape": {"tile": "arrow", "fill": "#FF0000"}});
    let (ltr, rtl) = (draw(&shape, false), draw(&shape, true));
    assert!(rtl.png == ltr.png);
    // an arrow, which would show that it was
    let px = tiny_skia::Pixmap::decode_png(&ltr.png).unwrap();
    assert!((0..px.width()).any(|x| px.pixel(x, 40) != px.pixel(px.width() - 1 - x, 40)));
}

/// Every visual type draws in a mirror: as much ink, no text lost, none drawn off the page.
#[test]
fn every_type_draws_as_much_from_right_to_left() {
    for kind in [
        "card",
        "cardVisual",
        "multiRowCard",
        "stackedColumnChart",
        "hundredPercentStackedBarChart",
        "stackedAreaChart",
        "lineClusteredColumnComboChart",
        "pieChart",
        "donutChart",
        "listSlicer",
        "advancedSlicerVisual",
        "gauge",
        "kpi",
        "funnel",
        "waterfallChart",
        "treemap",
        "ribbonChart",
    ] {
        let (ltr, rtl) = (draw(&chart(kind), false), draw(&chart(kind), true));
        let sorted = |img: &PageImage| {
            let mut t: Vec<String> = img.texts.iter().map(|r| r.text.clone()).collect();
            t.sort();
            t
        };
        assert_eq!(sorted(&ltr), sorted(&rtl), "{kind}");
        for (a, b) in ltr.texts.iter().zip(&rtl.texts) {
            let (left, right) = (a.x + a.w / 2.0, W - (b.x + b.w / 2.0));
            assert!((left - right).abs() < 1.5, "{kind}: {a:?} / {b:?}");
        }
        assert_eq!(ltr.hits.len(), rtl.hits.len(), "{kind}");
    }
}

/// A sideways scroll bar starts at the right and says so to the app.
#[test]
fn a_sideways_scroll_bar_starts_at_the_right() {
    let cols: Vec<Value> = (0..30)
        .map(|i| json!({"name": format!("Column number {i}"), "role": "Values", "kind": "measure"}))
        .collect();
    let row: Vec<Value> = (0..30).map(|i| json!(i * 1000)).collect();
    let wide = json!({"type": "tableEx", "data": rows(json!(cols), json!([row]))});
    let bar = |rtl: bool| -> (f64, f64, f64, Value) {
        let img = draw(&wide, rtl);
        let (m, w) = img
            .hits
            .iter()
            .find_map(|h| match &h.action {
                HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == true => {
                    Some((m.clone(), h.shape.bounds().2))
                }
                _ => None,
            })
            .expect("a sideways scroll bar");
        let n = |k: &str| m[k].as_f64().unwrap();
        (n("thumb_at"), n("thumb_len"), f64::from(w), m["reversed"].clone())
    };
    let (at, len, w, reversed) = bar(false);
    assert!(at + len < w / 2.0 && reversed.is_null(), "{at} {len} {w}");
    let (at, _, w, reversed) = bar(true);
    assert!(at > w / 2.0 && reversed == true, "{at} {w}");
}

#[test]
fn a_mirrored_hit_covers_the_mirrored_points() {
    let q = std::f32::consts::FRAC_PI_2;
    let sector = HitShape::Sector {
        cx: 10.0,
        cy: 10.0,
        r0: 1.0,
        r1: 9.0,
        a0: 0.3,
        a1: q,
    };
    let rect = HitShape::Rect {
        x: 2.0,
        y: 3.0,
        w: 4.0,
        h: 5.0,
    };
    let poly = HitShape::Polygon {
        rings: vec![vec![(0.0, 0.0), (8.0, 0.0), (0.0, 8.0)]],
    };
    for shape in [sector, rect, poly] {
        let hit = Hit {
            visual: "v".into(),
            shape,
            action: HitAction::None,
            tip: Vec::new(),
            tip_head: None,
            tip_marks: Vec::new(),
            item: None,
            check: None,
            cell: None,
            stop: None,
        };
        let turned = hit.mirrored(100.0);
        for i in 0..40 {
            for j in 0..40 {
                let (x, y) = (i as f32 * 0.5 + 0.21, j as f32 * 0.5 + 0.17);
                assert_eq!(
                    hit.shape.contains(x, y),
                    turned.shape.contains(100.0 - x, y),
                    "{hit:?} {x} {y}"
                );
            }
        }
    }
}

/// An icon of a conditional format moves with its cell and is not reflected: an arrow up to the right
/// stays one.
#[test]
fn a_cells_icon_keeps_its_direction() {
    let mut t = table();
    t["data"]["cell_styles"] = json!([{"r": 0, "c": 1, "icon": {"name": "arrowUpRight"}}]);
    for rtl in [false, true] {
        let px = tiny_skia::Pixmap::decode_png(&draw(&t, rtl).png).unwrap();
        // the arrow's green, in a page of greys
        let mut green = Vec::new();
        for y in 0..px.height() {
            for x in 0..px.width() {
                let c = px.pixel(x, y).unwrap();
                if c.green() > c.red().saturating_add(60) && c.green() > c.blue().saturating_add(60) {
                    green.push((x, y));
                }
            }
        }
        let top = green.first().expect("the icon").1;
        let bottom = green.last().expect("the icon").1;
        let mean = |of: &dyn Fn(u32) -> bool| {
            let x: Vec<f32> = green.iter().filter(|p| of(p.1)).map(|p| p.0 as f32).collect();
            x.iter().sum::<f32>() / x.len() as f32
        };
        let middle = u32::midpoint(top, bottom);
        assert!(mean(&|y| y < middle) > mean(&|y| y > middle), "{rtl}");
    }
}

/// A text box starts its lines from the right, and the one set to the right from the left.
#[test]
fn a_text_boxs_lines_start_from_the_right() {
    let text = |align: &str| {
        json!({"type": "textbox", "title": "", "text": {"paragraphs": [
            {"align": align, "runs": [{"text": "Hello", "font_size": 18}]}]}})
    };
    let at = |align: &str, rtl: bool| middle(&draw(&text(align), rtl), "Hello") < W / 2.0;
    assert!(at("left", false) && !at("left", true));
    assert!(!at("right", false) && at("right", true));
}

/// A text that begins in Hebrew is laid out from the left in a visual read from left to right, as in
/// Power BI Desktop, and from its first letter in one read from right to left.
#[test]
fn a_text_of_two_scripts_is_laid_out_as_its_visual_reads() {
    let title = |text: &str| {
        let mut v = chart("clusteredColumnChart");
        v["title"] = json!(text);
        v
    };
    let box_of = |text: &str| {
        json!({"type": "textbox", "title": "", "text": {"paragraphs": [
            {"runs": [{"text": text, "font_size": 18}, {"text": " 2026", "font_size": 18, "bold": true}]}]}})
    };
    let text = "\u{5d0}\u{5d1} 2026 (Net)";
    let from_the_left = format!("\u{200e}{text}");
    let from_the_right = format!("\u{200f}{text}");
    for made in [&title as &dyn Fn(&str) -> Value, &box_of] {
        let png = |text: &str, rtl: bool| draw(&made(text), rtl).png;
        assert!(png(text, false) == png(&from_the_left, false));
        assert!(png(text, true) == png(&from_the_right, true));
        // (the two orders are not one)
        assert!(png(text, true) != png(&from_the_left, true), "{}", made(text));
    }
    // what is listed is the text, without a mark
    assert!(draw(&title(text), false).texts.iter().any(|t| t.text == text));
}

/// Numbers of a turned table end one under the other.
#[test]
fn numbers_of_a_turned_table_keep_units_under_units() {
    let made = json!({"type": "tableEx", "title": "", "data": rows(
        json!([{"name": "City", "role": "Values", "kind": "column", "data_type": "string"},
               {"name": "Sales", "role": "Values", "kind": "measure"}]),
        json!([["A", 3], ["B", 1_234_567]]))});
    let ends = |rtl: bool| {
        let img = draw(&made, rtl);
        let end = |digit: &str| {
            let r = img.texts.iter().find(|r| r.text.starts_with(digit)).unwrap();
            r.x + r.w
        };
        (end("3") - end("1")).abs() < 0.6
    };
    assert!(ends(false) && ends(true));
}

/// On a page read from right to left, a PDF's reader meets the visual at the right first.
#[test]
fn a_pdf_reads_the_visuals_of_a_page_from_the_right() {
    let read = |rtl: bool| {
        let text = |name: &str, x: u32| {
            json!({"name": name, "type": "textbox", "x": x, "y": 0, "width": 300, "height": 40, "rtl": rtl,
                   "text": {"paragraphs": [{"runs": [{"text": name, "font_size": 18}]}]}})
        };
        let snap = json!({"version": 1, "model": {"culture": "en-US"}, "report": {"pages": [
            {"name": "p", "display_name": "P", "width": W, "height": 360, "rtl": rtl,
             "visuals": [text("At the left", 0), text("At the right", 320)]}]}});
        let o = RenderOptions {
            system_fonts: false,
            ..RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let doc = render_pdf(&snap, &[0], &none, &FontBook::bundled_only(), &o, "T").unwrap();
        let info = pdf_read::inspect(&doc.bytes).unwrap();
        let read = info.structure.iter().filter(|n| n.role == "P");
        read.map(|n| n.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(read(false), ["At the left", "At the right"]);
    assert_eq!(read(true), ["At the right", "At the left"]);
}

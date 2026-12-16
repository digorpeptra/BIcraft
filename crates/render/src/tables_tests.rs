//! Tests of tables and matrices (`tables.rs`): Desktop 2.158's grid layout (row height from the
//! row padding, clipped last row, pinned total, scrollbar, sort arrow, column widths) and
//! matrices with many column groups.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::canvas::Rgb;
use crate::{FontBook, RenderOptions, render_page};

fn texts(visual: Value, theme: Value) -> Vec<crate::canvas::TextRun> {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme, "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [visual]}]}
    });
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o)
        .unwrap()
        .texts
}

fn theme() -> Value {
    json!({"name": "T", "data_colors": ["#118DFF"], "foreground": "#252423", "background": "#FFFFFF"})
}

/// A matrix of 12 months × 14 families (the first one blank), one value each.
fn matrix() -> Value {
    let families: Vec<Value> = std::iter::once(Value::Null)
        .chain((1..14).map(|i| json!(format!("F{i:02}"))))
        .collect();
    let mut rows = Vec::new();
    for m in 1..=12 {
        for f in &families {
            rows.push(json!([format!("M{m:02}"), f, 1.0]));
        }
    }
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 1200, "height": 460, "title": "",
        "format": {"title": {"show": false}, "table": {"row_padding": 3, "font_size": 10.5, "sort": [{"column": 0, "descending": false}]}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "Month", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Family", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "Spend", "role": "Values", "kind": "measure", "data_type": "double"}]}})
}

#[test]
fn matrix_shows_every_column_group_and_month() {
    let t = texts(matrix(), theme());
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    for i in 1..14 {
        let h = format!("F{i:02}");
        assert!(text.contains(&h.as_str()), "{h} missing: {text:?}");
    }
    for m in 1..=12 {
        let h = format!("M{m:02}");
        assert!(text.contains(&h.as_str()), "{h} missing: {text:?}");
    }
    // the grand total covers every cell; the blank family's header is empty, not "(Blank)"
    assert!(text.contains(&"168"), "{text:?}");
    assert!(!text.iter().any(|x| x.contains("Blank")), "{text:?}");
    // rows are line (19 px at 10.5 pt) + 2 × padding + rule
    let y = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.y).unwrap();
    assert!(
        (y("M02") - y("M01") - 26.0).abs() < 0.6,
        "{} {}",
        y("M01"),
        y("M02")
    );
}

#[test]
fn overflowing_table_clips_its_last_row_and_pins_the_total() {
    let rows: Vec<Value> = (0..30).map(|i| json!([format!("R{i:02}"), 1.0])).collect();
    let v = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 324, "title": "",
        "format": {"title": {"show": false},
                   "table": {"row_padding": 6, "font_size": 10.5, "column_widths": [{"column": 0, "width": 300}],
                             "sort": [{"column": 0, "descending": true}]}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "Name", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}]}});
    let t = texts(v, theme());
    let shown: Vec<&str> = t
        .iter()
        .filter(|r| r.text.starts_with('R'))
        .map(|r| r.text.as_str())
        .collect();
    // a 40 px header (with the sort arrow), 32 px rows and total: 7 rows whole, the 8th cut
    // (its text still drawn), the total at the bottom
    let pos: Vec<(String, f32)> = t.iter().map(|r| (r.text.clone(), r.y)).collect();
    assert_eq!(shown.len(), 8, "{pos:?}");
    let total = t.iter().find(|r| r.text == "Total").unwrap();
    let last = t.iter().find(|r| r.text == "R07").unwrap();
    assert!(
        total.y > last.y + 16.0 && total.y < 324.0,
        "{} {}",
        total.y,
        last.y
    );
    // the column keeps its width: the second column starts at 300
    let amount = t.iter().find(|r| r.text == "Amount").unwrap();
    assert!(amount.x >= 300.0, "{}", amount.x);
}

fn render(visual: Value, theme: Value) -> (tiny_skia::Pixmap, Vec<crate::canvas::TextRun>) {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": [{"name": "Sales", "columns": [], "measures": [
            {"name": "Amount", "format_string": "#,0"}, {"name": "Rate", "format_string": "0.0%"}]}]},
        "report": {"theme": theme, "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [visual]}]}
    });
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let p = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    (tiny_skia::Pixmap::decode_png(&p.png).unwrap(), p.texts)
}

/// Whether a pixel is the scrollbar thumb's grey (#AFAEAD).
fn thumb_grey(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> bool {
    pm.pixel(x, y)
        .is_some_and(|p| (i32::from(p.red()) - 0xaf).abs() < 6 && (i32::from(p.blue()) - 0xad).abs() < 6)
}

/// Rows of the thumb's grey in pixel column `x`.
fn thumb_rows(pm: &tiny_skia::Pixmap, x: u32) -> Vec<u32> {
    (0..pm.height()).filter(|y| thumb_grey(pm, x, *y)).collect()
}

/// A table of `n` items and `cols` value columns, `h` px high, in the classic look.
fn items(n: usize, h: u32, cols: usize) -> Value {
    let rows: Vec<Value> = (1..=n)
        .map(|i| {
            let mut r = vec![json!(format!("Item {i:04}"))];
            r.extend((0..cols).map(|k| json!(100_000.0 - i as f64 * 7.0 + k as f64 * 1_000_000.0)));
            Value::Array(r)
        })
        .collect();
    let mut columns =
        vec![json!({"name": "Name", "role": "Values", "kind": "column", "data_type": "string"})];
    columns.extend((0..cols).map(|k| {
        json!({"name": format!("Value measure {k:02}"), "role": "Values", "kind": "measure",
               "data_type": "double", "format_string": "#,0.00"})
    }));
    let w = if cols > 1 { 400 } else { 200 };
    json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": w, "height": h,
        "title": "", "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": rows, "columns": columns, "total_rows": n}})
}

#[test]
fn classic_tables_scroll_with_desktops_thumb() {
    // Desktop 2.158 (no theme): a 300 px table of 20 rows shows 15 (the last cut) and a thumb
    // of 211 px from 6.5 px under the visual's top, 13 to 5 px from its right edge; 59 rows:
    // 72 px; 500 rows: the 8 px minimum
    for (n, len) in [(20usize, 211.0f32), (59, 72.0), (500, 8.0)] {
        let (pm, t) = render(items(n, 300, 1), Value::Null);
        assert!(t.iter().any(|r| r.text == "Item 0015"), "{n}");
        assert!(!t.iter().any(|r| r.text == "Item 0016"), "{n}");
        let ys = thumb_rows(&pm, 191);
        let (a, z) = (ys.first().copied().unwrap_or(0), ys.last().copied().unwrap_or(0));
        assert!((a as f32 - 6.5).abs() <= 1.5, "{n}: thumb starts at {a}");
        assert!(
            ((z + 1 - a) as f32 - len).abs() <= 3.0,
            "{n}: thumb {a}..{z}, want {len}"
        );
    }
    // 10 rows fit: no thumb
    let (pm, _) = render(items(10, 300, 1), Value::Null);
    assert!(thumb_rows(&pm, 191).is_empty());
}

#[test]
fn wide_grids_keep_their_widths_and_scroll_sideways() {
    // 11 columns in a 400 px table: columns keep their natural widths (no ellipsis), the grid
    // is cut at the visual's edge and a horizontal thumb runs under it
    let (pm, t) = render(items(10, 300, 10), Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains(&"Value measure 00"), "{text:?}");
    assert!(!text.iter().any(|x| x.ends_with('…')), "{text:?}");
    assert!(t.iter().all(|r| r.x < 400.0));
    // the thumb: 8 px high at the bottom (y 287..295), from x 6.5, about the visible share
    let row: Vec<u32> = (0..400).filter(|x| thumb_grey(&pm, *x, 291)).collect();
    assert!(row.len() > 20 && row.len() < 300, "{}", row.len());
    assert!(
        row.first().is_some_and(|x| (5..=8).contains(x)),
        "{:?}",
        row.first()
    );
}

/// Two row fields, one column field, a sum and a ratio, with the engine's levels: the rows
/// collapsed to Region (`row_levels` 1), the totals evaluated (the ratio's are no sums).
fn region_matrix(format: Value) -> Value {
    let mut rows = Vec::new();
    for (r, k) in [("East", 1.0), ("West", 2.0)] {
        for c in ["Bikes", "Clothing"] {
            for ch in ["Online", "Store"] {
                rows.push(json!([r, c, ch, 100.0 * k, 0.5]));
            }
        }
    }
    let lvl = |rows: usize, cols: usize, data: Value| json!({"rows": rows, "columns": cols, "data": data});
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}, "table": format},
        "data": {"status": "ok", "rows": rows, "row_levels": 1, "columns": [
            {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Category", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Channel", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"},
            {"name": "Rate", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "0.0%"}],
            "subtotals": [
                lvl(0, 0, json!([[null, null, null, 1200.0, 0.41]])),
                lvl(0, 1, json!([[null, null, "Online", 600.0, 0.42], [null, null, "Store", 600.0, 0.43]])),
                lvl(1, 0, json!([["East", null, null, 400.0, 0.44], ["West", null, null, 800.0, 0.45]])),
                lvl(1, 1, json!([["East", null, "Online", 200.0, 0.46], ["East", null, "Store", 200.0, 0.47],
                                 ["West", null, "Online", 400.0, 0.48], ["West", null, "Store", 400.0, 0.49]]))]}})
}

#[test]
fn matrix_draws_the_engines_subtotals_collapsed() {
    let (_, t) = render(region_matrix(json!({})), Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    // collapsed to Region: no categories; the cells and totals are the engine's levels
    assert!(!text.contains(&"Bikes"), "{text:?}");
    for s in [
        "46.0%", "49.0%", "44.0%", "45.0%", "42.0%", "43.0%", "41.0%", "1,200", "400",
    ] {
        assert!(text.contains(&s), "{s} missing: {text:?}");
    }
    // the total column's cells are bold
    let bold = |s: &str| t.iter().filter(|r| r.text == s).all(|r| r.weight >= 700);
    assert!(bold("41.0%") && bold("44.0%"), "{text:?}");
    assert_eq!(text.iter().filter(|x| **x == "Total").count(), 2, "{text:?}");
}

#[test]
fn matrix_subtotal_switches() {
    // rowSubtotals off: no total row; columnSubtotals off: no total column
    let (_, t) = render(region_matrix(json!({"row_subtotals": false})), Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(!text.contains(&"41.0%") && !text.contains(&"42.0%"), "{text:?}");
    assert!(text.contains(&"44.0%"), "{text:?}");
    let (_, t) = render(region_matrix(json!({"column_subtotals": false})), Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(!text.contains(&"44.0%") && !text.contains(&"41.0%"), "{text:?}");
    assert!(text.contains(&"42.0%"), "{text:?}");
    assert_eq!(text.iter().filter(|x| **x == "Total").count(), 1, "{text:?}");
}

#[test]
fn expanded_matrix_puts_subtotals_on_top_or_bottom() {
    // every level shown (no row_levels): a member's row carries its subtotal (top), or a
    // "Total" row follows its children (bottom)
    let mut m = region_matrix(json!({}));
    if let Some(d) = m["data"].as_object_mut() {
        d.remove("row_levels");
    }
    let (_, t) = render(m.clone(), Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains(&"Bikes") && text.contains(&"44.0%"), "{text:?}");
    let y = |t: &[crate::canvas::TextRun], s: &str| t.iter().find(|r| r.text == s).map(|r| r.y).unwrap();
    assert!(y(&t, "44.0%") < y(&t, "Bikes"), "{text:?}");
    m["format"]["table"] = json!({"row_subtotals_position": "bottom"});
    let (_, t) = render(m, Value::Null);
    assert!(y(&t, "44.0%") > y(&t, "Bikes"));
}

/// `region_matrix` with every level the engine would send for an expanded hierarchy.
fn expanded(format: Value, data: Value) -> Value {
    let mut m = region_matrix(format);
    if let (Some(d), Some(extra)) = (m["data"].as_object_mut(), data.as_object()) {
        d.remove("row_levels");
        for (k, v) in extra {
            d.insert(k.clone(), v.clone());
        }
    }
    m
}

#[test]
fn single_expanded_member_shows_its_children_only() {
    // Desktop's "Expand > Selection" on West: East stays collapsed, both top rows bold
    let m = expanded(
        json!({}),
        json!({"row_expansion": {"open": [false, false], "toggled": [["West"]]}}),
    );
    let (_, t) = render(m, Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text.iter().filter(|x| **x == "Bikes").count(), 1, "{text:?}");
    let run = |s: &str| t.iter().find(|r| r.text == s).unwrap();
    assert!(
        run("Bikes").y > run("West").y && run("East").weight >= 700,
        "{text:?}"
    );
}

#[test]
fn per_level_subtotals_and_labels() {
    // bottom subtotals labelled per level; the grand total switched off by the top level
    let m = expanded(
        json!({"row_subtotals_position": "bottom"}),
        json!({"row_level_totals": [{"show": false}, {"label": "Sous-cat"}]}),
    );
    let (_, t) = render(m, Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(text.iter().filter(|x| **x == "Sous-cat").count(), 2, "{text:?}");
    assert!(!text.contains(&"41.0%"), "{text:?}");
    // the subtotal row sits at its children's indent
    let x = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.x).unwrap();
    assert!((x("Sous-cat") - x("Bikes")).abs() < 0.5, "{text:?}");
    // a visual-wide label names every subtotal and the grand total
    let m = expanded(
        json!({"row_subtotals_position": "bottom", "row_subtotals_label": "ST"}),
        json!({}),
    );
    let (_, t) = render(m, Value::Null);
    assert_eq!(t.iter().filter(|r| r.text == "ST").count(), 3);
}

#[test]
fn expanded_column_levels_get_header_rows() {
    // Channel expanded over Category: member labels over their children, a bold "Total"
    // after each member's children, the grand total last
    let mut rows = Vec::new();
    for r in ["East", "West"] {
        for ch in ["Online", "Store"] {
            for c in ["Bikes", "Clothing"] {
                rows.push(json!([r, ch, c, 10.0]));
            }
        }
    }
    let m = json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 900, "height": 300, "title": "",
        "format": {"title": {"show": false}, "table": {"column_subtotals_label": "SousCol"}},
        "data": {"status": "ok", "rows": rows, "column_levels": 1,
            "column_expansion": {"open": [true, false], "toggled": []}, "columns": [
            {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Channel", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "Category", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"}]}});
    let (_, t) = render(m, Value::Null);
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    for s in ["Channel", "Online", "Store", "Region"] {
        assert_eq!(text.iter().filter(|x| **x == s).count(), 1, "{s}: {text:?}");
    }
    assert_eq!(text.iter().filter(|x| **x == "Bikes").count(), 2, "{text:?}");
    // two member subtotals and the grand total, all labelled
    assert_eq!(text.iter().filter(|x| **x == "SousCol").count(), 3, "{text:?}");
    let run = |s: &str| t.iter().find(|r| r.text == s).unwrap();
    assert!(
        run("Online").y < run("Bikes").y && run("Channel").y < run("Region").y,
        "{text:?}"
    );
    // 40 = East's sum over Channel x Category, from the summed levels
    assert!(text.contains(&"40"), "{text:?}");
}

#[test]
fn five_row_levels_are_drawn_each_at_its_indent() {
    // regression: the renderer read four row fields at most, so a fifth level was dropped and
    // its parent's rows were drawn as leaves
    let names = ["L1", "L2", "L3", "L4", "L5"];
    let mut columns: Vec<Value> = names
        .iter()
        .map(|n| json!({"name": n, "role": "Rows", "kind": "column", "data_type": "string"}))
        .collect();
    columns.push(json!({"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"}));
    let m = json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 600, "height": 500, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": [["a", "b", "c", "d", "leaf1", 3.0], ["a", "b", "c", "d", "leaf2", 4.0]],
            "row_expansion": {"open": [true, true, true, true, false], "toggled": []},
            "subtotals": [
                {"rows": 0, "columns": 0, "data": [[null, null, null, null, null, 7.0]]},
                {"rows": 4, "columns": 0, "data": [["a", "b", "c", "d", null, 7.0]]}],
            "columns": columns}});
    let (_, t) = render(m, Value::Null);
    let run = |s: &str| {
        t.iter().find(|r| r.text == s).unwrap_or_else(|| {
            panic!(
                "{s} not drawn: {:?}",
                t.iter().map(|r| &r.text).collect::<Vec<_>>()
            )
        })
    };
    // the fifth level under the fourth, indented one more step
    assert!(run("leaf1").x > run("d").x + 5.0);
    assert!(run("leaf1").y > run("d").y);
    assert!(run("leaf2").y > run("leaf1").y);
}

/// A two-level matrix (Region > Category) collapsed to its top level, with +/- icons on and a
/// drill state saying the hierarchy has a level below the one shown.
fn plus_minus_matrix(buttons: bool) -> Value {
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "drill": {"role": "Rows", "matrix": true, "can_down": false, "top": 0, "bottom": 1},
        "format": {"title": {"show": false}, "table": {"expand_buttons": buttons}},
        "data": {"status": "ok", "rows": [["East", "Bikes", 10.0], ["East", "Toys", 5.0], ["West", "Bikes", 7.0]],
            "row_expansion": {"open": [false, false], "toggled": [["West"]]},
            "columns": [
                {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
                {"name": "Category", "role": "Rows", "kind": "column", "data_type": "string"},
                {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}]}})
}

fn page_hits(visual: Value) -> crate::PageImage {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [visual]}]}
    });
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        text_dump: true,
        ..RenderOptions::default()
    };
    render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap()
}

#[test]
fn matrix_row_headers_get_plus_minus_buttons_and_menus() {
    use crate::hits::HitAction;
    let img = page_hits(plus_minus_matrix(true));
    let menus: Vec<&Value> = img
        .hits
        .iter()
        .filter_map(|h| match &h.action {
            HitAction::Menu(m) => Some(m),
            _ => None,
        })
        .collect();
    // East (collapsed), West (expanded) and West's Bikes (the deepest level: no button)
    let paths: Vec<Value> = menus.iter().map(|m| m["path"].clone()).collect();
    assert!(
        paths.contains(&json!(["East"])) && paths.contains(&json!(["West"])),
        "{paths:?}"
    );
    assert!(paths.contains(&json!(["West", "Bikes"])), "{paths:?}");
    let open = |p: Value| menus.iter().find(|m| m["path"] == p).map(|m| m["open"].clone());
    assert_eq!(open(json!(["East"])), Some(json!(false)));
    assert_eq!(open(json!(["West"])), Some(json!(true)));
    assert_eq!(open(json!(["West", "Bikes"])), Some(Value::Null));
    // the buttons: + expands East, − collapses West
    let sends: Vec<Value> = img
        .hits
        .iter()
        .filter_map(|h| h.action_for(false))
        .filter(|a| a["action"].as_str().is_some_and(|s| s.starts_with("matrix_")))
        .collect();
    assert!(
        sends.contains(&json!({"action": "matrix_expand", "page": "p1", "visual": "m", "path": ["East"]})),
        "{sends:?}"
    );
    assert!(
        sends.contains(&json!({"action": "matrix_collapse", "page": "p1", "visual": "m", "path": ["West"]})),
        "{sends:?}"
    );
    // the label moves right of its button
    let x = |s: &str| img.texts.iter().find(|r| r.text == s).map(|r| r.x).unwrap();
    let plain = page_hits(plus_minus_matrix(false));
    let x0 = plain
        .texts
        .iter()
        .find(|r| r.text == "East")
        .map(|r| r.x)
        .unwrap();
    assert!(x("East") > x0 + 5.0, "{} {}", x("East"), x0);
    // icons off: menus only
    assert!(!plain.hits.iter().any(|h| {
        h.action_for(false)
            .is_some_and(|a| a["action"] == "matrix_expand")
    }));
    assert!(plain.hits.iter().any(|h| matches!(h.action, HitAction::Menu(_))));
}

/// A matrix row header is a data point: a click selects its member (`select` in its menu hit,
/// the right click still opens the menu), and a header the selection leaves out fades (G29).
#[test]
fn matrix_row_headers_select_their_member() {
    use crate::hits::HitAction;
    let img = page_hits(plus_minus_matrix(true));
    let select = |path: Value| -> Value {
        img.hits
            .iter()
            .find_map(|h| match &h.action {
                HitAction::Menu(m) if m["path"] == path => Some(m["select"].clone()),
                _ => None,
            })
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        select(json!(["East"])),
        json!({"action": "select", "page": "p1", "visual": "m", "point": [{"c": 0, "v": "East"}]})
    );
    assert_eq!(
        select(json!(["West", "Bikes"]))["point"],
        json!([{"c": 0, "v": "West"}, {"c": 1, "v": "Bikes"}])
    );
    // the header shows its member in its tooltip
    let tip = img
        .hits
        .iter()
        .find(|h| matches!(&h.action, HitAction::Menu(m) if m["path"] == json!(["East"])))
        .map(|h| h.tip.clone())
        .unwrap_or_default();
    assert_eq!(tip, vec![("Region".to_string(), "East".to_string())]);
    // a value cell names its value's data column, which See records follows (G49)
    assert!(
        img.hits
            .iter()
            .filter_map(|h| h.action_for(false))
            .any(|a| a["action"] == "select"
                && a["measure"] == json!(2)
                && a["point"] == json!([{"c": 0, "v": "East"}]))
    );
    // West selected: East's header goes under the white veil, West's does not
    let raw = |v: Value| {
        let s = json!({
            "version": 1,
            "model": {"culture": "en-US", "tables": []},
            "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                       "visuals": [v]}]}
        });
        let o = RenderOptions {
            system_fonts: false,
            hits: true,
            raw: true,
            ..RenderOptions::default()
        };
        render_page(
            &s,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap()
    };
    let ink = |img: &crate::PageImage, path: Value| -> u64 {
        let h = img
            .hits
            .iter()
            .find(|h| matches!(&h.action, HitAction::Menu(m) if m["path"] == path))
            .unwrap();
        let (x, y, w, hh) = h.shape.bounds();
        let mut sum = 0u64;
        for py in y.ceil() as u32..(y + hh).floor() as u32 {
            for px in x.ceil() as u32..(x + w).floor() as u32 {
                let i = ((py * img.width + px) * 4) as usize;
                sum += img.rgba[i..i + 3].iter().map(|c| u64::from(*c)).sum::<u64>();
            }
        }
        sum
    };
    let mut v = plus_minus_matrix(true);
    let plain = raw(v.clone());
    v["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "West"}]]}});
    let sel = raw(v);
    assert!(ink(&sel, json!(["East"])) > ink(&plain, json!(["East"])));
    assert_eq!(ink(&sel, json!(["West"])), ink(&plain, json!(["West"])));
}

#[test]
fn an_axis_expanded_down_a_level_concatenates_its_labels() {
    // "Expand all down one level": two category columns, Desktop's concatenated labels
    let v = json!({"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": [["Toys", "Ball", 5.0], ["Toys", "Kite", 7.0], ["Wheels", "Bike", 150.5]],
            "columns": [
                {"name": "Category", "role": "Category", "kind": "column", "data_type": "string"},
                {"name": "Product", "role": "Category", "kind": "column", "data_type": "string"},
                {"name": "Total", "role": "Y", "kind": "measure", "data_type": "double"}]}});
    let img = page_hits(v);
    let text: Vec<&str> = img.texts.iter().map(|r| r.text.as_str()).collect();
    assert!(text.iter().any(|t| t.contains("Toys Ball")), "{text:?}");
    assert!(text.iter().any(|t| t.contains("Wheels Bike")), "{text:?}");
    // a point names both levels
    let pts: Vec<Value> = img
        .hits
        .iter()
        .filter_map(|h| h.action_for(false))
        .filter(|a| a["action"] == "select")
        .map(|a| a["point"].clone())
        .collect();
    assert!(
        pts.contains(&json!([{"c": 0, "v": "Toys"}, {"c": 1, "v": "Kite"}])),
        "{pts:?}"
    );
}

/// A table of products with a sum and a sparkline (red, markers in blue: `markers` as Desktop
/// writes them, 2 the highest point; null: none written).
fn sparkline_table_with(chart: &str, markers: Value) -> Value {
    json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": [
                ["Bike", 425.0, {"sparkline": [[1, 100.0], [2, 300.0], [3, 25.0]]}],
                ["Car", 10.0, null],
                ["Ball", 5.0, {"sparkline": [[1, 5.0]]}]],
            "columns": [
                {"name": "Product", "role": "Values", "kind": "column", "data_type": "string"},
                {"name": "Sum of Amount", "role": "Values", "kind": "measure", "data_type": "double"},
                {"name": "Sum of Amount by Month", "role": "Values", "kind": "sparkline", "data_type": "sparkline",
                 "sparkline": {"chart_type": chart, "color": "#FF0000", "markers": markers, "marker_color": "#0000FF"}}]}})
}

/// A sparkline table with the highest point marked.
fn sparkline_table(chart: &str) -> Value {
    sparkline_table_with(chart, json!(2.0))
}

fn red(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> bool {
    pm.pixel(x, y)
        .is_some_and(|p| p.red() > 200 && p.green() < 80 && p.blue() < 80)
}

fn blue(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> bool {
    pm.pixel(x, y)
        .is_some_and(|p| p.blue() > 200 && p.red() < 80 && p.green() < 80)
}

/// The pixels of colour `f` in rows `y0..y1`, right of `x0`.
fn pixels_in(
    pm: &tiny_skia::Pixmap,
    f: fn(&tiny_skia::Pixmap, u32, u32) -> bool,
    x0: u32,
    y0: u32,
    y1: u32,
) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for y in y0..y1.min(pm.height()) {
        for x in x0..pm.width() {
            if f(pm, x, y) {
                out.push((x, y));
            }
        }
    }
    out
}

#[test]
fn sparkline_cells_are_small_charts() {
    for chart in ["column", "line"] {
        let (pm, t) = render(sparkline_table(chart), theme());
        let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
        assert!(text.contains(&"Sum of Amount by Month"), "{chart}: {text:?}");
        // the points are drawn, never written out
        assert!(
            !text.iter().any(|x| x.contains("sparkline") || x.contains('[')),
            "{chart}: {text:?}"
        );
        let run = |s: &str| t.iter().find(|r| r.text == s).unwrap();
        let (bike, car, ball) = (run("Bike"), run("Car"), run("Ball"));
        let value_x = run("425").x as u32 + 20;
        // a row's band: from a little above its text to a little above the next row's
        let band = |r: &crate::canvas::TextRun, next: f32| ((r.y - 4.0) as u32, (next - 4.0) as u32);
        let (b0, b1) = band(bike, car.y);
        let (c0, c1) = band(car, ball.y);
        let (l0, l1) = band(ball, ball.y + (car.y - bike.y));
        let bike_red = pixels_in(&pm, red, value_x, b0, b1);
        assert!(!bike_red.is_empty(), "{chart}: no sparkline in Bike's row");
        assert!(
            pixels_in(&pm, red, value_x, c0, c1).is_empty(),
            "{chart}: a blank cell is drawn"
        );
        // a single point: a bar or a dot (here under its highest-point marker)
        assert!(
            !pixels_in(&pm, red, value_x, l0, l1).is_empty()
                || !pixels_in(&pm, blue, value_x, l0, l1).is_empty(),
            "{chart}: a one-point sparkline is not drawn"
        );
        // the highest point's marker
        assert!(
            !pixels_in(&pm, blue, value_x, b0, b1).is_empty(),
            "{chart}: no marker"
        );
        if chart == "column" {
            // the tallest bar (300) is the middle one of three
            let (x0, x1) = bike_red
                .iter()
                .fold((u32::MAX, 0), |(a, b), (x, _)| (a.min(*x), b.max(*x)));
            let top = bike_red.iter().min_by_key(|(_, y)| *y).map(|(x, _)| *x).unwrap();
            let third = (x1 - x0) / 3;
            assert!(
                top >= x0 + third && top <= x1 - third,
                "{chart}: tallest at {top} in {x0}..{x1}"
            );
        }
    }
}

/// The Total row's sparkline (Desktop 2.159.1231.0 draws one in a table's and a matrix's Total
/// row: docs/formats/sparklines.md "Seen in Desktop"), from the engine's `totals` or a matrix's
/// grand-total level.
#[test]
fn the_total_row_draws_its_sparkline() {
    let total_pts = json!({"sparkline": [[1, 105.0], [2, 300.0], [3, 25.0]]});
    let mut table = sparkline_table("line");
    table["data"]["totals"] = json!([null, 440.0, total_pts]);
    let mut matrix = sparkline_table("line");
    matrix["type"] = json!("pivotTable");
    matrix["data"]["columns"][0]["role"] = json!("Rows");
    matrix["data"]["subtotals"] = json!([{"rows": 0, "columns": 0, "data": [[null, 440.0, total_pts]]}]);
    for (what, v) in [("table", table), ("matrix", matrix)] {
        let (pm, t) = render(v, theme());
        let run = |s: &str| {
            t.iter().find(|r| r.text == s).unwrap_or_else(|| {
                panic!(
                    "{what}: no {s} in {:?}",
                    t.iter().map(|r| &r.text).collect::<Vec<_>>()
                )
            })
        };
        let (bike, car, total) = (run("Bike"), run("Car"), run("Total"));
        let value_x = run("440").x as u32 + 20;
        let row_h = car.y - bike.y;
        let band = ((total.y - 4.0) as u32, (total.y + row_h - 4.0) as u32);
        // the rows' sparklines are drawn too (a matrix drew none before 2026-11-24)
        let (b0, b1) = ((bike.y - 4.0) as u32, (car.y - 4.0) as u32);
        assert!(
            !pixels_in(&pm, red, value_x, b0, b1).is_empty(),
            "{what}: no sparkline in Bike's row"
        );
        assert!(
            !pixels_in(&pm, red, value_x, band.0, band.1).is_empty(),
            "{what}: no sparkline in the Total row"
        );
    }
}

/// A line sparkline over dates or numbers places each point by its X value on one X range for
/// every cell of the visual, as Power BI Desktop 2.159.1231.0 draws it (docs/formats/sparklines.md
/// "Seen in Desktop", 2026-11-24): a row whose points cover the first tenth of the visual's dates
/// stays in the first tenth of its cell, a single point on the last date sits at the right.
#[test]
fn sparkline_points_share_the_visuals_x_range() {
    let mut v = sparkline_table_with("line", json!(0.0));
    v["data"]["rows"] = json!([
        ["Bike", 30.0, {"sparkline": [["2026-01-01T00:00:00", 10.0], ["2026-01-11T00:00:00", 20.0]]}],
        ["Car", 10.0, null],
        ["Ball", 5.0, {"sparkline": [["2026-04-11T00:00:00", 5.0]]}]]);
    let (pm, t) = render(v, theme());
    let run = |s: &str| t.iter().find(|r| r.text == s).unwrap();
    let (bike, car, ball) = (run("Bike"), run("Car"), run("Ball"));
    let value_x = run("30").x as u32 + 20;
    let span = |y0: f32, y1: f32| {
        let px = pixels_in(&pm, red, value_x, (y0 - 4.0) as u32, (y1 - 4.0) as u32);
        px.iter()
            .fold((u32::MAX, 0), |(a, b), (x, _)| (a.min(*x), b.max(*x)))
    };
    let (a0, a1) = span(bike.y, car.y);
    let (b0, b1) = span(ball.y, ball.y + (car.y - bike.y));
    assert!(a1 > a0 && b1 >= b0, "nothing drawn: {a0}..{a1}, {b0}..{b1}");
    let b = (b0 + b1) / 2;
    // the cell's range is a0 (1 January) to b (11 April): Bike's line covers a tenth of it
    assert!(
        b > a1,
        "Ball's point at {b} is not right of Bike's line {a0}..{a1}"
    );
    assert!(
        (a1 - a0) * 5 < b - a0,
        "Bike's line {a0}..{a1} is not in the first tenth of {a0}..{b}"
    );
}

/// Power BI Desktop 2.160.1233.0 (2026-12-13, `oracle-gen charts`, page Spark;
/// docs/formats/sparklines.md "Seen in Desktop"): a text X axis and a column sparkline place
/// each point at its X on the X values of the whole visual, not spread over each cell. Full has
/// the letters a to h, Mid only c, d and e: Mid's points stand where Full's c and e stand (slots 2
/// and 4 of 8). Short's columns (days 20 to 28 of 0 to 59) stand in the second third of the cell.
#[test]
fn text_and_column_sparklines_share_the_visuals_x_values() {
    let spans = |chart: &str, rows: Value| {
        let mut v = sparkline_table_with(chart, json!(0.0));
        v["data"]["rows"] = rows;
        let (pm, t) = render(v, theme());
        let run = |s: &str| t.iter().find(|r| r.text == s).unwrap().clone();
        let (a, b, total) = (run("A"), run("B"), run("Total"));
        let value_x = run("1").x as u32 + 20;
        let span = |y0: f32, y1: f32| {
            pixels_in(&pm, red, value_x, (y0 - 4.0) as u32, (y1 - 4.0) as u32)
                .iter()
                .fold((u32::MAX, 0), |(lo, hi), (x, _)| (lo.min(*x), hi.max(*x)))
        };
        (span(a.y, b.y), span(b.y, total.y))
    };
    let ys = [10.0, 50.0, 20.0, 60.0, 30.0, 70.0, 40.0, 80.0];
    let letters = |l: &str| -> Vec<Value> {
        l.chars()
            .zip(ys)
            .map(|(c, y)| json!([c.to_string(), y]))
            .collect()
    };
    let (full, mid) = (letters("abcdefgh"), letters("cde"));
    let rows = json!([["A", 1.0, {"sparkline": full}], ["B", 2.0, {"sparkline": mid}]]);
    for chart in ["line", "column"] {
        let ((f0, f1), (m0, m1)) = spans(chart, rows.clone());
        assert!(f1 > f0 && m1 > m0, "{chart}: nothing drawn {f0}..{f1} {m0}..{m1}");
        let at = |k: f32| f0 as f32 + (f1 - f0) as f32 * k / 7.0;
        // Mid's c and e at Full's c and e (2/7 and 4/7 of the way), within a slot's fifth
        let slot = (f1 - f0) as f32 / 7.0;
        assert!(
            (m0 as f32 - at(2.0)).abs() < slot * 0.6 && (m1 as f32 - at(4.0)).abs() < slot * 0.6,
            "{chart}: Mid {m0}..{m1}, Full {f0}..{f1}"
        );
    }
    let day = |i: i64| format!("2025-{:02}-{:02}T00:00:00", 1 + i / 31, 1 + i % 31);
    let long: Vec<Value> = (0..59)
        .map(|i| json!([day(i), 10.0 + (i % 2) as f64 * 40.0]))
        .collect();
    let short: Vec<Value> = (20..29)
        .map(|i| json!([day(i), 10.0 + (i % 2) as f64 * 40.0]))
        .collect();
    let rows = json!([["A", 1.0, {"sparkline": long}], ["B", 2.0, {"sparkline": short}]]);
    let ((l0, l1), (s0, s1)) = spans("column", rows);
    let third = (l1 - l0) / 3;
    assert!(
        s0 > l0 + third && s1 < l1 - third,
        "Short's columns {s0}..{s1} not in the second third of {l0}..{l1}"
    );
}

/// The `markers` bits as Power BI Desktop 2.159.1231.0 writes and draws them
/// (docs/formats/sparklines.md): 1 every point, 2 highest, 4 lowest, 8 first, 16 last,
/// 32 negative, 128 isolated; without `markers` only isolated points are marked.
#[test]
fn sparkline_marker_bits_are_desktops() {
    // the distinct marker columns (blue pixels more than 3 px apart) in Bike's and Ball's rows
    let marks = |markers: Value| {
        let (pm, t) = render(sparkline_table_with("line", markers), theme());
        let run = |s: &str| t.iter().find(|r| r.text == s).unwrap();
        let (bike, car, ball) = (run("Bike"), run("Car"), run("Ball"));
        let value_x = run("425").x as u32 + 20;
        let groups = |y0: f32, y1: f32| {
            let mut xs: Vec<u32> = pixels_in(&pm, blue, value_x, (y0 - 4.0) as u32, (y1 - 4.0) as u32)
                .iter()
                .map(|(x, _)| *x)
                .collect();
            xs.sort_unstable();
            xs.dedup();
            xs.windows(2).filter(|w| w[1] > w[0] + 3).count() + usize::from(!xs.is_empty())
        };
        (groups(bike.y, car.y), groups(ball.y, ball.y + (car.y - bike.y)))
    };
    // every point: Bike's three points
    assert_eq!(marks(json!(1.0)).0, 3);
    // highest and lowest, then first and last: two each
    assert_eq!(marks(json!(6.0)).0, 2);
    assert_eq!(marks(json!(24.0)).0, 2);
    // first only
    assert_eq!(marks(json!(8.0)).0, 1);
    // none written: isolated points only (Ball's single point, none on Bike's line)
    assert_eq!(marks(Value::Null), (0, 1));
    // 0: no marker at all
    assert_eq!(marks(json!(0.0)), (0, 0));
}

/// Each point of a sparkline has its tooltip: the pointer over it shows its X and its value
/// under the axis names the engine gives (`x_name`, `y_name`), from left to right in the
/// points' order, and a click there still selects the row.
#[test]
fn a_sparkline_point_shows_its_x_and_value() {
    use crate::hits::{HitShape, hit_at};
    let mut v = sparkline_table("line");
    v["data"]["columns"][2]["x_name"] = json!("Month");
    v["data"]["columns"][2]["y_name"] = json!("Sum of Amount");
    v["data"]["totals"] = json!([null, 440.0, {"sparkline": [[1, 105.0], [2, 310.0]]}]);
    let img = page_hits(v);
    let tips: Vec<(&crate::hits::Hit, f32, f32)> = img
        .hits
        .iter()
        .filter(|h| h.tip.first().is_some_and(|(k, _)| k == "Month"))
        .filter_map(|h| match h.shape {
            HitShape::Rect { x, y, w, h: hh } => Some((h, x + w / 2.0, y + hh / 2.0)),
            _ => None,
        })
        .collect();
    // Bike's three points (and Ball's one, and the total's two): left to right
    assert_eq!(
        tips.len(),
        6,
        "{:?}",
        tips.iter().map(|t| &t.0.tip).collect::<Vec<_>>()
    );
    let bike: Vec<&crate::hits::Hit> = tips
        .iter()
        .filter(|(h, ..)| {
            h.tip
                .get(1)
                .is_some_and(|(_, v)| ["100", "300", "25"].contains(&v.as_str()))
        })
        .map(|t| t.0)
        .collect();
    assert_eq!(bike.len(), 3);
    let mut xs: Vec<(f32, String)> = tips
        .iter()
        .filter(|(h, ..)| bike.iter().any(|b| std::ptr::eq(*b, *h)))
        .map(|(h, cx, _)| (*cx, h.tip[1].1.clone()))
        .collect();
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let order: Vec<&str> = xs.iter().map(|x| x.1.as_str()).collect();
    assert_eq!(order, ["100", "300", "25"]);
    // the topmost hit under the middle point is its tooltip, labelled by the axis names
    let mid = tips
        .iter()
        .find(|(h, ..)| h.tip.get(1).is_some_and(|(_, v)| v == "300"))
        .map(|(_, x, y)| (*x, *y))
        .unwrap();
    let h = hit_at(&img.hits, mid.0, mid.1).unwrap();
    assert_eq!(
        h.tip,
        vec![
            ("Month".to_string(), "2".to_string()),
            ("Sum of Amount".to_string(), "300".to_string())
        ]
    );
    // a click there selects Bike's row, as a click beside the sparkline does
    let sel = h.action_for(false).unwrap();
    assert!(sel.to_string().contains("Bike"), "{sel}");
    // the total row's points have their tooltips too
    assert!(
        tips.iter()
            .any(|(h, ..)| h.tip.get(1).is_some_and(|(_, v)| v == "310"))
    );
}

/// A click on a table's value cell selects its row and names the value's data column (which
/// See records follows); a click on a grouping cell names none (docs/gaps.md G49).
#[test]
fn a_tables_value_cell_names_its_measure() {
    use crate::hits::hit_at;
    let v = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": [["Bike", 425.0, 3.0], ["Car", 10.0, 1.0]],
            "columns": [
                {"name": "Product", "role": "Values", "kind": "column", "data_type": "string"},
                {"name": "Total", "role": "Values", "kind": "measure", "data_type": "double"},
                {"name": "Count", "role": "Values", "kind": "aggregation", "data_type": "double"}]}});
    let img = page_hits(v);
    let at = |text: &str| {
        let r = img.texts.iter().find(|r| r.text == text).unwrap_or_else(|| {
            panic!(
                "{text}: {:?}",
                img.texts.iter().map(|r| &r.text).collect::<Vec<_>>()
            )
        });
        let a = hit_at(&img.hits, r.x + 1.0, r.y)
            .and_then(|h| h.action_for(false))
            .unwrap();
        assert_eq!(a["point"], json!([{"c": 0, "v": "Car"}]), "{a}");
        a["measure"].clone()
    };
    assert_eq!(at("Car"), Value::Null);
    assert_eq!(at("10"), json!(1));
    assert_eq!(at("1.00"), json!(2));
}

/// A table of names, a text measure and an amount; `table` is its `format.table`.
fn styled_table(table: Value, styles: Value) -> Value {
    json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}, "table": table, "column_styles": styles},
        "data": {"status": "ok", "rows": [["Alpha", "On track", 10.0], ["Beta", "Late", 20.0], ["Gamma", "On track", 30.0]],
            "totals": [null, null, 60.0],
            "columns": [
                {"name": "Name", "role": "Values", "kind": "column", "data_type": "string"},
                {"name": "Status", "role": "Values", "kind": "measure", "data_type": "double"},
                {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}]}})
}

fn run_of<'a>(t: &'a [crate::canvas::TextRun], s: &str) -> &'a crate::canvas::TextRun {
    t.iter()
        .find(|r| r.text == s)
        .unwrap_or_else(|| panic!("{s} missing"))
}

/// R2, R27: header, values and total colours and fills the report sets are drawn, in the
/// classic look too (no base theme).
#[test]
fn table_parts_take_the_reports_colours() {
    let table = json!({
        "header": {"color": "#FFFFFF", "background": "#203040", "bold": true},
        "values": {"color_primary": "#112233", "color_secondary": "#445566", "background_secondary": "#DDEEFF"},
        "total": {"color": "#AA0000", "background": "#FFEEDD"}
    });
    for theme in [Value::Null, theme()] {
        let (pm, t) = render(styled_table(table.clone(), json!([])), theme.clone());
        let h = run_of(&t, "Name");
        assert_eq!(h.color, Rgb(0xff, 0xff, 0xff), "{theme}");
        assert!(h.weight >= 700, "{theme}");
        assert_eq!(run_of(&t, "Alpha").color, Rgb(0x11, 0x22, 0x33));
        assert_eq!(run_of(&t, "Beta").color, Rgb(0x44, 0x55, 0x66));
        assert_eq!(run_of(&t, "Total").color, Rgb(0xaa, 0, 0));
        // the header's fill under its text, the second row's band, the total's fill
        let px = |r: &crate::canvas::TextRun| {
            let p = pm.pixel((r.x - 3.0).max(0.0) as u32, r.y as u32).unwrap();
            (p.red(), p.green(), p.blue())
        };
        assert_eq!(px(h), (0x20, 0x30, 0x40), "{theme}");
        assert_eq!(px(run_of(&t, "Beta")), (0xdd, 0xee, 0xff), "{theme}");
        assert_eq!(px(run_of(&t, "Total")), (0xff, 0xee, 0xdd), "{theme}");
    }
}

/// R16: `total.totals` off hides the table's total row.
#[test]
fn table_totals_switch_hides_the_total_row() {
    let t = texts(styled_table(json!({}), json!([])), theme());
    assert!(t.iter().any(|r| r.text == "Total"));
    let t = texts(styled_table(json!({"totals": false}), json!([])), theme());
    assert!(
        !t.iter().any(|r| r.text == "Total" || r.text == "60"),
        "{:?}",
        t.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
}

/// R19: a measure that returns text is left aligned like text; a column's own alignment wins.
#[test]
fn text_measures_align_left_and_column_alignment_applies() {
    let t = texts(styled_table(json!({}), json!([])), theme());
    let (head, a, b) = (run_of(&t, "Status"), run_of(&t, "On track"), run_of(&t, "Late"));
    assert!(
        (a.x - head.x).abs() < 1.0 && (b.x - head.x).abs() < 1.0,
        "{} {} {}",
        head.x,
        a.x,
        b.x
    );
    // the amount column set to the left: its values start where its header does
    let t = texts(
        styled_table(json!({}), json!([{"column": 2, "align": "left"}])),
        theme(),
    );
    let (head, v) = (run_of(&t, "Amount"), run_of(&t, "10"));
    assert!((v.x - head.x).abs() < 1.0, "{} {}", head.x, v.x);
    // centred: the value's middle is the header cell's middle (not its left edge)
    let t = texts(
        styled_table(json!({}), json!([{"column": 2, "align": "center"}])),
        theme(),
    );
    let (head, v) = (run_of(&t, "Amount"), run_of(&t, "10"));
    assert!(v.x > head.x + 1.0, "{} {}", head.x, v.x);
}

/// W2: with auto-size off, every column takes the default width.
#[test]
fn default_column_width_applies_when_auto_size_is_off() {
    let t = texts(
        styled_table(json!({"auto_width": false, "default_width": 150}), json!([])),
        Value::Null,
    );
    let (a, b, c) = (run_of(&t, "Name"), run_of(&t, "Status"), run_of(&t, "Amount"));
    assert!((b.x - a.x - 150.0).abs() < 1.0, "{} {}", a.x, b.x);
    assert!(c.x > 300.0, "{}", c.x);
}

/// Six measures as matrix values over rows: the six value columns are drawn.
fn wide_matrix(widths: Value) -> Value {
    let mut columns = vec![json!({"name": "Dept", "role": "Rows", "kind": "column", "data_type": "string"})];
    columns.extend((1..=6).map(
        |k| json!({"name": format!("M{k}"), "role": "Values", "kind": "measure", "data_type": "double"}),
    ));
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 1100, "height": 300, "title": "",
        "format": {"title": {"show": false}, "table": {"column_widths": widths}},
        "data": {"status": "ok", "columns": columns, "rows": [
            ["Ops", 1.0, 2.0, 3.0, 4.0, 5.0, 6.0], ["Sales", 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]]}})
}

/// R21: a matrix over rows draws every value field, not the first four.
#[test]
fn matrix_draws_more_than_four_values() {
    let t = texts(wide_matrix(json!([])), theme());
    for k in 1..=6 {
        assert!(t.iter().any(|r| r.text == format!("M{k}")), "M{k}");
    }
}

/// R3: a matrix keeps the widths set on its row header and value fields.
#[test]
fn matrix_keeps_its_column_widths() {
    let t = texts(
        wide_matrix(json!([{"column": 0, "width": 200}, {"column": 1, "width": 150}])),
        Value::Null,
    );
    let (d, m1, m2) = (run_of(&t, "Dept"), run_of(&t, "M1"), run_of(&t, "M2"));
    // headers start a padding into their columns: M1's at 200, M2's at 350
    assert!(m1.x > 200.0 && m1.x < 215.0, "{} {}", d.x, m1.x);
    assert!(m2.x > 350.0 && m2.x < 365.0, "{}", m2.x);
}

/// R27: neighbouring cells filled by conditional formatting meet without a pale seam.
#[test]
fn neighbouring_cell_fills_leave_no_seam() {
    let mut v = styled_table(
        json!({}),
        json!([{"column": 0, "bg": "#204060"}, {"column": 1, "bg": "#204060"}, {"column": 2, "bg": "#204060"}]),
    );
    v["width"] = json!(533);
    let (pm, t) = render(v, theme());
    let a = run_of(&t, "Alpha");
    // a pixel row inside the first body row, under its text: the fill all along
    let y = (a.y + a.h + 1.0) as u32;
    let off: Vec<(u32, u8)> = (8..520)
        .filter_map(|x| pm.pixel(x, y).map(|p| (x, p.red())))
        .filter(|(_, r)| r.abs_diff(0x20) > 2)
        .collect();
    assert!(off.is_empty(), "{off:?}");
}

/// R22: legend series of a stacked chart and a matrix's column groups follow the column's
/// model sort-by keys, not the alphabet.
#[test]
fn series_and_column_groups_follow_the_sort_by_column() {
    let keys = json!([["Zulu", 1], ["Alpha", 2], ["Mike", 3]]);
    let mut rows = Vec::new();
    for c in ["A", "B"] {
        for l in ["Alpha", "Mike", "Zulu"] {
            rows.push(json!([c, l, 5.0]));
        }
    }
    let order = |t: &[crate::canvas::TextRun]| {
        let x = |s: &str| {
            t.iter()
                .filter(|r| r.text == s)
                .map(|r| r.x)
                .fold(f32::MAX, f32::min)
        };
        (x("Zulu"), x("Alpha"), x("Mike"))
    };
    let chart = json!({"name": "c", "type": "stackedColumnChart", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}, "legend": {"show": true, "position": "top"}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "Cat", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "Key", "role": "Series", "kind": "column", "data_type": "string", "sort_keys": keys},
            {"name": "Amount", "role": "Y", "kind": "measure", "data_type": "double"}]}});
    let (z, a, m) = order(&texts(chart, theme()));
    assert!(z < a && a < m, "{z} {a} {m}");
    let matrix = json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 900, "height": 300, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "Cat", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Key", "role": "Columns", "kind": "column", "data_type": "string", "sort_keys": keys},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}]}});
    let (z, a, m) = order(&texts(matrix, theme()));
    assert!(z < a && a < m, "{z} {a} {m}");
}

/// A snapshot of one visual over a model whose `Items` measures `Svg`, `B64` and `Png` and
/// column `Pic` have the Image URL data category.
fn render_images(visual: Value) -> (tiny_skia::Pixmap, Vec<crate::canvas::TextRun>) {
    let image = |n: &str| json!({"name": n, "data_category": "ImageUrl"});
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": [{"name": "Items",
            "columns": [{"name": "Name", "data_type": "string"},
                        {"name": "Pic", "data_type": "string", "data_category": "ImageUrl"}],
            "measures": [image("Svg"), image("B64"), image("Png"), {"name": "Amount", "format_string": "#,0"}]}]},
        "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [visual]}]}
    });
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let p = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    (tiny_skia::Pixmap::decode_png(&p.png).unwrap(), p.texts)
}

/// A 24 px square of `fill` as a utf8 SVG `data:` URL (`#` written `%23`, as Desktop needs).
fn svg_url(fill: &str) -> String {
    format!(
        "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'><rect width='24' height='24' fill='{}'/></svg>",
        fill.replace('#', "%23")
    )
}

fn b64(bytes: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A 16 px square of pure blue as a base64 PNG `data:` URL.
fn png_url() -> String {
    let mut pm = tiny_skia::Pixmap::new(16, 16).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));
    format!("data:image/png;base64,{}", b64(&pm.encode_png().unwrap()))
}

/// The pixels of `pm` close to pure `c` (r, g, b).
fn pixels_of(pm: &tiny_skia::Pixmap, c: (u8, u8, u8)) -> Vec<(u32, u32)> {
    let near = |a: u8, b: u8| (i32::from(a) - i32::from(b)).abs() < 40;
    (0..pm.height())
        .flat_map(|y| (0..pm.width()).map(move |x| (x, y)))
        .filter(|(x, y)| {
            pm.pixel(*x, *y)
                .is_some_and(|p| near(p.red(), c.0) && near(p.green(), c.1) && near(p.blue(), c.2))
        })
        .collect()
}

fn item_field(kind: &str, name: &str) -> Value {
    json!({"kind": kind, "table": "Items", "name": name, "role": "Values"})
}

/// Desktop 2.160.1151.0 (docs/formats/value-styles.md, "What Desktop draws"): an Image URL
/// measure or column in a table draws its image, not its URL, in a row grown for it; a utf8 SVG
/// and a base64 PNG are drawn, a base64 SVG is left blank.
#[test]
fn image_url_cells_draw_their_images() {
    let green = svg_url("#00FF00");
    let b64_svg = format!(
        "data:image/svg+xml;base64,{}",
        b64(green
            .trim_start_matches("data:image/svg+xml;utf8,")
            .replace("%23", "#")
            .as_bytes())
    );
    let fields = json!([
        item_field("column", "Name"),
        item_field("measure", "Svg"),
        item_field("measure", "B64"),
        item_field("measure", "Png"),
        item_field("column", "Pic")
    ]);
    let row = |n: &str| json!([n, svg_url("#FF0000"), b64_svg, png_url(), svg_url("#FF0000")]);
    let table = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 400,
        "title": "", "format": {"title": {"show": false}}, "fields": fields,
        "data": {"status": "ok", "rows": [row("Alpha"), row("Bravo")], "columns": [
            {"name": "Name", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Svg", "role": "Values", "kind": "measure", "data_type": "string"},
            {"name": "B64", "role": "Values", "kind": "measure", "data_type": "string"},
            {"name": "Png", "role": "Values", "kind": "measure", "data_type": "string"},
            {"name": "Pic", "role": "Values", "kind": "column", "data_type": "string"}]}});
    let (pm, t) = render_images(table);
    assert!(
        !t.iter().any(|r| r.text.starts_with("data:")),
        "a URL drawn as text"
    );
    // two rows of two red squares (24 × 24) and one blue square (16 × 16), whole
    let red = pixels_of(&pm, (255, 0, 0)).len();
    assert!(red > 4 * 24 * 20, "red pixels: {red}");
    let blue = pixels_of(&pm, (0, 0, 255)).len();
    assert!(blue > 2 * 16 * 14, "blue pixels: {blue}");
    assert!(pixels_of(&pm, (0, 255, 0)).is_empty(), "a base64 SVG was drawn");
    // the rows grow to hold the images
    let y = |n: &str| t.iter().find(|r| r.text == n).map(|r| r.y).unwrap_or_default();
    assert!(y("Bravo") - y("Alpha") > 24.0, "{} {}", y("Alpha"), y("Bravo"));
    // the text stays at the row's top, beside the images
    let top = pixels_of(&pm, (255, 0, 0))
        .iter()
        .map(|p| p.1)
        .min()
        .unwrap_or_default();
    assert!(y("Alpha") < top as f32 + 24.0, "{} {top}", y("Alpha"));

    // a matrix's Image URL value draws its image too
    let matrix = json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 600, "height": 400,
        "title": "", "format": {"title": {"show": false}},
        "fields": [{"kind": "column", "table": "Items", "name": "Name", "role": "Rows"},
                   {"kind": "measure", "table": "Items", "name": "Png", "role": "Values"}],
        "data": {"status": "ok", "rows": [["Alpha", png_url()]], "columns": [
            {"name": "Name", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Png", "role": "Values", "kind": "measure", "data_type": "string"}]}});
    let (pm, t) = render_images(matrix);
    assert!(
        !t.iter().any(|r| r.text.starts_with("data:")),
        "a URL drawn as text"
    );
    assert!(pixels_of(&pm, (0, 0, 255)).len() > 16 * 14, "the matrix's image");
}

/// Desktop 2.160.1151.0: Icons › Field value draws the field's image before a text cell's
/// text; a number column and a matrix value get nothing.
#[test]
fn a_field_value_icon_is_drawn_before_a_text_cell() {
    let icon = json!({"url": svg_url("#FF0000"), "position": "before", "align": "middle"});
    let table = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 200,
        "title": "", "format": {"title": {"show": false}},
        "fields": [item_field("column", "Name"), item_field("measure", "Amount")],
        "data": {"status": "ok", "rows": [["Alpha", 1.0], ["Bravo", 2.0]], "columns": [
            {"name": "Name", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}],
            "cell_styles": [{"r": 0, "c": 0, "icon": icon}, {"r": 1, "c": 1, "icon": icon}]}});
    let (pm, t) = render_images(table);
    let alpha = t.iter().find(|r| r.text == "Alpha").unwrap();
    let red = pixels_of(&pm, (255, 0, 0));
    assert!(red.len() > 40, "no icon: {}", red.len());
    assert!(
        red.iter()
            .all(|(x, y)| (*x as f32) < alpha.x && (*y as f32) < alpha.y + 20.0),
        "the icon is before Alpha only: {red:?}"
    );

    let matrix = json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 400, "height": 200,
        "title": "", "format": {"title": {"show": false}},
        "fields": [{"kind": "column", "table": "Items", "name": "Name", "role": "Rows"},
                   {"kind": "measure", "table": "Items", "name": "Amount", "role": "Values"}],
        "data": {"status": "ok", "rows": [["Alpha", 1.0]], "columns": [
            {"name": "Name", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double"}],
            "cell_styles": [{"r": 0, "c": 1, "icon": icon}]}});
    let (pm, _) = render_images(matrix);
    assert!(
        pixels_of(&pm, (255, 0, 0)).is_empty(),
        "a matrix value took the icon"
    );
}

/// A table in the Fluent 2 base theme takes the geometry Power BI Desktop 2.160.1233.0 drew
/// (tests/desktop/fluent2_parts.json): the action band and its Filter button over the grid,
/// a regular-weight header with a rule under it, 27 px rows without rules, a bold total one pixel
/// taller under a rule.
#[test]
fn a_fluent2_table_takes_desktops_rows_header_and_total() {
    let rec: Value = serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
    let t = &rec["table"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let rows: Vec<Value> = ["East", "North", "South"]
        .iter()
        .map(|r| json!([r, 10.0]))
        .collect();
    let v = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 240, "title": "",
        "format": {"title": {"show": false}, "table": {"font_size": 10.5, "header": {"bold": false}}},
        "data": {"status": "ok", "rows": rows, "totals": [null, 30.0], "columns": [
            {"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Sum", "role": "Values", "kind": "measure", "data_type": "double"}]}});
    let mut theme = theme();
    theme["fluent2"] = json!(true);
    let (pm, runs) = render(v, theme);
    let at = |s: &str| {
        runs.iter()
            .find(|r| r.text == s)
            .unwrap_or_else(|| panic!("{s}: {runs:?}"))
    };
    let (head, first, second, last, total) =
        (at("Region"), at("East"), at("North"), at("South"), at("Total"));
    // the band's Filter button above the grid, at the visual's right
    let filter = at("Filter (0)");
    assert!(filter.y < head.y && filter.x > 200.0, "{filter:?} {head:?}");
    assert!(head.y > num(&t["action_band"]["height"]), "{head:?}");
    // rows at Desktop's pitch, the total one pixel lower, header regular and total bold
    let row = num(&t["row"]["height"]);
    assert!((second.y - first.y - row).abs() < 0.6, "{first:?} {second:?}");
    let total_gap = num(&t["total"]["height"]);
    assert!((total.y - last.y - total_gap).abs() < 0.6, "{last:?} {total:?}");
    assert_eq!(
        u32::from(head.weight),
        t["header"]["weight"].as_u64().unwrap() as u32
    );
    assert_eq!(
        u32::from(total.weight),
        t["total"]["weight"].as_u64().unwrap() as u32
    );
    // a dark rule between the header and the first row, none between two rows
    let x = (head.x + 2.0) as u32;
    let dark = |y0: f32, y1: f32| {
        ((y0 as u32)..(y1 as u32)).any(|y| pm.pixel(x, y).is_some_and(|p| p.red() < 90 && p.alpha() > 200))
    };
    assert!(dark(head.y + head.h, first.y), "no rule under the header");
    assert!(!dark(first.y + first.h, second.y), "a rule between rows");
}

/// The action band of a Fluent 2 table and matrix as Power BI Desktop 2.161.732.0 drew it
/// (tests/desktop/fluent2_parts.json, `action_buttons`): Filter counts the visual's own filters
/// that hold a condition, Sort (tables only, left of Filter) the fields it is sorted by; a matrix
/// has the band too; a title shares the band's line and the grid stays where it was.
#[test]
fn a_fluent2_band_counts_the_visuals_filters_and_sorts() {
    use crate::canvas::TextRun;
    let rec: Value = serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
    let ab = &rec["action_buttons"];
    let mut theme = theme();
    theme["fluent2"] = json!(true);
    let columns = json!([
        {"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
        {"name": "Sum", "role": "Values", "kind": "measure", "data_type": "double"}]);
    // the padding the Fluent 2 base theme gives every visual (crates/engine/src/theme_fluent2.rs)
    let padding = json!({"top": 14, "bottom": 16, "left": 16, "right": 16});
    let visual = |ty: &str, title: Value, filters: Value, sort: Value| {
        json!({"name": "t", "type": ty, "x": 0, "y": 0, "width": 400, "height": 240, "title": "",
            "format": {"title": title, "padding": padding,
                "table": {"font_size": 10.5, "header": {"bold": false}}},
            "filters": filters, "sort": sort,
            "data": {"status": "ok", "rows": [["East", 10.0], ["North", 20.0]], "columns": columns}})
    };
    let card = |ty: &str| json!({"field": "Reg[Region]", "type": ty});
    let filters = json!([card("basic"), card("advanced"), card("none")]);
    let sort = json!([{"field": "Reg[Region]", "descending": false}]);
    let shown = |case: &str| -> u64 {
        let list = ab["filter_count"].as_array().unwrap().iter();
        let e = list
            .chain(ab["sort_count"].as_array().unwrap())
            .find(|e| e["case"] == case)
            .unwrap();
        e["shown"].as_u64().unwrap()
    };
    let (_, runs) = render(
        visual("tableEx", json!({"show": false}), filters.clone(), sort.clone()),
        theme.clone(),
    );
    let at = |runs: &[TextRun], s: &str| -> TextRun {
        runs.iter()
            .find(|r| r.text == s)
            .cloned()
            .unwrap_or_else(|| panic!("{s}: {runs:?}"))
    };
    let filter = at(
        &runs,
        &format!("Filter ({})", shown("visual-level filters on two fields")),
    );
    let sorted = at(
        &runs,
        &format!("Sort ({})", shown("after sorting by one column header")),
    );
    assert!(
        sorted.x + sorted.w < filter.x && (sorted.y - filter.y).abs() < 0.5,
        "{sorted:?} {filter:?}"
    );
    assert_eq!(ab["table"], json!(["filter", "sort"]));
    let head = at(&runs, "Region");

    // a matrix: the band with the Filter button alone
    let mut mv = visual("pivotTable", json!({"show": false}), json!([]), json!([]));
    mv["data"]["columns"][0]["role"] = json!("Rows");
    let (_, mruns) = render(mv, theme.clone());
    assert_eq!(ab["matrix"], json!(["filter"]));
    at(&mruns, &format!("Filter ({})", shown("no filter")));
    assert!(!mruns.iter().any(|r| r.text.starts_with("Sort")), "{mruns:?}");
    assert!(
        at(&mruns, "Region").y > filter.y + 20.0,
        "the matrix grid under the band"
    );

    // a title on the band's line, the grid in its place
    let mut titled = visual("tableEx", json!({"show": true}), json!([]), json!([]));
    titled["title"] = json!("Titled table");
    let (_, truns) = render(titled, theme);
    let (title, button) = (
        at(&truns, "Titled table"),
        at(&truns, &format!("Filter ({})", shown("no filter"))),
    );
    let centre = |r: &TextRun| r.y + r.h / 2.0;
    let want = ab["title_centre_px"].as_f64().unwrap() as f32;
    assert!((centre(&title) - want).abs() < 2.0, "{title:?}");
    assert!(
        (centre(&title) - centre(&button)).abs() < 2.0,
        "{title:?} {button:?}"
    );
    assert!(title.x + title.w < button.x, "{title:?} {button:?}");
    assert!(
        (at(&truns, "Region").y - head.y).abs() < 0.5,
        "the grid moved under a title"
    );
}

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
fn a_scrolled_table_draws_its_rows_from_the_readers_row() {
    // #35: the reader's first row (`RenderOptions::scroll`) is the first row drawn, the row's
    // click region names that row, the thumb moves down, and a row past the end shows the last
    // rows
    let draw = |first: Option<usize>| {
        let s = json!({
            "version": 1,
            "model": {"culture": "en-US", "tables": []},
            "report": {"pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                       "visuals": [items(500, 300, 1)]}]}
        });
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
            scroll: first
                .map(|f| HashMap::from([("t".to_string(), f)]))
                .unwrap_or_default(),
            ..RenderOptions::default()
        };
        let p = render_page(
            &s,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap();
        let pm = tiny_skia::Pixmap::decode_png(&p.png).unwrap();
        let named: Vec<String> = p
            .hits
            .iter()
            .filter_map(|h| match &h.action {
                crate::hits::HitAction::Send { action, .. } if action["action"] == "select" => {
                    action["point"][0]["v"].as_str().map(str::to_string)
                }
                _ => None,
            })
            .collect();
        // the scroll bar's region covers its strip only: the header reaches the visual's own
        let header = crate::hits::hit_at(&p.hits, 20.0, 5.0).is_some_and(
            |h| matches!(&h.action, crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view"),
        );
        assert!(!header);
        let text: Vec<String> = p.texts.into_iter().map(|r| r.text).collect();
        (thumb_rows(&pm, 191).first().copied().unwrap_or(0), text, named)
    };
    let (top, text, named) = draw(None);
    assert!(text.contains(&"Item 0001".into()) && !text.contains(&"Item 0101".into()));
    assert_eq!(named.first().map(String::as_str), Some("Item 0001"));
    let (lower, text, named) = draw(Some(100));
    assert!(text.contains(&"Item 0101".into()), "{text:?}");
    assert!(!text.contains(&"Item 0100".into()), "{text:?}");
    assert_eq!(named.first().map(String::as_str), Some("Item 0101"));
    assert!(lower > top, "thumb at {lower}, was {top}");
    let (end, text, _) = draw(Some(10_000));
    assert!(text.contains(&"Item 0500".into()), "{text:?}");
    assert!(end > lower);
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

#[test]
fn a_wide_table_scrolled_sideways_draws_its_columns_from_the_readers_column() {
    // #35: 11 columns in a 400 px table: the reader's first column (`RenderOptions::scroll`
    // under `hits::across_key`) is the first one drawn, at the grid's left, the horizontal thumb
    // moves along, and a column past the end shows the last columns
    let draw = |first: Option<usize>| {
        let s = json!({
            "version": 1,
            "model": {"culture": "en-US", "tables": []},
            "report": {"pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                       "visuals": [items(10, 300, 10)]}]}
        });
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
            scroll: first
                .map(|f| HashMap::from([(crate::hits::across_key("t"), f)]))
                .unwrap_or_default(),
            ..RenderOptions::default()
        };
        let p = render_page(
            &s,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap();
        let view = p
            .hits
            .iter()
            .find_map(|h| match &h.action {
                crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == true => {
                    Some(m.clone())
                }
                _ => None,
            })
            .unwrap_or(Value::Null);
        (view, p.texts)
    };
    let (view, t) = draw(None);
    assert_eq!(view["first"], 0, "{view}");
    assert_eq!(view["unit"], "columns");
    assert!(t.iter().any(|r| r.text == "Name"));
    let (moved, t) = draw(Some(3));
    assert_eq!(moved["first"], 3, "{moved}");
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(
        !text.contains(&"Name") && !text.contains(&"Value measure 01"),
        "{text:?}"
    );
    let third = t.iter().find(|r| r.text == "Value measure 02");
    assert!(third.is_some_and(|r| r.x < 40.0), "{text:?}");
    assert!(moved["thumb_at"].as_f64() > view["thumb_at"].as_f64(), "{moved}");
    let (end, t) = draw(Some(100));
    assert!(end["first"].as_u64() > moved["first"].as_u64(), "{end}");
    assert!(t.iter().any(|r| r.text == "Value measure 09"));
}

#[test]
fn a_matrix_scrolled_sideways_keeps_its_row_headers_and_column_headers() {
    // #35: 14 column groups in a 400 × 200 px matrix scrolled 3 columns sideways and 4 rows down:
    // the row headers stay at the grid's left, the first column shown starts right of them, the
    // column headers stay on top, and the scroll range counts the columns that scroll
    let mut v = matrix();
    v["width"] = json!(400);
    v["height"] = json!(200);
    let draw = |scroll: HashMap<String, usize>| {
        let s = json!({
            "version": 1,
            "model": {"culture": "en-US", "tables": []},
            "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                       "visuals": [v.clone()]}]}
        });
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
            scroll,
            ..RenderOptions::default()
        };
        let p = render_page(
            &s,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap();
        let across = p
            .hits
            .iter()
            .find_map(|h| match &h.action {
                crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == true => {
                    Some(m.clone())
                }
                _ => None,
            })
            .unwrap_or(Value::Null);
        (across, p.texts)
    };
    let (view, t) = draw(HashMap::new());
    assert_eq!(view["first"], 0, "{view}");
    let at = |t: &[crate::canvas::TextRun], s: &str| t.iter().find(|r| r.text == s).map(|r| (r.x, r.y));
    let (head_x, _) = at(&t, "M01").unwrap_or_default();
    let (_, family_y) = at(&t, "F01").unwrap_or_default();
    let scroll = HashMap::from([(crate::hits::across_key("m"), 3), ("m".to_string(), 4)]);
    let (moved, t) = draw(scroll);
    assert_eq!(moved["first"], 3, "{moved}");
    assert_eq!(moved["count"], view["count"], "{moved}");
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    // the rows scrolled down: M05 is the first row, still at the row headers' place
    assert!(!text.contains(&"M01"), "{text:?}");
    let m05 = at(&t, "M05");
    assert!(
        m05.is_some_and(|(x, _)| (x - head_x).abs() < 0.5),
        "{m05:?} {text:?}"
    );
    // the column groups scrolled out are gone; the next one starts right of the row headers and
    // keeps the header's place on top
    assert!(!text.contains(&"F02"), "{text:?}");
    let f03 = at(&t, "F03");
    let month = at(&t, "Month");
    assert!(
        f03.zip(month)
            .is_some_and(|((x, y), (mx, _))| x > mx + 20.0 && (y - family_y).abs() < 0.5),
        "{f03:?} {month:?} {text:?}"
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

/// A level that the engine did not compute: the sum of the rows where they add up to it, and that it was not computed
/// where the column says that they do not.
#[test]
fn a_total_that_was_not_computed_says_so_in_its_place() {
    let not = |t: &[crate::canvas::TextRun]| t.iter().filter(|r| r.text == "Not computed").count();
    let mut v = region_matrix(json!({}));
    v["data"]["subtotals"]
        .as_array_mut()
        .unwrap()
        .retain(|l| l["rows"] == 1);
    v["data"]["columns"][4]["total_missing"] = json!([[0, 0], [0, 1]]);
    let (_, t) = render(v.clone(), Value::Null);
    // the rate of each channel and of all; the amounts add up
    assert_eq!(not(&t), 3, "{t:?}");
    for s in ["1,200", "600", "44.0%"] {
        assert!(t.iter().any(|r| r.text == s), "{s}: {t:?}");
    }
    // none computed
    v["data"]["subtotals"] = json!([]);
    let every = json!([[0, 0], [0, 1], [1, 0], [1, 1]]);
    v["data"]["columns"][3]["total_missing"] = every.clone();
    v["data"]["columns"][4]["total_missing"] = every;
    let (_, t) = render(v, Value::Null);
    assert_eq!(not(&t), 18, "{t:?}");
    assert!(
        !t.iter().any(|r| r.text.contains('%') || r.text.contains("00")),
        "{t:?}"
    );
    // a table, whose one value has no total
    let table = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 200, "title": "",
        "data": {"status": "ok", "rows": [["a", 7.5], ["b", 3.25], ["c", 9]], "columns": [
            {"name": "K", "role": "Values", "kind": "column", "data_type": "string"},
            {"name": "Average", "role": "Values", "kind": "measure", "data_type": "double", "total_missing": [[0, 0]]}]}});
    let (_, t) = render(table, Value::Null);
    assert_eq!(not(&t), 1, "{t:?}");
    assert!(
        t.iter().any(|r| r.text == "Total") && !t.iter().any(|r| r.text == "19.75"),
        "{t:?}"
    );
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

/// Every cell of a table and of a matrix records its row, its column, its header and the text it
/// shows, a table's grouping cells and a matrix's row and column headers too: Copy value and the
/// app's cell selection read them (G190).
#[test]
fn table_and_matrix_cells_record_their_place_and_text() {
    use crate::hits::hit_at;
    let v = json!({"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
        "format": {"title": {"show": false}},
        "data": {"status": "ok", "rows": [["Bike", 425.0], ["Car", 10.0]],
            "columns": [
                {"name": "Product", "role": "Values", "kind": "column", "data_type": "string"},
                {"name": "Total", "role": "Values", "kind": "measure", "data_type": "double"}]}});
    let cell = |img: &crate::PageImage, text: &str| {
        let r = img.texts.iter().find(|r| r.text == text).unwrap_or_else(|| {
            panic!(
                "{text}: {:?}",
                img.texts.iter().map(|r| &r.text).collect::<Vec<_>>()
            )
        });
        hit_at(&img.hits, r.x + 1.0, r.y)
            .and_then(|h| h.cell.clone())
            .unwrap_or_else(|| panic!("{text} has no cell"))
    };
    let img = page_hits(v);
    // a grouping cell: its row's select action, and its own place and text
    let car = cell(&img, "Car");
    assert_eq!((car.row, car.col, car.text.as_str()), (Some(1), 0, "Car"));
    assert_eq!((car.head.as_str(), car.rows), ("Product", 2));
    let bike = cell(&img, "Bike");
    assert!(bike.row < car.row && bike.col == car.col);
    let ten = cell(&img, "10");
    assert_eq!((ten.row, ten.col, ten.head.as_str()), (Some(1), 1, "Total"));
    // a matrix: a row header, a value cell and a column header
    let m = page_hits(plus_minus_matrix(false));
    let east = cell(&m, "East");
    assert_eq!((east.row, east.col, east.text.as_str()), (Some(0), 0, "East"));
    let head = cell(&m, "Amount");
    assert_eq!((head.row, head.text.as_str()), (None, "Amount"));
    assert!(head.col > 0);
    let value = cell(&m, "15");
    assert_eq!((value.row, value.col), (Some(0), head.col));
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

/// A matrix's figures stand where the value's column formatting puts them, in each of its columns.
#[test]
fn matrix_values_follow_their_alignment() {
    let at = |align: Value| {
        let mut m = matrix();
        m["format"]["column_styles"] = json!([{"column": 2, "align": align}]);
        m["format"]["table"]["column_widths"] = json!([{"column": 2, "width": 80}]);
        let t = texts(m, theme());
        let head = run_of(&t, "F03").x;
        // the figure of the first row in that column
        let cell = t.iter().filter(|r| r.text == "1" && r.x > head - 40.0);
        cell.map(|r| r.x).fold(f32::MAX, f32::min)
    };
    let (left, center, right) = (at(json!("Left")), at(json!("Center")), at(json!("Right")));
    assert!(
        left + 10.0 < center && center + 10.0 < right,
        "{left} {center} {right}"
    );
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

    // each button has its area: a click on its words opens the sort menu, or the Filters pane, of this visual (G146)
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme, "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200,
                   "height": 600, "visuals": [visual("tableEx", json!({"show": false}), json!([]), json!([]))]}]}
    });
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        ..RenderOptions::default()
    };
    let bytes = HashMap::<String, Vec<u8>>::new();
    let p = render_page(&s, 0, &bytes, &FontBook::bundled_only(), &o).unwrap();
    for (run, kind) in [(&filter, "filters"), (&sorted, "sort")] {
        let (x, y) = (run.x + run.w / 2.0, run.y + run.h / 2.0);
        let hit = crate::hits::hit_at(&p.hits, x, y).expect("an area");
        match &hit.action {
            crate::hits::HitAction::Popup(p) => {
                assert_eq!((&p["kind"], &p["visual"]), (&json!(kind), &json!("t")));
            }
            other => panic!("{kind}: {other:?}"),
        }
    }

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

/// A matrix of 200 items (rows) × `groups` column groups × 3 values, 460 px high and 1,200 wide:
/// item `r` has a value in every group `g` where `(g + r) % 40 == 0` (25 groups each with 1,000
/// groups, the 5,000 rows a dataset reads), its values `g`, `2g` and `r`.
fn wide_groups(groups: usize) -> Value {
    groups_where(groups, |g, r| (g + r) % 40 == 0)
}

/// [`wide_groups`] with item `r` in the groups `g` where `has(g, r)`.
fn groups_where(groups: usize, has: impl Fn(usize, usize) -> bool) -> Value {
    let mut rows = Vec::new();
    for r in 0..200usize {
        for g in (0..groups).filter(|g| has(*g, r)) {
            rows.push(json!([
                format!("Item {r:03}"),
                format!("G{g:04}"),
                g as f64,
                2.0 * g as f64,
                r as f64
            ]));
        }
    }
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 1200, "height": 460, "title": "",
        "format": {"title": {"show": false}, "table": {"row_padding": 3}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "Item", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Group", "role": "Columns", "kind": "column", "data_type": "string"},
            {"name": "A", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"},
            {"name": "B", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"},
            {"name": "C", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"}]}})
}

/// Renders `v` scrolled `scroll` (the visual is `m`): its sideways `scroll_view` region and its
/// texts.
fn scrolled_matrix(v: &Value, scroll: HashMap<String, usize>) -> (Value, Vec<crate::canvas::TextRun>) {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [v.clone()]}]}
    });
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        scroll,
        ..RenderOptions::default()
    };
    let p = render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let across = p
        .hits
        .iter()
        .find_map(|h| match &h.action {
            crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == true => {
                Some(m.clone())
            }
            _ => None,
        })
        .unwrap_or(Value::Null);
    (across, p.texts)
}

fn across(first: usize) -> HashMap<String, usize> {
    HashMap::from([(crate::hits::across_key("m"), first)])
}

#[test]
fn a_matrix_scrolls_to_its_last_column_group_past_the_first_60() {
    // #35: 1,000 column groups × 3 values: the scroll range counts every column, and scrolled to
    // the end the matrix draws its last group and the grand total column
    let v = wide_groups(1000);
    let (view, t) = scrolled_matrix(&v, HashMap::new());
    assert!(view["count"].as_u64().is_some_and(|n| n > 3000), "{view}");
    assert!(t.iter().any(|r| r.text == "G0000"));
    let (end, t) = scrolled_matrix(&v, across(1_000_000));
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains(&"G0999") && !text.contains(&"G0000"), "{text:?}");
    assert!(text.contains(&"Total"), "{text:?}");
    // the last first column: the columns from it end the grid
    assert!(
        end["first"]
            .as_u64()
            .zip(end["count"].as_u64())
            .zip(end["shown"].as_u64())
            .is_some_and(|((f, c), s)| f + s == c),
        "{end}"
    );
    // the row headers stay at the grid's left
    assert!(t.iter().any(|r| r.text == "Item 000" && r.x < 20.0), "{text:?}");
}

#[test]
fn a_wide_matrixs_totals_are_right_in_every_window() {
    // #35: the grand total column (sums of each item's values), the total row's cells under a
    // group scrolled into the middle of the range, and the item's cells there
    let v = wide_groups(1000);
    // in the middle: group 500 is held by items 20, 60, 100, 140 and 180; its total row cells
    // for A and B are 5 × 500 and 5 × 1,000
    let (_, t) = scrolled_matrix(&v, across(1500));
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains(&"G0500"), "{text:?}");
    assert!(text.contains(&"Total"), "{text:?}");
    assert!(text.contains(&"5,000") && text.contains(&"2,500"), "{text:?}");
    // item 012's cells in group 508: 508 and 1,016
    assert!(text.contains(&"508") && text.contains(&"1,016"), "{text:?}");
    // at the end: the grand total column; item 000's C is 0 in each of its 25 groups, its A
    // the sum of 0, 40, …, 960 (12,000) and its B twice that
    let (_, t) = scrolled_matrix(&v, across(1_000_000));
    let text: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(text.contains(&"12,000") && text.contains(&"24,000"), "{text:?}");
}

#[test]
fn a_wide_matrixs_thumb_follows_the_whole_column_range() {
    // #35: the sideways thumb's length is the share of every column the view shows, and its
    // place follows the reader's column along the whole range
    let (few, _) = scrolled_matrix(&wide_groups(100), HashMap::new());
    let (many, _) = scrolled_matrix(&wide_groups(1000), HashMap::new());
    let len = |v: &Value| v["thumb_len"].as_f64().unwrap_or(0.0);
    let at = |v: &Value| v["thumb_at"].as_f64().unwrap_or(-1.0);
    assert!(len(&many) < len(&few) / 5.0, "{few} {many}");
    let (mid, _) = scrolled_matrix(&wide_groups(1000), across(1500));
    let (end, _) = scrolled_matrix(&wide_groups(1000), across(1_000_000));
    // the reader halfway: the thumb halfway along its track (the visual's width less 4 px), the
    // end: the track's end
    let track = many["area_w"].as_f64().unwrap_or(0.0) - 4.0;
    let free = track - len(&many);
    assert!((at(&mid) - 1.5 - free / 2.0).abs() < free * 0.05, "{mid}");
    assert!((at(&end) - 1.5 - free).abs() < 1.0, "{end}");
    assert!((len(&mid) - len(&many)).abs() < 0.5 && (len(&end) - len(&many)).abs() < 0.5);
}

#[test]
fn a_wide_matrix_renders_no_slower_than_its_first_60_groups() {
    // #35: the column window: 1,000 column groups × 3 values × 200 items render no slower than
    // the 60 groups the renderer drew whole before, from as many rows (5,000; BIcraft's own
    // timings: the least of 5 runs, the relation only, with room for a loaded machine)
    let time = |v: &Value| {
        (0..5)
            .map(|_| {
                let t = std::time::Instant::now();
                let _ = scrolled_matrix(v, across(90));
                t.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    let (wide, capped) = (wide_groups(1000), groups_where(60, |g, r| (g + r) % 12 < 5));
    let (w, c) = (time(&wide), time(&capped));
    eprintln!("1,000 groups: {w:?}, 60 groups: {c:?}");
    assert!(w <= c.mul_f64(1.5), "1,000 groups: {w:?}, 60 groups: {c:?}");
}

/// A table `t` of rows `from` to `to` (1-based, "Item 0001" …) of a result of `n` rows, 300 px
/// high, in the classic look, with the whole result's total; `offset` in its data when it is a
/// window read past the snapshot's (`visual.rows`, #35).
fn rows_of(n: usize, from: usize, to: usize, offset: Option<usize>) -> Value {
    let mut v = items(to, 300, 1);
    let rows: Vec<Value> = v["data"]["rows"]
        .as_array()
        .map(|r| r.iter().skip(from.saturating_sub(1)).cloned().collect())
        .unwrap_or_default();
    v["data"]["rows"] = Value::Array(rows);
    v["data"]["total_rows"] = json!(n);
    v["data"]["truncated"] = json!(to < n);
    v["data"]["totals"] = json!([null, 123_456_789.0]);
    if let Some(o) = offset {
        v["data"]["offset"] = json!(o);
    }
    v
}

/// Table `t` drawn from the snapshot's first 1,000 of `n` rows, scrolled to row `first`; the app
/// reads its rows further when `further`, and `window` is the window it read: its scroll view and
/// its texts.
fn scrolled_table(
    n: usize,
    first: usize,
    further: bool,
    window: Option<Value>,
) -> (Value, Vec<crate::canvas::TextRun>) {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [rows_of(n, 1, 1000, None)]}]}
    });
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        scroll: HashMap::from([("t".to_string(), first)]),
        read_further: if further {
            std::collections::HashSet::from(["t".to_string()])
        } else {
            std::collections::HashSet::new()
        },
        windows: window
            .map(|w| HashMap::from([("t".to_string(), std::sync::Arc::new(w["data"].clone()))]))
            .unwrap_or_default(),
        ..RenderOptions::default()
    };
    let p = render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let view = p
        .hits
        .iter()
        .find_map(|h| match &h.action {
            crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" => Some(m.clone()),
            _ => None,
        })
        .unwrap_or(Value::Null);
    (view, p.texts)
}

/// The rows ("Item …") drawn, top to bottom.
fn items_drawn(t: &[crate::canvas::TextRun]) -> Vec<String> {
    let mut r: Vec<&crate::canvas::TextRun> = t.iter().filter(|r| r.text.starts_with("Item ")).collect();
    r.sort_by(|a, b| a.y.total_cmp(&b.y));
    r.into_iter().map(|r| r.text.clone()).collect()
}

#[test]
fn a_table_of_5000_rows_scrolls_to_its_last_row_through_a_window() {
    // #35: the snapshot gives the first 1,000 of 5,000 rows; the app reads further: the scroll
    // range is every row, and a window read past the snapshot's draws its rows at their place
    let (view, t) = scrolled_table(5000, 1_000_000, true, None);
    assert_eq!(view["count"], 5000, "{view}");
    let shown = view["shown"].as_u64().unwrap_or(0) as usize;
    assert_eq!(view["first"], 5000 - shown as u64, "{view}");
    // not read yet: no row of the snapshot's drawn there
    assert!(items_drawn(&t).is_empty(), "{:?}", items_drawn(&t));
    // the window of the last rows: the last one ends the body
    let w = rows_of(5000, 4001, 5000, Some(4000));
    let (_, t) = scrolled_table(5000, 1_000_000, true, Some(w));
    let drawn = items_drawn(&t);
    assert!(drawn.contains(&"Item 5000".to_string()), "{drawn:?}");
    assert_eq!(
        drawn.first(),
        Some(&format!("Item {:04}", 5001 - shown)),
        "{drawn:?}"
    );
    // a window in the middle: the reader's row 2,500 (0-based) is the first drawn
    let w = rows_of(5000, 2301, 3300, Some(2300));
    let (view, t) = scrolled_table(5000, 2500, true, Some(w));
    assert_eq!(view["first"], 2500, "{view}");
    assert_eq!(items_drawn(&t).first().map(String::as_str), Some("Item 2501"));
    // the whole result's total row, in every window
    assert!(t.iter().any(|r| r.text == "123,456,789.00"));
    // without reading further, the rows given end the scroll range
    let (view, _) = scrolled_table(5000, 1_000_000, false, None);
    assert_eq!(view["count"], 1000, "{view}");
}

#[test]
fn a_windowed_tables_thumb_follows_the_whole_row_count() {
    // #35: the thumb's length is the share of the 5,000 rows in view, its place the rows above
    let (top, _) = scrolled_table(5000, 0, true, None);
    let w = rows_of(5000, 2301, 3300, Some(2300));
    let (mid, _) = scrolled_table(5000, 2500, true, Some(w));
    let (end, _) = scrolled_table(5000, 1_000_000, true, None);
    let f = |m: &Value, k: &str| m[k].as_f64().unwrap_or(f64::NAN);
    assert_eq!(top["all"], 5000, "{top}");
    // as short as 1,000 rows would not give it: the minimum
    assert!(f(&top, "thumb_len") <= 8.5, "{top}");
    let (a, z) = (f(&top, "thumb_at"), f(&end, "thumb_at"));
    let m = f(&mid, "thumb_at");
    assert!(a < m && m < z, "{top} {mid} {end}");
    // row 2,500 of 5,000: half way along the track
    let half = (m - a) / (z - a);
    assert!((0.45..0.55).contains(&half), "{half}: {top} {mid} {end}");
}

/// A matrix `m` of 50 regions ("R00" …) × 99 items ("R00.00" …), every level shown, its amount
/// `1000 r + i`, with the engine's region subtotals and grand total: 100 body rows a region with
/// subtotals on top (5,000), 101 at the bottom (a "Total" row after each region's items). Its
/// whole result: `visual.rows` cuts windows of its body rows from it (#35).
fn regions_matrix(bottom: bool) -> Value {
    let mut rows = Vec::new();
    let mut subs = Vec::new();
    for r in 0..50u32 {
        for i in 0..99u32 {
            rows.push(json!([
                format!("R{r:02}"),
                format!("R{r:02}.{i:02}"),
                f64::from(1000 * r + i)
            ]));
        }
        subs.push(json!([format!("R{r:02}"), null, f64::from(99_000 * r + 4851)]));
    }
    let table = if bottom {
        json!({"row_padding": 3, "row_subtotals_position": "bottom"})
    } else {
        json!({"row_padding": 3})
    };
    json!({"name": "m", "type": "pivotTable", "x": 0, "y": 0, "width": 600, "height": 500, "title": "",
        "format": {"title": {"show": false}, "table": table},
        "data": {"status": "ok", "rows": rows, "total_rows": 4950, "truncated": false, "columns": [
            {"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Item", "role": "Rows", "kind": "column", "data_type": "string"},
            {"name": "Amount", "role": "Values", "kind": "measure", "data_type": "double", "format_string": "#,0"}],
            "subtotals": [
                {"rows": 0, "columns": 0, "data": [[null, null, 121_517_550.0]]},
                {"rows": 1, "columns": 0, "data": subs}]}})
}

/// Body rows `from` to `from + count` of matrix `m` as `visual.rows` gives them: the rows of the
/// members in the window or above one there, `body` saying where it is (the engine's
/// `visual_rows::cut_matrix`, here over the renderer's [`crate::matrix_outline`]).
fn body_window(m: &Value, from: usize, count: usize) -> Value {
    // the member paths, numbered: the regions, then the items under them
    let mut paths: Vec<Vec<Value>> = Vec::new();
    for d in 1..=2 {
        for r in m["data"]["rows"].as_array().unwrap() {
            let p: Vec<Value> = (0..d).map(|i| r[i].clone()).collect();
            // (each region's items come one after the other)
            if paths.last() != Some(&p) {
                paths.push(p);
            }
        }
    }
    let number = |p: &[Value]| paths.iter().position(|x| x == p).unwrap_or(usize::MAX) as u32;
    let members: Vec<Vec<u32>> = (1..=2usize)
        .map(|d| {
            (0u32..)
                .zip(&paths)
                .filter(|(_, p)| p.len() == d)
                .map(|(n, _)| n)
                .collect()
        })
        .collect();
    let above: Vec<u32> = paths.iter().map(|p| number(&p[..p.len() - 1])).collect();
    let items: Vec<(Vec<Value>, crate::RowKind)> = crate::matrix_outline(
        &m["data"],
        &members,
        &|p| above[p as usize],
        &|p| paths[p as usize].clone(),
        &m["format"]["table"],
    )
    .into_iter()
    .map(|(p, _, kind)| (paths[p as usize].clone(), kind))
    .collect();
    let win = &items[from..(from + count).min(items.len())];
    let lead = match win.first() {
        Some((p, crate::RowKind::Closing)) => p.len(),
        Some((p, _)) => p.len() - 1,
        None => 0,
    };
    let keep: Vec<Vec<Value>> = win
        .iter()
        .flat_map(|(p, _)| (1..=p.len()).map(|k| p[..k].to_vec()))
        .collect();
    let kept = |row: &Value, d: usize| {
        let p: Vec<Value> = (0..d).map(|i| row[i].clone()).collect();
        keep.contains(&p)
    };
    let mut d = m["data"].clone();
    let rows: Vec<Value> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| kept(r, 2))
        .cloned()
        .collect();
    d["rows"] = Value::Array(rows);
    for l in d["subtotals"].as_array_mut().unwrap() {
        let depth = l["rows"].as_u64().unwrap() as usize;
        if depth > 0 {
            let data: Vec<Value> = l["data"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| kept(r, depth))
                .cloned()
                .collect();
            l["data"] = Value::Array(data);
        }
    }
    d["offset"] = json!(from);
    d["body"] = json!({"rows": items.len(), "lead": lead, "count": win.len(), "depth": 2});
    d
}

/// Matrix `m` scrolled to body row `first`, the app reading its rows further, drawn from `window`
/// (else from its own data): its `scroll_view` region (down) and its body rows' header texts
/// ("R…" and "Total"), top to bottom.
fn windowed_matrix(m: &Value, first: usize, window: Option<Value>) -> (Value, Vec<crate::canvas::TextRun>) {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
                   "visuals": [m.clone()]}]}
    });
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        scroll: HashMap::from([("m".to_string(), first)]),
        read_further: std::collections::HashSet::from(["m".to_string()]),
        windows: window
            .map(|w| HashMap::from([("m".to_string(), std::sync::Arc::new(w))]))
            .unwrap_or_default(),
        ..RenderOptions::default()
    };
    let p = render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let view = p
        .hits
        .iter()
        .find_map(|h| match &h.action {
            crate::hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == false => {
                Some(m.clone())
            }
            _ => None,
        })
        .unwrap_or(Value::Null);
    (view, p.texts)
}

/// The body rows' header texts drawn ("R…", "Total"; not the column header), top to bottom.
fn heads_drawn(t: &[crate::canvas::TextRun]) -> Vec<String> {
    let mut r: Vec<&crate::canvas::TextRun> = t
        .iter()
        .filter(|r| r.text.starts_with('R') && r.text != "Region" || r.text == "Total")
        .collect();
    r.sort_by(|a, b| a.y.total_cmp(&b.y));
    r.into_iter().map(|r| r.text.clone()).collect()
}

#[test]
fn a_matrix_of_5000_body_rows_scrolls_to_its_last_row_through_a_window() {
    // #35: a window of a matrix's body rows (members with their subtotals, then their items)
    // is drawn at its place among the 5,000 body rows, which make the scroll range
    let m = regions_matrix(false);
    let w = body_window(&m, 4050, 950);
    assert_eq!(w["body"]["lead"], 1, "{}", w["body"]);
    let (view, t) = windowed_matrix(&m, 1_000_000, Some(w));
    assert_eq!(view["count"], 5000, "{view}");
    assert_eq!(view["all"], 5000, "{view}");
    let shown = view["shown"].as_u64().unwrap_or(0) as usize;
    assert_eq!(view["first"], 5000 - shown as u64, "{view}");
    // the last body rows: the last region's items, the last one at the end
    let heads = heads_drawn(&t);
    let last = 5000 - shown;
    assert_eq!(
        heads.first(),
        Some(&format!("R49.{:02}", last % 100 - 1)),
        "{heads:?}"
    );
    assert_eq!(
        heads.iter().rev().nth(1),
        Some(&"R49.98".to_string()),
        "{heads:?}"
    );
    // the whole matrix's grand total, last
    assert_eq!(heads.last().map(String::as_str), Some("Total"), "{heads:?}");
    assert!(t.iter().any(|r| r.text == "121,517,550"), "no grand total");
    // a window starting on a member's row: its subtotal on its row, its items under it
    let w = body_window(&m, 4900, 100);
    assert_eq!(w["body"]["lead"], 0, "{}", w["body"]);
    let (view, t) = windowed_matrix(&m, 4900, Some(w));
    assert_eq!(view["first"], 4900, "{view}");
    let heads = heads_drawn(&t);
    assert_eq!(
        heads.get(..2),
        Some(&["R49".to_string(), "R49.00".to_string()][..]),
        "{heads:?}"
    );
    let y = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.y);
    assert!(
        y("4,855,851").is_some() && y("4,855,851") < y("R49.00"),
        "R49's subtotal"
    );
    // scrolled past the window held, not read yet: no body row drawn, the range every body row
    let (view, t) = windowed_matrix(&m, 3000, Some(body_window(&m, 0, 1000)));
    assert_eq!(view["count"], 5000, "{view}");
    assert!(
        heads_drawn(&t).iter().all(|h| h == "Total"),
        "{:?}",
        heads_drawn(&t)
    );
}

#[test]
fn a_matrix_windows_subtotal_rows_at_the_bottom_start_on_their_total() {
    // #35: subtotals at the bottom: 101 body rows a region; a window starting on a region's
    // "Total" row draws that row first, with the region's subtotal
    let m = regions_matrix(true);
    let w = body_window(&m, 40 * 101 + 100, 500);
    assert_eq!(w["body"]["lead"], 1, "{}", w["body"]);
    assert_eq!(w["body"]["rows"], 5050, "{}", w["body"]);
    let (view, t) = windowed_matrix(&m, 40 * 101 + 100, Some(w));
    assert_eq!(view["first"], 40 * 101 + 100, "{view}");
    let heads = heads_drawn(&t);
    assert_eq!(
        heads.get(..2),
        Some(&["Total".to_string(), "R41".to_string()][..]),
        "{heads:?}"
    );
    // R40's subtotal (99,000 × 40 + 4,851) on that first row, above R41
    let y = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.y);
    assert!(
        y("3,964,851").is_some() && y("3,964,851") < y("R41"),
        "R40's subtotal"
    );
}

/// A column was as wide as its first 201 rows ask, so the thousandth of a column of whole numbers
/// read `1…` (G556): a reader who scrolls finds the longest values whole, and the columns do not move
/// as they scroll; a picture for a file is as before.
#[test]
fn a_column_holds_the_values_past_its_first_rows() {
    let rows: Vec<Value> = (0..1000)
        .map(|i| json!([if i == 700 { 1_234_567 } else { i % 10 }, "x"]))
        .collect();
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme(), "pages": [{"name": "p1", "display_name": "Page 1", "width": 1200, "height": 600,
            "visuals": [{"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300, "title": "",
                "format": {"title": {"show": false}, "table": {"row_padding": 3, "font_size": 10.5}},
                "data": {"status": "ok", "rows": rows, "columns": [
                    {"name": "N", "role": "Values", "kind": "column", "data_type": "int64"},
                    {"name": "K", "role": "Values", "kind": "column", "data_type": "string"}]}}]}]}
    });
    let draw = |hits: bool, first: usize| {
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits,
            scroll: HashMap::from([("t".to_string(), first)]),
            ..RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let texts = render_page(&s, 0, &none, &FontBook::bundled_only(), &o)
            .unwrap()
            .texts;
        let x = texts.iter().find(|t| t.text == "x").unwrap().x;
        (texts.into_iter().map(|t| t.text).collect::<Vec<_>>(), x)
    };
    let (top, at_top) = draw(true, 0);
    assert!(top.contains(&"0".into()), "{top:?}");
    for hits in [true, false] {
        let (there, at) = draw(hits, 700);
        assert!(there.contains(&"1234567".into()), "{there:?}");
        assert_eq!(at, at_top, "the columns stay where they are");
    }
    let (_, in_a_file) = draw(false, 0);
    assert!(in_a_file < at_top, "{in_a_file} {at_top}");
}

/// What a visual draws, its note too.
fn drawn(visual: Value) -> (Vec<String>, String) {
    let s = json!({"version": 1, "model": {"culture": "en-US", "tables": []}, "report": {"theme": theme(),
        "pages": [{"name": "p1", "display_name": "Page 1", "width": 12000, "height": 600, "visuals": [visual]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let p = render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let texts = p.texts.into_iter().map(|t| t.text).collect();
    (texts, p.visuals[0].note.clone().unwrap_or_default())
}

#[test]
fn a_table_draws_every_column_or_says_how_many_it_leaves_out() {
    let table = |n: usize| {
        let names: Vec<String> = (0..n).map(|i| format!("M{i}")).collect();
        let columns: Vec<Value> = names
            .iter()
            .map(|n| json!({"name": n, "role": "Values", "kind": "measure", "data_type": "double"}))
            .collect();
        let row: Vec<usize> = (0..n).collect();
        let fields: Vec<Value> = names
            .iter()
            .map(|n| json!({"role": "Values", "kind": "measure", "table": "T", "name": n}))
            .collect();
        json!({"name": "v", "type": "tableEx", "x": 0, "y": 0, "width": 12000, "height": 300, "fields": fields,
               "data": {"status": "ok", "columns": columns, "rows": [row], "truncated": false}})
    };
    let (texts, note) = drawn(table(60));
    assert!(texts.iter().any(|t| t == "M59"), "{texts:?}");
    assert!(!note.contains("columns not drawn"), "{note}");
    let n = crate::data::MAX_FIELDS + 7;
    let (texts, note) = drawn(table(n));
    assert!(note.contains("columns not drawn: 7"), "{note}");
    assert!(texts.iter().any(|t| t == "Columns not drawn: 7"), "{texts:?}");
}

#[test]
fn a_matrix_draws_the_values_that_are_texts() {
    let field =
        |role: &str, kind: &str, name: &str| json!({"role": role, "kind": kind, "table": "T", "name": name});
    let column = |role: &str, kind: &str, name: &str, ty: &str| json!({"name": name, "role": role, "kind": kind, "data_type": ty});
    let (texts, _) = drawn(
        json!({"name": "v", "type": "pivotTable", "x": 0, "y": 0, "width": 900, "height": 300,
        "fields": [field("Rows", "column", "G"), field("Values", "measure", "Best"), field("Values", "measure", "N")],
        "data": {"status": "ok", "truncated": false, "rows": [["a", "first", 1], ["b", "second", 2]],
            "columns": [column("Rows", "column", "G", "string"), column("Values", "measure", "Best", "double"),
                        column("Values", "measure", "N", "double")],
            "subtotals": [{"rows": 0, "columns": 0, "data": [[null, null, "over all", 3]]}]}}),
    );
    for t in ["Best", "first", "second", "N"] {
        assert!(texts.iter().any(|x| x == t), "{t}: {texts:?}");
    }
}

#[test]
fn a_named_format_and_a_zeros_section_are_written_as_format_does() {
    let text = |x: f64, f: &str| crate::value_text(&json!(x), f, "measure", "double", "en-US");
    for (x, f, as_custom) in [
        (0.25, "Percent", "0.00%"),
        (1234.5, "Fixed", "0.00"),
        (1234.5, "Standard", "#,0.00"),
        (-1234.5, "Currency", "$#,0.00;($#,0.00)"),
    ] {
        assert_eq!(text(x, f), text(x, as_custom), "{f}");
        assert_ne!(text(x, f), text(x, ""), "{f}");
    }
    assert_eq!(text(0.001, "+0.0;-0.0;none"), "none");
    assert_eq!(text(18.0, "#,0.###"), "18");
    // a field's own format in the visual: its `m` are minutes in a date's, letters in a number's
    assert_eq!(crate::visual_date_format("General Number"), "General Number");
}

/// G162: a matrix's words have no row under a member that is not expanded; the member's own values are there.
#[test]
fn the_rows_under_a_collapsed_member_are_not_in_the_words() {
    let words = |expansion: Value| {
        let mut v = region_matrix(json!({}));
        v["data"]["row_expansion"] = expansion;
        let s = json!({"version": 1, "model": {"culture": "en-US", "tables": []}, "report": {"pages": [
            {"name": "p1", "width": 1200, "height": 600, "visuals": [v]}]}});
        let all = crate::words::text_tables(&s, 0, &FontBook::bundled_only(), None, 50, &HashMap::new());
        all.into_values().next().unwrap()
    };
    let under = |t: &crate::words::TextTable, member: &str| t.rows.iter().filter(|r| r[0] == member).count();
    let open = words(json!({"open": [true, false], "toggled": []}));
    assert!(under(&open, "West") > 0 && under(&open, "East") > 0, "{open:?}");
    let shut = words(json!({"open": [true, false], "toggled": [["West"]]}));
    assert_eq!(under(&shut, "West"), 0, "{shut:?}");
    assert_eq!(under(&shut, "East"), under(&open, "East"));
    assert_eq!(shut.total, shut.rows.len());
    assert!(shut.totals.iter().any(|r| r[0] == "West"), "{shut:?}");
}

/// G1206: the totals a table or a matrix draws are in its words, those it does not draw are not.
#[test]
fn the_totals_drawn_are_in_the_words() {
    let words = |v: &Value, ask: usize| -> Vec<Vec<String>> {
        let s = json!({"version": 1, "model": {"culture": "en-US", "tables": []}, "report": {"pages": [
            {"name": "p1", "width": 1200, "height": 600, "visuals": [v]}]}});
        let all = crate::words::text_tables(&s, 0, &FontBook::bundled_only(), None, ask, &HashMap::new());
        all.into_values().next().unwrap().totals
    };
    let drawn = |v: &Value, text: &str| texts(v.clone(), Value::Null).iter().any(|r| r.text == text);
    let table = styled_table(json!({}), json!([]));
    assert_eq!(words(&table, 50), [["Total", "", "60"]]);
    // fewer rows given have the same total
    assert_eq!(words(&table, 1), [["Total", "", "60"]]);
    let mut missing = table.clone();
    missing["data"]["totals"] = Value::Null;
    missing["data"]["columns"][2]["total_missing"] = json!([[0, 0]]);
    assert_eq!(words(&missing, 50)[0][2], "Not computed");
    assert!(words(&styled_table(json!({"totals": false}), json!([])), 50).is_empty());

    let all = words(&region_matrix(json!({})), 50);
    assert_eq!(all.last().unwrap(), &["Total", "", "Total", "1,200", "41.0%"]);
    assert!(
        all.contains(
            &["West", "Total", "Online", "400", "48.0%"]
                .map(String::from)
                .to_vec()
        ),
        "{all:?}"
    );
    assert!(
        all.contains(
            &["East", "Total", "Total", "400", "44.0%"]
                .map(String::from)
                .to_vec()
        ),
        "{all:?}"
    );
    // only those of the members given
    let some = words(&region_matrix(json!({})), 1);
    assert!(
        !some.iter().any(|r| r[0] == "West") && some.last() == all.last(),
        "{some:?}"
    );
    for (off, gone, kept) in [
        ("row_subtotals", "42.0%", "44.0%"),
        ("column_subtotals", "44.0%", "42.0%"),
    ] {
        let m = region_matrix(json!({ off: false }));
        let said = words(&m, 50);
        let has = |t: &str| said.iter().flatten().any(|x| x == t);
        // the words follow the drawing
        for t in [gone, "41.0%"] {
            assert_eq!((has(t), drawn(&m, t)), (false, false), "{off} {t}: {said:?}");
        }
        assert_eq!((has(kept), drawn(&m, kept)), (true, true), "{off}: {said:?}");
    }
}

/// The page of `visual` drawn for a reader who scrolled its table to row `first`.
fn read(visual: &Value, first: usize, fonts: &FontBook) -> crate::PageImage {
    let s = json!({"version": 1, "model": {"culture": "en-US", "tables": []}, "report": {"theme": theme(),
        "pages": [{"name": "p1", "display_name": "P", "width": 700, "height": 400, "visuals": [visual]}]}});
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        scroll: HashMap::from([("t".to_string(), first)]),
        ..RenderOptions::default()
    };
    render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), fonts, &o).unwrap()
}

/// The wheel over a long table formats it once: each frame after the first finds its rows and its widths
/// again, and draws what it would have drawn without them.
#[test]
fn a_table_scrolled_is_formatted_once_and_drawn_the_same() {
    let fonts = FontBook::bundled_only();
    // (a long text far down: the column has its room from the first frame)
    let mut table = items(400, 300, 3);
    table["width"] = json!(690);
    table["data"]["rows"][350][0] = json!("An item whose name is much longer than any other of the table");
    let start = read(&table, 0, &fonts);
    for first in [3, 340, 9_999] {
        let (kept, fresh) = (
            read(&table, first, &fonts),
            read(&table, first, &FontBook::bundled_only()),
        );
        assert!(
            std::sync::Arc::ptr_eq(&start.grids[0].rows, &kept.grids[0].rows),
            "formatted again at row {first}"
        );
        assert!(
            kept.rgba == fresh.rgba && kept.hits == fresh.hits && kept.grids == fresh.grids,
            "{first}"
        );
    }
    // what its texts or its widths come from is asked anew when it changes
    let mut value = table.clone();
    value["data"]["rows"][1][1] = json!(5.5);
    let mut format = table.clone();
    format["data"]["columns"][1]["format_string"] = json!("0.0000");
    let mut name = table.clone();
    name["data"]["columns"][2]["name"] = json!("A measure of a much longer name");
    let mut size = table.clone();
    size["format"]["table"] = json!({"font_size": 20});
    let mut lit = table.clone();
    lit["data"]["cell_styles"] = json!([{"r": 0, "c": 1, "bg": "#FF0000", "icon": {"name": "arrow_up"}}]);
    for (what, changed) in [
        ("a value", &value),
        ("a format", &format),
        ("a name", &name),
        ("a size", &size),
        ("a cell's look", &lit),
    ] {
        let (kept, fresh) = (
            read(changed, 0, &fonts),
            read(changed, 0, &FontBook::bundled_only()),
        );
        assert!(kept.rgba == fresh.rgba && kept.grids == fresh.grids, "{what}");
        assert!(kept.rgba != start.rgba, "{what} shows");
    }
}

/// A matrix as well, over more rows than the window shows: its points, its menus and its total come with it.
#[test]
fn a_matrix_scrolled_is_formatted_once_and_drawn_the_same() {
    let fonts = FontBook::bundled_only();
    let rows: Vec<Value> = (0..300)
        .flat_map(|i| (0..3).map(move |k| json!([format!("Town {i:03}"), format!("F{k}"), i * 10 + k])))
        .collect();
    let mut matrix = matrix();
    matrix["name"] = json!("t");
    matrix["width"] = json!(600);
    matrix["height"] = json!(300);
    matrix["data"]["rows"] = json!(rows);
    let start = read(&matrix, 0, &fonts);
    for first in [3, 200, 9_999] {
        let (kept, fresh) = (
            read(&matrix, first, &fonts),
            read(&matrix, first, &FontBook::bundled_only()),
        );
        assert!(
            std::sync::Arc::ptr_eq(&start.grids[0].rows, &kept.grids[0].rows),
            "formatted again at row {first}"
        );
        assert!(
            kept.rgba == fresh.rgba && kept.hits == fresh.hits && kept.grids == fresh.grids,
            "{first}"
        );
        assert!(kept.rgba != start.rgba, "{first}");
    }
    let mut value = matrix.clone();
    value["data"]["rows"][0][2] = json!(77_777);
    let mut buttons = matrix.clone();
    buttons["format"]["table"]["expand_buttons"] = json!(true);
    buttons["drill"] = json!({"matrix": true, "role": "Rows", "can_down": true});
    let mut totals = matrix.clone();
    totals["format"]["table"]["font_size"] = json!(14);
    for (what, changed) in [("a value", &value), ("a drill", &buttons), ("a size", &totals)] {
        let (kept, fresh) = (
            read(changed, 0, &fonts),
            read(changed, 0, &FontBook::bundled_only()),
        );
        assert!(
            kept.rgba == fresh.rgba && kept.hits == fresh.hits && kept.grids == fresh.grids,
            "{what}"
        );
        assert!(kept.rgba != start.rgba || kept.hits != start.hits, "{what} shows");
    }
}

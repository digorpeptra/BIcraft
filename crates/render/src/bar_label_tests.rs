//! Bar labels, gridlines and formats as Power BI Desktop 2.161 drew them on one page (G334,
//! docs/formats/chart-labels.md), on invented data. Each test failed before the change it guards.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

/// Left, top, right, bottom.
type Rect = (f32, f32, f32, f32);

fn draw(v: Value, theme: Value) -> PageImage {
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme, "pages": [{"name": "p", "width": 640, "height": 720, "visuals": [v]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let assets = HashMap::<String, Vec<u8>>::new();
    render_page(&snap, 0, &assets, &FontBook::bundled_only(), &o).unwrap()
}

/// Two series of clustered bars, `h` px high, labels on, the axis' largest tick (30,000) a little
/// over the longest bar.
fn bars(h: u32, format: Value) -> Value {
    let mut f = json!({"labels": {"show": true, "font_size": 10.5, "display_units": 1, "color": "#5A6572"},
        "x_axis": {"font_size": 10.5, "inner_padding": 40}, "y_axis": {"show": false}});
    for (k, v) in format.as_object().into_iter().flatten() {
        f[k] = v.clone();
    }
    json!({"name": "v", "type": "clusteredBarChart", "x": 0, "y": 0, "width": 560, "height": h, "format": f,
        "data": {"status": "ok",
            "columns": [{"name": "Place", "role": "Category", "kind": "column", "data_type": "string"},
                        {"name": "Before", "role": "Y", "kind": "measure", "format": "#,0"},
                        {"name": "Now", "role": "Y", "kind": "measure", "format": "#,0"}],
            "rows": [["North works", 28900, 27400], ["Hill depot", 19100, 24600], ["Head office", 10300, 13500],
                     ["Plain store", 15800, 9100], ["Place 9 (not listed)", 640, 330]]}})
}

/// The labels drawn inside their bar, and how many outside it.
fn inside(img: &PageImage) -> (Vec<String>, usize) {
    let bars: Vec<Rect> = img
        .hits
        .iter()
        .filter(|h| h.action_for(false).is_some_and(|a| a["point"].is_array()))
        .map(|h| h.shape.bounds())
        .map(|(x, y, w, h)| (x, y, x + w, y + h))
        .collect();
    let (mut within, mut out) = (Vec::new(), 0);
    for t in img
        .texts
        .iter()
        .filter(|t| t.text.chars().all(|c| c.is_ascii_digit() || c == ','))
    {
        let mid = t.y + t.h / 2.0;
        let Some(b) = bars.iter().find(|b| b.1 <= mid && mid <= b.3) else {
            continue;
        };
        if t.x >= b.0 && t.x + t.w <= b.2 {
            within.push(t.text.clone());
        } else {
            assert!(t.x > b.2, "{} crosses its bar's end", t.text);
            assert!(t.x + t.w <= 560.0, "{} leaves the visual", t.text);
            out += 1;
        }
    }
    (within, out)
}

/// With the value axis hidden, the label of the bar near the axis' end goes inside that end and
/// the nine others stay outside, as Desktop drew ten labels of two series; nothing moves where the
/// report asks for a position, where the axis is shown, where the bar is too thin for an inside
/// label or under another look.
#[test]
fn the_label_of_the_longest_bar_goes_inside_without_a_value_axis() {
    let fluent = json!({"fluent2": true});
    let img = draw(bars(600, json!({})), fluent.clone());
    assert_eq!(inside(&img), (vec!["28,900".to_string()], 9));
    let set =
        json!({"labels": {"show": true, "font_size": 10.5, "display_units": 1, "position": "OutsideEnd"}});
    for (case, h, format, theme) in [
        ("position set", 600, set, fluent.clone()),
        (
            "axis shown",
            600,
            json!({"y_axis": {"show": true}}),
            fluent.clone(),
        ),
        ("thin bars", 240, json!({}), fluent),
        ("classic look", 600, json!({}), json!({"classic": true})),
    ] {
        let (within, out) = inside(&draw(bars(h, format), theme));
        assert!(within.is_empty() && out > 0, "{case}: {within:?}, {out} outside");
    }
}

/// The series whose labels a reader may not tell from the bar under them are noted once, with
/// their lowest ratio; a colour that reads, or labels outside the bars, are not.
#[test]
fn faint_labels_inside_bars_are_noted_per_series() {
    let fluent = json!({"fluent2": true, "data_colors": ["#8A94A0", "#1F4E78"]});
    let labels = |color: &str, pos: &str| json!({"labels": {"show": true, "font_size": 10.5, "display_units": 1, "color": color, "position": pos}});
    let notes = |f: Value| draw(bars(600, f), fluent.clone()).visuals[0].faint_labels.clone();
    let auto = notes(json!({}));
    assert_eq!(auto.len(), 1, "{auto:?}");
    assert!(auto[0].0 == "Before" && auto[0].1 < 2.5, "{auto:?}");
    let white: Vec<String> = notes(labels("#FFFFFF", "InsideEnd"))
        .into_iter()
        .map(|f| f.0)
        .collect();
    assert_eq!(white, ["Before"], "white reads on the dark bars");
    assert_eq!(notes(labels("#5A6572", "OutsideEnd")), []);
}

/// `rows` of a name and a value, each value with its own dynamic format; the total's is `total`.
fn formatted(t: &str, total: &str, rows: &[(&str, f64, &str)], format: Value) -> Value {
    let role = if t == "tableEx" { "Values" } else { "Y" };
    let texts: Vec<&str> = std::iter::once(total).chain(rows.iter().map(|r| r.2)).collect();
    json!({"name": "v", "type": t, "x": 0, "y": 0, "width": 600, "height": 400, "format": format,
        "data": {"status": "ok",
            "columns": [{"name": "Country", "role": "Category", "kind": "column", "data_type": "string"},
                        {"name": "Sales", "role": role, "kind": "measure"}],
            "rows": rows.iter().map(|r| json!([r.0, r.1])).collect::<Vec<_>>(),
            "totals": [null, 60.0],
            "formats": {"texts": texts,
                "columns": [{"c": 1, "rows": (1..=rows.len()).collect::<Vec<_>>(), "total": 0}]}}})
}

/// Each value is written with its own dynamic format: a label, a slice, a stage, a cell, the total
/// with the column's; the axis they share, whose formats differ, in plain numbers.
#[test]
fn every_value_is_drawn_with_its_own_dynamic_format() {
    let rows = [
        ("Japan", 30.0, "¥#,0"),
        ("France", 20.0, "#,0.0 €"),
        ("Elsewhere", 10.0, "0 \"units\""),
    ];
    let labels = json!({"labels": {"show": true, "display_units": 1}, "y_axis": {"show": true}});
    for t in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "columnChart",
        "lineChart",
        "funnel",
        "tableEx",
    ] {
        let img = draw(formatted(t, "0 \"units\"", &rows, labels.clone()), json!({}));
        let texts: Vec<&str> = img.texts.iter().map(|t| t.text.trim()).collect();
        let has = |s: &str| texts.iter().any(|x| x.replace('\u{a0}', " ") == s);
        for s in ["¥30", "20.0 €", "10 units"] {
            assert!(has(s), "{t}: no {s} in {texts:?}");
        }
        match t {
            "tableEx" => assert!(has("60 units"), "{texts:?}"),
            "funnel" => {}
            // the axis' ticks
            _ => assert!(has("20") && !has("20 units"), "{t}: {texts:?}"),
        }
    }
}

/// Formats that differ by their decimals only leave the axis its unit; one that writes no digit
/// (a duration already written out) leaves it plain.
#[test]
fn an_axis_keeps_the_unit_its_values_share() {
    let axis = json!({"labels": {"show": true, "display_units": 1}, "y_axis": {"show": true}});
    let texts = |total: &str, rows: &[(&str, f64, &str)]| -> Vec<String> {
        let img = draw(
            formatted("clusteredColumnChart", total, rows, axis.clone()),
            json!({}),
        );
        img.texts.iter().map(|t| t.text.clone()).collect()
    };
    let money = texts("$#,0", &[("A", 20.0, "$#,0.00"), ("B", 10.0, "$#,0")]);
    assert!(
        money.contains(&"$20.00".into()) && money.contains(&"$0".into()),
        "{money:?}"
    );
    let spent = texts("\"9 h\"", &[("A", 20.0, "\"2 h\""), ("B", 10.0, "\"1 h\"")]);
    assert!(
        spent.contains(&"2 h".into()) && spent.contains(&"1 h".into()),
        "{spent:?}"
    );
    assert!(
        !spent.contains(&"9 h".into()) && spent.contains(&"0".into()),
        "{spent:?}"
    );
}

/// On a continuous axis set to start after the first categories, each label left keeps the format
/// of its own value.
#[test]
fn a_shorter_axis_leaves_each_value_its_format() {
    let rows = [
        ("0", 30.0, "\"a\"0"),
        ("5", 20.0, "\"b\"0"),
        ("9", 10.0, "\"c\"0"),
    ];
    let mut v = formatted(
        "lineChart",
        "0",
        &rows,
        json!({"labels": {"show": true, "display_units": 1}, "x_axis": {"min": 4, "max": 10}}),
    );
    v["data"]["columns"][0]["data_type"] = json!("int64");
    v["data"]["rows"] = json!([[0, 30.0], [5, 20.0], [9, 10.0]]);
    let img = draw(v, json!({}));
    let texts: Vec<&str> = img.texts.iter().map(|t| t.text.as_str()).collect();
    assert!(texts.contains(&"b20") && texts.contains(&"c10"), "{texts:?}");
}

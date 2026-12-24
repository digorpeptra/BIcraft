//! Analytics drawn by the renderer (docs/gaps.md G56): error bars on clustered columns, bars and
//! lines (whiskers and a line's band), per legend series, on stacked columns and on both parts of
//! a combo chart, a scatter chart's constant and statistical lines, ratio
//! line and symmetry shading; hostile values do not crash.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn snap(visuals: Value) -> Value {
    json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": [{"name": "Sales", "columns": [{"name": "Region", "data_type": "string"}],
                  "measures": [{"name": "Total", "format_string": "#,0"}]}]},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 640, "height": 360, "visuals": visuals}]}
    })
}

fn data(cols: Value, rows: Value) -> Value {
    json!({"status": "ok", "columns": cols, "rows": rows})
}

fn render(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let opts = RenderOptions {
        system_fonts: false,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts).unwrap()
}

/// Pixels within 40 of `c` on every channel.
fn pixels_of(img: &PageImage, c: (u8, u8, u8)) -> usize {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let near = |a: u8, b: u8| (i16::from(a) - i16::from(b)).abs() <= 40;
    pm.pixels()
        .iter()
        .filter(|p| near(p.red(), c.0) && near(p.green(), c.1) && near(p.blue(), c.2))
        .count()
}

/// A chart of `ty` over four regions, its analytics `lines`, `data.error_bars` `errs`.
fn chart(ty: &str, lines: Value, errs: Option<Value>) -> Value {
    let mut d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([["North", 120.0], ["South", 80.0], ["East", 45.5], ["West", 10.0]]),
    );
    if let (Some(e), Some(o)) = (errs, d.as_object_mut()) {
        o.insert("error_bars".into(), e);
    }
    snap(
        json!([{"name": "c", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
        "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                   {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
        "data": d, "format": {"reference_lines": lines}}]),
    )
}

#[test]
fn error_bars_are_drawn_on_columns_bars_and_lines() {
    let errs = json!([{"column": 1, "upper": [140.0, 90.0, 60.0, 20.0], "lower": [100.0, 60.0, 30.0, 0.0]}]);
    let magenta = (255, 0, 255);
    for ty in ["clusteredColumnChart", "clusteredBarChart", "lineChart"] {
        let lines = json!([{"kind": "error_bars", "axis": "y", "column": 1, "color": "#FF00FF", "width": 3}]);
        let with = render(&chart(ty, lines.clone(), Some(errs.clone())));
        let without = render(&chart(ty, lines, None));
        assert!(pixels_of(&with, magenta) > 100, "{ty}: error bars drawn");
        assert_eq!(pixels_of(&without, magenta), 0, "{ty}: no bounds, nothing drawn");
    }
    // a line's band: the area between the bounds
    let band = json!([{"kind": "error_bars", "axis": "y", "column": 1, "bar": false, "marker": false, "band": true,
                       "band_color": "#00FF00", "transparency": 0}]);
    let img = render(&chart("lineChart", band.clone(), Some(errs.clone())));
    assert!(pixels_of(&img, (0, 255, 0)) > 1000, "the band is filled");
    let none = render(&chart("lineChart", band, None));
    assert_eq!(pixels_of(&none, (0, 255, 0)), 0);
    // hostile values do not crash
    let hostile =
        json!([{"column": 1e30, "upper": "x"}, {"column": 1, "upper": [1e308, null, "a"], "lower": 7}, 3]);
    let lines = json!([{"kind": "error_bars", "column": 1, "width": -5, "transparency": "x", "band": true}]);
    for ty in ["lineChart", "clusteredBarChart", "clusteredColumnChart"] {
        render(&chart(ty, lines.clone(), Some(hostile.clone())));
    }
}

#[test]
fn scatter_draws_its_lines_ratio_line_and_symmetry_shading() {
    let rows = json!([["a", 10, 30], ["b", 20, 15], ["c", 35, 40]]);
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Units", "role": "X", "kind": "measure"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let sc = |lines: Value| {
        snap(
            json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": 600, "height": 330,
            "data": data(cols.clone(), rows.clone()), "format": {"reference_lines": lines}}]),
        )
    };
    let base = render(&sc(json!([])));
    let img = render(&sc(json!([
        {"kind": "symmetry_shading", "axis": "y", "upper_color": "#FF0000", "lower_color": "#0000FF", "transparency": 0},
        {"kind": "ratio_line", "axis": "y", "color": "#FF00FF", "width": 3, "style": "solid"},
        {"kind": "constant", "axis": "x", "value": 25, "color": "#00FFFF", "width": 3, "style": "solid"},
        {"kind": "average", "axis": "y", "column": 2, "color": "#00FF00", "width": 3, "style": "solid"},
    ])));
    for (name, c) in [
        ("upper shading", (255, 0, 0)),
        ("lower shading", (0, 0, 255)),
        ("ratio line", (255, 0, 255)),
        ("x constant line", (0, 255, 255)),
        ("average line", (0, 255, 0)),
    ] {
        assert!(pixels_of(&img, c) > 100, "{name} drawn");
        assert!(pixels_of(&base, c) < 100, "{name} not in the plain chart");
    }
}

/// A line chart over twelve days (a spike on day 7), its analytics `lines`, a legend or not.
fn days(lines: Value, legend: bool) -> Value {
    let mut cols = vec![json!({"name": "Day", "role": "Category", "kind": "column", "data_type": "int64"})];
    if legend {
        cols.push(json!({"name": "Region", "role": "Series", "kind": "column", "data_type": "string"}));
    }
    cols.push(json!({"name": "Total", "role": "Y", "kind": "measure"}));
    let vals = [
        100.0, 102.0, 99.0, 101.0, 103.0, 100.0, 190.0, 98.0, 101.0, 102.0, 100.0, 99.0,
    ];
    let rows: Vec<Value> = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if legend {
                json!([i + 1, "a", v])
            } else {
                json!([i + 1, v])
            }
        })
        .collect();
    snap(
        json!([{"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 600, "height": 330,
        "data": data(Value::Array(cols), Value::Array(rows)), "format": {"reference_lines": lines}}]),
    )
}

#[test]
fn anomalies_draw_their_range_and_markers_on_a_plain_line_chart() {
    let lines = json!([{"kind": "anomaly_detection", "axis": "y", "column": 1, "band_color": "#00FF00",
                        "transparency": 0, "marker_color": "#FF00FF", "marker_size": 6}]);
    let img = render(&days(lines.clone(), false));
    assert!(
        pixels_of(&img, (0, 255, 0)) > 1000,
        "the expected range is filled"
    );
    let marker = pixels_of(&img, (255, 0, 255));
    assert!(marker > 40, "the spike is marked ({marker})");
    let note = img
        .visuals
        .first()
        .and_then(|v| v.note.clone())
        .unwrap_or_default();
    assert!(note.contains("BIcraft's own estimate"), "{note}");
    // no markers when off, no range when its style is none
    let quiet = json!([{"kind": "anomaly_detection", "column": 1, "band_style": "none", "band_color": "#00FF00",
                        "marker": false, "marker_color": "#FF00FF"}]);
    let img = render(&days(quiet, false));
    assert_eq!(pixels_of(&img, (0, 255, 0)), 0);
    assert_eq!(pixels_of(&img, (255, 0, 255)), 0);
    // nothing with a legend, nor on a plain chart
    let with_legend = render(&days(lines, true));
    assert_eq!(pixels_of(&with_legend, (0, 255, 0)), 0);
    assert_eq!(pixels_of(&render(&days(json!([]), false)), (255, 0, 255)), 0);
    // hostile options do not crash
    for shape in ["square", "diamond", "triangle", "droplet", "x", ""] {
        let l = json!([{"kind": "anomaly_detection", "column": 1e30, "marker_shape": shape, "marker_size": -3,
                        "sensitivity": "x", "transparency": 1e9, "band_style": 3}]);
        render(&days(l, false));
    }
}

/// The `(x, y)` of every pixel within 40 of `c`.
fn where_is(img: &PageImage, c: (u8, u8, u8)) -> Vec<(u32, u32)> {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let near = |a: u8, b: u8| (i16::from(a) - i16::from(b)).abs() <= 40;
    let w = pm.width();
    pm.pixels()
        .iter()
        .enumerate()
        .filter(|(_, p)| near(p.red(), c.0) && near(p.green(), c.1) && near(p.blue(), c.2))
        .map(|(i, _)| (i as u32 % w, i as u32 / w))
        .collect()
}

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const MAGENTA: (u8, u8, u8) = (255, 0, 255);
const GREEN: (u8, u8, u8) = (0, 255, 0);

/// A chart of `ty` over regions and a legend (`a` red, `b` blue), its analytics `lines`,
/// `data.error_bars` `errs`, the rows `[region, legend, value]`.
fn legend_chart(ty: &str, rows: Value, lines: Value, errs: Option<Value>) -> Value {
    let mut d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        rows,
    );
    if let (Some(e), Some(o)) = (errs, d.as_object_mut()) {
        o.insert("error_bars".into(), e);
    }
    snap(
        json!([{"name": "c", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
        "data": d, "format": {"reference_lines": lines, "legend": {"show": false},
            "series_colors": [{"value": "a", "color": "#FF0000"}, {"value": "b", "color": "#0000FF"}]}}]),
    )
}

fn mean(xs: impl Iterator<Item = u32>) -> f64 {
    let v: Vec<u32> = xs.collect();
    v.iter().map(|x| f64::from(*x)).sum::<f64>() / v.len().max(1) as f64
}

#[test]
fn each_legend_series_gets_its_error_bars_at_its_points_in_its_colour() {
    // small values, caps only (no whisker): the caps float high above the bars and lines
    let rows = json!([["N", "a", 5.0], ["N", "b", 5.0], ["S", "a", 5.0], ["S", "b", 5.0]]);
    let errs = json!([{"column": 2, "upper": [100.0, 60.0, 100.0, 60.0], "lower": [80.0, 40.0, 80.0, 40.0]}]);
    let lines = json!([{"kind": "error_bars", "axis": "y", "column": 2, "match_series": true, "bar": false, "width": 3}]);
    for ty in ["clusteredColumnChart", "lineChart"] {
        let img = render(&legend_chart(ty, rows.clone(), lines.clone(), Some(errs.clone())));
        // the caps: the series' colour, well above the values (y < 200 of 360)
        let high = |img: &PageImage, c| -> Vec<(u32, u32)> {
            where_is(img, c).into_iter().filter(|p| p.1 < 200).collect()
        };
        let (r, b) = (high(&img, RED), high(&img, BLUE));
        assert!(
            r.len() > 20 && b.len() > 20,
            "{ty}: both series have caps ({} red, {} blue)",
            r.len(),
            b.len()
        );
        // each series at its own bounds: a's (80-100) above b's (40-60)
        let (ry, by) = (mean(r.iter().map(|p| p.1)), mean(b.iter().map(|p| p.1)));
        assert!(ry < by, "{ty}: a's caps above b's ({ry} vs {by})");
        if ty == "clusteredColumnChart" {
            // at its own bar: in each category a's caps left of b's
            for (lo, hi) in [(0, 300), (300, 600)] {
                let rx = mean(r.iter().filter(|p| p.0 >= lo && p.0 < hi).map(|p| p.0));
                let bx = mean(b.iter().filter(|p| p.0 >= lo && p.0 < hi).map(|p| p.0));
                assert!(rx < bx, "a's caps left of b's in {lo}..{hi} ({rx} vs {bx})");
            }
        }
    }
}

#[test]
fn stacked_columns_draw_error_bars_at_the_top_of_each_segment() {
    // a: 0-30, b stacked on it: 30-80; b's bounds are 45 and 55 around its value 50: drawn at
    // the top of its segment (75 and 85), not at 45 and 55 (inside the segment)
    let rows = json!([["N", "a", 30.0], ["N", "b", 50.0]]);
    let errs = json!([{"column": 2, "upper": [35.0, 55.0], "lower": [25.0, 45.0]}]);
    let lines = json!([{"kind": "error_bars", "axis": "y", "column": 2, "color": "#FF00FF", "bar": false, "width": 2}]);
    for ty in ["columnChart", "hundredPercentStackedColumnChart"] {
        let img = render(&legend_chart(ty, rows.clone(), lines.clone(), Some(errs.clone())));
        let blue = where_is(&img, BLUE);
        let top = blue.iter().map(|p| p.1).min().unwrap();
        let bottom = blue.iter().map(|p| p.1).max().unwrap();
        let caps = where_is(&img, MAGENTA);
        assert!(!caps.is_empty(), "{ty}: error bars drawn");
        let at = |frac: f64| f64::from(bottom) - frac * f64::from(bottom - top);
        // the middle of b's segment (where b's own bounds would sit) holds no cap
        let (lo, hi) = (at(0.6), at(0.2));
        assert!(
            !caps.iter().any(|p| f64::from(p.1) > lo && f64::from(p.1) < hi),
            "{ty}: no cap in the middle of the segment ({top}..{bottom})"
        );
        // b's upper cap at or above the stack's top
        assert!(
            caps.iter().any(|p| p.1 <= top + 1),
            "{ty}: a cap at the top of the stack"
        );
    }
}

#[test]
fn combo_charts_draw_error_bars_on_their_columns_and_their_line() {
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Other", "role": "Y2", "kind": "measure"}]);
    let rows = json!([["N", 50.0, 20.0], ["S", 40.0, 25.0], ["E", 30.0, 15.0]]);
    let errs = json!([{"column": 1, "upper": [60.0, 50.0, 40.0], "lower": [45.0, 35.0, 25.0]},
                      {"column": 2, "upper": [25.0, 30.0, 20.0], "lower": [15.0, 20.0, 10.0]}]);
    let lines = json!([{"kind": "error_bars", "column": 1, "color": "#FF00FF", "width": 3},
                       {"kind": "error_bars", "column": 2, "color": "#00FF00", "width": 3}]);
    let combo = |ty: &str, e: Option<Value>| {
        let mut d = data(cols.clone(), rows.clone());
        if let (Some(e), Some(o)) = (e, d.as_object_mut()) {
            o.insert("error_bars".into(), e);
        }
        snap(
            json!([{"name": "c", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
                     "data": d, "format": {"reference_lines": lines.clone()}}]),
        )
    };
    for ty in ["lineClusteredColumnComboChart", "lineStackedColumnComboChart"] {
        let img = render(&combo(ty, Some(errs.clone())));
        let plain = render(&combo(ty, None));
        assert!(pixels_of(&img, MAGENTA) > 60, "{ty}: the columns' error bars");
        assert!(pixels_of(&img, GREEN) > 60, "{ty}: the line's error bars");
        assert_eq!(
            pixels_of(&plain, MAGENTA) + pixels_of(&plain, GREEN),
            0,
            "{ty}: none without bounds"
        );
    }
}

#[test]
fn a_combo_line_with_a_legend_draws_its_error_bars() {
    // columns by legend (a, b), one line (Other) summed over the legend's rows: 20 + 30 = 50 in
    // N; its bounds summed too, 60-40, drawn as green caps
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Other", "role": "Y2", "kind": "measure"}]);
    let rows = json!([
        ["N", "a", 10.0, 20.0],
        ["N", "b", 15.0, 30.0],
        ["S", "a", 12.0, 10.0],
        ["S", "b", 8.0, 10.0]
    ]);
    let errs = json!([{"column": 3, "upper": [25.0, 35.0, 12.0, 12.0], "lower": [15.0, 25.0, 8.0, 8.0]}]);
    let lines = json!([{"kind": "error_bars", "column": 3, "color": "#00FF00", "bar": false, "width": 3}]);
    let combo = |e: Option<Value>| {
        let mut d = data(cols.clone(), rows.clone());
        if let (Some(e), Some(o)) = (e, d.as_object_mut()) {
            o.insert("error_bars".into(), e);
        }
        snap(
            json!([{"name": "c", "type": "lineClusteredColumnComboChart", "x": 0, "y": 0, "width": 600, "height": 330,
                     "data": d, "format": {"reference_lines": lines.clone(), "legend": {"show": false}}}]),
        )
    };
    let img = render(&combo(Some(errs.clone())));
    assert_eq!(pixels_of(&render(&combo(None)), GREEN), 0, "none without bounds");
    let caps = where_is(&img, GREEN);
    assert!(caps.len() > 20, "the line's caps are drawn ({})", caps.len());
    // N's caps (summed bounds 60 and 40, around the line's 50) are further apart than S's
    // (24 and 16, around 20): the left half's spread is wider than the right half's
    let spread = |lo: u32, hi: u32| {
        let ys: Vec<u32> = caps
            .iter()
            .filter(|p| p.0 >= lo && p.0 < hi)
            .map(|p| p.1)
            .collect();
        ys.iter().max().unwrap_or(&0) - ys.iter().min().unwrap_or(&0)
    };
    assert!(
        spread(0, 300) > spread(300, 600),
        "{} vs {}",
        spread(0, 300),
        spread(300, 600)
    );
    // a category where a row lacks its bound draws no cap there
    let partial = json!([{"column": 3, "upper": [25.0, null, 12.0, 12.0], "lower": [15.0, null, 8.0, 8.0]}]);
    let img = render(&combo(Some(partial)));
    assert!(where_is(&img, GREEN).iter().all(|p| p.0 >= 300), "no cap in N");
}

/// The rows of ink of colour `c` a column of pixels crosses, as `(top, bottom)`.
fn span(img: &PageImage, c: (u8, u8, u8)) -> (u32, u32) {
    let ys: Vec<u32> = where_is(img, c).iter().map(|p| p.1).collect();
    (
        ys.iter().min().copied().unwrap_or(0),
        ys.iter().max().copied().unwrap_or(0),
    )
}

#[test]
fn error_labels_sit_beyond_the_ends_of_each_bar() {
    let errs = json!([{"column": 1, "upper": [140.0, 90.0, 60.0, 20.0], "lower": [100.0, 60.0, 30.0, 0.0]}]);
    let line = |label: bool| {
        json!([{"kind": "error_bars", "axis": "y", "column": 1, "color": "#FF00FF", "width": 3,
                "data_label": label, "label_color": "#00FF00"}])
    };
    for ty in ["clusteredColumnChart", "clusteredBarChart", "lineChart"] {
        let plain = render(&chart(ty, line(false), Some(errs.clone())));
        let img = render(&chart(ty, line(true), Some(errs.clone())));
        assert_eq!(pixels_of(&plain, GREEN), 0, "{ty}: no label asked");
        let (text, bars) = (where_is(&img, GREEN), where_is(&img, MAGENTA));
        assert!(text.len() > 20, "{ty}: labels drawn ({})", text.len());
        if ty == "clusteredBarChart" {
            // the first bar's: one label left of its lower end, one right of its upper end
            let far = |v: &[(u32, u32)]| v.iter().map(|p| p.0).max().unwrap_or(0);
            assert!(
                far(&text) > far(&bars),
                "{ty}: a label right of the longest bar's end"
            );
        } else {
            assert!(
                span(&img, GREEN).0 < span(&img, MAGENTA).0,
                "{ty}: a label above the highest end"
            );
        }
    }
}

#[test]
fn error_bar_ends_take_the_shape_set() {
    let errs = json!([{"column": 1, "upper": [140.0, 90.0, 60.0, 20.0], "lower": [100.0, 60.0, 30.0, 0.0]}]);
    let ink = |shape: Value| {
        let l = json!([{"kind": "error_bars", "column": 1, "color": "#FF00FF", "bar": false, "width": 2,
                        "marker_shape": shape, "marker_size": 16}]);
        pixels_of(&render(&chart("lineChart", l, Some(errs.clone()))), MAGENTA)
    };
    // eight ends 16 px wide: a square holds more ink than a circle, a circle than a diamond, a
    // diamond than two crossed strokes, those than one dash
    let (square, circle, diamond, plus, dash) = (
        ink(json!("square")),
        ink(json!("circle")),
        ink(json!("diamond")),
        ink(json!("plus")),
        ink(json!("longDash")),
    );
    assert!(
        square > circle && circle > diamond && diamond > plus && plus > dash && dash > 0,
        "{square} {circle} {diamond} {plus} {dash}"
    );
    assert_eq!(ink(json!("none")), 0);
}

/// `days` with `more` data entries (`forecast`, `anomalies`, `analytics_limits`).
fn days_with(lines: Value, legend: bool, more: Value) -> Value {
    let mut s = days(lines, legend);
    let d = s["report"]["pages"][0]["visuals"][0]["data"]
        .as_object_mut()
        .unwrap();
    d.extend(more.as_object().unwrap().clone());
    s
}

fn note(img: &PageImage) -> String {
    img.visuals
        .first()
        .and_then(|v| v.note.clone())
        .unwrap_or_default()
}

#[test]
fn a_forecast_goes_on_after_the_line_inside_its_interval() {
    let lines = json!([{"kind": "forecast", "axis": "y", "column": 1, "color": "#FF00FF", "width": 3, "style": "solid"}]);
    let steps: Vec<Value> = (13..=18)
        .map(|x| json!({"at": x, "value": 150.0, "low": 120.0, "high": 180.0}))
        .collect();
    let fc =
        json!({"forecast": {"column": 1, "series": [{"from": {"at": 12, "value": 99.0}, "steps": steps}]}});
    let plain = render(&days(lines.clone(), false));
    let img = render(&days_with(lines.clone(), false, fc.clone()));
    assert_eq!(
        pixels_of(&plain, MAGENTA),
        0,
        "no forecast in the data, none drawn"
    );
    let at = where_is(&img, MAGENTA);
    assert!(at.len() > 100, "the forecast line is drawn ({})", at.len());
    // six points after twelve: the forecast takes the last third of the axis, past the line
    let left = at.iter().map(|p| p.0).min().unwrap();
    assert!(left > 300, "it starts after the last point ({left})");
    assert!(note(&img).contains("forecast") && note(&img).contains("BIcraft's own estimate"));
    // said not to be drawn: not drawn, and the note says why
    let mut no = fc.clone();
    no["analytics_limits"] = json!([{"code": "forecast_uneven"}]);
    let img = render(&days_with(lines.clone(), false, no));
    assert_eq!(pixels_of(&img, MAGENTA), 0);
    assert!(note(&img).contains("even steps"), "{}", note(&img));
    // hostile values do not crash
    for bad in [
        json!({"column": 1, "series": [{"from": {"at": "x", "value": 1}, "steps": 3}, 7]}),
        json!({"column": 1e30, "series": {}}),
        json!({"column": 1, "series": [{"from": {"at": 12, "value": 1e300}, "steps": [{"at": 1e300, "value": 1}]}]}),
        json!({"column": 1, "series": [{"from": {"at": 12, "value": 1}, "steps": [{"at": 1e14, "value": 1e18, "low": -1e18, "high": 1e18}]}]}),
    ] {
        render(&days_with(lines.clone(), false, json!({"forecast": bad})));
    }
}

#[test]
fn anomalies_come_from_the_data_when_it_gives_them() {
    // the data's estimate, made from more rows than those drawn, wins: here it flags day 2 only
    let lines = json!([{"kind": "anomaly_detection", "column": 1, "marker_color": "#FF00FF", "marker_size": 6, "band": false}]);
    let n = 12;
    let flags: Vec<bool> = (0..n).map(|i| i == 1).collect();
    let more = json!({"anomalies": {"column": 1, "expected": vec![100; n], "low": vec![90; n], "high": vec![110; n], "anomaly": flags}});
    let at = where_is(&render(&days_with(lines.clone(), false, more)), MAGENTA);
    assert!(
        !at.is_empty() && at.iter().all(|p| p.0 < 200),
        "day 2's marker alone"
    );
    // small multiples or a legend: said, and nothing drawn
    let img = render(&days_with(
        lines,
        false,
        json!({"analytics_limits": [{"code": "anomaly_multiples"}]}),
    ));
    assert_eq!(pixels_of(&img, MAGENTA), 0);
    assert!(note(&img).contains("small multiples") && !note(&img).contains("own estimate"));
}

#[test]
fn a_constant_x_line_is_drawn_at_its_value_on_a_number_axis() {
    let line = |x: f64| json!([{"kind": "constant", "axis": "x", "value": x, "color": "#FF00FF", "width": 3, "style": "solid", "transparency": 0}]);
    let middle = |ty: &str, x: f64| {
        let mut s = days(line(x), false);
        s["report"]["pages"][0]["visuals"][0]["type"] = json!(ty);
        let at = where_is(&render(&s), MAGENTA);
        (at.len(), mean(at.iter().map(|p| p.0)))
    };
    for ty in ["lineChart", "areaChart", "clusteredColumnChart"] {
        let (n, a) = middle(ty, 3.0);
        let (_, b) = middle(ty, 6.0);
        let (_, c) = middle(ty, 9.0);
        assert!(n > 100, "{ty}: drawn ({n})");
        // even steps along the axis
        assert!(a < b && ((b - a) - (c - b)).abs() < 2.0, "{ty}: {a} {b} {c}");
        // a value past the data widens the axis
        assert!(middle(ty, 20.0).0 > 100, "{ty}: past the last day");
    }
}

/// The lines are drawn at the values the data gives (`data.lines`), not at those of its points;
/// damaged entries are left out.
#[test]
fn the_lines_values_come_from_the_data_when_it_gives_them() {
    let height = |ty: &str, line: Value, given: Value| {
        let mut l = line;
        l["color"] = json!("#FF00FF");
        l["style"] = json!("solid");
        l["width"] = json!(3);
        l["transparency"] = json!(0);
        let mut s = chart(ty, json!([l]), None);
        s["report"]["pages"][0]["visuals"][0]["data"]["lines"] = given;
        let at = where_is(&render(&s), MAGENTA);
        assert!(!at.is_empty(), "{ty}: no line");
        mean(
            at.iter()
                .map(|p| if ty == "clusteredBarChart" { p.0 } else { p.1 }),
        )
    };
    let of = |v: Value| {
        json!([{"column": 1, "average": v, "percentiles": [[90.0, v]],
        "trend": {"order": {"at": 0, "value": v, "slope": 0}}}])
    };
    for ty in ["lineChart", "clusteredColumnChart", "clusteredBarChart"] {
        for line in [
            json!({"kind": "average", "column": 1}),
            json!({"kind": "percentile", "percentile": 90.0, "column": 1}),
            json!({"kind": "trend"}),
        ] {
            let at = |v: f64| height(ty, line.clone(), of(json!(v)));
            let (a, b, c) = (at(20.0), at(60.0), at(100.0));
            // even steps along the value axis
            assert!((b - a).abs() > 50.0, "{ty} {line}: {a} {b}");
            assert!(((b - a) - (c - b)).abs() < 3.0, "{ty} {line}: {a} {b} {c}");
            // an entry of another column, of a small multiple or damaged: the points' own value
            let own = height(ty, line.clone(), Value::Null);
            for bad in [
                json!([{"column": 7, "average": 20.0}]),
                json!([{"column": 1, "panel": "x", "average": 20.0}]),
                json!([{"column": 1, "average": "x", "percentiles": 3, "trend": {"order": {"at": 1e300}}}, 4]),
                json!({"column": 1}),
            ] {
                assert_eq!(height(ty, line.clone(), bad.clone()), own, "{ty} {line} {bad}");
            }
        }
    }
}

/// Rows as JSON cells.
struct Cells(Vec<Vec<Value>>);

impl lines::Rows for Cells {
    fn count(&self) -> usize {
        self.0.len()
    }

    fn cell(&self, row: usize, column: usize) -> lines::Cell<'_> {
        match &self.0[row][column] {
            Value::Number(n) => lines::Cell::Num(n.as_f64().unwrap()),
            Value::String(t) => lines::Cell::Text(t),
            _ => lines::Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        self.0[row][column].clone()
    }
}

/// The lines made from the rows (`lines::of_rows`) are drawn where those made from the chart's
/// points are: categories met several times and out of order, blanks, a legend, an axis with ends
/// and small multiples.
#[test]
fn lines_from_the_rows_are_those_of_the_points() {
    let rows: Vec<Vec<Value>> = (0..60)
        .map(|i| {
            let y = if i % 7 == 0 {
                Value::Null
            } else {
                json!(i * 37 % 53 - 9)
            };
            json!([i * 11 % 17, if i % 3 == 0 { "b" } else { "a" }, y])
                .as_array()
                .unwrap()
                .clone()
        })
        .collect();
    let refs = json!([{"kind": "average", "column": 2, "color": "#FF0000"},
        {"kind": "median", "column": 2, "color": "#00AA00"},
        {"kind": "percentile", "percentile": 80.0, "column": 2, "color": "#0000FF"},
        {"kind": "trend", "color": "#FF00FF"}]);
    let ends = json!({"min": 4, "max": 12});
    let cases = [
        ("Tooltips", json!({})),
        ("Series", json!({})),
        ("Series", json!({"x_axis": ends.clone()})),
        ("Tooltips", json!({"x_axis": ends})),
        (
            "Tooltips",
            json!({"x_axis": {"axis_type": "categorical", "min": 4}}),
        ),
        (
            "Rows",
            json!({"small_multiples": {"column": 1, "rows": 1, "columns": 2}}),
        ),
    ];
    for (role, more) in cases {
        let cols = json!([{"name": "N", "role": "Category", "kind": "column", "data_type": "int64"},
            {"name": "Kind", "role": role, "kind": "column", "data_type": "string"},
            {"name": "Total", "role": "Y", "kind": "measure"}]);
        let mut format = more.clone();
        format["reference_lines"] = refs.clone();
        let asked = lines::Asked::of(&format).unwrap();
        let given = lines::of_rows(&asked, cols.as_array().unwrap(), &[], &Cells(rows.clone())).unwrap();
        let draw = |given: Option<&Value>| {
            let mut d = data(cols.clone(), json!(rows));
            if let Some(g) = given {
                d["lines"] = g.clone();
            }
            render(&snap(
                json!([{"name": "c", "type": "lineChart", "x": 0, "y": 0, "width": 600,
                "height": 330, "data": d, "format": format}]),
            ))
            .png
        };
        assert!(draw(Some(&given)) == draw(None), "{role} {more}: {given}");
        // and those values are the ones drawn
        let mut moved = given.clone();
        for e in moved.as_array_mut().unwrap() {
            e["average"] = json!(e["average"].as_f64().unwrap() + 5.0);
        }
        assert!(draw(Some(&moved)) != draw(None), "{role} {more}: {moved}");
    }
}

#[test]
fn small_multiples_draw_each_panel_its_own_error_bars() {
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Shop", "role": "Rows", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["N", "a", 50.0],
        ["S", "a", 40.0],
        ["N", "b", 50.0],
        ["S", "b", 40.0]
    ]);
    // the rows of shop b alone have bounds
    let mut d = data(cols, rows);
    d["error_bars"] =
        json!([{"column": 2, "upper": [null, null, 90.0, 80.0], "lower": [null, null, 20.0, 10.0]}]);
    let s = snap(
        json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 330, "data": d,
                "format": {"small_multiples": {"column": 1, "rows": 1, "columns": 2},
                    "reference_lines": [{"kind": "error_bars", "column": 2, "color": "#FF00FF", "width": 3}]}}]),
    );
    let at = where_is(&render(&s), MAGENTA);
    assert!(at.len() > 100, "drawn ({})", at.len());
    assert!(at.iter().all(|p| p.0 > 290), "in shop b's panel alone");
}

#[test]
fn tooltips_give_the_bounds_in_the_format_set() {
    let errs = json!([{"column": 1, "upper": [140.0, 90.0, 60.0, 20.0], "lower": [90.0, 60.0, 30.0, 0.0]}]);
    let tip = |ty: &str, options: Value| -> Vec<(String, String)> {
        let mut l = json!({"kind": "error_bars", "column": 1});
        l.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        let fonts = FontBook::bundled_only();
        let opts = RenderOptions {
            system_fonts: false,
            hits: true,
            ..RenderOptions::default()
        };
        let s = chart(ty, json!([l]), Some(errs.clone()));
        let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts).unwrap();
        // North's point: 120, from 90 to 140
        img.hits
            .iter()
            .find(|h| h.tip.iter().any(|r| r.1 == "120"))
            .unwrap_or_else(|| panic!("{ty}: no tooltip"))
            .tip
            .iter()
            .filter(|r| r.0.contains("bound") || r.0.contains("range"))
            .cloned()
            .collect()
    };
    let rows = |a: &[(&str, &str)]| -> Vec<(String, String)> {
        a.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    };
    for ty in ["clusteredColumnChart", "lineChart"] {
        assert_eq!(
            tip(ty, json!({})),
            rows(&[("Upper bound", "140"), ("Lower bound", "90")]),
            "{ty}"
        );
        assert_eq!(
            tip(ty, json!({"tooltip_format": "range"})),
            rows(&[("Error range", "90 – 140")]),
            "{ty}"
        );
        // 30 below 120 is a quarter of it
        assert_eq!(
            tip(ty, json!({"tooltip_format": "relativePercentage"}))[1].1,
            "-25%",
            "{ty}"
        );
        assert!(tip(ty, json!({"tooltip": false})).is_empty(), "{ty}");
    }
}

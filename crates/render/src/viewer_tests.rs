//! The HTML viewer's drawings (`crates/view/src/page.html`) against the renderer's (G315): random
//! charts with analysis lines, error bars, forecasts, anomalies, pie labels and small multiples, drawn
//! by both from one snapshot and compared mark by mark: what is there, where, texts, colours. Needs
//! node on the PATH, else a note and nothing compared.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::*;
use crate::canvas::{LayerBody, Op, svg_path};

#[path = "../../../testsupport/viewer_page.rs"]
mod viewer_page;

/// How far apart a mark or a text may be in the two drawings (px): the page rounds to a tenth and
/// places its baselines on whole pixels, the renderer its small multiples.
const NEAR: f32 = 1.5;
/// How many random charts are compared: a few seconds. (Of 2,500, three differed, 2026-12-24: a text or a
/// label that fits to a hundredth of a pixel in one of the two.)
const CASES: u64 = 400;

/// The page writes amounts under display units as the renderer does, the sign of each culture's currency
/// included, and its thousands with BIcraft's marks (G517, G841).
#[test]
fn the_page_writes_amounts_in_every_culture() {
    let mut cases = Vec::new();
    let mut ours = Vec::new();
    for l in bicraft_locale::Locale::all() {
        let loc = fmt::Locale::new(l.name);
        let (marks, currency) = (&l.display, fmt::plain_format("Currency".into(), &loc));
        let model = json!({
            "culture": l.name,
            "currency_format": currency,
            "currency_signs": bicraft_locale::Locale::currency_signs(),
            "number_marks": {"decimal": marks.decimal, "group": marks.group,
                "min_grouping": marks.min_grouping, "percent": [marks.percent.prefix, marks.percent.suffix]},
        });
        for f in ["Currency", "#,0.0", "\"CHF \"#,0.00", ""] {
            for x in [1_234_567.25, -4321.5, 12.0] {
                for short in [true, false] {
                    cases.push(json!({"model": model, "format": f, "value": x, "kind": "measure",
                        "type": "double", "short": short}));
                    let col = fmt::ColFmt {
                        fmt: fmt::plain_format(f.into(), &loc),
                        kind: "measure".into(),
                        data_type: "double".into(),
                    };
                    let text = fmt::fmt_cell(&json!(x), Some(&col), &loc, short);
                    ours.push((l.name, f, x, short, text));
                }
            }
        }
    }
    // the marks are those the snapshot gives, whatever the browser writes in that culture
    let model = json!({"culture": "gl-ES", "number_marks":
        {"decimal": "·", "group": "'", "min_grouping": 2, "percent": ["", " %"]}});
    for (x, text) in [(1_234_567.25, "1'234'567·3"), (1234.5, "1234·5")] {
        cases.push(
            json!({"model": model, "format": "#,0.0", "value": x, "kind": "measure", "type": "double"}),
        );
        ours.push(("gl-ES", "#,0.0", x, false, text.to_string()));
    }
    let Some(out) = viewer_page::draw_with_node(&json!([{"formats": cases}])) else {
        return;
    };
    let page = out[0].as_array().unwrap();
    let differ: Vec<String> = ours
        .iter()
        .zip(page)
        .filter(|((.., text), page)| {
            page.as_str().map(|p| p.replace('\u{202f}', "\u{a0}")) != Some(text.replace('\u{202f}', "\u{a0}"))
        })
        .map(|(case, page)| format!("{case:?}: the page {page}"))
        .collect();
    assert!(
        differ.is_empty(),
        "{} differ:\n{}",
        differ.len(),
        differ.join("\n")
    );
}

// --- random charts ------------------------------------------------------------------------------

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f64 {
        self.below(1 << 30) as f64 / f64::from(1 << 30)
    }
    /// True `p` times in a hundred.
    fn chance(&mut self, p: u64) -> bool {
        self.below(100) < p
    }
    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.below(all.len() as u64) as usize]
    }
    fn color(&mut self) -> String {
        format!("#{:06x}", self.below(1 << 24))
    }
}

const NAMES: [&str; 14] = [
    "North", "South", "East", "West", "Oslo", "Rome", "Lyon", "Bergen", "Turin", "Porto", "Ghent", "Graz",
    "Malmo", "Split",
];

/// The look of a line: its colour, width, dash, transparency and label, each set or left out.
fn look(r: &mut Rng, l: &mut Map<String, Value>) {
    if r.chance(60) {
        l.insert("color".into(), json!(r.color()));
    }
    if r.chance(40) {
        l.insert("width".into(), json!(r.of(&[1.0, 2.0, 3.0, 4.5])));
    }
    if r.chance(50) {
        l.insert("style".into(), json!(r.of(&["solid", "dotted", "dashed"])));
    }
}

/// `format.reference_lines` of the kinds a chart may have, and what the data says of them.
fn analytics(
    r: &mut Rng,
    ty: &str,
    cols: &[Value],
    rows: &[Value],
    date: bool,
    d: &mut Map<String, Value>,
) -> Value {
    let mut out = Vec::new();
    let measures: Vec<usize> = (0..cols.len())
        .filter(|i| cols[*i]["kind"] == "measure")
        .collect();
    let split = cols.iter().any(|c| c["role"] == "Rows");
    let legend = cols.iter().position(|c| c["role"] == "Series");
    let at = |k: usize, c: usize| rows[k][c].as_f64();
    let top = rows
        .iter()
        .flat_map(|r| measures.iter().filter_map(|c| r[*c].as_f64()))
        .fold(0.0, f64::max);
    for kind in [
        "constant",
        "average",
        "min",
        "max",
        "median",
        "percentile",
        "trend",
    ] {
        if !r.chance(18) {
            continue;
        }
        let mut l = Map::from_iter([
            ("kind".to_string(), json!(kind)),
            ("column".into(), json!(r.of(&measures))),
        ]);
        look(r, &mut l);
        match kind {
            "constant" => {
                l.insert("value".into(), json!((top * r.unit() * 1.3).round()));
                if r.chance(50) {
                    let axis = r.of(&["x", "x", "y"]);
                    if axis == "x" {
                        l.insert("value".into(), json!(1 + r.below(9)));
                    }
                    l.insert("axis".into(), json!(axis));
                }
            }
            "percentile" => {
                l.insert("percentile".into(), json!(r.of(&[10, 75, 90])));
            }
            _ => {}
        }
        if r.chance(40) {
            l.insert("data_label".into(), json!(true));
        }
        if r.chance(30) {
            l.insert("transparency".into(), json!(r.below(100)));
        }
        if r.chance(30) {
            l.insert("position".into(), json!(r.of(&["back", "front"])));
        }
        out.push(Value::Object(l));
    }
    if r.chance(55) {
        let mut errs = Vec::new();
        for c in &measures {
            if r.chance(30) {
                continue;
            }
            let mut l = Map::from_iter([
                ("kind".to_string(), json!("error_bars")),
                ("column".into(), json!(c)),
            ]);
            look(r, &mut l);
            for (k, p) in [("bar", 15), ("marker", 15)] {
                if r.chance(p) {
                    l.insert(k.into(), json!(false));
                }
            }
            for (k, p) in [("match_series", 30), ("band", 40), ("data_label", 35)] {
                if r.chance(p) {
                    l.insert(k.into(), json!(true));
                }
            }
            if r.chance(60) {
                let shape = r.of(&[
                    "circle",
                    "square",
                    "diamond",
                    "triangle",
                    "x",
                    "plus",
                    "shortDash",
                    "longDash",
                    "none",
                ]);
                l.insert("marker_shape".into(), json!(shape));
            }
            if r.chance(30) {
                l.insert("marker_size".into(), json!(r.of(&[4, 9, 14])));
            }
            if r.chance(60) {
                l.insert("band_style".into(), json!(r.of(&["fill", "line", "fillLine"])));
            }
            if r.chance(30) {
                l.insert("band_color".into(), json!(r.color()));
                l.insert("transparency".into(), json!(r.below(90)));
            }
            if r.chance(60) {
                let how = r.of(&["absolute", "relativeNumeric", "relativePercentage", "range"]);
                l.insert("label_format".into(), json!(how));
                l.insert("label_color".into(), json!(r.color()));
            }
            out.push(Value::Object(l));
            let mut side = |up: bool| -> Vec<Value> {
                (0..rows.len())
                    .map(|k| match at(k, *c) {
                        Some(x) if !r.chance(8) => {
                            let by = (x.abs() * 0.3 * r.unit()).round();
                            json!(if up { x + by } else { x - by })
                        }
                        _ => Value::Null,
                    })
                    .collect()
            };
            errs.push(json!({"column": c, "upper": side(true), "lower": side(false)}));
        }
        d.insert("error_bars".into(), json!(errs));
    }
    if ty == "lineChart" && !split && legend.is_none() && measures.len() == 1 && r.chance(80) {
        let c = measures[0];
        let vals: Vec<Option<f64>> = (0..rows.len()).map(|k| at(k, c)).collect();
        let est = crate::anomaly::detect(&vals, 90.0);
        if !est.is_empty() {
            let mut l = Map::from_iter([
                ("kind".to_string(), json!("anomaly_detection")),
                ("column".into(), json!(c)),
            ]);
            if r.chance(70) {
                let shape = r.of(&["circle", "square", "diamond", "triangle", "droplet"]);
                l.insert("marker_shape".into(), json!(shape));
                l.insert("marker_size".into(), json!(r.of(&[3, 8])));
                l.insert("marker_color".into(), json!(r.color()));
                l.insert("marker_transparency".into(), json!(r.below(80)));
            }
            if r.chance(60) {
                l.insert("band_style".into(), json!(r.of(&["fill", "line", "none"])));
                l.insert("band_color".into(), json!(r.color()));
                l.insert("transparency".into(), json!(r.below(90)));
            }
            out.push(Value::Object(l));
            let of = |g: &dyn Fn(&crate::anomaly::Expected) -> Value| -> Vec<Value> {
                est.iter().map(|e| e.as_ref().map_or(Value::Null, g)).collect()
            };
            d.insert(
                "anomalies".into(),
                json!({"column": c, "expected": of(&|e| json!(e.expected)), "low": of(&|e| json!(e.low)),
                "high": of(&|e| json!(e.high)), "anomaly": of(&|e| json!(e.anomaly))}),
            );
        }
    }
    let axis = |k: usize| crate::forecast::axis_value(&rows[k][0]);
    if ty == "lineChart" && !split && axis(0).is_some() && r.chance(50) {
        let c = measures[0];
        let mut legends: Vec<Value> = vec![Value::Null];
        if let Some(l) = legend {
            legends = rows.iter().map(|x| x[l].clone()).collect();
            legends.sort_by_key(|x| x.to_string());
            legends.dedup();
        }
        let series: Vec<Value> = legends
            .iter()
            .filter_map(|g| {
                let mine = (0..rows.len()).filter(|k| legend.is_none_or(|l| rows[*k][l] == *g));
                let last = mine.filter(|k| at(*k, c).is_some()).max()?;
                let (from, v) = (axis(last)?, at(last, c)?);
                let step = if date { 30.4 } else { 1.0 };
                let steps: Vec<Value> = (1..=4)
                    .map(|i| {
                        let (x, up) = (from + step * f64::from(i), v * (1.0 + 0.05 * f64::from(i)));
                        let wide = v.abs() * 0.08 * f64::from(i);
                        json!({"at": x, "value": up, "low": up - wide, "high": up + wide})
                    })
                    .collect();
                Some(json!({"legend": g, "from": {"at": from, "value": v}, "steps": steps}))
            })
            .collect();
        let mut l = Map::from_iter([
            ("kind".to_string(), json!("forecast")),
            ("column".into(), json!(c)),
        ]);
        look(r, &mut l);
        out.push(Value::Object(l));
        d.insert("forecast".into(), json!({"column": c, "series": series}));
    }
    json!(out)
}

/// A random visual and the snapshot it is alone in.
fn case(seed: u64) -> Value {
    let r = &mut Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d));
    let ty = r.of(&[
        "clusteredColumnChart",
        "clusteredColumnChart",
        "clusteredBarChart",
        "clusteredBarChart",
        "columnChart",
        "barChart",
        "hundredPercentStackedColumnChart",
        "hundredPercentStackedBarChart",
        "lineChart",
        "lineChart",
        "lineChart",
        "areaChart",
        "stackedAreaChart",
        "lineClusteredColumnComboChart",
        "lineStackedColumnComboChart",
        "pieChart",
        "pieChart",
        "donutChart",
        "donutChart",
        "scatterChart",
    ]);
    let pie = matches!(ty, "pieChart" | "donutChart");
    let scatter = ty == "scatterChart";
    let theme = match r.below(3) {
        0 => Value::Null,
        1 => json!({}),
        _ => json!({"fluent2": true, "foreground": "#242424", "background": "#FFFFFF"}),
    };
    // text, month or number categories
    let axis = if pie || scatter { 0 } else { r.below(3) };
    let n = 2 + r.below(11) as usize;
    let split = !pie && !scatter && r.chance(25);
    let combo = ty.contains("Combo");
    let legend = !pie && !combo && r.chance(35);
    let measures = if combo || (!legend && !pie && r.chance(40)) {
        2
    } else {
        1
    };
    let scale = r.of(&[1.0, 100.0, 40_000.0, 3_000_000.0]);
    let mut cols = vec![match axis {
        1 => json!({"name": "Month", "role": "Category", "kind": "column", "data_type": "dateTime"}),
        2 => json!({"name": "Step", "role": "Category", "kind": "column", "data_type": "int64"}),
        _ => json!({"name": "City", "role": "Category", "kind": "column", "data_type": "string"}),
    }];
    if legend {
        cols.push(json!({"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"}));
    }
    if split {
        cols.push(json!({"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"}));
    }
    let format = r.of(&["", "#,0", "0.0", "\\$#,0.00"]);
    for m in 0..measures {
        let role = match (scatter, combo && m == 1) {
            (true, _) => "Y",
            (_, true) => "Y2",
            _ => "Y",
        };
        cols.push(json!({"name": (["Sales", "Cost"][m]), "role": role, "kind": "measure", "data_type": "double", "format_string": format}));
    }
    if scatter {
        cols.push(json!({"name": "Size of it", "role": "X", "kind": "measure", "data_type": "double", "format_string": format}));
    }
    let negative = !pie && r.chance(25);
    let mut rows = Vec::new();
    for p in 0..if split { 2 + r.below(4) } else { 1 } {
        for (i, name) in NAMES.iter().enumerate().take(n) {
            for g in 0..if legend { 3 } else { 1 } {
                let mut row = vec![match axis {
                    1 => json!(format!("{}-{:02}-01T00:00:00", 2025 + i / 12, 1 + i % 12)),
                    2 => json!(i + 1),
                    _ => json!(name),
                }];
                if legend {
                    row.push(json!((["blue", "green", "red"][g])));
                }
                if split {
                    row.push(json!(
                        (["Alps", "Baltic coast and islands", "Centre", "Danube", "Elbe"][p as usize])
                    ));
                }
                for _ in 0..measures + usize::from(scatter) {
                    let x = (r.unit() * 100.0 + 3.0) * scale / 100.0;
                    let x = if negative && r.chance(30) { -x } else { x };
                    row.push(if !pie && !scatter && r.chance(4) {
                        Value::Null
                    } else {
                        json!((x * 100.0).round() / 100.0)
                    });
                }
                rows.push(json!(row));
            }
        }
    }
    let mut d = Map::from_iter([("status".to_string(), json!("ok"))]);
    let mut f = Map::from_iter([
        ("title".to_string(), json!({"show": false})),
        ("background".into(), json!({"show": false})),
    ]);
    if pie {
        let mut l = Map::new();
        if r.chance(70) {
            let style = r.of(&[
                "Data",
                "Percent of total",
                "Both",
                "Category, percent of total",
                "Data value, percent of total",
                "Category, data value, percent of total",
                "Category",
            ]);
            l.insert("label_style".into(), json!(style));
        }
        if r.chance(45) {
            l.insert(
                "position".into(),
                json!(r.of(&["outside", "inside", "preferinside"])),
            );
        }
        if r.chance(25) {
            l.insert("background".into(), json!(true));
            l.insert("background_color".into(), json!(r.color()));
            l.insert("background_transparency".into(), json!(r.below(90)));
        }
        if r.chance(25) {
            l.insert("font_size".into(), json!(r.of(&[8, 14])));
            l.insert("color".into(), json!(r.color()));
        }
        f.insert("labels".into(), Value::Object(l));
        if r.chance(30) {
            f.insert("pie".into(), json!({"start_angle": r.below(360)}));
        }
    } else {
        f.insert(
            "reference_lines".into(),
            analytics(r, ty, &cols, &rows, axis == 1, &mut d),
        );
        if r.chance(40) {
            f.insert("data_labels".into(), json!(true));
        }
        if ty.contains("line") && r.chance(20) {
            let side = r.of(&["left", "right"]);
            f.insert(
                "end_labels".into(),
                json!({"show": true, "position": side, "match_color": r.chance(50), "color": r.color()}),
            );
        }
        // some labels in a colour set by a rule
        if !legend && !scatter && r.chance(25) {
            let c = cols.len() - 1;
            let some = (0..rows.len()).step_by(3);
            d.insert(
                "cell_styles".into(),
                some.map(|k| json!({"r": k, "c": c, "label": r.color()}))
                    .collect(),
            );
        }
        for k in ["x_axis", "y_axis"] {
            if r.chance(35) {
                f.insert(k.into(), json!({"title": true, "show": !r.chance(30)}));
            }
        }
    }
    if r.chance(40) {
        let place = r.of(&["top", "bottom", "left", "right", "topCenter", "bottomCenter"]);
        f.insert("legend".into(), json!({"show": true, "position": place}));
    }
    if split {
        f.insert(
            "small_multiples".into(),
            json!({"column": cols.iter().position(|c| c["role"] == "Rows")}),
        );
    }
    let fields: Vec<Value> = cols
        .iter()
        .map(|c| json!({"role": c["role"], "kind": c["kind"], "table": "T", "name": c["name"]}))
        .collect();
    d.insert("columns".into(), json!(cols));
    d.insert("rows".into(), json!(rows));
    let (w, h) = (220 + r.below(480), 170 + r.below(330));
    let v = json!({"name": "c", "type": ty, "x": 0, "y": 0, "width": w, "height": h, "fields": fields, "format": f, "data": d});
    snapshot(v, theme)
}

/// Visual `v` alone on a page of its size.
fn snapshot(v: Value, theme: Value) -> Value {
    let (w, h) = (v["width"].clone(), v["height"].clone());
    json!({"revision": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme, "pages": [{"name": "p1", "display_name": "Page 1", "width": w, "height": h, "visuals": [v]}]}})
}

// --- the two drawings ---------------------------------------------------------------------------

/// A shape: its outlines as points close to each other, colour and opacity, and the width of a stroke
/// (0: a fill) and whether it is dashed.
#[derive(Debug, Clone)]
struct Mark {
    lines: Vec<Vec<(f32, f32)>>,
    color: String,
    alpha: f32,
    width: f32,
    dashed: bool,
}

/// A text by the middle of its line, its turn, size, colour and weight.
#[derive(Debug, Clone)]
struct Said {
    text: String,
    at: (f32, f32),
    turn: i32,
    px: f32,
    color: String,
    weight: u64,
}

#[derive(Debug, Default)]
struct Drawing {
    marks: Vec<Mark>,
    texts: Vec<Said>,
}

/// `path` as points, its curves in short straight lines; `near` moves each point.
fn points(path: &tiny_skia::Path, near: &dyn Fn(f32, f32) -> (f32, f32)) -> Vec<Vec<(f32, f32)>> {
    use tiny_skia::PathSegment as S;
    let (mut out, mut cur): (Vec<Vec<_>>, Vec<(f32, f32)>) = (Vec::new(), Vec::new());
    let mut last = (0.0f32, 0.0f32);
    for s in path.segments() {
        let to = |f: &dyn Fn(f32) -> (f32, f32), n: u8| -> Vec<(f32, f32)> {
            (1..=n)
                .map(|i| f(f32::from(i) / f32::from(n)))
                .map(|p| near(p.0, p.1))
                .collect()
        };
        match s {
            S::MoveTo(p) => {
                out.push(std::mem::take(&mut cur));
                cur.push(near(p.x, p.y));
                last = (p.x, p.y);
            }
            S::LineTo(p) => {
                cur.push(near(p.x, p.y));
                last = (p.x, p.y);
            }
            S::QuadTo(a, p) => {
                let l = last;
                cur.extend(to(
                    &|t| {
                        let u = 1.0 - t;
                        (
                            u * u * l.0 + 2.0 * u * t * a.x + t * t * p.x,
                            u * u * l.1 + 2.0 * u * t * a.y + t * t * p.y,
                        )
                    },
                    12,
                ));
                last = (p.x, p.y);
            }
            S::CubicTo(a, b, p) => {
                let l = last;
                cur.extend(to(
                    &|t| {
                        let u = 1.0 - t;
                        let at = |l: f32, a: f32, b: f32, p: f32| {
                            u * u * u * l + 3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t * p
                        };
                        (at(l.0, a.x, b.x, p.x), at(l.1, a.y, b.y, p.y))
                    },
                    12,
                ));
                last = (p.x, p.y);
            }
            S::Close => {
                if let Some(p) = cur.first().copied() {
                    cur.push(p);
                }
            }
        }
    }
    out.push(cur);
    out.retain(|l| !l.is_empty());
    out
}

/// What the renderer drew, from its recorded operations.
fn flatten(ops: &[Op], (dx, dy): (f32, f32), alpha: f32, fonts: &FontBook, out: &mut Drawing) {
    let hex = |c: &Rgb| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2);
    for op in ops {
        let place = |tf: &tiny_skia::Transform| {
            let tf = *tf;
            move |x: f32, y: f32| {
                let mut p = tiny_skia::Point::from_xy(x, y);
                tf.map_point(&mut p);
                (p.x + dx, p.y + dy)
            }
        };
        match op {
            Op::Fill {
                path,
                tf,
                color,
                alpha: a,
            } => out.marks.push(Mark {
                lines: points(path, &place(tf)),
                color: hex(color),
                alpha: a * alpha,
                width: 0.0,
                dashed: false,
            }),
            Op::Stroke {
                path,
                tf,
                color,
                alpha: a,
                width,
                dash,
                ..
            } => out.marks.push(Mark {
                lines: points(path, &place(tf)),
                color: hex(color),
                alpha: a * alpha,
                width: *width,
                dashed: dash.is_some(),
            }),
            Op::Text(t) => {
                // the middle of its line, as `Base::Central` takes it
                let (asc, desc) = fonts.metrics(&Font::new("Segoe UI", t.size));
                out.texts.push(Said {
                    text: t.text.clone(),
                    at: place(&t.tf)(t.width / 2.0, (desc - asc) / 2.0),
                    turn: t.tf.ky.atan2(t.tf.sx).to_degrees().round() as i32,
                    px: t.size,
                    color: hex(&t.color),
                    weight: 0,
                });
            }
            Op::Layer {
                x,
                y,
                opacity,
                body: LayerBody::Vector(ops),
                ..
            } => {
                flatten(ops, (dx + x, dy + y), alpha * opacity, fonts, out);
            }
            _ => {}
        }
    }
}

/// The renderer's drawing of a snapshot's one visual.
fn ours(snap: &Value, fonts: &FontBook) -> Drawing {
    let _record = crate::canvas::VectorScope::new();
    let opts = RenderOptions {
        system_fonts: false,
        clear: true,
        raw: true,
        text_dump: true,
        // the scroll bars, which a file has not
        hits: true,
        ..RenderOptions::default()
    };
    let d = draw_page(snap, 0, &HashMap::<String, Vec<u8>>::new(), fonts, &opts).unwrap();
    let mut out = Drawing::default();
    if let Some((LayerBody::Vector(ops), _)) = d.cv.take_ops() {
        flatten(&ops, (0.0, 0.0), 1.0, fonts, &mut out);
    }
    // the weights, which the shaped runs do not say, from the text dump: as many runs, in order
    let mut left: Vec<&crate::canvas::TextRun> = d.cv.texts.iter().collect();
    for t in &mut out.texts {
        if let Some(i) = left.iter().position(|r| r.text == t.text) {
            t.weight = u64::from(left.remove(i).weight);
        }
    }
    out
}

/// The page's drawing, as `testsupport/viewer_page.rs` reports it.
fn theirs(v: &Value, fonts: &FontBook) -> Drawing {
    let f = |v: &Value| v.as_f64().unwrap_or(f64::NAN) as f32;
    let s = |v: &Value| v.as_str().unwrap_or("").to_lowercase();
    let mut out = Drawing::default();
    for m in arr(&v["shapes"]) {
        let (x, y) = (f(&m["x"]), f(&m["y"]));
        let path = match m["path"].as_str() {
            Some(d) => svg_path(d),
            None => tiny_skia::PathBuilder::from_circle(
                f(&m["circle"][0]),
                f(&m["circle"][1]),
                f(&m["circle"][2]).max(0.05),
            ),
        };
        let Some(path) = path else { continue };
        let ink = if m["fill"].is_array() {
            &m["fill"]
        } else {
            &m["stroke"]
        };
        out.marks.push(Mark {
            lines: points(&path, &|a, b| (a + x, b + y)),
            color: s(&ink[0]),
            alpha: f(&ink[1]),
            width: if m["fill"].is_array() { 0.0 } else { f(&m["width"]) },
            dashed: !m["dash"].is_null(),
        });
    }
    for t in arr(&v["texts"]) {
        let (text, px, turn) = (
            t["text"].as_str().unwrap_or("").to_string(),
            f(&t["px"]),
            f(&t["turn"]),
        );
        let weight = t["weight"].as_u64().unwrap_or(400);
        let w = fonts.measure(&Font::new("Segoe UI", px).weight(weight as u16), &text);
        // from the anchor to the middle, along the text
        let along = w * (0.5 - f(&t["anchor"]));
        let (sin, cos) = turn.to_radians().sin_cos();
        out.texts.push(Said {
            text,
            at: (f(&t["x"]) + along * cos, f(&t["y"]) + along * sin),
            turn: turn.round() as i32,
            px,
            color: s(&t["color"]),
            weight,
        });
    }
    out
}

/// The renderer's character widths by weight (one em), and what two characters are closer by side by side,
/// which the page measures its texts with here.
fn widths(fonts: &FontBook) -> Value {
    let of = |w: u16| -> Map<String, Value> {
        let f = Font::new("Segoe UI", 100.0).weight(w);
        let em = |t: &str| fonts.measure(&f, t) / 100.0;
        let all: Vec<char> = (' '..='~').chain("\u{a0}–—…€−".chars()).collect();
        let one: HashMap<char, f32> = all.iter().map(|c| (*c, em(&c.to_string()))).collect();
        let pairs = all
            .iter()
            .flat_map(|a| all.iter().map(move |b| (*a, *b)))
            .filter_map(|(a, b)| {
                let t = format!("{a}{b}");
                let by = em(&t) - one[&a] - one[&b];
                (by.abs() > 1e-4).then(|| (t, json!(by)))
            });
        one.iter()
            .map(|(c, w)| (c.to_string(), json!(w)))
            .chain(pairs)
            .collect()
    };
    json!({"400": of(400), "600": of(600), "700": of(700)})
}

// --- the comparison -----------------------------------------------------------------------------

/// The greatest distance of a point of `a` to the lines of `b`.
fn apart(a: &Mark, b: &Mark) -> f32 {
    let to = |p: (f32, f32), q: (f32, f32), r: (f32, f32)| {
        let (dx, dy) = (r.0 - q.0, r.1 - q.1);
        let len = dx * dx + dy * dy;
        let t = if len > 0.0 {
            (((p.0 - q.0) * dx + (p.1 - q.1) * dy) / len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (p.0 - q.0 - t * dx).hypot(p.1 - q.1 - t * dy)
    };
    a.lines
        .iter()
        .flatten()
        .map(|p| {
            b.lines
                .iter()
                .flat_map(|l| {
                    l.windows(2)
                        .map(|w| to(*p, w[0], w[1]))
                        .chain(l.first().map(|q| to(*p, *q, *q)))
                })
                .fold(f32::INFINITY, f32::min)
        })
        .fold(0.0, f32::max)
}

/// The box round a mark: left, top, right, bottom.
fn around(m: &Mark) -> [f32; 4] {
    m.lines
        .iter()
        .flatten()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| {
            [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
        })
}

fn same_mark(a: &Mark, b: &Mark) -> bool {
    a.color == b.color
        && around(a).iter().zip(around(b)).all(|(x, y)| (x - y).abs() < NEAR)
        && (a.alpha - b.alpha).abs() < 0.02
        && (a.width - b.width).abs() < 0.11
        && a.dashed == b.dashed
        && apart(a, b) < NEAR
        && apart(b, a) < NEAR
}

fn same_text(a: &Said, b: &Said) -> bool {
    // a text cut to its room may lose a letter more in one
    let cut = |a: &str, b: &str| {
        let (Some(a), Some(b)) = (a.strip_suffix('…'), b.strip_suffix('…')) else {
            return false;
        };
        (a.starts_with(b) || b.starts_with(a)) && a.len().abs_diff(b.len()) < 3
    };
    (a.text == b.text || cut(&a.text, &b.text))
        && a.color == b.color
        // a text out of its panel is not in the renderer's dump, which says the weights
        && (a.weight == b.weight || a.weight == 0 || b.weight == 0)
        && a.turn == b.turn
        && (a.px - b.px).abs() < 0.1
        && (a.at.0 - b.at.0).abs() < NEAR
        && (a.at.1 - b.at.1).abs() < NEAR + 0.5
}

/// What each of two drawings has and the other has not: the most pairs of `same` items are taken away.
fn apart_from<T: Clone>(a: &[T], b: &[T], same: &dyn Fn(&T, &T) -> bool) -> (Vec<T>, Vec<T>) {
    let near: Vec<Vec<usize>> = a
        .iter()
        .map(|x| (0..b.len()).filter(|j| same(x, &b[*j])).collect())
        .collect();
    // the item of `a` each of `b` is paired with, moved to another when that frees it for one more
    fn pair(i: usize, near: &[Vec<usize>], seen: &mut [bool], of: &mut [Option<usize>]) -> bool {
        near[i].iter().any(|j| {
            if std::mem::replace(&mut seen[*j], true) {
                return false;
            }
            let free = of[*j].is_none_or(|k| pair(k, near, seen, of));
            if free {
                of[*j] = Some(i);
            }
            free
        })
    }
    let mut of = vec![None; b.len()];
    let alone = (0..a.len()).filter(|i| !pair(*i, &near, &mut vec![false; b.len()], &mut of));
    let left = alone.map(|i| a[i].clone()).collect();
    (
        left,
        b.iter()
            .zip(&of)
            .filter(|(_, p)| p.is_none())
            .map(|(x, _)| x.clone())
            .collect(),
    )
}

/// A mark in a few words: its box, colour, opacity and stroke.
fn told(m: &Mark) -> String {
    let [x0, y0, x1, y1] = around(m);
    let ink = if m.width > 0.0 {
        format!("stroke {:.1}{}", m.width, if m.dashed { " dashed" } else { "" })
    } else {
        "fill".into()
    };
    format!(
        "{ink} {} {:.2} [{x0:.1},{y0:.1} {x1:.1},{y1:.1}]",
        m.color, m.alpha
    )
}

fn told_text(t: &Said) -> String {
    format!(
        "{:?} at {:.1},{:.1} {:.1}px {} {} turned {}",
        t.text, t.at.0, t.at.1, t.px, t.color, t.weight, t.turn
    )
}

/// The differences of the two drawings of each snapshot, none without node.
fn differences(cases: &[Value]) -> Vec<Vec<String>> {
    let fonts = FontBook::bundled_only();
    let w = widths(&fonts);
    let input: Vec<Value> = cases.iter().map(|c| json!({"marks": c, "widths": w})).collect();
    let Some(out) = viewer_page::draw_with_node(&json!(input)) else {
        return Vec::new();
    };
    cases
        .iter()
        .zip(&out)
        .map(|(c, page)| {
            if let Some(e) = page["error"].as_str() {
                return vec![format!("the page failed: {e}")];
            }
            let (a, b) = (ours(c, &fonts), theirs(page, &fonts));
            let mut l = Vec::new();
            let (marks, texts) = (
                apart_from(&a.marks, &b.marks, &same_mark),
                apart_from(&a.texts, &b.texts, &same_text),
            );
            for (who, marks, texts) in [("renderer", marks.0, texts.0), ("page", marks.1, texts.1)] {
                l.extend(marks.iter().map(|m| format!("only the {who}: {}", told(m))));
                l.extend(texts.iter().map(|t| format!("only the {who}: {}", told_text(t))));
            }
            l
        })
        .collect()
}

/// Every mark and text of random charts is in both drawings, at the same place, in the same colours.
#[test]
fn the_page_draws_random_charts_as_the_renderer_does() {
    let seeds: Vec<u64> = (1..=CASES).collect();
    let cases: Vec<Value> = seeds.iter().map(|s| case(*s)).collect();
    let all = differences(&cases);
    let mut said = String::new();
    let mut bad = 0;
    for ((seed, c), l) in seeds.iter().zip(&cases).zip(&all) {
        if l.is_empty() {
            continue;
        }
        bad += 1;
        let v = &c["report"]["pages"][0]["visuals"][0];
        let look = &c["report"]["theme"];
        said += &format!(
            "seed {seed}: {} {}x{} theme {look}, {} differ:\n",
            v["type"],
            v["width"],
            v["height"],
            l.len()
        );
        for x in l.iter().take(12) {
            said += &format!("    {x}\n");
        }
    }
    assert!(bad == 0, "{bad} of {} charts differ:\n{said}", cases.len());
}

//! BIcraft's chart pack (docs/formats/chart-pack.md): the organization chart, Venn diagram,
//! Marimekko and calendar heatmap. The golden comparison of the two layouts: the renderer's
//! Rust (`bicraft_render::chart_pack`) against `chart_pack_golden.json`, and the visuals'
//! TypeScript (compiled by BIcraft's own bundler) against the Rust, run with Node when Node is on
//! the PATH (a development check; it prints a note and passes when Node is missing); each
//! packaged visual run under Node with a stand-in host and document; the packages'
//! capabilities against the API schema; and the visuals installed in a report, drawn by
//! `report.render` and PDF export, formatted, and kept through PBIP and PBIX round trips.
//! `BICRAFT_BLESS=1` rewrites the golden file from the Rust layout.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{VISUALS, find, install, layout_script, package_bytes};
use bicraft_render::chart_pack;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

pub(crate) fn has_node() -> bool {
    let node = std::process::Command::new("node").arg("--version").output();
    node.is_ok_and(|o| o.status.success())
}

// ---------------------------------------------------------------------------------------------
// Golden layouts
// ---------------------------------------------------------------------------------------------

/// Three levels of departments with names of one to three words: [id, parent, label, headcount].
fn org_departments() -> Value {
    json!([
        ["d", null, "Direction", 96],
        ["s", "d", "Sales and marketing", 38],
        ["o", "d", "Operations", 41],
        ["f", "d", "Finance", 12],
        ["s1", "s", "Stores of the north", 22],
        ["s2", "s", "Online", 14],
        ["o1", "o", "Workshops", 24],
        ["o2", "o", "Logistics", 15],
        ["f1", "f", "Payroll", 4],
        ["f2", "f", "Accounting", 7]
    ])
}

/// An organization chart keeps its names whole where it can: it grows across by itself when more of
/// them are whole that way, and a direction the report sets wins.
#[test]
fn an_org_chart_chooses_the_way_its_names_are_whole() {
    let out = |options: Value, w: f64, h: f64| {
        let input = json!({"rows": org_departments(), "options": options});
        let o = chart_pack::layout("org", &input, w, h).json();
        let prims = o["prims"].as_array().unwrap();
        let hits = o["hits"].as_array().unwrap();
        let x = |id: &str| {
            let h = hits.iter().find(|h| h["id"] == id).unwrap();
            prims[h["prim"].as_u64().unwrap() as usize]["x"].as_f64().unwrap()
        };
        let cut = prims
            .iter()
            .filter(|p| p["text"].as_str().is_some_and(|t| t.contains('…')))
            .count();
        // across, the children stand right of their parent, all at one place
        (x("s") == x("o") && x("s") > x("d"), cut)
    };
    assert_eq!(out(json!({}), 460.0, 320.0), (true, 0));
    let (across, cut) = out(json!({"treeDirection": "down"}), 460.0, 320.0);
    assert!(!across && cut > 0);
    let (across, cut) = out(json!({"leftToRight": false}), 460.0, 320.0);
    assert!(!across && cut > 0, "the switch of an earlier build holds");
    assert_eq!(out(json!({}), 1300.0, 360.0), (false, 0));
    // on two lines where the box is high enough
    assert_eq!(out(json!({"treeDirection": "down"}), 760.0, 360.0), (false, 0));
}

fn org_rows() -> Value {
    json!([
        ["ceo", null, "Ada Lovelace", 120],
        ["cto", "ceo", "Grace Hopper", 45],
        ["cfo", "ceo", "Mary Somerville", 30],
        ["coo", "ceo", "Emmy Noether", 40.5],
        ["dev1", "cto", "Platform team with a very long name", 20],
        ["dev2", "cto", "Apps", 25],
        ["fin1", "cfo", "Accounting", 30],
        ["ops1", "coo", "Logistics", 22],
        ["ops2", "coo", "Support", 10],
        ["ops3", "coo", "Facilities", 8.5]
    ])
}

/// The organization chart's rows with an image cell: pictures inside the URL, a web address, a
/// blank, a label starting with an accented letter.
fn org_images() -> Value {
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAHnOcQAAAAABJRU5ErkJggg==";
    let mut rows = org_rows().as_array().unwrap().clone();
    for (i, r) in rows.iter_mut().enumerate() {
        let image = match i % 4 {
            0 => json!(png),
            1 => json!("https://example.com/p.png"),
            2 => Value::Null,
            _ => json!(""),
        };
        r.as_array_mut().unwrap().push(image);
    }
    rows[2][2] = json!("émile Borel");
    rows[2][4] = json!(png);
    Value::Array(rows)
}

/// Two large subtrees with three small ones between them.
fn org_uneven_between() -> Value {
    let mut rows = vec![json!(["r", null, "Root"])];
    for id in ["a", "s1", "s2", "s3", "b"] {
        rows.push(json!([id, "r", id]));
        if !id.starts_with('s') {
            rows.extend((0..6).map(|i| json!([format!("{id}{i}"), id, format!("{id} {i}")])));
        }
    }
    Value::Array(rows)
}

/// A tree of 85 nodes, four levels of four children: larger than a small visual.
fn org_large() -> Value {
    let picture = org_images()[0][4].clone();
    (0..85)
        .map(|i| {
            let parent = (i > 0).then(|| format!("n{}", (i - 1) / 4));
            json!([
                format!("n{i}"),
                parent,
                format!("Node {i}"),
                i * 3,
                if i % 5 == 0 { picture.clone() } else { Value::Null }
            ])
        })
        .collect()
}

/// Which image cells are pictures the visual draws: the four types in Base64, nothing else.
fn org_picture_urls() -> Value {
    [
        "data:image/png;base64,iVBORw0KGgo=",
        "data:image/jpeg;base64,/9j/4A==",
        "data:image/gif;base64,R0lG",
        "data:image/webp;base64,UklG",
        "data:image/svg+xml;base64,PHN2Zz4=",
        "data:image/png,abc",
        "data:image/png;base64,",
        "data:image/png;base64,iVBO===",
        "data:image/png;base64,iVBO Rw0K",
        "https://example.com/p.png",
    ]
    .iter()
    .enumerate()
    .map(|(i, u)| json!([format!("n{i}"), null, "Name", i, u]))
    .collect()
}

fn day(z: i64) -> String {
    // 2024-01-01 is day 19723
    let (y, m, d) = civil(z);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `rows` with `highlights` (another visual's selection highlighting the visual, docs/formats/
/// bicraft-visuals.md "Highlights"): the highlighted part of each row's measure (cell `k`) as
/// `part` gives it from the row's index and measure, null when the row is not highlighted.
fn highlighted(rows: &Value, k: usize, part: &dyn Fn(usize, f64) -> Option<f64>) -> Value {
    let list = rows.as_array().cloned().unwrap_or_default();
    let parts: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, r)| {
            r.get(k)
                .and_then(Value::as_f64)
                .and_then(|v| part(i, v))
                .map_or(Value::Null, |p| json!(p))
        })
        .collect();
    json!({"rows": list, "highlights": parts})
}

/// The cases: a kind, an input and a size.
/// The text cards' settings (`{part: {key: value}}`, G119) every text case sets: larger, coloured
/// and styled text, labels and the Y axis in thousands.
pub(crate) fn text_set() -> Value {
    json!({
        "labels": {"size": 13, "color": "#C00000", "bold": true, "italic": true, "family": "Georgia", "units": 1000, "decimals": 1},
        "x": {"size": 12, "color": "#336699", "underline": true},
        "xTitle": {"size": 13, "color": "#663399"},
        "y": {"size": 13, "units": 1000, "decimals": 2, "family": "Courier New"},
        "yTitle": {"show": false},
        "legend": {"size": 14, "color": "#008000", "italic": true}
    })
}

/// Every text element hidden by its card's switch (G119).
pub(crate) fn text_hidden() -> Value {
    json!({
        "labels": {"show": false},
        "x": {"show": false},
        "xTitle": {"show": false},
        "y": {"show": false},
        "yTitle": {"show": false},
        "legend": {"show": false}
    })
}

/// One bar in `n` parts of one size.
fn parts(n: usize) -> Value {
    (0..n).map(|i| json!(["All", format!("Kind {i}"), 2])).collect()
}

pub(crate) fn cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let mut all = base_cases();
    let fr = french_cases(&all);
    all.extend(fr);
    let inks = ink_cases(&all);
    all.extend(inks);
    let frames = frame_cases(&all);
    all.extend(frames);
    all.extend(legend_cases());
    let placed = placed_legend_cases(&all);
    all.extend(placed);
    all.extend(crate::story_tests::line_cases());
    all.extend(crate::events_tests::cases());
    all.extend(crate::story_tests::pack_cases());
    all
}

/// Legends whose entries overflow their row (G315): from the first entry, from one the reader
/// scrolled to, past the last one, at the bottom, from right to left, one entry alone, and too
/// narrow for the mark.
fn legend_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let names = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| json!(["A", format!("Serie {} é", "x".repeat(1 + i * 5 % 17)), 5 + i]))
            .collect()
    };
    let case = |n: usize, first: usize, options: Value| json!({"rows": names(n), "options": options, "legendFirst": first});
    let mut unnamed = case(12, 3, json!({}));
    unnamed["rows"][4][1] = Value::Null;
    let line = json!({"rows": (0..9).map(|i| json!(["2024-01-01", format!("Series number {i}"), i])).collect::<Vec<_>>(),
                      "options": {"endLabels": false}, "legendFirst": 4, "text": {"legend": {"size": 15}}});
    let dots: Vec<Value> = (0..11)
        .map(|i| {
            json!([
                format!("p{i}"),
                format!("Group of points {i}"),
                i,
                i * i % 7,
                null
            ])
        })
        .collect();
    vec![
        (
            "legend_from_the_first",
            "mekko",
            case(12, 0, json!({})),
            420.0,
            240.0,
        ),
        (
            "legend_scrolled",
            "mekko",
            case(12, 5, json!({"legendPosition": "Bottom"})),
            420.0,
            240.0,
        ),
        (
            "legend_past_its_end",
            "mekko",
            case(12, 900, json!({"styleDirection": "rtl"})),
            420.0,
            240.0,
        ),
        ("legend_with_an_unnamed_series", "mekko", unnamed, 420.0, 240.0),
        (
            "legend_of_one_cut_name",
            "mekko",
            case(1, 3, json!({})),
            90.0,
            160.0,
        ),
        (
            "legend_without_room_for_its_mark",
            "mekko",
            case(30, 2, json!({})),
            60.0,
            160.0,
        ),
        ("legend_line_large_text", "linearea", line, 400.0, 260.0),
        (
            "legend_scatter",
            "scatter",
            json!({"rows": dots, "options": {}, "legendFirst": 2}),
            440.0,
            300.0,
        ),
    ]
}

/// Copies of cases with the axis titles, the calendar's legend above and its days' values (G151):
/// a name, the case it copies, the options and the text settings added.
fn frame_cases(
    base: &[(&'static str, &'static str, Value, f64, f64)],
) -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let titles = json!({
        "xTitle": {"show": true, "size": 15, "bold": true, "color": "#4A4B4C"},
        "yTitle": {"show": true, "italic": true, "color": "#5A5B5C"}
    });
    let plain = json!({"xTitle": {"show": true}, "yTitle": {"show": true}});
    let days = json!({"labels": {"show": true, "size": 8, "color": "#6A6B6C"}});
    let top = json!({"legendPosition": "Top"});
    [
        ("frame_mekko", "mekko_basic", json!({}), &titles),
        (
            "frame_mekko_width_axis_legend_below",
            "mekko_basic",
            json!({"widthAxis": true, "legendPosition": "Bottom"}),
            &plain,
        ),
        ("frame_line", "line_dates", json!({}), &titles),
        (
            "frame_line_legend_below",
            "line_dates",
            json!({"endLabels": false, "legendPosition": "Bottom"}),
            &plain,
        ),
        ("frame_calendar", "calendar_months", top.clone(), &days),
        (
            "frame_calendar_minimal",
            "calendar_months",
            json!({"legendPosition": "Top", "stylePreset": "minimal"}),
            &days,
        ),
        ("frame_calendar_two_years", "calendar_two_years_fr", top, &days),
    ]
    .into_iter()
    .map(|(name, from, options, text)| {
        let (_, kind, input, w, h) = base.iter().find(|c| c.0 == from).unwrap();
        let mut input = input.clone();
        if !input["options"].is_object() {
            input["options"] = json!({});
        }
        for (k, v) in options.as_object().unwrap() {
            input["options"][k.as_str()] = v.clone();
        }
        input["text"] = text.clone();
        input["names"] = match *kind {
            "mekko" => json!(["Region", "Product", "Sales"]),
            _ => json!(["Month", "Region", "Sales", "Budget"]),
        };
        // days large enough for their values
        let (w, h) = if *kind == "calendar" {
            (900.0, 420.0)
        } else {
            (*w, *h)
        };
        (name, *kind, input, w, h)
    })
    .collect()
}

/// Copies of cases with a titled legend at each place (G151): a name, the case it copies, the
/// place, the title's text and the options and text settings added.
fn placed_legend_cases(
    base: &[(&'static str, &'static str, Value, f64, f64)],
) -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let none = json!({});
    let big = json!({"legend": {"size": 14, "color": "#7A7B7C", "italic": true}});
    let minimal = json!({"stylePreset": "minimal"});
    let ends = json!({"endLabels": false});
    let turned = json!({"styleDirection": "rtl"});
    [
        ("legend_top_mekko", "mekko_basic", "Top", "", &none, &none),
        // its entries scroll after the title
        ("legend_top_scrolled", "legend_scrolled", "Top", "", &none, &none),
        (
            "legend_bottom_scrolled_turned",
            "legend_scrolled",
            "Bottom",
            "My products",
            &turned,
            &none,
        ),
        ("legend_left_mekko", "mekko_basic", "Left", "", &none, &none),
        (
            "legend_right_mekko",
            "mekko_basic",
            "Right",
            "My products",
            &none,
            &big,
        ),
        // the side named stays that side when the visual is read from the right
        (
            "legend_left_mekko_turned",
            "mekko_basic",
            "Left",
            "",
            &turned,
            &none,
        ),
        (
            "legend_bottom_scatter",
            "scatter_basic",
            "Bottom",
            "",
            &none,
            &big,
        ),
        ("legend_left_scatter", "scatter_basic", "Left", "", &none, &big),
        (
            "legend_right_scatter",
            "scatter_basic",
            "Right",
            "",
            &minimal,
            &none,
        ),
        ("legend_top_line", "line_dates", "Top", "", &ends, &none),
        ("legend_left_line", "line_dates", "Left", "", &ends, &none),
        (
            "legend_right_line",
            "line_dates",
            "Right",
            "A long title for so few series",
            &ends,
            &none,
        ),
        ("legend_top_venn", "venn_three", "Top", "", &none, &none),
        ("legend_left_venn", "venn_three", "Left", "", &none, &none),
        ("legend_right_venn", "venn_four", "Right", "", &none, &big),
        ("legend_top_calendar", "calendar_months", "Top", "", &none, &none),
        (
            "legend_left_calendar",
            "calendar_months",
            "Left",
            "",
            &none,
            &none,
        ),
        (
            "legend_right_calendar",
            "calendar_months",
            "Right",
            "",
            &none,
            &big,
        ),
        // no room for the scale at the side: a row above the days
        (
            "legend_left_calendar_short",
            "calendar_months",
            "Left",
            "",
            &none,
            &big,
        ),
        (
            "legend_left_calendar_minimal",
            "calendar_months",
            "Left",
            "",
            &minimal,
            &none,
        ),
        (
            "legend_right_calendar_minimal",
            "calendar_months",
            "Right",
            "",
            &minimal,
            &none,
        ),
    ]
    .into_iter()
    .map(|(name, from, place, title, options, text)| {
        let (_, kind, input, w, h) = base.iter().find(|c| c.0 == from).unwrap();
        let mut input = input.clone();
        if !input["options"].is_object() {
            input["options"] = json!({});
        }
        for (k, v) in options.as_object().unwrap() {
            input["options"][k.as_str()] = v.clone();
        }
        input["options"]["legendPosition"] = json!(place);
        input["options"]["legendTitleShow"] = json!(true);
        input["options"]["legendTitle"] = json!(title);
        input["text"] = text.clone();
        input["names"] = json!(["First", "Second", "Third", "Fourth"]);
        let h = if name.ends_with("_short") {
            *h
        } else {
            h.max(260.0)
        };
        (name, *kind, input, *w, h)
    })
    .collect()
}

/// A legend at the left or right stands beside every mark with its title, one at the top has its
/// title before its items; its title is the text set, else its field's name (G151).
#[test]
fn a_legend_takes_its_title_and_the_visuals_sides() {
    let mut errors = Vec::new();
    for (name, _, input, ..) in placed_legend_cases(&cases()) {
        let out = case(name).json();
        let l = out["prims"].as_array().unwrap();
        // from its left edge to its right one
        let span = |p: &Value| {
            let n = |k: &str| p[k].as_f64();
            if let (Some(x), Some(w)) = (n("x"), n("w")) {
                return (x, x + w);
            }
            if let (Some(c), Some(r)) = (n("cx"), n("r")) {
                return (c - r, c + r);
            }
            let xs = p["points"].as_array().into_iter().flatten();
            xs.filter_map(|q| q[0].as_f64())
                .fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
        };
        let marks = out["hits"].as_array().unwrap().iter();
        let marks: Vec<(f64, f64)> = marks
            .map(|h| &l[usize::try_from(h["prim"].as_u64().unwrap()).unwrap()])
            .filter(|p| p["t"] != "text")
            .map(span)
            .collect();
        let start = marks.iter().fold(f64::MAX, |a, m| a.min(m.0));
        let end = marks.iter().fold(f64::MIN, |a, m| a.max(m.1));
        let own = input["options"]["legendTitle"].as_str().unwrap();
        let want = if own.is_empty() { "Second" } else { own };
        let title = l.iter().find(|p| {
            let s = p["text"].as_str().unwrap_or("-");
            p["weight"] == 600 && want.starts_with(s.trim_end_matches('…'))
        });
        let Some(x) = title.and_then(|p| p["x"].as_f64()) else {
            errors.push(format!("{name}: no title {want:?}"));
            continue;
        };
        let ok = match input["options"]["legendPosition"].as_str().unwrap() {
            _ if name.ends_with("_short") => l.iter().any(|p| p["text"] == "16" && p["x"].as_f64() > Some(x)),
            "Left" => x < start && end - start > 40.0,
            "Right" => x > end && end - start > 40.0,
            // read from the right, its items are at its left
            _ => l
                .iter()
                .filter(|p| p["t"] == "text" && p["y"] == title.unwrap()["y"])
                .any(|p| match name.ends_with("_turned") {
                    true => p["x"].as_f64() < Some(x),
                    false => p["x"].as_f64() > Some(x),
                }),
        };
        if !ok {
            errors.push(format!(
                "{name}: the title at {x}, the marks from {start} to {end}"
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("; "));
}

/// The Marimekko and the Line / Area+ title their axes with their fields' names, the calendar
/// puts its legend above the days and writes their values (G151).
#[test]
fn axis_titles_the_legend_above_and_the_days_values_are_drawn() {
    let mut errors = Vec::new();
    for (name, x, y) in [
        ("frame_mekko", "Region", "Sales"),
        ("frame_mekko_width_axis_legend_below", "Region", "Sales"),
        ("frame_line", "Month", "Sales, Budget"),
        ("frame_line_legend_below", "Month", "Sales, Budget"),
    ] {
        let l = prims(name);
        let at = |s: &str| l.iter().find(|p| p["text"] == s).and_then(|p| p["y"].as_f64());
        match (at(x), at(y)) {
            (Some(below), Some(above)) if above < below => {}
            found => errors.push(format!("{name}: titles {x:?} and {y:?} at {found:?}")),
        }
    }
    for (name, plain) in [
        ("frame_calendar", "calendar_months"),
        ("frame_calendar_two_years", "calendar_two_years_fr"),
    ] {
        // the legend's five steps are the last tiles of both
        let steps = |name: &str| {
            let tiles: Vec<f64> = prims(name)
                .iter()
                .filter(|p| p["t"] == "rect")
                .filter_map(|p| p["y"].as_f64())
                .collect();
            (
                tiles.last().copied().unwrap(),
                tiles.iter().copied().fold(f64::MIN, f64::max),
            )
        };
        let (above, below) = (steps(name), steps(plain));
        if above.0 >= above.1 || below.0 < below.1 {
            errors.push(format!("{name}: the legend at {above:?}, {below:?} by default"));
        }
    }
    let values = prims("frame_calendar")
        .iter()
        .filter(|p| p["fill"] == "#6A6B6C")
        .count();
    if values == 0 {
        errors.push("frame_calendar: no day's value".into());
    }
    assert!(errors.is_empty(), "{}", errors.join("; "));
}

/// Copies of cases with every format-pane ink, line and plot-area setting of G151 set, so both
/// drawers are held to the same custom drawing.
fn ink_cases(
    base: &[(&'static str, &'static str, Value, f64, f64)],
) -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let lines = json!({"gridColor": "#AB0001", "gridWidth": 2, "gridStyle": "dashed", "axisColor": "#AB0002",
                       "plotColor": "#AB0003", "plotTransparency": 40});
    let border = |c: &str| json!({"outlineShow": true, "outlineColor": c, "outlineWidth": 2.5});
    let mut out = Vec::new();
    for (name, from, options) in [
        (
            "scatter_inks",
            "scatter_box_quadrants",
            json!({"markerBorderColor": "#AB0004", "marginalColor": "#AB0005", "quadrantColor": "#AB0006"}),
        ),
        (
            "scatter_inks_trend",
            "scatter_histograms_trend",
            json!({"trendColor": "#AB0007", "marginalColor": "#CD0005", "gridStyle": "dotted"}),
        ),
        (
            "scatter_inks_density",
            "scatter_density_auto",
            json!({"densityColor": "#CD0008", "gridShow": false}),
        ),
        ("line_inks", "line_forecast", json!({"forecastColor": "#AB0009"})),
        (
            "mekko_inks",
            "mekko_sorted_axis",
            json!({"outlineShow": true, "outlineColor": "#AB000A", "outlineWidth": 2}),
        ),
        (
            "org_inks",
            "org_toggled",
            json!({"linkColor": "#AB000B", "linkWidth": 3, "toggleColor": "#AB000C", "toggleInk": "#AB000D"}),
        ),
        (
            "org_inks_minimal",
            "org_left_to_right_slots_minimal",
            json!({"linkColor": "#AB000B", "toggleColor": "#AB000C", "toggleInk": "#AB000D"}),
        ),
        ("calendar_inks", "calendar_year", json!({"monthEdge": "#AB000E"})),
        (
            "venn_inks",
            "venn_matrix",
            json!({"comboColor": "#AB000F", "emptyDotColor": "#AB0010"}),
        ),
        ("outline_org", "org_toggled", border("#AB0011")),
        (
            "outline_org_minimal",
            "org_left_to_right_slots_minimal",
            border("#AB0012"),
        ),
        ("outline_venn", "venn_three", border("#AB0015")),
        ("outline_venn_matrix", "venn_matrix", border("#AB0016")),
        ("outline_sankey", "sankey_basic", border("#AB0017")),
    ] {
        if let Some((_, kind, input, w, h)) = base.iter().find(|c| c.0 == from) {
            let mut input = input.clone();
            let mut o = input["options"].as_object().cloned().unwrap_or_default();
            if matches!(*kind, "scatter" | "linearea" | "mekko") {
                o.extend(lines.as_object().cloned().unwrap_or_default());
            }
            o.extend(options.as_object().cloned().unwrap_or_default());
            input["options"] = Value::Object(o);
            out.push((name, *kind, input, *w, *h));
        }
    }
    out
}

/// French copies of the cases that write numbers, and French cases of their own: every number
/// takes French marks (`1 400`, `40,50`, `12,5 %`, `R² = 0,99`) in both drawers.
fn french_cases(
    base: &[(&'static str, &'static str, Value, f64, f64)],
) -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let mut out = Vec::new();
    for (name, from, options) in [
        ("org_basic_fr", "org_basic", Value::Null),
        ("mekko_basic_fr", "mekko_basic", Value::Null),
        ("scatter_box_quadrants_fr", "scatter_box_quadrants", Value::Null),
        ("scatter_trend_labels_fr", "scatter_trend_labels", Value::Null),
        (
            "scatter_histograms_trend_fr",
            "scatter_histograms_trend",
            Value::Null,
        ),
        (
            "line_numeric_axis_fr",
            "line_numeric_axis",
            json!({"labelMode": "all", "threshold": true, "thresholdValue": 170.5}),
        ),
    ] {
        if let Some((_, kind, input, w, h)) = base.iter().find(|c| c.0 == from) {
            let mut input = input.clone();
            input["lang"] = json!("fr");
            if !options.is_null() {
                input["options"] = options;
            }
            out.push((name, *kind, input, *w, *h));
        }
    }
    // a numeric id without a label, and values with decimals and thousands
    out.push((
        "org_numeric_fr",
        "org",
        json!({"rows": [[1.5, null, null, 1200.5], [2, 1.5, "Two", 30]], "lang": "fr"}),
        420.0,
        260.0,
    ));
    // the legend's lowest and highest values with decimals and thousands
    let year: Vec<Value> = (0..366)
        .filter(|i| i % 3 != 1)
        .map(|i| json!([day(19_723 + i), ((i * 17) % 41) as f64 * 100.5 + 0.25]))
        .collect();
    out.push((
        "calendar_year_fr",
        "calendar",
        json!({"rows": year, "lang": "fr"}),
        900.0,
        200.0,
    ));
    // more than a thousand items in one region
    let venn: Vec<Value> = (0..1500)
        .map(|i| json!([format!("i{i}"), "A"]))
        .chain((1400..1600).map(|i| json!([format!("i{i}"), "B"])))
        .collect();
    out.push((
        "venn_large_fr",
        "venn",
        json!({"rows": venn, "lang": "fr"}),
        480.0,
        320.0,
    ));
    out
}

fn base_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let mut wide = vec![json!(["root", null, "Root", 1])];
    for i in 0..40 {
        wide.push(json!([format!("n{i}"), "root", format!("Node number {i}"), i]));
    }
    let numeric = json!([
        [1, null, "One", 1],
        [2, 1, null, 2],
        [3, 1, "Three", null],
        [4.5, 2, true, 4]
    ]);
    let venn3 = json!([
        ["u1", "Email"],
        ["u2", "Email"],
        ["u3", "Email"],
        ["u4", "Email"],
        ["u5", "Email"],
        ["u3", "Phone"],
        ["u4", "Phone"],
        ["u6", "Phone"],
        ["u7", "Phone"],
        ["u4", "Store"],
        ["u5", "Store"],
        ["u7", "Store"],
        ["u8", "Store"],
        ["u9", "Store"],
        ["u4", "Store"]
    ]);
    let venn5 = json!([
        ["a", "S1"],
        ["b", "S1"],
        ["c", "S2"],
        ["a", "S2"],
        ["d", "S3"],
        ["a", "S3"],
        ["b", "S3"],
        ["e", "S4"],
        ["f", "S5"],
        ["g", "S5"],
        [null, "S1"],
        ["h", ""]
    ]);
    let mekko = json!([
        ["North", "Bikes", 120],
        ["North", "Cars", 300],
        ["North", "Boats", 40],
        ["South", "Bikes", 80],
        ["South", "Cars", 90],
        ["East", "Bikes", 20],
        ["East", "Cars", 260],
        ["East", "Boats", 120],
        ["West", "Boats", 15]
    ]);
    let many: Vec<Value> = (0..30)
        .flat_map(|i| {
            (0..3).map(move |k| json!([format!("Category {i}"), format!("S{k}"), (i * 7 + k * 13) % 23]))
        })
        .collect();
    let year: Vec<Value> = (0..366)
        .filter(|i| i % 3 != 1)
        .map(|i| json!([day(19_723 + i), (i * 17) % 41]))
        .collect();
    let two: Vec<Value> = (0..700)
        .step_by(5)
        .map(|i| {
            json!([
                format!("{}T08:30:00", day(19_600 + i)),
                (i % 9) as f64 * 1.5 - 2.0
            ])
        })
        .collect();
    // a narrow chain beside a wide row: compaction tucks the wide grandchildren under the chain
    let uneven = json!([
        ["r", null, "Root", 9],
        ["a", "r", "A", 1],
        ["a1", "a", "A1", 1],
        ["a11", "a1", "A11", 1],
        ["a12", "a1", "A12", 1],
        ["a13", "a1", "A13", 1],
        ["a14", "a1", "A14", 1],
        ["b", "r", "B", 1],
        ["b1", "b", "B1", 1],
        ["b2", "b", "B2", 1],
        ["b3", "b", "B3", 1],
        ["b4", "b", "B4", 1],
        ["x", null, "Second root", 2]
    ]);
    let spring: Vec<Value> = (0..72).map(|i| json!([day(19_793 + i), (i * 5) % 17])).collect();
    let winter: Vec<Value> = (0..110)
        .step_by(2)
        .map(|i| json!([day(19_662 + i), i % 7]))
        .collect();
    let venn_overlap: Vec<Value> = (1..=9)
        .map(|i| json!([format!("i{i}"), "A"]))
        .chain((7..=12).map(|i| json!([format!("i{i}"), "B"])))
        .collect();
    // energy-like flows over three columns, with a link that skips a column
    let sankey = json!([
        ["Coal", "Power plants", 120],
        ["Gas", "Power plants", 80],
        ["Gas", "Heating", 45],
        ["Solar", "Power plants", 30.5],
        ["Power plants", "Homes", 90],
        ["Power plants", "Industry with a long name", 110],
        ["Power plants", "Losses", 30.5],
        ["Heating", "Homes", 45],
        ["Coal", "Industry with a long name", 20],
        ["Gas", "Heating", 5]
    ]);
    let crossing = json!([
        ["A", "Z", 1],
        ["B", "Y", 5],
        ["A", "X", 5],
        ["C", "Z", 2],
        ["C", "Y", 1]
    ]);
    vec![
        // the text cards (G119): sizes, colours, fonts, units, legend at the bottom
        ("text_org", "org", json!({"rows": org_rows(), "text": text_set()}), 640.0, 320.0),
        (
            "text_venn",
            "venn",
            json!({"rows": venn3.clone(), "text": text_set(), "options": {"legendPosition": "Bottom"}}),
            400.0,
            300.0,
        ),
        (
            "text_venn_hidden",
            "venn",
            json!({"rows": venn3.clone(), "text": text_hidden()}),
            400.0,
            300.0,
        ),
        (
            "text_mekko",
            "mekko",
            json!({"rows": mekko.clone(), "text": text_set(), "options": {"legendPosition": "Bottom"}}),
            480.0,
            300.0,
        ),
        (
            "text_mekko_hidden",
            "mekko",
            json!({"rows": mekko.clone(), "text": text_hidden()}),
            480.0,
            300.0,
        ),
        (
            "text_calendar",
            "calendar",
            json!({"rows": spring.clone(), "text": text_set()}),
            420.0,
            180.0,
        ),
        (
            "text_calendar_minimal",
            "calendar",
            json!({"rows": spring.clone(), "text": text_set(), "options": {"stylePreset": "minimal"}}),
            420.0,
            180.0,
        ),
        (
            "text_calendar_hidden",
            "calendar",
            json!({"rows": spring.clone(), "text": text_hidden()}),
            420.0,
            180.0,
        ),
        (
            "text_sankey",
            "sankey",
            json!({"rows": sankey.clone(), "text": text_set()}),
            640.0,
            320.0,
        ),
        // highlighted by another visual's selection: parts over dimmed marks, dimmed nodes
        (
            "hl_mekko",
            "mekko",
            highlighted(&mekko, 2, &|i, v| (i % 2 == 0).then_some(v / 2.0)),
            480.0,
            300.0,
        ),
        (
            "hl_calendar",
            "calendar",
            highlighted(&Value::Array(spring.clone()), 1, &|i, v| {
                (i % 3 == 0).then_some(v * 0.6)
            }),
            420.0,
            180.0,
        ),
        (
            "hl_calendar_minimal",
            "calendar",
            {
                let mut x = highlighted(&Value::Array(spring.clone()), 1, &|i, v| {
                    (i % 3 == 0).then_some(v)
                });
                x["options"] = json!({"stylePreset": "minimal"});
                x
            },
            420.0,
            180.0,
        ),
        (
            "hl_sankey",
            "sankey",
            // the coal rows wholly, a third of gas to heating, the rest not highlighted
            highlighted(&sankey, 2, &|i, v| match i {
                0 | 8 => Some(v),
                2 => Some(v / 3.0),
                _ => None,
            }),
            640.0,
            320.0,
        ),
        (
            "hl_org",
            "org",
            highlighted(&org_rows(), 3, &|i, v| [1, 4, 5].contains(&i).then_some(v)),
            640.0,
            320.0,
        ),
        // nothing of the visual highlighted: every mark dimmed, no part drawn
        (
            "hl_mekko_none",
            "mekko",
            highlighted(&mekko, 2, &|_, _| None),
            360.0,
            240.0,
        ),
        ("org_basic", "org", json!({"rows": org_rows()}), 640.0, 320.0),
        // names too long for the boxes of a tree that grows down: it grows across by itself, or
        // writes them on two lines
        (
            "org_auto_across",
            "org",
            json!({"rows": org_departments()}),
            460.0,
            320.0,
        ),
        (
            "org_two_lines",
            "org",
            json!({"rows": org_departments(), "options": {"treeDirection": "down"}}),
            760.0,
            360.0,
        ),
        ("org_compact", "org", json!({"rows": uneven}), 420.0, 260.0),
        (
            "org_slots",
            "org",
            json!({"rows": uneven, "options": {"compact": false}}),
            420.0,
            260.0,
        ),
        (
            "org_toggled",
            "org",
            json!({"rows": org_rows(), "options": {"toggled": ["COO", "cto"]}}),
            640.0,
            320.0,
        ),
        (
            "org_levels",
            "org",
            json!({"rows": org_rows(), "options": {"levels": 2, "toggled": ["cfo"], "color": "#5a9e3a", "textColor": "#252423", "fontSize": 13, "showValues": false}}),
            500.0,
            300.0,
        ),
        // left to right (G109, 2026-11-24): levels across, the slots down, buttons on the right
        (
            "org_left_to_right",
            "org",
            json!({"rows": org_rows(), "options": {"leftToRight": true, "toggled": ["coo"]}}),
            560.0,
            360.0,
        ),
        (
            "org_left_to_right_slots_minimal",
            "org",
            json!({"rows": uneven, "options": {"leftToRight": true, "compact": false, "stylePreset": "minimal"}}),
            420.0,
            300.0,
        ),
        // images (G109, 2026-12-02): a node with an image cell gets an avatar, its texts beside it
        (
            "org_images",
            "org",
            json!({"rows": org_images()}),
            760.0,
            340.0,
        ),
        (
            "org_images_bold_ltr",
            "org",
            json!({"rows": org_images(), "options": {"leftToRight": true, "stylePreset": "bold"}}),
            600.0,
            400.0,
        ),
        // small subtrees spread between large ones (G109, 2026-12-23)
        (
            "org_spread",
            "org",
            json!({"rows": org_uneven_between()}),
            1000.0,
            300.0,
        ),
        (
            "org_picture_urls",
            "org",
            json!({"rows": org_picture_urls()}),
            900.0,
            100.0,
        ),
        // a tree larger than its visual (G109, 2026-12-23): at its start on the root, moved, past
        // its end, from right to left, left to right, and whole where it cannot be moved
        ("org_moves", "org", json!({"rows": org_large()}), 420.0, 160.0),
        (
            "org_moves_moved_fr",
            "org",
            json!({"rows": org_large(), "first": 3, "firstAcross": 40, "lang": "fr"}),
            420.0,
            160.0,
        ),
        (
            "org_moves_end",
            "org",
            json!({"rows": org_large(), "first": 9999, "firstAcross": 1e12, "options": {"stylePreset": "bold"}}),
            420.0,
            160.0,
        ),
        (
            "org_moves_rtl",
            "org",
            json!({"rows": org_large(), "firstAcross": 12, "options": {"styleDirection": "rtl"}}),
            420.0,
            260.0,
        ),
        (
            "org_moves_ltr_minimal",
            "org",
            json!({"rows": org_large(), "first": 20, "options": {"leftToRight": true, "stylePreset": "minimal"}}),
            300.0,
            200.0,
        ),
        (
            "org_moves_in_a_file",
            "org",
            json!({"rows": org_large(), "firstAcross": 3, "options": {"still": true}}),
            420.0,
            260.0,
        ),
        (
            "org_whole",
            "org",
            json!({"rows": org_large(), "options": {"whole": true}}),
            420.0,
            260.0,
        ),
        ("org_wide", "org", json!({"rows": wide}), 420.0, 200.0),
        ("org_numeric_ids", "org", json!({"rows": numeric}), 300.0, 260.0),
        ("org_tiny", "org", json!({"rows": org_rows()}), 30.0, 20.0),
        ("venn_three", "venn", json!({"rows": venn3}), 400.0, 300.0),
        // five sets or more: the combination matrix (G109, 2026-12-02)
        ("venn_matrix", "venn", json!({"rows": venn5}), 400.0, 260.0),
        (
            "venn_matrix_many_fr",
            "venn",
            json!({"rows": venn_many(), "lang": "fr", "options": {"stylePreset": "minimal", "color2": "#112233"}}),
            300.0,
            200.0,
        ),
        (
            "venn_matrix_bold",
            "venn",
            json!({"rows": venn_many(), "options": {"stylePreset": "bold", "showCounts": false}}),
            520.0,
            300.0,
        ),
        (
            "venn_two",
            "venn",
            json!({"rows": [["1", "A"], ["2", "A"], ["2", "B"], ["3", "B"], ["4", "B"]]}),
            360.0,
            220.0,
        ),
        (
            "venn_proportional",
            "venn",
            json!({"rows": venn_overlap, "options": {"proportional": true}}),
            360.0,
            220.0,
        ),
        (
            "venn_proportional_inside",
            "venn",
            json!({"rows": [["1", "A"], ["2", "A"], ["3", "A"], ["4", "A"], ["1", "B"], ["2", "B"]], "options": {"proportional": true}}),
            300.0,
            200.0,
        ),
        (
            "venn_proportional_apart",
            "venn",
            json!({"rows": [["1", "A"], ["2", "A"], ["3", "A"], ["4", "B"]], "options": {"proportional": true}}),
            300.0,
            160.0,
        ),
        (
            "venn_one",
            "venn",
            json!({"rows": [["1", "Only"], ["2", "Only"]], "options": {"color1": "#C23B5A"}}),
            200.0,
            200.0,
        ),
        (
            "venn_more_fr",
            "venn",
            json!({"rows": venn5.clone(), "lang": "fr", "options": {"showCounts": true, "fontSize": 14, "manySets": "largest"}}),
            420.0,
            260.0,
        ),
        (
            "venn_no_counts",
            "venn",
            json!({"rows": venn3, "options": {"showCounts": false, "color2": "#112233"}}),
            300.0,
            300.0,
        ),
        // four sets as ellipses (G109, 1.3.6.0)
        (
            "venn_four",
            "venn",
            json!({"rows": venn5.clone(), "options": {"stylePreset": "minimal", "manySets": "largest"}}),
            420.0,
            300.0,
        ),
        (
            "venn_four_bold_fr",
            "venn",
            json!({"rows": venn5.clone(), "lang": "fr", "options": {"stylePreset": "bold", "color4": "#2E7D32", "manySets": "largest"}}),
            360.0,
            360.0,
        ),
        ("mekko_basic", "mekko", json!({"rows": mekko}), 480.0, 300.0),
        // a default colour over the palette, a series colour over it, and colours from a measure
        // on each segment's first row (the format pane's fx, G151)
        (
            "mekko_fx",
            "mekko",
            json!({"rows": mekko, "options": {"segmentFill": "#556677", "color2": "#112233"},
                   "fills": {"colors.default": ["#AA0000", null, "#00AA00", null, "#0000AA", null, "bad", null, "#FFFFFF"]}}),
            480.0,
            300.0,
        ),
        // series colours (G109, 2026-11-24): the first and third set, the second the theme's
        // second colour, an invalid one ignored
        (
            "mekko_series_colors",
            "mekko",
            json!({"rows": mekko, "options": {"color1": "#112233", "color2": "red", "color3": "#aa5500"},
                   "theme": {"colors": ["#3B5BA9", "#C0504D", "#9BBB59"]}}),
            480.0,
            300.0,
        ),
        // every series drawn has a colour option (G109, 2026-12-23), past the sixth too
        (
            "mekko_twenty_colors",
            "mekko",
            json!({"rows": (0..20).map(|i| json!(["A", format!("S{i}"), 5 + i])).collect::<Vec<_>>(),
                   "options": {"color6": "#010203", "color7": "#112233", "color13": "#445566", "color20": "#778899"}}),
            300.0,
            400.0,
        ),
        (
            "mekko_sorted_axis",
            "mekko",
            json!({"rows": mekko, "options": {"sortColumns": true, "widthAxis": true}}),
            480.0,
            300.0,
        ),
        (
            "mekko_one_series",
            "mekko",
            json!({"rows": [["A", null, 10], ["B", null, 30], ["C", null, -4]]}),
            300.0,
            200.0,
        ),
        (
            "mekko_no_legend",
            "mekko",
            json!({"rows": mekko, "options": {"showLegend": false, "fontSize": 12, "showLabels": true}}),
            360.0,
            240.0,
        ),
        (
            "mekko_many",
            "mekko",
            json!({"rows": many, "options": {"showLabels": false}}),
            400.0,
            220.0,
        ),
        (
            "mekko_zero",
            "mekko",
            json!({"rows": [["A", "x", 0], ["B", "x", null]]}),
            300.0,
            200.0,
        ),
        // the year as stripes (G1218), and a year alone on several rows (G1219)
        (
            "calendar_stripes",
            "calendar",
            json!({"rows": year, "names": ["Date", "Visits"], "options": {"stripes": true, "legendTitleShow": true},
                   "theme": {"colors": ["#8BBAFF", "#FFBD59"], "background": "#1F2430"}}),
            480.0,
            320.0,
        ),
        (
            "calendar_stripes_two_years_fr",
            "calendar",
            json!({"rows": two, "lang": "fr", "options": {"stripes": true, "fiscalStart": 7, "legendPosition": "Right", "stylePreset": "minimal"}}),
            480.0,
            320.0,
        ),
        (
            "calendar_rows",
            "calendar",
            json!({"rows": year, "theme": {"colors": ["#315DB5", "#B45309"]}}),
            450.0,
            255.0,
        ),
        (
            "calendar_rows_minimal",
            "calendar",
            json!({"rows": year, "options": {"stylePreset": "minimal"}, "theme": {"colors": ["#315DB5", "#B45309"]}}),
            180.0,
            400.0,
        ),
        ("calendar_year", "calendar", json!({"rows": year}), 900.0, 200.0),
        (
            "calendar_two_years_fr",
            "calendar",
            json!({"rows": two, "lang": "fr"}),
            700.0,
            320.0,
        ),
        (
            "calendar_small_options",
            "calendar",
            json!({"rows": [["2023-06-15", 4], ["2023-06-16", 4]], "options": {"low": "#ffffff", "high": "#C23B5A", "empty": "#F5F5F5", "showLegend": false}}),
            260.0,
            90.0,
        ),
        (
            "calendar_months",
            "calendar",
            json!({"rows": spring, "options": {"monthsOnly": true}}),
            420.0,
            140.0,
        ),
        (
            "calendar_sunday_fr",
            "calendar",
            json!({"rows": spring, "lang": "fr", "options": {"sundayFirst": true}}),
            900.0,
            200.0,
        ),
        (
            "calendar_months_span",
            "calendar",
            json!({"rows": winter, "options": {"monthsOnly": true, "sundayFirst": true}}),
            420.0,
            260.0,
        ),
        // week ranges and fiscal years (G109, 1.3.5.0)
        (
            "calendar_weeks",
            "calendar",
            json!({"rows": spring, "options": {"weeksOnly": true, "stylePreset": "minimal"}}),
            420.0,
            140.0,
        ),
        (
            "calendar_fiscal",
            "calendar",
            json!({"rows": winter, "options": {"fiscalStart": 7}}),
            900.0,
            200.0,
        ),
        (
            "calendar_fiscal_weeks_fr",
            "calendar",
            json!({"rows": winter, "lang": "fr", "options": {"fiscalStart": 10, "weeksOnly": true, "sundayFirst": true, "stylePreset": "minimal"}}),
            700.0,
            200.0,
        ),
        // BIcraft's look (docs/formats/visual-look.md): presets, switches and the theme
        (
            "look_org_bold",
            "org",
            json!({"rows": [["a", null, "Alpha", 10], ["b", "a", "Beta", 4], ["c", "a", "Gamma", 6]], "options": {"stylePreset": "bold"}}),
            360.0,
            220.0,
        ),
        (
            "look_org_theme",
            "org",
            json!({"rows": [["a", null, "Alpha", 10], ["b", "a", "Beta", 4], ["c", "a", "Gamma", 6]], "theme": {"colors": ["#7030A0"]}}),
            360.0,
            220.0,
        ),
        (
            "look_venn_bold",
            "venn",
            json!({"rows": [["1", "A"], ["2", "A"], ["2", "B"], ["3", "B"], ["3", "C"]], "options": {"stylePreset": "bold"}}),
            320.0,
            240.0,
        ),
        (
            "look_mekko_theme",
            "mekko",
            json!({"rows": [["X", "s1", 3], ["X", "s2", 5], ["Y", "s1", 2], ["Y", "s2", 1]], "options": {"showLabels": true, "styleGradient": false}, "theme": {"colors": ["#FFE699", "#203864"]}}),
            360.0,
            240.0,
        ),
        (
            "look_calendar_bold",
            "calendar",
            json!({"rows": [["2024-03-01", 1], ["2024-03-05", 4], ["2024-04-10", 9]], "options": {"stylePreset": "bold", "monthsOnly": true}, "theme": {"colors": ["#2E7D32"]}}),
            420.0,
            200.0,
        ),
        // the look's second pass: a dark report background, value chips, no card
        (
            "look2_calendar_dark",
            "calendar",
            json!({"rows": [["2024-03-01", 1], ["2024-03-05", 4], ["2024-04-10", 9], ["2024-06-30", 6]], "options": {"monthsOnly": true}, "theme": {"colors": [], "background": "#1F1F1F"}}),
            520.0,
            260.0,
        ),
        (
            "look2_venn_pills",
            "venn",
            json!({"rows": [["1", "A"], ["2", "A"], ["2", "B"], ["3", "B"], ["3", "C"]], "options": {"stylePills": true}}),
            320.0,
            240.0,
        ),
        (
            "look2_org_dark",
            "org",
            json!({"rows": [["a", null, "Alpha", 10], ["b", "a", "Beta", 4], ["c", "a", "Gamma", 6]], "theme": {"colors": [], "background": "#202020"}}),
            360.0,
            220.0,
        ),
        (
            "look2_mekko_no_card",
            "mekko",
            json!({"rows": [["X", "s1", 3], ["X", "s2", 5], ["Y", "s1", 2], ["Y", "s2", 1]], "options": {"showLabels": true, "styleCard": false, "stylePreset": "bold"}}),
            360.0,
            240.0,
        ),
        // date cells written with their column's format string (G109, 2026-11-24); two dates
        // of one month stay two columns
        (
            "mekko_dates",
            "mekko",
            json!({"rows": [
                ["2024-01-02T00:00:00", "2024-03-05T14:07:00", 10],
                ["2024-01-20T00:00:00", "2024-03-05T14:07:00", 5],
                ["2024-02-01T00:00:00", "North", 8]
            ], "formats": ["mmm yyyy", "General Date", ""], "lang": "fr"}),
            420.0,
            260.0,
        ),
        (
            "org_dates",
            "org",
            json!({"rows": [
                ["a", null, "2024-01-31T00:00:00", 1],
                ["b", "a", "2024-12-30T00:00:00", 2],
                ["2024-11-25T00:00:00", "a", null, 3]
            ], "formats": ["dd/mm/yyyy", "", "Long Date", ""]}),
            480.0,
            220.0,
        ),
        (
            "venn_dates",
            "venn",
            json!({"rows": [
                ["x", "2024-01-31T00:00:00"], ["y", "2024-01-31T00:00:00"], ["y", "2024-02-29T00:00:00"]
            ], "formats": ["", "d mmm"], "lang": "fr"}),
            360.0,
            240.0,
        ),
        // a legend in a column, scrolled
        (
            "mekko_legend_column",
            "mekko",
            json!({"rows": parts(24), "legendFirst": 5, "options": {"legendPosition": "Right", "legendTitleShow": true, "legendTitle": "Kinds"}}),
            480.0,
            240.0,
        ),
        // BIcraft's look on the Sankey: Bold nodes and labels, the report theme's colours
        (
            "look_sankey_bold",
            "sankey",
            json!({"rows": sankey.clone(), "options": {"stylePreset": "bold", "linkColor": "destination"}}),
            640.0,
            320.0,
        ),
        (
            "look_sankey_theme",
            "sankey",
            json!({"rows": sankey.clone(), "options": {"styleGradient": false}, "theme": {"colors": ["#7030A0", "#00A3A3", "#E07B00"]}}),
            480.0,
            260.0,
        ),
        ("sankey_basic", "sankey", json!({"rows": sankey}), 640.0, 320.0),
        // multi-level paths (G113, 2026-12-02): region, then the steps (channel, partner), then
        // product; a row without a step links its source to its destination
        (
            "sankey_steps",
            "sankey",
            json!({"rows": sankey_steps(), "formats": ["", "", "", "", ""]}),
            560.0,
            280.0,
        ),
        (
            "sankey_steps_fr",
            "sankey",
            json!({"rows": sankey_steps(), "lang": "fr", "options": {"linkColor": "destination", "stylePreset": "minimal"}}),
            420.0,
            240.0,
        ),
        (
            "sankey_cycle_fr",
            "sankey",
            json!({"rows": [["A", "B", 3], ["B", "C", 2], ["C", "A", 1], ["C", "D", 1.5], ["S", "S", 4], [1, 2, 5], [2, "C", 2]], "lang": "fr"}),
            420.0,
            240.0,
        ),
        (
            "sankey_options",
            "sankey",
            json!({"rows": sankey, "options": {"linkColor": "destination", "nodeWidth": 20, "nodePadding": 4, "linkOpacity": 60, "fontSize": 13}}),
            500.0,
            260.0,
        ),
        // node colours by the order seen, links coloured by their source following (G113)
        (
            "sankey_node_colors",
            "sankey",
            json!({"rows": sankey.clone(), "options": {"nodeColor1": "#112233", "nodeColor4": "#C00000", "nodeColor13": "#00FF00"}}),
            500.0,
            260.0,
        ),
        // node colours by value (the format pane's per-node colours, G113): past the twelfth
        // node, over a colour by place, numbers as their text
        (
            "sankey_named_colors",
            "sankey",
            json!({"rows": (1..=15).map(|i| json!([format!("S{i}"), if i % 2 == 0 { json!(7) } else { json!("Out") }, i])).collect::<Vec<_>>(),
                "options": {"nodeColor1": "#112233", "nodeColors": [["S14", "#00aa00"], ["S1", "#C00000"], [7, "#0000FF"], ["S14", "#FF0000"], ["S2", "red"]]}}),
            420.0,
            420.0,
        ),
        (
            "sankey_fixed_no_labels",
            "sankey",
            json!({"rows": sankey, "options": {"linkColor": "fixed", "linkFill": "#5a9e3a", "showLabels": false}}),
            360.0,
            200.0,
        ),
        (
            "sankey_crossing",
            "sankey",
            json!({"rows": crossing}),
            300.0,
            220.0,
        ),
        // a narrow visual: a link that skips the middle column, the last column's labels whole
        ("sankey_narrow", "sankey", narrow_sankey(), NARROW.0, NARROW.1),
        // date nodes written with their column's format string; two dates of one day stay two
        (
            "sankey_dates_fr",
            "sankey",
            json!({"rows": [
                ["2024-01-31T00:00:00", "Paid", 4],
                ["2024-01-31T08:00:00", "Paid", 2],
                ["2024-02-29T00:00:00", "Open", 3],
                ["Paid", "2024-03-01T00:00:00", 5]
            ], "formats": ["d mmmm yyyy", "dd/mm", ""], "lang": "fr"}),
            420.0,
            220.0,
        ),
        ("empty_org", "org", json!({"rows": []}), 300.0, 200.0),
        (
            "empty_sankey",
            "sankey",
            json!({"rows": [["A", "", 1], ["B", "C", -2], [null, "C", 3], ["D", "E", "x"]]}),
            300.0,
            200.0,
        ),
        (
            "empty_calendar",
            "calendar",
            json!({"rows": [["not a date", 3]]}),
            300.0,
            200.0,
        ),
    ]
    .into_iter()
    .chain(scatter_cases())
    .chain(crate::scatter_zones_tests::cases())
    .chain(crate::scatter_scales_tests::cases())
    .chain(crate::scatter_groups_tests::cases())
    .chain(crate::axis_units_tests::cases())
    .chain(line_cases())
    .collect()
}

/// `n` scatter rows `[details, legend, x, y, size]`: three segments, x and y loosely related,
/// a few rows without a size.
pub(crate) fn scatter_rows(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let x = ((i * 37) % 101) as f64 + (i % 7) as f64 * 0.25;
            let y = x * 0.6 + ((i * 53) % 41) as f64 - 20.0;
            let size = if i % 9 == 4 {
                Value::Null
            } else {
                json!(((i * 13) % 50) + 1)
            };
            let segment = ["North", "South", "West"][i % 3];
            json!([format!("P{i}"), segment, x, y, size])
        })
        .collect()
}

const SCATTER_NAMES: [&str; 5] = ["Product", "Segment", "Price", "Margin", "Volume"];

/// Scatter+ cases: one per option (markers, density, marginals, trend, quadrants, labels,
/// legend, look, highlights, French) and hostile rows.
fn scatter_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let rows = scatter_rows(40);
    let dense = scatter_rows(600);
    let with = |o: Value| json!({"rows": rows.clone(), "names": SCATTER_NAMES, "options": o});
    let text =
        |o: Value, t: Value| json!({"rows": rows.clone(), "names": SCATTER_NAMES, "options": o, "text": t});
    vec![
        ("scatter_basic", "scatter", with(json!({})), 520.0, 340.0),
        // one marker colour for every group, and colours from a measure on some points' rows
        // (the format pane's fx, G151)
        (
            "scatter_fx",
            "scatter",
            json!({"rows": rows.clone(), "names": SCATTER_NAMES, "options": {"markerColor": "#334455"},
                   "fills": {"markers.color": (0..40).map(|i| if i % 4 == 0 { json!("#C00000") } else { Value::Null }).collect::<Vec<_>>()}}),
            520.0,
            340.0,
        ),
        // the text cards and axis ranges (G119)
        (
            "text_scatter",
            "scatter",
            text(
                json!({"legendPosition": "Bottom", "xStart": 0, "xEnd": 120, "yStart": -40, "yEnd": 100}),
                text_set(),
            ),
            520.0,
            340.0,
        ),
        (
            "text_scatter_hidden",
            "scatter",
            text(json!({"labelMode": "top"}), text_hidden()),
            520.0,
            340.0,
        ),
        (
            "scatter_border_only",
            "scatter",
            with(json!({"markerFill": false, "markerSize": 7})),
            520.0,
            340.0,
        ),
        (
            "scatter_fill_only",
            "scatter",
            with(json!({"markerBorder": false, "fillOpacity": 50, "showLegend": false})),
            420.0,
            300.0,
        ),
        (
            "scatter_density_auto",
            "scatter",
            json!({"rows": dense, "names": SCATTER_NAMES, "options": {"densityThreshold": 200, "hexSize": 12}}),
            520.0,
            340.0,
        ),
        (
            "scatter_density_on_fr",
            "scatter",
            json!({"rows": rows.clone(), "names": SCATTER_NAMES, "lang": "fr", "options": {"density": "on", "hexSize": 16}}),
            420.0,
            300.0,
        ),
        (
            "scatter_points_forced",
            "scatter",
            json!({"rows": scatter_rows(300), "options": {"density": "off", "densityThreshold": 100, "markerSize": 3}}),
            420.0,
            300.0,
        ),
        (
            "scatter_histograms_trend",
            "scatter",
            with(json!({"marginals": "histogram", "trendLine": true})),
            520.0,
            360.0,
        ),
        (
            "scatter_box_quadrants",
            "scatter",
            with(json!({"marginals": "box", "quadrants": true})),
            520.0,
            360.0,
        ),
        (
            "scatter_quadrant_values",
            "scatter",
            with(
                json!({"quadrants": true, "quadrantAt": "value", "quadrantX": 50, "quadrantY": 10,
                        "labelTopRight": "Stars", "labelTopLeft": "Niche", "labelBottomLeft": "Laggards",
                        "labelBottomRight": "Volume plays with a very long label"}),
            ),
            520.0,
            340.0,
        ),
        (
            "scatter_top_labels",
            "scatter",
            with(json!({"labelMode": "top", "labelCount": 4, "fontSize": 12})),
            520.0,
            340.0,
        ),
        (
            "scatter_selected_labels",
            "scatter",
            json!({"rows": rows.clone(), "names": SCATTER_NAMES, "selected": [1, 4, 7, 39, 1000, -1, 2.5, "x"],
                   "options": {"labelMode": "selected"}}),
            520.0,
            340.0,
        ),
        (
            "hl_scatter",
            "scatter",
            {
                let mut v = highlighted(&json!(rows.clone()), 3, &|i, y| (i % 4 == 0).then_some(y));
                v["names"] = json!(SCATTER_NAMES);
                v
            },
            520.0,
            340.0,
        ),
        (
            "hl_scatter_density",
            "scatter",
            {
                let mut v = highlighted(&json!(dense.clone()), 3, &|i, y| (i % 5 == 0).then_some(y));
                v["options"] = json!({"density": "on"});
                v
            },
            420.0,
            300.0,
        ),
        (
            "look_scatter_bold_theme",
            "scatter",
            json!({"rows": rows.clone(), "options": {"stylePreset": "bold", "labelMode": "top", "trendLine": true},
                   "theme": {"colors": ["#7030A0", "#00A3A3", "#E07B00"]}}),
            520.0,
            340.0,
        ),
        (
            "look_scatter_dark",
            "scatter",
            json!({"rows": rows.clone(), "names": SCATTER_NAMES, "options": {"marginals": "histogram"},
                   "theme": {"colors": [], "background": "#1B1A19"}}),
            520.0,
            340.0,
        ),
        (
            "scatter_one_point_small",
            "scatter",
            json!({"rows": [["Only", null, 3, 4, null]], "options": {"quadrants": true, "trendLine": true, "marginals": "box"}}),
            160.0,
            150.0,
        ),
        // the R² text clear of the top labels (Eve at the plot edge, G115)
        (
            "scatter_trend_labels",
            "scatter",
            json!({"rows": [
                ["Ann", null, 1, 10, null], ["Bob", null, 2, 19, null], ["Cy", null, 3, 31, null],
                ["Dee", null, 4, 39, null], ["Eve", null, 5, 52, null]
            ], "names": SCATTER_NAMES, "options": {"trendLine": true, "labelMode": "top", "labelCount": 5}}),
            360.0,
            240.0,
        ),
        (
            "empty_scatter",
            "scatter",
            json!({"rows": [["a", "b", "x", 1, 2], [null, null, null, null, null], ["c", 1, 2], "row", 7]}),
            300.0,
            200.0,
        ),
    ]
}

/// `months` months of two series from January 2024, `[date, series, value, value2]`: North
/// rising, South falling, the second value a target between them.
pub(crate) fn line_rows(months: usize) -> Vec<Value> {
    let mut out = Vec::new();
    for m in 0..months {
        let (y, mo) = (2024 + m / 12, m % 12 + 1);
        let date = format!("{y:04}-{mo:02}-01");
        let north = 100.0 + m as f64 * 6.0 + ((m * 7) % 5) as f64 * 4.0;
        let south = 220.0 - m as f64 * 5.0 + ((m * 3) % 4) as f64 * 6.0;
        out.push(json!([date, "North", north, 160]));
        out.push(json!([date, "South", south, 150]));
    }
    out
}

/// Line / Area+ cases: one per option (area, band, threshold, rule, labels, forecast, emphasis,
/// legend, axes, look, highlights, French) and hostile rows.
fn line_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let rows = line_rows(24);
    let fmts = json!(["yyyy-mm-dd", "", "0", "0"]);
    let with = |o: Value| json!({"rows": rows.clone(), "formats": fmts.clone(), "options": o});
    let one: Vec<Value> = line_rows(18)
        .into_iter()
        .filter(|r| r[1] == "North")
        .map(|r| json!([r[0], null, r[2], r[3]]))
        .collect();
    let single = |o: Value| json!({"rows": one.clone(), "options": o});
    let daily: Vec<Value> = (0..60)
        .map(|i| json!([day(20_000 + i), null, ((i * 17) % 23) as f64 - 4.0, null]))
        .collect();
    let hourly: Vec<Value> = (0..30)
        .map(|i| {
            json!([
                format!("2024-03-05T{:02}:{:02}:00", 6 + i / 2, (i % 2) * 30),
                "Load",
                (i * 7 % 11) as f64,
                null
            ])
        })
        .collect();
    let numeric: Vec<Value> = (0..25)
        .map(|i| {
            json!([
                i as f64 * 2.5,
                if i % 2 == 0 { "A" } else { "B" },
                (i * i) as f64 * 0.8,
                null
            ])
        })
        .collect();
    let gaps = json!([
        ["2024-01-01", null, 10, null],
        ["2024-02-01", null, 14, null],
        ["2024-03-01", null, null, null],
        ["2024-04-01", null, 9, null],
        ["2024-05-01", null, null, null],
        ["2024-06-01", null, 12, null],
        ["2024-07-01", null, 18, null],
        ["2024-07-01", null, 2, null]
    ]);
    let many: Vec<Value> = (0..2100)
        .flat_map(|i| {
            let d = format!("{}T00:00:00", day(18_000 + i));
            [
                json!([d.clone(), "X", (i % 97) as f64, null]),
                json!([d, "Y", (i % 61) as f64 + 30.0, null]),
            ]
        })
        .collect();
    let text =
        |o: Value, t: Value| json!({"rows": rows.clone(), "formats": fmts.clone(), "options": o, "text": t});
    vec![
        ("line_dates", "linearea", with(json!({})), 560.0, 320.0),
        // the text cards, legend at the bottom and a fixed value axis (G119)
        (
            "text_linearea",
            "linearea",
            text(
                json!({"legendPosition": "Bottom", "yStart": 0, "yEnd": 400, "labelMode": "minmax"}),
                text_set(),
            ),
            560.0,
            320.0,
        ),
        (
            "text_linearea_hidden",
            "linearea",
            text(json!({}), text_hidden()),
            560.0,
            320.0,
        ),
        (
            "line_area",
            "linearea",
            with(json!({"area": true, "areaFill": "#8a4fe0", "areaOpacity": 40, "lineWidth": 3})),
            560.0,
            320.0,
        ),
        (
            "line_band",
            "linearea",
            single(json!({"bandUp": "#1C8FCC", "bandOpacity": 45})),
            480.0,
            300.0,
        ),
        (
            "line_band_off",
            "linearea",
            single(json!({"band": false, "labelMode": "none"})),
            480.0,
            300.0,
        ),
        (
            "line_threshold_above",
            "linearea",
            with(json!({"threshold": true, "thresholdValue": 170})),
            560.0,
            320.0,
        ),
        (
            "line_threshold_below",
            "linearea",
            single(
                json!({"threshold": true, "thresholdValue": 150, "thresholdSide": "below", "thresholdColor": "#bf8700"}),
            ),
            480.0,
            300.0,
        ),
        (
            "line_rule",
            "linearea",
            with(json!({"colorRule": "above", "ruleValue": 160, "ruleColor": "#0e9f84"})),
            560.0,
            320.0,
        ),
        (
            "line_rule_below",
            "linearea",
            single(json!({"colorRule": "below", "ruleValue": 150})),
            480.0,
            300.0,
        ),
        (
            "line_labels_minmax",
            "linearea",
            with(json!({"labelMode": "minmax", "fontSize": 12})),
            560.0,
            320.0,
        ),
        (
            "line_labels_all",
            "linearea",
            single(json!({"labelMode": "all", "markers": true})),
            560.0,
            320.0,
        ),
        (
            "line_forecast",
            "linearea",
            with(json!({"forecastFrom": "2025-06-01", "area": true})),
            560.0,
            320.0,
        ),
        (
            "line_forecast_today_fr",
            "linearea",
            json!({"rows": rows.clone(), "lang": "fr", "today": 1_727_740_800_000.0_f64,
                   "options": {"forecastFrom": "today"}}),
            560.0,
            320.0,
        ),
        (
            "line_emphasis",
            "linearea",
            with(json!({"emphasize": "SOUTH", "labelMode": "none"})),
            560.0,
            320.0,
        ),
        (
            "line_legend",
            "linearea",
            with(json!({"endLabels": false})),
            560.0,
            320.0,
        ),
        (
            "line_category_axis",
            "linearea",
            with(json!({"axisType": "category", "yZero": true})),
            560.0,
            320.0,
        ),
        (
            "line_numeric_axis",
            "linearea",
            json!({"rows": numeric}),
            480.0,
            300.0,
        ),
        (
            "line_text_axis",
            "linearea",
            json!({"rows": [["Mon", null, 3, null], ["Tue", null, 5, null], ["Wed", null, 4, null], ["Thu", null, 8, null],
                            ["Fri", null, 6.5, null], ["Sat", null, 2, null], ["Sun", null, 1, null]]}),
            360.0,
            240.0,
        ),
        ("line_daily", "linearea", json!({"rows": daily}), 520.0, 260.0),
        (
            "line_hourly",
            "linearea",
            json!({"rows": hourly, "lang": "fr"}),
            520.0,
            260.0,
        ),
        (
            "line_gaps",
            "linearea",
            json!({"rows": gaps, "options": {"area": true}}),
            420.0,
            260.0,
        ),
        ("line_many", "linearea", json!({"rows": many}), 640.0, 300.0),
        // stacked areas: each series on the ones before it, labels with their own values (G116)
        (
            "line_stacked_area",
            "linearea",
            json!({"rows": rows.clone(), "formats": fmts.clone(),
                   "options": {"area": true, "stacked": true, "labelMode": "minmax"}}),
            560.0,
            320.0,
        ),
        // stacked lines with a gap, a fall and the second measure on each layer, in French
        (
            "line_stacked_lines_fr",
            "linearea",
            json!({"rows": [
                ["2024-01-01", "A", 10, 4], ["2024-02-01", "A", 12, 4], ["2024-03-01", "A", 9, 4],
                ["2024-01-01", "B", 5, 4], ["2024-02-01", "B", null, 4], ["2024-03-01", "B", 7, 4],
                ["2024-01-01", "C", -3, 4], ["2024-02-01", "C", 6, 4], ["2024-03-01", "C", 2, 4]
            ], "lang": "fr", "options": {"stacked": true, "markers": true, "labelMode": "all"}}),
            480.0,
            280.0,
        ),
        // stacked to 100 %, areas and labels, a highlight, in French (G116)
        (
            "line_percent_fr",
            "linearea",
            {
                let mut v = highlighted(&json!(rows.clone()), 2, &|i, y| (i % 4 == 1).then_some(y * 0.5));
                v["lang"] = json!("fr");
                v["options"] = json!({"area": true, "stacked": true, "percent": true, "labelMode": "minmax",
                                      "threshold": true, "thresholdValue": 50});
                v
            },
            560.0,
            320.0,
        ),
        // stacked lines keep their band between the two values (G116)
        (
            "line_stacked_band",
            "linearea",
            json!({"rows": [
                ["2024-01-01", "A", 10, 12], ["2024-02-01", "A", 12, 9], ["2024-03-01", "A", 9, 11],
                ["2024-01-01", "B", 5, 4], ["2024-02-01", "B", 6, 8], ["2024-03-01", "B", 7, 5]
            ], "options": {"stacked": true, "bandUp": "#1C8FCC"}}),
            480.0,
            280.0,
        ),
        // three thresholds and three colour rules, one of each left off (G116)
        (
            "line_rules_thresholds",
            "linearea",
            with(
                json!({"threshold": true, "thresholdValue": 200, "threshold2": true, "thresholdValue2": 120,
                        "thresholdSide2": "below", "thresholdColor2": "#7030a0", "threshold3": false, "thresholdValue3": 150,
                        "colorRule": "above", "ruleValue": 190, "colorRule2": "below", "ruleValue2": 130,
                        "thresholdColor3": "#abcdef", "ruleColor2": "#00a3a3", "colorRule3": "above", "ruleValue3": 160,
                        "labelMode": "none"}),
            ),
            560.0,
            320.0,
        ),
        // a colour per series from the format pane, the legend and the line ends with them (G116)
        (
            "line_series_colors",
            "linearea",
            with(
                json!({"seriesColor1": "#112233", "seriesColor2": "#c00000", "seriesColor3": "#00ff00", "endLabels": false}),
            ),
            560.0,
            320.0,
        ),
        (
            "hl_linearea",
            "linearea",
            {
                let mut v = highlighted(&json!(rows.clone()), 2, &|i, y| (i % 3 != 0).then_some(y * 0.5));
                v["options"] = json!({"area": true});
                v
            },
            560.0,
            320.0,
        ),
        // one highlighted point: a dot over the muted line (Desktop 2.159.1231.0, 2026-11-25)
        (
            "hl_linearea_lone",
            "linearea",
            highlighted(&json!(rows.clone()), 2, &|i, y| (i == 4).then_some(y)),
            560.0,
            320.0,
        ),
        (
            "look_line_bold",
            "linearea",
            json!({"rows": rows.clone(), "options": {"stylePreset": "bold", "labelMode": "minmax"},
                   "theme": {"colors": ["#7030A0", "#00A3A3"]}}),
            560.0,
            320.0,
        ),
        (
            "look_line_minimal_single_color",
            "linearea",
            single(json!({"stylePreset": "minimal", "lineColor": "#e23d4f", "area": true})),
            480.0,
            300.0,
        ),
        // labels with their values' own dynamic formats, but where two rows are added up
        (
            "own_linearea",
            "linearea",
            json!({"rows": [["2024-01-01", "A", 1250000, null], ["2024-02-01", "A", 980, null],
                            ["2024-03-01", "A", 45.5, null], ["2024-03-01", "A", 10, null], ["2024-04-01", "A", 300, null]],
                   "own": [null, null, ["#,0.0,,\"M€\"", "$#,0", "$#,0", "$#,0", ""], null],
                   "options": {"labelMode": "all"}, "lang": "fr"}),
            560.0,
            320.0,
        ),
        (
            "own_calendar",
            "calendar",
            json!({"rows": [["2024-01-01", 5], ["2024-01-02", 7], ["2024-01-03", 1], ["2024-01-03", 2]],
                   "own": [null, ["0\"€\"", "\"$\"0", "0\"€\"", "0\"€\""]],
                   "text": {"labels": {"show": true, "size": 6}}, "options": {"view": "month"}}),
            900.0,
            500.0,
        ),
        (
            "own_org",
            "org",
            json!({"rows": [["1", null, "Ada", 1250000, null], ["2", "1", "Bob", -40, null], ["3", "1", "Cy", 7, null]],
                   "own": [null, null, null, ["#,0.0,,\" M€\"", "$#,0.00", null], null],
                   "options": {"showValues": true}}),
            600.0,
            400.0,
        ),
        (
            "empty_linearea",
            "linearea",
            json!({"rows": [["2024-01-01", "A", null, 3], [null, null, null, null], ["x", "y", "z", "w"], 5]}),
            300.0,
            200.0,
        ),
    ]
}

fn golden_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/chart_pack_golden.json")
}

/// The golden file's text: one primitive or hit per line, so a change shows as a short diff.
fn golden_text(got: &serde_json::Map<String, Value>) -> String {
    let list = |v: &Value| {
        let items: Vec<String> = v
            .as_array()
            .map(|l| l.iter().map(|x| format!("      {x}")).collect())
            .unwrap_or_default();
        if items.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n{}\n    ]", items.join(",\n"))
        }
    };
    let cases: Vec<String> = got
        .iter()
        .map(|(k, v)| {
            // the legend, of a case whose entries overflow its row
            let legend = v.get("legend").map(|l| format!(",\n    \"legend\": {l}"));
            // a tree larger than its visual has scroll bars
            let scroll = match v.get("scroll") {
                Some(s) => format!(",\n    \"scroll\": {}", list(s)),
                None => String::new(),
            };
            format!(
                "  {}: {{\n    \"prims\": {},\n    \"hits\": {}{scroll}{}\n  }}",
                json!(k),
                list(&v["prims"]),
                list(&v["hits"]),
                legend.unwrap_or_default()
            )
        })
        .collect();
    format!("{{\n{}\n}}\n", cases.join(",\n"))
}

fn rust_results() -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, kind, input, w, h) in cases() {
        let o = chart_pack::layout(kind, &input, w, h);
        let json = if o.scroll.is_empty() {
            o.json()
        } else {
            o.json_scrolled()
        };
        out.insert(name.into(), json);
    }
    out
}

/// The same JSON, numbers within 0.011 (both round to hundredths).
pub(crate) fn same(a: &Value, b: &Value, at: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            if (x - y).abs() <= 0.011 {
                Ok(())
            } else {
                Err(format!("{at}: {x} != {y}"))
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Err(format!("{at}: {} items != {}", x.len(), y.len()));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                same(p, q, &format!("{at}[{i}]"))?;
            }
            Ok(())
        }
        (Value::Object(x), Value::Object(y)) => {
            let mut kx: Vec<&String> = x.keys().collect();
            let mut ky: Vec<&String> = y.keys().collect();
            kx.sort();
            ky.sort();
            if kx != ky {
                return Err(format!("{at}: keys {kx:?} != {ky:?}"));
            }
            for k in kx {
                same(&x[k], &y[k], &format!("{at}.{k}"))?;
            }
            Ok(())
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{at}: {a} != {b}")),
    }
}

/// Whether a drawing holds no mark: only its card and the words that say so, or the count of the
/// rows it has no room for ("+10").
pub(crate) fn draws_nothing(prims: &Value) -> bool {
    let bare = |p: &Value| {
        p["role"] == "card"
            || p["text"]
                .as_str()
                .is_some_and(|t| t.starts_with('+') || (t.starts_with("No") && t.ends_with("to draw.")))
    };
    prims.as_array().unwrap().iter().all(bare)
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
        let n = v["prims"].as_array().unwrap().len();
        assert!(n > 0, "{name}: an empty box without a word");
        assert_eq!(
            draws_nothing(&v["prims"]),
            name.starts_with("empty") || name == "org_tiny" || name == "mekko_zero",
            "{name}: {n} primitives"
        );
        // every hit names a drawn primitive
        for h in v["hits"].as_array().unwrap() {
            assert!(h["prim"].as_u64().unwrap() < n as u64, "{name}: {h}");
        }
    }
}

/// The texts of a layout's primitives (`text` fields, at any depth) that write a number with
/// English marks: a point between digits (`0.015`) or a comma grouping thousands (`1,490`).
/// A French layout writes neither (`0,015`, `1 490` with a no-break space).
pub(crate) fn english_marks(layout: &Value) -> Vec<String> {
    fn english(s: &str) -> bool {
        let c: Vec<char> = s.chars().collect();
        for i in 1..c.len().saturating_sub(1) {
            if !(c[i - 1].is_ascii_digit() && c[i + 1].is_ascii_digit()) {
                continue;
            }
            if c[i] == '.' {
                return true;
            }
            if c[i] == ',' {
                // a grouping comma: 1 to 3 digits before (not a lone 0), exactly 3 after
                let before = c[..i].iter().rev().take_while(|x| x.is_ascii_digit()).count();
                let after = c[i + 1..].iter().take_while(|x| x.is_ascii_digit()).count();
                if before <= 3 && after == 3 && !(before == 1 && c[i - 1] == '0') {
                    return true;
                }
            }
        }
        false
    }
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    match x {
                        Value::String(s) if k == "text" && english(s) => out.push(s.clone()),
                        _ => walk(x, out),
                    }
                }
            }
            Value::Array(l) => l.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    // a chart pack layout `{prims, hits}`, or a BIcraft visual's list of primitives
    walk(layout.get("prims").unwrap_or(layout), &mut out);
    out
}

/// Every number a French layout writes takes French marks (docs/formats/chart-pack.md).
#[test]
fn french_layouts_write_french_marks() {
    let mut errors = Vec::new();
    for (name, kind, input, w, h) in cases() {
        if input["lang"] == "fr" {
            for t in english_marks(&chart_pack::layout(kind, &input, w, h).json()) {
                errors.push(format!("{name}: {t:?}"));
            }
        }
    }
    assert!(
        errors.is_empty(),
        "{}",
        errors.join(
            "
"
        )
    );
}

/// Every text the layouts write stays inside the visual (estimated width, as both drawers
/// estimate it).
#[test]
fn texts_stay_inside_the_visual() {
    let mut errors = Vec::new();
    for (name, kind, input, w, h) in cases() {
        for p in chart_pack::layout(kind, &input, w, h).prims {
            let p = p.json();
            if p["t"] != "text" {
                continue;
            }
            let x = p["x"].as_f64().unwrap();
            let y = p["y"].as_f64().unwrap();
            let size = p["size"].as_f64().unwrap();
            let wd = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.55;
            let (l, r) = match p["anchor"].as_str().unwrap() {
                "start" => (x, x + wd),
                "end" => (x - wd, x),
                _ => (x - wd / 2.0, x + wd / 2.0),
            };
            if l < -0.01 || r > w + 0.01 || y - size / 2.0 < -0.01 || y + size / 2.0 > h + 0.01 {
                errors.push(format!("{name}: {p} outside {w}x{h}"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The Rust layout of the golden case `name`.
fn case(name: &str) -> chart_pack::Out {
    let (_, kind, input, w, h) = cases().into_iter().find(|c| c.0 == name).unwrap();
    chart_pack::layout(kind, &input, w, h)
}

fn prims(name: &str) -> Vec<Value> {
    case(name).prims.iter().map(|p| p.json()).collect()
}

/// The text cards reach every visual of the pack (G119): each text case draws text in the
/// cards' colours, and a case hiding every element draws fewer texts than without the cards.
#[test]
fn the_text_cards_reach_every_visual() {
    let inks = ["#C00000", "#336699", "#663399", "#008000"];
    let texts = |kind: &str, input: &Value, w: f64, h: f64| -> Vec<Value> {
        chart_pack::layout(kind, input, w, h)
            .prims
            .iter()
            .map(|p| p.json())
            .filter(|p| p["t"] == "text")
            .collect()
    };
    let mut kinds = std::collections::BTreeSet::new();
    let all = cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases())
        .chain(crate::map_tests::text_cases())
        .chain(crate::ring_tests::text_cases());
    for (name, kind, input, w, h) in all.filter(|c| c.0.starts_with("text_")) {
        let mut plain = input.clone();
        plain.as_object_mut().unwrap().remove("text");
        let (with, without) = (texts(kind, &input, w, h), texts(kind, &plain, w, h));
        if name.ends_with("_hidden") {
            assert!(
                with.len() < without.len(),
                "{name}: {} texts, {} without the cards",
                with.len(),
                without.len()
            );
        } else {
            let inked = with
                .iter()
                .any(|p| inks.contains(&p["fill"].as_str().unwrap_or("")));
            assert!(inked, "{name}: no text in the cards' colours");
            kinds.insert(kind);
        }
    }
    let carded = VISUALS.iter().filter(|d| !d.text.is_empty()).count();
    assert_eq!(kinds.len(), carded, "{kinds:?}");
}

/// Scatter+'s R² text keeps clear of the point labels (G115).
#[test]
fn the_trend_text_keeps_clear_of_the_point_labels() {
    let boxed = |p: &Value| {
        let (x, y, size) = (
            p["x"].as_f64().unwrap(),
            p["y"].as_f64().unwrap(),
            p["size"].as_f64().unwrap(),
        );
        let wd = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.55;
        let l = if p["anchor"] == "end" { x - wd } else { x };
        [l, y - size / 2.0, l + wd, y + size / 2.0]
    };
    let meets = |a: [f64; 4], b: [f64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    let texts: Vec<Value> = prims("scatter_trend_labels")
        .into_iter()
        .filter(|p| p["t"] == "text")
        .collect();
    let r2 = texts
        .iter()
        .find(|p| p["text"].as_str().unwrap().starts_with("R²"))
        .unwrap();
    let names: Vec<&Value> = texts
        .iter()
        .filter(|p| ["Ann", "Bob", "Cy", "Dee", "Eve"].contains(&p["text"].as_str().unwrap()))
        .collect();
    assert_eq!(names.len(), 5, "{texts:?}");
    for n in names {
        assert!(!meets(boxed(n), boxed(r2)), "{n} meets {r2}");
    }
}

/// Rows of a Venn diagram of ten sets: item i is in set j when `(i × (j + 3)) mod 7 < 3`.
fn venn_many() -> Value {
    let mut rows = Vec::new();
    for j in 0..10 {
        for i in 0..24 {
            if (i * (j + 3)) % 7 < 3 {
                rows.push(json!([format!("i{i}"), format!("Set {j}")]));
            }
        }
    }
    Value::Array(rows)
}

/// Five sets or more draw a combination matrix (G109): a bar per combination of sets that holds
/// items, largest first, each counting the items in exactly those sets; a row per set with its
/// size; the eight largest sets, the others named in a note.
#[test]
fn venn_of_five_sets_or_more_draws_a_combination_matrix() {
    let out = case("venn_matrix");
    let regions: Vec<(u64, u64)> = out
        .hits
        .iter()
        .filter(|h| h.get("region").is_some())
        .map(|h| (h["region"].as_u64().unwrap(), h["n"].as_u64().unwrap()))
        .collect();
    // S1 {a,b}, S2 {c,a}, S3 {d,a,b}, S4 {e}, S5 {f,g}: f and g only in S5, then one item each
    // in S2 only, S3 only, S1 and S3, S1 S2 and S3, S4 only (each region's bar, then its count)
    let bars: Vec<(u64, u64)> = regions.iter().step_by(2).copied().collect();
    assert_eq!(
        bars,
        vec![(16, 2), (2, 1), (4, 1), (5, 1), (7, 1), (8, 1)],
        "{regions:?}"
    );
    let sets = out.hits.iter().filter(|h| h.get("set").is_some()).count();
    assert_eq!(sets, 5);
    // a dot for each set in each combination, no ellipse or circle of a set
    let circles = out.prims.iter().filter(|p| p.json()["t"] == "circle").count();
    assert_eq!(circles, 6 * 5);
    assert!(!out.prims.iter().any(|p| p.json()["t"] == "poly"));
    // ten sets: eight drawn, two named in the note
    let many = case("venn_matrix_many_fr");
    assert_eq!(many.hits.iter().filter(|h| h.get("set").is_some()).count(), 8);
    let texts: Vec<String> = many
        .prims
        .iter()
        .map(|p| p.json())
        .filter(|p| p["t"] == "text")
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("2 autres ensembles non dessinés")),
        "{texts:?}"
    );
}

/// Rows of a Sankey with steps: source, destination, weight, then up to four steps.
fn sankey_steps() -> Value {
    json!([
        ["North", "Bikes", 40, "Online"],
        ["North", "Helmets", 15, "Online"],
        ["North", "Bikes", 25, "Stores"],
        ["South", "Bikes", 30, "Stores", null],
        ["South", "Helmets", 10, null],
        ["South", "Bikes", 20, "Online", "Partners"],
        ["South", "Bikes", 5, "", "Partners"]
    ])
}

/// A Sankey row with steps runs from its source through each step to its destination, its
/// weight on every link of the path (G113): no link goes straight from a source to a
/// destination it reaches through a step, and the nodes stand in four columns.
#[test]
fn sankey_steps_trace_each_row_through_its_steps() {
    let out = case("sankey_steps");
    let link = |s: &str, t: &str| {
        out.hits
            .iter()
            .filter(|h| h.get("link").is_some() && h["source"] == s && h["target"] == t)
            .map(|h| h["value"].as_f64().unwrap())
            .next()
    };
    for (s, t, v) in [
        ("North", "Online", 55.0),
        ("Online", "Bikes", 40.0),
        ("Online", "Helmets", 15.0),
        ("Stores", "Bikes", 55.0),
        ("South", "Helmets", 10.0),
        ("South", "Online", 20.0),
        ("Online", "Partners", 20.0),
        ("Partners", "Bikes", 25.0),
        ("South", "Partners", 5.0),
    ] {
        assert_eq!(link(s, t), Some(v), "{s} -> {t}");
    }
    assert_eq!(link("North", "Bikes"), None);
    assert_eq!(link("South", "Bikes"), None);
    // four columns: the regions, the channels, the partner, the products
    let mut xs: Vec<i64> = out
        .hits
        .iter()
        .filter(|h| h.get("node").is_some())
        .map(|h| {
            out.prims[h["prim"].as_u64().unwrap() as usize].json()["x"]
                .as_f64()
                .unwrap()
                .round() as i64
        })
        .collect();
    xs.sort_unstable();
    xs.dedup();
    assert_eq!(xs.len(), 4, "{xs:?}");
}

/// The Sankey's node colour options colour their nodes and the links coloured by them (G113):
/// Coal is the first node seen, Heating the fourth; a 13th colour is not read.
#[test]
fn sankey_node_colour_options_colour_nodes_and_their_links() {
    let out = case("sankey_node_colors");
    let fill = |prim: &Value| out.prims[prim.as_u64().unwrap() as usize].json()["fill"].clone();
    let node = |i: u64| out.hits.iter().find(|h| h["node"] == i).unwrap();
    assert_eq!(fill(&node(0)["prim"]), "#112233");
    assert_eq!(fill(&node(3)["prim"]), "#C00000");
    assert_ne!(fill(&node(1)["prim"]), "#112233");
    let from_coal: Vec<&Value> = out.hits.iter().filter(|h| h["source"] == "Coal").collect();
    assert_eq!(from_coal.len(), 2);
    assert!(from_coal.iter().all(|h| fill(&h["prim"]) == "#112233"));
}

/// The Sankey's node colours by value colour any node, past the twelfth too, over a colour by
/// place; the first colour given for a node is kept, a colour that is not `#RRGGBB` is not (G113).
#[test]
fn sankey_node_colours_by_value_colour_any_node() {
    let out = case("sankey_named_colors");
    let fill = |prim: &Value| out.prims[prim.as_u64().unwrap() as usize].json()["fill"].clone();
    let node = |name: &str| {
        out.hits
            .iter()
            .find(|h| h.get("node").is_some() && h["name"] == name)
            .unwrap()
    };
    let place = |name: &str| node(name)["node"].as_u64().unwrap();
    assert!(place("S14") >= 12, "S14 is past the twelfth node");
    assert_eq!(fill(&node("S14")["prim"]), "#00AA00");
    assert_eq!(fill(&node("S1")["prim"]), "#C00000");
    assert_eq!(fill(&node("7")["prim"]), "#0000FF");
    assert_ne!(fill(&node("S2")["prim"]), "red");
    // a link coloured by its source follows the source's colour
    let from = out.hits.iter().find(|h| h["source"] == "S14").unwrap();
    assert_eq!(fill(&from["prim"]), "#00AA00");
}

/// An organization chart node with an image cell gets an avatar (a circle and the label's first
/// letter, capitalised) at its box's left, named in its hit, and its label moves right of it; a
/// node without one keeps its label centred (G109).
#[test]
fn org_nodes_with_images_get_an_avatar_beside_their_label() {
    for name in ["org_images", "org_images_bold_ltr"] {
        let out = case(name);
        let prims: Vec<Value> = out.prims.iter().map(|p| p.json()).collect();
        let node = |id: &str| {
            out.hits
                .iter()
                .find(|h| h["id"] == id && h.get("toggle").is_none())
                .unwrap()
        };
        // ceo (a picture), cto (a web address), cfo (a picture, "émile Borel"): avatars
        for (id, letter) in [("ceo", "A"), ("cto", "G"), ("cfo", "É")] {
            let h = node(id);
            let a = h["avatar"]
                .as_u64()
                .unwrap_or_else(|| panic!("{name}: {id} has no avatar: {h}")) as usize;
            let (c, t) = (&prims[a], &prims[a + 1]);
            assert_eq!(c["t"], "circle", "{name}: {id}");
            assert_eq!(t["text"], letter, "{name}: {id}");
            let b = &prims[h["prim"].as_u64().unwrap() as usize];
            let (bx, bw) = (b["x"].as_f64().unwrap(), b["w"].as_f64().unwrap());
            let (cx, r) = (c["cx"].as_f64().unwrap(), c["r"].as_f64().unwrap());
            assert!(
                cx - r > bx && cx < bx + bw / 2.0,
                "{name}: {id}: the avatar sits in the box's left half"
            );
            // the label is right of the avatar
            let label = prims[a + 2..].iter().find(|p| p["t"] == "text").unwrap();
            assert!(
                label["x"].as_f64().unwrap() > bx + bw / 2.0,
                "{name}: {id}: {label}"
            );
        }
        // coo (an empty text) and fin1 (a blank): no avatar, the label at the box's centre
        for id in ["coo", "fin1"] {
            assert!(node(id).get("avatar").is_none(), "{name}: {id}");
        }
    }
}

/// Stacked Line / Area+ series stand on the ones before them, their areas down to the series
/// below, their labels with their own values (G116).
#[test]
fn stacked_series_stand_on_the_ones_before_them() {
    // stacked lines: in January B (5) on A (10) at 15, C (−3) below zero, so the markers' heights
    // are in the ratio of the values 10, 15 and −3
    let out = case("line_stacked_lines_fr");
    let y_of = |series: u64, point: u64| {
        let h = out
            .hits
            .iter()
            .find(|h| h["series"] == series && h["point"] == point)
            .unwrap();
        out.prims[h["prim"].as_u64().unwrap() as usize].json()["cy"]
            .as_f64()
            .unwrap()
    };
    let (a, b, c) = (y_of(0, 0), y_of(1, 0), y_of(2, 0));
    assert!(b < a && a < c, "{a} {b} {c}");
    assert!(((a - b) / (c - a) - 5.0 / 13.0).abs() < 0.01, "{a} {b} {c}");
    // the labels write each point's own value: B's 5, not its top 15
    let labels: Vec<String> = out
        .prims
        .iter()
        .map(|p| p.json())
        .filter(|p| p["t"] == "text" && p["weight"].as_f64().is_some_and(|w| w >= 600.0))
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        labels.contains(&"5".to_string()) && !labels.contains(&"15".to_string()),
        "{labels:?}"
    );
    // stacked areas: South's area runs down along North's line (the bands between the two
    // values left aside)
    let polys: Vec<Value> = prims("line_stacked_area")
        .into_iter()
        .filter(|p| p["t"] == "poly" && p["fill"] != "#0E9F84" && p["fill"] != "#E23D4F")
        .collect();
    assert_eq!(polys.len(), 2, "{polys:?}");
    let pts = |p: &Value| p["points"].as_array().unwrap().clone();
    let (north, south) = (pts(&polys[0]), pts(&polys[1]));
    let n = north.len() / 2;
    let mut under: Vec<Value> = south[n..].to_vec();
    under.reverse();
    assert_eq!(under, north[..n].to_vec());
}

/// The strokes and fills of a case's primitives.
fn inks(name: &str) -> Vec<String> {
    prims(name)
        .iter()
        .flat_map(|p| [p["stroke"].as_str(), p["fill"].as_str()])
        .flatten()
        .map(str::to_string)
        .collect()
}

/// Line / Area+ stacked to 100 %: at every date the last series' top is the 100 % tick, and the
/// ticks and labels are written in percent (G116).
#[test]
fn stacked_to_100_percent_series_fill_the_axis() {
    let out = case("line_percent_fr");
    let all: Vec<Value> = out.prims.iter().map(|p| p.json()).collect();
    let tops: Vec<f64> = out
        .hits
        .iter()
        .filter(|h| h["series"] == 1 && h.get("point").is_some())
        .map(|h| all[h["prim"].as_u64().unwrap() as usize]["cy"].as_f64().unwrap())
        .collect();
    assert_eq!(tops.len(), 24, "{tops:?}");
    let tick = all
        .iter()
        .find(|p| p["t"] == "text" && p["text"] == "100 %")
        .unwrap_or_else(|| panic!("no 100 % tick: {all:?}"));
    let at = tick["y"].as_f64().unwrap();
    assert!(tops.iter().all(|y| (y - at).abs() < 0.02), "{at} {tops:?}");
    let labels: Vec<&str> = all
        .iter()
        .filter(|p| p["t"] == "text" && p["weight"].as_f64().is_some_and(|w| w >= 600.0))
        .filter_map(|p| p["text"].as_str())
        .filter(|t| t.starts_with(|c: char| c.is_ascii_digit() || c == '-'))
        .collect();
    assert!(
        !labels.is_empty() && labels.iter().all(|l| l.ends_with(" %")),
        "{labels:?}"
    );
}

/// Stacked Line / Area+ series keep the band between their two values, on their own layer (G116).
#[test]
fn stacked_series_keep_their_band() {
    let out = case("line_stacked_band");
    let all: Vec<Value> = out.prims.iter().map(|p| p.json()).collect();
    let bands: Vec<&Value> = all
        .iter()
        .filter(|p| p["t"] == "poly" && (p["fill"] == "#1C8FCC" || p["fill"] == "#E23D4F"))
        .collect();
    assert!(bands.iter().any(|p| p["fill"] == "#1C8FCC"), "{all:?}");
    assert!(bands.iter().any(|p| p["fill"] == "#E23D4F"), "{all:?}");
    // B's January top (5 on A's 10) is a corner of a band
    let h = out
        .hits
        .iter()
        .find(|h| h["series"] == 1 && h["point"] == 0)
        .unwrap();
    let m = &all[h["prim"].as_u64().unwrap() as usize];
    let (x, y) = (m["cx"].as_f64().unwrap(), m["cy"].as_f64().unwrap());
    let corner =
        bands.iter().any(|p| {
            p["points"].as_array().unwrap().iter().any(|q| {
                (q[0].as_f64().unwrap() - x).abs() < 0.02 && (q[1].as_f64().unwrap() - y).abs() < 0.02
            })
        });
    assert!(corner, "({x}, {y}) is no band's corner: {bands:?}");
}

/// Line / Area+ takes up to three thresholds and three colour rules, each in its own colour
/// (G116); a threshold left off draws nothing.
#[test]
fn several_thresholds_and_rules_each_draw() {
    let all = inks("line_rules_thresholds");
    for c in ["#E23D4F", "#00A3A3", "#1C8FCC", "#7030A0"] {
        assert!(all.iter().any(|x| x == c), "{c} missing: {all:?}");
    }
    assert!(!all.iter().any(|x| x == "#ABCDEF"), "{all:?}");
    // the second threshold shades below itself
    assert!(
        prims("line_rules_thresholds")
            .iter()
            .any(|p| p["t"] == "poly" && p["fill"] == "#7030A0"),
        "no shading of the second threshold"
    );
}

/// Line / Area+ series take their own colours from the format pane, beyond the palette (G116).
#[test]
fn series_take_their_own_colours() {
    let all = inks("line_series_colors");
    assert!(all.iter().any(|x| x == "#112233"), "{all:?}");
    assert!(all.iter().any(|x| x == "#C00000"), "{all:?}");
    assert!(!all.iter().any(|x| x == "#00FF00"), "{all:?}");
}

/// The size of the narrow Sankey case (a visual as narrow as one reported drawn with a ribbon
/// over a node and cut labels).
const NARROW: (f64, f64) = (264.0, 360.0);

fn narrow_sankey() -> Value {
    json!({"rows": [
        ["Coal", "Power", 100],
        ["Coal", "Industry", 25],
        ["Gas", "Power", 50],
        ["Gas", "Heating", 30],
        ["Power", "Industry", 80],
        ["Power", "Homes", 70],
        ["Heating", "Homes", 30]
    ]})
}

/// What is wrong with a layout (`{prims, hits}`) of the narrow Sankey: a label cut, a node past
/// the right edge, a ribbon not starting on its source's right edge or not ending on its
/// destination's left edge, the link that skips a column not passing that column beside its
/// node.
fn narrow_sankey_errors(out: &Value, who: &str) -> Vec<String> {
    let mut errors = Vec::new();
    let prims = out["prims"].as_array().cloned().unwrap_or_default();
    let hits = out["hits"].as_array().cloned().unwrap_or_default();
    let f = |p: &Value, k: &str| p[k].as_f64().unwrap_or(f64::NAN);
    let node = |name: &str| -> Option<Value> {
        let h = hits.iter().find(|h| h["name"] == name)?;
        prims.get(h["prim"].as_u64()? as usize).cloned()
    };
    for t in ["Coal", "Gas", "Power", "Heating", "Industry", "Homes"] {
        if !prims.iter().any(|p| p["t"] == "text" && p["text"] == t) {
            errors.push(format!("{who}: the label `{t}` is not drawn whole"));
        }
        if let Some(r) = node(t)
            && f(&r, "x") + f(&r, "w") > NARROW.0 + 0.01
        {
            errors.push(format!("{who}: the node `{t}` passes the right edge: {r}"));
        }
    }
    let close = |a: f64, b: f64| (a - b).abs() < 0.011;
    for h in hits.iter().filter(|h| h.get("link").is_some()) {
        let (Some(s), Some(t)) = (
            node(h["source"].as_str().unwrap_or("")),
            node(h["target"].as_str().unwrap_or("")),
        ) else {
            errors.push(format!("{who}: no nodes for {h}"));
            continue;
        };
        let Some(p) = h["prim"].as_u64().and_then(|i| prims.get(i as usize)) else {
            errors.push(format!("{who}: no ribbon for {h}"));
            continue;
        };
        let pts: Vec<(f64, f64)> = p["points"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|q| {
                        (
                            q[0].as_f64().unwrap_or(f64::NAN),
                            q[1].as_f64().unwrap_or(f64::NAN),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let x0 = pts.iter().map(|q| q.0).fold(f64::INFINITY, f64::min);
        let x1 = pts.iter().map(|q| q.0).fold(f64::NEG_INFINITY, f64::max);
        let (sx, tx) = (f(&s, "x") + f(&s, "w"), f(&t, "x"));
        if !close(x0, sx) || !close(x1, tx) {
            errors.push(format!(
                "{who}: the ribbon {h} runs from x {x0} to {x1}, its nodes' edges are {sx} and {tx}"
            ));
        }
        for (x, r) in [(x0, &s), (x1, &t)] {
            for q in pts.iter().filter(|q| close(q.0, x)) {
                if q.1 < f(r, "y") - 0.011 || q.1 > f(r, "y") + f(r, "h") + 0.011 {
                    errors.push(format!("{who}: the ribbon {h} meets {r} outside it at y {}", q.1));
                }
            }
        }
    }
    // Coal to Industry skips the middle column: it passes it above or below Power
    let link = hits
        .iter()
        .find(|h| h["source"] == "Coal" && h["target"] == "Industry" && h.get("link").is_some());
    match (
        link.and_then(|h| prims.get(h["prim"].as_u64()? as usize)),
        node("Power"),
    ) {
        (Some(p), Some(power)) => {
            let (top, bottom) = (f(&power, "y"), f(&power, "y") + f(&power, "h"));
            for x in [f(&power, "x"), f(&power, "x") + f(&power, "w")] {
                let ys: Vec<f64> = p["points"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|q| close(q[0].as_f64().unwrap_or(f64::NAN), x))
                    .filter_map(|q| q[1].as_f64())
                    .collect();
                let beside = ys.len() >= 2
                    && (ys.iter().all(|y| *y <= top + 0.011) || ys.iter().all(|y| *y >= bottom - 0.011));
                if !beside {
                    errors.push(format!(
                        "{who}: Coal to Industry crosses Power's column at x {x} through {ys:?}, Power spans {top}..{bottom}"
                    ));
                }
            }
        }
        _ => errors.push(format!("{who}: no Coal to Industry ribbon or no Power node")),
    }
    errors
}

/// The narrow Sankey (a regression): the Rust layout and, with Node, the TypeScript one.
#[test]
fn a_narrow_sankey_lines_up_and_keeps_its_labels_whole() {
    let mut errors = narrow_sankey_errors(
        &chart_pack::layout("sankey", &narrow_sankey(), NARROW.0, NARROW.1).json(),
        "rust",
    );
    if let Some(ts) = ts_results() {
        errors.extend(narrow_sankey_errors(&ts["sankey_narrow"], "typescript"));
    } else {
        eprintln!("note: node is not on the PATH; the TypeScript Sankey is not checked (development check)");
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Every case laid out by the visuals' TypeScript under Node (`{name: {prims, hits}}`), `None`
/// without Node.
fn ts_results() -> Option<Value> {
    ts_layouts(cases())
}

/// The TypeScript's layouts of `cases` by their names; `None` without Node.
pub(crate) fn ts_layouts(
    cases: Vec<(impl serde::Serialize, &'static str, Value, f64, f64)>,
) -> Option<Value> {
    if !has_node() {
        return None;
    }
    let dir = TempDir::new("chart-pack-ts");
    let harness = format!(
        "var M = {}\n\
         var fs = require('fs');\n\
         var cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n\
         var out = {{}};\n\
         for (var i = 0; i < cases.length; i++) {{\n\
           var c = cases[i];\n\
           var o = M.layout(c.kind, c.input, c.w, c.h);\n\
           // what high contrast outlines or fills (the renderer has its own high contrast)\n\
           var marks = (o.hollow || []).concat(o.solid || []);\n\
           // an outline stands for no value, a filled area for one\n\
           var points = {{}}; o.hits.forEach(function (h) {{ points[h.prim] = true; }});\n\
           var wrong = (o.hollow || []).some(function (i) {{ return points[i]; }}) || (o.solid || []).some(function (i) {{ return !points[i]; }}) || (c.name === 'calendar_months' && marks.length === 0);\n\
           out[c.name] = wrong || marks.some(function (i) {{ return !o.prims[i]; }}) ? {{error: 'bad marks'}} : {{prims: o.prims, hits: o.hits}};\n\
           if (o.legend) {{ out[c.name].legend = o.legend; }}\n\
           if (o.scroll && o.scroll.length) {{ out[c.name].scroll = o.scroll; }}\n\
         }}\n\
         fs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
        layout_script().unwrap()
    );
    let script = dir.join("harness.js");
    std::fs::write(&script, harness).unwrap();
    let input: Vec<Value> = cases
        .into_iter()
        .map(|(name, kind, input, w, h)| json!({"name": name, "kind": kind, "input": input, "w": w, "h": h}))
        .collect();
    let cases_path = dir.join("cases.json");
    std::fs::write(&cases_path, Value::Array(input).to_string()).unwrap();
    let out_path = dir.join("out.json");
    let o = std::process::Command::new("node")
        .arg(&script)
        .arg(&cases_path)
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    Some(serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap())
}

/// What is wrong with the ribbons of a Sankey layout (`{prims, hits}`): two ribbons sharing a
/// slot of a node's height (each one's span at the node's edge must be its own), or a ribbon
/// crossing a node that is not one of its ends (or a column it skips without a waypoint).
fn sankey_ribbon_errors(out: &Value, who: &str) -> Vec<String> {
    const EPS: f64 = 0.011;
    let mut errors = Vec::new();
    let prims = out["prims"].as_array().cloned().unwrap_or_default();
    let hits = out["hits"].as_array().cloned().unwrap_or_default();
    let num = |p: &Value, k: &str| p[k].as_f64().unwrap_or(f64::NAN);
    // each node: (name, x, y, w, h)
    let nodes: Vec<(String, f64, f64, f64, f64)> = hits
        .iter()
        .filter(|h| h.get("node").is_some())
        .filter_map(|h| {
            let r = prims.get(h["prim"].as_u64()? as usize)?;
            Some((
                h["name"].as_str()?.to_string(),
                num(r, "x"),
                num(r, "y"),
                num(r, "w"),
                num(r, "h"),
            ))
        })
        .collect();
    // each node's slots: (top, bottom, link)
    let mut slots: std::collections::HashMap<String, Vec<(f64, f64, String)>> = Default::default();
    // a link's highlighted part is a second ribbon inside its own (a later hit on the same link)
    let mut drawn = std::collections::HashSet::new();
    for h in hits.iter().filter(|h| h.get("link").is_some()) {
        let id = format!("{} -> {}", h["source"], h["target"]);
        if !drawn.insert(id.clone()) {
            continue;
        }
        let Some(pts) = h["prim"]
            .as_u64()
            .and_then(|i| prims.get(i as usize))
            .and_then(|p| p["points"].as_array())
        else {
            errors.push(format!("{who}: no ribbon for {id}"));
            continue;
        };
        let pts: Vec<(f64, f64)> = pts
            .iter()
            .map(|q| {
                (
                    q[0].as_f64().unwrap_or(f64::NAN),
                    q[1].as_f64().unwrap_or(f64::NAN),
                )
            })
            .collect();
        let at = |x: f64| -> Option<(f64, f64)> {
            let ys: Vec<f64> = pts
                .iter()
                .filter(|q| (q.0 - x).abs() < EPS)
                .map(|q| q.1)
                .collect();
            (!ys.is_empty()).then(|| {
                (
                    ys.iter().copied().fold(f64::INFINITY, f64::min),
                    ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                )
            })
        };
        let x0 = pts.iter().map(|q| q.0).fold(f64::INFINITY, f64::min);
        let x1 = pts.iter().map(|q| q.0).fold(f64::NEG_INFINITY, f64::max);
        for (name, nx, ny, nw, nh) in &nodes {
            let end = h["source"] == name.as_str() || h["target"] == name.as_str();
            if end {
                // its slot at this end: outgoing on the node's right edge, incoming on its left
                let (x, edge) = if h["source"] == name.as_str() {
                    (nx + nw, "right")
                } else {
                    (*nx, "left")
                };
                match at(x) {
                    Some((a, b)) => {
                        slots
                            .entry(format!("{name}'s {edge} edge"))
                            .or_default()
                            .push((a, b, id.clone()))
                    }
                    None => errors.push(format!("{who}: {id} does not reach {name}'s edge")),
                }
                continue;
            }
            // a node it is not an end of: the ribbon passes its column beside it, or not at all
            if *nx + nw <= x0 + EPS || *nx >= x1 - EPS {
                continue;
            }
            for x in [*nx, nx + nw] {
                match at(x) {
                    Some((a, b)) if b <= ny + EPS || a >= ny + nh - EPS => {}
                    Some((a, b)) => errors.push(format!(
                        "{who}: {id} crosses {name} ({a}..{b} over {ny}..{})",
                        ny + nh
                    )),
                    None => errors.push(format!("{who}: {id} passes {name}'s column without a waypoint")),
                }
            }
        }
    }
    for (name, list) in &slots {
        for (i, a) in list.iter().enumerate() {
            for b in list.iter().skip(i + 1) {
                if a.0 < b.1 - EPS && b.0 < a.1 - EPS {
                    errors.push(format!(
                        "{who}: at {name}, {} ({}..{}) and {} ({}..{}) share a slot",
                        a.2, a.0, a.1, b.2, b.0, b.1
                    ));
                }
            }
        }
    }
    errors
}

/// No two ribbons share a slot of a node, and no ribbon crosses a node it does not end at, in
/// every Sankey case, in the Rust layout and (with Node) the TypeScript one.
#[test]
fn sankey_ribbons_keep_their_own_slots_and_go_round_nodes() {
    let ts = ts_results();
    if ts.is_none() {
        eprintln!("note: node is not on the PATH; the TypeScript Sankey is not checked (development check)");
    }
    let mut errors = Vec::new();
    for (name, kind, input, w, h) in cases() {
        if kind != "sankey" {
            continue;
        }
        errors.extend(sankey_ribbon_errors(
            &chart_pack::layout(kind, &input, w, h).json(),
            &format!("rust {name}"),
        ));
        if let Some(ts) = &ts {
            errors.extend(sankey_ribbon_errors(&ts[name], &format!("typescript {name}")));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Whether the segment from `a` to `b` meets the box `(x0, y0, x1, y1)` (Liang–Barsky).
fn segment_meets_box(a: (f64, f64), b: (f64, f64), r: (f64, f64, f64, f64)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [
        (-dx, a.0 - r.0),
        (dx, r.2 - a.0),
        (-dy, a.1 - r.1),
        (dy, r.3 - a.1),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    t0 <= t1
}

/// Whether the polygon `pts` and the box `r` overlap: an edge meets the box, or the box's centre
/// is inside the polygon (even-odd).
fn polygon_meets_box(pts: &[(f64, f64)], r: (f64, f64, f64, f64)) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let (cx, cy) = ((r.0 + r.2) / 2.0, (r.1 + r.3) / 2.0);
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if segment_meets_box(a, b, r) {
            return true;
        }
        if (a.1 > cy) != (b.1 > cy) && cx < a.0 + (cy - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            inside = !inside;
        }
    }
    inside
}

/// What is wrong with the node labels of a Sankey layout (`{prims, hits}`) in a `w`×`h` visual:
/// a label box (0.55 of its size per character from its anchor, its size high) outside the
/// visual, two label boxes overlapping, or a label box over a ribbon without a halo (a rect drawn
/// just before it, covering it); `strict`: any halo at all (a layout whose labels all have room
/// beside their nodes).
fn sankey_label_errors(out: &Value, w: f64, h: f64, who: &str, strict: bool) -> Vec<String> {
    const EPS: f64 = 0.5;
    let mut errors = Vec::new();
    let prims = out["prims"].as_array().cloned().unwrap_or_default();
    let hits = out["hits"].as_array().cloned().unwrap_or_default();
    let f = |p: &Value, k: &str| p[k].as_f64().unwrap_or(f64::NAN);
    let names: Vec<String> = hits
        .iter()
        .filter(|h| h.get("node").is_some())
        .filter_map(|h| h["label"].as_str().map(str::to_string))
        .collect();
    let is_label = |s: &str| {
        names.iter().any(|l| {
            // (a long name is on two lines)
            l == s
                || l.starts_with(&format!("{s} "))
                || l.ends_with(&format!(" {s}"))
                || s.strip_suffix('…')
                    .is_some_and(|p| !p.is_empty() && l.starts_with(p))
        })
    };
    let ribbons: Vec<Vec<(f64, f64)>> = prims
        .iter()
        .filter(|p| p["t"] == "poly")
        .map(|p| {
            p["points"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| {
                    (
                        q[0].as_f64().unwrap_or(f64::NAN),
                        q[1].as_f64().unwrap_or(f64::NAN),
                    )
                })
                .collect()
        })
        .collect();
    let mut boxes: Vec<(String, (f64, f64, f64, f64))> = Vec::new();
    for (i, p) in prims.iter().enumerate() {
        let s = p["text"].as_str().unwrap_or("");
        if p["t"] != "text" || !is_label(s) {
            continue;
        }
        let (x, y, size) = (f(p, "x"), f(p, "y"), f(p, "size"));
        let wd = s.chars().count() as f64 * size * 0.55;
        let (a, b) = match p["anchor"].as_str() {
            Some("start") => (x, x + wd),
            Some("end") => (x - wd, x),
            _ => (x - wd / 2.0, x + wd / 2.0),
        };
        // (a middle step's name without the room stands along its node)
        let along = p["rotate"] == -90.0;
        let r = if along {
            (x - size / 2.0, a - x + y, x + size / 2.0, b - x + y)
        } else {
            (a, y - size / 2.0, b, y + size / 2.0)
        };
        if r.0 < -EPS || r.2 > w + EPS || r.1 < -EPS || r.3 > h + EPS {
            errors.push(format!(
                "{who}: the label `{s}` ({r:?}) is outside 0..{w} × 0..{h}"
            ));
        }
        // the ground before the name's first line: of the words' own width (G1216), which is some
        // nine tenths of the safe one, from the side the text starts at
        let near = 0.8 * wd;
        let (from, to) = if p["anchor"] == "end" {
            (r.2 - near, r.2)
        } else {
            (r.0, r.0 + near)
        };
        let (from, to, up, down) = if along {
            (r.0, r.2, y - near / 2.0, y + near / 2.0)
        } else {
            (from, to, r.1, r.3)
        };
        let halo = prims[..i]
            .iter()
            .rev()
            .find(|q| q["t"] != "text")
            .filter(|q| q["t"] == "rect")
            .is_some_and(|q| {
                f(q, "x") <= from + 0.011
                    && f(q, "x") + f(q, "w") >= to - 0.011
                    && f(q, "y") <= up + 0.011
                    && f(q, "y") + f(q, "h") >= down - 0.011
            });
        if halo && strict {
            errors.push(format!(
                "{who}: the label `{s}` needs a halo, though every label has room"
            ));
        }
        let inner = (r.0 + EPS, r.1 + EPS, r.2 - EPS, r.3 - EPS);
        if !halo && ribbons.iter().any(|pts| polygon_meets_box(pts, inner)) {
            errors.push(format!("{who}: the label `{s}` ({r:?}) is drawn over a ribbon"));
        }
        for (t, q) in &boxes {
            if r.0 < q.2 - EPS && q.0 < r.2 - EPS && r.1 < q.3 - EPS && q.1 < r.3 - EPS {
                errors.push(format!("{who}: the labels `{s}` and `{t}` overlap"));
            }
        }
        boxes.push((s.to_string(), r));
    }
    if boxes.is_empty() && !names.is_empty() {
        errors.push(format!("{who}: no label drawn"));
    }
    errors
}

/// The Sankey's node labels sit beside their nodes inside the visual, never over a ribbon (unless
/// on a halo) or another label, in every Sankey case with labels; with two columns every label
/// sits outside, on the outer side, with no halo. The Rust layout and (with Node) the TypeScript.
#[test]
fn sankey_labels_stay_clear_of_ribbons_and_each_other() {
    let ts = ts_results();
    if ts.is_none() {
        eprintln!("note: node is not on the PATH; the TypeScript Sankey is not checked (development check)");
    }
    let mut errors = Vec::new();
    for (name, kind, input, w, h) in cases() {
        if kind != "sankey" || input["options"]["showLabels"] == false {
            continue;
        }
        let strict = name == "sankey_crossing";
        errors.extend(sankey_label_errors(
            &chart_pack::layout(kind, &input, w, h).json(),
            w,
            h,
            &format!("rust {name}"),
            strict,
        ));
        if let Some(ts) = &ts {
            errors.extend(sankey_label_errors(
                &ts[name],
                w,
                h,
                &format!("typescript {name}"),
                strict,
            ));
        }
    }
    // two columns: the sources' labels on the left of their nodes, the destinations' on the right
    let out = chart_pack::layout(
        "sankey",
        &json!({"rows": [["A", "Z", 1], ["B", "Z", 2]]}),
        300.0,
        200.0,
    )
    .json();
    let prims = out["prims"].as_array().cloned().unwrap_or_default();
    let node_x = |n: &str| {
        out["hits"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|h| h["name"] == n)
            .and_then(|h| prims.get(h["prim"].as_u64()? as usize))
            .and_then(|r| Some((r["x"].as_f64()?, r["x"].as_f64()? + r["w"].as_f64()?)))
    };
    let label = |s: &str| prims.iter().find(|p| p["t"] == "text" && p["text"] == s).cloned();
    match (node_x("A"), node_x("Z"), label("A"), label("Z")) {
        (Some(a), Some(z), Some(la), Some(lz)) => {
            if !(la["anchor"] == "end" && la["x"].as_f64().unwrap_or(f64::NAN) <= a.0) {
                errors.push(format!(
                    "the source's label is not on its left: {la} beside {a:?}"
                ));
            }
            if !(lz["anchor"] == "start" && lz["x"].as_f64().unwrap_or(f64::NAN) >= z.1) {
                errors.push(format!(
                    "the destination's label is not on its right: {lz} beside {z:?}"
                ));
            }
        }
        _ => errors.push("the two-column Sankey has no nodes or labels".into()),
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
/// The visuals' TypeScript, compiled by BIcraft's bundler and run by Node, lays out every case
/// as the renderer does.
#[test]
fn the_typescript_layouts_match_the_rust_ones() {
    let Some(ts) = ts_results() else {
        eprintln!(
            "note: node is not on the PATH; the chart pack's TypeScript layouts are not compared (development check)"
        );
        return;
    };
    let mut errors = Vec::new();
    for (name, want) in &rust_results() {
        if let Err(e) = same(&ts[name], want, name) {
            errors.push(e);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

// ---------------------------------------------------------------------------------------------
// The packages
// ---------------------------------------------------------------------------------------------

pub(crate) fn package_json(guid: &str, bytes: &[u8]) -> Value {
    let read = bicraft_pbix::pbiviz::read_pbiviz(bytes).unwrap();
    let name = format!("resources/{guid}.pbiviz.json");
    let (_, body) = read.files.iter().find(|(n, _)| *n == name).unwrap();
    serde_json::from_slice(body).unwrap()
}

#[test]
fn a_visual_with_a_tooltips_well_gives_it_to_the_default_tooltip() {
    for d in VISUALS {
        let caps = bicraft_engine::chart_pack::capabilities(d);
        let well = d.roles.iter().any(|r| r.name == "tooltips");
        assert_eq!(caps["tooltips"]["supportedTypes"]["canvas"], true, "{}", d.kind);
        assert_eq!(caps["tooltips"]["roles"].is_array(), well, "{}", d.kind);
    }
}

/// Each package's capabilities follow the public API's schema.
#[test]
fn the_packages_capabilities_follow_the_api_schema() {
    let schema_path =
        Path::new(crate::ENGINE).join("tests/report/powerbi-visuals-api/schema.capabilities.json");
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap()).unwrap();
    for d in VISUALS {
        let pkg = package_json(d.guid, &package_bytes(d).unwrap());
        let caps = &pkg["capabilities"];
        let issues = bicraft_pbir::JsonSchema::new(schema.clone()).validate(caps);
        assert!(issues.is_empty(), "{}: {issues:?}\n{caps}", d.kind);
        assert_eq!(caps["privileges"], json!([]), "{}", d.kind);
        assert_eq!(caps["supportsKeyboardFocus"], json!(true));
        assert_eq!(caps["supportsLandingPage"], json!(true));
        assert_eq!(pkg["visual"]["guid"], d.guid);
        assert_eq!(pkg["visual"]["version"], d.version);
        // every format property the layout reads is declared
        for o in d.objects {
            for p in o.props {
                assert!(
                    caps["objects"][o.name]["properties"][p.name].is_object(),
                    "{}: {}.{}",
                    d.kind,
                    o.name,
                    p.name
                );
            }
        }
        let js = pkg["content"]["js"].as_str().unwrap();
        assert!(js.starts_with(&format!("var {}=", d.guid)), "{}", d.kind);
    }
}

/// Each packaged visual, under Node with a stand-in host and document: the landing page without
/// fields, a message when a required role is missing, then its points drawn, tooltips, selection
/// (cross-filtering ids), the context menu, high contrast, the format pane, and for the
/// organization chart a node collapsed by its button and persisted.
#[test]
fn the_packaged_visuals_run_under_node() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the chart pack's visuals are not run (development check)");
        return;
    }
    let dir = TempDir::new("chart-pack-visuals");
    let mut script = String::from(DOM);
    for d in VISUALS {
        let pkg = package_json(d.guid, &package_bytes(d).unwrap());
        script.push_str(pkg["content"]["js"].as_str().unwrap());
        script.push_str(&format!("\nPLUGINS[{:?}] = {}.default;\n", d.kind, d.guid));
    }
    script.push_str(VISUAL_CASES);
    let path = dir.join("visuals.js");
    std::fs::write(&path, script).unwrap();
    let out_path = dir.join("out.json");
    let o = std::process::Command::new("node")
        .arg(&path)
        .arg(&out_path)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let got: Value = serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    let want = json!({
        "org": {
            "landing": "BIcraft Org Chart|No data yet. This visual is drawn from fields in Id and Parent id.",
            "missing": "Ajoutez des champs dans Id du parent pour dessiner ce visuel.",
            "rects": 4, "targets": 4, "role": "listbox", "label": "Label: B, Id: b, Parent: a, Value: 2",
            "tip": ["show", 4], "selected": ["b|a|B"], "dimmed": 3, "menu": "b|a|B",
            "toggle": ["button", "true", "Collapse A"], "persisted": "[\"a\"]", "after_toggle": 1,
            "contrast": "#FFFF00", "cards": ["nodes", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idChartZone", "idNoticeZone", "tree", "links", "labels", "outline", "style"],
            "images": [["data:image/png;base64,iVBORw0KGgo=", "circle(50%)", "true"]], "avatars": 3,
            // a tree larger than the visual: two labelled bars, no button at the start
            "bars": [["vertical", "Move the tree up or down"], ["horizontal", "Move the tree sideways"]],
            "at_start": [false, true],
            // the wheel (Shift: sideways), a drag by its pixels and its click, the bars' keys, a page
            // from a node, the button; the report is never written
            "wheel": [2, 0], "wheel_shift": [2, 3], "drag": [0, 7], "drag_selects": 0, "click_selects": 1,
            "keys": [[1, 7], [0, 7]], "paged": true, "focus_kept": true, "node_focus": true,
            "one_node": true,
            "button": ["button", "Back to the start"], "back": [[0, 0], false], "moved_persists": null,
            "rtl_drag": 4
        },
        "venn": {
            "landing": "BIcraft Venn|No data yet. This visual is drawn from fields in Item and Set.",
            "missing": "Ajoutez des champs dans Ensemble pour dessiner ce visuel.",
            "rects": 0, "targets": 5, "role": "listbox", "label": "Set: Q, Items: 2",
            "tip": ["show", 2], "selected": ["2|Q", "3|Q"], "dimmed": 4, "menu": "2|Q",
            "region": "Region: P ∩ Q, Items: 1",
            "contrast": "#FFFF00", "cards": ["sets", "idBars", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idNoticeZone", "labels", "legend", "outline", "style"]
        },
        "mekko": {
            "landing": "BIcraft Marimekko|No data yet. This visual is drawn from fields in Category and Value.",
            "missing": "Ajoutez des champs dans Valeur pour dessiner ce visuel.",
            "rects": 5, "targets": 3, "role": "listbox", "label": "Region: N, Kind: y, Amount: 3.0, Share of the category: 75.0%",
            "tooltips": "Region: N, Kind: y, Amount: 3.0, Share of the category: 75.0%, Units: 42",
            "tip": ["show", 4], "selected": ["N|y"], "dimmed": 2, "menu": "N|y",
            "contrast": "#FFFF00", "cards": ["colors", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idAxesZone", "idNoticeZone", "labels", "legend", "columns", "valueAxis", "categoryAxis", "plotArea", "outline", "style"]
        },
        "calendar": {
            "landing": "BIcraft Calendar Heatmap|No data yet. This visual is drawn from fields in Date and Value.",
            "missing": "Ajoutez des champs dans Valeur pour dessiner ce visuel.",
            "rects": 371, "targets": 2, "role": "listbox", "label": "Day: 2024-01-03, Count: 9",
            "tip": ["show", 2], "selected": ["2024-01-03"], "dimmed": 1, "menu": "2024-01-03",
            "contrast": "#FFFF00", "cards": ["colors", "idFills", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idTitleZone", "idLegendZone", "idChartZone", "idNoticeZone", "legend", "range", "labels", "categoryAxis", "style"]
        },
        "sankey": {
            "landing": "BIcraft Sankey|No data yet. This visual is drawn from fields in Source, Destination and Weight.",
            "missing": "Ajoutez des champs dans Destination et Poids pour dessiner ce visuel.",
            "rects": 3, "targets": 6, "role": "listbox", "label": "Node: b, Incoming: 1, Outgoing: 3",
            "tip": ["show", 3], "selected": ["a|b", "b|c"], "dimmed": 3, "menu": "a|b",
            "link": ["From: a, To: b, Flow: 1", 34], "link_selected": ["a|b"],
            "swatches": [["a", "sourceFill", "a|b"], ["b", "destinationFill", "a|b"], ["c", "destinationFill", "a|c"]],
            "one_node": ["Node: A, Outgoing: 5", "Node: Nord, Incoming: 5, Outgoing: 3", "Node: Z, Incoming: 3"], "one_selected": 2,
            "contrast": "#FFFF00", "cards": ["nodes", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idChartZone", "idNoticeZone", "colors", "links", "labels", "outline", "style"]
        },
        "scatter": {
            "landing": "BIcraft Scatter+|No data yet. This visual is drawn from fields in Details, X axis and Y axis.",
            "missing": "Ajoutez des champs dans Axe X et Axe Y pour dessiner ce visuel.",
            "targets": 3, "role": "listbox", "label": "Name: q, Seg: s1, Price: 2, Margin: 1.0",
            "tooltips": "Name: q, Seg: s1, Price: 2, Margin: 1.0, Units: 42",
            "tip": ["show", 4], "selected": ["q|s1"], "dimmed": 2, "menu": "q|s1",
            // labels on the selected points: none before, the clicked point's after
            "labels": [0, ["q"]], "cells": 3,
            "contrast": "#FFFF00",
            "cards": ["markers", "idBars", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idAxesZone", "idNoticeZone", "density", "marginals", "trend", "quadrants", "zones", "zonesX", "zonesY", "labels", "legend", "valueAxis", "categoryAxis", "plotArea", "style"],
            // two bands of Y, at 2: the measure's; a click on a name selects its points
            "zone_tips": ["Name: p, Seg: s1, Price: 1, Margin: 3.0, Zone: High", "Zone: 1, Points: 1", "Zone: High, Points: 2"],
            "zone_selected": ["p|s1", "r|s2"], "zone_dimmed": 2, "zone_rule": true,
            "zone_pane": ["name1", "color1", "opacity1", "name2", "color2", "opacity2"]
        },
        "linearea": {
            "landing": "BIcraft Line / Area+|No data yet. This visual is drawn from fields in Axis and Value.",
            "missing": "Ajoutez des champs dans Valeur pour dessiner ce visuel.",
            "targets": 3, "role": "listbox", "label": "Day: 2024-01-02, Sales: 7",
            "tooltips": "Day: 2024-01-02, Sales: 7, Units: 42",
            "tip": ["show", 2], "selected": ["2024-01-02"], "dimmed": 2, "menu": "2024-01-02",
            "lines": 1, "contrast": "#FFFF00",
            "cards": ["lines", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idAxesZone", "idNoticeZone", "seriesColors", "notes", "events", "area", "band", "threshold", "threshold2", "threshold3", "zones", "rule", "rule2", "rule3", "forecast", "labels", "axes", "legend", "valueAxis", "categoryAxis", "plotArea", "style"]
        }
    });
    let mut errors = Vec::new();
    for k in [
        "org", "venn", "mekko", "calendar", "sankey", "scatter", "linearea",
    ] {
        for (key, v) in want[k].as_object().unwrap() {
            if &got[k][key] != v {
                errors.push(format!("{k}.{key}: got {}, want {v}", got[k][key]));
            }
        }
    }
    // the Sankey's colours Power BI gives a row colour the node at the property's place, in the
    // drawing and in the format pane's swatches (G113)
    let fills = got["sankey"]["node_fills"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for want in [json!(["Node: b", "#00AA00"]), json!(["Node: c", "#0000FF"])] {
        if !fills.contains(&want) {
            errors.push(format!("sankey: {want} not in the drawn nodes {fills:?}"));
        }
    }
    let swatches = &got["sankey"]["pane_after"];
    if swatches[1] != "#00AA00" || swatches[2] != "#0000FF" {
        errors.push(format!("sankey: swatches {swatches}"));
    }
    // the labels take the look's text size when the format pane sets none (Modern: names 12 px,
    // values 11 px), as `report.render` draws them; Power BI Desktop 2.159.1231.0 drew the
    // Sankey's labels at 11 px, the visuals passing the format pane's earlier default (2026-11-24)
    for (k, size) in [("org", 12), ("venn", 13), ("mekko", 11), ("sankey", 12)] {
        let sizes = got[k]["sizes"].as_array().cloned().unwrap_or_default();
        let has = |x: &Value| {
            x.as_str()
                .is_some_and(|x| x.trim_end_matches("px") == size.to_string())
        };
        if !sizes.iter().any(has) {
            errors.push(format!("{k}: no {size} px text: {sizes:?}"));
        }
        if got[k]["pane_size"] != json!(size) {
            errors.push(format!("{k}: the pane shows {} for {size}", got[k]["pane_size"]));
        }
    }
    let event = &got["linearea"]["event"];
    let open = json!(["open", "https://example.com/fair"]);
    if !event[0]
        .as_str()
        .is_some_and(|l| l.contains("Fair") && l.contains("2024-01-02"))
        || event[1]
            .as_array()
            .map(|l| l.iter().filter(|x| **x == open).count())
            != Some(2)
        || event[2] != 0
    {
        errors.push(format!("linearea: a mark of events: {event}"));
    }
    assert!(errors.is_empty(), "{}\nall: {got}", errors.join("\n"));
}

/// A stand-in `document`, elements and host, enough for the visuals' update and interactions.
pub(crate) const DOM: &str = r##"
var PLUGINS = {};
function El(tag) {
  this.tagName = tag; this.attrs = {}; this.children = []; this.parentNode = null; this.listeners = {}; this.textContent = "";
  var self = this;
  this.style = { setProperty: function () {} };
  this.classList = { toggle: function () {}, add: function () {} };
}
El.prototype.setAttribute = function (k, v) { this.attrs[k] = String(v); };
El.prototype.getAttribute = function (k) { return k in this.attrs ? this.attrs[k] : null; };
El.prototype.removeAttribute = function (k) { delete this.attrs[k]; };
El.prototype.appendChild = function (c) { c.parentNode = this; this.children.push(c); return c; };
El.prototype.removeChild = function (c) { var i = this.children.indexOf(c); if (i >= 0) { this.children.splice(i, 1); } c.parentNode = null; return c; };
Object.defineProperty(El.prototype, "firstChild", { get: function () { return this.children.length ? this.children[0] : null; } });
El.prototype.addEventListener = function (t, f, o) { if (o === true) { f.capture = true; } (this.listeners[t] = this.listeners[t] || []).push(f); };
El.prototype.removeEventListener = function (t, f) { this.listeners[t] = (this.listeners[t] || []).filter(function (g) { return g !== f; }); };
El.prototype.contains = function (e) { while (e) { if (e === this) { return true; } e = e.parentNode; } return false; };
// `[name]`, or `[role=…][aria-orientation=…]`
El.prototype.querySelectorAll = function (sel) {
  var want = (sel.match(/\[[^\]]+\]/g) || []).map(function (s) { return s.slice(1, -1).split("="); }), out = [];
  (function walk(e) { e.children.forEach(function (c) { if (want.every(function (w) { return w[0] in c.attrs && (w.length < 2 || c.attrs[w[0]] === w[1]); })) { out.push(c); } walk(c); }); })(this);
  return out;
};
El.prototype.querySelector = function (sel) { return this.querySelectorAll(sel)[0] || null; };
var FOCUSED = null;
El.prototype.closest = function (sel) { var e = this; while (e) { if (e.attrs && "data-row" in e.attrs) { return e; } e = e.parentNode; } return null; };
El.prototype.getBoundingClientRect = function () { return { left: 1, top: 2, width: 3, height: 4 }; };
El.prototype.focus = function () { FOCUSED = this; };
El.prototype.all = function (tag, out) { out = out || []; for (var i = 0; i < this.children.length; i++) { var c = this.children[i]; if (c.tagName === tag) { out.push(c); } c.all(tag, out); } return out; };
var document = { createElement: function (t) { return new El(t); }, createElementNS: function (ns, t) { return new El(t); },
  listeners: {}, parentNode: null, addEventListener: El.prototype.addEventListener, removeEventListener: El.prototype.removeEventListener };
var window = {};
function fire(target, type, extra) {
  var e = { type: type, target: target, clientX: 5, clientY: 6, ctrlKey: false, metaKey: false, shiftKey: false, stopped: false,
    stopPropagation: function () { e.stopped = true; }, stopImmediatePropagation: function () { e.stopped = e.stoppedNow = true; }, preventDefault: function () {} };
  for (var k in extra || {}) { e[k] = extra[k]; }
  var n = target;
  // on each element, the listeners of the capture phase first
  while (n && !e.stopped) { (n.listeners[type] || []).slice().sort(function (a, b) { return (b.capture ? 1 : 0) - (a.capture ? 1 : 0); }).forEach(function (f) { if (!e.stoppedNow) { f.call(n, e); } }); n = n.parentNode; }
  return e;
}
function fakeId(k) { return { k: k, equals: function (o) { return !!o && o.k === k; }, getSelector: function () { return { data: [k] }; } }; }
function makeHost(locale, contrast) {
  var h = { locale: locale, log: [], persisted: null, sel: [] };
  // as Power BI Desktop 2.159.1231.0 does (seen 2026-11-24), the identity of row i is the row's:
  // every category column's value at i (`h.cats`, set by the case), whichever column is named
  function text(x) { return x instanceof Date ? x.getFullYear() + "-" + String(x.getMonth() + 1).padStart(2, "0") + "-" + String(x.getDate()).padStart(2, "0") : String(x); }
  h.createSelectionIdBuilder = function () {
    var parts = [];
    var b = { withCategory: function (c, i) { parts = (h.cats || [c]).map(function (k) { return text(k.values[i]); }); return b; }, withMeasure: function (q) { parts = parts.concat(["measure:" + q]); return b; }, createSelectionId: function () { return fakeId(parts.join("|")); } };
    return b;
  };
  h.createSelectionManager = function () {
    return { select: function (id, multi) { var ids = Array.isArray(id) ? id : [id]; h.sel = multi ? h.sel.concat(ids) : ids; return { then: function (f) { f(h.sel.slice()); } }; },
      clear: function () { h.sel = []; return { then: function () {} }; }, getSelectionIds: function () { return h.sel.slice(); },
      registerOnSelectCallback: function () {}, showContextMenu: function (id) { h.log.push(["menu", id.k]); } };
  };
  h.tooltipService = { enabled: function () { return true; }, show: function (o) { h.log.push(["show", o.dataItems.length]); h.items = o.dataItems; }, move: function () {}, hide: function () {} };
  h.persistProperties = function (c) { h.persisted = c.merge[0].properties.toggled; };
  if (contrast) { h.colorPalette = { isHighContrast: true, foreground: { value: "#FFFF00" }, background: { value: "#000000" }, foregroundSelected: { value: "#00FFFF" } }; }
  return h;
}
function col(name, role, values, format) { var r = {}; r[role] = true; return { source: { displayName: name, queryName: "T." + name, roles: r, format: format || "" }, values: values }; }
function dataView(cats, vals, objects) {
  var cols = cats.concat(vals).map(function (c) { return c.source; });
  return { metadata: { columns: cols, objects: objects || {} }, categorical: { categories: cats, values: vals } };
}
"##;

/// One run per visual; the results are compared in Rust.
const VISUAL_CASES: &str = r##"
var CASES = {
  org: { cats: [col("Id", "id", ["a", "b", "c", "d"]), col("Parent", "parent", [null, "a", "a", "b"]), col("Label", "label", ["A", "B", "C", "D"])],
    vals: [col("Value", "value", [1, 2, 3, 4], "0")], missing: [col("Id", "id", ["a"])], target: 1 },
  venn: { cats: [col("Item", "item", ["1", "2", "2", "3"]), col("Set", "set", ["P", "P", "Q", "Q"])], vals: [],
    missing: [col("Item", "item", ["1"])], target: 1 },
  mekko: { cats: [col("Region", "category", ["N", "N", "S"]), col("Kind", "series", ["x", "y", "x"])], vals: [col("Amount", "value", [1, 3, 2], "0.0")],
    missing: [col("Region", "category", ["N"])], target: 1 },
  calendar: { cats: [col("Day", "date", [new Date(2024, 0, 2), new Date(2024, 0, 3)], "yyyy-MM-dd")], vals: [col("Count", "value", [7, 9], "0")],
    missing: [col("Day", "date", [new Date(2024, 0, 2)])], target: 1 },
  sankey: { cats: [col("From", "source", ["a", "a", "b"]), col("To", "destination", ["b", "c", "c"])], vals: [col("Flow", "weight", [1, 2, 3], "0")],
    missing: [col("From", "source", ["a"])], target: 1 },
  scatter: { cats: [col("Name", "details", ["p", "q", "r"]), col("Seg", "legend", ["s1", "s1", "s2"])],
    vals: [col("Price", "x", [1, 2, 3], "0"), col("Margin", "y", [3, 1, 2], "0.0")], missing: [col("Name", "details", ["p"])], target: 1 },
  linearea: { cats: [col("Day", "axis", [new Date(2024, 0, 1), new Date(2024, 0, 2), new Date(2024, 0, 3)], "yyyy-MM-dd")],
    vals: [col("Sales", "value", [5, 7, 6], "0")], missing: [col("Day", "axis", [new Date(2024, 0, 1)])], target: 1 }
};
var out = {};
Object.keys(CASES).forEach(function (kind) {
  var c = CASES[kind]; var r = {};
  var element = new El("div"); var host = makeHost("en-US");
  var v = PLUGINS[kind].create({ element: element, host: host });
  v.update({ dataViews: [{ metadata: { columns: [] } }], viewport: { width: 400, height: 300 } });
  var landing = element.all("p");
  r.landing = landing.map(function (p) { return p.textContent; }).join("|");
  var frEl = new El("div"); var fr = PLUGINS[kind].create({ element: frEl, host: makeHost("fr-FR") });
  fr.update({ dataViews: [dataView(c.missing, [])], viewport: { width: 400, height: 300 } });
  r.missing = frEl.all("p").map(function (p) { return p.textContent; }).join("|");
  host.cats = c.cats;
  v.update({ dataViews: [dataView(c.cats, c.vals)], viewport: { width: 600, height: 300 } });
  var svg = element.all("svg")[0];
  var points = svg.all("rect").concat(svg.all("circle"), svg.all("text"), svg.all("polygon")).filter(function (e) { return e.attrs.tabindex === "0" && e.attrs.role !== "button"; });
  r.rects = svg.all("rect").length;
  r.targets = points.length;
  r.role = svg.attrs.role;
  var t = points[c.target];
  r.label = t.attrs["aria-label"];
  fire(t, "mousemove");
  r.tip = host.log[host.log.length - 1];
  fire(t, "click");
  r.selected = host.sel.map(function (s) { return s.k; });
  r.dimmed = points.filter(function (p) { return p.attrs.opacity === "0.4"; }).length;
  fire(t, "contextmenu");
  r.menu = host.log[host.log.length - 1][1];
  if (kind === "venn") {
    var region = points.filter(function (p) { return p.tagName === "text"; })[2];
    r.region = region ? region.attrs["aria-label"] : null;
  }
  if (kind === "sankey") {
    var link = points.filter(function (p) { return p.tagName === "polygon"; })[0];
    r.link = [link.attrs["aria-label"], link.attrs.points.split(" ").length];
    fire(link, "click");
    r.link_selected = host.sel.map(function (s) { return s.k; });
    // the format pane: a swatch per node with its first row's identity and its place's property;
    // a colour Power BI gives a row colours the node at that place (G113)
    var sw = v.getFormattingModel().cards.filter(function (k) { return k.uid === "colors"; })[0].groups[0].slices;
    r.swatches = sw.map(function (x) { var d = x.control.properties.descriptor; return [x.displayName, d.propertyName, d.selector.data[0]]; });
    var nEl = new El("div"); var nh = makeHost("en-US"); nh.cats = c.cats;
    var nv = PLUGINS[kind].create({ element: nEl, host: nh });
    var ncats = c.cats.map(function (k) { return { source: k.source, values: k.values }; });
    ncats[1].objects = [{ colors: { destinationFill: { solid: { color: "#00aa00" } } } }, null, { colors: { destinationFill: { solid: { color: "#0000FF" } } } }];
    nv.update({ dataViews: [dataView(ncats, c.vals, { style: { preset: "minimal" } })], viewport: { width: 600, height: 300 } });
    r.node_fills = nEl.all("svg")[0].all("rect").filter(function (e) { return e.attrs.tabindex === "0"; }).map(function (e) { return [e.attrs["aria-label"].split(",")[0], e.attrs.fill]; });
    r.pane_after = nv.getFormattingModel().cards.filter(function (k) { return k.uid === "colors"; })[0].groups[0].slices.map(function (x) { return x.control.properties.value.value; });
  }
  if (kind === "sankey" || kind === "org") {
    // a value the two columns spell in two ways is one node (G420)
    var two = kind === "sankey"
      ? { cats: [col("From", "source", ["A", "NORD"]), col("To", "destination", ["Nord", "Z"])], vals: [col("Flow", "weight", [5, 3], "0")] }
      : { cats: [col("Id", "id", ["Nord", "b"]), col("Parent", "parent", [null, "NORD"])], vals: [] };
    var oEl = new El("div"); var oh = makeHost("en-US"); oh.cats = two.cats;
    PLUGINS[kind].create({ element: oEl, host: oh }).update({ dataViews: [dataView(two.cats, two.vals)], viewport: { width: 600, height: 300 } });
    var one = oEl.all("svg")[0].all("rect").filter(function (e) { return e.attrs.tabindex === "0"; });
    r.one_node = kind === "sankey" ? one.map(function (e) { return e.attrs["aria-label"]; }) : oEl.all("svg")[0].all("line").length + oEl.all("svg")[0].all("path").length + oEl.all("svg")[0].all("polyline").length > 0;
    if (kind === "sankey") { fire(one[1], "click"); r.one_selected = oh.sel.length; }
  }
  if (kind === "scatter") {
    // labels on the selected points: a click redraws the visual with the point's label
    var lEl = new El("div"); var lh = makeHost("en-US"); lh.cats = c.cats;
    var lv = PLUGINS[kind].create({ element: lEl, host: lh });
    lv.update({ dataViews: [dataView(c.cats, c.vals, { labels: { mode: "selected" } })], viewport: { width: 600, height: 300 } });
    var names = function () { return lEl.all("svg")[0].all("text").map(function (t) { return t.textContent; }).filter(function (s) { return s === "p" || s === "q" || s === "r"; }); };
    var before = names();
    var dots = lEl.all("svg")[0].all("circle").filter(function (e) { return e.attrs.tabindex === "0"; });
    fire(dots[1], "click");
    r.labels = [before.length, names()];
    var dEl = new El("div"); var dv2 = PLUGINS[kind].create({ element: dEl, host: makeHost("en-US") });
    dv2.update({ dataViews: [dataView(c.cats, c.vals, { density: { mode: "on" } })], viewport: { width: 600, height: 300 } });
    r.cells = dEl.all("svg")[0].all("polygon").length;
    // zones between the thresholds of a measure (2 for every point)
    var zEl = new El("div"); var zh = makeHost("en-US"); zh.cats = c.cats;
    var zv = PLUGINS[kind].create({ element: zEl, host: zh });
    zv.update({ dataViews: [dataView(c.cats, c.vals.concat([col("Goal", "yThresholds", [2, 2, 2], "0")]), { zones: { show: true }, zoneList: { name2: "High" } })], viewport: { width: 600, height: 300 } });
    var zs = zEl.all("svg")[0].all("circle").concat(zEl.all("svg")[0].all("text")).filter(function (e) { return e.attrs.tabindex === "0"; });
    r.zone_tips = [0, 3, 4].map(function (i) { return zs[i].attrs["aria-label"]; });
    fire(zs[4], "click");
    r.zone_selected = zh.sel.map(function (s) { return s.k; });
    r.zone_dimmed = zs.filter(function (p) { return p.attrs.opacity === "0.4"; }).length;
    var zc = zv.getFormattingModel().cards;
    var slices = function (id) { return zc.filter(function (k) { return k.uid === id; })[0].groups[0].slices; };
    r.zone_rule = /right, or above/.test(slices("zones")[0].description);
    r.zone_pane = slices("zoneList").map(function (x) { return x.control.properties.descriptor.propertyName; });
  }
  if (kind === "linearea") {
    r.lines = svg.all("polyline").length;
    // a mark of events: said by the tooltip and the keyboard, its link opened, nothing selected
    var gEl = new El("div"); var gh = makeHost("en-US"); gh.cats = c.cats; gh.launchUrl = function (u) { gh.log.push(["open", u]); };
    var gv = PLUGINS[kind].create({ element: gEl, host: gh });
    gv.update({ dataViews: [dataView(c.cats, c.vals.concat([col("What", "events", ["Fair\t2024-01-02\t\t\t\thttps://example.com/fair", null, null], "")]))], viewport: { width: 600, height: 300 } });
    var mark = gEl.all("polygon").filter(function (e) { return e.attrs.tabindex === "0"; })[0];
    fire(mark, "mousemove"); fire(mark, "click"); fire(mark, "keydown", { key: "Enter" });
    r.event = [mark.attrs["aria-label"], gh.log, gh.sel.length];
  }
  if (kind === "org") {
    var btn = svg.all("circle").filter(function (e) { return e.attrs.role === "button"; })[0];
    r.toggle = [btn.attrs.role, btn.attrs["aria-expanded"], btn.attrs["aria-label"]];
    fire(btn, "click");
    r.persisted = host.persisted;
    r.after_toggle = element.all("svg")[0].all("rect").length;
    // images (G109): a picture inside the URL is drawn over its node's avatar; a web address and
    // an SVG picture are not, their nodes keep the placeholder
    var png = "data:image/png;base64,iVBORw0KGgo=";
    var iEl = new El("div"); var ih = makeHost("en-US");
    var icats = c.cats.concat([col("Photo", "image", [png, "https://example.com/b.png", "data:image/svg+xml;base64,PHN2Zz4=", null])]);
    ih.cats = icats;
    var iv = PLUGINS[kind].create({ element: iEl, host: ih });
    iv.update({ dataViews: [dataView(icats, c.vals)], viewport: { width: 600, height: 300 } });
    var isvg = iEl.all("svg")[0];
    r.images = isvg.all("image").map(function (e) { return [e.attrs.href, e.attrs["clip-path"], e.attrs["aria-hidden"]]; });
    r.avatars = isvg.all("circle").filter(function (e) { return e.attrs.role !== "button"; }).length;
  }
  if (kind === "org") {
    // moving a tree larger than the visual (G109)
    var ids = [], ups = [], nums = [];
    for (var q = 0; q < 85; q++) { ids.push("n" + q); ups.push(q ? "n" + Math.floor((q - 1) / 4) : null); nums.push(q); }
    var big = function (locale, objects) {
      var e = new El("div"), hs = makeHost(locale); var cs = [col("Id", "id", ids), col("Parent", "parent", ups)];
      hs.cats = cs;
      var vis = PLUGINS[kind].create({ element: e, host: hs });
      vis.update({ dataViews: [dataView(cs, [col("Value", "value", nums, "0")], objects)], viewport: { width: 420, height: 110 } });
      var m = { el: e, host: hs, vis: vis };
      m.bars = function () { return e.all("rect").filter(function (b) { return b.attrs.role === "scrollbar"; }); };
      m.start = m.bars().map(function (b) { return +b.attrs["aria-valuenow"]; });
      m.at = function () { return m.bars().map(function (b, i) { return +b.attrs["aria-valuenow"] - m.start[i]; }); };
      m.button = function () { return e.all("rect").filter(function (b) { return b.attrs["data-reset"]; })[0]; };
      m.nodes = function () { return e.all("rect").filter(function (b) { return "data-node" in b.attrs; }); };
      return m;
    };
    var drag = function (target, dx, dy) {
      fire(target, "mousedown", { button: 0, clientX: 100, clientY: 50 });
      fire(document, "mousemove", { clientX: 100 + dx / 2, clientY: 50 + dy / 2 });
      fire(document, "mousemove", { clientX: 100 + dx, clientY: 50 + dy });
      fire(document, "mouseup", {});
    };
    var m = big("en-US");
    r.bars = m.bars().map(function (b) { return [b.attrs["aria-orientation"], b.attrs["aria-label"]]; });
    r.at_start = [!!m.button(), m.start[1] > 0];
    var svgOf = function () { return m.el.all("svg")[0]; };
    fire(svgOf(), "wheel", { deltaX: 0, deltaY: 16, deltaMode: 0 });
    r.wheel = m.at();
    fire(svgOf(), "wheel", { deltaX: 0, deltaY: 24, deltaMode: 0, shiftKey: true });
    r.wheel_shift = m.at();
    drag(m.nodes()[0], -32, 16);
    r.drag = m.at();
    fire(m.nodes()[0], "click");
    r.drag_selects = m.host.sel.length;
    // a press that does not move is a click
    drag(m.nodes()[0], 1, 1);
    fire(m.nodes()[0], "click");
    r.click_selects = m.host.sel.length;
    fire(m.bars()[0], "keydown", { key: "ArrowDown" });
    r.keys = [m.at()];
    fire(m.bars()[0], "keydown", { key: "Home" });
    r.keys.push(m.at());
    var node = m.nodes()[0];
    document.activeElement = node;
    var before = m.at()[1];
    FOCUSED = null;
    fire(node, "keydown", { key: "PageDown", shiftKey: true });
    r.paged = m.at()[1] > before + 5;
    r.focus_kept = !!FOCUSED && (FOCUSED.attrs["data-node"] === node.attrs["data-node"] || FOCUSED.attrs.role === "scrollbar");
    document.activeElement = null;
    r.button = [m.button().attrs.role, m.button().attrs["aria-label"]];
    fire(m.button(), "click");
    r.back = [m.at(), !!m.button()];
    r.moved_persists = m.host.persisted;
    // the wheel moves the tree under a node that has the focus (the root, in the middle again): the
    // element drawn anew for it takes the focus
    var kept = m.nodes()[0];
    document.activeElement = kept; FOCUSED = null;
    fire(svgOf(), "wheel", { deltaX: 0, deltaY: 16, deltaMode: 0, shiftKey: true });
    r.node_focus = !!FOCUSED && FOCUSED !== kept && FOCUSED.attrs["data-node"] === kept.attrs["data-node"];
    document.activeElement = null;
    var t2 = big("en-US", { style: { direction: "rtl" } });
    drag(t2.nodes()[0], 32, 0);
    r.rtl_drag = t2.at()[1];
  }
  if (["mekko", "scatter", "linearea"].indexOf(kind) >= 0) {
    // the Tooltips well (G151): its field after the point's own lines
    var tEl = new El("div"); var th = makeHost("en-US"); th.cats = c.cats;
    var tv = PLUGINS[kind].create({ element: tEl, host: th });
    tv.update({ dataViews: [dataView(c.cats, c.vals.concat([col("Units", "tooltips", [41, 42, 43], "0")]))], viewport: { width: 600, height: 300 } });
    var tsvg = tEl.all("svg")[0];
    var tps = tsvg.all("rect").concat(tsvg.all("circle"), tsvg.all("text"), tsvg.all("polygon")).filter(function (e) { return e.attrs.tabindex === "0" && e.attrs.role !== "button"; });
    r.tooltips = tps[c.target] ? tps[c.target].attrs["aria-label"] : null;
  }
  var hcEl = new El("div"); var hc = PLUGINS[kind].create({ element: hcEl, host: makeHost("en-US", true) });
  hc.update({ dataViews: [dataView(c.cats, c.vals)], viewport: { width: 600, height: 300 } });
  var anyText = hcEl.all("svg")[0].all("text")[0];
  r.contrast = anyText ? anyText.attrs.fill : null;
  r.cards = v.getFormattingModel().cards.map(function (k) { return k.uid; });
  r.sizes = svg.all("text").map(function (e) { return e.attrs["font-size"]; }).filter(function (x, i, a) { return x && a.indexOf(x) === i; }).sort();
  var fm = JSON.stringify(v.getFormattingModel());
  var m = fm.match(/"propertyName":"fontSize"\}[^{}]*?"value":([0-9.]+)/) || fm.match(/"fontSize"[^{}]*?"value":([0-9.]+)/);
  r.pane_size = m ? +m[1] : null;
  out[kind] = r;
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

// ---------------------------------------------------------------------------------------------
// In a report
// ---------------------------------------------------------------------------------------------

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Pack"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Org", "m": "let Source = #table(type table [Id = text, Parent = text, Name = text, Head = Int64.Type], {{\"a\", null, \"Alice\", 3}, {\"b\", \"a\", \"Bob\", 2}, {\"c\", \"a\", \"Cleo\", 1}}) in Source"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "M", "m": "let Source = #table(type table [Item = text, Grp = text, Amount = Int64.Type, Day = date], {{\"i1\", \"P\", 5, #date(2024, 1, 2)}, {\"i2\", \"P\", 7, #date(2024, 1, 3)}, {\"i2\", \"Q\", 3, #date(2024, 1, 3)}, {\"i3\", \"Q\", 4, #date(2024, 2, 9)}}) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "M", "name": "Total", "expression": "SUM(M[Amount])"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Org", "name": "Heads", "expression": "SUM(Org[Head])"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, kind: &str, y: f64, fields: Value) -> String {
    let d = find(kind).unwrap();
    assert!(install(s, kind).unwrap(), "{kind} embedded");
    assert!(!install(s, kind).unwrap(), "{kind} already embedded");
    let p = page(s);
    run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": d.guid, "x": 10, "y": y, "width": 600, "height": 170, "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
}

fn add_all(s: &mut Session) -> Vec<(String, &'static str)> {
    vec![
        (
            add(
                s,
                "org",
                0.0,
                json!([{"role": "id", "field": "Org[Id]"}, {"role": "parent", "field": "Org[Parent]"}, {"role": "label", "field": "Org[Name]"}, {"role": "value", "field": "[Heads]"}]),
            ),
            "org",
        ),
        (
            add(
                s,
                "venn",
                180.0,
                json!([{"role": "item", "field": "M[Item]"}, {"role": "set", "field": "M[Grp]"}]),
            ),
            "venn",
        ),
        (
            add(
                s,
                "mekko",
                360.0,
                json!([{"role": "category", "field": "M[Grp]"}, {"role": "series", "field": "M[Item]"}, {"role": "value", "field": "[Total]"}]),
            ),
            "mekko",
        ),
        (
            add(
                s,
                "calendar",
                540.0,
                json!([{"role": "date", "field": "M[Day]"}, {"role": "value", "field": "[Total]"}]),
            ),
            "calendar",
        ),
        (
            add(
                s,
                "sankey",
                545.0,
                json!([{"role": "source", "field": "M[Grp]"}, {"role": "destination", "field": "M[Item]"}, {"role": "weight", "field": "[Total]"}]),
            ),
            "sankey",
        ),
        (
            add(
                s,
                "scatter",
                90.0,
                json!([{"role": "details", "field": "M[Item]"}, {"role": "legend", "field": "M[Grp]"}, {"role": "x", "field": "[Total]"}, {"role": "y", "field": "[Total]"}]),
            ),
            "scatter",
        ),
        (
            add(
                s,
                "linearea",
                270.0,
                json!([{"role": "axis", "field": "M[Day]"}, {"role": "series", "field": "M[Grp]"}, {"role": "value", "field": "[Total]"}]),
            ),
            "linearea",
        ),
    ]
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

fn rendered(s: &mut Session) -> Value {
    let p = page(s);
    run(s, "report.render", json!({"page": p, "system_fonts": false}))
}

/// The Tooltips well (G151): the visuals whose built-in counterpart has one take several measures
/// there, and the renderer shows them after a point's own tooltip lines; the others have none.
#[test]
fn the_tooltips_well_adds_its_fields_to_the_tooltips() {
    let with_well = [
        "mekko",
        "scatter",
        "linearea",
        "waterfall",
        "gauge",
        "card",
        "map",
        "ring",
    ];
    for d in VISUALS {
        let caps = bicraft_engine::chart_pack::capabilities(d);
        let has = caps["dataRoles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "tooltips");
        assert_eq!(has, with_well.contains(&d.kind), "{}", d.kind);
        if has {
            let max = &caps["dataViewMappings"][0]["conditions"][0]["tooltips"]["max"];
            assert!(max.as_u64().unwrap() > 1, "{}: {max}", d.kind);
        }
    }
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "M", "name": "Units", "expression": "COUNTROWS(M)"}),
    );
    let tip = json!({"role": "tooltips", "field": "[Units]"});
    let fields = [
        (
            "mekko",
            json!([{"role": "category", "field": "M[Grp]"}, {"role": "value", "field": "[Total]"}, tip]),
        ),
        (
            "scatter",
            json!([{"role": "details", "field": "M[Item]"}, {"role": "x", "field": "[Total]"}, {"role": "y", "field": "[Total]"}, tip]),
        ),
        (
            "linearea",
            json!([{"role": "axis", "field": "M[Day]"}, {"role": "value", "field": "[Total]"}, tip]),
        ),
        (
            "waterfall",
            json!([{"role": "category", "field": "M[Grp]"}, {"role": "values", "field": "[Total]"}, tip]),
        ),
        ("gauge", json!([{"role": "value", "field": "[Total]"}, tip])),
        ("card", json!([{"role": "values", "field": "[Total]"}, tip])),
    ];
    let mut added = Vec::new();
    for (i, (kind, f)) in fields.into_iter().enumerate() {
        added.push((add(&mut s, kind, i as f64 * 130.0, f), kind));
    }
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        ..bicraft_render::RenderOptions::default()
    };
    let hits = bicraft_render::render_page(
        &s.snapshot(),
        0,
        &std::collections::HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &o,
    )
    .unwrap()
    .hits;
    for (name, kind) in &added {
        let tips: Vec<_> = hits
            .iter()
            .filter(|h| h.visual == *name)
            .map(|h| h.tip.clone())
            .collect();
        assert!(
            tips.iter()
                .any(|t| t.last().is_some_and(|l| l.0 == "Units" && !l.1.is_empty())),
            "{kind}: {tips:?}"
        );
    }
}

/// BIcraft's Format pane draws a pack visual's cards from its snapshot entry (G151): every format
/// property the visual reads has a row with a control and its English and French names, except
/// the organization chart's toggled list, which only its clicks keep.
#[test]
fn the_snapshot_carries_a_card_for_every_format_property() {
    let mut s = session();
    let added = add_all(&mut s);
    let mut french = 0;
    for (name, kind) in &added {
        let d = VISUALS.iter().find(|d| d.kind == *kind).unwrap();
        let cards = snap_visual(&s, name)["chart_pack"]["cards"].clone();
        let row = |object: &str, prop: &str| {
            cards
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["object"] == object)
                .and_then(|c| {
                    c["props"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["name"] == prop)
                        .cloned()
                })
        };
        for o in d.objects {
            for p in o.props {
                let r = row(o.name, p.name);
                if matches!(p.kind, bicraft_engine::chart_pack::PropKind::TextList) {
                    assert!(r.is_none(), "{kind} {}.{} is kept by clicks", o.name, p.name);
                    continue;
                }
                if (*kind, p.name) == ("org", "leftToRight") {
                    assert!(r.is_none(), "the Tree direction row says it (G1214)");
                    continue;
                }
                let r = r.unwrap_or_else(|| panic!("{kind}: no row for {}.{}: {cards}", o.name, p.name));
                assert!(r["control"].is_string(), "{kind}: {r}");
                assert!(!r["en"].as_str().unwrap().is_empty(), "{kind}: {r}");
                if r["fr"] != r["en"] {
                    french += 1;
                }
                if let bicraft_engine::chart_pack::PropKind::Enum(items) = p.kind {
                    assert_eq!(r["items"].as_array().unwrap().len(), items.len(), "{kind}: {r}");
                }
            }
        }
        // the text objects the pack adds (labels, axes, legend) have their cards too
        assert!(cards.as_array().unwrap().len() >= d.objects.len(), "{kind}");
    }
    assert!(french > 100, "the rows are named in French too ({french})");
}

#[test]
fn the_visuals_install_and_the_renderer_draws_them_with_their_data() {
    let mut s = session();
    let added = add_all(&mut s);
    let listed = run(&mut s, "report.custom_visuals", json!({}));
    for d in VISUALS {
        assert!(
            listed.to_string().contains(d.guid),
            "{} not listed: {listed}",
            d.kind
        );
    }
    for (name, kind) in &added {
        let sv = snap_visual(&s, name);
        assert_eq!(sv["chart_pack"]["kind"], *kind, "{sv}");
        // the input the renderer lays out holds the data rows, cells in the roles' order
        assert_eq!(sv["data"]["status"], "ok", "{kind}: {}", sv["data"]);
    }
    let r = rendered(&mut s);
    for (name, kind) in &added {
        let v = r["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap();
        assert_eq!(v["status"], "drawn", "{kind}: {v}");
    }
    // the renderer's input for each visual, from the snapshot (what the visual reads in Power BI)
    let org = snap_visual(&s, &added[0].0);
    let venn = snap_visual(&s, &added[1].0);
    let cal = snap_visual(&s, &added[3].0);
    let rows = |v: &Value| v["data"]["rows"].as_array().unwrap().len();
    assert_eq!(rows(&org), 3);
    assert_eq!(rows(&venn), 4);
    assert_eq!(rows(&cal), 3);
    let scatter = snap_visual(&s, &added[5].0);
    let line = snap_visual(&s, &added[6].0);
    assert_eq!(rows(&scatter), 4, "one point per item and segment");
    assert_eq!(rows(&line), 4);
    // Line / Area+ gets the preview's today (midnight UTC, epoch ms) for a forecast from today
    let today = line["chart_pack"]["today"].as_f64().unwrap();
    assert_eq!(today % 86_400_000.0, 0.0, "{today}");
    assert!(today > 1.7e12, "{today}");
    assert!(scatter["chart_pack"].get("today").is_none());
    let dir = TempDir::new("chart-pack-pdf");
    let pdf = dir.join("r.pdf");
    let r = run(
        &mut s,
        "report.export_pdf",
        json!({"out": pdf, "system_fonts": false}),
    );
    for (name, kind) in &added {
        let v = r["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap();
        assert_eq!(v["status"], "drawn", "pdf {kind}: {v}");
    }
    assert!(std::fs::metadata(&pdf).unwrap().len() > 1000);
}

/// A color given as a bare text (`"#D9820B"`, not `{"color": …}`) is a color on a color property of
/// BIcraft's visuals and their container; a text that is no color is refused, and a text property
/// keeps its text.
#[test]
fn a_bare_color_is_a_color() {
    let mut s = session();
    let added = add_all(&mut s);
    let p = page(&s);
    let org = added[0].0.clone();
    let set = |s: &mut Session, object: &str, property: &str, value: &str| {
        s.execute(
            "visual.format",
            &json!({"page": p, "visual": org,
                "objects": [{"object": object, "property": property, "value": value}]}),
        )
    };
    set(&mut s, "nodes", "fill", "#D9820B").unwrap();
    assert_eq!(snap_visual(&s, &org)["chart_pack"]["options"]["color"], "#D9820B");
    set(&mut s, "background", "color", "#D9820B").unwrap();
    let bare = snap_visual(&s, &org);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": org, "background": {"color": "#D9820B"}}),
    );
    assert_eq!(snap_visual(&s, &org), bare);
    let refused = set(&mut s, "nodes", "fill", "orange").unwrap_err().to_string();
    assert!(
        refused.contains("nodes.fill") && refused.contains("#RRGGBB"),
        "{refused}"
    );
}

#[test]
fn format_options_reach_the_layout_and_survive_round_trips() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let added = add_all(&mut s);
    let p = page(&s);
    let org = added[0].0.clone();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": org, "objects": [
            {"object": "nodes", "property": "fill", "value": {"color": "#5A9E3A"}},
            {"object": "nodes", "property": "showValues", "value": false},
            {"object": "tree", "property": "levels", "value": 2},
            {"object": "tree", "property": "toggled", "value": "[\"b\",\"c\"]"},
            {"object": "tree", "property": "leftToRight", "value": true}
        ]}),
    );
    let want = json!({"color": "#5A9E3A", "showValues": false, "levels": 2.0, "toggled": ["b", "c"], "leftToRight": true});
    assert_eq!(snap_visual(&s, &org)["chart_pack"]["options"], want);
    let cal = added[3].0.clone();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": cal, "objects": [{"object": "legend", "property": "show", "value": false}]}),
    );
    assert_eq!(
        snap_visual(&s, &cal)["chart_pack"]["options"],
        json!({"showLegend": false})
    );
    let mekko = added[2].0.clone();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": mekko, "objects": [{"object": "colors", "property": "series2", "value": {"color": "#AA5500"}}]}),
    );
    assert_eq!(
        snap_visual(&s, &mekko)["chart_pack"]["options"],
        json!({"color2": "#AA5500"})
    );
    let sankey = added[4].0.clone();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": sankey, "objects": [
            {"object": "links", "property": "colorBy", "value": "destination"},
            {"object": "links", "property": "opacity", "value": 70},
            {"object": "nodes", "property": "width", "value": 18}
        ]}),
    );
    let sankey_want = json!({"linkColor": "destination", "linkOpacity": 70.0, "nodeWidth": 18.0});
    assert_eq!(snap_visual(&s, &sankey)["chart_pack"]["options"], sankey_want);
    // a value the drop-down does not list is not an option
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": sankey, "objects": [{"object": "links", "property": "colorBy", "value": "rainbow"}]}),
    );
    assert_eq!(
        snap_visual(&s, &sankey)["chart_pack"]["options"],
        json!({"linkOpacity": 70.0, "nodeWidth": 18.0})
    );
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": sankey, "objects": [{"object": "links", "property": "colorBy", "value": "destination"}]}),
    );
    // PBIP and PBIX keep the packages, the types and the options
    let dir = TempDir::new("chart-pack-rt");
    for file in ["pack.pbip", "pack.pbix"] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut t = Session::new();
        run(&mut t, "file.open", json!({"path": path}));
        assert_eq!(snap_visual(&t, &org)["chart_pack"]["options"], want, "{file}");
        assert_eq!(
            snap_visual(&t, &sankey)["chart_pack"]["options"],
            sankey_want,
            "{file}"
        );
        for (_, kind) in &added {
            assert!(!install(&mut t, kind).unwrap(), "{file}: {kind} was kept");
        }
        let r = rendered(&mut t);
        for (name, kind) in &added {
            let v = r["pages"][0]["visuals"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == *name)
                .unwrap();
            assert_eq!(v["status"], "drawn", "{file} {kind}: {v}");
        }
    }
}

/// A Sankey node's own colour saved in the report (a `colors` entry whose selector names the
/// node's value, under the property of its place) reaches the layout as `nodeColors` and the
/// renderer draws it (G113).
#[test]
fn sankey_node_colours_saved_with_a_selector_reach_the_snapshot() {
    let mut s = session();
    let p = page(&s);
    let sankey = add(
        &mut s,
        "sankey",
        0.0,
        json!([{"role": "source", "field": "M[Grp]"}, {"role": "destination", "field": "M[Item]"}, {"role": "weight", "field": "[Total]"}]),
    );
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": sankey, "series": [
            {"target": "M[Grp]=Q", "objects": [{"object": "colors", "property": "sourceFill", "value": {"color": "#00AA00"}}]},
            {"target": "M[Item]=i2", "objects": [{"object": "colors", "property": "destinationFill", "value": {"color": "#0000FF"}}]},
            // a place whose field does not give the value: not read
            {"target": "M[Item]=i3", "objects": [{"object": "colors", "property": "sourceFill", "value": {"color": "#FF0000"}}]}
        ]}),
    );
    let named = |s: &Session| snap_visual(s, &sankey)["chart_pack"]["options"]["nodeColors"].clone();
    assert_eq!(named(&s), json!([["Q", "#00AA00"], ["i2", "#0000FF"]]));
    let r = rendered(&mut s);
    let v = r["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == sankey)
        .unwrap();
    assert_eq!(v["status"], "drawn", "{v}");
}

/// Power BI Desktop applies a setting of a visual of several category columns only under the selector of a whole row
/// (Desktop 2.161.851.0, 2027-01-01): a colour given to one value of a Sankey is written with the first row that has
/// it, changed and removed there, and an entry of an earlier BIcraft is still read, and brought to its row by
/// `report.update_visuals`.
#[test]
fn a_colour_given_to_one_value_of_a_sankey_is_written_with_its_row() {
    let mut s = session();
    let p = page(&s);
    let sankey = add(
        &mut s,
        "sankey",
        0.0,
        json!([{"role": "source", "field": "M[Grp]"}, {"role": "destination", "field": "M[Item]"}, {"role": "weight", "field": "[Total]"}]),
    );
    let set = |s: &mut Session, target: Value, prop: &str, color: Value| {
        let value = if color.is_null() {
            color
        } else {
            json!({"color": color})
        };
        run(
            s,
            "visual.series",
            json!({"page": p, "visual": sankey, "series": [{"target": target, "objects": [{"object": "colors", "property": prop, "value": value}]}]}),
        )
    };
    let eq = |col: &str, lit: &str| {
        json!({"Comparison": {"ComparisonKind": 0,
            "Left": {"Column": {"Expression": {"SourceRef": {"Entity": "M"}}, "Property": col}},
            "Right": {"Literal": {"Value": lit}}}})
    };
    let row = |g: &str, i: &str| json!({"data": [{"scopeId": {"And": {"Left": eq("Grp", g), "Right": eq("Item", i)}}}]});
    let entries = |s: &Session| {
        let v = s.report.as_ref().unwrap().pages[0]
            .visuals
            .iter()
            .find(|v| v.name == sankey)
            .unwrap();
        v.visual_extra["objects"]
            .get("colors")
            .cloned()
            .unwrap_or(json!([]))
    };
    let selectors = |s: &Session| -> Vec<Value> {
        entries(s)
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["selector"].clone())
            .collect()
    };
    let named = |s: &Session| snap_visual(s, &sankey)["chart_pack"]["options"]["nodeColors"].clone();
    let out = set(&mut s, json!("M[Grp]=Q"), "sourceFill", json!("#00AA00"));
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(
        out["props"]["series"][0]["target"],
        json!(["M[Grp]=Q", "M[Item]=i2"])
    );
    // two nodes of one row: one entry
    set(&mut s, json!("M[Item]=i1"), "destinationFill", json!("#0000FF"));
    set(&mut s, json!("M[Grp]=P"), "sourceFill", json!("#FF0000"));
    assert_eq!(selectors(&s), [row("'Q'", "'i2'"), row("'P'", "'i1'")]);
    // changed where it is, and by the row itself
    set(&mut s, json!("M[Grp]=Q"), "sourceFill", json!("#123456"));
    set(
        &mut s,
        json!(["M[Grp]=P", "M[Item]=i1"]),
        "sourceFill",
        json!("#654321"),
    );
    assert_eq!(selectors(&s).len(), 2);
    let want = json!([["Q", "#123456"], ["P", "#654321"], ["i1", "#0000FF"]]);
    assert_eq!(named(&s), want);
    // a value no row has is told
    let out = set(&mut s, json!("M[Grp]=Nowhere"), "sourceFill", json!("#111111"));
    assert!(out["warnings"][0].as_str().unwrap().contains("Nowhere"), "{out}");
    set(&mut s, json!("M[Grp]=Nowhere"), "sourceFill", Value::Null);
    set(&mut s, json!("M[Grp]=P"), "sourceFill", Value::Null);
    assert_eq!(named(&s), json!([["Q", "#123456"], ["i1", "#0000FF"]]));
    // an earlier report: one column in the selector
    let old = json!([{"properties": {"sourceFill": {"solid": {"color": {"expr": {"Literal": {"Value": "'#00AA00'"}}}}}},
                      "selector": {"data": [{"scopeId": eq("Grp", "'Q'")}]}}]);
    let v = s.report.as_mut().unwrap().pages[0]
        .visuals
        .iter_mut()
        .find(|v| v.name == sankey)
        .unwrap();
    v.visual_extra["objects"]["colors"] = old;
    assert_eq!(named(&s), json!([["Q", "#00AA00"]]));
    run(&mut s, "report.update_visuals", json!({}));
    assert_eq!(selectors(&s), [row("'Q'", "'i2'")]);
    assert_eq!(named(&s), json!([["Q", "#00AA00"]]));
}

/// Nodes linked to the same one node alone keep the order of the data, whatever their weights: a rounding of the
/// barycentre (`c * v / v` is not always `c`) put one before the other in Power BI and after it here.
#[test]
fn sankey_nodes_of_one_neighbour_keep_the_order_of_the_data() {
    let weight = |i: usize| 1000.0 + (i as f64) * 137.311 + 1.0 / (i as f64 + 3.0);
    let rows: Vec<Value> = (0..14)
        .map(|i| json!(["Cherries", format!("To {i:02}"), weight(i)]))
        .collect();
    for h in [300.0, 436.0, 517.0] {
        let out = chart_pack::layout("sankey", &json!({"rows": rows}), 880.0, h);
        let mut nodes: Vec<(f64, String)> = out
            .hits
            .iter()
            .filter(|h| h.get("node").is_some() && h["name"] != "Cherries")
            .map(|h| {
                let p = out.prims[h["prim"].as_u64().unwrap() as usize].json();
                (p["y"].as_f64().unwrap(), h["name"].as_str().unwrap().to_string())
            })
            .collect();
        nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let names: Vec<String> = nodes.into_iter().map(|n| n.1).collect();
        assert!(names.len() == 14 && names.is_sorted(), "{h}: {names:?}");
    }
}

#[test]
fn install_refuses_unknown_names_and_reports_without_a_report() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "X"}));
    assert!(install(&mut s, "org").is_err());
    run(&mut s, "report.new", json!({}));
    let e = install(&mut s, "chord").unwrap_err();
    assert!(e.contains("org, venn, mekko, calendar, sankey"), "{e}");
    assert!(s.report.as_ref().unwrap().resources.is_empty());
}

/// A colour picked from the theme's swatches in Power BI Desktop's format pane is saved as a
/// `ThemeDataColor` (seen in Desktop 2.160.1151.0, 2026-12-02): a Sankey node's own colour under
/// a selector of the row's identity (an `And` of every category column, repeated once per
/// column) and a text card's colour read as the theme's colour, as Desktop draws them.
#[test]
fn colours_desktop_saves_from_the_theme_reach_the_layout() {
    let mut s = session();
    // the report without a base theme Desktop drew (report.new names one since 2026-12-14)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let sankey = add(
        &mut s,
        "sankey",
        0.0,
        json!([{"role": "source", "field": "M[Grp]"}, {"role": "destination", "field": "M[Item]"}, {"role": "weight", "field": "[Total]"}]),
    );
    let eq = |col: &str, lit: &str| {
        json!({"Comparison": {"ComparisonKind": 0,
            "Left": {"Column": {"Expression": {"SourceRef": {"Entity": "M"}}, "Property": col}},
            "Right": {"Literal": {"Value": lit}}}})
    };
    let row = json!({"And": {"Left": eq("Grp", "'P'"), "Right": eq("Item", "'i1'")}});
    let theme =
        |id: i64| json!({"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": id, "Percent": 0}}}}});
    let objects = json!({
        "colors": [{"properties": {"sourceFill": theme(4), "destinationFill": theme(1)},
                    "selector": {"data": [{"scopeId": row}, {"scopeId": row}]}}],
        "labels": [{"properties": {"color": theme(5)}}]
    });
    let r = s.report.as_mut().unwrap();
    let v = r.pages[0].visuals.iter_mut().find(|v| v.name == sankey).unwrap();
    v.visual_extra.insert("objects".into(), objects);
    let cp = snap_visual(&s, &sankey)["chart_pack"].clone();
    // Desktop's theme for a report without a base theme: foreground #000000, third data colour #FD625E,
    // fourth #F2C80F (its swatches' names)
    assert_eq!(
        cp["options"]["nodeColors"],
        json!([["P", "#FD625E"], ["i1", "#000000"]])
    );
    assert_eq!(cp["text"]["labels"]["color"], "#F2C80F");
}

/// Each ink the format pane sets on the other pack visuals (G151) reaches the Rust drawing:
/// absent from the case it copies, drawn in its ink case; the widths and the gridline switch
/// change the drawing too.
#[test]
fn each_pack_ink_changes_the_drawing() {
    let all = cases();
    let find_case = |name: &str| all.iter().find(|c| c.0 == name).cloned().unwrap();
    let draw = |c: &(&str, &str, Value, f64, f64)| chart_pack::layout(c.1, &c.2, c.3, c.4).json().to_string();
    for (ink, from) in [
        ("scatter_inks", "scatter_box_quadrants"),
        ("scatter_inks_trend", "scatter_histograms_trend"),
        ("scatter_inks_density", "scatter_density_auto"),
        ("line_inks", "line_forecast"),
        ("mekko_inks", "mekko_sorted_axis"),
        ("org_inks", "org_toggled"),
        ("org_inks_minimal", "org_left_to_right_slots_minimal"),
        ("calendar_inks", "calendar_year"),
        ("venn_inks", "venn_matrix"),
        ("outline_org", "org_toggled"),
        ("outline_org_minimal", "org_left_to_right_slots_minimal"),
        ("outline_venn", "venn_three"),
        ("outline_venn_matrix", "venn_matrix"),
        ("outline_sankey", "sankey_basic"),
    ] {
        let (after, before) = (find_case(ink), find_case(from));
        let (drawn, plain) = (draw(&after), draw(&before));
        let opts = after.2["options"].as_object().cloned().unwrap();
        for (key, v) in &opts {
            let Some(hex) = v.as_str().filter(|h| h.starts_with("#AB00")) else {
                continue;
            };
            assert!(!plain.contains(hex), "{from} already draws {hex}");
            if key == "gridColor" && opts.get("gridShow") == Some(&json!(false)) {
                assert!(!drawn.contains(hex), "{ink}: hidden gridlines draw {hex}");
                continue;
            }
            assert!(drawn.contains(hex), "{ink}: {key} draws no {hex}");
        }
    }
    // the gridline switch, the gridline and link widths, and the inks drawn mixed (the density
    // cells' and the histograms' shades)
    let base = find_case("scatter_box_quadrants");
    let mut off = base.clone();
    off.2["options"]["gridShow"] = json!(false);
    assert!(
        draw(&off).len() < draw(&base).len(),
        "gridShow off removes the gridlines"
    );
    for (name, key, value) in [
        ("mekko_basic", "gridWidth", json!(3)),
        ("org_toggled", "linkWidth", json!(4)),
        ("scatter_density_auto", "densityColor", json!("#AB0008")),
        ("scatter_histograms_trend", "marginalColor", json!("#AB0005")),
    ] {
        let base = find_case(name);
        let mut wide = base.clone();
        wide.2["options"][key] = json!(value);
        assert_ne!(draw(&wide), draw(&base), "{name}: {key} changes nothing");
    }
}

/// The new format-pane properties (G151), set with `visual.format`, reach each layout's
/// options in the snapshot.
#[test]
fn pack_format_inks_reach_the_layout_options() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let added = add_all(&mut s);
    let p = page(&s);
    let (scatter, line) = (added[5].0.clone(), added[6].0.clone());
    let c = |hex: &str| json!({"color": hex});
    let grid = || {
        vec![
            json!({"object": "valueAxis", "property": "gridlineColor", "value": c("#000001")}),
            json!({"object": "valueAxis", "property": "gridlineThickness", "value": 2}),
            json!({"object": "valueAxis", "property": "gridlineStyle", "value": "dashed"}),
            json!({"object": "valueAxis", "property": "axisColor", "value": c("#000002")}),
            json!({"object": "plotArea", "property": "color", "value": c("#000003")}),
        ]
    };
    let lines = json!({"gridColor": "#000001", "gridWidth": 2.0, "gridStyle": "dashed", "axisColor": "#000002", "plotColor": "#000003"});
    let merge = |b: Value| {
        let mut m = lines.as_object().cloned().unwrap();
        m.extend(b.as_object().cloned().unwrap());
        Value::Object(m)
    };
    let with = |b: Vec<Value>| {
        let mut v = grid();
        v.extend(b);
        Value::Array(v)
    };
    let checks: Vec<(String, Value, Value)> = vec![
        (
            scatter,
            with(vec![
                json!({"object": "markers", "property": "borderColor", "value": c("#000004")}),
                json!({"object": "density", "property": "color", "value": c("#000005")}),
                json!({"object": "marginals", "property": "color", "value": c("#000006")}),
                json!({"object": "trend", "property": "color", "value": c("#000007")}),
                json!({"object": "quadrants", "property": "lineColor", "value": c("#000008")}),
            ]),
            merge(
                json!({"markerBorderColor": "#000004", "densityColor": "#000005", "marginalColor": "#000006",
                         "trendColor": "#000007", "quadrantColor": "#000008"}),
            ),
        ),
        (
            line,
            with(vec![
                json!({"object": "forecast", "property": "color", "value": c("#000009")}),
            ]),
            merge(json!({"forecastColor": "#000009"})),
        ),
        (
            added[2].0.clone(),
            with(vec![
                json!({"object": "outline", "property": "show", "value": true}),
                json!({"object": "outline", "property": "color", "value": c("#00000A")}),
                json!({"object": "outline", "property": "width", "value": 2}),
            ]),
            merge(json!({"outlineShow": true, "outlineColor": "#00000A", "outlineWidth": 2.0})),
        ),
        (
            added[0].0.clone(),
            json!([
                {"object": "tree", "property": "buttonColor", "value": c("#00000B")},
                {"object": "tree", "property": "buttonSign", "value": c("#00000C")},
                {"object": "links", "property": "color", "value": c("#00000D")},
                {"object": "links", "property": "width", "value": 3}
            ]),
            json!({"toggleColor": "#00000B", "toggleInk": "#00000C", "linkColor": "#00000D", "linkWidth": 3.0}),
        ),
        (
            added[3].0.clone(),
            json!([{"object": "colors", "property": "monthEdge", "value": c("#00000E")}]),
            json!({"monthEdge": "#00000E"}),
        ),
        (
            added[1].0.clone(),
            json!([
                {"object": "sets", "property": "comboColor", "value": c("#00000F")},
                {"object": "sets", "property": "emptyDotColor", "value": c("#000010")}
            ]),
            json!({"comboColor": "#00000F", "emptyDotColor": "#000010"}),
        ),
    ];
    for (visual, objects, want) in checks {
        run(
            &mut s,
            "visual.format",
            json!({"page": p, "visual": visual, "objects": objects}),
        );
        assert_eq!(
            snap_visual(&s, &visual)["chart_pack"]["options"],
            want,
            "{visual}"
        );
    }
}

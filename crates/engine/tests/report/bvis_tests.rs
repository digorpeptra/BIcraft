//! BIcraft's own chart visuals (docs/formats/bicraft-visuals.md): the golden comparison of the
//! two layouts of each, the renderer's Rust (`bicraft_render::bvis`) against `bvis_golden.json`
//! and the visual's TypeScript (compiled by BIcraft's own bundler) against the Rust, run with
//! Node when Node is on the PATH (a development check; it prints a note and passes without
//! Node); the packages' capabilities against the API schema; and `visual.set_bicraft_visual`:
//! the package embedded, fields converted, options checked, the renderer and PDF export drawing
//! the visual, PBIP and PBIX round trips. `BICRAFT_BLESS=1` rewrites the golden file.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_engine::bvis::{DEFS, def, layout_script, package_bytes};
use bicraft_render::bvis;
use serde_json::{Value, json};

use crate::chart_pack_tests::english_marks;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn fails(s: &mut Session, id: &str, params: Value) -> String {
    let before = s.report.clone();
    let err = s
        .execute(id, &params)
        .expect_err(&format!("{id} {params} should fail"));
    assert_eq!(s.report, before, "{id} changed the report although it failed");
    err
}

// ---------------------------------------------------------------------------------------------
// Golden layouts
// ---------------------------------------------------------------------------------------------

fn col(role: &str, name: &str, values: Value) -> Value {
    json!({"role": role, "name": name, "values": values})
}

/// A value column with its `highlights` (another visual's selection highlighting the visual,
/// docs/formats/bicraft-visuals.md "Highlights").
fn hl_col(role: &str, name: &str, values: Value, highlights: Value) -> Value {
    json!({"role": role, "name": name, "values": values, "highlights": highlights})
}

/// A value column with each row's own format string (a measure whose format is dynamic).
fn own_col(role: &str, name: &str, values: Value, formats: Value) -> Value {
    json!({"role": role, "name": name, "values": values, "formats": formats})
}

/// The cases: a kind, data, options and a size.
pub(crate) fn cases() -> Vec<(&'static str, &'static str, Value, Value, f64, f64)> {
    let amounts: Vec<f64> = (0..30).map(|i| f64::from((i * 37) % 97) + 0.5).collect();
    let weights: Vec<Value> = (0..30)
        .map(|i| if i % 7 == 3 { json!(null) } else { json!(1 + i % 4) })
        .collect();
    let hist = json!({"columns": [col("values", "Amount", json!(amounts)), col("frequency", "Rows", json!(weights))]});
    let distinct = json!({"columns": [col("values", "Score", json!([1, 2, 2.5, 3, 4, 7, 8, 8.5, 9, 10]))]});
    let bullets = json!({"columns": [
        col("category", "Region", json!(["North", "South", "East and West"])),
        col("value", "Sales", json!([270, 120, 310])),
        col("target", "Target", json!([250, 200, null]))
    ]});
    let banded = json!({"columns": [
        col("value", "Score", json!([72.5])),
        col("bands", "Poor", json!([40])),
        col("bands", "Good", json!([80])),
        col("target", "Goal", json!([75])),
        col("maximum", "Max", json!([100]))
    ]});
    let negative = json!({"columns": [
        col("category", "K", json!(["a", "b"])),
        col("value", "Margin", json!([-30, 45])),
        col("target", "Goal", json!([10, 40]))
    ]});
    let mut cats = Vec::new();
    let mut items = Vec::new();
    let mut vals = Vec::new();
    for (g, n) in [("Alpha", 9), ("Beta", 6), ("Gamma", 1)] {
        for i in 0..n {
            cats.push(json!(g));
            items.push(json!(format!("{g}{i}")));
            vals.push(json!(f64::from(i * i) + if g == "Beta" { 10.0 } else { 0.0 }));
        }
    }
    vals[8] = json!(250);
    let boxes = json!({"columns": [col("category", "Group", json!(cats)), col("sample", "Item", json!(items)), col("value", "Amount", json!(vals))]});
    let one_box = json!({"columns": [col("sample", "Item", json!(["a", "b", "c", "d", "e"])), col("value", "Amount", json!([4, 1, 3, 2, 5.5]))]});
    let pairs = json!({"columns": [
        col("category", "Country", json!(["France", "Germany", "Italy", "Spain"])),
        col("start", "2015", json!([62.5, 70, 55, 48])),
        col("end", "2025", json!([68, 66, null, 59.25]))
    ]});
    // close values on both sides: the slope chart's labels must move apart
    let crowded = json!({"columns": [
        col("category", "Team", json!(["Ann", "Bob", "Cy", "Dee", "Eve", "Fay"])),
        col("start", "Q1", json!([50, 50.5, 51, 51.2, 70, 20])),
        col("end", "Q4", json!([30, 30.2, 31, 60, 60.1, 10]))
    ]});
    // thirteen rows 11.4 px apart: the close start values' labels must move apart, the ends'
    // labels (far apart along the scale) stay on their rows (G110, 2026-11-24)
    let dense = json!({"columns": [
        col("category", "Team", json!((0..13).map(|i| format!("T{i}")).collect::<Vec<_>>())),
        col("start", "Q1", json!((0..13).map(|i| 40.0 + f64::from(i % 2) * 0.5).collect::<Vec<_>>())),
        col("end", "Q4", json!((0..13).map(|i| 60.0 + f64::from(i) * 5.0).collect::<Vec<_>>()))
    ]});
    // twenty rows of close values in a short visual: more labels than the plot can hold, so the
    // ones that cannot fit are left out instead of pushed above the plot (G110, 2026-11-25)
    let overfull = json!({"columns": [
        col("category", "Team", json!((0..20).map(|i| format!("T{i}")).collect::<Vec<_>>())),
        col("start", "Q1", json!((0..20).map(|i| 40.0 + f64::from(i % 3) * 0.5).collect::<Vec<_>>())),
        col("end", "Q4", json!((0..20).map(|i| 60.0 + f64::from(i % 2) * 0.4).collect::<Vec<_>>()))
    ]});
    // four regions' revenue last year and this year, in millions
    let wide = json!({"columns": [
        col("category", "Region", json!(["North", "South", "East", "West"])),
        col("start", "Revenue PY", json!([1_985_400, 2_120_300, 1_600_000, 1_802_000])),
        col("end", "Revenue", json!([2_400_000, 2_301_900, 1_712_400, 2_050_100]))
    ]});
    let wide_fr = wide.clone();
    // date categories written with their column's format string (G110, 2026-11-24)
    let dated = |format: &str, locale: &str| {
        json!({"locale": locale, "columns": [
            {"role": "category", "name": "Month", "format": format, "values": ["2024-01-31", "2024-02-29", "2024-03-05 14:07"]},
            col("value", "Sales", json!([270, 120, 310])),
            col("target", "Target", json!([250, 200, 300]))
        ]})
    };
    let dated_pairs = json!({"locale": "en-US", "columns": [
        {"role": "category", "name": "Day", "format": "Long Date", "values": ["2024-11-25", "2024-12-30"]},
        col("start", "Start", json!([10, 20])),
        col("end", "End", json!([15, 12]))
    ]});
    // two dates of one month: two boxes, both labelled with the month
    let dated_boxes = json!({"locale": "fr-FR", "columns": [
        {"role": "category", "name": "Day", "format": "mmmm yyyy", "values": ["2024-01-02", "2024-01-02", "2024-01-20", "2024-01-20", "2024-02-01"]},
        col("value", "Amount", json!([1, 3, 2, 8, 5]))
    ]});
    // highlighted by another visual's selection: the bullet's parts, the others' units dimmed
    let hl_bullets = json!({"columns": [
        col("category", "Region", json!(["North", "South", "East and West"])),
        hl_col("value", "Sales", json!([270, 120, 310]), json!([135, null, 400])),
        hl_col("target", "Target", json!([250, 200, null]), json!([250, null, null]))
    ]});
    let hl_negative = json!({"columns": [
        col("category", "K", json!(["a", "b"])),
        hl_col("value", "Margin", json!([-30, 45]), json!([-10, 0])),
        col("target", "Goal", json!([10, 40]))
    ]});
    let hl_weights: Vec<Value> = weights
        .iter()
        .enumerate()
        .map(|(i, w)| if i % 4 == 0 { w.clone() } else { json!(null) })
        .collect();
    let hl_hist = json!({"columns": [col("values", "Amount", json!(amounts)), hl_col("frequency", "Rows", json!(weights), json!(hl_weights))]});
    let beta: Vec<Value> = cats
        .iter()
        .zip(&vals)
        .map(|(c, v)| if c == "Beta" { v.clone() } else { json!(null) })
        .collect();
    let hl_boxes = json!({"columns": [col("category", "Group", json!(cats)), col("sample", "Item", json!(items)), hl_col("value", "Amount", json!(vals), json!(beta))]});
    let hl_pairs = json!({"columns": [
        col("category", "Country", json!(["France", "Germany", "Italy", "Spain"])),
        hl_col("start", "2015", json!([62.5, 70, 55, 48]), json!([30, null, null, 48])),
        hl_col("end", "2025", json!([68, 66, null, 59.25]), json!([null, null, null, 20]))
    ]});
    // the text cards' settings (G119), as the host hands them to the layout
    let text = |o: Value, t: Value| {
        let mut o = o;
        o["$text"] = t;
        o
    };
    let set = crate::chart_pack_tests::text_set;
    let hidden = crate::chart_pack_tests::text_hidden;
    // the lines, plot area, border and titles of every chart (G151), in inks of their own
    let frame = |o: Value| {
        let mut o = o;
        let all = json!({
            "axis": {"gridlines": true, "gridWidth": 2, "gridStyle": "dashed", "color": "#0A0B0C"},
            "colors": {"grid": "#1A1B1C"},
            "plotArea": {"color": "#2A2B2C", "transparency": 40},
            "outline": {"show": true, "color": "#3A3B3C", "width": 1.5},
            "$text": {
                "xTitle": {"show": true, "size": 14, "bold": true, "color": "#4A4B4C"},
                "yTitle": {"show": true, "italic": true, "color": "#5A5B5C"}
            }
        });
        for (k, v) in all.as_object().unwrap() {
            o[k.as_str()] = v.clone();
        }
        o
    };
    vec![
        // each row's own dynamic format, the field's (or none) for a row without one
        (
            "own_dumbbell",
            "dumbbell",
            json!({"columns": [col("category", "K", json!(["a", "b", "c"])),
                own_col("start", "Start", json!([1250000, 900000, 400000]), json!(["#,0.0,,\" M€\"", "$#,0", null])),
                own_col("end", "End", json!([700000, 1500000, null]), json!(["#,0,\" k€\"", null, null]))]}),
            json!({}),
            600.0,
            240.0,
        ),
        (
            "own_slope",
            "dumbbell",
            json!({"columns": [col("category", "K", json!(["a", "b"])),
                own_col("start", "Start", json!([12, 90]), json!(["0\" h\"", "$0"])),
                own_col("end", "End", json!([70, 15]), json!([null, "0.0\" h\""]))]}),
            json!({"style": {"slope": true}}),
            500.0,
            260.0,
        ),
        (
            "own_bullet",
            "bullet",
            json!({"columns": [col("category", "K", json!(["a", "b", "c"])),
                own_col("value", "V", json!([1250000, 900000, 400000]), json!(["#,0.0,,\" M€\"", "$#,0", null]))]}),
            json!({}),
            500.0,
            240.0,
        ),
        (
            "frame_hist",
            "histogram",
            hist.clone(),
            frame(json!({})),
            360.0,
            240.0,
        ),
        (
            "frame_hist_density_fr",
            "histogram",
            fr(&distinct),
            frame(json!({"bins": {"density": true}})),
            360.0,
            240.0,
        ),
        // the older title switch, its text under the axis's own font
        (
            "frame_hist_title_font",
            "histogram",
            hist.clone(),
            json!({"axis": {"title": true, "gridStyle": "dotted"}, "$text": {"x": {"size": 16, "color": "#4A4B4C"}}}),
            360.0,
            240.0,
        ),
        (
            "frame_box",
            "box_plot",
            boxes.clone(),
            frame(json!({})),
            400.0,
            260.0,
        ),
        (
            "frame_box_horizontal",
            "box_plot",
            boxes.clone(),
            frame(json!({"box": {"horizontal": true}})),
            400.0,
            260.0,
        ),
        (
            "frame_box_medians",
            "box_plot",
            boxes.clone(),
            json!({"$text": {"labels": {"show": true, "color": "#6A6B6C", "decimals": 1}}}),
            400.0,
            260.0,
        ),
        (
            "frame_box_medians_horizontal_violin",
            "box_plot",
            boxes.clone(),
            json!({"box": {"horizontal": true, "violin": true}, "$text": {"labels": {"show": true, "color": "#6A6B6C"}}}),
            400.0,
            420.0,
        ),
        (
            "frame_box_medians_no_room",
            "box_plot",
            boxes.clone(),
            json!({"$text": {"labels": {"show": true, "color": "#6A6B6C", "size": 60}}}),
            200.0,
            200.0,
        ),
        (
            "frame_bullet",
            "bullet",
            bullets.clone(),
            frame(json!({})),
            400.0,
            220.0,
        ),
        (
            "frame_bullet_vertical",
            "bullet",
            bullets.clone(),
            frame(json!({"style": {"vertical": true}})),
            360.0,
            260.0,
        ),
        (
            "frame_bullet_range",
            "bullet",
            bullets.clone(),
            json!({"axis": {"start": -200, "end": 600}}),
            400.0,
            220.0,
        ),
        (
            "frame_dumbbell",
            "dumbbell",
            pairs.clone(),
            frame(json!({"legend": {"position": "Bottom"}})),
            420.0,
            260.0,
        ),
        (
            "frame_dumbbell_legend_below",
            "dumbbell",
            pairs.clone(),
            json!({"legend": {"position": "Bottom"}, "$text": {"legend": {"size": 16}}}),
            420.0,
            260.0,
        ),
        (
            "legend_dumbbell_top",
            "dumbbell",
            pairs.clone(),
            json!({"legend": {"showTitle": true, "titleText": "Years"}}),
            420.0,
            260.0,
        ),
        (
            "legend_dumbbell_left",
            "dumbbell",
            pairs.clone(),
            json!({"legend": {"position": "Left", "showTitle": true, "titleText": "Years"}, "$text": {"legend": {"size": 14}}}),
            420.0,
            260.0,
        ),
        (
            "legend_dumbbell_right",
            "dumbbell",
            pairs.clone(),
            json!({"legend": {"position": "Right", "showTitle": true, "titleText": "Years"}, "style": {"preset": "minimal"}}),
            420.0,
            260.0,
        ),
        (
            "frame_slope",
            "dumbbell",
            pairs.clone(),
            frame(json!({"style": {"slope": true}})),
            420.0,
            260.0,
        ),
        // the text cards (G119): sizes, colours, fonts, units; then every element hidden
        (
            "text_hist",
            "histogram",
            hist.clone(),
            text(json!({"labels": {"show": true}}), set()),
            360.0,
            220.0,
        ),
        (
            "text_hist_hidden",
            "histogram",
            hist.clone(),
            text(json!({}), hidden()),
            360.0,
            220.0,
        ),
        (
            "text_bullet",
            "bullet",
            bullets.clone(),
            text(json!({}), set()),
            360.0,
            160.0,
        ),
        (
            "text_bullet_vertical",
            "bullet",
            bullets.clone(),
            text(json!({"style": {"vertical": true}}), set()),
            320.0,
            240.0,
        ),
        (
            "text_bullet_hidden",
            "bullet",
            bullets.clone(),
            text(json!({}), hidden()),
            360.0,
            160.0,
        ),
        (
            "text_box",
            "box_plot",
            boxes.clone(),
            text(json!({}), set()),
            360.0,
            240.0,
        ),
        (
            "text_box_horizontal",
            "box_plot",
            boxes.clone(),
            text(json!({"box": {"horizontal": true}}), set()),
            360.0,
            240.0,
        ),
        (
            "text_box_hidden",
            "box_plot",
            boxes.clone(),
            text(json!({}), hidden()),
            360.0,
            240.0,
        ),
        (
            "text_dumbbell",
            "dumbbell",
            pairs.clone(),
            text(json!({}), set()),
            420.0,
            220.0,
        ),
        (
            "text_slope",
            "dumbbell",
            pairs.clone(),
            text(json!({"style": {"slope": true}}), set()),
            420.0,
            240.0,
        ),
        (
            "format_dumbbell",
            "dumbbell",
            json!({"columns": [
                col("category", "Site", json!(["North", "South"])),
                {"role": "start", "name": "Rate", "format": "0.0", "values": [39.8123, 12.0]},
                {"role": "end", "name": "Rate", "format": "0.0", "values": [41.25, 2365.4]}
            ]}),
            json!({}),
            420.0,
            220.0,
        ),
        (
            "format_slope",
            "dumbbell",
            json!({"columns": [
                col("category", "Site", json!(["North", "South"])),
                {"role": "start", "name": "Cost", "format": "#,0", "values": [1234.56, 99.4]},
                {"role": "end", "name": "Cost", "format": "#,0", "values": [2365.4, 120.0]}
            ]}),
            json!({"style": {"slope": true}}),
            420.0,
            240.0,
        ),
        (
            "text_dumbbell_hidden",
            "dumbbell",
            pairs.clone(),
            text(json!({}), hidden()),
            420.0,
            220.0,
        ),
        (
            "hl_bullet",
            "bullet",
            hl_bullets.clone(),
            json!({"labels": {"show": true}}),
            400.0,
            200.0,
        ),
        (
            "hl_bullet_vertical",
            "bullet",
            hl_bullets,
            json!({"style": {"vertical": true, "preset": "bold"}}),
            300.0,
            240.0,
        ),
        (
            "hl_bullet_negative",
            "bullet",
            hl_negative,
            json!({}),
            300.0,
            120.0,
        ),
        (
            "hl_hist",
            "histogram",
            hl_hist,
            json!({"bins": {"count": 8}}),
            360.0,
            220.0,
        ),
        ("hl_box", "box_plot", hl_boxes, json!({}), 360.0, 240.0),
        (
            "hl_dumbbell",
            "dumbbell",
            hl_pairs.clone(),
            json!({}),
            400.0,
            200.0,
        ),
        (
            "hl_slope",
            "dumbbell",
            hl_pairs,
            json!({"style": {"slope": true}}),
            360.0,
            240.0,
        ),
        // BIcraft's look (docs/formats/visual-look.md): presets, switches and the theme
        (
            "look_hist_bold",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8}, "labels": {"show": true}, "style": {"preset": "bold"}}),
            360.0,
            220.0,
        ),
        (
            "look_bullet_theme",
            "bullet",
            bullets.clone(),
            json!({"$theme": {"colors": ["#3B5BA9", "#C0504D"]}}),
            360.0,
            180.0,
        ),
        (
            "look_bullet_minimal_rounded",
            "bullet",
            banded.clone(),
            json!({"style": {"preset": "minimal", "rounded": true, "gradient": true}}),
            300.0,
            100.0,
        ),
        (
            "look_box_flat",
            "box_plot",
            boxes.clone(),
            json!({"style": {"rounded": false, "gradient": false}}),
            360.0,
            220.0,
        ),
        (
            "look_dumbbell_bicraft",
            "dumbbell",
            pairs.clone(),
            json!({"style": {"palette": "bicraft"}, "$theme": {"colors": ["#111111", "#222222"]}}),
            360.0,
            200.0,
        ),
        (
            "look_slope_bold",
            "dumbbell",
            pairs.clone(),
            json!({"style": {"slope": true, "preset": "bold"}}),
            300.0,
            220.0,
        ),
        // the look's second pass: a dark report background, value chips, no card
        (
            "look2_hist_dark",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8}, "labels": {"show": true}, "$theme": {"colors": [], "background": "#1F1F1F"}}),
            360.0,
            220.0,
        ),
        (
            "look2_bullet_pills",
            "bullet",
            bullets.clone(),
            json!({"style": {"pills": true}}),
            360.0,
            180.0,
        ),
        (
            "look2_dumbbell_bold_no_card",
            "dumbbell",
            pairs.clone(),
            json!({"style": {"preset": "bold", "card": false}}),
            360.0,
            200.0,
        ),
        (
            "bullet_dates_fr",
            "bullet",
            dated("dd/mm/yyyy", "fr-FR"),
            json!({}),
            360.0,
            200.0,
        ),
        (
            "bullet_dates_months",
            "bullet",
            dated("mmm yy", "en-US"),
            json!({"style": {"vertical": true}}),
            300.0,
            220.0,
        ),
        (
            "bullet_dates_time",
            "bullet",
            dated("General Date", "fr-FR"),
            json!({}),
            420.0,
            200.0,
        ),
        ("dumbbell_dates", "dumbbell", dated_pairs, json!({}), 420.0, 160.0),
        ("box_dates", "box_plot", dated_boxes, json!({}), 360.0, 220.0),
        (
            "hist_basic",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8}}),
            360.0,
            220.0,
        ),
        (
            "hist_size",
            "histogram",
            hist.clone(),
            json!({"bins": {"size": 25}, "labels": {"show": true}, "colors": {"fill": "#aa3300"}}),
            300.0,
            200.0,
        ),
        (
            "hist_distinct",
            "histogram",
            distinct.clone(),
            json!({}),
            320.0,
            180.0,
        ),
        (
            "hist_single",
            "histogram",
            json!({"columns": [col("values", "X", json!([5]))]}),
            json!({}),
            200.0,
            150.0,
        ),
        ("hist_too_small", "histogram", distinct, json!({}), 40.0, 30.0),
        // more bins of the size asked than are drawn: widened by whole steps (G1407)
        (
            "hist_widened",
            "histogram",
            json!({"columns": [col("values", "N", json!((0..=300).collect::<Vec<i32>>()))]}),
            json!({"bins": {"size": 1}}),
            600.0,
            200.0,
        ),
        (
            "hist_cumulative",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 6, "cumulative": true}, "labels": {"show": true}}),
            320.0,
            200.0,
        ),
        // density bars and the density curve (G110, 2026-12-02)
        (
            "hist_density",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8, "density": true}, "labels": {"show": true}}),
            360.0,
            220.0,
        ),
        (
            "hist_density_curve",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8, "density": true, "curve": true}}),
            360.0,
            220.0,
        ),
        (
            "hist_count_curve",
            "histogram",
            hist.clone(),
            json!({"bins": {"size": 10, "curve": true}, "style": {"preset": "minimal"}}),
            360.0,
            220.0,
        ),
        (
            "hist_cumulative_density",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 6, "cumulative": true, "density": true, "curve": true}, "labels": {"show": true}}),
            320.0,
            200.0,
        ),
        (
            "bullet_rows",
            "bullet",
            bullets.clone(),
            json!({"labels": {"show": true}}),
            400.0,
            200.0,
        ),
        (
            "bullet_bands",
            "bullet",
            banded,
            json!({"colors": {"value": "#000000", "target": "#C23B5A"}}),
            300.0,
            80.0,
        ),
        (
            "bullet_negative",
            "bullet",
            negative,
            json!({"bands": {"first": 50, "second": 0, "third": 120}}),
            300.0,
            120.0,
        ),
        ("bullet_narrow", "bullet", bullets.clone(), json!({}), 120.0, 90.0),
        // the Format pane's bullet styling: band colour and opacity, bar thickness, target tick
        (
            "bullet_styled",
            "bullet",
            bullets.clone(),
            json!({"bands": {"color": "#7B61FF", "opacity": 60}, "bar": {"thickness": 60},
                   "target": {"width": 5, "length": 100}, "style": {"card": false}}),
            360.0,
            160.0,
        ),
        // a one-row bullet in a 32 px frame with its value axis hidden still draws
        (
            "bullet_small_no_axis",
            "bullet",
            json!({"columns": [col("value", "Peak", json!([0.8])), col("target", "Goal", json!([1]))]}),
            json!({"$text": {"y": {"show": false}}, "style": {"card": false}}),
            220.0,
            32.0,
        ),
        // ratios to a target of 1: the axis reads percentages
        (
            "bullet_percent",
            "bullet",
            json!({"columns": [
                col("category", "Priority", json!(["P1", "P2"])),
                col("value", "Within target", json!([0.92, 1.1])),
                col("target", "Goal", json!([1, 1]))
            ]}),
            json!({"labels": {"show": true}}),
            360.0,
            120.0,
        ),
        (
            "bullet_percent_fr",
            "bullet",
            json!({"locale": "fr-FR", "columns": [
                col("value", "Dans la cible", json!([0.92])),
                col("target", "Objectif", json!([1]))
            ]}),
            json!({}),
            360.0,
            80.0,
        ),
        // the value colour set row by row by a conditional format (a measure)
        (
            "bullet_fx",
            "bullet",
            json!({"columns": [
                col("category", "Site", json!(["A", "B", "C"])),
                col("value", "Peak", json!([5, 9, 7])),
                col("target", "Goal", json!([8, 8, 8]))
            ], "fills": {"colors.value": ["#B4540A", null, "#2B6A94"]}}),
            json!({"colors": {"value": "#123456"}}),
            360.0,
            160.0,
        ),
        (
            "bullet_vertical",
            "bullet",
            bullets,
            json!({"style": {"vertical": true}, "labels": {"show": true}}),
            300.0,
            240.0,
        ),
        (
            "bullet_vertical_negative",
            "bullet",
            json!({"columns": [
                col("category", "K", json!(["a", "b"])),
                col("value", "Margin", json!([-30, 45])),
                col("target", "Goal", json!([10, 40]))
            ]}),
            json!({"style": {"vertical": true}, "labels": {"show": true}}),
            160.0,
            220.0,
        ),
        ("box_groups", "box_plot", boxes.clone(), json!({}), 360.0, 240.0),
        // every drawn colour has its format option (G146, 2026-12-03)
        (
            "box_colors",
            "box_plot",
            boxes.clone(),
            json!({"colors": {"median": "#AA0001", "mean": "#AA0002", "outliers": "#AA0003", "grid": "#AA0004"}}),
            360.0,
            240.0,
        ),
        (
            "hist_colors",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8, "density": true, "curve": true}, "colors": {"curve": "#AA0005", "grid": "#AA0006"}}),
            360.0,
            220.0,
        ),
        (
            "dumbbell_colors",
            "dumbbell",
            json!({"columns": pairs["columns"].clone(), "fills": {"colors.start": ["#AA0007", null, null, null], "colors.end": [null, "#AA0008", null, null]}}),
            json!({"colors": {"grid": "#AA0009"}}),
            360.0,
            200.0,
        ),
        // the value axis's card: a range widened to show every value, gridlines off, a title (G146, 2026-12-03)
        (
            "hist_axis",
            "histogram",
            hist.clone(),
            json!({"bins": {"count": 8}, "axis": {"end": 50, "gridlines": false, "title": true}, "colors": {"grid": "#AB0001"}}),
            360.0,
            220.0,
        ),
        (
            "box_axis",
            "box_plot",
            boxes.clone(),
            json!({"axis": {"start": -100, "end": 50, "gridlines": false, "title": true}, "colors": {"grid": "#AB0002"}}),
            360.0,
            240.0,
        ),
        (
            "box_axis_horizontal",
            "box_plot",
            boxes.clone(),
            json!({"box": {"horizontal": true}, "axis": {"end": 300, "title": true}}),
            360.0,
            220.0,
        ),
        // dots that would touch, or lie on each other (G1219)
        (
            "dumbbell_near",
            "dumbbell",
            json!({"columns": [
                col("category", "K", json!(["far", "near", "nearer", "same"])),
                col("start", "Before", json!([55, 64, 60, 70])),
                col("end", "After", json!([81, 66, 60.2, 70]))
            ]}),
            json!({"outline": {"show": true}}),
            450.0,
            255.0,
        ),
        (
            "dumbbell_axis",
            "dumbbell",
            pairs.clone(),
            json!({"axis": {"start": 0, "end": 100, "gridlines": false}, "colors": {"grid": "#AB0003"}}),
            400.0,
            200.0,
        ),
        (
            "slope_axis",
            "dumbbell",
            pairs.clone(),
            json!({"style": {"slope": true}, "axis": {"start": 0, "end": 100}}),
            360.0,
            240.0,
        ),
        // notches, violins and both (G110, 2026-12-02)
        (
            "box_notch",
            "box_plot",
            boxes.clone(),
            json!({"box": {"notch": true}}),
            360.0,
            240.0,
        ),
        (
            "box_violin",
            "box_plot",
            boxes.clone(),
            json!({"box": {"violin": true}}),
            360.0,
            240.0,
        ),
        (
            "box_violin_notch_horizontal",
            "box_plot",
            boxes.clone(),
            json!({"box": {"violin": true, "notch": true, "horizontal": true}, "style": {"preset": "minimal"}}),
            360.0,
            220.0,
        ),
        // the two other shapes (G1218)
        (
            "box_ranges",
            "box_plot",
            boxes.clone(),
            json!({"box": {"shape": "ranges"}, "$theme": {"colors": ["#315DB5", "#B45309"]}}),
            360.0,
            240.0,
        ),
        (
            "box_ranges_options_fr",
            "box_plot",
            fr(&boxes),
            json!({"box": {"shape": "ranges", "center": "mean"}, "style": {"preset": "minimal", "direction": "rtl"},
                   "axis": {"gridlines": true, "title": true}, "colors": {"low": "#4E9AC7", "middle": "#E8B339", "high": "#D9583B"},
                   "$text": {"y": {"show": true}, "xTitle": {"show": true}}}),
            360.0,
            240.0,
        ),
        (
            "box_ranges_scrolled",
            "box_plot",
            boxes.clone(),
            json!({"box": {"shape": "ranges"}, "style": {"preset": "bold"}, "$first": 1}),
            260.0,
            44.0,
        ),
        (
            "box_values",
            "box_plot",
            boxes.clone(),
            json!({"box": {"shape": "values"}, "$theme": {"colors": ["#8BBAFF", "#FFBD59"], "background": "#1F2430"}}),
            360.0,
            280.0,
        ),
        (
            "box_values_mean_fr",
            "box_plot",
            fr(&boxes),
            json!({"box": {"shape": "values", "center": "mean", "key": false}, "style": {"preset": "minimal"}}),
            360.0,
            240.0,
        ),
        (
            "box_horizontal",
            "box_plot",
            boxes.clone(),
            json!({"box": {"horizontal": true}}),
            360.0,
            220.0,
        ),
        (
            "box_options",
            "box_plot",
            boxes,
            json!({"box": {"mean": false, "outliers": false}, "colors": {"fill": "#5A9E3A"}}),
            300.0,
            200.0,
        ),
        ("box_one", "box_plot", one_box.clone(), json!({}), 160.0, 200.0),
        (
            "box_horizontal_one",
            "box_plot",
            one_box,
            json!({"box": {"horizontal": true, "mean": false}}),
            240.0,
            100.0,
        ),
        ("dumbbell", "dumbbell", pairs.clone(), json!({}), 400.0, 200.0),
        (
            "dumbbell_plain",
            "dumbbell",
            pairs.clone(),
            json!({"labels": {"show": false}, "colors": {"line": "#111111"}}),
            300.0,
            160.0,
        ),
        (
            "slope",
            "dumbbell",
            pairs.clone(),
            json!({"style": {"slope": true}}),
            360.0,
            240.0,
        ),
        (
            "slope_crowded",
            "dumbbell",
            crowded,
            json!({"style": {"slope": true}}),
            300.0,
            200.0,
        ),
        (
            "slope_plain",
            "dumbbell",
            pairs,
            json!({"style": {"slope": true}, "labels": {"show": false}}),
            200.0,
            160.0,
        ),
        (
            "dumbbell_crowded",
            "dumbbell",
            dense.clone(),
            json!({}),
            360.0,
            200.0,
        ),
        (
            "dumbbell_crowded_pills",
            "dumbbell",
            dense,
            json!({"style": {"pills": true, "preset": "minimal"}}),
            360.0,
            260.0,
        ),
        (
            "dumbbell_overfull",
            "dumbbell",
            overfull.clone(),
            json!({}),
            360.0,
            180.0,
        ),
        (
            "slope_overfull",
            "dumbbell",
            overfull,
            json!({"style": {"slope": true}}),
            300.0,
            150.0,
        ),
        // revenue in millions, the larger value at the right end of the scale: its label is
        // wider than a fixed margin and must stay inside the visual (README dashboard, 2026-11-26)
        (
            "dumbbell_wide_values",
            "dumbbell",
            wide.clone(),
            json!({}),
            400.0,
            216.0,
        ),
        (
            "dumbbell_wide_values_pills",
            "dumbbell",
            wide,
            json!({"style": {"pills": true, "preset": "minimal"}}),
            300.0,
            160.0,
        ),
        ("dumbbell_empty", "dumbbell", json!({}), json!({}), 300.0, 160.0),
        // a French host: every number the layouts write takes French marks, the density axis
        // `0,015` and grouping `1 985 400` (Desktop 2.160.1151.0 showed `0.015`, 2026-12-02)
        (
            "hist_density_fr",
            "histogram",
            fr(&hist),
            json!({"bins": {"count": 8, "density": true}, "labels": {"show": true}}),
            360.0,
            220.0,
        ),
        (
            "bullet_rows_fr",
            "bullet",
            json!({"locale": "fr-FR", "columns": [
                col("category", "Size", json!([1.5, 2, 1500])),
                col("value", "Sales", json!([2700.5, 1200, 3100])),
                col("target", "Target", json!([2500, 2000, null]))
            ]}),
            json!({"labels": {"show": true}}),
            400.0,
            200.0,
        ),
        (
            "dumbbell_wide_values_fr",
            "dumbbell",
            fr(&wide_fr),
            json!({}),
            400.0,
            216.0,
        ),
        (
            "dumbbell_slope_fr",
            "dumbbell",
            fr(&wide_fr),
            json!({"style": {"slope": true}}),
            400.0,
            216.0,
        ),
    ]
}

/// `data` on a French host (`locale` fr-FR).
fn fr(data: &Value) -> Value {
    let mut d = data.clone();
    d["locale"] = json!("fr-FR");
    d
}

/// The text cards reach every one of these visuals (G119): each text case draws text in the
/// cards' colours, and a case hiding every element draws fewer texts than without the cards.
#[test]
fn the_text_cards_reach_every_visual() {
    let inks = ["#C00000", "#336699", "#663399", "#008000"];
    let texts = |kind: &str, data: &Value, opts: &Value, w: f64, h: f64| -> Vec<Value> {
        let out = bvis::layout_json(kind, &bvis::Data::from_json(data), opts, w, h);
        out.as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text")
            .cloned()
            .collect()
    };
    let mut kinds = std::collections::BTreeSet::new();
    for (name, kind, data, opts, w, h) in cases().into_iter().filter(|c| c.0.starts_with("text_")) {
        let mut plain = opts.clone();
        plain.as_object_mut().unwrap().remove("$text");
        let (with, without) = (texts(kind, &data, &opts, w, h), texts(kind, &data, &plain, w, h));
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
    assert_eq!(kinds.len(), DEFS.len(), "{kinds:?}");
}

fn golden_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/bvis_golden.json")
}

fn rust_results() -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, kind, data, opts, w, h) in cases() {
        out.insert(
            name.into(),
            bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h),
        );
    }
    out
}

/// The same JSON, numbers within 0.011 (both round to hundredths).
fn same(a: &Value, b: &Value, at: &str) -> Result<(), String> {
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

#[test]
fn the_rust_layouts_match_the_golden_file() {
    let got = rust_results();
    let path = golden_path();
    if bicraft_env::var_os("BICRAFT_BLESS").is_some() {
        let mut text = serde_json::to_string_pretty(&Value::Object(got.clone())).unwrap();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }
    let want: Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e} (BICRAFT_BLESS=1 writes it)", path.display())),
    )
    .unwrap();
    same(&Value::Object(got.clone()), &want, "golden").unwrap();
    for (name, v) in got {
        let a = v.as_array().unwrap_or_else(|| panic!("{name}: {v}"));
        let empty = name.ends_with("too_small") || name.ends_with("empty");
        assert_eq!(crate::chart_pack_tests::draws_nothing(&v), empty, "{name}");
        // every primitive lies within the visual (to a pixel), every number is finite
        let (_, _, _, _, w, h) = cases().into_iter().find(|c| c.0 == name).unwrap();
        for p in a {
            for (k, lim) in [
                ("x", w),
                ("x1", w),
                ("x2", w),
                ("cx", w),
                ("y", h),
                ("y1", h),
                ("y2", h),
                ("cy", h),
            ] {
                if let Some(x) = p.get(k).and_then(Value::as_f64) {
                    assert!(
                        (-1.0..=lim + 1.0).contains(&x),
                        "{name}: {k} = {x} outside 0..{lim}: {p}"
                    );
                }
            }
        }
    }
}

/// What the cases must show, read off the primitives.
/// Every number a layout on a French host writes takes French marks (G110: the density axis
/// wrote `0.015` in French in Desktop 2.160.1151.0, 2026-12-02).
#[test]
fn french_layouts_write_french_marks() {
    let mut errors = Vec::new();
    for (name, kind, data, opts, w, h) in cases() {
        if data["locale"].as_str().is_some_and(|l| l.starts_with("fr")) {
            let out = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
            for t in english_marks(&out) {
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

/// The bullet's styling (G146, from the report templates): every defect is listed, not only the
/// first.
#[test]
fn bullets_take_their_styling_small_frames_percent_scales_and_conditional_colours() {
    let r = rust_results();
    let prims = |name: &str| r[name].as_array().unwrap().clone();
    let mut errors: Vec<String> = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            errors.push(what);
        }
    };
    // two band fields and the maximum: three bands in the value's colour, translucent, the
    // lowest the most opaque (no opaque grey track)
    let bands: Vec<f64> = prims("bullet_bands")
        .iter()
        .filter(|p| p["t"] == "rect" && p["fill"] == "#000000" && p["opacity"].as_f64().unwrap_or(1.0) < 1.0)
        .map(|p| p["opacity"].as_f64().unwrap())
        .collect();
    check(
        bands.len() == 3 && bands.windows(2).all(|w| w[0] > w[1]),
        format!("default bands: translucent value colour, lighter band by band: {bands:?}"),
    );
    // the styling: bands in their colour at 60 % for the lowest, the bar 60 % of the band's
    // thickness, the target 5 px wide over the whole band, no card
    let styled = prims("bullet_styled");
    let band_h = styled
        .iter()
        .find(|p| p["t"] == "rect" && p["fill"] == "#7B61FF" && p["opacity"] == 0.6)
        .and_then(|p| p["h"].as_f64());
    check(band_h.is_some(), "no band in the band colour at 60 %".into());
    let band_h = band_h.unwrap_or(f64::NAN);
    let bar_h = styled
        .iter()
        .find(|p| p["t"] == "rect" && p["fill"] == "#4A5BE8" && p["role"] != "card")
        .and_then(|p| p["h"].as_f64())
        .unwrap_or(f64::NAN);
    check(
        (bar_h / band_h - 0.6).abs() < 0.01,
        format!("bar thickness {bar_h} of the band's {band_h}, not 60 %"),
    );
    let tick = styled.iter().find(|p| p["t"] == "line" && p["width"] == 5.0);
    check(
        tick.is_some_and(|t| {
            (t["y2"].as_f64().unwrap_or(0.0) - t["y1"].as_f64().unwrap_or(0.0) - band_h).abs() < 0.01
        }),
        format!("no 5 px target tick over the band's whole thickness: {tick:?}"),
    );
    check(
        !styled.iter().any(|p| p["role"] == "card"),
        "a card although style.card is off".into(),
    );
    // a 32 px frame without its value axis: the bands, the bar and the target, no tick text
    let small = prims("bullet_small_no_axis");
    check(
        small.iter().filter(|p| p["t"] == "rect").count() >= 2
            && small.iter().filter(|p| p["t"] == "text").count() == 0,
        format!("a 32 px bullet without its axis draws its bands and bar only: {small:?}"),
    );
    // ratios to a target of 1: the ticks and labels are percentages
    let texts: Vec<String> = prims("bullet_percent")
        .iter()
        .filter(|p| p["t"] == "text")
        .map(|p| p["text"].as_str().unwrap_or("").to_string())
        .collect();
    check(
        texts.iter().any(|t| t == "100%") && texts.iter().any(|t| t == "92%"),
        format!("a scale of ratios to 1 reads as percentages: {texts:?}"),
    );
    let fr = prims("bullet_percent_fr");
    check(
        fr.iter().any(|p| p["text"] == "100\u{a0}%"),
        "a French percent scale writes a no-break space before the sign".into(),
    );
    // the conditional colours where set, the format pane's colour elsewhere
    let fx = prims("bullet_fx");
    for c in ["#B4540A", "#2B6A94", "#123456"] {
        let n = fx
            .iter()
            .filter(|p| p["t"] == "rect" && p["fill"] == c && p["opacity"] == 1.0)
            .count();
        check(n == 1, format!("{n} value bars in {c}, not 1"));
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

/// Every colour the four visuals draw has its format option, and the dumbbell's dots take a
/// measure's colours row by row (G146): every defect listed.
#[test]
fn every_drawn_colour_has_its_option() {
    let r = rust_results();
    let mut errors = Vec::new();
    let has = |name: &str, c: &str| {
        r[name]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["fill"] == c || p["stroke"] == c)
            .count()
    };
    for (name, c, what) in [
        ("box_colors", "#AA0001", "the median"),
        ("box_colors", "#AA0002", "the mean"),
        ("box_colors", "#AA0003", "the outliers"),
        ("box_colors", "#AA0004", "the gridlines"),
        ("hist_colors", "#AA0005", "the density curve"),
        ("hist_colors", "#AA0006", "the gridlines"),
        ("dumbbell_colors", "#AA0009", "the gridlines"),
    ] {
        if has(name, c) == 0 {
            errors.push(format!("{name}: {what} not in {c}"));
        }
    }
    for (c, what) in [("#AA0007", "France's start"), ("#AA0008", "Germany's end")] {
        if has("dumbbell_colors", c) != 1 {
            errors.push(format!("dumbbell_colors: {what} not in its row colour {c}"));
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

/// Every chart takes its gridlines' width and style, axis line, plot area, bar border and axis
/// titles (G151), each in the ink the case gives it, and the title turned along a vertical axis.
#[test]
fn every_chart_takes_its_lines_plot_area_border_and_titles() {
    let r = rust_results();
    let prims = |name: &str| r[name].as_array().unwrap().clone();
    let mut errors = Vec::new();
    for (name, border) in [
        ("frame_hist", true),
        ("frame_box", false),
        ("frame_box_horizontal", false),
        ("frame_bullet", true),
        ("frame_bullet_vertical", true),
        ("frame_dumbbell", true),
    ] {
        let l = prims(name);
        let count = |f: &dyn Fn(&Value) -> bool| l.iter().filter(|p| f(p)).count();
        for (what, n) in [
            (
                "dashed gridlines",
                count(&|p| p["stroke"] == "#1A1B1C" && p["width"] == 2.0),
            ),
            ("the axis line", count(&|p| p["stroke"] == "#0A0B0C")),
            (
                "the plot area",
                count(&|p| p["fill"] == "#2A2B2C" && p["role"] == "plot"),
            ),
            (
                "the X title",
                count(&|p| p["fill"] == "#4A4B4C" && p["size"] == 14.0 && p["weight"] == 700),
            ),
            (
                "the Y title",
                count(&|p| p["fill"] == "#5A5B5C" && p["italic"] == true),
            ),
            (
                "one turned title",
                count(&|p| p["t"] == "text" && p["rotate"] == -90.0),
            ),
        ] {
            if n == 0 {
                errors.push(format!("{name}: {what} not drawn"));
            }
        }
        if border != (count(&|p| p["stroke"] == "#3A3B3C") > 0) {
            errors.push(format!("{name}: the marks' border, expected {border}"));
        }
    }
    let has = |name: &str, s: &str| prims(name).iter().any(|p| p["text"] == s);
    for (name, s) in [
        ("frame_hist", "Rows"),
        ("frame_hist_density_fr", "Densité"),
        ("frame_box", "Group"),
        ("frame_bullet", "Region"),
        ("frame_bullet", "Sales"),
        ("frame_bullet_range", "-200"),
        ("frame_bullet_range", "600"),
        ("frame_dumbbell", "2015, 2025"),
    ] {
        if !has(name, s) {
            errors.push(format!("{name}: no text {s:?}"));
        }
    }
    // a legend below: its names under every dot (its swatches are discs too, of 5 px)
    let dots = prims("frame_dumbbell_legend_below");
    let low = |t: &str, k: &str| {
        dots.iter()
            .filter(|p| p["t"] == t && p["r"] != 5.0)
            .filter_map(|p| p[k].as_f64())
            .fold(f64::MIN, f64::max)
    };
    let name = dots
        .iter()
        .find(|p| p["text"] == "2025")
        .and_then(|p| p["y"].as_f64());
    if name.is_none_or(|y| y <= low("circle", "cy")) {
        errors.push(format!("frame_dumbbell_legend_below: the legend at {name:?}"));
    }
    // a legend at a side beside every dot, its title over it
    for (name, left) in [("legend_dumbbell_left", true), ("legend_dumbbell_right", false)] {
        let l = prims(name);
        let x = |s: &str| l.iter().find(|p| p["text"] == s).and_then(|p| p["x"].as_f64());
        let dots: Vec<f64> = l
            .iter()
            .filter(|p| p["r"] != 5.0)
            .filter_map(|p| p["cx"].as_f64())
            .collect();
        let beside =
            |x: Option<f64>| x.is_some_and(|x| !dots.is_empty() && dots.iter().all(|d| (x < *d) == left));
        if !beside(x("Years")) || !beside(x("2025")) {
            errors.push(format!(
                "{name}: the title at {:?}, a name at {:?}",
                x("Years"),
                x("2025")
            ));
        }
    }
    // the slope chart's dots take the border too
    if !prims("frame_slope")
        .iter()
        .any(|p| p["t"] == "circle" && p["stroke"] == "#3A3B3C")
    {
        errors.push("frame_slope: no border on the dots".into());
    }
    if !has("legend_dumbbell_top", "Years") {
        errors.push("legend_dumbbell_top: no title".into());
    }
    // the medians beside their boxes, one a box, left out without room
    let medians = |name: &str| prims(name).iter().filter(|p| p["fill"] == "#6A6B6C").count();
    if (
        medians("frame_box_medians"),
        medians("frame_box_medians_horizontal_violin"),
        medians("frame_box_medians_no_room"),
    ) != (3, 3, 0)
    {
        errors.push("the medians' labels: one a box where there is room".into());
    }
    assert!(errors.is_empty(), "{}", errors.join("; "));
}

/// The histogram, box plot and dumbbell take their value axis's range (widened where it would
/// hide a value), gridlines and title from the `axis` card (G146).
#[test]
fn the_value_axis_takes_its_range_gridlines_and_title() {
    let r = rust_results();
    let prims = |name: &str| r[name].as_array().unwrap().clone();
    let texts = |name: &str| -> Vec<String> {
        prims(name)
            .iter()
            .filter(|p| p["t"] == "text")
            .map(|p| p["text"].as_str().unwrap_or("").to_string())
            .collect()
    };
    let mut errors = Vec::new();
    for (name, grid) in [
        ("hist_axis", "#AB0001"),
        ("box_axis", "#AB0002"),
        ("dumbbell_axis", "#AB0003"),
    ] {
        if prims(name).iter().any(|p| p["stroke"] == grid) {
            errors.push(format!("{name}: gridlines drawn though turned off"));
        }
    }
    for (name, want) in [
        ("hist_axis", "50"),
        ("dumbbell_axis", "0"),
        ("dumbbell_axis", "100"),
    ] {
        if !texts(name).iter().any(|t| t == want) {
            errors.push(format!(
                "{name}: no tick {want} at the range's bound: {:?}",
                texts(name)
            ));
        }
    }
    for (name, title) in [
        ("hist_axis", "Amount"),
        ("box_axis", "Amount"),
        ("box_axis_horizontal", "Amount"),
    ] {
        if !texts(name).iter().any(|t| t == title) {
            errors.push(format!("{name}: no axis title {title}"));
        }
    }
    if !prims("box_axis")
        .iter()
        .any(|p| p["t"] == "text" && p["text"] == "Amount" && p["rotate"].as_f64() == Some(-90.0))
    {
        errors.push("box_axis: the vertical value axis's title is not turned".into());
    }
    // an end below the largest value (250) is moved out: nothing above the plot
    if prims("box_axis")
        .iter()
        .any(|p| p["t"] == "circle" && p["cy"].as_f64().unwrap_or(0.0) < 0.0)
    {
        errors.push("box_axis: the range hides the outlier".into());
    }
    // a range from 0 to 100 lifts the slope's lowest point off the bottom
    let lowest = |name: &str| {
        prims(name)
            .iter()
            .filter(|p| p["t"] == "circle")
            .map(|p| p["cy"].as_f64().unwrap_or(0.0))
            .fold(f64::MIN, f64::max)
    };
    if lowest("slope_axis") >= lowest("slope") {
        errors.push("slope_axis: the range does not move the points".into());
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

/// R49: centred edge labels (the last tick, "150%") stay inside the visual, their width taken
/// with a percent sign as wide as it draws (about 0.86 em, wider than the 0.55 em average).
#[test]
fn edge_labels_stay_inside_the_frame() {
    let r = rust_results();
    let width = |t: &str, size: f64| -> f64 {
        t.chars()
            .map(|c| match c {
                '%' => 0.86,
                '\u{a0}' | ' ' => 0.27,
                _ => 0.56,
            })
            .sum::<f64>()
            * size
    };
    let mut errors = Vec::new();
    for (name, _, _, _, w, _) in cases() {
        for p in r[name].as_array().unwrap() {
            if p["t"] != "text" || p["anchor"] != "middle" || p["rotate"].as_f64().unwrap_or(0.0) != 0.0 {
                continue;
            }
            let t = p["text"].as_str().unwrap_or("");
            if !t.contains('%') {
                continue;
            }
            let (x, size) = (p["x"].as_f64().unwrap_or(0.0), p["size"].as_f64().unwrap_or(0.0));
            let half = width(t, size) / 2.0;
            if x + half > w || x - half < 0.0 {
                errors.push(format!(
                    "{name}: {t:?} at {x} spans {:.1}..{:.1} of 0..{w}",
                    x - half,
                    x + half
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_layouts_draw_what_the_data_says() {
    let r = rust_results();
    let count = |name: &str, t: &str, f: &dyn Fn(&Value) -> bool| {
        r[name]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == t && f(p))
            .count()
    };
    // 8 bins of the 30 weighted amounts: one bar per non-empty bin
    assert!(count("hist_basic", "rect", &|p| p["role"] != "card") <= 8);
    assert_eq!(
        count("hist_size", "rect", &|p| p["fill"] == "#AA3300"),
        4,
        "bins of 25 from 0 to 100"
    );
    assert_eq!(count("hist_single", "rect", &|p| p["role"] != "card"), 1);
    // the bullets' labels, bands and targets
    assert_eq!(count("bullet_rows", "text", &|p| p["text"] == "East and West"), 1);
    assert_eq!(
        count("bullet_rows", "line", &|p| p["width"] == 3.0),
        2,
        "two targets (one blank)"
    );
    // boxes: Alpha's 250 is an outlier, Gamma has one value
    assert_eq!(count("box_groups", "circle", &|p| p["opacity"] == 0.75), 1);
    assert_eq!(count("box_options", "circle", &|_| true), 0);
    assert_eq!(count("box_groups", "text", &|p| p["text"] == "Gamma"), 1);
    // dumbbell: three joined rows (Italy has no end), the legend names the two fields
    assert_eq!(count("dumbbell", "path", &|_| true), 3);
    assert_eq!(
        count("dumbbell", "text", &|p| p["text"] == "2015"
            || p["text"] == "2025"),
        2
    );
    assert_eq!(count("slope", "text", &|p| p["text"] == "France 62.50"), 1);
    assert_eq!(count("slope_plain", "text", &|p| p["size"] == 11.0), 0);
    // cumulative: the last bar's label is every weight, each bar at least the one before
    let total: f64 = (0..30).filter(|i| i % 7 != 3).map(|i| f64::from(1 + i % 4)).sum();
    assert_eq!(
        count("hist_cumulative", "text", &|p| p["text"]
            == bicraft_render::spec::fmt_auto(total)),
        1
    );
    let tops: Vec<f64> = r["hist_cumulative"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["t"] == "rect" && p["role"] != "card")
        .map(|p| p["y"].as_f64().unwrap())
        .collect();
    assert!(tops.windows(2).all(|w| w[1] <= w[0] + 0.01), "{tops:?}");
    // density (G110): the bars' areas add up to 1, the cumulative shares end at 1, a curve is a
    // path of many points over the bars, none in cumulative mode
    let units = |name: &str| {
        let (_, kind, data, opts, w, h) = cases().into_iter().find(|c| c.0 == name).unwrap();
        bvis::layout_units(kind, &bvis::Data::from_json(&data), &opts, w, h)
            .unwrap()
            .1
            .units
    };
    let area: f64 = units("hist_density")
        .iter()
        .map(|u| u.stats[4] * (u.stats[1] - u.stats[0]))
        .sum();
    assert!((area - 1.0).abs() < 1e-9, "density area {area}");
    let last = units("hist_cumulative_density");
    assert!((last.last().unwrap().stats[4] - 1.0).abs() < 1e-9);
    // (the wider path under it is its edge, in the page's colour)
    let curves = |name: &str| {
        count(name, "path", &|p| {
            p["points"].as_array().unwrap().len() >= 32 && p["width"].as_f64().unwrap() <= 2.0
        })
    };
    assert_eq!(curves("hist_density_curve"), 1);
    assert_eq!(curves("hist_count_curve"), 1);
    assert_eq!(curves("hist_density"), 0);
    assert_eq!(curves("hist_cumulative_density"), 0);
    // notches (G110): each box is a ten-point outline, its median line half the box's width
    assert_eq!(
        count("box_notch", "poly", &|p| p["points"].as_array().unwrap().len()
            == 10),
        3
    );
    let medians = |name: &str| -> Vec<f64> {
        r[name]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "line" && p["width"] == 2.5)
            .map(|p| (p["x2"].as_f64().unwrap() - p["x1"].as_f64().unwrap()).abs())
            .collect()
    };
    let (plain, notched) = (medians("box_groups"), medians("box_notch"));
    assert_eq!(plain.len(), 3);
    for (a, b) in plain.iter().zip(&notched) {
        assert!((a / 2.0 - b).abs() < 0.02, "{plain:?} {notched:?}");
    }
    // violins (G110): one per box whose values spread (not Gamma's single value), wider than the box
    let violins: Vec<f64> = r["box_violin"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["t"] == "poly")
        .map(|p| {
            let xs: Vec<f64> = p["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| q[0].as_f64().unwrap())
                .collect();
            xs.iter().copied().fold(f64::MIN, f64::max) - xs.iter().copied().fold(f64::MAX, f64::min)
        })
        .collect();
    assert_eq!(violins.len(), 2, "{violins:?}");
    let boxes_w: Vec<f64> = r["box_violin"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["t"] == "rect" && p["role"] != "card")
        .map(|p| p["w"].as_f64().unwrap())
        .collect();
    assert!(
        violins.iter().all(|v| boxes_w.iter().all(|b| v > b)),
        "{violins:?} {boxes_w:?}"
    );
    assert_eq!(count("box_violin_notch_horizontal", "poly", &|_| true), 2 + 3);
    // vertical bullets: the names below, the value bars standing; horizontal boxes: names on the left
    assert_eq!(
        count("bullet_vertical", "text", &|p| p["text"] == "North"
            && p["anchor"] == "middle"),
        1
    );
    assert_eq!(
        count("box_horizontal", "text", &|p| p["text"] == "Gamma"
            && p["anchor"] == "end"),
        1
    );
    assert_eq!(count("box_horizontal", "circle", &|p| p["opacity"] == 0.75), 1);
    // the slope chart's labels (Modern's 11 px tick text) on each side are at least 12 px apart
    for anchor in ["end", "start"] {
        let mut ys: Vec<f64> = r["slope_crowded"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text" && p["size"] == 11.0 && p["anchor"] == anchor)
            .map(|p| p["y"].as_f64().unwrap())
            .collect();
        ys.sort_by(f64::total_cmp);
        assert_eq!(ys.len(), 6, "{anchor}");
        assert!(ys.windows(2).all(|w| w[1] - w[0] >= 11.99), "{anchor}: {ys:?}");
    }
    // a label moved away from its dot has a thin leader line; one in place has none
    let leaders = |name: &str| count(name, "line", &|p| p["width"] == 0.75);
    assert!(leaders("slope_crowded") >= 4, "{}", leaders("slope_crowded"));
    assert_eq!(leaders("slope"), 0);
    assert_eq!(leaders("dumbbell"), 0);
    // the crowded dumbbell: the start labels (anchored at their end, Modern's 11 px value text)
    // at least 12 px apart, the end labels kept on their rows where they clear each other, one
    // leader per moved label
    let pick = |anchor: &str| -> Vec<f64> {
        let mut ys: Vec<f64> = r["dumbbell_crowded"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text" && p["size"] == 11.0 && p["anchor"] == anchor)
            .map(|p| p["y"].as_f64().unwrap())
            .collect();
        ys.sort_by(f64::total_cmp);
        ys
    };
    let (starts, ends) = (pick("end"), pick("start"));
    // the category names are anchored at their end too, at the rows' heights (12 px names)
    // (11 rows of 13, and the line that counts the others, since the legend is 11 px from the plot)
    assert_eq!(ends.len(), 12);
    assert!(starts.windows(2).all(|w| w[1] - w[0] >= 11.99), "{starts:?}");
    // the end labels 60 … 95 are narrow enough to clear each other and stay on their rows; from
    // 100 on, three digits wide, each meets the next and they move 12 px apart
    let rh = 125.0 / 11.0;
    for (i, y) in ends.iter().take(8).enumerate() {
        assert!((y - (35.0 + rh * (i as f64 + 0.5))).abs() < 0.011, "{ends:?}");
    }
    assert!(ends[8..].windows(2).all(|w| w[1] - w[0] >= 11.99), "{ends:?}");
    assert!(
        leaders("dumbbell_crowded") >= 6,
        "{}",
        leaders("dumbbell_crowded")
    );
    assert!(leaders("dumbbell_crowded_pills") >= 6);
    // labels stay inside the plot (G110): a dumbbell's value labels never above the first row's
    // centre or half a text below the plot's top (26 px), whichever is higher; the legend's names
    // (17 px) and the axis below the plot aside. A slope chart's labels never above its axes' top
    // (32 px), its field names (15 px) aside. The ones that cannot fit are left out.
    let lowest = |name: &str, skip: f64, below: f64| {
        r[name]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text" && p["y"] != skip && p["y"].as_f64().unwrap() <= below)
            .map(|p| p["y"].as_f64().unwrap())
            .fold(f64::INFINITY, f64::min)
    };
    // (Modern's 11 px value text, Minimal's 10 px; the overfull case's rows 6.4 px high)
    for (name, h, top) in [
        ("dumbbell_crowded", 200.0, 26.0 + 5.5),
        ("dumbbell_crowded_pills", 260.0, 26.0 + 5.0),
        ("dumbbell_overfull", 180.0, 26.0 + 3.2),
    ] {
        let low = lowest(name, 17.0, h - 26.0);
        assert!(low >= top - 0.011, "{name}: a label at {low}");
    }
    let values = count("dumbbell_overfull", "text", &|p| p["weight"] == 600);
    assert!(
        (16..40).contains(&values),
        "{values} of 40 value labels in 128 px"
    );
    let low = lowest("slope_overfull", 15.0, 150.0);
    assert!(low >= 32.0 - 0.011, "slope_overfull: a label at {low}");
}

/// A dumbbell's texts stay inside the visual across its width: each one's estimated box (0.55
/// of its size per character, from its anchor, a pill 5 px wider) within 0..w and clear of the
/// other texts on its row, whatever the values' width.
#[test]
fn dumbbell_texts_stay_inside_the_visual() {
    let r = rust_results();
    let mut errors = Vec::new();
    for (name, kind, _, _, w, _) in cases() {
        if kind != "dumbbell" {
            continue;
        }
        // (text, y, from, to); a value label's pill reaches 5 px past its text
        let mut boxes: Vec<(String, f64, f64, f64)> = Vec::new();
        let prims = r[name].as_array().cloned().unwrap_or_default();
        for (i, p) in prims.iter().enumerate() {
            if p["t"] != "text" {
                continue;
            }
            let s = p["text"].as_str().unwrap_or("");
            let pill = i
                .checked_sub(1)
                .and_then(|j| prims.get(j))
                .is_some_and(|q| q["role"] == "pill");
            let pad = if pill { 5.0 } else { 0.0 };
            let size = p["size"].as_f64().unwrap_or(0.0);
            // a turned title is as wide as its text is tall
            let turned = p["rotate"].as_f64().is_some_and(|r| r != 0.0);
            let wd = if turned {
                size
            } else {
                s.chars().count() as f64 * size * 0.55
            };
            let x = p["x"].as_f64().unwrap_or(f64::NAN);
            let (a, b) = match p["anchor"].as_str() {
                Some("start") => (x - pad, x + wd + pad),
                Some("end") => (x - wd - pad, x + pad),
                _ => (x - wd / 2.0 - pad, x + wd / 2.0 + pad),
            };
            if a < -0.5 || b > w + 0.5 {
                errors.push(format!("{name}: `{s}` spans {a:.1}..{b:.1}, outside 0..{w}"));
            }
            let y = p["y"].as_f64().unwrap_or(f64::NAN);
            for (t, ty, ta, tb) in &boxes {
                if (ty - y).abs() < 1.0 && a < tb - 0.5 && *ta < b - 0.5 {
                    errors.push(format!(
                        "{name}: `{s}` ({a:.1}..{b:.1}) overlaps `{t}` ({ta:.1}..{tb:.1})"
                    ));
                }
            }
            boxes.push((s.to_string(), y, a, b));
        }
    }
    // the wide values are all drawn: there is room for them
    let values = |name: &str| {
        r[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| {
                p["t"] == "text"
                    && p["anchor"] != "middle"
                    && p["text"].as_str().is_some_and(|s| s.contains(','))
            })
            .count()
    };
    for name in ["dumbbell_wide_values", "dumbbell_wide_values_pills"] {
        if values(name) != 8 {
            errors.push(format!("{name}: {} of 8 value labels drawn", values(name)));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_typescript_layouts_match_the_rust_ones() {
    let node = std::process::Command::new("node").arg("--version").output();
    if !node.is_ok_and(|o| o.status.success()) {
        eprintln!(
            "note: node is not on the PATH; the TypeScript layouts are not compared (development check)"
        );
        return;
    }
    let dir = TempDir::new("bvis-golden");
    let mut harness = String::from("var fs = require('fs');\nvar L = {};\n");
    for d in DEFS {
        harness.push_str(&format!(
            "L[{:?}] = {};\n",
            d.kind,
            layout_script(d.kind).unwrap()
        ));
    }
    harness.push_str(
        "var cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n\
         var out = {}; var faded = {};\n\
         for (var i = 0; i < cases.length; i++) {\n\
           var c = cases[i]; var M = L[c.kind];\n\
           var o = {units: [], hits: []};\n\
           try { out[c.name] = M.turn(M.layoutSaid(M.layout, M.dataFromJson(c.data), c.opts, c.w, c.h, o), c.opts, c.data.locale || '', c.w);\n\
                 faded[c.name] = o.faded || [];\n\
                 var bad = o.hits.filter(function (h) { return h.prim >= out[c.name].length || h.unit >= o.units.length; });\n\
                 if (bad.length) { out[c.name] = {error: 'bad hits ' + JSON.stringify(bad)}; } }\n\
           catch (e) { out[c.name] = {error: String(e && e.stack ? e.stack : e)}; }\n\
         }\n\
         fs.writeFileSync(process.argv[3], JSON.stringify({out: out, faded: faded}));\n",
    );
    let script = dir.join("harness.js");
    std::fs::write(&script, harness).unwrap();
    let input: Vec<Value> = cases()
        .into_iter()
        .map(|(name, kind, data, opts, w, h)| json!({"name": name, "kind": kind, "data": data, "opts": opts, "w": w, "h": h}))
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
    let got: Value = serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    let ts = &got["out"];
    let mut errors = Vec::new();
    // the units dimmed under a highlight, the same in both
    for (name, kind, data, opts, w, h) in cases() {
        let (_, u) = bvis::layout_units(kind, &bvis::Data::from_json(&data), &opts, w, h).unwrap();
        if let Err(e) = same(&got["faded"][name], &json!(u.faded), name) {
            errors.push(format!("faded units: {e}"));
        }
    }
    for (name, want) in &rust_results() {
        if let Err(e) = same(&ts[name], want, name) {
            let clip = |v: &Value| v.to_string().chars().take(600).collect::<String>();
            errors.push(format!(
                "{e}\n  ts:   {}\n  rust: {}",
                clip(&ts[name]),
                clip(want)
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn the_packages_capabilities_follow_the_api_schema() {
    let schema_path =
        Path::new(crate::ENGINE).join("tests/report/powerbi-visuals-api/schema.capabilities.json");
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(schema_path).unwrap()).unwrap();
    for d in DEFS {
        let read = bicraft_pbix::pbiviz::read_pbiviz(&package_bytes(d.kind).unwrap()).unwrap();
        let name = format!("resources/{}.pbiviz.json", d.guid);
        let (_, body) = read.files.iter().find(|(n, _)| *n == name).unwrap();
        let v: Value = serde_json::from_slice(body).unwrap();
        let caps = &v["capabilities"];
        let issues = bicraft_pbir::JsonSchema::new(schema.clone()).validate(caps);
        assert!(issues.is_empty(), "{}: {issues:?}\n{caps}", d.kind);
        assert_eq!(caps["privileges"], json!([]), "{}", d.kind);
        assert_eq!(caps["supportsKeyboardFocus"], json!(true), "{}", d.kind);
        assert_eq!(v["visual"]["displayName"], d.display_name);
        // every option the engine accepts is declared, with its role names
        for p in bicraft_engine::bvis::props(d) {
            assert!(
                caps["objects"][p.object]["properties"][p.property].is_object(),
                "{}: {}.{}",
                d.kind,
                p.object,
                p.property
            );
        }
        let roles: Vec<&str> = caps["dataRoles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(roles, d.roles.iter().map(|r| r.name).collect::<Vec<_>>());
        assert!(
            v["content"]["js"]
                .as_str()
                .unwrap()
                .starts_with(&format!("var {}=", d.guid))
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------------------------

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "let Source = #table(type table [K = text, G = text, V = Int64.Type], {{\"a\", \"x\", 10}, {\"b\", \"x\", 20}, {\"c\", \"y\", 35}, {\"d\", \"y\", 40}, {\"e\", \"y\", 400}}) in Source"}),
    );
    for (name, e) in [
        ("Total", "SUM(T[V])"),
        ("Rows", "COUNTROWS(T)"),
        ("Target", "100"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, visual_type: &str, fields: Value, y: i64) -> String {
    let p = page(s);
    run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": visual_type, "x": 10, "y": y, "width": 400, "height": 160, "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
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

#[test]
fn set_bicraft_visual_embeds_converts_and_the_renderer_draws_it() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let p = page(&s);
    let hist = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[V]"}, {"role": "Y", "field": "[Rows]"}]),
        10,
    );
    let bullet = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Target]"}]),
        180,
    );
    let boxes = add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "T[G]"}, {"role": "Values", "field": "T[K]"}, {"role": "Values", "field": "[Total]"}]),
        350,
    );
    let pairs = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Target]"}, {"role": "Y", "field": "[Rows]"}]),
        520,
    );
    let out = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": hist, "kind": "histogram", "options": {"bins": {"count": 4}, "colors": {"fill": "#aa3300"}}}),
    );
    assert_eq!(out["installed"], true, "{out}");
    assert_eq!(out["converted_from"], "clusteredColumnChart");
    assert_eq!(
        out["fields"],
        json!([{"role": "values", "field": "T[V]"}, {"role": "frequency", "field": "[Rows]"}])
    );
    assert_eq!(
        out["options"],
        json!({"bins": {"count": 4.0}, "colors": {"fill": "#AA3300"}})
    );
    assert_eq!(out["warnings"], json!([]));
    let out = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": bullet, "kind": "bullet"}),
    );
    assert_eq!(
        out["fields"],
        json!([{"role": "category", "field": "T[K]"}, {"role": "value", "field": "[Total]"}, {"role": "target", "field": "[Target]"}])
    );
    let out = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": boxes, "kind": "box_plot"}),
    );
    assert_eq!(
        out["fields"],
        json!([{"role": "category", "field": "T[G]"}, {"role": "sample", "field": "T[K]"}, {"role": "value", "field": "[Total]"}])
    );
    let out = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": pairs, "kind": "dumbbell", "options": {"style": {"slope": true}}}),
    );
    assert_eq!(
        out["fields"],
        json!([{"role": "category", "field": "T[K]"}, {"role": "start", "field": "[Total]"}, {"role": "end", "field": "[Target]"}])
    );
    assert_eq!(out["dropped"], json!([{"role": "Y", "field": "[Rows]"}]));
    let listed = run(&mut s, "report.custom_visuals", json!({}));
    assert_eq!(listed["embedded"].as_array().unwrap().len(), 4, "{listed}");
    for e in listed["embedded"].as_array().unwrap() {
        assert_eq!(e["registered"], true, "{listed}");
        assert_eq!(e["issues"], json!([]), "{listed}");
    }
    // the snapshot carries the kind and options; the data is the model's
    for (v, kind) in [
        (&hist, "histogram"),
        (&bullet, "bullet"),
        (&boxes, "box_plot"),
        (&pairs, "dumbbell"),
    ] {
        let sv = snap_visual(&s, v);
        assert_eq!(sv["bicraft_visual"]["kind"], kind, "{sv}");
        assert_eq!(sv["data"]["status"], "ok", "{kind}: {}", sv["data"]);
    }
    assert_eq!(
        snap_visual(&s, &pairs)["bicraft_visual"]["options"],
        json!({"style": {"slope": true}})
    );
    let r = run(&mut s, "report.render", json!({"page": p, "system_fonts": false}));
    for v in r["pages"][0]["visuals"].as_array().unwrap() {
        assert_eq!(v["status"], "drawn", "{v}");
    }
    // the renderer lays the histogram out from the model's data: 5 values, 4 bins
    let sv = snap_visual(&s, &hist);
    assert_eq!(sv["data"]["rows"].as_array().unwrap().len(), 5, "{}", sv["data"]);
    // a second call: the package is there, an option removed
    let again = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": hist, "kind": "histogram", "options": {"colors": {"fill": null}}}),
    );
    assert_eq!(again["installed"], false);
    assert_eq!(again["converted_from"], Value::Null);
    assert_eq!(again["options"], json!({"bins": {"count": 4.0}}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        snap_visual(&s, &hist)["bicraft_visual"]["options"]["colors"]["fill"],
        "#AA3300"
    );
    // PDF export draws the same
    let dir = TempDir::new("bvis");
    let pdf = dir.join("r.pdf");
    let r = run(
        &mut s,
        "report.export_pdf",
        json!({"out": pdf, "system_fonts": false}),
    );
    for v in r["pages"][0]["visuals"].as_array().unwrap() {
        assert_eq!(v["status"], "drawn", "{v}");
    }
    // saved and reopened: the packages, the types and the options
    for file in ["Shop.pbip", "Shop.pbix"] {
        run(&mut s, "file.save_as", json!({"path": dir.join(file)}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": dir.join(file)}));
        assert_eq!(
            snap_visual(&back, &hist)["bicraft_visual"]["options"]["bins"]["count"],
            4.0,
            "{file}"
        );
        assert_eq!(
            snap_visual(&back, &boxes)["bicraft_visual"]["kind"],
            "box_plot",
            "{file}"
        );
        let again = run(
            &mut back,
            "visual.set_bicraft_visual",
            json!({"page": p, "visual": bullet, "kind": "bullet"}),
        );
        assert_eq!(
            again["installed"], false,
            "{file}: the package survives byte for byte"
        );
    }
}

/// A bullet's value colour set by a measure (the format pane's fx, G146 from the Energy
/// template): written as a rule on every data point, read back, evaluated row by row and drawn.
#[test]
fn a_bullet_takes_its_value_colour_from_a_measure_row_by_row() {
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Colour", "expression": "IF(SUM(T[V]) > 100, \"#B4540A\", \"#2B6A94\")"}),
    );
    let p = page(&s);
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[G]"}, {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Target]"}]),
        10,
    );
    run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": v, "kind": "bullet",
               "options": {"colors": {"value": {"measure": "[Colour]"}}, "style": {"preset": "minimal"}}}),
    );
    // the rule sits on every data point (a data view wildcard), no constant beside it
    let vis = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .find(|x| x.name == v)
        .unwrap()
        .clone();
    let colors = vis.visual_extra["objects"]["colors"].as_array().unwrap().clone();
    let rule = colors
        .iter()
        .find(|e| e["selector"]["data"][0]["dataViewWildcard"].is_object())
        .unwrap_or_else(|| panic!("no wildcard entry: {colors:?}"));
    assert_eq!(
        rule["properties"]["value"]["solid"]["color"]["expr"]["Measure"]["Property"],
        "Colour"
    );
    assert!(
        !colors
            .iter()
            .any(|e| e["selector"].is_null() && !e["properties"]["value"].is_null()),
        "{colors:?}"
    );
    let sv = snap_visual(&s, &v);
    assert_eq!(
        sv["bicraft_visual"]["options"]["colors"]["value"],
        json!({"measure": "[Colour]"})
    );
    // evaluated in each row's filters: x sums 30, y 475
    assert_eq!(
        sv["data"]["row_colors"]["colors.value"],
        json!(["#2B6A94", "#B4540A"]),
        "{}",
        sv["data"]
    );
    // and drawn
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        raw: true,
        ..bicraft_render::RenderOptions::default()
    };
    let img = bicraft_render::render_page(
        &s.snapshot(),
        0,
        &std::collections::HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &o,
    )
    .unwrap();
    for (r, g, b) in [(0xB4, 0x54, 0x0A), (0x2B, 0x6A, 0x94)] {
        let n = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                px[3] == 255
                    && (i32::from(px[0]) - r).abs() <= 2
                    && (i32::from(px[1]) - g).abs() <= 2
                    && (i32::from(px[2]) - b).abs() <= 2
            })
            .count();
        assert!(n > 20, "#{r:02X}{g:02X}{b:02X}: {n} pixels");
    }
    // without a category Power BI Desktop 2.160.1151.0 hands the visual no row colour (it draws
    // the static one): neither does the snapshot
    run(
        &mut s,
        "visual.unbind",
        json!({"page": p, "visual": v, "role": "category"}),
    );
    let sv = snap_visual(&s, &v);
    assert!(sv["data"]["row_colors"].is_null(), "{}", sv["data"]);
    run(&mut s, "edit.undo", json!({}));
    // a constant replaces the rule
    run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": v, "kind": "bullet", "options": {"colors": {"value": "#123456"}}}),
    );
    let sv = snap_visual(&s, &v);
    assert_eq!(sv["bicraft_visual"]["options"]["colors"]["value"], "#123456");
    assert!(sv["data"]["row_colors"].is_null(), "{}", sv["data"]);
    // refused: a measure where the visual reads no row colour, a column, an unknown measure
    for (opts, want) in [
        (
            json!({"colors": {"target": {"measure": "[Colour]"}}}),
            "takes a measure only on colors.value",
        ),
        (json!({"colors": {"value": {"measure": "T[V]"}}}), "not a measure"),
        (json!({"colors": {"value": {"measure": "[Nope]"}}}), "Nope"),
    ] {
        let e = fails(
            &mut s,
            "visual.set_bicraft_visual",
            json!({"page": p, "visual": v, "kind": "bullet", "options": opts}),
        );
        assert!(e.contains(want), "{e}");
    }
    // the dumbbell's dots take theirs the same way
    let d = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[G]"}, {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Target]"}]),
        200,
    );
    run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": d, "kind": "dumbbell", "options": {"colors": {"end": {"measure": "[Colour]"}}}}),
    );
    assert_eq!(
        snap_visual(&s, &d)["data"]["row_colors"]["colors.end"],
        json!(["#2B6A94", "#B4540A"])
    );
}

/// The bullet and the dumbbell, one row per category, take a tooltips well: a field in the
/// source visual's Tooltips well lands there, and the visual's data carries it for the row's
/// tooltip (G146). The histogram and box plot, whose units are many rows, have none.
#[test]
fn bullets_and_dumbbells_take_a_tooltips_well() {
    let mut s = session();
    let p = page(&s);
    for (kind, fields) in [
        (
            "bullet",
            json!([{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"},
                   {"role": "Tooltips", "field": "[Rows]"}]),
        ),
        (
            "dumbbell",
            json!([{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"},
                   {"role": "Y", "field": "[Target]"}, {"role": "Tooltips", "field": "[Rows]"}]),
        ),
    ] {
        let v = add(&mut s, "clusteredColumnChart", fields, 10);
        let out = run(
            &mut s,
            "visual.set_bicraft_visual",
            json!({"page": p, "visual": v, "kind": kind}),
        );
        let got = out["fields"].as_array().cloned().unwrap_or_default();
        assert!(
            got.contains(&json!({"role": "tooltips", "field": "[Rows]"})),
            "{kind}: {out}"
        );
        let snap = snap_visual(&s, &v);
        let roles: Vec<&str> = snap["data"]["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["role"].as_str())
            .collect();
        assert!(
            roles.iter().any(|r| r.eq_ignore_ascii_case("tooltips")),
            "{kind}: {snap}"
        );
    }
}

#[test]
fn set_bicraft_visual_checks_everything_before_changing_the_report() {
    let mut s = session();
    let p = page(&s);
    let v = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"}]),
        10,
    );
    let bad = [
        (json!({"page": p, "visual": v}), "kind"),
        (json!({"page": p, "visual": v, "kind": "pie"}), "histogram"),
        (
            json!({"page": p, "visual": v, "kind": "histogram", "options": 3}),
            "options",
        ),
        (
            json!({"page": p, "visual": v, "kind": "histogram", "options": {"bins": {"colour": 1}}}),
            "no such option",
        ),
        (
            json!({"page": p, "visual": v, "kind": "histogram", "options": {"bins": {"count": 0}}}),
            "from 1 to 200",
        ),
        (
            json!({"page": p, "visual": v, "kind": "histogram", "options": {"bins": {"count": 2.5}}}),
            "whole number",
        ),
        (
            json!({"page": p, "visual": v, "kind": "bullet", "options": {"colors": {"value": "blue"}}}),
            "#RRGGBB",
        ),
        (
            json!({"page": p, "visual": v, "kind": "dumbbell", "options": {"style": {"slope": "yes"}}}),
            "true or false",
        ),
        (
            json!({"page": p, "visual": "nope", "kind": "bullet"}),
            "no visual named",
        ),
        (json!({"page": p, "visual": v, "kind": "bullet", "x": 1}), "x"),
    ];
    for (params, want) in bad {
        let e = fails(&mut s, "visual.set_bicraft_visual", params.clone());
        assert!(e.contains(want), "{params}: {e}");
    }
    assert!(
        s.report.as_ref().unwrap().resources.is_empty(),
        "nothing was embedded"
    );
    // a bullet without a measure warns
    let col_only = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[K]"}]),
        200,
    );
    let out = run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": p, "visual": col_only, "kind": "bullet"}),
    );
    assert!(out["warnings"][0].as_str().unwrap().contains("`value`"), "{out}");
    assert!(def("histogram").is_some() && def("pie").is_none());
}

/// Power BI Desktop 2.159.1231.0 (2026-11-24) gives one identity per row of the categories (category
/// and sample): a click on a box selects all of its rows, so the page filters to the box's
/// category (the first row's identity alone selected one sample there). The packaged box plot run
/// under Node with the chart pack's stand-in host and document.
#[test]
fn a_box_selects_all_its_rows() {
    if !crate::chart_pack_tests::has_node() {
        eprintln!("note: node is not on the PATH; the box plot is not run (development check)");
        return;
    }
    let d = def("box_plot").unwrap();
    let pkg = crate::chart_pack_tests::package_json(d.guid, &package_bytes("box_plot").unwrap());
    let mut script = String::from(crate::chart_pack_tests::DOM);
    script.push_str(pkg["content"]["js"].as_str().unwrap());
    script.push_str(&format!("\nvar Box = {}.default;\n", d.guid));
    script.push_str(
        r#"
var cats = [col("Dept", "category", ["E", "E", "E", "N"]), col("Id", "sample", ["a", "b", "c", "d"])];
var vals = [col("Score", "value", [1, 2, 9, 4], "0")];
var element = new El("div"); var host = makeHost("en-US"); host.cats = cats;
var v = Box.create({ element: element, host: host });
v.update({ dataViews: [dataView(cats, vals)], viewport: { width: 400, height: 300 } });
function walk(e, out) { e.children.forEach(function (c) { if (c.attrs.tabindex === "0") { out.push(c); } walk(c, out); }); return out; }
var points = walk(element.all("svg")[0], []);
fire(points[0], "click");
var out = { boxes: points.length, selected: host.sel.map(function (s) { return s.k; }), on: points.map(function (p) { return p.attrs["aria-selected"]; }) };
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"#,
    );
    let dir = TempDir::new("bvis-box-select");
    let path = dir.join("box.js");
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
    assert_eq!(
        got,
        json!({"boxes": 2, "selected": ["E|a", "E|b", "E|c"], "on": ["true", "false"]})
    );
}

/// G146: BIcraft's own Format pane draws a card row for every format option of the four visuals
/// (their own, then the Style card's), named in English and French, from the snapshot's
/// `bicraft_visual.cards`; the bullet's value colour, which a measure may set row by row, has its
/// "Bind to a measure" list.
#[test]
fn every_format_option_has_a_card_row_in_the_snapshot() {
    let mut s = session();
    for (k, d) in DEFS.iter().enumerate() {
        let v = add(&mut s, d.guid, json!([]), 10 + 170 * k as i64);
        let cards = snap_visual(&s, &v)["bicraft_visual"]["cards"].clone();
        for p in bicraft_engine::bvis::props(d) {
            let row = cards
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["object"] == p.object)
                .flat_map(|c| c["props"].as_array().cloned().unwrap_or_default())
                .find(|r| r["name"] == p.property);
            let Some(row) = row else {
                panic!("{}: no row for {}.{} in {cards}", d.kind, p.object, p.property);
            };
            assert!(
                !row["en"].as_str().unwrap_or("").is_empty() && !row["fr"].as_str().unwrap_or("").is_empty(),
                "{}: {row}",
                d.kind
            );
        }
        if let Some(axis) = cards
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["object"] == "axis")
        {
            assert_ne!(axis["en"], axis["fr"], "{}: the axis card is translated", d.kind);
        }
        if d.kind == "bullet" {
            let value = cards
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|c| c["props"].as_array().cloned().unwrap_or_default())
                .find(|r| r["name"] == "value")
                .unwrap_or_default();
            assert_eq!(value["fx"], true, "{value}");
        }
    }
}

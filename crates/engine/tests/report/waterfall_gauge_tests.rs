//! BIcraft Waterfall+ and BIcraft Gauge / KPI+ (docs/formats/waterfall-gauge.md "Waterfall+" and
//! "Gauge / KPI+"), two visuals of BIcraft's chart pack: the renderer's Rust layouts against
//! `waterfall_gauge_golden.json` (a case for each option, hostile inputs, highlights), the
//! visuals' TypeScript layouts against the Rust under Node (a development check that prints a
//! note and passes when Node is missing), both packaged visuals run under Node with a stand-in
//! host (landing page, tooltips, selection, high contrast, format pane), and both visuals added
//! to a report by name, drawn by `report.render` and PDF export, formatted and kept through PBIX
//! and PBIP. `BICRAFT_BLESS=1` rewrites the golden file from the Rust layouts.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{VISUALS, find, install, layout_script, package_bytes};
use bicraft_render::chart_pack;
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, english_marks, has_node, package_json};
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Golden layouts
// ---------------------------------------------------------------------------------------------

/// Monthly steps: [category, group, subtotal flag, target, value].
fn steps() -> Value {
    json!([
        ["Jan", "Q1", null, null, 120],
        ["Feb", "Q1", null, null, -45],
        ["Mar", "Q1", null, null, 30],
        ["Apr", "Q2", null, null, -80],
        ["May", "Q2", null, null, 65],
        ["Jun", "Q2", null, null, 20]
    ])
}

/// Two measures (revenue, costs) by region: [category, group, subtotal flag, target, revenue, costs].
fn breakdown() -> Value {
    json!([
        ["North", null, null, null, 120, -40],
        ["South", null, null, null, 90, -55],
        ["West", null, null, null, null, -20]
    ])
}

fn with_target(target: f64) -> Value {
    let mut rows = steps();
    for r in rows.as_array_mut().unwrap() {
        r[3] = json!(target / 6.0);
    }
    rows
}

/// [trend, value, target, min, max, t1, t2, t3, previous] by month.
fn trend() -> Value {
    json!([
        ["2024-01-01T00:00:00", 52, 70, null, null, null, null, null, null],
        ["2024-02-01T00:00:00", 61, 70, null, null, null, null, null, null],
        ["2024-03-01T00:00:00", 58, 75, null, null, null, null, null, null],
        ["2024-04-01T00:00:00", 66, 75, null, null, null, null, null, null],
        ["2024-05-01T00:00:00", 79, 80, null, null, null, null, null, null]
    ])
}

/// [trend, value, target, min, max, t1, t2, t3, previous, multiples]: two months (1 and 2) for North and
/// South, one for a blank region (null).
fn multiples() -> Value {
    let row = |day: u32, v: Value, target: Value, m: Value| {
        json!([
            format!("2024-0{day}-01T00:00:00"),
            v,
            target,
            null,
            null,
            null,
            null,
            null,
            null,
            m
        ])
    };
    json!([
        row(1, json!(52), json!(70), json!("North")),
        row(2, json!(61), json!(70), json!("North")),
        row(1, json!(80), json!(75), json!("South")),
        row(2, json!(72), json!(75), json!("South")),
        row(2, json!(40), json!(50), Value::Null),
        row(1, Value::Null, json!(50), json!("East")),
        row(2, json!(33), Value::Null, json!("West"))
    ])
}

fn one(value: Value, target: Value, min: Value, max: Value, t: [Value; 3]) -> Value {
    let [t1, t2, t3] = t;
    json!([[null, value, target, min, max, t1, t2, t3, null]])
}

/// An income statement of ten lines, the names of some of them long: [category, group, subtotal flag,
/// target, value].
fn accounts() -> Value {
    json!([
        ["Sales of goods", null, null, null, 420],
        ["Purchases and changes in stock", null, 1, null, -185],
        ["Salaries", null, null, null, -96],
        ["Rent", null, null, null, -34],
        ["Operating subsidies", null, 1, null, 18],
        ["Interest", null, null, null, -12],
        ["Tax", null, null, null, -29]
    ])
}

/// A service level by month: ten months between 90 and 96 %, the last two under.
fn service(values: &[f64], target: Value) -> Value {
    let rows = values.iter().enumerate();
    rows.map(|(i, v)| {
        let day = format!("2025-{:02}-01T00:00:00", i + 1);
        json!([day, v, target, null, null, null, null, null, null])
    })
    .collect()
}

const SERVICE: [f64; 12] = [
    0.92, 0.94, 0.93, 0.95, 0.94, 0.96, 0.93, 0.94, 0.92, 0.91, 0.90, 0.87,
];

pub(crate) fn cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let hl: Vec<Value> = steps()
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let v = r[4].as_f64().unwrap();
            json!([if i % 2 == 0 { json!(v / 2.0) } else { Value::Null }])
        })
        .collect();
    let measures = json!([
        [null, null, null, 900, 500, 320, -140, -60, 85],
        [null, null, null, null, 250, 80, -40, null, 15]
    ]);
    let three = || [json!(40), json!(70), json!(90)];
    let set = crate::chart_pack_tests::text_set;
    vec![
        // every ink, line and spacing the format pane sets (G151)
        (
            "wf_inks",
            "waterfall",
            json!({"rows": with_target(260.0), "options": {
                "subtotalFill": "#aa5500", "connectorColor": "#00AA00", "targetFill": "#123456",
                "targetWidth": 5, "targetStyle": "dashed", "varianceColor": "#990099",
                "gridColor": "#FF0000", "gridWidth": 2, "gridStyle": "dashed", "axisColor": "#0000FF",
                "plotColor": "#FFFFCC", "plotTransparency": 40, "outlineShow": true,
                "outlineColor": "#333333", "outlineWidth": 1.5, "barWidth": 50
            }}),
            640.0,
            320.0,
        ),
        // the data labels on a background (`labels.enableBackground`, colour, transparency)
        (
            "wf_label_chips",
            "waterfall",
            json!({"rows": with_target(260.0), "options": {
                "labelBackground": true, "labelBackgroundColor": "#FFEEAA", "labelBackgroundTransparency": 25
            }}),
            640.0,
            320.0,
        ),
        (
            "wf_label_chips_horizontal",
            "waterfall",
            json!({"rows": steps(), "options": {
                "orientation": "horizontal", "labelBackground": true, "labelMode": "both"
            }}),
            520.0,
            360.0,
        ),
        (
            "wf_inks_horizontal",
            "waterfall",
            json!({"rows": with_target(90.0), "options": {
                "orientation": "horizontal", "gridShow": false, "targetStyle": "dotted",
                "targetWidth": 2, "outlineShow": true, "barWidth": 90, "plotColor": "#EEEEEE",
                "gridStyle": "nonsense", "gridWidth": 99
            }}),
            520.0,
            360.0,
        ),
        (
            "wf_inks_dotted_grid",
            "waterfall",
            json!({"rows": steps(), "options": {"gridStyle": "dotted", "gridWidth": 1.5, "barWidth": 5}}),
            640.0,
            300.0,
        ),
        (
            "gauge_inks_arc",
            "gauge",
            json!({"rows": one(json!(72), json!(80), json!(0), json!(100), three()), "options": {
                "needle": true, "thresholdTicks": true, "needleColor": "#AA0000", "tickColor": "#00AA00",
                "scaleColor": "#0000AA", "targetWidth": 6, "badColor": "#FF00FF"
            }}),
            360.0,
            240.0,
        ),
        (
            "gauge_inks_bullet",
            "gauge",
            json!({"rows": trend(), "options": {
                "gaugeStyle": "bullet", "targetWidth": 1, "scaleColor": "#663300",
                "trendColor": "#008080", "goodColor": "#000080", "badColor": "#800000"
            }}),
            360.0,
            240.0,
        ),
        (
            "gauge_inks_kpi",
            "gauge",
            json!({"rows": trend(), "options": {
                "gaugeStyle": "kpi", "trendAxis": true, "trendColor": "#008080", "axisColor": "#FF8800",
                "scaleColor": "#663300", "badColor": "#800000"
            }}),
            320.0,
            240.0,
        ),
        // the axis titles (G151): hidden by default, shown by their card's Title switch, the
        // category field's name and the measures' names, in both orientations
        (
            "wf_titles_default",
            "waterfall",
            json!({"rows": steps(), "names": ["Amount"], "categoryName": "Month"}),
            640.0,
            320.0,
        ),
        (
            "wf_titles",
            "waterfall",
            json!({"rows": with_target(260.0), "names": ["Amount"], "categoryName": "Month",
                   "text": {"xTitle": {"show": true}, "yTitle": {"show": true, "color": "#663399", "bold": true}}}),
            640.0,
            320.0,
        ),
        (
            "wf_titles_horizontal",
            "waterfall",
            json!({"rows": steps(), "names": ["Amount"], "categoryName": "Month",
                   "options": {"orientation": "horizontal"},
                   "text": {"xTitle": {"show": true, "size": 14, "family": "Georgia"}, "yTitle": {"show": true, "size": 16}}}),
            520.0,
            360.0,
        ),
        (
            "wf_titles_measures",
            "waterfall",
            json!({"rows": [
                        [null, null, null, null, 500, -140, 85],
                        [null, null, null, null, 250, -40, 15]
                    ],
                   "names": ["Revenue", "", "Other income of a rather long name that will not fit in a narrow visual at all"],
                   "categoryName": "",
                   "text": {"xTitle": {"show": true}, "yTitle": {"show": true}}}),
            300.0,
            220.0,
        ),
        // colours from a measure row by row (the format pane's fx, G151): a rise's and a fall's
        // colour where a row has one, the option's elsewhere; none on the steps of several
        // measures (no row of their own), on the total or on a malformed colour
        (
            "wf_fx",
            "waterfall",
            json!({"rows": steps(), "options": {"increaseFill": "#00FF00"}, "fills": {
                "colors.increase": ["#112233", null, "red", null, "#aabbcc"],
                "colors.decrease": [null, "#AA0000", null, null, null, null],
                "colors.total": ["#000000", "#000000", "#000000", "#000000", "#000000", "#000000"]
            }}),
            640.0,
            320.0,
        ),
        (
            "wf_fx_measures",
            "waterfall",
            json!({"rows": [[null, null, null, null, 500, -140], [null, null, null, null, 250, -40]],
                   "names": ["Revenue", "Costs"],
                   "fills": {"colors.increase": ["#112233", "#112233"], "colors.decrease": ["#445566", "#445566"]}}),
            480.0,
            300.0,
        ),
        (
            "wf_fx_breakdown_horizontal",
            "waterfall",
            json!({"rows": breakdown(), "names": ["Revenue", "Costs"], "options": {"breakdown": true, "orientation": "horizontal"},
                   "fills": {"colors.increase": ["#112233", null, "#334455"], "colors.decrease": [null, "#665544", "#778899"]}}),
            520.0,
            360.0,
        ),
        (
            "gauge_fx_multiples",
            "gauge",
            json!({"rows": multiples(), "options": {"gaugeStyle": "kpi", "lowerIsBetter": true}, "fills": {
                "colors.good": [null, "#0000AA", null, "#00AA00", null, null, null],
                "colors.bad": [null, "#AA0000", null, "#AA00AA", "#123456", null, null]
            }}),
            640.0,
            360.0,
        ),
        (
            "gauge_fx_value",
            "gauge",
            json!({"rows": multiples(), "options": {"gaugeStyle": "bullet", "valueFill": "#00FF00"}, "fills": {
                "colors.value": [null, "#0000AB", null, "#00AA0B", null, null, null]
            }}),
            640.0,
            360.0,
        ),
        (
            "gauge_fx_hostile",
            "gauge",
            json!({"rows": trend(), "fills": [1, 2, 3], "options": {"gaugeStyle": "bullet"}}),
            360.0,
            240.0,
        ),
        // the scale's and the target's text cards (G151): font, size and colour
        (
            "gauge_text_scale_arc",
            "gauge",
            json!({"rows": one(json!(72), json!(80), json!(0), json!(100), three()), "options": {
                "thresholdTicks": true, "scaleLabelSize": 13, "scaleLabelFamily": "Georgia",
                "scaleLabelColor": "#aa00aa", "scaleColor": "#0000AA"
            }}),
            360.0,
            240.0,
        ),
        (
            "gauge_text_scale_bullet",
            "gauge",
            json!({"rows": trend(), "options": {"gaugeStyle": "bullet", "scaleLabelSize": 16, "scaleLabelColor": "#008080"}}),
            360.0,
            240.0,
        ),
        (
            "gauge_text_target_kpi",
            "gauge",
            json!({"rows": trend(), "options": {"gaugeStyle": "kpi", "targetLabelSize": 15,
                   "targetLabelFamily": "Courier New", "targetLabelColor": "#008800", "scaleLabelSize": 20}}),
            320.0,
            240.0,
        ),
        // out of range or malformed: the defaults
        (
            "gauge_text_hostile",
            "gauge",
            json!({"rows": trend(), "options": {"gaugeStyle": "kpi", "targetLabelSize": 200,
                   "targetLabelColor": "red", "targetLabelFamily": "Badname", "scaleLabelSize": "12"}}),
            320.0,
            240.0,
        ),
        // the text cards and a fixed value axis (G119)
        (
            "text_waterfall",
            "waterfall",
            json!({"rows": steps(), "text": set(), "options": {"yStart": -100, "yEnd": 200}}),
            640.0,
            320.0,
        ),
        (
            "text_waterfall_horizontal",
            "waterfall",
            json!({"rows": steps(), "text": set(), "options": {"orientation": "horizontal"}}),
            520.0,
            360.0,
        ),
        (
            "text_waterfall_hidden",
            "waterfall",
            json!({"rows": steps(), "text": crate::chart_pack_tests::text_hidden()}),
            640.0,
            320.0,
        ),
        (
            "text_gauge_kpi",
            "gauge",
            json!({"rows": trend(), "text": set(), "options": {"gaugeStyle": "kpi"}}),
            320.0,
            220.0,
        ),
        (
            "text_gauge_arc",
            "gauge",
            json!({"rows": one(json!(72), json!(80), json!(0), json!(100), three()), "text": set()}),
            360.0,
            240.0,
        ),
        // left to itself the waterfall lies down for the names it would cut; as an income statement
        // it has its percentages in a column of their own
        (
            "wf_auto_lies",
            "waterfall",
            json!({"rows": accounts()}),
            480.0,
            320.0,
        ),
        (
            "wf_auto_too_low",
            "waterfall",
            json!({"rows": accounts()}),
            480.0,
            110.0,
        ),
        (
            "wf_statement",
            "waterfall",
            json!({"rows": accounts(), "options": {"orientation": "statement"}, "formats": ["", "", "", "", "#,0"]}),
            480.0,
            320.0,
        ),
        (
            "wf_statement_both_rtl_dark",
            "waterfall",
            json!({"rows": accounts(), "lang": "fr", "theme": {"colors": ["#8BBAFF"], "background": "#1F1F1F"},
                   "options": {"orientation": "statement", "labelMode": "both", "styleDirection": "rtl"}}),
            420.0,
            300.0,
        ),
        (
            "wf_statement_low",
            "waterfall",
            json!({"rows": accounts(), "text": {"y": {"show": true}}, "options": {"orientation": "statement", "gridShow": true}}),
            300.0,
            130.0,
        ),
        (
            "wf_vertical_both",
            "waterfall",
            json!({"rows": steps(), "options": {"orientation": "vertical", "labelMode": "both", "labelBackground": true}}),
            420.0,
            280.0,
        ),
        // the trend over its usual range: found from the past, given, open on a side
        (
            "gauge_zone",
            "gauge",
            json!({"rows": service(&SERVICE, json!(0.95)), "formats": ["mmm", "0%", "0%"], "options": {"gaugeStyle": "zone"}}),
            480.0,
            300.0,
        ),
        (
            "gauge_zone_given_fr_rtl",
            "gauge",
            json!({"rows": service(&SERVICE, Value::Null), "formats": ["mmm", "0%"], "lang": "fr", "options": {
                "gaugeStyle": "zone", "zoneLow": 0.96, "zoneHigh": 0.9, "zoneColor": "#2244AA", "styleDirection": "rtl"}}),
            360.0,
            220.0,
        ),
        (
            "gauge_zone_open_lower",
            "gauge",
            json!({"rows": service(&SERVICE, Value::Null), "formats": ["mmm", "0%"], "options": {
                "gaugeStyle": "zone", "zoneHigh": 0.93, "lowerIsBetter": true, "stylePreset": "bold"}}),
            300.0,
            160.0,
        ),
        (
            "gauge_zone_few",
            "gauge",
            json!({"rows": service(&[3.0, -4.0, 5.0], Value::Null), "options": {"gaugeStyle": "zone"}}),
            300.0,
            200.0,
        ),
        (
            "gauge_zone_no_trend",
            "gauge",
            json!({"rows": one(json!(72), json!(80), json!(0), json!(100), three()), "options": {"gaugeStyle": "zone"}}),
            300.0,
            200.0,
        ),
        (
            "gauge_zone_flat_highlighted",
            "gauge",
            json!({"rows": service(&[5.0; 8], Value::Null), "highlights": [null, 5, null, null, null, null, null, 5],
                   "options": {"gaugeStyle": "zone", "stylePreset": "minimal"}}),
            300.0,
            200.0,
        ),
        (
            "gauge_zone_many",
            "gauge",
            json!({"rows": (0..1000).map(|i| json!([i, (i * 37) % 11 + i / 500])).collect::<Vec<_>>(), "options": {"gaugeStyle": "zone"}}),
            480.0,
            240.0,
        ),
        (
            "gauge_zone_multiples",
            "gauge",
            json!({"rows": multiples(), "options": {"gaugeStyle": "zone", "zoneLow": 50}}),
            640.0,
            420.0,
        ),
        // Waterfall+
        (
            "wf_basic",
            "waterfall",
            json!({"rows": steps(), "formats": ["", "", "", "", "#,0"]}),
            640.0,
            320.0,
        ),
        (
            "wf_horizontal",
            "waterfall",
            json!({"rows": steps(), "options": {"orientation": "horizontal"}}),
            520.0,
            360.0,
        ),
        (
            "wf_groups",
            "waterfall",
            json!({"rows": steps(), "options": {"labelMode": "both"}}),
            720.0,
            320.0,
        ),
        (
            "wf_flag_every",
            "waterfall",
            json!({"rows": [
                ["A", null, null, null, 10], ["B", null, "yes", null, 5], ["C", null, 0, null, -3],
                ["D", null, false, null, 8], ["E", null, null, null, 2], ["F", null, 1, null, -4]
            ], "options": {"subtotalEvery": 4}}),
            640.0,
            300.0,
        ),
        (
            "wf_color_category",
            "waterfall",
            json!({"rows": steps(), "options": {"colorBy": "category", "showConnectors": false}}),
            640.0,
            300.0,
        ),
        (
            "wf_color_rule",
            "waterfall",
            json!({"rows": steps(), "options": {"colorBy": "rule", "ruleValue": 25, "ruleAbove": "#112233", "totalFill": "#7030a0"}}),
            640.0,
            300.0,
        ),
        (
            "wf_target",
            "waterfall",
            json!({"rows": with_target(150.0), "formats": ["", "", "", "#,0", "$#,0.00"]}),
            640.0,
            320.0,
        ),
        (
            "wf_target_horizontal_fr",
            "waterfall",
            json!({"rows": with_target(90.0), "formats": ["", "", "", "", "#,0.0"], "lang": "fr",
                   "options": {"orientation": "horizontal", "labelMode": "percent", "targetFill": "#C00000"}}),
            560.0,
            360.0,
        ),
        // a measure without a format string in French: French marks (Desktop 2.160.1151.0 showed
        // `1,490` there, 2026-12-02)
        (
            "wf_unformatted_fr",
            "waterfall",
            json!({"rows": [["a", null, null, null, 1490], ["b", null, null, null, -275.5], ["c", null, null, null, 18]],
                   "lang": "fr"}),
            480.0,
            260.0,
        ),
        (
            "gauge_unformatted_fr",
            "gauge",
            json!({"rows": one(json!(1490.25), json!(1200), json!(0), json!(2000), three()), "lang": "fr"}),
            300.0,
            180.0,
        ),
        (
            "wf_measures",
            "waterfall",
            json!({"rows": measures, "names": ["Revenue", "Cost of sales", "Opex", "Other"],
                   "formats": ["", "", "", "", "#,0", "#,0", "#,0", "#,0"], "options": {"subtotalEvery": 2}}),
            640.0,
            320.0,
        ),
        (
            "wf_no_total_no_labels",
            "waterfall",
            json!({"rows": steps(), "options": {"showTotal": false, "labelMode": "none", "fontSize": 14}}),
            480.0,
            260.0,
        ),
        (
            "wf_bold_theme",
            "waterfall",
            json!({"rows": steps(), "options": {"stylePreset": "bold", "stylePills": true}, "theme": {"colors": ["#7030A0", "#00A3A3"]}}),
            640.0,
            320.0,
        ),
        (
            "wf_minimal_dark",
            "waterfall",
            json!({"rows": steps(), "options": {"stylePreset": "minimal"}, "theme": {"colors": ["#4A5BE8"], "background": "#1B1A19"}}),
            640.0,
            320.0,
        ),
        // several measures broken down by category, a subtotal after each measure (G117)
        (
            "wf_breakdown",
            "waterfall",
            json!({"rows": breakdown(), "names": ["Revenue", "Costs"], "formats": ["", "", "", "", "#,0", "#,0"],
                   "options": {"breakdown": true}}),
            640.0,
            320.0,
        ),
        (
            "wf_breakdown_horizontal_hl",
            "waterfall",
            json!({"rows": breakdown(), "names": ["Revenue", ""], "lang": "fr",
                   "highlights": [[60, null], [null, -10], [null, null]],
                   "options": {"breakdown": true, "orientation": "horizontal", "subtotalEvery": 2}}),
            560.0,
            360.0,
        ),
        (
            "hl_waterfall",
            "waterfall",
            json!({"rows": steps(), "highlights": hl}),
            640.0,
            320.0,
        ),
        (
            "wf_hostile",
            "waterfall",
            json!({"rows": [
                ["zero", null, null, null, 0], ["neg", null, null, null, -12.5], ["text", null, null, null, "x"],
                ["null", null, null, null, null], ["huge", null, null, null, 1e300], [null, null, null, null, -7],
                [true, null, null, "t", 3], [4.5, null, null, null, -0.25]
            ], "options": {"fontSize": 1e9, "subtotalEvery": -3, "colorBy": 5, "orientation": "sideways"}}),
            500.0,
            300.0,
        ),
        (
            "wf_all_negative",
            "waterfall",
            json!({"rows": [["a", null, null, -5, -10], ["b", null, null, -5, -20], ["c", null, null, null, -5]],
                   "options": {"orientation": "horizontal", "labelMode": "both"}}),
            480.0,
            240.0,
        ),
        // thousands in French: the value axis groups its digits as the tooltip does (G117)
        (
            "wf_thousands_fr",
            "waterfall",
            json!({"rows": [
                ["Jan", null, null, null, 1200], ["Feb", null, null, null, -450], ["Mar", null, null, null, 300.5]
            ], "formats": ["", "", "", "", "#,0"], "lang": "fr"}),
            480.0,
            280.0,
        ),
        // scaling commas, after the digits and after the decimals, with quoted text (1.0.4.0)
        (
            "wf_scaled",
            "waterfall",
            json!({"rows": [
                ["Jan", null, null, null, 1_234_567], ["Feb", null, null, null, -234_567]
            ], "formats": ["", "", "", "", "#,0.0,\"K\""]}),
            480.0,
            280.0,
        ),
        // a small fall near the axis's start: its label after the bar, clear of its name (G117)
        (
            "wf_small_fall_horizontal",
            "waterfall",
            json!({"rows": [
                ["Start", null, null, null, 10], ["Dip", null, null, null, -5], ["Rise", null, null, null, 900],
                ["Drop", null, null, null, -300]
            ], "options": {"orientation": "horizontal"}}),
            420.0,
            240.0,
        ),
        (
            "empty_waterfall",
            "waterfall",
            json!({"rows": [["a", null, null, 3, "x"], ["b", null, null, 4, null]]}),
            300.0,
            200.0,
        ),
        // Gauge / KPI+
        (
            "gauge_arc",
            "gauge",
            json!({"rows": one(json!(72), json!(80), json!(0), json!(100), three())}),
            360.0,
            240.0,
        ),
        (
            "gauge_arc_auto",
            "gauge",
            json!({"rows": one(json!(1234.5), Value::Null, Value::Null, Value::Null, [Value::Null, Value::Null, Value::Null]),
                   "formats": ["", "#,0"]}),
            300.0,
            220.0,
        ),
        (
            "gauge_arc_trend",
            "gauge",
            json!({"rows": trend(), "formats": ["mmm", "0"], "options": {"threshold1": 50, "threshold2": 75, "max": 100}}),
            360.0,
            300.0,
        ),
        (
            "gauge_bullet",
            "gauge",
            json!({"rows": trend(), "formats": ["", "0.0"], "options": {"gaugeStyle": "bullet", "threshold1": 60, "max": 100, "compareTo": "previous"}}),
            480.0,
            200.0,
        ),
        (
            "gauge_bullet_one",
            "gauge",
            json!({"rows": one(json!(0.62), json!(0.7), json!(0), json!(1), [json!(0.5), Value::Null, Value::Null]),
                   "formats": ["", "0%"], "options": {"gaugeStyle": "bullet"}}),
            420.0,
            110.0,
        ),
        (
            "gauge_kpi",
            "gauge",
            json!({"rows": trend(), "formats": ["", "#,0"], "options": {"gaugeStyle": "kpi"}}),
            320.0,
            220.0,
        ),
        (
            "gauge_kpi_fr_lower",
            "gauge",
            json!({"rows": trend(), "formats": ["", "#,0.0"], "lang": "fr",
                   "options": {"gaugeStyle": "kpi", "compareTo": "previous", "lowerIsBetter": true}}),
            320.0,
            220.0,
        ),
        (
            "gauge_kpi_no_trend",
            "gauge",
            json!({"rows": trend(), "options": {"gaugeStyle": "kpi", "showTrend": false}}),
            260.0,
            140.0,
        ),
        (
            "gauge_bands",
            "gauge",
            json!({"rows": one(json!(55), json!(60), json!(0), json!(100), three()),
                   "options": {"band1": "#FFC7CE", "band3": "#C6EFCE", "valueByBand": true, "targetFill": "#000000"}}),
            360.0,
            240.0,
        ),
        (
            "gauge_value_by_band_default",
            "gauge",
            json!({"rows": one(json!(95), Value::Null, json!(0), json!(100), three()), "options": {"valueByBand": true, "lowerIsBetter": true}}),
            360.0,
            240.0,
        ),
        (
            "gauge_roles_range",
            "gauge",
            json!({"rows": one(json!(-15), json!(10), json!(-50), json!(50), [json!(-20), json!(0), json!(80)]),
                   "options": {"min": 0, "max": 5, "threshold1": 1}}),
            360.0,
            240.0,
        ),
        (
            "gauge_bold_dark",
            "gauge",
            json!({"rows": trend(), "options": {"stylePreset": "bold", "threshold1": 60}, "theme": {"colors": ["#E07B00"], "background": "#201F1E"}}),
            360.0,
            280.0,
        ),
        (
            "gauge_minimal",
            "gauge",
            json!({"rows": one(json!(30), json!(50), Value::Null, json!(60), [Value::Null, Value::Null, Value::Null]), "options": {"stylePreset": "minimal"}}),
            300.0,
            200.0,
        ),
        (
            "hl_gauge",
            "gauge",
            json!({"rows": trend(), "highlights": [26, null, null, 0, 40]}),
            360.0,
            300.0,
        ),
        (
            "hl_gauge_kpi",
            "gauge",
            json!({"rows": trend(), "highlights": [26, null, null, null, null], "options": {"gaugeStyle": "kpi"}}),
            320.0,
            220.0,
        ),
        (
            "gauge_many",
            "gauge",
            json!({"rows": (0..100).map(|i| json!([format!("p{i}"), (i * 37 % 100) as f64, null, null, null, null, null, null, null])).collect::<Vec<_>>()}),
            360.0,
            300.0,
        ),
        // scaling commas after the decimals and quoted text (1.0.3.0)
        (
            "gauge_kpi_scaled",
            "gauge",
            json!({"rows": [[null, 7_433_915.0, null, null, null, null, null, null, 6_900_000.0]],
                   "formats": ["", "$#,0.00,,\"M\""], "options": {"gaugeStyle": "kpi"}}),
            300.0,
            168.0,
        ),
        // a short arc writes the variance without its words, whole (1.0.3.0)
        (
            "gauge_arc_short",
            "gauge",
            json!({"rows": [[null, 0.375, 0.38]], "formats": ["", "0.0%"]}),
            300.0,
            136.0,
        ),
        // a short KPI card keeps its sparkline under the reference line (1.0.3.0)
        (
            "gauge_kpi_short",
            "gauge",
            json!({"rows": trend(), "formats": ["", "#,0"], "options": {"gaugeStyle": "kpi", "compareTo": "previous"}}),
            300.0,
            100.0,
        ),
        // threshold ticks, the needle and the sparkline's axis (1.0.5.0)
        (
            "gauge_ticks_needle",
            "gauge",
            json!({"rows": trend(), "formats": ["", "0"],
                   "options": {"threshold1": 50, "threshold2": 65, "threshold3": 75, "max": 100,
                               "thresholdTicks": true, "needle": true, "trendAxis": true}}),
            360.0,
            300.0,
        ),
        (
            "gauge_needle_left_fr_bold",
            "gauge",
            json!({"rows": one(json!(8), json!(60), json!(0), json!(100), three()), "lang": "fr",
                   "options": {"needle": true, "thresholdTicks": true, "stylePreset": "bold"}}),
            300.0,
            180.0,
        ),
        (
            "gauge_ticks_small",
            "gauge",
            json!({"rows": one(json!(55), Value::Null, json!(0), json!(100), three()),
                   "options": {"thresholdTicks": true, "needle": true}}),
            80.0,
            70.0,
        ),
        (
            "hl_gauge_needle",
            "gauge",
            json!({"rows": trend(), "highlights": [26, null, null, 0, null], "options": {"needle": true}}),
            360.0,
            300.0,
        ),
        (
            "gauge_kpi_trend_axis",
            "gauge",
            json!({"rows": trend(), "formats": ["", "#,0.0"], "lang": "fr",
                   "options": {"gaugeStyle": "kpi", "trendAxis": true}}),
            320.0,
            220.0,
        ),
        (
            "gauge_bullet_trend_axis",
            "gauge",
            json!({"rows": trend(), "options": {"gaugeStyle": "bullet", "trendAxis": true, "threshold1": 60}}),
            480.0,
            200.0,
        ),
        // small multiples (1.0.7.0): a gauge per value of the `multiples` role, in a grid
        (
            "gauge_multiples_arc",
            "gauge",
            json!({"rows": multiples(), "formats": ["", "0"], "options": {"threshold1": 50, "threshold2": 75, "max": 100, "needle": true}}),
            600.0,
            320.0,
        ),
        (
            "gauge_multiples_kpi_fr_hl",
            "gauge",
            json!({"rows": multiples(), "lang": "fr", "highlights": [null, 61, null, null, 40, null, null],
                   "options": {"gaugeStyle": "kpi", "compareTo": "previous"}}),
            420.0,
            300.0,
        ),
        (
            "gauge_multiples_bullet_many",
            "gauge",
            json!({"rows": (0..40).map(|i| json!([null, i * 3, 60, null, 120, null, null, null, null, format!("Store {i}")])).collect::<Vec<_>>(),
                   "options": {"gaugeStyle": "bullet"}}),
            500.0,
            400.0,
        ),
        // one scale for all the multiples
        (
            "gauge_multiples_same_scale",
            "gauge",
            json!({"rows": multiples(), "options": {"gaugeStyle": "bullet", "sameScale": true, "threshold1": 50}}),
            600.0,
            320.0,
        ),
        (
            "gauge_multiples_zone_same_scale",
            "gauge",
            json!({"rows": multiples(), "options": {"gaugeStyle": "zone", "sameScale": true, "target": 130}}),
            600.0,
            420.0,
        ),
        // the value's own dynamic format; the scale's stays the field's
        (
            "gauge_own_format",
            "gauge",
            json!({"rows": [["2024-01-01", 800000, 900000], ["2024-02-01", 1250000, 900000]], "formats": ["", "#,0", "#,0"],
                   "own": [null, ["$#,0", "#,0.0,,\" M€\""], null], "options": {"gaugeStyle": "bullet", "compareTo": "previous"}}),
            400.0,
            200.0,
        ),
        (
            "waterfall_own_formats",
            "waterfall",
            json!({"rows": [["a", null, null, null, 1250000], ["b", null, null, null, -400], ["c", null, null, null, 90]],
                   "formats": ["", "", "", "", "#,0"], "names": ["Sales"],
                   "own": [null, null, null, null, ["#,0.0,,\" M€\"", "$#,0", null]], "options": {"labelMode": "both"}}),
            500.0,
            300.0,
        ),
        (
            "gauge_small",
            "gauge",
            json!({"rows": one(json!(7), Value::Null, Value::Null, Value::Null, [Value::Null, Value::Null, Value::Null])}),
            120.0,
            50.0,
        ),
        (
            "gauge_hostile",
            "gauge",
            json!({"rows": [["a", "x", 1e300, "m", -1, 5, 5, 5, null], ["b", -0.0, null, 3, 2, 1e308, -1e308, null, "p"]],
                   "options": {"min": "zero", "max": -5, "gaugeStyle": 3, "band1": "#GGGGGG", "compareTo": "previous"}}),
            300.0,
            200.0,
        ),
        (
            "empty_gauge",
            "gauge",
            json!({"rows": [["a", "x", 3], [null, null, 4]]}),
            300.0,
            200.0,
        ),
    ]
}

fn golden_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/waterfall_gauge_golden.json")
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
            format!(
                "  {}: {{\n    \"prims\": {},\n    \"hits\": {}\n  }}",
                json!(k),
                list(&v["prims"]),
                list(&v["hits"])
            )
        })
        .collect();
    format!("{{\n{}\n}}\n", cases.join(",\n"))
}

fn rust_results() -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, kind, input, w, h) in cases() {
        out.insert(name.into(), chart_pack::layout(kind, &input, w, h).json());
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
        assert_eq!(
            crate::chart_pack_tests::draws_nothing(&v["prims"]),
            name.starts_with("empty"),
            "{name}: {n} primitives"
        );
        for h in v["hits"].as_array().unwrap() {
            assert!(h["prim"].as_u64().unwrap() < n as u64, "{name}: {h}");
        }
    }
}

/// Every text stays inside the visual, every number drawn is finite.
#[test]
fn texts_stay_inside_and_numbers_are_finite() {
    let mut errors = Vec::new();
    for (name, kind, input, w, h) in cases() {
        let out = chart_pack::layout(kind, &input, w, h).json();
        if out.to_string().contains("null") && !name.starts_with("empty") {
            // a `null` would be a NaN written out (hits carry `null` for an absent target)
            for p in out["prims"].as_array().unwrap() {
                assert!(!p.to_string().contains("null"), "{name}: {p}");
            }
        }
        for p in out["prims"].as_array().unwrap() {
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

/// Every number a French layout writes takes French marks.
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

/// Every case laid out by the visuals' TypeScript under Node, `None` without Node.
fn ts_results() -> Option<Value> {
    if !has_node() {
        return None;
    }
    let dir = TempDir::new("waterfall-gauge-ts");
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
           var wrong = (o.hollow || []).some(function (i) {{ return points[i]; }}) || (o.solid || []).some(function (i) {{ return !points[i]; }}) || (c.name === 'gauge_arc' && marks.length === 0);\n\
           out[c.name] = wrong || marks.some(function (i) {{ return !o.prims[i]; }}) ? {{error: 'bad marks'}} : {{prims: o.prims, hits: o.hits}};\n\
         }}\n\
         fs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
        layout_script().unwrap()
    );
    let script = dir.join("harness.js");
    std::fs::write(&script, harness).unwrap();
    let input: Vec<Value> = cases()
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

#[test]
fn the_typescript_layouts_match_the_rust_ones() {
    let Some(ts) = ts_results() else {
        eprintln!(
            "note: node is not on the PATH; the Waterfall+ and Gauge / KPI+ TypeScript layouts are not compared (development check)"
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

/// The value axis groups its digits by the culture, and a small fall's label in the horizontal
/// layout keeps clear of its category name (G117, seen in Power BI Desktop 2.160.1151.0).
#[test]
fn waterfall_axis_follows_the_culture_and_fall_labels_clear_the_names() {
    let r = rust_results();
    let texts = |name: &str| -> Vec<Value> {
        r[name]["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text")
            .cloned()
            .collect()
    };
    let h = texts("wf_small_fall_horizontal");
    let find = |s: &str| {
        h.iter()
            .find(|p| p["text"] == s)
            .unwrap_or_else(|| panic!("{s}: {h:?}"))
    };
    let (label, name) = (find("-5"), find("Dip"));
    let name_x = name["x"].as_f64().unwrap();
    let left = if label["anchor"] == "start" {
        label["x"].as_f64().unwrap()
    } else {
        label["x"].as_f64().unwrap() - 2.0 * label["size"].as_f64().unwrap() * 0.55
    };
    assert!(left >= name_x + 8.0, "-5 from {left}, Dip ends at {name_x}");
    let fr = texts("wf_thousands_fr");
    let all: Vec<&str> = fr.iter().map(|p| p["text"].as_str().unwrap()).collect();
    assert!(all.contains(&"1\u{a0}000"), "{all:?}");
    assert!(
        !all.iter().any(|s| s.contains(',') && !s.contains('%')),
        "{all:?}"
    );
}

/// The Waterfall+'s labels read the scaling commas of their format string, after the digits and
/// after the decimals (`#,0.0,"K"`), as the Gauge / KPI+ and the runtime's `formatNumber` do.
#[test]
fn waterfall_labels_scale_by_their_format() {
    let r = rust_results();
    let texts: Vec<&str> = r["wf_scaled"]["prims"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["t"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect();
    assert!(texts.iter().any(|s| s.contains("1,234.6K")), "{texts:?}");
    assert!(texts.iter().any(|s| s.contains("1,000.0K")), "{texts:?}");
    assert!(!texts.iter().any(|s| s.contains("1,234,567")), "{texts:?}");
}

/// The Data labels card's background (Waterfall+ 1.0.13.0): each value label sits on a rounded
/// box of the colour at its opacity (white by default), drawn just before the label and holding
/// it; without the switch no box is drawn.
#[test]
fn waterfall_labels_sit_on_their_background() {
    let r = rust_results();
    for (case, fill, opacity) in [
        ("wf_label_chips", "#FFEEAA", 0.75),
        ("wf_label_chips_horizontal", "#FFFFFF", 1.0),
    ] {
        let prims = r[case]["prims"].as_array().unwrap();
        let boxes: Vec<usize> = (0..prims.len())
            .filter(|i| prims[*i]["t"] == "rect" && prims[*i]["fill"] == fill)
            .collect();
        assert!(!boxes.is_empty(), "{case}: no label background");
        for i in boxes {
            let (b, t) = (&prims[i], &prims[i + 1]);
            assert_eq!(t["t"], "text", "{case}: {b} is not followed by its label");
            let f = |p: &Value, k: &str| p[k].as_f64().unwrap();
            assert!((f(b, "opacity") - opacity).abs() < 0.01, "{case}: {b}");
            let (w, size) = (
                f(t, "size") * 0.55 * t["text"].as_str().unwrap().chars().count() as f64,
                f(t, "size"),
            );
            let x0 = match t["anchor"].as_str() {
                Some("start") => f(t, "x"),
                Some("end") => f(t, "x") - w,
                _ => f(t, "x") - w / 2.0,
            };
            assert!(
                f(b, "x") < x0 && f(b, "x") + f(b, "w") > x0 + w,
                "{case}: {b} does not hold {t}"
            );
            assert!(
                f(b, "y") < f(t, "y") - size / 2.0 && f(b, "y") + f(b, "h") > f(t, "y") + size / 2.0,
                "{case}: {b} does not hold {t}"
            );
        }
    }
    let plain = r["wf_inks"]["prims"].as_array().unwrap();
    assert!(
        !plain
            .iter()
            .any(|p| p["t"] == "rect" && p["fill"] == "#FFFFFF" && p["rx"] == 3.0)
    );
}

/// The Waterfall+'s running totals: each step floats from the total before it, the subtotals
/// and the total stand on zero at the running total, and the groups close with a subtotal.
#[test]
fn waterfall_steps_run_and_subtotals_close_groups() {
    let out = chart_pack::layout("waterfall", &json!({"rows": steps()}), 640.0, 320.0);
    let bars: Vec<&Value> = out.hits.iter().filter(|h| h.get("item").is_some()).collect();
    let kinds: Vec<&str> = bars.iter().map(|h| h["kind"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        ["step", "step", "step", "sub", "step", "step", "step", "total"]
    );
    let mut run = 0.0;
    for h in &bars {
        let (start, end, value) = (
            h["start"].as_f64().unwrap(),
            h["end"].as_f64().unwrap(),
            h["value"].as_f64().unwrap(),
        );
        if h["kind"] == "step" {
            assert_eq!(start, run, "{h}");
            run += value;
            assert_eq!(end, run, "{h}");
        } else {
            assert_eq!((start, end, value), (0.0, run, run), "{h}");
        }
    }
    assert_eq!(bars[3]["label"], "Q1");
    assert_eq!(run, 110.0);
    // several measures: each one a step, its total over the rows
    let out = chart_pack::layout(
        "waterfall",
        &json!({"rows": [[null, null, null, null, 10, -4], [null, null, null, null, 5, -1]], "names": ["In", "Out"]}),
        400.0,
        300.0,
    );
    let vals: Vec<(String, f64, i64)> = out
        .hits
        .iter()
        .filter(|h| h.get("item").is_some())
        .map(|h| {
            (
                h["label"].as_str().unwrap().to_string(),
                h["value"].as_f64().unwrap(),
                h["row"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        vals,
        [
            ("In".into(), 15.0, -1),
            ("Out".into(), -5.0, -1),
            ("Total".into(), 10.0, -1)
        ]
    );
}

/// With one scale asked for all, every gauge of a grid has the ends of the widest, and those of a page of a scrolled
/// grid keep it; without it each has its own.
#[test]
fn the_multiples_share_one_scale_when_asked() {
    let ends = |first: usize, same: bool| -> Vec<(f64, f64)> {
        let rows: Vec<Value> = (0..40)
            .map(|i| {
                json!([
                    null,
                    if i == 35 { 940 } else { i - 3 },
                    null,
                    null,
                    null,
                    null,
                    null,
                    null,
                    null,
                    format!("Store {i}")
                ])
            })
            .collect();
        let input = json!({"rows": rows, "$first": first,
                           "options": {"gaugeStyle": "bullet", "sameScale": same}});
        let out = chart_pack::layout("gauge", &input, 360.0, 240.0).json();
        let hits = out["hits"].as_array().unwrap().iter();
        hits.filter(|h| h["part"] == "value")
            .map(|h| (h["min"].as_f64().unwrap(), h["max"].as_f64().unwrap()))
            .collect()
    };
    for first in [0, 8] {
        let all = ends(first, true);
        assert!(all.len() > 1 && all.iter().all(|e| *e == all[0]), "{all:?}");
        assert!(all[0].0 < 0.0 && all[0].1 >= 940.0, "{all:?}");
    }
    let own = ends(0, false);
    assert!(own.iter().any(|e| *e != own[0]), "{own:?}");
}

/// Several measures broken down by category: a step for each category of each measure on the
/// running total, each selecting its row and measure, a subtotal named after each measure
/// (G117).
/// Small multiples (G118, 1.0.7.0): a gauge per value of the `multiples` role, in the order first
/// seen, each named above its own cell; a gauge reads only its rows (its latest value and its
/// previous one); the cells do not overlap; at most 36 cells.
#[test]
fn the_multiples_split_into_a_grid_of_gauges() {
    let r = rust_results();
    let titles = |name: &str| -> Vec<(String, f64, f64)> {
        r[name]["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text" && p["weight"] == 600)
            .map(|p| {
                (
                    p["text"].as_str().unwrap().to_string(),
                    p["x"].as_f64().unwrap(),
                    p["y"].as_f64().unwrap(),
                )
            })
            .collect()
    };
    let arc = titles("gauge_multiples_arc");
    let regions = ["North", "South", "(Blank)", "East", "West"];
    let arc: Vec<(String, f64, f64)> = arc
        .into_iter()
        .filter(|t| regions.contains(&t.0.as_str()))
        .collect();
    let names: Vec<&str> = arc.iter().map(|t| t.0.as_str()).collect();
    assert_eq!(names, regions, "{arc:?}");
    let fr = titles("gauge_multiples_kpi_fr_hl");
    assert!(fr.iter().any(|t| t.0 == "(Vide)"), "{fr:?}");
    // each value hit is its own multiple's latest row, compared with its own previous value
    let hits = |name: &str| -> Vec<Value> {
        r[name]["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["part"] == "value")
            .cloned()
            .collect()
    };
    let mut rows: Vec<(i64, Value)> = hits("gauge_multiples_kpi_fr_hl")
        .iter()
        .map(|h| (h["row"].as_i64().unwrap(), h["ref"].clone()))
        .collect();
    rows.dedup();
    assert_eq!(
        rows,
        [
            (1, json!(52.0)),
            (3, json!(80.0)),
            (4, json!(50.0)),
            (6, Value::Null)
        ],
        "{rows:?}"
    );
    // the cells: distinct places, side by side or one under another
    let mut places: Vec<(i64, i64)> = arc
        .iter()
        .map(|t| (t.1.round() as i64, t.2.round() as i64))
        .collect();
    places.sort_unstable();
    places.dedup();
    assert_eq!(places.len(), 5, "{arc:?}");
    // forty stores: 36 gauges where they have room, the four last left out; fewer in less room;
    // the first ones are drawn and the others counted, either way
    let (_, _, input, w, h) = cases()
        .into_iter()
        .find(|c| c.0 == "gauge_multiples_bullet_many")
        .unwrap();
    let drawn = |w: f64, h: f64| {
        let out = chart_pack::layout("gauge", &input, w, h).json();
        let texts: Vec<&str> = out["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect();
        let n = texts.iter().filter(|t| t.starts_with("Store ")).count();
        for i in 0..40 {
            let name = format!("Store {i}");
            assert_eq!(texts.contains(&name.as_str()), i < n, "{name}: {texts:?}");
        }
        let left = format!("{}", 40 - n);
        assert!(
            texts.iter().any(|t| t.contains("not drawn") && t.contains(&left)),
            "{left}: {texts:?}"
        );
        n
    };
    assert_eq!(drawn(1200.0, 1000.0), 36);
    assert!((1..36).contains(&drawn(w, h)));
}

#[test]
fn several_measures_break_down_by_category() {
    let (_, _, input, w, h) = cases().into_iter().find(|c| c.0 == "wf_breakdown").unwrap();
    let out = chart_pack::layout("waterfall", &input, w, h);
    let bars: Vec<(String, String, i64, i64, f64)> = out
        .hits
        .iter()
        .filter(|h| h.get("item").is_some())
        .map(|h| {
            (
                h["kind"].as_str().unwrap().to_string(),
                h["label"].as_str().unwrap().to_string(),
                h["row"].as_i64().unwrap(),
                h["measure"].as_i64().unwrap(),
                h["end"].as_f64().unwrap(),
            )
        })
        .collect();
    let want: Vec<(&str, &str, i64, i64, f64)> = vec![
        ("step", "North", 0, 0, 120.0),
        ("step", "South", 1, 0, 210.0),
        ("sub", "Revenue", -1, 0, 210.0),
        ("step", "North", 0, 1, 170.0),
        ("step", "South", 1, 1, 115.0),
        ("step", "West", 2, 1, 95.0),
        ("total", "Total", -1, 0, 95.0),
    ];
    let want: Vec<(String, String, i64, i64, f64)> = want
        .into_iter()
        .map(|(k, l, r, m, e)| (k.to_string(), l.to_string(), r, m, e))
        .collect();
    assert_eq!(bars, want);
}

// ---------------------------------------------------------------------------------------------
// The packages under Node
// ---------------------------------------------------------------------------------------------

const VISUAL_CASES: &str = r##"
var CASES = {
  waterfall: { cats: [col("Month", "category", ["Jan", "Feb", "Mar"])], vals: [col("Profit", "values", [10, -4, 6], "#,0"), col("Goal", "target", [5, 5, 5], "#,0")],
    missing: [col("Month", "category", ["Jan"])], target: 1 },
  gauge: { cats: [col("Day", "trend", [new Date(2024, 0, 1), new Date(2024, 0, 2), new Date(2024, 0, 3)], "yyyy-MM-dd")],
    vals: [col("Sales", "value", [50, 60, 72], "#,0"), col("Goal", "target", [80, 80, 80], "#,0")],
    missing: [col("Day", "trend", [new Date(2024, 0, 1)])], target: 0 },
  // several measures: a step selects its measure; broken down, its row and its measure (G117)
  waterfall_tooltips: { plugin: "waterfall", cats: [col("Month", "category", ["Jan", "Feb", "Mar"])],
    vals: [col("Profit", "values", [10, -4, 6], "#,0"), col("Goal", "target", [5, 5, 5], "#,0"), col("Units", "tooltips", [41, 42, 43], "0")],
    missing: [col("Month", "category", ["Jan"])], target: 1 },
  gauge_tooltips: { plugin: "gauge", cats: [col("Day", "trend", [new Date(2024, 0, 1), new Date(2024, 0, 2), new Date(2024, 0, 3)], "yyyy-MM-dd")],
    vals: [col("Sales", "value", [50, 60, 72], "#,0"), col("Goal", "target", [80, 80, 80], "#,0"), col("Units", "tooltips", [41, 42, 43], "0")],
    missing: [col("Day", "trend", [new Date(2024, 0, 1)])], target: 0 },
  waterfall_measures: { plugin: "waterfall", cats: [col("Month", "category", ["Jan", "Feb", "Mar"])],
    vals: [col("Profit", "values", [10, -4, 6], "#,0"), col("Cost", "values", [-3, -2, -1], "#,0")],
    missing: [col("Month", "category", ["Jan"])], target: 1 },
  waterfall_breakdown: { plugin: "waterfall", cats: [col("Month", "category", ["Jan", "Feb", "Mar"])],
    vals: [col("Profit", "values", [10, -4, 6], "#,0"), col("Cost", "values", [-3, -2, -1], "#,0")],
    objects: { waterfall: { breakdown: true } },
    missing: [col("Month", "category", ["Jan"])], target: 5 },
  // a date trend Power BI hands as ISO text (seen with small multiples in Desktop 2.160.1151.0,
  // 2026-12-02): the tooltip writes it as a date with its format (G118)
  gauge_iso_dates: { plugin: "gauge", cats: [dated(col("Day", "trend", [iso(1), iso(2), iso(3)], "yyyy-MM-dd"))],
    vals: [col("Sales", "value", [50, 60, 72], "#,0")],
    missing: [col("Day", "trend", [iso(1)])], target: 0 },
  // measures without a format string on a French host: the tooltips group and mark the
  // numbers as the canvas does (`1 490`; Desktop 2.160.1151.0 showed `Cumul 1490`, 2026-12-02)
  waterfall_unformatted_fr: { plugin: "waterfall", locale: "fr-FR", cats: [col("Month", "category", ["Jan", "Feb", "Mar"])],
    vals: [col("Profit", "values", [1490, -275.5, 18])],
    missing: [col("Month", "category", ["Jan"])], target: 1 },
  gauge_unformatted_fr: { plugin: "gauge", locale: "fr-FR", cats: [col("Day", "trend", [new Date(2024, 0, 1), new Date(2024, 0, 2), new Date(2024, 0, 3)], "yyyy-MM-dd")],
    vals: [col("Sales", "value", [1490.25, 1500, 1510])],
    missing: [col("Day", "trend", [new Date(2024, 0, 1)])], target: 0 }
};
// a day of January 2024 as text, whatever the time zone
function iso(day) { return new Date(2024, 0, day).toISOString(); }
function dated(c) { c.source.type = { dateTime: true }; return c; }
var out = {};
Object.keys(CASES).forEach(function (kind) {
  var c = CASES[kind]; var r = {}; var plugin = PLUGINS[c.plugin || kind];
  var element = new El("div"); var host = makeHost(c.locale || "en-US");
  var v = plugin.create({ element: element, host: host });
  v.update({ dataViews: [{ metadata: { columns: [] } }], viewport: { width: 400, height: 300 } });
  r.landing = element.all("p").map(function (p) { return p.textContent; }).join("|");
  var frEl = new El("div"); var fr = plugin.create({ element: frEl, host: makeHost("fr-FR") });
  fr.update({ dataViews: [dataView(c.missing, [])], viewport: { width: 400, height: 300 } });
  r.missing = frEl.all("p").map(function (p) { return p.textContent; }).join("|");
  host.cats = c.cats;
  v.update({ dataViews: [dataView(c.cats, c.vals, c.objects)], viewport: { width: 600, height: 300 } });
  var svg = element.all("svg")[0];
  var points = svg.all("rect").concat(svg.all("path"), svg.all("circle"), svg.all("text"), svg.all("polygon"), svg.all("line")).filter(function (e) { return e.attrs.tabindex === "0"; });
  r.targets = points.length;
  r.role = svg.attrs.role;
  var t = points[c.target];
  r.label = t.attrs["aria-label"];
  fire(t, "mousemove");
  r.tip = host.log[host.log.length - 1];
  r.tip_values = (host.items || []).map(function (i) { return i.value; });
  fire(t, "click");
  r.selected = host.sel.map(function (s) { return s.k; });
  fire(t, "contextmenu");
  r.menu = host.log[host.log.length - 1][1];
  var hcEl = new El("div"); var hc = plugin.create({ element: hcEl, host: makeHost("en-US", true) });
  hc.update({ dataViews: [dataView(c.cats, c.vals)], viewport: { width: 600, height: 300 } });
  var anyText = hcEl.all("svg")[0].all("text")[0];
  r.contrast = anyText ? anyText.attrs.fill : null;
  r.cards = v.getFormattingModel().cards.map(function (k) { return k.uid; });
  var frModel = fr.getFormattingModel();
  r.fr_cards = frModel.cards.map(function (k) { return k.displayName; });
  // (Power BI writes the unit of a slider after its name: the name has none)
  r.sliders = [];
  frModel.cards.forEach(function (k) { (k.groups || []).forEach(function (g) { g.slices.forEach(function (x) { if (x.control.type === "Slider") { r.sliders.push(x.displayName); } }); }); });
  out[kind] = r;
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

/// Each packaged visual under Node with a stand-in host and document: the landing page without
/// fields, a message when its required role is missing, its points with tooltips, selection,
/// the context menu, high contrast and the format pane in English and French.
#[test]
fn the_packaged_visuals_run_under_node() {
    if !has_node() {
        eprintln!(
            "note: node is not on the PATH; the Waterfall+ and Gauge / KPI+ visuals are not run (development check)"
        );
        return;
    }
    let dir = TempDir::new("waterfall-gauge-visuals");
    let mut script = String::from(DOM);
    for kind in ["waterfall", "gauge"] {
        let d = find(kind).unwrap();
        let pkg = package_json(d.guid, &package_bytes(d).unwrap());
        script.push_str(pkg["content"]["js"].as_str().unwrap());
        script.push_str(&format!("\nPLUGINS[{kind:?}] = {}.default;\n", d.guid));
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
        "waterfall": {
            "landing": "BIcraft Waterfall+|No data yet. This visual is drawn from fields in Values.",
            "missing": "Ajoutez des champs dans Valeurs pour dessiner ce visuel.",
            "role": "listbox",
            "label": "Month: Feb, Profit: -4, Running total: 6, Change: -40.0%",
            "tip": ["show", 4], "selected": ["Feb"], "menu": "Feb",
            "sliders": ["Arrondi"],
            "contrast": "#FFFF00", "cards": ["waterfall", "idBars", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent", "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idAxesZone", "idNoticeZone", "colors", "labels", "target", "valueAxis", "legend", "categoryAxis", "plotArea", "outline", "style"],
            "fr_cards": ["Cascade", "Barres", "Remplissage", "Contour et ombre", "Titre", "Toutes les valeurs", "Tous les noms", "Fond et lignes", "Ce qui ressort", "Icônes", "Zone du titre", "Zone de la légende", "Zone du graphique", "Zone des axes", "Zone de l'avis", "Couleurs", "Étiquettes", "Cible", "Axe Y", "Légende", "Axe X", "Zone de traçage", "Contour", "Style"]
        },
        "gauge": {
            "landing": "BIcraft Gauge / KPI+|No data yet. This visual is drawn from fields in Value.",
            "missing": "Ajoutez des champs dans Valeur pour dessiner ce visuel.",
            "role": "listbox",
            "label": "Day: 2024-01-01, Sales: 50",
            "tip": ["show", 2], "selected": ["2024-01-01"], "menu": "2024-01-01",
            "sliders": ["Arrondi"],
            "contrast": "#FFFF00", "cards": ["gauge", "idBars", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idIcons", "idTitleZone", "idChartZone", "idNoticeZone", "range", "colors", "scaleLabels", "targetLabel", "labels", "style"],
            "fr_cards": ["Jauge", "Barres", "Remplissage", "Contour et ombre", "Titre", "Toutes les valeurs", "Tous les noms", "Fond et lignes", "Icônes", "Zone du titre", "Zone du graphique", "Zone de l'avis", "Échelle", "Couleurs", "Étiquettes de l'échelle", "Étiquette de la cible", "Étiquettes de données", "Style"]
        },
        // the Tooltips well (G151): its field after the point's own lines
        "waterfall_tooltips": {"label": "Month: Feb, Profit: -4, Running total: 6, Change: -40.0%, Units: 42"},
        "gauge_tooltips": {"label": "Day: 2024-01-01, Sales: 50, Units: 41"},
        "waterfall_measures": {"selected": ["measure:T.Cost"]},
        "waterfall_breakdown": {"selected": ["Feb|measure:T.Cost"], "menu": "Feb|measure:T.Cost"},
        "gauge_iso_dates": {"tip_values": ["2024-01-01", "50"]},
        "waterfall_unformatted_fr": {"tip_values": ["Feb", "-275,50", "1\u{a0}214,50", "-18,5\u{a0}%"]},
        "gauge_unformatted_fr": {"tip_values": ["2024-01-01", "1\u{a0}490,25"]}
    });
    let mut errors = Vec::new();
    for k in [
        "waterfall",
        "gauge",
        "waterfall_tooltips",
        "gauge_tooltips",
        "waterfall_measures",
        "waterfall_breakdown",
        "gauge_iso_dates",
        "waterfall_unformatted_fr",
        "gauge_unformatted_fr",
    ] {
        for (key, v) in want[k].as_object().unwrap() {
            if &got[k][key] != v {
                errors.push(format!("{k}.{key}: got {}, want {v}", got[k][key]));
            }
        }
        assert!(got[k]["targets"].as_u64().unwrap() >= 2, "{k}: {}", got[k]);
    }
    assert!(errors.is_empty(), "{}\nall: {got}", errors.join("\n"));
}

/// The Rust drawing of `kind` with `input` as text, for looking up a colour in it.
fn drawing(kind: &str, input: &Value, w: f64, h: f64) -> String {
    chart_pack::layout(kind, input, w, h).json().to_string()
}

/// Each colour the format pane sets (G151) reaches the Rust drawing: absent before, drawn after;
/// the widths, styles, the gridline switch and the bar width change the drawing too.
#[test]
fn each_format_ink_changes_the_drawing() {
    const INK: &str = "#AB0001";
    let with = |base: &Value, opts: Value| {
        let mut i = base.clone();
        i["options"] = opts;
        i
    };
    let wf = json!({"rows": with_target(260.0)});
    let arc = json!({"rows": one(json!(72), json!(80), json!(0), json!(100), [json!(40), json!(70), json!(90)]),
                     "options": {"needle": true, "thresholdTicks": true}});
    let bullet = json!({"rows": one(json!(90), json!(80), json!(0), json!(100), [json!(40), Value::Null, Value::Null]),
                        "options": {"gaugeStyle": "bullet"}});
    let kpi = json!({"rows": trend(), "options": {"gaugeStyle": "kpi", "trendAxis": true}});
    let cases: Vec<(&str, &Value, Value)> = vec![
        ("waterfall", &wf, json!({"subtotalFill": INK})),
        ("waterfall", &wf, json!({"connectorColor": INK})),
        ("waterfall", &wf, json!({"varianceColor": INK})),
        ("waterfall", &wf, json!({"gridColor": INK})),
        ("waterfall", &wf, json!({"axisColor": INK})),
        ("waterfall", &wf, json!({"plotColor": INK})),
        (
            "waterfall",
            &wf,
            json!({"outlineShow": true, "outlineColor": INK}),
        ),
        (
            "waterfall",
            &wf,
            json!({"orientation": "horizontal", "connectorColor": INK}),
        ),
        (
            "waterfall",
            &wf,
            json!({"orientation": "horizontal", "gridColor": INK}),
        ),
        (
            "gauge",
            &arc,
            json!({"needle": true, "thresholdTicks": true, "needleColor": INK}),
        ),
        (
            "gauge",
            &arc,
            json!({"needle": true, "thresholdTicks": true, "tickColor": INK}),
        ),
        (
            "gauge",
            &arc,
            json!({"needle": true, "thresholdTicks": true, "scaleColor": INK}),
        ),
        (
            "gauge",
            &arc,
            json!({"needle": true, "thresholdTicks": true, "badColor": INK}),
        ),
        (
            "gauge",
            &bullet,
            json!({"gaugeStyle": "bullet", "goodColor": INK}),
        ),
        (
            "gauge",
            &kpi,
            json!({"gaugeStyle": "kpi", "trendAxis": true, "trendColor": INK}),
        ),
        (
            "gauge",
            &kpi,
            json!({"gaugeStyle": "kpi", "trendAxis": true, "axisColor": INK}),
        ),
    ];
    for (kind, base, opts) in cases {
        let (w, h) = if kind == "waterfall" {
            (640.0, 320.0)
        } else {
            (360.0, 240.0)
        };
        assert!(!drawing(kind, base, w, h).contains(INK), "{kind} {opts}");
        assert!(
            drawing(kind, &with(base, opts.clone()), w, h).contains(INK),
            "{kind} {opts} draws no {INK}"
        );
    }
    let changed: Vec<(&str, &Value, Value)> = vec![
        ("waterfall", &wf, json!({"targetWidth": 6})),
        ("waterfall", &wf, json!({"targetStyle": "dashed"})),
        ("waterfall", &wf, json!({"gridWidth": 3})),
        ("waterfall", &wf, json!({"gridStyle": "dotted"})),
        ("waterfall", &wf, json!({"gridShow": false})),
        ("waterfall", &wf, json!({"barWidth": 30})),
        (
            "waterfall",
            &wf,
            json!({"plotColor": "#FFFFFF", "plotTransparency": 50}),
        ),
        (
            "gauge",
            &arc,
            json!({"needle": true, "thresholdTicks": true, "targetWidth": 6}),
        ),
        (
            "gauge",
            &bullet,
            json!({"gaugeStyle": "bullet", "targetWidth": 6}),
        ),
    ];
    for (kind, base, opts) in changed {
        let (w, h) = if kind == "waterfall" {
            (640.0, 320.0)
        } else {
            (360.0, 240.0)
        };
        assert_ne!(
            drawing(kind, base, w, h),
            drawing(kind, &with(base, opts.clone()), w, h),
            "{kind} {opts}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// In a report
// ---------------------------------------------------------------------------------------------

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Plus"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "F", "m": "let Source = #table(type table [Month = text, Qtr = text, Day = date, Amount = Int64.Type, Cost = Int64.Type], {{\"Jan\", \"Q1\", #date(2024, 1, 31), 120, 40}, {\"Feb\", \"Q1\", #date(2024, 2, 29), -45, 30}, {\"Apr\", \"Q2\", #date(2024, 4, 30), 65, 20}}) in Source"}),
    );
    for (name, e) in [
        ("Profit", "SUM(F[Amount])"),
        ("Costs", "-SUM(F[Cost])"),
        ("Goal", "150"),
    ] {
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

fn snap_visual(s: &Session, name: &str) -> Value {
    s.snapshot()["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap()
}

fn drawn(s: &mut Session, names: &[&str]) {
    let p = page(s);
    let r = run(s, "report.render", json!({"page": p, "system_fonts": false}));
    for name in names {
        let v = r["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap();
        assert_eq!(v["status"], "drawn", "{v}");
    }
}

/// The inks, lines and spacing of the format pane (G151), set with `visual.format` under their
/// objects and properties, reach the layouts' options in the snapshot and are drawn.
#[test]
fn format_inks_reach_the_layout_options() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let p = page(&s);
    let mut add = |kind: &str, y: i64, fields: Value| {
        run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": kind, "x": 10, "y": y, "width": 600, "height": 240, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let wf = add(
        "bicraftWaterfallPlus",
        0,
        json!([{"role": "category", "field": "F[Month]"}, {"role": "values", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]),
    );
    let gauge = add(
        "bicraftGaugeKpi",
        250,
        json!([{"role": "value", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]),
    );
    let c = |hex: &str| json!({"color": hex});
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [
            {"object": "colors", "property": "subtotal", "value": c("#010203")},
            {"object": "waterfall", "property": "connectorColor", "value": c("#040506")},
            {"object": "waterfall", "property": "barWidth", "value": 40},
            {"object": "target", "property": "width", "value": 4},
            {"object": "target", "property": "style", "value": "dashed"},
            {"object": "target", "property": "varianceColor", "value": c("#070809")},
            {"object": "valueAxis", "property": "gridlineShow", "value": false},
            {"object": "valueAxis", "property": "gridlineColor", "value": c("#0A0B0C")},
            {"object": "valueAxis", "property": "gridlineThickness", "value": 2},
            {"object": "valueAxis", "property": "gridlineStyle", "value": "dotted"},
            {"object": "valueAxis", "property": "axisColor", "value": c("#0D0E0F")},
            {"object": "plotArea", "property": "color", "value": c("#101112")},
            {"object": "plotArea", "property": "transparency", "value": 30},
            {"object": "outline", "property": "show", "value": true},
            {"object": "outline", "property": "color", "value": c("#131415")},
            {"object": "outline", "property": "width", "value": 2}
        ]}),
    );
    assert_eq!(
        snap_visual(&s, &wf)["chart_pack"]["options"],
        json!({"subtotalFill": "#010203", "connectorColor": "#040506", "barWidth": 40.0,
               "targetWidth": 4.0, "targetStyle": "dashed", "varianceColor": "#070809",
               "gridShow": false, "gridColor": "#0A0B0C", "gridWidth": 2.0, "gridStyle": "dotted",
               "axisColor": "#0D0E0F", "plotColor": "#101112", "plotTransparency": 30.0,
               "outlineShow": true, "outlineColor": "#131415", "outlineWidth": 2.0})
    );
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": gauge, "objects": [
            {"object": "colors", "property": "targetWidth", "value": 5},
            {"object": "colors", "property": "needle", "value": c("#161718")},
            {"object": "colors", "property": "ticks", "value": c("#191A1B")},
            {"object": "colors", "property": "scale", "value": c("#1C1D1E")},
            {"object": "colors", "property": "good", "value": c("#1F2021")},
            {"object": "colors", "property": "bad", "value": c("#222324")},
            {"object": "colors", "property": "trend", "value": c("#252627")},
            {"object": "colors", "property": "axisColor", "value": c("#28292A")}
        ]}),
    );
    assert_eq!(
        snap_visual(&s, &gauge)["chart_pack"]["options"],
        json!({"targetWidth": 5.0, "needleColor": "#161718", "tickColor": "#191A1B",
               "scaleColor": "#1C1D1E", "goodColor": "#1F2021", "badColor": "#222324",
               "trendColor": "#252627", "axisColor": "#28292A"})
    );
    drawn(&mut s, &[&wf, &gauge]);
}

fn drawn_texts(s: &mut Session) -> Vec<String> {
    let p = page(s);
    let r = run(
        s,
        "report.render",
        json!({"page": p, "system_fonts": false, "text_dump": true}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .map(|t| {
            t.iter()
                .filter_map(|x| x["t"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The Waterfall+'s axis titles (G151) stay hidden until their Title switch is on, then name the
/// category field and the measures (the renderer passes the category's name to the layout).
#[test]
fn waterfall_axis_titles_name_the_fields() {
    let mut s = session();
    let p = page(&s);
    let wf = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "bicraftWaterfallPlus", "x": 10, "y": 0, "width": 600, "height": 300,
               "fields": [{"role": "category", "field": "F[Month]"}, {"role": "values", "field": "[Profit]"},
                          {"role": "values", "field": "[Costs]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [{"object": "waterfall", "property": "breakdown", "value": true}]}),
    );
    let before = drawn_texts(&mut s);
    assert!(
        !before.iter().any(|t| t == "Month" || t == "Profit, Costs"),
        "{before:?}"
    );
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [
            {"object": "categoryAxis", "property": "showAxisTitle", "value": true},
            {"object": "valueAxis", "property": "showAxisTitle", "value": true}
        ]}),
    );
    let after = drawn_texts(&mut s);
    for t in ["Month", "Profit, Costs"] {
        assert!(after.iter().any(|x| x == t), "{t}: {after:?}");
    }
}

/// The Gauge / KPI+'s scale and target text cards (G151), set with `visual.format`, reach the
/// layout's options; a size out of range does not.
#[test]
fn gauge_text_cards_reach_the_layout_options() {
    let mut s = session();
    let p = page(&s);
    let gauge = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "bicraftGaugeKpi", "x": 10, "y": 0, "width": 400, "height": 240,
               "fields": [{"role": "value", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": gauge, "objects": [
            {"object": "scaleLabels", "property": "fontFamily", "value": "Georgia"},
            {"object": "scaleLabels", "property": "fontSize", "value": 12},
            {"object": "scaleLabels", "property": "color", "value": {"color": "#112233"}},
            {"object": "targetLabel", "property": "fontFamily", "value": "Courier New"},
            {"object": "targetLabel", "property": "fontSize", "value": 99},
            {"object": "targetLabel", "property": "color", "value": {"color": "#445566"}}
        ]}),
    );
    assert_eq!(
        snap_visual(&s, &gauge)["chart_pack"]["options"],
        json!({"scaleLabelFamily": "Georgia", "scaleLabelSize": 12.0, "scaleLabelColor": "#112233",
               "targetLabelFamily": "Courier New", "targetLabelColor": "#445566"})
    );
    drawn(&mut s, &[&gauge]);
}

#[test]
fn both_visuals_are_added_by_name_drawn_formatted_and_kept() {
    let mut s = session();
    let p = page(&s);
    let add = |s: &mut Session, name: &str, y: i64, fields: Value| {
        let out = run(
            s,
            "visual.add",
            json!({"page": p, "visual_type": name, "x": 10, "y": y, "width": 600, "height": 240, "fields": fields}),
        );
        assert_eq!(out["installed"], y != 250, "{out}");
        out["visual"].as_str().unwrap().to_string()
    };
    let wf = add(
        &mut s,
        "bicraftWaterfallPlus",
        0,
        json!([{"role": "category", "field": "F[Month]"}, {"role": "group", "field": "F[Qtr]"},
               {"role": "values", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]),
    );
    // several measures in the value role
    let bridge = add(
        &mut s,
        "bicraftWaterfallPlus",
        250,
        json!([{"role": "values", "field": "[Profit]"}, {"role": "values", "field": "[Costs]"}]),
    );
    let gauge = add(
        &mut s,
        "bicraftGaugeKpi",
        500,
        json!([{"role": "trend", "field": "F[Day]"}, {"role": "value", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]),
    );
    for (v, kind) in [(&wf, "waterfall"), (&bridge, "waterfall"), (&gauge, "gauge")] {
        let sv = snap_visual(&s, v);
        assert_eq!(sv["chart_pack"]["kind"], kind, "{sv}");
        assert_eq!(sv["data"]["status"], "ok", "{}", sv["data"]);
    }
    // the renderer draws one step per measure of the value role, named by its measure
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
    let mut tips: Vec<Vec<(String, String)>> = Vec::new();
    for h in hits.into_iter().filter(|h| h.visual == bridge) {
        if !h.tip.is_empty() && !tips.contains(&h.tip) {
            tips.push(h.tip);
        }
    }
    let step = |name: &str| {
        tips.iter()
            .find(|t| t.first().is_some_and(|x| x.1 == name))
            .cloned()
    };
    assert_eq!(
        step("Profit").map(|t| t.get(1).cloned()),
        Some(Some(("Profit".to_string(), "+140".to_string()))),
        "{tips:?}"
    );
    assert_eq!(
        step("Costs").map(|t| t.get(2).cloned()),
        Some(Some(("Running total".to_string(), "50".to_string()))),
        "{tips:?}"
    );
    drawn(&mut s, &[&wf, &bridge, &gauge]);
    // the format pane's properties reach the layouts
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [
            {"object": "waterfall", "property": "orientation", "value": "horizontal"},
            {"object": "waterfall", "property": "subtotalEvery", "value": 2},
            {"object": "colors", "property": "colorBy", "value": "rule"},
            {"object": "colors", "property": "ruleAbove", "value": {"color": "#112233"}},
            {"object": "labels", "property": "mode", "value": "both"}
        ]}),
    );
    // (with what the base theme of a new report sets for every visual)
    let wf_want = json!({"orientation": "horizontal", "subtotalEvery": 2.0, "colorBy": "rule", "ruleAbove": "#112233", "labelMode": "both",
        "gridColor": "#F0F0F0", "gridStyle": "solid", "legendPosition": "Bottom", "legendTitleShow": false, "plotTransparency": 0.0});
    assert_eq!(snap_visual(&s, &wf)["chart_pack"]["options"], wf_want);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": gauge, "objects": [
            {"object": "gauge", "property": "style", "value": "kpi"},
            {"object": "range", "property": "threshold1", "value": 50},
            {"object": "colors", "property": "band2", "value": {"color": "#C6EFCE"}},
            {"object": "gauge", "property": "compareTo", "value": "nowhere"}
        ]}),
    );
    let gauge_want = json!({"gaugeStyle": "kpi", "threshold1": 50.0, "band2": "#C6EFCE"});
    assert_eq!(snap_visual(&s, &gauge)["chart_pack"]["options"], gauge_want);
    drawn(&mut s, &[&wf, &bridge, &gauge]);
    let dir = TempDir::new("waterfall-gauge-rt");
    let pdf = dir.join("r.pdf");
    let r = run(
        &mut s,
        "report.export_pdf",
        json!({"out": pdf, "system_fonts": false}),
    );
    for v in r["pages"][0]["visuals"].as_array().unwrap() {
        assert_eq!(v["status"], "drawn", "pdf {v}");
    }
    for file in ["plus.pbip", "plus.pbix"] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut t = Session::new();
        run(&mut t, "file.open", json!({"path": path}));
        assert_eq!(snap_visual(&t, &wf)["chart_pack"]["options"], wf_want, "{file}");
        assert_eq!(
            snap_visual(&t, &gauge)["chart_pack"]["options"],
            gauge_want,
            "{file}"
        );
        for kind in ["waterfall", "gauge"] {
            assert!(!install(&mut t, kind).unwrap(), "{file}: {kind} was kept");
        }
        drawn(&mut t, &[&wf, &bridge, &gauge]);
    }
    // both are in the pack and registered with their versions
    for (kind, version) in [("waterfall", "2.7.0.0"), ("gauge", "2.7.0.0")] {
        let d = find(kind).unwrap();
        assert_eq!(d.version, version);
        assert!(VISUALS.iter().any(|x| x.guid == d.guid));
    }
}

/// Small multiples in a report (G118, 1.0.7.0): a field in the `multiples` role draws a gauge
/// per value, each value mark's tooltip naming its multiple first, and selecting its own row.
#[test]
fn a_multiples_field_draws_a_gauge_per_value() {
    let mut s = session();
    let p = page(&s);
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "bicraftGaugeKpi", "x": 10, "y": 10, "width": 600, "height": 300,
               "fields": [{"role": "multiples", "field": "F[Qtr]"}, {"role": "trend", "field": "F[Day]"},
                          {"role": "value", "field": "[Profit]"}, {"role": "target", "field": "[Goal]"}]}),
    );
    let gauge = out["visual"].as_str().unwrap().to_string();
    assert_eq!(snap_visual(&s, &gauge)["data"]["status"], "ok");
    drawn(&mut s, &[&gauge]);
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
    let mut firsts: Vec<(String, String)> = hits
        .iter()
        .filter(|h| h.visual == gauge && h.tip.iter().any(|t| t.0 == "Profit"))
        .filter_map(|h| h.tip.first().cloned())
        .collect();
    firsts.sort();
    firsts.dedup();
    assert_eq!(
        firsts,
        [
            ("Qtr".to_string(), "Q1".to_string()),
            ("Qtr".to_string(), "Q2".to_string())
        ],
        "{hits:?}"
    );
}

/// Measures without a format string in a French report: the renderer's tooltips group and mark
/// the numbers as the labels on the canvas do (`1 401,50`; Desktop 2.160.1151.0 showed the
/// runtime's `Cumul 1490` on 2026-12-02), as the packages do under Node (G117, G118).
#[test]
fn french_tooltips_group_measures_without_a_format() {
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "Big", "expression": "SUM(F[Amount]) * 10 + 0.5"}),
    );
    run(&mut s, "view.set_language", json!({"ui_language": "fr-FR"}));
    let p = page(&s);
    let mut add = |kind: &str, y: i64, fields: Value| {
        let out = run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": kind, "x": 10, "y": y, "width": 600, "height": 240, "fields": fields}),
        );
        out["visual"].as_str().unwrap().to_string()
    };
    let wf = add(
        "bicraftWaterfallPlus",
        0,
        json!([{"role": "category", "field": "F[Month]"}, {"role": "values", "field": "[Big]"}]),
    );
    let gauge = add(
        "bicraftGaugeKpi",
        250,
        json!([{"role": "value", "field": "[Big]"}]),
    );
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        culture: Some("fr-FR".into()),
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
    let tips = |v: &str| -> Vec<Vec<(String, String)>> {
        hits.iter()
            .filter(|h| h.visual == v && !h.tip.is_empty())
            .map(|h| h.tip.clone())
            .collect()
    };
    let wf_tips = tips(&wf);
    let jan = wf_tips
        .iter()
        .find(|t| t.first().is_some_and(|x| x.1 == "Jan"))
        .cloned();
    // the steps run Apr, Feb, Jan: 650.5, -449.5, 1200.5
    let want: Vec<(String, String)> = [
        ("Month", "Jan"),
        ("Big", "+1\u{a0}200,50"),
        ("Cumul", "1\u{a0}401,50"),
        ("Variation", "+597,3\u{a0}%"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(jan, Some(want), "{wf_tips:?}");
    let g_tips = tips(&gauge);
    assert!(
        g_tips
            .iter()
            .any(|t| t.contains(&("Big".to_string(), "1\u{a0}400,50".to_string()))),
        "{g_tips:?}"
    );
}

/// A colour of a mark that is no row of the data, bound to a measure (G151): the Waterfall+'s
/// total and the value of a gauge without rows take the measure's colour over the whole visual,
/// evaluated under its filters; a gauge with rows takes one for each.
#[test]
fn a_total_and_a_gauges_value_take_a_measures_colour() {
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "Colour", "expression": "IF(HASONEVALUE(F[Month]), \"#2B6A94\", \"#B4540A\")"}),
    );
    let p = page(&s);
    let colour = json!({"solid": {"color": {"expr": {"Measure": {
        "Expression": {"SourceRef": {"Entity": "F"}}, "Property": "Colour"}}}}});
    let mut add = |kind: &str, fields: Value, property: &str, selector: Value| {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": kind, "x": 10, "y": 0, "width": 600, "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let mut edit = json!({"object": "colors", "property": property, "value": colour});
        if !selector.is_null() {
            edit["selector"] = selector;
        }
        run(
            &mut s,
            "visual.format",
            json!({"page": p, "visual": v, "objects": [edit]}),
        );
        snap_visual(&s, &v)
    };
    let fx = |sv: &Value, property: &str| -> Value {
        let cards = sv["chart_pack"]["cards"].as_array().unwrap();
        let colors = cards.iter().find(|c| c["object"] == "colors").unwrap();
        let props = colors["props"].as_array().unwrap();
        props.iter().find(|p| p["name"] == property).unwrap()["fx"].clone()
    };
    let steps = json!([{"role": "category", "field": "F[Month]"}, {"role": "values", "field": "[Profit]"}]);
    let sv = add("bicraftWaterfallPlus", steps, "total", Value::Null);
    assert_eq!(
        sv["chart_pack"]["options"]["totalFill"], "#B4540A",
        "{}",
        sv["chart_pack"]["options"]
    );
    assert_eq!(sv["chart_pack"]["rules"], json!({"colors.total": "[Colour]"}));
    assert_eq!(
        (fx(&sv, "total"), fx(&sv, "increase")),
        (json!("whole"), json!(true))
    );
    let one = json!([{"role": "value", "field": "[Profit]"}]);
    let sv = add("bicraftGaugeKpi", one, "value", Value::Null);
    assert_eq!(
        sv["chart_pack"]["options"]["valueFill"], "#B4540A",
        "{}",
        sv["chart_pack"]["options"]
    );
    assert_eq!(fx(&sv, "value"), "whole");
    // by month: each gauge its own colour
    let many = json!([{"role": "multiples", "field": "F[Month]"}, {"role": "value", "field": "[Profit]"}]);
    let wildcard = json!({"data": [{"dataViewWildcard": {"matchingOption": 0}}]});
    let sv = add("bicraftGaugeKpi", many, "value", wildcard);
    let rows = sv["data"]["row_colors"]["colors.value"].as_array().unwrap();
    assert!(rows.len() > 1 && rows.iter().all(|c| c == "#2B6A94"), "{rows:?}");
    assert!(sv["chart_pack"]["options"]["valueFill"].is_null());
    assert_eq!(fx(&sv, "value"), true);
}

/// Colours bound to a measure (the format pane's fx, G151): the Waterfall+'s rise and fall and
/// the Gauge / KPI+'s good colour, written as PBIR's measure expression on a data view wildcard,
/// shown as rules in the snapshot, evaluated row by row and drawn; unbinding removes them.
#[test]
fn pack_colours_bound_to_a_measure_are_evaluated_row_by_row() {
    let mut s = session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "Colour", "expression": "IF(SUM(F[Amount]) > 100, \"#B4540A\", \"#2B6A94\")"}),
    );
    let p = page(&s);
    let wf = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "bicraftWaterfallPlus", "x": 10, "y": 0, "width": 600, "height": 300,
               "fields": [{"role": "category", "field": "F[Month]"}, {"role": "values", "field": "[Profit]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let bind = |object: &str, property: &str, measure: Value| {
        json!({"object": object, "property": property, "value": measure,
               "selector": {"data": [{"dataViewWildcard": {"matchingOption": 0}}]}})
    };
    let colour = json!({"solid": {"color": {"expr": {"Measure": {
        "Expression": {"SourceRef": {"Entity": "F"}}, "Property": "Colour"}}}}});
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [
            bind("colors", "increase", colour.clone()),
            bind("colors", "decrease", colour.clone())
        ]}),
    );
    let sv = snap_visual(&s, &wf);
    assert_eq!(
        sv["chart_pack"]["rules"],
        json!({"colors.increase": "[Colour]", "colors.decrease": "[Colour]"})
    );
    // Jan sums 120, Feb and Apr less than 100: one row of each colour at least
    let rows = sv["data"]["row_colors"]["colors.increase"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", sv["data"]))
        .clone();
    assert_eq!(rows.len(), 3, "{rows:?}");
    for c in ["#B4540A", "#2B6A94"] {
        assert!(rows.iter().any(|r| r == c), "{c}: {rows:?}");
    }
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        raw: true,
        ..bicraft_render::RenderOptions::default()
    };
    let count = |s: &Session, (r, g, b): (i32, i32, i32)| {
        let img = bicraft_render::render_page(
            &s.snapshot(),
            0,
            &std::collections::HashMap::<String, Vec<u8>>::new(),
            &fonts,
            &o,
        )
        .unwrap();
        img.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| {
                px[3] == 255
                    && (i32::from(px[0]) - r).abs() <= 2
                    && (i32::from(px[1]) - g).abs() <= 2
                    && (i32::from(px[2]) - b).abs() <= 2
            })
            .count()
    };
    for c in [(0xB4, 0x54, 0x0A), (0x2B, 0x6A, 0x94)] {
        assert!(count(&s, c) > 20, "{c:?}");
    }
    // unbinding removes the rules and the row colours
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": wf, "objects": [
            bind("colors", "increase", Value::Null),
            bind("colors", "decrease", Value::Null)
        ]}),
    );
    let sv = snap_visual(&s, &wf);
    assert!(sv["chart_pack"]["rules"].is_null(), "{}", sv["chart_pack"]);
    assert!(sv["data"]["row_colors"].is_null(), "{}", sv["data"]);
    assert_eq!(count(&s, (0xB4, 0x54, 0x0A)), 0);
    // the gauge takes one where it has rows: small multiples by quarter
    let gauge = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "bicraftGaugeKpi", "x": 10, "y": 320, "width": 600, "height": 300,
               "fields": [{"role": "multiples", "field": "F[Qtr]"}, {"role": "value", "field": "[Profit]"},
                          {"role": "target", "field": "[Goal]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": gauge, "objects": [bind("colors", "bad", colour)]}),
    );
    let sv = snap_visual(&s, &gauge);
    assert_eq!(sv["chart_pack"]["rules"], json!({"colors.bad": "[Colour]"}));
    assert!(
        sv["data"]["row_colors"]["colors.bad"].is_array(),
        "{}",
        sv["data"]
    );
    drawn(&mut s, &[&gauge]);
}

// ---------------------------------------------------------------------------------------------
// The income statement, the waterfall that lies down, the usual range
// ---------------------------------------------------------------------------------------------

fn texts(out: &Value) -> Vec<String> {
    let prims = out["prims"].as_array().unwrap().iter();
    prims
        .filter(|p| p["t"] == "text")
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect()
}

fn laid(kind: &str, input: &Value, w: f64, h: f64) -> Value {
    chart_pack::layout(kind, input, w, h).json()
}

/// Left to itself, a waterfall lies down when a name would be cut under its bar; it stands when all
/// are whole, when it is too low for a row each, and whenever the report says so.
#[test]
fn a_waterfall_lies_down_rather_than_lose_a_name() {
    let whole = |input: &Value, w: f64, h: f64| {
        let t = texts(&laid("waterfall", input, w, h));
        let rows = input["rows"].as_array().unwrap();
        let named = |r: &&Value| {
            let name = r[0].as_str().unwrap();
            t.iter().any(|t| t == name) || name.split(' ').all(|part| t.iter().any(|t| t.contains(part)))
        };
        rows.iter().filter(named).count() == rows.len()
    };
    // lying bars are all as high as one another, upright ones as their values
    let lies = |input: &Value, w: f64, h: f64| {
        let out = laid("waterfall", input, w, h);
        let high = |i: usize| {
            let at = out["hits"][i]["prim"].as_u64().unwrap() as usize;
            out["prims"][at]["h"].as_f64()
        };
        high(0) == high(1)
    };
    let long = json!({"rows": accounts()});
    assert!(lies(&long, 480.0, 320.0) && whole(&long, 480.0, 320.0));
    assert!(!lies(&long, 480.0, 110.0), "no room for a row each");
    assert!(!lies(&json!({"rows": steps()}), 640.0, 320.0), "every name fits");
    let upright = json!({"rows": accounts(), "options": {"orientation": "vertical"}});
    assert!(!lies(&upright, 480.0, 320.0) && !whole(&upright, 480.0, 320.0));
}

/// The value and its percentage are both read, upright on two lines, and in a statement each in its
/// own place; a statement's totals leave the colours to what goes up and down.
#[test]
fn a_waterfall_shows_both_figures_of_a_step() {
    for (orientation, w) in [("vertical", 420.0), ("horizontal", 480.0), ("statement", 480.0)] {
        let input = json!({"rows": accounts(), "options": {"orientation": orientation, "labelMode": "both"}});
        let t = texts(&laid("waterfall", &input, w, 320.0)).join(" ");
        for part in ["-185", "-44.0%", "-96", "+18", "-29"] {
            assert!(t.contains(part), "{orientation}: {part} in {t}");
        }
    }
    let input = json!({"rows": accounts(), "options": {"orientation": "statement"}, "theme": {"colors": ["#7030A0"]}});
    let out = laid("waterfall", &input, 480.0, 320.0);
    let fill = |kind: &str| -> String {
        let hits = out["hits"].as_array().unwrap();
        let h = hits.iter().find(|h| h["kind"] == kind).unwrap();
        out["prims"][h["prim"].as_u64().unwrap() as usize]["fill"].to_string()
    };
    assert_eq!(fill("sub"), fill("total"));
    assert_ne!(fill("total"), json!("#7030A0").to_string());
}

/// The usual range: found from the values before the latest, or as given; the sentence says on which
/// side the value is and since when; a point out of it is a ring, whatever the colours.
#[test]
fn a_trend_is_read_against_its_usual_range() {
    let of = |options: Value| {
        let input =
            json!({"rows": service(&SERVICE, Value::Null), "formats": ["mmm", "0%"], "options": options});
        laid("gauge", &input, 480.0, 300.0)
    };
    let zone = |out: &Value| -> Value {
        let hits = out["hits"].as_array().unwrap();
        hits.iter().find(|h| h["part"] == "zone").cloned().unwrap()
    };
    let rings = |out: &Value| {
        let l = out["prims"].as_array().unwrap().iter();
        l.filter(|p| p["t"] == "circle" && p["sw"] == 2.0).count()
    };
    let found = of(json!({"gaugeStyle": "zone"}));
    let (lo, hi) = (
        zone(&found)["lo"].as_f64().unwrap(),
        zone(&found)["hi"].as_f64().unwrap(),
    );
    let earlier = &SERVICE[..11];
    let mean = earlier.iter().sum::<f64>() / 11.0;
    let spread = (earlier.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / 11.0).sqrt();
    assert!((lo - (mean - 2.0 * spread)).abs() < 1e-9 && (hi - (mean + 2.0 * spread)).abs() < 1e-9);
    assert_eq!(zone(&found)["found"], true);
    assert!(
        texts(&found)
            .iter()
            .any(|t| t == "Below the usual range since Dec"),
        "{:?}",
        texts(&found)
    );
    assert_eq!(rings(&found), 1);
    // given: two points under it, the sentence dates the first of them
    let given = of(json!({"gaugeStyle": "zone", "zoneLow": 0.905, "zoneHigh": 0.96}));
    assert!(
        texts(&given)
            .iter()
            .any(|t| t == "Below the usual range since Nov"),
        "{:?}",
        texts(&given)
    );
    assert_eq!((rings(&given), zone(&given)["found"].clone()), (2, json!(false)));
    let within = of(json!({"gaugeStyle": "zone", "zoneLow": 0.5}));
    assert!(texts(&within).iter().any(|t| t == "In the usual range"));
    assert_eq!(rings(&within), 0);
}

/// What the usual range lacks is said in words.
#[test]
fn a_usual_range_says_what_it_lacks() {
    let said = |rows: Value| {
        let input = json!({"rows": rows, "options": {"gaugeStyle": "zone"}});
        texts(&laid("gauge", &input, 480.0, 240.0)).join("|")
    };
    let few = said(service(&[1.0, 2.0, 3.0], Value::Null));
    assert!(few.contains("Too few earlier values"), "{few}");
    let none = said(json!([[null, 72, null, null, null, null, null, null, null]]));
    assert!(
        none.contains("needs a field in Trend") && none.contains("72"),
        "{none}"
    );
}

/// The difference of two percentages is in points, once; the arc writes its target.
#[test]
fn a_difference_of_percentages_is_in_points() {
    let input =
        json!({"rows": [[null, 0.87, 0.95, 0.7, 1, null, null, null, null]], "formats": ["", "0%", "0%"]});
    let t = texts(&laid("gauge", &input, 480.0, 300.0));
    assert!(
        t.iter().any(|t| t == "-8 pts vs target") && t.iter().any(|t| t == "Target: 95%"),
        "{t:?}"
    );
}

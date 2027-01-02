//! The BIcraft Spec visual (docs/formats/spec-visual.md): `visual.set_spec` embeds the visual
//! and stores a checked spec that `report.render` draws; `visual.spec_template` and
//! `visual.scaffold {template: "spec"}`; and the golden comparison of the two layouts: the
//! renderer's Rust (`bicraft_render::spec`) against `spec_golden.json`, and the visual's
//! TypeScript (compiled by BIcraft's own bundler) against the Rust, run with Node when Node is on
//! the PATH (a development check; it prints a note and passes when Node is missing).
//! `BICRAFT_BLESS=1` rewrites the golden file from the Rust layout.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_engine::spec_visual::{SPEC_GUID, layout_script};
use bicraft_render::spec;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Runs a command that must fail and checks it left the report alone.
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

/// The combo template, its marks named by hand.
fn combo() -> Value {
    let mut s = spec::template("combo").unwrap();
    for (i, name) in ["First measure", "Second measure"].iter().enumerate() {
        s["marks"][i]["name"] = json!(name);
    }
    s
}

/// The cases: a spec, data and a size. Specs that must be refused carry no size.
pub(crate) fn cases() -> Vec<(&'static str, Value, Value, f64, f64)> {
    // every line, plot area and border option in an ink of its own, `more` over them
    let framed = |mut spec: Value, more: Value| {
        let all = json!({"grid": {"color": "#1A1B1C", "width": 2, "style": "dashed"}, "axisColor": "#0A0B0C",
            "plotArea": {"color": "#2A2B2C", "transparency": 40}, "outline": {"show": true, "color": "#3A3B3C", "width": 1.5}});
        for o in [&all, &more] {
            for (k, v) in o.as_object().unwrap() {
                spec[k.as_str()] = v.clone();
            }
        }
        spec
    };
    let sides = json!({"categories": ["a", "b", "c"], "values": [[10, 250, 30], [20, 100, 60]]});
    let abc = json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442], [30, null, 10]]});
    let months = json!({"categories": [{"date": "2024-01-01"}, {"date": "2024-02-01"}, {"date": "2024-03-01"}, {"date": "2024-04-01"}],
        "values": [[5.5, 7.25, -2, 12], [1, 2, 3, 4]]});
    let pts = json!({"categories": ["p", "q", "r", "s", "t"], "values": [[1.5, 3, 4.25, 8, 9.75], [10, 40, 20, 80, 55]]});
    let many: Vec<String> = (0..40).map(|i| format!("Category {i}")).collect();
    let many_vals: Vec<f64> = (0..40).map(|i| f64::from(i * 37 % 101) - 20.0).collect();
    let many = json!({"categories": many, "values": [many_vals]});
    // highlighted by another visual's selection (docs/formats/bicraft-visuals.md "Highlights"):
    // part of a, none of b, more than all of c (kept to the value), the second measure on b only
    let mut abc_hl = abc.clone();
    abc_hl["highlights"] = json!([[40, null, 500], [null, null, null]]);
    let mut negative_hl = json!({"categories": ["x", "y"], "values": [[-30, 50]]});
    negative_hl["highlights"] = json!([[-12, 50]]);
    vec![
        // a scale of zeros alone is its lightest colour and its smallest size (G534)
        (
            "zeros_scaled",
            json!({"marks": [{"type": "bar", "y": {"value": 1}, "color": {"field": "value", "range": ["#FDE7E9", "#8B0000"]}},
                {"type": "point", "y": {"value": 1}, "size": {"field": "value", "range": [2, 9]}}]}),
            json!({"categories": ["a", "b", "c"], "values": [[0, 0, 0]]}),
            300.0,
            200.0,
        ),
        // each value's own dynamic format, unless the mark sets decimals; kept with its row when sorted
        (
            "own_formats",
            json!({"x": {"sort": {"field": "value", "order": "descending"}}, "marks": [{"type": "bar", "y": "value"},
                {"type": "text", "label": "value", "y": "value"}, {"type": "text", "label": "value", "y": "value", "decimals": 1}]}),
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442]], "formats": [["0\" h\"", "$#,0.00", null]]}),
            400.0,
            240.0,
        ),
        (
            "hl_bar",
            spec::template("bar").unwrap(),
            abc_hl.clone(),
            320.0,
            200.0,
        ),
        ("hl_combo", combo(), abc_hl, 400.0, 240.0),
        (
            "hl_bar_negative",
            json!({"marks": [{"type": "bar", "y": "value", "label": "value"}], "style": {"preset": "minimal"}}),
            negative_hl,
            240.0,
            180.0,
        ),
        // BIcraft's look (docs/formats/visual-look.md)
        (
            "look_bar_bold",
            {
                let mut s = spec::template("bar").unwrap();
                s["style"] = json!({"preset": "bold"});
                s
            },
            abc.clone(),
            320.0,
            200.0,
        ),
        (
            "look_combo_flat",
            {
                let mut s = combo();
                s["style"] = json!({"rounded": false, "shadow": false, "palette": "bicraft"});
                s
            },
            abc.clone(),
            400.0,
            240.0,
        ),
        // the look's second pass: value chips on the combo's labels, no card
        (
            "look2_combo_pills",
            {
                let mut s = combo();
                s["style"] = json!({"pills": true, "card": false});
                s
            },
            abc.clone(),
            400.0,
            240.0,
        ),
        (
            "look_bad_preset",
            json!({"style": {"preset": "neon"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "look_bad_flag",
            json!({"style": {"shadow": "yes"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        ("bar", spec::template("bar").unwrap(), abc.clone(), 320.0, 200.0),
        // its legend names the measures it draws
        (
            "combo_measures",
            spec::template("combo").unwrap(),
            json!({"categories": ["A", "B", "C"], "values": [[3, 5, 2], [30, 10, 20]], "names": ["Sales", "Margin"]}),
            400.0,
            240.0,
        ),
        ("combo", combo(), abc.clone(), 400.0, 240.0),
        (
            "line_gap",
            json!({"marks": [{"type": "line", "y": "value.1", "name": "Second"}, {"type": "point", "y": "value.1"}]}),
            abc.clone(),
            300.0,
            180.0,
        ),
        (
            "area_time",
            json!({"x": {"scale": "time", "title": "Month"}, "y": {"title": "Amount", "zero": false},
            "marks": [{"type": "area", "y": "value"}, {"type": "line", "y": "value", "size": 1.5, "label": "value", "decimals": 1}]}),
            months.clone(),
            360.0,
            220.0,
        ),
        (
            "scatter",
            spec::template("scatter").unwrap(),
            pts.clone(),
            300.0,
            300.0,
        ),
        (
            "color_by_value",
            json!({"legend": false, "palette": ["#112233", "#445566"],
            "marks": [{"type": "bar", "color": {"field": "value", "range": ["#FFFFFF", "#000000"]}, "label": "category"},
                      {"type": "rule", "y": {"value": 150}, "color": "#FF0000", "size": 2},
                      {"type": "rule", "y": "value.1"}]}),
            abc.clone(),
            260.0,
            160.0,
        ),
        (
            "by_category",
            json!({"marks": [{"type": "point", "color": {"field": "category"}, "size": {"field": "value", "range": [2, 9]}},
            {"type": "text", "label": "value", "y": "value", "size": 9}]}),
            pts.clone(),
            280.0,
            200.0,
        ),
        // a text mark bound to a measure returning text (G146): its text in the plot's middle
        (
            "text_mark_text_values",
            json!({"marks": [{"type": "bar", "y": "value"}, {"type": "text", "label": "value.1", "y": "value.1"}]}),
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442], ["High", "Low", null]]}),
            300.0,
            180.0,
        ),
        (
            "rect_linear",
            json!({"x": {"scale": "linear", "zero": true}, "marks": [{"type": "rect", "x": {"value": 0}, "x2": "value", "y": "value.1", "y2": {"value": 5}, "opacity": 0.5},
            {"type": "rule", "x": {"value": 5}}]}),
            pts.clone(),
            300.0,
            200.0,
        ),
        (
            "crowded_negative",
            json!({"y": {"min": -40}, "marks": [{"type": "bar", "label": "value"}]}),
            many,
            500.0,
            220.0,
        ),
        (
            "no_axes_tiny",
            json!({"padding": 0, "x": {"axis": false}, "y": {"axis": false, "grid": false}, "marks": [{"type": "bar"}]}),
            abc.clone(),
            30.0,
            20.0,
        ),
        (
            "empty_data",
            spec::template("line").unwrap(),
            json!({}),
            200.0,
            120.0,
        ),
        (
            "too_small",
            spec::template("bar").unwrap(),
            abc.clone(),
            40.0,
            30.0,
        ),
        (
            "x_text_rule",
            json!({"marks": [{"type": "bar"}, {"type": "rule", "x": {"value": "b"}, "color": "#00AA00"}]}),
            abc,
            240.0,
            150.0,
        ),
        // the time-scale case Desktop drew (a legend, the last tick at the right edge)
        (
            "time_legend",
            json!({"x": {"scale": "time"}, "marks": [{"type": "line", "name": "Total"}, {"type": "point"}]}),
            json!({"categories": [{"date": "2025-12-20"}, {"date": "2026-02-01"}, {"date": "2026-03-18"}],
                "values": [[12, 30, 21]]}),
            300.0,
            180.0,
        ),
        // date labels in the category's format string (G105, 2026-11-24): time-axis ticks of
        // days or more, band labels, data labels and a legend by category
        (
            "time_dates_fr",
            json!({"x": {"scale": "time"}, "marks": [{"type": "line", "name": "Total"}, {"type": "point"}]}),
            json!({"categories": [{"date": "2025-12-20"}, {"date": "2026-02-01"}, {"date": "2026-03-18"}],
                "values": [[12, 30, 21]], "categoryFormat": "dd/mm/yyyy", "locale": "fr-FR"}),
            360.0,
            180.0,
        ),
        (
            "band_dates_months",
            json!({"marks": [{"type": "bar", "label": "category"}]}),
            json!({"categories": [{"date": "2024-01-01"}, {"date": "2024-02-01"}, {"date": "2024-03-01"}],
                "values": [[5, 7, 2]], "categoryFormat": "mmm yyyy", "locale": "en-US"}),
            320.0,
            200.0,
        ),
        (
            "legend_dates_fr",
            json!({"marks": [{"type": "bar", "color": {"field": "category"}}]}),
            json!({"categories": [{"date": "2024-01-31"}, {"date": "2024-02-29"}],
                "values": [[5, 7]], "categoryFormat": "Long Date", "locale": "fr-FR"}),
            420.0,
            200.0,
        ),
        // every bound measure as its own series (docs/formats/spec-visual.md "Series"): the bar
        // template over two named measures draws clustered bars with a legend; a spec that reads
        // one measure in a way that cannot be repeated says how many it leaves out
        (
            "series_bar_two",
            spec::template("bar").unwrap(),
            json!({"categories": ["North", "South", "East"], "values": [[416198.52, 159246.32, 675928.33], [5200, 1800, 7400]],
                "names": ["Sum of amount", "Sum of quantity"], "categoryName": "Region"}),
            420.0,
            240.0,
        ),
        (
            "series_line_three",
            spec::template("line").unwrap(),
            json!({"categories": ["a", "b", "c", "d"], "values": [[1, 3, 2, 4], [2, 2, 3, 1], [4, 1, 1, 2]],
                "names": ["One", "Two", "Three"]}),
            360.0,
            220.0,
        ),
        (
            "series_notice_by_category",
            spec::template("point").unwrap(),
            json!({"categories": ["a", "b", "c"], "values": [[1, 2, 3], [9, 8, 7]], "locale": "fr-FR"}),
            360.0,
            220.0,
        ),
        // the text settings (docs/formats/spec-visual.md "Text")
        (
            "text_labels_big",
            {
                let mut s = spec::template("bar").unwrap();
                s["text"] = json!({"labels": {"size": 16, "color": "#112233", "bold": false, "italic": true, "units": 0, "decimals": 1},
                    "y": {"size": 13, "units": 1000, "family": "Georgia, serif"},
                    "x": {"size": 9, "underline": true, "color": "#445566"}});
                s
            },
            json!({"categories": ["North", "South", "East"], "values": [[416198.52, 159246.32, 675928.33]]}),
            420.0,
            260.0,
        ),
        (
            "text_titles_legend_fr",
            {
                let mut s = combo();
                s["text"] = json!({"xTitle": {"show": true, "size": 14, "bold": true}, "yTitle": {"show": true},
                    "legend": {"size": 9, "color": "#202020"}, "labels": {"show": true}});
                s
            },
            json!({"categories": ["Nord", "Sud"], "values": [[1234567.891, 2500000], [12.5, 30]],
                "names": ["Somme de montant", "Somme de quantité"], "categoryName": "Région", "locale": "fr-FR"}),
            440.0,
            260.0,
        ),
        (
            "text_all_hidden",
            {
                let mut s = combo();
                s["text"] = json!({"x": {"show": false}, "y": {"show": false}, "legend": {"show": false}, "labels": {"show": false}});
                s
            },
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442], [30, null, 10]]}),
            300.0,
            180.0,
        ),
        (
            "text_tiny_still_draws",
            {
                let mut s = spec::template("bar").unwrap();
                s["text"] = json!({"labels": {"size": 20}, "x": {"size": 14}, "y": {"size": 14}});
                s
            },
            json!({"categories": ["a", "b"], "values": [[3, 5]]}),
            90.0,
            70.0,
        ),
        // G105: stacked bars (one slot, negative values below zero) and sorted bands
        (
            "stacked_bars",
            json!({"marks": [
                {"type": "bar", "y": "value", "name": "A", "stack": true, "label": "value"},
                {"type": "bar", "y": "value.1", "name": "B", "stack": true},
                {"type": "bar", "y": "value.2", "name": "C", "stack": true, "label": "value.2"},
                {"type": "line", "y": "value", "name": "A again"}
            ]}),
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, -40], [30, null, 60], [50, -80, -20]]}),
            400.0,
            240.0,
        ),
        (
            "stacked_series_grouped",
            json!({"marks": [{"type": "bar", "stack": true, "label": "value"}, {"type": "rule", "y": {"value": 150}}],
                   "style": {"preset": "bold"}}),
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, 40], [30, 10, 60], [50, 80, 20]], "names": ["X", "Y", "Z"]}),
            360.0,
            220.0,
        ),
        (
            "stacked_highlighted",
            json!({"marks": [{"type": "bar", "y": "value", "stack": true}, {"type": "bar", "y": "value.1", "stack": true},
                             {"type": "bar", "y": "value.1"}], "style": {"preset": "minimal"}}),
            json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442], [30, null, 10]], "highlights": [[40, null, 500], [10, null, null]]}),
            320.0,
            200.0,
        ),
        (
            "sorted_by_value",
            json!({"x": {"sort": {"field": "value", "order": "descending"}},
                   "marks": [{"type": "bar", "label": "value"}, {"type": "line", "y": "value.1", "name": "Target"}]}),
            json!({"categories": ["a", "b", "c", "d", "e"], "values": [[5, null, 9, 1, 9], [3, 4, 5, 6, 7]]}),
            360.0,
            220.0,
        ),
        (
            "sorted_by_category",
            json!({"x": {"sort": {"field": "category"}}, "marks": [{"type": "bar", "color": {"field": "category"}}, {"type": "text", "label": "category", "y": "value"}]}),
            json!({"categories": ["pear", 3, "Apple", 1, "apple", "é"], "values": [[1, 2, 3, 4, 5, 6]]}),
            360.0,
            220.0,
        ),
        // G105 (1.7.0.0): small multiples, the right axis, 100 % stacks, sorting by the stack
        (
            "facets_shared",
            json!({"marks": [{"type": "bar", "y": "value", "name": "Sales", "label": "value"}, {"type": "line", "y": "value.1", "name": "Target"}]}),
            json!({"categories": ["a", "b", "c", "a", "c", "b"], "values": [[10, 20, 30, 40, 50, null], [15, 15, 15, 25, 25, 25]],
                   "facets": ["East", "East", "East", "West", "West", "North"]}),
            420.0,
            280.0,
        ),
        (
            "facets_independent_sorted",
            json!({"facet": {"columns": 1, "scales": "independent"}, "x": {"sort": {"field": "value", "order": "descending"}},
                   "marks": [{"type": "line", "y": "value"}, {"type": "point", "y": "value", "color": {"field": "category"}}],
                   "style": {"preset": "minimal"}}),
            json!({"categories": ["a", "b", "c", "a", "b"], "values": [[3, 9, 1, 200, 100]], "facets": [2024, 2024, 2024, 2025, 2025],
                   "highlights": [[null, 9, null, 50, null]], "locale": "fr-FR"}),
            300.0,
            320.0,
        ),
        (
            "facets_shared_sorted_by_stack",
            json!({"facet": {"columns": 3}, "x": {"sort": {"field": "stack", "order": "descending"}},
                   "marks": [{"type": "bar", "y": "value", "stack": true, "name": "A"}, {"type": "bar", "y": "value.1", "stack": true, "name": "B"}]}),
            json!({"categories": ["a", "b", "c", "a", "b", "c", "c"], "values": [[1, 5, 2, 3, 1, 1, 4], [1, 1, 9, 1, 1, 1, 1]],
                   "facets": [{"date": "2024-01-31"}, {"date": "2024-01-31"}, {"date": "2024-01-31"}, "x", "x", "x", 7.5]}),
            480.0,
            220.0,
        ),
        // the legend under the plot, and under the grid of small multiples (G151)
        (
            "legend_below",
            json!({"legendPosition": "bottom", "x": {"title": "Region"}, "y": {"min": -50, "max": 400, "grid": false},
                   "marks": [{"type": "bar", "y": "value", "name": "Sales"}, {"type": "line", "y": "value.1", "name": "Target"}]}),
            json!({"categories": ["a", "b", "c"], "values": [[10, 250, 30], [20, 100, 60]]}),
            360.0,
            240.0,
        ),
        (
            "legend_below_facets",
            json!({"legendPosition": "bottom", "text": {"legend": {"size": 16}}, "marks": [{"type": "bar", "y": "value", "name": "Sales"}]}),
            json!({"categories": ["a", "b", "a", "b"], "values": [[1, 5, 2, 3]], "facets": ["x", "x", "y", "y"]}),
            420.0,
            240.0,
        ),
        (
            "legend_below_no_room",
            json!({"legendPosition": "bottom", "marks": [{"type": "bar", "y": "value", "name": "Sales"}]}),
            json!({"categories": ["a"], "values": [[1]]}),
            90.0,
            50.0,
        ),
        // the lines, plot area, border and titled legend at each place (G151)
        (
            "frame_combo",
            framed(
                json!({"x": {"title": "Region"}, "marks": [{"type": "bar", "y": "value", "name": "Sales"}, {"type": "line", "y": "value.1", "name": "Target"}, {"type": "point", "y": "value.1"}]}),
                json!({"legendTitle": {"show": true, "text": "Measures"}}),
            ),
            sides.clone(),
            400.0,
            240.0,
        ),
        (
            "frame_scatter_dotted",
            framed(
                spec::template("scatter").unwrap(),
                json!({"x": {"scale": "linear", "grid": true, "zero": false}, "grid": {"style": "dotted", "width": 4}, "plotArea": {"color": "#2A2B2C"}}),
            ),
            json!({"categories": ["p", "q", "r"], "values": [[1.5, 3, 4.25], [10, 40, 20]]}),
            260.0,
            180.0,
        ),
        (
            "frame_highlighted_stack",
            framed(
                json!({"marks": [{"type": "bar", "y": "value", "name": "A", "stack": true}, {"type": "bar", "y": "value.1", "name": "B", "stack": true}]}),
                json!({"style": {"preset": "bold"}}),
            ),
            json!({"categories": ["a", "b", "c"], "values": [[10, 250, 30], [20, 100, 60]], "highlights": [[5, null, 30], [null, 50, 60]]}),
            320.0,
            200.0,
        ),
        (
            "side_left",
            framed(
                json!({"marks": [{"type": "bar", "y": "value", "name": "Sales"}, {"type": "line", "y": "value.1", "name": "Target"}]}),
                json!({"legendPosition": "left", "legendTitle": {"show": true, "text": "Measures"}}),
            ),
            sides.clone(),
            420.0,
            240.0,
        ),
        (
            "side_right_by_category",
            json!({"legendPosition": "right", "legendTitle": {"show": true}, "x": {"sort": {"field": "value"}}, "marks": [{"type": "bar", "color": {"field": "category"}, "label": "value"}]}),
            json!({"categories": ["a", "b", "c"], "values": [[10, 250, 30]], "categoryName": "Region"}),
            420.0,
            240.0,
        ),
        (
            "side_left_turned",
            json!({"legendPosition": "left", "legendTitle": {"show": true, "text": "Measures"}, "style": {"direction": "rtl", "preset": "minimal"}, "text": {"legend": {"size": 14, "color": "#4A4B4C", "bold": true}},
                   "marks": [{"type": "area", "y": "value", "name": "Sales"}, {"type": "line", "y": "value.1", "name": "Target"}]}),
            sides.clone(),
            420.0,
            240.0,
        ),
        (
            "side_right_facets",
            json!({"legendPosition": "right", "legendTitle": {"show": true, "text": "Measures"}, "plotArea": {"color": "#2A2B2C", "transparency": 80}, "marks": [{"type": "line", "y": "value", "name": "Sales"}]}),
            json!({"categories": ["a", "b", "a", "b"], "values": [[1, 5, 2, 3]], "facets": ["x", "x", "y", "y"]}),
            420.0,
            240.0,
        ),
        (
            "side_no_room",
            json!({"legendPosition": "left", "legendTitle": {"show": true, "text": "Measures"}, "marks": [{"type": "bar", "y": "value", "name": "Sales"}]}),
            json!({"categories": ["a"], "values": [[1]]}),
            90.0,
            90.0,
        ),
        // measures name the legend: a title without a text is none
        (
            "legend_title_of_measures",
            json!({"legendTitle": {"show": true}, "marks": [{"type": "bar", "y": "value", "name": "Sales"}]}),
            json!({"categories": ["a"], "values": [[1]], "categoryName": "Region"}),
            240.0,
            160.0,
        ),
        (
            "bad_legend_place",
            json!({"legendPosition": "middle", "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_legend_title",
            json!({"legendTitle": "Region", "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_grid_style",
            json!({"grid": {"style": "wavy"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_grid_width",
            json!({"grid": {"width": 0}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_plot_key",
            json!({"plotArea": {"colour": "#FFFFFF"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_axis_color",
            json!({"axisColor": "red", "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_outline",
            json!({"outline": {"show": 1}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "facets_many_with_right_axis",
            json!({"padding": 4, "facet": {"columns": 8}, "style": {"preset": "minimal"}, "legend": false,
                   "y2": {"axis": false}, "x": {"axis": false}, "y": {"axis": false, "grid": false},
                   "marks": [{"type": "bar", "y": "value"}, {"type": "point", "y": {"field": "value.1", "axis": "right"}}]}),
            json!({"categories": vec!["k"; 40], "values": [(1..=40).collect::<Vec<i32>>(), (1..=40).map(|i| 41 - i).collect::<Vec<i32>>()],
                   "facets": (1..=40).map(|i| format!("P{i}")).collect::<Vec<String>>()}),
            640.0,
            420.0,
        ),
        (
            "facets_time_shared",
            json!({"x": {"scale": "time"}, "marks": [{"type": "line", "y": "value", "name": "Value"}], "facet": {"scales": "shared"}}),
            json!({"categories": [{"date": "2024-01-01"}, {"date": "2024-02-01"}, {"date": "2024-03-01"}, {"date": "2024-01-15"}, {"date": "2024-04-01"}],
                   "values": [[1, 4, 2, 8, 3]], "facets": ["S1", "S1", "S1", "S2", "S2"]}),
            400.0,
            200.0,
        ),
        (
            "right_axis_combo",
            json!({"y": {"title": "Sales"}, "y2": {"title": "Margin", "grid": true, "zero": false},
                   "marks": [{"type": "bar", "y": "value", "name": "Sales", "label": "value"},
                             {"type": "line", "y": {"field": "value.1", "axis": "right"}, "name": "Margin", "label": "value.1", "decimals": 1},
                             {"type": "rule", "y": {"value": 0.25, "axis": "right"}, "color": "#C23B5A"}]}),
            json!({"categories": ["a", "b", "c", "d"], "values": [[1200, 3400, 2100, 900], [0.21, 0.32, 0.18, 0.27]], "locale": "fr-FR"}),
            420.0,
            240.0,
        ),
        (
            "right_axis_text_settings",
            json!({"y2": {"min": 0, "max": 50}, "text": {"y": {"units": 0, "size": 13}, "yTitle": {"show": true}},
                   "marks": [{"type": "area", "y": "value"}, {"type": "bar", "y": {"field": "value.1", "axis": "right"}, "y2": 10}]}),
            json!({"categories": ["a", "b", "c"], "values": [[150000, 90000, 210000], [5, 30, 45]], "names": ["Revenue", "Score"]}),
            360.0,
            220.0,
        ),
        (
            "percent_stack",
            json!({"marks": [
                {"type": "bar", "y": "value", "name": "A", "stack": "percent", "label": "value"},
                {"type": "bar", "y": "value.1", "name": "B", "stack": "percent"},
                {"type": "bar", "y": "value.2", "name": "C", "stack": "percent", "label": "value.2"},
                {"type": "line", "y": {"field": "value", "axis": "right"}, "name": "A again"},
                {"type": "rule", "y": {"value": 50}}
            ]}),
            json!({"categories": ["a", "b", "c", "d"], "values": [[100, 200, -40, 0], [30, null, 60, 0], [50, -80, -20, 0]]}),
            400.0,
            240.0,
        ),
        (
            "percent_stack_series_highlighted",
            json!({"marks": [{"type": "bar", "stack": "percent"}], "style": {"preset": "bold"}}),
            json!({"categories": ["a", "b"], "values": [[100, 200], [300, 50], [100, 250]], "names": ["X", "Y", "Z"],
                   "highlights": [[50, null], [300, 10], [null, null]], "locale": "fr-FR"}),
            320.0,
            220.0,
        ),
        (
            "sorted_by_stack_total",
            json!({"x": {"sort": {"field": "stack"}}, "marks": [{"type": "bar", "y": "value", "stack": true}, {"type": "bar", "y": "value.1", "stack": true}, {"type": "bar", "y": "value.2"}]}),
            json!({"categories": ["a", "b", "c", "d"], "values": [[5, 1, -3, null], [1, 1, 10, null], [100, 1, 1, 1]]}),
            360.0,
            220.0,
        ),
        (
            "sorted_stacked_desc_category",
            json!({"x": {"sort": {"field": "category", "order": "descending"}}, "marks": [{"type": "bar", "stack": true}, {"type": "bar", "y": "value.1", "stack": true}]}),
            json!({"categories": ["a", "c", "b"], "values": [[1, 2, 3], [4, 5]], "highlights": [[1, null, 2], [null, 5, null]]}),
            300.0,
            200.0,
        ),
        // G105 (1.11.0.0): stacked areas and lines
        (
            "stacked_areas_signs_gaps",
            // B is missing at c, C crosses zero twice, D is alone at a and never negative
            json!({"marks": [
                {"type": "area", "y": "value", "stack": true, "name": "A"},
                {"type": "area", "y": "value.1", "stack": true, "name": "B", "label": "value.1"},
                {"type": "area", "y": "value.2", "stack": true, "name": "C"},
                {"type": "area", "y": "value.3", "stack": true, "name": "D"},
                {"type": "line", "y": "value", "stack": true},
                {"type": "line", "y": "value.1", "stack": true},
                {"type": "line", "y": "value.2", "stack": true},
                {"type": "line", "y": "value.3", "stack": true}]}),
            json!({"categories": ["a", "b", "c", "d", "e", "f"],
                   "values": [[10, 20, 15, 12, 18, 0], [5, 8, null, 6, 7, 9], [4, -6, -3, 5, 0, 0], [3, null, 2, 4, 1, null]]}),
            420.0,
            260.0,
        ),
        (
            "stacked_lines_minimal_rtl",
            json!({"style": {"preset": "minimal", "direction": "rtl"}, "y": {"title": "Montant"},
                   "marks": [{"type": "line", "y": "value", "stack": true, "label": "value"},
                             {"type": "line", "y": "value.1", "stack": true, "label": "value.1"},
                             {"type": "bar", "y": "value"}, {"type": "bar", "y": "value.1", "stack": true}]}),
            json!({"categories": ["a", "b", "c", "d"], "values": [[10, 20, 15, 12], [-5, null, 8, null]], "locale": "fr-FR"}),
            360.0,
            220.0,
        ),
        (
            "stacked_areas_percent_time",
            // the third month sums to 0; a line on the right axis reads its own scale
            json!({"x": {"scale": "time"}, "marks": [
                {"type": "area", "y": "value", "stack": "percent", "name": "A", "opacity": 0.8},
                {"type": "area", "y": "value.1", "stack": "percent", "name": "B", "opacity": 0.8},
                {"type": "line", "y": "value", "stack": "percent"},
                {"type": "line", "y": {"field": "value.2", "axis": "right"}, "name": "Rate"}]}),
            json!({"categories": [{"date": "2024-01-01"}, {"date": "2024-02-01"}, {"date": "2024-03-01"}, {"date": "2024-04-15"}],
                   "values": [[10, 300, 0, 5], [30, -100, 0, null], [0.5, 0.25, 0.75, 0.5]], "locale": "fr-FR"}),
            400.0,
            240.0,
        ),
        (
            "stacked_areas_series_sorted",
            // an area and the line on its edge, repeated for each measure; the totals are 6, 14, 11
            json!({"x": {"sort": {"field": "stack", "order": "descending"}}, "style": {"preset": "bold"},
                   "marks": [{"type": "area", "stack": true}, {"type": "line", "stack": true, "label": "value"}]}),
            json!({"categories": ["a", "b", "c"], "values": [[1, 9, 2], [2, 1, 8], [3, 4, 1]], "names": ["X", "Y", "Z"],
                   "highlights": [[1, null, null], [null, null, 4], [null, null, null]]}),
            360.0,
            240.0,
        ),
        (
            "stacked_areas_facets",
            json!({"facet": {"columns": 2}, "marks": [
                {"type": "area", "y": "value", "stack": true, "name": "A"}, {"type": "area", "y": "value.1", "stack": true, "name": "B"}]}),
            json!({"categories": ["a", "b", "c", "a", "b", "c", "a", "c"], "values": [[1, 5, 2, 3, 1, 6, 4, 2], [1, 1, 9, -1, -2, 1, 1, 3]],
                   "facets": ["East", "East", "East", "West", "West", "West", "North", "North"]}),
            440.0,
            300.0,
        ),
        (
            "stacked_areas_kept_in_axis",
            json!({"x": {"scale": "linear"}, "y": {"zero": false, "min": 5, "max": 30}, "marks": [
                {"type": "area", "y": "value", "stack": true}, {"type": "area", "y": "value.1", "stack": true},
                {"type": "line", "y": "value", "stack": true}, {"type": "line", "y": "value.1", "stack": true}]}),
            json!({"categories": [1, 2, 4], "values": [[10, 20, 25], [10, 15, 20]]}),
            320.0,
            200.0,
        ),
        (
            "bad_stack_area_x",
            json!({"x": {"scale": "linear"}, "marks": [{"type": "area", "x": "value.1", "stack": true}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_area_y2",
            json!({"marks": [{"type": "area", "y2": 4, "stack": true}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_line_right",
            json!({"marks": [{"type": "line", "stack": true, "y": {"field": "value", "axis": "right"}}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_line_mixed",
            json!({"marks": [{"type": "area", "stack": true}, {"type": "line", "stack": "percent"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_point",
            json!({"marks": [{"type": "point", "stack": true}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_y2",
            json!({"marks": [{"type": "bar", "y2": 4, "stack": true}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_sort_linear",
            json!({"x": {"scale": "linear", "sort": {"field": "value"}}, "marks": [{"type": "point"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_sort_order",
            json!({"x": {"sort": {"field": "category", "order": "up"}}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_sort_y",
            json!({"y": {"sort": {"field": "value"}}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        // G105 (1.7.0.0): refused small multiples, axes, stacks and sorts
        (
            "bad_facet_columns",
            json!({"facet": {"columns": 2.5}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_facet_scales",
            json!({"facet": {"scales": "free"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_facet_key",
            json!({"facet": {"field": "facet"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_y2_unused",
            json!({"y2": {"title": "Margin"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_axis_name",
            json!({"marks": [{"type": "line", "y": {"field": "value", "axis": "top"}}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_axis_on_x",
            json!({"marks": [{"type": "line", "x": {"field": "category", "axis": "right"}}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_axis_stacked",
            json!({"marks": [{"type": "bar", "stack": true, "y": {"field": "value", "axis": "right"}}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_percent_mixed",
            json!({"marks": [{"type": "bar", "stack": "percent"}, {"type": "bar", "y": "value.1", "stack": true}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_percent_left",
            json!({"marks": [{"type": "bar", "stack": "percent"}, {"type": "line", "y": "value.1"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_stack_value",
            json!({"marks": [{"type": "bar", "stack": "full"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_sort_stack",
            json!({"x": {"sort": {"field": "stack"}}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_sort_field",
            json!({"x": {"sort": {"field": "total"}}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        // refused by both
        (
            "bad_text_size",
            json!({"marks": [{"type": "bar"}], "text": {"labels": {"size": 2}}}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_text_key",
            json!({"marks": [{"type": "bar"}], "text": {"x": {"units": 1000}}}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_text_units",
            json!({"marks": [{"type": "bar"}], "text": {"y": {"units": 10}}}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_key",
            json!({"marks": [{"type": "bar", "colour": "#000000"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_y",
            json!({"marks": [{"type": "line", "y": "category"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_scale",
            json!({"x": {"scale": "linear"}, "marks": [{"type": "bar"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_ref",
            json!({"marks": [{"type": "point", "x": "value.99"}]}),
            json!({}),
            0.0,
            0.0,
        ),
        (
            "bad_rule",
            json!({"marks": [{"type": "rule", "x": "category", "y": "value"}]}),
            json!({}),
            0.0,
            0.0,
        ),
    ]
}

fn golden_path() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/report/spec_golden.json")
}

/// The Rust layout of every case: `{name: prims}` or `{name: {"error": message}}`.
fn rust_results() -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for (name, sp, data, w, h) in cases() {
        let v = match spec::parse(&sp) {
            Ok(s) => spec::layout_json(&s, &spec::SpecData::from_json(&data), w, h),
            Err(e) => json!({"error": e}),
        };
        out.insert(name.into(), v);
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
fn the_rust_layout_matches_the_golden_file() {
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
    same(&Value::Object(got), &want, "golden").unwrap();
    // every drawn case draws something, except the visual too small for a plot, which says so
    for (name, v) in rust_results() {
        if let Some(a) = v.as_array() {
            assert!(!a.is_empty(), "{name}: an empty box without a word");
            assert_eq!(
                crate::chart_pack_tests::draws_nothing(&v),
                ["too_small", "empty_data"].contains(&name.as_str()),
                "{name}"
            );
        }
    }
}

/// Axis texts stay clear of the legend and inside the visual (both drawers, since the
/// TypeScript is held to the same primitives): the legend row ends above the top y tick
/// label, and every x tick label's estimated extent lies within `[0, width]`.
#[test]
fn a_text_mark_shows_a_text_value() {
    let results = rust_results();
    let prims = results
        .get("text_mark_text_values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let texts: Vec<&str> = prims
        .iter()
        .filter(|p| p["t"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect();
    assert!(texts.contains(&"High") && texts.contains(&"Low"), "{texts:?}");
}

#[test]
fn axis_labels_clear_the_legend_and_stay_inside_the_visual() {
    let num = |p: &Value, k: &str| p[k].as_f64().unwrap();
    let mut checked = 0;
    let mut errors = Vec::new();
    for (name, sp, data, w, h) in cases() {
        let Ok(s) = spec::parse(&sp) else { continue };
        let prims = spec::layout_json(&s, &spec::SpecData::from_json(&data), w, h);
        let prims = prims.as_array().unwrap();
        let axis_text = |p: &&Value, anchor: &str| {
            p["t"] == "text"
                && (p["fill"] == "#555555" || p["fill"] == "#5F5E5A")
                && (num(p, "size") == 10.0 || num(p, "size") == 11.0)
                && num(p, "rotate") == 0.0
                && p["anchor"] == anchor
        };
        // the legend: its swatches and names (11 px text starting 14 px right of a swatch; a
        // right axis's tick labels also start at their place)
        let swatch = |p: &&Value| p["t"] == "rect" && num(p, "w") == 10.0 && num(p, "h") == 10.0;
        let swatch_x: Vec<f64> = prims.iter().filter(swatch).map(|p| num(p, "x")).collect();
        let legend_bottom = prims
            .iter()
            .filter_map(|p| match p["t"].as_str() {
                Some("rect") if swatch(&p) => Some(num(p, "y") + 10.0),
                Some("text")
                    if p["anchor"] == "start"
                        && num(p, "size") >= 11.0
                        && swatch_x.iter().any(|x| (x + 14.0 - num(p, "x")).abs() < 0.02) =>
                {
                    Some(num(p, "y") + num(p, "size") / 2.0)
                }
                _ => None,
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let tick_top = prims
            .iter()
            .filter(|p| axis_text(p, "end"))
            .map(|p| num(p, "y") - num(p, "size") / 2.0)
            .fold(f64::INFINITY, f64::min);
        if name.starts_with("side_") {
            // beside the plot, or no room for it: `lines_plot_area_border_and_the_legends_side_are_drawn`
        } else if s.legend_below {
            // the legend under the plot: its swatches start below every tick label
            let labels = prims
                .iter()
                .filter(|p| axis_text(p, "middle") || axis_text(p, "end"))
                .map(|p| num(p, "y") + num(p, "size") / 2.0)
                .fold(f64::NEG_INFINITY, f64::max);
            let top = prims
                .iter()
                .filter(swatch)
                .map(|p| num(p, "y"))
                .fold(f64::INFINITY, f64::min);
            if top < labels {
                errors.push(format!(
                    "{name}: the legend starts at {top}, the axis labels end at {labels}"
                ));
            }
        } else if legend_bottom.is_finite() && tick_top.is_finite() {
            if legend_bottom > tick_top {
                errors.push(format!(
                    "{name}: the legend ends at {legend_bottom}, the top y tick label starts at {tick_top}"
                ));
            }
            checked += 1;
        }
        for p in prims.iter().filter(|p| axis_text(p, "middle")) {
            let half = p["text"].as_str().unwrap().chars().count() as f64 * num(p, "size") * 0.55 / 2.0;
            let x = num(p, "x");
            if x - half < -0.01 || x + half > w + 0.01 {
                errors.push(format!(
                    "{name}: x tick label {} spans {}..{} outside 0..{w}",
                    p["text"],
                    x - half,
                    x + half
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(
        checked >= 2,
        "the combo and time_legend cases carry a legend and a y axis"
    );
}

/// The gridlines, axis line, plot area and border take the spec's inks (G151); a legend at a side
/// stands beside the whole plot under its title, on the side named when the visual reads from
/// right to left too, and goes back to a row where the column has no room.
#[test]
fn lines_plot_area_border_and_the_legends_side_are_drawn() {
    let r = rust_results();
    let prims = |name: &str| r[name].as_array().unwrap().clone();
    let mut errors = Vec::new();
    for name in ["frame_combo", "frame_highlighted_stack", "side_left"] {
        let l = prims(name);
        let at = |f: &dyn Fn(&Value) -> bool| l.iter().position(f);
        let plot = at(&|p| p["fill"] == "#2A2B2C" && p["role"] == "plot" && p["opacity"] == 0.6);
        let grid = at(&|p| p["stroke"] == "#1A1B1C" && p["width"] == 2.0);
        let border = at(&|p| p["t"] == "rect" && p["stroke"] == "#3A3B3C" && p["sw"] == 1.5);
        let axis = at(&|p| p["t"] == "line" && p["stroke"] == "#0A0B0C");
        // the background under the gridlines, they under the marks
        if !(plot.is_some() && plot < grid && grid < border && border < axis) {
            errors.push(format!(
                "{name}: plot {plot:?}, grid {grid:?}, border {border:?}, axis {axis:?}"
            ));
        }
    }
    if !prims("frame_combo")
        .iter()
        .any(|p| p["t"] == "circle" && p["stroke"] == "#3A3B3C")
    {
        errors.push("frame_combo: the points have no border".into());
    }
    let x = |l: &[Value], s: &str| l.iter().find(|p| p["text"] == s).and_then(|p| p["x"].as_f64());
    for (name, title, item, left) in [
        ("side_left", "Measures", "Sales", true),
        ("side_right_by_category", "Region", "a", false),
        ("side_left_turned", "Measures", "Sales", true),
        ("side_right_facets", "Measures", "Sales", false),
    ] {
        let l = prims(name);
        // the marks: bars, lines and areas (the swatches are 10 px squares or 16 px strokes, the card has its role)
        let mut xs: Vec<f64> = Vec::new();
        for p in &l {
            if p["t"] == "rect" && p["w"] != 10.0 && p["role"].is_null() {
                let v = p["x"].as_f64().unwrap();
                xs.extend([v, v + p["w"].as_f64().unwrap()]);
            }
            let line: Vec<f64> = p["points"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| q[0].as_f64().unwrap())
                .collect();
            if !matches!(line[..], [a, b] if ((b - a).abs() - 16.0).abs() < 0.02) {
                xs.extend(line);
            }
        }
        for s in [title, item] {
            let at = l
                .iter()
                .find(|p| p["text"] == s && (p["anchor"] == "start" || p["anchor"] == "end"))
                .and_then(|p| p["x"].as_f64());
            if xs.is_empty() || !at.is_some_and(|at| xs.iter().all(|v| (at < *v) == left)) {
                errors.push(format!("{name}: {s:?} at {at:?}, the marks {xs:?}"));
            }
        }
    }
    let l = prims("side_no_room");
    if x(&l, "Measures").is_some() || x(&l, "Sales").is_none() {
        errors.push("side_no_room: the entries alone where the title leaves them no room".into());
    }
    if x(&prims("legend_title_of_measures"), "Region").is_some() {
        errors.push("legend_title_of_measures: the category's name over measures".into());
    }
    let l = prims("frame_combo");
    if !(x(&l, "Measures").is_some() && x(&l, "Measures") < x(&l, "Sales")) {
        errors.push("frame_combo: no title before the legend's items".into());
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The visual's TypeScript, compiled by BIcraft's bundler and run by Node, lays out every case
/// as the renderer does (and refuses the same specs with the same messages).
#[test]
fn the_typescript_layout_matches_the_rust_one() {
    let node = std::process::Command::new("node").arg("--version").output();
    if !node.is_ok_and(|o| o.status.success()) {
        eprintln!("note: node is not on the PATH; the TypeScript layout is not compared (development check)");
        return;
    }
    let dir = TempDir::new("spec-golden");
    let js = layout_script().unwrap();
    let harness = format!(
        "var M = {js}\n\
         var fs = require('fs');\n\
         var cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n\
         var out = {{}};\n\
         for (var i = 0; i < cases.length; i++) {{\n\
           var c = cases[i];\n\
           try {{ out[c.name] = M.layout(M.parse(c.spec), M.dataFromJson(c.data), c.w, c.h); }}\n\
           catch (e) {{ out[c.name] = {{error: String(e && e.message ? e.message : e)}}; }}\n\
         }}\n\
         fs.writeFileSync(process.argv[3], JSON.stringify(out));\n"
    );
    let script = dir.join("harness.js");
    std::fs::write(&script, harness).unwrap();
    let input: Vec<Value> = cases()
        .into_iter()
        .map(|(name, sp, data, w, h)| json!({"name": name, "spec": sp, "data": data, "w": w, "h": h}))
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
    let ts: Value = serde_json::from_str(&std::fs::read_to_string(&out_path).unwrap()).unwrap();
    let rust = rust_results();
    let mut errors = Vec::new();
    for (name, want) in &rust {
        if let Err(e) = same(&ts[name], want, name) {
            errors.push(format!(
                "{e}\n  ts:   {}\n  rust: {}",
                clip(&ts[name]),
                clip(want)
            ));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn clip(v: &Value) -> String {
    v.to_string().chars().take(600).collect()
}

// ---------------------------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------------------------

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "let Source = #table(type table [K = text, V = Int64.Type], {{\"a\", 100}, {\"b\", 200}, {\"c\", 442}}) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[V])"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add_chart(s: &mut Session) -> String {
    let p = page(s);
    run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": "clusteredColumnChart", "x": 10, "y": 10, "width": 400, "height": 260,
               "fields": [{"role": "Category", "field": "T[K]"}, {"role": "Y", "field": "[Total]"}]}),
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

fn render_status(s: &mut Session, name: &str) -> (String, String) {
    let p = page(s);
    let r = run(s, "report.render", json!({"page": p, "system_fonts": false}));
    let v = r["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("{name} not rendered: {r}"));
    (
        v["status"].as_str().unwrap_or("").to_string(),
        v["note"].as_str().unwrap_or("").to_string(),
    )
}

#[test]
fn set_spec_embeds_the_visual_and_the_renderer_draws_it() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let v = add_chart(&mut s);
    let p = page(&s);
    let sp = run(&mut s, "visual.spec_template", json!({"kind": "combo"}))["spec"].clone();
    let out = run(
        &mut s,
        "visual.set_spec",
        json!({"page": p, "visual": v, "spec": sp}),
    );
    assert_eq!(out["installed"], true, "{out}");
    assert_eq!(out["converted_from"], "clusteredColumnChart");
    assert_eq!(out["visual_type"], SPEC_GUID);
    assert_eq!(
        out["fields"],
        json!([{"role": "category", "field": "T[K]"}, {"role": "values", "field": "[Total]"}])
    );
    // the combo reads value.1: one measure is bound
    assert!(out["warnings"][0].as_str().unwrap().contains("value.1"), "{out}");
    assert!(s.report_dirty);
    let listed = run(&mut s, "report.custom_visuals", json!({}));
    let e = &listed["embedded"][0];
    assert_eq!(e["name"], SPEC_GUID, "{listed}");
    assert_eq!(e["registered"], true, "{listed}");
    assert_eq!(e["issues"], json!([]), "{listed}");
    // the snapshot carries the spec, the renderer draws it (not a placeholder)
    let sv = snap_visual(&s, &v);
    assert_eq!(sv["spec"], sp, "{sv}");
    assert_eq!(sv["custom_visual"]["name"], SPEC_GUID);
    assert_eq!(sv["data"]["status"], "ok", "{}", sv["data"]);
    let (status, note) = render_status(&mut s, &v);
    assert_eq!(status, "drawn", "{note}");
    // a second spec: the package is already there, the spec replaced
    let line = run(&mut s, "visual.spec_template", json!({"kind": "line"}))["spec"].clone();
    let text = line.to_string();
    let again = run(
        &mut s,
        "visual.set_spec",
        json!({"page": p, "visual": v, "spec": text}),
    );
    assert_eq!(again["installed"], false);
    assert_eq!(again["converted_from"], Value::Null);
    assert_eq!(again["warnings"], json!([]));
    assert_eq!(snap_visual(&s, &v)["spec"], line);
    // undo takes the spec back, redo brings it again
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(snap_visual(&s, &v)["spec"], sp);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(snap_visual(&s, &v)["spec"], line);
    // PDF export draws the same
    let dir = TempDir::new("spec-visual");
    let pdf = dir.join("r.pdf");
    let r = run(
        &mut s,
        "report.export_pdf",
        json!({"out": pdf, "system_fonts": false}),
    );
    assert_eq!(r["pages"][0]["visuals"][0]["status"], "drawn", "{r}");
    assert!(std::fs::metadata(&pdf).unwrap().len() > 1000);
    // saved and reopened: the package, the type and the spec
    for file in ["Shop.pbip", "Shop.pbix"] {
        run(&mut s, "file.save_as", json!({"path": dir.join(file)}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": dir.join(file)}));
        assert_eq!(snap_visual(&back, &v)["spec"], line, "{file}");
        let l = run(&mut back, "report.custom_visuals", json!({}));
        assert_eq!(l["embedded"][0]["registered"], true, "{file}: {l}");
        assert_eq!(l["embedded"][0]["used_by"][0]["visual"], v.as_str(), "{file}");
        let again = run(
            &mut back,
            "visual.set_spec",
            json!({"page": p, "visual": v, "spec": line}),
        );
        assert_eq!(
            again["installed"], false,
            "{file}: the package survives byte for byte"
        );
    }
}

/// G105: a field bound to the `facet` role (small multiples) reaches the renderer's data as its
/// own column, and the renderer draws the spec as panels.
#[test]
fn the_axis_and_legend_cards_reach_the_spec() {
    let mut s = session();
    // (what the visual says itself: without the styles of a base theme, G1490)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    let name = add_chart(&mut s);
    let page = page(&s);
    let spec = json!({"y": {"max": 900}, "marks": [{"type": "bar", "y": "value", "name": "Sales"}]});
    run(
        &mut s,
        "visual.set_spec",
        json!({"page": page, "visual": name, "spec": spec}),
    );
    let before = snap_visual(&s, &name)["spec"].clone();
    assert_eq!(before, spec, "nothing set: the spec as it is");
    for (object, property, value) in [
        ("valueAxis", "start", json!(-20)),
        ("valueAxis", "end", json!(500)),
        ("valueAxis", "gridlineShow", json!(false)),
        ("legend", "position", json!("Bottom")),
        ("valueAxis", "gridlineColor", json!({"color": "#1a1b1c"})),
        ("valueAxis", "gridlineThickness", json!(40)),
        ("valueAxis", "gridlineStyle", json!("dotted")),
        ("valueAxis", "axisColor", json!({"color": "#0A0B0C"})),
        ("legend", "showTitle", json!(true)),
        ("legend", "titleText", json!("Measures")),
        ("plotArea", "color", json!({"color": "#2A2B2C"})),
        ("plotArea", "transparency", json!(25)),
        ("outline", "show", json!(true)),
        ("outline", "color", json!({"color": "#3A3B3C"})),
        ("outline", "width", json!(3)),
    ] {
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": name, "objects": [{"object": object, "property": property, "value": value}]}),
        );
    }
    let got = snap_visual(&s, &name)["spec"].clone();
    assert_eq!(got["y"]["min"].as_f64(), Some(-20.0), "{got}");
    assert_eq!(got["y"]["max"].as_f64(), Some(500.0), "{got}");
    assert_eq!(got["y"]["grid"], json!(false), "{got}");
    assert_eq!(got["legendPosition"], json!("bottom"), "{got}");
    let parsed = bicraft_render::spec::parse(&got).unwrap();
    assert!(parsed.legend_below, "{got}");
    // a width out of range is brought into it, as the chart pack does
    assert_eq!(
        got["grid"],
        json!({"color": "#1A1B1C", "width": 10.0, "style": "dotted"})
    );
    assert_eq!(got["axisColor"], "#0A0B0C");
    assert_eq!(got["legendTitle"], json!({"show": true, "text": "Measures"}));
    assert_eq!(got["plotArea"], json!({"color": "#2A2B2C", "transparency": 25.0}));
    assert_eq!(
        got["outline"],
        json!({"show": true, "color": "#3A3B3C", "width": 3.0})
    );
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": name, "objects": [{"object": "legend", "property": "position", "value": "Left"}]}),
    );
    assert_eq!(snap_visual(&s, &name)["spec"]["legendPosition"], "left");
}

/// BIcraft's own Format pane has the Spec visual's cards (G151): the chart pack's names, order and
/// values, in English and French; the spec's text keeps its command.
#[test]
fn the_format_pane_has_the_chart_packs_cards() {
    let mut s = session();
    let name = add_chart(&mut s);
    let page = page(&s);
    run(
        &mut s,
        "visual.set_spec",
        json!({"page": page, "visual": name, "spec": {"marks": [{"type": "bar"}]}}),
    );
    let cards = snap_visual(&s, &name)["spec_cards"].clone();
    let pack = bicraft_engine::chart_pack::pane_cards(bicraft_engine::chart_pack::find("mekko").unwrap());
    let rows = |cards: &Value, object: &str, only: &[&str]| -> Vec<Value> {
        let card = cards.as_array().unwrap().iter().find(|c| c["object"] == object);
        let card = card.unwrap_or_else(|| panic!("no card {object}"));
        let rows = card["props"].as_array().unwrap().iter();
        rows.filter(|r| only.is_empty() || only.contains(&r["name"].as_str().unwrap()))
            .cloned()
            .collect()
    };
    let grid = [
        "gridlineShow",
        "gridlineColor",
        "gridlineThickness",
        "gridlineStyle",
        "axisColor",
    ];
    for (object, only) in [
        ("valueAxis", &grid[..]),
        ("legend", &["position", "showTitle", "titleText"]),
        ("plotArea", &[]),
        ("outline", &[]),
    ] {
        let mine = rows(&cards, object, only);
        assert!(!mine.is_empty(), "{object}");
        assert_eq!(mine, rows(&pack, object, only), "{object}");
    }
    assert!(
        cards.as_array().unwrap().iter().all(|c| c["object"] != "spec"),
        "{cards}"
    );
}

/// The packaged visual reads its format pane as the engine does (G151): the settings on the cards
/// draw what the same settings in the spec draw, and the pane shows them.
#[test]
fn the_packaged_visual_draws_what_its_format_pane_says() {
    let lib = format!(
        "(function () {{ {}\n{}\nvar V = {SPEC_GUID}.default; return function (spec, objects, contrast) {{\n\
           var el = new El('div'), v = V.create({{element: el, host: makeHost('en-US', contrast)}});\n\
           var dv = dataView([col('Region', 'category', ['a', 'b'])], [col('N', 'values', [1, 5])], Object.assign({{spec: {{json: spec}}}}, objects));\n\
           v.update({{dataViews: [dv], viewport: {{width: 400, height: 300}}, type: 2}});\n\
           var drawn = (function walk(e) {{ return [e.tagName, e.attrs, e.textContent, e.children.map(walk)]; }})(el);\n\
           var values = {{}};\n\
           v.getFormattingModel().cards.forEach(function (c) {{ c.groups.forEach(function (g) {{ g.slices.forEach(function (s) {{\n\
             var p = s.control.properties, d = p.descriptor;\n\
             if (d) {{ values[d.objectName + '.' + d.propertyName] = p.value && p.value.value !== undefined ? p.value.value : p.value; }}\n\
           }}); }}); }});\n\
           return {{drawn: JSON.stringify(drawn).replace(/bc[a-z0-9]+(-s?\\d+)+/g, 'id'), values: values, cards: v.getFormattingModel().cards.map(function (c) {{ return c.uid; }})}};\n\
         }}; }})()",
        crate::chart_pack_tests::DOM,
        crate::chart_pack_tests::package_json(
            SPEC_GUID,
            &bicraft_engine::spec_visual::package_bytes().unwrap()
        )["content"]["js"]
            .as_str()
            .unwrap(),
    );
    let marks = json!([{"type": "bar", "color": {"field": "category"}}]);
    let own = json!({"marks": marks, "legendPosition": "left", "legendTitle": {"show": true, "text": "Places"},
        "grid": {"color": "#1A1B1C", "width": 10, "style": "dashed"}, "axisColor": "#0A0B0C",
        "plotArea": {"color": "#2A2B2C", "transparency": 25}, "outline": {"show": true, "color": "#3A3B3C", "width": 3}});
    let fill = |c: &str| json!({"solid": {"color": c}});
    let pane = json!({
        "valueAxis": {"gridlineColor": fill("#1a1b1c"), "gridlineThickness": 99, "gridlineStyle": "dashed", "axisColor": fill("#0A0B0C")},
        "legend": {"position": "Left", "showTitle": true, "titleText": "Places"},
        "plotArea": {"color": fill("#2A2B2C"), "transparency": 25},
        "outline": {"show": true, "color": fill("#3A3B3C"), "width": 3}
    });
    let plain = json!({ "marks": marks }).to_string();
    // values no drawer takes change nothing
    let stray = json!({"valueAxis": {"gridlineStyle": "wavy", "axisColor": fill("red"), "gridlineThickness": "x"},
        "legend": {"position": "Middle", "titleText": 4}, "outline": {"show": "yes"}});
    let mut cases = Vec::new();
    for contrast in [false, true] {
        cases.push(json!({"spec": own.to_string(), "objects": {}, "contrast": contrast}));
        cases.push(json!({"spec": plain, "objects": pane, "contrast": contrast}));
    }
    cases.push(json!({"spec": plain, "objects": {}}));
    cases.push(json!({"spec": plain, "objects": stray}));
    let body = "return M(c.spec, c.objects, c.contrast);";
    let Some(got) = crate::visual_languages_tests::node(&lib, body, &cases) else {
        return;
    };
    let drawn = |i: usize| {
        got[i]["drawn"]
            .as_str()
            .unwrap_or_else(|| panic!("{}", got[i]))
            .to_string()
    };
    assert_eq!(drawn(0), drawn(1), "the cards draw what the spec's keys draw");
    assert_eq!(drawn(2), drawn(3), "in high contrast too");
    assert_eq!(drawn(4), drawn(5), "stray values change nothing");
    assert_ne!(drawn(1), drawn(5));
    assert!(drawn(1).contains("Places") && drawn(1).contains("#3A3B3C"));
    // two colours alone in high contrast
    for ink in ["#1A1B1C", "#0A0B0C", "#2A2B2C", "#3A3B3C"] {
        assert!(!drawn(3).contains(ink), "{ink} in high contrast");
    }
    let values = &got[1]["values"];
    for (key, want) in [
        ("valueAxis.gridlineShow", json!(true)),
        ("valueAxis.gridlineColor", json!("#1A1B1C")),
        ("valueAxis.gridlineThickness", json!(10)),
        ("valueAxis.gridlineStyle", json!("dashed")),
        ("valueAxis.axisColor", json!("#0A0B0C")),
        ("legend.position", json!("Left")),
        ("legend.showTitle", json!(true)),
        ("legend.titleText", json!("Places")),
        ("plotArea.color", json!("#2A2B2C")),
        ("plotArea.transparency", json!(25)),
        ("outline.show", json!(true)),
        ("outline.color", json!("#3A3B3C")),
        ("outline.width", json!(3)),
    ] {
        assert_eq!(values[key], want, "{key}: {values}");
    }
    assert_eq!(
        got[4]["cards"],
        json!([
            "spec",
            "idBars",
            "idFills",
            "idEdges",
            "idTitle",
            "idValues",
            "idNames",
            "idGround",
            "idAccent",
            "idIcons",
            "idTitleZone",
            "idLegendZone",
            "idChartZone",
            "idAxesZone",
            "idNoticeZone",
            "valueAxis",
            "legend",
            "labels",
            "categoryAxis",
            "plotArea",
            "outline",
            "style"
        ])
    );
}

/// The gridlines of a full grid of small multiples, as fine as they go, leave room for the marks
/// among the primitives the packaged visual draws (its `MAX_PRIMS`).
#[test]
fn the_finest_gridlines_leave_room_for_the_marks() {
    let ts = std::fs::read_to_string(Path::new(crate::ENGINE).join("src/spec_visual/visual.ts")).unwrap();
    let max: usize = ts
        .split("const MAX_PRIMS = ")
        .nth(1)
        .and_then(|s| s.split(';').next())
        .and_then(|s| s.parse().ok())
        .unwrap();
    let n = 36 * 6;
    let data = json!({"categories": (0..n).map(|i| i % 6).collect::<Vec<i32>>(), "values": [(0..n).map(|i| i % 7).collect::<Vec<i32>>()],
        "facets": (0..n).map(|i| i / 6).collect::<Vec<i32>>()});
    let sp = json!({"grid": {"width": 0.5, "style": "dotted"}, "x": {"scale": "linear", "grid": true}, "marks": [{"type": "point", "x": "category", "y": "value", "label": "value"}]});
    let prims = spec::layout_json(
        &spec::parse(&sp).unwrap(),
        &spec::SpecData::from_json(&data),
        1920.0,
        1080.0,
    );
    let count = prims.as_array().unwrap().len();
    assert!(count < max, "{count} primitives, {max} drawn");
}

#[test]
fn a_small_multiples_field_reaches_the_drawing() {
    let mut s = session();
    let v = add_chart(&mut s);
    let p = page(&s);
    let sp = json!({"facet": {"columns": 3}, "marks": [{"type": "bar"}]});
    run(
        &mut s,
        "visual.set_spec",
        json!({"page": p, "visual": v, "spec": sp}),
    );
    run(
        &mut s,
        "visual.bind",
        json!({"page": p, "visual": v, "role": "facet", "field": "T[K]"}),
    );
    let sv = snap_visual(&s, &v);
    assert_eq!(sv["data"]["status"], "ok", "{}", sv["data"]);
    let cols = sv["data"]["columns"].to_string();
    assert!(cols.contains("facet"), "{cols}");
    let (status, note) = render_status(&mut s, &v);
    assert_eq!(status, "drawn", "{note}");
}

/// G105: the chart's second grouping field becomes the small multiples; a third one, and the
/// category's own field given twice, are dropped and said.
#[test]
fn set_spec_binds_the_second_grouping_field_to_small_multiples() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "let Source = #table(type table [K = text, R = text, Q = text, V = Int64.Type], {{\"a\", \"East\", \"q\", 1}, {\"b\", \"West\", \"q\", 2}}) in Source"}),
    );
    run(&mut s, "report.new", json!({}));
    let p = page(&s);
    for (series, multiples, facet, dropped) in
        [("T[R]", "T[Q]", "T[R]", "T[Q]"), ("T[K]", "T[R]", "T[R]", "T[K]")]
    {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": "columnChart", "x": 10, "y": 10, "width": 400, "height": 260,
                   "fields": [{"role": "Category", "field": "T[K]"}, {"role": "Series", "field": series},
                              {"role": "Rows", "field": multiples}, {"role": "Y", "field": "Sum(T[V])"}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let out = run(
            &mut s,
            "visual.set_spec",
            json!({"page": p, "visual": v, "spec": {"marks": [{"type": "area", "stack": true}]}}),
        );
        let of = |role: &str| {
            out["fields"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["role"] == role)
                .map(|f| f["field"].clone())
        };
        assert_eq!(of("category"), Some(json!("T[K]")), "{out}");
        assert_eq!(of("facet"), Some(json!(facet)), "{out}");
        assert_eq!(out["dropped"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(out["dropped"][0]["field"], dropped, "{out}");
        assert_eq!(render_status(&mut s, &v).0, "drawn");
    }
}

#[test]
fn a_spec_is_checked_before_anything_changes() {
    let mut s = session();
    let v = add_chart(&mut s);
    let p = page(&s);
    let bad = [
        (json!({"page": p, "visual": v}), "missing parameter `spec`"),
        (json!({"page": p, "visual": v, "spec": 3}), "JSON object"),
        (json!({"page": p, "visual": v, "spec": "{"}), "not valid JSON"),
        (
            json!({"page": p, "visual": v, "spec": {"marks": [{"type": "pie"}]}}),
            "marks[0].type",
        ),
        (
            json!({"page": p, "visual": v, "spec": {"marks": [{"type": "bar"}], "extra": 1}}),
            "unknown key `extra`",
        ),
        (
            json!({"page": p, "visual": v, "spec": "x".repeat(40_000)}),
            "bytes",
        ),
        (
            json!({"page": p, "visual": "nope", "spec": {"marks": [{"type": "bar"}]}}),
            "no visual named",
        ),
        (
            json!({"page": "nope", "visual": v, "spec": {"marks": [{"type": "bar"}]}}),
            "nope",
        ),
        (
            json!({"page": p, "visual": v, "spec": {"marks": [{"type": "bar"}]}, "x": 1}),
            "x",
        ),
    ];
    for (params, want) in bad {
        let e = fails(&mut s, "visual.set_spec", params.clone());
        assert!(e.contains(want), "{params}: {e}");
    }
    assert!(
        !s.report
            .as_ref()
            .unwrap()
            .resources
            .iter()
            .any(|r| r.path.contains(SPEC_GUID)),
        "nothing was embedded"
    );
    let e = s
        .execute("visual.spec_template", &json!({"kind": "pie"}))
        .unwrap_err();
    assert!(e.contains("scatter"), "{e}");
    for k in spec::TEMPLATES {
        let t = run(&mut s, "visual.spec_template", json!({"kind": k}));
        spec::parse(&t["spec"]).unwrap_or_else(|e| panic!("{k}: {e}"));
    }
    // no report
    let mut empty = Session::new();
    run(&mut empty, "model.new", json!({"name": "M"}));
    assert!(
        empty
            .execute(
                "visual.set_spec",
                &json!({"page": "p", "visual": "v", "spec": {"marks": [{"type": "bar"}]}})
            )
            .is_err()
    );
}

/// `visual.scaffold {template: "spec"}` writes the Spec visual's sources as a project that
/// builds and packs like any other.
#[test]
fn the_spec_template_scaffolds_a_project_that_packs() {
    let mut s = Session::new();
    let dir = TempDir::new("spec-scaffold");
    let proj = dir.join("myspec");
    let out = run(
        &mut s,
        "visual.scaffold",
        json!({"folder": proj, "name": "mySpec", "template": "spec"}),
    );
    assert_eq!(out["template"], "spec");
    assert!(
        out["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "src/spec.ts"),
        "{out}"
    );
    let caps: Value =
        serde_json::from_str(&std::fs::read_to_string(proj.join("capabilities.json")).unwrap()).unwrap();
    assert_eq!(
        caps["objects"]["spec"]["properties"]["json"]["type"],
        json!({"text": true})
    );
    // its names in each language (stringResources/<locale>/resources.resjson), which the
    // package carries
    assert_eq!(caps["dataRoles"][0]["displayNameKey"], "Role_category");
    let fr: Value = serde_json::from_str(
        &std::fs::read_to_string(proj.join("stringResources/fr-FR/resources.resjson")).unwrap(),
    )
    .unwrap();
    assert_eq!(fr["Role_category"], "Catégorie");
    assert_eq!(fr["Object_spec_json"], "Spécification (JSON)");
    let packed = run(&mut s, "visual.pack", json!({"folder": proj}));
    let read =
        bicraft_pbix::pbiviz::read_pbiviz(&std::fs::read(packed["out"].as_str().unwrap()).unwrap()).unwrap();
    let body = read
        .files
        .iter()
        .find(|(n, _)| n.ends_with(".pbiviz.json"))
        .map(|(_, b)| serde_json::from_slice::<Value>(b).unwrap())
        .unwrap();
    assert_eq!(body["stringResources"]["fr-FR"], fr);
    assert_eq!(body["stringResources"]["en-US"]["Role_values"], "Values");
    assert_eq!(
        packed["modules"],
        json!([
            "src/runtime/catalog.ts",
            "src/runtime/clear.ts",
            "src/runtime/contrast.ts",
            "src/runtime/cuts.ts",
            "src/runtime/data.ts",
            "src/runtime/direction.ts",
            "src/runtime/format.ts",
            "src/runtime/formatting.ts",
            "src/runtime/frame.ts",
            "src/runtime/icon_list.ts",
            "src/runtime/identity.ts",
            "src/runtime/identity_keys.ts",
            "src/runtime/interactions.ts",
            "src/runtime/keys.ts",
            "src/runtime/landing.ts",
            "src/runtime/legend.ts",
            "src/runtime/marks.ts",
            "src/runtime/motifs.ts",
            "src/runtime/named.ts",
            "src/runtime/near.ts",
            "src/runtime/paint.ts",
            "src/runtime/pictures.ts",
            "src/runtime/readable.ts",
            "src/runtime/room.ts",
            "src/runtime/selection.ts",
            "src/runtime/sheet.ts",
            "src/runtime/side_legend.ts",
            "src/runtime/strings.ts",
            "src/runtime/style.ts",
            "src/runtime/textsettings.ts",
            "src/runtime/tooltips.ts",
            "src/runtime/unchanged.ts",
            "src/runtime/value_icons.ts",
            "src/runtime/zones.ts",
            "src/spec.ts",
            "src/visual.ts"
        ]),
        "{packed}"
    );
    let e = s
        .execute(
            "visual.scaffold",
            &json!({"folder": dir.join("x"), "name": "x", "template": "spec", "data_roles": ["a:Grouping"]}),
        )
        .unwrap_err();
    assert!(e.contains("own data roles"), "{e}");
    let e = s
        .execute(
            "visual.scaffold",
            &json!({"folder": dir.join("y"), "name": "y", "template": "pie"}),
        )
        .unwrap_err();
    assert!(e.contains("template"), "{e}");
}

/// G1267: a table whose values were put in another order, made a drawing, lists the same columns in the session
/// as in the file saved from it.
#[test]
fn a_reordered_table_made_a_drawing_reads_back_in_its_order() {
    let dir = TempDir::new("spec-reordered");
    let path = dir.join("Shop.pbip");
    let mut s = session();
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "format": "pbip-tmsl"}),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let fields = json!([{"role": "Values", "field": "T[K]"}, {"role": "Values", "field": "Sum(T[V])"},
                        {"role": "Values", "field": "[Total]"}]);
    let added = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    );
    let v = added["visual"].clone();
    let shown = |s: &Session| {
        let all = s.snapshot()["report"]["pages"][0]["visuals"].clone();
        let one = all
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == v)
            .unwrap()
            .clone();
        (one["fields"].clone(), one["data"]["columns"].clone())
    };
    // (seen at each step, as in a window)
    shown(&s);
    run(&mut s, "file.save", json!({}));
    run(
        &mut s,
        "visual.move_field",
        json!({"page": page, "visual": v, "role": "Values", "index": 1, "to_index": 0}),
    );
    shown(&s);
    run(&mut s, "file.save", json!({}));
    let spec = json!({"marks": [{"type": "bar", "y": "value"}]});
    run(
        &mut s,
        "visual.set_spec",
        json!({"page": page, "visual": v, "spec": spec}),
    );
    run(&mut s, "file.save", json!({}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert_eq!(shown(&s), shown(&again));
}

/// The fields of a visual are listed role by role as soon as it is made, as the file gives them back, whatever
/// the order they are given in: a new chart, and a table made one of BIcraft's visuals.
#[test]
fn fields_given_out_of_their_roles_read_back_in_the_same_order() {
    let dir = TempDir::new("roles-reordered");
    let path = dir.join("Shop.pbip");
    let mut s = session();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let given = |a: &str, b: &str| json!([{"role": a, "field": "Sum(T[V])"}, {"role": b, "field": "T[K]"}, {"role": a, "field": "[Total]"}]);
    let mut add = |ty: &str, fields: Value| {
        let p = json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
        run(&mut s, "visual.add", p)["visual"].clone()
    };
    add("clusteredColumnChart", given("Y", "Category"));
    let table = add("tableEx", given("Values", "Values"));
    run(
        &mut s,
        "visual.set_bicraft_visual",
        json!({"page": page, "visual": table, "kind": "dumbbell"}),
    );
    // (by name: a page's folders have no order)
    let bindings = |s: &Session| -> BTreeMap<String, Vec<(String, String)>> {
        let page = &s.report.as_ref().unwrap().pages[0];
        let of = |v: &bicraft_report::Visual| {
            let fields = v.fields.iter();
            let fields = fields.map(|b| (b.role.clone(), format!("{:?}", b.field)));
            (v.name.clone(), fields.collect())
        };
        page.visuals.iter().map(of).collect()
    };
    assert!(bindings(&s).values().all(|f| f.len() == 3), "{:?}", bindings(&s));
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert_eq!(bindings(&s), bindings(&again));
}

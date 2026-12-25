//! What a chart draws when room or data run short (G146): labels over one another, values that
//! vanish, legends that do not fit, plots left empty. Each test failed before the change it guards.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

const W: f32 = 300.0;

/// Visual `t` of `w` × `h` px, its category column and `y` measures over `rows`.
fn chart(t: &str, (w, h): (f32, f32), y: &[&str], rows: Value, format: Value) -> Value {
    let mut cols = vec![json!({"name": "K", "role": "Category", "kind": "column", "data_type": "string"})];
    cols.extend(
        y.iter()
            .map(|n| json!({"name": n, "role": if *n == "Rate" { "Y2" } else { "Y" }, "kind": "measure"})),
    );
    visual(t, (w, h), Value::Array(cols), rows, format)
}

/// The same with a legend column between them, one measure.
fn legend_chart(t: &str, size: (f32, f32), rows: Value, format: Value) -> Value {
    let cols = json!([{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "V", "role": "Y", "kind": "measure"}]);
    visual(t, size, cols, rows, format)
}

fn visual(t: &str, (w, h): (f32, f32), cols: Value, rows: Value, format: Value) -> Value {
    json!({"name": "v", "type": t, "x": 0, "y": 0, "width": w, "height": h, "format": format,
           "data": {"status": "ok", "columns": cols, "rows": rows}})
}

fn draw(v: Value) -> PageImage {
    draw_under(v, Value::Null)
}

fn draw_under(v: Value, theme: Value) -> PageImage {
    draw_at(v, theme, true, &[])
}

/// Drawn for a reader (`hits`) or a file, from the scroll positions `scroll`.
fn draw_at(v: Value, theme: Value, hits: bool, scroll: &[(String, usize)]) -> PageImage {
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": theme, "pages": [{"name": "p", "width": 640, "height": 480, "visuals": [v]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits,
        scroll: scroll.iter().cloned().collect(),
        ..RenderOptions::default()
    };
    let assets = HashMap::<String, Vec<u8>>::new();
    render_page(&snap, 0, &assets, &FontBook::bundled_only(), &o).unwrap()
}

fn has(img: &PageImage, t: &str) -> bool {
    img.texts.iter().any(|r| r.text == t)
}

fn said(img: &PageImage) -> Vec<&str> {
    img.texts.iter().map(|r| r.text.as_str()).collect()
}

/// The pairs of upright texts whose letters run into each other.
fn over(img: &PageImage) -> Vec<(String, String)> {
    let t: Vec<_> = img
        .texts
        .iter()
        .filter(|r| r.rotate == 0.0 && !r.text.is_empty())
        .collect();
    let mut out = Vec::new();
    for (i, a) in t.iter().enumerate() {
        for b in t.iter().skip(i + 1) {
            let x = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let y = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            if x > 1.5 && y > 0.45 * a.h.min(b.h) {
                out.push((a.text.clone(), b.text.clone()));
            }
        }
    }
    out
}

/// The data points drawn (their shapes in the hit map).
fn marks(img: &PageImage) -> Vec<(f32, f32, f32, f32)> {
    img.hits
        .iter()
        .filter(|h| h.action_for(false).is_some_and(|a| a["point"].is_array()))
        .map(|h| h.shape.bounds())
        .collect()
}

fn names(n: usize) -> Vec<String> {
    (0..n)
        .map(|i| format!("Name {} of a rather long item", char::from(b'A' + i as u8)))
        .collect()
}

#[test]
fn data_labels_never_run_into_one_another() {
    let rows: Vec<Value> = (0..9)
        .map(|i| {
            let v = 23_000.0 + 900.0 * f64::from(i % 3);
            json!([format!("k{i}"), v, v + 400.0])
        })
        .collect();
    let labels = json!({"labels": {"show": true}});
    for (t, second) in [("lineChart", "B"), ("lineClusteredColumnComboChart", "Rate")] {
        let img = draw(chart(t, (W, 220.0), &["A", second], json!(rows), labels.clone()));
        assert!(img.texts.iter().filter(|r| r.text.ends_with('K')).count() > 6);
        assert_eq!(over(&img), [], "{t}");
    }
}

#[test]
fn a_negative_label_too_wide_for_its_bar_stays_whole() {
    let rows = json!([
        ["a", 420],
        ["b", -310],
        ["c", 0],
        ["d", 150],
        ["e", -95],
        ["f", 60],
        ["g", 80]
    ]);
    for t in ["clusteredColumnChart", "clusteredBarChart"] {
        let img = draw(chart(
            t,
            (W, 200.0),
            &["V"],
            rows.clone(),
            json!({"labels": {"show": true}}),
        ));
        assert!(has(&img, "-310"), "{t}: {:?}", said(&img));
        assert!(!has(&img, "…"), "{t}");
        assert_eq!(over(&img), [], "{t}");
    }
}

#[test]
fn negative_shares_of_a_100_percent_chart_are_drawn() {
    let img = draw(chart(
        "hundredPercentStackedColumnChart",
        (W, 220.0),
        &["A", "B"],
        json!([["a", 30, -10], ["b", -20, -20]]),
        json!({}),
    ));
    // every share has its height, a quarter of the column at least
    let m = marks(&img);
    assert_eq!(m.len(), 4);
    assert!(m.iter().all(|b| b.3 > 10.0), "{m:?}");
    assert!(has(&img, "-100%"), "{:?}", said(&img));
}

#[test]
fn a_waterfall_draws_its_data_labels() {
    let rows = json!([["a", 1200], ["b", -300], ["c", -15]]);
    let on = json!({"labels": {"show": true}});
    let img = draw(chart("waterfallChart", (W, 260.0), &["V"], rows.clone(), on));
    // each change in its own unit, and the total
    for t in ["1.2K", "-300", "-15", "885"] {
        assert!(has(&img, t), "{t}: {:?}", said(&img));
    }
    assert_eq!(over(&img), []);
    let off = draw(chart("waterfallChart", (W, 260.0), &["V"], rows, json!({})));
    assert!(!has(&off, "-300"));
}

/// Thirteen series: the last one was left out of the stack, without a word.
#[test]
fn a_stack_of_more_than_twelve_series_draws_them_all() {
    let rows: Vec<Value> = (0..20).map(|i| json!(["a", format!("s{i:02}"), 10])).collect();
    let img = draw(legend_chart("columnChart", (W, 400.0), json!(rows), json!({})));
    assert_eq!(marks(&img).len(), 20);
}

#[test]
fn a_scatter_colours_a_thirteenth_series_as_itself() {
    let cols = json!([{"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "X", "role": "X", "kind": "measure"}, {"name": "Y", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..13).map(|i| json!([format!("s{i:02}"), i, i])).collect();
    let img = draw(visual(
        "scatterChart",
        (400.0, 300.0),
        cols,
        json!(rows),
        json!({"legend": {"show": false}}),
    ));
    let png = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let m = marks(&img);
    let at = |i: usize| {
        let b = m[i];
        png.pixel((b.0 + b.2 / 2.0) as u32, (b.1 + b.3 / 2.0) as u32)
            .unwrap()
    };
    assert_ne!(at(0), at(12));
}

#[test]
fn scatter_names_are_drawn_apart_inside_the_plot() {
    let cols = json!([{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "X", "role": "X", "kind": "measure"}, {"name": "Y", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = names(8)
        .iter()
        .enumerate()
        .map(|(i, n)| json!([n, 100 + i, 100 + i]))
        .collect();
    let img = draw(visual(
        "scatterChart",
        (W, 220.0),
        cols,
        json!(rows),
        json!({"scatter": {"category_labels": {"show": true}}}),
    ));
    let shown: Vec<_> = img.texts.iter().filter(|r| r.text.starts_with("Name")).collect();
    assert!(shown.len() > 2, "{:?}", said(&img));
    assert_eq!(over(&img), []);
    // never over the value axis
    let axis = marks(&img).iter().map(|b| b.0).fold(f32::MAX, f32::min);
    assert!(shown.iter().all(|r| r.x >= axis - 1.0 && r.x + r.w <= W));
}

#[test]
fn a_legend_says_how_many_entries_it_leaves_out_and_names_them() {
    let all = names(12);
    let rows: Vec<Value> = all.iter().map(|n| json!(["a", n, 10])).collect();
    for pos in ["top", "bottom", "right", "left"] {
        let f = json!({"legend": {"show": true, "position": pos}});
        let img = draw(legend_chart("columnChart", (W, 200.0), json!(rows), f));
        let drawn = img.texts.iter().filter(|r| r.text.starts_with("Name")).count();
        let mark = format!("+{}", all.len() - drawn);
        assert!(drawn > 0 && has(&img, &mark), "{pos}: {:?}", said(&img));
        // the mark's tooltip names the last entry
        let named = img.hits.iter().any(|h| h.tip.iter().any(|t| t.1 == all[11]));
        assert!(named, "{pos}");
    }
    // a legend that fits has no mark
    let two = draw(legend_chart(
        "columnChart",
        (W, 200.0),
        json!([["a", "x", 1], ["a", "y", 2]]),
        json!({}),
    ));
    assert!(!said(&two).iter().any(|t| t.starts_with('+')));
}

#[test]
fn small_multiples_draw_their_legend_once_and_keep_each_series_colour() {
    let cols = json!([{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "P", "role": "Rows", "kind": "column", "data_type": "string"},
                      {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "V", "role": "Y", "kind": "measure"}]);
    // the second panel lacks the first series
    let rows = json!([
        ["a", "p1", "red", 5],
        ["a", "p1", "sea", 5],
        ["a", "p2", "sea", 5]
    ]);
    let img = draw(visual(
        "columnChart",
        (500.0, 300.0),
        cols,
        rows,
        json!({"small_multiples": {"column": 1, "rows": 1, "columns": 2}}),
    ));
    for t in ["red", "sea"] {
        assert_eq!(said(&img).iter().filter(|s| **s == t).count(), 1, "{t}");
    }
    let png = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let colour_of = |panel: &str| {
        let h = img
            .hits
            .iter()
            .find(|h| h.tip.iter().any(|t| t.1 == "sea") && h.tip.iter().any(|t| t.1 == panel))
            .or_else(|| {
                let of_sea: Vec<_> = img
                    .hits
                    .iter()
                    .filter(|h| h.tip.iter().any(|t| t.1 == "sea"))
                    .collect();
                of_sea.get(usize::from(panel == "p2")).copied()
            })
            .unwrap();
        let b = h.shape.bounds();
        png.pixel((b.0 + b.2 / 2.0) as u32, (b.1 + b.3 / 2.0) as u32)
            .unwrap()
    };
    assert_eq!(colour_of("p1"), colour_of("p2"));
}

/// A chart too low or too narrow for its axes gives them up rather than draw nothing.
#[test]
fn a_small_chart_still_draws_its_data() {
    let rows = json!([["January", 5], ["February", 9], ["March", 7]]);
    let axes = json!({"title": {"show": false}, "x_axis": {"title": true}, "y_axis": {"title": true}});
    for t in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineChart",
        "areaChart",
        "waterfallChart",
        "ribbonChart",
    ] {
        for size in [(200.0, 54.0), (60.0, 200.0)] {
            let img = draw(chart(t, size, &["V"], rows.clone(), axes.clone()));
            assert!(!marks(&img).is_empty(), "{t} {size:?}: {:?}", said(&img));
        }
    }
}

#[test]
fn a_kpi_writes_the_sign_before_the_currency() {
    let col = fmt::ColFmt {
        fmt: "$#,0.00".into(),
        ..fmt::ColFmt::default()
    };
    let loc = fmt::Locale::new("en-US");
    let t = fmt::fmt_kpi(-1_234_567.0, Some(&col), &loc, None, None);
    assert!(t.starts_with("-$1.23"), "{t}");
}

#[test]
fn a_gauge_tells_no_value_from_zero_and_its_target_from_its_end() {
    let gauge = |v: Value, g: Value| {
        let cols = json!([{"name": "V", "role": "Y", "kind": "measure", "format_string": "0.0%"}]);
        draw(visual(
            "gauge",
            (W, 140.0),
            cols,
            json!([[v]]),
            json!({"gauge": g}),
        ))
    };
    let blank = gauge(Value::Null, json!({}));
    assert!(has(&blank, "(Blank)"), "{:?}", said(&blank));
    assert!(!has(&gauge(json!(0), json!({})), "(Blank)"));
    let end = gauge(json!(0.5), json!({"min": 0, "max": 1, "target": 1}));
    assert!(has(&end, "100.0%"), "{:?}", said(&end));
    assert_eq!(over(&end), []);
}

#[test]
fn a_funnel_of_thin_stages_keeps_its_values() {
    let rows: Vec<Value> = (0..9).map(|i| json!([format!("s{i}"), 90 - i])).collect();
    let img = draw(chart("funnel", (W, 160.0), &["V"], json!(rows), json!({})));
    assert!(has(&img, "90") && has(&img, "82"), "{:?}", said(&img));
}

#[test]
fn a_multi_row_cards_title_stops_before_the_scroll_bar() {
    let cols = json!([{"name": "K", "role": "Values", "kind": "column", "data_type": "string"},
                      {"name": "V", "role": "Values", "kind": "measure"}]);
    let rows: Vec<Value> = names(9).iter().map(|n| json!([n, 1])).collect();
    let v = visual("multiRowCard", (150.0, 160.0), cols, json!(rows), json!({}));
    let img = draw_under(v, json!({"fluent2": true}));
    let bar = img.hits.iter().find(|h| {
        h.action_for(false).is_none()
            && matches!(&h.action, hits::HitAction::Menu(m) if m["kind"] == "scroll_view")
    });
    let bar = bar.unwrap().shape.bounds().0;
    let title = img.texts.iter().find(|r| r.text.starts_with("Name")).unwrap();
    assert!(title.x + title.w <= bar, "{title:?} {bar}");
}

#[test]
fn a_visual_too_low_for_its_subtitle_leaves_it_out() {
    let of = |h: f32| {
        let f = json!({"title": {"show": true}, "subtitle": {"show": true, "text": "Under it"}});
        let mut v = chart("lineChart", (W, h), &["V"], json!([["a", 1], ["b", 2]]), f);
        v["title"] = json!("Heading");
        draw(v)
    };
    assert!(has(&of(200.0), "Under it"));
    let low = of(34.0);
    assert!(has(&low, "Heading") && !has(&low, "Under it"), "{:?}", said(&low));
}

#[test]
fn a_lines_long_end_label_is_cut_to_its_room() {
    let name = "The first of the lines with a very long name indeed";
    let img = draw(chart(
        "lineChart",
        (W, 200.0),
        &[name],
        json!([["a", 1], ["b", 2]]),
        json!({"end_labels": {"show": true}, "y_axis": {"title": false}}),
    ));
    let end = img
        .texts
        .iter()
        .find(|r| r.text.starts_with("The first"))
        .unwrap();
    assert!(end.x + end.w <= W, "{end:?}");
}

#[test]
fn a_ribbon_charts_label_lies_on_its_segment() {
    let rows: Vec<Value> = (0..4).map(|i| json!([format!("k{i}"), 1010 + i])).collect();
    let labels = json!({"data_labels": true});
    // on columns as wide as its label or wider the label is drawn, on narrower ones it is not
    let of = |w: f32| {
        draw(chart(
            "ribbonChart",
            (w, 220.0),
            &["V"],
            json!(rows),
            labels.clone(),
        ))
    };
    for w in (60..600).step_by(20).map(|w| w as f32) {
        let img = of(w);
        let column = marks(&img).iter().map(|b| b.2).fold(0.0, f32::max);
        let label = img
            .texts
            .iter()
            .filter(|r| r.text.starts_with('1'))
            .map(|r| r.w)
            .next();
        assert!(label.is_none_or(|l| l <= column + 0.5), "{w}: {label:?} {column}");
    }
    let wide = of(600.0);
    assert!(
        said(&wide).iter().any(|t| t.starts_with('1')),
        "{:?}",
        said(&wide)
    );
}

#[test]
fn a_scatters_axis_turned_off_draws_no_labels() {
    let cols = json!([{"name": "X", "role": "X", "kind": "measure"},
                      {"name": "Y", "role": "Y", "kind": "measure"}]);
    let of = |show: bool| {
        let f = json!({"title": {"show": false}, "x_axis": {"show": show}, "y_axis": {"show": show}});
        let rows = json!([[10, 10], [20, 20]]);
        draw(visual("scatterChart", (W, 200.0), cols.clone(), rows, f))
            .texts
            .len()
    };
    assert!(of(true) > 3);
    assert_eq!(of(false), 0);
}

#[test]
fn upright_names_closer_than_their_height_are_thinned() {
    let rows: Vec<Value> = names(16).iter().map(|n| json!([n, 5])).collect();
    let img = draw(chart(
        "waterfallChart",
        (150.0, 300.0),
        &["V"],
        json!(rows),
        json!({}),
    ));
    let turned: Vec<_> = img.texts.iter().filter(|r| r.rotate != 0.0).collect();
    let mut x: Vec<f32> = turned.iter().map(|r| r.x).collect();
    x.sort_by(f32::total_cmp);
    assert!(x.len() > 2);
    assert!(x.windows(2).all(|p| p[1] - p[0] >= turned[0].size * 0.9), "{x:?}");
}

/// The scroll bars of `unit` (`scroll_view` regions).
fn bars(img: &PageImage, unit: &str) -> Vec<Value> {
    img.hits
        .iter()
        .filter_map(|h| match &h.action {
            hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && m["unit"] == unit => Some(m.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_legend_scrolls_to_its_last_entry_and_a_file_counts_those_out_of_view() {
    let all = names(12);
    let rows: Vec<Value> = all.iter().map(|n| json!(["a", n, 10])).collect();
    let key = hits::legend_key("v");
    for pos in ["top", "bottom", "right", "left"] {
        let f = json!({"legend": {"show": true, "position": pos}});
        let v = legend_chart("columnChart", (W, 200.0), json!(rows), f);
        let shown = |img: &PageImage| img.texts.iter().filter(|r| r.text.starts_with("Name")).count();
        let bar = bars(&draw(v.clone()), "entries").pop().unwrap_or_default();
        assert_eq!(bar["key"], json!(key), "{pos}: {bar}");
        let last = bar["last"].as_u64().unwrap() as usize;
        // past its end, the legend stays on its last entry
        for want in [last, 999] {
            let end = draw_at(v.clone(), Value::Null, true, &[(key.clone(), want)]);
            assert_eq!(bars(&end, "entries")[0]["first"], json!(last), "{pos}");
            assert!(
                end.texts.iter().any(|r| r.text.starts_with("Name L")),
                "{pos}: {:?}",
                said(&end)
            );
            assert!(!end.texts.iter().any(|r| r.text.starts_with("Name A")), "{pos}");
        }
        // a file has no bar; it says how many entries it lacks, wherever the reader was
        for at in [0, last] {
            let file = draw_at(v.clone(), Value::Null, false, &[(key.clone(), at)]);
            let mark = format!("+{}", all.len() - shown(&file));
            assert!(has(&file, &mark), "{pos}: {:?}", said(&file));
        }
    }
}

#[test]
fn parts_of_a_whole_say_how_many_negative_values_they_leave_out() {
    let rows = json!([["a", 40], ["b", -5], ["c", 30], ["d", -2], ["e", 0]]);
    let line = "Negative values not drawn: 2";
    for t in ["pieChart", "donutChart", "funnel", "treemap"] {
        let img = draw(chart(t, (W, 220.0), &["V"], rows.clone(), json!({})));
        assert!(has(&img, line), "{t}: {:?}", said(&img));
        assert_eq!(
            img.visuals[0].note.as_deref(),
            Some("negative values not drawn: 2"),
            "{t}"
        );
        assert_eq!(over(&img), [], "{t}");
        let none = draw(chart(
            t,
            (W, 220.0),
            &["V"],
            json!([["a", 4], ["b", 5]]),
            json!({}),
        ));
        assert!(!said(&none).iter().any(|t| t.starts_with("Negative")), "{t}");
    }
    // nothing but negative values: the words say why the visual is empty
    let img = draw(chart(
        "pieChart",
        (W, 220.0),
        &["V"],
        json!([["a", -4], ["b", -5]]),
        json!({}),
    ));
    assert!(has(&img, line), "{:?}", said(&img));
}

#[test]
fn a_negative_funnel_stage_has_its_name_and_value_but_no_bar() {
    let rows = json!([["a", 40], ["b", -20], ["c", 30]]);
    let img = draw(chart("funnel", (W, 220.0), &["V"], rows, json!({})));
    assert_eq!(marks(&img).len(), 2);
    assert!(has(&img, "b") && has(&img, "-20"), "{:?}", said(&img));
}

#[test]
fn a_funnel_of_many_stages_scrolls_with_every_name_apart() {
    let rows: Vec<Value> = (0..90)
        .map(|i| json!([format!("stage {i:02}"), 900 - i]))
        .collect();
    let v = chart("funnel", (W, 220.0), &["V"], json!(rows), json!({}));
    let img = draw(v.clone());
    assert_eq!(over(&img), []);
    assert!(
        has(&img, "stage 00") && !has(&img, "stage 89"),
        "{:?}",
        said(&img)
    );
    let bar = bars(&img, "categories").pop().unwrap_or_default();
    assert_eq!(bar["count"], json!(90), "{bar}");
    let end = draw_at(v, Value::Null, true, &[("v".into(), 999)]);
    assert!(has(&end, "stage 89") && has(&end, "811"), "{:?}", said(&end));
    assert_eq!(over(&end), []);
}

/// A Marimekko, a dumbbell or a Spec visual whose legend has long names, `w` px wide.
fn own_visual(kind: &str, w: f32, options: Value) -> Value {
    let cols = |second: &str, third: &str| {
        json!([{"name": "K", "role": "category", "kind": "column", "data_type": "string"},
               {"name": "The start of a rather long name", "role": second, "kind": if second == "series" { "column" } else { "measure" }},
               {"name": "The end of a rather long name", "role": third, "kind": "measure"}])
    };
    let size = (w, 200.0);
    let mut v = match kind {
        "mekko" => {
            let rows: Vec<Value> = names(12).iter().map(|n| json!(["a", n, 10])).collect();
            visual("own", size, cols("series", "value"), json!(rows), json!({}))
        }
        "dumbbell" => visual("own", size, cols("start", "end"), json!([["a", 1, 5]]), json!({})),
        _ => {
            let rows: Vec<Value> = names(12).iter().map(|n| json!([n, 10])).collect();
            let c = json!([{"name": "K", "role": "category", "kind": "column", "data_type": "string"},
                           {"name": "V", "role": "values", "kind": "measure"}]);
            visual("own", size, c, json!(rows), json!({}))
        }
    };
    match kind {
        "mekko" => v["chart_pack"] = json!({"kind": kind, "options": options}),
        "dumbbell" => v["bicraft_visual"] = json!({"kind": kind, "options": {"style": options}}),
        _ => {
            v["spec"] = json!({"version": 1, "style": options, "marks": [
                {"type": "bar", "y": "value", "color": {"field": "category"}}]});
        }
    }
    v
}

#[test]
fn the_legends_of_bicrafts_own_visuals_scroll_and_a_file_counts_the_entries_out_of_view() {
    let key = hits::legend_key("v");
    for (kind, n, first, end) in [
        ("mekko", 12, "Name A", "Name L"),
        ("spec", 12, "Name A", "Name L"),
        ("dumbbell", 2, "The start", "The end"),
    ] {
        for rtl in [false, true] {
            let options = match (rtl, kind) {
                (false, _) => json!({}),
                (true, "mekko") => json!({"styleDirection": "rtl"}),
                (true, _) => json!({"direction": "rtl"}),
            };
            let at = |hits: bool, first: usize| {
                let v = own_visual(kind, W, options.clone());
                draw_at(v, Value::Null, hits, &[(key.clone(), first)])
            };
            let what = format!("{kind} {rtl}");
            // the legend's row: names under it (categories, bars) are not its entries
            let shows = |img: &PageImage, t: &str| {
                img.texts
                    .iter()
                    .any(|r| r.y < 30.0 && r.rotate == 0.0 && r.text.starts_with(t))
            };
            let img = at(true, 0);
            assert_eq!(
                img.visuals[0].status, "drawn",
                "{what}: {:?}",
                img.visuals[0].note
            );
            let bar = bars(&img, "entries").pop().unwrap_or_default();
            assert_eq!(bar["key"], json!(key), "{what}: {:?}", said(&img));
            assert_eq!(bar["count"], json!(n), "{what}");
            assert_eq!(bar["reversed"].as_bool().unwrap_or(false), rtl, "{what}");
            assert!(
                shows(&img, first) && !shows(&img, end),
                "{what}: {:?}",
                said(&img)
            );
            // past its end, the legend stays on its last entries
            let last = at(true, 999);
            assert!(
                shows(&last, end) && !shows(&last, first),
                "{what}: {:?}",
                said(&last)
            );
            let moved = &bars(&last, "entries")[0];
            assert_eq!(moved["first"], bar["last"], "{what}");
            // from right to left the thumb leaves the right end
            let to_right = moved["thumb_at"].as_f64() > bar["thumb_at"].as_f64();
            assert_eq!(to_right, !rtl, "{what}");
            // a file has no bar; it counts the entries it lacks, wherever the reader was
            for from in [0, 999] {
                let file = at(false, from);
                let shown = bars(&at(true, from), "entries")[0]["shown"].as_u64().unwrap();
                assert!(
                    has(&file, &format!("+{}", n - shown)),
                    "{what}: {:?}",
                    said(&file)
                );
            }
        }
        // with the room for every entry, no bar and no mark
        let wide = draw(own_visual(kind, 3000.0, json!({})));
        assert_eq!(bars(&wide, "entries"), Vec::<Value>::new(), "{kind}");
        assert!(!said(&wide).iter().any(|t| t.starts_with('+')), "{kind}");
    }
}

#[test]
fn small_multiples_draw_every_category_rather_than_a_scroll_bar_no_one_can_use() {
    let cols = json!([{"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "P", "role": "Rows", "kind": "column", "data_type": "string"},
                      {"name": "V", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..4)
        .flat_map(|p| (0..12).map(move |i| json!([format!("k{i:02}"), format!("p{p}"), 5 + i])))
        .collect();
    for t in ["clusteredBarChart", "clusteredColumnChart", "barChart"] {
        let v = visual(
            t,
            (W, 220.0),
            cols.clone(),
            json!(rows),
            json!({"small_multiples": {"column": 1, "rows": 2, "columns": 2}}),
        );
        let img = draw(v);
        assert_eq!(marks_tipped(&img), rows.len(), "{t}");
    }
}

/// The marks drawn, selectable or not (a panel's).
fn marks_tipped(img: &PageImage) -> usize {
    img.hits.iter().filter(|h| h.tip.len() > 1).count()
}

#[test]
fn a_narrow_ribbon_chart_keeps_its_first_category_name() {
    let rows = json!([
        ["Northern", "x", 10],
        ["Northern", "y", 30],
        ["Southern", "x", 40],
        ["Southern", "y", 20],
        ["Western", "x", 15],
        ["Western", "y", 25]
    ]);
    for w in [70.0, 90.0, 140.0] {
        let f = json!({"legend": {"show": false}});
        let img = draw(legend_chart("ribbonChart", (w, 220.0), rows.clone(), f));
        let name = img.texts.iter().find(|r| r.text == "Northern");
        let name = name.unwrap_or_else(|| panic!("{w}: {:?}", said(&img)));
        assert!(name.x >= -0.5, "{w}: {name:?}");
    }
}

/// The share of the whole a pie's label writes counts every category, and the legend, the treemap's
/// tiles and the ribbon's columns leave none out without a word.
#[test]
fn parts_of_a_whole_count_every_category() {
    let rows: Vec<Value> = (0..100).map(|i| json!([format!("k{i:03}"), 10])).collect();
    let f = json!({"legend": {"show": false}, "labels": {"show": true, "label_style": "Percent of total"}});
    for t in ["pieChart", "donutChart", "treemap"] {
        let img = draw(chart(t, (600.0, 460.0), &["V"], json!(rows), f.clone()));
        assert_eq!(marks_tipped(&img), rows.len(), "{t}");
        let shares: Vec<&str> = said(&img).into_iter().filter(|s| s.contains('%')).collect();
        if t == "pieChart" {
            assert!(
                !shares.is_empty() && shares.iter().all(|s| *s == "1.00%"),
                "{shares:?}"
            );
        }
    }
    let by: Vec<Value> = rows
        .iter()
        .flat_map(|r| ["x", "y"].map(|s| json!([r[0], s, 10])))
        .collect();
    let img = draw(legend_chart("ribbonChart", (600.0, 300.0), json!(by), json!({})));
    assert_eq!(marks_tipped(&img), by.len());
}

/// A KPI's value is the last of its trend axis, however long: a year of days has 365.
#[test]
fn a_kpi_shows_the_last_value_of_a_long_trend() {
    let rows: Vec<Value> = (0..365).map(|i| json!([format!("d{i:03}"), 1000 + i])).collect();
    let mut v = chart("kpi", (W, 200.0), &["V"], json!(rows), json!({}));
    v["data"]["columns"][0]["role"] = json!("TrendLine");
    v["data"]["columns"][1]["role"] = json!("Indicator");
    v["data"]["columns"][1]["format_string"] = json!("0");
    let img = draw(v);
    assert!(has(&img, "1364"), "{:?}", said(&img));
}

/// The rows of the pixels drawn in magenta.
fn magenta(img: &PageImage) -> Vec<u32> {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let w = pm.width();
    let of = |(i, p): (usize, &tiny_skia::PremultipliedColorU8)| {
        (p.red() > 200 && p.green() < 90 && p.blue() > 200).then(|| i as u32 / w)
    };
    pm.pixels().iter().enumerate().filter_map(of).collect()
}

/// Every series of a legend has its trend line, as it has its columns.
#[test]
fn every_series_has_its_trend_line() {
    let rows: Vec<Value> = (0..3)
        .flat_map(|k| (0..20).map(move |s| json!([format!("k{k}"), format!("s{s:02}"), 10 * (s + 1) + k])))
        .collect();
    let drawn = |series: std::ops::Range<usize>| {
        let rows: Vec<&Value> = rows
            .iter()
            .filter(|r| series.contains(&r[1].as_str().unwrap()[1..].parse().unwrap()))
            .collect();
        let f = json!({"legend": {"show": false}, "y_axis": {"min": 0, "max": 220},
            "reference_lines": [{"kind": "trend", "color": "#FF00FF", "style": "solid", "width": 2}]});
        let img = draw(legend_chart("lineChart", (W, 300.0), json!(rows), f));
        magenta(&img).len()
    };
    let (all, first, rest) = (drawn(0..20), drawn(0..12), drawn(12..20));
    assert!(rest > 0 && all > first + rest / 2, "{all} {first} {rest}");
}

/// A map's legend names every value, and a bubble never takes another value's colour because the
/// legend stopped before it.
#[test]
fn a_maps_legend_has_every_value() {
    let rows: Vec<Value> = (0..15)
        .map(|i| json!([10 + i, 2 * i, format!("v{i:02}"), 5]))
        .collect();
    let col = |n: &str, role: &str, kind: &str| json!({"name": n, "role": role, "kind": kind, "data_type": if kind == "column" { "string" } else { "double" }});
    let cols = json!([
        col("Lat", "Y", "measure"),
        col("Lon", "X", "measure"),
        col("S", "Series", "column"),
        col("N", "Size", "measure")
    ]);
    let v = visual(
        "map",
        (600.0, 460.0),
        cols,
        json!(rows),
        json!({"legend": {"show": true, "position": "right"}}),
    );
    let img = draw(v);
    assert!(has(&img, "v12") && has(&img, "v14"), "{:?}", said(&img));
}

/// The rows read as words from a table scrolled down have their own dynamic formats, not those of the
/// first rows.
#[test]
fn a_scrolled_tables_words_keep_each_rows_format() {
    let cols = json!([{"name": "K", "role": "Values", "kind": "column", "data_type": "string"},
                      {"name": "V", "role": "Values", "kind": "measure", "data_type": "double"}]);
    let mut v = visual(
        "tableEx",
        (W, 200.0),
        cols,
        json!([["a", 1], ["b", 2], ["c", 3]]),
        json!({}),
    );
    v["data"]["formats"] = json!({"texts": ["0 \"kg\"", "0 \"m\"", "0 \"s\""], "columns": [{"c": 1, "rows": [0, 1, 2], "total": 0}]});
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p", "width": 640, "height": 480, "visuals": [v]}]}});
    let at = |from: usize| {
        let w = crate::words::Window { from, data: None };
        let windows = HashMap::from([("v".to_string(), w)]);
        let t = crate::words::text_tables(&snap, 0, &FontBook::bundled_only(), None, 2, &windows);
        t["v"].rows.iter().map(|r| r[1].clone()).collect::<Vec<_>>()
    };
    assert_eq!(at(0), ["1 kg", "2 m"]);
    assert_eq!(at(1), ["2 m", "3 s"]);
}

/// A percentile of 1 is the first percentile (the engine writes 0 to 100), not the largest value.
#[test]
fn the_first_percentile_is_near_the_smallest_value() {
    let f = json!({"y_axis": {"min": 0, "max": 100},
        "reference_lines": [{"kind": "percentile", "percentile": 1, "column": 1, "color": "#FF00FF", "style": "solid", "width": 3, "transparency": 0}]});
    let rows = json!([["a", 10], ["b", 50], ["c", 90]]);
    let img = draw(chart("lineChart", (W, 300.0), &["V"], rows, f));
    let lines = magenta(&img);
    assert!(!lines.is_empty());
    assert!(
        lines.iter().all(|y| *y > 150),
        "at the bottom of the plot: {lines:?}"
    );
}

/// A waterfall's total adds up every category, not the first ones.
#[test]
fn a_waterfalls_total_is_of_every_category() {
    let rows: Vec<Value> = (0..100).map(|i| json!([format!("k{i:03}"), 10])).collect();
    let f = json!({"legend": {"show": false}, "labels": {"show": true, "display_units": 1}});
    let img = draw(chart("waterfallChart", (600.0, 300.0), &["V"], json!(rows), f));
    assert!(has(&img, "1,000"), "{:?}", said(&img));
}

/// A setting names its field by the place it has in the data, hidden fields (a visual calculation's
/// inputs) counted: the colour and the line of a measure after a hidden one are that measure's.
#[test]
fn a_fields_settings_follow_it_past_a_hidden_one() {
    let mut v = chart(
        "clusteredColumnChart",
        (W, 300.0),
        &["In", "A", "B"],
        json!([["a", 7, 20, 90]]),
        json!({
        "legend": {"show": false},
        "series_colors": [{"column": 2, "color": "#FF00FF"}],
        "reference_lines": [{"kind": "max", "column": 3, "color": "#00FF00", "style": "solid", "width": 3, "transparency": 0}]}),
    );
    v["data"]["columns"][1]["hidden"] = json!(true);
    let img = draw(v);
    let (top, bottom) = {
        let l = magenta(&img);
        (l.iter().min().copied().unwrap(), l.iter().max().copied().unwrap())
    };
    // A is the lower column, 20 of 90
    assert!(bottom - top < 100, "{top} {bottom}");
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let green = pm
        .pixels()
        .iter()
        .position(|p| p.green() > 240 && p.red() < 60 && p.blue() < 60);
    let y = green.unwrap() as u32 / pm.width();
    assert!(y + 40 < top, "the line is at 90: {y} {top}");
}

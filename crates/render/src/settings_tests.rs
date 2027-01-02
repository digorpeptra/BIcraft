//! Settings of Power BI's own visuals that a report holds, each drawn as it is set: the colour and size of a
//! text, a value of a legend told apart from the others, a position, an angle.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::canvas::{Rgb, TextRun};
use crate::fonts::FontBook;
use crate::{PageImage, RenderOptions, render_page};

/// A page of one visual 480 x 300 of this type, with these fields and rows, this format.
fn page(kind: &str, fields: &[(&str, &str)], rows: Value, format: Value) -> Value {
    let columns: Vec<Value> = fields
        .iter()
        .map(|(name, role)| {
            let number = matches!(*role, "Y" | "Values" | "X" | "Size" | "Indicator" | "Goal" | "Y2");
            let kind = if number { "measure" } else { "column" };
            let of = if number { "double" } else { "string" };
            json!({"name": name, "role": role, "kind": kind, "data_type": of})
        })
        .collect();
    with(
        json!({"name": "v", "type": kind, "x": 0, "y": 0, "width": 480, "height": 300, "format": format,
        "data": {"status": "ok", "columns": columns, "rows": rows}}),
    )
}

/// A page of this visual.
fn with(visual: Value) -> Value {
    json!({"version": 1, "model": {"culture": "en-US", "tables": []},
           "report": {"theme": null, "pages": [{"name": "p", "display_name": "P", "width": 480, "height": 300,
                                                "visuals": [visual]}]}})
}

fn drawn(snapshot: &Value) -> PageImage {
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let fonts = FontBook::bundled_only();
    render_page(snapshot, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

fn texts(snapshot: &Value) -> Vec<TextRun> {
    drawn(snapshot).texts
}

fn run<'a>(texts: &'a [TextRun], text: &str) -> &'a TextRun {
    let found = texts.iter().find(|t| t.text == text);
    let all = || texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>();
    found.unwrap_or_else(|| panic!("no {text:?} in {:?}", all()))
}

const RED: Rgb = Rgb(0xc0, 0x10, 0x10);

#[test]
fn a_value_of_a_legend_has_its_own_label_colour() {
    let fields = [("Region", "Category"), ("Class", "Series"), ("Total", "Y")];
    let rows = json!([
        ["North", "A", 41],
        ["North", "B", 52],
        ["South", "A", 63],
        ["South", "B", 74]
    ]);
    for kind in [
        "stackedBarChart",
        "clusteredColumnChart",
        "lineChart",
        "stackedAreaChart",
    ] {
        let f = json!({"data_labels": true, "labels": {"show": true},
            "series_labels": [{"column": 1, "field": "T[Class]", "value": "a", "color": "#C01010"}]});
        let t = texts(&page(kind, &fields, rows.clone(), f));
        for (label, own) in [("41", true), ("63", true), ("52", false), ("74", false)] {
            assert_eq!(run(&t, label).color == RED, own, "{kind} {label}");
        }
    }
}

#[test]
fn a_category_has_its_own_label_colour() {
    let fields = [("Region", "Category"), ("Total", "Y")];
    let f = json!({"data_labels": true, "labels": {"show": true},
        "series_labels": [{"column": 0, "field": "T[Region]", "value": "South", "color": "#C01010"}]});
    for kind in ["clusteredColumnChart", "barChart", "lineChart"] {
        let t = texts(&page(
            kind,
            &fields,
            json!([["North", 41], ["South", 52]]),
            f.clone(),
        ));
        assert!(run(&t, "52").color == RED && run(&t, "41").color != RED, "{kind}");
    }
}

#[test]
fn a_funnels_names_and_figures_take_their_colour_and_size() {
    let fields = [("Stage", "Category"), ("Deals", "Y")];
    let rows = json!([["Lead", 200], ["Won", 150]]);
    let plain = texts(&page("funnel", &fields, rows.clone(), json!({})));
    let f = json!({"x_axis": {"labels_color": "#C01010", "font_size": 14},
                   "labels": {"color": "#C01010", "font_size": 15}});
    let set = texts(&page("funnel", &fields, rows, f));
    for text in ["Lead", "150"] {
        assert!(
            run(&plain, text).color != RED && run(&set, text).color == RED,
            "{text}"
        );
        assert!(run(&set, text).size > run(&plain, text).size, "{text}");
    }
}

#[test]
fn a_treemaps_names_take_their_colour() {
    let t = texts(&page(
        "treemap",
        &[("Region", "Group"), ("Total", "Values")],
        json!([["North", 41], ["South", 52]]),
        json!({"category_labels": {"color": "#C01010"}}),
    ));
    assert_eq!(run(&t, "North").color, RED);
}

/// A line cut by the foot of its text box is listed as cut, not left out.
#[test]
fn a_line_cut_by_its_text_box_is_listed() {
    let line = |t: &str| json!({"runs": [{"text": t, "font_size": 15}]});
    let v = json!({"name": "t", "type": "textbox", "x": 0, "y": 0, "width": 300, "height": 72,
                   "text": {"paragraphs": [line("First"), line("Second"), line("Third")]}});
    let t = texts(&with(v));
    assert!(!run(&t, "First").clipped);
    assert!(run(&t, "Third").clipped, "{t:?}");
}

/// The middle of each of these texts, across.
fn middles(t: &[TextRun], of: &[&str]) -> Vec<f32> {
    of.iter().map(|s| run(t, s)).map(|r| r.x + r.w / 2.0).collect()
}

#[test]
fn a_scatters_horizontal_axis_can_be_logarithmic() {
    let fields = [("Name", "Category"), ("Price", "X"), ("Total", "Y")];
    let rows = json!([["a", 1, 5], ["b", 10, 6], ["c", 100, 7], ["d", 1000, 8]]);
    let f = json!({"x_axis": {"log": true}, "scatter": {"category_labels": {"show": true}},
        "reference_lines": [{"kind": "trend"}]});
    let t = texts(&page("scatterChart", &fields, rows, f));
    let x = middles(&t, &["1", "10", "100", "1K"]);
    for pair in x.windows(3) {
        let (a, b) = (pair[1] - pair[0], pair[2] - pair[1]);
        assert!(a > 20.0 && (a - b).abs() < 1.0, "a power of ten apart: {x:?}");
    }
    // each point over the value it has
    let names = middles(&t, &["a", "b", "c"]);
    assert!(
        (names[1] - names[0] - (x[1] - x[0])).abs() < 1.5,
        "{names:?} {x:?}"
    );
}

#[test]
fn a_ribbon_charts_gap_and_axis_colour_are_drawn() {
    let fields = [("Month", "Category"), ("Class", "Series"), ("Total", "Y")];
    let rows = json!([
        ["Jan", "A", 41],
        ["Jan", "B", 52],
        ["Feb", "A", 63],
        ["Feb", "B", 30]
    ]);
    let wide = |padding: Value| {
        let f = json!({"x_axis": {"inner_padding": padding, "labels_color": "#C01010"},
                       "legend": {"show": false}, "ribbon": {"show": false}});
        let s = page("ribbonChart", &fields, rows.clone(), f);
        assert_eq!(run(&texts(&s), "Jan").color, RED);
        let pm = tiny_skia::Pixmap::decode_png(&drawn(&s).png).unwrap();
        let across = (0..480).filter_map(|x| pm.pixel(x, 260));
        across.filter(|p| p.red() < 245 || p.green() < 245).count()
    };
    let (close, apart) = (wide(json!(10)), wide(json!(80)));
    assert!(close > apart * 3, "{close} {apart}");
}

#[test]
fn a_kpis_goal_line_and_trend_are_as_set() {
    let fields = [("Month", "TrendLine"), ("Total", "Indicator"), ("Aim", "Goal")];
    let said = |kpi: Value| -> Vec<String> {
        let f = json!({"kpi": kpi});
        let t = texts(&page(
            "kpi",
            &fields,
            json!([["Jan", 40, 50], ["Feb", 60, 50]]),
            f,
        ));
        let t: Vec<String> = t.into_iter().map(|t| t.text).collect();
        assert_eq!(t.first().map(String::as_str), Some("60"), "{t:?}");
        t
    };
    let line = |kpi: Value| said(kpi).into_iter().skip(1).collect::<Vec<_>>().join(" ");
    assert_eq!(line(json!({})), "Goal: 50 (+20.00%)");
    assert_eq!(line(json!({"distance": false, "goal_text": "Aim"})), "Aim: 50");
    assert_eq!(line(json!({"goal": false, "distance_label": "value"})), "(+10)");
    assert_eq!(
        line(json!({"distance_label": "value, percent"})),
        "Goal: 50 (+10; +20.00%)"
    );
    assert_eq!(line(json!({"goal": false, "distance": false})), "");
    let ink = |kpi: Value| {
        let s = page(
            "kpi",
            &fields,
            json!([["Jan", 40, 50], ["Feb", 60, 50]]),
            json!({"kpi": kpi}),
        );
        let pm = tiny_skia::Pixmap::decode_png(&drawn(&s).png).unwrap();
        pm.pixel(470, 280).map(|p| p.red()).unwrap()
    };
    let (usual, faint, none) = (
        ink(json!({})),
        ink(json!({"trend_transparency": 95})),
        ink(json!({"trend": false})),
    );
    assert!(usual < faint && faint < none, "{usual} {faint} {none}");
}

#[test]
fn a_maps_theme_and_names_are_drawn() {
    let fields = [("Country", "Category"), ("Total", "Size")];
    let map = |f: Value| page("map", &fields, json!([["France", 40], ["Spain", 60]]), f);
    let named = |f: Value| texts(&map(f)).iter().any(|t| t.text == "Spain");
    assert!(!named(json!({})));
    assert!(named(json!({"category_labels": {"show": true}})));
    let cities = |f: Value| {
        texts(&map(f))
            .iter()
            .filter(|t| t.color == Rgb(0xD5, 0xD9, 0xE0))
            .count()
    };
    assert!(cities(json!({"map": {"theme": "canvasDark"}})) > 0);
    assert_eq!(
        cities(json!({"map": {"theme": "canvasDark", "labels": false}})),
        0
    );
    // the corner is sea or land: dark under the dark theme alone
    let corner = |f: Value| {
        let pm = tiny_skia::Pixmap::decode_png(&drawn(&map(f)).png).unwrap();
        pm.pixel(8, 60).map(|p| p.red()).unwrap()
    };
    assert!(corner(json!({"map": {"theme": "canvasDark"}})) < 0x60);
    assert!(corner(json!({})) > 0xA0 && corner(json!({"map": {"theme": "road"}})) > 0xA0);
}

/// The family, weight and slope of an axis and of the figures, in the charts with two axes.
#[test]
fn axes_and_figures_take_their_font() {
    for kind in [
        "clusteredColumnChart",
        "barChart",
        "lineChart",
        "ribbonChart",
        "waterfallChart",
    ] {
        let of = |f: Value| {
            let fields = [("Region", "Category"), ("Total", "Y")];
            texts(&page(kind, &fields, json!([["North", 41], ["South", 52]]), f))
        };
        let plain = of(json!({"data_labels": true, "labels": {"show": true}}));
        let set = of(
            json!({"data_labels": true, "labels": {"show": true, "italic": true},
                            "x_axis": {"bold": true, "font_family": "Georgia"}}),
        );
        assert!(run(&plain, "North").weight == 400 && !run(&plain, "41").italic);
        let north = run(&set, "North");
        assert!(
            north.weight == 700 && !north.italic && north.family.contains("Georgia"),
            "{kind} {north:?}"
        );
        if kind != "ribbonChart" {
            assert!(run(&set, "41").italic && run(&set, "41").weight == 400, "{kind}");
        }
    }
}

/// A colour for each figure: a rule's result, or the one set for a category.
#[test]
fn every_kind_of_chart_colours_each_of_its_figures() {
    let by_rule = json!([{"r": 1, "c": 1, "label": "#C01010"}]);
    for (kind, role) in [
        ("pieChart", "Category"),
        ("donutChart", "Category"),
        ("funnel", "Category"),
        ("treemap", "Group"),
        ("areaChart", "Category"),
        ("stackedAreaChart", "Category"),
    ] {
        let number = if kind == "treemap" { "Values" } else { "Y" };
        let f = json!({"data_labels": true, "labels": {"show": true, "label_style": "Data", "position": "outside"}});
        let mut s = page(
            kind,
            &[("Region", role), ("Total", number)],
            json!([["North", 41], ["South", 52]]),
            f,
        );
        let plain = texts(&s);
        s["report"]["pages"][0]["visuals"][0]["data"]["cell_styles"] = by_rule.clone();
        let set = texts(&s);
        assert!(run(&plain, "52").color != RED, "{kind}");
        assert!(
            run(&set, "52").color == RED && run(&set, "41").color != RED,
            "{kind}"
        );
    }
}

/// A stacked area writes its own values, not those of the stack.
#[test]
fn a_stacked_area_writes_its_own_values() {
    let fields = [("Month", "Category"), ("Class", "Series"), ("Total", "Y")];
    let rows = json!([
        ["Jan", "A", 41],
        ["Jan", "B", 52],
        ["Feb", "A", 63],
        ["Feb", "B", 30]
    ]);
    let t = texts(&page(
        "stackedAreaChart",
        &fields,
        rows,
        json!({"data_labels": true, "labels": {"show": true}}),
    ));
    let of = |s: &str| run(&t, s).y;
    assert!(
        of("52") < of("41") && of("30") < of("63"),
        "the upper area's over the lower's"
    );
}

#[test]
fn a_title_has_its_background() {
    for kind in ["clusteredColumnChart", "tableEx"] {
        let behind = |f: Value| {
            let role = if kind == "tableEx" { "Values" } else { "Category" };
            let mut s = page(
                kind,
                &[("Region", role), ("Total", "Y")],
                json!([["North", 41]]),
                f,
            );
            s["report"]["pages"][0]["visuals"][0]["title"] = json!("Sales");
            let img = drawn(&s);
            let t = run(&img.texts, "Sales").clone();
            let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
            let p = pm
                .pixel((t.x + t.w + 12.0) as u32, (t.y + t.h / 2.0) as u32)
                .unwrap();
            Rgb(p.red(), p.green(), p.blue())
        };
        let title = |c: Value| json!({"title": {"show": true, "background": c}});
        assert_eq!(behind(title(json!("#C01010"))), RED, "{kind}");
        assert_ne!(behind(title(Value::Null)), RED, "{kind}");
    }
}

/// A button 240 x 120 with the word Go and an arrow: its text, and where its arrow is inked.
fn button(more: Value) -> (TextRun, (f32, f32), f32) {
    let mut b = json!({"text": "Go", "icon": "rightArrow", "font_color": "#000000", "icon_color": "#C01010",
                       "show_fill": false});
    for (k, x) in more.as_object().unwrap() {
        b[k] = x.clone();
    }
    let img = drawn(&with(
        json!({"name": "b", "type": "actionButton", "x": 0, "y": 0, "width": 240,
                                 "height": 120, "button": b}),
    ));
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let red = |p: &tiny_skia::PremultipliedColorU8| p.red() > 150 && p.green() < 120;
    let at: Vec<(f32, f32)> = (0..120)
        .flat_map(|y| (0..240).map(move |x| (x, y)))
        .filter(|(x, y)| pm.pixel(*x, *y).is_some_and(|p| red(&p)))
        .map(|(x, y)| (x as f32, y as f32))
        .collect();
    let (x0, x1) = at
        .iter()
        .fold((999.0f32, 0.0f32), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (y0, y1) = at
        .iter()
        .fold((999.0f32, 0.0f32), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    (
        run(&img.texts, "Go").clone(),
        ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
        x1 - x0,
    )
}

#[test]
fn a_buttons_icon_is_where_and_as_large_as_it_says() {
    let middle = |t: &TextRun| (t.x + t.w / 2.0, t.y + t.h / 2.0);
    let (t, icon, wide) = button(json!({}));
    assert!(
        icon.0 < t.x && (icon.1 - middle(&t).1).abs() < 3.0,
        "left of the text by itself"
    );
    let (t, icon, _) = button(json!({"icon_placement": "right"}));
    assert!(icon.0 > t.x + t.w);
    let (t, icon, _) = button(json!({"icon_placement": "above"}));
    assert!(
        icon.1 < middle(&t).1 - 8.0 && (icon.0 - middle(&t).0).abs() < 2.0,
        "{icon:?} {t:?}"
    );
    let (t, icon, _) = button(json!({"icon_placement": "below"}));
    assert!(icon.1 > middle(&t).1 + 8.0);
    let (t, icon, _) = button(
        json!({"icon_placement": "custom", "icon_align": "right", "icon_valign": "bottom",
        "icon_margins": [0, 0, 10, 10], "align": "left", "valign": "top", "text_margins": [12, 0, 0, 0]}),
    );
    assert!(
        icon.0 > 200.0 && icon.1 > 90.0 && (t.x - 12.0).abs() < 1.0 && t.y < 10.0,
        "{icon:?} {t:?}"
    );
    assert!(button(json!({"icon_size": 60})).2 > wide * 2.0);
    let far = button(json!({"icon_margins": [0, 0, 30, 0]}));
    assert!(far.0.x - far.1.0 > t.w, "a margin parts them");
    assert_eq!(button(json!({"text_angle": 90})).0.rotate, 90.0);
}

#[test]
fn a_shapes_text_turns_about_its_middle() {
    let said = |angle: f64| {
        let v = json!({"name": "s", "type": "shape", "x": 0, "y": 0, "width": 80, "height": 280,
            "shape": {"tile": "rectangle", "text_angle": angle, "text": {"text": "A long name for it", "align": "left"}}});
        texts(&with(v)).remove(0)
    };
    assert!(said(0.0).text.ends_with('…'), "too wide for the box");
    let t = said(270.0);
    assert_eq!((t.text.as_str(), t.rotate), ("A long name for it", 270.0));
    // read upwards, its start is at the foot
    assert!(
        t.h > t.w && t.y + t.h > 260.0 && (t.x + t.w / 2.0 - 40.0).abs() < 2.0,
        "{t:?}"
    );
}

/// What is past the limits of a text box, of a map's areas: said, with its reason.
#[test]
fn what_a_text_box_lacks_is_said_under_it() {
    let line = json!({"runs": [{"text": "First"}]});
    let mut v = json!({"name": "t", "type": "textbox", "x": 0, "y": 0, "width": 300, "height": 100,
                       "text": {"paragraphs": [line]}});
    let said = |v: &Value| {
        texts(&with(v.clone()))
            .into_iter()
            .map(|t| t.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(said(&v), ["First"]);
    v["cut_short"] = json!([{"what": "text", "why": "a text box shows 500 paragraphs"}]);
    assert!(said(&v).iter().any(|t| t == "Text cut short"), "{:?}", said(&v));
    assert!(
        drawn(&with(v)).visuals[0]
            .note
            .as_deref()
            .unwrap_or("")
            .contains("500 paragraphs")
    );
}

#[test]
fn a_maps_areas_past_those_drawn_are_said() {
    let area = |i: usize| {
        let (x, y) = ((i % 120) as f64, (i / 120) as f64);
        json!({"name": format!("A{i}"), "keys": [format!("A{i}")], "rings": [[x, y, x + 1.0, y, x + 1.0, y + 1.0, x, y]]})
    };
    let said = |n: usize| {
        let shapes: Vec<Value> = (0..n).map(area).collect();
        let v = json!({"name": "m", "type": "shapeMap", "x": 0, "y": 0, "width": 480, "height": 300,
            "shape_map": {"source": "custom", "shapes": shapes},
            "data": {"status": "ok", "rows": [["A1"]],
                     "columns": [{"name": "R", "role": "Category", "kind": "column", "data_type": "string"}]}});
        texts(&with(v)).iter().any(|t| t.text == "Items missing")
    };
    assert!(!said(3) && said(10_001));
}

/// Every line of a combo chart is drawn beside a legend, however many.
#[test]
fn a_combo_with_a_legend_draws_all_its_lines() {
    let mut fields = vec![("Month", "Category"), ("Class", "Series"), ("Total", "Y")];
    let names = ["L1", "L2", "L3", "L4", "L5", "L6"];
    fields.extend(names.map(|n| (n, "Y2")));
    let rows = json!([
        ["Jan", "A", 4, 1, 2, 3, 4, 5, 6],
        ["Feb", "A", 5, 2, 3, 4, 5, 6, 7]
    ]);
    let t = texts(&page("lineStackedColumnComboChart", &fields, rows, json!({})));
    assert!(names.iter().all(|n| t.iter().any(|t| t.text == *n)), "{t:?}");
}

/// An axis of several levels has a row of names for each, an outer name once under the categories it holds:
/// when "Concatenate labels" is off, and by itself from five levels.
#[test]
fn a_deep_axis_has_a_row_of_names_for_each_level() {
    let fields = [("Region", "Category"), ("City", "Category"), ("Total", "Y")];
    let rows = json!([
        ["North", "Oslo", 4.0],
        ["North", "Kiel", 3.0],
        ["South", "Rome", 2.0]
    ]);
    for kind in ["clusteredColumnChart", "lineChart"] {
        let of = |x: Value| texts(&page(kind, &fields, rows.clone(), json!({"x_axis": x})));
        let t = of(json!({"concatenate": false}));
        let (north, oslo, kiel, rome) = (
            run(&t, "North"),
            run(&t, "Oslo"),
            run(&t, "Kiel"),
            run(&t, "Rome"),
        );
        assert_eq!(t.iter().filter(|r| r.text == "North").count(), 1, "{kind}");
        assert!(
            north.y > oslo.y + oslo.size && run(&t, "South").y > rome.y,
            "{kind}: under the cities"
        );
        let mid = |r: &TextRun| r.x + r.w / 2.0;
        assert!(
            (mid(north) - (mid(oslo) + mid(kiel)) / 2.0).abs() < 1.5,
            "{kind}: under both"
        );
        // on, and with nothing said for two levels: one line
        for x in [json!({"concatenate": true}), json!({})] {
            run(&of(x), "North Oslo");
        }
    }
    let deep = ["A", "B", "C", "D", "E"].map(|n| (n, "Category"));
    let fields: Vec<(&str, &str)> = deep.into_iter().chain([("Total", "Y")]).collect();
    let rows = json!([["a", "b", "c", "d", "e", 1.0], ["a", "b", "c", "d", "f", 2.0]]);
    let t = texts(&page("clusteredColumnChart", &fields, rows, json!({})));
    let ys: Vec<f32> = ["e", "d", "c", "b", "a"].iter().map(|n| run(&t, n).y).collect();
    assert!(ys.windows(2).all(|w| w[1] > w[0]), "{ys:?}");
}

/// Beside bars, each level of the axis has its own column of names, the innermost the nearest to the bars: an outer
/// name once, half way down the bars it holds.
#[test]
fn a_bar_charts_deep_axis_has_a_column_of_names_for_each_level() {
    let fields = [("Region", "Category"), ("City", "Category"), ("Total", "Y")];
    let rows = json!([
        ["North", "Oslo", 4.0],
        ["North", "Kiel", 3.0],
        ["South", "Rome", 2.0]
    ]);
    for kind in ["clusteredBarChart", "barChart"] {
        let of = |x: Value| texts(&page(kind, &fields, rows.clone(), json!({"x_axis": x})));
        let t = of(json!({"concatenate": false}));
        let end = |n: &str| run(&t, n).x + run(&t, n).w;
        assert_eq!(t.iter().filter(|r| r.text == "North").count(), 1, "{kind}");
        for (region, city) in [("North", "Oslo"), ("North", "Kiel"), ("South", "Rome")] {
            assert!(end(region) < run(&t, city).x, "{kind}: {region} left of {city}");
        }
        let (north, oslo, kiel) = (run(&t, "North").y, run(&t, "Oslo").y, run(&t, "Kiel").y);
        assert!((north - (oslo + kiel) / 2.0).abs() < 1.5, "{kind}: {north}");
        for x in [json!({"concatenate": true}), json!({})] {
            run(&of(x), "North Oslo");
        }
    }
    let deep = ["A", "B", "C", "D", "E"].map(|n| (n, "Category"));
    let fields: Vec<(&str, &str)> = deep.into_iter().chain([("Total", "Y")]).collect();
    let rows = json!([["a", "b", "c", "d", "e", 1.0], ["a", "b", "c", "d", "f", 2.0]]);
    let t = texts(&page("clusteredBarChart", &fields, rows, json!({})));
    let xs: Vec<f32> = ["a", "b", "c", "d", "e"].iter().map(|n| run(&t, n).x).collect();
    assert!(xs.windows(2).all(|w| w[1] > w[0]), "{xs:?}");
}

/// A title wider than its visual goes on under its first line where its text wrap setting asks, and the drawing
/// begins lower; else it is cut. So does a subtitle.
#[test]
fn a_title_wraps_where_its_setting_asks() {
    let long =
        "How many bicycles each town lent to its visitors in the summer of the great exhibition and after it";
    let fields = [("City", "Category"), ("Total", "Y")];
    let of = |title: Value, subtitle: Value| {
        let rows = json!([["Oslo", 4.0], ["Rome", 3.0]]);
        let mut p = page(
            "clusteredColumnChart",
            &fields,
            rows,
            json!({"title": title, "subtitle": subtitle}),
        );
        p["report"]["pages"][0]["visuals"][0]["title"] = json!(long);
        texts(&p)
    };
    let whole = |t: &[TextRun], from: &str| {
        t.iter()
            .any(|r| r.text.starts_with(from) && r.text.ends_with('\u{2026}'))
    };
    let none = json!({});
    let show = |wrap: bool| json!({"show": true, "wrap": wrap, "font_size": 20});
    let cut = of(show(false), none.clone());
    assert!(whole(&cut, "How many"), "one line, cut");
    let t = of(show(true), none);
    let lines: Vec<&TextRun> = t
        .iter()
        .filter(|r| r.size == run(&t, lines_first(&t)).size)
        .collect();
    assert!(lines.len() > 1 && !whole(&t, "How many"), "{lines:?}");
    assert!(lines.windows(2).all(|w| w[1].y > w[0].y));
    let under = json!({"show": true, "wrap": true, "text": long, "font_size": 20});
    let t = of(json!({"show": true}), under);
    assert!(
        t.iter()
            .filter(|r| long.contains(r.text.as_str()) && r.text.len() > 12)
            .count()
            > 1,
        "{t:?}"
    );
}

/// The first line of a wrapped title.
fn lines_first(t: &[TextRun]) -> &str {
    &t.iter().find(|r| r.text.starts_with("How many")).unwrap().text
}

/// A waterfall draws the step of an item whose value did not change.
#[test]
fn a_waterfall_draws_a_step_of_nothing() {
    let fields = [("Quarter", "Category"), ("City", "Breakdown"), ("Total", "Y")];
    let rows = json!([
        ["Q1", "Oslo", 4.0],
        ["Q1", "Rome", 3.0],
        ["Q2", "Oslo", 4.0],
        ["Q2", "Rome", 5.0]
    ]);
    let t = texts(&page("waterfallChart", &fields, rows, json!({})));
    run(&t, "Rome");
    run(&t, "Oslo");
    assert!(
        t.iter().all(|r| r.text != "Other" || r.y < 100.0 || r.y > 250.0),
        "no Other step"
    );
}

/// The legend of a donut names a negative member, whose slice is not drawn; the number too wide for the
/// hole is cut.
#[test]
fn a_donut_names_its_negative_member_and_cuts_its_number() {
    let rows = json!([["Oslo", 400.0], ["Rome", 300.0], ["Kiel", -50.0]]);
    let mut p = page(
        "donutChart",
        &[("City", "Category"), ("Total", "Y")],
        rows,
        json!({"legend": {"show": true}, "labels": {"display_units": 1, "precision": 6}}),
    );
    p["report"]["theme"] = json!({"fluent2": true});
    let t = texts(&p);
    run(&t, "Kiel");
    assert!(
        t.iter()
            .any(|r| r.text.ends_with('\u{2026}') && r.text.starts_with("650")),
        "{:?}",
        t.iter().map(|r| r.text.as_str()).collect::<Vec<_>>()
    );
}

/// In a dark theme the names on a treemap read on a dark tile and on a light one.
#[test]
fn a_dark_themes_treemap_reads_on_every_tile() {
    let rows = json!([["Oslo", 4.0], ["Rome", 3.0]]);
    let colors = json!([{"value": "Oslo", "color": "#102040"}, {"value": "Rome", "color": "#F0E0A0"}]);
    let fields = [("City", "Group"), ("Total", "Values")];
    let mut p = page("treemap", &fields, rows, json!({"series_colors": colors}));
    p["report"]["theme"] = json!({"foreground": "#F0F2F7", "background": "#1E2130"});
    let t = texts(&p);
    for (name, tile) in [("Oslo", Rgb(0x10, 0x20, 0x40)), ("Rome", Rgb(0xf0, 0xe0, 0xa0))] {
        let c = run(&t, name).color;
        assert!(c.contrast(tile) > 4.5, "{name}: {c:?}");
    }
}

/// A new card's figure and label take the colours that a rule gives them.
#[test]
fn a_new_card_takes_its_conditional_colours() {
    let mut p = page("cardVisual", &[("Total", "Values")], json!([[42.0]]), json!({}));
    p["report"]["pages"][0]["visuals"][0]["data"]["visual_styles"] =
        json!({"card_value_color": "#C01010", "card_label_color": "#C01010"});
    let t = texts(&p);
    assert_eq!((run(&t, "42").color, run(&t, "Total").color), (RED, RED));
}

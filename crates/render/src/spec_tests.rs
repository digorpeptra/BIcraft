//! The spec parser and layout (docs/formats/spec-visual.md); the TypeScript drawer is compared
//! with this layout by the engine's golden tests.

use super::*;

fn data() -> SpecData {
    SpecData::from_json(&json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442], [3, null, 1]]}))
}

#[test]
fn every_template_parses_and_lays_out() {
    for k in TEMPLATES {
        let v = template(k).unwrap();
        let s = parse(&v).unwrap_or_else(|e| panic!("{k}: {e}"));
        let prims = layout(&s, &data(), 300.0, 200.0);
        assert!(!prims.is_empty(), "{k}");
    }
    assert!(template("pie").is_none());
}

#[test]
fn bars_stand_on_the_baseline_in_their_band() {
    let s = parse(&json!({"marks": [{"type": "bar"}], "y": {"grid": false}})).unwrap();
    // one measure bound (two would be drawn as two series side by side)
    let one = SpecData::from_json(&json!({"categories": ["a", "b", "c"], "values": [[100, 200, 442]]}));
    let p = layout(&s, &one, 300.0, 200.0);
    let bars: Vec<&Prim> = p
        .iter()
        .filter(|x| matches!(x, Prim::Rect { .. }) && x.json()["role"] != "card")
        .collect();
    assert_eq!(bars.len(), 3);
    // plot: left 8 + 36, right 292, bottom 200 - 8 - 18; y domain 0..500 (step 100)
    let Prim::Rect { x, y, w, h, .. } = bars[2] else {
        panic!("not a rect")
    };
    let step = (292.0 - 44.0) / 3.0;
    assert_eq!(*x, r2(44.0 + step * 2.0 + step * 0.1));
    assert_eq!(*w, r2(step * 0.8));
    assert_eq!(r2(y + h), 174.0);
    assert_eq!(*y, r2(174.0 - 442.0 / 500.0 * (174.0 - 8.0)));
    // the y axis: 0, 100 … 500
    let labels: Vec<String> = p
        .iter()
        .filter_map(|x| match x {
            Prim::Text {
                text, anchor: "end", ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["0", "100", "200", "300", "400", "500"]);
}

#[test]
fn a_missing_value_breaks_a_line() {
    let s = parse(&json!({"marks": [{"type": "line", "y": "value.1"}]})).unwrap();
    let paths = layout(&s, &data(), 300.0, 200.0)
        .into_iter()
        .filter(|p| matches!(p, Prim::Path { .. }))
        .count();
    // a, (b missing), c: two runs of one point each, so no path
    assert_eq!(paths, 0);
}

#[test]
fn numbers_and_dates_format_alike_everywhere() {
    assert_eq!(fmt_fixed(1234567.891, 2), "1,234,567.89");
    assert_eq!(fmt_fixed(-0.004, 2), "0.00");
    assert_eq!(fmt_fixed(2.5, 0), "3");
    assert_eq!(fmt_fixed(-2.5, 0), "-3");
    assert_eq!(fmt_fixed(f64::NAN, 2), "");
    assert_eq!(fmt_fixed(1e300, 2), "#");
    assert_eq!(fmt_auto(12.0), "12");
    assert_eq!(fmt_auto(0.125), "0.13");
    let ms = parse_iso("2024-02-29T13:45:10.5Z").unwrap();
    assert_eq!(date_text(ms, false), "2024-02-29");
    assert_eq!(date_text(ms, true), "2024-02-29 13:45");
    assert_eq!(parse_iso("1970-01-01"), Some(0.0));
    assert_eq!(date_text(parse_iso("1969-12-31").unwrap(), false), "1969-12-31");
    for bad in [
        "2024-13-01",
        "24-01-01",
        "2024-01-01T25:00",
        "x",
        "",
        "2024-01-01T10:00:00.abc",
    ] {
        assert_eq!(parse_iso(bad), None, "{bad}");
    }
    assert_eq!(date_text(f64::MAX, false), "275760-09-13");
}

#[test]
fn bad_specs_are_refused_with_their_place() {
    let cases = [
        (json!([]), "JSON object"),
        (json!({"marks": []}), "spec.marks"),
        (json!({"marks": [{"type": "pie"}]}), "marks[0].type"),
        (
            json!({"marks": [{"type": "bar", "colour": "#000000"}]}),
            "unknown key `colour`",
        ),
        (json!({"marks": [{"type": "bar", "color": "red"}]}), "#RRGGBB"),
        (json!({"marks": [{"type": "bar", "y": "category"}]}), "marks[0].y"),
        (json!({"marks": [{"type": "bar", "y": "value.16"}]}), "value.N"),
        (
            json!({"marks": [{"type": "bar"}], "x": {"scale": "linear"}}),
            "band x scale",
        ),
        (json!({"marks": [{"type": "point", "x": "value"}]}), "linear"),
        (json!({"marks": [{"type": "rule"}]}), "a rule takes"),
        (json!({"marks": [{"type": "text"}]}), "label"),
        (
            json!({"marks": [{"type": "rect", "x": "value"}], "x": {"scale": "linear"}}),
            "x2",
        ),
        (json!({"version": 2, "marks": [{"type": "bar"}]}), "spec.version"),
        (
            json!({"padding": 1e9, "marks": [{"type": "bar"}]}),
            "spec.padding",
        ),
        (
            json!({"marks": [{"type": "bar", "name": "x".repeat(300)}]}),
            "200 characters",
        ),
        (
            json!({"marks": [{"type": "point", "x": {"value": "2024-99-01"}}], "x": {"scale": "time"}}),
            "ISO",
        ),
    ];
    for (v, want) in cases {
        let e = parse(&v).expect_err(&v.to_string());
        assert!(e.contains(want), "{v}: {e}");
    }
    let marks: Vec<Value> = (0..17).map(|_| json!({"type": "bar"})).collect();
    assert!(parse(&json!({"marks": marks})).is_err());
    let big = format!(
        "{{\"marks\": [{{\"type\": \"bar\", \"name\": \"{}\"}}]}}",
        " ".repeat(MAX_SPEC_BYTES)
    );
    assert!(parse_text(&big).unwrap_err().contains("bytes"));
    assert!(parse_text("{").unwrap_err().contains("JSON"));
}

/// Hostile sizes and values never panic and keep the output bounded.
#[test]
fn hostile_layouts_are_bounded() {
    let s = parse(&json!({"y": {"min": -1e15, "max": 1e15}, "x": {"scale": "linear"},
        "marks": [{"type": "point", "x": "value", "y": "value.1", "size": {"field": "value", "range": [0, 200]}}]}))
    .unwrap();
    let d = SpecData {
        cat_format: String::new(),
        lang: String::new(),
        cats: Vec::new(),
        values: vec![
            (0..5000).map(|i| Some(i as f64 * 1e12)).collect(),
            vec![Some(f64::NAN), None],
        ],
        highlights: Vec::new(),
        tints: Vec::new(),
        ..SpecData::default()
    };
    for (w, h) in [
        (0.0, 0.0),
        (1e9, 1e9),
        (f64::NAN, 10.0),
        (300.0, 200.0),
        (-5.0, 100.0),
    ] {
        let p = layout(&s, &d, w, h);
        assert!(p.len() <= MAX_ROWS * 2 + 4 * MAX_TICKS, "{w}x{h}: {}", p.len());
    }
    let one = parse(&json!({"marks": [{"type": "bar"}], "y": {"min": 5, "max": 5}})).unwrap();
    assert!(!layout(&one, &data(), 300.0, 200.0).is_empty()); // a facet value per row: at most MAX_PANELS panels, each over every shared category
    let many = SpecData {
        cats: (0..MAX_ROWS).map(|i| Cat::Text(format!("c{i}"))).collect(),
        values: vec![(0..MAX_ROWS).map(|i| Some(i as f64)).collect()],
        facets: (0..MAX_ROWS).map(|i| Cat::Num(i as f64)).collect(),
        ..SpecData::default()
    };
    let sorted = parse(&json!({"x": {"sort": {"field": "value"}}, "marks": [{"type": "bar"}]})).unwrap();
    for (w, h) in [(1e9, 1e9), (f64::NAN, 10.0), (300.0, 200.0), (2.0, 2.0)] {
        let p = layout(&sorted, &many, w, h);
        assert!(
            p.len() <= MAX_PANELS * (MAX_ROWS * 3 + 4 * MAX_TICKS + 4) + 4,
            "{w}x{h}: {}",
            p.len()
        );
    }
}

/// A dimmed mark's edge fades with it, as the element opacity fades the SVG stroke in Power BI
/// (a Scatter+ point left out by a highlight looked hollow in BIcraft, faded in Desktop
/// 2.159.1231.0, 2026-11-25).
#[test]
fn a_dimmed_mark_fades_its_edge_too() {
    let deco = Deco {
        stroke: "#000000".into(),
        sw: 2.0,
        ..Deco::default()
    };
    let darkest = |alpha: f64| {
        let mut cv = crate::canvas::Canvas::new(40.0, 40.0, 1.0).expect("canvas");
        cv.fill(crate::canvas::Rgb::WHITE, 1.0);
        let prims = [Prim::Circle {
            cx: 20.0,
            cy: 20.0,
            r: 10.0,
            fill: "#FFFFFF".into(),
            opacity: 0.0,
            deco: deco.clone(),
        }];
        let fonts = crate::fonts::FontBook::bundled_only();
        let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []}, "report": {"theme": null, "pages": []}});
        let ctx = crate::data::Ctx::new(&snap, &fonts, None);
        draw_with(&mut cv, &prims, &ctx, &|_| alpha);
        cv.pm.pixels().iter().map(|p| p.red()).min().unwrap_or(255)
    };
    assert!(darkest(1.0) < 40, "{}", darkest(1.0));
    // at 0.4 the black edge is at most 40 % dark over white
    assert!(darkest(0.4) > 140, "{}", darkest(0.4));
}

/// The bars of a layout that are marks (not the card), as (x, y, w, h, rx).
fn bar_rects(p: &[Prim]) -> Vec<(f64, f64, f64, f64, f64)> {
    p.iter()
        .filter_map(|x| match x {
            Prim::Rect { x, y, w, h, deco, .. } if deco.role.is_empty() => Some((*x, *y, *w, *h, deco.rx)),
            _ => None,
        })
        .collect()
}

/// G105: stacked bars share one slot of their band; each segment starts where the one below it
/// ends (negative values below zero); only the outermost segment of a side keeps its rounding.
#[test]
fn stacked_bars_pile_up_in_one_slot() {
    let d =
        SpecData::from_json(&json!({"categories": ["a", "b"], "values": [[100, 50], [30, -20], [60, 40]]}));
    let s = parse(&json!({"marks": [
        {"type": "bar", "y": "value", "stack": true},
        {"type": "bar", "y": "value.1", "stack": true},
        {"type": "bar", "y": "value.2", "stack": true}
    ]}))
    .unwrap();
    let r = bar_rects(&layout(&s, &d, 300.0, 200.0));
    assert_eq!(r.len(), 6);
    // marks in order, rows in order: a0 b0 a1 b1 a2 b2
    let (a0, a1, a2) = (r[0], r[2], r[4]);
    // one slot: the three segments of row a are as wide as the band's bar and aligned
    assert!(a0.0 == a1.0 && a1.0 == a2.0 && a0.2 == a2.2);
    // a1 sits on a0, a2 on a1 (y grows downwards)
    assert!((a1.1 + a1.3 - a0.1).abs() < 0.02, "{a0:?} {a1:?}");
    assert!((a2.1 + a2.3 - a1.1).abs() < 0.02, "{a1:?} {a2:?}");
    // only the top segment is rounded (Modern rounds bars)
    assert!(a2.4 > 0.0 && a0.4 == 0.0 && a1.4 == 0.0, "{r:?}");
    // row b: the negative segment hangs below zero, where b0 starts
    let (b0, b1) = (r[1], r[3]);
    let zero = b0.1 + b0.3;
    assert!((b1.1 - zero).abs() < 0.02, "{b0:?} {b1:?}");
    // the y domain holds the stacked total (190 for a), not only the largest value
    let top = |v: &(f64, f64, f64, f64, f64)| v.1;
    assert!(top(&a2) < top(&a0) - 50.0);
    // grouped bars beside a stack take a slot of their own
    let g = parse(&json!({"marks": [
        {"type": "bar", "y": "value", "stack": true},
        {"type": "bar", "y": "value.1", "stack": true},
        {"type": "bar", "y": "value.2"}
    ]}))
    .unwrap();
    let r = bar_rects(&layout(&g, &d, 300.0, 200.0));
    assert!(r[0].0 == r[2].0 && r[4].0 > r[0].0 + r[0].2 - 0.02, "{r:?}");
}

/// The polygons of a layout, each as its points.
fn polys(p: &[Prim]) -> Vec<Vec<(f64, f64)>> {
    p.iter()
        .filter_map(|x| match x {
            Prim::Poly { points, .. } => Some(points.clone()),
            _ => None,
        })
        .collect()
}

/// A layer's upper and lower ends at `x` (a layer lists its ends one way, then its bases back).
fn ends_at(poly: &[(f64, f64)], x: f64) -> (f64, f64) {
    let ys = || poly.iter().filter(|p| (p.0 - x).abs() < 0.02).map(|p| p.1);
    (
        ys().fold(f64::INFINITY, f64::min),
        ys().fold(f64::NEG_INFINITY, f64::max),
    )
}

/// G105: a stacked area stands on the ones before it, positive and negative values apart, and
/// the stacked line of the same measure runs along its edge.
#[test]
fn stacked_areas_pile_up_and_their_lines_follow_the_edges() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "c"], "values": [[10, 20, 15], [30, 10, 25], [-5, 8, -10]]}),
    );
    let s = parse(&json!({"marks": [
        {"type": "area", "y": "value", "stack": true},
        {"type": "area", "y": "value.1", "stack": true},
        {"type": "area", "y": "value.2", "stack": true},
        {"type": "line", "y": "value", "stack": true},
        {"type": "line", "y": "value.1", "stack": true}
    ]}))
    .unwrap();
    let p = layout(&s, &d, 300.0, 200.0);
    let a = polys(&p);
    // the third measure changes side twice: its rise, then its falls, flat at b between them
    assert_eq!(a.len(), 4, "{a:?}");
    let xs: Vec<f64> = a[0].iter().take(3).map(|q| q.0).collect();
    let zero = ends_at(&a[0], xs[0]).1;
    for x in &xs {
        assert!(
            (ends_at(&a[1], *x).1 - ends_at(&a[0], *x).0).abs() < 0.02,
            "{a:?}"
        );
    }
    // the rise stands on the second layer; the falls hang from zero
    assert!((ends_at(&a[2], xs[1]).1 - ends_at(&a[1], xs[1]).0).abs() < 0.02);
    assert!(a[3].iter().all(|q| q.1 >= zero - 0.02), "{a:?}");
    let low = |i: usize| ends_at(&a[3], xs[i]).1;
    assert!(
        low(1) < zero + 0.02 && low(0) > zero + 1.0 && low(2) > low(0),
        "{a:?}"
    );
    let lines: Vec<Vec<(f64, f64)>> = p
        .iter()
        .filter_map(|q| match q {
            Prim::Path { points, .. } => Some(points.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(lines[0], a[0][..3]);
    assert_eq!(lines[1], a[1][..3]);
}

/// G105: a missing value breaks its own layer and adds nothing to the ones above it; a point
/// alone between missing ones is still drawn.
#[test]
fn a_missing_value_breaks_its_layer_only() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "c", "d"], "values": [[10, 20, null, 15], [5, 5, 5, 5]]}),
    );
    let s = parse(&json!({"marks": [
        {"type": "area", "y": "value", "stack": true},
        {"type": "area", "y": "value.1", "stack": true}
    ]}))
    .unwrap();
    let (p, hits) = layout_hits(&s, &d, 300.0, 200.0, &crate::look::theme_json(&[]));
    let a = polys(&p);
    assert_eq!((a.len(), a[0].len(), a[1].len()), (2, 4, 8), "{a:?}");
    // the layer above comes down to zero at c
    let (zero, x) = (ends_at(&a[0], a[0][0].0).1, a[1][2].0);
    assert!((ends_at(&a[1], x).1 - zero).abs() < 0.02, "{a:?}");
    // d, alone, is an upright stroke from zero up to where the layer above starts
    let up = p
        .iter()
        .find_map(|q| match q {
            Prim::Line { x1, y1, x2, y2, .. } if x1 == x2 => Some((*x1, *y1, *y2)),
            _ => None,
        })
        .expect("a stroke");
    assert!((up.1 - zero).abs() < 0.02 && (up.2 - ends_at(&a[1], up.0).1).abs() < 0.02);
    // every value has its data point, the missing one has none
    assert_eq!(hits.iter().filter(|h| h.row == 2).count(), 1);
    assert_eq!(hits.len(), 7);
}

/// G105: a sorted band scale lays its rows out in the sort's order (a row without the value
/// last), and the data points it draws keep their data row.
#[test]
fn a_sorted_band_scale_orders_its_rows_and_keeps_their_points() {
    let d = SpecData::from_json(&json!({"categories": ["a", "b", "c", "d"], "values": [[5, null, 9, 1]]}));
    let s =
        parse(&json!({"x": {"sort": {"field": "value", "order": "descending"}}, "marks": [{"type": "bar"}]}))
            .unwrap();
    let (p, hits) = layout_hits(&s, &d, 300.0, 200.0, &crate::look::theme_json(&[]));
    let r = bar_rects(&p);
    assert_eq!(r.len(), 3);
    // left to right: c (9), a (5), d (1)
    assert!(r[0].0 < r[1].0 && r[1].0 < r[2].0);
    assert!(r[0].3 > r[1].3 && r[1].3 > r[2].3, "{r:?}");
    let rows: Vec<usize> = hits.iter().filter(|h| !h.label).map(|h| h.row).collect();
    assert_eq!(rows, [2, 0, 3]);
    // the band labels follow: c, a, d, then b (no value) last
    let labels: Vec<String> = p
        .iter()
        .filter_map(|x| match x {
            Prim::Text {
                text,
                anchor: "middle",
                ..
            } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["c", "a", "d", "b"]);
    // by category, ascending: numbers before texts
    let mixed = SpecData::from_json(&json!({"categories": ["b", 3, "a", 1], "values": [[1, 2, 3, 4]]}));
    let s = parse(&json!({"x": {"sort": {"field": "category"}}, "marks": [{"type": "bar"}]})).unwrap();
    let (_, hits) = layout_hits(&s, &mixed, 300.0, 200.0, &crate::look::theme_json(&[]));
    let rows: Vec<usize> = hits.iter().filter(|h| !h.label).map(|h| h.row).collect();
    assert_eq!(rows, [3, 1, 2, 0]);
}

/// A colour by value of one category of 40 is the darkest, and of zeros alone the lightest: a grid without a risk looked like the
/// worst one (G534).
#[test]
fn a_colour_scale_of_zeros_is_the_lightest() {
    let s = json!({"marks": [{"type": "bar", "y": {"value": 1}, "color": {"field": "value", "range": ["#FFFFFF", "#000000"]}}]});
    let s = parse(&s).unwrap();
    let fills = |values: Value| -> Vec<String> {
        let n = values.as_array().unwrap().len();
        let d = json!({"categories": (0..n).collect::<Vec<_>>(), "values": [values]});
        let p = layout(&s, &SpecData::from_json(&d), 300.0, 200.0);
        let fill = |x: &Prim| x.json()["fill"].as_str().map(str::to_uppercase);
        let fills = p.iter().filter_map(fill);
        fills.filter(|f| f == "#FFFFFF" || f == "#000000").collect()
    };
    let (one, zeros) = (fills(json!([40])), fills(json!([0, 0, 0])));
    assert!(one.contains(&"#000000".to_string()), "{one:?}");
    assert!(
        zeros.len() >= 3 && !zeros.contains(&"#000000".to_string()),
        "{zeros:?}"
    );
}

#[test]
fn stacking_and_sorting_are_checked() {
    for (sp, want) in [
        (
            json!({"marks": [{"type": "point", "stack": true}]}),
            "marks[0].stack: only bars, areas and lines stack",
        ),
        (
            json!({"marks": [{"type": "area", "x": {"value": "a"}, "stack": true}]}),
            "marks[0].x: a stacked area or line takes",
        ),
        (
            json!({"marks": [{"type": "bar", "y2": 5, "stack": true}]}),
            "marks[0]: a stacked mark takes",
        ),
        (
            json!({"marks": [{"type": "bar", "y": {"value": 5}, "stack": true}]}),
            "marks[0]: a stacked mark takes",
        ),
        (json!({"marks": [{"type": "bar", "stack": 1}]}), "marks[0].stack"),
        (
            json!({"x": {"scale": "linear", "sort": {"field": "value"}}, "marks": [{"type": "point"}]}),
            "spec.x.sort: only a band scale",
        ),
        (
            json!({"y": {"sort": {"field": "value"}}, "marks": [{"type": "bar"}]}),
            "spec.y.sort: only the x axis",
        ),
        (
            json!({"x": {"sort": {"field": "value", "order": "up"}}, "marks": [{"type": "bar"}]}),
            "spec.x.sort.order",
        ),
        (json!({"x": {"sort": "value"}}), "spec.x.sort: {field, order?}"),
    ] {
        let e = parse(&sp).unwrap_err();
        assert!(e.starts_with(want), "{sp}: {e}");
    }
}

/// The text primitives whose anchor is `anchor`.
fn texts(p: &[Prim], anchor: &str) -> Vec<(f64, f64, String)> {
    p.iter()
        .filter_map(|x| match x {
            Prim::Text {
                x,
                y,
                text,
                anchor: a,
                ..
            } if *a == anchor => Some((*x, *y, text.clone())),
            _ => None,
        })
        .collect()
}

/// G105: with a field in the `facet` role the spec is drawn once per value, in a grid of titled
/// panels; shared scales give equal values equal bars across panels, independent ones fit each
/// panel; the points keep their data row.
#[test]
fn small_multiples_draw_a_panel_per_facet_value() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "a", "b"], "values": [[1, 2, 100, 200]],
        "facets": ["East", "East", "West", "West"]}),
    );
    let theme = crate::look::theme_json(&[]);
    let s = parse(&json!({"marks": [{"type": "bar"}]})).unwrap();
    let (p, hits) = layout_hits(&s, &d, 400.0, 200.0, &theme);
    let r = bar_rects(&p);
    assert_eq!(r.len(), 4, "{r:?}");
    // two panels side by side, each titled with its value
    let titles: Vec<String> = texts(&p, "middle").into_iter().map(|t| t.2).collect();
    assert!(
        titles.contains(&"East".to_string()) && titles.contains(&"West".to_string()),
        "{titles:?}"
    );
    assert!(r[0].0 < 200.0 && r[2].0 > 200.0, "{r:?}");
    // the bars keep their data row
    let rows: Vec<usize> = hits.iter().filter(|h| !h.label).map(|h| h.row).collect();
    assert_eq!(rows, [0, 1, 2, 3]);
    // shared: West's 200 is far taller than East's 2
    assert!(r[3].3 > 20.0 * r[1].3, "{r:?}");
    // independent: each panel's tallest bar fills its plot alike
    let s = parse(&json!({"facet": {"scales": "independent"}, "marks": [{"type": "bar"}]})).unwrap();
    let r = bar_rects(&layout_hits(&s, &d, 400.0, 200.0, &theme).0);
    assert!((r[1].3 - r[3].3).abs() < 1.0, "{r:?}");
    // one column: the second panel lies below the first
    let s = parse(&json!({"facet": {"columns": 1}, "marks": [{"type": "bar"}]})).unwrap();
    let r = bar_rects(&layout_hits(&s, &d, 400.0, 300.0, &theme).0);
    assert!(r[2].1 > r[0].1 + r[0].3, "{r:?}");
}

/// A category keeps its colour from one panel to the next when each has its own scales, and so its own
/// categories.
#[test]
fn a_category_has_one_colour_in_every_panel() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "b", "c"], "values": [[1, 2, 3, 4]],
        "facets": ["East", "East", "West", "West"]}),
    );
    let s = json!({"facet": {"scales": "independent"}, "marks": [{"type": "bar", "color": {"field": "category"}}]});
    let (p, _) = layout_hits(
        &parse(&s).unwrap(),
        &d,
        400.0,
        200.0,
        &crate::look::theme_json(&[]),
    );
    let fills: Vec<String> = p
        .iter()
        .filter_map(|x| match x {
            Prim::Rect { fill, deco, .. } if deco.role.is_empty() => Some(fill.clone()),
            _ => None,
        })
        .collect();
    // (the four bars, then the legend's marks)
    assert_eq!(fills.len(), 4 + 3, "{fills:?}");
    assert_eq!(fills[1], fills[2], "b in both panels: {fills:?}");
    assert!(
        fills[0] != fills[1] && fills[3] != fills[2] && fills[0] != fills[3],
        "{fills:?}"
    );
}

/// A highlighted area, alone or stacked, draws its part over its dimmed whole.
#[test]
fn a_highlighted_area_draws_its_part_over_its_whole() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "c"], "values": [[100, 200, 400], [50, 50, 50]],
        "highlights": [[50, 100, 200], [null, null, null]]}),
    );
    for marks in [
        json!([{"type": "area", "y": "value"}]),
        json!([{"type": "area", "y": "value", "stack": true}, {"type": "area", "y": "value.1", "stack": true}]),
    ] {
        let s = parse(&json!({ "marks": marks })).unwrap();
        // the height and the opacity of each area of the first value, whole then part
        let tall: Vec<(f64, f64)> = layout(&s, &d, 300.0, 200.0)
            .iter()
            .filter_map(|x| match x {
                Prim::Poly { points, opacity, .. } => {
                    let ys = points.iter().map(|q| q.1);
                    Some((
                        ys.clone().fold(f64::MIN, f64::max) - ys.fold(f64::MAX, f64::min),
                        *opacity,
                    ))
                }
                _ => None,
            })
            .collect();
        let (whole, part) = (tall[0], tall[1]);
        assert!((part.0 * 2.0 - whole.0).abs() < 1.0, "{tall:?}");
        assert!(whole.1 < part.1, "the whole is dimmed: {tall:?}");
        // a report that holds a version before 2.6.0.0 draws it whole, as that version does in Power BI
        let mut theme = crate::look::theme_json(&[]);
        theme["whole_areas"] = json!(true);
        let (before, _) = layout_hits(&s, &d, 300.0, 200.0, &theme);
        let areas = |p: &[Prim]| p.iter().filter(|x| matches!(x, Prim::Poly { .. })).count();
        assert!(areas(&before) < tall.len());
        // the other value has no highlighted part: it is only dimmed
        assert!(tall.iter().skip(2).all(|t| t.1 < part.1), "{tall:?}");
    }
}

/// G105: a mark whose `y` names the right axis is drawn on a scale of its own, with its ticks on
/// the right of the plot.
#[test]
fn a_mark_on_the_right_axis_has_its_own_scale() {
    let d = SpecData::from_json(&json!({"categories": ["a", "b"], "values": [[100, 200], [0.1, 0.2]]}));
    let point_y = |s: &Spec| -> Vec<f64> {
        layout(s, &d, 300.0, 200.0)
            .iter()
            .filter_map(|x| match x {
                Prim::Circle { cy, .. } => Some(*cy),
                _ => None,
            })
            .collect()
    };
    let left = parse(&json!({"marks": [{"type": "bar"}, {"type": "point", "y": "value.1"}]})).unwrap();
    let right = parse(
        &json!({"marks": [{"type": "bar"}, {"type": "point", "y": {"field": "value.1", "axis": "right"}}]}),
    )
    .unwrap();
    let (l, r) = (point_y(&left), point_y(&right));
    // on the left scale both points lie on the baseline; on their own scale they spread
    assert!((l[0] - l[1]).abs() < 1.0, "{l:?}");
    assert!(r[0] - r[1] > 50.0, "{r:?}");
    // the right ticks start right of the plot, the left ones end left of it
    let p = layout(&right, &d, 300.0, 200.0);
    let (ends, starts) = (texts(&p, "end"), texts(&p, "start"));
    assert!(
        !starts.is_empty() && starts.iter().all(|t| t.0 > 250.0),
        "{starts:?}"
    );
    assert!(ends.iter().all(|t| t.0 < 50.0), "{ends:?}");
}

/// G105: a 100 % stack draws each row's segments as shares, so every row's stack is as tall,
/// and its axis is written in percent.
#[test]
fn a_percent_stack_fills_every_row_alike() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b"], "values": [[10, 300], [30, 100]], "locale": "fr"}),
    );
    let s = parse(&json!({"marks": [
        {"type": "bar", "y": "value", "stack": "percent"},
        {"type": "bar", "y": "value.1", "stack": "percent"}
    ]}))
    .unwrap();
    let p = layout(&s, &d, 300.0, 200.0);
    let r = bar_rects(&p);
    let total = |i: usize| r[i].3 + r[i + 2].3;
    assert!((total(0) - total(1)).abs() < 0.05, "{r:?}");
    // a's first segment is a quarter of its stack, b's three quarters
    assert!(r[1].3 > 2.5 * r[0].3, "{r:?}");
    assert!(
        texts(&p, "end").iter().all(|t| t.2.ends_with("\u{a0}%")),
        "{:?}",
        texts(&p, "end")
    );
}

/// G105: the layers of a stack are drawn before the lines and labels of any of them, so an
/// opaque layer (high contrast) hides none.
#[test]
fn stacked_areas_are_drawn_under_every_line_and_label() {
    let d = SpecData::from_json(&json!({"categories": ["a", "b"], "values": [[10, 20], [5, 5]]}));
    let s = parse(&json!({"x": {"axis": false}, "y": {"axis": false}, "marks": [
        {"type": "area", "stack": true, "label": "value"}, {"type": "line", "stack": true}]}))
    .unwrap();
    let p = layout(&s, &d, 300.0, 200.0);
    let last = p.iter().rposition(|q| matches!(q, Prim::Poly { .. }));
    let over = p
        .iter()
        .position(|q| matches!(q, Prim::Path { .. } | Prim::Text { .. }));
    assert_eq!(polys(&p).len(), 2);
    assert!(last < over, "{p:?}");
}

/// G105: areas and lines of a 100 % stack fill every row; a sort by the stack counts an area
/// and the line on its edge once.
#[test]
fn percent_areas_fill_every_row_and_sort_by_their_total() {
    let d =
        SpecData::from_json(&json!({"categories": ["a", "b", "c"], "values": [[10, 300, 7], [30, 100, 1]]}));
    let s = parse(&json!({"marks": [
        {"type": "area", "y": "value", "stack": "percent"},
        {"type": "area", "y": "value.1", "stack": "percent"}
    ]}))
    .unwrap();
    let a = polys(&layout(&s, &d, 300.0, 200.0));
    let tops: Vec<f64> = a[1].iter().take(3).map(|q| q.1).collect();
    assert!(tops.iter().all(|y| (y - tops[0]).abs() < 0.02), "{tops:?}");
    // b's total is 1 + 10; counting the line's measure twice would put a's 6 + 2 first
    let d = SpecData::from_json(&json!({"categories": ["a", "b"], "values": [[6, 1], [2, 10]]}));
    let s = parse(
        &json!({"x": {"sort": {"field": "stack", "order": "descending"}}, "marks": [
            {"type": "area", "y": "value", "stack": true},
            {"type": "area", "y": "value.1", "stack": true},
            {"type": "line", "y": "value", "stack": true}
        ]}),
    )
    .unwrap();
    let (_, hits) = layout_hits(&s, &d, 300.0, 200.0, &crate::look::theme_json(&[]));
    assert_eq!(hits.first().map(|h| h.row), Some(1));
}

/// G105: `x.sort {field: "stack"}` orders the rows by their stacked bars' total.
#[test]
fn sorting_by_the_stack_orders_rows_by_their_total() {
    let d = SpecData::from_json(
        &json!({"categories": ["a", "b", "c"], "values": [[5, 1, 2], [1, 1, 9], [0, 100, 0]]}),
    );
    let s = parse(
        &json!({"x": {"sort": {"field": "stack", "order": "descending"}}, "marks": [
            {"type": "bar", "y": "value", "stack": true},
            {"type": "bar", "y": "value.1", "stack": true},
            {"type": "bar", "y": "value.2"}
        ]}),
    )
    .unwrap();
    let (_, hits) = layout_hits(&s, &d, 300.0, 200.0, &crate::look::theme_json(&[]));
    let rows: Vec<usize> = hits.iter().filter(|h| !h.label).map(|h| h.row).collect();
    // totals of the stack: a 6, b 2, c 11 (the grouped bar is not in it)
    assert_eq!(rows.get(..3), Some(&[2, 0, 1][..]), "{rows:?}");
}

#[test]
fn small_multiples_axes_and_percent_stacks_are_checked() {
    for (sp, want) in [
        (
            json!({"facet": {"columns": 0}, "marks": [{"type": "bar"}]}),
            "spec.facet.columns",
        ),
        (
            json!({"facet": {"scales": "own"}, "marks": [{"type": "bar"}]}),
            "spec.facet.scales",
        ),
        (
            json!({"facet": 3, "marks": [{"type": "bar"}]}),
            "spec.facet: an object",
        ),
        (
            json!({"y2": {}, "marks": [{"type": "bar"}]}),
            "spec.y2: no mark reads the right axis",
        ),
        (
            json!({"y2": {"sort": {"field": "value"}}, "marks": [{"type": "bar"}]}),
            "spec.y2.sort",
        ),
        (
            json!({"marks": [{"type": "line", "y": {"field": "value", "axis": 1}}]}),
            "marks[0].y.axis: left or right",
        ),
        (
            json!({"marks": [{"type": "line", "y2": {"value": 1, "axis": "right"}}]}),
            "marks[0].y2: unknown key `axis`",
        ),
        (
            json!({"marks": [{"type": "bar", "stack": true, "y": {"field": "value", "axis": "right"}}]}),
            "marks[0].y.axis: stacked marks use the left axis",
        ),
        (
            json!({"marks": [{"type": "bar", "stack": true}, {"type": "bar", "y": "value.1", "stack": "percent"}]}),
            "marks[1].stack: every stacked mark",
        ),
        (
            json!({"marks": [{"type": "bar", "stack": "percent"}, {"type": "point", "y": "value.1"}]}),
            "marks[1]: the left axis of a 100 % stack is in percent",
        ),
        (
            json!({"marks": [{"type": "bar", "stack": "yes"}]}),
            "marks[0].stack: true, false or \"percent\"",
        ),
        (
            json!({"x": {"sort": {"field": "stack"}}, "marks": [{"type": "bar"}]}),
            "spec.x.sort.field: `stack` sorts",
        ),
        (
            json!({"x": {"sort": {"field": "sum"}}, "marks": [{"type": "bar"}]}),
            "spec.x.sort.field: `category`",
        ),
    ] {
        let e = parse(&sp).unwrap_err();
        assert!(e.starts_with(want), "{sp}: {e}");
    }
    // allowed: a percent stack with a mark on the right axis and a rule at a share
    parse(&json!({"marks": [{"type": "bar", "stack": "percent"}, {"type": "line", "y": {"field": "value.1", "axis": "right"}},
        {"type": "rule", "y": {"value": 50}}]}))
    .unwrap();
}

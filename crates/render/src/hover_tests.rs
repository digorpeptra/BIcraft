use super::*;
use crate::hits::hit_at;

fn mark(visual: &str, shape: HitShape, name: &str) -> Hit {
    Hit {
        visual: visual.into(),
        shape,
        action: HitAction::Send {
            action: std::sync::Arc::new(
                json!({"action": "select", "page": "p", "visual": visual, "point": [{"c": 0, "v": name}]}),
            ),
            ctrl: true,
        },
        tip: vec![("Name".into(), name.into())],
        tip_head: None,
        tip_marks: Vec::new(),
        item: None,
        check: None,
        cell: None,
        stop: None,
    }
}

fn area(visual: &str, x: f32, y: f32, w: f32, h: f32) -> Hit {
    Hit {
        action: HitAction::None,
        tip: Vec::new(),
        ..mark(visual, HitShape::Rect { x, y, w, h }, "")
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> HitShape {
    HitShape::Rect { x, y, w, h }
}

fn read(hits: &[Hit], x: f32, y: f32) -> Option<String> {
    let index = Index::new(hits, 400.0, 300.0);
    let h = index.hover(hits, &[], x, y)?;
    h.tip().1.first().map(|r| r.1.clone())
}

/// A thin column, a flat one and a dot are read from a few pixels away, the nearest first; what
/// is right under the pointer comes before, a wide column keeps its edges, and a click there
/// lands on no mark.
#[test]
fn a_small_mark_is_read_from_a_few_pixels_away() {
    let hits = [
        area("a", 0.0, 0.0, 400.0, 300.0),
        mark("a", rect(100.0, 50.0, 1.0, 200.0), "thin"),
        mark("a", rect(108.0, 50.0, 1.0, 200.0), "next"),
        mark("a", rect(200.0, 150.0, 40.0, 0.5), "flat"),
        mark("a", rect(300.0, 50.0, 40.0, 200.0), "wide"),
        mark(
            "a",
            HitShape::Circle {
                cx: 343.0,
                cy: 100.0,
                r: 2.0,
            },
            "dot",
        ),
    ];
    for (x, y, want) in [
        (103.0, 100.0, Some("thin")),
        (106.0, 100.0, Some("next")),
        (220.0, 147.0, Some("flat")),
        (339.0, 100.0, Some("wide")),
        (347.0, 101.0, Some("dot")),
        (297.0, 100.0, None),
        (103.0 + REACH * 3.0, 100.0, None),
    ] {
        assert_eq!(read(&hits, x, y).as_deref(), want, "at {x}, {y}");
    }
    assert_eq!(hit_at(&hits, 103.0, 100.0).map(|h| h.tip.len()), Some(0));
}

/// A visual over another keeps the pointer from the small marks under it.
#[test]
fn a_visual_on_top_hides_the_marks_below() {
    let mut hits = vec![mark("a", rect(100.0, 50.0, 1.0, 200.0), "thin")];
    assert_eq!(read(&hits, 103.0, 100.0).as_deref(), Some("thin"));
    hits.push(area("b", 102.0, 0.0, 200.0, 300.0));
    assert_eq!(read(&hits, 103.0, 100.0), None);
}

/// A slice too thin to aim at is read from beside it; so are the shapes' distances.
#[test]
fn distances_are_to_the_shapes_edge() {
    let slice = HitShape::Sector {
        cx: 0.0,
        cy: 0.0,
        r0: 0.0,
        r1: 100.0,
        a0: 0.0,
        a1: 0.01,
    };
    // straight up from the centre, 3 px to the left
    assert!((slice.distance(-3.0, -50.0) - 3.0).abs() < 0.1);
    assert!((slice.distance(0.3, -104.0) - 4.0).abs() < 0.1);
    assert!(slice.thickness() < SMALL);
    let square = HitShape::Polygon {
        rings: vec![vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]],
    };
    assert_eq!(square.distance(5.0, 5.0), 0.0);
    assert_eq!(square.distance(5.0, 14.0), 4.0);
}

/// The index answers what looking at every region answers, on overlapping regions of every size
/// and on places off the page; hostile shapes neither panic nor hide the others.
#[test]
fn the_index_finds_the_topmost_region() {
    let mut seed = 7u32;
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((seed >> 16) % n) as f32
    };
    let mut hits = vec![area("a", 0.0, 0.0, 900.0, 700.0)];
    for k in 0..600 {
        let (x, y) = (next(900) - 20.0, next(700) - 20.0);
        let shape = match k % 3 {
            0 => rect(x, y, next(300), next(9)),
            1 => HitShape::Circle {
                cx: x,
                cy: y,
                r: next(30),
            },
            _ => HitShape::Polygon {
                rings: vec![vec![(x, y), (x + next(200), y), (x, y + next(200))]],
            },
        };
        hits.push(mark("a", shape, &k.to_string()));
    }
    hits.push(mark("a", rect(f32::NAN, 0.0, f32::INFINITY, 5.0), "bad"));
    hits.push(mark(
        "a",
        HitShape::Polygon {
            rings: vec![Vec::new()],
        },
        "empty",
    ));
    let index = Index::new(&hits, 900.0, 700.0);
    for _ in 0..4000 {
        let (x, y) = (next(960) - 30.0, next(760) - 30.0);
        assert_eq!(index.hit_at(&hits, x, y), hit_at(&hits, x, y), "at {x}, {y}");
    }
    for (x, y) in [(f32::NAN, 1.0), (1e30, -1e30)] {
        assert!(index.hover(&hits, &[], x, y).is_none());
    }
    assert!(Index::default().hit_at(&hits, 5.0, 5.0).is_none());
}

// ---- the plots of drawn charts --------------------------------------------------------------

fn drawn(visuals: Value) -> crate::PageImage {
    let s = json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p1", "width": 700, "height": 400, "visuals": visuals}]}
    });
    page(&s, false)
}

fn page(s: &Value, high_contrast: bool) -> crate::PageImage {
    let o = crate::RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        high_contrast,
        ..crate::RenderOptions::default()
    };
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    crate::render_page(s, 0, &assets, &crate::FontBook::bundled_only(), &o).unwrap()
}

fn chart(ty: &str, columns: Value, rows: Value) -> Value {
    json!({"name": "c", "type": ty, "x": 10, "y": 10, "width": 640, "height": 360, "title": "",
           "fields": [{"role": "Category", "kind": "column", "table": "T", "name": "Month"}],
           "data": {"status": "ok", "columns": columns, "rows": rows}})
}

fn measures(names: &[(&str, &str)]) -> Value {
    let mut c = vec![json!({"name": "Month", "role": "Category", "kind": "column", "data_type": "string"})];
    c.extend(
        names
            .iter()
            .map(|(n, role)| json!({"name": n, "role": role, "kind": "measure"})),
    );
    Value::Array(c)
}

fn two_lines(ty: &str) -> Value {
    chart(
        ty,
        measures(&[("Sales", "Y"), ("Goal", "Y")]),
        json!([
            ["Jan", 10.0, 20.0],
            ["Feb", 14.0, null],
            ["Mar", 30.0, 25.0],
            ["Apr", 18.0, 22.0]
        ]),
    )
}

/// `(head, rows)` read at a share of the way from stop `k` to the next, halfway down plot `p`.
fn read_at(img: &crate::PageImage, p: usize, k: usize, share: f32) -> (String, Vec<(String, String)>) {
    let plot = &img.plots[p];
    let (a, b) = (plot.stops[k].x, plot.stops[k + 1].x);
    let y = plot.area.1 + plot.area.3 / 2.0;
    let h = img.hover(a + (b - a) * share, y).unwrap();
    let (head, rows, marks) = h.tip();
    assert_eq!(rows.len(), marks.len());
    (head.unwrap_or("").to_string(), rows.to_vec())
}

fn names(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|r| r.0.as_str()).collect()
}

/// G332: anywhere in the plot of a line or area chart the pointer reads the category nearest in
/// x, one row and one dot per line with a value there; outside the plot, nothing; and a click
/// away from the points still lands on none.
#[test]
fn a_line_chart_is_read_from_anywhere_in_its_plot() {
    for ty in [
        "lineChart",
        "areaChart",
        "stackedAreaChart",
        "hundredPercentStackedAreaChart",
    ] {
        let img = drawn(json!([two_lines(ty)]));
        assert_eq!(img.plots.len(), 1, "{ty}");
        assert_eq!(read_at(&img, 0, 0, 0.4).0, "Jan", "{ty}");
        let (head, rows) = read_at(&img, 0, 0, 0.6);
        // a missing value has neither row nor dot
        assert_eq!((head.as_str(), names(&rows)), ("Feb", vec!["Sales"]), "{ty}");
        assert_eq!(img.plots[0].stops[1].dots.len(), 1, "{ty}");
        // the values are the lines' own, stacked or not
        let mar = &img.plots[0].stops[2];
        let want = [
            ("Sales".to_string(), "30".to_string()),
            ("Goal".into(), "25".into()),
        ];
        assert_eq!(mar.rows, want, "{ty}");
        let (x, y, w, h) = img.plots[0].area;
        for (px, py) in [
            (x - 9.0, y + h / 2.0),
            (x + w / 2.0, y + h + 9.0),
            (x + w / 2.0, y - 9.0),
        ] {
            assert!(
                img.hover(px, py).is_none_or(|h| h.tip().1.is_empty()),
                "{ty} at {px}, {py}"
            );
        }
        let (a, b) = (img.plots[0].stops[0].x, img.plots[0].stops[1].x);
        let under = img.hit_at(a + (b - a) * 0.4, y + h / 2.0).unwrap();
        assert!(under.action_for(false).is_none() && under.tip.is_empty(), "{ty}");
    }
}

/// The dots lie on the lines, and a report-page tooltip asks for the line nearest in height.
#[test]
fn a_stop_has_its_lines_points() {
    let img = drawn(json!([two_lines("lineChart")]));
    let (plot, stop) = (&img.plots[0], &img.plots[0].stops[0]);
    for (y, _) in &stop.dots {
        let h = img.hover(stop.x + 12.0, *y).unwrap();
        let (_, top, _, side) = h.hit.unwrap().shape.bounds();
        assert!((top + side / 2.0 - y).abs() < 0.01, "{y}");
        assert!(*y >= plot.area.1 && *y <= plot.area.1 + plot.area.3);
    }
    assert!((stop.dots[0].0 - stop.dots[1].0).abs() > 10.0);
}

/// A legend's lines have one row each, up to what a tooltip shows; every line keeps its dot.
#[test]
fn a_legend_split_lists_its_series() {
    let columns = json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "Site", "role": "Series", "kind": "column", "data_type": "string"},
        {"name": "Sales", "role": "Y", "kind": "measure"}]);
    let rows = |n: usize| -> Value {
        let of = |m: &'static str| (0..n).map(move |s| json!([m, format!("S{s:02}"), s + 1]));
        of("Jan").chain(of("Feb")).collect()
    };
    let img = drawn(json!([chart("lineChart", columns.clone(), rows(3))]));
    let (head, got) = read_at(&img, 0, 0, 0.3);
    assert_eq!((head.as_str(), names(&got)), ("Jan", vec!["S00", "S01", "S02"]));
    let img = drawn(json!([chart("lineChart", columns, rows(20))]));
    let stop = &img.plots[0].stops[0];
    assert_eq!(stop.rows.len(), MAX_ROWS);
    assert!(stop.dots.len() > MAX_ROWS);
}

/// A combo's column under the pointer keeps its own tooltip; above it, the lines are read.
#[test]
fn a_combos_column_comes_before_its_lines() {
    let img = drawn(json!([chart(
        "lineClusteredColumnComboChart",
        measures(&[("Sales", "Y"), ("Rate", "Y2")]),
        json!([["Jan", 10.0, 21.0], ["Feb", 14.0, 24.0], ["Mar", 30.0, 28.0]]),
    )]));
    let stop = &img.plots[0].stops[0];
    let column = img
        .hits
        .iter()
        .find(|h| h.stop.is_none() && !h.tip.is_empty())
        .unwrap();
    let (_, top, _, high) = column.shape.bounds();
    let on = img.hover(stop.x, top + high / 2.0).unwrap();
    assert!(on.stop.is_none());
    assert_eq!(names(on.tip().1), ["Month", "Sales"]);
    let over = img.hover(stop.x + 9.0, top - 25.0).unwrap();
    assert_eq!((over.tip().0, names(over.tip().1)), (Some("Jan"), vec!["Rate"]));
}

/// Each small multiple reads its own panel; a date axis reads the nearest date, whatever the gaps
/// between them.
#[test]
fn panels_and_dates_read_their_own_points() {
    let mut v = chart(
        "lineChart",
        json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Year", "role": "SmallMultiples", "kind": "column", "data_type": "int64"},
               {"name": "Sales", "role": "Y", "kind": "measure"}]),
        json!([
            ["Jan", 2024, 1],
            ["Feb", 2024, 2],
            ["Jan", 2025, 3],
            ["Feb", 2025, 4]
        ]),
    );
    v["format"] = json!({"small_multiples": {"column": 1, "rows": 1, "columns": 2}});
    let img = drawn(json!([v]));
    assert_eq!(img.plots.len(), 2);
    for (p, want) in [(0, "2"), (1, "4")] {
        let (head, rows) = read_at(&img, p, 0, 0.7);
        assert_eq!((head.as_str(), rows[0].1.as_str()), ("Feb", want));
        let stop = &img.plots[p].stops[1];
        let hit = img.hover(stop.x, stop.dots[0].0).unwrap().hit.unwrap();
        let year = json!({"c": 1, "v": 2024 + p});
        assert!(
            hit.action_for(false).unwrap()["point"]
                .as_array()
                .unwrap()
                .contains(&year)
        );
    }
    let mut v = chart(
        "lineChart",
        json!([{"name": "Day", "role": "Category", "kind": "column", "data_type": "dateTime"},
               {"name": "Sales", "role": "Y", "kind": "measure"}]),
        json!([
            ["2026-01-05T00:00:00", 1],
            ["2026-01-06T00:00:00", 2],
            ["2026-01-26T00:00:00", 3]
        ]),
    );
    v["format"] = json!({"x_axis": {"type": "continuous"}});
    let img = drawn(json!([v]));
    let s = &img.plots[0].stops;
    assert!(s[2].x - s[1].x > (s[1].x - s[0].x) * 10.0, "a continuous axis");
    assert_eq!(read_at(&img, 0, 1, 0.45).1[0].1, "2");
    assert_eq!(read_at(&img, 0, 1, 0.55).1[0].1, "3");
}

/// The guide line stands out on what the chart is drawn on: a white page, a dark one, and the
/// high-contrast one.
#[test]
fn the_guide_line_reads_on_the_page_it_is_drawn_on() {
    let lum = |c: [u8; 3]| Rgb(c[0], c[1], c[2]).lum();
    let mut v = two_lines("lineChart");
    v["format"] = json!({"background": {"show": false}});
    for (bg, high) in [("#FFFFFF", false), ("#101820", false), ("#FFFFFF", true)] {
        let s = json!({"version": 1, "model": {"tables": []}, "report": {"theme": null, "pages": [
            {"name": "p1", "width": 700, "height": 400, "background": bg, "visuals": [v]}]}});
        let img = page(&s, high);
        let dark = bg != "#FFFFFF" || high;
        let ground = if high {
            0.0
        } else {
            Rgb::from_value(&json!(bg)).unwrap().lum()
        };
        let line = lum(img.plots[0].guide);
        let ratio = (line.max(ground) + 0.05) / (line.min(ground) + 0.05);
        assert!(
            ratio >= GUIDE_CONTRAST && (line > ground) == dark,
            "{bg} {high}: {ratio}"
        );
    }
}

/// BIcraft's Line / Area+ is read the same way, from left to right and from right to left.
#[test]
fn a_line_area_plus_is_read_from_anywhere_in_its_plot() {
    let v = |direction: &str| {
        json!({"name": "c", "type": "bicraftLineArea", "x": 10, "y": 10, "width": 640, "height": 360,
            "chart_pack": {"kind": "linearea", "options": {"styleDirection": direction}},
            "data": {"status": "ok", "columns": [
                {"name": "Month", "role": "axis", "kind": "column", "data_type": "string"},
                {"name": "Site", "role": "series", "kind": "column", "data_type": "string"},
                {"name": "Sales", "role": "value", "kind": "measure"}],
              "rows": [["Jan", "A", 1], ["Jan", "B", 2], ["Feb", "A", 3], ["Feb", "B", 4], ["Mar", "A", 5]]}})
    };
    for (direction, first) in [("ltr", "Jan"), ("rtl", "Mar")] {
        let img = drawn(json!([v(direction)]));
        assert_eq!(img.plots.len(), 1, "{direction}");
        let (head, rows) = read_at(&img, 0, 0, 0.4);
        assert_eq!(head, first, "{direction}");
        assert!(names(&rows).starts_with(&["A"]), "{rows:?}");
        let feb = &img.plots[0].stops[1];
        assert_eq!(
            feb.rows,
            [("A".to_string(), "3".to_string()), ("B".into(), "4".into())]
        );
        assert_eq!(feb.dots.len(), 2);
        let (x, _, w, _) = img.plots[0].area;
        assert!(
            img.plots[0]
                .stops
                .iter()
                .all(|s| s.x >= x - 0.5 && s.x <= x + w + 0.5)
        );
    }
}

/// Past the points drawn one by one, the lines are read between them all the same: the day nearest in x, each
/// series' value there; and in high contrast the tooltip's dots have the colours the lines are painted in.
#[test]
fn a_line_of_thousands_of_points_is_read_between_them() {
    let rows: Vec<Value> = (0..4_000)
        .map(|i| json!([i, if i % 2 == 0 { "A" } else { "B" }, i]))
        .collect();
    let v = |direction: &str| {
        json!({"name": "c", "type": "bicraftLineArea", "x": 10, "y": 10, "width": 640, "height": 360,
            "chart_pack": {"kind": "linearea", "options": {"styleDirection": direction}},
            "data": {"status": "ok", "columns": [
                {"name": "Day", "role": "axis", "kind": "column", "data_type": "int64"},
                {"name": "Site", "role": "series", "kind": "column", "data_type": "string"},
                {"name": "Sales", "role": "value", "kind": "measure"}], "rows": rows}})
    };
    for direction in ["ltr", "rtl"] {
        let img = drawn(json!([v(direction)]));
        let (x, y, w, h) = img.plots[0].area;
        let at = |share: f32, down: f32| -> (i64, usize) {
            let read = img.hover(x + w * share, y + h * down).unwrap();
            let (head, rows, _) = read.tip();
            assert!(!rows.is_empty() && !read.stop.unwrap().1.dots.is_empty());
            (head.unwrap().replace(',', "").parse().unwrap(), rows.len())
        };
        let (a, b) = (at(0.25, 0.1).0, at(0.75, 0.9).0);
        let (a, b) = if direction == "ltr" { (a, b) } else { (b, a) };
        assert!(
            (800..1_200).contains(&a) && (2_800..3_200).contains(&b),
            "{direction} {a} {b}"
        );
        // (one category every half pixel, not each of the four thousand)
        let n = img.plots[0].stops.len();
        assert!(n > 300 && n < 2_000, "{n}");
    }
    let s = json!({"version": 1, "model": {"tables": []}, "report": {"theme": null, "pages": [
        {"name": "p1", "width": 700, "height": 400, "visuals": [v("ltr"), two_lines("lineChart")]}]}});
    for plot in &page(&s, true).plots {
        for stop in &plot.stops {
            let marks: Vec<_> = stop.marks.iter().flatten().copied().collect();
            assert_eq!(marks, stop.dots.iter().map(|d| d.1).collect::<Vec<_>>());
        }
    }
}

/// The Spec visual's lines and areas are read from anywhere in their plot, each small multiple in its own; a bar
/// keeps its own tooltip.
#[test]
fn a_specs_lines_are_read_from_anywhere_in_their_plot() {
    let v = |marks: Value, facet: bool, style: Value| {
        let mut columns = json!([{"name": "Month", "role": "category", "kind": "column", "data_type": "string"},
            {"name": "Sales", "role": "values", "kind": "measure"}, {"name": "Goal", "role": "values", "kind": "measure"}]);
        let mut rows = json!([["Jan", 1, 4], ["Feb", 2, 5], ["Mar", 3, 6]]);
        if facet {
            columns = json!([columns[0], {"name": "Site", "role": "facet", "kind": "column", "data_type": "string"}, columns[1], columns[2]]);
            rows = json!([
                ["Jan", "A", 1, 4],
                ["Feb", "A", 2, 5],
                ["Jan", "B", 7, 4],
                ["Feb", "B", 8, 5]
            ]);
        }
        json!({"name": "s", "type": "bicraftSpecVisual7F3A9C2E5B1D4E6F8A0C2B4D", "x": 10, "y": 10, "width": 640, "height": 360,
            "spec": {"version": 1, "marks": marks, "style": style},
            "data": {"status": "ok", "columns": columns, "rows": rows}})
    };
    let lines = json!([{"type": "line", "y": "value", "name": "Sales"}, {"type": "area", "y": "value.1", "name": "Goal"}]);
    for (direction, near) in [("ltr", "Jan"), ("rtl", "Mar")] {
        let img = drawn(json!([v(lines.clone(), false, json!({"direction": direction}))]));
        assert_eq!(img.plots.len(), 1, "{direction}");
        let (_, rows) = read_at(&img, 0, 0, 0.4);
        let want = [("Month", near), ("Sales", if near == "Jan" { "1" } else { "3" })];
        assert_eq!(
            rows[..2],
            want.map(|(a, b)| (a.to_string(), b.to_string())),
            "{direction}"
        );
        let stop = &img.plots[0].stops[0];
        assert_eq!((rows.len(), stop.dots.len()), (3, 2), "{direction}");
        let (x, y, w, h) = img.plots[0].area;
        assert!(
            stop.x > x && stop.x < x + w && stop.dots.iter().all(|d| d.0 >= y - 0.5 && d.0 <= y + h + 0.5)
        );
    }
    let img = drawn(json!([v(lines, true, json!({}))]));
    assert_eq!(img.plots.len(), 2);
    for (p, want) in [(0, "2"), (1, "8")] {
        let (_, rows) = read_at(&img, p, 0, 0.7);
        assert!(rows.contains(&("Sales".into(), want.into())), "{rows:?}");
    }
    let both = json!([{"type": "bar", "y": "value.1", "name": "Goal"}, {"type": "line", "y": "value", "name": "Sales"}]);
    let img = drawn(json!([v(both, false, json!({}))]));
    let bar = img
        .hits
        .iter()
        .find(|h| matches!(h.shape, HitShape::Rect { .. }) && !h.tip.is_empty())
        .unwrap();
    let (bx, by, bw, bh) = bar.shape.bounds();
    assert!(img.hover(bx + bw / 2.0, by + bh * 0.9).unwrap().stop.is_none());
    assert!(img.hover(bx + bw + 3.0, by + bh * 0.9).unwrap().stop.is_some());
}

/// A chart turned from right to left (G256) is read where it is drawn: its first category at the
/// right, each point's own region on its category's line.
#[test]
fn a_turned_line_chart_is_read_where_it_is_drawn() {
    let mut v = two_lines("lineChart");
    v["rtl"] = json!(true);
    let img = drawn(json!([v]));
    let plot = &img.plots[0];
    assert!(plot.stops.windows(2).all(|s| s[0].x > s[1].x));
    let (x, _, w, _) = plot.area;
    assert!(plot.stops.iter().all(|s| s.x >= x - 0.5 && s.x <= x + w + 0.5));
    for (k, share, want) in [(0, 0.4, "Jan"), (0, 0.6, "Feb"), (2, 0.4, "Mar"), (2, 0.6, "Apr")] {
        assert_eq!(read_at(&img, 0, k, share).0, want);
    }
    let points: Vec<_> = img.hits.iter().filter_map(|h| Some((h, h.stop?))).collect();
    assert!(!points.is_empty());
    for (h, (_, s)) in points {
        let (x, _, w, _) = h.shape.bounds();
        assert!((x + w / 2.0 - plot.stops[s as usize].x).abs() < 1.0);
    }
}

/// A BIcraft visual on a page read from right to left is turned once, whatever its Style card says.
#[test]
fn a_turned_page_turns_a_bicraft_visual_once() {
    for direction in ["ltr", "rtl"] {
        let img = drawn(json!([
            {"name": "c", "type": "bicraftLineArea", "x": 10, "y": 10, "width": 640, "height": 360, "rtl": true,
             "chart_pack": {"kind": "linearea", "options": {"styleDirection": direction}},
             "data": {"status": "ok", "columns": [
                {"name": "Month", "role": "axis", "kind": "column", "data_type": "string"},
                {"name": "Sales", "role": "value", "kind": "measure"}],
              "rows": [["Jan", 1], ["Feb", 3], ["Mar", 5]]}}
        ]));
        let mut heads: Vec<_> = img.plots[0].stops.iter().map(|s| (s.x, s.head.clone())).collect();
        heads.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(heads[0].1.as_deref(), Some("Mar"), "{direction}");
    }
}

/// A line of thousands of points selects its rows by one region (G1361): a copy of what it selects for each of its
/// segments took the memory of the whole machine.
#[test]
fn a_long_line_keeps_what_it_selects_once() {
    let rows: Vec<Value> = (0..3_200)
        .map(|i| json!([i, if i % 2 == 0 { "A" } else { "B" }, i * 37 % 101]))
        .collect();
    let img = drawn(json!([
        {"name": "c", "type": "bicraftLineArea", "x": 10, "y": 10, "width": 640, "height": 360,
         "chart_pack": {"kind": "linearea", "options": {}},
         "data": {"status": "ok", "columns": [
            {"name": "Day", "role": "axis", "kind": "column", "data_type": "int64"},
            {"name": "Site", "role": "series", "kind": "column", "data_type": "string"},
            {"name": "Sales", "role": "value", "kind": "measure"}],
          "rows": rows}}
    ]));
    let points = |h: &crate::hits::Hit| match &h.action {
        // (a list, or past 200 a set: one bit a row in hexadecimal)
        crate::hits::HitAction::Send { action, .. } => {
            match (&action["points"], action["points"]["rows"].as_str()) {
                (Value::Array(list), _) => list.len(),
                (_, Some(bits)) => bits
                    .chars()
                    .filter_map(|c| c.to_digit(16))
                    .map(|d| d.count_ones() as usize)
                    .sum(),
                _ => 0,
            }
        }
        _ => 0,
    };
    let kept: usize = img.hits.iter().map(points).sum();
    assert!(
        kept > 0 && kept <= rows.len(),
        "{kept} points for {} rows",
        rows.len()
    );
    // and the line is still under the pointer from one end to the other
    let line = img.hits.iter().find(|h| points(h) > 0).unwrap();
    let (x, _, w, _) = line.shape.bounds();
    let (_, y, _, h) = img.plots.first().map_or(line.shape.bounds(), |p| p.area);
    for share in [0.1, 0.5, 0.9] {
        let at = x + w * share;
        assert!(
            (0..h as usize).any(|k| line.shape.contains(at, y + k as f32)),
            "{share}"
        );
    }
}

/// Over ten thousand points the pointer looks at the few around it, and finds the one on top: counted, not timed.
#[test]
fn the_pointer_looks_at_the_points_around_it_alone() {
    let rows: Vec<Value> = (0..10_000)
        .map(|i| json!([format!("P{i}"), i * 7919 % 10_007, i * 104_729 % 9_973]))
        .collect();
    let columns = json!([
        {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "X", "role": "X", "kind": "measure", "data_type": "double"},
        {"name": "Y", "role": "Y", "kind": "measure", "data_type": "double"}
    ]);
    let img = drawn(json!([chart("scatterChart", columns, json!(rows))]));
    let marks = |h: &&Hit| matches!(h.shape, HitShape::Circle { .. });
    assert_eq!(img.hits.iter().filter(marks).count(), 10_000);
    let index = Index::new(&img.hits, img.width as f32, img.height as f32);
    let mut most = 0;
    for h in img.hits.iter().filter(marks).step_by(97) {
        let HitShape::Circle { cx, cy, .. } = h.shape else {
            continue;
        };
        let looked = index.cell(cx, cy).len() + index.wide.len();
        most = most.max(looked);
        assert_eq!(index.hit_at(&img.hits, cx, cy), hit_at(&img.hits, cx, cy));
    }
    // (spread evenly, a cell of the index and the points that reach it are a small part of the plot)
    assert!(most > 0 && most < 10_000 / 20, "{most} regions looked at");
}

/// Points asked for one by one are all drawn, past the most rows another visual reads.
#[test]
fn every_point_asked_for_is_drawn() {
    let n = crate::cuts::MAX_ROWS + 500;
    let rows: Vec<Value> = (0..n)
        .map(|i| json!([format!("P{i}"), i * 7919 % 10_007, i * 104_729 % 9_973]))
        .collect();
    let columns = json!([
        {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "X", "role": "X", "kind": "measure", "data_type": "double"},
        {"name": "Y", "role": "Y", "kind": "measure", "data_type": "double"}
    ]);
    let mut v = chart("scatterChart", columns, json!(rows));
    v["data"]["scatter"] = json!({"mode": "points", "points": n, "x": 1, "y": 2});
    let img = drawn(json!([v]));
    // (points drawn over others answer the pointer: the last of all among them)
    let last = json!(format!("P{}", n - 1));
    let of =
        |h: &&Hit| matches!(&h.action, HitAction::Send { action, .. } if action["point"][0]["v"] == last);
    let h = img.hits.iter().find(of).unwrap();
    let HitShape::Circle { cx, cy, .. } = h.shape else {
        panic!("{:?}", h.shape)
    };
    assert_eq!(hit_at(&img.hits, cx, cy).map(|h| &h.action), Some(&h.action));
    // no more of them than can be told apart: each has its words, and the last ones are not left out
    let marks = |h: &&Hit| matches!(h.shape, HitShape::Circle { .. });
    let held = img.hits.iter().filter(marks).count();
    assert!(held > crate::crowd::MANY && held < n, "{held}");
}

/// A heat map whose points are all in its cells has no row of its own, and is drawn.
#[test]
fn a_heat_map_without_a_point_apart_is_drawn() {
    let v = crate::pdf_tests::heat_map();
    let cells = |rows: Value| {
        let mut v = v.clone();
        v["data"]["rows"] = rows;
        let img = drawn(json!([v]));
        let cell = |h: &&Hit| matches!(&h.action, HitAction::Send { action, .. } if action["points"]["cell"].is_array());
        img.hits.iter().filter(cell).count()
    };
    assert_eq!(cells(json!([])), 2);
    assert_eq!(cells(json!([["P", 80, 45]])), 2);
}

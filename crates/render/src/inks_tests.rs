use std::collections::{BTreeSet, HashMap, HashSet};

use super::*;
use crate::canvas::ContrastScope;
use crate::chart_pack::layout;
use crate::spec::Deco;

fn square(ink: Ink) -> Prim {
    Prim::Rect {
        x: 4.0,
        y: 4.0,
        w: 52.0,
        h: 52.0,
        fill: "#4A5BE8".into(),
        opacity: 1.0,
        deco: Deco::default(),
    }
    .inked(ink)
}

fn dot(ink: Ink) -> Prim {
    Prim::Circle {
        cx: 30.0,
        cy: 30.0,
        r: 12.0,
        fill: "#4A5BE8".into(),
        opacity: 1.0,
        deco: Deco::default(),
    }
    .inked(ink)
}

fn wire(ink: Ink) -> Prim {
    Prim::Path {
        points: vec![(2.0, 30.0), (58.0, 30.0)],
        stroke: "#4A5BE8".into(),
        width: 2.0,
        ink: Ink::Plain,
    }
    .inked(ink)
}

/// The pixels `p` leaves on a small page in high contrast.
fn pixels(p: &Prim) -> Vec<u8> {
    let _on = ContrastScope::new(true);
    let mut cv = Canvas::new(60.0, 60.0, 1.0).unwrap();
    assert!(draw(&mut cv, p, 1.0), "{p:?}");
    cv.pm.data().to_vec()
}

fn drawn(pixels: &[u8]) -> usize {
    pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] > 128 && p[..3].iter().any(|c| *c > 128))
        .count()
}

/// Two series, lines or groups never look the same: fills, dashes and shapes differ until they
/// repeat, and with one colour for all of them.
#[test]
fn each_series_has_its_own_drawing() {
    for (what, all) in [
        (
            "fills",
            (0..8).map(|n| pixels(&square(Ink::Hatch(n)))).collect::<Vec<_>>(),
        ),
        ("dashes", (0..6).map(|n| pixels(&wire(Ink::Dash(n)))).collect()),
        ("shapes", (0..8).map(|n| pixels(&dot(Ink::Shape(n)))).collect()),
        (
            "pairs",
            vec![pixels(&dot(Ink::Hollow)), pixels(&dot(Ink::Shape(0)))],
        ),
    ] {
        let distinct: BTreeSet<&Vec<u8>> = all.iter().collect();
        assert_eq!(distinct.len(), all.len(), "{what}");
    }
}

/// A larger value is a larger square, the lowest still seen.
#[test]
fn a_value_is_the_size_of_its_square() {
    let sizes: Vec<usize> = [0.0, 0.25, 0.5, 1.0]
        .iter()
        .map(|t| drawn(&pixels(&square(Ink::Size(*t)))))
        .collect();
    assert!(sizes[0] > 0 && sizes.windows(2).all(|w| w[0] < w[1]), "{sizes:?}");
}

/// A larger value is a higher stripe, standing on the foot of its band.
#[test]
fn a_value_is_the_height_of_its_stripe() {
    let stripes: Vec<Vec<u8>> = [0.0, 0.5, 1.0]
        .iter()
        .map(|t| pixels(&square(Ink::Rise(*t))))
        .collect();
    let sizes: Vec<usize> = stripes.iter().map(|s| drawn(s)).collect();
    assert!(sizes[0] > 0 && sizes.windows(2).all(|w| w[0] < w[1]), "{sizes:?}");
    // all of the lowest one is in the highest one's lower half
    let half = stripes[0].len() / 2;
    assert_eq!(drawn(&stripes[0][..half]), 0);
}

/// The edge under a line is drawn in the page's colour: it parts the line from the mark it crosses.
#[test]
fn an_edge_under_a_line_takes_the_page_s_colour() {
    let edge = Prim::Path {
        points: vec![(2.0, 30.0), (58.0, 30.0)],
        stroke: "#FF0000".into(),
        width: 6.0,
        ink: Ink::Empty,
    };
    let line = Prim::Path {
        points: vec![(2.0, 30.0), (58.0, 30.0)],
        stroke: "#FF0000".into(),
        width: 6.0,
        ink: Ink::Dash(0),
    };
    assert!(drawn(&pixels(&edge)) == 0 && drawn(&pixels(&line)) > 0);
}

/// A line of the data stays on the page whatever its colour: a light grey, which the palette
/// turns into the page's black, is drawn white.
#[test]
fn a_light_line_of_the_data_is_kept() {
    let line = crate::spec::line(2.0, 30.0, 58.0, 30.0, "#E0E0E0", 2.0).inked(Ink::Dash(0));
    let path = Prim::Path {
        points: vec![(2.0, 30.0), (58.0, 30.0)],
        stroke: "#E0E0E0".into(),
        width: 2.0,
        ink: Ink::Dash(0),
    };
    assert!(drawn(&pixels(&line)) > 50 && drawn(&pixels(&path)) > 50);
}

/// Outside high contrast a mark is drawn as it was, and no ink reaches the golden form.
#[test]
fn an_ink_changes_nothing_outside_high_contrast() {
    let mut cv = Canvas::new(60.0, 60.0, 1.0).unwrap();
    for p in [square(Ink::Hatch(3)), dot(Ink::Hollow), wire(Ink::Dash(1))] {
        assert!(!draw(&mut cv, &p, 1.0));
        assert_eq!(p.json(), p.clone().inked(Ink::Plain).json());
    }
}

/// The hatching stays inside its shape, a concave one included.
#[test]
fn lines_stay_inside_their_shape() {
    let u = [
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 30.0),
        (20.0, 30.0),
        (20.0, 0.0),
        (30.0, 0.0),
        (30.0, 40.0),
        (0.0, 40.0),
    ];
    let rings = [u.to_vec()];
    let level = lines_in(&rings, 0.0, 6.0, None);
    assert!(
        level.iter().any(|(p, q)| p.1 < 30.0 && q.0 <= 10.001),
        "{level:?}"
    );
    for (p, q) in &level {
        assert!(p.1 >= 30.0 || !(p.0 < 10.001 && q.0 > 19.999), "{p:?} {q:?}");
    }
    for a in [-45.0, 45.0, 90.0] {
        for (p, q) in lines_in(&rings, a, 6.0, None) {
            for (x, y) in [p, q] {
                assert!((-0.01..=30.01).contains(&x) && (-0.01..=40.01).contains(&y));
            }
        }
    }
    assert!(lines_in(&[vec![(f64::NAN, 0.0), (1.0, f64::INFINITY)]], 45.0, 6.0, None).is_empty());
}

/// The inks of the marks of a layout, and of its legend's swatches (10 px squares and discs, 16 px
/// lines).
fn inks(kind: &str, input: &Value) -> (Vec<Ink>, Vec<Ink>) {
    let out = layout(kind, input, 600.0, 400.0);
    let (mut marks, mut legend) = (Vec::new(), Vec::new());
    for p in out.prims.iter().filter(|p| p.ink() != Ink::Plain) {
        match p {
            Prim::Rect { w, h, .. } if *w == 10.0 && *h == 10.0 => legend.push(p.ink()),
            Prim::Circle { r, .. } if *r == 5.0 => legend.push(p.ink()),
            Prim::Path { points, .. } if matches!(points[..], [a, b] if (b.0 - a.0 - 16.0).abs() < 0.02) => {
                legend.push(p.ink());
            }
            _ => marks.push(p.ink()),
        }
    }
    (marks, legend)
}

/// The visuals mark their series, and their legend shows each one's ink.
#[test]
fn a_legend_shows_the_ink_of_its_series() {
    let rows = json!([["N", "A", 1], ["N", "B", 2], ["S", "A", 3], ["S", "B", 1]]);
    let (marks, legend) = inks("mekko", &json!({"rows": rows}));
    assert_eq!(legend, [Ink::Hatch(0), Ink::Hatch(1)]);
    assert_eq!(marks.iter().filter(|i| **i == Ink::Hatch(1)).count(), 2);
    let (marks, legend) = inks(
        "linearea",
        &json!({"rows": rows, "options": {"endLabels": false}}),
    );
    assert_eq!(legend, [Ink::Dash(0), Ink::Dash(1)]);
    assert!(marks.contains(&Ink::Dash(1)), "{marks:?}");
    let (marks, legend) = inks(
        "venn",
        &json!({"rows": [["a", "X"], ["b", "X"], ["b", "Y"], ["c", "Y"]]}),
    );
    assert_eq!(legend, [Ink::Veil(1), Ink::Veil(2)]);
    assert_eq!(marks, legend);
    let (marks, _) = inks(
        "calendar",
        &json!({"rows": [["2024-01-01", 5], ["2024-01-02", 10], ["2024-01-03", 7.5]]}),
    );
    for t in [0.0, 0.5, 1.0] {
        assert!(marks.contains(&Ink::Size(t)), "{t}: {marks:?}");
    }
}

// The renderer's own charts: each data colour its hatching, shape or dash, the legend's swatch the
// same as the mark.

/// Eight blues, which high contrast paints in one ink.
const BLUES: [&str; 8] = [
    "#118DFF", "#1080F0", "#0F73E0", "#0E66D0", "#0D59C0", "#0C4CB0", "#2060C8", "#3070D8",
];

/// The first page of `visuals` in high contrast or not, `scale` device pixels per report pixel.
fn page(visuals: Value, hc: bool, scale: f32) -> crate::PageImage {
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": {"data_colors": BLUES},
                   "pages": [{"name": "p", "width": 640, "height": 480, "visuals": visuals}]}});
    let o = crate::RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        raw: true,
        high_contrast: hc,
        scale,
        ..crate::RenderOptions::default()
    };
    crate::render_page(
        &snap,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &crate::FontBook::bundled_only(),
        &o,
    )
    .unwrap()
}

/// A page's own colour, pale or strong, is left out of high contrast: its ground is black.
#[test]
fn a_coloured_page_is_black_in_high_contrast() {
    let drawn = |hc: bool| {
        let page = json!({"name": "p", "width": 320, "height": 240, "visuals": [],
            "background": "#FFE08A", "background_transparency": 0, "wallpaper": {"color": "#118DFF"}});
        let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
            "report": {"theme": {}, "pages": [page]}});
        let o = crate::RenderOptions {
            system_fonts: false,
            raw: true,
            high_contrast: hc,
            ..crate::RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        crate::render_page(&snap, 0, &none, &crate::FontBook::bundled_only(), &o).unwrap()
    };
    let ground = |img: &crate::PageImage| patch(img, 100.0, 100.0, 1);
    assert_eq!(ground(&drawn(true)), [(0, 0, 0)]);
    assert_ne!(ground(&drawn(false)), [(0, 0, 0)]);
}

/// Chart `t` of `n` series named `S0`… over three categories, with its legend.
fn chart(t: &str, n: usize) -> Value {
    let rows: Vec<Value> = ["a", "b", "c"]
        .iter()
        .enumerate()
        .flat_map(|(i, k)| (0..n).map(move |s| json!([k, format!("S{s}"), 20 + (s * 7 + i * 5) % 11])))
        .collect();
    json!([{"name": "v", "type": t, "x": 0, "y": 0, "width": 640, "height": 480,
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
            {"name": "V", "role": "Y", "kind": "measure"}]}}])
}

type Patch = Vec<(u8, u8, u8)>;

/// The `n` × `n` device pixels from (`x`, `y`).
fn patch(img: &crate::PageImage, x: f32, y: f32, n: u32) -> Patch {
    let (x, y) = (x.round() as u32, y.round() as u32);
    (0..n * n)
        .map(|i| {
            let at = (((y + i / n) * img.width + x + i % n) * 4) as usize;
            (img.rgba[at], img.rgba[at + 1], img.rgba[at + 2])
        })
        .collect()
}

/// The share of the pixels of two patches that differ clearly.
fn apart(a: &Patch, b: &Patch) -> f64 {
    let far = |p: &(u8, u8, u8), q: &(u8, u8, u8)| {
        p.0.abs_diff(q.0).max(p.1.abs_diff(q.1)).max(p.2.abs_diff(q.2)) > 60
    };
    a.iter().zip(b).filter(|(p, q)| far(p, q)).count() as f64 / a.len() as f64
}

/// The swatch of series `name` in the legend, `n` pixels wide: left of its name.
fn swatch(img: &crate::PageImage, name: &str, n: u32) -> Patch {
    let t = img.texts.iter().find(|r| r.text == name).unwrap();
    let s = img.scale;
    let half = n as f32 / 2.0;
    patch(img, (t.x - 6.5) * s - half, (t.y + t.h / 2.0) * s - half, n)
}

/// The least difference between any two of the patches.
fn closest(l: &[Patch]) -> (f64, usize, usize) {
    let mut least = (1.0, 0, 0);
    for (i, a) in l.iter().enumerate() {
        for (j, b) in l.iter().enumerate().skip(i + 1) {
            let d = apart(a, b);
            if d < least.0 {
                least = (d, i, j);
            }
        }
    }
    least
}

/// The box of each series' segment of the first column, from its hit.
fn segments(img: &crate::PageImage) -> Vec<(f32, f32, f32, f32)> {
    let mut l: Vec<_> = img
        .hits
        .iter()
        .filter(|h| h.action_for(false).is_some_and(|a| a["point"].is_array()))
        .map(|h| h.shape.bounds())
        .collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.total_cmp(&a.1)));
    l.truncate(8);
    l
}

/// Eight series in one ink differ in the bars and in the legend, at full and at half size.
#[test]
fn eight_series_of_one_ink_differ_in_the_bars_and_in_the_legend() {
    for scale in [1.0, 0.5] {
        let img = page(chart("columnChart", 8), true, scale);
        let n = if scale < 1.0 { 12 } else { 16 };
        let marks: Vec<Patch> = segments(&img)
            .iter()
            .map(|(x, y, _, _)| patch(&img, (x + 4.0) * scale, (y + 4.0) * scale, n))
            .collect();
        assert_eq!(marks.len(), 8);
        let (d, i, j) = closest(&marks);
        assert!(d > 0.12, "at {scale}: bars {i} and {j} differ by {d}");
        // the legend's 12 px swatches
        let side = (12.0 * scale) as u32;
        let keys: Vec<Patch> = (0..8).map(|s| swatch(&img, &format!("S{s}"), side)).collect();
        let (d, i, j) = closest(&keys);
        assert!(d > 0.08, "at {scale}: swatches {i} and {j} differ by {d}");
    }
    // without high contrast every bar is plain
    let img = page(chart("columnChart", 8), false, 1.0);
    for (x, y, _, _) in segments(&img) {
        let p = patch(&img, x + 4.0, y + 4.0, 12);
        assert_eq!(p.iter().collect::<HashSet<_>>().len(), 1);
    }
}

/// A swatch is a piece of its own bars: moved by less than a hatching's step it lies on them best.
#[test]
fn a_swatch_shows_the_hatching_of_its_bars() {
    let img = page(chart("columnChart", 8), true, 2.0);
    let bars = segments(&img);
    // how far a swatch is from a bar, at the best of its places
    let far = |key: &Patch, (x, y, _, _): &(f32, f32, f32, f32)| {
        (0..144u8)
            .map(|i| {
                let (dx, dy) = (f32::from(i % 12), f32::from(i / 12));
                apart(key, &patch(&img, (x + 2.0) * 2.0 + dx, (y + 2.0) * 2.0 + dy, 16))
            })
            .fold(1.0, f64::min)
    };
    for s in 0..8 {
        let key = swatch(&img, &format!("S{s}"), 16);
        let best = (0..8).min_by(|a, b| far(&key, &bars[*a]).total_cmp(&far(&key, &bars[*b])));
        assert_eq!(best, Some(s));
    }
}

#[test]
fn lines_and_points_take_a_shape_the_legend_shows() {
    for t in ["lineChart", "scatterChart"] {
        let v = if t == "lineChart" {
            chart(t, 6)
        } else {
            let rows: Vec<Value> = (0..6).map(|s| json!([format!("S{s}"), s, 5 - s])).collect();
            json!([{"name": "v", "type": t, "x": 0, "y": 0, "width": 640, "height": 480,
                "data": {"status": "ok", "rows": rows, "columns": [
                    {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                    {"name": "X", "role": "X", "kind": "measure"},
                    {"name": "Y", "role": "Y", "kind": "measure"}]}}])
        };
        let img = page(v, true, 1.0);
        let keys: Vec<Patch> = (0..6).map(|s| swatch(&img, &format!("S{s}"), 12)).collect();
        let (d, i, j) = closest(&keys);
        assert!(d > 0.12, "{t}: swatches {i} and {j} differ by {d}");
    }
}

/// More colours by value than hatchings follow a scale: none is named, and they stay plain.
#[test]
fn a_value_scale_is_not_hatched_and_one_series_stays_solid() {
    let _hc = ContrastScope::new(true);
    let _m = MarkScope::new();
    let shade = |i: u8| Rgb(10, 20 + i * 5, 200);
    let bar = |c: Rgb| {
        let mut cv = Canvas::new(60.0, 60.0, 1.0).unwrap();
        cv.rect(4.0, 4.0, 52.0, 52.0, c, 1.0);
        cv.pm.data().to_vec()
    };
    tell_values_apart((0..30).map(shade), Kind::Fill);
    let solid = bar(shade(3));
    tell_values_apart((0..5).map(shade), Kind::Fill);
    assert_eq!(bar(shade(0)), solid);
    let all: BTreeSet<Vec<u8>> = (0..5).map(|i| bar(shade(i))).collect();
    assert_eq!(all.len(), 5);
}

/// A map's area keeps its lakes, and a mark over a whole page its dots to the last row.
#[test]
fn a_hatching_leaves_holes_and_covers_a_whole_page() {
    let square = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b)];
    let mut hole = square(10.0, 20.0);
    hole.reverse();
    let lines = lines_in(&[square(0.0, 30.0), hole], 0.0, 6.0, None);
    let across = |y: f64| lines.iter().filter(|(p, _)| (p.1 - y).abs() < 0.01).count();
    assert_eq!((across(6.0), across(12.0)), (1, 2), "{lines:?}");

    let _hc = ContrastScope::new(true);
    let _m = MarkScope::new();
    let shade = |i: u8| Rgb(10, 20 + i * 5, 200);
    tell_apart((0..7).map(shade), Kind::Fill);
    let mut cv = Canvas::new(1280.0, 720.0, 1.0).unwrap();
    cv.rect(0.0, 0.0, 1280.0, 720.0, shade(6), 1.0);
    let row = 1280 * 4;
    let end = &cv.pm.data()[row * 700..row * 715];
    assert!(drawn(end) > 200, "{}", drawn(end));
}

/// Lines of one ink differ by their dash, and no area hides what lies under it.
#[test]
fn a_chart_line_has_its_dash_and_areas_are_seen_through() {
    let _hc = ContrastScope::new(true);
    let shade = |i: u8| Rgb(10, 20 + i * 5, 200);
    let cv = |kind: Kind, i: u8| {
        let _m = MarkScope::new();
        tell_apart((0..12).map(shade), kind);
        let mut cv = Canvas::new(120.0, 60.0, 1.0).unwrap();
        if kind == Kind::Line {
            cv.polyline(
                &[(2.0, 30.0), (60.0, 10.0), (118.0, 30.0)],
                shade(i),
                1.0,
                2.0,
                None,
            );
        } else {
            let ring = [(4.0, 4.0), (116.0, 4.0), (116.0, 56.0), (4.0, 56.0)];
            cv.polygon(&ring, shade(i), 1.0);
        }
        cv.pm.data().to_vec()
    };
    let lines: BTreeSet<Vec<u8>> = (0..12).map(|i| cv(Kind::Line, i)).collect();
    assert_eq!(lines.len(), 12);
    let areas: BTreeSet<Vec<u8>> = (0..12).map(|i| cv(Kind::Area, i)).collect();
    assert_eq!(areas.len(), 12);
    for a in &areas {
        let clear = a.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count();
        assert!(clear > 120 * 60 / 4, "{clear}");
    }
}

/// A visual read from right to left is drawn mirrored: its marks are hatched there too.
#[test]
fn a_mirrored_mark_is_hatched() {
    let _hc = ContrastScope::new(true);
    let _m = MarkScope::new();
    let shade = |i: u8| Rgb(10, 20 + i * 5, 200);
    tell_apart((0..5).map(shade), Kind::Fill);
    let ink = |flip: bool| {
        let mut cv = Canvas::new(300.0, 60.0, 1.0).unwrap();
        cv.set_mirrored(flip);
        cv.rect(240.0, 4.0, 48.0, 52.0, shade(1), 1.0);
        drawn(cv.pm.data())
    };
    assert!(ink(false) > 0 && ink(true).abs_diff(ink(false)) * 5 < ink(false));
}

#[test]
fn a_label_on_a_hatching_stands_on_the_background() {
    let mut v = chart("columnChart", 3);
    v[0]["format"] = json!({"labels": {"show": true}});
    let img = page(v, true, 1.0);
    let labels: Vec<_> = img
        .texts
        .iter()
        .filter(|r| r.text.parse::<f64>().is_ok() && r.x > 60.0)
        .collect();
    assert!(labels.len() >= 9, "{}", labels.len());
    for r in labels {
        // the corners of the text's box: one tone, which the letters stand against
        let corners = [(0.0, 1.0), (r.w - 1.0, 1.0)].map(|(dx, dy)| patch(&img, r.x + dx, r.y + dy, 1)[0]);
        let light = corners.map(|c| Rgb(c.0, c.1, c.2).lum() > 0.3);
        assert_eq!(light[0], light[1], "{}", r.text);
        assert_ne!(light[0], r.color.lum() > 0.3, "{} on {corners:?}", r.text);
    }
}

#[test]
fn the_pdf_draws_the_hatchings() {
    let snap = |n: usize| {
        json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": {"data_colors": BLUES},
                   "pages": [{"name": "p", "width": 640, "height": 480, "visuals": chart("columnChart", n)}]}})
    };
    let dark = |n: usize, hc: bool| {
        let o = crate::RenderOptions {
            system_fonts: false,
            high_contrast: hc,
            ..crate::RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let doc =
            crate::render_pdf(&snap(n), &[0], &none, &crate::FontBook::bundled_only(), &o, "t").unwrap();
        let page = crate::pdf_read::inspect(&doc.bytes).unwrap().pages.remove(0);
        assert_eq!(doc.pages[0].raster_parts, 0);
        page.fills.iter().filter(|c| c.iter().sum::<f64>() < 0.1).count()
    };
    // a hatched bar is first filled with the background: more black fills with more series
    assert!(
        dark(4, true) > dark(1, true) + 8,
        "{} {}",
        dark(4, true),
        dark(1, true)
    );
    assert_eq!(dark(4, false), 0);
}

/// A line of many points goes on to its last one, whatever its dash.
#[test]
fn a_long_dashed_line_reaches_its_end() {
    let n = 1_000;
    let points: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            (
                2.0 + 596.0 * f64::from(i) / f64::from(n - 1),
                if i % 2 == 0 { 10.0 } else { 290.0 },
            )
        })
        .collect();
    let line = Prim::Path {
        points,
        stroke: "#4A5BE8".into(),
        width: 1.0,
        ink: Ink::Dash(2),
    };
    let _on = ContrastScope::new(true);
    let mut cv = Canvas::new(600.0, 300.0, 1.0).unwrap();
    assert!(draw(&mut cv, &line, 1.0));
    let right = (0..300).any(|y| cv.pm.pixel(590, y).is_some_and(|p| p.alpha() > 40));
    assert!(right, "the line ends before the visual's right side");
}

/// The columns of a combo chart a rule colours are all seen on the black page: a light grey one is
/// not drawn in the page's black.
#[test]
fn a_combos_columns_of_their_own_colour_are_seen() {
    const GREY: &str = "#A5ADB5";
    let visual = json!([{"name": "v", "type": "lineClusteredColumnComboChart", "x": 0, "y": 0, "width": 640,
        "height": 480, "data": {"status": "ok", "rows": [["a", 30, 5], ["b", 40, 6], ["c", 50, 7]], "columns": [
            {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
            {"name": "V", "role": "Y", "kind": "measure"},
            {"name": "W", "role": "Y2", "kind": "measure"}],
            "cell_styles": [{"r": 2, "c": 1, "fill": GREY}]}}]);
    let [plain, hc] = [false, true].map(|on| page(visual.clone(), on, 1.0));
    let grey: Vec<usize> = (0..plain.rgba.len() / 4)
        .filter(|i| plain.rgba[i * 4..i * 4 + 3] == [0xA5, 0xAD, 0xB5])
        .collect();
    assert!(grey.len() > 2_000, "{}", grey.len());
    let seen = grey.iter().filter(|i| hc.rgba[*i * 4] > 128).count();
    assert!(seen * 8 > grey.len(), "{seen} of {}", grey.len());
}

/// Shapes of many outlines: a hole stays empty, everything is cut at the outline that cuts, whose edge
/// is as smooth under many shapes as under one, and high contrast draws outlines, or nothing of a cut.
#[test]
fn bands_have_holes_and_one_smooth_edge() {
    let square = |a: f64, b: f64| vec![(a, a), (b, a), (b, b), (a, b)];
    let bands = |n: usize, cut: bool| Prim::Bands {
        bands: (0..n)
            .map(|_| {
                (
                    "#204080".to_string(),
                    vec![square(10.0, 90.0), square(40.0, 60.0)],
                )
            })
            .collect(),
        clip: if cut { vec![square(20.5, 80.0)] } else { Vec::new() },
    };
    let alpha = |p: Prim, hc: bool, x: u32, y: u32| {
        let _on = ContrastScope::new(hc);
        let mut cv = Canvas::new(100.0, 100.0, 1.0).unwrap();
        let fonts = crate::FontBook::bundled_only();
        let snap = json!({"report": {"theme": null, "pages": []}});
        let ctx = crate::data::Ctx::new(&snap, &fonts, None);
        crate::spec::draw_with(&mut cv, &[p], &ctx, &|_| 1.0);
        cv.pm.pixel(x, y).unwrap().alpha()
    };
    assert_eq!(
        [(15, 15), (50, 50)].map(|(x, y)| alpha(bands(1, false), false, x, y)),
        [255, 0]
    );
    assert_eq!(
        [(15, 50), (30, 50)].map(|(x, y)| alpha(bands(1, true), false, x, y)),
        [0, 255]
    );
    let edge = |n: usize| i32::from(alpha(bands(n, true), false, 20, 30));
    assert!(
        edge(1) > 60 && (edge(20) - edge(1)).abs() < 3,
        "{} {}",
        edge(1),
        edge(20)
    );
    let hc = |cut: bool| {
        (0..100)
            .filter(|x| alpha(bands(1, cut), true, *x, 30) > 0)
            .count()
    };
    assert!(
        (2..8).contains(&hc(false)) && hc(true) == 0,
        "{} {}",
        hc(false),
        hc(true)
    );
}

/// What a colour alone told is told without it: the stretches that a line's colour rules paint, the side beyond each
/// threshold, and the steps of a waterfall coloured by category or by a rule.
#[test]
fn rules_thresholds_and_categories_are_told_without_colour() {
    let _on = ContrastScope::new(true);
    let rows: Vec<Value> = (0..12)
        .map(|i| json!([format!("M{i:02}"), null, 100 + (i * 37) % 90]))
        .collect();
    let options = json!({"colorRule": "above", "ruleValue": 160, "colorRule2": "below", "ruleValue2": 120,
        "threshold": true, "thresholdValue": 170, "threshold2": true, "thresholdValue2": 110, "thresholdSide2": "below"});
    let out = layout(
        "linearea",
        &json!({"rows": rows, "options": options}),
        500.0,
        300.0,
    );
    let inks: Vec<Ink> = out.prims.iter().map(Prim::ink).collect();
    for ink in [
        Ink::Dash(0),
        Ink::Ruled(0, 0),
        Ink::Ruled(0, 1),
        Ink::Veil(5),
        Ink::Veil(6),
    ] {
        assert!(inks.contains(&ink), "{ink:?} in {inks:?}");
    }
    let lines = [
        Ink::Dash(0),
        Ink::Ruled(0, 0),
        Ink::Ruled(0, 1),
        Ink::Ruled(1, 0),
        Ink::Dash(1),
    ];
    let drawn: BTreeSet<Vec<u8>> = lines.iter().map(|i| pixels(&wire(*i))).collect();
    assert_eq!(drawn.len(), lines.len());

    let steps = [("A", 30), ("B", 12), ("C", -8), ("D", 40)];
    let steps: Vec<Value> = steps
        .iter()
        .map(|(n, v)| json!([n, null, null, null, v]))
        .collect();
    let hatched = |options: Value| -> Vec<Ink> {
        let out = layout(
            "waterfall",
            &json!({"rows": steps, "options": options}),
            500.0,
            300.0,
        );
        let bar = |h: &Value| out.prims.get(h["prim"].as_u64()? as usize).map(Prim::ink);
        out.hits.iter().filter_map(bar).take(4).collect()
    };
    let by_category = hatched(json!({"colorBy": "category"}));
    assert_eq!(by_category, [0, 1, 2, 3].map(Ink::Hatch));
    let by_rule = hatched(json!({"colorBy": "rule", "ruleValue": 20}));
    assert_eq!(by_rule, [Ink::Plain, Ink::Hatch(1), Ink::Hatch(1), Ink::Plain]);
}

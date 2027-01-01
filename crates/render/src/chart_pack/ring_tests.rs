//! BIcraft Ring: a part is as large as its share and stays between its neighbours whatever its gap
//! and its corners, what is past the number of parts is added up, and `BICRAFT_IDENTITY_SHOTS=DIR`
//! writes a sheet of its settings, wide, narrow, dark and in high contrast, to look at.

use serde_json::{Value, json};

use super::*;
use crate::canvas::{Canvas, ContrastScope, Rgb};
use crate::chart_pack::layout as laid_out;
use crate::fonts::FontBook;

fn sales(options: Value) -> Value {
    json!({
        "rows": [["Shops", 46], ["Web", 34], ["Export", 20], ["Fairs", 9], ["Phone", 4], ["Post", 1]],
        "names": ["Channel", "Sales"], "formats": ["", "#,0"], "lang": "en", "options": options
    })
}

/// The parts of a drawing: their points and their hits.
fn parts_of(out: &Out) -> Vec<(Vec<Pt>, &Value)> {
    let prim = |h: &Value| h["prim"].as_u64().unwrap() as usize;
    out.hits
        .iter()
        .map(|h| match &out.prims[prim(h)] {
            Prim::Poly { points, .. } => (points.clone(), h),
            p => panic!("{p:?}"),
        })
        .collect()
}

fn area(p: &[Pt]) -> f64 {
    let next = p.iter().cycle().skip(1);
    (p.iter()
        .zip(next)
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum::<f64>()
        / 2.0)
        .abs()
}

fn within(ring: &[Pt], p: Pt) -> bool {
    let next = ring.iter().cycle().skip(1);
    let crossed = ring
        .iter()
        .zip(next)
        .filter(|(a, b)| (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0);
    crossed.count() % 2 == 1
}

#[test]
fn a_part_is_as_large_as_its_share() {
    for hole in [0, 40, 80] {
        let options = json!({"innerRadius": hole, "gap": 0, "corner": 0, "startAngle": 200});
        let out = laid_out("ring", &sales(options), 500.0, 300.0);
        let parts = parts_of(&out);
        let all: f64 = parts.iter().map(|p| area(&p.0)).sum();
        for (p, h) in &parts {
            let share = h["share"].as_f64().unwrap();
            assert!(
                (area(p) / all - share).abs() < 0.004,
                "{hole}: {h} {}",
                area(p) / all
            );
        }
    }
}

/// Gaps, round corners and outlines are taken from a part, never from its neighbour.
#[test]
fn no_part_goes_over_another() {
    let bare = json!({"innerRadius": 50, "gap": 0, "corner": 0});
    let bare = laid_out("ring", &sales(bare), 500.0, 300.0);
    let bare: Vec<Vec<Pt>> = parts_of(&bare).into_iter().map(|p| p.0).collect();
    for (gap, corner, width) in [(0, 100, 0), (6, 0, 0), (20, 100, 4), (2, 50, 10)] {
        let mut input = sales(json!({"innerRadius": 50, "gap": gap, "corner": corner}));
        input["theme"] = json!({"identity": {"edges": {"width": width}}});
        let out = laid_out("ring", &input, 500.0, 300.0);
        for (i, (p, h)) in parts_of(&out).into_iter().enumerate() {
            assert!(area(&p) <= area(&bare[i]) + 0.5, "{gap} {corner} {width}: {h}");
            for (j, other) in bare.iter().enumerate().filter(|(j, _)| *j != i) {
                // (points on the common side are in either)
                let deep = p.iter().filter(|q| {
                    [(0.3, 0.0), (-0.3, 0.0), (0.0, 0.3), (0.0, -0.3)]
                        .iter()
                        .all(|d| within(other, (q.0 + d.0, q.1 + d.1)))
                });
                assert_eq!(deep.count(), 0, "{gap} {corner} {width}: {i} in {j}");
            }
        }
    }
}

#[test]
fn the_smallest_are_added_up_under_other() {
    let out = laid_out("ring", &sales(json!({"maxParts": 4})), 500.0, 300.0);
    let rows: Vec<(i64, f64)> = out
        .hits
        .iter()
        .map(|h| (h["row"].as_i64().unwrap(), h["value"].as_f64().unwrap()))
        .collect();
    assert_eq!(rows, [(0, 46.0), (1, 34.0), (2, 20.0), (-1, 14.0)]);
    assert_eq!(out.hits[3]["other"], "Other (3)");
    // in the data's order, Other still last
    let mut input = sales(json!({"maxParts": 3, "sort": "data"}));
    input["rows"] = json!([["Post", 1], ["Web", 34], ["Fairs", 9], ["Shops", 46]]);
    let out = laid_out("ring", &input, 500.0, 300.0);
    let rows: Vec<i64> = out.hits.iter().map(|h| h["row"].as_i64().unwrap()).collect();
    assert_eq!(rows, [1, 3, -1]);
}

/// Values whose sum times an angle is past the largest number still have their angles.
#[test]
fn the_largest_numbers_are_shared_too() {
    let mut input = sales(json!({}));
    input["rows"] = json!([["Shops", 8e307], ["Web", 4e307], ["Fairs", 4e307]]);
    let out = laid_out("ring", &input, 400.0, 300.0);
    let shares: Vec<f64> = out.hits.iter().map(|h| h["share"].as_f64().unwrap()).collect();
    assert_eq!(shares, [0.5, 0.25, 0.25]);
    let areas: Vec<f64> = parts_of(&out).iter().map(|p| area(&p.0)).collect();
    assert!((areas[0] / areas[1] - 2.0).abs() < 0.1, "{areas:?}");
}

/// One part is a whole ring, its hole kept.
#[test]
fn one_part_is_a_whole_ring() {
    let mut input = sales(json!({}));
    input["rows"] = json!([["Shops", 5], ["Web", 0], ["Fairs", null]]);
    let out = laid_out("ring", &input, 300.0, 300.0);
    let parts = parts_of(&out);
    assert_eq!(parts.len(), 1);
    let p = &parts[0].0;
    let (x0, x1) = p
        .iter()
        .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.0), a.1.max(q.0)));
    let (y0, y1) = p
        .iter()
        .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
    let c = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let r = (x1 - x0) / 2.0;
    assert!(!within(p, c));
    for a in 0..12 {
        let (s, k) = sin_cos(f64::from(a) * PI / 6.0 + 0.1);
        assert!(within(p, (c.0 + 0.8 * r * s, c.1 - 0.8 * r * k)), "{a}");
    }
}

/// In the legend a long name is cut, its figure never: a figure cut is another figure.
#[test]
fn a_figure_of_the_legend_is_whole() {
    let mut cut = 0;
    for place in ["Right", "Left", "Top", "Bottom"] {
        for w in (160..=600).step_by(20) {
            let mut input = sales(json!({"labelPlace": "legend", "legendPosition": place}));
            input["rows"] = json!([
                ["Boutiques de quartier", 46],
                ["Web", 34],
                ["Export and wholesale", 20]
            ]);
            let out = laid_out("ring", &input, f64::from(w), 190.0);
            for p in &out.prims {
                if let Prim::Text { text, .. } = p
                    && let Some((name, figure)) = text.split_once("  ")
                {
                    assert!(["46%", "34%", "20%"].contains(&figure), "{place} {w}: {text}");
                    cut += usize::from(name.ends_with('…'));
                }
            }
        }
    }
    assert!(cut > 10, "{cut}");
}

/// The part that stands out has its colour in the legend too.
#[test]
fn the_legend_has_the_colour_of_the_part_that_stands_out() {
    let mut input = sales(json!({"labelPlace": "legend"}));
    let accent = json!({"on": "named", "name": "Web", "color": "#AA1100"});
    input["theme"] = json!({"identity": {"accent": accent, "fills": {"kind": "hatched"}}});
    let out = laid_out("ring", &input, 460.0, 300.0);
    let lit: Vec<&str> = out
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim::Rect { fill, deco, .. } if fill == "#AA1100" => {
                assert!(deco.worn.as_ref().is_none_or(|w| w.pat.is_none()));
                Some("legend")
            }
            Prim::Poly { fill, .. } if fill == "#AA1100" => Some("part"),
            _ => None,
        })
        .collect();
    assert_eq!(lit, ["legend", "part"]);
}

#[test]
fn a_sheet_of_the_rings_settings() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_IDENTITY_SHOTS") else {
        eprintln!("note: BICRAFT_IDENTITY_SHOTS is not set; no picture is written");
        return;
    };
    let fonts = FontBook::with(Vec::new(), true);
    let snap = json!({"report": {"theme": Value::Null, "pages": []}});
    let ctx = crate::data::Ctx::new(&snap, &fonts, None);
    let all = [
        json!({}),
        json!({"innerRadius": 0}),
        json!({"innerRadius": 85, "corner": 100, "gap": 5}),
        json!({"labelPlace": "inside", "innerRadius": 45}),
        json!({"labelPlace": "inside", "innerRadius": 0, "gap": 6}),
        json!({"labelPlace": "legend", "corner": 40}),
        json!({"labelPlace": "legend", "legendPosition": "Left", "middleFigure": "largest"}),
        json!({"maxParts": 3, "labelFigures": "both", "startAngle": 90}),
        json!({"stylePreset": "bold"}),
        json!({"stylePreset": "minimal", "styleCard": true}),
        json!({"styleDirection": "rtl", "labelPlace": "legend"}),
        json!({"middleText": "all channels", "labelNames": false, "labelFigures": "value"}),
    ];
    for (tag, w, h, night, contrast) in [
        ("light", 460.0, 300.0, false, false),
        ("dark", 460.0, 300.0, true, false),
        ("360", 360.0, 240.0, false, false),
        ("tall", 240.0, 320.0, false, false),
        ("contrast", 460.0, 300.0, true, true),
    ] {
        let (cw, ch) = (w as f32 + 12.0, h as f32 + 12.0);
        let mut page = Canvas::new(cw * 4.0, ch * 3.0, 1.0).unwrap();
        let back = if contrast {
            "#000000"
        } else if night {
            "#1F1F1F"
        } else {
            "#FFFFFF"
        };
        page.rect(0.0, 0.0, page.w, page.h, Rgb::parse(back).unwrap(), 1.0);
        for (i, o) in all.iter().enumerate() {
            let mut input = sales(o.clone());
            if night {
                input["theme"] = json!({"background": back});
            }
            let _scope = ContrastScope::new(contrast);
            let out = laid_out("ring", &input, w, h);
            let mut cv = Canvas::new(w as f32, h as f32, 1.0).unwrap();
            crate::spec::draw_with(&mut cv, &out.prims, &ctx, &|_| 1.0);
            page.draw(&cv, (i % 4) as f32 * cw + 6.0, (i / 4) as f32 * ch + 6.0, 1.0);
        }
        let path = std::path::Path::new(&dir).join(format!("ring-{tag}.png"));
        std::fs::write(path, page.pm.encode_png().unwrap()).unwrap();
    }
}

/// Other stands for the rows of every category it adds up, those of the largest first.
#[test]
fn other_holds_the_rows_of_its_categories() {
    let mut input = sales(json!({"maxParts": 2}));
    input["rows"] = json!([
        ["Post", 1],
        ["Shops", 46],
        ["Web", 20],
        ["Post", 3],
        ["Fairs", 9],
        ["Lost", -2]
    ]);
    let out = laid_out("ring", &input, 500.0, 300.0);
    assert_eq!(out.hits[0]["rows"], Value::Null);
    assert_eq!(out.hits[1]["rows"], json!([2, 4, 0, 3]));
}

/// Two fields: each part of the ring around stands over its own category, as wide as its share of it, in a shade of
/// its colour; a small multiple for each value of the third, where a category keeps its colour.
#[test]
fn a_ring_around_splits_each_part_and_a_category_keeps_its_colour() {
    let rows = json!([
        ["Web", 10, "North", 1],
        ["Shops", 30, "North", 1],
        ["Shops", 10, "South", 1],
        ["Web", 40, "North", 2],
        ["Shops", 5, "South", 2],
        ["Export", 5, "South", 2]
    ]);
    let input = |around: bool, multiples: bool, options: Value| {
        let cells = |r: &Value| {
            json!([
                r[0],
                r[1],
                if around { r[2].clone() } else { Value::Null },
                if multiples { r[3].clone() } else { Value::Null }
            ])
        };
        let rows: Value = rows.as_array().unwrap().iter().map(cells).collect();
        json!({"rows": rows, "names": ["Channel", "Sales", "Region", "Year"], "lang": "en", "options": options})
    };
    let bare = json!({"gap": 0, "corner": 0, "labelPlace": "legend"});
    let out = laid_out("ring", &input(true, false, bare.clone()), 500.0, 300.0);
    let (whole, split): (Vec<_>, Vec<_>) = parts_of(&out)
        .into_iter()
        .partition(|(_, h)| h["around"].is_null());
    assert_eq!((whole.len(), split.len()), (3, 4));
    let c = (out.kept[0].cx, 150.0);
    // (seen from the middle: the angle and the distance of a part's points)
    let angle = |p: &Pt| (p.0 - c.0).atan2(c.1 - p.1).rem_euclid(std::f64::consts::TAU);
    let far = |p: &Pt| (p.0 - c.0).hypot(p.1 - c.1);
    for (p, h) in &split {
        let (under, of) = whole.iter().find(|(_, w)| w["part"] == h["part"]).unwrap();
        let most = under.iter().map(far).fold(0.0, f64::max);
        assert!(p.iter().map(far).fold(f64::MAX, f64::min) >= most - 0.1, "{h}");
        // no wider than its category, and beside it all the way
        let ends = |l: &[Pt]| {
            let a: Vec<f64> = l.iter().map(angle).filter(|a| *a > 0.02 && *a < 6.26).collect();
            (
                a.iter().copied().fold(f64::MAX, f64::min),
                a.iter().copied().fold(0.0, f64::max),
            )
        };
        let (a, b) = (ends(p), ends(under));
        assert!(a.0 >= b.0 - 0.05 && a.1 <= b.1 + 0.05, "{h} {a:?} {b:?}");
        assert_eq!(
            h["of"].as_str(),
            ["Web", "Shops", "Export"]
                .get(of["part"].as_u64().unwrap() as usize)
                .copied()
        );
    }
    let all: f64 = split.iter().map(|(_, h)| h["value"].as_f64().unwrap()).sum();
    assert_eq!(all, 100.0);

    let out = laid_out("ring", &input(false, true, bare), 600.0, 300.0);
    let fill = |h: &Value| match &out.prims[h["prim"].as_u64().unwrap() as usize] {
        Prim::Poly { fill, points, .. } => (fill.clone(), points[0].0),
        p => panic!("{p:?}"),
    };
    let of = |row: u64| fill(out.hits.iter().find(|h| h["row"] == row).unwrap());
    // Shops and Web in both years
    assert_eq!((of(1).0, of(0).0), (of(4).0, of(3).0));
    assert_ne!(of(1).0, of(0).0);
    assert!(of(1).1 < of(4).1, "a ring beside the other");
}

/// A ring of one part is an outline and its hole's: with an edge, or in high contrast, no line crosses it where it starts.
#[test]
fn a_ring_of_one_part_has_no_line_across() {
    let fonts = FontBook::bundled_only();
    let snap = json!({"report": {"theme": Value::Null, "pages": []}});
    let ctx = crate::data::Ctx::new(&snap, &fonts, None);
    let mut input = sales(json!({"innerRadius": 40, "showLabels": false, "middle": false}));
    input["rows"] = json!([["Shops", 5]]);
    input["theme"] = json!({"identity": {"edges": {"width": 4, "color": "#000000"}}});
    for contrast in [false, true] {
        let _scope = ContrastScope::new(contrast);
        let out = laid_out("ring", &input, 300.0, 300.0);
        let points = &parts_of(&out)[0].0;
        let (top, foot) = points
            .iter()
            .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
        let (middle, r) = ((top + foot) / 2.0, (foot - top) / 2.0);
        let mut cv = Canvas::new(300.0, 300.0, 1.0).unwrap();
        crate::spec::draw_with(&mut cv, &out.prims, &ctx, &|_| 1.0);
        // around the middle of its band, the start at the top among them
        let at = |turn: f64| {
            let a = turn.to_radians();
            let (x, y) = (150.0 + 0.7 * r * a.sin(), middle - 0.7 * r * a.cos());
            let c = cv.pm.pixel(x as u32, y as u32).unwrap();
            (c.red(), c.green(), c.blue())
        };
        for turn in -6..6 {
            assert_eq!(at(f64::from(turn) / 2.0), at(60.0), "{contrast} {turn}");
        }
    }
}

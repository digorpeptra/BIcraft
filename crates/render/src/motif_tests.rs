//! A small motif on a colour: which one a mark takes, its ink and its strength, where none is drawn, and
//! that texts still read.

use super::*;
use crate::chart_pack::{rect, text};
use crate::spec::Prim;

/// A cross on the 24-unit grid.
const CROSS: &str = "M 4 12 L 20 12 M 12 4 L 12 20";
const DISC: &str = "M 6 12 L 12 6 L 18 12 L 12 18 Z";

fn list() -> String {
    json!({"marks": [{"icon": "cross"}, {"icon": "disc"}], "of": {"Wind": {"icon": "disc"}, "Ghost": {"icon": "none"}},
        "art": {"cross": CROSS, "disc": DISC}})
    .to_string()
}

fn look(fills: Value, ground: Value) -> Look {
    let mut fills = fills;
    fills["kind"] = json!("motif");
    fills["motifs"] = json!(list());
    Look::of(
        None,
        Some(&json!({"identity": {"fills": fills, "ground": ground}})),
    )
}

fn pic(p: &Prim) -> Option<&Pic> {
    match p {
        Prim::Rect { deco, .. } | Prim::Circle { deco, .. } | Prim::Poly { deco, .. } => {
            deco.worn.as_ref()?.pic.as_deref()
        }
        _ => None,
    }
}

fn bar(w: f64, h: f64, fill: &str) -> Prim {
    rect(10.0, 0.0, w, h, fill, 1.0).marked(Mark::Bar("b"))
}

#[test]
fn a_motif_is_seen_on_every_colour_and_as_strong_on_each() {
    for fill in [
        "#FFFFFF", "#FFE9A8", "#7FB1FF", "#777777", "#117568", "#14213D", "#000000",
    ] {
        let k = look(json!({}), json!({}));
        let mut prims = vec![bar(60.0, 90.0, fill)];
        crate::readable::settle(&mut prims, &k, 200.0, 100.0);
        let p = pic(&prims[0]).unwrap_or_else(|| panic!("{fill}"));
        assert_eq!(p.back, fill, "the mark keeps its colour");
        assert!(
            contrast(&p.ink, fill) >= contrast("#FFFFFF", fill).max(contrast(k.dark, fill)) - 1e-9,
            "the ink that reads best on {fill}: {}",
            p.ink
        );
        let seen = contrast(&mix(fill, &p.ink, p.opacity), fill);
        assert!((SEEN..SEEN + 0.6).contains(&seen), "{fill}: {seen}");
    }
}

#[test]
fn the_ink_asked_is_the_ink_drawn() {
    let ink = |name: &str| {
        let k = look(json!({"motifInk": name, "motifColor": "#AA1100"}), json!({}));
        let mut prims = vec![bar(60.0, 90.0, "#4477AA")];
        crate::readable::settle(&mut prims, &k, 200.0, 100.0);
        pic(&prims[0]).unwrap().ink.clone()
    };
    let light = |c: &str| contrast(c, "#000000");
    assert_eq!(ink("white"), "#FFFFFF");
    assert_eq!(ink("own"), "#AA1100");
    assert!(light(&ink("darker")) < light("#4477AA") && light(&ink("lighter")) > light("#4477AA"));
}

#[test]
fn a_value_keeps_its_motif_and_its_legend_says_it() {
    let k = look(json!({}), json!({}));
    let (one, two) = (k.palette[0].clone(), k.palette[1].clone());
    let swatch = |c: &str| rect(0.0, 0.0, 10.0, 10.0, c, 1.0).marked(Mark::Swatch);
    let mut prims = vec![
        bar(40.0, 90.0, &one),
        bar(40.0, 60.0, &two),
        swatch(&one),
        swatch(&two),
    ];
    let row = |row: usize, name: &str| crate::identity::Row {
        row,
        prims: vec![row],
        names: vec![name.to_string()],
        ..crate::identity::Row::default()
    };
    crate::identity::stand_out(&mut prims, &k, vec![row(0, " wind "), row(1, "Coal")]);
    crate::readable::settle(&mut prims, &k, 200.0, 100.0);
    let names: Vec<&str> = prims.iter().map(|p| pic(p).unwrap().name.as_str()).collect();
    // Coal has none of its own: that of its colour, the second
    assert_eq!(names, ["disc", "disc", "disc", "disc"]);
    let mut prims = vec![bar(40.0, 90.0, &one), swatch(&one)];
    crate::identity::stand_out(&mut prims, &k, vec![row(0, "Coal")]);
    crate::readable::settle(&mut prims, &k, 200.0, 100.0);
    assert!(prims.iter().all(|p| pic(p).unwrap().name == "cross"), "{prims:?}");
}

#[test]
fn motifs_are_whole_across_a_bar_and_left_out_of_a_thread() {
    let k = look(json!({}), json!({}));
    for w in [12.0, 17.0, 25.0, 40.0, 61.0, 133.0] {
        let mut prims = vec![bar(w, 300.0, "#4477AA")];
        crate::readable::settle(&mut prims, &k, 400.0, 320.0);
        let p = pic(&prims[0]).unwrap();
        let step = p.w + p.gap;
        let n = w / step;
        assert!(
            (n - n.round()).abs() < 0.01 && p.w <= w,
            "{w}: {n} motifs of {}",
            p.w
        );
    }
    for (w, h) in [(5.0, 300.0), (9.0, 40.0)] {
        let mut prims = vec![bar(w, h, "#4477AA")];
        crate::readable::settle(&mut prims, &k, 400.0, 320.0);
        assert!(pic(&prims[0]).is_none(), "{w}");
    }
}

/// The plate under each text, as the colour its ink is read against.
#[test]
fn every_text_reads_over_a_motif() {
    let grounds = [
        json!({}),
        json!({"color": "#FFF8EE", "motifs": list()}),
        json!({"color": "#14213D", "motifs": list(), "motifStrength": 100}),
        json!({"color": "#14213D", "to": "#7FB1FF", "motifs": list(), "motifStrength": 100}),
        json!({"motifs": list(), "motifStrength": 80}),
    ];
    for ground in grounds {
        for fill in ["#FFE9A8", "#7FB1FF", "#777777", "#117568", "#14213D"] {
            for opacity in [1.0, 0.5] {
                let k = look(json!({"motifStrength": 100}), ground.clone());
                let mut prims = vec![
                    rect(0.0, 0.0, 80.0, 40.0, fill, opacity).marked(Mark::Block),
                    text(40.0, 20.0, "42".into(), 11.0, &k.label, "middle"),
                    text(140.0, 20.0, "North".into(), 11.0, &k.text, "middle"),
                ];
                crate::readable::settle(&mut prims, &k, 400.0, 200.0);
                assert!(pic(&prims[0]).is_some());
                let plate = |p: &Prim| match p {
                    Prim::Text { fill, font, .. } => (fill.clone(), font.plate.clone()),
                    _ => panic!(),
                };
                let (ink, under) = plate(&prims[1]);
                assert_eq!(
                    under,
                    mix(&k.back, fill, opacity),
                    "the mark's own colour, {ground}"
                );
                assert!(contrast(&ink, &under) >= READ, "{ink} on {under}");
                let (ink, under) = plate(&prims[2]);
                if k.id.as_ref().unwrap().text("ground", "motifs").is_empty() {
                    assert_eq!(under, "", "nothing is under it");
                } else {
                    assert!(
                        under.is_empty() || contrast(&ink, &under) >= READ,
                        "{ink} on {under}"
                    );
                    // without a plate it reads on the ground and on the motif too
                    let strong = ground["motifStrength"].is_number();
                    assert_eq!(strong, !under.is_empty(), "{ground}");
                }
            }
        }
    }
}

#[test]
fn a_ground_takes_a_motif_whole_or_under_its_chart_alone() {
    let theme = |at: &str| json!({"identity": {"ground": {"color": "#FFF8EE", "motifs": list(), "motifWhere": at}, "title": {"show": true}}});
    let frame = |at: &str| {
        let k = Look::of(None, Some(&theme(at)));
        crate::identity::frame_of(&k, "Sales", 300.0, 200.0, false).unwrap()
    };
    let laid = |f: &crate::identity::Frame| f.prims.iter().find_map(|p| pic(p)?.from).unwrap();
    let (all, chart) = (frame("visual"), frame("chart"));
    assert_eq!(laid(&all), [0.0, 0.0, 300.0, 200.0]);
    assert_eq!(laid(&chart), chart.left);
    assert!(chart.left[1] > 10.0, "under the title");
    // the ground first, its motif, the title over both
    let last = all.prims.last().unwrap();
    assert!(
        matches!(last, Prim::Text { font, .. } if font.plate.is_empty()),
        "{last:?}"
    );
}

/// The pixels of an icon laid over a page: some have its ink, most none, and each cell is as the next.
#[test]
fn a_page_is_covered_with_an_icon() {
    let settings =
        json!({"size": 20, "gap": 20, "rows": "straight", "ink": "own", "color": "#AA1100", "strength": 100});
    let png = picture("ground", CROSS, None, &settings, "#FFFFFF", (200.0, 120.0)).unwrap();
    let p = tiny_skia::Pixmap::decode_png(&png).unwrap();
    let k = p.width() / 200;
    let at = |x: u32, y: u32| p.pixel(x * k, y * k).unwrap();
    assert!(at(20, 20).alpha() == 255 && at(20, 20).red() > 150, "its middle");
    assert_eq!(at(1, 1).alpha(), 0);
    for (x, y) in (0..40).flat_map(|y| (0..40).map(move |x| (x, y))) {
        assert_eq!(at(x, y), at(x + 80, y + 40), "{x},{y}");
    }
    assert!(
        picture(
            "ground",
            "no drawing",
            None,
            &json!({}),
            "#FFFFFF",
            (200.0, 120.0)
        )
        .is_err()
    );
}

/// What a hostile report may give draws nothing and ends nothing.
#[test]
fn a_list_that_is_none_leaves_the_marks_plain() {
    let art = "M 0 0 ".repeat(3000);
    for list in [
        "{".to_string(),
        "{}".into(),
        r#"{"marks": 3, "of": []}"#.into(),
        r#"{"marks": [null, {"icon": 4}, {"image": "gone"}, {"icon": "x"}], "art": {"x": "M a b"}}"#.into(),
        json!({"marks": [{"icon": "x"}], "art": {"x": art}}).to_string(),
    ] {
        let k = Look::of(
            None,
            Some(&json!({"identity": {"fills": {"kind": "motif", "motifs": list, "motifGap": 1e300}}})),
        );
        let mut prims = vec![bar(60.0, 90.0, "#4477AA")];
        crate::readable::settle(&mut prims, &k, 200.0, 100.0);
        assert!(matches!(&prims[0], Prim::Rect { fill, .. } if fill == "#4477AA"));
    }
}

/// On the softened edge of a round shape a faint motif is as faint as inside.
#[test]
fn a_faint_motif_leaves_no_speck_on_an_edge() {
    let k = look(json!({"motifStrength": 10, "motifInk": "dark"}), json!({}));
    let mut prims = vec![
        Prim::Circle {
            cx: 60.0,
            cy: 60.0,
            r: 55.0,
            fill: "#FFFFFF".into(),
            opacity: 1.0,
            deco: crate::spec::Deco::default(),
        }
        .marked(Mark::Tile),
    ];
    crate::readable::settle(&mut prims, &k, 120.0, 120.0);
    let p = pic(&prims[0]).unwrap();
    for scale in [1.0, 2.0] {
        let mut cv = crate::canvas::Canvas::new(120.0, 120.0, scale).unwrap();
        cv.rect(0.0, 0.0, 120.0, 120.0, crate::canvas::Rgb::WHITE, 1.0);
        let path = tiny_skia::PathBuilder::from_circle(60.0, 60.0, 55.0).unwrap();
        crate::pictures::draw(&mut cv, &path, p, crate::canvas::Rgb::WHITE, 1.0, None);
        let darkest = cv.pm.pixels().iter().map(|p| p.green()).min().unwrap();
        assert!((210..250).contains(&darkest), "{scale}: {darkest}");
    }
}

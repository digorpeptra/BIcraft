//! A visual identity drawn: its patterns, shadows, slanted ends, spaced letters and frame reach the
//! picture and the PDF, high contrast draws none of it, and `BICRAFT_IDENTITY_SHOTS=DIR` writes a
//! sheet of BIcraft's visuals in each identity, light, dark and narrow, to look at.

use serde_json::{Value, json};

use super::*;
use crate::canvas::{Canvas, ContrastScope};
use crate::fonts::FontBook;
use crate::own_sizes::{BVIS, Data, KINDS, input};
use crate::spec::{self, Prim};
use crate::{bvis, chart_pack};

fn ready(text: &str) -> Value {
    serde_json::from_str::<Value>(text).unwrap()["settings"].clone()
}

const READY: [(&str, &str); 5] = [
    ("press", include_str!("../../visuals/identities/press.json")),
    ("poster", include_str!("../../visuals/identities/poster.json")),
    ("soft", include_str!("../../visuals/identities/soft.json")),
    ("comic", include_str!("../../visuals/identities/comic.json")),
    ("night", include_str!("../../visuals/identities/night.json")),
];

/// The pixels of `prims` on white.
fn pixels(prims: &[Prim], w: f32, h: f32) -> Vec<u8> {
    let fonts = FontBook::bundled_only();
    let snap = json!({"report": {"theme": Value::Null, "pages": []}});
    let ctx = Ctx::new(&snap, &fonts, None);
    let mut cv = Canvas::new(w, h, 1.0).unwrap();
    cv.rect(0.0, 0.0, w, h, crate::canvas::Rgb::WHITE, 1.0);
    spec::draw_with(&mut cv, prims, &ctx, &|_| 1.0);
    cv.pm.data().to_vec()
}

fn dressed(id: Value) -> Vec<Prim> {
    let theme = json!({"identity": id});
    let k = Look::of(None, Some(&theme));
    let mut prims = vec![k.bar(20.0, 20.0, 60.0, 100.0, &k.color(0), "b")];
    k.value_label(&mut prims, 50.0, 20.0, "62".into(), 'n', 7.0, k.value);
    dress(&mut prims, &k, 400.0, 300.0);
    prims
}

/// Each setting is seen: a picture with it is not the one without.
#[test]
fn every_kind_of_dress_reaches_the_picture() {
    let plain = pixels(&dressed(json!({"edges": {"width": 0}})), 120.0, 140.0);
    for id in [
        json!({"fills": {"kind": "gradient"}}),
        json!({"fills": {"kind": "gradient", "turn": "right"}}),
        json!({"fills": {"kind": "hatched"}}),
        json!({"fills": {"kind": "dotted"}}),
        json!({"fills": {"kind": "lines"}}),
        json!({"fills": {"kind": "bricks"}}),
        json!({"edges": {"width": 3}}),
        json!({"edges": {"shadow": "soft"}}),
        json!({"edges": {"shadow": "hard"}}),
        json!({"bars": {"slant": 16}}),
        json!({"bars": {"round": 100}}),
        json!({"bars": {"round": 100, "ends": "both"}}),
        json!({"values": {"spacing": 4}}),
        json!({"values": {"place": "inside"}}),
    ] {
        assert_ne!(pixels(&dressed(id.clone()), 120.0, 140.0), plain, "{id}");
    }
}

/// The rounding goes from none to a half circle, and the earlier form of the bars' ends draws as it did.
#[test]
fn the_ends_of_a_bar_go_from_straight_to_a_half_circle() {
    let of = |bars: Value| match dressed(json!({"bars": bars})).first() {
        Some(Prim::Rect { deco, .. }) => (deco.rx, deco.sq, deco.worn.as_ref().map_or(0.0, |w| w.slant)),
        _ => panic!("no bar"),
    };
    // (the bar is 60 wide)
    assert_eq!(of(json!({"round": 0})).0, 0.0);
    assert_eq!(of(json!({"round": 100})), (30.0, "b", 0.0));
    assert_eq!(of(json!({"round": 50})).0, 15.0);
    assert_eq!(of(json!({"round": 100, "ends": "both"})), (30.0, "", 0.0));
    for (new, old) in [
        (json!({"round": 100}), json!({"shape": "pill"})),
        (json!({"round": 0}), json!({"shape": "square"})),
        (json!({"slant": 12}), json!({"shape": "slanted", "size": 12})),
        (json!({"round": 20}), json!({"shape": "rounded", "size": 6})),
        (json!({"round": 0}), json!({"round": 0, "shape": "pill"})),
    ] {
        assert_eq!(of(new.clone()), of(old), "{new}");
    }
}

/// The patterns stay inside their mark, whatever its place.
#[test]
fn a_pattern_stays_in_its_mark() {
    for kind in ["hatched", "dotted", "lines", "bricks"] {
        let id = json!({"fills": {"kind": kind, "scale": 300}, "edges": {"width": 0}});
        let px = pixels(&dressed(id)[..1], 120.0, 140.0);
        let mut inked = 0;
        for (i, p) in px.chunks(4).enumerate() {
            let (x, y) = (i % 120, i / 120);
            let on = p[..3] != [255, 255, 255];
            // (half a line or a dot may stand over the edge)
            let inside = (12..88).contains(&x) && (12..128).contains(&y);
            assert!(!on || inside, "{kind}: ink at {x}, {y}");
            inked += usize::from(on);
        }
        assert!(inked > 300, "{kind}: {inked}");
    }
}

/// No point of a bar goes past its value, whatever its end, its outline and its side, and the
/// furthest one is at it.
#[test]
fn no_end_of_a_bar_goes_past_its_value() {
    for bars in [
        json!({"slant": 30}),
        json!({"slant": 60}),
        json!({"round": 100}),
        json!({"round": 40, "ends": "both"}),
        json!({"round": 0}),
    ] {
        for width in [0, 3, 10] {
            let theme = json!({"identity": {"bars": bars, "edges": {"width": width, "color": "#000000"}}});
            let k = Look::of(None, Some(&theme));
            for sq in ["b", "t", "l", "r"] {
                let (w, h) = if matches!(sq, "b" | "t") {
                    (60.0, 80.0)
                } else {
                    (80.0, 60.0)
                };
                let (x, y) = (100.0 - w / 2.0, 100.0 - h / 2.0);
                let mut prims = vec![k.bar(x, y, w, h, "#000000", sq)];
                dress(&mut prims, &k, 200.0, 300.0);
                let px = pixels(&prims, 200.0, 200.0);
                // (the marks are black on white: a point the bar covers by a tenth is seen)
                let dark: Vec<(usize, usize)> = (0..200usize * 200)
                    .filter(|i| px[i * 4] < 230)
                    .map(|i| (i % 200, i / 200))
                    .collect();
                let furthest = match sq {
                    "b" => 60 - dark.iter().map(|p| p.1).min().unwrap() as i64,
                    "t" => dark.iter().map(|p| p.1).max().unwrap() as i64 + 1 - 140,
                    "l" => dark.iter().map(|p| p.0).max().unwrap() as i64 + 1 - 140,
                    _ => 60 - dark.iter().map(|p| p.0).min().unwrap() as i64,
                };
                assert!((-1..=0).contains(&furthest), "{sq} {theme}: {furthest}");
            }
        }
    }
}

/// A text wider than the layout took it to be is not cut at the edge and touches no other of its line.
#[test]
fn a_text_is_measured_with_its_own_font() {
    for mono in ["Consolas, monospace", "Menlo, monospace"] {
        measured_with_its_own_font(mono);
    }
}

fn measured_with_its_own_font(mono: &str) {
    let k = Look::of(
        None,
        Some(&json!({"identity": {"names": {"family": mono}, "values": {"family": "'Arial Black'"}}})),
    );
    let label = |x: f64, s: &str| crate::look::text_w(x, 20.0, s.into(), 12.0, "#000000", "middle", 0.0, 400);
    let wide = |p: &Prim| match p {
        Prim::Text { x, text, size, .. } => {
            let half = text.chars().count() as f64 * size * 0.602 / 2.0;
            (x - half, x + half, *size)
        }
        _ => panic!("no text"),
    };
    // at the left edge, as the layouts bring one there, with room beside it
    let mut one = vec![label(33.0, "janv. 2026"), label(300.0, "avr. 2026")];
    dress(&mut one, &k, 400.0, 300.0);
    let (a, b) = (wide(&one[0]), wide(&one[1]));
    assert!(a.0 >= 0.0 && a.1 < b.0, "{a:?} {b:?}");
    assert_eq!((a.2, b.2), (12.0, 12.0));
    // without the room they are written smaller, alike
    let mut close = vec![label(33.0, "janv. 2026"), label(103.0, "avr. 2026")];
    dress(&mut close, &k, 400.0, 300.0);
    let (a, b) = (wide(&close[0]), wide(&close[1]));
    assert!(a.0 >= 0.0 && a.1 < b.0, "{a:?} {b:?}");
    assert!(a.2 < 12.0 && a.2 == b.2, "{a:?} {b:?}");
}

/// A wide font chosen in a text card keeps its words off their neighbours and inside the visual, without an
/// identity too; the default font's texts stay as the layout wrote them.
#[test]
fn a_wide_font_of_a_text_card_keeps_the_room_of_the_layout() {
    let k = Look::of(None, None);
    let label = |x: f64, family: &str| {
        let mut p = crate::look::text_w(x, 20.0, "Consulting".into(), 12.0, "#000000", "middle", 0.0, 400);
        if let Prim::Text { font, .. } = &mut p {
            font.family = family.into();
        }
        p
    };
    for family in ["Verdana", "'Courier New', monospace", "Georgia"] {
        // side by side as the layouts put them, 0.55 of the size a letter and a little
        let drawn = |family: &str| {
            let mut prims = vec![label(34.0, family), label(104.0, family)];
            dress(&mut prims, &k, 140.0, 300.0);
            prims
        };
        let boxes: Vec<[f64; 4]> = drawn(family)
            .iter()
            .filter_map(|p| box_of(p, em_of(family, 400.0)))
            .collect();
        let [a, b] = boxes[..] else { panic!("{boxes:?}") };
        assert!(a[0] >= 0.0 && a[2] < b[0] && b[2] <= 140.0, "{family} {boxes:?}");
        assert_eq!(
            drawn("Segoe UI"),
            [label(34.0, "Segoe UI"), label(104.0, "Segoe UI")]
        );
    }
}

/// A value the layout wrote inside a bar, for want of room over it, is under a slanted end, not across it.
#[test]
fn a_value_inside_is_under_the_slanted_end() {
    let theme = json!({"identity": {"bars": {"slant": 24}, "values": {"place": "inside"}}});
    let k = Look::of(None, Some(&theme));
    let mut prims = vec![k.bar(20.0, 4.0, 80.0, 160.0, "#000000", "b")];
    k.value_label(&mut prims, 60.0, 4.0 + 3.0 + 22.0, "5.6M".into(), 'n', 0.0, 22.0);
    dress(&mut prims, &k, 400.0, 300.0);
    let at = prims.iter().find_map(|p| match p {
        Prim::Text { y, size, .. } => Some(y - size / 2.0),
        _ => None,
    });
    // the end leans back 24 px from the right: over the text's left edge the bar begins at 4 + 24 * 3/4 or so
    assert!(at.unwrap() >= 4.0 + 18.0, "{at:?}");
}

/// A title in a monospaced font, its letters spaced, ends inside the visual: it went over the edge.
#[test]
fn a_monospaced_title_ends_inside_the_visual() {
    let id = json!({"title": {"show": true, "size": 22, "spacing": 1, "weight": 400,
        "family": "Consolas, 'DejaVu Sans Mono', monospace"}, "ground": {"color": "#141A2E", "margin": 14}});
    let theme = json!({"identity": id});
    let k = Look::of(None, Some(&theme));
    let words = "The shape, with a curve over it";
    let f = frame_of(&k, words, 400.0, 260.0, false).unwrap();
    let title = f.prims.iter().find_map(|p| match p {
        Prim::Text { x, text, size, .. } => Some((*x, text.clone(), *size)),
        _ => None,
    });
    let (x, text, size) = title.unwrap();
    assert_eq!(text, words);
    // a letter of these fonts is three fifths of its size wide
    let end = x + words.chars().count() as f64 * (size * 0.6 + 1.0);
    assert!(end <= 400.0 - 14.0, "{end}");
}

/// A title written smaller than asked has its letters as much closer: one a third of its size had gaps wider than its letters.
#[test]
fn the_letters_of_a_smaller_title_are_as_much_closer() {
    let of = |zone: Value, w: f64, h: f64| {
        let id = json!({"title": {"show": true, "size": 40, "spacing": 8}, "titleZone": zone});
        let k = Look::of(None, Some(&json!({"identity": id})));
        let f = frame_of(&k, "Growth of the workshops", w, h, false).unwrap();
        let title = f.prims.iter().find_map(|p| match p {
            Prim::Text { size, font, .. } => Some((*size, font.spacing)),
            _ => None,
        });
        title.unwrap()
    };
    for zone in [Value::Null, json!({"side": "top", "size": 20})] {
        assert_eq!(of(zone.clone(), 2_000.0, 900.0), (40.0, 8.0));
        let (size, spacing) = of(zone, 420.0, 260.0);
        assert!(
            size < 40.0 && (spacing / size - 0.2).abs() < 0.01,
            "{size} {spacing}"
        );
    }
}

/// So does one in a zone of its own, with the line under it in the same font: each line of it is in the zone.
#[test]
fn a_monospaced_title_is_whole_in_its_zone() {
    let id = json!({"title": {"show": true, "size": 22, "weight": 400, "subtitle": "In thousands, over the last year",
        "family": "Consolas, monospace"}, "titleZone": {"side": "left", "size": 30}});
    let k = Look::of(None, Some(&json!({"identity": id})));
    let f = frame_of(&k, "The shape, with a curve over it", 700.0, 300.0, false).unwrap();
    let [x0, _, wide, _] = f.title.unwrap();
    let mut lines = 0;
    for p in &f.prims {
        if let Prim::Text { x, text, size, .. } = p {
            let end = x + text.chars().count() as f64 * size * 0.6;
            assert!(end <= x0 + wide + 0.1, "{text}: {end} past {}", x0 + wide);
            lines += 1;
        }
    }
    assert!(lines > 3, "{lines}");
}

/// The line under a title is never larger than the title, which gets smaller in a narrow visual.
#[test]
fn the_line_under_a_title_stays_the_smaller() {
    for wide in [120.0, 220.0, 360.0, 760.0] {
        let id = json!({"title": {"show": true, "size": 40, "subtitle": "Last year, in thousands"}});
        let k = Look::of(None, Some(&json!({"identity": id})));
        let f = frame_of(&k, "Total and Target by Kind", wide, 300.0, false).unwrap();
        let sizes: Vec<f64> = f
            .prims
            .iter()
            .filter_map(|p| match p {
                Prim::Text { size, .. } => Some(*size),
                _ => None,
            })
            .collect();
        assert!(
            sizes.len() > 1 && sizes.iter().skip(1).all(|s| *s <= sizes[0]),
            "{wide}: {sizes:?}"
        );
        assert!(sizes.last() < sizes.first(), "{wide}: {sizes:?}");
    }
    // under a title written large on several lines, it is not that of a title squeezed on one
    let id = json!({"title": {"show": true, "size": 40, "subtitle": "Last year"}, "titleZone": {"side": "left", "size": 30}});
    let k = Look::of(None, Some(&json!({"identity": id})));
    let f = frame_of(&k, "Total and Target by Kind", 760.0, 300.0, false).unwrap();
    let sizes = f.prims.iter().filter_map(|p| match p {
        Prim::Text { size, .. } => Some(*size),
        _ => None,
    });
    let sizes: Vec<f64> = sizes.collect();
    assert!(sizes.last().unwrap() * 2.0 > sizes[0], "{sizes:?}");
}

/// In a visual whose title takes a side, a wide font's texts stay in the room it leaves, as they stay in a
/// visual without one.
#[test]
fn a_text_stays_in_the_room_the_title_leaves() {
    let ends = |area: Value| {
        let id = json!({"names": {"family": "Consolas, monospace"}, "chartZone": {"margin": 2}});
        let k = Look::of(None, Some(&json!({"identity": id, "area": area})));
        let at = |x: f64, y: f64, anchor: &'static str| {
            crate::look::text_w(x, y, "Montpellier".into(), 14.0, "#000000", anchor, 0.0, 400)
        };
        // as wide as the layout takes them to be, against each edge
        let half = 11.0 * 14.0 * 0.55 / 2.0;
        let mut prims = vec![
            at(100.0 + half, 20.0, "middle"),
            at(300.0 - half, 40.0, "middle"),
            at(100.0 + 2.0 * half, 60.0, "end"),
        ];
        dress(&mut prims, &k, 400.0, 300.0);
        let boxes = prims.iter().filter_map(|p| box_of(p, 0.61));
        boxes.fold((f64::MAX, f64::MIN), |a, b| (a.0.min(b[0]), a.1.max(b[2])))
    };
    let (lo, hi) = ends(json!([100.0, 0.0, 200.0, 200.0]));
    assert!(lo >= 99.9 && hi <= 300.1, "{lo} to {hi}");
}

/// The value under a bar that goes down does not touch the name below it.
#[test]
fn a_value_under_a_fall_leaves_the_name() {
    let k = Look::of(
        None,
        Some(&json!({"identity": {"values": {"size": 22}, "bars": {"slant": 18}}})),
    );
    for high in [8.0, 60.0] {
        let mut prims = vec![k.bar(100.0, 60.0, 60.0, high, "#884422", "t")];
        k.value_label(&mut prims, 130.0, 60.0 + high, "-3".into(), 's', 7.0, k.value);
        let name = crate::look::text_w(
            130.0,
            60.0 + high + 26.0,
            "Retours".into(),
            14.0,
            "#000000",
            "middle",
            0.0,
            400,
        );
        prims.push(name);
        dress(&mut prims, &k, 400.0, 300.0);
        let span = |p: &Prim| match p {
            Prim::Text { y, size, .. } => (y - size / 2.0, y + size / 2.0),
            _ => panic!("no text"),
        };
        let (v, n) = (span(&prims[1]), span(&prims[2]));
        assert!(v.1 <= n.0 && v.0 >= 0.0, "{high}: {v:?} {n:?}");
    }
}

/// A rise, a fall and the theme's colours are told from every ground of the ready identities.
#[test]
fn no_colour_is_lost_on_the_ground() {
    use crate::chart_pack::waterfall::{DECREASE, INCREASE};
    for (name, text) in READY {
        let theme = json!({"identity": ready(text), "colors": ["#F0553D", "#FFFFFF", "#0C1020", "#FFE36B"]});
        let k = Look::of(None, Some(&theme));
        for c in [INCREASE, DECREASE] {
            let c = seen(&k, c);
            assert!(contrast(&c, &k.back) >= 3.0, "{name}: {c} on {}", k.back);
        }
        for c in k.palette.iter().skip(4) {
            assert!(contrast(c, &k.back) >= 3.0, "{name}: {c} on {}", k.back);
        }
    }
}

/// A card with a shadow stays whole inside its visual, what it holds inside the card.
#[test]
fn a_card_and_its_shadow_stay_in_the_visual() {
    for (shadow, w, h) in [
        ("hard", 300.0, 200.0),
        ("soft", 300.0, 200.0),
        ("soft", 60.0, 60.0),
    ] {
        let id = json!({"ground": {"color": "#FFFFFF", "corner": 20, "edgeWidth": 3, "margin": 10,
            "shadow": shadow, "shadowSize": 12}});
        let k = Look::of(None, Some(&json!({"identity": id})));
        let f = frame_of(&k, "", w, h, false).unwrap();
        let Some(Prim::Rect {
            x,
            y,
            w: cw,
            h: ch,
            deco,
            ..
        }) = f.prims.first()
        else {
            panic!("{shadow}: no card");
        };
        let cast = deco.worn.as_ref().unwrap().cast.as_ref().unwrap();
        let reach = cast.blur + deco.sw / 2.0;
        assert!(x - reach >= -0.01 && y + cast.y - reach >= -0.01, "{shadow}");
        assert!(
            x + cw + cast.x + cast.blur <= w && y + ch + cast.y + cast.blur <= h + cast.blur / 3.0 + 0.01,
            "{shadow}"
        );
        let [lx, ly, lw, lh] = f.left;
        assert!(
            lx > *x && ly > *y && lx + lw < x + cw && ly + lh < y + ch,
            "{shadow}"
        );
    }
}

/// The point of a curve that stands out: none among equals, blanks passed over.
#[test]
fn a_curve_has_one_point_that_stands_out() {
    let of = |on: &str, l: &[Option<f64>]| {
        let k = Look::of(None, Some(&json!({"identity": {"accent": {"on": on}}})));
        spot(&k, l)
    };
    let l = [Some(2.0), None, Some(5.0), Some(1.0), None];
    assert_eq!(of("largest", &l), Some(2));
    assert_eq!(of("smallest", &l), Some(3));
    assert_eq!(of("last", &l), Some(3));
    assert_eq!(of("none", &l), None);
    assert_eq!(of("largest", &[Some(1.0), Some(1.0)]), None);
    assert_eq!(of("last", &[None]), None);
}

/// High contrast wins: the visual is drawn as without an identity.
#[test]
fn high_contrast_draws_no_identity() {
    let v = json!({"identity": ready(READY[0].1)});
    assert!(of_visual(&v).is_some());
    let _on = ContrastScope::new(true);
    assert!(of_visual(&v).is_none());
}

/// Letters set apart make the line longer, on the picture as in the measure.
#[test]
fn spaced_letters_and_figures_are_measured() {
    let fonts = FontBook::bundled_only();
    let f = crate::fonts::Font::new("Segoe UI", 20.0);
    let one = fonts.measure(&f, "Sales");
    let apart = fonts.measure(&f.clone().spaced(3.0), "Sales");
    assert!((apart - one - 15.0).abs() < 0.1, "{one} {apart}");
    // figures a font has not are its own
    let old = fonts.measure(&f.clone().figures("old"), "1984");
    assert!(old > 0.0);
    // the family asked and missing is told with the one drawn
    let (asked, drawn) = fonts.stand_in("Nowhere Sans, 'Segoe UI', sans-serif").unwrap();
    assert_eq!(asked, "Nowhere Sans");
    assert!(!drawn.is_empty());
    assert!(fonts.stand_in("Segoe UI").is_none() || !fonts.has_family("segoe ui"));
}

/// Hostile settings: any value at any key gives a drawing or nothing, never a panic.
#[test]
fn any_settings_draw() {
    let values = [
        json!(null),
        json!(-1e300),
        json!(1e300),
        json!("#FFFFFF"),
        json!("hatched"),
        json!("é".repeat(200)),
        json!(true),
        json!([]),
        json!({"solid": {}}),
    ];
    for k in KEYS {
        for v in &values {
            let id = json!({k.section: {k.key: v}, "title": {"show": true, "text": "T"}});
            for (w, h) in [(300.0, 200.0), (30.0, 30.0), (0.0, 0.0)] {
                let look = Look::of(None, Some(&json!({"identity": id})));
                let _ = frame_of(&look, "", w, h, false);
                for kind in ["waterfall", "histogram", "spec"] {
                    let _ = drawing(kind, &id, false, w, h);
                }
            }
        }
    }
}

/// Visual `kind` over the sizes' data in identity `id` (null: none).
fn drawing(kind: &'static str, id: &Value, night: bool, w: f64, h: f64) -> (Look, Vec<Prim>) {
    let d = Data::all()
        .into_iter()
        .filter(|d| d.items > 3)
        .min_by_key(|d| d.items)
        .unwrap();
    let mut v = input(kind, d, night, false);
    let theme = |t: &Value| {
        let mut t = if t.is_object() { t.clone() } else { json!({}) };
        if !id.is_null() {
            t["identity"] = id.clone();
        }
        t
    };
    if BVIS.contains(&kind) {
        let t = theme(&v["opts"]["$theme"]);
        let k = Look::of(Some(&v["opts"]["style"]), Some(&t));
        v["opts"]["$theme"] = t;
        let data = bvis::Data::from_json(&v["data"]);
        return (k, bvis::layout_units(kind, &data, &v["opts"], w, h).unwrap().0);
    }
    let t = theme(&v["theme"]);
    if kind == "spec" {
        let s = spec::parse(&v["spec"]).unwrap();
        let k = Look::of(Some(&v["spec"]["style"]), Some(&t));
        let data = spec::SpecData::from_json(&v["data"]);
        return (k, spec::layout_themed(&s, &data, w, h, &t));
    }
    let k = Look::flat(&v["options"], Some(&t));
    v["theme"] = t;
    (k, chart_pack::layout(kind, &v, w, h).prims)
}

#[test]
fn a_sheet_of_every_visual_in_every_identity() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_IDENTITY_SHOTS") else {
        eprintln!("note: BICRAFT_IDENTITY_SHOTS is not set; no picture is written");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let fonts = FontBook::with(Vec::new(), true);
    let snap = json!({"report": {"theme": Value::Null, "pages": []}});
    let ctx = Ctx::new(&snap, &fonts, None);
    let mut all: Vec<(&str, Value)> = READY.iter().map(|(n, t)| (*n, ready(t))).collect();
    all.push(("plain", Value::Null));
    let mut script = Vec::new();
    for (name, id) in all {
        for (tag, night, w, h) in [
            ("light", false, 460.0, 300.0),
            ("dark", true, 460.0, 300.0),
            ("360", false, 360.0, 260.0),
        ] {
            let across = 4usize;
            let (cw, ch) = (w as f32 + 12.0, h as f32 + 12.0);
            let rows = KINDS.len().div_ceil(across);
            let mut page = Canvas::new(cw * across as f32, ch * rows as f32, 1.0).unwrap();
            let back = if night { "#1F1F1F" } else { "#FFFFFF" };
            let ground = crate::canvas::Rgb::parse(back).unwrap();
            page.rect(0.0, 0.0, page.w, page.h, ground, 1.0);
            for (i, kind) in KINDS.iter().enumerate() {
                let (k, _) = drawing(kind, &id, night, w, h);
                let f = frame_of(&k, &format!("Sales by {kind}"), w, h, false);
                let [x, y, iw, ih] = f.as_ref().map_or([0.0, 0.0, w, h], |f| f.left);
                let mut cv = Canvas::new(w as f32, h as f32, 1.0).unwrap();
                let (_, prims) = drawing(kind, &id, night, iw, ih);
                if let Some(f) = &f {
                    spec::draw_with(&mut cv, &f.prims, &ctx, &|_| 1.0);
                }
                let mut inner = Canvas::new(iw as f32, ih as f32, 1.0).unwrap();
                spec::draw_with(&mut inner, &prims, &ctx, &|_| 1.0);
                cv.draw(&inner, x as f32, y as f32, 1.0);
                let at = ((i % across) as f32 * cw + 6.0, (i / across) as f32 * ch + 6.0);
                page.draw(&cv, at.0, at.1, 1.0);
                let list = |p: &[Prim]| p.iter().map(Prim::json).collect::<Vec<_>>();
                script.push(json!({
                    "sheet": format!("{name}-{tag}"), "at": [at.0, at.1], "size": [w, h], "back": back,
                    "frame": f.as_ref().map(|f| list(&f.prims)), "left": [x, y, iw, ih], "prims": list(&prims)
                }));
            }
            let path = dir.join(format!("{name}-{tag}.png"));
            std::fs::write(path, page.pm.encode_png().unwrap()).unwrap();
        }
    }
    std::fs::write(dir.join("prims.json"), json!(script).to_string()).unwrap();
}

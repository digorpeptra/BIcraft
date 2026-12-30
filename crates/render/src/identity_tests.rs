//! A visual identity drawn: its patterns, shadows, slanted ends, spaced letters and frame reach the
//! picture and the PDF, high contrast draws none of it, and `BICRAFT_IDENTITY_SHOTS=DIR` writes a
//! sheet of BIcraft's seventeen visuals in each identity, light, dark and narrow, to look at.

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
    dress(&mut prims, &k);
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

/// A slanted end crosses the value at the middle of the bar, for a bar of any side.
#[test]
fn a_slanted_end_crosses_the_value_at_its_middle() {
    let theme = json!({"identity": {"bars": {"shape": "slanted", "size": 30}, "edges": {"width": 0}}});
    let k = Look::of(None, Some(&theme));
    for (sq, cx, cy) in [("b", 100, 60), ("t", 100, 140), ("l", 140, 100), ("r", 60, 100)] {
        let (w, h) = if matches!(sq, "b" | "t") {
            (60.0, 80.0)
        } else {
            (80.0, 60.0)
        };
        let mut prims = vec![k.bar(
            100.0 - w / 2.0,
            100.0 - h / 2.0,
            w,
            h,
            "#000000",
            match sq {
                "b" => "b",
                "t" => "t",
                "l" => "l",
                _ => "r",
            },
        )];
        dress(&mut prims, &k);
        let px = pixels(&prims, 200.0, 200.0);
        let dark = |x: usize, y: usize| px[(y * 200 + x) * 4] < 128;
        // two pixels either side of the value, on the middle of the bar
        let (ax, ay, bx, by) = match sq {
            "b" => (cx, cy - 3, cx, cy + 2),
            "t" => (cx, cy + 2, cx, cy - 3),
            "l" => (cx + 2, cy, cx - 3, cy),
            _ => (cx - 3, cy, cx + 2, cy),
        };
        assert!(!dark(ax, ay) && dark(bx, by), "{sq}");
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

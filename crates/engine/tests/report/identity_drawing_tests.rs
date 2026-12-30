//! A visual identity on every golden case of BIcraft's visuals (docs/formats/visual-identity.md):
//! both drawers draw the same, the texts read, a bar's end stays at its value, and an identity
//! without a setting changes nothing.

use bicraft_render::{bvis, chart_pack, look, spec};
use serde_json::{Value, json};

use crate::visual_languages_tests::{compare, node};

fn ready(name: &str) -> Value {
    let path = format!("{}/../visuals/identities/{name}.json", crate::ENGINE);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["settings"].clone()
}

/// The ready identities, and one with what they leave out.
fn identities() -> Vec<(&'static str, Value)> {
    let mut all: Vec<(&'static str, Value)> = ["press", "poster", "soft", "comic", "night"]
        .map(|n| (n, ready(n)))
        .to_vec();
    all.push((
        "bricks",
        json!({
            "fills": {"kind": "bricks", "scale": 150, "ink": "#884422"},
            "edges": {"shadow": "soft"},
            "bars": {"shape": "slanted", "size": 40},
            "values": {"place": "inside", "spacing": 1.5, "size": 13},
            "names": {"spacing": 1, "capitals": true, "weight": 600},
            "ground": {"axisStyle": "dashed", "axisWidth": 2, "gridStyle": "dashed", "gridWidth": 2},
            "accent": {"on": "smallest"}
        }),
    ));
    all.push((
        "lines",
        json!({"fills": {"kind": "lines"}, "accent": {"on": "last", "color": "#AA0000"}, "bars": {"shape": "pill"}}),
    ));
    all
}

/// The theme of a case in identity `id`.
fn themed(theme: &Value, id: &Value) -> Value {
    let mut t = if theme.is_object() {
        theme.clone()
    } else {
        json!({})
    };
    t["identity"] = id.clone();
    t
}

type Pack = (String, &'static str, Value, f64, f64);

fn packs(id: &Value) -> Vec<Pack> {
    crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases())
        .map(|(name, kind, mut input, w, h)| {
            input["theme"] = themed(&input["theme"], id);
            (name.to_string(), kind, input, w, h)
        })
        .collect()
}

fn charts(id: &Value) -> Vec<(&'static str, &'static str, Value, Value, f64, f64)> {
    crate::bvis_tests::cases()
        .into_iter()
        .map(|(name, kind, data, opts, w, h)| {
            let mut opts = if opts.is_object() { opts } else { json!({}) };
            opts["$theme"] = themed(&opts["$theme"], id);
            (name, kind, data, opts, w, h)
        })
        .collect()
}

/// Every drawing of the golden cases in identity `id`: a name, its primitives, its size.
fn drawings(id: &Value) -> Vec<(String, Vec<Value>, f64, f64)> {
    let list = |v: Value| match v {
        Value::Array(l) => l,
        mut v => v["prims"].as_array_mut().map(std::mem::take).unwrap_or_default(),
    };
    let mut out = Vec::new();
    for (name, kind, input, w, h) in packs(id) {
        let got = chart_pack::layout(kind, &input, w, h).json();
        out.push((format!("{kind} {name}"), list(got), w, h));
    }
    for (name, kind, data, opts, w, h) in charts(id) {
        let got = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
        out.push((format!("{kind} {name}"), list(got), w, h));
    }
    for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
        if let Ok(s) = spec::parse(&sp) {
            let theme = themed(&Value::Null, id);
            let prims = spec::layout_themed(&s, &spec::SpecData::from_json(&data), w, h, &theme);
            let prims = prims.iter().map(spec::Prim::json).collect();
            out.push((format!("spec {name}"), prims, w, h));
        }
    }
    out
}

/// Runs `body` over `cases` in the TypeScript `js` and holds it equal to the Rust's drawings.
fn held(js: Result<String, String>, body: &str, cases: Vec<(String, Value, Value)>) {
    let (mut rust, mut given) = (Vec::new(), Vec::new());
    for (name, drawn, case) in cases {
        rust.push((name, drawn));
        given.push(case);
    }
    assert!(!rust.is_empty());
    if let Some(ts) = node(js.unwrap().trim_end().trim_end_matches(';'), body, &given) {
        compare(&ts, &rust);
    }
}

#[test]
fn both_drawers_agree_on_the_packs() {
    let (mut charts, mut tables) = (Vec::new(), Vec::new());
    for (tag, id) in identities() {
        for (name, kind, input, w, h) in packs(&id) {
            let got = chart_pack::layout(kind, &input, w, h).json()["prims"].clone();
            let case = json!({"kind": kind, "input": input, "w": w, "h": h});
            let to = if matches!(kind, "card" | "slicer" | "matrix") {
                &mut tables
            } else {
                &mut charts
            };
            to.push((format!("{tag}, {name}"), got, case));
        }
    }
    let body = "return M.layout(c.kind, c.input, c.w, c.h).prims;";
    held(bicraft_engine::chart_pack::layout_script(), body, charts);
    held(bicraft_engine::table_pack::layout_script(), body, tables);
}

#[test]
fn both_drawers_agree_on_the_charts() {
    for def in bvis::KINDS {
        let mut cases = Vec::new();
        for (tag, id) in identities() {
            for (name, kind, data, opts, w, h) in charts(&id).into_iter().filter(|c| c.1 == *def) {
                let got = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
                let case = json!({"data": data, "opts": opts, "w": w, "h": h});
                cases.push((format!("{tag}, {name}"), got, case));
            }
        }
        let body = "var out = {units: [], hits: []}; return M.turn(M.layoutSaid(M.layout, \
                    M.dataFromJson(c.data), c.opts, c.w, c.h, out), c.opts, c.data.locale || '', c.w);";
        held(bicraft_engine::bvis::layout_script(def), body, cases);
    }
}

#[test]
fn both_drawers_agree_on_the_spec() {
    let mut cases = Vec::new();
    for (tag, id) in identities() {
        let theme = themed(&Value::Null, &id);
        for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
            let Ok(s) = spec::parse(&sp) else { continue };
            let prims = spec::layout_themed(&s, &spec::SpecData::from_json(&data), w, h, &theme);
            let prims = Value::Array(prims.iter().map(spec::Prim::json).collect());
            let case = json!({"spec": sp, "data": data, "w": w, "h": h, "theme": theme});
            cases.push((format!("{tag}, {name}"), prims, case));
        }
    }
    let body = "return M.layout(M.parse(c.spec), M.dataFromJson(c.data), c.w, c.h, undefined, c.theme);";
    held(bicraft_engine::spec_visual::layout_script(), body, cases);
}

/// The frame both drawers draw round a visual: wide and narrow, low, from right to left.
#[test]
fn both_drawers_frame_alike() {
    let mut cases = Vec::new();
    for (tag, id) in identities() {
        for (w, h) in [(640.0, 360.0), (360.0, 300.0), (150.0, 90.0), (20.0, 20.0)] {
            for (title, rtl) in [
                ("Sales by City", false),
                ("المبيعات", true),
                ("A very long title that no narrow visual has room for", false),
            ] {
                let theme = themed(&json!({"background": "#FFFFFF"}), &id);
                let k = look::Look::of(None, Some(&theme));
                let f = bicraft_render::identity::frame_of(&k, title, w, h, rtl);
                let drawn = f.map_or(Value::Null, |f| {
                    json!({
                        "prims": f.prims.iter().map(spec::Prim::json).collect::<Vec<_>>(),
                        "x": f.left[0], "y": f.left[1], "w": f.left[2], "h": f.left[3]
                    })
                });
                let case = json!({"theme": theme, "title": title, "w": w, "h": h, "rtl": rtl});
                cases.push((format!("{tag} {w}x{h} {title}"), drawn, case));
            }
        }
    }
    let body = "return M.frameOf(M.lookOf({}, c.theme), c.title, c.w, c.h, c.rtl);";
    held(bicraft_engine::visual_runtime::helpers_script(), body, cases);
}

fn num(p: &Value, k: &str) -> f64 {
    p[k].as_f64().unwrap_or(0.0)
}

/// The end of each bar, plain and dressed: the outline is inside, a slanted end is at the value in
/// its middle, and no bar of any size reaches further than it did.
#[test]
fn a_bar_keeps_its_value_in_every_shape() {
    let plain = drawings(&json!({"bars": {"shape": "rounded", "size": 3}, "edges": {"width": 0}}));
    for (tag, id) in [
        (
            "slanted",
            json!({"bars": {"shape": "slanted", "size": 60}, "edges": {"width": 6}}),
        ),
        ("pill", json!({"bars": {"shape": "pill"}, "edges": {"width": 10}})),
        (
            "rounded",
            json!({"bars": {"shape": "rounded", "size": 60}, "edges": {"width": 2}}),
        ),
    ] {
        let mut seen = 0;
        for ((name, was, ..), (_, now, ..)) in plain.iter().zip(drawings(&id)) {
            assert_eq!(was.len(), now.len(), "{name}");
            for (a, b) in was.iter().zip(&now) {
                let Some(sq) = a["sq"].as_str().filter(|_| a["t"] == "rect") else {
                    continue;
                };
                seen += 1;
                // (an outline of the visual's own stays as it draws it)
                let half = if a["stroke"].is_string() {
                    0.0
                } else {
                    num(b, "sw") / 2.0
                };
                let ends = |p: &Value, by: f64| match sq {
                    "b" => num(p, "y") - by,
                    "t" => num(p, "y") + num(p, "h") + by,
                    "l" => num(p, "x") + num(p, "w") + by,
                    _ => num(p, "x") - by,
                };
                assert!(
                    (ends(a, 0.0) - ends(b, half)).abs() < 0.03,
                    "{tag} {name}: {a} {b}"
                );
                // it leans by no more than its length
                let along = if matches!(sq, "b" | "t") {
                    num(a, "h")
                } else {
                    num(a, "w")
                };
                assert!(num(b, "slant") <= along / 2.0 + 0.01, "{tag} {name}: {a} {b}");
            }
        }
        assert!(seen > 500, "{tag}: {seen}");
    }
}

/// A text of the identities reads at 4.5:1 on its ground, and stands on a plate over a pattern.
#[test]
fn the_texts_read_in_every_identity() {
    for (tag, id) in identities() {
        for theme in [json!({}), json!({"background": "#1F1F1F"})] {
            let k = look::Look::of(None, Some(&themed(&theme, &id)));
            for (what, ink) in [("values", &k.label), ("names", &k.text)] {
                let r = look::contrast(ink, &k.back);
                assert!(r >= 4.5, "{tag} {theme} {what}: {ink} on {}: {r}", k.back);
            }
        }
        for (name, prims, ..) in drawings(&id) {
            for (i, t) in prims.iter().enumerate() {
                if t["t"] != "text" || num(t, "rotate") != 0.0 || t["text"] == "" {
                    continue;
                }
                let wide = t["text"].as_str().unwrap().chars().count() as f64 * num(t, "size") * 0.55;
                let x = match t["anchor"].as_str() {
                    Some("start") => num(t, "x") + wide / 2.0,
                    Some("end") => num(t, "x") - wide / 2.0,
                    _ => num(t, "x"),
                };
                let y = num(t, "y");
                let over = prims[..i].iter().rev().find(|p| {
                    if p["t"] == "circle" {
                        return (num(p, "cx") - x).hypot(num(p, "cy") - y) <= num(p, "r");
                    }
                    p["t"] == "rect"
                        && num(p, "opacity") > 0.0
                        && (num(p, "x")..=num(p, "x") + num(p, "w")).contains(&x)
                        && (num(p, "y")..=num(p, "y") + num(p, "h")).contains(&y)
                });
                if over.is_some_and(|p| p["pat"].is_object()) {
                    // (an ink the case itself chose stays as it is)
                    assert!(
                        t["plate"].is_string() || !inked_by_look(t, &id),
                        "{tag} {name}: {t} on {}",
                        over.unwrap()
                    );
                }
            }
        }
    }
}

fn inked_by_look(t: &Value, id: &Value) -> bool {
    let k = look::Look::of(None, Some(&themed(&json!({}), id)));
    [&*k.label, &*k.text, "#FFFFFF", "#000000"].contains(&t["fill"].as_str().unwrap_or(""))
}

#[test]
fn no_setting_changes_nothing() {
    for (a, b) in drawings(&Value::Null)
        .iter()
        .zip(drawings(&json!({"fills": {"kind": "stripes"}})))
    {
        assert_eq!(*a, b);
    }
}

/// What stands out is the value the reader is told of.
#[test]
fn the_accent_is_on_the_row_it_names() {
    let data = |rule: Value| {
        json!({
            "rows": [["Lyon", null, null, null, 62], ["Lille", null, null, null, 88], ["Nantes", null, null, null, 47]],
            "options": {"showTotal": false}, "lang": "en", "fills": {"idAccent.color": rule}
        })
    };
    let lit = |on: Value, rule: Value| -> Vec<bool> {
        let mut input = data(rule);
        input["theme"] = themed(&Value::Null, &json!({"accent": on}));
        let out = chart_pack::layout("waterfall", &input, 500.0, 300.0);
        out.hits
            .iter()
            .filter(|h| h["row"].as_i64() >= Some(0))
            .map(|h| out.prims[h["prim"].as_u64().unwrap() as usize].json()["fill"] == "#AA0011")
            .collect()
    };
    let color = "#AA0011";
    let none = json!([null, null, null]);
    assert_eq!(
        lit(json!({"on": "largest", "color": color}), none.clone()),
        [false, true, false]
    );
    assert_eq!(
        lit(json!({"on": "smallest", "color": color}), none.clone()),
        [false, false, true]
    );
    assert_eq!(
        lit(json!({"on": "last", "color": color}), none.clone()),
        [false, false, true]
    );
    assert_eq!(
        lit(
            json!({"on": "named", "name": "lyon ", "color": color}),
            none.clone()
        ),
        [true, false, false]
    );
    assert_eq!(
        lit(json!({"on": "none", "color": color}), none),
        [false, false, false]
    );
    assert_eq!(
        lit(json!({"on": "none"}), json!([color, null, color])),
        [true, false, true]
    );
}

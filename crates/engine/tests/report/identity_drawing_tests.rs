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
    all.extend(icons());
    all.push((
        "lines",
        json!({"fills": {"kind": "lines"}, "accent": {"on": "last", "color": "#AA0000"}, "bars": {"shape": "pill"}}),
    ));
    let images = json!({"leaf": {"w": 40, "h": 30}, "photo": {"w": 200, "h": 130, "opaque": true}});
    all.push((
        "images",
        json!({
            "fills": {"kind": "image", "color1": "#3D405B", "image1": "leaf", "image2": "photo", "image3": "gone", "imageRepeat": "bricks",
                "imageGap": 3, "imageTurn": 15, "imageStart": "visual"},
            "ground": {"color": "#FFF8EE", "image": "photo", "imageRepeat": "cover", "imageOpacity": 30, "corner": 8,
                "shadow": "soft", "edgeWidth": 2},
            "title": {"show": true},
            "images": images.clone()
        }),
    ));
    let art = |n: &str| bicraft_lucide::get(n).unwrap().outline().unwrap();
    let motifs = json!({
        "marks": [{"icon": "sun"}, {"image": "leaf"}, {"icon": "gone"}],
        "of": {"North": {"icon": "wind"}, "a": {"icon": "wind"}},
        "art": {"sun": art("sun"), "wind": art("wind")}
    });
    all.push((
        "motifs",
        json!({
            "fills": {"kind": "motif", "color1": "#3D405B", "motifs": motifs.to_string()},
            "ground": {"color": "#FFF8EE", "motifs": motifs.to_string(), "motifWhere": "chart", "margin": 6},
            "title": {"show": true}, "values": {"place": "inside"},
            "images": images.clone()
        }),
    ));
    all.push(("named", json!({"fills": {"named": every_name()}})));
    all.push((
        "motifs, turned",
        json!({
            "fills": {"kind": "motif", "motifs": motifs.to_string(), "motifInk": "darker", "motifSize": 9, "motifGap": 5,
                "motifTurn": 30, "motifStrength": 60, "motifRows": "straight"},
            "ground": {"color": "#102030", "to": "#305070", "motifs": motifs.to_string(), "motifStrength": 70,
                "corner": 9, "shadow": "soft"},
            "title": {"show": true}, "accent": {"on": "largest"}, "edges": {"width": 1},
            "images": images.clone()
        }),
    ));
    all.push((
        "stencils",
        json!({
            "fills": {"kind": "image", "image1": "photo", "imageInk": "mark", "imageUnit": "points", "imageSize": 18},
            "ground": {"image": "leaf", "imageInk": "mark", "imageRepeat": "mirror"},
            "accent": {"on": "largest"},
            "images": images
        }),
    ));
    all
}

/// A colour of its own, by its name, for every text of the golden cases (`bicraft_render::named`).
fn every_name() -> String {
    fn texts(v: &Value, out: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::String(s)
                if !s.trim().is_empty() && s.chars().count() < 40 && !s.chars().any(char::is_control) =>
            {
                out.insert(s.trim().to_string());
            }
            Value::Array(l) => l.iter().for_each(|x| texts(x, out)),
            Value::Object(o) => o.values().for_each(|x| texts(x, out)),
            _ => {}
        }
    }
    let mut all = std::collections::BTreeSet::new();
    for (_, _, input, ..) in packs(&Value::Null) {
        for k in ["rows", "names"] {
            texts(&input[k], &mut all);
        }
    }
    for (_, _, data, ..) in crate::spec_visual_tests::cases() {
        texts(&data, &mut all);
    }
    // (not the days and the numbers, which would fill the list)
    let pairs: Vec<(String, String)> = all
        .into_iter()
        .filter(|n| !n.starts_with(|c: char| c.is_ascii_digit() || c == '-'))
        .take(900)
        .map(|n| (n, NAMED.to_string()))
        .collect();
    let text = bicraft_render::named::text_of(&pairs);
    assert!(text.len() < 30_000, "{}", text.len());
    text
}

const NAMED: &str = "#1C7A3E";

/// A colour given to a name reaches the marks of that name in every visual whose colours tell values apart, moves
/// no mark (a text is placed again where it has room and reads), and no other visual takes one (G151).
#[test]
fn a_colour_by_name_reaches_every_visual_that_tells_values_apart() {
    let named = json!({"fills": {"named": every_name()}});
    let shape = |prims: &[Value]| -> Vec<Value> {
        let mut l = prims.to_vec();
        for p in &mut l {
            if let Some(o) = p.as_object_mut() {
                let text = o["t"] == "text";
                o.retain(|k, _| {
                    !(text && (k == "x" || k == "y"))
                        && !matches!(
                            k.as_str(),
                            "fill" | "stroke" | "grad" | "color" | "ink" | "plate" | "size"
                        )
                });
            }
        }
        l
    };
    let mut took = std::collections::BTreeSet::new();
    for (a, b) in drawings(&Value::Null).iter().zip(drawings(&named)) {
        let kind = a.0.split(' ').next().unwrap();
        if Value::Array(b.1.clone()).to_string().contains(NAMED) {
            took.insert(kind.to_string());
            assert!(bicraft_render::identity::NAMED.contains(&kind), "{}", a.0);
        }
        assert_eq!(shape(&a.1), shape(&b.1), "{}", a.0);
    }
    let map = crate::map_tests::cases().into_iter().any(|(_, mut input, w, h)| {
        let mut names = Vec::new();
        for r in input["rows"].as_array().unwrap() {
            names.extend(
                r.as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| (s.to_string(), NAMED.to_string())),
            );
        }
        names.truncate(400);
        input["theme"] = themed(
            &input["theme"],
            &json!({"fills": {"named": bicraft_render::named::text_of(&names)}}),
        );
        chart_pack::layout("map", &input, w, h).json()["prims"]
            .to_string()
            .contains(NAMED)
    });
    if map {
        took.insert("map".into());
    }
    for kind in bicraft_render::identity::NAMED {
        assert!(took.contains(kind), "no colour by name in a {kind}: {took:?}");
    }
}

/// A filter that takes away the first rows leaves each value its colour, where the colours by place go to others: a
/// Sankey's nodes, a ring's parts (G113, G151).
#[test]
fn a_name_keeps_its_colour_when_the_rows_before_it_leave() {
    let ring = |rows: Value| {
        let mut input = json!({"rows": rows, "options": {"sort": "data"}, "lang": "en"});
        input["theme"] = themed(&Value::Null, &json!({"fills": {"named": "south = #1C7A3E"}}));
        let out = chart_pack::layout("ring", &input, 400.0, 300.0);
        let at = |name: &str| {
            let row = input["rows"]
                .as_array()
                .unwrap()
                .iter()
                .position(|r| r[0] == name)?;
            let hit = out.hits.iter().find(|h| h["row"] == json!(row))?;
            Some(out.prims[hit["prim"].as_u64()? as usize].json()["fill"].clone())
        };
        (at("South"), at("East"))
    };
    let all = ring(json!([["North", 5], ["South", 4], ["East", 3]]));
    let less = ring(json!([["South", 4], ["East", 3]]));
    assert_eq!(all.0, Some(json!(NAMED)));
    assert_eq!(less.0, all.0, "the named one");
    assert_ne!(less.1, all.1, "one by place takes another's");
    let sankey = |rows: Value| {
        let mut input = json!({"rows": rows, "options": {}, "lang": "en"});
        input["theme"] = themed(&Value::Null, &json!({"fills": {"named": "C = #1C7A3E"}}));
        let out = chart_pack::layout("sankey", &input, 500.0, 300.0);
        let hit = out.hits.iter().find(|h| h["label"] == "C").unwrap().clone();
        out.prims[hit["prim"].as_u64().unwrap() as usize].json()["fill"].clone()
    };
    assert_eq!(sankey(json!([["A", "C", 5], ["B", "C", 4]])), NAMED);
    assert_eq!(sankey(json!([["B", "C", 4]])), NAMED);
}

/// Identities with icons for every value: in each place, by rules, on a disc, as pictograms.
fn icons() -> Vec<(&'static str, Value)> {
    let art = |n: &str| bicraft_lucide::get(n).unwrap().outline().unwrap();
    let list = json!({
        "of": {"North": {"icon": "sun", "color": "#BF8700"}, "a": {"icon": "wind"}},
        "others": {"icon": "circle-dot"},
        "rules": [{"if": "between", "n": 10, "to": 60, "icon": "arrow-up", "color": "#1A7F37"},
                  {"if": "under_target", "icon": "triangle-alert"}],
        "art": {"sun": art("sun"), "wind": art("wind"), "circle-dot": art("circle-dot"),
                "arrow-up": art("arrow-up"), "triangle-alert": art("triangle-alert")}
    })
    .to_string();
    vec![
        ("icons before", json!({"icons": {"list": list}})),
        (
            "icons after",
            json!({"icons": {"list": list, "place": "after", "size": 170, "gap": 20, "disc": true, "ink": "mark"},
                   "names": {"capitals": true}}),
        ),
        (
            "icons instead",
            json!({"icons": {"list": list, "place": "instead", "size": 200, "ink": "own", "color": "#AA1100"},
                   "fills": {"kind": "bricks"}}),
        ),
        (
            "icons over",
            json!({"icons": {"list": list, "place": "figure", "disc": true, "discColor": "#FFE9A8"}}),
        ),
        (
            "icons inside",
            json!({"icons": {"list": list, "place": "inside", "size": 160}, "fills": {"kind": "dotted"}}),
        ),
        (
            "icons pictured",
            json!({"icons": {"list": json!({"others": {"image": "leaf"}, "of": {"a": {"image": "none"}}}).to_string(), "size": 180, "disc": true},
                   "images": {"leaf": {"w": 64, "h": 48, "opaque": false}}}),
        ),
        (
            "pictograms",
            json!({"icons": {"list": list, "repeat": 10, "ink": "mark"}, "bars": {"round": 30}}),
        ),
    ]
}

/// The theme of a case in identity `id`.
pub(crate) fn themed(theme: &Value, id: &Value) -> Value {
    let mut t = if theme.is_object() {
        theme.clone()
    } else {
        json!({})
    };
    t["identity"] = id.clone();
    t
}

pub(crate) type Pack = (String, &'static str, Value, f64, f64);

pub(crate) fn packs(id: &Value) -> Vec<Pack> {
    crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases())
        .chain(rings())
        .map(|(name, kind, mut input, w, h)| {
            input["theme"] = themed(&input["theme"], id);
            (name.to_string(), kind, input, w, h)
        })
        .collect()
}

/// The ring's cases, wide.
fn rings() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let all = crate::ring_tests::cases().into_iter();
    all.filter(|c| c.3 == 460.0 && !c.0.ends_with("_dark"))
        .map(|(name, kind, input, w, h)| (&*Box::leak(name.into_boxed_str()), kind, input, w, h))
        .collect()
}

pub(crate) fn charts(id: &Value) -> Vec<(&'static str, &'static str, Value, Value, f64, f64)> {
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
pub(crate) fn held(js: Result<String, String>, body: &str, cases: Vec<(String, Value, Value)>) {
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

/// The map's four styles, wide, narrow and dark, in every identity.
#[test]
fn both_drawers_agree_on_the_map() {
    let of = ["light", "light_legend", "flows", "areas_regions", "density"];
    let mut cases = Vec::new();
    for (tag, id) in identities() {
        for (name, mut input, w, h) in crate::map_tests::cases() {
            let style = name.trim_end_matches("_360").trim_end_matches("_dark");
            if !of.contains(&style) {
                continue;
            }
            input["theme"] = themed(&input["theme"], &id);
            let got = chart_pack::layout("map", &input, w, h).json()["prims"].clone();
            let case = json!({"input": input, "w": w, "h": h});
            cases.push((format!("{tag}, {name}"), got, case));
        }
    }
    let body = "return M.layout('map', c.input, c.w, c.h).prims;";
    held(bicraft_engine::chart_pack::layout_script(), body, cases);
}

/// A country keeps the shade of its value under a pattern, the greatest stands out whole and plain, and
/// the words have the identity's fonts.
#[test]
fn a_map_wears_what_has_a_meaning_on_it() {
    let drawn = |name: &str, id: Value| {
        let mut l = crate::map_tests::cases().into_iter();
        let (_, mut input, w, h) = l.find(|c| c.0 == name).unwrap();
        input["theme"] = themed(&input["theme"], &id);
        chart_pack::layout("map", &input, w, h)
    };
    let id = json!({
        "fills": {"kind": "hatched"}, "accent": {"on": "largest", "color": "#AA1100"},
        "names": {"family": "Georgia"}, "values": {"family": "Consolas"}
    });
    let out = drawn("areas_regions", id.clone());
    let prims: Vec<Value> = out.prims.iter().map(spec::Prim::json).collect();
    let of = |h: &Value| -> Vec<Value> {
        let more = h["more"].as_array().cloned().unwrap_or_default();
        let all = std::iter::once(&h["prim"]).chain(&more);
        all.map(|i| prims[i.as_u64().unwrap() as usize].clone()).collect()
    };
    let marks = || out.hits.iter().filter(|h| h["value"].is_number());
    let greatest = marks()
        .max_by(|a, b| {
            a["value"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["value"].as_f64().unwrap())
        })
        .unwrap();
    let mut inks = std::collections::BTreeSet::new();
    for h in marks() {
        for p in of(h) {
            if h == greatest {
                assert!(p["fill"] == "#AA1100" && p["pat"].is_null(), "{p}");
            } else {
                inks.insert(p["pat"]["ink"].as_str().unwrap().to_string());
            }
        }
    }
    assert!(inks.len() > 2, "{inks:?}");
    for (part, family) in [("France", "Georgia"), ("k", "Consolas")] {
        let words = drawn("light", id.clone()).prims;
        let words: Vec<Value> = words.iter().map(spec::Prim::json).collect();
        let t = |t: &str| (part == "k" && t.starts_with(|c: char| c.is_ascii_digit())) || t == part;
        let l: Vec<&Value> = words
            .iter()
            .filter(|p| p["text"].as_str().is_some_and(t))
            .collect();
        assert!(!l.is_empty() && l.iter().all(|p| p["family"] == family), "{l:?}");
    }
    // the curve of the greatest flow is one with its ends
    let out = drawn("flows", json!({"accent": {"on": "largest", "color": "#AA1100"}}));
    let lit = |p: &spec::Prim| p.json()["stroke"] == "#AA1100";
    assert!(out.prims.iter().filter(|p| lit(p)).count() > 5);
    assert_eq!(
        out.prims.iter().filter(|p| p.json()["fill"] == "#AA1100").count(),
        3
    );
}

/// What draws nothing on a map is no setting of it.
#[test]
fn a_map_offers_no_setting_without_a_meaning() {
    let caps = bicraft_engine::chart_pack::capabilities(bicraft_engine::chart_pack::find("map").unwrap());
    let has = |o: &str, p: &str| !caps["objects"][o]["properties"][p].is_null();
    assert!(!has("idBars", "slant") && !has("idEdges", "shadow") && !has("idGround", "gridColor"));
    assert!(
        has("idFills", "kind") && has("idEdges", "width") && has("idAccent", "on") && has("idTitle", "show")
    );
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
                        "x": f.left[0], "y": f.left[1], "w": f.left[2], "h": f.left[3],
                        "title": f.title, "over": f.over, "lost": f.lost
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

pub(crate) fn num(p: &Value, k: &str) -> f64 {
    p[k].as_f64().unwrap_or(0.0)
}

/// The end of each bar, plain and dressed: its outline is inside, a slanted end has its furthest
/// corner at the value, and no bar of any size reaches further than it did.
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
            // (a drawing without a bar: a ring, whose thicker edges leave room for fewer figures)
            if !was.iter().any(|a| a["sq"].is_string()) {
                continue;
            }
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

/// The packaged visuals draw a slanted end inside its bar's box, its furthest corner at the value.
#[test]
fn the_packages_slant_an_end_before_its_value() {
    let cases: Vec<Value> = ["b", "t", "l", "r"].map(|sq| json!({"sq": sq})).to_vec();
    let body = "return M.slantPath(100, 100, 60, 80, 20, c.sq);";
    let js = bicraft_engine::visual_runtime::helpers_script().unwrap();
    let Some(got) = node(js.trim_end().trim_end_matches(';'), body, &cases) else {
        return;
    };
    let points = |v: &Value| -> Vec<(f64, f64)> {
        let path = v.as_str().unwrap().trim_matches(['M', 'Z']).to_string();
        let two = |p: &str| {
            let (x, y) = p.split_once(',').unwrap();
            (x.parse().unwrap(), y.parse().unwrap())
        };
        path.split('L').map(two).collect()
    };
    for (c, v) in cases.iter().zip(got.as_array().unwrap()) {
        let p = points(v);
        assert!(
            p.iter()
                .all(|(x, y)| (100.0..=160.0).contains(x) && (100.0..=180.0).contains(y)),
            "{c} {v}"
        );
        assert!(
            p.contains(&(160.0, if c["sq"] == "t" { 180.0 } else { 100.0 })) || c["sq"] == "r",
            "{c} {v}"
        );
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

/// A flow of a Sankey and a day of a calendar stand out by their value, their name or a measure's
/// rule; so does a place of a map by a rule.
#[test]
fn flows_days_and_places_stand_out() {
    let color = "#AA0011";
    let lit = |kind: &str, rows: &Value, accent: Value, rule: Value| -> Vec<Value> {
        // (a map's latitude and longitude are not bound)
        let names = json!([
            "A",
            if kind == "map" { "" } else { "B" },
            if kind == "map" { "" } else { "C" },
            "",
            "",
            "F"
        ]);
        let input = json!({"rows": rows, "names": names, "options": {}, "lang": "en",
            "fills": {"idAccent.color": rule}, "theme": themed(&Value::Null, &json!({"accent": accent}))});
        let out = chart_pack::layout(kind, &input, 600.0, 320.0);
        let fill = |h: &Value| out.prims[h["prim"].as_u64().unwrap() as usize].json()["fill"].clone();
        out.hits.iter().filter(|h| fill(h) == color).cloned().collect()
    };
    let none = json!([null, null, null]);
    let of = |on: &str, name: &str| json!({"on": on, "name": name, "color": color});
    let flows = json!([["A", "X", 5], ["A", "Y", 9], ["B", "X", 2]]);
    let ends = |l: Vec<Value>| -> Vec<String> {
        l.iter()
            .map(|h| match h["link"].is_number() {
                true => format!(
                    "{}-{}",
                    h["source"].as_str().unwrap(),
                    h["target"].as_str().unwrap()
                ),
                false => h["name"].as_str().unwrap().to_string(),
            })
            .collect()
    };
    assert_eq!(
        ends(lit("sankey", &flows, of("largest", ""), none.clone())),
        ["A-Y"]
    );
    assert_eq!(
        ends(lit("sankey", &flows, of("smallest", ""), none.clone())),
        ["B-X"]
    );
    assert_eq!(ends(lit("sankey", &flows, of("last", ""), none.clone())), ["B-X"]);
    assert_eq!(
        ends(lit("sankey", &flows, of("named", "b"), none.clone())),
        ["B-X", "B"]
    );
    let rule = json!([color, null, null]);
    assert_eq!(ends(lit("sankey", &flows, of("none", ""), rule.clone())), ["A-X"]);

    let days = json!([["2026-03-02", 4], ["2026-03-03", 9], ["2026-03-04", 1]]);
    let value = |l: Vec<Value>| l.iter().map(|h| h["value"].as_f64().unwrap()).collect::<Vec<_>>();
    assert_eq!(
        value(lit("calendar", &days, of("largest", ""), none.clone())),
        [9.0]
    );
    assert_eq!(
        value(lit("calendar", &days, of("smallest", ""), none.clone())),
        [1.0]
    );
    assert_eq!(value(lit("calendar", &days, of("none", ""), rule.clone())), [4.0]);

    let places = json!([
        ["Paris", null, null, null, null, 4],
        ["Madrid", null, null, null, null, 9],
        ["Rome", null, null, null, null, 2]
    ]);
    assert_eq!(value(lit("map", &places, of("none", ""), rule)), [4.0]);
}

/// Every visual whose colour that stands out may come from a rule is given the rule's colours.
#[test]
fn a_rule_is_offered_where_it_is_drawn() {
    for kind in bicraft_render::identity::RULED {
        assert!(
            bicraft_engine::bvis::ROW_COLORS.contains(&(kind, "idAccent", "color")),
            "{kind}"
        );
    }
}

/// The eight first colours of a palette are an identity's to give, and a hard shadow does not go
/// past the value at the end of its bar.
#[test]
fn eight_colors_and_a_shadow_that_stops_at_the_value() {
    let fills: Value = (1..=8)
        .map(|i| (format!("color{i}"), json!(format!("#0{i}0{i}0{i}"))))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let k = look::Look::of(None, Some(&themed(&json!({}), &json!({"fills": fills}))));
    let got: Vec<String> = (0..8).map(|i| k.color(i)).collect();
    assert_eq!(got[7], "#080808");
    assert_eq!(got[4], "#050505");
    let id = json!({"edges": {"shadow": "hard", "shadowX": 4, "shadowY": -4}});
    let mut bars = 0;
    for (tag, prims, _, _) in drawings(&id) {
        for p in prims
            .iter()
            .filter(|p| p["cast"].is_object() && p["sq"].is_string())
        {
            bars += 1;
            let (x, y) = (num(&p["cast"], "x"), num(&p["cast"], "y"));
            let past = match p["sq"].as_str().unwrap() {
                "l" => x > 0.0,
                "r" => x < 0.0,
                "b" => y < 0.0,
                _ => y > 0.0,
            };
            assert!(!past, "{tag}: {p}");
        }
    }
    assert!(bars > 20, "{bars}");
}

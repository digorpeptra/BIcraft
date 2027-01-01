//! The zones of BIcraft's visuals (docs/formats/visual-zones.md) on every golden case: both drawers
//! place the same, a chart stands where it is asked or says that it could not, its legend is never
//! over it unless asked, and charts given one place line up.

use bicraft_render::{bvis, chart_pack, look, spec};
use serde_json::{Value, json};

use crate::identity_drawing_tests::{Pack, charts, held, packs, themed};

/// Sets of zones, each part alone and together, in percent and in pixels.
fn sets() -> Vec<(&'static str, Value)> {
    vec![
        (
            "chart",
            json!({"chartZone": {"x": 20, "y": 25, "width": 60, "height": 45}}),
        ),
        (
            "legend left",
            json!({"legendZone": {"side": "left", "size": 30, "align": "end"}}),
        ),
        (
            "legend rows",
            json!({"legendZone": {"side": "bottom", "size": 70, "unit": "pixels", "align": "center", "margin": 4}}),
        ),
        (
            "legend free",
            json!({"legendZone": {"side": "free", "x": 60, "y": 4, "width": 38, "height": 30}}),
        ),
        (
            "legend with more than its room",
            json!({"legendZone": {"side": "free", "x": 60, "y": 4, "width": 38, "height": 17}}),
        ),
        (
            "legend over",
            json!({"legendZone": {"side": "free", "x": 30, "y": 30, "width": 30, "height": 40, "over": true},
                "chartZone": {"x": 15, "width": 80}}),
        ),
        (
            "axes and notice",
            json!({"axesZone": {"beside": 90, "under": 60, "unit": "pixels"},
                "noticeZone": {"side": "top", "align": "end", "size": 24, "unit": "pixels"}, "chartZone": {"margin": 6}}),
        ),
        (
            "all, in an area",
            json!({"legendZone": {"side": "right"}, "chartZone": {"y": 30, "height": 40}, "fills": {"kind": "hatched"}}),
        ),
        (
            "an identity, in an area",
            json!({"legendZone": {"side": "left", "size": 34}, "bars": {"end": "slanted", "size": 14},
                "names": {"family": "Consolas, monospace"}, "values": {"family": "'Arial Black'", "weight": 800},
                "edges": {"width": 2, "shadow": "hard"}, "accent": {"on": "largest", "color": "#AA1100"}}),
        ),
    ]
}

/// The theme of a case with zones `id`, in the room a title leaves for the last set.
fn zoned(theme: &Value, tag: &str, id: &Value, w: f64, h: f64) -> Value {
    let mut t = themed(theme, id);
    if tag.ends_with("area") {
        t["area"] = json!([10.0, 30.0, w - 20.0, h - 40.0]);
    }
    t
}

/// What a drawing gives: its primitives, its zones and its legend's view.
fn told(prims: Vec<Value>, zones: Option<Value>, legend: Option<Value>) -> Value {
    json!({"prims": prims, "zones": zones, "legend": legend})
}

type Case = (String, Value, Value);

/// The pack's cases, the ring's in every place and size and the map's styles among them.
fn all_packs() -> Vec<Pack> {
    let maps = ["light", "light_legend", "flows", "areas_regions", "density"];
    let maps = crate::map_tests::cases().into_iter().filter(move |c| {
        let style = c.0.trim_end_matches("_360").trim_end_matches("_dark");
        maps.contains(&style)
    });
    let packs = packs(&Value::Null).into_iter().filter(|c| c.1 != "ring");
    packs
        .chain(crate::ring_tests::cases())
        .chain(maps.map(|(name, input, w, h)| (name, "map", input, w, h)))
        .collect()
}

fn pack_cases() -> (Vec<Case>, Vec<Case>) {
    let (mut pack, mut tables) = (Vec::new(), Vec::new());
    for (tag, id) in sets() {
        for (name, kind, mut input, w, h) in all_packs() {
            input["theme"] = zoned(&input["theme"], tag, &id, w, h);
            let out = chart_pack::layout(kind, &input, w, h);
            let got = told(
                out.prims.iter().map(spec::Prim::json).collect(),
                out.zones.as_ref().map(bicraft_render::zones::Zones::json),
                out.legend.as_ref().map(|l| l.json()),
            );
            let to = if matches!(kind, "card" | "slicer" | "matrix") {
                &mut tables
            } else {
                &mut pack
            };
            let case = json!({"kind": kind, "input": input, "w": w, "h": h});
            to.push((format!("{tag}, {kind} {name}"), got, case));
        }
    }
    (pack, tables)
}

const TOLD: &str = "return {prims: r.prims, zones: r.zones || null, legend: r.legend || null};";

#[test]
fn both_drawers_place_the_packs_alike() {
    let (pack, tables) = pack_cases();
    let body = format!("var r = M.layout(c.kind, c.input, c.w, c.h); {TOLD}");
    held(bicraft_engine::chart_pack::layout_script(), &body, pack);
    held(bicraft_engine::table_pack::layout_script(), &body, tables);
}

fn chart_cases(def: &str) -> Vec<Case> {
    let mut out = Vec::new();
    for (tag, id) in sets() {
        for (name, kind, data, mut opts, w, h) in charts(&Value::Null).into_iter().filter(|c| c.1 == def) {
            opts["$theme"] = zoned(&opts["$theme"], tag, &id, w, h);
            let (prims, u) = bvis::layout_units(kind, &bvis::Data::from_json(&data), &opts, w, h).unwrap();
            let got = told(
                prims.iter().map(spec::Prim::json).collect(),
                u.zones.as_ref().map(bicraft_render::zones::Zones::json),
                u.legend.as_ref().map(|l| l.json()),
            );
            let case = json!({"data": data, "opts": opts, "w": w, "h": h});
            out.push((format!("{tag}, {kind} {name}"), got, case));
        }
    }
    out
}

#[test]
fn both_drawers_place_the_charts_alike() {
    for def in bvis::KINDS {
        let body = format!(
            "var r = {{units: [], hits: []}}; r.prims = M.turn(M.layoutSaid(M.layout, M.dataFromJson(c.data), \
             c.opts, c.w, c.h, r), c.opts, c.data.locale || '', c.w, r); {TOLD}"
        );
        held(bicraft_engine::bvis::layout_script(def), &body, chart_cases(def));
    }
}

fn spec_cases() -> Vec<Case> {
    let mut out = Vec::new();
    for (tag, id) in sets() {
        for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
            let Ok(s) = spec::parse(&sp) else { continue };
            let theme = zoned(&Value::Null, tag, &id, w, h);
            let d = spec::SpecData::from_json(&data);
            let (prims, hits, legend, zones) = spec::layout_zones(&s, &d, w, h, &theme);
            let mut got = told(
                prims.iter().map(spec::Prim::json).collect(),
                zones.as_ref().map(bicraft_render::zones::Zones::json),
                legend.as_ref().map(|l| l.json()),
            );
            got["hits"] = hits.iter().map(|h| json!([h.row, h.prim])).collect();
            let case = json!({"spec": sp, "data": data, "w": w, "h": h, "theme": theme});
            out.push((format!("{tag}, spec {name}"), got, case));
        }
    }
    out
}

#[test]
fn both_drawers_place_the_spec_alike() {
    let body = "var r = {}, hits = []; r.prims = M.layout(M.parse(c.spec), M.dataFromJson(c.data), c.w, c.h, hits, \
                c.theme, r); return {prims: r.prims, zones: r.zones || null, legend: r.legend || null, \
                hits: hits.map(function (h) { return [h.row, h.prim >= 0 ? h.prim : null]; })};";
    held(bicraft_engine::spec_visual::layout_script(), body, spec_cases());
}

/// Both drawers put a title in its zone alike: at each side, freely, over, small, from right to left.
#[test]
fn both_drawers_place_a_title_alike() {
    let mut cases = Vec::new();
    let title = json!({"show": true, "subtitle": "In thousands, last year", "size": 26});
    for zone in [
        json!({}),
        json!({"side": "top", "align": "center", "size": 30}),
        json!({"side": "bottom", "size": 50, "unit": "pixels", "margin": 10}),
        json!({"side": "left", "align": "center"}),
        json!({"side": "right", "size": 40, "align": "end"}),
        json!({"side": "free", "x": 60, "y": 50, "width": 35, "height": 40}),
        json!({"side": "free", "x": 5, "y": 5, "width": 60, "height": 30, "over": true, "align": "end"}),
        json!({"side": "top", "size": 1}),
        json!({"side": "top", "size": 100}),
    ] {
        for (w, h) in [(640.0, 360.0), (360.0, 240.0), (150.0, 90.0)] {
            for (text, rtl) in [
                ("Sales by City", false),
                ("المبيعات حسب المدينة", true),
                ("Internationalisation", false),
            ] {
                let id =
                    json!({"title": title, "titleZone": zone, "ground": {"margin": 6, "color": "#FFFFFF"}});
                let theme = themed(&json!({"background": "#FFFFFF"}), &id);
                let k = look::Look::of(None, Some(&theme));
                let f = bicraft_render::identity::frame_of(&k, text, w, h, rtl);
                let drawn = f.map_or(Value::Null, |f| {
                    json!({
                        "prims": f.prims.iter().map(spec::Prim::json).collect::<Vec<_>>(),
                        "x": f.left[0], "y": f.left[1], "w": f.left[2], "h": f.left[3],
                        "title": f.title, "over": f.over, "lost": f.lost
                    })
                });
                let case = json!({"theme": theme, "title": text, "w": w, "h": h, "rtl": rtl});
                cases.push((format!("{zone} {w}x{h} {text}"), drawn, case));
            }
        }
    }
    let body = "return M.frameOf(M.lookOf({}, c.theme), c.title, c.w, c.h, c.rtl);";
    held(bicraft_engine::visual_runtime::helpers_script(), body, cases);
}

/// Each visual of ours is among the cases, one added later too.
#[test]
fn every_visual_of_ours_is_placed() {
    let mut kinds: Vec<&str> = all_packs().iter().map(|c| c.1).collect();
    kinds.sort_unstable();
    kinds.dedup();
    let mut ours = chart_pack::KINDS.to_vec();
    ours.extend(["card", "slicer", "matrix"]);
    ours.sort_unstable();
    ours.dedup();
    assert_eq!(kinds, ours);
}

/// A ring's names, their figures after them, are in the zone of the legend and nowhere else; the ring fills
/// the room left, which does not write them again beside it.
#[test]
fn the_legend_of_a_ring_goes_to_its_zone_with_its_figures() {
    let mut seen = 0;
    for side in ["left", "right", "bottom", "top"] {
        for (name, kind, mut input, w, h) in crate::ring_tests::cases() {
            if input["options"]["labelPlace"] != "legend" || w < 300.0 || name.ends_with("_rtl") {
                continue;
            }
            // (each small multiple has its own figures: the legend names them all)
            if name.starts_with("ring_years") {
                continue;
            }
            let id = json!({"legendZone": {"side": side, "size": 45}});
            input["theme"] = themed(&input["theme"], &id);
            let out = chart_pack::layout(kind, &input, w, h);
            let z = out.zones.clone().unwrap_or_else(|| panic!("{name}: no zones"));
            let Some(l) = z.legend else {
                panic!("{name} {side}: {:?}", z.lost)
            };
            let mut figures = 0;
            for p in out.prims.iter().map(spec::Prim::json) {
                let said = p["text"].as_str().unwrap_or("").to_string();
                let (Some(x), Some(y)) = (p["x"].as_f64(), p["y"].as_f64()) else {
                    continue;
                };
                let within =
                    x >= l[0] - 0.1 && x <= l[0] + l[2] + 0.1 && y >= l[1] - 0.1 && y <= l[1] + l[3] + 0.1;
                if said.contains("  ") {
                    assert!(within, "{name} {side}: {said} at {x}, {y}, the legend in {l:?}");
                    figures += 1;
                }
            }
            assert!(figures > 1, "{name} {side}: {figures} names with their figures");
            seen += 1;
        }
    }
    assert!(seen > 3, "{seen}");
}

/// The scale of a calendar's colours, and that of a density of points, go to the zone of the legend
/// and are nowhere else.
#[test]
fn a_scale_of_colours_goes_to_the_zone_of_the_legend() {
    let days: Value = (1..=28)
        .map(|d| json!([format!("2026-02-{d:02}"), d * 3]))
        .collect();
    let points: Value = (0..600)
        .map(|i| json!([format!("p{i}"), null, (i * 37 % 100), (i * 53 % 89), null]))
        .collect();
    for (kind, rows, options, first) in [
        ("calendar", &days, json!({}), "3"),
        ("calendar", &days, json!({"stripes": true}), "3"),
        ("calendar", &days, json!({"stylePreset": "minimal"}), "3"),
        ("scatter", &points, json!({"density": "on"}), "1"),
    ] {
        for side in ["left", "right", "top", "bottom"] {
            let input = json!({"rows": rows, "names": ["A", "B", "C", "D", "E"], "options": options, "lang": "en",
                "theme": themed(&json!({}), &json!({"legendZone": {"side": side, "size": 30}}))});
            let out = chart_pack::layout(kind, &input, 700.0, 420.0);
            let z = out.zones.clone().unwrap();
            let l = z.legend.unwrap_or_else(|| panic!("{kind} {side}: {:?}", z.lost));
            let prims: Vec<Value> = out.prims.iter().map(spec::Prim::json).collect();
            let within = |p: &&Value| {
                let (x, y) = (p["x"].as_f64().unwrap_or(-1.0), p["y"].as_f64().unwrap_or(-1.0));
                x >= l[0] && x <= l[0] + l[2] && y >= l[1] && y <= l[1] + l[3]
            };
            let steps = prims.iter().filter(within).filter(|p| p["t"] == "rect").count();
            assert!(steps >= 5, "{kind} {options} {side}: {steps} steps in {l:?}");
            let low = |p: &&Value| p["text"] == first;
            assert_eq!(
                prims.iter().filter(within).filter(low).count(),
                1,
                "{kind} {options} {side}"
            );
            // (the axis of the points has figures of its own)
            if kind == "calendar" {
                assert_eq!(
                    prims.iter().filter(low).count(),
                    1,
                    "{kind} {options} {side}: twice"
                );
            } else {
                let title = |p: &&Value| p["text"] == "Points";
                assert_eq!(prims.iter().filter(title).count(), 1, "{side}");
                assert_eq!(prims.iter().filter(within).filter(title).count(), 1, "{side}");
            }
        }
    }
}

/// The packaged visual with a zone and a ground: its drawing is placed as its ground is, and after it, so that
/// the ground is behind; a ground placed over a drawing that is not was all one saw.
#[test]
fn the_ground_is_behind_a_drawing_with_zones() {
    if !crate::chart_pack_tests::has_node() {
        eprintln!("note: node is not on the PATH; the packages are not run (development check)");
        return;
    }
    let (dumbbell, ring) = (
        bicraft_engine::bvis::def("dumbbell").unwrap(),
        bicraft_engine::chart_pack::find("ring").unwrap(),
    );
    let packages = [
        (
            dumbbell.guid,
            bicraft_engine::bvis::package_bytes("dumbbell").unwrap(),
            r#"[col("K", "category", ["a", "b"])], [col("A", "start", [1, 2]), col("B", "end", [3, 4])]"#,
        ),
        (
            ring.guid,
            bicraft_engine::chart_pack::package_bytes(ring).unwrap(),
            r#"[col("K", "category", ["a", "b"])], [col("A", "value", [1, 2])]"#,
        ),
    ];
    for (guid, bytes, data) in packages {
        let pkg = crate::chart_pack_tests::package_json(guid, &bytes);
        let script = format!(
            r##"{}
El.prototype.insertBefore = function (c, at) {{ c.parentNode = this; var i = this.children.indexOf(at); this.children.splice(i < 0 ? this.children.length : i, 0, c); return c; }};
{}
var el = new El("div"), v = {guid}.default.create({{ element: el, host: makeHost("en-US") }});
el.children.forEach(function (c) {{ c.placed = {{}}; c.style = {{ setProperty: function (k, x) {{ c.placed[k] = x; }}, removeProperty: function (k) {{ delete c.placed[k]; }} }}; }});
var root = el.children[0];
var objects = {{ idGround: {{ color: {{ solid: {{ color: "#FFF6D8" }} }} }}, idChartZone: {{ margin: 6 }} }};
v.update({{ dataViews: [dataView({data}, objects)], viewport: {{ width: 400, height: 260 }} }});
var ground = el.children[0];
require("fs").writeFileSync(process.argv[2], JSON.stringify([el.children.length, ground.attrs.style.indexOf("absolute") >= 0, el.children[1] === root, root.placed.position || "", root.all("svg").length]));
"##,
            crate::chart_pack_tests::DOM,
            pkg["content"]["js"].as_str().unwrap()
        );
        let dir = crate::tempdir::TempDir::new("ground-behind");
        let (js, out) = (dir.join("ground.js"), dir.join("out.json"));
        std::fs::write(&js, script).unwrap();
        let o = std::process::Command::new("node")
            .arg(&js)
            .arg(&out)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let got: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(got, json!([2, true, true, "relative", 1]), "{guid}");
    }
}

fn four(v: &Value) -> Option<[f64; 4]> {
    let l: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    l.try_into().ok()
}

fn all() -> Vec<Case> {
    let (pack, tables) = pack_cases();
    let mut out = pack;
    out.extend(tables);
    for def in bvis::KINDS {
        out.extend(chart_cases(def));
    }
    out.extend(spec_cases());
    out
}

/// A chart stands where it is asked, or its zones say that it does not; its legend stands apart from it,
/// unless it was asked over it.
#[test]
fn a_chart_is_where_it_is_asked_or_says_so() {
    let (mut kept, mut lost) = (0, 0);
    for (name, got, case) in all() {
        let z = &got["zones"];
        let Some(chart) = four(&z["chart"]) else { continue };
        let (w, h) = (case["w"].as_f64().unwrap(), case["h"].as_f64().unwrap());
        let gone = |part: &str| z["lost"].as_array().unwrap().iter().any(|l| l == part);
        if name.starts_with("chart,") {
            if gone("chart") {
                lost += 1;
            } else {
                kept += 1;
                let want = [0.2 * w, 0.25 * h, 0.6 * w, 0.45 * h];
                // (read from right to left it counts from the right: here it is centred)
                for (a, b) in chart.iter().zip(want) {
                    assert!((a - b).abs() <= 1.1, "{name}: {chart:?}, asked {want:?}");
                }
            }
        }
        if let Some(l) = four(&z["legend"])
            && !name.starts_with("legend over")
        {
            // (a ring without a plot of its own is placed by its whole box, whose margin is blank: its legend may
            // stand in that, but no part is under it)
            let blank = if name.contains(", ring ") && four(&z["around"]) == Some(chart) {
                7.0
            } else {
                0.1
            };
            let apart = l[0] + l[2] <= chart[0] + blank
                || chart[0] + chart[2] <= l[0] + blank
                || l[1] + l[3] <= chart[1] + blank
                || chart[1] + chart[3] <= l[1] + blank;
            let parts = got["prims"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["t"] == "poly");
            for q in parts
                .flat_map(|p| p["points"].as_array().unwrap())
                .filter(|_| blank > 1.0)
            {
                let (x, y) = (q[0].as_f64().unwrap(), q[1].as_f64().unwrap());
                let over = x > l[0] && x < l[0] + l[2] && y > l[1] && y < l[1] + l[3];
                assert!(!over, "{name}: a part at {x}, {y} under the legend {l:?}");
            }
            assert!(apart, "{name}: the legend {l:?} is over the chart {chart:?}");
        }
    }
    assert!(kept > 100, "{kept} kept, {lost} lost");
}

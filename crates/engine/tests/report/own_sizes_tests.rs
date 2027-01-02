//! BIcraft's own visuals from 120 x 80 pixels to a whole page (docs/dev/render.md "In a small place"): the
//! TypeScript of the packages, run with Node when Node is on the PATH, gives way as the
//! renderer does, over the data and in the modes of `testsupport/own_sizes.rs`. What the drawings
//! must hold is checked by `bicraft-render`'s own tests.

use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

use crate::chart_pack_tests::{has_node, same};
use crate::own_sizes::{BVIS, Data, KINDS, SCROLLED, SIZES, TINY, input, modes, scroll_to, with_mode};
use crate::tempdir::TempDir;

/// What the renderer draws.
pub(crate) fn drawn(kind: &str, v: &Value, w: f64, h: f64) -> Value {
    if BVIS.contains(&kind) {
        let data = bvis::Data::from_json(&v["data"]);
        let (prims, u) = bvis::layout_units(kind, &data, &v["opts"], w, h).unwrap();
        let prims: Vec<Value> = prims.iter().map(spec::Prim::json).collect();
        let rows = u.units.iter().map(|x| x.rows.clone()).collect::<Vec<_>>();
        let hits: Vec<Value> = u.hits.iter().map(|(k, p)| json!([k, p])).collect();
        return json!({"prims": prims, "rows": rows, "hits": hits, "scroll": u.scroll.map(|s| s.json())});
    }
    if kind == "spec" {
        let (s, d) = (
            spec::parse(&v["spec"]).unwrap(),
            spec::SpecData::from_json(&v["data"]),
        );
        let prims = spec::layout_themed(&s, &d, w, h, &v["theme"]);
        return prims.iter().map(spec::Prim::json).collect();
    }
    let o = chart_pack::layout(kind, v, w, h);
    let scroll = o.scroll.first().filter(|_| kind == "gauge").map(|s| s.json());
    json!({"prims": o.json()["prims"], "hits": o.hits, "scroll": scroll})
}

#[test]
fn the_typescript_gives_way_as_the_renderer_does() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the TypeScript is not compared (development check)");
        return;
    }
    // each input once, its sizes beside it
    let mut inputs: Vec<(String, &str, Value)> = Vec::new();
    for kind in KINDS {
        for d in Data::all().into_iter().filter(|d| d.items > 1) {
            for (name, night, rtl) in [("light", false, false), ("dark, right to left", true, true)] {
                inputs.push((
                    format!("{kind} ({name}), {}", d.label()),
                    kind,
                    input(kind, d, night, rtl),
                ));
            }
            // scrolled by half, in each of its modes
            for (name, mode) in modes(kind)
                .into_iter()
                .chain([("plain", json!({}))])
                .filter(|_| d.items == 30 && SCROLLED.contains(&kind))
            {
                let mut v = input(kind, d, false, name == "plain");
                with_mode(kind, &mut v, &mode);
                scroll_to(kind, &mut v, 15);
                inputs.push((format!("{kind} ({name}, scrolled), {}", d.label()), kind, v));
            }
            for (name, mode) in modes(kind).into_iter().filter(|_| d.items < 300) {
                let mut v = input(kind, d, false, false);
                with_mode(kind, &mut v, &mode);
                inputs.push((format!("{kind} ({name}), {}", d.label()), kind, v));
            }
        }
    }
    for count in [12, 80] {
        let facets: Vec<String> = (0..count).map(|i| format!("Panel {i}")).collect();
        let values: Vec<usize> = (0..count).collect();
        let v = json!({"spec": {"version": 1, "marks": [{"type": "bar", "y": "value", "color": {"field": "category"}}]},
                       "data": {"categories": vec!["c"; count], "values": [values], "facets": facets},
                       "theme": {}});
        inputs.push((format!("spec, {count} small multiples"), "spec", v));
    }
    let sizes: Vec<[f64; 2]> = SIZES.into_iter().chain(TINY).collect();
    let ts = ts_drawn(&inputs, &sizes);
    assert_eq!(ts.len(), inputs.len());
    let mut errors = Vec::new();
    for ((name, kind, v), got) in inputs.iter().zip(&ts) {
        for ([w, h], got) in sizes.iter().zip(got) {
            if let Err(e) = same(got, &drawn(kind, v, *w, *h), &format!("{name} {w}x{h}")) {
                errors.push(e.chars().take(400).collect::<String>());
            }
        }
    }
    let shown: Vec<&String> = errors.iter().step_by(errors.len() / 30 + 1).collect();
    assert!(errors.is_empty(), "{} errors: {shown:#?}", errors.len());
}

/// The layouts of every package in one script, which draws each input it is given at each size.
fn script() -> String {
    let mut js = format!(
        "var fs = require('fs'), B = {{}};\nvar pack = {}\nvar table = {}\nvar spec = {}\n",
        bicraft_engine::chart_pack::layout_script().unwrap(),
        bicraft_engine::table_pack::layout_script().unwrap(),
        bicraft_engine::spec_visual::layout_script().unwrap(),
    );
    for k in BVIS {
        let lib = bicraft_engine::bvis::layout_script(k).unwrap();
        js.push_str(&format!("B[{k:?}] = {lib}\n"));
    }
    js.push_str(
        "function draw(kind, i, w, h) {\n\
           var b = B[kind], o;\n\
           if (b) { o = {units: [], hits: []}; var p = b.turn(b.layoutSaid(b.layout, b.dataFromJson(i.data), i.opts, w, h, o), i.opts, '', w, o); return {prims: p, rows: o.units.map(function (u) { return u.rows; }), hits: o.hits.map(function (x) { return [x.unit, x.prim]; }), scroll: o.scroll || null}; }\n\
           if (kind === 'spec') { return spec.layout(spec.parse(i.spec), spec.dataFromJson(i.data), w, h, undefined, i.theme); }\n\
           o = (['card', 'slicer', 'matrix'].indexOf(kind) < 0 ? pack : table).layout(kind, i, w, h);\n\
           return {prims: o.prims, hits: o.hits, scroll: kind === 'gauge' && o.scroll || null};\n\
         }\n\
         var given = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n\
         fs.writeFileSync(process.argv[3], JSON.stringify(given.inputs.map(function (c) {\n\
           return given.sizes.map(function (s) {\n\
             try { return draw(c[0], c[1], s[0], s[1]); } catch (e) { return String(e && e.stack || e); }\n\
           });\n\
         })));\n",
    );
    js
}

/// What the TypeScript draws of each input (its name, its kind, itself) at each of `sizes`.
pub(crate) fn ts_drawn(inputs: &[(String, &str, Value)], sizes: &[[f64; 2]]) -> Vec<Vec<Value>> {
    // (the packages' layouts are the same for every call)
    static SCRIPT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let js = SCRIPT.get_or_init(script);
    let given: Vec<Value> = inputs.iter().map(|(_, kind, v)| json!([kind, v])).collect();
    let dir = TempDir::new("own-sizes");
    let (script, data, out) = (dir.join("run.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&script, js).unwrap();
    std::fs::write(&data, json!({"inputs": given, "sizes": sizes}).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&script, &data, &out])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap()
}

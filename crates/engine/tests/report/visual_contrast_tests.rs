//! High contrast of BIcraft's visuals (G312, docs/formats/visual-look.md "High contrast"): the
//! layouts of both drawers leave the same marks on what stands for a series or a value, and the
//! TypeScript draws two of them apart with the host's two colours only. The renderer's own
//! drawing is tested beside it (`crates/render/src/inks_tests.rs`).

use std::collections::BTreeSet;

use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

use crate::visual_languages_tests::{compare, node};

fn inks(prims: &[spec::Prim]) -> Value {
    json!(prims.iter().map(|p| p.ink().json()).collect::<Vec<_>>())
}

#[test]
fn both_drawers_mark_series_and_values_alike() {
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    for (name, kind, input, w, h) in crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
    {
        rust.push((
            name.to_string(),
            inks(&chart_pack::layout(kind, &input, w, h).prims),
        ));
        cases.push(json!({"kind": kind, "input": input, "w": w, "h": h}));
    }
    for kind in ["hatch", "veil", "empty", "dash", "shape", "size"] {
        let mark = format!("\"kind\":\"{kind}\"");
        assert!(rust.iter().any(|(_, v)| v.to_string().contains(&mark)), "{kind}");
    }
    let lib = bicraft_engine::chart_pack::layout_script().unwrap();
    let body = "return M.layout(c.kind, c.input, c.w, c.h).prims.map(M.inkOf);";
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

#[test]
fn both_drawers_mark_the_pairs_of_a_dumbbell_alike() {
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    for (name, kind, data, opts, w, h) in crate::bvis_tests::cases() {
        if kind != "dumbbell" {
            continue;
        }
        let (prims, _) = bvis::layout_units(kind, &bvis::Data::from_json(&data), &opts, w, h).unwrap();
        rust.push((name.to_string(), inks(&prims)));
        cases.push(json!({"data": data, "opts": opts, "w": w, "h": h}));
    }
    assert!(rust.iter().any(|(_, v)| v.to_string().contains("hollow")));
    let lib = bicraft_engine::bvis::layout_script("dumbbell").unwrap();
    let body = "return M.layoutSaid(M.layout, M.dataFromJson(c.data), c.opts, c.w, c.h, {units: [], hits: []}).map(M.inkOf);";
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

#[test]
fn both_drawers_mark_the_series_of_a_spec_alike() {
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
        let Ok(parsed) = spec::parse(&sp) else { continue };
        let prims = spec::layout(&parsed, &spec::SpecData::from_json(&data), w, h);
        rust.push((name.to_string(), inks(&prims)));
        cases.push(json!({"spec": sp, "data": data, "w": w, "h": h}));
    }
    let lib = bicraft_engine::spec_visual::layout_script().unwrap();
    let body = "return M.layout(M.parse(c.spec), M.dataFromJson(c.data), c.w, c.h).map(M.inkOf);";
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

/// Eight series, six lines, eight groups and five values are each drawn in their own way, in the
/// palette's foreground and background alone; a point that only takes the pointer stays unseen.
#[test]
fn the_typescript_draws_each_series_apart_with_two_colours() {
    let rect = json!({"t": "rect", "x": 4, "y": 4, "w": 40, "h": 40, "fill": "#4A5BE8", "opacity": 1,
                      "grad": "#99AAFF", "shadow": 3, "stroke": "#112233", "sw": 1});
    let dot = json!({"t": "circle", "cx": 20, "cy": 20, "r": 5, "fill": "#4A5BE8", "opacity": 0.7});
    // a marker drawn by its border alone
    let ring = json!({"t": "circle", "cx": 20, "cy": 20, "r": 5, "fill": "#4A5BE8", "opacity": 0, "stroke": "#3440A2", "sw": 2});
    let wire = json!({"t": "path", "points": [[0, 0], [9, 9]], "stroke": "#4A5BE8", "width": 2});
    let mut cases = Vec::new();
    for (kind, p, ns) in [
        ("hatch", &rect, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]),
        ("veil", &rect, vec![1.0, 2.0, 3.0, 4.0]),
        ("dash", &wire, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]),
        ("shape", &dot, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]),
        ("shape", &ring, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]),
        ("size", &rect, vec![0.0, 0.25, 0.5, 0.75, 1.0]),
        ("hollow", &dot, vec![0.0]),
    ] {
        cases.push(json!({"kind": kind, "p": p, "ns": ns}));
    }
    let body = "return c.ns.map(function (n) { return M.contrastPrim(M.inked(Object.assign({}, c.p), c.kind, n), \
                {foreground: '#FFFFFF', background: '#000000', selected: '#1AEBFF'}); });";
    let lib = bicraft_engine::visual_runtime::helpers_script().unwrap();
    let Some(got) = node(&lib, body, &cases) else {
        return;
    };
    for (c, g) in cases.iter().zip(got.as_array().unwrap()) {
        let drawn: BTreeSet<String> = g.as_array().unwrap().iter().map(Value::to_string).collect();
        assert_eq!(
            drawn.len(),
            c["ns"].as_array().unwrap().len(),
            "{}: {drawn:?}",
            c["kind"]
        );
        for d in &drawn {
            for part in d.split('#').skip(1) {
                assert!(part.starts_with("FFFFFF") || part.starts_with("000000"), "{d}");
            }
        }
    }
    let unseen = "return M.contrastPrim({t: 'circle', cx: 1, cy: 1, r: 4, fill: '#4A5BE8', opacity: 0}, \
                  {foreground: '#FFFFFF', background: '#000000', selected: '#1AEBFF'}).opacity;";
    assert_eq!(node(&lib, unseen, &[Value::Null]), Some(json!([0])));
}

//! Nothing BIcraft's own visuals leave out goes unsaid (docs/dev/render.md, "Limits of BIcraft's own visuals", G462,
//! G110): each layout
//! past its limits says on its last line what is not drawn, its totals and shares are of all the
//! data, and the visuals' TypeScript (run with Node when Node is on the PATH) draws the same. Then
//! through the engine: the rows a visual is given, and the note of `report.render`.

use std::collections::BTreeMap;

use bicraft_engine::Session;
use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

use crate::chart_pack_tests::{has_node, same};
use crate::tempdir::TempDir;

/// The visuals by the pack that lays them out.
#[derive(Clone, Copy, PartialEq)]
enum Pack {
    Chart,
    Table,
    Bvis,
    Spec,
}

struct Case {
    name: &'static str,
    pack: Pack,
    kind: &'static str,
    /// The layout's input; `{data, opts}` for a chart visual, `{data, spec}` for the Spec visual.
    input: Value,
    w: f64,
    h: f64,
    /// The line under the drawing.
    says: &'static str,
}

fn waterfall(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| json!([format!("c{i}"), null, null, null, 1]))
        .collect()
}

/// `cats` categories of `series` series, each value 1.
fn grid(cats: usize, series: usize) -> Vec<Value> {
    (0..cats)
        .flat_map(|c| (0..series).map(move |s| json!([format!("c{c}"), format!("s{s}"), 1])))
        .collect()
}

fn day(z: usize) -> String {
    let d = day_parts(z);
    format!("{:04}-{:02}-{:02}", d.0, d.1, d.2)
}

/// Year, month and day of day `z` of 28-day months from 2018 on (every date exists).
fn day_parts(z: usize) -> (usize, usize, usize) {
    (2018 + z / 336, 1 + z / 28 % 12, 1 + z % 28)
}

fn column(role: &str, values: Vec<Value>) -> Value {
    json!({"role": role, "name": role, "values": values})
}

fn categories(n: usize, roles: &[&str]) -> Value {
    let mut l = vec![column(
        "category",
        (0..n).map(|i| json!(format!("c{i}"))).collect(),
    )];
    for (k, r) in roles.iter().enumerate() {
        l.push(column(r, (0..n).map(|i| json!(i % 7 + k)).collect()));
    }
    json!({"columns": l})
}

fn cases() -> Vec<Case> {
    let mut l = Vec::new();
    let mut add = |name, pack, kind, input: Value, (w, h): (f64, f64), says| {
        l.push(Case {
            name,
            pack,
            kind,
            input,
            w,
            h,
            says,
        });
    };
    use Pack::{Bvis, Chart, Spec, Table};
    let size = (600.0, 300.0);
    add(
        "waterfall_steps",
        Chart,
        "waterfall",
        json!({"rows": waterfall(300)}),
        size,
        "Steps grouped as Other: 102",
    );
    add(
        "waterfall_horizontal_fr",
        Chart,
        "waterfall",
        json!({"rows": waterfall(300), "lang": "fr", "options": {"orientation": "horizontal"}}),
        size,
        "Étapes regroupées dans Autres : 207",
    );
    add(
        "waterfall_narrow",
        Chart,
        "waterfall",
        json!({"rows": waterfall(300)}),
        (110.0, 200.0),
        "+282",
    );
    let mut large = waterfall(4);
    large.push(json!(["huge", null, null, null, 2e15]));
    add(
        "waterfall_large",
        Chart,
        "waterfall",
        json!({"rows": large}),
        size,
        "Values too large to draw: 1",
    );
    // the data view (or the engine) holds the first rows only, counted or not
    add(
        "waterfall_unread",
        Chart,
        "waterfall",
        json!({"rows": waterfall(5), "unread": {"all": 45000}}),
        size,
        "First rows only: 5 / 45,000",
    );
    add(
        "waterfall_unread_uncounted",
        Chart,
        "waterfall",
        json!({"rows": waterfall(5), "unread": {"all": null}}),
        size,
        "First rows only: 5",
    );
    add(
        "mekko_series",
        Chart,
        "mekko",
        json!({"rows": grid(2, 25)}),
        size,
        "Series grouped as Other: 6",
    );
    add(
        "mekko_categories_left_legend",
        Chart,
        "mekko",
        json!({"rows": grid(60, 25), "options": {"legendPosition": "Left"}}),
        size,
        "Categories grouped as Other: 11 · Series grouped as Other: 6",
    );
    let mut fall = grid(2, 3);
    fall.push(json!(["c0", "s1", -4]));
    add(
        "mekko_negative",
        Chart,
        "mekko",
        json!({"rows": fall}),
        size,
        "Negative values not drawn: 1",
    );
    let lines: Vec<Value> = (0..20)
        .flat_map(|s| (0..6).map(move |i| json!([day(i), format!("s{s}"), s + 1, null])))
        .collect();
    add(
        "linearea_percent",
        Chart,
        "linearea",
        json!({"rows": lines, "options": {"area": true, "stacked": true, "percent": true}}),
        size,
        "Series grouped as Other: 9",
    );
    add(
        "linearea_lines",
        Chart,
        "linearea",
        json!({"rows": lines}),
        size,
        "Series not drawn: 8",
    );
    let long: Vec<Value> = (0..2100).map(|i| json!([i, null, i % 9, null])).collect();
    add(
        "linearea_points",
        Chart,
        "linearea",
        json!({"rows": long}),
        size,
        "Points not drawn: 100",
    );
    // seven years: the four latest drawn
    let days: Vec<Value> = (0..7 * 336).map(|z| json!([day(z), z % 13])).collect();
    add(
        "calendar_years",
        Chart,
        "calendar",
        json!({"rows": days}),
        (700.0, 500.0),
        "Years not drawn: 3",
    );
    add(
        "calendar_minimal",
        Chart,
        "calendar",
        json!({"rows": days, "options": {"stylePreset": "minimal"}}),
        (700.0, 500.0),
        "Years not drawn: 3",
    );
    let groups: Vec<Value> = (0..90)
        .map(|i| json!([format!("p{i}"), format!("g{}", i % 15), i % 11, i % 7, null]))
        .collect();
    add(
        "scatter_groups",
        Chart,
        "scatter",
        json!({"rows": groups}),
        size,
        "Series grouped as Other: 4",
    );
    let links: Vec<Value> = (0..130)
        .map(|i| json!([format!("a{}", i % 5), format!("b{i}"), 2]))
        .collect();
    add(
        "sankey_nodes",
        Chart,
        "sankey",
        json!({"rows": links}),
        (600.0, 700.0),
        "Nodes not drawn: 35 · Links not drawn: 35",
    );
    let staff: Vec<Value> = (0..1003)
        .map(|i| {
            json!([
                format!("n{i}"),
                if i == 0 { Value::Null } else { json!("n0") },
                null,
                1
            ])
        })
        .collect();
    add(
        "org_nodes",
        Chart,
        "org",
        json!({"rows": staff}),
        size,
        "Nodes not drawn: 3",
    );
    let gauges: Vec<Value> = (0..40)
        .map(|i| json!([null, i, 50, 0, 100, null, null, null, null, format!("m{i}")]))
        .collect();
    add(
        "gauge_multiples",
        Chart,
        "gauge",
        json!({"rows": gauges}),
        (900.0, 700.0),
        "Small multiples not drawn: 4",
    );
    let cards: Vec<Value> = (0..5).map(|i| json!([format!("k{i}"), i])).collect();
    add(
        "card_unread",
        Table,
        "card",
        json!({"rows": cards, "names": ["Sales"], "categoryName": "Region", "unread": {"all": 31000}}),
        size,
        "First rows only: 5 / 31,000",
    );
    add(
        "matrix_columns",
        Table,
        "matrix",
        json!({"body": [{"depth": 0, "label": "a", "cells": [1]}], "names": ["Sales"],
               "cols": [{"path": ["x"], "ids": [0], "v": 0}], "colsLeft": 1200}),
        size,
        "Columns not drawn: 1,200",
    );
    let chart = |data: Value, opts: Value| json!({"data": data, "opts": opts});
    add(
        "bullet_rows",
        Bvis,
        "bullet",
        chart(categories(130, &["value"]), json!({})),
        (400.0, 1400.0),
        "Categories not drawn: 30",
    );
    // 60 bullets in 100 px were not drawn at all; those drawn have the room for their name
    add(
        "bullet_room",
        Bvis,
        "bullet",
        chart(categories(60, &["value"]), json!({})),
        (400.0, 100.0),
        "Categories not drawn: 56",
    );
    add(
        "bullet_room_vertical",
        Bvis,
        "bullet",
        chart(categories(90, &["value"]), json!({"style": {"vertical": true}})),
        (200.0, 200.0),
        "Categories not drawn: 80",
    );
    add(
        "dumbbell_rows_rtl",
        Bvis,
        "dumbbell",
        chart(
            categories(210, &["start", "end"]),
            json!({"style": {"direction": "rtl"}}),
        ),
        (400.0, 2300.0),
        "Categories not drawn: 10",
    );
    add(
        "dumbbell_slope",
        Bvis,
        "dumbbell",
        chart(
            categories(210, &["start", "end"]),
            json!({"style": {"slope": true}}),
        ),
        size,
        "Categories not drawn: 10",
    );
    let boxes = |n: usize, per: usize| {
        let cat = (0..n * per).map(|i| json!(format!("c{}", i % n))).collect();
        let v = (0..n * per).map(|i| json!((i * 31) % 97)).collect();
        json!({"columns": [column("category", cat), column("value", v)]})
    };
    add(
        "box_categories",
        Bvis,
        "box_plot",
        chart(boxes(104, 3), json!({})),
        (1600.0, 300.0),
        "Categories not drawn: 4",
    );
    // 2,000 zeros and 600 values far away
    let far = (0..2600)
        .map(|i| json!(if i < 2000 { 0 } else { 100 + i }))
        .collect();
    add(
        "box_outliers",
        Bvis,
        "box_plot",
        chart(json!({"columns": [column("value", far)]}), json!({})),
        size,
        "Outliers not drawn: 100",
    );
    let values = (0..4000).map(|i| json!((i * 37) % 997)).collect();
    add(
        "box_values_sampled",
        Bvis,
        "box_plot",
        chart(
            json!({"columns": [column("value", values)]}),
            json!({"box": {"shape": "values"}}),
        ),
        size,
        "Values without a point, a sample is drawn: 1,000",
    );
    let values = (0..1000).map(|i| json!(i)).collect();
    add(
        "histogram_bins",
        Bvis,
        "histogram",
        chart(
            json!({"columns": [column("values", values)]}),
            json!({"bins": {"size": 1}}),
        ),
        size,
        "Bins widened: at most 200",
    );
    add(
        "histogram_unread",
        Bvis,
        "histogram",
        chart(
            json!({"columns": [column("values", vec![json!(1), json!(2)])], "locale": "de-DE", "unread": {"all": 1234567}}),
            json!({"style": {"preset": "bold"}}),
        ),
        size,
        "Nur die ersten Zeilen: 2 / 1.234.567",
    );
    let bars = json!({"marks": [{"type": "bar", "x": "category", "y": "value"}]});
    let names: Vec<Value> = (0..1200).map(|i| json!(format!("c{i}"))).collect();
    let ones: Vec<Value> = (0..1200).map(|_| json!(1)).collect();
    add(
        "spec_rows",
        Spec,
        "spec",
        json!({"spec": bars, "data": {"categories": names, "values": [ones]}}),
        size,
        "First rows only: 1,000 / 1,200",
    );
    l
}

/// Each case's drawing, by its name.
fn rust() -> BTreeMap<&'static str, Value> {
    cases()
        .iter()
        .map(|c| {
            let v = match c.pack {
                Pack::Chart | Pack::Table => {
                    let o = chart_pack::layout(c.kind, &c.input, c.w, c.h);
                    json!({"prims": o.json()["prims"], "hits": o.hits})
                }
                Pack::Bvis => {
                    let d = bvis::Data::from_json(&c.input["data"]);
                    json!({"prims": bvis::layout_json(c.kind, &d, &c.input["opts"], c.w, c.h)})
                }
                Pack::Spec => {
                    let s = spec::parse(&c.input["spec"]).unwrap();
                    let d = spec::SpecData::from_json(&c.input["data"]);
                    json!({"prims": spec::layout_json(&s, &d, c.w, c.h)})
                }
            };
            (c.name, v)
        })
        .collect()
}

fn text(p: &Value) -> &str {
    p["text"].as_str().unwrap_or("")
}

/// The last text of a drawing is the line that says what is left out, inside the visual and under
/// everything else drawn.
#[test]
fn every_limit_reached_is_said_under_the_drawing() {
    let drawn = rust();
    let mut errors = Vec::new();
    for c in cases() {
        let prims = drawn[c.name]["prims"].as_array().unwrap();
        let line = prims.last().unwrap();
        if text(line) != c.says {
            errors.push(format!("{}: `{}` instead of `{}`", c.name, text(line), c.says));
            continue;
        }
        let y = line["y"].as_f64().unwrap();
        assert!(y < c.h && prims.len() > 1, "{}: {line}", c.name);
        for p in prims.iter().rev().skip(1).filter(|p| p["t"] == "text") {
            assert!(p["y"].as_f64().unwrap() < y - 6.0, "{}: {p} over {line}", c.name);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// A total and a share are of all the data, past the limit too: what has no mark of its own is in
/// one called Other.
#[test]
fn totals_and_shares_are_of_all_the_data() {
    let drawn = rust();
    let hits = |name: &str| drawn[name]["hits"].as_array().unwrap().clone();
    let of = |l: &[Value], kind: &str| -> f64 {
        let h = l.iter().find(|h| h["kind"] == kind).unwrap();
        h["value"].as_f64().unwrap()
    };
    let steps = hits("waterfall_steps");
    assert_eq!(of(&steps, "total"), 300.0);
    let sum: f64 = steps
        .iter()
        .filter(|h| h["kind"] == "step")
        .map(|h| h["value"].as_f64().unwrap())
        .sum();
    assert_eq!(sum, 300.0, "the steps drawn make the total");
    // 25 series of 1: 4 % each, the last 6 together 24 %
    let shares: Vec<f64> = hits("mekko_series")
        .iter()
        .filter(|h| h["category"] == 0)
        .map(|h| h["share"].as_f64().unwrap())
        .collect();
    assert!((shares[0] - 0.04).abs() < 1e-9, "{shares:?}");
    assert!((shares.last().unwrap() - 0.24).abs() < 1e-9, "{shares:?}");
    assert!((shares.iter().sum::<f64>() - 1.0).abs() < 1e-9);
    // the values s + 1 of 20 series make 210 a day, those of the last 9 (12 to 20) 144
    let other: Vec<Value> = hits("linearea_percent")
        .into_iter()
        .filter(|h| h["other"] == true)
        .collect();
    assert_eq!(other.len(), 6);
    assert_eq!(other[0]["value"], 144.0);
    // a source's outgoing total counts the links without room: 26 links of 2 from each
    let a0 = hits("sankey_nodes")
        .into_iter()
        .find(|h| h["name"] == "a0")
        .unwrap();
    assert_eq!(a0["outflow"], 52.0);
    // no total of a part of the rows
    assert!(hits("waterfall_unread").iter().all(|h| h["kind"] != "total"));
}

/// Through the engine: one of BIcraft's visuals is given every row it reads, not the first 1,000 a
/// snapshot gives a table, so its counts and total are the data's; `report.render` answers what it
/// leaves out.
#[test]
fn an_own_visual_is_given_all_its_rows_and_the_answer_says_what_is_left_out() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    };
    run(&mut s, "model.new", json!({"name": "Long"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "let Source = Table.FromColumns({{1..6000}}, type table [V = Int64.Type]) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[V])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut add = |ty: &str, y: i64, fields: Value| {
        let p = json!({"page": page, "visual_type": ty, "x": 10, "y": y, "width": 600, "height": 200, "fields": fields});
        run(&mut s, "visual.add", p)["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let wf = add(
        "bicraftWaterfallPlus",
        10,
        json!([{"role": "category", "field": "T[V]"}, {"role": "values", "field": "[Total]"}]),
    );
    let hist = add(
        "bicraftHistogram",
        220,
        json!([{"role": "values", "field": "T[V]"}]),
    );
    let table = add("tableEx", 430, json!([{"role": "Values", "field": "T[V]"}]));
    let snap = s.snapshot();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let rows = |name: &str| {
        let v = visuals.iter().find(|v| v["name"] == name).unwrap();
        v["data"]["rows"].as_array().unwrap().len()
    };
    assert_eq!(
        (rows(&wf), rows(&hist), rows(&table)),
        (6000, 6000, 1000),
        "a table reads the rest in windows"
    );
    let r = run(&mut s, "report.render", json!({"text_dump": true}));
    let answers = r["pages"][0]["visuals"].as_array().unwrap();
    let note = |name: &str| {
        let v = answers.iter().find(|v| v["name"] == name).unwrap();
        v["note"].as_str().unwrap_or("").to_string()
    };
    assert_eq!(note(&wf), "Steps grouped as Other: 5,802");
    assert_eq!(note(&hist), "");
    let texts = r["pages"][0]["texts"].to_string();
    assert!(texts.contains("Steps grouped as Other: 5,802"), "{texts}");
}

/// The TypeScript of the packaged visuals draws every case as the renderer does.
#[test]
fn the_typescript_says_the_same() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the TypeScript is not compared (development check)");
        return;
    }
    let mut js = String::from("var fs = require('fs'), P = {}, B = {}, out = {};\n");
    js.push_str(&format!(
        "P.chart = {}\nP.table = {}\nvar S = {}\n",
        bicraft_engine::chart_pack::layout_script().unwrap(),
        bicraft_engine::table_pack::layout_script().unwrap(),
        bicraft_engine::spec_visual::layout_script().unwrap(),
    ));
    for k in bvis::KINDS {
        js.push_str(&format!(
            "B[{k:?}] = {}\n",
            bicraft_engine::bvis::layout_script(k).unwrap()
        ));
    }
    js.push_str(
        "JSON.parse(fs.readFileSync(process.argv[2], 'utf8')).forEach(function (c) {\n\
           var i = c.input, o;\n\
           if (c.pack === 'spec') { out[c.name] = {prims: S.layout(S.parse(i.spec), S.dataFromJson(i.data), c.w, c.h)}; return; }\n\
           if (c.pack === 'bvis') { var M = B[c.kind];\n\
             out[c.name] = {prims: M.turn(M.layoutSaid(M.layout, M.dataFromJson(i.data), i.opts, c.w, c.h, {units: [], hits: []}), i.opts, i.data.locale || '', c.w)}; return; }\n\
           o = P[c.pack].layout(c.kind, i, c.w, c.h);\n\
           out[c.name] = {prims: o.prims, hits: o.hits};\n\
         });\nfs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
    );
    let given: Vec<Value> = cases()
        .iter()
        .map(|c| {
            let pack = match c.pack {
                Pack::Chart => "chart",
                Pack::Table => "table",
                Pack::Bvis => "bvis",
                Pack::Spec => "spec",
            };
            json!({"name": c.name, "pack": pack, "kind": c.kind, "input": c.input, "w": c.w, "h": c.h})
        })
        .collect();
    let dir = TempDir::new("cuts-ts");
    let (script, input, out) = (dir.join("run.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&script, js).unwrap();
    std::fs::write(&input, Value::Array(given).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&script, &input, &out])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let ts: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let errors: Vec<String> = rust()
        .iter()
        .filter_map(|(name, v)| same(&ts[*name], v, name).err())
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

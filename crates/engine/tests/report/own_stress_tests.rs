//! BIcraft's own visuals on data they were not drawn for (G534): one row, none, thousands, long
//! and short names, values all negative, zero, equal, blank or one of them huge, dates with
//! gaps, names written from right to left, booleans. Each drawing stays inside its visual, says
//! something, and is the same in the renderer and in the packaged TypeScript.

use bicraft_engine::Session;
use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

use crate::chart_pack_tests::{has_node, same};
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// One row of plain data: a name and its value.
type Row = (Value, Value);

fn named(n: usize, name: impl Fn(usize) -> String, value: impl Fn(usize) -> Value) -> Vec<Row> {
    (0..n).map(|i| (json!(name(i)), value(i))).collect()
}

fn scenarios() -> Vec<(&'static str, Vec<Row>)> {
    let plain = |i: usize| format!("Item {i}");
    let vary = |i: usize| json!(40 + (i * 37) % 61);
    let long = "Regional distribution and after-sales service center of the north-western area";
    let right = ["الرياض", "جدة", "تل אביב", "القاهرة الكبرى", "דרום"];
    vec![
        ("none", vec![]),
        ("one", named(1, plain, vary)),
        ("many", named(5000, plain, vary)),
        ("long", named(8, |i| format!("{long} {i}"), vary)),
        (
            "short",
            named(8, |i| char::from(b'a' + i as u8).to_string(), vary),
        ),
        ("negative", named(8, plain, |i| json!(-40.5 - i as f64))),
        ("zero", named(8, plain, |_| json!(0))),
        ("equal", named(8, plain, |_| json!(40))),
        ("blank", named(8, plain, |_| Value::Null)),
        (
            "huge",
            named(8, plain, |i| json!(if i == 3 { 9_876_543_210.0 } else { 3.0 })),
        ),
        ("right_to_left", named(5, |i| right[i].to_string(), vary)),
        ("unnamed", (0..4).map(|i| (Value::Null, vary(i))).collect()),
        (
            "booleans",
            (0..2).map(|i| (json!(i == 0), json!(i == 1))).collect(),
        ),
    ]
}

fn column(role: &str, values: impl Iterator<Item = Value>) -> Value {
    json!({"role": role, "name": role, "values": values.collect::<Vec<_>>()})
}

/// The input of `kind` for those rows: a second name, series or measure where it has one.
fn input(kind: &str, rows: &[Row]) -> Value {
    let names = || rows.iter().map(|r| r.0.clone());
    let values = || rows.iter().map(|r| r.1.clone());
    let group = |i: usize| json!(["North", "South", "West"][i % 3]);
    let day = |i: usize| {
        // months apart, with gaps
        json!(format!(
            "{:04}-{:02}-{:02}",
            2024 + i / 36 % 9,
            1 + i / 3 % 12,
            1 + i * 7 % 28
        ))
    };
    let of = |f: &dyn Fn(usize, &Row) -> Value| -> Value {
        rows.iter().enumerate().map(|(i, r)| f(i, r)).collect()
    };
    match kind {
        "org" => {
            let mut people: Vec<Value> = rows
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    json!([
                        i.to_string(),
                        if i == 0 {
                            Value::Null
                        } else {
                            json!(((i - 1) / 3).to_string())
                        },
                        r.0,
                        r.1
                    ])
                })
                .collect();
            // of too many, the managers after those they manage: both drawers keep the same ones
            if people.len() > 1_000 {
                people.reverse();
            }
            json!({"rows": people})
        }
        "venn" => json!({"rows": of(&|i, r| json!([r.0, group(i)]))}),
        "mekko" | "sankey" => json!({"rows": of(&|i, r| json!([r.0, group(i), r.1]))}),
        "calendar" => json!({"rows": of(&|i, r| json!([day(i), r.1]))}),
        "scatter" => json!({"rows": of(&|i, r| json!([r.0, r.0, i, r.1, null]))}),
        "linearea" => json!({"rows": of(&|i, r| json!([r.0, group(i), r.1, null]))}),
        "waterfall" => {
            json!({"rows": of(&|_, r| json!([r.0, null, null, null, r.1])), "names": ["Sales"], "options": {"labels": true}})
        }
        "gauge" => json!({"rows": of(&|_, r| json!([null, r.1, r.1, null, null, null, null, null, r.0]))}),
        "card" => {
            json!({"rows": of(&|_, r| json!([r.0, r.1])), "categoryName": "Name", "names": ["Sales"], "formats": ["", "#,0"]})
        }
        "slicer" => json!({"rows": of(&|_, r| json!([r.0]))}),
        "matrix" => {
            json!({"body": of(&|_, r| json!({"depth": 0, "label": r.0.as_str().unwrap_or(""), "state": "", "total": false, "cells": [r.1]})),
                   "cols": [{"path": ["Total"], "ids": [0], "v": 0}], "names": ["Sales"], "formats": ["#,0"], "rowName": "Name"})
        }
        "histogram" => json!({"columns": [column("values", values())]}),
        "bullet" => {
            json!({"columns": [column("category", names()), column("value", values()), column("target", values())]})
        }
        "dumbbell" => {
            json!({"columns": [column("category", names()), column("start", values()), column("end", values().rev())]})
        }
        "box_plot" => {
            json!({"columns": [column("category", names()), column("sample", (0..rows.len()).map(|i| json!(i))), column("value", values())]})
        }
        _ => json!({"categories": names().collect::<Vec<_>>(), "values": [values().collect::<Vec<_>>()]}),
    }
}

fn bars() -> Value {
    json!({"version": 1, "marks": [{"type": "bar", "y": "value", "label": "value"}]})
}

/// Every case: its name, its visual, the input, the size and what the renderer draws.
fn cases() -> Vec<(String, &'static str, Value, [f64; 2], Value)> {
    let mut out = Vec::new();
    for (name, rows) in scenarios() {
        for kind in chart_pack::KINDS
            .iter()
            .chain(bvis::KINDS)
            .copied()
            .chain(["spec"])
        {
            for [w, h] in [[440.0, 230.0], [180.0, 110.0]] {
                let mut data = input(kind, &rows);
                if name == "many" {
                    data["unread"] = json!({"all": 80_000});
                }
                let drawn = if kind == "spec" {
                    let prims = spec::layout(
                        &spec::parse(&bars()).unwrap(),
                        &spec::SpecData::from_json(&data),
                        w,
                        h,
                    );
                    prims.iter().map(|p| p.json()).collect()
                } else if bvis::KINDS.contains(&kind) {
                    bvis::layout_json(
                        kind,
                        &bvis::Data::from_json(&data),
                        &json!({"labels": {"show": true}}),
                        w,
                        h,
                    )
                } else {
                    chart_pack::layout(kind, &data, w, h).json()["prims"].clone()
                };
                out.push((format!("{kind} {name} {w}"), kind, data, [w, h], drawn));
            }
        }
    }
    // more series and groups than there are places
    for kind in ["mekko", "linearea", "scatter"] {
        let rows: Vec<Value> = (0..120)
            .map(|i| {
                let name = format!("Series {}", i / 3);
                if kind == "scatter" {
                    json!([format!("p{i}"), name, i, i % 7, null])
                } else {
                    json!([format!("c{}", i % 3), name, 1 + i % 5, null])
                }
            })
            .collect();
        let data = json!({"rows": rows, "options": {"stacked": true, "percent": true}});
        let drawn = chart_pack::layout(kind, &data, 640.0, 300.0).json()["prims"].clone();
        out.push((format!("{kind} series"), kind, data, [640.0, 300.0], drawn));
    }
    out
}

/// Every drawing holds a text, no text or shape leaves the visual, and every number is finite.
#[test]
fn hostile_data_is_drawn_inside_the_visual_or_said() {
    let mut errors = Vec::new();
    for (name, kind, _, [w, h], drawn) in cases() {
        let prims = drawn.as_array().unwrap();
        if kind != "slicer" && !prims.iter().any(|p| p["t"] == "text") {
            errors.push(format!("{name}: no word"));
        }
        for p in prims {
            let n = |k: &str| {
                p[k].as_f64()
                    .unwrap_or_else(|| panic!("{name}: `{k}` of {p} is not a number"))
            };
            let [l, t, r, b] = match p["t"].as_str().unwrap() {
                "text" => {
                    // (turned texts are measured along their own line)
                    if p["rot"].as_f64().is_some_and(|a| a != 0.0) {
                        continue;
                    }
                    let (x, y, size) = (n("x"), n("y"), n("size"));
                    let wide = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.55;
                    let l = match p["anchor"].as_str().unwrap() {
                        "start" => x,
                        "end" => x - wide,
                        _ => x - wide / 2.0,
                    };
                    [l, y - size / 2.0, l + wide, y + size / 2.0]
                }
                "rect" => [n("x"), n("y"), n("x") + n("w"), n("y") + n("h")],
                "line" => [
                    n("x1").min(n("x2")),
                    n("y1").min(n("y2")),
                    n("x1").max(n("x2")),
                    n("y1").max(n("y2")),
                ],
                _ => continue,
            };
            if l < -0.6 || t < -0.6 || r > w + 0.6 || b > h + 0.6 {
                errors.push(format!("{name}: {p} outside {w}x{h}"));
            }
        }
    }
    let shown: Vec<&String> = errors.iter().take(40).collect();
    assert!(errors.is_empty(), "{} errors: {shown:#?}", errors.len());
}

#[test]
fn the_typescript_twins_draw_hostile_data_as_the_renderer_does() {
    if !has_node() {
        eprintln!(
            "note: node is not on the PATH; the TypeScript layouts are not compared (development check)"
        );
        return;
    }
    let mut script = format!(
        "var pack = {}\nvar table = {}\nvar spec = {}\nvar B = {{}};\n",
        bicraft_engine::chart_pack::layout_script().unwrap(),
        bicraft_engine::table_pack::layout_script().unwrap(),
        bicraft_engine::spec_visual::layout_script().unwrap()
    );
    for kind in bvis::KINDS {
        let lib = bicraft_engine::bvis::layout_script(kind).unwrap();
        script.push_str(&format!("B[{kind:?}] = {lib}\n"));
    }
    script.push_str(
        "var fs = require('fs');\n\
         function draw(c) {\n\
           var b = B[c.kind];\n\
           if (b) { var o = {labels: {show: true}}; return b.turn(b.layoutSaid(b.layout, b.dataFromJson(c.data), o, c.w, c.h, {units: [], hits: []}), o, '', c.w); }\n\
           if (c.kind === 'spec') { return spec.layout(spec.parse(c.spec), spec.dataFromJson(c.data), c.w, c.h); }\n\
           return (['card', 'slicer', 'matrix'].indexOf(c.kind) < 0 ? pack : table).layout(c.kind, c.data, c.w, c.h).prims;\n\
         }\n\
         var out = JSON.parse(fs.readFileSync(process.argv[2], 'utf8')).map(function (c) {\n\
           try { return draw(c); } catch (e) { return String(e && e.stack || e); }\n\
         });\n\
         fs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
    );
    let cases = cases();
    let given: Vec<Value> = cases
        .iter()
        .map(|(_, kind, data, [w, h], _)| json!({"kind": kind, "data": data, "w": w, "h": h, "spec": bars()}))
        .collect();
    let dir = TempDir::new("own-stress");
    let (run, data, out) = (dir.join("run.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&run, script).unwrap();
    std::fs::write(&data, Value::Array(given).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&run, &data, &out])
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let got: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(got.len(), cases.len());
    let errors: Vec<String> = cases
        .iter()
        .zip(&got)
        .filter_map(|(c, ts)| same(ts, &c.4, &c.0).err())
        .map(|e| e.chars().take(500).collect())
        .collect();
    assert!(
        errors.is_empty(),
        "{} errors:\n{}",
        errors.len(),
        errors.join("\n")
    );
}

/// BIcraft's own visuals are given as many rows as in Power BI, so their totals and counts are
/// those of all the data; the other visuals keep the snapshot's own limit.
#[test]
fn own_visuals_are_given_all_the_rows_power_bi_gives_them() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Many"}));
    let m = "let Source = Table.FromRows(List.Transform({1..5000}, each {\"Step \" & Text.From(_), 2}), type table [Step = text, Amount = Int64.Type]) in Source";
    run(&mut s, "table.import", json!({"name": "F", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "F", "name": "Sales", "expression": "SUM(F[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut rows_of = |kind: &str, role: &str, value: &str| {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": kind, "x": 10, "y": 10, "width": 600, "height": 240,
                   "fields": [{"role": role, "field": "F[Step]"}, {"role": value, "field": "[Sales]"}]}),
        );
        let snap = s.snapshot();
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let v = visuals.iter().find(|v| v["name"] == r["visual"]).unwrap();
        v["data"]["rows"].as_array().unwrap().len()
    };
    assert_eq!(rows_of("bicraftWaterfallPlus", "category", "values"), 5000);
    assert!(rows_of("clusteredBarChart", "Category", "Y") < 5000);
}

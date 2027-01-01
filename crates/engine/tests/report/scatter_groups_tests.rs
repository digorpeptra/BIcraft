//! What BIcraft Scatter+ says of groups of points (G115, docs/formats/chart-pack.md "Scatter+"): a trend line for
//! each, cells of the heat map coloured by the average of a measure, and the names of the points selected alone.

use std::collections::HashMap;

use bicraft_engine::Session;
use bicraft_render::{FontBook, RenderOptions, chart_pack};
use serde_json::{Value, json};

use crate::chart_pack_tests::{same, ts_layouts};

type Case = (&'static str, &'static str, Value, f64, f64);

const NAMES: [&str; 6] = ["Product", "Segment", "Price", "Margin", "Units", "Age"];

/// Points of three groups, each with a slope of its own; an age on most of them.
fn rows(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let (g, x) = (i % 3, 5.0 + (i * 37 % 101) as f64);
            let y = [x, 120.0 - 0.8 * x, 60.0][g] + (i * 53 % 23) as f64;
            let group = ["Bikes", "Parts", "Care"][g];
            let age = if i % 11 == 0 {
                Value::Null
            } else {
                json!(x * 0.4 + g as f64)
            };
            json!([format!("p{i}"), group, x, y, null, age])
        })
        .collect()
}

fn input(options: Value, n: usize) -> Value {
    json!({"rows": rows(n), "names": NAMES, "formats": ["", "", "", "", "", "#,0.0 \"y\""], "options": options})
}

pub(crate) fn cases() -> Vec<Case> {
    let lines = |more: Value| {
        let mut o = json!({"trendLine": true, "trendGroups": true});
        o.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        o
    };
    let mut few = input(json!({"density": "on"}), 90);
    for r in few["rows"].as_array_mut().unwrap().iter_mut().step_by(2) {
        r[5] = Value::Null;
    }
    let mut chosen = input(json!({"labelMode": "selected"}), 40);
    chosen["selected"] = json!([3, 7, 12]);
    let mut dark = input(json!({"density": "on", "densityColor": "#AA3377"}), 90);
    dark["theme"] = json!({"background": "#1D2230"});
    vec![
        (
            "groups_lines",
            "scatter",
            input(lines(json!({})), 60),
            520.0,
            340.0,
        ),
        (
            "groups_lines_scales",
            "scatter",
            input(lines(json!({"xLog": true, "yReversed": true})), 60),
            520.0,
            340.0,
        ),
        (
            "groups_lines_cut",
            "scatter",
            input(
                lines(json!({"yStart": 30, "yEnd": 80, "stylePreset": "bold"})),
                60,
            ),
            360.0,
            240.0,
        ),
        (
            "groups_cells",
            "scatter",
            input(json!({"density": "on"}), 90),
            520.0,
            340.0,
        ),
        ("groups_cells_few", "scatter", few, 360.0, 240.0),
        ("groups_cells_dark", "scatter", dark, 520.0, 340.0),
        ("groups_selected", "scatter", chosen, 520.0, 340.0),
    ]
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Each group's line is the least-squares line of its own points, in its colour, from its first point to its last,
/// on even axes and on logarithmic ones; a group of one point has none, and both drawers agree.
#[test]
fn each_group_has_the_line_of_its_own_points() {
    let mut all = Vec::new();
    for (case, (log, n)) in [(false, 60), (true, 60), (false, 7), (true, 4)]
        .into_iter()
        .enumerate()
    {
        let o = json!({"trendLine": true, "trendGroups": true, "xLog": log, "yLog": log});
        let input = input(o, n);
        let out = chart_pack::layout("scatter", &input, 700.0, 460.0).json();
        let prims = out["prims"].as_array().unwrap();
        let mut groups: HashMap<String, Vec<(f64, f64)>> = HashMap::new();
        for h in out["hits"].as_array().unwrap() {
            let p = &prims[h["prim"].as_u64().unwrap() as usize];
            let at = (p["cx"].as_f64().unwrap(), p["cy"].as_f64().unwrap());
            groups
                .entry(p["fill"].as_str().unwrap().into())
                .or_default()
                .push(at);
        }
        assert_eq!(groups.len(), 3, "case {case}");
        for (color, points) in &groups {
            let lines: Vec<&Value> = prims
                .iter()
                .filter(|p| p["t"] == "line" && p["stroke"] == json!(color))
                .collect();
            if points.len() < 2 {
                assert!(lines.is_empty(), "case {case}");
                continue;
            }
            assert_eq!(lines.len(), 1, "case {case} {color}");
            let count = points.len() as f64;
            let (mx, my) = points
                .iter()
                .fold((0.0, 0.0), |a, p| (a.0 + p.0 / count, a.1 + p.1 / count));
            let (xx, xy) = points.iter().fold((0.0, 0.0), |a, p| {
                (a.0 + (p.0 - mx).powi(2), a.1 + (p.0 - mx) * (p.1 - my))
            });
            let ends = [("x1", "y1"), ("x2", "y2")]
                .map(|(x, y)| (lines[0][x].as_f64().unwrap(), lines[0][y].as_f64().unwrap()));
            for (x, y) in ends {
                assert!((my + xy / xx * (x - mx) - y).abs() < 0.2, "case {case} {color}");
            }
            let first = points.iter().map(|p| p.0).fold(f64::MAX, f64::min);
            let last = points.iter().map(|p| p.0).fold(f64::MIN, f64::max);
            assert!(ends[0].0.min(ends[1].0) >= first - 0.1 && ends[0].0.max(ends[1].0) <= last + 0.1);
        }
        all.push((format!("lines {case}"), "scatter", input, 700.0, 460.0, out));
    }
    let given = all
        .iter()
        .map(|(n, k, i, w, h, _)| (n.clone(), *k, i.clone(), *w, *h))
        .collect();
    let Some(ts) = ts_layouts(given) else {
        eprintln!("note: node is not on the PATH; the two drawers are not compared");
        return;
    };
    for (name, .., out) in &all {
        if let Err(e) = same(&ts[name], out, name) {
            panic!("{e}");
        }
    }
}

/// Past the points drawn one by one, the engine gives each cell the average of the measure over its rows; the cells
/// are darker where it is greater, and the tooltip says it.
#[test]
fn the_cells_take_the_colour_of_a_measures_average() {
    let n = 10_400;
    let m = format!(
        "#table(type table [K = text, X = Int64.Type, Y = Int64.Type, A = Int64.Type], List.Transform(List.Numbers(0, {n}), \
         each {{\"P\" & Text.From(_), Number.Mod(_ * 7919, 10007), Number.Mod(_ * 104729, 997), Number.Mod(_ * 7919, 10007) + Number.Mod(_, 7)}}))"
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Points"}));
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Age", "expression": "SUM(T[A])"}),
    );
    run(&mut s, "report.new", json!({}));
    run(
        &mut s,
        "visual.add",
        json!({"page": "Page 1", "visual_type": "bicraftScatterPlus", "x": 0, "y": 0, "width": 640, "height": 360,
               "fields": [{"role": "details", "field": "T[K]"}, {"role": "x", "field": "T[X]"}, {"role": "y", "field": "T[Y]"},
                          {"role": "cellColors", "field": "[Age]"}]}),
    );
    let snap = s.snapshot();
    let told = &snap["report"]["pages"][0]["visuals"][0]["data"]["scatter"];
    let (cells, colors) = (
        told["cells"].as_array().unwrap(),
        told["colors"].as_array().unwrap(),
    );
    assert_eq!(cells.len(), colors.len());
    // (A is X and at most 6 more: a cell's average lies between its own ends)
    for (c, v) in cells.iter().zip(colors) {
        let [a, b, v] = [&c[3], &c[4], v].map(|x| x.as_f64().unwrap());
        assert!(v >= a && v <= b + 6.0, "{c} {v}");
    }
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        text_dump: true,
        ..RenderOptions::default()
    };
    let img = bicraft_render::render_page(
        &snap,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let said: Vec<&String> = img
        .hits
        .iter()
        .filter_map(|h| h.tip.iter().find(|t| t.0 == "Average of Age").map(|t| &t.1))
        .collect();
    assert!(said.len() > 50, "{}", said.len());
    assert!(
        img.texts.iter().any(|t| t.text == "Average of Age"),
        "the scale's title"
    );
}

/// With the labels of the selected points, a click names the point it selects and no other, in BIcraft as in Power BI.
#[test]
fn a_selected_point_is_named() {
    let mut s = crate::own_visual_interactions_tests::session();
    let p = s.report.as_ref().unwrap().pages[0].name.clone();
    let fields = json!([{"role": "details", "field": "T[K]"}, {"role": "x", "field": "[Total]"}, {"role": "y", "field": "[Total]"}]);
    let guid = bicraft_engine::chart_pack::find("scatter").unwrap().guid;
    let v = crate::own_visual_interactions_tests::add(&mut s, guid, fields, 0, 0);
    let mode = json!([{"object": "labels", "property": "mode", "value": "selected"}]);
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": v, "objects": mode}),
    );
    let named = |s: &Session| -> Vec<String> {
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            ..RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let img =
            bicraft_render::render_page(&s.snapshot(), 0, &none, &FontBook::bundled_only(), &o).unwrap();
        let texts = img.texts.into_iter().map(|t| t.text);
        texts
            .filter(|t| ["a", "b", "c", "d", "e"].contains(&t.as_str()))
            .collect()
    };
    assert!(named(&s).is_empty());
    for k in ["b", "d"] {
        let point = json!([{"c": 0, "v": k}]);
        run(
            &mut s,
            "view.interact",
            json!({"action": "select", "page": p, "visual": v, "point": point}),
        );
        assert_eq!(named(&s), [k]);
    }
}

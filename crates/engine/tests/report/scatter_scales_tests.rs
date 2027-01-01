//! Logarithmic and reversed axes of BIcraft Scatter+ (G1301, docs/formats/chart-pack.md "Logarithmic and reversed axes"): the golden
//! cases of both drawers, what holds on random points, and the heat map the engine cuts over them.

use bicraft_engine::Session;
use bicraft_render::chart_pack;
use serde_json::{Value, json};

use crate::chart_pack_tests::{same, ts_layouts};

type Case = (&'static str, &'static str, Value, f64, f64);

const NAMES: [&str; 5] = ["Product", "Segment", "Price", "Margin", "Units"];

/// Points over four powers of ten of X and two of Y.
fn rows(n: usize) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let x = 10f64.powf((i * 37 % 101) as f64 / 25.0);
            let y = 3.0 * x.powf(0.6) * (1.0 + (i * 53 % 17) as f64 / 12.0);
            let group = ["Bikes", "Parts"][i % 2];
            json!([format!("p{i}"), group, x, y, i % 9])
        })
        .collect()
}

fn input(options: Value) -> Value {
    json!({"rows": rows(60), "names": NAMES, "options": options})
}

pub(crate) fn cases() -> Vec<Case> {
    let mut some = input(json!({"xLog": true, "yLog": true}));
    some["rows"][3][2] = json!(0);
    some["rows"][4][3] = json!(-5);
    vec![
        (
            "scale_log_trend_boxes",
            "scatter",
            input(json!({"xLog": true, "yLog": true, "trendLine": true, "marginals": "box"})),
            520.0,
            340.0,
        ),
        (
            "scale_reversed_quadrants",
            "scatter",
            input(
                json!({"yLog": true, "xReversed": true, "trendLine": true, "quadrants": true,
                         "labelTopRight": "Top right", "labelBottomLeft": "Bottom left"}),
            ),
            520.0,
            340.0,
        ),
        (
            "scale_both_reversed_zones",
            "scatter",
            input(
                json!({"xReversed": true, "yReversed": true, "zones": true, "xAt1": "value", "xValue1": 2000,
                         "yAt1": "value", "yValue1": 400, "zoneName1": "Low", "zoneName4": "High"}),
            ),
            520.0,
            340.0,
        ),
        (
            "scale_log_density_histograms",
            "scatter",
            input(json!({"xLog": true, "density": "on", "marginals": "histogram"})),
            520.0,
            340.0,
        ),
        ("scale_log_zero_left_out", "scatter", some, 420.0, 280.0),
        (
            "scale_log_ends_near",
            "scatter",
            input(json!({"xLog": true, "xStart": 210, "xEnd": 470, "yLog": true, "yStart": -3})),
            420.0,
            280.0,
        ),
    ]
}

/// Whole numbers from 0 to `n` - 1, always the same.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn pick(&mut self, l: &[&'static str]) -> &'static str {
        l[self.next(l.len() as u64) as usize]
    }
}

/// The places of the points of a drawing, by their rows.
fn places(out: &Value) -> Vec<(usize, f64, f64)> {
    let hits = out["hits"].as_array().unwrap().iter();
    hits.filter_map(|h| {
        let p = &out["prims"][h["prim"].as_u64().unwrap() as usize];
        let row = usize::try_from(h["row"].as_i64().unwrap()).ok()?;
        Some((row, p["cx"].as_f64()?, p["cy"].as_f64()?))
    })
    .collect()
}

/// On random points and settings both drawers agree; along an axis the points stand in the order of their values,
/// or in the other when it is reversed; on a logarithmic one, equal ratios are equal lengths, and a value of zero
/// or less is counted and not drawn.
#[test]
fn the_points_stand_where_their_axes_say_in_both_drawers() {
    let mut dice = Dice(5);
    let mut all = Vec::new();
    for case in 0..80 {
        let (from, span) = (dice.next(7) as f64 - 3.0, 1.0 + dice.next(6) as f64);
        let rows: Vec<Value> = (0..1 + dice.next(60))
            .map(|i| {
                let x = match dice.next(15) {
                    0 => -(dice.next(3) as f64),
                    _ => 10f64.powf(from + dice.next(1000) as f64 / 1000.0 * span),
                };
                let y = match dice.next(15) {
                    0 => 0.0,
                    _ => 10f64.powf(dice.next(1000) as f64 / 400.0),
                };
                json!([format!("p{i}"), dice.pick(&["a", "bb"]), x, y, dice.next(9)])
            })
            .collect();
        let mut o = json!({"xLog": dice.next(3) > 0, "yLog": dice.next(3) > 0, "xReversed": dice.next(3) == 0,
            "yReversed": dice.next(3) == 0, "zones": dice.next(2) == 0, "quadrants": dice.next(3) == 0,
            "trendLine": dice.next(2) == 0, "marginals": dice.pick(&["none", "histogram", "box"]),
            "density": dice.pick(&["off", "off", "off", "on"]), "labelTopRight": "TR", "labelBottomLeft": "BL"});
        for (axis, key) in [("x", "xAt1"), ("y", "yAt1")] {
            o[key] = json!(dice.pick(&["none", "value", "average", "median"]));
            o[format!("{axis}Value1")] = json!([0, -1, 1, 30][dice.next(4) as usize]);
        }
        let input = json!({"rows": rows, "names": NAMES, "options": o});
        let (w, h) = (700.0, 460.0);
        let out = chart_pack::layout("scatter", &input, w, h).json();
        if o["density"] == "off" {
            let at = places(&out);
            let value = |r: usize, k: usize| rows[r][k].as_f64().unwrap();
            let held = |r: usize| {
                (o["xLog"] != true || value(r, 2) > 0.0) && (o["yLog"] != true || value(r, 3) > 0.0)
            };
            let want = (0..rows.len()).filter(|r| held(*r)).count();
            assert_eq!(at.len(), want, "case {case}");
            let said = format!("Zero or less, not on a logarithmic axis: {}", rows.len() - want);
            assert_eq!(
                out["prims"].to_string().contains(&said),
                want < rows.len() && want > 0,
                "case {case}"
            );
            for (k, log, back) in [(2, "xLog", "xReversed"), (3, "yLog", "yReversed")] {
                let even = |r: usize| {
                    if o[log] == true {
                        value(r, k).log10()
                    } else {
                        value(r, k)
                    }
                };
                // (up the plot, the high values are at the top)
                let way = if (o[back] == true) == (k == 2) { -1.0 } else { 1.0 };
                let pixel = |p: &(usize, f64, f64)| if k == 2 { p.1 } else { p.2 };
                let mut l: Vec<(f64, f64)> = at.iter().map(|p| (even(p.0), way * pixel(p))).collect();
                l.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (Some(a), Some(b)) = (l.first(), l.last()) else {
                    continue;
                };
                for p in &l {
                    let t = if b.0 > a.0 { (p.0 - a.0) / (b.0 - a.0) } else { 0.0 };
                    assert!(
                        (p.1 - a.1 - t * (b.1 - a.1)).abs() < 0.02,
                        "case {case}: {p:?} of {a:?} {b:?}"
                    );
                }
                assert!(b.1 >= a.1, "case {case}: {log} {back}");
            }
        }
        all.push((case.to_string(), input, w, h, out));
    }
    let given = all
        .iter()
        .map(|(n, i, w, h, _)| (n.clone(), "scatter", i.clone(), *w, *h))
        .collect();
    let Some(ts) = ts_layouts(given) else {
        eprintln!("note: node is not on the PATH; the two drawers are not compared");
        return;
    };
    for (name, input, _, _, want) in &all {
        same(&ts[name], want, name).unwrap_or_else(|e| panic!("{e}: {}", input["options"]));
    }
}

/// The heat map that the engine cuts of many points is even on a logarithmic axis: a cell is as wide at 10 as at
/// 10,000, every point above zero is in one, and a click on one selects its points.
#[test]
fn the_heat_map_of_many_points_is_cut_on_the_logarithm() {
    let n = 10_400;
    let m = format!(
        "#table(type table [K = text, X = Int64.Type, Y = Int64.Type], List.Transform(List.Numbers(0, {n}), \
         each {{\"P\" & Text.From(_), Number.Mod(_ * 7919, 10007), Number.Mod(_ * 104729, 997)}}))"
    );
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Points"}));
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    run(&mut s, "report.new", json!({}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Page 1", "visual_type": "bicraftScatterPlus", "x": 0, "y": 0, "width": 640, "height": 360,
               "fields": [{"role": "details", "field": "T[K]"}, {"role": "x", "field": "T[X]"}, {"role": "y", "field": "T[Y]"}]}),
    )["visual"]
        .clone();
    let data = |s: &Session| s.snapshot()["report"]["pages"][0]["visuals"][0]["data"]["scatter"].clone();
    let even = data(&s)["cells"].as_array().unwrap().len();
    run(
        &mut s,
        "visual.format",
        json!({"page": "Page 1", "visual": v,
               "objects": [{"object": "categoryAxis", "property": "log", "value": true}]}),
    );
    let t = data(&s);
    let zeros = (0..n).filter(|i| i * 7919 % 10007 == 0).count();
    assert!(zeros > 0);
    assert_eq!(t["unplaced"], zeros);
    let cells = t["cells"].as_array().unwrap();
    let held: u64 = cells.iter().map(|c| c[2].as_u64().unwrap()).sum();
    assert_eq!(held + t["far"].as_u64().unwrap(), (n - zeros) as u64);
    // most points are between 1,000 and 10,000, a quarter of the axis: other cells than on an even axis
    assert!(cells.len() < even, "{} {even}", cells.len());
    for c in cells {
        let [a, b] = [3, 4].map(|k| c[k].as_f64().unwrap());
        assert!(a > 0.0 && (b / a).log10() < 0.3, "{c}");
    }
    let cell = cells.iter().max_by_key(|c| c[2].as_u64()).unwrap().clone();
    let part = json!({"cell": [cell[0], cell[1]], "seal": t["seal"]});
    run(
        &mut s,
        "view.interact",
        json!({"action": "select", "page": "Page 1", "visual": v, "point": [], "points": part}),
    );
    let chosen = s.snapshot()["report"]["pages"][0]["visuals"][0]["interaction"]["selected"].clone();
    let count = chosen["count"]
        .as_u64()
        .unwrap_or(chosen["points"].as_array().unwrap().len() as u64);
    assert_eq!(count, cell[2].as_u64().unwrap());
}

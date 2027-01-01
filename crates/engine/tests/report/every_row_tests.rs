//! A histogram, a box plot, a Marimekko chart and a stacked area of more rows than are drawn show the figures of every one of
//! them (G546): 45,000 rows, of which the last ones are unlike the first.

use bicraft_engine::Session;
use serde_json::{Value, json};

const N: u64 = 45_000;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// T(N, Who, Part, Kind, V): N from 0 to 44,999, 3,000 of `Who` with 15 of `Part` each, a kind out of three, and a value.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Every"}));
    let rows = format!(
        "SELECTCOLUMNS(GENERATESERIES(0, {}), \"N\", [Value], \"Who\", INT([Value] / 15), \"Part\", \"p\" & FORMAT(MOD([Value], 15), \"00\"), \
         \"Kind\", \"k\" & MOD([Value], 3), \"V\", 1 + MOD([Value], 7) + INT([Value] / 30000) * 100)",
        N - 1
    );
    let made = json!({"source_type": "calculated", "expression": rows});
    run(&mut s, "table.add", json!({"name": "T", "partition": made}));
    for (name, e) in [("Rows", "COUNTROWS(T)"), ("Sum", "SUM(T[V])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

fn v_of(n: u64) -> f64 {
    (1 + n % 7 + n / 30_000 * 100) as f64
}

fn add(s: &mut Session, kind: &str, fields: Value) -> String {
    let p = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 500, "height": 300, "fields": fields});
    run(s, "visual.add", p)["visual"].as_str().unwrap().to_string()
}

fn visual(s: &Session, v: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut all = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    all.find(|x| x["name"] == v).unwrap().clone()
}

/// The data of `v`, which leaves no row out.
fn data(s: &Session, v: &str) -> Value {
    let d = visual(s, v)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(d["truncated"], false, "{}", d["whole"]);
    assert_eq!(d["whole"]["rows"], N, "{}", d["whole"]);
    d
}

fn sum(l: &Value) -> f64 {
    l.as_array().unwrap().iter().filter_map(Value::as_f64).sum()
}

fn click(v: &str, point: Value, points: Value) -> Value {
    json!({"action": "select", "page": "Main", "visual": v, "point": point, "points": points})
}

#[test]
fn a_histogram_counts_every_row() {
    let mut s = session();
    let of = json!([{"role": "values", "field": "T[N]"}, {"role": "frequency", "field": "[Rows]"}]);
    let v = add(&mut s, "bicraftHistogram", of);
    let card = add(&mut s, "card", json!([{"role": "Values", "field": "[Rows]"}]));
    let kinds = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "T[Kind]"}, {"role": "Y", "field": "[Rows]"}]),
    );
    let w = data(&s, &v)["whole"].clone();
    assert_eq!(sum(&w["counts"]), N as f64);
    // the last bin, whose rows are all past the first 30,000: a click on it filters by each
    let (count, mark) = (w["counts"][9].as_f64().unwrap(), &w["marks"][9]);
    assert_eq!(mark[2].as_f64(), Some((N - 1) as f64));
    let part = json!({"values": [mark[1], mark[2]]});
    run(&mut s, "view.interact", click(&v, json!([]), part.clone()));
    assert_eq!(visual(&s, &v)["interaction"]["selected"]["parts"], json!([part]));
    assert_eq!(visual(&s, &card)["data"]["rows"][0][0].as_f64(), Some(count));
    run(&mut s, "view.interact", json!({"action": "reset"}));
    // a selection elsewhere lights every bin, each of which holds rows of it
    let one = json!([{"c": 0, "v": "k1"}]);
    run(&mut s, "view.interact", click(&kinds, one, Value::Null));
    let d = visual(&s, &v)["data"].clone();
    let lit = d["highlights"]
        .as_array()
        .unwrap_or_else(|| panic!("{}", d["highlights_reason"]));
    let lit: f64 = lit.iter().filter_map(|r| r[1].as_f64()).sum();
    assert_eq!(lit, N as f64 / 3.0);
}

#[test]
fn a_box_plot_has_the_quartiles_of_every_row() {
    let mut s = session();
    let of = json!([{"role": "category", "field": "T[Kind]"}, {"role": "sample", "field": "T[N]"}, {"role": "value", "field": "[Sum]"}]);
    let v = add(&mut s, "bicraftBoxPlot", of);
    let d = data(&s, &v);
    for (r, g) in d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip(d["whole"]["groups"].as_array().unwrap())
    {
        let kind: u64 = r[0].as_str().unwrap()[1..].parse().unwrap();
        let of = (0..N).filter(|n| n % 3 == kind).map(v_of);
        let mut of: Vec<f64> = of.collect();
        of.sort_by(f64::total_cmp);
        assert_eq!(g["n"], of.len());
        let mean = of.iter().sum::<f64>() / of.len() as f64;
        let s: Vec<f64> = g["stats"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap())
            .collect();
        assert_eq!((s[0], s[2], s[4]), (of[0], of[7_500], of[14_999]), "{r}");
        assert!((s[7] - mean).abs() < 1e-9 * mean, "{s:?} {mean}");
    }
}

#[test]
fn the_shares_of_a_marimekko_and_of_an_area_are_of_every_row() {
    let mut s = session();
    let total: f64 = (0..N).map(v_of).sum();
    let of = json!([{"role": "category", "field": "T[Who]"}, {"role": "series", "field": "T[Part]"}, {"role": "value", "field": "[Sum]"}]);
    let v = add(&mut s, "bicraftMarimekko", of);
    // what a mark stands for: the sum told, else its row's own value
    let values = |d: &Value| -> f64 {
        let rows = d["rows"].as_array().unwrap().iter();
        let sums = d["whole"]["sums"].as_array().unwrap();
        rows.zip(sums)
            .map(|(r, s)| s.get(0).unwrap_or(&r[2]).as_f64().unwrap())
            .sum()
    };
    let d = data(&s, &v);
    assert_eq!(values(&d), total);
    assert_eq!(d["whole"]["across"], 3_000 - 49);

    let of = json!([{"role": "axis", "field": "T[Who]"}, {"role": "series", "field": "T[Part]"}, {"role": "value", "field": "[Sum]"}]);
    let v = add(&mut s, "bicraftLineAreaPlus", of);
    let set = json!([{"object": "area", "property": "stacked", "value": true}]);
    let set = json!({"page": "Main", "visual": v, "objects": set});
    run(&mut s, "visual.format", set);
    let d = data(&s, &v);
    // the first 2,000 places, all fifteen parts of each
    let first: f64 = (0..30_000).map(v_of).sum();
    assert_eq!(values(&d), first);
    assert_eq!(
        (&d["whole"]["series"], &d["whole"]["left"]),
        (&json!(4), &json!(15_000))
    );
}

/// What leaves the program is every row, not those that stand for them.
#[test]
fn an_export_has_every_row() {
    let mut s = session();
    let of = json!([{"role": "values", "field": "T[N]"}, {"role": "frequency", "field": "[Rows]"}]);
    let v = add(&mut s, "bicraftHistogram", of);
    data(&s, &v);
    let dir = crate::tempdir::TempDir::new("every-row");
    let out = dir.path().join("out.xlsx");
    let p = json!({"page": "Main", "visual": v, "out": out.to_str().unwrap()});
    let r = run(&mut s, "visual.export_data", p);
    assert_eq!(r["rows"], N, "{r}");
}

/// The groups past those a pie is given are one part more, under its filter on a measure too: the others are those that it keeps
/// (G1404; here the evaluator's own limits hold, which the engine's unit tests lower).
#[test]
fn the_others_of_a_pie_are_under_its_filter() {
    let mut s = session();
    let of = json!([{"role": "Category", "field": "T[Who]"}, {"role": "Y", "field": "[Sum]"}]);
    let v = add(&mut s, "pieChart", of);
    let by = json!({"page": "Main", "visual": v, "field": "[Sum]", "op": ">", "value": 60});
    run(&mut s, "visual.filter", by);
    let who = |w: u64| (w * 15..w * 15 + 15).map(v_of).sum::<f64>();
    let all: f64 = (0..N / 15).map(who).filter(|v| *v > 60.0).sum();
    let d = visual(&s, &v)["data"].clone();
    let given: f64 = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r[1].as_f64())
        .sum();
    let rest = d["rest"]["data"][0][1].as_f64();
    assert!(d["truncated"] == true && given < all, "{given} {all}");
    assert_eq!(rest, Some(all - given), "{}", d["rest_reason"]);
}

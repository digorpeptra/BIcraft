//! What a scatter chart of many points gives to be drawn (G1403): ten thousand points as points and one more as
//! a heat map, whose cells hold every row; averages and trends of every row whatever is drawn; the rows a click
//! on a cell selects; the part another visual's selection lights.

use serde_json::{Value, json};

use bicraft_engine::Session;

const PACK: &str = "bicraftScatterPlus";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Point `i`'s place: a cloud, then the last of the `n` far from it.
fn at(i: usize, n: usize) -> (f64, f64) {
    let (a, b) = ((i * 7919 % 1009) as f64, (i * 104_729 % 997) as f64);
    match i + 1 == n {
        true => (9_000.0, 9_000.0),
        false => (a + b, a - b + 1_000.0),
    }
}

/// T(K, G, X, Y) of `n` rows, the measures Sx and Sy, and a page of one scatter chart of `ty`.
fn session(n: usize, ty: &str) -> (Session, String) {
    let m = format!(
        "#table(type table [K = text, G = text, X = Int64.Type, Y = Int64.Type], List.Transform(List.Numbers(0, {n}), \
         each let a = Number.Mod(_ * 7919, 1009), b = Number.Mod(_ * 104729, 997) in {{\"P\" & Text.From(_), \
         \"G\" & Text.From(Number.Mod(_, 4)), if _ = {n} - 1 then 9000 else a + b, if _ = {n} - 1 then 9000 else a - b + 1000}}))"
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Points"}));
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    for (name, e) in [("Sx", "SUM(T[X])"), ("Sy", "SUM(T[Y])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let v = scatter(&mut s, ty, false);
    (s, v)
}

fn scatter(s: &mut Session, ty: &str, legend: bool) -> String {
    let own = ty == PACK;
    let mut fields = vec![
        json!({"role": if own { "details" } else { "Category" }, "field": "T[K]"}),
        json!({"role": if own { "x" } else { "X" }, "field": "[Sx]"}),
        json!({"role": if own { "y" } else { "Y" }, "field": "[Sy]"}),
    ];
    if legend {
        fields.push(json!({"role": if own { "legend" } else { "Series" }, "field": "T[G]"}));
    }
    let made = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 640, "height": 360, "fields": fields}),
    );
    made["visual"].as_str().unwrap().to_string()
}

fn visual(s: &Session, v: &str) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let mut all = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
    all.find(|x| x["name"] == v).unwrap().clone()
}

fn told(s: &Session, v: &str) -> Value {
    visual(s, v)["data"]["scatter"].clone()
}

fn held(told: &Value) -> u64 {
    let cells = told["cells"].as_array().unwrap();
    cells.iter().map(|c| c[2].as_u64().unwrap()).sum()
}

fn drawing(s: &mut Session, v: &str, to: &str) {
    run(
        s,
        "visual.format",
        json!({"page": "Main", "visual": v, "drawing": to}),
    );
}

/// The number of points a theme sets for Power BI's chart is read as the chart's own is, which wins; BIcraft's Scatter+
/// shows them all whatever it says.
#[test]
fn a_theme_says_how_many_points_are_shown() {
    let shown = |s: &Session, v: &str| {
        let v = visual(s, v);
        (
            v["data"]["rows"].as_array().unwrap().len(),
            v["data"]["scatter"]["mode"].clone(),
            v["format"]["scatter"]["data_volume"].clone(),
        )
    };
    let theme = |s: &mut Session, n: Value| {
        let p =
            json!({"visual_type": "scatterChart", "object": "general", "property": "dataVolume", "value": n});
        run(s, "theme.set_visual_style", p);
    };
    let (mut s, v) = session(5_000, "scatterChart");
    let usual = shown(&s, &v);
    assert!(
        usual.0 < 4_000 && usual.1 == "sample" && usual.2.is_null(),
        "{usual:?}"
    );
    theme(&mut s, json!(8_000));
    assert_eq!(shown(&s, &v), (5_000, Value::Null, json!(8_000)));
    theme(&mut s, json!(1_000));
    let few = shown(&s, &v);
    assert!(few.0 < usual.0 && few.1 == "sample", "{few:?}");
    let one = json!({"object": "general", "property": "dataVolume", "value": 6_000});
    let p = json!({"page": "Main", "visual": v, "objects": [one]});
    run(&mut s, "visual.format", p);
    assert_eq!(
        shown(&s, &v),
        (5_000, Value::Null, json!(6_000)),
        "the chart's own"
    );
    let one = json!({"object": "general", "property": "dataVolume", "value": null});
    run(
        &mut s,
        "visual.format",
        json!({"page": "Main", "visual": v, "objects": [one]}),
    );
    assert_eq!(shown(&s, &v), few);
    theme(&mut s, Value::Null);
    assert_eq!(shown(&s, &v), usual);

    let (mut s, v) = session(5_000, PACK);
    theme(&mut s, json!(1_000));
    assert_eq!(shown(&s, &v).0, 5_000);
}

/// Both scatter charts: ten thousand points one by one, one more a heat map of every row, forced either way by the
/// setting, which Power BI's chart keeps apart from its own number of points.
#[test]
fn ten_thousand_points_are_points_and_one_more_a_heat_map() {
    for ty in ["scatterChart", PACK] {
        let (mut s, v) = session(10_000, ty);
        // (Power BI shows 3,500 of them until its chart is asked for more)
        if ty == "scatterChart" {
            let d = visual(&s, &v)["data"].clone();
            assert_eq!(
                (&d["scatter"]["mode"], &d["scatter"]["points"]),
                (&json!("sample"), &json!(10_000))
            );
            assert_eq!(
                d["rows"].as_array().unwrap().len() as u64,
                d["scatter"]["drawn"].as_u64().unwrap()
            );
            let one = json!({"object": "general", "property": "dataVolume", "value": 10_000});
            run(
                &mut s,
                "visual.format",
                json!({"page": "Main", "visual": v, "objects": [one]}),
            );
        }
        let d = visual(&s, &v)["data"].clone();
        assert_eq!(
            (d["rows"].as_array().unwrap().len(), &d["scatter"]),
            (10_000, &Value::Null),
            "{ty}"
        );

        let (mut s, v) = session(10_001, ty);
        let t = told(&s, &v);
        assert_eq!(t["mode"], "heat", "{ty}");
        assert_eq!(held(&t) + t["far"].as_u64().unwrap(), 10_001, "{ty}");
        // the outlier is among the rows given, a point
        let rows = visual(&s, &v)["data"]["rows"].as_array().unwrap().clone();
        let far = &rows[..t["far"].as_u64().unwrap() as usize];
        assert!(far.iter().any(|r| r[0] == "P10000"), "{ty}: {far:?}");

        drawing(&mut s, &v, "points");
        let d = visual(&s, &v)["data"].clone();
        assert_eq!(
            (&d["scatter"]["mode"], d["rows"].as_array().unwrap().len()),
            (&json!("points"), 10_001)
        );
        if ty == "scatterChart" {
            let r = s.report.as_ref().unwrap();
            let v = r
                .pages
                .iter()
                .flat_map(|p| &p.visuals)
                .find(|x| x.name == v)
                .unwrap();
            assert_eq!(
                v.extra["annotations"],
                json!([{"name": "BIcraft_ScatterDrawing", "value": "points"}])
            );
            assert!(
                v.visual_extra
                    .get("objects")
                    .is_none_or(|o| o.get("general").is_none())
            );
        }
        drawing(&mut s, &v, "auto");
        assert_eq!(told(&s, &v)["mode"], "heat");
        // a reader's click, in this view alone
        let before = s.report.clone();
        run(
            &mut s,
            "view.interact",
            json!({"action": "scatter_drawing", "page": "Main", "visual": v, "drawing": "points"}),
        );
        assert_eq!(told(&s, &v)["mode"], "points");
        assert_eq!(s.report, before);
        run(&mut s, "view.interact", json!({"action": "reset"}));
        assert_eq!(told(&s, &v)["mode"], "heat");
    }
}

/// The averages, the trend, the zones' counts and the lines are those of every row, whatever is drawn.
#[test]
fn averages_and_trends_are_those_of_all_the_rows() {
    let n = 12_000;
    let (mut s, v) = session(n, PACK);
    let places: Vec<(f64, f64)> = (0..n).map(|i| at(i, n)).collect();
    let mean = |f: fn(&(f64, f64)) -> f64| places.iter().map(f).sum::<f64>() / n as f64;
    let (mx, my) = (mean(|p| p.0), mean(|p| p.1));
    let sxy: f64 = places.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let of = |o: &str, p: &str, v: Value| json!({"object": o, "property": p, "value": v});
    let set = [
        of("zones", "show", json!(true)),
        of("zonesX", "at1", json!("average")),
        of("zonesY", "at1", json!("median")),
        of("trend", "show", json!(true)),
        of("marginals", "kind", json!("histogram")),
    ];
    run(
        &mut s,
        "visual.format",
        json!({"page": "Main", "visual": v, "objects": set}),
    );
    let f = told(&s, &v)["figures"].clone();
    let near = |a: &Value, b: f64| (a.as_f64().unwrap() - b).abs() <= 1e-9 * b.abs();
    assert_eq!(f["n"], n);
    assert!(
        near(&f["mean"][0], mx) && near(&f["mean"][1], my) && near(&f["sums"][1], sxy),
        "{f}"
    );
    let mut ys: Vec<f64> = places.iter().map(|p| p.1).collect();
    ys.sort_by(f64::total_cmp);
    let median = (ys[n / 2 - 1] + ys[n / 2]) / 2.0;
    assert!(
        near(&f["cuts"][0][0], mx) && near(&f["cuts"][1][0], median),
        "{f}"
    );
    let right_up = places.iter().filter(|p| p.0 >= mx && p.1 >= median).count();
    assert_eq!(f["zones"][3], right_up);
    let bins = |k: usize| {
        f["bins"][k]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b.as_u64().unwrap())
            .sum::<u64>()
    };
    assert_eq!((bins(0), bins(1)), (n as u64, n as u64));

    // Power BI's chart: its average line, of a sample too
    let v = scatter(&mut s, "scatterChart", false);
    let line = json!([{"kind": "average"}]);
    run(
        &mut s,
        "visual.analytics",
        json!({"page": "Main", "visual": v, "lines": line}),
    );
    for to in ["auto", "points", "heat"] {
        drawing(&mut s, &v, to);
        let l = visual(&s, &v)["data"]["lines"].clone();
        assert!(near(&l[0]["average"], my), "{to}: {l}");
    }
}

/// A click on a cell selects each of its rows: the other visuals are filtered by them all.
#[test]
fn a_click_on_a_cell_selects_all_its_rows() {
    for ty in ["scatterChart", PACK] {
        let n = 10_500;
        let (mut s, v) = session(n, ty);
        let card = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "card", "x": 700, "y": 0, "width": 200, "height": 100,
                "fields": [{"role": "Values", "field": "[Sx]"}]}),
        );
        let card = card["visual"].as_str().unwrap().to_string();
        let t = told(&s, &v);
        let cell = t["cells"]
            .as_array()
            .unwrap()
            .iter()
            .max_by_key(|c| c[2].as_u64())
            .unwrap()
            .clone();
        let part = json!({"cell": [cell[0], cell[1]], "seal": t["seal"]});
        let click = json!({"action": "select", "page": "Main", "visual": v, "point": [], "points": part});
        run(&mut s, "view.interact", click.clone());
        let chosen = visual(&s, &v)["interaction"]["selected"].clone();
        assert_eq!(chosen["parts"], json!([part]), "{ty}");
        let count = chosen["count"]
            .as_u64()
            .unwrap_or(chosen["points"].as_array().unwrap().len() as u64);
        assert_eq!(count, cell[2].as_u64().unwrap(), "{ty}");
        // the points in the cell's own ranges hold those of the cell
        let inside = |p: (f64, f64)| {
            let e = |i: usize| cell[i].as_f64().unwrap();
            p.0 >= e(3) && p.0 <= e(4) && p.1 >= e(5) && p.1 <= e(6)
        };
        let most: f64 = (0..n).map(|i| at(i, n)).filter(|p| inside(*p)).map(|p| p.0).sum();
        let sum = visual(&s, &card)["data"]["rows"][0][0].as_f64().unwrap();
        assert!(sum > 0.0 && sum <= most, "{ty}: {sum}, {most}");
        // the same click again clears it
        run(&mut s, "view.interact", click);
        assert!(visual(&s, &v)["interaction"]["selected"].is_null(), "{ty}");
        // a cell of other points is refused
        let old = json!({"cell": [cell[0], cell[1]], "seal": "0000000000000000"});
        let old = json!({"action": "select", "page": "Main", "visual": v, "point": [], "points": old});
        assert!(
            s.execute("view.interact", &old)
                .unwrap_err()
                .contains("have changed")
        );
    }
}

/// Another visual's selection lights the cells that hold a point of it, and counts them.
#[test]
fn a_selection_elsewhere_lights_its_points_in_the_cells() {
    let n = 10_400;
    let (mut s, v) = session(n, PACK);
    let bars = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 700, "y": 0, "width": 300, "height": 200,
            "fields": [{"role": "Category", "field": "T[G]"}, {"role": "Y", "field": "[Sx]"}]}),
    );
    let bars = bars["visual"].as_str().unwrap().to_string();
    run(
        &mut s,
        "view.interact",
        json!({"action": "select", "page": "Main", "visual": bars, "point": [{"c": 0, "v": "G1"}]}),
    );
    let d = visual(&s, &v)["data"].clone();
    let lit: u64 = d["scatter"]["lit"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap())
        .sum();
    // (the rows after those far from the others are points to name, which their cells count)
    let alone = d["scatter"]["far"].as_u64().unwrap() as usize;
    let far = d["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .take(alone)
        .filter(|r| !r[2].is_null())
        .count() as u64;
    assert_eq!(lit + far, n as u64 / 4);
}

/// With a legend, each cell says the value of most of its points, and the values are all named.
#[test]
fn a_legend_names_its_values_whatever_is_drawn() {
    let (mut s, _) = session(11_000, "scatterChart");
    for ty in ["scatterChart", PACK] {
        let v = scatter(&mut s, ty, true);
        for to in ["heat", "auto"] {
            drawing(&mut s, &v, to);
            let t = told(&s, &v);
            assert_eq!(t["legend"].as_array().unwrap().len(), 4, "{ty}");
            assert!(
                t["cells"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|c| c[8].as_u64() <= c[2].as_u64())
            );
        }
    }
}

/// Maps by the names of places: every place is looked up, the sample of bubbles is spread over them all, and
/// those not found are counted from every row. A filled map fills each country once.
#[test]
fn a_map_by_names_draws_a_sample_of_every_place() {
    // (the postal codes of France in order, a few thousand of which exist)
    let m = "#table(type table [Code = text, Country = text, N = Int64.Type], List.Transform(List.Numbers(100, 9500), \
             each {Text.PadStart(Text.From(_ * 10), 5, \"0\"), if Number.Mod(_, 2) = 0 then \"France\" else \"Spain\", 1}))";
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Places"}));
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "Code", "data_category": "PostalCode"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "Country", "data_category": "Country"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut add = |ty: &str, fields: Value| {
        let p = json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 640, "height": 360, "fields": fields});
        run(&mut s, "visual.add", p);
    };
    add(
        "map",
        json!([{"role": "Category", "field": "T[Code]"}, {"role": "Size", "field": "Sum(T[N])"}]),
    );
    add(
        "filledMap",
        json!([{"role": "Category", "field": "T[Country]"}, {"role": "Series", "field": "T[Code]"}]),
    );
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    let all: Vec<&Value> = pages
        .iter()
        .flat_map(|p| p["visuals"].as_array().unwrap())
        .collect();
    let of = |ty: &str| &all.iter().find(|v| v["type"] == ty).unwrap()["data"];
    let d = of("map");
    assert_eq!(d["status"], "ok", "{d}");
    let codes: Vec<&str> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r[0].as_str())
        .collect();
    let (points, missed) = (&d["scatter"]["points"], &d["missed_places"]);
    let (points, missed) = (points.as_u64().unwrap(), missed.as_u64().unwrap());
    assert_eq!(d["scatter"]["mode"], "sample");
    assert!(points > 3_500 && points + missed == 9_500, "{points} {missed}");
    assert!(codes.len() as u64 > d["scatter"]["drawn"].as_u64().unwrap() && codes.len() <= 5_000);
    for part in ["06", "29", "33", "59", "67", "75", "95"] {
        assert!(codes.iter().any(|c| c.starts_with(part)), "none of {part}");
    }
    assert_eq!(d["truncated"], false);
    let filled = of("filledMap")["rows"].as_array().unwrap();
    assert_eq!(filled.len(), 2, "a country is filled once");
}

/// A play axis, "Show value as" and a visual calculation leave none of the points out: the heat map and its axes
/// are those of every row, at the values shown.
#[test]
fn points_worked_out_later_are_a_heat_map_of_every_row_too() {
    let (mut s, v) = session(10_001, "scatterChart");
    let page = json!("Main");
    let plain = told(&s, &v);
    assert_eq!(plain["mode"], "heat");
    // each a percentage of all the X
    run(
        &mut s,
        "visual.show_value_as",
        json!({"page": page, "visual": v, "role": "X", "index": 0, "as": "percent_of_grand_total"}),
    );
    let t = told(&s, &v);
    assert_eq!(
        (t["mode"].as_str(), held(&t) + far(&t)),
        (Some("heat"), 10_001),
        "{t}"
    );
    let all: f64 = (0..10_001).map(|i| at(i, 10_001).0).sum();
    let end = |t: &Value| t["x"][1].as_f64().unwrap();
    assert!((end(&t) - end(&plain) / all).abs() < 1e-9, "{} {all}", t["x"]);
    assert_eq!(t["y"], plain["y"]);
    assert_eq!(visual(&s, &v)["data"]["truncated"], false);
    // a click on one of its cells finds its rows
    let cell = &t["cells"][0];
    let p = json!({"action": "select", "page": page, "visual": v, "point": [],
        "points": {"cell": [cell[0], cell[1]], "seal": t["seal"]}});
    run(&mut s, "view.interact", p.clone());
    // (and the same again clears it)
    run(&mut s, "view.interact", p);
    run(
        &mut s,
        "visual.show_value_as",
        json!({"page": page, "visual": v, "role": "X", "index": 0, "as": "none"}),
    );
    run(
        &mut s,
        "visual.calculation.add",
        json!({"page": page, "visual": v, "role": "Size", "name": "Double", "expression": "2 * [Sy]"}),
    );
    let t = told(&s, &v);
    assert_eq!(
        (t["mode"].as_str(), held(&t) + far(&t)),
        (Some("heat"), 10_001),
        "{t}"
    );
    assert_eq!(t["size"][1].as_f64(), t["y"][1].as_f64().map(|y| 2.0 * y));
    // frames of a play axis
    let fields = json!([{"role": "Category", "field": "T[K]"}, {"role": "X", "field": "[Sx]"},
        {"role": "Y", "field": "[Sy]"}, {"role": "Play", "field": "T[G]"}]);
    let p = json!({"page": page, "visual_type": "scatterChart", "x": 0, "y": 0, "width": 640, "height": 360, "fields": fields});
    let v = run(&mut s, "visual.add", p)["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let t = told(&s, &v);
    assert_eq!(
        (t["mode"].as_str(), held(&t) + far(&t)),
        (Some("heat"), 10_001),
        "{t}"
    );
}

fn far(told: &Value) -> u64 {
    told["far"].as_u64().unwrap()
}

/// The panels of small multiples share the points a chart can draw: each keeps some of its own, and its ends.
#[test]
fn each_small_multiple_keeps_its_own_points() {
    let (mut s, v) = session(10_001, "scatterChart");
    run(
        &mut s,
        "visual.bind",
        json!({"page": "Main", "visual": v, "role": "Rows", "field": "T[G]", "force": true}),
    );
    let d = visual(&s, &v)["data"].clone();
    assert_eq!(
        (&d["scatter"]["mode"], &d["scatter"]["points"]),
        (&json!("sample"), &json!(10_001))
    );
    let at_g = d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["name"] == "G")
        .unwrap();
    let rows = d["rows"].as_array().unwrap();
    for g in 0..4 {
        let of = rows.iter().filter(|r| r[at_g] == json!(format!("G{g}"))).count();
        assert!(of > 2_000, "{g}: {of}");
    }
    assert!(rows.len() <= 10_000 && d["truncated"] == false);
}

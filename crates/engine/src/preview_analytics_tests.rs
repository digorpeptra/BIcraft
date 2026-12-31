//! The values of a chart's analysis lines (`data.lines`, G309): from every row on a long axis and
//! past the snapshot's rows, the same drawing as from the points held on small charts, and from
//! the values shown once "Show value as" or a visual calculation changed them.

use std::collections::HashMap;

use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Row `n`'s value: mostly small, 1,000 every twentieth row, rising by 1 every 500 rows.
fn y(n: usize) -> f64 {
    let base = if n.is_multiple_of(20) { 1000 } else { n * 7 % 10 };
    base as f64 + (n / 500) as f64
}

/// T(N, D, K, G, Y, P) of `n` rows: N from 0, D the date N days after 2000-01-01, K "K00000"…, G
/// "b", "a" or "c" in turn, Y as [`y`], P a share; the measures Total (of Y) and Share (of P, a
/// percentage); page Main.
fn session(n: usize) -> Session {
    let m = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
            d = Table.AddColumn(t, "D", each Date.AddDays(#date(2000, 1, 1), [N])),
            k = Table.AddColumn(d, "K", each "K" & Text.PadStart(Number.ToText([N]), 5, "0")),
            g = Table.AddColumn(k, "G", each if Number.Mod([N], 3) = 0 then "b" else if Number.Mod([N], 3) = 1 then "a" else "c"),
            c = Table.AddColumn(g, "C", each Number.IntegerDivide([N], 3)),
            y = Table.AddColumn(c, "Y", each (if Number.Mod([N], 20) = 0 then 1000 else Number.Mod([N] * 7, 10)) + Number.IntegerDivide([N], 500))
        in Table.AddColumn(y, "P", each Number.Mod([N], 7) / 10)"#
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Lines"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, t) in [
        ("N", "int64"),
        ("D", "dateTime"),
        ("K", "string"),
        ("G", "string"),
        ("C", "int64"),
        ("Y", "double"),
        ("P", "double"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "T", "name": c, "data_type": t}),
        );
    }
    for (name, dax, format) in [
        ("Total", "SUM(T[Y])", "0.00"),
        ("Share", "SUM(T[P])", "0.0%"),
        ("Units", "SUM(T[N])", "0"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": dax, "format_string": format}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

/// A chart's fields: `(role, field)`.
type Fields<'a> = Vec<(&'a str, &'a str)>;

/// Adds a chart of `ty` with `fields` (`[role, field]`) and its analysis lines.
fn chart(s: &mut Session, ty: &str, fields: &[(&str, &str)], lines: Value) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(r, f)| json!({"role": r, "field": f}))
        .collect();
    let made = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 600, "height": 300, "fields": fields}),
    );
    let v = made["visual"].as_str().unwrap().to_string();
    run(
        s,
        "visual.analytics",
        json!({"page": "Main", "visual": v, "lines": lines}),
    );
    v
}

fn every_line() -> Value {
    json!([{"kind": "average", "color": "#FF0000", "data_label": true}, {"kind": "median", "color": "#00AA00"},
           {"kind": "percentile", "percentile": 90, "color": "#0000FF"}, {"kind": "min"}, {"kind": "max"},
           {"kind": "trend", "color": "#FF00FF"}])
}

/// The data of visual `v` in the snapshot.
fn data(s: &Session, v: &str) -> Value {
    s.snapshot()["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().unwrap())
        .find(|x| x["name"] == v)
        .unwrap()["data"]
        .clone()
}

fn window(s: &mut Session, v: &str) -> Value {
    run(
        s,
        "visual.rows",
        json!({"page": "Main", "visual": v, "offset": 0}),
    )["data"]
        .clone()
}

fn close(got: &Value, want: f64, what: &str) {
    let x = got.as_f64().unwrap_or_else(|| panic!("{what}: {got}"));
    assert!(
        (x - want).abs() <= 1e-9 * want.abs() + 1e-12,
        "{what}: {x}, not {want}"
    );
}

/// The average, median, 90th percentile, and the trend's slope against each value's index.
fn statistics(ys: &[f64]) -> [f64; 4] {
    let n = ys.len() as f64;
    let mut sorted = ys.to_vec();
    sorted.sort_by(f64::total_cmp);
    let q = |p: f64| {
        let k = p * (n - 1.0);
        let (a, b) = (sorted[k.floor() as usize], sorted[k.ceil() as usize]);
        a + (b - a) * k.fract()
    };
    let (mx, my) = ((n - 1.0) / 2.0, ys.iter().sum::<f64>() / n);
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, y) in ys.iter().enumerate() {
        sxy += (i as f64 - mx) * (y - my);
        sxx += (i as f64 - mx) * (i as f64 - mx);
    }
    [my, q(0.5), q(0.9), sxy / sxx]
}

fn check(e: &Value, axis: &str, ys: &[f64], what: &str) {
    let [average, median, p90, slope] = statistics(ys);
    close(&e["average"], average, what);
    close(&e["median"], median, what);
    close(&e["percentiles"][0][1], p90, what);
    close(&e["trend"][axis]["slope"], slope, what);
    close(&e["min"], ys.iter().copied().fold(f64::INFINITY, f64::min), what);
    close(&e["max"], ys.iter().copied().fold(0.0, f64::max), what);
}

/// The texts `report.render` draws.
fn texts(s: &mut Session) -> Vec<String> {
    let r = run(
        s,
        "report.render",
        json!({"page": "Main", "text_dump": true, "system_fonts": false}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["t"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn the_lines_of_a_long_axis_read_every_point_not_those_drawn() {
    let n = 10_000;
    let ys: Vec<f64> = (0..n).map(y).collect();
    for axis in ["T[N]", "T[D]"] {
        let mut s = session(n);
        let v = chart(
            &mut s,
            "lineChart",
            &[("Category", axis), ("Y", "[Total]")],
            every_line(),
        );
        let codes = window(&mut s, &v);
        crate::preview::set_reduce_by_codes(false);
        let rows = window(&mut s, &v);
        crate::preview::set_reduce_by_codes(true);
        // the points drawn are each stretch's lowest and highest: their average is far off
        let drawn: Vec<f64> = codes["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r[1].as_f64())
            .collect();
        assert!(drawn.len() <= 3_500, "{axis}: {}", drawn.len());
        let off = drawn.iter().sum::<f64>() / drawn.len() as f64;
        assert!(off > 2.0 * statistics(&ys)[0], "{axis}: {off}");
        check(&codes["lines"][0], "axis", &ys, axis);
        assert_eq!(codes, rows, "{axis}: the same from the codes as from the rows");
        // and the drawing writes that average
        let label = format!("{:.0}", statistics(&ys)[0]);
        let ts = texts(&mut s);
        assert!(ts.contains(&label), "{axis}: no {label} in {ts:?}");
    }
}

#[test]
fn the_lines_read_the_rows_past_the_snapshots() {
    let n = 2_500;
    let mut s = session(n);
    let ys: Vec<f64> = (0..n).map(y).collect();
    let by = |g: usize| -> Vec<f64> { (0..n).filter(|n| n % 3 == g).map(y).collect() };
    // text categories: 2,500 of them, 1,000 given
    let v = chart(
        &mut s,
        "clusteredColumnChart",
        &[("Category", "T[K]"), ("Y", "[Total]")],
        every_line(),
    );
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": "Main", "visual": v, "field": "T[K]", "direction": "asc"}),
    );
    let d = data(&s, &v);
    assert_eq!(d["rows"].as_array().unwrap().len(), 1_000);
    check(&d["lines"][0], "order", &ys, "text categories");
    // a legend: each of its values has its own
    let v = chart(
        &mut s,
        "lineChart",
        &[("Category", "T[C]"), ("Series", "T[G]"), ("Y", "[Total]")],
        every_line(),
    );
    let d = data(&s, &v);
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 3, "{lines:?}");
    for (g, name) in ["b", "a", "c"].into_iter().enumerate() {
        let e = lines.iter().find(|e| e["legend"] == name).unwrap();
        check(e, "axis", &by(g), name);
    }
    // small multiples: each panel its own
    let v = chart(
        &mut s,
        "lineChart",
        &[("Category", "T[C]"), ("Y", "[Total]")],
        every_line(),
    );
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": "Main", "visual": v, "field": "T[G]"}),
    );
    let d = data(&s, &v);
    let e = d["lines"].as_array().unwrap().iter().find(|e| e["panel"] == "a");
    check(e.unwrap(), "axis", &by(1), "a panel");
}

/// Page Main as the snapshot draws it, with `data.lines` or without (the lines then come from the
/// points held).
fn drawn(s: &Session, lines: bool) -> (Vec<u8>, usize) {
    let mut snap = s.snapshot();
    let mut n = 0;
    let page = snap["report"]["pages"]
        .as_array()
        .and_then(|p| p.iter().position(|p| p["display_name"] == "Main"))
        .unwrap();
    for v in snap["report"]["pages"][page]["visuals"].as_array_mut().unwrap() {
        let d = v["data"].as_object_mut().unwrap();
        n += d.get("lines").and_then(Value::as_array).map_or(0, Vec::len);
        if !lines {
            d.remove("lines");
        }
    }
    let opts = RenderOptions {
        system_fonts: false,
        ..RenderOptions::default()
    };
    let img = bicraft_render::render_page(
        &snap,
        page,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &opts,
    )
    .unwrap();
    (img.png, n)
}

#[test]
fn a_small_chart_draws_the_same_lines_as_from_its_points() {
    let cat = ("Category", "T[N]");
    let by_three = ("Category", "T[C]");
    let (total, legend) = (("Y", "[Total]"), ("Series", "T[G]"));
    let scatter = json!([{"kind": "average", "measure": "[Units]", "color": "#FF0000"},
        {"kind": "median", "measure": "[Total]", "color": "#00AA00"}, {"kind": "trend"}, {"kind": "ratio_line"}]);
    let on_share = json!([{"kind": "average", "measure": "[Share]", "color": "#FF0000"},
        {"kind": "max", "measure": "[Total]", "color": "#00AA00"}, {"kind": "trend"}]);
    let cases: Vec<(&str, Fields<'_>, Value)> = vec![
        ("lineChart", vec![cat, total], every_line()),
        (
            "lineChart",
            vec![("Category", "T[D]"), total, ("Y", "[Share]")],
            every_line(),
        ),
        ("lineChart", vec![by_three, legend, total], every_line()),
        (
            "lineClusteredColumnComboChart",
            vec![by_three, legend, total, ("Y2", "[Share]")],
            on_share.clone(),
        ),
        (
            "clusteredColumnChart",
            vec![("Category", "T[K]"), total],
            every_line(),
        ),
        (
            "clusteredBarChart",
            vec![("Category", "T[G]"), total, ("Y", "[Units]")],
            every_line(),
        ),
        (
            "lineClusteredColumnComboChart",
            vec![("Category", "T[K]"), total, ("Y2", "[Share]")],
            on_share,
        ),
        (
            "scatterChart",
            vec![("Category", "T[K]"), ("X", "[Units]"), total],
            scatter,
        ),
    ];
    for (ty, fields, lines) in cases {
        let mut s = session(18);
        let v = chart(&mut s, ty, &fields, lines);
        let (with, n) = drawn(&s, true);
        assert!(n > 0, "{ty} {fields:?}: no lines in {}", data(&s, &v));
        assert!(with == drawn(&s, false).0, "{ty} {fields:?}: another drawing");
    }
    // an axis with a start and an end: the categories outside are in no line
    let mut s = session(18);
    let v = chart(&mut s, "lineChart", &[cat, total], every_line());
    run(
        &mut s,
        "visual.axis",
        json!({"page": "Main", "visual": v, "axis": "x", "min": 3, "max": 12}),
    );
    let ys: Vec<f64> = (3..=12).map(y).collect();
    check(&data(&s, &v)["lines"][0], "axis", &ys, "an axis from 3 to 12");
    assert!(
        drawn(&s, true).0 == drawn(&s, false).0,
        "cut axis: another drawing"
    );
    // small multiples
    let v = chart(&mut s, "lineChart", &[by_three, total], every_line());
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": "Main", "visual": v, "field": "T[G]"}),
    );
    assert!(drawn(&s, true).0 == drawn(&s, false).0, "panels: another drawing");
}

#[test]
fn lines_follow_the_values_shown_not_those_evaluated() {
    let lines = json!([{"kind": "trend"}]);
    let make = |n: usize| {
        let mut s = session(n);
        let fields = [("Category", "T[N]"), ("Y", "[Total]")];
        let v = chart(&mut s, "lineChart", &fields, json!([]));
        run(
            &mut s,
            "visual.show_value_as",
            json!({"page": "Main", "visual": v, "role": "Y", "field": "[Total]", "as": "percent_of_grand_total"}),
        );
        run(
            &mut s,
            "visual.analytics",
            json!({"page": "Main", "visual": v, "lines": lines}),
        );
        (s, v)
    };
    // a line that follows one value: it had no measure to follow
    let (mut s, v) = make(50);
    let average = json!([{"kind": "average"}]);
    run(
        &mut s,
        "visual.analytics",
        json!({"page": "Main", "visual": v, "lines": average}),
    );
    let d = data(&s, &v);
    let shares: Vec<f64> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r[1].as_f64())
        .collect();
    let mean = shares.iter().sum::<f64>() / shares.len() as f64;
    close(&d["lines"][0]["average"], mean, "the average share");

    let (s, v) = make(50);
    let d = data(&s, &v);
    assert!(d["lines"].is_array(), "{d}");
    let shown: Vec<f64> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r[1].as_f64())
        .collect();
    assert!(shown.iter().all(|x| *x <= 1.0), "shares: {shown:?}");
    let slope = &d["lines"][0]["trend"]["axis"]["slope"];
    close(slope, statistics(&shown)[3], "shares");
    // cut at 1,000 rows, the shares past them are not known: said, not drawn as every row's
    let (mut s, v) = make(1_500);
    let d = data(&s, &v);
    let codes: Vec<&str> = d["analytics_limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["code"].as_str())
        .collect();
    assert_eq!(codes, ["trend_rows"], "{d}");
    assert!(d.get("lines").is_none(), "{}", d["lines"]);
    // its whole result has them
    let w = window(&mut s, &v);
    let all: f64 = (0..1_500).map(y).sum();
    let shares: Vec<f64> = (0..1_500).map(|n| y(n) / all).collect();
    let slope = &w["lines"][0]["trend"]["axis"]["slope"];
    close(slope, statistics(&shares)[3], "the whole result");
    assert!(w.get("analytics_limits").is_none(), "{}", w["analytics_limits"]);
}

/// The ends of an axis that two measures give (G309): the lines are of the points between them, as with the same
/// ends written as numbers, and follow the measures when they change.
#[test]
fn the_lines_stop_at_the_ends_that_measures_give() {
    let n = 10_000;
    let mut s = session(n);
    for (name, dax) in [("First", "40"), ("Last", "MAX(T[N]) - 100")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": dax}),
        );
    }
    let v = chart(
        &mut s,
        "lineChart",
        &[("Category", "T[N]"), ("Y", "[Total]")],
        every_line(),
    );
    run(
        &mut s,
        "visual.axis",
        json!({"page": "Main", "visual": v, "axis": "x", "min_measure": "[First]", "max_measure": "[Last]"}),
    );
    let ys: Vec<f64> = (40..=n - 101).map(y).collect();
    check(&window(&mut s, &v)["lines"][0], "axis", &ys, "ends of measures");
    assert_eq!(window(&mut s, &v)["lines"][0]["clipped"], true);
    run(
        &mut s,
        "measure.set",
        json!({"name": "First", "expression": "5000"}),
    );
    let ys: Vec<f64> = (5000..=n - 101).map(y).collect();
    check(&window(&mut s, &v)["lines"][0], "axis", &ys, "another end");
}

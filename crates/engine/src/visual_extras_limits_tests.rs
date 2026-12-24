//! The estimates and limits of a chart's analytics: `data.forecast` against the straight lines the
//! data was made from, `data.anomalies` beside a reduced axis, and each limit said by the command,
//! the snapshot and the render instead of a wrong drawing.

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Two shops over the first of 24 months: a grows by 10 a month from 100, b falls by 5 from 300;
/// `Hour` runs 1, 2, 4, 8…, no even step.
fn session() -> Session {
    let m = "let R = List.Combine(List.Transform({0..23}, each {\
             {#date(2024 + Number.IntegerDivide(_, 12), Number.Mod(_, 12) + 1, 1), _, Number.Power(2, _), \"a\", 100 + 10 * _}, \
             {#date(2024 + Number.IntegerDivide(_, 12), Number.Mod(_, 12) + 1, 1), _, Number.Power(2, _), \"b\", 300 - 5 * _}})) in \
             #table(type table [Month = date, N = number, Hour = number, Shop = text, Amount = number], R)";
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Limits"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Month", "data_type": "dateTime"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "N", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Hour", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Shop", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn chart(s: &mut Session, ty: &str, x: &str, legend: bool) -> String {
    let mut fields = vec![
        json!({"role": "Category", "field": x}),
        json!({"role": "Y", "field": "[Total]"}),
    ];
    if legend {
        fields.push(json!({"role": "Series", "field": "Sales[Shop]"}));
    }
    run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 600, "height": 300, "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
}

fn data(s: &mut Session, name: &str) -> Value {
    let snap = s.snapshot();
    snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().unwrap())
        .find(|v| v["name"] == name)
        .unwrap()["data"]
        .clone()
}

fn analytics(s: &mut Session, v: &str, lines: Value) -> Value {
    run(
        s,
        "visual.analytics",
        json!({"page": "Main", "visual": v, "lines": lines}),
    )
}

fn codes(x: &Value) -> Vec<&str> {
    x.as_array()
        .into_iter()
        .flatten()
        .filter_map(|l| l["code"].as_str())
        .collect()
}

#[test]
fn each_legend_series_is_forecast_along_its_own_line() {
    let mut s = session();
    let v = chart(&mut s, "lineChart", "Sales[Month]", true);
    let r = analytics(
        &mut s,
        &v,
        json!([{"kind": "forecast", "length": 3, "ignore_last": 2}]),
    );
    assert!(r.get("limits").is_none(), "{r}");
    let d = data(&mut s, &v);
    assert!(d.get("analytics_limits").is_none(), "{d}");
    let f = &d["forecast"];
    assert_eq!(f["estimate"], "bicraft");
    let series = f["series"].as_array().unwrap();
    assert_eq!(series.len(), 2);
    // 22 months used (the last two left out): the forecast starts after October 2025 (n = 21),
    // on a: 100 + 10 n, on b: 300 - 5 n
    for (shop, y) in [("a", [320.0, 330.0, 340.0]), ("b", [190.0, 185.0, 180.0])] {
        let one = series.iter().find(|x| x["legend"] == shop).unwrap();
        assert_eq!(one["used"], 22, "{one}");
        for (step, (month, y)) in one["steps"]
            .as_array()
            .unwrap()
            .iter()
            .zip(["2025-11", "2025-12", "2026-01"].iter().zip(y))
        {
            assert!(step["at"].as_str().unwrap().starts_with(month), "{step}");
            assert!(
                (step["value"].as_f64().unwrap() - y).abs() < 1e-6,
                "{shop}: {step}"
            );
        }
    }
}

#[test]
fn what_a_forecast_cannot_do_is_said() {
    let mut s = session();
    let on = json!([{"kind": "forecast"}]);
    // a text axis: known from the visual, so the command says it
    let v = chart(&mut s, "lineChart", "Sales[Shop]", false);
    let r = analytics(&mut s, &v, on.clone());
    assert_eq!(codes(&r["limits"]), ["forecast_axis"]);
    let d = data(&mut s, &v);
    assert_eq!(codes(&d["analytics_limits"]), ["forecast_axis"]);
    assert!(d.get("forecast").is_none());
    // uneven values: known from the data
    let v = chart(&mut s, "lineChart", "Sales[Hour]", false);
    assert!(analytics(&mut s, &v, on.clone()).get("limits").is_none());
    let d = data(&mut s, &v);
    assert_eq!(codes(&d["analytics_limits"]), ["forecast_uneven"]);
    assert!(d.get("forecast").is_none());
    // small multiples
    let v = chart(&mut s, "lineChart", "Sales[Month]", false);
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": "Main", "visual": v, "field": "Sales[Shop]"}),
    );
    let r = analytics(&mut s, &v, on);
    assert_eq!(codes(&r["limits"]), ["forecast_multiples"]);
    // a season longer than half the points
    let v = chart(&mut s, "lineChart", "Sales[Month]", false);
    analytics(&mut s, &v, json!([{"kind": "forecast", "seasonality": 13}]));
    assert_eq!(codes(&data(&mut s, &v)["analytics_limits"]), ["forecast_few"]);
}

#[test]
fn a_legend_added_after_the_anomalies_is_said() {
    let mut s = session();
    let v = chart(&mut s, "lineChart", "Sales[Month]", false);
    let r = analytics(&mut s, &v, json!([{"kind": "anomaly_detection"}]));
    assert!(r.get("limits").is_none(), "{r}");
    assert!(data(&mut s, &v)["anomalies"].is_object());
    run(
        &mut s,
        "visual.bind",
        json!({"page": "Main", "visual": v, "role": "Series", "field": "Sales[Shop]"}),
    );
    let d = data(&mut s, &v);
    assert!(d.get("anomalies").is_none(), "{d}");
    assert_eq!(codes(&d["analytics_limits"]), ["anomaly_legend"]);
    assert!(
        d["analytics_limits"][0]["text"]
            .as_str()
            .unwrap()
            .contains("legend")
    );
}

#[test]
fn lines_no_chart_of_the_type_draws_are_said() {
    let mut s = session();
    let one = |s: &mut Session, ty: &str, x: &str, line: Value| {
        let v = chart(s, ty, x, true);
        let r = analytics(s, &v, json!([line]));
        codes(&r["limits"])
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
    };
    let x_line = json!({"kind": "constant", "axis": "x", "value": 6});
    assert_eq!(
        one(&mut s, "lineChart", "Sales[Shop]", x_line.clone()),
        ["constant_x"]
    );
    assert!(one(&mut s, "lineChart", "Sales[N]", x_line).is_empty());
    let y_line = json!({"kind": "constant", "value": 6});
    assert_eq!(
        one(
            &mut s,
            "hundredPercentStackedColumnChart",
            "Sales[N]",
            y_line.clone()
        ),
        ["constant_percent"]
    );
    assert!(one(&mut s, "columnChart", "Sales[N]", y_line).is_empty());
    assert_eq!(
        one(&mut s, "columnChart", "Sales[N]", json!({"kind": "trend"})),
        ["trend_stacked"]
    );
}

#[test]
fn error_labels_and_shapes_round_trip_and_reach_the_snapshot() {
    let mut s = session();
    let v = chart(&mut s, "clusteredColumnChart", "Sales[N]", false);
    let line = json!({"kind": "error_bars", "measure": "[Total]", "upper": "[Total]", "relative": true,
        "marker_shape": "circle", "marker_size": 9.0, "data_label": true, "label_format": "relativePercentage",
        "label_color": "#112233", "tooltip": true, "tooltip_format": "range"});
    let r = analytics(&mut s, &v, json!([line.clone()]));
    assert_eq!(r["props"]["analytics"], json!([line]), "read back as written");
    let snap = s.snapshot();
    let text = snap.to_string();
    for k in [
        "relativePercentage",
        "\"marker_size\":9",
        "\"tooltip_format\":\"range\"",
    ] {
        assert!(text.contains(k), "{k} in the snapshot");
    }
    let bad = s.execute(
        "visual.analytics",
        &json!({"page": "Main", "visual": v, "lines": [{"kind": "error_bars", "upper": "[Total]", "label_format": "x"}]}),
    );
    assert!(bad.is_err());
}

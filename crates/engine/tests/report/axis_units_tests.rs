//! Numbers written short or on an axis by BIcraft's own visuals keep what their format says of them (G1220, G117):
//! the currency, the unit, the percent sign (docs/formats/chart-pack.md "Units of an axis").

use bicraft_render::{bvis, chart_pack};
use serde_json::{Value, json};

use crate::chart_pack_tests::{same, ts_layouts};

type Case = (&'static str, &'static str, Value, f64, f64);

/// Cases of the golden file.
pub(crate) fn cases() -> Vec<Case> {
    let points: Vec<Value> = (0..12)
        .map(|i| {
            json!([
                format!("p{i}"),
                null,
                f64::from(i * 7 % 12) / 30.0,
                4000 * (i * 5 % 11),
                null
            ])
        })
        .collect();
    let steps = [("Jan", 120_000), ("Feb", -35_000), ("Mar", 64_000)];
    let steps: Vec<Value> = steps
        .iter()
        .map(|(m, v)| json!([m, null, null, null, v]))
        .collect();
    let days: Vec<Value> = (1..9)
        .map(|i| json!([format!("2025-01-0{i}"), null, 30_000 * i, null, null, null]))
        .collect();
    let path: Vec<Value> = [
        ("Advert", "Home page", 40, "Basket", "Paid"),
        ("Search", "Product page", 55, "Basket", "Paid"),
        ("Search", "Home page", 30, "Product list", "Left"),
        ("Newsletter", "Product page", 18, "Delivery", "Paid"),
        ("Direct", "Home page", 24, "Delivery", "Left"),
    ]
    .iter()
    .map(|(a, b, v, c, d)| json!([a, b, v, c, d]))
    .collect();
    vec![
        (
            "unit_scatter_percent_euros",
            "scatter",
            json!({"rows": points, "names": ["P", "", "Margin", "Revenue", ""], "formats": ["", "", "0.0%", "#,0 €", ""], "options": {}}),
            420.0,
            280.0,
        ),
        (
            "unit_waterfall_dollars",
            "waterfall",
            json!({"rows": steps, "formats": ["", "", "", "", "$#,0;($#,0)"], "text": {"y": {"units": 1000, "decimals": 0}}}),
            420.0,
            280.0,
        ),
        (
            "unit_line_euros_fr",
            "linearea",
            json!({"rows": days, "formats": ["yyyy-mm-dd", "", "#,0 €"], "lang": "fr", "options": {"labelMode": "minmax"}}),
            420.0,
            240.0,
        ),
        (
            "sankey_names_along_their_nodes",
            "sankey",
            json!({"rows": path, "formats": ["", "", "#,0", "", ""], "options": {"stylePreset": "bold"}}),
            310.0,
            300.0,
        ),
    ]
}

fn texts(out: &Value) -> Vec<String> {
    let prims = out.get("prims").unwrap_or(out).as_array().unwrap().iter();
    prims
        .filter_map(|p| p["text"].as_str().map(str::to_string))
        .collect()
}

/// Every tick of an axis, and every label in thousands or millions, has the sign of its money or percent; a
/// share under display units stays a share.
#[test]
fn a_number_on_an_axis_keeps_its_unit() {
    let all = cases();
    let of = |name: &str| {
        let (_, kind, input, w, h) = all.iter().find(|c| c.0 == name).unwrap();
        texts(&chart_pack::layout(kind, input, *w, *h).json())
    };
    let scatter = of("unit_scatter_percent_euros");
    let ends = |sign: &str| scatter.iter().filter(|t| t.ends_with(sign)).count();
    assert!(ends("%") >= 3 && ends(" €") >= 3, "{scatter:?}");
    assert!(!scatter.iter().any(|t| t.starts_with("0.")), "{scatter:?}");
    let waterfall = of("unit_waterfall_dollars");
    assert!(waterfall.iter().any(|t| t == "$100K"), "{waterfall:?}");
    let line = of("unit_line_euros_fr");
    assert!(line.iter().filter(|t| t.ends_with('€')).count() >= 4, "{line:?}");
    // a name of a step between without the room is along its node, whole
    let sankey = of("sankey_names_along_their_nodes");
    assert!(sankey.iter().any(|t| t == "Basket"), "{sankey:?}");

    let card = json!({"rows": [[null, 0.134, 2_500_000]], "categoryName": "", "names": ["Growth", "Sales"],
        "formats": ["", "0.0%", "$#,0"], "text": {"labels": {"units": 1_000_000, "decimals": 1}}});
    let card = texts(&chart_pack::layout("card", &card, 420.0, 140.0).json());
    assert!(
        card.iter().any(|t| t == "13.4%") && card.iter().any(|t| t == "$2.5M"),
        "{card:?}"
    );
    let bullet = json!({"columns": [{"role": "category", "name": "K", "values": ["a", "b"]},
        {"role": "value", "name": "Sales", "format": "$#,0", "values": [2700, 1250]}]});
    let bullet = texts(&bvis::layout_json(
        "bullet",
        &bvis::Data::from_json(&bullet),
        &json!({"labels": {"show": true}}),
        420.0,
        200.0,
    ));
    assert!(
        bullet.iter().any(|t| t == "$2,700") && bullet.iter().filter(|t| t.starts_with('$')).count() >= 5,
        "{bullet:?}"
    );
}

/// On random numbers under formats of every kind, units and decimals, both drawers write the same.
#[test]
fn both_drawers_write_the_same_units() {
    let mut seed = 5u64;
    let mut next = move |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let formats = [
        "",
        "0",
        "0.0%",
        "0.00%;-0.00%",
        "$#,0",
        "#,0 €",
        "€ #,0.00",
        "#,0.0 \"kg\"",
        "#,0 \"kilometres\"",
        "#,0,K",
        "#,0.0,,\"M€\"",
        "+0.0%;-0.0%",
        "$#,0;($#,0)",
        "Currency",
        "General",
        "0.0E+00",
        "#,0.00 \"€/m²\"",
        "percent",
    ];
    let mut all = Vec::new();
    for case in 0..150 {
        let f = formats[next(formats.len() as u64) as usize];
        let size = [0.001, 1.0, 100.0, 12345.0, 3e6, 2e9][next(6) as usize];
        let mut v = || json!(size * (next(300) as f64 - 40.0) / 17.0);
        let rows = |cells: &mut dyn FnMut(usize) -> Value| -> Vec<Value> { (0..6).map(cells).collect() };
        let (kind, rows, given) = match case % 5 {
            0 => (
                "scatter",
                rows(&mut |i| json!([format!("p{i}"), null, v(), v(), null])),
                json!(["", "", f, f, ""]),
            ),
            1 => (
                "waterfall",
                rows(&mut |i| json!([format!("c{i}"), null, null, null, v()])),
                json!(["", "", "", "", f]),
            ),
            2 => (
                "linearea",
                rows(&mut |i| json!([format!("2025-01-0{}", i + 1), null, v(), null, null, null])),
                json!(["", "", f]),
            ),
            3 => ("gauge", vec![json!([null, v(), v()])], json!(["", f, f])),
            _ => (
                "ring",
                rows(&mut |i| json!([format!("c{i}"), v()])),
                json!(["", f]),
            ),
        };
        let mut text = json!({});
        for part in ["labels", "x", "y"] {
            if next(2) == 0 {
                let units = [0, 1, 1000, 1_000_000][next(4) as usize];
                text[part] = json!({"units": units, "decimals": next(3)});
            }
        }
        let lang = ["en", "fr", "de"][next(3) as usize];
        let input = json!({"rows": rows, "formats": given, "text": text, "lang": lang, "options": {"labelFigures": "value"}});
        all.push((case.to_string(), kind, input, 480.0, 320.0));
    }
    let Some(ts) = ts_layouts(all.clone()) else {
        eprintln!("note: node is not on the PATH; the two drawers are not compared");
        return;
    };
    for (name, kind, input, w, h) in &all {
        let want = chart_pack::layout(kind, input, *w, *h).json();
        same(&ts[name], &want, name).unwrap_or_else(|e| panic!("{e}: {input}"));
    }
}

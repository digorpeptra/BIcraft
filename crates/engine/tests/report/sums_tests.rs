//! BIcraft's own visuals add their rows up, as Power BI gives a custom visual no wider group (G117, G1180):
//! where the measure's rows do not add up to its total, the visual says so under its drawing, and says
//! nothing where they do, however the measure is written. The rows' sum is compared with what
//! `dax.evaluate` gives for the whole visual, by a query of the test's own. Synthetic data only.

use bicraft_engine::Session;
use bicraft_render::chart_pack;
use serde_json::{Value, json};

use crate::chart_pack_tests::{same, ts_layouts};

const WORDS: &str = "Sums that may not be the true total";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The measures: name, expression, format.
const MEASURES: [(&str, &str, &str); 7] = [
    ("Sales", "SUM(T[Amount])", "#,0"),
    ("Margin", "SUM(T[Amount]) - SUM(T[Cost])", "#,0.00"),
    ("Buyers", "DISTINCTCOUNT(T[Buyer])", "#,0"),
    ("Mean", "AVERAGE(T[Amount])", "#,0.00"),
    (
        "Rate",
        "DIVIDE(SUM(T[Amount]) - SUM(T[Cost]), SUM(T[Amount]))",
        "0.0%",
    ),
    ("Best", "MAX(T[Amount])", "#,0"),
    (
        "Share",
        "DIVIDE(SUM(T[Amount]), CALCULATE(SUM(T[Amount]), ALL(T)))",
        "0.0%",
    ),
];

/// A visual, the fields it groups by, the role of its measure, and one of its settings.
type Asked = (
    &'static str,
    Value,
    &'static str,
    Option<(&'static str, &'static str)>,
);

/// Each visual with the fields it groups by, the role of its measure and one of its settings.
fn visuals() -> Vec<Asked> {
    vec![
        ("waterfall", json!([["category", "T[Kind]"]]), "values", None),
        (
            "mekko",
            json!([["category", "T[Kind]"], ["series", "T[Shop]"]]),
            "value",
            None,
        ),
        (
            "sankey",
            json!([["source", "T[Kind]"], ["destination", "T[Shop]"]]),
            "weight",
            None,
        ),
        ("ring", json!([["category", "T[Kind]"]]), "value", None),
        (
            "bicraftHistogram",
            json!([["values", "T[Cost]"]]),
            "frequency",
            None,
        ),
        (
            "linearea",
            json!([["axis", "T[Day]"], ["series", "T[Shop]"]]),
            "value",
            Some(("area", "percent")),
        ),
    ]
}

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sums"}));
    let rows: Vec<Value> = (0..240)
        .map(|i| {
            let (kind, shop) = (["Bike", "Car", "Boat"][i % 3], ["North", "South"][(i / 3) % 2]);
            json!([
                kind,
                shop,
                format!("B{}", (i * 7) % 11),
                format!("2025-01-{:02}", i % 9 + 1),
                10 + (i * 13) % 37,
                4 + (i * 5) % 7
            ])
        })
        .collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "T", "columns": ["Kind", "Shop", "Buyer", {"name": "Day", "type": "date"}, {"name": "Amount", "type": "whole"}, {"name": "Cost", "type": "whole"}], "rows": rows}),
    );
    for (name, e, f) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e, "format_string": f}),
        );
    }
    run(&mut s, "report.new", json!({}));
    s
}

fn value(s: &mut Session, query: &str) -> f64 {
    let r = run(s, "dax.evaluate", json!({"query": query}));
    let row = r["results"][0]["rows"][0].as_object().unwrap();
    row.values().next().unwrap().as_f64().unwrap()
}

#[test]
fn a_visual_says_when_its_rows_do_not_add_up_to_the_total() {
    let mut s = session();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let (mut said, mut silent) = (0, 0);
    for (kind, groups, role, setting) in visuals() {
        let guid = bicraft_engine::chart_pack::find(kind).map_or(kind, |d| d.guid);
        for (name, ..) in MEASURES {
            let mut fields: Vec<Value> = groups
                .as_array()
                .unwrap()
                .iter()
                .map(|g| json!({"role": g[0], "field": g[1]}))
                .collect();
            fields.push(json!({"role": role, "field": format!("[{name}]")}));
            let v = run(
                &mut s,
                "visual.add",
                json!({"page": page, "visual_type": guid, "x": 0, "y": 0, "width": 640, "height": 360, "fields": fields}),
            )["visual"]
                .clone();
            if let Some((object, property)) = setting {
                run(
                    &mut s,
                    "visual.format",
                    json!({"page": page, "visual": v, "objects": [{"object": object, "property": "stacked", "value": true}, {"object": object, "property": property, "value": true}]}),
                );
            }
            let by: Vec<&str> = groups
                .as_array()
                .unwrap()
                .iter()
                .map(|g| g[1].as_str().unwrap())
                .collect();
            let sum = value(
                &mut s,
                &format!(
                    "EVALUATE ROW(\"x\", SUMX(SUMMARIZECOLUMNS({}, \"v\", [{name}]), [v]))",
                    by.join(", ")
                ),
            );
            let total = value(&mut s, &format!("EVALUATE ROW(\"x\", [{name}])"));
            let adds = (sum - total).abs() < 1e-6;
            let r = run(&mut s, "report.render", json!({"page": page, "text_dump": true}));
            let notes = r.to_string();
            assert_eq!(notes.contains(WORDS), !adds, "{kind} {name}: {sum} for {total}");
            *(if adds { &mut silent } else { &mut said }) += 1;
            run(&mut s, "visual.remove", json!({"page": page, "visual": v}));
        }
    }
    assert!(said >= 15 && silent >= 10, "{said} {silent}");
}

/// The layouts of the renderer and of the packaged visuals say it alike, and only when they add rows up.
#[test]
fn both_drawers_say_it_when_they_add_rows_up() {
    let two = |a: Value, b: Value| json!({"rows": [a, b], "names": ["a", "b", "c", "d", "e"], "options": {}, "notAdding": ["Rate"]});
    let day = "2025-01-03T00:00:00";
    let mut cases = vec![
        (
            "waterfall",
            "waterfall",
            two(
                json!(["x", null, null, null, 5]),
                json!(["y", null, null, null, 3]),
            ),
            true,
        ),
        (
            "mekko",
            "mekko",
            two(json!(["x", "s", 5]), json!(["y", "s", 3])),
            true,
        ),
        ("ring", "ring", two(json!(["x", 5]), json!(["y", 3])), true),
        (
            "sankey",
            "sankey",
            two(json!(["x", "s", 5]), json!(["y", "s", 3])),
            true,
        ),
        (
            "calendar_days",
            "calendar",
            two(json!([day, 5]), json!(["2025-01-04T00:00:00", 3])),
            false,
        ),
        (
            "calendar_hours",
            "calendar",
            two(json!([day, 5]), json!(["2025-01-03T09:00:00", 3])),
            true,
        ),
        (
            "map_places",
            "map",
            two(
                json!(["France", null, null, null, null, 5]),
                json!(["Spain", null, null, null, null, 3]),
            ),
            false,
        ),
        (
            "map_twice",
            "map",
            two(
                json!(["France", null, null, null, null, 5]),
                json!(["France", null, null, null, null, 3]),
            ),
            true,
        ),
        (
            "line",
            "linearea",
            two(
                json!([day, "s", 5, null, null, null]),
                json!([day, "t", 3, null, null, null]),
            ),
            false,
        ),
        (
            "line_twice",
            "linearea",
            two(
                json!([day, "s", 5, null, null, null]),
                json!([day, "s", 3, null, null, null]),
            ),
            true,
        ),
    ];
    let mut one = cases[0].2.clone();
    one["rows"].as_array_mut().unwrap().pop();
    cases.push(("one", "waterfall", one, false));
    for lang in ["en", "fr", "ja"] {
        let of: Vec<_> = cases
            .iter()
            .map(|(name, kind, input, _)| {
                let mut input = input.clone();
                input["lang"] = json!(lang);
                if *kind == "map" {
                    // (a column without a name is not in the visual: places by their name)
                    input["names"] = json!(["a", "", "", "", "", "f"]);
                }
                (*name, *kind, input, 640.0, 360.0)
            })
            .collect();
        let ts = ts_layouts(of.clone());
        for ((name, kind, input, w, h), (.., says)) in of.iter().zip(&cases) {
            let mut out = chart_pack::layout(kind, input, *w, *h).json();
            // (where the map is, which the app moves: the renderer's alone)
            out.as_object_mut().unwrap().remove("view");
            assert_eq!(out.to_string().contains("(Rate)"), *says, "{name} {lang}");
            if let Some(ts) = &ts {
                same(&ts[*name], &out, name).unwrap();
            }
        }
    }
}

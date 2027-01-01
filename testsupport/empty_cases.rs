//! Every visual in every case that leaves it little or nothing to draw: no field, a field that is
//! gone, no row, only blanks, one row, values all zero, negative or past any number, ten thousand
//! items, a refused question, objects a role hides. Each as a visual of the snapshot
//! (docs/dev/interface.md, "Data states, and why there are no values"), for the renderer's tests
//! (`crates/render/src/empty_box_tests.rs`) and
//! the HTML viewer's (`crates/view/tests/page.rs`).

use serde_json::{Value, json};

/// The ordinary visuals that show data, each with the roles of its fields: `c` a text column, `d` a
/// day, `p` a place, `n` a measure.
pub const ORDINARY: [(&str, &[(&str, char)]); 35] = [
    ("card", &[("Values", 'n')]),
    ("cardVisual", &[("Data", 'n')]),
    ("multiRowCard", &[("Values", 'c'), ("Values", 'n')]),
    ("clusteredColumnChart", &[("Category", 'c'), ("Y", 'n')]),
    ("columnChart", &[("Category", 'c'), ("Y", 'n')]),
    (
        "hundredPercentStackedColumnChart",
        &[("Category", 'c'), ("Y", 'n')],
    ),
    ("clusteredBarChart", &[("Category", 'c'), ("Y", 'n')]),
    ("barChart", &[("Category", 'c'), ("Y", 'n')]),
    ("hundredPercentStackedBarChart", &[("Category", 'c'), ("Y", 'n')]),
    ("lineChart", &[("Category", 'c'), ("Y", 'n')]),
    ("areaChart", &[("Category", 'c'), ("Y", 'n')]),
    ("stackedAreaChart", &[("Category", 'c'), ("Y", 'n')]),
    ("hundredPercentStackedAreaChart", &[("Category", 'c'), ("Y", 'n')]),
    (
        "lineClusteredColumnComboChart",
        &[("Category", 'c'), ("Y", 'n'), ("Y2", 'n')],
    ),
    (
        "lineStackedColumnComboChart",
        &[("Category", 'c'), ("Y", 'n'), ("Y2", 'n')],
    ),
    ("ribbonChart", &[("Category", 'c'), ("Y", 'n')]),
    ("waterfallChart", &[("Category", 'c'), ("Y", 'n')]),
    ("funnel", &[("Category", 'c'), ("Y", 'n')]),
    ("scatterChart", &[("Category", 'c'), ("X", 'n'), ("Y", 'n')]),
    ("pieChart", &[("Category", 'c'), ("Y", 'n')]),
    ("donutChart", &[("Category", 'c'), ("Y", 'n')]),
    ("treemap", &[("Group", 'c'), ("Values", 'n')]),
    ("gauge", &[("Y", 'n')]),
    ("kpi", &[("Indicator", 'n'), ("TrendLine", 'c')]),
    ("tableEx", &[("Values", 'c'), ("Values", 'n')]),
    ("pivotTable", &[("Rows", 'c'), ("Values", 'n')]),
    ("slicer", &[("Values", 'c')]),
    ("listSlicer", &[("Values", 'c')]),
    ("advancedSlicerVisual", &[("Values", 'c')]),
    ("map", &[("Category", 'p'), ("Size", 'n')]),
    ("filledMap", &[("Category", 'p'), ("Size", 'n')]),
    ("azureMap", &[("Category", 'p'), ("Size", 'n')]),
    ("shapeMap", &[("Category", 'p'), ("Value", 'n')]),
    ("decompositionTreeVisual", &[("Analyze", 'n'), ("ExplainBy", 'c')]),
    (
        "ganttChart",
        &[("Task", 'c'), ("StartDate", 'd'), ("Duration", 'n')],
    ),
];

/// BIcraft's own nineteen, as [`ORDINARY`].
pub const OWN: [(&str, &[(&str, char)]); 19] = [
    (
        "org",
        &[("id", 'c'), ("parent", '-'), ("label", 'c'), ("value", 'n')],
    ),
    ("venn", &[("item", 'c'), ("set", 'c')]),
    ("mekko", &[("category", 'c'), ("series", 'c'), ("value", 'n')]),
    ("calendar", &[("date", 'd'), ("value", 'n')]),
    (
        "sankey",
        &[("source", 'c'), ("destination", 'p'), ("weight", 'n')],
    ),
    ("scatter", &[("details", 'c'), ("x", 'n'), ("y", 'n')]),
    ("linearea", &[("axis", 'c'), ("value", 'n')]),
    ("waterfall", &[("category", 'c'), ("values", 'n')]),
    ("gauge", &[("value", 'n')]),
    ("card", &[("category", 'c'), ("values", 'n')]),
    ("slicer", &[("field", 'c')]),
    ("matrix", &[("Rows", 'c'), ("Values", 'n')]),
    ("map", &[("location", 'p'), ("value", 'n')]),
    ("ring", &[("category", 'c'), ("value", 'n')]),
    ("histogram", &[("values", 'n')]),
    ("bullet", &[("category", 'c'), ("value", 'n')]),
    ("dumbbell", &[("category", 'c'), ("start", 'n'), ("end", 'n')]),
    ("box_plot", &[("category", 'c'), ("value", 'n')]),
    ("spec", &[("category", 'c'), ("values", 'n')]),
];

pub const CASES: [&str; 12] = [
    "no field",
    "field gone",
    "refused",
    "in error",
    "hidden by a role",
    "no row",
    "only blanks",
    "one row",
    "all zero",
    "all negative",
    "infinite",
    "ten thousand",
];

const BVIS: [&str; 4] = ["histogram", "bullet", "dumbbell", "box_plot"];

fn cell(what: char, case: &str, i: usize) -> Value {
    let places = ["France", "Spain", "Italy", "Germany", "Portugal"];
    let v = 40 + (i * 37) % 61;
    match (what, case) {
        ('c', _) => json!(format!("Item {i}")),
        ('p', _) => json!(places[i % places.len()]),
        ('d', _) => json!(format!(
            "{:04}-{:02}-{:02}",
            2000 + i / 336,
            1 + i / 28 % 12,
            1 + i % 28
        )),
        ('n', "only blanks") => Value::Null,
        // (as the engine names one)
        ('n', "infinite") => json!(if i.is_multiple_of(2) {
            "Infinity"
        } else {
            "-Infinity"
        }),
        ('n', "all zero") => json!(0),
        ('n', "all negative") => json!(-(v as i64)),
        ('n', _) => json!(v),
        _ => Value::Null,
    }
}

/// Visual `ty` of [`ORDINARY`], or of [`OWN`] when `own`, in case `case`, `w` × `h` px with a title.
pub fn visual(ty: &str, own: bool, case: &str, w: f64, h: f64) -> Value {
    let list: &[(&str, &[(&str, char)])] = if own { &OWN } else { &ORDINARY };
    let roles = list.iter().find(|(t, _)| *t == ty).expect("a known visual").1;
    let kind = |what: char| if what == 'n' { "measure" } else { "column" };
    let mut v = json!({"name": "v", "type": ty, "x": 0, "y": 0, "width": w, "height": h, "title": "Heading"});
    if own {
        v["type"] = json!(format!("bicraft-{ty}"));
        if ty == "spec" {
            v["spec"] = json!({"version": 1, "marks": [{"type": "bar", "y": "value"}]});
        } else if BVIS.contains(&ty) {
            v["bicraft_visual"] = json!({"kind": ty, "options": {}});
        } else {
            v["chart_pack"] = json!({"kind": ty, "options": {}});
        }
    }
    let named: Vec<Value> = roles
        .iter()
        .enumerate()
        .map(|(i, (role, what))| {
            json!({"role": role, "name": format!("F{i}"), "table": "T", "kind": kind(*what)})
        })
        .collect();
    v["fields"] = if matches!(case, "no field" | "hidden by a role") {
        json!([])
    } else {
        json!(named)
    };
    let gone = "column T[F0] does not exist";
    v["data"] = match case {
        "no field" => Value::Null,
        "field gone" => json!({"status": "error", "reason": gone}),
        "refused" => json!({"status": "unsupported", "reason": "the source refused the question"}),
        "in error" => json!({"status": "error", "reason": "F1 has an error",
            "error": {"kind": "measure", "name": "F1", "why": "cannot convert a text to a number"}}),
        // (what a server gives of a visual whose fields a role hides: its place, and the error)
        "hidden by a role" => {
            json!({"status": "error", "reason": "View as: cannot find a field this visual uses"})
        }
        _ => {
            let n = match case {
                "no row" => 0,
                "one row" => 1,
                "ten thousand" => 10_000,
                _ => 5,
            };
            let columns: Vec<Value> = roles
                .iter()
                .enumerate()
                .map(|(i, (role, what))| {
                    let ty = match what {
                        'n' => "double",
                        'd' => "dateTime",
                        _ => "string",
                    };
                    json!({"name": format!("F{i}"), "role": role, "kind": kind(*what), "data_type": ty})
                })
                .collect();
            let grouped = roles.iter().any(|(_, what)| *what != 'n');
            // measures alone have one row
            let n = if grouped || ty == "histogram" { n } else { n.min(1) };
            let row = |i| {
                roles
                    .iter()
                    .map(|(_, what)| cell(*what, case, i))
                    .collect::<Value>()
            };
            json!({"status": "ok", "columns": columns, "rows": (0..n).map(row).collect::<Vec<_>>(), "total_rows": n})
        }
    };
    v
}

//! BIcraft's nineteen own visuals at twelve sizes, from 120 x 80 to a whole page, over the data
//! that makes room scarce: 1, 3, 30 and 300 items, short names and very long ones, negative values
//! and blanks. The renderer's tests check what is drawn; the engine's, that the packaged TypeScript
//! draws the same.

use serde_json::{Value, json};

/// Every kind: the chart pack's, the table pack's, the statistical ones and the Spec visual.
pub const KINDS: [&str; 19] = [
    "org",
    "venn",
    "mekko",
    "calendar",
    "sankey",
    "scatter",
    "linearea",
    "waterfall",
    "gauge",
    "card",
    "slicer",
    "matrix",
    "map",
    "ring",
    "histogram",
    "bullet",
    "dumbbell",
    "box_plot",
    "spec",
];
/// Those laid out by `bicraft_render::bvis`.
pub const BVIS: [&str; 4] = ["histogram", "bullet", "dumbbell", "box_plot"];

pub const SIZES: [[f64; 2]; 12] = [
    [120.0, 80.0],
    [160.0, 100.0],
    [200.0, 120.0],
    [420.0, 90.0],
    [640.0, 120.0],
    [120.0, 300.0],
    [240.0, 160.0],
    [300.0, 200.0],
    [440.0, 230.0],
    [640.0, 360.0],
    [900.0, 520.0],
    [1280.0, 720.0],
];
/// Under the smallest: what the title and the margins leave of 120 x 80 and of 160 x 120 pixels
/// (G1065), and less.
pub const TINY: [[f64; 2]; 8] = [
    // what a title and a subtitle on several lines leave
    [150.0, 10.0],
    [150.0, 12.0],
    [87.0, 48.0],
    [115.0, 47.0],
    [110.0, 52.0],
    [60.0, 40.0],
    [36.0, 24.0],
    [200.0, 20.0],
];
pub const COUNTS: [usize; 4] = [1, 3, 30, 300];

/// The other ways a kind is drawn, each as the options (and the texts, `text`) that ask for it: its
/// other orientation or style, and its axis titles.
pub fn modes(kind: &str) -> Vec<(&'static str, Value)> {
    let titles = json!({"xTitle": {"show": true}, "yTitle": {"show": true}});
    let mut l = match kind {
        "org" => vec![("left to right", json!({"leftToRight": true}))],
        "venn" => vec![("bold", json!({"stylePreset": "bold"}))],
        "mekko" => vec![("width axis", json!({"widthAxis": true, "text": titles}))],
        "calendar" => vec![
            ("months", json!({"monthsOnly": true, "legendPosition": "Top"})),
            (
                "days written",
                json!({"weeksOnly": true, "text": {"labels": {"show": true}}}),
            ),
        ],
        "sankey" => vec![("bold", json!({"stylePreset": "bold"}))],
        "map" => vec![
            ("flows", json!({"mapStyle": "flows"})),
            ("areas", json!({"mapStyle": "areas"})),
            ("density", json!({"mapStyle": "density"})),
        ],
        "ring" => vec![
            (
                "pie",
                json!({"innerRadius": 0, "labelPlace": "inside", "sort": "data"}),
            ),
            ("legend", json!({"labelPlace": "legend", "corner": 100, "gap": 6})),
            (
                "values",
                json!({"labelFigures": "both", "maxParts": 24, "middleFigure": "largest"}),
            ),
        ],
        "scatter" => vec![
            (
                "marginals",
                json!({"marginals": "histogram", "trendLine": true, "quadrants": true}),
            ),
            ("legend below", json!({"legendPosition": "Bottom"})),
            (
                "named quadrants",
                json!({"quadrants": true, "trendLine": true, "labelTopRight": "Dear and profitable", "labelBottomLeft": "To look at again"}),
            ),
            (
                "density",
                json!({"density": "on", "quadrants": true, "trendLine": true}),
            ),
        ],
        "linearea" => vec![
            ("stacked", json!({"area": true, "stacked": true, "text": titles})),
            ("legend", json!({"endLabels": false, "labelMode": "all"})),
            (
                "one in colour",
                json!({"story": true, "note1At": "Item 0", "note1Text": "The new catalogue was sent to every customer"}),
            ),
            (
                "threshold",
                json!({"threshold": true, "thresholdValue": 60, "labelMode": "minmax", "markers": true}),
            ),
        ],
        "card" => vec![
            ("ranking", json!({"rankShow": true})),
            (
                "bold ranking",
                json!({"rankShow": true, "rankOrder": "lowest", "stylePreset": "bold"}),
            ),
        ],
        "waterfall" => vec![
            ("lying", json!({"orientation": "horizontal", "text": titles})),
            ("titles", json!({"text": titles})),
            (
                "statement",
                json!({"orientation": "statement", "labelMode": "both"}),
            ),
            (
                "two figures",
                json!({"orientation": "vertical", "labelMode": "both"}),
            ),
        ],
        "gauge" => vec![
            ("usual range", json!({"gaugeStyle": "zone"})),
            ("kpi", json!({"gaugeStyle": "kpi"})),
            ("bar", json!({"gaugeStyle": "bullet"})),
        ],
        "matrix" => vec![("bars", json!({"barsShow": true, "lineShow": true}))],
        "histogram" => vec![(
            "titles",
            json!({"text": titles, "bins": {"density": true, "curve": true}}),
        )],
        "bullet" => vec![
            ("upright", json!({"style": {"vertical": true}, "text": titles})),
            ("titles", json!({"text": titles})),
        ],
        "dumbbell" => vec![
            ("slope", json!({"style": {"slope": true}})),
            ("titles", json!({"text": titles})),
        ],
        "box_plot" => vec![
            ("lying", json!({"box": {"horizontal": true}, "text": titles})),
            (
                "violin",
                json!({"box": {"violin": true}, "text": {"labels": {"show": true}}}),
            ),
        ],
        _ => Vec::new(),
    };
    if !matches!(kind, "card" | "slicer" | "matrix" | "spec") {
        let minimal = if BVIS.contains(&kind) {
            json!({"style": {"preset": "minimal"}})
        } else {
            json!({"stylePreset": "minimal"})
        };
        l.push(("minimal", minimal));
    }
    l
}

/// Adds the options of a mode ([`modes`]) to an input ([`input`]).
pub fn with_mode(kind: &str, input: &mut Value, mode: &Value) {
    let bvis = BVIS.contains(&kind);
    for (k, v) in mode.as_object().into_iter().flatten() {
        match (k.as_str(), bvis) {
            ("text", true) => input["opts"]["$text"] = v.clone(),
            ("text", false) => input["text"] = v.clone(),
            (k, true) => {
                for (p, x) in v.as_object().into_iter().flatten() {
                    input["opts"][k][p.as_str()] = x.clone();
                }
            }
            (k, false) => input["options"][k] = v.clone(),
        }
    }
}

/// Those whose items without room scroll.
pub const SCROLLED: [&str; 4] = ["bullet", "dumbbell", "box_plot", "gauge"];

/// Scrolls an input ([`input`]) of a kind of [`SCROLLED`] to its item `first`.
pub fn scroll_to(kind: &str, input: &mut Value, first: usize) {
    if BVIS.contains(&kind) {
        input["opts"]["$first"] = json!(first);
    } else {
        input["$first"] = json!(first);
    }
}

/// The data of a case: how many items, very long names, negative values and blanks (else all
/// values are above zero).
#[derive(Clone, Copy, Debug)]
pub struct Data {
    pub items: usize,
    pub long: bool,
    pub mixed: bool,
}

const LONG: &str = "Regional distribution and after-sales service center of the north-western area";

impl Data {
    pub fn all() -> Vec<Data> {
        let mut l = Vec::new();
        for items in COUNTS {
            for (long, mixed) in [(false, false), (true, false), (false, true)] {
                l.push(Data { items, long, mixed });
            }
        }
        l
    }

    /// The name of item `i`; its number comes first, so that a cut name still tells it.
    fn name(&self, i: usize) -> Value {
        json!(if self.long {
            format!("{i} {LONG}")
        } else {
            format!("Item {i}")
        })
    }

    fn value(&self, i: usize) -> Value {
        let v = 40 + (i * 37) % 61;
        match (self.mixed, i % 5) {
            (true, 1) => json!(-(v as f64) / 2.0),
            (true, 2) => Value::Null,
            _ => json!(v),
        }
    }

    fn series(&self, i: usize) -> Value {
        let l = ["North", "South", "West"];
        json!(if self.long {
            format!("{} {LONG}", l[i % 3])
        } else {
            l[i % 3].to_string()
        })
    }

    pub fn label(&self) -> String {
        format!(
            "{}{}{}",
            self.items,
            if self.long { " long" } else { "" },
            if self.mixed { " mixed" } else { "" }
        )
    }
}

fn day(z: usize) -> Value {
    json!(format!(
        "{:04}-{:02}-{:02}",
        2023 + z / 336,
        1 + z / 28 % 12,
        1 + z % 28
    ))
}

fn column(role: &str, name: &str, values: Vec<Value>) -> Value {
    json!({"role": role, "name": name, "values": values})
}

/// The input of `kind` over `d`: the layout's own for the packs, `{data, opts}` for the
/// statistical visuals, `{data, spec}` for the Spec visual. `night`: over a dark page; `rtl`: read
/// from right to left.
pub fn input(kind: &str, d: Data, night: bool, rtl: bool) -> Value {
    let n = d.items;
    let rows = |f: &dyn Fn(usize) -> Value| -> Value { (0..n).map(f).collect() };
    let list = |f: &dyn Fn(usize) -> Value| -> Vec<Value> { (0..n).map(f).collect() };
    let theme = json!({"colors": [], "background": if night { "#1B1A19" } else { "#FFFFFF" }});
    let direction = if rtl { "rtl" } else { "ltr" };
    if BVIS.contains(&kind) {
        let columns = match kind {
            "histogram" => vec![column("values", "Amount", list(&|i| d.value(i)))],
            "bullet" => vec![
                column("category", "Item", list(&|i| d.name(i))),
                column("value", "Amount", list(&|i| d.value(i))),
                column("target", "Goal", list(&|i| json!(60 + i % 9))),
            ],
            "dumbbell" => vec![
                column("category", "Item", list(&|i| d.name(i))),
                column("start", "Last year", list(&|i| d.value(i))),
                column("end", "This year", list(&|i| d.value(i + 3))),
            ],
            _ => vec![
                column("category", "Item", (0..n * 6).map(|i| d.name(i / 6)).collect()),
                column("value", "Amount", (0..n * 6).map(|i| d.value(i * 7)).collect()),
            ],
        };
        return json!({"data": {"columns": columns},
                      "opts": {"$theme": theme, "style": {"direction": direction}, "labels": {"show": true}}});
    }
    if kind == "spec" {
        return json!({"spec": {"version": 1, "style": {"direction": direction},
                               "marks": [{"type": "bar", "y": "value", "label": "value"}]},
                      "data": {"categories": list(&|i| d.name(i)), "values": [list(&|i| d.value(i))],
                               "names": ["Amount"]},
                      "theme": theme});
    }
    let mut v = match kind {
        "org" => json!({"rows": rows(&|i| {
            let parent = if i == 0 { Value::Null } else { json!(((i - 1) / 3).to_string()) };
            json!([i.to_string(), parent, d.name(i), d.value(i)])
        }), "names": ["Id", "Parent", "Item", "Amount"]}),
        "venn" => {
            json!({"rows": (0..n * 2).map(|i| json!([d.name(i / 2), d.series((i / 2 % 7) * (i % 2) + i / 2)]))
                             .collect::<Vec<_>>(), "names": ["Item", "Region"]})
        }
        "mekko" => json!({"rows": rows(&|i| json!([d.name(i), d.series(i), d.value(i)])),
                          "names": ["Item", "Region", "Amount"]}),
        "sankey" => json!({"rows": rows(&|i| json!([d.name(i), d.series(i), d.value(i)])),
                           "names": ["Item", "Region", "Amount"]}),
        "map" => {
            let places = [
                "France",
                "Japan",
                "United States",
                "Chile",
                "Kenya",
                "Fiji",
                "Norway",
                "Texas",
                "Bretagne",
                "Lyon",
                "Sydney",
            ];
            json!({"rows": rows(&|i| {
                let from = if d.long && i % 3 == 1 { d.name(i) } else { json!(places[i % places.len()]) };
                json!([from, null, null, places[(i * 7 + 3) % places.len()], d.series(i), d.value(i)])
            }), "names": ["Item", "", "", "To", "Region", "Amount"]})
        }
        "ring" => json!({"rows": rows(&|i| json!([d.name(i), d.value(i)])), "names": ["Item", "Amount"],
                         "formats": ["", "#,0"]}),
        "calendar" => json!({"rows": rows(&|i| json!([day(i), d.value(i)])), "names": ["Day", "Amount"]}),
        "scatter" => json!({"rows": rows(&|i| json!([d.name(i), d.series(i), i, d.value(i), null])),
                            "names": ["Item", "Region", "Rank", "Amount", ""], "options": {"labelMode": "top"}}),
        "linearea" => json!({"rows": rows(&|i| json!([d.name(i / 3), d.series(i), d.value(i), null])),
                             "names": ["Item", "Region", "Amount", ""]}),
        "waterfall" => json!({"rows": rows(&|i| json!([d.name(i), null, null, null, d.value(i)])),
                              "names": ["Amount"], "categoryName": "Item"}),
        "gauge" => {
            json!({"rows": rows(&|i| json!([null, d.value(i), 70, 0, 100, 50, 80, null, 45, d.name(i)])),
                          "names": ["", "Amount", "Goal", "", "", "", "", "", "Last year", "Item"]})
        }
        "card" => json!({"rows": rows(&|i| json!([d.name(i), d.value(i)])), "categoryName": "Item",
                         "names": ["Amount"], "formats": ["", "#,0"],
                         "previous": list(&|i| d.value(i * 3 + 2))}),
        "slicer" => json!({"rows": rows(&|i| json!([d.name(i)])), "names": ["Item"]}),
        _ => json!({"body": rows(&|i| json!({"depth": 0, "label": d.name(i), "state": "", "total": false,
                                             "cells": [d.value(i), d.value(i + 1)]})),
                    "cols": [{"path": ["Last year"], "ids": [0], "v": 0}, {"path": ["This year"], "ids": [1], "v": 0}],
                    "names": ["Amount"], "formats": ["#,0"], "rowName": "Item"}),
    };
    v["options"]["styleDirection"] = json!(direction);
    v["theme"] = theme;
    v
}

//! `oracle-gen charts`: the chart observations of 2026-12-13 (G146, G106, G71): column charts
//! with both axes hidden at several sizes, sparklines (more than 52 points, a text X axis, column
//! sparklines, a calculation group over the points or the whole sparkline) and visual
//! calculations that fail in one cell, in every cell, or on a chart with a legend.
//! Role: create report (oracle)
//!
//! `cargo xtask oracle-gen charts OUT.pbix CMDS.json LAYOUT.json`, then
//! `bicraft-cli run --file CMDS.json` writes OUT.pbix (pages Bare, Spark, CalcGroup, Checks, Calcs).
//! What Desktop drew is in docs/dev/render.md ("Bar width and category gap"), docs/formats/sparklines.md and
//! docs/formats/visual-calculations.md.

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, stable_name, write_json};

/// `2025-01-01` plus `i` days, as ISO text.
fn day(i: i64) -> String {
    use bicraft_locale::calendar::{civil_from_days, days_from_civil};
    let (y, m, d) = civil_from_days(days_from_civil(2025, 1, 1) + i);
    format!("{y}-{m:02}-{d:02}")
}

/// The zigzag every sparkline row draws: 10 on even days, 50 on odd ones.
fn zig(i: i64) -> i64 {
    if i % 2 == 1 { 50 } else { 10 }
}

fn tables() -> Vec<(&'static str, String, Value)> {
    let bars = "Region,Value\nA,40\nB,60\nC,100\nD,80\nE,20\n".to_string();
    // Long: 60 days, the first point the highest, the last the lowest; Short: days 21 to 30
    let mut spark = vec!["Name,Day,Amount".to_string()];
    for i in 0..60 {
        let v = match i {
            0 => 200,
            59 => -100,
            _ => zig(i) + i,
        };
        spark.push(format!("Long,{},{v}", day(i)));
    }
    for i in 20..30 {
        spark.push(format!("Short,{},{}", day(i), zig(i)));
    }
    let mut letters = vec!["Name,Letter,Amount".to_string()];
    for (l, v) in "abcdefgh".chars().zip([10, 50, 20, 60, 30, 70, 40, 80]) {
        letters.push(format!("Full,{l},{v}"));
    }
    for (l, v) in "cde".chars().zip([10, 50, 20]) {
        letters.push(format!("Mid,{l},{v}"));
    }
    let mut steps = vec!["Name,Day,Amount".to_string()];
    for (n, plus) in [("P", 0), ("Q", 5)] {
        for i in 0..20 {
            steps.push(format!("{n},{},{}", day(i), zig(i) + plus));
        }
    }
    // Many: 100 days, to check how Desktop samples past 52 points
    let mut many = vec!["Name,Day,Amount".to_string()];
    for i in 0..100 {
        many.push(format!("Many,{},{}", day(i), zig(i) + i));
    }
    let calc = "Region,Category,Value\nA,X,10\nA,Y,15\nB,X,20\nB,Y,25\nC,X,30\nC,Y,35\nD,X,40\nD,Y,45\n";
    let date = json!({"Day": "dateTime", "Amount": "double"});
    vec![
        ("Bars", bars, json!({"Value": "double"})),
        ("Spark", spark.join("\n") + "\n", date.clone()),
        ("Letters", letters.join("\n") + "\n", json!({"Amount": "double"})),
        ("Steps", steps.join("\n") + "\n", date),
        (
            "Many",
            many.join("\n") + "\n",
            json!({"Day": "dateTime", "Amount": "double"}),
        ),
        ("Calc", calc.to_string(), json!({"Value": "double"})),
    ]
}

/// The bare column charts' sizes (width, height): the 92 × 40 visual of the templates first.
pub const BARE: [(i64, i64); 6] = [(92, 40), (140, 40), (184, 80), (200, 150), (300, 200), (92, 60)];

struct Gen {
    c: Cmds,
    layout: Vec<Value>,
    pages: Vec<&'static str>,
}

impl Gen {
    fn page(&mut self, name: &'static str) {
        self.c.c(
            "page.add",
            json!({"display_name": name, "width": 1280, "height": 720, "key": name}),
        );
        self.pages.push(name);
    }

    /// Adds a visual keyed `key` at `(x, y, width, height)` on the last page and returns its name.
    fn visual(&mut self, key: &str, t: &str, r: (i64, i64, i64, i64), f: &[(&str, &str)]) -> String {
        let (x, y, w, h) = r;
        let page = self.pages.last().copied().unwrap_or_default();
        self.c.c(
            "visual.add",
            json!({"page": page, "visual_type": t, "x": x, "y": y, "width": w, "height": h,
                   "fields": fields(f), "key": key}),
        );
        self.layout
            .push(json!({"page": self.pages.len(), "page_name": page, "key": key,
            "type": t, "x": x, "y": y, "width": w, "height": h}));
        stable_name(&format!("{}/{key}", stable_name(page)))
    }

    fn on(&mut self, cmd: &str, visual: &str, params: Value) {
        let page = self.pages.last().copied().unwrap_or_default();
        let mut p = json!({"page": page, "visual": visual});
        if let (Some(o), Value::Object(more)) = (p.as_object_mut(), params) {
            o.extend(more);
        }
        self.c.c(cmd, p);
    }
}

pub fn run(out: &str, cmds_path: &Path, layout_path: &Path) -> Result<(), String> {
    let mut g = Gen {
        c: Cmds::default(),
        layout: Vec::new(),
        pages: Vec::new(),
    };
    g.c.c("model.new", json!({"name": "Charts"}));
    for (name, csv, types) in tables() {
        g.c.c("table.import", json!({"name": name, "csv": csv, "types": types}));
    }
    for (t, n, e) in [
        ("Bars", "Bar Total", "SUM(Bars[Value])"),
        ("Spark", "Spark Total", "SUM(Spark[Amount])"),
        ("Letters", "Letter Total", "SUM(Letters[Amount])"),
        ("Steps", "Step Total", "SUM(Steps[Amount])"),
        ("Calc", "Calc Total", "SUM(Calc[Value])"),
        ("Many", "Many Total", "SUM(Many[Amount])"),
    ] {
        g.c.c(
            "measure.add",
            json!({"table": t, "name": n, "expression": e, "format_string": "0"}),
        );
    }
    // a point after 10 January is ten times its measure: per point, the sparkline steps up there;
    // over the whole sparkline, the row's last day decides for every point
    g.c.c("calculation_group.add", json!({"name": "CG"}));
    g.c.c(
        "calculation_item.add",
        json!({"group": "CG", "name": "Late x10", "expression":
            "IF(MAX(Steps[Day]) > DATE(2025, 1, 10), SELECTEDMEASURE() * 10, SELECTEDMEASURE())"}),
    );
    g.c.c("report.new", json!({}));
    // page 1 (Desktop's first page) only says what the report is for
    g.c.c("page.rename", json!({"page": "Page 1", "display_name": "About"}));

    // column charts with both axes and the title hidden
    g.page("Bare");
    let mut x = 20;
    for (k, (w, h)) in BARE.iter().enumerate() {
        let v = g.visual(
            &format!("bare{k}"),
            "clusteredColumnChart",
            (x, 40, *w, *h),
            &[("Category", "Bars[Region]"), ("Y", "Bars[Bar Total]")],
        );
        g.on(
            "visual.format",
            &v,
            json!({"x_axis": false, "y_axis": false,
            "objects": [{"object": "title", "property": "show", "value": false}]}),
        );
        x += w + 30;
    }

    // sparklines: more than 52 points and a short row on a date axis; a text axis; columns
    g.page("Spark");
    for (key, x, y, t, chart) in [
        ("sl_date_line", 20, 20, "Spark", "line"),
        ("sl_date_col", 360, 20, "Spark", "column"),
        ("sl_text_line", 20, 220, "Letters", "line"),
        ("sl_text_col", 360, 220, "Letters", "column"),
    ] {
        let (m, xf) = if t == "Spark" {
            ("Spark[Spark Total]", "Spark[Day]")
        } else {
            ("Letters[Letter Total]", "Letters[Letter]")
        };
        let name = format!("{t}[Name]");
        let v = g.visual(
            key,
            "tableEx",
            (x, y, 300, 150),
            &[("Values", &name), ("Values", m)],
        );
        let mut p = json!({"y": m, "x": xf, "chart_type": chart});
        if chart == "line" {
            p["markers"] = json!(["all"]);
        }
        g.on("visual.add_sparkline", &v, p);
    }

    // a calculation group over the points, over the whole sparkline, and with no choice written
    g.page("CalcGroup");
    for (key, x, y, mode) in [
        ("cg_point", 20, 20, json!("point")),
        ("cg_spark", 360, 20, json!("sparkline")),
        ("cg_none", 700, 20, Value::Null),
    ] {
        let v = g.visual(
            key,
            "tableEx",
            (x, y, 300, 150),
            &[("Values", "Steps[Name]"), ("Values", "Steps[Step Total]")],
        );
        g.on(
            "visual.add_sparkline",
            &v,
            json!({"y": "Steps[Step Total]", "x": "Steps[Day]",
            "markers": ["all"], "apply_calculation_group_to": mode}),
        );
    }
    let page = g.pages.last().copied().unwrap_or_default();
    g.c.c(
        "page.filter",
        json!({"page": page, "field": "CG[Name]", "in": ["Late x10"]}),
    );

    // the same whole-sparkline choice with no calculation item selected; 100 points
    g.page("Checks");
    for (key, x, y, t, mode) in [
        ("ck_spark", 20, 20, "Steps", json!("sparkline")),
        ("ck_many", 360, 20, "Many", json!("point")),
    ] {
        let (name, m, xf) = (
            format!("{t}[Name]"),
            format!("{t}[{} Total]", if t == "Steps" { "Step" } else { t }),
            format!("{t}[Day]"),
        );
        let v = g.visual(
            key,
            "tableEx",
            (x, y, 300, 150),
            &[("Values", &name), ("Values", &m)],
        );
        g.on(
            "visual.add_sparkline",
            &v,
            json!({"y": m, "x": xf, "markers": ["all"], "apply_calculation_group_to": mode}),
        );
    }

    // visual calculations: an error in one cell, in every cell, on a chart; a legend and a value
    g.page("Calcs");
    let one = r#"IF([Region] = "C", ERROR("x"), [Calc Total])"#;
    for (key, x, y, t, expr, legend) in [
        ("vc_ok", 20, 20, "tableEx", "RUNNINGSUM([Calc Total])", false),
        ("vc_one", 320, 20, "tableEx", one, false),
        ("vc_all", 620, 20, "tableEx", r#"ERROR("x")"#, false),
        ("vc_chart_one", 920, 20, "clusteredColumnChart", one, false),
        (
            "vc_legend",
            20,
            260,
            "clusteredColumnChart",
            "RUNNINGSUM([Calc Total])",
            true,
        ),
        (
            "vc_legend_ok",
            320,
            260,
            "clusteredColumnChart",
            "RUNNINGSUM([Calc Total])",
            false,
        ),
        (
            "vc_div",
            620,
            260,
            "tableEx",
            r#"DIVIDE([Calc Total], IF([Region] = "C", 0, 1))"#,
            false,
        ),
    ] {
        let mut f = if t == "tableEx" {
            vec![("Values", "Calc[Region]"), ("Values", "Calc[Calc Total]")]
        } else {
            vec![("Category", "Calc[Region]"), ("Y", "Calc[Calc Total]")]
        };
        if legend {
            f.push(("Series", "Calc[Category]"));
        }
        let v = g.visual(key, t, (x, y, 280, 200), &f);
        g.on(
            "visual.calculation.add",
            &v,
            json!({"expression": expr, "name": "VC", "force": true}),
        );
    }
    g.c.c("file.save_as", json!({"path": out, "overwrite": true}));
    write_json(cmds_path, &g.c.value(), 1)?;
    write_json(layout_path, &Value::Array(g.layout), 1)
}

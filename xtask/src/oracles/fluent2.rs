//! `oracle-gen fluent2`: the report Desktop draws in its new-report base theme (G146): a report
//! naming `Fluent2-CY26SU11` without the theme's file, with a column chart, a line chart, a
//! column chart with a legend of eight series, a card, a table, a slicer and a text box.
//! Role: create report (oracle)
//!
//! `cargo xtask oracle-gen fluent2 OUT.pbix CMDS.json LAYOUT.json`, then
//! `bicraft-cli run --file CMDS.json` writes OUT.pbix (page Fluent). What Desktop drew is in
//! docs/dev/render.md ("Fluent 2 base theme").

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, write_json};

/// `Reg`: Group, Region, Value.
const REG: &str = "Group,Region,Value\nG1,A,40\nG1,B,60\nG1,C,100\nG2,D,80\nG2,E,20\n";

/// `Mon`: month names sorted by their number.
const MON: &str = "Month,MonthNo,Value\nJan,1,10\nFeb,2,30\nMar,3,20\nApr,4,50\nMay,5,40\nJun,6,60\n";

/// `Pal`: one value per series of an eight-series legend, to read the first eight data colours.
const PAL: &str =
    "Bar,Series,Value\nX,S1,10\nX,S2,20\nX,S3,30\nX,S4,40\nX,S5,50\nX,S6,60\nX,S7,70\nX,S8,80\n";

/// A visual to place: key, visual type, (x, y, width, height), its (role, field) pairs.
type Visual = (
    &'static str,
    &'static str,
    (i64, i64, i64, i64),
    &'static [(&'static str, &'static str)],
);

pub fn run(out: &str, cmds_path: &Path, layout_path: &Path) -> Result<(), String> {
    let mut c = Cmds::default();
    let mut layout = Vec::new();
    c.c("model.new", json!({"name": "Fluent"}));
    for (name, csv, types) in [
        ("Reg", REG, json!({"Value": "double"})),
        ("Mon", MON, json!({"MonthNo": "int64", "Value": "double"})),
        ("Pal", PAL, json!({"Value": "double"})),
    ] {
        c.c("table.import", json!({"name": name, "csv": csv, "types": types}));
    }
    c.c(
        "column.set",
        json!({"table": "Mon", "name": "Month", "sort_by_column": "MonthNo"}),
    );
    for (t, n, e) in [
        ("Reg", "Total", "SUM(Reg[Value])"),
        ("Mon", "MTotal", "SUM(Mon[Value])"),
        ("Pal", "PTotal", "SUM(Pal[Value])"),
    ] {
        c.c(
            "measure.add",
            json!({"table": t, "name": n, "expression": e, "format_string": "0"}),
        );
    }
    // report.new names Desktop's new-report base theme without its file
    c.c("report.new", json!({}));
    let page = "Fluent";
    c.c("page.rename", json!({"page": "Page 1", "display_name": page}));
    let visuals: [Visual; 7] = [
        (
            "col",
            "clusteredColumnChart",
            (20, 20, 400, 280),
            &[("Category", "Reg[Region]"), ("Y", "[Total]")],
        ),
        (
            "line",
            "lineChart",
            (440, 20, 400, 280),
            &[("Category", "Mon[Month]"), ("Y", "[MTotal]")],
        ),
        ("card", "card", (860, 20, 200, 120), &[("Values", "[Total]")]),
        (
            "pal",
            "clusteredColumnChart",
            (860, 160, 400, 280),
            &[
                ("Category", "Pal[Bar]"),
                ("Series", "Pal[Series]"),
                ("Y", "[PTotal]"),
            ],
        ),
        (
            "table",
            "tableEx",
            (20, 320, 400, 240),
            &[("Values", "Reg[Region]"), ("Values", "[Total]")],
        ),
        (
            "slicer",
            "slicer",
            (440, 320, 200, 240),
            &[("Values", "Reg[Group]")],
        ),
        ("text", "textbox", (660, 460, 300, 100), &[]),
    ];
    for (key, t, (x, y, w, h), f) in visuals {
        if t == "textbox" {
            c.c(
                "textbox.add",
                json!({"page": page, "x": x, "y": y, "width": w, "height": h, "text": "Plain text"}),
            );
        } else {
            c.c(
                "visual.add",
                json!({"page": page, "visual_type": t, "x": x, "y": y, "width": w, "height": h,
                       "fields": fields(f), "key": key}),
            );
        }
        layout.push(json!({"page": 0, "page_name": page, "key": key, "type": t,
            "x": x, "y": y, "width": w, "height": h}));
    }
    c.c("file.save_as", json!({"path": out, "overwrite": true}));
    write_json(cmds_path, &c.value(), 1)?;
    write_json(layout_path, &Value::Array(layout), 1)
}

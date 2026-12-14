//! `oracle-gen viscalc`: the visual-calculation observations of 2026-12-13 (G71): matrices of two
//! row levels and one column level with ranks and row numbers under a reset, running sums and
//! moving averages with relative resets over `ROWS COLUMNS`, `COLLAPSE`/`EXPAND` over several
//! axes, and matrices whose row or column grouping field is hidden.
//! Role: create report (oracle)
//!
//! `cargo xtask oracle-gen viscalc OUT.pbix CMDS.json LAYOUT.json`, then
//! `bicraft-cli run --file CMDS.json` writes OUT.pbix (pages Resets, Hidden). Its model is the
//! one of `crates/engine/tests/visual_calculations/resets.bim` (the same rows, imported); the
//! engine's answers are in that folder's `expected.json` and what Desktop drew in
//! docs/formats/visual-calculations.md ("Resets and hidden fields").

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, stable_name, write_json};

/// The rows of `Sales`: three categories of one to three products, three regions, with ties and
/// a missing cell (a3 has no East).
pub const SALES: &str = "Category,Product,Region,Amount
A,a1,East,10
A,a1,North,40
A,a1,West,25
A,a2,East,30
A,a2,North,40
A,a2,West,5
A,a3,North,15
A,a3,West,25
B,b1,East,50
B,b1,North,20
B,b1,West,35
B,b2,East,50
B,b2,West,10
C,c1,East,5
C,c1,North,60
C,c1,West,45
";

/// The calculations each matrix of page Resets shows, by visual key.
pub const RESETS: [(&str, &[(&str, &str)]); 3] = [
    (
        "vc_ranks",
        &[
            ("RnH", "ROWNUMBER(ROWS, HIGHESTPARENT)"),
            ("RkL", "RANK(DENSE, ROWS, LOWESTPARENT)"),
            ("RnF", "ROWNUMBER(ROWS, [Category])"),
        ],
    ),
    (
        "vc_runs",
        &[
            ("RcL", "RUNNINGSUM([Sum of Amount], ROWS COLUMNS, LOWESTPARENT)"),
            ("RcM1", "RUNNINGSUM([Sum of Amount], ROWS COLUMNS, -1)"),
            ("MaM1", "MOVINGAVERAGE([Sum of Amount], 2, ROWS COLUMNS, -1)"),
        ],
    ),
    (
        "vc_nav",
        &[
            ("CoRC", "COLLAPSE([Sum of Amount], ROWS COLUMNS)"),
            ("CoCR", "COLLAPSE([Sum of Amount], COLUMNS ROWS)"),
            ("ExRC", "EXPAND(SUM([Sum of Amount]), ROWS COLUMNS)"),
        ],
    ),
];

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

    /// Adds a matrix of Category and Product by Region keyed `key` at `(x, y)` on the last page,
    /// expanded to its leaves, and returns its name.
    fn matrix(&mut self, key: &str, x: i64, y: i64) -> String {
        let page = self.pages.last().copied().unwrap_or_default();
        let (w, h) = (620, 330);
        let f = fields(&[
            ("Rows", "Sales[Category]"),
            ("Rows", "Sales[Product]"),
            ("Columns", "Sales[Region]"),
            ("Values", "Sales[Sum of Amount]"),
        ]);
        self.c.c(
            "visual.add",
            json!({"page": page, "visual_type": "pivotTable", "x": x, "y": y, "width": w,
                   "height": h, "fields": f, "key": key}),
        );
        self.layout
            .push(json!({"page": self.pages.len(), "page_name": page, "key": key,
            "type": "pivotTable", "x": x, "y": y, "width": w, "height": h}));
        let v = stable_name(&format!("{}/{key}", stable_name(page)));
        self.on("visual.expand", &v, json!({"role": "Rows", "all": true}));
        v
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
    g.c.c("model.new", json!({"name": "Resets"}));
    g.c.c(
        "table.import",
        json!({"name": "Sales", "csv": SALES, "types": {"Amount": "double"}}),
    );
    g.c.c(
        "measure.add",
        json!({"table": "Sales", "name": "Sum of Amount", "expression": "SUM(Sales[Amount])",
               "format_string": "0.##"}),
    );
    g.c.c("report.new", json!({}));
    g.page("Resets");
    for (i, (key, calcs)) in RESETS.iter().enumerate() {
        let i = i64::try_from(i).unwrap_or(0);
        let v = g.matrix(key, 10 + (i % 2) * 630, 10 + (i / 2) * 350);
        for (name, expr) in calcs.iter() {
            g.on(
                "visual.calculation.add",
                &v,
                json!({"expression": expr, "name": name, "force": true}),
            );
        }
    }
    // a matrix's row grouping field, then its column grouping field, hidden
    g.page("Hidden");
    for (key, x, hide) in [("vc_hide_row", 10, "Category"), ("vc_hide_col", 640, "Region")] {
        let v = g.matrix(key, x, 10);
        g.on(
            "visual.calculation.add",
            &v,
            json!({"expression": "RUNNINGSUM([Sum of Amount])", "name": "Run", "force": true}),
        );
        g.on(
            "visual.calculation.set",
            &v,
            json!({"name": hide, "hidden": true}),
        );
    }
    g.c.c("file.save_as", json!({"path": out, "overwrite": true}));
    write_json(cmds_path, &g.c.value(), 1)?;
    write_json(layout_path, &Value::Array(g.layout), 1)
}

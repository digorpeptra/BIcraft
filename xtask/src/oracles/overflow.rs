//! `oracle-gen overflow`: visuals whose content overflows (G165): lines over a continuous number
//! or date axis of 5,000, 50,000 and 500,000 points with a spike and a dip, column and line charts
//! over 10 to 5,000 text categories, a matrix of 60 column groups and a table of 300 rows.
//! Role: create report (oracle)
//!
//! `cargo xtask oracle-gen overflow OUT.pbix CMDS.json LAYOUT.json`, then
//! `bicraft-cli run --file CMDS.json` writes OUT.pbix (pages Num, Date, Legend, Few, Cats, Wide,
//! Rows). Read it with `oracles/render-oracle/overflow.mjs`; what Desktop drew is in docs/dev/render.md
//! ("Continuous axes past their points", "Categories past the plot's width", "Tables and matrices")
//! and `crates/engine/tests/desktop/overflow_g165.json`.

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, stable_name, write_json};

/// The point counts of the continuous-axis lines.
pub const POINTS: [u64; 3] = [5_000, 50_000, 500_000];

/// The spike (1,000,000) and the dip (−1,000,000) of `Y1` on a line of `n` points.
pub fn spike_dip(n: u64) -> (u64, u64) {
    (n * 3 / 5 + 37, n / 4 + 11)
}

/// The category counts of the column charts (page Few) and of the line charts (page Cats).
pub const FEW: [u64; 10] = [10, 20, 30, 40, 50, 60, 80, 100, 150, 200];
pub const LINES: [u64; 4] = [100, 200, 400, 1_000];

/// A table of `n` points: `N` (0 to n − 1), `D` (2000-01-01 plus N hours), `Y1` (N mod 100, the
/// spike and the dip), `Y2` and `Y3` (two other bands).
fn points_m(n: u64) -> String {
    let (s, d) = spike_dip(n);
    format!(
        r#"let
    t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
    d = Table.AddColumn(t, "D", each #datetime(2000, 1, 1, 0, 0, 0) + #duration(0, [N], 0, 0)),
    y1 = Table.AddColumn(d, "Y1", each if [N] = {s} then 1000000 else if [N] = {d} then -1000000 else Number.Mod([N], 100)),
    y2 = Table.AddColumn(y1, "Y2", each 300 + Number.Mod([N] * 7, 50)),
    y3 = Table.AddColumn(y2, "Y3", each 500 + Number.Mod([N], 13) * 3)
in
    y3"#
    )
}

/// `n` text categories `K0001`… in their order, with `Y` rising from 1 to n (the last
/// categories the highest, to see whether the value axis follows those shown).
fn cats_m(n: u64) -> String {
    format!(
        r#"let
    t = Table.FromColumns({{List.Numbers(1, {n})}}, {{"I"}}),
    k = Table.AddColumn(t, "K", each "K" & Text.PadStart(Text.From([I]), 4, "0"))
in
    Table.AddColumn(k, "Y", each [I])"#
    )
}

/// The wide matrix's data: rows R1–R5 × 60 column groups whose headers and values differ in
/// width: every fourth header long, every third column's values large.
fn wide_m() -> String {
    r#"let
    cs = List.Numbers(1, 60),
    rs = {"R1", "R2", "R3", "R4", "R5"},
    rows = List.Combine(List.Transform(rs, (r) => List.Transform(cs, (c) => {r, c}))),
    t = Table.FromRows(rows, {"R", "I"}),
    h = Table.AddColumn(t, "C", each (if Number.Mod([I], 4) = 0 then "A much longer column header " else "c") & Text.PadStart(Text.From([I]), 2, "0")),
    v = Table.AddColumn(h, "V", each if Number.Mod([I], 3) = 0 then 12345678.25 * [I] else [I])
in
    v"#
    .to_string()
}

/// The table of 300 rows a PDF export reads after scrolling.
fn rows_m() -> String {
    r#"let
    t = Table.FromColumns({List.Numbers(1, 300)}, {"I"}),
    k = Table.AddColumn(t, "K", each "Row " & Text.PadStart(Text.From([I]), 3, "0"))
in
    Table.AddColumn(k, "Y", each [I] * 10)"#
        .to_string()
}

struct Gen {
    c: Cmds,
    layout: Vec<Value>,
    pages: Vec<&'static str>,
}

impl Gen {
    fn table(&mut self, name: &str, m: String, cols: &[(&str, &str)]) {
        self.c.c(
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for (c, t) in cols {
            self.c.c(
                "column.add",
                json!({"table": name, "name": c, "data_type": t, "summarize_by": "none"}),
            );
        }
    }

    fn page(&mut self, name: &'static str) {
        self.c.c(
            "page.add",
            json!({"display_name": name, "width": 1280, "height": 720, "key": name}),
        );
        self.pages.push(name);
    }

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

    /// The lines of page `name` over axis column `axis` (N or D): per point count, one line of
    /// `Y1` and one of `Y1`, `Y2` and `Y3`.
    fn lines(&mut self, name: &'static str, axis: &str) {
        self.page(name);
        for (i, n) in POINTS.iter().enumerate() {
            let t = format!("P{n}");
            let x = 20 + 420 * i as i64;
            let cat = format!("{t}[{axis}]");
            let y1 = format!("Sum({t}[Y1])");
            let y2 = format!("Sum({t}[Y2])");
            let y3 = format!("Sum({t}[Y3])");
            self.visual(
                &format!("{name}_{n}_1"),
                "lineChart",
                (x, 20, 400, 300),
                &[("Category", &cat), ("Y", &y1)],
            );
            self.visual(
                &format!("{name}_{n}_3"),
                "lineChart",
                (x, 360, 400, 300),
                &[("Category", &cat), ("Y", &y1), ("Y", &y2), ("Y", &y3)],
            );
        }
    }
}

pub fn run(out: &str, cmds_path: &Path, layout_path: &Path) -> Result<(), String> {
    let mut g = Gen {
        c: Cmds::default(),
        layout: Vec::new(),
        pages: Vec::new(),
    };
    g.c.c("model.new", json!({"name": "Overflow"}));
    let point_cols = [
        ("N", "int64"),
        ("D", "dateTime"),
        ("Y1", "int64"),
        ("Y2", "int64"),
        ("Y3", "int64"),
    ];
    for n in POINTS {
        g.table(&format!("P{n}"), points_m(n), &point_cols);
    }
    // the legend case: three series of 16,667 points (50,001 points)
    g.table(
        "L",
        r#"let
    t = Table.FromColumns({List.Numbers(0, 16667)}, {"N"}),
    s = Table.AddColumn(t, "S", each {"a", "b", "c"}),
    x = Table.ExpandListColumn(s, "S"),
    y = Table.AddColumn(x, "Y", each if [N] = 10037 and [S] = "b" then 1000000 else Number.Mod([N], 100) + (if [S] = "a" then 0 else if [S] = "b" then 200 else 400))
in
    y"#
        .to_string(),
        &[("N", "int64"), ("S", "string"), ("Y", "int64")],
    );
    let cat_cols = [("I", "int64"), ("K", "string"), ("Y", "int64")];
    let mut counts: Vec<u64> = FEW.iter().chain(&LINES).copied().collect();
    counts.extend([500, 5_000]);
    counts.sort_unstable();
    counts.dedup();
    for n in &counts {
        g.table(&format!("C{n}"), cats_m(*n), &cat_cols);
    }
    g.table(
        "W",
        wide_m(),
        &[("R", "string"), ("I", "int64"), ("C", "string"), ("V", "double")],
    );
    g.c.c(
        "column.set",
        json!({"table": "W", "name": "C", "sort_by_column": "I"}),
    );
    g.table(
        "Rows",
        rows_m(),
        &[("I", "int64"), ("K", "string"), ("Y", "int64")],
    );
    g.c.c("report.new", json!({}));
    g.c.c("page.rename", json!({"page": "Page 1", "display_name": "About"}));

    g.lines("Num", "N");
    g.lines("Date", "D");

    g.page("Legend");
    g.visual(
        "legend",
        "lineChart",
        (20, 20, 600, 400),
        &[("Category", "L[N]"), ("Series", "L[S]"), ("Y", "Sum(L[Y])")],
    );
    g.visual(
        "colnum",
        "clusteredColumnChart",
        (660, 20, 600, 400),
        &[("Category", "P5000[N]"), ("Y", "Sum(P5000[Y1])")],
    );

    // column charts of 10 to 200 categories, 300 px wide: where the scroll bar starts
    g.page("Few");
    for (i, n) in FEW.iter().enumerate() {
        let (x, y) = (20 + 250 * (i as i64 % 5), 20 + 340 * (i as i64 / 5));
        let t = format!("C{n}");
        g.visual(
            &format!("few_{n}"),
            "clusteredColumnChart",
            (x, y, 240, 300),
            &[("Category", &format!("{t}[K]")), ("Y", &format!("Sum({t}[Y])"))],
        );
    }

    // line charts of 100 to 1,000 categories and column and line charts of 500 and 5,000
    g.page("Cats");
    for (i, n) in LINES.iter().enumerate() {
        let t = format!("C{n}");
        g.visual(
            &format!("line_{n}"),
            "lineChart",
            (20 + 310 * i as i64, 20, 300, 300),
            &[("Category", &format!("{t}[K]")), ("Y", &format!("Sum({t}[Y])"))],
        );
    }
    for (i, (n, ty)) in [
        (500, "clusteredColumnChart"),
        (5_000, "clusteredColumnChart"),
        (500, "lineChart"),
        (5_000, "lineChart"),
    ]
    .iter()
    .enumerate()
    {
        let t = format!("C{n}");
        let kind = if *ty == "lineChart" { "line" } else { "col" };
        g.visual(
            &format!("{kind}_{n}_wide"),
            ty,
            (20 + 310 * i as i64, 360, 300, 300),
            &[("Category", &format!("{t}[K]")), ("Y", &format!("Sum({t}[Y])"))],
        );
    }

    g.page("Wide");
    g.visual(
        "wide",
        "pivotTable",
        (20, 20, 1240, 300),
        &[("Rows", "W[R]"), ("Columns", "W[C]"), ("Values", "Sum(W[V])")],
    );

    g.page("Rows");
    g.visual(
        "rows",
        "tableEx",
        (20, 20, 400, 400),
        &[("Values", "Rows[K]"), ("Values", "Sum(Rows[Y])")],
    );

    g.c.c("file.save_as", json!({"path": out, "overwrite": true}));
    write_json(cmds_path, &g.c.value(), 1)?;
    write_json(layout_path, &Value::Array(g.layout), 1)
}

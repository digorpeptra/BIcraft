//! `oracle-gen settle`: the Desktop checks of 2026-12-13 that settle what Learn leaves open (G71,
//! G21): visual calculations under a visual sorted by a measure or a grouping column, past the
//! row limit, over a sort-by column and through `LOOKUP`/`LOOKUPWITHTOTALS` on a matrix with
//! subtotals; and a query listing the connector constants of Power Query's shared environment.
//! Role: create report (oracle)
//!
//! `cargo xtask oracle-gen settle OUT.pbip CMDS.json LAYOUT.json`, then
//! `bicraft-cli run --file CMDS.json` writes the project OUT.pbip (pages Sorted, SortBy, RowLimit,
//! Lookup, Consts, Params); Desktop loads its tables on a refresh. What Desktop showed is in
//! docs/formats/visual-calculations.md and docs/formats/hiveserver2.md.

use std::path::Path;

use serde_json::{Value, json};

use super::{Cmds, fields, stable_name, write_json};

/// Rows of the `Keys` table: more than a table visual's first window of rows.
pub const KEYS: i64 = 1200;

/// `Reg`: Group, Region, Category, Value; the regions' totals (A 35, B 32, C 75, D 55, E 95,
/// F 92) are in neither the regions' order nor its reverse.
const REG: &str = "Group,Region,Category,Value\nG1,A,X,30\nG1,A,Y,5\nG1,B,X,10\nG1,B,Y,22\n\
G1,C,X,60\nG1,C,Y,15\nG2,D,X,20\nG2,D,Y,35\nG2,E,X,50\nG2,E,Y,45\nG2,F,X,40\nG2,F,Y,52\n";

/// `Mon`: month names sorted by their number (alphabetical order differs).
const MON: &str = "Month,MonthNo,Value\nJan,1,10\nFeb,2,20\nMar,3,30\nApr,4,40\nMay,5,50\nJun,6,60\n";

/// The query listing the shared environment's names of the connectors G21 runs, with each
/// value's kind and, for numbers, text, logicals and records, its value.
const CONSTS_M: &str = r#"let
    Prefixes = {"SparkProtocol", "HiveLlap", "Hive", "Impala", "Odbc", "ClickHouse", "Vertica", "Exasol", "MariaDB", "Spark", "ApacheHive", "AzureHive", "ApacheSpark", "AzureSpark", "Thrift"},
    Names = List.Select(Record.FieldNames(#shared), each List.AnyTrue(List.Transform(Prefixes, (p) => Text.StartsWith(_, p))) or Text.Contains(_, "Transport") or Text.Contains(_, "Protocol")),
    Describe = (v) => if v is number or v is text or v is logical then Text.From(v) else if v is record then Text.Combine(List.Transform(Record.FieldNames(v), (f) => f & "=" & (try Text.From(Record.Field(v, f)) otherwise "?")), ";") else "",
    Kind = (v) => if v is number then "number" else if v is text then "text" else if v is logical then "logical" else if v is function then "function" else if v is record then "record" else if v is table then "table" else if v is type then "type" else "other",
    Rows = List.Transform(Names, (n) => let v = Record.Field(#shared, n) in {n, Kind(v), Describe(v)}),
    Result = #table(type table [Name = text, Kind = text, Value = text], Rows)
in
    Result"#;

/// The query listing each parameter of the Hive and Spark connector functions: position, name,
/// whether it is optional, and its type's metadata (the documented allowed values), and the
/// metadata of the protocol types.
const PARAMS_M: &str = r#"let
    Show = (x) => try Text.From(x) otherwise try Text.Combine(List.Transform(x, (y) => try Text.From(y) otherwise "?"), ",") otherwise "?",
    Meta = (t) => let m = Value.Metadata(t) in Text.Combine(List.Transform(Record.FieldNames(m), (k) => k & "=" & Show(Record.Field(m, k))), ";"),
    Fns = List.Select({"ApacheHiveLLAP.Database", "AzureHiveLLAP.Database", "ApacheSpark.Tables", "AzureSpark.Tables", "Spark.Tables", "Impala.Database", "ClickHouse.Database"}, each Record.HasFields(#shared, _)),
    Params = List.Combine(List.Transform(Fns, (f) => let t = Value.Type(Record.Field(#shared, f)), ps = Type.FunctionParameters(t), names = Record.FieldNames(ps) in
        List.Transform(List.Positions(names), (i) => {f, Text.From(i), names{i}, Text.From(i >= Type.FunctionRequiredParameters(t)), Meta(Record.Field(ps, names{i}))}))),
    Types = List.Transform(List.Select({"HiveProtocol.Type", "SparkProtocol.Type"}, each Record.HasFields(#shared, _)), (n) => {n, "", "", "", Meta(Record.Field(#shared, n))}),
    Result = #table(type table [Function = text, Pos = text, Param = text, Optional = text, Meta = text], Params & Types)
in
    Result"#;

struct Gen {
    c: Cmds,
    layout: Vec<Value>,
    pages: Vec<&'static str>,
}

impl Gen {
    fn page(&mut self, name: &'static str, height: i64) {
        self.c.c(
            "page.add",
            json!({"display_name": name, "width": 1280, "height": height, "key": name}),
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

    /// A visual with its calculations, its sort and, for a matrix, every level expanded.
    fn calcs(
        &mut self,
        key: &str,
        t: &str,
        r: (i64, i64, i64, i64),
        f: &[(&str, &str)],
        sort: Option<(&str, &str)>,
        calcs: &[(&str, &str)],
    ) {
        let v = self.visual(key, t, r, f);
        if let Some((field, direction)) = sort {
            self.on(
                "visual.set_sort",
                &v,
                json!({"field": field, "direction": direction}),
            );
        }
        for (name, expr) in calcs {
            self.on(
                "visual.calculation.add",
                &v,
                json!({"expression": expr, "name": name, "force": true}),
            );
        }
        if t == "pivotTable" && f.iter().filter(|(r, _)| *r == "Rows").count() > 1 {
            self.on("visual.expand", &v, json!({"role": "Rows", "all": true}));
        }
    }
}

/// The calculations of the sort checks: walks (A) and ranks (B) in separate visuals, so one
/// refused calculation does not put the other ones' visual in error.
const WALKS: [(&str, &str); 3] = [
    ("Run", "RUNNINGSUM([Total])"),
    ("Prev", "PREVIOUS([Total])"),
    ("First", "FIRST([Total])"),
];
const RANKS: [(&str, &str); 2] = [("Rank", "RANK()"), ("RowNo", "ROWNUMBER()")];

pub fn run(out: &str, cmds_path: &Path, layout_path: &Path) -> Result<(), String> {
    let mut g = Gen {
        c: Cmds::default(),
        layout: Vec::new(),
        pages: Vec::new(),
    };
    g.c.c("model.new", json!({"name": "Settle"}));
    let mut keys = vec!["Key,Value".to_string()];
    for i in 1..=KEYS {
        keys.push(format!("K{i:04},{i}"));
    }
    for (name, csv, types) in [
        ("Reg", REG.to_string(), json!({"Value": "double"})),
        (
            "Mon",
            MON.to_string(),
            json!({"MonthNo": "int64", "Value": "double"}),
        ),
        ("Keys", keys.join("\n") + "\n", json!({"Value": "double"})),
    ] {
        g.c.c("table.import", json!({"name": name, "csv": csv, "types": types}));
    }
    g.c.c(
        "column.set",
        json!({"table": "Mon", "name": "Month", "sort_by_column": "MonthNo"}),
    );
    for (t, n, e) in [
        ("Reg", "Total", "SUM(Reg[Value])"),
        ("Mon", "MTotal", "SUM(Mon[Value])"),
        ("Keys", "KTotal", "SUM(Keys[Value])"),
    ] {
        g.c.c(
            "measure.add",
            json!({"table": t, "name": n, "expression": e, "format_string": "0"}),
        );
    }
    // the shared environment's connector names, loaded by Desktop's refresh only
    g.c.c(
        "table.add",
        json!({"name": "Consts", "partition": {"source_type": "m", "expression": CONSTS_M}}),
    );
    g.c.c(
        "table.add",
        json!({"name": "Params", "partition": {"source_type": "m", "expression": PARAMS_M}}),
    );
    for (table, name) in [
        ("Consts", "Name"),
        ("Consts", "Kind"),
        ("Consts", "Value"),
        ("Params", "Function"),
        ("Params", "Pos"),
        ("Params", "Param"),
        ("Params", "Optional"),
        ("Params", "Meta"),
    ] {
        g.c.c(
            "column.add",
            json!({"table": table, "name": name, "data_type": "string"}),
        );
    }
    g.c.c("report.new", json!({}));
    g.c.c("page.rename", json!({"page": "Page 1", "display_name": "About"}));

    // a table and a matrix sorted by their measure, descending, and a table sorted by its
    // grouping column, descending: does a calculation without ORDERBY follow the visual's sort?
    g.page("Sorted", 720);
    let table = [("Values", "Reg[Region]"), ("Values", "Reg[Total]")];
    let matrix = [("Rows", "Reg[Region]"), ("Values", "Reg[Total]")];
    for (i, (key, t, f, sort)) in [
        ("s_measure", "tableEx", &table, ("Reg[Total]", "desc")),
        ("s_region", "tableEx", &table, ("Reg[Region]", "desc")),
        ("s_matrix", "pivotTable", &matrix, ("Reg[Total]", "desc")),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 20 + 420 * i as i64;
        g.calcs(
            &format!("{key}_walk"),
            t,
            (x, 20, 400, 300),
            f,
            Some(sort),
            &WALKS,
        );
        g.calcs(
            &format!("{key}_rank"),
            t,
            (x, 360, 400, 300),
            f,
            Some(sort),
            &RANKS,
        );
    }

    // ORDERBY of a column with a sort-by column, and the axis order without ORDERBY
    g.page("SortBy", 720);
    let months = [("Values", "Mon[Month]"), ("Values", "Mon[MTotal]")];
    g.calcs(
        "sb_walk",
        "tableEx",
        (20, 20, 600, 300),
        &months,
        None,
        &[
            ("RunAxis", "RUNNINGSUM([MTotal])"),
            ("RunOrd", "RUNNINGSUM([MTotal], ORDERBY([Month]))"),
            ("PrevOrd", "PREVIOUS([Month], ORDERBY([Month]))"),
        ],
    );
    g.calcs(
        "sb_rank",
        "tableEx",
        (640, 20, 600, 300),
        &months,
        None,
        &[("RowDesc", "ROWNUMBER(ORDERBY([Month], DESC))")],
    );
    // two grouping columns, sorted by the second one, descending; and a matrix sorted by its
    // grouping column, descending
    g.calcs(
        "sb_two",
        "tableEx",
        (20, 360, 600, 340),
        &[
            ("Values", "Reg[Group]"),
            ("Values", "Reg[Region]"),
            ("Values", "Reg[Total]"),
        ],
        Some(("Reg[Region]", "desc")),
        &[("Run", "RUNNINGSUM([Total])"), ("Prev", "PREVIOUS([Total])")],
    );
    g.calcs(
        "sb_matrix",
        "pivotTable",
        (640, 360, 600, 340),
        &matrix,
        Some(("Reg[Region]", "desc")),
        &WALKS,
    );

    // more rows than the first window of a table and a matrix, sorted by the measure, descending
    g.page("RowLimit", 720);
    g.calcs(
        "rl_table",
        "tableEx",
        (20, 20, 400, 600),
        &[("Values", "Keys[Key]"), ("Values", "Keys[KTotal]")],
        Some(("Keys[KTotal]", "desc")),
        &[("Run", "RUNNINGSUM([KTotal])"), ("First", "FIRST([Key])")],
    );
    g.calcs(
        "rl_rowno",
        "tableEx",
        (440, 20, 400, 600),
        &[("Values", "Keys[Key]"), ("Values", "Keys[KTotal]")],
        Some(("Keys[KTotal]", "desc")),
        &[("RowNo", "ROWNUMBER()")],
    );
    g.calcs(
        "rl_matrix",
        "pivotTable",
        (860, 20, 400, 600),
        &[("Rows", "Keys[Key]"), ("Values", "Keys[KTotal]")],
        Some(("Keys[KTotal]", "desc")),
        &[("Run", "RUNNINGSUM([KTotal])"), ("First", "FIRST([Key])")],
    );

    // LOOKUP and LOOKUPWITHTOTALS on a matrix with row and column subtotals, expanded
    g.page("Lookup", 720);
    let grid = [
        ("Rows", "Reg[Group]"),
        ("Rows", "Reg[Region]"),
        ("Columns", "Reg[Category]"),
        ("Values", "Reg[Total]"),
    ];
    for (i, (key, expr)) in [
        ("lk_cat", r#"LOOKUP([Total], [Category], "X")"#),
        ("lkt_cat", r#"LOOKUPWITHTOTALS([Total], [Category], "X")"#),
        ("lkt_region", r#"LOOKUPWITHTOTALS([Total], [Region], "A")"#),
        ("lk_group", r#"LOOKUP([Total], [Group], "G1")"#),
    ]
    .into_iter()
    .enumerate()
    {
        let (x, y) = (20 + 630 * (i as i64 % 2), 20 + 350 * (i as i64 / 2));
        g.calcs(key, "pivotTable", (x, y, 610, 330), &grid, None, &[("L", expr)]);
    }

    // the connector constants, after a refresh in Desktop
    g.page("Consts", 4000);
    g.visual(
        "consts",
        "tableEx",
        (20, 20, 1240, 3960),
        &[
            ("Values", "Consts[Name]"),
            ("Values", "Consts[Kind]"),
            ("Values", "Consts[Value]"),
        ],
    );
    g.page("Params", 4000);
    g.visual(
        "params",
        "tableEx",
        (20, 20, 1240, 3960),
        &[
            ("Values", "Params[Function]"),
            ("Values", "Params[Pos]"),
            ("Values", "Params[Param]"),
            ("Values", "Params[Optional]"),
            ("Values", "Params[Meta]"),
        ],
    );

    // a project: Desktop loads every table on its refresh (BIcraft cannot run `#shared`)
    g.c.c("file.save_as", json!({"path": out, "overwrite": true}));
    write_json(cmds_path, &g.c.value(), 1)?;
    write_json(layout_path, &Value::Array(g.layout), 1)
}

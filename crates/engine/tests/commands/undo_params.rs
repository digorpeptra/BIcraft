//! Parameters for a random run of any command that changes the model or the report
//! (`undo_tests.rs`), drawn from the objects the session has at that moment: its tables, columns,
//! measures, pages, visuals and the fields they show. Most draws are valid; one the command refuses
//! is a step that must change nothing.

use bicraft_engine::Session;
use bicraft_engine::bicraft_report::{FieldRef, Page, Visual};
use serde_json::{Value, json};

/// splitmix64: the same numbers on every platform.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n.max(1) as u64)).unwrap()
    }

    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub fn pick<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        of.get(self.below(of.len())).cloned()
    }

    pub fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// `'Table'`, quoted.
pub fn dax_table(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

/// `'Table'[Column]`, quoted.
pub fn dax_column(t: &str, c: &str) -> String {
    format!("{}[{}]", dax_table(t), c.replace(']', "]]"))
}

/// `[Measure]`, quoted.
pub fn dax_measure(m: &str) -> String {
    format!("[{}]", m.replace(']', "]]"))
}

/// A 1×1 PNG of ours, and an SVG.
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const SVG: &str = "PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0IiBoZWlnaHQ9IjQiPjxyZWN0IHdpZHRoPSI0IiBoZWlnaHQ9IjQiLz48L3N2Zz4=";

/// Names of new objects: spaces, accents, quotes, brackets, another script.
const WORDS: &[&str] = &[
    "Total",
    "Net sales",
    "Été",
    "O'Neil",
    "A]b",
    "x.y",
    "売上",
    "Été & co",
    "50%",
    "m²",
];
const COLORS: &[&str] = &["#112233", "#AA5500", "#0F0", "#336699", "#FFFFFF"];
const FORMATS: &[&str] = &["0.00", "#,0", "0%", "\"$\"#,0", "yyyy-MM-dd"];

/// The visual types drawn, with the roles their fields go to: columns, then measures.
const VISUALS: &[(&str, &[&str], &[&str])] = &[
    ("clusteredColumnChart", &["Category", "Series"], &["Y"]),
    ("clusteredBarChart", &["Category", "Series"], &["Y"]),
    ("lineChart", &["Category", "Series"], &["Y"]),
    ("areaChart", &["Category"], &["Y"]),
    (
        "lineClusteredColumnComboChart",
        &["Category", "Series"],
        &["Y", "Y2"],
    ),
    ("pieChart", &["Category"], &["Y"]),
    ("donutChart", &["Category"], &["Y"]),
    ("treemap", &["Group"], &["Values"]),
    ("tableEx", &["Values"], &["Values"]),
    ("pivotTable", &["Rows", "Columns"], &["Values"]),
    ("slicer", &["Values"], &[]),
    ("card", &[], &["Values"]),
    ("multiRowCard", &["Values"], &["Values"]),
    ("scatterChart", &["Category"], &["X", "Y"]),
    ("shapeMap", &["Category"], &["Value"]),
    ("gauge", &[], &["Y"]),
    ("kpi", &["TrendLine"], &["Indicator"]),
];

/// Draws parameters from a session.
pub struct Draw<'a> {
    pub r: Rng,
    pub s: &'a mut Session,
    /// The folder of the other files the commands read: a project to import from, a theme, a
    /// custom visual.
    pub files: &'a std::path::Path,
}

/// Columns and measures of the model, by table.
struct Fields {
    columns: Vec<(String, String, String)>,
    measures: Vec<(String, String)>,
}

impl Draw<'_> {
    // ---- objects of the session -------------------------------------------------------------

    fn read(&mut self, id: &str, p: Value) -> Option<Value> {
        self.s.execute(id, &p).ok()
    }

    fn tables(&self) -> Vec<String> {
        self.s
            .model
            .iter()
            .flat_map(|m| m.tables.iter().map(|t| t.name.clone()))
            .collect()
    }

    pub fn table(&mut self) -> Option<String> {
        let t = self.tables();
        self.r.pick(&t)
    }

    /// A table one of whose partitions is of type `source` (`m`, `calculated`, `calculationGroup`).
    fn table_of(&mut self, source: &str) -> Option<String> {
        let t: Vec<String> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.tables.iter())
            .filter(|t| t.partitions.iter().any(|p| p.source_type == source))
            .map(|t| t.name.clone())
            .collect();
        self.r.pick(&t)
    }

    fn fields(&self) -> Fields {
        let mut f = Fields {
            columns: Vec::new(),
            measures: Vec::new(),
        };
        for t in self.s.model.iter().flat_map(|m| m.tables.iter()) {
            for c in &t.columns {
                let ty = serde_json::to_value(c.data_type)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                f.columns.push((t.name.clone(), c.name.clone(), ty));
            }
            for m in &t.measures {
                f.measures.push((t.name.clone(), m.name.clone()));
            }
        }
        f
    }

    /// A column (table, column, data type).
    fn column(&mut self) -> Option<(String, String, String)> {
        let f = self.fields().columns;
        self.r.pick(&f)
    }

    fn column_of(&mut self, table: &str) -> Option<String> {
        let f: Vec<String> = self
            .fields()
            .columns
            .into_iter()
            .filter(|c| c.0 == table)
            .map(|c| c.1)
            .collect();
        self.r.pick(&f)
    }

    fn column_typed(&mut self, types: &[&str]) -> Option<(String, String)> {
        let f: Vec<_> = self
            .fields()
            .columns
            .into_iter()
            .filter(|c| types.iter().any(|t| t.eq_ignore_ascii_case(&c.2)))
            .map(|c| (c.0, c.1))
            .collect();
        self.r.pick(&f)
    }

    fn measure(&mut self) -> Option<(String, String)> {
        let f = self.fields().measures;
        self.r.pick(&f)
    }

    fn number(&mut self) -> Option<(String, String)> {
        self.column_typed(&["int64", "double", "decimal"])
    }

    /// A field as the commands name it that gives one value: a measure or an aggregation.
    fn value_field(&mut self) -> Option<String> {
        if self.r.chance(60)
            && let Some(m) = self.measure()
        {
            return Some(dax_measure(&m.1));
        }
        let (t, c) = self.number()?;
        let f = self.r.one(&["Sum", "Avg", "Min", "Max", "Count"]);
        Some(format!("{f}({})", dax_column(&t, &c)))
    }

    fn column_field(&mut self) -> Option<String> {
        self.column().map(|c| dax_column(&c.0, &c.1))
    }

    fn any_field(&mut self) -> Option<String> {
        if self.r.chance(50) {
            self.value_field()
        } else {
            self.column_field()
        }
    }

    /// A scalar DAX expression over the model.
    fn scalar(&mut self) -> Option<String> {
        let kind = self.r.below(7);
        Some(match kind {
            0 => {
                let m = self.measure()?;
                format!("{} * {}", dax_measure(&m.1), self.r.below(5))
            }
            1 => {
                let t = self.table()?;
                format!("COUNTROWS({})", dax_table(&t))
            }
            2 => {
                let c = self.column()?;
                format!("DISTINCTCOUNT({})", dax_column(&c.0, &c.1))
            }
            3 => {
                let (m, c) = (self.measure()?, self.column()?);
                format!(
                    "CALCULATE({}, ALL({}))",
                    dax_measure(&m.1),
                    dax_column(&c.0, &c.1)
                )
            }
            _ => {
                let (t, c) = self.number()?;
                let f = self.r.one(&["SUM", "MAX", "MIN", "AVERAGE"]);
                format!("{f}({})", dax_column(&t, &c))
            }
        })
    }

    /// A new object's name, most often a free one.
    fn name(&mut self) -> String {
        let w = self.r.one(WORDS);
        match self.r.below(4) {
            0 => w.to_string(),
            _ => format!("{w} {}", self.r.below(100)),
        }
    }

    fn text(&mut self) -> String {
        self.r
            .one(&[
                "",
                "One line",
                "Two\nlines",
                "Quoted \"text\" & <tag>",
                "Çà et là",
                "tab\there",
            ])
            .to_string()
    }

    fn color(&mut self) -> &'static str {
        self.r.one(COLORS)
    }

    fn pages(&self) -> &[Page] {
        self.s.report.as_ref().map_or(&[], |r| r.pages.as_slice())
    }

    pub fn page(&mut self) -> Option<String> {
        let p: Vec<String> = self.pages().iter().map(|p| p.name.clone()).collect();
        self.r.pick(&p)
    }

    fn visual_where(&mut self, keep: impl Fn(&Visual) -> bool) -> Option<(String, Visual)> {
        let v: Vec<(usize, usize)> = self
            .pages()
            .iter()
            .enumerate()
            .flat_map(|(i, p)| {
                p.visuals
                    .iter()
                    .enumerate()
                    .filter(|(_, v)| keep(v))
                    .map(move |(j, _)| (i, j))
                    .collect::<Vec<_>>()
            })
            .collect();
        let (i, j) = self.r.pick(&v)?;
        let p = self.pages().get(i)?;
        Some((p.name.clone(), p.visuals.get(j)?.clone()))
    }

    /// Any visual (page, visual).
    pub fn visual(&mut self) -> Option<(String, Visual)> {
        self.visual_where(|_| true)
    }

    fn visual_of(&mut self, types: &[&str]) -> Option<(String, Visual)> {
        self.visual_where(|v| v.visual_type.as_deref().is_some_and(|t| types.contains(&t)))
    }

    /// One of BIcraft's visuals (page, visual), and the others of its page.
    fn ours(&mut self) -> Option<(String, String, Vec<String>)> {
        let is_ours = |v: &Visual| v.visual_type.as_deref().is_some_and(|t| t.starts_with("bicraft"));
        let (p, v) = self.visual_where(is_ours)?;
        let page = self.pages().iter().find(|x| x.name == p)?;
        let mates = page
            .visuals
            .iter()
            .filter(|x| is_ours(x) && x.name != v.name)
            .map(|x| x.name.clone())
            .collect();
        Some((p, v.name, mates))
    }

    /// A visual that shows fields, the place of one of them and its text.
    fn bound(&mut self) -> Option<(String, Visual, usize)> {
        let (p, v) = self.visual_where(|v| !v.fields.is_empty())?;
        let i = self.r.below(v.fields.len());
        Some((p, v, i))
    }

    /// `{page, visual, role, index}` of a bound field.
    fn binding(&mut self, keep: impl Fn(&FieldRef) -> bool) -> Option<Value> {
        for _ in 0..12 {
            let (p, v, i) = self.bound()?;
            let b = v.fields.get(i)?;
            if keep(&b.field) {
                let at = v
                    .fields
                    .iter()
                    .take(i)
                    .filter(|x| x.role.eq_ignore_ascii_case(&b.role))
                    .count();
                return Some(json!({"page": p, "visual": v.name, "role": b.role, "index": at}));
            }
        }
        None
    }

    /// Some visuals of one page.
    fn several(&mut self, least: usize) -> Option<(String, Vec<String>)> {
        let p = self.page()?;
        let all: Vec<String> = self
            .pages()
            .iter()
            .find(|x| x.name == p)?
            .visuals
            .iter()
            .filter(|v| v.parent_group.is_none())
            .map(|v| v.name.clone())
            .collect();
        let mut out: Vec<String> = all.iter().filter(|_| self.r.chance(50)).cloned().collect();
        for v in &all {
            if out.len() < least && !out.contains(v) {
                out.push(v.clone());
            }
        }
        (out.len() >= least).then_some((p, out))
    }

    fn slicer(&mut self) -> Option<(String, Visual)> {
        self.visual_of(&["slicer"])
    }

    /// The name of a bookmark, or of a group of them.
    fn bookmark(&mut self, group: bool) -> Option<String> {
        let list = self.read("bookmark.list", json!({}))?;
        let mut names = Vec::new();
        collect_bookmarks(&list, group, &mut names, 0);
        self.r.pick(&names)
    }

    fn model_list(&self, of: &str, name: &str) -> Vec<String> {
        self.s
            .model
            .iter()
            .filter_map(|m| m.extra.get(of).and_then(Value::as_array))
            .flatten()
            .filter_map(|x| x.get(name).and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    }

    fn listed(&mut self, of: &str, name: &str) -> Option<String> {
        let l = self.model_list(of, name);
        self.r.pick(&l)
    }

    fn expression(&mut self) -> Option<String> {
        let e: Vec<String> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.expressions.iter().map(|e| e.name.clone()))
            .collect();
        self.r.pick(&e)
    }

    /// A query: a shared one or a table loaded by M.
    fn query(&mut self) -> Option<String> {
        if self.r.chance(35)
            && let Some(e) = self.expression()
        {
            return Some(e);
        }
        self.table_of("m")
    }

    fn role(&mut self) -> Option<String> {
        let e: Vec<String> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.roles.iter().map(|e| e.name.clone()))
            .collect();
        self.r.pick(&e)
    }

    fn hierarchy(&mut self) -> Option<(String, String)> {
        let h: Vec<(String, String)> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.tables.iter())
            .flat_map(|t| {
                t.extra
                    .get("hierarchies")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h.get("name").and_then(Value::as_str))
                    .map(|h| (t.name.clone(), h.to_string()))
                    .collect::<Vec<_>>()
            })
            .collect();
        self.r.pick(&h)
    }

    /// A calculation group and one of its items.
    fn calculation(&mut self) -> Option<(String, String)> {
        let h: Vec<(String, String)> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.tables.iter())
            .flat_map(|t| {
                t.extra
                    .get("calculationGroup")
                    .and_then(|g| g.get("calculationItems"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h.get("name").and_then(Value::as_str))
                    .map(|h| (t.name.clone(), h.to_string()))
                    .collect::<Vec<_>>()
            })
            .collect();
        self.r.pick(&h)
    }

    /// A layout of the model diagram, but its first `skip` (the first one shows every table).
    fn diagram(&mut self, skip: usize) -> Option<String> {
        let d: Value = serde_json::from_str(self.s.diagram_layout.as_deref()?).ok()?;
        let names: Vec<String> = d
            .get("diagrams")?
            .as_array()?
            .iter()
            .skip(skip)
            .filter_map(|x| x.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        self.r.pick(&names)
    }

    // ---- values -----------------------------------------------------------------------------

    /// A field parameter, a value and an operator that suit its type.
    fn condition(&mut self) -> Option<Value> {
        let c = self.column()?;
        let field = dax_column(&c.0, &c.1);
        let v = match c.2.to_ascii_lowercase().as_str() {
            "int64" => json!(self.r.below(9)),
            "double" | "decimal" => json!(1.5),
            "datetime" => json!("2024-01-31"),
            "boolean" => json!(true),
            _ => json!(self.r.one(&["North", "B", "Été", ""])),
        };
        let mut p = match self.r.below(5) {
            0 => json!({"field": field}),
            1 => json!({"field": field, "in": [v]}),
            2 => json!({"field": field, "not_in": [v, null]}),
            3 => {
                json!({"field": field, "conditions": [{"op": "=", "value": v}, {"op": "<>", "value": null}], "logic": "or"})
            }
            _ => json!({"field": field, "op": self.r.one(&["=", "<>", ">", "<="]), "value": v}),
        };
        if self.r.chance(20) {
            p["locked"] = json!(true);
        }
        if self.r.chance(20) {
            p["hidden"] = json!(true);
        }
        Some(p)
    }

    /// The points of a visual that groups by one column: `{page, visual, points}`.
    fn points(&mut self) -> Option<Value> {
        for _ in 0..12 {
            let (p, v) = self.visual_of(&[
                "clusteredColumnChart",
                "clusteredBarChart",
                "lineChart",
                "areaChart",
                "pieChart",
                "donutChart",
                "treemap",
            ])?;
            let columns: Vec<(usize, String, String)> = v
                .fields
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match &b.field {
                    FieldRef::Column { table, column } => Some((i, table.clone(), column.clone())),
                    _ => None,
                })
                .collect();
            let Some((c, table, column)) = columns.first().cloned() else {
                continue;
            };
            let q = format!("EVALUATE TOPN(3, VALUES({}))", dax_column(&table, &column));
            let Some(rows) = self.read("dax.evaluate", json!({"query": q})) else {
                continue;
            };
            let values: Vec<Value> = rows["results"][0]["rows"]
                .as_array()?
                .iter()
                .filter_map(|r| match r {
                    Value::Array(a) => a.first().cloned(),
                    Value::Object(o) => o.values().next().cloned(),
                    _ => None,
                })
                .collect();
            if values.is_empty() {
                continue;
            }
            let points: Vec<Value> = values.iter().map(|x| json!([{"c": c, "v": x}])).collect();
            return Some(json!({"page": p, "visual": v.name, "points": points}));
        }
        None
    }

    /// `{page, visual}` of any visual.
    fn at(&mut self) -> Option<Value> {
        let (p, v) = self.visual()?;
        Some(json!({"page": p, "visual": v.name}))
    }

    fn at_type(&mut self, types: &[&str]) -> Option<Value> {
        let (p, v) = self.visual_of(types)?;
        Some(json!({"page": p, "visual": v.name}))
    }

    /// Sets some of `of` on `p`, one at least.
    fn some(&mut self, mut p: Value, of: Vec<(&str, Value)>) -> Value {
        let n = self.r.below(of.len());
        for (i, (k, v)) in of.into_iter().enumerate() {
            if i == n || self.r.chance(35) {
                p[k] = v;
            }
        }
        p
    }

    /// The place of a new object on its page.
    fn place(&mut self, mut p: Value) -> Value {
        if self.r.chance(60) {
            p["x"] = json!(self.r.below(900));
            p["y"] = json!(self.r.below(500));
            p["width"] = json!(120 + self.r.below(200));
            p["height"] = json!(60 + self.r.below(150));
        }
        p
    }

    /// Bindings of a new visual of type `ty`: some of its roles, filled.
    fn bindings(&mut self, columns: &[&str], values: &[&str]) -> Vec<Value> {
        let mut out = Vec::new();
        for (i, role) in columns.iter().enumerate() {
            if (i == 0 || self.r.chance(35))
                && let Some(f) = self.column_field()
            {
                out.push(json!({"role": role, "field": f}));
            }
        }
        for (i, role) in values.iter().enumerate() {
            if (i == 0 || self.r.chance(35))
                && let Some(f) = self.value_field()
            {
                out.push(json!({"role": role, "field": f}));
            }
        }
        out
    }

    /// A small table as CSV text.
    fn csv(&mut self) -> String {
        let mut out = String::from("Product,Region,Amount,Date\n");
        for i in 0..self.r.below(6) {
            out.push_str(&format!(
                "{},{},{},2024-0{}-1{}\n",
                self.r.one(&["A", "B", "C", "Été", ""]),
                self.r.one(&["North", "South", ""]),
                self.r.one(&["1.5", "-2", "3000000", ""]),
                1 + self.r.below(9),
                i,
            ));
        }
        out
    }

    /// A Power Query table expression that needs no source.
    fn m_table(&mut self) -> String {
        let n = 1 + self.r.below(4);
        let rows: Vec<String> = (0..n)
            .map(|i| format!("{{\"{}\", {}}}", self.r.one(&["A", "B", "Z"]), i * 3))
            .collect();
        format!(
            "let\n    Source = #table(type table [Product = text, Units = Int64.Type], {{{}}})\nin\n    Source",
            rows.join(", ")
        )
    }

    fn file(&self, name: &str) -> String {
        self.files.join(name).to_string_lossy().into_owned()
    }

    /// The parameters of a fix `command` the checks propose.
    fn fix(&mut self, command: &str) -> Option<Value> {
        let found = self.read("model.analyze", json!({}))?;
        let fixes = find_fixes(&found, command);
        self.r.pick(&fixes)
    }

    fn group_folder(&mut self) -> Option<String> {
        self.listed("queryGroups", "folder")
    }

    // ---- the commands -----------------------------------------------------------------------

    /// Parameters of command `id`, `None` when the session has nothing it applies to.
    pub fn params(&mut self, id: &str) -> Option<Value> {
        match id.split('.').next().unwrap_or_default() {
            "visual" | "textbox" | "image" | "button" | "shape" | "icon" | "shape_map" | "slicer" => {
                self.visual_params(id)
            }
            "page" | "report" | "report_measure" | "bookmark" | "filter" | "theme" | "identity" | "view"
            | "zones" => self.report_params(id),
            _ => self.model_params(id),
        }
    }

    fn model_params(&mut self, id: &str) -> Option<Value> {
        Some(match id {
            "objects.import" => {
                let conflict = self.r.one(&["rename", "skip", "replace"]);
                let mut p = json!({"source": self.file("Other.pbip"), "on_conflict": conflict});
                let page = self.page();
                let of = vec![
                    ("measures", json!(["*"])),
                    ("tables", json!(["Stock"])),
                    ("functions", json!(["*"])),
                    ("roles", json!(["*"])),
                    ("expressions", json!(["*"])),
                    ("pages", json!(["*"])),
                    ("bookmarks", json!(["*"])),
                    ("theme", json!(true)),
                ];
                p = self.some(p, of);
                if self.s.report.is_none() {
                    for k in ["pages", "bookmarks", "theme"] {
                        p.as_object_mut()?.remove(k);
                    }
                }
                if let Some(page) = page {
                    p["target_page"] = json!(page);
                    p.as_object_mut()?.remove("target_page");
                }
                p
            }
            "model.set" => {
                let of = vec![
                    ("culture", json!(self.r.one(&["fr-FR", "en-GB", "de-DE"]))),
                    ("discourage_implicit_measures", json!(self.r.chance(50))),
                    ("source_query_culture", json!(self.r.one(&["fr-FR", "en-US"]))),
                    ("auto_date_time", json!(self.r.chance(70))),
                    ("relationship_import", json!(self.r.chance(50))),
                    ("relationship_refresh", json!(self.r.chance(50))),
                    ("autodetect_relationships", json!(self.r.chance(50))),
                    ("parallel_loading", json!(self.r.below(4))),
                    ("force", json!(true)),
                ];
                self.some(json!({}), of)
            }
            "model.set_annotation" => self.annotation(json!({})),
            "table.set_annotation" => {
                let t = self.table()?;
                self.annotation(json!({"table": t}))
            }
            "column.set_annotation" => {
                let c = self.column()?;
                self.annotation(json!({"table": c.0, "column": c.1}))
            }
            "measure.set_annotation" => {
                let m = self.measure()?;
                self.annotation(json!({"measure": m.1}))
            }
            "column.remove_variation" => {
                let with: Vec<(String, String)> = self
                    .s
                    .model
                    .iter()
                    .flat_map(|m| m.tables.iter())
                    .flat_map(|t| {
                        t.columns
                            .iter()
                            .filter(|c| c.extra.contains_key("variations"))
                            .map(|c| (t.name.clone(), c.name.clone()))
                            .collect::<Vec<_>>()
                    })
                    .collect();
                let (t, c) = self.r.pick(&with)?;
                json!({"table": t, "name": c, "force": true})
            }
            "column.set_value_styles" => {
                let (t, c) = self.column_typed(&["string"])?;
                let styles = if self.r.chance(20) {
                    Value::Null
                } else {
                    json!({"rules": [
                        {"when": {"equals": self.r.one(&["A", "North"])}, "style": {"color": self.color(), "background": "#EEEEEE"}},
                        {"when": {"blank": true}, "style": {"icon": "house"}}],
                        "fallback": {"font_color": {"theme": 2}}})
                };
                json!({"table": t, "column": c, "styles": styles, "apply": self.r.chance(50), "override": self.r.chance(50)})
            }
            "model.apply_value_styles" => json!({"override": self.r.chance(50)}),
            "m.format" => json!({"name": self.query()?, "apply": true, "max_width": 40 + self.r.below(80)}),
            "query.apply" => self.query_apply()?,
            "query_group.add" => {
                let f = match self.group_folder() {
                    Some(g) if self.r.chance(50) => format!("{g}\\{}", self.name()),
                    _ => self.name(),
                };
                json!({"folder": f, "description": self.text()})
            }
            "query_group.rename" => json!({"folder": self.group_folder()?, "new_folder": self.name()}),
            "query_group.remove" => json!({"folder": self.group_folder()?}),
            "query_group.order" => json!({"folder": self.group_folder()?, "position": self.r.below(4)}),
            "query.set_group" => {
                let g = match self.group_folder() {
                    Some(g) if self.r.chance(50) => json!(g),
                    _ if self.r.chance(30) => Value::Null,
                    _ => json!(self.name()),
                };
                json!({"name": self.query()?, "group": g})
            }
            "query.move" => {
                let to = match self.r.below(3) {
                    0 => json!("up"),
                    1 => json!("down"),
                    _ => json!(self.r.below(5)),
                };
                json!({"name": self.query()?, "to": to})
            }
            "query.set_load" => {
                let name = match self.expression() {
                    Some(e) if self.r.chance(70) => e,
                    _ => self.table_of("m")?,
                };
                let load = !self.tables().contains(&name);
                json!({"name": name, "load": load})
            }
            "query.set_refresh" => json!({"name": self.table_of("m")?, "include": self.r.chance(40)}),
            "model.remove_unused" => json!({"force": self.r.chance(50)}),
            "table.add" => {
                let mut p = json!({"name": self.name(), "hidden": self.r.chance(30)});
                match self.r.below(3) {
                    0 => {
                        p["partition"] = json!({"source_type": "m", "expression": self.m_table()});
                    }
                    1 => {
                        let c = self.column()?;
                        p["partition"] = json!({"source_type": "calculated",
                            "expression": format!("DISTINCT({})", dax_column(&c.0, &c.1))});
                    }
                    _ => {}
                }
                p
            }
            "model.add_date_table" => {
                let of = vec![
                    ("source", json!(self.r.one(&["dax", "m"]))),
                    ("fiscal_year_start_month", json!(1 + self.r.below(12))),
                    ("iso_weeks", json!(true)),
                    ("culture", json!("fr-FR")),
                    ("disable_auto_date", json!(true)),
                    (
                        "holidays",
                        json!([{"date": "2024-01-01", "name": "New Year's Day"}]),
                    ),
                ];
                let mut p = json!({"name": format!("Calendar {}", self.r.below(9)), "start": "2024-01-01", "end": "2024-03-31"});
                if self.r.chance(50)
                    && let Some((t, c)) = self.column_typed(&["dateTime"])
                {
                    p["relate_to"] = json!([dax_column(&t, &c)]);
                }
                self.some(p, of)
            }
            "source.firewall" => json!({"ignore_privacy_levels": self.r.chance(60)}),
            "source.load" => {
                let n = 1 + self.r.below(2);
                let tables: Vec<Value> = (0..n)
                    .map(|_| json!({"name": self.name(), "m": self.m_table()}))
                    .collect();
                json!({"tables": tables})
            }
            "table.enter_data" => {
                let replace = self.r.chance(30);
                let name = if replace { self.table_of("m")? } else { self.name() };
                json!({"name": name, "replace": replace, "columns": ["Key", {"name": "Value", "type": "whole"}],
                       "rows": [["a", "1"], ["b", self.r.below(50).to_string()], ["c"]]})
            }
            "table.import" => {
                let mut p = json!({"name": self.name()});
                self.table_data(&mut p)?;
                p
            }
            "table.set_data" => {
                let mut p = json!({"name": self.table_of("m")?});
                self.table_data(&mut p)?;
                p
            }
            "table.add_refresh_info" => {
                json!({"name": format!("Refresh info {}", self.r.below(9)), "measure": self.r.chance(50),
                       "measure_name": format!("Last refresh {}", self.r.below(99))})
            }
            "parameter.what_if" => {
                let mut p = json!({"name": self.name(), "min": 0, "max": 5 + self.r.below(20), "increment": 1 + self.r.below(3)});
                if let Some(page) = self.page() {
                    p["page"] = json!(page);
                }
                p
            }
            "parameter.fields" => {
                let n = 1 + self.r.below(3);
                let mut fields = Vec::new();
                for _ in 0..n {
                    let f = if self.r.chance(40) {
                        dax_measure(&self.measure()?.1)
                    } else {
                        self.column_field()?
                    };
                    fields.push(json!({"field": f, "label": self.name()}));
                }
                json!({"name": self.name(), "fields": fields})
            }
            "parameter.fix_field" => {
                let (table, expr) = self.s.model.iter().flat_map(|m| m.tables.iter()).find_map(|t| {
                    let e = t.partitions.first()?.expression.as_deref()?;
                    e.contains("NAMEOF(").then(|| (t.name.clone(), e.to_string()))
                })?;
                let named: Vec<String> = expr
                    .split("NAMEOF(")
                    .skip(1)
                    .filter_map(|x| x.split_once("),").map(|x| x.0.trim().to_string()))
                    .collect();
                let mut p = json!({"name": table, "field": self.r.pick(&named)?});
                if self.r.chance(70) {
                    p["to"] = json!(self.column_field()?);
                }
                p
            }
            "table.remove" => json!({"name": self.table()?, "force": self.r.chance(80)}),
            "table.rename" => {
                json!({"name": self.table()?, "new_name": self.name(), "update_report": self.r.chance(70), "update_dax": self.r.chance(80)})
            }
            "table.set" => {
                let t = self.table()?;
                let mut of = vec![
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                ];
                if let Some(c) = self.column_of(&t) {
                    of.push(("row_label", json!(c)));
                }
                self.some(json!({"name": t}), of)
            }
            "model.set_properties" => {
                let mut objects = Vec::new();
                for _ in 0..1 + self.r.below(3) {
                    let c = self.column()?;
                    let o = json!({"table": c.0, "column": c.1});
                    if !objects.contains(&o) {
                        objects.push(o);
                    }
                }
                let of = vec![
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                    ("display_folder", json!("Folder\\Sub")),
                    ("format_string", json!(self.r.one(FORMATS))),
                    ("summarize_by", json!("none")),
                    ("synonyms", json!(["word", self.name()])),
                ];
                let props = self.some(json!({}), of);
                json!({"objects": objects, "props": props})
            }
            "model.replace_dax" => {
                let (find, replace) = self.r.one(&[
                    ("SUM", "MAX"),
                    ("AVERAGE", "MIN"),
                    ("MAX", "SUM"),
                    ("COUNTROWS", "COUNTROWS"),
                ]);
                json!({"find": find, "replace": replace, "match_case": true, "whole_word": true})
            }
            "measure.from_template" => {
                let m = self.measure()?;
                json!({"measures": [m.1], "expression": "DIVIDE([{measure}], 2)", "name": format!("{{measure}} half {}", self.r.below(9)),
                       "on_conflict": "skip"})
            }
            "table.set_storage_mode" => {
                json!({"table": "Live", "mode": self.r.one(&["dual", "directQuery", "import"]), "dual_related": self.r.chance(50)})
            }
            "table.set_refresh_policy" => {
                json!({"table": "Log", "store": {"n": 1 + self.r.below(5), "unit": "year"}, "refresh": {"n": 3, "unit": "day"},
                       "only_complete_periods": self.r.chance(50)})
            }
            "table.remove_refresh_policy" => json!({"table": "Log"}),
            "table.set_aggregations" => {
                json!({"table": "Agg", "precedence": self.r.below(4), "columns": [
                    {"column": "Id", "summarization": "groupBy", "base_table": "Live", "base_column": "Id"},
                    {"column": "Amount", "summarization": self.r.one(&["sum", "none"]), "base_table": "Live", "base_column": "Amount"}]})
            }
            "partition.set" | "table.set_partition" => {
                let t = self.table_of("m")?;
                let mut p = json!({"table": t, "expression": self.m_table(), "kind": "m"});
                if self.r.chance(30) {
                    p["new_name"] = json!(self.name());
                    p["update_report"] = json!(true);
                }
                if self.partitions(&t).len() > 1 {
                    let names = self.partitions(&t);
                    p["partition"] = json!(self.r.pick(&names)?);
                }
                p
            }
            "partition.add" => {
                json!({"table": self.table_of("m")?, "name": self.name(), "expression": self.m_table()})
            }
            "partition.remove" => {
                let t = self
                    .s
                    .model
                    .iter()
                    .flat_map(|m| m.tables.iter())
                    .find(|t| t.partitions.len() > 1)?
                    .name
                    .clone();
                let names = self.partitions(&t);
                json!({"table": t, "name": self.r.pick(&names)?})
            }
            "expression.add" => {
                let e = match self.r.below(3) {
                    0 => self.m_table(),
                    1 => "\"x\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]"
                        .to_string(),
                    _ => "(a as number) as number => a + 1".to_string(),
                };
                json!({"name": self.name(), "expression": e, "description": self.text()})
            }
            "expression.set" => {
                let of = vec![
                    ("description", json!(self.text())),
                    ("query_group", json!(self.name())),
                ];
                let p = json!({"name": self.expression()?});
                self.some(p, of)
            }
            "expression.rename" => json!({"name": self.expression()?, "new_name": self.name()}),
            "expression.remove" => json!({"name": self.expression()?, "force": self.r.chance(70)}),
            "function.add" => {
                json!({"name": format!("Lib.F{}", self.r.below(100)), "expression": "(x: numeric, y) => x * 2 + y",
                       "description": self.text(), "hidden": self.r.chance(30)})
            }
            "function.set" => {
                let of = vec![
                    ("body", json!(format!("{}", self.r.below(100)))),
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                ];
                let p = json!({"name": self.listed("functions", "name")?});
                self.some(p, of)
            }
            "function.rename" => {
                json!({"name": self.listed("functions", "name")?, "new_name": format!("Lib.G{}", self.r.below(100))})
            }
            "function.rename_parameter" => {
                json!({"name": self.listed("functions", "name")?, "parameter": self.r.one(&["x", "y", "z1"]),
                       "new_name": format!("z{}", self.r.below(3))})
            }
            "function.remove" => json!({"name": self.listed("functions", "name")?, "force": true}),
            "tmdl.apply" => {
                let m = self.measure()?;
                let e = self.scalar()?;
                let script = if self.r.chance(50) {
                    format!(
                        "createOrReplace\n\n\tref table {}\n\n\t\tmeasure 'From TMDL {}' = {e}\n\t\t\tformatString: 0.00\n",
                        dax_table(&m.0),
                        self.r.below(20)
                    )
                } else {
                    format!(
                        "createOrReplace\n\n\ttable 'Made {}'\n\t\tcolumn Code\n\t\t\tdataType: string\n\t\t\tsourceColumn: Code\n\n\t\tpartition p = m\n\t\t\tmode: import\n\t\t\tsource = #table(type table [Code = text], {{{{\"z\"}}}})\n",
                        self.r.below(20)
                    )
                };
                json!({"script": script})
            }
            "sources.rebase" => json!({"servers": {"srv.example.com": "other.example.com"}}),
            "env.apply" => {
                json!({"profile": "dev", "env_file": {"profiles": {"dev": {"parameters": {"Region": self.r.one(&["South", "East", "Été"])}}}}})
            }
            "parameter.set" => json!({"values": {"Region": self.r.one(&["South", "West", "O\"Neil"])}}),
            "column.add" => {
                let t = self.table()?;
                let mut p = json!({"table": t, "name": self.name(), "data_type": self.r.one(&["string", "int64", "double"]),
                    "hidden": self.r.chance(20), "description": self.text()});
                if self.r.chance(75) {
                    p["expression"] = match self.column_of(&t) {
                        Some(c) if self.r.chance(60) => {
                            json!(format!("IF(ISBLANK({}), 1, 2)", dax_column(&t, &c)))
                        }
                        _ => json!("1 + 1"),
                    };
                    p["data_type"] = json!("int64");
                }
                p
            }
            "column.group" => {
                if self.r.chance(50) {
                    let (t, c) = self.number()?;
                    json!({"table": t, "column": c, "kind": "bin", "bin_size": 1 + self.r.below(5), "name": self.name()})
                } else {
                    let (t, c) = self.column_typed(&["string"])?;
                    json!({"table": t, "column": c, "name": self.name(), "kind": "list",
                           "groups": [{"name": "First", "values": ["A", null]}, {"name": "Second", "values": ["B"]}]})
                }
            }
            "column.set" => {
                let c = self.column()?;
                let mut of = vec![
                    ("format_string", json!(self.r.one(FORMATS))),
                    ("display_folder", json!("Folder\\Sub")),
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                    ("summarize_by", json!(self.r.one(&["none", "sum", "count"]))),
                    ("new_name", json!(self.name())),
                    ("data_category", json!(self.r.one(&["City", "WebUrl"]))),
                    ("is_available_in_mdx", json!(self.r.chance(50))),
                ];
                if let Some(x) = self.column_of(&c.0) {
                    of.push(("sort_by_column", json!(x)));
                }
                let mut p = self.some(json!({"table": c.0, "name": c.1}), of);
                p["update_report"] = json!(self.r.chance(70));
                p["force"] = json!(self.r.chance(50));
                p
            }
            "column.rename" => {
                let c = self.column()?;
                json!({"table": c.0, "name": c.1, "new_name": self.name(), "update_report": self.r.chance(60), "update_dax": self.r.chance(80)})
            }
            "column.remove" => {
                let c = self.column()?;
                json!({"table": c.0, "name": c.1, "force": self.r.chance(80)})
            }
            "measure.add" => {
                let mut p = json!({"table": self.table()?, "name": self.name(), "expression": self.scalar()?, "hidden": self.r.chance(20)});
                if self.r.chance(30) {
                    p["format_string_definition"] = json!("\"0.0\"");
                } else {
                    p["format_string"] = json!(self.r.one(FORMATS));
                }
                p
            }
            "macro.run" => {
                let on = self.r.one(&["current", "each"]);
                json!({"macro": {"bicraft_macro": 1, "name": "Some edits", "steps": [
                    {"command": "page.add", "params": {"display_name": "Macro"}, "makes": ["made"]},
                    {"command": "page.rename", "params": {"page": "{{made}}", "display_name": "Made"}},
                    {"command": "page.format", "params": {"background_color": self.r.one(COLORS)},
                     "target": {"object": "page", "which": on}},
                    {"command": "table.set", "params": {"description": "{{target}}"},
                     "target": {"object": "table", "which": "each", "name": "*a*"}}]}})
            }
            "measure.quick" => {
                let base = dax_measure(&self.measure()?.1);
                let c = self.column_field()?;
                let (kind, params) = match self.r.below(4) {
                    0 => ("average_per_category", json!({"base": base, "category": c})),
                    1 => (
                        "total_for_category_unfiltered",
                        json!({"base": base, "category": c}),
                    ),
                    2 => ("addition", json!({"base": base, "second": base})),
                    _ => ("running_total", json!({"base": base, "field": c})),
                };
                json!({"kind": kind, "params": params})
            }
            "measure.set" => {
                let m = self.measure()?;
                let of = vec![
                    ("expression", json!(self.scalar()?)),
                    ("format_string", json!(self.r.one(FORMATS))),
                    ("display_folder", json!("KPI")),
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                    ("new_name", json!(self.name())),
                    ("data_category", json!("WebUrl")),
                ];
                let mut p = self.some(json!({"name": m.1}), of);
                p["update_report"] = json!(self.r.chance(70));
                p
            }
            "measure.rename" => {
                json!({"name": self.measure()?.1, "new_name": self.name(), "update_report": self.r.chance(60), "update_dax": self.r.chance(80)})
            }
            "measure.remove" => json!({"name": self.measure()?.1, "force": self.r.chance(80)}),
            "measure.move" => {
                json!({"name": self.measure()?.1, "to_table": self.table()?, "update_report": self.r.chance(60)})
            }
            "hierarchy.add" => {
                let t = self.column()?.0;
                let mut levels: Vec<String> = Vec::new();
                for _ in 0..3 {
                    let c = self.column_of(&t)?;
                    if !levels.contains(&c) {
                        levels.push(c);
                    }
                }
                json!({"table": t, "name": self.name(), "levels": levels})
            }
            "hierarchy.remove" => {
                let (t, h) = self.hierarchy()?;
                json!({"table": t, "name": h})
            }
            "hierarchy.set" => {
                let (t, h) = self.hierarchy()?;
                let c = self.column_of(&t)?;
                let of = vec![
                    ("new_name", json!(self.name())),
                    ("levels", json!([c])),
                    ("hidden", json!(self.r.chance(50))),
                    ("description", json!(self.text())),
                ];
                self.some(json!({"table": t, "name": h}), of)
            }
            "calculation_group.add" => json!({"name": self.name(), "description": self.text()}),
            "calculation_group.set" => {
                let of = vec![
                    ("precedence", json!(self.r.below(9))),
                    ("description", json!(self.text())),
                    ("no_selection_expression", json!("SELECTEDMEASURE()")),
                ];
                let p = json!({"name": self.table_of("calculationGroup")?});
                self.some(p, of)
            }
            "calculation_group.remove" => {
                json!({"name": self.table_of("calculationGroup")?, "force": true})
            }
            "calculation_item.add" => {
                json!({"group": self.table_of("calculationGroup")?, "name": self.name(),
                       "expression": format!("SELECTEDMEASURE() * {}", self.r.below(4)), "ordinal": 0})
            }
            "calculation_item.set" => {
                let (g, i) = self.calculation()?;
                let of = vec![
                    ("new_name", json!(self.name())),
                    ("expression", json!("SELECTEDMEASURE() + 1")),
                    ("ordinal", json!(self.r.below(3))),
                    ("format_string_expression", json!("\"0.0\"")),
                ];
                self.some(json!({"group": g, "name": i}), of)
            }
            "calculation_item.remove" => {
                let (g, i) = self.calculation()?;
                json!({"group": g, "name": i})
            }
            "relationship.add" => {
                let (a, b) = (self.column()?, self.column()?);
                json!({"from": dax_column(&a.0, &a.1), "to": dax_column(&b.0, &b.1),
                       "to_cardinality": self.r.one(&["one", "many"]), "name": format!("rel {}", self.r.below(1000))})
            }
            "relationship.remove" => json!({"name": self.relationship()?}),
            "relationship.set" => {
                let of = vec![
                    ("active", json!(self.r.chance(50))),
                    ("cross_filter", json!(self.r.one(&["single", "both"]))),
                    ("new_name", json!(format!("rel {}", self.r.below(1000)))),
                    ("security_filtering", json!("single")),
                ];
                let p = json!({"name": self.relationship()?});
                self.some(p, of)
            }
            "relationship.autodetect" => json!({"apply": true}),
            "diagram.move" => {
                json!({"table": self.table()?, "x": self.r.below(2000), "y": self.r.below(900)})
            }
            "diagram.add" => {
                let t = self.table()?;
                json!({"name": format!("Layout {}", self.r.below(50)), "tables": [t]})
            }
            "diagram.rename" => {
                json!({"name": self.diagram(0)?, "new_name": format!("Other {}", self.r.below(50))})
            }
            "diagram.remove" => json!({"name": self.diagram(1)?}),
            "diagram.remove_tables" => json!({"tables": self.tables(), "diagram": self.diagram(1)?}),
            "diagram.set" => {
                let of = vec![
                    ("show_database", json!(self.r.chance(50))),
                    ("related_when_collapsed", json!(self.r.chance(50))),
                    ("related_on_top", json!(self.r.chance(50))),
                ];
                self.some(json!({}), of)
            }
            "role.add" => json!({"name": self.name()}),
            "role.set_filter" => {
                let c = self.column()?;
                let f = if self.r.chance(20) {
                    Value::Null
                } else {
                    json!(format!("NOT ISBLANK({})", dax_column(&c.0, &c.1)))
                };
                json!({"role": self.role()?, "table": c.0, "filter_expression": f})
            }
            "role.remove" => json!({"name": self.role()?}),
            "role.rename" => json!({"name": self.role()?, "new_name": self.name()}),
            "role.duplicate" => json!({"name": self.role()?, "new_name": self.name()}),
            "role.set" => {
                json!({"name": self.role()?, "description": self.text(), "model_permission": self.r.one(&["read", "none"])})
            }
            "role.set_permission" => {
                let c = self.column()?;
                let mut p = json!({"role": self.role()?, "table": c.0, "metadata_permission": self.r.one(&["none", "read", "default"])});
                if self.r.chance(70) {
                    p["column"] = json!(c.1);
                }
                p
            }
            "perspective.add" => json!({"name": self.name(), "tables": [self.table()?]}),
            "perspective.set" => {
                let t = self.table()?;
                let of = vec![
                    ("new_name", json!(self.name())),
                    ("description", json!(self.text())),
                    ("tables", json!([t])),
                ];
                let p = json!({"name": self.listed("perspectives", "name")?});
                self.some(p, of)
            }
            "perspective.remove" => json!({"name": self.listed("perspectives", "name")?}),
            "culture.add" => json!({"name": self.r.one(&["fr-FR", "de-DE", "es-ES", "ja-JP"])}),
            "culture.remove" => json!({"name": self.listed("cultures", "name")?}),
            "culture.rename" => json!({"name": self.listed("cultures", "name")?, "new_name": "fr-CA"}),
            "translation.set" => {
                let object = match self.r.below(3) {
                    0 => json!({"table": self.table()?}),
                    1 => {
                        let c = self.column()?;
                        json!({"table": c.0, "column": c.1})
                    }
                    _ => json!({"measure": self.measure()?.1}),
                };
                let value = if self.r.chance(20) {
                    Value::Null
                } else {
                    json!(self.name())
                };
                json!({"culture": self.listed("cultures", "name")?, "object": object, "property": "caption", "value": value})
            }
            "translations.import" => {
                // the sheet translations.export writes, one of its cells filled
                let out = self.files.join(format!("sheet{}.csv", self.r.next()));
                self.read("translations.export", json!({"out": out}))?;
                let sheet = std::fs::read_to_string(&out).ok()?;
                let _ = std::fs::remove_file(&out);
                json!({"data": base64(fill_translation(&sheet, self.r.below(1000)).as_bytes()), "format": "csv"})
            }
            "dax.apply_define" => {
                let m = self.measure()?;
                json!({"query": format!("DEFINE\n    MEASURE {}[Defined {}] = {}\nEVALUATE {{1}}",
                    dax_table(&m.0), self.r.below(20), self.scalar()?)})
            }
            "model.refresh_schema" => {
                let tables: Vec<String> = self
                    .s
                    .model
                    .iter()
                    .flat_map(|m| m.tables.iter())
                    .filter(|t| {
                        t.partitions.iter().all(|p| {
                            p.source_type == "m" && !p.expression.iter().any(|e| e.contains("Sql.Database"))
                        })
                    })
                    .map(|t| t.name.clone())
                    .collect();
                json!({"tables": tables})
            }
            _ => unknown(id),
        })
    }

    fn annotation(&mut self, mut p: Value) -> Value {
        p["name"] = json!(format!("Note {}", self.r.below(3)));
        p["value"] = if self.r.chance(25) {
            Value::Null
        } else {
            json!(self.text())
        };
        p
    }

    fn partitions(&self, table: &str) -> Vec<String> {
        self.s
            .model
            .iter()
            .flat_map(|m| m.tables.iter())
            .filter(|t| t.name == table)
            .flat_map(|t| t.partitions.iter().map(|p| p.name.clone()))
            .collect()
    }

    fn relationship(&mut self) -> Option<String> {
        let r: Vec<String> = self
            .s
            .model
            .iter()
            .flat_map(|m| m.relationships.iter().map(|r| r.name.clone()))
            .collect();
        self.r.pick(&r)
    }

    /// The data of `table.import` and `table.set_data`.
    fn table_data(&mut self, p: &mut Value) -> Option<()> {
        match self.r.below(3) {
            0 => p["csv"] = json!(self.csv()),
            1 => p["m"] = json!(self.m_table()),
            _ => {
                let c = self.column()?;
                p["dax"] = json!(format!(
                    "SUMMARIZECOLUMNS({}, \"Rows\", COUNTROWS({}))",
                    dax_column(&c.0, &c.1),
                    dax_table(&c.0)
                ));
            }
        }
        Some(())
    }

    fn query_apply(&mut self) -> Option<Value> {
        let q = self.query()?;
        let of = vec![
            (
                "queries",
                json!([{"name": self.table_of("m")?, "expression": self.m_table()}, {"name": self.name(), "expression": self.m_table()}]),
            ),
            (
                "groups",
                json!([{"op": "add", "folder": format!("G {}", self.r.below(99))}]),
            ),
            (
                "moves",
                json!([{"name": q, "group": format!("H {}", self.r.below(9))}]),
            ),
            ("descriptions", json!([{"name": q, "description": self.text()}])),
            (
                "includes",
                json!([{"name": self.table_of("m")?, "include": self.r.chance(50)}]),
            ),
            ("order", json!([q])),
            ("refresh", json!(self.r.chance(70))),
        ];
        Some(self.some(json!({}), of))
    }

    fn report_params(&mut self, id: &str) -> Option<Value> {
        Some(match id {
            "report.new" => json!({}),
            "view.keep_drill" => {
                // the reader's drill it writes into the report
                let (p, v) = self.visual_where(|v| {
                    v.fields
                        .iter()
                        .filter(|b| b.role == "Rows" || b.role == "Category")
                        .count()
                        > 1
                })?;
                let step = self.r.one(&["drill_next", "drill_expand"]);
                self.read(
                    "view.interact",
                    json!({"action": step, "page": p, "visual": v.name}),
                )?;
                json!({"page": p, "visual": v.name})
            }
            "report.repair" => json!({}),
            "report.update_visuals" => json!({"dry_run": self.r.chance(20)}),
            "report.rebind" => {
                let (from, measure) = self.missing_field()?;
                let to = match self.measure() {
                    Some(m) if measure == self.r.chance(90) => dax_measure(&m.1),
                    _ => self.column_field()?,
                };
                json!({"from": from, "to": to})
            }
            "report.remove_reference" => self.fix("report.remove_reference")?,
            "report.apply" => {
                let f = self.any_field()?;
                let page = self.page()?;
                let mut p = json!({"spec": {"pages": [
                    {"key": format!("k{}", self.r.below(4)), "display_name": self.name(), "layout": "grid",
                     "visuals": [{"key": "a", "type": "tableEx", "fields": [{"role": "Values", "field": f}]},
                                 {"key": "b", "type": "card", "fields": [{"role": "Values", "field": self.value_field()?}]}]},
                    {"name": page, "width": 1000 + self.r.below(400)}]}});
                if self.r.chance(30) {
                    p["prune"] = json!("visuals");
                }
                p
            }
            "report.settings" => {
                let of = vec![
                    ("default_interaction", json!(self.r.one(&["highlight", "filter"]))),
                    ("export_data", json!("None")),
                    ("persistent_filters", json!(self.r.chance(50))),
                    ("filter_pane_visible", json!(self.r.chance(50))),
                    ("pages_position", json!("Bottom")),
                    ("query_limit", json!("Shared")),
                ];
                self.some(json!({}), of)
            }
            "report.pause_visuals" => json!({"paused": self.r.chance(60)}),
            "report.query_reduction" => {
                json!({"preset": self.r.one(&["query_reduction", "interactivity"])})
            }
            "report.add_apply_all_slicers" => {
                let p = json!({"page": self.page()?});
                self.place(p)
            }
            "report.turn_for_desktop" => json!({"on": self.r.chance(70)}),
            "report.filter" => self.condition()?,
            "report.clear_filters" => json!({"keep_cards": self.r.chance(50)}),
            "report_measure.add" => {
                json!({"table": self.table()?, "name": format!("Report {}", self.name()), "expression": self.scalar()?,
                       "format_string": self.r.one(FORMATS)})
            }
            "report_measure.set" => {
                let of = vec![
                    ("expression", json!(self.scalar()?)),
                    ("description", json!(self.text())),
                    ("hidden", json!(self.r.chance(50))),
                ];
                let p = json!({"name": self.report_measure()?});
                self.some(p, of)
            }
            "report_measure.remove" => json!({"name": self.report_measure()?}),
            "page.add" => {
                json!({"display_name": self.name(), "index": self.r.below(3), "width": 800 + self.r.below(600)})
            }
            "page.remove" => json!({"page": self.page()?}),
            "page.rename" => json!({"page": self.page()?, "display_name": self.name()}),
            "page.move" => {
                let n = self.pages().len();
                json!({"page": self.page()?, "index": self.r.below(n)})
            }
            "page.set_active" => json!({"page": self.page()?}),
            "page.set_landing" => {
                if self.r.chance(20) {
                    json!({"clear": true})
                } else {
                    json!({"page": self.page()?})
                }
            }
            "page.set_display_option" => {
                json!({"page": self.page()?, "display_option": self.r.one(&["FitToPage", "FitToWidth", "ActualSize"])})
            }
            "report.live_refresh" => {
                let seconds = self.r.below(3) * 30;
                if self.r.chance(50) {
                    json!({"seconds": seconds})
                } else {
                    json!({"seconds": seconds, "page": self.page()?})
                }
            }
            "page.set_direction" => {
                let (p, v) = self.several(1)?;
                let d = self.r.one(&["none", "auto", "ltr", "rtl"]);
                if self.r.chance(50) {
                    json!({"page": p, "direction": d})
                } else {
                    json!({"page": p, "direction": d, "visuals": v})
                }
            }
            "page.arrange" => json!({"page": self.page()?, "layout": self.r.one(&["shelf", "grid"])}),
            "page.format" => {
                let of = vec![
                    ("background_color", json!(self.color())),
                    ("background_transparency", json!(self.r.below(100))),
                    ("background_image", json!(format!("data:image/png;base64,{PNG}"))),
                    ("wallpaper_color", json!(self.color())),
                    ("size", json!(self.r.one(&["16:9", "4:3", "letter"]))),
                    ("vertical_alignment", json!("middle")),
                ];
                let p = json!({"page": self.page()?});
                self.some(p, of)
            }
            "page.format_filter_pane" => {
                let of = vec![
                    ("background_color", json!(self.color())),
                    ("border", json!(self.r.chance(50))),
                    ("transparency", json!(self.r.below(100))),
                ];
                let p = json!({"page": self.page()?, "card": self.r.one(&["pane", "available", "applied"])});
                self.some(p, of)
            }
            "page.filter" => {
                let mut p = self.condition()?;
                p["page"] = json!(self.page()?);
                p
            }
            "page.clear_filters" => json!({"page": self.page()?, "keep_cards": self.r.chance(50)}),
            "page.set_type" => match self.r.below(3) {
                0 => json!({"page": self.page()?, "type": "tooltip"}),
                1 => json!({"page": self.page()?, "type": "report"}),
                _ => {
                    json!({"page": self.page()?, "type": "drillthrough", "fields": [self.column_field()?], "back_button": self.r.chance(50),
                           "hidden": self.r.chance(50)})
                }
            },
            "page.interactions" => {
                let (p, v) = self.several(2)?;
                json!({"page": p, "rules": [{"source": v[0], "target": v[1],
                       "type": self.r.one(&["filter", "highlight", "none", "default"])}], "clear": self.r.chance(20)})
            }
            "filter.order" => {
                let mut p = match self.r.below(3) {
                    0 => json!({"level": "report"}),
                    1 => json!({"level": "page", "page": self.page()?}),
                    _ => {
                        let mut p = self.at()?;
                        p["level"] = json!("visual");
                        p
                    }
                };
                p["sort"] = json!(self.r.one(&["ascending", "descending", "custom"]));
                p
            }
            "filter.move" => {
                // a card on a column, of a page or of the whole report
                let r = self.s.report.as_ref()?;
                let own = r
                    .pages
                    .iter()
                    .map(|p| (Some(p.name.clone()), p.filter_config.as_ref()));
                let cards: Vec<(Option<String>, String)> = std::iter::once((None, r.filter_config.as_ref()))
                    .chain(own)
                    .flat_map(|(page, config)| {
                        let list = config.and_then(|c| c["filters"].as_array()).cloned();
                        list.unwrap_or_default().into_iter().filter_map(move |c| {
                            let column = c.pointer("/field/Column")?;
                            let table = column.pointer("/Expression/SourceRef/Entity")?.as_str()?;
                            let field = dax_column(table, column["Property"].as_str()?);
                            Some((page.clone(), field))
                        })
                    })
                    .collect();
                let (page, field) = self.r.pick(&cards)?;
                match page {
                    Some(p) => json!({"level": "page", "page": p, "field": field, "to_level": "report"}),
                    None => {
                        json!({"level": "report", "field": field, "to_level": "page", "to_page": self.page()?})
                    }
                }
            }
            "bookmark.capture" => {
                json!({"display_name": self.name(), "data": self.r.chance(80), "display": self.r.chance(80), "current_page": self.r.chance(50)})
            }
            "bookmark.update" | "bookmark.remove" | "bookmark.apply" => {
                json!({"bookmark": self.bookmark(false)?})
            }
            "bookmark.set" => {
                let of = vec![
                    ("display_name", json!(self.name())),
                    ("data", json!(self.r.chance(50))),
                    ("display", json!(self.r.chance(50))),
                    ("index", json!(self.r.below(3))),
                ];
                let p = json!({"bookmark": self.bookmark(false)?});
                self.some(p, of)
            }
            "bookmark.group" => {
                json!({"bookmarks": [self.bookmark(false)?], "display_name": self.name()})
            }
            "bookmark.ungroup" => json!({"group": self.bookmark(true)?}),
            "bookmark.rename_group" => json!({"group": self.bookmark(true)?, "display_name": self.name()}),
            "theme.set" => {
                if self.r.chance(40) {
                    let list = self.read("theme.get", json!({}))?;
                    let ids: Vec<String> = list["builtin"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str().or_else(|| x["id"].as_str()).map(str::to_string))
                        .collect();
                    json!({"builtin": self.r.pick(&ids)?})
                } else {
                    json!({"theme": {"name": self.name(), "dataColors": [self.color(), "#445566"], "background": "#FFFFFF"}, "force": true})
                }
            }
            "identity.apply" => {
                let mut p = json!({"others": self.r.chance(50)});
                if self.r.chance(70) {
                    p["name"] = json!(self.identity()?);
                } else {
                    p["settings"] = json!({"fills": {"color1": self.color()}, "title": {"show": true}});
                }
                p
            }
            "zones.same" => {
                let (p, v, mates) = self.ours()?;
                let from = self.r.pick(&mates)?;
                json!({"page": p, "visual": v, "as": from})
            }
            "zones.align" => {
                let (p, v, mates) = self.ours()?;
                json!({"page": p, "visual": v, "visuals": [self.r.pick(&mates)?]})
            }
            "identity.save" => json!({"name": self.name(), "settings": {"fills": {"kind": "hatched"}}}),
            "identity.delete" => json!({"name": self.identity()?}),
            "identity.import" => json!({"path": self.file("identity.json"), "name": self.name()}),
            "theme.import" => json!({"path": self.file("theme.json")}),
            "theme.remove" => json!({}),
            "theme.set_colors" => {
                let of = vec![
                    ("data_colors", json!([self.color(), self.color()])),
                    ("background", json!(self.color())),
                    ("foreground", json!("#101010")),
                    ("good", json!(self.color())),
                ];
                self.some(json!({}), of)
            }
            "theme.set_text_classes" => {
                let of = vec![
                    (
                        "title",
                        json!({"font_size": 10 + self.r.below(20), "color": self.color()}),
                    ),
                    ("label", json!({"font_face": "Arial"})),
                    ("callout", Value::Null),
                ];
                self.some(json!({}), of)
            }
            "theme.set_visual_style" => {
                json!({"visual_type": self.r.one(&["*", "card"]), "object": "title", "property": "fontSize", "value": 8 + self.r.below(20)})
            }
            "theme.customize" => {
                json!({"name": self.name(), "good": self.color(), "styles": [
                    {"visual_type": "*", "object": "background", "property": "show", "value": self.r.chance(50)}]})
            }
            "theme.from_visual" => self.at()?,
            _ => unknown(id),
        })
    }

    /// An identity the report keeps when there is one, else a ready one.
    fn identity(&mut self) -> Option<String> {
        let l = self.read("identity.list", json!({}))?;
        let names: Vec<String> = l["identities"]
            .as_array()?
            .iter()
            .filter_map(|i| i["name"].as_str().map(str::to_string))
            .collect();
        self.r.pick(&names)
    }

    fn report_measure(&mut self) -> Option<String> {
        let l = self.read("report_measure.list", json!({}))?;
        let names: Vec<String> = l["measures"]
            .as_array()?
            .iter()
            .filter_map(|m| m["name"].as_str().map(str::to_string))
            .collect();
        self.r.pick(&names)
    }

    /// A field a visual shows and the model does not have (after a removal or a rename that left the
    /// report alone), and whether it is a measure.
    fn missing_field(&mut self) -> Option<(String, bool)> {
        let f = self.fields();
        let missing: Vec<(String, bool)> =
            self.pages()
                .iter()
                .flat_map(|p| &p.visuals)
                .flat_map(|v| &v.fields)
                .filter_map(|b| match &b.field {
                    FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
                        (!f.columns.iter().any(|c| &c.0 == table && &c.1 == column))
                            .then(|| (dax_column(table, column), false))
                    }
                    FieldRef::Measure { table, measure } => (!f.measures.iter().any(|m| &m.1 == measure))
                        .then(|| (dax_column(table, measure), true)),
                    FieldRef::Other { .. } => None,
                })
                .collect();
        self.r.pick(&missing)
    }

    fn visual_params(&mut self, id: &str) -> Option<Value> {
        Some(match id {
            "visual.icons" => {
                let (p, v, _) = self.ours()?;
                let of = vec![
                    (
                        "rules",
                        json!([{"if": "over", "n": self.r.below(50), "icon": "arrow-up"}]),
                    ),
                    ("size", json!(60 + self.r.below(300))),
                    ("clear", json!(self.r.chance(30))),
                ];
                self.some(json!({"page": p, "visual": v, "others": "sun"}), of)
            }
            "visual.group_points" => {
                let mut p = self.points()?;
                if self.r.chance(50) {
                    p["group"] = json!(self.name());
                }
                p
            }
            "visual.group_dates" => {
                let mut p = self.binding(|f| matches!(f, FieldRef::Column { .. }))?;
                p["unit"] = json!(self.r.one(&["year", "month", "day", "hour"]));
                p
            }
            "visual.include" | "visual.exclude" => self.points()?,
            "visual.expand" => {
                let (p, v) = self.visual_where(|v| {
                    v.visual_type.as_deref() == Some("pivotTable")
                        && v.fields.iter().filter(|b| b.role == "Rows").count() > 1
                })?;
                match self.r.below(3) {
                    0 => json!({"page": p, "visual": v.name, "all": true, "collapse": self.r.chance(30)}),
                    1 => json!({"page": p, "visual": v.name, "level": 0}),
                    _ => {
                        json!({"page": p, "visual": v.name, "step": self.r.one(&["expand_all", "next", "up"])})
                    }
                }
            }
            "visual.set_events" | "visual.add_event" | "visual.edit_event" | "visual.remove_event" => {
                let mut p = self.at_where(|v| {
                    v.visual_type
                        .as_deref()
                        .is_some_and(|t| t.starts_with("bicraftLineAreaPlus"))
                })?;
                if id == "visual.set_events" {
                    let m = self.s.model.as_ref()?;
                    let made = m.tables.iter().find(|t| t.name.starts_with("Events"))?;
                    p["table"] = json!(made.name);
                } else if id != "visual.add_event" {
                    let m = self.s.model.as_ref()?;
                    let made = m
                        .tables
                        .iter()
                        .find(|t| t.name.starts_with("Events"))?
                        .name
                        .clone();
                    let t = self.read("table.entered_data", json!({"name": made}))?;
                    let rows = t["rows"].as_array()?;
                    let row = rows.get(self.r.below(rows.len().max(1)))?;
                    // (date, title, in the order of the columns)
                    let at = |n: &str| t["columns"].as_array()?.iter().position(|c| c["name"] == n);
                    p["event"] = row[at("Title")?].clone();
                    p["on"] = json!(row[at("Date")?].as_str()?.get(..10)?);
                    if id == "visual.edit_event" {
                        p["title"] = json!(self.text());
                    }
                } else {
                    p["date"] = json!(format!("2025-01-{:02}", 1 + self.r.below(28)));
                    p["title"] = json!(self.text());
                }
                p
            }
            "visual.toggle_node" => {
                let mut p = self.at_where(|v| {
                    v.visual_type
                        .as_deref()
                        .is_some_and(|t| t.starts_with("bicraftOrgChart"))
                })?;
                p["id"] = json!(self.r.below(4).to_string());
                p
            }
            "visual.import_custom" => json!({"path": self.file("tiny.pbiviz")}),
            "visual.remove_custom" => {
                let l = self.read("report.custom_visuals", json!({}))?;
                let names: Vec<String> = l["embedded"]
                    .as_array()?
                    .iter()
                    .filter_map(|v| v["name"].as_str().map(str::to_string))
                    .collect();
                json!({"name": self.r.pick(&names)?, "force": true})
            }
            "visual.set_spec" => {
                let t = self.read("visual.spec_template", json!({}))?;
                let mut p = self.at_type(&[
                    "clusteredColumnChart",
                    "clusteredBarChart",
                    "lineChart",
                    "tableEx",
                ])?;
                p["spec"] = t["spec"].clone();
                p
            }
            "visual.set_bicraft_visual" => {
                let mut p = self.at_type(&[
                    "clusteredColumnChart",
                    "clusteredBarChart",
                    "lineChart",
                    "tableEx",
                ])?;
                p["kind"] = json!(self.r.one(&["histogram", "bullet", "box_plot", "dumbbell"]));
                p
            }
            "visual.fix_query_refs" => self.fix("visual.fix_query_refs")?,
            "visual.add" => {
                let ty = self.r.below(VISUALS.len() + 3);
                let (name, columns, values) = match VISUALS.get(ty) {
                    Some(v) => *v,
                    None => self.r.one(&[
                        ("bicraftSpec", &["category"][..], &["values"][..]),
                        ("bicraftOrgChart", &["id", "parent", "label"][..], &["value"][..]),
                        ("bicraftHistogram", &["values"][..], &[][..]),
                    ]),
                };
                let fields = self.bindings(columns, values);
                json!({"page": self.page()?, "visual_type": name, "x": self.r.below(800), "y": self.r.below(400),
                       "width": 150 + self.r.below(300), "height": 120 + self.r.below(250), "fields": fields})
            }
            "visual.set_position" => {
                let of = vec![
                    ("x", json!(self.r.below(900))),
                    ("y", json!(self.r.below(500))),
                    ("width", json!(100 + self.r.below(300))),
                    ("height", json!(100 + self.r.below(300))),
                    ("z", json!(self.r.below(9000))),
                ];
                let p = self.at()?;
                self.some(p, of)
            }
            "visual.place" => {
                let mut p = self.at()?;
                p["col"] = json!(self.r.below(8));
                p["row"] = json!(self.r.below(6));
                p["col_span"] = json!(1 + self.r.below(4));
                p
            }
            "visual.bind" => {
                let (p, v, i) = self.bound()?;
                json!({"page": p, "visual": v.name, "role": v.fields[i].role, "field": self.any_field()?, "index": self.r.below(2)})
            }
            "visual.unbind" => self.binding(|_| true)?,
            "visual.move_field" => {
                // the fields of one role, in another order
                let (p, v) = self.visual_where(|v| {
                    v.fields
                        .iter()
                        .any(|b| v.fields.iter().filter(|x| x.role == b.role).count() > 1)
                })?;
                let role = v
                    .fields
                    .iter()
                    .map(|b| &b.role)
                    .find(|r| v.fields.iter().filter(|x| x.role == **r).count() > 1)?;
                json!({"page": p, "visual": v.name, "role": role, "index": 0, "to_index": 1})
            }
            "visual.set_aggregation" => {
                let mut p =
                    self.binding(|f| matches!(f, FieldRef::Aggregation { .. } | FieldRef::Column { .. }))?;
                p["aggregation"] = self
                    .r
                    .one(&[Some("Sum"), Some("Max"), Some("Count"), None])
                    .map_or(Value::Null, |a| json!(a));
                p
            }
            "visual.set_type" => {
                let mut p = self.at_where(|v| !v.fields.is_empty())?;
                p["visual_type"] = json!(self.r.one(VISUALS).0);
                p
            }
            "visual.rename_field" => {
                let mut p = self.binding(|_| true)?;
                p["name"] = if self.r.chance(20) {
                    Value::Null
                } else {
                    json!(self.name())
                };
                p
            }
            "visual.show_value_as" => {
                let mut p =
                    self.binding(|f| matches!(f, FieldRef::Aggregation { .. } | FieldRef::Measure { .. }))?;
                p["as"] = json!(self.r.one(&["percent_of_grand_total", "none"]));
                p
            }
            "visual.show_items_no_data" => {
                let mut p = self.binding(|f| matches!(f, FieldRef::Column { .. }))?;
                p.as_object_mut()?.remove("index");
                p["show"] = json!(self.r.chance(70));
                p
            }
            "visual.set_data_format" => {
                let mut p =
                    self.binding(|f| matches!(f, FieldRef::Aggregation { .. } | FieldRef::Measure { .. }))?;
                p["type"] =
                    json!(
                        self.r
                            .one(&["auto", "general", "whole", "decimal", "percentage", "currency"])
                    );
                p
            }
            "visual.add_sparkline" => {
                let mut p = self.at_type(&["tableEx", "pivotTable"])?;
                p["y"] = json!(self.value_field()?);
                p["x"] = json!(self.column_field()?);
                p["color"] = json!(self.color());
                p
            }
            "visual.edit_sparkline" => {
                let mut p = self.at_where(|v| {
                    v.fields
                        .iter()
                        .any(|b| matches!(&b.field, FieldRef::Other { raw } if raw.to_string().contains("SparklineData")))
                })?;
                p["index"] = json!(0);
                p["color"] = json!(self.color());
                p["chart_type"] = json!(self.r.one(&["line", "column"]));
                p
            }
            "visual.calculation.add" => {
                let mut p = self.at_type(&["tableEx", "pivotTable", "clusteredColumnChart", "lineChart"])?;
                p["expression"] = json!(self.r.one(&["1 + 1", "ROWNUMBER()"]));
                p["name"] = json!(self.name());
                p
            }
            "visual.calculation.set" | "visual.calculation.remove" => {
                let (p, v) = self.visual_where(|v| {
                    v.fields
                        .iter()
                        .any(|b| bicraft_engine::bicraft_report::query::visual_calc(&b.field).is_some())
                })?;
                let name = v
                    .fields
                    .iter()
                    .find_map(|b| bicraft_engine::bicraft_report::query::visual_calc(&b.field))?
                    .name
                    .to_string();
                let mut out = json!({"page": p, "visual": v.name, "name": name});
                if id.ends_with("set") {
                    let of = vec![
                        ("expression", json!(format!("{} + 1", self.r.below(50)))),
                        ("new_name", json!(self.name())),
                        ("hidden", json!(self.r.chance(50))),
                    ];
                    out = self.some(out, of);
                }
                out
            }
            "visual.bind_hierarchy" => {
                let (t, h) = self.hierarchy()?;
                let mut p = self.at_type(&["pivotTable", "clusteredColumnChart", "tableEx"])?;
                let (page, name) = (p["page"].as_str()?.to_string(), p["visual"].as_str()?.to_string());
                let ty = self
                    .visual_where(|v| v.name == name)
                    .and_then(|(_, v)| v.visual_type)?;
                let _ = page;
                p["role"] = json!(match ty.as_str() {
                    "pivotTable" => "Rows",
                    "tableEx" => "Values",
                    _ => "Category",
                });
                p["table"] = json!(t);
                p["hierarchy"] = json!(h);
                p
            }
            "textbox.add" => {
                let p = json!({"page": self.page()?, "text": self.text()});
                self.place(p)
            }
            "textbox.set" => {
                let mut p = self.at_type(&["textbox"])?;
                p["paragraphs"] = json!([{"align": "center", "runs": [{"text": self.name(), "bold": true, "color": self.color()},
                    {"value": self.value_field()?}]}]);
                p
            }
            "image.add" => {
                let p = json!({"page": self.page()?, "data": self.image(), "name": format!("pic{}", self.r.below(3)),
                    "scaling": self.r.one(&["normal", "fit", "fill"])});
                self.place(p)
            }
            "image.set" => {
                let mut p = self.at_type(&["image"])?;
                p["data"] = json!(self.image());
                p["name"] = json!(format!("set{}", self.r.below(3)));
                p
            }
            "shape_map.set_map" => {
                let mut p = self.at_type(&["shapeMap"])?;
                if self.r.chance(25) {
                    p["remove"] = json!(true);
                } else {
                    p["name"] = json!("Square");
                    p["data"] = json!(
                        json!({"type": "FeatureCollection", "features": [{"type": "Feature", "id": "A",
                        "properties": {"name": "A"}, "geometry": {"type": "Polygon",
                        "coordinates": [[[0, 0], [0, 2], [2, 2], [2, 0], [0, 0]]]}}]})
                        .to_string()
                    );
                }
                p
            }
            "button.add" => {
                let p = json!({"page": self.page()?, "kind": self.r.one(&["back", "blank", "bookmark", "page_navigator", "reset", "clear_all_slicers"])});
                self.place(p)
            }
            "shape.add" => {
                let p = json!({"page": self.page()?, "shape": self.r.one(&["rectangle", "oval", "line", "heart"])});
                self.place(p)
            }
            "icon.add" => {
                let p = json!({"page": self.page()?, "icon": self.r.one(&["house", "star", "user"]), "theme_color": self.r.below(4)});
                self.place(p)
            }
            "icon.set" => {
                // an image whose file is an icon's drawing
                let icons: Vec<String> = self
                    .s
                    .report
                    .iter()
                    .flat_map(|r| &r.resources)
                    .filter(|r| String::from_utf8_lossy(&r.bytes).contains("Lucide icon"))
                    .filter_map(|r| r.path.rsplit('/').next().map(str::to_string))
                    .collect();
                let mut p = self.at_where(|v| {
                    v.visual_extra
                        .values()
                        .any(|x| icons.iter().any(|i| x.to_string().contains(i)))
                })?;
                p["icon"] = json!(self.r.one(&["house", "star", "user"]));
                p["color"] = json!(self.color());
                p
            }
            "visual.set_action" => {
                let mut p = self.at_type(&["actionButton", "image", "shape"])?;
                match self.r.below(4) {
                    0 => p["type"] = json!("back"),
                    1 => {
                        p["type"] = json!("page_navigation");
                        p["destination"] = json!(self.page()?);
                    }
                    2 => {
                        p["type"] = json!("web_url");
                        p["url"] = json!("https://example.com/a?b=c&d");
                    }
                    _ => p["type"] = json!("none"),
                }
                p
            }
            "visual.remove" => self.at()?,
            "visual.set_title" => {
                let of = vec![
                    ("title", json!(self.text())),
                    ("font_size", json!(8 + self.r.below(20))),
                    ("color", json!(self.color())),
                    ("bold", json!(true)),
                ];
                let p = self.at()?;
                self.some(p, of)
            }
            "visual.set_sort" => {
                let (p, v, i) = self.bound()?;
                let f = match &v.fields[i].field {
                    FieldRef::Column { table, column } => dax_column(table, column),
                    FieldRef::Measure { measure, .. } => dax_measure(measure),
                    FieldRef::Aggregation {
                        table,
                        column,
                        function,
                    } => format!("{function}({})", dax_column(table, column)),
                    FieldRef::Other { .. } => return None,
                };
                json!({"page": p, "visual": v.name, "field": f, "direction": self.r.one(&["asc", "desc"])})
            }
            "visual.add_analysis" => {
                let p = self.points()?;
                let mut out =
                    json!({"page": p["page"], "visual": p["visual"], "point": p["points"][0].clone()});
                out["kind"] = json!("distribution");
                out
            }
            "visual.filter" => {
                let mut p = self.condition()?;
                let at = self.at_where(|v| !v.fields.is_empty())?;
                p["page"] = at["page"].clone();
                p["visual"] = at["visual"].clone();
                p
            }
            "visual.clear_filters" => {
                let mut p = self.at()?;
                p["keep_cards"] = json!(self.r.chance(50));
                p
            }
            "visual.format" => {
                let of = vec![
                    ("background", json!({"show": true, "color": self.color()})),
                    ("border", json!(self.r.chance(50))),
                    ("padding", json!(self.r.below(20))),
                    ("alt_text", json!(self.text())),
                    ("subtitle", json!(self.name())),
                    ("shadow", json!({"show": true})),
                    ("legend", json!(self.r.chance(50))),
                    ("data_labels", json!({"show": true, "font_size": 12})),
                ];
                let p = self.at()?;
                self.some(p, of)
            }
            "visual.axis" => {
                let mut p = self.at_type(&[
                    "clusteredColumnChart",
                    "clusteredBarChart",
                    "lineChart",
                    "areaChart",
                ])?;
                p["axis"] = json!(self.r.one(&["x", "y"]));
                let of = vec![
                    ("show", json!(self.r.chance(50))),
                    ("title", json!(self.name())),
                    ("font_size", json!(8 + self.r.below(10))),
                    ("invert", json!(true)),
                ];
                self.some(p, of)
            }
            "visual.analytics" => {
                let mut p = self.at_type(&[
                    "clusteredColumnChart",
                    "clusteredBarChart",
                    "lineChart",
                    "areaChart",
                ])?;
                p["lines"] = match self.r.below(3) {
                    0 => json!([]),
                    1 => json!([{"kind": "constant", "value": self.r.below(9), "label": self.name()}]),
                    _ => json!([{"kind": "average", "color": self.color()}]),
                };
                p
            }
            "visual.small_multiples" => {
                let mut p = self.at_type(&[
                    "clusteredColumnChart",
                    "clusteredBarChart",
                    "lineChart",
                    "areaChart",
                ])?;
                if self.r.chance(20) {
                    p["field"] = Value::Null;
                } else {
                    p["field"] = json!(self.column_field()?);
                    p["rows"] = json!(1 + self.r.below(3));
                }
                p
            }
            "visual.tooltip_page" => {
                let mut p = self.at_where(|v| !v.fields.is_empty())?;
                p["tooltip_page"] = match self.r.below(4) {
                    0 => json!("none"),
                    1 => json!("default"),
                    _ => json!(self.page()?),
                };
                p
            }
            "slicer.set_sync" => {
                let (p, v) = self.slicer()?;
                let g = if self.r.chance(20) {
                    Value::Null
                } else {
                    json!(self.name())
                };
                json!({"page": p, "visual": v.name, "group": g})
            }
            "visual.drill_filter" => {
                let mut p = self.at_where(|v| !v.fields.is_empty())?;
                p["apply_to"] = json!(self.r.one(&["page", "visual", "default"]));
                p
            }
            "visual.order" => {
                let (p, v) = self.several(1)?;
                json!({"page": p, "visuals": v, "to": self.r.one(&["front", "back", "forward", "backward"])})
            }
            "visual.set_hidden" => {
                let mut p = self.at()?;
                p["hidden"] = json!(self.r.chance(60));
                p
            }
            "visual.rename_group" => {
                let (p, v) = self.visual_where(is_group)?;
                json!({"page": p, "group": v.name, "display_name": self.name()})
            }
            "visual.tab_order" => {
                let (p, mut v) = self.several(1)?;
                v.reverse();
                json!({"page": p, "visuals": v})
            }
            "visual.cut" => self.at()?,
            "visual.paste" => {
                let at = self.at()?;
                let clip = self.read("visual.copy", at)?;
                json!({"page": self.page()?, "clip": clip})
            }
            "visual.replace_fields" => {
                let mut p = self.at_where(|v| !v.fields.is_empty())?;
                let clip = self.read("visual.copy", p.clone())?;
                let fields: Vec<&Value> = clip["fields"].as_array()?.iter().collect();
                if fields.is_empty() {
                    return None;
                }
                let from = self.r.one(&fields);
                let to = match from["kind"].as_str() {
                    _ if self.r.chance(20) => None,
                    Some("measure") => Some(self.value_field()?),
                    _ => Some(self.column_field()?),
                };
                p["fields"] = json!([{"from": from["field"], "to": to}]);
                p
            }
            "visual.copy_format" => {
                let (p, v) = self.several(2)?;
                json!({"page": p, "from": v[0], "to": [v[1]]})
            }
            "visual.duplicate" => self.at()?,
            "visual.move" => {
                let (p, v) = self.several(1)?;
                let moves: Vec<Value> = v
                    .iter()
                    .map(|v| json!({"visual": v, "x": self.r.below(700), "y": self.r.below(400)}))
                    .collect();
                json!({"page": p, "visuals": moves})
            }
            "visual.align" => {
                let (p, v) = self.several(1)?;
                json!({"page": p, "visuals": v, "to": self.r.one(&["left", "center", "bottom", "middle", "right", "top"])})
            }
            "visual.group" => {
                let (p, v) = self.several(2)?;
                json!({"page": p, "visuals": v, "display_name": self.name()})
            }
            "visual.ungroup" => {
                let (p, v) = self.visual_where(is_group)?;
                json!({"page": p, "visual": v.name})
            }
            "visual.mobile" => {
                let mut p = self.at()?;
                if self.r.chance(20) {
                    p["layout"] = Value::Null;
                } else {
                    p["x"] = json!(self.r.below(100));
                    p["y"] = json!(self.r.below(400));
                    p["width"] = json!(100 + self.r.below(200));
                    p["height"] = json!(60 + self.r.below(200));
                }
                p
            }
            "visual.mobile_format" => {
                // a visual on the phone layout has a mobile.json
                let on: Vec<String> = self
                    .s
                    .report
                    .iter()
                    .flat_map(|r| &r.resources)
                    .filter(|r| r.path.ends_with("/mobile.json"))
                    .map(|r| r.path.clone())
                    .collect();
                let mut p = self.at_where(|v| on.iter().any(|p| p.contains(&format!("/{}/", v.name))))?;
                if self.r.chance(20) {
                    p["clear"] = json!(true);
                } else {
                    p["title"] = json!({"text": self.name(), "font_size": 9});
                    p["background"] = json!({"show": true, "color": self.color()});
                }
                p
            }
            "visual.mobile_auto" | "visual.mobile_remove_all" => json!({"page": self.page()?}),
            "visual.series" => {
                let (p, v) = self.visual_where(|v| {
                    v.visual_type.as_deref().is_some_and(|t| t.ends_with("Chart"))
                        && v.fields
                            .iter()
                            .any(|b| matches!(b.field, FieldRef::Measure { .. }))
                })?;
                let m = v.fields.iter().find_map(|b| match &b.field {
                    FieldRef::Measure { measure, .. } => Some(measure.clone()),
                    _ => None,
                })?;
                json!({"page": p, "visual": v.name, "target": dax_measure(&m), "color": self.color()})
            }
            "visual.heat_grid" => {
                let (rows, columns) = (self.column_field()?, self.column_field()?);
                if rows == columns {
                    return None;
                }
                json!({"page": self.page()?, "rows": rows, "columns": columns, "measure": self.value_field()?,
                       "totals": self.r.chance(50)})
            }
            "visual.conditional" => {
                let mut p = self.at_type(&["tableEx", "pivotTable", "card", "clusteredColumnChart"])?;
                let f = self.value_field()?;
                p["target"] = json!(self.r.one(&["title_color", "visual_background", "border_color"]));
                p["rule"] = json!({"gradient": {"field": f, "min": {"color": self.color()}, "max": {"color": "#000000"}}});
                p
            }
            _ => unknown(id),
        })
    }

    fn at_where(&mut self, keep: impl Fn(&Visual) -> bool) -> Option<Value> {
        let (p, v) = self.visual_where(keep)?;
        Some(json!({"page": p, "visual": v.name}))
    }

    fn image(&mut self) -> String {
        if self.r.chance(50) {
            format!("data:image/png;base64,{PNG}")
        } else {
            format!("data:image/svg+xml;base64,{SVG}")
        }
    }
}

fn is_group(v: &Visual) -> bool {
    v.visual_type.is_none()
}

/// The names of the bookmarks (or groups) `bookmark.list` answers.
fn collect_bookmarks(v: &Value, group: bool, out: &mut Vec<String>, depth: usize) {
    if depth > 6 {
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|x| collect_bookmarks(x, group, out, depth + 1)),
        Value::Object(o) => {
            if let Some(n) = o.get("name").and_then(Value::as_str) {
                let is = o.contains_key("bookmarks") || o.contains_key("children");
                if is == group {
                    out.push(n.to_string());
                }
            }
            for k in ["bookmarks", "children", "groups"] {
                if let Some(x) = o.get(k) {
                    collect_bookmarks(x, group, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

/// The parameters of the fixes named `command` a check proposes.
fn find_fixes(v: &Value, command: &str) -> Vec<Value> {
    match v {
        Value::Array(a) => a.iter().flat_map(|x| find_fixes(x, command)).collect(),
        Value::Object(o) => {
            if o.get("command").and_then(Value::as_str) == Some(command) {
                return o.get("params").cloned().into_iter().collect();
            }
            o.values().flat_map(|x| find_fixes(x, command)).collect()
        }
        _ => Vec::new(),
    }
}

/// The exported translation sheet with one more translation in it: its last column's first
/// empty cell.
fn fill_translation(csv: &str, n: usize) -> String {
    let mut done = false;
    csv.lines()
        .enumerate()
        .map(|(i, l)| {
            if i > 0 && !done && l.ends_with(',') {
                done = true;
                format!("{l}Traduction {n}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn unknown(id: &str) -> ! {
    panic!("`{id}` changes the session: draw its parameters here, or say in NOT_UNDONE why undo leaves it")
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

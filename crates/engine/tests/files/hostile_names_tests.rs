//! Names nobody expects, everywhere a name goes: one program of commands makes a model and a report
//! twice, with plain names and with names hard to write (brackets, quotes, slashes, emoji, accents in
//! two forms, words of DAX and M, names Windows reserves, 260 characters, nothing at all), some made
//! under another name and renamed. A name is taken as it is, or refused by a message that says which
//! and why before anything changes; then the two sessions must answer the same, to queries, in
//! visuals, for a role, in exports, and once saved as every kind of file and opened again.
//!
//! `BICRAFT_GENERATED_SEED=N` runs one case, `BICRAFT_GENERATED_CASES=N` more of them
//! (`testsupport/gen_values.rs`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::gen_run::{dax_member, dax_table};
use crate::gen_values::{self, Rng};
use crate::mac_names;
use crate::tempdir::TempDir;

/// Names beside those of `gen_values::NAMES`.
const MORE: &[&str] = &[
    "",
    " ",
    "a''b",
    "a]]b",
    "[[",
    "]",
    "'",
    "a\nb",
    "a\tb",
    "a\r\nb",
    "a%b",
    "100%",
    "%41",
    "<b>x</b>",
    "&amp;",
    "a#(lf)b",
    "#\"x\"",
    "SUM",
    "EVALUATE",
    "VAR",
    "RETURN",
    "let",
    "in",
    "each",
    "type",
    "#shared",
    "error",
    "Date",
    "Measure",
    "aux.txt",
    "NUL",
    "COM\u{b9}",
    "20240101",
    "3.14",
    "\u{130}i\u{131}I",
    "\u{2067}\u{05d0}(1)\u{2069}",
    "\u{65e5} \u{672c}",
    "$1",
    "${name}",
    "{0}",
    "=1+1",
    "@x",
    "-x",
    "a;b|c",
    "~",
    "\u{200b}",
    "</script><b>x",
    "<!--",
    "]]>",
    "&lt;",
    "a,b",
    "_x0041_",
    "\u{ffff}",
    "\u{e000}",
];

fn hostile(rng: &mut Rng) -> String {
    match rng.below(14) {
        0..=6 => (*rng.pick(MORE)).to_string(),
        7 => "x".repeat(260),
        8 => "\u{e9}\u{1f600}".repeat(130),
        _ => gen_values::name(rng),
    }
}

/// The names of one case: each object's key, and the name it has.
type Names = BTreeMap<&'static str, String>;

/// Every object the program names.
const KEYS: &[&str] = &[
    "Dim",
    "Key",
    "Label",
    "Order",
    "Fact",
    "FKey",
    "Amount",
    "Calc",
    "Rel",
    "Hier",
    "Lev",
    "Total",
    "Share",
    "Role",
    "Persp",
    "Group",
    "Item",
    "Param",
    "Shared",
    "Query",
    "Diagram",
    "Folder",
    "One",
    "Two",
    "Through",
    "Title",
    "Shown",
    "VisCalc",
    "ReportM",
    "Mark",
    "MarkGroup",
    "Sync",
    "VisGroup",
    "Theme",
    "Tab",
    "Days",
    "When",
    "Live",
    "LiveOf",
];

struct Run {
    s: Session,
    names: Names,
    /// What the names are to be; a refused one becomes its key.
    wanted: Names,
    /// Which objects are made under another name first.
    renamed: Vec<&'static str>,
    refused: Vec<(&'static str, String, String)>,
}

fn shows(message: &str, name: &str) -> bool {
    let head: String = name.trim().chars().take(20).collect();
    let debug = format!("{head:?}");
    // two names equal but for case: the message names the one that is there
    let message = message.to_lowercase();
    [head.as_str(), debug.trim_matches('"')]
        .iter()
        .any(|n| message.contains(&n.to_lowercase()))
}

impl Run {
    fn n<'a>(&'a self, key: &'a str) -> &'a str {
        self.names.get(key).map_or(key, String::as_str)
    }
    fn t(&self, key: &str) -> String {
        dax_table(self.n(key))
    }
    fn c(&self, table: &str, key: &str) -> String {
        self.t(table) + &dax_member(self.n(key))
    }
    fn m(&self, key: &str) -> String {
        dax_member(self.n(key))
    }

    fn go(&mut self, id: &str, p: Value) -> Result<Value, String> {
        self.s
            .execute(id, &p)
            .map_err(|e| format!("{id} refused: {e}\n  {p}\n  names {:?}", self.odd()))
    }

    /// The names that are not plain, the long ones cut.
    fn odd(&self) -> String {
        let odd = self
            .names
            .iter()
            .filter(|(k, v)| **k != **v && !VISUALS.contains(k));
        let odd = odd.map(|(k, v)| format!("{k} {:?}", v.chars().take(24).collect::<String>()));
        odd.collect::<Vec<_>>().join(", ")
    }

    /// Runs `command` with the name of `key`; when it is refused, checks the message and the session,
    /// and runs it again with a plain name.
    fn named(
        &mut self,
        key: &'static str,
        command: impl Fn(&Run, &str) -> (&'static str, Value),
    ) -> Result<Value, String> {
        let command = |r: &Run, n: &str| {
            let (id, mut p) = command(r, n);
            if matches!(
                id,
                "table.rename" | "column.rename" | "measure.rename" | "hierarchy.set"
            ) {
                p["update_report"] = json!(true);
            }
            (id, p)
        };
        let name = self.wanted.get(key).cloned().unwrap_or_else(|| key.to_string());
        let (id, p) = command(self, &name);
        let before = (self.s.model.clone(), self.s.report.clone());
        match self.s.execute(id, &p) {
            Ok(v) => {
                self.names.insert(key, name);
                Ok(v)
            }
            Err(e) => {
                if name == key {
                    return Err(format!(
                        "{id} refused a plain name: {e}\n  {p}\n  names {:?}",
                        self.odd()
                    ));
                }
                if !shows(&e, &name) {
                    return Err(format!("{id} refused without the name {name:.30?}: {e}"));
                }
                if before != (self.s.model.clone(), self.s.report.clone()) {
                    return Err(format!("{id} refused {name:.30?} after a change"));
                }
                self.refused.push((key, name, e));
                self.wanted.insert(key, key.to_string());
                let (id, p) = command(self, key);
                self.names.insert(key, key.to_string());
                self.go(id, p)
            }
        }
    }

    /// Makes the object of `key`, under its name or under another it is then renamed from.
    fn make(
        &mut self,
        key: &'static str,
        command: impl Fn(&Run, &str) -> (&'static str, Value),
    ) -> Result<Value, String> {
        if self.renamed.contains(&key) {
            let first = format!("old {key}");
            let (id, p) = command(self, &first);
            self.names.insert(key, first);
            return self.go(id, p);
        }
        self.named(key, command)
    }

    /// The renames of what was made under another name.
    fn rename(
        &mut self,
        key: &'static str,
        command: impl Fn(&Run, &str) -> (&'static str, Value),
    ) -> Result<(), String> {
        let to = self.wanted.get(key).map_or(key, String::as_str);
        if self.renamed.contains(&key) && self.n(key) != to {
            self.named(key, command)?;
        }
        Ok(())
    }
}

/// The objects a command renames.
const RENAMABLE: &[&str] = &[
    "Dim",
    "Key",
    "Label",
    "Order",
    "Fact",
    "FKey",
    "Amount",
    "Calc",
    "Hier",
    "Lev",
    "Total",
    "Share",
    "Role",
    "Persp",
    "Group",
    "Item",
    "Param",
    "Shared",
    "Query",
    "Diagram",
    "Folder",
    "One",
    "Two",
    "Through",
    "Mark",
    "MarkGroup",
    "Sync",
    "VisGroup",
    "Shown",
    "Days",
    "When",
    "Live",
    "LiveOf",
];

fn build(wanted: Names, renamed: Vec<&'static str>) -> Result<Run, String> {
    let mut r = Run {
        s: Session::new(),
        names: Names::new(),
        wanted,
        renamed,
        refused: Vec::new(),
    };
    let r = &mut r;
    r.go("model.new", json!({"name": "Model"}))?;
    model(r)?;
    report(r)?;
    renames(r)?;
    let done = std::mem::replace(
        r,
        Run {
            s: Session::new(),
            names: Names::new(),
            wanted: Names::new(),
            renamed: Vec::new(),
            refused: Vec::new(),
        },
    );
    Ok(done)
}

fn model(r: &mut Run) -> Result<(), String> {
    let table = |rows: Value, columns: [&'static str; 3], types: [&'static str; 3]| {
        move |_: &Run, n: &str| {
            let columns: Vec<_> = columns
                .iter()
                .zip(types)
                .map(|(c, t)| json!({"name": c, "type": t}))
                .collect();
            (
                "table.enter_data",
                json!({"name": n, "columns": columns, "rows": rows}),
            )
        }
    };
    let dim = json!([["a", "Zed", 1], ["b", "Yan", 2], ["c", "Xav", 3]]);
    let fact = json!([["a", 10, "p"], ["a", 5, "q"], ["b", 7, "p"], ["c", 1, "q"]]);
    // a table's columns are made with it: they get their names by renames
    r.make(
        "Dim",
        table(dim, ["Key", "Label", "Order"], ["text", "text", "whole"]),
    )?;
    r.make(
        "Fact",
        table(fact, ["FKey", "Amount", "Kind"], ["text", "whole", "text"]),
    )?;
    for (t, c) in [
        ("Dim", "Key"),
        ("Dim", "Label"),
        ("Dim", "Order"),
        ("Fact", "FKey"),
        ("Fact", "Amount"),
    ] {
        if !r.renamed.contains(&c) {
            r.names.insert(c, c.to_string());
            r.named(c, |r, n| {
                (
                    "column.rename",
                    json!({"table": r.n(t), "name": r.n(c), "new_name": n}),
                )
            })?;
        }
    }
    let ends = json!({"from": r.c("Fact", "FKey"), "to": r.c("Dim", "Key")});
    r.go("relationship.add", ends)?;
    let sort = json!({"table": r.n("Dim"), "name": r.n("Label"), "sort_by_column": r.n("Order")});
    r.go("column.set", sort)?;
    r.make("Calc", |r, n| {
        let dax = format!("RELATED({}) & \"!\"", r.c("Dim", "Label"));
        (
            "column.add",
            json!({"table": r.n("Fact"), "name": n, "expression": dax}),
        )
    })?;
    r.make("Lev", |r, n| {
        let levels = json!([r.n("Label"), {"name": n, "column": r.n("Key")}]);
        (
            "hierarchy.add",
            json!({"table": r.n("Dim"), "name": "Hier", "levels": levels}),
        )
    })?;
    if r.renamed.contains(&"Hier") {
        r.names.insert("Hier", "Hier".into());
    } else {
        r.names.insert("Hier", "Hier".into());
        r.named("Hier", |r, n| {
            (
                "hierarchy.set",
                json!({"table": r.n("Dim"), "name": r.n("Hier"), "new_name": n}),
            )
        })?;
    }
    r.make("Total", |r, n| {
        let dax = format!("SUM({})", r.c("Fact", "Amount"));
        (
            "measure.add",
            json!({"table": r.n("Fact"), "name": n, "expression": dax}),
        )
    })?;
    r.make("Share", |r, n| {
        let total = r.m("Total");
        let dax = format!("DIVIDE({total}, CALCULATE({total}, ALL({})))", r.t("Dim"));
        (
            "measure.add",
            json!({"table": r.n("Dim"), "name": n, "expression": dax}),
        )
    })?;
    r.make("Role", |_, n| ("role.add", json!({"name": n})))?;
    let filter = format!("{} <> \"a\"", r.c("Dim", "Key"));
    let filter = json!({"role": r.n("Role"), "table": r.n("Dim"), "filter_expression": filter});
    r.go("role.set_filter", filter)?;
    r.make("Persp", |r, n| {
        let tables = json!([r.n("Dim"), {"table": r.n("Fact"), "measures": [r.n("Total")]}]);
        ("perspective.add", json!({"name": n, "tables": tables}))
    })?;
    r.make("Group", |_, n| ("calculation_group.add", json!({"name": n})))?;
    r.make("Item", |r, n| {
        let p = json!({"group": r.n("Group"), "name": n, "expression": "SELECTEDMEASURE() * 2"});
        ("calculation_item.add", p)
    })?;
    r.make("Param", |r, n| {
        let fields = json!([r.c("Dim", "Label"), r.m("Total")]);
        (
            "parameter.fields",
            json!({"name": n, "fields": fields, "add_slicer": false}),
        )
    })?;
    r.make("Shared", |_, n| {
        ("expression.add", json!({"name": n, "expression": "{1, 2, 3}"}))
    })?;
    r.make("Query", |r, n| {
        let m = format!(
            "let Source = Table.FromList({}, Splitter.SplitByNothing(), {{\"n\"}}, null, ExtraValues.Error), Typed = Table.TransformColumnTypes(Source, {{{{\"n\", Int64.Type}}}}) in Typed",
            bicraft_data::m::identifier(r.n("Shared"))
        );
        ("table.import", json!({"name": n, "m": m}))
    })?;
    // a table over a database nobody can reach, queried live
    r.make("Live", |_, n| {
        let m = "Sql.Database(\"srv.example.com\", \"shop\"){[Schema=\"dbo\", Item=\"Live\"]}[Data]";
        let p = json!({"source_type": "m", "expression": m});
        ("table.add", json!({"name": n, "partition": p}))
    })?;
    let live = json!({"table": r.n("Live"), "mode": "directQuery"});
    r.go("table.set_storage_mode", live)?;
    r.make("LiveOf", |r, n| {
        let p = json!({"table": r.n("Live"), "name": n, "data_type": "int64", "source_column": "Of"});
        ("column.add", p)
    })?;
    // a date column with the hidden date table the model gives it
    r.make("Days", |_, n| {
        let columns = json!([{"name": "When", "type": "date"}]);
        let rows = json!([["2023-03-06"], ["2024-12-02"], ["2024-12-03"]]);
        (
            "table.enter_data",
            json!({"name": n, "columns": columns, "rows": rows}),
        )
    })?;
    r.go("model.set", json!({"auto_date_time": true}))?;
    r.names.insert("When", "When".into());
    if !r.renamed.contains(&"When") {
        r.named("When", |r, n| {
            let p = json!({"table": r.n("Days"), "name": r.n("When"), "new_name": n});
            ("column.rename", p)
        })?;
    }
    // a measure that reads the year through the column, which its renames follow
    let dax = format!("MAX({}.[Year])", r.c("Days", "When"));
    let p = json!({"table": r.n("Days"), "name": "Last year", "expression": dax});
    r.go("measure.add", p)?;
    r.make("Folder", |_, n| ("query_group.add", json!({"folder": n})))?;
    let set = json!({"name": r.n("Shared"), "group": r.n("Folder")});
    r.go("query.set_group", set)?;
    r.make("Diagram", |r, n| {
        ("diagram.add", json!({"name": n, "tables": [r.n("Dim")]}))
    })?;
    r.go("culture.add", json!({"name": "fr-FR"}))?;
    for (object, text) in [
        (json!({"table": r.n("Dim")}), "Dimension"),
        (
            json!({"table": r.n("Dim"), "column": r.n("Label")}),
            "Libell\u{e9}",
        ),
        (json!({"measure": r.n("Total")}), "Somme"),
        (
            json!({"table": r.n("Dim"), "hierarchy": r.n("Hier"), "level": r.n("Lev")}),
            "Niveau",
        ),
    ] {
        let p = json!({"culture": "fr-FR", "object": object, "property": "caption", "value": text});
        r.go("translation.set", p)?;
    }
    Ok(())
}

/// The visuals of the first page, by what they are.
const VISUALS: &[&str] = &[
    "table", "chart", "slicer", "matrix", "param", "own", "custom", "years", "live",
];

fn report(r: &mut Run) -> Result<(), String> {
    r.go("report.new", json!({"pages": ["First"]}))?;
    r.names.insert("One", "First".into());
    if !r.renamed.contains(&"One") {
        r.named("One", |_, n| {
            ("page.rename", json!({"page": "First", "display_name": n}))
        })?;
    }
    r.make("Two", |_, n| ("page.add", json!({"display_name": n})))?;
    r.make("Through", |_, n| ("page.add", json!({"display_name": n})))?;
    let fields = json!([r.c("Dim", "Label")]);
    r.go(
        "page.set_type",
        json!({"page": r.n("Through"), "type": "drillthrough", "fields": fields}),
    )?;
    r.make("ReportM", |r, n| {
        let dax = format!("{} + 1", r.m("Total"));
        (
            "report_measure.add",
            json!({"table": r.n("Fact"), "name": n, "expression": dax}),
        )
    })?;
    let label = r.c("Dim", "Label");
    let (total, share, own) = (r.m("Total"), r.m("Share"), r.m("ReportM"));
    let sum = format!("Sum({})", r.c("Fact", "Amount"));
    let param = r.c("Param", "Param");
    let calc = r.c("Fact", "Calc");
    let day = r.c("Days", "When");
    let live = r.c("Live", "LiveOf");
    let bullet = bicraft_engine::bvis::def("bullet").ok_or("no bullet")?.guid;
    let all = [
        (
            "tableEx",
            json!([
                ["Values", label],
                ["Values", calc],
                ["Values", sum],
                ["Values", total],
                ["Values", share]
            ]),
        ),
        ("clusteredColumnChart", json!([["Category", label], ["Y", total]])),
        ("slicer", json!([["Values", label]])),
        ("pivotTable", json!([["Values", total]])),
        ("slicer", json!([["Values", param]])),
        ("tableEx", json!([["Values", label], ["Values", own]])),
        (bullet, json!([["category", label], ["value", total]])),
        ("tableEx", json!([["Values", day]])),
        ("tableEx", json!([["Values", live]])),
    ];
    for (i, (kind, fields)) in all.into_iter().enumerate() {
        let fields: Vec<_> = fields
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| json!({"role": f[0], "field": f[1]}))
            .collect();
        let p = json!({"page": 0, "visual_type": kind, "x": 10 + 240 * i, "y": 10, "width": 230, "height": 300, "fields": fields});
        let p = with_page(p, r.n("One"));
        let made = r.go("visual.add", p)?;
        let name = made["visual"]
            .as_str()
            .or(made["name"].as_str())
            .ok_or("no visual name")?;
        r.names.insert(VISUALS[i], name.to_string());
    }
    let page = r.n("One").to_string();
    let v = |r: &Run, key: &str| r.n(key).to_string();
    let (table, chart, slicer, matrix) = (v(r, "table"), v(r, "chart"), v(r, "slicer"), v(r, "matrix"));
    let p = json!({"page": page, "visual": matrix, "role": "Rows", "hierarchy": r.n("Hier"), "table": r.n("Dim")});
    r.go("visual.bind_hierarchy", p)?;
    r.go(
        "visual.filter",
        json!({"page": page, "visual": table, "field": r.c("Dim", "Key"), "not_in": ["c"]}),
    )?;
    r.go(
        "visual.set_sort",
        json!({"page": page, "visual": chart, "field": r.m("Total"), "direction": "asc"}),
    )?;
    r.go(
        "report.filter",
        json!({"field": r.c("Fact", "Amount"), "op": ">", "value": 1}),
    )?;
    r.named("Title", |_, n| {
        (
            "visual.set_title",
            json!({"page": page, "visual": chart, "title": n}),
        )
    })?;
    r.make("Shown", |_, n| {
        (
            "visual.rename_field",
            json!({"page": page, "visual": table, "role": "Values", "index": 0, "name": n}),
        )
    })?;
    r.named("VisCalc", |r, n| {
        let dax = format!("{} * 3", r.m("Total"));
        (
            "visual.calculation.add",
            json!({"page": page, "visual": chart, "name": n, "expression": dax}),
        )
    })?;
    r.make("Sync", |_, n| {
        (
            "slicer.set_sync",
            json!({"page": page, "visual": slicer, "group": n}),
        )
    })?;
    r.make("VisGroup", |_, n| {
        (
            "visual.group",
            json!({"page": page, "visuals": [chart, slicer], "display_name": n}),
        )
    })
    .map(|made| {
        let group = made["group"].as_str().unwrap_or_default().to_string();
        r.names.insert("group", group);
    })?;
    r.make("Mark", |_, n| ("bookmark.capture", json!({"display_name": n})))?;
    r.make("MarkGroup", |r, n| {
        (
            "bookmark.group",
            json!({"bookmarks": [r.n("Mark")], "display_name": n}),
        )
    })?;
    let button = r.go(
        "button.add",
        json!({"page": page, "kind": "blank", "x": 10, "y": 400}),
    )?;
    r.go(
        "visual.set_action",
        json!({"page": page, "visual": button["visual"], "type": "page_navigation", "destination": r.n("Two")}),
    )?;
    r.named("Theme", |_, n| {
        (
            "theme.set",
            json!({"theme": {"name": n, "dataColors": ["#112233"]}}),
        )
    })?;
    Ok(())
}

fn with_page(mut p: Value, page: &str) -> Value {
    p["page"] = json!(page);
    p
}

fn renames(r: &mut Run) -> Result<(), String> {
    for key in ["Dim", "Fact", "Group", "Param", "Query", "Days", "Live"] {
        r.rename(key, |r, n| {
            ("table.rename", json!({"name": r.n(key), "new_name": n}))
        })?;
    }
    for (t, c) in [
        ("Dim", "Key"),
        ("Dim", "Label"),
        ("Dim", "Order"),
        ("Fact", "FKey"),
        ("Fact", "Amount"),
        ("Fact", "Calc"),
        ("Days", "When"),
        ("Live", "LiveOf"),
    ] {
        if r.renamed.contains(&c) && !r.names.contains_key(c) {
            r.names.insert(c, c.to_string());
        }
        r.rename(c, |r, n| {
            (
                "column.rename",
                json!({"table": r.n(t), "name": r.n(c), "new_name": n}),
            )
        })?;
    }
    r.rename("Hier", |r, n| {
        (
            "hierarchy.set",
            json!({"table": r.n("Dim"), "name": r.n("Hier"), "new_name": n}),
        )
    })?;
    r.rename("Lev", |r, n| {
        let p = json!({"table": r.n("Dim"), "name": r.n("Hier"), "rename_levels": {r.n("Lev"): n}});
        ("hierarchy.set", p)
    })?;
    for key in ["Total", "Share"] {
        r.rename(key, |r, n| {
            ("measure.rename", json!({"name": r.n(key), "new_name": n}))
        })?;
    }
    r.rename("Role", |r, n| {
        ("role.rename", json!({"name": r.n("Role"), "new_name": n}))
    })?;
    r.rename("Persp", |r, n| {
        ("perspective.set", json!({"name": r.n("Persp"), "new_name": n}))
    })?;
    r.rename("Item", |r, n| {
        (
            "calculation_item.set",
            json!({"group": r.n("Group"), "name": r.n("Item"), "new_name": n}),
        )
    })?;
    r.rename("Shared", |r, n| {
        ("expression.rename", json!({"name": r.n("Shared"), "new_name": n}))
    })?;
    r.rename("Folder", |r, n| {
        (
            "query_group.rename",
            json!({"folder": r.n("Folder"), "new_folder": n}),
        )
    })?;
    r.rename("Diagram", |r, n| {
        ("diagram.rename", json!({"name": r.n("Diagram"), "new_name": n}))
    })?;
    for key in ["One", "Two", "Through"] {
        r.rename(key, |r, n| {
            ("page.rename", json!({"page": r.n(key), "display_name": n}))
        })?;
    }
    r.rename("Mark", |r, n| {
        (
            "bookmark.set",
            json!({"bookmark": r.n("Mark"), "display_name": n}),
        )
    })?;
    r.rename("MarkGroup", |r, n| {
        (
            "bookmark.rename_group",
            json!({"group": r.n("MarkGroup"), "display_name": n}),
        )
    })?;
    r.rename("Sync", |r, n| {
        (
            "slicer.set_sync",
            json!({"page": r.n("One"), "visual": r.n("slicer"), "group": n}),
        )
    })?;
    r.rename("VisGroup", |r, n| {
        (
            "visual.rename_group",
            json!({"page": r.n("One"), "group": r.n("group"), "display_name": n}),
        )
    })?;
    r.rename("Shown", |r, n| {
        (
            "visual.rename_field",
            json!({"page": r.n("One"), "visual": r.n("table"), "role": "Values", "index": 0, "name": n}),
        )
    })
}

/// What a session answers, without the names: the rows of queries and visuals.
type Answers = Vec<(String, Result<Value, String>)>;

fn answers(s: &mut Session, r: &Run) -> Answers {
    let (label, total, share) = (r.c("Dim", "Label"), r.m("Total"), r.m("Share"));
    let queries = [
        (
            "by label",
            format!("EVALUATE SUMMARIZECOLUMNS({label}, \"t\", {total}, \"s\", {share}) ORDER BY {label}"),
        ),
        ("whole tables", format!("EVALUATE {}", r.t("Dim"))),
        (
            "calculated",
            format!(
                "EVALUATE SELECTCOLUMNS({}, \"k\", {}, \"c\", {})",
                r.t("Fact"),
                r.c("Fact", "FKey"),
                r.c("Fact", "Calc")
            ),
        ),
        (
            "item",
            format!(
                "EVALUATE ROW(\"x\", CALCULATE({total}, {} = {}))",
                r.t("Group") + "[Name]",
                dax_text(r.n("Item"))
            ),
        ),
        ("query", format!("EVALUATE {}", r.t("Query"))),
        ("last year", "EVALUATE ROW(\"x\", [Last year])".into()),
        (
            "by year",
            format!(
                "EVALUATE SUMMARIZECOLUMNS({}.[Year], \"n\", COUNTROWS({}))",
                r.c("Days", "When"),
                r.t("Days")
            ),
        ),
        (
            "parameter",
            format!("EVALUATE ROW(\"x\", COUNTROWS({}))", r.t("Param")),
        ),
        (
            "qualified",
            format!("EVALUATE ROW(\"x\", {})", r.t("Fact") + &total),
        ),
        (
            "defined",
            format!(
                "DEFINE MEASURE {} = {total} + 1 VAR a = {} EVALUATE ROW(\"x\", {} + a)",
                r.t("Dim") + "[own measure]",
                r.m("Total"),
                "[own measure]"
            ),
        ),
    ];
    let mut out: Answers = Vec::new();
    // the values alone: a row's keys are names
    let rows = |v: Value| -> Value {
        let rows = v["results"][0]["rows"].as_array().into_iter().flatten();
        rows.map(|r| r.as_object().map(|r| r.values().cloned().collect::<Vec<_>>()))
            .map(|r| json!(r))
            .collect()
    };
    for (what, q) in &queries {
        let v = s.execute("dax.evaluate", &json!({"query": q})).map(rows);
        out.push(((*what).into(), v.map_err(|e| format!("{e}\n  {q}"))));
    }
    let seen = |s: &mut Session, role: Option<&str>| {
        s.execute(
            "view.interact",
            &json!({"action": "view_as", "roles": role.as_slice()}),
        )
    };
    let p = json!({"page": r.n("One"), "visual": r.n("table")});
    let role = seen(s, Some(r.n("Role"))).and_then(|_| s.execute("visual.rows", &p));
    out.push((
        "as the role".into(),
        role.map(|v| json!([v["data"]["rows"], v["data"]["reason"]])),
    ));
    out.push(("as nobody".into(), seen(s, None).map(|_| Value::Null)));
    for key in VISUALS {
        let p = json!({"page": r.n("One"), "visual": r.n(key)});
        let v = s.execute("visual.rows", &p);
        // the labels of the field parameter are names of fields
        let v = v.map(|v| match *key {
            "param" => json!(v["data"]["rows"].as_array().map(Vec::len)),
            // not drawn, and the reason says which table is queried live
            "live" => {
                let why = v["data"]["reason"].as_str().unwrap_or_default();
                json!([why.contains("DirectQuery"), shows(why, r.n("Live"))])
            }
            _ => json!([v["data"]["rows"], v["data"]["reason"], v["data"]["totals"]]),
        });
        out.push((format!("visual {key}"), v));
    }
    let dir = TempDir::new("hostile-export");
    let file = dir.join("t.csv");
    let p = json!({"page": r.n("One"), "visual": r.n("table"), "out": file});
    let v = s.execute("visual.export_data", &p);
    let v = v.and_then(|v| exported(&v, &file, r));
    out.push(("export".into(), v));
    let v = s.execute("query.preview", &json!({"name": r.n("Query")}));
    out.push(("preview".into(), v.map(|v| v["rows"].clone())));
    out.push((
        "bookmark".into(),
        s.execute("bookmark.apply", &json!({"bookmark": r.n("Mark")}))
            .map(|v| v["warnings"].clone()),
    ));
    // but for the paths Power BI Desktop cannot read: how long they are is up to the machine's
    // temporary folder (a Mac's is long)
    let count = |mut v: Value| {
        let list = v["issues"].as_array().into_iter().flatten();
        let long = list.filter(|i| i.get("limit").is_some() && i.get("length").is_some());
        let long = long.count() as u64;
        if long > 0 {
            let others = v["error_count"].as_u64().unwrap_or(0) - long;
            v["error_count"] = json!(others);
            v["valid"] = json!(others == 0);
        }
        json!([v["error_count"], v["valid"], v["invalid_count"]])
    };
    for id in ["model.validate", "report.validate"] {
        let v = s.execute(id, &json!({}));
        let text = v.as_ref().map(Value::to_string).unwrap_or_default();
        let v = v.map(count);
        // the whole answer, when it is wrong
        out.push((
            id.into(),
            if v.as_ref().is_ok_and(|v| v[1] == true) {
                v
            } else {
                Err(text)
            },
        ));
    }
    out
}

/// The lines of an exported table under its header, which must hold the names shown.
fn exported(v: &Value, file: &Path, r: &Run) -> Result<Value, String> {
    let names = [r.n("Shown"), r.n("Calc"), "Sum of", r.n("Total"), r.n("Share")];
    let sum = format!("Sum of {}", r.n("Amount"));
    let names = names.map(|n| if n == "Sum of" { sum.as_str() } else { n });
    if v["columns"] != json!(names) {
        let short = names.map(|n| n.chars().rev().take(20).collect::<String>());
        return Err(format!(
            "columns {:.900} are not (backwards) {short:?}",
            v["columns"].to_string()
        ));
    }
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let cells = names.map(|n| {
        // a spreadsheet would run it as a formula
        let n = match n.starts_with(['=', '+', '-', '@']) {
            true => format!("'{n}"),
            false => n.to_string(),
        };
        if n.contains([',', '"', '\r', '\n']) {
            format!("\"{}\"", n.replace('"', "\"\""))
        } else {
            n
        }
    });
    let header = format!("\u{feff}{}\r\n", cells.join(","));
    match text.strip_prefix(&header) {
        Some(rest) => Ok(json!(rest)),
        None => Err(format!("{text:?} does not start with {header:?}")),
    }
}

fn dax_text(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Whether the session holds every object of `r` under its name.
fn holds(s: &Session, r: &Run) -> Result<(), String> {
    let m = s.model.as_ref().ok_or("no model")?;
    let named = |what: &str, key: &str, names: Vec<String>| {
        if names.iter().any(|n| n == r.n(key)) {
            Ok(())
        } else {
            Err(format!("{what} {key} {:?} is not in {names:?}", r.n(key)))
        }
    };
    let list = |v: Option<&Value>| -> Vec<String> {
        let items = v.and_then(Value::as_array).into_iter().flatten();
        items
            .filter_map(|x| x["name"].as_str().map(str::to_string))
            .collect()
    };
    for key in ["Dim", "Fact", "Group", "Param", "Query", "Days", "Live"] {
        named("table", key, m.tables.iter().map(|t| t.name.clone()).collect())?;
    }
    for (t, keys) in [
        ("Dim", &["Key", "Label", "Order"][..]),
        ("Fact", &["FKey", "Amount", "Calc"]),
        ("Days", &["When"]),
        ("Live", &["LiveOf"]),
    ] {
        let t = m.tables.iter().find(|x| x.name == r.n(t)).ok_or("no table")?;
        for key in keys {
            named("column", key, t.columns.iter().map(|c| c.name.clone()).collect())?;
        }
        if let Some(h) = t.extra.get("hierarchies") {
            named("hierarchy", "Hier", list(Some(h)))?;
            named("level", "Lev", list(h[0].get("levels")))?;
        }
    }
    for key in ["Total", "Share"] {
        let all = m.tables.iter().flat_map(|t| &t.measures);
        named("measure", key, all.map(|x| x.name.clone()).collect())?;
    }
    named("role", "Role", m.roles.iter().map(|x| x.name.clone()).collect())?;
    named("perspective", "Persp", list(m.extra.get("perspectives")))?;
    let text = serde_json::to_string(&s.diagram_layout).unwrap_or_default();
    let quoted = json!(json!(r.n("Diagram")).to_string()).to_string();
    if s.diagram_layout.is_some() && !text.contains(quoted.trim_matches('"')) {
        return Err(format!("no diagram {:?} in {text}", r.n("Diagram")));
    }
    let group = m
        .tables
        .iter()
        .find(|x| x.name == r.n("Group"))
        .ok_or("no group")?;
    let items = group
        .extra
        .get("calculationGroup")
        .and_then(|g| g.get("calculationItems"));
    named("item", "Item", list(items))?;
    named(
        "expression",
        "Shared",
        m.expressions.iter().map(|x| x.name.clone()).collect(),
    )?;
    let Some(report) = &s.report else { return Ok(()) };
    let marks: Vec<_> = report
        .bookmarks
        .iter()
        .map(|b| b.document["displayName"].as_str())
        .collect();
    if !marks.contains(&Some(r.n("Mark"))) {
        return Err(format!("no bookmark {:?} in {marks:?}", r.n("Mark")));
    }
    for key in ["One", "Two", "Through"] {
        named(
            "page",
            key,
            report.pages.iter().map(|p| p.display_name.clone()).collect(),
        )?;
    }
    Ok(())
}

fn same(plain: &Answers, odd: &Answers, r: &Run, at: &str) -> Result<(), String> {
    for ((what, a), (_, b)) in plain.iter().zip(odd) {
        if a.is_err() {
            return Err(format!("{what} {at}: the plain names fail: {a:?}"));
        }
        if a != b {
            return Err(format!(
                "{what} {at}: {a:?}\n  became {b:?}\n  names {:?}",
                r.odd()
            ));
        }
    }
    Ok(())
}

fn wanted(seed: u64) -> (Names, Vec<&'static str>) {
    // plain names all the same, each given by a rename
    if seed == 0 {
        return (Names::new(), RENAMABLE.to_vec());
    }
    let mut rng = Rng::new(seed ^ 0x4A3E_0000);
    let mut names = Names::new();
    // now and then a name another object has, but for case or for how its accents are written
    let mut last = String::from("\u{c9}t\u{e9}");
    for key in KEYS {
        if rng.one_in(2) {
            let n = match rng.below(8) {
                0 => last.to_uppercase(),
                1 => last.replace('\u{e9}', "e\u{301}").replace('\u{c9}', "E\u{301}"),
                _ => hostile(&mut rng),
            };
            last.clone_from(&n);
            // an empty caption gives a field its own name back
            if *key != "Shown" || !n.trim().is_empty() {
                names.insert(key, n);
            }
        }
    }
    // a visual calculation names a field by its name alone, which two fields of one name do not share
    if names.get("Total").map(|n| n.to_lowercase()) == names.get("Label").map(|n| n.to_lowercase()) {
        names.remove("Total");
    }
    let renamed = RENAMABLE.iter().copied().filter(|_| rng.one_in(2)).collect();
    (names, renamed)
}

/// Every command that writes the names out, and those that read them back.
fn uses(r: &mut Run, dir: &Path) -> Result<(), String> {
    let model = r.s.model.clone();
    let script = r.go("tmdl.script", json!({}))?;
    r.go("tmdl.apply", json!({"script": script["script"]}))?;
    if r.s.model != model {
        return Err(format!(
            "tmdl.script then tmdl.apply changed the model: {}",
            r.odd()
        ));
    }
    for ext in ["csv", "xlsx"] {
        let path = dir.join(format!("words.{ext}"));
        r.go("translations.export", json!({"out": path}))?;
        r.go("translations.import", json!({"path": path}))?;
        if r.s.model != model {
            return Err(format!("translations read back changed the model: {}", r.odd()));
        }
    }
    let report = r.s.report.clone();
    let spec = r.go("report.extract", json!({}))?;
    r.go("report.apply", json!({"spec": spec}))?;
    if r.s.report != report {
        return Err(format!(
            "report.extract then report.apply changed the report: {}",
            r.odd()
        ));
    }
    r.go("report.export_pdf", json!({"out": dir.join("r.pdf")}))?;
    let pages = dir.join("pages");
    r.go("report.render", json!({"out": pages, "scale": 0.2}))?;
    let drawn = std::fs::read_dir(&pages).map_err(|e| e.to_string())?.count();
    if Some(drawn) != report.map(|x| x.pages.len()) {
        return Err(format!("{drawn} pages drawn: {}", r.odd()));
    }
    for ext in ["md", "html", "xlsx"] {
        r.go("model.document", json!({"out": dir.join(format!("doc.{ext}"))}))?;
    }
    r.go("model.document", json!({"out": dir.join("doc"), "split": true}))?;
    let field = r.c("Dim", "Label");
    r.go("model.lineage", json!({"field": field}))?;
    let used = r.go("model.usage", json!({"object": field}))?;
    if used["used"] != true {
        return Err(format!("the field is not used: {used}"));
    }
    let sheet = dir.join("t.xlsx");
    let p = json!({"page": r.n("One"), "visual": r.n("table"), "out": sheet});
    r.go("visual.export_data", p)?;
    let m = format!(
        "Excel.Workbook(File.Contents({})){{0}}[Data]",
        m_text(&sheet.to_string_lossy())
    );
    let read = r.go("query.preview", json!({"expression": m, "data_root": dir}))?;
    // the filters are written above the table; a workbook has no place for U+FFFF
    let cell = |key: &str| r.n(key).replace('\u{ffff}', "");
    let head = [json!(cell("Shown")), json!(cell("Calc"))];
    let rows = read["rows"].as_array().into_iter().flatten();
    if !rows
        .clone()
        .any(|row| row.as_array().is_some_and(|c| c.starts_with(&head)))
    {
        return Err(format!("no row of the workbook is {head:?}: {}", read["rows"]));
    }
    Ok(())
}

fn m_text(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

fn files(r: &mut Run, plain: &Answers, dir: &Path) -> Result<(), String> {
    for (file, format) in [
        ("T.pbip", "pbip-tmdl"),
        ("S.pbip", "pbip-tmsl"),
        ("C.pbix", "pbix"),
        ("C.bim", "bim"),
    ] {
        let path: PathBuf = dir.join(file);
        let p = json!({"path": path, "format": format});
        r.s.execute("file.save_as", &p)
            .map_err(|e| format!("{format} refused: {e}\n  names {:?}", r.odd()))?;
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": path}))
            .map_err(|e| format!("{format} does not open: {e}\n  names {:?}", r.odd()))?;
        if let Some(e) = s.model_error.clone().or(s.report_error.clone()) {
            return Err(format!(
                "{format} opens without a part: {e}\n  names {:?}",
                r.odd()
            ));
        }
        holds(&s, r).map_err(|e| format!("{format}: {e}"))?;
        mac_names::check(dir).map_err(|e| format!("{format}: {e}"))?;
        if format != "bim" {
            let odd = answers(&mut s, r);
            same(plain, &odd, r, &format!("from {format}"))?;
        }
    }
    Ok(())
}

fn case(seed: u64, plain: &Answers) -> Result<Vec<(&'static str, String, String)>, String> {
    let (names, renamed) = wanted(seed);
    let mut r = build(names, renamed)?;
    holds(&r.s, &r)?;
    let mut s = std::mem::take(&mut r.s);
    let odd = answers(&mut s, &r);
    r.s = s;
    same(plain, &odd, &r, "in the session")?;
    let dir = TempDir::new(&format!("hostile-{seed}"));
    uses(&mut r, &dir)?;
    files(&mut r, plain, &dir)?;
    // and back: what was made under a hostile name follows a rename as well
    r.s = Session::new();
    r.go("file.open", json!({"path": dir.join("T.pbip")}))?;
    r.renamed = RENAMABLE.to_vec();
    r.wanted.clear();
    renames(&mut r)?;
    holds(&r.s, &r).map_err(|e| format!("renamed back: {e}"))?;
    let mut s = std::mem::take(&mut r.s);
    let back = answers(&mut s, &r);
    same(plain, &back, &r, "renamed back")?;
    Ok(r.refused)
}

#[test]
fn hostile_names_answer_as_plain_ones() {
    let mut r = build(Names::new(), Vec::new()).unwrap();
    let mut s = std::mem::take(&mut r.s);
    let plain = answers(&mut s, &r);
    same(&plain, &plain, &r, "alone").unwrap();
    let var = |name: &str| bicraft_env::var(name).ok()?.trim().parse::<u64>().ok();
    let seeds = match var("BICRAFT_GENERATED_SEED") {
        Some(seed) => seed..=seed,
        None => 0..=var("BICRAFT_GENERATED_CASES").unwrap_or(24),
    };
    let (seeds, next) = (&seeds, &AtomicU64::new(*seeds.start()));
    let run = || {
        let mut done = Vec::new();
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if !seeds.contains(&seed) {
                return done;
            }
            done.push((seed, case(seed, &plain)));
        }
    };
    let done: Vec<_> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..4).map(|_| scope.spawn(run)).collect();
        all.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    // one failure of each kind, by its first words
    let mut failed = BTreeMap::new();
    let mut refused = BTreeMap::new();
    for (seed, result) in done {
        match result {
            Ok(list) => refused.extend(list.into_iter().map(|(key, name, why)| ((key, name), why))),
            Err(e) => {
                let kind: String = e.chars().take(28).collect();
                let count = failed.entry(kind).or_insert((0, seed, e));
                count.0 += 1;
            }
        }
    }
    // read with --nocapture
    for ((key, name), why) in &refused {
        println!("refused {key} {name:.40?}: {why:.200}");
    }
    let failed: Vec<_> = failed
        .values()
        .map(|(n, seed, e)| format!("{n} such, BICRAFT_GENERATED_SEED={seed}: {e:.900}"))
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert!(!refused.is_empty(), "no name was refused");
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A model and a report of plain names.
fn plain() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Key,Amount\n1,10\n2,20\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    s
}

/// The names of files made from a name: the project, its query and script tabs, its theme.
#[test]
fn a_name_that_becomes_a_file_is_kept_or_refused_before_anything_is_written() {
    let dir = TempDir::new("hostile-files");
    let mut long = vec!["x".repeat(260), "\u{1f600}".repeat(100), "\u{65e5}".repeat(60)];
    let names = gen_values::NAMES.iter().chain(MORE).map(|n| (*n).to_string());
    long.extend(names);
    let mut refused = 0;
    for (i, name) in long.iter().enumerate() {
        let dir = dir.join(i.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = plain();
        for id in ["dax.set_queries", "tmdl.set_scripts"] {
            let tabs = json!({"tabs": [{"name": name, "text": "EVALUATE {1}"}]});
            if let Err(e) = s.execute(id, &tabs) {
                assert!(shows(&e, name), "{id} {name:?}: {e}");
                refused += 1;
            }
        }
        if let Err(e) = s.execute("theme.set", &json!({"theme": {"name": name}})) {
            assert!(shows(&e, name), "theme.set {name:?}: {e}");
        }
        let made = s.execute("project.new", &json!({"dir": dir, "name": name}));
        let path = match made {
            Ok(_) => dir.join(format!("{name}.pbip")),
            Err(e) => {
                refused += 1;
                assert!(shows(&e, name), "project.new {name:?}: {e}");
                let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
                assert!(
                    left.is_empty(),
                    "project.new {name:?} refused, yet it wrote {left:?}"
                );
                let path = dir.join("Plain.pbip");
                run(&mut s, "file.save_as", json!({"path": path}));
                path
            }
        };
        mac_names::check(&dir).unwrap();
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        for id in ["dax.queries", "tmdl.scripts", "theme.get"] {
            let [now, then] = [&mut back, &mut s].map(|s| run(s, id, json!({})));
            for key in ["tabs", "theme"] {
                assert_eq!(now[key], then[key], "{id} {name:?}");
            }
        }
    }
    assert!(refused > 40, "{refused} refused");
}

fn refusal(s: &mut Session, id: &str, p: Value) -> String {
    let before = (s.model.clone(), s.report.clone());
    let e = s.execute(id, &p).expect_err(id);
    assert_eq!(
        before,
        (s.model.clone(), s.report.clone()),
        "{id} refused after a change"
    );
    e
}

fn value(s: &mut Session, dax: &str) -> Value {
    let v = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"x\", {dax})")}),
    );
    v["results"][0]["rows"][0]["[x]"].clone()
}

#[test]
fn names_equal_but_for_accented_case_or_the_form_of_accents_are_refused() {
    let mut s = plain();
    let (upper, lower, apart) = ("\u{c9}t\u{e9}", "\u{e9}t\u{e9}", "E\u{301}te\u{301}");
    let measure = |n: &str| json!({"table": "Sales", "name": n, "expression": "1"});
    run(&mut s, "measure.add", measure(upper));
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Key", "new_name": "\u{416}"}),
    );
    run(&mut s, "role.add", json!({"name": upper}));
    for twin in [lower, apart] {
        let e = refusal(&mut s, "measure.add", measure(twin));
        assert!(e.contains(upper) && e.contains(twin), "{e}");
        refusal(
            &mut s,
            "measure.rename",
            json!({"name": "Total", "new_name": twin}),
        );
        refusal(&mut s, "role.add", json!({"name": twin}));
    }
    refusal(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Amount", "new_name": "\u{436}"}),
    );
    run(&mut s, "table.import", json!({"name": upper, "csv": "a\n1\n"}));
    refusal(&mut s, "table.import", json!({"name": lower, "csv": "a\n1\n"}));
    // another letter is another name, and a name may change its own case
    run(&mut s, "measure.add", measure("Ete"));
    run(
        &mut s,
        "measure.rename",
        json!({"name": upper, "new_name": lower}),
    );
}

#[test]
fn a_table_named_as_a_parameter_is_a_table_when_quoted() {
    let mut s = plain();
    run(&mut s, "table.rename", json!({"name": "Sales", "new_name": "@x"}));
    assert_eq!(value(&mut s, "COUNTROWS('@x')"), 2);
    let rows = run(&mut s, "dax.evaluate", json!({"query": "EVALUATE '@x'"}));
    assert_eq!(rows["results"][0]["rows"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_query_whose_name_looks_like_an_escape_or_a_keyword_is_followed() {
    for name in ["a#(lf)b", "#shared", "#sections"] {
        let mut s = plain();
        run(
            &mut s,
            "expression.add",
            json!({"name": "List", "expression": "{1, 2, 3}"}),
        );
        let m = "Table.FromColumns({List}, type table [n = Int64.Type])";
        run(&mut s, "table.import", json!({"name": "Numbers", "m": m}));
        run(
            &mut s,
            "expression.rename",
            json!({"name": "List", "new_name": name}),
        );
        let rows = run(&mut s, "query.preview", json!({"name": "Numbers"}));
        assert_eq!(rows["row_count"], 3, "{name}");
        // and back, which finds it as it is written
        run(
            &mut s,
            "expression.rename",
            json!({"name": name, "new_name": "List"}),
        );
        let rows = run(&mut s, "query.preview", json!({"name": "Numbers"}));
        assert_eq!(rows["row_count"], 3, "{name}");
    }
}

#[test]
fn a_loaded_table_cannot_take_the_name_of_a_shared_query() {
    let mut s = plain();
    run(
        &mut s,
        "expression.add",
        json!({"name": "List", "expression": "{1, 2, 3}"}),
    );
    let table = json!({"name": "list", "m": "Table.FromColumns({{1}}, type table [n = Int64.Type])"});
    let e = refusal(&mut s, "table.import", table);
    assert!(e.contains("`list`"), "{e}");
    refusal(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "List"}),
    );
}

#[test]
fn a_model_edit_does_not_take_the_name_of_a_report_measure() {
    let mut s = plain();
    let own = json!({"table": "Sales", "name": "Own", "expression": "[Total] + 1"});
    run(&mut s, "report_measure.add", own);
    let e = refusal(
        &mut s,
        "measure.rename",
        json!({"name": "Total", "new_name": "own"}),
    );
    assert!(e.contains("`Own`"), "{e}");
    refusal(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Key", "new_name": "Own"}),
    );
    run(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "Own", "update_report": true}),
    );
    assert_eq!(run(&mut s, "report.validate", json!({}))["valid"], true);
}

/// The visuals, filters and queryRefs that name a hierarchy or its level follow a rename.
#[test]
fn a_renamed_hierarchy_is_followed_in_the_report() {
    let mut s = plain();
    let levels = json!([{"name": "Top", "column": "Key"}, {"name": "Low", "column": "Amount"}]);
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Sales", "name": "Path", "levels": levels}),
    );
    let p = json!({"page": 0, "visual_type": "pivotTable", "x": 0, "y": 0, "width": 300, "height": 300, "fields": [{"role": "Values", "field": "[Total]"}]});
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let visual = run(&mut s, "visual.add", with_page(p, &page))["visual"].clone();
    let p = json!({"page": page, "visual": visual, "role": "Rows", "hierarchy": "Path"});
    run(&mut s, "visual.bind_hierarchy", p);
    let rows = json!({"page": page, "visual": visual});
    let before = run(&mut s, "visual.rows", rows.clone());
    let rename = |report: bool| json!({"table": "Sales", "name": "Path", "new_name": "a.b", "rename_levels": {"Top": "x]y"}, "update_report": report});
    // without the report, the answer says what still has the old name
    let out = run(&mut s, "hierarchy.set", rename(false));
    assert!(
        out["report"]["hint"]
            .as_str()
            .is_some_and(|h| h.contains("update_report")),
        "{out}"
    );
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "hierarchy.set", rename(true));
    let report = format!("{:?}", s.report);
    // but for `nativeQueryRef`, a label a rename leaves as it was written
    assert!(
        !report.contains("\"Path\"") && !report.contains("Sales.Path"),
        "{report}"
    );
    assert!(!report.contains("\"Top\""), "{report}");
    assert!(report.contains("a.b") && report.contains("x]y"), "{report}");
    let after = run(&mut s, "visual.rows", rows);
    assert_eq!(after["data"]["rows"], before["data"]["rows"]);
    assert_eq!(run(&mut s, "report.validate", json!({}))["error_count"], 0);
}

#[test]
fn a_script_of_the_whole_model_applies_with_its_query_groups() {
    let mut s = plain();
    run(&mut s, "query.set_group", json!({"name": "Sales", "group": "In"}));
    let model = s.model.clone();
    let script = run(&mut s, "tmdl.script", json!({}));
    run(&mut s, "tmdl.apply", json!({"script": script["script"]}));
    assert_eq!(s.model, model);
}

#[test]
fn a_button_goes_to_a_page_with_a_long_name() {
    let mut s = plain();
    let long = "x".repeat(260);
    run(&mut s, "page.add", json!({"display_name": long}));
    let button = run(&mut s, "button.add", json!({"page": long, "kind": "blank"}));
    let p = json!({"page": long, "visual": button["visual"], "type": "page_navigation", "destination": long});
    run(&mut s, "visual.set_action", p);
}

/// A name in letters of any script is found whatever their case, as the evaluator reads it: checked, computed,
/// listed among what uses it and rewritten by a rename.
#[test]
fn a_name_is_found_whatever_the_case_of_its_letters() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Données", "columns": [{"name": "Élément", "type": "text"}, {"name": "Σύνολο", "type": "whole"}],
               "rows": [["a", 2], ["b", 5]]}),
    );
    let add = |s: &mut Session, name: &str, dax: &str| {
        run(
            s,
            "measure.add",
            json!({"table": "données", "name": name, "expression": dax}),
        )
    };
    add(&mut s, "Été", "SUM('DONNÉES'[σύνολο])");
    add(
        &mut s,
        "Double",
        "VAR Été2 = [été] RETURN été2 + CALCULATE([ÉTÉ], 'données'[élément] IN {\"a\", \"b\"})",
    );
    assert_eq!(run(&mut s, "model.validate", json!({}))["valid"], true);
    let value = |s: &mut Session| {
        let r = run(
            s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"v\", [DOUBLE])"}),
        );
        r["results"].to_string()
    };
    let before = value(&mut s);
    assert!(before.contains("14"), "{before}");
    run(
        &mut s,
        "measure.rename",
        json!({"name": "été", "new_name": "Hiver"}),
    );
    let dax = s
        .model
        .as_ref()
        .unwrap()
        .measure("Double")
        .unwrap()
        .1
        .expression
        .clone();
    assert!(
        dax.contains("= [Hiver]") && dax.contains("CALCULATE([Hiver]"),
        "{dax}"
    );
    assert_eq!(value(&mut s), before);
    run(
        &mut s,
        "column.rename",
        json!({"table": "DONNÉES", "name": "ΣΎΝΟΛΟ", "new_name": "Total"}),
    );
    assert_eq!(value(&mut s), before);
    // an accent is another name
    let e = s.execute(
        "measure.add",
        &json!({"table": "Données", "name": "Autre", "expression": "[Hivér]"}),
    );
    assert!(e.is_err(), "{e:?}");
}

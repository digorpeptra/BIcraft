//! Undo gives back exactly what was there: on generated models and reports, a random sequence of
//! commands, each with parameters drawn from what the session holds (`undo_params.rs`), is undone
//! step by step and redone.
//!
//! - After every command, undo and redo the model, the report, the model diagram, the editor
//!   settings and the read errors are those of that state, and each command is one undo step.
//! - The project written before the commands and after undoing them is the same bytes, and redo
//!   writes the changed one again; half of the sequences save after every step, so they undo past
//!   the saves too. Of a PBIX's data, whose bytes hold the time they were written at, the model and
//!   the rows are compared.
//! - After every step the session answers its queries (every visual's data, each table's rows, each
//!   measure, the checks and lists) as a new session that opens the project just written does.
//!
//! A failure is shrunk to the shortest sequence that still fails, printed with its parameters.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more sequences or others, `BICRAFT_FUZZ_ONLY` those
//! around the commands whose id holds its text.
//!
//! Every command that changes the session is drawn, at least once from 219 sequences on, or is in
//! [`NOT_UNDONE`] with the reason why undo leaves it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_engine::{COMMANDS, Interactions, Report, Session, SnapshotLimits, is_mutating};
use bicraft_model::SemanticModel;
use bicraft_opc::Package;
use serde_json::{Value, json};

use super::params::{Draw, Rng, dax_column, dax_measure, dax_table};
use crate::tempdir::TempDir;

/// The commands that change the session and that undo leaves as they are, with the reason.
const NOT_UNDONE: &[(&str, &str)] = &[
    ("file.open", "replaces the document and starts a new history"),
    ("model.new", "replaces the document and starts a new history"),
    ("template.new", "replaces the document and starts a new history"),
    (
        "file.take_changes",
        "another program's edits, a step of its own that only `anyone` takes back",
    ),
    ("file.save", "writes a file"),
    ("file.save_as", "writes a file"),
    ("project.new", "writes a file"),
    ("model.refresh", "loads the rows into the file"),
    ("model.forget_data", "deletes the rows kept beside the project"),
    ("file.set_cache_abf", "names the file the rows are read from"),
    ("recovery.apply", "replays edits, each a step of its own"),
    ("recovery.discard", "deletes a journal"),
    (
        "source.credentials",
        "a setting of the session, never of the file",
    ),
    ("source.sign_in", "a setting of the session, never of the file"),
    ("source.sign_out", "a setting of the session, never of the file"),
    ("source.proxy", "a setting of the user, never of the file"),
    ("view.kept", "a setting of the user, never of the file"),
    ("source.privacy", "a setting of the session, never of the file"),
    ("view.set_language", "how the session shows the file"),
    ("view.set_culture", "how the session shows the file"),
    ("view.set_as_of", "how the session shows the file"),
    ("view.set_direct_query", "how the session shows the file"),
    ("dax.set_queries", "text tabs with their own editor's undo"),
    ("tmdl.set_scripts", "text tabs with their own editor's undo"),
    ("dax.clear_cache", "changes nothing the file holds"),
    ("dax.aggregations", "changes nothing the file holds"),
    ("dax.memory", "changes nothing the file holds"),
    ("edit.undo", "the history itself"),
    ("edit.redo", "the history itself"),
];

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn env_number(name: &str) -> Option<u64> {
    bicraft_env::var(name).ok()?.trim().parse().ok()
}

// ---- the generated projects -------------------------------------------------------------------

const RANGE: &str = "#datetime(2024, 1, 1, 0, 0, 0) meta [IsParameterQuery = true, Type = \"DateTime\", IsParameterQueryRequired = true]";
const LOG: &str = "let\n    Source = #table(type table [At = datetime, N = Int64.Type], {{#datetime(2024, 1, 1, 0, 0, 0), 1}}),\n    Kept = Table.SelectRows(Source, each [At] >= RangeStart and [At] < RangeEnd)\nin\n    Kept";
const LIVE: &str = "let\n    Source = Sql.Database(\"srv.example.com\", \"shop\"),\n    T = Source{[Schema=\"dbo\", Item=\"Live\"]}[Data]\nin\n    T";

/// What a sequence starts from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// A PBIP project.
    Project,
    /// The model and the report in one file, with the stored rows.
    Pbix,
    /// A model alone, without a report.
    Bim,
}

#[derive(Debug, Clone)]
struct Base {
    kind: Kind,
    dir: PathBuf,
    /// The file to open, in `dir`.
    file: &'static str,
}

/// How many starts there are; the last one is the `model.bim`.
const STARTS: usize = 6;

/// The guid of the custom visual the commands import.
const TINY: &str = "bicraftUndoTiny5C1B7E2A90D34F68";

/// Its package.
fn pbiviz() -> Vec<u8> {
    let guid = TINY;
    let visual =
        json!({"name": "undoTiny", "displayName": "Tiny visual", "guid": guid, "version": "1.0.0.0"});
    let manifest = json!({"build": "6.1.0", "version": "1.0.0.0", "visual": visual, "author": {"name": "BIcraft tests"},
        "resources": [{"resourceId": "rId0", "sourceType": 5, "file": format!("resources/{guid}.pbiviz.json")}]});
    let content = json!({"visual": visual, "apiVersion": "5.3.0", "author": {"name": "BIcraft tests"},
        "capabilities": {"dataRoles": [{"name": "value", "kind": "Measure", "displayName": "Value"}]},
        "stringResources": {}, "content": {"js": "var undoTiny = 1;", "css": ""}});
    let mut p = Package::default();
    p.put("package.json", manifest.to_string().into_bytes(), false);
    p.put(
        &format!("resources/{guid}.pbiviz.json"),
        content.to_string().into_bytes(),
        false,
    );
    p.to_bytes().unwrap()
}

/// Writes the files the commands read into `dir`: another project, a theme, a custom visual.
fn write_files(dir: &Path) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Other"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Stock", "csv": "Product,Units\nA,4\nB,7\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Stock", "name": "On hand", "expression": "SUM(Stock[Units])"}),
    );
    run(
        &mut s,
        "function.add",
        json!({"name": "Shared.Twice", "expression": "(x: numeric) => x * 2"}),
    );
    run(&mut s, "role.add", json!({"name": "Clerks"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Shift", "expression": "3 meta [IsParameterQuery = true, Type = \"Number\", IsParameterQueryRequired = true]"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Category", "field": "Stock[Product]"}, {"role": "Y", "field": "[On hand]"}]}),
    );
    run(
        &mut s,
        "theme.set_colors",
        json!({"data_colors": ["#1F77B4", "#FF7F0E"]}),
    );
    run(
        &mut s,
        "bookmark.capture",
        json!({"display_name": "Imported view"}),
    );
    run(&mut s, "theme.export", json!({"path": dir.join("theme.json")}));
    run(
        &mut s,
        "identity.export",
        json!({"name": "Press", "path": dir.join("identity.json")}),
    );
    std::fs::write(dir.join("tiny.pbiviz"), pbiviz()).unwrap();
    run(&mut s, "project.new", json!({"dir": dir, "name": "Other"}));
}

/// Builds the start number `n` in `dir`.
fn build(dir: &Path, n: usize) -> Base {
    let mut r = Rng::new(0x5EED + n as u64);
    let mut s = Session::new();
    let mut step = |id: &str, p: Value| run(&mut s, id, p);
    step("model.new", json!({"name": "Shop"}));
    // names that need quoting in DAX, TMDL and file names
    let sales = r.one(&["Sales", "Ventes d'été", "Sales 2024"]);
    let region = r.one(&["Region", "Pays/région", "Region"]);
    let mut csv = format!("Id,Product,{region},Amount,Qty,Date\n");
    for i in 0..r.below(14) {
        csv.push_str(&format!(
            "{i},{},{},{},{},2024-0{}-0{}\n",
            r.one(&["A", "B", "C", "", "Z"]),
            r.one(&["North", "South", "Été", ""]),
            r.one(&["1.5", "20", "-3.25", ""]),
            r.below(9),
            1 + r.below(9),
            1 + r.below(9)
        ));
    }
    // an empty file gives no types: one row at least
    csv.push_str("99,A,North,7,2,2024-02-29\n");
    step("table.import", json!({"name": sales, "csv": csv}));
    step(
        "table.import",
        json!({"name": "Product", "csv": "Product,Name,Colour,Price\nA,Alpha,Red,10\nB,Bêta,Red,12.5\nC,Gamma,Blue,\n"}),
    );
    let q = |c: &str| dax_column(sales, c);
    let base_measure = "Total";
    step(
        "measure.add",
        json!({"table": sales, "name": base_measure, "expression": format!("SUM({})", q("Amount")), "format_string": "#,0.00"}),
    );
    step(
        "measure.add",
        json!({"table": sales, "name": "Units [net]", "expression": format!("SUM({}) + 0", q("Qty"))}),
    );
    step(
        "measure.add",
        json!({"table": "Product", "name": "Average", "expression": format!("DIVIDE([Total], COUNTROWS({}))", dax_table(sales)), "display_folder": "KPI"}),
    );
    step(
        "column.add",
        json!({"table": sales, "name": "Double", "data_type": "double", "expression": format!("{} * 2", q("Amount"))}),
    );
    step(
        "relationship.add",
        json!({"from": q("Product"), "to": "Product[Product]", "name": "sales to product"}),
    );
    step(
        "hierarchy.add",
        json!({"table": "Product", "name": "Products", "levels": ["Colour", "Name"]}),
    );
    step("role.add", json!({"name": "Readers"}));
    step(
        "role.set_filter",
        json!({"role": "Readers", "table": "Product", "filter_expression": "Product[Colour] = \"Red\""}),
    );
    step("culture.add", json!({"name": "fr-FR"}));
    step(
        "translation.set",
        json!({"culture": "fr-FR", "object": {"table": "Product"}, "property": "caption", "value": "Produit"}),
    );
    step("perspective.add", json!({"name": "Short", "tables": ["Product"]}));
    step(
        "expression.add",
        json!({"name": "Region", "expression": "\"North\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]"}),
    );
    step(
        "function.add",
        json!({"name": "Lib.Twice", "expression": "(x: numeric, y) => x * 2 + y"}),
    );
    step("diagram.add", json!({"name": "Second", "tables": ["Product"]}));
    step(
        "query.set_group",
        json!({"name": "Product", "group": "Dimensions"}),
    );
    // an unloaded query beside the parameters
    step(
        "expression.add",
        json!({"name": "Staging", "expression": "#table(type table [Product = text, Units = Int64.Type], {{\"A\", 1}, {\"B\", 2}})"}),
    );
    // the parts not every model has: a calculation group, an incremental refresh, a table queried
    // live with its aggregations, auto date tables
    if n != 1 {
        step("calculation_group.add", json!({"name": "Show as"}));
        step(
            "calculation_item.add",
            json!({"group": "Show as", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        );
    }
    if n != 2 {
        for p in ["RangeStart", "RangeEnd"] {
            step("expression.add", json!({"name": p, "expression": RANGE}));
        }
        step(
            "table.add",
            json!({"name": "Log", "partition": {"source_type": "m", "expression": LOG}}),
        );
        for (c, ty) in [("At", "dateTime"), ("N", "int64")] {
            step("column.add", json!({"table": "Log", "name": c, "data_type": ty}));
        }
    }
    if n != 3 {
        step(
            "table.add",
            json!({"name": "Live", "partition": {"source_type": "m", "expression": LIVE}}),
        );
        for (c, ty) in [("Id", "int64"), ("Amount", "double")] {
            step("column.add", json!({"table": "Live", "name": c, "data_type": ty}));
        }
        step(
            "table.set_storage_mode",
            json!({"table": "Live", "mode": "directQuery"}),
        );
        step(
            "table.import",
            json!({"name": "Agg", "m": "#table(type table [Id = Int64.Type, Amount = number], {{1, 2.5}})"}),
        );
    }
    if n == 3 {
        step("model.set", json!({"auto_date_time": true}));
    }
    if n + 1 == STARTS {
        run(&mut s, "file.save_as", json!({"path": dir.join("Shop.bim")}));
        return Base {
            kind: Kind::Bim,
            dir: dir.to_path_buf(),
            file: "Shop.bim",
        };
    }
    step("report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let chart = r.one(&["clusteredColumnChart", "lineChart", "clusteredBarChart"]);
    for (ty, x, y, fields) in [
        (
            chart,
            0,
            0,
            json!([{"role": "Category", "field": q(region)}, {"role": "Y", "field": "[Total]"}]),
        ),
        (
            "slicer",
            420,
            0,
            json!([{"role": "Values", "field": "Product[Colour]"}]),
        ),
        (
            "tableEx",
            0,
            320,
            json!([{"role": "Values", "field": "Product[Name]"}, {"role": "Values", "field": "[Total]"}, {"role": "Values", "field": format!("Sum({})", q("Qty"))}]),
        ),
        (
            "pivotTable",
            420,
            320,
            json!([{"role": "Rows", "field": "Product[Colour]"}, {"role": "Rows", "field": "Product[Name]"}, {"role": "Values", "field": "[Average]"}]),
        ),
    ] {
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 400, "height": 300, "fields": fields}),
        );
    }
    let chart = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": page, "visual": chart, "field": "[Total]"}),
    );
    let second = run(&mut s, "page.add", json!({"display_name": "Détail"}))["page"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.add",
        json!({"page": second, "visual_type": "shapeMap", "x": 10, "y": 10, "width": 300, "height": 300,
               "fields": [{"role": "Category", "field": "Product[Product]"}, {"role": "Value", "field": "[Total]"}]}),
    );
    run(
        &mut s,
        "visual.add",
        json!({"page": second, "visual_type": "bicraftOrgChart", "x": 320, "y": 10, "width": 300, "height": 300,
               "fields": [{"role": "id", "field": "Product[Product]"}, {"role": "parent", "field": "Product[Colour]"}, {"role": "label", "field": "Product[Name]"}]}),
    );
    run(
        &mut s,
        "visual.add",
        json!({"page": second, "visual_type": "bicraftLineAreaPlus", "x": 640, "y": 320, "width": 300, "height": 300,
               "fields": [{"role": "axis", "field": q("Date")}, {"role": "value", "field": "[Total]"}]}),
    );
    run(
        &mut s,
        "textbox.add",
        json!({"page": second, "text": "Hello\nworld", "x": 640, "y": 10, "width": 200, "height": 80}),
    );
    run(
        &mut s,
        "report_measure.add",
        json!({"table": "Product", "name": "Report total", "expression": "[Total] + 1"}),
    );
    run(
        &mut s,
        "report.filter",
        json!({"field": "Product[Colour]", "not_in": ["Green"]}),
    );
    run(&mut s, "bookmark.capture", json!({"display_name": "Start"}));
    run(
        &mut s,
        "theme.set_colors",
        json!({"data_colors": ["#112233", "#445566"]}),
    );
    if n + 2 == STARTS {
        run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbix")}));
        return Base {
            kind: Kind::Pbix,
            dir: dir.to_path_buf(),
            file: "Shop.pbix",
        };
    }
    run(
        &mut s,
        "project.new",
        json!({"dir": dir, "name": "Shop", "format": if n == 1 {"tmsl"} else {"tmdl"}}),
    );
    // query references as other tools leave them, for the commands that repair them
    stale_query_refs(dir);
    Base {
        kind: Kind::Project,
        dir: dir.to_path_buf(),
        file: "Shop.pbip",
    }
}

/// Names a matrix's measure after another one (`visual.fix_query_refs`), and shows a table's last
/// field twice, the second time under a suffix (`report.repair`).
fn stale_query_refs(dir: &Path) {
    for (name, bytes) in read_files(dir) {
        let mut text = String::from_utf8(bytes).unwrap_or_default();
        if name.ends_with("visual.json") && text.contains("\"pivotTable\"") {
            text = text.replace(
                "\"queryRef\": \"Product.Average\"",
                "\"queryRef\": \"Product.Mean\"",
            );
        } else if name.ends_with("visual.json") && text.contains("\"tableEx\"") {
            let mut v: Value = serde_json::from_str(&text).unwrap();
            let shown = v
                .pointer_mut("/visual/query/queryState/Values/projections")
                .and_then(Value::as_array_mut)
                .unwrap();
            let mut again = shown.last().unwrap().clone();
            again["queryRef"] = json!(format!("{}1", again["queryRef"].as_str().unwrap()));
            shown.push(again);
            text = serde_json::to_string_pretty(&v).unwrap();
        } else {
            continue;
        }
        std::fs::write(dir.join(name), text).unwrap();
    }
}

// ---- what is compared -------------------------------------------------------------------------

/// The files under `dir`, by their `/`-separated names.
fn read_files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let name: Vec<_> = p
                    .strip_prefix(root)
                    .unwrap()
                    .iter()
                    .map(|c| c.to_string_lossy().into_owned())
                    .collect();
                out.insert(name.join("/"), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The files of a start as they are compared: a PBIX's parts, but its data (the times it was
/// written at are in it; the model and the rows are compared as they are read back).
fn written(base: &Base, dir: &Path) -> BTreeMap<String, Vec<u8>> {
    match base.kind {
        Kind::Project => read_files(dir),
        Kind::Bim => [(base.file.to_string(), std::fs::read(dir.join(base.file)).unwrap())].into(),
        Kind::Pbix => Package::open(&dir.join(base.file))
            .unwrap()
            .parts
            .iter()
            .filter(|p| p.name != "DataModel")
            .map(|p| (p.name.clone(), p.data.to_vec()))
            .collect(),
    }
}

fn copy_dir(from: &Path, to: &Path) {
    for (name, bytes) in read_files(from) {
        let at = to.join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
}

/// Everything undo puts back.
#[derive(Debug, Clone, PartialEq)]
struct Shot {
    model: Option<SemanticModel>,
    report: Option<Report>,
    diagram: Option<String>,
    editor: Option<String>,
    errors: (Option<String>, Option<String>),
    /// The user confirmed the file's option to ignore the privacy levels.
    confirmed: bool,
}

fn shot(s: &Session, base: &Base) -> Shot {
    let mut model = s.model.clone();
    // a PBIX numbers its objects as they are added: a table given new rows by a save goes last, a
    // measure moved to another table keeps its number, a role's filter given back gets a new one
    if base.kind == Kind::Pbix
        && let Some(m) = &mut model
    {
        m.tables.sort_by(|a, b| a.name.cmp(&b.name));
        for t in &mut m.tables {
            t.measures.sort_by(|a, b| a.name.cmp(&b.name));
        }
        m.relationships.sort_by(|a, b| a.name.cmp(&b.name));
        m.roles.sort_by(|a, b| a.name.cmp(&b.name));
        for r in &mut m.roles {
            r.table_permissions.sort_by(|a, b| a.table.cmp(&b.table));
        }
    }
    Shot {
        model,
        report: s.report.clone(),
        diagram: s.diagram_layout.clone(),
        editor: s.editor_settings.clone(),
        errors: (s.model_error.clone(), s.report_error.clone()),
        confirmed: s.privacy.ignore_confirmed,
    }
}

/// The first places where two JSON values differ.
fn differences(a: &Value, b: &Value, at: &str, out: &mut Vec<String>) {
    if out.len() > 6 || a == b {
        return;
    }
    let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()).collect::<BTreeSet<_>>() {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => differences(p, q, &format!("{at}/{k}"), out),
                    (p, q) => out.push(format!(
                        "{at}/{k}: {} | {}",
                        p.map_or("(none)".into(), short),
                        q.map_or("(none)".into(), short)
                    )),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                differences(p, q, &format!("{at}/{i}"), out);
            }
        }
        _ => out.push(format!("{at}: {} | {}", short(a), short(b))),
    }
}

fn json_difference<T: serde::Serialize>(a: &T, b: &T) -> String {
    let (a, b) = (serde_json::to_value(a).unwrap(), serde_json::to_value(b).unwrap());
    let mut out = Vec::new();
    differences(&a, &b, "", &mut out);
    out.join("\n      ")
}

fn same_shot(got: &Shot, want: &Shot) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    let mut out = String::new();
    if got.model != want.model {
        out.push_str(&format!(
            "\n    model {}",
            json_difference(&got.model, &want.model)
        ));
    }
    if got.report != want.report {
        out.push_str(&format!(
            "\n    report {}",
            json_difference(&got.report, &want.report)
        ));
    }
    if got.diagram != want.diagram {
        out.push_str(&format!("\n    diagram {:?} | {:?}", got.diagram, want.diagram));
    }
    if got.editor != want.editor {
        out.push_str(&format!(
            "\n    editor settings {:?} | {:?}",
            got.editor, want.editor
        ));
    }
    if got.errors != want.errors {
        out.push_str(&format!("\n    errors {:?} | {:?}", got.errors, want.errors));
    }
    if got.confirmed != want.confirmed {
        out.push_str(&format!(
            "\n    privacy option confirmed {} | {}",
            got.confirmed, want.confirmed
        ));
    }
    Err(out)
}

fn same_files(got: &BTreeMap<String, Vec<u8>>, want: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    let mut out = String::new();
    for k in got.keys().chain(want.keys()).collect::<BTreeSet<_>>() {
        match (got.get(k), want.get(k)) {
            (Some(a), Some(b)) if a == b => {}
            (Some(a), Some(b)) => {
                let (a, b) = (String::from_utf8_lossy(a), String::from_utf8_lossy(b));
                let line = a
                    .lines()
                    .zip(b.lines())
                    .find(|(x, y)| x != y)
                    .unwrap_or(("(shorter)", "(or longer)"));
                out.push_str(&format!("\n    {k}: {:?} | {:?}", line.0, line.1));
            }
            (Some(_), None) => out.push_str(&format!("\n    {k}: written, not expected")),
            (None, _) => out.push_str(&format!("\n    {k}: missing")),
        }
    }
    Err(out)
}

/// The fields of an answer that say when or where it was computed, not what it is.
const VOLATILE: &[&str] = &[
    "revision",
    "last_command",
    "dirty",
    "report_dirty",
    "ms",
    "elapsed_ms",
    "at_ms",
    "duration_ms",
    "eval_ms",
    "generation",
    // what the buttons may do now
    "commands",
    "unsaved",
    // the user's, asked again in a new session ([`Shot::confirmed`])
    "ignore_privacy_levels_confirmed",
    // the file open, not what it holds
    "source",
    "saved_in",
    "data_source",
    // which of BIcraft's own visuals the report embeds: a save leaves out those nothing uses
    "bicraft_visuals",
    "bicraft",
    "count",
];
/// Lists without an order of their own, and what names their items: a new session reads a page's
/// visuals by name (`z` and `tab_order` are their order), and a PBIX its tables, measures and roles as
/// they were added.
const UNORDERED: &[(&str, &[&str])] = &[
    ("visuals", &["name"]),
    ("segments", &["visual"]),
    ("tables", &["name", "table"]),
    ("measures", &["name"]),
    ("roles", &[]),
    ("security", &["name"]),
    ("queries", &["name"]),
    ("edges", &["from", "to"]),
    ("nodes", &["id", "table"]),
    ("sources", &["object", "function"]),
    ("relationships", &["name"]),
    ("issues", &["rule", "code", "message", "page", "visual"]),
    ("objects", &["kind", "table", "name"]),
    ("unused", &["kind", "table", "name"]),
];

/// Whether `name` is the guid of one of BIcraft's own visuals.
fn is_own_visual(name: &str) -> bool {
    name.starts_with("bicraft") && name != TINY
}

fn settle(v: &mut Value, dir: &str) {
    match v {
        Value::Object(o) => {
            for k in VOLATILE {
                o.remove(*k);
            }
            o.values_mut().for_each(|x| settle(x, dir));
            for (k, by) in UNORDERED {
                if let Some(Value::Array(a)) = o.get_mut(*k) {
                    a.sort_by_key(|v| match by {
                        [] => vec![v.to_string()],
                        by => by.iter().map(|b| v[*b].to_string()).collect(),
                    });
                }
            }
        }
        Value::Array(a) => {
            // which of two visuals the warning names follows their order in the report
            a.retain(|x| {
                !x["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("overlaps visual"))
            });
            a.retain(|x| !(x.get("name").and_then(Value::as_str)).is_some_and(is_own_visual));
            a.iter_mut().for_each(|x| settle(x, dir));
        }
        Value::String(s) => {
            // what to do about a table without rows depends on the file open
            if let Some(at) = s.find("; the file holds no loaded data yet") {
                s.truncate(at);
            }
            *s = s.replace(dir, "<dir>");
        }
        _ => {}
    }
}

/// The data-load options of `model.set`, which are kept beside the model and not in a model.bim.
const BIM_DROPS: [&str; 4] = [
    "autodetect_relationships",
    "relationship_import",
    "relationship_refresh",
    "parallel_loading",
];

type Answers = Vec<(String, Value)>;

/// What the session answers: its snapshot (every visual's data, the checks), each table's rows,
/// each measure, and the lists the panes show.
fn answers(s: &mut Session, dir: &Path, base: &Base) -> Answers {
    let mut out: Answers = Vec::new();
    let limits = SnapshotLimits {
        data_budget_ms: 60_000,
        ..SnapshotLimits::default()
    };
    out.push((
        "snapshot".into(),
        s.snapshot_view_with(&Interactions::default(), &limits),
    ));
    let mut queries = Vec::new();
    for t in s.model.iter().flat_map(|m| m.tables.iter()) {
        if !t.columns.is_empty() {
            queries.push(format!("EVALUATE {}", dax_table(&t.name)));
        }
        for m in &t.measures {
            queries.push(format!("EVALUATE ROW(\"v\", {})", dax_measure(&m.name)));
        }
    }
    for q in queries {
        let a = s
            .execute("dax.evaluate", &json!({"query": q, "max_rows": 200}))
            .unwrap_or_else(|e| json!({"error": e}));
        out.push((q, a));
    }
    for id in [
        "model.unused",
        "query.list",
        "query.dependencies",
        "sources.list",
        "parameter.list",
        "translation.list",
        "relationship.list",
        "bookmark.list",
        "slicer.sync_list",
        "report_measure.list",
        "report.custom_visuals",
        "report.check",
        "theme.get",
        "identity.list",
    ] {
        let a = s.execute(id, &json!({})).unwrap_or_else(|e| json!({"error": e}));
        out.push((id.into(), a));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    let dir = dir.to_string_lossy().into_owned();
    let paused = s
        .report
        .as_ref()
        .is_some_and(|r| serde_json::to_value(&r.extra).is_ok_and(|v| v["settings"]["pauseQueries"] == true));
    for (_, v) in &mut out {
        settle(v, &dir);
        // a model.bim holds neither the model diagram nor the data-load options, and keeps no rows: the
        // project its state is written into, for a report, tells of those
        if base.kind == Kind::Bim
            && let Some(m) = v.get_mut("model").and_then(Value::as_object_mut)
        {
            m.remove("diagram");
            m.remove("data_state");
            for k in BIM_DROPS {
                m.remove(k);
            }
        }
        // a paused report shows the data it last had, a new session none
        if paused {
            for visual in v
                .pointer_mut("/report/pages")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .filter_map(|p| p["visuals"].as_array_mut())
                .flatten()
            {
                for k in ["data", "data_state", "text", "preview_reason"] {
                    visual[k] = Value::Null;
                }
            }
        }
    }
    out
}

fn same_answers(got: &Answers, want: &Answers) -> Result<(), String> {
    if got == want {
        return Ok(());
    }
    let mut out = String::new();
    if got.len() != want.len() {
        out.push_str(&format!("\n    {} answers | {}", got.len(), want.len()));
    }
    for ((q, a), (r, b)) in got.iter().zip(want) {
        if q != r {
            out.push_str(&format!("\n    {q} | {r}"));
        } else if a != b {
            out.push_str(&format!("\n    {q}: {}", json_difference(a, b)));
        }
    }
    Err(out)
}

// ---- a sequence -------------------------------------------------------------------------------

/// A command and the seed its parameters are drawn from.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Step {
    id: &'static str,
    seed: u64,
}

#[derive(Debug, Clone)]
struct Case {
    base: usize,
    /// The session saves its project after every step, undo and redo.
    saves: bool,
    steps: Vec<Step>,
}

/// What one run of a case did.
#[derive(Debug, Default)]
struct Ran {
    /// The commands that changed the session (id), in order, with their parameters.
    changed: Vec<(&'static str, Value)>,
    /// What the refused ones said, and the parameters of those that changed nothing.
    refused: Vec<(&'static str, String)>,
    /// The states a PBIX does not take, and why.
    unsaved: Vec<(String, String)>,
}

#[derive(Debug)]
struct Failure {
    what: String,
    ran: Ran,
}

fn undo_count(s: &mut Session) -> usize {
    run(s, "edit.history", json!({}))["undo"]
        .as_array()
        .unwrap()
        .len()
}

fn save(s: &mut Session, base: &Base) -> Result<(), String> {
    let p = if base.kind == Kind::Pbix {
        json!({"backup": false})
    } else {
        json!({})
    };
    s.execute("file.save", &p).map(|_| ())
}

/// Writes the session's state as a new session on a copy of the start would save it; returns
/// the file to open.
fn write_apart(s: &Session, base: &Base, dir: &Path) -> Result<PathBuf, String> {
    let _ = std::fs::remove_dir_all(dir);
    copy_dir(&base.dir, dir);
    let mut w = Session::new();
    run(&mut w, "file.open", json!({"path": dir.join(base.file)}));
    w.model = s.model.clone();
    w.report = s.report.clone();
    w.diagram_layout = s.diagram_layout.clone();
    w.editor_settings = s.editor_settings.clone();
    w.dirty = true;
    w.report_dirty = true;
    save(&mut w, base)?;
    // a model.bim holds no report: the one added is written with its model into a project
    if base.kind == Kind::Bim && s.report.is_some() {
        run(
            &mut w,
            "project.new",
            json!({"dir": dir.join("project"), "name": "Shop"}),
        );
        return Ok(dir.join("project").join("Shop.pbip"));
    }
    Ok(dir.join(base.file))
}

fn fresh_answers(file: &Path, base: &Base) -> Answers {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": file}));
    answers(&mut s, file.parent().unwrap(), base)
}

/// A state of the session: what it holds, what is written, what it answers.
struct Known {
    shot: Shot,
    /// `None` for a state a PBIX does not take (`file.save` refuses it, saying why).
    written: Option<(BTreeMap<String, Vec<u8>>, Answers)>,
}

/// Runs a case in `dir`; `Err` names the property that fails.
/// The case, run again when it failed while the day changed: a session that answered before midnight and a new
/// one that answers after it do not have the same today.
fn run_case(case: &Case, bases: &[Base], files: &Path, dir: &Path) -> Result<Ran, Failure> {
    let day = || bicraft_engine::utc_now_ms().div_euclid(86_400_000);
    let started = day();
    match run_once(case, bases, files, dir) {
        Err(_) if day() != started => run_once(case, bases, files, &dir.join("the day after")),
        ran => ran,
    }
}

fn run_once(case: &Case, bases: &[Base], files: &Path, dir: &Path) -> Result<Ran, Failure> {
    let mut ran = Ran::default();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_steps(case, bases, files, dir, &mut ran)
    }));
    let what = match run {
        Ok(Ok(())) => return Ok(ran),
        Ok(Err(what)) => what,
        Err(p) => format!(
            "a panic: {}",
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_default()
        ),
    };
    Err(Failure { what, ran })
}

fn run_steps(case: &Case, bases: &[Base], files: &Path, dir: &Path, ran: &mut Ran) -> Result<(), String> {
    let base = &bases[case.base];
    let (own, apart) = (dir.join("own"), dir.join("apart"));
    copy_dir(&base.dir, &own);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": own.join(base.file)}));
    // the file as the session writes it
    save(&mut s, base)?;
    let known = |s: &mut Session, what: &str, ran: &mut Ran| -> Result<Known, String> {
        let saved = if case.saves {
            save(s, base).map(|()| (written(base, &own), own.join(base.file)))
        } else {
            write_apart(s, base, &apart).map(|file| (written(base, &apart), file))
        };
        let written = match saved {
            Ok((files, file)) => {
                let want = fresh_answers(&file, base);
                same_answers(&answers(s, &own, base), &want).map_err(|e| {
                    format!("{what}: the session does not answer as a new one over the saved file{e}")
                })?;
                Some((files, want))
            }
            Err(e) if base.kind == Kind::Pbix => {
                ran.unsaved.push((what.to_string(), e));
                None
            }
            Err(e) => return Err(format!("{what}: not saved: {e}")),
        };
        Ok(Known {
            shot: shot(s, base),
            written,
        })
    };
    let mut states = vec![known(&mut s, "at the start", ran)?];
    let start = written(base, &own);
    for step in &case.steps {
        let p = Draw {
            r: Rng::new(step.seed),
            s: &mut s,
            files,
        }
        .params(step.id);
        let Some(p) = p else {
            ran.refused.push((step.id, "(nothing to draw)".into()));
            continue;
        };
        let before = undo_count(&mut s);
        let result = s.execute(step.id, &p);
        let after = shot(&s, base);
        let last = states.last().unwrap();
        let what = format!("after {} {p}", step.id);
        let steps = undo_count(&mut s) - before;
        match result {
            Err(e) => {
                ran.refused.push((step.id, e.clone()));
                same_shot(&after, &last.shot)
                    .map_err(|d| format!("{what}: refused ({e}), but it changed the session{d}"))?;
                if steps != 0 {
                    return Err(format!("{what}: refused, but it is an undo step"));
                }
                continue;
            }
            Ok(_) if after == last.shot => {
                if steps != 0 {
                    return Err(format!("{what}: an undo step that changes nothing"));
                }
                ran.refused.push((step.id, format!("changed nothing: {p}")));
                continue;
            }
            Ok(_) => {}
        }
        if steps != 1 {
            return Err(format!("{what}: {steps} undo steps"));
        }
        ran.changed.push((step.id, p));
        states.push(known(&mut s, &what, ran)?);
    }
    let same = |s: &mut Session, k: &Known, what: &str, last: bool| -> Result<(), String> {
        same_shot(&shot(s, base), &k.shot).map_err(|e| format!("{what}{e}"))?;
        let Some((files, want)) = &k.written else {
            return Ok(());
        };
        same_answers(&answers(s, &own, base), want)
            .map_err(|e| format!("{what}: the session does not answer as it did there{e}"))?;
        if case.saves || last {
            save(s, base).map_err(|e| format!("{what}: not saved: {e}"))?;
            same_files(&written(base, &own), files).map_err(|e| format!("{what}: the file written{e}"))?;
        }
        Ok(())
    };
    let steps = ran.changed.clone();
    let n = steps.len();
    for (i, (id, p)) in steps.iter().enumerate().rev() {
        run(&mut s, "edit.undo", json!({}));
        same(&mut s, &states[i], &format!("undo of {id} {p}"), i == 0)?;
    }
    same_files(&written(base, &own), &start).map_err(|e| format!("after undoing everything{e}"))?;
    if n > 0 && base.kind != Kind::Bim && (s.dirty || s.report_dirty) {
        let flags = (s.dirty, s.report_dirty);
        return Err(format!("unsaved changes (model, report) after a save: {flags:?}"));
    }
    for (i, (id, p)) in steps.iter().enumerate() {
        run(&mut s, "edit.redo", json!({}));
        same(&mut s, &states[i + 1], &format!("redo of {id} {p}"), i + 1 == n)?;
    }
    Ok(())
}

/// A command that gives another one something to work on, run just before it.
const PREPARED: &[(&str, &str)] = &[
    ("parameter.fix_field", "parameter.fields"),
    ("table.remove_refresh_policy", "table.set_refresh_policy"),
    ("partition.remove", "partition.add"),
    ("diagram.remove_tables", "diagram.add"),
    ("diagram.remove", "diagram.add"),
    ("visual.remove_custom", "visual.import_custom"),
    ("report.rebind", "measure.remove"),
    ("report.remove_reference", "measure.remove"),
    ("visual.edit_sparkline", "visual.add_sparkline"),
    ("visual.calculation.set", "visual.calculation.add"),
    ("visual.calculation.remove", "visual.calculation.add"),
    ("icon.set", "icon.add"),
    ("image.set", "image.add"),
    ("visual.set_action", "button.add"),
    ("bookmark.ungroup", "bookmark.group"),
    ("bookmark.rename_group", "bookmark.group"),
    ("visual.rename_group", "visual.group"),
    ("visual.ungroup", "visual.group"),
    ("visual.mobile_format", "visual.mobile"),
    ("visual.mobile_remove_all", "visual.mobile"),
    ("model.refresh_schema", "partition.set"),
    ("model.apply_value_styles", "column.set_value_styles"),
    ("model.apply_value_styles", "column.set_value_styles"),
    ("theme.remove", "theme.set_colors"),
    ("visual.clear_filters", "visual.filter"),
    ("page.clear_filters", "page.filter"),
    ("bookmark.apply", "page.set_active"),
    ("bookmark.apply", "visual.set_hidden"),
    ("query_group.order", "query_group.add"),
    ("query_group.order", "query_group.add"),
];

/// Whether `id` needs no report.
fn is_model_command(id: &str) -> bool {
    use bicraft_engine::Need;
    COMMANDS
        .iter()
        .any(|c| c.id == id && !c.enabled.contains(&Need::Report))
}

/// The command case `i` turns around: the first cases go through every kind of command, and as many
/// cases as there are commands through each of them.
fn focus(i: usize, commands: &[&'static str]) -> &'static str {
    commands[i * 61 % commands.len()]
}

/// Case `i` of `seed`: some commands at random, around one of its own.
fn case(seed: u64, i: usize, commands: &[&'static str]) -> Case {
    let mut r = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(i as u64));
    let focus = focus(i, commands);
    let mut steps: Vec<Step> = (0..2 + r.below(5))
        .map(|_| Step {
            id: r.one(commands),
            seed: r.next(),
        })
        .collect();
    for _ in 0..3 {
        let at = r.below(steps.len() + 1);
        let own = |id: &'static str, seed: u64| Step { id, seed };
        steps.insert(at, own(focus, r.next()));
        for (_, first) in PREPARED.iter().filter(|(id, _)| *id == focus) {
            steps.insert(at, own(first, r.next()));
        }
    }
    // a model alone has no report, and only there one is started
    let base = match focus {
        "report.new" => STARTS - 1,
        id if is_model_command(id) => r.below(STARTS),
        _ => r.below(STARTS - 1),
    };
    Case {
        base,
        // a model.bim holds no report to read back
        saves: base != STARTS - 1 && r.chance(50),
        steps,
    }
}

/// Takes steps out of a failing case while it still fails.
fn shrink(case: &Case, first: Failure, bases: &[Base], files: &Path, dir: &Path) -> (Case, Failure) {
    let mut n = 0usize;
    let mut fails = |c: &Case| {
        n += 1;
        let at = dir.join(format!("shrink{n}"));
        let r = run_case(c, bases, files, &at).err();
        let _ = std::fs::remove_dir_all(&at);
        r
    };
    let mut case = case.clone();
    let mut failure = fails(&case).unwrap_or_else(|| Failure {
        what: format!("(it does not fail again) {}", first.what),
        ran: first.ran,
    });
    let mut size = case.steps.len().div_ceil(2).max(1);
    loop {
        let mut i = 0;
        let mut less = false;
        while i < case.steps.len() {
            let mut c = case.clone();
            c.steps.drain(i..(i + size).min(c.steps.len()));
            match fails(&c) {
                Some(f) => {
                    case = c;
                    failure = f;
                    less = true;
                }
                None => i += size,
            }
        }
        if size == 1 && !less {
            return (case, failure);
        }
        size = (size / 2).max(1);
    }
}

/// The commands drawn: all that change the session but [`NOT_UNDONE`].
fn drawn() -> Vec<&'static str> {
    COMMANDS
        .iter()
        .map(|c| c.id)
        .filter(|id| is_mutating(id) && !NOT_UNDONE.iter().any(|(x, _)| x == id))
        .collect()
}

#[test]
fn undo_gives_back_what_was_there_and_redo_the_changed_one() {
    // (the time of the last refresh is shown: a second between two answers would tell them apart)
    let _clock = crate::local_clock::Clock::stopped("2026-06-15T12:00:00Z");
    let tmp = TempDir::new("engine-undo-everything");
    let files = tmp.path().join("files");
    std::fs::create_dir_all(&files).unwrap();
    write_files(&files);
    let bases: Vec<Base> = (0..STARTS)
        .map(|n| {
            let dir = tmp.path().join(format!("base{n}"));
            std::fs::create_dir_all(&dir).unwrap();
            build(&dir, n)
        })
        .collect();
    let commands = drawn();
    let only = bicraft_env::var("BICRAFT_FUZZ_ONLY").ok();
    let seed = env_number("BICRAFT_FUZZ_SEED").unwrap_or(1);
    let cases = env_number("BICRAFT_FUZZ_CASES").map_or(56, |n| n as usize);
    let next = AtomicUsize::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let done: Mutex<BTreeMap<&'static str, usize>> = Mutex::new(BTreeMap::new());
    let refusals: Mutex<BTreeMap<&'static str, String>> = Mutex::new(BTreeMap::new());
    let unsaved: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= cases {
                        return;
                    }
                    if only.as_deref().is_some_and(|o| !focus(i, &commands).contains(o)) {
                        continue;
                    }
                    let case = case(seed, i, &commands);
                    let dir = tmp.path().join(format!("case{i}"));
                    match run_case(&case, &bases, &files, &dir) {
                        Ok(ran) => {
                            let mut d = done.lock().unwrap();
                            for (id, _) in &ran.changed {
                                *d.entry(id).or_default() += 1;
                            }
                            unsaved
                                .lock()
                                .unwrap()
                                .extend(ran.unsaved.into_iter().map(|(what, e)| (e, what)));
                            let mut f = refusals.lock().unwrap();
                            for (id, e) in ran.refused {
                                f.insert(id, e);
                            }
                        }
                        Err(first) => {
                            let (small, failure) = shrink(&case, first, &bases, &files, &dir);
                            let changed = failure.ran.changed.iter().map(|(id, p)| format!("    {id} {p}"));
                            // one of these can be what it takes to fail
                            let refused = failure
                                .ran
                                .refused
                                .iter()
                                .map(|(id, e)| format!("    beside, {id}: {e}"));
                            let steps: Vec<String> = changed.chain(refused).collect();
                            failures.lock().unwrap().push(format!(
                                "case {i} (seed {seed}, start {}, {}):\n{}\n  {}",
                                small.base,
                                if small.saves {
                                    "saved after each step"
                                } else {
                                    "saved at the end"
                                },
                                steps.join("\n"),
                                failure.what
                            ));
                        }
                    }
                    let _ = std::fs::remove_dir_all(&dir);
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    let done = done.into_inner().unwrap();
    let refusals = refusals.into_inner().unwrap();
    for (e, what) in unsaved.into_inner().unwrap() {
        let what: String = what.chars().take(200).collect();
        eprintln!("a PBIX does not take a state: {e}\n    {what}");
    }
    let never: Vec<String> = commands
        .iter()
        .filter(|c| !done.contains_key(*c))
        .map(|c| format!("{c}: {}", refusals.get(c).map_or("not drawn", String::as_str)))
        .collect();
    eprintln!(
        "{cases} sequences, {} commands changed something, {} never did:\n  {}",
        done.len(),
        never.len(),
        never.join("\n  ")
    );
    assert!(
        failures.is_empty(),
        "{} of {cases} sequences fail:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    // the names and so the picks change from run to run: a few find nothing to change
    if cases >= commands.len() && only.is_none() {
        assert!(
            never.len() * 10 < commands.len(),
            "the sequences leave out too much"
        );
    }
}

/// A dry run leaves the session as it is, its revision too, or the next edit of another caller would be refused
/// (G1409).
#[test]
fn a_dry_run_leaves_the_session_and_its_revision() {
    let tmp = TempDir::new("engine-dry-runs");
    let files = tmp.path().join("files");
    let dir = tmp.path().join("base");
    for d in [&files, &dir] {
        std::fs::create_dir_all(d).unwrap();
    }
    write_files(&files);
    let base = build(&dir, 0);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": dir.join(base.file)}));
    let takes = |c: &&bicraft_engine::Command| c.params.contains("dry_run") && is_mutating(c.id);
    let (mut ran, mut never) = (Vec::new(), Vec::new());
    for id in COMMANDS.iter().filter(takes).map(|c| c.id) {
        if NOT_UNDONE.iter().any(|(x, _)| *x == id) {
            continue;
        }
        let done = (0..40).any(|seed| {
            let drawn = Draw {
                r: Rng::new(seed),
                s: &mut s,
                files: &files,
            }
            .params(id);
            let Some(mut p) = drawn else { return false };
            p["dry_run"] = json!(true);
            let (before, revision) = (shot(&s, &base), s.revision);
            let done = s.execute(id, &p).is_ok();
            same_shot(&shot(&s, &base), &before).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
            assert_eq!(s.revision, revision, "{id} {p}");
            done
        });
        if done { ran.push(id) } else { never.push(id) }
    }
    assert!(
        never.is_empty(),
        "no dry run of {never:?} was done, of {ran:?} one was"
    );
}

/// The commands undo does not take back say so wherever they are offered (`list_commands`, the
/// app's tooltips and forms), and no other one does.
#[test]
fn the_commands_undo_leaves_say_so() {
    for c in COMMANDS {
        // Undo and Redo need no such words
        let left = NOT_UNDONE.iter().any(|(id, _)| *id == c.id) && !c.id.starts_with("edit.");
        assert_eq!(c.info().not_undone.is_some(), left, "{}", c.id);
    }
    // the short answer an agent reads first says so too
    let short = |id: &str| {
        let found = bicraft_engine::list_commands(Some(id));
        bicraft_engine::command_listing(found, Some(id), false)["commands"][0].clone()
    };
    assert!(short("model.refresh")["not_undone"].is_string());
    assert!(short("measure.add").get("not_undone").is_none());
}

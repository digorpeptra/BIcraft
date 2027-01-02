//! Generated models and reports taken through chains of conversions: a project in TMDL and in TMSL,
//! `.pbix`, `.pbit`, `model.bim`, legacy and PBIR reports, there and back, edited, undone and saved
//! twice in between. After each step the file, opened by another session, holds the model, the
//! report, the rows and the answers the session had before it, but for what the command announced.
//!
//! `BICRAFT_GENERATED_SEED=N` runs one chain, `BICRAFT_GENERATED_CASES=N` more of them
//! (`testsupport/gen_values.rs`).

use std::path::{Path, PathBuf};

use bicraft_engine::{Session, Source};
use bicraft_model::{DataType, SemanticModel};
use bicraft_pbip::ModelFormat;
use bicraft_report::Report;
use serde_json::{Value, json};

use crate::gen_values::Rng;
use crate::tempdir::TempDir;
use crate::{gen_model, gen_report, gen_run, gen_values};

/// Queries asked after each step.
const QUERIES: usize = 20;

/// What a session holds, as every file kind of the chain can hold it.
struct State {
    model: SemanticModel,
    report: Option<Report>,
    legacy: bool,
    queries: Vec<String>,
    answers: Vec<Result<Value, String>>,
    /// The model diagram.
    diagram: Option<Value>,
    /// The tabs of the DAX query view and of the TMDL view: a project keeps them.
    tabs: [Value; 2],
    /// What the file says of its Copilot files: their paths, sizes and counts.
    copilot: Value,
}

/// The tabs of both views, each with its text.
fn tabs(s: &mut Session) -> Result<[Value; 2], String> {
    let mut of = |id: &str| -> Result<Value, String> {
        let v = s.execute(id, &json!({}))?;
        Ok(json!([v["tabs"], v["default_tab"]]))
    };
    Ok([of("dax.queries")?, of("tmdl.scripts")?])
}

/// Two tabs for each view, and the instructions, the schema and an answer of a Copilot folder.
const TABS: [&str; 2] = ["dax.set_queries", "tmdl.set_scripts"];

fn copilot_files(rng: &mut Rng) -> Vec<(String, Vec<u8>)> {
    if !rng.one_in(3) {
        return Vec::new();
    }
    let f = |path: &str, text: &str| (path.to_string(), text.as_bytes().to_vec());
    vec![
        f("Copilot/version.json", "{\"version\":\"1.0.0\"}"),
        f(
            "Copilot/Instructions/instructions.md",
            "Réponds avec les ventes \u{1F4C8}\n",
        ),
        f("Copilot/settings.json", "{\"indexingEnabled\":false}"),
        f("Copilot/VerifiedAnswers/definitions/a.json", "{\"q\": 1}"),
    ]
}

fn is_legacy(s: &Session) -> bool {
    match &s.source {
        Some(Source::Package { package, .. }) => {
            bicraft_pbix::inventory(package).report_format == bicraft_pbix::ReportFormat::Legacy
        }
        Some(Source::Project { project, .. }) => project.report_format == bicraft_pbip::ReportFormat::Legacy,
        _ => false,
    }
}

/// Whether the report still holds what only a legacy layout has (a session keeps it when it saves its
/// model alone).
fn from_legacy(r: &Report) -> bool {
    let own = |o: &bicraft_report::Properties| o.keys().any(|k| k.starts_with("legacy:"));
    own(&r.extra)
        || r.pages
            .iter()
            .any(|p| own(&p.extra) || p.visuals.iter().any(|v| own(&v.extra)))
}

fn groups(s: &State) -> usize {
    let pages = s.report.iter().flat_map(|r| &r.pages);
    let visuals = pages.flat_map(|p| &p.visuals);
    visuals.filter(|v| v.extra.contains_key("visualGroup")).count()
}

/// The rows of a query, in an order of their own: a table has none.
fn answer(s: &mut Session, query: &str) -> Result<Value, String> {
    let out = s.execute("dax.evaluate", &json!({"query": query}))?;
    let result = &out["results"][0];
    let mut rows: Vec<String> = result["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect();
    rows.sort();
    Ok(json!({"columns": result["columns"], "rows": rows}))
}

/// What `s` holds, with its answers to the queries of `asked`, else what a file of its model is to
/// answer to queries of `seed`.
fn state(s: &mut Session, seed: u64, asked: Option<&State>) -> Result<State, String> {
    let model = s
        .model
        .clone()
        .ok_or_else(|| format!("no model: {:?}", s.model_error))?;
    if let Some(e) = &s.report_error {
        return Err(format!("no report: {e}"));
    }
    let diagram = s.diagram_layout.as_ref().map(|d| serde_json::from_str(d));
    let diagram = diagram.transpose().map_err(|e| format!("the diagram: {e}"))?;
    let tabs = tabs(s)?;
    let mut copilot = s.execute("file.inspect", &json!({}))?["details"]["copilot"].clone();
    // (a package lists its parts in their order)
    if let Some(files) = copilot["files"].as_array_mut() {
        files.sort_by_key(|f| f["path"].to_string());
    }
    let (report, legacy) = (
        s.report.clone(),
        is_legacy(s) || s.report.as_ref().is_some_and(from_legacy),
    );
    let queries = asked.map_or_else(|| gen_run::queries(&model, seed, QUERIES), |a| a.queries.clone());
    // the answers there should be: the model's alone, computed without any stored row
    let mut alone = Session::new();
    if asked.is_none() {
        alone.model = Some(model.clone());
    }
    let from = if asked.is_none() { &mut alone } else { s };
    let answers: Vec<_> = queries.iter().map(|q| answer(from, q)).collect();
    for a in &answers {
        tried("query", a.is_ok());
    }
    Ok(State {
        model,
        report,
        legacy,
        queries,
        answers,
        diagram,
        tabs,
        copilot,
    })
}

/// Puts the lists of named objects under `v` in the order of their names.
fn by_name(v: &mut Value) {
    match v {
        Value::Array(a) => {
            a.iter_mut().for_each(by_name);
            if a.iter().all(|x| x.get("name").is_some()) {
                a.sort_by_key(|x| x["name"].to_string());
            }
        }
        Value::Object(o) => o.values_mut().for_each(by_name),
        _ => {}
    }
}

/// A model without what a file kind of the chain has no place for.
fn settled(m: &SemanticModel) -> SemanticModel {
    let mut m = gen_model::as_stored(&gen_model::as_tmdl(m));
    // a project names its model object after nothing, a DataModel `Model`
    m.extra.shift_remove("name");
    // a DataModel lists tables and measures in the order they were made: one given other rows, or moved
    // to another table, changes its place
    m.tables.sort_by(|a, b| a.name.cmp(&b.name));
    for r in &mut m.roles {
        r.table_permissions.sort_by(|a, b| a.table.cmp(&b.table));
    }
    for key in ["perspectives", "cultures"] {
        for x in m
            .extra
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            by_name(x);
        }
    }
    for t in &mut m.tables {
        if let Some(list) = t.extra.get_mut("hierarchies").and_then(Value::as_array_mut) {
            list.sort_by_key(|h| h["name"].to_string());
        }
        t.measures.sort_by(|a, b| a.name.cmp(&b.name));
    }
    // no table, or an empty list of them
    let perspectives = m.extra.get_mut("perspectives").and_then(Value::as_array_mut);
    for p in perspectives
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        if p.get("tables") == Some(&json!([])) {
            p.shift_remove("tables");
        }
    }
    m
}

fn same_model(before: &SemanticModel, after: &SemanticModel) -> Result<(), String> {
    if before.compatibility_level != after.compatibility_level {
        return Err(format!(
            "/compatibility_level: {:?} became {:?}",
            before.compatibility_level, after.compatibility_level
        ));
    }
    let after = settled(after);
    gen_model::same(&gen_model::with_tags_of(settled(before), &after), &after)
}

fn pbir(r: &Report) -> Report {
    let (page, visual) = (
        bicraft_versions::PAGE.url(),
        bicraft_versions::VISUAL_CONTAINER.url(),
    );
    gen_report::as_pbir(r, &page, &visual)
}

fn same_report(before: &State, after: &State) -> Result<(), String> {
    let (Some(a), Some(b)) = (&before.report, &after.report) else {
        return match (&before.report, &after.report) {
            (Some(_), None) => Err("the report is gone".into()),
            _ => Ok(()),
        };
    };
    match (before.legacy, after.legacy) {
        (true, true) => gen_report::same(&gen_report::as_legacy(a), &gen_report::as_legacy(b)),
        (false, false) => gen_report::same(&pbir(a), &pbir(b)),
        (true, false) => {
            // what Desktop makes of a legacy report: the legacy properties are dropped, or become
            // files of their own, and the groups undone, which the command says
            let mut a = a.clone();
            bicraft_layout::strip_legacy(&mut a);
            let mut a = pbir(&a);
            let mut b = pbir(b);
            a.resources.clear();
            b.resources.clear();
            gen_report::same(&a, &b)
        }
        (false, true) => Err("a PBIR report became a legacy layout".into()),
    }
}

/// Whether a table of `m` reads a source that cannot be run here.
fn without_source(m: &SemanticModel) -> bool {
    let mut parts = m.tables.iter().flat_map(|t| &t.partitions);
    parts.any(|p| p.expression.as_deref() == Some(gen_run::UNRUNNABLE))
}

/// What is beside the model and the report. `project`: `after` is a project, which alone keeps the tabs;
/// `bim`: a model alone, which keeps none of it.
fn same_beside(before: &State, after: &State, project: bool, bim: bool) -> Result<(), String> {
    if bim {
        return Ok(());
    }
    if before.diagram.is_some() && before.diagram != after.diagram {
        return Err(format!(
            "the diagram: {:?} became {:?}",
            before.diagram, after.diagram
        ));
    }
    if project && before.tabs != after.tabs {
        return Err(format!("the tabs: {:?} became {:?}", before.tabs, after.tabs));
    }
    if before.copilot != after.copilot {
        return Err(format!("Copilot: {} became {}", before.copilot, after.copilot));
    }
    Ok(())
}

/// `after` holds what `before` did. `emptied`: the tables the step said it wrote without rows.
fn same(before: &State, after: &State, no_report: bool, emptied: bool) -> Result<(), String> {
    same_model(&before.model, &after.model)?;
    if !no_report {
        same_report(before, after)?;
    }
    for ((q, a), b) in before.queries.iter().zip(&before.answers).zip(&after.answers) {
        match (a, b) {
            (Ok(a), Ok(b)) if a == b => {}
            (Err(_), Err(_)) => {}
            // a table written without rows, which the command said, answers with none
            (Err(_), Ok(_)) if without_source(&before.model) => {}
            _ if emptied => {}
            _ => return Err(format!("another answer: {q}\n  before {a:?}\n  after  {b:?}")),
        }
    }
    Ok(())
}

fn open(path: &Path) -> Result<Session, String> {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path}))?;
    if let Some(e) = &s.model_error {
        return Err(format!("the file opens without its model: {e}"));
    }
    Ok(s)
}

/// Every metadata row of a PBIX names rows that exist.
fn no_dangling_row(path: &Path) -> Result<(), String> {
    let package = bicraft_opc::Package::open(path).map_err(|e| e.to_string())?;
    let Some(part) = package.get(bicraft_pbix::DATA_MODEL) else {
        return Ok(());
    };
    let backup = bicraft_xpress9::decompress_datamodel(&part.data, 1 << 30).map_err(|e| e.to_string())?;
    let abf = bicraft_abf::Abf::parse(&backup).map_err(|e| e.to_string())?;
    let rows = abf.metadata_sqlitedb().ok_or("no metadata")?;
    let rows = bicraft_metadata::tables_from_sqlitedb_all(rows).map_err(|e| e.to_string())?;
    match bicraft_metadata::dangling_references(&rows).as_slice() {
        [] => Ok(()),
        list => Err(format!("dangling rows: {}", list.join(", "))),
    }
}

/// The file a chain starts from.
pub(crate) fn first(rng: &mut Rng, seed: u64, dir: &Path) -> Result<PathBuf, String> {
    let model = gen_run::model(seed);
    let dir = dir.join("start");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let copilot = copilot_files(rng);
    let extras = bicraft_pbixwriter::Extras {
        diagram_layout: None,
        copilot: &copilot,
    };
    let kind = rng.below(5);
    // no file opens in Desktop without a page
    let with_page = |shape| {
        (0..)
            .map(|n| gen_report::report(seed + n * 1_000_003, shape))
            .find(|r| !r.pages.is_empty())
    };
    let legacy = with_page(gen_report::LEGACY).ok_or("no report")?;
    let report = with_page(gen_report::PBIR).ok_or("no report")?;
    if kind < 2 {
        let format = [ModelFormat::Tmdl, ModelFormat::Tmsl][kind];
        let project =
            bicraft_pbip::create_project(&dir, "Start", &model, format).map_err(|e| e.to_string())?;
        bicraft_pbip::save_report(&project, &report).map_err(|e| e.to_string())?;
        if !copilot.is_empty() {
            bicraft_pbip::write_copilot_files(&project, &copilot).map_err(|e| e.to_string())?;
        }
        return Ok(dir.join("Start.pbip"));
    }
    if kind == 2 {
        let path = dir.join("Start.bim");
        let text = bicraft_tmsl::write(&model);
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        return Ok(path);
    }
    let docs;
    let layout;
    let parts = if kind == 3 {
        docs = bicraft_pbir::write_documents(&report);
        bicraft_pbixwriter::ReportParts::Pbir(&docs)
    } else {
        let empty = r#"{"config":"{}","layoutOptimization":0,"sections":[]}"#;
        let mut edited = bicraft_layout::read_layout(empty).map_err(|e| e.to_string())?;
        edited.extra.extend(legacy.extra);
        edited.pages = legacy.pages;
        edited.active_page = legacy.active_page;
        edited.filter_config = legacy.filter_config;
        edited.bookmarks = legacy.bookmarks;
        layout = bicraft_layout::write_layout(empty, &edited).map_err(|e| e.to_string())?;
        bicraft_pbixwriter::ReportParts::Legacy {
            layout: &layout,
            resources: &[],
        }
    };
    let package = bicraft_pbixwriter::write_pbit_with(&model, parts, &extras).map_err(|e| e.to_string())?;
    let path = dir.join("Start.pbit");
    std::fs::write(&path, package.to_bytes().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(path)
}

/// [`Session::execute`], and the exchange of two names, which takes three renames in one step.
fn act(s: &mut Session, id: &str, p: &Value) -> Result<Value, String> {
    let between = "between the two";
    let mut steps = [
        (&p["a"], &json!(between)),
        (&p["b"], &p["a"]),
        (&json!(between), &p["b"]),
    ]
    .map(|(name, new)| json!({"name": name, "new_name": new}));
    let command = match id {
        "swap" => {
            steps.iter_mut().for_each(|x| x["table"] = p["table"].clone());
            "column.rename"
        }
        "table.swap" => "table.rename",
        _ => return s.execute(id, p),
    };
    let steps = steps.map(|x| (command.to_string(), x));
    s.batch_atomic(&steps).map(Value::from).map_err(|(_, e, _)| e)
}

fn without_member_ids(m: &mut SemanticModel) {
    let members = m
        .roles
        .iter_mut()
        .filter_map(|r| r.extra.get_mut("members")?.as_array_mut());
    for x in members.flatten().filter_map(Value::as_object_mut) {
        x.shift_remove("memberId");
    }
}

/// One edit of the model or of the report, with names and texts hard to write.
fn edit(rng: &mut Rng, s: &Session, step: usize) -> Option<(&'static str, Value)> {
    let model = s.model.as_ref()?;
    let tables: Vec<_> = model
        .tables
        .iter()
        .filter(|t| !t.extra.contains_key("calculationGroup") && !t.columns.is_empty())
        .collect();
    if tables.is_empty() {
        return None;
    }
    let t = *rng.pick(&tables);
    let column = &rng.pick(&t.columns).name;
    let fresh = format!("{} n{step}", gen_values::name(rng));
    let text = gen_values::text(rng);
    let count = format!("COUNTROWS({})", gen_run::dax_table(&t.name));
    let measures: Vec<_> = tables
        .iter()
        .flat_map(|t| t.measures.iter().map(move |m| (&t.name, &m.name)))
        .collect();
    let page = s
        .report
        .as_ref()
        .filter(|r| !r.pages.is_empty())
        .map(|r| rng.pick(&r.pages));
    Some(match rng.below(24) {
        0 => (
            "measure.add",
            json!({"table": t.name, "name": fresh, "expression": count}),
        ),
        1 => {
            let (table, name) = measures.first()?;
            (
                "measure.set",
                json!({"table": table, "name": name, "expression": format!("{count}\n + 1"), "description": text}),
            )
        }
        2 => {
            let (table, name) = measures.last()?;
            (
                "measure.rename",
                json!({"table": table, "name": name, "new_name": fresh}),
            )
        }
        3 => ("table.rename", json!({"name": t.name, "new_name": fresh})),
        4 => (
            "column.rename",
            json!({"table": t.name, "name": column, "new_name": fresh}),
        ),
        5 => (
            "column.set",
            json!({"table": t.name, "name": column, "description": text, "hidden": rng.one_in(2)}),
        ),
        6 => ("model.set_annotation", json!({"name": fresh, "value": text})),
        7 => ("role.add", json!({"name": fresh})),
        8 => {
            // over a calculated column of any table, when there is one
            let number =
                |c: &&bicraft_model::Column| c.expression.is_some() && c.data_type == DataType::Double;
            let read = tables
                .iter()
                .find_map(|t| Some((&t.name, &t.columns.iter().find(number)?.name)));
            let dax = read.map_or("1 + 1".to_string(), |(t, c)| {
                format!("SUM({}{}) + 1", gen_run::dax_table(t), gen_run::dax_member(c))
            });
            let new = json!({"table": t.name, "name": fresh, "expression": dax, "data_type": "double"});
            ("column.add", new)
        }
        9 => (
            "table.add",
            json!({"name": fresh, "partition": {"source_type": "calculated", "expression": "ROW(\"a\", 1, \"b\", \"x\")"}}),
        ),
        10 => ("table.remove", json!({"name": t.name})),
        // a table without a data column has no rows to keep
        11 if t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number())
            .count()
            < 2 =>
        {
            return None;
        }
        11 => ("column.remove", json!({"table": t.name, "name": column})),
        12 => {
            let r = model.relationships.first()?;
            ("relationship.remove", json!({"name": r.name}))
        }
        16 => {
            let numbers = [DataType::Int64, DataType::Double];
            let mut calculated = t.columns.iter().filter(|c| c.expression.is_some());
            let calculated = calculated.find(|c| numbers.contains(&c.data_type))?;
            let other =
                json!({"table": t.name, "name": calculated.name, "expression": format!("{count} + {step}")});
            ("column.set", other)
        }
        17 => (
            "swap",
            json!({"table": t.name, "a": t.columns.first()?.name, "b": t.columns.get(1)?.name}),
        ),
        18 => {
            let (table, name) = measures.first()?;
            (
                "measure.move",
                json!({"name": name, "to_table": tables.last().filter(|t| t.name != **table)?.name}),
            )
        }
        19 => (
            "table.swap",
            json!({"a": tables.first()?.name, "b": tables.get(1)?.name}),
        ),
        21 => ("diagram.add", json!({"name": fresh, "tables": [t.name]})),
        22 => (
            "diagram.move",
            json!({"table": t.name, "x": 40 * step + 10, "y": 25}),
        ),
        23 => (
            "table.set_storage_mode",
            json!({"table": t.name, "mode": "directQuery"}),
        ),
        20 => (
            "hierarchy.add",
            json!({"table": t.name, "name": fresh, "levels": [column]}),
        ),
        13 => ("page.add", json!({"display_name": fresh})),
        14 => (
            "page.rename",
            json!({"page": page?.name, "display_name": format!("{text}.")}),
        ),
        _ => {
            let page = page?;
            let v = page.visuals.first()?;
            (
                "visual.set_position",
                json!({"page": page.name, "visual": v.name, "x": 12.5, "width": 300}),
            )
        }
    })
}

/// A target `file.save_as` takes, and whether it holds a report.
fn target(rng: &mut Rng, dir: &Path, step: usize) -> (Value, bool) {
    let dir = dir.join(format!("s{step}"));
    let (file, format) = *rng.pick(&[
        ("C.pbip", Some("pbip-tmdl")),
        ("C.pbip", Some("pbip-tmsl")),
        ("C.pbix", None),
        ("C.pbix", None),
        ("C.pbit", None),
        ("C.bim", None),
    ]);
    let mut p = json!({"path": dir.join(file)});
    if let Some(f) = format {
        p["format"] = json!(f);
        if rng.one_in(3) {
            p["cache"] = json!(false);
        }
    }
    if file != "C.bim" && rng.one_in(6) {
        p["report_format"] = json!("pbir");
    }
    (p, file != "C.bim")
}

fn chain(seed: u64) -> Result<(), String> {
    let mut rng = Rng::new(seed ^ 0xC4A1_0000_0000);
    let rng = &mut rng;
    let dir = TempDir::new(&format!("chain-{seed}"));
    let mut path = first(rng, seed, &dir)?;
    let mut trail = vec![
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    ];
    let mut s = open(&path).map_err(|e| format!("start: {e}"))?;
    let mut made = gen_run::model(seed);
    without_member_ids(&mut made);
    let mut read = s.model.clone().ok_or("no model")?;
    without_member_ids(&mut read);
    same_model(&made, &read).map_err(|e| format!("{e} (start: {trail:?})"))?;
    for step in 0..1 + rng.below(6) {
        let fail = |trail: &[String], e: String| format!("{e}\n  chain {}", trail.join(" > "));
        if rng.one_in(2) {
            let before = state(&mut s, seed, None)?;
            if let Some((id, p)) = edit(rng, &s, step) {
                let done = act(&mut s, id, &p);
                tried(id, done.is_ok());
                trail.push(format!("{id}{}", if done.is_ok() { "" } else { " (refused)" }));
                // an edit that changes nothing is no step to undo
                let changed = s.model.as_ref() != Some(&before.model) || s.report != before.report;
                if done.is_err() || rng.one_in(3) {
                    if done.is_ok() && changed {
                        s.execute("edit.undo", &json!({}))?;
                        trail.push("undo".into());
                    }
                    let now = state(&mut s, seed, None)?;
                    same(&before, &now, false, false).map_err(|e| fail(&trail, e))?;
                }
            }
        }
        // (no steps to undo: text beside the file)
        if rng.one_in(3) {
            let id = TABS[step % 2];
            let (a, b) = (gen_values::text(rng), gen_values::text(rng));
            let p = json!({"tabs": [{"name": format!("Essai {step}"), "text": a}, {"name": "b", "text": b}],
                "default_tab": "b"});
            s.execute(id, &p)
                .map_err(|e| fail(&trail, format!("{id}: {e}")))?;
            trail.push(id.into());
        }
        let before = state(&mut s, seed, None)?;
        // the open file shows its edits before they are saved
        let shown = state(&mut s, seed, Some(&before))?;
        same(&before, &shown, false, false)
            .map_err(|e| fail(&trail, format!("{e}\n  shown before the save")))?;
        let again = rng.one_in(4);
        let (mut p, reported) = if again {
            (json!({}), true)
        } else {
            target(rng, &dir, step)
        };
        let id = if again { "file.save" } else { "file.save_as" };
        let mut done = s.execute(id, &p);
        let mut emptied = false;
        if let Err(e) = &done
            && e.contains("empty_tables")
        {
            emptied = true;
            p["empty_tables"] = json!(true);
            done = s.execute(id, &p);
        }
        let name = p["path"]
            .as_str()
            .map_or("save", |p| p.rsplit('/').next().unwrap_or(p));
        tried(
            &format!("{name} {}", p["format"].as_str().unwrap_or_default()),
            done.is_ok(),
        );
        trail.push(format!("{name} {}", p["format"].as_str().unwrap_or_default()));
        let done = match done {
            // a new one would need its secrets encrypted: said, and nothing written
            Err(e) if e.contains("data source added") => {
                let left = p["path"].as_str().is_some_and(|p| Path::new(p).exists());
                if left {
                    return Err(fail(&trail, format!("a refused save left a file: {e}")));
                }
                continue;
            }
            done => done.map_err(|e| fail(&trail, format!("refused {id}: {e}")))?,
        };
        let mut before = before;
        if done["warnings"].to_string().contains("memberId") {
            without_member_ids(&mut before.model);
        }
        // (said too: without it, Power BI Desktop drops the tables of Power Query at the first refresh)
        let version = "defaultPowerBIDataSourceVersion";
        if done["warnings"].to_string().contains(version) {
            before.model.extra.insert(version.into(), json!("powerBI_V3"));
        }
        if !again {
            path = PathBuf::from(p["path"].as_str().unwrap_or_default());
        }
        if path.extension().is_some_and(|e| e == "pbix") {
            no_dangling_row(&path).map_err(|e| fail(&trail, e))?;
        }
        let own = state(&mut s, seed, Some(&before))?;
        let kept_report = reported && !matches!(s.source, Some(Source::Bim { .. }));
        if kept_report
            && groups(&own) < groups(&before)
            && !done["warnings"].to_string().contains("visual group")
        {
            return Err(fail(&trail, "groups undone without a word".into()));
        }
        same(&before, &own, !kept_report, emptied)
            .map_err(|e| fail(&trail, format!("{e}\n  in the session")))?;
        let bim = matches!(s.source, Some(Source::Bim { .. }));
        same_beside(&before, &own, true, bim).map_err(|e| fail(&trail, format!("{e}\n  in the session")))?;
        let mut other = open(&path).map_err(|e| fail(&trail, e))?;
        let now = state(&mut other, seed, Some(&before))?;
        let project = matches!(other.source, Some(Source::Project { .. }));
        same_beside(&before, &now, project, bim).map_err(|e| fail(&trail, e))?;
        same(&before, &now, !kept_report, emptied).map_err(|e| fail(&trail, e))?;
        if rng.one_in(2) {
            s = other;
            trail.push("reopened".into());
        }
    }
    Ok(())
}

/// What the chains ran, to see that they try what they say ([`run`]).
pub(crate) static TRIED: std::sync::Mutex<std::collections::BTreeMap<String, usize>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn tried(what: &str, ok: bool) {
    let key = format!("{what}{}", if ok { "" } else { " refused" });
    if let Ok(mut t) = TRIED.lock() {
        *t.entry(key).or_insert(0) += 1;
    }
}

/// Runs `cases` chains.
pub(crate) fn run(cases: u64) {
    gen_values::run(
        cases,
        |seed| seed,
        |seed| chain(*seed),
        |seed| json!(seed),
        Value::as_u64,
    );
}

#[test]
fn generated_files_survive_chains_of_conversions() {
    run(200);
    // most queries have an answer to compare
    let tried = TRIED.lock().unwrap();
    let count = |what: &str| tried.get(what).copied().unwrap_or(0);
    assert!(count("query") > 3 * count("query refused"), "{tried:#?}");
}

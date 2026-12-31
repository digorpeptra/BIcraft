//! False alarms cost more than misses: the DAX of the repository's own templates, examples, recipes
//! and test models, and every DAX query a fixture records an answer of Microsoft's engine for, get
//! no error, nor a warning that they fail when evaluated.

use std::path::{Path, PathBuf};

use bicraft_dax::{Context, ExprKind, validate_as, validate_query};
use bicraft_engine::Session;
use bicraft_model::{Column, DataType, Partition, SemanticModel, Table};
use serde_json::{Value, json};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn parse(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every DAX object of the open model with a diagnostic, as `source: kind table[name]: codes`.
fn flagged(s: &mut Session, source: &str, checked: &mut u64, out: &mut Vec<String>) {
    let v = s.execute("model.validate", &json!({})).unwrap();
    *checked += v["checked_count"].as_u64().unwrap();
    for o in v["objects_with_diagnostics"].as_array().unwrap() {
        let codes: Vec<&str> = o["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["code"].as_str())
            .collect();
        out.push(format!(
            "{source}: {} {}[{}]: {codes:?}",
            o["kind"].as_str().unwrap(),
            o["table"].as_str().unwrap(),
            o["name"].as_str().unwrap()
        ));
    }
}

/// Runs a batch of commands (`[{command, params}]`): an example, a recipe.
fn run_steps(path: &Path) -> Session {
    let mut s = Session::new();
    // (an example names its images from the root of the repository, where it is run)
    let images = format!("\"{}/examples/patterns/", crates().parent().unwrap().display()).replace('\\', "/");
    let steps = read(path).replace("\"examples/patterns/", &images);
    let steps: Value = serde_json::from_str(&steps).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    for step in steps.as_array().unwrap() {
        let id = step["command"].as_str().unwrap();
        // the DAX only: nothing is written
        if id.starts_with("file.") || id.starts_with("project.") {
            continue;
        }
        let mut params = step.get("params").cloned().unwrap_or_else(|| json!({}));
        // an example names its images from the repository's folder
        let from_root = |image: &mut Value| {
            *image = json!(crates().parent().unwrap().join(image.as_str().unwrap()));
        };
        if let Some(list) = params.get_mut("images").and_then(Value::as_array_mut) {
            list.iter_mut().for_each(from_root);
        }
        params
            .get_mut("background_image_path")
            .into_iter()
            .for_each(from_root);
        match s.execute(id, &params) {
            // `calculated.json` was written before a calculated table brought its own columns
            Err(e) if id == "column.add" && e.contains("already has a column named") => {}
            r => {
                r.unwrap_or_else(|e| panic!("{} {id}: {e}", path.display()));
            }
        }
    }
    s
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .collect();
    v.sort();
    v
}

#[test]
fn no_template_example_or_recipe_is_flagged() {
    let (mut checked, mut out) = (0, Vec::new());
    let root = crates().parent().map(Path::to_path_buf).unwrap();
    let mut s = Session::new();
    let list = s.execute("template.list", &json!({"thumbnails": false})).unwrap();
    for t in list["templates"].as_array().unwrap() {
        let id = t["id"].as_str().unwrap();
        for lang in ["en", "fr"] {
            s.execute("template.new", &json!({"id": id, "lang": lang}))
                .unwrap();
            flagged(&mut s, &format!("template {id} {lang}"), &mut checked, &mut out);
        }
    }
    for dir in ["examples", "corpus/recipes"] {
        for f in files(&root.join(dir), "json") {
            // the source the template of that name, checked above, is written from: no batch
            if f.ends_with("inspiration.json") {
                continue;
            }
            flagged(
                &mut run_steps(&f),
                &f.display().to_string(),
                &mut checked,
                &mut out,
            );
        }
    }
    println!("{checked} DAX objects of templates, examples and recipes");
    assert!(checked > 200, "{checked}");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The models of the fixtures, by path under `crates/`.
fn fixture_models() -> Vec<(String, SemanticModel)> {
    let mut out = Vec::new();
    for dir in [
        "engine/tests/dax_coverage",
        "engine/tests/dax_leftovers",
        "engine/tests/dax_queries",
        "engine/tests/dax_related_active",
        "engine/tests/dax_rls",
        "engine/tests/table_functions",
        "engine/tests/visual_calculations",
        "engine/tests/window_functions",
        "dax/tests/oracle",
        "metadata/tests/engine",
        "tmsl/tests/fixtures",
    ] {
        for f in files(&crates().join(dir), "bim") {
            let Ok(m) = bicraft_tmsl::read(&read(&f)) else {
                continue;
            };
            let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
            out.push((format!("{dir}/{stem}"), m));
        }
    }
    out
}

#[test]
fn no_model_fixture_is_flagged() {
    let (mut checked, mut out) = (0, Vec::new());
    for (name, mut m) in fixture_models() {
        // a model of every property the format has: its KPI's DAX are placeholders
        if name.contains("/tom-props") {
            for x in m.tables.iter_mut().flat_map(|t| &mut t.measures) {
                x.extra.shift_remove("kpi");
            }
        }
        let mut s = Session::new();
        s.model = Some(m);
        flagged(&mut s, &name, &mut checked, &mut out);
    }
    println!("{checked} DAX objects of the fixtures' models");
    assert!(checked > 100, "{checked}");
    assert!(out.is_empty(), "{}", out.join("\n"));
}

/// The queries of a recorded `expected.json` the engine answered, each with its model's name.
fn answered(dir: &str) -> Vec<(String, String, Option<String>)> {
    let doc = parse(&crates().join("engine/tests").join(dir).join("expected.json"));
    doc["queries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|q| q["error"].as_bool() != Some(true) && q["results"].is_array())
        .map(|q| {
            (
                format!("{dir}/{}", q["id"].as_str().unwrap()),
                q["query"].as_str().unwrap().to_string(),
                q["model"].as_str().map(str::to_string),
            )
        })
        .collect()
}

/// The models' files behind the short names the recordings use.
const MODEL_NAMES: &[(&str, &str)] = &[
    ("cal", "dax_leftovers/calendar"),
    ("week", "dax_leftovers/weekly"),
    ("win", "window_functions/model"),
    ("rlsi2", "dax_rls/rls_i2"),
    ("rlssr", "dax_rls/rls_sr"),
];

/// The imported table the calculated tables of `calc_tables` were recorded with.
fn events() -> Table {
    let col = |name: &str, data_type| Column {
        name: name.into(),
        data_type,
        ..Default::default()
    };
    Table {
        name: "Events".into(),
        columns: vec![col("When", DataType::DateTime), col("N", DataType::Int64)],
        partitions: vec![Partition {
            name: "Events".into(),
            source_type: "m".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn no_query_the_engine_answered_is_flagged() {
    let models = fixture_models();
    let mut out = Vec::new();
    let mut checked = 0usize;
    for dir in [
        "dax_coverage",
        "dax_leftovers",
        "dax_queries",
        "dax_related_active",
        "dax_rls",
        "visual_calculations",
    ] {
        for (id, query, model) in answered(dir) {
            let model = model.unwrap_or_else(|| "model".into());
            let key = MODEL_NAMES.iter().find(|(short, _)| *short == model).map_or_else(
                || format!("engine/tests/{dir}/{model}"),
                |(_, file)| format!("engine/tests/{file}"),
            );
            let (_, m) = models
                .iter()
                .find(|(n, _)| *n == key)
                .unwrap_or_else(|| panic!("{id}: no model {key}"));
            let ctx = Context {
                model: Some(m),
                table: None,
            };
            checked += 1;
            for d in validate_query(&query, &ctx).diagnostics {
                out.push(format!(
                    "{id}: {:?} {}: {}\n    {query}",
                    d.severity, d.code, d.message
                ));
            }
        }
    }
    let mut m = models
        .iter()
        .find(|(n, _)| n == "engine/tests/table_functions/model")
        .unwrap()
        .1
        .clone();
    m.tables.push(events());
    for (dir, list) in [("calc_tables", "/probes"), ("table_functions", "")] {
        let doc = parse(&crates().join("engine/tests").join(dir).join("expected.json"));
        for p in doc.pointer(list).and_then(Value::as_array).unwrap() {
            if !p["error"].is_null() {
                continue;
            }
            let text = p["expression"].as_str().unwrap();
            let ctx = Context {
                model: Some(&m),
                table: None,
            };
            // the engine ran them as `EVALUATE <expression>`, where column names may repeat
            let v = validate_as(text, &ctx, ExprKind::Expression);
            checked += 1;
            for d in v.diagnostics {
                out.push(format!(
                    "{dir}/{}: {:?} {}: {}\n    {text}",
                    p["id"], d.severity, d.code, d.message
                ));
            }
        }
    }
    println!("{checked} expressions and queries the engine answered");
    assert!(checked > 1500, "{checked}");
    assert!(out.is_empty(), "{} flagged:\n{}", out.len(), out.join("\n"));
}

/// Long chains are evaluated as well as accepted, in the order they are written.
#[test]
fn long_chains_are_evaluated() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Long"})).unwrap();
    let text = (0..600)
        .map(|i| format!("\"{};\"", i))
        .collect::<Vec<_>>()
        .join(" & ");
    let sum = (0..140).map(|i| i.to_string()).collect::<Vec<_>>().join(" + ");
    let query = format!(
        "EVALUATE ROW(\"t\", {text}, \"n\", {sum}, \"b\", {})",
        vec!["TRUE()"; 400].join(" && ")
    );
    let v = s.execute("dax.evaluate", &json!({"query": query})).unwrap();
    let shown = v.to_string();
    let expected: String = (0..600).map(|i| format!("{i};")).collect();
    assert!(shown.contains(&expected), "{shown}");
    assert!(shown.contains("9730"), "{shown}");
}

//! Every report of the repository, drawn by the evaluator and by the plan by blocks
//! (docs/dev/engine.md, "Counts, pages and entries"): the built-in templates, the recipes of the corpus, the reports
//! of the guide
//! and of the examples, the projects of the fixtures, the pages worked out by SQL, the twelve
//! businesses, and pages drawn from a seed over the models of them all; as opened, saved and opened
//! again, refreshed, and after each kind of gesture of a reader and of an author
//! (`testsupport/both_engines.rs`, whose variables say how much).
//!
//! `BICRAFT_BOTH_FILES` names a folder whose `.pbix` and `.pbip` files are drawn too, and its `.json` files,
//! each the `{model, report}` of a session.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir;
use bicraft_engine::{Session, SnapshotLimits};

#[path = "../../../../testsupport/both_engines.rs"]
mod both_engines;
#[path = "pages_drawn.rs"]
mod drawn;

use both_engines::{Case, all, compare, run};

fn root() -> PathBuf {
    Path::new(crate::ENGINE).join("../..")
}

fn read(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Runs the steps of a batch file, but those that save, in a folder that has the files beside it.
fn batch(path: &Path) -> Result<Session, String> {
    let beside = path.parent().unwrap_or(path);
    let steps = read(path)?;
    let steps = steps
        .as_array()
        .or_else(|| steps["steps"].as_array())
        .ok_or("no steps")?;
    let folder = beside.to_string_lossy().into_owned();
    let mut s = Session::new();
    let mut made: Vec<(Option<&str>, Value)> = Vec::new();
    for step in steps {
        let id = step["command"].as_str().ok_or("a step without its command")?;
        if id.starts_with("file.save") || id == "project.new" {
            continue;
        }
        let mut p = given(&step["params"], &made);
        if p.is_null() {
            p = json!({});
        }
        if let Some(name) = p["path"].as_str().map(str::to_string) {
            p["path"] = json!(Path::new(&folder).join(name));
        }
        // (a calendar table brings its columns since the recipes were written)
        let r = match run(&mut s, id, &p) {
            Err(e) if id == "column.add" && e.contains("already has a column") => Value::Null,
            r => r?,
        };
        made.push((step["name"].as_str(), r));
    }
    Ok(s)
}

/// `v` with its references to earlier steps replaced by what these answered.
fn given(v: &Value, made: &[(Option<&str>, Value)]) -> Value {
    match v {
        Value::Object(o) => match o.get("$ref").and_then(Value::as_str) {
            Some(r) => {
                let (step, path) = r.split_once('.').unwrap_or((r, ""));
                let of = match step.parse::<usize>() {
                    Ok(i) => made.get(i),
                    Err(_) => made.iter().find(|(n, _)| *n == Some(step)),
                };
                let at = format!("/{}", path.replace('.', "/"));
                of.and_then(|(_, v)| v.pointer(&at)).cloned().unwrap_or_default()
            }
            None => o.iter().map(|(k, v)| (k.clone(), given(v, made))).collect(),
        },
        Value::Array(l) => l.iter().map(|v| given(v, made)).collect(),
        _ => v.clone(),
    }
}

fn templates(out: &mut Vec<Case>) {
    for (i, id) in bicraft_templates::ids().into_iter().enumerate() {
        let t = bicraft_templates::get(&id, bicraft_templates::Lang::En).unwrap();
        let mut layouts = vec![None];
        layouts.extend(t.variants.iter().map(|v| Some(v.clone())));
        for lang in ["en", "fr"] {
            for variant in layouts.clone() {
                // the gate reads each template once
                if !all() && (lang == "fr" || variant.is_some()) {
                    continue;
                }
                let p = json!({"id": id, "lang": lang, "variant": variant, "as_of": "2026-06-15"});
                let name = format!("template {id} {lang} {}", variant.as_deref().unwrap_or("main"));
                let open = move |_: &Path| {
                    let mut s = Session::new();
                    run(&mut s, "view.set_as_of", &json!({"as_of": "2026-06-15"}))?;
                    run(&mut s, "template.new", &p)?;
                    Ok(s)
                };
                let case = Case::new(name, open);
                // (saved and opened again, a report is drawn five times: the gate does it to a few)
                out.push(match i % 4 {
                    _ if all() => case.saved(),
                    // (two of them)
                    0 if i % 8 == 0 => case.saved(),
                    0 | 2 => case,
                    _ => case.still(),
                });
            }
        }
    }
}

fn batches(out: &mut Vec<Case>) {
    for folder in ["corpus/recipes", "docs/guide/data", "examples"] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(root().join(folder))
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        for f in files {
            let name = format!("batch {folder}/{}", f.file_name().unwrap().to_string_lossy());
            let case = Case::new(name, move |_: &Path| batch(&f));
            // (the guide's reports read files beside them)
            out.push(match folder {
                "corpus/recipes" => case.saved(),
                "examples" if all() => case.saved(),
                // (some hundred visuals each)
                "examples" => case.still(),
                _ => case,
            });
        }
    }
}

/// The projects and files under `folder`.
fn files(folder: &Path, out: &mut Vec<PathBuf>) {
    let mut inside: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|l| l.flatten().map(|f| f.path()).collect())
        .unwrap_or_default();
    inside.sort();
    for p in inside {
        if p.is_dir() {
            files(&p, out);
        } else if p
            .extension()
            .is_some_and(|e| e == "pbip" || e == "pbix" || e == "pbit")
        {
            out.push(p);
        }
    }
}

fn projects(out: &mut Vec<Case>) {
    let mut found = Vec::new();
    for folder in [
        "testsupport",
        "crates/engine/tests",
        "crates/pbix/tests",
        "crates/pbip/tests",
    ] {
        files(&root().join(folder), &mut found);
    }
    if let Some(more) = std::env::var_os("BICRAFT_BOTH_FILES") {
        files(Path::new(&more), &mut found);
        let held = std::fs::read_dir(more)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path());
        let mut held: Vec<PathBuf> = held
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        held.sort();
        found.extend(held);
    }
    for f in found {
        let shown = f.strip_prefix(root()).unwrap_or(&f).display().to_string();
        out.push(Case::new(format!("file {shown}"), move |_: &Path| {
            let mut s = Session::new();
            run(&mut s, "view.set_as_of", &json!({"as_of": "2026-06-15"}))?;
            if f.extension().is_some_and(|e| e == "json") {
                let held = read(&f)?;
                s.model = serde_json::from_value(held["model"].clone()).map_err(|e| e.to_string())?;
                s.report = serde_json::from_value(held["report"].clone()).map_err(|e| e.to_string())?;
                return Ok(s);
            }
            run(&mut s, "file.open", &json!({"path": f}))?;
            Ok(s)
        }));
    }
}

/// The placeholders of `v` (`$p`, `$v`…) replaced by the names the session gave.
fn named(v: &Value, names: &[(String, String)]) -> Value {
    match v {
        Value::String(s) => match names.iter().rev().find(|(k, _)| *k == *s) {
            Some((_, n)) => json!(n),
            None => v.clone(),
        },
        Value::Array(a) => a.iter().map(|x| named(x, names)).collect(),
        Value::Object(o) => o.iter().map(|(k, x)| (k.clone(), named(x, names))).collect(),
        _ => v.clone(),
    }
}

/// The pages that SQL works out (`tests/page_sql/cases.json`), several to a report.
fn pages_of_sql(out: &mut Vec<Case>) {
    let all_cases =
        std::sync::Arc::new(read(&root().join("crates/engine/tests/page_sql/cases.json")).unwrap());
    let list = all_cases["cases"].as_array().unwrap();
    for model in all_cases["models"].as_object().unwrap().keys() {
        let of: Vec<usize> = (0..list.len())
            .filter(|i| list[*i]["model"] == model.as_str())
            .collect();
        for (n, some) in of.chunks(22).enumerate() {
            let (cases, some, kind) = (all_cases.clone(), some.to_vec(), model.clone());
            let open = move |_: &Path| {
                let mut s = Session::new();
                for step in cases["models"][&kind].as_array().ok_or("no model")? {
                    run(&mut s, step[0].as_str().unwrap_or_default(), &step[1])?;
                }
                if s.report.is_none() {
                    run(&mut s, "report.new", &json!({}))?;
                }
                for i in &some {
                    let size = json!({"display_name": format!("Case {i}"), "width": 2500, "height": 1600});
                    let page = run(&mut s, "page.add", &size)?;
                    let page = page["page"]
                        .as_str()
                        .or(page["name"].as_str())
                        .unwrap_or_default();
                    let mut names = vec![("$p".to_string(), page.to_string())];
                    for step in cases["cases"][*i]["do"].as_array().ok_or("no steps")? {
                        let (mut id, mut p) = (step[0].as_str().unwrap_or_default(), named(&step[1], &names));
                        // (a filter of the report would be one of the other cases)
                        if id == "report.filter" {
                            (id, p["page"]) = ("page.filter", json!(page));
                        }
                        let r = run(&mut s, id, &p)?;
                        if let (Some(k), Some(v)) = (step[2].as_str(), r["visual"].as_str()) {
                            names.push((format!("${k}"), v.to_string()));
                        }
                    }
                }
                Ok(s)
            };
            out.push(Case::new(format!("sql {model} {n}"), open));
        }
    }
}

/// The questions of the twelve businesses, each a visual of a page.
fn businesses(out: &mut Vec<Case>) {
    let folder = root().join("crates/engine/tests/businesses");
    let mut names: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    names.retain(|p| p.is_dir());
    names.sort();
    if !all() {
        names.truncate(4);
    }
    for of in names {
        let name = of.file_name().unwrap().to_string_lossy().into_owned();
        let title = format!("business {name}");
        out.push(Case::new(title, move |dir: &Path| business(&of, &name, dir)));
    }
}

fn business(folder: &Path, name: &str, dir: &Path) -> Result<Session, String> {
    let bim = std::fs::read_to_string(folder.join(format!("{name}.bim"))).map_err(|e| e.to_string())?;
    let place = format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR);
    let place = json!(place.replace('"', "\"\"")).to_string();
    let path = dir.join(format!("{name}.bim"));
    std::fs::write(&path, bim.replace("@FOLDER@", place.trim_matches('"'))).map_err(|e| e.to_string())?;
    let mut s = Session::new();
    run(&mut s, "file.open", &json!({"path": path, "data_root": folder}))?;
    let pbix = dir.join(format!("{name}.pbix"));
    run(&mut s, "file.save_as", &json!({"path": pbix}))?;
    let mut s = Session::new();
    run(&mut s, "file.open", &json!({"path": pbix}))?;
    let asked = read(&folder.join(format!("{name}.json")))?;
    let page = run(
        &mut s,
        "page.add",
        &json!({"display_name": "Questions", "width": 4000, "height": 4000}),
    )?;
    let page = page["page"]
        .as_str()
        .or(page["name"].as_str())
        .unwrap_or_default()
        .to_string();
    for (i, q) in asked["questions"]
        .as_array()
        .ok_or("no questions")?
        .iter()
        .enumerate()
    {
        let show = q["show"].as_str().unwrap_or("tableEx");
        let (roles, value): (&[&str], &str) = match show {
            "tableEx" => (&["Values", "Values", "Values"], "Values"),
            "pivotTable" => (&["Rows", "Columns"], "Values"),
            _ => (&["Category", "Series"], "Y"),
        };
        let by = q["by"].as_array().into_iter().flatten().zip(roles);
        let mut fields: Vec<Value> = by
            .map(|(f, role)| json!({"role": role, "field": f.as_str().unwrap_or_default().replace('\'', "")}))
            .collect();
        fields.push(json!({"role": value, "field": format!("[{}]", q["id"].as_str().unwrap_or_default())}));
        let (x, y) = (i % 4 * 1000, i / 4 * 700);
        let visual = json!({"page": page, "visual_type": show, "x": x, "y": y, "width": 950, "height": 650, "fields": fields});
        run(&mut s, "visual.add", &visual)?;
    }
    Ok(s)
}

/// Pages drawn from a seed over the templates' models and those of the pages worked out by SQL.
/// `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` draw more or others.
fn drawn_pages(out: &mut Vec<Case>) {
    let of = |name: &str, or: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let (cases, start) = (of("BICRAFT_FUZZ_CASES", 6), of("BICRAFT_FUZZ_SEED", 5000));
    let sql = std::sync::Arc::new(read(&root().join("crates/engine/tests/page_sql/cases.json")).unwrap());
    let kinds: Vec<String> = sql["models"].as_object().unwrap().keys().cloned().collect();
    let ids = bicraft_templates::ids();
    for i in 0..cases {
        let seed = start.wrapping_add(i);
        let at = usize::try_from(seed).unwrap_or(0);
        // (a model of the templates, then one of the others)
        let (id, kind) = (
            ids[at / 2 % ids.len()].clone(),
            kinds[at / 2 % kinds.len()].clone(),
        );
        let of_template = at % 2 == 0;
        let name = format!("drawn {seed} {}", if of_template { &id } else { &kind });
        let sql = sql.clone();
        out.push(Case::new(name, move |_: &Path| {
            let mut s = Session::new();
            run(&mut s, "view.set_as_of", &json!({"as_of": "2026-06-15"}))?;
            if of_template {
                let p = json!({"id": id, "lang": "en", "as_of": "2026-06-15"});
                run(&mut s, "template.new", &p)?;
                let pages = s.report.as_ref().map_or(0, |r| r.pages.len());
                for _ in 0..pages {
                    let first = s
                        .report
                        .as_ref()
                        .and_then(|r| r.pages.first())
                        .map(|p| p.name.clone());
                    let _ = run(&mut s, "page.remove", &json!({"page": first}));
                }
            } else {
                for step in sql["models"][&kind].as_array().ok_or("no model")? {
                    run(&mut s, step[0].as_str().unwrap_or_default(), &step[1])?;
                }
            }
            drawn::add(&mut s, seed, 1)?;
            Ok(s)
        }));
    }
}

#[test]
fn every_page_is_drawn_alike_by_both_engines() {
    let mut cases = Vec::new();
    templates(&mut cases);
    batches(&mut cases);
    projects(&mut cases);
    pages_of_sql(&mut cases);
    businesses(&mut cases);
    drawn_pages(&mut cases);
    let Some(tally) = compare(
        "pages_both_ways_tests::every_page_is_drawn_alike_by_both_engines",
        &cases,
    ) else {
        return;
    };
    assert!(
        tally.differences.is_empty(),
        "{} visuals differ",
        tally.differences.len()
    );
}

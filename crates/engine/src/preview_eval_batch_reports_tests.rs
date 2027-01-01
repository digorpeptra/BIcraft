//! What reports ask, given to the plan by blocks: the questions of the visuals of the corpus' recipes, of the
//! built-in templates and of the pages compared with SQL, a matrix with its subtotals, and the measures people
//! write every day over the levels a visual shows. Each answer of the plan is the general evaluator's, and what the plan leaves is counted by cause.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::super::same_tests::{EXACT, apart, reference, run, unanswered};
use super::tests::{as_the_reference, by_blocks};
use crate::Session;

/// A question, and whose it is.
type Asked = (String, String);

/// The questions of the visuals of `s`, as the performance analyzer writes them; a matrix with the subtotals of
/// its rows and of its columns.
fn visuals(s: &Session, whose: &str) -> Vec<Asked> {
    let Some(report) = s.report.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for page in &report.pages {
        for v in page.visuals.iter().filter(|v| !v.fields.is_empty()) {
            let applied = crate::preview::filters::collect(report, page, v, 46_000.0);
            let Some(mut text) = crate::preview::perf::query_text(v, &applied, None).text else {
                continue;
            };
            let kind = v.visual_type.clone().unwrap_or_default();
            if kind == "pivotTable" {
                for role in ["Rows", "Columns"] {
                    let columns = v
                        .fields
                        .iter()
                        .filter(|b| b.role == role)
                        .filter_map(|b| match &b.field {
                            bicraft_report::FieldRef::Column { table, column } => {
                                Some(bicraft_daxlang::column_ref(table, column))
                            }
                            _ => None,
                        });
                    let columns: Vec<String> = columns.collect();
                    if columns.is_empty() {
                        continue;
                    }
                    let named = |(i, c): (usize, &String)| format!("{c}, \"{role}{i}\"");
                    let levels: Vec<String> = columns.iter().enumerate().map(named).collect();
                    for sep in [",\n\t\t", ",\n\t\t\t"] {
                        let rolled = format!("ROLLUPADDISSUBTOTAL({})", levels.join(", "));
                        text = text.replacen(&columns.join(sep), &rolled, 1);
                        if text.contains(&rolled) {
                            break;
                        }
                    }
                }
            }
            out.push((format!("{whose} {kind}"), text));
        }
    }
    out
}

fn steps(s: &mut Session, all: &Value) {
    for step in all.as_array().unwrap() {
        let id = step["command"].as_str().unwrap();
        if !id.starts_with("file.") && !id.starts_with("project.") {
            // (a calculated table has its columns already)
            if let Err(e) = s.execute(id, &step["params"]) {
                assert!(e.contains("already has a column"), "{id}: {e}");
            }
        }
    }
}

fn read(path: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The columns of `visual` as it is shown, its levels drilled, once its data is there.
fn shown_columns(s: &Session, visual: &str) -> Vec<Value> {
    for _ in 0..100 {
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().unwrap();
        let mut visuals = pages.iter().flat_map(|p| p["visuals"].as_array().unwrap());
        let found = visuals.find(|v| v["name"] == visual).unwrap();
        if let Some(columns) = found["data"]["columns"].as_array() {
            return columns.clone();
        }
    }
    panic!("no data for {visual}")
}

/// A click whose columns are named ("$v:Store[Country]": of the visual `$v`), with their places in the data of the visual; a
/// total made on the spot, which is named otherwise there, is the last one.
fn placed(s: &Session, mut step: Value, names: &[(String, String)]) -> Value {
    let at = |v: &mut Value| {
        let Some((of, field)) = v.as_str().and_then(|v| v.split_once(':')) else {
            return;
        };
        let name = &names.iter().find(|(k, _)| k == of).unwrap().1;
        let columns = shown_columns(s, name);
        let plain = field.trim_end_matches(']').rsplit('[').next().unwrap();
        let found = columns.iter().position(|c| c["name"] == plain);
        *v = json!(found.unwrap_or(columns.len() - 1));
    };
    if step["measure"].is_string() {
        at(&mut step["measure"]);
    }
    for p in step
        .get_mut("point")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        at(&mut p["c"]);
    }
    step
}

/// Every source, with the session its questions are asked of.
fn sources(mut each: impl FnMut(&'static str, &mut Session, Vec<Asked>)) {
    for name in [
        "basic",
        "calcgroup",
        "calculated",
        "rls",
        "shop-pbip",
        "star",
        "template",
        "visuals",
    ] {
        let mut s = Session::new();
        steps(&mut s, &read(&format!("../../corpus/recipes/{name}.json")));
        let asked = visuals(&s, name);
        each("corpus", &mut s, asked);
    }
    for id in bicraft_templates::ids() {
        let mut s = Session::new();
        run(&mut s, "template.new", json!({"id": id, "lang": "en"}));
        let asked = visuals(&s, &id);
        each("templates", &mut s, asked);
    }
    let pages = read("tests/page_sql/cases.json");
    for (model, all) in pages["models"].as_object().unwrap() {
        let mut s = Session::new();
        for step in all.as_array().unwrap() {
            run(&mut s, step[0].as_str().unwrap(), step[1].clone());
        }
        let cases = pages["cases"].as_array().unwrap().iter();
        for c in cases.filter(|c| c["model"] == model.as_str()) {
            let page = run(
                &mut s,
                "page.add",
                json!({"display_name": "Case", "width": 2500, "height": 1600}),
            );
            let page = page["page"]
                .as_str()
                .or(page["name"].as_str())
                .unwrap()
                .to_string();
            let mut names = vec![("$p".to_string(), page)];
            for step in c["do"].as_array().unwrap() {
                let mut p = step[1].to_string();
                for (k, v) in &names {
                    p = p.replace(&format!("\"{k}\""), &json!(v).to_string());
                }
                let p = placed(&s, serde_json::from_str(&p).unwrap(), &names);
                let made = run(&mut s, step[0].as_str().unwrap(), p);
                if let (Some(k), Some(v)) = (step[2].as_str(), made["visual"].as_str()) {
                    names.push((format!("${k}"), v.to_string()));
                }
            }
            let asked = visuals(&s, c["id"].as_str().unwrap());
            each("pages", &mut s, asked);
            run(&mut s, "report.clear_filters", json!({}));
            run(&mut s, "page.remove", json!({"page": "Case"}));
        }
    }
    for name in ["sales", "hospital", "sensors"] {
        let dir = crate::tempdir::TempDir::new("batch-everyday");
        let bim = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/everyday/{name}.bim"));
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": bim}));
        let pbix = dir.path().join(format!("{name}.pbix"));
        run(&mut s, "file.save_as", json!({"path": pbix}));
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": pbix}));
        let doc = read(&format!("tests/everyday/{name}.json"));
        let asked = doc["questions"].as_array().unwrap().iter().map(|q| {
            let by = q["by"].as_array().unwrap().iter().map(|c| c.as_str().unwrap());
            let by: Vec<&str> = by.collect();
            let levels = by.iter().enumerate().map(|(i, c)| format!("{c}, \"t{i}\""));
            let levels = levels.collect::<Vec<_>>().join(", ");
            let slicers = q["slicer"].as_array().unwrap().iter().map(|x| {
                let members = x[1].as_array().unwrap().iter().map(Value::to_string);
                let members = members.collect::<Vec<_>>().join(", ");
                format!(", TREATAS({{{members}}}, {})", x[0].as_str().unwrap())
            });
            let slicers: String = slicers.collect();
            let home = by[0].split('[').next().unwrap();
            let dax = q["dax"].as_str().unwrap();
            let text = format!(
                "DEFINE MEASURE {home}[Asked] = {dax} EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({levels}){slicers}, \"v\", [Asked])"
            );
            (format!("{name} {}", q["id"].as_str().unwrap()), text)
        });
        let asked = asked.collect();
        each("everyday", &mut s, asked);
    }
}

/// Every question is counted; one answer in four is compared, all of them with `BICRAFT_REPORTS_ALL=1` (a minute).
/// `BICRAFT_REPORTS_SHOWN=1` writes each question left, with its cause.
#[test]
fn what_reports_ask_is_answered_as_the_general_evaluator_does() {
    let shown = std::env::var_os("BICRAFT_REPORTS_SHOWN").is_some();
    let one_in = if std::env::var_os("BICRAFT_REPORTS_ALL").is_some() {
        1
    } else {
        4
    };
    let mut wrong: Vec<String> = Vec::new();
    let mut counts: BTreeMap<&str, [usize; 2]> = BTreeMap::new();
    let mut left: BTreeMap<String, usize> = BTreeMap::new();
    sources(|source, s, asked| {
        for (whose, q) in asked {
            let (got, why) = by_blocks(s, &q);
            let count = counts.entry(source).or_default();
            count[0] += 1;
            if let Some(why) = why {
                if shown {
                    println!("left: {source} {whose}: {why}\n{q}\n");
                }
                *left.entry(why.chars().take(90).collect()).or_default() += 1;
                continue;
            }
            count[1] += 1;
            if !count[1].is_multiple_of(one_in) {
                continue;
            }
            let reference = reference(s, &q);
            if !unanswered(&reference) && !as_the_reference(&reference, &got, q.contains("ORDER BY")) {
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "{source} {whose}\n{q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
    });
    let mut left: Vec<(String, usize)> = left.into_iter().collect();
    left.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    println!("asked, taken: {counts:?}\nleft: {left:#?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    let asked: usize = counts.values().map(|c| c[0]).sum();
    let left: usize = left.iter().map(|(_, n)| n).sum();
    assert!(left * 20 < asked, "{left} of {asked} left");
}

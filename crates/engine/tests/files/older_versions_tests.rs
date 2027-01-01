//! Files of the released versions (`tests/vectors/older-versions`, one folder a version, written
//! by that version's own binary; `SOURCE.txt` says how to add one): the project, the PBIX, the
//! PBIT and the edits a crash left open with the same model, report and data, and still do after a
//! save.

use std::path::{Path, PathBuf};

use bicraft_engine::{RecoveryConfig, Session};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn samples() -> PathBuf {
    Path::new(crate::ENGINE).join("tests/vectors/older-versions")
}

/// Each version's folder, by name.
fn versions() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(samples())
        .unwrap()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(_, p)| p.is_dir())
        .collect();
    v.sort();
    assert!(!v.is_empty());
    v
}

/// What the older version answered on its own files: `made`, then `recovered` with the edits.
fn expected(state: &str) -> Value {
    let text = std::fs::read_to_string(samples().join("expected.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()[state].take()
}

fn unzip(zip: &Path, dir: &Path) {
    let zip = bicraft_opc::Package::open(zip).unwrap();
    for part in &zip.parts {
        let to = dir.join(&part.name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, &part.data).unwrap();
    }
}

/// The project of `sample`, unpacked in `dir`.
fn project(sample: &Path, dir: &Path) -> PathBuf {
    unzip(&sample.join("project.zip"), dir);
    dir.join("Shop.pbip")
}

/// Where `now` lacks something of `then`: the items of a list are matched by name when they have
/// one, and what a newer version adds to an answer is no difference (nor are the annotations
/// `expected.json` leaves out).
fn lost(at: &str, then: &Value, now: &Value, out: &mut Vec<String>) {
    match (then, now) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, x) in a {
                lost(&format!("{at}/{k}"), x, b.get(k).unwrap_or(&Value::Null), out);
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() && !at.ends_with("/annotations") {
                out.push(format!("{at}: {} items, now {}", a.len(), b.len()));
            }
            for (i, x) in a.iter().enumerate() {
                let same = |y: &&Value| y.get("name") == x.get("name");
                let y = match x.get("name") {
                    Some(_) => b.iter().find(same),
                    None => b.get(i),
                };
                let name = x.get("name").map_or(i.to_string(), Value::to_string);
                lost(&format!("{at}/{name}"), x, y.unwrap_or(&Value::Null), out);
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if (a - b).abs() > 1e-9 * a.abs().max(1.0) {
                out.push(format!("{at}: {a}, now {b}"));
            }
        }
        _ if then == now => {}
        _ => out.push(format!("{at}: {then}, now {now}")),
    }
}

/// The parts of the session's answers `then` has, in its shape.
fn answers(s: &mut Session, then: &Value) -> Value {
    let mut report = run(s, "report.summary", json!({}));
    for page in report["pages"].as_array_mut().unwrap() {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let mut visuals: Vec<String> = page["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                let mut line = v["visual_type"].as_str().unwrap_or("group").to_string();
                for f in v["fields"].as_array().into_iter().flatten() {
                    line += &format!("|{}={}", text(&f["role"]), text(&f["field"]));
                }
                line
            })
            .collect();
        visuals.sort();
        page["visuals"] = json!(visuals);
    }
    let queries: Vec<Value> = then["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| {
            let r = run(s, "dax.evaluate", json!({"query": q["query"]}));
            json!({"query": q["query"], "rows": r["results"][0]["rows"]})
        })
        .collect();
    json!({
        "model": run(s, "model.get", json!({"detail": "full"})),
        "report": report,
        "bookmarks": run(s, "bookmark.list", json!({}))["bookmarks"],
        "theme": run(s, "theme.get", json!({}))["custom"],
        "report_measures": run(s, "report_measure.list", json!({}))["measures"],
        "translations": run(s, "translation.list", json!({}))["translations"],
        "queries": queries,
    })
}

fn check(s: &mut Session, state: &str, what: &str) {
    let then = expected(state);
    let now = answers(s, &then);
    let mut out = Vec::new();
    lost("", &then, &now, &mut out);
    assert!(out.is_empty(), "{what}: {out:#?}");
}

#[test]
fn files_of_older_versions_open_with_their_model_report_and_data() {
    for (version, sample) in versions() {
        let dir = TempDir::new("older-versions");
        let project = project(&sample, &dir);
        for (file, saved) in [
            (project, "Shop2.pbip"),
            (sample.join("Shop.pbix"), "Shop2.pbix"),
            // a template made from a PBIX declares the engine's RowNumber columns
            (sample.join("Shop.pbix"), "Shop3.pbit"),
            (sample.join("Shop.pbit"), "Shop2.pbit"),
        ] {
            let what = format!("{version} {}", file.display());
            let mut s = Session::new();
            run(&mut s, "file.open", json!({"path": file}));
            check(&mut s, "made", &what);
            let to = dir.join(saved);
            run(&mut s, "file.save_as", json!({"path": to}));
            let mut s = Session::new();
            run(&mut s, "file.open", json!({"path": to}));
            check(&mut s, "made", &format!("{what}, saved again"));
        }
    }
}

/// G814 (#50): a project an older version wrote over a file, opened without the rows kept beside it, says
/// which table waits for its file; the tables whose rows are in their own queries do not.
#[test]
fn a_project_of_an_older_version_says_that_its_rows_are_missing() {
    for (version, sample) in versions() {
        let dir = TempDir::new("older-versions-rows");
        let project = project(&sample, &dir);
        let folder = dir.join("Shop.SemanticModel");
        std::fs::remove_file(folder.join(".pbi/bicraft-data.bin")).unwrap();
        std::fs::write(dir.join("rows.csv"), "k;v\na;1,5\nb;2,25\n").unwrap();
        // the query as these versions wrote it for a file chosen in the app
        let table = folder.join("definition/tables/Csv.tmdl");
        let text = std::fs::read_to_string(&table).unwrap();
        let at = text.find("\tpartition ").unwrap();
        let file = dir.join("rows.csv").display().to_string();
        let m = format!("Table.PromoteHeaders(Csv.Document(File.Contents(\"{file}\"), [Delimiter = \";\"]))");
        let partition = format!("\tpartition Csv = m\n\t\tmode: import\n\t\tsource = {m}\n");
        std::fs::write(&table, format!("{}{partition}", &text[..at])).unwrap();
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": project}));
        let v = run(&mut s, "model.data_state", json!({}));
        assert_eq!(
            (&v["missing"], &v["files"]),
            (&json!(["Csv"]), &json!(true)),
            "{version}: {v}"
        );
        let mut s = Session::new();
        run(
            &mut s,
            "file.open",
            json!({"path": project, "data_root": dir.path()}),
        );
        let v = run(&mut s, "model.data_state", json!({}));
        assert_eq!(v["missing"], json!([]), "{version}: {v}");
    }
}

#[test]
fn edits_an_older_version_left_are_recovered() {
    for (version, sample) in versions() {
        let dir = TempDir::new("older-versions-recovery");
        let file = project(&sample, &dir);
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": file}));
            s
        };
        let journal = || {
            std::fs::read_dir(&cfg.dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "jsonl"))
                .unwrap()
        };
        // the project is elsewhere than on the older version's machine: its journal takes the
        // place of one this version began here, with that one's path and base
        let mut s = open();
        run(&mut s, "model.set_annotation", json!({"name": "A", "value": "1"}));
        let path = journal();
        drop(s);
        let here = std::fs::read_to_string(&path).unwrap();
        let here: Value = serde_json::from_str(here.lines().next().unwrap()).unwrap();
        let text = std::fs::read_to_string(sample.join("recovery.jsonl")).unwrap();
        let (header, edits) = text.split_once('\n').unwrap();
        let mut header: Value = serde_json::from_str(header).unwrap();
        for k in ["path", "key", "base"] {
            header[k] = here[k].clone();
        }
        std::fs::write(&path, format!("{header}\n{edits}")).unwrap();

        let mut s = open();
        let r = run(&mut s, "recovery.apply", json!({}));
        assert_eq!(r["complete"], true, "{version}: {r}");
        // the captions' culture, the page and, since 0.12.0, the interface's language (French)
        let last: Value = serde_json::from_str(edits.lines().last().unwrap()).unwrap();
        assert_eq!(last["view"]["culture"], "fr-FR", "{version}");
        let set = 2 + usize::from(last["view"]["ui_language"] != "en-US");
        assert_eq!(r["view"], json!({"applied": set, "errors": []}), "{version}");
        check(&mut s, "recovered", &version);
    }
}

#[test]
fn a_model_an_older_version_never_saved_is_recovered() {
    for (version, sample) in versions() {
        let dir = TempDir::new("older-versions-untitled");
        unzip(&sample.join("untitled.zip"), &dir);
        let mut s = Session::new();
        s.set_recovery(Some(RecoveryConfig::new(dir.to_path_buf())));
        let offers = run(&mut s, "recovery.list", json!({"all": true}))["offers"].take();
        assert_eq!(offers[0]["copy"], true, "{version}: {offers}");
        let r = run(&mut s, "recovery.apply", json!({"id": offers[0]["id"]}));
        assert_eq!(r["complete"], true, "{version}: {r}");
        check(&mut s, "made", &version);
    }
}

#[test]
fn a_group_saved_shifted_by_an_older_version_is_said_and_put_back() {
    // where the page's visuals are drawn, by name (a group's name is another in each sample)
    let drawn = |s: &mut Session| {
        let report = run(s, "report.summary", json!({}));
        let page = report["pages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["display_name"] == "Detail");
        let visuals = page.unwrap()["visuals"].as_array().unwrap().iter();
        visuals
            .filter(|v| v["visual_type"].is_string())
            .map(|v| (v["name"].to_string(), v["position"].clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let said = |s: &mut Session| run(s, "report.validate", json!({}))["issues"].to_string();
    let dir = TempDir::new("older-versions-groups");
    let mut opened: Vec<(String, Session)> = versions()
        .into_iter()
        .map(|(version, sample)| {
            let mut s = Session::new();
            run(
                &mut s,
                "file.open",
                json!({"path": project(&sample, &dir.join(&version))}),
            );
            (version, s)
        })
        .collect();
    let newer = opened.iter_mut().find(|(v, _)| v == "0.14.0").unwrap();
    let now = drawn(&mut newer.1);
    let mut shifted = Vec::new();
    for (version, s) in &mut opened {
        let was = drawn(s);
        let told = said(s).contains("report.repair");
        assert_eq!(told, was != now, "{version}");
        // (what the app's banner offers to repair)
        let offered = |s: &Session| s.snapshot()["report"]["shifted_groups"].as_u64();
        assert_eq!(offered(s), told.then_some(1), "{version}");
        let fixed = run(s, "report.repair", json!({}));
        assert_eq!(fixed["count"], usize::from(told), "{version}: {fixed}");
        assert_eq!(drawn(s), now, "{version}");
        assert!(
            !said(s).contains("report.repair") && offered(s).is_none(),
            "{version}"
        );
        if told {
            shifted.push(version.clone());
        }
    }
    assert_eq!(shifted, ["0.9.0"]);
}

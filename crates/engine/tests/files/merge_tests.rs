//! Tests of `file.merge` on generated PBIP projects: two branches edited through the engine are
//! merged file by file, as git's merge driver would, and the merged project opens with both
//! branches' changes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

const SYNTHETIC_METADATA: &[u8] =
    include_bytes!("../../../metadata/tests/fixtures/synthetic_metadata.sqlitedb");

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A PBIP project of the synthetic PBIR model and report (page `Overview`, card `v1`).
fn project(dir: &Path, name: &str, format: &str) -> PathBuf {
    let src = dir.join("src.pbix");
    if !src.exists() {
        let pkg = bicraft_pbix::synthetic::pbir_pbix(SYNTHETIC_METADATA).unwrap();
        std::fs::write(&src, pkg.to_bytes().unwrap()).unwrap();
    }
    let to = dir.join(name).join("Sales.pbip");
    run(
        &mut Session::new(),
        "file.convert",
        json!({"from": src, "to": to, "format": format, "cache": false}),
    );
    to
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// Files below `dir`, relative with `/`, leaving out `.pbi/` folders (local settings and cache).
fn files(dir: &Path, rel: &str, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        let r = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if e.file_type().unwrap().is_dir() {
            if name != ".pbi" {
                files(&e.path(), &r, out);
            }
        } else {
            out.push(r);
        }
    }
}

/// Merges two branch folders into `out` as git does: a file changed on one side only is taken
/// whole, a file changed on both goes through `file.merge`. Returns every conflict.
fn merge_dirs(base: &Path, ours: &Path, theirs: &Path, out: &Path) -> Vec<Value> {
    let mut all = Vec::new();
    files(ours, "", &mut all);
    files(theirs, "", &mut all);
    all.sort();
    all.dedup();
    let mut conflicts = Vec::new();
    for rel in all {
        let read = |d: &Path| std::fs::read(d.join(&rel)).ok();
        let (b, o, t) = (read(base), read(ours), read(theirs));
        let target = out.join(&rel);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let take = if o == t || b == t {
            o
        } else if b == o {
            t
        } else {
            let r = run(
                &mut Session::new(),
                "file.merge",
                json!({"base": base.join(&rel), "ours": ours.join(&rel), "theirs": theirs.join(&rel),
                       "path": rel, "out": target}),
            );
            conflicts.extend(r["conflicts"].as_array().unwrap().iter().cloned());
            continue;
        };
        if let Some(bytes) = take {
            std::fs::write(&target, bytes).unwrap();
        }
    }
    conflicts
}

fn branch(path: &Path, edits: &[(&str, Value)]) {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    for (id, p) in edits {
        run(&mut s, id, p.clone());
    }
    run(&mut s, "file.save", json!({}));
}

#[test]
fn two_branches_merge_by_object_and_the_project_opens_with_both() {
    for format in ["pbip-tmdl", "pbip-tmsl"] {
        let dir = TempDir::new("engine-merge-branches");
        let base = project(&dir, "Base", format);
        let base_dir = base.parent().unwrap();
        let (ours_dir, theirs_dir) = (dir.join("Ours"), dir.join("Theirs"));
        copy_dir(base_dir, &ours_dir);
        copy_dir(base_dir, &theirs_dir);
        // ours adds a measure and moves the card; theirs adds another and retitles the card
        branch(
            &ours_dir.join("Sales.pbip"),
            &[
                (
                    "measure.add",
                    json!({"table": "Sales", "name": "Margin", "expression": "1"}),
                ),
                (
                    "visual.set_position",
                    json!({"page": "Overview", "visual": "v1", "x": 50, "y": 60}),
                ),
            ],
        );
        branch(
            &theirs_dir.join("Sales.pbip"),
            &[
                (
                    "measure.add",
                    json!({"table": "Sales", "name": "Profit", "expression": "2"}),
                ),
                (
                    "visual.set_title",
                    json!({"page": "Overview", "visual": "v1", "title": "Retitled card"}),
                ),
            ],
        );
        let out = dir.join("Merged");
        let conflicts = merge_dirs(base_dir, &ours_dir, &theirs_dir, &out);
        assert!(conflicts.is_empty(), "{format}: {conflicts:?}");
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": out.join("Sales.pbip")}));
        let model = s.model.as_ref().unwrap();
        let sales = model.tables.iter().find(|t| t.name == "Sales").unwrap();
        for m in ["Total", "Margin", "Profit"] {
            assert!(
                sales.measures.iter().any(|x| x.name == m),
                "{format}: {m} missing"
            );
        }
        let v1 = s
            .report
            .as_ref()
            .unwrap()
            .page("Overview")
            .unwrap()
            .visual("v1")
            .unwrap();
        assert_eq!((v1.position.x, v1.position.y), (50.0, 60.0), "{format}");
        assert!(
            v1.visual_extra["visualContainerObjects"]
                .to_string()
                .contains("Retitled card"),
            "{format}"
        );
    }
}

#[test]
fn a_conflict_keeps_ours_and_is_reported() {
    let dir = TempDir::new("engine-merge-conflict");
    let base = project(&dir, "Base", "pbip-tmdl");
    let base_dir = base.parent().unwrap();
    let (ours_dir, theirs_dir) = (dir.join("Ours"), dir.join("Theirs"));
    copy_dir(base_dir, &ours_dir);
    copy_dir(base_dir, &theirs_dir);
    let set = |e: &str| {
        [(
            "measure.set",
            json!({"name": "Total", "expression": e, "force": true}),
        )]
    };
    branch(&ours_dir.join("Sales.pbip"), &set("1 + 1"));
    branch(&theirs_dir.join("Sales.pbip"), &set("2 + 2"));
    let mut tables = Vec::new();
    files(&ours_dir.join("Sales.SemanticModel"), "", &mut tables);
    let rel = tables
        .iter()
        .find(|f| {
            std::fs::read_to_string(ours_dir.join("Sales.SemanticModel").join(f))
                .unwrap()
                .contains("1 + 1")
        })
        .unwrap();
    let at = |d: &Path| d.join("Sales.SemanticModel").join(rel);
    let report = dir.join("conflicts.json");
    let out = dir.join("merged.tmdl");
    let r = run(
        &mut Session::new(),
        "file.merge",
        json!({"base": at(base_dir), "ours": at(&ours_dir), "theirs": at(&theirs_dir), "out": out, "report": report}),
    );
    assert_eq!(r["clean"], false);
    let c = &r["conflicts"][0];
    assert_eq!(c["property"], "expression");
    assert_eq!(
        (c["ours"].as_str(), c["theirs"].as_str()),
        (Some("1 + 1"), Some("2 + 2"))
    );
    assert!(c["path"].as_str().unwrap().ends_with("measure Total"), "{c}");
    let written: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert_eq!(written["conflicts"], r["conflicts"]);
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.lines().any(|l| l == bicraft_tmdl::MARKER_OURS), "{text}");
    // without `out` the merge comes back in the answer and nothing is written
    let r = run(
        &mut Session::new(),
        "file.merge",
        json!({"base": at(base_dir), "ours": at(&ours_dir), "theirs": at(&theirs_dir)}),
    );
    assert_eq!(r["text"].as_str(), Some(text.as_str()));
}

#[test]
fn other_files_and_bad_input_are_refused() {
    let dir = TempDir::new("engine-merge-refused");
    let a = dir.join("a.txt");
    std::fs::write(&a, "x").unwrap();
    let e = Session::new()
        .execute("file.merge", &json!({"base": a, "ours": a, "theirs": a}))
        .unwrap_err();
    assert!(e.contains("not merged by object"), "{e}");
    let bad = dir.join("visual.json");
    std::fs::write(&bad, "{ not json").unwrap();
    let good = dir.join("good.json");
    std::fs::write(&good, "{\"a\": 1}").unwrap();
    let other = dir.join("other.json");
    std::fs::write(&other, "{\"a\": 2}").unwrap();
    let e = Session::new()
        .execute(
            "file.merge",
            &json!({"base": good, "ours": bad, "theirs": other, "path": "visual.json"}),
        )
        .unwrap_err();
    assert!(e.contains("cannot merge"), "{e}");
    let bin = dir.join("x.tmdl");
    std::fs::write(&bin, [0xff, 0xfe, 0x00]).unwrap();
    assert!(
        Session::new()
            .execute("file.merge", &json!({"base": bin, "ours": bin, "theirs": bin}))
            .is_err()
    );
    assert!(
        Session::new()
            .execute("file.merge", &json!({"base": bin, "ours": bin}))
            .is_err()
    );
    assert!(
        Session::new()
            .execute(
                "file.merge",
                &json!({"base": bin, "ours": bin, "theirs": bin, "bogus": 1})
            )
            .is_err()
    );
}

//! Tests of `file.merge` on generated PBIP projects: two branches edited through the engine are
//! merged file by file, as git's merge driver would, and the merged project opens with both
//! branches' changes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::pairs::{self, Project};
use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_model::{Measure, Relationship};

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

/// Three versions of the synthetic project, each changed by its closure, in `dir`.
fn versions(
    dir: &Path,
    format: &str,
    ours: impl Fn(&mut Project),
    theirs: impl Fn(&mut Project),
) -> [PathBuf; 3] {
    let base = pairs::base_in(format);
    let (mut o, mut t) = (base.clone(), base.clone());
    ours(&mut o);
    theirs(&mut t);
    [("base", &base), ("ours", &o), ("theirs", &t)].map(|(n, p)| pairs::write(p, &dir.join(n), format))
}

fn merge(at: [&Path; 3], more: Value) -> Result<Value, String> {
    let mut p = json!({"base": at[0], "ours": at[1], "theirs": at[2]});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    Session::new().execute("file.merge", &p)
}

fn add_measure(p: &mut Project, table: &str, name: &str, expression: &str) {
    pairs::table(&mut p.model, table).unwrap().measures.push(Measure {
        name: name.into(),
        expression: expression.into(),
        lineage_tag: Some(format!("tag-{name}")),
        ..Measure::default()
    });
}

fn listed(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    files(dir, "", &mut out);
    out.sort();
    out
}

#[test]
fn a_renamed_table_takes_its_file_and_what_the_other_side_adds() {
    let dir = TempDir::new("engine-merge-renamed-table");
    let [b, o, t] = versions(
        &dir,
        "tmdl",
        |p| {
            pairs::table(&mut p.model, "t-notes").unwrap().name = "Remarks".into();
            // and a new table under the old name, in the old file
            let mut new = pairs::table(&mut p.model, "t-notes").unwrap().clone();
            new.name = "Notes".into();
            new.lineage_tag = Some("t-new".into());
            new.columns[0].lineage_tag = Some("c-new".into());
            p.model.tables.push(new);
        },
        |p| add_measure(p, "t-notes", "Count", "1"),
    );
    for (i, at) in [[&b, &o, &t], [&b, &t, &o]].into_iter().enumerate() {
        let out = dir.join(format!("out{i}"));
        let r = merge(at.map(PathBuf::as_path), json!({"out": out})).unwrap();
        assert_eq!(r["clean"], true, "{r:#}");
        let mut p = pairs::read(&out);
        let table = pairs::table(&mut p.model, "t-notes").unwrap();
        assert_eq!((table.name.as_str(), table.measures.len()), ("Remarks", 1));
        let new = pairs::table(&mut p.model, "t-new").unwrap();
        assert_eq!((new.name.as_str(), new.measures.len()), ("Notes", 0));
        let remarks =
            std::fs::read_to_string(out.join("Shop.SemanticModel/definition/tables/Remarks.tmdl")).unwrap();
        assert!(remarks.contains("measure Count = 1"), "{remarks}");
    }
}

#[test]
fn a_page_deleted_on_one_side_and_changed_on_the_other_is_one_conflict() {
    let dir = TempDir::new("engine-merge-page");
    let [b, o, t] = versions(
        &dir,
        "tmdl",
        |p| {
            // the reader's page, and a page whose other side is left alone
            p.report.pages.retain(|x| x.name != "page0" && x.name != "page1");
            p.report.active_page = Some("page2".into());
        },
        |p| {
            p.report.pages[1].visuals[0].position.x = 77.0;
            p.report.pages[1].visuals.remove(2);
        },
    );
    let pages = |out: &Path| -> Vec<String> {
        let p = pairs::read(out);
        // every folder is in the order, and the order names folders only
        let order: Value = serde_json::from_slice(
            &std::fs::read(out.join("Shop.Report/definition/pages/pages.json")).unwrap(),
        )
        .unwrap();
        let names: Vec<String> = p.report.pages.iter().map(|p| p.name.clone()).collect();
        assert_eq!(order["pageOrder"], json!(names));
        assert!(names.contains(&order["activePageName"].as_str().unwrap().to_string()));
        names
    };
    let both = ["page1", "page2"].map(String::from).to_vec();
    let one = vec!["page2".to_string()];
    // (ours, theirs, on_conflict) -> the pages left
    for (i, (x, y, on, want)) in [
        (&o, &t, "ours", &one),
        (&o, &t, "theirs", &both),
        (&o, &t, "markers", &both),
        (&t, &o, "ours", &both),
        (&t, &o, "theirs", &one),
        (&t, &o, "markers", &both),
    ]
    .into_iter()
    .enumerate()
    {
        let out = dir.join(format!("out{i}"));
        let r = merge([&b, x, y], json!({"out": out, "on_conflict": on})).unwrap();
        assert_eq!(r["clean"], false);
        let [c] = r["conflicts"].as_array().unwrap().as_slice() else {
            panic!("{r:#}");
        };
        assert_eq!(
            (&c["path"], &c["property"]),
            (&json!("page \"Page 1\""), &json!("object"))
        );
        let sides = if x == &o {
            ("deleted", "changed")
        } else {
            ("changed", "deleted")
        };
        assert_eq!(
            (c["ours"].as_str(), c["theirs"].as_str()),
            (Some(sides.0), Some(sides.1))
        );
        assert_eq!(&pages(&out), want, "{i}");
        assert!(!listed(&out).iter().any(|f| f.contains("/page0/")), "{i}");
        // with the page, the visual the other side removed from it stays removed
        assert!(!listed(&out).iter().any(|f| f.contains("p1v2")), "{i}");
    }
}

/// A page's folder and a visual's renamed by hand on one side are followed: the other side's changes go into the
/// new folders, two that exchanged their names too (G486).
#[test]
fn folders_renamed_by_hand_are_followed() {
    let dir = TempDir::new("engine-merge-folders");
    let [b, o, t] = versions(
        &dir,
        "tmdl",
        |p| p.report.pages[1].visuals[0].position.y = 33.0,
        |p| {
            p.report.pages[1].visuals[0].position.x = 77.0;
            p.report.pages[1].visuals.remove(2);
            p.report.pages[2].display_name = "Seen".into();
        },
    );
    let pages = Path::new("Shop.Report/definition/pages");
    let root = |project: &Path| match project.is_dir() {
        true => project.to_path_buf(),
        false => project.parent().unwrap().to_path_buf(),
    };
    let at = root(&o).join(pages);
    let visual = pairs::read(&b).report.pages[1].visuals[0].name.clone();
    let rename = |from: &str, to: &str| std::fs::rename(at.join(from), at.join(to)).unwrap();
    rename(&format!("page1/visuals/{visual}"), "page1/visuals/Sales by month");
    rename("page1", "aside");
    rename("page2", "page1");
    rename("aside", "page2");
    let changed = |p: &Project| {
        let page = |n: &str| p.report.pages.iter().find(|x| x.name == n).unwrap();
        let (one, two) = (page("page1"), page("page2"));
        let v = one.visuals.iter().find(|v| v.name == visual).unwrap();
        (
            v.position.x,
            v.position.y,
            one.visuals.len(),
            two.display_name.clone(),
        )
    };
    let visuals = pairs::read(&b).report.pages[1].visuals.len();
    for (i, sides) in [[&b, &o, &t], [&b, &t, &o]].into_iter().enumerate() {
        let out = dir.join(format!("out{i}"));
        let r = merge(sides.map(PathBuf::as_path), json!({"out": out})).unwrap();
        assert_eq!(r["clean"], true, "{r:#}");
        assert_eq!(
            changed(&pairs::read(&out)),
            (77.0, 33.0, visuals - 1, "Seen".to_string()),
            "{i}"
        );
        let all = listed(&out);
        let page2 = format!("{}/page2/", pages.display());
        assert!(
            all.contains(&format!("{page2}visuals/Sales by month/visual.json")),
            "{all:#?}"
        );
        assert!(
            !all.iter().any(|f| f.contains(&format!("/{visual}/"))),
            "{all:#?}"
        );
    }
    // over ours, whose folders have the former names
    let r = merge([&b, &t, &o], json!({"out": t})).unwrap();
    assert_eq!(r["clean"], true, "{r:#}");
    assert!(
        !listed(&root(&t))
            .iter()
            .any(|f| f.contains(&format!("/{visual}/")))
    );
}

#[test]
fn what_only_the_merge_breaks_is_said_and_nothing_else() {
    let dir = TempDir::new("engine-merge-check");
    let broken = |p: &mut Project| add_measure(p, "t-sales", "Old error", "[Nowhere]");
    let [b, o, t] = versions(
        &dir,
        "tmdl",
        |p| {
            // a column and a name go; a second path between two tables becomes active
            pairs::table(&mut p.model, "t-sales")
                .unwrap()
                .columns
                .retain(|c| c.name != "Cost");
            pairs::measure(&mut p.model, "m3").unwrap().name = "Margin".into();
            p.model.relationships[0].is_active = false;
            p.model.relationships.push(Relationship {
                name: "r-new".into(),
                from_table: "Sales".into(),
                from_column: "Qty".into(),
                to_table: "Date".into(),
                to_column: "Year".into(),
                is_active: true,
                ..Relationship::default()
            });
            broken(p);
        },
        |p| {
            add_measure(p, "t-sales", "Spent", "SUM(Sales[Cost])");
            add_measure(p, "t-date", "Twice", "[M3] * 2");
        },
    );
    let r = merge([&b, &o, &t], json!({})).unwrap();
    assert!(r["conflicts"].as_array().unwrap().is_empty(), "{r:#}");
    assert_eq!(r["clean"], false, "nothing conflicts, but the model is broken");
    let problems = r["problems"].as_array().unwrap();
    let of = |name: &str| -> &Value {
        problems
            .iter()
            .find(|p| p["object"].as_str().unwrap().contains(name))
            .unwrap_or_else(|| panic!("nothing about {name}: {problems:#?}"))
    };
    assert!(of("Spent")["message"].as_str().unwrap().contains("Cost"));
    // the name ours changed is followed in the measure theirs added
    assert_eq!(
        r["followed"],
        json!([{"from": "measure 'Sales'[M3]", "to": "measure 'Sales'[Margin]", "by": "ours"}])
    );
    assert!(!r["problems"].to_string().contains("Twice"), "{problems:#?}");
    assert!(
        !problems.iter().any(|p| p.to_string().contains("Nowhere")),
        "{problems:#?}"
    );
    // each side sound, both of them active between Sales and Date
    let active = |column: &'static str| {
        move |p: &mut Project| {
            p.model.relationships.retain(|r| r.name != "r-date");
            p.model.relationships.push(Relationship {
                name: format!("r-{column}"),
                from_table: "Sales".into(),
                from_column: column.into(),
                to_table: "Date".into(),
                to_column: "DateKey".into(),
                is_active: true,
                ..Relationship::default()
            });
        }
    };
    let dir = dir.join("active");
    let [b, o, t] = versions(&dir, "tmsl", active("Qty"), active("Cost"));
    let r = merge([&b, &o, &t], json!({})).unwrap();
    assert_eq!(r["clean"], false, "{r:#}");
    assert!(r["problems"].to_string().contains("active"), "{r:#}");
    // and so for the one file of the model, as git's driver merges it
    let bim = |d: &Path| d.join("Shop.SemanticModel/model.bim");
    let one = merge([&bim(&b), &bim(&o), &bim(&t)], json!({})).unwrap();
    assert_eq!((&one["kind"], &one["clean"]), (&json!("tmsl"), &json!(false)));
    assert_eq!(one["problems"], r["problems"]);
}

/// What one side renames or moves, the other side's new formulas, fields and changes follow, whichever side is
/// ours: nothing conflicts and nothing is broken.
#[test]
fn names_one_side_changed_are_followed_in_what_the_other_did() {
    for format in ["tmdl", "tmsl"] {
        let dir = TempDir::new("engine-merge-names");
        let [base, renamed, used] = versions(&dir, format, |_| {}, |_| {});
        branch(
            &renamed.join("Shop.pbip"),
            &[
                ("table.rename", json!({"name": "Stores", "new_name": "Shops"})),
                (
                    "column.rename",
                    json!({"table": "Shops", "name": "City", "new_name": "Town"}),
                ),
                (
                    "column.rename",
                    json!({"table": "Sales", "name": "Cost", "new_name": "Spend"}),
                ),
                ("measure.rename", json!({"name": "M3", "new_name": "Margin"})),
                (
                    "table.add",
                    json!({"name": "KPIs", "partition": {"source_type": "m", "expression": "#table({\"K\"}, {})"}}),
                ),
                ("measure.move", json!({"name": "M1", "to_table": "KPIs"})),
                ("measure.move", json!({"name": "M2", "to_table": "Date"})),
            ],
        );
        branch(
            &used.join("Shop.pbip"),
            &[
                (
                    "measure.add",
                    json!({"table": "Date", "name": "Told", "expression":
                        "CALCULATE([M3] + SUM(Sales[Cost]), Stores[City] = 1) + COUNTROWS(Stores)"}),
                ),
                (
                    "measure.set",
                    json!({"table": "Sales", "name": "M3", "expression": "SUM(Sales[Cost]) * 3"}),
                ),
                (
                    "measure.set",
                    json!({"table": "Sales", "name": "M1", "expression": "[M2] + 10", "format_string": "0.00"}),
                ),
                (
                    "visual.add",
                    json!({"page": "Page 0", "visual_type": "tableEx", "x": 0, "y": 0, "width": 99, "height": 99,
                           "fields": [{"role": "Values", "field": "Stores[City]"},
                                      {"role": "Values", "field": "[M2]"}, {"role": "Values", "field": "[M3]"}]}),
                ),
            ],
        );
        for (i, at) in [[&base, &renamed, &used], [&base, &used, &renamed]]
            .into_iter()
            .enumerate()
        {
            let out = dir.join(format!("out{i}"));
            let r = merge(at.map(PathBuf::as_path), json!({"out": out})).unwrap();
            assert_eq!(r["clean"], true, "{format} {i}: {r:#}");
            assert_eq!(r["problems"], json!([]), "{format} {i}");
            let mut p = pairs::read(&out);
            let of = |p: &Project, name: &str| {
                let (t, m) = p.model.measure(name).unwrap_or_else(|| panic!("no {name}"));
                (t.name.clone(), m.expression.clone())
            };
            let said = |t: &str, e: &str| (t.to_string(), e.to_string());
            assert_eq!(
                of(&p, "Told"),
                said(
                    "Date",
                    "CALCULATE([Margin] + SUM(Sales[Spend]), Shops[Town] = 1) + COUNTROWS(Shops)"
                )
            );
            assert_eq!(of(&p, "Margin"), said("Sales", "SUM(Sales[Spend]) * 3"));
            assert_eq!(of(&p, "M1"), said("KPIs", "[M2] + 10"));
            assert_eq!(of(&p, "M2").0, "Date");
            let m1 = pairs::measure(&mut p.model, "m1").unwrap();
            assert_eq!(m1.format_string.as_deref(), Some("0.00"));
            let visuals = &p.report.pages[0].visuals;
            let added = visuals
                .iter()
                .find(|v| v.visual_type.as_deref() == Some("tableEx"));
            let fields = format!("{:?}", added.unwrap().fields);
            for (new, old) in [("Town", "City"), ("Margin", "M3"), ("Shops", "Stores")] {
                assert!(fields.contains(new) && !fields.contains(old), "{fields}");
            }
            let m2 = fields.split("Measure").find(|f| f.contains("M2")).unwrap();
            assert!(m2.contains("Date"), "{fields}");
        }
    }
}

/// Three PBIX files merge as their projects do, into a PBIX that keeps ours' rows or into a project; a conflict
/// is written only with a side, and git's copies, which have no extension, go by the file's name.
#[test]
fn packages_merge_as_their_projects_do() {
    let dir = TempDir::new("engine-merge-packages");
    let at = |n: &str| dir.join(n);
    let base = at("base.pbix");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Product,Amount\nA,1\nB,2\nC,5\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({"pages": ["Overview"]}));
    run(&mut s, "file.save_as", json!({"path": base}));
    let edited = |name: &str, edits: &[(&str, Value)]| {
        std::fs::copy(&base, at(name)).unwrap();
        branch(&at(name), edits);
        at(name)
    };
    let ours = edited(
        "ours.pbix",
        &[
            ("measure.rename", json!({"name": "Total", "new_name": "Revenue"})),
            (
                "column.add",
                json!({"table": "Sales", "name": "Twice", "data_type": "int64", "expression": "Sales[Amount] * 2"}),
            ),
        ],
    );
    let theirs = edited(
        "theirs.pbix",
        &[
            (
                "measure.add",
                json!({"table": "Sales", "name": "Half", "expression": "[Total] / 2"}),
            ),
            (
                "visual.add",
                json!({"page": "Overview", "visual_type": "card", "x": 0, "y": 0, "width": 99, "height": 99,
                       "fields": [{"role": "Values", "field": "[Total]"}]}),
            ),
        ],
    );
    let out = at("out.pbix");
    let r = merge([&base, &ours, &theirs], json!({"out": out})).unwrap();
    assert_eq!(
        (&r["kind"], &r["clean"], &r["problems"]),
        (&json!("package"), &json!(true), &json!([])),
        "{r:#}"
    );
    let mut m = Session::new();
    run(&mut m, "file.open", json!({"path": out}));
    let v = run(
        &mut m,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"h\", [Half], \"r\", [Revenue], \"t\", SUM(Sales[Twice]))"}),
    );
    assert_eq!(
        v["results"][0]["rows"][0],
        json!({"[h]": 4.0, "[r]": 8, "[t]": 16}),
        "{v}"
    );
    let card = format!("{:?}", m.report.as_ref().unwrap().pages[0].visuals[0].fields);
    assert!(card.contains("Revenue"), "{card}");
    // or a project
    let folder = at("project");
    merge([&base, &ours, &theirs], json!({"out": folder})).unwrap();
    assert!(pairs::read(&folder).model.measure("Half").is_some());

    // both changed one formula: nothing is written before a side is chosen
    let set = |name: &str, e: &str| {
        edited(
            name,
            &[(
                "measure.set",
                json!({"table": "Sales", "name": "Total", "expression": e}),
            )],
        )
    };
    let (one, two) = (set("one.pbix", "1"), set("two.pbix", "2"));
    let copies = ["O", "A", "B"].map(at);
    for (from, to) in [&base, &one, &two].into_iter().zip(&copies) {
        std::fs::copy(from, to).unwrap();
    }
    let was = std::fs::read(&copies[1]).unwrap();
    let as_git = |more: Value| {
        let mut p = json!({"path": "reports/Shop.pbix", "out": copies[1]});
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        merge([&copies[0], &copies[1], &copies[2]], p).unwrap()
    };
    let r = as_git(json!({}));
    assert_eq!(r["conflicts"].as_array().unwrap().len(), 1, "{r:#}");
    assert!(
        r["not_written"].as_str().unwrap().contains("on_conflict") && r.get("out").is_none(),
        "{r:#}"
    );
    assert_eq!(std::fs::read(&copies[1]).unwrap(), was);
    as_git(json!({"on_conflict": "theirs"}));
    std::fs::copy(&copies[1], at("done.pbix")).unwrap();
    let mut m = Session::new();
    run(&mut m, "file.open", json!({"path": at("done.pbix")}));
    let total = m.model.as_ref().unwrap().measure("Total").unwrap().1;
    assert_eq!(total.expression, "2");

    let project = merge([&folder, &ours, &theirs], json!({})).unwrap_err();
    assert!(project.contains("three packages, or three projects"), "{project}");
}

#[test]
fn a_project_is_written_over_ours_or_in_a_new_folder_only() {
    let dir = TempDir::new("engine-merge-out");
    let [b, o, t] = versions(
        &dir,
        "tmdl",
        |p| add_measure(p, "t-notes", "Count", "1"),
        |p| {
            pairs::table(&mut p.model, "t-notes").unwrap().name = "Remarks".into();
            p.report.pages.remove(2);
        },
    );
    let local = o.join("Shop.Report/.pbi/localSettings.json");
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    std::fs::write(&local, "{}").unwrap();
    let before = listed(&o);
    // tried only: the changes are listed, nothing is written
    let r = merge([&b, &o, &t], json!({})).unwrap();
    assert_eq!(
        (&r["kind"], &r["clean"]),
        (&json!("project"), &json!(true)),
        "{r:#}"
    );
    let change = |f: &str| {
        let list = r["changes"].as_array().unwrap();
        list.iter()
            .find(|c| c["file"].as_str().unwrap().ends_with(f))
            .map(|c| c["change"].clone())
    };
    assert_eq!(change("tables/Notes.tmdl"), Some(json!("removed")));
    assert_eq!(change("tables/Remarks.tmdl"), Some(json!("added")));
    assert_eq!(change("pages/page2/page.json"), Some(json!("removed")));
    assert_eq!(change("tables/Sales.tmdl"), None);
    assert_eq!(listed(&o), before);
    // another project's folder is refused, and left as it is
    let theirs = listed(&t);
    let e = merge([&b, &o, &t], json!({"out": t})).unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(listed(&t), theirs);
    // a new folder, then ours' own, hold the same project; the machine's settings stay
    let out = dir.join("new/folder");
    merge([&b, &o, &t], json!({"out": out})).unwrap();
    merge([&b, &o, &t], json!({"out": o.join("Shop.pbip")})).unwrap();
    assert_eq!(listed(&o), listed(&out));
    assert!(local.is_file());
    assert!(
        !o.join("Shop.Report/definition/pages/page2").exists(),
        "an empty folder is left"
    );
    for f in listed(&out) {
        assert_eq!(
            std::fs::read(o.join(&f)).unwrap(),
            std::fs::read(out.join(&f)).unwrap(),
            "{f}"
        );
    }
}

#[test]
fn files_of_other_kinds_and_other_formats() {
    let dir = TempDir::new("engine-merge-kinds");
    let [b, o, t] = versions(&dir, "tmdl", |_| {}, |_| {});
    for (at, bytes) in [(&b, b"\x00\xff0"), (&o, b"\x00\xff1"), (&t, b"\x00\xff2")] {
        let logo = at.join("Shop.Report/StaticResources/RegisteredResources/logo.png");
        std::fs::create_dir_all(logo.parent().unwrap()).unwrap();
        std::fs::write(&logo, bytes).unwrap();
        std::fs::write(
            at.join("Shop.SemanticModel/diagramLayout.json"),
            format!("{{\"version\": \"1.1.0\", \"scrollPosition\": {}}}", bytes[2]),
        )
        .unwrap();
    }
    let out = dir.join("out");
    let r = merge([&b, &o, &t], json!({"out": out})).unwrap();
    let [c] = r["conflicts"].as_array().unwrap().as_slice() else {
        panic!("the picture alone: {r:#}");
    };
    assert_eq!(
        (&c["property"], &c["ours"]),
        (&json!("file"), &json!("<3 bytes>"))
    );
    let logo = std::fs::read(out.join("Shop.Report/StaticResources/RegisteredResources/logo.png")).unwrap();
    assert_eq!(logo, b"\x00\xff1", "ours");
    // a model kept in two formats, a folder without a project
    let bim = pairs::write(&pairs::base(), &dir.join("bim"), "tmsl");
    let e = merge([&b, &o, &bim], json!({})).unwrap_err();
    assert!(e.contains("TMDL") && e.contains("convert"), "{e}");
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    assert!(
        merge([&b, &o, &empty], json!({}))
            .unwrap_err()
            .starts_with("theirs:")
    );
    assert!(merge([&b, &o, &t], json!({"on_conflict": "mine"})).is_err());
}

#[test]
fn words_added_to_one_language_on_both_sides_merge() {
    let dir = TempDir::new("engine-merge-culture");
    let culture = |name: &str, words: &[&str]| {
        let words: Vec<String> = words
            .iter()
            .map(|w| format!("\t\t\t    \"{w}\": {{\n\t\t\t      \"State\": \"Generated\"\n\t\t\t    }}"))
            .collect();
        let text = format!(
            "cultureInfo en-US\n\n\tlinguisticMetadata =\n\t\t\t{{\n\t\t\t  \"Version\": \"1.0.0\",\n\t\t\t  \
             \"Entities\": {{\n{}\n\t\t\t  }}\n\t\t\t}}\n\t\tcontentType: json\n",
            words.join(",\n")
        );
        let path = dir.join(name);
        std::fs::write(&path, &text).unwrap();
        (path, text)
    };
    let (base, _) = culture("base.tmdl", &["sales"]);
    let (ours, _) = culture("ours.tmdl", &["sales", "store"]);
    let (theirs, _) = culture("theirs.tmdl", &["sales", "budget"]);
    let (_, want) = culture("want.tmdl", &["sales", "budget", "store"]);
    let r = merge([&base, &ours, &theirs], json!({})).unwrap();
    assert_eq!(
        (&r["clean"], r["text"].as_str()),
        (&json!(true), Some(want.as_str()))
    );
}

#[test]
fn a_server_merges_inside_its_workspace_and_does_not_say_where_it_is() {
    let dir = TempDir::new("engine-merge-server");
    let root = dir.join("root");
    versions(
        &root,
        "tmdl",
        |p| add_measure(p, "t-notes", "Count", "1"),
        |p| add_measure(p, "t-notes", "Other", "2"),
    );
    let mut s = Session::server(bicraft_engine::ServerConfig::new(&root).unwrap());
    let mut run = |more: Value| {
        let mut p = json!({"base": "base", "ours": "ours", "theirs": "theirs"});
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute("file.merge", &p)
    };
    let r = run(json!({"out": "merged", "report": "report.json"})).unwrap();
    assert_eq!(
        (&r["clean"], &r["out"], &r["report"]),
        (&json!(true), &json!("merged"), &json!("report.json"))
    );
    assert!(root.join("merged/Shop.pbip").is_file());
    let secret = root.to_string_lossy().into_owned();
    let report = std::fs::read_to_string(root.join("report.json")).unwrap();
    assert!(!report.contains(&*secret), "{report}");
    for bad in [
        json!({"out": "merged"}),
        json!({"theirs": "nothing"}),
        json!({"theirs": "../elsewhere"}),
        json!({"out": dir.join("outside")}),
    ] {
        let e = run(bad.clone()).unwrap_err();
        assert!(!e.contains(&*secret), "{bad}: {e}");
    }
    assert!(!dir.join("outside").exists());
    // a link in a project is not followed
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("base"), root.join("theirs/Shop.Report/link")).unwrap();
        assert!(run(json!({})).unwrap_err().contains("link"));
    }
}

#[test]
fn a_merge_that_does_not_read_is_never_written_over_ours() {
    let dir = TempDir::new("engine-merge-unread");
    // the same name for two pages, each fine on its side
    let page = |folder: &'static str| {
        move |p: &mut Project| {
            let mut new = p.report.pages[0].clone();
            new.name = folder.into();
            p.report.pages.push(new);
        }
    };
    let [b, o, t] = versions(&dir, "tmdl", page("mine"), page("yours"));
    for (at, folder) in [(&o, "mine"), (&t, "yours")] {
        let path = at.join(format!("Shop.Report/definition/pages/{folder}/page.json"));
        let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["name"] = json!("same");
        std::fs::write(&path, v.to_string()).unwrap();
    }
    let before = listed(&o);
    let r = merge([&b, &o, &t], json!({})).unwrap();
    assert_eq!(r["clean"], false);
    assert!(r["problems"].to_string().contains("does not read"), "{r:#}");
    let e = merge([&b, &o, &t], json!({"out": o})).unwrap_err();
    assert!(e.contains("nothing was written over ours"), "{e}");
    assert_eq!(listed(&o), before);
}

#[test]
fn a_legacy_report_still_opens_on_the_page_it_opened_on() {
    let dir = TempDir::new("engine-merge-legacy-page");
    let [b, o, t] = versions(
        &dir,
        "legacy",
        |p| {
            let mut new = p.report.pages[0].clone();
            new.name = "mine".into();
            for (i, v) in new.visuals.iter_mut().enumerate() {
                v.name = format!("mine{i}");
            }
            p.report.pages.push(new);
            p.report.active_page = Some("mine".into());
        },
        |p| {
            p.report.pages.remove(1);
        },
    );
    for (i, at) in [[&b, &o, &t], [&b, &t, &o]].into_iter().enumerate() {
        let out = dir.join(format!("out{i}"));
        let r = merge(at.map(PathBuf::as_path), json!({"out": out})).unwrap();
        assert_eq!(r["clean"], true, "{r:#}");
        let report = pairs::read(&out).report;
        let names: Vec<&str> = report.pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["page0", "page2", "mine"]);
        assert_eq!(report.active_page.as_deref(), Some("mine"));
    }
}

#[test]
fn a_report_one_side_adds_never_replaces_another_projects() {
    let dir = TempDir::new("engine-merge-added-report");
    let [b, o, t] = versions(&dir, "tmdl", |_| {}, |_| {});
    for at in [&b, &o] {
        std::fs::remove_dir_all(at.join("Shop.Report")).unwrap();
    }
    // the folder given holds a report of that name, and no model
    let out = dir.join("out");
    let theirs = out.join("Shop.Report/definition/pages/pages.json");
    std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
    std::fs::write(&theirs, "{}").unwrap();
    let before = listed(&out);
    let e = merge([&b, &o, &t], json!({"out": out})).unwrap_err();
    assert!(
        e.contains("already exists") && e.contains("nothing was written"),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "{}");
    assert_eq!(listed(&out), before);
    // over ours, the report is added
    merge([&b, &o, &t], json!({"out": o})).unwrap();
    assert_eq!(pairs::read(&o).report.pages.len(), 3);
}

/// Another program saves ours while it is merged: its change is in the merge, not under it.
#[test]
fn a_merge_over_ours_waits_for_the_save_of_another_program() {
    let dir = TempDir::new("engine-merge-lock");
    let [b, o, t] = versions(&dir, "tmdl", |_| {}, |p| add_measure(p, "t-notes", "Count", "1"));
    let table = o.join("Shop.SemanticModel/definition/tables/Notes.tmdl");
    let saving = bicraft_env::files::lock(&o, bicraft_env::files::WAIT).unwrap();
    std::thread::scope(|s| {
        let merging = s.spawn(|| merge([&b, &o, &t], json!({"out": o})));
        std::thread::sleep(std::time::Duration::from_millis(500));
        let text =
            std::fs::read_to_string(b.join("Shop.SemanticModel/definition/tables/Notes.tmdl")).unwrap();
        std::fs::write(&table, format!("/// Said by the other program\n{text}")).unwrap();
        drop(saving);
        merging.join().unwrap().unwrap();
    });
    let text = std::fs::read_to_string(&table).unwrap();
    assert!(
        text.contains("Said by the other program") && text.contains("measure Count"),
        "{text}"
    );
}

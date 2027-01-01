//! A file another program changes while it is open here (`file.take_changes`, `take_changes.rs`,
//! docs/dev/several-programs.md): what comes in, what is refused, and what is on the disk at the end.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::*;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A project, a PBIX and a model.bim of one model of two measures; the first two have a page.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut s = Session::new();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("made"), "name": "Shop"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Product,Amount\nA,1\nB,2\n"}),
    );
    for name in ["Mine", "Theirs"] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": "0"}),
        );
    }
    ["Shop.pbip", "Shop.pbix", "Shop.bim"]
        .iter()
        .map(|n| {
            let d = dir.join(n.replace('.', "-"));
            std::fs::create_dir_all(&d).unwrap();
            let p = d.join(n);
            run(&mut s, "file.save_as", json!({"path": p}));
            p
        })
        .collect()
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

fn set(s: &mut Session, name: &str, dax: &str) {
    run(
        s,
        "measure.set",
        json!({"table": "Sales", "name": name, "expression": dax}),
    );
}

/// Another program opens the file, sets a measure and saves.
fn they_set(path: &Path, name: &str, dax: &str) {
    let mut s = open(path);
    set(&mut s, name, dax);
    run(&mut s, "file.save", json!({}));
}

/// The formulas of the measures `Mine` and `Theirs`.
fn both(s: &Session) -> [String; 2] {
    let measures = &s.model.as_ref().unwrap().tables[0].measures;
    ["Mine", "Theirs"].map(|n| {
        let m = measures.iter().find(|m| m.name == n).unwrap();
        m.expression.clone()
    })
}

fn take(s: &mut Session) -> Value {
    run(s, "file.take_changes", json!({}))
}

fn inspect(s: &mut Session) -> Value {
    run(s, "file.inspect", json!({}))
}

#[test]
fn both_sides_changes_are_kept_and_saved() {
    let dir = TempDir::new("take-both");
    for path in files(&dir) {
        let mut s = open(&path);
        // saved once here first: what the file held is told from this session's own save
        set(&mut s, "Mine", "1");
        run(&mut s, "file.save", json!({}));
        assert_eq!(take(&mut s)["changed"], false, "its own save is no change");
        set(&mut s, "Mine", "2");
        they_set(&path, "Theirs", "20");
        assert_eq!(inspect(&mut s)["changed_on_disk"], true);
        let e = s.execute("file.save", &json!({})).unwrap_err();
        assert!(e.contains("file.take_changes"), "{e}");

        let out = take(&mut s);
        assert_eq!((&out["changed"], &out["dirty"]), (&json!(true), &json!(true)));
        assert_eq!(both(&s), ["2", "20"]);
        assert_eq!(inspect(&mut s)["changed_on_disk"], false);
        run(&mut s, "file.save", json!({}));
        assert_eq!(both(&open(&path)), ["2", "20"]);
    }
}

#[test]
fn undo_takes_back_ones_own_edit_and_not_the_other_programs() {
    let dir = TempDir::new("take-undo");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "1");
        they_set(&path, "Theirs", "20");
        take(&mut s);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(both(&s), ["0", "20"]);
        assert!(!s.dirty, "it is the file as the other program left it");
        assert!(s.execute("edit.undo", &json!({})).is_err());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(both(&s), ["1", "20"]);
        // said outright, the other program's too: an unsaved edit like another
        run(&mut s, "edit.undo", json!({"anyone": true, "steps": 2}));
        assert_eq!(both(&s), ["0", "0"]);
        assert!(s.dirty);
    }
}

#[test]
fn without_unsaved_edits_the_file_is_read_again_and_undo_stays() {
    let dir = TempDir::new("take-clean");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "1");
        run(&mut s, "file.save", json!({}));
        they_set(&path, "Theirs", "20");
        assert_eq!(take(&mut s)["changed"], true);
        assert_eq!(both(&s), ["1", "20"]);
        assert!(!s.dirty && !s.report_dirty);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(both(&s), ["0", "20"]);
    }
}

#[test]
fn a_change_of_the_same_thing_is_refused_and_nothing_moves() {
    let dir = TempDir::new("take-clash");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "1");
        they_set(&path, "Mine", "20");
        let e = s.execute("file.take_changes", &json!({})).unwrap_err();
        assert!(
            e.contains("both changed the same thing") && e.contains("Mine"),
            "{e}"
        );
        assert_eq!(both(&s), ["1", "0"]);
        assert!(s.dirty);
        assert_eq!(both(&open(&path)), ["20", "0"]);
        // it is still told, and the save still refused
        assert_eq!(inspect(&mut s)["changed_on_disk"], true);
        s.execute("file.save", &json!({})).unwrap_err();
        // the same change on both sides is no conflict, and nothing is left to save
        they_set(&path, "Mine", "1");
        take(&mut s);
        assert_eq!(both(&s), ["1", "0"]);
        assert!(!s.dirty);
    }
}

#[test]
fn an_edit_of_what_the_other_program_removed_is_refused() {
    let dir = TempDir::new("take-gone");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "[Theirs] + 1");
        let mut other = open(&path);
        run(&mut other, "measure.remove", json!({"name": "Theirs"}));
        run(&mut other, "file.save", json!({}));
        let e = s.execute("file.take_changes", &json!({})).unwrap_err();
        assert!(e.contains("together they would not hold"), "{e}");
        assert_eq!(both(&s), ["[Theirs] + 1", "0"]);
    }
}

/// A synchronising client fetches the same file again, git goes to another branch and back, the system
/// writes files of its own in the folder: nothing to say, nothing to ask.
#[test]
fn a_file_that_holds_what_it_held_asks_nothing() {
    let dir = TempDir::new("take-touched");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "1");
        let touched = match path.extension().unwrap().to_str().unwrap() {
            "pbip" => path.with_file_name("Shop.SemanticModel/definition/model.tmdl"),
            _ => path.clone(),
        };
        let bytes = std::fs::read(&touched).unwrap();
        std::fs::remove_file(&touched).unwrap();
        std::fs::write(&touched, bytes).unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        let f = std::fs::File::options().write(true).open(&touched).unwrap();
        f.set_modified(later).unwrap();
        assert_eq!(take(&mut s)["changed"], false);
        assert_eq!(both(&s), ["1", "0"]);
        run(&mut s, "file.save", json!({}));
        assert_eq!(both(&open(&path)), ["1", "0"]);
    }
    let project = dir.join("Shop-pbip/Shop.pbip");
    let mut s = open(&project);
    set(&mut s, "Mine", "2");
    for name in [".DS_Store", "desktop.ini", ".model.tmdl.swp"] {
        std::fs::write(project.with_file_name("Shop.SemanticModel").join(name), "x").unwrap();
    }
    assert_eq!(inspect(&mut s)["changed_on_disk"], false);
    run(&mut s, "file.save", json!({}));
}

/// Half a file (a client still writing it), git's conflict markers, a file gone (a branch without it):
/// the session keeps what it had, and goes on once the file is whole.
#[test]
fn a_file_that_does_not_read_leaves_the_session_as_it_was() {
    let dir = TempDir::new("take-half");
    for path in files(&dir) {
        let mut s = open(&path);
        set(&mut s, "Mine", "1");
        they_set(&path, "Theirs", "20");
        let part = match path.extension().unwrap().to_str().unwrap() {
            "pbip" => path.with_file_name("Shop.SemanticModel/definition/tables/Sales.tmdl"),
            _ => path.clone(),
        };
        let whole = std::fs::read(&part).unwrap();
        let mut marked = b"<<<<<<< ours\n".to_vec();
        marked.extend(&whole);
        let half = whole[..whole.len() / 2].to_vec();
        // half a TMDL file can be a smaller table, and a ZIP reads after what precedes it
        let bads = match path.extension().unwrap().to_str().unwrap() {
            "pbip" => vec![marked],
            "pbix" => vec![half],
            _ => vec![half, marked],
        };
        for bad in bads {
            std::fs::write(&part, bad).unwrap();
            let e = s.execute("file.take_changes", &json!({})).unwrap_err();
            assert!(e.contains("cannot be read as it is now"), "{e}");
            assert_eq!(both(&s), ["1", "0"]);
            assert!(s.dirty);
        }
        let away = dir.join("away");
        let moved = if part == path {
            path.clone()
        } else {
            path.with_file_name("Shop.SemanticModel")
        };
        std::fs::rename(&moved, &away).unwrap();
        let e = s.execute("file.take_changes", &json!({})).unwrap_err();
        assert!(e.contains("not there any more"), "{e}");
        assert_eq!(both(&s), ["1", "0"]);
        std::fs::rename(&away, &moved).unwrap();
        std::fs::write(&part, whole).unwrap();
        take(&mut s);
        assert_eq!(both(&s), ["1", "20"]);
    }
}

/// The other program changed the report, this session the model, and the other way round.
#[test]
fn the_pages_of_one_and_the_measures_of_the_other_come_together() {
    let dir = TempDir::new("take-pages");
    for path in &files(&dir)[..2] {
        let pages = |s: &Session| s.report.as_ref().unwrap().pages.len();
        let before = pages(&open(path));
        let mut s = open(path);
        set(&mut s, "Mine", "1");
        run(&mut s, "page.add", json!({"display_name": "Here"}));
        let mut other = open(path);
        set(&mut other, "Theirs", "20");
        run(&mut other, "page.add", json!({"display_name": "There"}));
        run(&mut other, "file.save", json!({}));
        take(&mut s);
        run(&mut s, "file.save", json!({}));
        let s = open(path);
        assert_eq!(both(&s), ["1", "20"]);
        assert_eq!(pages(&s), before + 2);
    }
}

/// The rows of a PBIX another program refreshed are those the session reads.
#[test]
fn new_rows_of_a_pbix_come_in() {
    let dir = TempDir::new("take-rows");
    let path = &files(&dir)[1];
    let total = |s: &mut Session| {
        run(
            s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"n\", SUM(Sales[Amount]))"}),
        )["results"][0]["rows"][0]
            .to_string()
    };
    let mut s = open(path);
    let first = total(&mut s);
    set(&mut s, "Mine", "1");
    let mut other = open(path);
    run(
        &mut other,
        "table.set_data",
        json!({"name": "Sales", "csv": "Product,Amount\nA,10\nB,20\n"}),
    );
    run(&mut other, "file.save", json!({}));
    let theirs = total(&mut other);
    assert_ne!(first, theirs);
    take(&mut s);
    assert_eq!(total(&mut s), theirs);
    run(&mut s, "file.save", json!({}));
    let mut s = open(path);
    assert_eq!(total(&mut s), theirs);
    assert_eq!(both(&s), ["1", "0"]);
}

/// The program stops after the changes came in: the edits are offered on the file as it is.
#[test]
fn a_crash_after_it_offers_the_edits_beside_the_other_programs() {
    let dir = TempDir::new("take-crash");
    for path in files(&dir) {
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": path}));
            s
        };
        let mut s = open();
        set(&mut s, "Mine", "1");
        they_set(&path, "Theirs", "20");
        take(&mut s);
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": "After", "expression": "3"}),
        );
        drop(s);
        let mut s = open();
        let list = run(&mut s, "recovery.list", json!({}));
        assert_eq!(list["offers"].as_array().unwrap().len(), 1, "{list}");
        assert_eq!(list["offers"][0]["base"], "same", "{list}");
        run(&mut s, "recovery.apply", json!({}));
        assert_eq!(both(&s), ["1", "20"]);
        assert_eq!(s.model.as_ref().unwrap().tables[0].measures.len(), 3);
        run(&mut s, "recovery.discard", json!({"all": true, "current": true}));
    }
}

/// The query tabs of a project: the other program's come in, unsaved ones stay, both changed is refused.
#[test]
fn the_query_tabs_come_in_or_stay() {
    let dir = TempDir::new("take-tabs");
    let path = &files(&dir)[0];
    let tabs = |s: &mut Session, text: &str| {
        run(
            s,
            "dax.set_queries",
            json!({"tabs": [{"name": "Query 1", "text": text}]}),
        );
    };
    let text = |s: &mut Session| run(s, "dax.queries", json!({}))["tabs"][0]["text"].clone();
    let save = |t: &str| {
        let mut other = open(path);
        tabs(&mut other, t);
        run(&mut other, "file.save", json!({}));
    };
    let mut s = open(path);
    save("EVALUATE {1}");
    assert_eq!(take(&mut s)["changed"], true);
    assert_eq!(text(&mut s), "EVALUATE {1}");
    tabs(&mut s, "EVALUATE {2}");
    they_set(path, "Theirs", "20");
    take(&mut s);
    assert_eq!(text(&mut s), "EVALUATE {2}");
    save("EVALUATE {3}");
    let e = s.execute("file.take_changes", &json!({})).unwrap_err();
    assert!(e.contains("DAX query tabs"), "{e}");
    assert_eq!(text(&mut s), "EVALUATE {2}");
}

#[test]
fn what_it_cannot_do_is_said() {
    let dir = TempDir::new("take-refused");
    let mut s = Session::new();
    assert!(s.execute("file.take_changes", &json!({})).is_err());
    run(&mut s, "model.new", json!({"name": "M"}));
    assert!(s.execute("file.take_changes", &json!({})).is_err());
    let path = &files(&dir)[2];
    let mut s = open(path);
    they_set(path, "Theirs", "20");
    let batch = [("file.take_changes".to_string(), json!({}))];
    assert!(s.batch_atomic(&batch).is_err());
    assert_eq!(both(&s), ["0", "0"]);
    take(&mut s);
    assert_eq!(both(&s), ["0", "20"]);
}

/// The copies a synchronised folder keeps when two machines changed a file: somebody's work, said at each
/// opening, never removed by a save.
#[test]
fn the_copies_of_a_conflict_are_said_and_kept() {
    let dir = TempDir::new("take-copies");
    let path = &files(&dir)[0];
    let pages = path.with_file_name("Shop.Report").join("definition/pages");
    let model = path.with_file_name("Shop.SemanticModel").join("definition");
    let page = std::fs::read_dir(&pages)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_dir())
        .unwrap();
    assert!(
        run(&mut open(path), "file.open", json!({"path": path}))
            .get("warnings")
            .is_none()
    );
    let mut s = open(path);
    let copies = [
        page.join("page-LAPTOP.json"),
        pages.join("pages (Ana's conflicted copy 2026-12-24).json"),
    ];
    std::fs::copy(page.join("page.json"), &copies[0]).unwrap();
    std::fs::copy(pages.join("pages.json"), &copies[1]).unwrap();
    // in the session that has the project open, and at the next opening
    take(&mut s);
    let said = s.import_notes.as_ref().unwrap()["notes"][0].clone();
    assert_eq!(said["kind"], "conflict_copies");
    let out = run(&mut s, "file.open", json!({"path": path}));
    let warnings = out["warnings"].to_string();
    assert!(
        warnings.contains("page-LAPTOP.json") && warnings.contains("Ana's conflicted copy"),
        "{warnings}"
    );
    run(&mut s, "page.add", json!({"display_name": "Here"}));
    run(&mut s, "file.save", json!({}));
    assert!(copies.iter().all(|c| c.exists()));
    copies.iter().for_each(|c| std::fs::remove_file(c).unwrap());

    // a table's: the model does not read, and the message names both files
    std::fs::copy(
        model.join("tables/Sales.tmdl"),
        model.join("tables/Sales-LAPTOP.tmdl"),
    )
    .unwrap();
    let e = s.execute("file.take_changes", &json!({})).unwrap_err();
    assert!(
        e.contains("tables/Sales.tmdl") && e.contains("tables/Sales-LAPTOP.tmdl"),
        "{e}"
    );
    assert_eq!(both(&s), ["0", "0"]);
}

/// Another program refreshes a project: its rows are in `.pbi`, which is no part of the project, so nothing
/// stands in the way of a save, and the session reads them.
#[test]
fn the_rows_of_a_project_refreshed_elsewhere_come_in() {
    let dir = TempDir::new("take-refresh");
    let csv = dir.join("d.csv");
    std::fs::write(&csv, "A\n1\n").unwrap();
    let mut s = Session::new();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.join("p"), "name": "Shop"}),
    );
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\")), P = Table.PromoteHeaders(S), \
         T = Table.TransformColumnTypes(P, {{{{\"A\", Int64.Type}}}}) in T",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": m, "data_root": dir.path()}),
    );
    run(&mut s, "file.save", json!({}));
    let path = dir.join("p/Shop.pbip");
    let open = || {
        let mut s = Session::new();
        run(
            &mut s,
            "file.open",
            json!({"path": path, "data_root": dir.path()}),
        );
        s
    };
    let total = |s: &mut Session| {
        let query = "EVALUATE ROW(\"n\", SUM(T[A]))";
        run(s, "dax.evaluate", json!({"query": query}))["results"][0]["rows"][0]["[n]"].clone()
    };
    let mut here = open();
    run(&mut here, "model.refresh", json!({}));
    assert_eq!(total(&mut here), 1);
    let own = take(&mut here);
    assert_eq!(own["changed"], false, "its own refresh is no change");
    let roots = watch::watch_roots(&path, &here);
    let before = watch::fingerprint(&roots);
    std::fs::write(&csv, "A\n10\n20\n").unwrap();
    run(&mut open(), "model.refresh", json!({}));
    assert_ne!(watch::fingerprint(&roots), before, "a window notices it");
    assert_eq!(take(&mut here)["changed"], true);
    assert_eq!(total(&mut here), 30);
    assert_eq!(take(&mut here)["changed"], false);
}

/// Each side's new name alone is sound; together they are what no edit may make: two names a formula
/// cannot tell apart, a measure of the report hidden by one of the model, a table and a shared query of
/// one name.
#[test]
fn names_that_cannot_stand_together_are_refused() {
    let dir = TempDir::new("take-twins");
    let add = |s: &mut Session, id: &str, p: Value| {
        run(s, id, p);
    };
    let measure = |n: &str| json!({"table": "Sales", "name": n, "expression": "1"});
    let shared = json!({"name": "Region", "expression": "#table({\"A\"}, {{1}})"});
    let table = json!({"name": "Region", "csv": "A\n1\n"});
    for (mine, theirs, said) in [
        (
            ("measure.add", measure("\u{c9}t\u{e9}")),
            ("measure.add", measure("\u{e9}t\u{c9}")),
            "\u{e9}t\u{c9}",
        ),
        (
            ("measure.add", measure("Margin")),
            ("report_measure.add", measure("Margin")),
            "Margin",
        ),
        (
            ("report_measure.add", measure("Margin")),
            ("measure.add", measure("Margin")),
            "Margin",
        ),
        (
            ("table.import", table.clone()),
            ("expression.add", shared.clone()),
            "Region",
        ),
    ] {
        let path = files(&dir).remove(0);
        let mut s = open(&path);
        add(&mut s, mine.0, mine.1);
        let mut other = open(&path);
        add(&mut other, theirs.0, theirs.1);
        run(&mut other, "file.save", json!({}));
        let before = s.model.clone();
        let e = s.execute("file.take_changes", &json!({})).unwrap_err();
        assert!(
            e.contains("together they would not hold") && e.contains(said),
            "{e}"
        );
        assert_eq!(s.model, before);
        std::fs::remove_dir_all(dir.path()).unwrap();
        std::fs::create_dir_all(dir.path()).unwrap();
    }
}

/// G684: whose version stays is said thing by thing, by the places the refusal names; the rest comes together.
#[test]
fn what_both_changed_is_chosen_thing_by_thing() {
    let dir = TempDir::new("take-choose");
    for path in files(&dir) {
        let mut s = open(&path);
        for name in ["One", "Two", "Three"] {
            run(
                &mut s,
                "measure.add",
                json!({"table": "Sales", "name": name, "expression": "0"}),
            );
        }
        run(&mut s, "file.save", json!({}));
        let change = |s: &mut Session, to: &str| {
            for name in ["One", "Two"] {
                run(s, "measure.set", json!({"name": name, "expression": to}));
            }
        };
        let mut theirs = open(&path);
        change(&mut theirs, "20");
        // one side removes what the other changes
        run(&mut theirs, "measure.remove", json!({"name": "Three"}));
        run(
            &mut theirs,
            "measure.add",
            json!({"table": "Sales", "name": "Four", "expression": "5"}),
        );
        run(&mut theirs, "file.save", json!({}));
        change(&mut s, "10");
        run(
            &mut s,
            "measure.set",
            json!({"name": "Three", "expression": "10"}),
        );
        let formulas = |s: &Session| {
            let all = s.model.iter().flat_map(|m| &m.tables).flat_map(|t| &t.measures);
            let of: std::collections::BTreeMap<_, _> =
                all.map(|m| (m.name.clone(), m.expression.clone())).collect();
            ["One", "Two", "Three", "Four"].map(|n| of.get(n).cloned().unwrap_or_default())
        };
        let why = s.execute("file.take_changes", &json!({})).unwrap_err();
        let (one, two, three) = (
            "tables[Sales].measures[One].expression",
            "tables[Sales].measures[Two].expression",
            "tables[Sales].measures[Three]",
        );
        assert!([one, two, three].iter().all(|p| why.contains(p)), "{why}");
        // what is not named is refused still, and nothing moves
        let part = json!({"keep": {one: "mine", three: "theirs"}});
        let why = s.execute("file.take_changes", &part).unwrap_err();
        assert!(why.contains(two) && !why.contains(one), "{why}");
        assert_eq!(formulas(&s), ["10", "10", "10", ""]);
        assert!(s.execute("file.take_changes", &json!({"keep": "both"})).is_err());

        let all = json!({"keep": {one: "mine", two: "theirs", three: "theirs"}});
        run(&mut s, "file.take_changes", all);
        assert_eq!(formulas(&s), ["10", "20", "", "5"]);
        run(&mut s, "file.save", json!({}));
        assert_eq!(formulas(&open(&path)), ["10", "20", "", "5"]);
    }
}

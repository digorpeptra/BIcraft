//! A save against what happened on the disk meanwhile: another program's save, a synchronising
//! client, a folder that takes no file, a save cut short (`disk.rs`, `bicraft_env::changes`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::*;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A project, a PBIX and a model.bim of one model.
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
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "0"}),
    );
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

fn set(s: &mut Session, dax: &str) {
    run(
        s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": dax}),
    );
}

fn total(s: &Session) -> String {
    s.model.as_ref().unwrap().tables[0].measures[0].expression.clone()
}

#[test]
fn a_save_over_another_programs_save_is_refused() {
    let dir = TempDir::new("disk-conflict");
    for path in files(&dir) {
        let (mut mine, mut theirs) = (open(&path), open(&path));
        set(&mut theirs, "20");
        run(&mut theirs, "file.save", json!({}));
        set(&mut mine, "1");
        let e = mine.execute("file.save", &json!({})).unwrap_err();
        assert!(
            e.contains("changed on the disk") && e.contains("overwrite"),
            "{e}"
        );
        assert_eq!(total(&open(&path)), "20");
        // the edits are still there, and are written when the user says so
        assert!(mine.dirty);
        run(&mut mine, "file.save", json!({"overwrite": true}));
        assert_eq!(total(&open(&path)), "1");
        // its own saves are no change of another program
        set(&mut mine, "2");
        run(&mut mine, "file.save", json!({}));
        run(&mut mine, "file.save", json!({}));
        assert_eq!(total(&open(&path)), "2");
    }
}

#[test]
fn a_refresh_over_another_programs_save_is_refused() {
    let dir = TempDir::new("disk-refresh");
    let path = &files(&dir)[1];
    let (mut mine, mut theirs) = (open(path), open(path));
    set(&mut theirs, "20");
    run(&mut theirs, "file.save", json!({}));
    let e = mine.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("changed on the disk"), "{e}");
    assert_eq!(total(&open(path)), "20");
    run(&mut theirs, "model.refresh", json!({}));
    set(&mut theirs, "21");
    run(&mut theirs, "file.save", json!({}));
}

#[test]
fn a_file_moved_away_is_written_again_and_a_project_is_not_half_made() {
    let dir = TempDir::new("disk-gone");
    let all = files(&dir);
    for path in &all[1..] {
        let mut s = open(path);
        set(&mut s, "3");
        std::fs::rename(path, path.with_extension("moved")).unwrap();
        let out = run(&mut s, "file.save", json!({}));
        assert!(out["warnings"].to_string().contains("written again"), "{out}");
        assert_eq!(total(&open(path)), "3");
    }
    let project = all[0].parent().unwrap();
    let mut s = open(&all[0]);
    set(&mut s, "3");
    std::fs::rename(project, dir.join("elsewhere")).unwrap();
    let e = s.execute("file.save", &json!({})).unwrap_err();
    assert!(e.contains("not there any more") && s.dirty, "{e}");
    assert!(!project.exists());
}

#[test]
fn opening_a_file_removes_what_a_stopped_save_left() {
    let dir = TempDir::new("disk-left");
    let all = files(&dir);
    for path in &all[1..] {
        let name = path.file_name().unwrap().to_str().unwrap();
        let tmp = path.with_file_name(format!("{name}.bicraft-tmp"));
        std::fs::write(&tmp, "half").unwrap();
        open(path);
        assert!(!tmp.exists());
    }
    // of a refresh, in the project
    let pbi = all[0].with_file_name("Shop.SemanticModel").join(".pbi");
    std::fs::create_dir_all(&pbi).unwrap();
    let data = pbi.join("bicraft-data.bin.bicraft-tmp");
    std::fs::write(&data, "half").unwrap();
    open(&all[0]);
    assert!(!data.exists());
    let staging = all[0].with_file_name(".bicraft-save");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("new-0"), "half").unwrap();
    let mut s = Session::new();
    let out = run(&mut s, "file.open", json!({"path": all[0]}));
    assert!(out["warnings"].to_string().contains("interrupted"), "{out}");
    assert!(!staging.exists());
    let out = run(&mut s, "file.open", json!({"path": all[0]}));
    assert!(out.get("warnings").is_none(), "{out}");
}

/// The report cannot be written: nothing of the model is, and no edit is counted as saved.
#[test]
fn a_project_save_that_fails_changes_no_file() {
    let dir = TempDir::new("disk-fails");
    let path = &files(&dir)[0];
    let mut s = open(path);
    set(&mut s, "9");
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let name = s.report.as_ref().unwrap().pages.last().unwrap().name.clone();
    let pages = path.with_file_name("Shop.Report").join("definition/pages");
    // a file where the page's folder goes, there before the project was opened again
    std::fs::write(pages.join(&name), "in the way").unwrap();
    let e = s.execute("file.save", &json!({"overwrite": true})).unwrap_err();
    assert!(e.contains("nothing was saved"), "{e}");
    assert!(s.dirty && s.report_dirty);
    assert_eq!(total(&open(path)), "0");
    std::fs::remove_file(pages.join(&name)).unwrap();
    run(&mut s, "file.save", json!({}));
    assert_eq!(total(&open(path)), "9");
}

/// The process stopped between the save and the end of its journal: the file has the edits.
#[test]
fn edits_that_reached_the_file_are_not_offered_again() {
    let dir = TempDir::new("disk-journal");
    for path in files(&dir) {
        let cfg = RecoveryConfig::new(dir.join("recovery"));
        let open = || {
            let mut s = Session::new();
            s.set_recovery(Some(cfg.clone()));
            run(&mut s, "file.open", json!({"path": path}));
            s
        };
        let offers = |s: &mut Session| {
            run(s, "recovery.list", json!({}))["offers"]
                .as_array()
                .unwrap()
                .clone()
        };
        let mut s = open();
        set(&mut s, "7");
        // Windows reads a journal only once its session let go of it
        drop(s);
        // the journal as it is while the file is being replaced
        let find = || {
            std::fs::read_dir(&cfg.dir)
                .unwrap()
                .map(|e| e.unwrap().path())
                .find(|p| p.extension().is_some_and(|x| x == "jsonl"))
        };
        let journal = find().unwrap();
        let kept = std::fs::read(&journal).unwrap();
        let mut s = open();
        run(&mut s, "recovery.apply", json!({}));
        run(&mut s, "file.save", json!({}));
        drop(s);
        // without the note of the save they are offered, and made again they change nothing
        std::fs::write(&journal, &kept).unwrap();
        let mut s = open();
        assert_eq!(offers(&mut s)[0]["base"], "changed");
        run(&mut s, "recovery.apply", json!({}));
        assert_eq!(total(&s), "7");
        run(&mut s, "recovery.discard", json!({"current": true}));
        drop(s);
        std::fs::write(&journal, &kept).unwrap();
        std::fs::remove_file(&journal).unwrap();

        let mut s = open();
        set(&mut s, "8");
        let journal = find().unwrap();
        // a link keeps the journal the save removes
        let copy = dir.join("kept.jsonl");
        std::fs::hard_link(&journal, &copy).unwrap();
        run(&mut s, "file.save", json!({}));
        drop(s);
        std::fs::rename(&copy, &journal).unwrap();
        assert!(std::fs::read_to_string(&journal).unwrap().contains("\"saving\""));
        assert_eq!(offers(&mut open()), Vec::<Value>::new());
        assert!(!journal.exists());
    }
}

/// The window re-reads a file another program changed, over unsaved edits: they are offered back
/// whole, though their lines no longer replay onto the file.
#[test]
fn edits_over_a_file_changed_meanwhile_can_be_recovered() {
    let dir = TempDir::new("disk-reread");
    for path in files(&dir) {
        let mut s = Session::new();
        s.set_recovery(Some(RecoveryConfig::new(dir.join("recovery"))));
        run(&mut s, "file.open", json!({"path": path}));
        set(&mut s, "44");
        let mut theirs = open(&path);
        set(&mut theirs, "20");
        run(&mut theirs, "file.save", json!({}));
        run(&mut s, "file.open", json!({"path": path}));
        assert_eq!(total(&s), "20");
        let list = run(&mut s, "recovery.list", json!({}));
        assert_eq!(list["offers"][0]["recoverable"], true, "{list}");
        run(&mut s, "recovery.apply", json!({}));
        assert_eq!(total(&s), "44");
        run(&mut s, "file.save", json!({}));
        assert_eq!(total(&open(&path)), "44");
    }
}

/// A refresh writes the PBIX: the edits after it are made on that file, and replay onto it.
#[test]
fn edits_after_a_refresh_can_be_recovered() {
    let dir = TempDir::new("disk-refreshed");
    let path = &files(&dir)[1];
    let open = || {
        let mut s = Session::new();
        s.set_recovery(Some(RecoveryConfig::new(dir.join("recovery"))));
        run(&mut s, "file.open", json!({"path": path}));
        s
    };
    let mut s = open();
    run(&mut s, "model.refresh", json!({}));
    set(&mut s, "44");
    drop(s);
    let mut s = open();
    run(&mut s, "recovery.apply", json!({}));
    assert_eq!(total(&s), "44");
}

/// A server reads a file by its real path, the window by the one the user gave (a link, a short
/// Windows name): both find the edits the other left.
#[test]
fn edits_are_offered_whatever_path_the_file_is_opened_by() {
    let dir = TempDir::new("disk-spelling");
    for path in files(&dir) {
        let real = path.canonicalize().unwrap();
        #[cfg(unix)]
        let path = {
            let link = dir.join("link");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(path.parent().unwrap(), &link).unwrap();
            link.join(path.file_name().unwrap())
        };
        let open = |p: &Path| {
            let mut s = Session::new();
            s.set_recovery(Some(RecoveryConfig::new(dir.join("recovery"))));
            run(&mut s, "file.open", json!({"path": p}));
            s
        };
        for (left, found) in [(&real, &path), (&path, &real)] {
            let mut s = open(left);
            set(&mut s, "7");
            drop(s);
            let mut s = open(found);
            run(&mut s, "recovery.apply", json!({}));
            assert_eq!(total(&s), "7");
        }
    }
}

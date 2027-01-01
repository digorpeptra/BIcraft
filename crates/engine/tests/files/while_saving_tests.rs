//! A project read or saved here at the very moment another program saves it, or takes a folder of it away: the
//! other's work comes at a named step of this session's (`bicraft_env::pause`). Another BIcraft waits for its
//! turn; what does not wait for one (Git, Power BI Desktop) is read again, or told at the save.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::*;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

/// The table that is not `Kept`.
fn renamed(model: &bicraft_model::SemanticModel) -> String {
    let mut names = model.tables.iter().map(|t| t.name.clone());
    names.find(|n| n != "Kept").unwrap()
}

/// One edit of each part a project keeps, which removes the files of the edit before it.
fn edit(s: &mut Session, to: &str) {
    let table = renamed(s.model.as_ref().unwrap());
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(s, "table.rename", json!({"name": table, "new_name": to}));
    run(s, "page.add", json!({"display_name": to}));
    run(s, "page.remove", json!({"page": page}));
    let tabs = json!({"tabs": [{"name": to, "text": "EVALUATE {1}"}]});
    run(s, "dax.set_queries", tabs);
}

/// What [`edit`] left: the table, the page and the query tab, all of one edit.
fn edited(s: &mut Session) -> String {
    let tabs = run(s, "dax.queries", json!({}));
    let model = s.model.as_ref().unwrap_or_else(|| panic!("{:?}", s.model_error));
    let report = s
        .report
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", s.report_error));
    let is = [
        renamed(model),
        report.pages[0].display_name.clone(),
        tabs["tabs"][0]["name"].as_str().unwrap_or_default().to_string(),
    ];
    assert!(is.iter().all(|x| *x == is[0]), "two saves in one: {is:?}");
    is[0].clone()
}

/// `dir/Shop.pbip`, edited to `a`.
fn project(dir: &Path) -> PathBuf {
    let mut s = Session::new();
    run(&mut s, "project.new", json!({"dir": dir, "name": "Shop"}));
    for name in ["T", "Kept"] {
        run(&mut s, "table.import", json!({"name": name, "csv": "K,V\na,1\n"}));
    }
    edit(&mut s, "a");
    run(&mut s, "file.save", json!({}));
    dir.join("Shop.pbip")
}

/// When this thread comes to `at`, `work` begins on another; this one goes on once it is done, or after a
/// while when it waits for this one. What it answers comes at the end.
fn meanwhile<T: Send + 'static>(at: &'static str, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, answer) = channel();
    bicraft_env::pause::then(at, move || {
        let (done, wait) = channel();
        std::thread::spawn(move || {
            let made = work();
            let _ = done.send(());
            let _ = tx.send(made);
        });
        let _ = wait.recv_timeout(Duration::from_millis(1500));
    });
    answer
}

/// What the other program answered; it is an error that this thread never came to the step.
fn answered<T>(from: &Receiver<T>) -> T {
    from.recv_timeout(Duration::from_secs(60)).unwrap()
}

const SAVING: [&str; 2] = [
    "a folder is listed, to be compared",
    "a folder is listed, to be replaced",
];

#[test]
fn of_two_saves_at_once_one_is_kept_and_the_other_told() {
    for at in SAVING {
        let dir = TempDir::new("while-saves");
        let path = project(&dir);
        let (mut mine, mut theirs) = (open(&path), open(&path));
        edit(&mut mine, "mine");
        edit(&mut theirs, "theirs");
        let other = meanwhile(at, move || theirs.execute("file.save", &json!({})).map(|_| ()));
        let here = mine.execute("file.save", &json!({})).map(|_| ());
        let there = answered(&other);
        let kept = edited(&mut open(&path));
        let told = match (&here, &there) {
            (Ok(()), Err(told)) if kept == "mine" => told,
            (Err(told), Ok(())) if kept == "theirs" => told,
            _ => panic!("{at}: {here:?} {there:?}, kept {kept}"),
        };
        assert!(told.contains("changed on the disk"), "{at}: {told}");
    }
}

/// Removes the folders of the pages as a program that waits for nobody.
fn take_pages_away(path: &Path) {
    let pages = path.with_file_name("Shop.Report").join("definition/pages");
    for e in std::fs::read_dir(pages).unwrap().flatten() {
        if e.path().is_dir() {
            std::fs::remove_dir_all(e.path()).unwrap();
        }
    }
}

#[test]
fn a_save_is_told_of_the_folder_another_program_takes_away() {
    for at in SAVING {
        let dir = TempDir::new("while-away");
        let path = project(&dir);
        let mut s = open(&path);
        edit(&mut s, "mine");
        let theirs = path.clone();
        let other = meanwhile(at, move || take_pages_away(&theirs));
        let told = s.execute("file.save", &json!({})).unwrap_err();
        answered(&other);
        assert!(told.contains("changed on the disk"), "{at}: {told}");
        assert_eq!(edited(&mut s), "mine", "{at}: the edits stay");
    }
}

const OPENING: [&str; 3] = [
    "the project is found, to be read",
    "the pages are listed, to be read",
    "the model and the report are read",
];

#[test]
fn a_project_saved_while_it_is_opened_is_one_save_whole() {
    for at in OPENING {
        let dir = TempDir::new("while-opens");
        let path = project(&dir);
        let mut theirs = open(&path);
        edit(&mut theirs, "theirs");
        let other = meanwhile(at, move || run(&mut theirs, "file.save", json!({})));
        let mut s = open(&path);
        answered(&other);
        let read = edited(&mut s);
        assert!(["a", "theirs"].contains(&read.as_str()), "{at}: {read}");
    }
}

#[test]
fn a_project_converted_while_it_is_opened_is_read() {
    let dir = TempDir::new("while-converted");
    let path = project(&dir);
    let report = path.with_file_name("Shop.Report");
    std::fs::remove_dir_all(report.join("definition")).unwrap();
    std::fs::write(report.join("report.json"), r#"{"sections": []}"#).unwrap();
    let definition =
        r#"{"version": "1.0", "datasetReference": {"byPath": {"path": "../Shop.SemanticModel"}}}"#;
    std::fs::write(report.join("definition.pbir"), definition).unwrap();
    let mut theirs = open(&path);
    run(&mut theirs, "page.add", json!({"display_name": "theirs"}));
    let other = meanwhile(OPENING[0], move || run(&mut theirs, "file.save", json!({})));
    let s = open(&path);
    answered(&other);
    assert_eq!(s.report_error, None);
}

#[test]
fn a_project_whose_folder_goes_while_it_is_opened_is_read_again() {
    let dir = TempDir::new("while-goes");
    let path = project(&dir);
    let theirs = path.clone();
    let other = meanwhile(OPENING[1], move || take_pages_away(&theirs));
    let s = open(&path);
    answered(&other);
    assert_eq!(s.report_error, None);
    assert!(s.report.unwrap().pages.is_empty());
}

/// Writes the files of the project of `from` over those of `to`, as a program that waits for nobody.
fn written_over(from: &Path, to: &Path) {
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (theirs, ours) = (e.path(), to.join(e.file_name()));
        if theirs.is_dir() {
            std::fs::create_dir_all(&ours).unwrap();
            written_over(&theirs, &ours);
        } else {
            std::fs::copy(theirs, ours).unwrap();
        }
    }
    for e in std::fs::read_dir(to).unwrap().flatten() {
        match e.path() {
            kept if from.join(e.file_name()).exists() => drop(kept),
            gone if gone.is_dir() => std::fs::remove_dir_all(gone).unwrap(),
            gone => std::fs::remove_file(gone).unwrap(),
        }
    }
}

/// The model was read, the report was not yet: the two are never of two saves.
#[test]
fn a_project_written_over_between_its_model_and_its_report_is_read_again() {
    let (dir, other_dir) = (TempDir::new("while-over"), TempDir::new("while-over-theirs"));
    let (path, theirs) = (project(&dir), project(&other_dir));
    let mut s = open(&theirs);
    edit(&mut s, "theirs");
    run(&mut s, "file.save", json!({}));
    let (from, to) = (theirs, path.clone());
    let other = meanwhile(OPENING[1], move || {
        written_over(from.parent().unwrap(), to.parent().unwrap())
    });
    let mut s = open(&path);
    answered(&other);
    assert_eq!(edited(&mut s), "theirs");
}

/// What is read beside unsaved edits (`file.take_changes`) is one save whole too, and the edits stay.
#[test]
fn changes_taken_while_a_third_program_saves_are_whole() {
    for at in [SAVING[0]].iter().chain(&OPENING) {
        let dir = TempDir::new("while-takes");
        let path = project(&dir);
        let mut mine = open(&path);
        let add = json!({"table": "Kept", "name": "Mine", "expression": "1"});
        run(&mut mine, "measure.add", add);
        let mut theirs = open(&path);
        edit(&mut theirs, "b");
        run(&mut theirs, "file.save", json!({}));
        edit(&mut theirs, "c");
        let other = meanwhile(at, move || run(&mut theirs, "file.save", json!({})));
        run(&mut mine, "file.take_changes", json!({}));
        answered(&other);
        let read = edited(&mut mine);
        assert!(["b", "c"].contains(&read.as_str()), "{at}: {read}");
        let mut tables = mine.model.iter().flat_map(|m| &m.tables);
        assert!(
            tables.any(|t| t.measures.iter().any(|m| m.name == "Mine")),
            "{at}"
        );
    }
}

//! The window and another program on one file (docs/dev/several-programs.md): the other one saves, removes or
//! half-writes the file while the window has unsaved edits, and what each has at the end.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{Temp, open, ready, value, wait};
use crate::App;

/// Another program sets a measure of the project and saves.
fn they_set(path: &Path, name: &str, dax: &str) {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let tables = &s.model.as_ref().unwrap().tables;
    let id = if tables.iter().flat_map(|t| &t.measures).any(|m| m.name == name) {
        "measure.set"
    } else {
        "measure.add"
    };
    s.execute(id, &json!({"table": "Sales", "name": name, "expression": dax}))
        .unwrap();
    s.execute("file.save", &json!({})).unwrap();
}

fn on_disk(path: &Path) -> String {
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let measures = &s.model.as_ref().unwrap().tables[0].measures;
    let mut all: Vec<String> = measures
        .iter()
        .map(|m| format!("{}={}", m.name, m.expression))
        .collect();
    all.sort();
    all.join(" ")
}

/// The window's own command, answered.
fn act(h: &mut Harness<'_, App>, id: &'static str, params: Value) {
    let before = h.state().answers;
    h.state_mut().run(
        bicraft_ui::actions::Call { id, params },
        bicraft_ui::app::Then::Nothing,
    );
    wait(h, id, |a| a.answers > before && ready(a));
}

fn shown(app: &App, text: &str) -> bool {
    app.loaded
        .as_ref()
        .is_some_and(|l| l.snap["model"].to_string().contains(text))
}

const TITLE: &str = "The file was changed by another program";

#[test]
fn changes_of_another_program_come_in_beside_the_unsaved_ones() {
    let dir = Temp::new("other-both");
    let (mut h, n, path) = open(dir.path(), (1000.0, 700.0));
    act(
        &mut h,
        "measure.add",
        json!({"table": "Sales", "name": "Mine", "expression": "1"}),
    );
    they_set(&path, "Total", "SUM(Sales[Amount]) * 2");
    wait(&mut h, "their change", |a| value(a, &n.card) == 350.0 && ready(a));
    assert!(shown(h.state(), "\"Mine\""), "the window's edit went");
    wait(&mut h, "what the window says", |a| {
        a.status.contains("beside your unsaved ones")
    });
    // nothing was asked
    assert!(h.query_by_label(TITLE).is_none());
    act(&mut h, "file.save", json!({}));
    assert_eq!(h.state().error, None);
    assert_eq!(on_disk(&path), "Mine=1 Total=SUM(Sales[Amount]) * 2");
}

#[test]
fn both_changed_the_same_measure_and_the_window_asks() {
    let dir = Temp::new("other-clash");
    let (mut h, n, path) = open(dir.path(), (1000.0, 700.0));
    act(&mut h, "measure.set", json!({"name": "Total", "expression": "7"}));
    they_set(&path, "Total", "9");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.query_by_label(TITLE).is_none() {
        assert!(std::time::Instant::now() < end, "the window never asked");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.get_by_label_contains("both changed the same thing");
    assert_eq!(value(h.state(), &n.card), 7.0);
    assert_eq!(on_disk(&path), "Total=9");
    // later: a save is still refused, and asks again
    h.get_by_label("Later").click();
    h.step();
    h.step();
    assert!(h.query_by_label(TITLE).is_none());
    act(&mut h, "file.save", json!({}));
    assert_eq!(on_disk(&path), "Total=9");
    h.get_by_label("Bring in its changes");
    let before = h.state().answers;
    h.get_by_label("Write over the file").click();
    wait(&mut h, "the save", |a| a.answers > before);
    assert_eq!(on_disk(&path), "Total=7");
    assert_eq!(h.state().error, None);
}

/// G684: one version is kept of what both changed, and the rest of the other program's comes in.
#[test]
fn whose_version_stays_is_chosen_in_the_window() {
    for (button, kept) in [("Keep mine", "7"), ("Take theirs", "9")] {
        let dir = Temp::new("other-choose");
        let (mut h, _, path) = open(dir.path(), (1000.0, 700.0));
        act(&mut h, "measure.set", json!({"name": "Total", "expression": "7"}));
        let mut theirs = Session::new();
        for (id, p) in [
            ("file.open", json!({"path": path})),
            ("measure.set", json!({"name": "Total", "expression": "9"})),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Also", "expression": "1"}),
            ),
            ("file.save", json!({})),
        ] {
            theirs.execute(id, &p).unwrap();
        }
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.query_by_label(TITLE).is_none() {
            assert!(std::time::Instant::now() < end, "the window never asked");
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let before = h.state().answers;
        h.get_by_label(button).click();
        wait(&mut h, "the choice", |a| a.answers > before);
        assert_eq!(h.state().error, None);
        act(&mut h, "file.save", json!({}));
        assert_eq!(on_disk(&path), format!("Also=1 Total={kept}"));
    }
}

/// A client still writes the file, or git left its conflict markers in it: the window says so, keeps what
/// it shows, and goes on by itself once the file reads.
#[test]
fn a_file_that_does_not_read_for_a_moment_costs_nothing() {
    let dir = Temp::new("other-half");
    let (mut h, n, path) = open(dir.path(), (1000.0, 700.0));
    act(
        &mut h,
        "measure.add",
        json!({"table": "Sales", "name": "Mine", "expression": "1"}),
    );
    they_set(&path, "Total", "SUM(Sales[Amount]) * 2");
    let table = path.with_file_name("shop.SemanticModel/definition/tables/Sales.tmdl");
    let whole = std::fs::read(&table).unwrap();
    // as long as the whole one, and of the same time: only trying again finds it
    let mut bad = whole.clone();
    bad.iter_mut().take(8).for_each(|b| *b = b'<');
    let at = std::time::SystemTime::now();
    let write = |bytes: &[u8]| {
        std::fs::write(&table, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(&table).unwrap();
        f.set_modified(at).unwrap();
    };
    write(&bad);
    wait(&mut h, "the error", |a| {
        a.error
            .as_deref()
            .is_some_and(|e| e.contains("cannot be read as it is now"))
    });
    assert!(shown(h.state(), "\"Mine\"") && value(h.state(), &n.card) == 175.0);
    write(&whole);
    wait(&mut h, "their change", |a| value(a, &n.card) == 350.0 && ready(a));
    assert!(shown(h.state(), "\"Mine\""));
    assert_eq!(h.state().error, None);
}

/// Git goes to a branch without the project, then to one where it is another.
#[test]
fn a_checkout_takes_the_project_away_and_brings_another() {
    let dir = Temp::new("other-checkout");
    let (mut h, n, path) = open(dir.path(), (1000.0, 700.0));
    act(
        &mut h,
        "measure.add",
        json!({"table": "Sales", "name": "Mine", "expression": "1"}),
    );
    they_set(&path, "Total", "SUM(Sales[Amount]) * 2");
    let model = path.with_file_name("shop.SemanticModel");
    let away = dir.path().join("away");
    std::fs::rename(&model, &away).unwrap();
    wait(&mut h, "the error", |a| a.error.is_some());
    assert!(shown(h.state(), "\"Mine\""), "the window lost its model");
    std::fs::rename(&away, &model).unwrap();
    wait(&mut h, "their change", |a| value(a, &n.card) == 350.0 && ready(a));
    assert!(shown(h.state(), "\"Mine\""));
    assert_eq!(h.state().error, None);
}

/// Two windows on one project, each with an edit, saved one after the other.
#[test]
fn two_windows_end_with_both_edits() {
    let dir = Temp::new("other-windows");
    let (mut a, _, path) = open(dir.path(), (1000.0, 700.0));
    let mut app = crate::app("en-US", None).with_sync_render();
    app.open_path(&path);
    let mut b = super::harness(app, (1000.0, 700.0));
    wait(&mut b, "the second window", ready);
    for (h, name) in [(&mut a, "First"), (&mut b, "Second")] {
        act(
            h,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": "1"}),
        );
    }
    act(&mut a, "file.save", json!({}));
    wait(&mut b, "the first window's edit", |b| shown(b, "\"First\""));
    act(&mut b, "file.save", json!({}));
    wait(&mut a, "the second window's edit", |a| shown(a, "\"Second\""));
    assert_eq!(on_disk(&path), "First=1 Second=1 Total=SUM(Sales[Amount])");
    assert_eq!((&a.state().error, &b.state().error), (&None, &None));
}

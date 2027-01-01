//! The shell's file dialogs answering on a later frame, as the desktop's native dialogs do (no
//! modal loop inside the window's event handler, public issue #29) and the browser's file input:
//! the answer is taken when it arrives, one dialog at a time, a cancel changes nothing.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{harness, loaded};
use crate::App;
use crate::shell::{Caps, PathSlot, Shell};
use crate::source::{Origin, Running, Update};

/// The dialogs a shell started, answered by the test when it chooses.
type Asked = Rc<RefCell<Vec<PathSlot>>>;

/// A desktop shell whose sources send a snapshot without a saved file (`origins` records what
/// was opened) and whose Open and Save dialogs answer only when the test fills their slot.
fn later_shell(origins: Rc<RefCell<Vec<Origin>>>, asked: &Asked) -> Shell {
    let snap = loaded(json!({"model": {"name": "M", "tables": []}}));
    let mut shell = Shell::new(Caps::DESKTOP, move |origin, link| {
        origins.borrow_mut().push(origin);
        link.send(Update::Snapshot(snap.clone()));
        Running::Driven(Box::new(super::Idle))
    });
    let a = Rc::clone(asked);
    shell.pick_file = Some(Box::new(move |_, slot| a.borrow_mut().push(slot)));
    let a = Rc::clone(asked);
    shell.pick_save = Some(Box::new(move |_, _, _, _, _, slot| a.borrow_mut().push(slot)));
    shell
}

fn steps(h: &mut Harness<'_, App>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

/// The local files the app opened.
fn opened(origins: &Rc<RefCell<Vec<Origin>>>) -> Vec<PathBuf> {
    origins
        .borrow()
        .iter()
        .filter_map(|o| match o {
            Origin::Local { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect()
}

/// File › Open: the window keeps drawing while the dialog is up, a second Open starts no other
/// dialog, and the file opens a few frames later, when the dialog answers.
#[test]
fn open_takes_the_file_when_the_dialog_answers_later() {
    let origins = Rc::new(RefCell::new(Vec::new()));
    let asked = Asked::default();
    let mut h = harness(
        App::new("en-US", later_shell(origins.clone(), &asked)),
        (1280.0, 800.0),
    );
    steps(&mut h, 2);
    h.state_mut().pick_and_open();
    steps(&mut h, 3);
    assert!(h.state().dialog_open(), "the dialog is up");
    assert!(
        opened(&origins).is_empty(),
        "nothing opens before the dialog answers"
    );
    // the window keeps drawing: the start screen is there
    assert!(h.query_all_by_label("Open").next().is_some());
    // a second Open while the dialog is up starts no other dialog
    h.state_mut().pick_and_open();
    steps(&mut h, 2);
    assert_eq!(asked.borrow().len(), 1, "one dialog at a time");
    let slot = asked.borrow()[0].clone();
    *slot.borrow_mut() = Some(Some(PathBuf::from("later.pbix")));
    steps(&mut h, 3);
    let files = opened(&origins);
    assert!(
        matches!(files.as_slice(), [p] if p.ends_with("later.pbix")),
        "{files:?}"
    );
    assert!(!h.state().dialog_open(), "the dialog's answer was taken");
}

/// A cancelled Open opens nothing and leaves no dialog waiting: the next Open starts a new one.
#[test]
fn a_cancelled_open_changes_nothing() {
    let origins = Rc::new(RefCell::new(Vec::new()));
    let asked = Asked::default();
    let mut h = harness(
        App::new("en-US", later_shell(origins.clone(), &asked)),
        (1280.0, 800.0),
    );
    steps(&mut h, 2);
    h.state_mut().pick_and_open();
    steps(&mut h, 2);
    let slot = asked.borrow()[0].clone();
    *slot.borrow_mut() = Some(None);
    steps(&mut h, 3);
    assert!(opened(&origins).is_empty());
    assert!(!h.state().dialog_open());
    assert!(h.state().backstage.is_some(), "the start screen stays");
    h.state_mut().pick_and_open();
    steps(&mut h, 2);
    assert_eq!(asked.borrow().len(), 2, "a new Open starts a new dialog");
}

/// Save of a file never saved goes to Save As, whose Save dialog answers on a later frame: the
/// file chosen then gets `file.save_as`.
#[test]
fn save_as_completes_when_the_save_dialog_answers_later() {
    let origins = Rc::new(RefCell::new(Vec::new()));
    let asked = Asked::default();
    let mut app = App::new("en-US", later_shell(origins, &asked));
    app.open_path(Path::new("new.bim"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 3);
    h.state_mut().save();
    steps(&mut h, 3);
    h.get_by_label("Choose where…").click();
    steps(&mut h, 3);
    assert_eq!(asked.borrow().len(), 1, "the Save dialog is up");
    let saves = |h: &Harness<'_, App>| {
        h.state()
            .sent
            .iter()
            .filter(|c| c.id == "file.save_as")
            .map(|c| c.params["path"].clone())
            .collect::<Vec<_>>()
    };
    assert!(saves(&h).is_empty(), "nothing is saved before the dialog answers");
    let slot = asked.borrow()[0].clone();
    *slot.borrow_mut() = Some(Some(PathBuf::from("copy.pbix")));
    steps(&mut h, 3);
    assert_eq!(saves(&h), vec![json!("copy.pbix")]);
}

/// Where the system has no file dialog, Ctrl+O asks for the path by hand: a path that is not there is said, one that is
/// opens, and Cancel answers as a dialog cancelled does (G84).
#[test]
fn without_a_file_dialog_the_path_is_typed() {
    let dir = crate::tempdir::TempDir::new("ui-typed-path");
    let file = dir.join("Shop.pbip");
    std::fs::write(&file, "{}").unwrap();
    let origins = Rc::new(RefCell::new(Vec::new()));
    let asked = Asked::default();
    let mut shell = later_shell(Rc::clone(&origins), &asked);
    shell.no_dialogs = Some(Box::new(|| true));
    let mut h = harness(App::new("en-US", shell), (1000.0, 700.0));
    steps(&mut h, 3);
    let key = |h: &mut Harness<'_, App>, k: egui::Key, m: egui::Modifiers| {
        h.key_press_modifiers(m, k);
        steps(h, 3);
    };
    let typed = |h: &mut Harness<'_, App>, text: &str| {
        h.event(egui::Event::Text(text.into()));
        steps(h, 2);
    };
    key(&mut h, egui::Key::O, egui::Modifiers::COMMAND);
    assert!(asked.borrow().is_empty(), "no dialog was started");
    h.get_by_label("Cancel").click();
    steps(&mut h, 3);
    assert!(!h.state().dialog_open() && opened(&origins).is_empty());

    key(&mut h, egui::Key::O, egui::Modifiers::COMMAND);
    typed(&mut h, &dir.join("Nothing.pbip").display().to_string());
    key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    h.get_by_label_contains("There is no such file.");
    key(&mut h, egui::Key::A, egui::Modifiers::COMMAND);
    typed(&mut h, &file.display().to_string());
    key(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    steps(&mut h, 3);
    assert_eq!(opened(&origins), [file]);
}

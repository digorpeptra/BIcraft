//! The window left open for days: what a passing trouble leaves behind once it is over (a file
//! half-written by another program, a save the disk refused), and what one document keeps of
//! another. The long run itself is `tests/long_day.rs`.

use bicraft_ui::app::Then;
use bicraft_ui::prefs::Autosave;
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::{App, Temp, harness, ready, shop, wait};

fn run(h: &mut Harness<'_, App>, id: &'static str, params: Value) {
    h.state_mut()
        .run(bicraft_ui::actions::Call { id, params }, Then::Nothing);
}

fn dirty(a: &App) -> bool {
    a.loaded
        .as_ref()
        .is_some_and(|l| l.snap.pointer("/dirty/model") == Some(&json!(true)))
}

/// Another program saves the project in two goes: the window says that the file does not read,
/// and no longer says it once it does.
#[test]
fn a_file_that_reads_again_takes_its_message_away() {
    let dir = Temp::new("day-reads-again");
    let (path, _) = shop(dir.path());
    let mut app = crate::app("en-US", None).with_sync_render();
    app.open_path(&path);
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the file", ready);
    let part = dir.path().join("shop.Report/definition/report.json");
    let whole = std::fs::read_to_string(&part).unwrap();
    std::fs::write(&part, &whole[..whole.len() / 2]).unwrap();
    wait(&mut h, "the message", |a| a.error.is_some());
    std::fs::write(&part, format!("{whole}\n")).unwrap();
    wait(&mut h, "the message gone", |a| a.error.is_none());
    assert_eq!(h.state().page_names().len(), 2);
}

/// An automatic save the disk refuses is tried again, and its message goes with the save that
/// succeeds.
#[test]
fn an_automatic_save_that_succeeds_takes_the_refusal_away() {
    let dir = Temp::new("day-autosave");
    let (path, _) = shop(dir.path());
    let mut app = crate::app("en-US", None).with_sync_render();
    app.prefs.autosave = Autosave::Idle(1);
    app.open_path(&path);
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the file", ready);
    // where a save prepares its files: it cannot
    let staging = dir.path().join(".bicraft-save");
    std::fs::write(&staging, "in the way").unwrap();
    run(
        &mut h,
        "measure.add",
        json!({"table": "Sales", "name": "Kept", "expression": "1"}),
    );
    wait(&mut h, "the refusal", |a| a.error.is_some());
    assert!(dirty(h.state()), "{:?}", h.state().error);
    std::fs::remove_file(&staging).unwrap();
    wait(&mut h, "the save", |a| a.recovery.saves > 0 && !dirty(a));
    assert_eq!(h.state().error, None);
}

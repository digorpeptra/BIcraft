//! Import notes (G103): opening a file another tool wrote says what its reader left out, in a
//! dialog that comes back from the status bar and from File › Info, by keyboard too.

use egui::accesskit::Live;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, opening_shell, report_session, steps};
use super::*;
use crate::tempdir::TempDir;

/// The app with `file` opened by its own source.
pub(super) fn opened(lang: &str, path: &std::path::Path) -> Harness<'static, App> {
    let mut app = App::new(lang, opening_shell());
    app.open_path(path);
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 8);
    h
}

/// A CDM folder's `model.json`: an entity without data, one of another model, a field nobody reads.
pub(super) fn cdm(dir: &TempDir) -> std::path::PathBuf {
    let p = dir.join("model.json");
    let doc = json!({"name": "Lake", "entities": [
        {"$type": "LocalEntity", "name": "Orders", "schemas": ["x"],
         "attributes": [{"name": "Id", "dataType": "int64"}]},
        {"$type": "ReferenceEntity", "name": "Clients", "source": "Customers", "modelId": "m"}]});
    std::fs::write(&p, doc.to_string()).unwrap();
    p
}

fn press(h: &mut Harness<'_, App>, key: egui::Key) {
    h.key_press(key);
    steps(h, 3);
}

#[test]
fn an_import_says_what_it_left_out_and_says_it_again() {
    let dir = TempDir::new("ui-import-notes");
    let mut h = opened("en-US", &cdm(&dir));
    // the dialog opens by itself: the notes, then the places left out
    h.get_by_label_contains("“Clients” is left out");
    h.get_by_label_contains("“Orders” has no query and no data file");
    h.get_by_label("In the file, but not in the model");
    h.get_by_label("• entities[].schemas");
    // the count is said in the status bar's live region
    let said = h.get_by_label_contains("notes on reading model.json");
    assert_eq!(said.accesskit_node().live(), Live::Polite);

    // Escape closes it, and it stays closed
    press(&mut h, egui::Key::Escape);
    assert!(h.query_by_label("• entities[].schemas").is_none());
    // the status bar's button opens it again, from the keyboard
    let button = h.get_by_label_contains("Import notes (");
    button.focus();
    steps(&mut h, 2);
    press(&mut h, egui::Key::Enter);
    h.get_by_label("• entities[].schemas");
    press(&mut h, egui::Key::Escape);

    // and File › Info
    h.state_mut().backstage = Some(crate::backstage::Backstage::new(crate::backstage::Page::Info));
    steps(&mut h, 3);
    h.get_by_label("Import notes").click();
    steps(&mut h, 4);
    assert!(h.state().backstage.is_none());
    h.get_by_label("• entities[].schemas");
}

/// The dialog is in the window's language, the engine's English nowhere.
#[test]
fn the_notes_are_in_the_windows_language() {
    let dir = TempDir::new("ui-import-notes-fr");
    let h = opened("fr-FR", &cdm(&dir));
    h.get_by_label_contains("L'entité “Clients” est omise");
    h.get_by_label("Dans le fichier, mais pas dans le modèle");
    assert!(h.query_by_label_contains("is left out").is_none());
}

/// A `.pbids` opens Get data first; the notes follow once it is closed.
#[test]
fn the_notes_of_a_pbids_wait_for_get_data() {
    let dir = TempDir::new("ui-import-notes-pbids");
    let p = dir.join("Stock.pbids");
    std::fs::write(
        &p,
        r#"{"version":"0.1","connections":[{"details":{"protocol":"tds","address":{"server":"s.example","database":"d"}},"options":{"commandTimeout":5}}]}"#,
    )
    .unwrap();
    let mut h = opened("en-US", &p);
    let place = "• connections[0].options.commandTimeout";
    assert!(h.state().cmd.get_data.is_some());
    assert!(h.query_by_label(place).is_none());
    h.get_by_label_contains("Import notes (");
    press(&mut h, egui::Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().cmd.get_data.is_none());
    h.get_by_label(place);
}

/// Objects imported from such a file: what its reader left out is said too.
#[test]
fn imported_objects_say_what_their_source_left_out() {
    let dir = TempDir::new("ui-import-notes-objects");
    let source = cdm(&dir);
    let mut shell = engine_shell(Caps::DESKTOP, || report_session(1));
    shell.caps = Caps::DESKTOP;
    let mut app = App::new("en-US", shell);
    app.open_path(std::path::Path::new("r.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 5);
    assert!(h.query_by_label_contains("Import notes").is_none());
    h.state_mut().run(
        crate::actions::Call {
            id: "objects.import",
            params: json!({"source": source, "tables": ["Orders"]}),
        },
        crate::app::Then::Nothing,
    );
    steps(&mut h, 6);
    h.get_by_label_contains("“Clients” is left out");
}

/// A project whose last save was cut short says so when it is opened, once.
#[test]
fn an_interrupted_save_is_said_when_the_project_is_opened() {
    let dir = TempDir::new("ui-interrupted-save");
    let mut s = bicraft_engine::Session::new();
    s.execute("project.new", &json!({"dir": dir.path(), "name": "Shop"}))
        .unwrap();
    let staging = dir.join(".bicraft-save");
    std::fs::create_dir(&staging).unwrap();
    std::fs::write(staging.join("new-0"), "half").unwrap();
    let path = dir.join("Shop.pbip");
    opened("en-US", &path).get_by_label_contains("The last save of this project did not complete");
    assert!(!staging.exists());
    let h = opened("fr-FR", &path);
    assert!(h.query_by_label_contains("n'a pas abouti").is_none());
}

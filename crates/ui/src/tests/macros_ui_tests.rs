//! The Macros window through the accessibility tree (egui_kittest, no GPU): Record on the View tab,
//! two edits, Stop from the status bar, the steps in sentences, the target changed from its list,
//! the macro kept, previewed, played and undone in one step; the French words. `BICRAFT_FRAME_SHOTS=DIR` writes what it looks like.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use super::pq_columns_ui_tests::shot;
use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::registry::Tab as RTab;
use crate::shell::Caps;
use crate::tempdir::TempDir;

fn session(home: PathBuf) -> Session {
    let mut s = Session::new();
    s.set_kept_folder(home);
    let table = json!([{"role": "Values", "field": "Sales[City]"}]);
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,City\n1.5,Lille\n2,Nice\n"}),
        ),
        ("report.new", json!({"pages": ["Main"]})),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "key": "a", "fields": table}),
        ),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 320, "y": 0, "width": 300, "height": 200,
                   "key": "b", "fields": table}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str, home: &Path) -> Harness<'static, App> {
    let home = home.to_path_buf();
    let shell = engine_shell(Caps::DESKTOP, move || session(home.clone()));
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (2200.0, 1000.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    h.state_mut().ribbon_tab = RTab::View;
    steps(&mut h, 3);
    h
}

fn sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    let c = h.state().sent.iter().rev().find(|c| c.id == id)?;
    Some(c.params.clone())
}

fn hide_headers(h: &mut Harness<'_, App>) {
    for v in ["a", "b"] {
        let params = json!({"page": "Main", "visual": v, "header": false});
        let id = "visual.format";
        h.state_mut().run(Call { id, params }, Then::Nothing);
        steps(h, 4);
    }
}

#[test]
fn a_macro_is_recorded_kept_previewed_and_played() {
    let tmp = TempDir::new("ui-macros");
    let mut h = app("en-US", tmp.path());
    h.get_by_label("Record macro").click();
    steps(&mut h, 6);
    assert!(h.state().cmd.recording);
    h.get_by_label("● Recording a macro");
    shot(&mut h, "macros-recording.png");
    hide_headers(&mut h);
    // the state shows on the ribbon too; the status bar's Stop ends it from any tab
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 2);
    h.get_by_label("Stop recording").click();
    steps(&mut h, 10);
    assert!(!h.state().cmd.recording);
    // one step, on each table visual of the page
    h.get_by_label_contains("1. Format");
    let run_on = h.get_by_label("Step 1: run on");
    assert!(run_on.value().is_none_or(|v| !v.is_empty()));
    h.get_by_label("Name").focus();
    steps(&mut h, 1);
    h.get_by_label("Name").type_text("Quiet");
    steps(&mut h, 2);
    h.get_by_label("Keep this macro").click();
    steps(&mut h, 10);
    let kept = sent(&h, "macro.save").expect("kept");
    assert_eq!(kept["name"], "Quiet");
    assert_eq!(kept["macro"]["steps"][0]["target"]["which"], "each");
    assert!(tmp.path().join("macros").is_dir());
    h.get_by_label("Preview").click();
    steps(&mut h, 8);
    h.get_by_label_contains("Every step applies");
    shot(&mut h, "macros-preview.png");
    h.get_by_label("Run").click();
    steps(&mut h, 10);
    assert_eq!(sent(&h, "macro.run").expect("played")["name"], "Quiet");
    assert!(h.state().cmd.macros.is_none(), "closed once played");
    assert!(h.state().status.contains("Quiet"), "{}", h.state().status);
}

#[test]
fn a_given_macro_is_shown_with_its_questions_and_changed_as_a_copy() {
    let tmp = TempDir::new("ui-macros-given");
    let mut h = app("fr-FR", tmp.path());
    crate::macros_dialog::open(h.state_mut());
    steps(&mut h, 8);
    h.get_by_label("Cinq mesures").click();
    steps(&mut h, 8);
    // recorded on a table that is here, and on a column that is not
    h.get_by_label_contains("Table à la place de Sales");
    h.get_by_label_contains("Colonne à la place de Sales[Day]");
    shot(&mut h, "macros-questions-fr.png");
    // a question without its answer: Run waits
    h.get_by_label("Exécuter").click();
    steps(&mut h, 4);
    assert!(sent(&h, "macro.run").is_none());
    h.get_by_label("Étape 5: Retirer cette étape").click();
    steps(&mut h, 8);
    let change = sent(&h, "macro.edit").expect("changed");
    assert!(
        change.get("macro").is_some(),
        "the given one stays as it is: {change}"
    );
    assert!(h.query_by_label_contains("5. ").is_none());
    h.get_by_label("Garder cette macro");
    crate::macros_dialog::intercept(h.state_mut(), "macro.record", &json!({}));
    steps(&mut h, 6);
    h.get_by_label("● Enregistrement d'une macro");
}

/// The values of a step are changed in the window: a box for a choice, a text for the others, sent when
/// the field is left.
#[test]
fn the_values_of_a_step_are_changed_in_the_window() {
    let tmp = TempDir::new("ui-macros-values");
    let mut h = app("en-US", tmp.path());
    crate::macros_dialog::intercept(h.state_mut(), "macro.record", &json!({}));
    steps(&mut h, 4);
    let params = json!({"page": "Main", "visual": "a", "title": "Old", "show": true});
    let id = "visual.set_title";
    h.state_mut().run(Call { id, params }, Then::Nothing);
    steps(&mut h, 4);
    crate::macros_dialog::intercept(h.state_mut(), "macro.stop", &json!({}));
    steps(&mut h, 10);
    h.get_by_label("Values of step 1").click();
    steps(&mut h, 3);
    h.get_by_label("title, step 1").focus();
    steps(&mut h, 1);
    h.get_by_label("title, step 1").type_text("New ");
    steps(&mut h, 2);
    shot(&mut h, "macros-values.png");
    h.get_by_label("show, step 1").click();
    steps(&mut h, 8);
    let edits: Vec<Value> = h
        .state()
        .sent
        .iter()
        .filter(|c| c.id == "macro.edit")
        .map(|c| c.params["set"].clone())
        .collect();
    assert!(
        edits
            .iter()
            .any(|e| e["title"].as_str().is_some_and(|t| t.contains("New"))),
        "{edits:?}"
    );
    // it stays open, with what the macro holds now
    h.get_by_label("title, step 1");
    h.get_by_label_contains("New");
}

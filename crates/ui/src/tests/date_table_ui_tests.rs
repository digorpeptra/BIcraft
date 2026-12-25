//! Model › Calculations › New date table (G145) through the accessibility tree: the ribbon
//! button opens the dialog, Create runs `model.add_date_table` with the dialog's values, the
//! status bar (the live region) says what was made, an error stays in the dialog, the French
//! labels, and the palette's entry opening the same dialog.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// Sales(Order Date, Amount), dates in 2024.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute(
        "table.import",
        &json!({"name": "Sales", "csv": "Order Date,Amount\n2024-01-15,20\n2024-11-30,30\n"}),
    )
    .unwrap();
    s.dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 1300.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().show_tab(crate::app::Tab::Model);
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 3);
    h
}

/// Clicks through the accessibility tree (as assistive technology does), so a control the
/// dialog's scroll area has not shown is reached too.
fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click_accesskit();
    steps(h, 3);
}

fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .type_text(text);
    steps(h, 2);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

fn tables(h: &Harness<'_, App>) -> Vec<String> {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

#[test]
fn new_date_table_runs_the_command_and_says_what_it_made() {
    let mut h = app("en-US");
    click(&mut h, "New date table");
    assert!(h.state().cmd.date_table.is_some());
    type_into(&mut h, "Name", "Calendar");
    // typed bounds instead of the model's dates
    click(&mut h, "From the model's dates, whole years");
    type_into(&mut h, "First day", "2024-01-01");
    type_into(&mut h, "Last day", "2024-12-31");
    click(&mut h, "Fiscal year, quarter and month");
    click(&mut h, "Name the columns in that culture's language");
    // the fact's date column is ticked already
    click(&mut h, "Create");
    steps(&mut h, 8);
    let p = last_sent(&h, "model.add_date_table").expect("model.add_date_table was not sent");
    assert_eq!(p["name"], "Calendar");
    assert_eq!(
        (p["start"].clone(), p["end"].clone()),
        (json!("2024-01-01"), json!("2024-12-31"))
    );
    assert!(p["columns"].as_array().unwrap().contains(&json!("fiscal")), "{p}");
    assert_eq!(p["localized_names"], true);
    assert_eq!(p["relate_to"], json!(["'Sales'[Order Date]"]));
    assert!(tables(&h).contains(&"Calendar".to_string()), "{:?}", tables(&h));
    // the status bar, a live region, says it; the dialog is closed
    assert!(
        h.state().status.contains("Date table created"),
        "{}",
        h.state().status
    );
    assert!(h.state().cmd.date_table.is_none());
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn an_error_stays_in_the_dialog_in_french_and_the_palette_opens_it() {
    let mut h = app("fr-FR");
    click(&mut h, "Nouvelle table de dates");
    click(&mut h, "D'après les dates du modèle, années entières");
    type_into(&mut h, "Premier jour", "2024-12-31");
    type_into(&mut h, "Dernier jour", "2024-01-01");
    click(&mut h, "Créer");
    steps(&mut h, 8);
    // the engine refuses an end before the start: the dialog keeps its error, the status says it
    let d = h.state().cmd.date_table.clone().expect("the dialog stays open");
    assert!(
        d.problem.as_deref().is_some_and(|p| p.contains("end")),
        "{:?}",
        d.problem
    );
    assert!(
        h.state().status.contains("Table de dates non créée"),
        "{}",
        h.state().status
    );
    assert!(!tables(&h).contains(&"Date".to_string()));
    click(&mut h, "Annuler");
    assert!(h.state().cmd.date_table.is_none());
    // the palette's entry opens the same dialog
    crate::ribbon::invoke(h.state_mut(), "model.add_date_table", json!({}));
    steps(&mut h, 3);
    assert!(h.state().cmd.date_table.is_some());
    h.get_by_label("Culture des noms");
}

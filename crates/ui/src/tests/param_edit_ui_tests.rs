//! Home › Transform data's menu and its Edit parameters dialog through the accessibility tree
//! (egui_kittest, no GPU), on an engine session (G127): the menu's three commands, the dialog's
//! boxes labelled with each parameter's name, OK running `parameter.set` with the values changed
//! and the model's parameters following, a value that is not one keeping OK greyed, the French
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

/// Region (Text, allowed North and South), Year (Number) and a table that uses neither.
fn session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Amount"}, {{1}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "expression.add",
            json!({"name": "Region", "expression": r#""North" meta [IsParameterQuery = true, List = {"North", "South"}, Type = "Text", IsParameterQueryRequired = true]"#}),
        ),
        (
            "expression.add",
            json!({"name": "Year", "expression": r#"2025 meta [IsParameterQuery = true, Type = "Number", IsParameterQueryRequired = true]"#}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 860.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 3);
    h
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    steps(h, 4);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

/// The text of parameter `name`'s box in the open dialog (as `parameter.list` listed it).
fn value_of(h: &Harness<'_, App>, name: &str) -> String {
    h.state()
        .cmd
        .param_edit
        .as_ref()
        .and_then(|d| d.rows.as_ref())
        .and_then(|rows| rows.iter().find(|r| r.name == name))
        .map(|r| r.text.clone())
        .unwrap_or_default()
}

/// Opens Edit parameters from the arrow next to Transform data.
fn open_dialog(h: &mut Harness<'_, App>, arrow: &str, item: &str) {
    click(h, arrow);
    click(h, item);
    for _ in 0..50 {
        if h.state()
            .cmd
            .param_edit
            .as_ref()
            .is_some_and(|d| d.rows.is_some())
        {
            break;
        }
        h.step();
    }
    steps(h, 2);
}

#[test]
fn edit_parameters_from_the_transform_data_menu_sets_their_values() {
    let mut h = app("en-US");
    assert!(h.query_by_label("Edit parameters").is_none(), "in the menu only");
    click(&mut h, "Transform data options");
    // the menu holds Desktop's three commands; Edit parameters is not a button of its own
    for item in ["Transform data", "Data source settings", "Edit parameters"] {
        assert!(h.query_all_by_label(item).count() >= 1, "{item}");
    }
    h.get_all_by_label("Edit parameters").last().unwrap().click();
    for _ in 0..50 {
        h.step();
        if h.state()
            .cmd
            .param_edit
            .as_ref()
            .is_some_and(|d| d.rows.is_some())
        {
            break;
        }
    }
    steps(&mut h, 2);
    assert!(last_sent(&h, "parameter.list").is_some());
    assert_eq!(value_of(&h, "Year"), "2025");
    assert_eq!(value_of(&h, "Region"), "North");
    // each box is labelled with its parameter's name: a text box and a list of allowed values
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Year"))
        .click();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Year"))
        .type_text("2026");
    steps(&mut h, 2);
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some("Region"))
        .click();
    steps(&mut h, 3);
    h.get_by_label("South").click();
    steps(&mut h, 3);
    click(&mut h, "OK");
    steps(&mut h, 6);
    let p = last_sent(&h, "parameter.set").expect("parameter.set was sent");
    assert_eq!(p, json!({"values": {"Region": "South", "Year": 2026.0}}));
    assert!(h.state().cmd.param_edit.is_none(), "OK closes the dialog");
    assert!(
        h.state().status.contains("parameters changed"),
        "{}",
        h.state().status
    );
    // the model follows: the dialog opened again lists the new values
    open_dialog(&mut h, "Transform data options", "Edit parameters");
    assert_eq!(value_of(&h, "Year"), "2026");
    assert_eq!(value_of(&h, "Region"), "South");
}

#[test]
fn a_value_that_is_not_one_keeps_ok_greyed() {
    let mut h = app("en-US");
    open_dialog(&mut h, "Transform data options", "Edit parameters");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Year"))
        .click();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Year"))
        .type_text("next year");
    steps(&mut h, 3);
    h.get_by_label_contains("a number is needed");
    click(&mut h, "OK");
    assert!(last_sent(&h, "parameter.set").is_none(), "nothing sent");
    assert!(h.state().cmd.param_edit.is_some(), "the dialog stays");
    // Cancel closes without a change
    click(&mut h, "Cancel");
    assert!(h.state().cmd.param_edit.is_none());
}

#[test]
fn the_french_menu_and_the_palette_open_the_same_dialog() {
    let mut h = app("fr-FR");
    open_dialog(
        &mut h,
        "Options de Transformer les données",
        "Modifier les paramètres",
    );
    // the dialog's Cancel is in French (the ribbon's Undo shares the word)
    let open = h.query_all_by_label("Annuler").count();
    assert_eq!(value_of(&h, "Year"), "2025");
    h.state_mut().cmd.param_edit = None;
    steps(&mut h, 2);
    assert!(
        h.query_all_by_label("Annuler").count() < open,
        "Annuler was the dialog's"
    );
    // the palette's entry runs the command without values: the dialog, not the generic form
    let p = crate::ribbon::prefill(h.state(), crate::registry::find("parameter.set").unwrap(), None);
    crate::ribbon::invoke(h.state_mut(), "parameter.set", p);
    steps(&mut h, 6);
    assert!(h.state().cmd.param_edit.is_some());
    assert!(h.state().form.is_none());
}

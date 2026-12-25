//! A Power Query editor column header's menu (#36), through the accessibility tree on an engine
//! session: a right click, or Shift+F10 on a focused header, opens the column commands; they act
//! on the picked columns (the header's column alone when it was not picked) and add the step their
//! ribbon button adds; the commands that read one column are disabled when several are picked. A
//! preview cell's menu copies its value, filters its column by it and opens Replace values with it.

use std::collections::BTreeSet;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::steps;
use super::pq_tabs_ui_tests::{click, editor, last, last_sent, last_step, opened, preview};
use crate::App;
use crate::pq_editor::Form;

/// Right-clicks the preview header `name` (the last node with its label).
fn right_click(h: &mut Harness<'_, App>, name: &str) {
    h.get_all_by_label(name).last().expect(name).click_secondary();
    steps(h, 3);
}

fn press(h: &mut Harness<'_, App>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            },
            modifiers,
        );
    }
    steps(h, 3);
}

/// Whether the menu item `label` (drawn last) is disabled.
fn disabled(h: &Harness<'_, App>, label: &str) -> bool {
    h.get_all_by_label(label)
        .last()
        .expect(label)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn a_right_click_opens_the_column_menu_on_that_column() {
    let mut h = opened("en-US");
    preview(&mut h);
    assert!(h.query_by_label("Remove other columns").is_none());
    right_click(&mut h, "City");
    // its items are named buttons in the accessibility tree
    for item in ["Remove other columns", "Unpivot columns", "Replace values…"] {
        let n = h.get_all_by_label(item).last().expect(item);
        assert_eq!(n.accesskit_node().role(), Role::Button, "{item}");
    }
    // an unpicked header is picked alone
    assert_eq!(editor(&h).columns, ["City"]);
}

#[test]
fn remove_from_the_menu_adds_the_ribbons_step() {
    let mut ribbon = opened("en-US");
    preview(&mut ribbon);
    last(&mut ribbon, "City");
    click(&mut ribbon, "Remove columns");
    let by_ribbon = last_sent(&ribbon, "query.apply_step").expect("the ribbon's step");
    let (ribbon_cols, _) = preview(&mut ribbon);

    let mut h = opened("en-US");
    preview(&mut h);
    right_click(&mut h, "City");
    // the ribbon has its own Remove columns: the menu's is drawn last
    last(&mut h, "Remove columns");
    let by_menu = last_sent(&h, "query.apply_step").expect("the menu's step");
    assert_eq!(by_menu["step"], by_ribbon["step"]);
    assert_eq!(
        by_menu["step"],
        json!({"kind": "remove_columns", "columns": ["City"]})
    );
    let (cols, _) = preview(&mut h);
    assert_eq!(cols, ribbon_cols);
    assert_eq!(last_step(&h), last_step(&ribbon));
}

#[test]
fn with_two_picked_the_menu_keeps_both_and_disables_one_column_items() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "City");
    h.get_all_by_label("Product")
        .last()
        .expect("Product")
        .click_modifiers(Modifiers::COMMAND);
    steps(&mut h, 3);
    assert_eq!(editor(&h).columns, ["City", "Product"]);
    // a right click on a picked header keeps the pick
    right_click(&mut h, "Product");
    assert_eq!(editor(&h).columns, ["City", "Product"]);
    for one in [
        "Rename column…",
        "Split column…",
        "Sort ascending",
        "Duplicate column",
    ] {
        assert!(disabled(&h, one), "{one} reads one column");
    }
    assert!(!disabled(&h, "Remove other columns"));
    click(&mut h, "Remove other columns");
    let p = last_sent(&h, "query.apply_step").expect("the menu's step");
    assert_eq!(
        p["step"],
        json!({"kind": "keep_columns", "columns": ["City", "Product"]})
    );
    let (cols, _) = preview(&mut h);
    assert_eq!(
        cols.into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["City".to_string(), "Product".to_string()])
    );
}

#[test]
fn shift_f10_on_a_focused_header_opens_the_menu_in_french() {
    let mut h = opened("fr-FR");
    preview(&mut h);
    h.get_all_by_label("Qty").last().expect("Qty").focus();
    steps(&mut h, 2);
    press(&mut h, Key::F10, Modifiers::SHIFT);
    h.get_by_label("Supprimer les autres colonnes");
    assert_eq!(editor(&h).columns, ["Qty"]);
    assert!(!disabled(&h, "Renommer la colonne…"));
}

/// The step `query.apply_step` was last sent.
fn last_step_sent(h: &Harness<'_, App>) -> serde_json::Value {
    last_sent(h, "query.apply_step").expect("query.apply_step")["step"].clone()
}

#[test]
fn a_cells_menu_filters_its_column_by_its_value() {
    let mut h = opened("en-US");
    preview(&mut h);
    right_click(&mut h, "Bike");
    // the cell's column is picked alone
    assert_eq!(editor(&h).columns, ["Product"]);
    click(&mut h, "Text filters");
    click(&mut h, "begins with “Bike”");
    // the step the filter form adds with Bike typed
    assert_eq!(
        last_step_sent(&h),
        json!({"kind": "filter_rows", "column": "Product", "op": "begins_with", "value": "Bike"})
    );
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 1);
}

#[test]
fn a_cells_menu_copies_and_replaces_its_value() {
    let mut h = opened("en-US");
    preview(&mut h);
    right_click(&mut h, "Lyon");
    h.get_all_by_label("Copy").last().unwrap().click();
    h.step();
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("Lyon"));
    steps(&mut h, 2);
    right_click(&mut h, "Lyon");
    click(&mut h, "Replace values…");
    assert_eq!(
        editor(&h).form,
        Some(Form::Replace {
            find: "Lyon".into(),
            replace: String::new()
        })
    );
    assert_eq!(editor(&h).columns, ["City"]);
}

#[test]
fn shift_f10_on_a_date_cell_filters_by_that_date_in_french() {
    let mut h = opened("fr-FR");
    preview(&mut h);
    h.get_all_by_label("2024-01-31")
        .last()
        .expect("the date cell")
        .focus();
    steps(&mut h, 2);
    press(&mut h, Key::F10, Modifiers::SHIFT);
    // the main window has a Filters pane: the menu's is drawn last
    last(&mut h, "Filtres");
    click(&mut h, "n'est pas égal à “2024-01-31”");
    assert_eq!(
        last_step_sent(&h),
        json!({"kind": "filter_rows", "column": "Day", "op": "not_equals",
            "value": {"date": "2024-01-31"}})
    );
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 2);
}

#[test]
fn a_columns_menu_moves_it_and_makes_a_query_of_its_values() {
    let mut h = opened("en-US");
    let (before, _) = preview(&mut h);
    assert_eq!(before.first().map(String::as_str), Some("Product"));
    right_click(&mut h, "City");
    last(&mut h, "Move to beginning");
    let (cols, _) = preview(&mut h);
    assert_eq!(cols.first().map(String::as_str), Some("City"));
    // the new query stops at the step shown, and is the one selected
    right_click(&mut h, "City");
    last(&mut h, "Add as new query");
    let (cols, rows) = preview(&mut h);
    let e = editor(&h);
    let q = e.selected.and_then(|i| e.queries.get(i)).expect("a query");
    assert_eq!(q.name, "City");
    assert_eq!(cols, ["List"]);
    assert_eq!(rows, [[json!("Paris")], [json!("Lyon")], [json!("Paris")]]);
}

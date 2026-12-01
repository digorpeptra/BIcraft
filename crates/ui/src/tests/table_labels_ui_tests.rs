//! A table's Row label and Key column in the Model view's Properties pane (egui_kittest, no
//! GPU): each list offers `(none)` and the table's columns, shows the flagged column and sends
//! `table.set {row_label | key_column}`; in English and French.

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::model_sec_ui_tests::{app_with, last_sent};
use crate::App;
use crate::model_view::Sel;

/// Product(Code, Label, Colour); Code is already the key column.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Product", "csv": "Code,Label,Colour\n1,Pen,Red\n2,Ink,Red\n"}),
        ),
        ("table.set", json!({"name": "Product", "key_column": "Code"})),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn model_view(lang: &str) -> Harness<'static, App> {
    let mut h = app_with(lang, session);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 3);
    h.state_mut().model_view.sel = Some(Sel::Table("Product".into()));
    steps(&mut h, 4);
    h
}

/// The column of Product the snapshot flags with `flag`.
fn flagged(h: &Harness<'_, App>, flag: &str) -> Option<String> {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|t| t["name"] == "Product"))
        .and_then(|t| t["columns"].as_array())
        .and_then(|c| c.iter().find(|c| c[flag] == true))
        .and_then(|c| c["name"].as_str())
        .map(str::to_string)
}

/// The text the list `list` shows (its value in the accessibility tree).
fn shown(h: &Harness<'static, App>, list: &str) -> String {
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, list)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Opens the list `list` and picks `option` in it (the option right under the list).
fn pick(h: &mut Harness<'static, App>, list: &str, option: &str) {
    let at = h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, list)
        .rect();
    super::canvas_ui_tests::click_with(h, at.center(), egui::Modifiers::NONE);
    steps(h, 2);
    let r = h
        .get_all_by_label(option)
        .map(|n| n.rect())
        .filter(|r| r.min.y >= at.max.y - 1.0 && r.max.x > at.min.x && r.min.x < at.max.x)
        .min_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no option `{option}` under `{list}`"));
    super::canvas_ui_tests::click_with(h, r.center(), egui::Modifiers::NONE);
    steps(h, 4);
}

fn until(h: &mut Harness<'_, App>, what: &str, f: impl Fn(&Harness<'_, App>) -> bool) {
    for _ in 0..200 {
        if f(h) {
            return;
        }
        h.step();
    }
    panic!("timed out waiting for {what}");
}

#[test]
fn row_label_and_key_column_lists_send_table_set() {
    let mut h = model_view("en");
    assert!(shown(&h, "Key column").contains("Code"));
    assert!(shown(&h, "Row label").contains("(none)"));
    pick(&mut h, "Row label", "Label");
    assert_eq!(
        last_sent(&h, "table.set"),
        Some(json!({"name": "Product", "row_label": "Label"}))
    );
    until(&mut h, "the row label", |h| {
        flagged(h, "is_default_label").is_some()
    });
    assert_eq!(flagged(&h, "is_default_label").as_deref(), Some("Label"));
    pick(&mut h, "Key column", "(none)");
    assert_eq!(
        last_sent(&h, "table.set"),
        Some(json!({"name": "Product", "key_column": null}))
    );
    until(&mut h, "no key column", |h| flagged(h, "is_key").is_none());
}

#[test]
fn the_lists_are_translated() {
    let mut h = model_view("fr");
    assert!(shown(&h, "Colonne clé").contains("Code"));
    pick(&mut h, "Étiquette de ligne", "Colour");
    assert_eq!(
        last_sent(&h, "table.set"),
        Some(json!({"name": "Product", "row_label": "Colour"}))
    );
}

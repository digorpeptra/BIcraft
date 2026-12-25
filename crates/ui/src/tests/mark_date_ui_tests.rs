//! Mark as date table's dialog through the accessibility tree: the table's columns with why one
//! cannot be chosen, the date column chosen at first, Mark runs `table.set`, an error stays.
//! Role: check table date (ui)

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

/// Days(Day, Gap, Twice, Hours, Hole, Label) over three rows: only Day can mark it.
fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute(
        "table.import",
        &json!({"name": "Days", "csv": "Label,Hole,Gap,Twice,Hours,Day\n\
            a,2024-01-01,2024-01-01,2024-01-01,2024-01-01T00:00:00,2024-01-01\n\
            b,,2024-01-02,2024-01-01,2024-01-02T06:00:00,2024-01-02\n\
            c,2024-01-03,2024-01-09,2024-01-02,2024-01-03T00:00:00,2024-01-03\n"}),
    )
    .unwrap();
    s.execute("table.import", &json!({"name": "Other", "csv": "Label\nx\n"}))
        .unwrap();
    s.dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().loaded.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..200 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    steps(h, 3);
}

fn open(h: &mut Harness<'_, App>, table: &str) {
    crate::mark_date_dialog::open(h.state_mut(), Some(table));
    settle(h);
}

/// The column's radio button: whether it is greyed, and its description.
fn column(h: &Harness<'_, App>, name: &str) -> (bool, String) {
    let n = h.get_by_role_and_label(Role::RadioButton, name);
    let n = n.accesskit_node();
    (n.is_disabled(), n.description().unwrap_or_default())
}

#[test]
fn a_column_that_cannot_mark_the_table_says_why() {
    let mut h = app("en-US");
    open(&mut h, "Days");
    for (name, why) in [
        ("Label", "Not a date column"),
        ("Hole", "Has blank values"),
        ("Gap", "Days are missing"),
        ("Twice", "Has the same date more than once"),
        ("Hours", "Its times of day are not all the same"),
    ] {
        assert_eq!(column(&h, name), (true, why.to_string()), "{name}");
        assert!(
            h.query_all_by_label(why).next().is_some(),
            "{name}'s reason is on screen"
        );
    }
    assert!(!column(&h, "Day").0, "Day marks the table");
    assert_eq!(
        h.state().cmd.mark_date.as_ref().unwrap().column.as_deref(),
        Some("Day"),
        "the only column that can is chosen"
    );
}

/// The dialog's verdicts are the command's: each date column refused here is refused there.
#[test]
fn the_dialog_refuses_what_the_command_refuses() {
    let mut h = app("en-US");
    open(&mut h, "Days");
    let mut s = session();
    for name in ["Hole", "Gap", "Twice", "Hours", "Label", "Day"] {
        let r = s.execute(
            "table.set",
            &json!({"name": "Days", "data_category": "Time", "key_column": name}),
        );
        assert_eq!(column(&h, name).0, r.is_err(), "{name}: {r:?}");
    }
}

#[test]
fn mark_runs_the_command_and_says_so() {
    let mut h = app("fr-FR");
    open(&mut h, "Days");
    h.get_by_role_and_label(Role::Button, "Marquer").click_accesskit();
    settle(&mut h);
    let sent = h.state().sent.iter().rev().find(|c| c.id == "table.set");
    assert_eq!(
        sent.map(|c| c.params.clone()),
        Some(json!({"name": "Days", "data_category": "Time", "key_column": "Day"}))
    );
    assert!(h.state().cmd.mark_date.is_none(), "the dialog closes");
    assert_eq!(h.state().status, "Days marquée comme table de dates");
    let key = |h: &Harness<'_, App>| {
        let snap = &h.state().loaded.as_ref().unwrap().snap;
        let cols = snap.pointer("/model/tables/0/columns").and_then(Value::as_array);
        cols.unwrap()
            .iter()
            .find(|c| c["is_key"] == true)
            .map(|c| c["name"].clone())
    };
    assert_eq!(key(&h), Some(json!("Day")));
}

#[test]
fn a_table_without_a_date_column_cannot_be_marked() {
    let mut h = app("en-US");
    open(&mut h, "Other");
    let mark = h.get_by_role_and_label(Role::Button, "Mark");
    assert!(mark.accesskit_node().is_disabled());
    assert_eq!(
        mark.accesskit_node().description().as_deref(),
        Some("No column qualifies")
    );
}

/// Unmark is for a table that is marked; it runs `table.set {data_category: null}`, which clears
/// the key too.
#[test]
fn unmark_takes_the_mark_away() {
    let mut h = app("en-US");
    open(&mut h, "Days");
    let unmark = |h: &Harness<'_, App>| {
        let n = h.get_by_role_and_label(Role::Button, "Unmark");
        let n = n.accesskit_node();
        (n.is_disabled(), n.description().unwrap_or_default())
    };
    assert_eq!(
        unmark(&h),
        (true, "This table is not marked as date table".to_string())
    );
    h.get_by_role_and_label(Role::Button, "Mark").click_accesskit();
    settle(&mut h);
    let days = |h: &Harness<'_, App>| h.state().loaded.as_ref().unwrap().snap["model"]["tables"][0].clone();
    assert_eq!(days(&h)["date_table"], true);
    open(&mut h, "Days");
    h.get_by_label("Marked as date table.");
    assert!(!unmark(&h).0);
    h.get_by_role_and_label(Role::Button, "Unmark").click_accesskit();
    settle(&mut h);
    let sent = h.state().sent.iter().rev().find(|c| c.id == "table.set");
    assert_eq!(
        sent.map(|c| c.params.clone()),
        Some(json!({"name": "Days", "data_category": null}))
    );
    assert!(h.state().cmd.mark_date.is_none(), "the dialog closes");
    assert_eq!(h.state().status, "Days is no longer marked as date table");
    let days = days(&h);
    assert_eq!(days["date_table"], Value::Null);
    let cols = days["columns"].as_array().unwrap();
    assert!(cols.iter().all(|c| c["is_key"] != true), "the key goes with it");
}

/// The answer about a table the reader has left says nothing in the dialog of another.
#[test]
fn an_answer_about_another_table_leaves_the_dialog() {
    use crate::mark_date_dialog::{Step, answer};
    let mut h = app("en-US");
    open(&mut h, "Other");
    answer(
        h.state_mut(),
        Step::Mark("Days".into()),
        Err("no such column".into()),
    );
    let d = h.state().cmd.mark_date.as_ref().expect("the dialog");
    assert_eq!(d.problem, None);
    answer(h.state_mut(), Step::Mark("Days".into()), Ok(json!({})));
    assert!(h.state().cmd.mark_date.is_some());
}

//! A first report made as a newcomer makes it (G46), step by step on an engine session: the
//! places where a walk through the whole path (files, relationships, a date table, measures,
//! visuals, a save) needed a second try, each held by the step that no longer does.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, page_tab, steps};
use super::get_data_ui_tests::{count_sent, last_sent};
use super::harness;
use crate::App;
use crate::get_data::Source;
use crate::shell::Caps;

/// Sales and Customers, both with dates, related on Customer; Targets by Region, a region being
/// on several rows of both; a report of one page with a card.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Day,Shipped,Customer,Amount\n2024-01-15,2024-01-17,1,20\n2024-11-30,2024-12-02,2,30\n2024-12-01,2024-12-02,2,5\n"}),
        ),
        (
            "table.import",
            json!({"name": "Customers", "csv": "Customer,Born,Region\n1,1980-05-02,North\n2,1991-01-09,North\n"}),
        ),
        (
            "table.import",
            json!({"name": "Targets", "csv": "Region,Year,Target\nNorth,2024,10\nNorth,2025,20\n"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Customer]", "to": "Customers[Customer]"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "card", "x": 20, "y": 20, "width": 200, "height": 100}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn empty_app(lang: &str) -> Harness<'static, App> {
    let app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 3);
    h
}

fn app() -> Harness<'static, App> {
    let mut h = empty_app("en-US");
    h.state_mut().open_path(Path::new("shop.pbip"));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 3);
    h
}

fn click_at(h: &mut Harness<'_, App>, at: Pos2) {
    h.hover_at(at);
    h.step();
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    steps(h, 3);
}

/// Without a relationship to the facts a new date table filters nothing: the dialog proposes the
/// one that works, and neither a second path to the same rows nor a second date of a table.
#[test]
fn a_new_date_table_is_related_to_the_facts_by_default() {
    let mut h = app();
    crate::ribbon::invoke(h.state_mut(), "model.add_date_table", json!({}));
    steps(&mut h, 3);
    h.get_by_label("Create").click();
    steps(&mut h, 8);
    let p = last_sent(&h, "model.add_date_table").unwrap();
    assert_eq!(p["relate_to"], json!(["'Sales'[Day]"]));
    assert!(
        h.state().cmd.date_table.is_none(),
        "{:?}",
        h.state().cmd.date_table
    );
    // a second one leaves the dates the first filters alone
    crate::ribbon::invoke(h.state_mut(), "model.add_date_table", json!({}));
    let d = h.state().cmd.date_table.clone().unwrap();
    assert!(d.relate.is_empty(), "{:?}", d.relate);
}

#[test]
fn a_new_measure_shows_no_mistake_then_itself_and_takes_a_format() {
    let mut h = app();
    crate::formula::new_measure(h.state_mut(), Some("Sales".into()));
    let checks = count_sent(&h, "dax.validate");
    for _ in 0..90 {
        h.step();
    }
    assert_eq!(h.state().formula.diagnostics.len(), 0);
    assert_eq!(count_sent(&h, "dax.validate"), checks);
    assert!(h.query_by_label("Total").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.event(egui::Event::Text("Total = SUM(Sales[Amount])".into()));
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 6);
    // its row in the Data pane, its table unrolled
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Total"));
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some("Measure format"))
        .click();
    steps(&mut h, 3);
    h.get_by_label("Thousands (#,0)").click();
    steps(&mut h, 5);
    let p = last_sent(&h, "measure.set").unwrap();
    assert_eq!(
        p,
        json!({"table": "Sales", "name": "Total", "format_string": "#,0"})
    );
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    // a format the model refuses (the measure was removed elsewhere while its text is being changed)
    // is not shown as the measure's
    assert_eq!(h.state().formula.format.as_deref(), Some("#,0"));
    h.state_mut().formula.target.as_mut().unwrap().name = "Gone".into();
    h.state_mut().formula.text.push(' ');
    h.step();
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some("Measure format"))
        .click();
    steps(&mut h, 3);
    h.get_by_label_contains("0.00%").click();
    steps(&mut h, 5);
    assert_eq!(last_sent(&h, "measure.set").unwrap()["name"], "Gone");
    assert_eq!(h.state().formula.format.as_deref(), Some("#,0"));
    assert!(h.state().error.is_some());
}

/// A formula kept with a mistake is not told as a plain success (G1345): the same words say that it was added and that
/// it has a mistake, for a measure, a column and the measure corrected afterwards.
#[test]
fn a_formula_kept_with_a_mistake_is_said_to_have_one() {
    let mut h = app();
    let write = |h: &mut Harness<'_, App>, text: &str| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.step();
        h.event(egui::Event::Text(text.into()));
        steps(h, 2);
        h.key_press(Key::Enter);
        steps(h, 6);
    };
    crate::formula::new_measure(h.state_mut(), Some("Sales".into()));
    steps(&mut h, 3);
    write(&mut h, "Total = SUM(Sales[Nothing])");
    h.get_by_label("Measure added, with a mistake in the formula");
    crate::formula::pick(
        &h.ctx,
        crate::formula::Kind::Measure,
        Some("Sales"),
        "Total",
        true,
    );
    steps(&mut h, 2);
    write(&mut h, "Total = SUM(Sales[Amount])");
    h.get_by_label("Measure changed");
    crate::formula::new_column(h.state_mut(), Some("Sales".into()));
    steps(&mut h, 3);
    write(&mut h, "Twice = Sales[Nothing] * 2");
    h.get_by_label("Column added, with a mistake in the formula");
}

/// A CSV path given under Excel workbook, the source Get data opens on, is read as CSV; Load says
/// which relationships it found.
#[test]
fn a_file_of_another_kind_is_read_as_what_it_is() {
    let dir = crate::tempdir::TempDir::new("ui-first-report");
    let csv = dir.join("stores.csv");
    std::fs::write(&csv, "Customer,City\n1,Lyon\n2,Lille\n").unwrap();
    let mut h = app();
    crate::get_data::open(h.state_mut());
    let d = h.state_mut().cmd.get_data.as_mut().unwrap();
    assert_eq!(d.source, Source::Excel);
    d.path = csv.display().to_string();
    crate::get_data::connect(h.state_mut());
    steps(&mut h, 5);
    assert_eq!(last_sent(&h, "source.navigate").unwrap()["kind"], "csv");
    let d = h.state().cmd.get_data.as_ref().unwrap();
    assert!(d.nav.is_some(), "{:?}", d.problem);
    h.get_by_label("Load").click();
    steps(&mut h, 6);
    assert!(h.state().cmd.get_data.is_none());
    assert_eq!(
        h.state().status,
        "Loaded, with 1 relationship found between the tables"
    );
}

#[test]
fn a_ticked_item_is_previewed() {
    let dir = crate::tempdir::TempDir::new("ui-first-report-nav");
    let json_file = dir.join("shop.json");
    std::fs::write(
        &json_file,
        r#"{"orders": [{"id": 1, "qty": 2}], "stores": [{"name": "North"}]}"#,
    )
    .unwrap();
    let mut h = app();
    crate::get_data::open(h.state_mut());
    let d = h.state_mut().cmd.get_data.as_mut().unwrap();
    d.source = Source::Json;
    d.path = json_file.display().to_string();
    crate::get_data::connect(h.state_mut());
    steps(&mut h, 5);
    let before = count_sent(&h, "query.preview");
    h.get_by_label("Load stores").click();
    steps(&mut h, 4);
    assert_eq!(count_sent(&h, "query.preview"), before + 1);
    let n = h.state().cmd.get_data.as_ref().unwrap().nav.as_ref().unwrap();
    let shown = n.selected.and_then(|i| n.items.get(i)).map(|i| i.name.clone());
    assert_eq!(shown.as_deref(), Some("stores"));
    // unticking leaves the preview where it is
    h.get_by_label("Load stores").click();
    steps(&mut h, 4);
    assert_eq!(count_sent(&h, "query.preview"), before + 1);
}

/// Two columns with repeated values dropped on each other: the dialog opens on them with the
/// cardinality that relates them.
#[test]
fn a_refused_drop_opens_the_dialog_that_relates_the_columns() {
    let mut h = app();
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 3);
    let end = |t: &str| (t.to_string(), "Region".to_string());
    h.state_mut().model_view.dragged = Some([end("Targets"), end("Customers")]);
    h.state_mut().model_view.run = Some((
        "relationship.add",
        json!({"from": "Targets[Region]", "to": "Customers[Region]"}),
    ));
    steps(&mut h, 8);
    let e = h.state().cmd.rel_edit.as_ref().expect("the dialog");
    assert_eq!(e.card, crate::relationships_dialog::Card::ManyToMany);
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert!(h.state().cmd.rel_edit.is_none());
    let rels = h.state().loaded.as_ref().unwrap().snap["model"]["relationships"].clone();
    assert_eq!(rels.as_array().unwrap().len(), 2);
}

/// The bar of a refused command names it as its button does, and goes when the command succeeds.
#[test]
fn the_message_of_a_failure_goes_with_the_next_success() {
    let mut h = app();
    let add = |h: &mut Harness<'_, App>, name: &str| {
        let c = crate::actions::Call {
            id: "measure.add",
            params: json!({"table": "Sales", "name": name, "expression": "1"}),
        };
        h.state_mut().run(c, crate::app::Then::Nothing);
        steps(h, 4);
    };
    add(&mut h, "A");
    add(&mut h, "A");
    let e = h.state().error.clone().expect("a refusal");
    assert!(e.contains("New measure") && !e.contains("measure.add"), "{e}");
    add(&mut h, "B");
    assert_eq!(h.state().error, None);
}

#[test]
fn a_click_beside_the_page_clears_the_selection() {
    let mut h = app();
    let placed = h.state().placed.unwrap();
    let on = placed.rect.min + egui::vec2(100.0, 60.0) * placed.zoom;
    click_at(&mut h, on);
    assert!(h.state().cmd.visual.is_some());
    click_at(&mut h, placed.rect.left_bottom() + egui::vec2(40.0, 30.0));
    assert!(h.state().cmd.visual.is_none());
}

/// A click on the canvas's horizontal scroll bar scrolls, from its very edge: the selection stays.
#[test]
fn a_click_on_the_scroll_bar_under_the_page_keeps_the_selection() {
    let mut h = app();
    h.set_size(egui::vec2(1500.0, 1250.0));
    h.state_mut().view_zoom = Some(crate::app::ViewZoom::Actual);
    steps(&mut h, 4);
    let placed = h.state().placed.unwrap();
    click_at(&mut h, placed.rect.min + egui::vec2(100.0, 60.0));
    let picked = h.state().cmd.visual.clone().expect("the card");
    // the bar is at the canvas's foot, over the page tabs; its handle is at its left
    let foot = page_tab(&h, "Page 1").min.y;
    let scrolled = (0..30).rev().any(|up| {
        let visual = std::slice::from_ref(&picked.visual);
        crate::canvas::select(h.state_mut(), &picked.page, visual);
        click_at(&mut h, egui::pos2(placed.rect.min.x + 632.0, foot - up as f32));
        steps(&mut h, 5);
        h.state().placed.unwrap().rect.min.x < placed.rect.min.x
    });
    assert!(scrolled, "no scroll bar found");
    assert_eq!(h.state().cmd.visual, Some(picked));
}

/// A data file opened as a report: said what to do, in the app's language and with no broken
/// document; with a model open, Get data reads it.
#[test]
fn a_data_file_opened_leads_to_get_data() {
    let dir = crate::tempdir::TempDir::new("ui-first-report-open");
    let csv = dir.join("stores.csv");
    std::fs::write(&csv, "Store,City\nA,Lyon\n").unwrap();
    let mut h = empty_app("fr-FR");
    h.state_mut().open_path(&csv);
    steps(&mut h, 3);
    let e = h.state().error.clone().expect("what to do");
    assert!(
        e.contains("stores.csv") && e.contains("Obtenir des données"),
        "{e}"
    );
    assert_eq!(h.state().window_title(), "BIcraft");
    let mut h = app();
    h.state_mut().open_path(&csv);
    steps(&mut h, 5);
    assert!(
        h.state().window_title().contains("Shop") || h.state().window_title().contains("shop"),
        "{}",
        h.state().window_title()
    );
    assert!(h.state().cmd.get_data.as_ref().unwrap().nav.is_some());
}

#[test]
fn typing_replaces_the_name_of_a_page_being_renamed() {
    let mut h = app();
    let tab = page_tab(&h, "Page 1");
    h.get_all_by_label("Page 1")
        .find(|n| n.rect() == tab)
        .unwrap()
        .focus();
    h.step();
    h.key_press(Key::F2);
    steps(&mut h, 3);
    assert!(h.state().page_tabs.renaming.is_some());
    steps(&mut h, 2);
    h.event(egui::Event::Text("Overview".into()));
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 5);
    let p = last_sent(&h, "page.rename").expect("renamed");
    assert_eq!(p["display_name"], Value::from("Overview"), "{p}");
}

/// Save As says where the file is, as the other exports do.
#[test]
fn a_saved_copy_is_named() {
    let dir = crate::tempdir::TempDir::new("ui-first-report-save");
    let to = dir.join("Copy.pbip");
    let mut h = app();
    let task = crate::backstage::Task::SaveAs;
    let c = crate::actions::file_save_as(&to.display().to_string());
    h.state_mut().run(c, crate::app::Then::Output(task.id()));
    let mut bs = crate::backstage::Backstage::new(crate::backstage::Page::Export);
    bs.task = task;
    h.state_mut().backstage = Some(bs);
    steps(&mut h, 6);
    h.get_by_label_contains(&format!("Written: {}", to.display()));
}

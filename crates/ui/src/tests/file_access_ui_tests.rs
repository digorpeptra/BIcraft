//! Refresh of a report opened again, whose files the engine may not read until a folder is allowed
//! ([`crate::file_access`]), on an engine session.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell_for, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;
use crate::source::Origin;
use crate::tempdir::TempDir;

/// `Shop.pbip` in `dir`, whose one table reads `dir/orders.csv`, open as after a restart.
fn reopened(dir: &TempDir) -> Harness<'static, App> {
    reopened_in(dir, "en-US")
}

/// [`reopened`], the window in `lang`. A chart shows the table.
fn reopened_in(dir: &TempDir, lang: &str) -> Harness<'static, App> {
    let csv = dir.join("orders.csv");
    std::fs::write(&csv, "Product,Amount\nMug,20\nLamp,30\n").unwrap();
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    let nav = s.execute("source.navigate", &json!({"path": csv})).unwrap();
    let load =
        json!({"tables": [{"name": "orders", "m": nav["items"][0]["m"]}], "data_root": nav["data_root"]});
    s.execute("source.load", &load).unwrap();
    s.execute("report.new", &json!({})).unwrap();
    let fields = json!([{"role": "Category", "field": "orders[Product]"}, {"role": "Y", "field": "Sum(orders[Amount])"}]);
    let chart = json!({"page": "Page 1", "visual_type": "clusteredColumnChart", "x": 20, "y": 20, "width": 400,
                       "height": 300, "fields": fields});
    s.execute("visual.add", &chart).unwrap();
    let pbip = dir.join("Shop.pbip");
    s.execute("file.save_as", &json!({"path": pbip})).unwrap();
    let shell = engine_shell_for(Caps::DESKTOP, |o| {
        let mut s = Session::new();
        if let Origin::Local { path, .. } = o {
            s.execute("file.open", &json!({"path": path})).unwrap();
        }
        s
    });
    let mut app = App::new(lang, shell).with_sync_render();
    let other = dir.path().to_path_buf();
    app.shell.pick_folder = Some(Box::new(move |_, slot| {
        *slot.borrow_mut() = Some(Some(other.clone()));
    }));
    app.open_path(Path::new(&pbip));
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 10);
    h
}

fn refresh(h: &mut Harness<'_, App>) {
    crate::ribbon::invoke(h.state_mut(), "model.refresh", json!({}));
    steps(h, 6);
}

fn rows(h: &Harness<'_, App>) -> Option<Value> {
    let (_, v) = h.state().cmd.told.as_ref()?;
    v.pointer("/tables/0/rows").cloned()
}

#[test]
fn a_refresh_asks_for_the_folder_of_its_files_once() {
    let dir = TempDir::new("ui-file-access");
    let mut h = reopened(&dir);
    refresh(&mut h);
    let ask = h.state().cmd.file_access.clone().expect("the question");
    let folder = ask.folder.expect("the folder of orders.csv");
    assert_eq!(Path::new(&folder), dir.path());
    assert!(rows(&h).is_none());
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 6);
    assert_eq!(rows(&h), Some(json!(2)));
    h.state_mut().cmd.told = None;
    refresh(&mut h);
    assert!(h.state().cmd.file_access.is_none() && h.state().cmd.result.is_none());
    assert_eq!(rows(&h), Some(json!(2)));
}

#[test]
fn a_refused_folder_leaves_the_report_as_it_was_and_another_can_be_chosen() {
    let dir = TempDir::new("ui-file-access-other");
    let mut h = reopened(&dir);
    refresh(&mut h);
    h.get_by_label("Cancel").click();
    steps(&mut h, 4);
    assert!(h.state().cmd.file_access.is_none() && h.state().cmd.result.is_none());
    refresh(&mut h);
    h.get_by_label("Choose a folder…").click();
    steps(&mut h, 6);
    assert_eq!(rows(&h), Some(json!(2)));
}

/// Rows of the chart, once it has any.
fn charted(h: &Harness<'_, App>) -> Option<u64> {
    h.state().loaded.as_ref()?.snap["report"]["pages"][0]["visuals"][0]["data_state"]["rows"].as_u64()
}

/// A project saved without its rows, as 0.14 did, says so before anything is asked of it, and its
/// button leads to them (#50).
fn loads_from_the_status_bar(name: &str, lang: &str, said: &str, refresh: &str, allow: &str) {
    let dir = TempDir::new(name);
    let mut h = reopened_in(&dir, lang);
    assert_eq!(charted(&h), None);
    assert_eq!(crate::data_age::label(h.state()).as_deref(), Some(said));
    h.get_by_label(said).click();
    steps(&mut h, 4);
    let folder = dir.path().display().to_string();
    assert!(
        h.query_by_label_contains(&folder).is_some(),
        "the folder is named"
    );
    h.get_by_label(refresh).click();
    steps(&mut h, 6);
    assert_eq!(charted(&h), None, "nothing is read before the user agrees");
    h.get_by_label(allow).click();
    steps(&mut h, 10);
    assert_eq!(charted(&h), Some(2));
    assert_ne!(crate::data_age::label(h.state()).as_deref(), Some(said));
}

#[test]
fn a_project_over_files_says_that_its_data_is_not_loaded() {
    loads_from_the_status_bar(
        "ui-file-age",
        "en-US",
        "Data not loaded",
        "Refresh…",
        "Allow and refresh",
    );
}

#[test]
fn a_project_over_files_says_it_in_french() {
    loads_from_the_status_bar(
        "ui-file-age-fr",
        "fr-FR",
        "Données non chargées",
        "Actualiser…",
        "Autoriser et actualiser",
    );
}

//! Refresh of a report opened again, whose files the engine may not read until a folder is allowed
//! ([`crate::file_access`]), on an engine session.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell_for, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;
use crate::source::{Origin, Running, Server, Update};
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
    opened(dir, &pbip, lang)
}

/// The project `pbip` of `dir` open in a window.
fn opened(dir: &TempDir, pbip: &Path, lang: &str) -> Harness<'static, App> {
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
    app.open_path(pbip);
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
fn loads_from_the_status_bar(name: &str, lang: &str, said: &str, allow: &str) {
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
    assert_eq!(charted(&h), None, "nothing is read before the user agrees");
    h.get_by_label(allow).click();
    steps(&mut h, 10);
    assert!(h.state().cmd.file_access.is_none(), "asked once");
    assert_eq!(charted(&h), Some(2));
    assert_ne!(crate::data_age::label(h.state()).as_deref(), Some(said));
}

#[test]
fn a_project_over_files_says_that_its_data_is_not_loaded() {
    loads_from_the_status_bar("ui-file-age", "en-US", "Data not loaded", "Allow and refresh");
}

#[test]
fn a_project_over_files_says_it_in_french() {
    loads_from_the_status_bar(
        "ui-file-age-fr",
        "fr-FR",
        "Données non chargées",
        "Autoriser et actualiser",
    );
}

/// Another folder than the one named can be chosen in the same question.
#[test]
fn the_status_bar_takes_another_folder() {
    let dir = TempDir::new("ui-file-age-other");
    let mut h = reopened(&dir);
    h.get_by_label("Data not loaded").click();
    steps(&mut h, 4);
    h.get_by_label("Choose a folder…").click();
    steps(&mut h, 10);
    assert_eq!(charted(&h), Some(2));
}

/// The DAX query view leads to the rows as the Data view does, without the engine's words (G815).
#[test]
fn a_dax_query_over_rows_not_loaded_offers_to_load_them() {
    let dir = TempDir::new("ui-file-dax");
    let mut h = reopened(&dir);
    h.state_mut().show_tab(crate::app::Tab::Query);
    steps(&mut h, 3);
    let l = h.state().lang;
    h.state_mut().cmd.dax_query.add(l, "EVALUATE orders".into());
    crate::dax_query::run(h.state_mut());
    steps(&mut h, 6);
    assert!(h.query_by_label_contains("data_root").is_none());
    h.get_by_label("Load data").click();
    steps(&mut h, 6);
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 6);
    assert_eq!(rows(&h), Some(json!(2)));
}

/// The Reading view of the desktop app has the way to the rows (G815).
#[test]
fn the_reading_view_leads_to_the_missing_rows() {
    let dir = TempDir::new("ui-file-reading");
    let mut h = reopened(&dir);
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
    steps(&mut h, 4);
    h.get_by_label("Data not loaded").click();
    steps(&mut h, 4);
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 10);
    assert_eq!(charted(&h), Some(2));
    assert!(
        h.query_by_label_contains("Data read").is_none(),
        "a reader is told of rows that are missing, not of their age"
    );
}

/// `bicraft-cli view` cannot allow a folder: its page says how to start it again (G815).
#[test]
fn the_page_of_a_file_says_how_to_give_the_folder() {
    let dir = TempDir::new("ui-file-page");
    let mut h = reopened(&dir);
    h.state_mut().shell.no_commands = true;
    h.state_mut().shell.pick_folder = None;
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
    steps(&mut h, 4);
    h.get_by_label("Data not loaded").click();
    steps(&mut h, 4);
    h.get_by_label_contains("--data-root");
    let refresh = h.get_by_role_and_label(egui::accesskit::Role::Button, "Refresh");
    assert!(refresh.accesskit_node().is_disabled());
}

/// Files and a source to allow are one question (G618).
#[test]
fn files_and_a_database_are_allowed_in_one_question() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let dir = TempDir::new("ui-file-both");
    drop(reopened(&dir));
    let pbip = dir.join("Shop.pbip");
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbip})).unwrap();
    let m = format!(
        "let Source = OData.Feed(\"{}\", null, [Implementation=\"2.0\"]), \
         T = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data], \
         Kept = Table.SelectColumns(T, {{\"ID\"}}) in Kept",
        srv.url("/odata/")
    );
    let load = json!({"tables": [{"name": "Products", "m": m}], "allow_connectors": ["odata"]});
    s.execute("source.load", &load).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    let mut h = opened(&dir, &pbip, "en-US");
    refresh(&mut h);
    let state = &h.state().cmd;
    assert!(state.data_age.open && state.file_access.is_none(), "one question");
    h.get_by_label_contains(&srv.url(""));
    h.get_by_label_contains(&dir.path().display().to_string());
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 8);
    assert!(!h.state().cmd.data_age.open && h.state().cmd.file_access.is_none());
    let (_, v) = h
        .state()
        .cmd
        .told
        .clone()
        .expect("the status bar tells the refresh");
    assert_eq!(v["tables"].as_array().map(Vec::len), Some(2), "{v}");
}

/// An editor's page of a server picks no folder: the one the report names is offered, and the refresh reads it.
#[test]
fn an_editors_page_allows_the_folder_the_report_names() {
    let dir = TempDir::new("ui-file-access-served");
    drop(reopened(&dir));
    let root = dir.path().to_path_buf();
    let mut shell = engine_shell_for(Caps::BROWSER, move |o| {
        let mut s = Session::server(bicraft_engine::ServerConfig::new(&root).unwrap());
        if let Origin::Workspace { file, .. } = o {
            s.execute("file.open", &json!({"path": file})).unwrap();
        }
        s
    });
    // the page's own tab: the server says who asks, and nothing is open
    let files = std::mem::replace(
        &mut shell.start_source,
        Box::new(|_, _| Running::Driven(Box::new(super::Idle))),
    );
    shell.start_source = Box::new(move |o, link| match o {
        Origin::Workspace { .. } => files(o, link),
        _ => {
            link.send(Update::Connected {
                access: "editor".into(),
            });
            Running::Driven(Box::new(super::Idle))
        }
    });
    shell.workspace = Some("w".into());
    shell.ws_tabs = true;
    shell.asked_file = Some("Shop.pbip".into());
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_origin(Origin::Remote(Server {
        url: "http://127.0.0.1:1".into(),
        workspace: "w".into(),
        token: String::new(),
    }));
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 10);
    assert!(h.state().workspace_doc("Shop.pbip").is_some());
    refresh(&mut h);
    assert!(rows(&h).is_none(), "nothing is read before the user agrees");
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 8);
    // (over HTTP the folder is the workspace's own, a relative one: this session refuses the whole path)
    let sent = h.state().sent.last().unwrap();
    assert_eq!(sent.id, "model.refresh");
    let folder = sent.params["data_root"].as_str().unwrap();
    assert_eq!(Path::new(folder), dir.path());
}

//! The empty states: a model with no tables offers Get data and Enter data where its tables would
//! be, an empty page says how to add a visual.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::app::Tab;
use crate::shell::Caps;

const NO_TABLES: &str = "The model has no tables yet";
const PICK: &str =
    "Pick a visual in the Visualizations pane, or drag a field from the Data pane onto the page.";

fn session(calls: &[(&str, Value)]) -> Session {
    let mut s = Session::new();
    for (id, p) in calls {
        s.execute(id, p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(make: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h
}

fn empty_model() -> Session {
    session(&[("model.new", json!({"name": "Empty"})), ("report.new", json!({}))])
}

fn one_table() -> Session {
    session(&[
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": r#"#table({"A"}, {{1}})"#}}),
        ),
        ("report.new", json!({})),
    ])
}

#[test]
fn a_model_without_tables_offers_get_data_and_enter_data_in_every_view() {
    let mut h = app(empty_model);
    for tab in [Tab::Report, Tab::Data, Tab::Model] {
        h.state_mut().show_tab(tab);
        steps(&mut h, 6);
        assert!(h.query_all_by_label(NO_TABLES).next().is_some(), "{tab:?}");
        assert!(h.query_by_label(PICK).is_none(), "{tab:?}");
        // the view's own button, drawn after the ribbon's where the ribbon has one
        h.get_all_by_label("Enter data").last().unwrap().click();
        steps(&mut h, 6);
        assert!(h.state().cmd.enter_data.is_some(), "{tab:?}");
        h.state_mut().cmd.enter_data = None;
        steps(&mut h, 3);
        h.get_all_by_label("Get data").last().unwrap().click();
        steps(&mut h, 6);
        assert!(h.state().cmd.get_data.is_some(), "{tab:?}");
        h.state_mut().cmd.get_data = None;
        steps(&mut h, 3);
    }
}

#[test]
fn an_empty_page_says_how_to_add_a_visual_until_it_has_one() {
    let mut h = app(one_table);
    h.get_by_label(PICK);
    assert!(h.query_by_label(NO_TABLES).is_none());
    crate::ribbon::invoke(h.state_mut(), "visual.add", json!({}));
    steps(&mut h, 6);
    assert!(h.query_by_label(PICK).is_none());
}

/// A server workspace whose session has no file yet: nothing is said about a file or its model, and
/// the workspace's files are one click away; a frame that only shows a report has no such button.
#[test]
fn a_workspace_without_an_open_file_leads_to_its_files() {
    let open = || {
        let mut shell = engine_shell(Caps::BROWSER, Session::new);
        shell.workspace = Some("ws1".into());
        shell.ws_tabs = true;
        let mut app = App::new("en-US", shell);
        app.open_server(crate::source::Server {
            url: String::new(),
            workspace: "ws1".into(),
            token: String::new(),
        });
        let mut h = harness(app, (1280.0, 800.0));
        steps(&mut h, 5);
        h
    };
    let mut h = open();
    h.get_by_label("Nothing open");
    assert!(h.query_by_label("No report in this file").is_none());
    h.get_by_label("Open a file…").click();
    steps(&mut h, 4);
    h.get_by_label("Sales.pbix");

    let mut h = open();
    h.state_mut().chrome = crate::reading::Chrome::Report {
        tabs: true,
        fixed: true,
    };
    steps(&mut h, 3);
    h.get_by_label("Nothing open");
    assert!(h.query_by_label("Open a file…").is_none());
}

/// The viewer has no File view: a reader connected from the desktop app picks among the
/// workspace's reports where the report would be.
#[test]
fn a_reader_with_nothing_open_picks_a_report_of_the_workspace() {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, Session::new));
    app.open_server(crate::source::Server {
        url: "http://127.0.0.1:7878".into(),
        workspace: "ws1".into(),
        token: String::new(),
    });
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 5);
    h.state_mut().chrome = crate::reading::Chrome::Viewer;
    steps(&mut h, 4);
    assert!(h.query_by_label("notes.txt").is_none());
    h.get_by_label("Sales.pbix").click();
    steps(&mut h, 2);
    let opened = h.state().sent.iter().find(|c| c.id == "file.open").cloned();
    let path = opened.map(|c| c.params["path"].clone());
    assert_eq!(path, Some("reports/Sales.pbix".into()));
}

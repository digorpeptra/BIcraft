//! The age of a project's rows in the window ([`crate::data_age`]), on an engine session over the
//! test OData service: loaded from the dialog, said in the status bar, removed.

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

/// `Shop.pbip` in `dir`, whose one table reads `feed`, opened as a colleague's: without its rows.
fn opened(dir: &TempDir, feed: &str) -> Harness<'static, App> {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    let m = format!(
        "let Source = OData.Feed(\"{feed}\", null, [Implementation=\"2.0\"]), \
         T = Source{{[Name=\"Products\",Signature=\"table\"]}}[Data], \
         Kept = Table.SelectColumns(T, {{\"ID\"}}) in Kept"
    );
    let load = json!({"tables": [{"name": "Products", "m": m}], "allow_connectors": ["odata"]});
    s.execute("source.load", &load).unwrap();
    let pbip = dir.join("Shop.pbip");
    s.execute("file.save_as", &json!({"path": pbip})).unwrap();
    opened_at(&pbip)
}

/// The project `pbip` open in a window.
fn opened_at(pbip: &Path) -> Harness<'static, App> {
    let shell = engine_shell_for(Caps::DESKTOP, |o| {
        let mut s = Session::new();
        if let Origin::Local { path, .. } = o {
            s.execute("file.open", &json!({"path": path})).unwrap();
        }
        s
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(pbip);
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 10);
    h
}

fn refresh(h: &mut Harness<'_, App>) {
    crate::ribbon::invoke(h.state_mut(), "model.refresh", json!({}));
    steps(h, 8);
}

fn said(h: &Harness<'_, App>) -> String {
    crate::data_age::label(h.state()).unwrap_or_default()
}

/// The rows the last refresh read, which the status bar says when all went well.
fn rows(h: &Harness<'_, App>) -> Option<Value> {
    assert!(h.state().cmd.result.is_none(), "no window to close");
    let (_, v) = h.state().cmd.told.as_ref()?;
    v.pointer("/tables/0/rows").cloned()
}

#[test]
fn a_project_over_a_web_source_offers_to_load_it_once_and_tells_its_age() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let dir = TempDir::new("ui-data-age");
    let mut h = opened(&dir, &srv.url("/odata/"));
    let asked = srv.seen().len();
    h.get_by_label("Data not loaded").click();
    steps(&mut h, 4);
    assert!(
        h.query_by_label_contains(&srv.url("")).is_some(),
        "the source is named"
    );
    assert_eq!(
        srv.seen().len(),
        asked,
        "nothing is asked before the user allows it"
    );
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 8);
    assert!(rows(&h).is_some());
    assert!(said(&h).starts_with("Data read 20"), "{}", said(&h));
    assert!(h.query_by_label_contains("Data read 20").is_some());

    // F5 asks no more while the report is open
    h.state_mut().cmd.told = None;
    refresh(&mut h);
    assert!(!h.state().cmd.data_age.open && rows(&h).is_some());

    h.get_by_label_contains("Data read 20").click();
    steps(&mut h, 4);
    h.get_by_label("Remove the kept data").click();
    steps(&mut h, 8);
    assert_eq!(said(&h), "Data not loaded");
    assert!(!dir.join("Shop.SemanticModel/.pbi/bicraft-data.bin").exists());
}

#[test]
fn a_refused_refresh_asks_and_cancel_leaves_everything_as_it_was() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let dir = TempDir::new("ui-data-age-cancel");
    let mut h = opened(&dir, &srv.url("/odata/"));
    let asked = srv.seen().len();
    refresh(&mut h);
    assert!(h.state().cmd.data_age.open);
    h.get_by_label("Cancel").click();
    steps(&mut h, 4);
    assert!(!h.state().cmd.data_age.open && h.state().cmd.result.is_none());
    assert_eq!(srv.seen().len(), asked);
}

/// Desktop's rows of a table whose query is another now, over a source nobody allowed: they are shown, and the
/// status bar says that they are out of date until the refresh (gap G706).
#[test]
fn rows_older_than_the_model_are_said_until_the_refresh() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let dir = TempDir::new("ui-data-age-older");
    drop(opened(&dir, &srv.url("/odata/")));
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap();
    // a project with a `cache.abf`, as Desktop saves one
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": dir.join("Shop.pbip")}));
    run(&mut s, "model.refresh", json!({"allow_connectors": ["odata"]}));
    let pbix = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix}));
    let project = dir.join("older/Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": project}));
    let mut h = opened_at(&project);
    assert_eq!(said(&h), "", "Desktop's rows are the model's");
    // the step a colleague added, without its rows
    let table = dir.join("older/Shop.SemanticModel/definition/tables/Products.tmdl");
    let text = std::fs::read_to_string(&table).unwrap();
    let edited = text.replace("in Kept", ", Same = Kept in Same");
    assert_ne!(text, edited);
    std::fs::write(&table, edited).unwrap();
    drop(h);
    h = opened_at(&project);
    assert_eq!(said(&h), "Data out of date");
    h.get_by_label("Data out of date").click();
    steps(&mut h, 4);
    assert!(
        h.query_by_label_contains("Products: its query changed since")
            .is_some()
    );
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 8);
    assert!(said(&h).starts_with("Data read 20"), "{}", said(&h));
}

/// A PBIX over a web source asks as a project does, and an answer that is remembered outlives the window: no question is
/// asked until the report is told to ask again, or names another source.
#[test]
fn a_pbix_asks_for_its_sources_and_remembers_the_answer() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let dir = TempDir::new("ui-data-age-pbix");
    drop(opened(&dir, &srv.url("/odata/")));
    let pbix = dir.join("Shop.pbix");
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": dir.join("Shop.pbip")}))
        .unwrap();
    s.execute("model.refresh", &json!({"allow_connectors": ["odata"]}))
        .unwrap();
    s.execute("file.save_as", &json!({"path": pbix})).unwrap();

    let mut h = opened_at(&pbix);
    refresh(&mut h);
    assert!(h.state().cmd.data_age.open && h.state().cmd.result.is_none());
    assert!(
        h.query_by_label_contains(&srv.url("")).is_some(),
        "the source is named"
    );
    h.get_by_label("Remember for this report").click();
    steps(&mut h, 2);
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 8);
    assert!(rows(&h).is_some());
    let prefs = h.state().prefs.to_json();
    drop(h);

    // the program is started again
    let again = |prefs: &Value| {
        let mut h = opened_at(&pbix);
        h.state_mut().prefs = crate::prefs::Prefs::from_json(prefs);
        refresh(&mut h);
        h
    };
    let mut h = again(&prefs);
    assert!(!h.state().cmd.data_age.open && rows(&h).is_some());
    crate::source_settings::open(h.state_mut());
    steps(&mut h, 4);
    h.get_by_label("Ask again").click();
    steps(&mut h, 4);
    let forgotten = h.state().prefs.to_json();
    drop(h);
    assert!(again(&forgotten).state().cmd.data_age.open);

    // allowed for another address: the one of this report was not
    let mut other = prefs.clone();
    other["allowed"][0]["sources"][0]["source"] = json!("https://elsewhere.example/odata/");
    assert!(again(&other).state().cmd.data_age.open);
}

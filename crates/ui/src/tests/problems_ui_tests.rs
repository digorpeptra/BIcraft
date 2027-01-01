//! The Problems pane (G209) through the accessibility tree (egui_kittest, no GPU), over an engine
//! session: the status bar opens it, it lists `model.analyze`'s findings errors first, a click
//! selects the visual or the measure, an edit runs the checks again once the edits settle, and the
//! pane speaks French.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps, wait};
use super::harness;
use crate::App;
use crate::app::Tab;
use crate::model_view::Sel;
use crate::shell::Caps;

/// Sales with a measure holding both format strings (as a file can), and page `Overview` with a
/// card sticking out of its right edge.
fn session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Amount"}, {{"North", 100}, {"South", 50}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])",
                   "format_string_definition": "\"0.0\""}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute("page.rename", &json!({"page": first, "display_name": "Overview"}))
        .unwrap();
    s.execute(
        "visual.add",
        &json!({"page": "Overview", "visual_type": "card", "x": 1200, "y": 20, "width": 300,
                "height": 120, "fields": [{"role": "Values", "field": "[Total]"}]}),
    )
    .unwrap();
    let m = s.model.as_mut().unwrap();
    let t = m.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    t.measures[0].format_string = Some("0".into());
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h
}

fn rules(h: &Harness<'_, App>) -> Vec<String> {
    h.state()
        .cmd
        .problems
        .findings
        .iter()
        .map(|f| f["rule_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn open(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
        .click();
    wait(h, "the first analysis", |h| {
        h.state().cmd.problems.analysed.is_some()
    });
}

#[test]
fn the_status_bar_opens_the_pane_and_a_click_selects_the_object() {
    let mut h = app("en-US");
    assert!(!h.state().cmd.problems.open);
    open(&mut h, "Problems");
    assert!(h.state().cmd.problems.open);
    let found = rules(&h);
    // errors first
    assert_eq!(
        found,
        ["MODEL_STATIC_AND_DYNAMIC_FORMAT", "REPORT_VISUAL_OFF_PAGE"],
        "{:#?}",
        h.state().cmd.problems.findings
    );
    assert!(
        h.state()
            .sent
            .iter()
            .any(|c| c.id == "model.analyze" && c.params["default_rules"] == json!(false))
    );
    // the counts, in the status bar and at the pane's top
    assert_eq!(h.get_all_by_label_contains("1 errors").count(), 2);
    let row = h.get_by_label_contains("Error: measure [Total] has the static format string");
    assert_eq!(row.accesskit_node().role(), egui::accesskit::Role::Button);
    // a click on the visual's row shows its page and selects it
    h.get_by_label_contains("Warning: page \"Overview\"").click();
    steps(&mut h, 4);
    assert_eq!(h.state().tab, Tab::Report);
    let card = h
        .state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/visuals/0/name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    assert!(card.is_some());
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.clone()),
        card,
        "the card is selected"
    );
    // a click on the measure's row selects it in the Model view
    h.get_by_label_contains("Error: measure [Total]").click();
    steps(&mut h, 4);
    assert_eq!(h.state().tab, Tab::Model);
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Measure {
            table: "Sales".into(),
            name: "Total".into()
        })
    );
}

#[test]
fn an_edit_runs_the_checks_again_once_the_edits_settle() {
    let mut h = app("en-US");
    open(&mut h, "Problems");
    let before = h.state().cmd.problems.analysed.map(|a| a.0);
    let fix: Value = h.state().cmd.problems.findings[0]["fix"].clone();
    assert_eq!(fix["command"], "measure.set", "{fix}");
    let id = crate::registry::find("measure.set").unwrap().id;
    h.state_mut().run(
        crate::actions::Call {
            id,
            params: fix["params"].clone(),
        },
        crate::app::Then::Nothing,
    );
    wait(&mut h, "the analysis of the edit", |h| {
        h.state().cmd.problems.analysed.map(|a| a.0) != before && !h.state().cmd.problems.busy()
    });
    assert_eq!(rules(&h), ["REPORT_VISUAL_OFF_PAGE"]);
    // the best-practice rules join on request
    h.get_by_label("Include best-practice rules").click();
    wait(&mut h, "the analysis with best practices", |h| {
        h.state().cmd.problems.analysed.is_some_and(|a| a.1)
    });
    assert!(rules(&h).len() > 1, "{:?}", rules(&h));
}

/// The status bar counts what the pane found; once the report changed with the pane closed, that count is of another
/// report, and goes (gap G510).
#[test]
fn a_count_of_problems_does_not_outlive_the_report_it_is_of() {
    let mut h = app("en-US");
    open(&mut h, "Problems");
    wait(&mut h, "the checks", |h| !rules(h).is_empty());
    crate::problems_pane::toggle(h.state_mut());
    steps(&mut h, 3);
    let said = |h: &Harness<'_, App>| crate::problems_pane::status_text(h.state());
    assert!(said(&h).contains("warnings"), "{}", said(&h));
    let p = json!({"table": "Sales", "name": "Total", "description": "All of it"});
    crate::panes::exec(h.state_mut(), "measure.set", p);
    steps(&mut h, 6);
    assert_eq!(said(&h), "Problems");
}

#[test]
fn the_pane_speaks_french() {
    let mut h = app("fr-FR");
    open(&mut h, "Problèmes");
    h.get_by_label("Inclure les règles de bonnes pratiques");
    assert_eq!(h.get_all_by_label_contains("1 erreurs").count(), 2);
    h.get_by_label_contains("Erreur : ").click();
}

/// Sales with a measure naming a column that is not there, a query naming a step that is not
/// there, a one-to-one relationship filtering one way, and a card bound to the measure.
fn broken() -> Session {
    let mut s = session();
    let targets = r#"#table({"Region"}, {{"North"}, {"South"}})"#;
    for (id, p) in [
        (
            "table.add",
            json!({"name": "Targets", "partition": {"source_type": "m", "expression": targets}}),
        ),
        (
            "column.add",
            json!({"table": "Targets", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Region]", "to": "Targets[Region]", "from_cardinality": "one",
                   "to_cardinality": "one"}),
        ),
        (
            "expression.add",
            json!({"name": "Bad", "expression": "let a = 1 in Missing", "force": true}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Broken", "expression": "SUM(Sales[Gone])", "force": true}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let m = s.model.as_mut().unwrap();
    m.relationships[0].cross_filtering_behavior = None;
    s
}

#[test]
fn the_pane_lists_what_the_model_and_report_checks_say() {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, broken)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    open(&mut h, "Problems");
    let sent: Vec<&str> = h.state().sent.iter().map(|c| c.id).collect();
    for id in ["model.analyze", "model.validate", "report.validate"] {
        assert!(sent.contains(&id), "{sent:?}");
    }
    // the DAX error leads to its measure
    h.get_by_label_contains("Gone").click();
    steps(&mut h, 4);
    assert_eq!(h.state().tab, Tab::Model);
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Measure {
            table: "Sales".into(),
            name: "Broken".into()
        })
    );
    // the relationship Power BI refuses
    h.get_by_label_contains("cross filter in both directions").click();
    steps(&mut h, 4);
    assert_eq!(h.state().model_view.sel, Some(Sel::Rel(0)));
    // the query with a name that is not there opens in the editor
    h.get_by_label_contains("Missing").click();
    steps(&mut h, 4);
    assert!(h.state().cmd.pq.is_some(), "the Power Query editor");
}

#[test]
fn old_links_to_the_validation_view_open_the_pane() {
    // the view rail no longer has it
    let mut h = app("en-US");
    assert!(h.query_by_label("Validation view").is_none());
    h.state_mut().show_tab(Tab::Validation);
    steps(&mut h, 4);
    assert!(h.state().cmd.problems.open);
    assert_eq!(h.state().tab, Tab::Report);
    // a window left on the view opens with the pane
    let mut shell = engine_shell(Caps::DESKTOP, session);
    let stored = Rc::new(RefCell::new(json!({"tab": "validation"})));
    shell.prefs = Some(Box::new(super::MemStore(stored)));
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    assert!(h.state().cmd.problems.open);
    assert_eq!(h.state().tab, Tab::Report);
}

//! The Problems pane (G209) through the accessibility tree (egui_kittest, no GPU), over an engine
//! session: the status bar opens it, it lists `model.analyze`'s findings errors first, a click
//! selects the visual or the measure, an edit runs the checks again once the edits settle, and the
//! pane speaks French.

use std::path::Path;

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

#[test]
fn the_pane_speaks_french() {
    let mut h = app("fr-FR");
    open(&mut h, "Problèmes");
    h.get_by_label("Inclure les règles de bonnes pratiques");
    assert_eq!(h.get_all_by_label_contains("1 erreurs").count(), 2);
    h.get_by_label_contains("Erreur : ").click();
}

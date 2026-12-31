//! The Power Query editor's live preview (G120), through the accessibility tree on an engine
//! session: the rows of a formula while it is typed, what a wrong one keeps on screen, what leaves
//! the query as it is, and a query over a connector that is not run.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::pq_editor::Editor;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

const SALES: &str = "let\n    Source = #table(type table [Product = text, Qty = Int64.Type], {{\"Bike\", 2}, {\"Car\", 1}, {\"Pen\", 9}}),\n    Kept = Table.SelectRows(Source, each [Qty] > 0)\nin\n    Kept";
const ORDERS: &str = "let\n    Source = Sql.Database(\"nowhere.invalid\", \"Shop\"),\n    Kept = Source{[Schema = \"dbo\", Item = \"Orders\"]}[Data]\nin\n    Kept";
const FIELD: &str = "Formula of the step";
const TYPED: &str = "These rows are those of the formula as typed, not applied yet.";

fn sales() -> Session {
    with(SALES)
}

fn orders() -> Session {
    with(ORDERS)
}

fn with(m: &str) -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("expression.add", json!({"name": "Query", "expression": m})),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The editor open on the query of `session`, its last step's preview read.
fn opened(session: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    until(&mut h, "the report", |a| a.shown.is_some() && a.loaded.is_some());
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 3);
    h.get_by_label("Transform data").click();
    until(&mut h, "the preview", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy && e.preview.is_some())
    });
    h
}

fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..600 {
        if done(h.state()) {
            steps(h, 2);
            return;
        }
        h.step();
    }
    panic!("never: {what}");
}

fn editor<'a>(h: &'a Harness<'_, App>) -> &'a Editor {
    h.state().cmd.pq.as_ref().expect("the editor is open")
}

fn type_formula(h: &mut Harness<'_, App>, text: &str) {
    let field = |role: Role, name: Option<String>| {
        matches!(role, Role::TextInput | Role::MultilineTextInput) && name.as_deref() == Some(FIELD)
    };
    h.get_by(|n| field(n.role(), n.label())).click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| field(n.role(), n.label())).type_text(text);
    steps(h, 2);
}

fn rows(h: &Harness<'_, App>) -> usize {
    match &editor(h).preview {
        Some(Ok(p)) => p.rows.len(),
        other => panic!("{other:?}"),
    }
}

fn sent(h: &Harness<'_, App>, id: &str) -> usize {
    h.state().sent.iter().filter(|c| c.id == id).count()
}

#[test]
fn the_rows_follow_the_formula_typed_and_the_query_keeps_its_own() {
    let mut h = opened(sales);
    assert_eq!(rows(&h), 3);
    type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 5)");
    until(&mut h, "the live rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.live.shown)
    });
    assert_eq!(rows(&h), 1);
    h.get_by_label(TYPED);
    assert_eq!(editor(&h).queries[0].draft, SALES);
    assert!(!editor(&h).has_changes());

    // the step's own formula back: its own rows, read before and kept
    let read = sent(&h, "query.preview");
    type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 0)");
    until(&mut h, "the step's rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.live.shown)
    });
    assert_eq!(rows(&h), 3);
    assert!(h.query_by_label(TYPED).is_none());
    assert_eq!(sent(&h, "query.preview"), read);
}

#[test]
fn a_wrong_formula_says_why_over_the_last_rows() {
    let mut h = opened(sales);
    let problem = |a: &App| a.cmd.pq.as_ref().is_some_and(|e| e.live.problem.is_some());
    // one that does not parse, then one that parses and fails
    for wrong in [
        "Table.SelectRows(Source, each [Qty] >",
        "Table.RenameColumns(Source, {{\"Nothing\", \"Item\"}})",
    ] {
        type_formula(&mut h, wrong);
        until(&mut h, wrong, problem);
        assert_eq!(rows(&h), 3, "{wrong}");
        type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 0)");
        until(&mut h, "no problem", |a| !problem(a));
    }
}

#[test]
fn apply_formula_keeps_the_rows_typed() {
    let mut h = opened(sales);
    type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 5)");
    until(&mut h, "the live rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.live.shown)
    });
    h.get_by_label("Apply formula").click();
    until(&mut h, "the step edited", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| !e.busy && !e.live.shown && e.has_changes() && e.preview.is_some())
    });
    assert_eq!(rows(&h), 1);
    assert!(h.query_by_label(TYPED).is_none());
}

#[test]
fn a_query_over_a_connector_is_not_run_as_it_is_typed() {
    let mut h = opened(orders);
    let read = sent(&h, "query.preview");
    type_formula(&mut h, "Source{[Schema = \"dbo\", Item = \"Sales\"]}[Data]");
    until(&mut h, "the note", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.live.held)
    });
    h.get_by_label("This query reads a connector: apply the formula to see its rows.");
    assert_eq!(sent(&h, "query.preview"), read);
}

fn click_format(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
        .last()
        .expect("a Format button")
        .click();
    steps(h, 3);
}

#[test]
fn the_ribbon_waits_for_a_formula_not_applied() {
    let mut h = opened(sales);
    let greyed = |h: &Harness<'_, App>| h.get_by_label("Refresh preview").accesskit_node().is_disabled();
    assert!(!greyed(&h));
    type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 5)");
    until(&mut h, "the live rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.live.shown)
    });
    assert!(greyed(&h));
    type_formula(&mut h, "Table.SelectRows(Source, each [Qty] > 0)");
    until(&mut h, "the step's rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.live.shown && !e.busy)
    });
    assert!(!greyed(&h));
}

/// Format gives back the step's own text while the window is busy: its own rows come back too.
#[test]
fn format_back_to_the_steps_text_shows_the_steps_rows() {
    let mut h = opened(sales);
    type_formula(&mut h, "Table.SelectRows(Source,each [Qty]>0)");
    until(&mut h, "the live rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.live.shown)
    });
    click_format(&mut h, "Format");
    until(&mut h, "the step's rows", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.live.shown && !e.busy)
    });
    assert!(h.query_by_label(TYPED).is_none());
    assert_eq!(rows(&h), 3);
}

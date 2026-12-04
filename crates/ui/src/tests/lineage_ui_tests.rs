//! Show lineage (`lineage_ui.rs`, `model.lineage`) through the accessibility tree (egui_kittest,
//! no GPU), on an engine session run in the test: the Data pane's menu of a measure runs it and
//! the answer window shows the tree down to the renamed column of the query, in English and in
//! French, each line a node of the tree reached by the keyboard.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, right_click, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

/// Sales(Amount: the query's `amt` renamed, Net = Amount * 0.9) with [Total Net].
fn session() -> Session {
    let mut s = Session::new();
    let sales = "let\n    Source = #table({\"amt\"}, {{100}, {5}}),\n    \
                 Renamed = Table.RenameColumns(Source, {{\"amt\", \"Amount\"}})\nin\n    Renamed";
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
            "column.add",
            json!({"table": "Sales", "name": "Net", "expression": "Sales[Amount] * 0.9"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total Net", "expression": "SUM(Sales[Net])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

/// Unrolls Sales in the Data pane and runs the menu item `item` of [Total Net].
fn show_lineage(h: &mut Harness<'_, App>, item: &str) {
    h.get_by_label("Sales").click();
    steps(h, 3);
    let at = h.get_all_by_label("Total Net").next().unwrap().rect().center();
    right_click(h, at);
    steps(h, 2);
    h.get_by_label(item).click();
    steps(h, 8);
}

#[test]
fn the_measure_menu_shows_its_lineage_down_to_the_renamed_query_column() {
    let mut h = app("en-US");
    show_lineage(&mut h, "Show lineage");
    assert_eq!(
        last_sent(&h, "model.lineage"),
        Some(json!({"field": "[Total Net]"}))
    );
    h.get_by_label("Measure [Total Net]");
    h.get_by_label("Calculated column Sales[Net]");
    h.get_by_label("Column Sales[Amount]");
    h.get_by_label("Query Sales, column Amount");
    h.get_by_label("Step Renamed: renamed from amt");
    h.get_by_label_contains("Source entered data: column amt");
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn the_lineage_window_speaks_french() {
    let mut h = app("fr-FR");
    show_lineage(&mut h, "Afficher le lignage");
    h.get_by_label("Mesure [Total Net]");
    h.get_by_label("Colonne calculée Sales[Net]");
    h.get_by_label("Requête Sales, colonne Amount");
    h.get_by_label("Étape Renamed : renommée depuis amt");
    h.get_by_label_contains("Source données saisies : colonne amt");
}

//! A data point's default tooltip on the canvas (egui_kittest, no GPU): a line chart's point
//! shows its category as a head and one row per line, as Power BI Desktop 2.160.1233.0 does
//! (docs/formats/tooltips.md).

use std::path::Path;

use bicraft_engine::Session;
use egui::Pos2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::engine_shell;
use super::harness;
use crate::App;
use crate::shell::Caps;

/// Sales(Region, Amount, Goal) with Total and Target measures, and a line chart of both by
/// Region on the first page.
fn line_session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Amount", "Goal"}, {{"Northwind", 120, 100}, {"Southwind", 80, 90}})"#;
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Goal", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "0"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Target", "expression": "SUM(Sales[Goal])", "format_string": "0"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 20, "y": 20, "width": 600, "height": 360,
               "fields": [{"role": "Category", "field": "Sales[Region]"},
                          {"role": "Y", "field": "[Total]"}, {"role": "Y", "field": "[Target]"}]}),
    );
    s
}

fn app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, line_session)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("line.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    h.step();
    h
}

/// The screen centre of the first line-point hit whose tooltip has a head.
fn line_point(h: &Harness<'_, App>) -> Pos2 {
    let (_, img) = h.state().shown.as_ref().unwrap_or_else(|| panic!("no page"));
    let img = img.as_ref().unwrap_or_else(|e| panic!("{e}"));
    let p = h.state().placed.unwrap_or_else(|| panic!("no page placed"));
    let found = img
        .hits
        .iter()
        .find(|x| x.tip_head.as_deref() == Some("Northwind"))
        .unwrap_or_else(|| panic!("no line point"));
    let (x, y, w, hh) = found.shape.bounds();
    Pos2::new(
        p.rect.min.x + (x + w / 2.0) * p.zoom,
        p.rect.min.y + (y + hh / 2.0) * p.zoom,
    )
}

#[test]
fn a_line_point_tooltip_shows_its_category_and_every_line() {
    let mut h = app();
    assert!(
        h.query_by_label("Northwind").is_none(),
        "a tooltip before any hover"
    );
    let p = line_point(&h);
    h.hover_at(p);
    for _ in 0..6 {
        h.step();
    }
    assert!(h.query_by_label("Northwind").is_some(), "no category head");
    assert!(h.query_by_label("Total").is_some());
    assert!(h.query_by_label("Target").is_some());
    assert!(h.query_by_label("120").is_some());
    assert!(h.query_by_label("100").is_some());
}

//! A calculation item that is a share of the total (`ALLSELECTED()`), chosen in a slicer of the page (G1039, egui_kittest
//! over an engine session): the chart, its tooltip and its exported data show the share, not an error.

use std::path::Path;

use bicraft_engine::Session;
use egui::Pos2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use super::slicer_scroll_ui_tests::settle;
use crate::App;
use crate::shell::Caps;

/// Total by Region, 120 and 80, beside a slicer on the items of a group: the value and its share.
fn session() -> Session {
    let mut s = Session::new();
    let share = "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))";
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    for (id, p) in [
        ("model.new", json!({"name": "Shop", "culture": "en-US"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Region,Amount\nNorthwind,120\nSouthwind,80\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "0"}),
        ),
        ("calculation_group.add", json!({"name": "Show", "column": "Item"})),
        (
            "calculation_item.add",
            json!({"group": "Show", "name": "value", "expression": "SELECTEDMEASURE()"}),
        ),
        (
            "calculation_item.add",
            json!({"group": "Show", "name": "share", "expression": share, "format_string_expression": "\"0.0%\""}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 20, "y": 20, "width": 600, "height": 360,
               "fields": [{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]}),
    );
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "slicer", "x": 700, "y": 20, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Show[Item]"}]}),
    );
    s
}

/// The page's name, its chart's and its slicer's.
fn names(h: &Harness<'_, App>) -> [String; 3] {
    let at = |p: &str| {
        let l = h.state().loaded.as_ref().unwrap();
        l.snap.pointer(p).and_then(Value::as_str).unwrap().to_string()
    };
    [
        at("/report/pages/0/name"),
        at("/report/pages/0/visuals/0/name"),
        at("/report/pages/0/visuals/1/name"),
    ]
}

/// The middle on the screen of the chart's point of Northwind.
fn point(h: &Harness<'_, App>) -> Pos2 {
    let (_, img) = h.state().shown.as_ref().unwrap();
    let hits = &img.as_ref().unwrap().hits;
    let of = hits.iter().find(|x| x.tip_head.as_deref() == Some("Northwind"));
    let (x, y, w, tall) = of.expect("no point: the chart is an error").shape.bounds();
    let p = h.state().placed.unwrap();
    p.rect.min + egui::vec2(x + w / 2.0, y + tall / 2.0) * p.zoom
}

#[test]
fn a_share_of_the_total_chosen_in_a_slicer_is_drawn_told_and_exported() {
    let out = crate::tempdir::TempPath::new("ui-share", "share.csv");
    let mut shell = engine_shell(Caps::DESKTOP, session);
    let to = out.to_path_buf();
    shell.pick_save = Some(Box::new(move |_, _, _, _, _, slot| {
        *slot.borrow_mut() = Some(Some(to.clone()))
    }));
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("share.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    settle(&mut h);
    let [page, chart, slicer] = names(&h);
    let at = point(&h);
    h.hover_at(at);
    steps(&mut h, 6);
    assert!(h.query_by_label("120").is_some(), "the value before the choice");
    h.state_mut().interact(json!({
        "action": "slicer_toggle", "page": page, "visual": slicer, "value": "share"
    }));
    settle(&mut h);
    steps(&mut h, 3);
    let at = point(&h);
    h.hover_at(at);
    steps(&mut h, 6);
    assert!(h.query_by_label("60.0%").is_some(), "the tooltip has no share");
    crate::ribbon::invoke(
        h.state_mut(),
        "visual.export_data",
        json!({"page": page, "visual": chart}),
    );
    steps(&mut h, 3);
    h.get_by_label(".csv (up to 30,000 rows)").click();
    steps(&mut h, 2);
    h.get_by_label("Export…").click();
    steps(&mut h, 4);
    let csv = std::fs::read_to_string(&*out).unwrap();
    for row in ["Northwind,60.0%", "Southwind,40.0%"] {
        assert!(csv.contains(row), "{row} is not in {csv}");
    }
}

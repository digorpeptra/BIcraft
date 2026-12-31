//! The habits of the window that the maintainers changed on 2026-12-31: the ribbon folds on a double
//! click, the panes stay in place when the formula bar comes, a report saved shifted offers its repair.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;
use bicraft_engine::Session;

fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Product,Amount\nBike,10\nCar,20\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s
}

fn open(make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(std::path::Path::new("shop.pbip"));
    let mut h = harness(app, (1500.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

#[test]
fn the_ribbon_folds_on_a_double_click_only() {
    let mut h = open(session);
    let folded = |h: &Harness<'_, App>| h.state().prefs.ribbon_collapsed;
    let mut now = 10.0;
    // `n` quick clicks on the tab, long after the ones before
    let mut click = |h: &mut Harness<'_, App>, n: usize| {
        now += 5.0;
        for _ in 0..n {
            now += 0.1;
            h.input_mut().time = Some(now);
            h.get_by_label("Home").click();
            h.step();
        }
        now += 0.01;
        h.input_mut().time = Some(now);
        h.step();
    };
    click(&mut h, 1);
    assert!(!folded(&h), "a click on the tab shown folds nothing");
    click(&mut h, 2);
    assert!(folded(&h));
    click(&mut h, 1);
    assert!(!folded(&h), "a click shows it again");
    click(&mut h, 2);
    assert!(folded(&h));
    click(&mut h, 2);
    assert!(!folded(&h), "the second click of the two does not fold it again");
}

#[test]
fn the_panes_stay_in_place_when_the_formula_bar_comes() {
    let mut h = open(session);
    let at = |h: &Harness<'_, App>| h.get_by_label("Collapse the Data pane").rect();
    assert!(h.state().formula.target.is_none());
    let before = at(&h);
    crate::formula::pick(
        &h.ctx.clone(),
        crate::formula::Kind::Measure,
        Some("Sales"),
        "Total",
        false,
    );
    steps(&mut h, 4);
    assert!(h.state().formula.target.is_some());
    assert_eq!(at(&h), before);
}

/// A group as 0.9.0 saved it: its visuals at their place on the page, read as places in the group.
#[test]
fn a_report_saved_shifted_offers_its_repair() {
    let make = || {
        let mut s = session();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let mut names = Vec::new();
        for x in [400, 620] {
            let v = json!({"page": page, "visual_type": "card", "x": x, "y": 300, "width": 200, "height": 120,
                           "fields": [{"role": "Values", "field": "[Total]"}]});
            names.push(s.execute("visual.add", &v).unwrap()["visual"].clone());
        }
        s.execute("visual.group", &json!({"page": page, "visuals": names}))
            .unwrap();
        let page = &mut s.report.as_mut().unwrap().pages[0];
        let group = page.visuals.iter().find(|v| v.visual_type.is_none()).unwrap();
        let (x, y) = (group.position.x, group.position.y);
        for v in page.visuals.iter_mut().filter(|v| v.parent_group.is_some()) {
            (v.position.x, v.position.y) = (v.position.x + x, v.position.y + y);
        }
        s
    };
    let mut h = open(make);
    super::pq_columns_ui_tests::shot(&mut h, "repair-banner.png");
    h.get_by_label("Repair").click();
    steps(&mut h, 6);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("report.repair"));
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    assert!(h.query_by_label("Repair").is_none(), "repaired");
    // put off, it does not come back, and nothing was changed
    let mut h = open(make);
    h.get_by_label("Not now").click();
    steps(&mut h, 3);
    assert!(h.query_by_label("Repair").is_none() && h.state().sent.is_empty());
}

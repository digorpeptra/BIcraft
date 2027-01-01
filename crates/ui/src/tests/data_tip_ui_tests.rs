//! A data point's default tooltip on the canvas (egui_kittest, no GPU): a line chart's point
//! shows its category as a head and one row per line, as Power BI Desktop 2.160.1233.0 does
//! (docs/formats/tooltips.md), from anywhere in the chart's plot (G332).

use std::path::Path;

use bicraft_engine::Session;
use egui::Pos2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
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

/// The screen point a share of the way from the line chart's first category to its second,
/// `down` of the way down its plot; and the first and second categories' x on the screen.
fn between(h: &Harness<'_, App>, share: f32, down: f32) -> (Pos2, [f32; 2]) {
    let (_, img) = h.state().shown.as_ref().unwrap_or_else(|| panic!("no page"));
    let img = img.as_ref().unwrap_or_else(|e| panic!("{e}"));
    let p = h.state().placed.unwrap_or_else(|| panic!("no page placed"));
    let plot = &img.plots[0];
    let (a, b) = (plot.stops[0].x, plot.stops[1].x);
    let at = |x: f32, y: f32| p.rect.min + egui::vec2(x, y) * p.zoom;
    let y = plot.area.1 + plot.area.3 * down;
    (at(a + (b - a) * share, y), [at(a, y).x, at(b, y).x])
}

fn hover(h: &mut Harness<'_, App>, p: Pos2) {
    h.hover_at(p);
    for _ in 0..6 {
        h.step();
    }
}

/// The x of the vertical lines drawn that are as tall as the chart's plot, and the number of dots
/// centred on them.
fn guides(h: &Harness<'_, App>) -> (Vec<f32>, usize) {
    let (_, img) = h.state().shown.as_ref().unwrap_or_else(|| panic!("no page"));
    let img = img.as_ref().unwrap_or_else(|e| panic!("{e}"));
    let zoom = h.state().placed.map_or(1.0, |p| p.zoom);
    let tall = img.plots[0].area.3 * zoom;
    let shapes = &h.output().shapes;
    let lines: Vec<f32> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::LineSegment { points: [a, b], .. } => {
                (a.x == b.x && ((b.y - a.y).abs() - tall).abs() < 0.5).then_some(a.x)
            }
            _ => None,
        })
        .collect();
    let dots = shapes
        .iter()
        .filter(|c| matches!(&c.shape, egui::Shape::Circle(o) if lines.contains(&o.center.x)))
        .count();
    (lines, dots)
}

/// G332: away from the points, the nearest category's tooltip with its line and a dot per line;
/// moving there draws no page, and a click selects nothing.
#[test]
fn the_tooltip_follows_the_nearest_category_anywhere_in_the_plot() {
    let mut h = app();
    let page = h
        .state()
        .page_at(Pos2::ZERO)
        .unwrap_or_else(|| panic!("no page"))
        .0;
    let (p, [first, second]) = between(&h, 0.4, 0.5);
    hover(&mut h, p);
    assert!(h.query_by_label("Northwind").is_some());
    assert!(h.query_by_label("Southwind").is_none());
    assert!(h.query_by_label("120").is_some() && h.query_by_label("100").is_some());
    assert_eq!(guides(&h), (vec![first], 2));
    let (p, _) = between(&h, 0.6, 0.9);
    hover(&mut h, p);
    assert!(h.query_by_label("Southwind").is_some() && h.query_by_label("Northwind").is_none());
    assert_eq!(guides(&h), (vec![second], 2));
    // the page is the one drawn before the pointer came
    let now = h.state().page_at(p).unwrap_or_else(|| panic!("no page")).0;
    assert!(std::sync::Arc::ptr_eq(&page, &now), "the page was drawn again");
    let before = h.state().last_action.clone();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    assert_eq!(
        h.state().last_action,
        before,
        "a click away from the points selects nothing"
    );
    // out of the plot: neither tooltip nor line
    let (p, _) = between(&h, 0.4, -0.2);
    hover(&mut h, p);
    assert!(h.query_by_label("Northwind").is_none() && h.query_by_label("Southwind").is_none());
    assert!(guides(&h).0.is_empty());
}

/// With the page in high contrast the tooltip is white on black, with an edge that tells it from the page.
#[test]
fn a_tooltip_over_a_high_contrast_page_has_its_colours() {
    let mut h = app();
    let (p, _) = between(&h, 0.4, 0.5);
    hover(&mut h, p);
    let boxes = |h: &Harness<'_, App>| -> Vec<(egui::Color32, bool)> {
        let Some(at) = h.query_by_label("Northwind").map(|n| n.rect().center()) else {
            return Vec::new();
        };
        // (a frame with a shadow is several shapes in one)
        let mut all: Vec<&egui::Shape> = h.output().shapes.iter().map(|c| &c.shape).collect();
        let mut out = Vec::new();
        while let Some(shape) = all.pop() {
            match shape {
                egui::Shape::Vec(l) => all.extend(l),
                egui::Shape::Rect(r) if r.rect.contains(at) && r.rect.width() < 400.0 => out.push((
                    r.fill,
                    r.stroke.width > 0.0 && r.stroke.color == egui::Color32::WHITE,
                )),
                _ => {}
            }
        }
        out
    };
    let high = (egui::Color32::BLACK, true);
    assert!(
        !boxes(&h).is_empty() && !boxes(&h).contains(&high),
        "{:?}",
        boxes(&h)
    );
    h.state_mut().prefs.report_contrast = true;
    for _ in 0..20 {
        h.step();
    }
    hover(&mut h, p);
    assert!(boxes(&h).contains(&high), "{:?}", boxes(&h));
}

/// A viewer that takes no click reads the chart the same way.
#[test]
fn a_viewer_only_window_reads_the_plot() {
    let mut h = app();
    h.state_mut().shell.view_only = true;
    let (p, [first, _]) = between(&h, 0.4, 0.5);
    hover(&mut h, p);
    assert!(h.query_by_label("Northwind").is_some());
    assert_eq!(guides(&h), (vec![first], 2));
}

/// The data point focused from the keyboard shows the same tooltip, line and dots.
#[test]
fn a_focused_point_draws_its_line_and_dots() {
    let mut h = app();
    let p = line_point(&h);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.event(egui::Event::PointerGone);
    h.step();
    let press = |h: &mut Harness<'_, App>, m: egui::Modifiers| {
        h.key_press_modifiers(m, egui::Key::ArrowRight);
        h.step();
        h.step();
    };
    press(&mut h, egui::Modifiers::COMMAND);
    let (_, [first, second]) = between(&h, 0.0, 0.5);
    assert_eq!(guides(&h), (vec![first], 2));
    assert!(h.query_by_label("Northwind").is_some());
    press(&mut h, egui::Modifiers::NONE);
    assert_eq!(guides(&h), (vec![second], 2));
}

/// A report-page tooltip is asked for the category the plot reads.
#[test]
fn a_tooltip_page_is_asked_for_the_nearest_category() {
    let mut h = app();
    let snap = h
        .state()
        .loaded
        .as_ref()
        .map(|l| l.snap.clone())
        .unwrap_or_default();
    let page = snap["report"]["pages"][0]["name"].clone();
    let visual = snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    let run = |h: &mut Harness<'_, App>, id: &'static str, params: Value| {
        let call = crate::actions::Call { id, params };
        assert!(h.state_mut().run(call, crate::app::Then::Nothing), "{id}");
        for _ in 0..6 {
            h.step();
        }
    };
    run(&mut h, "page.add", json!({"display_name": "Tip"}));
    let tip = h
        .state()
        .page_names()
        .last()
        .map(|p| p.0.clone())
        .unwrap_or_default();
    run(&mut h, "page.set_type", json!({"page": tip, "type": "tooltip"}));
    run(
        &mut h,
        "visual.tooltip_page",
        json!({"page": page, "visual": visual, "tooltip_page": tip}),
    );
    let (p, _) = between(&h, 0.6, 0.5);
    hover(&mut h, p);
    let got = h
        .state()
        .loaded
        .as_ref()
        .map(|l| l.snap["interaction"]["tooltip"].clone())
        .unwrap_or_default();
    assert_eq!(got["visual"], visual);
    assert_eq!(got["point"][0]["v"], "Southwind", "{got}");
}

/// The chart's page read from right to left (G256), drawn again.
fn turn(h: &mut Harness<'_, App>) {
    let page = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["name"].clone();
    h.state_mut().run(
        crate::actions::Call {
            id: "page.set_direction",
            params: json!({"page": page, "direction": "rtl"}),
        },
        crate::app::Then::Nothing,
    );
    steps(h, 8);
}

#[test]
fn a_tooltip_read_from_right_to_left_has_its_names_at_the_right() {
    let mut h = app();
    let sides = |h: &Harness<'_, App>| {
        let x = |s: &str| h.get_by_label(s).rect().center().x;
        (x("Total"), x("120"))
    };
    let p = line_point(&h);
    h.hover_at(p);
    steps(&mut h, 8);
    let (name, value) = sides(&h);
    assert!(name < value);
    turn(&mut h);
    let turned = line_point(&h);
    assert!(turned.x > p.x, "the first category is at the right");
    h.hover_at(turned);
    steps(&mut h, 8);
    let (name, value) = sides(&h);
    assert!(name > value);
}

#[test]
fn the_left_arrow_goes_to_the_next_data_point_from_right_to_left() {
    let mut h = app();
    turn(&mut h);
    let page = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0].clone();
    let v = page["visuals"][0]["name"].as_str().unwrap().to_string();
    h.state_mut().cmd.visual = Some(crate::ribbon::VisualSel {
        page: page["name"].as_str().unwrap().into(),
        visual: v.clone(),
    });
    h.ctx.memory_mut(|m| m.request_focus(crate::visual_focus::id(&v)));
    steps(&mut h, 2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::ArrowRight);
    steps(&mut h, 2);
    let at = |h: &Harness<'_, App>| crate::point_keys::focus(&h.ctx).map(|(_, i)| i);
    assert_eq!(at(&h), Some(0));
    h.key_press(egui::Key::ArrowLeft);
    steps(&mut h, 2);
    assert_eq!(at(&h), Some(1));
    h.key_press(egui::Key::ArrowRight);
    steps(&mut h, 2);
    assert_eq!(at(&h), Some(0));
}

/// G1091, G332: the order of the visuals and the points of a chart are listed once for a snapshot and its
/// drawing, and again when either changes.
#[test]
fn the_keyboards_lists_are_made_once_for_what_is_shown() {
    use std::sync::Arc;
    let mut h = app();
    let order = |h: &Harness<'_, App>| crate::visual_focus::order(h.state()).unwrap().1;
    let first = order(&h);
    let name = first[0].name.clone();
    let points = crate::point_keys::targets(h.state(), &name);
    assert!(!points.is_empty());
    steps(&mut h, 3);
    assert!(Arc::ptr_eq(&first, &order(&h)));
    assert!(Arc::ptr_eq(
        &points,
        &crate::point_keys::targets(h.state(), &name)
    ));
    h.state_mut().lang = crate::i18n::Lang::Fr;
    assert!(
        !Arc::ptr_eq(&first, &order(&h)),
        "its names are in the window's language"
    );
    h.state_mut().lang = crate::i18n::Lang::En;
    let page = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["name"].clone();
    crate::panes::exec(
        h.state_mut(),
        "visual.set_title",
        json!({"page": page, "visual": name, "title": "Renamed"}),
    );
    steps(&mut h, 12);
    let stop = order(&h).iter().find(|s| s.name == name).cloned();
    assert!(stop.unwrap().label.starts_with("Renamed"));
    assert!(!Arc::ptr_eq(
        &points,
        &crate::point_keys::targets(h.state(), &name)
    ));
}

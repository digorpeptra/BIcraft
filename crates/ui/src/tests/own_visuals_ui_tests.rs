//! BIcraft's own visuals in the app (docs/gaps.md G29): a click on a mark of the BIcraft bullet
//! selects its row and filters the table beside it, Ctrl+click adds, its hover shows the mark's
//! tooltip; from the keyboard (`point_keys.rs`) Ctrl+Right enters its data points, the arrows
//! move without moving the visual, Enter selects, Ctrl+Space adds, Escape clears.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{click_with, key};
use super::harness;
use super::panes_ui_tests::{select, visual_named};
use crate::App;
use crate::shell::Caps;

fn shop() -> Session {
    let mut s = Session::new();
    let m = "#table(type table [K = text, V = Int64.Type], {{\"a\", 10}, {\"b\", 20}, {\"c\", 35}})";
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "T", "m": m})),
        (
            "measure.add",
            json!({"table": "T", "name": "Total", "expression": "SUM(T[V])"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "Target", "expression": "30"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, x, fields) in [
        (
            "bicraftBullet",
            20,
            json!([{"role": "category", "field": "T[K]"}, {"role": "value", "field": "[Total]"}, {"role": "target", "field": "[Target]"}]),
        ),
        (
            "tableEx",
            560,
            json!([{"role": "Values", "field": "T[K]"}, {"role": "Values", "field": "[Total]"}]),
        ),
    ] {
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": ty, "x": x, "y": 20, "width": 500, "height": 300, "fields": fields}),
        )
        .unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn open() -> Harness<'static, App> {
    open_with(shop)
}

fn open_with(make: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().placed.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn visual(h: &Harness<'_, App>, name: &str) -> Value {
    h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap()
}

fn table_rows(h: &Harness<'_, App>) -> usize {
    let t = visual_named(h, "tableEx").visual;
    visual(h, &t)["data"]["rows"].as_array().map_or(0, Vec::len)
}

fn selected(h: &Harness<'_, App>, v: &str) -> usize {
    visual(h, v)["interaction"]["selected"]["points"]
        .as_array()
        .map_or(0, Vec::len)
}

/// The screen centre of the bullet's `i`-th data point.
fn point_at(h: &Harness<'_, App>, v: &str, i: usize) -> Pos2 {
    let t = crate::point_keys::targets(h.state(), v);
    let (x, y, w, hh) = t[i].bounds;
    let pl = h.state().placed.unwrap();
    pl.rect.min + egui::vec2(x + w / 2.0, y + hh / 2.0) * pl.zoom
}

/// The shop with a histogram of one bin whose tooltip is a page.
fn shop_with_a_bin() -> Session {
    let mut s = shop();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    let bin = run(
        "visual.add",
        json!({"page": page, "visual_type": "bicraftHistogram", "x": 20, "y": 340, "width": 500, "height": 300,
               "fields": [{"role": "values", "field": "T[V]"}]}),
    )["visual"]
        .clone();
    run(
        "visual.format",
        json!({"page": page, "visual": bin, "objects": [{"object": "bins", "property": "count", "value": 1}]}),
    );
    run("page.add", json!({"display_name": "Tip"}));
    run("page.set_type", json!({"page": "Tip", "type": "tooltip"}));
    run(
        "visual.tooltip_page",
        json!({"page": page, "visual": bin, "tooltip_page": "Tip"}),
    );
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A tooltip page is asked for under every row of the mark hovered, and drawn (G151).
#[test]
fn a_tooltip_page_is_asked_for_under_every_row_of_a_mark() {
    let mut h = open_with(shop_with_a_bin);
    let b = visual_named(&h, "bicraftHistogram4C8E1A7D3F9B2E6A0D5C").visual;
    let p = point_at(&h, &b, 0);
    h.hover_at(p);
    steps(&mut h, 8);
    let tip = h.state().loaded.as_ref().unwrap().snap["interaction"]["tooltip"].clone();
    assert_eq!(tip["points"].as_array().map(Vec::len), Some(3), "{tip}");
    assert!(crate::drill::tooltip_drawn(h.state()));
}

#[test]
fn a_click_on_a_bicraft_visual_filters_the_page_and_ctrl_adds() {
    let mut h = open();
    let b = bullet(&h).visual;
    assert_eq!(table_rows(&h), 3);
    let targets = crate::point_keys::targets(h.state(), &b);
    assert_eq!(targets.len(), 3, "one data point per row: {targets:?}");
    assert!(
        targets[0].tip.iter().any(|(k, v)| k == "K" && v == "a"),
        "{:?}",
        targets[0].tip
    );
    let p = point_at(&h, &b, 0);
    click_with(&mut h, p, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 1);
    assert_eq!(table_rows(&h), 1, "the table keeps row a");
    let p = point_at(&h, &b, 1);
    click_with(&mut h, p, Modifiers::COMMAND);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 2, "Ctrl adds");
    assert_eq!(table_rows(&h), 2);
    // the same plain click on a, then again: cleared
    let p = point_at(&h, &b, 0);
    click_with(&mut h, p, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 1);
    click_with(&mut h, p, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 0);
    assert_eq!(table_rows(&h), 3);
}

#[test]
fn the_keyboard_walks_and_selects_the_data_points() {
    let mut h = open();
    let sel = bullet(&h);
    let b = sel.visual.clone();
    select(&mut h, &sel);
    let before = visual(&h, &b)["x"].clone();
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    steps(&mut h, 2);
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((b.clone(), 0)));
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    steps(&mut h, 2);
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((b.clone(), 1)));
    assert_eq!(visual(&h, &b)["x"], before, "the arrows do not move the visual");
    key(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 1);
    assert_eq!(table_rows(&h), 1, "row b only");
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    key(&mut h, Key::Space, Modifiers::COMMAND);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 2, "Ctrl+Space adds a");
    key(&mut h, Key::Escape, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(selected(&h, &b), 0, "Escape clears");
    assert_eq!(crate::point_keys::focus(&h.ctx), None);
    assert_eq!(table_rows(&h), 3);
    // out of the points, the arrows move the visual again
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    steps(&mut h, 4);
    assert_ne!(visual(&h, &b)["x"], before);
}

/// The BIcraft bullet (its type is its guid): the page's visual that is not the table.
fn bullet(h: &Harness<'_, App>) -> crate::ribbon::VisualSel {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let page = &snap["report"]["pages"][0];
    let v = page["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] != "tableEx")
        .unwrap();
    crate::ribbon::VisualSel {
        page: page["name"].as_str().unwrap().into(),
        visual: v["name"].as_str().unwrap().into(),
    }
}

/// Ten days on a BIcraft Line / Area+, with an event that has a link.
fn shop_with_events() -> Session {
    let mut s = Session::new();
    let days: Vec<Value> = (1..=10)
        .map(|d| json!([format!("2025-01-{d:02}"), 10 + d % 3]))
        .collect();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Shop"}));
    run(
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "Day", "type": "date"}, {"name": "V", "type": "whole"}], "rows": days}),
    );
    run(
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[V])"}),
    );
    run("report.new", json!({}));
    let v = run(
        "visual.add",
        json!({"page": "Page 1", "visual_type": "bicraftLineAreaPlus", "x": 20, "y": 20, "width": 700, "height": 400,
               "fields": [{"role": "axis", "field": "T[Day]"}, {"role": "value", "field": "[Total]"}]}),
    );
    run(
        "visual.add_event",
        json!({"page": v["page"], "visual": v["visual"], "date": "2025-01-04", "title": "Fair", "link": "https://example.com/fair"}),
    );
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The pages the window asks the browser for, over every frame of a step.
#[derive(Clone, Default)]
struct Opened(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl egui::Plugin for Opened {
    fn debug_name(&self) -> &'static str {
        "opened links"
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::OpenUrl(u) = c {
                self.0.lock().unwrap().push(u.url.clone());
            }
        }
    }
}

/// What happened that day (G1241): the keyboard reaches the mark and hears it, Enter opens its link and
/// selects nothing; the menu opened on a day adds an event there.
#[test]
fn an_event_is_read_from_the_keyboard_and_added_where_the_curve_is_clicked() {
    let mut h = open_with(shop_with_events);
    let sel = visual_named(&h, "bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A");
    let v = sel.visual.clone();
    let targets = crate::point_keys::targets(h.state(), &v);
    assert_eq!(targets.len(), 11, "ten days and an event");
    let at = targets
        .iter()
        .position(|t| t.tip.iter().any(|(_, x)| x == "Fair"))
        .unwrap();
    select(&mut h, &sel);
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    for _ in 0..at {
        key(&mut h, Key::ArrowRight, Modifiers::NONE);
    }
    steps(&mut h, 2);
    if at > 0 {
        assert!(h.state().status.contains("Fair"), "{}", h.state().status);
    }
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((v.clone(), at)));
    let asked = Opened::default();
    h.ctx.add_plugin(asked.clone());
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(*asked.0.lock().unwrap(), ["https://example.com/fair"]);
    assert_eq!(selected(&h, &v), 0);

    // the seventh day, in the plot away from its point
    let day = targets.iter().filter(|t| t.stop.is_some()).nth(6).unwrap().bounds;
    let pl = h.state().placed.unwrap();
    let p = pl.rect.min + egui::vec2(day.0 + day.2 / 2.0, 300.0) * pl.zoom;
    super::backstage_tests::right_click(&mut h, p);
    steps(&mut h, 2);
    h.get_by_label("Add an event").click();
    steps(&mut h, 3);
    let form = h.state().form.as_ref().expect("its form is open");
    assert_eq!(form.id, "visual.add_event");
    assert_eq!(form.input("date").unwrap().text, "2025-01-07");
    assert_eq!(form.input("visual").unwrap().text, v);
}

/// G1241: the menu on the mark of an event corrects or removes that one, its form filled with what it says; away
/// from a mark neither is offered.
#[test]
fn an_event_is_corrected_from_its_mark() {
    let mut h = open_with(shop_with_events);
    let sel = visual_named(&h, "bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A");
    let targets = crate::point_keys::targets(h.state(), &sel.visual);
    let mark = |t: &crate::point_keys::Target| t.tip.iter().any(|(_, x)| x == "Fair");
    let middle = |t: &crate::point_keys::Target| {
        let b = t.bounds;
        egui::vec2(b.0 + b.2 / 2.0, b.1 + b.3 / 2.0)
    };
    let on = middle(targets.iter().find(|t| mark(t)).unwrap());
    let off = middle(targets.iter().filter(|t| t.stop.is_some()).nth(6).unwrap());
    let pl = h.state().placed.unwrap();
    super::backstage_tests::right_click(&mut h, pl.rect.min + off * pl.zoom);
    steps(&mut h, 2);
    assert!(h.query_by_label("Edit an event").is_none() && h.query_by_label("Add an event").is_some());
    key(&mut h, Key::Escape, Modifiers::NONE);
    steps(&mut h, 2);
    super::backstage_tests::right_click(&mut h, pl.rect.min + on * pl.zoom);
    steps(&mut h, 2);
    assert!(h.query_by_label("Remove an event").is_some());
    h.get_by_label("Edit an event").click();
    steps(&mut h, 3);
    let form = h.state().form.as_ref().expect("its form is open");
    assert_eq!(form.id, "visual.edit_event");
    for (input, text) in [
        ("visual", sel.visual.as_str()),
        ("event", "Fair"),
        ("on", "2025-01-04"),
        ("date", "2025-01-04"),
        ("title", "Fair"),
        ("link", "https://example.com/fair"),
    ] {
        assert_eq!(form.input(input).unwrap().text, text, "{input}");
    }
}

/// G274: one of BIcraft's visuals turned by its own Reading direction, on a page read from left to
/// right: the next point is at the left, and so is the key that goes to it.
#[test]
fn the_left_arrow_goes_on_in_a_visual_turned_by_its_own_setting() {
    let mut h = open_with(|| {
        let mut s = shop();
        let p = s.report.as_ref().unwrap().pages[0].clone();
        let v = p
            .visuals
            .iter()
            .find(|v| v.visual_type.as_deref() != Some("tableEx"));
        s.execute(
            "visual.format",
            &json!({"page": p.name, "visual": v.unwrap().name,
                    "objects": [{"object": "style", "property": "direction", "value": "rtl"}]}),
        )
        .unwrap();
        s
    });
    let sel = bullet(&h);
    let b = sel.visual.clone();
    select(&mut h, &sel);
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    let at = |h: &Harness<'_, App>| crate::point_keys::focus(&h.ctx);
    assert_eq!(at(&h), Some((b.clone(), 0)));
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(at(&h), Some((b.clone(), 1)));
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(at(&h), Some((b, 0)));
}

/// A scatter chart of one point more than are drawn one by one.
fn shop_of_points() -> Session {
    let mut s = Session::new();
    let m = "#table(type table [K = text, X = Int64.Type, Y = Int64.Type], List.Transform(List.Numbers(0, 10001), \
             each {\"P\" & Text.From(_), Number.Mod(_ * 7919, 1009), Number.Mod(_ * 104729, 997)}))";
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
        (
            "visual.add",
            json!({"page": "Page 1", "visual_type": "scatterChart", "x": 20, "y": 20, "width": 640, "height": 360,
                "fields": [{"role": "Category", "field": "T[K]"}, {"role": "X", "field": "Sum(T[X])"}, {"role": "Y", "field": "Sum(T[Y])"}]}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The keyboard goes from the words under a heat map, which Enter follows, to its cells, each one place of the
/// list.
#[test]
fn the_keyboard_reaches_the_cells_of_a_heat_map_and_draws_its_points() {
    let mut h = open_with(shop_of_points);
    let sel = bullet(&h);
    let mode = |h: &Harness<'_, App>| visual(h, &sel.visual)["data"]["scatter"]["mode"].clone();
    assert_eq!(mode(&h), "heat");
    let targets = crate::point_keys::targets(h.state(), &sel.visual);
    assert_eq!(targets[0].action["action"], "scatter_drawing");
    let cells = targets
        .iter()
        .filter(|t| t.action["points"]["cell"].is_array())
        .count();
    assert!(cells > 100 && cells < 2_000, "{cells} cells");
    // (made once for a drawing, not at each frame)
    assert!(std::sync::Arc::ptr_eq(
        &targets,
        &crate::point_keys::targets(h.state(), &sel.visual)
    ));
    select(&mut h, &sel);
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    steps(&mut h, 2);
    key(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 6);
    assert_eq!(mode(&h), "points");
}

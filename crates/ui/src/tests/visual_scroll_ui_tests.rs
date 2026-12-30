//! The scroll bar of a visual whose items overflow it, on the canvas (#35, egui_kittest over an
//! engine session): a table's thumb drags, a click on its track pages, the mouse wheel over the
//! visual scrolls its rows, in the Report view, focus mode and Reading view; a press on the
//! scroll bar of a selected visual scrolls instead of moving the visual; a matrix and a multi-row
//! card scroll the same way; the scroll bar is a labelled scroll bar in the accessibility tree
//! that takes the keys, and Page Down scrolls the visual that has the focus. Scrolling is the
//! app's view state: nothing is sent to the engine.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::{Event, Key, Modifiers, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{click_with, count, drag};
use super::harness;
use crate::App;
use crate::ribbon::VisualSel;
use crate::shell::Caps;

/// Items(Name, Qty): 300 rows R000 … R299; on the page a table `rows` and a matrix `grid` by
/// Name, and a multi-row card `cards` of them, 400 × 250 px each (the items do not fit).
fn session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..300).map(|i| format!("{{\"R{i:03}\", {i}}}")).collect();
    let m = format!(
        "let Source = #table(type table [Name = text, Qty = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Stock"}));
    run(&mut s, "table.import", json!({"name": "Items", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    for (name, ty, x, y, fields) in [
        (
            "rows",
            "tableEx",
            40,
            60,
            json!([{"role": "Values", "field": "Items[Name]"}, {"role": "Values", "field": "Items[Qty]"}]),
        ),
        (
            "grid",
            "pivotTable",
            600,
            60,
            json!([{"role": "Rows", "field": "Items[Name]"}, {"role": "Values", "field": "Sum(Items[Qty])"}]),
        ),
        (
            "cards",
            "multiRowCard",
            40,
            360,
            json!([{"role": "Values", "field": "Items[Name]"}, {"role": "Values", "field": "Sum(Items[Qty])"}]),
        ),
    ] {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 400, "height": 250,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = name.into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app() -> Harness<'static, App> {
    app_of(session)
}

fn app_of(session: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("stock.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    steps(&mut h, 2);
    h
}

fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..60 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    h.step();
}

/// Visual `name`'s `scroll_view` region: what the renderer applied, and where its scroll bar is.
fn view(h: &Harness<'_, App>, name: &str) -> (Value, Rect) {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return (Value::Null, Rect::NOTHING);
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == name => {
                let (x0, y0, w, hh) = x.shape.bounds();
                Some((m.clone(), Rect::from_min_size(pos2(x0, y0), vec2(w, hh))))
            }
            _ => None,
        })
        .unwrap_or((Value::Null, Rect::NOTHING))
}

fn first(h: &Harness<'_, App>, name: &str) -> u64 {
    view(h, name).0["first"].as_u64().unwrap_or(u64::MAX)
}

/// The names of the table's rows drawn (their selection regions).
fn drawn(h: &Harness<'_, App>) -> Vec<String> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == "rows")
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => action["point"]
                .as_array()?
                .iter()
                .find_map(|p| p["v"].as_str().map(str::to_string)),
            _ => None,
        })
        .collect()
}

/// The screen point of report point `p`.
fn screen(h: &Harness<'_, App>, p: Pos2) -> Pos2 {
    let pl = h.state().placed.unwrap();
    pl.rect.min + p.to_vec2() * pl.zoom
}

/// The middle of the items that visual `name` scrolls (left of its scroll bar), in report pixels.
fn items_middle(h: &Harness<'_, App>, name: &str) -> Pos2 {
    let (m, bar) = view(h, name);
    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    pos2(
        bar.min.x + n("area_x") + n("area_w") / 3.0,
        bar.min.y + n("area_y") + n("area_h") / 2.0,
    )
}

/// The middle of visual `name`'s thumb and a point of its track below the thumb, on the screen.
fn thumb_and_track(h: &Harness<'_, App>, name: &str) -> (Pos2, Pos2) {
    let (m, bar) = view(h, name);
    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    let (x, top) = (bar.center().x, bar.min.y);
    let thumb = pos2(x, top + n("thumb_at") + n("thumb_len") / 2.0);
    let track = pos2(x, bar.max.y - 6.0);
    assert!(track.y > thumb.y + n("thumb_len") / 2.0 + 1.0, "{m}");
    (screen(h, thumb), screen(h, track))
}

fn wheel(h: &mut Harness<'_, App>, at: Pos2, dy: f32) {
    h.hover_at(at);
    h.step();
    for _ in 0..3 {
        h.event(Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.step();
    }
    settle(h);
}

fn sent_nothing(h: &Harness<'_, App>) {
    assert!(
        h.state().sent.iter().all(|c| !c.id.starts_with("visual.")),
        "{:?}",
        h.state().sent.iter().map(|c| c.id).collect::<Vec<_>>()
    );
}

#[test]
fn the_thumb_drags_the_rows() {
    let mut h = app();
    assert!(drawn(&h).contains(&"R000".to_string()), "{:?}", drawn(&h));
    assert_eq!(first(&h, "rows"), 0);
    let (thumb, _) = thumb_and_track(&h, "rows");
    drag(&mut h, thumb, thumb + vec2(0.0, 80.0), Modifiers::NONE);
    settle(&mut h);
    assert!(first(&h, "rows") > 0, "{}", view(&h, "rows").0);
    let d = drawn(&h);
    assert!(!d.contains(&"R000".to_string()) && !d.is_empty(), "{d:?}");
    // the thumb went down with the rows
    let (moved, _) = thumb_and_track(&h, "rows");
    assert!(moved.y > thumb.y, "{moved:?} {thumb:?}");
    sent_nothing(&h);
}

#[test]
fn a_click_on_the_track_pages_down_and_the_thumb_stays_put() {
    let mut h = app();
    let shown = view(&h, "rows").0["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0);
    let (thumb, track) = thumb_and_track(&h, "rows");
    click_with(&mut h, track, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), shown, "{}", view(&h, "rows").0);
    // a click on the thumb itself does not scroll
    let (thumb2, _) = thumb_and_track(&h, "rows");
    assert!(thumb2.y > thumb.y);
    click_with(&mut h, thumb2, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), shown);
    sent_nothing(&h);
}

#[test]
fn the_wheel_scrolls_a_table_a_matrix_and_a_multi_row_card() {
    let mut h = app();
    for name in ["rows", "grid", "cards"] {
        assert!(view(&h, name).1.is_positive(), "{name} has no scroll bar");
        let at = screen(&h, items_middle(&h, name));
        wheel(&mut h, at, -120.0);
        assert!(first(&h, name) > 0, "{name}: {}", view(&h, name).0);
        // back up to the first item
        wheel(&mut h, at, 4000.0);
        assert_eq!(first(&h, name), 0, "{name}");
    }
    sent_nothing(&h);
}

#[test]
fn a_selected_visual_scrolls_instead_of_moving() {
    let mut h = app();
    let page = h
        .state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    h.state_mut().cmd.visual = Some(VisualSel {
        page,
        visual: "rows".into(),
    });
    steps(&mut h, 3);
    let (_, before) = view(&h, "rows");
    let (thumb, _) = thumb_and_track(&h, "rows");
    drag(&mut h, thumb, thumb + vec2(0.0, 80.0), Modifiers::NONE);
    settle(&mut h);
    assert_eq!(count(&h, "visual.move"), 0);
    assert!(first(&h, "rows") > 0, "{}", view(&h, "rows").0);
    assert_eq!(view(&h, "rows").1, before);
    assert!(h.state().cmd.visual.as_ref().is_some_and(|v| v.visual == "rows"));
}

#[test]
fn focus_mode_and_reading_view_scroll_the_table() {
    let mut h = app();
    let page = h
        .state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    h.state_mut()
        .interact(json!({"action": "focus", "page": page, "visual": "rows"}));
    settle(&mut h);
    assert!(crate::focus::current(h.state()).is_some());
    let (thumb, _) = thumb_and_track(&h, "rows");
    drag(&mut h, thumb, thumb + vec2(0.0, 80.0), Modifiers::NONE);
    settle(&mut h);
    assert!(first(&h, "rows") > 0, "{}", view(&h, "rows").0);
    h.state_mut()
        .interact(json!({"action": "focus", "page": page, "visual": null}));
    settle(&mut h);
    assert!(crate::focus::current(h.state()).is_none());
    // Reading view: the track pages
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
    h.state_mut().scroll.clear();
    settle(&mut h);
    assert_eq!(first(&h, "rows"), 0);
    let (_, track) = thumb_and_track(&h, "rows");
    click_with(&mut h, track, Modifiers::NONE);
    settle(&mut h);
    assert!(first(&h, "rows") > 0, "{}", view(&h, "rows").0);
    sent_nothing(&h);
}

#[test]
fn the_scroll_bar_is_labelled_and_takes_the_keys() {
    let mut h = app();
    let label = h
        .query_all_by_label_contains("Scroll the rows")
        .next()
        .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
        .unwrap_or_else(|| panic!("no scroll bar"));
    assert!(label.ends_with("/ 300"), "{label}");
    let node = h.get_by_label(&label);
    assert_eq!(node.accesskit_node().role(), egui::accesskit::Role::ScrollBar);
    assert_eq!(node.accesskit_node().numeric_value(), Some(0.0));
    node.focus();
    h.step();
    h.step();
    let shown = view(&h, "rows").0["shown"].as_u64().unwrap_or(0);
    h.key_press(Key::PageDown);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), shown);
    h.key_press(Key::ArrowDown);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), shown + 1);
    h.key_press(Key::End);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), 300 - shown, "{}", view(&h, "rows").0);
    assert!(drawn(&h).contains(&"R299".to_string()));
    h.key_press(Key::Home);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), 0);
    // the visual itself focused: Page Down scrolls it
    let table = h
        .query_all_by_role(egui::accesskit::Role::Figure)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.ends_with("Table")))
        .unwrap_or_else(|| panic!("no table visual in the tree"));
    table.focus();
    h.step();
    h.step();
    h.key_press(Key::PageDown);
    settle(&mut h);
    assert_eq!(first(&h, "rows"), shown);
    sent_nothing(&h);
}

/// Sales(Region, Product, Amount): 40 regions G00 … G39 of two products each; on the page a
/// column chart `cols` and a waterfall `steps` broken down by product, 400 × 250 px each (their
/// categories do not fit), and a table `wide` 100 px wide (its columns do not fit).
fn charts_session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..40)
        .flat_map(|r| {
            ["A", "B"]
                .into_iter()
                .enumerate()
                .map(move |(p, name)| format!("{{\"G{r:02}\", \"{name}\", {}}}", (r * 7 + p * 3) % 11 + 1))
        })
        .collect();
    let m = format!(
        "let Source = #table(type table [Region = text, Product = text, Amount = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    for (name, ty, x, y, w, fields) in [
        (
            "cols",
            "clusteredColumnChart",
            40,
            60,
            400,
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "Sum(Sales[Amount])"}]),
        ),
        (
            "steps",
            "waterfallChart",
            600,
            60,
            400,
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Breakdown", "field": "Sales[Product]"},
                   {"role": "Y", "field": "Sum(Sales[Amount])"}]),
        ),
        (
            "wide",
            "tableEx",
            40,
            360,
            100,
            json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "Sales[Product]"},
                   {"role": "Values", "field": "Sum(Sales[Amount])"}]),
        ),
    ] {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": w, "height": 250,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = name.into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn charts_app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, charts_session)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    steps(&mut h, 2);
    h
}

/// Visual `name`'s sideways `scroll_view` region (`across`) or its region down.
fn view_along(h: &Harness<'_, App>, name: &str, across: bool) -> (Value, Rect) {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return (Value::Null, Rect::NOTHING);
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == name && m["across"] == across => {
                let (x0, y0, w, hh) = x.shape.bounds();
                Some((m.clone(), Rect::from_min_size(pos2(x0, y0), vec2(w, hh))))
            }
            _ => None,
        })
        .unwrap_or((Value::Null, Rect::NOTHING))
}

fn first_across(h: &Harness<'_, App>, name: &str) -> u64 {
    view_along(h, name, true).0["first"].as_u64().unwrap_or(u64::MAX)
}

/// The middle of visual `name`'s sideways thumb, on the screen.
fn thumb_across(h: &Harness<'_, App>, name: &str) -> Pos2 {
    let (m, bar) = view_along(h, name, true);
    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    assert!(bar.is_positive(), "{name} has no sideways scroll bar");
    screen(
        h,
        pos2(bar.min.x + n("thumb_at") + n("thumb_len") / 2.0, bar.center().y),
    )
}

/// The categories of visual `name` drawn (their selection regions).
fn categories(h: &Harness<'_, App>, name: &str) -> Vec<String> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == name)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => action["point"]
                .as_array()?
                .iter()
                .find_map(|p| p["v"].as_str().map(str::to_string)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_thumb_and_the_wheel_scroll_a_charts_categories() {
    let mut h = charts_app();
    for name in ["cols", "steps"] {
        assert_eq!(first_across(&h, name), 0, "{name}");
        assert!(
            categories(&h, name).iter().any(|c| c == "G00"),
            "{name}: {:?}",
            categories(&h, name)
        );
        let thumb = thumb_across(&h, name);
        drag(&mut h, thumb, thumb + vec2(80.0, 0.0), Modifiers::NONE);
        settle(&mut h);
        assert!(
            first_across(&h, name) > 0,
            "{name}: {}",
            view_along(&h, name, true).0
        );
        let drawn = categories(&h, name);
        assert!(
            !drawn.is_empty() && !drawn.iter().any(|c| c == "G00"),
            "{name}: {drawn:?}"
        );
        // the thumb went right with the categories
        assert!(thumb_across(&h, name).x > thumb.x, "{name}");
        // the wheel over the chart (it has no bar down): back to the first category, then on
        let at = screen(&h, view_along(&h, name, true).1.center() - vec2(0.0, 60.0));
        wheel(&mut h, at, 4000.0);
        assert_eq!(first_across(&h, name), 0, "{name}");
        wheel(&mut h, at, -120.0);
        assert!(
            first_across(&h, name) > 0,
            "{name}: {}",
            view_along(&h, name, true).0
        );
    }
    // a labelled sideways scroll bar
    let node = h
        .query_all_by_label_contains("Scroll the categories")
        .next()
        .unwrap_or_else(|| panic!("no category scroll bar"));
    assert_eq!(node.accesskit_node().role(), egui::accesskit::Role::ScrollBar);
    assert_eq!(
        node.accesskit_node().orientation(),
        Some(egui::accesskit::Orientation::Horizontal)
    );
    sent_nothing(&h);
}

#[test]
fn a_wide_tables_thumb_drags_its_columns_sideways() {
    let mut h = charts_app();
    assert_eq!(first_across(&h, "wide"), 0);
    let down = view_along(&h, "wide", false).0["first"].clone();
    let thumb = thumb_across(&h, "wide");
    drag(&mut h, thumb, thumb + vec2(60.0, 0.0), Modifiers::NONE);
    settle(&mut h);
    assert!(first_across(&h, "wide") > 0, "{}", view_along(&h, "wide", true).0);
    // the rows stay where they were
    assert_eq!(view_along(&h, "wide", false).0["first"], down);
    let node = h
        .query_all_by_label_contains("Scroll the columns")
        .next()
        .unwrap_or_else(|| panic!("no column scroll bar"));
    assert_eq!(node.accesskit_node().role(), egui::accesskit::Role::ScrollBar);
    sent_nothing(&h);
}

#[test]
fn a_selected_chart_scrolls_instead_of_moving() {
    let mut h = charts_app();
    let page = h
        .state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    h.state_mut().cmd.visual = Some(VisualSel {
        page,
        visual: "cols".into(),
    });
    steps(&mut h, 3);
    let (_, before) = view_along(&h, "cols", true);
    let thumb = thumb_across(&h, "cols");
    drag(&mut h, thumb, thumb + vec2(80.0, 0.0), Modifiers::NONE);
    settle(&mut h);
    assert_eq!(count(&h, "visual.move"), 0);
    assert!(first_across(&h, "cols") > 0, "{}", view_along(&h, "cols", true).0);
    assert_eq!(view_along(&h, "cols", true).1, before);
    assert!(h.state().cmd.visual.as_ref().is_some_and(|v| v.visual == "cols"));
}

/// From right to left (G256) the first column or category is at the right: the thumb starts there, and
/// a drag, a click on the track or a key to the left goes on.
#[test]
fn a_visual_read_from_right_to_left_scrolls_from_its_right() {
    let mut h = charts_app();
    let ltr = thumb_across(&h, "cols");
    let page = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["name"].clone();
    h.state_mut().run(
        crate::actions::Call {
            id: "page.set_direction",
            params: json!({"page": page, "direction": "rtl"}),
        },
        crate::app::Then::Nothing,
    );
    settle(&mut h);
    steps(&mut h, 3);
    for name in ["cols", "wide"] {
        let thumb = thumb_across(&h, name);
        assert_eq!(first_across(&h, name), 0, "{name}");
        drag(&mut h, thumb, thumb - vec2(60.0, 0.0), Modifiers::NONE);
        settle(&mut h);
        assert!(
            first_across(&h, name) > 0,
            "{name}: {}",
            view_along(&h, name, true).0
        );
        assert!(thumb_across(&h, name).x < thumb.x, "{name}");
        let there = thumb_across(&h, name);
        drag(&mut h, there, there + vec2(90.0, 0.0), Modifiers::NONE);
        settle(&mut h);
        assert_eq!(first_across(&h, name), 0, "{name}");
    }
    let thumb = thumb_across(&h, "cols");
    assert!(thumb.x > ltr.x);
    let (_, bar) = view_along(&h, "cols", true);
    let end = screen(&h, pos2(bar.min.x + 14.0, bar.center().y));
    click_with(&mut h, end, Modifiers::NONE);
    settle(&mut h);
    let paged = first_across(&h, "cols");
    assert!(paged > 0);
    h.query_all_by_label_contains("Scroll the categories")
        .next()
        .unwrap()
        .focus();
    h.step();
    h.step();
    h.key_press(Key::ArrowRight);
    settle(&mut h);
    let back = first_across(&h, "cols");
    assert!(back < paged, "{back} {paged}");
    h.key_press(Key::ArrowLeft);
    settle(&mut h);
    assert_eq!(first_across(&h, "cols"), paged);
}

/// A column chart `cols` of 30 categories and 30 series in a 500 × 300 px box: its categories and
/// its legend both overflow.
fn legend_session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..30)
        .flat_map(|g| (0..30).map(move |k| format!("{{\"G{g:02}\", \"Series {k:02}\", {}}}", g + k + 1)))
        .collect();
    let m = format!(
        "let Source = #table(type table [Grp = text, Kind = text, Qty = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Stock"}));
    run(&mut s, "table.import", json!({"name": "Items", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "columnChart", "x": 40, "y": 60, "width": 500, "height": 300,
               "fields": [{"role": "Category", "field": "Items[Grp]"}, {"role": "Series", "field": "Items[Kind]"},
                          {"role": "Y", "field": "Sum(Items[Qty])"}]}),
    );
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.first_mut())
        .and_then(|p| p.visuals.last_mut())
    {
        v.name = "cols".into();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The chart's scroll bar of `unit`: what the renderer applied, and where it is.
fn bar_of(h: &Harness<'_, App>, unit: &str) -> (Value, Rect) {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return (Value::Null, Rect::NOTHING);
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && m["unit"] == unit => {
                let (x0, y0, w, hh) = x.shape.bounds();
                Some((m.clone(), Rect::from_min_size(pos2(x0, y0), vec2(w, hh))))
            }
            _ => None,
        })
        .unwrap_or((Value::Null, Rect::NOTHING))
}

#[test]
fn a_long_legend_scrolls_by_wheel_and_keys_apart_from_the_categories() {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, legend_session)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("stock.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    let first = |h: &Harness<'_, App>, unit: &str| bar_of(h, unit).0["first"].as_u64();
    assert_eq!(
        (first(&h, "entries"), first(&h, "categories")),
        (Some(0), Some(0))
    );
    // the wheel over the legend scrolls it alone, the wheel over the columns the categories alone
    let (_, legend) = bar_of(&h, "entries");
    let over = screen(&h, legend.center() - vec2(0.0, 8.0));
    wheel(&mut h, over, -120.0);
    let entry = first(&h, "entries");
    assert!(entry > Some(0), "{}", bar_of(&h, "entries").0);
    assert_eq!(first(&h, "categories"), Some(0));
    // at the legend's end too
    wheel(&mut h, over, -9000.0);
    wheel(&mut h, over, -9000.0);
    let entry = first(&h, "entries");
    assert_eq!(entry, bar_of(&h, "entries").0["last"].as_u64());
    assert_eq!(first(&h, "categories"), Some(0));
    let plot = screen(&h, bar_of(&h, "categories").1.center() - vec2(0.0, 80.0));
    wheel(&mut h, plot, -120.0);
    assert!(first(&h, "categories") > Some(0));
    assert_eq!(first(&h, "entries"), entry);
    // its bar, a labelled scroll bar, takes the focus and the keys
    h.get_by_label_contains("Scroll the legend of").focus();
    h.step();
    h.step();
    h.key_press(Key::Home);
    settle(&mut h);
    assert_eq!(first(&h, "entries"), Some(0));
    h.key_press(Key::End);
    settle(&mut h);
    assert_eq!(first(&h, "entries"), entry);
    sent_nothing(&h);
}

/// Items(Name, Qty, Goal): 300 rows; BIcraft's bullet, dumbbell, box plot and gauge of them by Name,
/// 400 × 250 px each.
fn own_session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..300)
        .map(|i| format!("{{\"R{i:03}\", {}, {}}}", 20 + i % 61, 50 + i % 7))
        .collect();
    let m = format!(
        "let Source = #table(type table [Name = text, Qty = number, Goal = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Stock"}));
    run(&mut s, "table.import", json!({"name": "Items", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    let (qty, goal) = ("Sum(Items[Qty])", "Sum(Items[Goal])");
    for (name, ty, x, y, fields) in [
        (
            "bullet",
            "bicraftBullet",
            40,
            60,
            json!([{"role": "category", "field": "Items[Name]"}, {"role": "value", "field": qty},
                   {"role": "target", "field": goal}]),
        ),
        (
            "dumbbell",
            "bicraftDumbbell",
            600,
            60,
            json!([{"role": "category", "field": "Items[Name]"}, {"role": "start", "field": qty},
                   {"role": "end", "field": goal}]),
        ),
        (
            "box",
            "bicraftBoxPlot",
            40,
            360,
            json!([{"role": "category", "field": "Items[Name]"}, {"role": "sample", "field": "Items[Goal]"},
                   {"role": "value", "field": qty}]),
        ),
        (
            "gauge",
            "bicraftGaugeKpi",
            600,
            360,
            json!([{"role": "multiples", "field": "Items[Name]"}, {"role": "value", "field": qty}]),
        ),
    ] {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 400, "height": 250,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = name.into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The bullet, the dumbbell, the box plot (sideways) and the gauge reach their last item by the wheel,
/// the bar's keys and its thumb, and the bar tells assistive technology the place and the number.
#[test]
fn bicrafts_own_visuals_scroll_the_items_without_room() {
    let mut h = app_of(own_session);
    for name in ["bullet", "dumbbell", "box", "gauge"] {
        let (m, bar) = view(&h, name);
        let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
        assert_eq!(
            (m["first"].as_u64(), m["count"].as_u64()),
            (Some(0), Some(300)),
            "{name}: {m}"
        );
        assert_eq!(m["across"] == true, name == "box", "{name}: {m}");
        let at = screen(&h, items_middle(&h, name));
        wheel(&mut h, at, -120.0);
        assert!(first(&h, name) > 0, "{name}: {}", view(&h, name).0);
        // the thumb, from where it was, to the other end and past it
        h.state_mut().scroll.clear();
        settle(&mut h);
        let (from, by) = if name == "box" {
            (
                pos2(bar.min.x + n("thumb_at") + 4.0, bar.center().y),
                vec2(900.0, 0.0),
            )
        } else {
            (
                pos2(bar.center().x, bar.min.y + n("thumb_at") + 4.0),
                vec2(0.0, 900.0),
            )
        };
        let from = screen(&h, from);
        drag(&mut h, from, from + by, Modifiers::NONE);
        settle(&mut h);
        let (end, _) = view(&h, name);
        let last = end["first"].as_u64().unwrap_or(0) + end["shown"].as_u64().unwrap_or(0);
        assert!(last >= 300, "{name}: {end}");
    }
    let what = |s: &str| format!("Scroll the {s}: {s} ");
    let bars = |h: &Harness<'_, App>, s: &str| -> Vec<String> {
        h.query_all_by_label_contains(&what(s))
            .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
            .collect()
    };
    assert_eq!(bars(&h, "categories").len(), 3);
    let label = bars(&h, "small multiples").pop().unwrap_or_default();
    assert!(label.ends_with("–300 / 300"), "{label}");
    h.get_by_label(&label).focus();
    h.step();
    h.key_press(Key::Home);
    settle(&mut h);
    assert_eq!(first(&h, "gauge"), 0);
    h.key_press(Key::ArrowDown);
    settle(&mut h);
    let (m, _) = view(&h, "gauge");
    assert_eq!(m["first"], m["per"], "a row of gauges: {m}");
    sent_nothing(&h);
}

/// In Reading view a finger on the items scrolls them, and on the bar drags its thumb.
#[test]
fn a_finger_scrolls_the_items_in_reading_view() {
    let mut h = app_of(own_session);
    let finger = |h: &mut Harness<'_, App>, from: Pos2, by: egui::Vec2| {
        let touch = |phase, pos| Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos,
            force: None,
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.event(touch(egui::TouchPhase::Start, from));
        h.event(Event::PointerMoved(from));
        h.event(button(from, true));
        h.step();
        for k in [0.5, 1.0] {
            h.event(touch(egui::TouchPhase::Move, from + by * k));
            h.event(Event::PointerMoved(from + by * k));
            h.step();
        }
        h.event(touch(egui::TouchPhase::End, from + by));
        h.event(button(from + by, false));
        h.event(Event::PointerGone);
        h.step();
        settle(h);
    };
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
    settle(&mut h);
    let at = screen(&h, items_middle(&h, "bullet"));
    finger(&mut h, at, vec2(0.0, -80.0));
    let there = first(&h, "bullet");
    assert!(there > 0, "{}", view(&h, "bullet").0);
    finger(&mut h, at, vec2(0.0, 400.0));
    assert_eq!(first(&h, "bullet"), 0);
    // as a mouse, which selects, does not
    drag(&mut h, at, at + vec2(0.0, -80.0), Modifiers::NONE);
    settle(&mut h);
    assert_eq!(first(&h, "bullet"), 0);
    let (thumb, _) = thumb_and_track(&h, "bullet");
    finger(&mut h, thumb, vec2(0.0, 900.0));
    let (m, _) = view(&h, "bullet");
    assert!(
        m["first"].as_u64().unwrap_or(0) + m["shown"].as_u64().unwrap_or(0) >= 300,
        "{m}"
    );
    sent_nothing(&h);
}

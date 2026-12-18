//! A slicer whose items overflow it scrolls on the canvas (#35, G165; egui_kittest over an engine
//! session): the classic list and the new list slicer scroll by their thumb and the mouse wheel,
//! an item past the first page is selected (and Ctrl+clicked) after scrolling, a button slicer
//! whose tiles wrap scrolls by rows of tiles, a classic slicer's horizontal tiles scroll sideways,
//! a press on a selected slicer's scroll bar scrolls it instead of moving it, and the scroll bar
//! names the slicer in the accessibility tree.
//! Scrolling is the app's view state: nothing is sent to the engine.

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

/// Items(Name): 300 values V000 … V299; on the page a classic slicer `list`, a new list slicer
/// `newlist` and a button slicer `buttons` on Items[Name], 300 × 250 px each (the items do not
/// fit).
pub(super) fn session() -> Session {
    stock(&[
        ("list", "slicer", 40, 300, 250),
        ("newlist", "listSlicer", 400, 300, 250),
        ("buttons", "advancedSlicerVisual", 760, 300, 250),
    ])
}

/// Items(Name) as [`session`]'s, and a classic slicer `tiles` laid out horizontally, 400 × 80 px
/// (its 300 tiles do not fit across).
pub(super) fn tiles_session() -> Session {
    let mut s = stock(&[("tiles", "slicer", 40, 400, 80)]);
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": "tiles",
                "objects": [{"object": "general", "property": "orientation", "value": 1}]}),
    )
    .unwrap_or_else(|e| panic!("visual.format: {e}"));
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A session over Items(Name) with slicers on Items[Name]: (name, type, x, width, height).
fn stock(visuals: &[(&str, &str, i64, i64, i64)]) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..300).map(|i| format!("{{\"V{i:03}\"}}")).collect();
    let m = format!(
        "let Source = #table(type table [Name = text], {{{}}}) in Source",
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
    for (name, ty, x, w, h) in visuals {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": 60, "width": w, "height": h,
                   "fields": [{"role": "Values", "field": "Items[Name]"}]}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = (*name).into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

pub(super) fn app() -> Harness<'static, App> {
    app_of(session)
}

/// The app on the session `make` gives.
pub(super) fn app_of(make: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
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

pub(super) fn settle(h: &mut Harness<'_, App>) {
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

pub(super) fn first(h: &Harness<'_, App>, name: &str) -> u64 {
    view(h, name).0["first"].as_u64().unwrap_or(u64::MAX)
}

/// Slicer `name`'s items drawn (their toggle regions): value and report rectangle.
fn items(h: &Harness<'_, App>, name: &str) -> Vec<(String, Rect)> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == name)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "slicer_toggle" => {
                let (x0, y0, w, hh) = x.shape.bounds();
                Some((
                    action["value"].as_str()?.to_string(),
                    Rect::from_min_size(pos2(x0, y0), vec2(w, hh)),
                ))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn drawn(h: &Harness<'_, App>, name: &str) -> Vec<String> {
    items(h, name).into_iter().map(|(v, _)| v).collect()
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
    assert!(bar.is_positive(), "{name} has no scroll bar");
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

pub(super) fn page(h: &Harness<'_, App>) -> String {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/name"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Slicer `name`'s selected values in the snapshot.
pub(super) fn selected(h: &Harness<'_, App>, name: &str) -> Vec<String> {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages/0/visuals"))
        .and_then(Value::as_array)
        .and_then(|vs| vs.iter().find(|v| v["name"] == name))
        .and_then(|v| v.pointer("/slicer/selected"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

#[test]
fn list_slicers_scroll_by_their_thumb_and_the_wheel() {
    let mut h = app();
    for name in ["list", "newlist"] {
        assert!(
            drawn(&h, name).contains(&"V000".to_string()),
            "{name}: {:?}",
            drawn(&h, name)
        );
        assert!(!drawn(&h, name).contains(&"V299".to_string()), "{name}");
        assert_eq!(first(&h, name), 0, "{name}: {}", view(&h, name).0);
        let (thumb, _) = thumb_and_track(&h, name);
        drag(&mut h, thumb, thumb + vec2(0.0, 80.0), Modifiers::NONE);
        settle(&mut h);
        assert!(first(&h, name) > 0, "{name}: {}", view(&h, name).0);
        let d = drawn(&h, name);
        assert!(!d.contains(&"V000".to_string()) && !d.is_empty(), "{name}: {d:?}");
        // the items stay left of the scroll bar
        let bar = view(&h, name).1;
        assert!(
            items(&h, name).iter().all(|(_, r)| r.max.x <= bar.min.x + 0.5),
            "{name}"
        );
        // the wheel over the items: back up to the first, then down again
        let at = screen(&h, items_middle(&h, name));
        wheel(&mut h, at, 4000.0);
        assert_eq!(first(&h, name), 0, "{name}");
        wheel(&mut h, at, -120.0);
        assert!(first(&h, name) > 0, "{name}: {}", view(&h, name).0);
    }
    sent_nothing(&h);
}

#[test]
fn an_item_past_the_first_page_is_selected_after_scrolling() {
    let mut h = app();
    // End on the scroll bar, which names the slicer
    let label = h
        .query_all_by_label_contains("Scroll Name")
        .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
        .find(|l| l.contains("Slicer"))
        .unwrap_or_else(|| panic!("no slicer scroll bar"));
    assert!(label.ends_with("/ 300"), "{label}");
    let node = h.get_by_label(&label);
    assert_eq!(node.accesskit_node().role(), egui::accesskit::Role::ScrollBar);
    node.focus();
    h.step();
    h.step();
    h.key_press(Key::End);
    settle(&mut h);
    assert!(
        drawn(&h, "list").contains(&"V299".to_string()),
        "{:?}",
        drawn(&h, "list")
    );
    let at = |h: &Harness<'_, App>, v: &str| {
        let r = items(h, "list")
            .into_iter()
            .find(|(x, _)| x == v)
            .unwrap_or_else(|| panic!("{v} not drawn"))
            .1;
        screen(h, r.center())
    };
    let p = at(&h, "V299");
    click_with(&mut h, p, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(selected(&h, "list"), vec!["V299".to_string()]);
    // the scroll position stays, and Ctrl+click adds an item
    assert!(drawn(&h, "list").contains(&"V298".to_string()));
    let p = at(&h, "V298");
    click_with(&mut h, p, Modifiers::COMMAND);
    settle(&mut h);
    let mut sel = selected(&h, "list");
    sel.sort();
    assert_eq!(sel, vec!["V298".to_string(), "V299".to_string()]);
}

#[test]
fn a_button_slicer_scrolls_by_rows_of_tiles() {
    let mut h = app();
    let before = items(&h, "buttons");
    assert!(before.iter().any(|(v, _)| v == "V000"), "{before:?}");
    assert!(!before.iter().any(|(v, _)| v == "V299"));
    // the tiles keep a readable height
    assert!(before.iter().all(|(_, r)| r.height() >= 20.0), "{before:?}");
    let shown = view(&h, "buttons").0["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{}", view(&h, "buttons").0);
    let (_, track) = thumb_and_track(&h, "buttons");
    click_with(&mut h, track, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(first(&h, "buttons"), shown, "{}", view(&h, "buttons").0);
    // a whole row of tiles went past: the first tile drawn starts a row
    let after = items(&h, "buttons");
    let cols = before
        .iter()
        .filter(|(_, r)| (r.min.y - before[0].1.min.y).abs() < 0.5)
        .count() as u64;
    assert!(cols > 1, "{before:?}");
    let want = format!("V{:03}", shown * cols);
    assert_eq!(after.first().map(|(v, _)| v.clone()), Some(want), "{after:?}");
    sent_nothing(&h);
}

#[test]
fn a_selected_slicer_scrolls_instead_of_moving() {
    let mut h = app();
    let page = page(&h);
    h.state_mut().cmd.visual = Some(VisualSel {
        page,
        visual: "list".into(),
    });
    steps(&mut h, 3);
    let (_, before) = view(&h, "list");
    let (thumb, _) = thumb_and_track(&h, "list");
    drag(&mut h, thumb, thumb + vec2(0.0, 80.0), Modifiers::NONE);
    settle(&mut h);
    assert_eq!(count(&h, "visual.move"), 0);
    assert!(first(&h, "list") > 0, "{}", view(&h, "list").0);
    assert_eq!(view(&h, "list").1, before);
    assert!(h.state().cmd.visual.as_ref().is_some_and(|v| v.visual == "list"));
}

#[test]
fn a_new_search_shows_the_slicers_list_from_its_top() {
    let mut h = app();
    h.state_mut().scroll.insert("list".into(), 100);
    h.state_mut().scroll.insert("newlist".into(), 40);
    settle(&mut h);
    assert_eq!(first(&h, "list"), 100);
    // the next snapshot carries a search for `list` only
    let mut next: Value = h
        .state()
        .loaded
        .as_ref()
        .map(|l| (*l.snap).clone())
        .unwrap_or_default();
    if let Some(vs) = next
        .pointer_mut("/report/pages/0/visuals")
        .and_then(Value::as_array_mut)
    {
        for v in vs.iter_mut().filter(|v| v["name"] == "list") {
            v["slicer"]["search"] = json!("V2");
        }
    }
    crate::visual_scroll::searched(h.state_mut(), &next);
    assert_eq!(h.state().scroll.get("list"), None);
    assert_eq!(h.state().scroll.get("newlist"), Some(&40));
    // the same snapshot again keeps the reader's place
    h.state_mut().scroll.insert("list".into(), 7);
    let same: Value = h
        .state()
        .loaded
        .as_ref()
        .map(|l| (*l.snap).clone())
        .unwrap_or_default();
    crate::visual_scroll::searched(h.state_mut(), &same);
    assert_eq!(h.state().scroll.get("list"), Some(&7));
}

#[test]
fn a_classic_slicers_tiles_scroll_sideways() {
    let mut h = app_of(tiles_session);
    let (m, bar) = view(&h, "tiles");
    assert_eq!(m["across"], true, "{m}");
    let d = drawn(&h, "tiles");
    assert!(
        d.contains(&"V000".to_string()) && !d.contains(&"V299".to_string()),
        "{d:?}"
    );
    // the tiles stay above their scroll bar
    assert!(
        items(&h, "tiles").iter().all(|(_, r)| r.max.y <= bar.min.y + 0.5),
        "{:?} {bar:?}",
        items(&h, "tiles")
    );
    // the plain wheel over the tiles scrolls them sideways (the slicer has no bar down)
    let at = screen(&h, items_middle(&h, "tiles"));
    wheel(&mut h, at, -120.0);
    let after_wheel = first(&h, "tiles");
    assert!(after_wheel > 0, "{}", view(&h, "tiles").0);
    // the scroll bar, sideways in the accessibility tree, takes Right and End
    let label = h
        .query_all_by_label_contains("Scroll ")
        .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
        .find(|l| l.ends_with("/ 300"))
        .unwrap_or_else(|| panic!("no tile scroll bar"));
    let node = h.get_by_label(&label);
    assert_eq!(
        node.accesskit_node().orientation(),
        Some(egui::accesskit::Orientation::Horizontal)
    );
    node.focus();
    h.step();
    h.step();
    h.key_press(Key::ArrowRight);
    settle(&mut h);
    assert_eq!(first(&h, "tiles"), after_wheel + 1, "{}", view(&h, "tiles").0);
    h.key_press(Key::End);
    settle(&mut h);
    let p = items(&h, "tiles")
        .into_iter()
        .find(|(v, _)| v == "V299")
        .unwrap_or_else(|| panic!("V299 not drawn: {:?}", drawn(&h, "tiles")))
        .1;
    // a tile clicked after scrolling is the one selected
    let p = screen(&h, p.center());
    click_with(&mut h, p, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(selected(&h, "tiles"), vec!["V299".to_string()]);
}

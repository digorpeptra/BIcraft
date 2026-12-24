//! An organization chart larger than its visual (docs/formats/chart-pack.md "Organization
//! chart"): in Reading view a drag moves its tree and selects nothing, the bars take the keyboard,
//! a labelled button takes it back, and the report is never changed; in the Report view the same
//! drag moves the visual.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{click_with, drag, key};
use super::harness;
use crate::App;
use crate::shell::Caps;
use bicraft_render::hits::HitAction;

/// 85 nodes, four under each, in a visual of 420 × 110.
fn session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..85)
        .map(|i| match i {
            0 => "{\"n0\", null}".to_string(),
            _ => format!("{{\"n{i}\", \"n{}\"}}", (i - 1) / 4),
        })
        .collect();
    let m = format!(
        "#table(type table [Id = text, Parent = nullable text], {{{}}})",
        rows.join(", ")
    );
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "bicraftOrgChart", "x": 100, "y": 100, "width": 500, "height": 170,
                "fields": [{"role": "id", "field": "T[Id]"}, {"role": "parent", "field": "T[Parent]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn open(reading: bool) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    settle(&mut h);
    if reading {
        crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
        settle(&mut h);
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    h
}

fn settle(h: &mut Harness<'_, App>) {
    steps(h, 6);
    for _ in 0..100 {
        h.step();
        if h.state().calls_pending() == 0 && h.state().shown.is_some() {
            break;
        }
    }
    steps(h, 3);
}

/// The tree's bar on screen (`across` or not) and its first step drawn.
fn bar(h: &Harness<'_, App>, across: bool) -> (Rect, u64) {
    let (_, img) = h.state().shown.as_ref().unwrap();
    let pl = h.state().placed.unwrap();
    img.as_ref()
        .unwrap()
        .hits
        .iter()
        .find_map(|hit| match &hit.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && m["across"] == across => {
                assert_eq!(m["unit"], "tree");
                let (x, y, w, hh) = hit.shape.bounds();
                let r = Rect::from_min_size(pl.rect.min + vec2(x, y) * pl.zoom, vec2(w, hh) * pl.zoom);
                Some((r, m["first"].as_u64().unwrap()))
            }
            _ => None,
        })
        .expect("the tree has a scroll bar")
}

/// The middle of the tree on screen.
fn middle(h: &Harness<'_, App>) -> Pos2 {
    let (across, down) = (bar(h, true).0, bar(h, false).0);
    Pos2::new(across.center().x, down.center().y)
}

fn selected(h: &Harness<'_, App>) -> bool {
    h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["interaction"]["selected"].is_object())
}

fn place(h: &Harness<'_, App>) -> Value {
    let v = &h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0];
    json!([v["x"], v["y"]])
}

#[test]
fn a_tree_is_dragged_in_reading_view_and_taken_back() {
    let mut h = open(true);
    let (start, zoom) = (bar(&h, true).1, h.state().placed.unwrap().zoom);
    assert!(start > 0, "it opens on its root");
    assert!(h.query_by_label("Back to the start").is_none());
    let at = middle(&h);
    // the tree follows the pointer: 80 report pixels to the left, ten steps on
    drag(&mut h, at, at - vec2(80.0 * zoom, 0.0), Modifiers::NONE);
    settle(&mut h);
    assert_eq!(bar(&h, true).1, start + 10);
    assert!(!selected(&h), "a drag selects nothing");
    // the bar from the keyboard
    let label = |h: &Harness<'_, App>| {
        h.query_all_by_role(egui::accesskit::Role::ScrollBar)
            .filter_map(|n| n.accesskit_node().label())
            .find(|l| l.starts_with("Move the tree sideways"))
    };
    let name = label(&h).expect("a labelled bar");
    h.get_by_label(&name).focus();
    steps(&mut h, 2);
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(bar(&h, true).1, start + 9);
    // back
    let button = h.get_by_label("Back to the start").rect().center();
    click_with(&mut h, button, Modifiers::NONE);
    settle(&mut h);
    assert_eq!(bar(&h, true).1, start);
    assert!(h.query_by_label("Back to the start").is_none());
    assert!(h.state().scroll.is_empty());
}

#[test]
fn in_the_report_view_the_same_drag_moves_the_visual() {
    let mut h = open(false);
    let (start, was) = (bar(&h, true).1, place(&h));
    let at = middle(&h);
    drag(&mut h, at, at + vec2(60.0, 40.0), Modifiers::NONE);
    settle(&mut h);
    assert_ne!(place(&h), was);
    assert_eq!(bar(&h, true).1, start);
}

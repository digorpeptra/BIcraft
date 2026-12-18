//! The canvas against Power BI Desktop's own (crates/ui/tests/desktop/canvas_editing.json,
//! recorded in Desktop 2.161.851.0): where a dragged or resized visual lands with smart guides
//! on or off and Snap to grid at two zooms, and what View › Lock objects stops.

use egui::{Key, Modifiers, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::Value;

use super::backstage_tests::steps;
use super::canvas_ui_tests::{app, click_rep, count, drag, find, key, rect_of, screen, visuals, zoom};
use crate::App;
use crate::canvas::{self, Gesture, Handle, Kind};
use crate::registry::Tab as RTab;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../../tests/desktop/canvas_editing.json")).unwrap()
}

fn rect(v: &Value) -> Rect {
    let n = |i: usize| v[i].as_f64().unwrap() as f32;
    Rect::from_min_size(pos2(n(0), n(1)), vec2(n(2), n(3)))
}

/// Every recorded drag, replayed through the canvas's gesture: the visual lands where Desktop
/// left it (x exactly; y within the set's `y_within`).
#[test]
fn drags_land_where_desktop_puts_them() {
    let c = corpus();
    let page = vec2(
        c["page"][0].as_f64().unwrap() as f32,
        c["page"][1].as_f64().unwrap() as f32,
    );
    let others: Vec<Rect> = c["others"].as_array().unwrap().iter().map(rect).collect();
    let dragged = rect(&c["dragged"]);
    let mut checked = 0;
    for set in c["drags"].as_array().unwrap() {
        let zoom = set["zoom"].as_f64().unwrap() as f32;
        let snap = set["smart_guides"]
            .as_bool()
            .unwrap()
            .then_some(canvas::SNAP / zoom);
        let grid = set["grid"]
            .as_bool()
            .unwrap()
            .then_some(Vec2::splat(canvas::GRID));
        let y_within = set["y_within"].as_f64().unwrap_or(0.0) as f32;
        let (kind, start) = match set["kind"].as_str().unwrap() {
            "move" => (Kind::Move, dragged.center()),
            "resize_se" => (Kind::Resize(Handle::SE), Handle::SE.pos(dragged)),
            k => panic!("kind {k}"),
        };
        for case in set["cases"].as_array().unwrap() {
            let d = vec2(
                case["delta"][0].as_f64().unwrap() as f32,
                case["delta"][1].as_f64().unwrap() as f32,
            );
            let mut g = Gesture {
                page: "p".into(),
                kind: kind.clone(),
                start,
                items: vec![("v".into(), dragged)],
                now: vec![("v".into(), dragged)],
                band: None,
                guides: Vec::new(),
            };
            canvas::update(&mut g, start + d, &others, page, snap, grid, Modifiers::NONE);
            let got = g.now[0].1;
            let want = &case["got"];
            let at = format!("{} · delta {d:?}: BIcraft {got:?}, Desktop {want}", set["note"]);
            assert_eq!(got.min.x, want[0].as_f64().unwrap() as f32, "{at}");
            assert!(
                (got.min.y - want[1].as_f64().unwrap() as f32).abs() <= y_within,
                "{at}"
            );
            if let Some(w) = want.get(2) {
                assert_eq!(got.width(), w.as_f64().unwrap() as f32, "{at}");
                assert_eq!(got.height(), want[3].as_f64().unwrap() as f32, "{at}");
            }
            checked += 1;
        }
    }
    assert!(checked >= 50, "{checked} drags");
}

/// With View › Lock objects on, each recorded action changes the page exactly when it did in
/// Desktop: drags, resizes and arrow nudges are stopped; Delete, Cut, Align and Group still act.
#[test]
fn lock_objects_stops_what_desktop_stops() {
    let c = corpus();
    let actions = c["lock_objects"]["actions"].as_array().unwrap();
    assert!(!c["lock_objects"]["saved_in_file"].as_bool().unwrap());
    for a in actions {
        let action = a["action"].as_str().unwrap();
        let mut h = app();
        h.state_mut().prefs.lock_objects = true;
        let (card, rc) = find(h.state(), "card");
        let (slicer, rs) = find(h.state(), "slicer");
        let before = visuals(h.state(), 0);
        let z = zoom(h.state());
        click_rep(&mut h, rc.center(), Modifiers::NONE);
        match action {
            "drag" => {
                let from = screen(h.state(), rc.center());
                drag(&mut h, from, from + vec2(40.0, 30.0) * z, Modifiers::ALT);
            }
            "resize" => {
                let from = screen(h.state(), Handle::SE.pos(rc));
                drag(&mut h, from, from + vec2(30.0, 30.0) * z, Modifiers::ALT);
            }
            "nudge" => key(&mut h, Key::ArrowRight, Modifiers::NONE),
            "delete" => key(&mut h, Key::Delete, Modifiers::NONE),
            "cut" => key(&mut h, Key::X, Modifiers::COMMAND),
            "align" | "group" => {
                click_rep(&mut h, rs.center(), Modifiers::COMMAND);
                format_menu(&mut h, action);
            }
            other => panic!("action {other}"),
        }
        let changed = visuals(h.state(), 0) != before;
        assert_eq!(
            changed,
            a["changed"].as_bool().unwrap(),
            "{action} with Lock objects on"
        );
        if action == "align" {
            assert_eq!(rect_of(h.state(), &card).max.x, rect_of(h.state(), &slicer).max.x);
        }
    }
    assert!(actions.len() >= 7);
}

/// The Format tab's Align › Align right (the card and the slicer share their left edge), or Group,
/// on the selection.
fn format_menu(h: &mut Harness<'static, App>, action: &str) {
    h.state_mut().ribbon_tab = RTab::Format;
    steps(h, 3);
    if action == "align" {
        h.get_by_label("Align").click();
        steps(h, 3);
        h.get_by_label("Align right").click();
    } else {
        h.get_by_label("Group").click();
    }
    steps(h, 4);
    let id = if action == "align" {
        "visual.align"
    } else {
        "visual.group"
    };
    assert_eq!(count(h, id), 1, "{action}");
}

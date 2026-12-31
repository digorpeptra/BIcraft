//! A BIcraft Map on the page (docs/formats/chart-pack.md "Map"): the wheel brings the place under
//! the pointer nearer, a drag in Reading view moves the map and selects nothing, its buttons are
//! labelled widgets the keyboard uses, the last one takes it back, and the report is never changed;
//! in the Report view the same drag moves the visual.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::{Key, Modifiers, Pos2, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{drag, key};
use super::harness;
use crate::App;
use crate::shell::Caps;

fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "T", "m": "#table(type table [Place = text], {{\"France\"}, {\"Spain\"}, {\"Poland\"}})"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "bicraftMap", "x": 100, "y": 100, "width": 700, "height": 420,
                "fields": [{"role": "location", "field": "T[Place]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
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

fn open(reading: bool) -> Harness<'static, App> {
    open_with(reading, session)
}

fn open_with(reading: bool, session: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    settle(&mut h);
    if reading {
        crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
        settle(&mut h);
    }
    h
}

/// The view the page shows, and the map on screen.
fn view(h: &Harness<'_, App>) -> (Value, Rect) {
    let (_, img) = h.state().shown.as_ref().unwrap();
    let pl = h.state().placed.unwrap();
    img.as_ref()
        .unwrap()
        .hits
        .iter()
        .find_map(|hit| match &hit.action {
            HitAction::Menu(m) if m["kind"] == "map_view" => {
                let (x, y, ..) = hit.shape.bounds();
                let n = |i: usize| m["area"][i].as_f64().unwrap() as f32;
                let r = Rect::from_min_size(pl.rect.min + vec2(x, y) * pl.zoom, vec2(n(2), n(3)) * pl.zoom);
                Some((m.clone(), r))
            }
            _ => None,
        })
        .expect("the page has a map")
}

fn num(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap()
}

/// Where the first bubble is on screen.
fn bubble(h: &Harness<'_, App>) -> Pos2 {
    let (_, img) = h.state().shown.as_ref().unwrap();
    let pl = h.state().placed.unwrap();
    let hits = &img.as_ref().unwrap().hits;
    let b = hits
        .iter()
        .find(|x| x.tip.iter().any(|(_, t)| t == "France"))
        .expect("France is drawn")
        .shape
        .bounds();
    pl.rect.min + vec2(b.0 + b.2 / 2.0, b.1 + b.3 / 2.0) * pl.zoom
}

fn wheel(h: &mut Harness<'_, App>, at: Pos2, by: f32) {
    h.hover_at(at);
    steps(h, 2);
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, by),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    steps(h, 40);
    settle(h);
}

#[test]
fn a_map_is_brought_nearer_moved_and_taken_back() {
    let mut h = open(true);
    let (start, area) = view(&h);
    assert_eq!(start["whole"], true);
    assert!(h.query_by_label("Back to the whole map").is_none());
    // the place under the pointer stays under it
    let at = bubble(&h);
    wheel(&mut h, at, 200.0);
    let (near, _) = view(&h);
    assert!(num(&near, "side") > 1.5 * num(&start, "side"), "{near}");
    assert!((bubble(&h) - at).length() < 3.0, "{:?} {at:?}", bubble(&h));
    // a drag moves the map with the pointer and selects nothing
    let from = area.center() - vec2(0.0, 40.0);
    drag(&mut h, from, from + vec2(60.0, 0.0), Modifiers::NONE);
    settle(&mut h);
    assert!((bubble(&h) - at - vec2(60.0, 0.0)).length() < 4.0);
    let snap = &h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0];
    assert!(!snap["interaction"]["selected"].is_object());
    // the buttons, by the keyboard
    let side = num(&view(&h).0, "side");
    h.get_by_label("Zoom in").focus();
    steps(&mut h, 2);
    key(&mut h, Key::Enter, Modifiers::NONE);
    settle(&mut h);
    assert!(num(&view(&h).0, "side") > 1.4 * side);
    let x = bubble(&h).x;
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    settle(&mut h);
    assert!(bubble(&h).x < x - 40.0);
    h.get_by_label("Back to the whole map").click();
    settle(&mut h);
    assert_eq!(view(&h).0["side"], start["side"]);
    assert!(h.query_by_label("Back to the whole map").is_none());
    assert!(
        !h.state().loaded.as_ref().unwrap().snap["dirty"]
            .as_bool()
            .unwrap_or(false)
    );
}

#[test]
fn a_drag_in_the_report_view_moves_the_visual_not_its_map() {
    let mut h = open(false);
    let (start, area) = view(&h);
    let from = area.center() - vec2(0.0, 60.0);
    drag(&mut h, from, from + vec2(40.0, 0.0), Modifiers::NONE);
    settle(&mut h);
    let (after, moved) = view(&h);
    assert_eq!((&after["x"], &after["side"]), (&start["x"], &start["side"]));
    assert!(moved.min.x > area.min.x + 10.0, "{moved:?} {area:?}");
}

fn formatted(objects: &[(&str, Value)]) -> Session {
    let mut s = session();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let visual = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    let objects: Vec<Value> = objects
        .iter()
        .map(|(p, v)| json!({"object": "map", "property": p, "value": v}))
        .collect();
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": visual, "objects": objects}),
    )
    .unwrap();
    s
}

#[test]
fn a_globe_turns_under_the_pointer_and_with_the_arrows() {
    let globe = || formatted(&[("plan", json!("globe")), ("center", json!("africa"))]);
    let mut h = open_with(true, globe);
    let (start, area) = view(&h);
    assert_eq!(start["plan"], "globe");
    let at = bubble(&h);
    let from = area.center();
    drag(&mut h, from, from + vec2(40.0, 25.0), Modifiers::NONE);
    settle(&mut h);
    let by = bubble(&h) - at;
    assert!(by.x > 15.0 && by.y > 8.0, "{by:?}");
    // the place under the pointer stays under it
    let at = bubble(&h);
    wheel(&mut h, at, 150.0);
    assert!((bubble(&h) - at).length() < 4.0, "{:?} {at:?}", bubble(&h));
    h.get_by_label("Back to the whole map").click();
    settle(&mut h);
    h.get_by_label("Zoom in").focus();
    steps(&mut h, 2);
    let x = num(&view(&h).0, "x");
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    settle(&mut h);
    assert!(num(&view(&h).0, "x") > x + 100_000.0);
}

/// The Format pane offers true areas for areas coloured on Mercator's plan, in one click, and
/// changes nothing by itself.
#[test]
fn true_areas_are_offered_for_coloured_areas() {
    let cards = |s: &Session| {
        let snap = s.snapshot();
        let cards = crate::pack_cards::cards_of(&snap["report"]["pages"][0]["visuals"][0]).unwrap();
        cards.into_iter().find(|c| c["object"] == "map").unwrap()
    };
    assert!(cards(&session())["offer"].is_null());
    let mut s = formatted(&[("style", json!("areas"))]);
    let card = cards(&s);
    assert_eq!(card["offer"]["value"], "equalEarth");
    let mut out = Vec::new();
    {
        let mut drafts = Default::default();
        let mut ready = false;
        let mut h = Harness::new_ui(|ui| {
            // (the fonts are there from the frame after)
            if !std::mem::replace(&mut ready, true) {
                crate::fonts::install(ui.ctx());
                return;
            }
            let mut cx = crate::pack_cards::Ctx {
                images: &[],
                values: &[],
                l: crate::i18n::Lang::En,
                own: None,
                pending: &Default::default(),
                drafts: &mut drafts,
                swatches: &[],
                visual: "v",
                enabled: true,
                why: "",
                measures: &[],
                rules: None,
                drawing: None,
            };
            let mut open = std::collections::BTreeSet::from(["pack:map".to_string()]);
            out.extend(crate::pack_cards::ui(
                ui,
                &mut cx,
                std::slice::from_ref(&card),
                &mut open,
                "",
            ));
        });
        h.run();
        h.get_by_label("Compare areas fairly").click();
        h.run();
    }
    assert_eq!(out.len(), 1, "{out:?}");
    let mut p = out[0].params.clone();
    p["page"] = json!(s.report.as_ref().unwrap().pages[0].name);
    p["visual"] = json!(s.report.as_ref().unwrap().pages[0].visuals[0].name);
    s.execute("visual.format", &p).unwrap();
    assert!(cards(&s)["offer"].is_null());
}

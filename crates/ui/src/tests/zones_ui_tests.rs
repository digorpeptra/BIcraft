//! The Layout mode (docs/formats/visual-zones.md): the arithmetic of a gesture, and on the page a
//! legend moved by the mouse and sized from the keyboard, one undo step each, its numbers in the
//! Format pane while it moves.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::canvas::Handle;
use crate::ribbon::VisualSel;
use crate::shell::Caps;
use crate::zones_ui::{LEAST, Part, edits, moved, on, snapped, toggle, write};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

/// A zone stays in the visual and keeps its least size, whatever the gesture; an edge near another one
/// takes its place.
#[test]
fn a_gesture_stays_inside_and_snaps() {
    let from = rect(20.0, 20.0, 40.0, 30.0);
    for (x, y) in [(500.0, 500.0), (-500.0, -500.0), (30.0, -70.0)] {
        for h in Handle::ALL.into_iter().map(Some).chain([None]) {
            let r = moved(from, h, vec2(x, y));
            assert!(
                r.min.x >= 0.0 && r.min.y >= 0.0 && r.max.x <= 100.0 && r.max.y <= 100.0,
                "{h:?} {r:?}"
            );
            assert!(r.width() >= LEAST && r.height() >= LEAST, "{h:?} {r:?}");
        }
    }
    let other = rect(70.0, 5.0, 20.0, 40.0);
    let near = vec2(2.0, 2.0);
    let (r, guides) = snapped(from, Some(Handle::E), vec2(9.0, 0.0), &[other], near);
    assert_eq!((r.max.x, guides), (70.0, vec![(true, 70.0)]));
    let (r, _) = snapped(from, None, vec2(-19.0, -14.2), &[other], near);
    assert_eq!(r.min, pos2(0.0, 5.0));
    // too far: where the hand puts it
    let (r, guides) = snapped(from, Some(Handle::E), vec2(5.0, 0.0), &[other], near);
    assert_eq!((r.max.x, guides), (65.0, vec![]));
}

/// Read from right to left, a zone counts from the right; the inner edge of a band is its size.
#[test]
fn a_gesture_gives_the_settings_of_its_side() {
    let get = |l: &[(&'static str, Value)], k: &str| l.iter().find(|x| x.0 == k).map(|x| x.1.clone());
    let e = edits(Part::Legend, None, "right", rect(60.0, 10.0, 30.0, 20.0), true);
    assert_eq!(get(&e, "x"), Some(json!(10.0)));
    assert_eq!(get(&e, "side"), Some(json!("free")));
    let e = edits(
        Part::Legend,
        Some(Handle::W),
        "right",
        rect(65.0, 0.0, 35.0, 100.0),
        false,
    );
    assert_eq!(
        (get(&e, "side"), get(&e, "size"), get(&e, "x")),
        (Some(json!("right")), Some(json!(35.0)), None)
    );
    let e = edits(
        Part::Beside,
        Some(Handle::E),
        "",
        rect(2.0, 10.0, 20.0, 60.0),
        false,
    );
    assert_eq!(get(&e, "beside"), Some(json!(22.0)));
}

/// A legend's zone on a visual that draws no legend is said to have no effect, beside what had no room.
#[test]
fn a_zone_without_a_legend_is_said() {
    use crate::i18n::Lang;
    use bicraft_render::zones::{NO_LEGEND, Zones};
    let of = |lost: Vec<&'static str>| {
        let z = Zones {
            lost,
            ..Zones::default()
        };
        crate::zones_ui::lost_text(&z, Lang::En).unwrap_or_default()
    };
    assert_eq!(of(vec![]), "");
    let one = of(vec![NO_LEGEND]);
    assert!(
        one.contains("no legend is drawn") && !one.contains("Not enough room"),
        "{one}"
    );
    let two = of(vec!["title", NO_LEGEND]);
    assert!(
        two.contains("no legend is drawn") && two.contains("the title"),
        "{two}"
    );
}

fn session() -> Session {
    session_of(
        "bicraftMarimekko",
        json!([{"role": "category", "field": "T[City]"}, {"role": "series", "field": "T[Kind]"},
            {"role": "value", "field": "T[Total]"}]),
        json!([]),
    )
}

/// A ring with its names in its legend.
fn ring() -> Session {
    session_of(
        "bicraftRing",
        json!([{"role": "category", "field": "T[City]"}, {"role": "value", "field": "T[Total]"}]),
        json!([{"object": "labels", "property": "place", "value": "legend"}]),
    )
}

fn session_of(kind: &str, fields: Value, objects: Value) -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "T", "m": "#table(type table [City = text, Kind = text, N = number], {{\"Lyon\", \"A\", 5}, {\"Lyon\", \"B\", 3}, {\"Lille\", \"A\", 4}, {\"Lille\", \"B\", 6}})"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "Total", "expression": "SUM(T[N])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": kind, "x": 100, "y": 100, "width": 700, "height": 420, "fields": fields}),
        )
        .unwrap();
    if objects.as_array().is_some_and(|l| !l.is_empty()) {
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": v["visual"], "objects": objects}),
        )
        .unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn open() -> Harness<'static, App> {
    open_with(session)
}

fn open_with(session: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1500.0, 900.0));
    steps(&mut h, 12);
    let page = h.state().page_names()[0].0.clone();
    let name = visual(&h)["name"].as_str().unwrap().to_string();
    h.state_mut().cmd.visual = Some(VisualSel { page, visual: name });
    steps(&mut h, 3);
    toggle(h.state_mut());
    steps(&mut h, 3);
    assert!(on(h.state()), "{}", h.state().status);
    h
}

fn visual(h: &Harness<'_, App>) -> Value {
    h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0].clone()
}

fn set(h: &Harness<'_, App>, section: &str) -> Value {
    visual(h)["identity"][section].clone()
}

/// The middle of the zone called `name` on screen.
fn zone(h: &Harness<'_, App>, name: &str) -> Rect {
    h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with(name)))
        .map(|n| n.rect())
        .next()
        .unwrap_or_else(|| panic!("no zone `{name}`"))
}

fn pointer(h: &mut Harness<'_, App>, at: Pos2, down: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: Modifiers::NONE,
    });
    steps(h, 2);
}

#[test]
fn a_legend_is_moved_by_the_mouse_and_sized_from_the_keyboard() {
    let mut h = open();
    let r = zone(&h, "Legend zone:");
    let from = r.center();
    h.hover_at(from);
    steps(&mut h, 2);
    pointer(&mut h, from, true);
    // (up: the base theme puts a legend at the bottom)
    let to = from - vec2(0.0, 150.0);
    h.hover_at(from - vec2(0.0, 60.0));
    steps(&mut h, 2);
    h.hover_at(to);
    steps(&mut h, 2);
    // the pane has the numbers before the report does
    let pending = &h.state().panes.format.pending;
    assert_eq!(pending.get("idLegendZone.side"), Some(&json!("free")));
    assert!(set(&h, "legendZone").is_null());
    pointer(&mut h, to, false);
    steps(&mut h, 8);
    let z = set(&h, "legendZone");
    assert_eq!(z["side"], "free", "{z}");
    assert!(z["y"].as_f64().unwrap() < 75.0, "{z}");
    let formats = |h: &Harness<'_, App>| h.state().sent.iter().filter(|c| c.id == "visual.format").count();
    assert_eq!(formats(&h), 1, "one gesture, one command");
    // the keyboard: larger by a percent, then back to its own place
    let node = h
        .query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Legend zone:")))
        .next()
        .unwrap();
    node.focus();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::ArrowDown);
    steps(&mut h, 8);
    let larger = set(&h, "legendZone");
    let high = |z: &Value| z["height"].as_f64().unwrap();
    assert!(high(&larger) > high(&z), "{z} then {larger}");
    assert_eq!(formats(&h), 2);
    h.key_press(Key::Delete);
    steps(&mut h, 8);
    assert!(set(&h, "legendZone").is_null(), "{}", set(&h, "legendZone"));
    // one step back each
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 8);
    assert_eq!(set(&h, "legendZone"), larger);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 8);
    assert_eq!(set(&h, "legendZone"), z);
}

/// A ring's legend and the ring itself have their zones on the page, and no axis has one; the ring is moved
/// by the arrows.
#[test]
fn a_ring_is_laid_out_by_hand() {
    let mut h = open_with(ring);
    let (legend, chart) = (zone(&h, "Legend zone:"), zone(&h, "Chart zone:"));
    assert!(
        legend.width() > 20.0 && chart.width() > 100.0,
        "{legend:?} {chart:?}"
    );
    let axes = h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Axes zone:")));
    assert_eq!(axes.count(), 0);
    let node = h
        .query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Chart zone:")))
        .next()
        .unwrap();
    node.focus();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::ArrowUp);
    steps(&mut h, 8);
    let z = set(&h, "chartZone");
    assert!(z["height"].as_f64().is_some_and(|n| n < 100.0), "{z}");
    assert!(zone(&h, "Chart zone:").height() < chart.height());
}

/// A gesture left by Escape changes nothing, and Escape again ends the mode; so does a visual that is not
/// ours, which says why.
#[test]
fn escape_leaves_the_gesture_then_the_mode() {
    let mut h = open();
    let from = zone(&h, "Chart zone:").center();
    h.hover_at(from);
    steps(&mut h, 2);
    pointer(&mut h, from, true);
    h.hover_at(from + vec2(30.0, -40.0));
    steps(&mut h, 2);
    assert!(h.state().panes.format.pending.contains_key("idChartZone.x"));
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(on(h.state()), "Escape drops the gesture first");
    pointer(&mut h, from + vec2(30.0, -40.0), false);
    steps(&mut h, 4);
    assert!(h.state().panes.format.pending.is_empty());
    assert!(set(&h, "chartZone").is_null());
    assert!(on(h.state()));
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(!on(h.state()));
}

/// One chart zone needs two charts: with one visual selected the button is greyed and says so.
#[test]
fn one_visual_has_nothing_to_line_up_with() {
    let mut h = open();
    let state = |h: &Harness<'_, App>| crate::ribbon::state(h.state(), "zones.align");
    assert!(state(&h).unwrap_err().contains("two visuals"));
    h.state_mut().cmd.more = vec!["another".into()];
    assert_eq!(state(&h), Ok(()));
}

/// `BICRAFT_FRAME_SHOTS=DIR` writes the mode over the visual, beside the Format pane.
#[test]
fn the_mode_beside_the_pane() {
    let Ok(dir) = bicraft_env::var("BICRAFT_FRAME_SHOTS") else {
        return;
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut o = crate::offscreen::Offscreen::new(egui::vec2(1500.0, 950.0), 2.0).unwrap();
    for _ in 0..60 {
        o.frame(&mut app);
    }
    let page = app.page_names()[0].0.clone();
    let name = app.loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    let sel = VisualSel {
        page,
        visual: name.as_str().unwrap().into(),
    };
    app.cmd.visual = Some(sel.clone());
    toggle(&mut app);
    write(
        &mut app,
        Part::Legend,
        &edits(Part::Legend, None, "top", rect(68.0, 12.0, 28.0, 40.0), false),
    );
    app.panes.format.tab = crate::format_pane::Tab::Format;
    app.panes.format.open.insert("pack:idLegendZone".into());
    let mut out = o.frame(&mut app);
    for _ in 0..60 {
        out = o.frame(&mut app);
    }
    let img = o.draw(&out).unwrap();
    let [w, high] = img.resolution();
    let rgba: Vec<u8> = img.pixels().iter().flat_map(egui::Color32::to_array).collect();
    let size = tiny_skia::IntSize::from_wh(w as u32, high as u32).unwrap();
    let png = tiny_skia::Pixmap::from_vec(rgba, size)
        .unwrap()
        .encode_png()
        .unwrap();
    std::fs::write(Path::new(&dir).join("zones-mode.png"), png).unwrap();
}

/// A report whose Marimekko is of an earlier version, without the direction it is given.
fn earlier() -> Session {
    let mut s = session();
    for f in &mut s.report.as_mut().unwrap().resources {
        if f.path.ends_with(".pbiviz.json") {
            let mut v: Value = serde_json::from_slice(&f.bytes).unwrap();
            v["visual"]["version"] = json!("2.0.0.0");
            v["capabilities"]["objects"]["style"]["properties"]
                .as_object_mut()
                .unwrap()
                .shift_remove("direction");
            f.bytes = serde_json::to_vec(&v).unwrap();
        }
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = s.snapshot()["report"]["pages"][0]["visuals"][0]["name"].clone();
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": v, "objects": [{"object": "style", "property": "direction", "value": "rtl"}]}),
    )
    .unwrap();
    s
}

/// The Format pane says which setting an earlier version of the visual does not have, and its button brings the
/// report's visuals to this one, after which it says nothing (G1219).
#[test]
fn the_pane_says_a_setting_without_effect_and_mends_it() {
    let mut h = open_with(earlier);
    h.state_mut().panes.format.tab = crate::format_pane::Tab::Format;
    steps(&mut h, 4);
    let says = |h: &Harness<'_, App>| {
        h.query_all_by(|n| {
            n.value()
                .or(n.label())
                .is_some_and(|l| l.contains("Without effect") && l.contains("2.0.0.0"))
        })
        .count()
    };
    assert_eq!(says(&h), 1, "{}", visual(&h)["earlier_version"]);
    h.get_by_label("Update BIcraft's visuals").click();
    steps(&mut h, 10);
    assert!(visual(&h)["earlier_version"].is_null(), "{}", h.state().status);
    assert_eq!(says(&h), 0);
}

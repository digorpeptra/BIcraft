//! Moves made while a visual's page is drawn (G246, egui_kittest over an engine session): the page
//! image is held on an older position, as while a slow page renders, and every move (thumb, track,
//! wheel, keys) still counts from the position the app holds, in both directions and for every
//! kind of visual that scrolls; the thumb is drawn under the pointer at once; the image that
//! stands in is the one last shown.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

/// The visuals of the page: (name, type, fields, the bar runs sideways).
fn visuals() -> Vec<(&'static str, &'static str, Value, bool)> {
    let f = |pairs: &[(&str, &str)]| {
        Value::Array(
            pairs
                .iter()
                .map(|(role, field)| json!({"role": role, "field": field}))
                .collect(),
        )
    };
    let (cat, y) = (("Category", "Sales[Region]"), ("Y", "Sum(Sales[Amount])"));
    let amount = ("Values", "Sum(Sales[Amount])");
    vec![
        (
            "table",
            "tableEx",
            f(&[("Values", "Sales[Region]"), amount]),
            false,
        ),
        (
            "grid",
            "pivotTable",
            f(&[("Rows", "Sales[Region]"), amount]),
            false,
        ),
        (
            "wide",
            "pivotTable",
            f(&[("Rows", "Sales[Product]"), ("Columns", "Sales[Region]"), amount]),
            true,
        ),
        (
            "cards",
            "multiRowCard",
            f(&[("Values", "Sales[Region]"), amount]),
            false,
        ),
        ("list", "listSlicer", f(&[("Values", "Sales[Region]")]), false),
        ("cols", "clusteredColumnChart", f(&[cat, y]), true),
        ("bars", "clusteredBarChart", f(&[cat, y]), false),
        (
            "combo",
            "lineClusteredColumnComboChart",
            f(&[cat, y, ("Y2", "CountNonNull(Sales[Product])")]),
            true,
        ),
        ("line", "lineChart", f(&[cat, y]), true),
        (
            "steps",
            "waterfallChart",
            f(&[cat, ("Breakdown", "Sales[Product]"), y]),
            true,
        ),
        (
            "panels",
            "clusteredColumnChart",
            f(&[("Category", "Sales[Product]"), y]),
            false,
        ),
    ]
}

/// Sales(Region, Product, Amount): 200 regions G000 … G199 of two products each; on the page
/// [`visuals`], 300 × 230 px each, whose items do not fit.
fn session() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..200)
        .flat_map(|r| ["A", "B"].map(|p| format!("{{\"G{r:03}\", \"{p}\", {}}}", r % 11 + 1)))
        .collect();
    let m = format!(
        "let Source = #table(type table [Region = text, Product = text, Amount = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (k, (name, ty, fields, _)) in visuals().into_iter().enumerate() {
        let (x, y) = (10 + 315 * (k % 4), 10 + 235 * (k / 4));
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 300, "height": 230,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap().to_string();
        let v = s.report.as_mut().unwrap().pages[0]
            .visuals
            .iter_mut()
            .find(|v| v.name == made)
            .unwrap();
        v.name = name.into();
    }
    run(
        &mut s,
        "visual.small_multiples",
        json!({"page": page, "visual": "panels", "field": "Sales[Region]", "rows": 1, "columns": 2}),
    );
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    settle(&mut h);
    assert!(h.state().shown.is_some(), "the page was never drawn");
    h
}

fn settle(h: &mut Harness<'_, App>) {
    steps(h, 3);
    for _ in 0..60 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    h.step();
}

/// Holds the page image on screen (a slow render), or lets pages be drawn again.
fn hold(h: &mut Harness<'_, App>, on: bool) {
    h.state_mut().pages.as_mut().unwrap().held = on;
}

/// The `scroll_view` region of `name` along `across` on the image shown, and its strip.
fn view(h: &Harness<'_, App>, name: &str, across: bool) -> (Value, Rect) {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        panic!("no page shown");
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
        .unwrap_or_else(|| panic!("{name} has no scroll bar (phone: {})", h.state().mobile.on))
}

fn num(m: &Value, k: &str) -> f32 {
    m[k].as_f64().unwrap_or(0.0) as f32
}

/// The position the app holds for the bar of region `m`.
fn held(h: &Harness<'_, App>, m: &Value) -> usize {
    h.state()
        .scroll
        .get(m["key"].as_str().unwrap_or(""))
        .copied()
        .unwrap_or(0)
}

/// The screen point of report point `p`.
fn screen(h: &Harness<'_, App>, p: Pos2) -> Pos2 {
    let pl = h.state().placed.unwrap();
    pl.rect.min + p.to_vec2() * pl.zoom
}

fn press(h: &mut Harness<'_, App>, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
}

/// `v` along the bar.
fn along(across: bool, v: f32) -> Vec2 {
    if across { vec2(v, 0.0) } else { vec2(0.0, v) }
}

/// Where the page's texture is painted a second time over the page: the thumb drawn at the
/// position held is the last of them.
fn thumb_painted(h: &Harness<'_, App>) -> Option<Rect> {
    let page = h.state().placed.unwrap().rect;
    let texture = h.state().texture.as_ref().map(|(_, t)| t.id());
    let textured = |c: &&egui::epaint::ClippedShape| {
        c.shape.texture_id() == texture.unwrap_or_default()
            && matches!(c.shape, egui::Shape::Mesh(_))
            && c.shape.visual_bounding_rect().area() < page.area() / 4.0
    };
    h.output()
        .shapes
        .iter()
        .rfind(textured)
        .map(|c| c.shape.visual_bounding_rect())
}

/// Drags the thumb of `name` in six moves over a page that stays as it is, then turns the wheel
/// and pages by keys: each counts from the one before.
fn moves_add_up(h: &mut Harness<'_, App>, name: &str, across: bool) {
    let (m, bar) = view(h, name, across);
    let zoom = h.state().placed.unwrap().zoom;
    let (count, shown, per) = (
        num(&m, "count") as usize,
        num(&m, "shown") as usize,
        num(&m, "per") as usize,
    );
    assert!(count > shown + 10 * per, "{name}: {m}");
    hold(h, true);

    // the thumb: half of its free track, in six moves
    let free = (num(&m, "track_len") - num(&m, "thumb_len")) * zoom;
    let from = screen(
        h,
        if across {
            pos2(
                bar.min.x + num(&m, "thumb_at") + num(&m, "thumb_len") / 2.0,
                bar.center().y,
            )
        } else {
            pos2(
                bar.center().x,
                bar.min.y + num(&m, "thumb_at") + num(&m, "thumb_len") / 2.0,
            )
        },
    );
    h.hover_at(from);
    h.step();
    press(h, from, true);
    h.step();
    let mut last = 0;
    for k in 1..=6 {
        let to = from + along(across, free / 2.0 * k as f32 / 6.0);
        h.event(Event::PointerMoved(to));
        h.step();
        let now = held(h, &m);
        // egui takes the press for a click until the pointer has gone 6 px
        if k == 1 && free / 12.0 <= 6.0 {
            continue;
        }
        assert!(now > last, "{name}: move {k} was lost, still at {now}");
        last = now;
        // the thumb is under the pointer already
        let thumb = thumb_painted(h).unwrap_or_else(|| panic!("{name}: no thumb drawn"));
        let off = if across {
            thumb.center().x - to.x
        } else {
            thumb.center().y - to.y
        };
        let step = free * per as f32 / (count - shown) as f32;
        assert!(
            off.abs() <= step + 1.0,
            "{name}: the thumb is {off} px off the pointer"
        );
    }
    press(h, from + along(across, free / 2.0), false);
    h.step();
    let half = (count - shown) / 2;
    assert!(
        last.abs_diff(half) <= per + 1,
        "{name}: at {last} after half of the track, {half} expected"
    );
    assert_eq!(
        view(h, name, across).0["first"],
        m["first"],
        "{name}: the image was drawn again"
    );

    // a turn of the wheel of five steps up, spread over frames
    let area = bar.min
        + vec2(
            num(&m, "area_x") + num(&m, "area_w") / 3.0,
            num(&m, "area_y") + num(&m, "area_h") / 2.0,
        );
    let over = screen(h, area);
    h.hover_at(over);
    h.step();
    let turn = 5.0 * num(&m, "step") * zoom;
    h.event(Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: if across { vec2(turn, 0.0) } else { vec2(0.0, turn) },
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    steps(h, 12);
    let now = held(h, &m);
    assert!(
        (4 * per..=5 * per).contains(&(last - now.min(last))),
        "{name}: from {last} to {now} by a turn of 5 steps of {per}"
    );
    last = now;

    // Page Up twice in one frame, then once more
    let id = h
        .query_all_by_role(egui::accesskit::Role::ScrollBar)
        .find(|n| n.rect().center().distance(screen(h, bar.center())) < 2.0)
        .unwrap_or_else(|| panic!("{name}: no scroll bar in the tree"));
    id.focus();
    steps(h, 2);
    h.key_press(Key::PageUp);
    h.key_press(Key::PageUp);
    h.step();
    h.key_press(Key::PageUp);
    h.step();
    let page = (shown / per).max(1) * per;
    assert_eq!(
        held(h, &m),
        last.saturating_sub(3 * page),
        "{name}: three pages up from {last}"
    );

    // drawn again: the image is where the app is
    last = held(h, &m);
    hold(h, false);
    settle(h);
    assert_eq!(view(h, name, across).0["first"], last, "{name}");
}

#[test]
fn every_move_counts_while_the_page_is_drawn() {
    let mut h = app();
    for (name, _, _, across) in visuals() {
        moves_add_up(&mut h, name, across);
    }
}

#[test]
fn focus_mode_reading_view_and_the_phone_keep_every_move() {
    let mut h = app();
    let page = h.state().page_names()[0].0.clone();
    let focus = |h: &mut Harness<'_, App>, visual: Value| {
        h.state_mut()
            .interact(json!({"action": "focus", "page": page, "visual": visual}));
        settle(h);
        h.state_mut().scroll.clear();
        settle(h);
    };
    focus(&mut h, json!("table"));
    assert!(crate::focus::current(h.state()).is_some());
    moves_add_up(&mut h, "table", false);
    focus(&mut h, Value::Null);
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Viewer);
    settle(&mut h);
    moves_add_up(&mut h, "bars", false);
    crate::reading::set(h.state_mut(), crate::reading::Chrome::Full);
    h.state_mut().scroll.clear();
    settle(&mut h);
    // the phone canvas, the table placed on it
    h.state_mut().run(
        crate::actions::Call {
            id: "visual.mobile",
            params: json!({"page": page, "visual": "table", "x": 0, "y": 0, "width": 324, "height": 200}),
        },
        crate::app::Then::Nothing,
    );
    settle(&mut h);
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    h.state_mut().mobile.on = true;
    settle(&mut h);
    assert!(crate::mobile::drawn(h.state()));
    moves_add_up(&mut h, "table", false);
}

/// Back at the first rows, whose page is still kept, a turn of the wheel counts from there and the
/// image that stands in is the one last shown, not the one last drawn.
#[test]
fn the_wheel_after_going_back_starts_from_there() {
    let mut h = app();
    let (m, bar) = view(&h, "table", false);
    h.state_mut().scroll.insert("table".into(), 100);
    settle(&mut h);
    assert_eq!(view(&h, "table", false).0["first"], 100);
    h.state_mut().scroll.insert("table".into(), 0);
    settle(&mut h);
    assert_eq!(view(&h, "table", false).0["first"], 0);
    hold(&mut h, true);
    let over = screen(
        &h,
        bar.min + vec2(num(&m, "area_x") + 40.0, num(&m, "area_h") / 2.0),
    );
    h.hover_at(over);
    h.step();
    let zoom = h.state().placed.unwrap().zoom;
    h.event(Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -5.0 * num(&m, "step") * zoom),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    for _ in 0..12 {
        h.step();
        assert_eq!(view(&h, "table", false).0["first"], 0, "another page stands in");
    }
    assert!((4..=5).contains(&held(&h, &m)), "at {}", held(&h, &m));
}

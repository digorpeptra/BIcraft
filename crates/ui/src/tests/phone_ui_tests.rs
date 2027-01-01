//! The window as narrow as a phone (`crate::phone`): no two controls of a bar cross, whatever the
//! language, and what has no room is in the menu; a page opens on its phone layout, or fitted to the
//! width; two fingers, a drag, two taps and a swipe do what they say; the panes and a slicer's values are
//! sheets a thumb can use.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, TouchPhase, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps, wait};
use super::bookmarks_ui_tests::{active_page, slicer_and_card, slicer_item};
use super::reading_ui_tests::reading_session;
use crate::App;
use crate::phone::THUMB;
use crate::reading::Chrome;
use crate::shell::Caps;
use crate::source::{Running, Update};

/// Upright phones, narrowest first.
const WIDTHS: [f32; 3] = [360.0, 390.0, 430.0];

/// The first page with a phone layout: its slicer over its card.
fn with_layout() -> Session {
    let mut s = reading_session();
    let page = &s.report.as_ref().unwrap().pages[0];
    let of = |ty: &str| {
        let mut all = page.visuals.iter();
        let found = all.find(|v| v.visual_type.as_deref() == Some(ty));
        found.unwrap().name.clone()
    };
    let (page, slicer, card) = (page.name.clone(), of("slicer"), of("card"));
    for (visual, y, high) in [(slicer, 0, 90), (card, 200, 180)] {
        let at = json!({"page": page, "visual": visual, "x": 0, "y": y, "width": 324, "height": high});
        s.execute("visual.mobile", &at).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The window drawn sixty times a second, as fingers need it, without the margin of a test's own.
pub(super) fn quick(app: App, size: (f32, f32)) -> Harness<'static, App> {
    let h = Harness::builder()
        .with_size(vec2(size.0, size.1))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut App| {
                let whole = ui.ctx().content_rect();
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(whole));
                ui.set_clip_rect(whole);
                app.logic(ui.ctx());
                app.ui(&mut ui);
            },
            app,
        );
    h.ctx.set_os(egui::os::OperatingSystem::Windows);
    h
}

/// The window of a server's caller with `access`, on the session of `make`, whose name is long.
pub(super) fn on_server(
    lang: &str,
    access: &'static str,
    size: (f32, f32),
    make: impl Fn() -> Session + 'static,
) -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::DESKTOP, make);
    let start = std::mem::replace(&mut shell.start_source, Box::new(|_, _| Running::Failed));
    shell.start_source = Box::new(move |o, link| {
        link.send(Update::Connected {
            access: access.into(),
        });
        start(o, link)
    });
    shell.touch = access == "reader";
    shell.sign_out = Some(Box::new(|_| {}));
    shell.download = Some(Box::new(|_| {}));
    let mut app = App::new(lang, shell).with_sync_render();
    // (what is in a pane scrolls under the bars)
    let panes = &mut app.prefs.panes;
    (panes.data, panes.build, panes.filters) = (false, false, false);
    app.open_path(Path::new("Analyse des ventes au détail par magasin.pbip"));
    let mut h = quick(app, size);
    wait(&mut h, "the page drawn", |h| {
        h.state().shown.is_some() && h.state().placed.is_some()
    });
    // what a server adds to the snapshot of its session
    let snap = &mut h.state_mut().loaded.as_mut().unwrap().snap;
    let snap = std::sync::Arc::make_mut(snap);
    snap["source"]["download"] = json!({"path": "ventes.pbip", "unsaved": false});
    snap["source"]["format"] = json!("pbip");
    snap["source"]["path"] = json!("Analyse des ventes au détail par magasin.pbip");
    snap["view"]["kept"] = json!({"changed": true, "restored": true});
    steps(&mut h, 4);
    h
}

pub(super) fn reader(size: (f32, f32), make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    on_server("en-US", "reader", size, make)
}

/// [`reader`] on the page as on a computer.
fn on_computers_page(size: (f32, f32), make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut h = reader(size, make);
    h.state_mut().phone.computer = true;
    steps(&mut h, 4);
    h
}

/// The languages whose letters are in the fonts of the window.
fn languages() -> impl Iterator<Item = crate::i18n::Lang> {
    crate::i18n::Lang::all().into_iter().filter(|l| !l.needs_face())
}

/// What is drawn and read in `area`: the controls, and the words that are none.
pub(super) fn drawn(h: &Harness<'_, App>, area: Rect) -> Vec<(Role, String, Rect)> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            let role = a.role();
            let control = matches!(
                role,
                Role::Button
                    | Role::Tab
                    | Role::CheckBox
                    | Role::RadioButton
                    | Role::Slider
                    | Role::TextInput
                    | Role::ComboBox
            );
            let words = a.label().or_else(|| a.value()).unwrap_or_default();
            if !control && (role != Role::Label || words.trim().is_empty()) {
                return None;
            }
            let r = n.rect();
            (area.contains(r.center()) && r.is_positive()).then_some((role, words, r))
        })
        .collect()
}

pub(super) fn none_cross(what: &str, all: &[(Role, String, Rect)], within: Rect) {
    for (i, a) in all.iter().enumerate() {
        assert!(
            within.expand(0.5).contains_rect(a.2),
            "{what}: `{}` is cut: {:?} of {within:?}",
            a.1,
            a.2
        );
        for b in all.iter().skip(i + 1) {
            assert!(
                !a.2.shrink(0.5).intersects(b.2.shrink(0.5)),
                "{what}: `{}` {:?} is drawn on `{}` {:?}",
                a.1,
                a.2,
                b.1,
                b.2
            );
        }
    }
}

pub(super) fn thumbs(what: &str, all: &[(Role, String, Rect)]) {
    for (role, name, r) in all {
        assert!(
            *role == Role::Label || (r.width() >= THUMB - 0.5 && r.height() >= THUMB - 0.5),
            "{what}: `{name}` is {} x {}",
            r.width(),
            r.height()
        );
    }
}

/// The bands of the window above and under its middle.
fn bands(size: Vec2, top: f32, foot: f32) -> [Rect; 2] {
    [
        Rect::from_min_size(Pos2::ZERO, vec2(size.x, top)),
        Rect::from_min_max(pos2(0.0, size.y - foot), size.to_pos2()),
    ]
}

#[test]
fn no_control_of_a_readers_bars_crosses_another_and_a_thumb_reaches_each() {
    for lang in languages() {
        for w in WIDTHS {
            let size = vec2(w, 780.0);
            let mut h = on_server(lang.tag(), "reader", (size.x, size.y), reading_session);
            h.state_mut().status = "A message longer than what the line at the foot has room for".into();
            steps(&mut h, 2);
            // (the line under the tabs is there for the message alone)
            assert!(h.query_by_label_contains("A message longer").is_some());
            for band in bands(size, crate::phone::BAR_H, crate::phone::BAR_H + 24.0) {
                let what = format!("{} {w}", lang.tag());
                let all = drawn(&h, band);
                assert!(all.len() >= 2, "{what}: {all:?}");
                none_cross(&what, &all, Rect::from_min_size(Pos2::ZERO, size));
                thumbs(&what, &all);
            }
        }
    }
}

#[test]
fn no_control_of_the_editors_title_and_status_bars_crosses_another() {
    for lang in languages() {
        for w in WIDTHS {
            let size = vec2(w, 780.0);
            let mut h = on_server(lang.tag(), "owner", (size.x, size.y), reading_session);
            assert_eq!(h.state().chrome, Chrome::Full);
            h.state_mut().status = "A message longer than what the status bar has room for".into();
            steps(&mut h, 2);
            for band in bands(size, crate::app::TITLE_H, crate::app::STATUS_H) {
                let what = format!("{} {w}", lang.tag());
                let all = drawn(&h, band);
                assert!(all.len() > 2, "{what}: {all:?}");
                none_cross(&what, &all, Rect::from_min_size(Pos2::ZERO, size));
            }
        }
    }
}

#[test]
fn what_a_narrow_bar_has_no_room_for_is_in_its_menu() {
    for access in ["reader", "owner"] {
        let mut h = on_server("en-US", access, (360.0, 780.0), reading_session);
        for label in ["Download", "Sign out"] {
            assert!(h.query_by_label(label).is_none(), "{access}: `{label}` in a bar");
        }
        h.get_by_label("More").click();
        steps(&mut h, 4);
        // (a reader's Download is under Share at the foot)
        let file = access == "owner";
        assert_eq!(h.query_by_label("Download").is_some(), file, "{access}");
        for label in ["Sign out", access, "Dark"] {
            h.get_by_label(label);
        }
        let size = vec2(360.0, 780.0);
        let menu = drawn(&h, Rect::from_min_max(pos2(0.0, 50.0), size.to_pos2()));
        let menu: Vec<_> = menu.into_iter().filter(|(_, n, _)| n != "Page 1 of 2").collect();
        assert!(menu.iter().any(|(_, n, _)| n == "Sign out"));
        let own = |name: &str| ["Download", "Sign out", "Dark", "Report only"].contains(&name);
        thumbs(
            access,
            &menu.into_iter().filter(|(_, n, _)| own(n)).collect::<Vec<_>>(),
        );
    }
    // a reader's own tools
    let mut h = reader((390.0, 780.0), reading_session);
    h.get_by_label("More").click();
    steps(&mut h, 4);
    for label in ["View as", "Reset view", "Report only"] {
        h.get_by_label(label);
    }
    h.get_by_label("More").click();
    steps(&mut h, 4);
    h.get_by_label("Share").click();
    steps(&mut h, 40);
    for label in ["Export to PDF", "Print", "Download"] {
        h.get_by_label(label);
    }
    // a server gives the whole report at once: the File view, where pages are picked, has no room
    h.state_mut().shell.view_exports = true;
    h.get_by_label("Export to PDF").click();
    steps(&mut h, 4);
    assert!(h.state().backstage.is_none() && h.query_by_label("Export to PDF").is_none());
    assert!(h.state().cmd.frame_export, "the page's server was asked nothing");
}

#[test]
fn a_phone_layout_opens_by_itself_until_the_reader_wants_the_computers_page() {
    let mut h = reader((390.0, 780.0), with_layout);
    assert!(crate::mobile::drawn(h.state()));
    let wide = h.state().placed.unwrap().rect.width();
    assert!((wide - 390.0).abs() < 1.0, "it fills the width: {wide}");
    h.get_by_label("Mobile layout").click();
    steps(&mut h, 4);
    assert!(!crate::mobile::drawn(h.state()));
    let page = h.state().placed.unwrap().rect;
    assert!(
        (page.width() - 390.0).abs() < 1.0,
        "fitted to the width: {page:?}"
    );
    // the phone on its side has room for the page itself
    let h = reader((844.0, 390.0), with_layout);
    assert!(!crate::mobile::drawn(h.state()));
}

// ----- fingers -----

fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(id),
        phase,
        pos,
        force: None,
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// One finger from `from` by `by`, as a browser sends it.
pub(super) fn finger(h: &mut Harness<'_, App>, from: Pos2, by: Vec2) {
    h.event(touch(1, TouchPhase::Start, from));
    h.event(Event::PointerMoved(from));
    h.event(button(from, true));
    h.step();
    if by != Vec2::ZERO {
        for k in [0.3, 0.6, 1.0] {
            h.event(touch(1, TouchPhase::Move, from + by * k));
            h.event(Event::PointerMoved(from + by * k));
            h.step();
        }
    }
    h.event(touch(1, TouchPhase::End, from + by));
    h.event(button(from + by, false));
    h.event(Event::PointerGone);
    steps(h, 3);
}

/// One finger at `at`, still down: it comes when `first`, goes when `last`.
pub(super) fn quick_finger(h: &mut Harness<'_, App>, at: Pos2, first: bool, last: bool) {
    let phase = if first {
        TouchPhase::Start
    } else {
        TouchPhase::Move
    };
    h.event(touch(1, phase, at));
    h.event(Event::PointerMoved(at));
    if first {
        h.event(button(at, true));
    }
    h.step();
    h.step();
    if last {
        h.event(touch(1, TouchPhase::End, at));
        h.event(button(at, false));
        h.event(Event::PointerGone);
        steps(h, 3);
    }
}

/// Two fingers around `at`, brought `times` farther from each other.
fn pinch(h: &mut Harness<'_, App>, at: Pos2, times: f32) {
    let apart = vec2(40.0, 0.0);
    h.event(touch(1, TouchPhase::Start, at - apart));
    h.event(Event::PointerMoved(at - apart));
    h.event(button(at - apart, true));
    h.step();
    h.event(touch(2, TouchPhase::Start, at + apart));
    h.step();
    for k in 1..=5 {
        let d = apart * (1.0 + (times - 1.0) * k as f32 / 5.0);
        h.event(touch(1, TouchPhase::Move, at - d));
        h.event(touch(2, TouchPhase::Move, at + d));
        h.event(Event::PointerMoved(at - d));
        h.step();
    }
    let d = apart * times;
    h.event(touch(2, TouchPhase::End, at + d));
    h.event(touch(1, TouchPhase::End, at - d));
    h.event(button(at - d, false));
    h.event(Event::PointerGone);
    steps(h, 3);
}

/// The place of the page (its own pixels) under a point of the screen.
fn under(h: &Harness<'_, App>, p: Pos2) -> Vec2 {
    let placed = h.state().placed.unwrap();
    (p - placed.rect.min) / placed.zoom
}

#[test]
fn two_fingers_bring_the_page_nearer_where_they_are_and_one_moves_it() {
    // (on its side too, where the page is drawn as ever until then)
    for size in [(390.0, 780.0), (844.0, 390.0)] {
        let mut h = on_computers_page(size, reading_session);
        let fitted = h.state().placed.unwrap();
        let at = fitted.rect.center() + vec2(40.0, 20.0);
        let before = under(&h, at);
        pinch(&mut h, at, 3.0);
        let near = h.state().placed.unwrap();
        assert!(
            near.zoom > fitted.zoom * 2.0,
            "{} then {}",
            fitted.zoom,
            near.zoom
        );
        // (a side that is whole in sight is centred)
        let off = (under(&h, at) - before) * near.zoom;
        let whole = near.rect.height() <= size.1 - crate::phone::BAR_H;
        assert!(
            off.x.abs() < 6.0 && (whole || off.y.abs() < 6.0),
            "it went away by {off:?}"
        );
        let page = active_page(&h);
        finger(&mut h, at, vec2(-90.0, 0.0));
        let moved = h.state().placed.unwrap().rect.min - near.rect.min;
        assert!((moved.x + 90.0).abs() < 3.0, "it follows the finger: {moved:?}");
        assert_eq!(
            active_page(&h),
            page,
            "a page brought nearer is moved, not turned"
        );
        // back together: as it opened
        pinch(&mut h, at, 0.1);
        let back = h.state().placed.unwrap();
        assert!((back.zoom - fitted.zoom).abs() < 1e-3 && back.rect.min.distance(fitted.rect.min) < 1.0);
    }
}

#[test]
fn two_taps_bring_the_page_near_and_fit_width_takes_it_back() {
    let mut h = on_computers_page((390.0, 780.0), reading_session);
    let fitted = h.state().placed.unwrap();
    // beside the visuals
    let at = fitted.rect.right_bottom() - vec2(20.0, 20.0);
    finger(&mut h, at, Vec2::ZERO);
    assert!(
        (h.state().placed.unwrap().zoom - fitted.zoom).abs() < 1e-3,
        "one tap"
    );
    finger(&mut h, at, Vec2::ZERO);
    assert!(h.state().placed.unwrap().zoom > fitted.zoom * 2.0);
    h.get_by_label("Fit width").click();
    steps(&mut h, 3);
    assert!((h.state().placed.unwrap().zoom - fitted.zoom).abs() < 1e-3);
}

#[test]
fn a_swipe_turns_the_page_and_a_drag_down_scrolls_a_long_one() {
    let mut h = on_computers_page((390.0, 780.0), reading_session);
    let first = active_page(&h);
    let at = h.state().placed.unwrap().rect.center();
    finger(&mut h, at, vec2(-120.0, 10.0));
    wait(&mut h, "the next page", |h| active_page(h) != first);
    let at = h.state().placed.unwrap().rect.center();
    finger(&mut h, at, vec2(120.0, 10.0));
    wait(&mut h, "the page before", |h| active_page(h) == first);
    // a phone layout longer than the window
    let mut h = reader((390.0, 500.0), with_layout);
    let top = h.state().placed.unwrap().rect.min.y;
    finger(&mut h, pos2(200.0, 420.0), vec2(8.0, -100.0));
    let by = h.state().placed.unwrap().rect.min.y - top;
    assert!((by + 100.0).abs() < 3.0, "{by}");
}

/// A page thrown goes on after the finger, slower and slower, to its end at most; a finger that rested
/// before it left throws nothing, one that comes down stops it and does nothing else, and nothing glides
/// where the system asks for less motion.
#[test]
fn a_page_thrown_glides_on_until_it_is_stopped() {
    let open = |less: bool| {
        let mut h = reader((390.0, 500.0), with_layout);
        h.state_mut().shell.less_motion = Some(Box::new(move || less));
        steps(&mut h, 2);
        h
    };
    let top = |h: &Harness<'_, App>| h.state().placed.unwrap().rect.min.y;
    let throw = |h: &mut Harness<'_, App>, rests: bool| {
        let from = pos2(200.0, 420.0);
        quick_finger(h, from, true, false);
        for k in 1..=4 {
            h.event(touch(1, TouchPhase::Move, from - vec2(0.0, 15.0 * k as f32)));
            h.event(Event::PointerMoved(from - vec2(0.0, 15.0 * k as f32)));
            h.step();
        }
        if rests {
            steps(h, 12);
        }
        let to = from - vec2(0.0, 60.0);
        h.event(touch(1, TouchPhase::End, to));
        h.event(button(to, false));
        h.event(Event::PointerGone);
        h.step();
    };
    let mut h = open(false);
    let start = top(&h);
    throw(&mut h, false);
    let let_go = top(&h);
    let mut ways = Vec::new();
    for _ in 0..200 {
        let was = top(&h);
        h.step();
        ways.push(was - top(&h));
    }
    let glided: f32 = ways.iter().sum();
    assert!(glided > 60.0, "{glided} after {}", start - let_go);
    assert!(ways[0] > ways[10] && ways.iter().all(|w| *w >= 0.0), "{ways:?}");
    assert_eq!(ways.last(), Some(&0.0), "it never rests");
    let foot = h.state().placed.unwrap().rect.max.y;
    assert!(foot > 300.0, "past its end: {foot}");
    // stopped by a finger, which opens nothing of what is under it
    let mut h = open(false);
    throw(&mut h, false);
    steps(&mut h, 3);
    quick_finger(&mut h, pos2(200.0, 250.0), true, true);
    let at = top(&h);
    steps(&mut h, 20);
    assert_eq!(top(&h), at);
    assert!(!crate::phone_visual::shown(h.state(), &h.ctx) && h.state().popup.is_none());
    for (less, rests) in [(true, false), (false, true)] {
        let mut h = open(less);
        throw(&mut h, rests);
        let at = top(&h);
        steps(&mut h, 20);
        assert_eq!(top(&h), at, "less {less}, rested {rests}");
    }
}

/// On the page as on a computer, a finger that taps a visual finds its drill icons, each as large as a thumb,
/// in sight and clear of its other header; they do what the small ones do.
#[test]
fn the_drill_icons_of_a_visual_tapped_are_for_a_thumb() {
    use super::drill_ui_tests::drill_session;
    let mut h = on_computers_page((390.0, 780.0), drill_session);
    let page = h.state().placed.unwrap();
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
    let chart = visuals.iter().find(|v| v["drill"].is_object()).unwrap();
    let n = |k: &str| chart[k].as_f64().unwrap() as f32;
    let at = page.rect.min + vec2(n("x") + 8.0, n("y") + n("height") - 6.0) * page.zoom;
    assert!(h.query_by_label("Go to the next level").is_none());
    finger(&mut h, at, Vec2::ZERO);
    steps(&mut h, 3);
    let whole = Rect::from_min_size(Pos2::ZERO, vec2(390.0, 780.0));
    let all = drawn(&h, whole);
    let icons: Vec<_> = all
        .iter()
        .filter(|(_, l, _)| {
            [
                "Drill up",
                "Go to the next level",
                "Expand all down one level",
                "drill mode",
            ]
            .iter()
            .any(|w| l.contains(w))
        })
        .cloned()
        .collect();
    assert!(icons.len() == 4, "{all:?}");
    thumbs("the drill icons", &icons);
    assert!(icons.iter().all(|(_, _, r)| whole.contains_rect(*r)), "{icons:?}");
    let head = h
        .query_all_by_label("More options")
        .map(|n| n.rect())
        .collect::<Vec<_>>();
    assert!(
        icons
            .iter()
            .all(|(_, _, r)| !head.iter().any(|x| x.shrink(1.0).intersects(*r))),
        "{icons:?} {head:?}"
    );
    let next = icons.iter().find(|i| i.1 == "Go to the next level").unwrap();
    finger(&mut h, next.2.center(), Vec2::ZERO);
    wait(&mut h, "the next level", |h| {
        let snap = &h.state().loaded.as_ref().unwrap().snap;
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["drill"]["can_up"] == true)
    });
}

// ----- the phone on its side -----

/// Upright, and the same phone turned.
pub(super) const UPRIGHT: Vec2 = vec2(390.0, 780.0);
pub(super) const LYING: Vec2 = vec2(844.0, 390.0);

pub(super) fn turn_to(h: &mut Harness<'_, App>, to: Vec2) {
    h.set_size(to);
    steps(h, 4);
}

#[test]
fn a_phone_on_its_side_has_one_line_and_the_page_the_rest() {
    for lang in languages() {
        let mut h = on_server(lang.tag(), "reader", (LYING.x, LYING.y), reading_session);
        h.state_mut().status =
            "A message longer than what the line has room for, and then some more words".into();
        steps(&mut h, 2);
        let all = drawn(
            &h,
            Rect::from_min_size(Pos2::ZERO, vec2(LYING.x, crate::phone::BAR_H)),
        );
        assert!(all.iter().any(|x| x.1 == "Detail"), "no page tab: {all:?}");
        none_cross(lang.tag(), &all, Rect::from_min_size(Pos2::ZERO, LYING));
        thumbs(lang.tag(), &all);
        let page = h.state().placed.unwrap().rect;
        assert!(page.height() > LYING.y - crate::phone::BAR_H - 1.0, "{page:?}");
    }
    // a window as low for a mouse is the one it always was
    let mut h = on_server("en-US", "reader", (LYING.x, LYING.y), reading_session);
    h.state_mut().shell.touch = false;
    steps(&mut h, 4);
    h.get_by_label("Zoom in on the page");
}

#[test]
fn a_phone_turned_twice_keeps_what_was_read_and_picked() {
    let mut h = reader((390.0, 500.0), with_layout);
    // (its items are as high as a thumb there: a tap picks one)
    let at = slicer_item(&h, "Toys");
    finger(&mut h, at, Vec2::ZERO);
    wait(&mut h, "Toys picked", |h| slicer_and_card(h).0 == json!(["Toys"]));
    finger(&mut h, pos2(200.0, 420.0), vec2(8.0, -100.0));
    let (upright, page) = (h.state().placed.unwrap(), active_page(&h));
    let answers = h.state().answers;
    for _ in 0..2 {
        turn_to(&mut h, LYING);
        let lying = h.state().placed.unwrap().rect;
        assert!(!crate::mobile::drawn(h.state()), "the page of the computer");
        assert!(
            lying.height() < LYING.y && lying.width() < LYING.x + 1.0,
            "fitted: {lying:?}"
        );
        turn_to(&mut h, vec2(390.0, 500.0));
        assert!(crate::mobile::drawn(h.state()));
        let back = h.state().placed.unwrap();
        assert!(
            back.rect.min.distance(upright.rect.min) < 1.0,
            "{:?} {:?}",
            back.rect,
            upright.rect
        );
    }
    assert_eq!(slicer_and_card(&h).0, json!(["Toys"]));
    assert_eq!(
        (active_page(&h), h.state().answers),
        (page, answers),
        "nothing is asked again"
    );
}

#[test]
fn a_phone_turned_fits_the_page_again_unless_it_was_brought_nearer() {
    let mut h = on_computers_page((UPRIGHT.x, UPRIGHT.y), reading_session);
    let upright = h.state().placed.unwrap().zoom;
    turn_to(&mut h, LYING);
    let lying = h.state().placed.unwrap();
    assert!(lying.zoom > upright, "{} {upright}", lying.zoom);
    pinch(&mut h, lying.rect.center(), 3.0);
    let near = h.state().placed.unwrap().zoom;
    turn_to(&mut h, UPRIGHT);
    assert!(
        (h.state().placed.unwrap().zoom - near).abs() < 1e-3,
        "as near as it was brought"
    );
    h.get_by_label("Fit width").click();
    steps(&mut h, 3);
    turn_to(&mut h, LYING);
    assert!((h.state().placed.unwrap().zoom - lying.zoom).abs() < 1e-3);
}

// ----- sheets -----

#[test]
fn the_filters_and_the_bookmarks_are_sheets_over_the_whole_width() {
    for (pane, inside) in [("Filters", "Search the filters"), ("Bookmarks", "On detail")] {
        let mut h = reader((390.0, 780.0), reading_session);
        // (the pane of the filters, with every condition, is one touch behind their sheet)
        h.get_by_label(pane).click();
        steps(&mut h, 4);
        if pane == "Filters" {
            crate::phone_sheet::open_filters(h.state_mut(), None);
            steps(&mut h, 40);
            h.get_by_label("All the conditions").click();
            steps(&mut h, 4);
        }
        let close = format!("Collapse the {pane} pane");
        let r = h.get_by_label(&close).rect();
        assert!(
            r.max.x > 370.0 && r.width() >= THUMB && r.height() >= THUMB,
            "{r:?}"
        );
        let r = h.get_by_label(inside).rect();
        assert!(r.min.x < 40.0 && r.height() >= THUMB - 0.5, "{inside}: {r:?}");
        h.get_by_label(&close).click();
        steps(&mut h, 4);
        assert!(h.query_by_label(&close).is_none());
    }
}

#[test]
fn a_tap_on_a_small_slicer_opens_its_values_for_a_thumb() {
    let mut h = on_computers_page((390.0, 780.0), reading_session);
    let at = slicer_item(&h, "Toys");
    finger(&mut h, at, Vec2::ZERO);
    assert_eq!(
        slicer_and_card(&h).0,
        json!([]),
        "the tap picked a value by itself"
    );
    let sheet: Vec<_> = drawn(&h, Rect::from_min_size(Pos2::ZERO, vec2(390.0, 780.0)))
        .into_iter()
        .filter(|(role, _, r)| *role == Role::CheckBox && r.height() >= THUMB - 0.5)
        .collect();
    assert!(
        sheet.iter().any(|(_, n, r)| n == "Toys" && r.width() > 300.0),
        "{sheet:?}"
    );
    // no tap falls between two values
    let mut rows: Vec<Rect> = sheet.iter().map(|x| x.2).collect();
    rows.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    assert!(rows.windows(2).all(|w| w[1].min.y - w[0].max.y < 1.0), "{rows:?}");
    // it stays for a second value, and says what is on
    for (value, on) in [("Toys", json!(["Toys"])), ("Wheels", json!(["Toys", "Wheels"]))] {
        let r = sheet.iter().find(|x| x.1 == value).unwrap().2;
        finger(&mut h, r.center(), Vec2::ZERO);
        wait(&mut h, "the value picked", |h| slicer_and_card(h).0 == on);
    }
    // the phone turned: the sheet is still there, whole
    turn_to(&mut h, LYING);
    let close = h.get_by_label("Close").rect();
    assert!(
        Rect::from_min_size(Pos2::ZERO, LYING).contains_rect(close),
        "{close:?}"
    );
    h.get_by_label("Close").click();
    steps(&mut h, 3);
    assert!(h.state().popup.is_none());
}

//! The first click or tap counts whatever the window is doing (G1224): a hand that does not wait,
//! over a window whose drawings take their time. Frames come here when they would: a page drawn costs
//! time, and what the hand did meanwhile comes at the next frame, or, in the browser, at a frame each.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

/// Two pages, each with a button to the other at one place, drawn otherwise under the pointer and
/// pressed, a slicer, a chart and a table; on the second the slicer and the chart are swapped.
fn session() -> Session {
    let mut s = Session::new();
    let rows = r#"#table({"Region", "Amount"}, {{"East", 100}, {"West", 50}, {"North", 70}})"#;
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Clicks"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [("Region", "string"), ("Amount", "int64")] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run("report.new", json!({}));
    run("page.rename", json!({"page": "Page 1", "display_name": "Here"}));
    run("page.add", json!({"display_name": "There"}));
    for (page, to, slicer_x, chart_x) in [("Here", "There", 40, 700), ("There", "Here", 700, 40)] {
        let b = run(
            "button.add",
            json!({"page": page, "kind": "blank", "x": 40, "y": 40, "width": 300, "height": 80}),
        );
        let b = b["visual"].clone();
        run(
            "visual.format",
            json!({"page": page, "visual": b, "objects": [
                {"object": "fill", "property": "show", "value": true},
                {"object": "fill", "property": "fillColor", "value": {"color": "#A0C0E0"}},
                {"object": "fill", "property": "fillColor", "value": {"color": "#40C040"}, "state": "hover"},
                {"object": "fill", "property": "fillColor", "value": {"color": "#C04040"}, "state": "press"},
            ]}),
        );
        run(
            "visual.set_action",
            json!({"page": page, "visual": b, "type": "page_navigation", "destination": to}),
        );
        for (kind, x, fields) in [
            (
                "slicer",
                slicer_x,
                json!([{"role": "Values", "field": "Sales[Region]"}]),
            ),
            (
                "clusteredColumnChart",
                chart_x,
                json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
            ),
        ] {
            run(
                "visual.add",
                json!({"page": page, "visual_type": kind, "x": x, "y": 160, "width": 500, "height": 400, "fields": fields}),
            );
        }
    }
    run("page.set_active", json!({"page": "Here"}));
    s
}

/// How a window gives its frames.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Window {
    /// The browser's: a press and a release each have a frame of their own, when the thread that
    /// draws is free.
    Browser,
    /// A desktop's that is late: everything that came is in the next frame.
    Late,
}

/// A window whose frames take their time, and a hand that does not wait for them.
struct Slow {
    h: Harness<'static, App>,
    window: Window,
    /// Milliseconds of the test's clock.
    now: f64,
    /// What a frame costs when it draws the page anew.
    cost: f64,
    /// When the window asked to be drawn again: nothing is drawn before, but for the hand.
    again: f64,
    /// What the hand does, and when.
    todo: Vec<(f64, Event)>,
}

impl Slow {
    fn open(window: Window, cost: f64) -> Slow {
        Slow::of(session, window, cost)
    }

    fn of(make: impl Fn() -> Session + 'static, window: Window, cost: f64) -> Slow {
        let mut app = App::new("en-US", engine_shell(Caps::BROWSER, make)).with_sync_render();
        app.open_path(Path::new("clicks.pbip"));
        let mut h = harness(app, (1400.0, 860.0));
        steps(&mut h, 6);
        h.state_mut().access = Some("reader".into());
        steps(&mut h, 4);
        assert!(h.state().shown.is_some() && h.state().placed.is_some());
        let mut s = Slow {
            h,
            window,
            now: 1000.0,
            cost,
            again: 0.0,
            todo: Vec::new(),
        };
        s.rest(500.0);
        s
    }

    fn drawn(&self) -> Option<crate::pages::Key> {
        self.h.state().shown.as_ref().map(|s| s.0)
    }

    fn frame(&mut self, events: Vec<Event>) {
        let before = self.drawn();
        let input = self.h.input_mut();
        input.time = Some(self.now / 1000.0);
        input.events.extend(events);
        self.h.step();
        self.now += if self.drawn() == before { 4.0 } else { self.cost };
        let out = &self.h.output().viewport_output[&egui::ViewportId::ROOT];
        self.again = self.now + out.repaint_delay.as_secs_f64().min(1e6) * 1000.0;
    }

    /// Runs the window for `ms` past the hand's last move.
    fn rest(&mut self, ms: f64) {
        self.todo.sort_by(|a, b| a.0.total_cmp(&b.0));
        let end = self.todo.last().map_or(self.now, |e| e.0.max(self.now)) + ms;
        while self.now < end || !self.todo.is_empty() {
            let came = self.todo.iter().take_while(|e| e.0 <= self.now).count();
            let mut came: Vec<Event> = self.todo.drain(..came).map(|e| e.1).collect();
            if self.window == Window::Browser
                && let Some(k) = came.iter().position(|e| matches!(e, Event::PointerButton { .. }))
            {
                let later = came.split_off(k + 1);
                let now = self.now;
                self.todo.splice(0..0, later.into_iter().map(|e| (now, e)));
                self.frame(came);
                continue;
            }
            if came.is_empty() && self.again > self.now {
                let next = self.todo.first().map_or(end, |e| e.0);
                self.now = next.min(self.again).max(self.now + 1.0);
                continue;
            }
            self.frame(came);
            self.now += 12.0;
        }
    }

    /// The mouse comes to `at`, rests, presses and lets go 60 ms later.
    fn mouse(&mut self, at: Pos2, rest: f64) {
        self.todo.push((self.now, Event::PointerMoved(at)));
        self.todo.push((self.now + rest, button(at, true)));
        self.todo.push((self.now + rest + 60.0, button(at, false)));
    }

    /// A finger comes down on `at` and goes 60 ms later: nothing before it says where it will be.
    fn finger(&mut self, at: Pos2) {
        self.todo.push((self.now, button(at, true)));
        self.todo.push((self.now + 60.0, button(at, false)));
        self.todo.push((self.now + 60.0, Event::PointerGone));
    }

    /// The screen point of report position (`x`, `y`).
    fn at(&self, x: f32, y: f32) -> Pos2 {
        let p = self.h.state().placed.unwrap();
        p.rect.min + vec2(x, y) * p.zoom
    }

    fn page(&self) -> String {
        let a = self.h.state();
        a.page_names()[a.active_page()].1.clone()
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

/// A click on the button goes to the other page once, whatever the hand's pace and the window's.
#[test]
fn the_first_click_counts_at_every_pace() {
    let mut lost = Vec::new();
    for window in [Window::Browser, Window::Late] {
        for cost in [20.0, 900.0] {
            let mut s = Slow::open(window, cost);
            for rest in [Some(0.0), Some(16.0), Some(60.0), Some(200.0), Some(1500.0), None] {
                let from = s.page();
                let away = s.at(20.0, 700.0);
                s.todo.push((s.now, Event::PointerMoved(away)));
                s.rest(500.0);
                let at = s.at(190.0, 80.0);
                match rest {
                    Some(rest) => s.mouse(at, rest),
                    None => s.finger(at),
                }
                s.rest(3000.0);
                if s.page() == from {
                    lost.push(format!("{window:?}, drawn in {cost} ms, {rest:?}"));
                }
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// The snapshot's page `name`.
fn page_of(s: &Slow, name: &str) -> Value {
    let snap = &s.h.state().loaded.as_ref().unwrap().snap;
    let pages = snap["report"]["pages"].as_array().unwrap();
    pages.iter().find(|p| p["display_name"] == name).cloned().unwrap()
}

/// Visual `kind` of page `name`, the reader's selection included.
fn visual(s: &Slow, name: &str, kind: &str) -> Value {
    let page = page_of(s, name);
    let mut visuals = page["visuals"].as_array().unwrap().iter();
    visuals.find(|v| v["type"] == kind).unwrap().clone()
}

/// The screen point of the first region whose click does `action`.
fn region(s: &Slow, action: &str) -> Pos2 {
    let Some((_, Ok(img))) = &s.h.state().shown else {
        panic!("no page drawn")
    };
    let hit = img
        .hits
        .iter()
        .find(|h| h.action_for(false).is_some_and(|a| a["action"] == action))
        .unwrap_or_else(|| panic!("nothing does {action}"));
    let (x, y, w, h) = hit.shape.bounds();
    s.at(x + w / 2.0, y + h / 2.0)
}

/// An answer of the server between the press and the release puts another page under the pointer,
/// with a chart where the slicer was: the click is the slicer's, and the chart's not at all.
#[test]
fn a_click_belongs_to_what_was_pressed() {
    for (window, held) in [(Window::Browser, 60.0), (Window::Late, 60.0), (Window::Late, 1.0)] {
        let mut s = Slow::open(window, 20.0);
        let before = visual(&s, "Here", "slicer");
        let at = region(&s, "slicer_toggle");
        s.todo.push((s.now, button(at, true)));
        s.todo.push((s.now + held, button(at, false)));
        if held > 10.0 {
            // the frame of the press
            let press = s.todo.remove(0);
            s.frame(vec![press.1]);
        }
        let there = page_of(&s, "There")["name"].clone();
        s.h.state_mut().interact(json!({"action": "page", "page": there}));
        s.rest(500.0);
        assert_eq!(s.page(), "There");
        assert_ne!(
            visual(&s, "Here", "slicer"),
            before,
            "{window:?}: the click was lost"
        );
        let chart = &visual(&s, "There", "clusteredColumnChart")["interaction"];
        assert!(chart["selected"].is_null(), "{window:?}: {chart}");
    }
}

/// A hand that holds on, goes away or drags clicks nothing, the window late or not.
#[test]
fn a_press_held_or_let_go_elsewhere_is_no_click() {
    for (what, held, by) in [
        ("held", 3000.0, vec2(0.0, 0.0)),
        ("let go elsewhere", 60.0, vec2(0.0, 40.0)),
        ("dragged", 400.0, vec2(60.0, 0.0)),
    ] {
        for window in [Window::Browser, Window::Late] {
            for cost in [20.0, 300.0] {
                let mut s = Slow::open(window, cost);
                let at = s.at(190.0, 80.0);
                s.todo.push((s.now, Event::PointerMoved(at)));
                s.todo.push((s.now + 20.0, button(at, true)));
                s.todo
                    .push((s.now + 20.0 + held / 2.0, Event::PointerMoved(at + by)));
                s.todo.push((s.now + 20.0 + held, button(at + by, false)));
                s.rest(1000.0);
                assert_eq!(s.page(), "Here", "{what}, {window:?}, drawn in {cost} ms");
            }
        }
    }
}

/// The tab of a hidden page goes when another page is shown, and the tabs after it move up: the page
/// of the tab pressed is the one that comes.
#[test]
fn a_tab_pressed_is_the_one_shown() {
    let make = || {
        let mut s = session();
        for page in ["Secret", "More"] {
            s.execute("page.add", &json!({"display_name": page})).unwrap();
        }
        let pages = &mut s.report.as_mut().unwrap().pages;
        let secret = pages.iter_mut().find(|p| p.display_name == "Secret").unwrap();
        secret.visibility = Some("HiddenInViewMode".into());
        s.execute("page.move", &json!({"page": "Secret", "index": 0}))
            .unwrap();
        s.execute("page.set_active", &json!({"page": "Secret"})).unwrap();
        s
    };
    let mut s = Slow::of(make, Window::Browser, 20.0);
    s.h.state_mut().chrome = crate::reading::Chrome::Viewer;
    steps(&mut s.h, 3);
    let at = super::backstage_tests::page_tab(&s.h, "There").center();
    s.frame(vec![button(at, true)]);
    let here = page_of(&s, "Here")["name"].clone();
    s.h.state_mut().interact(json!({"action": "page", "page": here}));
    s.rest(50.0);
    assert_eq!(s.page(), "Here");
    s.todo.push((s.now, button(at, false)));
    s.rest(200.0);
    assert_eq!(s.page(), "There");
}

/// Runs a command as somebody else would, its answer drawn before the hand goes on.
fn meanwhile(s: &mut Slow, id: &'static str, params: Value) {
    s.h.state_mut()
        .run(crate::actions::Call { id, params }, crate::app::Then::Nothing);
    (0..4).for_each(|_| s.frame(Vec::new()));
}

/// In the editor, a page moved by somebody else puts another tab under the hand between the press and
/// its release: the page of the tab pressed is the one that comes (G1225).
#[test]
fn a_tab_of_the_editor_moved_meanwhile_keeps_its_click() {
    let make = || {
        let mut s = session();
        s.execute("page.add", &json!({"display_name": "Third"})).unwrap();
        s.execute("page.set_active", &json!({"page": "Here"})).unwrap();
        s
    };
    let mut s = Slow::of(make, Window::Browser, 20.0);
    s.h.state_mut().access = None;
    (0..6).for_each(|_| s.frame(Vec::new()));
    let tab = |s: &Slow, name: &str| super::backstage_tests::page_tab(&s.h, name).center();
    let at = tab(&s, "Third");
    s.frame(vec![button(at, true)]);
    meanwhile(&mut s, "page.move", json!({"page": "Third", "index": 0}));
    assert_ne!(tab(&s, "Third"), at, "the page has moved");
    s.todo.push((s.now, button(at, false)));
    s.rest(200.0);
    assert_eq!(s.page(), "Third");
}

/// In the editor, a click selects the visual that was pressed, moved from under the hand or not (G1225).
#[test]
fn a_visual_moved_meanwhile_is_the_one_selected() {
    let mut s = Slow::open(Window::Browser, 20.0);
    s.h.state_mut().access = None;
    (0..6).for_each(|_| s.frame(Vec::new()));
    let name = visual(&s, "Here", "clusteredColumnChart")["name"].clone();
    let page = page_of(&s, "Here")["name"].clone();
    let at = s.at(950.0, 175.0);
    s.frame(vec![button(at, true)]);
    meanwhile(
        &mut s,
        "visual.set_position",
        json!({"page": page, "visual": name, "x": 100, "y": 600, "width": 100, "height": 60}),
    );
    s.todo.push((s.now, button(at, false)));
    s.rest(200.0);
    assert_eq!(json!(crate::canvas::selection(s.h.state())), json!([name]));
}

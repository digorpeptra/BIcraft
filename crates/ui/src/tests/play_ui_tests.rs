//! Pages that turn by themselves (`crate::play`): the clock is the test's, never a real wait. The
//! snapshots are made by hand and the source keeps what it is asked.

use std::cell::Cell;

use egui::accesskit::{Live, Role};
use egui::{Key, Modifiers};
use egui_kittest::kittest::NodeT as _;

use super::viewer_ui_tests::drawn;
use super::*;
use crate::play::{Asked, FullScreen};
use crate::reading::Chrome;

/// Keeps what the window asks of its source.
#[derive(Clone, Default)]
struct Source {
    asked: Rc<RefCell<Vec<Value>>>,
    link: Rc<RefCell<Option<Link>>>,
}

impl Driver for Source {
    fn request(&self, r: Request) {
        if let Request::Interact(a) = r {
            self.asked.borrow_mut().push(a);
        }
    }
}

/// What the window asked of the screen.
#[derive(Clone, Default)]
struct Screen {
    full: Rc<Cell<bool>>,
    awake: Rc<RefCell<Vec<bool>>>,
}

struct Wall {
    h: Harness<'static, App>,
    source: Source,
    screen: Screen,
    now: f64,
}

/// Page `name` with a card whose figure is `data`.
fn page(name: &str, data: Value) -> Value {
    json!({"name": name, "display_name": format!("Page {name}"), "width": 320, "height": 180, "hidden": false,
        "page_type": "report", "visuals": [{"name": format!("card-{name}"), "type": "card", "x": 10, "y": 10,
            "width": 200, "height": 100, "data": data,
            "fields": [{"role": "Values", "kind": "measure", "table": "T", "name": "M", "text": "[M]"}]}]})
}

fn figure(n: u64) -> Value {
    json!({"status": "ok", "columns": [{"name": "M", "role": "Values", "kind": "measure", "data_type": "double"}],
        "rows": [[n]], "truncated": false})
}

fn no_data() -> Value {
    json!({"status": "unavailable", "reason": "no data", "cause": "no_data"})
}

/// The snapshot of `pages`, the session being on the first of them.
fn report(pages: Vec<Value>) -> Value {
    json!({"version": 1, "revision": 1, "source": {"path": "wall.pbip"}, "model": {"tables": []},
        "report": {"active_page": pages[0]["name"], "pages": pages}})
}

fn pages(names: &[&str]) -> Vec<Value> {
    names.iter().map(|n| page(n, figure(1))).collect()
}

fn hidden(mut p: Value) -> Value {
    p["hidden"] = json!(true);
    p
}

fn of_type(mut p: Value, kind: &str) -> Value {
    p["page_type"] = json!(kind);
    p
}

impl Wall {
    fn new(snap: Value, set: impl FnOnce(&mut App)) -> Wall {
        Wall::in_language("en-US", snap, set)
    }

    fn in_language(lang: &str, snap: Value, set: impl FnOnce(&mut App)) -> Wall {
        let source = Source::default();
        let screen = Screen::default();
        let s = source.clone();
        let mut shell = Shell::new(Caps::DESKTOP, move |_origin, l| {
            l.send(Update::Snapshot(loaded(snap.clone())));
            *s.link.borrow_mut() = Some(l);
            Running::Driven(Box::new(s.clone()))
        });
        let (set_full, on) = (screen.full.clone(), screen.full.clone());
        shell.full_screen = Some(FullScreen {
            set: Box::new(move |f| set_full.set(f)),
            on: Box::new(move || on.get()),
        });
        let awake = screen.awake.clone();
        shell.keep_awake = Some(Box::new(move |on| awake.borrow_mut().push(on)));
        let mut app = App::new(lang, shell).with_sync_render();
        app.open_origin(Origin::Workspace {
            ws: "w".into(),
            file: "wall.pbip".into(),
        });
        let mut w = Wall {
            h: harness(app, (640.0, 400.0)),
            source,
            screen,
            // (the harness drew its first frames at times of its own)
            now: 100.0,
        };
        w.steps(2);
        set(w.h.state_mut());
        w.steps(4);
        w
    }

    /// A wall whose pages turn every 20 s from the start, as an address asks.
    fn playing(snap: Value) -> Wall {
        let w = Wall::new(snap, |app| app.play.asked = Some(Asked::default()));
        assert!(w.app().playing());
        w
    }

    fn app(&self) -> &App {
        self.h.state()
    }

    /// `n` frames, the clock standing still but for a thousandth of a second.
    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.now += 0.001;
            self.h.input_mut().time = Some(self.now);
            self.h.step();
        }
    }

    /// `secs` later.
    fn after(&mut self, secs: f64) {
        self.now += secs;
        self.steps(3);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.steps(3);
    }

    /// The page on screen: what the window shows, drawn from the last snapshot.
    fn page(&self) -> String {
        let app = self.app();
        let (key, picture) = app.shown.as_ref().unwrap();
        assert!(picture.is_ok());
        assert_eq!(
            (key.page, key.seq),
            (app.active_page(), app.loaded.as_ref().unwrap().seq)
        );
        app.page_names()[key.page].0.clone()
    }

    fn send(&mut self, u: Update) {
        self.source.link.borrow().as_ref().unwrap().send(u);
        self.steps(3);
    }

    fn snapshot(&mut self, snap: Value) {
        self.send(Update::Snapshot(loaded(snap)));
    }

    fn asked(&self) -> Vec<Value> {
        self.source.asked.borrow().clone()
    }

    fn paused(&self) -> bool {
        self.h.query_by_label("Continue").is_some()
    }

    /// The page's name as a screen reader hears it.
    fn heard(&self) -> Vec<String> {
        let live = |n: &egui_kittest::Node<'_>| n.accesskit_node().live() == Live::Polite;
        self.h
            .get_all_by_role(Role::Status)
            .filter(live)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| !l.is_empty())
            .collect()
    }
}

/// Twenty times round a report of ten pages, beside which three are not for a reader: every page in its
/// turn, nothing asked of the session, no more pictures kept as the hours go by.
#[test]
fn every_page_comes_in_its_turn_for_hours() {
    let names: Vec<String> = (0..10).map(|i| format!("p{i}")).collect();
    let mut all: Vec<Value> = names.iter().map(|n| page(n, figure(7))).collect();
    all.insert(3, hidden(page("secret", figure(1))));
    all.insert(5, of_type(page("tip", figure(1)), "tooltip"));
    all.push(of_type(page("through", figure(1)), "drillthrough"));
    let mut w = Wall::playing(report(all));
    for turn in 0..200 {
        assert_eq!(w.page(), names[turn % 10], "turn {turn}");
        w.after(19.0);
        assert_eq!(w.page(), names[turn % 10], "turn {turn}, too early");
        w.after(1.0);
    }
    assert_eq!(w.asked(), Vec::<Value>::new());
    assert!(w.app().pages.as_ref().unwrap().cached() <= 8);
}

/// The next page is drawn while the one before is still shown: the turn finds it ready.
#[test]
fn the_next_page_is_drawn_before_its_turn() {
    let table = |name: &str| {
        let mut p = page(name, figure(3));
        p["visuals"][0]["type"] = json!("tableEx");
        // more rows than the snapshot's: its drawing says so
        p["visuals"][0]["data"]["total_rows"] = json!(5000);
        p
    };
    let mut w = Wall::playing(report(vec![table("a"), table("b"), table("c"), table("d")]));
    let kept = |w: &Wall| w.app().pages.as_ref().unwrap().cached();
    assert_eq!(w.page(), "a");
    assert!(w.app().pages.as_ref().unwrap().holds(1), "b is drawn already");
    let before = kept(&w);
    w.after(20.0);
    // b is the picture made ahead; the only new one is c's
    assert_eq!((w.page().as_str(), kept(&w)), ("b", before + 1));
}

/// A page is not left before its figures were seen for its whole time, nor for one that has none yet; a
/// visual without data, and says so, holds nothing back; a page that never gets its figures ends by giving way.
#[test]
fn a_page_waits_for_its_figures() {
    let with = |b: Value| report(vec![page("a", figure(1)), page("b", b), page("c", no_data())]);
    let mut w = Wall::playing(with(Value::Null));
    w.after(40.0);
    assert_eq!(w.page(), "a", "b has nothing to show yet");
    w.after(45.0);
    assert_eq!(w.page(), "b", "b was waited for long enough");
    w.after(100.0);
    assert_eq!(w.page(), "b", "nobody saw its figures yet");
    w.snapshot(with(figure(2)));
    w.after(19.0);
    assert_eq!(w.page(), "b", "its time starts when they come");
    w.after(1.0);
    assert_eq!(w.page(), "c");
    w.after(20.0);
    assert_eq!(w.page(), "a", "a visual without data does not stop the loop");
    w.snapshot(with(Value::Null));
    w.key(Key::ArrowRight);
    assert_eq!(w.page(), "b");
    w.after(301.0);
    assert_eq!(w.page(), "c", "a page without figures does not stop it for ever");
}

/// A key, a click or a touch pauses, said on the page; a minute without anything goes on, and whatever the reader
/// does starts that minute again. The session is told of the page the reader is on.
#[test]
fn a_reader_pauses_it_and_it_goes_on_by_itself() {
    let mut w = Wall::playing(report(pages(&["a", "b", "c"])));
    w.after(20.0);
    assert_eq!(w.page(), "b");
    w.key(Key::Q);
    assert!(w.paused());
    assert!(drawn(&w.h).contains("Page b, 2 of 3"));
    assert_eq!(w.asked(), [json!({"action": "page", "page": "b"})]);
    // a snapshot made before the session heard of it does not take the page back
    w.snapshot(report(pages(&["a", "b", "c"])));
    assert_eq!(w.page(), "b");
    w.after(50.0);
    w.h.hover_at(pos2(30.0, 30.0));
    w.steps(2);
    w.after(50.0);
    assert!(w.paused(), "the pointer moved 50 s ago");
    w.after(10.0);
    assert!(!w.paused());
    assert_eq!(w.page(), "b");
    w.after(20.0);
    assert_eq!(w.page(), "c");

    click(&mut w.h, pos2(300.0, 200.0));
    w.now += 1.0;
    w.steps(1);
    assert!(w.paused(), "a click");
    w.key(Key::Space);
    assert!(!w.paused(), "Space goes on");
    w.h.event(Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::Start,
        pos: pos2(300.0, 200.0),
        force: None,
    });
    w.steps(2);
    assert!(w.paused(), "a touch");
}

/// What a passer-by filtered goes a minute after the last thing they did, whether the loop went on by
/// itself or by Space, and only then; nothing is asked when they only looked.
#[test]
fn the_reports_own_filters_come_back_after_a_minute() {
    let mut w = Wall::playing(report(pages(&["a", "b"])));
    let resets = |w: &Wall| {
        let own = json!({"action": "reset", "keep_roles": true});
        w.asked().iter().filter(|a| **a == own).count()
    };
    let filter = |w: &mut Wall| {
        let a = json!({"action": "slicer_toggle", "page": "a", "visual": "s", "value": "x"});
        w.h.state_mut().interact(a);
        w.steps(2);
    };
    w.key(Key::Q);
    w.after(61.0);
    assert!(!w.paused());
    assert_eq!(resets(&w), 0, "a reader who only looked");
    w.key(Key::Q);
    filter(&mut w);
    w.after(40.0);
    assert_eq!(resets(&w), 0);
    w.after(21.0);
    assert_eq!((w.paused(), resets(&w)), (false, 1));
    w.after(61.0);
    assert_eq!(resets(&w), 1, "once");
    w.key(Key::Q);
    filter(&mut w);
    w.key(Key::Space);
    assert_eq!((w.paused(), resets(&w)), (false, 1));
    w.after(61.0);
    assert_eq!(resets(&w), 2);
}

/// The press that pauses is not a click on what the bar shows in its place.
#[test]
fn a_click_on_pause_pauses() {
    let mut w = Wall::playing(report(pages(&["a", "b"])));
    let at = w.h.get_by_label("Pause").rect().center();
    click(&mut w.h, at);
    w.now += 3.0;
    w.steps(2);
    assert!(w.paused());
    let at = w.h.get_by_label("Continue").rect().center();
    click(&mut w.h, at);
    w.now += 1.0;
    w.steps(2);
    assert!(!w.paused());
}

/// The arrows turn the pages round the loop, playing or paused; Escape ends, on the page shown, and gives back the
/// window, the full screen and the screen saver.
#[test]
fn arrows_turn_the_pages_and_escape_ends() {
    let mut w = Wall::new(report(pages(&["a", "b", "c"])), |_| {});
    assert_eq!(w.app().chrome, Chrome::Full);
    w.h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::F);
    w.steps(3);
    assert!(w.app().playing() && w.screen.full.get());
    assert_eq!(*w.screen.awake.borrow(), [true]);
    w.key(Key::ArrowLeft);
    assert_eq!(w.page(), "c");
    w.key(Key::ArrowRight);
    w.key(Key::ArrowRight);
    assert_eq!(w.page(), "b");
    assert!(!w.paused());
    w.after(19.0);
    assert_eq!(w.page(), "b", "a page the reader turned to has its whole time");
    w.key(Key::Space);
    w.key(Key::ArrowRight);
    assert!(w.paused());
    assert_eq!(w.page(), "c");
    w.key(Key::Escape);
    assert!(!w.app().playing() && !w.screen.full.get());
    assert_eq!(*w.screen.awake.borrow(), [true, false]);
    assert_eq!((w.app().chrome, w.page().as_str()), (Chrome::Full, "c"));
    assert_eq!(w.app().view_zoom, None);
}

/// The full screen left by the system's own way (a browser keeps Escape for itself) ends it too.
#[test]
fn leaving_the_full_screen_ends_it() {
    let mut w = Wall::playing(report(pages(&["a", "b"])));
    w.screen.full.set(false);
    w.steps(2);
    assert!(!w.app().playing());
}

/// New figures come on the page shown, and a page taken out of the report leaves its place to the one after.
#[test]
fn new_figures_come_without_going_back_to_the_first_page() {
    let mut w = Wall::playing(report(pages(&["a", "b", "c", "d"])));
    w.after(20.0);
    w.after(10.0);
    let fresh = |names: &[&str]| report(names.iter().map(|n| page(n, figure(99))).collect());
    w.snapshot(fresh(&["a", "b", "c", "d"]));
    // (`page` checks that the picture is of the new snapshot)
    assert_eq!(w.page(), "b");
    w.after(10.0);
    assert_eq!(w.page(), "c", "the page's time was not started again");
    w.snapshot(fresh(&["a", "b", "d", "e"]));
    assert_eq!(w.page(), "d");
    w.after(20.0);
    assert_eq!(w.page(), "e");
}

/// A report read again comes first without its figures: those on screen stay until the new ones are there, or a
/// minute at most, or until the reader takes over.
#[test]
fn the_page_does_not_empty_itself_while_new_figures_are_computed() {
    let with = |b: Value| report(vec![page("a", figure(1)), page("b", b)]);
    let mut w = Wall::playing(with(figure(1)));
    w.after(20.0);
    let shown = |w: &Wall| {
        let page = &w.app().loaded.as_ref().unwrap().snap["report"]["pages"][1];
        assert_eq!(w.page(), "b");
        page["visuals"][0]["data"]["rows"][0][0].clone()
    };
    w.snapshot(with(Value::Null));
    assert_eq!(shown(&w), 1);
    w.snapshot(with(figure(2)));
    assert_eq!(shown(&w), 2);
    w.snapshot(with(Value::Null));
    w.key(Key::Q);
    assert_eq!(shown(&w), Value::Null, "the reader sees the report as it is");
}

/// A pointer left on the page points at nothing after a while: what it opened over the visual goes.
#[test]
fn a_pointer_left_on_the_page_shows_nothing() {
    let mut w = Wall::playing(report(pages(&["a", "b"])));
    w.h.hover_at(pos2(120.0, 120.0));
    w.steps(4);
    let options = |w: &Wall| w.h.query_by_label_contains("More options").is_some();
    assert!(options(&w), "the pointer is on the card");
    w.after(4.0);
    assert!(!options(&w));
    w.h.hover_at(pos2(125.0, 120.0));
    w.steps(4);
    assert!(options(&w));
}

/// The connection lost: said on the page, in place of the technical message, and the pages go on turning
/// with the figures there are.
#[test]
fn a_lost_connection_is_said_and_the_pages_go_on() {
    let mut w = Wall::playing(report(pages(&["a", "b", "c"])));
    w.send(Update::Error("https://bi.example/w/x: connection refused".into()));
    w.send(Update::Offline { wait_ms: 8000 });
    let text = drawn(&w.h);
    assert!(text.contains("Connection lost: trying again in 8 s"), "{text}");
    assert!(!text.contains("refused"), "{text}");
    assert!(w.heard().contains(&"Connection lost".to_string()));
    w.after(20.0);
    assert_eq!(w.page(), "b");
    // what the browser says for the canvas
    let words = |w: &Wall| {
        let outline = crate::outline::Follower::default().changed(w.app());
        outline.unwrap().message
    };
    assert_eq!(words(&w), "Connection lost. Report page: Page b");
    w.key(Key::Q);
    assert_eq!(
        w.asked(),
        Vec::<Value>::new(),
        "nothing is asked of a server out of reach"
    );
    w.key(Key::Space);
    w.snapshot(report(pages(&["a", "b", "c"])));
    assert_eq!(w.page(), "b");
    assert!(!drawn(&w.h).contains("Connection lost"));
    assert_eq!(words(&w), "");
    w.key(Key::Q);
    assert!(words(&w).starts_with("Paused"));
}

/// An address names pages by their name or display name; a page a reader is not shown is not opened by it.
#[test]
fn the_address_opens_only_pages_a_reader_is_shown() {
    let snap = || {
        report(vec![
            page("a", figure(1)),
            hidden(page("secret", figure(1))),
            page("b", figure(1)),
            of_type(page("tip", figure(1)), "tooltip"),
            page("c", figure(1)),
        ])
    };
    let seen = |query: &str| {
        let mut w = Wall::new(snap(), |app| app.play.asked = crate::play::from_query(query));
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(w.page());
            w.after(5.0);
        }
        seen.join(" ")
    };
    assert_eq!(seen("?play=5s"), "a b c a");
    assert_eq!(seen("?play=5s&pages=c,secret,page%20A,tip"), "a c a c");
    assert_eq!(seen("?play=5s&pages=secret,Page%20tip"), "a b c a");
}

/// A screen reader hears the name of each page once, and finds the Pause button although it is not drawn.
#[test]
fn a_screen_reader_hears_each_page_and_can_pause() {
    let mut w = Wall::playing(report(pages(&["a", "b"])));
    assert!(w.heard().contains(&"Report page: Page a".to_string()));
    w.after(20.0);
    let heard = w.heard();
    let names = heard.iter().filter(|t| t.contains("Page b")).count();
    assert_eq!(names, 1, "{heard:?}");
    w.after(10.0);
    w.h.get_by_label("Pause").click_accesskit();
    w.steps(3);
    assert!(w.paused());
    // from the keyboard the focus stays on the button's place
    w.h.get_by_label("Continue").focus();
    w.steps(2);
    w.key(Key::Enter);
    assert!(!w.paused());
    assert!(w.h.get_by_label("Pause").is_focused());
    w.key(Key::Enter);
    assert!(w.paused());
    assert!(w.h.get_by_label("Continue").is_focused());
}

/// The reader's choice of pages and time is kept with their preferences, without a name of the report, and
/// nothing is asked of the session.
#[test]
fn the_choice_is_kept_with_the_preferences() {
    let mut w = Wall::in_language("fr-FR", report(pages(&["a", "b", "c"])), |app| {
        app.chrome = Chrome::Viewer;
        app.shell.caps = Caps::DESKTOP;
    });
    w.h.set_size(egui::vec2(1500.0, 700.0));
    w.steps(3);
    w.h.get_by_label("Pages à faire défiler et durée de chacune")
        .click();
    w.steps(4);
    w.h.get_by_role_and_label(Role::CheckBox, "Page b").click();
    w.steps(3);
    w.h.get_by_label("5 s").click();
    w.steps(3);
    let kept = crate::prefs::ui_only(&w.app().prefs.to_json());
    assert_eq!(kept["play"]["secs"], 5);
    let text = kept["play"].to_string();
    assert!(!text.contains("wall") && !text.contains("Page"), "{text}");
    let again = crate::prefs::Prefs::from_json(&kept).play;
    let mut w = Wall::new(report(pages(&["a", "b", "c"])), |app| {
        app.prefs.play = again;
        app.play.asked = Some(Asked::default());
    });
    assert_eq!(w.page(), "a");
    w.after(5.0);
    assert_eq!(w.page(), "c");
    assert_eq!(w.asked(), Vec::<Value>::new());
}

/// The control channel starts it, tells of it and ends it.
#[test]
fn an_agent_starts_and_ends_it() {
    let mut w = Wall::new(report(pages(&["a", "b"])), |_| {});
    let ask = |w: &mut Wall, v: Value| {
        let r = crate::play::set(w.h.state_mut(), &v);
        w.steps(3);
        r
    };
    assert!(ask(&mut w, json!({"seconds": 1})).is_err());
    assert!(ask(&mut w, json!({"secs": 5})).is_err());
    ask(&mut w, json!({"seconds": 5, "pages": ["Page a", "b"]})).unwrap();
    w.after(5.0);
    let told = crate::play::inspect(w.app());
    assert_eq!((&told["turns"], &told["paused"]), (&json!(1), &json!(false)));
    ask(&mut w, json!(false)).unwrap();
    assert_eq!(crate::play::inspect(w.app()), Value::Null);
}

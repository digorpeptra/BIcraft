//! The home of a phone (`crate::phone_home`): the reports the server gives, in their order, with a search when
//! there are many; one opened, left and found where it was read; the browser's back; a list that cannot be
//! read; and no home where none is due.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{steps, wait};
use super::phone_ui_tests::{LYING, UPRIGHT, drawn, finger, none_cross, quick, thumbs, turn_to};
use super::reading_ui_tests::reading_session;
use crate::App;
use crate::phone_home::{List, Report, Server, shown};
use crate::shell::{Caps, Shell};
use crate::source::{Driver, Link, Loaded, Request, Running, Update};

/// What the server of a test holds and was asked.
#[derive(Default)]
struct Told {
    list: RefCell<Option<Result<List, String>>>,
    /// Whether each list asked was of the names alone.
    asked: RefCell<Vec<bool>>,
    pictures: RefCell<Vec<String>>,
    address: RefCell<String>,
    refuses: Cell<bool>,
    held: Cell<bool>,
    back: Cell<bool>,
}

/// A server's view: `open_report` shows another file, everything else is the engine's.
struct Served {
    session: RefCell<Session>,
    path: RefCell<String>,
    link: Link,
    seq: Cell<u64>,
    told: Rc<Told>,
}

impl Served {
    fn publish(&self) {
        let mut snap = self.session.borrow().snapshot();
        let path = self.path.borrow().clone();
        if path.is_empty() {
            snap["report"] = Value::Null;
            snap["model"] = Value::Null;
        }
        snap["source"]["path"] = json!(path);
        self.seq.set(self.seq.get() + 1);
        self.link.send(Update::Snapshot(Loaded {
            snap: Arc::new(snap),
            assets: Arc::default(),
            seq: self.seq.get(),
        }));
    }
}

impl Driver for Served {
    fn request(&self, r: Request) {
        let Request::Interact(a) = r else { return };
        let answer = if a["action"] == "open_report" {
            if self.told.refuses.get() {
                Err("no such report in this workspace".to_string())
            } else {
                *self.path.borrow_mut() = a["report"].as_str().unwrap_or_default().to_string();
                *self.session.borrow_mut() = reading_session();
                Ok(json!({}))
            }
        } else {
            self.session.borrow_mut().execute("view.interact", &a)
        };
        self.publish();
        self.link.send(Update::Interacted(answer));
    }
}

fn report(id: &str) -> Report {
    let (folder, file) = id.rsplit_once('/').unwrap_or(("", id));
    Report {
        id: id.into(),
        name: file.trim_end_matches(".pbix").into(),
        folder: folder.into(),
        refreshed: Some("2026-12-31T06:40:00Z".into()),
        picture: None,
        known: true,
    }
}

fn of(ids: &[&str]) -> List {
    List {
        reports: ids.iter().map(|id| report(id)).collect(),
        ..List::default()
    }
}

const THREE: [&str; 3] = ["Budget.pbix", "north/Sales of the shops.pbix", "Stock.pbix"];

/// A phone of `size` on a server that shows report `path` (none when empty) and lists `list`.
fn phone(
    lang: &str,
    size: Vec2,
    access: &'static str,
    path: &str,
    list: Result<List, String>,
) -> (Harness<'static, App>, Rc<Told>) {
    let told = Rc::new(Told::default());
    *told.list.borrow_mut() = Some(list);
    let (at, path) = (Rc::clone(&told), path.to_string());
    let mut shell = Shell::new(Caps::BROWSER, move |_, link| {
        link.send(Update::Connected {
            access: access.into(),
        });
        let d = Served {
            session: RefCell::new(reading_session()),
            path: RefCell::new(path.clone()),
            link,
            seq: Cell::new(0),
            told: Rc::clone(&at),
        };
        d.publish();
        Running::Driven(Box::new(d))
    });
    let [a, b, c, d, e] = std::array::from_fn(|_| Rc::clone(&told));
    shell.reports = Some(Server {
        list: Box::new(move |names, slot| {
            a.asked.borrow_mut().push(names);
            *slot.borrow_mut() = a.list.borrow().clone();
        }),
        picture: Box::new(move |name, slot| {
            b.pictures.borrow_mut().push(name.into());
            let mut pm = tiny_skia::Pixmap::new(64, 36).unwrap();
            pm.fill(tiny_skia::Color::from_rgba8(20, 90, 160, 255));
            *slot.borrow_mut() = Some(pm.encode_png().ok());
        }),
        address: Box::new(move |r| *c.address.borrow_mut() = r.into()),
        link: Box::new(|r| Some(format!("https://bi.example.com/w/shops/view/app/?report={r}"))),
    });
    shell.back = Some(crate::phone_visual::Back {
        hold: Box::new(move |on| d.held.set(on)),
        pressed: Box::new(move || {
            // (the browser went over the step it held)
            let pressed = e.back.replace(false);
            e.held.set(e.held.get() && !pressed);
            pressed
        }),
    });
    shell.workspace = Some("shops".into());
    shell.touch = true;
    shell.ws_tabs = true;
    // 31 December 2026, 9:00 UTC, an hour later on the phone's clock
    shell.now = Some(Box::new(|| 1_798_707_600));
    shell.local_offset = Some(Box::new(|_| Some(60)));
    let mut app = App::new(lang, shell).with_sync_render();
    let panes = &mut app.prefs.panes;
    (panes.data, panes.build, panes.filters) = (false, false, false);
    app.open_server(crate::source::Server {
        url: "https://bi.example.com".into(),
        workspace: "shops".into(),
        token: String::new(),
    });
    let mut h = quick(app, (size.x, size.y));
    wait(&mut h, "the server's first answer", |h| {
        h.state().loaded.is_some()
    });
    steps(&mut h, 12);
    (h, told)
}

fn reader(list: List) -> (Harness<'static, App>, Rc<Told>) {
    phone("en-US", UPRIGHT, "reader", "Stock.pbix", Ok(list))
}

fn at_home(h: &Harness<'_, App>) -> bool {
    shown(h.state(), &h.ctx)
}

fn touch(h: &mut Harness<'_, App>, label: &str) {
    let at = find(h, label).unwrap_or_else(|| panic!("no `{label}`"));
    finger(h, at.center(), Vec2::ZERO);
    steps(h, 12);
}

/// The control whose name starts with `label`.
fn find(h: &Harness<'_, App>, label: &str) -> Option<Rect> {
    let all = h.root().children_recursive();
    let mut found = all.filter(|n| {
        let a = n.accesskit_node();
        a.role() == Role::Button && a.label().is_some_and(|l| l.starts_with(label))
    });
    found.next().map(|n| n.rect())
}

fn path(h: &Harness<'_, App>) -> String {
    h.state().source_path()
}

fn below(h: &Harness<'_, App>, first: &str, then: &str) -> bool {
    let y = |l: &str| find(h, l).unwrap_or_else(|| panic!("no `{l}`")).min.y;
    y(first) < y(then)
}

#[test]
fn a_reader_goes_from_a_report_to_another_and_back_where_each_was_read() {
    let (mut h, told) = reader(of(&THREE));
    // (before the home is opened the server is asked for the names alone)
    assert_eq!(*told.asked.borrow(), [true]);
    let read = |h: &Harness<'_, App>| h.state().phone.read;
    h.state_mut().phone.computer = true;
    steps(&mut h, 4);
    h.state_mut().phone.zoom = Some(1.5);
    steps(&mut h, 2);
    finger(&mut h, pos2(200.0, 500.0), vec2(-90.0, -120.0));
    steps(&mut h, 3);
    let left = (read(&h), h.state().phone.zoom);
    assert!(left.0[0] != Vec2::ZERO, "{left:?}");

    touch(&mut h, "Reports");
    assert!(at_home(&h) && told.held.get());
    assert_eq!(told.asked.borrow().last(), Some(&false));
    let card = h.get_by_label("Stock, Data read today at 7:40 AM, Open now");
    assert!(card.rect().height() > 80.0);
    touch(&mut h, "Budget");
    wait(&mut h, "the other report", |h| path(h) == "Budget.pbix");
    steps(&mut h, 12);
    assert!(!at_home(&h));
    assert_eq!(*told.address.borrow(), "Budget.pbix");
    assert_eq!(read(&h), [Vec2::ZERO; 2]);

    // the browser's back: the home, then nothing of the page's own to go back over
    assert!(told.held.get());
    told.back.set(true);
    steps(&mut h, 6);
    assert!(at_home(&h) && !told.held.get());
    touch(&mut h, "Stock");
    wait(&mut h, "the first report again", |h| path(h) == "Stock.pbix");
    steps(&mut h, 12);
    let now = (read(&h), h.state().phone.zoom);
    assert!(
        (now.0[0] - left.0[0]).length() < 0.02 && now.1 == left.1,
        "{now:?} for {left:?}"
    );
}

#[test]
fn back_and_escape_leave_the_home_for_the_report_under_it_and_a_turned_phone_stays_in_it() {
    let many: Vec<String> = (0..30).map(|i| format!("Report {i:02}.pbix")).collect();
    let mut ids: Vec<&str> = many.iter().map(String::as_str).collect();
    ids.push("Stock.pbix");
    let (mut h, told) = reader(of(&ids));
    touch(&mut h, "Reports");
    finger(&mut h, pos2(150.0, 600.0), vec2(0.0, -400.0));
    steps(&mut h, 60);
    let seen = |h: &Harness<'_, App>| find(h, "Report 05").unwrap().min.y;
    let y = seen(&h);
    assert!(y < 300.0, "{y}");
    turn_to(&mut h, LYING);
    assert!(at_home(&h));
    let first = find(&h, "Report 0").unwrap();
    assert!(first.min.y < LYING.y);
    turn_to(&mut h, UPRIGHT);
    assert!((seen(&h) - y).abs() < 110.0, "{} for {y}", seen(&h));
    let y = seen(&h);
    told.back.set(true);
    steps(&mut h, 6);
    assert!(!at_home(&h) && path(&h) == "Stock.pbix");
    // the list is where it was
    touch(&mut h, "Reports");
    assert!((seen(&h) - y).abs() < 1.0, "{} for {y}", seen(&h));
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(!at_home(&h));
}

#[test]
fn the_pinned_ones_come_first_then_the_last_opened() {
    let (mut h, _) = reader(of(&["A.pbix", "B.pbix", "C.pbix", "Stock.pbix"]));
    touch(&mut h, "Reports");
    // the one shown is the last opened
    assert!(below(&h, "Stock", "A"));
    assert!(find(&h, "Pin C").is_some());
    touch(&mut h, "Pin C");
    assert!(below(&h, "C", "Stock") && below(&h, "Stock", "A"));
    for heading in ["Pinned", "Last opened", "Other reports"] {
        assert_eq!(h.get_by_label(heading).accesskit_node().role(), Role::Heading);
    }
    touch(&mut h, "Unpin C");
    assert!(below(&h, "Stock", "C"));
}

#[test]
fn more_than_seven_reports_have_a_search() {
    let names = ["A", "B", "C", "D", "E", "F", "Stock"].map(|n| format!("{n}.pbix"));
    let mut ids: Vec<&str> = names.iter().map(String::as_str).collect();
    let search = "Search for a report";
    let (mut h, _) = reader(of(&ids));
    touch(&mut h, "Reports");
    assert!(h.query_by_label(search).is_none());
    ids.push("north/Sales.pbix");
    let (mut h, _) = reader(of(&ids));
    touch(&mut h, "Reports");
    h.get_by_label(search).focus();
    steps(&mut h, 2);
    h.get_by_label(search).type_text("NORTH");
    steps(&mut h, 4);
    assert!(find(&h, "Sales").is_some() && find(&h, "A,").is_none());
    h.get_by_label(search).type_text("x");
    steps(&mut h, 4);
    assert!(h.query_by_label("No report named NORTHx").is_some());
}

#[test]
fn no_home_where_none_is_due() {
    // one report, an editor, a frame, a window wider than a phone
    let (h, _) = reader(of(&["Stock.pbix"]));
    assert!(find(&h, "Reports").is_none());
    let (mut h, told) = phone("en-US", UPRIGHT, "owner", "Stock.pbix", Ok(of(&THREE)));
    assert!(find(&h, "Reports").is_none() && told.asked.borrow().is_empty());
    // (in the reading view too, which shows their own session)
    h.state_mut().chrome = crate::reading::Chrome::Viewer;
    steps(&mut h, 6);
    assert!(find(&h, "Reports").is_none() && told.asked.borrow().is_empty());
    let (h, told) = phone(
        "en-US",
        vec2(1100.0, 800.0),
        "reader",
        "Stock.pbix",
        Ok(of(&THREE)),
    );
    assert!(find(&h, "Reports").is_none() && told.asked.borrow().is_empty());
    let (mut h, _) = reader(of(&THREE));
    h.state_mut().chrome = crate::reading::Chrome::Report {
        tabs: true,
        fixed: true,
    };
    steps(&mut h, 4);
    assert!(find(&h, "Reports").is_none());
}

#[test]
fn a_list_that_cannot_be_read_and_a_report_that_does_not_open_say_so() {
    let (mut h, told) = phone(
        "en-US",
        UPRIGHT,
        "reader",
        "Stock.pbix",
        Err("the disk is gone".into()),
    );
    touch(&mut h, "Reports");
    assert!(h.query_by_label("The list of reports cannot be read").is_some());
    assert!(h.query_by_label("the disk is gone").is_some());
    *told.list.borrow_mut() = Some(Ok(of(&THREE)));
    touch(&mut h, "Try again");
    assert!(h.query_by_label("The list of reports cannot be read").is_none());
    told.refuses.set(true);
    touch(&mut h, "Budget");
    steps(&mut h, 6);
    assert!(at_home(&h) && h.state().error.is_none());
    assert!(h.query_by_label("This report cannot be opened").is_some());
    // the report under it is there all the same
    touch(&mut h, "Back to report");
    assert!(!at_home(&h) && path(&h) == "Stock.pbix");
}

#[test]
fn a_server_where_nothing_is_open_opens_on_its_reports() {
    let (mut h, told) = phone("en-US", UPRIGHT, "reader", "", Ok(of(&THREE)));
    assert!(at_home(&h) && !told.held.get());
    assert!(find(&h, "Back to report").is_none());
    touch(&mut h, "Budget");
    wait(&mut h, "the report", |h| path(h) == "Budget.pbix");
    steps(&mut h, 6);
    assert!(!at_home(&h) && find(&h, "Reports").is_some());
}

#[test]
fn a_picture_is_asked_once_and_only_for_a_report_in_sight() {
    let mut list = of(&THREE);
    for (i, r) in list.reports.iter_mut().enumerate() {
        r.picture = (i != 1).then(|| format!("a{i}"));
    }
    list.reports.extend((0..30).map(|i| Report {
        picture: Some(format!("b{i}")),
        ..report(&format!("Z{i}.pbix"))
    }));
    let (mut h, told) = reader(list);
    assert!(told.pictures.borrow().is_empty());
    touch(&mut h, "Reports");
    steps(&mut h, 30);
    let asked = told.pictures.borrow().clone();
    assert!(asked.contains(&"a0".to_string()) && asked.len() < 14, "{asked:?}");
    let mut once = asked.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), asked.len());
}

#[test]
fn no_control_of_the_home_crosses_another_and_a_thumb_reaches_each() {
    let long = "north/Analyse détaillée des ventes au détail par magasin et par semaine.pbix";
    let ids = [
        "A.pbix",
        "B.pbix",
        long,
        "D.pbix",
        "E.pbix",
        "F.pbix",
        "G.pbix",
        "Stock.pbix",
    ];
    for lang in crate::i18n::Lang::all().into_iter().filter(|l| !l.needs_face()) {
        for size in [vec2(360.0, 740.0), UPRIGHT, LYING] {
            let (mut h, _) = phone(lang.tag(), size, "reader", "Stock.pbix", Ok(of(&ids)));
            crate::phone_home::open(h.state_mut(), &egui::Context::default());
            steps(&mut h, 8);
            let what = format!("{} {size:?}", lang.tag());
            let whole = Rect::from_min_size(Pos2::ZERO, size);
            let all: Vec<_> = drawn(&h, whole)
                .into_iter()
                .filter(|x| x.0 != Role::Label && whole.contains_rect(x.2))
                .collect();
            assert!(all.len() > 5, "{what}: {all:?}");
            none_cross(&what, &all, whole);
            thumbs(&what, &all);
        }
    }
}

#[test]
fn the_words_of_the_home_open_and_pin_its_reports() {
    use crate::outline::{Follower, operate};
    let (mut h, _) = reader(of(&THREE));
    let mut words = Follower::default();
    let o = words.changed(h.state()).unwrap();
    let way = o.pages.iter().find(|p| p.label == "Reports").unwrap().clone();
    operate(h.state_mut(), way.action);
    steps(&mut h, 6);
    let o = words.changed(h.state()).unwrap();
    assert_eq!(o.title, "Reports");
    let names: Vec<&str> = o.visuals.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(names, ["Stock", "Budget", "Sales of the shops"]);
    assert_eq!(
        o.visuals[0].text.as_deref(),
        Some("Data read today at 7:40 AM. Open now")
    );
    let [open, pin] = &o.visuals[2].levels[..] else {
        panic!("{o:?}")
    };
    operate(h.state_mut(), pin.action.clone());
    let o = words.changed(h.state()).unwrap();
    assert_eq!(o.visuals[0].label, "Sales of the shops");
    assert_eq!(o.visuals[0].levels[1].label, "Unpin Sales of the shops");
    operate(h.state_mut(), open.action.clone());
    wait(&mut h, "the report", |h| {
        path(h) == "north/Sales of the shops.pbix"
    });
    steps(&mut h, 4);
    assert!(!at_home(&h));
}

#[test]
fn a_list_from_the_server_is_read_as_untrusted() {
    let body = json!({"more": true, "reports": [
        {"id": "a/b.pbix", "name": "b", "folder": "a", "refreshed": null, "picture": "../x", "known": true},
        {"id": "../c.pbix", "name": "c"}, {"id": "/d.pbix"}, {"name": "e"}, 3,
        {"id": "f.pbip", "name": " ", "picture": "0a"}]});
    let list = List::read(body.to_string().as_bytes()).unwrap();
    let ids: Vec<_> = list
        .reports
        .iter()
        .map(|r| (r.id.as_str(), r.name.as_str()))
        .collect();
    assert_eq!(ids, [("a/b.pbix", "b"), ("f.pbip", "f.pbip")]);
    assert!(list.more && list.reports[0].picture.is_none() && list.reports[1].picture.is_some());
    assert!(List::read(b"<html>").is_err() && List::read(b"{}").is_err());
}

/// Share gives the address of the report shown, with no token, and says that its reader signs in.
#[test]
fn share_copies_the_address_of_the_report() {
    let (mut h, _) = reader(of(&THREE));
    let app = h.state_mut();
    let all = crate::reading::shared(app);
    assert_eq!(all[0].0, crate::reading::Share::Address, "{all:?}");
    crate::reading::share(app, crate::reading::Share::Address);
    let link = app.copy_out.clone().unwrap();
    assert_eq!(link, "https://bi.example.com/w/shops/view/app/?report=Stock.pbix");
    assert!(app.status.contains("signs in"), "{}", app.status);
}

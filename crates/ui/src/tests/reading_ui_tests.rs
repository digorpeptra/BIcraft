//! The reading views (`crate::reading`, gap G162): a server's reader gets the viewer, with the
//! report and its reader tools and no editing control; an editor switches to it and back; the
//! report-only view an embedding page asks for shows the page alone, its tabs optional, and the
//! report still works there.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps, wait};
use super::bookmarks_ui_tests::{
    active_page, click_with, has_item, slicer_and_card, slicer_item, slicer_session,
};
use super::canvas_ui_tests::key;
use super::harness;
use crate::App;
use crate::reading::Chrome;
use crate::shell::{Caps, Shell};
use crate::source::{Running, Update};

/// The shop with a slicer and a card on its first page, a second page "Detail", and a bookmark
/// "On detail" that shows the second page.
pub(super) fn reading_session() -> Session {
    let mut s = slicer_session();
    let pages: Vec<String> = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.name.clone())
        .collect();
    s.execute("page.set_active", &json!({"page": pages[1]})).unwrap();
    s.execute(
        "bookmark.capture",
        &json!({"display_name": "On detail", "current_page": true}),
    )
    .unwrap();
    s.execute("page.set_active", &json!({"page": pages[0]})).unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The window on the reading session, `set` applied before it opens.
fn open(set: impl FnOnce(&mut App)) -> Harness<'static, App> {
    open_with(engine_shell(Caps::DESKTOP, reading_session), set)
}

/// The window on the reading session as a server's reader: its source says so first
/// (`Update::Connected`), as the browser's and the desktop's server sources do.
fn open_as_reader() -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::DESKTOP, reading_session);
    let start = std::mem::replace(&mut shell.start_source, Box::new(|_, _| Running::Failed));
    shell.start_source = Box::new(move |o, link| {
        link.send(Update::Connected {
            access: "reader".into(),
        });
        start(o, link)
    });
    open_with(shell, |_| {})
}

fn open_with(shell: Shell, set: impl FnOnce(&mut App)) -> Harness<'static, App> {
    let mut app = App::new("en-US", shell).with_sync_render();
    set(&mut app);
    app.open_path(Path::new("reading.pbip"));
    let mut h = harness(app, (1600.0, 860.0));
    wait(&mut h, "the page drawn", |h| {
        h.state().shown.is_some() && h.state().placed.is_some()
    });
    h
}

/// The page names of the snapshot, in order, with their tab labels.
fn pages(h: &Harness<'_, App>) -> Vec<(String, String)> {
    crate::page_tabs::tab_pages(&h.state().loaded.as_ref().unwrap().snap)
        .into_iter()
        .map(|p| (p.name, p.label))
        .collect()
}

/// The editing controls no reading view shows: the ribbon's tabs, the File view, the command
/// palette, the editing panes and the page tabs' New page.
const EDITING: [&str; 12] = [
    "File",
    "Home",
    "Insert",
    "Modeling",
    "Add bookmark",
    "Update bookmark",
    "Open the Data pane",
    "Open the Visualizations pane",
    "Open the Selection pane",
    "Open the Sync slicers pane",
    "New page",
    "Search commands (Ctrl+Shift+P)",
];

fn no_editing_control(h: &Harness<'_, App>) {
    for label in EDITING {
        assert!(h.query_by_label(label).is_none(), "`{label}` is shown");
    }
}

/// A slicer click filters the card: the report works in this view.
fn slicer_filters(h: &mut Harness<'static, App>) {
    wait(h, "the slicer's items drawn", |h| has_item(h, "Toys"));
    let at = slicer_item(h, "Toys");
    click_with(h, at, Modifiers::NONE);
    wait(h, "Toys selected", |h| {
        slicer_and_card(h) == (json!(["Toys"]), json!([[5]]))
    });
}

#[test]
fn a_reader_gets_the_viewer_with_no_editing_control_and_the_report_works() {
    let mut h = open_as_reader();
    steps(&mut h, 4);
    assert_eq!(h.state().access.as_deref(), Some("reader"));
    assert_eq!(h.state().chrome, Chrome::Viewer);
    no_editing_control(&h);
    // a reader cannot go back to the editor
    assert!(h.query_by_label("Edit report").is_none());
    // the reader's tools
    for label in [
        "Filters",
        "Bookmarks",
        "View as",
        "Export to PDF",
        "Print",
        "Report only",
    ] {
        // (Filters is also the open pane's title)
        assert!(h.query_all_by_label(label).next().is_some(), "no `{label}`");
    }
    // the slicer filters the page
    slicer_filters(&mut h);
    // a bookmark shows its page, on the reader's own view
    h.get_by_label("Bookmarks").click();
    steps(&mut h, 4);
    assert!(h.state().prefs.panes.bookmarks);
    no_editing_control(&h);
    h.get_by_label("On detail").click();
    steps(&mut h, 4);
    h.get_by_label("View bookmark").click();
    let detail = pages(&h)[1].0.clone();
    wait(&mut h, "the bookmark's page", |h| active_page(h) == detail);
    assert_eq!(h.state().last_action.clone().unwrap()["action"], "bookmark");
    // a page tab shows its page
    let (first, label) = pages(&h)[0].clone();
    h.get_by_label(&label).click();
    wait(&mut h, "the first page", |h| active_page(h) == first);
    // no report edit was sent
    let edits: Vec<&str> = h
        .state()
        .sent
        .iter()
        .map(|c| c.id)
        .filter(|id| !id.ends_with(".get") && !id.ends_with(".values") && *id != "bookmark.list")
        .collect();
    assert_eq!(edits, Vec::<&str>::new());
}

/// An embed token revoked, or a reader's session ended (`Update::Ended`): nothing of the report
/// stays on screen or in the window's state, the words say so in a live region, and a source
/// that connects again (a renewed token) brings the report back.
#[test]
fn ended_access_takes_the_report_away_and_says_so_until_it_comes_back() {
    for (lang, title) in [
        ("en-US", "Your access to this report has ended"),
        ("fr-FR", "Votre accès à ce rapport a pris fin"),
    ] {
        let links: std::rc::Rc<std::cell::RefCell<Option<crate::source::Link>>> = Default::default();
        let keep = std::rc::Rc::clone(&links);
        let mut shell = engine_shell(Caps::BROWSER, reading_session);
        shell.start_source = Box::new(move |_, link| {
            *keep.borrow_mut() = Some(link);
            struct Idle;
            impl crate::source::Driver for Idle {
                fn request(&self, _: crate::source::Request) {}
            }
            Running::Driven(Box::new(Idle))
        });
        let send = |u| links.borrow().as_ref().unwrap().send(u);
        let snapshot = || {
            send(Update::Connected {
                access: "reader".into(),
            });
            send(Update::Snapshot(crate::source::Loaded {
                snap: std::sync::Arc::new(reading_session().snapshot()),
                assets: Default::default(),
                seq: 1,
            }));
        };
        let mut app = App::new(lang, shell).with_sync_render();
        app.chrome = Chrome::Report {
            tabs: true,
            fixed: true,
        };
        app.open_path(Path::new("reading.pbip"));
        let mut h = harness(app, (900.0, 600.0));
        wait(&mut h, "the source started", |_| links.borrow().is_some());
        snapshot();
        wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
        let tab = pages(&h)[1].1.clone();
        h.get_by_label(&tab);

        // a network failure is an error over the last drawing
        send(Update::Error("cannot reach the server".into()));
        steps(&mut h, 3);
        assert!(h.state().loaded.is_some() && h.query_by_label_contains(title).is_none());

        send(Update::Ended);
        steps(&mut h, 3);
        assert!(h.query_by_label(&tab).is_none(), "a page tab stays");
        assert!(h.query_by_label_contains("cannot reach").is_none());
        let s = h.state();
        assert!(s.loaded.is_none() && s.shown.is_none() && s.placed.is_none());
        let said = h
            .get_all_by_label_contains(title)
            .find(|n| n.accesskit_node().live() == egui::accesskit::Live::Polite);
        assert!(said.is_some(), "not in a live region");

        snapshot();
        wait(&mut h, "the report back", |h| h.state().shown.is_some());
        h.get_by_label(&tab);
        assert!(h.query_by_label_contains(title).is_none());
    }
}

/// A server that lost a frame's view (a restart) opens another, which is on the report's own page:
/// the frame asks for the page its reader was on, and never says that the access ended.
#[test]
fn a_view_opened_in_place_of_a_lost_one_goes_back_to_the_page_shown() {
    let links: std::rc::Rc<std::cell::RefCell<Option<crate::source::Link>>> = Default::default();
    let asked: std::rc::Rc<std::cell::RefCell<Vec<serde_json::Value>>> = Default::default();
    let (keep, to) = (links.clone(), asked.clone());
    let mut shell = engine_shell(Caps::BROWSER, reading_session);
    shell.start_source = Box::new(move |_, link| {
        *keep.borrow_mut() = Some(link);
        struct Asked(std::rc::Rc<std::cell::RefCell<Vec<serde_json::Value>>>);
        impl crate::source::Driver for Asked {
            fn request(&self, r: crate::source::Request) {
                if let crate::source::Request::Interact(a) = r {
                    self.0.borrow_mut().push(a);
                }
            }
        }
        Running::Driven(Box::new(Asked(to.clone())))
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.chrome = Chrome::Report {
        tabs: true,
        fixed: true,
    };
    app.open_path(Path::new("reading.pbip"));
    let mut h = harness(app, (900.0, 600.0));
    wait(&mut h, "the source started", |_| links.borrow().is_some());
    let send = |u| links.borrow().as_ref().unwrap().send(u);
    let mut s = reading_session();
    let mut snapshot = |page: usize| {
        let name = s.report.as_ref().unwrap().pages[page].name.clone();
        s.execute("page.set_active", &json!({"page": name})).unwrap();
        send(Update::Snapshot(crate::source::Loaded {
            snap: std::sync::Arc::new(s.snapshot()),
            assets: Default::default(),
            seq: 1,
        }));
    };
    snapshot(1);
    wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
    let shown = active_page(&h);
    send(Update::Connected {
        access: "reader".into(),
    });
    send(Update::Reopened);
    snapshot(0);
    steps(&mut h, 3);
    assert_eq!(
        asked.borrow().last(),
        Some(&json!({"action": "page", "page": shown}))
    );
    assert!(h.query_by_label_contains("has ended").is_none());
}

/// In a frame Tab goes through the visuals, then the page tabs, and there the page's shell lets the
/// browser take the focus out; Shift+Tab goes back the same way. A frame that shows no control holds
/// nobody.
#[test]
fn tab_goes_through_a_frame_and_out_of_it() {
    let mut h = open(|app| {
        app.chrome = Chrome::Report {
            tabs: true,
            fixed: true,
        };
    });
    let leaves = |h: &Harness<'static, App>, back| crate::keyboard::leaves(h.state(), back);
    let on_visual = |h: &Harness<'static, App>| crate::visual_focus::focused(h.state(), &h.ctx).is_some();
    let on_tab = |h: &Harness<'static, App>, i: usize| h.get_by_label(&pages(h)[i].1).is_focused();
    steps(&mut h, 2);
    assert!(leaves(&h, true) && !leaves(&h, false), "nothing focused yet");
    let walk = |h: &mut Harness<'static, App>, back: bool| {
        let shift = Modifiers {
            shift: back,
            ..Modifiers::NONE
        };
        let mut visits = Vec::new();
        for _ in 0..30 {
            if leaves(h, back) && !visits.is_empty() {
                return visits;
            }
            key(h, Key::Tab, shift);
            steps(h, 2);
            visits.push((on_visual(h), on_tab(h, 0), on_tab(h, 1)));
        }
        panic!("Tab never leaves: {visits:?}");
    };
    let there = walk(&mut h, false);
    let first = |v: &[(bool, bool, bool)]| v.iter().position(|v| v.0).unwrap();
    assert!(
        there.iter().filter(|v| v.0).count() >= 2,
        "both visuals: {there:?}"
    );
    assert!(first(&there) < there.iter().position(|v| v.1).unwrap());
    assert!(there.last().unwrap().2, "the last tab is last: {there:?}");
    let back = walk(&mut h, true);
    assert_eq!(back.len() + 1, there.len(), "the same way: {back:?}");
    assert!(back.iter().position(|v| v.1).unwrap() < first(&back));
    // the focus out, then in again: from the start
    let ctx = h.ctx.clone();
    crate::keyboard::left(h.state_mut(), &ctx);
    steps(&mut h, 2);
    key(&mut h, Key::Tab, Modifiers::NONE);
    steps(&mut h, 2);
    assert!(leaves(&h, true));

    h.state_mut().ended = true;
    steps(&mut h, 3);
    assert!(leaves(&h, true) && leaves(&h, false), "nothing to hold");
    // the window that is not a frame's keeps Tab in its sections
    h.state_mut().ended = false;
    h.state_mut().chrome = Chrome::Viewer;
    steps(&mut h, 3);
    assert!(!leaves(&h, true) && !leaves(&h, false));
}

#[test]
fn an_editor_switches_to_the_viewer_and_back() {
    let mut h = open(|_| {});
    assert_eq!(h.state().chrome, Chrome::Full);
    h.get_by_label("Home");
    h.get_by_label("View").click();
    steps(&mut h, 4);
    h.get_by_label("Reading view").click();
    steps(&mut h, 4);
    assert_eq!(h.state().chrome, Chrome::Viewer);
    no_editing_control(&h);
    // the canvas is a reader's: no editing command can run
    assert!(crate::ribbon::state(h.state(), "visual.move").is_err());
    h.get_by_label("Edit report").click();
    steps(&mut h, 4);
    assert_eq!(h.state().chrome, Chrome::Full);
    h.get_by_label("Home");
    assert!(crate::ribbon::state(h.state(), "visual.move").is_ok());
}

#[test]
fn the_report_only_view_shows_the_page_alone_and_works() {
    let mut h = open(|app| {
        app.chrome = Chrome::Report {
            tabs: true,
            fixed: true,
        };
        app.start_page = Some("detail".into());
    });
    // the page the URL named, by display name ignoring case
    let detail = pages(&h)[1].0.clone();
    wait(&mut h, "the start page", |h| active_page(h) == detail);
    no_editing_control(&h);
    // no toolbar, pane or status bar either; no way out of a view the URL chose
    for label in [
        "Filters",
        "Bookmarks",
        "Export to PDF",
        "Open the Filters pane",
        "Leave report only",
    ] {
        assert!(h.query_by_label(label).is_none(), "`{label}` is shown");
    }
    // the page tabs: the keyboard reaches them, Enter shows a page
    let (first, label) = pages(&h)[0].clone();
    let mut reached = false;
    for _ in 0..40 {
        key(&mut h, Key::Tab, Modifiers::NONE);
        if h.get_by_label(&label).is_focused() {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached the page tab `{label}`");
    key(&mut h, Key::Enter, Modifiers::NONE);
    wait(&mut h, "the first page", |h| active_page(h) == first);
    // the report works
    slicer_filters(&mut h);
    assert_eq!(
        h.state().chrome,
        Chrome::Report {
            tabs: true,
            fixed: true
        }
    );
}

#[test]
fn the_report_only_view_without_tabs_and_its_way_out_on_the_desktop() {
    let mut h = open(|app| {
        app.chrome = Chrome::Report {
            tabs: false,
            fixed: false,
        };
    });
    let label = pages(&h)[1].1.clone();
    assert!(h.query_by_label(&label).is_none(), "page tabs shown");
    no_editing_control(&h);
    // Esc goes back to the full app
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(h.state().chrome, Chrome::Full);
    h.get_by_label("Home");
}

/// What the browser's hidden copy says to a screen reader (`crate::outline`): the page, its
/// visuals named as the keyboard visits them, the values drawn, formatted; given again only when
/// the window changes; nothing of the report once the access has ended, and nothing in the
/// editing app.
#[test]
fn the_outline_says_what_the_page_draws() {
    let mut h = open_as_reader();
    let fonts = crate::pages::font_book();
    let o = crate::outline::outline(h.state(), &fonts);
    assert_eq!(o.title, crate::visual_focus::page_label(h.state()));
    let (_, stops) = crate::visual_focus::order(h.state()).unwrap();
    let labels: Vec<&String> = o.visuals.iter().map(|v| &v.label).collect();
    assert_eq!(labels, stops.iter().map(|s| &s.label).collect::<Vec<_>>());
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let drawn = |ty: &str| {
        let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let v = visuals.iter().find(|v| v["type"] == ty).unwrap();
        let i = stops.iter().position(|s| v["name"] == s.name.as_str()).unwrap();
        (v["data"].clone(), o.visuals[i].values.clone().unwrap())
    };
    let slicer = o.visuals.iter().find(|v| !v.items.is_empty()).unwrap();
    let names: Vec<_> = slicer.items.iter().map(|i| i.label.as_str()).collect();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let raw = visuals.iter().find(|v| v["type"] == "slicer").unwrap()["data"]["rows"].clone();
    let raw: Vec<_> = raw
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap())
        .collect();
    assert!(names.len() > 1);
    assert_eq!(names, raw);
    let (data, card) = drawn("card");
    assert_eq!(card.columns.len(), data["columns"].as_array().unwrap().len());
    assert!(card.rows[0].iter().all(|c| !c.is_empty()), "{card:?}");

    let mut f = crate::outline::Follower::default();
    assert_eq!(f.changed(h.state()), Some(o));
    assert_eq!(f.changed(h.state()), None);
    h.state_mut().error = Some("cannot reach the server".into());
    let said = f.changed(h.state()).unwrap();
    assert!(said.message.contains("cannot reach") && !said.visuals.is_empty());
    h.state_mut().ended = true;
    let ended = f.changed(h.state()).unwrap();
    assert!(ended.visuals.is_empty() && ended.message.contains("has ended"));
    h.state_mut().ended = false;
    h.state_mut().chrome = Chrome::Full;
    let editing = f.changed(h.state()).unwrap();
    assert!(editing.title.is_empty() && editing.visuals.is_empty());
}

/// The words' controls do what a click does: an item of the slicer filters the page and says that
/// it is on under the same key, a page tab shows its page.
#[test]
fn the_outlines_controls_operate_the_report() {
    let mut h = open_as_reader();
    let fonts = crate::pages::font_book();
    let toys = |h: &Harness<'_, App>| {
        let o = crate::outline::outline(h.state(), &fonts);
        let items = o.visuals.into_iter().flat_map(|v| v.items);
        items.into_iter().find(|i| i.label == "Toys").unwrap()
    };
    let before = toys(&h);
    assert!(!before.on);
    crate::outline::operate(h.state_mut(), before.action.clone());
    wait(&mut h, "Toys selected", |h| {
        slicer_and_card(h) == (json!(["Toys"]), json!([[5]]))
    });
    let after = toys(&h);
    assert!(after.on && after.key == before.key);

    let o = crate::outline::outline(h.state(), &fonts);
    let on: Vec<bool> = o.pages.iter().map(|p| p.on).collect();
    assert_eq!(on, [true, false]);
    let detail = pages(&h)[1].0.clone();
    crate::outline::operate(h.state_mut(), o.pages[1].action.clone());
    wait(&mut h, "the second page", |h| active_page(h) == detail);
    assert!(crate::outline::outline(h.state(), &fonts).pages[1].on);
    // nothing to operate once the access has ended, nor pages where the view hides their tabs
    h.state_mut().chrome = Chrome::Report {
        tabs: false,
        fixed: true,
    };
    assert!(crate::outline::outline(h.state(), &fonts).pages.is_empty());
    h.state_mut().ended = true;
    let first = o.pages[0].action.clone();
    crate::outline::operate(h.state_mut(), first);
    steps(&mut h, 4);
    assert_eq!(h.state().last_action.clone().unwrap()["page"], json!(detail));
}

/// A server that keeps what its readers leave (`view.kept`) gives them a way back to the
/// report's own state, and says when a view opened as they left it: in the viewer and in the
/// report-only view, which has no other toolbar.
#[test]
fn a_view_shown_as_the_reader_left_it_says_so_and_can_be_reset() {
    let set = |h: &mut Harness<'static, App>, kept: serde_json::Value| {
        let loaded = h.state_mut().loaded.as_mut().unwrap();
        std::sync::Arc::make_mut(&mut loaded.snap)["view"]["kept"] = kept;
        steps(h, 3);
    };
    let left = "Shown as you left it";
    let mut h = open_as_reader();
    // nothing is kept here: no button
    assert!(h.query_by_label("Reset view").is_none());
    set(&mut h, json!({"changed": false, "restored": false}));
    assert!(h.get_by_label("Reset view").accesskit_node().is_disabled());
    assert!(h.query_by_label(left).is_none());
    for chrome in [
        Chrome::Viewer,
        Chrome::Report {
            tabs: false,
            fixed: true,
        },
    ] {
        h.state_mut().chrome = chrome;
        set(&mut h, json!({"changed": true, "restored": true}));
        let said = h.get_by_label(left).accesskit_node().live();
        assert_eq!(said, egui::accesskit::Live::Polite);
        h.state_mut().last_action = None;
        h.get_by_label("Reset view").click();
        wait(&mut h, "the reset", |h| {
            h.state().last_action == Some(json!({"action": "reset"}))
        });
        steps(&mut h, 4);
    }
}

/// Values cut short say of how many rows they are the first, unless the result only says that it
/// has more rows than it counted.
#[test]
fn the_outline_counts_no_row_the_result_did_not_count() {
    let mut h = open_as_reader();
    let fonts = crate::pages::font_book();
    let mut cut = |counts: serde_json::Value| {
        let loaded = h.state_mut().loaded.as_mut().unwrap();
        let mut snap = (*loaded.snap).clone();
        let visuals = snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap();
        let data = &mut visuals.iter_mut().find(|v| v["type"] == "slicer").unwrap()["data"];
        for (k, n) in counts.as_object().unwrap() {
            data[k.as_str()] = n.clone();
        }
        loaded.snap = std::sync::Arc::new(snap);
        let cuts = crate::outline::outline(h.state(), &fonts).visuals;
        let mut cuts = cuts.into_iter().filter_map(|v| v.cut);
        (cuts.next(), cuts.next())
    };
    let (said, other) = cut(json!({"total_rows": 7000, "total_rows_over": null}));
    assert!(said.unwrap().contains("7000") && other.is_none());
    let (said, _) = cut(json!({"total_rows": null, "total_rows_over": 7000}));
    let said = said.unwrap();
    assert!(said.starts_with("The first ") && !said.contains("700"), "{said}");
}

/// The reading views from the keyboard: Ctrl+Right enters a focused slicer's items, Space picks
/// one, Escape comes back to the slicer and then to the page; what changed is said in a live
/// region, which the report-only view has too.
#[test]
fn a_reader_picks_a_slicers_item_from_the_keyboard() {
    let report = Chrome::Report {
        tabs: true,
        fixed: true,
    };
    for chrome in [Chrome::Viewer, report] {
        let mut h = open(|app| app.chrome = chrome);
        wait(&mut h, "the slicer's items drawn", |h| has_item(h, "Toys"));
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        let slicer = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "slicer")
            .and_then(|v| v["name"].as_str())
            .unwrap()
            .to_string();
        let on_slicer = crate::visual_focus::id(&slicer);
        h.state_mut().keyboard.keyboard = true;
        h.ctx.memory_mut(|m| m.request_focus(on_slicer));
        steps(&mut h, 3);
        // the keys that go inside are said while the focus is on it, nothing else on the page tells them
        let told = |h: &Harness<'_, App>| {
            h.root().children_recursive().any(|n| {
                let said = n.accesskit_node().description();
                said.is_some_and(|d| d.contains("goes into this visual"))
            })
        };
        assert!(told(&h), "{chrome:?}");
        key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
        steps(&mut h, 3);
        assert!(!told(&h), "{chrome:?}: inside already");
        let item = |h: &Harness<'_, App>| {
            h.root()
                .children_recursive()
                .find(|n| n.accesskit_node().is_focused())
                .and_then(|n| n.accesskit_node().label())
        };
        for _ in 0..6 {
            if item(&h).as_deref() == Some("Toys") {
                break;
            }
            key(&mut h, Key::ArrowDown, Modifiers::NONE);
            steps(&mut h, 3);
        }
        key(&mut h, Key::Space, Modifiers::NONE);
        wait(&mut h, "Toys selected", |h| {
            slicer_and_card(h) == (json!(["Toys"]), json!([[5]]))
        });
        steps(&mut h, 4);
        let said = h.root().children_recursive().any(|n| {
            let a = n.accesskit_node();
            a.role() == egui::accesskit::Role::Status && a.label().is_some_and(|l| l == "Toys: selected")
        });
        assert!(said, "{chrome:?}: {:?}", h.state().status);
        key(&mut h, Key::Escape, Modifiers::NONE);
        steps(&mut h, 3);
        assert!(h.ctx.memory(|m| m.has_focus(on_slicer)), "back on the slicer");
        key(&mut h, Key::Escape, Modifiers::NONE);
        steps(&mut h, 3);
        assert!(!h.ctx.memory(|m| m.has_focus(on_slicer)), "then on the page");
    }
}

/// What a page writes under a visual of its amounts past the largest one is in its description too, after its alt text,
/// and in the page's words.
#[test]
fn an_amount_past_the_largest_one_is_in_the_visuals_description() {
    let mut h = open_as_reader();
    let fonts = crate::pages::font_book();
    let loaded = h.state_mut().loaded.as_mut().unwrap();
    let mut snap = (*loaded.snap).clone();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap();
    let slicer = visuals.iter_mut().find(|v| v["type"] == "slicer").unwrap();
    slicer["alt_text"] = json!("Sales by region");
    slicer["data"]["past_currency"] = json!(["Total"]);
    let name = slicer["name"].as_str().unwrap().to_string();
    loaded.snap = std::sync::Arc::new(snap);
    let words = crate::outline::outline(h.state(), &fonts).visuals;
    let said: Vec<String> = words.into_iter().filter_map(|v| v.alt).collect();
    assert!(
        matches!(said.as_slice(), [one] if one.starts_with("Sales by region. Total — Past the largest amount")),
        "{said:?}"
    );
    steps(&mut h, 3);
    let id = crate::visual_focus::id(&name);
    h.ctx.memory_mut(|m| m.request_focus(id));
    steps(&mut h, 3);
    let described = |n: &egui_kittest::Node<'_>| {
        let d = n.accesskit_node().data().description().map(str::to_string);
        d.is_some_and(|d| d.contains("Past the largest amount"))
    };
    assert_eq!(h.root().children_recursive().filter(described).count(), 1);
}

/// The point selected in a chart that a slicer then takes away still filters the page: the window says so in every
/// view, and clears it (gap G618).
#[test]
fn a_selected_point_no_longer_shown_is_said_and_cleared() {
    let session = || {
        let mut s = reading_session();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let card = json!({"page": page, "field": "Sales[Category]"});
        s.execute("page.filter", &card).unwrap();
        let chart = json!({"page": page, "visual_type": "clusteredColumnChart", "x": 20, "y": 200, "width": 300,
            "height": 200, "fields": [{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "[Total]"}]});
        let chart = s.execute("visual.add", &chart).unwrap()["visual"].clone();
        let select =
            json!({"action": "select", "page": page, "visual": chart, "point": [{"c": 0, "v": "Wheels"}]});
        s.execute("view.interact", &select).unwrap();
        s.dirty = false;
        s.report_dirty = false;
        s
    };
    for chrome in [Chrome::Full, Chrome::Viewer] {
        let mut h = open_with(engine_shell(Caps::DESKTOP, session), |a| a.chrome = chrome);
        let clear = "Clear the selection";
        assert!(h.query_by_label(clear).is_none(), "its mark is lit");
        // (the slicer lists the point's own category: the Filters pane changes it)
        let page = pages(&h)[0].0.clone();
        let toys = json!({"action": "filter", "page": page, "field": "Sales[Category]", "in": ["Toys"]});
        h.state_mut().interact(toys);
        wait(&mut h, "the banner", |h| h.query_by_label(clear).is_some());
        assert!(h.query_by_label_contains("“Wheels”").is_some());
        h.get_by_label(clear).click();
        wait(&mut h, "the card of the slicer alone", |h| {
            h.query_by_label(clear).is_none() && slicer_and_card(h).1 == json!([[5]])
        });
    }
}

/// Where the window itself draws (the browser), a page brought far nearer is not drawn whole: a picture of the
/// window's size stands for it, and the part in sight is drawn sharp once it rests, wherever it is scrolled; for a
/// reader and in the editor.
#[test]
fn a_page_brought_nearer_is_drawn_where_it_is_in_sight() {
    for chrome in [Chrome::Viewer, Chrome::Full] {
        brought_nearer(chrome);
    }
}

fn brought_nearer(chrome: Chrome) {
    let mut h = open(|a| a.chrome = chrome);
    let pages = crate::pages::Pages::in_the_window(crate::pages::font_book());
    h.state_mut().pages = Some(pages);
    let drawn = |h: &Harness<'_, App>| {
        let img = h.state().shown.as_ref().unwrap().1.as_ref().unwrap().clone();
        u64::from(img.width) * u64::from(img.height)
    };
    // (the editor's panes stand beside the page)
    let room = |h: &Harness<'_, App>| {
        let mut all = crate::keyboard::sections(h.state()).into_iter();
        let main = all.find(|(s, _)| *s == crate::keyboard::Section::Main);
        main.map_or(h.ctx.content_rect(), |(_, r)| r)
    };
    let sight = |h: &Harness<'_, App>| {
        let p = h.state().placed.unwrap();
        let seen = p.rect.intersect(room(h));
        egui::Rect::from_min_max(
            ((seen.min - p.rect.min) / p.zoom).to_pos2(),
            ((seen.max - p.rect.min) / p.zoom).to_pos2(),
        )
    };
    steps(&mut h, 20);
    assert!(h.state().near.part().is_none(), "a page that fits is drawn whole");
    h.state_mut().zoom_to(crate::app::ViewZoom::Percent(400));
    steps(&mut h, 20);
    let window = 1600 * 860;
    assert!(drawn(&h) < window, "{}", drawn(&h));
    let first = h.state().near.part().expect("no part drawn");
    let holds = |h: &Harness<'_, App>, part: egui::Rect| {
        // (the bars around the page are not the page's room)
        let s = sight(h);
        part.expand(1.0).contains(s.center()) && part.area() < 0.5 * 1280.0 * 720.0
    };
    assert!(holds(&h, first), "{first:?} for {:?}", sight(&h));
    // scrolled away: another part
    let at = h.state().placed.unwrap().rect.intersect(room(&h)).center();
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-900.0, -900.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    });
    steps(&mut h, 40);
    let then = h.state().near.part().unwrap();
    assert!(then != first && holds(&h, then), "{then:?} for {:?}", sight(&h));
    if chrome == Chrome::Full {
        // an edit: the part is drawn again, and a visual that is dragged is taken from it where it holds it
        let seq = h.state().loaded.as_ref().unwrap().seq;
        let page = self::pages(&h)[0].0.clone();
        let call = crate::actions::Call {
            id: "page.format",
            params: json!({"page": page, "background_color": "#FFEEDD"}),
        };
        h.state_mut().run(call, crate::app::Then::Nothing);
        wait(&mut h, "the edit", |h| {
            h.state().loaded.as_ref().unwrap().seq != seq
        });
        steps(&mut h, 20);
        let key = h.state().texture.as_ref().unwrap().0;
        let inside = then.shrink(then.width() / 4.0);
        let (_, uv) = h
            .state()
            .near
            .holding(&key, inside)
            .expect("the part is the old page's");
        assert!(uv.min.x > 0.0 && uv.max.x < 1.0 && uv.is_positive(), "{uv:?}");
        let past = then.translate(then.size());
        assert!(h.state().near.holding(&key, past).is_none());
    }
    // back to the whole page: no part is kept
    h.state_mut().zoom_to(crate::app::ViewZoom::FitPage);
    steps(&mut h, 20);
    assert!(h.state().near.part().is_none());
}

/// The data of the other pages, and what the checks found, come after the page shown: its picture stays the one
/// drawn; a value of its own draws it again.
#[test]
fn a_page_is_not_drawn_again_for_what_another_one_shows() {
    let links: std::rc::Rc<std::cell::RefCell<Option<crate::source::Link>>> = Default::default();
    let keep = links.clone();
    let mut shell = engine_shell(Caps::BROWSER, reading_session);
    shell.start_source = Box::new(move |_, link| {
        *keep.borrow_mut() = Some(link);
        struct Nothing;
        impl crate::source::Driver for Nothing {
            fn request(&self, _: crate::source::Request) {}
        }
        Running::Driven(Box::new(Nothing))
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("reading.pbip"));
    let mut h = harness(app, (900.0, 600.0));
    wait(&mut h, "the source started", |_| links.borrow().is_some());
    let mut s = reading_session();
    let send = |s: &Session, shown_page_only: bool| {
        let snap = s.snapshot_with(&bicraft_engine::SnapshotLimits {
            shown_page_only,
            validate: !shown_page_only,
            ..Default::default()
        });
        links
            .borrow()
            .as_ref()
            .unwrap()
            .send(Update::Snapshot(crate::source::Loaded {
                snap: std::sync::Arc::new(snap),
                assets: Default::default(),
                seq: 1,
            }));
    };
    let picture = |h: &Harness<'_, App>| {
        let (key, img) = h.state().shown.as_ref().unwrap();
        (key.seq, std::sync::Arc::as_ptr(img.as_ref().unwrap()))
    };
    send(&s, true);
    wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
    steps(&mut h, 3);
    let first = picture(&h);
    let loaded = |h: &Harness<'_, App>| h.state().loaded.as_ref().unwrap().seq;
    let before = loaded(&h);
    send(&s, false);
    wait(&mut h, "the rest", |h| loaded(h) > before);
    steps(&mut h, 3);
    let then = picture(&h);
    assert_eq!(then.1, first.1, "drawn again");
    assert_eq!(then.0, loaded(&h), "the picture is not the new snapshot's");
    // (the slicer of the page shown)
    let shown = &s.report.as_ref().unwrap().pages[0];
    let mut all = shown.visuals.iter();
    let slicer = all.find(|v| v.visual_type.as_deref() == Some("slicer")).unwrap();
    let (page, slicer) = (shown.name.clone(), slicer.name.clone());
    let toggle = json!({"action": "slicer_set", "page": page, "visual": slicer, "values": ["Toys"]});
    s.execute("view.interact", &toggle).unwrap();
    let before = loaded(&h);
    send(&s, false);
    wait(&mut h, "the slicer's snapshot", |h| loaded(h) > before);
    steps(&mut h, 3);
    assert_ne!(picture(&h).1, first.1, "the page shows what it did");
}

/// A server says that another program changed the file (G684): the window brings the changes in by itself, once
/// for each change, and says so; what cannot come in is asked about.
#[test]
fn a_file_changed_beside_the_server_is_brought_in() {
    use crate::source::{Driver, Link, Loaded, Request};
    use std::cell::RefCell;
    use std::rc::Rc;
    type Asked = Rc<RefCell<Vec<(u64, String)>>>;
    struct Notes(Asked);
    impl Driver for Notes {
        fn request(&self, r: Request) {
            if let Request::Command { tag, id, .. } = r {
                self.0.borrow_mut().push((tag, id));
            }
        }
    }
    let links: Rc<RefCell<Option<Link>>> = Rc::default();
    let asked = Asked::default();
    let (keep, notes) = (Rc::clone(&links), Rc::clone(&asked));
    let mut shell = engine_shell(Caps::BROWSER, reading_session);
    shell.start_source = Box::new(move |_, link| {
        *keep.borrow_mut() = Some(link);
        Running::Driven(Box::new(Notes(Rc::clone(&notes))))
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("reading.pbip"));
    let mut h = harness(app, (1600.0, 860.0));
    wait(&mut h, "the source started", |_| links.borrow().is_some());
    let send = |u| links.borrow().as_ref().unwrap().send(u);
    send(Update::Connected {
        access: "editor".into(),
    });
    let snap = reading_session().snapshot();
    let show = |changed: bool| {
        let mut snap = snap.clone();
        snap["view"] = json!({"changed_outside": changed});
        send(Update::Snapshot(Loaded {
            snap: std::sync::Arc::new(snap),
            assets: Default::default(),
            seq: 1,
        }));
    };
    let takes = || -> Vec<u64> {
        let all = asked.borrow();
        let of = all.iter().filter(|(_, id)| id == "file.take_changes");
        of.map(|(tag, _)| *tag).collect()
    };
    show(false);
    steps(&mut h, 3);
    assert!(takes().is_empty());
    show(true);
    wait(&mut h, "the changes asked for", |_| !takes().is_empty());
    send(Update::Ran {
        tag: takes()[0],
        result: Ok(json!({"changed": true, "dirty": true})),
    });
    show(true);
    wait(&mut h, "said", |h| h.state().status.contains("Another program"));
    steps(&mut h, 3);
    assert_eq!(takes().len(), 1, "asked once");
    show(false);
    steps(&mut h, 3);
    show(true);
    wait(&mut h, "asked again", |_| takes().len() == 2);
    send(Update::Ran {
        tag: takes()[1],
        result: Err("unsaved edits: its changes cannot be brought in beside the unsaved edits: both changed the measure".into()),
    });
    wait(&mut h, "the question", |h| {
        h.query_by_label_contains("changed by another program").is_some()
    });
}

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
    let (data, items) = drawn("slicer");
    let names: Vec<_> = items.rows.iter().map(|r| r[0].as_str()).collect();
    let raw = data["rows"].as_array().unwrap();
    assert!(names.len() > 1);
    assert_eq!(
        names,
        raw.iter().map(|r| r[0].as_str().unwrap()).collect::<Vec<_>>()
    );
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

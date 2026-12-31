//! The room the task panes leave to the page (`panes.rs`, the interface audit's finding 5), the
//! names they give the visuals (18), the visual header under the windows (19), the reading view
//! without the editor's traces (24) and why a greyed control is greyed.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers, Order, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps, wait};
use super::bookmarks_ui_tests::slicer_session;
use super::canvas_ui_tests::key;
use super::harness;
use super::panes_ui_tests::{select, visual_named};
use crate::App;
use crate::i18n::Lang;
use crate::keyboard::{Section, sections};
use crate::prefs::Prefs;
use crate::reading::{self, Chrome};
use crate::ribbon::VisualSel;
use crate::shell::Caps;

/// The window `size` on a slicer and a card, `set` applied before it opens.
fn open(size: (f32, f32), set: impl FnOnce(&mut App)) -> Harness<'static, App> {
    let session = || -> Session { slicer_session() };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    set(&mut app);
    app.open_path(Path::new("room.pbip"));
    let mut h = harness(app, size);
    wait(&mut h, "the page drawn", |h| {
        h.state().shown.is_some() && h.state().placed.is_some()
    });
    steps(&mut h, 3);
    h
}

fn every_pane(app: &mut App) {
    let p = &mut app.prefs.panes;
    (p.selection, p.bookmarks, p.sync) = (true, true, true);
    app.cmd.perf.open = true;
    app.cmd.problems.open = true;
}

fn page_room(h: &Harness<'_, App>) -> Rect {
    sections(h.state())
        .into_iter()
        .find(|(s, _)| *s == Section::Main)
        .map(|(_, r)| r)
        .unwrap()
}

/// Each pane's name on the rail and a label only the open pane has.
const PANES: [(&str, &str); 8] = [
    ("Open the Selection pane", "Collapse the Selection pane"),
    ("Open the Bookmarks pane", "Collapse the Bookmarks pane"),
    ("Open the Sync slicers pane", "Collapse the Sync slicers pane"),
    ("Open the Data pane", "Collapse the Data pane"),
    ("Open the Visualizations pane", "Collapse the Visualizations pane"),
    ("Open the Filters pane", "Collapse the Filters pane"),
    ("Open the Performance analyzer", "Close the Performance analyzer"),
    ("Open the Problems pane", "Close the Problems pane"),
];

fn drawn(h: &Harness<'_, App>) -> Vec<&'static str> {
    PANES
        .iter()
        .filter(|(_, open)| h.query_by_label(open).is_some())
        .map(|(rail, _)| *rail)
        .collect()
}

/// Until the person opens or closes it, the Filters pane starts closed in a window narrower than
/// 1400, such as one of 1366 × 768; then their choice wins.
#[test]
fn a_narrow_window_starts_without_the_filters_pane() {
    let (rail, collapse) = PANES[5];
    let alone = |app: &mut App| (app.prefs.panes.data, app.prefs.panes.build) = (false, false);
    let small = open((1366.0, 768.0), alone);
    assert!(small.query_by_label(collapse).is_none(), "open on a small screen");
    let mut h = open((1100.0, 700.0), alone);
    assert!(h.query_by_label(collapse).is_none(), "open in a narrow window");
    h.get_by_label(rail).click();
    steps(&mut h, 3);
    h.get_by_label(collapse);
    // what they chose is what the settings keep
    let kept = Prefs::from_json(&h.state().prefs.to_json()).panes;
    assert!(kept.filters && kept.filters_chosen);
    let again = open((1100.0, 700.0), |app| {
        alone(app);
        app.prefs.panes = kept;
        (app.prefs.panes.data, app.prefs.panes.build) = (false, false);
    });
    again.get_by_label(collapse);
    // a wide window shows it without a choice, and saves none
    let wide = open((1440.0, 700.0), alone);
    wide.get_by_label(collapse);
    assert!(
        !Prefs::from_json(&wide.state().prefs.to_json())
            .panes
            .filters_chosen
    );
    // settings saved before the choice was recorded: "open" was always written, "collapsed"
    // was the person's
    let saved = |filters: &str| Prefs::from_json(&json!({"panes": {"filters": filters}})).panes;
    assert!(saved("open").filters && !saved("open").filters_chosen);
    assert!(!saved("collapsed").filters && saved("collapsed").filters_chosen);
}

#[test]
fn the_page_keeps_its_share_whatever_the_panes_and_the_window() {
    for size in [(700.0, 600.0), (1100.0, 700.0), (1440.0, 860.0), (1920.0, 1080.0)] {
        let mut h = open(size, |_| {});
        every_pane(h.state_mut());
        steps(&mut h, 4);
        let share = page_room(&h).width() / size.0;
        assert!(share > 0.33, "{size:?}: the page has {share} of the width");
        // each pane is drawn or on the rail, and stays open in the preferences
        for (rail, open) in PANES {
            assert!(
                h.query_by_label(open).is_some() != h.query_by_label(rail).is_some(),
                "{size:?}: {rail}"
            );
        }
        let p = h.state().prefs.panes;
        assert!(p.selection && p.bookmarks && p.sync && p.data && p.build && p.filters);
        // a wide window shows them all again
        h.set_size(vec2(3600.0, 900.0));
        steps(&mut h, 4);
        assert_eq!(drawn(&h).len(), PANES.len(), "{size:?}: {:?}", drawn(&h));
    }
}

#[test]
fn the_panes_open_by_default_stay_beside_the_page_from_1400() {
    for w in [1400.0, 1440.0, 1920.0] {
        let h = open((w, 860.0), |_| {});
        assert_eq!(
            drawn(&h),
            [
                "Open the Data pane",
                "Open the Visualizations pane",
                "Open the Filters pane"
            ],
            "{w}"
        );
    }
}

#[test]
fn a_pane_waiting_on_the_rail_takes_the_place_of_the_one_asked_for_longest_ago() {
    let mut h = open((1100.0, 700.0), |_| {});
    let before = drawn(&h);
    assert!(!before.contains(&"Open the Filters pane"), "{before:?}");
    // by keyboard: the rail's icon takes the focus, Enter shows the pane
    h.get_by_label("Open the Filters pane").focus();
    h.step();
    key(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 3);
    let now = drawn(&h);
    assert!(now.contains(&"Open the Filters pane"), "{now:?}");
    assert!(page_room(&h).width() > 0.33 * 1100.0);
    // Format visual asked for: the Build pane comes back in its turn
    h.get_by_label("Open the Selection pane").click();
    steps(&mut h, 3);
    assert!(!drawn(&h).contains(&"Open the Visualizations pane"));
    crate::format_pane::open_format(h.state_mut());
    steps(&mut h, 3);
    assert!(drawn(&h).contains(&"Open the Visualizations pane"));
}

#[test]
fn a_pane_wider_than_its_place_gets_its_width_back() {
    let wide = 500.0;
    let mut h = open((700.0, 600.0), |app| {
        let p = &mut app.prefs.panes;
        (p.data, p.filters) = (false, false);
        p.build_width = wide;
    });
    let width = |h: &Harness<'_, App>| {
        sections(h.state())
            .into_iter()
            .filter(|(s, _)| *s == Section::Pane)
            .map(|(_, r)| r.width())
            .fold(0.0, f32::max)
    };
    assert!(width(&h) < wide - 50.0);
    assert!(page_room(&h).width() > 0.33 * 700.0);
    h.set_size(vec2(1600.0, 860.0));
    steps(&mut h, 4);
    assert!((width(&h) - wide).abs() < 2.0, "{}", width(&h));
    assert!((h.state().prefs.panes.build_width - wide).abs() < 2.0);
}

#[test]
fn every_built_in_visual_type_has_a_name() {
    for ty in bicraft_visuals::visual_types() {
        for l in [Lang::En, Lang::Fr] {
            assert!(crate::panes::type_label(ty, l).is_some(), "{ty}");
        }
    }
}

#[test]
fn slicers_without_a_title_are_told_apart_by_their_field() {
    let h = open((1600.0, 860.0), |app| {
        app.prefs.panes.sync = true;
        app.prefs.panes.selection = true;
    });
    // in both panes
    assert_eq!(h.query_all_by_label("Slicer: Category").count(), 2);
}

#[test]
fn a_visuals_header_is_drawn_under_the_windows() {
    let mut h = open((1100.0, 700.0), |app| {
        let p = &mut app.prefs.panes;
        (p.data, p.build, p.filters) = (false, false, false);
    });
    let card: VisualSel = visual_named(&h, "card");
    crate::panes::exec(
        h.state_mut(),
        "visual.move",
        json!({"page": card.page, "visuals": [{"visual": card.visual, "x": 540, "y": 320}]}),
    );
    steps(&mut h, 6);
    select(&mut h, &card);
    let at = h.get_by_label("More options").rect().center();
    crate::roles_dialog::open(h.state_mut(), None);
    steps(&mut h, 6);
    let top = h.ctx.layer_id_at(at).map(|l| l.order);
    assert_eq!(top, Some(Order::Middle), "the window is over the header");
}

#[test]
fn the_reading_view_has_no_drop_slot_no_undo_and_no_empty_filters_pane() {
    let mut h = open((1440.0, 860.0), |_| {});
    let slot = "Add data fields here (Filters on this page)";
    assert!(h.query_by_label(slot).is_some() && h.query_by_label("Undo options").is_some());
    reading::set(h.state_mut(), Chrome::Viewer);
    steps(&mut h, 4);
    assert!(h.query_by_label("Undo options").is_none());
    // the page has no filter: the pane waits on the rail, still open for the editor
    assert!(!drawn(&h).contains(&"Open the Filters pane"));
    assert!(h.state().prefs.panes.filters);
    h.get_by_label("Open the Filters pane").click();
    steps(&mut h, 3);
    assert!(drawn(&h).contains(&"Open the Filters pane"));
    assert!(h.query_by_label(slot).is_none());
    assert!(h.query_by_label("Filters on this page").is_none());
    h.get_by_label("No filter on this page. Select a visual to see its filters.");
}

#[test]
fn the_reading_view_opens_the_filters_pane_of_a_page_that_has_filters() {
    let mut h = open((1440.0, 860.0), |_| {});
    let page = visual_named(&h, "card").page;
    crate::panes::exec(
        h.state_mut(),
        "page.filter",
        json!({"page": page, "field": "Sales[Category]"}),
    );
    steps(&mut h, 6);
    reading::set(h.state_mut(), Chrome::Viewer);
    steps(&mut h, 4);
    assert!(drawn(&h).contains(&"Open the Filters pane"));
    h.get_by_label("Filters on this page");
}

/// Hovers the control labelled `label` until its tooltip shows.
fn tip(h: &mut Harness<'static, App>, label: &str) -> bool {
    let at = h.get_all_by_label(label).last().unwrap().rect().center();
    h.hover_at(at);
    steps(h, 60);
    h.query_by_label_contains("Unavailable: ").is_some()
}

#[test]
fn greyed_controls_of_the_panes_say_why() {
    let mut h = open((1600.0, 860.0), |app| {
        app.prefs.panes.sync = true;
        app.prefs.panes.selection = true;
        (app.prefs.panes.data, app.prefs.panes.build) = (false, false);
    });
    for label in ["Move forward", "Ungroup", "Rename group", "Synchronize", "Unsync"] {
        assert!(tip(&mut h, label), "`{label}` does not say why it is greyed");
    }
}

/// A long title in a narrow pane ends before the button that collapses the pane.
#[test]
fn a_panes_title_does_not_run_under_its_button() {
    let title = "Datenschnitte synchronisieren";
    let mut started = false;
    let mut h = Harness::builder()
        .with_size(vec2(400.0, 200.0))
        .build_ui(move |ui| {
            if !started {
                started = true;
                crate::fonts::install(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            ui.set_max_width(160.0);
            crate::panes::title_row(ui, title, "collapse");
        });
    h.run_steps(4);
    let title = h.get_by_label(title).rect();
    let button = h.get_by_label("collapse").rect();
    assert!(title.right() <= button.left(), "{title:?} runs under {button:?}");
}

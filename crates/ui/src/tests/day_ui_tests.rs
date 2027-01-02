//! What the window keeps of its documents while it is left open for days: each document its own
//! view state, a closed one nothing (`apps/bicraft-desktop/tests/long_day.rs` runs the days).

use std::path::Path;

use egui_kittest::Harness;
use serde_json::json;

use super::speed_ui_tests::{drawn, threaded_shell, until, window};
use crate::App;
use crate::actions::Call;
use crate::app::{Tab, Then};
use crate::formula::{Kind, Target};
use crate::panes::Pane;

fn opened(h: &mut Harness<'_, App>, name: &str) {
    h.state_mut().open_path(Path::new(name));
    until(h, "the report", |a| drawn(a, 0));
}

fn measure(h: &mut Harness<'_, App>, name: &str) {
    let sent = h.state_mut().run(
        Call {
            id: "measure.add",
            params: json!({"table": "Sales", "name": name, "expression": "1"}),
        },
        Then::Nothing,
    );
    assert!(sent);
    until(h, "the measure", |a| {
        a.calls_pending() == 0 && a.loaded.as_ref().unwrap().snap.to_string().contains(name)
    });
}

/// Two reports with the same visuals: what is typed in the formula bar, scrolled or read of a
/// column in one is not the other's, and is still there on the way back.
#[test]
fn each_document_keeps_its_own_typing_and_places() {
    let mut app = App::new("en-US", threaded_shell(200));
    app.tab = Tab::Report;
    let mut h = window(app);
    opened(&mut h, "one.pbip");
    opened(&mut h, "two.pbip");
    h.state_mut().switch_doc(0);
    h.step();
    let typed = "Margin rate = DIVIDE([Total],";
    {
        let a = h.state_mut();
        a.formula.target = Some(Target {
            kind: Kind::Measure,
            table: "Sales".into(),
            name: "Margin rate".into(),
            new: true,
        });
        a.formula.text = typed.into();
        a.scroll.insert("a table".into(), 40);
        a.filters
            .values
            .insert("Sales[Region]".into(), (0, vec![json!("North")], false));
    }
    h.run_steps(3);
    h.state_mut().switch_doc(1);
    h.run_steps(3);
    let a = h.state();
    assert_eq!(a.formula.text, "");
    assert!(a.scroll.is_empty() && a.filters.values.is_empty());
    h.state_mut().switch_doc(0);
    h.run_steps(3);
    let a = h.state();
    assert_eq!(a.formula.text, typed);
    assert_eq!(a.scroll.get("a table"), Some(&40));
    // a tab closed before it moves it, and changes nothing of it
    h.state_mut().switch_doc(1);
    opened(&mut h, "three.pbip");
    h.state_mut().formula.text = typed.into();
    h.state_mut().close_doc(0);
    h.run_steps(3);
    assert_eq!(h.state().formula.text, typed);
}

/// Every view and pane shown, then the document closed: the window holds none of its snapshots
/// nor pictures any more.
#[test]
fn a_closed_document_is_let_go_of() {
    let mut app = App::new("en-US", threaded_shell(200));
    app.tab = Tab::Report;
    let mut h = window(app);
    opened(&mut h, "one.pbip");
    for pane in [Pane::Filters, Pane::Selection, Pane::Bookmarks, Pane::Problems] {
        crate::panes::open_pane(h.state_mut(), pane);
        h.run_steps(3);
    }
    for tab in [Tab::Data, Tab::Model, Tab::Query, Tab::Tmdl, Tab::Report] {
        h.state_mut().show_tab(tab);
        h.run_steps(5);
        measure(&mut h, &format!("While {tab:?}"));
    }
    until(&mut h, "the page", |a| drawn(a, 0));
    h.state_mut().close_doc(0);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        h.step();
        let a = h.state();
        let held = (a.kept.len(), a.pages.as_ref().map_or(0, |p| p.kept.len()));
        if held == (0, 0) {
            return;
        }
        assert!(
            std::time::Instant::now() < end,
            "snapshots and pictures still held: {held:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// "Saved automatically" is not said of a document edited since.
#[test]
fn a_status_message_goes_once_the_document_has_changed() {
    let mut app = App::new("en-US", threaded_shell(200));
    app.tab = Tab::Report;
    let mut h = window(app);
    opened(&mut h, "one.pbip");
    h.state_mut().status = "Saved automatically".into();
    // nothing changes: it stays a good while (and then goes by itself: `a_message_does_not_stay_for_ever`)
    h.run_steps(3);
    let later = h.ctx.input(|i| i.time) + 20.0;
    h.input_mut().time = Some(later);
    h.run_steps(3);
    assert_eq!(h.state().status, "Saved automatically");
    measure(&mut h, "Since");
    h.run_steps(3);
    assert_eq!(h.state().status, "");
}

/// A page asked for as another view opens: its drawing ends, and the window rests.
#[test]
fn a_page_drawn_behind_another_view_ends() {
    let mut app = App::new("en-US", threaded_shell(200));
    app.tab = Tab::Report;
    let mut h = window(app);
    opened(&mut h, "one.pbip");
    let page = h.state().page_names()[1].0.clone();
    h.state_mut().interact(json!({"action": "page", "page": page}));
    let busy = |a: &App| a.pages.as_ref().is_some_and(crate::pages::Pages::busy);
    until(&mut h, "the page asked for", busy);
    h.state_mut().show_tab(Tab::Model);
    until(&mut h, "the page drawn", |a| !busy(a));
}

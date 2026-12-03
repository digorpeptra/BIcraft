//! The view rail at the window's left edge (`crate::view_rail`), driven through egui_kittest and
//! read back through the accessibility tree: one button per view switches it and says which one
//! is shown, the keyboard reaches the rail by Ctrl+F6 and runs its buttons, the status bar no
//! longer repeats the views, and the ribbon's Modeling tab keeps its commands without leaving
//! the view shown.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::app::Tab;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// The views and the rail's names for them, in the rail's order.
const VIEWS: [(Tab, &str, &str); 6] = [
    (Tab::Report, "Report view", "Vue rapport"),
    (Tab::Data, "Data view", "Vue données"),
    (Tab::Model, "Model view", "Vue modèle"),
    (Tab::Query, "DAX query view", "Vue de requête DAX"),
    (Tab::Tmdl, "TMDL view", "Vue TMDL"),
    (Tab::Validation, "Validation view", "Vue validation"),
];

fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [Category = text, Amount = number], {{\"A\", 10}, {\"B\", 5}})"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().loaded.is_some() {
            break;
        }
    }
    h.state_mut().show_tab(Tab::Report);
    steps(&mut h, 6);
    h
}

/// The left edge the rail stands on.
const EDGE: f32 = 80.0;

/// The rail's buttons named `label` (buttons at the window's left edge).
fn rail_buttons(h: &Harness<'_, App>, label: &str) -> Vec<Rect> {
    h.get_all_by_role_and_label(Role::Button, label)
        .map(|n| n.rect())
        .filter(|r| r.max.x <= EDGE)
        .collect()
}

fn selected(h: &Harness<'_, App>, label: &str) -> bool {
    h.get_all_by_role_and_label(Role::Button, label)
        .filter(|n| n.rect().max.x <= EDGE)
        .any(|n| {
            let a = n.accesskit_node();
            a.is_selected() == Some(true) || a.toggled() == Some(Toggled::True)
        })
}

fn press(h: &mut Harness<'_, App>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            },
            modifiers,
        );
    }
    steps(h, 3);
}

fn focused(h: &Harness<'_, App>) -> Option<Rect> {
    crate::keyboard::focused(&h.ctx).map(|(_, r)| r)
}

#[test]
fn each_rail_button_shows_its_view_and_says_it_is_selected() {
    for lang in ["en-US", "fr-FR"] {
        let mut h = app(lang);
        for (view, en, fr) in VIEWS {
            let label = if lang == "fr-FR" { fr } else { en };
            let at = rail_buttons(&h, label);
            assert_eq!(at.len(), 1, "{lang}: one rail button `{label}`");
            h.get_all_by_role_and_label(Role::Button, label)
                .find(|n| n.rect().max.x <= EDGE)
                .unwrap()
                .click();
            steps(&mut h, 4);
            assert_eq!(h.state().tab, view, "{lang}: `{label}` shows its view");
            for (_, oen, ofr) in VIEWS {
                let other = if lang == "fr-FR" { ofr } else { oen };
                assert_eq!(
                    selected(&h, other),
                    other == label,
                    "{lang}: `{other}` selected state with `{label}` shown"
                );
            }
        }
    }
}

#[test]
fn the_rail_replaces_the_status_bar_view_icons() {
    let h = app("en-US");
    for (_, label, _) in VIEWS {
        let all: Vec<Rect> = h
            .get_all_by_role_and_label(Role::Button, label)
            .map(|n| n.rect())
            .collect();
        assert_eq!(all.len(), 1, "`{label}`: only the rail's button, at {all:?}");
        assert!(all.iter().all(|r| r.max.x <= EDGE), "`{label}` at {all:?}");
    }
}

#[test]
fn the_keyboard_reaches_the_rail_and_runs_its_buttons() {
    let mut h = app("en-US");
    let report = rail_buttons(&h, "Report view");
    let data = rail_buttons(&h, "Data view");
    assert_eq!((report.len(), data.len()), (1, 1));
    // Ctrl+F6: the rail comes right after the ribbon, its first button focused
    let on =
        |h: &Harness<'_, App>, at: Rect| focused(h).is_some_and(|r| r.center().distance(at.center()) < 2.0);
    let mut before = None;
    for _ in 0..10 {
        if on(&h, report[0]) {
            break;
        }
        before = focused(&h);
        press(&mut h, Key::F6, Modifiers::CTRL);
    }
    assert!(
        on(&h, report[0]),
        "Ctrl+F6 never reached the rail; focus at {:?}",
        focused(&h)
    );
    assert!(
        before.is_some_and(|r| r.max.y <= report[0].min.y),
        "the section before the rail is the ribbon, above it: {before:?}"
    );
    // Tab moves down the rail, Enter shows the view
    press(&mut h, Key::Tab, Modifiers::NONE);
    assert!(
        focused(&h).is_some_and(|r| r.center().distance(data[0].center()) < 2.0),
        "Tab: focus at {:?}",
        focused(&h)
    );
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 2);
    assert_eq!(h.state().tab, Tab::Data);
    assert!(selected(&h, "Data view"));
}

#[test]
fn the_modeling_tab_keeps_its_commands_and_the_view_shown() {
    let mut h = app("en-US");
    h.get_by_role_and_label(Role::Button, "Modeling").click();
    steps(&mut h, 4);
    assert_eq!(h.state().ribbon_tab, RTab::Model);
    assert_eq!(h.state().tab, Tab::Report, "the tab does not switch the view");
    // its commands are there in the Report view
    h.get_by_label("Manage relationships");
}

//! What a screen reader says at each step of ordinary work, by keys only (G84, docs/dev/interface.md
//! "What a screen reader is told"): the window's name, buttons that are not toggles, the palette's highlighted
//! row, a new measure and its error, a command and an error said once, panes opened from their
//! rail, tables unrolled, places in a list. [`Ear`] listens to the accessibility tree as the
//! system's adapters do: a live region speaks when it appears and when its text changes.
//! Role: check accessibility (ui)

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_engine::Session;
use egui::accesskit::{Live, Node, NodeId, Role, Toggled};
use egui::os::OperatingSystem;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use super::backstage_tests::steps;
use super::keyboard_ui_tests::{app, app_with, press};
use crate::App;
use crate::app::Tab;
use crate::registry::Tab as RTab;

/// What the live regions said, and the last tree.
#[derive(Default)]
struct Heard {
    said: Vec<String>,
    live: HashMap<NodeId, String>,
    nodes: HashMap<NodeId, Node>,
    root: Option<NodeId>,
    focus: Option<NodeId>,
}

#[derive(Clone, Default)]
struct Ear(Arc<Mutex<Heard>>);

impl egui::Plugin for Ear {
    fn debug_name(&self) -> &'static str {
        "what a screen reader hears"
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        let Some(tree) = &out.platform_output.accesskit_update else {
            return;
        };
        let mut h = self.0.lock().unwrap();
        let mut live = HashMap::new();
        for (id, n) in &tree.nodes {
            let Some(name) = n.label().filter(|t| !t.is_empty()) else {
                continue;
            };
            if n.live().is_some_and(|l| l != Live::Off) {
                if h.live.get(id).map(String::as_str) != Some(name) {
                    h.said.push(name.to_string());
                }
                live.insert(*id, name.to_string());
            }
        }
        h.live = live;
        h.nodes = tree.nodes.iter().cloned().collect();
        h.root = tree.tree.as_ref().map(|t| t.root);
        h.focus = Some(tree.focus);
    }
}

impl Ear {
    fn listen(h: &mut Harness<'_, App>) -> Ear {
        let ear = Ear::default();
        h.ctx.add_plugin(ear.clone());
        steps(h, 2);
        ear.said();
        ear
    }

    /// What was said since the last call.
    fn said(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().said)
    }

    /// The control named `name` with role `role`.
    fn node(&self, role: Role, name: &str) -> Node {
        let h = self.0.lock().unwrap();
        let found = h
            .nodes
            .values()
            .find(|n| n.role() == role && n.label() == Some(name));
        found.unwrap_or_else(|| panic!("no {role:?} {name:?}")).clone()
    }

    fn window(&self) -> Option<String> {
        let h = self.0.lock().unwrap();
        h.nodes.get(&h.root?)?.label().map(str::to_string)
    }

    fn focus(&self) -> String {
        let h = self.0.lock().unwrap();
        let n = h.focus.and_then(|f| h.nodes.get(&f));
        n.and_then(|n| n.label()).unwrap_or_default().to_string()
    }
}

fn write(h: &mut Harness<'_, App>, text: &str) {
    h.event(Event::Text(text.into()));
    steps(h, 3);
}

/// The focus on the control named `name`.
fn focus(h: &mut Harness<'_, App>, name: &str) {
    let id = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name:?}"))
        .accesskit_node()
        .locate()
        .0;
    let widget = h.ctx.viewport(|v| {
        let all = v.prev_pass.widgets.layers();
        all.flat_map(|(_, w)| w.iter())
            .find(|w| w.id.accesskit_id() == id)
            .map(|w| w.id)
    });
    h.state_mut().keyboard.keyboard = true;
    h.ctx.memory_mut(|m| m.request_focus(widget.unwrap()));
    steps(h, 2);
}

fn palette(h: &mut Harness<'_, App>, query: &str) {
    press(h, Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
    write(h, query);
}

#[test]
fn the_window_is_named_after_its_document() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    let name = ear.window().expect("a name");
    assert!(name.contains("shop.pbip"), "{name:?}");
    // an edit does not rename the window: a reader would say it again
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    let page = snap["report"]["pages"][0]["name"].clone();
    let p = json!({"page": page, "display_name": "Other"});
    crate::panes::exec(h.state_mut(), "page.rename", p);
    steps(&mut h, 6);
    assert!(h.state().window_title().starts_with('●'));
    assert_eq!(ear.window(), Some(name));
}

#[test]
fn only_a_button_that_switches_something_has_a_state() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    for plain in ["Save (Ctrl+S)", "Settings", "Collapse the Data pane"] {
        assert_eq!(ear.node(Role::Button, plain).toggled(), None, "{plain}");
    }
    // off as well as on
    let state = |name: &str| ear.node(Role::Button, name).toggled();
    assert_eq!(state("Fit page"), Some(Toggled::True));
    assert_eq!(state("Fit width"), Some(Toggled::False));
}

#[test]
fn the_palette_says_the_row_enter_would_run() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    press(&mut h, Key::P, Modifiers::COMMAND | Modifiers::SHIFT);
    // its search box is what opens, not a command
    assert_eq!(ear.said(), Vec::<String>::new());
    write(&mut h, "new measure");
    let first = ear.said();
    assert!(
        first.len() == 1 && first[0].starts_with("New measure, ") && first[0].contains("1 of "),
        "{first:?}"
    );
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    let second = ear.said();
    assert!(second.len() == 1 && second[0].contains("2 of "), "{second:?}");
    write(&mut h, " #zq#");
    assert_eq!(ear.said(), ["No command matches."]);
}

#[test]
fn a_measure_is_written_from_the_palette_and_its_error_is_said() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    focus(&mut h, "Settings");
    palette(&mut h, "new measure");
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(ear.focus(), "Formula");
    ear.said();
    // the autocomplete list, whose rows never have the focus
    write(&mut h, "SU");
    steps(&mut h, 3);
    let list = ear.said();
    assert!(list.iter().any(|s| s.contains(", function, 1 of ")), "{list:?}");
    write(&mut h, "M(Sales[Nope])");
    ear.said();
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 8);
    let said = ear.said();
    let errors = said.iter().filter(|s| s.contains("Nope")).count();
    assert_eq!(errors, 1, "{said:?}");
}

#[test]
fn a_message_is_said_once_when_the_window_moves_around_it() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    h.state_mut().error = Some("The file could not be read.".into());
    h.state_mut().status = "All tables collapsed".into();
    steps(&mut h, 3);
    let said = ear.said();
    assert_eq!(said.len(), 2, "{said:?}");
    // the formula bar comes above the page, the status bar gets another view's controls
    palette(&mut h, "new measure");
    press(&mut h, Key::Enter, Modifiers::NONE);
    h.state_mut().show_tab(Tab::Model);
    steps(&mut h, 4);
    let said = ear.said();
    assert!(
        !said
            .iter()
            .any(|s| s.contains("could not") || s.contains("collapsed")),
        "{said:?}"
    );
}

#[test]
fn a_command_is_said_without_its_mark_and_once_a_gesture() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    let page = snap["report"]["pages"][0]["name"].clone();
    let visual = snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    for x in [40, 60] {
        let p = json!({"page": page, "visuals": [{"visual": visual, "x": x}]});
        crate::panes::exec(h.state_mut(), "visual.move", p);
        h.step();
    }
    steps(&mut h, 3);
    let said = ear.said();
    assert_eq!(said, ["Visual moved"]);
}

#[test]
fn a_pane_opened_from_its_rail_takes_the_focus_and_gives_it_back() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    focus(&mut h, "Open the Selection pane");
    ear.said();
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 3);
    assert_eq!(ear.said(), ["Focus: Selection pane"]);
    assert_eq!(ear.focus(), "Collapse the Selection pane");
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 3);
    assert_eq!(ear.said(), ["Focus: Closed panes"]);
    assert!(ear.focus().starts_with("Open the "), "{:?}", ear.focus());
}

#[test]
fn a_data_pane_table_says_whether_it_is_unrolled() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    focus(&mut h, "Product");
    let row = || ear.node(Role::TreeItem, "Product");
    assert_eq!(row().is_expanded(), Some(false));
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(row().is_expanded(), Some(true));
    // Windows and macOS read the state; Linux is told in words, and only there
    for (os, said) in [
        (OperatingSystem::Windows, None),
        (OperatingSystem::Nix, Some("expanded")),
    ] {
        h.ctx.set_os(os);
        steps(&mut h, 2);
        assert_eq!(row().description(), said, "{os:?}");
    }
}

/// A slicer, a chart and a table of two categories.
fn page_of_three() -> Session {
    let mut s = Session::new();
    let rows = r#"#table(type table [Category = text, Region = text, Amount = number], {{"Toys", "North", 5}, {"Games", "South", 20}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "Sales", "m": rows})),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, y, fields) in [
        ("slicer", 0, json!([{"role": "Values", "field": "Sales[Region]"}])),
        (
            "tableEx",
            240,
            json!([{"role": "Values", "field": "Sales[Category]"}, {"role": "Values", "field": "[Total]"}]),
        ),
        ("card", 480, json!([{"role": "Values", "field": "Sales[Amount]"}])),
    ] {
        let p = json!({"page": page, "visual_type": ty, "x": 0, "y": y, "width": 400, "height": 220, "fields": fields});
        s.execute("visual.add", &p).unwrap();
    }
    s
}

/// The focus on the visual whose name starts with `name`, by Tab from the page.
fn tab_to(h: &mut Harness<'_, App>, ear: &Ear, name: &str) {
    let page = h.state().keyboard.page.unwrap();
    h.ctx.memory_mut(|m| m.request_focus(page));
    steps(h, 2);
    for _ in 0..4 {
        if ear.focus().starts_with(name) {
            return;
        }
        press(h, Key::Tab, Modifiers::NONE);
    }
    panic!("{name:?} not reached: {:?}", ear.focus());
}

/// The adapters add one to a place, and read the count on what holds the item.
#[test]
fn places_count_from_the_first() {
    let mut h = app_with("en-US", Tab::Report, RTab::Home, page_of_three);
    let ear = Ear::listen(&mut h);
    let heard = ear.0.lock().unwrap();
    let figures = |n: &&Node| n.role() == Role::Figure;
    let mut places: Vec<_> = heard
        .nodes
        .values()
        .filter(figures)
        .map(|n| n.position_in_set())
        .collect();
    places.sort();
    assert_eq!(places, [Some(0), Some(1), Some(2)]);
    let holds = |n: &&Node| {
        n.children()
            .iter()
            .filter_map(|c| heard.nodes.get(c))
            .any(|c| c.role() == Role::Figure)
    };
    assert_eq!(
        heard.nodes.values().find(holds).and_then(|n| n.size_of_set()),
        Some(3)
    );
}

#[test]
fn a_slicers_item_says_its_new_state_itself() {
    let mut h = app_with("en-US", Tab::Report, RTab::Home, page_of_three);
    let ear = Ear::listen(&mut h);
    tab_to(&mut h, &ear, "Region, Slicer");
    press(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    ear.said();
    press(&mut h, Key::Space, Modifiers::NONE);
    steps(&mut h, 8);
    assert_eq!(ear.node(Role::CheckBox, "North").toggled(), Some(Toggled::True));
    assert!(h.state().status.contains("North"), "{:?}", h.state().status);
    assert_eq!(ear.said(), Vec::<String>::new());
}

#[test]
fn a_tables_points_say_their_own_cell_first() {
    let mut h = app_with("en-US", Tab::Report, RTab::Home, page_of_three);
    let ear = Ear::listen(&mut h);
    tab_to(&mut h, &ear, "Category and Total");
    ear.said();
    press(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    let said = ear.said();
    assert!(
        said.len() == 2 && said[0].starts_with("Category: ") && said[1].starts_with("Total: "),
        "{said:?}"
    );
}

/// What comes and goes before the status bar's buttons (the spinner of a page being drawn, a note)
/// does not take the focus off the one that was pressed.
#[test]
fn a_button_of_the_status_bar_keeps_the_focus_when_a_note_appears_before_it() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    focus(&mut h, "Zoom in on the page");
    crate::panes::exec(h.state_mut(), "report.pause_visuals", json!({"paused": true}));
    steps(&mut h, 6);
    assert!(crate::optimize_ui::paused(h.state()), "{:?}", h.state().status);
    assert_eq!(ear.focus(), "Zoom in on the page");
}

#[test]
fn a_refusal_in_the_status_bar_is_said_in_words() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    h.state_mut().status = "✕ No such page".into();
    steps(&mut h, 2);
    assert_eq!(ear.said(), ["Error: No such page"]);
}

#[test]
fn the_visualizations_panes_tabs_are_met_in_the_order_seen() {
    let mut h = app("en-US", Tab::Report, RTab::Home);
    let ear = Ear::listen(&mut h);
    focus(&mut h, "Build visual");
    let mut met = vec![(ear.focus(), super::keyboard_ui_tests::focused(&h).unwrap())];
    for _ in 0..3 {
        press(&mut h, Key::Tab, Modifiers::NONE);
        met.push((ear.focus(), super::keyboard_ui_tests::focused(&h).unwrap()));
    }
    let names: Vec<&str> = met.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Build visual", "Format visual", "Analytics", "Theme"]);
    assert!(met.windows(2).all(|w| w[0].1.max.x <= w[1].1.min.x), "{met:?}");
}

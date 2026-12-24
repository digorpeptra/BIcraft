//! The full app's window in words for a screen reader's own keys (`crate::window_words`): what is
//! listed, what using it does, and that nothing is said twice.
//! Role: check accessibility (ui)

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::dialog_footer_ui_tests::shop;
use super::shop_snapshot;
use crate::App;
use crate::spoken::{self, Speaker};
use crate::window_words::{self, ASK, Element, Used, WindowWords};

/// The window with the browser's two plugins, and the copy last written in the page.
struct Page {
    h: Harness<'static, App>,
    copy: Vec<Element>,
    said: Vec<String>,
}

impl Page {
    fn new() -> Page {
        let h = shop("en-US", &shop_snapshot(), (1440.0, 860.0));
        h.ctx.add_plugin(Speaker::default());
        h.ctx.add_plugin(WindowWords::default());
        let mut p = Page {
            h,
            copy: Vec::new(),
            said: Vec::new(),
        };
        p.steps(2);
        p
    }

    /// Frames, each followed by what the browser shell does after it.
    fn steps(&mut self, n: usize) {
        for _ in 0..n {
            self.h.step();
            let ctx = self.h.ctx.clone();
            self.copy = window_words::changed(self.h.state(), &ctx).unwrap_or(std::mem::take(&mut self.copy));
            self.said.extend(spoken::heard(self.h.state(), &ctx));
        }
    }

    /// Uses the control `name` of the copy.
    fn use_control(&mut self, name: &str) -> Option<Used> {
        let id = self.control(name).id.clone();
        let ctx = self.h.ctx.clone();
        let mut events = Vec::new();
        let used = window_words::operate(self.h.state_mut(), &ctx, &mut events, &id);
        self.h.input_mut().events.extend(events);
        self.steps(8);
        used
    }

    fn all(&self) -> Vec<&Element> {
        fn into<'a>(list: &'a [Element], out: &mut Vec<&'a Element>) {
            for e in list {
                out.push(e);
                into(&e.children, out);
            }
        }
        let mut out = Vec::new();
        into(&self.copy, &mut out);
        out
    }

    fn control(&self, name: &str) -> &Element {
        let all = self.all();
        let found = all.iter().find(|e| e.tag == "button" && e.text == name);
        found.unwrap_or_else(|| panic!("no {name:?} in {:#?}", self.copy))
    }

    fn headings(&self) -> Vec<&str> {
        let all = self.all();
        all.iter()
            .filter(|e| e.tag == "h2")
            .map(|e| e.text.as_str())
            .collect()
    }
}

fn attribute<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    e.attributes
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn the_window_is_offered_in_words_once_asked_for() {
    let mut p = Page::new();
    // a window used with the pointer: one button, and no tree is built
    assert_eq!(p.all().len(), 1, "{:#?}", p.copy);
    assert_eq!(p.copy[0].id, ASK);
    let ask = p.copy[0].text.clone();
    assert_eq!(p.use_control(&ask), None);
    let headings = p.headings();
    for part in ["Ribbon", "Report canvas", "Data pane", "Page tabs", "Status bar"] {
        assert_eq!(
            headings.iter().filter(|h| **h == part).count(),
            1,
            "{part}: {headings:?}"
        );
    }
    // the tables of the Data pane are under its heading, and every control has a name
    let texts: Vec<&str> = p.all().iter().map(|e| e.text.as_str()).collect();
    let at = |t: &str| {
        texts
            .iter()
            .position(|x| *x == t)
            .unwrap_or_else(|| panic!("{t}: {texts:?}"))
    };
    assert!(at("Data pane") < at("Sales"), "{texts:?}");
    assert!(p.all().iter().all(|e| e.tag != "button" || !e.text.is_empty()));
    let ids: Vec<&str> = p
        .all()
        .iter()
        .map(|e| e.id.as_str())
        .filter(|i| !i.is_empty())
        .collect();
    let unique: std::collections::HashSet<&&str> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "an element of each control");
    // asking says nothing by itself, and still frames change nothing
    assert!(p.said.is_empty(), "{:?}", p.said);
    let before = p.copy.clone();
    p.steps(5);
    assert!(p.copy == before);
}

#[test]
fn a_control_used_in_words_does_what_a_click_does_and_is_not_said_twice() {
    let mut p = Page::new();
    let ask = p.copy[0].text.clone();
    p.use_control(&ask);
    // a click on a table of the Data pane unrolls it: its fields are listed after it
    let after = |p: &Page| {
        let all = p.all();
        let at = all.iter().position(|e| e.text == "Sales").expect("the table");
        all.len() - at
    };
    let rolled = after(&p);
    assert_eq!(p.use_control("Sales"), Some(Used::Clicked));
    assert!(after(&p) > rolled, "{:#?}", p.copy);
    assert!(!p.said.iter().any(|s| s.contains("Sales")), "{:?}", p.said);
    // on the control that has the window's focus too, whose new state its element says
    p.h.get_by_role_and_label(Role::Button, "Insert").focus();
    p.steps(4);
    p.said.clear();
    p.use_control("Insert");
    assert_eq!(attribute(p.control("Insert"), "aria-pressed"), Some("true"));
    assert!(p.said.is_empty(), "{:?}", p.said);
    // a visual's heading gives it the keyboard, and says that it is the one selected
    let chart = |e: &&Element| e.tag == "h3" && e.children[0].text.contains("column chart");
    let name = p.all().into_iter().find(chart).expect("the chart").children[0]
        .text
        .clone();
    assert_eq!(attribute(p.control(&name), "aria-pressed"), Some("false"));
    assert_eq!(p.use_control(&name), Some(Used::Entered));
    assert_eq!(attribute(p.control(&name), "aria-pressed"), Some("true"));
    assert_eq!(
        p.all().iter().filter(|e| e.tag == "table").count(),
        1,
        "its values"
    );
    // a dialog stands alone, named by its title; the live region says that the focus is in it
    p.said.clear();
    crate::options_dialog::open(p.h.state_mut(), crate::options_dialog::Page::GlobalDataLoad);
    p.steps(8);
    assert_eq!(p.headings(), ["Options"]);
    assert_eq!(
        p.said.iter().filter(|s| s.contains(", dialog")).count(),
        1,
        "{:?}",
        p.said
    );
    assert_eq!(p.use_control("Cancel"), Some(Used::Clicked));
    assert!(p.h.state().cmd.options.is_none());
    assert!(p.headings().contains(&"Data pane"), "{:?}", p.headings());
}

#[test]
fn the_words_follow_the_keyboard_and_the_pointer() {
    let mut p = Page::new();
    p.h.event_modifiers(
        Event::Key {
            key: Key::F6,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::CTRL,
        },
        Modifiers::CTRL,
    );
    p.steps(4);
    assert!(p.headings().contains(&"Ribbon"));
    p.h.state_mut().keyboard.keyboard = false;
    p.steps(2);
    assert_eq!(p.all().len(), 1, "the button again");
    // a reading view has the report in words instead
    p.h.state_mut().chrome = crate::reading::Chrome::Viewer;
    p.steps(2);
    assert!(p.copy.is_empty());
}

/// Every control of the window's own accessibility tree is in the words, or the reader would not
/// know of it.
#[test]
fn no_control_of_the_window_is_left_out_of_the_words() {
    let mut p = Page::new();
    let ask = p.copy[0].text.clone();
    p.use_control(&ask);
    let listed: Vec<&str> = p.all().iter().map(|e| e.text.as_str()).collect();
    let missing: Vec<String> =
        p.h.get_all_by(|n| {
            matches!(
                n.role(),
                Role::Button | Role::CheckBox | Role::TextInput | Role::ComboBox
            )
        })
        .filter_map(|n| n.accesskit_node().label())
        .filter(|name| !listed.iter().any(|t| t.starts_with(name.as_str())))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

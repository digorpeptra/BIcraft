//! A slicer's items in the accessibility tree and from the keyboard (G173; egui_kittest over an
//! engine session, the slicers of `slicer_scroll_ui_tests`): each item is a check box, a radio
//! button for a single-select slicer, named after its value with its checked state, inside a
//! group named after the slicer; Ctrl+Right on the focused slicer enters its items, the arrows,
//! Home and End move egui's focus between them (scrolling the slicer to an item past the ones
//! shown), Space selects as a click does, Ctrl+Space adds as Ctrl+click does, the status bar
//! says the change, and Escape gives the focus back to the slicer.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use super::backstage_tests::steps;
use super::slicer_scroll_ui_tests::{
    app, app_of, drawn, first, page, selected, session, settle, tiles_session,
};
use crate::App;
use crate::ribbon::VisualSel;

/// An item of the tree: its role, its name and its state.
type Node = (Role, String, Option<Toggled>);

/// The group of slicer `visual`'s items: its role, its name and its items (role, name, state).
fn group(h: &Harness<'_, App>, visual: &str) -> (Role, String, Vec<Node>) {
    let label = crate::visual_focus::order(h.state())
        .and_then(|(_, stops)| stops.into_iter().find(|s| s.name == visual))
        .map(|s| s.label)
        .unwrap_or_else(|| panic!("{visual} is not on the page"));
    let g = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().locate().0 == crate::slicer_items::group_id(visual).accesskit_id())
        .unwrap_or_else(|| panic!("no group for {visual}"));
    let a = g.accesskit_node();
    assert_eq!(a.label().as_deref(), Some(label.as_str()));
    let items = a
        .children()
        .map(|c| (c.role(), c.label().unwrap_or_default(), c.toggled()))
        .collect();
    (a.role(), label, items)
}

fn focused(h: &Harness<'_, App>) -> Option<egui::Id> {
    h.ctx.memory(|m| m.focused())
}

/// Slicer `visual` selected and focused, then Ctrl+Right: the keyboard is in its items.
fn enter(h: &mut Harness<'_, App>, visual: &str) {
    let page = page(h);
    h.state_mut().cmd.visual = Some(VisualSel {
        page,
        visual: visual.into(),
    });
    h.ctx
        .memory_mut(|m| m.request_focus(crate::visual_focus::id(visual)));
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::ArrowRight);
    steps(h, 3);
}

fn press(h: &mut Harness<'_, App>, key: Key, m: Modifiers) {
    h.key_press_modifiers(m, key);
    settle(h);
    steps(h, 2);
}

#[test]
fn a_slicers_items_are_check_boxes_named_after_their_values() {
    let mut h = app();
    let (role, name, items) = group(&h, "list");
    assert_eq!(role, Role::Group, "{name}");
    assert!(name.contains("Name"), "{name}");
    // the items shown, in order, unchecked
    let names: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
    assert_eq!(names.first(), Some(&"V000"), "{names:?}");
    assert!(names.len() > 3 && names.len() < 300, "{names:?}");
    assert!(
        items
            .iter()
            .all(|i| i.0 == Role::CheckBox && i.2 == Some(Toggled::False)),
        "{items:?}"
    );
    // a selected value is checked; the button slicer's tiles (filtered by it) are check boxes too
    let pg = page(&h);
    h.state_mut().interact(json!({
        "action": "slicer_toggle", "page": pg, "visual": "list", "value": "V001"
    }));
    settle(&mut h);
    let (_, _, items) = group(&h, "list");
    let state = |v: &str| items.iter().find(|i| i.1 == v).and_then(|i| i.2);
    assert_eq!(state("V001"), Some(Toggled::True), "{items:?}");
    assert_eq!(state("V000"), Some(Toggled::False), "{items:?}");
    let (_, _, tiles) = group(&h, "buttons");
    assert!(
        tiles.iter().any(|i| i.0 == Role::CheckBox && i.1 == "V001"),
        "{tiles:?}"
    );
}

#[test]
fn a_single_select_slicer_has_radio_buttons() {
    let h = app();
    // the new list slicer is single select by default
    let (role, _, items) = group(&h, "newlist");
    assert_eq!(role, Role::RadioGroup);
    assert!(!items.is_empty());
    assert!(items.iter().all(|i| i.0 == Role::RadioButton), "{items:?}");
}

#[test]
fn space_and_ctrl_space_select_as_clicks_do() {
    let mut h = app();
    enter(&mut h, "list");
    assert_eq!(focused(&h), Some(crate::slicer_items::id("list", 0)));
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(focused(&h), Some(crate::slicer_items::id("list", 1)));
    press(&mut h, Key::Space, Modifiers::NONE);
    assert_eq!(selected(&h, "list"), vec!["V001".to_string()]);
    assert!(h.state().status.contains("V001"), "{}", h.state().status);
    // Ctrl+Space adds, as Ctrl+click does
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    press(&mut h, Key::Space, Modifiers::COMMAND);
    let mut sel = selected(&h, "list");
    sel.sort();
    assert_eq!(sel, vec!["V001".to_string(), "V002".to_string()]);
    let (_, _, items) = group(&h, "list");
    let state = |v: &str| items.iter().find(|i| i.1 == v).and_then(|i| i.2);
    assert_eq!(state("V002"), Some(Toggled::True), "{items:?}");
    assert_eq!(focused(&h), Some(crate::slicer_items::id("list", 2)));
    // Escape: back to the slicer
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert_eq!(focused(&h), Some(crate::visual_focus::id("list")));
}

#[test]
fn focusing_an_item_past_the_first_page_scrolls_the_slicer() {
    let mut h = app();
    for (name, last) in [("list", "V299"), ("buttons", "V299")] {
        enter(&mut h, name);
        assert_eq!(first(&h, name), 0, "{name}");
        press(&mut h, Key::End, Modifiers::NONE);
        assert!(first(&h, name) > 0, "{name}");
        assert!(
            drawn(&h, name).contains(&last.to_string()),
            "{name}: {:?}",
            drawn(&h, name)
        );
        assert_eq!(focused(&h), Some(crate::slicer_items::id(name, 299)), "{name}");
        // Home goes back to the first
        press(&mut h, Key::Home, Modifiers::NONE);
        assert_eq!(first(&h, name), 0, "{name}");
        assert_eq!(focused(&h), Some(crate::slicer_items::id(name, 0)), "{name}");
        press(&mut h, Key::Escape, Modifiers::NONE);
    }
    // the down arrow past the last item shown scrolls by one
    enter(&mut h, "newlist");
    let shown = drawn(&h, "newlist").len();
    for _ in 0..shown {
        press(&mut h, Key::ArrowDown, Modifiers::NONE);
    }
    assert_eq!(focused(&h), Some(crate::slicer_items::id("newlist", shown)));
    assert!(first(&h, "newlist") > 0);
}

#[test]
fn the_arrows_past_the_tiles_shown_scroll_a_horizontal_slicer_sideways() {
    // a classic slicer's tiles scroll sideways (G165): the right arrow past the last tile shown
    // scrolls by one tile, End reaches the last of the 300 and Home the first
    let mut h = app_of(tiles_session);
    enter(&mut h, "tiles");
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 0)));
    let shown = drawn(&h, "tiles").len();
    assert!(shown > 0 && shown < 300, "{shown}");
    for _ in 0..shown {
        press(&mut h, Key::ArrowRight, Modifiers::NONE);
    }
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", shown)));
    assert_eq!(first(&h, "tiles"), 1);
    press(&mut h, Key::End, Modifiers::NONE);
    assert!(
        drawn(&h, "tiles").contains(&"V299".to_string()),
        "{:?}",
        drawn(&h, "tiles")
    );
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 299)));
    press(&mut h, Key::Home, Modifiers::NONE);
    assert_eq!(first(&h, "tiles"), 0);
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 0)));
}

/// The slicers of `slicer_scroll_ui_tests` and a classic dropdown slicer `drop`, single select.
fn dropdown_session() -> bicraft_engine::Session {
    let mut s = session();
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    let r = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": "slicer", "x": 40, "y": 400, "width": 300, "height": 60,
                    "fields": [{"role": "Values", "field": "Items[Name]"}]}),
        )
        .unwrap();
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": made, "objects": [
            {"object": "data", "property": "mode", "value": "Dropdown"},
            {"object": "selection", "property": "singleSelect", "value": true}]}),
    )
    .unwrap();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.first_mut())
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "drop".into();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

#[test]
fn ctrl_right_opens_a_dropdown_slicers_list_of_radio_buttons() {
    let mut h = app_of(dropdown_session);
    enter(&mut h, "drop");
    assert!(h.state().popup.is_some(), "the list is open");
    // a radio group named after the slicer, its first item focused
    let label = crate::visual_focus::order(h.state())
        .and_then(|(_, stops)| stops.into_iter().find(|s| s.name == "drop"))
        .map(|s| s.label)
        .unwrap();
    let g = h
        .root()
        .children_recursive()
        .find(|n| {
            n.accesskit_node().role() == Role::RadioGroup
                && n.accesskit_node().label().as_deref() == Some(label.as_str())
        })
        .unwrap_or_else(|| panic!("no radio group named {label}"));
    let items: Vec<(Role, String, bool)> = g
        .accesskit_node()
        .children()
        .map(|c| (c.role(), c.label().unwrap_or_default(), c.is_focused()))
        .collect();
    assert_eq!(
        items.first().map(|i| (i.0, i.1.as_str(), i.2)),
        Some((Role::RadioButton, "V000", true)),
        "{items:?}"
    );
    // Space picks it
    press(&mut h, Key::Space, Modifiers::NONE);
    assert_eq!(selected(&h, "drop"), vec!["V000".to_string()]);
    // Escape closes the list and gives the focus back to the slicer
    enter(&mut h, "drop");
    assert!(h.state().popup.is_some());
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().popup.is_none());
    assert_eq!(focused(&h), Some(crate::visual_focus::id("drop")));
}

/// From right to left (G256) the next tile is at the left, and so is the key that goes to it.
#[test]
fn the_left_arrow_goes_on_in_a_slicer_read_from_right_to_left() {
    let mut h = app_of(tiles_session);
    let page = page(&h);
    h.state_mut().run(
        crate::actions::Call {
            id: "page.set_direction",
            params: json!({"page": page, "visual": "tiles", "direction": "rtl"}),
        },
        crate::app::Then::Nothing,
    );
    settle(&mut h);
    enter(&mut h, "tiles");
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 0)));
    press(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 1)));
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(focused(&h), Some(crate::slicer_items::id("tiles", 0)));
}

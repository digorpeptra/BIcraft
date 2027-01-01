//! Slicers of several fields in the window (G29): the arrow of an item and what is under it, by the pointer and
//! from the keyboard, in a list and in the list of a dropdown.

use bicraft_engine::Session;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::slicer_scroll_ui_tests::{app_of, page, settle};
use crate::App;
use crate::ribbon::VisualSel;

/// Two years of three months: a slicer `list` of both, a dropdown `drop` of both, a card `total`.
fn years() -> Session {
    let mut s = Session::new();
    let m = r#"#table({"Year", "Month", "Amount"}, {{2024, "Jan", 1}, {2024, "Feb", 2}, {2024, "Mar", 4}, {2025, "Jan", 8}, {2025, "Feb", 16}, {2025, "Mar", 32}})"#;
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Years"}));
    run(
        "table.add",
        json!({"name": "S", "partition": {"source_type": "m", "expression": m}}),
    );
    for (name, ty) in [("Year", "int64"), ("Month", "string"), ("Amount", "int64")] {
        run("column.add", json!({"table": "S", "name": name, "data_type": ty}));
    }
    run(
        "measure.add",
        json!({"table": "S", "name": "Total", "expression": "SUM(S[Amount])"}),
    );
    run("report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let both = json!([{"role": "Values", "field": "S[Year]"}, {"role": "Values", "field": "S[Month]"}]);
    for (ty, y, h, fields) in [
        ("slicer", 20, 300, both.clone()),
        ("slicer", 340, 70, both),
        ("card", 430, 150, json!([{"role": "Values", "field": "[Total]"}])),
    ] {
        let p = json!({"page": page, "visual_type": ty, "x": 20, "y": y, "width": 300, "height": h, "fields": fields});
        s.execute("visual.add", &p).unwrap();
    }
    let drop = s.report.as_ref().unwrap().pages[0].visuals[1].name.clone();
    let object = json!([{"object": "data", "property": "mode", "value": "Dropdown"}]);
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": drop, "objects": object}),
    )
    .unwrap();
    for (v, name) in s.report.as_mut().unwrap().pages[0]
        .visuals
        .iter_mut()
        .zip(["list", "drop", "total"])
    {
        v.name = name.into();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn total(h: &Harness<'_, App>) -> Value {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    all.iter().find(|v| v["name"] == "total").unwrap()["data"]["rows"][0][0].clone()
}

/// An item as the page says it: its name, its level, whether it is open, whether it is ticked.
type Said = (String, Option<usize>, Option<bool>, Option<Toggled>);

/// The items of `list`, in order.
fn items(h: &Harness<'_, App>) -> Vec<Said> {
    let id = crate::slicer_items::group_id("list").accesskit_id();
    let all = h.root().children_recursive();
    let g = all
        .into_iter()
        .find(|n| n.accesskit_node().locate().0 == id)
        .unwrap();
    let of = g.accesskit_node().children();
    of.map(|c| {
        let d = c.data();
        (
            c.label().unwrap_or_default(),
            d.level(),
            d.is_expanded(),
            c.toggled(),
        )
    })
    .collect()
}

fn names(h: &Harness<'_, App>) -> Vec<String> {
    items(h).into_iter().map(|i| i.0).collect()
}

fn press(h: &mut Harness<'_, App>, key: Key, m: Modifiers) {
    h.key_press_modifiers(m, key);
    settle(h);
    steps(h, 2);
}

#[test]
fn an_items_arrow_opens_it_and_its_items_are_chosen_alone() {
    let mut h = app_of(years);
    assert_eq!(names(&h), ["2024", "2025"]);
    // the arrow: a click at the start of the row of 2025
    let arrow = {
        let (_, Ok(img)) = h.state().shown.as_ref().unwrap() else {
            panic!("no page")
        };
        let send = |x: &bicraft_render::hits::Hit| match &x.action {
            bicraft_render::hits::HitAction::Send { action, .. } => Some(action.clone()),
            _ => None,
        };
        let hit = img
            .hits
            .iter()
            .rfind(|x| send(x).is_some_and(|a| a["action"] == "slicer_open" && a["path"] == json!([2025])));
        let (x, y, w, hh) = hit.unwrap().shape.bounds();
        // (over the row, which would tick the year)
        assert!(bicraft_render::hits::hit_at(&img.hits, x + w / 2.0, y + hh / 2.0) == hit);
        pos2(x + w / 2.0, y + hh / 2.0)
    };
    let placed = h.state().placed.unwrap();
    let at = placed.rect.min + arrow.to_vec2() * placed.zoom;
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        let button = egui::PointerButton::Primary;
        h.event(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    settle(&mut h);
    steps(&mut h, 2);
    assert_eq!(
        names(&h),
        ["2024", "2025", "Feb", "Jan", "Mar"].map(String::from).to_vec()
    );
    assert_eq!(total(&h), 63, "opening chooses nothing");
}

#[test]
fn the_arrows_open_and_close_as_in_a_tree() {
    let mut h = app_of(years);
    let pg = page(&h);
    h.state_mut().cmd.visual = Some(VisualSel {
        page: pg,
        visual: "list".into(),
    });
    h.ctx
        .memory_mut(|m| m.request_focus(crate::visual_focus::id("list")));
    steps(&mut h, 2);
    press(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    // the first year opens; its second month with Space
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(names(&h), ["2024", "Feb", "Jan", "Mar", "2025"]);
    assert!(h.state().status.contains("2024"), "{}", h.state().status);
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    press(&mut h, Key::Space, Modifiers::NONE);
    assert_eq!(total(&h), 1);
    let all = items(&h);
    assert_eq!((all[0].1, all[0].2), (Some(1), Some(true)), "{all:?}");
    assert_eq!((all[2].1, all[2].2), (Some(2), None), "{all:?}");
    assert_eq!(all[2].3, Some(Toggled::True));
    assert_ne!(all[0].3, Some(Toggled::True), "2024 is ticked in part");
    // the two others with Ctrl: the year is then whole, and one path says it
    press(&mut h, Key::ArrowUp, Modifiers::NONE);
    press(&mut h, Key::Space, Modifiers::COMMAND);
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    press(&mut h, Key::ArrowDown, Modifiers::NONE);
    press(&mut h, Key::Space, Modifiers::COMMAND);
    assert_eq!(total(&h), 7);
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let list = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    assert_eq!(list[0]["slicer"]["paths"], json!([[2024]]));
    // back on the year: the other arrow closes it
    press(&mut h, Key::Home, Modifiers::NONE);
    press(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(names(&h), ["2024", "2025"]);
}

#[test]
fn a_dropdowns_list_opens_its_items_and_stays() {
    let mut h = app_of(years);
    let pg = page(&h);
    h.state_mut().cmd.visual = Some(VisualSel {
        page: pg,
        visual: "drop".into(),
    });
    h.ctx
        .memory_mut(|m| m.request_focus(crate::visual_focus::id("drop")));
    steps(&mut h, 2);
    press(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    assert!(h.state().popup.is_some());
    h.get_by_role_and_label(Role::Button, "Expand 2025").click();
    settle(&mut h);
    steps(&mut h, 2);
    assert!(h.state().popup.is_some(), "the list stays to choose in it");
    let feb = h
        .get_all_by_label("Feb")
        .find(|n| n.accesskit_node().role() == Role::CheckBox);
    feb.unwrap().click();
    settle(&mut h);
    assert_eq!(total(&h), 16);
}

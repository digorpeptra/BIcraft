//! Icons of the values: the ribbon's button opens the window on the selected visual, Propose finds an icon by
//! the words of each value and puts none, one is picked for another value, Apply sends what changed and the
//! window closes; without one of BIcraft's visuals selected it says so. `BICRAFT_FRAME_SHOTS=DIR` writes the
//! window, light and dark.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use super::pq_columns_ui_tests::shot;
use crate::App;
use crate::ribbon::VisualSel;
use crate::shell::Caps;
use crate::theme::Brightness;

fn session() -> Session {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Power"}));
    run(
        "table.enter_data",
        json!({"name": "Power", "columns": [{"name": "Energy", "type": "string"}, {"name": "Share", "type": "int64"}],
               "rows": [["Wind", 35], ["Solar", 25], ["Hydro", 22], ["Zeta", 18]]}),
    );
    run(
        "measure.add",
        json!({"table": "Power", "name": "Production", "expression": "SUM(Power[Share])"}),
    );
    run("report.new", json!({}));
    let kinds = run("report.custom_visuals", json!({}))["bicraft"].clone();
    let ring = kinds
        .as_array()
        .unwrap()
        .iter()
        .find_map(|v| v["guid"].as_str().filter(|g| g.contains("Ring")))
        .unwrap()
        .to_string();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": ring, "x": 40, "y": 40, "width": 460, "height": 300,
                "fields": [{"role": "category", "field": "Power[Energy]"}, {"role": "value", "field": "[Production]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("power.pbip"));
    let mut h = harness(app, (1400.0, 1000.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn select(h: &mut Harness<'_, App>) {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let page = &snap["report"]["pages"][0];
    let text = |v: &Value| v["name"].as_str().unwrap().to_string();
    h.state_mut().cmd.visual = Some(VisualSel {
        page: text(page),
        visual: text(&page["visuals"][0]),
    });
    steps(h, 3);
}

fn press(h: &mut Harness<'_, App>, name: &str) {
    h.get_all_by_role(Role::Button)
        .rfind(|n| n.accesskit_node().label().as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no button {name}"))
        .click_accesskit();
    steps(h, 3);
}

#[test]
fn icons_are_proposed_picked_and_put() {
    let mut h = app();
    crate::ribbon::invoke(h.state_mut(), "visual.icons", json!({}));
    steps(&mut h, 2);
    assert!(h.state().cmd.value_icons.is_none(), "nothing is selected");
    assert!(h.state().status.contains("Select one"), "{}", h.state().status);
    select(&mut h);
    crate::ribbon::invoke(h.state_mut(), "visual.icons", json!({}));
    steps(&mut h, 3);
    press(&mut h, "Propose icons");
    assert!(
        h.state().status.contains("3 icons proposed"),
        "{}",
        h.state().status
    );
    assert!(
        !h.state().sent.iter().any(|c| c.id == "visual.icons"),
        "nothing is put yet"
    );
    // the one its words say nothing of: picked by hand
    press(&mut h, "Zeta, no icon");
    let w = h.state_mut().cmd.value_icons.as_mut().unwrap();
    w.query = "anchor".into();
    steps(&mut h, 3);
    press(&mut h, "anchor");
    for (b, name) in [
        (Brightness::Light, "window-light.png"),
        (Brightness::Dark, "window-dark.png"),
    ] {
        h.state_mut().set_theme(b);
        steps(&mut h, 3);
        shot(&mut h, name);
    }
    h.state_mut().fonts = false;
    h.state_mut().applied = None;
    steps(&mut h, 3);
    press(&mut h, "Apply");
    steps(&mut h, 8);
    let sent = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.icons")
        .unwrap()
        .params
        .clone();
    assert_eq!(
        sent["values"],
        json!({"Wind": {"icon": "wind"}, "Solar": {"icon": "sun"}, "Hydro": {"icon": "droplets"}, "Zeta": {"icon": "anchor"}})
    );
    assert!(sent.get("others").is_none(), "{sent}");
    assert!(h.state().cmd.value_icons.is_none(), "{:?}", h.state().error);
    // open again: what the visual has is there, and there is nothing to apply
    crate::ribbon::invoke(h.state_mut(), "visual.icons", json!({}));
    steps(&mut h, 3);
    let w = h.state().cmd.value_icons.as_ref().unwrap();
    assert_eq!(w.rows.iter().filter(|r| r.icon.is_some()).count(), 4);
    assert!(crate::value_icons_ui::call(w).is_none());
}

/// An image of the report's own and one of a file are icons as Lucide's are; a rule by the figure is added, set and
/// put before another, and nothing is applied while one has no icon.
#[test]
fn images_and_rules_by_the_figure_are_set_in_the_window() {
    let mut h = app();
    select(&mut h);
    let sel = h.state().cmd.visual.clone().unwrap();
    let svg = |fill: &str| {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'><circle cx='16' cy='16' r='12' fill='{fill}'/></svg>"
        );
        bicraft_env::encode::base64(svg.as_bytes())
    };
    crate::ribbon::send(
        h.state_mut(),
        crate::registry::find("visual.icons").unwrap(),
        json!({"page": sel.page, "visual": sel.visual, "values": {"Hydro": {"image": "drop"}},
            "image_data": [{"name": "drop.svg", "data": svg("#0A84FF")}]}),
    );
    steps(&mut h, 12);
    assert_eq!(h.state().error, None);
    crate::ribbon::invoke(h.state_mut(), "visual.icons", json!({}));
    steps(&mut h, 3);
    // the report's image, for another value
    press(&mut h, "Wind, no icon");
    press(&mut h, "drop");
    // a file, for the next
    press(&mut h, "Solar, no icon");
    let data = svg("#FF9F0A");
    crate::rich::send_image(
        h.state_mut(),
        crate::rich::ImageTarget::ValueIcon,
        Some(data.clone()),
        None,
        "star.svg",
    );
    steps(&mut h, 3);
    press(&mut h, "Add a rule by the figure");
    {
        let w = h.state_mut().cmd.value_icons.as_mut().unwrap();
        let rule = w.rows.last_mut().unwrap().rule.as_mut().unwrap();
        (rule.test, rule.n, rule.to) = ("between".into(), 20.0, 30.0);
        w.query = "anchor".into();
    }
    steps(&mut h, 3);
    let apply = |h: &Harness<'_, App>| h.get_by_label("Apply").accesskit_node().is_disabled();
    assert!(apply(&h), "a rule without an icon");
    press(&mut h, "anchor");
    press(&mut h, "Add a rule by the figure");
    press(&mut h, "anchor");
    press(&mut h, "⬆");
    shot(&mut h, "window-rules.png");
    press(&mut h, "Apply");
    steps(&mut h, 8);
    let sent = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.icons")
        .unwrap();
    let p = sent.params.clone();
    assert_eq!(
        p["values"],
        json!({"Wind": {"image": "drop"}, "Solar": {"image": "star.svg"}})
    );
    assert_eq!(p["image_data"], json!([{"name": "star.svg", "data": data}]));
    assert_eq!(
        p["rules"],
        json!([{"if": "under", "n": 0.0, "icon": "anchor"}, {"if": "between", "n": 20.0, "to": 30.0, "icon": "anchor"}])
    );
    assert!(h.state().cmd.value_icons.is_none(), "{:?}", h.state().error);
    // open again: all is there
    crate::ribbon::invoke(h.state_mut(), "visual.icons", json!({}));
    steps(&mut h, 3);
    let w = h.state().cmd.value_icons.as_ref().unwrap();
    assert_eq!(w.rows.iter().filter(|r| r.image.is_some()).count(), 3);
    assert_eq!(w.rows.iter().filter(|r| r.rule.is_some()).count(), 2);
    assert!(crate::value_icons_ui::call(w).is_none());
}

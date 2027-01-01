//! The heat grid from the window (egui_kittest, over an engine session run in the test): the
//! gallery's cell and the visual's right-click menu turn a table of three fields into one, by a
//! click and by the keyboard; the status bar says what the model got; without such a visual the
//! cell asks for the fields.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, right_click, steps};
use super::harness;
use crate::App;
use crate::ribbon::VisualSel;
use crate::shell::Caps;

/// Visits(Day, Hour, N) with [Total]; on the page `t`, a table of the three, and `c`, a card.
fn session() -> Session {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let m = r#"#table({"Day", "Hour", "N"}, {{"Monday", 1, 3}, {"Tuesday", 1, 5}, {"Friday", 2, 8}, {"Sunday", 2, 1}})"#;
    run(&mut s, "model.new", json!({"name": "Visits"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Visits", "partition": {"source_type": "m", "expression": m}}),
    );
    for (c, ty) in [("Day", "string"), ("Hour", "int64"), ("N", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Visits", "name": c, "data_type": ty}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Visits", "name": "Total", "expression": "SUM(Visits[N])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, x, fields) in [
        ("tableEx", 40, &["Visits[Hour]", "Visits[Day]", "[Total]"][..]),
        ("card", 500, &["[Total]"]),
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": 40, "width": 400, "height": 300,
                   "fields": fields}),
        );
    }
    let visuals = &mut s.report.as_mut().unwrap().pages[0].visuals;
    for (v, name) in visuals.iter_mut().zip(["t", "c"]) {
        v.name = name.into();
    }
    s
}

fn open(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("visits.pbip"));
    let mut h = harness(app, (1500.0, 1000.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().placed.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn select(h: &mut Harness<'_, App>, visual: &str) -> VisualSel {
    let page = h.state().page_names()[0].0.clone();
    let sel = VisualSel {
        page,
        visual: visual.into(),
    };
    h.state_mut().cmd.visual = Some(sel.clone());
    steps(h, 3);
    sel
}

/// The type visual `t` has now.
fn kind(h: &Harness<'_, App>) -> String {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let list = snap["report"]["pages"][0]["visuals"].as_array().cloned().unwrap();
    let v = list.iter().find(|v| v["name"] == "t").unwrap();
    v["type"].as_str().unwrap().to_string()
}

#[test]
fn the_gallery_turns_a_table_of_three_fields_from_the_keyboard() {
    let mut h = open("en-US");
    select(&mut h, "t");
    h.get_by_label("Heat grid").focus();
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 6);
    assert_eq!(kind(&h), "pivotTable");
    // the column added to the model is said
    let said = h.state().status.clone();
    assert!(
        said.contains("Visits[Day]") && said.contains("Day order"),
        "{said}"
    );
    // one step back
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 5);
    assert_eq!(kind(&h), "tableEx");
}

#[test]
fn a_visual_of_other_fields_asks_for_them() {
    let mut h = open("fr-FR");
    select(&mut h, "c");
    h.get_by_label("Grille de chaleur").scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label("Grille de chaleur").click();
    steps(&mut h, 4);
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("visual.heat_grid"));
    assert!(!h.state().sent.iter().any(|c| c.id == "visual.heat_grid"));
}

#[test]
fn the_visual_menu_has_it_only_where_it_fits() {
    let mut h = open("fr-FR");
    let text = "Transformer en grille de chaleur";
    for (visual, there) in [("c", false), ("t", true)] {
        let sel = select(&mut h, visual);
        let at = crate::menus::visual_rect(h.state(), &sel).unwrap().center();
        let page = h.state().placed.unwrap();
        let at = page.rect.min + at.to_vec2() * page.zoom;
        right_click(&mut h, at);
        assert_eq!(h.query_by_label(text).is_some(), there, "{visual}");
        if there {
            h.get_by_label(text).click();
        } else {
            h.key_press(Key::Escape);
        }
        steps(&mut h, 6);
    }
    assert_eq!(kind(&h), "pivotTable");
    assert!(
        h.state().status.contains("ordre du calendrier"),
        "{}",
        h.state().status
    );
}

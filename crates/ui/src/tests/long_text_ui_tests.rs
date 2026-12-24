//! Long names and formulas in the main window: a field or a drop-down keeps its width, so what
//! stands beside it stays in the window.
//! Role: check text field (ui)

use std::path::Path;

use bicraft_engine::Session;
use egui::Rect;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::app::Tab;
use crate::model_view::Sel;
use crate::registry::Tab as RTab;
use crate::ribbon::VisualSel;
use crate::shell::Caps;

const TAIL: &str =
    " of every region and every channel since the beginning, restated in the currency of the group";

/// The names of the table, its columns and its measure, short or long.
fn names(long: bool) -> [String; 4] {
    ["Sales", "Category", "Amount", "Total"].map(|n| if long { format!("{n}{TAIL}") } else { n.into() })
}

fn session(long: bool) -> Session {
    let [t, category, amount, total] = names(long);
    let mut s = Session::new();
    let m = r#"#table({"C", "A"}, {{"Wheels", 100}, {"Toys", 5}})"#;
    let sum = format!("SUM('{t}'[{amount}])");
    let dax = if long { vec![sum; 12].join(" + ") } else { sum };
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": t, "name": category, "data_type": "string", "source_column": "C"}),
        ),
        (
            "column.add",
            json!({"table": t, "name": amount, "data_type": "double", "source_column": "A"}),
        ),
        (
            "measure.add",
            json!({"table": t, "name": total, "expression": dax}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "tableEx", "x": 100, "y": 100, "width": 300, "height": 200,
                "fields": [{"role": "Values", "field": format!("[{total}]")},
                           {"role": "Values", "field": format!("'{t}'[{category}]")}]}),
    )
    .unwrap();
    s
}

fn app(long: bool) -> Harness<'static, App> {
    let shell = engine_shell(Caps::DESKTOP, move || session(long));
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

/// Shows one of the places that hold the object's name or formula.
fn show(h: &mut Harness<'_, App>, place: &str, long: bool) {
    let [table, category, amount, name] = names(long);
    let sel = VisualSel {
        page: h.state().page_names()[0].0.clone(),
        visual: h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"]
            .as_str()
            .unwrap()
            .into(),
    };
    let app = h.state_mut();
    match place {
        "Measure tab" => {
            app.show_tab(Tab::Model);
            app.model_view.select(Some(Sel::Measure { table, name }));
            app.ribbon_tab = RTab::Measure;
        }
        "Table tab" => {
            app.show_tab(Tab::Data);
            app.cmd.data.table = Some(table);
            steps(h, 6);
            h.state_mut().cmd.data.column = Some(category);
            h.state_mut().ribbon_tab = RTab::Table;
        }
        "Column in the Model view" => {
            app.show_tab(Tab::Model);
            app.model_view.select(Some(Sel::Column { table, name: amount }));
            app.ribbon_tab = RTab::Table;
        }
        tab => {
            app.show_tab(Tab::Report);
            app.cmd.visual = Some(sel);
            app.prefs.panes.build = true;
            app.panes.format.tab = match tab {
                "Build" => crate::format_pane::Tab::Build,
                _ => crate::format_pane::Tab::Format,
            };
        }
    }
    steps(h, 8);
}

/// The controls on screen that hold a text: role, name and box.
fn controls(h: &Harness<'_, App>) -> Vec<(Role, String, Rect)> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            matches!(
                a.role(),
                Role::TextInput | Role::MultilineTextInput | Role::ComboBox | Role::Button | Role::CheckBox
            )
            .then(|| (a.role(), a.label().unwrap_or_default(), n.rect()))
        })
        .collect()
}

#[test]
fn long_names_and_formulas_move_nothing_out_of_the_window() {
    let (mut short, mut long) = (app(false), app(true));
    let mut wrong = Vec::new();
    for place in [
        "Measure tab",
        "Table tab",
        "Column in the Model view",
        "Build",
        "Format",
    ] {
        show(&mut short, place, false);
        show(&mut long, place, true);
        let (was, now) = (controls(&short), controls(&long));
        // a field is as wide as with a short name
        for (role, name, r) in &now {
            if matches!(role, Role::TextInput | Role::MultilineTextInput | Role::ComboBox)
                && let Some((_, _, s)) = was.iter().find(|(a, b, _)| a == role && b == name)
                && r.width() > s.width() + 1.0
            {
                wrong.push(format!(
                    "{place}: {role:?} {name:?} grew {} to {}",
                    s.width(),
                    r.width()
                ));
            }
        }
        // and nothing that was in the window is out of it
        for (role, name, r) in &was {
            if r.right() <= 1280.0
                && let Some((_, _, n)) = now.iter().find(|(a, b, _)| a == role && b == name)
                && n.right() > 1280.5
            {
                wrong.push(format!(
                    "{place}: {role:?} {name:?} went out of the window: {n:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

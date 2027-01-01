//! A visual pasted from another report asks which fields of this one it shows
//! (`fields_dialog.rs`), and the same window opens from the visual's menu.
//! Role: check replace field visual (ui)

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::fields_dialog::To;
use crate::shell::Caps;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap()
}

/// A model of one table (a town, a number, a measure of the same name in both reports) and a page.
fn session_of(table: &str, group: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": table}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": table, "columns": [{"name": group, "type": "text"}, {"name": "People", "type": "whole"}],
               "rows": [["Oslo", 3], ["Turin", 5]]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": table, "name": "Total", "expression": format!("SUM({table}[People])")}),
    );
    run(&mut s, "report.new", json!({}));
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A chart of the other report, as its clipboard holds it.
fn clip() -> Value {
    clip_of(session_of("Sales", "Family"))
}

fn clip_of(mut s: Session) -> Value {
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": "Sales[Family]"}, {"role": "Y", "field": "[Total]"}]}),
    );
    run(
        &mut s,
        "visual.copy",
        json!({"page": page, "visual": v["visual"]}),
    )["clip"]
        .clone()
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app =
        App::new(lang, engine_shell(Caps::DESKTOP, || session_of("Visits", "Town"))).with_sync_render();
    app.open_path(Path::new("visits.pbip"));
    let mut h = harness(app, (1280.0, 860.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 3);
    h
}

/// The fields of the first visual of the page, as the snapshot has them.
fn fields(h: &Harness<'_, App>) -> Vec<String> {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    snap["report"]["pages"][0]["visuals"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["text"].as_str().unwrap().replace('\'', ""))
        .collect()
}

fn choose(h: &mut Harness<'_, App>, combo: &str, item: &str) {
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some(combo))
        .click();
    steps(h, 3);
    h.get_by_label(item).click();
    steps(h, 3);
}

#[test]
fn a_pasted_visual_asks_for_the_fields_this_report_lacks() {
    let mut h = app("en-US");
    let c = clip();
    crate::canvas::paste(h.state_mut(), c);
    steps(&mut h, 6);
    let rows = h
        .state()
        .cmd
        .fields
        .clone()
        .expect("the window did not open")
        .rows;
    // the measure of the same name is already chosen, the family is not
    let to: Vec<&To> = rows.iter().map(|r| &r.to).collect();
    assert_eq!(to, [&To::Same, &To::Field("[Total]".into())], "{rows:?}");
    choose(&mut h, "Field to show for Sales[Family]", "Visits › Town");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    assert!(h.state().cmd.fields.is_none());
    assert_eq!(fields(&h), ["Visits[Town]", "[Total]"], "{:?}", h.state().error);
}

#[test]
fn the_menu_opens_the_window_on_the_fields_shown() {
    let mut h = app("fr-FR");
    let c = clip();
    crate::canvas::paste(h.state_mut(), c);
    steps(&mut h, 6);
    // left for later
    h.get_by_label("Annuler").click();
    steps(&mut h, 4);
    assert_eq!(fields(&h), ["Sales[Family]", "[Total]"]);
    crate::ribbon::invoke(h.state_mut(), crate::fields_dialog::REPLACE, json!({}));
    steps(&mut h, 3);
    assert_eq!(h.state().cmd.fields.as_ref().map(|d| d.rows.len()), Some(2));
    choose(&mut h, "Champ à montrer pour [Total]", "Ne pas le montrer");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    assert_eq!(fields(&h), ["Sales[Family]"]);
}

/// A measure this report lacks comes along with its formula; the column that one names is then asked, OK
/// waits for it, and one Undo takes the paste and the choice back.
#[test]
fn a_measure_comes_along_with_the_column_it_names() {
    let mut other = session_of("Sales", "Family");
    run(
        &mut other,
        "measure.rename",
        json!({"name": "Total", "new_name": "Turnover", "update_report": true}),
    );
    run(
        &mut other,
        "column.rename",
        json!({"table": "Sales", "name": "People", "new_name": "Amount"}),
    );
    let mut s = other;
    let c = {
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
                   "fields": [{"role": "Values", "field": "[Turnover]"}]}),
        );
        run(
            &mut s,
            "visual.copy",
            json!({"page": page, "visual": v["visual"]}),
        )["clip"]
            .clone()
    };
    let mut h = app("en-US");
    crate::canvas::paste(h.state_mut(), c);
    steps(&mut h, 6);
    let asked = |h: &Harness<'_, App>| {
        let d = h.state().cmd.fields.as_ref().unwrap();
        d.rows.iter().filter(|r| d.asked(r)).count()
    };
    assert_eq!(asked(&h), 1, "{:?}", h.state().cmd.fields);
    choose(&mut h, "Field to show for [Turnover]", "Bring its formula here");
    assert_eq!(asked(&h), 2, "the column its formula names");
    assert!(!h.state().cmd.fields.as_ref().unwrap().ready());
    choose(&mut h, "Field to show for Sales[Amount]", "Visits › People");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    assert_eq!(fields(&h), ["[Turnover]"], "{:?}", h.state().error);
    let measures = |h: &Harness<'_, App>| {
        h.state().loaded.as_ref().unwrap().snap["model"]["tables"][0]["measures"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(measures(&h), 2);
    crate::ribbon::invoke(h.state_mut(), "edit.undo", json!({}));
    steps(&mut h, 8);
    assert_eq!(measures(&h), 1);
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    assert_eq!(snap["report"]["pages"][0]["visuals"], json!([]));
}

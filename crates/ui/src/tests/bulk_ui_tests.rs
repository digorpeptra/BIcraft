//! Bulk model edits through the accessibility tree (egui_kittest, no GPU, G144): Modeling ›
//! Find and replace in DAX previews, leaves an unticked object out and applies as one
//! `model.replace_dax`, the result said in the status bar; New measures from a template on two
//! measures runs `measure.from_template`; the French labels.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// Sales(Amount, Qty) with [Total] and [Units], and a report of one page.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,Qty\n1.5,2\n2,3\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Units", "expression": "SUM(Sales[Qty])"}),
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
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    steps(h, 4);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

fn expression(h: &Harness<'_, App>, name: &str) -> Option<String> {
    h.state()
        .loaded
        .as_ref()?
        .snap
        .pointer("/model/tables/0/measures")?
        .as_array()?
        .iter()
        .find(|m| m.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|m| m.get("expression").and_then(Value::as_str))
        .map(str::to_string)
}

#[test]
fn find_and_replace_previews_then_applies_the_ticked_objects() {
    let mut h = app("en-US");
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 2);
    super::ribbon_tests::pick(&mut h, "Find and replace in DAX");
    {
        let d = h
            .state_mut()
            .cmd
            .bulk_replace
            .as_mut()
            .expect("the dialog is open");
        d.find = "SUM(".into();
        d.replace = "SUMX(Sales, ".into();
    }
    steps(&mut h, 2);
    // Apply waits for a preview
    assert!(last_sent(&h, "model.replace_dax").is_none());
    click(&mut h, "Preview");
    steps(&mut h, 6);
    h.get_by_label_contains("2 match(es) in 2 object(s)");
    // leave [Units] out
    click(&mut h, "Include measure `Sales`[Units]");
    click(&mut h, "Apply");
    steps(&mut h, 6);
    let p = last_sent(&h, "model.replace_dax").expect("model.replace_dax was not sent");
    assert_eq!(
        p["objects"],
        json!([{"kind": "measure", "table": "Sales", "name": "Total"}])
    );
    assert!(p.get("preview").is_none());
    assert_eq!(
        expression(&h, "Total").as_deref(),
        Some("SUMX(Sales, Sales[Amount])")
    );
    assert_eq!(expression(&h, "Units").as_deref(), Some("SUM(Sales[Qty])"));
    assert!(
        h.state().status.contains("Replaced 1 match"),
        "{}",
        h.state().status
    );
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn measures_from_a_template_on_two_measures() {
    let mut h = app("en-US");
    crate::ribbon::invoke(
        h.state_mut(),
        crate::bulk_dialog::TEMPLATE,
        json!({"measures": ["Total", "Units"]}),
    );
    steps(&mut h, 2);
    {
        let d = h
            .state_mut()
            .cmd
            .bulk_template
            .as_mut()
            .expect("the dialog is open");
        assert_eq!(d.measures.len(), 2);
        d.template = None;
        d.expression = "[{measure}] * 2".into();
        d.name = "{measure} x2".into();
    }
    steps(&mut h, 2);
    click(&mut h, "Preview");
    steps(&mut h, 6);
    let preview = h
        .state()
        .cmd
        .bulk_template
        .as_ref()
        .and_then(|d| d.preview.clone());
    assert!(
        h.query_by_label_contains("2 measure(s) to create").is_some(),
        "{preview:?} {:?} {:?}",
        h.state().error,
        h.state().cmd.bulk_template.as_ref().map(|d| d.asked.clone())
    );
    click(&mut h, "Create");
    steps(&mut h, 6);
    assert!(last_sent(&h, "measure.from_template").is_some());
    assert_eq!(expression(&h, "Units x2").as_deref(), Some("[Units] * 2"));
    assert!(h.state().cmd.bulk_template.is_none());
    assert!(
        h.state().status.contains("Created 2 measure"),
        "{}",
        h.state().status
    );
}

#[test]
fn the_dialogs_speak_french() {
    let mut h = app("fr-FR");
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 2);
    super::ribbon_tests::pick(&mut h, "Rechercher et remplacer dans le DAX");
    h.get_by_label("Respecter la casse");
    h.get_by_label("Mot entier");
    h.state_mut().cmd.bulk_replace = None;
    super::ribbon_tests::pick(&mut h, "Mesures depuis un gabarit");
    h.get_by_label("Cumul annuel");
    h.get_by_label("Évolution sur un an (%)");
}

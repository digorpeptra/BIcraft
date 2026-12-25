//! The read commands' answers in words (`readable.rs`): History goes back to a step, Where used
//! names objects and leads to them, Licences is text. Through the accessibility tree
//! (egui_kittest, no GPU), on an engine session run in the test.

use std::path::Path;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::analyze_ui_tests::broken;
use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::app::Tab;
use crate::shell::Caps;

fn app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, broken)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 6);
    h
}

fn send(h: &mut Harness<'_, App>, id: &str, params: Value) {
    let c = crate::registry::find(id).unwrap();
    crate::ribbon::send(h.state_mut(), c, params);
    steps(h, 6);
}

fn pages(h: &Harness<'_, App>) -> usize {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    snap.pointer("/report/pages")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

#[test]
fn history_lists_the_steps_in_words_and_goes_back() {
    let mut h = app();
    let before = pages(&h);
    send(&mut h, "page.add", json!({"display_name": "One"}));
    send(&mut h, "page.add", json!({"display_name": "Two"}));
    assert_eq!(pages(&h), before + 2);
    send(&mut h, "edit.history", json!({}));
    assert!(h.query_by_label("edit.history").is_none(), "no id");
    assert!(h.query_by_label_contains("can_undo").is_none(), "no keys");
    assert!(h.query_all_by_label("Page added").count() >= 2);
    h.get_by_label("Current state");
    // the step before the newest one
    let back: Vec<_> = h.query_all_by_label("Go back to here").collect();
    back.first().unwrap().click();
    steps(&mut h, 8);
    assert!(h.state().cmd.result.is_none(), "the window closes");
    assert_eq!(pages(&h), before + 1);
}

#[test]
fn where_used_names_objects_and_leads_to_them() {
    let mut h = app();
    send(&mut h, "model.usage", json!({"object": "[Total]"}));
    h.get_by_label("Measure [Total]");
    h.get_by_label("Used by the report");
    // the card that shows it, by its type, with its page: never its id
    h.get_by_label_contains("Visual · Page 1 · Card");
    let go: Vec<_> = h.query_all_by_label("Go to").collect();
    go.first().unwrap().click();
    steps(&mut h, 8);
    assert!(h.state().cmd.result.is_none());
    assert_eq!(h.state().tab, Tab::Report);
    assert_eq!(h.state().active_page(), 0);
    assert!(h.state().cmd.visual.is_some(), "the card is selected");
}

#[test]
fn licences_are_text() {
    let mut h = app();
    send(&mut h, "about.licenses", json!({}));
    h.get_by_label("BIcraft's licence");
    h.get_by_label("Third-party notices");
    assert!(h.query_by_label_contains("third_party_notices").is_none());
}

#[test]
fn best_practice_findings_say_what_is_wrong() {
    let mut h = app();
    send(&mut h, "model.analyze", json!({"default_rules": true}));
    let answer = h.state().cmd.result.as_ref().and_then(|r| r.1.clone());
    let answer = answer.and_then(Result::ok).unwrap_or_default();
    // the rules of the embedded set have a name and no message
    let named = answer["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f.get("message").is_none() && f["category"] != "Report references")
        .and_then(|f| f["rule_name"].as_str())
        .map(str::to_string)
        .expect("a finding of the embedded rules");
    assert!(h.query_all_by_label(&named).next().is_some(), "{named}");
}

#[test]
fn contrast_says_which_text_is_too_pale_and_leads_to_it() {
    let mut h = app();
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let at = |k: &str| snap.pointer(k).and_then(Value::as_str).unwrap().to_string();
    let (page, visual) = (at("/report/pages/0/name"), at("/report/pages/0/visuals/0/name"));
    send(
        &mut h,
        "visual.set_title",
        json!({"page": page, "visual": visual, "title": "Pale words", "color": "#DDDDDD"}),
    );
    send(&mut h, "report.contrast", json!({}));
    h.get_by_label_contains("Not enough contrast");
    h.get_by_label_contains("Pale words: #DDDDDD on #FFFFFF");
    assert!(h.query_by_label_contains("min_text").is_none(), "no keys");
    let go: Vec<_> = h.query_all_by_label("Go to").collect();
    go.first().unwrap().click();
    steps(&mut h, 8);
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.as_str()),
        Some(visual.as_str())
    );
}

/// What an answer says it did not check or list is said in words too, beside what it found.
#[test]
fn what_was_not_checked_is_said() {
    let h = app();
    let said = |id: &str, v: Value| {
        let lines = crate::readable::of(h.state(), id, &v).unwrap();
        format!("{lines:?}")
    };
    let analyzed = said(
        "model.analyze",
        json!({"findings": [], "findings_omitted": 7, "rules": [
            {"rule_id": "A", "rule_name": "Ambiguous paths", "status": "partial", "reason": "too many paths"}]}),
    );
    assert!(analyzed.contains("7 more not listed"), "{analyzed}");
    assert!(
        analyzed.contains("Ambiguous paths") && analyzed.contains("too many paths"),
        "{analyzed}"
    );
    let contrast = said(
        "report.contrast",
        json!({"passed": false, "failures": 3, "checked": 6000, "omitted": 1000, "pairs": [], "notes": []}),
    );
    let said = contrast.replace(['\u{a0}', ','], "");
    assert!(said.contains("1000 colour pairs not listed"), "{contrast}");
}

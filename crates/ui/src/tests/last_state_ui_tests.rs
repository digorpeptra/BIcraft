//! What a window says while a report shows values of an earlier session ([`crate::last_state`]).

use std::sync::Arc;

use bicraft_engine::Session;
use egui::accesskit::{Live, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell_for, steps, wait};
use super::harness;
use crate::App;
use crate::shell::Caps;
use crate::source::Loaded;

/// A card and a chart, both with their data.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "m": "let T = #table(type table [Kind = text, Amount = Int64.Type], {{\"Toys\", 3}, {\"Games\", 4}}) in T"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        (
            "visual.add",
            json!({"page": "Page 1", "visual_type": "card", "x": 20, "y": 20, "width": 300, "height": 200,
                   "fields": [{"role": "Values", "field": "[Total]"}]}),
        ),
        (
            "visual.add",
            json!({"page": "Page 1", "visual_type": "columnChart", "x": 400, "y": 20, "width": 500, "height": 400,
                   "fields": [{"role": "Category", "field": "Sales[Kind]"}, {"role": "Y", "field": "[Total]"}]}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

fn window(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell_for(Caps::DESKTOP, |_| session())).with_sync_render();
    app.open_path(std::path::Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    wait(&mut h, "the page", |h| h.state().shown.is_some());
    h
}

/// The window gets its snapshot again, with `change` made to its visuals.
fn change(h: &mut Harness<'_, App>, change: impl Fn(usize, &mut Value)) {
    let app = h.state_mut();
    let l = app.loaded.take().unwrap();
    let mut snap = Value::clone(&l.snap);
    let visuals = snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap();
    visuals.iter_mut().enumerate().for_each(|(i, v)| change(i, v));
    app.loaded = Some(Loaded {
        snap: Arc::new(snap),
        seq: l.seq + 1,
        ..l
    });
    steps(h, 3);
}

/// What the live region of the data says.
fn said(h: &Harness<'_, App>, text: &str) -> bool {
    h.query_all_by_label(text).any(|n| {
        let n = n.accesskit_node();
        n.role() == Role::Status && n.live() == Live::Polite
    })
}

#[test]
fn the_status_bar_says_that_the_data_is_updated_then_that_it_is() {
    for (lang, updating, done) in [
        ("en-US", "Updating data…", "Data up to date"),
        ("fr-FR", "Mise à jour des données…", "Données à jour"),
    ] {
        let mut h = window(lang);
        assert!(
            !said(&h, updating) && !said(&h, done),
            "{lang}: nothing to say of a page computed"
        );
        let drawn = |h: &Harness<'_, App>| h.state().shown.clone().unwrap().1.unwrap().rgba.clone();
        let before = drawn(&h);
        change(&mut h, |_, v| v["data"]["kept"] = json!(true));
        assert!(said(&h, updating) && !crate::control::idle(h.state()), "{lang}");
        assert!(drawn(&h) == before, "{lang}: the page is the same picture");
        change(&mut h, |_, v| {
            v["data"].as_object_mut().unwrap().remove("kept");
        });
        assert!(said(&h, done) && !said(&h, updating), "{lang}");
        h.input_mut().time = Some(60.0);
        steps(&mut h, 3);
        assert!(!said(&h, done), "{lang}: said once");
    }
}

/// Who reaches a visual hears that its values are of an earlier session, after its alt text, and no more once they
/// are this one's; the text a browser gives a screen reader says the same.
#[test]
fn a_visual_of_an_earlier_session_says_so_to_who_reaches_it() {
    let mut h = window("en-US");
    let told = |h: &Harness<'_, App>| -> Vec<Option<String>> {
        let names: Vec<String> = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_string())
            .collect();
        let (_, stops) = crate::visual_focus::order(h.state()).unwrap();
        names
            .iter()
            .map(|n| {
                let stop = stops.iter().find(|s| &s.name == n).unwrap();
                let node = h
                    .query_all_by_role(Role::Figure)
                    .find(|x| x.accesskit_node().label().as_deref() == Some(stop.label.as_str()));
                let said = node.unwrap().accesskit_node().description();
                assert_eq!(said, stop.alt, "the window and the text of the page");
                said
            })
            .collect()
    };
    assert_eq!(told(&h), [None, None]);
    change(&mut h, |i, v| match i {
        0 => {
            v["alt_text"] = json!("All we sold.");
            v["data"]["kept"] = json!(true);
        }
        _ => v["alt_text"] = json!("By kind."),
    });
    let all = Some("All we sold.".to_string());
    assert_eq!(
        told(&h),
        [
            Some("All we sold. Updating data…".into()),
            Some("By kind.".into())
        ]
    );
    change(&mut h, |_, v| {
        v["data"].as_object_mut().unwrap().remove("kept");
    });
    assert_eq!(told(&h)[0], all);
}

#[test]
fn a_visual_with_nothing_to_show_says_alone_that_it_loads() {
    let mut h = window("en-US");
    change(&mut h, |i, v| {
        if i == 1 {
            v["data"] = Value::Null;
        }
    });
    h.input_mut().time = Some(30.0);
    steps(&mut h, 3);
    let chart = h
        .get_all_by_label("Loading…")
        .map(|n| n.rect())
        .collect::<Vec<_>>();
    assert_eq!(chart.len(), 1);
    let p = h.state().placed.unwrap();
    let x = (chart[0].center().x - p.rect.min.x) / p.zoom;
    assert!((400.0..900.0).contains(&x), "on the chart: {x}");
    change(&mut h, |_, v| {
        v["data"] = json!({"status": "ok", "columns": [], "rows": []})
    });
    assert!(h.query_by_label("Loading…").is_none());
}

/// A visual whose question fails, or that has no data yet, offers no value under the pointer and says why
/// to who reaches it, in the words of the page.
#[test]
fn a_visual_without_its_data_says_why_and_offers_no_value() {
    let mut h = window("en-US");
    let tips = |h: &Harness<'_, App>| {
        let img = h.state().shown.clone().unwrap().1.unwrap();
        img.hits.iter().filter(|x| !x.tip.is_empty()).count()
    };
    assert!(tips(&h) > 0, "the chart has its values");
    let refused = "over the memory limit of 1 MB";
    for (data, words) in [
        (
            json!({"status": "error", "cause": "memory", "reason": refused}),
            "This visual can't show its data. Its data needs more memory",
        ),
        (
            json!({"status": "unavailable", "cause": "no_data", "reason": "no rows"}),
            "There is no data yet",
        ),
    ] {
        change(&mut h, |_, v| v["data"] = data.clone());
        wait(&mut h, "the page drawn again", |h| tips(h) == 0);
        let said: Vec<String> = h
            .query_all_by_role(Role::Figure)
            .filter_map(|n| n.accesskit_node().description())
            .collect();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said.iter().all(|t| t.contains(words)), "{said:?}");
    }
}

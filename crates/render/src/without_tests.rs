//! Every visual without values says why and draws no figure, whatever the cause, the size and the
//! language.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::empty_cases::{ORDINARY, OWN, visual};
use crate::{FontBook, PageImage, RenderOptions, render_page};

fn drawn(visuals: Vec<Value>, strings: Value) -> PageImage {
    let snap = json!({"version": 1, "model": {"culture": "en-US"}, "ui": {"strings": strings},
        "report": {"theme": null, "pages": [{"name": "p", "display_name": "P", "width": 400, "height": 300,
                                              "visuals": visuals}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    render_page(&snap, 0, &none, &FontBook::bundled_only(), &o).unwrap()
}

/// `data` of a visual without values, and the status and words it is drawn with.
fn cases() -> Vec<(Value, &'static str, &'static str)> {
    let said =
        |status: &str, cause: &str| json!({"status": status, "cause": cause, "reason": "needs 4711 bytes"});
    vec![
        (Value::Null, "pending", "has not been read yet"),
        (said("pending", "paused"), "pending", "are paused"),
        (said("unavailable", "no_data"), "no_data", "There is no data yet"),
        (
            json!({"status": "unavailable", "reason": "x 12"}),
            "no_data",
            "There is no data yet",
        ),
        (
            said("unavailable", "refresh_failed"),
            "no_data",
            "the last refresh failed",
        ),
        (said("unavailable", "refresh_file"), "no_data", "was not found"),
        (said("error", "memory"), "error", "more memory"),
        (
            said("error", "memory_machine"),
            "error",
            "the other programs leave",
        ),
        (said("unsupported", "time"), "error", "too long"),
        (said("error", "cancelled"), "error", "cancelled"),
        (said("error", "roles"), "error", "security roles"),
        (said("unsupported", "field"), "error", "cannot be found"),
        (said("error", "source"), "error", "gave no answer"),
        (said("error", "fault"), "error", "fault of BIcraft"),
        (
            json!({"status": "unsupported", "reason": "x 12"}),
            "error",
            "cannot compute",
        ),
        // of no known cause: the engine's words
        (
            json!({"status": "error", "reason": "the till is shut"}),
            "error",
            "the till is shut",
        ),
    ]
}

#[test]
fn no_visual_without_values_draws_a_figure() {
    let own = OWN.iter().map(|k| (k.0, true));
    let mut errors = Vec::new();
    for (ty, own) in own.chain(ORDINARY.iter().map(|k| (k.0, false))) {
        for (data, status, words) in cases() {
            for (w, h) in [(300.0, 200.0), (120.0, 80.0), (60.0, 34.0)] {
                let mut v = visual(ty, own, "one row", w, h);
                v["data"] = data.clone();
                for (f, name) in v["fields"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .zip(["Town", "Day", "Total", "Goal"])
                {
                    f["name"] = json!(name);
                }
                let img = drawn(vec![v], json!({}));
                let texts: Vec<&str> = img.texts.iter().map(|t| t.text.as_str()).collect();
                let all = texts.join(" ");
                let note = &img.visuals[0];
                // (the words that have no room are in a tooltip, which is no figure)
                let why =
                    |h: &&crate::hits::Hit| h.tip.iter().any(|(a, b)| a.contains(words) || b.contains(words));
                let marks = img.hits.iter().filter(|h| !why(h));
                let marks = marks.into_iter().any(|h| !h.tip.is_empty() || h.cell.is_some());
                let at = format!("{ty} (own: {own}), {words}, {w} x {h}");
                if note.status != status || marks || all.chars().any(|c| c.is_ascii_digit()) {
                    errors.push(format!("{at}: {} {all}", note.status));
                } else if w == 300.0 && !all.contains(words) {
                    errors.push(format!("{at}: not said: {all}"));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{} errors: {errors:#?}", errors.len());
}

/// A visual in error that is too small for its words shows a sign or the first of them, and its tooltip says them all (G1108).
#[test]
fn a_visual_too_small_for_why_it_is_empty_says_it_in_its_tooltip() {
    let mut errors = Vec::new();
    for (ty, _) in ORDINARY {
        for (data, _, words) in cases() {
            // (one no taller than its title too)
            for (w, h) in [
                (60.0, 34.0),
                (30.0, 60.0),
                (60.0, 16.0),
                (20.0, 16.0),
                (300.0, 200.0),
            ] {
                let mut v = visual(ty, false, "one row", w, h);
                v["data"] = data.clone();
                v["title"] = Value::Null;
                let img = drawn(vec![v], json!({}));
                let written: Vec<&str> = img.texts.iter().map(|t| t.text.as_str()).collect();
                let written = written.join(" ").replace(" …", "");
                let tips: Vec<&(String, String)> = img.hits.iter().flat_map(|h| &h.tip).collect();
                let whole = tips.iter().any(|(a, b)| a.contains(words) || b.contains(words));
                if !whole && !written.contains(words) {
                    errors.push(format!("{ty}, {words}, {w} x {h}: `{written}`, {tips:?}"));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{} errors: {errors:#?}", errors.len());
}

/// A report without data shows which fields it will show, and the words are the snapshot's.
#[test]
fn a_visual_without_data_names_its_fields_in_the_reader_s_language() {
    for (code, status) in [("no_data", "unavailable"), ("memory", "error")] {
        let strings: HashMap<&str, &str> = crate::without::strings("fr").collect();
        let mut v = visual("columnChart", false, "one row", 300.0, 200.0);
        v["fields"][0]["label"] = json!("Town");
        v["data"] = json!({"status": status, "cause": code});
        let img = drawn(vec![v], json!(strings));
        let all = img
            .texts
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let key = format!("cause_{code}");
        assert!(all.contains(strings[key.as_str()]), "{all}");
        assert_eq!(all.contains("Town"), code == "no_data", "{all}");
    }
}

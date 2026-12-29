//! The note of the amounts past the largest one Power BI holds: under the visual and in the tooltips of those points.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

const FRENCH: &str = "Au-delà du plus grand montant";

/// A page of one visual of type `kind`: the first amount is past the largest one, the second is not.
fn page(kind: &str, (w, h): (u32, u32), past: bool, french: bool) -> Value {
    let rows = json!([
        ["North", 1_844_000_000_000_000i64],
        ["South", 800_000_000_000_000i64]
    ]);
    let mut data = json!({"status": "ok", "rows": rows, "columns": [
        {"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "Total", "role": "Y", "kind": "measure"}]});
    if past {
        data["past_currency"] = json!(["Total"]);
    }
    let words = json!({"past_currency": format!("{FRENCH} que contient Power BI"), "note": "Remarque"});
    json!({"version": 1, "ui": {"language": "fr", "strings": if french { words } else { json!({}) }},
           "model": {"culture": "en-US", "tables": []},
           "report": {"pages": [{"name": "p", "width": 640, "height": 360, "visuals": [
               {"name": "v", "type": kind, "x": 10, "y": 10, "width": w, "height": h, "title": "T", "data": data,
                "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                           {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]}]}]}})
}

fn drawn(s: &Value) -> PageImage {
    let opts = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    render_page(
        s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &opts,
    )
    .unwrap()
}

fn texts(img: &PageImage) -> String {
    let all: Vec<&str> = img.texts.iter().map(|t| t.text.as_str()).collect();
    all.join(" ")
}

#[test]
fn a_visual_says_once_which_of_its_amounts_are_past_the_largest_one() {
    for kind in ["card", "tableEx", "clusteredColumnChart", "lineChart", "pieChart"] {
        for (past, french) in [(true, false), (true, true), (false, false)] {
            let img = drawn(&page(kind, (400, 220), past, french));
            let words = if french { FRENCH } else { "Past the largest amount" };
            let written = texts(&img).matches(words).count();
            assert_eq!(written, usize::from(past), "{kind}: {}", texts(&img));
            let note = img.visuals[0].note.clone().unwrap_or_default();
            assert_eq!(note.contains(&format!("Total — {words}")), past, "{kind}: {note}");
        }
        // too small for the words: a sign says them in its tooltip, and the visual's note
        let img = drawn(&page(kind, (90, 70), true, false));
        let said = |t: &str| t.contains("Past the largest");
        assert!(img.visuals[0].note.as_deref().is_some_and(said), "{kind}");
        assert!(
            img.hits.iter().any(|h| h.tip.iter().any(|r| said(&r.1))),
            "{kind}"
        );
        assert!(!said(&texts(&img)), "{kind}: {}", texts(&img));
    }
}

#[test]
fn only_the_points_past_the_largest_amount_say_so_in_their_tooltip() {
    for kind in ["clusteredColumnChart", "lineChart", "pieChart"] {
        let img = drawn(&page(kind, (400, 260), true, false));
        let says = |rows: &[(String, String)]| {
            rows.iter()
                .any(|r| r.0 == "Note" && r.1.starts_with("Past the largest"))
        };
        let of = |region: &str| -> Vec<bool> {
            let named = |h: &&hits::Hit| {
                h.tip_head.as_deref() == Some(region) || h.tip.first().is_some_and(|r| r.1 == region)
            };
            // (a legend's name has no value)
            img.hits
                .iter()
                .filter(named)
                .filter(|h| h.tip.len() + h.tip_marks.len() > 1)
                .map(|h| says(&h.tip))
                .collect()
        };
        let (north, south) = (of("North"), of("South"));
        assert!(!north.is_empty() && north.iter().all(|x| *x), "{kind}: {north:?}");
        assert!(
            !south.is_empty() && !south.iter().any(|x| *x),
            "{kind}: {south:?}"
        );
    }
    let img = drawn(&page("lineChart", (400, 260), true, false));
    let stops: Vec<usize> = img
        .plots
        .iter()
        .flat_map(|p| &p.stops)
        .map(|s| s.rows.len())
        .collect();
    assert_eq!(stops, [2, 1]);
}

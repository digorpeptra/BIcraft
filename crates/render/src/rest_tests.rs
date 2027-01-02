//! The groups past those a pie, a donut, a funnel, a treemap or a ribbon chart is given are drawn as one part (`data.rest`, G1404).

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::hits::{HitAction, hit_at};
use crate::{FontBook, PageImage, RenderOptions, render_page};

/// `data`: two groups given of five thousand, the others `rest`.
fn data(columns: Value, rows: Value, rest: Value) -> Value {
    json!({"status": "ok", "columns": columns, "rows": rows, "truncated": true, "total_rows": 5_000, "rest": rest})
}

fn drawn(kind: &str, d: &Value) -> PageImage {
    let v = json!({"name": "v", "type": kind, "x": 0, "y": 0, "width": 600, "height": 340, "data": d,
        "format": {"data_labels": true, "labels": {"label_style": "Category, percent of total"}},
        "fields": [{"role": "Category", "kind": "column", "table": "T", "name": "Who"}]});
    let snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p", "display_name": "P", "width": 640, "height": 360, "visuals": [v]}]}});
    let o = RenderOptions {
        text_dump: true,
        hits: true,
        system_fonts: false,
        ..RenderOptions::default()
    };
    render_page(
        &snap,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap()
}

fn texts(img: &PageImage) -> Vec<String> {
    img.texts.iter().map(|t| t.text.clone()).collect()
}

fn one_value() -> Value {
    json!([{"name": "Who", "role": "Category", "kind": "column", "data_type": "string"},
           {"name": "Total", "role": "Y", "kind": "measure"}])
}

/// The marks of the picture: their tooltips, and whether a click selects them.
fn marks(img: &PageImage) -> Vec<(String, bool)> {
    let of = |h: &crate::hits::Hit| {
        let tip: Vec<String> = h.tip.iter().map(|(a, b)| format!("{a}={b}")).collect();
        (tip.join(";"), matches!(h.action, HitAction::Send { .. }))
    };
    img.hits.iter().filter(|h| !h.tip.is_empty()).map(of).collect()
}

#[test]
fn the_others_are_a_part_that_selects_nothing() {
    let rest = json!({"rows": 4_998, "axis": null, "adds": [false, true], "data": [[null, 50]]});
    let d = data(one_value(), json!([["Ann", 30], ["Bob", 20]]), rest);
    for kind in ["pieChart", "donutChart", "funnel", "treemap", "waterfallChart"] {
        let img = drawn(kind, &d);
        let t = texts(&img);
        assert!(t.iter().any(|t| t.contains("Other (4,998)")), "{kind}: {t:?}");
        assert!(!t.iter().any(|t| t.contains("First rows")), "{kind}: {t:?}");
        let marks = marks(&img);
        let of = |name: &str| {
            marks
                .iter()
                .find(|m| m.0.contains(name))
                .unwrap_or_else(|| panic!("{kind} {name}: {marks:?}"))
        };
        assert!(of("Who=Ann").1 && of("Who=Bob").1, "{kind}");
        let other = of("Who=Other (4,998)");
        assert!(!other.1 && other.0.contains("Total=50"), "{kind}: {other:?}");
    }
    // a waterfall's total is that of them all
    let rest = json!({"rows": 4_998, "axis": null, "adds": [false, true], "data": [[null, 53]]});
    let t = texts(&drawn(
        "waterfallChart",
        &data(one_value(), d["rows"].clone(), rest),
    ));
    assert!(t.iter().any(|t| t == "103"), "{t:?}");
    // the shares are of the whole
    let t = texts(&drawn("pieChart", &d));
    assert!(
        t.iter().any(|t| t.contains("30.00%")) && t.iter().any(|t| t.contains("50.00%")),
        "{t:?}"
    );
    // the last stage is not among those given: its rate is not told
    let t = texts(&drawn("funnel", &d));
    assert!(
        t.iter().any(|t| t == "100%") && !t.iter().any(|t| t == "166.7%" || t == "66.7%"),
        "{t:?}"
    );
    // without it, the first rows alone, and it is said
    let mut d = d;
    d.as_object_mut().unwrap().remove("rest");
    let t = texts(&drawn("pieChart", &d));
    assert!(t.iter().any(|t| t.contains("First rows only")), "{t:?}");
}

/// The slice where the others are is lit by the part that is theirs.
#[test]
fn the_others_are_lit_in_part() {
    let rest = json!({"rows": 4_998, "axis": null, "adds": [false, true], "data": [[null, 50]], "highlights": [[null, 10]]});
    let mut d = data(one_value(), json!([["Ann", 30], ["Bob", 20]]), rest);
    d["highlights"] = json!([[null, 30], [null, null]]);
    let marks = marks(&drawn("treemap", &d));
    let other = marks.iter().find(|m| m.0.contains("Other")).unwrap();
    assert!(other.0.contains("=10"), "{other:?}");
}

/// A pie or a treemap with details has one part for the others, of no member of theirs.
#[test]
fn the_others_of_a_pie_with_details_are_one_part() {
    let columns = |second: &str| {
        json!([{"name": "Who", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "What", "role": second, "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}])
    };
    let rest = json!({"rows": 4_997, "axis": null, "adds": [false, false, true], "data": [[null, null, 50]]});
    let rows = json!([["Ann", "x", 30], ["Ann", "y", 15], ["Bob", "x", 20]]);
    for (kind, second) in [("pieChart", "Series"), ("treemap", "Category")] {
        let img = drawn(kind, &data(columns(second), rows.clone(), rest.clone()));
        let marks = marks(&img);
        let others: Vec<_> = marks.iter().filter(|m| m.0.contains("Other (4,997)")).collect();
        assert!(
            others.len() == 1 && !others[0].1 && !others[0].0.contains("What=x"),
            "{kind}: {marks:?}"
        );
        assert_eq!(marks.iter().filter(|m| m.1).count(), 3, "{kind}: {marks:?}");
    }
}

/// A ribbon chart has one category more, with a segment for each series, those of the others alone too.
#[test]
fn a_ribbon_chart_has_a_category_of_the_others() {
    let columns = json!([{"name": "Who", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "Year", "role": "Series", "kind": "column", "data_type": "int64"},
        {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rest = json!({"rows": 4_996, "axis": 0, "adds": [false, false, true], "data": [[null, 2024, 50], [null, 2026, 7]]});
    let rows = json!([
        ["Ann", 2024, 30],
        ["Ann", 2025, 15],
        ["Bob", 2024, 20],
        ["Bob", 2025, 5]
    ]);
    let img = drawn("ribbonChart", &data(columns, rows, rest));
    assert!(texts(&img).iter().any(|t| t == "Other"), "{:?}", texts(&img));
    let marks = marks(&img);
    let others: Vec<_> = marks.iter().filter(|m| m.0.contains("Who=Other")).collect();
    assert!(others.len() == 2 && others.iter().all(|m| !m.1), "{marks:?}");
    assert!(
        others.iter().any(|m| m.0.contains("Year=2026;Total=7")),
        "{others:?}"
    );
    assert_eq!(marks.iter().filter(|m| m.1).count(), 4, "{marks:?}");
    // (the pointer finds them)
    let (x, y) = (img.hits.iter())
        .find_map(|h| match &h.shape {
            crate::hits::HitShape::Rect { x, y, w, h: tall } if h.tip.iter().any(|t| t.1 == "Other") => {
                Some((x + w / 2.0, y + tall / 2.0))
            }
            _ => None,
        })
        .unwrap();
    assert!(
        hit_at(&img.hits, x, y)
            .unwrap()
            .tip
            .iter()
            .any(|t| t.1 == "Other")
    );
}

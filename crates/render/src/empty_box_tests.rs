//! No visual is an empty box without a word: every visual in every case that leaves it little or
//! nothing to draw (`testsupport/empty_cases.rs`) draws its data, or says why it does not.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::empty_cases::{CASES, ORDINARY, OWN, visual};
use crate::{FontBook, PageImage, RenderOptions, render_page};

fn page(visuals: Vec<Value>, w: f64, h: f64, o: &RenderOptions) -> PageImage {
    let snap = json!({"version": 1, "model": {"culture": "en-US"}, "report": {"theme": null, "pages": [
        {"name": "p", "display_name": "P", "width": w, "height": h, "visuals": visuals}]}});
    let none = HashMap::<String, Vec<u8>>::new();
    render_page(&snap, 0, &none, &FontBook::bundled_only(), o).unwrap()
}

/// What a visual without a mark of its data may say.
const WORDS: [&str; 8] = [
    "No values to draw.",
    "No value above zero to draw.",
    "Not enough room to draw.",
    "No item",
    "(Blank)",
    "Add fields to show data in this visual",
    "This visual can't show its data",
    "Choose World countries",
];

/// The values of the cases, as a card, a gauge, a KPI and a funnel write them.
const VALUES: [&str; 7] = ["40", "-40", "-66", "99", "0", "Infinity", "-Infinity"];

/// The texts of the visual in one line, but its title, and how many of its marks are data.
fn drawn(v: Value, o: &RenderOptions) -> (String, usize) {
    let (w, h) = (v["width"].as_f64().unwrap(), v["height"].as_f64().unwrap());
    let img = page(vec![v], w, h, o);
    let texts = img
        .texts
        .iter()
        .map(|t| t.text.as_str())
        .filter(|t| *t != "Heading");
    let marks = img
        .hits
        .iter()
        .filter(|h| !h.tip.is_empty() || h.check.is_some() || h.cell.is_some());
    (texts.collect::<Vec<_>>().join(" "), marks.count())
}

/// Whether `texts` say one of [`WORDS`], its last words cut when the visual is too small for them.
fn says(texts: &str, words: &str) -> bool {
    let start: String = words.chars().take(16).collect();
    texts.contains(words) || (texts.contains(&start) && texts.contains('…'))
}

#[test]
fn every_visual_draws_or_says_something_in_every_case() {
    let ways = [
        ("usual", [240.0, 160.0], false, false),
        ("small", [120.0, 80.0], false, false),
        ("right to left", [240.0, 160.0], true, false),
        ("high contrast", [240.0, 160.0], false, true),
    ];
    let mut errors = Vec::new();
    for (way, [w, h], rtl, high_contrast) in ways {
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
            high_contrast,
            ..RenderOptions::default()
        };
        let own = OWN.iter().map(|k| (k.0, true));
        for (ty, own) in own.chain(ORDINARY.iter().map(|k| (k.0, false))) {
            for case in CASES {
                let mut v = visual(ty, own, case, w, h);
                if rtl {
                    v["rtl"] = json!(true);
                }
                let (texts, marks) = drawn(v, &o);
                let name = format!("{ty}{} ({way}), {case}", if own { " (own)" } else { "" });
                let said: Vec<&str> = WORDS.into_iter().filter(|x| says(&texts, x)).collect();
                let want: &[&str] = match case {
                    "no field" => &["Add fields to show data in this visual"],
                    "field gone" | "refused" | "in error" | "hidden by a role" => {
                        &["This visual can't show its data"]
                    }
                    "no row" => &WORDS[..5],
                    // (a value written is one drawn)
                    _ if marks == 0 && !texts.split(' ').any(|t| VALUES.contains(&t)) => &WORDS[..5],
                    _ => continue,
                };
                let shaped = ty == "shapeMap" && said == ["Choose World countries"];
                if !shaped && !said.iter().any(|s| want.contains(s)) {
                    errors.push(format!("{name}: {marks} marks, `{texts}`"));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{} errors: {errors:#?}", errors.len());
}

/// Only blanks are not an empty plot, and zeros are not shares.
#[test]
fn a_chart_of_blanks_or_without_a_share_says_so() {
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    for (ty, _) in ORDINARY
        .iter()
        .filter(|k| k.0.ends_with("Chart") && k.0 != "ganttChart")
    {
        let (texts, _) = drawn(visual(ty, false, "only blanks", 300.0, 200.0), &o);
        assert_eq!(texts, "No values to draw.", "{ty}");
    }
    for ty in [
        "pieChart",
        "donutChart",
        "treemap",
        "ribbonChart",
        "columnChart",
        "hundredPercentStackedBarChart",
    ] {
        let (texts, _) = drawn(visual(ty, false, "all zero", 300.0, 200.0), &o);
        assert_eq!(texts, "No value above zero to draw.", "{ty}");
    }
    // a value of zero is drawn as one
    let (texts, _) = drawn(visual("lineChart", false, "all zero", 300.0, 200.0), &o);
    assert!(texts.contains("Item 0"), "{texts}");
}

/// An infinite value is written, in the page's words, and drawn to the end of the axis that the others
/// give: a card, a table, its total and a chart in Power BI Desktop 2.161.851.0 (2026-12-29).
#[test]
fn an_infinite_value_is_written_and_drawn() {
    let at = |ty: &str, rows: Value, totals: Value| {
        let mut v = visual(ty, false, "one row", 400.0, 300.0);
        v["data"]["rows"] = rows;
        v["data"]["totals"] = totals;
        v["data"]["total_rows"] = json!(3);
        let snap = json!({"version": 1, "model": {"culture": "fr-FR"},
            "ui": {"language": "fr-FR", "strings": {"infinity": "Infini"}},
            "report": {"pages": [{"name": "p", "width": 400, "height": 300, "visuals": [v]}]}});
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            hits: true,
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
    };
    let written = |img: &PageImage| img.texts.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    assert!(written(&at("card", json!([["Infinity"]]), Value::Null)).contains(&"Infini".to_string()));

    let rows = json!([["a", "Infinity"], ["b", "-Infinity"], ["c", 40]]);
    let texts = written(&at("tableEx", rows.clone(), json!([null, "Infinity"])));
    assert_eq!(texts.iter().filter(|t| *t == "Infini").count(), 2, "{texts:?}");
    assert!(texts.contains(&"-Infini".to_string()), "{texts:?}");
    // a total the engine did not give is no zero either
    let texts = written(&at("tableEx", json!([["a", "Infinity"], ["b", 40]]), Value::Null));
    assert_eq!(texts.iter().filter(|t| *t == "Infini").count(), 2, "{texts:?}");

    let img = at(
        "columnChart",
        json!([["a", "Infinity"], ["b", 20], ["c", 40]]),
        Value::Null,
    );
    let high: Vec<f32> = (img.hits.iter().filter(|h| !h.tip.is_empty()))
        .map(|h| match h.shape {
            crate::hits::HitShape::Rect { h, .. } => h,
            _ => 0.0,
        })
        .collect();
    assert_eq!(high.len(), 3, "{high:?}");
    assert!(high[0] >= high[2] && high[2] > high[1], "{high:?}");
}

/// What it says is in the language of the page's words.
#[test]
fn the_words_are_those_of_the_ui_language() {
    let v = visual("lineChart", false, "no row", 300.0, 200.0);
    let snap = json!({"version": 1, "ui": {"language": "fr-FR", "strings": {"no_values": "Aucune valeur."}},
        "report": {"pages": [{"name": "p", "width": 300, "height": 200, "visuals": [v]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let img = render_page(&snap, 0, &none, &FontBook::bundled_only(), &o).unwrap();
    assert!(img.texts.iter().any(|t| t.text == "Aucune valeur."));
}

/// The pictures to look at: BICRAFT_EMPTY_SHOTS=DIR cargo test -p bicraft-render --lib empty_box
#[test]
fn sheets() {
    let Ok(dir) = std::env::var("BICRAFT_EMPTY_SHOTS") else {
        return;
    };
    let kinds: Vec<(&str, bool)> = (OWN.iter().map(|k| (k.0, true)))
        .chain(ORDINARY.iter().map(|k| (k.0, false)))
        .collect();
    for (name, [w, h], rtl, night) in [
        ("usual", [240.0, 160.0], false, false),
        ("small", [120.0, 80.0], false, false),
        ("rtl", [240.0, 160.0], true, false),
        ("contrast", [240.0, 160.0], false, true),
    ] {
        for (n, rows) in kinds.chunks(9).enumerate() {
            let mut l = Vec::new();
            for (r, (ty, own)) in rows.iter().enumerate() {
                for (c, case) in CASES.iter().enumerate() {
                    let mut v = visual(ty, *own, case, w, h);
                    v["name"] = json!(format!("{ty}-{case}"));
                    v["title"] = json!(format!("{ty} {case}"));
                    v["x"] = json!(c as f64 * (w + 8.0) + 4.0);
                    v["y"] = json!(r as f64 * (h + 8.0) + 4.0);
                    v["format"] = json!({"border": {"show": true, "color": "#999999"}});
                    if rtl {
                        v["rtl"] = json!(true);
                    }
                    l.push(v);
                }
            }
            let o = RenderOptions {
                system_fonts: false,
                high_contrast: night,
                ..RenderOptions::default()
            };
            // (for the HTML viewer's page, drawn in a browser)
            std::fs::write(format!("{dir}/{name}-{n}.json"), json!(l).to_string()).unwrap();
            let img = page(l, 12.0 * (w + 8.0), rows.len() as f64 * (h + 8.0), &o);
            std::fs::write(format!("{dir}/{name}-{n}.png"), &img.png).unwrap();
        }
    }
}

/// G1086: why a shape map has no map, whole in a visual of the usual size.
#[test]
fn a_shape_map_without_a_map_says_all_of_it() {
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let (texts, _) = drawn(visual("shapeMap", false, "one row", 240.0, 160.0), &o);
    let whole = "Choose World countries (Natural Earth) or add a custom map";
    assert!(texts.contains(whole), "{texts}");
}

/// G1087: a value is whole however narrow the classic KPI, and keeps the size seen in Desktop at 200 px.
#[test]
fn a_narrow_kpi_shows_its_whole_value() {
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let value = |w: f64, h: f64| {
        let mut v = visual("kpi", false, "one row", w, h);
        v["fields"] = json!([{"role": "Indicator", "kind": "measure", "table": "T", "name": "V"},
            {"role": "TrendLine", "kind": "column", "table": "T", "name": "K"}]);
        v["data"] = json!({"status": "ok", "rows": [["a", 253_460.0], ["b", 253_460.0]], "columns": [
            {"name": "K", "role": "TrendLine", "kind": "column", "data_type": "string"},
            {"name": "V", "role": "Indicator", "kind": "measure"}]});
        let img = page(vec![v], w, h, &o);
        let run = img.texts.iter().find(|t| t.text == "253.46K").cloned();
        run.unwrap_or_else(|| panic!("{:?}", img.texts))
    };
    let narrow = value(120.0, 80.0);
    assert!(
        !narrow.clipped && narrow.x >= 0.0 && narrow.x + narrow.w <= 120.0,
        "{narrow:?}"
    );
    let (seen, larger) = (value(200.0, 165.0), value(400.0, 330.0));
    assert!(seen.size == larger.size && narrow.size < seen.size, "{seen:?}");
}

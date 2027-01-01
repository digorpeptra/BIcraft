//! The key influencers visual: the placeholder names the fields and says Power BI computes it;
//! the estimate is drawn under its badge; hostile objects never crash.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn page(visual: Value) -> Value {
    json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 1000, "height": 560,
                   "visuals": [visual]}]}
    })
}

fn fields() -> Value {
    json!([
        {"role": "Target", "kind": "aggregation", "table": "T", "name": "Score", "function": "Sum", "label": "Score"},
        {"role": "ExplainBy", "kind": "column", "table": "T", "name": "Region", "label": "Region"},
        {"role": "ExplainBy", "kind": "column", "table": "T", "name": "Age", "label": "Age"}
    ])
}

fn visual(ki: Value) -> Value {
    json!({"name": "k", "type": "keyDriversVisual", "x": 10, "y": 10, "width": 900, "height": 500,
           "fields": fields(), "key_influencers": ki,
           "data": {"status": "unsupported", "reason": "visual type `keyDriversVisual` is not previewed"}})
}

fn run(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

fn all_text(img: &PageImage) -> String {
    img.texts
        .iter()
        .map(|t| t.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn estimate() -> Value {
    json!({"status": "ok", "method": "bicraft-1", "rows": 1200, "overall": 71.4, "tests": 6, "alpha": 0.008,
           "influencers": [
               {"field": 1, "kind": "is", "value": "North", "value_mean": 89.9, "rest_mean": 69.8, "effect": 20.1, "count": 300, "p": 0.0},
               {"field": 2, "kind": "up", "step": 10, "value_mean": 5.0, "rest_mean": 71.4, "effect": 5.0, "count": 1200, "p": 0.0}],
           "fields": [{"field": 1, "numeric": false, "bars": [
               {"value": "North", "mean": 89.9, "count": 300}, {"value": "East", "mean": 70.1, "count": 300},
               {"value": "South", "mean": 69.9, "count": 300}, {"value": "West", "mean": 69.5, "count": 300}]}],
           "segments": [{"conditions": [{"field": 1, "op": "is", "value": "North"}, {"field": 2, "op": "above", "value": 40}],
                         "mean": 99.0, "count": 150, "share": 0.125}]})
}

#[test]
fn the_placeholder_names_the_fields_and_power_bi() {
    let ki = json!({"analysis": "key_influencers", "target": 0, "explain_by": [1, 2], "details": [],
                    "target_kind": "numeric", "goal": "increase", "class": null, "mode": "placeholder"});
    let img = run(&page(visual(ki)));
    assert_eq!(img.visuals[0].status, "placeholder");
    let t = all_text(&img);
    for want in [
        "Key influencers",
        "Top segments",
        "Score to",
        "Increase",
        "Score",
        "Region, Age",
        "Computed by Power BI",
    ] {
        assert!(t.contains(want), "{want} missing in\n{t}");
    }
    assert!(!t.contains("BIcraft estimate"), "{t}");
    // a categorical target names its class; decrease is named
    let ki = json!({"target": 0, "explain_by": [1], "goal": "class", "class": "Yes", "target_kind": "categorical"});
    let t = all_text(&run(&page(visual(ki))));
    assert!(t.contains("Score to be") && t.contains("Yes"), "{t}");
    let ki = json!({"target": 0, "explain_by": [1], "goal": "decrease"});
    assert!(all_text(&run(&page(visual(ki)))).contains("Decrease"));
    // an estimate that is not there says why
    let ki = json!({"target": 0, "explain_by": [1], "mode": "estimate",
                    "estimate": {"status": "unsupported", "reason": "no Explain by field"}});
    let img = run(&page(visual(ki)));
    assert_eq!(img.visuals[0].status, "placeholder");
    assert!(all_text(&img).contains("no Explain by field"));
    // a snapshot without the object still names the fields from their roles
    let t = all_text(&run(&page(visual(Value::Null))));
    assert!(
        t.contains("Region, Age") && t.contains("Computed by Power BI"),
        "{t}"
    );
}

#[test]
fn the_estimate_is_drawn_under_its_badge() {
    let ki = json!({"analysis": "key_influencers", "target": 0, "explain_by": [1, 2], "goal": "increase",
                    "mode": "estimate", "estimate": estimate()});
    let img = run(&page(visual(ki.clone())));
    assert_eq!(img.visuals[0].status, "estimate");
    let t = all_text(&img);
    for want in [
        "BIcraft estimate",
        "Region is North",
        "20.1",
        "Age goes up 10",
        "Score tends to be higher when Region is North",
        "Average of the other values",
        "Influencers only",
    ] {
        assert!(t.contains(want), "{want} missing in\n{t}");
    }
    // the top segments tab
    let mut seg = ki;
    seg["analysis"] = json!("top_segments");
    let t = all_text(&run(&page(visual(seg))));
    for want in [
        "BIcraft estimate",
        "Segment 1",
        "Region is North",
        "Age is more than 40",
        "150 rows",
    ] {
        assert!(t.contains(want), "{want} missing in\n{t}");
    }
}

#[test]
fn hostile_key_influencers_never_crash() {
    let bad = [
        json!({"target": 999, "explain_by": ["x", -1, 1e300], "goal": 5, "mode": "estimate",
               "estimate": {"status": "ok", "influencers": [{"field": 99, "effect": "NaN"}, 3, null],
                            "fields": [{"field": 99, "bars": [{"mean": 1e308}, {"mean": -1e308}, "x"]}],
                            "segments": [{"conditions": "x", "count": -5}, {"conditions": [{"field": null}]}]}}),
        json!({"estimate": {"status": "ok", "influencers": [], "segments": []}, "analysis": "top_segments"}),
        json!({"estimate": {"status": "ok", "influencers": []}}),
        json!("text"),
        json!([1, 2]),
    ];
    for ki in bad {
        for (w, h) in [(900.0, 500.0), (40.0, 30.0), (3.0, 3.0), (2000.0, 60.0)] {
            let mut v = visual(ki.clone());
            v["width"] = json!(w);
            v["height"] = json!(h);
            let img = run(&page(v));
            assert_eq!(img.visuals.len(), 1);
        }
    }
}

#[test]
fn a_click_on_an_influencer_drills_into_it() {
    let ki = json!({"analysis": "key_influencers", "target": 0, "explain_by": [1, 2], "goal": "increase",
                    "mode": "estimate", "estimate": estimate()});
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let draw = |ki: &Value| {
        render_page(
            &page(visual(ki.clone())),
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &fonts,
            &o,
        )
        .unwrap()
    };
    // each row sends its rank
    let img = draw(&ki);
    let ranks: Vec<u64> = img
        .hits
        .iter()
        .filter_map(|h| h.action_for(false))
        .filter(|a| a["action"] == "key_influencers_select")
        .filter_map(|a| a["index"].as_u64())
        .collect();
    assert_eq!(ranks, [0, 1], "{ranks:?}");
    // the card follows the selected influencer: Age's sentence, not Region's
    let mut second = ki.clone();
    second["selected"] = json!(1);
    let t = all_text(&draw(&second));
    assert!(t.contains("Score tends to be higher when Age goes up 10"), "{t}");
    assert!(
        !t.contains("Score tends to be higher when Region is North"),
        "{t}"
    );
    // an out-of-range rank shows the first
    second["selected"] = json!(99);
    let t = all_text(&draw(&second));
    assert!(t.contains("Score tends to be higher when Region is North"), "{t}");
}

#[test]
fn counts_ring_each_bubble_by_its_share_of_the_rows() {
    // North holds 300 of the 1,200 rows, the slope all of them
    let ink = |counts: bool, kind: &str| {
        let mut e = estimate();
        e["influencers"][0]["share"] = json!(0.25);
        e["influencers"][1]["share"] = json!(1.0);
        let ki = json!({"analysis": "key_influencers", "target": 0, "explain_by": [1, 2], "goal": "increase",
                        "mode": "estimate", "counts": counts, "count_type": kind, "estimate": e});
        let img = run(&page(visual(ki)));
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        // the dark pixels right of the texts, by their height over the panel's grey top edge
        let w = pm.width() as usize;
        let dark: Vec<usize> = pm
            .pixels()
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                (180..500).contains(&(i % w)) && p.red() < 0x40 && p.green() < 0x40 && p.blue() < 0x40
            })
            .map(|(i, _)| i / w)
            .collect();
        // the lowest ring ends 32 px under its bubble's centre, the two centres are 64 px apart:
        // 64 px of height up from there are the second bubble's, the 64 above them the first's
        let last = dark.iter().max().copied().unwrap_or(0);
        let of = |lo: usize, hi: usize| dark.iter().filter(|y| (lo..hi).contains(&(last - **y))).count();
        [of(64, 128), of(0, 64)]
    };
    let (absolute, relative) = (ink(true, "absolute"), ink(true, "relative"));
    // without counts, the bubble's own number at most
    assert!(ink(false, "absolute")[1] < 40, "no ring without counts");
    let [a, b] = absolute.map(|n| n as f64);
    assert!(b > 300.0, "a whole ring is drawn ({b})");
    assert!((a / b - 0.25).abs() < 0.05, "a quarter of the ring: {a} of {b}");
    // against the largest influencer, which holds every row here, the shares are the same
    assert_eq!(relative, absolute);
}

/// Where the rows are counted, the order is chosen under the list: one click sends the other order.
#[test]
fn the_order_of_the_influencers_is_switched_under_the_list() {
    let sent = |counts: bool, sort: &str| -> Vec<Value> {
        let ki = json!({"analysis": "key_influencers", "target": 0, "explain_by": [1, 2], "goal": "increase",
                        "mode": "estimate", "counts": counts, "sort": sort, "estimate": estimate()});
        let fonts = FontBook::bundled_only();
        let o = RenderOptions {
            system_fonts: false,
            hits: true,
            ..RenderOptions::default()
        };
        let s = page(visual(ki));
        let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
        let actions = img.hits.iter().filter_map(|h| h.action_for(false));
        actions
            .filter(|a| a["action"] == "key_influencers_sort")
            .collect()
    };
    assert!(sent(false, "impact").is_empty());
    let by: Vec<Value> = sent(true, "count").iter().map(|a| a["by"].clone()).collect();
    assert_eq!(by, ["impact", "count"]);
}

/// G1227: a key influencers visual speaks the snapshot's language whole, its estimate and its
/// placeholder; a language that writes no space is broken between its letters, none of it cut.
#[test]
fn it_speaks_the_languages_of_the_snapshot() {
    let english = [
        "Key influencers",
        "Top segments",
        "What drives",
        "Segments where",
        "Increase",
        "BIcraft estimate",
        "goes up",
        "tends to",
        "Average",
        "Influencers only",
        "rises by",
        "rows",
        "Analyze",
        "Explain by",
        "Target",
        "Computed by",
        "can draw",
    ];
    for lang in ["fr", "de", "es", "it", "nl", "pt", "ja", "zh"] {
        for (analysis, mode) in [
            ("key_influencers", "estimate"),
            ("top_segments", "estimate"),
            ("key_influencers", "placeholder"),
        ] {
            let ki = json!({"analysis": analysis, "target": 0, "explain_by": [1, 2], "goal": "increase",
                            "mode": mode, "estimate": estimate()});
            let mut s = page(visual(ki));
            s["ui"] = json!({"strings_language": lang});
            let t = all_text(&run(&s));
            for e in english {
                assert!(!t.contains(e), "{lang}, {analysis}, {mode}: {e} in\n{t}");
            }
        }
    }
}

/// Under a dark theme its panel is dark too, and every text reads on it.
#[test]
fn a_dark_theme_darkens_the_panel_under_its_light_texts() {
    for analysis in ["influencers", "top_segments"] {
        let ki = json!({"analysis": analysis, "goal": "increase", "target": 0, "explain_by": [1, 2],
                        "estimate": estimate()});
        for (ground, ink) in [("#1E2130", "#F0F2F7"), ("#FFFFFF", "#252423")] {
            let mut s = page(visual(ki.clone()));
            s["report"]["theme"] =
                json!({"background": ground, "foreground": ink, "data_colors": ["#118DFF"]});
            let img = run(&s);
            let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
            let at = pm.pixel(16, 500).unwrap();
            let panel = canvas::Rgb(at.red(), at.green(), at.blue());
            let dark = panel.lum() < 0.18;
            assert_eq!(dark, ground == "#1E2130", "{analysis} {ground}: {panel:?}");
            for t in img
                .texts
                .iter()
                .filter(|t| ["Region is North", "North", "Segment 1"].contains(&t.text.as_str()))
            {
                assert!(t.color.contrast(panel) >= 4.5, "{analysis} {ground}: {t:?}");
            }
        }
    }
}

//! A visual that lacks its order, its totals or its rows says so under what it draws, in the page's language.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

/// A page of one visual of type `kind`, `w` × `h`, that lacks `what`.
fn page(kind: &str, (w, h): (u32, u32), what: &[&str], french: bool) -> Value {
    let lacks: Vec<Value> = what
        .iter()
        .map(|w| json!({"what": w, "why": "the measures take longer than the preview allows"}))
        .collect();
    let data = json!({"status": "ok", "rows": [["North", 3], ["South", 5]], "cut_short": lacks, "columns": [
        {"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
        {"name": "Total", "role": "Y", "kind": "measure"}]});
    let words = json!({"lacks_order": "Tri demandé non appliqué", "lacks_totals": "Totaux non calculés : somme des lignes"});
    json!({"version": 1, "ui": {"language": "fr", "strings": if french { words } else { json!({}) }},
           "model": {"culture": "en-US", "tables": []},
           "report": {"pages": [{"name": "p", "width": 640, "height": 360, "visuals": [
               {"name": "v", "type": kind, "x": 10, "y": 10, "width": w, "height": h, "title": "T", "data": data,
                "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                           {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]}]}]}})
}

fn drawn(s: &Value) -> (String, PageImage) {
    let opts = RenderOptions {
        system_fonts: false,
        text_dump: true,
        hits: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let img = render_page(s, 0, &none, &FontBook::bundled_only(), &opts).unwrap();
    let all: Vec<&str> = img.texts.iter().map(|t| t.text.as_str()).collect();
    (all.join(" "), img)
}

#[test]
fn a_visual_says_under_its_drawing_what_it_lacks() {
    for kind in [
        "clusteredColumnChart",
        "lineChart",
        "pivotTable",
        "tableEx",
        "pieChart",
        "slicer",
    ] {
        for (french, order, totals) in [
            (
                false,
                "Not sorted as asked",
                "Totals not computed: the rows added up",
            ),
            (
                true,
                "Tri demandé non appliqué",
                "Totaux non calculés : somme des lignes",
            ),
        ] {
            let (texts, img) = drawn(&page(kind, (420, 240), &["order", "totals"], french));
            assert!(texts.contains(order) && texts.contains(totals), "{kind}: {texts}");
            let v = &img.visuals[0];
            let note = v.note.as_deref().unwrap_or_default();
            assert!(
                note.contains("not sorted as asked: the measures take longer"),
                "{kind}: {note}"
            );
            // (its values are the data's: nothing says that they are made up)
            assert_eq!(v.status, "drawn", "{kind}");
        }
        let (texts, _) = drawn(&page(kind, (420, 240), &[], false));
        assert!(!texts.contains("Not sorted"), "{kind}: {texts}");
    }
}

/// Without room for the words, the sign has them in its tooltip; names that are not known are left out.
#[test]
fn a_small_visual_keeps_the_sign_and_its_tooltip() {
    let (texts, img) = drawn(&page(
        "clusteredColumnChart",
        (60, 60),
        &["order", "toString"],
        false,
    ));
    assert!(!texts.contains("Not sorted"), "{texts}");
    let tips: Vec<String> = img
        .hits
        .iter()
        .flat_map(|h| &h.tip)
        .map(|(a, _)| a.clone())
        .collect();
    assert_eq!(
        tips.iter().filter(|t| *t == "Not sorted as asked").count(),
        1,
        "{tips:?}"
    );
}

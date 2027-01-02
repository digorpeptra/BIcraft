//! A page whose visuals are kept is the page drawn anew, to the pixel, whatever changed between two drawings; and a
//! change of one visual draws that one.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::states::Pointer;
use crate::{FontBook, PageImage, RenderOptions, render_page};

/// A page of eight visuals, two of them one over the other.
fn page() -> Value {
    let names = ["Ann", "Bob", "Cid", "Dora"];
    let rows: Vec<Value> = (0..80)
        .map(|i| json!([format!("{} {i}", names[i % 4]), 10 + i * 7 % 43]))
        .collect();
    let of = |name: &str, kind: &str, at: (i32, i32), value: &str| {
        let role = if kind == "tableEx" { "Values" } else { "Category" };
        json!({"name": name, "type": kind, "x": at.0, "y": at.1, "width": 300, "height": 200, "title": name,
            "fields": [{"role": role, "kind": "column", "table": "T", "name": "Who"},
                       {"role": value, "kind": "measure", "table": "T", "name": "Total"}],
            "data": {"status": "ok", "rows": rows, "truncated": false,
                "columns": [{"name": "Who", "role": role, "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": value, "kind": "measure", "data_type": "double"}]}})
    };
    let mut all = vec![
        of("column", "clusteredColumnChart", (0, 0), "Y"),
        of("bar", "clusteredBarChart", (310, 0), "Y"),
        of("line", "lineChart", (620, 0), "Y"),
        of("table", "tableEx", (0, 210), "Values"),
        of("pie", "pieChart", (310, 210), "Y"),
        of("under", "treemap", (620, 210), "Values"),
        of("over", "funnel", (700, 260), "Y"),
    ];
    all.push(
        json!({"name": "button", "type": "actionButton", "x": 0, "y": 430, "width": 120, "height": 40,
        "button": {"text": "Go", "show_fill": true, "fill": "#336699", "show_shadow": true}}),
    );
    // (the one over shows the one under through it)
    all[6]["format"] = json!({"background": {"show": false}});
    json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p", "display_name": "P", "width": 1000, "height": 500, "visuals": all}]}})
}

fn drawn(snap: &Value, fonts: &FontBook, o: &RenderOptions) -> PageImage {
    render_page(snap, 0, &HashMap::<String, Vec<u8>>::new(), fonts, o).unwrap()
}

fn options(lcd: bool, keep: bool) -> RenderOptions {
    RenderOptions {
        hits: true,
        text_dump: true,
        raw: true,
        system_fonts: false,
        lcd_text: lcd,
        keep,
        ..RenderOptions::default()
    }
}

#[test]
fn a_page_of_kept_visuals_is_the_page_drawn_anew() {
    for lcd in [false, true] {
        let fonts = FontBook::bundled_only();
        let (mut snap, mut o) = (page(), options(lcd, true));
        let visual = |snap: &mut Value, i: usize| snap["report"]["pages"][0]["visuals"][i].take();
        let check = |snap: &Value, o: &RenderOptions, what: &str, anew: usize| {
            let before = fonts.visuals.borrow().1.reused;
            let kept = drawn(snap, &fonts, o);
            let reused = fonts.visuals.borrow().1.reused - before;
            // (the button is never kept)
            assert_eq!(7 - reused, anew, "{what}, lcd {lcd}: how many are drawn");
            let fresh = drawn(
                snap,
                &FontBook::bundled_only(),
                &RenderOptions {
                    keep: false,
                    ..o.clone()
                },
            );
            assert!(kept.rgba == fresh.rgba, "{what}, lcd {lcd}: the pixels");
            assert_eq!(kept.hits, fresh.hits, "{what}");
            assert_eq!(kept.texts, fresh.texts, "{what}");
            assert_eq!(kept.plots, fresh.plots, "{what}");
            assert_eq!(kept.grids, fresh.grids, "{what}");
            let notes = |p: &PageImage| {
                let mut l = p.visuals.clone();
                l.iter_mut().for_each(|n| n.render_ms = None);
                l
            };
            assert_eq!(notes(&kept), notes(&fresh), "{what}");
        };
        check(&snap, &o, "first", 7);
        check(&snap, &o, "nothing changed", 0);
        snap["revision"] = json!(2);
        snap["report"]["pages"][0]["visuals"][4]["data"]["rows"][0][1] = json!(400);
        check(&snap, &o, "a figure of one", 1);
        snap["report"]["pages"][0]["visuals"][0]["interaction"] =
            json!({"selected": {"points": [[{"c": 0, "v": "Ann 0"}]]}});
        check(&snap, &o, "a click in one", 1);
        // a filter of the page and one of the report, which change the figures of two visuals
        let card = json!([{"field": "T[Who]", "type": "categorical", "summary": "is Ann"}]);
        snap["report"]["filters"] = card.clone();
        snap["report"]["pages"][0]["filters"] = card;
        snap["report"]["pages"][0]["filter_sort"] = json!("ascending");
        for i in [1, 3] {
            snap["report"]["pages"][0]["visuals"][i]["data"]["rows"][0][1] = json!(300 + i);
        }
        check(&snap, &o, "a filter", 2);
        o.scroll.insert("table".into(), 20);
        check(&snap, &o, "a table scrolled", 1);
        o.pointer = Some(Pointer {
            visual: "button".into(),
            item: None,
            press: false,
        });
        check(&snap, &o, "the pointer on the button", 0);
        // the text of the visual over another is drawn over its pixels where its letters have colours
        snap["report"]["pages"][0]["visuals"][5]["data"]["rows"][0][1] = json!(900);
        check(&snap, &o, "one under another", if lcd { 2 } else { 1 });
        snap["report"]["pages"][0]["visuals"][1]["x"] = json!(320);
        check(&snap, &o, "one moved", 1);
        let gone = visual(&mut snap, 6);
        check(&snap, &o, "one taken away", usize::from(gone.is_object()));
        snap["report"]["pages"][0]["visuals"][6] = gone;
        snap["report"]["theme"] = json!({"foreground": "#102030", "background": "#FFF8EE"});
        check(&snap, &o, "another theme", 7);
        // a theme that styles one type of visual: its visuals say so in their format
        snap["report"]["theme"]["name"] = json!("Mine");
        snap["report"]["theme"]["styles"] = json!({"barChart": {"*": {"labels": {"show": true}}}});
        snap["report"]["pages"][0]["visuals"][1]["format"] = json!({"data_labels": {"show": true}});
        check(&snap, &o, "a theme that styles the bar charts", 1);
        o.scale = 2.0;
        check(&snap, &o, "another scale", 7);
    }
}

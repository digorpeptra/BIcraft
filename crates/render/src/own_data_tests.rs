//! BIcraft's own visuals on data they were not drawn for: none, only negative values, thousands
//! of items, one huge value. Their TypeScript twins are held to the same drawings by the engine's
//! golden tests.

use serde_json::{Value, json};

use crate::bvis::{self, Data};
use crate::chart_pack::{self, KINDS};
use crate::spec::{Prim, SpecData, est, layout_themed};

const W: f64 = 440.0;
const H: f64 = 230.0;

fn texts(prims: &[Prim]) -> Vec<String> {
    let text = |p: &Prim| match p {
        Prim::Text { text, .. } => Some(text.clone()),
        _ => None,
    };
    prims.iter().filter_map(text).collect()
}

fn says(prims: &[Prim], what: &str) -> bool {
    texts(prims).iter().any(|t| t.contains(what))
}

/// The box of each text, its width estimated as the layouts do.
fn boxes(prims: &[Prim]) -> Vec<(String, [f64; 4])> {
    let of = |p: &Prim| match p {
        Prim::Text {
            text,
            x,
            y,
            size,
            anchor,
            ..
        } => {
            let w = est(text, *size);
            let x0 = match *anchor {
                "start" => *x,
                "end" => x - w,
                _ => x - w / 2.0,
            };
            Some((text.clone(), [x0, y - size / 2.0, x0 + w, y + size / 2.0]))
        }
        _ => None,
    };
    prims.iter().filter_map(of).collect()
}

fn bullet(rows: &[(&str, f64, f64)]) -> Data {
    let col = |role: &str, cells: Vec<Value>| json!({"role": role, "name": role, "values": cells});
    Data::from_json(&json!({"columns": [
        col("category", rows.iter().map(|r| json!(r.0)).collect()),
        col("value", rows.iter().map(|r| json!(r.1)).collect()),
        col("target", rows.iter().map(|r| json!(r.2)).collect()),
    ]}))
}

#[test]
fn a_visual_without_a_value_says_so() {
    for kind in KINDS.iter().filter(|k| **k != "slicer") {
        let input = json!({"rows": [], "names": ["A", "B", "C"], "categoryName": "A",
                           "cols": [{"path": ["Total"], "ids": [0], "v": 0}]});
        let out = chart_pack::layout(kind, &input, W, H);
        assert!(
            says(&out.prims, "No values to draw"),
            "{kind}: {:?}",
            texts(&out.prims)
        );
        assert!(out.hits.is_empty(), "{kind}");
    }
    for kind in bvis::KINDS {
        let p = bvis::layout(kind, &Data::default(), &json!({}), W, H).unwrap();
        assert!(says(&p, "No values to draw"), "{kind}: {:?}", texts(&p));
    }
    let spec = crate::spec::parse(&json!({"version": 1, "marks": [{"type": "bar", "y": "value"}]})).unwrap();
    let p = layout_themed(&spec, &SpecData::default(), W, H, &Value::Null);
    assert!(says(&p, "No values to draw"), "{:?}", texts(&p));
}

#[test]
fn a_part_of_a_whole_says_the_negative_values_it_leaves_out() {
    for kind in ["mekko", "sankey"] {
        let all = json!({"rows": [["a", "x", -4], ["b", "y", -2]]});
        let out = chart_pack::layout(kind, &all, W, H);
        assert!(says(&out.prims, "above zero"), "{kind}: {:?}", texts(&out.prims));
        let some = json!({"rows": [["a", "x", -4], ["b", "y", 2], ["b", "z", 0]]});
        let out = chart_pack::layout(kind, &some, W, H);
        assert!(
            says(&out.prims, "Negative values not drawn: 1"),
            "{kind}: {:?}",
            texts(&out.prims)
        );
    }
}

#[test]
fn a_visual_counts_the_items_and_the_rows_it_leaves_out() {
    let rows: Vec<Value> = (0..300)
        .map(|i| json!([format!("c{i}"), "s", 1 + i % 7]))
        .collect();
    let input = json!({"rows": rows, "unread": {"all": 5000}});
    let out = chart_pack::layout("mekko", &input, W, H);
    let left = format!("Categories grouped as Other: {}", 300 - (out.hits.len() - 1));
    assert!(says(&out.prims, &left), "{left}: {:?}", texts(&out.prims));
    assert!(
        says(&out.prims, "First rows only: 300 / 5,000"),
        "{:?}",
        texts(&out.prims)
    );
    // thirteen groups or more share the last colour under a name that says so
    let rows: Vec<Value> = (0..20)
        .map(|i| json!([format!("p{i}"), format!("g{i}"), i, i]))
        .collect();
    let out = chart_pack::layout("scatter", &json!({"rows": rows}), 1600.0, H);
    assert!(
        says(&out.prims, "Series grouped as Other: 9"),
        "{:?}",
        texts(&out.prims)
    );
    assert!(texts(&out.prims).iter().any(|t| t == "Other"));
    assert!(!texts(&out.prims).iter().any(|t| t == "g11"));
}

#[test]
fn the_series_past_the_last_place_share_it_so_the_shares_are_those_of_all() {
    let rows: Vec<Value> = (0..40).map(|i| json!(["a", format!("s{i}"), 1])).collect();
    let out = chart_pack::layout("mekko", &json!({"rows": rows}), 2400.0, 400.0);
    assert!(
        says(&out.prims, "Series grouped as Other: 21"),
        "{:?}",
        texts(&out.prims)
    );
    let largest = out
        .hits
        .iter()
        .filter_map(|h| h["share"].as_f64())
        .fold(0.0, f64::max);
    assert_eq!(largest, 21.0 / 40.0);
    let rows: Vec<Value> = (0..40)
        .flat_map(|i| [json!(["a", format!("s{i}"), 1]), json!(["b", format!("s{i}"), 1])])
        .collect();
    let options = json!({"stacked": true, "percent": true, "area": true});
    let out = chart_pack::layout(
        "linearea",
        &json!({"rows": rows, "options": options}),
        640.0,
        400.0,
    );
    let t = texts(&out.prims);
    assert!(t.iter().any(|t| t == "Series grouped as Other: 29"), "{t:?}");
    assert!(t.iter().any(|t| t == "72.5%"), "{t:?}");
}

#[test]
fn rows_past_the_room_are_counted_and_the_others_read() {
    let names: Vec<String> = (0..90).map(|i| format!("Item {i}")).collect();
    let rows: Vec<(&str, f64, f64)> = names.iter().map(|n| (n.as_str(), 40.0, 50.0)).collect();
    let mut data = bullet(&rows);
    for kind in ["bullet", "dumbbell"] {
        if kind == "dumbbell" {
            for (c, role) in data.cols.iter_mut().zip(["category", "start", "end"]) {
                c.role = role.into();
            }
        }
        let p = bvis::layout(kind, &data, &json!({}), W, H).unwrap();
        let mut ys: Vec<f64> = boxes(&p)
            .into_iter()
            .filter(|(t, _)| t.starts_with("Item"))
            .map(|(_, b)| b[1])
            .collect();
        ys.sort_by(f64::total_cmp);
        assert!(ys.len() > 5, "{kind}: {} rows drawn", ys.len());
        assert!(ys.windows(2).all(|w| w[1] - w[0] > 10.0), "{kind}: {ys:?}");
        let left = format!("Categories not drawn: {}", 90 - ys.len());
        assert!(says(&p, &left), "{kind}, {left}: {:?}", texts(&p));
    }
}

#[test]
fn a_waterfall_of_thousands_of_steps_ends_on_their_total() {
    let rows: Vec<Value> = (0..5000)
        .map(|i| json!([format!("s{i}"), null, null, null, 2]))
        .collect();
    let input = json!({"rows": rows, "names": ["Sales"]});
    let out = chart_pack::layout("waterfall", &input, W, H);
    let total = out.hits.iter().find(|h| h["kind"] == "total").unwrap();
    assert_eq!(total["value"], 10_000.0);
    assert!(
        out.hits
            .iter()
            .any(|h| h["label"].as_str().is_some_and(|l| l == "Other"))
    );
}

#[test]
fn a_waterfalls_labels_stand_clear_of_its_bars() {
    let rows: Vec<Value> = [40.0, -15.0, 9_876_543_210.0]
        .iter()
        .enumerate()
        .map(|(i, v)| json!([format!("s{i}"), null, null, null, v]))
        .collect();
    for rows in [&rows[..2], &rows[..]] {
        let out = chart_pack::layout("waterfall", &json!({"rows": rows, "names": ["Sales"]}), W, H);
        let bars: Vec<[f64; 4]> = out
            .hits
            .iter()
            .filter_map(|h| match out.prims.get(h["prim"].as_u64()? as usize)? {
                Prim::Rect { x, y, w, h, .. } => Some([*x, *y, x + w, y + h]),
                _ => None,
            })
            .collect();
        let labels: Vec<_> = boxes(&out.prims)
            .into_iter()
            .filter(|(t, _)| t.starts_with(['+', '-']))
            .collect();
        // a value too wide for its bar's place is written short, not left out
        assert!(labels.len() >= rows.len(), "{labels:?}");
        for (t, b) in &labels {
            let into = |r: &&[f64; 4]| b[0] < r[2] && r[0] < b[2] && b[1] + 0.5 < r[3] && r[1] + 0.5 < b[3];
            // (the axis' own ticks are left of every bar)
            assert!(
                !bars.iter().any(|r| into(&r)),
                "`{t}` {b:?} over a bar of {bars:?}"
            );
        }
    }
}

#[test]
fn a_gauge_below_zero_keeps_its_value_and_target_on_its_scale() {
    let out = chart_pack::layout("gauge", &json!({"rows": [[null, -1587, -1597]]}), W, H);
    let t = texts(&out.prims);
    assert!(
        t.iter().any(|t| t == "-2,000") && t.iter().any(|t| t == "0"),
        "{t:?}"
    );
    // a wide value is written smaller, whole
    let out = chart_pack::layout(
        "gauge",
        &json!({"rows": [[null, 9_876_544_720.0_f64, 9e9]]}),
        W,
        H,
    );
    let t = texts(&out.prims);
    assert!(t.iter().any(|t| t == "9,876,544,720"), "{t:?}");
}

#[test]
fn a_bullets_label_is_whole_and_clear_of_the_target() {
    for sign in [1.0, -1.0] {
        let rows = [("A", 138.6, 155.0), ("B", 294.4, 296.0), ("C", 103.1, 94.0)];
        let rows: Vec<_> = rows.iter().map(|(n, v, t)| (*n, v * sign, t * sign)).collect();
        let p = bvis::layout("bullet", &bullet(&rows), &json!({"labels": {"show": true}}), W, H).unwrap();
        let labels: Vec<_> = boxes(&p).into_iter().filter(|(t, _)| t.contains('.')).collect();
        assert_eq!(labels.len(), 3, "{labels:?}");
        let ticks: Vec<(f64, f64, f64)> = p
            .iter()
            .filter_map(|p| match p {
                Prim::Line { x1, x2, y1, y2, .. } if x1 == x2 => Some((*x1, y1.min(*y2), y1.max(*y2))),
                _ => None,
            })
            .collect();
        assert_eq!(ticks.len(), 3);
        let name_end = boxes(&p)
            .iter()
            .filter(|(t, _)| t.len() == 1 && t != "0")
            .map(|(_, b)| b[2])
            .fold(0.0, f64::max);
        for (t, b) in &labels {
            assert!(b[2] <= W && b[0] >= name_end, "`{t}` {b:?} is cut or over a name");
            let crossed = |k: &&(f64, f64, f64)| b[0] < k.0 && k.0 < b[2] && b[1] < k.2 && k.1 < b[3];
            assert!(
                !ticks.iter().any(|k| crossed(&k)),
                "a target crosses `{t}` {b:?}: {ticks:?}"
            );
        }
    }
}

#[test]
fn the_labels_of_lines_that_end_together_do_not_overlap() {
    let long = "a name far too long for the axis of the visual it names, of eighty characters";
    let mut rows = Vec::new();
    for i in 0..8 {
        for (s, v) in [("Retail", 58.6), ("Online", 60.2), ("Partners", 65.2)] {
            rows.push(json!([format!("{i} {long}"), s, v + f64::from(i % 3)]));
        }
    }
    let out = chart_pack::layout("linearea", &json!({"rows": rows}), W, H);
    let all = boxes(&out.prims);
    assert!(
        all.iter().all(|(_, b)| b[0] >= -1.0 && b[2] <= W + 1.0),
        "a text is cut: {all:?}"
    );
    // several long names are written, shortened
    assert!(
        all.iter().filter(|(t, _)| t.ends_with('…')).count() >= 2,
        "{all:?}"
    );
    for (i, (t, a)) in all.iter().enumerate() {
        for (u, b) in all.iter().skip(i + 1) {
            // (a text is a little lower than its size)
            let over = a[0] + 0.5 < b[2] && b[0] + 0.5 < a[2] && a[1] + 1.5 < b[3] && b[1] + 1.5 < a[3];
            assert!(!over, "`{t}` {a:?} over `{u}` {b:?}");
        }
    }
}

#[test]
fn cards_keep_apart_over_what_a_visual_says_under_them() {
    let rows: Vec<Value> = (0..40).map(|i| json!([format!("c{i}"), i])).collect();
    let input = json!({"rows": rows, "categoryName": "City", "names": ["Sales"], "unread": {"all": 5000}});
    let out = chart_pack::layout("card", &input, W, H);
    assert!(
        says(&out.prims, "First rows only: 40 / 5,000"),
        "{:?}",
        texts(&out.prims)
    );
    let cards: Vec<[f64; 4]> = out
        .prims
        .iter()
        .filter_map(|p| match p {
            Prim::Rect { x, y, w, h, deco, .. } if deco.role == "card" => Some([*x, *y, x + w, y + h]),
            _ => None,
        })
        .collect();
    assert!(cards.len() > 2, "{cards:?}");
    for (i, a) in cards.iter().enumerate() {
        for b in cards.iter().skip(i + 1) {
            let over = a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
            assert!(!over, "{a:?} over {b:?}");
        }
    }
}

#[test]
fn a_blank_category_has_a_name() {
    let input = json!({"rows": [[null, null, 3], ["b", null, 2]], "names": ["City", "", "Sales"]});
    let out = chart_pack::layout("mekko", &input, W, H);
    // the city left blank, not the series no field is bound to
    let blank = texts(&out.prims).iter().filter(|t| *t == "(Blank)").count();
    assert_eq!(blank, 1, "{:?}", texts(&out.prims));
}

#[test]
fn a_scale_of_one_value_is_one_step() {
    let rows = |v: [f64; 2]| json!({"rows": [["2026-01-05", v[0]], ["2026-01-06", v[1]]]});
    let count = |v: [f64; 2]| {
        let out = chart_pack::layout("calendar", &rows(v), W, H);
        texts(&out.prims).iter().filter(|t| *t == "40").count()
    };
    assert_eq!(count([40.0, 40.0]), 1);
    assert_eq!(count([40.0, 50.0]), 1);
}

#[test]
fn a_calendar_draws_the_last_years_it_has_room_for() {
    let rows: Vec<Value> = (2010..2027).map(|y| json!([format!("{y}-03-01"), y])).collect();
    let out = chart_pack::layout("calendar", &json!({"rows": rows}), W, H);
    let t = texts(&out.prims);
    assert!(
        t.iter().any(|t| t == "2026") && !t.iter().any(|t| t == "2010"),
        "{t:?}"
    );
    assert!(t.iter().any(|t| t.starts_with("Years not drawn: ")), "{t:?}");
}

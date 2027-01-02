//! What a careful page asks of BIcraft's own visuals (G1370, G1407, G1449, G1355, G1273, G1265): a name or a figure written smaller
//! before it is cut, boxes in the order of their middles, limits on a calendar's scale, durations on an axis. Each in the renderer
//! and, where Node is on the PATH, in the TypeScript of the packages, which must draw the same.

use serde_json::{Value, json};

use crate::chart_pack_tests::{has_node, same};
use crate::own_sizes_tests::{drawn, ts_drawn};

/// What both drawers draw of `input` in a visual of `kind`, its primitives.
fn both(kind: &str, input: &Value, size: [f64; 2]) -> Vec<Value> {
    let out = drawn(kind, input, size[0], size[1]);
    if has_node() {
        let ts = ts_drawn(&[(String::new(), kind, input.clone())], &[size]);
        same(&ts[0][0], &out, kind).unwrap_or_else(|e| panic!("{e}: {input}"));
    } else {
        eprintln!("note: node is not on the PATH; the TypeScript is not compared (development check)");
    }
    let l = out.get("prims").unwrap_or(&out);
    l.as_array().unwrap().clone()
}

/// The texts of a drawing, with their size, their place and the end they start from.
fn texts(prims: &[Value]) -> Vec<(String, f64, f64, String)> {
    let of = |p: &Value| {
        let (s, anchor) = (p["text"].as_str()?, p["anchor"].as_str()?);
        Some((
            s.to_string(),
            p["size"].as_f64()?,
            p["x"].as_f64()?,
            anchor.to_string(),
        ))
    };
    prims.iter().filter_map(of).collect()
}

fn said(prims: &[Value]) -> Vec<String> {
    texts(prims).into_iter().map(|t| t.0).collect()
}

fn has(prims: &[Value], text: &str) -> bool {
    said(prims).iter().any(|t| t == text)
}

/// A letter of a wide black font, in parts of its size: Arial Black's own, and that of the fonts that stand for it.
const BLACK: f64 = 0.66;

#[test]
fn a_word_is_written_smaller_before_it_is_cut() {
    let ring = |name: &str| {
        json!({"rows": [["A", 46], ["B", 34]], "names": ["Kind", name], "formats": ["", "#,0"],
            "options": {"labelPlace": "inside", "legendPosition": "Bottom"}})
    };
    let of = |name: &str, side: f64| {
        let l = both("ring", &ring(name), [side, side]);
        texts(&l).into_iter().find(|t| t.0.starts_with("Prod"))
    };
    let wide = of("Production", 300.0).unwrap();
    let all: Vec<_> = (10..30)
        .filter_map(|i| of("Production", f64::from(i) * 10.0))
        .collect();
    let smaller = all.iter().filter(|t| t.0 == "Production" && t.1 < wide.1).count();
    assert!(wide.0 == "Production" && smaller > 0, "{all:?}");
    // one that no size holds keeps its own
    let long = of("Production of every workshop of the north", 180.0);
    assert!(long.is_none_or(|t| t.0.ends_with('…') && t.1 == wide.1));

    // the labels of a card, all at one size
    let card = json!({"rows": [[null, 12, 7]], "categoryName": "", "names": ["Goal difference", "Points"], "formats": ["", "#,0", "#,0"],
        "options": {"labelSize": 14}});
    let l = texts(&both("card", &card, [220.0, 90.0]));
    let size = |s: &str| {
        l.iter()
            .find(|t| t.0 == s)
            .unwrap_or_else(|| panic!("{s}: {l:?}"))
            .1
    };
    assert!(
        size("Goal difference") < 14.0 && size("Goal difference") == size("Points"),
        "{l:?}"
    );
}

#[test]
fn a_figure_stays_in_its_card_in_a_wide_font() {
    let theme = json!({"colors": [], "background": "#FFFFFF", "identity": {
        "values": {"family": "'Arial Black', Impact, sans-serif", "weight": 900, "size": 14}}});
    for size in [0.0, 38.0] {
        let text = if size > 0.0 {
            json!({"labels": {"size": size}})
        } else {
            json!({})
        };
        let card = json!({"rows": [[null, 3091, 28]], "categoryName": "", "names": ["Points", "Goal difference"],
            "formats": ["", "#,0", "#,0"], "text": text.clone(), "theme": theme.clone()});
        let w = 210.0;
        let l = texts(&both("card", &card, [w, 130.0]));
        let figure = l
            .iter()
            .find(|t| t.0 == "3,091")
            .unwrap_or_else(|| panic!("{l:?}"));
        // in its own half of the visual
        assert!(5.0 * figure.1 * BLACK <= w / 2.0, "{figure:?}");

        let ranking = json!({"rows": [["Foundry", 3_091_000], ["Harbour", 2_800_000], ["Mill", 1_950_000]], "categoryName": "Club",
            "names": ["Points"], "formats": ["", "#,0"], "options": {"rankShow": true}, "text": text.clone(), "theme": theme.clone()});
        let l = texts(&both("card", &ranking, [300.0, 160.0]));
        let figure = l
            .iter()
            .find(|t| t.0 == "3,091,000")
            .unwrap_or_else(|| panic!("{l:?}"));
        let name = l
            .iter()
            .find(|t| t.0.starts_with('F'))
            .unwrap_or_else(|| panic!("{l:?}"));
        let end = name.2 + name.0.chars().count() as f64 * name.1 * 0.55;
        assert!(figure.2 - 9.0 * figure.1 * BLACK >= end, "{figure:?} {name:?}");

        let gauge = json!({"rows": [[null, 3_091_000, 4_000_000]], "names": ["", "Points", "Goal"], "formats": ["", "#,0", "#,0"],
            "options": {"gaugeStyle": "kpi"}, "text": text, "theme": theme.clone()});
        let l = texts(&both("gauge", &gauge, [150.0, 120.0]));
        let figure = l
            .iter()
            .find(|t| t.0 == "3,091,000")
            .unwrap_or_else(|| panic!("{l:?}"));
        assert!(9.0 * figure.1 * BLACK <= 150.0, "{figure:?}");
    }
}

#[test]
fn a_name_beside_the_ring_is_whole_where_it_has_room() {
    let ring = |last: &str| {
        json!({"rows": [["Ferns", 42], ["Herbs", 31], ["Roses", 18], [last, 14]], "names": ["Family", "Sales"], "formats": ["", "#,0"],
            "options": {"labelPlace": "legend", "legendPosition": "Right"},
            "theme": {"colors": [], "background": "#FFFFFF", "identity": {"names": {"size": 14}}}})
    };
    let l = both("ring", &ring("Succulents"), [348.0, 322.0]);
    assert!(has(&l, "Succulents  13%"), "{:?}", said(&l));
    // a name that no column holds takes no more of the ring than it did
    let first = |l: &[Value]| texts(l).into_iter().find(|t| t.0.starts_with("Ferns")).unwrap().2;
    let long = both(
        "ring",
        &ring("Succulents and every other plant of the desert"),
        [348.0, 322.0],
    );
    assert!(first(&long) > 348.0 * 0.55, "{:?}", texts(&long));
}

#[test]
fn a_ranking_goes_without_the_gap_to_the_first() {
    let ranking = |gap: bool| {
        json!({"rows": [["Foundry", 91], ["Harbour", 80], ["Mill", 50]], "categoryName": "Club", "names": ["Points"], "formats": ["", "#,0"],
            "previous": [80, 91, 40], "options": {"rankShow": true, "rankGap": gap}})
    };
    let (with, without) = (
        said(&both("card", &ranking(true), [520.0, 240.0])),
        said(&both("card", &ranking(false), [520.0, 240.0])),
    );
    let told = |l: &[String], s: &str| l.iter().any(|t| t == s);
    for s in ["Gap to the first", "in the lead", "−11"] {
        assert!(told(&with, s) && !told(&without, s), "{s}: {with:?} {without:?}");
    }
    assert!(
        told(&without, "Foundry") && told(&without, "91") && told(&without, "Places"),
        "{without:?}"
    );
}

#[test]
fn boxes_are_in_the_order_of_their_middles() {
    // the best sample of each says another order than its median
    let samples = [
        ("A", [1, 2, 99]),
        ("B", [50, 60, 70]),
        ("C", [20, 30, 40]),
        ("D", [30, 30, 98]),
    ];
    let names: Vec<&str> = samples.iter().flat_map(|(n, v)| vec![*n; v.len()]).collect();
    let values: Vec<i32> = samples.iter().flat_map(|s| s.1).collect();
    let order = |given: Value| {
        let input = json!({"data": {"columns": [{"role": "category", "name": "Kind", "values": names}, {"role": "value", "name": "Score", "values": values}]},
            "opts": {"box": given}});
        let l = both("box_plot", &input, [420.0, 260.0]);
        let mut at: Vec<(String, f64, f64, String)> =
            texts(&l).into_iter().filter(|t| "ABCD".contains(&t.0)).collect();
        at.sort_by(|a, b| a.2.total_cmp(&b.2));
        at.into_iter().map(|t| t.0).collect::<String>()
    };
    assert_eq!(order(json!({})), "ABCD");
    assert_eq!(order(json!({"order": "highest"})), "BCDA");
    assert_eq!(order(json!({"order": "lowest"})), "ACDB");
    // a box's stroke is its median; a range's dot is the mean when it is asked
    assert_eq!(order(json!({"order": "highest", "center": "mean"})), "BCDA");
    let ranges = |center: &str| {
        let input = json!({"data": {"columns": [{"role": "category", "name": "Kind", "values": names}, {"role": "value", "name": "Score", "values": values}]},
            "opts": {"box": {"shape": "ranges", "order": "highest", "center": center}}});
        let l = both("box_plot", &input, [420.0, 260.0]);
        let prims = l.iter().filter(|p| {
            p["text"]
                .as_str()
                .is_some_and(|t| t.len() == 1 && "ABCD".contains(t))
        });
        let mut at: Vec<(f64, String)> = prims
            .map(|p| (p["y"].as_f64().unwrap(), p["text"].as_str().unwrap().to_string()))
            .collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.into_iter().map(|t| t.1).collect::<String>()
    };
    assert_eq!(
        (ranges("median").as_str(), ranges("mean").as_str()),
        ("BCDA", "BDAC")
    );
}

#[test]
fn durations_are_hours_and_minutes_on_the_axis() {
    let of = |time: &str, values: &[f64], bins: Value| {
        let mut b = bins;
        b["time"] = json!(time);
        let input = json!({"data": {"columns": [{"role": "values", "name": "Time", "values": values}]}, "opts": {"bins": b}});
        said(&both("histogram", &input, [520.0, 260.0]))
    };
    let hours: Vec<f64> = (0..60).map(|i| 2.25 + f64::from(i) * 0.05).collect();
    let plain = of("none", &hours, json!({"size": 0.25}));
    assert!(plain.iter().any(|t| t == "3.5"), "{plain:?}");
    let timed = of("hours", &hours, json!({"size": 0.25}));
    assert!(
        timed.iter().any(|t| t == "3:30") && !timed.iter().any(|t| t.contains('.')),
        "{timed:?}"
    );
    // the same times in other units have the same axis
    for (time, by) in [("minutes", 60.0), ("seconds", 3600.0), ("days", 1.0 / 24.0)] {
        let l: Vec<f64> = hours.iter().map(|h| h * by).collect();
        let other = of(time, &l, json!({"size": 0.25 * by}));
        assert!(other.iter().any(|t| t == "3:30"), "{time}: {other:?}");
    }
    // under a minute between two marks, the seconds
    let short = of("minutes", &[1.0, 1.2, 1.5, 1.7, 2.0], json!({"count": 4}));
    assert!(short.iter().any(|t| t == "0:01:30"), "{short:?}");
    // what no clock shows is drawn all the same
    for l in [[-1e15, 1e15], [-3.0, 2.0], [0.0, 1e-9]] {
        of("days", &l, json!({"count": 4}));
    }
}

#[test]
fn a_calendars_scale_marks_the_authors_limits() {
    let rows: Vec<Value> = (1..29)
        .map(|d| json!([format!("2026-02-{d:02}"), d * 3]))
        .collect();
    for (preset, style, place, stripes) in [
        ("modern", "", "Bottom", false),
        ("modern", "", "Top", false),
        ("modern", "", "Right", false),
        ("minimal", "", "Bottom", false),
        ("minimal", "", "Left", false),
        ("bold", "", "Bottom", false),
        ("modern", "", "Bottom", true),
        ("modern", "zone", "Bottom", false),
    ] {
        let of = |limits: Value| {
            let mut v = json!({"rows": rows, "names": ["Day", "PM10"], "formats": ["", "0 \"µg\""],
                "options": {"stylePreset": preset, "legendPosition": place, "stripes": stripes}});
            for (k, x) in limits.as_object().unwrap() {
                v["options"][k] = x.clone();
            }
            if style == "zone" {
                v["theme"] =
                    json!({"colors": [], "background": "#FFFFFF", "identity": {"legendZone": {"size": 20}}});
            }
            said(&both("calendar", &v, [620.0, 320.0]))
        };
        let at = format!("{preset} {style} {place} {stripes}");
        let marked = of(json!({"limit1": 45, "limit2": 20}));
        for s in ["20 µg", "45 µg"] {
            assert!(marked.iter().any(|t| t.contains(s)), "{at}: {marked:?}");
        }
        // one that is not among the values has no place on their scale
        let plain = of(json!({}));
        assert_eq!(of(json!({"limit1": 900, "limit2": -4})), plain, "{at}");
        assert!(!plain.iter().any(|t| t.contains("45 µg")), "{at}: {plain:?}");
    }
}

#[test]
fn the_empty_days_take_the_ground_of_an_identity() {
    let v = json!({"rows": [["2026-02-02", 3], ["2026-02-20", 9]], "names": ["Day", "Sales"], "options": {"stylePreset": "minimal"},
        "theme": {"colors": [], "background": "#FFFFFF", "identity": {"ground": {"color": "#FFE36B"}}}});
    let l = both("calendar", &v, [620.0, 220.0]);
    assert!(!l.iter().any(|p| p["fill"] == "#EFEFEF"));
}

#[test]
fn an_image_the_report_does_not_hold_is_named() {
    let identity = json!({"fills": {"kind": "image", "image1": "leaf", "image2": "gone"}, "images": {"leaf": {"w": 40, "h": 30}}});
    let theme = json!({"colors": [], "background": "#FFFFFF", "identity": identity});
    let ring = json!({"rows": [["A", 4], ["B", 3]], "names": ["Kind", "Sales"], "theme": theme});
    let bullet = json!({"data": {"columns": [{"role": "category", "name": "K", "values": ["a", "b"]}, {"role": "value", "name": "V", "values": [2, 3]}]},
        "opts": {"$theme": theme}});
    let spec = json!({"spec": {"version": 1, "marks": [{"type": "bar", "y": "value"}]}, "data": {"categories": ["a", "b"], "values": [[2, 3]]}, "theme": theme});
    for (kind, v) in [("ring", ring), ("bullet", bullet), ("spec", spec)] {
        let l = said(&both(kind, &v, [420.0, 260.0]));
        let told = l
            .iter()
            .find(|t| t.contains("Images not in this report"))
            .unwrap_or_else(|| panic!("{kind}: {l:?}"));
        assert!(told.contains("gone") && !told.contains("leaf"), "{told}");
    }
}

/// A legend's scroll bar stands under its names, not over them.
#[test]
fn a_legends_scroll_bar_is_clear_of_its_names() {
    use bicraft_render::{bvis, spec};
    let names: Vec<String> = (0..16).map(|i| format!("Quality gypsum {i}")).collect();
    let values: Vec<Value> = names.iter().map(|_| json!([2, 3])).collect();
    let s = spec::parse(&json!({"version": 1, "marks": [{"type": "bar", "y": "value"}]})).unwrap();
    let data =
        spec::SpecData::from_json(&json!({"categories": ["a", "b"], "values": values, "names": names}));
    let (prims, _, view) = spec::layout_scrolled(&s, &data, 420.0, 260.0, &json!({}));
    let mut seen = vec![(
        "spec",
        prims.iter().map(spec::Prim::json).collect::<Vec<_>>(),
        view.unwrap(),
    )];
    let of_bvis = json!({"columns": [{"role": "category", "name": "K", "values": ["a"]}, {"role": "start", "name": "A very long name for the start of a pair", "values": [2]},
        {"role": "end", "name": "An even longer name for the end of the same pair", "values": [3]}]});
    let (prims, u) = bvis::layout_units(
        "dumbbell",
        &bvis::Data::from_json(&of_bvis),
        &json!({}),
        260.0,
        260.0,
    )
    .unwrap();
    if let Some(view) = u.legend {
        seen.push(("dumbbell", prims.iter().map(spec::Prim::json).collect(), view));
    }
    for (kind, prims, view) in seen {
        let (top, left) = (view.bar[1], view.bar[0]);
        let under = prims
            .iter()
            .filter(|p| p["text"].is_string() && (p["y"].as_f64().unwrap() - top).abs() < 12.0);
        let mut any = false;
        for p in under.filter(|p| p["x"].as_f64().unwrap() >= left) {
            any = true;
            // a letter goes down to a quarter of its size under the line it stands on
            let foot = p["y"].as_f64().unwrap() + p["size"].as_f64().unwrap() * 0.6;
            assert!(foot <= top, "{kind}: {p} {top}");
        }
        assert!(any, "{kind}: no name");
    }
}

/// The header a matrix is sorted by has an arrow beside its name, whole where the column has the room.
#[test]
fn a_matrix_shows_what_it_is_sorted_by() {
    let of = |sort: Value| {
        let mut v = json!({"body": [{"depth": 0, "label": "North", "state": "", "total": false, "cells": [7, 1]},
                {"depth": 0, "label": "South", "state": "", "total": false, "cells": [3, 2]}],
            "cols": [{"path": [], "ids": [], "v": 0}, {"path": [], "ids": [], "v": 1}],
            "names": ["Sales", "Margin"], "formats": ["#,0", "0.0"], "rowName": "Area"});
        if !sort.is_null() {
            v["sort"] = sort;
        }
        both("matrix", &v, [420.0, 200.0])
    };
    let arrows = |l: &[Value]| -> Vec<Vec<f64>> {
        let of = |p: &Value| {
            p["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| q[1].as_f64().unwrap())
                .collect()
        };
        l.iter().filter(|p| p["t"] == "poly").map(of).collect()
    };
    assert!(arrows(&of(Value::Null)).is_empty() && arrows(&of(json!({}))).is_empty());
    for v in [-1, 0, 1] {
        let (down, up) = (
            of(json!({"v": v, "desc": true})),
            of(json!({"v": v, "desc": false})),
        );
        let (d, u) = (arrows(&down), arrows(&up));
        assert_eq!((d.len(), u.len()), (1, 1), "{v}");
        // (its point is the last of the three)
        assert!(d[0][2] > d[0][0] && u[0][2] < u[0][0], "{d:?} {u:?}");
        for name in ["Area", "Sales", "Margin"] {
            assert!(has(&down, name), "{v}: {:?}", said(&down));
        }
    }
}

/// A packaged visual draws so many marks: past them it says how many it leaves out, and its axes and its words stay.
#[test]
fn the_marks_a_package_leaves_out_are_counted() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the packages are not run (development check)");
        return;
    }
    let names: Vec<&str> = (0..300).map(|i| ["A", "B"][i % 2]).collect();
    // a hundred and fifty values of each, one in six far from the others
    let values: Vec<usize> = (0..300)
        .map(|i| {
            if i % 6 < 2 && i % 12 < 2 {
                400 + 7 * i
            } else {
                50 + i % 5
            }
        })
        .collect();
    let plot = json!({"data": {"columns": [{"role": "category", "name": "Kind", "values": names}, {"role": "value", "name": "Score", "values": values}]},
        "opts": {}});
    let rows: Vec<Value> = (0..60)
        .map(|i| json!([format!("P{i}"), null, i * 37 % 101, i * 53 % 97, null]))
        .collect();
    let scatter = json!({"rows": rows, "names": ["Kind", "", "X", "Y", ""]});
    for (kind, whole) in [("box_plot", plot), ("scatter", scatter)] {
        let mut short = whole.clone();
        let o = if kind == "box_plot" {
            &mut short["opts"]
        } else {
            &mut short
        };
        o["$most"] = json!(20);
        let inputs = [(String::new(), kind, whole), (String::new(), kind, short)];
        let l = ts_drawn(&inputs, &[[520.0, 300.0]]);
        let of = |i: usize| {
            let p = l[i][0].get("prims").unwrap_or(&l[i][0]);
            p.as_array().unwrap().clone()
        };
        let (whole, short) = (of(0), of(1));
        let marks = |l: &[Value]| {
            let kept = |p: &&Value| p["t"] != "text" && p["t"] != "line" && p["left"] != true;
            l.iter().filter(kept).count()
        };
        assert!(marks(&whole) > 40, "{kind}: {}", marks(&whole));
        assert_eq!(marks(&short), 20, "{kind}");
        let told = said(&short).into_iter().find(|t| t.contains("Marks not drawn"));
        let left = short.iter().filter(|p| p["left"] == true).count();
        assert!(
            told.as_ref()
                .is_some_and(|t| t.contains(&format!("drawn: {left}"))),
            "{kind}: {left} {told:?}"
        );
        assert!(!said(&whole).iter().any(|t| t.contains("Marks not drawn")));
        assert!(!short.iter().any(|p| p["t"] == "text" && p["left"] == true));
    }
}

/// The zone of a legend that is not drawn is told to have no effect.
#[test]
fn a_zone_of_no_legend_is_told() {
    use bicraft_render::{chart_pack, zones};
    let of = |place: &str, zone: Value| {
        let mut v = json!({"rows": [["A", 46], ["B", 34], ["C", 12]], "names": ["Kind", "Sales"],
            "options": {"labelPlace": place, "legendPosition": "Right"}, "theme": {"colors": [], "background": "#FFFFFF", "identity": {}}});
        v["theme"]["identity"] = json!({"legendZone": zone, "chartZone": {"margin": 2}});
        let out = chart_pack::layout("ring", &v, 420.0, 300.0);
        out.zones.is_some_and(|z| z.lost.contains(&zones::NO_LEGEND))
    };
    assert!(of("outside", json!({"side": "left"})));
    assert!(!of("outside", Value::Null));
    assert!(!of("legend", json!({"side": "left"})));
}

/// The List slicer and the cards of a category go on past the rows a page gives: each is drawn where the reader scrolled it,
/// from the whole result, and says nothing is left out; a ranking, which ranks the rows given, says so.
#[test]
fn a_list_and_cards_scroll_past_the_rows_given() {
    const PAGE: &str = "Main";
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let m = "#table(type table [K = text, N = Int64.Type], List.Transform(List.Numbers(0, 31500), \
             each {\"Item \" & Text.PadStart(Text.From(_), 5, \"0\"), _}))";
    run("model.new", json!({"name": "Long"}));
    run("table.import", json!({"name": "T", "m": m}));
    run(
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[N])"}),
    );
    run("report.new", json!({}));
    run("page.add", json!({"display_name": PAGE}));
    let card = json!([{"role": "category", "field": "T[K]"}, {"role": "values", "field": "[Total]"}]);
    let mut add = |kind: &str, x: u32, fields: &Value, objects: Value| {
        let v = run(
            "visual.add",
            json!({"page": PAGE, "visual_type": kind, "x": x, "y": 0, "width": 300, "height": 400, "fields": fields}),
        )["visual"]
            .clone();
        run(
            "visual.set_sort",
            json!({"page": PAGE, "visual": v, "field": "T[K]", "direction": "asc"}),
        );
        if objects != json!([]) {
            run(
                "visual.format",
                json!({"page": PAGE, "visual": v, "objects": objects}),
            );
        }
        v.as_str().unwrap().to_string()
    };
    let list = add(
        "bicraftListSlicer",
        0,
        &json!([{"role": "field", "field": "T[K]"}]),
        json!([]),
    );
    let cards = add("bicraftCard", 320, &card, json!([]));
    let ranked = json!([{"object": "ranking", "property": "show", "value": true}]);
    let ranking = add("bicraftCard", 640, &card, ranked);
    // what is drawn of the three, side by side
    let mut texts = |first: usize| -> [String; 3] {
        let scroll = json!({list.as_str(): first, cards.as_str(): first, ranking.as_str(): 0});
        let r = run(
            "report.render",
            json!({"page": PAGE, "system_fonts": false, "text_dump": true, "scroll": scroll}),
        );
        let mut out: [String; 3] = Default::default();
        for t in r["pages"][0]["texts"].as_array().unwrap() {
            let at = (t["x"].as_f64().unwrap() / 320.0).floor() as usize;
            out[at].push_str(t["t"].as_str().unwrap());
            out[at].push('|');
        }
        out
    };
    let (top, far) = (texts(0), texts(31_400));
    for v in 0..2 {
        assert!(top[v].contains("Item 00001"), "{}", top[v]);
        assert!(far[v].contains("Item 31401"), "{}", far[v]);
        for l in [&top[v], &far[v]] {
            assert!(!l.contains("First rows only"), "{l}");
        }
    }
    assert!(far[1].contains("31,401"), "{}", far[1]);
    assert!(top[2].contains("First rows only"), "{}", top[2]);
}

/// The cells of one value of a matrix take a colour or an icon by their value: along the values, or by the author's limits. The
/// totals take none, and a figure reads on its colour.
#[test]
fn a_matrix_colors_its_cells_by_rule() {
    use std::collections::BTreeSet;
    let of = |options: Value| {
        let mut o = json!({"rulesShow": true, "rulesLow": "#AA0000", "rulesMiddle": "#DDDD00", "rulesHigh": "#007700"});
        for (k, v) in options.as_object().unwrap() {
            o[k] = v.clone();
        }
        let row = |label: &str, total: bool, cells: [i32; 2]| json!({"depth": 0, "label": label, "state": "", "total": total, "cells": cells});
        let v = json!({"body": [row("A", false, [10, 1]), row("B", false, [20, 2]), row("C", false, [30, 3]), row("D", false, [-5, 4]),
                row("Total", true, [55, 10])],
            "cols": [{"path": [], "ids": [], "v": 0}, {"path": [], "ids": [], "v": 1}],
            "names": ["Sales", "Margin"], "formats": ["#,0", "#,0"], "rowName": "Area", "options": o});
        both("matrix", &v, [420.0, 260.0])
    };
    let ours = |p: &&Value, t: &str| p["t"] == t;
    // the grounds of the cells, from the top
    let grounds = |l: &[Value]| -> Vec<String> {
        let fills = l
            .iter()
            .filter(|p| ours(p, "rect") && p["role"] == "band" && p["w"].as_f64().unwrap() < 250.0);
        fills.map(|p| p["fill"].as_str().unwrap().to_string()).collect()
    };
    let ink = |l: &[Value], text: &str| {
        let p = l.iter().find(|p| p["text"] == text).unwrap();
        p["fill"].as_str().unwrap().to_string()
    };
    let plain = ink(&of(json!({"rulesShow": false})), "20");
    // along the values: the lowest and the highest have the colours given, another between
    let l = of(json!({}));
    let g = grounds(&l);
    assert!(g.len() == 4 && g[3] == "#AA0000" && g[2] == "#007700", "{g:?}");
    assert_eq!(g.iter().collect::<BTreeSet<_>>().len(), 4, "{g:?}");
    assert_ne!(ink(&l, "-5"), plain, "a light figure on a dark red");
    assert_eq!(ink(&l, "55"), plain);
    // by limits, in either order; the other value, by its name
    let g = grounds(&of(json!({"rulesLimit1": 25, "rulesLimit2": 10})));
    assert_eq!(g, ["#DDDD00", "#DDDD00", "#007700", "#AA0000"]);
    let g = grounds(&of(json!({"rulesValue": " margin ", "rulesLimit1": 3})));
    assert_eq!(g, ["#AA0000", "#AA0000", "#007700", "#007700"]);
    // the text alone, made to read
    let l = of(json!({"rulesPaint": "text", "rulesLimit1": 15}));
    assert!(grounds(&l).is_empty());
    assert_eq!(
        (ink(&l, "10"), ink(&l, "30")),
        ("#AA0000".into(), "#007700".into())
    );
    assert_eq!(ink(&l, "55"), plain);
    // an icon beside the figure, which keeps its ink: its shape says the part too
    let l = of(json!({"rulesPaint": "icon", "rulesLimit1": 10, "rulesLimit2": 25}));
    let marks: Vec<&str> = l
        .iter()
        .filter(|p| ours(p, "poly") || ours(p, "circle"))
        .map(|p| p["t"].as_str().unwrap())
        .collect();
    assert_eq!(marks, ["circle", "circle", "poly", "poly"]);
    assert_eq!(ink(&l, "20"), plain);
    assert!(
        said(&of(json!({"rulesValue": "Gone"})))
            .iter()
            .any(|t| t.contains("color by rule"))
    );
}

/// Under a ring too narrow for the words, the line that its parts are sums says so in fewer words: never a number alone, nor a name of
/// which one letter is left (G1493).
#[test]
fn the_line_of_sums_says_something_at_every_width() {
    let mut short = 0;
    for lang in ["en", "fr", "de", "ja"] {
        let input = json!({"rows": [["a", 5], ["b", 3], ["c", 2]], "names": ["Kind", "Share of the sales of the year"],
            "lang": lang, "options": {}, "notAdding": ["Share of the sales of the year"]});
        for w in (130..=640).step_by(17) {
            let all = said(&both("ring", &input, [f64::from(w), 178.0]));
            let line = all.last().unwrap();
            let letters = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count();
            assert!(letters(line) >= 4, "{lang} {w}: `{line}`");
            if let Some((_, name)) = line.split_once(" (") {
                assert!(!line.ends_with('…') || letters(name) >= 3, "{lang} {w}: `{line}`");
            } else {
                assert!(!line.contains("1…"), "{lang} {w}: `{line}`");
            }
            short += usize::from(!line.contains('1'));
        }
    }
    assert!(short > 0, "no width was too narrow for the words");
}

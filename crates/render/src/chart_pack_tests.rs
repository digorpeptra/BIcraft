//! The chart pack's layouts on their own: the rules each drawing keeps and hostile input. The
//! comparison with the TypeScript is the engine's golden test (tests/report/chart_pack_tests.rs).

use serde_json::{Value, json};

use super::*;

fn prims(kind: &str, input: Value, w: f64, h: f64) -> Vec<Value> {
    // the Modern card behind the plot is no mark
    layout(kind, &input, w, h)
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["role"] != "card")
        .collect()
}

fn num(p: &Value, k: &str) -> f64 {
    p[k].as_f64().unwrap()
}

/// A node's box of the organization chart (not the 4 px accent strip Modern adds to it).
fn org_box(p: &Value) -> bool {
    p["t"] == "rect" && p["w"] != 4.0 && p["role"] != "card"
}

#[test]
fn org_boxes_of_a_level_never_overlap_and_parents_centre_over_children() {
    let mut rows = vec![json!(["ceo", null, "Chief", 10])];
    for i in 0..4 {
        rows.push(json!([format!("vp{i}"), "ceo", format!("VP {i}"), i]));
        for j in 0..3 {
            rows.push(json!([
                format!("m{i}{j}"),
                format!("vp{i}"),
                format!("Manager {i}.{j}"),
                null
            ]));
        }
    }
    let out = layout("org", &json!({"rows": rows}), 900.0, 400.0);
    let boxes: Vec<Value> = out.prims.iter().map(Prim::json).filter(org_box).collect();
    assert_eq!(boxes.len(), 17);
    for a in &boxes {
        for b in &boxes {
            if a != b && num(a, "y") == num(b, "y") {
                let (l, r) = if num(a, "x") < num(b, "x") { (a, b) } else { (b, a) };
                assert!(num(l, "x") + num(l, "w") <= num(r, "x") + 0.01, "{l} {r}");
            }
        }
    }
    // the root is centred between its first and last child
    let centre = |p: &Value| num(p, "x") + num(p, "w") / 2.0;
    let root = &boxes[0];
    let kids: Vec<&Value> = boxes
        .iter()
        .filter(|b| num(b, "y") > num(root, "y") && num(b, "y") < 200.0)
        .collect();
    assert_eq!(kids.len(), 4);
    let mid = (centre(kids[0]) + centre(kids[3])) / 2.0;
    assert!((centre(root) - mid).abs() < 0.02, "{} {mid}", centre(root));
    // each node is a hit; the root and the VPs carry a toggle
    assert_eq!(out.hits.iter().filter(|h| h["toggle"] != json!(true)).count(), 17);
    assert_eq!(out.hits.iter().filter(|h| h["toggle"] == json!(true)).count(), 5);
}

#[test]
fn org_left_to_right_puts_levels_across_and_parents_level_with_their_children() {
    let mut rows = vec![json!(["ceo", null, "Chief", 10])];
    for i in 0..3 {
        rows.push(json!([format!("vp{i}"), "ceo", format!("VP {i}"), i]));
        for j in 0..2 {
            rows.push(json!([format!("m{i}{j}"), format!("vp{i}"), "M", null]));
        }
    }
    let input = json!({"rows": rows, "options": {"leftToRight": true}});
    let out = layout("org", &input, 600.0, 500.0);
    let boxes: Vec<Value> = out.prims.iter().map(Prim::json).filter(org_box).collect();
    assert_eq!(boxes.len(), 10);
    // three levels: three distinct lefts, the root's the smallest; boxes of a level do not overlap
    let mut lefts: Vec<f64> = boxes.iter().map(|b| num(b, "x")).collect();
    lefts.sort_by(f64::total_cmp);
    lefts.dedup();
    assert_eq!(lefts.len(), 3, "{lefts:?}");
    assert_eq!(num(&boxes[0], "x"), lefts[0]);
    for a in &boxes {
        for b in &boxes {
            if a != b && num(a, "x") == num(b, "x") {
                let (t, u) = if num(a, "y") < num(b, "y") { (a, b) } else { (b, a) };
                assert!(num(t, "y") + num(t, "h") <= num(u, "y") + 0.01, "{t} {u}");
            }
        }
    }
    // the root's middle between its first and last child's
    let middle = |p: &Value| num(p, "y") + num(p, "h") / 2.0;
    let kids: Vec<&Value> = boxes.iter().filter(|b| num(b, "x") == lefts[1]).collect();
    assert_eq!(kids.len(), 3);
    let mid = (middle(kids[0]) + middle(kids[2])) / 2.0;
    assert!((middle(&boxes[0]) - mid).abs() < 0.02);
    // the root's button sits on its box's right edge, at its middle
    let root = &boxes[0];
    let button = out
        .hits
        .iter()
        .find(|h| h["toggle"] == json!(true))
        .and_then(|h| h["prim"].as_u64())
        .and_then(|i| out.prims.get(i as usize))
        .map(Prim::json)
        .unwrap();
    assert!(
        (num(&button, "cx") - (num(root, "x") + num(root, "w"))).abs() < 0.02,
        "{button}"
    );
    assert!((num(&button, "cy") - middle(root)).abs() < 0.02, "{button}");
    // top-down by default: one top for the root's level
    let td = layout("org", &json!({"rows": rows}), 600.0, 500.0);
    let tops: Vec<f64> = td
        .prims
        .iter()
        .map(Prim::json)
        .filter(org_box)
        .map(|b| num(&b, "y"))
        .collect();
    assert_eq!(tops.iter().filter(|y| **y == tops[0]).count(), 1);
}

#[test]
fn mekko_series_take_their_colour_option_else_the_looks_palette() {
    let rows = json!([["N", "x", 30], ["N", "y", 10], ["N", "z", 5]]);
    let fills = |o: Value| -> Vec<String> {
        let input =
            json!({"rows": rows, "options": o, "theme": {"colors": ["#3B5BA9", "#C0504D", "#9BBB59"]}});
        layout("mekko", &input, 400.0, 300.0)
            .prims
            .iter()
            .map(Prim::json)
            .filter(|p| p["t"] == "rect" && p["role"] != "card" && num(p, "w") > 10.0)
            .map(|p| p["fill"].as_str().unwrap().to_string())
            .collect()
    };
    let theme = fills(json!({"styleGradient": false}));
    assert_eq!(theme, ["#3B5BA9", "#C0504D", "#9BBB59"]);
    let set =
        fills(json!({"styleGradient": false, "color1": "#112233", "color3": "#aa5500", "color2": "red"}));
    assert_eq!(set, ["#112233", "#C0504D", "#AA5500"]);
}

#[test]
fn org_collapse_hides_the_subtree_and_levels_set_the_default() {
    let rows = json!([
        ["a", "", "A", 1],
        ["b", "a", "B", 2],
        ["c", "b", "C", 3],
        ["d", "a", "D", 4]
    ]);
    let count = |o: Value| {
        prims("org", json!({"rows": rows, "options": o}), 400.0, 300.0)
            .iter()
            .filter(|p| org_box(p))
            .count()
    };
    assert_eq!(count(json!({})), 4);
    assert_eq!(count(json!({"toggled": ["b"]})), 3);
    assert_eq!(count(json!({"toggled": ["a"]})), 1);
    assert_eq!(count(json!({"levels": 2})), 3);
    assert_eq!(count(json!({"levels": 2, "toggled": ["b"]})), 4);
    assert_eq!(count(json!({"levels": 1})), 1);
}

#[test]
fn org_cycles_and_duplicates_still_draw_every_node_once() {
    // a ↔ b is a cycle (no root): the first of it becomes a root; a repeated id is skipped
    let rows = json!([
        ["a", "b", "A"],
        ["b", "a", "B"],
        ["a", "x", "again"],
        ["c", "c", "C"]
    ]);
    let out = prims("org", json!({"rows": rows}), 300.0, 200.0);
    assert_eq!(out.iter().filter(|p| org_box(p)).count(), 3);
}

#[test]
fn venn_counts_each_region_and_keeps_the_four_largest_sets() {
    let rows = json!([
        ["1", "A"],
        ["2", "A"],
        ["3", "A"],
        ["3", "B"],
        ["4", "B"],
        ["5", "C"],
        ["3", "C"],
        ["1", "C"],
        ["9", "D"],
        ["9", "E"],
        ["8", "D"],
        ["1", "A"]
    ]);
    // the four largest sets as a Venn diagram (five sets or more draw a matrix by default)
    let out = layout(
        "venn",
        &json!({"rows": rows, "options": {"manySets": "largest"}}),
        400.0,
        300.0,
    );
    let regions: Vec<(u64, u64)> = out
        .hits
        .iter()
        .filter(|h| h.get("region").is_some())
        .map(|h| (h["region"].as_u64().unwrap(), h["n"].as_u64().unwrap()))
        .collect();
    // A = {1,2,3}, B = {3,4}, C = {5,3,1}, D = {9,8} (E = {9} not drawn): A only {2}, B only {4},
    // C only {5}, A and C {1}, A, B and C {3}, D only {8,9}
    assert_eq!(
        regions,
        vec![
            (1, 1),
            (2, 1),
            (3, 0),
            (4, 1),
            (5, 1),
            (6, 0),
            (7, 1),
            (8, 2),
            (9, 0),
            (10, 0),
            (11, 0),
            (12, 0),
            (13, 0),
            (14, 0),
            (15, 0)
        ]
    );
    let texts: Vec<String> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "text")
        .map(|p| p["text"].as_str().unwrap().to_string())
        .collect();
    assert!(texts.contains(&"1 more set not drawn".to_string()), "{texts:?}");
    // the layout never depends on the counts: other memberships, same circles
    let circles = |rows: Value| {
        prims("venn", json!({"rows": rows}), 400.0, 300.0)
            .into_iter()
            .filter(|p| p["t"] == "circle")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        circles(json!([["1", "A"], ["2", "B"], ["3", "C"]])),
        circles(json!([["1", "A"], ["1", "B"], ["1", "C"], ["2", "A"]]))
    );
}

/// Whether (`x`, `y`) is inside the polygon (even-odd rule).
fn in_polygon(pts: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    let n = pts.len();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + n - 1) % n]);
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    inside
}

/// Four sets are four ellipses with all fifteen regions: each region's count is written inside
/// exactly the ellipses of its sets (in the layout's units and on the drawn polygons), inside the
/// visual, and the ellipses never depend on the counts.
#[test]
fn venn_four_sets_draw_every_region_with_its_count_inside_it() {
    use super::venn::{REGION_POINTS, in_ellipse};
    for (m, p) in REGION_POINTS.iter().enumerate().skip(1) {
        let mask = (0..4)
            .filter(|j| in_ellipse(*j, p.0, p.1))
            .fold(0, |a, j| a | (1 << j));
        assert_eq!(mask, m, "region {m}'s point {p:?} is in {mask}");
    }
    let rows = json!([
        ["a", "P"],
        ["b", "Q"],
        ["c", "R"],
        ["d", "S"],
        ["e", "P"],
        ["e", "Q"],
        ["e", "R"],
        ["e", "S"]
    ]);
    for (w, h) in [(400.0, 300.0), (300.0, 400.0), (600.0, 220.0), (160.0, 140.0)] {
        for preset in ["minimal", "modern", "bold"] {
            let at = format!("{w}x{h} {preset}");
            let input = json!({"rows": rows, "options": {"stylePreset": preset}});
            let out = layout("venn", &input, w, h);
            let ellipses: Vec<Vec<(f64, f64)>> = out
                .hits
                .iter()
                .filter(|x| x.get("set").is_some())
                .filter_map(|x| match out.prims.get(x["prim"].as_u64()? as usize) {
                    Some(Prim::Poly { points, .. }) => Some(points.clone()),
                    _ => None,
                })
                .collect();
            assert_eq!(ellipses.len(), 4, "{at}");
            let counts: Vec<(u64, (f64, f64))> = out
                .hits
                .iter()
                .filter_map(|x| {
                    let m = x.get("region")?.as_u64()?;
                    match out.prims.get(x["prim"].as_u64()? as usize)? {
                        Prim::Text { x, y, .. } => Some((m, (*x, *y))),
                        _ => None,
                    }
                })
                .collect();
            assert_eq!(counts.len(), 15, "{at}");
            for (m, (x, y)) in counts {
                assert!(
                    (0.0..=w).contains(&x) && (0.0..=h).contains(&y),
                    "{at}: {m} at {x},{y}"
                );
                let mask = (0..4)
                    .filter(|j| in_polygon(&ellipses[*j], x, y))
                    .fold(0, |a, j| a | (1 << j));
                assert_eq!(mask, m, "{at}: region {m}'s count is drawn in {mask}");
            }
            for e in &ellipses {
                for (x, y) in e {
                    assert!(
                        (0.0..=w).contains(x) && (0.0..=h).contains(y),
                        "{at}: {x},{y} outside"
                    );
                }
            }
        }
    }
    let polys = |rows: Value| {
        prims("venn", json!({"rows": rows}), 400.0, 300.0)
            .into_iter()
            .filter(|p| p["t"] == "poly")
            .collect::<Vec<_>>()
    };
    assert_eq!(
        polys(json!([["1", "A"], ["2", "B"], ["3", "C"], ["4", "D"]])),
        polys(json!([
            ["1", "A"],
            ["1", "B"],
            ["1", "C"],
            ["1", "D"],
            ["2", "A"]
        ]))
    );
}

#[test]
fn mekko_areas_are_shares_of_the_whole() {
    let rows = json!([
        ["N", "x", 30],
        ["N", "y", 10],
        ["S", "x", 20],
        ["S", "y", 40],
        ["S", "z", -5]
    ]);
    let out = layout("mekko", &json!({"rows": rows}), 400.0, 300.0);
    let segs: Vec<Value> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "rect" && num(p, "w") > 10.0 && p["role"] != "card")
        .collect();
    assert_eq!(segs.len(), 4);
    let area = |p: &Value| (num(p, "w") + 1.0) * num(p, "h");
    let total: f64 = segs.iter().map(area).sum();
    // N|x is 30 of 100
    assert!(
        (area(&segs[0]) / total - 0.3).abs() < 0.01,
        "{}",
        area(&segs[0]) / total
    );
    assert_eq!(out.hits.len(), 4);
}

#[test]
fn calendar_draws_every_day_of_the_years_with_months_in_the_language() {
    let rows = json!([
        ["2024-02-29", 5],
        ["2024-03-01T10:00:00", 1],
        ["2024-03-01T18:00:00", 2],
        ["bad", 3]
    ]);
    let out = layout("calendar", &json!({"rows": rows, "lang": "fr"}), 900.0, 200.0);
    let cells = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "rect" && num(p, "w") > 0.0 && p["role"] != "card")
        .count();
    // every day of 2024, and the legend's five steps
    assert_eq!(cells, 366 + 5);
    assert_eq!(out.hits.len(), 2);
    // two rows of one day add up
    assert!(
        out.hits.iter().any(|h| h["value"] == json!(3.0)),
        "{:?}",
        out.hits
    );
    let texts: Vec<String> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter_map(|p| p["text"].as_str().map(str::to_string))
        .collect();
    assert!(
        texts.contains(&"févr.".to_string()) && texts.contains(&"2024".to_string()),
        "{texts:?}"
    );
    assert_eq!(calendar::weekday(0), 3);
}

#[test]
fn org_compaction_packs_narrow_subtrees_without_overlap() {
    // a chain whose four leaves fit under the chain's neighbours' gap
    let rows = json!([
        ["r", null, "R"],
        ["a", "r", "A"],
        ["a1", "a", "A1"],
        ["a11", "a1", "x"],
        ["a12", "a1", "x"],
        ["a13", "a1", "x"],
        ["a14", "a1", "x"],
        ["b", "r", "B"],
        ["b1", "b", "x"],
        ["b2", "b", "x"],
        ["b3", "b", "x"],
        ["b4", "b", "x"]
    ]);
    let boxes = |o: Value| -> Vec<Value> {
        prims("org", json!({"rows": rows, "options": o}), 400.0, 300.0)
            .into_iter()
            .filter(org_box)
            .collect()
    };
    let compact = boxes(json!({}));
    let slots = boxes(json!({"compact": false}));
    assert_eq!((compact.len(), slots.len()), (12, 12));
    // 6.5 units instead of 8 leaves: wider boxes
    let ratio = num(&compact[0], "w") / num(&slots[0], "w");
    assert!((ratio - 8.0 / 6.5).abs() < 0.01, "{ratio}");
    for list in [&compact, &slots] {
        for a in list.iter() {
            for b in list.iter() {
                if a != b && num(a, "y") == num(b, "y") {
                    let (l, r) = if num(a, "x") < num(b, "x") { (a, b) } else { (b, a) };
                    assert!(num(l, "x") + num(l, "w") <= num(r, "x") + 0.01, "{l} {r}");
                }
            }
        }
    }
}

#[test]
fn venn_proportional_areas_follow_the_counts() {
    // A has 9 items, B 6, 3 shared
    let rows: Vec<Value> = (1..=9)
        .map(|i| json!([format!("{i}"), "A"]))
        .chain((7..=12).map(|i| json!([format!("{i}"), "B"])))
        .collect();
    let c: Vec<Value> = prims(
        "venn",
        json!({"rows": rows, "options": {"proportional": true}}),
        400.0,
        300.0,
    )
    .into_iter()
    // (a legend's swatch is a small disc)
    .filter(|p| p["t"] == "circle" && num(p, "r") > 6.0)
    .collect();
    assert_eq!(c.len(), 2);
    let (ra, rb) = (num(&c[0], "r"), num(&c[1], "r"));
    assert!(((ra * ra) / (rb * rb) - 1.5).abs() < 0.01, "{ra} {rb}");
    // the overlap's area is 3 / 9 of A's
    let d = num(&c[1], "cx") - num(&c[0], "cx");
    let (ca, cb) = (
        (d * d + ra * ra - rb * rb) / (2.0 * d * ra),
        (d * d + rb * rb - ra * ra) / (2.0 * d * rb),
    );
    let k = (-d + ra + rb) * (d + ra - rb) * (d - ra + rb) * (d + ra + rb);
    let lens = ra * ra * ca.acos() + rb * rb * cb.acos() - 0.5 * k.sqrt();
    assert!((lens / (std::f64::consts::PI * ra * ra) - 1.0 / 3.0).abs() < 0.01);
    // no shared item: touching; all shared: one inside the other
    assert!((venn::apart(2.0, 1.0, 0.0) - 3.0).abs() < 1e-12);
    assert!((venn::apart(2.0, 1.0, 1.0) - 1.0).abs() < 1e-12);
}

#[test]
fn calendar_months_only_and_sunday_first() {
    // 2024-03-11 to 2024-05-21: March, April and May drawn, 92 days
    let rows: Vec<Value> = (0..72)
        .map(|i| {
            let (y, m, d) = crate::spec::civil_from_days(19_793 + i);
            json!([format!("{y:04}-{m:02}-{d:02}"), 1])
        })
        .collect();
    let cells = |o: Value| {
        prims("calendar", json!({"rows": rows, "options": o}), 600.0, 160.0)
            .into_iter()
            .filter(|p| p["t"] == "rect" && num(p, "w") != 10.0)
            .collect::<Vec<_>>()
    };
    assert_eq!(cells(json!({"showLegend": false})).len(), 366);
    let months = cells(json!({"monthsOnly": true, "showLegend": false}));
    assert_eq!(months.len(), 31 + 30 + 31);
    // 2024-03-01 was a Friday: row 4 Monday first, row 5 Sunday first
    let first_y = |o: Value| {
        let c = cells(o);
        num(&c[0], "y")
    };
    let monday = first_y(json!({"monthsOnly": true, "showLegend": false}));
    let sunday = first_y(json!({"monthsOnly": true, "sundayFirst": true, "showLegend": false}));
    let c = num(&months[1], "y") - num(&months[0], "y");
    assert!((sunday - monday - c).abs() < 0.02, "{monday} {sunday} {c}");
}

#[test]
fn calendar_week_ranges_and_fiscal_years() {
    // 2024-03-13 (a Wednesday) to 2024-03-20: two weeks drawn, Monday or Sunday first
    let rows: Vec<Value> = (2..10)
        .map(|i| {
            let (y, m, d) = crate::spec::civil_from_days(19_793 + i);
            json!([format!("{y:04}-{m:02}-{d:02}"), 1])
        })
        .collect();
    let cells = |o: Value| {
        prims("calendar", json!({"rows": rows, "options": o}), 600.0, 160.0)
            .into_iter()
            .filter(|p| p["t"] == "rect" && num(p, "w") != 10.0)
            .count()
    };
    assert_eq!(cells(json!({"weeksOnly": true, "showLegend": false})), 14);
    assert_eq!(
        cells(json!({"weeksOnly": true, "sundayFirst": true, "showLegend": false})),
        14
    );
    // the weeks are narrower than the months
    assert_eq!(
        cells(json!({"weeksOnly": true, "monthsOnly": true, "showLegend": false})),
        14
    );
    // a fiscal year from July: 2023-07-01 to 2024-06-30 is one year, FY2024, from July
    assert_eq!(
        calendar::year_of(crate::spec::days_from_civil(2023, 7, 1), 7),
        2024
    );
    assert_eq!(
        calendar::year_of(crate::spec::days_from_civil(2023, 6, 30), 7),
        2023
    );
    assert_eq!(
        calendar::year_start(2024, 7),
        crate::spec::days_from_civil(2023, 7, 1)
    );
    let fy = json!([["2023-07-01", 1], ["2024-06-30", 2]]);
    for (preset, lang, name) in [
        ("minimal", "en", "FY2024"),
        ("modern", "en", "FY2024"),
        ("modern", "fr", "Ex. 2024"),
    ] {
        let at = format!("{preset} {lang}");
        let draw = |o: Value| {
            prims(
                "calendar",
                json!({"rows": fy, "lang": lang, "options": o}),
                900.0,
                300.0,
            )
        };
        let mut o = json!({"showLegend": false, "fiscalStart": 7, "stylePreset": preset});
        let p = draw(o.clone());
        let days = p.iter().filter(|p| p["t"] == "rect" && num(p, "w") > 0.0).count();
        assert_eq!(days, 366, "{at}");
        let texts: Vec<&str> = p.iter().filter_map(|p| p["text"].as_str()).collect();
        assert!(
            texts.contains(&name) && !texts.contains(&"2023"),
            "{at}: {texts:?}"
        );
        let (jul, jan) = if lang == "fr" {
            ("juil.", "janv.")
        } else {
            ("Jul", "Jan")
        };
        let pos = |s: &str| texts.iter().position(|t| *t == s);
        assert!(pos(jul) < pos(jan) && pos(jan).is_some(), "{at}: {texts:?}");
        // every text whole inside the visual
        for t in p.iter().filter(|p| p["t"] == "text") {
            let w = t["text"].as_str().unwrap().chars().count() as f64 * num(t, "size") * 0.55;
            let x0 = match t["anchor"].as_str() {
                Some("end") => num(t, "x") - w,
                Some("middle") => num(t, "x") - w / 2.0,
                _ => num(t, "x"),
            };
            assert!(x0 >= 0.0 && x0 + w <= 900.0, "{at}: {t}");
        }
        // calendar years: two blocks
        o["fiscalStart"] = json!(1);
        let days = draw(o)
            .iter()
            .filter(|p| p["t"] == "rect" && num(p, "w") > 0.0)
            .count();
        assert_eq!(days, 365 + 366, "{at}");
    }
}

#[test]
fn hostile_input_never_panics() {
    let odd = [
        json!(null),
        json!({}),
        json!({"rows": 5}),
        json!({"rows": [1, "x", null, [], [[]], [{"a": 1}], [1e308, -1e308, 1e308, 1e308]]}),
        json!({"rows": [["a", "a", "a", "a"]], "options": {"fontSize": 1e300, "levels": -5, "toggled": "x", "color": "#GGGGGG"}}),
        json!({"rows": [["-271821-04-20", 1], [8.64e15, 1], [-8.64e15, 2], ["9999-12-31", 1e308]], "options": []}),
        json!({"rows": [["-271821-04-20", 1], ["275760-09-13", 1], ["b", "b"], ["a", "b"]], "options": {"compact": true, "proportional": true, "monthsOnly": true, "sundayFirst": true, "sortColumns": true, "widthAxis": true}}),
        json!({"rows": [["a", "b"], ["b", "a"], ["c", "a"], ["d", "c"]], "options": {"compact": false, "proportional": true}}),
        // a tree far larger than its visual, moved to places that are none
        json!({"rows": (0..200).map(|i| json!([i, i / 9, "x", i, "data:image/png;base64,AAAA"])).collect::<Vec<_>>(), "first": 1e300, "firstAcross": -7.5}),
        json!({"rows": (0..200).map(|i| json!([i, i - 1])).collect::<Vec<_>>(), "first": "x", "firstAcross": [1], "options": {"leftToRight": true, "styleDirection": "rtl"}}),
    ];
    for kind in KINDS {
        for input in &odd {
            for (w, h) in [
                (0.0, 0.0),
                (1.0, 1.0),
                (-5.0, 10.0),
                (1e6, 1e6),
                (f64::NAN, 50.0),
                (300.0, 200.0),
            ] {
                let _ = layout(kind, input, w, h);
            }
        }
        // the caps hold
        let many: Vec<Value> = (0..20_000)
            .map(|i| json!([format!("{i}"), format!("{}", i / 3), "x", i]))
            .collect();
        let out = layout(kind, &json!({"rows": many}), 2000.0, 2000.0);
        assert!(out.prims.len() < 30_000, "{kind}: {}", out.prims.len());
    }
    assert!(layout("other", &json!({}), 10.0, 10.0).prims.is_empty());
}

fn sankey_nodes(out: &Out) -> Vec<(String, Value)> {
    out.hits
        .iter()
        .filter(|h| h.get("node").is_some())
        .map(|h| {
            let p = out.prims[h["prim"].as_u64().unwrap() as usize].json();
            (h["name"].as_str().unwrap().to_string(), p)
        })
        .collect()
}

fn sankey_node(out: &Out, name: &str) -> Value {
    sankey_nodes(out)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, p)| p)
        .unwrap_or_else(|| panic!("no node {name}"))
}

#[test]
fn sankey_chains_go_to_later_columns_and_heights_follow_the_flow() {
    let rows = json!([
        ["A", "B", 10],
        ["B", "C", 6],
        ["A", "C", 4],
        ["D", "C", 30],
        ["A", "E", 5]
    ]);
    let out = layout("sankey", &json!({"rows": rows}), 600.0, 300.0);
    let x = |n: &str| num(&sankey_node(&out, n), "x");
    let h = |n: &str| num(&sankey_node(&out, n), "h");
    // A and D have no incoming link; B follows A; C follows B (longest path), E follows A
    assert_eq!(x("A"), x("D"));
    assert!(
        x("B") > x("A") && x("C") > x("B"),
        "{} {} {}",
        x("A"),
        x("B"),
        x("C")
    );
    assert_eq!(x("E"), x("B"));
    // heights are max(in, out): A 19 out, B 10, C 40 in, D 30, E 5
    let unit = h("E") / 5.0;
    for (n, v) in [("A", 19.0), ("B", 10.0), ("C", 40.0), ("D", 30.0)] {
        assert!((h(n) - v * unit).abs() < 0.05, "{n}: {} vs {}", h(n), v * unit);
    }
    // one ribbon per link, each a closed band of 34 points a column it spans, inside the visual
    let ribbons: Vec<Value> = out
        .hits
        .iter()
        .filter(|h| h.get("link").is_some())
        .map(|h| out.prims[h["prim"].as_u64().unwrap() as usize].json())
        .collect();
    assert_eq!(ribbons.len(), 5);
    for r in &ribbons {
        assert_eq!(r["t"], "poly");
        let pts = r["points"].as_array().unwrap();
        assert!(!pts.is_empty() && pts.len() % 34 == 0, "{}", pts.len());
        for p in pts {
            let (px, py) = (p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
            assert!((0.0..=600.0).contains(&px) && (0.0..=300.0).contains(&py), "{p}");
        }
    }
    // no node of a column overlaps another (the padding stays between them)
    for (a, pa) in sankey_nodes(&out) {
        for (b, pb) in sankey_nodes(&out) {
            if a < b && num(&pa, "x") == num(&pb, "x") {
                let (t, u) = if num(&pa, "y") < num(&pb, "y") {
                    (&pa, &pb)
                } else {
                    (&pb, &pa)
                };
                assert!(num(t, "y") + num(t, "h") <= num(u, "y") + 0.02, "{a} {b}");
            }
        }
    }
}

#[test]
fn sankey_breaks_cycles_and_says_so() {
    let rows = json!([["A", "B", 3], ["B", "C", 2], ["C", "A", 1], ["S", "S", 4]]);
    let out = layout("sankey", &json!({"rows": rows, "lang": "fr"}), 400.0, 200.0);
    // the walk from A breaks C → A; the self link S → S leaves S without flow (not drawn)
    let names: Vec<String> = sankey_nodes(&out).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["A", "B", "C"]);
    assert_eq!(out.hits.iter().filter(|h| h.get("link").is_some()).count(), 2);
    let texts: Vec<Value> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "text")
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t["text"] == "2 liens en boucle non dessinés"),
        "{texts:?}"
    );
    let out = layout(
        "sankey",
        &json!({"rows": [["A", "B", 1], ["B", "A", 1]]}),
        400.0,
        200.0,
    );
    let texts: Vec<Value> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "text")
        .collect();
    assert!(
        texts.iter().any(|t| t["text"] == "1 link in a cycle not drawn"),
        "{texts:?}"
    );
}

#[test]
fn sankey_sweeps_reduce_crossings() {
    // seen order puts Z, Y, X in the second column; A links to Z and X, B to Y: X moves above Y
    let rows = json!([["A", "Z", 1], ["B", "Y", 5], ["A", "X", 5]]);
    let out = layout("sankey", &json!({"rows": rows}), 400.0, 300.0);
    let y = |n: &str| num(&sankey_node(&out, n), "y");
    assert!(y("A") < y("B"));
    assert!(y("X") < y("Y"), "{} {}", y("X"), y("Y"));
    // and it is deterministic
    assert_eq!(out, layout("sankey", &json!({"rows": rows}), 400.0, 300.0));
}

#[test]
fn sankey_options_and_caps() {
    let rows = json!([["A", "B", 2], ["A", "C", 1]]);
    let o = json!({"linkColor": "fixed", "linkFill": "#123456", "linkOpacity": 70, "nodeWidth": 20, "showLabels": false});
    let out = layout("sankey", &json!({"rows": rows, "options": o}), 400.0, 200.0);
    let prims: Vec<Value> = out.prims.iter().map(Prim::json).collect();
    assert!(
        prims
            .iter()
            .filter(|p| p["t"] == "poly")
            .all(|p| p["fill"] == "#123456" && p["opacity"] == 0.7)
    );
    assert!(
        prims
            .iter()
            .filter(|p| p["t"] == "rect" && p["role"] != "card")
            .all(|p| p["w"] == 20.0)
    );
    assert!(!prims.iter().any(|p| p["t"] == "text"));
    let dest = layout(
        "sankey",
        &json!({"rows": rows, "options": {"linkColor": "destination"}}),
        400.0,
        200.0,
    );
    let fills: Vec<Value> = dest
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "poly")
        .map(|p| p["fill"].clone())
        .collect();
    assert_eq!(
        fills,
        [
            json!(crate::look::BICRAFT_PALETTE[1]),
            json!(crate::look::BICRAFT_PALETTE[2])
        ]
    );
    // 20,000 distinct links: rows, nodes and links stay capped
    let many: Vec<Value> = (0..20_000)
        .map(|i| json!([format!("s{}", i % 150), format!("t{i}"), 1 + i % 7]))
        .collect();
    let out = layout("sankey", &json!({"rows": many}), 2000.0, 2000.0);
    assert!(out.hits.iter().filter(|h| h.get("node").is_some()).count() <= sankey::MAX_NODES);
    assert!(out.hits.iter().filter(|h| h.get("link").is_some()).count() <= sankey::MAX_LINKS);
}

/// `n` scatter rows: a name, two groups, x = i and y = (i * 7) mod 101.
fn scatter_input(n: usize, options: Value) -> Value {
    let rows: Vec<Value> = (0..n)
        .map(|i| {
            json!([
                format!("p{i}"),
                if i % 2 == 0 { "a" } else { "b" },
                i,
                (i * 7) % 101
            ])
        })
        .collect();
    json!({"rows": rows, "options": options})
}

fn texts(out: &Out) -> Vec<String> {
    out.prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "text")
        .filter_map(|p| p["text"].as_str().map(str::to_string))
        .collect()
}

fn stroked(p: &Value) -> bool {
    p.get("stroke")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

#[test]
fn scatter_draws_every_point_up_to_the_cap_and_notes_the_rest() {
    let out = layout(
        "scatter",
        &scatter_input(1500, json!({"density": "off"})),
        600.0,
        400.0,
    );
    let points = out.hits.iter().filter(|h| h.get("group").is_some()).count();
    assert_eq!(points, 1500, "every point drawn, none sampled");
    assert!(!texts(&out).iter().any(|t| t.starts_with("First")));
    // asked for one by one where they are too many: drawn, with a warning
    for (n, drawn, said) in [
        (12_000, 12_000, "12,000 points: slow to draw and hard to read"),
        (102_000, scatter::MAX_POINTS, "First 100,000 of 102,000 points"),
    ] {
        let many = layout(
            "scatter",
            &scatter_input(n, json!({"density": "off"})),
            900.0,
            400.0,
        );
        // (each is the pointer's, or under one that is)
        let points = many.hits.iter().filter(|h| h.get("group").is_some()).count();
        assert_eq!(points + many.under.len(), drawn);
        assert!(points > drawn / 10, "{points}");
        assert!(
            texts(&many).iter().any(|t| t.starts_with(said)),
            "{:?}",
            texts(&many)
        );
    }
}

#[test]
fn scatter_switches_to_density_cells_above_the_threshold() {
    let below = layout("scatter", &scatter_input(10_000, json!({})), 600.0, 400.0);
    assert!(below.hits.iter().all(|h| h.get("cell").is_none()));
    let above = layout("scatter", &scatter_input(10_001, json!({})), 600.0, 400.0);
    let cells: Vec<&Value> = above.hits.iter().filter(|h| h.get("cell").is_some()).collect();
    assert!(!cells.is_empty());
    let n: u64 = cells.iter().map(|h| h["n"].as_u64().unwrap()).sum();
    // (a point far from the others is a point)
    let alone = above.hits.iter().filter(|h| h.get("group").is_some()).count();
    assert_eq!(n + alone as u64, 10_001, "every point counted in one cell");
    let rows: usize = cells.iter().map(|h| h["rows"].as_array().unwrap().len()).sum();
    assert_eq!(rows as u64, n, "a click on a cell selects every point of it");
    assert!(texts(&above).iter().any(|t| t == "Heat map of 10,001 points"));
    // forced off: points again; a lower threshold: cells
    let off = layout(
        "scatter",
        &scatter_input(2500, json!({"density": "off"})),
        600.0,
        400.0,
    );
    assert!(off.hits.iter().all(|h| h.get("cell").is_none()));
    let low = layout(
        "scatter",
        &scatter_input(500, json!({"densityThreshold": 100})),
        600.0,
        400.0,
    );
    assert!(low.hits.iter().any(|h| h.get("cell").is_some()));
}

#[test]
fn scatter_markers_are_filled_bordered_or_both() {
    let marks = |o: Value| -> Vec<Value> {
        let out = layout("scatter", &scatter_input(20, o), 600.0, 400.0);
        out.hits
            .iter()
            .filter(|h| h.get("group").is_some())
            .map(|h| out.prims[h["prim"].as_u64().unwrap() as usize].json())
            .collect()
    };
    let both = marks(json!({}));
    assert!(
        both.iter()
            .all(|p| p["t"] == "circle" && stroked(p) && num(p, "opacity") > 0.0)
    );
    let border = marks(json!({"markerFill": false}));
    assert!(border.iter().all(|p| stroked(p) && num(p, "opacity") == 0.0));
    let fill = marks(json!({"markerBorder": false}));
    assert!(fill.iter().all(|p| !stroked(p) && num(p, "opacity") > 0.0));
    // neither asked: still filled, never invisible
    let none = marks(json!({"markerFill": false, "markerBorder": false}));
    assert!(none.iter().all(|p| num(p, "opacity") > 0.0));
    // a size field: radii follow it
    let rows: Vec<Value> = (0..5)
        .map(|i| json!([format!("p{i}"), "", i, i, i * i]))
        .collect();
    let out = layout("scatter", &json!({"rows": rows}), 600.0, 400.0);
    let radii: Vec<f64> = out
        .hits
        .iter()
        .map(|h| num(&out.prims[h["prim"].as_u64().unwrap() as usize].json(), "r"))
        .collect();
    assert!(
        radii.iter().any(|r| *r < 4.0) && radii.iter().any(|r| *r > 10.0),
        "{radii:?}"
    );
}

#[test]
fn scatter_trend_quadrants_and_labels() {
    // y = 2x + 1 exactly: R² = 1.00
    let rows: Vec<Value> = (0..10)
        .map(|i| json!([format!("p{i}"), "", i, 2 * i + 1]))
        .collect();
    let o = json!({"trendLine": true, "quadrants": true, "labelTopRight": "Stars", "labelBottomLeft": "Laggards",
                   "labelMode": "top", "labelCount": 3});
    let out = layout("scatter", &json!({"rows": rows, "options": o}), 600.0, 400.0);
    let t = texts(&out);
    assert!(t.iter().any(|s| s == "R² = 1.00"), "{t:?}");
    // each quadrant's label with its share of the points (on y = 2x + 1, half above both means)
    assert!(t.iter().any(|s| s == "Stars · 50%"), "{t:?}");
    assert!(t.iter().any(|s| s == "Laggards · 50%"), "{t:?}");
    assert!(t.iter().any(|s| s == "0%"), "{t:?}");
    // the three highest points by y are named
    for name in ["p9", "p8", "p7"] {
        assert!(t.iter().any(|s| s == name), "{name} in {t:?}");
    }
    assert!(!t.iter().any(|s| s == "p6"), "{t:?}");
    // selected rows: their names only
    let sel = layout(
        "scatter",
        &json!({"rows": rows, "selected": [2, 4, 99, -1, "x"], "options": {"labelMode": "selected"}}),
        600.0,
        400.0,
    );
    let t = texts(&sel);
    assert!(
        t.iter().any(|s| s == "p2") && t.iter().any(|s| s == "p4"),
        "{t:?}"
    );
    assert!(!t.iter().any(|s| s == "p3"), "{t:?}");
    // marginal strips add marks outside the plot
    let plain = layout("scatter", &json!({"rows": rows}), 600.0, 400.0)
        .prims
        .len();
    for kind in ["histogram", "box"] {
        let m = layout(
            "scatter",
            &json!({"rows": rows, "options": {"marginals": kind}}),
            600.0,
            400.0,
        );
        assert!(m.prims.len() > plain, "{kind}");
    }
}

/// Monthly rows from 2024-01: a wave, and a rising plan that crosses it.
fn line_input(months: usize, series: &[&str], options: Value) -> Value {
    let mut rows = Vec::new();
    for s in series {
        for m in 0..months {
            let (y, mo) = (2024 + m / 12, m % 12 + 1);
            let v = 100.0 + 20.0 * ((m as f64) * 0.9).sin();
            rows.push(json!([
                format!("{y}-{mo:02}-01T00:00:00"),
                s,
                v,
                100.0 + m as f64
            ]));
        }
    }
    json!({"rows": rows, "options": options})
}

fn fills(out: &Out, t: &str) -> Vec<String> {
    out.prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == t)
        .filter_map(|p| p["fill"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn line_band_is_coloured_by_which_value_is_above() {
    let out = layout("linearea", &line_input(12, &[""], json!({})), 600.0, 300.0);
    let f = fills(&out, "poly");
    assert!(f.iter().any(|c| c == "#0E9F84"), "{f:?}");
    assert!(f.iter().any(|c| c == "#E23D4F"), "{f:?}");
    let off = layout(
        "linearea",
        &line_input(12, &[""], json!({"band": false})),
        600.0,
        300.0,
    );
    assert!(fills(&off, "poly").is_empty());
}

#[test]
fn line_threshold_area_and_forecast() {
    let t = layout(
        "linearea",
        &line_input(
            12,
            &[""],
            json!({"band": false, "threshold": true, "thresholdValue": 105, "thresholdColor": "#112233"}),
        ),
        600.0,
        300.0,
    );
    assert!(fills(&t, "poly").iter().any(|c| c == "#112233"));
    let a = layout(
        "linearea",
        &line_input(
            12,
            &[""],
            json!({"band": false, "area": true, "areaFill": "#445566"}),
        ),
        600.0,
        300.0,
    );
    assert!(
        fills(&a, "poly").iter().any(|c| c == "#445566"),
        "the area's own fill"
    );
    // a forecast from 2024-07-01: the rest of the line is dashed (short segments as wide as the
    // line, not the 1 px mark at the cutoff)
    let lines = |o: Value| {
        layout("linearea", &line_input(12, &[""], o), 600.0, 300.0)
            .prims
            .iter()
            .map(Prim::json)
            .filter(|p| p["t"] == "line" && num(p, "width") > 1.5)
            .count()
    };
    let plain = lines(json!({"band": false}));
    assert!(lines(json!({"band": false, "forecastFrom": "2024-07-01"})) > plain + 5);
    // nonsense dates draw as no forecast
    assert_eq!(lines(json!({"band": false, "forecastFrom": "not a date"})), plain);
}

#[test]
fn line_end_labels_name_each_series_and_caps_hold() {
    let out = layout(
        "linearea",
        &line_input(6, &["North", "South"], json!({"band": false})),
        600.0,
        300.0,
    );
    let t = texts(&out);
    assert!(
        t.iter().any(|s| s == "North") && t.iter().any(|s| s == "South"),
        "{t:?}"
    );
    let hits = out.hits.iter().filter(|h| h.get("point").is_some()).count();
    assert_eq!(hits, 12, "a target per point");
    // past MAX_HIT_POINTS: one target per line
    let rows: Vec<Value> = (0..2)
        .flat_map(|s| (0..linearea::MAX_POINTS).map(move |i| json!([i, format!("s{s}"), i % 17])))
        .collect();
    let big = layout("linearea", &json!({"rows": rows}), 800.0, 400.0);
    assert!(big.hits.iter().all(|h| h["line"] == true), "one target per line");
    assert_eq!(big.hits.len(), 2);
    // more series than the cap
    let rows: Vec<Value> = (0..40).map(|i| json!([1, format!("s{i}"), i])).collect();
    let capped = layout("linearea", &json!({"rows": rows}), 800.0, 400.0);
    let series: std::collections::HashSet<u64> =
        capped.hits.iter().filter_map(|h| h["series"].as_u64()).collect();
    assert!(series.len() <= linearea::MAX_SERIES);
}

#[test]
fn line_and_scatter_hostile_cells_never_panic() {
    let odd = [
        json!({"rows": [["2024-01-01", "a", "NaN", 1e308], ["2024-01-02", "a", 1e308, -1e308], ["9999-12-31T23:59:59", null, 5, null], ["-271821-04-20", [], {}, 3]]}),
        json!({"rows": [[1e308, 1e308, 1e308, 1e308, 1e308], [-1e308, "x", -1e308, -1e308, -1e308]], "options": {"quadrants": true, "quadrantAt": "value", "quadrantX": 1e300, "trendLine": true, "marginals": "box"}}),
        json!({"rows": [[1, "a", 1, 1, 1], [1, "a", 1, 1, 1]], "options": {"trendLine": true, "marginals": "histogram", "density": "on", "hexSize": 0}}),
        json!({"rows": [["a", "s", 1, 2]], "options": {"forecastFrom": "today", "colorRule": "above", "threshold": true, "labelMode": "all", "lineWidth": "x"}, "today": "x"}),
        json!({"rows": [["2024-01-01", "s", 1, 2]], "options": {"forecastFrom": "2024-01-01", "labelMode": "minmax", "area": true}, "today": 1e300}),
    ];
    for kind in ["scatter", "linearea"] {
        for input in &odd {
            for (w, h) in [
                (0.0, 0.0),
                (30.0, 30.0),
                (600.0, 300.0),
                (1e7, 10.0),
                (f64::NAN, f64::INFINITY),
            ] {
                let out = layout(kind, input, w, h);
                for p in out.prims.iter().map(Prim::json) {
                    for k in ["x", "y", "cx", "cy", "w", "h", "r"] {
                        if let Some(v) = p.get(k).and_then(Value::as_f64) {
                            assert!(v.is_finite(), "{kind} {input}: {p}");
                        }
                    }
                }
            }
        }
    }
}

/// Another visual's selection that highlights one point of a line draws that point as a dot over
/// the muted line (no point was drawn in full colour in Desktop 2.159.1231.0 nor in BIcraft,
/// 2026-11-25); two neighbours still draw a segment, with markers on the marker stays.
#[test]
fn line_highlight_of_a_lone_point_draws_a_dot() {
    let mut input = line_input(6, &[""], json!({"band": false}));
    let hl: Vec<Value> = (0..6)
        .map(|i| if i == 2 { json!(90) } else { Value::Null })
        .collect();
    input["highlights"] = json!(hl);
    let out = layout("linearea", &input, 600.0, 300.0);
    let full: Vec<Value> = out
        .prims
        .iter()
        .map(Prim::json)
        .filter(|p| p["t"] == "circle" && p["opacity"] == 1.0)
        .collect();
    assert_eq!(full.len(), 1, "{full:?}");
    let mut two = input.clone();
    two["highlights"][3] = json!(80);
    let out = layout("linearea", &two, 600.0, 300.0);
    assert!(
        !out.prims
            .iter()
            .map(Prim::json)
            .any(|p| p["t"] == "circle" && p["opacity"] == 1.0)
    );
}

/// G369: a value an option names is found by the model's language, whatever its spelling, and a
/// value the language keeps apart is not taken for it.
#[test]
fn a_value_an_option_names_is_spelled_as_the_rows() {
    for (culture, word, named, other) in [
        ("tr-TR", "ILIK", "ılık", "ilik"),
        ("en-US", "Nord", "NORD", "Nörd"),
        ("fr-FR", "École", "école", "Ecole"),
    ] {
        let same = TextIdentity::for_culture(Some(culture));
        let spelled = |kind: &str, mut input: Value| {
            spell(&mut input, kind, same);
            input
        };
        let rows = json!([[other, word, 1], [word, other, 2]]);
        let org = spelled(
            "org",
            json!({"rows": rows, "options": {"toggled": [named, "gone"]}}),
        );
        assert_eq!(org["options"]["toggled"], json!([word, "gone"]), "{culture}");
        let line = spelled("linearea", json!({"rows": rows, "options": {"emphasize": named}}));
        assert_eq!(line["options"]["emphasize"], json!(word), "{culture}");
        // the node takes the colour of its value, a text named itself its own
        let colors = json!([[named, "#010203"], [other, "#040506"], [7.0, "#070809"]]);
        let sankey = spelled("sankey", json!({"rows": rows, "options": {"nodeColors": colors}}));
        let of = sankey::named_colors(&sankey["options"]);
        assert_eq!(of.get(word).map(String::as_str), Some("#010203"), "{culture}");
        assert_eq!(of.get(other).map(String::as_str), Some("#040506"), "{culture}");
        // a choice no row holds ticks nothing, though ASCII case alone would tell it apart
        let slicer = spelled(
            "slicer",
            json!({"rows": [[word], [other]], "selected": [named, 3]}),
        );
        assert_eq!(slicer["selected"], json!([word, 3]), "{culture}");
    }
    let mut input = json!({"rows": [["ilik"], ["x"]], "selected": ["ILIK"]});
    spell(&mut input, "slicer", TextIdentity::for_culture(Some("tr-TR")));
    let on = |input: &Value| {
        let out = layout("slicer", input, 200.0, 200.0);
        out.hits
            .iter()
            .filter(|h| h.get("state") == Some(&json!(1)))
            .count()
    };
    assert_eq!(on(&input), 0, "two values in Turkish");
}

/// G420: a value that a Sankey's or an organization chart's two columns spell in two ways is one node, by
/// the model's language.
#[test]
fn a_value_two_columns_spell_apart_is_one_node() {
    for (culture, one, two, other) in [
        ("en-US", "Nord", "NORD", "Nörd"),
        ("fr-FR", "École", "ÉCOLE", "Ecole"),
        ("tr-TR", "ILIK", "ılık", "ilik"),
    ] {
        let same = TextIdentity::for_culture(Some(culture));
        let mut input = json!({"rows": [["A", one, 5], [two, "Z", 3], [other, "Z", 2], ["A", "Z", 1, two]]});
        join_spellings(&mut input, "sankey", same);
        let out = layout("sankey", &input, 500.0, 300.0);
        let mut names: Vec<String> = sankey_nodes(&out).into_iter().map(|(n, _)| n).collect();
        names.sort();
        let mut want = vec!["A", one, other, "Z"];
        want.sort_unstable();
        assert_eq!(names, want, "{culture}");
        // all the weight that goes through it: 5 and 1 in, 3 and 1 out
        let through = out
            .hits
            .iter()
            .find(|h| h.get("node").is_some() && h["name"] == one)
            .unwrap();
        assert_eq!(
            (through["inflow"].as_f64(), through["outflow"].as_f64()),
            (Some(6.0), Some(4.0)),
            "{through}"
        );

        let mut input = json!({"rows": [[one, "", "Boss"], ["b", two, "B"], ["c", other, "C"]]});
        join_spellings(&mut input, "org", same);
        assert_eq!(input["rows"][1][1], json!(one), "{culture}");
        assert_eq!(input["rows"][2][1], json!(other), "{culture}");
    }
}

/// A text's left and right ends and its height's middle and half, as the layout measures it.
fn extent(p: &Prim) -> Option<(String, [f64; 4])> {
    let Prim::Text {
        x,
        y,
        text: s,
        size,
        anchor,
        ..
    } = p
    else {
        return None;
    };
    let w = crate::spec::est(s, *size);
    let x0 = match *anchor {
        "end" => x - w,
        "middle" => x - w / 2.0,
        _ => *x,
    };
    Some((s.clone(), [x0, y - size * 0.45, x0 + w, y + size * 0.45]))
}

/// G1087: in a small visual, the note of a density view is under the values of the axis, and the names of a
/// Venn's rows do not touch, nor is the number of sets left out without its separators.
#[test]
fn small_scatters_and_venns_write_nothing_over_something_else() {
    let apart = |a: &[f64; 4], b: &[f64; 4]| a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1];
    for (w, h) in [(240.0, 160.0), (300.0, 200.0), (200.0, 150.0)] {
        let out = layout("scatter", &scatter_input(9_000, json!({})), w, h);
        let all: Vec<_> = out.prims.iter().filter_map(extent).collect();
        for (note, at) in all.iter().filter(|(s, _)| s.contains("points")) {
            for (s, other) in all.iter().filter(|(s, _)| s != note) {
                assert!(apart(at, other), "{w}x{h}: `{note}` over `{s}`");
            }
        }
        let rows: Vec<Value> = (0..3_000)
            .map(|i| json!([format!("i{i}"), format!("Set {i}")]))
            .collect();
        let out = layout("venn", &json!({"rows": rows}), w, h);
        let all: Vec<_> = out.prims.iter().filter_map(extent).collect();
        let names: Vec<_> = all
            .iter()
            .filter(|(s, _)| s.starts_with("Set") || s.starts_with("Se"))
            .collect();
        assert!(!names.is_empty(), "{w}x{h}: {all:?}");
        for (i, (a, at)) in names.iter().enumerate() {
            for (b, other) in names.iter().skip(i + 1) {
                assert!(apart(at, other), "{w}x{h}: `{a}` over `{b}`");
            }
        }
        assert!(
            texts(&out).iter().any(|t| t.contains("2,992 more sets")),
            "{:?}",
            texts(&out)
        );
    }
}

/// A matrix with room for one row under its headers shows its first row, not its total alone, and the reader
/// scrolls to the total (G1016).
#[test]
fn a_low_matrix_shows_its_rows_before_its_total() {
    let mut body: Vec<Value> = (0..6)
        .map(|i| json!({"depth": 0, "label": format!("Row {i}"), "state": "", "total": false, "cells": [i]}))
        .collect();
    body.push(json!({"depth": 0, "label": "Total", "state": "", "total": true, "cells": [15]}));
    let at = |first: usize, h: f64| {
        let input = json!({"body": body, "cols": [{"path": ["2024"], "ids": [0], "v": 0}], "names": ["Sales"],
                           "formats": ["#,0"], "rowName": "Item", "first": first});
        texts(&layout("matrix", &input, 300.0, h))
    };
    let one = (30..200)
        .map(|h| at(0, f64::from(h)))
        .find(|t| t.iter().any(|x| x.starts_with("Row") || x == "Total"))
        .unwrap();
    assert!(one.contains(&"Row 0".to_string()), "{one:?}");
    let h = (30..200)
        .map(f64::from)
        .find(|h| at(0, *h).contains(&"Row 0".to_string()))
        .unwrap();
    assert!(at(6, h).contains(&"Total".to_string()), "{:?}", at(6, h));
    // with room for more, the total stays in place under them
    let high = at(0, 200.0);
    assert!(
        high.contains(&"Row 0".to_string()) && high.contains(&"Total".to_string()),
        "{high:?}"
    );
}

/// The rows a Venn diagram cannot place, without an item or without a set, are counted (G534).
#[test]
fn a_venn_says_how_many_rows_have_no_item_or_no_set() {
    let notes = |rows: Value| layout("venn", &json!({"rows": rows}), 400.0, 300.0).cuts.note();
    let whole = json!([["1", "A"], ["2", "A"], ["2", "B"]]);
    assert_eq!(notes(whole), None);
    let blank = json!([
        ["1", "A"],
        ["2", "A"],
        ["2", "B"],
        [null, "A"],
        ["3", null],
        ["", "B"]
    ]);
    assert_eq!(
        notes(blank).as_deref(),
        Some("Rows left out, blank item or set: 3")
    );
}

/// A legend's title gives way to its entries where both have no room (G151).
#[test]
fn a_legend_without_room_for_its_title_keeps_its_entries() {
    let long = "The regions of the north, of the south and of the islands, by the store that sold";
    let named = |w: f64| {
        let input = json!({"rows": [["N", "Red", 3], ["N", "Blue", 2], ["S", "Red", 1]],
            "options": {"legendPosition": "Top", "legendTitleShow": true, "legendTitle": long}});
        texts(&layout("mekko", &input, w, 260.0))
    };
    let narrow = named(200.0);
    assert!(narrow.iter().any(|t| t == "Red"), "{narrow:?}");
    let wide = named(1200.0);
    assert!(
        wide.iter().any(|t| t == "Red") && wide.iter().any(|t| t.starts_with("The regions")),
        "{wide:?}"
    );
}

/// A card's value takes the colour a measure gives its row, else the one set, else its text's (G151); its name and
/// the other cards keep theirs, in the ranking too.
#[test]
fn a_cards_value_takes_its_own_colour() {
    for rank in [false, true] {
        let ink = |fills: Value, options: Value| -> Vec<(String, String)> {
            let mut options = options;
            options["rankShow"] = json!(rank);
            let input = json!({"rows": [["North", 10], ["South", 20]], "categoryName": "Region", "names": ["Sales"],
                               "formats": ["", "#,0"], "fills": fills, "options": options});
            let l = prims("card", input, 420.0, 260.0);
            ["10", "20", "North", "South"]
                .iter()
                .map(|t| {
                    let p = l.iter().find(|p| p["text"] == *t);
                    let p = p.unwrap_or_else(|| panic!("no {t}, ranking {rank}: {l:?}"));
                    (t.to_string(), p["fill"].as_str().unwrap().to_string())
                })
                .collect()
        };
        let plain = ink(Value::Null, json!({}));
        let set = ink(Value::Null, json!({"valueColor": "#AA0000"}));
        assert_eq!((set[0].1.as_str(), set[1].1.as_str()), ("#AA0000", "#AA0000"));
        assert_eq!(set[2..], plain[2..]);
        let rule = ink(
            json!({"cards.valueColor": ["#00AA00", null]}),
            json!({"valueColor": "#AA0000"}),
        );
        assert_eq!((rule[0].1.as_str(), rule[1].1.as_str()), ("#00AA00", "#AA0000"));
    }
}

/// A legend in a column, or on several lines in its zone, that has no room for all its entries is scrolled: from one
/// position or another each entry is in view, what is not is counted, and a column's title stays (G1273, G315).
#[test]
fn a_legend_on_several_lines_scrolls_to_every_entry() {
    let rows: Vec<Value> = (0..20)
        .map(|i| json!(["All", format!("Kind {i:02}"), 1]))
        .collect();
    let zone = |z: Value| json!({"colors": [], "identity": {"legendZone": z}});
    for (what, place, theme, titled) in [
        ("a column", "Right", json!({}), true),
        ("a column at the left", "Left", json!({}), true),
        (
            "a zone in a column",
            "Top",
            zone(json!({"side": "right", "size": 30})),
            true,
        ),
        (
            "a zone in lines",
            "Top",
            zone(json!({"side": "top", "size": 20})),
            false,
        ),
    ] {
        let at = |first: usize| {
            let input = json!({"rows": rows, "theme": theme, "legendFirst": first,
                "options": {"legendPosition": place, "legendTitleShow": true, "legendTitle": "Kinds", "showLabels": false}});
            layout("mekko", &input, 640.0, 240.0)
        };
        let view = at(0).legend.unwrap_or_else(|| panic!("{what}: no view"));
        assert!(view.down && view.last > 0, "{what}: {view:?}");
        let mut seen = std::collections::BTreeSet::new();
        for first in 0..=view.last + 3 {
            let out = at(first);
            let v = out.legend.clone().unwrap();
            assert_eq!((v.first, v.last), (first.min(view.last), view.last), "{what}");
            let texts = texts(&out);
            let shown: Vec<&String> = texts.iter().filter(|t| t.starts_with("Kind ")).collect();
            let rest = format!("+{}", 20 - shown.len());
            assert!(texts.contains(&rest), "{what}, {first}: {texts:?}");
            assert_eq!(v.rest.len(), 20 - shown.len(), "{what}, {first}");
            assert!(
                texts.contains(&"Kinds".to_string()) == (titled || first == 0),
                "{what}, {first}"
            );
            assert!(
                v.bar[1] >= 0.0
                    && v.bar[1] + v.bar[3] <= 240.0
                    && v.thumb[0] >= 0.0
                    && v.thumb[0] + v.thumb[1] <= v.bar[3] + 0.02,
                "{what}, {first}: {v:?}"
            );
            seen.extend(shown.into_iter().cloned());
        }
        assert_eq!(seen.len(), 20, "{what}: {seen:?}");
    }
}

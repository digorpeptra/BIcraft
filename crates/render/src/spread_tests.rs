//! What the shapes of the box plot, the year as stripes and the corrections of the bullet, the
//! dumbbell, the Venn diagram, the calendar and the histogram must show, read off their primitives
//! (docs/formats/bicraft-visuals.md, docs/formats/chart-pack.md). The engine's golden tests hold
//! the TypeScript to the same drawings.

use serde_json::{Value, json};

use crate::bvis::{Data, layout_units};
use crate::chart_pack::layout;
use crate::look::contrast;

const DAY: [&str; 2] = ["#315DB5", "#FFFFFF"];
const NIGHT: [&str; 2] = ["#8BBAFF", "#1F2430"];

fn theme([c, bg]: [&str; 2]) -> Value {
    json!({"colors": [c, "#B45309", "#117568", "#774DB2"], "background": bg})
}

fn chart(kind: &str, cols: Value, opts: Value, w: f64, h: f64) -> (Vec<Value>, crate::bvis::Units) {
    let d = Data::from_json(&json!({"columns": cols}));
    let (p, u) = layout_units(kind, &d, &opts, w, h).unwrap();
    (p.iter().map(crate::spec::Prim::json).collect(), u)
}

fn num(p: &Value, k: &str) -> f64 {
    p[k].as_f64().unwrap_or_else(|| panic!("{k} of {p}"))
}

fn of<'a>(p: &'a [Value], t: &str) -> Vec<&'a Value> {
    p.iter().filter(|q| q["t"] == t).collect()
}

fn text<'a>(p: &'a [Value], s: &str) -> &'a Value {
    let mut l = p.iter().filter(|q| q["text"] == s);
    l.next().unwrap_or_else(|| panic!("no `{s}`"))
}

/// `n` values a category, spread around a middle of its own.
fn spread(n: usize) -> Value {
    let (mut c, mut s, mut v) = (Vec::new(), Vec::new(), Vec::new());
    for (k, (name, mid)) in [("Lyon", 20), ("Porto", 60), ("Turin", 100)]
        .into_iter()
        .enumerate()
    {
        for i in 0..n {
            c.push(name);
            s.push(format!("{k}-{i}"));
            v.push(mid + (i * 37 % 31) as i64 - 15);
        }
    }
    json!([{"role": "category", "values": c}, {"role": "sample", "values": s}, {"role": "value", "values": v}])
}

/// A range has its two ends in figures, each in one column, its dot between its ends, and a colour
/// that goes with its place on the one scale.
#[test]
fn ranges_write_both_ends_and_share_one_scale() {
    let opts = json!({"box": {"shape": "ranges"}, "$theme": theme(DAY)});
    let (p, u) = chart("box_plot", spread(31), opts, 480.0, 320.0);
    assert_eq!(u.units.len(), 3);
    let (lows, highs) = (["5", "45", "85"], ["35", "75", "115"]);
    for column in [lows, highs] {
        let x: Vec<f64> = column.iter().map(|s| num(text(&p, s), "x")).collect();
        assert!(x.windows(2).all(|w| w[0] == w[1]), "{x:?}");
    }
    assert!(num(text(&p, "5"), "x") < num(text(&p, "35"), "x"));
    // the unit's first mark is its whole bar, its last circle the dot
    let mut dark = 21.0;
    let mut end = 0.0;
    for k in 0..3 {
        let marks: Vec<&Value> = u.hits.iter().filter(|h| h.0 == k).map(|h| &p[h.1]).collect();
        let bar = marks[0];
        let dot = marks.iter().rfind(|m| m["t"] == "circle").unwrap();
        let (a, b) = (num(bar, "x"), num(bar, "x") + num(bar, "w"));
        assert!(num(dot, "cx") > a && num(dot, "cx") < b, "{dot} in {bar}");
        assert!(a > end, "the ranges do not meet: each starts past the one before");
        end = b;
        // against white, the lower values are the lighter ones
        let c = contrast(bar["fill"].as_str().unwrap(), "#000000");
        assert!(c < dark, "{c} < {dark}");
        dark = c;
    }
}

/// Every value has its point; past the cap a sample does, its extremes among them, and the visual
/// says so.
#[test]
fn each_value_has_a_point_or_the_visual_says_that_it_is_a_sample() {
    let points = |n: usize| {
        let opts = json!({"box": {"shape": "values"}, "$theme": theme(DAY)});
        let (p, u) = chart("box_plot", spread(n), opts, 480.0, 320.0);
        let hit = |i: usize| u.hits.iter().any(|h| h.1 == i);
        let n = (p.iter().enumerate()).filter(|(i, q)| q["t"] == "circle" && hit(*i));
        let x: Vec<f64> = n.map(|(_, q)| num(q, "cx")).collect();
        let said = p.iter().any(|q| {
            q["text"]
                .as_str()
                .is_some_and(|s| s.contains("a sample is drawn"))
        });
        (x, said)
    };
    let (few, said) = points(31);
    assert_eq!((few.len(), said), (93, false));
    let (many, said) = points(5000);
    assert!(
        many.len() < 5000 && many.len() > 500 && said,
        "{} {said}",
        many.len()
    );
    let ends = |x: &[f64]| {
        (
            x.iter().copied().fold(1e9, f64::min),
            x.iter().copied().fold(0.0, f64::max),
        )
    };
    assert_eq!(ends(&few), ends(&many));
}

/// The new shapes hold in any place and with any data: nothing leaves the visual, no number is
/// lost to an overflow.
#[test]
fn the_shapes_hold_with_little_room_and_odd_data() {
    let one = json!([{"role": "sample", "values": ["a"]}, {"role": "value", "values": [7]}]);
    let odd = json!([
        {"role": "category", "values": ["A very long name of a town by the sea, and more", "b", null, "b", "c"]},
        {"role": "sample", "values": ["a", "b", "c", "d", "e"]},
        {"role": "value", "values": [-3e300, 2e300, null, 0, "x"]},
    ]);
    for shape in ["ranges", "values"] {
        for data in [one.clone(), odd.clone(), spread(200)] {
            for (w, h) in [
                (480.0, 320.0),
                (200.0, 120.0),
                (120.0, 80.0),
                (30.0, 30.0),
                (900.0, 60.0),
            ] {
                let opts = json!({"box": {"shape": shape, "center": "mean"}});
                let (p, _) = chart("box_plot", data.clone(), opts, w, h);
                for q in &p {
                    for (k, lim) in [("x", w), ("cx", w), ("x1", w), ("y", h), ("cy", h), ("y2", h)] {
                        if let Some(v) = q.get(k) {
                            let v = v.as_f64().unwrap_or(f64::NAN);
                            assert!((-1.0..=lim + 1.0).contains(&v), "{shape} {w}x{h}: {q}");
                        }
                    }
                }
            }
        }
    }
}

/// The lightest end of a range still stands out on the page (3:1), by day and by night.
#[test]
fn a_ranges_colours_stand_out() {
    for t in [DAY, NIGHT, ["#F2C94C", "#FFFFFF"], ["#12355B", "#1F1F1F"]] {
        let opts = json!({"box": {"shape": "ranges"}, "style": {"card": false}, "$theme": theme(t)});
        let (p, u) = chart("box_plot", spread(31), opts, 480.0, 320.0);
        // what the boxes' own colour reaches, when it is under 3:1
        let least = contrast(t[0], t[1]).min(3.0) - 0.01;
        for (_, i) in &u.hits {
            if p[*i]["t"] == "rect" {
                let c = p[*i]["fill"].as_str().unwrap();
                assert!(contrast(c, t[1]) >= least, "{c} on {}", t[1]);
            }
        }
    }
}

/// A year of days from its first one, `skip` leaving some out.
fn year(y: i64, skip: impl Fn(usize) -> bool) -> Vec<Value> {
    let first = crate::spec::days_from_civil(y, 1, 1);
    (0..365)
        .filter(|i| !skip(*i))
        .map(|i| {
            let (y, m, d) = crate::spec::civil_from_days(first + i as i64);
            json!([format!("{y:04}-{m:02}-{d:02}"), i])
        })
        .collect()
}

/// A stroke per day with a value over the whole band; the days without one leave a dash that no
/// stroke looks like; the highest value is the bright one on a dark page.
#[test]
fn stripes_give_each_day_a_stroke_and_a_missing_one_a_dash() {
    for (t, high_is_light) in [(DAY, false), (NIGHT, true)] {
        let rows = year(2025, |i| (100..110).contains(&i));
        let n = rows.len();
        let input = json!({"rows": rows, "options": {"stripes": true}, "theme": theme(t)});
        let out = layout("calendar", &input, 480.0, 320.0);
        assert_eq!(out.hits.len(), n);
        let p: Vec<Value> = out.prims.iter().map(crate::spec::Prim::json).collect();
        let stroke = |k: usize| &p[out.hits[k]["prim"].as_u64().unwrap() as usize];
        let (low, high) = (stroke(0), stroke(n - 1));
        assert!(num(low, "h") > 320.0 / 2.0, "{low}");
        let light = |q: &Value| contrast(q["fill"].as_str().unwrap(), "#000000");
        assert_eq!(light(high) > light(low), high_is_light);
        // the ten days missing: one dash, between the strokes around it, far lower than they are
        let dash: Vec<&Value> = p.iter().filter(|q| q["t"] == "rect" && q["h"] == 2.0).collect();
        let (before, after) = (stroke(99), stroke(100));
        let gap = dash
            .iter()
            .find(|d| num(d, "x") >= num(before, "x") && num(d, "x") < num(after, "x"));
        let gap = gap.expect("a dash where the days are missing");
        assert!((num(gap, "x") + num(gap, "w") - num(after, "x")).abs() < 0.1);
        text(&p, "Day without data");
    }
}

/// A year alone takes the height there is, on several rows where that makes its days much larger,
/// with its scale just under them; every day stays, and Minimal takes the theme's colour.
#[test]
fn a_year_alone_uses_its_height() {
    for preset in ["modern", "minimal"] {
        let input =
            json!({"rows": year(2025, |_| false), "options": {"stylePreset": preset}, "theme": theme(DAY)});
        let out = layout("calendar", &input, 450.0, 255.0);
        assert_eq!(out.hits.len(), 365);
        let p: Vec<Value> = out.prims.iter().map(crate::spec::Prim::json).collect();
        let day = |k: usize| &p[out.hits[k]["prim"].as_u64().unwrap() as usize];
        let foot = (0..365)
            .map(|k| num(day(k), "y") + num(day(k), "h"))
            .fold(0.0, f64::max);
        assert!(foot > 255.0 * 0.75, "{preset}: the days end at {foot}");
        let scale = num(text(&p, "364"), "y");
        assert!(
            scale > foot && scale < foot + 32.0,
            "{preset}: the scale at {scale}, the days end at {foot}"
        );
        assert_eq!(day(364)["fill"], DAY[0], "{preset}");
    }
    // a wide place keeps the year on one row
    let input = json!({"rows": year(2025, |_| false)});
    let out = layout("calendar", &input, 900.0, 180.0);
    let y = |k: usize| {
        num(
            &out.prims[out.hits[k]["prim"].as_u64().unwrap() as usize].json(),
            "y",
        )
    };
    // (two Wednesdays, in January and in December)
    assert_eq!(y(0), y(364));
}

/// The bullets' values stand in one column past the bands, whatever their targets.
#[test]
fn bullet_values_stand_in_one_column() {
    let cols = json!([
        {"role": "category", "values": ["a", "b", "c"]},
        {"role": "value", "values": [141, 94, -30]},
        {"role": "target", "values": [130, 110, 100]},
    ]);
    for preset in ["modern", "bold"] {
        let opts = json!({"labels": {"show": true}, "style": {"preset": preset}});
        let (p, u) = chart("bullet", cols.clone(), opts, 450.0, 255.0);
        let x: Vec<f64> = ["141", "94", "-30"]
            .iter()
            .map(|s| num(text(&p, s), "x"))
            .collect();
        assert!(x.windows(2).all(|w| w[0] == w[1]), "{x:?}");
        let widest = 3.0 * num(text(&p, "141"), "size") * 0.55;
        for (_, i) in &u.hits {
            if p[*i]["t"] == "rect" && p[*i].get("role").is_none() {
                assert!(num(&p[*i], "x") + num(&p[*i], "w") <= x[0] - widest, "{}", p[*i]);
            }
        }
    }
}

/// Two dots of a row never touch, and where the values are too near for two dots both are seen.
#[test]
fn dumbbell_dots_do_not_hide_each_other() {
    let cols = json!([
        {"role": "category", "values": ["far", "near", "nearer", "same"]},
        {"role": "start", "values": [55, 64, 60, 70]},
        {"role": "end", "values": [81, 66, 60.2, 70]},
    ]);
    let (p, u) = chart("dumbbell", cols, json!({}), 450.0, 255.0);
    for k in 0..4 {
        let dots: Vec<&Value> = (u.hits.iter().filter(|h| h.0 == k))
            .map(|h| &p[h.1])
            .filter(|q| q["t"] == "circle")
            .collect();
        let (a, b) = (dots[0], dots[1]);
        let (ra, rb) = (num(a, "r"), num(b, "r"));
        let apart = (num(a, "cx") - num(b, "cx")).abs();
        assert!(
            apart > ra + rb || rb <= ra / 2.0 + 0.01,
            "row {k}: {apart} {ra} {rb}"
        );
    }
}

/// The sets take the height the legend leaves free beside it, without going under its names, and
/// each figure keeps away from every edge.
#[test]
fn venn_sets_are_large_and_their_figures_clear_of_the_edges() {
    let mut rows = Vec::new();
    for i in 0..70 {
        for (j, s) in ["Shop", "Website", "App"].iter().enumerate() {
            if ((i % 7) + 1) & (1 << j) != 0 {
                rows.push(json!([format!("i{i}"), s]));
            }
        }
    }
    for preset in ["modern", "bold"] {
        let input = json!({"rows": rows, "options": {"stylePreset": preset}});
        let out = layout("venn", &input, 450.0, 255.0);
        let p: Vec<Value> = out.prims.iter().map(crate::spec::Prim::json).collect();
        let sets = of(&p, "circle");
        let top = sets
            .iter()
            .map(|c| num(c, "cy") - num(c, "r"))
            .fold(1e9, f64::min);
        assert!(top < 14.0, "the circles start at {top}");
        let away = |x: f64, y: f64, c: &Value| {
            let d = ((num(c, "cx") - x).powi(2) + (num(c, "cy") - y).powi(2)).sqrt();
            (d - num(c, "r")).abs()
        };
        for name in ["Shop", "Website", "App"] {
            let t = text(&p, name);
            let end = num(t, "x") + name.len() as f64 * num(t, "size") * 0.55;
            for c in &sets {
                let d = ((num(c, "cx") - end).powi(2) + (num(c, "cy") - num(t, "y")).powi(2)).sqrt();
                assert!(d > num(c, "r"), "`{name}` under a circle");
            }
        }
        let figures: Vec<&Value> = p.iter().filter(|q| q["text"] == "10").collect();
        assert_eq!(figures.len(), 7);
        for f in figures {
            for c in &sets {
                // half a figure on its chip, and some pixels more
                let a = away(num(f, "x"), num(f, "y"), c);
                assert!(a > 18.0, "{preset}: a figure {a} px from an edge");
            }
        }
    }
}

/// On a dark page the box's median and the histogram's curve are lighter than what they cross, and
/// the curve has an edge that parts it from the bars.
#[test]
fn lines_over_marks_are_seen_at_night() {
    let (p, _) = chart(
        "box_plot",
        spread(31),
        json!({"$theme": theme(NIGHT)}),
        450.0,
        255.0,
    );
    let boxed = p
        .iter()
        .find(|q| q["stroke"] == NIGHT[0] && q["t"] == "rect")
        .unwrap();
    let mid = |q: &&Value| q["t"] == "line" && q["width"] == 2.5 && num(q, "x1") >= num(boxed, "x") - 0.1;
    let median = p.iter().find(mid).unwrap()["stroke"].as_str().unwrap();
    assert!(
        contrast(median, NIGHT[1]) > contrast(NIGHT[0], NIGHT[1]),
        "{median}"
    );
    let values: Vec<i64> = (0..90).map(|i| (i * 37 % 31) + (i * 17 % 13)).collect();
    let opts = json!({"bins": {"curve": true}, "$theme": theme(NIGHT)});
    let (p, _) = chart(
        "histogram",
        json!([{"role": "values", "values": values}]),
        opts,
        450.0,
        255.0,
    );
    let lines = of(&p, "path");
    let (edge, curve) = (lines[0], lines[1]);
    assert!(num(edge, "width") > num(curve, "width"));
    let c = |q: &Value| q["stroke"].as_str().unwrap().to_string();
    assert!(contrast(&c(edge), NIGHT[0]) > 4.5 && contrast(&c(edge), &c(curve)) > 4.5);
}

/// A histogram as wide as a quarter of a page has marks enough on its axis to read its bins by.
#[test]
fn a_histograms_axis_has_more_than_two_marks() {
    let values: Vec<f64> = (0..90).map(|i| 1.0 + f64::from(i * 37 % 126) / 10.0).collect();
    let cols = json!([{"role": "values", "values": values}]);
    let (p, _) = chart("histogram", cols, json!({"bins": {"count": 14}}), 450.0, 255.0);
    let marks = p
        .iter()
        .filter(|q| q["t"] == "text" && q["anchor"] == "middle")
        .count();
    assert!(marks >= 5, "{marks}");
}

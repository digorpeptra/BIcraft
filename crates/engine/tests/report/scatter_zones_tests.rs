//! Zones coloured by thresholds in BIcraft Scatter+, and between two values or dates in BIcraft Line /
//! Area+ (G1301, docs/formats/chart-pack.md "Threshold
//! zones"): the golden cases of both drawers, and what holds on random points.

use bicraft_render::{chart_pack, look};
use serde_json::{Value, json};

use crate::chart_pack_tests::{same, scatter_rows, ts_layouts};

type Case = (&'static str, &'static str, Value, f64, f64);

const NAMES: [&str; 5] = ["Product", "Segment", "Price", "Margin", "Units"];

fn input(options: Value) -> Value {
    json!({"rows": scatter_rows(40), "names": NAMES, "options": options})
}

fn with(mut v: Value, more: Value) -> Value {
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// Bands of Y at 0 and 40, three names.
fn bands() -> Value {
    json!({"zones": true, "yAt1": "value", "yValue1": 0, "yAt2": "value", "yValue2": 40,
           "zoneName1": "Losing", "zoneName2": "Fair", "zoneName3": "Strong"})
}

pub(crate) fn cases() -> Vec<Case> {
    let grid = json!({"zones": true, "xAt1": "percentile", "xValue1": 25, "xAt2": "percentile", "xValue2": 75,
                      "yAt1": "median", "yAt2": "average", "xLowGood": true});
    let limit = |v: f64| (0..40).map(|_| json!(v)).collect::<Vec<_>>();
    let varied: Vec<Value> = (0..40).map(|i| json!(i)).collect();
    let more = |a: &Value, b: Value| with(a.clone(), b);
    let night = json!({"colors": [], "background": "#1B1A19"});
    vec![
        ("zones_bands", "scatter", input(bands()), 520.0, 340.0),
        (
            "zones_grid_legend",
            "scatter",
            input(more(
                &grid,
                json!({"zoneNames": "legend", "zoneName9": "Best of all", "zoneCount": "count"}),
            )),
            520.0,
            400.0,
        ),
        (
            "zones_points_night_fr",
            "scatter",
            with(
                input(more(
                    &bands(),
                    json!({"zonePoints": true, "zoneOpacity": 45, "zoneLine": "#ffffff"}),
                )),
                json!({"lang": "fr", "theme": night}),
            ),
            520.0,
            340.0,
        ),
        // the quadrants are a threshold on each axis, and keep their names
        (
            "zones_of_quadrants",
            "scatter",
            input(
                json!({"zones": true, "quadrants": true, "labelTopRight": "Stars", "labelBottomLeft": "Laggards",
                         "zoneName2": "Volume", "zoneColors": "one"}),
            ),
            520.0,
            340.0,
        ),
        // thresholds out of order, two equal, one past the axis; a measure's, and one that changes
        (
            "zones_measures",
            "scatter",
            with(
                input(
                    json!({"zones": true, "yAt1": "value", "yValue1": 40, "yAt3": "value", "yValue3": 40,
                             "yAt4": "value", "yValue4": 900, "yEnd": 100, "yStart": -20, "zoneColors": "tone",
                             "zoneColor": "#1C8FCC", "zoneColor2": "#c00000", "zoneOpacity2": 60}),
                ),
                json!({"limits": {"x": [limit(60.0), varied], "y": [limit(10.0)]}}),
            ),
            520.0,
            340.0,
        ),
        (
            "zones_density_histograms",
            "scatter",
            with(
                input(more(
                    &bands(),
                    json!({"density": "on", "marginals": "histogram", "trendLine": true}),
                )),
                json!({"rows": scatter_rows(600)}),
            ),
            520.0,
            360.0,
        ),
        (
            "zones_rtl_no_edges",
            "scatter",
            input(more(
                &grid,
                json!({"styleDirection": "rtl", "markerBorder": false, "zoneCount": "none",
                                     "zoneNames": "none", "legendPosition": "Left"}),
            )),
            520.0,
            340.0,
        ),
        ("zones_small", "scatter", input(bands()), 120.0, 80.0),
        (
            "zones_many_names",
            "scatter",
            input(json!({"zones": true, "zoneNames": "legend",
                         "xAt1": "value", "xValue1": 10, "xAt2": "value", "xValue2": 30, "xAt3": "value", "xValue3": 50,
                         "xAt4": "value", "xValue4": 70, "yAt1": "value", "yValue1": -10, "yAt2": "value", "yValue2": 10,
                         "yAt3": "value", "yValue3": 30, "yAt4": "value", "yValue4": 50,
                         "zoneName1": "A first zone with a rather long name to be cut in the end"})),
            420.0,
            280.0,
        ),
        // the names in a column after the groups', in rows at the foot, scrolled, and told by measures
        (
            "zones_column_left",
            "scatter",
            input(more(
                &grid,
                json!({"zoneNames": "legend", "legendPosition": "Left", "legendTitleShow": true,
                       "zoneName1": "A first zone with a long name"}),
            )),
            520.0,
            340.0,
        ),
        (
            "zones_rows_at_the_foot_rtl",
            "scatter",
            input(more(
                &bands(),
                json!({"zoneNames": "legend", "legendPosition": "Bottom", "styleDirection": "rtl"}),
            )),
            520.0,
            340.0,
        ),
        (
            "zones_scrolled",
            "scatter",
            with(
                input(json!({"zones": true, "zoneNames": "legend", "showLegend": false,
                             "xAt1": "value", "xValue1": 10, "xAt2": "value", "xValue2": 30, "xAt3": "value", "xValue3": 50,
                             "yAt1": "value", "yValue1": -10, "yAt2": "value", "yValue2": 10, "yAt3": "value", "yValue3": 30})),
                json!({"legendFirst": 5}),
            ),
            360.0,
            240.0,
        ),
        (
            "zones_told",
            "scatter",
            with(
                input(more(
                    &bands(),
                    json!({"zoneNames": "legend", "legendPosition": "Right"}),
                )),
                json!({"limits": {"x": [], "y": [], "names": [(0..40).map(|_| json!("Under the goal")).collect::<Vec<_>>()],
                                  "colors": [(0..40).map(|i| json!(format!("#0000{i:02}"))).collect::<Vec<_>>()]}}),
            ),
            520.0,
            340.0,
        ),
        // the Line / Area+: between two values, between two dates, with an open end, and two that say nothing
        (
            "zones_line_values",
            "linearea",
            line(
                json!({"zoneOn1": "values", "zoneFrom1": "60", "zoneName1": "Goal", "zoneOn2": "values", "zoneFrom2": "40",
                        "zoneTo2": "20,5", "zoneName2": "Watch", "zoneOn3": "values", "zoneTo3": "many"}),
            ),
            520.0,
            320.0,
        ),
        (
            "zones_line_dates_night_fr",
            "linearea",
            with(
                line(
                    json!({"zoneOn1": "axis", "zoneFrom1": "2024-03-01", "zoneTo1": "2024-06-01", "zoneName1": "Travaux",
                            "zoneOn2": "axis", "zoneFrom2": "2024-10-01", "zoneName2": "Nouvelle offre", "zoneColor2": "#7030A0",
                            "zoneOpacity2": 40, "zoneOn3": "axis", "zoneFrom3": "2031-01-01", "area": true,
                            "zoneOn4": "values", "zoneTo4": "25"}),
                ),
                json!({"lang": "fr", "theme": night}),
            ),
            520.0,
            320.0,
        ),
        (
            "zones_line_categories_rtl",
            "linearea",
            json!({"rows": [["a", null, 3], ["b", null, 5], ["c", null, 4], ["d", null, 7]],
                   "options": {"styleDirection": "rtl", "zoneOn1": "axis", "zoneFrom1": "B", "zoneTo1": "c", "zoneName1": "Trial"}}),
            300.0,
            200.0,
        ),
    ]
}

/// Two series over twelve months of 2024, the second under the first.
fn line(options: Value) -> Value {
    let rows: Vec<Value> = (1..=12)
        .flat_map(|m| {
            let date = format!("2024-{m:02}-01");
            let v = f64::from(30 + m * 3 + (m * 7) % 11);
            [json!([date, "Shops", v]), json!([date, "Online", v * 0.6])]
        })
        .collect();
    json!({"rows": rows, "formats": ["yyyy-mm-dd", "", "0"], "names": ["Month", "Channel", "Sales"], "options": options})
}

/// Whole numbers from 0 to `n` - 1, always the same.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// Points on a small lattice, so that many stand on a threshold, under random settings.
fn random(dice: &mut Dice) -> Value {
    let n = 1 + dice.next(120);
    let rows: Vec<Value> = (0..n)
        .map(|i| {
            let y = if dice.next(12) == 0 {
                Value::Null
            } else {
                json!(dice.next(11) as f64 - 5.0)
            };
            json!([
                format!("p{i}"),
                dice.next(3).to_string(),
                dice.next(11),
                y,
                dice.next(9)
            ])
        })
        .collect();
    let mut o = json!({"zones": true, "zoneNames": *pick::<&str>(dice, &["inside", "legend"]),
        "zoneCount": *pick::<&str>(dice, &["share", "count", "none"]), "zoneColors": *pick::<&str>(dice, &["scale", "tone", "one"]),
        "zonePoints": dice.next(2) == 0, "markerBorder": dice.next(3) > 0, "zoneOpacity": dice.next(101),
        "density": *pick::<&str>(dice, &["off", "off", "on"]), "xLowGood": dice.next(2) == 0,
        "legendPosition": *pick::<&str>(dice, &["Top", "Bottom", "Left", "Right"])});
    for axis in ["x", "y"] {
        for i in 1..=4 {
            let kind = *pick::<&str>(
                dice,
                &["none", "none", "value", "average", "median", "percentile"],
            );
            o[format!("{axis}At{i}")] = json!(kind);
            let v = if kind == "percentile" {
                dice.next(101) as f64
            } else {
                dice.next(13) as f64 - 5.0
            };
            o[format!("{axis}Value{i}")] = json!(v);
        }
    }
    o["xAt1"] = json!("value");
    json!({"rows": rows, "names": NAMES, "options": o, "legendFirst": dice.next(4)})
}

fn pick<'a, T>(dice: &mut Dice, l: &'a [T]) -> &'a T {
    &l[dice.next(l.len() as u64) as usize]
}

/// The zones' names among the hits of a drawing.
fn names_of(out: &Value) -> Vec<&Value> {
    let hits = out["hits"].as_array().unwrap().iter();
    hits.filter(|h| h["more"].is_array()).collect()
}

/// On random points, many of them on a threshold: every point is in one zone and the zones count them all, a
/// point on a threshold with those after it, the fills cover the plot once, and both drawers agree.
#[test]
fn zones_share_out_every_point_in_both_drawers() {
    let mut dice = Dice(7);
    let mut all = Vec::new();
    for case in 0..60 {
        let input = random(&mut dice);
        let (w, h) = (900.0, 700.0);
        let out = chart_pack::layout("scatter", &input, w, h).json();
        let o = &input["options"];
        let points: Vec<(usize, f64, f64)> = input["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((i, r[2].as_f64()?, r[3].as_f64()?)))
            .collect();
        if points.is_empty() {
            continue;
        }
        let names = names_of(&out);
        let mut rows: Vec<u64> = names
            .iter()
            .flat_map(|h| h["rows"].as_array().unwrap().iter().filter_map(Value::as_u64))
            .collect();
        rows.sort_unstable();
        // (a zone narrower than its figure, or empty of words, has no name to click)
        let legend = o["zoneNames"] == "legend";
        if legend && !out["prims"].to_string().contains("\"text\":\"+") {
            let want: Vec<u64> = points.iter().map(|p| p.0 as u64).collect();
            assert_eq!(rows, want, "case {case}: every point in one zone");
        }
        for h in &names {
            assert_eq!(h["n"], h["rows"].as_array().unwrap().len(), "case {case}");
            // the values of one zone are all on the same side of the first threshold
            let t = o["xValue1"].as_f64().unwrap();
            let sides: Vec<bool> = h["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| input["rows"][r.as_u64().unwrap() as usize][2].as_f64().unwrap() >= t)
                .collect();
            assert!(sides.windows(2).all(|s| s[0] == s[1]), "case {case}: {h}");
        }
        if o["zoneOpacity"].as_f64() > Some(0.0) {
            let fills = out["prims"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["role"] == "plot");
            let area: f64 = fills
                .map(|p| p["w"].as_f64().unwrap() * p["h"].as_f64().unwrap())
                .sum();
            // the axes' lines are the plot's left and foot
            let side = |a: &str, b: &str| {
                let l = out["prims"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|p| p["t"] == "line");
                l.filter(|p| p[a] == p[b])
                    .map(|p| {
                        let (c, d) = if a == "x1" { ("y1", "y2") } else { ("x1", "x2") };
                        (p[c].as_f64().unwrap() - p[d].as_f64().unwrap()).abs()
                    })
                    .fold(0.0, f64::max)
            };
            let plot = side("x1", "x2") * side("y1", "y2");
            assert!((area / plot - 1.0).abs() < 1e-3, "case {case}: {area} of {plot}");
        }
        all.push((case.to_string(), "scatter", input, w, h, out));
    }
    let given = all
        .iter()
        .map(|(n, k, i, w, h, _)| (n.clone(), *k, i.clone(), *w, *h))
        .collect();
    let Some(ts) = ts_layouts(given) else {
        eprintln!("note: node is not on the PATH; the two drawers are not compared");
        return;
    };
    for (name, _, input, _, _, want) in &all {
        same(&ts[name], want, name).unwrap_or_else(|e| panic!("{e}: {}", input["options"]));
    }
}

/// The colour under (`x`, `y`) of the drawing before primitive `at`, on `ground`.
fn under(prims: &[Value], at: usize, (x, y): (f64, f64), ground: &str) -> String {
    let n = |p: &Value, k: &str| p[k].as_f64().unwrap();
    prims[..at]
        .iter()
        .filter(|p| p["t"] == "rect")
        .filter(|p| {
            x >= n(p, "x") && x <= n(p, "x") + n(p, "w") && y >= n(p, "y") && y <= n(p, "y") + n(p, "h")
        })
        .fold(ground.to_string(), |c, p| {
            look::mix(&c, p["fill"].as_str().unwrap(), n(p, "opacity"))
        })
}

/// Over zones of any opacity, light, dark and on an identity's ground, a point's fill or its edge keeps 3:1
/// and a zone's name 4.5:1.
#[test]
fn points_and_names_read_over_the_zones() {
    let themes = [
        ("#FFFFFF", json!({"colors": []})),
        ("#1B1A19", json!({"colors": [], "background": "#1B1A19"})),
        (
            "#F4E8D0",
            json!({"colors": [], "identity": {"ground": {"color": "#F4E8D0"}}}),
        ),
        (
            "#10243E",
            json!({"colors": [], "identity": {"ground": {"color": "#10243E"}}}),
        ),
    ];
    let mut seen = 0;
    for (ground, theme) in themes {
        for (colors, opacity, points) in [
            ("scale", 20, false),
            ("scale", 60, true),
            ("tone", 100, true),
            ("one", 80, false),
            ("tone", 45, false),
        ] {
            for border in [true, false] {
                let more = json!({"zoneColors": colors, "zoneOpacity": opacity, "zonePoints": points, "markerBorder": border});
                let input = with(input(with(bands(), more)), json!({"theme": theme}));
                let out = chart_pack::layout("scatter", &input, 520.0, 340.0).json();
                let prims = out["prims"].as_array().unwrap();
                for h in out["hits"].as_array().unwrap() {
                    let at = h["prim"].as_u64().unwrap() as usize;
                    let p = &prims[at];
                    let n = |k: &str| p[k].as_f64().unwrap();
                    let who = format!("{ground} {colors} {opacity} {border}: {p}");
                    if p["t"] == "circle" {
                        let below = under(prims, at, (n("cx"), n("cy")), ground);
                        let fill = look::mix(&below, p["fill"].as_str().unwrap(), n("opacity"));
                        let edge = p["stroke"].as_str().map_or(0.0, |c| look::contrast(c, &below));
                        assert!(look::contrast(&fill, &below).max(edge) >= 3.0, "{who} on {below}");
                    } else if p["t"] == "text" {
                        let below = under(prims, at, (n("x"), n("y")), ground);
                        assert!(
                            look::contrast(p["fill"].as_str().unwrap(), &below) >= 4.5,
                            "{who} on {below}"
                        );
                    }
                    seen += 1;
                }
            }
        }
    }
    assert!(seen > 1000);
}

/// Thresholds given in any order draw the same; a visual with thresholds but without the setting, or with
/// the setting and nothing to cut the plot, draws as one without.
#[test]
fn the_order_of_the_thresholds_does_not_matter() {
    let draw = |o: Value| chart_pack::layout("scatter", &input(o), 520.0, 340.0).json();
    let at =
        |a: i32, b: i32| json!({"zones": true, "xAt1": "value", "xValue1": a, "xAt3": "value", "xValue3": b});
    assert_eq!(draw(at(20, 60)), draw(at(60, 20)));
    assert_ne!(draw(at(20, 60)), draw(at(20, 50)));
    let mut off = bands();
    off["zones"] = json!(false);
    assert_eq!(draw(off), draw(json!({})));
    assert_eq!(draw(json!({"zones": true})), draw(json!({})));
}

/// A zone of the Line / Area+ is the band between its two ends, in either order and within the plot; an end
/// left empty is the plot's; one that says nothing, or is outside, is counted under the drawing.
#[test]
fn a_line_has_zones_between_values_and_dates() {
    let draw = |o: Value| chart_pack::layout("linearea", &line(o), 520.0, 320.0).json();
    let fills = |out: &Value| -> Vec<[f64; 4]> {
        let l = out["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["role"] == "plot");
        l.map(|p| ["x", "y", "w", "h"].map(|k| p[k].as_f64().unwrap()))
            .collect()
    };
    let one = |on: &str, from: &str, to: &str| draw(json!({"zoneOn1": on, "zoneFrom1": from, "zoneTo1": to}));
    let all = fills(&one("axis", "", ""))[0];
    let months = fills(&one("axis", "2024-04-01", "2024-07-01"))[0];
    assert!(months[0] > all[0] && months[0] + months[2] < all[0] + all[2]);
    assert_eq!(
        (months[1], months[3]),
        (all[1], all[3]),
        "dates: the whole height"
    );
    assert_eq!(
        one("axis", "2024-07-01", "2024-04-01"),
        one("axis", "2024-04-01", "2024-07-01")
    );
    let values = fills(&one("values", "30", "50"))[0];
    assert_eq!(
        (values[0], values[2]),
        (all[0], all[2]),
        "values: the whole width"
    );
    assert!(values[3] < all[3]);
    assert!(
        fills(&one("values", "50", ""))[0][1] < values[1] + 0.01,
        "above: up to the top"
    );
    for (on, from) in [("axis", "2031-01-01"), ("axis", "someday"), ("values", "high")] {
        let out = one(on, from, "");
        assert!(fills(&out).is_empty(), "{on} {from}");
        assert!(
            out["prims"].to_string().contains("Zones not drawn: 1"),
            "{on} {from}"
        );
    }
    assert_eq!(
        draw(json!({"zoneFrom1": "30", "zoneName1": "Kept"})),
        draw(json!({})),
        "not switched on"
    );
}

/// The texts of a drawing, and where each starts.
fn texts(out: &Value) -> Vec<(String, f64, f64)> {
    let prims = out["prims"].as_array().unwrap().iter();
    prims
        .filter(|p| p["t"] == "text")
        .map(|p| {
            let n = |k: &str| p[k].as_f64().unwrap();
            (p["text"].as_str().unwrap().to_string(), n("x"), n("y"))
        })
        .collect()
}

/// The zones' names stand on the side of the legend, and where they have no room the reader scrolls to each.
#[test]
fn the_names_of_the_zones_follow_the_legend_and_scroll() {
    let named = |side: &str| {
        let mut o = bands();
        o["zoneNames"] = json!("legend");
        o["legendPosition"] = json!(side);
        let out = chart_pack::layout("scatter", &input(o), 520.0, 340.0).json();
        let l = texts(&out);
        let of = |s: &str| {
            let (_, x, y) = l.iter().find(|t| t.0.starts_with(s)).unwrap();
            (*x, *y)
        };
        let zones: Vec<(f64, f64)> = ["1. Losing", "2. Fair", "3. Strong"].map(of).to_vec();
        let plot = out["prims"].as_array().unwrap().iter();
        let fills: Vec<[f64; 2]> = plot
            .filter(|p| p["role"] == "plot")
            .map(|p| ["x", "w"].map(|k| p[k].as_f64().unwrap()))
            .collect();
        (zones, fills[0][0], fills[0][0] + fills[0][1])
    };
    for (side, left) in [("Left", true), ("Right", false)] {
        let (zones, x0, x1) = named(side);
        assert!(
            zones.iter().all(|z| if left { z.0 < x0 } else { z.0 > x1 }),
            "{side}"
        );
        assert!(
            zones.windows(2).all(|z| z[0].1 < z[1].1),
            "{side}: one under the other"
        );
    }
    let (top, ..) = named("Top");
    let (foot, ..) = named("Bottom");
    assert!(
        top.iter().all(|z| z.1 < 100.0) && foot.iter().all(|z| z.1 > 240.0),
        "{top:?} {foot:?}"
    );

    // twenty-five zones in a small visual
    let (_, _, mut many, w, h) = cases().into_iter().find(|c| c.0 == "zones_many_names").unwrap();
    let mut seen = std::collections::BTreeSet::new();
    let mut first = 0;
    loop {
        many["legendFirst"] = json!(first);
        let out = chart_pack::layout("scatter", &many, w, h).json();
        let view = &out["legend"];
        for h in names_of(&out) {
            seen.insert(h["zone"].as_str().unwrap().to_string());
        }
        let shown = view["shown"].as_u64().unwrap();
        let rest = format!("+{}", 25 - shown);
        assert!(texts(&out).iter().any(|t| t.0 == rest), "{first}: {rest}");
        if first >= view["last"].as_u64().unwrap() {
            break;
        }
        first += 1;
    }
    assert_eq!(seen.len(), 25, "{seen:?}");
}

/// A measure names and colours the zone of its place in the well, before what is set; a text that changes from
/// point to point, or that is no colour, is left out and said.
#[test]
fn a_measure_names_and_colours_a_zone() {
    let all = |s: &str| (0..40).map(|_| json!(s)).collect::<Vec<_>>();
    let varied: Vec<Value> = (0..40).map(|i| json!(format!("Month {i}"))).collect();
    let draw = |names: Value, colors: Value| {
        let told = json!({"limits": {"x": [], "y": [], "names": names, "colors": colors}});
        chart_pack::layout("scatter", &with(input(bands()), told), 520.0, 340.0).json()
    };
    let fills = |out: &Value| -> Vec<String> {
        let l = out["prims"].as_array().unwrap().iter();
        l.filter(|p| p["role"] == "plot")
            .map(|p| p["fill"].as_str().unwrap().to_string())
            .collect()
    };
    let plain = draw(json!([]), json!([]));
    let told = draw(
        json!([all("Under 0 in May"), varied]),
        json!([[], all("#aa3377"), all("red")]),
    );
    let has = |out: &Value, s: &str| texts(out).iter().any(|t| t.0.starts_with(s));
    assert!(has(&told, "Under 0 in May") && !has(&told, "Losing"));
    assert!(has(&told, "Fair"), "a text that changes leaves the name set");
    assert!(has(&told, "Names and colors of zones not read: 2"));
    let (was, now) = (fills(&plain), fills(&told));
    assert_eq!((now[1].as_str(), &now[0], &now[2]), ("#AA3377", &was[0], &was[2]));
}

/// The well of the zones' names takes a text measure of the model, and the drawing of the page says it.
#[test]
fn a_zone_is_named_by_a_measure_of_the_model() {
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Shop"}));
    run(
        "table.import",
        json!({"name": "T", "m": "#table(type table [K = text, X = Int64.Type, Y = Int64.Type], \
               {{\"a\", 1, 5}, {\"b\", 2, 9}, {\"c\", 8, 3}, {\"d\", 9, 7}})"}),
    );
    run(
        "measure.add",
        json!({"table": "T", "name": "Low", "expression": "\"Best \" & CALCULATE(COUNTROWS(T), ALL(T))"}),
    );
    run("report.new", json!({}));
    let made = run(
        "visual.add",
        json!({"page": "Page 1", "visual_type": "bicraftScatterPlus", "x": 0, "y": 0, "width": 600, "height": 400,
               "fields": [{"role": "details", "field": "T[K]"}, {"role": "x", "field": "T[X]"}, {"role": "y", "field": "T[Y]"},
                          {"role": "zoneNames", "field": "[Low]"}]}),
    );
    let object = |object: &str, property: &str, value: Value| json!({"object": object, "property": property, "value": value});
    run(
        "visual.format",
        json!({"page": "Page 1", "visual": made["visual"], "objects": [object("zones", "show", json!(true)),
               object("zonesX", "at1", json!("value")), object("zonesX", "value1", json!(5))]}),
    );
    let drawn = run(
        "report.render",
        json!({"page": "Page 1", "text_dump": true, "system_fonts": false}),
    );
    let texts = drawn["pages"][0]["texts"].to_string();
    assert!(texts.contains("Best 4"), "{texts}");
}

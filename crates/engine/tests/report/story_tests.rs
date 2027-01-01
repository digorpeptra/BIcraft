//! One series in colour among grey ones, notes on the curve (G1216), cards as a ranking (G1217), and the
//! words of the lines, the Spec visual, Scatter+, the Sankey and the Marimekko kept whole and clear of
//! what they would cross. Each case is also in the golden files, where both drawers are held equal.

use bicraft_render::{chart_pack, look, spec};
use serde_json::{Value, json};

pub(crate) type Case = (&'static str, &'static str, Value, f64, f64);

/// Two years of `names`, month by month: the first falls, the others hold, the last climbs.
fn months(names: &[&str]) -> Vec<Value> {
    let last = names.len() - 1;
    (0..24)
        .flat_map(|m| {
            let date = format!("{}-{:02}-01", 2024 + m / 12, m % 12 + 1);
            names
                .iter()
                .enumerate()
                .map(|(s, n)| {
                    let wave = ((m * 7 + s * 5) % 11) as f64;
                    let climb = if s == last { 2.6 * m as f64 } else { 0.0 };
                    json!([date, n, 30.0 + 9.0 * s as f64 + wave + climb, null, null])
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

const FOUR: &[&str] = &["Helmets", "Parts", "Textile", "Bikes"];
const TWELVE: &[&str] = &[
    "Anvers", "Berne", "Cork", "Douai", "Evora", "Faro", "Gand", "Hanoi", "Izmir", "Jena", "Kyoto", "Lima",
];

pub(crate) fn line_cases() -> Vec<Case> {
    let of = |names: &[&str], options: Value| json!({"rows": months(names), "formats": ["yyyy-mm-dd", "", "0", "0", ""], "options": options});
    let with = |mut v: Value, more: Value| {
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let noted = |rows: Vec<Value>, at: &dyn Fn(usize) -> Option<&'static str>| -> Vec<Value> {
        rows.into_iter()
            .enumerate()
            .map(|(i, mut r)| {
                r[4] = json!(at(i));
                r
            })
            .collect()
    };
    vec![
        (
            "story_most",
            "linearea",
            of(FOUR, json!({"story": true})),
            480.0,
            300.0,
        ),
        (
            "story_named_fr",
            "linearea",
            with(
                of(
                    FOUR,
                    json!({"story": true, "emphasize": "PARTS", "labelMode": "minmax", "markers": true,
                           "note1At": "2024-06-15", "note1Text": "Nouveau catalogue envoyé aux clients",
                           "note2At": "2031-01-01", "note2Text": "Hors des données"}),
                ),
                json!({"lang": "fr", "theme": {"colors": ["#8BBAFF", "#FFBD59"], "background": "#1D2230"}}),
            ),
            520.0,
            320.0,
        ),
        (
            "story_unknown_legend",
            "linearea",
            of(
                FOUR,
                json!({"story": true, "emphasize": "Nobody", "endLabels": false, "seriesColor2": "#c00000"}),
            ),
            480.0,
            300.0,
        ),
        (
            "story_stacked",
            "linearea",
            of(
                FOUR,
                json!({"story": true, "stacked": true, "percent": true, "area": true}),
            ),
            480.0,
            300.0,
        ),
        (
            "story_twelve_low",
            "linearea",
            of(
                TWELVE,
                json!({"story": true, "note1At": "2025-02-01", "note1Text": "Opening"}),
            ),
            420.0,
            170.0,
        ),
        (
            "story_rtl",
            "linearea",
            with(
                of(
                    &["قبعات", "دراجات"],
                    json!({"story": true, "styleDirection": "rtl",
                       "note1At": "2024-12-01", "note1Text": "متجر جديد"}),
                ),
                json!({"lang": "en"}),
            ),
            460.0,
            280.0,
        ),
        (
            "story_one_series",
            "linearea",
            json!({"rows": [["2024-01-01", null, 3, null, null]], "options": {"story": true, "note1At": "2024-01-01", "note1Text": "Alone"}}),
            300.0,
            200.0,
        ),
        (
            "story_flat_blanks",
            "linearea",
            json!({"rows": [["Mon", "A", -4, null, null], ["Tue", "A", -4, null, "Same"], ["Mon", "B", 2, null, null], ["Tue", "B", null, null, "Lost"]],
                   "options": {"story": true, "note1At": "tue", "note1Text": "Read", "note2At": "Wed", "note2Text": "No such day"}}),
            360.0,
            240.0,
        ),
        (
            "notes_of_a_field",
            "linearea",
            json!({"rows": noted(months(FOUR), &|i| match i {
                       3 => Some("Launch"),
                       21 => Some("A long remark about the summer campaign that takes more than one line"),
                       47 => Some("Strike"),
                       70 => Some("New shop"),
                       _ => None,
                   }), "options": {"labelMode": "none"}}),
            520.0,
            320.0,
        ),
        (
            "notes_too_many",
            "linearea",
            json!({"rows": noted(months(FOUR), &|i| (i % 4 == 0).then_some("Remark")), "options": {}}),
            320.0,
            220.0,
        ),
        // the words of a threshold and of a late forecast, whole and clear of the lines
        (
            "line_words_clear",
            "linearea",
            of(
                FOUR,
                json!({"threshold": true, "thresholdValue": 45, "thresholdSide": "above", "forecastFrom": "2025-10-01"}),
            ),
            480.0,
            300.0,
        ),
        (
            "line_lows",
            "linearea",
            json!({"rows": (0..24).flat_map(|m| {
                       let date = format!("{}-{:02}-01", 2024 + m / 12, m % 12 + 1);
                       [json!([date, "Bikes", 41 + 10 * m.min(5), null, null]), json!([date, "Parts", 36 + 4 * m.min(3), null, null])]
                   }).collect::<Vec<_>>(), "options": {"labelMode": "minmax", "markers": true}}),
            480.0,
            300.0,
        ),
        (
            "line_twelve_names",
            "linearea",
            of(TWELVE, json!({"labelMode": "none"})),
            420.0,
            170.0,
        ),
    ]
}

pub(crate) fn pack_cases() -> Vec<Case> {
    let cloud = |options: Value| {
        let rows: Vec<Value> = (0..150)
            .map(|i| {
                let x = 10.0 + ((i * 37) % 83) as f64;
                let y = x * 0.55 + ((i * 53) % 29) as f64 - 4.0;
                {
                    let family = ["Bikes", "Parts", "Clothing"][i % 3];
                    json!([format!("P{i}"), family, x, y, null])
                }
            })
            .collect();
        json!({"rows": rows, "names": ["Item", "Family", "Price", "Margin", ""], "options": options})
    };
    let quadrants = json!({"quadrants": true, "labelTopRight": "Dear and profitable", "labelBottomLeft": "To look at again",
                           "trendLine": true});
    let journeys = json!([
        ["Newsletter", "Product page of the shop", 5],
        ["Search engine", "Home page", 4],
        ["Search engine", "Product page of the shop", 9],
        ["Home page", "Product page of the shop", 2],
        ["Product page of the shop", "Shopping basket", 8],
        ["Product page of the shop", "Left without buying", 8],
        ["Shopping basket", "Order confirmed", 6],
        ["Shopping basket", "Left without buying", 2]
    ]);
    vec![
        (
            "scatter_names_clear",
            "scatter",
            cloud(quadrants.clone()),
            480.0,
            320.0,
        ),
        (
            "scatter_names_dense",
            "scatter",
            cloud(
                json!({"quadrants": true, "labelTopRight": "Dear", "density": "on", "legendPosition": "Bottom", "trendLine": true}),
            ),
            480.0,
            320.0,
        ),
        (
            "scatter_scale",
            "scatter",
            cloud(json!({"density": "on", "legendPosition": "Right", "styleDirection": "rtl"})),
            480.0,
            320.0,
        ),
        (
            "sankey_two_lines",
            "sankey",
            json!({"rows": journeys, "options": {}}),
            480.0,
            260.0,
        ),
        (
            "mekko_two_lines",
            "mekko",
            json!({"rows": [["United Kingdom", "A", 9], ["New Zealand", "A", 2], ["New Zealand", "B", 1], ["South Africa", "B", 3],
                            ["Costa Rica", "A", 2]], "options": {"widthAxis": true}}),
            380.0,
            240.0,
        ),
    ]
}

/// Ten towns, their sales and those of the year before: two equals, one new, one without sales.
fn towns(more: Value) -> Value {
    let rows = json!([
        ["Kyoto", 241.3, 7],
        ["Lisbon", 186.0, 5],
        ["Oslo", 172.5, 9],
        ["Cairo", 154.2, 1],
        ["Haifa", 154.2, 3],
        ["Lima", null, 2],
        ["Gand", 98.4, 2]
    ]);
    let mut v = json!({"rows": rows, "categoryName": "Town", "names": ["Revenue", "Orders"], "formats": ["", "#,0.0", "0"],
                       "previous": [150.0, 190.0, 201.0, 120.5, 160.0, 90.0, null], "options": {"rankShow": true}});
    for (k, x) in more.as_object().unwrap() {
        if k == "options" {
            for (p, y) in x.as_object().unwrap() {
                v["options"][p] = y.clone();
            }
        } else {
            v[k] = x.clone();
        }
    }
    v
}

pub(crate) fn card_cases() -> Vec<Case> {
    let many: Vec<Value> = (0..60)
        .map(|i| json!([format!("Town {i}"), (i * 37) % 60]))
        .collect();
    vec![
        ("ranking", "card", towns(json!({})), 460.0, 300.0),
        (
            "ranking_lowest_fr",
            "card",
            towns(
                json!({"lang": "fr", "options": {"rankOrder": "lowest", "headingText": "Délais", "rankUp": "#0000c1", "rankDown": "#c10000", "outlineShow": true},
                         "text": {"labels": {"size": 15, "decimals": 0}}}),
            ),
            460.0,
            320.0,
        ),
        (
            "ranking_alone",
            "card",
            towns(json!({"previous": null})),
            460.0,
            300.0,
        ),
        (
            "ranking_nothing_before",
            "card",
            towns(json!({"previous": [null, null, null], "options": {"stylePreset": "minimal"}})),
            200.0,
            300.0,
        ),
        (
            "ranking_no_category",
            "card",
            towns(json!({"categoryName": ""})),
            460.0,
            300.0,
        ),
        (
            "ranking_narrow",
            "card",
            towns(json!({"options": {"stylePreset": "bold"}})),
            190.0,
            300.0,
        ),
        (
            "ranking_scroll_dark_rtl",
            "card",
            json!({"rows": many, "categoryName": "Town", "names": ["Sales"], "formats": ["", "#,0"], "first": 9,
                   "previous": (0..60).map(|i| json!((i * 41) % 60)).collect::<Vec<_>>(),
                   "theme": {"colors": ["#8BBAFF"], "background": "#1D2230"},
                   "options": {"rankShow": true, "styleDirection": "rtl"}}),
            420.0,
            260.0,
        ),
        (
            "ranking_hostile",
            "card",
            json!({"rows": [[{"a": 1}, "x"], 5, [], ["b", -0.0], ["b", 0.0], ["c", 1e300]], "categoryName": "C", "names": ["a", 5],
                   "previous": {"a": 1}, "options": {"rankShow": true}, "first": 1e9}),
            300.0,
            200.0,
        ),
        ("ranking_low", "card", towns(json!({})), 300.0, 60.0),
    ]
}

fn drawn(name: &str) -> Vec<Value> {
    let all = line_cases().into_iter().chain(pack_cases()).chain(card_cases());
    let (_, kind, input, w, h) = all.into_iter().find(|c| c.0 == name).unwrap();
    chart_pack::layout(kind, &input, w, h)
        .prims
        .iter()
        .map(|p| p.json())
        .collect()
}

fn num(p: &Value, k: &str) -> f64 {
    p[k].as_f64().unwrap()
}

/// A text's box, a little inside its safe width.
fn boxed(p: &Value) -> [f64; 4] {
    let (x, y, size) = (num(p, "x"), num(p, "y"), num(p, "size"));
    let wd = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.5;
    let l = match p["anchor"].as_str().unwrap() {
        "end" => x - wd,
        "middle" => x - wd / 2.0,
        _ => x,
    };
    [l, y - size * 0.4, l + wd, y + size * 0.4]
}

fn text<'a>(l: &'a [Value], s: &str) -> &'a Value {
    let found = l.iter().find(|p| p["text"] == s);
    found.unwrap_or_else(|| {
        panic!(
            "no `{s}` in {:?}",
            l.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>()
        )
    })
}

fn texts(l: &[Value]) -> Vec<&str> {
    l.iter().filter_map(|p| p["text"].as_str()).collect()
}

fn over(a: [f64; 4], b: [f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The solid lines that go through box `b`, looked at every half pixel.
fn crossing(l: &[Value], b: [f64; 4]) -> usize {
    let through = |p: &&Value| {
        let pts: Vec<(f64, f64)> = p["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap()))
            .collect();
        pts.windows(2).any(|w| {
            let n = ((w[1].0 - w[0].0).hypot(w[1].1 - w[0].1) * 2.0).ceil().max(1.0);
            (0..=n as usize).any(|i| {
                let t = i as f64 / n;
                let (x, y) = (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
                x > b[0] && x < b[2] && y > b[1] && y < b[3]
            })
        })
    };
    l.iter().filter(|p| p["t"] == "path").filter(through).count()
}

#[test]
fn one_series_is_in_colour_and_the_visual_says_why() {
    let l = drawn("story_most");
    let lines: Vec<&str> = l
        .iter()
        .filter(|p| p["t"] == "path")
        .map(|p| p["stroke"].as_str().unwrap())
        .collect();
    let (hero, greys) = lines.split_last().unwrap();
    assert_eq!(lines.len(), 4);
    assert!(!greys.contains(hero), "{lines:?}");
    for g in greys {
        let c = |i: usize| i64::from_str_radix(&g[i..i + 2], 16).unwrap();
        assert!(
            (c(1) - c(3)).abs() < 12 && (c(3) - c(5)).abs() < 12,
            "{g} is no grey"
        );
        assert!(look::contrast(g, "#FFFFFF") >= 3.0, "{g}");
    }
    let why = texts(&l)
        .into_iter()
        .find(|t| t.starts_with("Bikes changed most: from "))
        .unwrap();
    let last = why.rsplit(' ').next().unwrap();
    // its last value stands after its name
    let (name, value) = (boxed(text(&l, "Bikes")), boxed(text(&l, last)));
    assert!(
        (name[1] - value[1]).abs() < 2.0 && value[0] >= name[2],
        "{name:?} {value:?}"
    );
    // named by the author, it is the one named, and nothing is said of the change
    let l = drawn("story_named_fr");
    assert!(!texts(&l).iter().any(|t| t.contains("a le plus changé")));
    assert!(
        texts(&drawn("story_unknown_legend"))[0..]
            .iter()
            .any(|t| t.starts_with("No series is named Nobody"))
    );
}

#[test]
fn the_names_at_the_ends_never_overlap() {
    for case in ["story_twelve_low", "line_twelve_names"] {
        let l = drawn(case);
        let names: Vec<[f64; 4]> = l
            .iter()
            .filter(|p| TWELVE.contains(&p["text"].as_str().unwrap_or("")))
            .map(boxed)
            .collect();
        assert!(names.len() >= 6, "{case}: {names:?}");
        for (i, a) in names.iter().enumerate() {
            assert!(names[i + 1..].iter().all(|b| !over(*a, *b)), "{case}: {names:?}");
        }
        let said = texts(&l).into_iter().find(|t| t.contains("Names not written: "));
        assert_eq!(said.is_some(), names.len() < TWELVE.len(), "{case}: {said:?}");
    }
    // the series in colour keeps its name
    text(&drawn("story_twelve_low"), "Lima");
}

#[test]
fn no_line_crosses_a_note() {
    for (case, notes) in [
        ("story_named_fr", &["Nouveau"][..]),
        (
            "notes_of_a_field",
            &["Launch", "Strike", "New shop", "A long remark"][..],
        ),
        ("story_flat_blanks", &["Same", "Read"][..]),
    ] {
        let l = drawn(case);
        for n in notes {
            let p = l
                .iter()
                .find(|p| p["text"].as_str().is_some_and(|t| t.starts_with(n)));
            let b = boxed(p.unwrap_or_else(|| panic!("{case}: no `{n}` in {:?}", texts(&l))));
            assert_eq!(crossing(&l, b), 0, "{case}: `{n}` at {b:?}");
        }
    }
    let said = |case: &str, s: &str| {
        assert!(
            texts(&drawn(case)).iter().any(|t| t.contains(s)),
            "{case}: {:?}",
            texts(&drawn(case))
        )
    };
    said("story_named_fr", "Notes hors des données : 1");
    said("story_flat_blanks", "Notes outside the data: 2");
    said("notes_too_many", "Notes not written: ");
}

#[test]
fn the_words_of_a_threshold_and_a_forecast_are_whole_and_clear() {
    let l = drawn("line_words_clear");
    for s in ["Forecast", "45"] {
        let b = boxed(text(&l, s));
        assert_eq!(crossing(&l, b), 0, "{s}: {b:?}");
    }
}

/// Two lines that start one over the other: each lowest value stands on its own line's side.
#[test]
fn a_value_is_not_written_beyond_another_line() {
    let l = drawn("line_lows");
    let dot = |color: &Value| {
        let of = l.iter().filter(|p| p["t"] == "circle" && &p["fill"] == color);
        of.map(|p| (num(p, "cx"), num(p, "cy")))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
            .1
    };
    let lines: Vec<&Value> = l
        .iter()
        .filter(|p| p["t"] == "path")
        .map(|p| &p["stroke"])
        .collect();
    let (upper, lower) = (dot(lines[0]), dot(lines[1]));
    let (forty_one, thirty_six) = (num(text(&l, "41"), "y"), num(text(&l, "36"), "y"));
    assert!(
        forty_one < upper && thirty_six > lower,
        "{forty_one} {upper} {lower} {thirty_six}"
    );
}

#[test]
fn a_ranking_tells_ties_blanks_and_moves() {
    let l = drawn("ranking");
    let t = texts(&l);
    // Kyoto from fourth to first; Cairo and Haifa share the fourth place, the next one is sixth
    let order: Vec<&str> = t
        .iter()
        .copied()
        .filter(|x| ["Kyoto", "Lisbon", "Oslo", "Cairo", "Haifa", "Gand", "Lima"].contains(x))
        .collect();
    assert_eq!(
        order,
        ["Kyoto", "Lisbon", "Oslo", "Cairo", "Haifa", "Gand", "Lima"]
    );
    assert_eq!(t.iter().filter(|x| **x == "4=").count(), 2, "{t:?}");
    for s in [
        "1",
        "2",
        "3",
        "6",
        "–",
        "in the lead",
        "new",
        "(Blank)",
        "−55.3",
        "−142.9",
    ] {
        text(&l, s);
    }
    let same = |a: &str, b: &str| (num(text(&l, a), "y") - num(text(&l, b), "y")).abs() < 1.0;
    assert!(same("Kyoto", "in the lead") && same("Gand", "new") && same("Lima", "(Blank)"));
    // a move is told by a triangle's side and a figure, not by its colour alone
    let tips: Vec<bool> = l
        .iter()
        .filter(|p| p["t"] == "poly")
        .map(|p| p["points"][2][1].as_f64().unwrap() < p["points"][0][1].as_f64().unwrap())
        .collect();
    // Kyoto +3, Oslo -2, Cairo +1, Haifa -1
    assert_eq!(tips, [true, false, true, false], "Lisbon keeps its place");
    // the lowest first
    let low = drawn("ranking_lowest_fr");
    let first = texts(&low).into_iter().find(|x| ["Kyoto", "Gand"].contains(x));
    assert_eq!(first, Some("Gand"));
    assert!(texts(&low).iter().any(|x| x.starts_with('+')));
    // the last column's title is whole while the names leave it the room
    text(&low, "Écart avec le premier");
}

#[test]
fn a_ranking_says_what_it_lacks() {
    for (case, s) in [
        ("ranking_alone", "Add a field to Previous value"),
        ("ranking_nothing_before", "No previous value"),
        ("ranking_no_category", "A ranking needs a category"),
    ] {
        let l = drawn(case);
        assert!(
            texts(&l).iter().any(|t| t.starts_with(s)),
            "{case}: {:?}",
            texts(&l)
        );
        assert!(!texts(&l).contains(&"new"), "{case}");
    }
}

#[test]
fn a_rankings_texts_stay_apart_and_read_on_their_ground() {
    for (case, ..) in card_cases() {
        let l = drawn(case);
        let words: Vec<&Value> = l.iter().filter(|p| p["t"] == "text").collect();
        for (i, a) in words.iter().enumerate() {
            for b in &words[i + 1..] {
                assert!(!over(boxed(a), boxed(b)), "{case}: {a} {b}");
            }
            let b = boxed(a);
            let mid = [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0];
            let ground = l.iter().rev().find(|p| {
                let inside = |p: &Value| {
                    let (x, y) = (num(p, "x"), num(p, "y"));
                    mid[0] > x && mid[0] < x + num(p, "w") && mid[1] > y && mid[1] < y + num(p, "h")
                };
                p["t"] == "rect" && p["opacity"] == 1.0 && inside(p)
            });
            if let Some(g) = ground {
                let c = look::contrast(a["fill"].as_str().unwrap(), g["fill"].as_str().unwrap());
                assert!(
                    c >= 4.5 || case.contains("_fr"),
                    "{case}: {a} on {} is {c:.2}",
                    g["fill"]
                );
            }
        }
    }
}

#[test]
fn the_quadrants_names_keep_off_the_points() {
    let l = drawn("scatter_names_clear");
    for p in l
        .iter()
        .filter(|p| p["text"].as_str().is_some_and(|t| t.contains('%')))
    {
        let b = boxed(p);
        let under = l.iter().filter(|c| c["t"] == "circle").filter(|c| {
            let (x, y, r) = (num(c, "cx"), num(c, "cy"), num(c, "r"));
            over(b, [x - r, y - r, x + r, y + r])
        });
        assert_eq!(under.count(), 0, "{p}");
    }
    assert!(texts(&l).iter().any(|t| t.starts_with("Dear and profitable · ")));
    // the cells of a heat map have the colour of the group of most of their points: both are explained
    let l = drawn("scatter_names_dense");
    text(&l, "Bikes");
    text(&l, "Points");
}

#[test]
fn long_names_take_two_lines_before_they_are_cut() {
    let l = drawn("sankey_two_lines");
    let t = texts(&l);
    assert!(t.contains(&"Shopping") && t.contains(&"basket"), "{t:?}");
    assert!(
        t.contains(&"Home page") || (t.contains(&"Home") && t.contains(&"page")),
        "{t:?}"
    );
    let t = drawn("mekko_two_lines");
    assert!(
        texts(&t).contains(&"Zealand") && texts(&t).contains(&"Costa"),
        "{:?}",
        texts(&t)
    );
}

/// The ground of a name of wide letters is as wide as they are drawn, not as an average letter is.
#[test]
fn a_ground_holds_its_name() {
    let ground = |name: &str| {
        let input = json!({"rows": [["From", name, 10], [name, "To", 10]], "options": {}});
        let l: Vec<Value> = chart_pack::layout("sankey", &input, 480.0, 260.0)
            .prims
            .iter()
            .map(|p| p.json())
            .collect();
        let at = l.iter().position(|p| p["text"] == name).unwrap();
        assert_eq!(l[at - 1]["t"], "rect", "{name} has a ground");
        num(&l[at - 1], "w") / num(&l[at], "size")
    };
    // a capital M takes nearly the size of the text in a sans serif font, an average letter half
    assert!(ground("MMMMMM") > 6.0 * 0.85, "{}", ground("MMMMMM"));
    assert!(ground("tiling") < ground("MMMMMM") / 2.0);
}

#[test]
fn a_spec_value_stands_over_the_line_that_would_cross_it() {
    let given = json!({"version": 1, "marks": [{"type": "bar", "y": "value", "label": "value"}, {"type": "line", "y": "value.1"}]});
    let months = ["Jan", "Feb", "Mar", "Apr"];
    let data = json!({"categories": months, "values": [[42, 45, 60, 49], [45, 47, 40, 52]]});
    let l = spec::layout_json(
        &spec::parse(&given).unwrap(),
        &spec::SpecData::from_json(&data),
        420.0,
        260.0,
    );
    let l = l.as_array().unwrap().clone();
    for v in ["42", "45", "60", "49"] {
        let b = boxed(text(&l, v));
        assert_eq!(crossing(&l, b), 0, "{v} at {b:?}");
    }
}

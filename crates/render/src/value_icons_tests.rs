//! The icons of the values drawn: never over a text nor outside their mark, whatever the visual, its size and
//! its data; a value keeps its own when the rows are sorted, filtered or refreshed; `BICRAFT_ICON_SHOTS=DIR`
//! writes the pictures to look at.

use serde_json::{Value, json};

use super::*;
use crate::data::Ctx;
use crate::fonts::FontBook;
use crate::own_sizes::{BVIS, Data, KINDS, input, modes, with_mode};
use crate::{bvis, chart_pack, spec};

const ENERGIES: [(&str, &str, &str); 8] = [
    ("Wind", "wind", "#0E9F84"),
    ("Solar", "sun", "#BF8700"),
    ("Hydro", "droplets", "#1C8FCC"),
    ("Gas", "flame", "#EA5A28"),
    ("Nuclear", "atom", "#8A4FE0"),
    ("Biomass", "leaf", "#3E8E41"),
    ("Coal", "factory", "#5F5E5A"),
    ("Geothermal", "mountain", "#A0522D"),
];

fn art(name: &str) -> String {
    bicraft_lucide::get(name).unwrap().outline().unwrap()
}

/// The list of the energies' icons, with `more` in it.
fn list(colored: bool, more: Value) -> String {
    let mut l = json!({"of": {}, "art": {}});
    for (name, icon, color) in ENERGIES {
        l["of"][name] = if colored {
            json!({"icon": icon, "color": color})
        } else {
            json!({"icon": icon})
        };
        l["art"][icon] = json!(art(icon));
    }
    for i in ["arrow-up", "arrow-down", "triangle-alert", "circle-dot"] {
        l["art"][i] = json!(art(i));
    }
    for (k, v) in more.as_object().into_iter().flatten() {
        l[k] = v.clone();
    }
    l.to_string()
}

fn ready(name: &str) -> Value {
    let text = bicraft_visuals::IDENTITIES
        .iter()
        .find(|t| t.to_lowercase().contains(&format!("\"name\": \"{name}\"")))
        .unwrap();
    serde_json::from_str::<Value>(text).unwrap()["settings"].clone()
}

/// Identity `base` with the icons `set`.
fn with_icons(base: &Value, set: Value) -> Value {
    let mut id = if base.is_object() { base.clone() } else { json!({}) };
    id["icons"] = set;
    id
}

/// The input of `kind` with the energies for its items.
fn energies(kind: &str, d: Data, night: bool, rtl: bool) -> Value {
    let mut t = input(kind, d, night, rtl).to_string();
    for (i, (name, ..)) in ENERGIES.iter().enumerate() {
        t = t.replace(&format!("\"Item {i}\""), &format!("\"{name}\""));
        t = t.replace(&format!("\"{i} Regional"), &format!("\"{name} Regional"));
    }
    serde_json::from_str(&t).unwrap()
}

/// `v`, the input of `kind`, drawn in identity `id`.
fn drawing(kind: &str, mut v: Value, id: &Value, w: f64, h: f64) -> Vec<Prim> {
    if BVIS.contains(&kind) {
        v["opts"]["$theme"]["identity"] = id.clone();
        let data = bvis::Data::from_json(&v["data"]);
        return bvis::layout_units(kind, &data, &v["opts"], w, h).unwrap().0;
    }
    v["theme"]["identity"] = id.clone();
    if kind == "spec" {
        let s = spec::parse(&v["spec"]).unwrap();
        return spec::layout_themed(&s, &spec::SpecData::from_json(&v["data"]), w, h, &v["theme"]);
    }
    chart_pack::layout(kind, &v, w, h).prims
}

fn shares() -> Value {
    json!({"rows": [["Wind", 35], ["Solar", 25], ["Hydro", 22], ["Gas", 18]],
           "names": ["Energy", "Production"], "formats": ["", "0"],
           "theme": {"colors": [], "background": "#FFFFFF"}})
}

fn painted(prims: &[Prim], w: f64, h: f64, back: &str, scale: f32) -> Canvas {
    let fonts = FontBook::with(Vec::new(), true);
    let snap = json!({"report": {"theme": Value::Null, "pages": []}});
    let ctx = Ctx::new(&snap, &fonts, None);
    let mut cv = Canvas::new(w as f32, h as f32, scale).unwrap();
    cv.rect(0.0, 0.0, w as f32, h as f32, Rgb::parse(back).unwrap(), 1.0);
    spec::draw_with(&mut cv, prims, &ctx, &|_| 1.0);
    cv
}

fn icons(prims: &[Prim]) -> Vec<(Box4, String)> {
    prims
        .iter()
        .filter_map(|p| match p {
            Prim::Icon { x, y, side, art, .. } => Some(([*x, *y, x + side, y + side], art.to_string())),
            _ => None,
        })
        .collect()
}

/// The pictures of the ring of energies and of every visual.
#[test]
fn a_sheet_of_the_icons() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_ICON_SHOTS") else {
        eprintln!("note: BICRAFT_ICON_SHOTS is not set; no picture is written");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let sheet = |name: &str, cells: Vec<(Vec<Prim>, &str)>, (w, h): (f64, f64), across: usize| {
        let rows = cells.len().div_ceil(across);
        let mut page = Canvas::new((w * across as f64) as f32, (h * rows as f64) as f32, 1.0).unwrap();
        for (i, (p, back)) in cells.iter().enumerate() {
            let cv = painted(p, w, h, back, 1.0);
            page.draw(
                &cv,
                (i % across) as f32 * w as f32,
                (i / across) as f32 * h as f32,
                1.0,
            );
        }
        std::fs::write(dir.join(format!("{name}.png")), page.pm.encode_png().unwrap()).unwrap();
    };
    let own = |set: Value| {
        let mut s = json!({"list": list(false, json!({}))});
        for (k, v) in set.as_object().unwrap() {
            s[k] = v.clone();
        }
        s
    };
    let sets = [
        own(json!({})),
        own(json!({"ink": "mark", "size": 170})),
        own(json!({"place": "inside", "size": 200})),
        own(json!({"place": "after", "disc": true, "size": 190, "ink": "mark"})),
        own(json!({"place": "instead", "size": 220, "ink": "mark"})),
        json!({"list": list(true, json!({"rules": [
            {"if": "over", "n": 30, "icon": "arrow-up", "color": "#1A7F37"},
            {"if": "under", "n": 20, "icon": "triangle-alert", "color": "#B42318"}]})), "size": 160}),
    ];
    let ring: Vec<_> = sets
        .iter()
        .map(|s| {
            (
                drawing(
                    "ring",
                    shares(),
                    &with_icons(&Value::Null, s.clone()),
                    420.0,
                    280.0,
                ),
                "#FFFFFF",
            )
        })
        .collect();
    sheet("ring", ring, (420.0, 280.0), 3);
    let mut rings = Vec::new();
    for name in ["press", "poster", "soft", "comic", "night"] {
        let id = ready(name);
        let back = id["ground"]["color"].as_str().unwrap_or("#FFFFFF").to_string();
        for s in [&sets[1], &sets[2]] {
            let back: &str = Box::leak(back.clone().into_boxed_str());
            rings.push((
                drawing("ring", shares(), &with_icons(&id, s.clone()), 420.0, 280.0),
                back,
            ));
        }
    }
    sheet("ring-identities", rings, (420.0, 280.0), 2);
    let d = Data {
        items: 8,
        long: false,
        mixed: false,
    };
    for (n, s) in sets.iter().enumerate() {
        for (tag, night, w, h) in [
            ("light", false, 400.0, 260.0),
            ("dark", true, 400.0, 260.0),
            ("360", false, 360.0, 220.0),
        ] {
            let back = if night { "#1B1A19" } else { "#FFFFFF" };
            let cells = KINDS
                .iter()
                .filter(|k| !matches!(**k, "histogram" | "calendar"))
                .map(|k| {
                    let v = energies(k, d, night, false);
                    (drawing(k, v, &with_icons(&Value::Null, s.clone()), w, h), back)
                })
                .collect();
            sheet(&format!("all-{n}-{tag}"), cells, (w, h), 5);
        }
    }
    let each = |n: f64| own(json!({"repeat": n, "ink": "mark"}));
    let cells = [("spec", 10.0), ("bullet", 10.0), ("spec", 25.0), ("bullet", 1.0)]
        .into_iter()
        .map(|(k, n)| {
            let v = energies(k, Data { items: 5, ..d }, false, false);
            (
                drawing(k, v, &with_icons(&Value::Null, each(n)), 460.0, 300.0),
                "#FFFFFF",
            )
        })
        .collect();
    sheet("pictograms", cells, (460.0, 300.0), 2);
}

/// `b` without the hundredths its numbers are rounded to.
fn less(b: &Box4) -> Box4 {
    [b[0] + 0.05, b[1] + 0.05, b[2] - 0.05, b[3] - 0.05]
}

/// Three hundred and more drawings: every icon inside the visual, over no text and no other icon, and those
/// inside the marks inside theirs; no tag is left in a text.
#[test]
fn no_icon_lies_over_a_text_or_outside() {
    let (mut drawn, mut seen, mut without) = (0, 0, Vec::new());
    for kind in KINDS {
        let mut some = false;
        for (n, place) in ["before", "after", "instead", "figure", "inside"]
            .into_iter()
            .enumerate()
        {
            for (m, (items, long, mixed)) in [(4, false, false), (30, false, true), (8, true, false)]
                .into_iter()
                .enumerate()
            {
                for (w, h, rtl) in [
                    (440.0, 300.0, false),
                    (220.0, 160.0, true),
                    (120.0, 80.0, false),
                    (360.0, 240.0, true),
                ] {
                    let mut v = energies(kind, Data { items, long, mixed }, m == 1, rtl);
                    let l = modes(kind);
                    if let Some((_, mode)) = l.get((n + m) % (l.len() + 1)) {
                        with_mode(kind, &mut v, mode);
                    }
                    let others = json!({"others": {"icon": "circle-dot"}, "rules": [{"if": "over", "n": 60, "icon": "arrow-up"}]});
                    let set = json!({"list": list(m == 0, others), "place": place, "size": 100 + 40 * (n + m),
                                     "gap": 20 * m, "disc": m == 2, "ink": (["text", "mark", "own"][m])});
                    let prims = drawing(kind, v, &with_icons(&Value::Null, set), w, h);
                    drawn += 1;
                    let all = icons(&prims);
                    some |= !all.is_empty();
                    seen += all.len();
                    let what = format!("{kind} {place} {items} {w}x{h}");
                    for p in &prims {
                        if let Prim::Text { text, .. } = p {
                            assert!(!text.contains([TAG, FILL]), "{what}: {text:?}");
                        }
                    }
                    for (i, (b, _)) in all.iter().enumerate() {
                        assert!(
                            b[0] >= 0.0 && b[1] >= 0.0 && b[2] <= w && b[3] <= h,
                            "{what}: {b:?}"
                        );
                        let under = prims
                            .iter()
                            .find(|p| box_of(p).is_some_and(|t| meet(&less(b), &t)));
                        assert!(under.is_none(), "{what}: {b:?} over {under:?}");
                        assert!(
                            !all[..i].iter().any(|(o, _)| meet(b, o)),
                            "{what}: two icons at {b:?}"
                        );
                    }
                }
            }
        }
        if !some {
            without.push(kind);
        }
    }
    assert!(drawn >= 300 && seen > 1000, "{drawn} drawings, {seen} icons");
    assert_eq!(without, ["calendar", "histogram"]);
}

/// The names drawn beside an icon, with the icon's drawing: the text on its line, the nearest.
fn beside_names(prims: &[Prim]) -> Vec<(String, String)> {
    let names: Vec<(String, Box4)> = prims
        .iter()
        .filter_map(|p| match p {
            Prim::Text { text, .. } if text.chars().any(char::is_alphabetic) => {
                Some((text.clone(), box_of(p)?))
            }
            _ => None,
        })
        .collect();
    icons(prims)
        .into_iter()
        .filter_map(|(b, art)| {
            let gap = |t: &Box4| (t[0] - b[2]).max(b[0] - t[2]).max(0.0);
            let level = |t: &Box4| ((t[1] + t[3]) / 2.0 - (b[1] + b[3]) / 2.0).abs() < 2.0;
            names
                .iter()
                .filter(|(_, t)| level(t))
                .min_by(|x, y| gap(&x.1).total_cmp(&gap(&y.1)))
                .map(|(n, _)| (n.clone(), art))
        })
        .collect()
}

/// A small generator: the same draws on every machine.
struct Draws(u64);

impl Draws {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// Sorted, filtered, refreshed and with new values, two hundred times at random, a value keeps its icon;
/// one renamed is another value, and has none.
#[test]
fn a_value_keeps_its_icon() {
    let mut r = Draws(7);
    let own: std::collections::HashMap<String, String> = ENERGIES
        .iter()
        .map(|(n, i, _)| ((*n).to_string(), art(i)))
        .collect();
    let mut seen = 0;
    for _ in 0..200 {
        let mut rows: Vec<Value> = Vec::new();
        let mut left: Vec<&str> = ENERGIES.iter().map(|e| e.0).chain(["Tidal", "Peat"]).collect();
        for _ in 0..2 + r.next(7) {
            let name = left.remove(r.next(left.len()));
            // (its case may change in the data, and one in six is renamed)
            let name = match r.next(6) {
                0 => name.to_uppercase(),
                1 => format!("{name} II"),
                _ => name.to_string(),
            };
            rows.push(json!([name, 1 + r.next(90)]));
        }
        let kind = ["ring", "slicer", "card", "waterfall"][r.next(4)];
        let input = match kind {
            "waterfall" => {
                json!({"rows": rows.iter().map(|x| json!([x[0], null, null, null, x[1]])).collect::<Vec<_>>(),
                                  "names": ["Energy", "", "", "", "Production"], "options": {"orientation": "horizontal"}})
            }
            _ => json!({"rows": rows, "names": ["Energy", "Production"], "options": {}}),
        };
        let id = with_icons(&Value::Null, json!({"list": list(false, json!({}))}));
        let prims = drawing(kind, input, &id, 520.0, 420.0);
        for (name, drawn) in beside_names(&prims) {
            let plain = name.split("  ").next().unwrap_or("").to_string();
            let of = own.iter().find(|(n, _)| n.to_lowercase() == plain.to_lowercase());
            assert_eq!(of.map(|(_, a)| a), Some(&drawn), "{kind}: {name}");
            seen += 1;
        }
    }
    assert!(seen > 400, "{seen}");
}

/// A rule reads the figure of its value: over, under, between, against the target; none for a value of
/// several rows, whose figure is none of theirs.
#[test]
fn a_rule_gives_its_icon_by_the_figure() {
    let rules = json!([
        {"if": "under", "n": 20, "icon": "triangle-alert"},
        {"if": "between", "n": 20, "to": 30, "icon": "circle-dot"},
        {"if": "over", "n": 30, "icon": "arrow-up"}
    ]);
    let mut only: Value = serde_json::from_str(&list(false, json!({"rules": rules}))).unwrap();
    only["of"] = json!({});
    let id = with_icons(&Value::Null, json!({"list": only.to_string()}));
    let mut got = beside_names(&drawing("ring", shares(), &id, 460.0, 300.0));
    got.sort();
    let want: Vec<(String, String)> = [
        ("Gas", "triangle-alert"),
        ("Hydro", "circle-dot"),
        ("Solar", "circle-dot"),
        ("Wind", "arrow-up"),
    ]
    .map(|(n, i)| (n.to_string(), art(i)))
    .to_vec();
    assert_eq!(got, want);
    let mut twice = shares();
    twice["rows"].as_array_mut().unwrap().push(json!(["Wind", 1]));
    let got = beside_names(&drawing("ring", twice, &id, 460.0, 300.0));
    assert!(got.iter().all(|(n, _)| n != "Wind") && got.len() == 3, "{got:?}");
    // against the target of each row
    only["rules"] = json!([{"if": "under_target", "icon": "arrow-down"}]);
    let id = with_icons(&Value::Null, json!({"list": only.to_string()}));
    let bullet = json!({"data": {"columns": [
        {"role": "category", "name": "Energy", "values": ["Wind", "Gas"]},
        {"role": "value", "name": "Production", "values": [35, 18]},
        {"role": "target", "name": "Goal", "values": [30, 25]}]}, "opts": {}});
    let got = beside_names(&drawing("bullet", bullet, &id, 460.0, 200.0));
    assert_eq!(got, [("Gas".to_string(), art("arrow-down"))]);
}

/// Icons never cost a name: a drawing with them has as many names as the one without.
#[test]
fn a_name_goes_before_its_icon_does() {
    let words = |p: &[Prim]| {
        p.iter()
            .filter(
                |p| matches!(p, Prim::Text { text, .. } if ENERGIES.iter().any(|e| text.starts_with(e.0))),
            )
            .count()
    };
    for kind in ["spec", "box_plot", "bullet", "mekko", "ring", "sankey"] {
        for w in [160.0, 240.0, 360.0, 520.0] {
            let d = Data {
                items: 8,
                long: false,
                mixed: false,
            };
            let v = energies(kind, d, false, false);
            let plain = words(&drawing(kind, v.clone(), &json!({}), w, 260.0));
            let id = with_icons(&Value::Null, json!({"list": list(false, json!({})), "size": 220}));
            let with = words(&drawing(kind, v, &id, w, 260.0));
            assert!(with >= plain, "{kind} {w}: {with} names, {plain} without icons");
        }
    }
}

/// A pictogram's icons end where their bar does, and say what one is; bars that are not as long as their
/// figures, or too small, stay bars.
#[test]
fn a_pictogram_ends_at_its_value() {
    let d = Data {
        items: 5,
        long: false,
        mixed: false,
    };
    let draw = |each: f64, d: Data| {
        let id = with_icons(
            &Value::Null,
            json!({"list": list(false, json!({})), "repeat": each}),
        );
        drawing("spec", energies("spec", d, false, false), &id, 460.0, 300.0)
    };
    let said = |p: &[Prim]| {
        p.iter()
            .any(|p| matches!(p, Prim::Text { text, .. } if text.starts_with("One icon for")))
    };
    let prims = draw(10.0, d);
    assert!(said(&prims));
    let bars: Vec<(f64, f64, f64)> = prims
        .iter()
        .filter_map(|p| match p {
            Prim::Rect { x, y, w, h, deco, .. } if matches!(deco.mark, Mark::Bar(_)) => {
                Some((x + w / 2.0, *y, *h))
            }
            _ => None,
        })
        .collect();
    assert_eq!(bars.len(), 5);
    for (mid, top, high) in bars {
        let mine = prims.iter().filter_map(|p| match p {
            Prim::Icon { x, y, side, cut, .. } if (x + side / 2.0 - mid).abs() < 0.1 && *y < 275.0 - side => {
                Some(cut.map_or(*y, |(_, part)| y + side * (1.0 - part)))
            }
            _ => None,
        });
        let highest = mine.fold(f64::INFINITY, f64::min);
        assert!(
            highest >= top - 0.2 && highest < top + high,
            "{highest} over {top}"
        );
    }
    for p in [draw(0.5, d), draw(10.0, Data { mixed: true, ..d })] {
        assert_eq!(
            said(&p),
            p.iter()
                .filter(|p| matches!(p, Prim::Icon { cut: Some(_), .. }))
                .count()
                > 0
        );
    }
    assert!(!said(&draw(0.5, d)));
}

/// The slanted end of a bar holds no icon: one inside stays under the slope, a row of them has straight bars.
#[test]
fn no_icon_stands_over_a_slanted_end() {
    let d = Data {
        items: 5,
        long: false,
        mixed: false,
    };
    let base = json!({"bars": {"slant": 40}});
    // (each bar's column and where its slope ends)
    let draw = |set: Value| {
        let id = with_icons(&base, set);
        let prims = drawing("spec", energies("spec", d, false, false), &id, 460.0, 300.0);
        let bars: Vec<[f64; 4]> = prims
            .iter()
            .filter_map(|p| match p {
                Prim::Rect { x, y, w, deco, .. } if matches!(deco.mark, Mark::Bar(_)) => {
                    let slant = deco.worn.as_ref().map_or(0.0, |w| w.slant);
                    Some([*x, x + w, y + slant, slant])
                }
                _ => None,
            })
            .collect();
        assert_eq!(bars.len(), 5);
        (icons(&prims), bars)
    };
    let list = || json!(list(false, json!({})));
    let (all, bars) = draw(json!({"list": list(), "place": "inside", "size": 140}));
    assert!(!all.is_empty() && bars.iter().all(|b| b[3] > 0.0));
    for (i, _) in all {
        let bar = bars.iter().find(|b| i[0] >= b[0] && i[2] <= b[1]).unwrap();
        assert!(i[1] >= bar[2] - 0.05, "{i:?} over {bar:?}");
    }
    let (all, bars) = draw(json!({"list": list(), "repeat": 10}));
    assert!(all.len() > 10 && bars.iter().all(|b| b[3] == 0.0), "{bars:?}");
}

/// Read from right to left, the icon is on the other side of its name and is the same drawing.
#[test]
fn from_right_to_left_an_icon_is_not_reversed() {
    let id = with_icons(&Value::Null, json!({"list": list(false, json!({}))}));
    let d = Data {
        items: 4,
        long: false,
        mixed: false,
    };
    let of = |rtl: bool| drawing("slicer", energies("slicer", d, false, rtl), &id, 300.0, 200.0);
    let (ltr, rtl) = (icons(&of(false)), icons(&of(true)));
    assert_eq!(ltr.len(), 4);
    for ((a, art_a), (b, art_b)) in ltr.iter().zip(&rtl) {
        assert!(
            (a[0] - (300.0 - b[2])).abs() < 0.05 && a[1] == b[1],
            "{a:?} {b:?}"
        );
        assert_eq!(art_a, art_b);
    }
}

/// A broken list draws nothing or what it can, never a panic: broken JSON, hostile drawings, endless ones.
#[test]
fn any_list_draws() {
    let good = list(false, json!({}));
    let mut lists: Vec<String> = [
        "{",
        "{}",
        r#"{"of":[],"art":{}}"#,
        r#"{"of":{"Wind":{"icon":"wind"}},"art":{"wind":5}}"#,
        r#"{"of":{"Wind":7,"":{}},"others":[],"rules":{},"art":[]}"#,
        r#"{"of":{"Wind":{"icon":"x"}},"art":{"x":"M 1 1 L 1e99 NaN"}}"#,
        r#"{"of":{"Wind":{"icon":"x"}},"art":{"x":"M 1 1 url(http://example.com)"}}"#,
        r#"{"of":{"Wind":{"icon":"x"}},"art":{"x":"L 1 1"}}"#,
        r#"{"rules":[{"if":"between","n":1,"icon":"x"},{"if":"?"},null],"art":{"x":"M 1 1 L 2 2"}}"#,
    ]
    .map(str::to_string)
    .to_vec();
    lists.push(format!(
        "{{\"of\":{{\"Wind\":{{\"icon\":\"x\"}}}},\"art\":{{\"x\":\"M 1 1{}\"}}}}",
        " L 2 2".repeat(9000)
    ));
    let mut r = Draws(3);
    for _ in 0..60 {
        let mut b: Vec<char> = good.chars().collect();
        for _ in 0..1 + r.next(6) {
            let at = r.next(b.len());
            b[at] = ['"', '{', '9', '-', ' ', 'M', '\u{F8FE}', '\u{E000}'][r.next(8)];
        }
        lists.push(b.into_iter().collect());
    }
    let mut rows = shares();
    rows["rows"].as_array_mut().unwrap().extend([
        json!(["\u{F8FE}\u{E001}\u{F8FF}trap", 9]),
        json!(["\u{F8FE}", 8]),
        json!(["  ", 7]),
    ]);
    for l in lists {
        for place in ["before", "instead", "figure", "inside"] {
            for (w, h) in [(400.0, 260.0), (30.0, 30.0)] {
                let id = json!({"icons": {"list": l, "place": place, "size": 1e9, "gap": -5}});
                let prims = drawing("ring", rows.clone(), &id, w, h);
                assert!(icons(&prims).iter().all(|(_, d)| is_art(d)), "{l}");
            }
        }
    }
}

/// The path both drawers stroke is the icon Lucide draws: every icon of the set, its pixels beside those of
/// its SVG.
#[test]
fn an_outline_is_the_icon() {
    let mut worst = (0.0f64, String::new());
    for i in bicraft_lucide::icons() {
        let svg = i.styled("#000000", 2.0, Some((48, 48))).unwrap();
        let want = crate::image_rgba(svg.as_bytes(), 48).unwrap();
        let mut cv = Canvas::new(48.0, 48.0, 1.0).unwrap();
        draw(
            &mut cv,
            (0.0, 0.0, 48.0),
            &i.outline().unwrap(),
            Rgb(0, 0, 0),
            1.0,
            None,
        );
        let got = cv.pm.data();
        let off: f64 = want
            .chunks(4)
            .zip(got.chunks(4))
            .map(|(a, b)| (f64::from(a[3]) - f64::from(b[3])).abs() / 255.0)
            .sum::<f64>()
            / (48.0 * 48.0);
        if off > worst.0 {
            worst = (off, i.name.clone());
        }
    }
    assert!(worst.0 < 0.01, "{worst:?}");
}

/// High contrast draws the icons in the text's black, over an edge of the page.
#[test]
fn high_contrast_keeps_the_icons_in_black() {
    let set = json!({"list": list(true, json!({})), "place": "inside", "size": 220});
    let prims = drawing("ring", shares(), &with_icons(&Value::Null, set), 420.0, 280.0);
    let all = icons(&prims);
    assert_eq!(all.len(), 4);
    let _on = crate::canvas::ContrastScope::new(true);
    let cv = painted(&prims, 420.0, 280.0, "#FFFFFF", 1.0);
    for (b, _) in all {
        let (mut black, mut white) = (0, 0);
        for y in b[1] as usize..b[3] as usize {
            for x in b[0] as usize..b[2] as usize {
                let p = &cv.pm.data()[4 * (y * 420 + x)..][..3];
                black += usize::from(p.iter().all(|c| *c < 60));
                white += usize::from(p.iter().all(|c| *c > 200));
            }
        }
        assert!(black > 20 && white > 40, "{b:?}: {black} black, {white} white");
    }
}

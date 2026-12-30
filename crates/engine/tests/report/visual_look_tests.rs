//! What BIcraft's look promises a reader (docs/formats/visual-look.md): the text over a mark reads,
//! a legend stands where it is asked and clear of what follows it, Bold puts one series in colour,
//! a waterfall names its colours, and the two drawers agree under every preset.

use bicraft_render::{bvis, chart_pack, look, spec};
use serde_json::{Value, json};

use crate::visual_languages_tests::{compare, node};

type Case = (String, &'static str, Value, f64, f64);

/// The golden cases of the packs, their options and theme as `with` changes them.
fn packs(tag: &str, with: &dyn Fn(&mut Value, &mut Value)) -> Vec<Case> {
    crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases())
        .map(|(name, kind, mut input, w, h)| {
            let mut o = input["options"].take();
            if !o.is_object() {
                o = json!({});
            }
            let mut theme = input["theme"].take();
            with(&mut o, &mut theme);
            input["options"] = o;
            input["theme"] = theme;
            (format!("{name} {tag}"), kind, input, w, h)
        })
        .collect()
}

fn night() -> Value {
    json!({"colors": ["#7FB1FF", "#FFB454", "#5FD9BF", "#FF8A8A"], "background": "#1E2130"})
}

/// The golden cases under each preset, light and dark, chips on.
fn dressed() -> Vec<Case> {
    let mut all = Vec::new();
    for preset in ["modern", "minimal", "bold"] {
        all.extend(packs(preset, &|o, _| {
            o["stylePreset"] = json!(preset);
            o["stylePills"] = json!(true);
        }));
        all.extend(packs(&format!("{preset}, dark"), &|o, theme| {
            o["stylePreset"] = json!(preset);
            o["legendAlign"] = json!("center");
            o["legendPosition"] = json!("Right");
            *theme = night();
        }));
    }
    all
}

#[test]
fn both_drawers_agree_under_every_preset() {
    let (table, chart): (Vec<Case>, Vec<Case>) = dressed()
        .into_iter()
        .partition(|c| matches!(c.1, "card" | "slicer" | "matrix"));
    let scripts = [
        (chart, bicraft_engine::chart_pack::layout_script()),
        (table, bicraft_engine::table_pack::layout_script()),
    ];
    for (cases, js) in scripts {
        let rust: Vec<(String, Value)> = cases
            .iter()
            .map(|(name, kind, input, w, h)| (name.clone(), drawn(kind, input, *w, *h)))
            .collect();
        let given: Vec<Value> = cases
            .iter()
            .map(|(_, kind, input, w, h)| json!({"kind": kind, "input": input, "w": w, "h": h}))
            .collect();
        let js = js.unwrap();
        let body = "return M.layout(c.kind, c.input, c.w, c.h).prims;";
        if let Some(ts) = node(js.trim_end().trim_end_matches(';'), body, &given) {
            compare(&ts, &rust);
        }
    }
}

fn drawn(kind: &str, input: &Value, w: f64, h: f64) -> Value {
    chart_pack::layout(kind, input, w, h).json()["prims"].clone()
}

fn num(p: &Value, key: &str) -> f64 {
    p[key].as_f64().unwrap_or(0.0)
}

/// `[left, top, right, bottom]` of a primitive.
fn bounds(p: &Value) -> [f64; 4] {
    match p["t"].as_str().unwrap() {
        "rect" => {
            let (x, y) = (num(p, "x"), num(p, "y"));
            [x, y, x + num(p, "w"), y + num(p, "h")]
        }
        "circle" => {
            let (x, y, r) = (num(p, "cx"), num(p, "cy"), num(p, "r"));
            [x - r, y - r, x + r, y + r]
        }
        "line" => {
            let (a, b, c, d) = (num(p, "x1"), num(p, "y1"), num(p, "x2"), num(p, "y2"));
            [a.min(c), b.min(d), a.max(c), b.max(d)]
        }
        "text" => {
            let size = num(p, "size");
            let wide = p["text"].as_str().unwrap().chars().count() as f64 * size * 0.5;
            let x = num(p, "x")
                - match p["anchor"].as_str().unwrap() {
                    "start" => 0.0,
                    "end" => wide,
                    _ => wide / 2.0,
                };
            let y = num(p, "y");
            [x, y - size / 2.0, x + wide, y + size / 2.0]
        }
        _ => p["points"]
            .as_array()
            .unwrap()
            .iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, q| {
                let (x, y) = (q[0].as_f64().unwrap(), q[1].as_f64().unwrap());
                [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
            }),
    }
}

/// A visual of each kind with a legend: its input, the legend's names.
fn with_legends() -> Vec<(&'static str, Value, Vec<&'static str>)> {
    let rows = json!([
        ["N", "Alpha", 1],
        ["N", "Beta", 2],
        ["S", "Alpha", 3],
        ["S", "Beta", 1]
    ]);
    let names = vec!["Alpha", "Beta"];
    let sets = json!([["a", "Alpha"], ["b", "Alpha"], ["b", "Beta"], ["c", "Beta"]]);
    let steps = json!([
        ["a", null, null, null, 9],
        ["b", null, null, null, -3],
        ["c", null, null, null, 4]
    ]);
    let dots = json!([
        ["a", "Alpha", 1, 2, null],
        ["b", "Beta", 5, 9, null],
        ["c", "Alpha", 8, 4, null]
    ]);
    vec![
        ("mekko", json!({"rows": rows}), names.clone()),
        (
            "linearea",
            json!({"rows": rows, "options": {"endLabels": false}}),
            names.clone(),
        ),
        ("venn", json!({"rows": sets}), names.clone()),
        ("scatter", json!({"rows": dots}), names),
        (
            "waterfall",
            json!({"rows": steps}),
            vec!["Increase", "Decrease", "Total"],
        ),
    ]
}

/// The primitives of a legend of `names` (each name's text and the swatch before it) and the others.
fn split(prims: &Value, names: &[&str]) -> (Vec<Value>, Vec<Value>) {
    let prims = prims.as_array().unwrap();
    // (the legend is drawn first: an axis may say one of its names again)
    let texts: Vec<&Value> = names
        .iter()
        .filter_map(|n| prims.iter().find(|p| p["t"] == "text" && p["text"] == *n))
        .collect();
    prims.iter().cloned().partition(|p| {
        texts.iter().any(|t| {
            let (b, x, y) = (bounds(p), num(t, "x"), num(t, "y"));
            p == *t || (b[0] >= x - 22.0 && b[2] <= x && (b[1] + b[3]) / 2.0 == y && b[3] - b[1] <= 12.0)
        })
    })
}

fn union(prims: &[Value]) -> [f64; 4] {
    prims
        .iter()
        .map(bounds)
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
        .unwrap()
}

/// Beside each of the four sides and at its start, middle and end, a legend is clear of the drawing.
#[test]
fn a_legend_stands_where_it_is_asked() {
    let (w, h) = (480.0, 320.0);
    for (kind, input, names) in with_legends() {
        for place in ["Top", "Bottom", "Left", "Right"] {
            let mut starts = Vec::new();
            for align in look::ALIGNS {
                let mut input = input.clone();
                input["options"]["legendPosition"] = json!(place);
                input["options"]["legendAlign"] = json!(align);
                let (legend, rest) = split(&drawn(kind, &input, w, h), &names);
                assert_eq!(
                    legend.len(),
                    2 * names.len(),
                    "{kind} {place} {align}: {legend:?}"
                );
                let (l, r) = (union(&legend), union(&rest));
                let gap = match place {
                    "Top" => r[1] - l[3],
                    "Bottom" => l[1] - r[3],
                    "Left" => r[0] - l[2],
                    _ => l[0] - r[2],
                };
                assert!(gap >= 11.0, "{kind} {place} {align}: {gap}");
                starts.push(if matches!(place, "Left" | "Right") {
                    l[1]
                } else {
                    l[0]
                });
            }
            assert!(
                starts[0] < starts[1] && starts[1] < starts[2],
                "{kind} {place}: {starts:?}"
            );
        }
    }
}

/// A legend's swatch has its mark's shape: a bar's square, a set's disc, a line's stroke.
#[test]
fn a_swatch_has_the_shape_of_its_mark() {
    for (kind, input, names) in with_legends() {
        let (legend, _) = split(&drawn(kind, &input, 480.0, 320.0), &names);
        let want = match kind {
            "venn" | "scatter" => "circle",
            "linearea" => "path",
            _ => "rect",
        };
        let swatches: Vec<&Value> = legend.iter().filter(|p| p["t"] != "text").collect();
        assert!(
            !swatches.is_empty() && swatches.iter().all(|p| p["t"] == want),
            "{kind}: {legend:?}"
        );
    }
}

/// A waterfall says what its colours are, in the reader's language, only for the bars it has.
#[test]
fn a_waterfall_names_its_colours() {
    let texts = |input: Value| -> Vec<String> {
        drawn("waterfall", &input, 480.0, 320.0)
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["text"].as_str().map(str::to_string))
            .collect()
    };
    let rows = json!([["a", null, null, null, 9], ["b", null, null, null, -3]]);
    let rises = json!([["a", null, null, null, 9]]);
    let en = texts(json!({"rows": rows}));
    assert!(
        ["Increase", "Decrease"].iter().all(|w| en.iter().any(|t| t == w)),
        "{en:?}"
    );
    let fr = texts(json!({"rows": rows, "lang": "fr"}));
    assert!(
        ["Hausse", "Baisse"].iter().all(|w| fr.iter().any(|t| t == w)),
        "{fr:?}"
    );
    let up = texts(json!({"rows": rises}));
    assert!(
        up.iter().any(|t| t == "Increase") && !up.iter().any(|t| t == "Decrease"),
        "{up:?}"
    );
    let hidden = texts(json!({"rows": rows, "text": {"legend": {"show": false}}}));
    assert!(!hidden.iter().any(|t| t == "Increase"), "{hidden:?}");
}

/// Under Bold one series is in colour, the first or the one asked for, the others in greys that
/// differ; a colour chosen by hand stays.
#[test]
fn bold_puts_one_series_in_colour() {
    let grey = |c: &str| {
        let v = |i: usize| i32::from_str_radix(&c[i..i + 2], 16).unwrap();
        (v(1) - v(5)).abs() < 24
    };
    let fills = |options: Value| -> Vec<String> {
        let rows = json!([["N", "Alpha", 1], ["N", "Beta", 2], ["N", "Gamma", 3]]);
        let prims = drawn("mekko", &json!({"rows": rows, "options": options}), 480.0, 320.0);
        let (legend, _) = split(&prims, &["Alpha", "Beta", "Gamma"]);
        legend
            .iter()
            .filter(|p| p["t"] == "rect")
            .map(|p| p["fill"].as_str().unwrap().to_string())
            .collect()
    };
    let one = |c: &[String]| c.iter().map(|c| !grey(c)).collect::<Vec<_>>();
    let first = fills(json!({"stylePreset": "bold"}));
    assert_eq!(one(&first), [true, false, false], "{first:?}");
    assert_ne!(first[1], first[2]);
    let asked = fills(json!({"stylePreset": "bold", "styleFocus": "beta"}));
    assert_eq!(one(&asked), [false, true, false], "{asked:?}");
    let chosen = fills(json!({"stylePreset": "bold", "color3": "#AA5500"}));
    assert_eq!(chosen[2], "#AA5500");
    let modern = fills(json!({}));
    assert_eq!(one(&modern), [true; 3], "{modern:?}");
}

fn rgb(c: &str) -> [f64; 3] {
    [1, 3, 5].map(|i| f64::from(u8::from_str_radix(&c[i..i + 2], 16).unwrap()))
}

fn hex(c: [f64; 3]) -> String {
    let [r, g, b] = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn inside(poly: &Value, x: f64, y: f64) -> bool {
    let q: Vec<(f64, f64)> = poly["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
        .collect();
    let mut odd = false;
    for (i, a) in q.iter().enumerate() {
        let b = q[(i + 1) % q.len()];
        if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
    }
    odd
}

/// The colour drawn at (x, y) by `under`, over `page`.
fn seen(under: &[Value], page: &str, x: f64, y: f64) -> String {
    let mut c = rgb(page);
    for p in under {
        let b = bounds(p);
        let hit = match p["t"].as_str().unwrap() {
            "rect" => b[0] <= x && x <= b[2] && b[1] <= y && y <= b[3],
            "circle" => (num(p, "cx") - x).hypot(num(p, "cy") - y) <= num(p, "r"),
            "poly" => inside(p, x, y),
            _ => false,
        };
        let Some(fill) = p["fill"].as_str().filter(|f| hit && f.len() == 7) else {
            continue;
        };
        let mut f = rgb(fill);
        if let Some(top) = p["grad"].as_str() {
            let t = ((y - b[1]) / (b[3] - b[1]).max(1.0)).clamp(0.0, 1.0);
            f = std::array::from_fn(|i| rgb(top)[i] + (f[i] - rgb(top)[i]) * t);
        }
        let o = p["opacity"].as_f64().unwrap_or(1.0);
        c = std::array::from_fn(|i| c[i] + (f[i] - c[i]) * o);
    }
    hex(c)
}

/// The look's own inks: a text of another colour has the one its user chose.
const INKS: [&str; 9] = [
    "#000000", "#FFFFFF", "#252423", "#CFCEC4", "#F0EFEC", "#5F5E5A", "#1F1E1C", "#555555", "#333333",
];

/// Every text the look inks has 4.5:1 on what is drawn under its middle.
#[test]
fn every_text_reads_on_what_is_under_it() {
    let mut looked = 0;
    let mut errors = Vec::new();
    let mut check = |name: &str, prims: &[Value], page: &str| {
        for (i, t) in prims.iter().enumerate() {
            let Some(ink) = t["fill"]
                .as_str()
                .filter(|c| t["t"] == "text" && INKS.contains(c))
            else {
                continue;
            };
            let b = bounds(t);
            let at = if num(t, "rotate") == 0.0 {
                ((b[0] + b[2]) / 2.0, num(t, "y"))
            } else {
                (num(t, "x"), num(t, "y"))
            };
            let under = seen(&prims[..i], page, at.0, at.1);
            looked += 1;
            if look::contrast(ink, &under) < 4.45 {
                errors.push(format!("{name}: {} {ink} on {under}", t["text"]));
            }
        }
    };
    let page = |theme: &Value| theme["background"].as_str().unwrap_or("#FFFFFF").to_string();
    // (a case whose user chose the ink of its texts or the colour behind the plot has what they chose)
    let chosen = |v: &Value| {
        let s = v.to_string();
        ["textColor", "plotArea", "plotColor", "\"text\":"]
            .iter()
            .any(|k| s.contains(k))
    };
    for (name, kind, input, w, h) in dressed() {
        if !chosen(&input) {
            let prims = drawn(kind, &input, w, h);
            check(&name, prims.as_array().unwrap(), &page(&input["theme"]));
        }
    }
    for preset in look::PRESETS {
        for theme in [Value::Null, night()] {
            for (name, kind, data, mut opts, w, h) in crate::bvis_tests::cases() {
                if chosen(&opts) {
                    continue;
                }
                if !opts.is_object() {
                    opts = json!({});
                }
                opts["style"] = json!({"preset": preset, "pills": true});
                opts["$theme"] = theme.clone();
                let got = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
                let prims = got.as_array().or(got["prims"].as_array()).unwrap();
                check(&format!("{name} {preset}"), prims, &page(&theme));
            }
            for (name, mut sp, data, w, h) in crate::spec_visual_tests::cases() {
                sp["style"] = json!({"preset": preset, "pills": true});
                if let (false, Ok(s)) = (chosen(&sp), spec::parse(&sp)) {
                    let prims = spec::layout_themed(&s, &spec::SpecData::from_json(&data), w, h, &theme);
                    let prims: Vec<Value> = prims.iter().map(spec::Prim::json).collect();
                    check(&format!("{name} {preset}"), &prims, &page(&theme));
                }
            }
        }
    }
    assert!(looked > 10_000, "{looked}");
    assert!(
        errors.is_empty(),
        "{} of {looked}:\n{}",
        errors.len(),
        errors[..errors.len().min(40)].join("\n")
    );
}

/// `c` in OKLab, as a reader with the colour-vision deficiency `m` sees it.
fn lab(c: &str, m: &[[f64; 3]; 3]) -> [f64; 3] {
    let mul = |m: &[[f64; 3]; 3], v: [f64; 3]| -> [f64; 3] {
        std::array::from_fn(|i| m[i].iter().zip(v).map(|(a, b)| a * b).sum())
    };
    let linear = rgb(c).map(|v| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let lms = mul(
        &[
            [0.4122214708, 0.5363325363, 0.0514459929],
            [0.2119034982, 0.6806995451, 0.1073969566],
            [0.0883024619, 0.2817188376, 0.6299787005],
        ],
        mul(m, linear).map(|v| v.clamp(0.0, 1.0)),
    );
    mul(
        &[
            [0.2104542553, 0.7936177850, -0.0040720468],
            [1.9779984951, -2.4285922050, 0.4505937099],
            [0.0259040371, 0.0782717662, -0.8086757660],
        ],
        lms.map(f64::cbrt),
    )
}

/// The data colours of the built-in light theme: a blue first, each 3:1 on the page, neighbours apart
/// for every reader (the simulations are Machado, Oliveira and Fernandes 2009, severity 1).
#[test]
fn the_light_theme_keeps_its_colours_apart() {
    let t = bicraft_visuals::builtin_theme("bicraft").unwrap();
    let t: Value = serde_json::from_str(t.json).unwrap();
    let colors: Vec<&str> = t["dataColors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    let [r, g, b] = rgb(colors[0]);
    assert!(b > g && b > r, "{}", colors[0]);
    let sights = [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ],
        [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ],
        [
            [1.255528, -0.076749, -0.178779],
            [-0.078411, 0.930809, 0.147602],
            [0.004733, 0.691367, 0.303900],
        ],
    ];
    for c in &colors {
        assert!(look::contrast(c, "#FFFFFF") >= 3.0, "{c}");
    }
    for pair in colors.windows(2) {
        for m in &sights {
            let (a, b) = (lab(pair[0], m), lab(pair[1], m));
            let far = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt() * 100.0;
            assert!(far >= 8.0, "{pair:?}: {far}");
        }
    }
}

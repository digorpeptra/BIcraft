//! BIcraft's own visuals from 120 x 80 pixels to a whole page (docs/dev/render.md "In a small place"), light and
//! dark, left to right and right to left, over the data of
//! `testsupport/own_sizes.rs` and in each visual's other modes: every one draws its data, no text
//! leaves the visual, lies over another or is hard to read, no cut name is a letter or two, and the
//! items without room are counted. The engine's `own_sizes_tests` hold the TypeScript to the same.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::chart_pack::table::Scroll;
use crate::own_sizes::{BVIS, Data, KINDS, SCROLLED, SIZES, TINY, input, modes, scroll_to, with_mode};
use crate::spec::{Prim, est};
use crate::{bvis, chart_pack, look, spec};

struct Drawn {
    prims: Vec<Prim>,
    /// The elements that belong to data, each with its primitive.
    hits: Vec<(Value, usize)>,
    scroll: Option<Scroll>,
    note: String,
}

fn draw(kind: &str, v: &Value, w: f64, h: f64) -> Drawn {
    if BVIS.contains(&kind) {
        let data = bvis::Data::from_json(&v["data"]);
        let (prims, u) = bvis::layout_units(kind, &data, &v["opts"], w, h).unwrap();
        let hits = u.hits.iter().map(|(k, p)| (json!({"unit": k}), *p)).collect();
        let note = u.cuts.note().unwrap_or_default();
        return Drawn {
            prims,
            hits,
            scroll: u.scroll,
            note,
        };
    }
    if kind == "spec" {
        let s = spec::parse(&v["spec"]).unwrap();
        let d = spec::SpecData::from_json(&v["data"]);
        let (prims, hits) = spec::layout_hits(&s, &d, w, h, &v["theme"]);
        let hits = hits
            .iter()
            .filter_map(|h| Some((json!({"row": h.row}), h.prim?)))
            .collect();
        return Drawn {
            prims,
            hits,
            scroll: None,
            note: String::new(),
        };
    }
    let o = chart_pack::layout(kind, v, w, h);
    let at = |h: &Value| h["prim"].as_u64().unwrap() as usize;
    Drawn {
        note: o.cuts.note().unwrap_or_default(),
        hits: o.hits.iter().map(|h| (h.clone(), at(h))).collect(),
        scroll: o.scroll.into_iter().next(),
        prims: o.prims,
    }
}

struct Case {
    name: String,
    kind: &'static str,
    data: Data,
    night: bool,
    w: f64,
    h: f64,
    out: Drawn,
}

/// Every visual at every size: over a light page from left to right, over a dark one from right to
/// left, and in its other modes; those that scroll, from their first item and from the middle.
fn cases() -> Vec<Case> {
    let mut l = Vec::new();
    for kind in KINDS {
        for d in Data::all() {
            let mut inputs = vec![
                ("light", false, input(kind, d, false, false)),
                ("dark, right to left", true, input(kind, d, true, true)),
            ];
            for (name, mode) in modes(kind) {
                let mut v = input(kind, d, false, false);
                with_mode(kind, &mut v, &mode);
                inputs.push((name, false, v));
            }
            if SCROLLED.contains(&kind) && d.items > 3 {
                // where a reader has scrolled them, by half
                for i in 0..inputs.len() {
                    let (name, night, mut v) = inputs[i].clone();
                    scroll_to(kind, &mut v, d.items / 2);
                    inputs.push((if name == "light" { "scrolled" } else { name }, night, v));
                }
            }
            for (name, night, v) in &inputs {
                for [w, h] in SIZES {
                    l.push(Case {
                        name: format!("{kind} ({name}) {w}x{h}, {}", d.label()),
                        kind,
                        data: d,
                        night: *night,
                        w,
                        h,
                        out: draw(kind, v, w, h),
                    });
                }
            }
        }
    }
    l
}

struct Text<'a> {
    at: usize,
    s: &'a str,
    fill: &'a str,
    /// Left, top, right, bottom, its width estimated as the layouts do.
    b: [f64; 4],
}

fn texts(prims: &[Prim]) -> Vec<Text<'_>> {
    let of = |(at, p): (usize, &'_ Prim)| {
        let Prim::Text {
            x,
            y,
            text,
            size,
            anchor,
            rotate,
            ..
        } = p
        else {
            return None;
        };
        let wide = est(text, *size);
        let from = match *anchor {
            "start" => 0.0,
            "end" => wide,
            _ => wide / 2.0,
        };
        let b = if *rotate == 0.0 {
            [x - from, y - size / 2.0, x - from + wide, y + size / 2.0]
        } else {
            [x - size / 2.0, y - wide / 2.0, x + size / 2.0, y + wide / 2.0]
        };
        Some((at, b))
    };
    let boxes: Vec<(usize, [f64; 4])> = prims.iter().enumerate().filter_map(of).collect();
    boxes
        .into_iter()
        .filter_map(|(at, b)| match &prims[at] {
            Prim::Text { text, fill, .. } => Some(Text { at, s: text, fill, b }),
            _ => None,
        })
        .collect()
}

fn in_polygon(points: &[(f64, f64)], x: f64, y: f64) -> bool {
    let n = points.len();
    (0..n).fold(false, |inside, i| {
        let ((xa, ya), (xb, yb)) = (points[i], points[(i + n - 1) % n]);
        inside != ((ya > y) != (yb > y) && x < (xb - xa) * (y - ya) / (yb - ya) + xa)
    })
}

/// The colour seen at a point of a page `page` under what is drawn after `prims`.
fn seen(prims: &[Prim], page: &str, x: f64, y: f64) -> String {
    prims.iter().fold(page.to_string(), |under, p| {
        let (fill, opacity) = match p {
            Prim::Rect {
                x: a,
                y: b,
                w,
                h,
                fill,
                opacity,
                ..
            } if (*a..=a + w).contains(&x) && (*b..=b + h).contains(&y) => (fill, *opacity),
            Prim::Circle {
                cx,
                cy,
                r,
                fill,
                opacity,
                ..
            } if (x - cx).hypot(y - cy) <= *r => (fill, *opacity),
            Prim::Poly {
                points,
                fill,
                opacity,
                ..
            } if in_polygon(points, x, y) => (fill, *opacity),
            _ => return under,
        };
        if fill.is_empty() {
            under
        } else {
            look::mix(&under, fill, opacity)
        }
    })
}

fn report(errors: &[String]) {
    let shown: Vec<&String> = errors.iter().step_by(errors.len() / 40 + 1).collect();
    assert!(errors.is_empty(), "{} errors: {shown:#?}", errors.len());
}

#[test]
fn own_visuals_draw_their_data_and_readable_texts_at_every_size() {
    let mut errors = Vec::new();
    for c in cases() {
        let (o, name) = (&c.out, &c.name);
        if o.hits.is_empty() {
            errors.push(format!("{name}: draws no data"));
        }
        if let Some((h, _)) = o.hits.iter().find(|(_, p)| *p >= o.prims.len()) {
            errors.push(format!("{name}: {h} is not drawn"));
        }
        let texts = texts(&o.prims);
        let page = if c.night { "#1B1A19" } else { "#FFFFFF" };
        for (i, t) in texts.iter().enumerate() {
            let [l, top, r, foot] = t.b;
            if l < -1.0 || top < -1.0 || r > c.w + 1.0 || foot > c.h + 1.0 {
                errors.push(format!("{name}: `{}` {:?} leaves the visual", t.s, t.b));
            }
            // (3 letters and the ellipsis; "+3" and numbers are whole)
            if t.s.ends_with('…') && t.s.chars().count() < 4 {
                errors.push(format!("{name}: `{}` names nothing", t.s));
            }
            // (lines of text stand 0.9 of their size apart at the least)
            let over = |u: &&Text<'_>| {
                l.max(u.b[0]) + 2.0 < r.min(u.b[2]) && top.max(u.b[1]) + 2.5 < foot.min(u.b[3])
            };
            if let Some(u) = texts.iter().take(i).find(over) {
                errors.push(format!("{name}: `{}` lies over `{}`", t.s, u.s));
            }
            for k in [0.1, 0.5, 0.9] {
                // (a word over a map has the colour of its halo around it)
                let under = match &o.prims[t.at] {
                    Prim::Text { font, .. } if !font.halo.is_empty() => font.halo.clone(),
                    _ => seen(&o.prims[..t.at], page, l + (r - l) * k, (top + foot) / 2.0),
                };
                if look::contrast(t.fill, &under) < 4.5 {
                    errors.push(format!("{name}: `{}` in {} on {under}", t.s, t.fill));
                    break;
                }
            }
            let covers = |p: &&Prim| {
                matches!(p, Prim::Rect { x, y, w, h, opacity, .. } if *opacity > 0.3
                    && l.max(*x) + 2.0 < r.min(x + w) && top.max(*y) + 2.0 < foot.min(y + h))
            };
            if let Some(p) = o.prims[t.at + 1..].iter().find(covers) {
                errors.push(format!("{name}: `{}` is under {p:?}", t.s));
            }
        }
    }
    report(&errors);
}

/// Under the smallest size a visual draws some of its data, or says in whole words that it has no
/// room, or counts the rows it does not draw.
#[test]
fn own_visuals_say_that_they_are_too_small() {
    let mut errors = Vec::new();
    let mut said = BTreeSet::new();
    for kind in KINDS {
        for d in Data::all() {
            let mut inputs = vec![("plain", input(kind, d, false, false))];
            for (name, mode) in modes(kind) {
                let mut v = input(kind, d, true, false);
                with_mode(kind, &mut v, &mode);
                inputs.push((name, v));
            }
            for (name, v) in &inputs {
                for [w, h] in TINY {
                    let o = draw(kind, v, w, h);
                    let name = format!("{kind} ({name}) {w}x{h}, {}", d.label());
                    let all = texts(&o.prims);
                    let words: Vec<&str> = all.iter().map(|t| t.s).collect();
                    let words = words.join(" ");
                    let marked = words.strip_prefix('+');
                    let counted =
                        marked.is_some_and(|n| n.is_empty() || n.replace(',', "").parse::<usize>().is_ok());
                    let whole = words == "Not enough room to draw." || words == "No values to draw.";
                    if o.hits.is_empty() && !counted && !whole {
                        errors.push(format!("{name}: draws no data and says `{words}`"));
                    }
                    if o.hits.is_empty() {
                        said.insert(if counted { "count" } else { "words" });
                        for t in &all {
                            if t.b[0] < 0.0 || t.b[1] < -1.0 || t.b[2] > w || t.b[3] > h + 1.0 {
                                errors.push(format!("{name}: `{}` {:?} leaves the visual", t.s, t.b));
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(said.len(), 2, "both the words and the count are seen: {said:?}");
    report(&errors);
}

/// The number the note says of `what`.
fn said(note: &str, what: &str) -> usize {
    note.split("; ")
        .find_map(|s| {
            s.strip_prefix(what)?
                .trim_start_matches(':')
                .trim()
                .replace(',', "")
                .parse()
                .ok()
        })
        .unwrap_or(0)
}

/// What is drawn and what the note counts make all the items, unless the visual scrolls.
#[test]
fn own_visuals_count_the_items_without_room() {
    let mut errors = Vec::new();
    for c in cases() {
        if c.data.mixed || c.out.scroll.is_some() {
            continue;
        }
        let of = |key: &str| -> usize {
            let l = c
                .out
                .hits
                .iter()
                .filter(|(h, _)| h["other"] != true && h["row"] != -1);
            l.map(|(h, _)| h[key].to_string())
                .filter(|k| k != "null")
                .collect::<BTreeSet<_>>()
                .len()
        };
        let left = |what: &str| said(&c.out.note, what);
        let seen = match c.kind {
            "bullet" | "dumbbell" | "box_plot" => of("unit") + left("Categories not drawn"),
            "gauge" => of("row") + left("Small multiples not drawn"),
            "waterfall" => of("row") + left("Steps grouped as Other"),
            "calendar" => of("day") + left("Days not drawn"),
            "mekko" => of("category") + left("Categories grouped as Other"),
            "org" => of("id"),
            // a density cell holds several rows
            "scatter" if c.name.contains("density") => {
                // (and a point far from the others, its own)
                let hits = c.out.hits.iter().map(|(h, _)| h);
                let own = |h: &Value| h["rows"].as_array().cloned().unwrap_or(vec![h["row"].clone()]);
                hits.filter(|h| h["row"] != -1 || h["rows"].is_array())
                    .flat_map(own)
                    .map(|r| r.to_string())
                    .collect::<BTreeSet<_>>()
                    .len()
            }
            "scatter" | "linearea" | "card" | "slicer" | "matrix" | "spec" => of("row"),
            // a node a link's end; a set, a bin: each sums its rows
            _ => continue,
        };
        if seen != c.data.items {
            errors.push(format!("{}: {seen} of {} ({})", c.name, c.data.items, c.out.note));
        }
    }
    report(&errors);
}

/// A mark keeps the colour it has on a whole page, whatever the size: what tells it from the
/// surface there does so in a small place.
#[test]
fn own_visuals_keep_their_marks_colours_in_small_places() {
    let mut errors = Vec::new();
    for kind in KINDS {
        for night in [false, true] {
            let d = Data {
                items: 3,
                long: false,
                mixed: false,
            };
            let v = input(kind, d, night, false);
            let fills = |[w, h]: [f64; 2]| -> BTreeSet<String> {
                let o = draw(kind, &v, w, h);
                let fill = |(_, p): &(Value, usize)| match o.prims.get(*p)? {
                    Prim::Rect { fill, opacity, .. }
                    | Prim::Circle { fill, opacity, .. }
                    | Prim::Poly { fill, opacity, .. } => Some(format!("{fill} {opacity}")),
                    _ => None,
                };
                o.hits.iter().filter_map(fill).collect()
            };
            let page = fills(SIZES[SIZES.len() - 1]);
            for size in SIZES {
                let new: Vec<String> = fills(size).difference(&page).cloned().collect();
                if !new.is_empty() {
                    errors.push(format!("{kind} {size:?}, night {night}: {new:?}"));
                }
            }
        }
    }
    report(&errors);
}

/// In a low and wide visual the legend stands beside the drawing, and says how many of its entries
/// have no row.
#[test]
fn a_low_visuals_legend_stands_aside_and_counts_the_rest() {
    let rows: Vec<Value> = (0..12).map(|i| json!(["a", format!("Series {i}"), 1])).collect();
    let o = chart_pack::layout("mekko", &json!({"rows": rows}), 420.0, 90.0);
    let all = texts(&o.prims);
    let named = all.iter().filter(|t| t.s.starts_with("Series")).count();
    let more = all
        .iter()
        .find_map(|t| t.s.strip_prefix('+')?.parse::<usize>().ok());
    assert!(
        named > 0 && more == Some(12 - named),
        "{named} named, {more:?} more"
    );
    let marks = o
        .hits
        .iter()
        .filter_map(|h| match &o.prims[h["prim"].as_u64()? as usize] {
            Prim::Rect { x, w, .. } => Some(x + w),
            _ => None,
        });
    let right = marks.fold(0.0, f64::max);
    assert!(
        all.iter()
            .filter(|t| t.s.starts_with("Series"))
            .all(|t| t.b[0] > right)
    );
}

/// A slope chart's name with just the room it takes keeps it: the sum of the widths, rounded, may
/// come out a hair under.
#[test]
fn a_name_that_fits_its_room_is_kept_whole() {
    for size in 8..=24 {
        let size = f64::from(size);
        for n in 1..=40 {
            let s = "n".repeat(n);
            let rest = est("50.50", size) + size * 0.55;
            let room = est(&format!("{s} 50.50"), size) - rest;
            assert_eq!(crate::room::name(&s, size, room), s, "{size}");
        }
    }
}

const CROWD: Data = Data {
    items: 300,
    long: false,
    mixed: true,
};

/// Each way a kind that scrolls lays its items out (a slope chart's lines share one room: it counts).
fn ways(kind: &str) -> Vec<(&'static str, Value)> {
    let mut l = vec![
        ("plain", input(kind, CROWD, false, false)),
        ("turned", input(kind, CROWD, true, true)),
    ];
    for (name, mode) in modes(kind).into_iter().filter(|(n, _)| *n != "slope") {
        let mut v = input(kind, CROWD, false, false);
        with_mode(kind, &mut v, &mode);
        l.push((name, v));
    }
    l
}

/// The items of a drawing, each with its primitives.
fn items(kind: &str, o: &Drawn) -> std::collections::BTreeMap<usize, Vec<usize>> {
    let mut l: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    let first = o.scroll.as_ref().map_or(0, |s| s.first);
    for (h, p) in &o.hits {
        let i = if kind == "gauge" {
            h["row"].as_u64().unwrap() as usize
        } else {
            first + h["unit"].as_u64().unwrap() as usize
        };
        l.entry(i).or_default().push(*p);
    }
    l
}

/// What a drawing's primitive measures along its values: its place and size across the scroll.
fn along(p: &Prim, across: bool) -> Vec<f64> {
    match p {
        Prim::Rect { x, y, w, h, .. } => {
            if across {
                vec![*y, *h]
            } else {
                vec![*x, *w]
            }
        }
        Prim::Line { x1, y1, x2, y2, .. } => {
            if across {
                vec![*y1, *y2]
            } else {
                vec![*x1, *x2]
            }
        }
        Prim::Circle { cx, cy, r, .. } => vec![if across { *cy } else { *cx }, *r],
        Prim::Path { points, .. } | Prim::Poly { points, .. } => {
            points.iter().map(|(x, y)| if across { *y } else { *x }).collect()
        }
        Prim::Text { .. } | Prim::Bands { .. } | Prim::Icon { .. } => Vec::new(),
    }
}

/// Every item is reached, and one item forward each item keeps its marks' lengths, the axis its values
/// and the legend its place: the scale is that of all the items.
#[test]
fn scrolled_items_are_all_reached_on_one_scale() {
    let mut errors = Vec::new();
    for kind in SCROLLED {
        for (way, v) in ways(kind) {
            for [w, h] in SIZES {
                let name = format!("{kind} ({way}) {w}x{h}");
                let at = |first: usize| {
                    let mut v = v.clone();
                    scroll_to(kind, &mut v, first);
                    draw(kind, &v, w, h)
                };
                let (start, end) = (at(0), at(CROWD.items));
                let (Some(a), Some(z)) = (&start.scroll, &end.scroll) else {
                    errors.push(format!("{name}: does not scroll"));
                    continue;
                };
                let one = at(a.per);
                let last = z.first + z.shown >= CROWD.items && z.first < CROWD.items;
                let next = one.scroll.as_ref().is_some_and(|s| s.first == a.per);
                // (a gauge without a value has its name alone)
                let seen = items(kind, &start).keys().next_back().copied().unwrap_or(0);
                if a.first != 0 || !last || !next || seen + 5 < a.shown {
                    errors.push(format!("{name}: {a:?}, then {z:?}, sees {seen}"));
                }
                if kind == "gauge" {
                    // each gauge has its own scale, read from its own row
                    continue;
                }
                let (from, to) = (items(kind, &start), items(kind, &one));
                for (i, l) in &from {
                    let Some(m) = to.get(i) else { continue };
                    let marks = |o: &Drawn, l: &[usize]| -> Vec<Vec<f64>> {
                        let l = l.iter().map(|p| along(&o.prims[*p], a.across));
                        l.filter(|v| !v.is_empty()).collect()
                    };
                    // (a label's line to its mark goes with its neighbours)
                    let (x, y) = (marks(&start, l), marks(&one, m));
                    let marks_kept = x.iter().filter(|p| y.contains(p)).count();
                    if marks_kept + 4 < x.len() || x.first() != y.first() {
                        errors.push(format!("{name}: item {i} is {x:?}, then {y:?}"));
                        break;
                    }
                }
                let own = |o: &Drawn| -> Vec<String> {
                    let names = |t: &Text<'_>| !t.s.contains("Item") && !t.s.starts_with("Categories");
                    let hits: BTreeSet<usize> = o.hits.iter().map(|h| h.1).collect();
                    let l = texts(&o.prims);
                    let l = l.iter().filter(|t| names(t) && !hits.contains(&t.at));
                    l.map(|t| format!("{} {:?}", t.s, t.b)).collect()
                };
                if own(&start) != own(&one) {
                    errors.push(format!("{name}: {:?}, then {:?}", own(&start), own(&one)));
                }
            }
        }
    }
    report(&errors);
}

/// The line under the drawing says which items are in view, of how many; a drawing no one scrolls has
/// no bar and counts what it leaves out.
#[test]
fn the_line_follows_the_scroll() {
    let mut errors = Vec::new();
    for kind in SCROLLED {
        for (way, mut v) in ways(kind) {
            if way == "usual range" {
                // (these gauges have no trend, which the line says beside)
                continue;
            }
            scroll_to(kind, &mut v, 120);
            for [w, h] in SIZES {
                let o = draw(kind, &v, w, h);
                let what = if kind == "gauge" {
                    "Small multiples"
                } else {
                    "Categories"
                };
                let Some(s) = &o.scroll else {
                    errors.push(format!("{kind} ({way}) {w}x{h}: no bar"));
                    continue;
                };
                let (a, b) = (s.first + 1, (s.first + s.shown).min(300));
                let want = format!("{what} {a}–{b} of 300");
                let line = texts(&o.prims).iter().any(|t| t.s == want);
                if o.note != want || s.first == 0 || (w >= 300.0 && !line) {
                    errors.push(format!("{kind} ({way}) {w}x{h}: {want}, not {}", o.note));
                }
                let mut still = v.clone();
                let o = if BVIS.contains(&kind) {
                    &mut still["opts"]
                } else {
                    &mut still
                };
                o["$still"] = json!(true);
                let o = draw(kind, &still, w, h);
                let drawn = items(kind, &o).len();
                let left = said(&o.note, &format!("{what} not drawn"));
                if o.scroll.is_some() || left == 0 || (kind != "gauge" && drawn + left != 300) {
                    errors.push(format!(
                        "{kind} ({way}) {w}x{h}, still: {drawn} drawn, {}",
                        o.note
                    ));
                }
            }
        }
    }
    report(&errors);
}

/// The Spec visual's small multiples in a small place: those drawn and those counted make them all.
#[test]
fn a_specs_small_multiples_without_room_are_counted() {
    let mut errors = Vec::new();
    for count in [3, 12, 30, 80] {
        let rows = 0..count * 2;
        let facets: Vec<String> = rows.clone().map(|i| format!("Panel {}", i / 2)).collect();
        let cats: Vec<String> = rows.clone().map(|i| format!("c{}", i % 2)).collect();
        let values: Vec<usize> = rows.map(|i| 10 + i).collect();
        let data = json!({"categories": cats, "values": [values], "facets": facets});
        for (way, mark) in [
            ("plain", json!({"type": "bar", "y": "value"})),
            (
                "legend",
                json!({"type": "bar", "y": "value", "color": {"field": "category"}}),
            ),
        ] {
            let s = spec::parse(&json!({"version": 1, "marks": [mark]})).unwrap();
            for [w, h] in SIZES {
                let name = format!("{count} ({way}) {w}x{h}");
                let d = spec::SpecData::from_json(&data);
                let ((prims, hits), _, _, left) = spec::laid_out(&s, &d, w, h, &json!({}));
                let drawn: BTreeSet<usize> = hits.iter().map(|h| h.row / 2).collect();
                let left = if left == 0 {
                    count - count.min(spec::MAX_PANELS)
                } else {
                    left
                };
                let said = texts(&prims).iter().any(|t| t.s.contains(&left.to_string()));
                if drawn.is_empty() || drawn.len() + left != count {
                    errors.push(format!("{name}: {} drawn, {left} left", drawn.len()));
                } else if left > 0 && w >= 200.0 && h >= 100.0 && !said {
                    errors.push(format!("{name}: {left} left in silence"));
                }
            }
        }
    }
    report(&errors);
}

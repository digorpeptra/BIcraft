//! BIcraft Ring (docs/formats/chart-pack.md "Ring"): each category's share of a total as a part of
//! a ring, or of a pie when the ring has no hole. The largest part first, from the top and
//! clockwise; the smallest past a number of parts are added up under Other. A second field splits
//! each part in a ring around; a third gives a ring for each of its values.
//! The Rust twin of `crates/engine/src/chart_pack/ring.ts`.
//!
//! Role: render visual

use std::f64::consts::PI;

use serde_json::{Value, json};

use super::multiples::{Cells, GAP, groups, put};
use super::waterfall::fmt_num;
use super::{
    Out, PAD, cell_label, cell_num, cell_text, compact, est, fill_at, highlighted, hl_num, lang_of, legend,
    legend_foot, legend_place, legend_row, legend_title, line, look_of, names_of, opt_bool, opt_color,
    opt_enum, opt_num, opt_text, options_of, other_ink, pct_label, places_of, poly, rows_of, text_in,
};
pub use crate::cuts::MAX_ROWS;
use crate::direction::Kept;
use crate::identity::{self, Mark};
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, mix, text_w};
use crate::named::Named;
use crate::side_legend;
use crate::spec::{Prim, TextOpts, dressed};
use crate::visual_words::word;
use crate::zones::Pass;

/// Most parts drawn, Other among them, and how many without the setting.
pub const MAX_PARTS: usize = 24;
pub const PARTS: usize = 8;
/// The parts with a colour setting of their own (`color1` … `color8`).
pub const COLORS: usize = 8;
/// Where the names and the figures are written, and which figures.
const PLACES: &[&str] = &["outside", "inside", "legend"];
const FIGURES: &[&str] = &["share", "value", "both", "none"];
const MIDDLES: &[&str] = &["total", "largest"];
/// The hole, in percent of the ring's radius.
const HOLE: f64 = 62.0;
/// The least radius of a ring.
const LEAST: f64 = 9.0;
/// The input cells of the field that splits each part in a ring around, and of the small multiples.
const AROUND: usize = 2;
const MULTIPLES: usize = 3;
/// The hole without the setting when there is a ring around, and how much of the band the inner ring takes.
const HOLE_OF_TWO: f64 = 40.0;
const INNER: f64 = 0.56;
/// What a line from a part to its name takes beside the ring.
const LEAD: f64 = 18.0;

type Pt = (f64, f64);

/// sin and cos of any angle from 0 to 4π, the same in both drawers to the last bit.
fn sin_cos(t: f64) -> Pt {
    // (no angle of a ring is as large: what is not one is the top)
    let mut t = if (0.0..=100.0).contains(&t) { t } else { 0.0 };
    while t >= 2.0 * PI {
        t -= 2.0 * PI;
    }
    if t > PI {
        let (s, c) = super::gauge::sin_cos(2.0 * PI - t);
        (-s, c)
    } else {
        super::gauge::sin_cos(t.max(0.0))
    }
}

/// The angle whose sine is `x`, for a small one.
fn small_asin(x: f64) -> f64 {
    let x2 = x * x;
    x * (1.0 + x2 / 6.0 * (1.0 + x2 * 9.0 / 20.0 * (1.0 + x2 * 25.0 / 42.0 * (1.0 + x2 * 49.0 / 72.0))))
}

/// A part of the ring: from angle `a0` to `a1` (0 at the top, clockwise), between radii `r0` and
/// `r1`, `half` pixels in from both its sides, its corners rounded by `round` pixels.
#[derive(Debug, Clone, Copy)]
struct Sector {
    c: Pt,
    a0: f64,
    a1: f64,
    r0: f64,
    r1: f64,
    half: f64,
    round: f64,
}

impl Sector {
    fn at(&self, r: f64, a: f64) -> Pt {
        let (s, c) = sin_cos(a);
        (self.c.0 + r * s, self.c.1 - r * c)
    }

    /// The whole ring: one part alone.
    fn whole(&self) -> bool {
        self.a1 - self.a0 >= 2.0 * PI - 1e-9
    }

    /// What the gap takes of the angle at radius `r`, on each side: a third of it at most.
    fn side(&self, r: f64) -> f64 {
        if self.whole() || r <= 0.0 {
            return 0.0;
        }
        small_asin((self.half / r).min(0.5)).min((self.a1 - self.a0) / 3.0)
    }

    /// The point `along` pixels from the start (or, `back`, from the end) at radius `r`.
    fn from(&self, r: f64, along: f64, back: bool) -> Pt {
        let d = self.side(r) + along / r.max(0.01);
        self.at(r, if back { self.a1 - d } else { self.a0 + d })
    }

    /// The points of the arc at radius `r`, `in_by` pixels in from both sides.
    fn arc(&self, r: f64, in_by: f64, back: bool) -> Vec<Pt> {
        let d = self.side(r) + in_by / r.max(0.01);
        let (a, b) = (self.a0 + d, self.a1 - d);
        let n = ((b - a) / (2.0 * PI) * 96.0).ceil().clamp(1.0, 96.0) as usize;
        (0..=n)
            .map(|i| {
                let i = if back { n - i } else { i };
                self.at(r, a + (b - a) * i as f64 / n as f64)
            })
            .collect()
    }

    /// The rounding there is room for.
    fn rounding(&self) -> f64 {
        if self.whole() {
            return 0.0;
        }
        let long = |r: f64| (self.a1 - self.a0 - 2.0 * self.side(r)) * r / 2.0;
        let r = self.round.min((self.r1 - self.r0) / 2.0).min(long(self.r1) * 0.9);
        let r = if self.r0 > 0.0 {
            r.min(long(self.r0) * 0.95)
        } else {
            r
        };
        r.max(0.0)
    }

    /// The part drawn in `fill`; the whole ring is an outline and its hole's, with no edge between them.
    fn prim(&self, fill: &str) -> Prim {
        let mut p = poly(&self.points(), fill, 1.0);
        if self.whole()
            && self.r0 > 0.0
            && let Prim::Poly { points, deco, .. } = &mut p
        {
            deco.hole = points.len() / 2;
        }
        p
    }

    fn points(&self) -> Vec<Pt> {
        let q = self.rounding();
        let mut out: Vec<Pt> = Vec::new();
        // a corner: from the side to the arc at the outside, from the arc to the side inside
        let corner = |out: &mut Vec<Pt>, outer: bool, back: bool| {
            for i in 0..=CORNER {
                let step = if back == outer { i } else { CORNER - i };
                // 0 on the arc, a quarter turn on the side
                let (s, c) = sin_cos(PI / 2.0 * step as f64 / CORNER as f64);
                let r = if outer {
                    self.r1 - q + q * c
                } else {
                    self.r0 + q - q * c
                };
                out.push(self.from(r, q - q * s, back));
            }
        };
        if q > 0.4 {
            corner(&mut out, true, false);
            let arc = self.arc(self.r1, q, false);
            out.extend(arc.iter().skip(1).take(arc.len().saturating_sub(2)));
            corner(&mut out, true, true);
        } else {
            out.extend(self.arc(self.r1, 0.0, false));
        }
        if self.r0 <= 0.0 {
            // a pie's part: its point is where its two sides meet
            if !self.whole() {
                let span = (self.a1 - self.a0) / 2.0;
                let far = (self.half / sin_cos(span).0.max(0.05)).min(self.r1 * 0.3);
                out.push(self.at(far, self.a0 + span));
            }
        } else if q > 0.4 {
            corner(&mut out, false, true);
            let arc = self.arc(self.r0, q, true);
            out.extend(arc.iter().skip(1).take(arc.len().saturating_sub(2)));
            corner(&mut out, false, false);
        } else {
            out.extend(self.arc(self.r0, 0.0, true));
        }
        out
    }

    /// Whether the box `b` is inside the part, `by` pixels in from its arcs.
    fn holds(&self, b: [f64; 4], by: f64) -> bool {
        let of = |a: f64| {
            let (s, c) = sin_cos(a);
            (s, -c)
        };
        let (u, v) = (of(self.a0), of(self.a1));
        let wide = self.a1 - self.a0 > PI;
        [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])]
            .into_iter()
            .all(|p| {
                let (x, y) = (p.0 - self.c.0, p.1 - self.c.1);
                let far = (x * x + y * y).sqrt();
                let (after, before) = (u.0 * y - u.1 * x >= 0.0, x * v.1 - y * v.0 >= 0.0);
                let between = self.whole() || if wide { after || before } else { after && before };
                between && far <= self.r1 - by && far >= self.r0 + by
            })
    }
}

/// Points of a rounded corner.
const CORNER: usize = 6;

/// A part: its name, its value, its first row (`None`: Other), how many categories it stands for and
/// its highlighted part.
#[derive(Clone)]
struct Part {
    /// The text that tells it from the others.
    key: String,
    name: String,
    value: f64,
    row: Option<usize>,
    /// Every row it adds up; Other's from the largest of its categories.
    rows: Vec<usize>,
    lit: Option<f64>,
}

/// The parts that the rows `of` give by the texts of their cell `cell`, in the order first seen, those without a
/// value above zero left out; how many values below zero there are, and whether there is a number at all.
fn grouped(input: &Value, rows: &[&[Value]], of: &[usize], cell: usize) -> (Vec<Part>, usize, bool) {
    let seen = of.iter().filter_map(|i| rows.get(*i));
    let (at, _) = places_of(seen.map(|r| cell_text(r.get(cell))), usize::MAX);
    let mut parts: Vec<Part> = Vec::new();
    let (mut negative, mut any) = (0, false);
    for &i in of {
        let Some(r) = rows.get(i) else { continue };
        let key = cell_text(r.get(cell));
        let Some(&n) = at.get(&key) else {
            continue;
        };
        if n == parts.len() {
            parts.push(Part {
                key,
                name: cell_label(input, cell, r.get(cell)),
                value: 0.0,
                row: Some(i),
                rows: Vec::new(),
                lit: None,
            });
        }
        let Some(p) = parts.get_mut(n) else { continue };
        p.rows.push(i);
        if let Some(v) = cell_num(r.get(1)) {
            any = true;
            if v > 0.0 {
                p.value += v;
            } else if v < 0.0 {
                negative += 1;
            }
        }
        if let Some(v) = hl_num(input, i).filter(|v| *v > 0.0) {
            p.lit = Some(p.lit.unwrap_or(0.0) + v);
        }
    }
    parts.retain(|p| p.value > 0.0 && p.value.is_finite());
    (parts, negative, any)
}

/// `parts` as they are drawn: the largest first or in the data's order, those past the number of parts one, Other,
/// the last. `like`: the order and the parts of another drawing, whose Other takes those it does not name.
fn arranged(input: &Value, mut parts: Vec<Part>, like: Option<&[String]>) -> Vec<Part> {
    let (o, lang) = (options_of(input), lang_of(input));
    let place = |p: &Part| like.and_then(|l| l.iter().position(|k| *k == p.key));
    let most = opt_num(o, "maxParts", 2.0, MAX_PARTS as f64, PARTS as f64).floor() as usize;
    let mut by_value: Vec<usize> = (0..parts.len()).collect();
    let of = |parts: &[Part], i: usize| parts.get(i).map_or(0.0, |p| p.value);
    by_value.sort_by(|a, b| of(&parts, *b).total_cmp(&of(&parts, *a)).then(a.cmp(b)));
    let rest: Vec<usize> = match like {
        Some(_) => by_value
            .into_iter()
            .filter(|i| parts.get(*i).is_some_and(|p| place(p).is_none()))
            .collect(),
        None if parts.len() > most => by_value.into_iter().skip(most - 1).collect(),
        None => Vec::new(),
    };
    let other = !rest.is_empty();
    if other {
        let mut sum = Part {
            key: String::new(),
            name: format!("{} ({})", word(lang, "Other"), rest.len()),
            value: 0.0,
            row: None,
            rows: Vec::new(),
            lit: None,
        };
        for p in rest.iter().filter_map(|i| parts.get(*i)) {
            sum.value += p.value;
            sum.rows.extend(&p.rows);
            if let Some(v) = p.lit {
                sum.lit = Some(sum.lit.unwrap_or(0.0) + v);
            }
        }
        // (thousands of categories: each asked once)
        let mut gone = vec![false; parts.len()];
        for i in &rest {
            if let Some(g) = gone.get_mut(*i) {
                *g = true;
            }
        }
        let mut each = gone.into_iter();
        parts.retain(|_| !each.next().unwrap_or(false));
        parts.push(sum);
    }
    let last = parts.len() - usize::from(other);
    if let Some(l) = parts.get_mut(..last) {
        // (a stable sort: ties stay in the data's order)
        if like.is_some() {
            l.sort_by_key(|p| place(p));
        } else if opt_enum(o, "sort", &["largest", "data"], "largest") == "largest" {
            l.sort_by(|a, b| b.value.total_cmp(&a.value));
        }
    }
    parts
}

/// The parts of every small multiple: one order and one colour for a category in all of them.
struct Common {
    keys: Vec<String>,
    names: Vec<String>,
    /// A colour for each, then Other's.
    colors: Vec<String>,
}

/// What is laid out: the whole visual, what its small multiples share, or one of these.
enum Whose<'a> {
    Visual,
    /// The ground and the legend.
    Shared,
    Multiple(&'a Common, &'a [usize]),
}

/// Lays out `{rows: [[category, value, around, multiples]], options}` in a `w`×`h` visual: a ring, or a grid of
/// them with a field in `multiples`.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let rows = rows_of(input, MAX_ROWS);
    let Some(groups) = groups(input, &rows, MULTIPLES) else {
        return one(input, (w, h), &Whose::Visual).0;
    };
    let (mut out, [ax, ay, aw, ah], common) = one(input, (w, h), &Whose::Shared);
    let Some(common) = common else { return out };
    let k = look_of(input);
    let band = k.name + 6.0;
    let cells = Cells::of(input, groups.len(), (aw, ah), band + 2.0 * (LEAST + PAD));
    cells.view.count_in(
        &mut out.cuts,
        "Small multiples not drawn: {0}",
        "Small multiples {0}–{1} of {2}",
    );
    for (j, (name, keep)) in groups.iter().skip(cells.view.first).take(cells.shown).enumerate() {
        let (x, y) = cells.at(j);
        let (x, y) = (ax + x, ay + y);
        let s = crate::room::name(name, k.name, cells.wide - 2.0 * PAD);
        if !s.is_empty() && cells.high >= band {
            out.prims.push(text_w(
                x + cells.wide / 2.0,
                y + 3.0 + k.name / 2.0,
                s,
                k.name,
                &k.label,
                "middle",
                0.0,
                600,
            ));
        }
        let (ring, ..) = one(
            input,
            (cells.wide, cells.high - band),
            &Whose::Multiple(&common, keep),
        );
        put(&mut out, ring, x, y + band);
    }
    let bar = cells.view.down(
        &mut out.prims,
        &k,
        "multiples",
        cells.high + GAP,
        [ax + aw, ay, ay + ah],
        [ax, ay, aw, ah],
    );
    out.scroll.extend(bar);
    // (what is drawn stays off the edges of the cells, but for a scroll bar)
    let right = if cells.view.bar { 0.0 } else { PAD };
    out.chart = Some([ax + PAD, ay, aw - PAD - right, ah]);
    out
}

/// One ring, or the ground and the legend of the small multiples, and what these leave of the visual.
fn one(input: &Value, (w, h): (f64, f64), whose: &Whose<'_>) -> (Out, [f64; 4], Option<Common>) {
    let o = options_of(input);
    let lang = lang_of(input);
    let k = look_of(input);
    let mut out = Out::default();
    let rows = rows_of(input, MAX_ROWS);
    let shown = highlighted(input);
    let all: Vec<usize> = (0..rows.len()).collect();
    let (of, like) = match whose {
        Whose::Multiple(c, keep) => (*keep, Some(c.keys.as_slice())),
        _ => (all.as_slice(), None),
    };
    let (parts, negative, any) = grouped(input, &rows, of, 0);
    let area = [0.0, 0.0, w, h];
    if like.is_none() {
        out.cuts.add("Negative values not drawn: {0}", negative);
        out.cuts.sums(input, rows.len() > 1);
    }
    let total = parts.iter().fold(0.0, |a, p| a + p.value);
    if parts.is_empty() || !total.is_finite() {
        if like.is_none() {
            out.cuts.nothing(any);
        }
        return (out, area, None);
    }
    let parts = arranged(input, parts, like);
    // each part split by the second field, in a ring around
    let two = rows.iter().any(|r| r.get(AROUND).is_some_and(|v| !v.is_null()));
    let around: Vec<Vec<Part>> = if two {
        let split = |p: &Part| arranged(input, grouped(input, &rows, &p.rows, AROUND).0, None);
        parts.iter().map(split).collect()
    } else {
        Vec::new()
    };
    let names: Vec<&str> = match whose {
        Whose::Multiple(c, _) => c.names.iter().map(String::as_str).collect(),
        _ => parts.iter().map(|p| p.name.as_str()).collect(),
    };
    let k = k.led_by(names);
    // the place of a part among those of every multiple, which its colour and its hatching follow
    let places: Vec<usize> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| match (like, p.row) {
            (Some(l), Some(_)) => l.iter().position(|k| *k == p.key).unwrap_or(l.len()),
            (Some(l), None) => l.len(),
            _ => i,
        })
        .collect();
    let by_name = Named::of(&k);
    let base = opt_color(o, "partFill", "");
    let colors: Vec<String> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if let Whose::Multiple(c, _) = whose {
                let own = places.get(i).and_then(|n| c.colors.get(*n));
                return own.cloned().unwrap_or_else(|| other_ink(&k));
            }
            let Some(row) = p.row else { return other_ink(&k) };
            let own = if base.is_empty() { k.color(i) } else { base.clone() };
            let own = if i < COLORS {
                opt_color(o, &format!("color{}", i + 1), &own)
            } else {
                own
            };
            fill_at(input, "colors.default", row as i64).unwrap_or_else(|| by_name.ink(&p.name, own))
        })
        .collect();
    if like.is_none() {
        k.push_card(&mut out.prims, w, h);
    }
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 24.0, k.value),
        &k.label,
    );
    let tg = text_in(input, "legend", k.name, &k.label);
    // the figure of a part
    let format = input
        .get("formats")
        .and_then(|l| l.get(1))
        .and_then(Value::as_str)
        .unwrap_or("");
    let greatest = parts.iter().fold(0.0f64, |a, p| a.max(p.value));
    let write = |v: f64, most: f64| {
        let plain = if format.trim().is_empty() {
            compact(v, None, lang)
        } else {
            fmt_num(v, format, lang)
        };
        // (the decimals of the labels are the shares': those of the values are their format's)
        if tl.units.is_none() {
            plain
        } else {
            super::unit_of(input, format, lang).label(&tl, v, most, lang, plain)
        }
    };
    let share = |v: f64| {
        let v = 100.0 * (v / total);
        // (a small part is no zero)
        pct_label(v, tl.decimals.unwrap_or(if v < 1.0 { 1 } else { 0 }), lang)
    };
    let figures = opt_enum(o, "labelFigures", FIGURES, "share");
    let figure = |p: &Part| match figures {
        "none" => String::new(),
        "value" => write(p.value, greatest),
        "both" => format!("{} ({})", write(p.value, greatest), share(p.value)),
        _ => share(p.value),
    };
    let named = opt_bool(o, "labelNames", true);
    let on = tl.shown(opt_bool(o, "showLabels", true)) && (named || figures != "none");
    let mut place = opt_enum(o, "labelPlace", PLACES, "outside");
    // the ring among its names, or the names in a legend when they leave it no room
    let (wn, wv) = (identity::wider(&k, "names"), identity::wider(&k, "values"));
    let (ns, vs) = name_and_value(&k, &tl);
    let high = ns.max(vs) * 1.3;
    let lines: Vec<(String, String)> = parts
        .iter()
        .map(|p| (if named { p.name.clone() } else { String::new() }, figure(p)))
        .collect();
    // the parts named beside the ring are those of the outer one
    let beside: Vec<(String, String)> = if two {
        let named_of = |p: &Part| (if named { p.name.clone() } else { String::new() }, figure(p));
        around.iter().flatten().map(named_of).collect()
    } else {
        lines.clone()
    };
    let widest = |of: &dyn Fn(&(String, String)) -> f64| beside.iter().fold(0.0f64, |a, l| a.max(of(l)));
    let widest = widest(&|l| est(&l.0, ns) * wn) + widest(&|l| figure_wide(&l.1, vs) * wv) + 6.0;
    let room = widest.min(w * 0.3) + LEAD;
    if k.pass == Pass::Chart && place == "outside" {
        // (its names are in a legend, in its own zone)
        place = "legend";
    }
    if !matches!(whose, Whose::Visual) {
        // (one legend names the parts of every multiple)
        place = "inside";
    }
    if on && place == "outside" {
        let r = ((w - 2.0 * PAD) / 2.0 - room).min((h - 2.0 * PAD) / 2.0 - high / 2.0);
        // half of what the ring would have alone, and a line for each part at a side
        if r < 0.5 * ((w.min(h) - 2.0 * PAD) / 2.0) || (beside.len() as f64 / 2.0).ceil() * high > h - PAD {
            place = "legend";
        }
    }
    let (mut ax, mut ay, mut aw, mut ah) = (0.0, 0.0, w, h);
    if tg.shown(true) && on && (place != "outside" || two) && like.is_none() {
        let def = legend_side(w, h);
        let at = legend_place(input, def, w, h);
        // (a figure beside each name: where it is not in the ring)
        let told = place == "legend" || (place == "outside" && two);
        // a name is cut before its figure is
        let written = |room: f64| -> Vec<String> {
            let size = tg.set.size;
            parts
                .iter()
                .zip(&lines)
                .map(|(p, l)| match (told, l.0.is_empty(), l.1.is_empty()) {
                    (true, false, false) => {
                        let after = format!("  {}", l.1);
                        match crate::room::name(&l.0, size, room - est(&after, size)) {
                            n if n.is_empty() => l.1.clone(),
                            n => n + &after,
                        }
                    }
                    (true, true, false) => l.1.clone(),
                    _ => p.name.clone(),
                })
                .collect()
        };
        if !at.is_empty() {
            let title = legend_title(input, 0);
            if k.pass == Pass::Key {
                let full = written(f64::INFINITY);
                let figures = |l: &(String, String)| told && !l.1.is_empty();
                let of = |(l, all): (&(String, String), String)| {
                    if figures(l) { l.0.clone() } else { all }
                };
                let names: Vec<String> = lines.iter().zip(full).map(of).collect();
                out.describe(&k, at, &title, &names, &colors, &tg, Key::Bar, &Ink::Hatch);
                if let Some(d) = &mut out.key {
                    d.round = true;
                    d.tails = lines
                        .iter()
                        .map(|l| match (figures(l), l.0.is_empty()) {
                            (false, _) => String::new(),
                            (_, true) => l.1.clone(),
                            _ => format!("  {}", l.1),
                        })
                        .collect();
                }
            }
            // a column stands beside the ring's middle, and may take what the ring leaves it
            let mut side_look = k.clone();
            side_look.align = side_look.align.or(Some(0.5));
            let all = written(f64::INFINITY);
            let wide = |w: f64| {
                let names = all.iter().map(String::as_str);
                side_legend::width(&k, &title, names, Key::Bar, tg.set.size, w)
            };
            let side = if side_legend::aside(at) {
                // (half of a visual no wider than high too, where the names are whole in it)
                let whole = wide(1e4);
                let most = if whole < side_legend::most(&k) {
                    (w - h).max(w / 2.0)
                } else {
                    w - h
                };
                wide(w).max(whole.min(most.floor()))
            } else {
                0.0
            };
            if side > 0.0 {
                let column = side_legend::Side {
                    place: at,
                    wide: side,
                    title: &title,
                    ink: &k.label,
                    key: Key::Bar,
                    first: super::table::whole(input.get("legendFirst"), 1_000_000, 0),
                };
                let names = written(side_legend::room(&k, side, Key::Bar.reach(&k)));
                let items = names
                    .iter()
                    .map(String::as_str)
                    .zip(colors.iter().map(String::as_str));
                out.legend = side_legend::draw(
                    &mut out.prims,
                    &side_look,
                    &column,
                    items,
                    &tg,
                    (w, h),
                    &Ink::Hatch,
                );
                out.beside(at, side);
            }
            aw -= side;
            // (the ring moves itself: what is read from right to left counts from its place)
            ax = out.moved.take().map_or(0.0, |m| m.1);
            if side == 0.0 {
                let row = legend_row(&k, &tg);
                let y = if at == "Bottom" {
                    legend_foot(&k, &tg, h)
                } else {
                    PAD + 4.0
                };
                legend(
                    &mut out,
                    input,
                    &k,
                    &title,
                    &written(140.0),
                    &colors,
                    PAD,
                    y,
                    w - PAD,
                    &tg,
                    Key::Bar,
                    &Ink::Hatch,
                );
                ah -= row;
                if at != "Bottom" {
                    ay = row;
                }
            }
        }
    }
    if let Whose::Shared = whose {
        let common = Common {
            keys: parts
                .iter()
                .filter(|p| p.row.is_some())
                .map(|p| p.key.clone())
                .collect(),
            names: parts.iter().map(|p| p.name.clone()).collect(),
            colors,
        };
        return (out, [ax, ay, aw, ah], Some(common));
    }
    // what the names beside the ring have
    let bounds = [ax, ay, ax + aw, ay + ah];
    if place == "outside" && on {
        ax += room;
        aw -= 2.0 * room;
        ay += high / 2.0;
        ah -= high;
    }
    let r1 = (aw.min(ah) - 2.0 * PAD) / 2.0;
    if r1.is_nan() || r1 < LEAST {
        return (out, area, None);
    }
    let c = (ax + aw / 2.0, ay + ah / 2.0);
    let from = out.prims.len();
    // an outline is drawn over the part's edge: the part is smaller by half of it
    let hole = opt_num(o, "innerRadius", 0.0, 95.0, if two { HOLE_OF_TWO } else { HOLE }) / 100.0;
    let r0 = if r1 * hole < 3.0 { 0.0 } else { r1 * hole };
    let edge = identity::outline_of(&k).min((r1 - r0) / 3.0) / 2.0;
    let gap = if parts.len() > 1 {
        opt_num(o, "gap", 0.0, 20.0, if k.minimal() { 1.0 } else { 2.0 }).min(r1 / 6.0)
    } else {
        0.0
    };
    let start = opt_num(o, "startAngle", 0.0, 360.0, 0.0) / 180.0 * PI;
    // the ring around takes the rest of the band, a gap after the inner one
    let outer = r1;
    let (r1, r2) = if two {
        let r = r0 + (r1 - r0) * INNER;
        (r - gap / 2.0, r + gap / 2.0)
    } else {
        (r1, r1)
    };
    let thick = r1 - r0;
    let round = match o
        .get("corner")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 100.0) / 100.0)
        .or_else(|| identity::rounding_of(&k))
    {
        Some(part) => part * thick / 2.0,
        None if k.rounded => 3.0,
        None => 0.0,
    };
    let mut before = 0.0;
    let sectors: Vec<Sector> = parts
        .iter()
        .map(|p| {
            let a0 = start + 2.0 * PI * (before / total);
            before += p.value;
            Sector {
                c,
                a0,
                a1: start + 2.0 * PI * (before / total),
                r0: if r0 > 0.0 { r0 + edge } else { 0.0 },
                r1: r1 - edge,
                half: gap / 2.0 + edge,
                round,
            }
        })
        .collect();
    let (mut subs, mut tints): (Vec<Sector>, Vec<String>) = Default::default();
    for ((l, s), color) in around.iter().zip(&sectors).zip(&colors) {
        let sum = l.iter().fold(0.0, |a, p| a + p.value);
        let mut before = 0.0;
        for (j, p) in l.iter().enumerate() {
            let a0 = s.a0 + (s.a1 - s.a0) * (before / sum);
            before += p.value;
            subs.push(Sector {
                a0,
                a1: s.a0 + (s.a1 - s.a0) * (before / sum),
                r0: r2 + edge,
                r1: outer - edge,
                round: round.min((outer - r2) / 2.0),
                ..*s
            });
            tints.push(mix(color, &k.surface, tint(j, l.len())));
        }
    }
    // the shadows lie under every part, not on the one before
    if identity::casts(&k) {
        for (s, c) in sectors.iter().zip(&colors).chain(subs.iter().zip(&tints)) {
            out.prims.push(s.prim(c).marked(Mark::Under));
        }
    }
    let inner = parts.iter().zip(&sectors).zip(&colors).zip(&places);
    let inner = inner.map(|(((p, s), c), n)| (p, s, c, *n, None));
    let owners = parts
        .iter()
        .zip(&places)
        .zip(&around)
        .flat_map(|((p, n), l)| l.iter().map(move |q| (q, p, *n)));
    let outer_ones = owners.zip(&subs).zip(&tints);
    let outer_ones = outer_ones.map(|(((q, p, n), s), c)| (q, s, c, n, Some(p)));
    for (p, s, color, i, of) in inner.chain(outer_ones) {
        let mut extra = json!({"part": i, "share": p.value / total, "value": p.value});
        if two {
            extra["rows"] = json!(p.rows);
        }
        if let Some(of) = of {
            extra["of"] = json!(of.name);
            extra["around"] = json!(p.name);
        }
        if p.row.is_none() {
            extra["other"] = json!(p.name);
            extra["rows"] = json!(p.rows);
        }
        let row = p.row.map_or(-1, |r| r as i64);
        out.hit(row, extra.clone());
        let drawn = s.prim(color).marked(Mark::Tile);
        if !shown {
            out.prims.push(drawn.inked(Ink::Hatch(i)));
            continue;
        }
        out.prims.push(crate::look::dim(drawn).inked(Ink::Empty));
        // the highlighted part from its start, over the dimmed one
        if let Some(v) = crate::look::part(p.value, p.lit) {
            let lit = Sector {
                a1: s.a0 + (s.a1 - s.a0) * (v / p.value),
                ..*s
            };
            out.hit(row, extra);
            out.prims
                .push(lit.prim(color).marked(Mark::Tile).inked(Ink::Hatch(i)));
        }
    }
    let alone = like.is_none();
    middle(
        &mut out,
        input,
        &k,
        &tl,
        &parts,
        (c, r0),
        (shown, alone),
        total,
        &write,
    );
    if on && place == "outside" {
        let named = if two { &subs } else { &sectors };
        outside(&mut out, &k, &tl, &beside, named, bounds, (outer, high));
    }
    if on && (place == "inside" || two) {
        // (the outer parts are named beside the ring, or as the inner ones)
        let all = lines.iter().zip(&sectors).zip(&colors);
        let more = beside.iter().zip(&subs).zip(&tints);
        let more = more.take(if place == "outside" { 0 } else { subs.len() });
        for ((l, s), color) in all.chain(more) {
            // the figure where the part is wide enough for it
            let t = if l.1.is_empty() { &l.0 } else { &l.1 };
            let wide = figure_wide(t, vs) * wv;
            let r = if s.r0 > 0.0 {
                (s.r0 + s.r1) / 2.0
            } else {
                s.r1 * 0.66
            };
            let p = s.at(r, (s.a0 + s.a1) / 2.0);
            let b = [p.0 - wide / 2.0, p.1 - vs / 2.0, p.0 + wide / 2.0, p.1 + vs / 2.0];
            if !t.is_empty() && s.holds(b, 2.0) {
                let ink = k.on(color, color);
                out.prims
                    .push(value_text(&k, &tl, p, t.clone(), vs, &ink, "middle"));
            }
        }
    }
    // read from right to left, the parts still go clockwise
    out.kept.push(Kept {
        from,
        to: out.prims.len(),
        cx: c.0,
    });
    (out, area, None)
}

/// How far part `j` of `n` around goes from its category's colour to the ground.
fn tint(j: usize, n: usize) -> f64 {
    0.25 + 0.4 * j as f64 / (n.max(2) - 1) as f64
}

/// Where the legend stands without the setting: beside the ring where its names are read there.
fn legend_side(w: f64, h: f64) -> &'static str {
    if w > h && w >= 240.0 { "Right" } else { "Bottom" }
}

/// The width of a figure: a percent sign is wider than a letter is taken to be.
fn figure_wide(s: &str, size: f64) -> f64 {
    est(s, size) + s.matches('%').count() as f64 * size * 0.31
}

/// The sizes of a part's name and of its figure: the reader's own size is that of both.
fn name_and_value(k: &Look, tl: &TextOpts) -> (f64, f64) {
    if tl.set.size == k.value {
        (k.name, k.value)
    } else {
        (tl.set.size, tl.set.size)
    }
}

/// A figure, in the weight of the look's values.
fn value_text(k: &Look, tl: &TextOpts, p: Pt, s: String, size: f64, ink: &str, anchor: &'static str) -> Prim {
    let mut t = dressed(text_w(p.0, p.1, s, size, ink, anchor, 0.0, k.value_weight()), tl);
    if let Prim::Text { font, .. } = &mut t {
        font.value = true;
    }
    t
}

/// A name, in the labels' font.
fn name_text(k: &Look, tl: &TextOpts, p: Pt, s: String, size: f64, anchor: &'static str) -> Prim {
    let mut t = dressed(text_w(p.0, p.1, s, size, &k.text, anchor, 0.0, 400), tl);
    if let Prim::Text { font, .. } = &mut t {
        font.value = false;
    }
    t
}

/// The figure in the middle and what it is, where the hole has the room.
#[allow(clippy::too_many_arguments)]
fn middle(
    out: &mut Out,
    input: &Value,
    k: &Look,
    tl: &TextOpts,
    parts: &[Part],
    (c, r0): (Pt, f64),
    (shown, alone): (bool, bool),
    total: f64,
    write: &dyn Fn(f64, f64) -> String,
) {
    let o = options_of(input);
    if !opt_bool(o, "middle", true) || r0 <= 0.0 {
        return;
    }
    let own = opt_text(o, "middleText", 200);
    let own = own.trim();
    let largest = parts
        .iter()
        .fold(None, |a: Option<&Part>, p| match a {
            Some(b) if p.value <= b.value => a,
            _ => Some(p),
        })
        .filter(|_| opt_enum(o, "middleFigure", MIDDLES, "total") == "largest");
    let (figure, name) = match largest {
        Some(p) => (
            pct_label(
                100.0 * (p.value / total),
                tl.decimals.unwrap_or(0),
                lang_of(input),
            ),
            p.name.clone(),
        ),
        None => {
            // under another visual's selection, what is highlighted
            let v = if shown {
                parts
                    .iter()
                    .fold(0.0, |a, p| a + p.lit.unwrap_or(0.0).min(p.value))
            } else {
                total
            };
            // (each small multiple has its own name already)
            let name = if alone {
                names_of(input, &[1])
            } else {
                String::new()
            };
            (write(v, total), name)
        }
    };
    let name = if own.is_empty() { name } else { own.to_string() };
    let (wn, wv) = (identity::wider(k, "names"), identity::wider(k, "values"));
    // the width of the hole where the figure stands
    let wide = 2.0 * r0 * 0.82;
    let size = (wide / (figure_wide(&figure, 1.0) * wv).max(0.1))
        .min(r0 * 0.56)
        .min(72.0)
        .floor();
    if size < 9.0 {
        return;
    }
    // (the word is written smaller before it is cut)
    let room = 2.0 * r0 * 0.66 / wn;
    let ns = crate::room::name_size(&name, k.name.min(size), room);
    let below = crate::room::name(&name, ns, room);
    let two = !below.is_empty() && size / 2.0 + ns * 1.5 <= r0 * 0.7;
    let up = if two { ns * 0.62 } else { 0.0 };
    let ink = &tl.set.color;
    out.prims
        .push(value_text(k, tl, (c.0, c.1 - up), figure, size, ink, "middle"));
    if two {
        let y = c.1 - up + size * 0.5 + ns * 0.75;
        out.prims.push(name_text(k, tl, (c.0, y), below, ns, "middle"));
    }
}

/// The names and figures beside the ring, each at the end of a line from its part: those of a side
/// one under the other, the smallest left out where they have no room.
#[allow(clippy::too_many_arguments)]
fn outside(
    out: &mut Out,
    k: &Look,
    tl: &TextOpts,
    lines: &[(String, String)],
    sectors: &[Sector],
    [x0, y0, x1, y1]: [f64; 4],
    (r1, high): (f64, f64),
) {
    let (ns, vs) = name_and_value(k, tl);
    let (wn, wv) = (identity::wider(k, "names"), identity::wider(k, "values"));
    let ink = crate::look::mix(&k.text, &k.surface, 0.35);
    for right in [true, false] {
        // (the part, where its line starts, its height)
        let mut l: Vec<(usize, Pt, f64)> = sectors
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let m = (s.a0 + s.a1) / 2.0;
                let p = s.at(r1 + 2.0, m);
                ((p.0 >= s.c.0) == right).then(|| (i, p, s.at(r1 + 10.0, m).1))
            })
            .collect();
        let most = ((y1 - y0 - 2.0) / high).floor().max(0.0) as usize;
        while l.len() > most {
            let small = l
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    let span = |i: usize| sectors.get(i).map_or(0.0, |s| s.a1 - s.a0);
                    span(a.1.0).total_cmp(&span(b.1.0)).then(b.0.cmp(&a.0))
                })
                .map(|(n, _)| n);
            let Some(n) = small else { break };
            l.remove(n);
        }
        l.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
        // each at least a line under the one before, then up from the foot
        let mut top = y0 + 1.0 + high / 2.0;
        for x in &mut l {
            x.2 = x.2.max(top);
            top = x.2 + high;
        }
        let mut foot = y1 - 1.0 - high / 2.0;
        for x in l.iter_mut().rev() {
            x.2 = x.2.min(foot);
            foot = x.2 - high;
        }
        let way = if right { 1.0 } else { -1.0 };
        // the figures of a side stand in one column, the names beside it
        let column = l
            .iter()
            .filter_map(|x| lines.get(x.0))
            .fold(0.0f64, |a, x| a.max(figure_wide(&x.1, vs) * wv));
        for (i, p, y) in l {
            let (Some(line_), Some(s)) = (lines.get(i), sectors.get(i)) else {
                continue;
            };
            let elbow = s.c.0 + way * (r1 + LEAD - 8.0);
            let x = elbow + way * 6.0;
            let room = if right { x1 - 2.0 - x } else { x - x0 - 2.0 };
            let figure = &line_.1;
            let after = if column > 0.0 { column + 6.0 } else { 0.0 };
            let name = crate::room::name(&line_.0, ns, (room - after).max(0.0) / wn);
            if name.is_empty() && (figure.is_empty() || column > room) {
                continue;
            }
            out.prims.push(line(p.0, p.1, elbow, y, &ink, 1.0));
            out.prims.push(line(elbow, y, elbow + way * 3.0, y, &ink, 1.0));
            let (xv, xn) = (x, x + way * after);
            let anchor = if right { "start" } else { "end" };
            if !name.is_empty() {
                out.prims.push(name_text(k, tl, (xn, y), name, ns, anchor));
            }
            if !figure.is_empty() {
                out.prims.push(value_text(
                    k,
                    tl,
                    (xv, y),
                    figure.clone(),
                    vs,
                    &tl.set.color,
                    anchor,
                ));
            }
        }
    }
}

/// What each of `rows` has besides its part, for the one that stands out: its value, and its colour
/// in the legend.
pub(super) fn rows_of_parts(out: &Out, rows: &mut [identity::Row]) {
    for r in rows {
        let mine = |h: &&Value| h.get("row").and_then(Value::as_u64) == u64::try_from(r.row).ok();
        let Some(h) = out.hits.iter().find(mine) else {
            continue;
        };
        r.value = h.get("value").and_then(Value::as_f64);
        let part = h
            .get("part")
            .and_then(Value::as_u64)
            .and_then(|p| usize::try_from(p).ok());
        r.with = (0..out.prims.len())
            .filter(|i| {
                out.prims
                    .get(*i)
                    .is_some_and(|p| p.mark() == Mark::Swatch && part.map(Ink::Hatch) == Some(p.ink()))
            })
            .collect();
    }
}

/// The categories of Other its tooltip names, the largest first.
const NAMED: usize = 5;

/// What each part selects and says, as ring_visual.ts `point` does.
pub(super) fn targets(
    out: &Out,
    ds: &crate::data::Dataset,
    ctx: &crate::data::Ctx<'_>,
) -> Vec<crate::own_hits::Target> {
    use crate::own_hits::{Target, num_text, role_col, tip_line, word};
    let whole = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let (category, value) = (role_col(ds, "category"), role_col(ds, "value"));
    let (around, multiple) = (role_col(ds, "around"), role_col(ds, "multiples"));
    let name = |c: Option<usize>, en: &'static str| {
        c.and_then(|c| ds.cols.get(c))
            .map(|c| c.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| word(ctx, en))
    };
    let pct = crate::fmt::ColFmt {
        fmt: "0.0%".into(),
        kind: String::new(),
        data_type: "double".into(),
    };
    out.hits
        .iter()
        .filter_map(|h| {
            let prim = h.get("prim").and_then(whole)?;
            let row = h.get("row").and_then(whole);
            // (Other stands for the rows of each category it adds up)
            let of_other = h.get("rows").and_then(Value::as_array).into_iter().flatten();
            let of_other: Vec<usize> = of_other.filter_map(whole).collect();
            let text = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let sum = || {
                let v = h.get("value").and_then(Value::as_f64).unwrap_or(f64::NAN);
                (name(value, "Value"), num_text(ds, value, v, ctx))
            };
            let mut tip = match (row, h.get("other").and_then(Value::as_str)) {
                _ if h.get("around").is_some() => vec![
                    (name(category, "Category"), text("of")),
                    (name(around, "Around"), text("around")),
                    sum(),
                ],
                // (a part split around, or repeated in a multiple, stands for several rows)
                (Some(r), _) if around.is_some() => {
                    let mut t = tip_line(ds, category, r, ctx);
                    t.push(sum());
                    t
                }
                (Some(r), _) => {
                    let mut t = tip_line(ds, category, r, ctx);
                    t.extend(tip_line(ds, value, r, ctx));
                    t
                }
                (None, other) => vec![
                    (name(category, "Category"), other.unwrap_or_default().to_string()),
                    sum(),
                ],
            };
            let first = row.or_else(|| of_other.first().copied());
            if let (Some(c), Some(r)) = (multiple, first) {
                tip.splice(0..0, tip_line(ds, Some(c), r, ctx));
            }
            if let Some(s) = h.get("share").filter(|s| s.is_number()) {
                let s = crate::fmt::fmt_cell(s, Some(&pct), &ctx.loc, false);
                tip.push((word(ctx, "Share of the total"), s));
            }
            if let Some(r) = row {
                tip.extend(super::tooltip_lines(ds, r, ctx));
            }
            let named = if h.get("other").is_some() { NAMED } else { 0 };
            for r in of_other.iter().take(named) {
                let cell = |c: Option<usize>| crate::own_hits::cell_text(ds, c?, *r, ctx);
                tip.extend(cell(category).zip(cell(value)));
            }
            Some(Target {
                rows: if of_other.is_empty() {
                    row.into_iter().collect()
                } else {
                    of_other
                },
                prims: vec![prim],
                tip,
                ..Target::default()
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "ring_tests.rs"]
mod tests;

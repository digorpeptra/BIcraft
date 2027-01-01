//! BIcraft Venn (docs/formats/chart-pack.md "Venn diagram"): two to four sets read from an
//! item and set membership table, drawn as fixed overlapping circles, or four ellipses (the layout does not depend
//! on the counts, so it never moves; two sets can be drawn area-proportional) with the count of
//! items in each region; five sets or more as a combination matrix (the eight largest sets, a
//! column per combination of sets holding items). The Rust twin of
//! `crates/engine/src/chart_pack/venn.ts`.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    Out, PAD, cell_label, cell_text, circle, est, fit, lang_of, legend, legend_aside, legend_foot,
    legend_place, legend_row, legend_title, line, look_of, opt_bool, opt_color, opt_enum, opt_num,
    options_of, outlined, poly, rows_of, text, text_in,
};
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::Look;
use crate::named::Named;
use crate::spec::{Prim, dressed, fmt_fixed, local_num, r2, unit_text};
use crate::visual_words;

/// A polyline (a four-set ellipse's edge).
fn path_p(points: &[(f64, f64)], stroke: &str, width: f64) -> Prim {
    Prim::Path {
        points: points.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(),
        stroke: stroke.to_string(),
        width: r2(width),
        ink: Ink::Plain,
    }
}

/// Most membership rows read.
pub use crate::cuts::MAX_ROWS;

/// Most sets the combination matrix draws (five sets or more).
pub const MATRIX_SETS: usize = 8;
/// The smallest size of a count.
const SMALLEST: f64 = 8.0;
/// Most combinations (columns) the matrix draws.
pub const MATRIX_COMBOS: usize = 40;

/// The note of what is left out: `more` sets, `cut` combinations.
fn left_out(more: usize, cut: usize, lang: &str) -> String {
    let mut parts = Vec::new();
    match more {
        0 => {}
        1 => parts.push(visual_words::word(lang, "1 more set not drawn").to_string()),
        n => parts.push(visual_words::fill(
            lang,
            "{0} more sets not drawn",
            &[&local_num(&fmt_fixed(n as f64, 0), lang)],
        )),
    }
    match cut {
        0 => {}
        1 => parts.push(visual_words::word(lang, "1 more combination not drawn").to_string()),
        n => parts.push(visual_words::fill(
            lang,
            "{0} more combinations not drawn",
            &[&n.to_string()],
        )),
    }
    parts.join("; ")
}

/// The same for the visual's note.
fn left_cuts(cuts: &mut crate::cuts::Cuts, more: usize, cut: usize) {
    for (n, one, many) in [
        (more, "1 more set not drawn", "{0} more sets not drawn"),
        (
            cut,
            "1 more combination not drawn",
            "{0} more combinations not drawn",
        ),
    ] {
        match n {
            0 => {}
            1 => cuts.drawn(one, &[1]),
            n => cuts.drawn(many, &[n]),
        }
    }
}

/// The regions whose count has no place in small circles.
fn left_counts(cuts: &mut crate::cuts::Cuts, n: usize) {
    let one = n == 1;
    cuts.add(
        if one {
            "1 more combination not drawn"
        } else {
            "{0} more combinations not drawn"
        },
        n,
    );
}

/// Five sets or more as a combination matrix (docs/formats/chart-pack.md "Venn diagram"): the
/// eight largest sets as rows (name, size bar), each combination of sets that holds items as a
/// column (its bar, its count, a dot per set, filled for the sets it is in), largest first.
#[allow(clippy::too_many_arguments)]
fn matrix(
    sets: &[VennSet],
    colors: &[String; 4],
    lk: &crate::look::Look,
    o: &Value,
    tl: &crate::spec::TextOpts,
    tg: &crate::spec::TextOpts,
    show_counts: bool,
    lang: &'static str,
    w: f64,
    h: f64,
) -> Out {
    let mut out = Out::default();
    // the eight largest sets (ties: the first seen), in the order they were seen
    let mut ranked: Vec<usize> = (0..sets.len()).collect();
    ranked.sort_by(|a, b| {
        let n = |i: &usize| sets.get(*i).map_or(0, |s| s.items.len());
        n(b).cmp(&n(a)).then(a.cmp(b))
    });
    let mut drawn: Vec<usize> = ranked.into_iter().take(MATRIX_SETS).collect();
    drawn.sort_unstable();
    let more = sets.len() - drawn.len();
    let n = drawn.len();
    let mut masks: HashMap<&str, usize> = HashMap::new();
    for (j, &d) in drawn.iter().enumerate() {
        if let Some(s) = sets.get(d) {
            for item in &s.items {
                *masks.entry(item.as_str()).or_insert(0) |= 1 << j;
            }
        }
    }
    let mut counts = vec![0usize; 1 << MATRIX_SETS];
    for m in masks.values() {
        if let Some(c) = counts.get_mut(*m) {
            *c += 1;
        }
    }
    // the combinations holding items, largest first (ties: the smaller mask)
    let mut combos: Vec<(usize, usize)> = counts
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, c)| **c > 0)
        .map(|(m, c)| (m, *c))
        .collect();
    combos.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let color = |j: usize| colors.get(j).cloned().unwrap_or_else(|| lk.color(j));
    let names: Vec<String> = drawn
        .iter()
        .filter_map(|d| sets.get(*d).map(|s| s.name.clone()))
        .collect();
    let sizes: Vec<usize> = drawn
        .iter()
        .filter_map(|d| sets.get(*d).map(|s| s.items.len()))
        .collect();
    lk.push_card(&mut out.prims, w, h);
    let ns = tg.set.size;
    let (ax, aw, ay) = (PAD, w - 2.0 * PAD, PAD + 2.0);
    // the names' column, the sizes' bars, then the combinations' columns
    let widest = names.iter().map(|s| est(s, ns)).fold(0.0, f64::max);
    let lw = (widest + 6.0).min(aw * 0.3);
    let sw = (aw * 0.15).min(60.0);
    let mx = ax + lw + sw + 6.0;
    let avail = ax + aw - mx;
    let fits = if avail > 0.0 {
        (avail / 12.0).floor() as usize
    } else {
        0
    };
    let shown = combos.len().min(fits).min(MATRIX_COMBOS);
    let cut = combos.len() - shown;
    let note = left_out(more, cut, lang);
    left_cuts(&mut out.cuts, more, cut);
    if !note.is_empty() {
        out.prims
            .push(text(PAD, h - PAD - 6.0, note, lk.tick, &lk.text, "start"));
    }
    let ah = h - ay - PAD - if more > 0 || cut > 0 { 14.0 } else { 0.0 };
    if shown == 0 || n == 0 || ah < 40.0 {
        return out;
    }
    let rh = (ah * 0.55 / n as f64).min(18.0);
    let my = ay + ah - rh * n as f64;
    let size = tl.set.size;
    let bt = ay + if show_counts { size + 4.0 } else { 0.0 };
    let bb = my - 4.0;
    if bb - bt < 8.0 {
        return out;
    }
    let cw = (avail / shown as f64).min(28.0);
    let most = combos.first().map_or(1, |c| c.1).max(1) as f64;
    let row_y = |j: usize| my + rh * (j as f64 + 0.5);
    let combo = opt_color(o, "comboColor", &lk.text);
    let empty_dot = opt_color(o, "emptyDotColor", &lk.grid);
    for (c, (m, count)) in combos.iter().take(shown).enumerate() {
        let xc = mx + cw * (c as f64 + 0.5);
        let bw = cw * 0.6;
        let bh = *count as f64 / most * (bb - bt);
        let y = bb - bh;
        out.hit(-1, json!({"region": m, "n": count}));
        out.prims
            .push(outlined(lk.bar(xc - bw / 2.0, y, bw, bh, &combo, "b"), o, lk));
        if show_counts {
            let s = unit_text(
                tl,
                *count as f64,
                most,
                lang,
                local_num(&fmt_fixed(*count as f64, 0), lang),
            );
            let t = lk.value_label(&mut out.prims, xc, y, s, 'n', 7.0, size);
            if let Some(q) = out.prims.get_mut(t) {
                *q = dressed(q.clone(), tl);
            }
            out.hit_at(-1, t, json!({"region": m, "n": count}));
        }
        // the dots: a line from the first set of the combination to its last, then a dot per set
        let inside: Vec<usize> = (0..n).filter(|j| m & (1 << j) != 0).collect();
        if let (Some(&a), Some(&b)) = (inside.first(), inside.last())
            && b > a
        {
            out.prims.push(line(xc, row_y(a), xc, row_y(b), &combo, 2.0));
        }
        let r = rh.min(cw) * 0.3;
        for j in 0..n {
            if m & (1 << j) != 0 {
                out.prims.push(lk.dot(xc, row_y(j), r, &color(j), 1.0));
            } else {
                out.prims.push(circle(xc, row_y(j), r, &empty_dot, 1.0));
            }
        }
    }
    // the names in the height of their rows: smaller, then one row in two, in three…
    let row = rh / 1.15;
    let (ns, every) = match row < ns && !lk.earlier {
        true => (row.max(SMALLEST), (SMALLEST / row).ceil().max(1.0) as usize),
        false => (ns, 1),
    };
    // a row per set: its name and a bar of its size, which select the set
    let biggest = sizes.iter().copied().max().unwrap_or(1).max(1) as f64;
    for (j, &d) in drawn.iter().enumerate() {
        let Some(s) = sets.get(d) else { continue };
        let y = row_y(j);
        if j % every == 0 {
            let name = fit(&s.name, ns, lw - 5.5);
            out.prims
                .push(dressed(text(ax + lw - 4.0, y, name, ns, &lk.text, "end"), tg));
        }
        let bw = s.items.len() as f64 / biggest * (sw - 4.0);
        out.hit(d_first(s), json!({"set": j, "n": s.items.len()}));
        let bar = lk.bar(ax + lw, y - rh * 0.3, bw, rh * 0.6, &color(j), "l");
        out.prims.push(outlined(bar, o, lk));
    }
    out
}

/// The first row of a set (its hit's row).
fn d_first(s: &VennSet) -> i64 {
    i64::try_from(s.first).unwrap_or(-1)
}

/// Where the sets are drawn: the circles' radii and centres, or the ellipses' outlines, and the
/// counts' points by region (bit j: drawn set j).
struct Shapes {
    rs: Vec<f64>,
    cs: Vec<(f64, f64)>,
    at: [Option<(f64, f64)>; 16],
    ellipses: Vec<Vec<(f64, f64)>>,
}

impl Shapes {
    /// The leftmost and the rightmost point.
    fn sides(&self) -> (f64, f64) {
        let circles = self.cs.iter().zip(&self.rs).flat_map(|(c, r)| [c.0 - r, c.0 + r]);
        let all = circles.chain(self.ellipses.iter().flatten().map(|p| p.0));
        all.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
            (a.min(x), b.max(x))
        })
    }

    fn size(&self) -> f64 {
        let (a, b) = self.sides();
        b - a
    }

    /// The sets as far right as they must go to leave the box `row` free; `None` when that is past
    /// `right`.
    fn beside(mut self, row: [f64; 4], right: f64) -> Option<Self> {
        let slack = right - self.sides().1;
        let free = |by: f64| {
            let near = |x: f64, y: f64| (x.clamp(row[0], row[2]) - x, y.clamp(row[1], row[3]) - y);
            self.cs.iter().zip(&self.rs).all(|(c, r)| {
                let (dx, dy) = near(c.0 + by, c.1);
                dx * dx + dy * dy >= r * r
            }) && self
                .ellipses
                .iter()
                .flatten()
                .all(|p| near(p.0 + by, p.1) != (0.0, 0.0))
        };
        let by = (0..500)
            .map(|i| f64::from(i) * 4.0)
            .take_while(|by| *by <= slack)
            .find(|by| free(*by))?;
        for p in self.cs.iter_mut().chain(self.ellipses.iter_mut().flatten()) {
            p.0 += by;
        }
        for p in self.at.iter_mut().flatten() {
            p.0 += by;
        }
        Some(self)
    }
}

struct VennSet {
    name: String,
    first: usize,
    items: HashSet<String>,
}

/// The area of the overlap of two circles of radii `a` and `b` whose centres are `d` apart.
fn lens(a: f64, b: f64, d: f64) -> f64 {
    let ca = ((d * d + a * a - b * b) / (2.0 * d * a)).clamp(-1.0, 1.0);
    let cb = ((d * d + b * b - a * a) / (2.0 * d * b)).clamp(-1.0, 1.0);
    let k = ((-d + a + b) * (d + a - b) * (d - a + b) * (d + a + b)).max(0.0);
    a * a * ca.acos() + b * b * cb.acos() - 0.5 * k.sqrt()
}

/// The distance between the centres of two circles of radii `a` and `b` whose overlap has the
/// area π·`ab` (60 halvings): touching when `ab` is 0, one inside the other when it is the
/// smaller circle's whole area.
pub fn apart(a: f64, b: f64, ab: f64) -> f64 {
    let mut lo = (a - b).abs();
    let mut hi = a + b;
    if ab <= 0.0 {
        return hi;
    }
    if ab >= (a * a).min(b * b) {
        return lo;
    }
    let target = std::f64::consts::PI * ab;
    for _ in 0..60 {
        let d = (lo + hi) / 2.0;
        if lens(a, b, d) > target {
            lo = d;
        } else {
            hi = d;
        }
    }
    (lo + hi) / 2.0
}

/// The four-set layout (BIcraft's own, docs/formats/chart-pack.md "Venn diagram"): four equal
/// ellipses of semi-axes [`ELLIPSE_A`] and [`ELLIPSE_B`] at 45°, the first and last centred at
/// (∓[`ELLIPSE_U`], [`ELLIPSE_V`]) leaning in, the middle two crossed at the origin, y down.
pub const ELLIPSE_A: f64 = 1.43;
pub const ELLIPSE_B: f64 = 0.68;
pub const ELLIPSE_U: f64 = 0.33;
pub const ELLIPSE_V: f64 = 0.38;

/// Each four-set ellipse's centre and lean (+1: its long axis down to the right).
pub const ELLIPSES: [(f64, f64, f64); 4] = [
    (-ELLIPSE_U, ELLIPSE_V, 1.0),
    (0.0, 0.0, 1.0),
    (0.0, 0.0, -1.0),
    (ELLIPSE_U, ELLIPSE_V, -1.0),
];

/// The count's point of each of the fifteen regions of four sets (index: the mask of its sets,
/// bit j for drawn set j), in the ellipses' units: a point deep inside the region (found once on
/// a fine grid as the point farthest from every edge).
pub const REGION_POINTS: [(f64, f64); 16] = [
    (0.0, 0.0),
    (-1.12, -0.01),
    (-0.44, -0.8),
    (-0.8, -0.42),
    (0.44, -0.8),
    (-0.8, 0.41),
    (0.0, -0.56),
    (-0.42, -0.18),
    (1.12, -0.01),
    (0.0, 1.13),
    (0.8, 0.41),
    (0.45, 0.79),
    (0.8, -0.42),
    (-0.45, 0.79),
    (0.42, -0.18),
    (0.0, 0.35),
];

/// Whether point (`x`, `y`), in the ellipses' units, is inside four-set ellipse `j`.
pub fn in_ellipse(j: usize, x: f64, y: f64) -> bool {
    let Some(&(ex, ey, s)) = ELLIPSES.get(j) else {
        return false;
    };
    let (dx, dy) = (x - ex, y - ey);
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let (u, v) = ((dx + s * dy) * r, (dy - s * dx) * r);
    (u * u) / (ELLIPSE_A * ELLIPSE_A) + (v * v) / (ELLIPSE_B * ELLIPSE_B) <= 1.0
}

/// Lays out `{rows: [[item, set]], options, lang}` in a `w`×`h` visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let o = options_of(input);
    let lk = look_of(input);
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 24.0, 12.0 + lk.value - 10.0),
        &lk.label,
    );
    let tg = text_in(input, "legend", lk.name, &lk.label);
    let show_counts = tl.shown(opt_bool(o, "showCounts", true));
    let place = legend_place(input, "Top", w, h);
    let show_legend = tg.shown(true) && !place.is_empty();
    let legend_top = place != "Bottom";
    let proportional = opt_bool(o, "proportional", false);
    let size = tl.set.size;
    let lang = lang_of(input);
    let mut out = Out::default();
    let mut sets: Vec<VennSet> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut blank = 0;
    for (i, r) in rows_of(input, MAX_ROWS).into_iter().enumerate() {
        let item = cell_text(r.first());
        let name = cell_text(r.get(1));
        if item.is_empty() || name.is_empty() {
            blank += 1;
            continue;
        }
        let k = match by_name.get(&name) {
            Some(&k) => k,
            None => {
                by_name.insert(name, sets.len());
                sets.push(VennSet {
                    name: cell_label(input, 1, r.get(1)),
                    first: i,
                    items: HashSet::new(),
                });
                sets.len() - 1
            }
        };
        if let Some(s) = sets.get_mut(k) {
            s.items.insert(item);
        }
    }
    out.cuts
        .add("Rows left out, blank item or set: {0}", lk.since(blank, 0));
    if sets.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let colors_of = |lk: &Look, names: &[String]| {
        let by_name = Named::of(lk);
        std::array::from_fn::<_, 4, _>(|i| {
            let own = opt_color(o, &format!("color{}", i + 1), &lk.color(i));
            by_name.ink(names.get(i).map_or("", String::as_str), own)
        })
    };
    // five sets or more: the combination matrix, unless the four largest are asked for
    if sets.len() >= 5 && opt_enum(o, "manySets", &["matrix", "largest"], "matrix") == "matrix" {
        let lk = lk.led_by(sets.iter().map(|s| s.name.as_str()));
        let names: Vec<String> = sets.iter().map(|s| s.name.clone()).collect();
        return matrix(
            &sets,
            &colors_of(&lk, &names),
            &lk,
            o,
            &tl,
            &tg,
            show_counts,
            lang,
            w,
            h,
        );
    }
    // the four largest sets (ties: the first seen), in the order they were seen
    let mut ranked: Vec<usize> = (0..sets.len()).collect();
    ranked.sort_by(|a, b| {
        let n = |i: &usize| sets.get(*i).map_or(0, |s| s.items.len());
        n(b).cmp(&n(a)).then(a.cmp(b))
    });
    let mut drawn: Vec<usize> = ranked.into_iter().take(4).collect();
    drawn.sort_unstable();
    let more = sets.len() - drawn.len();
    let k = drawn.len();
    let mut masks: HashMap<&str, usize> = HashMap::new();
    for (j, &d) in drawn.iter().enumerate() {
        if let Some(s) = sets.get(d) {
            for item in &s.items {
                *masks.entry(item.as_str()).or_insert(0) |= 1 << j;
            }
        }
    }
    let mut counts = [0usize; 16];
    for m in masks.values() {
        if let Some(c) = counts.get_mut(*m) {
            *c += 1;
        }
    }
    let names: Vec<String> = drawn
        .iter()
        .filter_map(|d| sets.get(*d).map(|s| s.name.clone()))
        .collect();
    let lk = lk.led_by(names.iter().map(String::as_str));
    let colors = colors_of(&lk, &names);
    lk.push_card(&mut out.prims, w, h);
    let lg_title = legend_title(input, 1);
    let ink = |j: usize| Ink::Veil(j + 1);
    // the legend (the sets' names) at the left or right takes its column from the diagram
    let side = if show_legend {
        legend_aside(
            &mut out,
            input,
            &lk,
            place,
            &lg_title,
            &names,
            &colors,
            (w, h),
            &tg,
            Key::Disc,
            &ink,
        )
    } else {
        0.0
    };
    let w = w - side;
    // else its row: at the top, or at the bottom
    let rowed = show_legend && side == 0.0;
    let legend_row = if rowed { legend_row(&lk, &tg) } else { 0.0 };
    let bottom = if legend_top { 0.0 } else { legend_row };
    if rowed {
        let y = if legend_top {
            PAD + 4.0
        } else {
            legend_foot(&lk, &tg, h)
        };
        legend(
            &mut out,
            input,
            &lk,
            &lg_title,
            &names,
            &colors,
            PAD,
            y,
            w - PAD,
            &tg,
            Key::Disc,
            &ink,
        );
    }
    if more > 0 {
        let note = left_out(more, 0, lang);
        left_cuts(&mut out.cuts, more, 0);
        out.prims.push(text(
            PAD,
            h - PAD - 6.0 - bottom,
            note,
            lk.tick,
            &lk.text,
            "start",
        ));
    }
    let ax = PAD;
    let aw = w - 2.0 * PAD;
    let ay = PAD + if legend_top { legend_row } else { 0.0 } + 2.0;
    let ah = h - ay - PAD - if more > 0 { 14.0 } else { 0.0 } - bottom;
    if aw < 16.0 || ah < 16.0 {
        return out;
    }
    let s3 = 3f64.sqrt();
    // from the middle of the circles to a count, past their centres and past the middles of two
    let one = lk.since(0.906, s3 * 0.45);
    let two = lk.since(1.583, s3 * 0.5);
    let place = |(cx, cy): (f64, f64), aw: f64, ah: f64| -> Shapes {
        let mut rs: Vec<f64> = Vec::new();
        let mut cs: Vec<(f64, f64)> = Vec::new();
        // region label points by mask (bit j: drawn set j)
        let mut at: [Option<(f64, f64)>; 16] = [None; 16];
        // four sets: the ellipses scaled to fit the area, centred
        let mut ellipses: Vec<Vec<(f64, f64)>> = Vec::new();
        match k {
            4 => {
                let e = ((ELLIPSE_A * ELLIPSE_A + ELLIPSE_B * ELLIPSE_B) / 2.0).sqrt();
                let f = (aw / (2.0 * (ELLIPSE_U + e))).min(ah / (ELLIPSE_V + 2.0 * e));
                let to = |x: f64, y: f64| (cx + x * f, cy + (y - ELLIPSE_V / 2.0) * f);
                let r = std::f64::consts::FRAC_1_SQRT_2;
                for &(ex, ey, s) in &ELLIPSES {
                    let pts: Vec<(f64, f64)> = (0..72)
                        .map(|i| {
                            let t = std::f64::consts::PI * f64::from(i) / 36.0;
                            let (u, v) = (ELLIPSE_A * t.cos(), ELLIPSE_B * t.sin());
                            to(ex + (u - s * v) * r, ey + (s * u + v) * r)
                        })
                        .collect();
                    ellipses.push(pts);
                }
                for (m, p) in REGION_POINTS.iter().enumerate().skip(1) {
                    if let Some(slot) = at.get_mut(m) {
                        *slot = Some(to(p.0, p.1));
                    }
                }
            }
            1 => {
                rs.push(aw.min(ah) / 2.0);
                cs.push((cx, cy));
                at[1] = Some((cx, cy));
            }
            2 if proportional => {
                // areas as the counts: radii √n, the overlap's area the shared items', scaled to fit
                let n = |j: usize| {
                    drawn
                        .get(j)
                        .and_then(|d| sets.get(*d))
                        .map_or(1, |s| s.items.len())
                };
                let a = (n(0) as f64).sqrt();
                let b = (n(1) as f64).sqrt();
                let d = apart(a, b, counts[3] as f64);
                let lo = (-a).min(d - b);
                let hi = a.max(d + b);
                let f = (aw / (hi - lo)).min(ah / (2.0 * a.max(b)));
                let xa = cx - ((lo + hi) / 2.0) * f;
                let xb = xa + d * f;
                rs.push(a * f);
                rs.push(b * f);
                cs.push((xa, cy));
                cs.push((xb, cy));
                let (al, ar) = (xa - a * f, xa + a * f);
                let (bl, br) = (xb - b * f, xb + b * f);
                at[1] = Some(((al + al.max(bl.min(ar))) / 2.0, cy));
                at[2] = Some(((br + br.min(ar.max(bl))) / 2.0, cy));
                at[3] = Some(((al.max(bl) + ar.min(br)) / 2.0, cy));
            }
            2 => {
                let r = (aw / 3.0).min(ah / 2.0);
                rs.push(r);
                rs.push(r);
                cs.push((cx - r / 2.0, cy));
                cs.push((cx + r / 2.0, cy));
                at[1] = Some((cx - r, cy));
                at[2] = Some((cx + r, cy));
                at[3] = Some((cx, cy));
            }
            _ => {
                let r = (aw / 3.0).min(ah / (2.0 + s3 / 2.0));
                rs.extend([r, r, r]);
                let gy = cy - (r * s3) / 12.0;
                cs.push((cx - r / 2.0, gy - r / (2.0 * s3)));
                cs.push((cx + r / 2.0, gy - r / (2.0 * s3)));
                cs.push((cx, gy + r / s3));
                for (j, c) in cs.iter().enumerate() {
                    if let Some(slot) = at.get_mut(1 << j) {
                        // the point of its own region farthest from every edge, as a pair's below
                        *slot = Some((c.0 + (c.0 - cx) * one, c.1 + (c.1 - gy) * one));
                    }
                }
                for (a, b) in [(0usize, 1usize), (0, 2), (1, 2)] {
                    if let (Some(p), Some(q)) = (cs.get(a), cs.get(b)) {
                        let mx = (p.0 + q.0) / 2.0;
                        let my = (p.1 + q.1) / 2.0;
                        if let Some(slot) = at.get_mut((1 << a) | (1 << b)) {
                            *slot = Some((mx + (mx - cx) * two, my + (my - gy) * two));
                        }
                    }
                }
                at[7] = Some((cx, gy));
            }
        }
        Shapes { rs, cs, at, ellipses }
    };
    let mut shapes = place((ax + aw / 2.0, ay + ah / 2.0), aw, ah);
    if rowed && out.legend.is_none() && !lk.earlier {
        // the legend is short: larger sets, the whole height theirs, beside it
        let (top, high) = (PAD + 2.0, ah + legend_row);
        let taller = place((ax + aw / 2.0, top + high / 2.0), aw, high);
        let end = out.prims.iter().fold(0.0, |e: f64, p| match p {
            Prim::Text { x, text, size, .. } => e.max(x + est(text, *size)),
            _ => e,
        });
        let row = if legend_top {
            [0.0, 0.0, end + 6.0, PAD + legend_row]
        } else {
            [0.0, h - PAD - legend_row, end + 6.0, h]
        };
        if taller.size() > shapes.size() * 1.03
            && let Some(t) = taller.beside(row, w - PAD)
        {
            shapes = t;
        }
    }
    let Shapes { rs, cs, at, ellipses } = shapes;
    for (j, c) in cs.iter().enumerate() {
        let (Some(&d), Some(color), Some(&r)) = (drawn.get(j), colors.get(j), rs.get(j)) else {
            continue;
        };
        let Some(s) = sets.get(d) else { continue };
        out.hit(s.first as i64, json!({"set": j, "n": s.items.len()}));
        out.prims.push(
            outlined(
                lk.blob(
                    c.0,
                    c.1,
                    r,
                    color,
                    if lk.minimal() || lk.earlier { 0.35 } else { 0.28 },
                ),
                o,
                &lk,
            )
            .inked(Ink::Veil(j + 1)),
        );
    }
    for (j, pts) in ellipses.iter().enumerate() {
        let (Some(&d), Some(color)) = (drawn.get(j), colors.get(j)) else {
            continue;
        };
        let Some(s) = sets.get(d) else { continue };
        out.hit(s.first as i64, json!({"set": j, "n": s.items.len()}));
        let m = lk.minimal();
        out.prims.push(
            poly(pts, color, if m { 0.35 } else { 0.28 })
                .marked(crate::identity::Mark::Area)
                .inked(Ink::Veil(j + 1)),
        );
        if !m {
            let mut edge = pts.clone();
            edge.extend(pts.first().copied());
            out.prims.push(path_p(
                &edge,
                color,
                if lk.bold() { lk.since(3.0, 2.0) } else { 1.5 },
            ));
        }
    }
    if show_counts {
        let most = counts.iter().skip(1).copied().max().unwrap_or(0) as f64;
        let label = |m: usize| {
            let n = counts.get(m).copied().unwrap_or(0);
            let s = local_num(&fmt_fixed(n as f64, 0), lang);
            (n, unit_text(&tl, n as f64, most, lang, s))
        };
        // small circles: the largest counts have a place, those that would lie over them are left out
        let mut order: Vec<usize> = (1..16).collect();
        order.sort_by_key(|m| std::cmp::Reverse(label(*m).0));
        let pill = if lk.pills { (5.0, 3.0) } else { (0.0, 0.0) };
        let fits = |size: f64| {
            let mut boxes: Vec<(usize, [f64; 4])> = Vec::new();
            let (mut zeros, mut hidden) = (0usize, 0usize);
            for m in &order {
                let (n, s) = label(*m);
                let Some((x, y)) = at.get(*m).copied().flatten() else {
                    continue;
                };
                let (half, tall) = (est(&s, size) / 2.0 + pill.0, size * 0.42 + pill.1);
                let b = [x - half, y - tall, x + half, y + tall];
                let over = |a: &[f64; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
                if !boxes.iter().any(|(_, a)| over(a)) {
                    boxes.push((*m, b));
                } else if n > 0 {
                    hidden += 1;
                } else {
                    zeros += 1;
                }
            }
            (boxes, zeros, hidden)
        };
        // written smaller before any is left out
        let mut size = size;
        let (mut boxes, mut zeros, mut hidden) = fits(size);
        while zeros + hidden > 0 && size - 1.0 >= SMALLEST {
            size -= 1.0;
            (boxes, zeros, hidden) = fits(size);
        }
        left_counts(&mut out.cuts, hidden);
        for (m, p) in at.iter().enumerate().skip(1) {
            if let Some((x, y)) = p
                && boxes.iter().any(|(k, _)| *k == m)
            {
                let (n, s) = label(m);
                let t = lk.value_label(&mut out.prims, *x, *y, s, 'c', 0.0, size);
                if let Some(q) = out.prims.get_mut(t) {
                    *q = dressed(q.clone(), &tl);
                }
                out.hit_at(-1, t, json!({"region": m, "n": n}));
            }
        }
    }
    out
}

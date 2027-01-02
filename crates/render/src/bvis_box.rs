//! The BIcraft Box plot (docs/formats/bicraft-visuals.md "Box plot"): for each category, the
//! distribution of a measure over the items of the `sample` role: quartiles (linear
//! interpolation between order statistics), whiskers to the furthest values within 1.5 IQR of
//! the box, the values beyond as outliers, and the mean. The same layout is in
//! `crates/engine/src/bvis/box_plot.ts`.

use std::collections::HashMap;

use super::bullet::{LEFT, SEEN};
use super::{
    Data, Opts, PAD, Units, axis_domain, density, gutter_extra, label_width, lang_in, names_of, path,
    plot_back, poly, room_for, row_extra, scale, text_at, unit_of_roles, value_text, x_axis, x_grid, y_grid,
    y_labels,
};
use crate::item_scroll::{Reader, SIDE, View};
use crate::look::{clip_to, mix};
use crate::spec::{Prim, dressed, est, inside, line, text};

/// Most boxes in view: the others scroll.
pub const MAX_BOXES: usize = 100;
/// Most outliers drawn per box.
pub const MAX_OUTLIERS: usize = 500;

/// The shapes a category takes: its box, its range, each of its values.
pub const SHAPES: [&str; 3] = ["boxes", "ranges", "values"];
/// What the dot of a range and the stroke of a shape mark.
pub const CENTERS: [&str; 2] = ["median", "mean"];

/// The order of the categories: the data's, or that of the value marked in their middle.
pub const ORDERS: [&str; 3] = ["data", "highest", "lowest"];

/// Points along each side of a violin.
const VIOLIN_POINTS: usize = 32;

/// One box's statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub n: usize,
    /// How many of them are beyond the whiskers: more than `outliers` lists, when the data tells some of them.
    pub beyond: usize,
    pub min: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub max: f64,
    /// The whiskers' ends: the furthest values within 1.5 IQR of the box.
    pub low: f64,
    pub high: f64,
    pub mean: f64,
    pub outliers: Vec<f64>,
}

/// The `p` quantile of sorted values, interpolated between order statistics.
fn quantile(s: &[f64], p: f64) -> f64 {
    let h = (s.len().saturating_sub(1)) as f64 * p;
    let lo = h.floor() as usize;
    let a = s.get(lo).copied().unwrap_or(0.0);
    let b = s.get(lo + 1).copied().unwrap_or(a);
    a + (h - lo as f64) * (b - a)
}

/// The statistics of `vals` (any order), `None` when empty.
pub fn stats(vals: &[f64]) -> Option<Stats> {
    let mut s = vals.to_vec();
    s.sort_by(f64::total_cmp);
    let (&min, &max) = (s.first()?, s.last()?);
    let q1 = quantile(&s, 0.25);
    let median = quantile(&s, 0.5);
    let q3 = quantile(&s, 0.75);
    let iqr = q3 - q1;
    let (lf, hf) = (q1 - 1.5 * iqr, q3 + 1.5 * iqr);
    let low = s.iter().copied().find(|v| *v >= lf).unwrap_or(min);
    let high = s.iter().rev().copied().find(|v| *v <= hf).unwrap_or(max);
    let mean = s.iter().sum::<f64>() / s.len() as f64;
    let outliers: Vec<f64> = s.iter().copied().filter(|v| *v < lf || *v > hf).collect();
    Some(Stats {
        n: s.len(),
        beyond: outliers.len(),
        min,
        q1,
        median,
        q3,
        max,
        low,
        high,
        mean,
        outliers,
    })
}

/// The boxes: each category's label (by first appearance; dates with the column's format), its
/// values and their rows. Categories are told apart by their value, not their label.
pub fn groups(d: &Data) -> Vec<(String, Vec<f64>, Vec<usize>)> {
    let mut out: Vec<(String, Vec<f64>, Vec<usize>)> = Vec::new();
    let mut keys: HashMap<String, usize> = HashMap::new();
    let Some(vc) = d.col("value", 0) else {
        return out;
    };
    let cat = d.col("category", 0);
    for i in 0..d.rows() {
        let Some(v) = vc.num(i) else { continue };
        let key = cat.map(|c| c.text(i)).unwrap_or_default();
        match keys.get(&key).copied() {
            Some(g) => {
                if let Some(x) = out.get_mut(g) {
                    x.1.push(v);
                    x.2.push(i);
                }
            }
            None => {
                keys.insert(key, out.len());
                out.push((cat.map(|c| c.label(i)).unwrap_or_default(), vec![v], vec![i]));
            }
        }
    }
    out
}

/// Lays the boxes out; `u` gets one unit per box (stats: count, minimum, quartiles, maximum,
/// mean, outliers).
pub(crate) fn layout(d: &Data, o: Opts<'_>, w: f64, h: f64, out: &mut Vec<Prim>, u: &mut Units) {
    let k = o.look();
    let fill = o.color("colors", "fill", &k.color(0));
    let plain = k.minimal() && !k.rounded && !k.gradient;
    let (whisker, median_w, median_c) = if k.minimal() {
        (1.0, 2.0, fill.clone())
    } else if k.staged() {
        let shade = if k.night {
            ("#FFFFFF", 0.6)
        } else {
            ("#000000", 0.25)
        };
        (3.0, 5.0, mix(&fill, shade.0, shade.1))
    } else {
        (
            1.5,
            2.5,
            if k.night && !k.earlier {
                mix(&fill, "#FFFFFF", 0.6)
            } else {
                mix(&fill, "#000000", 0.25)
            },
        )
    };
    let median_c = o.color("colors", "median", &median_c);
    let mean_c = o.color("colors", "mean", &k.label);
    let out_c = o.color("colors", "outliers", &fill);
    let ln = o.lines(&k);
    let show_mean = o.flag("box", "mean", true);
    let show_out = o.flag("box", "outliers", true);
    let horizontal = o.flag("box", "horizontal", false);
    let notch = o.flag("box", "notch", false);
    let violin = o.flag("box", "violin", false);
    let told = d.whole.get("groups").is_some();
    let mut boxes: Vec<super::spread::Group> = groups(d)
        .into_iter()
        .filter_map(|(k, v, r)| {
            // (of more rows than are drawn, what the engine says of them all)
            if told {
                let (s, v) = crate::whole::box_told(&d.whole, r.first().copied()?)?;
                return Some((k, s, r, v));
            }
            stats(&v).map(|s| (k, s, r, v))
        })
        .collect();
    if boxes.is_empty() {
        u.cuts.nothing(false);
        return;
    }
    u.things = Some(boxes.len());
    // (an earlier version of the visual knows its boxes alone)
    let shape = k.since(o.choice("box", "shape", &SHAPES), "boxes");
    // the value a reader sees in the middle: a box's stroke is its median, whatever the other shapes mark
    let mean = shape != "boxes" && o.choice("box", "center", &CENTERS) == "mean";
    let middle = |s: &Stats| if mean { s.mean } else { s.median };
    match o.choice("box", "order", &ORDERS) {
        "highest" => boxes.sort_by(|a, b| middle(&b.1).total_cmp(&middle(&a.1))),
        "lowest" => boxes.sort_by(|a, b| middle(&a.1).total_cmp(&middle(&b.1))),
        _ => {}
    }
    match shape {
        "ranges" => return super::spread::ranges(d, o, &k, &boxes, &fill, w, h, out, u),
        "values" => return super::spread::values(d, o, &k, &boxes, &fill, &median_c, w, h, out, u),
        _ => {}
    }
    let has_cat = d.col("category", 0).is_some();
    let lang = lang_in(d);
    // the category names are the X axis's text, the values the Y axis's (whatever the orientation)
    let tx = text_at(o.0, "x", k.tick, &k.text);
    let ty = text_at(o.0, "y", k.tick, &k.text);
    let show_x = has_cat && tx.shown(true);
    // the boxes that have the room to be read; the others scroll, or are counted
    let (along, least) = if horizontal {
        (h - 2.0 * PAD - 18.0, if show_x { tx.set.size * 0.9 } else { 6.0 })
    } else {
        (w - 2.0 * PAD - 36.0, if show_x { 14.0 } else { 6.0 })
    };
    let n = boxes.len().min(MAX_BOXES).min(room_for(along, least));
    let view = View::new(Reader::of(o.0), boxes.len(), n, 1);
    if show_out {
        let over = |s: &Stats| s.beyond.saturating_sub(MAX_OUTLIERS);
        let shown = boxes.get(view.range()).unwrap_or_default();
        u.cuts.add(
            "Outliers not drawn: {0}",
            shown.iter().map(|(_, s, _, _)| over(s)).sum(),
        );
    }
    view.count_in(&mut u.cuts, LEFT, SEEN);
    // the medians' values, beside their boxes
    let tl = text_at(o.0, "labels", k.value, &k.label);
    let labels = tl.shown(false);
    // one scale for every box, in view or not
    let mut vals = Vec::new();
    for (_, s, _, _) in &boxes {
        vals.push(s.low);
        vals.push(s.high);
        if violin {
            // a violin spans every value
            vals.push(s.min);
            vals.push(s.max);
        }
        if show_mean {
            vals.push(s.mean);
        }
        if show_out {
            vals.extend(s.outliers.iter().take(MAX_OUTLIERS));
        }
    }
    let ax = o.axis(true);
    let dom = axis_domain(&ax, &vals, false);
    let most = dom.lo.abs().max(dom.hi.abs());
    let unit = unit_of_roles(d, &k, &["value"], lang);
    // the axis titles: the values' name at the left and the categories' below, or the other way
    // round when horizontal
    let vt = o
        .title("yTitle", "y", &k, names_of(d, &["value"]), ax.title)
        .within(h);
    let ct = o
        .title("xTitle", "x", &k, names_of(d, &["category"]), false)
        .within(h);
    let (side, foot) = if horizontal { (ct, vt) } else { (vt, ct) };
    // horizontal: the category names in a column on the left, the values along the bottom
    let names: Vec<String> = boxes.iter().map(|(n, _, _, _)| clip_to(n, 24)).collect();
    let lw = if horizontal && show_x {
        label_width(&names, tx.set.size, (w - 2.0 * PAD) * 0.4)
    } else {
        0.0
    };
    let left = if horizontal {
        PAD + side.h + lw
    } else {
        PAD + side.h + 36.0 + gutter_extra(&k, &ty, &dom, lang, &unit)
    };
    // the bar's room, at the right
    let edge = if horizontal && view.bar { w - SIDE } else { w };
    let right = edge - PAD;
    let top = if horizontal { PAD } else { PAD + 6.0 };
    let bottom = if horizontal {
        h - PAD - 18.0 - row_extra(&k, &ty) - foot.h
    } else {
        h - PAD
            - if show_x {
                18.0 + (tx.set.size - k.tick).max(0.0)
            } else {
                0.0
            }
            - foot.h
    };
    if right - left < 8.0 || bottom - top < 8.0 {
        return;
    }
    // the point at value `v` and `u` across the value axis
    let pt = |v: f64, u: f64| {
        if horizontal {
            (scale(&dom, left, right, v), u)
        } else {
            (u, scale(&dom, bottom, top, v))
        }
    };
    let seg = |v1: f64, u1: f64, v2: f64, u2: f64, width: f64| {
        let (a, b) = (pt(v1, u1), pt(v2, u2));
        line(a.0, a.1, b.0, b.1, &fill, width)
    };
    k.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &ln, left, right, top, bottom);
    if ax.gridlines && horizontal {
        x_grid(out, &ln, &dom, left, right, top, bottom);
    } else if ax.gridlines {
        y_grid(out, &ln, &dom, left, right, top, bottom);
    }
    let step = if horizontal { bottom - top } else { right - left } / n as f64;
    // with violins, each violin as wide as 80 % of its band (at most 96 px), the box a quarter of it
    let vw = (step * 0.8).min(96.0);
    let bw = if violin { vw / 4.0 } else { (step * 0.5).min(48.0) };
    let line_w = if k.minimal() { 1.0 } else { 1.5 };
    let shown = || boxes.iter().skip(view.first).take(n).enumerate();
    for (g, (_, s, rows, values)) in shown() {
        let c = if horizontal { top } else { left } + step * (g as f64 + 0.5);
        let first = out.len();
        if violin {
            let weighted = super::spread::weighted(s, values);
            if let Some(ds) = density(&weighted, s.min, s.max, VIOLIN_POINTS) {
                let most = ds.iter().copied().fold(0.0, f64::max);
                if most > 0.0 {
                    let at = |i: usize| s.min + (s.max - s.min) * i as f64 / (VIOLIN_POINTS - 1) as f64;
                    let half = |y: f64| y / most * vw / 2.0;
                    let mut pts: Vec<(f64, f64)> = ds
                        .iter()
                        .enumerate()
                        .map(|(i, y)| pt(at(i), c - half(*y)))
                        .collect();
                    pts.extend(ds.iter().enumerate().rev().map(|(i, y)| pt(at(i), c + half(*y))));
                    out.push(
                        poly(&pts, &fill, if k.minimal() { 0.2 } else { 0.16 })
                            .marked(crate::identity::Mark::Area),
                    );
                    if let Some(p0) = pts.first().copied() {
                        pts.push(p0);
                    }
                    out.push(path(&pts, &fill, line_w));
                }
            }
        }
        out.push(seg(s.low, c, s.q1, c, whisker));
        out.push(seg(s.q3, c, s.high, c, whisker));
        out.push(seg(s.low, c - bw / 4.0, s.low, c + bw / 4.0, whisker));
        out.push(seg(s.high, c - bw / 4.0, s.high, c + bw / 4.0, whisker));
        let (q1, q3) = (pt(s.q1, c - bw / 2.0), pt(s.q3, c + bw / 2.0));
        let bx = out.len();
        // a notch: the box narrows to half its width at the median, over median ± 1.58 IQR / √n
        let nd = 1.58 * (s.q3 - s.q1) / (s.n as f64).sqrt();
        let (n_lo, n_hi) = ((s.median - nd).max(s.q1), (s.median + nd).min(s.q3));
        let half = if notch { bw / 4.0 } else { bw / 2.0 };
        if notch {
            let (a, b) = (c - bw / 2.0, c + bw / 2.0);
            let (na, nb) = (c - bw / 4.0, c + bw / 4.0);
            let mut pts = vec![
                pt(s.q1, a),
                pt(n_lo, a),
                pt(s.median, na),
                pt(n_hi, a),
                pt(s.q3, a),
                pt(s.q3, b),
                pt(n_hi, b),
                pt(s.median, nb),
                pt(n_lo, b),
                pt(s.q1, b),
            ];
            out.push(poly(&pts, &fill, if plain { 0.3 } else { 0.22 }).marked(crate::identity::Mark::Area));
            pts.push(pt(s.q1, a));
            out.push(path(&pts, &fill, line_w));
        } else {
            out.push(k.boxed(
                q1.0.min(q3.0),
                q1.1.min(q3.1),
                (q3.0 - q1.0).abs(),
                (q3.1 - q1.1).abs(),
                &fill,
            ));
        }
        if plain && !notch {
            out.push(path(
                &[
                    pt(s.q3, c - bw / 2.0),
                    pt(s.q3, c + bw / 2.0),
                    pt(s.q1, c + bw / 2.0),
                    pt(s.q1, c - bw / 2.0),
                    pt(s.q3, c - bw / 2.0),
                ],
                &fill,
                1.0,
            ));
        }
        let (a, b) = (pt(s.median, c - half), pt(s.median, c + half));
        out.push(line(a.0, a.1, b.0, b.1, &median_c, median_w));
        if show_mean {
            // beside a notch, whose waist it would hide
            let m = pt(
                s.mean,
                if notch && !k.earlier {
                    c + bw / 4.0 + 5.0
                } else {
                    c
                },
            );
            out.push(k.dot(m.0, m.1, if k.minimal() { 3.0 } else { 3.5 }, &mean_c, 1.0));
        }
        if show_out {
            for v in s.outliers.iter().take(MAX_OUTLIERS) {
                let q = pt(*v, c);
                let (r, a) = if k.minimal() { (2.5, 0.6) } else { (3.0, 0.75) };
                out.push(k.dot(q.0, q.1, r, &out_c, a));
            }
        }
        if labels {
            // clear of the box (or violin) and of the next one, else left out
            let s2 = unit.label(
                &tl,
                s.median,
                most,
                lang,
                value_text(d, &["value"], s.median, lang),
            );
            let size = tl.set.size;
            let wide = est(&s2, size);
            let half2 = if violin { vw } else { bw } / 2.0;
            let at = pt(s.median, c + half2 + 4.0);
            let free = if g + 1 < n {
                step - 2.0 * half2 - 8.0
            } else {
                step / 2.0 - half2 - 4.0
            };
            if (if horizontal { size } else { wide }) <= free {
                let (x, y, anchor) = if horizontal {
                    (inside(at.0, &s2, size, w), at.1 + size / 2.0, "middle")
                } else {
                    (at.0, at.1, "start")
                };
                out.push(dressed(text(x, y, s2, size, &k.label, anchor, 0.0), &tl));
            }
        }
        // the box first: it takes the keyboard focus
        let marks: Vec<usize> = std::iter::once(bx)
            .chain((first..out.len()).filter(|p| *p != bx))
            .collect();
        u.unit(rows.clone(), super::spread::stats_of(s), &marks);
    }
    let size = tx.set.size;
    let area = [0.0, 0.0, w, h];
    if horizontal {
        x_axis(out, &k, &ln.axis, &dom, left, right, bottom, w, &ty, lang, &unit);
        foot.below(out, &k, left, right, h - PAD);
        side.beside(out, &k, top, bottom);
        if show_x {
            for (g, name) in names.iter().skip(view.first).take(n).enumerate() {
                let y = top + step * (g as f64 + 0.5);
                let s = super::fit(name, lw - 6.0, size);
                out.push(dressed(text(left - 6.0, y, s, size, &k.text, "end", 0.0), &tx));
            }
        }
        u.scroll = view.down(out, &k, "categories", step, [w, top, bottom], area);
        return;
    }
    y_labels(out, &k, &dom, left - 4.0, top, bottom, &ty, lang, &unit);
    side.beside(out, &k, top, bottom);
    foot.below(out, &k, left, right, h - PAD);
    out.push(line(left, bottom, right, bottom, &ln.axis, 1.0));
    if show_x {
        let mut row = crate::room::Names::new(shown().map(|(_, b)| b.0.as_str()), size, step, w);
        for (g, (name, _, _, _)) in shown() {
            let Some((x, s)) = row.at(view.first + g, left + step * (g as f64 + 0.5), name) else {
                continue;
            };
            out.push(dressed(
                text(
                    x,
                    bottom + 9.0 + (size - k.tick) / 2.0,
                    s,
                    size,
                    &k.text,
                    "middle",
                    0.0,
                ),
                &tx,
            ));
        }
    }
    u.scroll = view.across(out, &k, "categories", step, [left, right, h], area);
}

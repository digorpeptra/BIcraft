//! BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+"): a scatter chart that draws every
//! point up to [`MAX_POINTS`] (none sampled), switches to a hexagonal density view above a
//! threshold, can add marginal histograms or box strips on both axes, a least-squares trend
//! line, quadrant lines at averages or given values with their labels, and labels on the top N
//! or the selected points, and zones coloured by thresholds ([`super::bands`]). Markers can be filled, bordered or both, sized by a measure and
//! coloured by a legend. The Rust twin of `crates/engine/src/chart_pack/scatter.ts`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::bands::{self, Bands, quantile};
use super::{
    Out, PAD, axis_ink, cell_label, cell_num, cell_text, compact, dashes, est, fit, grid_line, highlighted,
    hl_num, lang_of, legend, legend_aside, legend_foot, legend_place, legend_row, legend_title, line,
    look_of, opt_bool, opt_color, opt_enum, opt_num, opt_num_or_none, opt_text, options_of, other_ink,
    pct_label, places_of, plot_back, poly, rows_of, text, text_in,
};
use crate::clear::Clear;
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, dim, mix, text_w};
use crate::room;
use crate::spec::{
    Deco, Domain, Prim, domain, dressed, fmt_fixed, inside, local_num, r2, tick_decimals, unit_text,
};
use crate::visual_words;

pub use crate::cuts::MAX_ROWS;
/// Most points drawn (every one of them; the rows after it are left out and the visual says
/// so).
pub const MAX_POINTS: usize = 10_000;
/// Most legend groups; past them the last one, Other, holds the rest.
pub const MAX_GROUPS: usize = 12;
/// Most point labels.
pub const MAX_LABELS: usize = 50;
/// Most rows a density cell selects.
pub const MAX_CELL_ROWS: usize = 1000;
/// Bins of a marginal histogram.
const BINS: usize = 20;
/// The side of a marginal strip.
const STRIP: f64 = 40.0;
/// The least width and height of a visual with marginal strips.
const STRIPS: (f64, f64) = (200.0, 160.0);

struct Pt {
    row: usize,
    x: f64,
    y: f64,
    s: Option<f64>,
    g: usize,
    /// Not left out by another visual's highlight.
    lit: bool,
}

/// The plot's frame: its domains and pixel bounds, and the language its numbers are written in.
struct Frame {
    xd: Domain,
    yd: Domain,
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    lang: &'static str,
}

impl Frame {
    fn sx(&self, v: f64) -> f64 {
        self.x0 + ((v - self.xd.lo) / (self.xd.hi - self.xd.lo)) * (self.x1 - self.x0)
    }

    fn sy(&self, v: f64) -> f64 {
        self.y1 - ((v - self.yd.lo) / (self.yd.hi - self.yd.lo)) * (self.y1 - self.y0)
    }
}

fn name_of(input: &Value, k: usize) -> String {
    input
        .get("names")
        .and_then(|l| l.get(k))
        .and_then(Value::as_str)
        .map(|s| s.chars().take(80).collect())
        .unwrap_or_default()
}

fn tick_text(t: f64, d: &Domain, lang: &str) -> String {
    compact(t, Some(tick_decimals(d.step)), lang)
}

fn cmp(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// The five numbers of a box strip: whisker ends (the extreme values within 1.5 IQR),
/// quartiles, median.
fn five_of(vals: &[f64]) -> [f64; 5] {
    let mut s = vals.to_vec();
    s.sort_by(|a, b| cmp(*a, *b));
    let q1 = quantile(&s, 0.25);
    let med = quantile(&s, 0.5);
    let q3 = quantile(&s, 0.75);
    let iqr = q3 - q1;
    let (mut lo, mut hi) = (q1, q3);
    for &v in &s {
        if v >= q1 - 1.5 * iqr && v < lo {
            lo = v;
        }
        if v <= q3 + 1.5 * iqr && v > hi {
            hi = v;
        }
    }
    [lo, q1, med, q3, hi]
}

fn bin_of(v: f64, d: &Domain) -> usize {
    let b = (((v - d.lo) / (d.hi - d.lo)) * BINS as f64).floor();
    b.clamp(0.0, (BINS - 1) as f64) as usize
}

/// 0 for an even row of hexagons, 1 for an odd one.
fn odd(j: f64) -> f64 {
    j - 2.0 * (j / 2.0).floor()
}

/// Lays out `{rows: [[details, legend, x, y, size]], names, options, selected?}` in a `w`×`h`
/// visual.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    let mut full = false;
    let out = laid(input, w, h, false, &mut full);
    // no room for a name among its quadrant's points: a row of its own over the plot
    if full {
        laid(input, w, h, true, &mut full)
    } else {
        out
    }
}

/// [`layout`]; `row`: the upper quadrants' names have a row over the plot. `full`: one of them found no
/// place among the points.
fn laid(input: &Value, w: f64, h: f64, row: bool, full: &mut bool) -> Out {
    let o = options_of(input);
    let k = look_of(input);
    let lang = lang_of(input);
    let mut out = Out::default();
    let rows = rows_of(input, MAX_POINTS);
    let lit = highlighted(input);
    let mut groups: Vec<String> = Vec::new();
    // the groups past the last place are one, Other
    let drawn = |r: &&&[Value]| cell_num(r.get(2)).is_some() && cell_num(r.get(3)).is_some();
    let names = rows.iter().filter(drawn).map(|r| cell_text(r.get(1)));
    let (group_ix, more) = places_of(names, MAX_GROUPS);
    let other = |g: usize| more > 0 && g + 1 == MAX_GROUPS;
    out.cuts.add("Series grouped as Other: {0}", more);
    let mut pts: Vec<Pt> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let (Some(x), Some(y)) = (cell_num(r.get(2)), cell_num(r.get(3))) else {
            continue;
        };
        let g = group_ix.get(&cell_text(r.get(1))).copied().unwrap_or(0);
        if g == groups.len() {
            groups.push(if other(g) {
                visual_words::word(lang, "Other").to_string()
            } else {
                cell_label(input, 1, r.get(1))
            });
        }
        pts.push(Pt {
            row: i,
            x,
            y,
            s: cell_num(r.get(4)),
            g,
            lit: !lit || hl_num(input, i).is_some(),
        });
    }
    if pts.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let size = opt_num(o, "markerSize", 2.0, 20.0, if k.staged() { 7.0 } else { 5.0 });
    let mut fill = opt_bool(o, "markerFill", true);
    let border = opt_bool(o, "markerBorder", true);
    if !fill && !border {
        fill = true;
    }
    let fill_opacity = opt_num(o, "fillOpacity", 10.0, 100.0, 70.0) / 100.0;
    let density = opt_enum(o, "density", &["auto", "on", "off"], "auto");
    let threshold = opt_num(o, "densityThreshold", 100.0, MAX_POINTS as f64, 2000.0);
    let hex_size = opt_num(o, "hexSize", 4.0, 40.0, 10.0);
    let marginals = opt_enum(o, "marginals", &["none", "histogram", "box"], "none");
    let trend = opt_bool(o, "trendLine", false);
    let quadrants = opt_bool(o, "quadrants", false);
    let quadrant_at = opt_enum(o, "quadrantAt", &["average", "value"], "average");
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 20.0, k.tick),
        &k.label,
    );
    let mode_set = opt_enum(o, "labelMode", &["none", "top", "selected"], "none");
    // the Data labels switch: off draws none, on draws the top points when no mode is set
    let label_mode = if !tl.shown(mode_set != "none") {
        "none"
    } else if mode_set == "none" {
        "top"
    } else {
        mode_set
    };
    let label_count = opt_num(o, "labelCount", 1.0, MAX_LABELS as f64, 5.0).floor() as usize;
    let tg = text_in(input, "legend", k.name, &k.label);
    let show_legend = tg.shown(opt_bool(o, "showLegend", true));
    let place = legend_place(input, "Top", w, h);
    let legend_top = place != "Bottom";
    let lg_title = legend_title(input, 1);
    let font_size = tl.set.size;
    let tx = text_in(input, "x", k.tick, &k.text);
    let ty = text_in(input, "y", k.tick, &k.text);
    let txt = text_in(input, "xTitle", k.tick, &k.text);
    let tyt = text_in(input, "yTitle", k.tick, &k.text);
    let (show_x, show_y) = (tx.shown(true), ty.shown(true));
    let (mut mx, mut my) = (0.0, 0.0);
    for q in &pts {
        mx += q.x;
        my += q.y;
    }
    mx /= pts.len() as f64;
    my /= pts.len() as f64;
    let (qx, qy) = if quadrant_at == "value" {
        (
            opt_num(o, "quadrantX", -1e15, 1e15, 0.0),
            opt_num(o, "quadrantY", -1e15, 1e15, 0.0),
        )
    } else {
        (mx, my)
    };
    let mut xs: Vec<f64> = pts.iter().map(|q| q.x).collect();
    let mut ys: Vec<f64> = pts.iter().map(|q| q.y).collect();
    let cuts = zone_cuts(
        &mut out,
        input,
        o,
        &pts,
        (&xs, &ys),
        quadrants.then_some((qx, qy)),
    );
    // the zones take the quadrants' place
    let corners = quadrants && cuts.is_some();
    let quadrants = quadrants && !corners;
    if quadrants {
        xs.push(qx);
        ys.push(qy);
    }
    if let Some((tx, ty)) = &cuts {
        xs.extend(tx);
        ys.extend(ty);
    }
    let xd = domain(
        &xs,
        false,
        opt_num_or_none(o, "xStart"),
        opt_num_or_none(o, "xEnd"),
        5.0,
    );
    let yd = domain(
        &ys,
        false,
        opt_num_or_none(o, "yStart"),
        opt_num_or_none(o, "yEnd"),
        5.0,
    );
    let k = k.led_by(groups.iter().map(String::as_str));
    // the groups' colours, or the one marker colour set
    let colors: Vec<String> = (0..groups.len())
        .map(|i| {
            if other(i) {
                other_ink(&k)
            } else {
                opt_color(o, "markerColor", &k.color(i))
            }
        })
        .collect();
    let mut zones = cuts.map(|cuts| {
        let names = [
            "labelBottomLeft",
            "labelBottomRight",
            "labelTopLeft",
            "labelTopRight",
        ];
        let corners = corners.then(|| names.map(|n| opt_text(o, n, 60)));
        let at = pts.iter().map(|q| (q.row, q.x, q.y));
        Bands::of(o, &k, lang, cuts, at, corners)
    });
    let use_density = density == "on" || (density == "auto" && pts.len() as f64 > threshold);
    k.push_card(&mut out.prims, w, h);
    // (points in their zone's colour have none of their group)
    let zoned = zones.as_ref().is_some_and(|z| z.points) && !use_density;
    let named = show_legend
        && !zoned
        && !place.is_empty()
        && !(groups.len() == 1 && groups.first().is_some_and(String::is_empty));
    // the legend at the left or right takes its column from the plot
    // (cells of a density view have no group: a scale of their colours takes the legend's row)
    let scaled = use_density && !k.earlier;
    let side = if named && !scaled {
        let size = (w, h);
        legend_aside(
            &mut out,
            &k,
            place,
            &lg_title,
            &groups,
            &colors,
            size,
            &tg,
            Key::Disc,
            &Ink::Shape,
        )
    } else {
        0.0
    };
    let w = w - side;
    let with_legend = named && side == 0.0;
    let mut top = PAD;
    // the legend's row: at the top, or at the bottom under the x title
    let legend_row = if with_legend { legend_row(&k, &tg) } else { 0.0 };
    if with_legend && legend_top && !scaled {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &groups,
            &colors,
            PAD,
            PAD + 4.0,
            w - PAD,
            &tg,
            Key::Disc,
            &Ink::Shape,
        );
    }
    if legend_top {
        top = PAD + legend_row;
    }
    let bottom = if legend_top { 0.0 } else { legend_row };
    // the zones' names, in rows of their own
    let mut parts: Vec<Vec<usize>> = Vec::new();
    if let Some(z) = &zones {
        let (high, l) = z.rows(&mut out.prims, &k, (PAD, top, w - PAD, h), &tg, lang);
        top += high;
        parts = l;
    }
    let y_max = yd.lo.abs().max(yd.hi.abs());
    let y_labels: Vec<String> = yd
        .ticks
        .iter()
        .map(|t| unit_text(&ty, *t, y_max, lang, tick_text(*t, &yd, lang)))
        .collect();
    let mut lw: f64 = 0.0;
    for l in y_labels.iter().filter(|_| show_y) {
        lw = lw.max(est(l, ty.set.size));
    }
    let x0 = PAD + lw.max(10.0) + 6.0;
    let y_title = if tyt.shown(true) && room::titled(h) {
        name_of(input, 3)
    } else {
        String::new()
    };
    let x_title = if txt.shown(true) && room::titled(h) {
        name_of(input, 2)
    } else {
        String::new()
    };
    if !y_title.is_empty() {
        let grow = (tyt.set.size - k.tick).max(0.0);
        let s = fit(&y_title, tyt.set.size, w - 2.0 * PAD);
        if !s.is_empty() {
            out.prims.push(dressed(
                text(PAD, top + 6.0 + grow / 2.0, s, tyt.set.size, &k.text, "start"),
                &tyt,
            ));
        }
        top += 20.0 + grow;
    } else {
        top += 6.0;
    }
    let names_at = top + 5.0;
    if row {
        top += k.tick + 5.0;
    }
    // the strips leave a small visual to the points
    let strips = marginals != "none" && w >= STRIPS.0 && h >= STRIPS.1;
    let y0 = top + if strips { STRIP } else { 0.0 };
    // (half a point stands past the plot's right edge)
    let past = if side > 0.0 && place == "Right" {
        k.since(5.0, 0.0)
    } else {
        0.0
    };
    let x1 = w - PAD - if strips { STRIP } else { past };
    let x_row = if show_x {
        18.0 + (tx.set.size - k.tick).max(0.0)
    } else {
        4.0
    };
    // (without a title, the notes have its row to themselves)
    let of_all = crate::cuts::unread(input, MAX_POINTS).and_then(|(read, all)| Some((read, all?)));
    let density_said = use_density && (k.earlier || room::titled(h));
    let title_row = if !k.earlier && x_title.is_empty() && (of_all.is_some() || density_said) {
        14.0
    } else if x_title.is_empty() {
        0.0
    } else {
        14.0 + (txt.set.size - k.tick).max(0.0)
    };
    let y1 = h - PAD - x_row - title_row - bottom;
    if x1 - x0 < 20.0 || y1 - y0 < 20.0 {
        return out;
    }
    let f = Frame {
        xd,
        yd,
        x0,
        x1,
        y0,
        y1,
        lang,
    };
    out.chart = Some([x0, y0, x1 - x0, y1 - y0]);
    plot_back(&mut out.prims, o, x0, y0, x1 - x0, y1 - y0);
    let at = |across: bool, v: f64| if across { f.sx(v) } else { f.sy(v) };
    let boxes = zones
        .as_ref()
        .map(|z| z.fill(&mut out.prims, [x0, y0, x1, y1], &at))
        .unwrap_or_default();
    let every_y = room::ticks(&f.yd, y1 - y0, ty.set.size);
    for (i, (t, l)) in f.yd.ticks.iter().zip(&y_labels).enumerate() {
        let yy = f.sy(*t);
        grid_line(&mut out.prims, o, &k, x0, yy, x1, yy);
        if show_y && i % every_y == 0 {
            out.prims.push(dressed(
                text(x0 - 4.0, yy, l.clone(), ty.set.size, &k.text, "end"),
                &ty,
            ));
        }
    }
    let x_labels: Vec<String> = f.xd.ticks.iter().map(|t| tick_text(*t, &f.xd, f.lang)).collect();
    let mut widest: f64 = 0.0;
    for l in &x_labels {
        widest = widest.max(est(l, tx.set.size));
    }
    let n_ticks = f.xd.ticks.len();
    let room = if n_ticks > 1 {
        (x1 - x0) / (n_ticks - 1) as f64
    } else {
        x1 - x0
    };
    let every = ((widest + 6.0) / room.max(1.0)).ceil().max(1.0) as usize;
    for (i, (t, l)) in f.xd.ticks.iter().zip(&x_labels).enumerate() {
        let xx = f.sx(*t);
        grid_line(&mut out.prims, o, &k, xx, y0, xx, y1);
        if i % every == 0 && show_x {
            out.prims.push(dressed(
                text(
                    inside(xx, l, tx.set.size, w),
                    y1 + 9.0 + (tx.set.size - k.tick) / 2.0,
                    l.clone(),
                    tx.set.size,
                    &k.text,
                    "middle",
                ),
                &tx,
            ));
        }
    }
    let axis = axis_ink(o, &k);
    out.prims.push(line(x0, y1, x1, y1, &axis, 1.0));
    out.prims.push(line(x0, y0, x0, y1, &axis, 1.0));
    if with_legend && !legend_top && !scaled {
        legend(
            &mut out,
            input,
            &k,
            &lg_title,
            &groups,
            &colors,
            PAD,
            legend_foot(&k, &tg, h),
            w - PAD,
            &tg,
            Key::Disc,
            &Ink::Shape,
        );
    }
    // the notes: the points left out past the cap, the density view
    let mut notes: Vec<String> = Vec::new();
    if let Some((read, total)) = of_all {
        let (a, b) = (
            local_num(&fmt_fixed(read as f64, 0), lang),
            local_num(&fmt_fixed(total as f64, 0), lang),
        );
        notes.push(visual_words::fill(lang, "First {0} of {1} points", &[&a, &b]));
        out.cuts.drawn("First {0} of {1} points", &[read, total]);
    }
    if density_said {
        let n = local_num(&fmt_fixed(pts.len() as f64, 0), lang);
        notes.push(visual_words::fill(lang, "{0} points, density view", &[&n]));
    }
    if !notes.is_empty() {
        let room = if x_title.is_empty() {
            x1 - x0
        } else {
            (x1 - x0) / 2.0
        };
        let s = fit(&notes.join(" · "), k.tick, room);
        if !s.is_empty() {
            out.prims
                .push(text(x0, h - PAD - 5.0 - bottom, s, k.tick, &k.text, "start"));
        }
    }
    if !x_title.is_empty() {
        let room = if notes.is_empty() {
            x1 - PAD
        } else {
            (x1 - x0) / 2.0 - 6.0
        };
        let s = fit(&x_title, txt.set.size, room);
        if !s.is_empty() {
            let y = h - PAD - 5.0 - bottom - (txt.set.size - k.tick).max(0.0) / 2.0;
            out.prims
                .push(dressed(text(x1, y, s, txt.set.size, &k.text, "end"), &txt));
        }
    }
    if quadrants {
        quadrant_lines(&mut out.prims, &k, o, qx, qy, &f);
    }
    if let Some(z) = &zones {
        let axes = ([f.xd.lo, f.xd.hi], [f.yd.lo, f.yd.hi]);
        z.lines(&mut out.prims, [x0, y0, x1, y1], &at, axes);
    }
    // an earlier version wrote the names in the corners, under the points
    let nothing = Clear::default();
    let under = if quadrants && k.earlier {
        quadrant_names(
            &mut out.prims,
            &k,
            o,
            &pts,
            (qx, qy),
            &f,
            &nothing,
            None,
            &mut *full,
        )
    } else {
        Vec::new()
    };
    // the marks: points (largest behind) or density cells
    let mut radius: Vec<f64> = Vec::new();
    if use_density {
        let most = density_cells(&mut out, &k, o, &pts, hex_size, &f, zones.as_ref());
        if with_legend && scaled {
            let y = if legend_top {
                PAD + 4.0
            } else {
                legend_foot(&k, &tg, h)
            };
            density_scale(
                &mut out.prims,
                &k,
                o,
                most,
                y + 5.0 + (tg.set.size - k.name).max(0.0) / 2.0,
                w,
                lang,
                &tg,
            );
        }
        radius.resize(pts.len(), 0.0);
    } else {
        let (mut smin, mut smax) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in pts.iter().filter_map(|q| q.s) {
            smin = smin.min(s);
            smax = smax.max(s);
        }
        let sized = smin <= smax;
        for q in &pts {
            let r = match (sized, q.s) {
                (false, _) => size,
                (true, None) => size * 0.6,
                (true, Some(s)) if smax > smin => {
                    size * 0.6 + size * 1.8 * ((s - smin) / (smax - smin)).sqrt()
                }
                (true, Some(_)) => size,
            };
            radius.push(r);
        }
        let mut order: Vec<usize> = (0..pts.len()).collect();
        let rad = |i: usize| radius.get(i).copied().unwrap_or(0.0);
        order.sort_by(|a, b| cmp(rad(*b), rad(*a)).then(a.cmp(b)));
        for i in order {
            let Some(q) = pts.get(i) else { continue };
            // a colour from a measure on the point's row, else its group's
            let c = super::fill_at(input, "markers.color", q.row as i64)
                .or_else(|| colors.get(q.g).cloned())
                .unwrap_or_else(|| k.color(q.g));
            let zone = zones.as_ref().map(|z| z.zone(q.x, q.y));
            let c = match (&zones, zone) {
                (Some(z), Some(i)) => z.ink(i, c),
                _ => c,
            };
            let mut edge = if border {
                opt_color(o, "markerBorderColor", &mix(&c, "#000000", 0.3))
            } else {
                String::new()
            };
            // (an edge the reader chose stays theirs)
            if let (Some(z), Some(i)) = (&mut zones, zone)
                && (!border || opt_color(o, "markerBorderColor", "").is_empty())
            {
                edge = z.edge(&k, i, &c, if fill { fill_opacity } else { 0.0 }, edge);
            }
            let m = Prim::Circle {
                cx: r2(f.sx(q.x)),
                cy: r2(f.sy(q.y)),
                r: r2(rad(i)),
                fill: c.clone(),
                opacity: if fill { fill_opacity } else { 0.0 },
                deco: Deco {
                    stroke: edge,
                    sw: 1.25,
                    mark: crate::identity::Mark::Dot,
                    ..Deco::default()
                },
            };
            let mut extra = json!({"group": q.g});
            if let Some(z) = zone.and_then(|i| zones.as_ref()?.zones.get(i)) {
                extra["zone"] = json!(z.label);
            }
            if !q.lit {
                extra["fade"] = json!(true);
            }
            out.hit(q.row as i64, extra);
            out.prims
                .push(if q.lit { m } else { dim(m) }.inked(Ink::Shape(q.g)));
        }
    }
    if strips {
        strip_marks(&mut out.prims, &k, o, marginals, &pts, &f);
    }
    // what a word keeps clear of: the points (or the cells) and the trend's line
    let mut clear = Clear::default();
    if (quadrants || trend || zones.is_some()) && !k.earlier {
        for (q, r) in pts.iter().zip(&radius) {
            let (x, y) = (f.sx(q.x), f.sy(q.y));
            // (a cell's middle may be as far as its radius from a point in it)
            let r = if use_density { 2.0 * hex_size } else { r + 1.0 };
            clear.mark([x - r, y - r, x + r, y + r]);
        }
        if let Some((a, b)) = trend_of(&pts, mx, my).filter(|_| trend) {
            let at = |x: f64| (f.sx(x), f.sy(a + b * x));
            clear.line(0, &[at(f.xd.lo), at(f.xd.hi)]);
        }
    }
    // the quadrants' names keep their place: no label lies over them
    let held = if let Some(z) = &zones {
        let held = z.names(&mut out.prims, &k, &boxes, &clear, &mut parts, lang);
        z.hits(&mut out, &parts);
        held
    } else if k.earlier {
        under
    } else if quadrants {
        let (over, found) = (row.then_some(names_at), &mut *full);
        quadrant_names(&mut out.prims, &k, o, &pts, (qx, qy), &f, &clear, over, found)
    } else {
        Vec::new()
    };
    // the point labels: the top N by y, or the selected rows
    let mut chosen: Vec<usize> = Vec::new();
    if label_mode == "top" {
        chosen = (0..pts.len()).collect();
        let y = |i: usize| pts.get(i).map_or(0.0, |q| q.y);
        chosen.sort_by(|a, b| cmp(y(*b), y(*a)).then(a.cmp(b)));
        chosen.truncate(label_count);
    } else if label_mode == "selected"
        && let Some(sel) = input.get("selected").and_then(Value::as_array)
    {
        let want: HashSet<i64> = sel
            .iter()
            .take(1000)
            .filter_map(Value::as_f64)
            .filter(|r| r.is_finite() && r.fract() == 0.0 && r.abs() < 1e15)
            .map(|r| r as i64)
            .collect();
        for (i, q) in pts.iter().enumerate() {
            if chosen.len() >= MAX_LABELS {
                break;
            }
            if want.contains(&(q.row as i64)) {
                chosen.push(i);
            }
        }
    }
    // a label that would lie over one already placed is left out
    let mut tags: Vec<Tag> = Vec::new();
    for i in chosen {
        let (Some(q), Some(r)) = (pts.get(i), radius.get(i).copied()) else {
            continue;
        };
        let cell = rows.get(q.row).and_then(|x| x.first());
        let mut s = fit(&cell_label(input, 0, cell), font_size, 140.0);
        if s.is_empty() {
            continue;
        }
        let cx = f.sx(q.x);
        let ty = f.sy(q.y).max(y0 + font_size / 2.0).min(y1 - font_size / 2.0);
        let mut gx = cx + r + 3.0;
        let mut anchor = "start";
        let half = font_size / 2.0;
        // whether another point is under a text from `a` to `b`
        let over = |a: f64, b: f64, ty: f64| {
            !use_density
                && pts.iter().zip(&radius).enumerate().any(|(j, (p, r))| {
                    j != i && {
                        let (px, py) = (f.sx(p.x), f.sy(p.y));
                        px + r > a && px - r < b && py + r > ty - half && py - r < ty + half
                    }
                })
        };
        let wide = est(&s, font_size);
        if gx + wide > x1
            || (over(gx, gx + wide, ty)
                && cx - r - 3.0 - wide >= x0
                && !over(cx - r - 3.0 - wide, cx - r - 3.0, ty)
                && !tags.iter().any(|t| {
                    meets(
                        &t.boxed,
                        &[cx - r - 3.0 - wide, ty - half, cx - r - 3.0, ty + half],
                    )
                }))
        {
            gx = cx - r - 3.0;
            anchor = "end";
            s = room::name(&s, font_size, gx - x0 - 3.0);
            if s.is_empty() {
                continue;
            }
        }
        let tw = est(&s, font_size);
        let bx0 = if anchor == "start" { gx } else { gx - tw };
        // a label that would lie over a quadrant's share goes a line down, or up
        let box_at = |ty: f64| [bx0, ty - half, bx0 + tw, ty + half];
        let line = font_size + 4.0;
        // (nor over a point, where one of the three is free)
        let open = |t: &f64| {
            t - half >= y0 - 0.01 && t + half <= y1 + 0.01 && !held.iter().any(|b| meets(b, &box_at(*t)))
        };
        let lines = [ty, ty + line, ty - line];
        let bare = lines
            .iter()
            .find(|t| !k.earlier && open(t) && !over(bx0, bx0 + tw, **t));
        let Some(&ty) = bare.or_else(|| lines.iter().find(|t| open(t))) else {
            continue;
        };
        let boxed = box_at(ty);
        if tags.iter().any(|t| meets(&t.boxed, &boxed)) {
            continue;
        }
        tags.push(Tag {
            x: gx,
            y: ty,
            s,
            anchor,
            boxed,
            plate: use_density || over(boxed[0], boxed[2], ty),
        });
    }
    // the trend's R² text keeps clear of the point labels; a label it cannot avoid is left out
    let boxes: Vec<[f64; 4]> = tags.iter().map(|t| t.boxed).chain(held).collect();
    let r2box = if trend {
        trend_marks(&mut out.prims, &k, o, &pts, mx, my, &f, &boxes, &clear)
    } else {
        None
    };
    let plate = |b: [f64; 4]| plate_of(&k, b);
    if let Some(b) = r2box {
        let under = use_density
            || pts.iter().zip(&radius).any(|(p, r)| {
                let (px, py) = (f.sx(p.x), f.sy(p.y));
                px + r > b[0] && px - r < b[2] && py + r > b[1] && py - r < b[3]
            });
        if under {
            let at = out.prims.len().saturating_sub(1);
            out.prims.insert(at, plate(b));
        }
    }
    for t in tags {
        if r2box.is_some_and(|b| meets(&t.boxed, &b)) {
            continue;
        }
        if t.plate {
            out.prims.push(plate(t.boxed));
        }
        out.prims.push(dressed(
            text_w(
                t.x,
                t.y,
                t.s,
                font_size,
                &k.label,
                t.anchor,
                0.0,
                k.value_weight(),
            ),
            &tl,
        ));
    }
    out
}

/// The thresholds of the zones on each axis (`None`: no zones): those set, else the quadrants' (`corners`).
/// Those left out are said.
fn zone_cuts(
    out: &mut Out,
    input: &Value,
    o: &Value,
    pts: &[Pt],
    (xs, ys): (&[f64], &[f64]),
    corners: Option<(f64, f64)>,
) -> Option<(Vec<f64>, Vec<f64>)> {
    if !opt_bool(o, "zones", false) {
        return None;
    }
    let rows: Vec<usize> = pts.iter().map(|q| q.row).collect();
    let (tx, left) = bands::thresholds(input, o, &bands::X, &rows, xs);
    let (ty, more) = bands::thresholds(input, o, &bands::Y, &rows, ys);
    out.cuts.add("Thresholds not drawn: {0}", left + more);
    match (tx.is_empty() && ty.is_empty(), corners) {
        (false, _) => Some((tx, ty)),
        (true, Some((x, y))) => Some((vec![x], vec![y])),
        (true, None) => None,
    }
}

/// A point's label: its anchor point, text, anchor and box (`[x0, y0, x1, y1]`).
struct Tag {
    x: f64,
    y: f64,
    s: String,
    anchor: &'static str,
    boxed: [f64; 4],
    /// It lies over other points: a plate of the surface's colour is behind it.
    plate: bool,
}

/// Whether two boxes (`[x0, y0, x1, y1]`) come within 1 px of each other.
pub(crate) fn meets(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] + 1.0 && b[0] < a[2] + 1.0 && a[1] < b[3] + 1.0 && b[1] < a[3] + 1.0
}

/// A plate of the surface's colour behind a text that lies over points.
pub(super) fn plate_of(k: &Look, [a, b, c, d]: [f64; 4]) -> Prim {
    let mut plate = super::rect(a - 2.0, b - 1.0, c - a + 4.0, d - b + 2.0, &k.surface, 0.9);
    if let Prim::Rect { deco, .. } = &mut plate {
        deco.rx = 3.0;
        deco.role = "pill";
    }
    plate
}

/// The five tones of the density cells, from one point to `most`, in the legend's place.
#[allow(clippy::too_many_arguments)]
fn density_scale(
    p: &mut Vec<Prim>,
    k: &Look,
    o: &Value,
    most: usize,
    cy: f64,
    w: f64,
    lang: &str,
    t: &crate::spec::TextOpts,
) {
    let size = t.set.size;
    let whole = |n: usize| local_num(&fmt_fixed(n as f64, 0), lang);
    let (title, one, last) = (
        visual_words::word(lang, "Points").to_string(),
        whole(1),
        whole(most),
    );
    let tile = 20.0;
    let (a, b) = (PAD + est(&title, size) + 10.0, est(&one, size) + 5.0);
    if a + b + 5.0 * tile + 5.0 + est(&last, size) > w - PAD {
        return;
    }
    let word =
        |x: f64, s: String, weight: u16| dressed(text_w(x, cy, s, size, &k.label, "start", 0.0, weight), t);
    p.push(word(PAD, title, 600));
    p.push(word(a, one, 400));
    let low = (1.0 / most.max(1) as f64).sqrt();
    for i in 0..5 {
        let share = low + (1.0 - low) * i as f64 / 4.0;
        let x = a + b + i as f64 * tile;
        p.push(super::rect(x, cy - 5.0, tile, 10.0, &density_tone(k, o, share), 1.0).inked(Ink::Size(share)));
    }
    p.push(word(a + b + 5.0 * tile + 5.0, last, 400));
}

/// The colour of a cell that holds the share `t` (its root) of the fullest one's points.
fn density_tone(k: &Look, o: &Value, t: f64) -> String {
    let base = opt_color(o, "densityColor", &k.color(0));
    mix(&mix(&base, &k.surface, 0.82), &mix(&base, "#000000", 0.15), t)
}

fn quadrant_lines(p: &mut Vec<Prim>, k: &Look, o: &Value, qx: f64, qy: f64, f: &Frame) {
    let ink = opt_color(o, "quadrantColor", &k.axis);
    if qx >= f.xd.lo && qx <= f.xd.hi {
        dashes(p, &[(f.sx(qx), f.y0), (f.sx(qx), f.y1)], &ink, 1.0, 4.0, 3.0);
    }
    if qy >= f.yd.lo && qy <= f.yd.hi {
        dashes(p, &[(f.x0, f.sy(qy)), (f.x1, f.sy(qy))], &ink, 1.0, 4.0, 3.0);
    }
}

/// The quadrants' names and shares: each in its corner, or at the nearest place of its quadrant that no
/// point (`clear`) is under, else on a plate. Returns their boxes.
#[allow(clippy::too_many_arguments)]
fn quadrant_names(
    p: &mut Vec<Prim>,
    k: &Look,
    o: &Value,
    pts: &[Pt],
    (qx, qy): (f64, f64),
    f: &Frame,
    clear: &Clear,
    over: Option<f64>,
    crowded: &mut bool,
) -> Vec<[f64; 4]> {
    let mut held: Vec<[f64; 4]> = Vec::new();
    if f.y1 - f.y0 < 60.0 || f.x1 - f.x0 < 160.0 {
        return held;
    }
    // top right, top left, bottom left, bottom right
    let mut n = [0usize; 4];
    for q in pts {
        let (right, up) = (q.x >= qx, q.y >= qy);
        let i = match (up, right) {
            (true, true) => 0,
            (true, false) => 1,
            (false, false) => 2,
            (false, true) => 3,
        };
        if let Some(c) = n.get_mut(i) {
            *c += 1;
        }
    }
    let keys = [
        "labelTopRight",
        "labelTopLeft",
        "labelBottomLeft",
        "labelBottomRight",
    ];
    let at = [
        (f.x1 - 6.0, f.y0 + 8.0, "end"),
        (f.x0 + 6.0, f.y0 + 8.0, "start"),
        (f.x0 + 6.0, f.y1 - 8.0, "start"),
        (f.x1 - 6.0, f.y1 - 8.0, "end"),
    ];
    for ((key, (x, y, anchor)), c) in keys.iter().zip(at).zip(n) {
        let label = opt_text(o, key, 60);
        let share = pct_label((c as f64 / pts.len() as f64) * 100.0, 0, f.lang);
        let full = if label.is_empty() {
            share
        } else {
            format!("{label} · {share}")
        };
        let s = room::name(&full, k.tick, (f.x1 - f.x0) / 2.0 - 8.0);
        if s.is_empty() {
            continue;
        }
        // from the corner along the edge, then line by line towards the middle
        let wide = est(&s, k.tick);
        let box_at = |x: f64, y: f64| {
            let a = if anchor == "end" { x - wide } else { x };
            [
                a - 2.0,
                y - k.tick / 2.0 - 1.0,
                a + wide + 2.0,
                y + k.tick / 2.0 + 1.0,
            ]
        };
        let (across, down) = (
            if anchor == "end" { -12.0 } else { 12.0 },
            if y < f.y0 + 9.0 { 7.0 } else { -7.0 },
        );
        let (mx, my) = (f.sx(qx).max(f.x0).min(f.x1), f.sy(qy).max(f.y0).min(f.y1));
        let upper = y < f.y0 + 9.0;
        let mut found = over.filter(|_| upper).map(|y| (x, y));
        'look: for row in 0..12 {
            for step in 0..40 {
                if found.is_some() {
                    break 'look;
                }
                let (x, y) = (x + across * step as f64, y + down * row as f64);
                let b = box_at(x, y);
                let within = if across > 0.0 { b[2] <= mx } else { b[0] >= mx };
                let level = if down > 0.0 { b[3] <= my } else { b[1] >= my };
                if (row > 0 && !level) || (step > 0 && !within) {
                    break;
                }
                if clear.free(&b) {
                    found = Some((x, y));
                    break 'look;
                }
            }
        }
        let (tx, ty) = found.unwrap_or((x, y));
        let b = box_at(tx, ty);
        if found.is_none() {
            *crowded = *crowded || (upper && over.is_none() && f.y1 - f.y0 >= 100.0);
            p.push(plate_of(k, b));
        }
        p.push(text_w(tx, ty, s, k.tick, &k.text, anchor, 0.0, 600));
        held.push(b);
    }
    held
}

struct Cell {
    i: f64,
    j: f64,
    rows: Vec<usize>,
    n: usize,
    lit: bool,
    /// The zones its points are in.
    zones: Vec<usize>,
}

/// Draws the cells; returns the points of the fullest.
fn density_cells(
    out: &mut Out,
    k: &Look,
    o: &Value,
    pts: &[Pt],
    r: f64,
    f: &Frame,
    zones: Option<&Bands>,
) -> usize {
    let dx = r * 3f64.sqrt();
    let dy = r * 1.5;
    let mut ix: HashMap<String, usize> = HashMap::new();
    let mut cells: Vec<Cell> = Vec::new();
    for q in pts {
        let px = f.sx(q.x) - f.x0;
        let py = f.sy(q.y) - f.y0;
        // the nearest centre among the two nearest rows of hexagons
        let fj = py / dy;
        let j0 = (fj + 0.5).floor();
        let j1 = if fj >= j0 { j0 + 1.0 } else { j0 - 1.0 };
        let (mut bi, mut bj, mut best) = (0.0, j0, f64::INFINITY);
        for j in [j0, j1] {
            let i = (px / dx - odd(j) / 2.0 + 0.5).floor();
            let cx = (i + odd(j) / 2.0) * dx;
            let cy = j * dy;
            let d = (px - cx) * (px - cx) + (py - cy) * (py - cy);
            if d < best {
                best = d;
                bi = i;
                bj = j;
            }
        }
        let key = format!("{},{}", bi as i64, bj as i64);
        let c = match ix.get(&key) {
            Some(&c) => c,
            None => {
                ix.insert(key, cells.len());
                cells.push(Cell {
                    i: bi,
                    j: bj,
                    rows: Vec::new(),
                    n: 0,
                    lit: false,
                    zones: Vec::new(),
                });
                cells.len() - 1
            }
        };
        let Some(cell) = cells.get_mut(c) else { continue };
        cell.n += 1;
        if cell.rows.len() < MAX_CELL_ROWS {
            cell.rows.push(q.row);
        }
        cell.lit = cell.lit || q.lit;
        if let Some(i) = zones.map(|z| z.zone(q.x, q.y))
            && !cell.zones.contains(&i)
        {
            cell.zones.push(i);
        }
    }
    let most = cells.iter().map(|c| c.n).max().unwrap_or(1).max(1);
    let rr = r * 0.95;
    let s = 3f64.sqrt() / 2.0;
    for (b, c) in cells.iter().enumerate() {
        let cx = f.x0 + (c.i + odd(c.j) / 2.0) * dx;
        let cy = f.y0 + c.j * dy;
        let shape = [
            (cx, cy - rr),
            (cx + rr * s, cy - rr / 2.0),
            (cx + rr * s, cy + rr / 2.0),
            (cx, cy + rr),
            (cx - rr * s, cy + rr / 2.0),
            (cx - rr * s, cy - rr / 2.0),
        ];
        let m = poly(
            &shape,
            &density_tone(k, o, (c.n as f64 / most as f64).sqrt()),
            1.0,
        )
        .inked(Ink::Size((c.n as f64 / most as f64).sqrt()));
        let first = c.rows.first().map_or(-1, |r| *r as i64);
        let mut extra = json!({"cell": b, "n": c.n, "rows": c.rows});
        if let Some(z) = zones {
            let mut l = c.zones.clone();
            l.sort_unstable();
            let names: Vec<&str> = l
                .iter()
                .filter_map(|i| Some(z.zones.get(*i)?.label.as_str()))
                .collect();
            extra["zone"] = json!(names.join(", "));
        }
        if !c.lit {
            extra["fade"] = json!(true);
        }
        out.hit(first, extra);
        out.prims.push(if c.lit { m } else { dim(m) });
    }
    most
}

fn strip_marks(p: &mut Vec<Prim>, k: &Look, o: &Value, mode: &str, pts: &[Pt], f: &Frame) {
    let ink = opt_color(o, "marginalColor", &k.color(0));
    let whisker = axis_ink(o, k);
    let tone = mix(&ink, &k.surface, 0.35);
    let (x0, x1, y0, y1) = (f.x0, f.x1, f.y0, f.y1);
    if mode == "histogram" {
        let mut cx = [0usize; BINS];
        let mut cy = [0usize; BINS];
        for q in pts {
            if let Some(c) = cx.get_mut(bin_of(q.x, &f.xd)) {
                *c += 1;
            }
            if let Some(c) = cy.get_mut(bin_of(q.y, &f.yd)) {
                *c += 1;
            }
        }
        let mut most = 1;
        for b in 0..BINS {
            most = most.max(cx[b]).max(cy[b]);
        }
        let tall = STRIP - 8.0;
        let bw = (x1 - x0) / BINS as f64;
        let bh = (y1 - y0) / BINS as f64;
        for b in 0..BINS {
            let bf = b as f64;
            if cx[b] > 0 {
                let hh = (tall * cx[b] as f64) / most as f64;
                p.push(k.bar(
                    x0 + bf * bw + 0.5,
                    y0 - 4.0 - hh,
                    (bw - 1.0).max(0.5),
                    hh,
                    &tone,
                    "b",
                ));
            }
            if cy[b] > 0 {
                let ww = (tall * cy[b] as f64) / most as f64;
                p.push(k.bar(
                    x1 + 4.0,
                    y1 - (bf + 1.0) * bh + 0.5,
                    ww,
                    (bh - 1.0).max(0.5),
                    &tone,
                    "l",
                ));
            }
        }
        return;
    }
    let xs: Vec<f64> = pts.iter().map(|q| q.x).collect();
    let ys: Vec<f64> = pts.iter().map(|q| q.y).collect();
    let fx = five_of(&xs);
    let fy = five_of(&ys);
    // along x, over the plot
    let cy = y0 - STRIP / 2.0;
    p.push(line(f.sx(fx[0]), cy, f.sx(fx[1]), cy, &whisker, 1.0));
    p.push(line(f.sx(fx[3]), cy, f.sx(fx[4]), cy, &whisker, 1.0));
    p.push(line(f.sx(fx[0]), cy - 4.0, f.sx(fx[0]), cy + 4.0, &whisker, 1.0));
    p.push(line(f.sx(fx[4]), cy - 4.0, f.sx(fx[4]), cy + 4.0, &whisker, 1.0));
    p.push(k.boxed(f.sx(fx[1]), cy - 7.0, f.sx(fx[3]) - f.sx(fx[1]), 14.0, &ink));
    p.push(line(f.sx(fx[2]), cy - 7.0, f.sx(fx[2]), cy + 7.0, &ink, 2.0));
    // along y, beside the plot
    let cx = x1 + STRIP / 2.0;
    p.push(line(cx, f.sy(fy[0]), cx, f.sy(fy[1]), &whisker, 1.0));
    p.push(line(cx, f.sy(fy[3]), cx, f.sy(fy[4]), &whisker, 1.0));
    p.push(line(cx - 4.0, f.sy(fy[0]), cx + 4.0, f.sy(fy[0]), &whisker, 1.0));
    p.push(line(cx - 4.0, f.sy(fy[4]), cx + 4.0, f.sy(fy[4]), &whisker, 1.0));
    p.push(k.boxed(cx - 7.0, f.sy(fy[3]), 14.0, f.sy(fy[1]) - f.sy(fy[3]), &ink));
    p.push(line(cx - 7.0, f.sy(fy[2]), cx + 7.0, f.sy(fy[2]), &ink, 2.0));
}

/// The least-squares line of `pts`, their means `mx` and `my`: its height at 0 and its slope.
fn trend_of(pts: &[Pt], mx: f64, my: f64) -> Option<(f64, f64)> {
    let (mut sxx, mut sxy) = (0.0, 0.0);
    for q in pts {
        sxx += (q.x - mx) * (q.x - mx);
        sxy += (q.x - mx) * (q.y - my);
    }
    (pts.len() >= 2 && sxx > 0.0).then(|| (my - sxy / sxx * mx, sxy / sxx))
}

/// The least-squares line and its R² text, placed clear of the boxes `avoid`, and of the points and the
/// line (`clear`), where it can; returns the text's box (`None`: no line).
#[allow(clippy::too_many_arguments)]
fn trend_marks(
    p: &mut Vec<Prim>,
    k: &Look,
    o: &Value,
    pts: &[Pt],
    mx: f64,
    my: f64,
    f: &Frame,
    avoid: &[[f64; 4]],
    clear: &Clear,
) -> Option<[f64; 4]> {
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for q in pts {
        sxx += (q.x - mx) * (q.x - mx);
        sxy += (q.x - mx) * (q.y - my);
        syy += (q.y - my) * (q.y - my);
    }
    if pts.len() < 2 || sxx.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return None;
    }
    let b = sxy / sxx;
    let a = my - b * mx;
    let (xa, xb) = (f.xd.lo, f.xd.hi);
    let ya = a + b * xa;
    let dyv = a + b * xb - ya;
    let (mut t0, mut t1): (f64, f64) = (0.0, 1.0);
    if dyv != 0.0 {
        let tl = (f.yd.lo - ya) / dyv;
        let th = (f.yd.hi - ya) / dyv;
        t0 = t0.max(tl.min(th));
        t1 = t1.min(tl.max(th));
    }
    if t0.partial_cmp(&t1) != Some(Ordering::Less) {
        return None;
    }
    let ax = f.sx(xa + (xb - xa) * t0);
    let ay = f.sy(ya + dyv * t0);
    let bx = f.sx(xa + (xb - xa) * t1);
    let by = f.sy(ya + dyv * t1);
    let ink = opt_color(o, "trendColor", &k.label);
    p.push(line(ax, ay, bx, by, &ink, 1.5));
    let r2v = if syy > 0.0 { (sxy * sxy) / (sxx * syy) } else { 1.0 };
    let s = format!("R² = {}", local_num(&fmt_fixed(r2v, 2), f.lang));
    let tw = est(&s, k.tick);
    // above the line's end, below it, a line further up and down, above and below its start,
    // then the plot's top left and bottom right corners and its middle: the first place clear of every point
    // label (`avoid`), else the first
    let far = 8.0 + k.tick + 3.0;
    let places = [
        (bx - 4.0, by - 8.0),
        (bx - 4.0, by + 8.0),
        (bx - 4.0, by - far),
        (bx - 4.0, by + far),
        (ax + 4.0 + tw, ay - 8.0),
        (ax + 4.0 + tw, ay + 8.0),
        (f.x0 + 4.0 + tw, f.y0 + 6.0),
        (f.x1 - 4.0, f.y1 - 6.0),
        ((f.x0 + f.x1 + tw) / 2.0, f.y0 + 6.0),
        ((f.x0 + f.x1 + tw) / 2.0, f.y1 - 6.0),
    ];
    let place = |(px, py): (f64, f64)| {
        let tx = px.max(f.x0 + tw + 2.0);
        let ty = py.max(f.y0 + 6.0).min(f.y1 - 6.0);
        (tx, ty, [tx - tw, ty - k.tick / 2.0, tx, ty + k.tick / 2.0])
    };
    let (tx, ty, boxed) = [true, false]
        .into_iter()
        .flat_map(|alone| places.iter().map(move |q| (alone, place(*q))))
        .find(|(alone, (_, _, b))| !avoid.iter().any(|a| meets(a, b)) && (!alone || clear.free(b)))
        .map(|(_, at)| at)
        .unwrap_or_else(|| place((bx - 4.0, by - 8.0)));
    p.push(text_w(tx, ty, s, k.tick, &ink, "end", 0.0, 600));
    Some(boxed)
}

//! BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+"): a scatter chart that draws its points
//! one by one, turns into a heat map of hexagonal cells past [`MANY`] of them or when asked ([`crate::crowd`]),
//! can add marginal histograms or box strips on both axes, a least-squares trend
//! line, quadrant lines at averages or given values with their labels, and labels on the top N
//! or the selected points, and zones coloured by thresholds ([`super::bands`]). Markers can be filled, bordered or both, sized by a measure and
//! coloured by a legend. The Rust twin of `crates/engine/src/chart_pack/scatter.ts`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::bands::{self, Bands, quantile};
use super::scales::Scale;
use super::{
    Out, PAD, axis_ink, cell_label, cell_num, cell_text, dashes, est, fit, grid_line, highlighted, hl_num,
    lang_of, legend, legend_aside, legend_foot, legend_place, legend_row, legend_title, line, look_of,
    opt_bool, opt_color, opt_enum, opt_num, opt_num_or_none, opt_text, options_of, other_ink, pct_label,
    places_of, plot_back, poly, rows_of, text, text_in, unit_of,
};
use crate::clear::Clear;
use crate::crowd::{self, Crowd, Heat, MANY, Part};
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, dim, mix, text_w};
use crate::named::Named;
use crate::room;
use crate::side_legend;
use crate::spec::{Deco, Domain, Prim, dressed, fmt_fixed, inside, local_num, r2};
use crate::visual_words;
use crate::zones::Pass;

pub use crate::cuts::MAX_ROWS;
/// Most points read, and drawn when asked for one by one; of more, the engine gives a sample.
pub const MAX_POINTS: usize = 100_000;
/// Most legend groups; past them the last one, Other, holds the rest.
pub const MAX_GROUPS: usize = 12;
/// Most point labels.
pub const MAX_LABELS: usize = 50;
/// Bins of a marginal histogram.
const BINS: usize = 20;
/// The side of a marginal strip.
const STRIP: f64 = 40.0;
/// The least width and height of a visual with marginal strips.
const STRIPS: (f64, f64) = (200.0, 160.0);

/// The input cell of the measure that colours the cells of the heat map.
const COLOR: usize = 5;

struct Pt {
    row: usize,
    x: f64,
    y: f64,
    s: Option<f64>,
    g: usize,
    /// What it gives for the colour of its cell.
    color: Option<f64>,
    /// Not left out by another visual's highlight.
    lit: bool,
}

/// The plot's frame: its domains and pixel bounds, and the language its numbers are written in.
struct Frame {
    xd: Domain,
    yd: Domain,
    scales: [Scale; 2],
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
    lang: &'static str,
}

impl Frame {
    fn sx(&self, v: f64) -> f64 {
        self.scales[0].place(v, &self.xd, self.x0, self.x1)
    }

    fn sy(&self, v: f64) -> f64 {
        self.scales[1].place(v, &self.yd, self.y1, self.y0)
    }

    /// The pixels of a place given in what the axes are even in.
    fn even(&self, (x, y): (f64, f64)) -> (f64, f64) {
        (
            self.scales[0].place_even(x, &self.xd, self.x0, self.x1),
            self.scales[1].place_even(y, &self.yd, self.y1, self.y0),
        )
    }
}

/// The scales of the two axes.
fn scales_of(o: &Value) -> [Scale; 2] {
    [
        Scale::of(o, "xLog", "xReversed"),
        Scale::of(o, "yLog", "yReversed"),
    ]
}

fn name_of(input: &Value, k: usize) -> String {
    input
        .get("names")
        .and_then(|l| l.get(k))
        .and_then(Value::as_str)
        .map(|s| s.chars().take(80).collect())
        .unwrap_or_default()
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

fn bin_of(v: f64, d: &Domain, scale: Scale) -> usize {
    let b = scale.place(v, d, 0.0, BINS as f64).floor();
    b.clamp(0.0, (BINS - 1) as f64) as usize
}

/// What the drawing says of all its points, whichever of them are drawn: worked out of the points the layout
/// is given, or by the engine from every row ([`figures_of`], the input's `figures`).
#[derive(Debug, Clone, Default, PartialEq)]
struct Figures {
    n: usize,
    /// The averages of X and Y.
    mean: [f64; 2],
    /// The averages of what the axes are even in, and the sums of the squares and of the product of the points'
    /// distances from them: x², xy, y².
    middle: [f64; 2],
    sums: [f64; 3],
    x: [f64; 2],
    y: [f64; 2],
    /// The five numbers of the box strips.
    boxes: Option<[[f64; 5]; 2]>,
    /// The points of each bin of the histograms.
    bins: Option<[Vec<usize>; 2]>,
    /// The thresholds of the zones on each axis, how many are left out, and the points of each zone.
    cuts: Option<[Vec<f64>; 2]>,
    left: usize,
    zones: Vec<usize>,
    /// The points of the quadrants: top right, top left, bottom left, bottom right.
    quadrants: [usize; 4],
    /// With a trend line per group, each one's: its legend text and its [`Fit`].
    groups: Vec<(String, Fit)>,
}

/// What a least-squares line is drawn from, in what the axes are even in: how many points, the averages of X and Y,
/// the sums of x² and xy about them, and the least and greatest X.
type Fit = [f64; 7];

/// The [`Fit`] of each group of the points at `xs` and `ys`, named by `keys`, in the order first seen.
fn fits(keys: &[String], xs: &[f64], ys: &[f64]) -> Vec<(String, Fit)> {
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<(String, Fit)> = Vec::new();
    let mut place = |k| {
        let next = at.len();
        *at.entry(k).or_insert(next)
    };
    let of: Vec<usize> = keys.iter().map(|k| place(k.as_str())).collect();
    let points = || of.iter().zip(keys).zip(xs.iter().zip(ys));
    for ((g, key), (x, y)) in points() {
        if *g == out.len() {
            out.push((key.clone(), [0.0, 0.0, 0.0, 0.0, 0.0, *x, *x]));
        }
        if let Some((_, f)) = out.get_mut(*g) {
            (f[0], f[1], f[2]) = (f[0] + 1.0, f[1] + x, f[2] + y);
            (f[5], f[6]) = (f[5].min(*x), f[6].max(*x));
        }
    }
    for (_, f) in &mut out {
        (f[1], f[2]) = (f[1] / f[0], f[2] / f[0]);
    }
    for ((g, _), (x, y)) in points() {
        if let Some((_, f)) = out.get_mut(*g) {
            f[3] += (x - f[1]) * (x - f[1]);
            f[4] += (x - f[1]) * (y - f[2]);
        }
    }
    out
}

/// The settings that decide which figures are worked out.
struct Kinds {
    marginals: &'static str,
    quadrants: bool,
    /// The quadrants' lines, when they are not at the averages.
    at: Option<(f64, f64)>,
    scales: [Scale; 2],
}

impl Kinds {
    fn of(o: &Value) -> Kinds {
        let by_value = opt_enum(o, "quadrantAt", &["average", "value"], "average") == "value";
        let at = |k: &str| opt_num(o, k, -1e15, 1e15, 0.0);
        Kinds {
            marginals: opt_enum(o, "marginals", &["none", "histogram", "box"], "none"),
            quadrants: opt_bool(o, "quadrants", false),
            at: by_value.then(|| (at("quadrantX"), at("quadrantY"))),
            scales: scales_of(o),
        }
    }
}

/// The numbers of the list `v`.
fn numbers(v: &Value) -> Vec<f64> {
    let l = v.as_array().into_iter().flatten();
    l.map(|x| x.as_f64().unwrap_or(0.0)).collect()
}

fn few<const N: usize>(v: &Value) -> Option<[f64; N]> {
    numbers(v).try_into().ok()
}

fn counts(v: &Value) -> Vec<usize> {
    let l = v.as_array().into_iter().flatten();
    l.map(|x| x.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0))
        .collect()
}

impl Figures {
    fn to_json(&self) -> Value {
        json!({
            "n": self.n,
            "mean": self.mean,
            "middle": self.middle,
            "sums": self.sums,
            "x": self.x,
            "y": self.y,
            "boxes": self.boxes,
            "bins": self.bins,
            "cuts": self.cuts,
            "left": self.left,
            "zones": self.zones,
            "quadrants": self.quadrants,
            "groups": self.groups,
        })
    }

    /// The figures the input gives ([`Figures::to_json`]); `None` when it gives none that can be read.
    fn read(v: &Value) -> Option<Figures> {
        let n = |k: &str| v.get(k)?.as_u64().and_then(|n| usize::try_from(n).ok());
        let two = |k: &str| v.get(k).and_then(Value::as_array).filter(|l| l.len() == 2);
        Some(Figures {
            n: n("n").filter(|n| *n > 0)?,
            mean: few(v.get("mean")?)?,
            middle: few(v.get("middle")?)?,
            sums: few(v.get("sums")?)?,
            x: few(v.get("x")?)?,
            y: few(v.get("y")?)?,
            boxes: two("boxes").and_then(|l| Some([few(l.first()?)?, few(l.get(1)?)?])),
            bins: two("bins").and_then(|l| Some([counts(l.first()?), counts(l.get(1)?)])),
            cuts: two("cuts").and_then(|l| {
                let of = |i: usize| -> Option<Vec<f64>> {
                    Some(
                        numbers(l.get(i)?)
                            .into_iter()
                            .take(bands::MAX_THRESHOLDS)
                            .collect(),
                    )
                };
                Some([of(0)?, of(1)?])
            }),
            left: n("left").unwrap_or(0),
            zones: counts(v.get("zones").unwrap_or(&Value::Null)),
            quadrants: counts(v.get("quadrants")?).try_into().ok()?,
            groups: v
                .get("groups")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|g| Some((g.get(0)?.as_str()?.to_string(), few(g.get(1)?)?)))
                .collect(),
        })
    }

    /// Of the points at `xs` and `ys`, with the thresholds the measures give (`given`), and the legend's texts
    /// (`keys`) where each group has its trend line.
    fn of(o: &Value, xs: &[f64], ys: &[f64], given: [&[Option<f64>]; 2], keys: Option<&[String]>) -> Figures {
        let n = xs.len();
        let k = Kinds::of(o);
        let mean = |l: &[f64]| l.iter().sum::<f64>() / n.max(1) as f64;
        let [sx, sy] = k.scales;
        let of = |s: Scale, l: &[f64]| -> Vec<f64> { l.iter().map(|v| s.even(*v)).collect() };
        // what a line is fitted to is what the axes show: a straight one on a logarithmic axis too
        let (ex, ey) = (of(sx, xs), of(sy, ys));
        let (mx, my) = (mean(&ex), mean(&ey));
        let mut sums = [0.0; 3];
        for (x, y) in ex.iter().zip(&ey) {
            sums[0] += (x - mx) * (x - mx);
            sums[1] += (x - mx) * (y - my);
            sums[2] += (y - my) * (y - my);
        }
        let ends = |l: &[f64]| {
            let lo = l.iter().copied().fold(f64::INFINITY, f64::min);
            [lo, l.iter().copied().fold(f64::NEG_INFINITY, f64::max)]
        };
        let mut out = Figures {
            n,
            mean: [mean(xs), mean(ys)],
            middle: [mx, my],
            sums,
            groups: keys.map(|k| fits(k, &ex, &ey)).unwrap_or_default(),
            x: ends(xs),
            y: ends(ys),
            ..Figures::default()
        };
        let at = out.quadrants_at(&k);
        if opt_bool(o, "zones", false) {
            let (tx, left) = bands::thresholds(given[0], o, &bands::X, xs);
            let (ty, more) = bands::thresholds(given[1], o, &bands::Y, ys);
            out.left = left + more;
            out.cuts = match (tx.is_empty() && ty.is_empty(), k.quadrants) {
                (false, _) => Some([tx, ty]),
                (true, true) => Some([vec![at.0], vec![at.1]]),
                (true, false) => None,
            };
        }
        if let Some([tx, ty]) = &out.cuts {
            out.zones = vec![0; (tx.len() + 1) * (ty.len() + 1)];
            for (x, y) in xs.iter().zip(ys) {
                if let Some(c) = out.zones.get_mut(bands::zone_at(tx, ty, *x, *y)) {
                    *c += 1;
                }
            }
        }
        if k.quadrants {
            for (x, y) in xs.iter().zip(ys) {
                let i = match (*y >= at.1, *x >= at.0) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, false) => 2,
                    (false, true) => 3,
                };
                if let Some(c) = out.quadrants.get_mut(i) {
                    *c += 1;
                }
            }
        }
        if k.marginals == "box" {
            out.boxes = Some([five_of(&ex).map(|v| sx.real(v)), five_of(&ey).map(|v| sy.real(v))]);
        }
        if k.marginals == "histogram" {
            let (xd, yd) = out.domains(o, &k);
            let count = |l: &[f64], d: &Domain, scale: Scale| {
                let mut bins = vec![0; BINS];
                for v in l {
                    if let Some(c) = bins.get_mut(bin_of(*v, d, scale)) {
                        *c += 1;
                    }
                }
                bins
            };
            out.bins = Some([count(xs, &xd, sx), count(ys, &yd, sy)]);
        }
        out
    }

    /// Where the quadrants' lines stand.
    fn quadrants_at(&self, k: &Kinds) -> (f64, f64) {
        k.at.unwrap_or((self.mean[0], self.mean[1]))
    }

    /// The two axes: over the points, and the lines of the quadrants or of the zones.
    fn domains(&self, o: &Value, k: &Kinds) -> (Domain, Domain) {
        let (mut xs, mut ys) = (self.x.to_vec(), self.y.to_vec());
        match &self.cuts {
            Some([tx, ty]) => {
                xs.extend(tx);
                ys.extend(ty);
            }
            None if k.quadrants => {
                let (qx, qy) = self.quadrants_at(k);
                xs.push(qx);
                ys.push(qy);
            }
            None => {}
        }
        let of = |s: Scale, l: &[f64], start: &str, end: &str| {
            s.domain(l, opt_num_or_none(o, start), opt_num_or_none(o, end), 5.0)
        };
        let [x, y] = k.scales;
        (of(x, &xs, "xStart", "xEnd"), of(y, &ys, "yStart", "yEnd"))
    }

    /// The least-squares line, in what the axes are even in: its height at 0 and its slope.
    fn trend(&self) -> Option<(f64, f64)> {
        let [sxx, sxy, _] = self.sums;
        (self.n >= 2 && sxx > 0.0).then_some((self.middle[1] - sxy / sxx * self.middle[0], sxy / sxx))
    }
}

/// The figures of every point of a visual (the input's `figures`): its options `o`, its rows, what it asks of
/// them, and the columns of the measures that give thresholds on X and on Y.
pub fn figures_of(
    o: &Value,
    a: &crowd::Asked,
    rows: &dyn crate::lines::Rows,
    limits: [&[usize]; 2],
) -> Value {
    let (xs, ys, at) = crowd::places(a, rows);
    let given = limits.map(|l| -> Vec<Option<f64>> {
        let of = |c: &usize| bands::one_number(at.iter().map(|r| cell_num(Some(&rows.value(*r, *c)))));
        l.iter().map(of).collect()
    });
    let keys = a.legend.filter(|_| by_group(o)).map(|c| {
        let text = |r: &usize| cell_text(Some(&rows.value(*r, c)));
        at.iter().map(text).collect::<Vec<String>>()
    });
    Figures::of(o, &xs, &ys, [&given[0], &given[1]], keys.as_deref()).to_json()
}

/// Whether each group has its trend line.
fn by_group(o: &Value) -> bool {
    opt_bool(o, "trendLine", false) && opt_bool(o, "trendGroups", false)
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
    // what the engine says of all the points, when it does not give each of them
    let crowd = input.get("crowd").and_then(Crowd::of);
    let heat = crowd.as_ref().and_then(|c| c.heat.as_ref());
    let lit = highlighted(input);
    let mut groups: Vec<String> = Vec::new();
    // the groups past the last place are one, Other
    let scales = scales_of(o);
    let on = |v: Option<&Value>, s: Scale| cell_num(v).is_some_and(|v| s.holds(v));
    let drawn = |r: &&&[Value]| on(r.get(2), scales[0]) && on(r.get(3), scales[1]);
    let every = crowd.iter().flat_map(|c| &c.legend).map(|v| cell_text(Some(v)));
    let names = every.chain(rows.iter().filter(drawn).map(|r| cell_text(r.get(1))));
    let (group_ix, more) = places_of(names, MAX_GROUPS);
    let other = |g: usize| more > 0 && g + 1 == MAX_GROUPS;
    out.cuts.add("Series grouped as Other: {0}", more);
    let group_name = |g: usize, v: Option<&Value>| {
        if other(g) {
            visual_words::word(lang, "Other").to_string()
        } else {
            cell_label(input, 1, v)
        }
    };
    for (g, v) in crowd.iter().flat_map(|c| &c.legend).enumerate().take(MAX_GROUPS) {
        groups.push(group_name(g, Some(v)));
    }
    let mut pts: Vec<Pt> = Vec::new();
    let mut unplaced = crowd.as_ref().map_or(0, |c| c.unplaced);
    for (i, r) in rows.iter().enumerate() {
        let (Some(x), Some(y)) = (cell_num(r.get(2)), cell_num(r.get(3))) else {
            continue;
        };
        if !(scales[0].holds(x) && scales[1].holds(y)) {
            unplaced += 1;
            continue;
        }
        let g = group_ix.get(&cell_text(r.get(1))).copied().unwrap_or(0);
        if g == groups.len() {
            groups.push(group_name(g, r.get(1)));
        }
        pts.push(Pt {
            row: i,
            x,
            y,
            s: cell_num(r.get(4)),
            g,
            color: cell_num(r.get(COLOR)),
            lit: !lit || hl_num(input, i).is_some(),
        });
    }
    out.cuts
        .add("Zero or less, not on a logarithmic axis: {0}", unplaced);
    if pts.is_empty() && heat.is_none_or(|h| h.cells.is_empty()) {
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
    let threshold = opt_num(o, "densityThreshold", 100.0, MANY as f64, MANY as f64);
    let hex_size = opt_num(o, "hexSize", 4.0, 40.0, 10.0);
    let kinds = Kinds::of(o);
    let marginals = kinds.marginals;
    let trend = opt_bool(o, "trendLine", false);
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
    let all = crowd
        .as_ref()
        .and_then(|_| input.get("figures").and_then(Figures::read));
    let part = all.is_some();
    let fig = all.unwrap_or_else(|| {
        let of = |v: fn(&Pt) -> f64| pts.iter().map(v).collect::<Vec<f64>>();
        let at: Vec<usize> = pts.iter().map(|q| q.row).collect();
        let given = [&bands::X, &bands::Y].map(|axis| bands::measured(input, axis, &at));
        let text = |q: &Pt| cell_text(rows.get(q.row).and_then(|r| r.get(1)));
        let keys = by_group(o).then(|| pts.iter().map(text).collect::<Vec<String>>());
        Figures::of(
            o,
            &of(|q| q.x),
            &of(|q| q.y),
            [&given[0], &given[1]],
            keys.as_deref(),
        )
    });
    let (qx, qy) = fig.quadrants_at(&kinds);
    out.cuts.add("Thresholds not drawn: {0}", fig.left);
    // the zones take the quadrants' place
    let corners = kinds.quadrants && fig.cuts.is_some();
    let quadrants = kinds.quadrants && !corners;
    let (xd, yd) = fig.domains(o, &kinds);
    let k = k.led_by(groups.iter().map(String::as_str));
    let by_name = Named::of(&k);
    // the groups' colours, or the one marker colour set
    let colors: Vec<String> = (0..groups.len())
        .map(|i| {
            if other(i) {
                other_ink(&k)
            } else {
                let own = opt_color(o, "markerColor", &k.color(i));
                by_name.ink(groups.get(i).map_or("", String::as_str), own)
            }
        })
        .collect();
    let mut zones = fig.cuts.clone().map(|[tx, ty]| {
        let names = [
            "labelBottomLeft",
            "labelBottomRight",
            "labelTopLeft",
            "labelTopRight",
        ];
        let corners = corners.then(|| names.map(|n| opt_text(o, n, 60)));
        let at = pts.iter().map(|q| (q.row, q.x, q.y));
        let drawn: Vec<usize> = pts.iter().map(|q| q.row).collect();
        let told = bands::told(input, &drawn);
        out.cuts.add("Names and colors of zones not read: {0}", told.left);
        let mut z = Bands::of(o, &k, lang, (tx, ty), at, corners, &told);
        if part {
            z.count_all(&fig.zones);
        }
        z
    });
    let crowded = density == "on" || (density == "auto" && pts.len() as f64 > threshold);
    let use_density = heat.is_some() || (crowd.is_none() && crowded);
    k.push_card(&mut out.prims, w, h);
    // (points in their zone's colour have none of their group)
    let zoned = zones.as_ref().is_some_and(|z| z.points) && !use_density;
    let named = show_legend
        && !zoned
        && !place.is_empty()
        && !(groups.len() == 1 && groups.first().is_some_and(String::is_empty));
    // the legend at the left or right takes its column from the plot
    // (cells of a density view have no group: a scale of their colours takes the legend's row)
    // (those of several values take the colour of most of their points: the legend stays, its scale under it)
    let by_measure = use_density
        && !k.earlier
        && (pts.iter().any(|q| q.color.is_some())
            || heat.is_some_and(|h| h.cells.iter().any(|c| c.color.is_some())));
    let several = !by_measure
        && use_density
        && !k.earlier
        && groups.len() > 1
        && opt_color(o, "densityColor", "").is_empty();
    let inks = several.then_some(colors.as_slice());
    let scaled = use_density && !k.earlier && !several;
    // (the scale has the legend's zone where it takes its place, and where that zone is set)
    let own_zone = k
        .zones
        .as_ref()
        .is_some_and(|z| !z.text("legendZone", "side").is_empty() || z.num("legendZone", "size").is_some());
    let legended = groups.len() > 1 || groups.first().is_some_and(|g| !g.is_empty());
    let zoned_scale = show_legend && scaled && (legended || own_zone);
    // the zones' names go where the legend does, under those of the groups in a column
    let mut parts: Vec<Vec<usize>> = Vec::new();
    let listed = zones
        .as_ref()
        .filter(|z| z.listed() && k.pass == Pass::Whole && side_legend::aside(place));
    let mut side = 0.0;
    if let Some(z) = listed {
        let own = if named && !scaled { groups.len() } else { 0 };
        let title = if own > 0 { lg_title.as_str() } else { "" };
        let list = |width: f64| {
            let of_groups = groups.iter().cloned().zip(colors.iter().cloned()).take(own);
            let items = of_groups.chain(z.entries(lang, tg.set.size, width));
            items.collect::<Vec<(String, String)>>()
        };
        let items = list(f64::INFINITY);
        let names = items.iter().map(|i| i.0.as_str());
        side = side_legend::width(&k, title, names, Key::Bar, tg.set.size, w);
        if side > 0.0 {
            let at = side_legend::Side {
                place,
                wide: side,
                title,
                ink: &k.label,
                key: Key::Bar,
                first: super::table::whole(input.get("legendFirst"), 1_000_000, 0),
            };
            let ink = |i: usize| if i < own { Ink::Shape(i) } else { Ink::Empty };
            let from = out.prims.len();
            let items = list(side_legend::room(&k, side, Key::Bar.reach(&k)));
            let items = items.iter().map(|(n, c)| (n.as_str(), c.as_str()));
            out.legend = side_legend::draw(&mut out.prims, &k, &at, items, &tg, (w, h), &ink);
            // (the first of them in view, when the reader has scrolled the column)
            let first = out.legend.as_ref().map_or(0, |v| v.first.saturating_sub(own));
            parts = z.in_column(&mut out.prims, &k, from, first);
            out.beside(place, side);
        }
    }
    let side = if side > 0.0 {
        side
    } else if named && !scaled {
        let size = (w, h);
        legend_aside(
            &mut out,
            input,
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
    let mut bottom = if legend_top { 0.0 } else { legend_row };
    // the zones' names, in rows of their own: under the legend's, or over it at the foot
    let first = super::table::whole(input.get("legendFirst"), 1_000_000, 0);
    let mut zone_rows = None;
    if let Some(z) = zones.as_ref().filter(|_| parts.is_empty()) {
        if legend_top {
            let want = out.legend.is_none().then_some(first);
            let (high, l, view) = z.rows(&mut out.prims, &k, (PAD, top, w - PAD, h), &tg, lang, want);
            top += high;
            parts = l;
            out.legend = out.legend.take().or(view);
        } else {
            let (high, ..) = z.rows(&mut Vec::new(), &k, (PAD, 0.0, w - PAD, h), &tg, lang, None);
            bottom += high;
            zone_rows = Some(h - PAD - bottom);
        }
    }
    let [unit_x, unit_y] = [2, 3].map(|k| unit_of(input, &super::waterfall::format_at(input, k), lang));
    let y_max = yd.lo.abs().max(yd.hi.abs());
    let y_labels: Vec<String> = yd
        .ticks
        .iter()
        .map(|t| unit_y.label(&ty, *t, y_max, lang, scales[1].tick(*t, &yd, &unit_y, lang)))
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
    let total = crowd.as_ref().map_or(pts.len(), |c| c.points);
    let sampled = crowd.as_ref().and_then(|c| c.drawn);
    // points asked for one by one where they are too many to be read
    let forced = !use_density && total > MANY;
    let noted = of_all.is_some() || density_said || forced;
    let title_row = if !k.earlier && x_title.is_empty() && noted {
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
        scales,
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
    let every_y = match scales[1].log {
        true => room::every(
            f.yd.ticks.len(),
            scales[1].apart(&f.yd, y1 - y0),
            ty.set.size + 1.0,
        ),
        false => room::ticks(&f.yd, y1 - y0, ty.set.size),
    };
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
    let x_labels: Vec<String> =
        f.xd.ticks
            .iter()
            .map(|t| scales[0].tick(*t, &f.xd, &unit_x, f.lang))
            .collect();
    let mut widest: f64 = 0.0;
    for l in &x_labels {
        widest = widest.max(est(l, tx.set.size));
    }
    let room = scales[0].apart(&f.xd, x1 - x0);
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
    if let (Some(y), Some(z)) = (zone_rows, &zones) {
        let want = out.legend.is_none().then_some(first);
        let (_, l, view) = z.rows(&mut out.prims, &k, (PAD, y, w - PAD, h), &tg, lang, want);
        parts = l;
        out.legend = out.legend.take().or(view);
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
    let whole = |n: usize| local_num(&fmt_fixed(n as f64, 0), lang);
    if density_said {
        let key = match k.earlier {
            true => "{0} points, density view",
            false => "Heat map of {0} points",
        };
        notes.push(visual_words::fill(lang, key, &[&whole(total)]));
    }
    match sampled {
        Some(drawn) => {
            notes.push(visual_words::fill(
                lang,
                "{0} of {1} points drawn",
                &[&whole(drawn), &whole(total)],
            ));
            out.cuts.drawn("{0} of {1} points drawn", &[drawn, total]);
        }
        None if forced => {
            let key = "{0} points: slow to draw and hard to read";
            notes.push(visual_words::fill(lang, key, &[&whole(total)]));
            out.cuts.drawn(key, &[total]);
        }
        None => {}
    }
    // a click draws them the other way, where someone can click
    let other_way = match input.get("asks").and_then(Value::as_bool) == Some(true) {
        true if use_density => Some(("Show the points", "points")),
        true if forced => Some(("Show the heat map", "heat")),
        _ => None,
    };
    // where the scale of the counts goes, when the legend has its own row
    let mut scale_at = 0.0;
    if !notes.is_empty() {
        let room = if x_title.is_empty() {
            x1 - x0
        } else {
            (x1 - x0) / 2.0
        };
        let s = fit(&notes.join(" · "), k.tick, room);
        let y = h - PAD - 5.0 - bottom;
        if let Some((what, to)) = other_way.filter(|_| !s.is_empty()) {
            let word = visual_words::word(lang, what).to_string();
            let taken = if x_title.is_empty() {
                0.0
            } else {
                est(&x_title, txt.set.size) + 8.0
            };
            let x = x0 + est(&s, k.tick) + 10.0;
            // (without room beside the note, the word is said by the note's own tooltip)
            if x + est(&word, k.tick) <= x1 - taken {
                out.hit(-1, json!({"drawing": to, "say": what}));
                let ink = k.label.to_string();
                scale_at = x + est(&word, k.tick) + 14.0;
                out.prims
                    .push(text_w(x, y, word, k.tick, &ink, "start", 0.0, 600));
            } else {
                out.hit(-1, json!({"drawing": to, "say": what}));
            }
        }
        if !s.is_empty() {
            let taken = if x_title.is_empty() {
                0.0
            } else {
                est(&x_title, txt.set.size) + 8.0
            };
            if scale_at == 0.0 && x0 + est(&s, k.tick) + 150.0 <= x1 - taken {
                scale_at = x0 + est(&s, k.tick) + 14.0;
            }
            if scale_at + 140.0 > x1 - taken {
                scale_at = 0.0;
            }
            out.prims.push(text(x0, y, s, k.tick, &k.text, "start"));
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
            &fig,
            (qx, qy),
            &f,
            &nothing,
            None,
            &mut *full,
        )
    } else {
        Vec::new()
    };
    // the marks: points (largest behind), or cells and the points far from the others
    let mut radius: Vec<f64> = vec![0.0; pts.len()];
    let mut alone: Vec<usize> = Vec::new();
    if use_density {
        let filled = match heat {
            Some(heat) => {
                // (the rows after them are of points named only)
                alone = (0..pts.len())
                    .filter(|i| pts.get(*i).is_some_and(|q| q.row < heat.far))
                    .collect();
                heat_cells(&mut out, &k, o, (heat, inks, &groups), &f, zones.as_ref())
            }
            None => density_cells(
                &mut out,
                &k,
                o,
                (&pts, &mut alone, inks, &groups),
                hex_size,
                &f,
                zones.as_ref(),
            ),
        };
        let said = filled.said(input, lang);
        if zoned_scale {
            let (names, tones, shares) = density_steps(&k, o, &said);
            let ink = |i: usize| Ink::Size(shares.get(i).copied().unwrap_or(1.0));
            let at = if legend_top { "Top" } else { "Bottom" };
            out.describe(&k, at, &said.0, &names, &tones, &tg, Key::Bar, &ink);
        }
        // (a legend's row holds it, when cells have no value of the legend to say)
        if !(zoned_scale && k.pass == crate::zones::Pass::Chart)
            && show_legend
            && !k.earlier
            && (several || !with_legend)
            && scale_at > 0.0
        {
            let grey = json!({"densityColor": other_ink(&k)});
            let tones = if several { &grey } else { o };
            let y = h - PAD - 5.0 - bottom;
            let mut own = tg.clone();
            own.set.size = k.tick;
            density_scale(&mut out.prims, &k, tones, &said, (scale_at, y), x1 + PAD, &own);
        }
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
                &said,
                (PAD, y + 5.0 + (tg.set.size - k.name).max(0.0) / 2.0),
                w,
                &tg,
            );
        }
    } else {
        alone.extend(0..pts.len());
    }
    {
        let given = crowd.as_ref().and_then(|c| c.size);
        let (mut smin, mut smax) = given.map_or((f64::INFINITY, f64::NEG_INFINITY), |[a, b]| (a, b));
        for s in pts.iter().filter_map(|q| q.s) {
            smin = smin.min(s);
            smax = smax.max(s);
        }
        let sized = smin <= smax;
        for i in &alone {
            let (Some(q), Some(r)) = (pts.get(*i), radius.get_mut(*i)) else {
                continue;
            };
            *r = match (sized, q.s) {
                (false, _) => size,
                (true, None) => size * 0.6,
                (true, Some(s)) if smax > smin => {
                    size * 0.6 + size * 1.8 * ((s - smin) / (smax - smin)).sqrt()
                }
                (true, Some(_)) => size,
            };
        }
        let rad = |i: usize| radius.get(i).copied().unwrap_or(0.0);
        let mut order = alone;
        order.sort_by(|a, b| cmp(rad(*b), rad(*a)).then(a.cmp(b)));
        let place = |i: &usize| pts.get(*i).map_or([0.0; 3], |q| [f.sx(q.x), f.sy(q.y), rad(*i)]);
        // (an identity's marks and the icons are found by the regions)
        let all = k.id.is_some() || k.icons.is_some();
        // a point's colour, and that of its edge
        let mut of_edge = (String::new(), String::new());
        let on_top = crowd::on_top(&order.iter().map(place).collect::<Vec<_>>());
        for (i, on_top) in order.into_iter().zip(on_top) {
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
            // (thousands of points have one colour)
            if border && of_edge.0 != c {
                of_edge = (
                    c.clone(),
                    opt_color(o, "markerBorderColor", &mix(&c, "#000000", 0.3)),
                );
            }
            let mut edge = of_edge.1.clone();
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
            if on_top || all {
                out.hit(q.row as i64, extra);
            } else {
                out.under.push((out.prims.len(), q.row, !q.lit));
            }
            out.prims
                .push(if q.lit { m } else { dim(m) }.inked(Ink::Shape(q.g)));
        }
    }
    if strips {
        strip_marks(&mut out.prims, &k, o, &fig, &f);
    }
    let each = trend && groups.len() > 1 && !fig.groups.is_empty();
    // a trend line for each group of the legend but Other
    let group_lines: Vec<(usize, (f64, f64), (f64, f64))> = if each {
        let place = |(key, fit): &(String, Fit)| {
            let g = group_ix.get(key).copied().filter(|g| !other(*g))?;
            let (from, to) = group_line(fit, &f)?;
            Some((g, from, to))
        };
        fig.groups.iter().filter_map(place).collect()
    } else {
        Vec::new()
    };
    // what a word keeps clear of: the points (or the cells) and the trend's line
    let mut clear = Clear::default();
    if (quadrants || trend || zones.is_some()) && !k.earlier {
        for (q, r) in pts.iter().zip(&radius) {
            let (x, y) = (f.sx(q.x), f.sy(q.y));
            // (a cell's middle may be as far as its radius from a point in it)
            let r = if use_density && *r == 0.0 {
                2.0 * hex_size
            } else {
                r + 1.0
            };
            clear.mark([x - r, y - r, x + r, y + r]);
        }
        for c in heat
            .into_iter()
            .flat_map(|h| h.cells.iter().map(|c| h.lattice.corners(c.at, 1.0)))
        {
            let ends = |v: fn(f64, f64) -> f64, l: [f64; 6]| l.into_iter().reduce(v).unwrap_or(0.0);
            let (xs, ys) = (c.map(|p| f.sx(p.0)), c.map(|p| f.sy(p.1)));
            clear.mark([
                ends(f64::min, xs),
                ends(f64::min, ys),
                ends(f64::max, xs),
                ends(f64::max, ys),
            ]);
        }
        for (i, l) in group_lines.iter().enumerate() {
            clear.line(i, &[l.1, l.2]);
        }
        if let Some((a, b)) = fig.trend().filter(|_| trend && !each) {
            let at = |x: f64| f.even((x, a + b * x));
            let end = |v: f64| at(scales[0].even(v));
            clear.line(0, &[end(f.xd.lo), end(f.xd.hi)]);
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
        quadrant_names(&mut out.prims, &k, o, &fig, (qx, qy), &f, &clear, over, found)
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
    for (g, from, to) in &group_lines {
        let ink = colors.get(*g).map_or("", String::as_str);
        let l = line(from.0, from.1, to.0, to.1, ink, 2.0);
        out.prims.push(l.inked(Ink::Dash(*g)));
    }
    let r2box = if trend && !each {
        trend_marks(&mut out.prims, &k, o, &fig, &f, &boxes, &clear)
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

/// What the cells drawn are coloured by: the points of the fullest, or the least and the greatest of the averages
/// of a measure.
#[derive(Debug, Clone, Copy)]
struct Filled {
    most: usize,
    span: Option<[f64; 2]>,
}

impl Filled {
    /// Of the cells' points and averages; these only where a cell has one.
    fn of(cells: impl Iterator<Item = (usize, Option<f64>)>, by_measure: bool) -> Filled {
        let mut out = Filled { most: 1, span: None };
        for (n, v) in cells {
            out.most = out.most.max(n);
            if let Some(v) = v.filter(|v| by_measure && v.is_finite()) {
                let [lo, hi] = out.span.unwrap_or([v, v]);
                out.span = Some([lo.min(v), hi.max(v)]);
            }
        }
        out
    }

    /// Where a cell stands between the palest tone and the strongest; `None`: it has no average.
    fn share(&self, n: usize, v: Option<f64>) -> Option<f64> {
        match self.span {
            None => Some((n as f64 / self.most as f64).sqrt()),
            Some([lo, hi]) => v.map(|v| if hi > lo { (v - lo) / (hi - lo) } else { 1.0 }),
        }
    }

    /// The title of the scale, its two ends, and where its first tone stands.
    fn said(&self, input: &Value, lang: &str) -> (String, String, String, f64) {
        let whole = |n: usize| local_num(&fmt_fixed(n as f64, 0), lang);
        match self.span {
            None => (
                visual_words::word(lang, "Points").to_string(),
                whole(1),
                whole(self.most),
                (1.0 / self.most.max(1) as f64).sqrt(),
            ),
            Some([lo, hi]) => {
                let f = super::waterfall::format_at(input, COLOR);
                let unit = unit_of(input, &f, lang);
                let title = name_of(input, COLOR);
                let title = visual_words::fill(lang, "Average of {0}", &[&title]);
                (title, unit.short(lo, &f, lang), unit.short(hi, &f, lang), 0.0)
            }
        }
    }
}

/// The five tones of the density cells, from the first of `said` to the last, from `x` on.
#[allow(clippy::too_many_arguments)]
fn density_scale(
    p: &mut Vec<Prim>,
    k: &Look,
    o: &Value,
    (title, one, last, low): &(String, String, String, f64),
    (x, cy): (f64, f64),
    w: f64,
    t: &crate::spec::TextOpts,
) {
    let size = t.set.size;
    let tile = 20.0;
    let (a, b) = (x + est(title, size) + 10.0, est(one, size) + 5.0);
    if a + b + 5.0 * tile + 5.0 + est(last, size) > w - PAD {
        return;
    }
    let word =
        |x: f64, s: String, weight: u16| dressed(text_w(x, cy, s, size, &k.label, "start", 0.0, weight), t);
    p.push(word(x, title.clone(), 600));
    p.push(word(a, one.clone(), 400));
    for i in 0..5 {
        let share = low + (1.0 - low) * i as f64 / 4.0;
        let x = a + b + i as f64 * tile;
        p.push(super::rect(x, cy - 5.0, tile, 10.0, &density_tone(k, o, share), 1.0).inked(Ink::Size(share)));
    }
    p.push(word(a + b + 5.0 * tile + 5.0, last.clone(), 400));
}

/// The steps of that scale for a zone of its own: their names, their colours and their shares.
fn density_steps(
    k: &Look,
    o: &Value,
    (_, one, last, low): &(String, String, String, f64),
) -> (Vec<String>, Vec<String>, Vec<f64>) {
    let shares: Vec<f64> = (0..5).map(|i| low + (1.0 - low) * f64::from(i) / 4.0).collect();
    let names = vec![
        one.clone(),
        String::new(),
        String::new(),
        String::new(),
        last.clone(),
    ];
    let tones = shares.iter().map(|t| density_tone(k, o, *t)).collect();
    (names, tones, shares)
}

/// The colour of a cell that holds the share `t` (its root) of the fullest one's points.
fn density_tone(k: &Look, o: &Value, t: f64) -> String {
    let base = opt_color(o, "densityColor", &k.color(0));
    tone_of(&base, k, t)
}

fn tone_of(base: &str, k: &Look, t: f64) -> String {
    mix(&mix(base, &k.surface, 0.82), &mix(base, "#000000", 0.15), t)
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
    fig: &Figures,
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
    // (a corner of the plot has the points that are there, whichever way the axes go)
    let counts = [0, 1, 2, 3].map(|i: usize| {
        let (up, right) = (i < 2, i == 0 || i == 3);
        let i = match (up != f.scales[1].back, right != f.scales[0].back) {
            (true, true) => 0,
            (true, false) => 1,
            (false, false) => 2,
            (false, true) => 3,
        };
        fig.quadrants.get(i).copied().unwrap_or(0)
    });
    for ((key, (x, y, anchor)), c) in keys.iter().zip(at).zip(counts) {
        let label = opt_text(o, key, 60);
        let share = pct_label((c as f64 / fig.n as f64) * 100.0, 0, f.lang);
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
    /// Its points, by their place among those drawn.
    points: Vec<usize>,
    n: usize,
    lit: bool,
    /// The zones its points are in.
    zones: Vec<usize>,
}

/// Draws the cells; returns what they are coloured by.
fn density_cells(
    out: &mut Out,
    k: &Look,
    o: &Value,
    (pts, alone, inks, names): (&[Pt], &mut Vec<usize>, Option<&[String]>, &[String]),
    r: f64,
    f: &Frame,
    zones: Option<&Bands>,
) -> Filled {
    let dx = r * 3f64.sqrt();
    let dy = r * 1.5;
    let mut ix: HashMap<(i64, i64), usize> = HashMap::new();
    let mut cells: Vec<Cell> = Vec::new();
    for (at, q) in pts.iter().enumerate() {
        let px = f.sx(q.x) - f.x0;
        let py = f.sy(q.y) - f.y0;
        let (bi, bj) = crowd::nearest(px, py, r);
        let key = (bi as i64, bj as i64);
        let c = match ix.get(&key) {
            Some(&c) => c,
            None => {
                ix.insert(key, cells.len());
                cells.push(Cell {
                    i: bi,
                    j: bj,
                    rows: Vec::new(),
                    points: Vec::new(),
                    n: 0,
                    lit: false,
                    zones: Vec::new(),
                });
                cells.len() - 1
            }
        };
        let Some(cell) = cells.get_mut(c) else { continue };
        cell.n += 1;
        cell.rows.push(q.row);
        cell.points.push(at);
        cell.lit = cell.lit || q.lit;
        if let Some(i) = zones.map(|z| z.zone(q.x, q.y))
            && !cell.zones.contains(&i)
        {
            cell.zones.push(i);
        }
    }
    // (an earlier version drew a cell for one point too)
    if !k.earlier {
        let place = |c: &Cell| (c.i as i64, c.j as i64);
        let full = |at: (i64, i64)| ix.contains_key(&at);
        let far = |c: &Cell| crowd::is_far(c.n, place(c), &full);
        let l: Vec<usize> = cells
            .iter()
            .filter(|c| far(c))
            .flat_map(|c| c.points.clone())
            .collect();
        if crowd::few_far(l.len(), pts.len()) {
            cells.retain(|c| !far(c));
            *alone = l;
        }
    }
    let average = |c: &Cell| {
        let l = c.points.iter().filter_map(|i| pts.get(*i)?.color);
        let (sum, n) = l.fold((0.0, 0usize), |(a, n), v| (a + v, n + 1));
        (n > 0).then_some(sum / n as f64)
    };
    let averages: Vec<Option<f64>> = cells.iter().map(average).collect();
    let counts = cells.iter().map(|c| c.n).zip(averages.iter().copied());
    let filled = Filled::of(counts, !k.earlier);
    let rr = r * 0.95;
    let s = 3f64.sqrt() / 2.0;
    for (b, c) in cells.iter().enumerate() {
        let cx = f.x0 + (c.i + crowd::odd(c.j) / 2.0) * dx;
        let cy = f.y0 + c.j * dy;
        let shape = [
            (cx, cy - rr),
            (cx + rr * s, cy - rr / 2.0),
            (cx + rr * s, cy + rr / 2.0),
            (cx, cy + rr),
            (cx - rr * s, cy + rr / 2.0),
            (cx - rr * s, cy - rr / 2.0),
        ];
        let value = averages.get(b).copied().flatten();
        let share = filled.share(c.n, value);
        let first = c.rows.first().map_or(-1, |r| *r as i64);
        let mut extra = json!({"cell": b, "n": c.n, "rows": c.rows});
        let ends = |v: fn(&Pt) -> f64| {
            let l = c.points.iter().filter_map(|i| pts.get(*i)).map(v);
            l.fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], x| {
                [a.min(x), b.max(x)]
            })
        };
        if !k.earlier {
            extra["x"] = json!(ends(|q| q.x));
            extra["y"] = json!(ends(|q| q.y));
        }
        if let Some(v) = value.filter(|_| filled.span.is_some()) {
            extra["value"] = json!(v);
        }
        let none = share.is_none();
        let share = share.unwrap_or(0.0);
        let mut tone = density_tone(k, o, share);
        if none {
            tone = k.empty.to_string();
        }
        if let Some(inks) = inks {
            // the legend value of most of its points, the first of the legend when two are as many
            let mut n = vec![0usize; inks.len()];
            for q in c.points.iter().filter_map(|i| pts.get(*i)) {
                if let Some(n) = n.get_mut(q.g) {
                    *n += 1;
                }
            }
            let lead = (0..n.len()).rev().max_by_key(|g| n.get(*g).copied()).unwrap_or(0);
            if let Some(ink) = inks.get(lead) {
                tone = tone_of(ink, k, share);
            }
            extra["lead"] = json!([names.get(lead), n.get(lead)]);
        }
        let m = poly(&shape, &tone, 1.0).inked(Ink::Size(share));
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
    filled
}

/// Draws the cells the engine made of every row; returns what they are coloured by. `inks`: the colours of the
/// legend's values, for a cell to take that of most of its points.
fn heat_cells(
    out: &mut Out,
    k: &Look,
    o: &Value,
    (heat, inks, names): (&Heat, Option<&[String]>, &[String]),
    f: &Frame,
    zones: Option<&Bands>,
) -> Filled {
    let mut filled = Filled::of(heat.cells.iter().map(|c| (c.n, c.color)), true);
    filled.most = heat.fullest;
    let last = inks.map_or(0, |l| l.len().saturating_sub(1));
    let some_lit = heat.cells.iter().any(|c| c.lit.is_some());
    let mut left = 0usize;
    for (i, c) in heat.cells.iter().enumerate() {
        let (cx, cy) = heat.lattice.centre(c.at);
        // (an axis whose ends are set leaves out what is past them)
        let past = |v: f64, d: &Domain, s: Scale| !(-0.02..=1.02).contains(&s.place(v, d, 0.0, 1.0));
        if past(cx, &f.xd, f.scales[0]) || past(cy, &f.yd, f.scales[1]) {
            left = left.saturating_add(c.n);
            continue;
        }
        let shape = heat.lattice.corners(c.at, 0.95).map(|(x, y)| (f.sx(x), f.sy(y)));
        let share = filled.share(c.n, c.color);
        let none = share.is_none();
        let share = share.unwrap_or(0.0);
        let lead = c.lead.map(|(g, _)| g.min(last));
        let own = inks.zip(lead).and_then(|(l, g)| l.get(g));
        let tone = match own {
            Some(ink) => tone_of(ink, k, share),
            None if none => k.empty.to_string(),
            None => density_tone(k, o, share),
        };
        let m = poly(&shape, &tone, 1.0).inked(Ink::Size(share));
        let part = Part::Cell(c.at, heat.seal.clone()).to_json();
        let mut extra = json!({"cell": i, "n": c.n, "rows": [], "x": c.x, "y": c.y, "part": part});
        if let Some(v) = c.color {
            extra["value"] = json!(v);
        }
        if let (Some((g, n)), Some(_)) = (c.lead, own) {
            extra["lead"] = json!([names.get(g.min(last)), n]);
        }
        if let Some(z) = zones {
            // the zones between the least and the greatest of its points
            let mut l: Vec<usize> = Vec::new();
            for (x, y) in [
                (c.x[0], c.y[0]),
                (c.x[1], c.y[0]),
                (c.x[0], c.y[1]),
                (c.x[1], c.y[1]),
            ] {
                l.push(z.zone(x, y));
            }
            l.sort_unstable();
            l.dedup();
            let names: Vec<&str> = l
                .iter()
                .filter_map(|i| Some(z.zones.get(*i)?.label.as_str()))
                .collect();
            extra["zone"] = json!(names.join(", "));
        }
        let lit = !some_lit || c.lit.is_some_and(|n| n > 0);
        if !lit {
            extra["fade"] = json!(true);
        }
        out.hit(-1, extra);
        out.prims.push(if lit { m } else { dim(m) });
    }
    out.cuts.add(crate::heat::PAST, left);
    filled
}

fn strip_marks(p: &mut Vec<Prim>, k: &Look, o: &Value, fig: &Figures, f: &Frame) {
    let ink = opt_color(o, "marginalColor", &k.color(0));
    let whisker = axis_ink(o, k);
    let tone = mix(&ink, &k.surface, 0.35);
    let (x0, x1, y0, y1) = (f.x0, f.x1, f.y0, f.y1);
    if let Some([cx, cy]) = &fig.bins {
        let at = |l: &[usize], b: usize| l.get(b).copied().unwrap_or(0);
        let mut most = 1;
        for b in 0..BINS {
            most = most.max(at(cx, b)).max(at(cy, b));
        }
        let tall = STRIP - 8.0;
        let bw = (x1 - x0) / BINS as f64;
        let bh = (y1 - y0) / BINS as f64;
        for b in 0..BINS {
            let bf = b as f64;
            if at(cx, b) > 0 {
                let hh = (tall * at(cx, b) as f64) / most as f64;
                p.push(k.bar(
                    x0 + bf * bw + 0.5,
                    y0 - 4.0 - hh,
                    (bw - 1.0).max(0.5),
                    hh,
                    &tone,
                    "b",
                ));
            }
            if at(cy, b) > 0 {
                let ww = (tall * at(cy, b) as f64) / most as f64;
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
    let Some([fx, fy]) = fig.boxes else { return };
    // along x, over the plot
    let cy = y0 - STRIP / 2.0;
    p.push(line(f.sx(fx[0]), cy, f.sx(fx[1]), cy, &whisker, 1.0));
    p.push(line(f.sx(fx[3]), cy, f.sx(fx[4]), cy, &whisker, 1.0));
    p.push(line(f.sx(fx[0]), cy - 4.0, f.sx(fx[0]), cy + 4.0, &whisker, 1.0));
    p.push(line(f.sx(fx[4]), cy - 4.0, f.sx(fx[4]), cy + 4.0, &whisker, 1.0));
    let of = |a: f64, b: f64| (a.min(b), (a - b).abs());
    let (left, wide) = of(f.sx(fx[1]), f.sx(fx[3]));
    p.push(k.boxed(left, cy - 7.0, wide, 14.0, &ink));
    p.push(line(f.sx(fx[2]), cy - 7.0, f.sx(fx[2]), cy + 7.0, &ink, 2.0));
    // along y, beside the plot
    let cx = x1 + STRIP / 2.0;
    p.push(line(cx, f.sy(fy[0]), cx, f.sy(fy[1]), &whisker, 1.0));
    p.push(line(cx, f.sy(fy[3]), cx, f.sy(fy[4]), &whisker, 1.0));
    p.push(line(cx - 4.0, f.sy(fy[0]), cx + 4.0, f.sy(fy[0]), &whisker, 1.0));
    p.push(line(cx - 4.0, f.sy(fy[4]), cx + 4.0, f.sy(fy[4]), &whisker, 1.0));
    let (top, high) = of(f.sy(fy[1]), f.sy(fy[3]));
    p.push(k.boxed(cx - 7.0, top, 14.0, high, &ink));
    p.push(line(cx - 7.0, f.sy(fy[2]), cx + 7.0, f.sy(fy[2]), &ink, 2.0));
}

/// The ends of a group's least-squares line, between its first point and its last, inside the plot.
fn group_line(fit: &Fit, f: &Frame) -> Option<((f64, f64), (f64, f64))> {
    let [n, mx, my, sxx, sxy, lo, hi] = *fit;
    if n < 2.0 || sxx.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return None;
    }
    let (slope, [across, up]) = (sxy / sxx, f.scales);
    let y = |x: f64| my + slope * (x - mx);
    let (mut a, mut b) = (lo.max(across.even(f.xd.lo)), hi.min(across.even(f.xd.hi)));
    if slope != 0.0 {
        // where the line meets the foot and the top of the plot
        let at = |v: f64| mx + (up.even(v) - my) / slope;
        let (p, q) = (at(f.yd.lo), at(f.yd.hi));
        (a, b) = (a.max(p.min(q)), b.min(p.max(q)));
    }
    (a < b).then(|| (f.even((a, y(a))), f.even((b, y(b)))))
}

/// The least-squares line and its R² text, placed clear of the boxes `avoid`, and of the points and the
/// line (`clear`), where it can; returns the text's box (`None`: no line).
#[allow(clippy::too_many_arguments)]
fn trend_marks(
    p: &mut Vec<Prim>,
    k: &Look,
    o: &Value,
    fig: &Figures,
    f: &Frame,
    avoid: &[[f64; 4]],
    clear: &Clear,
) -> Option<[f64; 4]> {
    let (a, b) = fig.trend()?;
    let [sxx, sxy, syy] = fig.sums;
    let [across, up] = f.scales;
    let (xa, xb) = (across.even(f.xd.lo), across.even(f.xd.hi));
    let ya = a + b * xa;
    let dyv = a + b * xb - ya;
    let (mut t0, mut t1): (f64, f64) = (0.0, 1.0);
    if dyv != 0.0 {
        let tl = (up.even(f.yd.lo) - ya) / dyv;
        let th = (up.even(f.yd.hi) - ya) / dyv;
        t0 = t0.max(tl.min(th));
        t1 = t1.min(tl.max(th));
    }
    if t0.partial_cmp(&t1) != Some(Ordering::Less) {
        return None;
    }
    let at = |t: f64| f.even((xa + (xb - xa) * t, ya + dyv * t));
    // (from the left, whichever way the axis goes)
    let (mut from, mut to) = (at(t0), at(t1));
    if across.back {
        std::mem::swap(&mut from, &mut to);
    }
    let ((ax, ay), (bx, by)) = (from, to);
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

//! The BIcraft Histogram (docs/formats/bicraft-visuals.md "Histogram"): the values of a numeric
//! column, each weighted by its `frequency` (else 1), counted in bins of equal width (or
//! cumulatively). The same layout is in `crates/engine/src/bvis/histogram.ts`.

use super::{
    Data, FormatUnit, Opts, PAD, Unit, Units, axis_domain, density, gutter_extra, lang_in, names_of, path,
    plot_back, row_extra, scale, text_at, tick_text, unit_of_roles, x_axis_said, y_grid, y_labels,
};
use crate::inks::Ink;
use crate::look::mix;
use crate::spec::{Prim, domain, dressed, est, fmt_auto, local_num, unit_text};

/// Most bins drawn: a smaller size asked for is widened to it, by whole steps ([`widened`]).
pub const MAX_BINS: usize = 200;
/// The steps tried one after the other for the least that makes few enough bins.
const STEPS: usize = 64;
/// Points of the density curve.
const CURVE_POINTS: usize = 64;

/// What the values count when they are durations, whose axis is then in hours and minutes.
pub const TIMES: [&str; 5] = ["none", "days", "hours", "minutes", "seconds"];
/// The seconds between two ticks of an axis of durations; over the last, 1, 2 or 5 of a power of ten of days.
const TICKS: [f64; 19] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10_800.0,
    21_600.0, 43_200.0, 86_400.0, 172_800.0,
];

/// The seconds of one of the values of option `bins.time`; `None` when they are numbers.
pub(crate) fn seconds_of(time: &str) -> Option<f64> {
    match time {
        "days" => Some(86_400.0),
        "hours" => Some(3600.0),
        "minutes" => Some(60.0),
        "seconds" => Some(1.0),
        _ => None,
    }
}

/// Whether `x` is no whole number.
pub(crate) fn not_whole(x: f64) -> bool {
    x - x.floor() > 1e-9
}

/// `s` seconds as hours and minutes, `3:30`, and with `fine` their seconds, `3:30:05`.
pub(crate) fn duration_text(s: f64, fine: bool) -> String {
    let all = if fine {
        s.abs().round()
    } else {
        (s.abs() / 60.0).round() * 60.0
    };
    let hours = (all / 3600.0).floor();
    let rest = all - hours * 3600.0;
    let minutes = (rest / 60.0).floor();
    let sign = if s < 0.0 && all > 0.0 { "-" } else { "" };
    let end = if fine {
        format!(":{:02.0}", rest - minutes * 60.0)
    } else {
        String::new()
    };
    format!("{sign}{hours:.0}:{minutes:02.0}{end}")
}

/// The axis of durations from `lo` to `hi`, values of `unit` seconds: about `marks` ticks on whole seconds, minutes,
/// hours or days.
fn duration_axis(lo: f64, hi: f64, unit: f64, marks: f64) -> crate::spec::Domain {
    let least = (hi - lo) * unit / marks.max(1.0);
    let step = TICKS.into_iter().find(|t| *t >= least).unwrap_or_else(|| {
        let days = least / 86_400.0;
        let ten = 10f64.powf(days.log10().floor());
        let n = [1.0, 2.0, 5.0]
            .into_iter()
            .find(|n| n * ten >= days)
            .unwrap_or(10.0);
        n * ten * 86_400.0
    });
    let step = step / unit;
    let first = (lo / step - 1e-9).ceil();
    let n = ((hi / step + 1e-9).floor() - first + 1.0).clamp(0.0, 100.0) as usize;
    crate::spec::Domain {
        lo,
        hi,
        step,
        ticks: (0..n).map(|i| (first + i as f64) * step).collect(),
    }
}

/// The bins: their start, width, count and the counted weight of each.
#[derive(Debug, Clone, PartialEq)]
pub struct Bins {
    pub start: f64,
    pub size: f64,
    pub counts: Vec<f64>,
}

impl Bins {
    /// The bin that `v` is in, the first or the last for one outside them.
    pub(crate) fn place(&self, v: f64) -> usize {
        let last = self.counts.len().saturating_sub(1) as f64;
        ((v - self.start) / self.size).floor().clamp(0.0, last) as usize
    }
}

/// The weighted values: `(value, weight, row)` for rows with a value and a positive weight.
fn rows_values(d: &Data) -> Vec<(f64, f64, usize)> {
    let Some(vc) = d.col("values", 0) else {
        return Vec::new();
    };
    let fc = d.col("frequency", 0);
    (0..d.rows())
        .filter_map(|i| {
            let v = vc.num(i)?;
            let f = match fc {
                Some(c) => c.num(i).filter(|f| *f > 0.0)?,
                None => 1.0,
            };
            Some((v, f, i))
        })
        .collect()
}

/// The data rows counted in each bin of `b` (as [`bins`] counts them).
fn members(vals: &[(f64, f64, usize)], b: &Bins) -> Vec<Vec<usize>> {
    let n = b.counts.len();
    let mut out = vec![Vec::new(); n];
    if n == 0 {
        return out;
    }
    for (v, _, i) in vals {
        if let Some(m) = out.get_mut(b.place(*v)) {
            m.push(*i);
        }
    }
    out
}

/// Where bins of `size` start for values from `lo` to `hi`, and how many they are.
fn cut(lo: f64, hi: f64, size: f64) -> (f64, f64) {
    let start = (lo / size).floor() * size;
    (start, ((hi - start) / size).floor() + 1.0)
}

/// The least multiple of `size` whose bins are [`MAX_BINS`] or fewer: the bins keep falling on the steps of the data, where a
/// size that divides the range would give every few of them a step more (G1407).
fn widened(lo: f64, hi: f64, size: f64) -> f64 {
    let most = MAX_BINS as f64;
    let n = cut(lo, hi, size).1;
    if n <= most {
        return size;
    }
    let least = (n / most).ceil();
    let tried = (0..STEPS).map(|k| (least + k as f64) * size);
    // (of a far smaller size, the next that surely does)
    let sure = (n / (most - 2.0)).ceil() * size;
    let mut tried = tried;
    tried.find(|s| cut(lo, hi, *s).1 <= most).unwrap_or(sure)
}

/// The bins of `vals`: `count` bins from the smallest value to the largest, or bins of `size`
/// (when positive) starting at a multiple of it, at most [`MAX_BINS`].
pub fn bins(vals: &[(f64, f64)], count: usize, size: f64) -> Option<Bins> {
    let lo = vals.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let hi = vals.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    if !(lo.is_finite() && hi.is_finite()) {
        return None;
    }
    let (start, size, n) = if size > 0.0 {
        let size = widened(lo, hi, size);
        let (start, n) = cut(lo, hi, size);
        (start, size, n.clamp(1.0, MAX_BINS as f64) as usize)
    } else if hi == lo {
        (lo - 0.5, 1.0, 1)
    } else {
        let n = count.clamp(1, MAX_BINS);
        (lo, (hi - lo) / n as f64, n)
    };
    if !(size > 0.0 && size.is_finite() && start.is_finite() && (start + size * n as f64).is_finite()) {
        return None;
    }
    let mut b = Bins {
        start,
        size,
        counts: vec![0.0; n],
    };
    for (v, f) in vals {
        let k = b.place(*v);
        if let Some(c) = b.counts.get_mut(k) {
            *c += f;
        }
    }
    Some(b)
}

/// What the bars measure: the frequency's name or a count, else a density or a share of the total.
fn height_name(d: &Data, dens: bool, cumulative: bool, lang: &str) -> String {
    let key = match (dens, cumulative) {
        (true, true) => "Share of the total",
        (true, false) => "Density",
        (false, _) => {
            let name = names_of(d, &["frequency"]);
            if !name.is_empty() {
                return name;
            }
            "Count"
        }
    };
    crate::visual_words::word(lang, key).to_string()
}

/// The curve's colour: darker than the bars, on a dark page much lighter.
fn curve_ink(k: &crate::look::Look, fill: &str) -> String {
    if k.earlier {
        mix(fill, "#000000", 0.35)
    } else if k.night {
        mix(fill, "#FFFFFF", 0.75)
    } else {
        mix(fill, "#000000", if k.minimal() { 0.35 } else { 0.5 })
    }
}

/// Lays the histogram out; `u` gets one unit per bin (stats: from, to, count, cumulative and,
/// with `bins.density`, the bar's density or cumulative share).
pub(crate) fn layout(d: &Data, o: Opts<'_>, w: f64, h: f64, out: &mut Vec<Prim>, u: &mut Units) {
    let count = o.int("bins", "count", 10.0, 1.0, MAX_BINS as f64) as usize;
    let size = o.num("bins", "size", 0.0, 0.0, 1e15);
    let k = o.look();
    let fill = o.color("colors", "fill", &k.color(0));
    let curve_c = o.color("colors", "curve", &curve_ink(&k, &fill));
    let ln = o.lines(&k);
    let lang = lang_in(d);
    let tl = text_at(o.0, "labels", k.value, &k.label);
    let tx = text_at(o.0, "x", k.tick, &k.text);
    let ty = text_at(o.0, "y", k.tick, &k.text);
    let labels = tl.shown(o.flag("labels", "show", false));
    let cumulative = o.flag("bins", "cumulative", false);
    let dens = o.flag("bins", "density", false);
    let show_curve = o.flag("bins", "curve", false) && !cumulative;
    // (of more rows than are drawn, what the engine says of them all)
    let told = crate::whole::bins_told(&d.whole);
    let vals = rows_values(d);
    let weighted: Vec<(f64, f64)> = match &told {
        Some(t) => t.points.clone(),
        None => vals.iter().map(|(v, f, _)| (*v, *f)).collect(),
    };
    let made = match &told {
        Some(t) => Some(t.bins.clone()),
        None => bins(&weighted, count, size),
    };
    let Some(mut b) = made else {
        u.cuts.nothing(false);
        return;
    };
    if size > 0.0 && b.size > size {
        u.cuts.add("Bins widened: at most {0}", MAX_BINS);
    }
    if let Some(c) = d.col("frequency", 0).filter(|c| c.not_adding) {
        u.cuts
            .sums(&serde_json::json!({"notAdding": [c.name]}), vals.len() > 1);
    }
    let mut rows = match &told {
        Some(t) => t.marks.iter().map(|m| m.iter().map(|m| m.0).collect()).collect(),
        None => members(&vals, &b),
    };
    if let Some(t) = &told {
        // a bar of every bin until its own starts with the least value
        let least = t.marks.iter().flatten().next().map(|m| m.1);
        let ends = t.marks.iter().map(|m| {
            let (_, lo, hi) = (*m)?;
            Some(crate::whole::part_of([
                least.filter(|_| cumulative).unwrap_or(lo),
                hi,
            ]))
        });
        u.parts = ends.collect();
    }
    let total: f64 = b.counts.iter().sum();
    if cumulative {
        // each bar counts its bin and every bin before it
        let mut acc = 0.0;
        for c in &mut b.counts {
            acc += *c;
            *c = acc;
        }
        let mut acc: Vec<usize> = Vec::new();
        for m in &mut rows {
            acc.extend(m.iter());
            *m = acc.clone();
        }
    }
    let n = b.counts.len();
    let end = b.start + b.size * n as f64;
    // the bars' heights: counts, or densities (areas adding up to 1; cumulative: shares of the total)
    let per = if cumulative { total } else { total * b.size };
    let heights: Vec<f64> = if dens && per > 0.0 {
        b.counts.iter().map(|c| c / per).collect()
    } else {
        b.counts.clone()
    };
    // the density curve on the bars' scale
    let curve: Vec<f64> = if show_curve {
        let f = if dens { 1.0 } else { total * b.size };
        density(&weighted, b.start, end, CURVE_POINTS)
            .unwrap_or_default()
            .iter()
            .map(|y| y * f)
            .collect()
    } else {
        Vec::new()
    };
    // a wide axis has more marks, so that the bins' bounds are read
    let marks = ((w - 2.0 * PAD - 36.0) / 40.0)
        .floor()
        .clamp(5.0, k.since(10.0, 5.0));
    let time = seconds_of(o.choice("bins", "time", &TIMES));
    let xd = match time {
        Some(unit) => duration_axis(b.start, end, unit, marks),
        None => domain(&[], false, Some(b.start), Some(end), marks),
    };
    let ys: Vec<f64> = heights.iter().chain(&curve).copied().collect();
    let ax = o.axis(true);
    let yd = axis_domain(&ax, &ys, true);
    let most = yd.lo.abs().max(yd.hi.abs());
    // the axis titles: the values' name below, what the bars measure at the left
    let xt = o
        .title("xTitle", "x", &k, names_of(d, &["values"]), ax.title)
        .within(h);
    let yt = o
        .title("yTitle", "y", &k, height_name(d, dens, cumulative, lang), false)
        .within(h);
    let left = PAD + yt.h + 36.0 + gutter_extra(&k, &ty, &yd, lang, &FormatUnit::default());
    let right = w - PAD;
    let top = PAD + 6.0;
    let bottom = h - PAD - 18.0 - row_extra(&k, &tx) - xt.h;
    if right - left < 8.0 || bottom - top < 8.0 {
        return;
    }
    k.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &ln, left, right, top, bottom);
    if ax.gridlines {
        y_grid(out, &ln, &yd, left, right, top, bottom);
    }
    // the bars' labels, every other one where a bar is narrower than its label
    let label = |c: f64| unit_text(&tl, c, most, lang, local_num(&fmt_auto(c), lang));
    let widest = heights.iter().filter(|c| labels && **c > 0.0);
    let widest = widest.map(|c| est(&label(*c), tl.set.size)).fold(0.0, f64::max);
    let widest = widest + if k.pills { 12.0 } else { 2.0 };
    let every = crate::room::every(n, (right - left) / n as f64, widest);
    let across = |j: usize| {
        let at = |j: usize| scale(&xd, left, right, b.start + b.size * j as f64);
        (at(j), at(j + 1))
    };
    let mut taken = crate::room::Taken::new(w);
    for (j, c) in heights.iter().enumerate().filter(|(_, c)| **c > 0.0) {
        let (x0, x1) = across(j);
        taken.bar(x0, x1, scale(&yd, bottom, top, *c), bottom);
    }
    let pill = if k.pills { (5.0, 3.0) } else { (0.0, 0.0) };
    for (j, (count, c)) in b.counts.iter().zip(&heights).enumerate() {
        let from = if cumulative {
            b.start
        } else {
            b.start + b.size * j as f64
        };
        let mut stats = vec![
            from,
            b.start + b.size * (j + 1) as f64,
            *count,
            if cumulative { 1.0 } else { 0.0 },
        ];
        if dens {
            stats.push(*c);
        }
        u.units.push(Unit {
            rows: rows.get(j).cloned().unwrap_or_default(),
            stats,
        });
        if *c <= 0.0 {
            continue;
        }
        let (x0, x1) = across(j);
        let bw = x1 - x0;
        // a surface gap between touching bars: 2 px in the modern looks when they are wide
        let gap = if !k.minimal() && bw > 6.0 {
            2.0
        } else if bw > 3.0 {
            1.0
        } else {
            0.0
        };
        let y = scale(&yd, bottom, top, *c);
        u.hits.push((j, out.len()));
        out.push(o.outlined(k.bar(x0 + gap / 2.0, y, bw - gap, bottom - y, &fill, "b"), &k));
        let half = est(&label(*c), tl.set.size) / 2.0 + pill.0;
        let (mid, tall) = ((x0 + x1) / 2.0, tl.set.size + 2.0 * pill.1);
        let place = [mid - half, y - 2.0 - tall, mid + half, y - 2.0];
        let inside = place[0] >= left - 3.0 && place[2] <= w;
        if labels && j % every == 0 && inside && taken.place(place, false) {
            let first = out.len();
            let at = k.value_label(out, (x0 + x1) / 2.0, y, label(*c), 'n', 7.0, tl.set.size);
            if let Some(q) = out.get_mut(at) {
                *q = dressed(q.clone(), &tl);
            }
            u.hits.extend((first..out.len()).map(|p| (j, p)));
        }
    }
    if curve.len() >= 2 {
        let pts: Vec<(f64, f64)> = curve
            .iter()
            .enumerate()
            .map(|(i, y)| {
                let x = b.start + (end - b.start) * i as f64 / (curve.len() - 1) as f64;
                (scale(&xd, left, right, x), scale(&yd, bottom, top, *y))
            })
            .collect();
        let width = if k.minimal() {
            1.5
        } else if k.staged() {
            4.0
        } else {
            2.0
        };
        // over the bars and the page alike: an edge of the page's colour parts it from both
        if !k.earlier && (!k.minimal() || k.night) {
            out.push(path(&pts, &k.surface, width + 2.5).inked(Ink::Empty));
        }
        out.push(path(&pts, &curve_c, width));
    }
    y_labels(
        out,
        &k,
        &yd,
        left - 4.0,
        top,
        bottom,
        &ty,
        lang,
        &FormatUnit::default(),
    );
    let unit = unit_of_roles(d, &k, &["values"], lang);
    let said = |v: f64| match time {
        Some(s) => duration_text(v * s, not_whole(xd.step * s / 60.0)),
        None => tick_text(&tx, &xd, v, lang, &unit),
    };
    x_axis_said(out, &k, &ln.axis, &xd, left, right, bottom, w, &tx, &said);
    xt.below(out, &k, left, right, h - PAD);
    yt.beside(out, &k, top, bottom);
}

//! Zones coloured by thresholds (docs/formats/chart-pack.md "Threshold zones"): up to four thresholds on
//! each axis of the Scatter+ cut its plot in zones, each with a colour, an opacity, a name and the points
//! in it. The fills, the lines, the names in the zones or in rows of their own, and the edge that keeps a
//! point readable over them. The Line / Area+ has zones between two values or two dates ([`Spans`]). The
//! Rust twin of `crates/engine/src/chart_pack/bands.ts`.
//!
//! Role: render visual

use std::cmp::Ordering;
use std::collections::HashMap;

use serde_json::{Value, json};

use super::{
    Out, dashes, est, lerp_color, opt_bool, opt_color, opt_enum, opt_num, opt_text, pct_label, plot_rect,
    text,
};
use crate::clear::Clear;
use crate::inks::Ink;
use crate::legends::LegendView;
use crate::look::{Look, contrast, mix, text_w};
use crate::room;
use crate::spec::{Deco, Prim, TextOpts, dressed, fmt_fixed, local_num, r2};

/// Most thresholds on one axis, and the zones they make on two.
pub const MAX_THRESHOLDS: usize = 4;
pub const MAX_ZONES: usize = (MAX_THRESHOLDS + 1) * (MAX_THRESHOLDS + 1);
/// The ends and the middle of the scale from bad to good.
const SCALE: [&str; 3] = ["#D64545", "#E0A100", "#2E9E5B"];
/// The least contrast of a mark over what is under it.
const SEEN: f64 = 3.0;
/// The height of a row of the zones' names over the plot, and most rows.
const ROW: f64 = 18.0;
const ROWS: f64 = 3.0;
/// The width of a swatch and what follows it, and the gap between two names.
const KEY: f64 = 14.0;
const GAP: f64 = 14.0;

/// The linear interpolation quantile `q` of sorted values.
pub(super) fn quantile(s: &[f64], q: f64) -> f64 {
    let n = s.len();
    if n == 0 {
        return 0.0;
    }
    let pos = q * (n - 1) as f64;
    let lo = pos.floor();
    let li = (lo as usize).min(n - 1);
    let hi = (li + 1).min(n - 1);
    let (a, b) = (
        s.get(li).copied().unwrap_or(0.0),
        s.get(hi).copied().unwrap_or(0.0),
    );
    a + (b - a) * (pos - lo)
}

/// A zone: what is between two thresholds of each axis.
#[derive(Debug, Clone)]
pub(super) struct Zone {
    pub color: String,
    pub opacity: f64,
    /// Its name, else its number.
    pub label: String,
    named: bool,
    /// The input's rows of its points.
    rows: Vec<usize>,
    /// How many points it has, drawn or not.
    n: usize,
}

/// The thresholds of the two axes, in order, and their zones: along x first, then up y.
pub(super) struct Bands {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
    pub zones: Vec<Zone>,
    /// The points take the colour of their zone.
    pub points: bool,
    /// Where the names are: `inside`, `legend` or `none`.
    names: &'static str,
    figure: &'static str,
    line: String,
    total: usize,
    /// The axes that go from their high values to the low, x then y.
    back: [bool; 2],
    /// The colour under the zones.
    ground: String,
    edges: HashMap<(usize, String), Option<String>>,
}

/// The keys of an axis's thresholds: its measures in the input's `limits`, and its options.
pub(super) struct Axis {
    pub limits: &'static str,
    at: [&'static str; MAX_THRESHOLDS],
    value: [&'static str; MAX_THRESHOLDS],
}

pub(super) const X: Axis = Axis {
    limits: "x",
    at: ["xAt1", "xAt2", "xAt3", "xAt4"],
    value: ["xValue1", "xValue2", "xValue3", "xValue4"],
};
pub(super) const Y: Axis = Axis {
    limits: "y",
    at: ["yAt1", "yAt2", "yAt3", "yAt4"],
    value: ["yValue1", "yValue2", "yValue3", "yValue4"],
};

/// The measures' thresholds of `axis` over the drawn points (their `rows`): each its value, `None` where it
/// is not one number.
pub(super) fn measured(input: &Value, axis: &Axis, rows: &[usize]) -> Vec<Option<f64>> {
    let given = input.get("limits").and_then(|l| l.get(axis.limits));
    let lists = given.and_then(Value::as_array).into_iter().flatten();
    let one = |list: &Value| one_number(rows.iter().map(|r| super::cell_num(list.get(*r))));
    lists.take(2 * MAX_THRESHOLDS).map(one).collect()
}

/// The number that each of `values` with one has; `None` when they are not the same.
pub(super) fn one_number(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let mut one: Option<f64> = None;
    let mut same = true;
    for v in values.flatten() {
        same = same && one.is_none_or(|x| x == v);
        one = Some(v);
    }
    one.filter(|v| same && v.abs() <= 1e15)
}

/// The thresholds of `axis` in order, the measures' (`given`) first, over the points' `values`, and how many
/// are left out: a measure that is not one number, and those past the fourth.
pub(super) fn thresholds(given: &[Option<f64>], o: &Value, axis: &Axis, values: &[f64]) -> (Vec<f64>, usize) {
    let mut out: Vec<f64> = given.iter().flatten().copied().collect();
    let mut left = given.len() - out.len();
    let kinds = ["none", "value", "average", "median", "percentile"];
    let kind = |at: &'static str| opt_enum(o, at, &kinds, "none");
    let mut sorted: Vec<f64> = Vec::new();
    if axis
        .at
        .iter()
        .any(|at| matches!(kind(at), "median" | "percentile"))
    {
        sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
    }
    for (at, key) in axis.at.iter().zip(axis.value) {
        out.push(match kind(at) {
            "value" => opt_num(o, key, -1e15, 1e15, 0.0),
            "average" => values.iter().sum::<f64>() / values.len().max(1) as f64,
            "median" => quantile(&sorted, 0.5),
            "percentile" => quantile(&sorted, opt_num(o, key, 0.0, 100.0, 50.0) / 100.0),
            _ => continue,
        });
    }
    left += out.len().saturating_sub(MAX_THRESHOLDS);
    out.truncate(MAX_THRESHOLDS);
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    (out, left)
}

/// What measures say of the zones, each of the zone of its place in the well: a name, a colour
/// (`#RRGGBB`); `None` where it says nothing.
#[derive(Debug, Clone, Default)]
pub(super) struct Told {
    names: Vec<Option<String>>,
    colors: Vec<Option<String>>,
    /// Those left out: a text that is not the same for every point, or that is no colour.
    pub left: usize,
}

/// What the measures of the input's `limits` say of the zones, over the drawn points (their `rows`).
pub(super) fn told(input: &Value, rows: &[usize]) -> Told {
    let mut out = Told::default();
    let limits = input.get("limits");
    let mut read = |key: &str, color: bool| -> Vec<Option<String>> {
        let lists = limits.and_then(|l| l.get(key)).and_then(Value::as_array);
        let mut one = |list: &Value| {
            let mut texts = rows
                .iter()
                .map(|r| super::cell_text(list.get(*r)).trim().to_string());
            let first = texts.by_ref().find(|s| !s.is_empty())?;
            let same = texts.all(|s| s.is_empty() || s == first);
            if same && (!color || crate::bvis::is_color(&first)) {
                return Some(first);
            }
            out.left += 1;
            None
        };
        let lists = lists.into_iter().flatten().take(MAX_ZONES);
        lists.map(&mut one).collect()
    };
    let names = read("names", false);
    let colors = read("colors", true);
    Told { names, colors, ..out }
}

/// The zone of a point between the thresholds `xs` and `ys`: one on a threshold is in the zone after it, to
/// the right or above.
pub(super) fn zone_at(xs: &[f64], ys: &[f64], x: f64, y: f64) -> usize {
    let past = |l: &[f64], v: f64| l.iter().filter(|t| v >= **t).count();
    past(ys, y) * (xs.len() + 1) + past(xs, x)
}

/// A colour of the scale from bad (0) to good (1).
fn scaled(t: f64) -> String {
    let [bad, middle, good] = SCALE;
    if t < 0.5 {
        lerp_color(bad, middle, 2.0 * t)
    } else {
        lerp_color(middle, good, 2.0 * t - 1.0)
    }
}

impl Bands {
    /// The zones between `xs` and `ys` over the points `at` (their rows and values); `corners` the names
    /// of the four quadrants (bottom left, bottom right, top left, top right), for zones without one; what a
    /// measure says (`told`) goes before what is set.
    pub(super) fn of(
        o: &Value,
        k: &Look,
        lang: &str,
        (xs, ys): (Vec<f64>, Vec<f64>),
        at: impl Iterator<Item = (usize, f64, f64)>,
        corners: Option<[String; 4]>,
        told: &Told,
    ) -> Bands {
        let (nx, ny) = (xs.len(), ys.len());
        let across = nx + 1;
        let count = across * (ny + 1);
        let (rx, ry) = (opt_bool(o, "xLowGood", false), opt_bool(o, "yLowGood", false));
        // how good a zone is: from 0 to the thresholds' number
        let score = |i: usize| {
            let (x, y) = (i % across, i / across);
            (if rx { nx - x } else { x }) + (if ry { ny - y } else { y })
        };
        let how = opt_enum(o, "zoneColors", &["scale", "tone", "one"], "scale");
        let base = opt_color(o, "zoneColor", &k.color(0));
        let pick = opt_num(o, "zonePick", 0.0, MAX_ZONES as f64, 0.0).floor() as usize;
        let best = if (1..=count).contains(&pick) {
            pick - 1
        } else {
            (0..count).find(|i| score(*i) == nx + ny).unwrap_or(0)
        };
        let opacity = opt_num(o, "zoneOpacity", 0.0, 100.0, 20.0);
        let four = corners.filter(|_| nx == 1 && ny == 1);
        let back = [opt_bool(o, "xReversed", false), opt_bool(o, "yReversed", false)];
        // (a corner of the plot names what is there, whichever way the axes go)
        let corner = |i: usize| i ^ usize::from(back[0]) ^ (2 * usize::from(back[1]));
        let zones = (0..count)
            .map(|i| {
                let n = i + 1;
                let t = score(i) as f64 / (nx + ny).max(1) as f64;
                let color = match how {
                    "tone" => mix(&k.surface, &base, 0.25 + 0.75 * t),
                    "one" if i == best => base.clone(),
                    "one" => super::other_ink(k),
                    _ => crate::identity::seen(k, &scaled(t)),
                };
                let said = told.names.get(i).and_then(Option::as_ref);
                let mut name = match said {
                    Some(s) => s.chars().take(60).collect(),
                    None => opt_text(o, &format!("zoneName{n}"), 60).trim().to_string(),
                };
                if name.is_empty()
                    && let Some(s) = four.as_ref().and_then(|l| l.get(corner(i)))
                {
                    name.clone_from(s);
                }
                Zone {
                    color: match told.colors.get(i).and_then(Option::as_ref) {
                        Some(c) => c.to_ascii_uppercase(),
                        None => opt_color(o, &format!("zoneColor{n}"), &color),
                    },
                    opacity: r2(opt_num(o, &format!("zoneOpacity{n}"), 0.0, 100.0, opacity) / 100.0),
                    named: !name.is_empty(),
                    label: if name.is_empty() {
                        local_num(&fmt_fixed(n as f64, 0), lang)
                    } else {
                        name
                    },
                    rows: Vec::new(),
                    n: 0,
                }
            })
            .collect();
        let under = if k.card { &k.surface } else { &k.back };
        let plot = opt_num(o, "plotTransparency", 0.0, 100.0, 0.0) / 100.0;
        let mut out = Bands {
            xs,
            ys,
            zones,
            points: opt_bool(o, "zonePoints", false),
            names: opt_enum(o, "zoneNames", &["inside", "legend", "none"], "inside"),
            figure: opt_enum(o, "zoneCount", &["share", "count", "none"], "share"),
            line: opt_color(o, "zoneLine", &k.text),
            total: 0,
            back,
            ground: mix(under, &opt_color(o, "plotColor", under), 1.0 - plot),
            edges: HashMap::new(),
        };
        for (row, x, y) in at {
            let i = out.zone(x, y);
            out.total += 1;
            if let Some(z) = out.zones.get_mut(i) {
                z.rows.push(row);
                z.n += 1;
            }
        }
        out
    }

    /// The zone of a point ([`zone_at`]).
    pub(super) fn zone(&self, x: f64, y: f64) -> usize {
        zone_at(&self.xs, &self.ys, x, y)
    }

    /// Takes `n`, how many points each zone has of them all, where the points drawn are some of them: a zone's
    /// name then stands for the points between its thresholds, not for those drawn.
    pub(super) fn count_all(&mut self, n: &[usize]) {
        self.total = n.iter().sum();
        for (z, n) in self.zones.iter_mut().zip(n) {
            z.n = *n;
            z.rows.clear();
        }
    }

    /// The thresholds around zone `i`: along x, then up y; `None` where it has no end.
    fn ends(&self, i: usize) -> [Option<f64>; 4] {
        let across = self.xs.len() + 1;
        let of = |l: &[f64], k: usize| {
            [
                k.checked_sub(1).and_then(|k| l.get(k)).copied(),
                l.get(k).copied(),
            ]
        };
        let ([a, b], [c, d]) = (of(&self.xs, i % across), of(&self.ys, i / across));
        [a, b, c, d]
    }

    /// The colour of a point of zone `i` whose own is `c`.
    pub(super) fn ink(&self, i: usize, c: String) -> String {
        match self.zones.get(i) {
            Some(z) if self.points => z.color.clone(),
            _ => c,
        }
    }

    /// The outline a point of zone `i` needs to be seen over it: `edge`, the one it has ("" for none), when
    /// it or the fill `c` at `opacity` stands out, else `edge` or `c` nearer to the texts' colour.
    pub(super) fn edge(&mut self, k: &Look, i: usize, c: &str, opacity: f64, edge: String) -> String {
        let Some(z) = self.zones.get(i) else { return edge };
        let key = (i, format!("{c}{edge}"));
        if let Some(known) = self.edges.get(&key) {
            return known.clone().unwrap_or(edge);
        }
        let under = mix(&self.ground, &z.color, z.opacity);
        let seen = |x: &str| contrast(x, &under) >= SEEN;
        let found = if seen(&mix(&under, c, opacity)) || (!edge.is_empty() && seen(&edge)) {
            None
        } else {
            let from = if edge.is_empty() { c } else { &edge };
            let near = (0..=10).map(|t| mix(from, &k.label, f64::from(t) / 10.0));
            Some(
                near.into_iter()
                    .find(|m| seen(m))
                    .unwrap_or_else(|| k.on(&under, &under)),
            )
        };
        self.edges.insert(key, found.clone());
        found.unwrap_or(edge)
    }

    /// The boxes of the zones in the plot `[x0, y0, x1, y1]`, `at` the pixels of a threshold of x (true) or
    /// of y; one outside the plot is empty.
    fn boxes(&self, plot: [f64; 4], at: &dyn Fn(bool, f64) -> f64) -> Vec<[f64; 4]> {
        let [x0, y0, x1, y1] = plot;
        let edges = |l: &[f64], across: bool, from: f64, to: f64| -> Vec<f64> {
            let (lo, hi) = (from.min(to), from.max(to));
            std::iter::once(from)
                .chain(l.iter().map(|t| at(across, *t).max(lo).min(hi)))
                .chain(std::iter::once(to))
                .collect()
        };
        let ends = |back: bool, a: f64, b: f64| if back { (b, a) } else { (a, b) };
        let ((left, right), (foot, top)) = (ends(self.back[0], x0, x1), ends(self.back[1], y1, y0));
        let (xs, ys) = (
            edges(&self.xs, true, left, right),
            edges(&self.ys, false, foot, top),
        );
        ys.windows(2)
            .flat_map(|v| xs.windows(2).map(move |h| (h, v)))
            .map(|(h, v)| match (h, v) {
                ([a, b], [c, d]) => [a.min(*b), c.min(*d), a.max(*b), c.max(*d)],
                _ => [x0, y0, x0, y0],
            })
            .collect()
    }

    /// Fills the zones; returns their boxes.
    pub(super) fn fill(
        &self,
        p: &mut Vec<Prim>,
        plot: [f64; 4],
        at: &dyn Fn(bool, f64) -> f64,
    ) -> Vec<[f64; 4]> {
        let boxes = self.boxes(plot, at);
        for (z, [a, b, c, d]) in self.zones.iter().zip(&boxes) {
            if c - a > 0.0 && d - b > 0.0 && z.opacity > 0.0 {
                p.push(plot_rect(*a, *b, c - a, d - b, &z.color, z.opacity));
            }
        }
        boxes
    }

    /// The thresholds' dashed lines, each once, those inside the axes `x` and `y` (their two ends).
    pub(super) fn lines(
        &self,
        p: &mut Vec<Prim>,
        [x0, y0, x1, y1]: [f64; 4],
        at: &dyn Fn(bool, f64) -> f64,
        (x, y): ([f64; 2], [f64; 2]),
    ) {
        let once = |l: &[f64], [lo, hi]: [f64; 2]| -> Vec<f64> {
            let mut l: Vec<f64> = l.iter().copied().filter(|t| *t >= lo && *t <= hi).collect();
            l.dedup();
            l
        };
        for t in once(&self.xs, x) {
            dashes(
                p,
                &[(at(true, t), y0), (at(true, t), y1)],
                &self.line,
                1.0,
                4.0,
                3.0,
            );
        }
        for t in once(&self.ys, y) {
            dashes(
                p,
                &[(x0, at(false, t)), (x1, at(false, t))],
                &self.line,
                1.0,
                4.0,
                3.0,
            );
        }
    }

    /// The share or the number of the points of `z` ("" when neither is asked).
    fn count(&self, z: &Zone, lang: &str) -> String {
        match self.figure {
            "share" => pct_label(z.n as f64 / self.total.max(1) as f64 * 100.0, 0, lang),
            "count" => local_num(&fmt_fixed(z.n as f64, 0), lang),
            _ => String::new(),
        }
    }

    /// Whether the names are in a legend.
    pub(super) fn listed(&self) -> bool {
        self.names == "legend"
    }

    /// Zone `i` in the legend: its number, its name and its points.
    fn entry(&self, i: usize, lang: &str) -> String {
        let number = local_num(&fmt_fixed((i + 1) as f64, 0), lang);
        let Some(z) = self.zones.get(i) else {
            return number;
        };
        let count = self.count(z, lang);
        match (z.named, count.is_empty()) {
            (true, false) => format!("{number}. {} · {count}", z.label),
            (true, true) => format!("{number}. {}", z.label),
            (false, false) => format!("{number} · {count}"),
            (false, true) => number,
        }
    }

    /// The swatch of zone `z`, from `x`, its middle at `cy`.
    fn key(&self, k: &Look, z: &Zone, x: f64, cy: f64) -> Prim {
        let under = mix(&self.ground, &z.color, z.opacity);
        let fill = if self.points { &z.color } else { &under };
        let mut key = super::rect(x, cy - 5.0, 10.0, 10.0, fill, 1.0);
        if let Prim::Rect { deco, .. } = &mut key {
            *deco = Deco {
                stroke: k.text.to_string(),
                sw: 1.0,
                ..Deco::default()
            };
        }
        key.inked(Ink::Empty)
    }

    /// The zones in a legend at the left or right, each in `width` pixels: its name is cut before its count is.
    pub(super) fn entries(&self, lang: &str, size: f64, width: f64) -> Vec<(String, String)> {
        let of = |(i, z): (usize, &Zone)| {
            let (whole, count) = (self.entry(i, lang), self.count(z, lang));
            let after = format!(" · {count}");
            let s = if z.named && !count.is_empty() && est(&whole, size) > width {
                let name = whole.strip_suffix(&after).unwrap_or(&whole);
                room::name(name, size, width - est(&after, size)) + &after
            } else {
                whole
            };
            (s, z.color.clone())
        };
        self.zones.iter().enumerate().map(of).collect()
    }

    /// Gives the zones of a column just drawn from primitive `from` on their own swatches; the primitives of
    /// each zone's.
    pub(super) fn in_column(&self, p: &mut [Prim], k: &Look, from: usize, first: usize) -> Vec<Vec<usize>> {
        let mut parts = vec![Vec::new(); self.zones.len()];
        let swatches: Vec<(usize, f64, f64)> = (from..p.len())
            .filter_map(|i| match p.get(i) {
                Some(q @ Prim::Rect { x, y, .. }) if q.ink() == Ink::Empty => Some((i, *x, *y)),
                _ => None,
            })
            .collect();
        for ((z, l), (i, x, y)) in self.zones.iter().zip(&mut parts).skip(first).zip(swatches) {
            l.push(i);
            if matches!(p.get(i + 1), Some(Prim::Text { .. })) {
                l.push(i + 1);
            }
            if let Some(q) = p.get_mut(i) {
                *q = self.key(k, z, x, y + 5.0);
            }
        }
        parts
    }

    /// The zones' names in rows from (`x0`, `y`) to `right`, in a visual `h` high: the height they take, the
    /// primitives of each zone's, and, where they do not all fit, what the reader scrolls: the first shown is
    /// `want` (`None`: another legend scrolls).
    pub(super) fn rows(
        &self,
        p: &mut Vec<Prim>,
        k: &Look,
        (x0, y, right, h): (f64, f64, f64, f64),
        t: &TextOpts,
        lang: &str,
        want: Option<usize>,
    ) -> (f64, Vec<Vec<usize>>, Option<LegendView>) {
        let mut parts = vec![Vec::new(); self.zones.len()];
        let size = t.set.size;
        let high = ROW + (size - k.name).max(0.0);
        // (the plot keeps the larger part)
        let most = ((h - 140.0) / 2.0 / high).floor().clamp(0.0, ROWS);
        if self.names != "legend" || most < 1.0 {
            return (0.0, parts, None);
        }
        // (a name leaves room for the count of those after it)
        let widest = (right - x0 - KEY - GAP - est("+99", size)).min(220.0);
        let n = self.zones.len();
        let texts: Vec<String> = (0..n)
            .map(|i| super::fit(&self.entry(i, lang), size, widest))
            .collect();
        // the names from `from` on, each with its place and its row, and where the count of the others goes
        let lay = |from: usize| {
            let (mut x, mut row) = (x0, 0.0);
            let mut l: Vec<(usize, f64, f64)> = Vec::new();
            for (i, s) in texts.iter().enumerate().skip(from) {
                let wide = KEY + est(s, size);
                if x > x0 && x + wide > right && row + 1.0 < most {
                    (x, row) = (x0, row + 1.0);
                }
                let after = if i + 1 == n && from == 0 {
                    0.0
                } else {
                    GAP + est(&format!("+{}", n - l.len()), size)
                };
                if row + 1.0 >= most && x > x0 && x + wide + after > right {
                    return (l, Some((x, row)));
                }
                l.push((i, x, row));
                x += wide + GAP;
            }
            (l, (from > 0).then_some((x, row)))
        };
        let (mut shown, mut mark) = lay(0);
        let mut view = None;
        if mark.is_some()
            && let Some(want) = want
        {
            let ends = |from: &usize| lay(*from).0.last().is_some_and(|e| e.0 + 1 == n);
            let last = (1..n).find(ends).unwrap_or(0);
            let first = want.min(last);
            if first > 0 {
                (shown, mark) = lay(first);
            }
            let (x, row) = mark.unwrap_or((x0, 0.0));
            let some = shown.len().max(1);
            let strip = right - x0;
            let long = (strip * some as f64 / n as f64).max(12.0).min(strip);
            let sum: f64 = texts.iter().fold(0.0, |a, s| a + (KEY + est(s, size) + GAP));
            let count = format!("+{}", n - some.min(n));
            let out = |i: &usize| *i < first || *i >= first + some;
            view = Some(LegendView {
                first,
                last,
                shown: some,
                count: n,
                step: r2(sum / n as f64),
                area: [x0, y, strip, high * most + 4.0].map(r2),
                bar: [x0, y + high * most, strip, 4.0].map(r2),
                thumb: [r2((strip - long) * first as f64 / last.max(1) as f64), r2(long)],
                ink: k.text.to_string(),
                mark: [x, y + high * row, est(&count, size), high].map(r2),
                rest: (0..n).filter(out).map(|i| self.entry(i, lang)).collect(),
                reversed: false,
                down: false,
            });
        }
        let rows = shown.last().map_or(0.0, |e| e.2).max(mark.map_or(0.0, |m| m.1));
        // (scrolled, the plot stays where it is)
        let rows = if view.is_some() { most - 1.0 } else { rows };
        let cy = |row: f64| y + high * (row + 0.5);
        for (i, x, row) in &shown {
            let (Some(z), Some(s), Some(l)) = (self.zones.get(*i), texts.get(*i), parts.get_mut(*i)) else {
                continue;
            };
            l.extend([p.len(), p.len() + 1]);
            p.push(self.key(k, z, *x, cy(*row)));
            p.push(dressed(
                text(x + KEY, cy(*row), s.clone(), size, &k.label, "start"),
                t,
            ));
        }
        if let Some((x, row)) = mark {
            let rest = format!("+{}", n - shown.len());
            p.push(dressed(text(x, cy(row), rest, size, &k.label, "start"), t));
        }
        (high * (rows + 1.0) + 4.0, parts, view)
    }

    /// The names in their zones (`boxes`), each in the corner away from the middle or at the nearest place of
    /// its zone that nothing (`clear`) is under, else on a plate; adds them to `parts`. Returns their boxes.
    pub(super) fn names(
        &self,
        p: &mut Vec<Prim>,
        k: &Look,
        boxes: &[[f64; 4]],
        clear: &Clear,
        parts: &mut [Vec<usize>],
        lang: &str,
    ) -> Vec<[f64; 4]> {
        let mut held = Vec::new();
        let across = self.xs.len() + 1;
        let told = parts.iter().any(|l| !l.is_empty());
        // (in a small plot a name on a plate would hide the points)
        let end = |k: usize| boxes.iter().map(|b| b[k]).fold(f64::NEG_INFINITY, f64::max);
        let start = |k: usize| boxes.iter().map(|b| b[k]).fold(f64::INFINITY, f64::min);
        let small = end(2) - start(0) < 160.0 || end(3) - start(1) < 60.0;
        for (i, (z, b)) in self.zones.iter().zip(boxes).enumerate() {
            let count = self.count(z, lang);
            let said: Vec<String> = match self.names {
                // the number its name has over the plot
                "legend" if told => vec![local_num(&fmt_fixed((i + 1) as f64, 0), lang)],
                "none" => vec![count],
                _ if !z.named => vec![count],
                _ if count.is_empty() => vec![z.label.clone()],
                _ => vec![format!("{} · {count}", z.label), z.label.clone()],
            };
            let room = b[2] - b[0] - 8.0;
            if b[3] - b[1] < k.tick + 4.0 {
                continue;
            }
            // whole, else without the count, else cut
            let whole = said.iter().find(|s| est(s, k.tick) <= room).cloned();
            let s = whole.unwrap_or_else(|| room::name(said.last().map_or("", String::as_str), k.tick, room));
            if s.is_empty() {
                continue;
            }
            let (last, first) = (i % across + 1 == across, i < across);
            let (ends, low) = (
                across > 1
                    && if self.back[0] {
                        i.is_multiple_of(across)
                    } else {
                        last
                    },
                !self.ys.is_empty()
                    && if self.back[1] {
                        i + across >= self.zones.len()
                    } else {
                        first
                    },
            );
            let (x, y, at, found) = place(b, (ends, low), &s, k.tick, clear);
            if !found && small {
                continue;
            }
            if !found {
                p.push(super::scatter::plate_of(k, at));
            }
            if let Some(l) = parts.get_mut(i) {
                l.push(p.len());
            }
            let anchor = if ends { "end" } else { "start" };
            p.push(text_w(x, y, s, k.tick, &k.text, anchor, 0.0, 600));
            held.push(at);
        }
        held
    }

    /// A click on a zone's name selects its points.
    pub(super) fn hits(&self, out: &mut Out, parts: &[Vec<usize>]) {
        for (i, (z, l)) in self.zones.iter().zip(parts).enumerate() {
            let Some((first, more)) = l.split_first() else {
                continue;
            };
            let mut hit = json!({"zone": z.label, "n": z.n, "rows": z.rows, "more": more});
            if z.n > z.rows.len() {
                hit["part"] = crate::crowd::Part::Zone(self.ends(i)).to_json();
            }
            out.hit_at(-1, *first, hit);
        }
    }
}

/// Most zones of a Line / Area+, and their colours until set.
pub const MAX_SPANS: usize = 4;
const SPAN_COLORS: [&str; MAX_SPANS] = ["#2E9E5B", "#E0A100", "#D64545", "#1C8FCC"];

/// A zone of a Line / Area+: between two values, or two dates or values of its axis (`across`); an end left
/// empty is the plot's.
struct Span {
    across: bool,
    ends: [Option<f64>; 2],
    color: String,
    opacity: f64,
    name: String,
}

/// The zones of a Line / Area+.
pub(super) struct Spans {
    list: Vec<Span>,
    /// Those that are not drawn: an end that says nothing, or outside the plot.
    pub left: usize,
}

impl Spans {
    /// The zones the options set; `key` a text's place on the axis.
    pub(super) fn of(o: &Value, key: &dyn Fn(&str) -> Option<f64>) -> Spans {
        let mut out = Spans {
            list: Vec::new(),
            left: 0,
        };
        for (i, color) in SPAN_COLORS.iter().enumerate() {
            let n = i + 1;
            let across = match opt_enum(o, &format!("zoneOn{n}"), &["none", "values", "axis"], "none") {
                "none" => continue,
                on => on == "axis",
            };
            let end = |k: &str| {
                let s = opt_text(o, &format!("{k}{n}"), 100).trim().to_string();
                if s.is_empty() {
                    return Some(None);
                }
                let v = if across { key(&s) } else { number(&s) };
                v.map(Some)
            };
            let (Some(from), Some(to)) = (end("zoneFrom"), end("zoneTo")) else {
                out.left += 1;
                continue;
            };
            out.list.push(Span {
                across,
                ends: match (from, to) {
                    (Some(a), Some(b)) if b < a => [to, from],
                    _ => [from, to],
                },
                color: opt_color(o, &format!("zoneColor{n}"), color),
                opacity: r2(opt_num(o, &format!("zoneOpacity{n}"), 0.0, 50.0, 15.0) / 100.0),
                name: opt_text(o, &format!("zoneName{n}"), 60).trim().to_string(),
            });
        }
        out
    }

    /// The values the zones are between, which the value axis holds.
    pub(super) fn values(&self) -> impl Iterator<Item = f64> {
        let own = self.list.iter().filter(|s| !s.across);
        own.flat_map(|s| s.ends).flatten()
    }

    /// Fills the zones in the plot `[x0, y0, x1, y1]`, `at` the pixels of a place on the axis (true) or of a
    /// value, with a dashed line at each end inside it; returns the boxes of those with a name.
    pub(super) fn fill(
        &mut self,
        p: &mut Vec<Prim>,
        k: &Look,
        [x0, y0, x1, y1]: [f64; 4],
        at: &dyn Fn(bool, f64) -> f64,
    ) -> Vec<([f64; 4], String)> {
        let mut named = Vec::new();
        for s in &self.list {
            let (lo, hi) = if s.across { (x0, x1) } else { (y0, y1) };
            // (up the plot, the first value is at the foot)
            let [from, to] = if s.across { s.ends } else { [s.ends[1], s.ends[0]] };
            let a = from.map_or(lo, |v| at(s.across, v));
            let b = to.map_or(hi, |v| at(s.across, v));
            let (c, d) = (a.max(lo), b.min(hi));
            if d - c < 0.01 {
                self.left += 1;
                continue;
            }
            let zone = if s.across { [c, y0, d, y1] } else { [x0, c, x1, d] };
            let [e, f, g, h] = zone;
            if s.opacity > 0.0 {
                p.push(plot_rect(e, f, g - e, h - f, &s.color, s.opacity));
            }
            for v in [a, b].into_iter().filter(|v| *v > lo + 0.01 && *v < hi - 0.01) {
                let ends = if s.across {
                    [(v, y0), (v, y1)]
                } else {
                    [(x0, v), (x1, v)]
                };
                dashes(p, &ends, &k.text, 1.0, 2.0, 3.0);
            }
            if !s.name.is_empty() {
                named.push((zone, s.name.clone()));
            }
        }
        named
    }
}

/// Writes the names of the zones `named` of a Line / Area+, each at the nearest place to its zone's top left
/// that nothing is under, else on a plate; the words after them keep clear of them. How many have no room.
pub(super) fn span_names(
    p: &mut Vec<Prim>,
    k: &Look,
    named: &[([f64; 4], String)],
    clear: &mut Clear,
) -> usize {
    let mut left = 0;
    for (b, name) in named {
        let s = room::name(name, k.tick, b[2] - b[0] - 8.0);
        if s.is_empty() || b[3] - b[1] < k.tick + 4.0 {
            left += 1;
            continue;
        }
        let (x, y, at, found) = place(b, (false, false), &s, k.tick, clear);
        if !found {
            p.push(super::scatter::plate_of(k, at));
        }
        p.push(text_w(x, y, s, k.tick, &k.text, "start", 0.0, 600));
        clear.mark(at);
    }
    left
}

/// A number as it is typed, with a point or a comma.
pub(super) fn number(s: &str) -> Option<f64> {
    s.replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|x| x.abs() <= 1e15)
}

/// Where text `s` goes in box `b`: from its left, or its right (`ends`), top or foot (`low`) corner along
/// the edge, then line by line; its anchor, its box, and whether nothing (`clear`) is under it.
fn place(
    b: &[f64; 4],
    (ends, low): (bool, bool),
    s: &str,
    size: f64,
    clear: &Clear,
) -> (f64, f64, [f64; 4], bool) {
    let (wide, half) = (est(s, size), size / 2.0 + 1.0);
    let side = ((b[2] - b[0] - wide) / 2.0).min(6.0);
    let edge = ((b[3] - b[1]) / 2.0).min(8.0);
    let (x, across) = if ends {
        (b[2] - side, -12.0)
    } else {
        (b[0] + side, 12.0)
    };
    let (y, down) = if low {
        (b[3] - edge, -7.0)
    } else {
        (b[1] + edge, 7.0)
    };
    let boxed = |x: f64, y: f64| {
        let a = if ends { x - wide } else { x };
        [a - 2.0, y - half, a + wide + 2.0, y + half]
    };
    for row in 0..12 {
        for step in 0..40 {
            let (x, y) = (x + across * f64::from(step), y + down * f64::from(row));
            let at = boxed(x, y);
            if (row > 0 && (at[1] < b[1] || at[3] > b[3])) || (step > 0 && (at[0] < b[0] || at[2] > b[2])) {
                break;
            }
            if clear.free(&at) {
                return (x, y, at, true);
            }
        }
    }
    (x, y, boxed(x, y), false)
}

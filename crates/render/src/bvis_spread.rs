//! The box plot's two other shapes (docs/formats/bicraft-visuals.md "Ranges and each value"), one
//! lying row per category: `ranges`, a bar from the lowest to the highest value on one common
//! scale, coloured by value, with a dot at the median or the mean and both ends in figures; and
//! `values`, the density of the values over each of them drawn as a point, the median a stroke.
//! The same layout is in `crates/engine/src/bvis/box_spread.ts`.
//! Role: render visual

use super::box_plot::{CENTERS, MAX_BOXES, Stats};
use super::bullet::{LEFT, SEEN};
use super::{
    Data, FormatUnit, Opts, PAD, Title, Units, axis_domain, density, fit, label_width, lang_in, names_of,
    path, plot_back, poly, room_for, row_extra, scale, text_at, unit_of_roles, value_text, x_axis, x_grid,
};
use crate::chart_pack::lerp_color;
use crate::inks::Ink;
use crate::item_scroll::{Reader, SIDE, View};
use crate::look::{Look, clip_to, contrast, mix};
use crate::room::SCALE;
use crate::spec::{Deco, Domain, Prim, TextOpts, dressed, est, inside, line, r2, text};
use crate::visual_words::word;

/// A category: its name, its statistics, its rows and its values.
pub(super) type Group = (String, Stats, Vec<usize>, Vec<f64>);

/// Most points drawn by one visual, shared between the categories in view; past them each one
/// draws a sample (docs/formats/bicraft-visuals.md has the measure behind the number).
pub const MAX_POINTS: usize = 3000;
/// The fewest points of a category that has as many values.
const FEWEST: usize = 30;
/// Points of a density.
const SHAPE_POINTS: usize = 64;
/// The least height of a visual that explains its marks.
const KEYED: f64 = 110.0;
/// The most pieces a coloured bar is drawn in, and the width of one where they are fewer (up to 4 px
/// with what goes under the next one: high contrast draws an edge around wider marks).
const PIECES: f64 = 120.0;
const PIECE: f64 = 3.4;
/// The most pieces of all the bars of a visual.
const ALL_PIECES: f64 = 4000.0;
/// The least height of a row of points.
const POINTS_ROW: f64 = 26.0;

/// What both shapes read of the visual.
struct Frame<'a> {
    d: &'a Data,
    o: Opts<'a>,
    k: &'a Look,
    boxes: &'a [Group],
    names: Vec<String>,
    lang: &'a str,
    unit: FormatUnit,
    /// The names', the figures' and the scale's texts.
    tx: TextOpts,
    tl: TextOpts,
    ty: TextOpts,
    show_x: bool,
    /// The dot or the stroke is the mean (else the median).
    mean: bool,
    w: f64,
    h: f64,
}

/// A mark of the key, before its words.
enum Mark {
    /// A bar from the lowest to the highest value.
    Bar,
    /// The dot at the median.
    Dot,
    /// The stroke at the median.
    Stroke,
    /// A value.
    Point,
}

impl<'a> Frame<'a> {
    fn new(d: &'a Data, o: Opts<'a>, k: &'a Look, boxes: &'a [Group], w: f64, h: f64) -> Self {
        let tx = text_at(o.0, "x", k.name, &k.label);
        Self {
            d,
            o,
            k,
            boxes,
            names: boxes.iter().map(|b| clip_to(&b.0, 40)).collect(),
            lang: lang_in(d),
            unit: unit_of_roles(d, k, &["value"], lang_in(d)),
            show_x: d.col("category", 0).is_some() && tx.shown(true),
            tx,
            tl: text_at(o.0, "labels", k.value, &k.label),
            ty: text_at(o.0, "y", k.tick, &k.text),
            mean: o.choice("box", "center", &CENTERS) == "mean",
            w,
            h,
        }
    }

    /// The value the dot or the stroke marks.
    fn center(&self, s: &Stats) -> f64 {
        if self.mean { s.mean } else { s.median }
    }

    fn center_name(&self) -> &'static str {
        word(self.lang, if self.mean { "Mean" } else { "Median" })
    }

    /// The scale over the values of every category, in view or not.
    fn domain(&self, grid: bool) -> Domain {
        let vals: Vec<f64> = self.boxes.iter().flat_map(|b| [b.1.min, b.1.max]).collect();
        axis_domain(&self.o.axis(grid), &vals, false)
    }

    fn figure(&self, v: f64, most: f64) -> String {
        let s = value_text(self.d, &["value"], v, self.lang);
        self.unit.label(&self.tl, v, most, self.lang, s)
    }

    /// The height of the key over the rows (0: none).
    fn key_height(&self) -> f64 {
        if self.o.flag("box", "key", true) && self.h >= KEYED {
            self.k.name + 10.0
        } else {
            0.0
        }
    }

    /// The key: what each mark stands for, those that fit in the width.
    fn key(&self, out: &mut Vec<Prim>, marks: &[(Mark, &str, &str)]) {
        let k = self.k;
        if self.key_height() == 0.0 {
            return;
        }
        let (mut x, y) = (PAD, PAD + k.name / 2.0 + 1.0);
        for (mark, color, s) in marks {
            let wide = match mark {
                Mark::Bar => 22.0,
                _ => 10.0,
            };
            let end = x + wide + 6.0 + est(s, k.name);
            if end > self.w - PAD {
                break;
            }
            let mid = x + wide / 2.0;
            match mark {
                Mark::Bar => out.push(plain_bar(k, x, y - 3.0, wide, 6.0, color)),
                Mark::Dot => out.push(ring(k, mid, y, 4.5)),
                Mark::Stroke => out.push(line(mid, y - 6.0, mid, y + 6.0, color, 2.0)),
                Mark::Point => out.push(point(mid, y, 2.5, color)),
            }
            out.push(text(
                x + wide + 6.0,
                y,
                (*s).to_string(),
                k.name,
                &k.text,
                "start",
                0.0,
            ));
            x = end + 16.0;
        }
    }

    /// The names of the rows in view, ending at `right`, in a column `wide` pixels wide.
    fn row_names(&self, out: &mut Vec<Prim>, view: &View, right: f64, wide: f64, mid: &dyn Fn(usize) -> f64) {
        if !self.show_x {
            return;
        }
        let size = self.tx.set.size;
        for (g, i) in view.range().enumerate() {
            let s = self
                .names
                .get(i)
                .map(|s| fit(s, wide - 6.0, size))
                .unwrap_or_default();
            out.push(dressed(
                text(right - 6.0, mid(g), s, size, &self.k.label, "end", 0.0),
                &self.tx,
            ));
        }
    }

    /// The titles of the categories (at the left) and of the values (below).
    fn titles(&self) -> (Title, Title) {
        let title = |part, axis, role, show| {
            self.o
                .title(part, axis, self.k, names_of(self.d, &[role]), show)
                .within(self.h)
        };
        let shown = self.o.axis(true).title;
        (
            title("xTitle", "x", "category", false),
            title("yTitle", "y", "value", shown),
        )
    }

    /// The names' column: as wide as the widest, at most two fifths of the visual.
    fn names_width(&self) -> f64 {
        if self.show_x {
            label_width(&self.names, self.tx.set.size, (self.w - 2.0 * PAD) * 0.4)
        } else {
            0.0
        }
    }
}

/// The statistics a unit carries, as the boxes' (its tooltip reads them).
pub(super) fn stats_of(s: &Stats) -> Vec<f64> {
    vec![
        s.n as f64,
        s.min,
        s.q1,
        s.median,
        s.q3,
        s.max,
        s.mean,
        s.beyond as f64,
    ]
}

/// A bar with round ends (square where the look's are).
fn plain_bar(k: &Look, x: f64, y: f64, w: f64, h: f64, fill: &str) -> Prim {
    Prim::Rect {
        x: r2(x),
        y: r2(y),
        w: r2(w),
        h: r2(h),
        fill: fill.to_string(),
        opacity: 1.0,
        deco: Deco {
            rx: if k.rounded {
                r2((h / 2.0).min(w / 2.0))
            } else {
                0.0
            },
            ..Deco::default()
        },
    }
}

/// A ring in the ink of the values over the surface: the dot of a range.
fn ring(k: &Look, x: f64, y: f64, r: f64) -> Prim {
    Prim::Circle {
        cx: r2(x),
        cy: r2(y),
        r: r2(r),
        fill: k.surface.clone(),
        opacity: 1.0,
        deco: Deco {
            stroke: k.label.to_string(),
            sw: 2.0,
            ink: Ink::Hollow,
            ..Deco::default()
        },
    }
}

/// A value as a point, seen through where several meet.
fn point(x: f64, y: f64, r: f64, fill: &str) -> Prim {
    Prim::Circle {
        cx: r2(x),
        cy: r2(y),
        r: r2(r),
        fill: fill.to_string(),
        opacity: 0.6,
        deco: Deco::default(),
    }
}

/// The colours of the scale, from its lowest to its highest value: those asked for, else the
/// boxes' colour from its lightest shade that still stands out (3:1) to a strong one, the bright
/// one on a dark page.
struct Ramp {
    low: String,
    middle: String,
    high: String,
}

impl Ramp {
    fn of(o: Opts<'_>, k: &Look, fill: &str) -> Self {
        let faint = [0.5, 0.4, 0.3, 0.2, 0.1]
            .into_iter()
            .map(|t| mix(fill, &k.surface, t))
            .find(|c| contrast(c, &k.surface) >= 3.0)
            .unwrap_or_else(|| fill.to_string());
        let strong = mix(fill, if k.night { "#FFFFFF" } else { "#000000" }, 0.4);
        Self {
            low: o.color("colors", "low", &faint),
            middle: o.color("colors", "middle", ""),
            high: o.color("colors", "high", &strong),
        }
    }

    /// The colour at `t`, from 0 to 1 along the scale.
    fn at(&self, t: f64) -> String {
        let t = t.clamp(0.0, 1.0);
        if self.middle.is_empty() {
            lerp_color(&self.low, &self.high, t)
        } else if t < 0.5 {
            lerp_color(&self.low, &self.middle, t * 2.0)
        } else {
            lerp_color(&self.middle, &self.high, t * 2.0 - 1.0)
        }
    }
}

/// The ranges: `u` gets one unit per category, as the boxes give.
#[allow(clippy::too_many_arguments)]
pub(super) fn ranges(
    d: &Data,
    o: Opts<'_>,
    k: &Look,
    boxes: &[Group],
    fill: &str,
    w: f64,
    h: f64,
    out: &mut Vec<Prim>,
    u: &mut Units,
) {
    let f = Frame::new(d, o, k, boxes, w, h);
    let ln = o.lines(k);
    // the figures say the values: the scale's own and its gridlines come only when asked for
    let numbers = f.ty.shown(false);
    let dom = f.domain(false);
    let most = dom.lo.abs().max(dom.hi.abs());
    let (side, foot) = f.titles();
    let top = PAD + f.key_height();
    let row = if numbers { 18.0 + row_extra(k, &f.ty) } else { 0.0 };
    let bottom = h - PAD - row - foot.h;
    if bottom - top < 8.0 {
        return;
    }
    let figured = f.tl.shown(true);
    let size = f.tl.set.size;
    let least = if f.show_x { f.tx.set.size * 1.1 } else { 6.0 };
    let least = if figured { least.max(size * 1.1) } else { least };
    let n = boxes.len().min(MAX_BOXES).min(room_for(bottom - top, least));
    let view = View::new(Reader::of(o.0), boxes.len(), n, 1);
    view.count_in(&mut u.cuts, LEFT, SEEN);
    let step = (bottom - top) / n as f64;
    let mid = |g: usize| top + step * (g as f64 + 0.5);
    let edge = if view.bar { w - SIDE } else { w };
    let from = PAD + side.h + f.names_width();
    // the lowest figures end where the scale starts, the highest start where it ends
    let widest = |of: &dyn Fn(&Stats) -> f64| {
        let wide = boxes.iter().map(|b| est(&f.figure(of(&b.1), most), size));
        wide.fold(0.0, f64::max) + 8.0
    };
    let (lows, highs) = (widest(&|s| s.min), widest(&|s| s.max));
    let figured = figured && edge - PAD - highs - (from + lows) >= SCALE;
    let (left, right) = if figured {
        (from + lows, edge - PAD - highs)
    } else {
        (from, edge - PAD)
    };
    if right - left < 8.0 {
        return;
    }
    k.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &ln, left, right, top, bottom);
    if o.axis(false).gridlines {
        x_grid(out, &ln, &dom, left, right, top, bottom);
    }
    let ramp = Ramp::of(o, k, fill);
    let lo = boxes.iter().map(|b| b.1.min).fold(f64::INFINITY, f64::min);
    let hi = boxes.iter().map(|b| b.1.max).fold(f64::NEG_INFINITY, f64::max);
    // the colour at `x`: where its value lies between the lowest and the highest of all
    let (a0, b0) = (scale(&dom, left, right, lo), scale(&dom, left, right, hi));
    let at = |x: f64| ramp.at(if b0 > a0 { (x - a0) / (b0 - a0) } else { 1.0 });
    f.key(
        out,
        &[
            (Mark::Bar, &ramp.at(0.5), word(f.lang, "Lowest and highest")),
            (Mark::Dot, "", f.center_name()),
        ],
    );
    let t = (step * 0.34).clamp(3.0, 8.0);
    let r = if k.rounded { t / 2.0 } else { 0.0 };
    let pieces = PIECES.min((ALL_PIECES / n as f64).floor()).max(1.0);
    for (g, (_, s, rows, _)) in boxes.iter().skip(view.first).take(n).enumerate() {
        let y = mid(g);
        let track = plain_bar(k, left, y - t / 2.0, right - left, t, &k.empty);
        out.push(track.inked(Ink::Empty));
        let first = out.len();
        let (x1, x2) = (scale(&dom, left, right, s.min), scale(&dom, left, right, s.max));
        if x2 - x1 < t {
            // one value alone, or nearly: a mark as wide as it is high
            let c = ((x1 + x2) / 2.0).max(left + t / 2.0).min(right - t / 2.0);
            out.push(plain_bar(k, c - t / 2.0, y - t / 2.0, t, t, &at(c)));
        } else {
            out.push(plain_bar(k, x1, y - t / 2.0, x2 - x1, t, &at((x1 + x2) / 2.0)));
            if r > 0.0 {
                out.push(disc(x1 + r, y, r, &at(x1)));
                out.push(disc(x2 - r, y, r, &at(x2)));
            }
            let (a, b) = (x1 + r, x2 - r);
            let m = ((b - a) / PIECE).ceil().clamp(1.0, pieces);
            let one = (b - a) / m;
            for i in 0..m as usize {
                let x = a + one * i as f64;
                // a little under the next one, so that no light shows between the two
                let wide = if i as f64 + 1.0 < m { one + 0.6 } else { one };
                out.push(piece(x, y - t / 2.0, wide, t, &at(x + one / 2.0)));
            }
        }
        // the dot keeps inside the scale's ends
        let c = scale(&dom, left, right, f.center(s));
        out.push(ring(k, c, y, t / 2.0 + 2.0));
        if figured {
            for (v, x, anchor) in [(s.min, left - 8.0, "end"), (s.max, right + 8.0, "start")] {
                let s = f.figure(v, most);
                out.push(dressed(text(x, y, s, size, &k.label, anchor, 0.0), &f.tl));
            }
        }
        let marks: Vec<usize> = (first..out.len()).collect();
        u.unit(rows.clone(), stats_of(s), &marks);
    }
    f.row_names(out, &view, from, from - PAD - side.h, &mid);
    if numbers {
        x_axis(
            out, k, &ln.axis, &dom, left, right, bottom, w, &f.ty, f.lang, &f.unit,
        );
    }
    foot.below(out, k, left, right, h - PAD);
    side.beside(out, k, top, bottom);
    let area = [0.0, 0.0, w, h];
    u.scroll = view.down(out, k, "categories", step, [w, top, bottom], area);
}

/// A round end of a bar.
fn disc(x: f64, y: f64, r: f64, fill: &str) -> Prim {
    Prim::Circle {
        cx: r2(x),
        cy: r2(y),
        r: r2(r),
        fill: fill.to_string(),
        opacity: 1.0,
        deco: Deco::default(),
    }
}

/// A piece of a bar.
fn piece(x: f64, y: f64, w: f64, h: f64, fill: &str) -> Prim {
    Prim::Rect {
        x: r2(x),
        y: r2(y),
        w: r2(w),
        h: r2(h),
        fill: fill.to_string(),
        opacity: 1.0,
        deco: Deco::default(),
    }
}

/// The values `vals` of a category of `s`, each as many as it stands for when they are some of its values.
pub(super) fn weighted(s: &Stats, vals: &[f64]) -> Vec<(f64, f64)> {
    let each = s.n.max(vals.len()) as f64 / vals.len().max(1) as f64;
    vals.iter().map(|v| (*v, each)).collect()
}

/// The places of `m` values spread evenly over `n` sorted ones, the first and the last among them.
pub(crate) fn sampled(n: usize, m: usize) -> Vec<usize> {
    if n <= m || m < 2 {
        return (0..n.min(m.max(1))).collect();
    }
    (0..m)
        .map(|i| (i as f64 * (n - 1) as f64 / (m - 1) as f64 + 0.5).floor() as usize)
        .collect()
}

/// Each value under its category's density: `u` gets one unit per category, as the boxes give.
#[allow(clippy::too_many_arguments)]
pub(super) fn values(
    d: &Data,
    o: Opts<'_>,
    k: &Look,
    boxes: &[Group],
    fill: &str,
    stroke: &str,
    w: f64,
    h: f64,
    out: &mut Vec<Prim>,
    u: &mut Units,
) {
    let f = Frame::new(d, o, k, boxes, w, h);
    let ln = o.lines(k);
    let dom = f.domain(true);
    let most = dom.lo.abs().max(dom.hi.abs());
    let (side, foot) = f.titles();
    let top = PAD + f.key_height();
    let numbers = if f.ty.shown(true) {
        18.0 + row_extra(k, &f.ty)
    } else {
        6.0
    };
    let bottom = h - PAD - numbers - foot.h;
    let n = boxes.len().min(MAX_BOXES).min(room_for(bottom - top, POINTS_ROW));
    let view = View::new(Reader::of(o.0), boxes.len(), n, 1);
    view.count_in(&mut u.cuts, LEFT, SEEN);
    let edge = if view.bar { w - SIDE } else { w };
    let left = PAD + side.h + f.names_width();
    let right = edge - PAD;
    if right - left < 8.0 || bottom - top < 8.0 {
        return;
    }
    // the points of each category in view: every value, or a sample of them
    let share = (MAX_POINTS / n).max(FEWEST);
    let shown = || boxes.iter().skip(view.first).take(n).enumerate();
    u.cuts.add(
        "Values without a point, a sample is drawn: {0}",
        shown().map(|(_, b)| b.1.n.saturating_sub(share)).sum(),
    );
    k.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &ln, left, right, top, bottom);
    if o.axis(true).gridlines {
        x_grid(out, &ln, &dom, left, right, top, bottom);
    }
    f.key(
        out,
        &[
            (Mark::Stroke, stroke, f.center_name()),
            (Mark::Point, fill, word(f.lang, "One value")),
        ],
    );
    let step = (bottom - top) / n as f64;
    let xs = |v: f64| scale(&dom, left, right, v);
    let size = f.tl.set.size;
    let figured = f.tl.shown(true) && step >= size * 3.5;
    // a row at most 110 px high, in the middle of its band: the figure, the shape, the points
    let high = step.min(110.0);
    let head = if figured { size + 3.0 } else { 2.0 };
    let tall = (high - head) * 0.6;
    let r = if step < 40.0 { 2.0 } else { 2.5 };
    for (g, (_, s, rows, vals)) in shown() {
        let y0 = top + step * (g as f64 + 0.5) - high / 2.0;
        let base = y0 + head + tall;
        let foot = y0 + high - 2.0;
        let first = out.len();
        let weighted = weighted(s, vals);
        // the shape runs a little past the ends, where it comes down to nothing
        let past = (s.max - s.min) * 0.15;
        let (a, b) = ((s.min - past).max(dom.lo), (s.max + past).min(dom.hi));
        let shape = density(&weighted, a, b, SHAPE_POINTS).unwrap_or_default();
        let peak = shape.iter().copied().fold(0.0, f64::max);
        if peak > 0.0 {
            let x = |i: usize| xs(a + (b - a) * i as f64 / (SHAPE_POINTS - 1) as f64);
            let over: Vec<(f64, f64)> = shape
                .iter()
                .enumerate()
                .map(|(i, y)| (x(i), base - y / peak * tall))
                .collect();
            let mut pts = vec![(xs(a), base)];
            pts.extend(over.iter().copied());
            pts.push((xs(b), base));
            out.push(poly(&pts, fill, 0.25));
            out.push(path(&over, fill, if k.minimal() { 1.0 } else { 1.5 }));
        }
        // the points in the strip under it, spread down by the golden ratio so that few meet
        let mut sorted = vals.clone();
        sorted.sort_by(f64::total_cmp);
        let (p0, strip) = (base + r + 2.0, (foot - r - (base + r + 2.0)).max(0.0));
        for (j, i) in sampled(sorted.len(), share).into_iter().enumerate() {
            let Some(v) = sorted.get(i) else { continue };
            let at = (j + 1) as f64 * 0.618_033_988_749_894_9;
            out.push(point(xs(*v), p0 + strip * (at - at.floor()), r, fill));
        }
        let x = xs(f.center(s));
        let wide = if k.staged() { 4.0 } else { 2.0 };
        out.push(line(x, y0 + head, x, foot, stroke, wide));
        if figured {
            let s = f.figure(f.center(s), most);
            let x = inside(x, &s, size, w);
            out.push(dressed(
                text(x, y0 + size / 2.0, s, size, &k.label, "middle", 0.0),
                &f.tl,
            ));
        }
        let marks: Vec<usize> = (first..out.len()).collect();
        u.unit(rows.clone(), stats_of(s), &marks);
    }
    x_axis(
        out, k, &ln.axis, &dom, left, right, bottom, w, &f.ty, f.lang, &f.unit,
    );
    let mid = |g: usize| top + step * (g as f64 + 0.5);
    f.row_names(out, &view, left, left - PAD - side.h, &mid);
    foot.below(out, k, left, right, h - PAD);
    side.beside(out, k, top, bottom);
    let area = [0.0, 0.0, w, h];
    u.scroll = view.down(out, k, "categories", step, [w, top, bottom], area);
}

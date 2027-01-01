//! The BIcraft Dumbbell and slope chart (docs/formats/bicraft-visuals.md "Dumbbell and slope
//! chart"): two measures per category, `start` and `end`. As a dumbbell, one row per category
//! with a dot at each value joined by a line, on one horizontal scale; as a slope chart, two
//! vertical axes (start on the left, end on the right) with a line per category. The same
//! layout is in `crates/engine/src/bvis/dumbbell.ts`.

use super::bullet::{LEFT, SEEN};
use super::{
    Axis, Data, FormatUnit, Lines, Opts, PAD, Title, Units, axis_domain, fit, label_width, lang_in, legend,
    legend_row, names_of, path, plot_back, room_for, row_extra, scale, text_at, unit_of_roles, value_text,
    x_axis, x_grid,
};
use crate::chart_pack::table::whole;
use crate::inks::Ink;
use crate::item_scroll::{Reader, SIDE, View};
use crate::legends::Key;
use crate::look::{Look, clip_to, mix};
use crate::room::{self, SCALE};
use crate::side_legend;
use crate::spec::{Prim, TextOpts, dressed, est, inside, line, text};
use crate::zones::{Described, Pass};
use serde_json::Value;

/// Most rows in view, and the least pixels each one takes: the others scroll. A slope chart, whose
/// lines share one room, draws the first of them.
pub const MAX_ROWS: usize = 200;
pub const LEAST: f64 = 3.0;
/// The least radius of two dots side by side.
const LEAST_DOT: f64 = 3.5;
/// The line joining the two values.
const LINE: &str = "#A6A6A6";
/// The roles whose format string writes the values' labels.
const VALUES: &[&str] = &["start", "end"];

struct Rows<'a> {
    d: &'a Data,
    n: usize,
    o: &'a Opts<'a>,
}

impl Rows<'_> {
    fn start(&self, i: usize) -> Option<f64> {
        self.d.col("start", 0).and_then(|c| c.num(i))
    }
    fn end(&self, i: usize) -> Option<f64> {
        self.d.col("end", 0).and_then(|c| c.num(i))
    }
    /// Row `i`'s value of `role` as its label: with its own format string, else the fields'.
    fn label(&self, role: &str, i: usize, tt: &Texts, most: f64) -> Option<String> {
        let c = self.d.col(role, 0)?;
        let v = c.num(i)?;
        let s = c
            .own_text(i, v, &tt.lang)
            .unwrap_or_else(|| value_text(self.d, VALUES, v, &tt.lang));
        Some(tt.unit.label(&tt.l, v, most, &tt.lang, s))
    }
    fn start_text(&self, i: usize, tt: &Texts, most: f64) -> Option<String> {
        self.label("start", i, tt, most)
    }
    fn end_text(&self, i: usize, tt: &Texts, most: f64) -> Option<String> {
        self.label("end", i, tt, most)
    }
    fn name(&self, i: usize) -> String {
        self.d
            .col("category", 0)
            .map(|c| clip_to(&c.label(i), 24))
            .unwrap_or_default()
    }
    fn values(&self) -> Vec<f64> {
        (0..self.n)
            .flat_map(|i| self.start(i).into_iter().chain(self.end(i)))
            .collect()
    }
    /// Row `i`'s unit: `marks` drawn for it (a dot first), stats: start, end.
    fn unit(&self, i: usize, marks: &[usize], u: &mut Units) {
        let stats = vec![self.start(i).unwrap_or(f64::NAN), self.end(i).unwrap_or(f64::NAN)];
        u.unit(vec![i], stats, marks);
    }
    fn field(&self, role: &str, def: &str) -> String {
        self.d
            .col(role, 0)
            .map(|c| c.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| def.to_string())
    }
}

/// Lays the dumbbell or slope chart out; `u` gets one unit per row.
pub(crate) fn layout(d: &Data, o: Opts<'_>, w: f64, h: f64, out: &mut Vec<Prim>, u: &mut Units) {
    let slope_mode = o.flag("style", "slope", false);
    let r = Rows {
        d,
        n: if slope_mode {
            d.rows().min(MAX_ROWS)
        } else {
            d.rows()
        },
        o: &o,
    };
    if r.values().is_empty() {
        u.cuts.nothing(false);
        return;
    }
    let k = o.look();
    let ends = [r.field("start", "Start"), r.field("end", "End")];
    let k = k.led_by(ends.iter().map(String::as_str));
    // the line: Minimal's grey, else the two colours' mixed hue lightened towards the surface
    let start = o.color("colors", "start", &k.color(0));
    let end = o.color("colors", "end", &k.color(1));
    let line_def = if k.minimal() {
        LINE.to_string()
    } else {
        mix(&mix(&start, &end, 0.5), &k.surface, 0.55)
    };
    let c = Colors {
        line: o.color("colors", "line", &line_def),
        start,
        end,
    };
    let tl = text_at(o.0, "labels", if slope_mode { k.tick } else { k.value }, &k.label);
    let labels = tl.shown(o.flag("labels", "show", true));
    let place = o.get("legend", "position").and_then(Value::as_str);
    let mut places = side_legend::PLACES.iter().copied();
    let place = places.find(|p| Some(*p) == place).unwrap_or("Top");
    let tt = Texts {
        l: tl,
        x: text_at(o.0, "x", k.name, &k.label),
        y: text_at(o.0, "y", k.tick, &k.text),
        g: text_at(o.0, "legend", k.name, &k.text),
        lang: lang_in(d).to_string(),
        unit: unit_of_roles(d, &k, VALUES, lang_in(d)),
        axis: o.axis(true),
        lines: o.lines(&k),
        xt: o
            .title("xTitle", "x", &k, names_of(d, &["category"]), false)
            .within(h),
        yt: o.title("yTitle", "y", &k, names_of(d, VALUES), false).within(h),
        at: if k.pass == Pass::Chart {
            // (the legend stands in its own zone)
            ""
        } else {
            room::legend(side_legend::placed(place, d.turned(o)), w, h)
        },
        title: if o.flag("legend", "showTitle", false) {
            let s = o.get("legend", "titleText").and_then(Value::as_str).unwrap_or("");
            s.chars().take(200).collect::<String>().trim().to_string()
        } else {
            String::new()
        },
        first: whole(o.0.get("$legendFirst"), 1_000_000, 0),
    };
    if slope_mode {
        u.cuts.add(LEFT, d.rows() - r.n);
        slope(&r, &c, &k, labels, &tt, w, h, out, u);
    } else {
        dumbbell(&r, &c, &k, labels, &tt, w, h, out, u);
    }
}

/// The text settings: the value labels, the category names (`x`), the value scale (`y`), the
/// legend (the start and end names), the axis titles; the value axis's card, the lines and the
/// legend's place and title.
struct Texts {
    l: TextOpts,
    x: TextOpts,
    y: TextOpts,
    g: TextOpts,
    lang: String,
    unit: FormatUnit,
    axis: Axis,
    lines: Lines,
    /// The dumbbell's axis titles (the slope chart has no scale to title).
    xt: Title,
    yt: Title,
    at: &'static str,
    title: String,
    /// The legend's first entry, as the reader scrolled it.
    first: usize,
}

/// A line joining two points: Minimal's plain line, else a path with round caps.
#[allow(clippy::too_many_arguments)]
fn join(k: &Look, x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str, width: f64) -> Prim {
    if k.minimal() {
        line(x1, y1, x2, y2, stroke, width)
    } else {
        path(&[(x1, y1), (x2, y2)], stroke, width)
    }
    // a line of the data, whatever its colour: high contrast keeps it
    .inked(Ink::Dash(0))
}

struct Colors {
    start: String,
    end: String,
    line: String,
}

#[allow(clippy::too_many_arguments)]
fn dumbbell(
    r: &Rows<'_>,
    c: &Colors,
    k: &Look,
    labels: bool,
    tt: &Texts,
    w: f64,
    h: f64,
    out: &mut Vec<Prim>,
    u: &mut Units,
) {
    let names: Vec<String> = (0..r.n).map(|i| r.name(i)).collect();
    let has_cat = r.d.col("category", 0).is_some();
    let show_x = has_cat && tt.x.shown(true);
    let show_g = tt.g.shown(true) && !tt.at.is_empty();
    // the legend at the left or right takes its column from the plot
    let keys = [
        (r.field("start", "Start"), c.start.clone()),
        (r.field("end", "End"), c.end.clone()),
    ];
    if show_g && k.pass == Pass::Key {
        let items = keys.iter().enumerate().map(|(i, (n, c))| {
            let ink = if i == 0 { Ink::Hollow } else { Ink::Plain };
            (n.clone(), c.clone(), ink)
        });
        u.key = Some(Described {
            title: tt.title.clone(),
            items: items.collect(),
            key: Key::Disc,
            text: tt.g.clone(),
            ink: k.text.to_string(),
            place: tt.at,
            tails: Vec::new(),
            round: false,
        });
    }
    let side = if show_g && side_legend::aside(tt.at) {
        side_legend::width(
            k,
            &tt.title,
            keys.iter().map(|(n, _)| n.as_str()),
            Key::Disc,
            tt.g.set.size,
            w,
        )
    } else {
        0.0
    };
    let full = w;
    let w = w - side;
    let rowed = show_g && side == 0.0;
    let below = tt.at == "Bottom";
    let ls = tt.l.set.size;
    let lw = if show_x {
        label_width(&names, tt.x.set.size, (w - 2.0 * PAD) * 0.4)
    } else {
        0.0
    };
    let row = if rowed { legend_row(k, &tt.g) } else { 0.0 };
    let foot = h - PAD - if below { row } else { 0.0 };
    let top = PAD + if rowed && !below { row } else { 6.0 };
    let bottom = foot - 18.0 - row_extra(k, &tt.y) - tt.yt.h;
    if bottom - top < 8.0 {
        return;
    }
    // the rows that have the room to be read; the others scroll, or are counted. The scale, the
    // names' column and the labels' margins are those of every row, in view or not
    let least = if show_x { tt.x.set.size * 0.9 } else { LEAST };
    let n = r.n.min(MAX_ROWS).min(room_for(bottom - top, least));
    let view = View::new(Reader::of(r.o.0), r.n, n, 1);
    let rh = (bottom - top) / n as f64;
    view.count_in(&mut u.cuts, LEFT, SEEN);
    let mid = |i: usize| top + rh * (i.saturating_sub(view.first) as f64 + 0.5);
    // the bar's room, at the right
    let edge = if view.bar { w - SIDE } else { w };
    let rad = (rh * 0.3).clamp(
        2.0,
        if k.minimal() {
            6.0
        } else if k.staged() {
            10.0
        } else {
            7.0
        },
    );
    let stem = k.stem_width().min(rad * 1.2);
    let gap = rad + 4.0;
    let pad_x = if k.pills { 5.0 } else { 0.0 };
    // each row's smaller and larger value (one alone counts as the larger)
    let ends = |i: usize| match (r.start(i), r.end(i)) {
        (Some(a), Some(b)) if a > b => (Some(b), Some(a)),
        (Some(a), Some(b)) => (Some(a), Some(b)),
        (x, None) | (None, x) => (None, x),
    };
    let dom = axis_domain(&tt.axis, &r.values(), false);
    let most = dom.lo.abs().max(dom.hi.abs());
    let width = |s: &str| est(s, ls) + 2.0 * pad_x;
    // each row's two labels, the smaller value's first
    let tag_texts: Vec<[Option<String>; 2]> = (0..r.n)
        .map(|i| {
            let (start, end) = (r.start_text(i, tt, most), r.end_text(i, tt, most));
            match (r.start(i), r.end(i)) {
                (Some(a), Some(b)) if a > b => [end, start],
                (Some(_), Some(_)) => [start, end],
                (_, None) => [None, start],
                (None, _) => [None, end],
            }
        })
        .collect();
    // the margins beside the scale: room for the widest smaller value's label on the left and
    // the widest larger one's on the right (at least the look's margin, at most 30% of the plot)
    let (mut w_lo, mut w_hi) = (0.0f64, 0.0f64);
    if labels {
        for [lo, hi] in &tag_texts {
            w_lo = lo.as_deref().map_or(w_lo, |s| w_lo.max(width(s)));
            w_hi = hi.as_deref().map_or(w_hi, |s| w_hi.max(width(s)));
        }
    }
    let base = 28.0 + (k.value - 10.0) * 3.0 + if k.pills { 10.0 } else { 0.0 };
    let room = (w - 2.0 * PAD - tt.xt.h - lw) * 0.3;
    let margin = |wd: f64| {
        if labels {
            base.max((gap + wd + 2.0).min(room))
        } else {
            0.0
        }
    };
    let name_x = PAD + tt.xt.h + lw;
    let (mut left, mut right) = (name_x + margin(w_lo), edge - PAD - margin(w_hi));
    // the dots come before their labels where there is no room for both
    let crowded = labels && right - left < SCALE;
    let labels = labels && !crowded;
    if crowded {
        left = name_x + rad;
        right = edge - PAD - rad;
    }
    if right - left < 8.0 {
        return;
    }
    k.push_card(out, full, h);
    if side > 0.0 {
        let s = side_legend::Side {
            place: tt.at,
            wide: side,
            title: &tt.title,
            ink: &k.text,
            key: Key::Disc,
            first: tt.first,
        };
        let items = keys.iter().map(|(n, c)| (n.as_str(), c.as_str()));
        u.legend = side_legend::draw(out, k, &s, items, &tt.g, (full, h), &|i| {
            if i == 0 { Ink::Hollow } else { Ink::Plain }
        });
    }
    let plot = out.len();
    let xs = |v: f64| scale(&dom, left, right, v);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &tt.lines, left, right, top, bottom);
    if tt.axis.gridlines {
        x_grid(out, &tt.lines, &dom, left, right, top, bottom);
    }
    // the value labels: the smaller value on the left of its dot, the larger on the right (on
    // the other side where a margin capped at 30% leaves it no room, left out where neither side
    // has room), moved apart where they would overlap (`spread_boxes`, kept above the axis),
    // those that cannot fit in the plot left out (`fit_inside`)
    let (lo_x, hi_x) = (name_x, if view.bar { edge - PAD } else { w - 2.0 });
    let mut tags: Vec<Tag> = Vec::new();
    if labels {
        let texts = tag_texts.into_iter().enumerate();
        for (i, [lo_text, hi_text]) in texts.skip(view.first).take(n) {
            let y = mid(i);
            let (lo, hi) = ends(i);
            for (v, s, side) in [(lo, lo_text, 'w'), (hi, hi_text, 'e')] {
                let (Some(v), Some(s)) = (v, s) else {
                    continue;
                };
                let (x, wd) = (xs(v), width(&s));
                let fits_w = x - gap - wd >= lo_x;
                let fits_e = x + gap + wd <= hi_x;
                let side = match side {
                    'w' if !fits_w && fits_e => 'e',
                    'e' if !fits_e && fits_w => 'w',
                    s => s,
                };
                if (side == 'w' && !fits_w) || (side == 'e' && !fits_e) {
                    continue;
                }
                tags.push(Tag {
                    row: i,
                    x,
                    y,
                    s,
                    side,
                });
            }
        }
    }
    let spans: Vec<(f64, f64)> = tags
        .iter()
        .map(|t| {
            let wd = est(&t.s, ls) + 2.0 * pad_x;
            if t.side == 'w' {
                (t.x - gap - wd, t.x - gap)
            } else {
                (t.x + gap, t.x + gap + wd)
            }
        })
        .collect();
    let ys: Vec<f64> = tags.iter().map(|t| t.y).collect();
    let pill_gap = if k.pills { 6.0 } else { 0.0 };
    let (gap_y, hi) = (ls + 1.0 + pill_gap, bottom - ls / 2.0);
    let lo = (top + ls / 2.0).min(top + rh / 2.0);
    let at = fit_inside(&ys, lo, &|keep: &[usize]| {
        let sub: Vec<f64> = keep.iter().map(|i| ys.get(*i).copied().unwrap_or(0.0)).collect();
        let spans: Vec<(f64, f64)> = keep
            .iter()
            .map(|i| spans.get(*i).copied().unwrap_or((0.0, 0.0)))
            .collect();
        spread_boxes(&sub, &spans, gap_y, hi)
    });
    // a label over the dots or the line of a row is left out
    let over = |ty: f64, span: (f64, f64)| {
        view.range().any(|i| {
            let y = mid(i);
            let x: Vec<f64> = r.start(i).into_iter().chain(r.end(i)).map(xs).collect();
            let (a, b) = (
                x.iter().copied().fold(f64::INFINITY, f64::min),
                x.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            );
            (y - ty).abs() < ls * 0.35 + stem / 2.0 && a - rad < span.1 && b + rad > span.0
        })
    };
    let at: Vec<Option<f64>> = (at.into_iter().zip(&spans))
        .map(|(y, span)| y.filter(|y| !over(*y, *span)))
        .collect();
    for i in view.range() {
        let y = mid(i);
        let (a, b) = (r.start(i), r.end(i));
        let (ra, rb) = match (a, b) {
            (Some(a), Some(b)) if !k.earlier => radii(rad, (xs(a) - xs(b)).abs()),
            _ => (rad, rad),
        };
        let (mut dots, mut marks) = (Vec::new(), Vec::new());
        if let (Some(a), Some(b)) = (a, b) {
            marks.push(out.len());
            out.push(join(k, xs(a), y, xs(b), y, &c.line, stem));
        }
        if let Some(a) = a {
            dots.push(out.len());
            out.push(
                r.o.outlined(
                    k.dot(
                        xs(a),
                        y,
                        ra,
                        r.d.row_color("colors.start", i).unwrap_or(&c.start),
                        1.0,
                    ),
                    k,
                )
                .inked(Ink::Hollow),
            );
        }
        if let Some(b) = b {
            dots.push(out.len());
            out.push(r.o.outlined(
                k.dot(
                    xs(b),
                    y,
                    rb,
                    r.d.row_color("colors.end", i).unwrap_or(&c.end),
                    1.0,
                ),
                k,
            ));
        }
        for (t, ty) in tags.iter().zip(&at).filter(|(t, _)| t.row == i) {
            let Some(ty) = ty else {
                continue;
            };
            if (ty - y).abs() > 1.0 {
                let ex = if t.side == 'w' { t.x - gap } else { t.x + gap };
                marks.push(out.len());
                out.push(leader(k, t.x, y, rad, ex, *ty));
            }
            let first = out.len();
            let vi = k.value_label(out, t.x, *ty, t.s.clone(), t.side, gap, ls);
            if let Some(q) = out.get_mut(vi) {
                *q = dressed(q.clone(), &tt.l);
            }
            marks.extend(first..out.len());
        }
        if show_x {
            let xs2 = tt.x.set.size;
            let s = names.get(i).map(|s| fit(s, lw - 6.0, xs2)).unwrap_or_default();
            out.push(dressed(
                text(name_x - 6.0, y, s, xs2, &k.label, "end", 0.0),
                &tt.x,
            ));
        }
        // a dot first: it takes the keyboard focus
        dots.extend(marks);
        r.unit(i, &dots, u);
    }
    x_axis(
        out,
        k,
        &tt.lines.axis,
        &dom,
        left,
        right,
        bottom,
        w,
        &tt.y,
        &tt.lang,
        &tt.unit,
    );
    if rowed {
        let at = if below { foot + k.legend_gap() } else { PAD };
        u.legend = legend(out, k, &tt.title, &keys, at, w, &tt.g, Some(0), tt.first);
    }
    tt.yt.below(out, k, left, right, foot);
    tt.xt.beside(out, k, top, bottom);
    let start = PAD + if rowed && !below { row } else { 0.0 };
    let area = [0.0, start, w, foot - start];
    u.scroll = view.down(out, k, "categories", rh, [w, top, bottom], area);
    if side > 0.0 && tt.at == "Left" {
        for p in out.iter_mut().skip(plot) {
            p.shift_x(side);
        }
        if let Some(s) = &mut u.scroll {
            s.shift_x(side);
        }
    }
}

/// The radii of a row's start and end dots, `apart` pixels from each other: smaller where they
/// would touch; where even small ones would, the end's lies on the start's, both seen.
fn radii(rad: f64, apart: f64) -> (f64, f64) {
    let r = (apart - 2.0) / 2.0;
    if r >= rad {
        (rad, rad)
    } else if r >= LEAST_DOT.min(rad) {
        (r, r)
    } else {
        (rad, rad * 0.5)
    }
}

/// A dumbbell's value label: its row, its dot's centre, its text and its side (`w` or `e`).
struct Tag {
    row: usize,
    x: f64,
    y: f64,
    s: String,
    side: char,
}

/// A thin line from the edge of the dot at (`cx`, `cy`) of radius `rad` to a label moved away
/// from it, at (`x`, `y`).
pub(crate) fn leader(k: &Look, cx: f64, cy: f64, rad: f64, x: f64, y: f64) -> Prim {
    let (dx, dy) = (x - cx, y - cy);
    let len = (dx * dx + dy * dy).sqrt();
    let f = if len > rad { rad / len } else { 0.0 };
    line(cx + dx * f, cy + dy * f, x, y, &k.axis, 0.75)
}

/// Label positions `ys` (any order) moved apart as [`spread`] moves them, but only between
/// labels whose horizontal spans (`spans`, `(from, to)`) come within 2 px of each other.
pub fn spread_boxes(ys: &[f64], spans: &[(f64, f64)], gap: f64, hi: f64) -> Vec<f64> {
    let mut order: Vec<usize> = (0..ys.len()).collect();
    let y = |i: &usize| ys.get(*i).copied().unwrap_or(0.0);
    order.sort_by(|a, b| y(a).total_cmp(&y(b)).then(a.cmp(b)));
    let span = |i: usize| spans.get(i).copied().unwrap_or((0.0, 0.0));
    let near = |a: usize, b: usize| {
        let (p, q) = (span(a), span(b));
        p.0 < q.1 + 2.0 && q.0 < p.1 + 2.0
    };
    let mut out = ys.to_vec();
    for (p, &i) in order.iter().enumerate() {
        let mut v = out.get(i).copied().unwrap_or(0.0);
        for &j in order.iter().take(p) {
            if near(j, i) {
                v = v.max(out.get(j).copied().unwrap_or(0.0) + gap);
            }
        }
        if let Some(s) = out.get_mut(i) {
            *s = v;
        }
    }
    for (p, &i) in order.iter().enumerate().rev() {
        let mut v = out.get(i).copied().unwrap_or(0.0).min(hi);
        for &j in order.iter().skip(p + 1) {
            if near(j, i) {
                v = v.min(out.get(j).copied().unwrap_or(0.0) - gap);
            }
        }
        if let Some(s) = out.get_mut(i) {
            *s = v;
        }
    }
    out
}

/// Label positions `ys` (any order) placed by `place` (given the indices of the labels kept, it
/// returns their positions in that order), keeping only those it leaves at `lo` or below: a label
/// placed above `lo` is left out (`None`) and the others placed again, until all of them fit.
pub fn fit_inside(ys: &[f64], lo: f64, place: &dyn Fn(&[usize]) -> Vec<f64>) -> Vec<Option<f64>> {
    let mut keep: Vec<usize> = (0..ys.len()).collect();
    // each round leaves one label out at least, so it ends with every label kept placed
    for _ in 0..=ys.len() {
        let at = place(&keep);
        let fits = |p: usize| at.get(p).is_some_and(|y| *y >= lo - 1e-9);
        if (0..keep.len()).all(fits) {
            let mut out = vec![None; ys.len()];
            for (p, i) in keep.iter().enumerate() {
                if let Some(s) = out.get_mut(*i) {
                    *s = at.get(p).copied();
                }
            }
            return out;
        }
        keep = keep
            .iter()
            .enumerate()
            .filter(|(p, _)| fits(*p))
            .map(|(_, i)| *i)
            .collect();
    }
    vec![None; ys.len()]
}

/// Label positions `ys` (any order) moved apart to at least `gap` in their order from the top
/// (ties in list order), pushed down, then up where they would pass `hi`.
pub fn spread(ys: &[f64], gap: f64, hi: f64) -> Vec<f64> {
    let mut order: Vec<usize> = (0..ys.len()).collect();
    let y = |i: &usize| ys.get(*i).copied().unwrap_or(0.0);
    order.sort_by(|a, b| y(a).total_cmp(&y(b)).then(a.cmp(b)));
    let mut out = ys.to_vec();
    let mut prev = f64::NEG_INFINITY;
    for i in &order {
        if let Some(v) = out.get_mut(*i) {
            *v = v.max(prev + gap);
            prev = *v;
        }
    }
    let mut next = hi + gap;
    for i in order.iter().rev() {
        if let Some(v) = out.get_mut(*i) {
            *v = v.min(next - gap);
            next = *v;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn slope(
    r: &Rows<'_>,
    c: &Colors,
    k: &Look,
    labels: bool,
    tt: &Texts,
    w: f64,
    h: f64,
    out: &mut Vec<Prim>,
    u: &mut Units,
) {
    let ls = tt.l.set.size;
    let dom = axis_domain(&tt.axis, &r.values(), false);
    let most = dom.lo.abs().max(dom.hi.abs());
    let left_text = |i: usize| r.start_text(i, tt, most).map(|s| (r.name(i), s));
    let right_text = |i: usize| r.end_text(i, tt, most).map(|s| (r.name(i), s));
    let lw = if labels {
        let texts: Vec<String> = (0..r.n)
            .flat_map(|i| left_text(i).into_iter().chain(right_text(i)))
            .map(|(name, s)| format!("{name} {s}"))
            .collect();
        label_width(&texts, ls, (w - 2.0 * PAD) * 0.3)
    } else {
        0.0
    };
    // a row's name and value in the room of a side: the name is cut, never the value
    let beside = |(name, s): (String, String), before: bool| {
        let name = room::name(&name, ls, lw - 8.0 - est(&s, ls) - ls * 0.55);
        match (name.is_empty(), before) {
            // no room for the value either: a value cut short is another value
            (true, _) if est(&s, ls) > lw - 4.0 => String::new(),
            (true, _) => s,
            (false, true) => format!("{name} {s}"),
            (false, false) => format!("{s} {name}"),
        }
    };
    let show_g = tt.g.shown(true);
    let x0 = PAD + lw.max(4.0);
    let x1 = w - PAD - lw.max(4.0);
    let top = PAD
        + 24.0
        + if show_g {
            (tt.g.set.size - k.name).max(0.0)
        } else {
            0.0
        };
    let bottom = h - PAD - 6.0;
    if x1 - x0 < 8.0 || bottom - top < 8.0 {
        return;
    }
    k.push_card(out, w, h);
    let ys = |v: f64| scale(&dom, bottom, top, v);
    // each side's labels moved apart so they do not overlap
    let mut at: [Vec<Option<f64>>; 2] = [vec![None; r.n], vec![None; r.n]];
    for (side, slots) in at.iter_mut().enumerate() {
        let (mut want, mut which) = (Vec::new(), Vec::new());
        for i in 0..r.n {
            let v = if side == 0 { r.start(i) } else { r.end(i) };
            if let Some(v) = v.filter(|_| labels) {
                want.push(ys(v));
                which.push(i);
            }
        }
        // those that cannot fit below the axes' top are left out
        let got = fit_inside(&want, top, &|keep: &[usize]| {
            let sub: Vec<f64> = keep
                .iter()
                .map(|i| want.get(*i).copied().unwrap_or(0.0))
                .collect();
            spread(&sub, ls + 1.0, bottom)
        });
        for (i, y) in which.into_iter().zip(got) {
            if let Some(s) = slots.get_mut(i) {
                *s = y;
            }
        }
    }
    for (x, role, def) in [(x0, "start", "Start"), (x1, "end", "End")] {
        let gs = tt.g.set.size;
        let name = room::name(&clip_to(&r.field(role, def), 30), gs, w / 2.0 - 4.0);
        if show_g {
            // each on its own half
            let (half, mid) = (est(&name, gs) / 2.0, w / 2.0);
            let cx = if role == "start" {
                x.min(mid - 2.0 - half)
            } else {
                x.max(mid + 2.0 + half)
            };
            let cx = inside(cx, &name, gs, w);
            let cy = PAD + 7.0 + (gs - k.name).max(0.0) / 2.0;
            out.push(dressed(text(cx, cy, name, gs, &k.text, "middle", 0.0), &tt.g));
        }
        out.push(line(x, top, x, bottom, &tt.lines.axis, 1.0));
    }
    let dot_r = if k.minimal() {
        4.0
    } else if k.staged() {
        7.0
    } else {
        4.5
    };
    for i in 0..r.n {
        let (a, b) = (r.start(i), r.end(i));
        let (mut dots, mut marks) = (Vec::new(), Vec::new());
        if let (Some(a), Some(b)) = (a, b) {
            marks.push(out.len());
            out.push(join(k, x0, ys(a), x1, ys(b), &c.line, k.line_width()));
        }
        if let Some(a) = a {
            dots.push(out.len());
            out.push(
                r.o.outlined(
                    k.dot(
                        x0,
                        ys(a),
                        dot_r,
                        r.d.row_color("colors.start", i).unwrap_or(&c.start),
                        1.0,
                    ),
                    k,
                )
                .inked(Ink::Hollow),
            );
            if let Some(s) = left_text(i).filter(|_| labels)
                && let Some(y) = at[0].get(i).copied().flatten()
            {
                let s = beside(s, true);
                if (y - ys(a)).abs() > 1.0 && !s.is_empty() {
                    marks.push(out.len());
                    out.push(leader(k, x0, ys(a), dot_r, x0 - 8.0, y));
                }
                if !s.is_empty() {
                    marks.push(out.len());
                    out.push(dressed(text(x0 - 8.0, y, s, ls, &k.label, "end", 0.0), &tt.l));
                }
            }
        }
        if let Some(b) = b {
            dots.push(out.len());
            out.push(r.o.outlined(
                k.dot(
                    x1,
                    ys(b),
                    dot_r,
                    r.d.row_color("colors.end", i).unwrap_or(&c.end),
                    1.0,
                ),
                k,
            ));
            if let Some(s) = right_text(i).filter(|_| labels)
                && let Some(y) = at[1].get(i).copied().flatten()
            {
                let s = beside(s, false);
                if (y - ys(b)).abs() > 1.0 && !s.is_empty() {
                    marks.push(out.len());
                    out.push(leader(k, x1, ys(b), dot_r, x1 + 8.0, y));
                }
                if !s.is_empty() {
                    marks.push(out.len());
                    out.push(dressed(text(x1 + 8.0, y, s, ls, &k.label, "start", 0.0), &tt.l));
                }
            }
        }
        dots.extend(marks);
        r.unit(i, &dots, u);
    }
}

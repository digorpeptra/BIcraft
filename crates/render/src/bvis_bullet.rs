//! The BIcraft Bullet chart (docs/formats/bicraft-visuals.md "Bullet chart"): one horizontal
//! (or vertical) bullet per category: qualitative bands in one translucent colour, lighter band by
//! band, the value as a bar and the target as a tick, on one scale shared by every row. The same layout is in
//! `crates/engine/src/bvis/bullet.ts`.

use super::{
    Axis, Data, FormatUnit, Lines, Opts, PAD, Title, Units, axis_domain, fit, gutter_extra, label_width,
    lang_in, names_of, plot_back, room_for, row_extra, scale, text_at, unit_of_roles, value_text, x_axis,
    x_grid, y_grid, y_labels,
};
use crate::inks::Ink;
use crate::item_scroll::{Reader, SIDE, View};
use crate::look::Look;
use crate::spec::{Prim, TextOpts, dressed, est, fmt_auto, line, local_num, r2, text};

/// The text settings: the value labels, the category names (`x`), the value scale (`y`), and
/// what the labels' numbers need (the language, the scale's largest magnitude).
struct Texts {
    l: TextOpts,
    x: TextOpts,
    y: TextOpts,
    lang: String,
    most: f64,
    earlier: bool,
    /// The unit of the values, a percent sign on a percent scale (`percent`).
    unit: FormatUnit,
    percent: bool,
}

impl Texts {
    /// Row `i`'s value `v` (on the drawn scale), with its own format string off a percent scale.
    fn value(&self, d: &Data, i: usize, v: f64) -> String {
        let plain = || local_num(&fmt_auto(v), &self.lang);
        let whole = if self.percent {
            self.unit.wrap(&plain())
        } else {
            let own = d.col("value", 0).and_then(|c| c.own_text(i, v, &self.lang));
            // (an earlier version left the measure's format out)
            own.unwrap_or_else(|| match self.earlier {
                true => plain(),
                false => value_text(d, &["value"], v, &self.lang),
            })
        };
        self.unit.label(&self.l, v, self.most, &self.lang, whole)
    }
}

/// How the bullets are drawn: the value and target colours, the bands' colour and opacity (of
/// the lowest band), the value bar's and the target tick's share of the track, the tick's width,
/// the scale's factor (100 on a percent scale) and whether the value axis is shown.
struct Style {
    vcolor: String,
    tcolor: String,
    bcolor: String,
    bopacity: f64,
    thick: f64,
    tlen: f64,
    twidth: f64,
    m: f64,
    show_y: bool,
    axis: Axis,
    lines: Lines,
    /// The axis titles: the categories' name along the bullets' names, the value's along the scale.
    ct: Title,
    vt: Title,
}

impl Style {
    /// Row `i`'s value bar colour: a conditional format's, else the format pane's.
    fn value_color<'a>(&'a self, d: &'a Data, i: usize) -> &'a str {
        d.row_color("colors.value", i).unwrap_or(&self.vcolor)
    }

    /// Row `i`'s number of the first field of `role`, on the drawn scale.
    fn num(&self, d: &Data, role: &str, i: usize) -> Option<f64> {
        d.col(role, 0).and_then(|c| c.num(i)).map(|v| v * self.m)
    }
}

/// Most bullets in view, and the least pixels each one takes: the others scroll.
pub const MAX_ROWS: usize = 100;
pub const LEAST: f64 = 3.0;
/// Most band fields.
pub const MAX_BANDS: usize = 4;
/// What is said of the bullets out of view, and of those in view where the reader scrolls (as the
/// dumbbell and the box plot do).
pub(crate) const LEFT: &str = "Categories not drawn: {0}";
pub(crate) const SEEN: &str = "Categories {0}–{1} of {2}";
/// Which side of band `j` of `n` stays square, from the low end to the high end (`first` and
/// `last`: the sides facing the next band): the outer ends of the track are rounded.
fn band_side(j: usize, n: usize, first: &'static str, last: &'static str) -> &'static str {
    match (j == 0, j + 1 == n) {
        (true, true) => "",
        (true, false) => first,
        (false, true) => last,
        (false, false) => "x",
    }
}

/// Band `j` of `n`: the lowest band the most opaque (`a`), each next one lighter.
fn shaded(mut p: Prim, a: f64, j: usize, n: usize) -> Prim {
    if let Prim::Rect { opacity, .. } = &mut p {
        *opacity = r2(a * (n - j) as f64 / n as f64);
    }
    p
}

/// Whether every target is 1 (at least one): the values are ratios to their target, read as
/// percentages.
fn normalised(d: &Data, n: usize) -> bool {
    let t: Vec<f64> = (0..n)
        .filter_map(|i| d.col("target", 0).and_then(|c| c.num(i)))
        .collect();
    !t.is_empty() && t.iter().all(|t| (t - 1.0).abs() <= 1e-9)
}

/// The target tick's width.
fn target_width(k: &Look) -> f64 {
    k.target_width()
}

/// Row `i`'s band thresholds, ascending: the `bands` fields, else the format pane's percentages
/// of the target.
fn thresholds(d: &Data, i: usize, pct: &[f64; 3], m: f64) -> Vec<f64> {
    let mut t: Vec<f64> = if d.count("bands") > 0 {
        (0..MAX_BANDS)
            .filter_map(|k| d.col("bands", k).and_then(|c| c.num(i)))
            .collect()
    } else {
        match d.col("target", 0).and_then(|c| c.num(i)) {
            Some(target) => pct
                .iter()
                .filter(|p| **p > 0.0)
                .map(|p| target * p / 100.0)
                .collect(),
            None => Vec::new(),
        }
    };
    t.sort_by(f64::total_cmp);
    t.into_iter().map(|x| x * m).collect()
}

/// Row `i`'s value bar (`bar` draws a value's): highlighted, the full value dimmed and its
/// highlighted part over it (docs/formats/bicraft-visuals.md "Highlights").
fn value_bar(
    d: &Data,
    i: usize,
    v: f64,
    bar: &dyn Fn(f64) -> Prim,
    out: &mut Vec<Prim>,
    marks: &mut Vec<usize>,
) {
    marks.push(out.len());
    if !d.highlighted() {
        out.push(bar(v));
        return;
    }
    // (in high contrast the whole is an outline, its highlighted part filled)
    out.push(crate::look::dim(bar(v)).inked(Ink::Empty));
    if let Some(p) = crate::look::part(v, d.col("value", 0).and_then(|c| c.hl(i))) {
        marks.push(out.len());
        out.push(bar(p));
    }
}

/// The vertical bullets: one column per row, the scale on the left, the category names below.
#[allow(clippy::too_many_arguments)]
fn columns(
    d: &Data,
    o: Opts<'_>,
    pct: &[f64; 3],
    dom: &crate::spec::Domain,
    names: &[String],
    n: usize,
    has_cat: bool,
    st: &Style,
    labels: bool,
    tt: &Texts,
    lk: &Look,
    w: f64,
    h: f64,
    out: &mut Vec<Prim>,
    u: &mut Units,
) {
    let xsz = tt.x.set.size;
    let left = PAD
        + st.vt.h
        + if st.show_y {
            36.0 + gutter_extra(lk, &tt.y, dom, &tt.lang, &tt.unit)
        } else {
            0.0
        };
    let right = w - PAD;
    let top = PAD + 6.0;
    let bottom = h
        - PAD
        - if has_cat {
            18.0 + (xsz - lk.tick).max(0.0)
        } else {
            0.0
        }
        - st.ct.h;
    if right - left < 8.0 || bottom - top < 8.0 {
        return;
    }
    let n = n.min(((right - left) / LEAST).floor() as usize);
    let cw = (right - left) / n as f64;
    let view = View::new(Reader::of(o.0), names.len(), n, 1);
    view.count_in(&mut u.cuts, LEFT, SEEN);
    let bw = (cw * 0.7).min(32.0);
    lk.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &st.lines, left, right, top, bottom);
    if st.axis.gridlines {
        y_grid(out, &st.lines, dom, left, right, top, bottom);
    }
    let ys = |v: f64| scale(dom, bottom, top, v);
    let zero = ys(0.0_f64.clamp(dom.lo, dom.hi));
    let shown = || names.iter().enumerate().skip(view.first).take(n);
    let mut row = crate::room::Names::new(shown().map(|(_, s)| s.as_str()), xsz, cw, w);
    for (i, name) in shown() {
        let x0 = left + cw * (i - view.first) as f64 + (cw - bw) / 2.0;
        let mid = x0 + bw / 2.0;
        let th: Vec<f64> = thresholds(d, i, pct, st.m)
            .into_iter()
            .map(|t| t.clamp(dom.lo, dom.hi))
            .collect();
        let end = st
            .num(d, "maximum", i)
            .map_or(dom.hi, |m| m.clamp(dom.lo, dom.hi));
        let k = th.len() + 1;
        let mut from = dom.lo;
        let (mut bands, mut marks) = (Vec::new(), Vec::new());
        for (j, edge) in th.iter().copied().chain(std::iter::once(end)).enumerate() {
            let (a, b) = (ys(from), ys(edge.max(from)));
            if a > b {
                bands.push(out.len());
                out.push(shaded(
                    lk.band(x0, b, bw, a - b, &st.bcolor, band_side(j, k, "t", "b")),
                    st.bopacity,
                    j,
                    k,
                ));
            }
            from = edge.max(from);
        }
        let v = st.num(d, "value", i);
        if let Some(v) = v {
            let y = ys(v);
            let sq = if v >= 0.0 { "b" } else { "t" };
            let vc = st.value_color(d, i);
            let bar = |v: f64| {
                let y = ys(v);
                let b = lk.bar(
                    x0 + bw * (1.0 - st.thick) / 2.0,
                    y.min(zero),
                    bw * st.thick,
                    (y - zero).abs(),
                    vc,
                    sq,
                );
                o.outlined(b, lk)
            };
            value_bar(d, i, v, &bar, out, &mut marks);
            if labels {
                let side = if v >= 0.0 { 'n' } else { 's' };
                let first = out.len();
                let s = tt.value(d, i, v);
                let high = tt.l.set.size + 4.0;
                // past the target's tick when it would cross the label
                let at = st.num(d, "target", i).map(|t| ys(t.clamp(dom.lo, dom.hi)));
                let at = at.filter(|t| {
                    if side == 'n' {
                        *t < y && *t > y - high
                    } else {
                        *t > y && *t < y + high
                    }
                });
                let foot = at.unwrap_or(y) + 7.0 + tt.l.set.size / 2.0;
                if est(&s, tt.l.set.size) <= cw && (side == 'n' || foot <= bottom + 3.0) {
                    let vi = lk.value_label(out, mid, at.unwrap_or(y), s, side, 7.0, tt.l.set.size);
                    if let Some(q) = out.get_mut(vi) {
                        *q = dressed(q.clone(), &tt.l);
                    }
                }
                marks.extend(first..out.len());
            }
        }
        let t = st.num(d, "target", i);
        if let Some(t) = t {
            let y = ys(t.clamp(dom.lo, dom.hi));
            marks.push(out.len());
            out.push(line(
                x0 + bw * (1.0 - st.tlen) / 2.0,
                y,
                x0 + bw * (1.0 + st.tlen) / 2.0,
                y,
                &st.tcolor,
                st.twidth,
            ));
        }
        if let Some((x, s)) = row.at(i, mid, name).filter(|_| has_cat) {
            out.push(dressed(
                text(
                    x,
                    bottom + 9.0 + (xsz - lk.tick) / 2.0,
                    s,
                    xsz,
                    &lk.label,
                    "middle",
                    0.0,
                ),
                &tt.x,
            ));
        }
        marks.extend(bands);
        u.unit(
            vec![i],
            vec![v.map_or(f64::NAN, |v| v / st.m), t.map_or(f64::NAN, |t| t / st.m)],
            &marks,
        );
    }
    y_labels(out, lk, dom, left - 4.0, top, bottom, &tt.y, &tt.lang, &tt.unit);
    out.push(line(left, bottom, right, bottom, &st.lines.axis, 1.0));
    st.vt.beside(out, lk, top, bottom);
    st.ct.below(out, lk, left, right, h - PAD);
    let area = [0.0, 0.0, w, h];
    u.scroll = view.across(out, lk, "categories", cw, [left, right, h], area);
}

/// Where a version of the visual before 2.0.0.0 writes a value `wide` pixels wide: at the end `x` of
/// its bar, past the `target`'s tick when that would cross it; `None` where it would leave `ends`.
/// Its place, its side and its gap.
fn beside_bar(
    over: bool,
    x: f64,
    target: Option<f64>,
    wide: f64,
    ends: (f64, f64),
) -> Option<(f64, char, f64)> {
    let crossed = |t: &f64| {
        if over {
            *t > x && *t < x + wide + 5.0
        } else {
            *t < x && *t > x - wide - 5.0
        }
    };
    let at = target.filter(crossed).unwrap_or(x);
    if over {
        (at + 4.0 + wide <= ends.1).then_some((at, 'e', 4.0))
    } else {
        (at - 4.0 - wide >= ends.0).then_some((at, 'w', 4.0))
    }
}

/// Lays the bullets out; `u` gets one unit per row (stats: value, target, as the data has them).
pub(crate) fn layout(d: &Data, o: Opts<'_>, w: f64, h: f64, out: &mut Vec<Prim>, u: &mut Units) {
    let pct = [
        o.num("bands", "first", 60.0, 0.0, 1000.0),
        o.num("bands", "second", 80.0, 0.0, 1000.0),
        o.num("bands", "third", 100.0, 0.0, 1000.0),
    ];
    let lk = o.look();
    let vcolor = o.color("colors", "value", &lk.color(0));
    let tcolor = o.color("colors", "target", &lk.label);
    // the bands: one colour (the value's by default), translucent, lighter band by band
    let bcolor = o.color(
        "bands",
        "color",
        &if lk.staged() { lk.color(1) } else { vcolor.clone() },
    );
    let tl = text_at(o.0, "labels", lk.value, &lk.label);
    let labels = tl.shown(o.flag("labels", "show", false));
    let vertical = o.flag("style", "vertical", false);
    // the category names are the X axis's text, the value scale the Y axis's (whatever the
    // orientation)
    let tx = text_at(o.0, "x", if vertical { lk.tick } else { lk.name }, &lk.label);
    let ty = text_at(o.0, "y", lk.tick, &lk.text);
    let all = d.rows();
    let has = |r: &str| (0..all).any(|i| d.col(r, 0).is_some_and(|c| c.num(i).is_some()));
    if !has("value") && !has("target") {
        u.cuts.nothing(false);
        return;
    }
    // ratios to a target of 1 are drawn and read as percentages
    let m = if normalised(d, all) { 100.0 } else { 1.0 };
    let st = Style {
        vcolor,
        tcolor,
        bcolor,
        bopacity: o.num("bands", "opacity", 30.0, 0.0, 100.0) / 100.0,
        // the value bar's and the target tick's share of the track's thickness
        thick: o.num("bar", "thickness", 100.0 / 3.0, 5.0, 100.0) / 100.0,
        tlen: o.num("target", "length", 70.0, 10.0, 100.0) / 100.0,
        twidth: o.num("target", "width", target_width(&lk), 1.0, 12.0),
        m,
        // a hidden value axis takes no room
        show_y: ty.shown(true),
        // no gridlines unless the axis card turns them on: the bands carry the scale
        axis: o.axis(false),
        lines: o.lines(&lk),
        ct: o
            .title("xTitle", "x", &lk, names_of(d, &["category"]), false)
            .within(h),
        vt: o
            .title("yTitle", "y", &lk, names_of(d, &["value"]), false)
            .within(h),
    };
    let cat = d.col("category", 0);
    let show_x = cat.is_some() && tx.shown(true);
    let xsz = tx.set.size;
    // the rows that have the room to be read; the others scroll, or are counted
    let (along, least) = if vertical {
        let side = if st.show_y { 36.0 } else { 0.0 };
        (w - 2.0 * PAD - st.vt.h - side, if show_x { 14.0 } else { LEAST })
    } else {
        let foot = if st.show_y {
            18.0 + row_extra(&lk, &ty)
        } else {
            0.0
        };
        (
            h - 2.0 * PAD - foot - st.vt.h,
            if show_x { xsz * 0.9 } else { LEAST },
        )
    };
    let n = all.min(MAX_ROWS).min(room_for(along, least));
    let val = |i: usize| st.num(d, "value", i);
    let tgt = |i: usize| st.num(d, "target", i);
    let max = |i: usize| st.num(d, "maximum", i);
    // one scale, one column of names and one room for the labels for every row, in view or not
    let mut vals = Vec::new();
    for i in 0..all {
        vals.extend(val(i));
        vals.extend(tgt(i));
        vals.extend(max(i));
        vals.extend(thresholds(d, i, &pct, m));
    }
    let dom = axis_domain(&st.axis, &vals, true);
    let tt = Texts {
        l: tl,
        x: tx,
        y: ty,
        lang: lang_in(d).to_string(),
        most: dom.lo.abs().max(dom.hi.abs()),
        earlier: lk.earlier,
        percent: m == 100.0,
        unit: if m == 100.0 {
            let sign = crate::visual_words::culture_of(lang_in(d)).display.percent.suffix;
            FormatUnit::after(sign.to_string())
        } else {
            unit_of_roles(d, &lk, &["value"], lang_in(d))
        },
    };
    let names: Vec<String> = (0..all)
        .map(|i| {
            cat.map(|c| crate::look::clip_to(&c.label(i), 24))
                .unwrap_or_default()
        })
        .collect();
    if vertical {
        columns(
            d, o, &pct, &dom, &names, n, show_x, &st, labels, &tt, &lk, w, h, out, u,
        );
        return;
    }
    let lw = if show_x {
        label_width(&names, xsz, (w - 2.0 * PAD) * 0.4)
    } else {
        0.0
    };
    // the values in a column of their own, past the bands
    let pill = if lk.pills { 10.0 } else { 0.0 };
    let figure = |i: usize| val(i).map(|v| tt.value(d, i, v)).filter(|_| labels);
    let wide = (0..all).filter_map(figure).map(|s| est(&s, tt.l.set.size));
    let column = wide.fold(0.0, f64::max);
    let after = if column > 0.0 { column + pill + 8.0 } else { 0.0 };
    // (an earlier version of the visual: beside their bars, on both sides, at most a quarter of the
    // width)
    let (before, after) = if lk.earlier {
        let beside = |over: bool| {
            let rows = (0..all).filter(|i| labels && val(*i).is_some_and(|v| (v >= 0.0) == over));
            let wide = rows
                .filter_map(figure)
                .map(|s| est(&s, tt.l.set.size) + pill + 8.0);
            wide.fold(0.0, |a: f64, b| a.max(b.min(w * 0.25)))
        };
        (beside(false), beside(true))
    } else {
        (0.0, after)
    };
    let top = PAD;
    let bottom = h
        - PAD
        - if st.show_y {
            18.0 + row_extra(&lk, &tt.y)
        } else {
            0.0
        }
        - st.vt.h;
    let n = n.min(((bottom - top) / LEAST).floor() as usize);
    let view = View::new(Reader::of(o.0), all, n, 1);
    // the bar's room, at the right
    let edge = if view.bar { w - SIDE } else { w };
    let name_x = PAD + st.ct.h + lw;
    // the bars come before their labels where there is no room for both
    let labels = labels && edge - PAD - after - name_x - before >= crate::room::SCALE;
    let (before, after) = if labels { (before, after) } else { (0.0, 0.0) };
    let left = name_x + before;
    let right = edge - PAD - after;
    if right - left < 8.0 || bottom - top < 8.0 {
        return;
    }
    let rh = (bottom - top) / n as f64;
    view.count_in(&mut u.cuts, LEFT, SEEN);
    let bh = (rh * 0.7).min(32.0);
    lk.push_card(out, w, h);
    u.chart = Some([left, top, right - left, bottom - top]);
    plot_back(out, &st.lines, left, right, top, bottom);
    if st.axis.gridlines {
        x_grid(out, &st.lines, &dom, left, right, top, bottom);
    }
    let xs = |v: f64| scale(&dom, left, right, v);
    let zero = xs(0.0_f64.clamp(dom.lo, dom.hi));
    for i in view.range() {
        let y0 = top + rh * (i - view.first) as f64 + (rh - bh) / 2.0;
        let mid = y0 + bh / 2.0;
        let th: Vec<f64> = thresholds(d, i, &pct, m)
            .into_iter()
            .map(|t| t.clamp(dom.lo, dom.hi))
            .collect();
        let end = max(i).map_or(dom.hi, |m| m.clamp(dom.lo, dom.hi));
        let k = th.len() + 1;
        let mut from = dom.lo;
        let (mut bands, mut marks) = (Vec::new(), Vec::new());
        for (j, edge) in th.iter().copied().chain(std::iter::once(end)).enumerate() {
            let a = xs(from);
            let b = xs(edge.max(from));
            if b > a {
                bands.push(out.len());
                out.push(shaded(
                    lk.band(a, y0, b - a, bh, &st.bcolor, band_side(j, k, "r", "l")),
                    st.bopacity,
                    j,
                    k,
                ));
            }
            from = edge.max(from);
        }
        if let Some(v) = val(i) {
            let sq = if v >= 0.0 { "l" } else { "r" };
            let vc = st.value_color(d, i);
            let bar = |v: f64| {
                let x = xs(v);
                let b = lk.bar(
                    x.min(zero),
                    y0 + bh * (1.0 - st.thick) / 2.0,
                    (x - zero).abs(),
                    bh * st.thick,
                    vc,
                    sq,
                );
                o.outlined(b, &lk)
            };
            value_bar(d, i, v, &bar, out, &mut marks);
            if labels {
                let (first, s) = (out.len(), tt.value(d, i, v));
                let place = if lk.earlier {
                    let target = tgt(i).map(|t| xs(t.clamp(dom.lo, dom.hi)));
                    let ends = (name_x - 4.0, if view.bar { edge - PAD } else { w });
                    beside_bar(v >= 0.0, xs(v), target, est(&s, tt.l.set.size) + pill, ends)
                } else {
                    Some((edge - PAD, 'w', 0.0))
                };
                if let Some((x, side, gap)) = place {
                    let vi = lk.value_label(out, x, mid, s, side, gap, tt.l.set.size);
                    if let Some(q) = out.get_mut(vi) {
                        *q = dressed(q.clone(), &tt.l);
                    }
                }
                marks.extend(first..out.len());
            }
        }
        if let Some(t) = tgt(i) {
            let x = xs(t.clamp(dom.lo, dom.hi));
            marks.push(out.len());
            out.push(line(
                x,
                y0 + bh * (1.0 - st.tlen) / 2.0,
                x,
                y0 + bh * (1.0 + st.tlen) / 2.0,
                &st.tcolor,
                st.twidth,
            ));
        }
        if let Some(name) = names.get(i).filter(|_| show_x) {
            out.push(dressed(
                text(
                    name_x - 6.0,
                    mid,
                    fit(name, lw - 6.0, xsz),
                    xsz,
                    &lk.label,
                    "end",
                    0.0,
                ),
                &tt.x,
            ));
        }
        marks.extend(bands);
        u.unit(
            vec![i],
            vec![
                val(i).map_or(f64::NAN, |v| v / m),
                tgt(i).map_or(f64::NAN, |t| t / m),
            ],
            &marks,
        );
    }
    if st.show_y {
        let ink = &st.lines.axis;
        x_axis(
            out, &lk, ink, &dom, left, right, bottom, w, &tt.y, &tt.lang, &tt.unit,
        );
    }
    st.vt.below(out, &lk, left, right, h - PAD);
    st.ct.beside(out, &lk, top, bottom);
    let area = [0.0, 0.0, w, h];
    u.scroll = view.down(out, &lk, "categories", rh, [w, top, bottom], area);
}

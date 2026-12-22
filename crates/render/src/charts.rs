//! Charts: bar/column (clustered, stacked, 100 %), line/area (stacked, 100 %), combo, pie/donut,
//! gauge, KPI, funnel, waterfall, treemap, scatter. Ported from the live viewer's SVG drawing
//! (`crates/view/src/page.html`), drawn straight onto the canvas.

use serde_json::Value;

use crate::canvas::{Anchor, Base, Canvas, Dash, Rgb, Text, poly};
use crate::data::{BAD, ChartData, Ctx, Dataset, Fmt, Rc, Series, chart_data, clampf, fin, key_of, nk, sk};
use crate::fmt::{ColFmt, fmt_cell, fmt_val};
use crate::fonts::Font;
use crate::hits;
use crate::timeaxis::TimeAxis;

/// A data label with the report's label display units and precision (`format.labels`).
pub(crate) fn lbl(x: f64, col: Option<&ColFmt>, f: &Fmt, ctx: &Ctx<'_>) -> String {
    let l = crate::data::get(&f.raw, "labels");
    crate::fmt::fmt_label(
        x,
        col,
        &ctx.loc,
        fin(crate::data::get(l, "display_units")),
        fin(crate::data::get(l, "precision")).map(|p| p.clamp(0.0, 10.0) as usize),
    )
}

/// A box in the canvas (the visual body).
#[derive(Debug, Clone, Copy)]
pub struct Bx {
    pub w: f32,
    pub h: f32,
}

/// The room an inside label of a column leaves to the column's edges, both sides together:
/// Desktop 2.160.1151.0 cut labels of 29 px in 33 px columns and of 21 px in 27 px ones, so the
/// margin is over 6.4 px, and drew 13 px labels whole in 20.2 px stacked columns, so it is at
/// most 7.2 px (docs/formats/chart-labels.md).
const INSIDE_MARGIN: f32 = 7.0;
/// The least thickness of a clustered bar that gets an inside label: Power BI Desktop
/// 2.160.1151.0 left out the inside labels of bars 9 to 12 px thick and drew those of 12.7 px
/// or more, at label sizes from 6 to 12 pt (docs/formats/chart-labels.md).
const MIN_INSIDE_BAR: f32 = 12.3;

/// The size of a 100 % stacked chart's data labels in Desktop 2.160.1151.0, whatever is set.
const PCT_LABEL_PX: f32 = 10.8;

/// The gap between two segments of a stacked column or bar under a Fluent 2 base theme, in the
/// visual's background colour: Power BI Desktop 2.161.732.0 drew 1 px of white between them
/// (docs/render.md, "Desktop capture of the render test report").
const STACK_GAP: f32 = 1.0;

/// The gap between stacked segments in this look ([`STACK_GAP`] under Fluent 2, else none).
fn stack_gap(ctx: &Ctx<'_>) -> f32 {
    if fluent2_bars(ctx) { STACK_GAP } else { 0.0 }
}

/// Bars take Fluent 2's measured widths in this look: a Fluent 2 base theme, not the classic look.
pub(crate) fn fluent2_bars(ctx: &Ctx<'_>) -> bool {
    ctx.fluent2 && !ctx.classic
}

/// The gap between two clustered bars of a category, in bar widths, under Fluent 2: Power BI
/// Desktop 2.161.732.0 drew two and three series 2.3 and 0.95 px apart for bars 21.1 and 9.1 px
/// wide (docs/render.md "Bar width and category gap").
const CLUSTER_GAP: f32 = 0.1;

/// One bar's width and the distance from one bar to the next when `m` series share a category's
/// `group` width: edge to edge in the classic look, parted by [`CLUSTER_GAP`] under Fluent 2.
fn cluster(group: f32, m: usize, ctx: &Ctx<'_>) -> (f32, f32) {
    let m = m.max(1) as f32;
    if fluent2_bars(ctx) {
        let bw = group / (m + CLUSTER_GAP * (m - 1.0));
        (bw, bw * (1.0 + CLUSTER_GAP))
    } else {
        (group / m, group / m)
    }
}

pub fn font(ctx: &Ctx<'_>, px: f32) -> Font {
    Font::new(&ctx.font, px)
}
pub fn tw(ctx: &Ctx<'_>, s: &str, px: f32) -> f32 {
    ctx.fonts.measure(&font(ctx, px), s)
}
pub fn fit(ctx: &Ctx<'_>, s: &str, w: f32, px: f32) -> String {
    ctx.fonts.fit(&font(ctx, px), s, w.max(0.0))
}

/// A text label in the chart font.
#[allow(clippy::too_many_arguments)]
pub fn tx(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    x: f32,
    y: f32,
    s: &str,
    px: f32,
    color: Rgb,
    anchor: Anchor,
) -> f32 {
    cv.text(
        ctx.fonts,
        &Text::new(s, font(ctx, px), color)
            .anchor(anchor)
            .base(Base::Central),
        x,
        y,
    )
}
pub(crate) fn tx_w(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    x: f32,
    y: f32,
    s: &str,
    px: f32,
    color: Rgb,
    anchor: Anchor,
    weight: u16,
) {
    cv.text(
        ctx.fonts,
        &Text::new(s, font(ctx, px).weight(weight), color)
            .anchor(anchor)
            .base(Base::Central),
        x,
        y,
    );
}
pub(crate) fn tx_rot(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    x: f32,
    y: f32,
    s: &str,
    px: f32,
    color: Rgb,
    anchor: Anchor,
    rot: f32,
) {
    cv.text(
        ctx.fonts,
        &Text::new(s, font(ctx, px), color)
            .anchor(anchor)
            .base(Base::Central)
            .rotate(rot),
        x,
        y,
    );
}

/// Gridlines: solid 1 px lines (Desktop 2.158).
pub(crate) const GRID_DASH: Dash = None;

/// An axis' gridlines: the report's colour, width and style, else the look's.
pub(crate) fn grid_of(a: &crate::data::Axis, ctx: &Ctx<'_>) -> (Rgb, f32, Dash) {
    let w = a.grid_width.unwrap_or(1.0);
    let dash = match a.grid_style.as_str() {
        "dashed" => Some((w * 4.0, w * 3.0)),
        "dotted" => Some((w, w * 2.0)),
        _ => GRID_DASH,
    };
    (a.grid_color.unwrap_or(ctx.grid), w, dash)
}

// --- axes and scales -------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Ticks {
    pub lo: f64,
    pub hi: f64,
    pub step: f64,
    pub ticks: Vec<f64>,
    pub base: f64,
    pub log: Option<(f64, f64)>,
}

impl Ticks {
    /// A value's position on the axis, 0..1.
    pub fn f(&self, x: f64) -> f32 {
        if let Some((a, b)) = self.log {
            return if x > 0.0 {
                (((x.log10() - a) / (b - a)).clamp(0.0, 1.0)) as f32
            } else {
                0.0
            };
        }
        let span = if self.hi - self.lo == 0.0 {
            1.0
        } else {
            self.hi - self.lo
        };
        ((x.clamp(self.lo.min(self.hi), self.hi.max(self.lo)) - self.lo) / span) as f32
    }
}

pub fn nice_ticks(lo: f64, hi: f64, n: usize) -> Ticks {
    let (mut lo, mut hi) = if lo.is_finite() && hi.is_finite() {
        (lo, hi)
    } else {
        (0.0, 1.0)
    };
    if hi < lo {
        std::mem::swap(&mut lo, &mut hi);
    }
    if hi == lo {
        if hi == 0.0 {
            hi = 1.0;
        } else if hi > 0.0 {
            lo = 0.0;
        } else {
            hi = 0.0;
        }
    }
    let raw = (hi - lo) / n.max(1) as f64;
    let p = 10f64.powf(raw.log10().floor());
    let m = raw / p;
    let step = (if m <= 1.0 {
        1.0
    } else if m <= 2.0 {
        2.0
    } else if m <= 2.5 {
        2.5
    } else if m <= 5.0 {
        5.0
    } else {
        10.0
    }) * p;
    let step = if step.is_finite() && step > 0.0 { step } else { 1.0 };
    let a = (lo / step + 1e-9).floor() * step;
    let b = (hi / step - 1e-9).ceil() * step;
    let mut ticks = Vec::new();
    for i in 0..=60 {
        let t = a + i as f64 * step;
        if t > b + step * 1e-6 {
            break;
        }
        ticks.push(if t.abs() < step * 1e-9 { 0.0 } else { t });
    }
    Ticks {
        lo: a,
        hi: if b > a { b } else { a + step },
        step,
        ticks,
        base: 0.0,
        log: None,
    }
}

/// Nice ticks, the axis' explicit min/max, log scale.
pub fn value_scale(lo: f64, hi: f64, n: usize, ax: Option<&crate::data::Axis>) -> Ticks {
    if let Some(ax) = ax
        && ax.log
        && hi > 0.0
    {
        // the ends: the axis' own start and end when set (Power BI Desktop 2.161.732.0 ended an
        // axis from 1,000 to 30,000 at 30,000, its ticks the powers of ten inside), else the
        // powers of ten round the data
        let pos = if lo > 0.0 { lo } else { hi / 1000.0 };
        let mut a = ax
            .min
            .filter(|m| *m > 0.0)
            .map_or_else(|| pos.log10().floor(), f64::log10);
        let mut b = ax
            .max
            .filter(|m| *m > 0.0)
            .map_or_else(|| hi.log10().ceil(), f64::log10);
        if !a.is_finite() || !b.is_finite() {
            a = 0.0;
            b = 1.0;
        }
        if b <= a {
            b = a + 1.0;
        }
        if b - a > 30.0 {
            a = b - 30.0;
        }
        let (e0, e1) = ((a - 1e-9).ceil(), (b + 1e-9).floor());
        let ticks: Vec<f64> = (0..=((e1 - e0).max(0.0) as usize))
            .map(|e| 10f64.powf(e0 + e as f64))
            .filter(|t| t.log10() <= b + 1e-9)
            .collect();
        let first = 10f64.powf(a);
        return Ticks {
            lo: first,
            hi: 10f64.powf(b),
            step: 0.0,
            ticks,
            base: first,
            log: Some((a, b)),
        };
    }
    let mut tk = nice_ticks(lo, hi, n);
    if let Some(ax) = ax
        && (ax.min.is_some() || ax.max.is_some())
    {
        let a = ax.min.unwrap_or(tk.lo);
        let b = ax.max.unwrap_or(tk.hi);
        if b > a {
            let t2 = nice_ticks(a, b, n);
            let eps = t2.step * 1e-6;
            tk = Ticks {
                lo: a,
                hi: b,
                step: t2.step,
                ticks: t2
                    .ticks
                    .into_iter()
                    .filter(|t| *t >= a - eps && *t <= b + eps)
                    .collect(),
                base: 0.0,
                log: None,
            };
        }
    }
    // Desktop ends the axis a little over the largest value unless the next tick is close
    if ax.is_none_or(|a| a.max.is_none())
        && hi > 0.0
        && tk.step > 0.0
        && tk.hi - hi > tk.step * 0.25
        && hi > tk.lo
    {
        tk.hi = (hi * 1.05).min(tk.hi);
        let eps = tk.step * 1e-6;
        tk.ticks.retain(|t| *t <= tk.hi + eps);
    }
    tk.base = 0f64.clamp(tk.lo, tk.hi.max(tk.lo));
    tk
}

pub(crate) fn tick_fmt<'a>(
    tk: &Ticks,
    col: &ColFmt,
    ctx: &'a Ctx<'_>,
    units: Option<f64>,
) -> Box<dyn Fn(f64) -> String + 'a> {
    if tk.log.is_some() {
        let c = col.clone();
        Box::new(move |x| fmt_val(x, Some(&c), &ctx.loc, true))
    } else {
        Box::new(crate::fmt::axis_fmt_units(
            tk.lo,
            tk.hi,
            tk.step,
            Some(col),
            &ctx.loc,
            units,
        ))
    }
}

/// Category axis under a vertical chart: horizontal labels when they fit, else 45°.
pub(crate) struct CatAxis {
    pub(crate) h: f32,
    pub(crate) rot: bool,
    pub(crate) every: usize,
    pub(crate) len: f32,
}
pub(crate) fn cat_axis(
    ctx: &Ctx<'_>,
    cats: &[String],
    band: f32,
    px: f32,
    max_h: f32,
    continuous: bool,
) -> CatAxis {
    let widest = cats
        .iter()
        .take(400)
        .map(|c| tw(ctx, c, px))
        .fold(0.0f32, f32::max)
        .min(px * 14.0);
    let flat = widest + px * 0.4 <= band;
    // a continuous (date) axis skips labels instead of turning them
    let rot = !flat && !continuous && band >= px * 1.1;
    let len = widest.min((max_h - px) / 0.71).max(0.0);
    let need = if flat || !rot {
        px * 1.8
    } else {
        (px * 1.8).max(len * 0.71 + px)
    };
    let every = if rot {
        ((px * 1.3 / band).ceil() as usize).max(1)
    } else {
        (((widest + px).min(px * 6.0) / band).ceil() as usize).max(1)
    };
    CatAxis {
        h: need,
        rot,
        every,
        len,
    }
}
pub(crate) fn draw_cat_axis(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    ax: &CatAxis,
    cats: &[String],
    band: f32,
    px: f32,
    x_of: &dyn Fn(usize) -> f32,
    b: f32,
) {
    let mut i = 0;
    while i < cats.len() {
        let c = cats.get(i).map(String::as_str).unwrap_or("");
        if ax.rot {
            let t = fit(ctx, c, ax.len, px);
            tx_rot(
                cv,
                ctx,
                x_of(i) + px * 0.2,
                b + px * 0.6,
                &t,
                px,
                ctx.muted,
                Anchor::End,
                -45.0,
            );
        } else {
            let t = fit(ctx, c, band * ax.every as f32 - 2.0, px);
            tx(cv, ctx, x_of(i), b + px * 0.85, &t, px, ctx.muted, Anchor::Middle);
        }
        i += ax.every;
    }
}

/// One-row legend; returns (space used at the top, at the bottom).
pub fn place_legend(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    f: &Fmt,
    items: &[(String, Rgb)],
    title: &str,
    b: Bx,
) -> (f32, f32) {
    let px = f.legend_px.unwrap_or(ctx.chart_px);
    // Desktop 2.158: a legend row one line plus 12.7 px high (26.7 px at 8 pt), items centred,
    // 5 px dots
    let lh = crate::axes::line_h(px) + 12.7;
    let bottom = f.legend_pos.contains("bottom");
    let cy = if bottom { b.h - lh / 2.0 } else { lh / 2.0 + 0.55 };
    let title = if f.legend_text.is_empty() {
        title
    } else {
        f.legend_text.as_str()
    };
    let show_title = !title.is_empty() && f.legend_title != Some(false);
    // a row ending right or centred starts where its width puts it: Power BI Desktop
    // 2.160.1151.0 drew a `TopRight` legend ending about 9 px before the visual's right edge and a
    // `TopCenter` one centred
    let pos = f.legend_pos.as_str();
    let mut cx = if pos.ends_with("right") || (pos.ends_with("center") && (pos.starts_with("top") || bottom))
    {
        let title_w = if show_title {
            let t = fit(ctx, title, b.w * 0.4, px);
            ctx.fonts.measure(&font(ctx, px).weight(600), &t) + px * 0.7
        } else {
            0.0
        };
        let width = items
            .iter()
            .map(|(n, _)| 12.0 + tw(ctx, &crate::data::clip(n, 40), px) + 4.5)
            .fold(title_w, |a, w| a + w);
        let free = (b.w - width).max(0.0);
        if pos.ends_with("right") {
            (free - 4.5).max(0.0)
        } else {
            free / 2.0
        }
    } else {
        0.0f32
    };
    // Desktop shows the legend field's name unless the report turns the title off
    if show_title {
        let t = fit(ctx, title, b.w * 0.4, px);
        tx_w(
            cv,
            ctx,
            cx,
            cy,
            &t,
            px,
            f.legend_color.unwrap_or_else(|| legend_color(ctx, ctx.fg2)),
            Anchor::Start,
            600,
        );
        cx += ctx.fonts.measure(&font(ctx, px).weight(600), &t) + px * 0.7;
    }
    for (name, color) in items {
        let label = crate::data::clip(name, 40);
        let need = 12.0 + tw(ctx, &label, px) + 4.5;
        let room = b.w - cx - px * 1.1;
        // an entry that fits whole is drawn, however short its label (a right-aligned row ends
        // 4.5 px before the edge, which left a one-letter last entry less than this room)
        if cx + need > b.w && room < px * 1.5 {
            break;
        }
        cv.circle(cx + 5.5, cy, 5.0, Some((*color, 1.0)), None);
        let t = if cx + need > b.w {
            fit(ctx, &label, room, px)
        } else {
            label
        };
        tx(
            cv,
            ctx,
            cx + 12.0,
            cy,
            &t,
            px,
            f.legend_color.unwrap_or_else(|| legend_color(ctx, ctx.muted)),
            Anchor::Start,
        );
        if cx + need > b.w {
            break;
        }
        cx += need;
    }
    if bottom { (0.0, lh) } else { (lh, 0.0) }
}

/// The gradient bar of a chart's gradient legend: its width and height (BIcraft's choice for the
/// classic look, not measured).
const GRADIENT_BAR: (f32, f32) = (48.0, 8.0);
/// Under the Fluent 2 base theme, as Power BI Desktop 2.161.732.0 drew it (docs/render.md "Third
/// reading"): a 72 x 18 px bar 3 px from each value, the values 12 px.
const FLUENT2_GRADIENT_BAR: (f32, f32) = (72.0, 18.0);
const FLUENT2_GRADIENT_GAP: f32 = 3.0;
const FLUENT2_GRADIENT_PX: f32 = 12.0;

/// The legend of a chart whose data colours follow a gradient, in a legend's row at the legend's
/// position: the lowest value, a bar of the gradient's colours, the highest value, as Power BI
/// Desktop 2.161.732.0 drew it under a column chart ("0,07M ▭ 0,3M"). Returns the room taken
/// at the top and at the bottom, as [`place_legend`].
pub(crate) fn gradient_legend(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    f: &Fmt,
    g: &crate::data::GradientLegend,
    col: &ColFmt,
    b: Bx,
) -> (f32, f32) {
    let fluent2 = fluent2_bars(ctx);
    let px = f.legend_px.unwrap_or(if fluent2 {
        FLUENT2_GRADIENT_PX
    } else {
        ctx.chart_px
    });
    let (bw, bh) = if fluent2 {
        FLUENT2_GRADIENT_BAR
    } else {
        GRADIENT_BAR
    };
    let lh = (crate::axes::line_h(px) + 12.7).max(bh + 4.0);
    let bottom = f.legend_pos.contains("bottom");
    let cy = if bottom { b.h - lh / 2.0 } else { lh / 2.0 + 0.55 };
    let tf = crate::fmt::axis_fmt_units(
        g.min,
        g.max,
        (g.max - g.min).abs(),
        Some(col),
        &ctx.loc,
        f.y.units,
    );
    let color = f.legend_color.unwrap_or_else(|| {
        if fluent2 {
            ctx.fluent2_secondary()
        } else {
            legend_color(ctx, ctx.muted)
        }
    });
    let (lo, hi) = (tf(g.min), tf(g.max));
    let gap = if fluent2 { FLUENT2_GRADIENT_GAP } else { px * 0.4 };
    if tw(ctx, &lo, px) + tw(ctx, &hi, px) + bw + gap * 2.0 > b.w {
        return (0.0, 0.0);
    }
    tx(cv, ctx, 0.0, cy, &lo, px, color, Anchor::Start);
    // on whole pixels, so that the slices leave no light seam between them
    let x0 = (tw(ctx, &lo, px) + gap).round();
    // the bar: one slice a pixel, each the gradient's colour at its place, overlapping the next
    let segs = g.colors.len().saturating_sub(1).max(1) as f32;
    let at = |t: f32| {
        let k = (t * segs).floor().min(segs - 1.0).max(0.0);
        let (a, z) = (
            g.colors.get(k as usize).copied().unwrap_or(ctx.accent),
            g.colors.get(k as usize + 1).copied().unwrap_or(ctx.accent),
        );
        a.mix(z, t * segs - k)
    };
    let n = bw.ceil() as usize;
    for i in 0..n {
        let t = (i as f32 + 0.5) / bw;
        let w = if i + 1 < n { 2.0 } else { 1.0 };
        cv.rect(x0 + i as f32, cy - bh / 2.0, w, bh, at(t), 1.0);
    }
    tx(cv, ctx, x0 + bw + gap, cy, &hi, px, color, Anchor::Start);
    if bottom { (0.0, lh) } else { (lh, 0.0) }
}

/// The room a column legend keeps between its widest label and the plot (left) or the visual's
/// edge (right), and the space added to a line between two items: Power BI Desktop 2.161.732.0
/// drew 12 px items 24 px apart and 14 px ones 26 px apart, the plot 10.3 px after a left
/// legend's widest label and a right legend's widest label 10.7 px before the edge
/// (docs/render.md "Donut total and legends").
const COLUMN_LEGEND_GAP: f32 = 10.5;
const COLUMN_LEGEND_LEAD: f32 = 8.0;

/// A legend at the left or the right (`left`, `right`, `leftcenter`, `rightcenter`) drawn as a
/// column of items, as Power BI Desktop 2.161.732.0 draws it, and the rest of the visual drawn
/// by `body` in the room beside it (its own legend off). The column starts at the height of a
/// top legend's row, or is centred on the visual's height when `centred` (pies and donuts, whose
/// legend Desktop centres on the plot) or the position ends in `center`. False, drawing
/// nothing, for any other position.
pub(crate) fn side_legend(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    f: &Fmt,
    items: &[(String, Rgb)],
    title: &str,
    b: Bx,
    centred: bool,
    body: impl FnOnce(&mut Canvas, Bx, &Fmt),
) -> bool {
    let pos = f.legend_pos.as_str();
    let left = pos.starts_with("left");
    if !(left || pos.starts_with("right")) || items.is_empty() {
        return false;
    }
    let px = f.legend_px.unwrap_or(ctx.chart_px);
    let title = if f.legend_text.is_empty() {
        title
    } else {
        f.legend_text.as_str()
    };
    let show_title = !title.is_empty() && f.legend_title != Some(false);
    let room = (b.w * 0.4 - 12.0 - COLUMN_LEGEND_GAP).max(0.0);
    let labels: Vec<String> = items
        .iter()
        .map(|(n, _)| fit(ctx, &crate::data::clip(n, 40), room, px))
        .collect();
    let title = show_title.then(|| fit(ctx, title, room + 12.0, px));
    let widest = labels
        .iter()
        .map(|t| 12.0 + tw(ctx, t, px))
        .chain(
            title
                .iter()
                .map(|t| ctx.fonts.measure(&font(ctx, px).weight(600), t)),
        )
        .fold(0.0f32, f32::max);
    let lw = (widest + COLUMN_LEGEND_GAP).min(b.w * 0.5);
    let pitch = crate::axes::line_h(px) + COLUMN_LEGEND_LEAD;
    let lines = labels.len() + usize::from(title.is_some());
    let first = if centred || pos.ends_with("center") {
        ((b.h - lines as f32 * pitch) / 2.0).max(0.0) + pitch / 2.0
    } else {
        (crate::axes::line_h(px) + 12.7) / 2.0 + 0.55
    };
    let x0 = if left { 0.0 } else { b.w - lw + 1.0 };
    let mut cy = first;
    if let Some(t) = &title {
        let c = f.legend_color.unwrap_or_else(|| legend_color(ctx, ctx.fg2));
        tx_w(cv, ctx, x0, cy, t, px, c, Anchor::Start, 600);
        cy += pitch;
    }
    for ((_, color), label) in items.iter().zip(&labels) {
        if cy + crate::axes::line_h(px) / 2.0 > b.h {
            break;
        }
        cv.circle(x0 + 5.5, cy, 5.0, Some((*color, 1.0)), None);
        let c = f.legend_color.unwrap_or_else(|| legend_color(ctx, ctx.muted));
        tx(cv, ctx, x0 + 12.0, cy, label, px, c, Anchor::Start);
        cy += pitch;
    }
    let rest = Bx {
        w: (b.w - lw).max(1.0),
        h: b.h,
    };
    let mut f2 = f.clone();
    f2.legend_show = Some(false);
    if !left {
        // the body keeps its origin (and may still reach into the visual's padding, as pie labels do)
        body(cv, rest, &f2);
    } else if let Some(mut layer) = cv.layer(lw, 0.0, rest.w, rest.h) {
        body(&mut layer, rest, &f2);
        cv.draw(&layer, lw, 0.0, 1.0);
    }
    true
}

/// Legend text: #666666 in Desktop's classic look (2.158) unless the theme sets
/// `foregroundNeutralSecondary`, else the theme's colour.
fn legend_color(ctx: &Ctx<'_>, themed: Rgb) -> Rgb {
    ctx.classic_ink(ctx.classes.secondary, Rgb(0x66, 0x66, 0x66), themed)
}

pub(crate) fn want_legend(f: &Fmt, cd: &ChartData) -> bool {
    f.legend_show != Some(false) && (cd.series.len() > 1 || !cd.legend_name.is_empty())
}

/// The visual-type icon drawn when a visual has nothing to show.
pub fn blank_visual(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, icon: &[&str]) {
    let m = b.w.min(b.h) * 0.42;
    if m < 6.0 {
        return;
    }
    let k = m / 16.0;
    let t = tiny_skia::Transform::from_translate((b.w - m) / 2.0, (b.h - m) / 2.0).pre_scale(k, k);
    for d in icon {
        if let Some(p) = crate::canvas::svg_path(d) {
            cv.stroke_tf(&p, ctx.grid, 1.2, t);
        }
    }
}

// --- reference lines and trends --------------------------------------------------------------

struct RefLine {
    x: f64,
    color: Rgb,
    width: f32,
    dash: Dash,
    /// Opacity: `transparency` as set, else [`LINE_TRANSPARENCY`].
    alpha: f32,
    label: bool,
    /// Drawn behind the data (`position` back), else over it.
    behind: bool,
}

/// An analytics line's transparency when its entry sets none (%): Power BI Desktop
/// 2.160.1233.0 (2026-12-08) drew constant, average and maximum lines half see-through.
const LINE_TRANSPARENCY: f64 = 50.0;

fn dash_of(style: &str) -> Dash {
    match style.to_lowercase().as_str() {
        "solid" => None,
        "dotted" => Some((1.0, 3.0)),
        _ => Some((5.0, 4.0)),
    }
}

fn ref_values(f: &Fmt, ser: &[Series]) -> Vec<RefLine> {
    let mut out = Vec::new();
    for l in &f.lines {
        let axis = sk(l, "axis");
        if !axis.is_empty() && axis != "y" {
            continue;
        }
        let kind = sk(l, "kind");
        let x = if kind == "constant" {
            nk(l, "value", f64::NAN)
        } else {
            let col = l.get("column").and_then(Value::as_u64).map(|c| c as usize);
            let se = ser.iter().find(|s| s.j.is_some() && s.j == col).or(ser.first());
            let mut xs: Vec<f64> = se
                .map(|s| s.vals.iter().flatten().copied().collect())
                .unwrap_or_default();
            if xs.is_empty() {
                continue;
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let q = |p: f64| {
                let k = p.clamp(0.0, 1.0) * (xs.len() - 1) as f64;
                let i = k.floor() as usize;
                let a = xs.get(i).copied().unwrap_or(0.0);
                let b = xs.get(i + 1).copied().unwrap_or(a);
                a + (b - a) * (k - i as f64)
            };
            match kind {
                "average" => xs.iter().sum::<f64>() / xs.len() as f64,
                "min" => xs.first().copied().unwrap_or(0.0),
                "max" => xs.last().copied().unwrap_or(0.0),
                "median" => q(0.5),
                "percentile" => {
                    let p = nk(l, "percentile", 50.0);
                    q(if p > 1.0 { p / 100.0 } else { p })
                }
                _ => continue,
            }
        };
        if !x.is_finite() {
            continue;
        }
        out.push(RefLine {
            x,
            color: Rgb::from_value(crate::data::get(l, "color")).unwrap_or(Rgb(0x60, 0x5e, 0x5c)),
            width: clampf(nk(l, "width", 1.5) as f32, 0.5, 10.0),
            dash: dash_of(sk(l, "style")),
            alpha: 1.0 - (nk(l, "transparency", LINE_TRANSPARENCY).clamp(0.0, 100.0) / 100.0) as f32,
            label: crate::data::get(l, "data_label") == &Value::Bool(true),
            behind: sk(l, "position").eq_ignore_ascii_case("back"),
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_ref_lines(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    lines: &[RefLine],
    at: &dyn Fn(f64) -> f32,
    horiz: bool,
    a0: f32,
    a1: f32,
    fmt: &dyn Fn(f64) -> String,
    behind: bool,
) {
    let px = ctx.chart_px;
    for l in lines.iter().filter(|l| l.behind == behind) {
        let p = at(l.x);
        if horiz {
            cv.line_a(p, a0, p, a1, l.color, l.alpha, l.width, l.dash, false);
        } else {
            cv.line_a(a0, p, a1, p, l.color, l.alpha, l.width, l.dash, false);
        }
        if l.label {
            let t = fmt(l.x);
            if horiz {
                tx(
                    cv,
                    ctx,
                    p + px * 0.3,
                    a0 + px * 0.6,
                    &t,
                    px,
                    l.color,
                    Anchor::Start,
                );
            } else {
                tx(cv, ctx, a1 - 2.0, p - px * 0.6, &t, px, l.color, Anchor::End);
            }
        }
    }
}

struct Fit {
    a: f64,
    b: f64,
    t0: f64,
    t1: f64,
    color: Rgb,
    width: f32,
    dash: Dash,
}

/// The trend lines of the categories `shown`, category `i` at `xs(i)` (its index, or its date on
/// a time axis).
fn trend_fits(f: &Fmt, ser: &[Series], shown: std::ops::Range<usize>, xs: &dyn Fn(usize) -> f64) -> Vec<Fit> {
    let mut out = Vec::new();
    let (x0, x1) = shown
        .clone()
        .map(xs)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
            (a.min(x), b.max(x))
        });
    for l in &f.lines {
        if sk(l, "kind") != "trend" {
            continue;
        }
        for se in ser.iter().take(12) {
            let (mut k, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for i in shown.clone() {
                let Some(y) = se.vals.get(i).copied().flatten() else {
                    continue;
                };
                // from the first category, so that dates keep their precision
                let x = xs(i) - x0;
                k += 1.0;
                sx += x;
                sy += y;
                sxx += x * x;
                sxy += x * y;
            }
            let d = k * sxx - sx * sx;
            if k < 2.0 || d == 0.0 {
                continue;
            }
            let b = (k * sxy - sx * sy) / d;
            let a = (sy - b * sx) / k - b * x0;
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            out.push(Fit {
                a,
                b,
                t0: x0,
                t1: x1,
                color: Rgb::from_value(crate::data::get(l, "color")).unwrap_or(se.color),
                width: clampf(nk(l, "width", 1.5) as f32, 0.5, 10.0),
                dash: dash_of(sk(l, "style")),
            });
        }
    }
    out
}

fn draw_trends(cv: &mut Canvas, fits: &[Fit], p: &dyn Fn(f64, f64) -> (f32, f32), lo: f64, hi: f64) {
    for f in fits {
        let (mut t0, mut t1) = (f.t0, f.t1);
        if f.b != 0.0 {
            let ta = (lo - f.a) / f.b;
            let tb = (hi - f.a) / f.b;
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        } else if f.a < lo || f.a > hi {
            continue;
        }
        if t1 <= t0 || !t0.is_finite() || !t1.is_finite() {
            continue;
        }
        let (x1, y1) = p(t0, f.a + f.b * t0);
        let (x2, y2) = p(t1, f.a + f.b * t1);
        cv.line_a(x1, y1, x2, y2, f.color, 1.0, f.width, f.dash, true);
    }
}

// --- error bars --------------------------------------------------------------------------------

/// How one series' error bars are drawn (`format.reference_lines` entry of kind `error_bars`).
/// Defaults when the visual sets nothing are BIcraft's (a 2 px dark whisker with flat caps), not
/// measured against Desktop.
#[derive(Debug, Clone)]
pub(crate) struct ErrStyle {
    /// The series' index in the chart's series.
    pub j: usize,
    pub bar: bool,
    pub color: Rgb,
    pub width: f32,
    pub caps: bool,
    pub band: bool,
    /// `fill`, `line` or `fillLine`.
    pub band_style: String,
    pub band_color: Rgb,
    pub band_alpha: f32,
}

/// The error bars of the series `ser`, matched by their data column: with a legend, every
/// series of the legend's value gets the entry's style, its own colour when the entry matches
/// the series' colour.
pub(crate) fn err_styles(f: &Fmt, ser: &[Series], ctx: &Ctx<'_>) -> Vec<ErrStyle> {
    let mut out: Vec<ErrStyle> = Vec::new();
    for l in &f.lines {
        if sk(l, "kind") != "error_bars" {
            continue;
        }
        let Some(col) = l.get("column").and_then(Value::as_u64) else {
            continue;
        };
        let col = usize::try_from(col).ok();
        for (j, se) in ser.iter().enumerate() {
            if se.src != col || se.err.is_empty() || out.iter().any(|e| e.j == j) {
                continue;
            }
            let matched = crate::data::get(l, "match_series") == &Value::Bool(true);
            let color = Rgb::from_value(crate::data::get(l, "color"))
                .filter(|_| !matched)
                .unwrap_or(if matched { se.color } else { ctx.fg2 });
            let shape = sk(l, "marker_shape");
            out.push(ErrStyle {
                j,
                bar: crate::data::get(l, "bar") != &Value::Bool(false),
                color,
                width: clampf(nk(l, "width", 2.0) as f32, 0.5, 10.0),
                caps: crate::data::get(l, "marker") != &Value::Bool(false) && shape != "none",
                band: crate::data::get(l, "band") == &Value::Bool(true),
                band_style: sk(l, "band_style").to_string(),
                band_color: Rgb::from_value(crate::data::get(l, "band_color")).unwrap_or(se.color),
                band_alpha: 1.0 - clampf(nk(l, "transparency", 70.0) as f32, 0.0, 100.0) / 100.0,
            });
        }
    }
    out
}

/// Widens `(lo, hi)` to the error bars' bounds.
pub(crate) fn err_range(errs: &[ErrStyle], ser: &[Series], lo: &mut f64, hi: &mut f64) {
    for e in errs {
        let Some(se) = ser.get(e.j) else { continue };
        for (u, l) in &se.err {
            for x in [u, l].into_iter().flatten() {
                *lo = lo.min(*x);
                *hi = hi.max(*x);
            }
        }
    }
}

/// One whisker at `c` (the across-axis position) from `a` to `b` (along the value axis), caps
/// `cap` wide; `horiz`: the value axis is horizontal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn whisker(
    cv: &mut Canvas,
    e: &ErrStyle,
    c: f32,
    a: Option<f32>,
    b: Option<f32>,
    mid: f32,
    cap: f32,
    horiz: bool,
) {
    let seg = |cv: &mut Canvas, p: f32, q: f32| {
        if horiz {
            cv.line(p, c, q, c, e.color, e.width, None);
        } else {
            cv.line(c, p, c, q, e.color, e.width, None);
        }
    };
    let tick = |cv: &mut Canvas, p: f32| {
        if horiz {
            cv.line(p, c - cap / 2.0, p, c + cap / 2.0, e.color, e.width, None);
        } else {
            cv.line(c - cap / 2.0, p, c + cap / 2.0, p, e.color, e.width, None);
        }
    };
    for end in [a, b].into_iter().flatten() {
        if e.bar {
            seg(cv, mid, end);
        }
        if e.caps {
            tick(cv, end);
        }
    }
}

/// The band of a line's error bars: the area between the bounds (`fill`), its edges (`line`) or
/// both, over the points `(x, upper, lower)` of one run.
pub(crate) fn err_band(cv: &mut Canvas, e: &ErrStyle, pts: &[(f32, f32, f32)]) {
    if pts.len() < 2 {
        return;
    }
    let fill = e.band_style != "line";
    let edge = e.band_style == "line" || e.band_style == "fillLine";
    if fill {
        let mut poly: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.1)).collect();
        poly.extend(pts.iter().rev().map(|p| (p.0, p.2)));
        cv.polygon(&poly, e.band_color, e.band_alpha);
    }
    if edge {
        let up: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.1)).collect();
        let dn: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.2)).collect();
        cv.polyline(&up, e.band_color, 1.0, 1.0, None);
        cv.polyline(&dn, e.band_color, 1.0, 1.0, None);
    }
}

// --- anomaly detection --------------------------------------------------------------------------

/// A line chart's anomalies (`format.reference_lines` entry of kind `anomaly_detection`) and how
/// they are drawn: BIcraft's estimate ([`crate::anomaly`]). Defaults when the visual sets none
/// are BIcraft's (a filled band in the series' colour at 80 % transparency, 5 px circles in the
/// secondary text colour), not measured against Desktop.
#[derive(Debug, Clone)]
pub(crate) struct Anomalies {
    /// The series' index in the chart's series.
    pub j: usize,
    pub est: Vec<Option<crate::anomaly::Expected>>,
    /// `fill`, `line` or `none`.
    pub band_style: String,
    pub band: bool,
    pub band_color: Rgb,
    pub band_alpha: f32,
    pub marker: bool,
    pub shape: String,
    pub size: f32,
    pub marker_color: Rgb,
    pub marker_alpha: f32,
}

/// The anomalies of the chart's series `ser`: the first `anomaly_detection` entry, on the series
/// of its data column (else the first series), when the series has enough points.
pub(crate) fn anomalies(f: &Fmt, ser: &[Series], ctx: &Ctx<'_>) -> Option<Anomalies> {
    let l = f.lines.iter().find(|l| sk(l, "kind") == "anomaly_detection")?;
    let col = l.get("column").and_then(Value::as_u64);
    let (j, se) = match col {
        Some(c) => ser
            .iter()
            .enumerate()
            .find(|(_, s)| s.j == usize::try_from(c).ok())?,
        None => (0, ser.first()?),
    };
    let est = crate::anomaly::detect(
        &se.vals,
        nk(l, "sensitivity", crate::anomaly::DEFAULT_SENSITIVITY),
    );
    if est.is_empty() {
        return None;
    }
    let style = match sk(l, "band_style") {
        "line" => "line",
        "none" => "none",
        _ => "fill",
    };
    let alpha = |key: &str, def: f64| 1.0 - clampf(nk(l, key, def) as f32, 0.0, 100.0) / 100.0;
    Some(Anomalies {
        j,
        est,
        band_style: style.to_string(),
        band: crate::data::get(l, "band") != &Value::Bool(false) && style != "none",
        band_color: Rgb::from_value(crate::data::get(l, "band_color")).unwrap_or(se.color),
        band_alpha: alpha("transparency", 80.0),
        marker: crate::data::get(l, "marker") != &Value::Bool(false),
        shape: sk(l, "marker_shape").to_string(),
        size: clampf(nk(l, "marker_size", 5.0) as f32, 1.0, 50.0),
        marker_color: Rgb::from_value(crate::data::get(l, "marker_color")).unwrap_or(ctx.fg2),
        marker_alpha: alpha("marker_transparency", 0.0),
    })
}

/// Widens `(lo, hi)` to the expected range when the band is drawn.
pub(crate) fn anomaly_range(a: &Anomalies, lo: &mut f64, hi: &mut f64) {
    if !a.band {
        return;
    }
    for e in a.est.iter().flatten() {
        *lo = lo.min(e.low);
        *hi = hi.max(e.high);
    }
}

/// The expected range over the points `(x, high, low)` of one run.
pub(crate) fn anomaly_band(cv: &mut Canvas, a: &Anomalies, pts: &[(f32, f32, f32)]) {
    if !a.band || pts.len() < 2 {
        return;
    }
    if a.band_style == "line" {
        let up: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.1)).collect();
        let dn: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.2)).collect();
        let alpha = a.band_alpha.max(0.35);
        cv.polyline(&up, a.band_color, alpha, 1.0, Some((3.0, 3.0)));
        cv.polyline(&dn, a.band_color, alpha, 1.0, Some((3.0, 3.0)));
        return;
    }
    let mut poly: Vec<(f32, f32)> = pts.iter().map(|p| (p.0, p.1)).collect();
    poly.extend(pts.iter().rev().map(|p| (p.0, p.2)));
    cv.polygon(&poly, a.band_color, a.band_alpha);
}

/// One anomaly's marker at `(x, y)`.
pub(crate) fn anomaly_marker(cv: &mut Canvas, a: &Anomalies, x: f32, y: f32) {
    if !a.marker {
        return;
    }
    let r = a.size;
    let fill = (a.marker_color, a.marker_alpha);
    match a.shape.as_str() {
        "square" => cv.polygon(
            &[(x - r, y - r), (x + r, y - r), (x + r, y + r), (x - r, y + r)],
            fill.0,
            fill.1,
        ),
        "diamond" => cv.polygon(
            &[
                (x, y - r * 1.3),
                (x + r * 1.3, y),
                (x, y + r * 1.3),
                (x - r * 1.3, y),
            ],
            fill.0,
            fill.1,
        ),
        "triangle" => cv.polygon(
            &[(x, y - r * 1.3), (x + r * 1.2, y + r), (x - r * 1.2, y + r)],
            fill.0,
            fill.1,
        ),
        "droplet" => {
            cv.circle(x, y + r * 0.3, r, Some(fill), None);
            cv.polygon(
                &[
                    (x - r * 0.85, y - r * 0.2),
                    (x, y - r * 1.6),
                    (x + r * 0.85, y - r * 0.2),
                ],
                fill.0,
                fill.1,
            );
        }
        _ => cv.circle(x, y, r, Some(fill), None),
    }
}

pub(crate) fn axis_title(ax: &crate::data::Axis, fallback: &str) -> String {
    if ax.title {
        if ax.text.is_empty() {
            fallback.to_string()
        } else {
            ax.text.clone()
        }
    } else {
        String::new()
    }
}

pub(crate) fn items(ser: &[Series]) -> Vec<(String, Rgb)> {
    ser.iter().map(|s| (s.name.clone(), s.color)).collect()
}

pub const ICON_BAR: &[&str] = &[
    "M3 13V8",
    "M6.5 13V4",
    "M10 13V6.5",
    "M13.5 13V9.5",
    "M1.5 13.5h13",
];
pub const ICON_LINE: &[&str] = &["M1.5 13.5h13", "M2 11l3.5-4 3 2.5L14 3"];
pub const ICON_PIE: &[&str] = &[
    "M8 2.5a5.5 5.5 0 1 0 5.5 5.5H8z",
    "M10 1.5a4.5 4.5 0 0 1 4.5 4.5H10z",
];
pub const ICON_GAUGE: &[&str] = &["M2 11.5a6 6 0 0 1 12 0", "M8 11.5l3-4"];
pub const ICON_KPI: &[&str] = &["M2 12l4-4 3 2 5-6", "M10.5 4H14v3.5"];
pub const ICON_SCATTER: &[&str] = &[
    "M1.5 13.5h13",
    "M1.5 13.5v-12",
    "M5 10h.01",
    "M7.5 6h.01",
    "M10 9h.01",
    "M12.5 4h.01",
];
pub const ICON_TABLE: &[&str] = &["M2 3h12v10H2z", "M2 6.3h12", "M2 9.6h12", "M6 3v10"];

fn pct_fmt(ctx: &Ctx<'_>) -> impl Fn(f64) -> String + use<> {
    let loc = ctx.loc.clone();
    move |x| loc.percent(x, 0, 0)
}

// --- bar / column ----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
pub struct BarOpts {
    pub horiz: bool,
    pub stacked: bool,
    pub pct: bool,
}

/// Most categories a column, bar or combo chart, or a waterfall with a breakdown, reads: the rows
/// the snapshot gives a visual (`SnapshotLimits::data_rows_per_visual`, 1,000), reached by its scroll bar (#35).
const MAX_SCROLLED_CATEGORIES: usize = 1000;

pub fn bar_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, o: BarOpts) {
    use crate::axes::{self, Bands, Label, LabelPos, line_h};
    let mut cd = chart_data(ds, ctx, Some(f), true, MAX_SCROLLED_CATEGORIES);
    crate::timeaxis::clip_to_range(&mut cd, &ds.cols, f);
    let (ser, n, m) = (&cd.series, cd.cats.len(), cd.series.len());
    if m == 0 || n == 0 {
        return blank_visual(cv, ctx, b, ICON_BAR);
    }
    let px = ctx.chart_px;
    let cpx = f.x.px.unwrap_or(px);
    let vpx = f.y.px.unwrap_or(px);
    if want_legend(f, &cd)
        && side_legend(cv, ctx, f, &items(ser), &cd.legend_name, b, false, |cv, b, f| {
            bar_chart(cv, ds, b, f, ctx, o)
        })
    {
        return;
    }
    let (lt, lb) = if want_legend(f, &cd) {
        place_legend(cv, ctx, f, &items(ser), &cd.legend_name, b)
    } else if let Some(g) = ds.gradient.as_ref().filter(|_| f.legend_show != Some(false))
        && let Some(s) = ser.first()
    {
        gradient_legend(cv, ctx, f, g, &s.col.cf(), b)
    } else {
        (0.0, 0.0)
    };
    let sum_abs: Vec<f64> = (0..n)
        .map(|i| {
            ser.iter()
                .map(|s| s.vals.get(i).copied().flatten().unwrap_or(0.0).abs())
                .sum()
        })
        .collect();
    let val = |j: usize, i: usize| -> Option<f64> {
        let x = ser.get(j)?.vals.get(i).copied().flatten()?;
        Some(if o.pct {
            let t = sum_abs.get(i).copied().unwrap_or(0.0);
            if t != 0.0 { x / t } else { 0.0 }
        } else {
            x
        })
    };
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    for i in 0..n {
        let (mut p, mut q) = (0.0, 0.0);
        for j in 0..m {
            let Some(x) = val(j, i) else { continue };
            if o.stacked {
                if x >= 0.0 { p += x } else { q += x }
            } else {
                hi = hi.max(x);
                lo = lo.min(x);
            }
        }
        if o.stacked {
            hi = hi.max(p);
            lo = lo.min(q);
        }
    }
    if o.pct {
        hi = hi.min(1.0);
    }
    let lines = if o.pct { Vec::new() } else { ref_values(f, ser) };
    for l in &lines {
        hi = hi.max(l.x);
        lo = lo.min(l.x);
    }
    // small multiples share one scale
    if !o.pct
        && let Some((a, z)) = f.y.shared
    {
        lo = lo.min(a);
        hi = hi.max(z);
    }
    // error bars: on a clustered bar at its value; on a stacked or 100 % bar at the top of the
    // series' segment, each bound as far from it as from the series' value (BIcraft's reading,
    // docs/formats/pbir.md "Chart specifics")
    let errs = err_styles(f, ser, ctx);
    let err_at = |j: usize, i: usize| -> Option<(f64, Option<f64>, Option<f64>)> {
        let se = ser.get(j)?;
        let (u, d) = *se.err.get(i)?;
        let x = val(j, i)?;
        if !o.stacked {
            return Some((x, u, d));
        }
        let raw = se.vals.get(i).copied().flatten()?;
        if x == 0.0 {
            return None;
        }
        // the segment's base: the earlier series of the same sign, as the stack is drawn
        let base: f64 = (0..j)
            .filter_map(|k| val(k, i))
            .filter(|y| (*y >= 0.0) == (x >= 0.0))
            .sum();
        let scale = if o.pct && raw != 0.0 { x / raw } else { 1.0 };
        let top = base + x;
        let end = |b: f64| {
            let e = top + (b - raw) * scale;
            if o.pct { e.clamp(-1.0, 1.0) } else { e }
        };
        Some((top, u.map(end), d.map(end)))
    };
    for e in &errs {
        for i in 0..n {
            let Some((_, u, d)) = err_at(e.j, i) else { continue };
            for x in [u, d].into_iter().flatten() {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
    }
    let Some(first) = ser.first() else { return };
    let vcol = first.col.cf();
    let vfallback = if o.pct {
        String::new()
    } else if !cd.legend_name.is_empty() {
        first.col.name.clone()
    } else {
        ser.iter()
            .take(3)
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let vtitle = axis_title(&f.y, &vfallback);
    let ctitle = axis_title(&f.x, &cd.cat_name);
    let refs: Vec<&Series> = ser.iter().collect();
    let mut styles = axes::label_styles(f, &refs);
    if o.pct {
        // Desktop 2.160.1151.0 draws a 100 % chart's labels white at 10.8 px whatever colour and
        // size the visual or the theme sets (docs/formats/chart-labels.md)
        for st in &mut styles {
            st.color = Some(Rgb::WHITE);
            st.px = Some(PCT_LABEL_PX);
        }
    }
    let auto_pos = if o.stacked {
        LabelPos::InsideCenter
    } else {
        LabelPos::OutsideEnd
    };
    // a stacked chart has no place outside its segments: Desktop 2.160.1151.0 draws a label
    // asked outside in the middle of its segment (docs/formats/visual-options.md)
    let pos_of = |j: usize| match styles.get(j).and_then(|s| s.pos).unwrap_or(auto_pos) {
        LabelPos::OutsideEnd if o.stacked => LabelPos::InsideCenter,
        p => p,
    };
    let any_out = (0..m).any(|j| styles.get(j).is_some_and(|s| s.show) && pos_of(j) == LabelPos::OutsideEnd);
    let lpx_of = |j: usize| styles.get(j).and_then(|s| s.px).unwrap_or(px);
    let lpx = (0..m).map(lpx_of).fold(px, f32::max);
    let pct_tf = pct_fmt(ctx);
    let explicit = if o.pct { None } else { Some(&f.y) };
    let ticks_for = |len: f32| -> Ticks {
        if o.pct {
            axes::scale(0.0, 1.0, len, !o.horiz, vpx, None)
        } else {
            axes::scale(lo, hi, len, !o.horiz, vpx, explicit)
        }
    };
    let labels_of = |tk: &Ticks| -> Vec<String> {
        let tf: Box<dyn Fn(f64) -> String> = if o.pct {
            Box::new(pct_fmt(ctx))
        } else {
            tick_fmt(tk, &vcol, ctx, f.y.units)
        };
        tk.ticks
            .iter()
            .map(|t| if f.y.show { tf(*t) } else { String::new() })
            .collect()
    };
    let lab_text = |j: usize, i: usize, unit: f64| -> String {
        let Some(st) = styles.get(j) else {
            return String::new();
        };
        if o.pct {
            let p = st.precision.unwrap_or(2);
            ctx.loc.percent(val(j, i).unwrap_or(0.0), p, p)
        } else {
            let s = ser.get(j);
            axes::label_text(
                s.and_then(|s| s.vals.get(i).copied().flatten()).unwrap_or(0.0),
                &s.map(|s| s.col.cf()).unwrap_or_default(),
                st,
                unit,
                ctx,
            )
        }
    };
    let vcolor = f.y.color.unwrap_or(ctx.muted);
    let ccolor = f.x.color.unwrap_or(ctx.muted);
    let ip = axes::inner_pad(f);
    let minw = axes::min_cat(f);
    let ch = (b.h - lt - lb).max(1.0);
    let mut labels: Vec<Label> = Vec::new();
    if !o.horiz {
        let y_tw = if vtitle.is_empty() { 0.0 } else { px * 1.5 };
        let x_th = if ctitle.is_empty() { 0.0 } else { px * 1.5 };
        // both axes hidden: the categories run edge to edge, darker scroll bar thumb, no
        // gridlines (Desktop 2.160.1151.0); a lower plot, its top 9 px into the visual's box,
        // its bottom 1 px above the box's bottom or 6 px above the scroll bar (Desktop
        // 2.160.1233.0)
        let edge = !f.x.show && !f.y.show;
        let t0 = lt
            + if f.y.show {
                line_h(vpx) / 2.0 + 2.5
            } else if edge {
                axes::BARE_TOP
            } else {
                4.0
            };
        // a continuous date axis keeps 13 px on the right (Desktop 2.158)
        let ta = TimeAxis::of(&cd, &ds.cols, f);
        let r = if ta.is_some() { b.w - 13.0 } else { b.w };
        let reserve = if any_out { line_h(lpx) + 8.0 } else { 0.0 };
        // ticks depend on the plot height, which depends on the category labels, which depend
        // on the category width, which depends on the tick labels' width: two passes
        let mut bb = b.h - lb - x_th - 22.5;
        let mut l = 0.0f32;
        let mut tk = ticks_for(bb - t0 - reserve);
        let mut tl = labels_of(&tk);
        let mut bands = Bands::new(n, 1.0, ip, minw);
        let mut cl = None;
        let mut reach = 0.0f32;
        let mut ticks: Vec<(f32, String)> = Vec::new();
        for _ in 0..3 {
            let tl_w = tl.iter().map(|t| tw(ctx, t, vpx)).fold(0.0f32, f32::max);
            l = y_tw
                + if f.y.show {
                    tl_w + 10.0
                } else if edge {
                    0.0
                } else {
                    2.0
                };
            // the categories from the reader's first one (#35)
            bands = match &ta {
                Some(ta) => Bands::time(ta, r - l, ip),
                None if edge => Bands::edge(n, r - l, ip, minw),
                None => Bands::laid(n, r - l, ip, minw, fluent2_bars(ctx)),
            }
            .scroll_to(ctx.scrolled_to());
            if ta.is_none() && reach > l + bands.mid(bands.from) {
                // solve l + mid(0) = reach with mid(0) proportional to the plot width
                let k = bands.mid(bands.from) / (r - l).max(1.0);
                l = ((reach - k * r) / (1.0 - k).max(0.1)).max(l);
                bands = Bands::laid(n, r - l, ip, minw, fluent2_bars(ctx)).scroll_to(ctx.scrolled_to());
            }
            let c = match &ta {
                Some(ta) => {
                    let (s, bar) = ta.bars(r - l, ip);
                    ticks = ta.ticks(ctx, r - l, 0.5 + bar / 2.0, s, cpx, &|w| {
                        crate::timeaxis::label_room(ta, w, cpx)
                    });
                    let widest = ticks.iter().map(|t| tw(ctx, &t.1, cpx)).fold(0.0f32, f32::max);
                    f.x.show.then(|| axes::tick_labels(cpx, widest))
                }
                None => {
                    let vis: Vec<String> = cd.cats.iter().skip(bands.from).take(bands.n).cloned().collect();
                    f.x.show
                        .then(|| axes::cat_labels(ctx, &vis, bands.step, cpx, ch, f))
                }
            };
            let (scroll, under) = match (edge, bands.scrolls()) {
                (false, true) => (axes::SCROLL, 4.0),
                (false, false) => (0.0, 4.0),
                (true, true) => (axes::SCROLL_BARE + axes::BARE_SCROLL_GAP, 0.0),
                (true, false) => (0.0, axes::BARE_BOTTOM),
            };
            bb = b.h - lb - x_th - scroll - c.as_ref().map_or(under, |c| c.h);
            reach = c.as_ref().map_or(0.0, |c| {
                let margin = if f.y.show { 8.0 } else { 0.0 };
                let first = cd.cats.get(bands.from).map(String::as_str).unwrap_or("");
                axes::first_label_reach(ctx, c, first, margin)
            });
            cl = c;
            tk = ticks_for(bb - t0 - reserve);
            tl = labels_of(&tk);
        }
        // Desktop draws a 5 px plot on a 92 × 40 visual without axes
        let least = if edge { 2.0 } else { 8.0 };
        if r - l < 8.0 || bb - t0 - reserve < least {
            return;
        }
        cv.plot_bottom = Some(bb);
        let top = t0 + reserve;
        let y = |x: f64| bb - tk.f(x) * (bb - top);
        for (k, t) in tk.ticks.iter().enumerate() {
            // no gridlines with both axes hidden (Desktop 2.160.1151.0)
            if f.y.gridlines && !edge {
                let (gc, gw, gd) = grid_of(&f.y, ctx);
                cv.line(l, y(*t), r, y(*t), gc, gw, gd);
            }
            if let Some(s) = tl.get(k).filter(|s| !s.is_empty() && !f.y.bare) {
                tx(cv, ctx, l - 10.0, y(*t), s, vpx, vcolor, Anchor::End);
            }
        }
        let tf: Box<dyn Fn(f64) -> String> = if o.pct {
            Box::new(&pct_tf)
        } else {
            tick_fmt(&tk, &vcol, ctx, f.y.units)
        };
        // the lines behind the data, under the bars (R53)
        draw_ref_lines(cv, ctx, &lines, &y, false, l, r, &tf, true);
        let unit = axes::label_unit(&tk, f.y.units);
        let y0 = y(tk.base);
        let lh = line_h(lpx);
        let mut push = |j: usize, i: usize, x: f32, w: f32, ya: f32, yb: f32| {
            let Some(st) = styles.get(j).filter(|s| s.show) else {
                return;
            };
            let lp = lpx_of(j);
            let t = lab_text(j, i, unit);
            let (top_y, base_y) = (ya.min(yb), ya.max(yb));
            let up = yb <= ya;
            let hgt = base_y - top_y;
            let mut pos = pos_of(j);
            // a negative bar reaching the plot's bottom has no room below it: the category names
            // are there, so its label goes inside its end (R50)
            if pos == LabelPos::OutsideEnd && !up && base_y + 9.0 + lh / 2.0 > bb {
                pos = LabelPos::InsideEnd;
            }
            let inside = pos != LabelPos::OutsideEnd;
            let least = if o.stacked {
                axes::min_segment(st, lp)
            } else {
                lh * 0.85
            };
            if inside && hgt < least {
                return;
            }
            let t = if inside {
                fit(ctx, &t, w - INSIDE_MARGIN, lp)
            } else {
                t
            };
            if t.is_empty() || (!inside && tw(ctx, &t, lp) > bands.step * 1.15) {
                return;
            }
            let ly = match (pos, up) {
                (LabelPos::OutsideEnd, true) => top_y - 9.0,
                (LabelPos::OutsideEnd, false) => base_y + 9.0,
                (LabelPos::InsideEnd, true) => top_y + lh / 2.0 + 5.4,
                (LabelPos::InsideEnd, false) => base_y - lh / 2.0 - 5.4,
                (LabelPos::InsideCenter, _) => (top_y + base_y) / 2.0,
                (LabelPos::InsideBase, true) => base_y - 12.5,
                (LabelPos::InsideBase, false) => top_y + 12.5,
            };
            // a conditional label colour (labels.color by rule) first
            let own = ser.get(j).and_then(|s| s.lpts.get(i).copied().flatten());
            let color = if let Some(c) = own {
                c
            } else if inside && st.background.is_none() {
                axes::inside_color(st, ctx.bg)
            } else {
                st.color.unwrap_or(ctx.muted)
            };
            labels.push(Label {
                x: x + w / 2.0,
                y: ly,
                text: t,
                color,
                anchor: Anchor::Middle,
                bg: st.background,
                px: lp,
            });
        };
        let gap = stack_gap(ctx);
        for i in bands.shown() {
            let x0 = l + bands.x(i);
            let gw = bands.bar;
            if o.stacked {
                let (mut p, mut q) = (0.0, 0.0);
                for j in 0..m {
                    let Some(x) = val(j, i).filter(|x| *x != 0.0) else {
                        continue;
                    };
                    let a = if x >= 0.0 { p } else { q };
                    let e = a + x;
                    if x >= 0.0 {
                        p = e
                    } else {
                        q = e
                    }
                    let (ya, yb) = (y(a), y(e));
                    let c = ser.get(j).map_or(ctx.accent, |s| s.ptc(i));
                    let part = hits::hv(&cd, i, j).map(|h0| {
                        let h = match h0 {
                            Some(h) if o.pct => {
                                let t = sum_abs.get(i).copied().unwrap_or(0.0);
                                if t != 0.0 { h / t } else { 0.0 }
                            }
                            h => h.unwrap_or(0.0),
                        };
                        (h != 0.0).then(|| {
                            let yh = y(a + h);
                            (x0, ya.min(yh), gw, (ya - yh).abs().max(0.5))
                        })
                    });
                    hits::bar_mark(
                        cv,
                        ctx,
                        &cd,
                        i,
                        Some(j),
                        (x0, ya.min(yb), gw, (ya - yb).abs().max(0.5)),
                        c,
                        part,
                    );
                    if a != 0.0 && gap > 0.0 {
                        // the segment's base, on the one under it
                        let gy = if x >= 0.0 { ya - gap } else { ya };
                        cv.rect(x0, gy, gw, gap.min((ya - yb).abs()), ctx.bg, 1.0);
                    }
                    push(j, i, x0, gw, ya, yb);
                }
            } else {
                let (bw, pitch) = cluster(gw, m, ctx);
                for j in 0..m {
                    let Some(x) = val(j, i) else { continue };
                    let yv = y(x);
                    let c = ser.get(j).map_or(ctx.accent, |s| s.ptc(i));
                    let xj = x0 + j as f32 * pitch;
                    let part = hits::hv(&cd, i, j).map(|h| {
                        h.filter(|h| *h != 0.0).map(|h| {
                            let yh = y(h);
                            (xj, yh.min(y0), bw.max(0.5), (y0 - yh).abs().max(0.5))
                        })
                    });
                    hits::bar_mark(
                        cv,
                        ctx,
                        &cd,
                        i,
                        Some(j),
                        (xj, yv.min(y0), bw.max(0.5), (y0 - yv).abs().max(0.5)),
                        c,
                        part,
                    );
                    push(j, i, xj, bw, y0, yv);
                }
            }
        }
        for e in &errs {
            let (bw, pitch) = if o.stacked {
                (bands.bar, 0.0)
            } else {
                cluster(bands.bar, m, ctx)
            };
            let k = if o.stacked { 0.0 } else { e.j as f32 };
            for i in bands.shown() {
                let Some((x, u, d)) = err_at(e.j, i) else { continue };
                let c = l + bands.x(i) + k * pitch + bw / 2.0;
                whisker(
                    cv,
                    e,
                    c,
                    u.map(y),
                    d.map(y),
                    y(x),
                    (bw * 0.3).clamp(3.0, 16.0),
                    false,
                );
            }
        }
        draw_ref_lines(cv, ctx, &lines, &y, false, l, r, &tf, false);
        if !o.stacked && !o.pct {
            match &ta {
                Some(ta) => {
                    let (s, bar) = ta.bars(r - l, ip);
                    let a = l + 0.5 + bar / 2.0;
                    draw_trends(
                        cv,
                        &trend_fits(f, ser, bands.shown(), &|i| ta.at(i)),
                        &|t, v| (a + ((t - ta.lo) * s) as f32, y(v)),
                        tk.lo,
                        tk.hi,
                    );
                }
                None => draw_trends(
                    cv,
                    &trend_fits(f, ser, bands.shown(), &|i| i as f64),
                    &|t, v| (l + bands.mid(0) + t as f32 * bands.step, y(v)),
                    tk.lo,
                    tk.hi,
                ),
            }
        }
        axes::draw_labels(cv, ctx, &labels);
        if let Some(cl) = &cl {
            if ta.is_some() {
                let texts: Vec<String> = ticks.iter().map(|t| t.1.clone()).collect();
                axes::draw_cat_labels(
                    cv,
                    ctx,
                    cl,
                    &texts,
                    0..texts.len(),
                    crate::timeaxis::tick_room(&ticks, r - l),
                    ccolor,
                    &|k| l + ticks.get(k).map_or(0.0, |t| t.0),
                    bb,
                );
            } else {
                axes::draw_cat_labels(
                    cv,
                    ctx,
                    cl,
                    &cd.cats,
                    bands.shown(),
                    bands.step,
                    ccolor,
                    &|i| l + bands.mid(i),
                    bb,
                );
            }
        }
        if bands.scrolls() {
            let thick = if edge { axes::SCROLL_BARE } else { axes::SCROLL };
            let at = b.h - lb - x_th - thick;
            axes::scroll_bar(cv, ctx, false, edge, (l, r, at), &bands, (0.0, 0.0, b.w, b.h));
        }
        if x_th > 0.0 {
            let t = fit(ctx, &ctitle, r - l, px);
            tx(
                cv,
                ctx,
                (l + r) / 2.0,
                b.h - lb - px * 0.55,
                &t,
                px,
                f.x.title_color.unwrap_or(ctx.fg2),
                Anchor::Middle,
            );
        }
        if y_tw > 0.0 {
            let t = fit(ctx, &vtitle, bb - t0, px);
            tx_rot(
                cv,
                ctx,
                px * 0.7,
                (t0 + bb) / 2.0,
                &t,
                px,
                f.y.title_color.unwrap_or(ctx.fg2),
                Anchor::Middle,
                -90.0,
            );
        }
    } else {
        let y_tw = if ctitle.is_empty() { 0.0 } else { px * 1.5 };
        let x_th = if vtitle.is_empty() { 0.0 } else { px * 1.5 };
        let t0 = lt + 8.0;
        let bb = b.h - lb - x_th - if f.y.show { 22.0 } else { 2.0 };
        if bb - t0 < 8.0 {
            return;
        }
        cv.plot_bottom = Some(bb);
        // a continuous date axis runs down, the earliest date on top, labelled at its ticks
        let ta = TimeAxis::of(&cd, &ds.cols, f);
        let (bands, ticks, ta_at) = match &ta {
            Some(ta) => {
                let (s, bar) = ta.bars(bb - t0, ip);
                let lh = line_h(cpx);
                let a = 0.5 + bar / 2.0;
                let ticks = ta.ticks(ctx, bb - t0, a, s, cpx, &|_| lh * 1.6);
                (Bands::time(ta, bb - t0, ip), ticks, Some((a, s)))
            }
            // the categories from the reader's first one (#35)
            None => (
                Bands::laid(n, bb - t0, ip, minw, fluent2_bars(ctx)).scroll_to(ctx.scrolled_to()),
                Vec::new(),
                None,
            ),
        };
        let cw = if f.x.show {
            let widest = match ta {
                Some(_) => ticks.iter().map(|t| tw(ctx, &t.1, cpx)).fold(0.0f32, f32::max),
                None => cd
                    .cats
                    .iter()
                    .take(400)
                    .map(|c| tw(ctx, c, cpx))
                    .fold(0.0f32, f32::max),
            };
            (widest + 4.4).min(b.w * f.x.max_margin.unwrap_or(axes::MAX_MARGIN))
        } else {
            0.0
        };
        let l = y_tw + if f.x.show { cw + 9.5 } else { 2.0 };
        let scroll = if bands.scrolls() { axes::SCROLL } else { 0.0 };
        // the room outside the bars' ends for their labels
        let reserve_for = |tk: &Ticks| -> f32 {
            if !any_out {
                return 0.0;
            }
            let unit = axes::label_unit(tk, f.y.units);
            let mut w = 0.0f32;
            for j in 0..m {
                if styles.get(j).is_some_and(|s| s.show) && pos_of(j) == LabelPos::OutsideEnd {
                    for i in bands.shown() {
                        w = w.max(tw(ctx, &lab_text(j, i, unit), lpx_of(j)));
                    }
                }
            }
            w + 19.0
        };
        let mut r = b.w - scroll - 12.0;
        let mut tk = ticks_for(r - l);
        let mut tl = labels_of(&tk);
        for _ in 0..2 {
            let last = tw(ctx, tl.last().map(String::as_str).unwrap_or(""), vpx) / 2.0;
            r = b.w - scroll - last.max(2.0);
            let res = reserve_for(&tk);
            tk = ticks_for(r - l - res);
            tl = labels_of(&tk);
        }
        let res = reserve_for(&tk);
        let xr = r - res;
        if xr - l < 8.0 {
            return;
        }
        let x = |v: f64| l + tk.f(v) * (xr - l);
        let every_t = (((tl.iter().map(|t| tw(ctx, t, vpx)).fold(0.0f32, f32::max) + vpx)
            / ((xr - l) / (tl.len().max(2) - 1) as f32))
            .ceil() as usize)
            .max(1);
        for (k, t) in tk.ticks.iter().enumerate() {
            if f.y.gridlines {
                let (gc, gw, gd) = grid_of(&f.y, ctx);
                cv.line(x(*t), t0, x(*t), bb, gc, gw, gd);
            }
            if k % every_t == 0
                && let Some(s) = tl.get(k).filter(|s| !s.is_empty() && !f.y.bare)
            {
                tx(
                    cv,
                    ctx,
                    x(*t),
                    bb + 2.3 + line_h(vpx) / 2.0,
                    s,
                    vpx,
                    vcolor,
                    Anchor::Middle,
                );
            }
        }
        let tf: Box<dyn Fn(f64) -> String> = if o.pct {
            Box::new(&pct_tf)
        } else {
            tick_fmt(&tk, &vcol, ctx, f.y.units)
        };
        // the lines behind the data, under the bars (R53)
        draw_ref_lines(cv, ctx, &lines, &x, true, t0, bb, &tf, true);
        let unit = axes::label_unit(&tk, f.y.units);
        let x0 = x(tk.base);
        let mut push = |j: usize, i: usize, y: f32, h: f32, xa: f32, xb: f32| {
            let Some(st) = styles.get(j).filter(|s| s.show) else {
                return;
            };
            let lp = lpx_of(j);
            let t = lab_text(j, i, unit);
            let (left, right) = (xa.min(xb), xa.max(xb));
            let fwd = xb >= xa;
            let mut pos = pos_of(j);
            // a negative bar reaching the plot's left edge has no room beside it: the category
            // names are there, so its label goes inside its end (R50)
            if pos == LabelPos::OutsideEnd && !fwd && left - 7.5 - tw(ctx, &t, lp) < l {
                pos = LabelPos::InsideEnd;
            }
            let inside = pos != LabelPos::OutsideEnd;
            // a label outside a thin bar may use the gap to the next band (Desktop 2.158 labels
            // short bar charts whose bars are thinner than the text)
            let slots = if o.stacked { 1.0 } else { m.max(1) as f32 };
            let room = if inside { h } else { h.max(bands.step / slots) };
            if room < line_h(lp) * 0.7 {
                return;
            }
            // a clustered bar thinner than MIN_INSIDE_BAR has no inside label, whatever its size
            if inside && !o.stacked && h < MIN_INSIDE_BAR {
                return;
            }
            // a label that does not fit inside its bar is left out (Desktop 2.158)
            if inside && tw(ctx, &t, lp) > right - left - 4.0 {
                return;
            }
            if t.is_empty() {
                return;
            }
            let (lx, anchor) = match (pos, fwd) {
                (LabelPos::OutsideEnd, true) => (right + 7.5, Anchor::Start),
                (LabelPos::OutsideEnd, false) => (left - 7.5, Anchor::End),
                (LabelPos::InsideEnd, true) => (right - 6.0, Anchor::End),
                (LabelPos::InsideEnd, false) => (left + 6.0, Anchor::Start),
                (LabelPos::InsideCenter, _) => ((left + right) / 2.0, Anchor::Middle),
                (LabelPos::InsideBase, true) => (left + 6.0, Anchor::Start),
                (LabelPos::InsideBase, false) => (right - 6.0, Anchor::End),
            };
            // a conditional label colour (labels.color by rule) first
            let own = ser.get(j).and_then(|s| s.lpts.get(i).copied().flatten());
            let color = if let Some(c) = own {
                c
            } else if inside && st.background.is_none() {
                axes::inside_color(st, ctx.bg)
            } else {
                st.color.unwrap_or(ctx.muted)
            };
            labels.push(Label {
                x: lx,
                y: y + h / 2.0,
                text: t,
                color,
                anchor,
                bg: st.background,
                px: lp,
            });
        };
        let gap = stack_gap(ctx);
        for i in bands.shown() {
            let y0 = t0 + bands.x(i);
            let gh = bands.bar;
            if o.stacked {
                let (mut p, mut q) = (0.0, 0.0);
                for j in 0..m {
                    let Some(v) = val(j, i).filter(|x| *x != 0.0) else {
                        continue;
                    };
                    let a = if v >= 0.0 { p } else { q };
                    let e = a + v;
                    if v >= 0.0 {
                        p = e
                    } else {
                        q = e
                    }
                    let (xa, xb) = (x(a), x(e));
                    let c = ser.get(j).map_or(ctx.accent, |s| s.ptc(i));
                    let part = hits::hv(&cd, i, j).map(|h0| {
                        let h = match h0 {
                            Some(h) if o.pct => {
                                let t = sum_abs.get(i).copied().unwrap_or(0.0);
                                if t != 0.0 { h / t } else { 0.0 }
                            }
                            h => h.unwrap_or(0.0),
                        };
                        (h != 0.0).then(|| {
                            let xh = x(a + h);
                            (xa.min(xh), y0, (xa - xh).abs().max(0.5), gh)
                        })
                    });
                    hits::bar_mark(
                        cv,
                        ctx,
                        &cd,
                        i,
                        Some(j),
                        (xa.min(xb), y0, (xa - xb).abs().max(0.5), gh),
                        c,
                        part,
                    );
                    if a != 0.0 && gap > 0.0 {
                        // the segment's base, on the one beside it
                        let gx = if v >= 0.0 { xa } else { xa - gap };
                        cv.rect(gx, y0, gap.min((xa - xb).abs()), gh, ctx.bg, 1.0);
                    }
                    push(j, i, y0, gh, xa, xb);
                }
            } else {
                let (bh, pitch) = cluster(gh, m, ctx);
                for j in 0..m {
                    let Some(v) = val(j, i) else { continue };
                    let xv = x(v);
                    let c = ser.get(j).map_or(ctx.accent, |s| s.ptc(i));
                    let yj = y0 + j as f32 * pitch;
                    let part = hits::hv(&cd, i, j).map(|h| {
                        h.filter(|h| *h != 0.0).map(|h| {
                            let xh = x(h);
                            (xh.min(x0), yj, (xh - x0).abs().max(0.5), bh.max(0.5))
                        })
                    });
                    hits::bar_mark(
                        cv,
                        ctx,
                        &cd,
                        i,
                        Some(j),
                        (xv.min(x0), yj, (xv - x0).abs().max(0.5), bh.max(0.5)),
                        c,
                        part,
                    );
                    push(j, i, yj, bh, x0, xv);
                }
            }
        }
        for e in &errs {
            let (bh, pitch) = if o.stacked {
                (bands.bar, 0.0)
            } else {
                cluster(bands.bar, m, ctx)
            };
            let k = if o.stacked { 0.0 } else { e.j as f32 };
            for i in bands.shown() {
                let Some((v, u, d)) = err_at(e.j, i) else { continue };
                let c = t0 + bands.x(i) + k * pitch + bh / 2.0;
                whisker(
                    cv,
                    e,
                    c,
                    u.map(x),
                    d.map(x),
                    x(v),
                    (bh * 0.3).clamp(3.0, 16.0),
                    true,
                );
            }
        }
        draw_ref_lines(cv, ctx, &lines, &x, true, t0, bb, &tf, false);
        if !o.stacked && !o.pct {
            match (&ta, ta_at) {
                (Some(ta), Some((a, s))) => draw_trends(
                    cv,
                    &trend_fits(f, ser, bands.shown(), &|i| ta.at(i)),
                    &|t, v| (x(v), t0 + a + ((t - ta.lo) * s) as f32),
                    tk.lo,
                    tk.hi,
                ),
                _ => draw_trends(
                    cv,
                    &trend_fits(f, ser, bands.shown(), &|i| i as f64),
                    &|t, v| (x(v), t0 + bands.mid(0) + t as f32 * bands.step),
                    tk.lo,
                    tk.hi,
                ),
            }
        }
        axes::draw_labels(cv, ctx, &labels);
        if f.x.show && ta.is_some() {
            for (at, label) in &ticks {
                let t = fit(ctx, label, (cw - 4.0).max(cpx), cpx);
                tx(cv, ctx, l - 9.5, t0 + at, &t, cpx, ccolor, Anchor::End);
            }
        } else if f.x.show {
            let lh = line_h(cpx);
            let every = ((lh * 0.8 / bands.step).ceil() as usize).max(1);
            let mut i = bands.from;
            while i < bands.shown().end {
                let t = fit(
                    ctx,
                    cd.cats.get(i).map(String::as_str).unwrap_or(""),
                    (cw - 4.0).max(cpx),
                    cpx,
                );
                tx(cv, ctx, l - 9.5, t0 + bands.mid(i), &t, cpx, ccolor, Anchor::End);
                i += every;
            }
        }
        if bands.scrolls() {
            let strip = (t0, bb, b.w - axes::SCROLL);
            axes::scroll_bar(cv, ctx, true, false, strip, &bands, (0.0, 0.0, b.w, b.h));
        }
        if x_th > 0.0 {
            let t = fit(ctx, &vtitle, xr - l, px);
            tx(
                cv,
                ctx,
                (l + xr) / 2.0,
                b.h - lb - px * 0.55,
                &t,
                px,
                f.y.title_color.unwrap_or(ctx.fg2),
                Anchor::Middle,
            );
        }
        if y_tw > 0.0 {
            let t = fit(ctx, &ctitle, bb - t0, px);
            tx_rot(
                cv,
                ctx,
                px * 0.7,
                (t0 + bb) / 2.0,
                &t,
                px,
                f.x.title_color.unwrap_or(ctx.fg2),
                Anchor::Middle,
                -90.0,
            );
        }
    }
}

// --- line / area / combo ---------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
pub struct LineOpts {
    pub area: bool,
    pub stacked: bool,
    pub pct: bool,
    pub combo: bool,
}

/// The value range a small multiple of kind `k` (the body kinds of `lib::draw_body`) draws on
/// its value axis, as its chart takes it from its data: columns and bars from zero, stacked
/// ones by their stacks, lines and areas over their values. `None` for 100 % charts (always 0
/// to 1) and combos (two axes), which keep their own scale.
pub(crate) fn panel_range(ds: &Dataset, f: &Fmt, ctx: &Ctx<'_>, k: &str) -> Option<(f64, f64)> {
    let (bars, stacked) = match k {
        "col" | "bar" => (true, false),
        "colS" | "barS" => (true, true),
        "line" | "area" => (false, false),
        "areaS" => (false, true),
        _ => return None,
    };
    let cd = chart_data(
        ds,
        ctx,
        Some(f),
        bars,
        if bars { MAX_SCROLLED_CATEGORIES } else { 400 },
    );
    let list: Vec<&Series> = cd.series.iter().filter(|s| !s.y2).collect();
    if list.is_empty() || cd.cats.is_empty() {
        return None;
    }
    Some(range(&list, cd.cats.len(), stacked, bars))
}

fn range(list: &[&Series], n: usize, stacked: bool, zero: bool) -> (f64, f64) {
    let (mut lo, mut hi) = if zero {
        (0.0f64, 0.0f64)
    } else {
        (f64::INFINITY, f64::NEG_INFINITY)
    };
    for i in 0..n {
        let (mut p, mut q) = (0.0, 0.0);
        for se in list {
            let Some(x) = se.vals.get(i).copied().flatten() else {
                continue;
            };
            if stacked {
                if x >= 0.0 { p += x } else { q += x }
            } else {
                hi = hi.max(x);
                lo = lo.min(x);
            }
        }
        if stacked {
            hi = hi.max(p);
            lo = lo.min(q);
        }
    }
    if hi < lo || !hi.is_finite() || !lo.is_finite() {
        return (0.0, 1.0);
    }
    // a line axis is the data range made nice (axes::scale), not widened to zero: Power BI
    // Desktop 2.160.1151.0 started lines from 30, 45, 60 and 125 (to 100, 168 and 285) above zero
    (lo, hi)
}

/// Whether a combo's line values are drawn on the columns' axis (no secondary axis): the
/// secondary axis is turned off without a range of its own, or the two domains overlap on at
/// least a tenth of their union. Desktop 2.158 draws a line of the columns' magnitude (even with
/// another format string, e.g. signed) on the primary axis, and gives a line of another
/// magnitude its own axis. Desktop 2.160.1151.0 drew a line whose `secShow` is false on the
/// columns' axis, but kept its own scale, hidden, when `secStart` or `secEnd` is set.
fn merge_axes(f: &Fmt, l: (f64, f64), r: (f64, f64)) -> bool {
    if f.raw.get("y2_axis").and_then(|a| a.get("show")) == Some(&Value::Bool(false)) {
        return f.y2.min.is_none() && f.y2.max.is_none();
    }
    let union = l.1.max(r.1) - l.0.min(r.0);
    let overlap = l.1.min(r.1) - l.0.max(r.0);
    union.is_finite() && union > 0.0 && overlap >= union * 0.1
}

/// A line, area or combo chart's categories × series. It reads up to
/// [`MAX_SCROLLED_CATEGORIES`] categories, which it scrolls over a categorical axis and lays out
/// whole over a continuous one; a window of points reduced over a continuous axis
/// (`data.categories.sampled`, `bicraft_render::continuous_keep`) up to
/// [`crate::sampling::MAX_POINTS`], the whole axis' range.
fn line_data(ds: &Dataset, f: &Fmt, ctx: &Ctx<'_>) -> ChartData {
    let mut cd = chart_data(ds, ctx, Some(f), false, MAX_SCROLLED_CATEGORIES);
    crate::timeaxis::clip_to_range(&mut cd, &ds.cols, f);
    cd
}

pub fn line_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, o: LineOpts) {
    use crate::axes::{self, Bands, Label, LabelPos, line_h};
    let mut cd = line_data(ds, f, ctx);
    let n = cd.cats.len();
    if cd.series.is_empty() || n == 0 {
        return blank_visual(cv, ctx, b, ICON_LINE);
    }
    let px = ctx.chart_px;
    if want_legend(f, &cd)
        && side_legend(
            cv,
            ctx,
            f,
            &items(&cd.series),
            &cd.legend_name,
            b,
            false,
            |cv, b, f| line_chart(cv, ds, b, f, ctx, o),
        )
    {
        return;
    }
    let (lt, lb) = if want_legend(f, &cd) {
        place_legend(cv, ctx, f, &items(&cd.series), &cd.legend_name, b)
    } else {
        (0.0, 0.0)
    };
    // which series are columns (combo) and which are lines
    let mut is_col: Vec<bool> = vec![false; cd.series.len()];
    if o.combo {
        is_col = cd.series.iter().map(|s| !s.y2).collect();
        let lines_n = is_col.iter().filter(|c| !**c).count();
        let cols_n = is_col.len() - lines_n;
        if lines_n == 0
            && cols_n > 1
            && cd.legend_name.is_empty()
            && let Some(last) = is_col.iter().rposition(|c| *c)
            && let Some(c) = is_col.get_mut(last)
        {
            *c = false;
        }
    }
    // A combo highlighted by another visual draws its lines through the highlighted values only,
    // on an axis of those values, passing over the blank ones; the full lines are not drawn
    // (Power BI Desktop 2.161.851.0, 2026-12-18, docs/render.md "Highlights in ribbon charts,
    // combo lines and pies").
    let mut joined = vec![false; cd.series.len()];
    if o.combo {
        for (j, se) in cd.series.iter_mut().enumerate() {
            if is_col.get(j) == Some(&false)
                && let Some(h) = se.hvals.take()
            {
                se.vals = h;
                if let Some(x) = joined.get_mut(j) {
                    *x = true;
                }
            }
        }
    }
    // stacked areas: each series between the running totals (100 %: shares)
    if o.area && o.stacked {
        let line_idx: Vec<usize> = (0..cd.series.len())
            .filter(|i| !is_col.get(*i).copied().unwrap_or(false))
            .collect();
        let tot: Vec<f64> = (0..n)
            .map(|i| {
                line_idx
                    .iter()
                    .map(|j| {
                        cd.series
                            .get(*j)
                            .and_then(|s| s.vals.get(i).copied().flatten())
                            .unwrap_or(0.0)
                            .abs()
                    })
                    .sum()
            })
            .collect();
        let mut acc = vec![0.0f64; n];
        for j in line_idx {
            let Some(se) = cd.series.get_mut(j) else { continue };
            let base = acc.clone();
            se.vals = se
                .vals
                .iter()
                .enumerate()
                .map(|(i, x)| {
                    x.map(|x| {
                        let t = tot.get(i).copied().unwrap_or(0.0);
                        base.get(i).copied().unwrap_or(0.0)
                            + if o.pct {
                                if t != 0.0 { x / t } else { 0.0 }
                            } else {
                                x
                            }
                    })
                })
                .collect();
            acc = se
                .vals
                .iter()
                .enumerate()
                .map(|(i, y)| y.unwrap_or(base.get(i).copied().unwrap_or(0.0)))
                .collect();
            se.base = Some(base);
        }
    }
    let col_s: Vec<&Series> = cd
        .series
        .iter()
        .zip(&is_col)
        .filter(|(_, c)| **c)
        .map(|(s, _)| s)
        .collect();
    let line_s: Vec<&Series> = cd
        .series
        .iter()
        .zip(&is_col)
        .filter(|(_, c)| !**c)
        .map(|(s, _)| s)
        .collect();
    let left_s: Vec<&Series> = if col_s.is_empty() {
        line_s.clone()
    } else {
        col_s.clone()
    };
    let mut dual = !col_s.is_empty() && !line_s.is_empty();
    let vpx = f.y.px.unwrap_or(px);
    let cpx = f.x.px.unwrap_or(px);
    let rpx = f.y2.px.unwrap_or(vpx);
    let left_owned: Vec<Series> = left_s.iter().map(|s| (*s).clone()).collect();
    let lines = if o.pct {
        Vec::new()
    } else {
        ref_values(f, &left_owned)
    };
    let (mut l0, mut h0) = if o.pct {
        (0.0, 1.0)
    } else {
        range(
            &left_s,
            n,
            o.stacked && !col_s.is_empty() && !o.area,
            !col_s.is_empty(),
        )
    };
    // an area keeps BIcraft's earlier reading, from zero when its smallest value is under half its
    // largest (Desktop's area axis was not compared; its line axis is not widened, see `range`)
    if o.area && l0 >= 0.0 && l0 <= h0 * 0.5 {
        l0 = 0.0;
    }
    for l in &lines {
        l0 = l0.min(l.x);
        h0 = h0.max(l.x);
    }
    let (mut r0, mut r1) = range(&line_s, n, false, false);
    // error bars on the lines and on a combo chart's columns (not on stacked or 100 % areas);
    // a stacked column's at the top of its segment, as on a stacked column chart
    let (errs, col_errs): (Vec<ErrStyle>, Vec<ErrStyle>) = if o.area && o.stacked {
        (Vec::new(), Vec::new())
    } else {
        err_styles(f, &cd.series, ctx)
            .into_iter()
            .partition(|e| !is_col.get(e.j).copied().unwrap_or(false))
    };
    if col_s.is_empty() {
        err_range(&errs, &cd.series, &mut l0, &mut h0);
    } else {
        err_range(&errs, &cd.series, &mut r0, &mut r1);
    }
    let col_err = |j: usize, i: usize| -> Option<(f64, Option<f64>, Option<f64>)> {
        let at = |k: usize| cd.series.get(k).and_then(|s| s.vals.get(i).copied().flatten());
        let (u, d) = *cd.series.get(j)?.err.get(i)?;
        let x = at(j)?;
        if !o.stacked {
            return Some((x, u, d));
        }
        if x == 0.0 {
            return None;
        }
        let base: f64 = (0..j)
            .filter(|k| is_col.get(*k).copied().unwrap_or(false))
            .filter_map(at)
            .filter(|y| (*y >= 0.0) == (x >= 0.0))
            .sum();
        let top = base + x;
        Some((top, u.map(|b| top + b - x), d.map(|b| top + b - x)))
    };
    for e in &col_errs {
        for i in 0..n {
            let Some((_, u, d)) = col_err(e.j, i) else {
                continue;
            };
            for x in [u, d].into_iter().flatten() {
                l0 = l0.min(x);
                h0 = h0.max(x);
            }
        }
    }
    // anomalies: a plain line chart's one series (Power BI offers none with a legend, columns,
    // stacks or several values)
    let anom = if o.stacked || o.pct || o.area || !col_s.is_empty() || !cd.legend_name.is_empty() {
        None
    } else {
        anomalies(f, &cd.series, ctx).filter(|a| !cd.series.get(a.j).is_some_and(|s| s.y2))
    };
    if let Some(a) = &anom {
        anomaly_range(a, &mut l0, &mut h0);
    }
    // small multiples share one scale
    if !o.pct
        && let Some((a, z)) = f.y.shared
    {
        l0 = l0.min(a);
        h0 = h0.max(z);
    }
    // one value axis for both when the line values share the columns' format and range
    if dual && !o.pct && merge_axes(f, (l0, h0), (r0, r1)) {
        dual = false;
        l0 = l0.min(r0);
        h0 = h0.max(r1);
    }
    let Some(lf) = left_s.first() else { return };
    let lcol = lf.col.cf();
    let rcol = line_s.first().map(|s| s.col.cf()).unwrap_or_default();
    let pctf = pct_fmt(ctx);
    let left_ticks =
        |len: f32| -> Ticks { axes::scale(l0, h0, len, true, vpx, if o.pct { None } else { Some(&f.y) }) };
    let right_ticks = |len: f32| -> Ticks { axes::secondary(r0, r1, len, rpx, Some(&f.y2)) };
    let left_labels = |tk: &Ticks| -> Vec<String> {
        let tf: Box<dyn Fn(f64) -> String> = if o.pct {
            Box::new(pct_fmt(ctx))
        } else {
            tick_fmt(tk, &lcol, ctx, f.y.units)
        };
        tk.ticks
            .iter()
            .map(|t| if f.y.show { tf(*t) } else { String::new() })
            .collect()
    };
    // the secondary axis has its own toggle (`secShow`): Desktop 2.160.1151.0 draws it on a combo
    // whose primary value axis is hidden (`valueAxis.show` false)
    let show_r = dual && f.y2.show;
    let right_labels = |tk: &Ticks| -> Vec<String> {
        if !show_r {
            return Vec::new();
        }
        let tf = tick_fmt(tk, &rcol, ctx, f.y2.units.or(f.y.units));
        tk.ticks.iter().map(|t| tf(*t)).collect()
    };
    let all: Vec<&Series> = cd.series.iter().collect();
    let styles = axes::label_styles(f, &all);
    let col_idx: Vec<usize> = (0..cd.series.len())
        .filter(|i| is_col.get(*i).copied().unwrap_or(false))
        .collect();
    let line_idx: Vec<usize> = (0..cd.series.len())
        .filter(|i| !is_col.get(*i).copied().unwrap_or(false))
        .collect();
    let line_cols: Vec<Option<usize>> = line_idx
        .iter()
        .map(|j| cd.series.get(*j).and_then(|s| s.j))
        .collect();
    let lstyles = axes::line_styles(f, &all, &line_cols);
    let col_out = col_idx.iter().any(|j| {
        styles
            .get(*j)
            .is_some_and(|s| s.show && s.pos.is_none_or(|p| p == LabelPos::OutsideEnd) && !o.stacked)
    });
    let line_lab = line_idx.iter().any(|j| styles.get(*j).is_some_and(|s| s.show));
    let ctitle = axis_title(&f.x, &cd.cat_name);
    let yfb = if !cd.legend_name.is_empty() {
        lf.col.name.clone()
    } else {
        left_s
            .iter()
            .take(3)
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
            .join(" and ")
    };
    let ytitle = axis_title(&f.y, &yfb);
    let x_th = if ctitle.is_empty() { 0.0 } else { px * 1.5 };
    let y_tw = if ytitle.is_empty() { 0.0 } else { px * 1.5 };
    let lpx = px;
    let lh = line_h(lpx);
    let t0 = lt
        + if f.y.show { line_h(vpx) / 2.0 + 2.5 } else { 4.0 }
        + if line_lab && col_idx.is_empty() { lh } else { 0.0 };
    let reserve = if col_out { lh + 8.0 } else { 0.0 };
    let ch = (b.h - lt - lb).max(1.0);
    // a continuous date axis: points at their dates from edge to edge, 10.5 px in, or columns
    // at their dates (combo)
    let ip = axes::inner_pad(f);
    let ta = TimeAxis::of(&cd, &ds.cols, f);
    let cont = ta.is_some() && col_s.is_empty();
    // where the first date sits and the px per day: (a, s), date t at l + a + (t - lo) * s
    let tmap = |l: f32, r: f32| -> Option<(f32, f64)> {
        let ta = ta.as_ref()?;
        Some(if cont {
            (10.5, f64::from((r - l - 21.0).max(1.0)) / (ta.hi - ta.lo))
        } else {
            let (s, bar) = ta.bars(r - l, ip);
            (0.5 + bar / 2.0, s)
        })
    };
    let mut ticks: Vec<(f32, String)> = Vec::new();
    let minw = axes::min_cat(f);
    // two passes: tick labels' width → plot width → category labels → plot height → ticks
    let mut bb = b.h - lb - x_th - 22.5;
    let mut tk_l = left_ticks(bb - t0 - reserve);
    let mut tl_l = left_labels(&tk_l);
    let mut tk_r = dual.then(|| right_ticks(bb - t0));
    let mut tl_r = tk_r.as_ref().map(right_labels).unwrap_or_default();
    // series labels at the end (or the start) of each line: their room beside the plot
    let ends = end_labels(f, ctx, &cd.series, &line_idx);
    // never more than a third of the visual
    let end_w = ends.as_ref().map_or(0.0, |e| e.width.min(b.w / 3.0));
    let end_left = ends.as_ref().is_some_and(|e| e.left);
    let (mut l, mut r) = (0.0f32, b.w);
    let mut bands = Bands::new(n, 1.0, ip, minw);
    let mut cl = None;
    for _ in 0..2 {
        l = y_tw
            + if end_left { end_w } else { 0.0 }
            + if f.y.show {
                tl_l.iter().map(|t| tw(ctx, t, vpx)).fold(0.0f32, f32::max) + 10.0
            } else {
                2.0
            };
        r =
            b.w - if show_r {
                tl_r.iter().map(|t| tw(ctx, t, rpx)).fold(0.0f32, f32::max) + 10.0
            } else if ta.is_some() {
                // a continuous date axis keeps 13 px on the right (Desktop 2.158)
                13.0
            } else if col_s.is_empty() && !bands.scrolls() {
                // a line that scrolls its categories keeps a column chart's plot: Desktop
                // 2.161.851.0 drew both 236 px wide in 300 px charts
                px * 0.6
            } else {
                0.0
            } - if end_left { 0.0 } else { end_w };
        // the categories from the reader's first one (#35); lines and areas scroll past the
        // least category width as columns do (Power BI Desktop 2.161.851.0: a 300 px line chart
        // of 100 to 1,000 text categories showed 10 or 11 and a scroll bar, docs/render.md
        // "Categories past the plot's width")
        bands = match &ta {
            Some(_) if cont => Bands::new(n, 1.0, ip, 0.0),
            Some(ta) => Bands::time(ta, r - l, ip),
            None => Bands::laid(n, r - l, ip, minw, fluent2_bars(ctx)),
        }
        .scroll_to(ctx.scrolled_to());
        let c = match (&ta, tmap(l, r)) {
            (Some(ta), Some((a, s))) => {
                ticks = ta.ticks(ctx, r - l, a, s, cpx, &|w| {
                    crate::timeaxis::label_room(ta, w, cpx)
                });
                let widest = ticks.iter().map(|t| tw(ctx, &t.1, cpx)).fold(0.0f32, f32::max);
                f.x.show.then(|| axes::tick_labels(cpx, widest))
            }
            _ => {
                let vis: Vec<String> = cd.cats.iter().skip(bands.from).take(bands.n).cloned().collect();
                f.x.show
                    .then(|| axes::cat_labels(ctx, &vis, bands.step, cpx, ch, f))
            }
        };
        let scroll = if !cont && bands.scrolls() {
            axes::SCROLL
        } else {
            0.0
        };
        bb = b.h - lb - x_th - scroll - c.as_ref().map_or(4.0, |c| c.h);
        cl = c;
        tk_l = left_ticks(bb - t0 - reserve);
        tl_l = left_labels(&tk_l);
        tk_r = dual.then(|| right_ticks(bb - t0));
        tl_r = tk_r.as_ref().map(right_labels).unwrap_or_default();
    }
    if r - l < 8.0 || bb - t0 - reserve < 8.0 {
        return;
    }
    cv.plot_bottom = Some(bb);
    let shown = if cont { 0..n } else { bands.shown() };
    let tm = tmap(l, r);
    // the distance between two categories (on a time axis: the smallest one)
    let band = match (&ta, tm) {
        (Some(ta), Some((_, s))) if cont => ((ta.gap * s) as f32).max(0.1),
        _ => bands.step,
    };
    let top_l = t0 + reserve;
    let yl = |x: f64| bb - tk_l.f(x) * (bb - top_l);
    let yr = |x: f64| match &tk_r {
        Some(tk) => bb - tk.f(x) * (bb - t0),
        None => yl(x),
    };
    let vcolor = f.y.color.unwrap_or(ctx.muted);
    for (k, t) in tk_l.ticks.iter().enumerate() {
        if f.y.gridlines {
            let (gc, gw, gd) = grid_of(&f.y, ctx);
            cv.line(l, yl(*t), r, yl(*t), gc, gw, gd);
        }
        if let Some(s) = tl_l.get(k).filter(|s| !s.is_empty() && !f.y.bare) {
            tx(cv, ctx, l - 10.0, yl(*t), s, vpx, vcolor, Anchor::End);
        }
    }
    let rf: Box<dyn Fn(f64) -> String> = if o.pct {
        Box::new(&pctf)
    } else {
        tick_fmt(&tk_l, &lcol, ctx, f.y.units)
    };
    // the lines behind the data, under the columns, areas and lines (R53)
    draw_ref_lines(cv, ctx, &lines, &yl, false, l, r, &rf, true);
    if let Some(tk) = &tk_r {
        let rcolor = f.y2.color.unwrap_or(vcolor);
        for (k, t) in tk.ticks.iter().enumerate() {
            if let Some(s) = tl_r.get(k).filter(|s| !s.is_empty()) {
                // Desktop marks the secondary axis' ticks with 6 px strokes inside the plot
                // while the value axis gridlines show, whatever the labels' colour; none
                // without them (Desktop 2.160.1151.0)
                if f.y.gridlines {
                    cv.line(r - 6.0, yr(*t), r, yr(*t), ctx.grid, 1.0, None);
                }
                tx(cv, ctx, r + 9.0, yr(*t), s, rpx, rcolor, Anchor::Start);
            }
        }
    }
    let xi = |i: usize| match (&ta, tm) {
        (Some(ta), Some((a, s))) if cont => l + a + ((ta.at(i) - ta.lo) * s) as f32,
        _ => l + bands.mid(i),
    };
    // lines join their points in time order
    let order: Vec<usize> = match &ta {
        Some(ta) => ta.order().into_iter().filter(|i| shown.contains(i)).collect(),
        None => shown.clone().collect(),
    };
    let mut labels: Vec<Label> = Vec::new();
    let unit_l = axes::label_unit(&tk_l, f.y.units);
    let unit_r = tk_r
        .as_ref()
        .map_or(unit_l, |t| axes::label_unit(t, f.y2.units.or(f.y.units)));
    if !col_s.is_empty() {
        let gw = bands.bar;
        let y0 = yl(tk_l.base);
        let m = col_s.len();
        for i in shown.clone() {
            let x0 = l + bands.x(i);
            let (mut p, mut q) = (0.0, 0.0);
            for (k, j) in col_idx.iter().enumerate() {
                let Some(se) = cd.series.get(*j) else { continue };
                let Some(x) = se.vals.get(i).copied().flatten() else {
                    continue;
                };
                let (bx, bw, ya, yb) = if o.stacked {
                    let a = if x >= 0.0 { p } else { q };
                    let e = a + x;
                    if x >= 0.0 {
                        p = e
                    } else {
                        q = e
                    }
                    (x0, gw, yl(a), yl(e))
                } else {
                    let (bw, pitch) = cluster(gw, m, ctx);
                    (x0 + k as f32 * pitch, bw, y0, yl(x))
                };
                let part = hits::hv(&cd, i, *j).map(|h| {
                    let base = if o.stacked {
                        if x >= 0.0 { p - x } else { q - x }
                    } else {
                        tk_l.base
                    };
                    h.filter(|h| *h != 0.0).map(|h| {
                        let (yh, yb0) = (yl(base + h), yl(base));
                        (bx, yb0.min(yh), bw.max(0.5), (yb0 - yh).abs().max(0.5))
                    })
                });
                hits::bar_mark(
                    cv,
                    ctx,
                    &cd,
                    i,
                    Some(*j),
                    (bx, ya.min(yb), bw.max(0.5), (ya - yb).abs().max(0.5)),
                    se.ptc(i),
                    part,
                );
                if let Some(st) = styles.get(*j).filter(|s| s.show) {
                    let t = axes::label_text(x, &se.col.cf(), st, unit_l, ctx);
                    let (top_y, base_y) = (ya.min(yb), ya.max(yb));
                    let pos = st.pos.unwrap_or(if o.stacked {
                        LabelPos::InsideCenter
                    } else {
                        LabelPos::OutsideEnd
                    });
                    let inside = pos != LabelPos::OutsideEnd;
                    let least = if o.stacked {
                        axes::min_segment(st, lpx)
                    } else {
                        lh * 0.85
                    };
                    if inside && base_y - top_y < least {
                        continue;
                    }
                    let t = if inside {
                        fit(ctx, &t, bw - INSIDE_MARGIN, lpx)
                    } else {
                        t
                    };
                    let ly = match pos {
                        LabelPos::OutsideEnd => top_y - 9.0,
                        LabelPos::InsideEnd => top_y + lh / 2.0 + 5.4,
                        LabelPos::InsideCenter => (top_y + base_y) / 2.0,
                        LabelPos::InsideBase => base_y - 12.5,
                    };
                    labels.push(Label {
                        x: bx + bw / 2.0,
                        y: ly,
                        text: t,
                        color: if let Some(c) = se.lpts.get(i).copied().flatten() {
                            c
                        } else if inside {
                            axes::inside_color(st, ctx.bg)
                        } else {
                            st.color.unwrap_or(ctx.muted)
                        },
                        anchor: Anchor::Middle,
                        bg: st.background,
                        px: lpx,
                    });
                }
            }
        }
        // the columns' error bars, over the columns and under the lines
        for e in &col_errs {
            let (bw, pitch) = if o.stacked { (gw, 0.0) } else { cluster(gw, m, ctx) };
            let k = if o.stacked {
                0.0
            } else {
                col_idx.iter().position(|c| *c == e.j).unwrap_or(0) as f32
            };
            for i in shown.clone() {
                let Some((x, u, d)) = col_err(e.j, i) else {
                    continue;
                };
                let c = l + bands.x(i) + k * pitch + bw / 2.0;
                whisker(
                    cv,
                    e,
                    c,
                    u.map(yl),
                    d.map(yl),
                    yl(x),
                    (bw * 0.3).clamp(3.0, 16.0),
                    false,
                );
            }
        }
    }
    // areas first, then lines over them
    for pass in 0..2 {
        for j in &line_idx {
            let Some(se) = cd.series.get(*j) else { continue };
            let ls = lstyles.get(*j).copied().unwrap_or(axes::LineStyle {
                width: 2.0,
                dash: None,
                marker: None,
                marker_color: None,
                show: true,
                curve: axes::Curve::Linear,
            });
            let y = |x: f64| if dual { yr(x) } else { yl(x) };
            let base_y = if dual {
                yr(tk_r.as_ref().map_or(0.0, |t| t.base))
            } else {
                yl(tk_l.base)
            };
            let mut segs: Vec<Vec<(f32, f32, usize)>> = Vec::new();
            let mut cur = Vec::new();
            let join = joined.get(*j).copied().unwrap_or(false);
            for &i in &order {
                match se.vals.get(i).copied().flatten() {
                    Some(x) => cur.push((xi(i), y(x), i)),
                    None if join => {}
                    None => {
                        if !cur.is_empty() {
                            segs.push(std::mem::take(&mut cur));
                        }
                    }
                }
            }
            if !cur.is_empty() {
                segs.push(cur);
            }
            // this line's error bars: the band under the lines, the whiskers over them
            if let Some(e) = errs.iter().find(|e| e.j == *j) {
                for sg in &segs {
                    let at = |p: &(f32, f32, usize)| se.err.get(p.2).copied().unwrap_or((None, None));
                    if pass == 0 && e.band {
                        let pts: Vec<(f32, f32, f32)> = sg
                            .iter()
                            .map(|p| {
                                let (u, d) = at(p);
                                (p.0, u.map_or(p.1, y), d.map_or(p.1, y))
                            })
                            .collect();
                        err_band(cv, e, &pts);
                    }
                    if pass == 1 && (e.bar || e.caps) {
                        for p in sg {
                            let (u, d) = at(p);
                            let cap = (band * 0.3).clamp(3.0, 12.0);
                            whisker(cv, e, p.0, u.map(y), d.map(y), p.1, cap, false);
                        }
                    }
                }
            }
            // this line's expected range (under the lines)
            if pass == 0
                && let Some(a) = anom.as_ref().filter(|a| a.j == *j)
            {
                for sg in &segs {
                    let pts: Vec<(f32, f32, f32)> = sg
                        .iter()
                        .filter_map(|p| {
                            let e = a.est.get(p.2).copied().flatten()?;
                            Some((p.0, y(e.high), y(e.low)))
                        })
                        .collect();
                    anomaly_band(cv, a, &pts);
                }
            }
            for sg in &segs {
                let pts: Vec<(f32, f32)> = sg.iter().map(|p| (p.0, p.1)).collect();
                // the line's shape (`lineChartType`), its area following it
                let pts = axes::curve_points(&pts, ls.curve);
                if pass == 0 && o.area {
                    let mut poly_pts = pts.clone();
                    match &se.base {
                        Some(base) => {
                            for p in sg.iter().rev() {
                                poly_pts.push((p.0, y(base.get(p.2).copied().unwrap_or(0.0))));
                            }
                            cv.polygon(&poly_pts, se.color, 0.4);
                        }
                        None => {
                            if let (Some(last), Some(first)) = (pts.last(), pts.first()) {
                                poly_pts.push((last.0, base_y));
                                poly_pts.push((first.0, base_y));
                            }
                            // a lone area: Desktop 2.161.732.0 fills it at 40 % under Fluent 2,
                            // as it fills stacked areas (docs/render.md *Fluent 2 details*)
                            let a = if fluent2_bars(ctx) { 0.4 } else { 0.3 };
                            cv.polygon(&poly_pts, se.color, a);
                        }
                    }
                }
                if pass == 1 {
                    if !ls.show {
                    } else if pts.len() == 1 {
                        if let Some(p) = pts.first() {
                            cv.circle(p.0, p.1, ls.width * 1.4, Some((se.color, 1.0)), None);
                        }
                    } else if let Some(p) = poly(&pts, false) {
                        cv.stroke(&p, se.color, 1.0, ls.width, ls.dash);
                    }
                    if let Some(mr) = ls.marker {
                        for p in sg {
                            let a = ctx.ix.alpha(&hits::cd_point(&cd, Some(p.2), Some(*j)));
                            cv.circle(
                                p.0,
                                p.1,
                                mr * 0.8,
                                Some((ls.marker_color.unwrap_or(se.color), a)),
                                None,
                            );
                        }
                    }
                    // the anomalies, over the line
                    if let Some(a) = anom.as_ref().filter(|a| a.j == *j) {
                        for p in sg {
                            if a.est.get(p.2).copied().flatten().is_some_and(|e| e.anomaly) {
                                anomaly_marker(cv, a, p.0, p.1);
                            }
                        }
                    }
                    // every point is clickable and has its tooltip (a disc around it)
                    if ctx.ix.on() {
                        for p in sg {
                            let pt = hits::cd_point(&cd, Some(p.2), Some(*j));
                            let shape = hits::HitShape::Circle {
                                cx: p.0,
                                cy: p.1,
                                r: 7.0,
                            };
                            let m = cd.series.get(*j).and_then(|se| se.src);
                            let action = ctx.ix.select_value(&pt, m);
                            // lines of measures (no legend, no columns, not stacked): Desktop's
                            // tooltip heads with the category and lists every line
                            if cd.li.is_none() && col_s.is_empty() && !o.stacked {
                                let (head, tip, marks) = hits::line_tip(&cd, p.2, ctx);
                                cv.hit(ctx.ix.hit(shape, action, tip).map(|mut h| {
                                    h.tip_head = head;
                                    h.tip_marks = marks;
                                    h
                                }));
                            } else {
                                let tip = hits::cd_tip(&cd, p.2, *j, ctx);
                                cv.hit(ctx.ix.hit(shape, action, tip));
                            }
                        }
                    }
                }
            }
            if pass == 1
                && let Some(st) = styles.get(*j).filter(|s| s.show)
                && !o.stacked
                && band > lpx * 2.0
            {
                let unit = if dual { unit_r } else { unit_l };
                for i in shown.clone() {
                    if let Some(x) = se.vals.get(i).copied().flatten() {
                        labels.push(Label {
                            x: xi(i),
                            y: y(x) - 9.0 - ls.marker.unwrap_or(0.0) * 0.5,
                            text: axes::label_text(x, &se.col.cf(), st, unit, ctx),
                            color: se
                                .lpts
                                .get(i)
                                .copied()
                                .flatten()
                                .or(st.color)
                                .unwrap_or(ctx.muted),
                            anchor: Anchor::Middle,
                            bg: st.background,
                            px: lpx,
                        });
                    }
                }
            }
        }
    }
    if let Some(e) = &ends {
        let y = |x: f64| if dual { yr(x) } else { yl(x) };
        let mut at: Vec<(f32, f32, &str, Rgb)> = Vec::new();
        for (j, name, color) in &e.items {
            let Some(se) = cd.series.get(*j) else { continue };
            let mut pts = order
                .iter()
                .filter_map(|&i| se.vals.get(i).copied().flatten().map(|x| (xi(i), y(x))));
            let p = if e.left { pts.next() } else { pts.next_back() };
            if let Some((x, yy)) = p {
                at.push((x, yy, name.as_str(), *color));
            }
        }
        // one line of text each: pushed apart downwards, then back up inside the plot
        at.sort_by(|a, b| a.1.total_cmp(&b.1));
        let lh = line_h(e.px);
        let mut prev = f32::MIN;
        for p in at.iter_mut() {
            p.1 = p.1.max(prev + lh);
            prev = p.1;
        }
        let over = prev - bb;
        if over > 0.0 {
            for p in at.iter_mut() {
                p.1 = (p.1 - over).max(t0);
            }
        }
        for (x, yy, name, color) in at {
            let (x, anchor) = if e.left {
                (x - 5.0, Anchor::End)
            } else {
                (x + 5.0, Anchor::Start)
            };
            tx(cv, ctx, x, yy, name, e.px, color, anchor);
        }
    }
    draw_ref_lines(cv, ctx, &lines, &yl, false, l, r, &rf, false);
    if !o.stacked && !o.pct && tk_l.log.is_none() {
        match (&ta, tm) {
            (Some(ta), Some((a, s))) => draw_trends(
                cv,
                &trend_fits(f, &left_owned, shown.clone(), &|i| ta.at(i)),
                &|t, v| (l + a + ((t - ta.lo) * s) as f32, yl(v)),
                tk_l.lo,
                tk_l.hi,
            ),
            _ => draw_trends(
                cv,
                &trend_fits(f, &left_owned, shown.clone(), &|i| i as f64),
                &|t, v| (xi(0) + t as f32 * band, yl(v)),
                tk_l.lo,
                tk_l.hi,
            ),
        }
    }
    axes::draw_labels(cv, ctx, &labels);
    if let Some(cl) = &cl {
        if ta.is_some() {
            let texts: Vec<String> = ticks.iter().map(|t| t.1.clone()).collect();
            axes::draw_cat_labels(
                cv,
                ctx,
                cl,
                &texts,
                0..texts.len(),
                crate::timeaxis::tick_room(&ticks, r - l),
                f.x.color.unwrap_or(ctx.muted),
                &|k| l + ticks.get(k).map_or(0.0, |t| t.0),
                bb,
            );
        } else {
            axes::draw_cat_labels(
                cv,
                ctx,
                cl,
                &cd.cats,
                shown,
                band,
                f.x.color.unwrap_or(ctx.muted),
                &xi,
                bb,
            );
        }
    }
    if !cont && bands.scrolls() {
        let at = b.h - lb - x_th - axes::SCROLL;
        axes::scroll_bar(cv, ctx, false, false, (l, r, at), &bands, (0.0, 0.0, b.w, b.h));
    }
    if x_th > 0.0 {
        let t = fit(ctx, &ctitle, r - l, px);
        tx(
            cv,
            ctx,
            (l + r) / 2.0,
            b.h - lb - px * 0.55,
            &t,
            px,
            f.x.title_color.unwrap_or(ctx.fg2),
            Anchor::Middle,
        );
    }
    if y_tw > 0.0 {
        let t = fit(ctx, &ytitle, bb - t0, px);
        tx_rot(
            cv,
            ctx,
            px * 0.7,
            (t0 + bb) / 2.0,
            &t,
            px,
            f.y.title_color.unwrap_or(ctx.fg2),
            Anchor::Middle,
            -90.0,
        );
    }
}

// --- waterfall, scatter (pie, donut, gauge, KPI, funnel, treemap: parts.rs) -----------------------------------------------------

/// Breakdown items a waterfall shows for each category before it sums the rest into one "Other"
/// step when `breakdown.maxBreakdowns` is not set: the five largest, as Desktop 2.161.732.0 drew
/// them (docs/render.md, *Third reading*).
const WATERFALL_BREAKDOWNS: usize = 5;
/// Most distinct breakdown items read per category (the rest join "Other").
const MAX_BREAKDOWN_ITEMS: usize = 1000;
/// A waterfall breakdown's "Other" step, whatever its sign (Desktop 2.161.732.0).
const WATERFALL_OTHER: Rgb = Rgb(0xFD, 0xCF, 0xB4);

/// One step of a breakdown: its item's name, its change and whether it is the "Other" step.
type BreakdownStep = (String, f64, bool);

/// Each breakdown item's value per category: by the item's index (the items in order of first
/// appearance, at most [`MAX_BREAKDOWN_ITEMS`]), and the value of the items past the cap.
type ItemSums = (std::collections::HashMap<usize, f64>, f64);

/// The breakdown's items (their values, in order of first appearance) and their sums per
/// category: rows `rows`, each category's index from its value in column `ci` by `cat`, item in
/// column `bi`, value in column `vi`; `n` categories.
fn item_sums<'a>(
    rows: impl Iterator<Item = &'a Vec<Value>>,
    cat: impl Fn(&Value) -> Option<usize>,
    (ci, bi, vi): (usize, usize, usize),
    n: usize,
) -> (Vec<Value>, Vec<ItemSums>) {
    let mut keys: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut items: Vec<Value> = Vec::new();
    let mut per: Vec<ItemSums> = vec![(std::collections::HashMap::new(), 0.0); n];
    for r in rows {
        let Some(i) = r.get(ci).and_then(&cat) else {
            continue;
        };
        let Some(x) = r.get(vi).and_then(fin).map(|x| x.clamp(-1e15, 1e15)) else {
            continue;
        };
        let Some((sums, over)) = per.get_mut(i) else {
            continue;
        };
        let item = r.get(bi).cloned().unwrap_or(Value::Null);
        let k = key_of(&item);
        let at = match keys.get(&k) {
            Some(at) => *at,
            None if items.len() < MAX_BREAKDOWN_ITEMS => {
                keys.insert(k, items.len());
                items.push(item);
                items.len() - 1
            }
            None => {
                *over += x;
                continue;
            }
        };
        *sums.entry(at).or_insert(0.0) += x;
    }
    (items, per)
}

/// The changes from category `was` to category `now` of each of `n` items (by index), largest
/// first by size, items without a change left out; the change of the items past the cap; and
/// whether the `max` largest leave an "Other" step.
fn item_changes(was: &ItemSums, now: &ItemSums, n: usize, max: usize) -> (Vec<(usize, f64)>, f64, bool) {
    let v = |m: &std::collections::HashMap<usize, f64>, k: usize| m.get(&k).copied().unwrap_or(0.0);
    // only the items of either category change, taken in their order
    let mut held: Vec<usize> = was
        .0
        .keys()
        .chain(now.0.keys())
        .copied()
        .filter(|k| *k < n)
        .collect();
    held.sort_unstable();
    held.dedup();
    let mut changes: Vec<(usize, f64)> = held
        .into_iter()
        .map(|k| (k, v(&now.0, k) - v(&was.0, k)))
        .filter(|e| e.1 != 0.0)
        .collect();
    changes.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let over = now.1 - was.1;
    let many = changes.len() > max || over != 0.0;
    (changes, over, many)
}

/// The breakdown's largest items a waterfall steps by (`waterfall.max_breakdowns`, the format's
/// `waterfall` object): 5 by default, 1 to [`MAX_BREAKDOWN_ITEMS`].
fn max_breakdowns(waterfall: &Value) -> usize {
    fin(crate::data::get(waterfall, "max_breakdowns")).map_or(WATERFALL_BREAKDOWNS, |m| {
        m.clamp(1.0, MAX_BREAKDOWN_ITEMS as f64) as usize
    })
}

/// The steps each category of a waterfall takes, as [`waterfall_chart`] draws them with a
/// breakdown: its items' changes from the previous category (the largest `max_breakdowns`, and an
/// "Other" step for the rest) and its own column; the categories in order of first appearance in
/// `data` (a visual's `data`: its `Category`, `Breakdown` and first value column), `waterfall`
/// the visual's `format.waterfall`. `None` without those columns. `visual.rows` cuts a
/// waterfall's windows of steps with it (#35).
pub fn waterfall_steps(data: &Value, waterfall: &Value) -> Option<Vec<usize>> {
    let cols = crate::data::arr(crate::data::get(data, "columns"));
    let role = |c: &Value| crate::data::role_class(crate::data::sk(c, "role"));
    let ci = cols.iter().position(|c| role(c) == crate::data::Rc::Cat)?;
    let bi = cols
        .iter()
        .position(|c| crate::data::sk(c, "role").eq_ignore_ascii_case("breakdown"))?;
    let vi = cols.iter().position(|c| role(c) == crate::data::Rc::Val)?;
    let rows: Vec<&Vec<Value>> = crate::data::arr(crate::data::get(data, "rows"))
        .iter()
        .filter_map(Value::as_array)
        .collect();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for r in &rows {
        let k = key_of(r.get(ci).unwrap_or(&Value::Null));
        let n = at.len();
        at.entry(k).or_insert(n);
    }
    let n = at.len();
    let (items, per) = item_sums(
        rows.iter().copied(),
        |x| at.get(&key_of(x)).copied(),
        (ci, bi, vi),
        n,
    );
    let max = max_breakdowns(waterfall);
    let mut out = vec![1];
    for w in per.windows(2) {
        let [was, now] = w else { continue };
        let (changes, _, many) = item_changes(was, now, items.len(), max);
        out.push(changes.len().min(max) + usize::from(many) + 1);
    }
    out.truncate(n);
    Some(out)
}

/// A waterfall's breakdown (its `Breakdown` well), as Desktop 2.161.732.0 draws it: for each
/// category after the first, the change of each breakdown item (the value column `vcol` summed
/// over the category's rows of that item) from the previous category, items without a change
/// left out, the `max` largest by size and the rest summed into one "Other" step, these steps in
/// decreasing order of their change (Other among them by its own). The first category has no
/// steps. `None` without a breakdown column.
fn waterfall_breakdown(
    ds: &Dataset,
    cd: &ChartData,
    vcol: Option<usize>,
    ctx: &Ctx<'_>,
    max: usize,
) -> Option<Vec<Vec<BreakdownStep>>> {
    let bi = ds
        .cols
        .iter()
        .position(|c| c.role.eq_ignore_ascii_case("breakdown"));
    let (Some(bi), Some(ci), Some(vi)) = (bi, cd.ci, vcol) else {
        return None;
    };
    if !cd.more.is_empty() {
        return None;
    }
    let bcf = ds.cols.get(bi).map(|c| c.cf());
    let at: std::collections::HashMap<String, usize> =
        cd.raw.iter().enumerate().map(|(i, x)| (key_of(x), i)).collect();
    let (items, per) = item_sums(
        ds.rows.iter(),
        |x| at.get(&key_of(x)).copied(),
        (ci, bi, vi),
        cd.cats.len(),
    );
    // every item's label, in order of first appearance
    let names: Vec<String> = items
        .iter()
        .map(|item| {
            let t = fmt_cell(item, bcf.as_ref(), &ctx.loc, false);
            if t.is_empty() { ctx.blank() } else { t }
        })
        .collect();
    let other = ctx.t("other", "Other");
    let mut out = vec![Vec::new()];
    for w in per.windows(2) {
        let [was, now] = w else {
            continue;
        };
        let (changes, over, many) = item_changes(was, now, names.len(), max);
        let rest: f64 = changes.iter().skip(max).map(|e| e.1).sum::<f64>() + over;
        let mut steps: Vec<BreakdownStep> = changes
            .into_iter()
            .take(max)
            .map(|(k, d)| (names.get(k).cloned().unwrap_or_default(), d, false))
            .collect();
        if many {
            steps.push((other.clone(), rest, true));
        }
        steps.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.push(steps);
    }
    out.truncate(cd.cats.len());
    Some(out)
}

/// What a waterfall step shows: an item's change, the breakdown's "Other" step, a category's own
/// column (with a breakdown) or the final total.
#[derive(Clone, Copy, PartialEq)]
enum WaterfallStep {
    Change,
    Other,
    Column,
    Total,
}

/// Where Desktop 2.161.732.0's plot box starts in a chart's body under Fluent 2 (page px): 16.23 px
/// into the visual, the body 8 px.
const PLOT_BOX: f32 = 8.23;
/// How far right of its bar's centre a waterfall's first 35° label keeps the plot box's left
/// edge (page px): Desktop 2.161.732.0 cut "Central metropolitan area" so that its run across
/// (its width times cos 35°) stayed within its bar's centre less 9.06 px (16.0 to 16.2 px past
/// its text's anchor, on 20 cut labels of waterfalls 480 to 720 px wide; docs/render.md
/// "Waterfall breakdown labels").
const TURN_KEEP: f32 = 9.06;
/// Where a waterfall's plot starts when its first 35° label does not fit, from the plot box's
/// left edge (Desktop 2.161.732.0: 45 px on every waterfall whose first label was cut, whatever
/// its value axis's width, unless the axis took more; a label that fitted moved nothing, and no
/// move part of the way was seen).
const TURN_PLOT_LEFT: f32 = 45.0;

/// Where a waterfall's plot starts for its first 35° label `first`, the plot starting at `left`
/// and the label's bar centred `mid` px into it: [`TURN_PLOT_LEFT`] when the label's run across
/// does not fit; `None` when it fits, or for other labels.
fn turned_plot_left(
    ctx: &Ctx<'_>,
    cl: &crate::axes::CatLabels,
    first: &str,
    left: f32,
    mid: f32,
) -> Option<f32> {
    let crate::axes::CatMode::Turn(deg) = cl.mode else {
        return None;
    };
    let run = tw(ctx, first, cl.px) * deg.to_radians().cos();
    (deg < 90.0 && run > left + mid - PLOT_BOX - TURN_KEEP).then_some(PLOT_BOX + TURN_PLOT_LEFT)
}

pub fn waterfall_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    // a breakdown's steps scroll; without one the steps share the plot's width
    let scrolls = ds.cols.iter().any(|c| c.role.eq_ignore_ascii_case("breakdown"));
    // a window of the steps read past the snapshot's (#35): its categories, after the one its
    // first steps change from, and where its steps lie among every step
    let window = ds.cats.as_ref().filter(|_| scrolls);
    let held = window.and_then(|w| w.steps.map(|(all, before)| (all, before, w.lead)));
    let cd = crate::data::chart_data_of(
        ds,
        ctx,
        Some(f),
        false,
        match window {
            Some(w) => w.lead.saturating_add(w.count),
            None if scrolls => MAX_SCROLLED_CATEGORIES,
            None => 60,
        },
        None,
    );
    let Some(se) = cd.series.first().filter(|_| !cd.cats.is_empty()) else {
        return blank_visual(cv, ctx, b, ICON_BAR);
    };
    let max = max_breakdowns(crate::data::get(&f.raw, "waterfall"));
    let parts = waterfall_breakdown(ds, &cd, se.src, ctx, max);
    let broken = parts.is_some();
    // the steps before the window's (none drawn), and the categories above it (its first steps'
    // previous category, not drawn)
    let (before, lead) = match held.filter(|_| broken) {
        Some((_, before, lead)) => (before, lead),
        None => (0, 0),
    };
    // the steps (label, start, end, change, kind, category), and the axis groups: a category's
    // label under its steps, (label, first, last step)
    let mut steps: Vec<(String, f64, f64, f64, WaterfallStep, usize)> = Vec::new();
    let mut groups: Vec<(String, usize, usize)> = Vec::new();
    let (mut run, mut lo, mut hi) = (0.0f64, 0.0f64, 0.0f64);
    // with a breakdown the value axis spans the steps' ends and the columns' tops, not zero:
    // Desktop 2.161.732.0 drew 70K to 86K for steps between 74K and 85K, the columns cut at the
    // plot's bottom
    let (mut blo, mut bhi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (i, c) in cd.cats.iter().enumerate() {
        let x = se.vals.get(i).copied().flatten().unwrap_or(0.0);
        let first = steps.len();
        match &parts {
            // with a breakdown, Desktop 2.161.732.0 steps from the previous category by the items'
            // changes, then draws the category's own column; no total at the end
            // the category above a window: where its first steps start from
            Some(_) if i < lead => {
                run = x;
                continue;
            }
            Some(parts) => {
                for (name, d, other) in parts.get(i).into_iter().flatten() {
                    let kind = if *other {
                        WaterfallStep::Other
                    } else {
                        WaterfallStep::Change
                    };
                    steps.push((name.clone(), run, run + d, *d, kind, i));
                    blo = blo.min(run);
                    bhi = bhi.max(run);
                    run += d;
                    lo = lo.min(run);
                    hi = hi.max(run);
                }
                steps.push((c.clone(), 0.0, x, x, WaterfallStep::Column, i));
                run = x;
                blo = blo.min(run);
                bhi = bhi.max(run);
            }
            None => {
                steps.push((c.clone(), run, run + x, x, WaterfallStep::Change, i));
                run += x;
            }
        }
        lo = lo.min(run);
        hi = hi.max(run);
        groups.push((c.clone(), first, steps.len().saturating_sub(1)));
    }
    if broken && blo <= bhi {
        (lo, hi) = (blo, bhi);
    }
    if !broken {
        let total = ctx.t("total", "Total");
        steps.push((total.clone(), 0.0, run, run, WaterfallStep::Total, cd.cats.len()));
        let last = steps.len().saturating_sub(1);
        groups.push((total, last, last));
    }
    let px = ctx.chart_px;
    // a window's steps at their place among every step
    let n = match held.filter(|_| broken) {
        Some((all, ..)) => all.max(before.saturating_add(steps.len())),
        None => steps.len(),
    };
    // Desktop's waterfall legend: increase, decrease, total
    let (lt, lb) = if f.legend_show != Some(false) {
        let mut items = vec![
            (ctx.t("increase", "Increase"), ctx.good()),
            (ctx.t("decrease", "Decrease"), ctx.bad(BAD)),
            (ctx.t("total", "Total"), ctx.color(0)),
        ];
        // a breakdown's legend also lists Other, with or without an Other step
        if broken {
            items.push((ctx.t("other", "Other"), WATERFALL_OTHER));
        }
        place_legend(cv, ctx, f, &items, "", b)
    } else {
        (0.0, 0.0)
    };
    use crate::axes::{self, Bands, line_h};
    let vpx = f.y.px.unwrap_or(px);
    let cpx = f.x.px.unwrap_or(px);
    // with a breakdown every step has its label: its item, or its category under its column
    // (Desktop 2.161.732.0); without one, each category's label sits under its step
    let names: Vec<String> = if broken {
        std::iter::repeat_n(String::new(), before)
            .chain(steps.iter().map(|s| s.0.clone()))
            .collect()
    } else {
        groups.iter().map(|g| g.0.clone()).collect()
    };
    // a category's label is centred under its steps, and has the room up to its neighbours'
    // centres (one step each without a breakdown); the labels lie flat when each fits its own
    // room, else they wrap or turn to fit the smallest
    let centre = |bands: &Bands, g: &(String, usize, usize)| (bands.mid(g.1) + bands.mid(g.2)) / 2.0;
    let group_w = |bands: &Bands| {
        let cs: Vec<f32> = groups.iter().map(|g| centre(bands, g)).collect();
        let rooms: Vec<f32> = (0..cs.len())
            .map(|k| {
                let c = cs.get(k).copied().unwrap_or(0.0);
                let before = k.checked_sub(1).and_then(|j| cs.get(j)).map(|p| c - p);
                let after = cs.get(k + 1).map(|q| q - c);
                match (before, after) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => bands.step,
                }
            })
            .collect();
        let fits = names
            .iter()
            .zip(&rooms)
            .all(|(t, room)| tw(ctx, t, cpx) <= room - cpx * 0.4);
        let pick = if fits { f32::max } else { f32::min };
        rooms.into_iter().reduce(pick).unwrap_or(bands.step)
    };
    let t0 = lt + if f.y.show { line_h(vpx) / 2.0 + 2.5 } else { 4.0 };
    // the legend keeps its own band, above or under the plot and its category labels
    let ch = (b.h - lt - lb).max(1.0);
    let ip = axes::inner_pad(f);
    let mut bb = b.h - lb - 22.5;
    let mut tk = axes::scale(lo, hi, bb - t0, true, vpx, Some(&f.y));
    let mut tl: Vec<String>;
    let mut l = 0.0f32;
    let r = b.w;
    let mut bands = Bands::new(n, 1.0, ip, 0.0);
    let mut cl: Option<axes::CatLabels> = None;
    // a breakdown's steps scroll over Desktop 2.161.732.0's thinner, translucent bar under Fluent 2
    let stepped_bar = broken && fluent2_bars(ctx);
    let scroll_px = if stepped_bar {
        axes::SCROLL_STEPS
    } else {
        axes::SCROLL
    };
    for _ in 0..2 {
        let af = tick_fmt(&tk, &se.col.cf(), ctx, f.y.units);
        tl = tk
            .ticks
            .iter()
            .map(|t| if f.y.show { af(*t) } else { String::new() })
            .collect();
        l = if f.y.show {
            tl.iter().map(|t| tw(ctx, t, vpx)).fold(0.0f32, f32::max) + 10.0
        } else {
            2.0
        };
        // with 35° labels, the plot moves right when the first label does not fit (Desktop
        // 2.161.732.0)
        if broken
            && let (Some(c), Some(first)) = (&cl, names.get(bands.from))
            && let Some(left) = turned_plot_left(ctx, c, first, l, bands.mid(bands.from))
        {
            l = l.max(left);
        }
        let c = if broken {
            // the steps from the reader's first one (#35)
            bands = Bands::stepped(n, r - l, ip, axes::min_cat(f), fluent2_bars(ctx))
                .scroll_to(ctx.scrolled_to());
            f.x.show.then(|| axes::step_labels(ctx, &names, &bands, cpx, ch))
        } else {
            bands = Bands::laid(n, r - l, ip, 0.0, fluent2_bars(ctx));
            f.x.show
                .then(|| axes::cat_labels(ctx, &names, group_w(&bands), cpx, ch, f))
        };
        let scroll = if bands.scrolls() { scroll_px } else { 0.0 };
        bb = b.h - lb - scroll - c.as_ref().map_or(4.0, |c| c.h);
        cl = c;
        tk = axes::scale(lo, hi, bb - t0, true, vpx, Some(&f.y));
    }
    let af = tick_fmt(&tk, &se.col.cf(), ctx, f.y.units);
    tl = tk
        .ticks
        .iter()
        .map(|t| if f.y.show { af(*t) } else { String::new() })
        .collect();
    if r - l < 8.0 || bb - t0 < 8.0 {
        return;
    }
    let y = |x: f64| bb - tk.f(x) * (bb - t0);
    for (k, t) in tk.ticks.iter().enumerate() {
        if f.y.gridlines {
            let (gc, gw, gd) = grid_of(&f.y, ctx);
            cv.line(l, y(*t), r, y(*t), gc, gw, gd);
        }
        if let Some(s) = tl.get(k).filter(|s| !s.is_empty()) {
            tx(
                cv,
                ctx,
                l - 10.0,
                y(*t),
                s,
                vpx,
                f.y.color.unwrap_or(ctx.muted),
                Anchor::End,
            );
        }
    }
    let gw = bands.bar;
    let bname = ds
        .cols
        .iter()
        .find(|c| c.role.eq_ignore_ascii_case("breakdown"))
        .map(|c| c.name.clone())
        .unwrap_or_default();
    // a scrolling breakdown shows the steps from the reader's first one; a column whose base is
    // under the axis' start is cut at the plot's bottom
    let shown = bands.shown();
    let clip = |v: f32| v.clamp(t0, bb);
    let drawn = steps
        .iter()
        .enumerate()
        .map(|(k, s)| (k.saturating_add(before), s))
        .filter(|(i, _)| shown.contains(i));
    for (i, (name, a, e, x, kind, cat)) in drawn {
        let (ya, yb) = (clip(y(*a)), clip(y(*e)));
        let total = *kind == WaterfallStep::Total;
        let c = match kind {
            WaterfallStep::Total | WaterfallStep::Column => ctx.color(0),
            WaterfallStep::Other => WATERFALL_OTHER,
            WaterfallStep::Change if *x >= 0.0 => ctx.good(),
            WaterfallStep::Change => ctx.bad(BAD),
        };
        let x0 = l + bands.x(i);
        let (top, hh) = (ya.min(yb), (ya - yb).abs().max(0.5));
        // a category's step is a data point (the total is not); the selection fades the others
        let pt = if total {
            Vec::new()
        } else {
            crate::hits::cd_point(&cd, Some(*cat), None)
        };
        cv.rect(x0, top, gw, hh, c, ctx.ix.alpha(&pt));
        if !total && ctx.ix.on() {
            let shape = crate::hits::HitShape::Rect {
                x: x0,
                y: top,
                w: gw,
                h: hh,
            };
            // a breakdown step's tip: its category, its item and its change
            let tip = if broken && *kind != WaterfallStep::Column {
                vec![
                    (
                        cd.cat_name.clone(),
                        cd.cats.get(*cat).cloned().unwrap_or_default(),
                    ),
                    (bname.clone(), name.clone()),
                    (se.name.clone(), crate::hits::cell(&Value::from(*x), &se.col, ctx)),
                ]
            } else {
                crate::hits::cd_tip(&cd, *cat, 0, ctx)
            };
            cv.hit(ctx.ix.hit(shape, ctx.ix.select(&pt), tip));
        }
        // connector from this bar's start to the next bar's end, at this bar's end
        if i + 1 < shown.end {
            cv.line(x0, yb, x0 + bands.step + gw, yb, Rgb(0xa6, 0xa6, 0xa6), 1.0, None);
        }
    }
    if let Some(cl) = &cl {
        if broken {
            // each step's label under its bar, the first cut to the room it has
            let mid = |i: usize| l + bands.mid(i);
            let mut names = names.clone();
            if let (axes::CatMode::Turn(deg), Some(first)) = (&cl.mode, names.get_mut(shown.start))
                && *deg < 90.0
            {
                let room = (mid(shown.start) - PLOT_BOX - TURN_KEEP) / deg.to_radians().cos().max(0.1);
                if tw(ctx, first, cpx) > room {
                    *first = fit(ctx, first, room.max(cpx), cpx);
                }
            }
            axes::draw_cat_labels(
                cv,
                ctx,
                cl,
                &names,
                shown,
                bands.step,
                f.x.color.unwrap_or(ctx.muted),
                &mid,
                bb,
            );
        } else {
            // each category's label centred under its steps
            let mid = |g: usize| groups.get(g).map_or(0.0, |g| l + centre(&bands, g));
            axes::draw_cat_labels(
                cv,
                ctx,
                cl,
                &names,
                0..groups.len(),
                group_w(&bands),
                f.x.color.unwrap_or(ctx.muted),
                &mid,
                bb,
            );
        }
    }
    if bands.scrolls() {
        let at = b.h - lb - scroll_px;
        let area = (0.0, 0.0, b.w, b.h);
        if stepped_bar {
            axes::stepped_scroll_bar(cv, ctx, (l, r), at, &bands, area);
        } else {
            axes::scroll_bar(cv, ctx, false, false, (l, r, at), &bands, area);
        }
    }
}

pub fn scatter_chart(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) {
    let (cols, rows) = (&ds.cols, &ds.rows);
    let at = |r: &str| cols.iter().position(|c| c.role.to_lowercase() == r);
    let (Some(xi), Some(yi)) = (at("x"), at("y")) else {
        return blank_visual(cv, ctx, b, ICON_SCATTER);
    };
    let si = at("size");
    let li = cols.iter().position(|c| c.rc == Rc::Leg);
    let mut pts: Vec<(f64, f64, Option<f64>, Value)> = Vec::new();
    // the data row of each point
    let mut at_rows: Vec<usize> = Vec::new();
    for (ri, r) in rows.iter().enumerate() {
        if pts.len() >= 3000 {
            break;
        }
        if let (Some(x), Some(y)) = (r.get(xi).and_then(fin), r.get(yi).and_then(fin)) {
            let z = si.and_then(|s| r.get(s)).and_then(fin);
            let l = li.and_then(|l| r.get(l)).cloned().unwrap_or(Value::Null);
            pts.push((x, y, z, l));
            at_rows.push(ri);
        }
    }
    if pts.is_empty() {
        return blank_visual(cv, ctx, b, ICON_SCATTER);
    }
    let px = ctx.chart_px;
    let mut legs: Vec<Value> = Vec::new();
    if li.is_some() {
        let mut seen = std::collections::HashSet::new();
        for p in &pts {
            if seen.insert(key_of(&p.3)) {
                legs.push(p.3.clone());
            }
        }
        legs.sort_by(|a, b| crate::data::cmp_col(ctx.order, li.and_then(|l| cols.get(l)), a, b));
        legs.truncate(12);
    }
    let leg_at: std::collections::HashMap<String, usize> =
        legs.iter().enumerate().map(|(i, l)| (key_of(l), i)).collect();
    let its: Vec<(String, Rgb)> = legs
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let t = fmt_cell(
                l,
                li.and_then(|li| cols.get(li)).map(|c| c.cf()).as_ref(),
                &ctx.loc,
                false,
            );
            // the report's colour for the legend value (`dataPoint.fill` by its scope), else the
            // theme's in legend order
            let c = f.colors.by_val.get(&crate::data::sel_key(l)).copied();
            (
                if t.is_empty() { ctx.blank() } else { t },
                c.unwrap_or(ctx.color(i)),
            )
        })
        .collect();
    // without a legend: the visual's `dataPoint` colour (no selector), else the theme's first;
    // Power BI Desktop 2.160.1151.0 ignored a `fill` whose `metadata` selector names the X or
    // the Y measure (docs/formats/pbir.md, "Chart specifics")
    let one_color = f.colors.def.unwrap_or(ctx.color(0));
    let sc = crate::data::get(&f.raw, "scatter");
    // `bubbles.bubbleSize`: BIcraft's reading, a percentage added to the markers' radius
    // (0 the default size, -50 half, 100 double; Desktop's scale is not documented)
    let size_k =
        fin(crate::data::get(sc, "bubble_size")).map_or(1.0, |s| (1.0 + s / 100.0).clamp(0.2, 4.0)) as f32;
    // `markers.transparency` (%), else Desktop's slightly see-through dots
    let alpha =
        fin(crate::data::get(sc, "transparency")).map_or(0.85, |t| 1.0 - t.clamp(0.0, 100.0) / 100.0) as f32;
    if !its.is_empty()
        && f.legend_show != Some(false)
        && side_legend(cv, ctx, f, &its, "", b, false, |cv, b, f| {
            scatter_chart(cv, ds, b, f, ctx)
        })
    {
        return;
    }
    let (lt, lb) = if !its.is_empty() && f.legend_show != Some(false) {
        place_legend(cv, ctx, f, &its, "", b)
    } else {
        (0.0, 0.0)
    };
    // the data's extent on the X (0) or Y (1) axis
    let ext = |k: usize| {
        let vals = pts.iter().map(|p| if k == 0 { p.0 } else { p.1 });
        (
            vals.clone().fold(f64::INFINITY, f64::min),
            vals.fold(f64::NEG_INFINITY, f64::max),
        )
    };
    // an axis title unless `showAxisTitle` is false (in the visual or its theme): Desktop
    // 2.160.1151.0 drew a scatter under a theme with `showAxisTitle: false` without titles
    // (docs/formats/pbir.md, "Chart specifics")
    let title_on = |k: &str| crate::data::get(crate::data::get(&f.raw, k), "title") != &Value::Bool(false);
    let (x_title, y_title) = (f.x.show && title_on("x_axis"), f.y.show && title_on("y_axis"));
    // each axis at its own font size (`x_axis` / `y_axis` `font_size`, as bar and line charts)
    let (xpx, ypx) = (f.x.px.unwrap_or(px), f.y.px.unwrap_or(px));
    let x_th = if x_title { xpx * 1.5 } else { 0.0 };
    let y_tw = if y_title { ypx * 1.5 } else { 0.0 };
    let (t0, bb) = (lt + ypx * 0.6, b.h - lb - xpx * 1.5 - x_th);
    // both axes are value axes made nice as a column chart's (`axes::scale`): Power BI Desktop
    // 2.160.1151.0 drew X ticks 0, 5, 10, 15 over 0 to 18 at 840 px and 0, 10, 20 over 0 to 20 at
    // 240 px, Y ticks 0, 10, 20, 30 over 0 to 35 at 178 px for data from 0 to 17.4 and 2.8 to 34.3
    let (ylo, yhi) = ext(1);
    let tky = crate::axes::scale(ylo, yhi, bb - t0, true, ypx, Some(&f.y));
    let ycol = cols.get(yi).map(|c| c.cf());
    let fy = crate::fmt::axis_fmt_units(tky.lo, tky.hi, tky.step, ycol.as_ref(), &ctx.loc, f.y.units);
    let tly: Vec<String> = tky.ticks.iter().map(|t| fy(*t)).collect();
    let l = y_tw + tly.iter().map(|t| tw(ctx, t, ypx)).fold(0.0f32, f32::max) + ypx * 0.5;
    let (xlo, xhi) = ext(0);
    let tkx = crate::axes::scale(xlo, xhi, b.w - xpx - l, false, xpx, Some(&f.x));
    let xcol = cols.get(xi).map(|c| c.cf());
    let fx = crate::fmt::axis_fmt_units(tkx.lo, tkx.hi, tkx.step, xcol.as_ref(), &ctx.loc, f.x.units);
    // the plot ends a label's size before the visual's right edge, or half the last X label's
    // width when that is wider, so the label centred under the end stays whole
    let last = tkx.ticks.last().map_or(0.0, |t| tw(ctx, &fx(*t), xpx));
    let r = b.w - xpx.max(last / 2.0 + 1.0);
    if r - l < 8.0 || bb - t0 < 8.0 {
        return;
    }
    if x_title {
        let xt = fit(ctx, cols.get(xi).map_or("", |c| c.name.as_str()), r - l, xpx);
        tx(
            cv,
            ctx,
            (l + r) / 2.0,
            b.h - lb - xpx * 0.55,
            &xt,
            xpx,
            f.x.title_color.unwrap_or(ctx.fg2),
            Anchor::Middle,
        );
    }
    if y_title {
        let yt = fit(ctx, cols.get(yi).map_or("", |c| c.name.as_str()), bb - t0, ypx);
        tx_rot(
            cv,
            ctx,
            ypx * 0.7,
            (t0 + bb) / 2.0,
            &yt,
            ypx,
            f.y.title_color.unwrap_or(ctx.fg2),
            Anchor::Middle,
            -90.0,
        );
    }
    let zmax = pts.iter().map(|p| p.2.unwrap_or(0.0).abs()).fold(0.0, f64::max);
    let radius = |z: Option<f64>| {
        size_k
            * match z {
                Some(z) if zmax > 0.0 => 3.0 + ((z.abs() / zmax).sqrt() as f32) * (18.0f32).min(b.h / 12.0),
                _ => 6.5,
            }
    };
    let xf = |x: f64| l + (((x.clamp(tkx.lo, tkx.hi) - tkx.lo) / (tkx.hi - tkx.lo)) as f32) * (r - l);
    let yf = |y: f64| bb - (((y.clamp(tky.lo, tky.hi) - tky.lo) / (tky.hi - tky.lo)) as f32) * (bb - t0);
    for (k, t) in tky.ticks.iter().enumerate() {
        if f.y.gridlines {
            let (gc, gw, gd) = grid_of(&f.y, ctx);
            cv.line(l, yf(*t), r, yf(*t), gc, gw, gd);
        }
        if let Some(s) = tly.get(k) {
            tx(cv, ctx, l - ypx * 0.4, yf(*t), s, ypx, ctx.muted, Anchor::End);
        }
    }
    for t in &tkx.ticks {
        // vertical gridlines follow the X axis' `gridlineShow` (categoryAxis, on by default):
        // Desktop 2.160.1151.0 drew none under a theme setting it false, and drew them with only
        // the Y axis' set
        if f.x.gridlines {
            // the X axis' own gridline settings, else the Y axis'
            let ax = if f.x.grid_color.is_some() { &f.x } else { &f.y };
            let (gc, gw, gd) = grid_of(ax, ctx);
            cv.line(xf(*t), t0, xf(*t), bb, gc, gw, gd);
        }
        tx(
            cv,
            ctx,
            xf(*t),
            bb + xpx * 0.85,
            &fx(*t),
            xpx,
            ctx.muted,
            Anchor::Middle,
        );
    }
    // symmetry shading: the plot above y = x and below it, under the points
    if let Some(sh) = f.lines.iter().find(|l| sk(l, "kind") == "symmetry_shading") {
        let alpha = 1.0 - clampf(nk(sh, "transparency", 70.0) as f32, 0.0, 100.0) / 100.0;
        let rect = [
            (tkx.lo, tky.lo),
            (tkx.hi, tky.lo),
            (tkx.hi, tky.hi),
            (tkx.lo, tky.hi),
        ];
        for (key, sign, fallback) in [
            ("upper_color", 1.0, ctx.color(0)),
            ("lower_color", -1.0, ctx.color(1)),
        ] {
            let poly = clip_half(&rect, &|x, y| sign * (y - x));
            let c = Rgb::from_value(crate::data::get(sh, key)).unwrap_or(fallback);
            let px_pts: Vec<(f32, f32)> = poly.iter().map(|(x, y)| (xf(*x), yf(*y))).collect();
            if px_pts.len() >= 3 {
                cv.polygon(&px_pts, c, alpha);
            }
        }
    }
    // constant and statistical lines: on y (horizontal) or x (vertical, `axis: "x"` or a line
    // following the X measure); those behind the data (`position` back) under the dots
    let in_x = |v: f64| v >= tkx.lo && v <= tkx.hi;
    let in_y = |v: f64| v >= tky.lo && v <= tky.hi;
    let lines = scatter_lines(f, &pts, xi);
    let ref_lines = |cv: &mut Canvas, behind: bool| {
        for (vertical, x, rl) in lines.iter().filter(|l| l.2.behind == behind) {
            let (vertical, x) = (*vertical, *x);
            if vertical && in_x(x) {
                cv.line(xf(x), t0, xf(x), bb, rl.color, rl.width, rl.dash);
                if rl.label {
                    tx(
                        cv,
                        ctx,
                        xf(x) + px * 0.3,
                        t0 + px * 0.6,
                        &fx(x),
                        px,
                        rl.color,
                        Anchor::Start,
                    );
                }
            } else if !vertical && in_y(x) {
                cv.line(l, yf(x), r, yf(x), rl.color, rl.width, rl.dash);
                if rl.label {
                    tx(
                        cv,
                        ctx,
                        r - 2.0,
                        yf(x) - px * 0.6,
                        &fy(x),
                        px,
                        rl.color,
                        Anchor::End,
                    );
                }
            }
        }
    };
    ref_lines(cv, true);
    // a point is its row's grouping columns (details, legend; not the X, Y and size values)
    let group_cols: Vec<usize> = cols
        .iter()
        .enumerate()
        .filter(|(i, c)| c.kind == "column" && ![Some(xi), Some(yi), si].contains(&Some(*i)))
        .map(|(i, _)| i)
        .collect();
    // category labels (`categoryLabels.show`): each point's category beside it
    let cl = crate::data::get(sc, "category_labels");
    let label_col = (crate::data::get(cl, "show").as_bool() == Some(true))
        .then(|| {
            cols.iter()
                .position(|c| c.rc == Rc::Cat)
                .or_else(|| group_cols.first().copied())
        })
        .flatten();
    let cl_px =
        fin(crate::data::get(cl, "font_size")).map_or(px, |p| clampf(p as f32, 6.0, 40.0) * crate::data::PT);
    let cl_color = Rgb::from_value(crate::data::get(cl, "color")).unwrap_or(ctx.muted);
    let mut cat_labels: Vec<(f32, f32, f32, String)> = Vec::new();
    for (k, p) in pts.iter().enumerate() {
        let rad = radius(p.2);
        let li2 = if li.is_some() {
            leg_at.get(&key_of(&p.3)).copied().unwrap_or(0)
        } else {
            0
        };
        let row = at_rows.get(k).and_then(|r| rows.get(*r));
        let pt: crate::hits::Point = group_cols
            .iter()
            .map(|c| (*c, row.and_then(|r| r.get(*c)).cloned().unwrap_or(Value::Null)))
            .collect();
        let (cx, cy) = (xf(p.0), yf(p.1));
        let dot = if li.is_some() {
            its.get(li2).map_or(ctx.color(li2), |x| x.1)
        } else {
            one_color
        };
        cv.circle(cx, cy, rad, Some((dot, alpha * ctx.ix.alpha(&pt))), None);
        if let (Some(c), Some(r)) = (label_col, row) {
            let t = fmt_cell(
                r.get(c).unwrap_or(&Value::Null),
                cols.get(c).map(|c| c.cf()).as_ref(),
                &ctx.loc,
                false,
            );
            if !t.is_empty() {
                cat_labels.push((cx, cy, rad, t));
            }
        }
        if ctx.ix.on() {
            let tip = row.map_or_else(Vec::new, |r| {
                cols.iter()
                    .enumerate()
                    .map(|(i, c)| {
                        (
                            c.name.clone(),
                            crate::hits::cell(r.get(i).unwrap_or(&Value::Null), c, ctx),
                        )
                    })
                    .collect()
            });
            let shape = crate::hits::HitShape::Circle { cx, cy, r: rad };
            cv.hit(ctx.ix.hit(shape, ctx.ix.select(&pt), tip));
        }
    }
    // the category labels over the dots: right of each, or left near the plot's right edge
    for (cx, cy, rad, t) in &cat_labels {
        let w = tw(ctx, t, cl_px);
        if cx + rad + 3.0 + w <= b.w {
            tx(cv, ctx, cx + rad + 3.0, *cy, t, cl_px, cl_color, Anchor::Start);
        } else {
            tx(cv, ctx, cx - rad - 3.0, *cy, t, cl_px, cl_color, Anchor::End);
        }
    }
    if let Some(l) = f.lines.iter().find(|l| sk(l, "kind") == "trend") {
        let (mut k, mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for p in &pts {
            k += 1.0;
            sx += p.0;
            sy += p.1;
            sxx += p.0 * p.0;
            sxy += p.0 * p.1;
        }
        let d = k * sxx - sx * sx;
        if k >= 2.0 && d != 0.0 {
            let bb2 = (k * sxy - sx * sy) / d;
            let a = (sy - bb2 * sx) / k;
            if a.is_finite() && bb2.is_finite() {
                let fit = Fit {
                    a,
                    b: bb2,
                    t0: tkx.lo,
                    t1: tkx.hi,
                    color: Rgb::from_value(crate::data::get(l, "color")).unwrap_or(ctx.fg2),
                    width: clampf(nk(l, "width", 1.5) as f32, 0.5, 10.0),
                    dash: dash_of(sk(l, "style")),
                };
                draw_trends(cv, &[fit], &|t, v| (xf(t), yf(v)), tky.lo, tky.hi);
            }
        }
    }
    // constant and statistical lines over the dots (`position` front, the default)
    ref_lines(cv, false);
    // the ratio line: from the origin through (Σx, Σy) (BIcraft's reading of Desktop's)
    if let Some(rl) = f.lines.iter().find(|l| sk(l, "kind") == "ratio_line") {
        let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        if sx != 0.0 && (sy / sx).is_finite() {
            let k = sy / sx;
            let fit = Fit {
                a: 0.0,
                b: k,
                t0: tkx.lo,
                t1: tkx.hi,
                color: Rgb::from_value(crate::data::get(rl, "color")).unwrap_or(ctx.fg2),
                width: clampf(nk(rl, "width", 1.5) as f32, 0.5, 10.0),
                dash: dash_of(sk(rl, "style")),
            };
            draw_trends(cv, &[fit], &|t, v| (xf(t), yf(v)), tky.lo, tky.hi);
        }
    }
}

/// The scatter chart's constant and statistical lines: (vertical, value, style).
fn scatter_lines(f: &Fmt, pts: &[(f64, f64, Option<f64>, Value)], xi: usize) -> Vec<(bool, f64, RefLine)> {
    let mut out = Vec::new();
    for l in &f.lines {
        let kind = sk(l, "kind");
        let col = l.get("column").and_then(Value::as_u64);
        let vertical = match kind {
            "constant" => sk(l, "axis") == "x",
            "average" | "min" | "max" | "median" | "percentile" => col == u64::try_from(xi).ok(),
            _ => continue,
        };
        let x = if kind == "constant" {
            nk(l, "value", f64::NAN)
        } else {
            let mut xs: Vec<f64> = pts.iter().map(|p| if vertical { p.0 } else { p.1 }).collect();
            if xs.is_empty() {
                continue;
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let q = |p: f64| {
                let k = p.clamp(0.0, 1.0) * (xs.len() - 1) as f64;
                let i = k.floor() as usize;
                let a = xs.get(i).copied().unwrap_or(0.0);
                let b = xs.get(i + 1).copied().unwrap_or(a);
                a + (b - a) * (k - i as f64)
            };
            match kind {
                "average" => xs.iter().sum::<f64>() / xs.len() as f64,
                "min" => xs.first().copied().unwrap_or(0.0),
                "max" => xs.last().copied().unwrap_or(0.0),
                "median" => q(0.5),
                _ => {
                    let p = nk(l, "percentile", 50.0);
                    q(if p > 1.0 { p / 100.0 } else { p })
                }
            }
        };
        if !x.is_finite() {
            continue;
        }
        out.push((
            vertical,
            x,
            RefLine {
                x,
                color: Rgb::from_value(crate::data::get(l, "color")).unwrap_or(Rgb(0x60, 0x5e, 0x5c)),
                width: clampf(nk(l, "width", 1.5) as f32, 0.5, 10.0),
                dash: dash_of(sk(l, "style")),
                // a scatter's lines were not compared with Desktop: opaque, as before
                alpha: 1.0,
                label: crate::data::get(l, "data_label") == &Value::Bool(true),
                behind: sk(l, "position").eq_ignore_ascii_case("back"),
            },
        ));
    }
    out
}

/// The part of the polygon `poly` where `side(x, y) >= 0` (one Sutherland–Hodgman pass).
fn clip_half(poly: &[(f64, f64)], side: &dyn Fn(f64, f64) -> f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (poly.get(i), poly.get((i + 1) % n)) else {
            continue;
        };
        let (sa, sb) = (side(a.0, a.1), side(b.0, b.1));
        if sa >= 0.0 {
            out.push(a);
        }
        if (sa >= 0.0) != (sb >= 0.0) && sa != sb {
            let t = sa / (sa - sb);
            out.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
        }
    }
    out
}

/// The series labels drawn at the end of each line (`format.end_labels`, the report's
/// `seriesLabels`): their size, side, width and each line's `(series, name, colour)`.
struct EndLabels {
    px: f32,
    left: bool,
    width: f32,
    items: Vec<(usize, String, Rgb)>,
}

/// The end labels of the line series `idx`, when the report turns them on.
fn end_labels(f: &Fmt, ctx: &Ctx<'_>, series: &[Series], idx: &[usize]) -> Option<EndLabels> {
    let e = crate::data::get(&f.raw, "end_labels");
    if crate::data::get(e, "show").as_bool() != Some(true) {
        return None;
    }
    let px = fin(crate::data::get(e, "font_size"))
        .map_or(ctx.chart_px, |p| clampf(p as f32, 6.0, 40.0) * crate::data::PT);
    let left = crate::data::get(e, "position")
        .as_str()
        .is_some_and(|p| p.eq_ignore_ascii_case("left"));
    let own = Rgb::from_value(crate::data::get(e, "color"));
    let matched = crate::data::get(e, "match_color").as_bool() != Some(false);
    let items: Vec<(usize, String, Rgb)> = idx
        .iter()
        .filter_map(|j| {
            let se = series.get(*j)?;
            let color = if matched {
                se.color
            } else {
                own.unwrap_or(ctx.muted)
            };
            Some((*j, se.name.clone(), color))
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    let width = items.iter().map(|i| tw(ctx, &i.1, px)).fold(0.0f32, f32::max) + 8.0;
    Some(EndLabels {
        px,
        left,
        width,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_nice() {
        let t = nice_ticks(0.0, 87.0, 5);
        assert_eq!(t.ticks, vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
        let t = nice_ticks(f64::NAN, 3.0, 5);
        assert_eq!(t.lo, 0.0);
        let t = nice_ticks(5.0, 5.0, 4);
        assert_eq!(t.lo, 0.0);
        assert!(t.hi >= 5.0);
    }

    #[test]
    fn log_scale_positions() {
        let ax = crate::data::Axis {
            show: true,
            log: true,
            ..Default::default()
        };
        let t = value_scale(1.0, 1000.0, 4, Some(&ax));
        assert_eq!(t.ticks.len(), 4);
        assert!((t.f(10.0) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(t.f(-5.0), 0.0);
    }
}

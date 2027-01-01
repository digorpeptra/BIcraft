//! Cartesian layout fitted to what Power BI Desktop 2.158 draws (measured on its report view's SVG;
//! docs/dev/render.md "Charts with axes"): value axis domains and ticks, category bands (inner and
//! outer padding, minimum category width, scrolling), category labels (flat, word-wrapped,
//! turned 35° or 90°, cut to the label room), data labels (position, display units, background,
//! per-series settings) and line styles per series.

use bicraft_locale::collation::TextIdentity;
use serde_json::Value;

use crate::bidi;
use crate::canvas::{Anchor, Canvas, Dash, Rgb};
use crate::charts::{Ticks, fit, tw, tx, tx_rot};
use crate::data::{Axis, Ctx, Fmt, Series, clampf, fin, get, sk};
use crate::fmt::{ColFmt, fmt_label};
use crate::timeaxis::TimeAxis;

/// Outer padding of the category axis, in category widths (each side).
pub(crate) const OUTER_PAD: f32 = 0.4;
/// Default gap between bars, in category widths (`innerPadding` 20 %).
pub(crate) const INNER_PAD: f32 = 0.2;
/// A drawn bar is this share of its slot (Desktop leaves a hairline on each side).
const BAR_SLOT: f32 = 0.966;
/// Narrowest category before the chart scrolls (`preferredCategoryWidth`, px).
pub(crate) const MIN_CATEGORY: f32 = 20.0;
/// Most of the chart the category labels may take (`maxMarginFactor` 25 %).
pub(crate) const MAX_MARGIN: f32 = 0.25;
/// Thickness of the scroll bar of a chart with more categories than room.
pub(crate) const SCROLL: f32 = 9.0;
/// A column chart with both axes hidden (Power BI Desktop 2.160.1233.0, 2026-12-13, docs/dev/render.md
/// "Bar width and category gap"): its scroll bar is 10 px thick, at the bottom of the visual's box; the plot's
/// top is 9 px into the box (14 px below the visual's top with its 5 px padding) and its bottom
/// 1 px above the box's bottom, or 6 px above the scroll bar.
pub(crate) const SCROLL_BARE: f32 = 10.0;
pub(crate) const BARE_TOP: f32 = 9.0;
pub(crate) const BARE_BOTTOM: f32 = 1.0;
pub(crate) const BARE_SCROLL_GAP: f32 = 6.0;
/// A waterfall's steps under Fluent 2 (Power BI Desktop 2.161.732.0, 2026-12-17, docs/dev/render.md
/// "Waterfall"): an 8 px scroll bar, its track at 50 % and its thumb at 24 %.
pub(crate) const SCROLL_STEPS: f32 = 8.0;
const STEP_TRACK_ALPHA: f32 = 0.5;
const STEP_THUMB_ALPHA: f32 = 0.24;

/// Text line height for a font size (Segoe UI: 14 px at 8 pt).
pub(crate) fn line_h(px: f32) -> f32 {
    px * 1.3125
}

/// d3's tick step for `span` split in about `m` intervals (1, 2, 5 × 10ⁿ). Ported from d3 v3.5.17
/// `d3_scale_linearTickRange` (`src/scale/linear.js`@9cc9a875e636a1dcf36cc1e07bdf77e1ad6e2c74),
/// BSD-3-Clause, Copyright (c) 2010-2016 Michael Bostock; see `crates/render/LICENSE-BSD-d3` and
/// THIRD_PARTY_NOTICES.md.
pub(crate) fn d3_step(span: f64, m: f64) -> f64 {
    if !(span.is_finite() && span > 0.0 && m > 0.0) {
        return 1.0;
    }
    let mut step = 10f64.powf((span / m).log10().floor());
    let err = m / span * step;
    if err <= 0.15 {
        step *= 10.0;
    } else if err <= 0.35 {
        step *= 5.0;
    } else if err <= 0.75 {
        step *= 2.0;
    }
    if step.is_finite() && step > 0.0 { step } else { 1.0 }
}

/// d3's tick increment for `span` split in about `m` intervals. Ported from d3-array v1.2.4
/// `tickIncrement` (`src/ticks.js`@fda02e084d50c880c695a3fe0e59cdf1a1ba5ea9), BSD-3-Clause,
/// Copyright 2010-2016 Mike Bostock; see `crates/render/LICENSE-BSD-d3-array` and
/// THIRD_PARTY_NOTICES.md.
pub(crate) fn d3_increment(span: f64, m: f64) -> f64 {
    if !(span.is_finite() && span > 0.0 && m > 0.0) {
        return 1.0;
    }
    let step = 10f64.powf((span / m).log10().floor());
    let e = span / m / step;
    let k = if e >= 50f64.sqrt() {
        10.0
    } else if e >= 10f64.sqrt() {
        5.0
    } else if e >= 2f64.sqrt() {
        2.0
    } else {
        1.0
    };
    let s = step * k;
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

/// Desktop's value axis over the data range `lo..hi` drawn on `len` pixels.
///
/// BIcraft's fit to 15 value axes captured in Desktop 2.158 (docs/dev/render.md "The value axis"):
/// the domain is made nice with [`d3_step`] for 3, 5 or 8 intervals by
/// axis length (a vertical axis under 150 / 300 px, a horizontal one under 300 / 500 px); the
/// ticks are [`d3_increment`] for 3 or 5 intervals of that domain, and [`d3_step`] for 2 (the
/// short axes, refitted on Desktop 2.160's line axes). The axis' own start and end
/// (`ax.min` / `ax.max`) replace the domain ends, and an axis with a start ends at the data's
/// largest value, not made nice; log axes keep [`crate::charts::value_scale`].
pub(crate) fn scale(lo: f64, hi: f64, len: f32, vertical: bool, _px: f32, ax: Option<&Axis>) -> Ticks {
    if let Some(a) = ax
        && a.log
    {
        return crate::charts::value_scale(lo, hi, 4, ax);
    }
    let (mut lo, mut hi) = if lo.is_finite() && hi.is_finite() {
        (lo.min(hi), hi.max(lo))
    } else {
        (0.0, 1.0)
    };
    if let Some(a) = ax {
        if let Some(m) = a.min {
            lo = m;
        }
        if let Some(m) = a.max {
            hi = m;
        }
        if hi <= lo {
            hi = lo + 1.0;
        }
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
    let len = len.max(1.0);
    let m = if vertical {
        if len < 150.0 {
            3.0
        } else if len < 300.0 {
            5.0
        } else {
            8.0
        }
    } else if len < 300.0 {
        3.0
    } else if len < 500.0 {
        5.0
    } else {
        8.0
    };
    let sd = d3_step(hi - lo, m);
    let a = if ax.and_then(|a| a.min).is_some() {
        lo
    } else {
        (lo / sd + 1e-9).floor() * sd
    };
    // an axis whose start is set ends at the data's largest value, not made nice: Power BI
    // Desktop 2.160.1233.0 ended line and column axes starting at 0 at 109, 132, 151, 161 and
    // 677 (2026-12-10)
    let b = if ax.is_some_and(|a| a.max.is_some() || a.min.is_some()) {
        hi
    } else {
        (hi / sd - 1e-9).ceil() * sd
    };
    let b = if b > a { b } else { a + sd };
    let mt = if m < 4.0 {
        2.0
    } else if m < 6.0 {
        3.0
    } else {
        5.0
    };
    // a short axis (two intervals) takes d3's error-threshold step, sparser for some spans: Power
    // BI Desktop 2.160.1151.0 drew 50 and 100 on line axes from 40, 45, 50 or 55 to 100 (300 x
    // 170 px), where the increment gives 40 to 100 by 20
    let st = if mt < 3.0 {
        d3_step(b - a, mt)
    } else {
        d3_increment(b - a, mt)
    }
    .max(sd);
    let mut ticks = Vec::new();
    let first = (a / st - 1e-9).ceil() * st;
    for i in 0..=60 {
        let t = first + i as f64 * st;
        if t > b + st * 1e-6 {
            break;
        }
        ticks.push(if t.abs() < st * 1e-9 { 0.0 } else { t });
    }
    Ticks {
        lo: a,
        hi: b,
        step: st,
        ticks,
        base: 0f64.clamp(a, b),
        log: None,
    }
}

/// The tick steps one notch finer and one notch coarser than `s` on the 1, 2, 5 × 10ⁿ ladder.
fn ladder(s: f64) -> (f64, f64) {
    let p = 10f64.powf((s.log10() + 1e-9).floor());
    let u = (s / p).round();
    if u <= 1.0 {
        (p / 2.0, p * 2.0)
    } else if u <= 2.0 {
        (p, p * 5.0)
    } else {
        (p * 2.0, p * 10.0)
    }
}

/// The multiples of `s` from `a` to `b`, both included.
fn multiples(a: f64, b: f64, s: f64) -> Vec<f64> {
    let mut out = Vec::new();
    if !(s.is_finite() && s > 0.0 && a.is_finite() && b.is_finite()) {
        return out;
    }
    let first = (a / s - 1e-9).ceil() * s;
    for i in 0..=60 {
        let t = first + f64::from(i) * s;
        if t > b + s * 1e-6 {
            break;
        }
        out.push(if t.abs() < s * 1e-9 { 0.0 } else { t });
    }
    out
}

/// Whether `t` is the domain end `d` (within a millionth of the step `s`).
fn at(t: Option<&f64>, d: f64, s: f64) -> bool {
    t.is_some_and(|t| (t - d).abs() < s * 1e-6)
}

/// Desktop's secondary value axis (a combo chart's line values) over the data range `lo..hi`
/// drawn on `len` pixels: BIcraft's fit to the ticks Power BI Desktop 2.161.851.0 drew on 281
/// combo axes of our synthetic reports (2026-12-19, docs/dev/render.md "The secondary value axis";
/// corpus `crates/engine/tests/desktop/combo_secondary_g196.json`).
///
/// The axis does not depend on the columns' axis. Its domain is the data range made nice twice
/// with [`d3_step`] for 3.2 intervals; one value `v` is first widened to `v ± 20 %` (0 to
/// `-1..1`). A plot under 150 px ticks the step for 2 intervals (one notch finer when that
/// leaves a single tick), then drops an end tick that sits on the domain's end half a step or
/// more from the data and pulls that end in to the data made nice by half a step, while two
/// ticks remain. A plot from 150 to 300 px ticks the step for 3.2 intervals, one notch coarser
/// when an end tick on the domain's end is half a step or more from the data, or when the
/// domain crosses zero in three steps, and the coarser step still gives two ticks. Longer
/// plots take [`scale`]'s rule over the same widened data (15 of the 20 recorded at 525 px); set
/// starts or ends and log axes keep it as it is (not refitted on this axis).
pub(crate) fn secondary(lo: f64, hi: f64, len: f32, px: f32, ax: Option<&Axis>) -> Ticks {
    let set = ax.is_some_and(|a| a.log || a.min.is_some() || a.max.is_some());
    if set || !(lo.is_finite() && hi.is_finite()) {
        return scale(lo, hi, len, true, px, ax);
    }
    let (lo, hi) = (lo.min(hi), hi.max(lo));
    // the data the domain is built around: one value widened by a fifth of itself
    let (dl, dh) = if hi > lo {
        (lo, hi)
    } else if lo == 0.0 {
        (-1.0, 1.0)
    } else {
        let d = lo.abs() * 0.2;
        (lo - d, hi + d)
    };
    if len >= 300.0 {
        return scale(dl, dh, len, true, px, ax);
    }
    let (mut a, mut b) = (dl, dh);
    for _ in 0..2 {
        let s = d3_step(b - a, 3.2);
        a = (a / s + 1e-9).floor() * s;
        b = (b / s - 1e-9).ceil() * s;
    }
    if b <= a {
        return scale(lo, hi, len, true, px, ax);
    }
    let (st, ticks) = if len < 150.0 {
        let mut s = d3_step(b - a, 2.0);
        if multiples(a, b, s).len() < 2 {
            s = ladder(s).0;
        }
        let mut t = multiples(a, b, s);
        let half = s / 2.0;
        if t.len() > 2 && at(t.first(), a, s) && dl - a >= half - 1e-9 {
            t.remove(0);
            a = (dl / half + 1e-9).floor() * half;
        }
        if t.len() > 2 && at(t.last(), b, s) && b - dh >= half - 1e-9 {
            t.pop();
            b = (dh / half - 1e-9).ceil() * half;
        }
        (s, t)
    } else {
        let s = d3_step(b - a, 3.2);
        let fine = multiples(a, b, s);
        let half = s / 2.0;
        let loose = (at(fine.first(), a, s) && dl - a >= half - 1e-9)
            || (at(fine.last(), b, s) && b - dh >= half - 1e-9)
            || (a < 0.0 && b > 0.0 && fine.len() == 4);
        let c = ladder(s).1;
        let coarse = multiples(a, b, c);
        if loose && coarse.len() >= 2 {
            (c, coarse)
        } else {
            (s, fine)
        }
    };
    Ticks {
        lo: a,
        hi: b,
        step: st,
        ticks,
        base: 0f64.clamp(a, b),
        log: None,
    }
}

/// The display unit an axis writes its ticks in (`axis_fmt_units`'s rule): 1, 1e3, 1e6…
pub(crate) fn axis_unit(tk: &Ticks, units: Option<f64>) -> f64 {
    let m = tk.lo.abs().max(tk.hi.abs());
    match units {
        Some(x) if x >= 1e12 => 1e12,
        Some(x) if x >= 1e9 => 1e9,
        Some(x) if x >= 1e6 => 1e6,
        Some(x) if x >= 1e3 => 1e3,
        Some(x) if x >= 1.0 => 1.0,
        _ if m >= 1e11 => 1e12,
        _ if m >= 1e8 => 1e9,
        _ if m >= 1e5 => 1e6,
        // Power BI Desktop 2.160.1233.0 (2026-12-08): plain up to an axis of 2,000, thousands
        // from 2,500 on
        _ if m > 2e3 => 1e3,
        _ => 1.0,
    }
}

/// The display unit of a chart's data labels in auto mode: the axis' unit ([`axis_unit`]), but
/// thousands from 1 000 on. Power BI Desktop 2.160.1151.0 wrote auto data labels of bars up to
/// 7 286 as `7,3K` while its axis of the same range kept plain numbers (docs/formats/locales.md,
/// "Visuals (display units)").
pub(crate) fn label_unit(tk: &Ticks, units: Option<f64>) -> f64 {
    let u = axis_unit(tk, units);
    if units.is_none() && u == 1.0 && tk.lo.abs().max(tk.hi.abs()) >= 1e3 {
        1e3
    } else {
        u
    }
}

// --- the plot's room ----------------------------------------------------------------------------

/// The room between a Fluent 2 plot's right end and the edge of the visual's content.
const PLOT_RIGHT: f32 = 2.0;

/// The room of a vertical chart's value axis beside its plot, its widest label `widest` px wide:
/// the label and 10 px, the label's width rounded up under Fluent 2. Power BI Desktop 2.161 left
/// 44 px and that rounded width of a chart's width outside its plot (the 32 px of padding, these
/// 10 px and [`PLOT_RIGHT`]) on column and line charts of 240 and 300 px
/// (`crates/engine/tests/desktop/overflow_g165.json`) and on waterfalls and columns of 250 to
/// 1,240 px (`rendertest.json`), docs/dev/render.md "The plot's margins under Fluent 2".
pub(crate) fn value_room(ctx: &Ctx<'_>, widest: f32) -> f32 {
    10.0 + if crate::charts::fluent2_bars(ctx) {
        widest.ceil()
    } else {
        widest
    }
}

/// Where a vertical chart's plot starts without a value axis: at the content's edge under Fluent 2
/// (Desktop 2.161's first column was 2 px left of BIcraft's, G334), 2 px in otherwise.
pub(crate) fn bare_room(ctx: &Ctx<'_>) -> f32 {
    if crate::charts::fluent2_bars(ctx) {
        0.0
    } else {
        2.0
    }
}

/// The room a vertical chart keeps at the right of its plot ([`PLOT_RIGHT`] under Fluent 2).
pub(crate) fn right_room(ctx: &Ctx<'_>) -> f32 {
    if crate::charts::fluent2_bars(ctx) {
        PLOT_RIGHT
    } else {
        0.0
    }
}

// --- category bands --------------------------------------------------------------------------

/// Categories along an axis: d3 v3's `rangeBands(len, inner, 0.4)` (ported from
/// `src/scale/ordinal.js`@9cc9a875e636a1dcf36cc1e07bdf77e1ad6e2c74, BSD-3-Clause, Copyright (c)
/// 2010-2016 Michael Bostock; see `crates/render/LICENSE-BSD-d3`), with a minimum category width
/// beyond which the chart shows the categories from the reader's first one
/// ([`Bands::scroll_to`]) and a scroll bar; or, on a continuous date axis, each category at its
/// date ([`Bands::time`]).
#[derive(Debug, Clone)]
pub(crate) struct Bands {
    /// Categories drawn.
    pub n: usize,
    /// The first category drawn when they scroll (the reader's scroll position, #35); the
    /// categories keep their indices, [`Bands::x`] places category `from` first.
    pub from: usize,
    /// All categories.
    pub total: usize,
    /// The distance between two categories (on a time axis: the smallest one).
    pub step: f32,
    /// Width of a category's bars.
    pub bar: f32,
    /// Offset of the first bar from the start of the axis.
    first: f32,
    /// Offset of a category's centre from its first bar.
    half: f32,
    /// On a time axis, each category's first bar offset (empty: evenly spaced).
    at: Vec<f32>,
    /// The categories before the first laid out, and the whole result's (`ChartData::among`).
    among: (usize, usize),
}

impl Bands {
    pub(crate) fn new(total: usize, len: f32, inner: f32, min_w: f32) -> Bands {
        Bands::laid(total, len, inner, min_w, false)
    }
    /// [`Bands::new`], with Fluent 2's bar width when `fluent2` is set: Power BI Desktop
    /// 2.161.732.0 drew a category's bars `(1 − inner) · len / (n + 2 · OUTER_PAD)` wide, left
    /// aligned in their band (`len` the plot's length, `n` the categories shown), on 3, 5 and 6
    /// categories and plots from 236 to 1,203 px (docs/dev/render.md "Bar width and category gap").
    /// The classic look keeps [`BAR_SLOT`], the same width at five categories.
    pub(crate) fn laid(total: usize, len: f32, inner: f32, min_w: f32, fluent2: bool) -> Bands {
        let inner = clampf(inner, 0.0, 0.9);
        let total = total.max(1);
        let pad = 2.0 * OUTER_PAD - inner;
        // the classic look of Desktop 2.158 keeps one category fewer than fit (572 px: 27 at
        // 20 px, not 28); under Fluent 2, Desktop 2.161.851.0 shows `⌊len / min_w − 0.6⌋` whatever
        // the category gap (183 px: 8, 230 px: 10, 236 px: 11, its columns' gap 50 % and its
        // lines' 20 %; `crates/engine/tests/desktop/overflow_g165.json`), as a waterfall's steps
        // ([`Bands::stepped`])
        let mut n = total;
        let mut step = len.max(1.0) / (n as f32 + pad);
        if fluent2 && min_w > 0.0 {
            let room = (len / min_w - (2.0 * OUTER_PAD - INNER_PAD)).floor().max(1.0) as usize;
            n = total.min(room);
        } else if step < min_w && n > 1 {
            n = (((len / min_w - pad).floor() - 1.0).max(1.0) as usize).min(total);
        }
        step = step.max(len.max(1.0) / (n as f32 + pad));
        let bar = if fluent2 {
            len.max(1.0) * (1.0 - inner) / (n as f32 + 2.0 * OUTER_PAD)
        } else {
            step * (1.0 - inner) * BAR_SLOT
        };
        Bands {
            n,
            from: 0,
            total,
            among: (0, total),
            step,
            bar,
            first: OUTER_PAD * step,
            half: step * (1.0 - inner) / 2.0,
            at: Vec::new(),
        }
    }
    /// A waterfall breakdown's steps, as Power BI Desktop 2.161.732.0 laid them (thirteen
    /// waterfalls of 10 to 45 steps on 179 to 1,203 px plots, docs/dev/render.md
    /// *Waterfall*): all steps by [`Bands::laid`]'s rule when they fit, else the first
    /// `⌊len / min_w − 0.6⌋` (the outer padding less the default 20 % category gap, an empirical
    /// fit of the eight scrolling cases) with the plot's ends padded as `laid` pads them, each bar
    /// `min_w · (1 − inner)` wide (10 px), and a scroll bar.
    pub(crate) fn stepped(total: usize, len: f32, inner: f32, min_w: f32, fluent2: bool) -> Bands {
        let total = total.max(1);
        let min_w = min_w.max(1.0);
        let room = (len / min_w - (2.0 * OUTER_PAD - INNER_PAD)).floor().max(1.0) as usize;
        if total <= room {
            return Bands::laid(total, len, inner, 0.0, fluent2);
        }
        let inner = clampf(inner, 0.0, 0.9);
        let step = len.max(1.0) / (room as f32 + 2.0 * OUTER_PAD - inner);
        let bar = (min_w * (1.0 - inner)).min(step);
        Bands {
            n: room,
            from: 0,
            total,
            among: (0, total),
            step,
            bar,
            first: OUTER_PAD * step,
            half: bar / 2.0,
            at: Vec::new(),
        }
    }
    /// Categories laid edge to edge, without outer padding: a column chart whose axes are both
    /// hidden (Power BI Desktop 2.160.1151.0: the first bar at the plot's start, the last bar's
    /// end at its end); it scrolls only when a category would be narrower than `min_w`.
    pub(crate) fn edge(total: usize, len: f32, inner: f32, min_w: f32) -> Bands {
        let inner = clampf(inner, 0.0, 0.9);
        let total = total.max(1);
        let len = len.max(1.0);
        let mut n = total;
        let mut step = len / (n as f32 - inner);
        if step < min_w && n > 1 {
            n = ((len / min_w + inner).floor().max(1.0) as usize).min(total);
            step = len / (n as f32 - inner);
        }
        Bands {
            n,
            from: 0,
            total,
            among: (0, total),
            step,
            bar: step * (1.0 - inner) * BAR_SLOT,
            first: 0.0,
            half: step * (1.0 - inner) / 2.0,
            at: Vec::new(),
        }
    }
    /// Columns over a continuous date axis: each at its date, the first and last half a pixel
    /// inside the ends, bars as wide as the smallest gap less the inner padding
    /// ([`TimeAxis::bars`]); never scrolls.
    pub(crate) fn time(ta: &TimeAxis, len: f32, inner: f32) -> Bands {
        let (s, bar) = ta.bars(len, clampf(inner, 0.0, 0.9));
        let at: Vec<f32> = ta.t.iter().map(|t| 0.5 + ((t - ta.lo) * s) as f32).collect();
        let total = at.len().max(1);
        Bands {
            n: total,
            from: 0,
            total,
            among: (0, total),
            step: ((ta.gap * s) as f32).max(0.1),
            bar,
            first: 0.5,
            half: bar / 2.0,
            at,
        }
    }
    /// Offset of category `i`'s first bar from the start of the axis (categories before
    /// [`Bands::from`] lie before it).
    pub(crate) fn x(&self, i: usize) -> f32 {
        self.at
            .get(i)
            .copied()
            .unwrap_or(self.first + (i as f32 - self.from as f32) * self.step)
    }
    /// Centre of category `i` (its label).
    pub(crate) fn mid(&self, i: usize) -> f32 {
        self.x(i) + self.half
    }
    pub(crate) fn scrolls(&self) -> bool {
        self.n < self.total
    }
    /// The bands of categories that are a window of a larger result's (`ChartData::among`).
    pub(crate) fn among(mut self, among: Option<(usize, usize)>) -> Bands {
        self.among = among.unwrap_or(self.among);
        self
    }
    /// The same bands from category `want` of the whole result (the reader's scroll position,
    /// `RenderOptions::scroll`), the last categories ending the axis at most; from the first
    /// when they do not scroll.
    pub(crate) fn scroll_to(mut self, want: usize) -> Bands {
        self.from = if self.scrolls() && self.at.is_empty() {
            let (before, all) = self.among;
            let first = crate::hits::ScrollView::first_of(want, all, self.n);
            crate::hits::ScrollView::first_of(first.saturating_sub(before), self.total, self.n)
        } else {
            0
        };
        self
    }
    /// The first category drawn, in the whole result, and how many it has.
    fn place(&self) -> (usize, usize) {
        let (before, all) = self.among;
        (before.saturating_add(self.from), all)
    }
    /// The categories drawn.
    pub(crate) fn shown(&self) -> std::ops::Range<usize> {
        self.from..self.from.saturating_add(self.n).min(self.total)
    }
}

/// The category gap of a chart (`categoryAxis.innerPadding`, default 20 %).
pub(crate) fn inner_pad(f: &Fmt) -> f32 {
    f.x.inner_padding.unwrap_or(INNER_PAD)
}

/// Minimum category width (`preferredCategoryWidth`, default 20 px).
pub(crate) fn min_cat(f: &Fmt) -> f32 {
    f.x.category_width.unwrap_or(MIN_CATEGORY)
}

/// The scroll bar: a light track along the plot and a darker thumb for the categories shown, at
/// the reader's place; `bare` (a column chart with both axes hidden) takes the darker thumb
/// Desktop draws there. `strip` is the track's start and end along the axis and its place
/// across it, `area` (x, y, w, h) where the wheel scrolls the categories (#35).
pub(crate) fn scroll_bar(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    horiz: bool,
    bare: bool,
    (a0, a1, at): (f32, f32, f32),
    b: &Bands,
    area: (f32, f32, f32, f32),
) {
    let len = (a1 - a0).max(0.0);
    let (start, tl) = thumb_of(b, len);
    let thumb = if bare {
        ctx.scroll_thumb_bare
    } else {
        ctx.scroll_thumb
    };
    let t = if bare { SCROLL_BARE } else { SCROLL };
    let strip = if horiz {
        cv.rect(at, a0, t, len, ctx.scroll_track, 1.0);
        cv.rect(at, a0 + start, t, tl, thumb, 1.0);
        (at, a0, t, len)
    } else {
        cv.rect(a0, at, len, t, ctx.scroll_track, 1.0);
        cv.rect(a0 + start, at, tl, t, thumb, 1.0);
        (a0, at, len, t)
    };
    scroll_region(cv, ctx, b, !horiz, strip, (start, tl), area);
}

/// The scroll bar under a waterfall's steps under Fluent 2: `SCROLL_STEPS` thick, its track and
/// thumb the `step_scroll_*` tokens at Desktop's opacities; `area` as [`scroll_bar`]'s.
pub(crate) fn stepped_scroll_bar(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    (a0, a1): (f32, f32),
    at: f32,
    b: &Bands,
    area: (f32, f32, f32, f32),
) {
    let len = (a1 - a0).max(0.0);
    let (start, tl) = thumb_of(b, len);
    let t = SCROLL_STEPS;
    cv.rect(a0, at, len, t, ctx.step_scroll_track, STEP_TRACK_ALPHA);
    cv.rect(a0 + start, at, tl, t, ctx.step_scroll_thumb, STEP_THUMB_ALPHA);
    scroll_region(cv, ctx, b, true, (a0, at, len, t), (start, tl), area);
}

/// A category scroll bar's thumb along a `len` long track: its start from the track's and its
/// length, the share of the categories shown.
fn thumb_of(b: &Bands, len: f32) -> (f32, f32) {
    let (first, all) = b.place();
    let tl = len * b.n as f32 / all.max(1) as f32;
    let start = crate::hits::ScrollView::thumb_at(len, tl, first, all, b.n);
    (start, tl)
}

/// Where the app lays a chart's category scroll bar (`strip`, x, y, w, h) and scrolls it.
fn scroll_region(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    b: &Bands,
    across: bool,
    strip: (f32, f32, f32, f32),
    thumb: (f32, f32),
    area: (f32, f32, f32, f32),
) {
    let (first, all) = b.place();
    let v = crate::hits::ScrollView {
        unit: "categories",
        across,
        second: false,
        first,
        shown: b.n,
        count: all,
        all,
        step: b.step,
        per: 1,
        bar: strip,
        thumb,
        track: (0.0, if across { strip.2 } else { strip.3 }),
    };
    crate::hits::scroll_view(cv, ctx, area, v);
}

// --- category labels -------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CatMode {
    Flat,
    /// Word-wrapped, at most this many lines.
    Wrap(Vec<Vec<String>>),
    /// Turned by this many degrees (35 or 90), cut to `len` pixels.
    Turn(f32),
}

/// Labels under a vertical chart's categories.
#[derive(Debug, Clone)]
pub(crate) struct CatLabels {
    pub mode: CatMode,
    /// Room under the plot.
    pub h: f32,
    /// Longest label (turned labels).
    pub len: f32,
    pub px: f32,
    /// One label in how many is drawn (upright ones are left out by their own rule).
    pub every: usize,
}

impl CatLabels {
    /// Where the level label `i`, `text`, is centred to be whole in a visual `w` px wide, `x`
    /// being its tick: a date at an end of the axis may be wider than the room beside it.
    pub(crate) fn within(&self, ctx: &Ctx<'_>, i: usize, text: &str, x: f32, w: f32) -> f32 {
        let wide = match &self.mode {
            CatMode::Flat => tw(ctx, text, self.px),
            CatMode::Wrap(all) => {
                let lines = all.get(i).map(Vec::as_slice).unwrap_or_default();
                lines.iter().map(|l| tw(ctx, l, self.px)).fold(0.0, f32::max)
            }
            CatMode::Turn(_) => return x,
        };
        let half = (wide / 2.0).min(w / 2.0);
        x.min(w - half).max(half)
    }
}

impl CatLabels {
    /// Where the label `text` is centred, `x` being its category's middle: one that stands for its neighbours
    /// too may be wider than the room beside it in a visual `w` px wide.
    pub(crate) fn apart(&self, ctx: &Ctx<'_>, i: usize, text: &str, x: f32, w: f32) -> f32 {
        match self.every {
            0 | 1 => x,
            _ => self.within(ctx, i, text, x, w),
        }
    }
}

/// `s` in lines of whole words at most `w` wide; `None` when a word is wider.
pub(crate) fn words_wrap(ctx: &Ctx<'_>, s: &str, w: f32, px: f32) -> Option<Vec<String>> {
    let direction = bidi::paragraph(s);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace().take(40) {
        if tw(ctx, word, px) > w {
            return None;
        }
        let cand = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if tw(ctx, &cand, px) <= w || cur.is_empty() {
            cur = cand;
        } else {
            lines.push(bidi::line_of(direction, std::mem::take(&mut cur)));
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(bidi::line_of(direction, cur));
    }
    Some(lines)
}

/// The most names of an axis one stands for before they are turned ([`crate::data::Axis::fewer`]).
const MOST_APART: usize = 3;

/// How Desktop lays out category labels under columns: flat when every label fits its
/// category, else word-wrapped when every word fits (within the label room), else turned 35°
/// (90° when categories are narrower than two label heights), cut with an ellipsis to the label
/// room (`maxMarginFactor` of the chart height). `scrolls`: the chart shows some of its categories
/// only.
pub(crate) fn cat_labels(
    ctx: &Ctx<'_>,
    cats: &[String],
    (step, scrolls): (f32, bool),
    px: f32,
    chart_h: f32,
    f: &Fmt,
) -> CatLabels {
    let lh = line_h(px);
    // a quarter of the chart (Desktop 2.158 keeps 25 % even when a theme's `maxMarginFactor`
    // says 50)
    let room = (MAX_MARGIN * chart_h).max(lh);
    let widest = cats
        .iter()
        .take(400)
        .map(|c| tw(ctx, c, px))
        .fold(0.0f32, f32::max);
    let flat_h = 2.8 + lh + 5.7;
    // labels keep a gap between them (Desktop 2.158: 43.6 px labels stay flat on 54 px
    // categories and turn on 47 px ones)
    let fit_w = step - px * 0.4;
    if widest <= fit_w {
        return CatLabels {
            mode: CatMode::Flat,
            h: flat_h,
            len: widest,
            px,
            every: 1,
        };
    }
    let max_lines = ((room / lh).floor() as usize).clamp(1, 4);
    let wrapped: Option<Vec<Vec<String>>> = cats
        .iter()
        .take(400)
        .map(|c| words_wrap(ctx, c, fit_w, px).filter(|l| l.len() <= max_lines))
        .collect();
    if let Some(w) = wrapped {
        // each label breaks only where it does not fit: Power BI Desktop 2.160.1233.0 kept "Jul
        // 25" on one line next to "Aug" over "25" (Desktop 2.158 broke them alike)
        let lines = w.iter().map(Vec::len).max().unwrap_or(1).max(1);
        return CatLabels {
            mode: CatMode::Wrap(w),
            h: flat_h + (lines - 1) as f32 * (lh + 5.0),
            len: widest,
            px,
            every: 1,
        };
    }
    if f.x.fewer
        && let Some(every) = (2..=MOST_APART).find(|k| widest <= step * *k as f32 - px * 0.4)
    {
        return CatLabels {
            mode: CatMode::Flat,
            h: flat_h,
            len: widest,
            px,
            every,
        };
    }
    // 90° on 20 px categories at 8 pt, still 35° on 24.2 px ones at 9 pt (Desktop 2.158): the
    // switch lies between 1.88 and 2.02 font sizes. A scrolling chart decides on its preferred
    // category width (20 px), not on the wider step it lays the bands out with (a 28-product
    // chart at 8 pt turns its labels 90°; so did Desktop 2.161.851.0's 240 px charts of 8
    // categories 22 px apart, G227).
    let min_w = min_cat(f);
    let w = if scrolls || step < min_w * 1.1 {
        step.min(min_w)
    } else {
        step
    };
    let deg = if w < px * 1.9 || f.x.upright {
        90.0f32
    } else {
        35.0
    };
    let (s, c) = deg.to_radians().sin_cos();
    // the turned label's height: its length times sin, plus its own height times cos
    let len = widest.min(((room - lh * c) / s).max(lh));
    // Desktop reserves the whole label room for turned labels (2.5 px more at 35°, 14.5 at 90°)
    let more = if deg >= 90.0 { 14.5 } else { 2.5 };
    CatLabels {
        mode: CatMode::Turn(deg),
        h: if f.x.close {
            room.min(len * s + lh * c) + more
        } else {
            room + more
        },
        len,
        px,
        every: 1,
    }
}

/// The labels under a waterfall breakdown's steps (Power BI Desktop 2.161.732.0, thirteen
/// waterfalls, docs/dev/render.md *Waterfall*): flat when every label fits its step,
/// else turned, never wrapped: 90° when the steps scroll, 35° when they do not. A 90° label
/// starts 6 px under the plot and the band holds the longest label and 12 px more before the
/// scroll bar; a 35° band holds the longest label turned and 15.5 px more. Labels are cut to
/// half the chart's height.
pub(crate) fn step_labels(
    ctx: &Ctx<'_>,
    labels: &[String],
    bands: &Bands,
    px: f32,
    chart_h: f32,
) -> CatLabels {
    let lh = line_h(px);
    let widest = labels
        .iter()
        .skip(bands.from)
        .take(bands.n)
        .map(|c| tw(ctx, c, px))
        .fold(0.0f32, f32::max);
    if widest <= bands.step - px * 0.4 {
        return CatLabels {
            mode: CatMode::Flat,
            h: 2.8 + lh + 5.7,
            len: widest,
            px,
            every: 1,
        };
    }
    let len = widest.min((chart_h * 0.5).max(lh));
    if bands.scrolls() {
        return CatLabels {
            mode: CatMode::Turn(90.0),
            h: 6.0 + len + 12.0,
            len,
            px,
            every: 1,
        };
    }
    let (s, c) = 35f32.to_radians().sin_cos();
    CatLabels {
        mode: CatMode::Turn(35.0),
        h: 1.6 + len * s + lh * c + 15.5,
        len,
        px,
        every: 1,
    }
}

/// The flat labels of a time axis' ticks, the widest `widest` px.
pub(crate) fn tick_labels(px: f32, widest: f32) -> CatLabels {
    CatLabels {
        mode: CatMode::Flat,
        h: 2.8 + line_h(px) + 5.7,
        len: widest,
        px,
        every: 1,
    }
}

/// How much higher a row of upright category labels sits under Fluent 2: Power BI Desktop 2.161 drew
/// 14 px names 4 px above BIcraft's under columns of the same height (G334, one chart measured).
const ROW_RISE: f32 = 4.0;

#[allow(clippy::too_many_arguments)]
/// Draws [`cat_labels`] under the plot (`bottom`), the categories `shown` (wrapped labels
/// counted from its start), category `i` centred at `x_of(i)`.
pub(crate) fn draw_cat_labels(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    cl: &CatLabels,
    cats: &[String],
    shown: std::ops::Range<usize>,
    step: f32,
    color: Rgb,
    x_of: &dyn Fn(usize) -> f32,
    bottom: f32,
) {
    let px = cl.px;
    let lh = line_h(px);
    // the top of an upright row's first line
    let row = bottom + 2.8
        - if crate::charts::fluent2_bars(ctx) {
            ROW_RISE
        } else {
            0.0
        };
    let start = shown.start;
    // upright labels closer than their height: one in every few
    let every = match cl.mode {
        CatMode::Turn(deg) if deg >= 90.0 => ((px * 0.95 / step.max(0.1)).ceil() as usize).max(1),
        _ => cl.every.max(1),
    };
    for i in (shown.start..shown.end.min(cats.len())).step_by(every) {
        let c = cats.get(i).map(String::as_str).unwrap_or("");
        let x = x_of(i);
        match &cl.mode {
            CatMode::Flat => {
                let t = fit(ctx, c, (step * every as f32).max(px), px);
                tx(cv, ctx, x, row + lh / 2.0, &t, px, color, Anchor::Middle);
            }
            CatMode::Wrap(all) => {
                let lines = all.get(i.saturating_sub(start)).cloned().unwrap_or_default();
                let k = lines.len().max(1) as f32;
                let top = row + lh / 2.0 + (k - 1.0) * 7.7 - (k - 1.0) * lh / 2.0;
                for (j, l) in lines.iter().enumerate() {
                    tx(cv, ctx, x, top + j as f32 * lh, l, px, color, Anchor::Middle);
                }
            }
            CatMode::Turn(deg) => {
                let t = fit(ctx, c, cl.len, px);
                if *deg >= 90.0 {
                    tx_rot(cv, ctx, x, bottom + 6.0, &t, px, color, Anchor::End, -90.0);
                } else {
                    // a label hanging left of the body's edge is cut there (Desktop cut the
                    // first of a waterfall's long turned labels to "Central me…")
                    let (sin, cos) = deg.to_radians().sin_cos();
                    let room = ((x - lh * 0.5 * sin) / cos.max(0.1)).max(px);
                    let t = if room < cl.len { fit(ctx, c, room, px) } else { t };
                    tx_rot(cv, ctx, x, bottom + lh * 0.45, &t, px, color, Anchor::End, -deg);
                }
            }
        }
    }
}

/// How far left of its category centre the first turned label reaches (35° labels hang to the
/// left; Desktop moves the plot right so that it stays inside the visual). `margin` is the room
/// kept beyond the label's end: 8 px beside a value axis, none when the value axis is hidden
/// (Power BI Desktop 2.160.1151.0, 2026-12-04: the first column 23 px from the edge of a 200 px
/// visual whose value axis is hidden, where the 8 px put it at 32 px; docs/dev/render.md, "Category labels").
pub(crate) fn first_label_reach(ctx: &Ctx<'_>, cl: &CatLabels, first: &str, margin: f32) -> f32 {
    match cl.mode {
        CatMode::Turn(deg) if deg < 90.0 => {
            let lh = line_h(cl.px);
            let (s, c) = deg.to_radians().sin_cos();
            let w = tw(ctx, first, cl.px).min(cl.len);
            w * c + lh * 0.5 * s + margin
        }
        _ => 0.0,
    }
}

// --- data labels -----------------------------------------------------------------------------

/// Where a data label goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LabelPos {
    OutsideEnd,
    InsideEnd,
    InsideCenter,
    InsideBase,
}

/// One series' data label settings: the report's `labels`, then its `series_labels` entry.
#[derive(Debug, Clone)]
pub(crate) struct LabelStyle {
    pub show: bool,
    pub pos: Option<LabelPos>,
    pub color: Option<Rgb>,
    pub units: Option<f64>,
    pub precision: Option<usize>,
    pub background: Option<(Rgb, f32)>,
    pub px: Option<f32>,
    /// The labels' font family as set (`font_family`, a CSS family list), else Desktop's default
    /// label font.
    pub family: Option<String>,
}

/// The least height of a stacked segment that gets its inside label, for a label of `px`
/// pixels: the label's text box. Power BI Desktop 2.160.1151.0 (2026-12-04) labelled a stacked
/// segment at least about 1.0 times the font size high in its default label font and 1.3 times
/// in Segoe UI (no label on a 14 px segment with 12 px Segoe UI labels, nor on a 13 px one in the
/// finance template's Segoe UI bridge chart). A list whose first family is not Segoe UI takes the
/// default label font's rule (BIcraft's choice: other fonts were not compared).
pub(crate) fn min_segment(st: &LabelStyle, px: f32) -> f32 {
    let first = st
        .family
        .as_deref()
        .and_then(|f| f.split(',').next())
        .map(|f| {
            f.trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let segoe = first.starts_with("segoe") || first.starts_with("wf_segoe");
    px * if segoe { 1.3 } else { 1.0 }
}

fn merge_label(st: &mut LabelStyle, l: &Value) {
    if let Some(b) = get(l, "show").as_bool() {
        st.show = b;
    }
    let pos = sk(l, "position").to_ascii_lowercase();
    match pos.as_str() {
        "outsideend" | "outside" | "above" => st.pos = Some(LabelPos::OutsideEnd),
        "insideend" => st.pos = Some(LabelPos::InsideEnd),
        "insidecenter" | "inside" => st.pos = Some(LabelPos::InsideCenter),
        "insidebase" | "under" => st.pos = Some(LabelPos::InsideBase),
        "auto" => st.pos = None,
        _ => {}
    }
    if let Some(c) = Rgb::from_value(get(l, "color")) {
        st.color = Some(c);
    }
    if let Some(u) = fin(get(l, "display_units")) {
        st.units = (u > 0.0).then_some(u);
    }
    if let Some(p) = fin(get(l, "precision")) {
        st.precision = Some(p.clamp(0.0, 10.0) as usize);
    }
    if let Some(p) = fin(get(l, "font_size")) {
        st.px = Some(clampf(p as f32, 6.0, 40.0) * crate::data::PT);
    }
    let fam = sk(l, "font_family");
    if !fam.trim().is_empty() {
        st.family = Some(fam.chars().take(200).collect());
    }
    if let Some(on) = get(l, "background").as_bool() {
        if on {
            let c = Rgb::from_value(get(l, "background_color"))
                .or(st.background.map(|b| b.0))
                .unwrap_or(Rgb(0xff, 0xff, 0xff));
            let t = fin(get(l, "background_transparency")).map_or(0.0, |t| t.clamp(0.0, 100.0)) as f32;
            st.background = Some((c, 1.0 - t / 100.0));
        } else {
            st.background = None;
        }
    }
}

fn base_style(f: &Fmt) -> LabelStyle {
    LabelStyle {
        show: f.labels == Some(true),
        pos: None,
        color: None,
        units: None,
        precision: None,
        background: None,
        px: None,
        family: None,
    }
}

/// Whether `e`, an entry of `format.series_labels` or `format.series_lines`, is set for the series `s`:
/// its data column, or its value of the legend.
fn is_set_for(e: &Value, s: &Series, same: TextIdentity) -> bool {
    match e.get("value") {
        Some(x) => s.j.is_none() && crate::data::sel_key(same, x) == crate::data::sel_key(same, &s.raw),
        None => {
            let column = get(e, "column").as_u64().and_then(|c| usize::try_from(c).ok());
            column.is_some() && column == s.j
        }
    }
}

/// The most entries read of `format.series_labels` and of `format.series_lines`.
const MAX_ENTRIES: usize = 200;

/// The label style of every series (`format.labels`, `format.series_labels` by data column or by value
/// of the legend).
pub(crate) fn label_styles(f: &Fmt, ser: &[&Series], same: TextIdentity) -> Vec<LabelStyle> {
    let mut base = base_style(f);
    let l = get(&f.raw, "labels");
    merge_label(&mut base, l);
    if let Some(b) = f.labels {
        base.show = b;
    }
    let per = crate::data::arr(get(&f.raw, "series_labels"));
    ser.iter()
        .map(|s| {
            let mut st = base.clone();
            for e in per.iter().take(MAX_ENTRIES) {
                if is_set_for(e, s, same) {
                    merge_label(&mut st, e);
                }
            }
            st
        })
        .collect()
}

/// A data label's text: the series' display units and precision, else (auto) the labels' unit
/// ([`label_unit`]) with one decimal in thousands (`7,3K`, as Desktop) and two above, else the
/// measure's format string.
pub(crate) fn label_text(x: f64, col: &ColFmt, st: &LabelStyle, axis_unit: f64, ctx: &Ctx<'_>) -> String {
    match (st.units, st.precision) {
        (None, None) if axis_unit > 1.0 => {
            let decimals = if axis_unit == 1e3 { 1 } else { 2 };
            fmt_label(x, Some(col), &ctx.loc, Some(axis_unit), Some(decimals))
        }
        (None, None) => fmt_label(x, Some(col), &ctx.loc, Some(1.0), None),
        (u, p) => fmt_label(x, Some(col), &ctx.loc, u.or(Some(axis_unit)), p),
    }
}

/// A placed data label, drawn after the bars.
#[derive(Debug, Clone)]
pub(crate) struct Label {
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub color: Rgb,
    pub anchor: Anchor,
    pub bg: Option<(Rgb, f32)>,
    pub px: f32,
    /// Another height for the label when another label holds its place (a line's label: under its
    /// point).
    pub other: Option<f32>,
}

impl Label {
    /// The ink of the label's digits drawn at height `y`: left, top, right, bottom.
    fn ink(&self, ctx: &Ctx<'_>, y: f32) -> (f32, f32, f32, f32) {
        let w = tw(ctx, &self.text, self.px);
        let x0 = match self.anchor {
            Anchor::Start => self.x,
            Anchor::End => self.x - w,
            Anchor::Middle => self.x - w / 2.0,
        };
        (x0, y - self.px * 0.4, x0 + w, y + self.px * 0.4)
    }
}

/// An inside label's colour: the series' or the visual's colour as set, else the theme's
/// background colour `bg` (white in the default and Fluent 2 themes), whatever the bar's fill.
/// Power BI Desktop 2.160.1233.0 (2026-12-08) drew automatic inside labels of stacked bars and
/// columns white on 40 fills from #FFFFFF and #FFFF00 to black, and a visual's `#333333` on black;
/// 2.161.732.0 (2026-12-16) drew them in a dark theme's background colour (#1E2130) over its
/// light fills (docs/formats/chart-labels.md).
pub(crate) fn inside_color(st: &LabelStyle, bg: Rgb) -> Rgb {
    st.color.unwrap_or(bg)
}

/// The colour of an outside label that BIcraft moves inside the end of its negative bar, filled
/// with `fill` (R50, a place Desktop never gives it): the colour set for it when it reads there,
/// else the more readable of the theme's background colour `bg` and that colour. A colour chosen
/// for the page is often close to the bar's.
pub(crate) fn moved_color(st: &LabelStyle, bg: Rgb, fill: Rgb) -> Rgb {
    let own = inside_color(st, bg);
    if own.contrast(fill) >= 4.5 || own.contrast(fill) >= bg.contrast(fill) {
        own
    } else {
        bg
    }
}

/// A plot lower or narrower than this gives up what surrounds it ([`lighter`]).
pub(crate) const CRAMPED: f32 = 16.0;

/// `f` without the next thing around a plot too low (`low`) or too narrow (`thin`) to be read, or
/// `None` when nothing is left to give up: under the plot the axis title, the axis labels, then
/// the legend; beside it the axis title, then the axis labels; last the data labels. `horiz`:
/// the categories run down the side (bars). BIcraft's choice (what Desktop gives up first was not
/// observed): a small chart without its axis says more than an empty box.
pub(crate) fn lighter(f: &Fmt, low: bool, thin: bool, horiz: bool) -> Option<Fmt> {
    let mut g = f.clone();
    let off = |g: &mut Fmt, under: bool| -> bool {
        let ax = if under == horiz { &mut g.y } else { &mut g.x };
        if ax.title {
            ax.title = false;
        } else if ax.show {
            ax.show = false;
        } else if !under && g.y2.show {
            g.y2.show = false;
        } else {
            return false;
        }
        true
    };
    let mut changed = low && off(&mut g, true);
    changed |= thin && off(&mut g, false);
    if !changed && low && g.legend_show != Some(false) {
        g.legend_show = Some(false);
        changed = true;
    }
    let labelled = g.labels == Some(true) || !get(&g.raw, "series_labels").is_null();
    if !changed && (low || thin) && labelled {
        g.labels = Some(false);
        if let Some(o) = g.raw.as_object_mut() {
            o.remove("series_labels");
        }
        changed = true;
    }
    changed.then_some(g)
}

/// How far two labels may run into each other sideways and still both be read (px).
const LABEL_TOUCH: f32 = 1.0;

/// Draws the data labels in their order, none over another: a label whose place is taken goes to
/// its other one ([`Label::other`]) or is left out (G146: which ones Desktop leaves out was not
/// observed, the order is BIcraft's choice).
pub(crate) fn draw_labels(cv: &mut Canvas, ctx: &Ctx<'_>, labels: &[Label]) {
    // the labels drawn, by the 64 px columns of the plot they reach
    let mut taken: std::collections::HashMap<i32, Vec<(f32, f32, f32, f32)>> =
        std::collections::HashMap::new();
    let cells = |b: &(f32, f32, f32, f32)| ((b.0 / 64.0).floor() as i32)..=((b.2 / 64.0).floor() as i32);
    let width = cv.pm.width() as f32 / cv.scale.max(0.01);
    for l in labels {
        // a centred label at the visual's side is moved in rather than cut
        let mut l = l.clone();
        let half = tw(ctx, &l.text, l.px) / 2.0;
        if l.anchor == Anchor::Middle && half * 2.0 < width {
            l.x = clampf(l.x, half, width - half);
        }
        let mut at = None;
        for y in std::iter::once(l.y).chain(l.other) {
            let b = l.ink(ctx, y);
            let free = cells(&b)
                .filter_map(|k| taken.get(&k))
                .flatten()
                .all(|q| b.2.min(q.2) - b.0.max(q.0) <= LABEL_TOUCH || b.3.min(q.3) - b.1.max(q.1) <= 0.0);
            if free {
                at = Some((y, b));
                break;
            }
        }
        let Some((y, b)) = at else { continue };
        for k in cells(&b) {
            taken.entry(k).or_default().push(b);
        }
        if let Some(bg) = l.bg {
            label_box(cv, ctx, l.x, y, &l.text, l.px, l.anchor, bg);
        }
        tx(cv, ctx, l.x, y, &l.text, l.px, l.color, l.anchor);
    }
}

/// A value label cut to `w`: empty rather than its ellipsis alone, which says nothing.
pub(crate) fn fit_value(ctx: &Ctx<'_>, t: &str, w: f32, px: f32) -> String {
    let t = crate::charts::fit(ctx, t, w, px);
    if t == "…" { String::new() } else { t }
}

/// One tick label in how many is drawn on a vertical axis `len` px long with `n` ticks, so that
/// two of them never run into each other.
pub(crate) fn tick_every(len: f32, n: usize, px: f32) -> usize {
    let gap = len / n.saturating_sub(1).max(1) as f32;
    ((px * 0.95 / gap.max(0.1)).ceil() as usize).max(1)
}

/// A data label's background (`labels.background`): a rounded box 8 px beyond the text `t`
/// anchored at (x, y), in colour `bg` (colour, opacity).
#[allow(clippy::too_many_arguments)]
pub(crate) fn label_box(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    x: f32,
    y: f32,
    t: &str,
    px: f32,
    anchor: Anchor,
    bg: (Rgb, f32),
) {
    let w = tw(ctx, t, px) + 16.0;
    let h = line_h(px) + 2.4;
    let x0 = match anchor {
        Anchor::Start => x - 8.0,
        Anchor::End => x - w + 8.0,
        Anchor::Middle => x - w / 2.0,
    };
    cv.round_rect(x0, y - h / 2.0, w, h, 3.0, Some(bg), None);
}

/// The data labels' background (`format.labels`: `background`, `background_color`,
/// `background_transparency`), when it is on.
pub(crate) fn label_background(f: &Fmt) -> Option<(Rgb, f32)> {
    let mut st = base_style(f);
    merge_label(&mut st, get(&f.raw, "labels"));
    st.background
}

// --- line styles -----------------------------------------------------------------------------

/// A line series' stroke and markers (`format.lines`, then its `series_lines` entry).
#[derive(Debug, Clone, Copy)]
pub(crate) struct LineStyle {
    pub width: f32,
    pub dash: Dash,
    pub marker: Option<f32>,
    pub marker_color: Option<Rgb>,
    pub show: bool,
    /// The line's shape between its points (`lineChartType`).
    pub curve: Curve,
}

/// How a line joins its points (`lineStyles.lineChartType`): `linear` straight segments,
/// `smooth` a monotone cubic curve, `step` steps at the middle between two points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Curve {
    #[default]
    Linear,
    Smooth,
    Step,
}

/// `own_marker`: whether the entry's `show_marker` counts (not for a series' entry when the
/// visual has one line measure, see [`line_styles`]).
fn merge_line(st: &mut LineStyle, l: &Value, style: &mut String, own_marker: bool) {
    if let Some(w) = fin(get(l, "width")) {
        st.width = clampf(w as f32, 0.5, 10.0);
    }
    if !sk(l, "style").is_empty() {
        *style = sk(l, "style").to_ascii_lowercase();
    }
    if let Some(b) = get(l, "show_marker").as_bool().filter(|_| own_marker) {
        st.marker = b.then_some(st.marker.unwrap_or(0.0));
    }
    if let Some(s) = fin(get(l, "marker_size"))
        && st.marker.is_some()
    {
        st.marker = Some(clampf(s as f32, 1.0, 20.0));
    }
    if let Some(c) = Rgb::from_value(get(l, "marker_color")) {
        st.marker_color = Some(c);
    }
    if let Some(b) = get(l, "show").as_bool() {
        st.show = b;
    }
    match sk(l, "chart_type").to_ascii_lowercase().as_str() {
        "smooth" => st.curve = Curve::Smooth,
        "step" => st.curve = Curve::Step,
        "linear" => st.curve = Curve::Linear,
        _ => {}
    }
    if get(l, "stepped").as_bool() == Some(true) {
        st.curve = Curve::Step;
    }
}

/// The line style of every series. A series' own `show_marker` counts only when the visual has
/// more than one line measure (`lines`: the columns of its line series): Power BI Desktop
/// 2.160.1233.0 (2026-12-08) drew markers by a `metadata` selector on line charts of two
/// measures and combos of two lines, and ignored it on a visual's only line (a line chart of one
/// measure, a combo of one line), where only the visual's `showMarker` counts.
pub(crate) fn line_styles(
    f: &Fmt,
    ser: &[&Series],
    lines: &[Option<usize>],
    same: TextIdentity,
) -> Vec<LineStyle> {
    let mut cols: Vec<usize> = lines.iter().flatten().copied().collect();
    cols.sort_unstable();
    cols.dedup();
    let series_markers = cols.len() > 1;
    let mut base = LineStyle {
        width: 2.0,
        dash: None,
        marker: None,
        marker_color: None,
        show: true,
        curve: Curve::Linear,
    };
    let mut style = String::new();
    merge_line(&mut base, get(&f.raw, "lines"), &mut style, true);
    let per = crate::data::arr(get(&f.raw, "series_lines"));
    ser.iter()
        .map(|s| {
            let mut st = base;
            let mut sty = style.clone();
            for e in per.iter().take(MAX_ENTRIES) {
                if is_set_for(e, s, same) {
                    merge_line(&mut st, e, &mut sty, series_markers);
                }
            }
            let w = st.width;
            st.dash = match sty.as_str() {
                "dashed" => Some((w * 3.0, w * 2.0)),
                "dotted" => Some((w * 0.01, w * 2.0)),
                _ => None,
            };
            // Desktop's default marker: 5 px (`markerSize`), a circle of that radius
            st.marker = st.marker.map(|m| if m <= 0.0 { 5.0 } else { m });
            st
        })
        .collect()
}

/// The tangents of a monotone cubic through `pts` (x increasing): at an inner point, 0 where
/// the line turns, else the smallest of the two secants and half their weighted mean (Steffen's
/// method, 1990); at an end, the one making the first or last piece a parabola, (3s − t) / 2. As
/// Power BI Desktop 2.160.1233.0 drew `lineChartType` smooth (docs/dev/render.md, "Lines and areas").
pub(crate) fn monotone_tangents(pts: &[(f32, f32)]) -> Vec<f32> {
    let n = pts.len();
    let secant = |i: usize| -> (f32, f32) {
        match (pts.get(i), pts.get(i + 1)) {
            (Some(a), Some(b)) => {
                let h = b.0 - a.0;
                (
                    h,
                    if h.abs() > f32::EPSILON {
                        (b.1 - a.1) / h
                    } else {
                        0.0
                    },
                )
            }
            _ => (0.0, 0.0),
        }
    };
    let mut t = vec![0.0f32; n];
    if n < 3 {
        let (_, s) = secant(0);
        return vec![s; n];
    }
    for i in 1..n - 1 {
        let ((h0, s0), (h1, s1)) = (secant(i - 1), secant(i));
        let p = if (h0 + h1).abs() > f32::EPSILON {
            (s0 * h1 + s1 * h0) / (h0 + h1)
        } else {
            0.0
        };
        let v = (s0.signum() + s1.signum()) * s0.abs().min(s1.abs()).min(0.5 * p.abs());
        if let Some(x) = t.get_mut(i) {
            *x = if s0 == 0.0 || s1 == 0.0 || v.is_nan() {
                0.0
            } else {
                v
            };
        }
    }
    let (_, s_first) = secant(0);
    let (_, s_last) = secant(n - 2);
    let t1 = t.get(1).copied().unwrap_or(0.0);
    let tl = t.get(n - 2).copied().unwrap_or(0.0);
    if let Some(x) = t.first_mut() {
        *x = (3.0 * s_first - t1) / 2.0;
    }
    if let Some(x) = t.last_mut() {
        *x = (3.0 * s_last - tl) / 2.0;
    }
    t
}

/// The cubic Bezier pieces of a smooth line through `pts`: for each pair of neighbours, the
/// two control points a third of the way along x, on their tangents ([`monotone_tangents`]).
pub(crate) fn smooth_controls(pts: &[(f32, f32)]) -> Vec<((f32, f32), (f32, f32))> {
    let t = monotone_tangents(pts);
    pts.windows(2)
        .zip(t.windows(2))
        .map(|(p, tt)| match (p, tt) {
            ([a, b], [ta, tb]) => {
                let h = (b.0 - a.0) / 3.0;
                ((a.0 + h, a.1 + ta * h), (b.0 - h, b.1 - tb * h))
            }
            _ => ((0.0, 0.0), (0.0, 0.0)),
        })
        .collect()
}

/// The points to draw a line through `pts` with `curve`: the points themselves (linear), the
/// smooth curve flattened to 16 points a piece, or the steps (a horizontal half-way to the next
/// point, a vertical, a horizontal), so an area under the line follows the same shape.
pub(crate) fn curve_points(pts: &[(f32, f32)], curve: Curve) -> Vec<(f32, f32)> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    match curve {
        Curve::Linear => pts.to_vec(),
        Curve::Step => {
            let mut out = Vec::with_capacity(pts.len().saturating_mul(3));
            for w in pts.windows(2) {
                if let [a, b] = w {
                    let mid = (a.0 + b.0) / 2.0;
                    out.extend([*a, (mid, a.1), (mid, b.1)]);
                }
            }
            out.extend(pts.last().copied());
            out
        }
        Curve::Smooth => {
            const STEPS: usize = 16;
            let mut out = Vec::with_capacity(pts.len().saturating_mul(STEPS));
            for (w, (c1, c2)) in pts.windows(2).zip(smooth_controls(pts)) {
                if let [a, b] = w {
                    for k in 0..STEPS {
                        let u = k as f32 / STEPS as f32;
                        let v = 1.0 - u;
                        let (k0, k1, k2, k3) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
                        out.push((
                            k0 * a.0 + k1 * c1.0 + k2 * c2.0 + k3 * b.0,
                            k0 * a.1 + k1 * c1.1 + k2 * c2.1 + k3 * b.1,
                        ));
                    }
                }
            }
            out.extend(pts.last().copied());
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vertices of an SVG path of `M`, `L` and `C` commands, as (x, y) pairs.
    fn pairs(d: &str) -> Vec<(f32, f32)> {
        let n: Vec<f32> = d
            .split(|c: char| c.is_ascii_alphabetic() || c == ',')
            .filter(|x| !x.is_empty())
            .map(|x| x.parse().unwrap())
            .collect();
        n.chunks(2).map(|c| (c[0], c[1])).collect()
    }

    fn close(a: &[(f32, f32)], b: &[(f32, f32)]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(p, q)| (p.0 - q.0).abs() < 0.01 && (p.1 - q.1).abs() < 0.01)
    }

    /// Power BI Desktop 2.160.1233.0's smooth line through six points
    /// (tests/desktop/fluent2_parts.json): a monotone cubic, flat where the line turns.
    #[test]
    fn a_smooth_line_bends_where_desktop_drew_it() {
        let rec: serde_json::Value =
            serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
        let pts = pairs(rec["lines"]["linear"].as_str().unwrap());
        let drawn = pairs(rec["lines"]["smooth"].as_str().unwrap());
        let mut ours = vec![pts[0]];
        for (p, (c1, c2)) in pts.iter().skip(1).zip(smooth_controls(&pts)) {
            ours.extend([c1, c2, *p]);
        }
        assert!(close(&ours, &drawn), "{ours:?}\n{drawn:?}");
    }

    /// Desktop's step line (tests/desktop/fluent2_parts.json) turns half-way between two points.
    #[test]
    fn a_step_line_turns_half_way_as_desktop_drew_it() {
        let rec: serde_json::Value =
            serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
        let pts = pairs(rec["lines"]["linear"].as_str().unwrap());
        let drawn = pairs(rec["lines"]["step"].as_str().unwrap());
        // our steps keep each data point, on the horizontal Desktop draws through it
        let all = curve_points(&pts, Curve::Step);
        let ours: Vec<(f32, f32)> = all
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                let (a, b) = (i.checked_sub(1).and_then(|j| all.get(j)), all.get(i + 1));
                !matches!((a, b), (Some(a), Some(b)) if a.1 == p.1 && b.1 == p.1)
            })
            .map(|(_, p)| *p)
            .collect();
        assert!(close(&ours, &drawn), "{ours:?}\n{drawn:?}");
        // repeated, NaN and infinite coordinates do not panic
        let odd = [(0.0, 0.0), (0.0, 5.0), (f32::NAN, 1.0), (3.0, f32::INFINITY)];
        let _ = curve_points(&odd, Curve::Smooth);
        assert_eq!(curve_points(&odd[..1], Curve::Smooth).len(), 1);
    }

    #[test]
    fn d3_steps_follow_one_two_five() {
        assert_eq!(d3_step(299_600.0, 5.0), 50_000.0);
        assert_eq!(d3_step(209_700.0, 3.0), 100_000.0);
        assert_eq!(d3_step(1230.0, 5.0), 200.0);
        assert_eq!(d3_step(16.0, 5.0), 5.0);
        assert_eq!(d3_step(0.0, 5.0), 1.0);
        assert_eq!(d3_step(f64::NAN, 5.0), 1.0);
        assert_eq!(d3_increment(250_000.0, 3.0), 100_000.0);
        assert_eq!(d3_increment(200_000.0, 3.0), 50_000.0);
    }

    #[test]
    fn value_axes_match_desktop() {
        // measured on Desktop 2.158 (synthetic report)
        let px = 32.0 / 3.0;
        let t = scale(0.0, 155_800.0, 272.0, true, px, None);
        assert_eq!((t.hi, t.step), (200_000.0, 50_000.0));
        let t = scale(0.0, 224_700.0, 272.0, true, px, None);
        assert_eq!((t.hi, t.step), (250_000.0, 100_000.0));
        assert_eq!(t.ticks, vec![0.0, 100_000.0, 200_000.0]);
        let t = scale(0.0, 209_700.0, 142.0, true, px, None);
        assert_eq!((t.hi, t.step), (300_000.0, 200_000.0));
        let t = scale(0.0, 173_800.0, 142.0, true, px, None);
        assert_eq!((t.hi, t.step), (200_000.0, 100_000.0));
        let t = scale(0.0, 197_700.0, 231.0, false, px, None);
        assert_eq!((t.hi, t.step), (200_000.0, 100_000.0));
        let t = scale(0.0, 299_600.0, 272.0, true, px, None);
        assert_eq!((t.hi, t.step), (300_000.0, 100_000.0));
        let t = scale(0.0, 35_200.0, 195.0, true, px, None);
        assert_eq!((t.hi, t.step), (40_000.0, 10_000.0));
        let t = scale(0.0, 1230.0, 202.0, true, px, None);
        assert_eq!((t.hi, t.step), (1400.0, 500.0));
        let t = scale(0.0, 35_200.0, 181.0, false, px, None);
        assert_eq!((t.hi, t.step), (40_000.0, 20_000.0));
        // a line axis over 45.3K..78.5K: 45K..80K every 10K
        let t = scale(45_300.0, 78_500.0, 245.0, true, px, None);
        assert_eq!((t.lo, t.hi, t.step), (45_000.0, 80_000.0, 10_000.0));
        // hostile input
        let t = scale(f64::NAN, f64::INFINITY, 0.0, true, px, None);
        assert!(t.hi > t.lo && !t.ticks.is_empty());
        let t = scale(5.0, 5.0, 100.0, true, px, None);
        assert!(t.hi > t.lo);
    }

    #[test]
    fn an_axis_with_a_start_ends_at_the_largest_value() {
        // Desktop 2.160.1233.0, line and column charts 584 x 184 starting at 0 (2026-12-10): the
        // axis ends at the data's largest value, with Desktop's ticks
        let px = 32.0 / 3.0;
        let start = Axis {
            min: Some(0.0),
            ..Axis::default()
        };
        for (top, ticks) in [
            (161.0, vec![0.0, 100.0]),
            (151.0, vec![0.0, 100.0]),
            (132.0, vec![0.0, 50.0, 100.0]),
            (109.0, vec![0.0, 50.0, 100.0]),
            (677.0, vec![0.0, 500.0]),
        ] {
            let t = scale(0.0, top, 105.0, true, px, Some(&start));
            assert_eq!((t.lo, t.hi), (0.0, top), "{top}");
            assert_eq!(t.ticks, ticks, "{top}");
            // without a start the axis is made nice past the data
            assert!(scale(0.0, top, 105.0, true, px, None).hi > top, "{top}");
        }
    }

    #[test]
    fn a_segment_label_needs_the_text_box_of_the_first_family() {
        let least = |family: Option<&str>| {
            let st = LabelStyle {
                show: true,
                pos: None,
                color: None,
                units: None,
                precision: None,
                background: None,
                px: None,
                family: family.map(str::to_string),
            };
            min_segment(&st, 12.0)
        };
        let segoe = least(Some("Segoe UI"));
        let default = least(None);
        assert!(segoe > 14.0 && default < 13.0, "{segoe} {default}");
        for f in [
            "'Segoe UI', wf_segoe-ui_normal, helvetica",
            "Segoe UI Semibold",
            "wf_segoe-ui_light",
        ] {
            assert_eq!(least(Some(f)), segoe, "{f}");
        }
        for f in [
            "wf_standard-font, helvetica, arial",
            "Arial, 'Segoe UI'",
            "DIN",
            "",
        ] {
            assert_eq!(least(Some(f)), default, "{f}");
        }
    }

    #[test]
    fn bands_scroll_at_the_minimum_width() {
        let b = Bands::new(5, 356.0, 0.2, 20.0);
        assert!((b.step - 63.57).abs() < 0.01);
        assert!((b.x(0) - 25.43).abs() < 0.01);
        assert!((b.bar - 49.1).abs() < 0.1);
        let b = Bands::new(36, 572.0, 0.2, 20.0);
        assert_eq!(b.n, 27);
        assert!(b.scrolls());
        assert!((b.step - 20.72).abs() < 0.01);
        assert_eq!(Bands::new(36, 274.0, 0.2, 20.0).n, 12);
        let b = Bands::new(0, -5.0, 9.0, 0.0);
        assert!(b.step.is_finite() && b.n >= 1);
    }

    #[test]
    fn fluent_2_bands_show_every_category_that_fits_as_desktop_did() {
        // Power BI Desktop 2.161.851.0 under Fluent 2: the categories shown before scrolling at
        // the plot lengths it drew (`plot_px` and `shown` of
        // crates/engine/tests/desktop/overflow_g165.json)
        for (len, shown) in [(183.0, 8), (176.0, 8), (236.0, 11), (230.0, 10)] {
            let b = Bands::laid(200, len, INNER_PAD, MIN_CATEGORY, true);
            assert_eq!(b.n, shown, "{len} px");
            assert!(b.scrolls());
        }
        // the classic look keeps one fewer (Desktop 2.158)
        assert_eq!(Bands::laid(200, 183.0, INNER_PAD, MIN_CATEGORY, false).n, 7);
    }
}

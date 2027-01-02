//! The zones of one of BIcraft's visuals (docs/formats/visual-zones.md): where its title, its
//! legend, its chart, the names of its axes and its notice stand, each by itself or as it is set.
//! The layouts know nothing of it: they are run in a box chosen so that their plot falls where it
//! is asked ([`arrange`]), and their legend, which they describe ([`Described`]), is drawn in a box
//! of its own. Without a zone set nothing here runs. The TypeScript twin is
//! `crates/engine/src/visual_runtime/zones.ts`; the engine's tests hold the drawings equal.
//!
//! Role: render visual

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::chart_pack::{est, fit, text};
use crate::identity::Identity;
use crate::inks::Ink;
use crate::legends::{Key, LegendView, Place};
use crate::look::{Look, text_w};
use crate::side_legend::{self, aside, placed};
use crate::spec::{Prim, TextOpts, dressed, r2};

/// From a zone's edges to what is in it.
const PAD: f64 = 8.0;
/// How far a chart's own margin may pass the edge of its room: its texts start after it.
const SLACK: f64 = 1.0;
/// The margin of a chart a legend may stand in: nothing is drawn there.
const MARGIN: f64 = 7.0;
/// The least a chart is left on each side.
const LEAST: f64 = 60.0;
/// The least box a layout is run in to find its place.
const SMALLEST: f64 = 40.0;
/// Most runs of a layout to bring its plot where it is asked.
const RUNS: usize = 6;
/// The height the notice's line takes by itself.
const NOTICE: f64 = 14.0;

/// What a layout is run for: the whole visual, its legend's description, or its chart alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Pass {
    #[default]
    Whole,
    Key,
    Chart,
    /// The visual without a legend to place: all it draws.
    Alone,
}

impl Pass {
    /// The one a layout's theme asks for (`pass`).
    pub(crate) fn of(theme: Option<&Value>) -> Pass {
        match theme.and_then(|t| t.get("pass")).and_then(Value::as_str) {
            Some("key") => Pass::Key,
            Some("chart") => Pass::Chart,
            Some("alone") => Pass::Alone,
            _ => Pass::Whole,
        }
    }

    /// Writes it in a layout's theme.
    pub(crate) fn put(self, theme: &mut Value) {
        if !theme.is_object() {
            *theme = json!({});
        }
        theme["pass"] = json!(match self {
            Pass::Whole => "",
            Pass::Key => "key",
            Pass::Chart => "chart",
            Pass::Alone => "alone",
        });
    }
}

/// The room the ground and the title leave in the visual, as a layout's theme says it (`area`).
pub(crate) fn area_of(theme: Option<&Value>) -> Option<[f64; 4]> {
    let l = theme?.get("area")?.as_array()?;
    let n = |i: usize| l.get(i).and_then(Value::as_f64).filter(|n| n.is_finite());
    Some([n(0)?, n(1)?, n(2)?, n(3)?])
}

/// A layout's legend: its title, its items (name, colour, what tells it apart in high contrast), the
/// shape of their swatches, its texts and where the visual puts it by itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Described {
    pub title: String,
    pub items: Vec<(String, String, Ink)>,
    pub key: Key,
    pub text: TextOpts,
    pub ink: String,
    pub place: &'static str,
    /// What is written after each name and is never cut before it: a part's figure (none: no item has one).
    pub tails: Vec<String>,
    /// It goes with a round drawing: its column stands by the middle, and may take what a square leaves it.
    pub round: bool,
}

impl Described {
    /// What item `i` says after its name.
    fn tail(&self, i: usize) -> &str {
        self.tails.get(i).map_or("", String::as_str)
    }

    /// Item `i` in `width` pixels: its name is cut before its figure is.
    fn fitted(&self, i: usize, name: &str, width: f64) -> String {
        let (size, tail) = (self.text.set.size, self.tail(i));
        if tail.is_empty() {
            return fit(name, size, width);
        }
        match crate::room::name(name, size, width - est(tail, size)) {
            n if n.is_empty() => fit(tail.trim_start(), size, width),
            n => n + tail,
        }
    }
}

/// Where the parts of a visual stand (x, y, w, h), and those that could not be as they were set.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Zones {
    /// The visual's name, for zones told on a page.
    pub visual: String,
    /// The visual, whose parts the settings in percent are of.
    pub whole: [f64; 4],
    /// It is read from right to left: the settings across count from its right.
    pub turned: bool,
    pub title: Option<[f64; 4]>,
    pub legend: Option<[f64; 4]>,
    pub chart: Option<[f64; 4]>,
    /// The chart with the names of its axes.
    pub around: Option<[f64; 4]>,
    pub notice: Option<[f64; 4]>,
    pub lost: Vec<&'static str>,
}

impl Zones {
    /// The golden tests' form (the TypeScript writes the same object).
    pub fn json(&self) -> Value {
        json!({"legend": self.legend, "chart": self.chart, "around": self.around, "lost": self.lost})
    }

    /// The zones of a visual `w` pixels wide read from right to left.
    pub(crate) fn mirror(&mut self, w: f64) {
        for b in [
            &mut self.legend,
            &mut self.chart,
            &mut self.around,
            &mut self.notice,
        ]
        .into_iter()
        .flatten()
        {
            b[0] = r2(w - b[0] - b[2]);
        }
    }

    /// The zones `dx`, `dy` further on the page.
    pub(crate) fn moved(mut self, dx: f64, dy: f64) -> Zones {
        let all = [
            &mut self.title,
            &mut self.legend,
            &mut self.chart,
            &mut self.around,
        ];
        for b in all
            .into_iter()
            .chain([&mut self.notice])
            .flatten()
            .chain([&mut self.whole])
        {
            b[0] += dx;
            b[1] += dy;
        }
        self
    }

    fn lose(&mut self, part: &'static str) {
        if !self.lost.contains(&part) {
            self.lost.push(part);
        }
    }
}

/// What a layout draws, as [`arrange`] places it.
pub(crate) trait Drawing {
    fn prims(&mut self) -> &mut Vec<Prim>;
    /// Its plot in its box; `None` for a drawing without axes, which fills its box.
    fn plot(&self) -> Option<[f64; 4]>;
    fn take_key(&mut self) -> Option<Described>;
    /// Moves what goes with the primitives (scroll bars, points without a primitive).
    fn move_rest(&mut self, dx: f64, dy: f64);
    fn put(&mut self, legend: Option<LegendView>, zones: Zones);
}

/// A length that is set: in pixels, or in percent of `whole`.
fn length(z: &Identity, section: &str, key: &str, whole: f64) -> Option<f64> {
    let n = z.num(section, key)?;
    Some(if z.text(section, "unit") == "pixels" {
        n
    } else {
        n / 100.0 * whole
    })
}

/// Where along its side a zone's content stands, from 0 to 1.
pub(crate) fn along(z: &Identity, section: &str) -> Option<f64> {
    match z.text(section, "align") {
        "start" => Some(0.0),
        "center" => Some(0.5),
        "end" => Some(1.0),
        _ => None,
    }
}

/// The box placed freely that `section` sets in a visual `w` by `h`, inside it (`def` in percent).
fn free(z: &Identity, section: &str, w: f64, h: f64, def: [f64; 4]) -> [f64; 4] {
    let n = |key: &str, d: f64| z.num(section, key).unwrap_or(d) / 100.0;
    let (bw, bh) = (n("width", def[2]) * w, n("height", def[3]) * h);
    let x = (n("x", def[0]) * w).min(w - bw).max(0.0);
    let y = (n("y", def[1]) * h).min(h - bh).max(0.0);
    [r2(x), r2(y), r2(bw), r2(bh)]
}

/// Where a title goes: its text's box, the room left to the drawing, whether it is in a column at a side,
/// over the drawing, and whether it has less room than asked.
pub(crate) struct Placed {
    pub zone: [f64; 4],
    pub left: [f64; 4],
    pub column: bool,
    pub over: bool,
    pub lost: bool,
}

/// The zone of the title in the room `a` of a visual `w` by `h`: at a side, `high` its own height in a
/// width, or placed freely.
pub(crate) fn title(
    z: &Identity,
    a: [f64; 4],
    (w, h): (f64, f64),
    rtl: bool,
    high: &dyn Fn(f64) -> f64,
) -> Placed {
    let margin = z.num("titleZone", "margin").unwrap_or(2.0);
    let text = |b: [f64; 4], tight: f64| {
        let (x, y) = (margin.min(b[2] / 4.0), tight.min(b[3] / 4.0));
        [b[0] + x, b[1] + y, b[2] - 2.0 * x, b[3] - 2.0 * y]
    };
    let down = if z.num("titleZone", "margin").is_some() {
        margin
    } else {
        0.0
    };
    let side = match z.text("titleZone", "side") {
        "free" => {
            let mut b = free(z, "titleZone", w, h, [5.0, 5.0, 50.0, 20.0]);
            if rtl {
                b[0] = r2(w - b[0] - b[2]);
            }
            let over = z.flag("titleZone", "over");
            return Placed {
                zone: text(b, down),
                left: if over { a } else { beside(a, b) },
                column: false,
                over,
                lost: false,
            };
        }
        "bottom" => "Bottom",
        "left" => "Left",
        "right" => "Right",
        _ => "Top",
    };
    let (long, whole) = if aside(side) { (a[2], w) } else { (a[3], h) };
    let asked = length(z, "titleZone", "size", whole);
    let want = asked.unwrap_or_else(|| {
        if aside(side) {
            w * 0.25
        } else {
            high(a[2] - 2.0 * margin.min(a[2] / 4.0)) + 2.0 * down + 6.0
        }
    });
    let given = want.min(long - LEAST).max(0.0);
    let (band, left) = cut(a, side, given);
    // (the 6 px between a title and its drawing)
    let mut b = band;
    if !aside(side) && given > 6.0 {
        b[3] -= 6.0;
        if side == "Bottom" {
            b[1] += 6.0;
        }
    }
    Placed {
        zone: text(b, down),
        left,
        column: aside(side),
        over: false,
        lost: given < want,
    }
}

/// The largest part of `a` beside box `b`: above, below, before or after it.
fn beside(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let (ax, ay) = (a[0] + a[2], a[1] + a[3]);
    let (bx, by) = (b[0] + b[2], b[1] + b[3]);
    if b[0] >= ax || bx <= a[0] || b[1] >= ay || by <= a[1] {
        return a;
    }
    let mut best = [a[0], a[1], a[2], 0.0];
    for c in [
        [a[0], a[1], a[2], b[1] - a[1]],
        [a[0], by, a[2], ay - by],
        [a[0], a[1], b[0] - a[0], a[3]],
        [bx, a[1], ax - bx, a[3]],
    ] {
        if c[2] > 0.0 && c[3] > 0.0 && c[2] * c[3] > best[2] * best[3] {
            best = c;
        }
    }
    best
}

/// The band `size` pixels deep at side `side` of `a`, and what is left of it.
fn cut(a: [f64; 4], side: &str, size: f64) -> ([f64; 4], [f64; 4]) {
    match side {
        "Top" => ([a[0], a[1], a[2], size], [a[0], a[1] + size, a[2], a[3] - size]),
        "Bottom" => (
            [a[0], a[1] + a[3] - size, a[2], size],
            [a[0], a[1], a[2], a[3] - size],
        ),
        "Left" => ([a[0], a[1], size, a[3]], [a[0] + size, a[1], a[2] - size, a[3]]),
        _ => (
            [a[0] + a[2] - size, a[1], size, a[3]],
            [a[0], a[1], a[2] - size, a[3]],
        ),
    }
}

/// What is lost of the legend's zone where no legend is drawn: the names stand at the ends of the lines, or beside the
/// parts, or it is switched off.
pub const NO_LEGEND: &str = "noLegend";

/// Whether a zone inside the drawing is set (the title's is `identity::frame_of`'s).
pub(crate) fn inside(k: &Look) -> bool {
    k.pass == Pass::Whole
        && k.zones.as_ref().is_some_and(|z| {
            ["legendZone", "chartZone", "axesZone", "noticeZone"]
                .iter()
                .any(|s| z.sets(s))
        })
}

/// The band of the notice's line: at the foot or the top of the drawing's room.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Notice {
    pub area: [f64; 4],
    pub top: bool,
    pub row: f64,
    pub align: f64,
    pub margin: f64,
}

impl Notice {
    /// The one of a visual `w` by `h` with a zone set; `None` for one without.
    pub(crate) fn of(k: &Look, w: f64, h: f64) -> Option<Notice> {
        let z = k.zones.as_ref().filter(|_| inside(k))?;
        let area = k.area.unwrap_or([0.0, 0.0, w, h]);
        let row = length(z, "noticeZone", "size", h).unwrap_or(NOTICE);
        Some(Notice {
            area,
            top: z.text("noticeZone", "side") == "top",
            row: row.min(area[3] / 3.0).max(NOTICE),
            align: along(z, "noticeZone").unwrap_or(0.0),
            margin: z.num("noticeZone", "margin").unwrap_or(PAD),
        })
    }

    pub(crate) fn band(&self) -> [f64; 4] {
        cut(self.area, if self.top { "Top" } else { "Bottom" }, self.row)
            .0
            .map(r2)
    }
}

/// The drawing of a visual `w` by `h` whose layout is `lay` (run for a [`Pass`], in a box): as it is
/// without a zone set, else each part in its zone. `room` is the height the notice leaves, `turned`
/// whether the drawing is turned from right to left afterwards, `first` the legend's first entry shown.
pub(crate) fn arrange<T: Drawing>(
    k: &Look,
    turned: bool,
    first: usize,
    (w, h): (f64, f64),
    room: f64,
    lay: &mut dyn FnMut(Pass, f64, f64) -> T,
) -> T {
    let Some((z, notice)) = k.zones.as_ref().zip(Notice::of(k, w, h)) else {
        return lay(Pass::Whole, w, room);
    };
    let whole = notice.area;
    let mut area = whole;
    let mut out = Zones::default();
    if room < h {
        let row = notice.row;
        area = cut(area, if notice.top { "Top" } else { "Bottom" }, row).1;
        out.notice = Some(notice.band());
    }
    let key = lay(Pass::Key, area[2], area[3]).take_key();
    if key.is_none() && z.sets("legendZone") {
        out.lose(NO_LEGEND);
    }
    let pass = if key.is_some() { Pass::Chart } else { Pass::Alone };
    let inset = z
        .num("chartZone", "margin")
        .unwrap_or(0.0)
        .min(area[2] / 6.0)
        .min(area[3] / 6.0);
    // where the plot is asked to be: its edges, each by itself when it is not set
    let want = |a: [f64; 4]| -> [Option<f64>; 4] {
        let side = |at: &str, long: &str, from: f64, len: f64, whole: f64| {
            let long = z.num("chartZone", long).map(|n| n / 100.0 * whole);
            let at = z
                .num("chartZone", at)
                .map(|n| n / 100.0 * whole)
                .or_else(|| long.map(|l| from + (len - l) / 2.0));
            (at, at.zip(long).map(|(a, l)| (a + l).min(whole)))
        };
        let (x0, x1) = side("x", "width", a[0], a[2], w);
        let (y0, y1) = side("y", "height", a[1], a[3], h);
        let x0 = x0.or_else(|| length(z, "axesZone", "beside", w).map(|n| a[0] + n));
        let y1 = y1.or_else(|| length(z, "axesZone", "under", h).map(|n| a[1] + a[3] - n));
        [x0, y0, x1, y1]
    };
    let set = |side: &str| {
        let has = |k: &str| z.num("chartZone", k).is_some();
        match side {
            "Left" => has("x") || has("width"),
            "Right" => has("width"),
            "Top" => has("y") || has("height"),
            _ => has("height"),
        }
    };
    let inner = |a: [f64; 4]| [a[0] + inset, a[1] + inset, a[2] - 2.0 * inset, a[3] - 2.0 * inset];
    let mut drawn = None;
    // the legend's box, whether its items stand one a row, and the plate under it
    let mut legend: Option<([f64; 4], bool, bool)> = None;
    if let Some(key) = &key {
        let need = |side: &str, a: [f64; 4]| {
            if aside(side) {
                let names: Vec<String> = key
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, (n, _, _))| format!("{n}{}", key.tail(i)))
                    .collect();
                let wide = |w: f64| {
                    let names = names.iter().map(String::as_str);
                    side_legend::width(k, &key.title, names, key.key, key.text.set.size, w)
                };
                let n = if key.round {
                    wide(a[2]).max(wide(1e4).min((a[2] - a[3]).floor()))
                } else {
                    wide(a[2])
                };
                // (its column has the same margin on both sides here)
                if n > 0.0 { n + 5.0 } else { 0.0 }
            } else {
                PAD + 20.0 + k.legend_gap() + (key.text.set.size - k.name).max(0.0)
            }
        };
        let asked = match z.text("legendZone", "side") {
            "top" => "Top",
            "bottom" => "Bottom",
            "left" => placed("Left", turned),
            "right" => placed("Right", turned),
            "free" => "Free",
            _ => "",
        };
        let side = if asked.is_empty() { key.place } else { asked };
        let long = if aside(side) { area[2] } else { area[3] };
        let size = length(z, "legendZone", "size", if aside(side) { w } else { h });
        if side == "Free" {
            let b = free(z, "legendZone", w, h, [65.0, 5.0, 30.0, 30.0]);
            let over = z.flag("legendZone", "over");
            if !over {
                area = beside(area, b);
            }
            legend = Some((b, b[2] <= b[3], over));
        } else if !asked.is_empty() || size.is_some() || !set(side) {
            let want = size.unwrap_or_else(|| need(side, area));
            let given = want.min(long - LEAST);
            if given < want && size.is_some() {
                out.lose("legend");
            }
            if want > 0.0 && given >= 10.0 {
                let (band, left) = cut(area, side, given);
                area = left;
                legend = Some((band, aside(side), false));
            } else {
                out.lose("legend");
            }
        } else {
            // the chart was set at that side: the legend goes where it leaves room
            let s = solve(inner(area), want(inner(area)), pass, lay);
            let (a, b) = (area, s.outer);
            let gap = |side: &str| match side {
                "Top" => b[1] - a[1],
                "Bottom" => a[1] + a[3] - b[3],
                "Left" => b[0] - a[0],
                _ => a[0] + a[2] - b[2],
            };
            for side in [side, "Right", "Bottom", "Top", "Left"] {
                let n = need(side, a);
                if n > 0.0 && gap(side) + MARGIN >= n {
                    legend = Some((cut(a, side, n).0, aside(side), false));
                    break;
                }
            }
            if legend.is_none() {
                out.lose("legend");
            }
            drawn = Some(s);
        }
    }
    let a = inner(area);
    let mut s = drawn.unwrap_or_else(|| solve(a, want(a), pass, lay));
    let asked = want(a);
    for (i, e) in asked.iter().enumerate() {
        let at = [s.plot[0], s.plot[1], s.plot[0] + s.plot[2], s.plot[1] + s.plot[3]];
        if e.zip(at.get(i).copied())
            .is_some_and(|(e, at)| (e - at).abs() > 0.5)
        {
            let names = match i {
                0 => !set("Left"),
                3 => !set("Bottom"),
                _ => false,
            };
            out.lose(if names { "axes" } else { "chart" });
        }
    }
    let (dx, dy) = (s.outer[0], s.outer[1]);
    let prims = s.drawing.prims();
    *prims = std::mem::take(prims)
        .into_iter()
        .map(|p| p.shifted(dx, dy))
        .collect();
    // the card stands behind every part
    if let Some(Prim::Rect { x, y, w, h, deco, .. }) = prims.first_mut()
        && deco.role == "card"
    {
        *x = r2(whole[0] + 1.0);
        *y = r2(whole[1] + 1.0);
        *w = r2(whole[2] - 2.0);
        *h = r2(whole[3] - 2.0);
    }
    out.chart = Some(s.plot.map(r2));
    out.around = Some([
        r2(s.outer[0]),
        r2(s.outer[1]),
        r2(s.outer[2] - s.outer[0]),
        r2(s.outer[3] - s.outer[1]),
    ]);
    let mut view = None;
    if let Some((key, (b, column, plate))) = key.as_ref().zip(legend) {
        let middle = if key.round && column { 0.5 } else { 0.0 };
        let align = along(z, "legendZone").or(k.align).unwrap_or(middle);
        let margin = z
            .num("legendZone", "margin")
            .unwrap_or(PAD)
            .min(b[2] / 4.0)
            .min(b[3] / 4.0);
        let from = prims.len();
        if plate {
            let mut p = crate::chart_pack::rect(b[0], b[1], b[2], b[3], &k.surface, 0.86);
            if let Prim::Rect { deco, .. } = &mut p {
                deco.role = "plot";
                deco.rx = 4.0;
            }
            prims.push(p);
        }
        let had = prims.len();
        view = push_key(prims, k, key, b, column, align, margin, first);
        if prims.len() == had {
            prims.truncate(from);
            out.lose("legend");
        } else {
            out.legend = Some(b.map(r2));
        }
    }
    s.drawing.move_rest(dx, dy);
    s.drawing.put(view, out);
    s.drawing
}

/// A layout run in the box that brings its plot where it is asked.
struct Solved<T> {
    drawing: T,
    /// Its plot in the visual (x, y, w, h).
    plot: [f64; 4],
    /// The box it was run in (x0, y0, x1, y1).
    outer: [f64; 4],
}

/// Runs `lay` in `a`, then in the box whose plot has the edges `want` (x0, y0, x1, y1), as far as `a`
/// holds the names around it.
fn solve<T: Drawing>(
    a: [f64; 4],
    want: [Option<f64>; 4],
    pass: Pass,
    lay: &mut dyn FnMut(Pass, f64, f64) -> T,
) -> Solved<T> {
    let full = [a[0], a[1], a[0] + a[2], a[1] + a[3]];
    let mut run = |b: [f64; 4]| {
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        let mut d = lay(pass, w, h);
        let plot = d.plot();
        let slack = if plot.is_some() { SLACK } else { 0.0 };
        let empty = d.prims().is_empty();
        (d, plot.unwrap_or([0.0, 0.0, w, h]), slack, empty)
    };
    let mut b = full;
    let (mut d, mut p, slack, _) = run(b);
    for _ in 1..RUNS {
        let next = [
            want[0].map_or(full[0], |x| (x - p[0]).max(full[0] - slack)),
            want[1].map_or(full[1], |y| (y - p[1]).max(full[1] - slack)),
            want[2].map_or(full[2], |x| {
                (x + (b[2] - b[0] - p[0] - p[2])).min(full[2] + slack)
            }),
            want[3].map_or(full[3], |y| {
                (y + (b[3] - b[1] - p[1] - p[3])).min(full[3] + slack)
            }),
        ];
        if next[2] - next[0] < SMALLEST
            || next[3] - next[1] < SMALLEST
            || next.iter().zip(&b).all(|(n, o)| (n - o).abs() < 0.01)
        {
            break;
        }
        let (d1, p1, _, empty) = run(next);
        if empty {
            // no room for a drawing there: it stays where it has some
            break;
        }
        (d, p, b) = (d1, p1, next);
    }
    Solved {
        drawing: d,
        plot: [b[0] + p[0], b[1] + p[1], p[2], p[3]],
        outer: b,
    }
}

/// Draws legend `key` in box `b`: one item a row in a `column`, else side by side on as many rows as the
/// box holds, `align` along its side. What overflows scrolls (its view): a single row by its items, more by
/// their lines, and a column under its title.
#[allow(clippy::too_many_arguments)]
fn push_key(
    out: &mut Vec<Prim>,
    k: &Look,
    key: &Described,
    b: [f64; 4],
    column: bool,
    align: f64,
    margin: f64,
    first: usize,
) -> Option<LegendView> {
    let size = key.text.set.size;
    let t = &key.text;
    let tall = size.max(10.0);
    let reach = key.key.reach(k);
    let (x0, right) = (b[0] + margin, b[0] + b[2] - margin);
    let wide = right - x0;
    let step = tall + 6.0;
    let high = b[3] - 2.0 * margin.min((b[3] - tall) / 2.0).max(0.0);
    let rows = ((high + 6.0) / step + 0.001).floor().max(0.0) as usize;
    if rows == 0 || wide < reach {
        return None;
    }
    // each item's name as it fits
    let most = if column {
        wide - reach
    } else {
        (wide - reach).min(140.0)
    };
    let fitted = |most: f64| -> Vec<String> {
        let items = key.items.iter().enumerate();
        items.map(|(i, (n, _, _))| key.fitted(i, n, most)).collect()
    };
    let names = fitted(most);
    let long = |n: &String| reach + est(n, size);
    let title = fit(&key.title, size, if column { wide } else { wide.min(140.0) });
    // the items of each row, the title in the first
    let wrapped = |wide: f64| -> Vec<(f64, Vec<(f64, usize)>)> {
        let mut lines = Vec::new();
        if column {
            lines.extend(names.iter().enumerate().map(|(i, n)| (long(n), vec![(0.0, i)])));
            return lines;
        }
        let mut x = if title.is_empty() {
            0.0
        } else {
            est(&title, size) + 14.0
        };
        let mut line = (if title.is_empty() { 0.0 } else { x - 14.0 }, Vec::new());
        for (i, n) in names.iter().enumerate() {
            if x > 0.0 && x + long(n) > wide {
                lines.push(std::mem::replace(&mut line, (0.0, Vec::new())));
                x = 0.0;
            }
            line.0 = x + long(n);
            line.1.push((x, i));
            x += long(n) + 14.0;
        }
        lines.push(line);
        lines
    };
    let mut lines = wrapped(wide);
    // a column's title has a line of its own, which stays in place
    let mut pinned = usize::from(column && !title.is_empty());
    let extra = (size - k.name).max(0.0);
    if !column && rows == 1 && lines.len() > 1 {
        // one row: the reader scrolls it
        let cy = b[1] + b[3] / 2.0;
        let from = out.len();
        let names = fitted(140.0);
        let rowed = |out: &mut Vec<Prim>, title: &str| {
            let at = Place {
                x0: crate::chart_pack::title_before(out, k, title, x0, cy, right, t),
                right,
                top: cy - 9.0 - extra / 2.0,
                height: 20.0 + extra,
                bar: cy + 7.0 + extra / 2.0,
                gap: 14.0,
                size,
                key: reach,
            };
            crate::legends::row(&names, &|s| fit(s, size, 140.0), at, first, &k.text)
        };
        let mut row = rowed(out, &key.title);
        if row.squeezed && !k.earlier && !key.title.is_empty() {
            // the title left too little room for the entries: the entries alone
            out.truncate(from);
            row = rowed(out, "");
        }
        for (i, x, name) in row.entries {
            if let Some((_, c, ink)) = key.items.get(i) {
                key.key.push(out, k, x, cy, c, *ink);
                out.push(dressed(text(x + reach, cy, name, size, &key.ink, "start"), t));
            }
        }
        if let Some((x, s)) = row.mark {
            out.push(dressed(text(x, cy, s, size, &key.ink, "start"), t));
        }
        crate::legends::settle(out, from, row.end, right, k);
        return row.view;
    }
    let mut titled = !title.is_empty();
    let mut left = 0;
    let mut whole = None;
    if lines.len() + pinned > rows {
        // the last row says how many are out of view, where every row leaves it its place
        if column {
            if rows < 2 + pinned {
                (pinned, titled) = (0, false);
            }
        } else {
            lines = wrapped(wide - 14.0 - est(&format!("+{}", names.len()), size));
        }
        let shown = rows.saturating_sub(if column { 1 + pinned } else { 0 });
        let count = lines.len();
        let first = if shown == 0 {
            0
        } else {
            first.min(count.saturating_sub(shown))
        };
        titled &= column || first == 0;
        lines = lines.into_iter().skip(first).take(shown).collect();
        let seen: HashSet<usize> = lines.iter().flat_map(|l| l.1.iter().map(|x| x.1)).collect();
        left = names.len().saturating_sub(seen.len());
        whole = (shown > 0).then_some((first, shown, count, seen));
    }
    let count = pinned + lines.len() + usize::from(left > 0 && column);
    let used = count as f64 * step - 6.0;
    let mut cy = if column {
        b[1] + (b[3] - high) / 2.0 + (high - used) * align
    } else {
        b[1] + (b[3] - used) / 2.0
    } + tall / 2.0;
    let written = |s: String, x: f64, y: f64| dressed(text(x, y, s, size, &key.ink, "start"), t);
    let named = |x: f64, y: f64| dressed(text_w(x, y, title.clone(), size, &k.label, "start", 0.0, 600), t);
    if pinned > 0 {
        out.push(named(x0, cy));
        cy += step;
    }
    let top = cy - tall / 2.0;
    let more = if left > 0 {
        format!("+{left}")
    } else {
        String::new()
    };
    let (last, mut mark) = (lines.len().saturating_sub(1), [0.0; 4]);
    for (n, (end, items)) in lines.iter().enumerate() {
        let marked = left > 0 && !column && n == last;
        let gap = if *end > 0.0 { 14.0 } else { 0.0 };
        let total = if marked {
            end + gap + est(&more, size)
        } else {
            *end
        };
        let x = if column { x0 } else { x0 + (wide - total) * align };
        if n == 0 && titled && !column {
            out.push(named(x, cy));
        }
        for (dx, i) in items {
            if let Some(((_, c, ink), name)) = key.items.get(*i).zip(names.get(*i)) {
                let shape = match (key.key, *ink) {
                    (Key::Disc, _) | (Key::Line(_), Ink::Dash(_)) | (_, Ink::Plain) => key.key,
                    (_, ink) => Key::of(ink),
                };
                shape.push(out, k, x + dx, cy, c, *ink);
                if !name.is_empty() {
                    out.push(written(name.clone(), x + dx + reach, cy));
                }
            }
        }
        if marked {
            mark = [x + end + gap, cy - tall / 2.0 - 3.0, est(&more, size), step];
        }
        cy += step;
    }
    if left > 0 && column {
        mark = [x0, cy - tall / 2.0 - 3.0, est(&more, size), step];
    }
    if left > 0 {
        out.push(written(more, mark[0], mark[1] + tall / 2.0 + 3.0));
    }
    let (first, shown, count, seen) = whole?;
    let foot = top + shown as f64 * step - 6.0;
    let rest = key.items.iter().enumerate().filter(|(i, _)| !seen.contains(i));
    crate::legends::lines(
        (first, shown, count),
        step,
        [b, crate::legends::strip(b[0] + b[2] - 2.0, top, foot), mark],
        &k.text,
        rest.map(|(_, (n, _, _))| n.as_str()),
    )
}

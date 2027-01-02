//! What Power BI's scatter chart draws of many points in BIcraft (G1403): its heat map, whose cells the engine
//! made from every row ([`crate::crowd`]), the line under it that says how many points there are and how many
//! are drawn, the scale of the cells' colours, and the words that draw the points the other way.
//!
//! Role: draw visual

use serde_json::{Value, json};

use crate::canvas::{Anchor, Canvas, Rgb};
use crate::charts::{Bx, tw, tx};
use crate::crowd::{Crowd, Heat, HeatCell, MANY, Part};
use crate::data::{Ctx, Dataset, Fmt};
use crate::hits::{DIM, HitAction, HitShape};
use crate::own_hits::{num_text, word};

/// The tones of the scale, and the width of each.
const TONES: usize = 5;
const TILE: f32 = 16.0;

/// The colour of a cell that holds the share `t` (its root) of the fullest one's points: from near the
/// background to a little darker than `base` (lighter where the background is dark).
fn tone(base: Rgb, ctx: &Ctx<'_>, t: f32) -> Rgb {
    let back = ctx.bg.shown();
    let end = if back.lum() < 0.2 {
        Rgb::WHITE
    } else {
        Rgb(0, 0, 0)
    };
    base.mix(back, 0.82).mix(base.mix(end, 0.15), t.clamp(0.0, 1.0))
}

/// What a visual says of its points in language `lang`, for the line under it: `None` when each is drawn and they can be read.
fn said(c: &Crowd, ctx: &Ctx<'_>, lang: &str) -> Option<(String, Option<(&'static str, &'static str)>)> {
    let n = |n: usize| ctx.loc.number(n as f64, 0, 0, true);
    let fill = |key: &'static str, args: &[&str]| crate::visual_words::fill(lang, key, args);
    let points = Some(("Show the points", "points"));
    if c.heat.is_some() {
        return Some((fill("Heat map of {0} points", &[&n(c.points)]), points));
    }
    let heat = Some(("Show the heat map", "heat"));
    match c.drawn {
        Some(k) if c.points > MANY => Some((fill("{0} of {1} points drawn", &[&n(k), &n(c.points)]), heat)),
        Some(k) => Some((fill("{0} of {1} points drawn", &[&n(k), &n(c.points)]), points)),
        None if c.points > MANY => {
            let key = "{0} points: slow to draw and hard to read";
            Some((fill(key, &[&n(c.points)]), heat))
        }
        None => None,
    }
}

/// What the visual's note says of them, in English.
pub(crate) fn note(c: &Crowd) -> Option<String> {
    let n = c.points;
    match (&c.heat, c.drawn) {
        (Some(_), _) => Some(format!("a heat map of {n} points")),
        (None, Some(k)) => Some(format!("{k} of {n} points drawn, a sample of them")),
        (None, None) if n > MANY => Some(format!("{n} points: slow to draw and hard to read")),
        _ => None,
    }
}

/// What is told of the points to who does not see them, a sentence each: how many they are, how many are drawn,
/// and from where to where they go, in language `lang`. The rows given are not all of them.
pub(crate) fn told(ds: &Dataset, lang: &str, ctx: &Ctx<'_>) -> Option<Vec<String>> {
    let c = ds.crowd.as_ref()?;
    let mut out: Vec<String> = said(c, ctx, lang).map(|(text, _)| text).into_iter().collect();
    for (role, [lo, hi]) in [("x", c.x), ("y", c.y)] {
        let at = |col: &crate::data::Col| col.role.eq_ignore_ascii_case(role);
        let Some(col) = ds.cols.iter().find(|col| at(col)) else {
            continue;
        };
        let text = |v: f64| crate::fmt::fmt_cell(&json!(v), Some(&col.cf()), &ctx.loc, false);
        let ends = format!("{} – {}", text(lo), text(hi));
        out.push(crate::visual_words::fill(lang, "{0}: {1}", &[&col.name, &ends]));
    }
    Some(out)
}

/// Whether a point at a place is past an end that the author set on an axis, by more than a fiftieth of the axis: its cell is
/// not drawn.
pub(crate) fn past_ends(c: &Crowd, f: &Fmt) -> impl Fn(f64, f64) -> bool + use<> {
    let ends = |a: &crate::data::Axis, [lo, hi]: [f64; 2]| {
        let (from, to) = (a.min.unwrap_or(lo), a.max.unwrap_or(hi));
        let slack = if to > from { to - from } else { 1.0 } * 0.02;
        [a.min.map(|m| m - slack), a.max.map(|m| m + slack)]
    };
    let (x, y) = (ends(&f.x, c.x), ends(&f.y, c.y));
    let past = |v: f64, [lo, hi]: [Option<f64>; 2]| lo.is_some_and(|m| v < m) || hi.is_some_and(|m| v > m);
    move |a, b| past(a, x) || past(b, y)
}

/// What is said of the points of the cells past the ends of an axis.
pub(crate) const PAST: &str = "Points past the ends of an axis: {0}";

/// How many points are in the cells that [`past_ends`] leaves out.
fn past(c: &Crowd, f: &Fmt) -> usize {
    let Some(h) = &c.heat else { return 0 };
    let past = past_ends(c, f);
    let cells = h.cells.iter().filter(|c| {
        let (x, y) = h.lattice.centre(c.at);
        past(x, y)
    });
    cells.map(|c| c.n).sum()
}

/// Writes under a scatter chart, or a map, what it draws of its points, and returns the box left to it
/// (`turns`: a click draws them the other way.)
pub(crate) fn line(cv: &mut Canvas, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, turns: bool) -> Bx {
    let Some((text, other)) = ds.crowd.as_ref().and_then(|c| said(c, ctx, &ctx.ui_lang)) else {
        return b;
    };
    let left = ds.crowd.as_ref().map_or(0, |c| past(c, f));
    let text = match left {
        0 => text,
        n => {
            let n = ctx.loc.number(n as f64, 0, 0, true);
            format!(
                "{text} · {}",
                crate::visual_words::fill(&ctx.ui_lang, PAST, &[&n])
            )
        }
    };
    let px = ctx.chart_px;
    let high = crate::axes::line_h(px) + 2.0;
    if b.h < high + 2.0 * crate::axes::CRAMPED {
        return b;
    }
    let y = b.h - high / 2.0 + 1.0;
    let wide = tw(ctx, &text, px);
    let text = if wide > b.w {
        crate::charts::fit(ctx, &text, b.w, px)
    } else {
        text
    };
    tx(cv, ctx, 0.0, y, &text, px, ctx.muted, Anchor::Start);
    let mut x = wide.min(b.w) + px;
    if let Some((what, to)) = other.filter(|_| turns && ctx.ix.on()) {
        let what = word(ctx, what);
        let w = tw(ctx, &what, px);
        let (page, visual) = ctx.ix.page_visual();
        let action = HitAction::Send {
            action: json!({"action": "scatter_drawing", "page": page, "visual": visual, "drawing": to})
                .into(),
            ctrl: false,
        };
        // (without room for the words, the line itself takes the click and says them)
        let area = if x + w <= b.w {
            tx(cv, ctx, x, y, &what, px, ctx.fg, Anchor::Start);
            cv.line(x, y + px * 0.6, x + w, y + px * 0.6, ctx.fg, 1.0, None);
            let at = x;
            x += w + px;
            (at, w)
        } else {
            (0.0, wide.min(b.w))
        };
        let shape = HitShape::Rect {
            x: area.0,
            y: b.h - high,
            w: area.1,
            h: high,
        };
        cv.hit(ctx.ix.hit(shape, action, vec![(String::new(), what)]));
    }
    if let Some(h) = ds.crowd.as_ref().and_then(|c| c.heat.as_ref()) {
        scale(cv, ctx, h, base_of(ds, f, ctx), (x, b.w), y, px);
    }
    Bx {
        w: b.w,
        h: b.h - high,
    }
}

/// The colour the scale goes to: the visual's, or a grey where each cell has its legend value's.
fn base_of(ds: &Dataset, f: &Fmt, ctx: &Ctx<'_>) -> Rgb {
    match ds.crowd.as_ref().is_some_and(|c| c.legend.is_empty()) {
        true => f.colors.def.unwrap_or(ctx.color(0)),
        false => ctx.muted,
    }
}

/// The scale of the cells' colours, from one point to the fullest cell's, at the right of the line.
fn scale(cv: &mut Canvas, ctx: &Ctx<'_>, h: &Heat, base: Rgb, (x, right): (f32, f32), y: f32, px: f32) {
    let n = |n: usize| ctx.loc.number(n as f64, 0, 0, true);
    let (one, last) = (n(1), n(h.fullest));
    let (a, z) = (tw(ctx, &one, px) + 4.0, tw(ctx, &last, px) + 4.0);
    let wide = a + z + TILE * TONES as f32;
    if x + wide > right {
        return;
    }
    let at = right - wide;
    tx(cv, ctx, at, y, &one, px, ctx.muted, Anchor::Start);
    let low = (1.0 / h.fullest.max(1) as f32).sqrt();
    for i in 0..TONES {
        let t = low + (1.0 - low) * i as f32 / (TONES - 1) as f32;
        cv.rect(
            at + a + i as f32 * TILE,
            y - px * 0.4,
            TILE,
            px * 0.8,
            tone(base, ctx, t),
            1.0,
        );
    }
    tx(cv, ctx, right, y, &last, px, ctx.muted, Anchor::End);
}

/// Where the values of the axes are in the plot, and what is past its axes.
pub(crate) struct Plot<'a> {
    pub x: &'a dyn Fn(f64) -> f32,
    pub y: &'a dyn Fn(f64) -> f32,
    /// Whether a place is past the ends set on an axis ([`past_ends`]).
    pub past: &'a dyn Fn(f64, f64) -> bool,
    /// The data columns of X and Y.
    pub columns: (usize, usize),
}

/// Draws the cells: each of the colour of the legend value of most of its points (`inks`, by their name; none:
/// `base`), stronger with their number.
pub(crate) fn cells(
    cv: &mut Canvas,
    ds: &Dataset,
    h: &Heat,
    p: &Plot<'_>,
    (base, inks): (Rgb, &[(String, Rgb)]),
    ctx: &Ctx<'_>,
) {
    let chosen = ctx.ix.scope.borrow().selected_parts.clone();
    let some_lit = h.cells.iter().any(|c| c.lit.is_some());
    for c in &h.cells {
        let (x, y) = h.lattice.centre(c.at);
        if (p.past)(x, y) {
            continue;
        }
        // (the axes keep their ends: what is past them is at them)
        let ring: Vec<(f32, f32)> = h
            .lattice
            .corners(c.at, 0.95)
            .map(|(x, y)| ((p.x)(x), (p.y)(y)))
            .into();
        let lead = c.lead.and_then(|(g, n)| Some((inks.get(g)?, n)));
        let part = Part::Cell(c.at, h.seal.clone()).to_json();
        let left = chosen.as_ref().is_some_and(|l| !l.contains(&part))
            || (some_lit && !c.lit.is_some_and(|n| n > 0));
        let t = (c.n as f32 / h.fullest as f32).sqrt();
        let ink = tone(lead.map_or(base, |l| l.0.1), ctx, t);
        cv.polygon(&ring, ink, if left { DIM } else { 1.0 });
        if ctx.ix.on() {
            let (page, visual) = ctx.ix.page_visual();
            let action = HitAction::Send {
                action:
                    json!({"action": "select", "page": page, "visual": visual, "point": [], "points": part})
                        .into(),
                ctrl: true,
            };
            let tip = tip(ds, c, lead.map(|(l, n)| (l.0.as_str(), n)), p.columns, ctx);
            cv.hit(ctx.ix.hit(HitShape::Polygon { rings: vec![ring] }, action, tip));
        }
    }
}

/// What a cell's tooltip says: how many points, the legend value of most of them, and where they are.
fn tip(
    ds: &Dataset,
    c: &HeatCell,
    lead: Option<(&str, usize)>,
    (x, y): (usize, usize),
    ctx: &Ctx<'_>,
) -> Vec<(String, String)> {
    let count = |n: usize| ctx.loc.number(n as f64, 0, 0, true);
    let mut out = vec![(word(ctx, "Points"), count(c.n))];
    if let Some((name, n)) = lead {
        out.push((word(ctx, "Most of them"), format!("{name} ({})", count(n))));
    }
    for (at, [a, b]) in [(x, c.x), (y, c.y)] {
        let name = ds.cols.get(at).map(|c| c.name.clone()).unwrap_or_default();
        let (a, b) = (num_text(ds, Some(at), a, ctx), num_text(ds, Some(at), b, ctx));
        out.push((name, if a == b { a } else { format!("{a} – {b}") }));
    }
    out
}

/// The legend's values that the points drawn may not all have.
pub(crate) fn legend_of(ds: &Dataset) -> &[Value] {
    ds.crowd.as_ref().map_or(&[], |c| &c.legend)
}

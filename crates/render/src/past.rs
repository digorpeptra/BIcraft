//! What is said of the amounts past the largest one Power BI holds (`data.past_currency`;
//! docs/formats/dax-functions.md, "Past the largest amount"): a line under the visual, a warning sign and words, once for
//! all its values, and a row in the tooltip of each point that is one.
//!
//! Role: format visual warning

use std::collections::HashSet;

use serde_json::Value;

use crate::canvas::{Anchor, Base, Canvas, Text};
use crate::charts::Bx;
use crate::data::{self, Ctx, arr, clip, get};
use crate::fonts::Font;
use crate::hits::{self, HitAction, HitShape};

/// The largest amount.
const MOST: f64 = i64::MAX as f64 / 10_000.0;

/// The note in English.
const WORDS: &str =
    "Past the largest amount Power BI can hold (922 trillion): Power BI Desktop shows another value here";

/// Most lines the words take under a visual.
const LINES: usize = 3;

/// The values of visual `v` that are past the largest amount, by name.
fn names(v: &Value) -> Vec<String> {
    let of = arr(get(get(v, "data"), "past_currency")).iter();
    of.filter_map(Value::as_str)
        .take(8)
        .map(|n| clip(n, 60))
        .collect()
}

/// The note, in the language of the page.
fn words(ctx: &Ctx<'_>) -> String {
    ctx.t("past_currency", WORDS)
}

/// What is said of the values of visual `v`, `None` when none is past the largest amount: the names and the note.
fn said(v: &Value, words: &str) -> Option<String> {
    let names = names(v);
    (!names.is_empty()).then(|| format!("{} — {words}", names.join(", ")))
}

/// A warning sign at (`x`, `y`), `size` high: the note is not told by a colour.
pub(crate) fn sign(cv: &mut Canvas, ctx: &Ctx<'_>, (x, y): (f32, f32), size: f32) {
    let (x1, y1, mid) = (x + size, y + size - 1.0, x + size / 2.0);
    for (ax, ay, bx, by) in [(mid, y, x1, y1), (x1, y1, x, y1), (x, y1, mid, y)] {
        cv.line(ax, ay, bx, by, ctx.fg, 1.2, None);
    }
    cv.line(mid, y + size * 0.36, mid, y + size * 0.62, ctx.fg, 1.2, None);
    cv.line(mid, y + size * 0.7, mid, y + size * 0.8, ctx.fg, 1.2, None);
}

/// Says it under visual `v`: returns the box left to the visual, and what is said for its note.
pub(crate) fn line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, v: &Value) -> (Bx, Option<String>) {
    let Some(text) = said(v, &words(ctx)) else {
        return (b, None);
    };
    let tip = vec![(names(v).join(", "), words(ctx))];
    (warned(cv, ctx, b, &text, &tip), Some(text))
}

/// Writes `text` under a visual after a warning sign, `tip` its tooltip, and returns the box left to the
/// visual: the sign alone where the words have no room.
pub(crate) fn warned(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, text: &str, tip: &[(String, String)]) -> Bx {
    let px = ctx.chart_px;
    let line = crate::axes::line_h(px) + 2.0;
    let left = px + 4.0;
    // (two fifths of the visual at most, one line at least)
    let most = ((b.h * 0.4 / line) as usize).clamp(1, LINES);
    if b.h < line * 2.0 || b.w < left * 4.0 {
        // no room for words: the sign alone, in the corner, says them in its tooltip
        if b.w >= left && b.h >= px {
            let (x, y) = (b.w - px - 1.0, b.h - px);
            sign(cv, ctx, (x, y), px);
            let at = HitShape::Rect { x, y, w: px, h: px };
            cv.hit(ctx.ix.hit(at, HitAction::None, tip.to_vec()));
        }
        return b;
    }
    let font = Font::new(&ctx.font, px);
    let room = (b.w - left).max(1.0);
    let mut lines = crate::keyinf::wrap(ctx, &font, text, room);
    if lines.len() > most {
        // the last line holds the rest, cut
        let rest = lines.split_off(most.saturating_sub(1)).join(" ");
        lines.push(ctx.fonts.fit(&font, &rest, room));
    }
    let tall = lines.len() as f32 * line;
    let top = b.h - tall;
    sign(cv, ctx, (0.5, top + (line - px) / 2.0), px);
    for (i, t) in lines.iter().enumerate() {
        cv.text(
            ctx.fonts,
            &Text::new(t, font.clone(), ctx.fg)
                .anchor(Anchor::Start)
                .base(Base::Central),
            left,
            top + (i as f32 + 0.5) * line,
        );
    }
    let whole = HitShape::Rect {
        x: 0.0,
        y: top,
        w: b.w,
        h: tall,
    };
    cv.hit(ctx.ix.hit(whole, HitAction::None, tip.to_vec()));
    Bx { w: b.w, h: top }
}

/// The texts of the values of visual `v` past the largest amount, as its tooltips write them.
fn texts(v: &Value, ctx: &Ctx<'_>) -> HashSet<String> {
    let ds = data::dataset(v, ctx);
    let past = names(v);
    let cols: Vec<usize> = (0..ds.cols.len())
        .filter(|c| ds.cols.get(*c).is_some_and(|c| past.contains(&clip(&c.name, 60))))
        .collect();
    let mut out = HashSet::new();
    for r in &ds.rows {
        for c in &cols {
            if let Some(x) = r.get(*c).filter(|x| x.as_f64().is_some_and(|x| x.abs() > MOST)) {
                let fmt = ds.cf_in(r, *c).unwrap_or_default();
                out.insert(hits::cell_as(x, &fmt, ctx));
                // (as a chart writes it, from a double)
                out.insert(hits::cell_as(&serde_json::json!(x.as_f64()), &fmt, ctx));
            }
        }
    }
    out
}

/// Adds the note to the tooltips of `cv`, visual `v` drawn, that show one of those values.
pub(crate) fn tips(cv: &mut Canvas, ctx: &Ctx<'_>, v: &Value) {
    if names(v).is_empty() || !ctx.ix.on() {
        return;
    }
    let texts = texts(v, ctx);
    let note = || (ctx.t("note", "Note"), words(ctx));
    let shows = |rows: &[(String, String)]| rows.iter().any(|(_, t)| texts.contains(t));
    for h in &mut cv.hits {
        if shows(&h.tip) {
            h.tip.truncate(crate::hover::MAX_ROWS.saturating_sub(1));
            h.tip_marks.truncate(h.tip.len());
            h.tip.push(note());
        }
    }
    for s in cv.plots.iter_mut().flat_map(|p| &mut p.stops) {
        if shows(&s.rows) {
            s.rows.truncate(crate::hover::MAX_ROWS.saturating_sub(1));
            s.marks.truncate(s.rows.len());
            s.rows.push(note());
        }
    }
}

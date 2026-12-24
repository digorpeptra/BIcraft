//! The one-row legends of BIcraft's own visuals (the chart pack, the dumbbell, the Spec visual):
//! which entries a row shows from the one the reader scrolled to, the "+7" that counts those out
//! of view, and the scroll bar under them on screen (docs/render.md "When room or data run
//! short"). The Rust twin of `crates/engine/src/visual_runtime/legend.ts`.
//!
//! Role: render visual

use serde_json::{Value, json};

use crate::canvas::Canvas;
use crate::chart_pack::{est, fit};
use crate::data::Ctx;
use crate::hits::{HitAction, HitShape, ScrollView};
use crate::spec::{Prim, r2};

/// From an entry's swatch to its name.
pub(crate) const SWATCH: f64 = 14.0;
/// The scroll bar's thickness, and the shortest strip one is laid on.
const BAR: f64 = 4.0;
const BAR_LEAST: f64 = 24.0;
/// Most entries named in the tooltip of "+7", and most characters of each.
const TIP: usize = 30;
const TIP_CHARS: usize = 200;

/// Where a legend's row is: from `x0` to `right`, `top` and `height` its band (where the wheel
/// scrolls it), its scroll bar from `bar` down; `gap` between two entries, `size` its text's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub x0: f64,
    pub right: f64,
    pub top: f64,
    pub height: f64,
    pub bar: f64,
    pub gap: f64,
    pub size: f64,
}

/// A legend whose entries overflow its row: what the reader scrolls, and the entries out of view.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendView {
    /// The first entry shown, the first one shown at the row's end, the entries shown and all.
    pub first: usize,
    pub last: usize,
    pub shown: usize,
    pub count: usize,
    /// An entry's mean length along the row.
    pub step: f64,
    /// Where the wheel scrolls, and the bar's strip (x, y, w, h).
    pub area: [f64; 4],
    pub bar: [f64; 4],
    /// The thumb's start and length along the strip, and its colour.
    pub thumb: [f64; 2],
    pub ink: String,
    /// The box of the "+7", and the entries it stands for (the first ones).
    pub mark: [f64; 4],
    pub rest: Vec<String>,
    /// The visual reads from right to left: the first entry is at the right.
    pub reversed: bool,
}

/// What a row draws: the entries (their index, their swatch's left and their name as it fits),
/// the "+7" and its left, and the view of a row that overflows.
#[derive(Debug, Clone, Default)]
pub(crate) struct Row {
    pub entries: Vec<(usize, f64, String)>,
    pub mark: Option<(f64, String)>,
    pub view: Option<LegendView>,
}

/// Lays the entries `names` in the row `at`, each named `short` when it has the room, from entry
/// `want` on when they do not all fit; `ink` the scroll bar's.
pub(crate) fn row(
    names: &[String],
    short: &dyn Fn(&str) -> String,
    at: Place,
    want: usize,
    ink: &str,
) -> Row {
    let n = names.len();
    let mut out = Row::default();
    let mut labels: Vec<String> = names.iter().map(|s| short(s)).collect();
    let wide = |s: &String| SWATCH + est(s, at.size);
    // the entries from `from` that fit before `end`
    let fitted = |labels: &[String], from: usize, end: f64| -> Vec<(usize, f64, String)> {
        let mut x = at.x0;
        let mut l = Vec::new();
        for (i, s) in labels.iter().enumerate().skip(from) {
            if x + wide(s) > end {
                break;
            }
            l.push((i, x, s.clone()));
            x += wide(s) + at.gap;
        }
        l
    };
    let all = fitted(&labels, 0, at.right);
    if all.len() == n {
        out.entries = all;
        return out;
    }
    let mark = format!("+{n}");
    let end = at.right - est(&mark, at.size) - at.gap;
    let cut = |labels: &mut Vec<String>, end: f64| {
        for s in labels.iter_mut() {
            *s = fit(s, at.size, end - at.x0 - SWATCH);
        }
        // a series without a name keeps its swatch
        labels
            .iter()
            .zip(names)
            .all(|(s, n)| !s.is_empty() || n.is_empty())
    };
    if n == 1 || !cut(&mut labels, end) {
        // one entry, or no room for one and the mark: the first, cut
        labels = names.iter().take(1).map(|s| short(s)).collect();
        if cut(&mut labels, at.right) {
            out.entries = fitted(&labels, 0, at.right);
        }
        return out;
    }
    let mut last = n;
    let mut x = at.x0;
    while let Some(s) = last.checked_sub(1).and_then(|k| labels.get(k)) {
        // (a hair less: added up from the row's start, the same widths can come out longer)
        if x + wide(s) > end - 1e-6 {
            break;
        }
        x += wide(s) + at.gap;
        last -= 1;
    }
    let last = last.min(n.saturating_sub(1));
    let first = want.min(last);
    out.entries = fitted(&labels, first, end);
    let shown = out.entries.len().max(1);
    let after = first.saturating_add(shown);
    let x = out.entries.last().map_or(at.x0, |(_, x, s)| x + wide(s) + at.gap);
    let left = n.saturating_sub(shown);
    let mark = format!("+{left}");
    let strip = end - at.x0;
    let len = (strip * shown as f64 / n as f64).max(BAR_LEAST / 2.0).min(strip);
    let sum: f64 = labels.iter().fold(0.0, |a, s| a + (wide(s) + at.gap));
    out.view = Some(LegendView {
        first,
        last,
        shown,
        count: n,
        step: r2(sum / n as f64),
        area: [at.x0, at.top, at.right - at.x0, at.height].map(r2),
        bar: [at.x0, at.bar, strip, BAR].map(r2),
        thumb: [r2((strip - len) * first as f64 / last.max(1) as f64), r2(len)],
        ink: ink.to_string(),
        mark: [x, at.top, est(&mark, at.size), at.height].map(r2),
        rest: names
            .iter()
            .take(first)
            .chain(names.iter().skip(after))
            .take(TIP)
            .map(|s| crate::spec::clip(s, TIP_CHARS))
            .collect(),
        reversed: false,
    });
    out.mark = Some((x, mark));
    out
}

impl LegendView {
    /// The golden tests' form (the TypeScript writes the same object).
    pub fn json(&self) -> Value {
        json!({
            "first": self.first, "last": self.last, "shown": self.shown, "count": self.count,
            "step": self.step, "area": self.area, "bar": self.bar, "thumb": self.thumb,
            "ink": self.ink, "mark": self.mark, "rest": self.rest, "reversed": self.reversed,
        })
    }

    /// The legend on the other side of a visual `w` pixels wide.
    pub(crate) fn mirror(&mut self, w: f64) {
        for [x, _, wide, _] in [&mut self.area, &mut self.bar, &mut self.mark] {
            *x = r2(w - *x - *wide);
        }
        self.thumb[0] = r2(self.bar[2] - self.thumb[0] - self.thumb[1]);
        self.reversed = !self.reversed;
    }
}

/// Whether the scroll bar of `view` is drawn: where a reader can use it. A file, an export
/// and a picture that is not drawn again have the "+7" alone.
fn scrolls(view: &LegendView, ctx: &Ctx<'_>) -> bool {
    ctx.ix.on() && !ctx.still && !ctx.ix.in_panel() && view.last > 0 && view.bar[2] >= BAR_LEAST
}

/// Adds the scroll bar's thumb to a layout's primitives, on screen.
pub(crate) fn push_bar(prims: &mut Vec<Prim>, view: Option<&LegendView>, ctx: &Ctx<'_>) {
    let Some(v) = view.filter(|v| scrolls(v, ctx)) else {
        return;
    };
    let [x, y, _, h] = v.bar;
    let mut p = crate::chart_pack::rect(x + v.thumb[0], y, v.thumb[1], h, &v.ink, 1.0);
    if let Prim::Rect { deco, .. } = &mut p {
        deco.rx = h / 2.0;
    }
    prims.push(p);
}

/// Records the tooltip of a legend's "+7" and, where it scrolls, its scroll bar for the app
/// (`crates/ui/src/visual_scroll.rs`), as the built-in charts' legends do.
pub(crate) fn regions(cv: &mut Canvas, view: Option<&LegendView>, ctx: &Ctx<'_>) {
    let Some(v) = view else { return };
    let f = |b: [f64; 4]| (b[0] as f32, b[1] as f32, b[2] as f32, b[3] as f32);
    let (x, y, w, h) = f(v.mark);
    let tip = v.rest.iter().map(|s| (String::new(), s.clone())).collect();
    cv.hit(ctx.ix.hit(HitShape::Rect { x, y, w, h }, HitAction::None, tip));
    if !scrolls(v, ctx) {
        return;
    }
    let bar = f(v.bar);
    let s = ScrollView {
        unit: "entries",
        across: true,
        second: false,
        first: v.first,
        shown: v.shown,
        count: v.count,
        all: v.count,
        step: v.step as f32,
        per: 1,
        bar,
        thumb: (v.thumb[0] as f32, v.thumb[1] as f32),
        track: (0.0, bar.2),
    };
    crate::hits::legend_view(cv, ctx, f(v.area), s, v.last, v.reversed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the names' widths, the row scrolled to its end shows the last entry, and every entry
    /// is in view from some position; a series without a name counts as any other.
    #[test]
    fn every_entry_can_be_scrolled_to() {
        for width in 60..400 {
            let names: Vec<String> = (0..11usize).map(|i| "n".repeat((i * 7 + width) % 13)).collect();
            let at = Place {
                x0: 8.0,
                right: 8.0 + width as f64 / 1.1,
                top: 0.0,
                height: 18.0,
                bar: 14.0,
                gap: 12.0,
                size: 11.0,
            };
            let lay = |want| row(&names, &|s| s.to_string(), at, want, "#000000");
            let Some(view) = lay(0).view else {
                // no room for an entry and the mark
                assert!(width < 80, "{width}");
                continue;
            };
            let mut seen = vec![false; names.len()];
            for want in 0..=view.last {
                for (i, x, s) in lay(want).entries {
                    assert!(x + SWATCH + est(&s, at.size) <= at.right, "{width}");
                    seen[i] = true;
                }
            }
            assert_eq!(seen, vec![true; names.len()], "{width}");
        }
    }
}

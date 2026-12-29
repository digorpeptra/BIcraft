//! A legend at the left or right of one of BIcraft's own visuals: its title above its items, one
//! item a row, in a column the plot gives up. The layouts draw the plot as in a narrower visual
//! and, for a legend at the left, move it over. The TypeScript twin is
//! `crates/engine/src/visual_runtime/legend.ts`; the engine's golden tests compare both.
//!
//! Role: render visual

use crate::chart_pack::{est, fit};
use crate::look::{Look, text_w};
use crate::spec::{Prim, TextOpts, dressed};

/// The legend's places (`legend.position`).
pub const PLACES: &[&str] = &["Top", "Bottom", "Left", "Right"];
/// The visual's edge, and the gap between the column and the plot.
const PAD: f64 = 8.0;
/// The widest item, its swatch included, and the most of the visual the column takes.
const WIDEST: f64 = 154.0;
const SHARE: f64 = 0.4;

/// Whether `place` is one of the visual's sides.
pub(crate) fn aside(place: &str) -> bool {
    matches!(place, "Left" | "Right")
}

/// The place named, for a layout turned after it is drawn (`turned`): the left stays the left.
pub(crate) fn placed(place: &'static str, turned: bool) -> &'static str {
    match place {
        "Left" if turned => "Right",
        "Right" if turned => "Left",
        other => other,
    }
}

/// The width a legend of `names` under `title` takes from a visual `w` wide, its gap to the plot
/// included (0: no room for one).
pub(crate) fn width<'a>(title: &str, names: impl IntoIterator<Item = &'a str>, size: f64, w: f64) -> f64 {
    let inner = names
        .into_iter()
        .fold(est(title, size), |a, n| a.max(14.0 + est(n, size)));
    let wide = ((inner + 1.0).min(WIDEST) + PAD).min((w * SHARE).floor());
    if wide >= PAD + 10.0 { wide } else { 0.0 }
}

/// Whether the column of a visual `h` tall holds the title and `below` pixels under it.
pub(crate) fn holds(title: &str, size: f64, below: f64, h: f64) -> bool {
    let head = if title.is_empty() {
        0.0
    } else {
        size.max(10.0) + 6.0
    };
    PAD + 4.0 + head + below <= h - PAD
}

/// The column's left edge in a visual `w` wide, `wide` as [`width`] gives it.
pub(crate) fn left(place: &str, wide: f64, w: f64) -> f64 {
    if place == "Left" { PAD } else { w - wide }
}

/// The column's title at the top (none when empty), in the legend's text `t`; the top of what is
/// under it.
pub(crate) fn title(out: &mut Vec<Prim>, k: &Look, title: &str, x: f64, wide: f64, t: &TextOpts) -> f64 {
    let size = t.set.size;
    let s = fit(title, size, wide - PAD);
    if s.is_empty() {
        return PAD + 4.0;
    }
    let tall = size.max(10.0);
    let p = text_w(x, PAD + 4.0 + tall / 2.0, s, size, k.label, "start", 0.0, 600);
    out.push(dressed(p, t));
    PAD + 4.0 + tall + 6.0
}

/// A legend to draw in its column: where it is and how wide, its title, its items' ink.
pub(crate) struct Side<'a> {
    pub place: &'static str,
    pub wide: f64,
    pub title: &'a str,
    pub ink: &'a str,
}

/// Draws the legend `s` of `items` (name, colour) in a visual `w` by `h`, as many rows as the
/// height holds, the last one how many are left out when some are; `mark` tells swatch `i` apart in high contrast.
pub(crate) fn draw<'a>(
    out: &mut Vec<Prim>,
    k: &Look,
    s: &Side<'_>,
    items: impl IntoIterator<Item = (&'a str, &'a str)>,
    t: &TextOpts,
    (w, h): (f64, f64),
    mark: &dyn Fn(Prim, usize) -> Prim,
) {
    let size = t.set.size;
    let x = left(s.place, s.wide, w);
    let tall = size.max(10.0);
    let mut y = title(out, k, s.title, x, s.wide, t);
    let items: Vec<(&str, &str)> = items.into_iter().collect();
    let rows = ((h - PAD - y + 6.0) / (tall + 6.0)).floor().max(0.0) as usize;
    let shown = if items.len() > rows {
        rows.saturating_sub(1)
    } else {
        rows
    };
    for (i, (name, color)) in items.iter().copied().take(shown).enumerate() {
        out.push(mark(k.swatch(x, y + tall / 2.0 - 5.0, 10.0, color), i));
        let name = fit(name, size, s.wide - PAD - 14.0);
        if !name.is_empty() {
            let p = text_w(x + 14.0, y + tall / 2.0, name, size, s.ink, "start", 0.0, 400);
            out.push(dressed(p, t));
        }
        y += tall + 6.0;
    }
    if items.len() > rows && rows > 0 {
        let more = format!("+{}", items.len() - shown);
        let p = text_w(x + 14.0, y + tall / 2.0, more, size, s.ink, "start", 0.0, 400);
        out.push(dressed(p, t));
    }
}

//! A legend at the left or right of one of BIcraft's own visuals: its title above its items, one
//! item a row, in a column the plot gives up. The layouts draw the plot as in a narrower visual
//! and, for a legend at the left, move it over. The TypeScript twin is
//! `crates/engine/src/visual_runtime/legend.ts`; the engine's golden tests compare both.
//!
//! Role: render visual

use crate::chart_pack::{est, fit};
use crate::inks::Ink;
use crate::legends::{Key, LegendView};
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

/// The room between the column and the plot beyond the plot's own margin: 11 px in all.
fn gap(k: &Look) -> f64 {
    k.since(3.0, 0.0)
}

/// The width a legend of `names` under `title`, their swatches `key`, takes from a visual `w` wide,
/// its gap to the plot included (0: no room for one).
pub(crate) fn width<'a>(
    k: &Look,
    title: &str,
    names: impl IntoIterator<Item = &'a str>,
    key: Key,
    size: f64,
    w: f64,
) -> f64 {
    let inner = names
        .into_iter()
        .fold(est(title, size), |a, n| a.max(key.reach(k) + est(n, size)));
    let wide = ((inner + 1.0).min(WIDEST) + PAD + gap(k)).min((w * SHARE).floor());
    if wide >= PAD + 10.0 { wide } else { 0.0 }
}

/// The width of a column whose widest item is cut, in a visual wide enough for any.
pub(crate) fn most(k: &Look) -> f64 {
    WIDEST + PAD + gap(k)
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
pub(crate) fn left(k: &Look, place: &str, wide: f64, w: f64) -> f64 {
    if place == "Left" { PAD } else { w - wide + gap(k) }
}

/// The widest text in a column `wide` pixels wide, `from` pixels after its left edge.
pub(crate) fn room(k: &Look, wide: f64, from: f64) -> f64 {
    wide - PAD - gap(k) - from
}

/// Moves a column drawn from primitive `from` on and ending at `end` along its side: where the look
/// says, down to the foot of a visual `h` tall.
pub(crate) fn settle(out: &mut [Prim], from: usize, end: f64, h: f64, k: &Look) {
    let dy = (h - PAD - end) * k.align.unwrap_or(0.0);
    if dy > 0.0 {
        for p in out.iter_mut().skip(from) {
            p.shift_y(dy);
        }
    }
}

/// The column's title at the top (none when empty), in the legend's text `t`; the top of what is
/// under it.
pub(crate) fn title(out: &mut Vec<Prim>, k: &Look, title: &str, x: f64, wide: f64, t: &TextOpts) -> f64 {
    let size = t.set.size;
    let s = fit(title, size, room(k, wide, 0.0));
    if s.is_empty() {
        return PAD + 4.0;
    }
    let tall = size.max(10.0);
    let p = text_w(x, PAD + 4.0 + tall / 2.0, s, size, &k.label, "start", 0.0, 600);
    out.push(dressed(p, t));
    PAD + 4.0 + tall + 6.0
}

/// A legend to draw in its column: where it is and how wide, its title, its items' ink.
pub(crate) struct Side<'a> {
    pub place: &'static str,
    pub wide: f64,
    pub title: &'a str,
    pub ink: &'a str,
    pub key: Key,
    /// The first item in view, as the reader scrolled the column.
    pub first: usize,
}

/// Draws the legend `s` of `items` (name, colour) in a visual `w` by `h`, as many rows as the
/// height holds, the last one how many are out of view when some are; `ink` tells swatch `i` apart in high
/// contrast. The view of a column that overflows, which the reader scrolls.
pub(crate) fn draw<'a>(
    out: &mut Vec<Prim>,
    k: &Look,
    s: &Side<'_>,
    items: impl IntoIterator<Item = (&'a str, &'a str)>,
    t: &TextOpts,
    (w, h): (f64, f64),
    ink: &dyn Fn(usize) -> Ink,
) -> Option<LegendView> {
    let size = t.set.size;
    let x = left(k, s.place, s.wide, w);
    let from = out.len();
    let reach = s.key.reach(k);
    let tall = size.max(10.0);
    let mut y = title(out, k, s.title, x, s.wide, t);
    let items: Vec<(&str, &str)> = items.into_iter().collect();
    let rows = ((h - PAD - y + 6.0) / (tall + 6.0)).floor().max(0.0) as usize;
    let shown = if items.len() > rows {
        rows.saturating_sub(1)
    } else {
        rows
    };
    let head = y;
    let first = if shown > 0 && !k.earlier {
        s.first.min(items.len().saturating_sub(shown))
    } else {
        0
    };
    for (i, (name, color)) in items.iter().copied().enumerate().skip(first).take(shown) {
        // each its mark's shape, in the room of the widest
        let key = match (s.key, ink(i)) {
            (Key::Disc, _) | (Key::Line(_), Ink::Dash(_)) => s.key,
            (_, ink) => Key::of(ink),
        };
        key.push(out, k, x, y + tall / 2.0, color, ink(i));
        let name = fit(name, size, room(k, s.wide, reach));
        if !name.is_empty() {
            let p = text_w(x + reach, y + tall / 2.0, name, size, s.ink, "start", 0.0, 400);
            out.push(dressed(p, t));
        }
        y += tall + 6.0;
    }
    if items.len() > rows && rows > 0 {
        let more = format!("+{}", items.len().saturating_sub(shown));
        let mark = [x + reach, y - 3.0, est(&more, size), tall + 6.0];
        let p = text_w(x + reach, y + tall / 2.0, more, size, s.ink, "start", 0.0, 400);
        out.push(dressed(p, t));
        if shown == 0 || k.earlier {
            return None;
        }
        // the bar in the visual's margin, beside the column
        let edge = if s.place == "Left" { PAD - 2.0 } else { w - 2.0 };
        let names = items.iter().map(|(n, _)| *n);
        return crate::legends::lines(
            (first, shown, items.len()),
            tall + 6.0,
            [
                [x, head, room(k, s.wide, 0.0), h - PAD - head],
                crate::legends::strip(edge, head, h - PAD),
                mark,
            ],
            &k.text,
            names.clone().take(first).chain(names.skip(first + shown)),
        );
    }
    settle(out, from, y - 6.0, h, k);
    None
}

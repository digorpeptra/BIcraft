//! One series in colour and the others in grey, and notes written on the curve (docs/formats/
//! chart-pack.md "One series in color", "Notes on the curve"): which series tells the story, the
//! greys of the others, and where each note goes so that no line crosses it. The Rust twin of
//! `crates/engine/src/chart_pack/story.ts`.
//! Role: render visual

use serde_json::Value;

use super::{circle, line, opt_text, rect};
use crate::clear::{Clear, wide, wrapped};
use crate::look::{Look, text_w};
use crate::spec::Prim;

/// The notes the author types in the format pane.
pub const TYPED_NOTES: usize = 3;
/// Most notes written: past them they are counted.
pub const MAX_NOTES: usize = 12;
/// A note's text: its widest line and its most lines.
const NOTE_WIDE: f64 = 150.0;
const NOTE_LINES: usize = 3;
/// How far from its point a note is tried, over it and then under it.
const AWAY: [f64; 8] = [12.0, 22.0, 34.0, 48.0, 66.0, 88.0, 116.0, 150.0];

/// A series' first and last values.
pub(crate) type Ends = Option<(f64, f64)>;

/// The series that changed most from its first value to its last (the first of equals); `None` when
/// none changed.
pub(crate) fn changed_most(ends: &[Ends]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, e) in ends.iter().enumerate() {
        let Some((a, b)) = e else { continue };
        let by = (b - a).abs();
        if by > 0.0 && best.is_none_or(|(_, most)| by > most) {
            best = Some((i, by));
        }
    }
    best.map(|(i, _)| i)
}

/// A note typed by the author: where on the axis, and its text.
pub(crate) struct Typed {
    pub at: String,
    pub text: String,
}

/// The notes typed in the format pane (`note1At`, `note1Text`…); one without a text is none.
pub(crate) fn typed(o: &Value) -> Vec<Typed> {
    (1..=TYPED_NOTES)
        .map(|i| Typed {
            at: opt_text(o, &format!("note{i}At"), 100).trim().to_string(),
            text: opt_text(o, &format!("note{i}Text"), 200).trim().to_string(),
        })
        .filter(|n| !n.text.is_empty())
        .collect()
}

/// A note at a point of a curve.
pub(crate) struct Note {
    pub x: f64,
    pub y: f64,
    /// The line it is on.
    pub of: usize,
    pub text: String,
    pub color: String,
}

/// Writes `notes` inside the plot `[x0, y0, x1, y1]`, each beside its point where neither a line nor a
/// word is, joined to it by a thin line; one with no such place stands on a plate at the plot's edge.
/// Returns how many have no place at all.
pub(crate) fn write_notes(
    p: &mut Vec<Prim>,
    k: &Look,
    notes: &[Note],
    clear: &mut Clear,
    [x0, y0, x1, y1]: [f64; 4],
) -> usize {
    let size = k.tick;
    let row = size + 3.0;
    let mut left = notes.len().saturating_sub(MAX_NOTES);
    // no note hides another's point
    for n in notes.iter().take(MAX_NOTES) {
        clear.mark([n.x - 4.0, n.y - 4.0, n.x + 4.0, n.y + 4.0]);
    }
    for n in notes.iter().take(MAX_NOTES) {
        let lines = wrapped(&n.text, size, NOTE_WIDE.min((x1 - x0) * 0.45), NOTE_LINES);
        let (w, h) = (wide(&lines, size), lines.len() as f64 * row);
        if lines.is_empty() || w > x1 - x0 || h > y1 - y0 {
            left += 1;
            continue;
        }
        // the text's box for a side, a distance and where its point is along it
        let at = |up: bool, away: f64, along: f64| {
            let bx = (n.x - w * along).min(x1 - w).max(x0);
            let by = if up { n.y - away - h } else { n.y + away };
            [bx, by, bx + w, by + h]
        };
        let inside = |b: &[f64; 4]| b[1] >= y0 - 0.01 && b[3] <= y1 + 0.01;
        // the thin line from the text to its point
        let stem = |b: &[f64; 4]| {
            let (from, to) = if b[3] < n.y {
                (b[3] + 1.0, n.y - 5.0)
            } else {
                (n.y + 5.0, b[1] - 1.0)
            };
            [n.x - 0.5, from, n.x + 0.5, to]
        };
        let near = |b: &[f64; 4]| [b[0] - 2.0, b[1], b[2] + 2.0, b[3]];
        let mut found: Option<[f64; 4]> = None;
        'look: for alone in [true, false] {
            for away in AWAY {
                for up in [true, false] {
                    for along in [0.5, 0.0, 1.0] {
                        let b = at(up, away, along);
                        if inside(&b)
                            && clear.free(&near(&b))
                            && clear.open(&stem(&b))
                            && (!alone || clear.uncrossed(&stem(&b), Some(n.of)))
                        {
                            found = Some(b);
                            break 'look;
                        }
                    }
                }
            }
        }
        // no place free of lines: on a plate, clear of the other words
        let plate = found.is_none();
        let b = found.or_else(|| {
            [y0, y1 - h]
                .into_iter()
                .flat_map(|y| [0.5, 0.0, 1.0].map(|along| (y, along)))
                .map(|(y, along)| {
                    let b = at(true, 0.0, along);
                    [b[0], y, b[2], y + h]
                })
                .find(|b| clear.open(&near(b)) && (b[3] < n.y - 6.0 || b[1] > n.y + 6.0))
        });
        let Some(b) = b else {
            left += 1;
            continue;
        };
        if plate {
            let mut back = rect(b[0] - 3.0, b[1], w + 6.0, h, &k.surface, 0.9);
            if let Prim::Rect { deco, .. } = &mut back {
                deco.rx = 2.0;
                deco.role = "pill";
            }
            p.push(back);
        }
        let s = stem(&b);
        if s[3] - s[1] > 2.0 {
            p.push(line(n.x, s[1], n.x, s[3], &k.text, 1.0));
        }
        let mut dot = circle(n.x, n.y, 3.0, &k.surface, 1.0);
        if let Prim::Circle { deco, .. } = &mut dot {
            deco.stroke.clone_from(&n.color);
            deco.sw = 1.5;
        }
        p.push(dot);
        for (i, l) in lines.iter().enumerate() {
            let y = b[1] + (i as f64 + 0.5) * row;
            p.push(text_w(
                (b[0] + b[2]) / 2.0,
                y,
                l.clone(),
                size,
                &k.label,
                "middle",
                0.0,
                400,
            ));
        }
        clear.mark(near(&b));
        clear.mark(s);
    }
    left
}

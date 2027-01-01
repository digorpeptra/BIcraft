//! What a finished layout of one of BIcraft's visuals owes its reader (docs/formats/visual-look.md
//! "Texts and chips over marks"): a value's chip hides no line and no point, and a text over a fill
//! keeps 4.5:1 on the colour that is really under it, the translucent fills and the gradients
//! counted. The Rust twin of `crates/engine/src/visual_runtime/readable.ts`.
//!
//! Role: render visual colour

use crate::chart_pack::est;
use crate::look::{Look, contrast, mix};
use crate::spec::{Prim, r2};

/// The contrast a text keeps on what is under it.
const READ: f64 = 4.5;
/// How far a chip moves to clear a mark, and by how much at a time.
const FAR: usize = 8;
const STEP: f64 = 4.0;
/// A circle up to this radius is a point; the outline of a larger one is a line.
const POINT: f64 = 12.0;
/// Most pairs of a text and a mark looked at: a drawing of more keeps its inks.
const MOST: usize = 20_000_000;

type Box4 = [f64; 4];

fn meet(a: &Box4, b: &Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Moves the chips off the lines and points they cover, or leaves the chip out, then gives the texts
/// over a fill an ink that reads there.
pub(crate) fn settle(prims: &mut [Prim], k: &Look, w: f64, h: f64) {
    crate::identity::dress(prims, k, w, h);
    if k.earlier {
        return;
    }
    if k.pills {
        chips(prims, k, h);
    }
    inks(prims, k);
}

/// The box of an upright text.
fn text_box(p: &Prim) -> Option<Box4> {
    let Prim::Text {
        x,
        y,
        text,
        size,
        anchor,
        rotate,
        ..
    } = p
    else {
        return None;
    };
    if *rotate != 0.0 || text.is_empty() {
        return None;
    }
    let wide = est(text, *size);
    let x0 = match *anchor {
        "start" => *x,
        "end" => x - wide,
        _ => x - wide / 2.0,
    };
    Some([x0, y - size / 2.0, x0 + wide, y + size / 2.0])
}

/// Whether the segment from `a` to `b` passes through `r`.
fn crosses(a: (f64, f64), b: (f64, f64), r: &Box4) -> bool {
    // the part of the segment inside each pair of sides
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, d, lo, hi) in [(a.0, b.0 - a.0, r[0], r[2]), (a.1, b.1 - a.1, r[1], r[3])] {
        if d.abs() < 1e-9 {
            if p < lo || p > hi {
                return false;
            }
            continue;
        }
        let (u, v) = ((lo - p) / d, (hi - p) / d);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    t0 <= t1
}

/// Whether the line or point `p` is under `r`.
fn under(p: &Prim, r: &Box4) -> bool {
    match p {
        Prim::Path { points, width, .. } => {
            let g = width / 2.0;
            let r = [r[0] - g, r[1] - g, r[2] + g, r[3] + g];
            points.windows(2).any(|s| match s {
                [a, b] => crosses(*a, *b, &r),
                _ => false,
            })
        }
        Prim::Circle {
            cx,
            cy,
            r: radius,
            opacity,
            ..
        } if *opacity > 0.0 => {
            let (dx, dy) = (
                (r[0] - cx).max(cx - r[2]).max(0.0),
                (r[1] - cy).max(cy - r[3]).max(0.0),
            );
            let near = dx * dx + dy * dy < radius * radius;
            // the outline of a large one: a corner of the box is out of it
            let (fx, fy) = (
                (r[0] - cx).abs().max((r[2] - cx).abs()),
                (r[1] - cy).abs().max((r[3] - cy).abs()),
            );
            near && (*radius <= POINT || fx * fx + fy * fy > radius * radius)
        }
        _ => false,
    }
}

fn chips(prims: &mut [Prim], k: &Look, h: f64) {
    let all: Vec<(usize, Box4)> = prims
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match p {
            Prim::Rect {
                x,
                y,
                w,
                h,
                fill,
                deco,
                ..
            } if deco.role == "pill" && *fill == *k.label => Some((i, [*x, *y, x + w, y + h])),
            _ => None,
        })
        .collect();
    let marks: Vec<usize> = (0..prims.len())
        .filter(|i| matches!(prims.get(*i), Some(Prim::Path { .. } | Prim::Circle { .. })))
        .collect();
    if all.len().saturating_mul(marks.len()) > MOST / 100 {
        return;
    }
    // the texts that are no chip's, then the chips in their place
    let own: std::collections::HashSet<usize> = all.iter().map(|(i, _)| i + 1).collect();
    let mut taken: Vec<Box4> = prims
        .iter()
        .enumerate()
        .filter(|(i, _)| !own.contains(i))
        .filter_map(|(_, p)| text_box(p))
        .collect();
    for (i, b) in all {
        let free = |dy: f64| {
            let b = [b[0], b[1] + dy, b[2], b[3] + dy];
            (dy == 0.0 || (b[1] >= 1.0 && b[3] <= h - 1.0 && !taken.iter().any(|t| meet(t, &b))))
                && !marks.iter().filter_map(|m| prims.get(*m)).any(|p| under(p, &b))
        };
        // where it is, else up or down by the least that clears the marks
        let places = (0..=FAR).flat_map(|n| {
            let d = n as f64 * STEP;
            [-d, d]
        });
        let to = places.into_iter().find(|dy| free(*dy));
        let dy = to.unwrap_or(0.0);
        if let Some(Prim::Rect { y, opacity, .. }) = prims.get_mut(i) {
            *y = r2(*y + dy);
            if to.is_none() {
                *opacity = 0.0;
            }
        }
        if let Some(Prim::Text { y, fill, .. }) = prims.get_mut(i + 1) {
            *y = r2(*y + dy);
            if to.is_none() && *fill == k.on(&k.label, &k.label) {
                *fill = k.label.to_string();
            }
        }
        taken.push([b[0], b[1] + dy, b[2], b[3] + dy]);
    }
}

/// Whether (`x`, `y`) is inside the polygon `points`.
fn inside(points: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut odd = false;
    let mut prev = points.last();
    for p in points {
        if let Some(q) = prev
            && (p.1 > y) != (q.1 > y)
            && x < (q.0 - p.0) * (y - p.1) / (q.1 - p.1) + p.0
        {
            odd = !odd;
        }
        prev = Some(p);
    }
    odd
}

fn turned(deco: &crate::spec::Deco) -> bool {
    deco.worn.as_ref().is_some_and(|w| w.turned)
}

/// What is drawn over the colour of a shape.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    /// A small motif: the colour is still the mark's.
    Motif,
    Pattern,
}

/// What is drawn over the shape `p` when (`x`, `y`) is on it.
fn covers(p: &Prim, x: f64, y: f64) -> Option<Over> {
    let (on, deco) = match p {
        Prim::Rect {
            x: x0,
            y: y0,
            w,
            h,
            deco,
            ..
        } => (x >= *x0 && x <= x0 + w && y >= *y0 && y <= y0 + h, deco),
        Prim::Circle { cx, cy, r, deco, .. } => ((x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r, deco),
        Prim::Poly { points, deco, .. } => (inside(points, x, y), deco),
        _ => return None,
    };
    on.then(|| match deco.worn.as_deref() {
        Some(w) if w.pic.as_ref().is_some_and(|p| p.motif) => Over::Motif,
        Some(w) if w.pat.is_some() || w.pic.is_some() => Over::Pattern,
        _ => Over::Nothing,
    })
}

/// The colour of `under` at (`x`, `y`) once `p` is drawn over it.
fn over(p: &Prim, x: f64, y: f64, under: String) -> String {
    let (fill, opacity) = match p {
        Prim::Rect {
            x: x0,
            y: y0,
            w,
            h,
            fill,
            opacity,
            deco,
        } if x >= *x0 && x <= x0 + w && y >= *y0 && y <= y0 + h => {
            if deco.grad.is_empty() {
                (fill.clone(), *opacity)
            } else {
                let t = if turned(deco) {
                    (x - x0) / w.max(1.0)
                } else {
                    (y - y0) / h.max(1.0)
                };
                (mix(&deco.grad, fill, t), *opacity)
            }
        }
        Prim::Circle {
            cx,
            cy,
            r,
            fill,
            opacity,
            deco,
        } if (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r => {
            if deco.grad.is_empty() {
                (fill.clone(), *opacity)
            } else {
                let along = if turned(deco) { x - cx } else { y - cy };
                (mix(&deco.grad, fill, (along + r) / (2.0 * r)), *opacity)
            }
        }
        Prim::Poly {
            points,
            fill,
            opacity,
            ..
        } if inside(points, x, y) => (fill.clone(), *opacity),
        _ => return under,
    };
    mix(&under, &fill, opacity.clamp(0.0, 1.0))
}

fn inks(prims: &mut [Prim], k: &Look) {
    let fills: Vec<usize> = (0..prims.len())
        .filter(|i| {
            matches!(prims.get(*i), Some(Prim::Rect { opacity, .. } | Prim::Circle { opacity, .. }
                | Prim::Poly { opacity, .. }) if *opacity > 0.0)
        })
        .collect();
    // on an identity's ground a meaning's own colour (a loss in red) reads too
    let grounded = k.id.as_ref().is_some_and(|i| i.has_ground());
    // over an image of one's own every text stands on a plate, whatever its ink
    let pictured = k.id.as_ref().is_some_and(|i| i.pictured());
    // over a small motif on the ground a text stands on one where it would not read
    let motifs = crate::motif::of_ground(k);
    let (from, to) = crate::motif::ground_of(k);
    let laid = |ink: &str| motifs.as_ref()?.plate(k, ink, (&from, &to));
    let on = k.on(&k.label, &k.label);
    // an ink the options set is the reader's own choice; a text with a halo reads on it
    let mine = |p: &Prim| {
        matches!(p, Prim::Text { fill, font, .. }
            if (grounded && !font.inked) || [&*k.text, &*k.label, k.dark, "#FFFFFF", on.as_str()].contains(&fill.as_str()))
    };
    let texts: Vec<usize> = (0..prims.len())
        .filter(|i| {
            prims.get(*i).is_some_and(|p| {
                matches!(p, Prim::Text { font, .. } if font.halo.is_empty())
                    && (pictured || motifs.is_some() || mine(p))
            })
        })
        .collect();
    if (fills.is_empty() && !grounded && !pictured && motifs.is_none())
        || fills.len().saturating_mul(texts.len()) > MOST
    {
        return;
    }
    let base = k.back.clone();
    for i in texts {
        let Some(b) = prims.get(i).and_then(text_box) else {
            // (one that leans: nothing is known of what is under it but the ground)
            if let Some(Prim::Text { font, fill, .. }) = prims.get_mut(i) {
                if pictured {
                    font.plate.clone_from(&k.surface);
                } else if let Some(c) = laid(fill) {
                    font.plate = c;
                }
            }
            continue;
        };
        let own = !prims.get(i).is_some_and(mine);
        let (x, y) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
        let below = || fills.iter().take_while(|f| **f < i).filter_map(|f| prims.get(*f));
        // no ink reads on a pattern: the text stands on a plate of the page's colour
        let busy = if pictured {
            below().fold(true, |busy, p| match covers(p, x, y) {
                Some(Over::Pattern) => true,
                Some(Over::Motif) => false,
                // (the image is still seen through a pale shape)
                Some(Over::Nothing) => busy && p.opacity() < 0.9,
                None => busy,
            })
        } else {
            k.id.is_some() && below().filter_map(|p| covers(p, x, y)).last() == Some(Over::Pattern)
        };
        // what lies last under it: a small motif on its mark, or that of the ground
        let last = below().filter_map(|p| covers(p, x, y)).last();
        // (that of the ground is still seen through a pale shape)
        let through = motifs.is_some()
            && below()
                .filter(|p| covers(p, x, y).is_some())
                .all(|p| p.opacity() < 0.9);
        let under = if busy {
            k.surface.clone()
        } else {
            below().fold(base.clone(), |c, p| over(p, x, y, c))
        };
        if busy && let Some(Prim::Text { font, .. }) = prims.get_mut(i) {
            font.plate.clone_from(&under);
        }
        if !busy && (last == Some(Over::Motif) || (last.is_some() && through)) {
            // the mark's own colour behind the letters
            if let Some(Prim::Text { font, .. }) = prims.get_mut(i) {
                font.plate.clone_from(&under);
            }
        }
        if let Some(Prim::Text { fill, .. }) = prims.get_mut(i)
            && !own
            && contrast(fill, &under) < READ
        {
            // the look's own ink first
            *fill = if contrast(&k.label, &under) >= READ {
                k.label.to_string()
            } else {
                k.on(&under, &under)
            };
        }
        if last.is_none()
            && let Some(Prim::Text { font, fill, .. }) = prims.get_mut(i)
            && let Some(c) = laid(fill)
        {
            font.plate = c;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chip(k: &Look, x: f64, y: f64) -> Vec<Prim> {
        let mut out = Vec::new();
        k.value_label(&mut out, x, y, "42".into(), 'c', 0.0, 11.0);
        out
    }

    fn line(points: &[(f64, f64)]) -> Prim {
        Prim::Path {
            points: points.to_vec(),
            stroke: "#117568".into(),
            width: 2.5,
            ink: crate::inks::Ink::Plain,
        }
    }

    #[test]
    fn a_chip_leaves_a_line_in_sight() {
        let k = Look::of(Some(&json!({"pills": true})), None);
        let mut prims = vec![line(&[(0.0, 60.0), (100.0, 62.0)])];
        prims.extend(chip(&k, 50.0, 58.0));
        settle(&mut prims, &k, 400.0, 120.0);
        let Prim::Rect {
            x, y, w, h, opacity, ..
        } = &prims[1]
        else {
            panic!("{prims:?}")
        };
        assert!(
            *opacity > 0.0 && !under(&prims[0], &[*x, *y, x + w, y + h]),
            "{prims:?}"
        );
        // the text goes with it
        let b = text_box(&prims[2]).unwrap();
        assert!(b[1] >= *y && b[3] <= y + h, "{prims:?}");
        // lines everywhere: the text alone, in an ink read without the chip
        let mut prims: Vec<Prim> = (0..30)
            .map(|i| line(&[(0.0, f64::from(i) * 6.0), (100.0, f64::from(i) * 6.0)]))
            .collect();
        prims.extend(chip(&k, 50.0, 58.0));
        settle(&mut prims, &k, 400.0, 180.0);
        assert!(matches!(&prims[30], Prim::Rect { opacity, .. } if *opacity == 0.0));
        assert!(matches!(&prims[31], Prim::Text { fill, .. } if *fill == *k.label));
    }

    #[test]
    fn a_text_reads_on_what_is_under_it() {
        for (style, theme) in [
            (json!({"preset": "minimal"}), json!({"background": "#1E2130"})),
            (json!({}), json!({})),
            (json!({"preset": "bold"}), json!({"background": "#1E2130"})),
        ] {
            let k = Look::of(Some(&style), Some(&theme));
            for fill in ["#7FB1FF", "#117568", "#777777", "#14213D", "#FFB454"] {
                for opacity in [1.0, 0.7, 0.4] {
                    let mut prims = vec![
                        crate::chart_pack::rect(0.0, 0.0, 80.0, 40.0, fill, opacity),
                        crate::chart_pack::text(40.0, 20.0, "42".into(), 11.0, &k.label, "middle"),
                        crate::chart_pack::text(40.0, 20.0, "42".into(), 11.0, "#C00000", "middle"),
                    ];
                    settle(&mut prims, &k, 400.0, 40.0);
                    let under = mix(&k.back, fill, opacity);
                    let Prim::Text { fill: ink, .. } = &prims[1] else {
                        panic!()
                    };
                    assert!(contrast(ink, &under) >= READ, "{ink} on {under}");
                    // a colour the reader set stays
                    assert!(matches!(&prims[2], Prim::Text { fill, .. } if fill == "#C00000"));
                }
            }
        }
    }
}

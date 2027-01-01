//! The points of a chart of thousands (G1403): each a disc, with an edge or not. Painting one goes through its
//! outline, its edge's and the pixels under both; ten thousand of them took a fifth of a second. A disc of one
//! size is the same picture wherever it stands, but for where it falls within a pixel: it is painted once for
//! each eighth of a pixel, as coverage, and laid down in its colours at each point. The first points of a
//! picture are painted as any other shape, so that a small chart is the same to the bit.
//!
//! Role: render visual

use std::collections::HashMap;

use tiny_skia::{FillRule, Mask, PathBuilder, Pixmap, Stroke, Transform};

/// Discs painted by their outline before the others are laid down.
const FEW: usize = 500;
/// Places within a pixel told apart, along each side.
const PARTS: f32 = 8.0;
/// Radii told apart in a pixel.
const SIZES: f32 = 16.0;
/// Largest disc kept, in pixels, and most of them.
const LARGEST: f32 = 48.0;
const MOST: usize = 4_096;

/// A disc's size and place within a pixel, and its edge's width, in the steps above.
type Key = (u16, u16, u8, u8);
/// The colours and opacities of the disc and of its edge.
type Inks = ([u8; 4], [u8; 4]);

/// What a disc paints of the pixels around it, from the one its centre is in: each a colour multiplied by its
/// opacity, as the picture's.
#[derive(Debug, Clone)]
struct Stamp {
    /// Pixels on each side of the centre's.
    reach: i64,
    pixels: Vec<[u8; 4]>,
}

/// The discs of one picture.
#[derive(Debug, Clone, Default)]
pub(crate) struct Dots {
    kept: HashMap<(Key, Inks), Stamp>,
    seen: usize,
    /// Those laid down (tests).
    #[cfg(test)]
    pub laid: usize,
}

/// A disc in the picture's pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dot {
    pub cx: f32,
    pub cy: f32,
    pub r: f32,
    /// Its colour and opacity.
    pub fill: ([u8; 3], f32),
    /// Its edge's colour, opacity and width.
    pub edge: Option<([u8; 3], f32, f32)>,
}

/// `v`, at most 255 times 255, of 255 parts, rounded.
fn part_of(v: u16) -> u16 {
    let v = v + 128;
    (v + (v >> 8)) >> 8
}

/// `over` laid on `under`, both multiplied by their opacity.
fn laid(under: [u8; 4], over: [u8; 4]) -> [u8; 4] {
    let left = 255 - u16::from(over[3]);
    let one = |i: usize| (u16::from(over[i]) + part_of(u16::from(under[i]) * left)).min(255) as u8;
    [one(0), one(1), one(2), one(3)]
}

impl Stamp {
    fn of((r, wide, px, py): Key, (fill, edge): Inks) -> Option<Stamp> {
        let (r, wide) = (f32::from(r) / SIZES, f32::from(wide) / SIZES);
        let reach = (r + wide / 2.0).ceil() as u32 + 1;
        let side = 2 * reach + 1;
        let at = |p: u8| reach as f32 + (f32::from(p) + 0.5) / PARTS;
        let path = PathBuilder::from_circle(at(px), at(py), r.max(0.05))?;
        let mut pixels = vec![[0u8; 4]; (side * side) as usize];
        let mut lay = |p: &tiny_skia::Path, c: [u8; 4]| {
            let mut m = Mask::new(side, side)?;
            m.fill_path(p, FillRule::Winding, true, Transform::identity());
            for (to, m) in pixels.iter_mut().zip(m.data()) {
                let a = part_of(u16::from(*m) * u16::from(c[3]));
                let of = |v: u8| part_of(u16::from(v) * a) as u8;
                *to = laid(*to, [of(c[0]), of(c[1]), of(c[2]), a as u8]);
            }
            Some(())
        };
        lay(&path, fill)?;
        if wide > 0.0 {
            let s = Stroke {
                width: wide,
                ..Stroke::default()
            };
            lay(&path.stroke(&s, 1.0)?, edge)?;
        }
        Some(Stamp {
            reach: i64::from(reach),
            pixels,
        })
    }

    /// Lays it down on `pm`, its centre in pixel (`x`, `y`).
    fn lay(&self, pm: &mut Pixmap, (x, y): (i64, i64)) {
        let (w, h) = (i64::from(pm.width()), i64::from(pm.height()));
        let side = 2 * self.reach + 1;
        let (left, top) = (x - self.reach, y - self.reach);
        let (from, to) = ((-left).clamp(0, side), (w - left).clamp(0, side));
        if from >= to {
            return;
        }
        let data = pm.data_mut();
        for row in (-top).clamp(0, side)..(h - top).clamp(0, side) {
            let line = self
                .pixels
                .get((row * side + from) as usize..(row * side + to) as usize);
            let at = (((top + row) * w + left + from) * 4) as usize;
            let under = data.get_mut(at..at + ((to - from) * 4) as usize);
            let (Some(line), Some(under)) = (line, under) else {
                continue;
            };
            // (no branch by pixel: the compiler works out several at once)
            let (under, _) = under.as_chunks_mut::<4>();
            for (over, under) in line.iter().zip(under) {
                *under = laid(*under, *over);
            }
        }
    }
}

impl Dots {
    /// Lays `d` down on `pm`; `false`, painting nothing, when it is to be painted as any other shape: one of the
    /// first, or one of no usual size.
    pub(crate) fn lay(&mut self, pm: &mut Pixmap, d: &Dot) -> bool {
        self.seen = self.seen.saturating_add(1);
        let wide = d.edge.map_or(0.0, |e| e.2);
        let usual = d.r > 0.0 && d.r + wide <= LARGEST && wide >= 0.0;
        if self.seen <= FEW || !usual || !(d.cx.abs() < 1e6 && d.cy.abs() < 1e6) {
            return false;
        }
        let (x, y) = (d.cx.floor(), d.cy.floor());
        let part = |v: f32| (v * PARTS).floor().clamp(0.0, PARTS - 1.0) as u8;
        let step = |v: f32| (v * SIZES).round() as u16;
        let ink = |(c, a): ([u8; 3], f32)| [c[0], c[1], c[2], (a.clamp(0.0, 1.0) * 255.0).round() as u8];
        let inks = (ink(d.fill), d.edge.map_or([0; 4], |(c, a, _)| ink((c, a))));
        let key = ((step(d.r), step(wide), part(d.cx - x), part(d.cy - y)), inks);
        if !self.kept.contains_key(&key) {
            if self.kept.len() >= MOST {
                self.kept.clear();
            }
            let Some(s) = Stamp::of(key.0, inks) else {
                return false;
            };
            self.kept.insert(key, s);
        }
        let Some(s) = self.kept.get(&key) else {
            return false;
        };
        s.lay(pm, (x as i64, y as i64));
        #[cfg(test)]
        {
            self.laid += 1;
        }
        true
    }
}

/// A disc of a drawing, in its own pixels, as [`covered`] looks at it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Disc {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    /// How far past `r` its edge goes.
    pub past: f64,
    /// The opacity of its inside.
    pub opacity: f64,
}

/// Side of the squares [`covered`] cuts the drawing in, and most of them.
const SQUARE: f64 = 2.0;
const MOST_SQUARES: f64 = 4_000_000.0;
/// What is left of a colour under others that no pixel shows: less than half a level.
const LOST: f32 = 1.0 / 512.0;

/// Which of `discs`, painted in that order, change no pixel: those under so many others that nothing of their
/// colour is left. None of a drawing of no more than can be read.
pub(crate) fn covered(discs: &[Disc]) -> Vec<bool> {
    let mut out = vec![false; discs.len()];
    if discs.len() <= crate::crowd::MANY {
        return out;
    }
    let sound = |d: &Disc| [d.x, d.y, d.r, d.past].iter().all(|v| v.is_finite()) && d.r + d.past < 1e3;
    let ends = |of: fn(&Disc) -> f64| {
        let l = discs.iter().filter(|d| sound(d)).map(of);
        l.fold([f64::INFINITY, f64::NEG_INFINITY], |[a, b], v| {
            [a.min(v), b.max(v)]
        })
    };
    let ([x0, x1], [y0, y1]) = (ends(|d| d.x), ends(|d| d.y));
    let (across, down) = (
        ((x1 - x0) / SQUARE).floor() + 1.0,
        ((y1 - y0) / SQUARE).floor() + 1.0,
    );
    let squares = across * down;
    if !squares.is_finite() || squares > MOST_SQUARES {
        return out;
    }
    let (across, down) = (across as usize, down as usize);
    // what is left, in each square between the middles of the discs, of a colour painted next
    let mut left = vec![1.0f32; across * down];
    for (out, d) in out.iter_mut().zip(discs).rev().filter(|(_, d)| sound(d)) {
        let reach = d.r + d.past + 1.0;
        let place = |v: f64, from: f64, n: usize| {
            let at = |v: f64| ((v - from) / SQUARE).floor();
            // (past the middles of all the discs, nothing tells what is over it)
            (at(v - reach) >= 0.0 && at(v + reach) < n as f64)
                .then(|| (at(v - reach) as usize, at(v + reach) as usize))
        };
        let (Some((c0, c1)), Some((r0, r1))) = (place(d.x, x0, across), place(d.y, y0, down)) else {
            continue;
        };
        let rows = || (r0..=r1).map(|r| (r, r * across + c0..r * across + c1 + 1));
        *out = rows().all(|(_, l)| left.get(l).is_some_and(|l| l.iter().all(|v| *v < LOST)));
        if *out {
            continue;
        }
        let keeps = (1.0 - d.opacity.clamp(0.0, 1.0)) as f32;
        for (row, l) in rows() {
            // the squares of the row that are wholly inside
            let from = y0 + row as f64 * SQUARE - d.y;
            let far = from.abs().max((from + SQUARE).abs());
            let half = (d.r * d.r - far * far).max(0.0).sqrt();
            let (a, b) = (
                ((d.x - half - x0) / SQUARE).ceil(),
                ((d.x + half - x0) / SQUARE).floor(),
            );
            let skip = (a - c0 as f64).max(0.0) as usize;
            let take = (b - a).max(0.0) as usize;
            for v in left.get_mut(l).into_iter().flatten().skip(skip).take(take) {
                *v *= keeps;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Laid down, a point is the one its outline paints: few levels of one colour apart, over any ground.
    #[test]
    fn a_point_laid_down_is_the_one_painted() {
        for (i, (r, wide)) in [(5.0, 1.25), (6.5, 0.0), (2.0, 1.25), (12.3, 2.0)]
            .into_iter()
            .enumerate()
        {
            let mut painted = Pixmap::new(60, 60).unwrap();
            painted.fill(tiny_skia::Color::from_rgba8(240, 230, 220, 255));
            let mut laid = painted.clone();
            // (over the edge of the picture too)
            for (cx, cy) in [(30.0 + 0.0625, 29.0 + 0.5625), (1.0 + 0.4375, 58.0 + 0.8125)] {
                let d = Dot {
                    cx,
                    cy,
                    r,
                    fill: ([20, 90, 200], 0.7),
                    edge: (wide > 0.0).then_some(([10, 40, 90], 1.0, wide)),
                };
                let mut dots = Dots {
                    seen: FEW,
                    ..Dots::default()
                };
                assert!(dots.lay(&mut laid, &d));
                let path = PathBuilder::from_circle(cx, cy, r).unwrap();
                let mut p = tiny_skia::Paint::default();
                p.set_color_rgba8(20, 90, 200, (0.7f32 * 255.0).round() as u8);
                painted.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
                if wide > 0.0 {
                    p.set_color_rgba8(10, 40, 90, 255);
                    let s = Stroke {
                        width: wide,
                        ..Stroke::default()
                    };
                    painted.stroke_path(&path, &p, &s, Transform::identity(), None);
                }
            }
            // (an outline is cut into a few steps of a pixel, not the same ones when its place moves: one level
            // on an edge is not another's, and all of them together are)
            let apart = painted
                .data()
                .iter()
                .zip(laid.data())
                .map(|(a, b)| a.abs_diff(*b));
            let ground = [240, 230, 220, 255];
            let touched = painted.pixels().iter();
            let touched = touched.filter(|p| [p.red(), p.green(), p.blue(), p.alpha()] != ground);
            let (most, all) = apart.fold((0, 0), |(m, n), d| (d.max(m), n + usize::from(d)));
            let mean = all as f64 / (4 * touched.count()) as f64;
            assert!(
                most <= 48 && mean < 3.0,
                "case {i}: {most} levels apart, {mean} on average"
            );
        }
    }

    /// A point that is left out changed nothing: painted or not, the picture is the same but for one level.
    #[test]
    fn a_covered_point_changes_no_pixel() {
        let n = 30_000;
        let discs: Vec<Disc> = (0..n)
            .map(|i| Disc {
                x: 10.0 + (i * 7919 % 1009) as f64 / 10.0,
                y: 10.0 + (i * 104_729 % 997) as f64 / 10.0,
                r: 3.0 + (i % 3) as f64,
                past: 0.6,
                opacity: 0.7,
            })
            .collect();
        let hidden = covered(&discs);
        let count = hidden.iter().filter(|h| **h).count();
        assert!(count > n / 2 && count < n, "{count}");
        let paint = |all: bool| {
            let mut pm = Pixmap::new(130, 130).unwrap();
            let mut dots = Dots {
                seen: FEW,
                ..Dots::default()
            };
            for (i, d) in discs.iter().enumerate().filter(|(i, _)| all || !hidden[*i]) {
                let fill = ([(i % 251) as u8, (i % 7 * 36) as u8, 90], 0.7);
                let d = Dot {
                    cx: d.x as f32,
                    cy: d.y as f32,
                    r: d.r as f32,
                    fill,
                    edge: Some(([10, 40, 90], 1.0, 1.2)),
                };
                assert!(dots.lay(&mut pm, &d));
            }
            pm
        };
        let (whole, less) = (paint(true), paint(false));
        let apart = whole
            .data()
            .iter()
            .zip(less.data())
            .map(|(a, b)| a.abs_diff(*b))
            .max();
        assert!(apart <= Some(1), "{apart:?} levels");
        // see-through points, and few, are all painted; hostile ones break nothing
        let thin: Vec<Disc> = discs.iter().map(|d| Disc { opacity: 0.0, ..*d }).collect();
        assert!(!covered(&thin).contains(&true));
        assert!(!covered(&discs[..100]).contains(&true));
        let mut odd = discs.clone();
        odd[5].x = f64::NAN;
        odd[6].r = f64::INFINITY;
        odd[7].y = 1e300;
        assert_eq!(covered(&odd).len(), n);
    }

    #[test]
    fn the_first_points_and_hostile_ones_are_painted_as_any_shape() {
        let mut pm = Pixmap::new(20, 20).unwrap();
        let mut dots = Dots::default();
        let d = |cx: f32, r: f32| Dot {
            cx,
            cy: 5.0,
            r,
            fill: ([0; 3], 1.0),
            edge: None,
        };
        let first = (0..FEW).filter(|_| dots.lay(&mut pm, &d(5.0, 3.0))).count();
        assert_eq!(first, 0);
        assert!(dots.lay(&mut pm, &d(5.0, 3.0)));
        for (cx, r) in [
            (f32::NAN, 3.0),
            (5.0, f32::NAN),
            (5.0, 1e9),
            (f32::INFINITY, 3.0),
            (5.0, -1.0),
        ] {
            assert!(!dots.lay(&mut pm, &d(cx, r)), "{cx} {r}");
        }
        // far outside, nothing is painted and nothing fails
        assert!(dots.lay(&mut pm, &d(-900_000.0, 3.0)));
    }
}

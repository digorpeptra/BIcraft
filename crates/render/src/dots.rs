//! Thousands of dots of a few looks (a scatter told to draw each of its points): each look is painted once for each
//! eighth of a pixel it may stand at, then set down where the dots are, which takes a tenth of the time of filling
//! and edging every one. Fewer dots, high contrast and what is recorded for a file are drawn one by one.
//! Role: draw visual

use std::collections::HashMap;

use tiny_skia::Pixmap;

use crate::canvas::Canvas;
use crate::spec::{Deco, Prim};

/// The places in a pixel a dot is painted at, across and down (tiny-skia itself samples four).
const PLACES: i32 = 8;
/// Most looks kept: dots of as many sizes as there are dots are painted one by one.
const MAX_LOOKS: usize = 64;
/// The widest dot kept, in device pixels.
const MAX_SIDE: f32 = 64.0;

/// Dots that differ only by where they stand.
struct Look {
    r: f32,
    fill: String,
    alpha: (f32, f32),
    deco: Deco,
    painted: HashMap<(i32, i32), Option<Pixmap>>,
}

/// The dots of one drawing.
pub(crate) struct Dots {
    many: bool,
    looks: Vec<Look>,
}

impl Dots {
    /// The dots among `prims`: they are set down when they are many.
    pub(crate) fn of(cv: &Canvas, prims: &[Prim]) -> Dots {
        let most = crate::sampling::MAX_POINTS;
        let dots = || prims.iter().filter(|p| matches!(p, Prim::Circle { .. })).count();
        let many =
            prims.len() > most && cv.only_pixels() && !crate::canvas::high_contrast_on() && dots() > most;
        Dots {
            many,
            looks: Vec::new(),
        }
    }

    /// Sets down the dot of radius `r` at `at`, which `paint` would draw there; `false`: it has to.
    pub(crate) fn set_down(
        &mut self,
        cv: &mut Canvas,
        at: (f32, f32),
        r: f32,
        (fill, alpha, deco): (&str, (f32, f32), &Deco),
        paint: &dyn Fn(&mut Canvas, (f32, f32)),
    ) -> bool {
        // (what an identity adds may depend on the place: a pattern, an image)
        if !self.many || deco.worn.is_some() || !(at.0.is_finite() && at.1.is_finite() && r.is_finite()) {
            return false;
        }
        let same = |l: &Look| l.r == r && l.alpha == alpha && l.fill == fill && l.deco == *deco;
        let look = match self.looks.iter().position(same) {
            Some(i) => i,
            None if self.looks.len() >= MAX_LOOKS => return false,
            None => {
                self.looks.push(Look {
                    r,
                    fill: fill.to_string(),
                    alpha,
                    deco: deco.clone(),
                    painted: HashMap::new(),
                });
                self.looks.len() - 1
            }
        };
        let Some(look) = self.looks.get_mut(look) else {
            return false;
        };
        let scale = cv.scale;
        // the dot, its edge and its shadow, and a pixel around them
        let half = ((r.max(0.0) + deco.sw as f32 + 2.0 * deco.shadow as f32) * scale).ceil() + 1.0;
        if half * 2.0 > MAX_SIDE {
            return false;
        }
        let (x, y) = cv.on_device(at);
        let steps = PLACES as f32;
        let (ix, iy) = ((x * steps).round() as i32, (y * steps).round() as i32);
        let place = (ix.rem_euclid(PLACES), iy.rem_euclid(PLACES));
        let one = look.painted.entry(place).or_insert_with(|| {
            let mut c = Canvas::new((2.0 * half + 1.0) / scale, (2.0 * half + 1.0) / scale, scale)?;
            let to = |p: i32| (half + p as f32 / steps) / scale;
            paint(&mut c, (to(place.0), to(place.1)));
            Some(c.pm)
        });
        let Some(one) = one else {
            return false;
        };
        let corner = |i: i32| i.div_euclid(PLACES).saturating_sub(half as i32);
        lay(&mut cv.pm, one, corner(ix), corner(iy));
        true
    }
}

/// Lays `one` over `on` with its corner at (`x`, `y`), as tiny-skia lays a colour over another.
fn lay(on: &mut Pixmap, one: &Pixmap, x: i32, y: i32) {
    let (w, h) = (one.width() as usize, one.height() as usize);
    let (across, down) = (on.width() as usize, on.height() as usize);
    let from = |v: i32| usize::try_from(v.saturating_neg()).unwrap_or(0);
    let at = |v: i32| usize::try_from(v).unwrap_or(0);
    let (left, to) = (from(x), at(x));
    let cols = w.saturating_sub(left).min(across.saturating_sub(to));
    if cols == 0 {
        return;
    }
    let rows = one.data().chunks_exact(w * 4).take(h).skip(from(y));
    let below = on.data_mut().chunks_exact_mut(across * 4).take(down).skip(at(y));
    for (s, d) in rows.zip(below) {
        let s = s.get(left * 4..(left + cols) * 4).unwrap_or_default();
        let d = d.get_mut(to * 4..(to + cols) * 4).unwrap_or_default();
        for (s, d) in s.as_chunks::<4>().0.iter().zip(d.as_chunks_mut::<4>().0) {
            let clear = 255 - u32::from(s[3]);
            if clear == 255 {
                continue;
            }
            for (s, d) in s.iter().zip(d) {
                *d = (u32::from(*s) + ((u32::from(*d) * clear + 255) >> 8)).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn deco() -> Deco {
        Deco {
            stroke: "#FFFFFF".into(),
            sw: 1.0,
            ..Deco::default()
        }
    }

    fn circles(n: usize) -> Vec<Prim> {
        let at = |i: usize, k: usize| ((i * k) % 9_973) as f64;
        (0..n)
            .map(|i| Prim::Circle {
                cx: at(i, 7_919) * 0.03 - 5.0,
                cy: at(i, 104_729) * 0.02 - 5.0,
                r: 3.5,
                fill: ["#118DFF", "#E66C37"][i % 2].into(),
                opacity: 0.8,
                deco: deco(),
            })
            .collect()
    }

    /// Thousands of dots are set down from the few that were painted, and none is drawn from a stock of few.
    #[test]
    fn thousands_of_dots_are_painted_from_a_few() {
        let work = |n: usize| {
            let mut cv = Canvas::new(300.0, 200.0, 1.0).unwrap();
            let prims = circles(n);
            let mut dots = Dots::of(&cv, &prims);
            let painted = Cell::new(0);
            let one = |cv: &mut Canvas, at: (f32, f32)| {
                painted.set(painted.get() + 1);
                cv.circle(at.0, at.1, 3.5, None, None);
            };
            for p in &prims {
                if let Prim::Circle {
                    cx,
                    cy,
                    r,
                    fill,
                    deco,
                    ..
                } = p
                {
                    let at = (*cx as f32, *cy as f32);
                    if !dots.set_down(&mut cv, at, *r as f32, (fill, (0.8, 1.0), deco), &one) {
                        one(&mut cv, at);
                    }
                }
            }
            painted.get()
        };
        assert_eq!(work(200), 200);
        assert!(work(8_000) < 200, "{}", work(8_000));
    }

    /// The picture is the one the dots drawn one by one make, but for a shade at their edges, on a turned canvas too
    /// and past its sides.
    #[test]
    fn dots_set_down_look_as_dots_drawn() {
        for (scale, turned) in [(1.0, false), (1.5, true), (2.0, false)] {
            let draw = |many: bool| {
                let mut cv = Canvas::new(280.0, 180.0, scale).unwrap();
                cv.set_mirrored(turned);
                let prims = circles(5_000);
                let mut dots = Dots::of(&cv, &prims);
                dots.many &= many;
                for p in &prims {
                    let Prim::Circle {
                        cx,
                        cy,
                        r,
                        fill,
                        deco,
                        ..
                    } = p
                    else {
                        continue;
                    };
                    let (at, r) = ((*cx as f32, *cy as f32), *r as f32);
                    let one = |cv: &mut Canvas, at: (f32, f32)| {
                        crate::spec::dot(cv, at, r, fill, (0.8, 1.0), deco, None);
                    };
                    if !dots.set_down(&mut cv, at, r, (fill, (0.8, 1.0), deco), &one) {
                        one(&mut cv, at);
                    }
                }
                cv.pm
            };
            let (a, b) = (draw(true), draw(false));
            let far = |a: &u8, b: &u8| u64::from(a.abs_diff(*b));
            let apart: u64 = a.data().iter().zip(b.data()).map(|(a, b)| far(a, b)).sum();
            let ink: u64 = b.data().iter().map(|b| u64::from(*b)).sum();
            assert!(apart > 0 && apart * 50 < ink, "scale {scale}: {apart} of {ink}");
        }
    }
}

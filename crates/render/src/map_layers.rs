//! What Power BI's maps draw of many points in place of a bubble each (docs/formats/maps.md, "Heat map and
//! clusters"): a heat map, whose colour goes by how many points are around a place, and clusters, one bubble with
//! their number for those close to one another. The settings are the visuals' own; the size of a kernel and how
//! points are gathered are BIcraft's.
//!
//! Role: render map-visual

use serde_json::Value;
use tiny_skia::Pixmap;

use crate::canvas::{Anchor, Canvas, Rgb};
use crate::charts::{tw, tx};
use crate::data::{Ctx, clampf, fin, get, opacity_of};

/// The radius of a point in the heat map when no setting says it, in pixels.
const RADIUS: f32 = 20.0;
/// The widest one.
const MAX_RADIUS: f32 = 300.0;
/// How many cells of the picture a radius spans at most: the picture is smooth, so a wide one is made coarser.
const CELLS: f32 = 12.0;
/// The Earth's radius in metres (WGS 84's equatorial one).
const EARTH: f64 = 6_378_137.0;
/// The bubbles closer than this to the first of a cluster join it, in pixels.
const NEAR: f32 = 50.0;

/// The heat map a map's settings ask for.
pub(crate) struct Heat {
    /// The colours from the least to the most.
    colors: [Rgb; 3],
    opacity: f32,
    radius: f32,
    meters: bool,
    /// A point weighs as much as its size.
    pub by_size: bool,
}

impl Heat {
    /// `v`: the visual's `map_heat`; `None`: no heat map.
    pub fn of(v: &Value, ctx: &Ctx<'_>, one: Rgb) -> Option<Heat> {
        if get(v, "show") != &Value::Bool(true) {
            return None;
        }
        let color = |k: &str, or: Rgb| Rgb::from_value(get(v, k)).unwrap_or(or);
        Some(Heat {
            colors: [
                color("color0", one.mix(ctx.bg, 0.5)),
                color("color50", one),
                color("color100", one.mix(ctx.fg, 0.5)),
            ],
            opacity: opacity_of(get(v, "transparency")),
            radius: fin(get(v, "radius")).map_or(RADIUS, |r| r as f32),
            meters: get(v, "unit")
                .as_str()
                .is_some_and(|u| u.eq_ignore_ascii_case("meters")),
            by_size: get(v, "by_size") == &Value::Bool(true),
        })
    }

    /// The radius in pixels; `scale`: the pixels of one unit of the projection, at latitude `lat` in radians.
    fn pixels(&self, scale: f64, lat: f64) -> f32 {
        let r = match self.meters {
            true => (f64::from(self.radius) * scale / (EARTH * lat.cos().max(0.05))) as f32,
            false => self.radius,
        };
        if r.is_finite() {
            r.clamp(2.0, MAX_RADIUS)
        } else {
            RADIUS
        }
    }

    /// The colour of a place `t` of the way from nothing to the most, and how opaque it is.
    fn at(&self, t: f32) -> (Rgb, f32) {
        let [a, b, c] = self.colors;
        let color = match t < 0.5 {
            true => a.mix(b, t * 2.0),
            false => b.mix(c, t * 2.0 - 1.0),
        };
        // (it fades out at its edges)
        (color, (t * 4.0).min(1.0) * self.opacity)
    }

    /// Draws `points` (their place and their weight) over the `w` by `h` of a map.
    pub fn draw(
        &self,
        cv: &mut Canvas,
        points: &[(f32, f32, f32)],
        (w, h): (f32, f32),
        (scale, lat): (f64, f64),
    ) {
        let r = self.pixels(scale, lat);
        let cell = (r / CELLS).max(2.0);
        let (nx, ny) = (
            (w / cell).ceil().max(1.0) as usize,
            (h / cell).ceil().max(1.0) as usize,
        );
        let Some(all) = nx.checked_mul(ny).filter(|n| *n <= 4_000_000) else {
            return;
        };
        let mut heat = vec![0.0f32; all];
        for (x, y, weight) in points {
            let (cx, cy, reach) = (x / cell, y / cell, r / cell);
            let span = |c: f32, n: usize| {
                let lo = (c - reach).floor().max(0.0) as usize;
                let hi = ((c + reach).ceil().max(0.0) as usize).min(n);
                lo..hi
            };
            for j in span(cy, ny) {
                for i in span(cx, nx) {
                    let (dx, dy) = (i as f32 + 0.5 - cx, j as f32 + 0.5 - cy);
                    let d = (dx * dx + dy * dy) / (reach * reach);
                    if d < 1.0
                        && let Some(p) = heat.get_mut(j * nx + i)
                    {
                        *p += weight * (1.0 - d) * (1.0 - d);
                    }
                }
            }
        }
        let most = heat.iter().copied().fold(0.0f32, f32::max);
        if most <= 0.0 || !most.is_finite() {
            return;
        }
        let (Ok(pw), Ok(ph)) = (u32::try_from(nx), u32::try_from(ny)) else {
            return;
        };
        let Some(mut img) = Pixmap::new(pw, ph) else {
            return;
        };
        for (p, v) in img.pixels_mut().iter_mut().zip(&heat) {
            let (c, a) = self.at(v / most);
            *p = tiny_skia::ColorU8::from_rgba(c.0, c.1, c.2, (a * 255.0).round() as u8).premultiply();
        }
        cv.image(&img, 0.0, 0.0, nx as f32 * cell, ny as f32 * cell, 1.0);
    }
}

/// The clusters a map's settings ask for.
pub(crate) struct Clusters {
    color: Rgb,
    ink: Rgb,
    px: f32,
    radius: f32,
    opacity: f32,
}

/// Points close to one another: their middle, and which they are.
pub(crate) struct Cluster {
    pub x: f32,
    pub y: f32,
    pub of: Vec<usize>,
}

impl Clusters {
    /// `v`: the visual's `map_clusters`; `None`: each point its bubble.
    pub fn of(v: &Value, ctx: &Ctx<'_>, one: Rgb) -> Option<Clusters> {
        if get(v, "show") != &Value::Bool(true) {
            return None;
        }
        let color = Rgb::from_value(get(v, "color")).unwrap_or(one);
        // the one that reads best on it
        let black = Rgb(0, 0, 0);
        let ink = if color.contrast(Rgb::WHITE) >= color.contrast(black) {
            Rgb::WHITE
        } else {
            black
        };
        let px = fin(get(v, "font_size")).map_or(ctx.chart_px, |s| s as f32 * crate::data::PT);
        Some(Clusters {
            color,
            ink: Rgb::from_value(get(v, "text_color")).unwrap_or(ink),
            px: clampf(px, 6.0, 60.0),
            radius: clampf(fin(get(v, "radius")).map_or(16.0, |r| r as f32), 4.0, 80.0),
            opacity: opacity_of(get(v, "transparency")),
        })
    }

    /// The points `at` gathered: each joins the nearest cluster begun near it, else begins one.
    pub fn gather(&self, at: &[(f32, f32)]) -> Vec<Cluster> {
        let near = NEAR.max(self.radius * 2.0);
        // (the clusters begun in each square of that side: only those around a point can be near it)
        let mut squares: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
        let mut out: Vec<(f32, f32, Cluster)> = Vec::new();
        for (i, (x, y)) in at.iter().enumerate() {
            let sq = ((x / near).floor() as i64, (y / near).floor() as i64);
            let mut best: Option<(f32, usize)> = None;
            for (dx, dy) in (-1..=1).flat_map(|a| (-1..=1).map(move |b| (a, b))) {
                let key = (sq.0.saturating_add(dx), sq.1.saturating_add(dy));
                for k in squares.get(&key).into_iter().flatten() {
                    let Some((cx, cy, _)) = out.get(*k) else { continue };
                    let d = (cx - x).hypot(cy - y);
                    if d <= near && best.is_none_or(|b| d < b.0) {
                        best = Some((d, *k));
                    }
                }
            }
            match best.and_then(|(_, k)| out.get_mut(k)) {
                Some((_, _, c)) => c.of.push(i),
                None => {
                    squares.entry(sq).or_default().push(out.len());
                    let c = Cluster {
                        x: 0.0,
                        y: 0.0,
                        of: vec![i],
                    };
                    out.push((*x, *y, c));
                }
            }
        }
        out.into_iter()
            .map(|(_, _, mut c)| {
                let n = c.of.len().max(1) as f32;
                let sum =
                    c.of.iter()
                        .filter_map(|i| at.get(*i))
                        .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
                (c.x, c.y) = (sum.0 / n, sum.1 / n);
                c
            })
            .collect()
    }

    /// Draws a cluster with its number, and returns its radius.
    pub fn draw(&self, cv: &mut Canvas, ctx: &Ctx<'_>, c: &Cluster, ring: Rgb) -> f32 {
        let text = ctx.loc.number(c.of.len() as f64, 0, 0, true);
        let r = self.radius.max(tw(ctx, &text, self.px) / 2.0 + 4.0);
        cv.circle(c.x, c.y, r, Some((self.color, self.opacity)), Some((ring, 1.0)));
        tx(cv, ctx, c.x, c.y, &text, self.px, self.ink, Anchor::Middle);
        r
    }
}

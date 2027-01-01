//! The density of BIcraft Map (docs/formats/chart-pack.md "Map"): a grid of hexagons of one size on
//! the page for the tiles, the dots and what the pointer finds, the smooth field of the halo with the
//! outlines of its levels, and the scales of colour the three share. Each value goes to one cell, so the
//! cells' sum is the data's. The Rust twin of `crates/engine/src/chart_pack/map_density.ts`.
//!
//! Role: render map-visual

use std::collections::{HashMap, HashSet};

use super::map_data::Pt;
use crate::look::{Look, mix};

/// How the density is drawn (`densityLook`), the first the default.
pub const LOOKS: &[&str] = &["tiles", "dots", "halo"];
/// The scales of colour (`densityRamp`), the first the default.
pub const RAMPS: &[&str] = &["theme", "two", "warm", "safe", "custom"];
/// Most steps of a scale; fewer than two: none, a continuous one.
pub const MOST_STEPS: f64 = 9.0;
/// How many cells away a place at sea still goes to the land's nearest tile.
pub(super) const COAST: i64 = 3;
/// How much of its cell a tile takes: the rest is the gap.
pub(super) const TILE: f64 = 0.88;
/// Most cells in sight: smaller ones are not told apart, and thousands more take time to draw.
const MOST_CELLS: f64 = 20_000.0;
/// Most points of the halo's grid.
const MOST_NODES: f64 = 250_000.0;
/// An island smaller than this on the page does not show the halo it cuts.
const SEEN: f64 = 8.0;
/// The bands of a continuous halo, and where the lowest begins, as a part of the greatest.
const BANDS: usize = 56;
const LOWEST: f64 = 0.06;
/// The bands under it, down to the smallest point alone, and how much of its colour the lowest has.
const EDGE: usize = 6;
const PALEST: f64 = 0.16;
/// How fast a continuous halo comes out of the land's colour.
const RISE: f64 = 3.2;
pub(super) const SQRT3: f64 = 1.732_050_807_568_877_2;

/// The size of a cell unless it is set, in a `w`×`h` visual.
pub(super) fn cell_size(look: &str, w: f64, h: f64) -> f64 {
    let short = w.min(h);
    if look == "tiles" {
        (short / 85.0).clamp(3.0, 9.0)
    } else {
        (short / 58.0).clamp(4.0, 14.0)
    }
}

/// The least size of a cell in a `w`×`h` visual.
pub(super) fn least_size(w: f64, h: f64) -> f64 {
    (w * h / (1.5 * SQRT3 * MOST_CELLS)).sqrt()
}

/// How far the halo of a point goes unless it is set, in pixels.
pub(super) fn reach_of(w: f64, h: f64) -> f64 {
    (w.min(h) / 17.0).clamp(10.0, 60.0)
}

/// The corners of a hexagon of radius `r` around `p`.
pub(super) fn corners(p: Pt, r: f64) -> Vec<Pt> {
    [
        (0.0, -1.0),
        (0.5, -0.5),
        (0.5, 0.5),
        (0.0, 1.0),
        (-0.5, 0.5),
        (-0.5, -0.5),
    ]
    .iter()
    .map(|(x, y)| (p.0 + x * SQRT3 * r, p.1 + y * r))
    .collect()
}

/// The radius of a dot of `part` of the greatest value in a cell of radius `r`: its area is the value,
/// and two dots side by side keep a gap.
pub(super) fn dot(r: f64, part: f64) -> f64 {
    ((SQRT3 / 2.0 * r - 0.6) * part.sqrt()).max(1.1)
}

/// Whether an outline of `shapes`, one that is large enough to be seen, has a corner within `far` of `p`.
pub(super) fn beside(shapes: &[Vec<Pt>], p: Pt, far: f64) -> bool {
    let near = |q: &Pt| (q.0 - p.0) * (q.0 - p.0) + (q.1 - p.1) * (q.1 - p.1) <= far * far;
    let large = |ring: &[Pt]| {
        let first = ring.first().copied().unwrap_or(p);
        ring.iter()
            .any(|q| (q.0 - first.0).abs().max((q.1 - first.1).abs()) >= SEEN)
    };
    shapes.iter().any(|r| r.iter().any(near) && large(r))
}

/// The hexagon of the point (`x`, `y`), in hexagons of radius `r`: its column and its row.
fn hexagon(x: f64, y: f64, r: f64) -> (i64, i64) {
    let q = (SQRT3 / 3.0 * x - y / 3.0) / r;
    let t = 2.0 / 3.0 * y / r;
    let round = |v: f64| (v + 0.5).floor();
    let (mut a, mut b) = (round(q), round(t));
    let c = round(-q - t);
    let (da, db, dc) = ((a - q).abs(), (b - t).abs(), (c + q + t).abs());
    if da > db && da > dc {
        a = -b - c;
    } else if db > dc {
        b = -a - c;
    }
    (a as i64, b as i64)
}

/// The hexagons of radius `r` in `area` (x0, y0, x1, y1) and around it, one of them centred on `origin`.
pub(super) struct Grid {
    r: f64,
    wide: f64,
    origin: Pt,
    area: [f64; 4],
    /// How far past the area they go.
    more: f64,
    /// Where the rows begin, the first row, and how many rows and columns.
    left: f64,
    top: i64,
    rows: usize,
    cols: usize,
}

impl Grid {
    pub(super) fn new(r: f64, origin: Pt, area: [f64; 4], more: f64) -> Grid {
        let wide = SQRT3 * r;
        let more = ((COAST + 2) as f64 * wide).max(more);
        let top = ((area[1] - more - origin.1) / (1.5 * r)).ceil();
        let foot = ((area[3] + more - origin.1) / (1.5 * r)).floor();
        Grid {
            r,
            wide,
            origin,
            area,
            more,
            left: area[0] - more,
            top: top as i64,
            rows: (foot - top + 1.0).clamp(0.0, 4000.0) as usize,
            cols: ((area[2] - area[0] + 2.0 * more) / wide)
                .floor()
                .clamp(0.0, 4000.0) as usize
                + 2,
        }
    }

    /// How far past the area the cells go.
    pub(super) fn more(&self) -> f64 {
        self.more
    }

    /// The first column of row `b`.
    fn first(&self, b: i64) -> i64 {
        ((self.left - self.origin.0) / self.wide - b as f64 / 2.0).ceil() as i64
    }

    fn index(&self, a: i64, b: i64) -> Option<usize> {
        let row = usize::try_from(b - self.top).ok().filter(|r| *r < self.rows)?;
        let col = usize::try_from(a - self.first(b))
            .ok()
            .filter(|c| *c < self.cols)?;
        Some(row * self.cols + col)
    }

    fn key(&self, i: usize) -> (i64, i64) {
        let b = self.top + (i / self.cols) as i64;
        (self.first(b) + (i % self.cols) as i64, b)
    }

    /// The centre of cell `i`.
    pub(super) fn at(&self, i: usize) -> Pt {
        let (a, b) = self.key(i);
        (
            self.origin.0 + self.wide * (a as f64 + b as f64 / 2.0),
            self.origin.1 + 1.5 * self.r * b as f64,
        )
    }

    /// The cell `p` is in.
    pub(super) fn of(&self, p: Pt) -> Option<usize> {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        let (a, b) = hexagon(p.0 - self.origin.0, p.1 - self.origin.1, self.r);
        self.index(a, b)
    }

    /// Whether some of cell `i` is in sight.
    pub(super) fn seen(&self, i: usize) -> bool {
        let (p, [x0, y0, x1, y1]) = (self.at(i), self.area);
        let half = self.wide / 2.0;
        p.0 + half > x0 && p.0 - half < x1 && p.1 + self.r > y0 && p.1 - self.r < y1
    }

    /// The cells the lands take: those two of whose five points (the centre, and half a radius on each
    /// side) are in them; and the countries one of whose lands takes a cell alone.
    pub(super) fn lands(&self, shapes: &[(usize, Vec<Pt>)]) -> (Vec<bool>, HashSet<usize>) {
        let mut points = vec![0u8; self.rows * self.cols];
        // (the points one shape alone takes)
        let mut own: HashMap<usize, u8> = HashMap::new();
        let mut shown: HashSet<usize> = HashSet::new();
        let half = 0.5 * self.r;
        let (low, high) = (3 * self.top - 1, 3 * (self.top + self.rows as i64 - 1) + 1);
        for (nation, ring) in shapes {
            own.clear();
            // where the outline crosses each line of points
            let mut on: Vec<(i64, f64)> = Vec::new();
            for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                let (from, to) = if p.1 < q.1 { (p, q) } else { (q, p) };
                let m = |y: f64| ((y - self.origin.1) / half).ceil() as i64;
                for m in m(from.1).max(low)..m(to.1).min(high + 1) {
                    let y = self.origin.1 + half * m as f64;
                    on.push((m, from.0 + (to.0 - from.0) * ((y - from.1) / (to.1 - from.1))));
                }
            }
            on.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
            for [(m, x0), (_, x1)] in on.as_chunks::<2>().0 {
                let b = (m + 1).div_euclid(3);
                let beside: &[(f64, u8)] = match m - 3 * b {
                    0 => &[(-half, 1), (0.0, 2), (half, 4)],
                    1 => &[(0.0, 8)],
                    _ => &[(0.0, 16)],
                };
                for (by, bit) in beside {
                    let col = |x: f64| (x - by - self.origin.0) / self.wide - b as f64 / 2.0;
                    let first = self.first(b);
                    let from = (col(*x0).ceil() as i64).max(first);
                    let to = (col(*x1).floor() as i64).min(first + self.cols as i64 - 1);
                    for i in (from..=to).filter_map(|a| self.index(a, b)) {
                        if let Some(p) = points.get_mut(i) {
                            *p |= bit;
                        }
                        *own.entry(i).or_insert(0) |= bit;
                    }
                }
            }
            if own.values().any(|p| p.count_ones() >= 2) {
                shown.insert(*nation);
            }
        }
        (points.iter().map(|p| p.count_ones() >= 2).collect(), shown)
    }

    /// The nearest cell to `p`, `far` cells away at most, that `ok` takes.
    fn nearest(&self, p: Pt, far: i64, ok: &mut dyn FnMut(usize) -> bool) -> Option<usize> {
        let (a, b) = self.key(self.of(p)?);
        let mut best: Option<(f64, usize)> = None;
        for db in -far..=far {
            for da in (-far).max(-far - db)..=far.min(far - db) {
                let Some(i) = self.index(a + da, b + db) else {
                    continue;
                };
                let c = self.at(i);
                let d = (c.0 - p.0) * (c.0 - p.0) + (c.1 - p.1) * (c.1 - p.1);
                if best.is_none_or(|b| d < b.0) && ok(i) {
                    best = Some((d, i));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Whether cell `i` is more than two cells from the nearest of `land`.
    pub(super) fn away(&self, i: usize, land: &[bool]) -> bool {
        self.nearest(self.at(i), 2, &mut |i| land.get(i) == Some(&true))
            .is_none()
    }

    /// The cells the `points` go to, in the order they come, each with its points: a point goes to its
    /// own cell when it is `land` (or when no land is given), else to the nearest one that is, else it
    /// keeps its own. None goes to a cell whose centre is out of the world (`open`).
    pub(super) fn cells(
        &self,
        points: &[Pt],
        land: Option<&[bool]>,
        open: &dyn Fn(Pt) -> bool,
    ) -> Vec<(usize, Vec<usize>)> {
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut place: HashMap<usize, usize> = HashMap::new();
        for (n, p) in points.iter().enumerate() {
            let Some(own) = self.of(*p) else { continue };
            let mut good = |i: usize| land.is_none_or(|l| l.get(i) == Some(&true)) && open(self.at(i));
            let to = if good(own) {
                own
            } else if let Some(i) = self.nearest(*p, COAST, &mut good) {
                i
            } else {
                self.nearest(*p, COAST, &mut |i| open(self.at(i))).unwrap_or(own)
            };
            let at = *place.entry(to).or_insert_with(|| {
                out.push((to, Vec::new()));
                out.len() - 1
            });
            if let Some(c) = out.get_mut(at) {
                c.1.push(n);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// The halo
// ---------------------------------------------------------------------------------------------

/// The density of points spread around them: its value at the nodes of a square grid.
pub(super) struct Field {
    /// The step of the grid, its first node and its columns.
    step: f64,
    from: Pt,
    w: usize,
    d: Vec<f64>,
    /// The greatest value, and that of the smallest point (above 0) alone, in its middle.
    pub(super) most: f64,
    pub(super) least: f64,
}

/// `d` averaged over `2 * rad + 1` nodes along its lines, `n` nodes each `by` apart, the lines `next`
/// apart.
fn smooth(
    d: &mut [f64],
    line: &mut Vec<f64>,
    rad: usize,
    (n, by): (usize, usize),
    (lines, next): (usize, usize),
) {
    let size = (2 * rad + 1) as f64;
    for l in 0..lines {
        line.clear();
        line.extend((0..n).map(|i| d.get(l * next + i * by).copied().unwrap_or(0.0)));
        let v = |i: usize| line.get(i).copied().unwrap_or(0.0);
        let mut sum: f64 = (0..rad).map(v).sum();
        for i in 0..n {
            sum += v(i + rad);
            if let Some(o) = d.get_mut(l * next + i * by) {
                *o = sum / size;
            }
            if i >= rad {
                sum -= v(i - rad);
            }
        }
    }
}

impl Field {
    /// The field of `points`, each with its value, in `area`, a point's reach being `reach` pixels; it
    /// goes with `origin`, and its values are those of `cell` square pixels.
    pub(super) fn new(points: &[(Pt, f64)], area: [f64; 4], origin: Pt, reach: f64, cell: f64) -> Field {
        let (wide, high) = (area[2] - area[0] + 2.0 * reach, area[3] - area[1] + 2.0 * reach);
        let step = (reach / 12.0)
            .clamp(1.5, 5.0)
            .max((wide.max(1.0) * high.max(1.0) / MOST_NODES).sqrt());
        let rad = (reach / 3.0 / step + 0.5).floor().max(1.0);
        let more = (3.0 * rad + 2.0) * step;
        let start = |a: f64, o: f64| o + ((a - more - o) / step).floor() * step;
        let from = (start(area[0], origin.0), start(area[1], origin.1));
        let size = |a: f64, b: f64| ((b + more - a) / step).ceil().clamp(4.0, 4000.0) as usize + 1;
        let (w, h) = (size(from.0, area[2]), size(from.1, area[3]));
        let mut d = vec![0.0; w * h];
        for (p, v) in points {
            let (x, y) = ((p.0 - from.0) / step, (p.1 - from.1) / step);
            if !(x >= 0.0 && y >= 0.0 && x < (w - 1) as f64 && y < (h - 1) as f64) {
                continue;
            }
            let (i, j) = (x.floor(), y.floor());
            let (s, t) = (x - i, y - j);
            let n = j as usize * w + i as usize;
            for (n, part) in [
                (n, (1.0 - s) * (1.0 - t)),
                (n + 1, s * (1.0 - t)),
                (n + w, (1.0 - s) * t),
                (n + w + 1, s * t),
            ] {
                if let Some(d) = d.get_mut(n) {
                    *d += v * part * cell / (step * step);
                }
            }
        }
        let mut line = Vec::new();
        for _ in 0..3 {
            smooth(&mut d, &mut line, rad as usize, (w, 1), (h, w));
            smooth(&mut d, &mut line, rad as usize, (h, w), (w, 1));
        }
        // (every outline closes inside the grid, whose edge is out of sight)
        let mut most = 0.0f64;
        for (n, v) in d.iter_mut().enumerate() {
            let (i, j) = (n % w, n / w);
            if i == 0 || j == 0 || i + 1 == w || j + 1 == h {
                *v = 0.0;
            }
            most = most.max(*v);
        }
        // (the middle of what three averages over `n` nodes make of one)
        let n = 2.0 * rad + 1.0;
        let middle = (3.0 * n * n + 1.0) / (4.0 * n * n * n);
        let least = points.iter().map(|p| p.1).filter(|v| *v > 0.0);
        let least = least.fold(f64::INFINITY, f64::min) * middle * middle * cell / (step * step);
        Field {
            step,
            from,
            w,
            d,
            most,
            least,
        }
    }

    /// For each of `levels` (above 0, from the least), the outlines of where the field is that or more;
    /// the holes are outlines too.
    pub(super) fn outlines(&self, levels: &[f64]) -> Vec<Vec<Vec<Pt>>> {
        const NONE: u32 = u32::MAX;
        let w = self.w;
        let v = |n: usize| self.d.get(n).copied().unwrap_or(0.0);
        // the squares of the grid each level crosses, by their first node
        let mut crossed: Vec<Vec<usize>> = vec![Vec::new(); levels.len()];
        for n in 0..self.d.len().saturating_sub(w) {
            if (n + 1) % w == 0 {
                continue;
            }
            let (a, b, c, d) = (v(n), v(n + 1), v(n + w + 1), v(n + w));
            let most = a.max(b).max(c).max(d);
            let first = levels.partition_point(|l| *l <= a.min(b).min(c).min(d));
            for (level, l) in levels.iter().zip(&mut crossed).skip(first) {
                if *level > most {
                    break;
                }
                l.push(n);
            }
        }
        // the edge an outline leaves each edge of the grid for: twice its first node, one more for the
        // edge down from it; following an outline empties it for the next level
        let mut next = vec![NONE; 2 * self.d.len()];
        let mut starts: Vec<usize> = Vec::new();
        let near = 1.2 * self.step * self.step;
        let mut all = Vec::with_capacity(levels.len());
        for (&level, squares) in levels.iter().zip(&crossed) {
            starts.clear();
            for &n in squares {
                let bit = |n: usize, b: u8| if v(n) >= level { b } else { 0 };
                let case = bit(n, 1) | bit(n + 1, 2) | bit(n + w + 1, 4) | bit(n + w, 8);
                let (t, l, r, b) = (2 * n, 2 * n + 1, 2 * n + 3, 2 * (n + w));
                let full = || v(n) + v(n + 1) + v(n + w) + v(n + w + 1) >= 4.0 * level;
                let (one, two) = match case {
                    1 => ((l, t), None),
                    2 => ((t, r), None),
                    3 => ((l, r), None),
                    4 => ((r, b), None),
                    5 if full() => ((r, t), Some((l, b))),
                    5 => ((l, t), Some((r, b))),
                    6 => ((t, b), None),
                    7 => ((l, b), None),
                    8 => ((b, l), None),
                    9 => ((b, t), None),
                    10 if full() => ((t, l), Some((b, r))),
                    10 => ((t, r), Some((b, l))),
                    11 => ((b, r), None),
                    12 => ((r, l), None),
                    13 => ((r, t), None),
                    14 => ((t, l), None),
                    _ => continue,
                };
                for (from, to) in [Some(one), two].into_iter().flatten() {
                    if let Some(n) = next.get_mut(from) {
                        *n = u32::try_from(to).unwrap_or(NONE);
                    }
                    starts.push(from);
                }
            }
            let mut out = Vec::new();
            for &s in &starts {
                let mut ring: Vec<Pt> = Vec::new();
                let mut e = s;
                while let Some(n) = next.get_mut(e).filter(|n| **n != NONE) {
                    let to = std::mem::replace(n, NONE);
                    let p = self.on(e, level);
                    if ring
                        .last()
                        .is_none_or(|l| (l.0 - p.0) * (l.0 - p.0) + (l.1 - p.1) * (l.1 - p.1) >= near)
                    {
                        ring.push(p);
                    }
                    e = to as usize;
                }
                if ring.len() > 2 {
                    out.push(ring);
                }
            }
            all.push(out);
        }
        all
    }

    /// Where the field is `level` on edge `e` of the grid.
    fn on(&self, e: usize, level: f64) -> Pt {
        let (n, down) = (e / 2, e % 2 == 1);
        let v = |n: usize| self.d.get(n).copied().unwrap_or(0.0);
        let (a, b) = (v(n), v(if down { n + self.w } else { n + 1 }));
        let t = if a == b { 0.5 } else { (level - a) / (b - a) };
        let (i, j) = ((n % self.w) as f64, (n / self.w) as f64);
        let (i, j) = if down { (i, j + t) } else { (i + t, j) };
        (self.from.0 + i * self.step, self.from.1 + j * self.step)
    }
}

// ---------------------------------------------------------------------------------------------
// The colours
// ---------------------------------------------------------------------------------------------

/// The colours of the options `densityLow`, `densityMiddle` and `densityHigh` ("" for one not set).
pub(super) type Own = [String; 3];

/// The colours of scale `name`, from the least to the greatest; `c` is the map's colour. On a dark
/// ground the greatest is the lightest.
fn stops(k: &Look, name: &str, c: &str, own: &Own) -> Vec<String> {
    let s = &k.surface;
    let far = if k.night { "#FFFFFF" } else { "#000000" };
    let theme = |c: &str| -> Vec<String> {
        // a colour that has nothing darker (on a dark ground, lighter) to go to is itself the greatest
        let ends = crate::canvas::Rgb::parse(c).is_some_and(|c| {
            if k.night {
                c.0.min(c.1).min(c.2) >= 176
            } else {
                c.0.max(c.1).max(c.2) < 80
            }
        });
        if ends {
            return [0.78, 0.6, 0.44, 0.28, 0.13, 0.0]
                .iter()
                .map(|t| mix(c, s, *t))
                .collect();
        }
        let [a, b, d] = if k.night {
            [0.6, 0.42, 0.22]
        } else {
            [0.74, 0.52, 0.28]
        };
        vec![
            mix(c, s, a),
            mix(c, s, b),
            mix(c, s, d),
            c.to_string(),
            mix(c, far, if k.night { 0.4 } else { 0.32 }),
            mix(c, far, if k.night { 0.75 } else { 0.55 }),
        ]
    };
    let list = |l: &[&str]| -> Vec<String> {
        let mut l: Vec<String> = l.iter().map(ToString::to_string).collect();
        if k.night {
            l.reverse();
        }
        l
    };
    match name {
        "two" => {
            let other = k.color(1);
            // (light where one turns into the other: two opposite colours mixed are a dull grey)
            let [a, b, m] = if k.night {
                [0.6, 0.3, 0.1]
            } else {
                [0.72, 0.4, 0.38]
            };
            vec![
                mix(&other, s, a),
                mix(&other, s, b),
                mix(&mix(&other, c, 0.6), s, m),
                mix(c, s, 0.1),
                mix(c, far, 0.4),
            ]
        }
        "warm" => list(&["#FFE08A", "#FDB652", "#F4803C", "#D9402E", "#A31D2B", "#65121F"]),
        "safe" => list(&["#F6E59A", "#C3D39A", "#7DB59F", "#3F8CA3", "#275C8C", "#1A2F5F"]),
        "custom" => {
            let ends = theme(c);
            let set = |i: usize, def: Option<&String>| own.get(i).filter(|c| !c.is_empty()).or(def).cloned();
            [set(0, ends.first()), set(1, None), set(2, ends.last())]
                .into_iter()
                .flatten()
                .collect()
        }
        _ => theme(c),
    }
}

/// `v` with two digits, for a value a legend tells.
fn plain(v: f64) -> f64 {
    let mut unit = 1.0;
    while v.abs() >= unit * 100.0 && unit < 1e300 {
        unit *= 10.0;
    }
    while v != 0.0 && v.abs() < unit * 10.0 && unit > 1e-300 {
        unit /= 10.0;
    }
    if unit < 1.0 {
        let over = (1.0 / unit + 0.5).floor();
        (v * over + 0.5).floor() / over
    } else {
        (v / unit + 0.5).floor() * unit
    }
}

/// A scale of colour: what the marks and the legend take their colours from.
pub(super) struct Scale {
    stops: Vec<String>,
    /// Where each step but the first begins; none: a continuous scale.
    pub(super) steps: Option<Vec<f64>>,
    /// The values in order, when a colour tells the rank of a value among them.
    ranks: Vec<f64>,
    most: f64,
}

/// What a scale is made from.
pub(super) struct Asked<'a> {
    pub(super) look: &'a str,
    pub(super) ramp: &'a str,
    pub(super) steps: f64,
    pub(super) color: &'a str,
    pub(super) own: Own,
}

impl Scale {
    /// The scale of `values`; of the halo, whose greatest is `most`.
    pub(super) fn new(k: &Look, a: &Asked<'_>, mut values: Vec<f64>, most: f64) -> Scale {
        values.sort_by(f64::total_cmp);
        let mut stops = stops(k, a.ramp, a.color, &a.own);
        if a.look == "dots" && a.ramp == "theme" {
            // (the palest is lost in a dot of two pixels)
            stops = stops.into_iter().skip(1).collect();
        }
        let n = a.steps.floor();
        let ranked = a.look == "tiles";
        let steps = (n >= 2.0).then(|| {
            let mut l: Vec<f64> = Vec::new();
            for i in 1..n as usize {
                let part = i as f64 / n;
                let v = if ranked {
                    let at = (values.len() as f64 * part).floor() as usize;
                    values.get(at).copied().unwrap_or(0.0)
                } else {
                    plain(most * part * part)
                };
                let least = if ranked {
                    values.first().copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                if v > least && l.last().is_none_or(|b| v > *b) {
                    l.push(v);
                }
            }
            l
        });
        Scale {
            stops,
            steps,
            ranks: if ranked { values } else { Vec::new() },
            most,
        }
    }

    /// The colour at `t`, from 0 to 1.
    pub(super) fn at(&self, t: f64) -> String {
        let t = t.clamp(0.0, 1.0) * (self.stops.len().max(1) - 1) as f64;
        let i = t.floor();
        let from = self.stops.get(i as usize).map_or("", String::as_str);
        let to = self.stops.get(i as usize + 1).map_or(from, String::as_str);
        mix(from, to, t - i)
    }

    /// The part of the greatest that `v` is: a dot's area.
    pub(super) fn part(&self, v: f64) -> f64 {
        if self.most > 0.0 {
            (v / self.most).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Where `v` is on the scale, from 0 to 1.
    pub(super) fn place(&self, v: f64) -> f64 {
        if let Some(l) = &self.steps {
            let step = l.iter().filter(|b| v >= **b).count();
            return if l.is_empty() {
                0.6
            } else {
                step as f64 / l.len() as f64
            };
        }
        if self.ranks.is_empty() {
            return self.part(v).sqrt();
        }
        let below = self.ranks.partition_point(|r| *r < v);
        if self.ranks.first() == self.ranks.last() {
            0.6
        } else {
            (below as f64 / (self.ranks.len() - 1) as f64).min(1.0)
        }
    }

    /// The greatest value.
    pub(super) fn greatest(&self) -> f64 {
        self.ranks.last().copied().unwrap_or(self.most)
    }

    pub(super) fn color(&self, v: f64) -> String {
        self.at(self.place(v))
    }

    /// What the legend tells of a continuous scale: values, and where they are on it.
    pub(super) fn told(&self, count: bool) -> Vec<(f64, f64)> {
        let parts = [0.0, 0.25, 0.5, 0.75, 1.0];
        let mut out: Vec<(f64, f64)> = Vec::new();
        for part in parts {
            let v = if self.ranks.is_empty() {
                plain(self.most * part * part)
            } else {
                let at = ((self.ranks.len() - 1) as f64 * part + 0.5).floor() as usize;
                self.ranks.get(at).copied().unwrap_or(0.0)
            };
            let v = if count { (v + 0.5).floor() } else { v };
            let nothing = self.ranks.is_empty() && v <= 0.0;
            if !nothing && out.last().is_none_or(|l| v > l.0) {
                out.push((v, self.place(v)));
            }
        }
        // (one value alone needs no scale)
        if out.len() < 2 { Vec::new() } else { out }
    }

    /// The halo's bands from the lowest: where each begins and its colour, over a land coloured `ground`.
    /// `least` is the value of the smallest point where it is.
    pub(super) fn bands(&self, ground: &str, least: f64) -> Vec<(f64, String)> {
        if let Some(l) = &self.steps {
            let first = l.first().map_or(self.most, |v| v / 4.0).min(least / 2.0);
            return std::iter::once(first)
                .chain(l.iter().copied())
                .enumerate()
                .map(|(i, v)| {
                    (
                        v,
                        self.at(if l.is_empty() {
                            0.6
                        } else {
                            i as f64 / l.len() as f64
                        }),
                    )
                })
                .collect();
        }
        // (the smallest point shows too, however small beside the greatest)
        let low = (LOWEST / 2.0).min(0.7 * self.part(least).sqrt()).max(1e-6);
        let edge = (0..EDGE).map(|i| {
            let u = i as f64 / EDGE as f64;
            (
                low + (LOWEST - low) * u * u,
                PALEST * (i + 1) as f64 / (EDGE + 1) as f64,
            )
        });
        let rest = (0..BANDS).map(|i| {
            // (closer where the halo comes out of the land, whose shade changes the fastest)
            let u = i as f64 / BANDS as f64;
            let t = LOWEST + (1.0 - LOWEST) * u * (0.4 + 0.6 * u);
            (t, ((t - LOWEST) * RISE + PALEST).min(1.0))
        });
        edge.chain(rest)
            .map(|(t, out)| (self.most * t * t, mix(ground, &self.at(t), out)))
            .collect()
    }
}

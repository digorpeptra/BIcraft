//! High contrast without colour (docs/formats/visual-look.md "High contrast"): what a mark of
//! BIcraft's visuals stands for, left on it by the layouts, and its drawing under the renderer's
//! high-contrast palette: hatchings by series, dashes by line, shapes by group, a ring for the
//! start of a pair, a square sized by its value. The TypeScript twin is
//! `crates/engine/src/visual_runtime/contrast.ts`.
//!
//! The renderer's own charts take the same hatchings, dashes and shapes by data colour: while a
//! [`MarkScope`] lives (one per visual) a chart names its data colours in its legend's order
//! ([`tell_apart`]), and the canvas draws what is painted in the n-th one with the n-th drawing,
//! the legend's swatch included.
//! Role: render visual colour

use std::cell::RefCell;

use serde_json::{Value, json};
use tiny_skia::{Path, PathBuilder, PathSegment};

use crate::canvas::{Canvas, Dash, Rgb, high_contrast_on};
use crate::spec::Prim;

/// What tells a mark from another without colour. Outside high contrast, and in the golden
/// form of a layout, it changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Ink {
    #[default]
    Plain,
    /// A fill by series (0 is plain).
    Hatch(usize),
    /// The same see-through, for areas that overlap.
    Veil(usize),
    /// A ring instead of a dot: the start of a pair.
    Hollow,
    /// The full mark behind its highlighted part: an outline; a path: the edge under a line, in the
    /// page's colour.
    Empty,
    /// A line by series.
    Dash(usize),
    /// A stretch of line `0` that a colour rule (`1`) paints: as the line, and thicker by the rule.
    Ruled(usize, usize),
    /// A point by series.
    Shape(usize),
    /// A value from 0 to 1 as the size of its mark in its cell.
    Size(f64),
    /// A value from 0 to 1 as the height of its stripe, from its foot.
    Rise(f64),
}

impl Ink {
    /// Its kind and number as the TypeScript's `inkOf` gives them (the engine's tests hold both
    /// drawers' marks equal); null for a plain mark.
    pub fn json(&self) -> Value {
        match self {
            Ink::Plain => Value::Null,
            Ink::Hatch(n) => json!({"kind": "hatch", "n": n}),
            Ink::Veil(n) => json!({"kind": "veil", "n": n}),
            Ink::Hollow => json!({"kind": "hollow", "n": 0}),
            Ink::Empty => json!({"kind": "empty", "n": 0}),
            Ink::Dash(n) => json!({"kind": "dash", "n": n}),
            Ink::Ruled(n, r) => json!({"kind": "ruled", "n": n, "rule": r}),
            Ink::Shape(n) => json!({"kind": "shape", "n": n}),
            Ink::Size(t) => json!({"kind": "size", "n": t}),
            Ink::Rise(t) => json!({"kind": "rise", "n": t}),
        }
    }
}

/// The dashes before they repeat.
const DASHES: [&[f32]; 6] = [
    &[],
    &[7.0, 3.0],
    &[2.0, 2.0],
    &[8.0, 2.0, 2.0, 2.0],
    &[3.0, 6.0],
    &[1.5, 5.0],
];
/// The least share of its cell a sized mark takes.
const LEAST: f64 = 0.3;
/// The least share of its height a stripe takes.
const STRIPE: f64 = 0.12;
/// Most lines of one hatching, and most dashes of one line.
const MAX_LINES: usize = 2_000;
/// Most dots of one hatching: a mark over a whole page keeps its dots.
const MAX_DOTS: usize = 40_000;

type Pt = (f64, f64);

/// The ink `c` draws with on the high-contrast page: its bright colour, white for a colour the
/// palette would turn into the page's black.
fn bright(c: Rgb) -> Rgb {
    if c.high_contrast() == Rgb(0, 0, 0) {
        Rgb(0, 0, 0)
    } else {
        c
    }
}

/// The page's black, as the palette maps it.
const PAGE: Rgb = Rgb::WHITE;

fn at(p: Pt) -> (f32, f32) {
    (p.0 as f32, p.1 as f32)
}

/// Segments as one path.
fn segments(list: &[(Pt, Pt)]) -> Option<Path> {
    let mut b = PathBuilder::new();
    for (p, q) in list {
        let ((x0, y0), (x1, y1)) = (at(*p), at(*q));
        b.move_to(x0, y0);
        b.line_to(x1, y1);
    }
    b.finish()
}

/// The lines `step` apart in the direction of `angle` (degrees) inside the polygons `rings`
/// (nonzero winding, as a path is filled: a ring the other way round is a hole), at places that do
/// not depend on them, so neighbours' lines meet; only those that cross the box `seen`.
fn lines_in(rings: &[Vec<Pt>], angle: f64, step: f64, seen: Option<[Pt; 4]>) -> Vec<(Pt, Pt)> {
    let (sin, cos) = angle.to_radians().sin_cos();
    // turned so that the lines are level
    let turn = |(x, y): &Pt| (x * cos + y * sin, y * cos - x * sin);
    let back = |(x, y): Pt| (x * cos - y * sin, x * sin + y * cos);
    let edges: Vec<(Pt, Pt)> = rings
        .iter()
        .flat_map(|r| r.iter().zip(r.iter().cycle().skip(1)))
        .map(|(a, b)| (turn(a), turn(b)))
        .collect();
    let span = |ys: &mut dyn Iterator<Item = f64>| {
        ys.fold((f64::INFINITY, f64::NEG_INFINITY), |m, y| {
            (m.0.min(y), m.1.max(y))
        })
    };
    let (mut lo, mut hi) = span(&mut edges.iter().map(|e| e.0.1));
    let mut out = Vec::new();
    if !(lo.is_finite() && hi.is_finite()) {
        return out;
    }
    if let Some(corners) = seen {
        let (from, to) = span(&mut corners.iter().map(|p| turn(p).1));
        (lo, hi) = (lo.max(from), hi.min(to));
    }
    let mut y = (lo / step).ceil() * step;
    for _ in 0..MAX_LINES {
        if y > hi {
            break;
        }
        let mut xs: Vec<(f64, i32)> = edges
            .iter()
            .filter(|(a, b)| (a.1 <= y) != (b.1 <= y))
            .map(|(a, b)| {
                let x = a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1);
                (x, if a.1 <= y { 1 } else { -1 })
            })
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut turns, mut from) = (0i32, 0.0);
        for (x, way) in xs {
            let was = turns;
            turns = turns.saturating_add(way);
            if was == 0 {
                from = x;
            } else if turns == 0 {
                out.push((back((from, y)), back((x, y))));
            }
        }
        y += step;
    }
    out
}

/// Hatching `n` over the polygons `rings`: diagonals one way and the other, level lines, upright
/// lines, crossed diagonals, dots, a grid; wider from the ninth on. `size` scales the whole of it.
fn hatch(cv: &mut Canvas, rings: &[Vec<Pt>], n: usize, c: Rgb, alpha: f32, size: f64) {
    let step = size * if (n / 8) % 2 == 1 { 10.0 } else { 6.0 };
    weave(cv, rings, n % 8, step, (1.5 * size, 1.4 * size), true, c, alpha);
}

/// Specks of the paper grain in a tile of 64 px (paint.ts `SPECKS`).
const SPECKS: u32 = 44;

/// The pattern `kind` every `step` pixels over the polygons `rings`, in lines and dots of these
/// `sizes` (a width, a radius), the lines' ends `round` or cut at the edge: those of [`hatch`],
/// bricks (8) and a paper's grain (9). High contrast and the identities (`crate::identity`) draw
/// with it.
#[allow(clippy::too_many_arguments)]
fn weave(
    cv: &mut Canvas,
    rings: &[Vec<Pt>],
    kind: usize,
    step: f64,
    (thick, dot): (f64, f64),
    round: bool,
    c: Rgb,
    alpha: f32,
) {
    let seen = Some(cv.corners());
    if kind == 8 {
        // the joints of a course stand half a brick from those of the next
        let mut lines = lines_in(rings, 0.0, step, seen);
        for (a, b) in lines_in(rings, 90.0, step, seen) {
            let (x, from, to) = (a.0, a.1.min(b.1), a.1.max(b.1));
            let odd = |n: f64| (n.rem_euclid(2.0) - 1.0).abs() < 0.5;
            let mut y = (from / step).floor();
            while y * step < to && lines.len() < MAX_DOTS {
                if odd(y) == odd((x / step).round()) {
                    lines.push(((x, from.max(y * step)), (x, to.min((y + 1.0) * step))));
                }
                y += 1.0;
            }
        }
        if let Some(p) = segments(&lines) {
            cv.stroke_plain(&p, c, alpha, thick as f32, None);
        }
        return;
    }
    if kind == 9 {
        let all = || rings.iter().flatten();
        let far = |f: fn(&Pt) -> f64| all().map(f).fold(0.0f64, f64::max).min(1e5);
        let (w, h) = (far(|p| p.0), far(|p| p.1));
        let mut b = PathBuilder::new();
        let mut left = MAX_DOTS;
        let mut ty = 0.0;
        while ty < h {
            let mut tx = 0.0;
            while tx < w {
                for i in 0..SPECKS {
                    let (x, y) = (
                        tx + f64::from((i * 37 + 11) % 64),
                        ty + f64::from((i * i * 7 + i * 23 + 5) % 64),
                    );
                    if x < w && y < h && left > 0 {
                        b.push_circle(x as f32, y as f32, 0.4 + (i % 4) as f32 * 0.12);
                        left -= 1;
                    }
                }
                tx += step;
            }
            ty += step;
        }
        if let Some(p) = b.finish() {
            cv.fill_plain(&p, c, alpha);
        }
        return;
    }
    let angles: &[f64] = match kind {
        1 => &[-45.0],
        2 => &[45.0],
        3 => &[0.0],
        4 => &[90.0],
        5 => &[-45.0, 45.0],
        7 => &[0.0, 90.0],
        _ => &[],
    };
    for a in angles {
        if let Some(p) = segments(&lines_in(rings, *a, step, seen)) {
            if round {
                cv.stroke_round(&p, c, alpha, thick as f32, None);
            } else {
                cv.stroke_plain(&p, c, alpha, thick as f32, None);
            }
        }
    }
    if kind == 6 {
        let mut b = PathBuilder::new();
        let mut left = MAX_DOTS;
        for (p, q) in lines_in(rings, 0.0, step, seen) {
            let mut x = (p.0 / step).ceil() * step;
            while x <= q.0 && left > 0 {
                b.push_circle(x as f32, p.1 as f32, dot as f32);
                x += step;
                left -= 1;
            }
        }
        if let Some(p) = b.finish() {
            cv.fill_plain(&p, c, alpha);
        }
    }
}

/// Fills `p` with an identity's pattern at opacity `alpha`: its paper, then its ink.
pub(crate) fn pattern(cv: &mut Canvas, p: &Path, t: &crate::identity::Pat, alpha: f32) {
    if let Some(back) = Rgb::parse(&t.back) {
        cv.fill_plain(p, back, alpha);
    }
    let Some(ink) = Rgb::parse(&t.ink) else { return };
    let thick = t.step * if t.n == 8 { 0.16 } else { 0.32 };
    let sizes = (thick, t.step * 0.22);
    weave(cv, &rings_of(p), t.n, t.step, sizes, false, ink, alpha);
}

/// A closed path through `ring`.
fn closed(ring: &[Pt]) -> Option<Path> {
    let mut b = PathBuilder::new();
    let mut points = ring.iter().map(|p| at(*p));
    let (x, y) = points.next()?;
    b.move_to(x, y);
    for (x, y) in points {
        b.line_to(x, y);
    }
    b.close();
    b.finish()
}

/// A shape's fill (`None`: see-through) and edge; `rings` its outline, and its hole's if it has one.
fn area(cv: &mut Canvas, rings: &[Vec<Pt>], fill: Option<Rgb>, edge: Rgb, width: f32, alpha: f32) {
    let all = rings.iter().map(|r| r.iter().map(|p| at(*p)).collect());
    let Some(p) = crate::canvas::rings_path(all) else {
        return;
    };
    if let Some(c) = fill {
        cv.fill_plain(&p, c, alpha);
    }
    cv.stroke_round(&p, edge, alpha, width, None);
}

/// A circle as a polygon.
fn round(cx: f64, cy: f64, r: f64) -> Vec<Pt> {
    (0..48)
        .map(|i| {
            let (s, c) = (std::f64::consts::TAU * f64::from(i) / 48.0).sin_cos();
            (cx + r * c, cy + r * s)
        })
        .collect()
}

/// A line cut into dashes of `pattern`, longer ones where the line would have more than
/// [`MAX_LINES`] of them: it always goes on to its last point.
fn dashed(points: &[Pt], pattern: &[f32]) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    let whole: f64 = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(p, q)| (q.0 - p.0).hypot(q.1 - p.1))
        .filter(|len| len.is_finite())
        .sum();
    let unit: f64 = pattern.iter().map(|x| f64::from(*x)).sum();
    let count = whole / unit.max(0.1) * pattern.len() as f64 / 2.0;
    let longer = (count / MAX_LINES as f64).max(1.0);
    // a corner of the line cuts a dash in two
    let most = points.len().saturating_add(MAX_LINES + 1);
    let mut parts = pattern.iter().map(|x| f64::from(*x) * longer).cycle();
    let (mut left, mut on) = (parts.next().unwrap_or(0.0), true);
    for (p, q) in points.iter().zip(points.iter().skip(1)) {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let len = (dx * dx + dy * dy).sqrt();
        let mut done = 0.0;
        while len.is_finite() && done < len && left > 0.0 && out.len() < most {
            let to = (done + left).min(len);
            let on_line = |d: f64| (p.0 + dx * d / len, p.1 + dy * d / len);
            if on {
                out.push((on_line(done), on_line(to)));
            }
            left -= to - done;
            done = to;
            if left <= 1e-9 {
                left = parts.next().unwrap_or(0.0);
                on = !on;
            }
        }
    }
    out
}

/// How much thicker the stretches of a line under its colour rule `rule` are (0: the first).
fn thicker(rule: usize) -> f64 {
    2.0 + 0.8 * rule.min(2) as f64
}

/// Draws series `n`'s line through `points`.
fn stroke_line(cv: &mut Canvas, points: &[Pt], n: usize, c: Rgb, width: f64, alpha: f32) {
    let wider = if (n / DASHES.len()) % 2 == 1 { 1.6 } else { 1.0 };
    let width = (width * wider) as f32;
    let none: Dash = None;
    match DASHES.get(n % DASHES.len()).filter(|d| !d.is_empty()) {
        None => {
            let pts: Vec<(f32, f32)> = points.iter().map(|p| at(*p)).collect();
            cv.polyline(&pts, c, alpha, width, none);
        }
        Some(pattern) => {
            for (p, q) in dashed(points, pattern) {
                let ((x0, y0), (x1, y1)) = (at(p), at(q));
                cv.line_a(x0, y0, x1, y1, c, alpha, width, none, false);
            }
        }
    }
}

/// Draws group `n`'s point.
fn point(cv: &mut Canvas, (cx, cy): Pt, r: f64, n: usize, c: Rgb, alpha: f32) {
    let kind = n % 8;
    let corners: &[Pt] = match kind {
        2 | 3 => &[(-0.9, -0.9), (0.9, -0.9), (0.9, 0.9), (-0.9, 0.9)],
        4 | 5 => &[(0.0, -1.2), (1.15, 0.85), (-1.15, 0.85)],
        6 | 7 => &[(0.0, -1.35), (1.1, 0.0), (0.0, 1.35), (-1.1, 0.0)],
        _ => &[],
    };
    let ring = if corners.is_empty() {
        round(cx, cy, r)
    } else {
        corners.iter().map(|(x, y)| (cx + x * r, cy + y * r)).collect()
    };
    let (fill, edge, width) = if kind.is_multiple_of(2) {
        (c, PAGE, 1.0)
    } else {
        (PAGE, c, 1.5)
    };
    area(cv, &[ring], Some(fill), edge, width, alpha);
}

/// Draws `p` with its ink at opacity `alpha` (its selection's); `false` when it has none or high
/// contrast is off: it is drawn as any other.
pub(crate) fn draw(cv: &mut Canvas, p: &Prim, alpha: f32) -> bool {
    if !high_contrast_on() {
        return false;
    }
    // its shape as a polygon, its centre, and half its size
    let (ring, (cx, cy), half, ink, color) = match p {
        Prim::Rect {
            x,
            y,
            w,
            h,
            fill,
            deco,
            ..
        } => {
            let r = deco.rx.min(w / 2.0).min(h / 2.0).max(0.0) * 0.4;
            let (x1, y1) = (x + w, y + h);
            let ring = if r > 0.0 {
                vec![
                    (x + r, *y),
                    (x1 - r, *y),
                    (x1, y + r),
                    (x1, y1 - r),
                    (x1 - r, y1),
                    (x + r, y1),
                    (*x, y1 - r),
                    (*x, y + r),
                ]
            } else {
                vec![(*x, *y), (x1, *y), (x1, y1), (*x, y1)]
            };
            (ring, (x + w / 2.0, y + h / 2.0), w.min(*h) / 2.0, deco.ink, fill)
        }
        Prim::Circle {
            cx,
            cy,
            r,
            fill,
            opacity,
            deco,
        } if *opacity > 0.0 || (deco.sw > 0.0 && !deco.stroke.is_empty()) => {
            (round(*cx, *cy, *r), (*cx, *cy), *r, deco.ink, fill)
        }
        Prim::Poly {
            points, fill, ink, ..
        } => {
            let n = points.len().max(1) as f64;
            let mid = points
                .iter()
                .fold((0.0, 0.0), |m, p| (m.0 + p.0 / n, m.1 + p.1 / n));
            (points.clone(), mid, 0.0, *ink, fill)
        }
        Prim::Path {
            points,
            stroke,
            width,
            ink: Ink::Dash(n),
        } => {
            let c = bright(Rgb::parse(stroke).unwrap_or(Rgb(0, 0, 0)));
            stroke_line(cv, points, *n, c, *width, alpha);
            return true;
        }
        Prim::Line {
            x1,
            y1,
            x2,
            y2,
            stroke,
            width,
            ink: Ink::Dash(n),
            ..
        } => {
            let c = bright(Rgb::parse(stroke).unwrap_or(Rgb(0, 0, 0)));
            stroke_line(cv, &[(*x1, *y1), (*x2, *y2)], *n, c, *width, alpha);
            return true;
        }
        Prim::Path {
            points,
            stroke,
            width,
            ink: Ink::Ruled(n, rule),
        } => {
            let c = bright(Rgb::parse(stroke).unwrap_or(Rgb(0, 0, 0)));
            stroke_line(cv, points, *n, c, width * thicker(*rule), alpha);
            return true;
        }
        // the edge under a line, in the page's colour
        Prim::Path {
            points,
            width,
            ink: Ink::Empty,
            ..
        } => {
            stroke_line(cv, points, 0, PAGE, *width, alpha);
            return true;
        }
        _ => return false,
    };
    let c = bright(Rgb::parse(color).unwrap_or(Rgb(0, 0, 0)));
    // (a ring that is one part: its outline, then its hole's)
    let hole = match p {
        Prim::Poly { deco, .. } => deco.hole,
        _ => 0,
    };
    let rings = match ring.split_at_checked(hole) {
        Some((outer, inner)) if hole > 0 => vec![outer.to_vec(), inner.to_vec()],
        _ => vec![ring.clone()],
    };
    match ink {
        Ink::Plain => return false,
        Ink::Hatch(0) => area(cv, &rings, Some(c), PAGE, 1.0, alpha),
        Ink::Hatch(n) => {
            area(cv, &rings, Some(PAGE), c, 1.0, alpha);
            hatch(cv, &rings, n, c, alpha, 1.0);
        }
        Ink::Veil(n) => {
            area(cv, &rings, None, c, 1.0, alpha);
            hatch(cv, &rings, n, c, alpha, 1.0);
        }
        Ink::Hollow => area(cv, &rings, Some(PAGE), c, 2.0, alpha),
        Ink::Empty => area(cv, &rings, Some(PAGE), c, 1.0, alpha),
        // a legend's swatch is a sample of the line
        Ink::Dash(n) => stroke_line(
            cv,
            &[(cx - half - 3.0, cy), (cx + half + 1.0, cy)],
            n,
            c,
            2.5,
            alpha,
        ),
        // (only a path is ruled)
        Ink::Ruled(..) => return false,
        Ink::Shape(n) => point(cv, (cx, cy), half, n, c, alpha),
        Ink::Size(v) => {
            let t = LEAST + (1.0 - LEAST) * v.clamp(0.0, 1.0);
            let ring: Vec<Pt> = if matches!(p, Prim::Poly { .. }) {
                ring.iter()
                    .map(|q| (cx + (q.0 - cx) * t, cy + (q.1 - cy) * t))
                    .collect()
            } else {
                let s = half * t;
                vec![
                    (cx - s, cy - s),
                    (cx + s, cy - s),
                    (cx + s, cy + s),
                    (cx - s, cy + s),
                ]
            };
            // one ink: the size tells the value
            if let Some(p) = closed(&ring) {
                cv.fill_path(&p, Rgb(0, 0, 0), alpha);
            }
        }
        Ink::Rise(v) => {
            // the stripe from its foot, as high as its value
            let t = STRIPE + (1.0 - STRIPE) * v.clamp(0.0, 1.0);
            let foot = ring.iter().map(|q| q.1).fold(f64::NEG_INFINITY, f64::max);
            let ring: Vec<Pt> = ring.iter().map(|q| (q.0, foot + (q.1 - foot) * t)).collect();
            if let Some(p) = closed(&ring) {
                cv.fill_path(&p, Rgb(0, 0, 0), alpha);
            }
        }
    }
    true
}

/// How the renderer's own charts draw what is painted in a data colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Areas that lie over one another: a hatching one sees through.
    Area,
    /// Bars, slices, tiles, regions: a hatching over the page, outlined; the first is solid.
    Fill,
    /// Points: a shape.
    Point,
    /// Lines: a dash, and a shape at their points.
    Line,
}

/// The hatchings before they repeat, the wider ones included.
const FILLS: usize = 16;
/// Most data colours told apart in one visual; past them the drawings come round again.
const MAX_COLORS: usize = 1_000;
/// The least distance between two shapes along a line.
pub(crate) const SHAPE_STEP: f32 = 36.0;
/// A mark thinner than this has no room for a hatching: it is drawn solid.
const THIN: f32 = 4.0;

/// The data colours of a visual, in the order of its legend.
type Marks = Vec<(Rgb, Kind)>;

thread_local! {
    /// Those of the visual being drawn.
    static MARKS: RefCell<Option<Marks>> = const { RefCell::new(None) };
}

/// One visual's data colours: none yet, forgotten when it ends.
pub(crate) struct MarkScope {
    was: Option<Marks>,
}

impl MarkScope {
    pub(crate) fn new() -> MarkScope {
        MarkScope {
            was: MARKS.with(|m| m.replace(high_contrast_on().then(Marks::new))),
        }
    }
}

impl Drop for MarkScope {
    fn drop(&mut self) {
        let was = self.was.take();
        MARKS.with(|m| m.replace(was));
    }
}

/// Names data colours of the visual being drawn, in their legend's order; one already named keeps
/// its place.
pub(crate) fn tell_apart(colors: impl IntoIterator<Item = Rgb>, kind: Kind) {
    MARKS.with(|m| {
        if let Some(l) = m.borrow_mut().as_mut() {
            for c in colors {
                if l.len() < MAX_COLORS && !l.iter().any(|x| x.0 == c) {
                    l.push((c, kind));
                }
            }
        }
    });
}

/// Names the colours that tell values apart when no series does (a colour by category), unless
/// there are more than hatchings: those follow a scale, which hatching would only blur.
pub(crate) fn tell_values_apart(colors: impl IntoIterator<Item = Rgb>, kind: Kind) {
    let mut seen: Vec<Rgb> = Vec::new();
    for c in colors {
        if !seen.contains(&c) {
            if seen.len() >= FILLS {
                return;
            }
            seen.push(c);
        }
    }
    tell_apart(seen, kind);
}

/// The place and kind of data colour `c` in the visual being drawn.
fn mark_of(c: Rgb) -> Option<(usize, Kind)> {
    MARKS.with(|m| {
        let m = m.borrow();
        let l = m.as_ref()?;
        l.iter()
            .position(|x| x.0 == c)
            .and_then(|i| Some((i, l.get(i)?.1)))
    })
}

/// Whether the visual being drawn has several data colours to tell apart.
pub(crate) fn several() -> bool {
    MARKS.with(|m| m.borrow().as_ref().is_some_and(|l| l.len() > 1))
}

/// Whether bars or tiles of the visual being drawn may lie under its lines.
fn has_fills() -> bool {
    MARKS.with(|m| {
        m.borrow()
            .as_ref()
            .is_some_and(|l| l.iter().any(|x| x.1 == Kind::Fill))
    })
}

/// The contours of `path` as polygons, its curves cut into short straight pieces.
fn rings_of(path: &Path) -> Vec<Vec<Pt>> {
    const PIECES: u8 = 16;
    let f = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let mix = |a: Pt, b: Pt, t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    let curve = |ring: &mut Vec<Pt>, from: Pt, c1: Pt, c2: Pt, to: Pt| {
        for i in 1..=PIECES {
            let t = f64::from(i) / f64::from(PIECES);
            let (a, b, c) = (mix(from, c1, t), mix(c1, c2, t), mix(c2, to, t));
            ring.push(mix(mix(a, b, t), mix(b, c, t), t));
        }
        to
    };
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut at = (0.0, 0.0);
    for s in path.segments() {
        at = match (s, out.last_mut()) {
            (PathSegment::MoveTo(p), _) => {
                out.push(vec![f(p)]);
                f(p)
            }
            (PathSegment::LineTo(p), Some(ring)) => {
                ring.push(f(p));
                f(p)
            }
            (PathSegment::QuadTo(c, p), Some(ring)) => {
                // the same curve as a cubic
                let (c1, c2) = (mix(at, f(c), 2.0 / 3.0), mix(f(p), f(c), 2.0 / 3.0));
                curve(ring, at, c1, c2, f(p))
            }
            (PathSegment::CubicTo(c1, c2, p), Some(ring)) => curve(ring, at, f(c1), f(c2), f(p)),
            _ => at,
        };
    }
    out
}

/// Fills `path` as the marks of data colour `c`; `false`, drawing nothing, for any other colour
/// and outside high contrast.
pub(crate) fn fill_mark(cv: &mut Canvas, path: &Path, c: Rgb, alpha: f32) -> bool {
    let hatched = paint_mark(cv, path, c, alpha);
    if hatched == Some(true) {
        cv.note_hatched(path);
    }
    hatched.is_some()
}

/// [`fill_mark`]: whether what it drew is hatched, `None` when it drew nothing.
fn paint_mark(cv: &mut Canvas, path: &Path, c: Rgb, alpha: f32) -> Option<bool> {
    if !high_contrast_on() {
        return None;
    }
    let (n, kind) = mark_of(c)?;
    let c = bright(c);
    let n = match kind {
        // never solid nor an outline alone, which would hide what lies under or not show
        Kind::Area if several() => (n + n / 7 + 1) % FILLS,
        Kind::Fill => n % FILLS,
        _ => 0,
    };
    let b = path.bounds();
    if n == 0 || b.width().min(b.height()) < THIN {
        cv.fill_plain(path, c, alpha);
        return Some(false);
    }
    // on a small picture the lines keep three quarters of their size, where they would blur
    let size = (0.75 / f64::from(cv.scale.max(0.01))).clamp(1.0, 4.0);
    // thin lines at an area's own opacity would not read
    let alpha = if kind == Kind::Area {
        (alpha * 2.0).min(1.0)
    } else {
        cv.fill_plain(path, PAGE, 1.0);
        alpha
    };
    hatch(cv, &rings_of(path), n, c, alpha, size);
    cv.stroke_plain(path, c, alpha, 1.0, None);
    Some(true)
}

/// Draws a point of data colour `c` in its series' shape; `false`, drawing nothing, when it has
/// none.
pub(crate) fn point_mark(cv: &mut Canvas, (cx, cy): (f32, f32), r: f32, c: Rgb, alpha: f32) -> bool {
    if !high_contrast_on() || !several() {
        return false;
    }
    match mark_of(c) {
        Some((n, Kind::Line | Kind::Point)) => {
            let at = (f64::from(cx), f64::from(cy));
            point(cv, at, f64::from(r), n, bright(c), alpha);
            true
        }
        _ => false,
    }
}

/// Strokes `path` as series `c`'s line, with its dash unless the report gives it one (`dash`);
/// `false`, drawing nothing, for any other colour and outside high contrast.
pub(crate) fn line_mark(cv: &mut Canvas, path: &Path, c: Rgb, alpha: f32, width: f32, dash: Dash) -> bool {
    if !high_contrast_on() {
        return false;
    }
    let Some((n, kind)) = mark_of(c) else {
        return false;
    };
    let c = bright(c);
    if !matches!(kind, Kind::Line | Kind::Point) {
        cv.stroke_round(path, c, alpha, width, dash);
        return true;
    }
    if has_fills() {
        // over a solid bar the line keeps an edge of the page
        cv.stroke_round(path, PAGE, 1.0, width + 3.0, None);
    }
    let wider = if (n / DASHES.len()) % 2 == 1 { 1.6 } else { 1.0 };
    let cut = DASHES
        .get(n % DASHES.len())
        .filter(|d| !d.is_empty() && dash.is_none())
        .and_then(|d| tiny_skia::StrokeDash::new(d.to_vec(), 0.0))
        .and_then(|d| path.dash(&d, cv.scale));
    match cut {
        // round caps would close the gaps
        Some(p) => cv.stroke_plain(&p, c, alpha, width * wider, None),
        None => cv.stroke_round(path, c, alpha, width * wider, dash),
    }
    true
}

/// Draws the swatch of data colour `c` in a legend, `size` pixels wide around (`cx`, `cy`): its
/// hatching in a square, or its shape. `false`, drawing nothing, outside high contrast and for a
/// colour alone in its visual.
pub(crate) fn key(cv: &mut Canvas, cx: f32, cy: f32, size: f32, c: Rgb) -> bool {
    if !high_contrast_on() || !several() {
        return false;
    }
    match mark_of(c) {
        Some((_, Kind::Fill | Kind::Area)) => {
            // a little larger than the dot it replaces, away from the name, so that a hatching
            // has room
            let side = size + 1.0;
            tiny_skia::Rect::from_xywh(cx - size / 2.0 - 1.0, cy - side / 2.0, side, side)
                .map(PathBuilder::from_rect)
                .is_some_and(|p| paint_mark(cv, &p, c, 1.0).is_some())
        }
        Some(_) => point_mark(cv, (cx, cy), size / 2.0, c, 1.0),
        None => false,
    }
}

/// The box of a mark a text may be written on, when it is drawn with an ink.
pub(crate) fn under_text(p: &Prim) -> Option<(f64, f64, f64, f64)> {
    match p {
        Prim::Rect { x, y, w, h, deco, .. } if deco.ink != Ink::Plain => Some((*x, *y, x + w, y + h)),
        Prim::Circle { cx, cy, r, deco, .. } if deco.ink != Ink::Plain => {
            Some((cx - r, cy - r, cx + r, cy + r))
        }
        Prim::Poly { points, ink, .. } if *ink != Ink::Plain => {
            points
                .iter()
                .fold(None, |b: Option<(f64, f64, f64, f64)>, &(x, y)| {
                    Some(b.map_or((x, y, x, y), |b| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))))
                })
        }
        _ => None,
    }
}

impl Prim {
    /// The primitive with what it stands for in high contrast (a text has none).
    pub fn inked(mut self, to: Ink) -> Prim {
        match &mut self {
            Prim::Rect { deco, .. } | Prim::Circle { deco, .. } => deco.ink = to,
            Prim::Line { ink, .. } | Prim::Path { ink, .. } | Prim::Poly { ink, .. } => *ink = to,
            Prim::Text { .. } | Prim::Bands { .. } | Prim::Icon { .. } => {}
        }
        self
    }

    /// What it stands for in high contrast.
    pub fn ink(&self) -> Ink {
        match self {
            Prim::Rect { deco, .. } | Prim::Circle { deco, .. } => deco.ink,
            Prim::Line { ink, .. } | Prim::Path { ink, .. } | Prim::Poly { ink, .. } => *ink,
            Prim::Text { .. } | Prim::Bands { .. } | Prim::Icon { .. } => Ink::Plain,
        }
    }
}

#[cfg(test)]
#[path = "inks_tests.rs"]
mod tests;

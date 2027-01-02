//! The points of a scatter chart of many (G1403): the cells of its heat map, or the points drawn in place of
//! them all, worked out by the engine over every row ([`of_rows`], `data.scatter`) and read back by the
//! renderer ([`Crowd`]). A cell is a hexagon of a lattice laid over the points' own extent, so that what is
//! in it does not depend on the room the plot gets; a point far from the others stays a point; a sample keeps
//! some points of each part of the plot, so its shape and its outliers, and is the same at each drawing.
//! The limits are in docs/dev/many-points.md.
//!
//! Role: cap row visual

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value, json};

use crate::chart_pack::scales::Scale;
use crate::data::{arr, get};
use crate::lines::{Cell, Rows};

/// Most points an automatic drawing shows one by one: past them it is a heat map.
pub const MANY: usize = 10_000;
/// Most points drawn at all; past them, a sample.
pub const MOST: usize = 100_000;
/// The points Power BI's scatter chart shows when its author asked for no other number
/// (Learn's "High-density scatter charts").
pub const USUAL: usize = 3_500;
/// The key of what this module says in a visual's data.
pub const KEY: &str = "scatter";
/// The radius of a cell, in pixels, when no setting says it.
pub const RADIUS: f64 = 10.0;

/// Most cells along a side: a small radius over a large visual.
const MAX_SIDE: f64 = 400.0;
/// Most points in a cell, and in none of those around it, that stay points.
const FAR: usize = 2;
/// Most points kept so.
const MAX_FAR: usize = 300;
/// Most legend values named.
const MAX_LEGEND: usize = 1_000;
/// Most cells read back.
const MAX_CELLS: usize = 200_000;
/// Largest value a point is placed at.
const MAX_VALUE: f64 = 1e300;

/// How the points are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Drawing {
    /// One by one up to a number of them, else as a heat map.
    #[default]
    Auto,
    Points,
    Heat,
}

impl Drawing {
    /// The setting's value, as a file or a reader gives it (the Scatter+'s own words too).
    pub fn of(s: &str) -> Option<Drawing> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Drawing::Auto,
            "points" | "off" => Drawing::Points,
            "heat" | "heatmap" | "on" => Drawing::Heat,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Drawing::Auto => "auto",
            Drawing::Points => "points",
            Drawing::Heat => "heat",
        }
    }
}

/// What a visual asks for its points.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub drawing: Drawing,
    /// Most points an automatic drawing shows one by one before it is a heat map.
    pub many: usize,
    /// Most points an automatic drawing shows of those: past them a sample (Power BI's own number).
    pub shown: usize,
    /// Its data columns of X, Y, Size and Legend.
    pub x: usize,
    pub y: usize,
    pub size: Option<usize>,
    pub legend: Option<usize>,
    /// The measure whose average colours a cell.
    pub color: Option<usize>,
    /// The width and height the cells are laid for, and their radius.
    pub room: [f64; 2],
    pub radius: f64,
    /// The axes that are logarithmic, X then Y: cells are even on them, and values of zero or less are no points.
    pub log: [bool; 2],
    /// Rows kept whatever is drawn: those of the highest Y, for their labels.
    pub top: usize,
    /// The column of its small multiples: each panel keeps its own points, and none is a heat map.
    pub part: Option<usize>,
    /// The visual cuts the rows it is given into cells itself: only more of them are cut here.
    pub cuts_itself: bool,
}

/// The lattice of the cells: hexagons, points up, odd rows half a cell to the right.
#[derive(Debug, Clone, PartialEq)]
pub struct Lattice {
    pub x: [f64; 2],
    pub y: [f64; 2],
    room: [f64; 2],
    radius: f64,
    /// The axes that are logarithmic: `x` and `y` are then the logarithms of their ends.
    log: [bool; 2],
}

/// A value in what an axis is even in: itself, or its logarithm.
fn even(log: bool, v: f64) -> f64 {
    Scale { log, back: false }.even(v)
}

/// 0 for an even row of hexagons, 1 for an odd one.
pub(crate) fn odd(j: f64) -> f64 {
    j - 2.0 * (j / 2.0).floor()
}

/// The hexagon of radius `r` a place is in: the nearest centre among the two nearest rows.
pub(crate) fn nearest(px: f64, py: f64, r: f64) -> (f64, f64) {
    let (dx, dy) = (r * 3f64.sqrt(), r * 1.5);
    let fj = py / dy;
    let j0 = (fj + 0.5).floor();
    let j1 = if fj >= j0 { j0 + 1.0 } else { j0 - 1.0 };
    let (mut bi, mut bj, mut best) = (0.0, j0, f64::INFINITY);
    for j in [j0, j1] {
        let i = (px / dx - odd(j) / 2.0 + 0.5).floor();
        let cx = (i + odd(j) / 2.0) * dx;
        let cy = j * dy;
        let d = (px - cx) * (px - cx) + (py - cy) * (py - cy);
        if d < best {
            (best, bi, bj) = (d, i, j);
        }
    }
    (bi, bj)
}

/// The six cells around one.
pub(crate) fn around((i, j): (i64, i64)) -> [(i64, i64); 6] {
    let k = i64::from(j.rem_euclid(2) == 1);
    [
        (i - 1, j),
        (i + 1, j),
        (i - 1 + k, j - 1),
        (i + k, j - 1),
        (i - 1 + k, j + 1),
        (i + k, j + 1),
    ]
}

/// Whether a cell of `n` points, whose neighbours hold a point or not (`full`), is far from the others.
pub(crate) fn is_far(n: usize, at: (i64, i64), full: &dyn Fn((i64, i64)) -> bool) -> bool {
    n <= FAR && !around(at).into_iter().any(full)
}

/// Whether `far` points, those far from the others, are few enough of `all` to stand out as points.
pub(crate) fn few_far(far: usize, all: usize) -> bool {
    far > 0 && far <= MAX_FAR && far.saturating_mul(20) <= all
}

impl Lattice {
    fn of(x: [f64; 2], y: [f64; 2], room: [f64; 2], radius: f64, log: [bool; 2]) -> Lattice {
        // (points of one value have an extent of 1 around it)
        let wide = |[lo, hi]: [f64; 2]| {
            let ok = hi > lo && (hi - lo).is_finite();
            if ok { [lo, hi] } else { [lo - 0.5, lo + 0.5] }
        };
        let side = |v: f64| {
            if v.is_finite() {
                v.clamp(40.0, 10_000.0)
            } else {
                400.0
            }
        };
        let room = room.map(side);
        let least = room[0].max(room[1]) / MAX_SIDE;
        Lattice {
            x: wide(x.map(|v| even(log[0], v))),
            y: wide(y.map(|v| even(log[1], v))),
            room,
            log,
            radius: if radius.is_finite() { radius } else { RADIUS }.clamp(least.max(2.0), 100.0),
        }
    }

    /// The cell of a point.
    fn cell(&self, x: f64, y: f64) -> (i64, i64) {
        let (x, y) = (even(self.log[0], x), even(self.log[1], y));
        let px = (x - self.x[0]) / (self.x[1] - self.x[0]) * self.room[0];
        let py = (self.y[1] - y) / (self.y[1] - self.y[0]) * self.room[1];
        let (i, j) = nearest(px, py, self.radius);
        (i as i64, j as i64)
    }

    /// The corners of a cell, `grow` times its radius from its middle, in the values of the axes.
    pub(crate) fn corners(&self, (i, j): (i64, i64), grow: f64) -> [(f64, f64); 6] {
        let r = self.radius * grow;
        let s = 3f64.sqrt() / 2.0;
        let (cx, cy) = self.middle((i, j));
        [
            (cx, cy - r),
            (cx + r * s, cy - r / 2.0),
            (cx + r * s, cy + r / 2.0),
            (cx, cy + r),
            (cx - r * s, cy + r / 2.0),
            (cx - r * s, cy - r / 2.0),
        ]
        .map(|p| self.values(p))
    }

    /// The middle of a cell, in the room's pixels.
    fn middle(&self, (i, j): (i64, i64)) -> (f64, f64) {
        let j = j as f64;
        (
            (i as f64 + odd(j) / 2.0) * self.radius * 3f64.sqrt(),
            j * self.radius * 1.5,
        )
    }

    /// The middle of a cell, in the values of the axes.
    pub(crate) fn centre(&self, at: (i64, i64)) -> (f64, f64) {
        self.values(self.middle(at))
    }

    fn values(&self, (px, py): (f64, f64)) -> (f64, f64) {
        let real = |log: bool, v: f64| Scale { log, back: false }.real(v);
        (
            real(
                self.log[0],
                self.x[0] + px / self.room[0] * (self.x[1] - self.x[0]),
            ),
            real(
                self.log[1],
                self.y[1] - py / self.room[1] * (self.y[1] - self.y[0]),
            ),
        )
    }

    /// What tells this lattice from another, over `n` points: a cell of one is no cell of the other.
    fn seal(&self, n: usize) -> String {
        let all = [self.x, self.y, self.room, [self.radius, n as f64]];
        let sum = all.iter().flatten().fold(0xcbf2_9ce4_8422_2325u64, |sum, v| {
            (sum ^ v.to_bits()).wrapping_mul(0x0100_0000_01b3).rotate_left(23)
        });
        format!("{sum:016x}")
    }
}

/// The points among the rows: each its row and its place.
#[derive(Debug, Default)]
struct Points {
    rows: Vec<usize>,
    /// How many have a place that a logarithmic axis does not.
    unplaced: usize,
    x: Vec<f64>,
    y: Vec<f64>,
}

fn number(c: Cell<'_>) -> Option<f64> {
    match c {
        Cell::Num(x) if x.is_finite() && x.abs() < MAX_VALUE => Some(x),
        _ => None,
    }
}

fn extent(l: &[f64]) -> [f64; 2] {
    let lo = l.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = l.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    [lo, hi]
}

impl Points {
    fn of(a: &Asked, rows: &dyn Rows) -> Points {
        let mut out = Points::default();
        for r in 0..rows.count() {
            if let (Some(x), Some(y)) = (number(rows.cell(r, a.x)), number(rows.cell(r, a.y))) {
                if (a.log[0] && x <= 0.0) || (a.log[1] && y <= 0.0) {
                    out.unplaced += 1;
                    continue;
                }
                out.rows.push(r);
                out.x.push(x);
                out.y.push(y);
            }
        }
        out
    }

    fn len(&self) -> usize {
        self.rows.len()
    }

    fn at(&self, k: usize) -> (f64, f64) {
        let v = |l: &[f64]| l.get(k).copied().unwrap_or(0.0);
        (v(&self.x), v(&self.y))
    }

    fn row(&self, k: usize) -> usize {
        self.rows.get(k).copied().unwrap_or(0)
    }

    fn lattice(&self, a: &Asked) -> Lattice {
        Lattice::of(extent(&self.x), extent(&self.y), a.room, a.radius, a.log)
    }

    /// The `n` points of the highest Y, the first rows first of those as high.
    fn top(&self, n: usize) -> Vec<usize> {
        let mut l: Vec<usize> = (0..self.len()).collect();
        let by = |a: &usize, b: &usize| self.at(*b).1.total_cmp(&self.at(*a).1).then(a.cmp(b));
        if n < l.len() {
            l.select_nth_unstable_by(n, by);
            l.truncate(n);
        }
        l.sort_by(by);
        l
    }
}

/// The X and Y of each point of the visual, and its row.
pub(crate) fn places(a: &Asked, rows: &dyn Rows) -> (Vec<f64>, Vec<f64>, Vec<usize>) {
    let p = Points::of(a, rows);
    (p.x, p.y, p.rows)
}

/// One cell being filled.
#[derive(Debug, Default)]
struct Filling {
    points: Vec<usize>,
    n: usize,
    x: Option<[f64; 2]>,
    y: Option<[f64; 2]>,
    /// The sum of the numbers its points give for its colour, and how many they are.
    color: (f64, usize),
}

fn widen(to: &mut Option<[f64; 2]>, v: f64) {
    let [lo, hi] = to.unwrap_or([v, v]);
    *to = Some([lo.min(v), hi.max(v)]);
}

/// What [`of_rows`] finds: the rows the visual's data keeps, in their order, and what it says of all of them.
#[derive(Debug)]
pub struct Found {
    pub rows: Vec<usize>,
    pub told: Value,
}

/// The rows a scatter chart draws of all of its own, and what it says of them; `None` when each row is drawn.
pub fn of_rows(a: &Asked, rows: &dyn Rows) -> Option<Found> {
    if rows.count() <= a.shown && (a.drawing != Drawing::Heat || a.cuts_itself) {
        return None;
    }
    let p = Points::of(a, rows);
    let n = p.len();
    let heat = match a.drawing {
        _ if a.part.is_some() => false,
        Drawing::Heat => !a.cuts_itself || n > a.shown,
        Drawing::Points => false,
        Drawing::Auto => n > a.many,
    };
    let most = match a.drawing {
        Drawing::Points => MOST,
        // (the panels share as many as one chart can draw in time)
        _ if a.part.is_some() => MANY,
        _ => a.shown,
    };
    if n == 0 || (!heat && n <= most) {
        let whole = p.rows.len() == rows.count();
        // (rows without a place are not points; past the number read, forced points are still told)
        return (!whole || n > a.many).then(|| Found {
            told: match n > a.many || p.unplaced > 0 {
                true => told(a, rows, &p, "points", Vec::new()),
                false => Value::Null,
            },
            rows: p.rows,
        });
    }
    let top = p.top(a.top);
    if !heat {
        let mut kept = match a.part {
            Some(part) => sample_by(&p, rows, part, most, a.log),
            None => sample(&p, most, a.log),
        };
        kept.extend(top);
        kept.sort_unstable();
        kept.dedup();
        let more = vec![("drawn", json!(kept.len()))];
        return Some(Found {
            told: told(a, rows, &p, "sample", more),
            rows: kept.into_iter().map(|k| p.row(k)).collect(),
        });
    }
    let l = p.lattice(a);
    let mut cells: BTreeMap<(i64, i64), Filling> = BTreeMap::new();
    let mut of_point = Vec::with_capacity(if a.legend.is_some() { n } else { 0 });
    for k in 0..n {
        let (x, y) = p.at(k);
        let at = l.cell(x, y);
        let c = cells.entry(at).or_default();
        c.n += 1;
        if c.points.len() < FAR {
            c.points.push(k);
        }
        widen(&mut c.x, x);
        widen(&mut c.y, y);
        if let Some(v) = a.color.and_then(|col| number(rows.cell(p.row(k), col))) {
            c.color = (c.color.0 + v, c.color.1 + 1);
        }
        if a.legend.is_some() {
            of_point.push(at);
        }
    }
    let far = cells
        .iter()
        .filter(|(at, c)| is_far(c.n, **at, &|q| cells.contains_key(&q)));
    let mut far: Vec<(i64, i64)> = far.map(|(at, _)| *at).collect();
    if !few_far(far.iter().filter_map(|at| Some(cells.get(at)?.n)).sum(), n) {
        far.clear();
    }
    let mut kept: Vec<usize> = Vec::new();
    for at in &far {
        kept.extend(cells.remove(at).map(|c| c.points).unwrap_or_default());
    }
    kept.sort_unstable();
    let alone = kept.len();
    kept.extend(top);
    let (names, of) = legend(a, rows, &p);
    // the legend value of most of a cell's points, the first of the legend when two are as many
    let mut by: HashMap<((i64, i64), u32), usize> = HashMap::new();
    for (at, g) in of_point.into_iter().zip(of) {
        *by.entry((at, g)).or_default() += 1;
    }
    let mut lead: HashMap<(i64, i64), (usize, u32)> = HashMap::new();
    for ((at, g), n) in by {
        let best = lead.entry(at).or_insert((n, g));
        if n > best.0 || (n == best.0 && g < best.1) {
            *best = (n, g);
        }
    }
    let list: Vec<Value> = cells
        .iter()
        .map(|(at, c)| {
            let ([x0, x1], [y0, y1]) = (c.x.unwrap_or_default(), c.y.unwrap_or_default());
            let mut v = vec![json!(at.0), json!(at.1), json!(c.n)];
            v.extend([x0, x1, y0, y1].map(|x| json!(x)));
            if let Some((n, g)) = lead.get(at) {
                v.extend([json!(g), json!(n)]);
            }
            Value::Array(v)
        })
        .collect();
    let colors: Vec<Option<f64>> = cells
        .values()
        .map(|c| (c.color.1 > 0).then_some(c.color.0 / c.color.1 as f64))
        .collect();
    let mut told = told(
        a,
        rows,
        &p,
        "heat",
        vec![
            ("cells", Value::Array(list)),
            ("far", json!(alone)),
            ("room", json!(l.room)),
            ("radius", json!(l.radius)),
            ("seal", json!(l.seal(n))),
        ],
    );
    if a.color.is_some() {
        told["colors"] = json!(colors);
    }
    if !names.is_empty() {
        told["legend"] = Value::Array(names);
    }
    Some(Found {
        told,
        rows: kept.into_iter().map(|k| p.row(k)).collect(),
    })
}

/// What is said of all the points, whatever is drawn of them.
fn told(a: &Asked, rows: &dyn Rows, p: &Points, mode: &str, more: Vec<(&str, Value)>) -> Value {
    let mut out = json!({
        "mode": mode,
        "points": p.len(),
        "x": extent(&p.x),
        "y": extent(&p.y),
    });
    if a.log.contains(&true) {
        out["log"] = json!(a.log);
        out["unplaced"] = json!(p.unplaced);
    }
    if mode == "sample" {
        let names = legend(a, rows, p).0;
        if !names.is_empty() {
            out["legend"] = Value::Array(names);
        }
    }
    if let Some(s) = a.size {
        let l: Vec<f64> = p.rows.iter().filter_map(|r| number(rows.cell(*r, s))).collect();
        if !l.is_empty() {
            out["size"] = json!(extent(&l));
        }
    }
    for (k, v) in more {
        out[k] = v;
    }
    out
}

/// The legend's values in the order of the points, and the place of each point's among them.
fn legend(a: &Asked, rows: &dyn Rows, p: &Points) -> (Vec<Value>, Vec<u32>) {
    let Some(column) = a.legend else {
        return (Vec::new(), Vec::new());
    };
    let mut names: Vec<Value> = Vec::new();
    let mut at = HashMap::new();
    let mut of = Vec::with_capacity(p.len());
    for r in &p.rows {
        let next = u32::try_from(at.len()).unwrap_or(u32::MAX);
        let k = *at.entry(rows.cell(*r, column).id()).or_insert(next);
        if k == next && names.len() < MAX_LEGEND {
            names.push(rows.value(*r, column));
        }
        of.push(k);
    }
    (names, of)
}

/// `most` points of all of them, in their order: the plot is cut into at most half as many squares; each that
/// holds a point keeps one at least, then as many as its share, evenly taken among its rows; those at the
/// ends of the axes are kept too.
fn sample(p: &Points, most: usize, log: [bool; 2]) -> Vec<usize> {
    let at = |k: usize| {
        let (x, y) = p.at(k);
        (even(log[0], x), even(log[1], y))
    };
    let ends_of = |l: &[f64], log: bool| extent(l).map(|v| even(log, v));
    let ([x0, x1], [y0, y1]) = (ends_of(&p.x, log[0]), ends_of(&p.y, log[1]));
    let side = ((most / 2) as f64).sqrt().floor().max(1.0);
    let place = |v: f64, lo: f64, hi: f64| {
        let t = (v - lo) / (hi - lo) * side;
        if t.is_finite() {
            t.floor().clamp(0.0, side - 1.0) as usize
        } else {
            0
        }
    };
    let mut squares: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut ends = [0usize; 4];
    for k in 0..p.len() {
        let (x, y) = at(k);
        squares
            .entry((place(y, y0, y1), place(x, x0, x1)))
            .or_default()
            .push(k);
        let past = [
            (0, x < at(ends[0]).0),
            (1, x > at(ends[1]).0),
            (2, y < at(ends[2]).1),
            (3, y > at(ends[3]).1),
        ];
        for (e, past) in past {
            if let Some(end) = ends.get_mut(e).filter(|_| past) {
                *end = k;
            }
        }
    }
    let spare = most.saturating_sub(squares.len() + ends.len());
    let others = p.len().saturating_sub(squares.len()).max(1);
    let mut kept: Vec<usize> = ends.to_vec();
    for l in squares.values() {
        let n = 1 + (l.len() - 1).saturating_mul(spare) / others;
        // (from the middle of each part of the square's rows)
        kept.extend((0..n).filter_map(|i| l.get((2 * i + 1) * l.len() / (2 * n))));
    }
    kept.sort_unstable();
    kept.dedup();
    kept
}

/// As [`sample`], of each part of the points that column `part` tells: a part has its share of `most`, and as many as
/// if all were as large when it has fewer.
fn sample_by(p: &Points, rows: &dyn Rows, part: usize, most: usize, log: [bool; 2]) -> Vec<usize> {
    let mut parts: HashMap<_, Vec<usize>> = HashMap::new();
    for k in 0..p.len() {
        parts.entry(rows.cell(p.row(k), part).id()).or_default().push(k);
    }
    let each = (most / parts.len().max(1)).max(1);
    let mut kept = Vec::new();
    for l in parts.into_values() {
        let share = most.saturating_mul(l.len()) / p.len().max(1);
        if l.len() <= share.max(each) {
            kept.extend(l);
            continue;
        }
        let own = Points {
            rows: l.clone(),
            unplaced: 0,
            x: l.iter().map(|k| p.at(*k).0).collect(),
            y: l.iter().map(|k| p.at(*k).1).collect(),
        };
        let of = sample(&own, share.max(each), log);
        kept.extend(of.into_iter().map(|k| own.row(k)));
    }
    kept
}

/// At most `most` of the points `placed` (each its row, its X and its Y), spread over the plot as a sample is: their
/// rows, in their order.
pub fn spread(placed: &[(usize, f64, f64)], most: usize) -> Vec<usize> {
    if placed.len() <= most {
        return placed.iter().map(|p| p.0).collect();
    }
    let p = of_placed(placed);
    sample(&p, most, [false; 2])
        .into_iter()
        .map(|k| p.row(k))
        .collect()
}

fn of_placed(placed: &[(usize, f64, f64)]) -> Points {
    Points {
        rows: placed.iter().map(|p| p.0).collect(),
        unplaced: 0,
        x: placed.iter().map(|p| p.1).collect(),
        y: placed.iter().map(|p| p.2).collect(),
    }
}

/// What is said of a sample of `drawn` of the points `placed`, which are `points` in all.
pub fn told_sample(placed: &[(usize, f64, f64)], points: usize, drawn: usize) -> Value {
    let p = of_placed(placed);
    json!({
        "mode": "sample",
        "points": points,
        "x": extent(&p.x),
        "y": extent(&p.y),
        "drawn": drawn,
    })
}

/// Side of the squares in which only the last point drawn answers, in pixels.
const HELD: f64 = 3.0;

/// Which of the points drawn at `places` (their centre and radius, in the order they are drawn) the pointer can
/// be on: each while they can be told apart. Of more than [`MANY`], one whose middle is under a later point as
/// large is left out: the later one answers there.
pub(crate) fn on_top(places: &[[f64; 3]]) -> Vec<bool> {
    let mut on = vec![true; places.len()];
    if places.len() <= MANY {
        return on;
    }
    let mut held: HashMap<(i64, i64), f64> = HashMap::with_capacity(MANY);
    for (on, [x, y, r]) in on.iter_mut().zip(places).rev() {
        let square = ((x / HELD).floor() as i64, (y / HELD).floor() as i64);
        let over = held.entry(square).or_insert(f64::NEG_INFINITY);
        *on = *over < *r;
        *over = over.max(*r);
    }
    on
}

/// Which rows a click on a part of the drawing stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A cell of the lattice that `seal` tells.
    Cell((i64, i64), String),
    /// The points between two values of each axis, the first of each in it and the last not; `None`: no end.
    Zone([Option<f64>; 4]),
}

impl Part {
    /// The part a click names (`points: {"cell": [i, j], "seal"}`, or `{"zone": [x0, x1, y0, y1]}`).
    pub fn of(v: &Value) -> Option<Part> {
        if let Some(l) = v.get("zone").and_then(Value::as_array) {
            let end = |i: usize| l.get(i).and_then(Value::as_f64);
            return (l.len() == 4).then(|| Part::Zone([end(0), end(1), end(2), end(3)]));
        }
        let l = v.get("cell")?.as_array()?;
        let at = (l.first()?.as_i64()?, l.get(1)?.as_i64()?);
        Some(Part::Cell(at, v.get("seal")?.as_str()?.to_string()))
    }

    /// The part as a click names it ([`Part::of`]).
    pub fn to_json(&self) -> Value {
        match self {
            Part::Cell((i, j), seal) => json!({"cell": [i, j], "seal": seal}),
            Part::Zone(ends) => json!({"zone": ends}),
        }
    }

    /// Its rows among all those of the visual; an error when the points are no longer those drawn.
    pub fn rows(&self, a: &Asked, rows: &dyn Rows) -> Result<Vec<usize>, String> {
        let p = Points::of(a, rows);
        let of = |keep: &dyn Fn(f64, f64) -> bool| {
            let on = (0..p.len()).filter(|k| {
                let (x, y) = p.at(*k);
                keep(x, y)
            });
            on.map(|k| p.row(k)).collect()
        };
        match self {
            Part::Zone([x0, x1, y0, y1]) => Ok(of(&|x, y| {
                let from = |v: f64, e: &Option<f64>| e.is_none_or(|e| v >= e);
                let to = |v: f64, e: &Option<f64>| e.is_none_or(|e| v < e);
                from(x, x0) && to(x, x1) && from(y, y0) && to(y, y1)
            })),
            Part::Cell(at, seal) => {
                let l = p.lattice(a);
                if p.len() == 0 || l.seal(p.len()) != *seal {
                    return Err(
                        "the visual's rows have changed since it was drawn: click its mark again".into(),
                    );
                }
                Ok(of(&|x, y| l.cell(x, y) == *at))
            }
        }
    }

    /// How many of the rows `lit` are in each cell that `told` lists.
    pub fn lit(a: &Asked, rows: &dyn Rows, lit: &dyn Fn(usize) -> bool, told: &Value) -> Vec<usize> {
        let p = Points::of(a, rows);
        let l = p.lattice(a);
        let mut n: HashMap<(i64, i64), usize> = HashMap::new();
        for k in (0..p.len()).filter(|k| lit(p.row(*k))) {
            let (x, y) = p.at(k);
            *n.entry(l.cell(x, y)).or_default() += 1;
        }
        let of = |c: &Value| Some((c.get(0)?.as_i64()?, c.get(1)?.as_i64()?));
        let cells = arr(get(told, "cells")).iter();
        cells
            .map(|c| of(c).and_then(|at| n.get(&at)).copied().unwrap_or(0))
            .collect()
    }
}

/// A cell of the heat map.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeatCell {
    pub at: (i64, i64),
    pub n: usize,
    /// The least and greatest X and Y of its points.
    pub x: [f64; 2],
    pub y: [f64; 2],
    /// The legend value of most of its points, and how many they are.
    pub lead: Option<(usize, usize)>,
    /// How many of its points another visual's selection highlights (`None`: none does).
    pub lit: Option<usize>,
    /// The average its points give for its colour.
    pub color: Option<f64>,
}

/// The heat map a visual's data gives.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Heat {
    pub lattice: Lattice,
    pub cells: Vec<HeatCell>,
    /// How many of the data's rows, the first ones, are points far from the others.
    pub far: usize,
    pub seal: String,
    /// The points of the fullest cell.
    pub fullest: usize,
}

/// What a visual's data says of all its points ([`KEY`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Crowd {
    pub points: usize,
    /// How many are drawn, of a sample.
    pub drawn: Option<usize>,
    /// Those a logarithmic axis has no place for.
    pub unplaced: usize,
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub size: Option<[f64; 2]>,
    pub legend: Vec<Value>,
    pub heat: Option<Heat>,
}

fn count(v: &Value) -> Option<usize> {
    usize::try_from(v.as_u64()?).ok()
}

fn pair(v: &Value) -> Option<[f64; 2]> {
    let of = |i: usize| v.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
    Some([of(0)?, of(1)?]).filter(|[a, b]| a <= b)
}

impl Crowd {
    /// What `v` says ([`of_rows`]); `None` when it says nothing or cannot be read.
    pub(crate) fn of(v: &Value) -> Option<Crowd> {
        let (x, y) = (pair(get(v, "x"))?, pair(get(v, "y"))?);
        let log = [0, 1].map(|i: usize| get(v, "log").get(i).and_then(Value::as_bool) == Some(true));
        let log = [log[0] && x[0] > 0.0, log[1] && y[0] > 0.0];
        let heat = || {
            let cell = |(k, c): (usize, &Value)| {
                Some(HeatCell {
                    at: (c.get(0)?.as_i64()?, c.get(1)?.as_i64()?),
                    n: count(c.get(2)?)?,
                    x: [c.get(3)?.as_f64()?, c.get(4)?.as_f64()?],
                    y: [c.get(5)?.as_f64()?, c.get(6)?.as_f64()?],
                    lead: c.get(7).and_then(count).zip(c.get(8).and_then(count)),
                    lit: get(v, "lit").get(k).and_then(count),
                    color: get(v, "colors").get(k).and_then(Value::as_f64),
                })
            };
            let cells: Vec<HeatCell> = arr(get(v, "cells"))
                .iter()
                .enumerate()
                .take(MAX_CELLS)
                .filter_map(cell)
                // (a hostile file's far cells would lie nowhere)
                .filter(|c| c.at.0.abs() < 1_000_000 && c.at.1.abs() < 1_000_000)
                .collect();
            Some(Heat {
                lattice: Lattice::of(x, y, pair_any(get(v, "room"))?, get(v, "radius").as_f64()?, log),
                fullest: cells.iter().map(|c| c.n).max().unwrap_or(0).max(1),
                cells,
                far: count(get(v, "far")).unwrap_or(0),
                seal: get(v, "seal").as_str().unwrap_or("").to_string(),
            })
        };
        let heat = match get(v, "mode").as_str()? {
            "heat" => Some(heat()?),
            "sample" | "points" => None,
            _ => return None,
        };
        Some(Crowd {
            points: count(get(v, "points"))?,
            drawn: count(get(v, "drawn")),
            unplaced: count(get(v, "unplaced")).unwrap_or(0),
            x,
            y,
            size: pair(get(v, "size")),
            legend: arr(get(v, "legend")).iter().take(MAX_LEGEND).cloned().collect(),
            heat,
        })
    }
}

fn pair_any(v: &Value) -> Option<[f64; 2]> {
    Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?])
}

#[cfg(test)]
#[path = "crowd_tests.rs"]
mod tests;

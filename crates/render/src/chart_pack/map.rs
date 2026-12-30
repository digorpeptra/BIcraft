//! BIcraft Map (docs/formats/chart-pack.md "Map"): one map in four styles (`mapStyle`): bubbles
//! on a pale land, flows from an origin to a destination, areas coloured in steps, and the density
//! of many points in hexagons. The land is Natural Earth's, drawn from what the visual carries
//! ([`super::map_data`]): nothing is asked of a network. A location is looked up as Power BI's
//! native map is drawn ([`crate::places`]); one that is on no place is counted and named under the
//! drawing. The reader zooms and moves the map (the input's `view`); at first it fits its data.
//!
//! A new style is one more arm of [`layout`]'s `match`: the places, the frame, the land, the labels
//! and the legend are shared. The Rust twin of `crates/engine/src/chart_pack/map.ts`.
//!
//! Role: render map-visual

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use super::map_data::{MapData, Pt, at, data, ring_of, world};
use super::{
    Out, PAD, cell_label, cell_num, cell_text, circle, compact, fit, highlighted, hl_num, lang_of, legend,
    legend_aside, legend_foot, legend_place, legend_row, legend_title, line, look_of, named, opt_bool,
    opt_color, opt_enum, opt_num, options_of, other_ink, places_of, poly, rect, rows_of, text_in,
};
use crate::direction::Kept;
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, mix, text_w, width_units};
use crate::places::{self, Beside, Meaning, Place};
use crate::regions::regions;
use crate::spec::{Prim, TextOpts, dressed, r2, unit_text};

/// Most rows read.
pub use crate::cuts::MAX_ROWS;
/// Most bubbles and flows drawn, the largest first.
pub const MAX_BUBBLES: usize = 2000;
pub const MAX_FLOWS: usize = 500;
/// Most colours by legend, the last one Other.
pub const MAX_GROUPS: usize = 12;
/// The styles (`mapStyle`), the first the default.
pub const STYLES: &[&str] = &["light", "flows", "areas", "density"];
/// The steps of a scale of colour.
pub const STEPS: usize = 5;
/// The world is drawn from its light outlines until a view is narrower than this, in degrees.
const NEAR: f64 = 70.0;
/// The narrowest view a map fits to its data, in degrees, and the widest world it zooms to, in pixels.
const LEAST_DEGREES: f64 = 8.0;
const MOST_SIDE: f64 = 400_000.0;
/// The part of the world's square the lands between 78° north and 57° south take.
const LANDS: (f64, f64) = (0.14, 0.695);
/// Points of an outline nearer than this on screen are drawn as one.
const SAME: f64 = 0.75;
/// The unit of a view's centre: a ten-millionth of the world.
pub const UNIT: f64 = 1e7;
/// The curve of a flow, its height as a share of its length, and its pieces.
const BEND: f64 = 0.2;
const PIECES: usize = 14;
/// The side of a button over the map.
const BUTTON: f64 = 22.0;

/// The columns of a row.
const LOCATION: usize = 0;
const LATITUDE: usize = 1;
const LONGITUDE: usize = 2;
const DESTINATION: usize = 3;
const LEGEND: usize = 4;
const VALUE: usize = 5;

/// A finished map's view: what the reader moves (docs/formats/chart-pack.md "Map").
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Its centre in the world's square, in ten-millionths, and the world's side in pixels.
    pub x: f64,
    pub y: f64,
    pub side: f64,
    /// The least and the most the side can be.
    pub least: f64,
    pub most: f64,
    /// The map's place in the visual (x, y, w, h).
    pub area: [f64; 4],
    /// It is the view the map opens on.
    pub whole: bool,
}

impl View {
    pub(crate) fn json(&self) -> Value {
        json!({"x": self.x, "y": self.y, "side": self.side, "least": self.least, "most": self.most,
            "area": self.area, "whole": self.whole})
    }
}

/// Where the map is and what part of the world it shows.
#[derive(Debug, Clone, Copy)]
struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// The centre in the world's square, and the world's side in pixels.
    cx: f64,
    cy: f64,
    s: f64,
    least: f64,
    whole: bool,
}

impl Frame {
    fn mid(&self) -> Pt {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Where `p` is on screen, on the turn of the world nearest to the centre.
    fn to(&self, p: Pt) -> Pt {
        let dx = p.0 - self.cx;
        let dx = dx - (dx + 0.5).floor();
        let m = self.mid();
        (m.0 + dx * self.s, m.1 + (p.1 - self.cy) * self.s)
    }

    fn holds(&self, p: Pt) -> bool {
        p.0 >= self.x && p.0 <= self.x + self.w && p.1 >= self.y && p.1 <= self.y + self.h
    }

    /// The outlines are drawn from nearby.
    fn near(&self) -> bool {
        self.w / self.s * 360.0 < NEAR
    }

    /// The box the land is cut at: the map's, and half a turn of the world on each side.
    fn cut(&self) -> [f64; 4] {
        let half = self.s / 2.0;
        let m = self.mid();
        [
            (self.x - 2.0).max(m.0 - half),
            self.y - 2.0,
            (self.x + self.w + 2.0).min(m.0 + half),
            self.y + self.h + 2.0,
        ]
    }
}

/// What one bubble, flow, area or hexagon stands for.
#[derive(Debug, Clone)]
struct Mark {
    rows: Vec<usize>,
    value: f64,
    at: Pt,
    place: Option<Place>,
    /// Its destination, on the turn of the world nearest to its origin.
    to: Pt,
    group: usize,
    /// The names at its place and at its destination.
    name: String,
    dest: String,
    /// The selection in another visual highlights one of its rows.
    lit: bool,
}

/// A row's place.
#[derive(Debug, Clone)]
struct Spot {
    at: Pt,
    place: Option<Place>,
}

/// The locations that are on no place, and those that could be another, each once.
#[derive(Debug, Default)]
struct Doubts {
    missing: Vec<String>,
    guessed: Vec<String>,
    seen: HashSet<(bool, String)>,
}

impl Doubts {
    fn add(&mut self, missing: bool, name: String) {
        if self.seen.insert((missing, name.clone())) {
            if missing {
                self.missing.push(name);
            } else {
                self.guessed.push(name);
            }
        }
    }
}

fn meaning(input: &Value, k: usize) -> Meaning {
    let m = input
        .get("meanings")
        .and_then(|l| l.get(k))
        .and_then(Value::as_str);
    Meaning::of(m.unwrap_or(""))
}

fn spot(place: Place) -> Option<Spot> {
    let (lon, lat) = place.point()?;
    Some(Spot {
        at: at(((lon * 100.0).round() as i32, (lat * 100.0).round() as i32)),
        place: Some(place),
    })
}

/// The place of each row's column `k`, by name or code.
fn placed(input: &Value, rows: &[&[Value]], k: usize, doubts: &mut Doubts) -> Vec<Option<Spot>> {
    let texts: Vec<String> = rows.iter().map(|r| cell_text(r.get(k))).collect();
    // a legend of countries or of states says where the locations are
    let says = if k == LOCATION && named(input, LEGEND) {
        meaning(input, LEGEND)
    } else {
        Meaning::City
    };
    let legends: Vec<String> = rows.iter().map(|r| cell_text(r.get(LEGEND))).collect();
    let says = match says {
        Meaning::Continent | Meaning::Country | Meaning::Region => true,
        Meaning::Any => places::all_countries(legends.iter().map(String::as_str)),
        _ => false,
    };
    let mut read: HashMap<&str, Beside> = HashMap::new();
    let asked: Vec<(Option<&str>, Beside)> = texts
        .iter()
        .zip(&legends)
        .map(|(t, l)| {
            let by = if says {
                *read
                    .entry(l.as_str())
                    .or_insert_with(|| places::beside([(l.as_str(), meaning(input, LEGEND))]))
            } else {
                Beside::default()
            };
            (Some(t.as_str()), by)
        })
        .collect();
    places::place_all(&asked, meaning(input, k))
        .into_iter()
        .zip(rows)
        .map(|(a, r)| {
            let found = a.and_then(|a| Some((spot(a.place.ok()?)?, a.guessed)));
            if found.as_ref().is_none_or(|(_, guessed)| *guessed) {
                doubts.add(found.is_none(), cell_label(input, k, r.get(k)));
            }
            found.map(|(s, _)| s)
        })
        .collect()
}

/// The place of each row: its latitude and longitude, else what its location names.
fn spots(input: &Value, rows: &[&[Value]], doubts: &mut Doubts) -> Vec<Option<Spot>> {
    if !(named(input, LATITUDE) && named(input, LONGITUDE)) {
        return placed(input, rows, LOCATION, doubts);
    }
    rows.iter()
        .map(|r| {
            let (lat, lon) = (cell_num(r.get(LATITUDE)), cell_num(r.get(LONGITUDE)));
            let ok = lat
                .zip(lon)
                .filter(|(a, b)| (-90.0..=90.0).contains(a) && (-180.0..=180.0).contains(b));
            if ok.is_none() {
                doubts.add(
                    true,
                    if named(input, LOCATION) {
                        cell_label(input, LOCATION, r.get(LOCATION))
                    } else {
                        format!(
                            "{}, {}",
                            cell_label(input, LATITUDE, r.get(LATITUDE)),
                            cell_label(input, LONGITUDE, r.get(LONGITUDE))
                        )
                    },
                );
            }
            ok.map(|(lat, lon)| Spot {
                at: world(lon, lat),
                place: None,
            })
        })
        .collect()
}

/// The bounds a place asks the view for, in the world's square: a country's main land, a region,
/// a continent, a point.
fn bounds(d: &MapData, m: &Mark) -> [f64; 4] {
    let area = match m.place {
        Some(Place::Country(i)) => d.nations.get(i),
        Some(Place::Region(i)) => d.regions.get(i),
        _ => None,
    };
    let main = match m.place {
        Some(Place::Continent(i)) => crate::continents::view(i).map(|v| {
            let r = |x: f64| (x * 100.0).round() as i32;
            ((r(v.0), r(v.1)), (r(v.2), r(v.3)))
        }),
        _ => area.and_then(|a| a.main),
    };
    match main {
        Some((from, to)) => {
            let ((x0, y1), (x1, y0)) = (at(from), at(to));
            [x0, y0, x1, y1]
        }
        None => [m.at.0, m.at.1, m.at.0, m.at.1],
    }
}

/// The shortest stretch of the world's turn that holds every `from`–`to`: its start and its length.
fn stretch(boxes: &[[f64; 4]]) -> (f64, f64) {
    let mut l: Vec<(f64, f64)> = boxes
        .iter()
        .map(|b| {
            let turn = b[0].floor();
            (b[0] - turn, b[2] - turn)
        })
        .collect();
    l.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let Some(&(first, mut reach)) = l.first() else {
        return (0.0, 1.0);
    };
    let over = l.iter().any(|b| b.1 > 1.0);
    // the widest gap, and where the next box starts
    let mut gap = (0.0, first);
    for b in &l {
        if b.0 - reach > gap.0 {
            gap = (b.0 - reach, b.0);
        }
        reach = reach.max(b.1);
    }
    if first + 1.0 - reach >= gap.0 {
        gap = (first + 1.0 - reach, first);
    }
    let long = 1.0 - gap.0;
    // nearly all of it: the world as it is printed
    if long > 0.8 && !over {
        (0.0, 1.0)
    } else {
        (gap.1, long)
    }
}

/// The view of a map at (`x`, `y`), `w`×`h`: the reader's (the input's `view`), else the one that
/// fits `boxes` with `pad` pixels around.
fn frame(input: &Value, boxes: &[[f64; 4]], (x, y, w, h): (f64, f64, f64, f64), pad: f64) -> Frame {
    let least = w.min(h / (LANDS.1 - LANDS.0)).max(1.0).floor();
    let given: Vec<f64> = input
        .get("view")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|v| cell_num(Some(v))).collect())
        .unwrap_or_default();
    let (cx, cy, s, whole) = if let [a, b, c] = given.as_slice() {
        (a / UNIT, b / UNIT, *c, false)
    } else {
        let (x0, long) = stretch(boxes);
        let (y0, y1) = if boxes.is_empty() {
            LANDS
        } else {
            boxes
                .iter()
                .fold((1.0f64, 0.0f64), |a, b| (a.0.min(b[1]), a.1.max(b[3])))
        };
        let s = ((w - 2.0 * pad) / long.max(1e-9)).min((h - 2.0 * pad) / (y1 - y0).max(1e-9));
        (
            x0 + long / 2.0,
            (y0 + y1) / 2.0,
            s.min(w / (LEAST_DEGREES / 360.0)),
            true,
        )
    };
    let s = s.max(least).min(MOST_SIDE.max(least)).floor();
    let half = h / 2.0 / s;
    let cy = if half >= 0.5 {
        0.5
    } else {
        cy.max(half).min(1.0 - half)
    };
    let unit = |v: f64| (v * UNIT + 0.5).floor() / UNIT;
    Frame {
        x,
        y,
        w,
        h,
        cx: unit(cx - cx.floor()),
        cy: unit(cy),
        s,
        least,
        whole,
    }
}

/// `ring` cut at one side of a box: what is on the right side of `at` along x (`up` false) or y.
fn cut_side(ring: &[Pt], up: bool, at: f64, more: bool) -> Vec<Pt> {
    let v = |p: &Pt| if up { p.1 } else { p.0 };
    let inside = |p: &Pt| if more { v(p) >= at } else { v(p) <= at };
    let mut out = Vec::with_capacity(ring.len() + 4);
    let Some(mut prev) = ring.last() else {
        return out;
    };
    for p in ring {
        if inside(p) != inside(prev) {
            let t = (at - v(prev)) / (v(p) - v(prev));
            out.push(if up {
                (prev.0 + (p.0 - prev.0) * t, at)
            } else {
                (at, prev.1 + (p.1 - prev.1) * t)
            });
        }
        if inside(p) {
            out.push(*p);
        }
        prev = p;
    }
    out
}

/// Draws a ring of the world's square, its fill then its border, on each turn of the world in view;
/// the primitives filled.
fn land(out: &mut Vec<Prim>, f: &Frame, ring: &[Pt], fill: &str, border: &str, width: f64) -> Vec<usize> {
    let mut filled = Vec::new();
    let first = ring.first().copied().unwrap_or_default();
    let [mut x0, mut y0, mut x1, mut y1] = [first.0, first.1, first.0, first.1];
    for p in ring {
        x0 = x0.min(p.0);
        x1 = x1.max(p.0);
        y0 = y0.min(p.1);
        y1 = y1.max(p.1);
    }
    let c = f.cut();
    let m = f.mid();
    if (x1 - x0) * f.s < 1.0 && (y1 - y0) * f.s < 1.0 {
        return filled;
    }
    for turn in [-1.0, 0.0, 1.0] {
        let sx = |x: f64| m.0 + (x + turn - f.cx) * f.s;
        let sy = |y: f64| m.1 + (y - f.cy) * f.s;
        let b = [sx(x0), sy(y0), sx(x1), sy(y1)];
        if b[2] <= c[0] || b[0] >= c[2] || b[3] <= c[1] || b[1] >= c[3] {
            continue;
        }
        let mut pts: Vec<Pt> = Vec::new();
        for p in ring {
            let q = (sx(p.0), sy(p.1));
            if pts
                .last()
                .is_none_or(|l| (l.0 - q.0).abs() + (l.1 - q.1).abs() >= SAME)
            {
                pts.push(q);
            }
        }
        for (up, i, more) in [
            (false, 0, true),
            (false, 2, false),
            (true, 1, true),
            (true, 3, false),
        ] {
            let (Some(&lo), Some(&hi)) = (b.get(i), c.get(i)) else {
                continue;
            };
            if if more { lo < hi } else { lo > hi } {
                pts = cut_side(&pts, up, hi, more);
            }
        }
        if pts.len() < 3 {
            continue;
        }
        filled.push(out.len());
        out.push(poly(&pts, fill, 1.0));
        if border.is_empty() {
            continue;
        }
        // no border where the land is cut, nor along the 180th meridian and the pole
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        let edges = [sx(-turn), sx(1.0 - turn), sx(0.0), sx(1.0), c[0], c[2]];
        let pole = sy(world(0.0, -85.0).1);
        let hidden = |a: &Pt, b: &Pt| {
            edges.iter().any(|e| near(a.0, *e) && near(b.0, *e))
                || [c[1], c[3], pole].iter().any(|e| near(a.1, *e) && near(b.1, *e))
        };
        let mut run: Vec<Pt> = Vec::new();
        let mut push = |run: &mut Vec<Pt>| {
            if run.len() > 1 {
                out.push(Prim::Path {
                    points: run.iter().map(|p| (r2(p.0), r2(p.1))).collect(),
                    stroke: border.to_string(),
                    width: r2(width),
                    ink: Ink::Plain,
                });
            }
            run.clear();
        };
        for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            if hidden(a, b) {
                push(&mut run);
                continue;
            }
            if run.is_empty() {
                run.push(*a);
            }
            run.push(*b);
        }
        push(&mut run);
    }
    filled
}

/// The bounds between the steps of `values`: as many values in each, equal ones together.
fn bounds_of_steps(values: &[f64]) -> Vec<f64> {
    let mut l: Vec<f64> = values.to_vec();
    l.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for i in 1..STEPS {
        let Some(&v) = l.get(l.len() * i / STEPS) else {
            continue;
        };
        if l.first().is_some_and(|f| v > *f) && out.last().is_none_or(|b| v > *b) {
            out.push(v);
        }
    }
    out
}

/// The step of `v`: how many bounds it reaches.
fn step_of(bounds: &[f64], v: f64) -> usize {
    bounds.iter().filter(|b| v >= **b).count()
}

/// The colours of `n` steps of `c`, from the palest.
fn ramp(k: &Look, c: &str, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| {
            let at = if n < 2 { 3 } else { i * (STEPS - 1) / (n - 1) };
            match at {
                0 => mix(c, &k.surface, if k.night { 0.62 } else { 0.78 }),
                1 => mix(c, &k.surface, if k.night { 0.44 } else { 0.56 }),
                2 => mix(c, &k.surface, 0.32),
                3 => c.to_string(),
                _ => mix(c, if k.night { "#FFFFFF" } else { "#000000" }, 0.35),
            }
        })
        .collect()
}

/// The names of the steps between `bounds`; `short`: where each begins, for a narrow legend.
fn step_names(bounds: &[f64], short: bool, write: &dyn Fn(f64) -> String) -> Vec<String> {
    let (Some(first), Some(last)) = (bounds.first(), bounds.last()) else {
        return Vec::new();
    };
    let mut out = vec![format!("< {}", write(*first))];
    for b in bounds.windows(2) {
        if let [a, b] = b {
            out.push(if short {
                format!("≥ {}", write(*a))
            } else {
                format!("{} – {}", write(*a), write(*b))
            });
        }
    }
    out.push(format!("≥ {}", write(*last)));
    out
}

type Box4 = [f64; 4];

fn meet(a: &Box4, b: &Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The words over a map: none on another, none out of it.
struct Words<'a> {
    taken: Vec<Box4>,
    area: Box4,
    tl: &'a TextOpts,
    halo: String,
}

impl Words<'_> {
    fn size(&self) -> f64 {
        self.tl.set.size
    }

    /// The words' lines, a name and a value, and their width.
    fn lines(&self, name: &str, value: &str) -> (Vec<(String, u16)>, f64) {
        let size = self.size();
        let l: Vec<(String, u16)> = [(name, 600), (value, 400)]
            .into_iter()
            .map(|(s, weight)| (fit(s, size, 150.0), weight))
            .filter(|(s, _)| !s.is_empty())
            .collect();
        let wide = l.iter().fold(0.0f64, |a, (s, _)| a.max(super::est(s, size)));
        (l, wide)
    }

    fn free(&self, b: &Box4) -> bool {
        b[0] >= self.area[0]
            && b[1] >= self.area[1]
            && b[2] <= self.area[2]
            && b[3] <= self.area[3]
            && !self.taken.iter().any(|t| meet(t, b))
    }

    /// Writes `lines` beside the point `p`, `gap` pixels away, on the first side that is free.
    fn beside(&mut self, out: &mut Vec<Prim>, p: Pt, gap: f64, name: &str, value: &str) {
        let (lines, wide) = self.lines(name, value);
        let size = self.size();
        let high = lines.len() as f64 * size * 1.2;
        if lines.is_empty() {
            return;
        }
        for (anchor, x, y) in [
            ("start", p.0 + gap, p.1),
            ("end", p.0 - gap, p.1),
            ("middle", p.0, p.1 - gap - high / 2.0),
            ("middle", p.0, p.1 + gap + high / 2.0),
        ] {
            let left = match anchor {
                "start" => x,
                "end" => x - wide,
                _ => x - wide / 2.0,
            };
            let b = [left - 1.0, y - high / 2.0, left + wide + 1.0, y + high / 2.0];
            if self.free(&b) {
                let halo = self.halo.clone();
                self.write(out, &lines, (x, y), anchor, &self.tl.set.color.clone(), &halo);
                self.taken.push(b);
                return;
            }
        }
    }

    fn write(
        &self,
        out: &mut Vec<Prim>,
        lines: &[(String, u16)],
        (x, y): Pt,
        anchor: &'static str,
        ink: &str,
        halo: &str,
    ) {
        let size = self.size();
        for (i, (s, weight)) in lines.iter().enumerate() {
            let y = y + (i as f64 - (lines.len() as f64 - 1.0) / 2.0) * size * 1.2;
            let mut p = dressed(text_w(x, y, s.clone(), size, ink, anchor, 0.0, *weight), self.tl);
            if let Prim::Text { font, .. } = &mut p {
                font.halo = halo.to_string();
            }
            out.push(p);
        }
    }
}

/// Where a name is tried in its area, from the area's own point.
const NUDGES: [Pt; 9] = [
    (0.0, 0.0),
    (0.0, -10.0),
    (0.0, 10.0),
    (-12.0, 0.0),
    (12.0, 0.0),
    (-24.0, 0.0),
    (24.0, 0.0),
    (-12.0, 12.0),
    (12.0, 12.0),
];

/// Whether box `b` is in the polygon `ring`: its lines at the top, the middle and the foot, at nine
/// points each, so that a bay does not cut a name.
fn inside(ring: &[Pt], b: &Box4) -> bool {
    let holds = |x: f64, y: f64| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|(a, b)| (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0)
            .count()
            % 2
            == 1
    };
    (0..27).all(|i| {
        let (x, y) = (f64::from(i % 9) / 8.0, f64::from(i / 9) / 2.0);
        holds(b[0] + (b[2] - b[0]) * x, b[1] + (b[3] - b[1]) * y)
    })
}

/// The rows of a hit, as many as a click selects.
fn hit_of(m: &Mark, input: &Value) -> Value {
    let mut h = json!({"rows": m.rows, "value": m.value});
    if highlighted(input) && !m.lit {
        h["fade"] = json!(true);
    }
    h
}

fn first_row(m: &Mark) -> i64 {
    m.rows.first().and_then(|r| i64::try_from(*r).ok()).unwrap_or(-1)
}

/// The indices of `marks`, the largest value first.
fn largest(marks: &[Mark]) -> Vec<usize> {
    let mut l: Vec<usize> = (0..marks.len()).collect();
    let v = |i: &usize| marks.get(*i).map_or(0.0, |m| m.value);
    l.sort_by(|a, b| v(b).total_cmp(&v(a)).then(a.cmp(b)));
    l
}

/// The hexagon of the point (`x`, `y`), in hexagons of radius `r`: its column and its row.
fn hexagon(x: f64, y: f64, r: f64) -> (f64, f64) {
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
    // (no minus zero: one hexagon has one key)
    (a + 0.0, b + 0.0)
}

const SQRT3: f64 = 1.732_050_807_568_877_2;

/// The points of density in hexagons of radius `r`.
fn hexagons(marks: &[Mark], f: &Frame, r: f64, count: bool) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    let mut ix: HashMap<(i64, i64), usize> = HashMap::new();
    let m = f.mid();
    let origin = (f.cx * f.s, f.cy * f.s);
    for p in marks {
        let q = f.to(p.at);
        if !f.holds(q) {
            continue;
        }
        let (a, b) = hexagon(q.0 - m.0 + origin.0, q.1 - m.1 + origin.1, r);
        let i = *ix.entry((a as i64, b as i64)).or_insert_with(|| {
            out.push(Mark {
                rows: Vec::new(),
                value: 0.0,
                at: (
                    SQRT3 * r * (a + b / 2.0) - origin.0 + m.0,
                    1.5 * r * b - origin.1 + m.1,
                ),
                lit: false,
                ..p.clone()
            });
            out.len() - 1
        });
        if let Some(h) = out.get_mut(i) {
            h.rows.extend(&p.rows);
            h.value += if count { p.rows.len() as f64 } else { p.value };
            h.lit |= p.lit;
        }
    }
    out
}

/// Lays out `{rows: [[location, latitude, longitude, destination, legend, value]], names, meanings,
/// options, view, lang}` in a `w`×`h` visual, over the outlines the visual carries.
pub fn layout(input: &Value, w: f64, h: f64) -> Out {
    drawn(input, data(), w, h)
}

/// [`layout`] over the outlines `d`: the layer a map is drawn from, by the numbers of its places.
fn drawn(input: &Value, d: &MapData, w: f64, h: f64) -> Out {
    let mut out = Out::default();
    let o = options_of(input);
    let k = look_of(input);
    let lang = lang_of(input);
    let rows = rows_of(input, MAX_ROWS);
    if rows.is_empty() {
        out.cuts.nothing(false);
        return out;
    }
    let mut style = opt_enum(o, "mapStyle", STYLES, "light");
    // a style without the field it is about: bubbles, and the reader is told
    if style == "flows" && !named(input, DESTINATION) {
        out.cuts.add("Flows need a field in Destination", 1);
        style = "light";
    } else if style == "areas" && named(input, LATITUDE) && named(input, LONGITUDE) {
        out.cuts.add("Colored areas need a field in Location alone", 1);
        style = "light";
    }
    let sized = named(input, VALUE);
    let mut doubts = Doubts::default();
    let from = spots(input, &rows, &mut doubts);
    let to = if style == "flows" {
        placed(input, &rows, DESTINATION, &mut doubts)
    } else {
        Vec::new()
    };
    // the legend's groups
    let grouped = named(input, LEGEND) && matches!(style, "light" | "flows");
    let labels: Vec<String> = if grouped {
        rows.iter()
            .map(|r| cell_label(input, LEGEND, r.get(LEGEND)))
            .collect()
    } else {
        Vec::new()
    };
    let (group_of, more) = places_of(labels.iter().cloned(), MAX_GROUPS);
    let mut groups: Vec<String> = vec![String::new(); group_of.len().min(MAX_GROUPS)];
    for l in &labels {
        if let Some(g) = group_of.get(l).and_then(|i| groups.get_mut(*i))
            && g.is_empty()
        {
            g.clone_from(l);
        }
    }
    if let (true, Some(last)) = (more > 0, groups.last_mut()) {
        *last = crate::visual_words::word(lang, "Other").to_string();
    }
    let k = if grouped {
        k.led_by(groups.iter().map(String::as_str))
    } else {
        k
    };
    // the marks: the rows of one place (and destination, and group) together
    let mut marks: Vec<Mark> = Vec::new();
    let mut ix: HashMap<(Option<Place>, u64, u64, Option<Place>, usize), usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        let Some(s) = from.get(i).and_then(Option::as_ref) else {
            continue;
        };
        let t = to.get(i).and_then(Option::as_ref);
        if style == "flows" && t.is_none() {
            continue;
        }
        let group = labels.get(i).and_then(|l| group_of.get(l)).copied().unwrap_or(0);
        let key = (
            s.place,
            s.at.0.to_bits(),
            s.at.1.to_bits(),
            t.and_then(|t| t.place),
            group,
        );
        let n = if style == "density" {
            marks.len()
        } else {
            *ix.entry(key).or_insert(marks.len())
        };
        if n == marks.len() {
            let end = t.map_or(s.at, |t| {
                let dx = t.at.0 - s.at.0;
                (t.at.0 - (dx + 0.5).floor(), t.at.1)
            });
            marks.push(Mark {
                rows: Vec::new(),
                value: 0.0,
                at: s.at,
                place: s.place,
                to: end,
                group,
                name: if named(input, LOCATION) {
                    cell_label(input, LOCATION, r.get(LOCATION))
                } else {
                    String::new()
                },
                dest: if t.is_some() {
                    cell_label(input, DESTINATION, r.get(DESTINATION))
                } else {
                    String::new()
                },
                lit: false,
            });
        }
        if let Some(m) = marks.get_mut(n) {
            m.rows.push(i);
            m.value += cell_num(r.get(VALUE)).unwrap_or(0.0);
            m.lit |= hl_num(input, i).is_some();
        }
    }
    if matches!(style, "light" | "flows") {
        let all = marks.len();
        marks.retain(|m| m.value >= 0.0);
        out.cuts.add("Negative values not drawn: {0}", all - marks.len());
        if marks.is_empty() && all > 0 {
            out.cuts.nothing(true);
            return out;
        }
        let most = if style == "flows" { MAX_FLOWS } else { MAX_BUBBLES };
        if marks.len() > most {
            out.cuts.add(
                if style == "flows" {
                    "Smallest flows not drawn: {0}"
                } else {
                    "Smallest bubbles not drawn: {0}"
                },
                marks.len() - most,
            );
            let kept: BTreeSet<usize> = largest(&marks).into_iter().take(most).collect();
            let mut i = 0;
            marks.retain(|_| {
                i += 1;
                kept.contains(&(i - 1))
            });
        }
    }
    out.cuts.named("Places not found: {0}", doubts.missing);
    out.cuts.named("Places to check: {0}", doubts.guessed);
    let boxes: Vec<[f64; 4]> = marks
        .iter()
        .map(|m| {
            let b = bounds(d, m);
            if style != "flows" {
                return b;
            }
            // the two ends, and the height of the curve between them
            let top = (m.at.1 + m.to.1) / 2.0 - (m.to.0 - m.at.0) * BEND / 2.0;
            [
                m.at.0.min(m.to.0),
                m.at.1.min(m.to.1).min(top),
                m.at.0.max(m.to.0),
                m.at.1.max(m.to.1).max(top),
            ]
        })
        .collect();
    let most = marks.iter().fold(0.0f64, |a, m| a.max(m.value));
    let radius = opt_num(o, "bubbleSize", 10.0, 400.0, 100.0) / 100.0 * (w.min(h) * 0.07).clamp(5.0, 34.0);
    let short = w.min(h);
    let pad = match style {
        "light" if sized => (radius + 10.0).min(short * 0.18),
        "areas" => 10.0f64.min(short * 0.1),
        _ => 22.0f64.min(short * 0.12),
    };
    k.push_card(&mut out.prims, w, h);
    let color = opt_color(o, "markColor", &k.color(0));
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 24.0, k.value),
        &k.label,
    );
    let tg = text_in(input, "legend", k.name, &k.label);
    let write = |v: f64, most: f64| unit_text(&tl, v, most, lang, compact(v, None, lang));
    // the steps of colour of the areas and of the density
    let hex = opt_num(o, "hexSize", 4.0, 60.0, 12.0);
    let count = !sized || opt_enum(o, "densityBy", &["sum", "count"], "sum") == "count";
    let values: Vec<f64> = match style {
        "areas" if sized => marks.iter().map(|m| m.value).collect(),
        "density" => {
            let f = frame(input, &boxes, (0.0, 0.0, w, h), pad);
            hexagons(&marks, &f, hex, count).iter().map(|m| m.value).collect()
        }
        _ => Vec::new(),
    };
    let steps = bounds_of_steps(&values);
    let greatest = values.iter().fold(0.0f64, |a, v| a.max(v.abs()));
    let shades = ramp(&k, &color, steps.len() + 1);
    // the legend: the groups' colours, or the steps'
    let (names, colors) = if grouped {
        let colors = (0..groups.len())
            .map(|i| {
                if more > 0 && i + 1 == groups.len() {
                    other_ink(&k)
                } else {
                    k.color(i)
                }
            })
            .collect();
        (groups, colors)
    } else {
        let names = |short| step_names(&steps, short, &|v| write(v, greatest));
        let long = names(false);
        let row = long
            .iter()
            .fold(2.0 * PAD, |a, n| a + super::est(n, tg.set.size) + 28.0);
        (if row > w { names(true) } else { long }, shades.clone())
    };
    let place = legend_place(input, "Top", w, h);
    let title = legend_title(input, if grouped { LEGEND } else { VALUE });
    let show = tg.shown(true) && !place.is_empty() && !names.is_empty();
    let shape = if grouped { Key::Disc } else { Key::Bar };
    let steps_n = names.len();
    let ink = |i: usize| {
        if grouped {
            Ink::Shape(i)
        } else if style == "density" {
            Ink::Size((i + 1) as f64 / steps_n as f64)
        } else {
            Ink::Hatch(steps_n - 1 - i)
        }
    };
    let (mut ax, mut ay, mut aw, mut ah) = (0.0, 0.0, w, h);
    if show {
        let side = legend_aside(
            &mut out,
            &k,
            place,
            &title,
            &names,
            &colors,
            (w, h),
            &tg,
            shape,
            &ink,
        );
        aw -= side;
        // (the map moves itself: the views of the reader count from its place)
        ax = out.moved.take().map_or(0.0, |(_, by)| by);
        if side == 0.0 {
            let row = legend_row(&k, &tg);
            let y = if place == "Bottom" {
                legend_foot(&k, &tg, h)
            } else {
                PAD + 4.0
            };
            legend(
                &mut out,
                input,
                &k,
                &title,
                &names,
                &colors,
                PAD,
                y,
                w - PAD,
                &tg,
                shape,
                &ink,
            );
            ah -= row;
            if place != "Bottom" {
                ay = row;
            }
        }
    }
    if aw < 24.0 || ah < 24.0 {
        return out;
    }
    let f = frame(input, &boxes, (ax, ay, aw, ah), pad);
    let from_prim = out.prims.len();
    // the sea and the land
    let sea = opt_color(o, "seaColor", "");
    if !sea.is_empty() {
        out.prims.push(super::plot_rect(ax, ay, aw, ah, &sea, 1.0));
    }
    let under = if sea.is_empty() { k.surface.clone() } else { sea };
    let ground = opt_color(
        o,
        "landColor",
        &mix(&k.surface, &k.text, if k.night { 0.14 } else { 0.13 }),
    );
    let border = opt_color(o, "borderColor", &under);
    let mut words = Words {
        taken: Vec::new(),
        area: [ax + 2.0, ay + 2.0, ax + aw - 2.0, ay + ah - 2.0],
        tl: &tl,
        halo: mix(&k.surface, &ground, 0.5),
    };
    let named_on = tl.shown(opt_bool(o, "showLabels", true));
    let valued = sized && opt_bool(o, "showValues", true);
    let most_labels = opt_num(
        o,
        "labelCount",
        0.0,
        200.0,
        (2.0 + (aw * ah / 16_000.0).floor()).min(16.0),
    ) as usize;
    // the buttons keep their corner free of words
    let buttons =
        opt_bool(o, "zoomButtons", true) && !opt_bool(o, "still", false) && aw >= 150.0 && ah >= 110.0;
    let bx = ax + aw - BUTTON - 6.0;
    let by = ay + ah - 3.0 * BUTTON - 10.0;
    if buttons {
        words.taken.push([bx - 2.0, by - 2.0, ax + aw, ay + ah]);
    }
    // the areas by their place, in the land they colour
    let of_place: HashMap<Place, usize> = if style == "areas" {
        marks
            .iter()
            .enumerate()
            .filter_map(|(i, m)| Some((m.place?, i)))
            .collect()
    } else {
        HashMap::new()
    };
    let shade = |i: usize| -> String {
        let v = marks.get(i).map_or(0.0, |m| m.value);
        shades.get(step_of(&steps, v)).cloned().unwrap_or_default()
    };
    // the marks that have an area drawn: its primitives
    let mut areas: Vec<Vec<usize>> = vec![Vec::new(); if style == "areas" { marks.len() } else { 0 }];
    let mut painted = |prims: &mut Vec<Prim>, place: Option<Place>, ring: &[Pt], width: f64| {
        let i = place.and_then(|p| of_place.get(&p)).copied();
        let fill = i.map_or_else(|| ground.clone(), shade);
        let done = land(prims, &f, ring, &fill, &border, width);
        if let Some(i) = i {
            let step = marks.get(i).map_or(0, |m| step_of(&steps, m.value));
            for p in &done {
                if let Some(Prim::Poly { ink, .. }) = prims.get_mut(*p) {
                    *ink = Ink::Hatch(steps.len().saturating_sub(step));
                }
            }
            if let Some(l) = areas.get_mut(i) {
                l.extend(done);
            }
        }
    };
    // a continent fills its countries
    let continent = |n: usize| -> Option<Place> {
        let own = regions().nations.get(n)?;
        (0..8).map(Place::Continent).find(|p| {
            matches!(p, Place::Continent(c) if of_place.contains_key(p)
                    && crate::continents::holds(*c, own, own.label))
        })
    };
    for (n, ring) in if f.near() { &d.near } else { &d.world } {
        let country = Place::Country(*n);
        let place = if of_place.contains_key(&country) {
            Some(country)
        } else {
            continent(*n)
        };
        painted(&mut out.prims, place, ring, 0.7);
    }
    // the countries whose regions are coloured: all their regions of that level
    let mut levels: Vec<(usize, u8)> = Vec::new();
    for p in marks.iter().filter_map(|m| m.place) {
        if let (true, Place::Region(i)) = (style == "areas", p)
            && let Some(r) = regions().regions.get(i)
            && !levels.contains(&(r.nation, r.level))
        {
            levels.push((r.nation, r.level));
        }
    }
    levels.sort_unstable();
    for (at, (nation, level)) in levels.iter().enumerate() {
        // regions within others already drawn: those of the data alone
        let over = at > 0 && levels.get(at - 1).is_some_and(|l| l.0 == *nation);
        let mut list: Vec<(f64, usize, Vec<Pt>)> = Vec::new();
        for i in regions().siblings(*nation, *level) {
            if over && !of_place.contains_key(&Place::Region(i)) {
                continue;
            }
            for ring in d.regions.get(i).map_or(&[][..], |a| a.rings.as_slice()) {
                let ring = ring_of(&d.arcs, ring);
                let turn: f64 = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
                    .sum();
                list.push((turn.abs(), i, ring));
            }
        }
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, i, ring) in &list {
            painted(&mut out.prims, Some(Place::Region(*i)), ring, 0.5);
        }
    }
    let label_value = |m: &Mark| {
        if valued {
            write(m.value, most)
        } else {
            String::new()
        }
    };
    match style {
        "flows" => flows(
            &mut out,
            input,
            &k,
            &marks,
            &f,
            &colors,
            grouped,
            &mut words,
            (named_on, most_labels),
        ),
        "areas" => {
            for i in largest(&marks) {
                let Some(m) = marks.get(i) else { continue };
                let p = f.to(m.at);
                let fill = shade(i);
                let mut extra = hit_of(m, input);
                match areas.get(i).filter(|l| !l.is_empty()) {
                    Some(l) => {
                        extra["more"] = json!(l.iter().skip(1).collect::<Vec<_>>());
                        // the name inside, where the area holds it
                        let widest = l
                            .iter()
                            .filter_map(|p| match out.prims.get(*p) {
                                Some(Prim::Poly { points, .. }) => Some(points),
                                _ => None,
                            })
                            .max_by_key(|p| p.len());
                        if let (true, Some(ring)) = (named_on, widest) {
                            let value = label_value(m);
                            let tries = [value.as_str(), ""]
                                .into_iter()
                                .flat_map(|v| NUDGES.into_iter().map(move |n| (v, n)));
                            for (value, by) in tries {
                                let (lines, wide) = words.lines(&m.name, value);
                                let high = lines.len() as f64 * words.size() * 1.2;
                                let p = (p.0 + by.0, p.1 + by.1);
                                let b = [
                                    p.0 - wide / 2.0,
                                    p.1 - high / 2.0,
                                    p.0 + wide / 2.0,
                                    p.1 + high / 2.0,
                                ];
                                // (a name is not cut to fit)
                                let cut = lines
                                    .first()
                                    .is_none_or(|l| width_units(&l.0) != width_units(&m.name));
                                if !cut && inside(ring, &b) && words.free(&b) {
                                    words.taken.push(b);
                                    let ink = k.on(&fill, &fill);
                                    words.write(&mut out.prims, &lines, p, "middle", &ink, "");
                                    break;
                                }
                            }
                        }
                        let first = l.first().copied().unwrap_or(0);
                        out.hit_at(first_row(m), first, extra);
                    }
                    // a town, or a place too small to be seen: a point of its colour
                    None if f.holds(p) => {
                        out.hit(first_row(m), extra);
                        let mut c = circle(p.0, p.1, 5.0, &fill, 1.0);
                        edge(&mut c, &under, 1.0);
                        out.prims
                            .push(c.inked(Ink::Hatch(steps.len().saturating_sub(step_of(&steps, m.value)))));
                    }
                    None => {}
                }
            }
        }
        "density" => {
            for m in hexagons(&marks, &f, hex, count) {
                let step = step_of(&steps, m.value);
                let r = hex * 0.95;
                let pts: Vec<Pt> = [
                    (0.0, -1.0),
                    (0.5, -0.5),
                    (0.5, 0.5),
                    (0.0, 1.0),
                    (-0.5, 0.5),
                    (-0.5, -0.5),
                ]
                .iter()
                .map(|(x, y)| (m.at.0 + x * SQRT3 * r, m.at.1 + y * r))
                .collect();
                let mut extra = hit_of(&m, input);
                extra["n"] = json!(m.rows.len());
                out.hit(first_row(&m), extra);
                out.prims.push(
                    poly(&pts, shades.get(step).map_or("", String::as_str), 0.92)
                        .inked(Ink::Size((step + 1) as f64 / (steps.len() + 1) as f64)),
                );
            }
        }
        _ => {
            let order = largest(&marks);
            let opacity = opt_num(o, "bubbleOpacity", 0.0, 100.0, if k.night { 45.0 } else { 30.0 }) / 100.0;
            let size = |m: &Mark| {
                if !sized || most <= 0.0 {
                    5.0
                } else {
                    (radius * (m.value / most).sqrt()).max(2.5)
                }
            };
            let paint = |m: &Mark| {
                if grouped {
                    colors.get(m.group).cloned().unwrap_or_default()
                } else {
                    color.clone()
                }
            };
            for i in &order {
                let Some(m) = marks.get(*i) else { continue };
                let p = f.to(m.at);
                if !f.holds(p) {
                    continue;
                }
                let c = paint(m);
                out.hit(first_row(m), hit_of(m, input));
                let mut b = circle(p.0, p.1, size(m), &c, r2(opacity));
                edge(&mut b, &c, 1.0);
                out.prims
                    .push(b.inked(if grouped { Ink::Shape(m.group) } else { Ink::Plain }));
                out.prims.push(circle(p.0, p.1, 1.8, &c, 1.0));
            }
            if named_on {
                let in_view: Vec<&Mark> = order
                    .iter()
                    .filter_map(|i| marks.get(*i))
                    .filter(|m| f.holds(f.to(m.at)))
                    .collect();
                // the points of the largest stay in sight
                for m in in_view.iter().take(4 * most_labels) {
                    let p = f.to(m.at);
                    words.taken.push([p.0 - 2.5, p.1 - 2.5, p.0 + 2.5, p.1 + 2.5]);
                }
                for m in in_view.into_iter().take(most_labels) {
                    words.beside(
                        &mut out.prims,
                        f.to(m.at),
                        size(m) + 3.0,
                        &m.name,
                        &label_value(m),
                    );
                }
            }
        }
    }
    if buttons {
        draw_buttons(&mut out, &k, bx, by, f.whole);
    }
    out.kept.push(Kept {
        from: from_prim,
        to: out.prims.len(),
        cx: f.mid().0,
    });
    out.view = Some(View {
        x: (f.cx * UNIT + 0.5).floor(),
        y: (f.cy * UNIT + 0.5).floor(),
        side: f.s,
        least: f.least,
        most: MOST_SIDE.max(f.least),
        area: [r2(ax), r2(ay), r2(aw), r2(ah)],
        whole: f.whole,
    });
    out
}

/// Gives circle `p` an edge.
fn edge(p: &mut Prim, color: &str, width: f64) {
    if let Prim::Circle { deco, .. } = p {
        deco.stroke = color.to_string();
        deco.sw = width;
    }
}

/// The curves from the origins to the destinations, a colour turning into the other along each.
#[allow(clippy::too_many_arguments)]
fn flows(
    out: &mut Out,
    input: &Value,
    k: &Look,
    marks: &[Mark],
    f: &Frame,
    colors: &[String],
    grouped: bool,
    words: &mut Words<'_>,
    (named_on, most_labels): (bool, usize),
) {
    let o = options_of(input);
    let widest = opt_num(o, "flowWidth", 1.0, 40.0, 7.0);
    let most = marks.iter().fold(0.0f64, |a, m| a.max(m.value));
    let ends = |m: &Mark| {
        if grouped {
            let c = colors.get(m.group).cloned().unwrap_or_default();
            (mix(&c, &k.surface, 0.55), c)
        } else {
            (
                opt_color(o, "originColor", &k.color(0)),
                opt_color(o, "destinationColor", &k.color(1)),
            )
        }
    };
    // where a flow starts and ends on screen
    let place = |m: &Mark| {
        let a = f.to(m.at);
        (a, (a.0 + (m.to.0 - m.at.0) * f.s, a.1 + (m.to.1 - m.at.1) * f.s))
    };
    let order = largest(marks);
    // the smallest first: the largest are drawn over them
    for i in order.iter().rev() {
        let Some(m) = marks.get(*i) else { continue };
        let (a, b) = place(m);
        let wide = if most > 0.0 {
            (widest * m.value / most).max(1.0)
        } else {
            1.5
        };
        let (c0, c1) = ends(m);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let c = ((a.0 + b.0) / 2.0 + dy * BEND, (a.1 + b.1) / 2.0 - dx * BEND);
        let pts: Vec<Pt> = (0..=PIECES)
            .map(|i| {
                let t = i as f64 / PIECES as f64;
                let u = 1.0 - t;
                (
                    u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0,
                    u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1,
                )
            })
            .collect();
        // what takes the pointer and the focus: a faint band along the whole curve
        let half = wide / 2.0 + 2.5;
        let mut band: Vec<Pt> = Vec::new();
        let mut back: Vec<Pt> = Vec::new();
        for (i, p) in pts.iter().enumerate() {
            let q = pts.get(i.saturating_sub(1)).copied().unwrap_or(*p);
            let r = pts.get(i + 1).copied().unwrap_or(*p);
            let (tx, ty) = (r.0 - q.0, r.1 - q.1);
            let long = (tx * tx + ty * ty).sqrt();
            let (nx, ny) = if long > 1e-9 {
                (-ty / long * half, tx / long * half)
            } else {
                (0.0, half)
            };
            band.push((p.0 + nx, p.1 + ny));
            back.push((p.0 - nx, p.1 - ny));
        }
        band.extend(back.into_iter().rev());
        let [x0, y0, x1, y1] = f.cut();
        for (up, at, more) in [
            (false, x0, true),
            (false, x1, false),
            (true, y0, true),
            (true, y1, false),
        ] {
            band = cut_side(&band, up, at, more);
        }
        if band.len() < 3 {
            continue;
        }
        let first = out.prims.len();
        out.prims.push(poly(&band, &c1, 0.12));
        for (i, s) in pts.windows(2).enumerate() {
            let [p, q] = s else { continue };
            if !(f.holds(*p) && f.holds(*q)) {
                continue;
            }
            out.prims.push(Prim::Path {
                points: vec![(r2(p.0), r2(p.1)), (r2(q.0), r2(q.1))],
                stroke: mix(&c0, &c1, (i as f64 + 0.5) / PIECES as f64),
                width: r2(wide),
                ink: Ink::Plain,
            });
        }
        for (p, c) in [(a, &c0), (b, &c1)] {
            if f.holds(p) {
                let mut dot = circle(p.0, p.1, 3.0, c, 1.0);
                edge(&mut dot, &k.surface, 1.0);
                out.prims.push(dot);
            }
        }
        let mut extra = hit_of(m, input);
        extra["more"] = json!((first + 1..out.prims.len()).collect::<Vec<_>>());
        out.hit_at(first_row(m), first, extra);
    }
    if !named_on {
        return;
    }
    let mut said: HashSet<&str> = HashSet::new();
    for m in order.iter().filter_map(|i| marks.get(*i)) {
        let (a, b) = place(m);
        for (p, name) in [(a, m.name.as_str()), (b, m.dest.as_str())] {
            if said.len() < most_labels && f.holds(p) && !name.is_empty() && said.insert(name) {
                words.beside(&mut out.prims, p, 6.0, name, "");
            }
        }
    }
}

/// The buttons over a map: nearer, farther, and back to the whole once it was moved.
fn draw_buttons(out: &mut Out, k: &Look, x: f64, y: f64, whole: bool) {
    let c = BUTTON / 2.0;
    for (i, act) in ["whole", "in", "out"].into_iter().enumerate() {
        if act == "whole" && whole {
            continue;
        }
        let y = y + i as f64 * (BUTTON + 2.0);
        out.hit(-1, json!({"act": act}));
        let mut b = rect(x, y, BUTTON, BUTTON, &k.surface, 0.92);
        if let Prim::Rect { deco, .. } = &mut b {
            deco.rx = if k.rounded { 4.0 } else { 0.0 };
            deco.stroke = crate::look::mix(&k.text, &k.surface, 0.4);
            deco.sw = 1.0;
        }
        out.prims.push(b.inked(Ink::Empty));
        let (mx, my) = (x + c, y + c);
        let mut stroke = |x1: f64, y1: f64, x2: f64, y2: f64| {
            out.prims
                .push(line(mx + x1, my + y1, mx + x2, my + y2, &k.label, 1.5));
        };
        if act == "whole" {
            // the four corners of a frame
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                stroke(sx * 5.0, sy * 5.0, sx * 1.5, sy * 5.0);
                stroke(sx * 5.0, sy * 5.0, sx * 5.0, sy * 1.5);
            }
            continue;
        }
        stroke(-5.0, 0.0, 5.0, 0.0);
        if act == "in" {
            stroke(0.0, -5.0, 0.0, 5.0);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// In a report (report.render, PDF export, the app)
// ---------------------------------------------------------------------------------------------

/// What the layout reads besides the data: the columns' data categories, the view the reader moved
/// the map to, and whether there is a reader.
pub(super) fn add_input(input: &mut Value, ds: &crate::data::Dataset, ctx: &crate::data::Ctx<'_>) {
    input["meanings"] = super::roles("map")
        .iter()
        .map(|r| {
            crate::own_hits::role_col(ds, r)
                .and_then(|c| ds.cols.get(c))
                .map_or("", |c| c.place.category())
        })
        .collect();
    let keys = crate::hits::map_keys(&ctx.ix.page_visual().1);
    let held: Vec<usize> = keys.iter().filter_map(|k| ctx.scroll.get(k).copied()).collect();
    if held.len() == keys.len() && !ctx.ix.in_panel() {
        input["view"] = json!(held);
    }
    if !input["options"].is_object() {
        input["options"] = json!({});
    }
    // a file has no button to press
    input["options"]["still"] = json!(!ctx.ix.on());
}

/// What each mark selects and says, as map_visual.ts `point` does.
pub(super) fn targets(
    out: &Out,
    ds: &crate::data::Dataset,
    ctx: &crate::data::Ctx<'_>,
) -> Vec<crate::own_hits::Target> {
    use crate::own_hits::{Target, num_text, role_col, tip_line, word};
    let whole = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let list = |h: &Value, k: &str| -> Vec<usize> {
        let l = h.get(k).and_then(Value::as_array);
        l.into_iter().flatten().filter_map(whole).collect()
    };
    let value = role_col(ds, "value");
    out.hits
        .iter()
        .filter_map(|h| {
            let mut prims = vec![h.get("prim").and_then(whole)?];
            h.get("rows")?;
            let rows = list(h, "rows");
            let row = rows.first().copied()?;
            prims.extend(list(h, "more"));
            let mut tip = Vec::new();
            if let Some(n) = h.get("n").and_then(Value::as_f64) {
                tip.push((word(ctx, "Points"), num_text(ds, None, n, ctx)));
            } else {
                for role in ["location", "destination", "legend", "latitude", "longitude"] {
                    // (a position is said where nothing names it)
                    if tip.is_empty() || !matches!(role, "latitude" | "longitude") {
                        tip.extend(tip_line(ds, role_col(ds, role), row, ctx));
                    }
                }
            }
            if let Some(c) = value.and_then(|c| ds.cols.get(c)) {
                let v = h.get("value").and_then(Value::as_f64).unwrap_or(f64::NAN);
                if rows.len() == 1 {
                    tip.extend(tip_line(ds, value, row, ctx));
                } else {
                    tip.push((c.name.clone(), num_text(ds, value, v, ctx)));
                }
            }
            if rows.len() == 1 {
                tip.extend(super::tooltip_lines(ds, row, ctx));
            }
            Some(Target {
                rows,
                prims,
                tip,
                faded: h.get("fade").and_then(Value::as_bool) == Some(true),
                ..Target::default()
            })
        })
        .collect()
}

/// Records the map and its buttons for the app, which moves it (`crates/ui/src/map_moves.rs`), and
/// says that the detailed outlines are still to come.
pub(super) fn region(cv: &mut crate::canvas::Canvas, out: &Out, ctx: &crate::data::Ctx<'_>) {
    use crate::hits::HitShape;
    let Some(v) = &out.view else { return };
    let [x, y, ..] = v.area.map(|n| n as f32);
    if let Some(words) = crate::maps::details_missing(ctx.own_lang.starts_with("fr")) {
        let t = crate::canvas::Text::new(words, crate::charts::font(ctx, 11.0), ctx.fg2);
        cv.text(ctx.fonts, &t, x + 8.0, y + 12.0);
    }
    if ctx.ix.in_panel() {
        return;
    }
    let mut view = v.json();
    for h in &out.hits {
        let prim = h
            .get("prim")
            .and_then(Value::as_u64)
            .and_then(|p| usize::try_from(p).ok());
        if let (Some(act), Some(Prim::Rect { x, y, w, h, .. })) = (
            h.get("act").and_then(Value::as_str),
            prim.and_then(|p| out.prims.get(p)),
        ) {
            view["buttons"][act] = json!([x, y, w, h]);
        }
    }
    // (a corner alone: what is under the pointer on the map is the data's)
    let shape = HitShape::Rect { x, y, w: 1.0, h: 1.0 };
    cv.hit(ctx.ix.hit(shape, ctx.ix.menu("map_view", view), Vec::new()));
}

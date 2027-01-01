//! What the BIcraft Map draws and looks places up in (docs/formats/chart-pack.md "Map"): the
//! outlines of the bundled Natural Earth files ([`crate::geo`], [`crate::regions`]), made lighter
//! once per process, and the text that carries them, with the names of the places, inside the
//! packaged visual ([`packed`]). Both drawers read the same whole hundredths of a degree.
//!
//! Role: render map-visual

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::OnceLock;

use crate::continents;
use crate::geo::{self, bounds_of};
use crate::geonames::{SMALLER, postals};
use crate::regions::{Regions, crosses, regions};
use crate::towns::towns;

/// How far a border is moved at most when it is made lighter, in hundredths of a degree.
const TOLERANCE: f64 = 4.0;
/// Twice the area, in the same unit squared, under which an island is left out beside a larger land.
const ISLAND: i64 = 200;

/// A point in the world's square: Web Mercator, both ways from 0 to 1.
pub(super) type Pt = (f64, f64);
/// Longitude and latitude in hundredths of a degree.
pub(super) type Raw = (i32, i32);

/// An area's outline: the numbers of [`MapData::arcs`] (`!n`: backwards) of each outer ring.
#[derive(Debug, Default)]
pub(super) struct Area {
    pub rings: Vec<Vec<i32>>,
    /// The bounds of its main land (longitude and latitude, hundredths of a degree); none: a place
    /// without an outline.
    pub main: Option<(Raw, Raw)>,
}

/// The outlines.
#[derive(Debug, Default)]
pub(super) struct MapData {
    /// The world seen whole, the largest land first: the country's index in `regions().nations`
    /// and an outer ring.
    pub world: Vec<(usize, Vec<Pt>)>,
    /// The borders of the detailed outlines.
    pub arcs: Vec<Vec<Pt>>,
    /// By the index of `regions().nations`, and of `regions().regions`.
    pub nations: Vec<Area>,
    pub regions: Vec<Area>,
    /// The countries seen from nearby, drawn from the borders of their regions, as `world` is.
    pub near: Vec<(usize, Vec<Pt>)>,
    /// The same outlines in degrees, for the plans of the world that are not drawn from its square.
    pub world_raw: Vec<(usize, Vec<Raw>)>,
    pub arcs_raw: Vec<Vec<Raw>>,
    pub near_raw: Vec<(usize, Vec<Raw>)>,
}

/// `ln`, computed alike by both drawers (map.ts `ln`).
fn ln(x: f64) -> f64 {
    let (mut q, mut k) = (x, 0.0);
    while q > 1.5 {
        q /= 2.0;
        k += 1.0;
    }
    while q < 0.75 {
        q *= 2.0;
        k -= 1.0;
    }
    let z = (q - 1.0) / (q + 1.0);
    let (mut term, mut sum) = (z, 0.0);
    for i in 0..12 {
        sum += term / (2.0 * f64::from(i) + 1.0);
        term *= z * z;
    }
    2.0 * sum + k * std::f64::consts::LN_2
}

/// A sine for angles up to a right one, computed alike by both drawers.
pub(super) fn sin(r: f64) -> f64 {
    let (mut term, mut sum) = (r, 0.0);
    for i in 0..12 {
        sum += term;
        let n = 2.0 * f64::from(i) + 2.0;
        term = -term * r * r / (n * (n + 1.0));
    }
    sum
}

/// The place of (`lon`, `lat`) in the world's square, latitudes kept within 85° (map.ts `world`).
pub(super) fn world(lon: f64, lat: f64) -> Pt {
    let s = sin(lat.clamp(-85.0, 85.0) * std::f64::consts::PI / 180.0);
    (
        (lon + 180.0) / 360.0,
        0.5 - ln((1.0 + s) / (1.0 - s)) / (4.0 * std::f64::consts::PI),
    )
}

pub(super) fn at(p: Raw) -> Pt {
    world(f64::from(p.0) / 100.0, f64::from(p.1) / 100.0)
}

fn raw(p: &(f64, f64)) -> Raw {
    ((p.0 * 100.0).round() as i32, (p.1 * 100.0).round() as i32)
}

/// The points of border `p` that keep it within [`TOLERANCE`] of its shape, its ends kept.
fn lighter(p: &[Raw]) -> Vec<Raw> {
    let mut keep = vec![false; p.len()];
    for end in [0, p.len().saturating_sub(1)] {
        if let Some(k) = keep.get_mut(end) {
            *k = true;
        }
    }
    let mut todo = vec![(0, p.len().saturating_sub(1))];
    while let Some((a, b)) = todo.pop() {
        let (Some(from), Some(to)) = (p.get(a), p.get(b)) else {
            continue;
        };
        // (a degree of longitude is shorter away from the equator)
        let c = (f64::from(from.1) / 100.0).to_radians().cos();
        let away = |q: &Raw| {
            (
                (f64::from(q.0) - f64::from(from.0)) * c,
                f64::from(q.1) - f64::from(from.1),
            )
        };
        let (dx, dy) = away(to);
        let long = dx * dx + dy * dy;
        let mut far = (0.0, None);
        for (i, q) in p.iter().enumerate().take(b).skip(a + 1) {
            let (x, y) = away(q);
            let t = if long > 0.0 {
                ((x * dx + y * dy) / long).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (x, y) = (x - t * dx, y - t * dy);
            let d = x * x + y * y;
            if d > far.0 {
                far = (d, Some(i));
            }
        }
        if let (d, Some(i)) = far
            && d > TOLERANCE * TOLERANCE
        {
            if let Some(k) = keep.get_mut(i) {
                *k = true;
            }
            todo.push((a, i));
            todo.push((i, b));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// The points of a ring of borders, not closed.
pub(super) fn ring_of<T: Copy>(arcs: &[Vec<T>], ring: &[i32]) -> Vec<T> {
    let mut out: Vec<T> = Vec::new();
    for &a in ring {
        let Some(pts) = usize::try_from(if a < 0 { !a } else { a })
            .ok()
            .and_then(|n| arcs.get(n))
        else {
            continue;
        };
        // a border starts where the one before ends
        out.pop();
        if a < 0 {
            out.extend(pts.iter().rev());
        } else {
            out.extend(pts);
        }
    }
    out.pop();
    out
}

/// Twice the area of a ring, its sign the way round.
fn turn(ring: &[Raw]) -> i64 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| i64::from(a.0) * i64::from(b.1) - i64::from(b.0) * i64::from(a.1))
        .sum()
}

/// The area of `rings`: its outer rings, the largest first, without the small islands.
fn area_of(arcs: &[Vec<Raw>], rings: Vec<Vec<i32>>) -> Area {
    let mut sized: Vec<(i64, Vec<i32>)> = rings
        .into_iter()
        .map(|r| (turn(&ring_of(arcs, &r)), r))
        .filter(|(t, _)| *t != 0)
        .collect();
    sized.sort_by_key(|(t, _)| std::cmp::Reverse(t.abs()));
    // the holes go the other way round than the largest ring
    let way = sized.first().map_or(0, |(t, _)| t.signum());
    let largest = sized.first().map_or(0, |(t, _)| t.abs());
    sized.retain(|(t, _)| t.signum() == way && (t.abs() >= ISLAND || t.abs() == largest));
    let main = sized.first().and_then(|(_, r)| bounds(&ring_of(arcs, r)));
    Area {
        rings: sized.into_iter().map(|(_, r)| r).collect(),
        main,
    }
}

fn bounds(ring: &[Raw]) -> Option<(Raw, Raw)> {
    let xs = || ring.iter().map(|p| p.0);
    let ys = || ring.iter().map(|p| p.1);
    Some(((xs().min()?, ys().min()?), (xs().max()?, ys().max()?)))
}

/// The rings of a country from the borders of its regions, each with how many more times it is
/// followed forwards than backwards: those that are not between two of its regions, end to end.
fn stitched(arcs: &[Vec<Raw>], used: &BTreeMap<i32, i32>) -> Vec<Vec<i32>> {
    let end = |a: i32, last: bool| {
        let pts = arcs.get(usize::try_from(if a < 0 { !a } else { a }).ok()?)?;
        if last == (a < 0) { pts.first() } else { pts.last() }.copied()
    };
    let mut edge: Vec<i32> = Vec::new();
    for (&a, &n) in used {
        edge.extend((0..n.unsigned_abs().min(8)).map(|_| if n < 0 { !a } else { a }));
    }
    let mut from: HashMap<Raw, Vec<i32>> = HashMap::new();
    for &a in edge.iter().rev() {
        if let Some(p) = end(a, false) {
            from.entry(p).or_default().push(a);
        }
    }
    let mut out = Vec::new();
    for &first in &edge {
        let Some(start) = end(first, false) else { continue };
        let mut at = start;
        let mut ring = Vec::new();
        while let Some(a) = from.get_mut(&at).and_then(Vec::pop) {
            ring.push(a);
            let Some(next) = end(a, true) else { break };
            at = next;
            if at == start {
                break;
            }
        }
        if !ring.is_empty() && at == start {
            out.push(ring);
        }
    }
    out
}

fn build(all: &Regions) -> MapData {
    let mut world_raw: Vec<(i64, usize, Vec<Raw>)> = Vec::new();
    let mut mains: HashMap<usize, (Raw, Raw)> = HashMap::new();
    for (i, n) in all.nations.iter().enumerate() {
        let Some(c) = n.outline().and_then(|c| geo::countries().get(c)) else {
            continue;
        };
        for ring in c.polygons.iter().filter_map(|p| p.first()) {
            let ring: Vec<Raw> = ring.iter().map(raw).collect();
            world_raw.push((turn(&ring).abs(), i, ring));
        }
        if let Some(b) = c.main_bounds() {
            mains.insert(i, (raw(&(b.0, b.1)), raw(&(b.2, b.3))));
        }
    }
    world_raw.sort_by_key(|(t, i, _)| (std::cmp::Reverse(*t), *i));
    let arcs_raw: Vec<Vec<Raw>> = all
        .all_borders()
        .iter()
        .map(|b| lighter(&b.iter().map(raw).collect::<Vec<_>>()))
        .collect();
    let mut used: Vec<BTreeMap<i32, i32>> = vec![BTreeMap::new(); all.nations.len()];
    let regions: Vec<Area> = all
        .regions
        .iter()
        .map(|r| {
            let rings: Vec<Vec<i32>> = r
                .borders()
                .map(|ring| {
                    ring.into_iter()
                        .filter_map(|(n, back)| {
                            let n = i32::try_from(n).ok()?;
                            Some(if back { !n } else { n })
                        })
                        .collect()
                })
                .collect();
            if let (2, Some(u)) = (r.level, used.get_mut(r.nation)) {
                for &a in rings.iter().flatten() {
                    *u.entry(if a < 0 { !a } else { a }).or_insert(0) += if a < 0 { -1 } else { 1 };
                }
            }
            area_of(&arcs_raw, rings)
        })
        .collect();
    let nations: Vec<Area> = used
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let mut a = area_of(&arcs_raw, stitched(&arcs_raw, u));
            a.main = mains.get(&i).copied().or(a.main);
            a
        })
        .collect();
    // the largest land first, as the world's
    let mut near: Vec<(i64, usize, Vec<Raw>)> = Vec::new();
    for (i, a) in nations.iter().enumerate() {
        for r in &a.rings {
            let r = ring_of(&arcs_raw, r);
            near.push((turn(&r).abs(), i, r));
        }
    }
    near.sort_by_key(|(t, i, _)| (std::cmp::Reverse(*t), *i));
    let project = |r: &Vec<Raw>| r.iter().map(|p| at(*p)).collect::<Vec<Pt>>();
    MapData {
        world: world_raw.iter().map(|(_, i, r)| (*i, project(r))).collect(),
        arcs: arcs_raw.iter().map(project).collect(),
        near: near.iter().map(|(_, i, r)| (*i, project(r))).collect(),
        nations,
        regions,
        world_raw: world_raw.into_iter().map(|(_, i, r)| (i, r)).collect(),
        arcs_raw,
        near_raw: near.into_iter().map(|(_, i, r)| (i, r)).collect(),
    }
}

/// The outlines; in the browser, the world alone until its server has given the regions.
pub(super) fn data() -> &'static MapData {
    static ALL: OnceLock<MapData> = OnceLock::new();
    static FEW: OnceLock<MapData> = OnceLock::new();
    let from = regions();
    let kept = if from.regions.is_empty() { &FEW } else { &ALL };
    kept.get_or_init(|| build(from))
}

pub(super) const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Adds whole number `v` to `out`, five bits a letter (map_places.ts `Letters`).
fn put(out: &mut String, v: i32) {
    let mut z = (i64::from(v) << 1 ^ (i64::from(v) >> 63)) as u64;
    loop {
        let more = z > 31;
        let d = (z & 31) as usize | if more { 32 } else { 0 };
        out.push(char::from(DIGITS.get(d).copied().unwrap_or(b'A')));
        z >>= 5;
        if !more {
            return;
        }
    }
}

fn put_points(out: &mut String, pts: &[Raw]) {
    put(out, i32::try_from(pts.len()).unwrap_or(0));
    let mut was = (0, 0);
    for p in pts {
        put(out, p.0 - was.0);
        put(out, p.1 - was.1);
        was = *p;
    }
}

/// Adds the rings of `a`, its borders by their numbers `renumbered`.
fn put_rings(out: &mut String, a: &Area, renumbered: &[i32]) {
    let number = |b: i32| {
        let at = |n: i32| usize::try_from(n).ok().and_then(|n| renumbered.get(n)).copied();
        if b < 0 {
            !at(!b).unwrap_or(0)
        } else {
            at(b).unwrap_or(0)
        }
    };
    put(out, i32::try_from(a.rings.len()).unwrap_or(0));
    let mut was = 0;
    for r in &a.rings {
        put(out, i32::try_from(r.len()).unwrap_or(0));
        for &b in r {
            let b = number(b);
            put(out, b - was);
            was = b;
        }
    }
}

/// The keys of each of `n` places, from the places of each key.
fn by_place<'a>(n: usize, keys: impl Iterator<Item = (&'a String, &'a [usize])>) -> Vec<Vec<&'a str>> {
    let mut out = vec![Vec::new(); n];
    for (k, places) in keys.filter(|(k, _)| !k.contains(['|', '\t', '\n'])) {
        for p in places {
            if let Some(l) = out.get_mut(*p) {
                l.push(k.as_str());
            }
        }
    }
    for l in &mut out {
        l.sort_unstable();
    }
    out
}

/// The text the packaged visual carries (map_places.ts reads it): a section a paragraph, a place a
/// line, its parts between tabs. The numbers are written by [`put`], the names as they are matched
/// ([`geo::fold`]): what the reader sees is always the text of the data.
pub fn packed() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| pack(regions(), data()))
}

fn pack(all: &Regions, d: &MapData) -> String {
    let (nation_named, named, coded, iso) = all.keys();
    let mut out = String::new();
    // the world, then the borders
    for (i, ring) in &d.world_raw {
        put(&mut out, i32::try_from(*i).unwrap_or(0));
        put_points(&mut out, ring);
    }
    out.push_str("\n\n");
    // the borders that are drawn, in the order they are met
    let mut renumbered = vec![-1; d.arcs_raw.len()];
    let mut count = 0;
    for &b in d
        .nations
        .iter()
        .chain(&d.regions)
        .flat_map(|a| a.rings.iter().flatten())
    {
        let Ok(b) = usize::try_from(if b < 0 { !b } else { b }) else {
            continue;
        };
        if let (Some(n), Some(pts)) = (renumbered.get_mut(b).filter(|n| **n < 0), d.arcs_raw.get(b)) {
            *n = count;
            count += 1;
            put_points(&mut out, pts);
        }
    }
    out.push('\n');
    let spot = |out: &mut String, p: (f64, f64)| {
        let p = raw(&p);
        put(out, p.0);
        put(out, p.1);
    };
    let one = |m: &'_ HashMap<String, usize>, n: usize| -> Vec<Vec<String>> {
        let mut l = vec![Vec::new(); n];
        for (k, i) in m {
            if let Some(l) = l.get_mut(*i) {
                l.push(k.clone());
            }
        }
        for l in &mut l {
            l.sort_unstable();
        }
        l
    };
    let nation_keys = one(nation_named, all.nations.len());
    for ((n, area), keys) in all.nations.iter().zip(&d.nations).zip(nation_keys) {
        out.push('\n');
        spot(&mut out, n.label);
        put(&mut out, i32::from(continents::own(n, n.label)));
        let (from, to) = area.main.unwrap_or(((1, 0), (0, 0)));
        for v in [from.0, from.1, to.0, to.1] {
            put(&mut out, v);
        }
        put_rings(&mut out, area, &renumbered);
        let _ = write!(out, "\t{}\t{}", geo::fold(&n.iso2), keys.join("|"));
    }
    out.push('\n');
    // what lies in which region: whether (x, y) is by the box of region `r`, then in it
    let boxes: Vec<_> = (0..all.regions.len())
        .map(|i| {
            let rings = all.rings(i);
            let points: Vec<(f64, f64)> = rings.iter().flatten().copied().collect();
            (bounds_of(&points), rings)
        })
        .collect();
    let inside = |r: usize, (x, y): (f64, f64)| {
        boxes.get(r).is_some_and(|(b, rings)| {
            x > b.0 - 0.1
                && x < b.2 + 0.1
                && y > b.1 - 0.1
                && y < b.3 + 0.1
                && [(0.0, 0.0), (0.05, 0.0), (-0.05, 0.0), (0.0, 0.05), (0.0, -0.05)]
                    .iter()
                    .any(|(dx, dy)| crosses(rings, x + dx, y + dy))
        })
    };
    let mut of_nation: Vec<Vec<usize>> = vec![Vec::new(); all.nations.len()];
    for (i, r) in all.regions.iter().enumerate() {
        if let Some(l) = of_nation.get_mut(r.nation) {
            l.push(i);
        }
    }
    let lists = |m: &'_ HashMap<String, Vec<usize>>| {
        by_place(all.regions.len(), m.iter().map(|(k, v)| (k, v.as_slice())))
            .iter()
            .map(|l| l.join("|"))
            .collect::<Vec<_>>()
    };
    let (names, codes, isos) = (lists(named), lists(coded), one(iso, all.regions.len()));
    let mut before = 0;
    for (i, (r, area)) in all.regions.iter().zip(&d.regions).enumerate() {
        out.push('\n');
        put(&mut out, i32::try_from(r.nation).unwrap_or(0) - before);
        before = i32::try_from(r.nation).unwrap_or(0);
        put(&mut out, i32::from(r.level));
        spot(&mut out, r.label);
        put(
            &mut out,
            all.nations
                .get(r.nation)
                .map_or(0, |n| i32::from(continents::own(n, r.label))),
        );
        put_rings(&mut out, area, &renumbered);
        // the regions it is part of
        for &up in of_nation.get(r.nation).into_iter().flatten() {
            if all.regions.get(up).is_some_and(|u| u.level < r.level) && inside(up, r.label) {
                put(
                    &mut out,
                    i32::try_from(i).unwrap_or(0) - i32::try_from(up).unwrap_or(0),
                );
            }
        }
        let own = |l: &[String]| l.get(i).cloned().unwrap_or_default();
        let _ = write!(
            out,
            "\t{}\t{}\t{}",
            isos.get(i).map(|l| l.join("|")).unwrap_or_default(),
            own(&names),
            own(&codes)
        );
    }
    out.push('\n');
    let cities = &towns().cities;
    let city_keys = by_place(
        cities.len(),
        towns().keys().iter().map(|(k, v)| (k, v.as_slice())),
    );
    // (the smaller towns are at the end: the visual reads their places once one of them is named)
    let put_towns = |out: &mut String, smaller: bool| {
        let mut before = (0, (0, 0));
        for (c, keys) in cities.iter().zip(&city_keys) {
            if (c.rank == SMALLER) != smaller {
                continue;
            }
            let nation = all.nations.iter().position(|n| n.adm0 == c.adm0);
            let n = nation.map_or(-1, |n| i32::try_from(n).unwrap_or(-1));
            let p = raw(&(c.lon, c.lat));
            out.push('\n');
            put(out, n - before.0);
            put(out, p.0 - before.1.0);
            put(out, p.1 - before.1.1);
            put(out, i32::try_from(c.pop).unwrap_or(i32::MAX));
            before = (n, p);
            let own = nation.and_then(|n| all.nations.get(n));
            put(
                out,
                own.map_or(0, |n| i32::from(continents::own(n, (c.lon, c.lat)))),
            );
            // the regions it is in
            let mut last = 0;
            let state = all.named(&c.adm1);
            for &r in nation.and_then(|n| of_nation.get(n)).into_iter().flatten() {
                if state.contains(&r) || inside(r, (c.lon, c.lat)) {
                    let r = i32::try_from(r).unwrap_or(0);
                    put(out, r - last);
                    last = r;
                }
            }
            let _ = write!(out, "\t{}", keys.join("|"));
        }
    };
    put_towns(&mut out, false);
    out.push('\n');
    for (i, (of, names, code)) in continents::table().enumerate() {
        out.push('\n');
        spot(&mut out, continents::label(i).unwrap_or_default());
        let v = continents::view(i).unwrap_or_default();
        spot(&mut out, (v.0, v.1));
        spot(&mut out, (v.2, v.3));
        for n in of {
            put(&mut out, i32::from(*n));
        }
        let names: Vec<String> = names.iter().map(|n| geo::fold(n)).collect();
        let _ = write!(out, "\t{}\t{}", geo::fold(code), names.join("|"));
    }
    out.push('\n');
    // the postal codes, a block a line: each code by what it shares with the one before
    let p = postals();
    for b in &p.blocks {
        let of = p.all.get(b.first..b.first + b.count).unwrap_or_default();
        let nation = all.nations.iter().position(|n| n.adm0 == b.adm0);
        let own = nation
            .and_then(|n| all.nations.get(n))
            .zip(of.first())
            .map_or(0, |(n, c)| i32::from(continents::own(n, (c.lon, c.lat))));
        out.push('\n');
        put(&mut out, nation.map_or(-1, |n| i32::try_from(n).unwrap_or(-1)));
        for v in [b.whole, b.kept, b.figures] {
            put(&mut out, i32::try_from(v).unwrap_or(0));
        }
        put(&mut out, own);
        let (mut before, mut was) = ("", (0, 0));
        for c in of {
            let shared = c
                .code
                .bytes()
                .zip(before.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let rest = c.code.get(shared..).unwrap_or_default();
            put(&mut out, i32::try_from(shared).unwrap_or(0));
            put(&mut out, i32::try_from(rest.len()).unwrap_or(0));
            out.push_str(rest);
            let at = raw(&(c.lon, c.lat));
            put(&mut out, at.0 - was.0);
            put(&mut out, at.1 - was.1);
            (before, was) = (c.code.as_str(), at);
        }
    }
    out.push('\n');
    put_towns(&mut out, true);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_country_drawn_from_its_regions_is_its_own_shape() {
        let (all, d) = (regions(), data());
        let nation = |key: &str| all.nation(key).unwrap();
        let ring = |key: &str| {
            let a = &d.nations[nation(key)];
            let r = ring_of(&d.arcs_raw, &a.rings[0]);
            vec![
                r.iter()
                    .map(|p| (f64::from(p.0) / 100.0, f64::from(p.1) / 100.0))
                    .collect::<Vec<_>>(),
            ]
        };
        for (key, inside, outside) in [
            ("France", (2.35, 48.85), (13.4, 52.5)),
            ("Germany", (13.4, 52.5), (2.35, 48.85)),
            ("Switzerland", (8.5, 47.3), (11.5, 48.1)),
            ("Brazil", (-47.9, -15.8), (-58.4, -34.6)),
        ] {
            let r = ring(key);
            assert!(crosses(&r, inside.0, inside.1), "{key}");
            assert!(!crosses(&r, outside.0, outside.1), "{key}");
        }
        // no border between its regions is left in it
        let lone = d.nations[nation("France")].rings[0].len();
        let regions: usize = all
            .regions
            .iter()
            .filter(|r| r.nation == nation("France") && r.level == 2)
            .map(|r| r.borders().map(|b| b.len()).sum::<usize>())
            .sum();
        assert!(lone * 3 < regions, "{lone} of {regions}");
        // the countries too small for the world's outlines have one here
        for key in ["Singapore", "Malta", "Mauritius"] {
            assert!(!d.nations[nation(key)].rings.is_empty(), "{key}");
        }
        let bare: Vec<&str> = all
            .nations
            .iter()
            .zip(&d.nations)
            .filter(|(_, a)| a.rings.is_empty())
            .map(|(n, _)| n.name.as_str())
            .collect();
        assert!(bare.len() < 20, "{bare:?}");
    }

    #[test]
    fn the_projection_is_web_mercator() {
        for (lon, lat) in [
            (0.0, 0.0),
            (139.7, 35.7),
            (-118.2, 34.0),
            (18.0, 78.0),
            (0.0, -54.9),
        ] {
            let (x, y) = world(lon, lat);
            let r = f64::to_radians(lat);
            let want = 0.5 - r.sin().atanh() / (2.0 * std::f64::consts::PI);
            assert!((y - want).abs() < 1e-12, "{lat}: {y} {want}");
            assert!((x - (lon + 180.0) / 360.0).abs() < 1e-15);
        }
    }
}

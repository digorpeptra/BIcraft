//! The outlines an author gives a BIcraft Map (docs/formats/chart-pack.md "Map"): the areas of a
//! TopoJSON or GeoJSON file, read as a shape map's ([`crate::shape_maps`]), made light enough to be
//! kept among the visual's settings, which is where the packaged visual reads them in Power BI.
//!
//! Role: write map-visual

use bicraft_render::chart_pack::map_own::{Given, MAX_AREAS, MAX_KEYS, UNIT, write};

use crate::shape_maps::{GeoMap, Shape};

/// The most points and letters written: the setting is read at each drawing and saved with the page.
const MOST_POINTS: usize = 60_000;
const MOST_TEXT: usize = 600_000;
/// The grids points are put on, in [`UNIT`], from the finest: two neighbours share their border on
/// each, so making it lighter opens no gap between them.
const GRIDS: [i32; 7] = [1, 2, 5, 10, 20, 50, 100];
/// The most rings kept of an area, the largest.
const MAX_RINGS: usize = 1_000;

type At = (i32, i32);

/// Twice the area of a ring.
fn turn(r: &[At]) -> i64 {
    let sum: i64 = r
        .iter()
        .zip(r.iter().cycle().skip(1))
        .map(|(a, b)| i64::from(a.0) * i64::from(b.1) - i64::from(b.0) * i64::from(a.1))
        .sum();
    sum.abs()
}

/// Whether `p` is inside `ring`.
fn inside(p: (f64, f64), ring: &[At]) -> bool {
    let mut odd = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (a, b) = ((f64::from(a.0), f64::from(a.1)), (f64::from(b.0), f64::from(b.1)));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            odd = !odd;
        }
    }
    odd
}

fn bounds(r: &[At]) -> [i32; 4] {
    let (x, y) = (|| r.iter().map(|p| p.0), || r.iter().map(|p| p.1));
    [x().min(), y().min(), x().max(), y().max()].map(Option::unwrap_or_default)
}

/// Where the bubble of an area goes: in the middle of its widest stretch, half way up its largest ring.
fn middle(r: &[At]) -> At {
    let b = bounds(r);
    let half = |a: i32, b: i32| i32::midpoint(a, b);
    let y = f64::from(b[1]) + f64::from(b[3] - b[1]) * 0.5 + 0.25;
    let mut xs: Vec<f64> = r
        .iter()
        .zip(r.iter().cycle().skip(1))
        .filter(|(a, b)| (f64::from(a.1) > y) != (f64::from(b.1) > y))
        .map(|(a, b)| f64::from(a.0) + (y - f64::from(a.1)) * f64::from(b.0 - a.0) / f64::from(b.1 - a.1))
        .collect();
    xs.sort_by(f64::total_cmp);
    let widest = xs
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[from, to]| (*from, *to))
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)));
    let x = widest.map_or(half(b[0], b[2]), |(from, to)| {
        (from + (to - from) / 2.0).round() as i32
    });
    (x, half(b[1], b[3]))
}

/// The outer rings of a shape on a grid, the largest first: a hole is the land of who is in it, which is
/// drawn over this one.
fn on_grid(s: &Shape, grid: i32) -> Vec<Vec<At>> {
    let g = f64::from(grid);
    let on = |v: f64| ((v * UNIT / g).round() as i32).saturating_mul(grid);
    let mut rings: Vec<Vec<At>> = s
        .rings
        .iter()
        .map(|r| {
            let mut l: Vec<At> = r.iter().map(|p| (on(p.0), on(p.1))).collect();
            l.dedup();
            while l.len() > 1 && l.first() == l.last() {
                l.pop();
            }
            l
        })
        .filter(|r| r.len() >= 3 && turn(r) > 0)
        .collect();
    rings.sort_by_key(|r| std::cmp::Reverse(turn(r)));
    rings.truncate(MAX_RINGS);
    let mut out: Vec<(Vec<At>, [i32; 4])> = Vec::new();
    for r in rings {
        let b = bounds(&r);
        let m = middle(&r);
        let m = (f64::from(m.0) + 0.1, f64::from(m.1) + 0.1);
        let around = |o: &[i32; 4]| o[0] <= b[0] && o[1] <= b[1] && o[2] >= b[2] && o[3] >= b[3];
        if !out.iter().any(|(o, at)| around(at) && inside(m, o)) {
            out.push((r, b));
        }
    }
    out.into_iter().map(|r| r.0).collect()
}

/// The setting that holds the areas of `map`, and its grid in degrees; an error says why a map cannot be held.
pub(crate) fn text_of(map: &GeoMap) -> Result<(String, f64), String> {
    let far = |p: &(f64, f64)| p.0.abs() > 180.5 || p.1.abs() > 90.5;
    if map.shapes.iter().flat_map(|s| s.rings.iter().flatten()).any(far) {
        return Err(
            "the map is not in longitudes and latitudes (WGS 84, EPSG:4326), which BIcraft Map draws: \
             export it again in that system"
                .into(),
        );
    }
    if map.shapes.iter().all(|s| s.keys.is_empty()) {
        return Err("the areas of the map have no name: an `id` or a property is needed".into());
    }
    let shapes = map
        .shapes
        .get(..MAX_AREAS.min(map.shapes.len()))
        .unwrap_or_default();
    for grid in GRIDS {
        let mut left = MOST_POINTS;
        let mut areas = Vec::with_capacity(shapes.len());
        for s in shapes {
            let rings = on_grid(s, grid);
            let n: usize = rings.iter().map(Vec::len).sum();
            let Some(rest) = left.checked_sub(n) else {
                break;
            };
            left = rest;
            let at = rings.first().map(|r| middle(r)).unwrap_or_default();
            areas.push(Given {
                keys: s.keys.iter().take(MAX_KEYS).cloned().collect(),
                at,
                rings,
            });
        }
        if areas.len() < shapes.len() {
            continue;
        }
        // (an area smaller than the grid has no outline left, and no place to be put at)
        areas.retain(|a| !a.rings.is_empty());
        let text = write(&areas);
        if text.len() <= MOST_TEXT {
            return Ok((text, f64::from(grid) / UNIT));
        }
    }
    Err(format!(
        "the map has more than {MOST_POINTS} points, even made lighter to a tenth of a degree: \
         give fewer areas, or a lighter map"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wavy border between two areas, and a third inside the first.
    fn neighbours(points: usize, waves: f64) -> GeoMap {
        let wave: Vec<(f64, f64)> = (0..points)
            .map(|i| {
                let y = i as f64 / (points - 1) as f64;
                (3.0 + 0.05 * (y * waves).sin(), 45.0 + y)
            })
            .collect();
        let side = |x: f64| -> Vec<(f64, f64)> {
            let mut r = wave.clone();
            r.extend([(x, 46.0), (x, 45.0)]);
            r
        };
        let hole = vec![(2.4, 45.4), (2.6, 45.4), (2.6, 45.6), (2.4, 45.6)];
        let shape = |name: &str, rings| Shape {
            keys: vec![name.into()],
            rings,
        };
        let shapes = vec![
            shape("West", vec![side(2.0), hole.clone()]),
            shape("East", vec![side(4.0)]),
            shape("Inside", vec![hole]),
        ];
        let points = shapes.iter().flat_map(|s| &s.rings).map(Vec::len).sum();
        GeoMap { shapes, points }
    }

    #[test]
    fn a_heavy_map_is_made_lighter_and_neighbours_keep_one_border() {
        let (text, fine) = text_of(&neighbours(100, 60.0)).unwrap();
        let (light, coarse) = text_of(&neighbours(400_000, 6000.0)).unwrap();
        assert!(fine < coarse, "{fine} {coarse}");
        assert!(text.len() < light.len() && light.len() <= MOST_TEXT);
        let map = neighbours(400_000, 6000.0);
        let grid = (coarse * UNIT).round() as i32;
        let of = |i: usize| on_grid(&map.shapes[i], grid);
        let (west, east) = (of(0), of(1));
        // the hole is who is in it
        assert_eq!((west.len(), of(2).len()), (1, 1));
        let shared = |r: &[At]| -> Vec<At> {
            r.iter()
                .filter(|p| (2_500..3_500).contains(&p.0))
                .copied()
                .collect()
        };
        let (w, e) = (shared(&west[0]), shared(&east[0]));
        assert!(w.len() > 20);
        assert_eq!(w, e);
    }

    #[test]
    fn a_map_in_metres_or_without_a_name_is_refused() {
        let mut m = neighbours(10, 60.0);
        for p in m.shapes.iter_mut().flat_map(|s| s.rings.iter_mut().flatten()) {
            *p = (p.0 * 111_000.0, p.1 * 111_000.0);
        }
        assert!(text_of(&m).unwrap_err().contains("longitudes and latitudes"));
        let mut m = neighbours(10, 60.0);
        for s in &mut m.shapes {
            s.keys.clear();
        }
        assert!(text_of(&m).unwrap_err().contains("no name"));
    }

    /// The bubble of a crescent is in it, not in the middle of its bounds.
    #[test]
    fn a_bubble_goes_inside_its_area() {
        let c = [
            (0, 0),
            (1000, 0),
            (1000, 200),
            (200, 200),
            (200, 800),
            (1000, 800),
            (1000, 1000),
            (0, 1000),
        ];
        let (x, y) = middle(&c);
        assert!(inside((f64::from(x), f64::from(y) + 0.3), &c), "{x} {y}");
    }
}

//! The outlines a BIcraft Map is given (docs/formats/chart-pack.md "Map"): communes, sales areas,
//! any areas that are not among those it carries. They are one text among the visual's settings, which
//! [`write`] makes and [`read`] reads; the text may come from any report, so nothing of it is trusted.
//! The Rust twin of `crates/engine/src/chart_pack/map_own.ts`.
//!
//! Role: read map-visual

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

use super::map_data::{DIGITS, Pt, Raw, world};
use crate::geo::fold;

/// The most areas, points and letters read of a text, and the most names of an area.
pub const MAX_AREAS: usize = 10_000;
pub const MAX_POINTS: usize = 100_000;
pub const MAX_TEXT: usize = 2 << 20;
pub const MAX_KEYS: usize = 16;
/// The unit of a longitude and a latitude: a thousandth of a degree, some hundred metres.
pub const UNIT: f64 = 1000.0;
/// The texts read last, for the maps of a page.
const KEPT: usize = 4;

/// An area as it is written: its names, where its bubble goes and its outer rings, in [`UNIT`].
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    pub keys: Vec<String>,
    pub at: (i32, i32),
    pub rings: Vec<Vec<(i32, i32)>>,
}

/// One ring of an area, as the map draws it: the area's number, the ring in the world's square and
/// in hundredths of a degree.
#[derive(Debug)]
pub(super) struct Ring {
    pub area: usize,
    pub square: Vec<Pt>,
    pub raw: Vec<Raw>,
}

/// The outlines given to a map.
#[derive(Debug, Default)]
pub(super) struct Own {
    named: HashMap<String, usize>,
    /// Where the bubble of each area goes, in degrees, and its bounds: west, south, east, north.
    areas: Vec<(Pt, [f64; 4])>,
    /// Every ring, the largest first.
    pub rings: Vec<Ring>,
}

impl Own {
    /// The area a location names.
    pub fn find(&self, text: &str) -> Option<usize> {
        self.named.get(&fold(text)).copied()
    }

    /// Where the bubble of area `i` goes, in degrees.
    pub fn at(&self, i: usize) -> Option<Pt> {
        self.areas.get(i).map(|a| a.0)
    }

    /// The bounds of area `i` in the world's square.
    pub fn bounds(&self, i: usize) -> Option<[f64; 4]> {
        let [west, south, east, north] = self.areas.get(i)?.1;
        let ((x0, y1), (x1, y0)) = (world(west, south), world(east, north));
        Some([x0, y0, x1, y1])
    }
}

/// Writes a whole number five bits a letter, the lowest first, its sign in the lowest.
fn put(out: &mut String, v: i32) {
    let v = i64::from(v);
    let mut z = if v < 0 { -2 * v - 1 } else { 2 * v };
    loop {
        let more = z > 31;
        let d = usize::try_from(z % 32).unwrap_or(0) + if more { 32 } else { 0 };
        out.push(char::from(DIGITS.get(d).copied().unwrap_or(b'A')));
        z /= 32;
        if !more {
            return;
        }
    }
}

/// The text of `areas`: `[[names, longitude, latitude, letters], …]`, the letters of each ring its
/// number of points, then the way from each point to the next.
pub fn write(areas: &[Given]) -> String {
    let l: Vec<Value> = areas
        .iter()
        .map(|a| {
            let mut s = String::new();
            for r in &a.rings {
                put(&mut s, i32::try_from(r.len()).unwrap_or(0));
                let mut was = (0, 0);
                for p in r {
                    put(&mut s, p.0.saturating_sub(was.0));
                    put(&mut s, p.1.saturating_sub(was.1));
                    was = *p;
                }
            }
            json!([a.keys, a.at.0, a.at.1, s])
        })
        .collect();
    Value::Array(l).to_string()
}

/// The next whole number of `l`; none at its end.
fn next(l: &mut std::slice::Iter<'_, u8>) -> Option<i64> {
    let (mut z, mut shift) = (0_i64, 1_i64);
    // (seven letters hold more than any number written)
    for _ in 0..7 {
        let d = l.next()?;
        let d = DIGITS.iter().position(|x| x == d).unwrap_or(0) as i64;
        z += (d & 31) * shift;
        if d < 32 {
            break;
        }
        shift *= 32;
    }
    Some(if z % 2 == 1 { -((z + 1) / 2) } else { z / 2 })
}

fn held(v: i64, most: i64) -> i64 {
    v.clamp(-most, most)
}

fn parse(text: &str) -> Option<Own> {
    if text.len() > MAX_TEXT {
        return None;
    }
    let all: Value = serde_json::from_str(text).ok()?;
    let mut own = Own::default();
    let mut left = MAX_POINTS;
    let mut rings: Vec<(f64, Ring)> = Vec::new();
    for a in all.as_array()?.iter().take(MAX_AREAS) {
        let whole = |k: usize, most: i64| held(a.get(k).and_then(Value::as_i64).unwrap_or(0), most);
        let at = (whole(1, 180_000) as f64 / UNIT, whole(2, 90_000) as f64 / UNIT);
        let n = own.areas.len();
        let mut b = [at.0, at.1, at.0, at.1];
        let letters = a.get(3).and_then(Value::as_str).unwrap_or("");
        let mut l = letters.as_bytes().iter();
        while let Some(count) = next(&mut l) {
            let (mut x, mut y) = (0_i64, 0_i64);
            let mut ring = Ring {
                area: n,
                square: Vec::new(),
                raw: Vec::new(),
            };
            for _ in 0..count.max(0) {
                let (Some(dx), Some(dy)) = (next(&mut l), next(&mut l)) else {
                    break;
                };
                if left == 0 {
                    break;
                }
                left -= 1;
                (x, y) = (held(x + dx, 180_000), held(y + dy, 90_000));
                let p = (x as f64 / UNIT, y as f64 / UNIT);
                b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
                ring.square.push(world(p.0, p.1));
                let cent = |v: i64| (v as f64 / 10.0 + 0.5).floor() as i32;
                let q = (cent(x), cent(y));
                if ring.raw.last() != Some(&q) {
                    ring.raw.push(q);
                }
            }
            if ring.square.len() >= 3 {
                let turn: f64 = ring
                    .square
                    .iter()
                    .zip(ring.square.iter().cycle().skip(1))
                    .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
                    .sum();
                rings.push((turn.abs(), ring));
            }
        }
        for k in a
            .get(0)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_KEYS)
        {
            let k = fold(k.as_str().unwrap_or(""));
            if !k.is_empty() {
                own.named.entry(k).or_insert(n);
            }
        }
        own.areas.push((at, b));
    }
    // (an area inside another is seen over it)
    rings.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.area.cmp(&b.1.area)));
    own.rings = rings.into_iter().map(|r| r.1).collect();
    (!own.rings.is_empty()).then_some(own)
}

/// The outlines of `text`; none when it holds no area.
pub(super) fn read(text: &str) -> Option<Arc<Own>> {
    type Kept = Mutex<Vec<(String, Option<Arc<Own>>)>>;
    static LAST: Kept = Mutex::new(Vec::new());
    if text.is_empty() {
        return None;
    }
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(l) = last.iter().find(|l| l.0 == text) {
        return l.1.clone();
    }
    let own = parse(text).map(Arc::new);
    if last.len() >= KEPT {
        last.remove(0);
    }
    last.push((text.to_string(), own.clone()));
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(name: &str, x: i32, side: i32) -> Given {
        Given {
            keys: vec![name.into()],
            at: (x + side / 2, 45_000 + side / 2),
            rings: vec![vec![
                (x, 45_000),
                (x + side, 45_000),
                (x + side, 45_000 + side),
                (x, 45_000 + side),
            ]],
        }
    }

    #[test]
    fn outlines_written_are_read_back_the_largest_first() {
        let text = write(&[square("Nord-Est", -1500, 200), square("Sud", 500, 900)]);
        let own = read(&text).unwrap();
        assert_eq!(
            (own.find(" nord-est "), own.find("sud"), own.find("x")),
            (Some(0), Some(1), None)
        );
        assert_eq!(own.rings.iter().map(|r| r.area).collect::<Vec<_>>(), [1, 0]);
        let b = own.bounds(0).unwrap();
        let (from, to) = (world(-1.5, 45.0), world(-1.3, 45.2));
        assert_eq!(b, [from.0, to.1, to.0, from.1]);
        assert_eq!(own.at(1), Some((0.95, 45.45)));
    }

    /// Whatever the text, it is read without a panic and within its limits.
    #[test]
    fn a_hostile_text_is_read_within_limits() {
        let good = write(&[square("A", 0, 100)]);
        for cut in 0..good.len() {
            let _ = parse(&good[..cut]);
        }
        let long = "____".repeat(50_000);
        for text in [
            "null".to_string(),
            "[1, [], [[]], [null, 1e99, \"x\", 5], [[1, null], 9999999999, -9999999999, \"____________\"]]"
                .into(),
            json!([[["a"], 0, 0, long]]).to_string(),
            json!([[["a"], 0, 0, "é\u{0}~"]]).to_string(),
        ] {
            let points: usize = parse(&text).map_or(0, |o| o.rings.iter().map(|r| r.square.len()).sum());
            assert!(points <= MAX_POINTS, "{points}");
        }
    }
}

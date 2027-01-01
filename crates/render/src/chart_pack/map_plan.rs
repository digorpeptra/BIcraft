//! The plans of the world of a BIcraft Map (docs/formats/chart-pack.md "Map"): how a longitude and a
//! latitude become a place on the page and back. Mercator is the web's. The true areas are Equal
//! Earth's (Šavrič, Patterson, Jenny, "The Equal Earth map projection", International Journal of
//! Geographical Information Science 33(3), 2019, doi:10.1080/13658816.2018.1504949); the compromise
//! is Natural Earth's (Patterson) by its polynomial (Šavrič, Jenny, Patterson, Petrovič, Hurni, "A
//! polynomial equation for the Natural Earth projection", Cartography and Geographic Information
//! Science 38(4), 2011, doi:10.1559/15230406384363); the globe is the orthographic projection
//! (Snyder, "Map Projections: A Working Manual", USGS Professional Paper 1395, 1987, chapter 20).
//!
//! A view turns the world: its centre is always the middle meridian, so what is looked at is upright,
//! and the world is cut half a turn away. Lengths are in turns, the equator's length being 1; on the
//! globe, a degree at its centre is as long as a degree of the equator on the others. The twin of
//! `crates/engine/src/chart_pack/map_plan.ts`.
//!
//! Role: render map-visual

use std::sync::OnceLock;

use super::map::UNIT;
use super::map_data::{Pt, Raw, sin, world};

/// A plan of the world (`mapPlan`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Plan {
    #[default]
    Mercator,
    /// True areas.
    EqualEarth,
    /// A compromise between shapes and areas.
    NaturalEarth,
    /// Seen from far away.
    Globe,
}

/// The names of the plans, the first the default.
pub const PLANS: &[&str] = &["mercator", "equalEarth", "naturalEarth", "globe"];
const ALL: [Plan; 4] = [Plan::Mercator, Plan::EqualEarth, Plan::NaturalEarth, Plan::Globe];

/// Rows of a plan's table: a hundredth of a degree of latitude each, from the equator to the pole.
const ROWS: usize = 9000;
const PI: f64 = std::f64::consts::PI;

impl Plan {
    /// The plan `name` (none of them: Mercator).
    pub fn of(name: &str) -> Plan {
        PLANS
            .iter()
            .zip(ALL)
            .find(|(n, _)| **n == name)
            .map_or(Plan::Mercator, |(_, p)| p)
    }

    pub fn name(self) -> &'static str {
        ALL.iter()
            .zip(PLANS)
            .find(|(p, _)| **p == self)
            .map_or("mercator", |(_, n)| n)
    }

    /// The world has an outline of its own, not the visual's edges.
    pub(super) fn is_round(self) -> bool {
        self != Plan::Mercator
    }

    /// By hundredths of a degree of latitude: how long a parallel is beside the equator, and how far
    /// it is from it; for the globe, the cosine and the sine.
    fn table(self) -> &'static [Pt] {
        static TABLES: [OnceLock<Vec<Pt>>; 4] = [const { OnceLock::new() }; 4];
        TABLES
            .get(self as usize)
            .map_or(&[], |t| t.get_or_init(|| self.rows()).as_slice())
    }

    fn rows(self) -> Vec<Pt> {
        // the angle whose sine is √3/2 of the latitude's, found from the row before
        let mut turned = 0.0;
        (0..=ROWS)
            .map(|i| {
                let lat = i as f64 / 100.0;
                let r = lat * PI / 180.0;
                match self {
                    Plan::Mercator => (1.0, 0.5 - world(0.0, lat).1),
                    Plan::EqualEarth => {
                        let want = 3f64.sqrt() / 2.0 * sin(r);
                        for _ in 0..3 {
                            let s = sin(turned);
                            turned -= (s - want) / (1.0 - s * s).sqrt();
                        }
                        equal_earth(turned)
                    }
                    Plan::NaturalEarth => natural_earth(r),
                    Plan::Globe => (sin(PI / 2.0 - r), sin(r)),
                }
            })
            .collect()
    }

    /// The row of the table at latitude `lat`, in degrees; its height is below 0 in the south.
    pub(super) fn row(self, lat: f64) -> Pt {
        let at = (lat.abs() * 100.0).min(ROWS as f64);
        let i = at.floor();
        let t = at - i;
        let table = self.table();
        let a = table.get(i as usize).copied().unwrap_or((1.0, 0.0));
        let b = table.get(i as usize + 1).copied().unwrap_or(a);
        let y = a.1 + (b.1 - a.1) * t;
        (a.0 + (b.0 - a.0) * t, if lat < 0.0 { -y } else { y })
    }

    /// The latitude at height `y`: the inverse of [`Plan::row`].
    pub(super) fn latitude(self, y: f64) -> f64 {
        let (table, want) = (self.table(), y.abs());
        let i = table.partition_point(|r| r.1 < want).clamp(1, ROWS);
        let (Some(a), Some(b)) = (table.get(i - 1), table.get(i)) else {
            return 0.0;
        };
        let t = if b.1 > a.1 {
            ((want - a.1) / (b.1 - a.1)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let lat = ((i - 1) as f64 + t) / 100.0;
        if y < 0.0 { -lat } else { lat }
    }

    /// The height of the pole, in turns; on the globe its radius.
    pub(super) fn top(self) -> f64 {
        match self {
            Plan::Mercator => 0.5,
            Plan::Globe => 1.0 / (2.0 * PI),
            _ => self.row(90.0).1,
        }
    }
}

/// Equal Earth at the angle `t` (its equations 1 and 2, over the length of the equator).
fn equal_earth(t: f64) -> Pt {
    const A: [f64; 4] = [1.340264, -0.081106, 0.000893, 0.003796];
    let q = t * t;
    let q3 = q * q * q;
    let s = sin(t);
    let slope = A[0] + 3.0 * A[1] * q + q3 * (7.0 * A[2] + 9.0 * A[3] * q);
    // the equator is 2π · 2√3 / (3 A1) long
    let long = 4.0 * PI / (3f64.sqrt() * A[0]);
    (
        (1.0 - s * s).sqrt() * A[0] / slope,
        t * (A[0] + A[1] * q + q3 * (A[2] + A[3] * q)) / long,
    )
}

/// Natural Earth at latitude `r`, in radians (its polynomials, over the length of the equator).
fn natural_earth(r: f64) -> Pt {
    let q = r * r;
    let q2 = q * q;
    let q3 = q2 * q;
    let long = 2.0 * PI * 0.8707;
    (
        (0.8707 - 0.131979 * q - 0.013791 * q2 + q2 * q3 * (0.003971 - 0.001529 * q)) / 0.8707,
        r * (1.007226 + 0.015085 * q + q3 * (-0.044475 + 0.028874 * q - 0.005916 * q2)) / long,
    )
}

/// The sine and the cosine of an angle in degrees, from the globe's table.
pub(super) fn turned(deg: f64) -> Pt {
    let d = deg - (deg / 360.0 + 0.5).floor() * 360.0;
    if d.abs() <= 90.0 {
        let (c, s) = Plan::Globe.row(d);
        (s, c)
    } else {
        let (c, s) = Plan::Globe.row(if d > 0.0 { 180.0 - d } else { -180.0 - d });
        (s, -c)
    }
}

/// `t` turns, on the half turn on each side of 0.
pub(super) fn wrapped(t: f64) -> f64 {
    t - (t + 0.5).floor()
}

/// A direction from the centre of the earth: on the globe, to the right, up and to the eye.
pub(super) type Dir = [f64; 3];

/// A plan and the view of it: the middle of the map and its scale.
#[derive(Debug, Clone, Copy)]
pub struct Pose {
    pub plan: Plan,
    /// The middle's longitude, in turns from the 180th meridian; its height, downwards from half a
    /// turn over the equator (on the globe, its latitude in turns).
    pub x: f64,
    pub y: f64,
    /// The length of the equator, in pixels.
    pub side: f64,
}

/// How far from its middle a place of the globe is held, in parts of its radius: at the very edge a
/// pixel is a wide land.
const HELD: f64 = 0.995;

impl Pose {
    /// `x` and `y` in [`UNIT`]s, as a map's view has them.
    pub fn of(plan: Plan, x: f64, y: f64, side: f64) -> Pose {
        Pose {
            plan,
            x: x / UNIT,
            y: y / UNIT,
            side: side.max(1.0),
        }
    }

    /// The longitude and the latitude of its middle, in degrees.
    pub(super) fn middle(&self) -> Pt {
        let lat = if self.plan == Plan::Globe {
            (0.5 - self.y) * 360.0
        } else {
            self.plan.latitude(0.5 - self.y)
        };
        (self.x * 360.0 - 180.0, lat)
    }

    /// The globe's radius, in pixels.
    pub(super) fn radius(&self) -> f64 {
        self.side * Plan::Globe.top()
    }

    /// Where a point `t` turns east of the middle is, at latitude `lat`: pixels from the middle.
    pub(super) fn flat(&self, t: f64, lat: f64) -> Pt {
        let (long, high) = self.plan.row(lat);
        (t * long * self.side, (0.5 - self.y - high) * self.side)
    }

    /// The direction of a place, seen from in front of the globe.
    pub(super) fn dir(&self, lon: f64, lat: f64) -> Dir {
        let (lon0, lat0) = self.middle();
        let (s, c) = turned(lon - lon0);
        let (cos, sin) = Plan::Globe.row(lat);
        let (cos0, sin0) = Plan::Globe.row(lat0);
        [cos * s, sin * cos0 - cos * c * sin0, sin * sin0 + cos * c * cos0]
    }

    /// Where a place is, in pixels to the right of the middle and under it; none on the far side of
    /// the globe.
    pub fn put(&self, lon: f64, lat: f64) -> Option<Pt> {
        if self.plan == Plan::Globe {
            let [u, v, z] = self.dir(lon, lat);
            let r = self.radius();
            return (z >= 0.0).then_some((u * r, -v * r));
        }
        Some(self.flat(wrapped((lon + 180.0) / 360.0 - self.x), lat))
    }

    /// The longitude and the latitude of a place on the page: the inverse of [`Pose::put`]; none
    /// outside the world.
    pub fn place(&self, dx: f64, dy: f64) -> Option<Pt> {
        let (lon0, lat0) = self.middle();
        if self.plan == Plan::Globe {
            let r = self.radius();
            let (u, v) = (dx / r, -dy / r);
            let z = 1.0 - u * u - v * v;
            if z < 0.0 {
                return None;
            }
            let z = z.sqrt();
            let (cos0, sin0) = Plan::Globe.row(lat0);
            let lat = Plan::Globe.latitude((v * cos0 + z * sin0).clamp(-1.0, 1.0));
            let lon = lon0 + u.atan2(z * cos0 - v * sin0).to_degrees();
            return Some((wrapped(lon / 360.0) * 360.0, lat));
        }
        let high = 0.5 - self.y - dy / self.side;
        if high.abs() > self.plan.row(90.0).1 {
            return None;
        }
        let lat = self.plan.latitude(high);
        let t = dx / self.side / self.plan.row(lat).0;
        (t.abs() <= 0.5).then(|| (wrapped((lon0 + t * 360.0) / 360.0) * 360.0, lat))
    }

    /// The same with the equator `side` pixels long, the place at (`dx`, `dy`) from the middle where
    /// it is: the new middle, as [`Pose::x`] and [`Pose::y`].
    #[must_use]
    pub fn zoomed(&self, side: f64, dx: f64, dy: f64) -> Pose {
        if self.plan == Plan::Globe {
            // (past its edge there is no place to keep: the middle stays)
            let to = Pose { side, ..*self };
            return match self.place(dx, dy) {
                Some(p) => to.showing(p, (dx, dy)),
                None => to,
            };
        }
        let long = self.plan.row(self.plan.latitude(0.5 - self.y - dy / self.side)).0;
        Pose {
            x: self.x + (dx / self.side - dx / side) / long,
            y: self.y + dy / self.side - dy / side,
            side,
            ..*self
        }
    }

    /// The same after the place at `from` (pixels from the middle) was pulled by `by`: the map
    /// follows the pointer, and a globe turns.
    #[must_use]
    pub fn moved(&self, from: Pt, by: Pt) -> Pose {
        if self.plan == Plan::Globe {
            return match self.place(from.0, from.1) {
                Some(p) => self.showing(p, (from.0 + by.0, from.1 + by.1)),
                None => self.rolled(by.0, by.1),
            };
        }
        let long = self
            .plan
            .row(self.plan.latitude(0.5 - self.y - from.1 / self.side))
            .0;
        // (a turn of the world at most: the place pulled is at one row, where the pointer goes)
        Pose {
            x: self.x - (by.0 / self.side / long).clamp(-1.0, 1.0),
            y: self.y - by.1 / self.side,
            ..*self
        }
    }

    /// The globe turned, its north up, so that the place (`lon`, `lat`) is at `at` (pixels from the
    /// middle); beyond its edge, at the edge. Where no turn brings it there (it would take the globe
    /// over a pole), the nearest.
    fn showing(&self, (lon, lat): Pt, at: Pt) -> Pose {
        let r = self.radius();
        let (u, v) = (at.0 / r, -at.1 / r);
        let far = u.hypot(v);
        let k = if far > HELD { HELD / far } else { 1.0 };
        let (u, v) = (u * k, v * k);
        let z = (1.0 - u * u - v * v).max(0.0).sqrt();
        // the parallel of the place crosses the point at two turns of the globe at most
        let rise = (lat.to_radians().sin() / v.hypot(z)).clamp(-1.0, 1.0).asin();
        let tilt = v.atan2(z);
        let now = self.middle().1.to_radians();
        let most = std::f64::consts::FRAC_PI_2;
        let near = |a: f64| {
            (wrapped((a - now) / (2.0 * PI)) * 2.0 * PI).abs() + if a.abs() > most { 9.0 } else { 0.0 }
        };
        let (a, b) = (rise - tilt, PI - rise - tilt);
        let b = if b > PI { b - 2.0 * PI } else { b };
        let middle = if near(b) < near(a) { b } else { a }.clamp(-most, most);
        let east = u.atan2(z * middle.cos() - v * middle.sin()).to_degrees();
        Pose {
            x: self.x + wrapped((lon - east + 180.0) / 360.0 - self.x),
            y: 0.5 - middle.to_degrees() / 360.0,
            ..*self
        }
    }

    /// The globe turned so that its middle goes by (`dx`, `dy`) pixels.
    fn rolled(&self, dx: f64, dy: f64) -> Pose {
        // (by a pole a parallel is short: the turn stays slow enough to be followed)
        let long = Plan::Globe.row(self.middle().1).0.max(0.2);
        Pose {
            x: self.x - (dx / self.side / long).clamp(-1.0, 1.0),
            y: (self.y - dy / self.side).clamp(0.25, 0.75),
            ..*self
        }
    }

    /// The same in a map `h` pixels high: round the world, and not past its poles.
    #[must_use]
    pub fn held(&self, h: f64) -> Pose {
        let x = self.x - self.x.floor();
        if self.plan == Plan::Globe {
            let y = self.y.clamp(0.25, 0.75);
            return Pose { x, y, ..*self };
        }
        let (half, top) = (h / 2.0 / self.side, self.plan.top());
        let y = if half >= top {
            0.5
        } else {
            self.y.max(0.5 - top + half).min(0.5 + top - half)
        };
        Pose { x, y, ..*self }
    }
}

/// A corner of an outline on its way to the page: across, up and, on the globe, to the eye; `bare`:
/// no border to the next one.
#[derive(Debug, Clone, Copy)]
struct Corner {
    p: Dir,
    bare: bool,
}

fn between(a: &Dir, b: &Dir, t: f64) -> Dir {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// `ring` cut where `side` is below 0, `on` putting a corner exactly on the cut; the edges along the
/// cut are bare.
fn cut(ring: &[Corner], side: &dyn Fn(&Dir) -> f64, on: &dyn Fn(Dir) -> Dir) -> Vec<Corner> {
    let mut out = Vec::with_capacity(ring.len() + 4);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (from, to) = (side(&a.p), side(&b.p));
        if from >= 0.0 {
            out.push(*a);
        }
        if (from >= 0.0) != (to >= 0.0) {
            out.push(Corner {
                p: on(between(&a.p, &b.p, from / (from - to))),
                bare: from >= 0.0 || a.bare,
            });
        }
    }
    out
}

/// The 180th meridian and the south pole in an outline, in hundredths of a degree.
const EDGE: i32 = 18_000;
const POLE: i32 = -9000;

/// The corners of `ring` (longitude in degrees, latitude), long edges in pieces of `step` degrees:
/// an edge that is straight in degrees is a curve on the page. The outlines are cut at the 180th
/// meridian: both sides go `over` degrees past it, so that no line shows where they meet.
fn corners(ring: &[Raw], step: f64, over: f64, globe: bool) -> Vec<Corner> {
    let edge = |p: &Raw| p.0.abs() >= EDGE;
    let deg = |p: &Raw| {
        let lat = f64::from(p.1) / 100.0;
        let lon = f64::from(p.0) / 100.0;
        // (a degree of longitude is short by the poles of the globe)
        let over = if globe {
            over / Plan::Globe.row(lat).0.max(0.1)
        } else {
            over
        };
        [if edge(p) { lon + over.copysign(lon) } else { lon }, lat, 0.0]
    };
    let mut out = Vec::with_capacity(ring.len() + 8);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let bare = (edge(a) && edge(b)) || (a.1 <= POLE && b.1 <= POLE);
        let (p, q) = (deg(a), deg(b));
        out.push(Corner { p, bare });
        // (from one side of the 180th meridian to the other: the same place)
        if globe && edge(a) && edge(b) {
            continue;
        }
        let long = (q[0] - p[0]).abs().max((q[1] - p[1]).abs());
        let n = (long / step).ceil().min(400.0) as usize;
        for i in 1..n {
            out.push(Corner {
                p: between(&p, &q, i as f64 / n as f64),
                bare,
            });
        }
    }
    out
}

/// The place of the globe's edge nearest to `p`.
fn edge_of(p: Dir) -> Dir {
    let long = (p[0] * p[0] + p[1] * p[1]).sqrt();
    if long > 1e-12 {
        [p[0] / long, p[1] / long, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// `a` and `b` half way, on the sphere; none for two opposite directions.
fn half_way(a: &Dir, b: &Dir) -> Option<Dir> {
    let m = [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let long = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
    (long > 1e-6).then(|| [m[0] / long, m[1] / long, m[2] / long])
}

/// Gives `push` the places between `a` and `b` the short way round, near enough for a curve; `most`
/// halvings at most, `least` at least.
fn around(a: &Dir, b: &Dir, (least, most): (u32, u32), push: &mut dyn FnMut(Dir)) {
    let far = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
    if most == 0 || (least == 0 && far < 0.005) {
        return;
    }
    let Some(m) = half_way(a, b) else { return };
    let next = (least.saturating_sub(1), most - 1);
    around(a, &m, next, push);
    push(m);
    around(&m, b, next, push);
}

/// The shortest way over the earth from a place to another, in 32 pieces.
pub(super) fn great_circle(from: Pt, to: Pt) -> Vec<Pt> {
    let dir = |p: Pt| -> Dir {
        let ((s, c), (cos, sin)) = (turned(p.0), Plan::Globe.row(p.1));
        [cos * c, cos * s, sin]
    };
    let mut out = vec![from];
    // (two places opposite each other: any way is the shortest, the one by the north is taken)
    let (a, mut b) = (dir(from), dir(to));
    if half_way(&a, &b).is_none() {
        b[2] += 1e-3;
    }
    around(&a, &b, (5, 5), &mut |p| {
        out.push((p[1].atan2(p[0]).to_degrees(), Plan::Globe.latitude(p[2])));
    });
    out.push(to);
    out
}

/// A finished outline on the page: its corners, each with whether it has no border to the next.
pub(super) type Shape = Vec<(Pt, bool)>;

impl Pose {
    /// The outline `ring` on the page, in pixels from the middle, cut at the edges of the world and
    /// closed there: one shape for each turn of the world that shows it.
    pub(super) fn shapes(&self, ring: &[Raw], high: f64) -> Vec<Shape> {
        let step = if self.side > 3000.0 { 1.0 } else { 3.0 };
        let over = 0.6 * 360.0 / self.side;
        if self.plan == Plan::Globe {
            return self.on_globe(ring, step, over).into_iter().collect();
        }
        let (mut x0, mut x1, mut y0, mut y1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for p in ring {
            x0 = x0.min(p.0);
            x1 = x1.max(p.0);
            y0 = y0.min(p.1);
            y1 = y1.max(p.1);
        }
        // over or under the map
        let at = |y: i32| self.flat(0.0, f64::from(y) / 100.0).1;
        if ring.is_empty() || at(y0) < -high || at(y1) > high {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut all: Option<Vec<Corner>> = None;
        for turn in [-1.0, 0.0, 1.0] {
            let t = |lon: f64| lon / 360.0 + 0.5 + turn - self.x;
            let (from, to) = (t(f64::from(x0) / 100.0), t(f64::from(x1) / 100.0));
            if to <= -0.5 || from >= 0.5 {
                continue;
            }
            let all = all.get_or_insert_with(|| corners(ring, step, over, false));
            let mut l: Vec<Corner> = all
                .iter()
                .map(|c| Corner {
                    p: [t(c.p[0]), c.p[1], 0.0],
                    ..*c
                })
                .collect();
            if from < -0.5 + over {
                l = cut(&l, &|p| p[0] + 0.5, &|p| [-0.5, p[1], 0.0]);
            }
            if to > 0.5 - over {
                l = cut(&l, &|p| 0.5 - p[0], &|p| [0.5, p[1], 0.0]);
            }
            if l.len() < 3 {
                continue;
            }
            // (what the cut added along the edge of the world follows its curve)
            let mut shape: Shape = Vec::with_capacity(l.len());
            for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
                shape.push((self.flat(a.p[0], a.p[1]), a.bare));
                if a.p[0].abs() >= 0.5 && a.p[0] == b.p[0] {
                    let n = ((b.p[1] - a.p[1]).abs() / step).ceil().min(400.0) as usize;
                    for i in 1..n {
                        let lat = a.p[1] + (b.p[1] - a.p[1]) * (i as f64 / n as f64);
                        shape.push((self.flat(a.p[0], lat), true));
                    }
                }
            }
            out.push(shape);
        }
        out
    }

    fn on_globe(&self, ring: &[Raw], step: f64, over: f64) -> Option<Shape> {
        // (a land around the pole is cut from it to the 180th meridian: here it is whole)
        let whole: Vec<Raw> = ring.iter().filter(|p| p.1 > POLE).copied().collect();
        let mut l = corners(&whole, step, over, true);
        let mut seen = 0;
        for c in &mut l {
            c.p = self.dir(c.p[0], c.p[1]);
            seen += usize::from(c.p[2] >= 0.0);
        }
        if seen == 0 {
            return None;
        }
        let r = self.radius();
        let on = |p: &Dir| (p[0] * r, -p[1] * r);
        if seen == l.len() {
            return Some(l.iter().map(|c| (on(&c.p), c.bare)).collect());
        }
        // what goes over the edge follows it to where it comes back
        let l = cut(&l, &|p| p[2], &edge_of);
        let mut shape: Shape = Vec::with_capacity(l.len() + 16);
        for (a, b) in l.iter().zip(l.iter().cycle().skip(1)) {
            shape.push((on(&a.p), a.bare));
            if a.bare && a.p[2] == 0.0 && b.p[2] == 0.0 {
                around(&a.p, &b.p, (0, 6), &mut |p| shape.push((on(&p), true)));
            }
        }
        Some(shape)
    }

    /// Whether (`dx`, `dy`), in pixels from the middle, is in the world.
    pub(super) fn holds(&self, dx: f64, dy: f64) -> bool {
        if self.plan == Plan::Globe {
            let r = self.radius();
            return dx * dx + dy * dy <= r * r;
        }
        let high = 0.5 - self.y - dy / self.side;
        high.abs() <= self.plan.top()
            && dx.abs() <= self.plan.row(self.plan.latitude(high)).0 * self.side / 2.0
    }

    /// The outline of the world itself, in pixels from the middle.
    pub(super) fn world(&self) -> Vec<Pt> {
        if self.plan == Plan::Globe {
            let r = self.radius();
            return (0..120)
                .map(|i| {
                    let (s, c) = turned(f64::from(i) * 3.0);
                    (s * r, c * r)
                })
                .collect();
        }
        let side = |t: f64| (-45..=45).map(move |i| (t, f64::from(i) * 2.0));
        side(0.5)
            .chain(side(-0.5).rev())
            .map(|(t, lat)| self.flat(t, lat))
            .collect()
    }

    /// The parts in sight of a line through the places `line`: each point with how far along the
    /// line it is, 0 to 1. A line over the edge of a plan goes on from the other edge.
    pub(super) fn line(&self, line: &[Pt]) -> Vec<Vec<(Pt, f64)>> {
        let along = |i: usize| i as f64 / (line.len().max(2) - 1) as f64;
        if self.plan == Plan::Globe {
            let r = self.radius();
            let l: Vec<Dir> = line.iter().map(|p| self.dir(p.0, p.1)).collect();
            let mut out: Vec<Vec<(Pt, f64)>> = vec![Vec::new()];
            for (i, p) in l.iter().enumerate() {
                let was = i.checked_sub(1).and_then(|i| l.get(i));
                if let Some(q) = was.filter(|q| (q[2] >= 0.0) != (p[2] >= 0.0)) {
                    let t = q[2] / (q[2] - p[2]);
                    let e = edge_of(between(q, p, t));
                    if q[2] < 0.0 {
                        out.push(Vec::new());
                    }
                    if let Some(l) = out.last_mut() {
                        l.push((
                            (e[0] * r, -e[1] * r),
                            along(i - 1) + (along(i) - along(i - 1)) * t,
                        ));
                    }
                }
                if let (true, Some(l)) = (p[2] >= 0.0, out.last_mut()) {
                    l.push(((p[0] * r, -p[1] * r), along(i)));
                }
            }
            out.retain(|l| l.len() > 1);
            return out;
        }
        let l: Vec<Pt> = line
            .iter()
            .map(|p| (wrapped((p.0 + 180.0) / 360.0 - self.x), p.1))
            .collect();
        let mut out: Vec<Vec<(Pt, f64)>> = vec![Vec::new()];
        for (i, p) in l.iter().enumerate() {
            let was = i.checked_sub(1).and_then(|i| l.get(i));
            if let Some(q) = was.filter(|q| (p.0 - q.0).abs() > 0.5) {
                let edge = if q.0 > 0.0 { 0.5 } else { -0.5 };
                let t = (edge - q.0) / (p.0 + 2.0 * edge - q.0);
                let lat = q.1 + (p.1 - q.1) * t;
                let at = along(i - 1) + (along(i) - along(i - 1)) * t;
                if let Some(l) = out.last_mut() {
                    l.push((self.flat(edge, lat), at));
                }
                out.push(vec![(self.flat(-edge, lat), at)]);
            }
            if let Some(l) = out.last_mut() {
                l.push((self.flat(p.0, p.1), along(i)));
            }
        }
        out.retain(|l| l.len() > 1);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::map_data::data;
    use super::*;

    /// Poses of every plan: the world and nearer, over the equator and far from it.
    fn poses() -> Vec<Pose> {
        let mut out = Vec::new();
        for plan in ALL {
            for (lon, lat, side) in [
                (0.0, 0.0, 700.0),
                (150.0, 20.0, 900.0),
                (-90.0, -45.0, 2000.0),
                (179.9, 62.0, 40_000.0),
            ] {
                let y = if plan == Plan::Globe {
                    lat / 360.0
                } else {
                    plan.row(lat).1
                };
                out.push(Pose {
                    plan,
                    x: lon / 360.0 + 0.5,
                    y: 0.5 - y,
                    side,
                });
            }
        }
        out
    }

    fn apart(a: Pt, b: Pt) -> f64 {
        (a.0 - b.0).hypot(a.1 - b.1)
    }

    #[test]
    fn a_place_goes_to_the_page_and_back() {
        for pose in poses() {
            let (mut seen, mut hidden) = (0, 0);
            for lon in (-179..180).step_by(13) {
                for lat in (-84..85).step_by(7) {
                    let (lon, lat) = (f64::from(lon), f64::from(lat));
                    let Some(p) = pose.put(lon, lat) else {
                        hidden += 1;
                        continue;
                    };
                    seen += 1;
                    let (a, b) = pose.place(p.0, p.1).unwrap();
                    let wide = lat.to_radians().cos();
                    let off = (wrapped((a - lon) / 360.0) * 360.0 * wide).hypot(b - lat);
                    // (at the globe's edge a pixel is a wide land)
                    let edge = pose.plan == Plan::Globe && p.0.hypot(p.1) > 0.999 * pose.radius();
                    assert!(off < 0.01 || edge, "{pose:?} {lon} {lat}: {a} {b}");
                }
            }
            assert!(seen > 300, "{pose:?}");
            assert_eq!(hidden > 0, pose.plan == Plan::Globe, "{pose:?}");
            // and from the page
            for (dx, dy) in [(0.0, 0.0), (60.0, -40.0), (-90.0, 70.0), (100.0, 5.0)] {
                if let Some((lon, lat)) = pose.place(dx, dy) {
                    let q = pose.put(lon, lat).unwrap();
                    assert!(apart(q, (dx, dy)) < 0.05, "{pose:?} {dx} {dy}: {q:?}");
                }
            }
            assert!(pose.place(0.0, 0.0).is_some());
            assert!(pose.place(0.0, pose.side).is_none(), "{pose:?}");
        }
    }

    /// The published shapes: Equal Earth is 2.05458 times wider than high, and a surface of the page
    /// is the same surface of the earth from the equator to the poles; Mercator's is not.
    #[test]
    fn equal_earth_keeps_surfaces() {
        assert!((0.5 / Plan::EqualEarth.top() - 2.05458).abs() < 1e-4);
        assert!((Plan::NaturalEarth.top() * 2.0 - 0.52).abs() < 1e-3);
        let surface = |plan: Plan, lat: f64| {
            let (a, b) = (plan.row(lat - 0.5), plan.row(lat + 0.5));
            let earth = (lat + 0.5).to_radians().sin() - (lat - 0.5).to_radians().sin();
            (a.0 + b.0) / 2.0 * (b.1 - a.1) / earth
        };
        for lat in (-85..=85).step_by(5) {
            let lat = f64::from(lat);
            let ratio = surface(Plan::EqualEarth, lat) / surface(Plan::EqualEarth, 0.0);
            assert!((ratio - 1.0).abs() < 1e-3, "{lat}: {ratio}");
        }
        assert!(surface(Plan::Mercator, 60.0) > 3.0 * surface(Plan::Mercator, 0.0));
    }

    #[test]
    fn the_place_under_the_pointer_stays_under_it() {
        for pose in poses() {
            let at = (50.0, -30.0);
            let Some((lon, lat)) = pose.place(at.0, at.1) else {
                continue;
            };
            let near = pose.zoomed(pose.side * 1.6, at.0, at.1);
            let p = near.put(lon, lat).unwrap();
            assert!(apart(p, at) < 0.5, "{pose:?}: {p:?}");
            let by = (12.0, 7.0);
            let p = pose.moved(at, by).put(lon, lat).unwrap();
            assert!(apart(p, (at.0 + by.0, at.1 + by.1)) < 0.5, "{pose:?}: {p:?}");
        }
    }

    /// A globe pulled or brought nearer anywhere, its edge too, keeps the place under the pointer.
    #[test]
    fn a_globe_pulled_near_its_edge_follows_the_pointer() {
        for (lon, lat) in [(0.0, 0.0), (100.0, 40.0), (-70.0, -35.0), (179.0, 10.0)] {
            let pose = Pose {
                plan: Plan::Globe,
                x: lon / 360.0 + 0.5,
                y: 0.5 - lat / 360.0,
                side: 2000.0,
            };
            let r = pose.radius();
            for i in 0..12 {
                let (s, c) = turned(f64::from(i) * 30.0);
                let at = (0.96 * r * c, 0.96 * r * s);
                let place = pose.place(at.0, at.1).unwrap();
                // (towards the middle, and along the edge)
                for by in [
                    (-40.0 * c, -40.0 * s),
                    (-20.0 * c - 15.0 * s, -20.0 * s + 15.0 * c),
                ] {
                    let to = pose.moved(at, by);
                    let want = (at.0 + by.0, at.1 + by.1);
                    let p = to.put(place.0, place.1).unwrap();
                    // (the north stays up: no turn takes a pole past the top)
                    let poled = (0.5 - to.y).abs() > 0.2499;
                    assert!(poled || apart(p, want) < 0.5, "{lon} {lat} {i}: {p:?} {want:?}");
                }
                let to = pose.zoomed(pose.side * 1.3, at.0, at.1);
                let p = to.put(place.0, place.1).unwrap();
                let poled = (0.5 - to.y).abs() > 0.2499;
                assert!(poled || apart(p, at) < 0.5, "{lon} {lat} {i}: {p:?} {at:?}");
            }
        }
    }

    fn surface(s: &Shape) -> f64 {
        s.iter()
            .zip(s.iter().cycle().skip(1))
            .map(|((a, _), (b, _))| a.0 * b.1 - b.0 * a.1)
            .sum::<f64>()
            .abs()
            / 2.0
    }

    fn holds(s: &Shape, p: Pt) -> bool {
        let over = |((a, _), (b, _)): &(&(Pt, bool), &(Pt, bool))| {
            (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0
        };
        s.iter().zip(s.iter().cycle().skip(1)).filter(over).count() % 2 == 1
    }

    /// Wherever the world is cut, the lands have the same surface, no border crosses the map, and
    /// Russia, Fiji and Antarctica are on both sides of the cut.
    #[test]
    fn outlines_are_cut_and_closed_at_the_edge_of_the_world() {
        let lands = |pose: &Pose| -> Vec<Shape> {
            let all = data().world_raw.iter();
            all.flat_map(|(_, r)| pose.shapes(r, 1e9)).collect()
        };
        for plan in [Plan::Mercator, Plan::EqualEarth, Plan::NaturalEarth] {
            let mut all = Vec::new();
            for center in [0.0, 11.0, -90.0, 150.0, 178.0, 179.999, -180.0, -169.0] {
                let pose = Pose {
                    plan,
                    x: center / 360.0 + 0.5,
                    y: 0.5,
                    side: 1000.0,
                };
                let shapes = lands(&pose);
                for s in &shapes {
                    for ((a, bare), (b, _)) in s.iter().zip(s.iter().cycle().skip(1)) {
                        assert!(*bare || apart(*a, *b) < 45.0, "{plan:?} {center}: {a:?} {b:?}");
                    }
                }
                all.push(shapes.iter().map(surface).sum::<f64>());
                for (lon, lat) in [
                    (177.0, 66.0),
                    (-175.0, 66.5),
                    (105.0, 60.0),
                    (178.0, -17.8),
                    (20.0, -80.0),
                    (179.5, -84.9),
                    (-179.5, -84.9),
                    (-60.0, -10.0),
                ] {
                    let p = pose.put(lon, lat).unwrap();
                    assert!(
                        shapes.iter().any(|s| holds(s, p)),
                        "{plan:?} from {center}: {lon} {lat}"
                    );
                }
                assert!(!shapes.iter().any(|s| holds(s, pose.put(-150.0, 30.0).unwrap())));
            }
            let most = all.iter().fold(0.0f64, |a, v| a.max(*v));
            let least = all.iter().fold(f64::MAX, |a, v| a.min(*v));
            assert!(most / least < 1.01, "{plan:?}: {all:?}");
            if plan == Plan::EqualEarth {
                // the lands are 29 % of the earth
                let world: Shape = Pose {
                    plan,
                    x: 0.5,
                    y: 0.5,
                    side: 1000.0,
                }
                .world()
                .into_iter()
                .map(|p| (p, false))
                .collect();
                let part = most / surface(&world);
                assert!((0.27..0.31).contains(&part), "{part}");
            }
        }
    }

    /// On a globe turned any way, a place is on land or at sea as it is on the earth, and no outline
    /// goes out of the disc.
    #[test]
    fn a_globe_shows_the_lands_in_front() {
        let points = [
            (105.0, 60.0, true),
            (177.0, 66.0, true),
            (178.0, -17.8, true),
            (0.0, -80.0, true),
            (179.9, -86.0, true),
            (10.0, -89.5, true),
            (-100.0, 40.0, true),
            (20.0, 5.0, true),
            (134.0, -25.0, true),
            (-30.0, 0.0, false),
            (-150.0, 30.0, false),
            (80.0, -30.0, false),
            (0.0, 88.0, false),
        ];
        let mut seen = 0;
        for lon in (-180..180).step_by(30) {
            for lat in [-90.0, -40.0, 0.0, 35.0, 90.0] {
                let pose = Pose {
                    plan: Plan::Globe,
                    x: f64::from(lon) / 360.0 + 0.5,
                    y: 0.5 - lat / 360.0,
                    side: 1500.0,
                };
                let all = data().world_raw.iter();
                let shapes: Vec<Shape> = all.flat_map(|(_, r)| pose.shapes(r, 1e9)).collect();
                let r = pose.radius();
                for (p, _) in shapes.iter().flatten() {
                    assert!(p.0.hypot(p.1) <= r + 1e-6, "{lon} {lat}: {p:?}");
                }
                for (a, b, land) in points {
                    // (by the edge, a land of coarse outlines is a line)
                    let Some(p) = pose.put(a, b).filter(|p| p.0.hypot(p.1) < 0.97 * r) else {
                        continue;
                    };
                    seen += 1;
                    let on = shapes.iter().any(|s| holds(s, p));
                    assert_eq!(on, land, "from {lon} {lat}: {a} {b}");
                }
            }
        }
        assert!(seen > 200, "{seen}");
    }

    /// A way over the earth is the shortest, and one over the edge of a plan goes on from the other.
    #[test]
    fn a_way_goes_round_the_short_way() {
        let (tokyo, los_angeles) = ((139.7, 35.7), (-118.2, 34.0));
        let way = great_circle(tokyo, los_angeles);
        assert_eq!(way.len(), 33);
        assert!(way.iter().any(|p| p.1 > 45.0));
        assert!(way.iter().all(|p| p.0.abs() > 100.0), "{way:?}");
        let pose = |x: f64| Pose {
            plan: Plan::EqualEarth,
            x,
            y: 0.5,
            side: 1000.0,
        };
        let (here, split) = (pose(0.0).line(&way), pose(0.5).line(&way));
        assert_eq!((here.len(), split.len()), (1, 2));
        let end = split[0].last().unwrap().0;
        let next = split[1][0].0;
        assert!((end.0 + next.0).abs() < 1e-6 && (end.1 - next.1).abs() < 1e-6 && end.0 > 300.0);
        // opposite places, and a place and itself
        assert!(great_circle((0.0, 0.0), (180.0, 0.0)).iter().any(|p| p.1 > 80.0));
        assert!(great_circle(tokyo, tokyo).iter().all(|p| apart(*p, tokyo) < 0.01));
    }
}

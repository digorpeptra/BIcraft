//! BIcraft Map (docs/formats/chart-pack.md "Map"): one map in four styles (`mapStyle`): bubbles
//! on a pale land, flows from an origin to a destination, areas coloured in steps, and the density
//! of many points, as tiles, dots or a halo ([`super::map_density`]). The land is Natural Earth's,
//! drawn from what the visual carries ([`super::map_data`]): nothing is asked of a network. A
//! location is looked up as Power BI's native map is drawn ([`crate::places`]); one that is on no
//! place is counted and named under the drawing. The reader zooms and moves the map (the input's
//! `view`); at first it fits its data.
//!
//! A new style is one more arm of [`layout`]'s `match`: the places, the frame, the land, the labels
//! and the legend are shared. The plan of the world and its centre are settings ([`super::map_plan`]);
//! without them the map is Mercator's, drawn from the world's square. The Rust twin of `crates/engine/src/chart_pack/map.ts`.
//!
//! Role: render map-visual

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use super::map_data::{MapData, Pt, Raw, at, data, ring_of, world};
use super::map_density::{self as density, Asked, Field, Grid, Scale};
use super::map_own::{self, Own};
use super::map_plan::{PLANS, Plan, Pose, Shape, great_circle, wrapped};
use super::{
    Out, PAD, cell_label, cell_num, cell_text, circle, fit, highlighted, hl_num, lang_of, legend,
    legend_aside, legend_foot, legend_place, legend_row, legend_title, line, look_of, named, opt_bool,
    opt_color, opt_enum, opt_num, options_of, other_ink, places_of, poly, rect, rows_of, text_in,
};
use crate::direction::Kept;
use crate::identity::Mark as Is;
use crate::inks::Ink;
use crate::legends::Key;
use crate::look::{Look, Tint, contrast, mix, text_w, width_units};
use crate::places::{self, Beside, Meaning, Miss, Place};
use crate::regions::regions;
use crate::spec::{Prim, TextOpts, dressed, r2};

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
/// The same over outlines of one's own, which may be those of a town.
const LEAST_OWN: f64 = 0.4;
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
/// What a flow leaves free inside the outline of a round world, so that the outline shows whole.
const CLEAR: f64 = 1.0;
/// The side of a button over the map.
const BUTTON: f64 = 22.0;

/// The columns of a row.
const LOCATION: usize = 0;
const LATITUDE: usize = 1;
const LONGITUDE: usize = 2;
const DESTINATION: usize = 3;
const LEGEND: usize = 4;
/// The role whose fields say where a location is (its continent, country, region), from the widest.
pub const WITHIN: &str = "within";
/// The most fields of that role.
pub const MAX_WITHIN: usize = 3;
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
    /// The plan of the world it is of.
    pub plan: Plan,
}

impl View {
    pub(crate) fn json(&self) -> Value {
        let mut v = json!({"x": self.x, "y": self.y, "side": self.side, "least": self.least, "most": self.most,
            "area": self.area, "whole": self.whole});
        if self.plan != Plan::Mercator {
            v["plan"] = json!(self.plan.name());
        }
        v
    }
}

/// Where the map is and what part of the world it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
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
    /// The plan of the world where one, or a centre, is set; none: the world's square as it is.
    turned: Option<Plan>,
}

impl Frame {
    fn pose(&self, plan: Plan) -> Pose {
        Pose {
            plan,
            x: self.cx,
            y: self.cy,
            side: self.s,
        }
    }

    /// Where a place is on screen, `p` in the world's square and `geo` its longitude and latitude;
    /// nowhere (no number) on the far side of a globe.
    fn spot(&self, p: Pt, geo: Pt) -> Pt {
        let Some(plan) = self.turned else {
            return self.to(p);
        };
        let m = self.mid();
        self.pose(plan)
            .put(geo.0, geo.1)
            .map_or((f64::NAN, f64::NAN), |q| (m.0 + q.0, m.1 + q.1))
    }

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

    /// The outline of the world on screen, on a plan that is set.
    fn rim(&self) -> Vec<Pt> {
        let m = self.mid();
        let world = self.turned.map(|plan| self.pose(plan).world());
        let l = world.unwrap_or_default().into_iter();
        l.map(|p| (m.0 + p.0, m.1 + p.1)).collect()
    }

    /// Whether `p` is in the world drawn.
    fn in_world(&self, p: Pt) -> bool {
        let m = self.mid();
        self.turned
            .is_none_or(|plan| self.pose(plan).holds(p.0 - m.0, p.1 - m.1))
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
        let half = if self.turned.is_some() {
            f64::INFINITY
        } else {
            self.s / 2.0
        };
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
    /// The longitude and the latitude of both.
    geo: Pt,
    geo_to: Pt,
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
    geo: Pt,
    place: Option<Place>,
}

/// The locations that are on no place, and those that could be another, each once.
#[derive(Debug, Default)]
struct Doubts {
    /// Several places have the name, and nothing says which.
    several: Vec<String>,
    /// A number alone, which is a department only beside its country.
    numbers: Vec<String>,
    missing: Vec<String>,
    guessed: Vec<String>,
    seen: HashSet<(Doubt, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Doubt {
    Several,
    Number,
    Missing,
    Guessed,
}

impl Doubts {
    fn add(&mut self, why: Doubt, name: String) {
        if self.seen.insert((why, name.clone())) {
            match why {
                Doubt::Several => &mut self.several,
                Doubt::Number => &mut self.numbers,
                Doubt::Missing => &mut self.missing,
                Doubt::Guessed => &mut self.guessed,
            }
            .push(name);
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
    let p = ((lon * 100.0).round() as i32, (lat * 100.0).round() as i32);
    Some(Spot {
        at: at(p),
        geo: (f64::from(p.0) / 100.0, f64::from(p.1) / 100.0),
        place: Some(place),
    })
}

/// Whether a text is the number of a department, a province or a canton, without its country.
fn short_number(text: &str) -> bool {
    let t = text.trim();
    (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit())
}

/// What the fields of the Country, region role say of each row, from the widest: the input's
/// `within`, `{meaning, values}` for each (map.ts `withinOf`).
fn within_of(input: &Value) -> Vec<(Meaning, Vec<String>)> {
    let l = input.get("within").and_then(Value::as_array);
    l.into_iter()
        .flatten()
        .take(MAX_WITHIN)
        .map(|f| {
            let said = f.get("meaning").and_then(Value::as_str).unwrap_or("");
            let values = f.get("values").and_then(Value::as_array);
            let texts = values.into_iter().flatten().map(|v| cell_text(Some(v)));
            (Meaning::of(said), texts.take(MAX_ROWS).collect())
        })
        .collect()
}

/// The place of each row's column `k`, by name or code.
fn placed(
    input: &Value,
    own: Option<&Own>,
    rows: &[&[Value]],
    k: usize,
    doubts: &mut Doubts,
) -> Vec<Option<Spot>> {
    let texts: Vec<String> = rows.iter().map(|r| cell_text(r.get(k))).collect();
    // (outlines of one's own: a location is one of theirs, or is not found)
    if let Some(own) = own {
        return texts
            .iter()
            .zip(rows)
            .map(|(t, r)| {
                let found = own.find(t).and_then(|i| Some((i, own.at(i)?)));
                if found.is_none() && !t.trim().is_empty() {
                    doubts.add(Doubt::Missing, cell_label(input, k, r.get(k)));
                }
                found.map(|(i, geo)| Spot {
                    at: world(geo.0, geo.1),
                    geo,
                    place: Some(Place::Own(i)),
                })
            })
            .collect();
    }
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
    // (the fields above the location first, as a hierarchy's upper levels)
    let above = if k == LOCATION {
        within_of(input)
    } else {
        Vec::new()
    };
    let mut read: HashMap<Vec<&str>, Beside> = HashMap::new();
    let asked: Vec<(Option<&str>, Beside)> = texts
        .iter()
        .zip(&legends)
        .enumerate()
        .map(|(i, (t, l))| {
            let mut said: Vec<&str> = Vec::with_capacity(above.len() + 1);
            said.extend(above.iter().map(|(_, v)| v.get(i).map_or("", String::as_str)));
            said.push(if says { l.as_str() } else { "" });
            let by = *read.entry(said).or_insert_with_key(|said| {
                let of = above.iter().map(|(m, _)| *m).chain([meaning(input, LEGEND)]);
                places::beside(said.iter().copied().zip(of))
            });
            (Some(t.as_str()), by)
        })
        .collect();
    places::place_all(&asked, meaning(input, k))
        .into_iter()
        .zip(rows)
        .map(|(a, r)| {
            let found = a.and_then(|a| Some((spot(a.place.ok()?)?, a.guessed)));
            let why = match &found {
                Some((_, guessed)) => guessed.then_some(Doubt::Guessed),
                None if a.is_some_and(|a| a.place == Err(Miss::Several)) => Some(Doubt::Several),
                None if short_number(&cell_text(r.get(k))) => Some(Doubt::Number),
                None => Some(Doubt::Missing),
            };
            if let Some(why) = why {
                doubts.add(why, cell_label(input, k, r.get(k)));
            }
            found.map(|(s, _)| s)
        })
        .collect()
}

/// The place of each row: its latitude and longitude, else what its location names.
fn spots(input: &Value, own: Option<&Own>, rows: &[&[Value]], doubts: &mut Doubts) -> Vec<Option<Spot>> {
    if !(named(input, LATITUDE) && named(input, LONGITUDE)) {
        return placed(input, own, rows, LOCATION, doubts);
    }
    rows.iter()
        .map(|r| {
            let (lat, lon) = (cell_num(r.get(LATITUDE)), cell_num(r.get(LONGITUDE)));
            let ok = lat
                .zip(lon)
                .filter(|(a, b)| (-90.0..=90.0).contains(a) && (-180.0..=180.0).contains(b));
            if ok.is_none() {
                doubts.add(
                    Doubt::Missing,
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
                geo: (lon, lat),
                place: None,
            })
        })
        .collect()
}

/// The bounds a place asks the view for, in the world's square: a country's main land, a region,
/// a continent, a point.
fn bounds(d: &MapData, own: Option<&Own>, m: &Mark) -> [f64; 4] {
    if let Some(Place::Own(i)) = m.place
        && let Some(b) = own.and_then(|o| o.bounds(i))
    {
        return b;
    }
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

/// The shortest stretch of the world's turn that holds every `from`–`to`: its start and its length;
/// `strict`: also when it is nearly all of it.
fn stretch(boxes: &[[f64; 4]], strict: bool) -> (f64, f64) {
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
    if long > 0.8 && !over && !strict {
        (0.0, 1.0)
    } else {
        (gap.1, long)
    }
}

/// The view of a map at (`x`, `y`), `w`×`h`: the reader's (the input's `view`), else the one that
/// fits `boxes` with `pad` pixels around, `narrowest` degrees wide at least.
fn frame(
    input: &Value,
    boxes: &[[f64; 4]],
    (x, y, w, h): (f64, f64, f64, f64),
    pad: f64,
    narrowest: f64,
) -> Frame {
    let least = w.min(h / (LANDS.1 - LANDS.0)).max(1.0).floor();
    let given: Vec<f64> = input
        .get("view")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|v| cell_num(Some(v))).collect())
        .unwrap_or_default();
    let (cx, cy, s, whole) = if let [a, b, c] = given.as_slice() {
        (a / UNIT, b / UNIT, *c, false)
    } else {
        let (x0, long) = stretch(boxes, false);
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
            s.min(w / (narrowest / 360.0)),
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
        turned: None,
    }
}

/// The centres (`mapCenter`): where the world is looked at from.
const CENTERS: &[&str] = &["auto", "data", "africa", "americas", "pacific", "custom"];

/// The plan and the centre that are set.
#[derive(Debug, Clone, Copy)]
struct Turned {
    plan: Plan,
    /// The longitude and the latitude of the centre, in degrees; none: the data's.
    lon: Option<f64>,
    lat: Option<f64>,
    /// On the data even when it is all round the world.
    strict: bool,
}

/// What the options set of the plan and of the centre; none: the map as it always was.
fn turned_of(o: &Value, style: &str) -> Option<Turned> {
    let mut plan = Plan::of(opt_enum(o, "mapPlan", PLANS, "mercator"));
    if plan == Plan::Mercator && style == "areas" && opt_bool(o, "fairAreas", false) {
        plan = Plan::EqualEarth;
    }
    let number = |k: &str, most: f64| Some(opt_num(o, k, -most, most, f64::NAN)).filter(|v| v.is_finite());
    let typed = number("centerLongitude", 180.0);
    let center = opt_enum(o, "mapCenter", CENTERS, "auto");
    let (lon, lat) = match center {
        // (between the two, the world is cut in the Bering Strait, then in the Atlantic)
        "africa" => (Some(11.0), Some(20.0)),
        "americas" => (Some(-90.0), Some(10.0)),
        "pacific" => (Some(150.0), Some(10.0)),
        "custom" => (Some(typed.unwrap_or(0.0)), None),
        "data" => (None, None),
        _ => (typed, None),
    };
    (plan != Plan::Mercator || center == "data" || lon.is_some()).then(|| Turned {
        plan,
        lon,
        lat: number("centerLatitude", 90.0).or(lat),
        strict: center == "data",
    })
}

/// [`frame`] for a plan or a centre that is set: the centre is the middle of the first view, which
/// holds all of `boxes` and of the flows `lines`; a globe is seen whole.
fn turned_frame(
    input: &Value,
    t: &Turned,
    (boxes, lines): (&[[f64; 4]], &[Vec<Pt>]),
    (x, y, w, h): (f64, f64, f64, f64),
    pad: f64,
    narrowest: f64,
) -> Frame {
    let (plan, top) = (t.plan, t.plan.top());
    // (a round world keeps its outline off the edges)
    let least = match plan {
        Plan::Mercator => w.min(h / (LANDS.1 - LANDS.0)),
        Plan::Globe => (w.min(h) - 8.0) / (2.0 * top),
        _ => (w - 8.0).min((h - 8.0) / (2.0 * top)),
    };
    let least = least.max(1.0).floor();
    let mut f = frame(input, &[], (x, y, w, h), pad, narrowest);
    f.turned = Some(plan);
    f.least = least;
    if f.whole {
        let (x0, long) = stretch(boxes, t.strict);
        let cx = t.lon.map_or(x0 + long / 2.0, |l| l / 360.0 + 0.5);
        // how far the data goes on each side of the centre, and up and down
        let mut far = 0.0f64;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut reach = |t: f64, lat: f64| {
            let (long, up) = plan.row(lat);
            far = far.max(t.abs() * if plan == Plan::Globe { 1.0 } else { long });
            // (a globe's rows are sines: its middle is a latitude)
            let up = if plan == Plan::Globe { lat / 360.0 } else { up };
            low = low.min(up);
            high = high.max(up);
        };
        for b in boxes {
            let lat = |y: f64| Plan::Mercator.latitude(0.5 - y);
            let (south, north) = (lat(b[3]), lat(b[1]));
            let (a, z) = (wrapped(b[0] - cx), wrapped(b[2] - cx));
            // (a land over the edge of the world is on both sides)
            let a = if a > z || b[2] - b[0] >= 1.0 { 0.5 } else { a };
            for lat in [south, north, 0f64.clamp(south.min(north), north)] {
                reach(a, lat);
                reach(z, lat);
            }
        }
        for p in lines.iter().flatten() {
            reach(wrapped((p.0 + 180.0) / 360.0 - cx), p.1);
        }
        if low > high {
            (far, low, high) = (0.5, 0.5 - LANDS.1, 0.5 - LANDS.0);
        }
        f.cx = cx;
        f.cy = 0.5 - (low + high) / 2.0;
        f.s = ((w - 2.0 * pad) / (2.0 * far).max(1e-9))
            .min((h - 2.0 * pad) / (high - low).max(1e-9))
            .min(w / (narrowest / 360.0));
        if plan == Plan::Globe {
            let lat = t.lat.unwrap_or(((low + high) * 180.0).clamp(-60.0, 60.0));
            (f.cy, f.s) = (0.5 - lat / 360.0, least);
        } else if plan.is_round() && far > 0.4 {
            // nearly all of it: the world and its outline
            (f.cy, f.s) = (0.5, least);
        }
    }
    f.s = f.s.max(least).min(MOST_SIDE.max(least)).floor();
    let held = f.pose(plan).held(h);
    let unit = |v: f64| (v * UNIT + 0.5).floor() / UNIT;
    // (rounded to a whole turn is no turn)
    (f.cx, f.cy) = (unit(held.x) % 1.0, unit(held.y));
    f
}

/// What a flow follows, in degrees: the shortest way over the earth, or on Mercator's plan the same
/// curve as without a centre.
fn way_of(m: &Mark, plan: Plan) -> Vec<Pt> {
    if plan != Plan::Mercator {
        return great_circle(m.geo, m.geo_to);
    }
    bent(m.at, m.to)
        .into_iter()
        .map(|p| (p.0 * 360.0 - 180.0, Plan::Mercator.latitude(0.5 - p.1)))
        .collect()
}

/// The curve from `a` to `b`.
fn bent(a: Pt, b: Pt) -> Vec<Pt> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let c = ((a.0 + b.0) / 2.0 + dy * BEND, (a.1 + b.1) / 2.0 - dx * BEND);
    (0..=PIECES)
        .map(|i| {
            let t = i as f64 / PIECES as f64;
            let u = 1.0 - t;
            (
                u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0,
                u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1,
            )
        })
        .collect()
}

/// `ring` cut at the outline of the world, `rim`, where it goes over it.
fn within(f: &Frame, rim: &[Pt], ring: Vec<Pt>) -> Vec<Pt> {
    if ring.iter().all(|p| f.in_world(*p)) {
        ring
    } else {
        cut_to(ring, rim, 0.0)
    }
}

/// The faint band along a curve that takes the pointer and the focus, `half` pixels on each side.
fn band_of(pts: &[Pt], half: f64) -> Vec<Pt> {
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
    band
}

/// `ring` cut at the four sides of `b`.
fn cut_box(mut ring: Vec<Pt>, b: &Box4) -> Vec<Pt> {
    for (up, at, more) in [
        (false, b[0], true),
        (false, b[2], false),
        (true, b[1], true),
        (true, b[3], false),
    ] {
        ring = cut_side(&ring, up, at, more);
    }
    ring
}

/// The part of the line from `a` to `b` in the box `c`.
fn cut_line(a: Pt, b: Pt, c: &Box4) -> Option<(Pt, Pt)> {
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (at, by, lo, hi) in [(a.0, b.0 - a.0, c[0], c[2]), (a.1, b.1 - a.1, c[1], c[3])] {
        if by.abs() < 1e-12 {
            if at < lo || at > hi {
                return None;
            }
            continue;
        }
        let (p, q) = ((lo - at) / by, (hi - at) / by);
        from = from.max(p.min(q));
        to = to.min(p.max(q));
    }
    let on = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    (from < to).then(|| {
        (
            if from > 0.0 { on(from) } else { a },
            if to < 1.0 { on(to) } else { b },
        )
    })
}

/// Draws the line through `pts` where it is in the box `c`; a point with `true` is not joined to the
/// next.
fn stroke_in(out: &mut Vec<Prim>, pts: &[(Pt, bool)], closed: bool, c: &Box4, color: &str, width: f64) {
    let mut run: Vec<Pt> = Vec::new();
    let mut push = |run: &mut Vec<Pt>| {
        if run.len() > 1 {
            out.push(Prim::Path {
                points: run.iter().map(|p| (r2(p.0), r2(p.1))).collect(),
                stroke: color.to_string(),
                width: r2(width),
                ink: Ink::Plain,
            });
        }
        run.clear();
    };
    let ends = pts.iter().skip(1).chain(pts.iter().take(usize::from(closed)));
    for ((a, bare), (b, _)) in pts.iter().zip(ends) {
        match cut_line(*a, *b, c).filter(|_| !bare) {
            Some((p, q)) => {
                if run.last() != Some(&p) {
                    push(&mut run);
                    run.push(p);
                }
                run.push(q);
            }
            None => push(&mut run),
        }
    }
    push(&mut run);
}

/// [`land`] on a plan that is set: `ring` in degrees.
fn land_on(
    out: &mut Vec<Prim>,
    f: &Frame,
    plan: Plan,
    ring: &[Raw],
    fill: &str,
    border: &str,
    width: f64,
) -> Vec<usize> {
    let mut filled = Vec::new();
    let (c, m) = (f.cut(), f.mid());
    for shape in f.pose(plan).shapes(ring, f.h / 2.0 + 2.0) {
        let mut pts: Shape = Vec::with_capacity(shape.len());
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for (p, bare) in shape {
            let q = (m.0 + p.0, m.1 + p.1);
            b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
            match pts.last_mut() {
                Some(l) if (l.0.0 - q.0).abs() + (l.0.1 - q.1).abs() < SAME => l.1 &= bare,
                _ => pts.push((q, bare)),
            }
        }
        if (b[2] - b[0] < 1.0 && b[3] - b[1] < 1.0) || !meet(&b, &c) {
            continue;
        }
        let ring = cut_box(pts.iter().map(|p| p.0).collect(), &c);
        if ring.len() < 3 {
            continue;
        }
        filled.push(out.len());
        out.push(poly(&ring, fill, 1.0));
        if !border.is_empty() {
            stroke_in(out, &pts, true, &c, border, width);
        }
    }
    filled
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

/// How far a land goes over the meridian it is cut at, in pixels.
const OVER: f64 = 0.6;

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
            // (the two halves of a land cut at the 180th meridian go over it, so that no line of the
            // sea shows between them)
            let over = if p.0 <= 0.0 {
                -OVER
            } else if p.0 >= 1.0 {
                OVER
            } else {
                0.0
            };
            let q = (sx(p.0) + over, sy(p.1));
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
        let edges = [
            sx(-turn),
            sx(1.0 - turn),
            sx(0.0) - OVER,
            sx(1.0) + OVER,
            c[0],
            c[2],
        ];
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

/// The look of what is drawn over a land of the reader's own colour (`""`: none), when it is dark
/// in a light report or light in a dark one: inks that read on it, scales that start from it.
fn over_land(k: &Look, land: &str) -> Look {
    let mut l = k.clone();
    let night = !land.is_empty() && contrast("#FFFFFF", land) >= contrast("#000000", land);
    if land.is_empty() || night == k.night {
        return l;
    }
    l.night = night;
    l.surface = land.to_string();
    l.label = Tint::new(if night { "#F0EFEC" } else { "#1F1E1C" });
    l.text = Tint::new(&mix(&l.label, land, 0.2));
    l
}

/// The colour of the land unless it is set, a shade paler under a density.
fn land_of(k: &Look, dense: bool) -> String {
    let part = match (k.night, dense) {
        (true, _) => 0.14,
        (_, true) => 0.11,
        _ => 0.13,
    };
    mix(&k.surface, &k.text, part)
}

/// `ring` where it is in the convex outline `rim`, `clear` pixels inside it.
fn cut_to(mut ring: Vec<Pt>, rim: &[Pt], clear: f64) -> Vec<Pt> {
    let edges = || rim.iter().zip(rim.iter().cycle().skip(1));
    let way: f64 = edges().map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    for (a, b) in edges() {
        let free = clear * ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let side = |p: &Pt| ((b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)) * way.signum() - free;
        if ring.iter().all(|p| side(p) >= 0.0) {
            continue;
        }
        let mut out = Vec::with_capacity(ring.len() + 2);
        for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let (from, to) = (side(p), side(q));
            if from >= 0.0 {
                out.push(*p);
            }
            if (from >= 0.0) != (to >= 0.0) {
                let t = from / (from - to);
                out.push((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t));
            }
        }
        ring = out;
    }
    ring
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
    /// The bubbles: their middle and their radius.
    discs: Vec<(Pt, f64)>,
    area: Box4,
    tl: &'a TextOpts,
    halo: String,
    /// The size of the names, their ink, and how much wider than usual the names and the values are.
    name: (f64, String),
    wider: (f64, f64),
    dressed: bool,
    /// Its texts say whether they are names or figures.
    told: bool,
}

/// A line of a mark's words: its text, its weight, its size.
type Line = (String, u16, f64);

impl Words<'_> {
    /// The height of `lines`.
    fn high(lines: &[Line]) -> f64 {
        lines.iter().fold(0.0, |a, l| a + l.2 * 1.2)
    }

    /// The words' lines, a name and a value, and their width.
    fn lines(&self, name: &str, value: &str) -> (Vec<Line>, f64) {
        let mut wide = 0.0f64;
        let mut l: Vec<Line> = Vec::new();
        for (s, weight, size, more) in [
            (name, 600, self.name.0, self.wider.0),
            (value, 400, self.tl.set.size, self.wider.1),
        ] {
            let s = fit(s, size, 150.0);
            if !s.is_empty() {
                wide = wide.max(super::est(&s, size) * more);
                l.push((s, weight, size));
            }
        }
        (l, wide)
    }

    fn free(&self, b: &Box4) -> bool {
        b[0] >= self.area[0]
            && b[1] >= self.area[1]
            && b[2] <= self.area[2]
            && b[3] <= self.area[3]
            && !self.taken.iter().any(|t| meet(t, b))
    }

    /// How clearly box `b` is of the bubble at `p`: 2 when it is nearer to no other bubble, 1 when it is
    /// nearer to `p` than to any other middle, else less, the more so the nearer another is.
    fn clear_of_others(&self, p: Pt, b: &Box4) -> f64 {
        let far = |c: Pt| {
            let dx = (b[0] - c.0).max(c.0 - b[2]).max(0.0);
            let dy = (b[1] - c.1).max(c.1 - b[3]).max(0.0);
            (dx * dx + dy * dy).sqrt()
        };
        let own = far(p);
        let others = || self.discs.iter().filter(|(c, _)| *c != p);
        if others().all(|(c, r)| far(*c) >= r + GAP) {
            return 2.0;
        }
        let least = others().map(|(c, _)| far(*c)).fold(f64::INFINITY, f64::min);
        if least > own { 1.0 } else { least / own.max(1.0) }
    }

    /// Writes `lines` beside the point `p`, `gap` pixels away: on the free side that is the most
    /// clearly its own (the first of equals), or in its own bubble where that holds them and no side is
    /// nearer to no other.
    fn beside(&mut self, out: &mut Vec<Prim>, p: Pt, gap: f64, name: &str, value: &str) {
        let (lines, wide) = self.lines(name, value);
        let high = Self::high(&lines);
        if lines.is_empty() {
            return;
        }
        let (half, foot) = (wide / 2.0 + 1.0, 4.0 + high);
        let own = gap - GAP;
        let held = !self.discs.is_empty() && own > 0.0 && half * half + foot * foot <= own * own;
        let mut best: Option<(f64, &'static str, Pt, Box4)> = None;
        for (i, (anchor, x, y)) in [
            ("start", p.0 + gap, p.1),
            ("end", p.0 - gap, p.1),
            ("middle", p.0, p.1 - gap - high / 2.0),
            ("middle", p.0, p.1 + gap + high / 2.0),
            ("middle", p.0, p.1 + 4.0 + high / 2.0),
        ]
        .into_iter()
        .enumerate()
        .take(if held { 5 } else { 4 })
        {
            let left = match anchor {
                "start" => x,
                "end" => x - wide,
                _ => x - wide / 2.0,
            };
            let b = [left - 1.0, y - high / 2.0, left + wide + 1.0, y + high / 2.0];
            if !self.free(&b) {
                continue;
            }
            // (the words in a bubble are its own, beside them those of another would do as well)
            let clear = if i == 4 { 1.5 } else { self.clear_of_others(p, &b) };
            if best.as_ref().is_none_or(|l| clear > l.0) {
                best = Some((clear, anchor, (x, y), b));
            }
        }
        if let Some((_, anchor, at, b)) = best {
            let halo = self.halo.clone();
            let inks = (self.name.1.clone(), self.tl.set.color.clone());
            self.write(out, &lines, at, anchor, (&inks.0, &inks.1), &halo);
            self.taken.push(b);
        }
    }

    fn write(
        &self,
        out: &mut Vec<Prim>,
        lines: &[Line],
        (x, y): Pt,
        anchor: &'static str,
        (name, value): (&str, &str),
        halo: &str,
    ) {
        let mut top = y - Self::high(lines) / 2.0;
        for (i, (s, weight, size)) in lines.iter().enumerate() {
            let named = *weight == 600;
            let ink = if named { name } else { value };
            let y = if self.dressed {
                top + size * 0.6
            } else {
                y + (i as f64 - (lines.len() as f64 - 1.0) / 2.0) * size * 1.2
            };
            top += size * 1.2;
            let mut p = dressed(text_w(x, y, s.clone(), *size, ink, anchor, 0.0, *weight), self.tl);
            if let Prim::Text { font, .. } = &mut p {
                font.halo = halo.to_string();
                font.value = self.told && !named;
            }
            out.push(p);
        }
    }
}

/// How far a name is from the edge of its bubble.
const GAP: f64 = 3.0;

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

/// A country without an outline further south than this is not kept as a tile of its own.
const FAR_SOUTH: f64 = -45.0;
/// The corners of a round dot cut at an edge.
const ROUND: usize = 24;

/// A density ready to be drawn over one frame.
struct Dense {
    frame: Frame,
    area: Box4,
    /// The radius of a cell.
    size: f64,
    /// The cells that hold points, each a mark whose place is the cell's centre.
    cells: Vec<Mark>,
    /// The tiles of land that hold none.
    empty: Vec<Pt>,
    halo: Option<(Field, Vec<Vec<Pt>>)>,
}

/// The lands as they are on the page in and around `f`, `more` pixels past it.
fn lands_on(d: &MapData, f: &Frame, more: f64) -> Vec<(usize, Vec<Pt>)> {
    // (the same middle and the same side: every place stays where it is)
    let wide = Frame {
        x: f.x - more,
        y: f.y - more,
        w: f.w + 2.0 * more,
        h: f.h + 2.0 * more,
        ..*f
    };
    let (lands, raws) = if f.near() {
        (&d.near, &d.near_raw)
    } else {
        (&d.world, &d.world_raw)
    };
    let mut out = Vec::new();
    for ((n, ring), (_, raw)) in lands.iter().zip(raws) {
        let mut prims = Vec::new();
        match f.turned {
            Some(plan) => land_on(&mut prims, &wide, plan, raw, "", "", 0.0),
            None => land(&mut prims, &wide, ring, "", "", 0.0),
        };
        out.extend(prims.into_iter().filter_map(|p| match p {
            Prim::Poly { points, .. } => Some((*n, points)),
            _ => None,
        }));
    }
    out
}

/// The density of `marks` over `f`, drawn as `look`.
fn dense_over(
    d: &MapData,
    f: &Frame,
    marks: &[Mark],
    look: &str,
    (size, reach): (f64, f64),
    count: bool,
) -> Dense {
    let m = f.mid();
    let area = [f.x, f.y, f.x + f.w, f.y + f.h];
    // (the cells go with the map: on a plan that is set, with the places in its middle)
    let long = f.turned.map_or(1.0, |plan| plan.row(f.pose(plan).middle().1).0);
    let origin = (m.0 - f.cx * long * f.s, m.1 - f.cy * f.s);
    let grid = Grid::new(size, origin, area, if look == "halo" { reach } else { 0.0 });
    let points: Vec<Pt> = marks.iter().map(|p| f.spot(p.at, p.geo)).collect();
    let open = |p: Pt| f.in_world(p);
    let value = |m: &Mark| if count { m.rows.len() as f64 } else { m.value };
    // the cells that are land, by the outlines alone, then with those of the small countries
    let mut shapes = Vec::new();
    let mut land = Vec::new();
    let mut firm = Vec::new();
    if look != "dots" {
        shapes = lands_on(d, f, grid.more());
        let (l, shown) = grid.lands(&shapes);
        firm = l;
        land.clone_from(&firm);
        for n in (0..d.nations.len()).filter(|n| !shown.contains(n)) {
            // (nobody lives on the islands of the far south)
            let place = spot(Place::Country(n)).filter(|s| s.geo.1 > FAR_SOUTH);
            let at = place.and_then(|s| grid.of(f.spot(s.at, s.geo)));
            // (a halo reaches the lands around: beside one a small country needs no place of its own)
            if let Some(at) = at.filter(|i| look == "tiles" || grid.away(*i, &firm))
                && let Some(l) = land.get_mut(at)
            {
                *l = true;
            }
        }
    }
    let mut held = grid.cells(&points, (look != "dots").then_some(&land[..]), &open);
    let halo = (look == "halo").then(|| {
        let mut l: Vec<(Pt, f64)> = Vec::new();
        for (i, own) in &held {
            for n in own {
                if let (Some(p), Some(m)) = (points.get(*n), marks.get(*n)) {
                    // (one at sea is where its cell is, on the coast)
                    let stays = grid.of(*p) == Some(*i);
                    l.push((if stays { *p } else { grid.at(*i) }, value(m)));
                }
            }
        }
        let cell = 1.5 * density::SQRT3 * size * size;
        let field = Field::new(&l, area, origin, reach, cell);
        let mut clip: Vec<Vec<Pt>> = shapes.into_iter().map(|s| s.1).collect();
        // far from the lands drawn there is no coast to cut the halo at
        let lone: Vec<usize> = held
            .iter()
            .map(|c| c.0)
            .filter(|i| grid.away(*i, &firm) && !density::beside(&clip, grid.at(*i), 2.0 * size))
            .collect();
        clip.extend(lone.into_iter().map(|at| {
            let turn = |i: usize| i as f64 / (2 * ROUND) as f64;
            (0..2 * ROUND)
                .map(|i| on_circle(grid.at(at), reach, turn(i)))
                .collect()
        }));
        let rim = f.rim();
        let mut clip: Vec<Vec<Pt>> = clip
            .into_iter()
            .map(|r| cut_box(r, &area))
            .filter(|r| r.len() > 2)
            .map(|r| within(f, &rim, r))
            .filter(|r| r.len() > 2)
            .collect();
        // (all the same way round: where two lie over one another both are kept)
        for r in &mut clip {
            let ends = r.iter().zip(r.iter().cycle().skip(1));
            if ends.map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>() < 0.0 {
                r.reverse();
            }
        }
        (field, clip)
    });
    held.retain(|c| grid.seen(c.0));
    let mut empty = Vec::new();
    if look == "tiles" {
        let full: HashSet<usize> = held.iter().map(|c| c.0).collect();
        empty = (0..land.len())
            .filter(|i| land.get(*i) == Some(&true) && !full.contains(i) && grid.seen(*i))
            .map(|i| grid.at(i))
            .filter(|p| open(*p))
            .collect();
    }
    let mut cells: Vec<Mark> = Vec::with_capacity(held.len());
    for (i, l) in &held {
        let mut own = l.iter().filter_map(|n| marks.get(*n));
        let Some(first) = own.next() else { continue };
        let mut c = Mark {
            value: value(first),
            at: grid.at(*i),
            ..first.clone()
        };
        for m in own {
            c.rows.extend(&m.rows);
            c.value += value(m);
            c.lit |= m.lit;
        }
        cells.push(c);
    }
    Dense {
        frame: *f,
        area,
        size,
        cells,
        empty,
        halo,
    }
}

/// The point `turn` of the way round the circle of radius `r` about `p`.
fn on_circle(p: Pt, r: f64, turn: f64) -> Pt {
    let (s, c) = super::map_plan::turned(turn * 360.0);
    (p.0 + s * r, p.1 - c * r)
}

fn rounded(ring: &[Pt]) -> Vec<Pt> {
    ring.iter().map(|p| (r2(p.0), r2(p.1))).collect()
}

/// `p`, whose identity gives it neither a pattern nor an outline: its shade is its value, and its gap
/// keeps it from its neighbour.
fn bare(p: Prim) -> Prim {
    let mut p = p.marked(Is::Dot);
    if let Prim::Rect { deco, .. } | Prim::Circle { deco, .. } | Prim::Poly { deco, .. } = &mut p {
        deco.own = true;
    }
    p
}

/// Draws a density in the colours of `scale`: over an empty page the tiles, over the land the dots or
/// the halo, whose `borders` go over it.
fn draw_dense(
    out: &mut Out,
    input: &Value,
    m: &Dense,
    look: &str,
    scale: &Scale,
    ground: &str,
    borders: Vec<Prim>,
) {
    let rim = m.frame.rim();
    let cut = |ring: Vec<Pt>| -> Vec<Pt> {
        let [x0, y0, x1, y1] = m.area;
        let whole = ring
            .iter()
            .all(|p| p.0 >= x0 && p.0 <= x1 && p.1 >= y0 && p.1 <= y1);
        within(&m.frame, &rim, if whole { ring } else { cut_box(ring, &m.area) })
    };
    let tile = |p: Pt| cut(density::corners(p, m.size * density::TILE));
    if !m.empty.is_empty() {
        let rings = m.empty.iter().map(|p| rounded(&tile(*p))).filter(|r| r.len() > 2);
        let bands = vec![(ground.to_string(), rings.collect())];
        out.prims.push(Prim::Bands {
            bands,
            clip: Vec::new(),
        });
    }
    if let Some((field, clip)) = &m.halo {
        let (levels, colors): (Vec<f64>, Vec<String>) = scale.bands(ground, field.least).into_iter().unzip();
        let bands: Vec<(String, Vec<Vec<Pt>>)> = colors
            .into_iter()
            .zip(field.outlines(&levels))
            .map(|(c, l)| (c, l.iter().map(|r| rounded(r)).collect::<Vec<_>>()))
            .filter(|b| !b.1.is_empty())
            .collect();
        let clip: Vec<Vec<Pt>> = clip.iter().map(|r| rounded(r)).collect();
        if !bands.is_empty() && !clip.is_empty() {
            out.prims.push(Prim::Bands { bands, clip });
        }
    }
    out.prims.extend(borders);
    let greatest = m.cells.iter().fold(0.0f64, |a, c| a.max(c.value));
    let size = |c: &Mark| {
        if greatest > 0.0 {
            (c.value / greatest).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    for c in &m.cells {
        let mut extra = hit_of(c, input);
        extra["n"] = json!(c.rows.len());
        if look == "tiles" {
            let ring = tile(c.at);
            if ring.len() > 2 {
                let ink = Ink::Size(scale.place(c.value));
                out.hit(first_row(c), extra);
                out.prims
                    .push(bare(poly(&ring, &scale.color(c.value), 1.0)).inked(ink));
            }
            continue;
        }
        // the whole cell takes the pointer and the focus; it is seen in high contrast alone
        let cell = poly(&cut(density::corners(c.at, m.size)), ground, 0.0);
        if look == "halo" {
            extra["ring"] = json!(true);
            out.hit(first_row(c), extra);
            out.prims.push(cell.inked(Ink::Size(size(c).sqrt())));
            continue;
        }
        let (r, fill) = (density::dot(m.size, scale.part(c.value)), scale.color(c.value));
        let [x0, y0, x1, y1] = m.area;
        let inside = c.at.0 - r >= x0 && c.at.0 + r <= x1 && c.at.1 - r >= y0 && c.at.1 + r <= y1;
        let round: Vec<Pt> = (0..ROUND)
            .map(|i| on_circle(c.at, r, i as f64 / ROUND as f64))
            .collect();
        let whole = inside && round.iter().all(|p| m.frame.in_world(*p));
        let round = if whole { round } else { cut(round) };
        // (its cell is just in sight, not the dot)
        if round.len() < 3 {
            continue;
        }
        extra["more"] = json!([out.prims.len() + 1]);
        out.hit(first_row(c), extra);
        out.prims.push(cell);
        out.prims.push(bare(if whole {
            circle(c.at.0, c.at.1, r, &fill, 1.0)
        } else {
            poly(&round, &fill, 1.0)
        }));
    }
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
    let given = o.get("outlines").and_then(Value::as_str).unwrap_or("");
    let own = map_own::read(given);
    let own = own.as_deref();
    let from = spots(input, own, &rows, &mut doubts);
    let to = if style == "flows" {
        placed(input, own, &rows, DESTINATION, &mut doubts)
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
                geo: s.geo,
                geo_to: t.map_or(s.geo, |t| t.geo),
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
    let added = style == "density"
        && sized
        && opt_enum(o, "densityBy", &["sum", "count"], "sum") == "sum"
        && marks.len() > 1;
    out.cuts
        .sums(input, added || marks.iter().any(|m| m.rows.len() > 1));
    out.cuts.named(
        "Several places of this name, add the country: {0}",
        doubts.several,
    );
    out.cuts
        .named("Numbers alone, add the country: {0}", doubts.numbers);
    out.cuts.named("Places not found: {0}", doubts.missing);
    out.cuts.named("Places to check: {0}", doubts.guessed);
    let boxes: Vec<[f64; 4]> = marks
        .iter()
        .map(|m| {
            let b = bounds(d, own, m);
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
    let turned = turned_of(o, style);
    // the ways of the flows on a plan of their own are longer than what is between their ends
    let lines: Vec<Vec<Pt>> = match &turned {
        Some(t) if style == "flows" => marks.iter().map(|m| way_of(m, t.plan)).collect(),
        _ => Vec::new(),
    };
    let narrowest = if own.is_some() { LEAST_OWN } else { LEAST_DEGREES };
    let framed = |area: (f64, f64, f64, f64), pad: f64| match &turned {
        Some(t) => turned_frame(input, t, (&boxes, &lines), area, pad, narrowest),
        None => frame(input, &boxes, area, pad, narrowest),
    };
    let most = marks.iter().fold(0.0f64, |a, m| a.max(m.value));
    let radius = opt_num(o, "bubbleSize", 10.0, 400.0, 100.0) / 100.0 * (w.min(h) * 0.07).clamp(5.0, 34.0);
    let short = w.min(h);
    let pad = match style {
        "light" if sized => (radius + 10.0).min(short * 0.18),
        "areas" => 10.0f64.min(short * 0.1),
        _ => 22.0f64.min(short * 0.12),
    };
    k.push_card(&mut out.prims, w, h);
    let lit = over_land(&k, &opt_color(o, "landColor", ""));
    let color = opt_color(o, "markColor", &k.color(0));
    let tl = text_in(
        input,
        "labels",
        opt_num(o, "fontSize", 8.0, 24.0, k.value),
        &lit.label,
    );
    let tg = text_in(input, "legend", k.name, &k.label);
    // (a number of places is no amount)
    let places =
        !sized || style == "density" && opt_enum(o, "densityBy", &["sum", "count"], "sum") == "count";
    let format = if places {
        ""
    } else {
        super::format_in(input, VALUE)
    };
    let unit = super::unit_of(input, format, lang);
    let write = |v: f64, most: f64| unit.label(&tl, v, most, lang, unit.short(v, format, lang));
    let place = legend_place(input, "Top", w, h);
    let dense = style == "density";
    // the density, over the map as it is with its legend in a row
    let look = opt_enum(o, "densityLook", density::LOOKS, "tiles");
    let count = !sized || opt_enum(o, "densityBy", &["sum", "count"], "sum") == "count";
    let sizes = (
        opt_num(o, "hexSize", 3.0, 60.0, density::cell_size(look, w, h)).max(density::least_size(w, h)),
        opt_num(o, "haloReach", 4.0, 200.0, density::reach_of(w, h)),
    );
    let measured = dense.then(|| {
        let row = if tg.shown(true) && matches!(place, "Top" | "Bottom") {
            legend_row(&k, &tg)
        } else {
            0.0
        };
        let y = if place == "Bottom" { 0.0 } else { row };
        let f = framed((0.0, y, w, (h - row).max(1.0)), pad);
        dense_over(d, &f, &marks, look, sizes, count)
    });
    let scale = measured.as_ref().map(|m| {
        let values: Vec<f64> = m.cells.iter().map(|c| c.value).collect();
        let most = match &m.halo {
            Some((field, _)) => field.most,
            None => values.iter().fold(0.0f64, |a, v| a.max(*v)),
        };
        let own = ["densityLow", "densityMiddle", "densityHigh"].map(|k| opt_color(o, k, ""));
        // (colours of one's own are asked for by setting one)
        let def = if own.iter().any(|c| !c.is_empty()) {
            "custom"
        } else {
            "theme"
        };
        let asked = Asked {
            look,
            ramp: opt_enum(o, "densityRamp", density::RAMPS, def),
            steps: opt_num(o, "densitySteps", 0.0, density::MOST_STEPS, 0.0),
            color: &color,
            own,
        };
        Scale::new(&lit, &asked, values, most)
    });
    // the steps of colour of the areas and of the density
    let values: Vec<f64> = if style == "areas" && sized {
        marks.iter().map(|m| m.value).collect()
    } else {
        Vec::new()
    };
    let steps = match &scale {
        Some(s) => s.steps.clone().unwrap_or_default(),
        None => bounds_of_steps(&values),
    };
    let greatest = match (&scale, steps.last()) {
        (Some(s), _) => s.greatest(),
        _ => values.iter().fold(0.0f64, |a, v| a.max(v.abs())),
    };
    let told = match &scale {
        Some(s) if s.steps.is_none() => s.told(count),
        _ => Vec::new(),
    };
    let shades = match &scale {
        Some(s) => (0..=steps.len())
            .map(|i| {
                s.at(if steps.is_empty() {
                    0.6
                } else {
                    i as f64 / steps.len() as f64
                })
            })
            .collect(),
        None => ramp(&lit, &color, steps.len() + 1),
    };
    // the legend: the groups' colours, or the steps'
    let (names, colors) = if grouped {
        let by_name = crate::named::Named::of(&k);
        let colors = (0..groups.len())
            .map(|i| {
                if more > 0 && i + 1 == groups.len() {
                    other_ink(&k)
                } else {
                    by_name.ink(groups.get(i).map_or("", String::as_str), k.color(i))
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
        if let (false, Some(s)) = (told.is_empty(), &scale) {
            // (a continuous scale: some values, each in its colour)
            told.iter().map(|(v, t)| (write(*v, greatest), s.at(*t))).unzip()
        } else {
            (if row > w { names(true) } else { long }, shades.clone())
        }
    };
    let title = legend_title(input, if grouped { LEGEND } else { VALUE });
    let show = tg.shown(true) && !place.is_empty() && !names.is_empty();
    let shape = if grouped { Key::Disc } else { Key::Bar };
    let steps_n = names.len();
    let ink = |i: usize| {
        if grouped {
            Ink::Shape(i)
        } else if style == "density" {
            Ink::Size(told.get(i).map_or(i as f64 / steps_n.max(2) as f64, |t| t.1))
        } else {
            Ink::Hatch(steps_n - 1 - i)
        }
    };
    let (mut ax, mut ay, mut aw, mut ah) = (0.0, 0.0, w, h);
    if show {
        let side = legend_aside(
            &mut out,
            input,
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
    if !grouped {
        // the legend's steps are drawn as the marks they name
        for p in &mut out.prims {
            if p.mark() == Is::Swatch
                && let Prim::Rect { deco, .. } = p
            {
                deco.mark = if dense { Is::Dot } else { Is::Step };
                deco.own |= dense;
            }
        }
    }
    if aw < 24.0 || ah < 24.0 {
        return out;
    }
    let f = framed((ax, ay, aw, ah), pad);
    let from_prim = out.prims.len();
    // the sea and the land
    let sea = opt_color(o, "seaColor", "");
    let rim = f.rim();
    let edge_of_world = if f.turned.is_some_and(Plan::is_round) {
        rim.clone()
    } else {
        Vec::new()
    };
    if !edge_of_world.is_empty() {
        let ring = cut_box(edge_of_world.clone(), &f.cut());
        if !sea.is_empty() && ring.len() > 2 {
            out.prims.push(poly(&ring, &sea, 1.0).inked(Ink::Empty));
        }
    } else if !sea.is_empty() {
        out.prims.push(super::plot_rect(ax, ay, aw, ah, &sea, 1.0));
    }
    let under = if sea.is_empty() { k.surface.clone() } else { sea };
    let ground = opt_color(o, "landColor", &land_of(&k, dense));
    let border = opt_color(o, "borderColor", &under);
    let mut words = Words {
        taken: Vec::new(),
        discs: Vec::new(),
        area: [ax + 2.0, ay + 2.0, ax + aw - 2.0, ay + ah - 2.0],
        tl: &tl,
        halo: mix(&lit.surface, &ground, 0.5),
        // a text of the reader's own size or ink keeps it
        name: (
            if k.id.is_some() && tl.set.size == k.value {
                k.name
            } else {
                tl.set.size
            },
            if k.id.is_some() && tl.set.color == *lit.label {
                lit.text.to_string()
            } else {
                tl.set.color.clone()
            },
        ),
        wider: (
            crate::identity::wider(&k, "names"),
            crate::identity::wider(&k, "values"),
        ),
        dressed: k.id.is_some(),
        told: k.id.is_some() || k.icons.is_some(),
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
    let mut painted = |prims: &mut Vec<Prim>, place: Option<Place>, ring: &[Pt], raw: &[Raw], width: f64| {
        let i = place.and_then(|p| of_place.get(&p)).copied();
        let fill = i.map_or_else(|| ground.clone(), shade);
        let done = match f.turned {
            Some(plan) => land_on(prims, &f, plan, raw, &fill, &border, width),
            None => land(prims, &f, ring, &fill, &border, width),
        };
        if let Some(i) = i {
            let step = marks.get(i).map_or(0, |m| step_of(&steps, m.value));
            for p in &done {
                if let Some(Prim::Poly { ink, deco, .. }) = prims.get_mut(*p) {
                    *ink = Ink::Hatch(steps.len().saturating_sub(step));
                    deco.mark = Is::Step;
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
    let (lands, raws) = if f.near() {
        (&d.near, &d.near_raw)
    } else {
        (&d.world, &d.world_raw)
    };
    let halo = dense && look == "halo";
    let from_land = out.prims.len();
    // (the tiles are the land themselves)
    let drawn = if dense && look == "tiles" { 0 } else { lands.len() };
    for ((n, ring), (_, raw)) in lands.iter().zip(raws).take(drawn) {
        let country = Place::Country(*n);
        let place = if of_place.contains_key(&country) {
            Some(country)
        } else {
            continent(*n)
        };
        painted(&mut out.prims, place, ring, raw, if halo { 0.45 } else { 0.7 });
    }
    // (the borders are seen through the halo)
    let over: Vec<Prim> = if halo {
        let (fills, lines) = out
            .prims
            .drain(from_land..)
            .partition(|p| !matches!(p, Prim::Path { .. }));
        out.prims.extend::<Vec<Prim>>(fills);
        lines
    } else {
        Vec::new()
    };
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
        let mut list: Vec<(f64, usize, Vec<Pt>, Vec<Raw>)> = Vec::new();
        for i in regions().siblings(*nation, *level) {
            if over && !of_place.contains_key(&Place::Region(i)) {
                continue;
            }
            for borders in d.regions.get(i).map_or(&[][..], |a| a.rings.as_slice()) {
                let ring = ring_of(&d.arcs, borders);
                let raw = if f.turned.is_some() {
                    ring_of(&d.arcs_raw, borders)
                } else {
                    Vec::new()
                };
                let turn: f64 = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
                    .sum();
                list.push((turn.abs(), i, ring, raw));
            }
        }
        list.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, i, ring, raw) in &list {
            painted(&mut out.prims, Some(Place::Region(*i)), ring, raw, 0.5);
        }
    }
    // the outlines of one's own, those with data in their colour (a density covers the land)
    for r in own.iter().flat_map(|o| &o.rings).filter(|_| !dense) {
        painted(&mut out.prims, Some(Place::Own(r.area)), &r.square, &r.raw, 0.5);
    }
    // the frame of a round world, over the lands that touch it
    if !edge_of_world.is_empty() {
        let l: Vec<(Pt, bool)> = edge_of_world.iter().map(|p| (*p, false)).collect();
        let ink = mix(&k.surface, &k.text, 0.3);
        stroke_in(&mut out.prims, &l, true, &f.cut(), &ink, 1.0);
    }
    if f.turned == Some(Plan::Globe) {
        let away = |p: Pt, geo: Pt| f.spot(p, geo).0.is_nan();
        let hidden = marks
            .iter()
            .enumerate()
            .filter(|(i, m)| {
                away(m.at, m.geo)
                    && (style != "flows" || away(m.to, m.geo_to))
                    && areas.get(*i).is_none_or(Vec::is_empty)
            })
            .count();
        out.cuts.first("On the far side of the globe: {0}", hidden);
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
            &lit,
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
                let p = f.spot(m.at, m.geo);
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
                                let high = Words::high(&lines);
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
                                    words.write(&mut out.prims, &lines, p, "middle", (&ink, &ink), "");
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
                        let mut c = circle(p.0, p.1, 5.0, &fill, 1.0).marked(Is::Dot);
                        edge(&mut c, &under, 1.0);
                        out.prims
                            .push(c.inked(Ink::Hatch(steps.len().saturating_sub(step_of(&steps, m.value)))));
                    }
                    None => {}
                }
            }
        }
        "density" => {
            let measured = measured.filter(|m| m.frame == f);
            let m = measured.unwrap_or_else(|| dense_over(d, &f, &marks, look, sizes, count));
            if let Some(scale) = &scale {
                draw_dense(&mut out, input, &m, look, scale, &ground, over);
            }
        }
        _ => {
            let order = largest(&marks);
            let opacity = opt_num(
                o,
                "bubbleOpacity",
                0.0,
                100.0,
                if lit.night { 45.0 } else { 30.0 },
            ) / 100.0;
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
                let p = f.spot(m.at, m.geo);
                if !f.holds(p) {
                    continue;
                }
                let c = paint(m);
                out.hit(first_row(m), hit_of(m, input));
                let mut b = circle(p.0, p.1, size(m), &c, r2(opacity));
                edge(&mut b, &c, 1.0);
                out.prims.push(b.marked(Is::Area).inked(if grouped {
                    Ink::Shape(m.group)
                } else {
                    Ink::Plain
                }));
                out.prims.push(circle(p.0, p.1, 1.8, &c, 1.0));
            }
            if named_on {
                let in_view: Vec<&Mark> = order
                    .iter()
                    .filter_map(|i| marks.get(*i))
                    .filter(|m| f.holds(f.spot(m.at, m.geo)))
                    .collect();
                // the points of the largest stay in sight
                for m in in_view.iter().take(4 * most_labels) {
                    let p = f.spot(m.at, m.geo);
                    words.taken.push([p.0 - 2.5, p.1 - 2.5, p.0 + 2.5, p.1 + 2.5]);
                    words.discs.push((p, size(m)));
                }
                for m in in_view.into_iter().take(most_labels) {
                    words.beside(
                        &mut out.prims,
                        f.spot(m.at, m.geo),
                        size(m) + GAP,
                        &m.name,
                        &label_value(m),
                    );
                }
            }
        }
    }
    if buttons {
        draw_buttons(&mut out, &lit, bx, by, f.whole);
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
        plan: f.turned.unwrap_or_default(),
    });
    out
}

/// What of `out` each of `rows` has besides its first mark, for the one that stands out: a country's
/// islands, a flow's curve and ends, a bubble's centre; and its value.
pub(super) fn rows_of_marks(out: &Out, rows: &mut [crate::identity::Row]) {
    let at: HashMap<usize, &Value> = out
        .hits
        .iter()
        .filter_map(|h| Some((usize::try_from(h.get("prim")?.as_u64()?).ok()?, h)))
        .collect();
    for r in rows {
        for i in r.prims.clone() {
            let Some(h) = at.get(&i) else { continue };
            r.value = h.get("value").and_then(Value::as_f64);
            let more = h.get("more").and_then(Value::as_array);
            for j in more.into_iter().flatten().filter_map(Value::as_u64) {
                let Ok(j) = usize::try_from(j) else { continue };
                if out.prims.get(j).is_some_and(|p| p.mark() == Is::Step) {
                    r.prims.push(j);
                } else {
                    r.with.push(j);
                }
            }
            if out.prims.get(i).is_some_and(|p| p.mark() == Is::Area) {
                r.with.push(i + 1);
            }
        }
    }
}

/// A piece of a flow.
fn piece(p: Pt, q: Pt, stroke: String, width: f64) -> Prim {
    Prim::Path {
        points: vec![(r2(p.0), r2(p.1)), (r2(q.0), r2(q.1))],
        stroke,
        width: r2(width),
        ink: Ink::Plain,
    }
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
    let rim = f.rim();
    // where a flow starts and ends on screen
    let place = |m: &Mark| {
        let a = f.spot(m.at, m.geo);
        if f.turned.is_some() {
            return (a, f.spot(m.to, m.geo_to));
        }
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
        let half = wide / 2.0 + 2.5;
        let first = out.prims.len();
        // what takes the pointer and the focus, a faint band along the whole curve, then the curve
        if let Some(plan) = f.turned {
            let mid = f.mid();
            let runs: Vec<Vec<(Pt, f64)>> = f
                .pose(plan)
                .line(&way_of(m, plan))
                .into_iter()
                .map(|l| {
                    l.into_iter()
                        .map(|(p, at)| ((mid.0 + p.0, mid.1 + p.1), at))
                        .collect()
                })
                .collect();
            for run in &runs {
                let l: Vec<Pt> = run.iter().map(|p| p.0).collect();
                let band = cut_box(cut_to(band_of(&l, half), &rim, CLEAR), &f.cut());
                if band.len() > 2 {
                    out.prims.push(poly(&band, &c1, 0.12).marked(Is::Plate));
                }
            }
            if out.prims.len() == first {
                continue;
            }
            for s in runs.iter().flat_map(|r| r.windows(2)) {
                let [(p, from), (q, to)] = s else { continue };
                if let Some((p, q)) = cut_line(*p, *q, &f.cut()) {
                    let ink = mix(&c0, &c1, (from + to) / 2.0);
                    // (a round end goes over the edge of the world: there, the piece is cut at it)
                    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
                    let long = (dx * dx + dy * dy).sqrt().max(1e-9);
                    let (dx, dy) = (dx / long, dy / long);
                    let corners = |r: f64| {
                        let (x, y) = (dx * r, dy * r);
                        [
                            (p.0 - x - y, p.1 - y + x),
                            (p.0 - x + y, p.1 - y - x),
                            (q.0 + x + y, q.1 + y - x),
                            (q.0 + x - y, q.1 + y + x),
                        ]
                    };
                    if corners(wide / 2.0 + CLEAR).iter().all(|e| f.in_world(*e)) {
                        out.prims.push(piece(p, q, ink, wide));
                        continue;
                    }
                    let cut = cut_to(corners(wide / 2.0).to_vec(), &rim, CLEAR);
                    if cut.len() > 2 {
                        out.prims.push(poly(&cut, &ink, 1.0));
                    }
                }
            }
        } else {
            let pts = bent(a, b);
            let band = cut_box(band_of(&pts, half), &f.cut());
            if band.len() < 3 {
                continue;
            }
            out.prims.push(poly(&band, &c1, 0.12).marked(Is::Plate));
            for (i, s) in pts.windows(2).enumerate() {
                let [p, q] = s else { continue };
                if f.holds(*p) && f.holds(*q) {
                    let ink = mix(&c0, &c1, (i as f64 + 0.5) / PIECES as f64);
                    out.prims.push(piece(*p, *q, ink, wide));
                }
            }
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
    let above: Vec<Value> = ds
        .cols
        .iter()
        .enumerate()
        .filter(|(_, c)| c.role.eq_ignore_ascii_case(WITHIN))
        .take(MAX_WITHIN)
        .map(|(i, c)| {
            let of = ds.rows.iter().filter(|_| !ds.empty);
            let values: Vec<Value> = of.map(|r| r.get(i).cloned().unwrap_or(Value::Null)).collect();
            json!({"meaning": c.place.category(), "values": values})
        })
        .collect();
    if !above.is_empty() {
        input["within"] = json!(above);
    }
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
                let above: Vec<usize> = (0..ds.cols.len())
                    .filter(|i| {
                        ds.cols
                            .get(*i)
                            .is_some_and(|c| c.role.eq_ignore_ascii_case(WITHIN))
                    })
                    .take(MAX_WITHIN)
                    .collect();
                for role in [
                    "location",
                    WITHIN,
                    "destination",
                    "legend",
                    "latitude",
                    "longitude",
                ] {
                    if role == WITHIN {
                        // (the nearest first, as an address is read)
                        for c in above.iter().rev() {
                            tip.extend(tip_line(ds, Some(*c), row, ctx));
                        }
                    } else if tip.is_empty() || !matches!(role, "latitude" | "longitude") {
                        // (a position is said where nothing names it)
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
    if let Some(words) = crate::maps::details_missing(ctx) {
        let t = crate::canvas::Text::new(&words, crate::charts::font(ctx, 11.0), ctx.fg2);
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

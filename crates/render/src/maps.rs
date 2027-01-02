//! Map visuals drawn offline (docs/formats/maps.md, docs/dev/render.md "Maps"): no tiles; an open
//! basemap of Natural Earth's vector data (public domain, [`crate::geo`]). Drawing only: nothing
//! here writes to the file.
//!
//! - Map, filled map and Azure Maps: a Web Mercator base map (sea, parallels and meridians,
//!   every country's land and borders in theme colours; for a region, the 1:50m countries, lakes,
//!   admin-1 boundaries and city names) fitted to the data, marked "Made with Natural Earth".
//!   Bubbles at Latitude and Longitude, or at the country, region, city or continent a location names
//!   ([`crate::places`]: the column's data category, the levels above it and the legend settle
//!   homonyms), sized by Size, coloured by Legend. A filled map fills the countries and regions
//!   its locations name (Legend colours). The locations placed nowhere, and those that could be
//!   elsewhere, are counted on the map and listed in the count's tooltip.
//! - Shape map with a custom TopoJSON or GeoJSON map (the snapshot's `shape_map`): its areas,
//!   projected (Mercator, equirectangular, orthographic, Albers USA; maps in other coordinates
//!   are drawn as they are), coloured by Legend (Color saturation alone does not shade them, as
//!   in Desktop), keys matched without case to the shapes' id or property values. Built-in maps are Microsoft's
//!   and maps from a URL are not fetched: a placeholder.
//!
//! Every bubble and area is a hit: a click selects its location (cross-filtering the page),
//! the tooltip lists its fields.

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use crate::canvas::{Anchor, Canvas, Rgb};
use crate::charts::{Bx, blank_visual, place_legend, tw, tx};
use crate::continents;
use crate::data::{Col, Ctx, Dataset, Fmt, Rc, arr, clip, fin, get, key_of, sk};
use crate::geo::{self, Bounds};
use crate::geonames::SMALLER;
use crate::hits::{self, HitAction, HitShape, Point};
use crate::inks::{Kind, tell_apart};
use crate::nothing::{self, Why};
use crate::places::{self, Answer, Beside, Meaning, Miss, Place};
use crate::regions::{Nation, regions};
use crate::towns::{City, towns};

/// Map visual kinds (`render_kind`).
pub(crate) const MAP_KINDS: &[&str] = &["mapBubble", "mapFilled", "mapAzure", "mapShape"];

/// Most bubbles and shapes drawn.
pub(crate) const MAX_MARKS: usize = 5000;
/// Most areas of a map file drawn: as many as the engine reads of one.
const MAX_SHAPES: usize = 10_000;
/// Most points of one ring in a hit region.
const MAX_HIT_POINTS: usize = 400;
/// Most rings of one shape in a hit region.
const MAX_HIT_RINGS: usize = 32;
/// The same of a continent, a ring or more a country.
const MAX_CONTINENT_RINGS: usize = 128;

/// The map outline icon of an empty map.
pub(crate) const ICON_MAP: &[&str] = &[
    "M1.5 3.5l4-1.5 5 1.5 4-1.5v10.5l-4 1.5-5-1.5-4 1.5z",
    "M5.5 2v10.5",
    "M10.5 3.5V14",
];

/// What the map drew: the visual's status and note.
pub(crate) struct MapOut {
    pub status: &'static str,
    pub note: Option<String>,
}

fn drawn(note: Option<String>) -> MapOut {
    MapOut {
        status: "drawn",
        note,
    }
}

fn placeholder(cv: &mut Canvas, b: Bx, ctx: &Ctx<'_>, lines: &[String], note: String) -> MapOut {
    crate::bodies::placeholder_frame(cv, b, ctx);
    crate::bodies::placeholder_lines(cv, lines, b, ctx);
    MapOut {
        status: "placeholder",
        note: Some(note),
    }
}

fn col_at(cols: &[Col], role: &str) -> Option<usize> {
    cols.iter().position(|c| c.role.eq_ignore_ascii_case(role))
}

fn rows(ds: &Dataset) -> &[Vec<Value>] {
    &ds.rows
}

/// The tooltip rows of a data row: every column but the ones in `skip`, formatted.
fn tip(ds: &Dataset, r: &[Value], skip: &[usize], ctx: &Ctx<'_>) -> Vec<(String, String)> {
    ds.cols
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .take(12)
        .map(|(i, c)| {
            let x = r.get(i).unwrap_or(&Value::Null);
            let t = if x.is_null() {
                ctx.blank()
            } else {
                hits::cell_as(x, &ds.cf_in(r, i).unwrap_or_default(), ctx)
            };
            (c.name.clone(), clip(&t, 200))
        })
        .collect()
}

/// The legend of a map: turned with its visual, whose places are not ([`crate::reads_rtl`]).
fn map_legend(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    v: &Value,
    f: &Fmt,
    items: &[(String, Rgb)],
    title: &str,
    b: Bx,
) -> (f32, f32) {
    cv.set_mirrored(crate::reads_rtl(v));
    let room = place_legend(cv, ctx, f, items, title, b);
    cv.set_mirrored(false);
    room
}

/// The grouping values of a row (location and legend), as `view.interact` `select` takes them.
fn point(r: &[Value], groups: &[Option<usize>]) -> Point {
    groups
        .iter()
        .flatten()
        .map(|&c| (c, r.get(c).cloned().unwrap_or(Value::Null)))
        .collect()
}

/// The fill a row's conditional formatting gives it (`dataPoint.fill` rules or gradient, as the
/// producer evaluated them into `data.styles`), from its first column that has one.
fn row_fill(ds: &Dataset, row: usize) -> Option<Rgb> {
    (0..ds.cols.len()).find_map(|j| ds.styles.get(&(row, j)).and_then(|c| c.fill))
}

/// Legend values in their order, and each row's colour index.
/// A value's colour is the one the report gives it (`dataPoint.fill`), else the theme's in legend order.
fn legend(ds: &Dataset, li: Option<usize>, f: &Fmt, ctx: &Ctx<'_>) -> (Vec<(String, Rgb)>, Vec<usize>) {
    let Some(li) = li else {
        return (Vec::new(), vec![0; rows(ds).len()]);
    };
    let mut vals: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for r in rows(ds) {
        let v = r.get(li).cloned().unwrap_or(Value::Null);
        if seen.insert(key_of(&v)) {
            vals.push(v);
        }
    }
    vals.sort_by(|a, b| crate::data::cmp_raw(ctx.order, a, b));
    let at: HashMap<String, usize> = vals.iter().enumerate().map(|(i, v)| (key_of(v), i)).collect();
    let col = ds.cols.get(li);
    let items = vals
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = col.map(|c| hits::cell(v, c, ctx)).unwrap_or_default();
            let own = f.colors.of_value(ctx.identity, v);
            (
                if t.is_empty() { ctx.blank() } else { t },
                own.unwrap_or(ctx.color(i)),
            )
        })
        .collect();
    let idx = rows(ds)
        .iter()
        .map(|r| r.get(li).and_then(|v| at.get(&key_of(v)).copied()).unwrap_or(0))
        .collect();
    (items, idx)
}

/// The "drawn offline" mark at the bottom right of a map.
fn offline_mark(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, text: &str) {
    let px = (ctx.chart_px * 0.85).max(6.0);
    let w = tw(ctx, text, px);
    if w + 8.0 > b.w || b.h < px * 3.0 {
        return;
    }
    cv.rect(b.w - w - 8.0, b.h - px * 1.6, w + 8.0, px * 1.6, ctx.bg, 0.8);
    tx(
        cv,
        ctx,
        b.w - 4.0,
        b.h - px * 0.8,
        text,
        px,
        ctx.muted,
        Anchor::End,
    );
}

// ---------------------------------------------------------------------------------------------
// Map, filled map, Azure Maps
// ---------------------------------------------------------------------------------------------

/// Web Mercator, in radians (latitudes clamped to ±85°).
fn mercator(lon: f64, lat: f64) -> (f64, f64) {
    let phi = lat.clamp(-85.0, 85.0).to_radians();
    (
        lon.to_radians(),
        (std::f64::consts::FRAC_PI_4 + phi / 2.0).tan().ln(),
    )
}

/// A Web Mercator view of a box `w`×`h`: the projected centre (radians) and the scale.
#[derive(Clone, Copy)]
struct View {
    cx: f64,
    cy: f64,
    k: f64,
    w: f64,
    h: f64,
}

impl View {
    /// The view of projected bounds `(x0, y0, x1, y1)` grown by `grow` (1.3: 15 % around), at
    /// least `min_deg` across.
    fn fit(r: (f64, f64, f64, f64), grow: f64, min_deg: f64, w: f32, h: f32) -> Option<View> {
        let min_span = min_deg.to_radians();
        let sx = ((r.2 - r.0) * grow).max(min_span);
        let sy = ((r.3 - r.1) * grow).max(min_span);
        let k = (f64::from(w) / sx).min(f64::from(h) / sy);
        (k.is_finite() && k > 0.0).then_some(View {
            cx: (r.0 + r.2) / 2.0,
            cy: (r.1 + r.3) / 2.0,
            k,
            w: f64::from(w),
            h: f64::from(h),
        })
    }
    fn px(&self, x: f64) -> f32 {
        (self.w / 2.0 + (x - self.cx) * self.k) as f32
    }
    fn py(&self, y: f64) -> f32 {
        (self.h / 2.0 - (y - self.cy) * self.k) as f32
    }
    /// The projected bounds shown.
    fn shown(&self) -> (f64, f64, f64, f64) {
        let (hw, hh) = (self.w / 2.0 / self.k, self.h / 2.0 / self.k);
        (self.cx - hw, self.cy - hh, self.cx + hw, self.cy + hh)
    }
}

/// Projected bounds of longitude and latitude bounds.
fn merc_bounds((a0, b0, a1, b1): (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let (x0, y0) = mercator(a0, b0);
    let (x1, y1) = mercator(a1, b1);
    (x0, y0, x1, y1)
}

fn union(a: Option<(f64, f64, f64, f64)>, b: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    match a {
        None => b,
        Some(a) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
    }
}

/// What a base map is drawn in.
struct Ground {
    sea: Rgb,
    land: Rgb,
    /// The borders between countries and regions.
    border: Rgb,
    /// The cities' names, and the rings round the points.
    ink: Rgb,
    ring: Rgb,
    /// Whether the cities are drawn (`mapStyles.showLabels`).
    cities: bool,
}

/// The base map of a visual (`format.map`). Without a theme of its own, from the report's text and background
/// (light and dark): the sea a tint of the first data colour, the land near the background, the borders
/// between. Power BI's map themes are an online service's pictures: ours are Natural Earth's shapes in
/// colours of the same character, the aerial one without a photograph.
fn ground(f: &Fmt, ctx: &Ctx<'_>) -> Ground {
    let map = get(&f.raw, "map");
    let cities = get(map, "labels") != &Value::Bool(false);
    let of = |sea, land, border, ink, ring| Ground {
        sea,
        land,
        border,
        ink,
        ring,
        cities,
    };
    match sk(map, "theme").to_ascii_lowercase().as_str() {
        "aerial" => of(
            Rgb(0x0F, 0x2A, 0x43),
            Rgb(0x3F, 0x5B, 0x3A),
            Rgb(0x8C, 0x9C, 0x7C),
            Rgb::WHITE,
            Rgb::WHITE,
        ),
        "canvasdark" => of(
            Rgb(0x1B, 0x1E, 0x24),
            Rgb(0x35, 0x3A, 0x42),
            Rgb(0x6A, 0x70, 0x7A),
            Rgb(0xD5, 0xD9, 0xE0),
            Rgb(0x1B, 0x1E, 0x24),
        ),
        "canvaslight" => of(
            Rgb(0xE3, 0xE7, 0xEA),
            Rgb(0xFA, 0xFA, 0xF9),
            Rgb(0xB4, 0xB8, 0xBC),
            Rgb(0x55, 0x59, 0x5E),
            Rgb::WHITE,
        ),
        "grayscale" => of(
            Rgb(0xD6, 0xD6, 0xD6),
            Rgb(0xF2, 0xF2, 0xF2),
            Rgb(0x9A, 0x9A, 0x9A),
            Rgb(0x50, 0x50, 0x50),
            Rgb::WHITE,
        ),
        "road" => of(
            Rgb(0xAA, 0xD3, 0xE8),
            Rgb(0xF7, 0xF4, 0xEC),
            Rgb(0xB5, 0xA9, 0x96),
            Rgb(0x50, 0x50, 0x50),
            Rgb::WHITE,
        ),
        _ => of(
            ctx.band.mix(ctx.color(0), 0.14),
            ctx.fg.mix(ctx.bg, 0.96),
            ctx.fg.mix(ctx.bg, 0.7),
            ctx.muted,
            ctx.bg,
        ),
    }
}

/// The pixel rings of a country's polygons in `view` (polygons out of view left out).
fn country_rings(c: &geo::Country, view: &View) -> Vec<Vec<(f32, f32)>> {
    poly_rings(&c.polygons, &c.bounds, view)
}

/// The pixel rings of polygons in `view`, given each polygon's bounds (those out of view left
/// out).
fn poly_rings(
    polygons: &[Vec<Vec<(f64, f64)>>],
    bounds: &[(f64, f64, f64, f64)],
    view: &View,
) -> Vec<Vec<(f32, f32)>> {
    let shown = view.shown();
    let mut out = Vec::new();
    for (poly, bounds) in polygons.iter().zip(bounds) {
        let (x0, y0, x1, y1) = merc_bounds(*bounds);
        if x1 < shown.0 || x0 > shown.2 || y1 < shown.1 || y0 > shown.3 {
            continue;
        }
        for ring in poly {
            out.push(
                ring.iter()
                    .map(|&(lon, lat)| {
                        let (x, y) = mercator(lon, lat);
                        (view.px(x), view.py(y))
                    })
                    .collect(),
            );
        }
    }
    out
}

/// The pixel rings, in `view`, of the pieces that are on continent `c` of an outline of country `n`.
fn pieces_on(
    c: usize,
    n: &Nation,
    polygons: &[Vec<Vec<(f64, f64)>>],
    bounds: &[Bounds],
    view: &View,
) -> Vec<Vec<(f32, f32)>> {
    polygons
        .iter()
        .zip(bounds)
        .filter(|(_, b)| continents::holds(c, n, continents::middle(b)))
        .flat_map(|(p, b)| poly_rings(std::slice::from_ref(p), &[*b], view))
        .collect()
}

/// The pixel rings of region `i` in `view` (none out of view).
fn region_rings(i: usize, view: &View) -> Vec<Vec<(f32, f32)>> {
    let rings = regions().rings(i);
    let bounds = rings.iter().filter(|r| !r.is_empty()).map(|r| geo::bounds_of(r));
    match bounds.reduce(|a, b| union(Some(a), b)) {
        Some(b) => poly_rings(&[rings], &[b], view),
        None => Vec::new(),
    }
}

fn rings_path(rings: &[Vec<(f32, f32)>]) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    for r in rings.iter().filter(|r| r.len() >= 3) {
        let mut it = r.iter();
        if let Some(&(x, y)) = it.next() {
            pb.move_to(x, y);
            for &(x, y) in it {
                pb.line_to(x, y);
            }
            pb.close();
        }
    }
    pb.finish()
}

/// Rings thinned for a hit region.
fn hit_rings(rings: &[Vec<(f32, f32)>], most: usize) -> Vec<Vec<(f32, f32)>> {
    rings
        .iter()
        .take(most)
        .map(|r| {
            let step = r.len().div_ceil(MAX_HIT_POINTS).max(1);
            r.iter().step_by(step).copied().collect()
        })
        .collect()
}

/// The countries and regions of a map with a fill of their own (colour, opacity).
#[derive(Default)]
struct Fills {
    /// By index of [`geo::countries`].
    outlines: HashMap<usize, (Rgb, f32)>,
    /// By index of [`geo::basemap`]'s countries.
    areas: HashMap<usize, (Rgb, f32)>,
    /// By continent: the countries on it, piece by piece.
    continents: Vec<(usize, (Rgb, f32))>,
    /// By index of the regions.
    regions: Vec<(usize, (Rgb, f32))>,
    /// The countries and levels whose regions are outlined.
    split: BTreeSet<(usize, u8)>,
}

/// The offline base map in `view`: the sea, parallels and meridians, then every country's land
/// and borders with the `fills`.
fn base_map(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    view: &View,
    fills: &Fills,
    on: &Ground,
    avoid: &[(f32, f32, f32, f32)],
) -> bool {
    let Ground {
        sea, land, border, ..
    } = *on;
    let (w, h) = (view.w as f32, view.h as f32);
    cv.rect(0.0, 0.0, w, h, sea, 1.0);
    // parallels and meridians, about four across
    let span_deg = (view.w / view.k).to_degrees();
    let step = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 45.0]
        .into_iter()
        .find(|s| span_deg / s <= 6.0)
        .unwrap_or(60.0);
    let grid = sea.mix(on.ring, 0.5);
    let shown = view.shown();
    let mut lon = (shown.0.to_degrees() / step).floor() * step;
    for _ in 0..40 {
        let x = view.px(lon.to_radians());
        if x > w {
            break;
        }
        if x >= 0.0 {
            cv.line(x, 0.0, x, h, grid, 1.0, None);
        }
        lon += step;
    }
    let lat_of = |y: f64| (2.0 * y.exp().atan() - std::f64::consts::FRAC_PI_2).to_degrees();
    let mut lat = ((lat_of(shown.1) / step).floor() * step).max(-85.0);
    for _ in 0..40 {
        if lat > 85.0 {
            break;
        }
        let y = view.py(mercator(0.0, lat).1);
        if y < 0.0 {
            break;
        }
        if y <= h {
            cv.line(0.0, y, w, y, grid, 1.0, None);
        }
        lat += step;
    }
    let bw = if view.k > 2000.0 { 0.8 } else { 0.6 };
    // the browser app fetches the detailed layers when they are first read: not for a view of the
    // world that has no use for them
    let detailed = span_deg < DETAIL_DEG || !fills.areas.is_empty();
    let on_continent: (Vec<_>, Vec<_>) = if fills.continents.is_empty() {
        Default::default()
    } else {
        continents::outlines()
    };
    let fill_pieces = |cv: &mut Canvas,
                       of: &[(usize, &Nation)],
                       i: usize,
                       polygons: &[Vec<Vec<(f64, f64)>>],
                       bounds: &[Bounds]| {
        for (c, (fill, alpha)) in &fills.continents {
            for (_, n) in of.iter().filter(|(at, _)| *at == i) {
                if let Some(path) = rings_path(&pieces_on(*c, n, polygons, bounds, view)) {
                    cv.fill_path(&path, *fill, *alpha);
                }
            }
        }
    };
    let m = if detailed {
        geo::basemap()
    } else {
        &geo::NO_BASEMAP
    };
    if span_deg >= DETAIL_DEG || m.countries.is_empty() {
        // the world: the 1:110m countries
        for (i, c) in geo::countries().iter().enumerate() {
            let rings = country_rings(c, view);
            let Some(path) = rings_path(&rings) else {
                continue;
            };
            cv.fill_path(&path, land, 1.0);
            if let Some(&(fill, alpha)) = fills.outlines.get(&i) {
                cv.fill_path(&path, fill, alpha);
            }
            fill_pieces(cv, &on_continent.0, i, &c.polygons, &c.bounds);
            cv.stroke(&path, border, 1.0, bw, None);
        }
        // the filled countries too small for this scale (Singapore, Malta)
        for (i, (fill, alpha)) in &fills.areas {
            if geo::area_country(*i).is_none()
                && let Some(a) = m.countries.get(*i)
                && let Some(path) = rings_path(&poly_rings(&a.polygons, &a.bounds, view))
            {
                cv.fill_path(&path, *fill, *alpha);
                cv.stroke(&path, border, 1.0, bw, None);
            }
        }
    } else {
        // a region: the 1:50m countries, lakes and admin-1 boundaries
        for (i, a) in m.countries.iter().enumerate() {
            let rings = poly_rings(&a.polygons, &a.bounds, view);
            let Some(path) = rings_path(&rings) else {
                continue;
            };
            cv.fill_path(&path, land, 1.0);
            if let Some(&(fill, alpha)) = fills.areas.get(&i) {
                cv.fill_path(&path, fill, alpha);
            }
            fill_pieces(cv, &on_continent.1, i, &a.polygons, &a.bounds);
            cv.stroke(&path, border, 1.0, bw, None);
        }
        for l in &m.lakes {
            let rings = poly_rings(&l.polygons, &l.bounds, view);
            if let Some(path) = rings_path(&rings) {
                cv.fill_path(&path, sea, 1.0);
                cv.stroke(&path, border, 0.6, bw * 0.8, None);
            }
        }
        if span_deg < ADMIN1_DEG && fills.split.is_empty() {
            let c = border.mix(land, 0.4);
            for (pts, b) in &m.lines {
                if let Some(path) = line_path(pts, *b, view) {
                    cv.stroke(&path, c, 1.0, 0.5, Some((3.0, 2.0)));
                }
            }
        }
    }
    for (i, (fill, alpha)) in &fills.regions {
        if let Some(path) = rings_path(&region_rings(*i, view)) {
            cv.fill_path(&path, land, 1.0);
            cv.fill_path(&path, *fill, *alpha);
        }
    }
    for (nation, level) in &fills.split {
        for i in regions().siblings(*nation, *level) {
            if let Some(path) = rings_path(&region_rings(i, view)) {
                cv.stroke(&path, border, 1.0, bw * 0.8, None);
            }
        }
    }
    span_deg < CITY_DEG && on.cities && cities(cv, ctx, view, on, avoid, span_deg < SMALLER_DEG)
}

/// Longitudes across under which the base map takes the 1:50m layers (else the 1:110m
/// countries of the whole world).
const DETAIL_DEG: f64 = 90.0;
/// Longitudes across under which the admin-1 boundaries are drawn.
const ADMIN1_DEG: f64 = 70.0;
/// Longitudes across under which cities are drawn.
const CITY_DEG: f64 = 70.0;
/// Longitudes across under which GeoNames' smaller towns are drawn too.
const SMALLER_DEG: f64 = 8.0;

/// A line of (longitude, latitude) with its bounds, in `view` (`None` out of view).
fn line_path(pts: &[(f64, f64)], b: (f64, f64, f64, f64), view: &View) -> Option<tiny_skia::Path> {
    let shown = view.shown();
    let (x0, y0, x1, y1) = merc_bounds(b);
    if x1 < shown.0 || x0 > shown.2 || y1 < shown.1 || y0 > shown.3 {
        return None;
    }
    let mut pb = tiny_skia::PathBuilder::new();
    for (i, &(lon, lat)) in pts.iter().enumerate() {
        let (x, y) = mercator(lon, lat);
        if i == 0 {
            pb.move_to(view.px(x), view.py(y));
        } else {
            pb.line_to(view.px(x), view.py(y));
        }
    }
    pb.finish()
}

/// The cities of the view: a dot and the name on a veil of the land colour (readable over
/// filled countries), the larger first (Natural Earth's `scalerank`, then population), names
/// never overlapping each other or the boxes `avoid` (the data's bubbles and their names),
/// about one per 16,000 square pixels. Whether one of GeoNames' is among them, which are there with
/// `smaller` only.
fn cities(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    view: &View,
    on: &Ground,
    avoid: &[(f32, f32, f32, f32)],
    smaller: bool,
) -> bool {
    let (w, h) = (view.w as f32, view.h as f32);
    let shown = view.shown();
    let mut cand: Vec<&City> = towns()
        .cities
        .iter()
        .filter(|c| {
            if c.rank == SMALLER && !smaller {
                return false;
            }
            let (x, y) = mercator(c.lon, c.lat);
            x >= shown.0 && x <= shown.2 && y >= shown.1 && y <= shown.3
        })
        .collect();
    cand.sort_by_key(|c| (c.rank, std::cmp::Reverse(c.pop)));
    let most = ((w * h) / 16_000.0).clamp(2.0, 40.0) as usize;
    let px = (ctx.chart_px * 0.85).max(6.0);
    let dot = on.ink.mix(on.land, 0.25);
    let mut taken = avoid.to_vec();
    let mut placed = 0usize;
    let mut of_geonames = false;
    for c in cand {
        if placed >= most {
            break;
        }
        let (mx, my) = mercator(c.lon, c.lat);
        let (x, y) = (view.px(mx), view.py(my));
        let name = c.name.as_str();
        let nw = tw(ctx, name, px);
        // the name right of the dot, else left of it
        let right = (x - 3.0, y - px * 0.7, x + 4.0 + nw + 1.0, y + px * 0.7);
        let left = (x - 4.0 - nw - 1.0, y - px * 0.7, x + 3.0, y + px * 0.7);
        let fits = |r: &(f32, f32, f32, f32)| {
            r.0 >= 0.0
                && r.2 <= w
                && r.1 >= 0.0
                && r.3 <= h
                && !taken
                    .iter()
                    .any(|t| r.0 < t.2 && t.0 < r.2 && r.1 < t.3 && t.1 < r.3)
        };
        let Some((r, anchor, tx_x)) = [(right, Anchor::Start, x + 4.0), (left, Anchor::End, x - 4.0)]
            .into_iter()
            .find(|(r, _, _)| fits(r))
        else {
            continue;
        };
        taken.push(r);
        placed += 1;
        of_geonames |= c.rank == SMALLER;
        let (lx, lw) = match anchor {
            Anchor::End => (tx_x - nw - 1.0, nw + 2.0),
            _ => (tx_x - 1.0, nw + 2.0),
        };
        cv.rect(lx, y - px * 0.6, lw, px * 1.2, on.land, 0.7);
        let rad = if c.capital { 2.2 } else { 1.7 };
        cv.circle(x, y, rad, Some((dot, 1.0)), Some((on.ring, 0.8)));
        tx(cv, ctx, tx_x, y, name, px, on.ink, anchor);
    }
    of_geonames
}

/// The locations a map could not place, and those it placed where a namesake could be meant.
#[derive(Default)]
struct Doubts {
    /// Each location (once) and why.
    missed: Vec<(String, Miss)>,
    /// Each location (once) and the place it was read as.
    guessed: Vec<(String, String)>,
    /// How many could not be placed, when the rows given are not all of them.
    all: usize,
}

/// Most locations named in the count's tooltip and in the note, of each kind.
const MAX_NAMED: usize = 10;

impl Doubts {
    fn of(texts: &[(Option<&str>, Beside)], answers: &[Option<Answer>], fr: bool) -> Doubts {
        let mut out = Doubts::default();
        let mut seen = std::collections::HashSet::new();
        for ((text, by), answer) in texts.iter().zip(answers) {
            let (Some(text), Some(a)) = (text, answer) else {
                continue;
            };
            if !seen.insert((*text, *by)) {
                continue;
            }
            match a.place {
                Err(m) => out.missed.push((clip(text, 200), m)),
                Ok(p) if a.guessed => out.guessed.push((clip(text, 200), p.full_name(fr))),
                Ok(_) => {}
            }
        }
        out
    }

    /// The visual's note: how many locations, their names and why.
    fn note(&self) -> Option<String> {
        let mut out = Vec::new();
        let names = |l: &mut dyn Iterator<Item = String>, n: usize| {
            let l: Vec<String> = l.take(MAX_NAMED).collect();
            let more = if n > l.len() {
                format!(", and {} more", n - l.len())
            } else {
                String::new()
            };
            format!("{}{more}", l.join(", "))
        };
        for (miss, why) in [
            (
                Miss::Unknown,
                "not found among the bundled countries, regions, towns and postal codes",
            ),
            (
                Miss::Several,
                "the name of several places: add the country or state",
            ),
            (
                Miss::NoArea,
                "on no area of the map (its areas' id or property values)",
            ),
            (
                Miss::Address,
                "addresses, which need geocoding by an online map service",
            ),
        ] {
            let mut of = self
                .missed
                .iter()
                .filter(|(_, m)| *m == miss)
                .map(|(t, _)| t.clone());
            let mut n = of.clone().count();
            if miss == Miss::Unknown {
                n += self.all.saturating_sub(self.missed.len());
            }
            if n > 0 {
                out.push(format!("{n} location(s) {why}: {}", names(&mut of, n)));
            }
        }
        if !self.guessed.is_empty() {
            let mut of = self.guessed.iter().map(|(t, p)| format!("{t} \u{2192} {p}"));
            out.push(format!(
                "{} location(s) could be elsewhere: {}",
                self.guessed.len(),
                names(&mut of, self.guessed.len())
            ));
        }
        (!out.is_empty()).then(|| out.join("; "))
    }

    /// The counts at the bottom left of a map, their tooltip naming the locations.
    fn mark(&self, cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx) {
        let (n, g) = (self.missed.len().max(self.all), self.guessed.len());
        let mut text = Vec::new();
        if n > 0 {
            let words = ctx.own(if n == 1 { "map_missed_one" } else { "map_missed" });
            text.push(words.replace("{n}", &n.to_string()));
        }
        if g > 0 {
            text.push(ctx.own("map_check").replace("{n}", &g.to_string()));
        }
        if text.is_empty() {
            return;
        }
        let text = text.join(", ");
        let px = (ctx.chart_px * 0.85).max(6.0);
        let (w, h) = (tw(ctx, &text, px) + 8.0, px * 1.6);
        if w > b.w || b.h < px * 3.0 {
            return;
        }
        cv.rect(0.0, b.h - h, w, h, ctx.bg, 0.9);
        tx(cv, ctx, 4.0, b.h - h / 2.0, &text, px, ctx.fg, Anchor::Start);
        if !ctx.ix.on() {
            return;
        }
        let why = |m: Miss| {
            ctx.own(match m {
                Miss::Unknown => "map_unknown",
                Miss::NoArea => "map_no_area",
                Miss::Several => "map_several",
                Miss::Address => "map_address",
            })
        };
        let more = |n: usize| {
            (n > MAX_NAMED).then(|| {
                let left = (n - MAX_NAMED).to_string();
                ("\u{2026}".to_string(), ctx.own("map_more").replace("{n}", &left))
            })
        };
        let mut tip: Vec<(String, String)> = Vec::new();
        tip.extend(
            self.missed
                .iter()
                .take(MAX_NAMED)
                .map(|(t, m)| (t.clone(), why(*m))),
        );
        tip.extend(more(n));
        tip.extend(self.guessed.iter().take(MAX_NAMED).cloned());
        tip.extend(more(g));
        cv.hit(ctx.ix.hit(
            HitShape::Rect {
                x: 0.0,
                y: b.h - h,
                w,
                h,
            },
            HitAction::None,
            tip,
        ));
    }
}

/// The columns of a map's locations.
struct Location {
    /// The locations' column: the lowest level of a hierarchy.
    at: Option<usize>,
    /// The columns that say where they are, from the widest: the levels above, the legend.
    beside: Vec<usize>,
    /// Latitude and longitude: the wells, else the columns of these data categories.
    latlon: Option<(usize, usize)>,
}

impl Location {
    fn of(ds: &Dataset) -> Location {
        let cols = &ds.cols;
        let by_place = |m: Meaning| cols.iter().position(|c| c.place == m);
        let latlon = col_at(cols, "Y")
            .zip(col_at(cols, "X"))
            .or_else(|| by_place(Meaning::Latitude).zip(by_place(Meaning::Longitude)));
        let levels: Vec<usize> = (0..cols.len())
            .filter(|i| {
                cols.get(*i).is_some_and(|c| {
                    c.rc == Rc::Cat && !matches!(c.place, Meaning::Latitude | Meaning::Longitude)
                })
            })
            .collect();
        let mut beside: Vec<usize> = levels.clone();
        let at = beside.pop();
        // a legend of countries or of states
        if let Some(l) = col_at(cols, "Series") {
            let says = match cols.get(l).map(|c| c.place) {
                Some(Meaning::Continent | Meaning::Country | Meaning::Region) => true,
                Some(Meaning::Any) => {
                    places::all_countries(rows(ds).iter().filter_map(|r| r.get(l).and_then(Value::as_str)))
                }
                _ => false,
            };
            if says {
                beside.push(l);
            }
        }
        // continents, then countries, before states, whatever the wells' order
        beside.sort_by_key(|i| match cols.get(*i).map(|c| c.place) {
            Some(Meaning::Continent) => 0,
            Some(Meaning::Country) => 1,
            _ => 2,
        });
        Location { at, beside, latlon }
    }

    /// Each row's location, with what stands beside it: `above`, the members drilled into, and
    /// its other columns.
    fn texts<'a>(&self, ds: &'a Dataset, above: &[&'a str]) -> Vec<(Option<&'a str>, Beside)> {
        let mut read: HashMap<Vec<&str>, Beside> = HashMap::new();
        rows(ds)
            .iter()
            .map(|r| {
                let cell = |i: usize| r.get(i).and_then(Value::as_str);
                let others: Vec<&str> = self.beside.iter().map(|i| cell(*i).unwrap_or("")).collect();
                let by = *read.entry(others).or_insert_with_key(|others| {
                    let meaning = |i: &usize| ds.cols.get(*i).map_or(Meaning::Any, |c| c.place);
                    places::beside(
                        above
                            .iter()
                            .map(|t| (*t, Meaning::Any))
                            .chain(others.iter().copied().zip(self.beside.iter().map(meaning))),
                    )
                });
                (self.at.and_then(cell), by)
            })
            .collect()
    }
}

/// Why the detailed maps are not here: the browser app is still waiting for them, or its server
/// could not give them.
pub(crate) fn details_missing(ctx: &Ctx<'_>) -> Option<String> {
    #[cfg(target_arch = "wasm32")]
    {
        let states = [
            bicraft_parts::BASEMAP,
            bicraft_parts::REGIONS,
            bicraft_parts::PLACES,
            bicraft_parts::GEONAMES,
        ]
        .map(bicraft_parts::asked);
        if states.contains(&Some(bicraft_parts::State::Failed)) {
            return Some(ctx.own("map_failed"));
        }
        if states.contains(&Some(bicraft_parts::State::Loading)) {
            return Some(ctx.own("map_loading"));
        }
    }
    let _ = ctx;
    None
}

/// A map of bubbles at their latitude and longitude, or at the place a location names; a filled
/// map's countries and regions filled.
/// The names of a map's places (`categoryLabels`), each where it has room.
struct Names {
    px: f32,
    ink: Option<Rgb>,
    /// The box under each name: its colour and opacity; `None`: a veil of the land.
    box_: Option<(Rgb, f32)>,
    /// Each name with its left edge, its middle height and its width.
    at: Vec<(String, f32, f32, f32)>,
}

/// The names of the places `at` (row, x, y, radius; 0 for an area) on a map of this `size`: under the
/// point, over it, or beside it, the largest first, none over another nor over a bubble (`taken`, which they join).
fn point_names(
    ds: &Dataset,
    column: Option<usize>,
    f: &Fmt,
    ctx: &Ctx<'_>,
    size: (f32, f32),
    at: &[(usize, f32, f32, f32)],
    taken: &mut Vec<(f32, f32, f32, f32)>,
) -> Names {
    let set = get(&f.raw, "category_labels");
    let px =
        fin(get(set, "font_size")).map_or(ctx.chart_px, |p| (p as f32).clamp(6.0, 40.0) * crate::data::PT);
    let veil =
        1.0 - fin(get(set, "background_transparency")).map_or(0.0, |t| t.clamp(0.0, 100.0)) as f32 / 100.0;
    let mut out = Names {
        px,
        ink: Rgb::from_value(get(set, "color")),
        box_: (get(set, "background") == &Value::Bool(true)).then(|| {
            (
                Rgb::from_value(get(set, "background_color")).unwrap_or(ctx.bg),
                veil,
            )
        }),
        at: Vec::new(),
    };
    let Some(column) = column.filter(|_| get(set, "show") == &Value::Bool(true)) else {
        return out;
    };
    let mut order: Vec<&(usize, f32, f32, f32)> = at.iter().collect();
    order.sort_by(|a, b| b.3.total_cmp(&a.3));
    let half = px * 0.6;
    let shape = ds.cols.get(column).map(|c| c.cf());
    for &&(row, x, y, r) in order.iter().take(MAX_MARKS) {
        let value = rows(ds)
            .get(row)
            .and_then(|r| r.get(column))
            .unwrap_or(&Value::Null);
        let name = crate::fmt::fmt_cell(value, shape.as_ref(), &ctx.loc, false);
        let name = crate::charts::fit(ctx, &name, size.0 * 0.4, px);
        let w = tw(ctx, &name, px);
        if name.is_empty() || name == "…" {
            continue;
        }
        let places = if r > 0.0 {
            vec![
                (x - w / 2.0, y + r + half + 1.0),
                (x - w / 2.0, y - r - half - 1.0),
                (x + r + 3.0, y),
                (x - r - 3.0 - w, y),
            ]
        } else {
            vec![(x - w / 2.0, y)]
        };
        let free = |&(x0, mid): &(f32, f32)| {
            let q = (x0 - 1.0, mid - half, x0 + w + 1.0, mid + half);
            let inside = q.0 >= 0.0 && q.1 >= 0.0 && q.2 <= size.0 && q.3 <= size.1;
            inside
                && taken
                    .iter()
                    .all(|t| q.2 <= t.0 || q.0 >= t.2 || q.3 <= t.1 || q.1 >= t.3)
        };
        if let Some((x0, mid)) = places.into_iter().find(free) {
            taken.push((x0 - 1.0, mid - half, x0 + w + 1.0, mid + half));
            out.at.push((name, x0, mid, w));
        }
    }
    out
}

impl Names {
    fn draw(&self, cv: &mut Canvas, ctx: &Ctx<'_>, on: &Ground) {
        let (fill, alpha) = self.box_.unwrap_or((on.land, 0.7));
        for (name, x, y, w) in &self.at {
            cv.rect(x - 1.0, y - self.px * 0.6, w + 2.0, self.px * 1.2, fill, alpha);
            let ink = self.ink.unwrap_or(on.ink);
            tx(cv, ctx, *x, *y, name, self.px, ink, Anchor::Start);
        }
    }
}

pub(crate) fn bubble_map(
    cv: &mut Canvas,
    v: &Value,
    ds: &Dataset,
    b: Bx,
    f: &Fmt,
    ctx: &Ctx<'_>,
    kind: &str,
) -> MapOut {
    let cols = &ds.cols;
    let loc = Location::of(ds);
    let (ci, latlon) = (loc.at, loc.latlon);
    let li = col_at(cols, "Series");
    let si = col_at(cols, "Size");
    // (See records of a place follows the measure of its size)
    let is_value = |i: &usize| {
        let kind = cols.get(*i).map_or("", |c| c.kind.as_str());
        matches!(kind, "measure" | "aggregation")
    };
    let measure = si.filter(is_value);
    if latlon.is_none() && ci.is_none() {
        if arr(get(v, "fields")).is_empty() {
            blank_visual(cv, ctx, b, ICON_MAP);
        } else {
            nothing::draw(cv, ctx, b, kind, Why::Fields);
        }
        return MapOut {
            status: "blank",
            note: None,
        };
    }
    // the place each row's location names; with latitude and longitude, only a filled map's
    let above: Vec<&str> = arr(get(get(v, "drill"), "path"))
        .iter()
        .filter_map(|p| get(p, "value").as_str())
        .collect();
    let texts = loc.texts(ds, &above);
    let meaning = ci.and_then(|c| cols.get(c)).map_or(Meaning::Any, |c| c.place);
    let answers = if latlon.is_some() && kind != "mapFilled" {
        vec![None; texts.len()]
    } else {
        places::place_all(&texts, meaning)
    };
    let place = |i: usize| answers.get(i).copied().flatten().and_then(|a| a.place.ok());
    let has_area = |p: Place| !matches!(p, Place::City(_) | Place::Postal(_));
    let any_area = (0..answers.len()).filter_map(place).any(has_area);
    let filled = kind == "mapFilled" && any_area;
    let doubts = if latlon.is_some() && !filled {
        Doubts::default()
    } else {
        Doubts {
            all: ds.missed_places,
            ..Doubts::of(&texts, &answers, ctx.ui_lang == "fr")
        }
    };
    if latlon.is_none() && !(0..answers.len()).any(|i| place(i).is_some()) && !rows(ds).is_empty() {
        let words = ctx.own("map_offline");
        let mut lines: Vec<String> = words.lines().map(str::to_string).collect();
        if let Some(why) = details_missing(ctx) {
            lines.truncate(1);
            lines.push(why);
        }
        let out = placeholder(
            cv,
            b,
            ctx,
            &lines,
            format!(
                "nothing drawn: {}; Latitude and Longitude draw bubbles anywhere",
                doubts.note().unwrap_or_else(|| "no location".into())
            ),
        );
        doubts.mark(cv, ctx, b);
        return out;
    }
    let (items, leg_idx) = legend(ds, li, f, ctx);
    // without a legend: the report's colour for every point, else the theme's first
    let one = f.colors.def.unwrap_or(ctx.color(0));
    let color_of = |row: usize| {
        let of_legend = leg_idx.get(row).and_then(|i| items.get(*i)).map(|x| x.1);
        row_fill(ds, row).or(of_legend).unwrap_or(one)
    };
    tell_apart(
        items.iter().map(|x| x.1),
        if filled { Kind::Fill } else { Kind::Point },
    );
    let (lt, lb) = if !items.is_empty() && f.legend_show != Some(false) {
        let title = li.and_then(|l| cols.get(l)).map_or("", |c| c.name.as_str());
        map_legend(cv, ctx, v, f, &items, title, b)
    } else {
        (0.0, 0.0)
    };
    let (top, h) = (lt, (b.h - lt - lb).max(1.0));
    // points: (row, projected x, y, size)
    let mut pts: Vec<(usize, f64, f64, Option<f64>)> = Vec::new();
    let mut extent: Option<Bounds> = None;
    let mut cities_extent: Option<Bounds> = None;
    let mut bounds_of: HashMap<Place, Option<Bounds>> = HashMap::new();
    for (i, r) in rows(ds).iter().enumerate().take(MAX_MARKS) {
        let size = si.and_then(|s| r.get(s)).and_then(fin);
        if let Some((yi, xi)) = latlon.filter(|_| !filled) {
            let (Some(lat), Some(lon)) = (r.get(yi).and_then(fin), r.get(xi).and_then(fin)) else {
                continue;
            };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                continue;
            }
            let (x, y) = mercator(lon, lat);
            pts.push((i, x, y, size));
            continue;
        }
        let Some(p) = place(i) else { continue };
        let Some((lon, lat)) = p.point() else { continue };
        let (x, y) = mercator(lon, lat);
        if has_area(p) {
            let around = *bounds_of.entry(p).or_insert_with(|| match p {
                Place::Country(n) => regions().nations.get(n).and_then(|n| n.bounds()),
                Place::Region(r) => regions().bounds(r),
                Place::Continent(c) => continents::view(c),
                Place::City(_) | Place::Postal(_) | Place::Own(_) => None,
            });
            extent = Some(union(extent, around.map_or((x, y, x, y), merc_bounds)));
        } else {
            cities_extent = Some(union(cities_extent, (x, y, x, y)));
        }
        if !(filled && has_area(p)) {
            pts.push((i, x, y, size));
        }
    }
    // the attribution Natural Earth suggests (its data is public domain)
    // the view: 15 % around the bubbles at latitude and longitude or at cities (at least 6°
    // across, so that a lone bubble shows its surroundings), 5 % around the countries and regions
    let view = if latlon.is_some() && !filled && !pts.is_empty() {
        let mut r = None;
        for p in &pts {
            r = Some(union(r, (p.1, p.2, p.1, p.2)));
        }
        r.and_then(|r| View::fit(r, 1.3, 6.0, b.w, h))
    } else if let Some(e) = extent {
        let e = cities_extent.map_or(e, |c| union(Some(e), c));
        View::fit(e, 1.1, 2.0, b.w, h)
    } else if let Some(c) = cities_extent {
        View::fit(c, 1.3, 6.0, b.w, h)
    } else {
        None
    };
    let (view, placed) = match view {
        Some(v) => (Some(v), true),
        // nothing placed: the world
        None => (
            View::fit(merc_bounds((-180.0, -58.0, 180.0, 80.0)), 1.0, 2.0, b.w, h),
            false,
        ),
    };
    let Some(view) = view else {
        return drawn(None);
    };
    let Some(mut layer) = cv.layer(0.0, top, b.w, h) else {
        return drawn(None);
    };
    // a point is its row's place: every level of the location, and the legend
    let mut groups: Vec<Option<usize>> = (0..cols.len())
        .filter(|i| cols.get(*i).is_some_and(|c| c.rc == Rc::Cat))
        .map(Some)
        .collect();
    groups.push(li);
    let mut fills = Fills::default();
    // the first row of each place filled
    let mut firsts: Vec<(Place, usize)> = Vec::new();
    for (i, r) in rows(ds).iter().enumerate().take(MAX_MARKS) {
        let Some(p) = place(i).filter(|_| latlon.is_none() || filled) else {
            continue;
        };
        if let Place::Region(n) = p
            && let Some(x) = regions().regions.get(n)
        {
            fills.split.insert((x.nation, x.level));
        }
        if !filled || !has_area(p) || firsts.iter().any(|(q, _)| *q == p) {
            continue;
        }
        firsts.push((p, i));
        let col = color_of(i);
        let look = (col, 0.9 * ctx.ix.alpha(&point(r, &groups)));
        match p {
            Place::Country(n) => {
                let Some(n) = regions().nations.get(n) else {
                    continue;
                };
                fills.outlines.extend(n.outline().map(|o| (o, look)));
                fills.areas.extend(n.area().map(|a| (a, look)));
            }
            Place::Region(n) => fills.regions.push((n, look)),
            Place::Continent(n) => fills.continents.push((n, look)),
            Place::City(_) | Place::Postal(_) | Place::Own(_) => {}
        }
    }
    let zmax = pts.iter().map(|p| p.3.unwrap_or(0.0).abs()).fold(0.0, f64::max);
    let rmax = 20.0f32.min(h / 8.0).max(4.0);
    let radius = |z: Option<f64>| match z {
        Some(z) if zmax > 0.0 => 3.0 + ((z.abs() / zmax).sqrt() as f32) * (rmax - 3.0),
        _ => 5.0,
    };
    let on = ground(f, ctx);
    // the points' names, then the cities', keep clear of the bubbles
    let mut avoid: Vec<(f32, f32, f32, f32)> = pts
        .iter()
        .map(|p| (view.px(p.1), view.py(p.2), radius(p.3)))
        .map(|(x, y, r)| (x - r, y - r, x + r, y + r))
        .collect();
    let mut at: Vec<(usize, f32, f32, f32)> = pts
        .iter()
        .map(|p| (p.0, view.px(p.1), view.py(p.2), radius(p.3)))
        .collect();
    at.extend(firsts.iter().filter_map(|(p, i)| {
        let (lon, lat) = p.point()?;
        let (x, y) = mercator(lon, lat);
        Some((*i, view.px(x), view.py(y), 0.0))
    }));
    let names = point_names(ds, ci, f, ctx, (b.w, h), &at, &mut avoid);
    let named = base_map(&mut layer, ctx, &view, &fills, &on, &avoid);
    if ctx.ix.on() {
        for (p, i) in &firsts {
            let Some(r) = rows(ds).get(*i) else { continue };
            let rings = match p {
                Place::Continent(c) => {
                    let mut rings: Vec<_> = continents::outlines()
                        .0
                        .iter()
                        .filter_map(|(i, n)| Some((geo::countries().get(*i)?, n)))
                        .flat_map(|(o, n)| pieces_on(*c, n, &o.polygons, &o.bounds, &view))
                        .collect();
                    // the most detailed are the largest: the islands past the limit are left out
                    rings.sort_by_key(|r| std::cmp::Reverse(r.len()));
                    rings
                }
                Place::Country(n) => {
                    let n = regions().nations.get(*n);
                    let outline = n.and_then(|n| n.outline()).and_then(|o| geo::countries().get(o));
                    let area = n
                        .and_then(|n| n.area())
                        .and_then(|a| geo::basemap().countries.get(a));
                    match (outline, area) {
                        (Some(c), _) => country_rings(c, &view),
                        (None, Some(a)) => poly_rings(&a.polygons, &a.bounds, &view),
                        (None, None) => Vec::new(),
                    }
                }
                Place::Region(n) => region_rings(*n, &view),
                Place::City(_) | Place::Postal(_) | Place::Own(_) => Vec::new(),
            };
            if rings.is_empty() {
                continue;
            }
            layer.hit(ctx.ix.hit(
                HitShape::Polygon {
                    rings: hit_rings(
                        &rings,
                        if matches!(p, Place::Continent(_)) {
                            MAX_CONTINENT_RINGS
                        } else {
                            MAX_HIT_RINGS
                        },
                    ),
                },
                ctx.ix.select_value(&point(r, &groups), measure),
                tip(ds, r, &[], ctx),
            ));
        }
    }
    // bubbles, biggest first so small ones stay clickable
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|a, b| {
        let z = |i: &usize| pts.get(*i).and_then(|p| p.3).unwrap_or(0.0).abs();
        z(b).partial_cmp(&z(a)).unwrap_or(std::cmp::Ordering::Equal)
    });
    // many points as a heat map, or those close to one another as one with their number
    let heat = crate::map_layers::Heat::of(get(&f.raw, "map_heat"), ctx, one).filter(|_| !pts.is_empty());
    let set = get(&f.raw, "map_clusters");
    if let Some(heat) = &heat {
        let weight = |z: Option<f64>| match heat.by_size {
            true => z.map_or(0.0, |z| (z.abs() / zmax.max(f64::MIN_POSITIVE)) as f32),
            false => 1.0,
        };
        let at: Vec<(f32, f32, f32)> = pts
            .iter()
            .map(|p| (view.px(p.1), view.py(p.2), weight(p.3)))
            .collect();
        let lat = view.cy.sinh().atan();
        heat.draw(&mut layer, &at, (b.w, h), (view.k, lat));
    }
    // (a map's heat map takes the place of its bubbles; an Azure map has both unless they are off)
    let plain = heat.is_none() || (kind == "mapAzure" && get(set, "bubbles") != &Value::Bool(false));
    let clusters = crate::map_layers::Clusters::of(set, ctx, one).filter(|_| plain);
    let mut alone: Option<std::collections::HashSet<usize>> = None;
    if let Some(all) = &clusters {
        let at: Vec<(f32, f32)> = pts.iter().map(|p| (view.px(p.1), view.py(p.2))).collect();
        let mut one_by_one = std::collections::HashSet::new();
        for c in all.gather(&at) {
            if let [i] = c.of.as_slice() {
                one_by_one.insert(*i);
                continue;
            }
            let r = all.draw(&mut layer, ctx, &c, on.ring);
            if ctx.ix.on() {
                let of = crate::visual_words::word(&ctx.ui_lang, "Points");
                let n = ctx.loc.number(c.of.len() as f64, 0, 0, true);
                layer.hit(ctx.ix.hit(
                    HitShape::Circle { cx: c.x, cy: c.y, r },
                    HitAction::None,
                    vec![(of.to_string(), n)],
                ));
            }
        }
        alone = Some(one_by_one);
    }
    for i in order {
        let Some(&(ri, x, y, z)) = pts.get(i) else {
            continue;
        };
        if alone.as_ref().is_some_and(|a| !a.contains(&i)) {
            continue;
        }
        let Some(r) = rows(ds).get(ri) else { continue };
        let rad = radius(z);
        let c = color_of(ri);
        let pt = point(r, &groups);
        let alpha = ctx.ix.alpha(&pt);
        let (x, y) = (view.px(x), view.py(y));
        if plain {
            layer.circle(x, y, rad, Some((c, 0.85 * alpha)), Some((on.ring, 1.0)));
        }
        if ctx.ix.on() {
            let t = tip(ds, r, &[], ctx);
            layer.hit(ctx.ix.hit(
                HitShape::Circle {
                    cx: x,
                    cy: y,
                    r: rad.max(4.0),
                },
                ctx.ix.select_value(&pt, measure),
                t,
            ));
        }
    }
    names.draw(&mut layer, ctx, &on);
    cv.draw(&layer, 0.0, top, 1.0);
    let whole = Bx { w: b.w, h: top + h };
    // (GeoNames' licence asks for its name beside what is taken from it)
    let geonames = named || (0..answers.len()).filter_map(place).any(Place::of_geonames);
    let made = || {
        let of = ctx.own("map_made");
        if geonames {
            of.replace("Natural Earth", "Natural Earth, GeoNames")
        } else {
            of
        }
    };
    offline_mark(cv, ctx, whole, &details_missing(ctx).unwrap_or_else(made));
    doubts.mark(cv, ctx, whole);
    if !placed {
        return drawn(Some(doubts.note().unwrap_or_else(|| {
            "no location with a valid latitude and longitude".into()
        })));
    }
    let mut note = if filled {
        "filled map drawn offline: the countries and regions its locations name, filled on Natural Earth \
         outlines, no map tiles"
            .to_string()
    } else if kind == "mapFilled" {
        "filled map drawn offline: its locations are not countries or regions, so they are drawn as bubbles \
         on Natural Earth outlines, no map tiles"
            .to_string()
    } else if latlon.is_some() {
        "drawn offline: bubbles at their latitude and longitude on the Natural Earth basemap, no map tiles"
            .to_string()
    } else {
        "drawn offline: bubbles at the countries, regions and cities their locations name, on the Natural \
         Earth basemap, no map tiles"
            .to_string()
    };
    if let Some(u) = doubts.note() {
        note = format!("{note}; {u}");
    }
    drawn(Some(note))
}

// ---------------------------------------------------------------------------------------------
// Shape map
// ---------------------------------------------------------------------------------------------

/// A projection of longitude and latitude in degrees (`None`: the far side of a globe).
fn project(kind: &str, lon: f64, lat: f64, center: (f64, f64)) -> Option<(f64, f64)> {
    let (l, p) = (lon.to_radians(), lat.to_radians());
    match kind {
        "equirectangular" => Some((l, p)),
        "orthographic" => {
            let (l0, p0) = (center.0.to_radians(), center.1.to_radians());
            let cosc = p0.sin() * p.sin() + p0.cos() * p.cos() * (l - l0).cos();
            (cosc >= 0.0).then(|| {
                (
                    p.cos() * (l - l0).sin(),
                    p0.cos() * p.sin() - p0.sin() * p.cos() * (l - l0).cos(),
                )
            })
        }
        "albersusa" => {
            // Albers' equal-area conic: standard parallels, the centre, the scale and the place
            // of each part (Alaska at a third of its size and Hawaii in insets below California)
            let alaska = lat > 50.0 && !(-129.0..=170.0).contains(&lon);
            let hawaii = (15.0..30.0).contains(&lat) && (-180.0..-150.0).contains(&lon);
            let (p1, p2, lat0, lon0, scale, at) = if alaska {
                (55.0f64, 65.0f64, 62.0f64, -153.0f64, 0.35, (-0.31, -0.22))
            } else if hawaii {
                (8.0, 18.0, 20.5, -157.5, 1.0, (-0.17, -0.22))
            } else {
                (29.5, 45.5, 37.5, -96.0, 1.0, (0.0, 0.0))
            };
            // the Aleutians past the antimeridian stay west of Alaska
            let lon = if alaska && lon > 0.0 { lon - 360.0 } else { lon };
            let (p1, p2, p0) = (p1.to_radians(), p2.to_radians(), lat0.to_radians());
            let n = (p1.sin() + p2.sin()) / 2.0;
            let c = p1.cos().powi(2) + 2.0 * n * p1.sin();
            let rho = |q: f64| (c - 2.0 * n * q.sin()).max(0.0).sqrt() / n;
            let th = n * (lon - lon0).to_radians();
            Some((
                scale * rho(p) * th.sin() + at.0,
                scale * (rho(p0) - rho(p) * th.cos()) + at.1,
            ))
        }
        _ => Some(mercator(lon, lat)),
    }
}

/// The rings of a snapshot shape (`[x, y, x, y, …]` lists).
fn rings_of(shape: &Value) -> Vec<Vec<(f64, f64)>> {
    arr(get(shape, "rings"))
        .iter()
        .take(10_000)
        .map(|r| {
            arr(r)
                .chunks(2)
                .filter_map(|c| Some((fin(c.first()?)?, fin(c.get(1)?)?)))
                .collect()
        })
        .collect()
}

/// A shape map's areas, coloured by its data.
pub(crate) fn shape_map(cv: &mut Canvas, v: &Value, ds: &Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>) -> MapOut {
    let sm = get(v, "shape_map");
    let title = ctx.own("shape_map");
    let shapes = arr(get(sm, "shapes"));
    if shapes.is_empty() {
        let err = sk(sm, "error");
        let (line, note) = match sk(sm, "source") {
            "custom" => (
                ctx.own("shape_map_unreadable").replace("{why}", &clip(err, 80)),
                format!("the custom map cannot be read: {}", clip(err, 300)),
            ),
            "url" => (
                ctx.own("shape_map_url"),
                "the map comes from a URL: not fetched".to_string(),
            ),
            _ => (
                ctx.own("shape_map_choose"),
                "Desktop's built-in shape maps are Microsoft's map data, not part of BIcraft: choose World \
                 countries (Natural Earth) or add a custom TopoJSON or GeoJSON map (shape_map.set_map)"
                    .to_string(),
            ),
        };
        return placeholder(cv, b, ctx, &[title, line], note);
    }
    // areas past those drawn: said under the map
    let past = shapes.len().saturating_sub(MAX_SHAPES);
    let b = match past {
        0 => b,
        _ => {
            let count = (title.clone(), format!("{MAX_SHAPES} / {}", shapes.len()));
            crate::past::warned(cv, ctx, b, &ctx.t("lacks_items", "Items missing"), &[count])
        }
    };
    let cols = &ds.cols;
    let ci = cols.iter().position(|c| c.rc == Rc::Cat);
    let li = col_at(cols, "Series");
    // the rows by location key
    let mut by_key: HashMap<String, usize> = HashMap::new();
    if let Some(ci) = ci {
        for (i, r) in rows(ds).iter().enumerate() {
            if let Some(x) = r.get(ci) {
                let k = match x {
                    Value::String(s) => s.trim().to_lowercase(),
                    Value::Null => continue,
                    other => other.to_string(),
                };
                by_key.entry(k).or_insert(i);
            }
        }
    }
    let (items, leg_idx) = legend(ds, li, f, ctx);
    let one = f.colors.def.unwrap_or(ctx.color(0));
    tell_apart(items.iter().map(|x| x.1), Kind::Fill);
    // Color saturation alone does not shade the areas: Desktop 2.159.1231.0 fills every matched
    // area with the one location colour (docs/formats/maps.md, "Checked in Desktop")
    let (lt, lb) = if !items.is_empty() && f.legend_show != Some(false) {
        let t = li.and_then(|l| cols.get(l)).map_or("", |c| c.name.as_str());
        map_legend(cv, ctx, v, f, &items, t, b)
    } else {
        (0.0, 0.0)
    };
    let (top, h) = (lt, (b.h - lt - lb).max(1.0));
    // projection: degrees when every coordinate is a longitude and a latitude
    let all: Vec<Vec<Vec<(f64, f64)>>> = shapes.iter().take(MAX_SHAPES).map(rings_of).collect();
    let geo = all
        .iter()
        .flatten()
        .flatten()
        .all(|(x, y)| (-180.0..=180.0).contains(x) && (-90.0..=90.0).contains(y));
    let (mut a0, mut b0, mut a1, mut b1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in all.iter().flatten().flatten() {
        a0 = a0.min(x);
        a1 = a1.max(x);
        b0 = b0.min(y);
        b1 = b1.max(y);
    }
    let center = ((a0 + a1) / 2.0, (b0 + b1) / 2.0);
    let kind = sk(sm, "projection").to_ascii_lowercase();
    let proj = |x: f64, y: f64| {
        if geo {
            project(&kind, x, y, center)
        } else {
            Some((x, y))
        }
    };
    let projected: Vec<Vec<Vec<(f64, f64)>>> = all
        .iter()
        .map(|rs| {
            rs.iter()
                .map(|r| r.iter().filter_map(|&(x, y)| proj(x, y)).collect())
                .collect()
        })
        .collect();
    // each shape's row: the first of its keys that a location matches
    let shape_rows: Vec<Option<usize>> = shapes
        .iter()
        .take(MAX_SHAPES)
        .map(|shape| {
            arr(get(shape, "keys"))
                .iter()
                .filter_map(Value::as_str)
                .find_map(|k| by_key.get(&k.trim().to_lowercase()).copied())
        })
        .collect();
    // Zoom › Auto zoom ("zoom in on shapes with available data", theme schema): the bounds of
    // the matched shapes, else the whole map
    let auto_zoom = get(sm, "auto_zoom") == &Value::Bool(true) && shape_rows.iter().any(Option::is_some);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let ring_bounds = |r: &Vec<(f64, f64)>| {
        r.iter().fold(
            (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
            |(a, b, c, d), &(x, y)| (a.min(x), b.min(y), c.max(x), d.max(y)),
        )
    };
    for (rs, row) in projected.iter().zip(&shape_rows) {
        if auto_zoom {
            // a matched shape's widest ring: its main land (mainland France, not French Guiana)
            if row.is_none() {
                continue;
            }
            let widest = rs
                .iter()
                .filter(|r| !r.is_empty())
                .map(ring_bounds)
                .max_by(|a, b| {
                    let area = |r: &(f64, f64, f64, f64)| (r.2 - r.0) * (r.3 - r.1);
                    area(a).partial_cmp(&area(b)).unwrap_or(std::cmp::Ordering::Equal)
                });
            if let Some(r) = widest {
                (x0, y0, x1, y1) = (x0.min(r.0), y0.min(r.1), x1.max(r.2), y1.max(r.3));
            }
            continue;
        }
        for &(x, y) in rs.iter().flatten() {
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
    }
    let margin = if auto_zoom {
        f64::from(b.w.min(h)) * 0.06
    } else {
        4.0f64
    };
    let k = ((f64::from(b.w) - 2.0 * margin) / (x1 - x0)).min((f64::from(h) - 2.0 * margin) / (y1 - y0));
    if !k.is_finite() || k <= 0.0 {
        return drawn(None);
    }
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    // the areas are drawn on a layer of the map's box, so that zoomed shapes stay inside it
    let Some(mut layer) = cv.layer(0.0, top, b.w, h) else {
        return drawn(None);
    };
    let to_px = |(x, y): (f64, f64)| {
        (
            (f64::from(b.w) / 2.0 + (x - cx) * k) as f32,
            (f64::from(h) / 2.0 - (y - cy) * k) as f32,
        )
    };
    let blank_fill = Rgb::from_value(get(sm, "default_color")).unwrap_or(ctx.track);
    let show_blank = get(sm, "show_blank") != &Value::Bool(false);
    let border = Rgb::from_value(get(sm, "border_color")).unwrap_or(ctx.bg);
    let border_w = fin(get(sm, "border_width")).map_or(1.0, |w| w as f32);
    let groups = [ci, li];
    let mut matched = 0usize;
    for ((shape, rings), row) in shapes.iter().zip(&projected).zip(&shape_rows) {
        let px_rings: Vec<Vec<(f32, f32)>> = rings
            .iter()
            .filter(|r| r.len() >= 3)
            .map(|r| r.iter().map(|&p| to_px(p)).collect())
            .collect();
        if px_rings.is_empty() {
            continue;
        }
        let (fill, alpha, pt) = match row.and_then(|i| rows(ds).get(i).map(|r| (i, r))) {
            Some((i, r)) => {
                matched += 1;
                let c = leg_idx.get(i).and_then(|i| items.get(*i)).map_or(one, |x| x.1);
                let pt = point(r, &groups);
                (c, ctx.ix.alpha(&pt), Some((pt, r)))
            }
            None => (blank_fill, 1.0, None),
        };
        if pt.is_none() && !show_blank {
            continue;
        }
        let Some(path) = rings_path(&px_rings) else {
            continue;
        };
        layer.fill_path(&path, fill, alpha);
        if border_w > 0.0 {
            layer.stroke(&path, border, 1.0, border_w, None);
        }
        if ctx.ix.on() {
            let (action, t) = match &pt {
                Some((pt, r)) => (ctx.ix.select(pt), tip(ds, r, &[], ctx)),
                None => {
                    let key = arr(get(shape, "keys"))
                        .first()
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let name = ci
                        .and_then(|c| cols.get(c))
                        .map_or_else(|| title.clone(), |c| c.name.clone());
                    (hits::HitAction::None, vec![(name, clip(&key, 200))])
                }
            };
            layer.hit(ctx.ix.hit(
                HitShape::Polygon {
                    rings: hit_rings(&px_rings, MAX_HIT_RINGS),
                },
                action,
                t,
            ));
        }
    }
    cv.draw(&layer, 0.0, top, 1.0);
    // the locations that are on no area
    let keys: std::collections::HashSet<String> = shapes
        .iter()
        .take(MAX_SHAPES)
        .flat_map(|s| arr(get(s, "keys")))
        .filter_map(Value::as_str)
        .map(|k| k.trim().to_lowercase())
        .collect();
    let mut lost: Vec<(usize, &String)> = by_key
        .iter()
        .filter(|(k, _)| !keys.contains(*k))
        .map(|(k, i)| (*i, k))
        .collect();
    lost.sort_unstable();
    let doubts = Doubts {
        missed: lost
            .iter()
            .map(|(i, k)| {
                let cell = ci.and_then(|c| rows(ds).get(*i).and_then(|r| r.get(c)));
                let text = cell.and_then(Value::as_str).unwrap_or(k.as_str());
                (clip(text, 200), Miss::NoArea)
            })
            .collect(),
        guessed: Vec::new(),
        all: 0,
    };
    doubts.mark(cv, ctx, Bx { w: b.w, h: top + h });
    let note = if ci.is_some() && !rows(ds).is_empty() && matched == 0 {
        Some("no location matches the custom map's keys (its shapes' id or property values)".into())
    } else if let Some(n) = doubts.note() {
        Some(n)
    } else if get(sm, "simplified") == &Value::Bool(true) {
        Some("the custom map's outlines are thinned to 40,000 points".into())
    } else {
        None
    };
    drawn(note)
}

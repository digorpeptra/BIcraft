//! Map visuals drawn offline (`maps.rs`): bubbles at latitude and longitude, the geocoding
//! placeholder, a shape map's custom areas with their colours, legend, tooltips and clicks, and
//! hostile `shape_map` values.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn snap(visuals: Value, lang: &str) -> Value {
    json!({
        "version": 1,
        "ui": {"strings_language": lang},
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 640, "height": 360, "visuals": visuals}]}
    })
}

fn render(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        text_dump: true,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

fn texts(img: &PageImage) -> Vec<String> {
    img.texts.iter().map(|t| t.text.clone()).collect()
}

fn ok(cols: Value, rows: Value) -> Value {
    json!({"status": "ok", "columns": cols, "rows": rows})
}

fn place_fields() -> Value {
    json!([{"role": "Category", "kind": "column", "table": "Places", "name": "Region"}])
}

fn bubbles(ty: &str) -> Value {
    json!({"name": "m", "type": ty, "x": 0, "y": 0, "width": 640, "height": 360, "title": "Sales",
        "fields": place_fields(),
        "data": ok(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                          {"name": "Lat", "role": "Y", "kind": "aggregation"},
                          {"name": "Lon", "role": "X", "kind": "aggregation"},
                          {"name": "Total", "role": "Size", "kind": "measure"}]),
                   json!([["Paris", 48.85, 2.35, 50], ["Lyon", 45.76, 4.83, 10], ["Lille", 50.63, 3.06, 5]]))})
}

/// A heat map is the hottest where the most points are, in the colours and within the radius set, and its points still
/// answer the pointer; an Azure map keeps its bubbles over it.
#[test]
fn a_map_draws_its_heat_map() {
    let rows = json!([
        ["A", 48.85, 2.35, 1],
        ["B", 48.86, 2.36, 1],
        ["C", 48.84, 2.34, 1],
        ["D", 43.3, 5.4, 1]
    ]);
    let of = |ty: &str, heat: Value| {
        let mut v = bubbles(ty);
        v["data"]["rows"] = rows.clone();
        v["format"] = json!({"map_heat": heat});
        render(&snap(json!([v]), ""))
    };
    let heat = |show: bool| json!({"show": show, "color0": "#0000FF", "color50": "#00FF00", "color100": "#FF0000", "radius": 60});
    for ty in ["map", "azureMap"] {
        let (img, plain) = (of(ty, heat(true)), of(ty, heat(false)));
        let place = |name: &str| {
            let h = img
                .hits
                .iter()
                .find(|h| h.tip.iter().any(|(_, v)| v == name))
                .unwrap();
            match h.shape {
                hits::HitShape::Circle { cx, cy, r } => (cx, cy, r),
                _ => panic!("{h:?}"),
            }
        };
        let at = |img: &PageImage, x: f32, y: f32| {
            let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
            let c = pm
                .pixel((x * img.scale) as u32, (y * img.scale) as u32)
                .unwrap()
                .demultiply();
            (i32::from(c.red()), i32::from(c.green()), i32::from(c.blue()))
        };
        // (beside the bubbles an Azure map has over it)
        let (x, y, r) = place("A");
        let hot = at(&img, x + r + 4.0, y);
        let (x, y, r) = place("D");
        let cold = at(&img, x + r + 4.0, y);
        assert!(hot.0 > hot.2 + 60, "{ty}: red among the three: {hot:?}");
        assert!(
            cold.2 > cold.0 || cold.1 > cold.0,
            "{ty}: not red at the one alone: {cold:?}"
        );
        assert_eq!(
            at(&img, x + 70.0, y),
            at(&plain, x + 70.0, y),
            "{ty}: nothing past the radius"
        );
    }
}

/// Bubbles close to one another are one with their number, and each alone keeps its own.
#[test]
fn an_azure_map_gathers_its_bubbles() {
    let rows = json!([
        ["A", 48.85, 2.35, 1],
        ["B", 48.86, 2.36, 1],
        ["C", 48.84, 2.34, 1],
        ["D", 43.3, 5.4, 1]
    ]);
    let of = |clusters: Value| {
        let mut v = bubbles("azureMap");
        v["data"]["rows"] = rows.clone();
        v["format"] = json!({"map_clusters": clusters});
        render(&snap(json!([v]), ""))
    };
    let circles = |img: &PageImage| {
        let all = img
            .hits
            .iter()
            .filter(|h| matches!(h.shape, hits::HitShape::Circle { .. }));
        all.count()
    };
    let img = of(json!({"show": true}));
    assert_eq!(circles(&img), 2);
    assert!(texts(&img).iter().any(|t| t == "3"), "{:?}", texts(&img));
    let img = of(json!({"show": false}));
    assert_eq!(circles(&img), 4);
}

#[test]
fn bubble_maps_draw_offline_and_select_their_locations() {
    for ty in ["map", "azureMap", "filledMap"] {
        let img = render(&snap(json!([bubbles(ty)]), ""));
        let v = &img.visuals[0];
        assert_eq!(v.status, "drawn", "{ty}");
        assert!(
            v.note.as_deref().is_some_and(|n| n.contains("offline")),
            "{ty}: {:?}",
            v.note
        );
        assert!(texts(&img).iter().any(|t| t == "Made with Natural Earth"), "{ty}");
        // a region: the 1:50m layers name the cities around (Paris's own bubble aside)
        assert!(
            texts(&img).iter().any(|t| t == "Paris" || t == "Brussels"),
            "{ty}: {:?}",
            texts(&img)
        );
        let circles: Vec<&hits::Hit> = img
            .hits
            .iter()
            .filter(|h| matches!(h.shape, hits::HitShape::Circle { .. }))
            .collect();
        assert_eq!(circles.len(), 3, "{ty}");
        // Paris is the biggest bubble, Lille the northernmost (smallest y)
        let paris = circles
            .iter()
            .find(|h| h.tip.iter().any(|(_, v)| v == "Paris"))
            .unwrap();
        let lille = circles
            .iter()
            .find(|h| h.tip.iter().any(|(_, v)| v == "Lille"))
            .unwrap();
        let (_, py, pw, _) = paris.shape.bounds();
        let (_, ly, lw, _) = lille.shape.bounds();
        assert!(pw > lw, "{ty}: size");
        assert!(ly < py, "{ty}: north is up");
        let a = paris.action_for(false).unwrap();
        assert_eq!(a["action"], "select");
        assert_eq!(a["point"], json!([{"c": 0, "v": "Paris"}]));
        assert_eq!(a["ctrl"], false);
    }
}

#[test]
fn place_names_nobody_knows_show_a_placeholder() {
    let v = json!({"name": "m", "type": "map", "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": place_fields(),
        "data": ok(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"}]),
                   json!([["North depot"], ["South depot"]]))});
    let img = render(&snap(json!([v.clone()]), ""));
    assert_eq!(img.visuals[0].status, "placeholder");
    let note = img.visuals[0].note.clone().unwrap_or_default();
    assert!(
        note.contains("2 location(s) not found") && note.contains("North depot, South depot"),
        "{note}"
    );
    assert!(
        texts(&img)
            .iter()
            .any(|t| t.contains("Offline, only countries, regions, towns and postal codes are placed")),
        "{:?}",
        texts(&img)
    );
    let fr = render(&snap(json!([v]), "fr"));
    assert!(
        texts(&fr)
            .iter()
            .any(|t| t.contains("seuls les pays, les régions, les villes et les")),
        "{:?}",
        texts(&fr)
    );
    // nothing bound: the map icon and Desktop's prompt
    let empty = json!({"name": "m", "type": "azureMap", "x": 0, "y": 0, "width": 300, "height": 200});
    assert_eq!(render(&snap(json!([empty]), "")).visuals[0].status, "blank");
}

/// Two squares in longitude and latitude, keyed `west` / `East`.
fn squares() -> Value {
    json!({"source": "custom", "name": "regions.json", "projection": "mercator", "shapes": [
        {"keys": ["west", "West side"], "rings": [[10, 40, 11, 40, 11, 41, 10, 41, 10, 40]]},
        {"keys": ["East"], "rings": [[11, 40, 12, 40, 12, 41, 11, 41, 11, 40]]},
        {"keys": ["Nowhere"], "rings": [[12, 40, 13, 40, 13, 41, 12, 41, 12, 40]]}]})
}

fn shape_visual(sm: Value, data: Value) -> Value {
    json!({"name": "s", "type": "shapeMap", "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": place_fields(), "shape_map": sm, "data": data})
}

fn pixel(img: &PageImage, x: f32, y: f32) -> (u8, u8, u8) {
    let w = img.width as usize;
    let i = (y as usize * w + x as usize) * 4;
    let p = img.rgba.get(i..i + 3).unwrap_or(&[0, 0, 0]);
    (p[0], p[1], p[2])
}

#[test]
fn shape_maps_colour_matched_areas_alike_and_select_them() {
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Value", "kind": "measure"}]),
        json!([["WEST", 10], ["east", 100], ["Elsewhere", 3]]),
    );
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        text_dump: true,
        ..RenderOptions::default()
    };
    let s = snap(json!([shape_visual(squares(), data)]), "");
    let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    assert_eq!(img.visuals[0].status, "drawn", "{:?}", img.visuals[0].note);
    let polys: Vec<&hits::Hit> = img
        .hits
        .iter()
        .filter(|h| matches!(h.shape, hits::HitShape::Polygon { .. }))
        .collect();
    assert_eq!(polys.len(), 3);
    // keys match without case; Color saturation alone does not shade the areas: Desktop
    // 2.159.1231.0 fills every matched area with the one location colour (docs/formats/maps.md)
    let centre = |h: &hits::Hit| {
        let (x, y, w, hh) = h.shape.bounds();
        (x + w / 2.0, y + hh / 2.0)
    };
    let (wx, wy) = centre(polys[0]);
    let (ex, ey) = centre(polys[1]);
    let (nx, ny) = centre(polys[2]);
    assert!(wx < ex && (wy - ey).abs() < 1.0, "side by side");
    assert_eq!(pixel(&img, ex, ey), pixel(&img, wx, wy), "one colour");
    assert_ne!(pixel(&img, ex, ey), pixel(&img, nx, ny), "matched and unmatched");
    let a = hits::hit_at(&img.hits, wx, wy)
        .and_then(|h| h.action_for(true))
        .unwrap();
    assert_eq!(a["point"], json!([{"c": 0, "v": "WEST"}]));
    assert_eq!(a["ctrl"], true);
    let tip = &hits::hit_at(&img.hits, ex, ey).unwrap().tip;
    assert_eq!(
        tip,
        &vec![
            ("Region".to_string(), "east".to_string()),
            ("Total".to_string(), "100".to_string())
        ]
    );
    // an area without data: its key as the tooltip, no click action
    let none = hits::hit_at(&img.hits, nx, ny).unwrap();
    assert_eq!(none.action, hits::HitAction::None);
    assert_eq!(none.tip, vec![("Region".to_string(), "Nowhere".to_string())]);
    // no gradient legend
    let t = texts(&img);
    assert!(!t.iter().any(|x| x == "3" || x == "100"), "{t:?}");
}

#[test]
fn shape_maps_colour_by_legend_and_dim_unselected_areas() {
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Value", "kind": "measure"}]),
        json!([["west", "A", 10], ["East", "B", 100]]),
    );
    let mut v = shape_visual(squares(), data);
    v["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "west"}]]}});
    let img = render(&snap(json!([v]), ""));
    assert_eq!(img.visuals[0].status, "drawn");
    let t = texts(&img);
    assert!(
        t.iter().any(|x| x == "Kind") && t.iter().any(|x| x == "A") && t.iter().any(|x| x == "B"),
        "{t:?}"
    );
}

#[test]
fn shape_maps_without_custom_maps_say_why() {
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Value", "kind": "measure"}]),
        json!([["west", 10]]),
    );
    for (sm, want, want_fr) in [
        (
            json!({"source": "builtin", "projection": "mercator"}),
            "Choose World countries (Natural Earth)",
            "Pays du monde (Natural Earth)",
        ),
        (
            json!({"source": "url"}),
            "not fetched offline",
            "pas récupérées hors ligne",
        ),
        (
            json!({"source": "custom", "error": "the map is not valid JSON"}),
            "cannot be read",
            "illisible",
        ),
    ] {
        let img = render(&snap(json!([shape_visual(sm.clone(), data.clone())]), ""));
        assert_eq!(img.visuals[0].status, "placeholder");
        assert!(texts(&img).iter().any(|x| x.contains(want)), "{:?}", texts(&img));
        let fr = render(&snap(json!([shape_visual(sm, data.clone())]), "fr"));
        assert!(texts(&fr).iter().any(|x| x.contains(want_fr)), "{:?}", texts(&fr));
    }
}

#[test]
fn hostile_map_values_never_crash() {
    let bad_maps = [
        json!({"source": "custom", "shapes": "x"}),
        json!({"source": "custom", "shapes": [{"keys": 5, "rings": [[1e308, -1e308, 1e308, 1e308, 0, 0]]}]}),
        json!({"source": "custom", "shapes": [{"rings": [[0, 0, 0, 0, 0, 0]]}]}),
        json!({"source": "custom", "projection": "orthographic", "shapes": [{"rings": [[179, 89, -179, -89, 0, 0, 90, 0]]}]}),
        json!({"source": "custom", "projection": "albersUsa", "shapes": [{"rings": [["a", null, 1]]}]}),
        json!({"source": "custom", "shapes": [{"keys": ["k"], "rings": [[5e6, 5e6, 5e6, 5e7, 6e6, 5e6]]}]}),
        json!(null),
    ];
    for sm in bad_maps {
        let img = render(&snap(
            json!([shape_visual(
                sm,
                ok(
                    json!([{"name": "R", "role": "Category"}]),
                    json!([[null], [1], ["k"]])
                )
            )]),
            "",
        ));
        assert_eq!(img.visuals.len(), 1);
    }
    for rows in [
        json!([["a", 1e308, 1e308, -1]]),
        json!([["a", 91, 181, null], ["b", "x", 0, 5]]),
        json!([["a", 0, 0, 0], ["a", 0, 0, 0]]),
    ] {
        let mut v = bubbles("map");
        v["data"]["rows"] = rows;
        assert_eq!(render(&snap(json!([v]), "")).visuals.len(), 1);
    }
}

fn circle_of(img: &PageImage, place: &str) -> Option<(f32, f32)> {
    img.hits.iter().find_map(|h| match h.shape {
        hits::HitShape::Circle { cx, cy, .. } if h.tip.iter().any(|(_, v)| v == place) => Some((cx, cy)),
        _ => None,
    })
}

fn merc(lon: f64, lat: f64) -> (f64, f64) {
    let p = lat.to_radians();
    (
        lon.to_radians(),
        (std::f64::consts::FRAC_PI_4 + p / 2.0).tan().ln(),
    )
}

/// The page pixel of a longitude and latitude, from two bubbles drawn at known places.
fn locator(a: ((f64, f64), (f32, f32)), b: ((f64, f64), (f32, f32))) -> impl Fn(f64, f64) -> (f32, f32) {
    let (ma, mb) = (merc(a.0.0, a.0.1), merc(b.0.0, b.0.1));
    let k = f64::from(b.1.0 - a.1.0) / (mb.0 - ma.0);
    move |lon, lat| {
        let m = merc(lon, lat);
        (
            (f64::from(a.1.0) + (m.0 - ma.0) * k) as f32,
            (f64::from(a.1.1) - (m.1 - ma.1) * k) as f32,
        )
    }
}

fn raw_render(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        text_dump: true,
        ..RenderOptions::default()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

#[test]
fn bubble_maps_draw_country_outlines_under_the_bubbles() {
    let img = raw_render(&snap(json!([bubbles("map")]), ""));
    let at = locator(
        ((2.35, 48.85), circle_of(&img, "Paris").unwrap()),
        ((4.83, 45.76), circle_of(&img, "Lyon").unwrap()),
    );
    // inland France (Bourges) is land, the Bay of Biscay is sea
    let (lx, ly) = at(2.4, 47.1);
    let land = pixel(&img, lx, ly);
    let (sx, sy) = at(-3.5, 45.5);
    let sea = pixel(&img, sx, sy);
    assert_ne!(land, sea, "land {land:?}, sea {sea:?}");
    assert!(
        sea.2 > sea.0,
        "the sea is tinted with the first (blue) data colour: {sea:?}"
    );
    assert!(
        land.0 > 230 && land.1 > 230 && land.2 > 230,
        "light land: {land:?}"
    );
    // a region takes the 1:50m layers: Lake Geneva (absent at 1:110m) is drawn as water
    let (gx, gy) = at(6.55, 46.42);
    let around =
        [(-3.0, 0.0), (3.0, 0.0), (0.0, -2.0), (0.0, 0.0)].map(|(dx, dy)| pixel(&img, gx + dx, gy + dy));
    assert!(around.contains(&sea), "Lake Geneva: {around:?}, sea {sea:?}");
}

#[test]
fn city_names_are_placed_offline() {
    let v = json!({"name": "m", "type": "map", "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": place_fields(),
        "data": ok(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                          {"name": "Total", "role": "Size", "kind": "measure"}]),
                   json!([["Paris", 50], ["Lyon", 10], ["Marseille, France", 20], ["South depot", 5]]))});
    let img = render(&snap(json!([v]), ""));
    let m = &img.visuals[0];
    assert_eq!(m.status, "drawn");
    let note = m.note.as_deref().unwrap_or("");
    assert!(
        note.contains("countries, regions and cities") && note.contains("1 location(s)"),
        "{note}"
    );
    let (p, l, s) = (
        circle_of(&img, "Paris").unwrap(),
        circle_of(&img, "Lyon").unwrap(),
        circle_of(&img, "Marseille, France").unwrap(),
    );
    assert!(p.1 < l.1 && l.1 < s.1, "north is up: {p:?} {l:?} {s:?}");
    assert!(circle_of(&img, "South depot").is_none());
}

fn countries_visual(ty: &str, rows: Value) -> Value {
    json!({"name": "m", "type": ty, "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": place_fields(),
        "data": ok(json!([{"name": "Country", "role": "Category", "kind": "column", "data_type": "string"},
                          {"name": "Total", "role": "Size", "kind": "measure"}]), rows)})
}

#[test]
fn country_names_and_iso_codes_are_placed_offline() {
    let img = raw_render(&snap(
        json!([countries_visual(
            "map",
            json!([["France", 50], ["DEU", 30], ["it", 20], ["Lemuria", 5]])
        )]),
        "",
    ));
    let v = &img.visuals[0];
    assert_eq!(v.status, "drawn", "{:?}", v.note);
    let note = v.note.clone().unwrap_or_default();
    assert!(
        note.contains("countries") && note.contains("1 location(s)"),
        "{note}"
    );
    let (fx, fy) = circle_of(&img, "France").unwrap();
    let (gx, gy) = circle_of(&img, "DEU").unwrap();
    let (ix, iy) = circle_of(&img, "it").unwrap();
    assert!(circle_of(&img, "Lemuria").is_none());
    assert!(gx > fx && gy < fy, "Germany is north-east of France");
    assert!(iy > gy && ix > fx, "Italy is south-east of Germany");
    // French names too
    let fr = raw_render(&snap(
        json!([countries_visual(
            "azureMap",
            json!([["Allemagne", 1], ["Espagne", 2]])
        )]),
        "",
    ));
    assert!(circle_of(&fr, "Allemagne").is_some() && circle_of(&fr, "Espagne").is_some());
}

#[test]
fn filled_maps_fill_the_countries_their_locations_name() {
    let img = raw_render(&snap(
        json!([countries_visual(
            "filledMap",
            json!([["France", 50], ["Germany", 30]])
        )]),
        "",
    ));
    let v = &img.visuals[0];
    assert_eq!(v.status, "drawn");
    assert!(v.note.as_deref().unwrap_or("").contains("filled"), "{:?}", v.note);
    let polys: Vec<&hits::Hit> = img
        .hits
        .iter()
        .filter(|h| matches!(h.shape, hits::HitShape::Polygon { .. }))
        .collect();
    assert_eq!(polys.len(), 2, "one area per country");
    assert!(
        img.hits
            .iter()
            .all(|h| !matches!(h.shape, hits::HitShape::Circle { .. }))
    );
    let france = polys
        .iter()
        .find(|h| h.tip.iter().any(|(_, v)| v == "France"))
        .unwrap();
    assert_eq!(
        france.action_for(false).unwrap()["point"],
        json!([{"c": 0, "v": "France"}])
    );
    // France (Bourges) takes the first data colour; Spain (Madrid), without data, the land's
    // the pixel of a place, from the bounds of France's European polygons and of its area
    let fr = &crate::geo::countries()[crate::geo::find("FR").unwrap()];
    let (mut a0, mut b0, mut a1, mut b1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for b in fr.bounds.iter().filter(|b| b.0 > -10.0) {
        (a0, b0, a1, b1) = (a0.min(b.0), b0.min(b.1), a1.max(b.2), b1.max(b.3));
    }
    let (m0, m1) = (merc(a0, b0), merc(a1, b1));
    let (x, y, w, h) = france.shape.bounds();
    let at = |lon: f64, lat: f64| {
        let m = merc(lon, lat);
        (
            x + ((m.0 - m0.0) / (m1.0 - m0.0)) as f32 * w,
            y + ((m1.1 - m.1) / (m1.1 - m0.1)) as f32 * h,
        )
    };
    let (bx, by) = at(2.4, 47.1);
    let p = pixel(&img, bx, by);
    assert!(p.2 > p.0 + 40, "France filled with the data colour: {p:?}");
    let (sx, sy) = at(8.2, 46.8);
    let swiss = pixel(&img, sx, sy);
    assert!(
        swiss.0 > 200 && swiss.1 > 200,
        "Switzerland keeps the land colour: {swiss:?}"
    );
}

#[test]
fn shape_maps_auto_zoom_on_the_areas_with_data() {
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"}]),
        json!([["East"]]),
    );
    let width = |sm: Value| {
        let mut v = shape_visual(sm, data.clone());
        v["width"] = json!(200); // the width limits the scale
        let img = render(&snap(json!([v]), ""));
        img.hits
            .iter()
            .find(|h| h.tip.iter().any(|(_, v)| v == "East"))
            .map(|h| h.shape.bounds().3) // the height: the island is level with the square
            .unwrap()
    };
    let whole = width(squares());
    let mut zoomed = squares();
    zoomed["auto_zoom"] = json!(true);
    // a far, small island of East (French Guiana to mainland France) does not widen the view
    zoomed["shapes"][1]["rings"]
        .as_array_mut()
        .unwrap()
        .push(json!([60, 40, 60.2, 40, 60.2, 40.2, 60, 40]));
    let z = width(zoomed);
    assert!(z > whole * 1.5, "auto zoom: {z} against {whole}");
}

/// R11: a filled map's countries take the fill their conditional formatting gives them
/// (`dataPoint.fill` gradient or rules, evaluated into `data.cell_styles`).
#[test]
fn filled_maps_take_the_conditional_fill() {
    // strong reds (the fill over the land at 90 %)
    let count = |img: &PageImage| {
        img.rgba
            .chunks(4)
            .filter(|p| p[0] > 170 && p[1] < 90 && p[2] < 90)
            .count()
    };
    let mut v = countries_visual("filledMap", json!([["France", 50], ["Germany", 30]]));
    let plain = raw_render(&snap(json!([v.clone()]), ""));
    v["data"]["cell_styles"] = json!([{"r": 0, "c": 1, "fill": "#D01010"}]);
    let set = raw_render(&snap(json!([v]), ""));
    assert_eq!(count(&plain), 0);
    assert!(count(&set) > 100, "{}", count(&set));
}

/// A map over `rows` of the columns `(name, role, data category)` of one table.
fn placed(ty: &str, lang: &str, cols: &[(&str, &str, &str)], rows: Value) -> PageImage {
    let field = |(name, role, _): &(&str, &str, &str)| json!({"role": role, "kind": "column", "table": "Places", "name": name, "data_type": "string"});
    let v = json!({"name": "m", "type": ty, "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": cols.iter().map(field).collect::<Vec<_>>(),
        "data": ok(cols.iter().map(field).collect(), rows)});
    let mut s = snap(json!([v]), lang);
    s["model"]["tables"] = json!([{"name": "Places", "columns": cols.iter()
        .map(|(name, _, category)| json!({"name": name, "data_type": "string", "data_category": category}))
        .collect::<Vec<_>>()}]);
    raw_render(&s)
}

fn areas(img: &PageImage) -> Vec<&hits::Hit> {
    let poly = |h: &&hits::Hit| matches!(h.shape, hits::HitShape::Polygon { .. });
    img.hits.iter().filter(poly).collect()
}

/// The tooltip of the counts of places not found or to check.
fn doubts(img: &PageImage) -> Vec<(String, String)> {
    let mark = |h: &&hits::Hit| !h.tip.is_empty() && matches!(h.shape, hits::HitShape::Rect { .. });
    img.hits
        .iter()
        .find(mark)
        .map(|h| h.tip.clone())
        .unwrap_or_default()
}

#[test]
fn a_filled_map_fills_the_regions_its_locations_name() {
    let rows = json!([["Bretagne"], ["Normandie"], ["Occitanie"], ["Corse"]]);
    let img = placed(
        "filledMap",
        "",
        &[("Region", "Category", "StateOrProvince")],
        rows,
    );
    assert_eq!(img.visuals[0].status, "drawn");
    let found = areas(&img);
    assert_eq!(found.len(), 4, "{:?}", img.visuals[0].note);
    let at = |name: &str| {
        let h = found
            .iter()
            .find(|h| h.tip.iter().any(|(_, v)| v == name))
            .unwrap();
        let (x, y, w, h) = h.shape.bounds();
        (x + w / 2.0, y + h / 2.0)
    };
    let (bre, occ) = (at("Bretagne"), at("Occitanie"));
    assert!(
        bre.0 < occ.0 && bre.1 < occ.1,
        "Brittany is north-west of Occitanie"
    );
    // Rennes' land takes the data colour, that of Lyon (no row) does not
    let fill = pixel(&img, bre.0 + 8.0, bre.1);
    let lyon = pixel(&img, (occ.0 + at("Corse").0) / 2.0, (occ.1 + bre.1) / 2.0);
    assert_ne!(fill, lyon);
    assert!(doubts(&img).is_empty());
}

#[test]
fn the_data_category_and_the_columns_beside_settle_a_homonym() {
    let georgia = |category: &str| {
        let img = placed(
            "map",
            "",
            &[("Place", "Category", category)],
            json!([["Georgia"], ["Florida"]]),
        );
        (
            circle_of(&img, "Georgia"),
            circle_of(&img, "Florida"),
            doubts(&img),
        )
    };
    let (g, f, _) = georgia("StateOrProvince");
    assert!(
        (g.unwrap().0 - f.unwrap().0).abs() < 200.0,
        "Georgia is next to Florida"
    );
    let (g, f, missed) = georgia("Country");
    assert!(g.is_some() && f.is_none());
    assert_eq!(missed, [("Florida".to_string(), "not found".to_string())]);

    // a hierarchy's upper levels, a legend of countries
    for beside in ["Category", "Series"] {
        let cols = [("Country", beside, "Country"), ("City", "Category", "City")];
        let rows = json!([["Spain", "Córdoba"], ["Argentina", "Córdoba"], ["Japan", "Paris"]]);
        let img = placed("map", "fr", &cols, rows);
        let spots: Vec<f32> = img
            .hits
            .iter()
            .filter(|h| matches!(h.shape, hits::HitShape::Circle { .. }))
            .map(|h| h.shape.bounds().0)
            .collect();
        assert_eq!(spots.len(), 2, "{beside}: no Paris is known in Japan");
        assert!((spots[0] - spots[1]).abs() > 50.0, "{beside}: {spots:?}");
        assert_eq!(
            doubts(&img),
            [("Paris".to_string(), "introuvable".to_string())],
            "{beside}"
        );
    }
}

#[test]
fn the_member_drilled_into_says_where_the_locations_are() {
    let fields = json!([{"role": "Category", "kind": "column", "table": "Places", "name": "Region"}]);
    let mut v = json!({"name": "m", "type": "map", "x": 0, "y": 0, "width": 640, "height": 360, "fields": fields,
        "data": ok(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"}]),
                   json!([["Punjab"]]))});
    let lost = raw_render(&snap(json!([v]), ""));
    assert_eq!(doubts(&lost)[0].1, "several places: add the country");
    v["drill"] = json!({"path": [{"level": 0, "value": "India"}]});
    let img = raw_render(&snap(json!([v]), ""));
    assert!(circle_of(&img, "Punjab").is_some() && doubts(&img).is_empty());
}

#[test]
fn the_places_not_found_are_counted_and_listed() {
    let mut rows: Vec<Value> = (0..14).map(|i| json!([format!("Depot {i}")])).collect();
    rows.extend([
        json!(["Lyon"]),
        json!(["Portland"]),
        json!(["Depot 1"]),
        json!([null]),
    ]);
    let img = placed("map", "", &[("Place", "Category", "")], json!(rows));
    assert!(
        texts(&img).iter().any(|t| t == "14 places not found, 1 to check"),
        "{:?}",
        texts(&img)
    );
    let tip = doubts(&img);
    assert!(tip.contains(&("\u{2026}".into(), "and 4 more".into())), "{tip:?}");
    assert!(
        tip.iter().any(|(t, p)| t == "Portland" && p.contains("Oregon")),
        "{tip:?}"
    );
    let note = img.visuals[0].note.clone().unwrap_or_default();
    assert!(
        note.contains("14 location(s) not found") && note.contains("Depot 0, Depot 1"),
        "{note}"
    );
    // postal codes are never matched with a name or a code, and an address is not placed
    let img = placed(
        "map",
        "",
        &[("Code", "Category", "PostalCode")],
        json!([["Lyon"], ["CA"]]),
    );
    assert_eq!(img.visuals[0].status, "placeholder");
    assert!(doubts(&img).iter().all(|(_, why)| why == "not found"));
    let img = placed(
        "map",
        "",
        &[("At", "Category", "Address")],
        json!([["1 rue de la Paix"], ["75001"]]),
    );
    assert_eq!(img.visuals[0].status, "placeholder");
    assert!(
        doubts(&img)
            .iter()
            .all(|(_, why)| why == "needs an online map service")
    );
}

#[test]
fn latitude_and_longitude_categories_place_the_points() {
    let cols = [
        ("Site", "Category", ""),
        ("Lat", "Tooltips", "Latitude"),
        ("Lon", "Tooltips", "Longitude"),
    ];
    let img = placed(
        "map",
        "",
        &cols,
        json!([["North depot", 48.0, 2.0], ["Hillside", 44.0, 4.0]]),
    );
    assert!(circle_of(&img, "North depot").unwrap().1 < circle_of(&img, "Hillside").unwrap().1);
}

/// A country without an outline at 1:110m is filled and clickable in a view of the world.
#[test]
fn small_countries_are_filled_too() {
    let rows = json!([["Singapore"], ["Canada"], ["Australia"]]);
    let img = placed("filledMap", "", &[("Country", "Category", "Country")], rows);
    assert_eq!(areas(&img).len(), 3);
}

#[test]
fn a_shape_map_counts_the_locations_on_no_area() {
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"}]),
        json!([["WEST"], ["South Side"], ["Overseas"]]),
    );
    let img = render(&snap(json!([shape_visual(squares(), data)]), ""));
    let why = "on no area of the map".to_string();
    assert_eq!(
        doubts(&img),
        [
            ("South Side".to_string(), why.clone()),
            ("Overseas".to_string(), why)
        ]
    );
    assert!(texts(&img).iter().any(|t| t == "2 places not found"));
}

/// Albers USA: Alaska and Hawaii are drawn in insets under the south-west, not at their place.
#[test]
fn albers_usa_draws_alaska_and_hawaii_in_insets() {
    let square = |key: &str, lon: f64, lat: f64| json!({"keys": [key], "rings": [[lon, lat, lon + 2.0, lat, lon + 2.0, lat + 2.0, lon, lat + 2.0]]});
    let sm = json!({"source": "custom", "name": "us", "projection": "albersUsa", "shapes": [
        square("Washington", -122.0, 46.0), square("Florida", -82.0, 27.0), square("Maine", -70.0, 45.0),
        square("Arizona", -112.0, 32.0), square("Alaska", -151.0, 64.0), square("Hawaii", -157.0, 20.0),
        square("Attu", 172.0, 52.0)]});
    let data = ok(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"}]),
        json!([
            ["Washington"],
            ["Florida"],
            ["Maine"],
            ["Arizona"],
            ["Alaska"],
            ["Hawaii"],
            ["Attu"]
        ]),
    );
    let img = render(&snap(json!([shape_visual(sm, data)]), ""));
    let at = |name: &str| {
        let h = areas(&img)
            .into_iter()
            .find(|h| h.tip.iter().any(|(_, v)| v == name))
            .unwrap();
        h.shape.bounds()
    };
    let (wa, fl, az, ak, hi, attu) = (
        at("Washington"),
        at("Florida"),
        at("Arizona"),
        at("Alaska"),
        at("Hawaii"),
        at("Attu"),
    );
    assert!(ak.1 > az.1 && hi.1 > az.1, "below Arizona: {ak:?} {hi:?} {az:?}");
    assert!(ak.0 < hi.0 && hi.0 < fl.0 && attu.0 < ak.0);
    assert!(ak.3 < wa.3, "Alaska is drawn smaller");
}

/// A hierarchy's level keeps its column's data category under its own name.
#[test]
fn a_renamed_hierarchy_level_keeps_its_data_category() {
    let v = json!({"name": "m", "type": "map", "x": 0, "y": 0, "width": 640, "height": 360,
        "fields": [{"role": "Category", "kind": "hierarchy_level", "table": "Places", "hierarchy": "Geo", "name": "State"}],
        "data": ok(json!([{"name": "State", "role": "Category", "kind": "column", "data_type": "string"}]),
                   json!([["Georgia"]]))});
    let mut s = snap(json!([v]), "");
    s["model"]["tables"] = json!([{"name": "Places",
        "columns": [{"name": "St", "data_type": "string", "data_category": "StateOrProvince"}],
        "hierarchy_levels": [{"name": "Geo", "levels": [{"name": "State", "column": "St"}]}]}]);
    let img = raw_render(&s);
    // the state is sure; a lone Georgia without a category would be the country, to check
    assert!(
        circle_of(&img, "Georgia").is_some() && doubts(&img).is_empty(),
        "{:?}",
        doubts(&img)
    );
}

#[test]
fn a_filled_map_fills_the_continents_its_locations_name() {
    let img = placed(
        "filledMap",
        "",
        &[("Place", "Category", "")],
        json!([["Afrique"], ["South America"], ["Nairobi"], ["Lima"], ["Lemuria"]]),
    );
    let of = |name: &str| *areas(&img).iter().find(|h| h.tip[0].1 == name).unwrap();
    let (africa, america) = (of("Afrique"), of("South America"));
    // the pixel of a place, from the bubbles of two cities
    let at = locator(
        (merc_of("Lima"), circle_of(&img, "Lima").unwrap()),
        (merc_of("Nairobi"), circle_of(&img, "Nairobi").unwrap()),
    );
    let on = |h: &hits::Hit, (lon, lat): (f64, f64)| {
        let (x, y) = at(lon, lat);
        h.shape.contains(x, y)
    };
    let (chad, brazil, guiana, france) = ((18.6, 15.3), (-52.0, -10.0), (-53.0, 4.0), (2.4, 47.1));
    assert!(on(africa, chad) && !on(africa, brazil));
    // French Guiana is of South America, though its country is not
    assert!(on(america, brazil) && on(america, guiana));
    // the web page gets every ring of it, and draws them as one area
    let sent = america.to_json().unwrap()["shape"].clone();
    let rings = sent["rings"].as_array().map_or(0, Vec::len);
    assert!(sent["poly"].is_array() && rings > 5, "{rings} other rings");
    let color = |(lon, lat): (f64, f64)| {
        let (x, y) = at(lon, lat);
        pixel(&img, x, y)
    };
    assert_eq!(color(guiana), color(brazil));
    assert_eq!(color(chad), color(brazil), "one colour without a legend");
    assert_ne!(color(france), color(brazil));
    assert_eq!(doubts(&img), [("Lemuria".to_string(), "not found".to_string())]);
}

fn merc_of(city: &str) -> (f64, f64) {
    let c = &crate::towns::towns().cities[crate::towns::cities_named(city)[0]];
    (c.lon, c.lat)
}

/// G1227: a map's notes and a shape map's message are in the snapshot's language.
#[test]
fn a_maps_notes_speak_the_languages_of_the_snapshot() {
    let cols = [("City", "Category", "City")];
    let english = [
        "place not found",
        "places not found",
        "not found",
        "Made with",
        "Offline, only",
        "Shape map",
        "Choose",
    ];
    for lang in ["fr", "de", "es", "it", "nl", "pt", "ja", "zh"] {
        let mut said = Vec::new();
        for rows in [json!([["Paris"], ["Lemuria"]]), json!([["Lemuria"], ["Utopia"]])] {
            let img = placed("map", lang, &cols, rows);
            said.extend(doubts(&img).into_iter().map(|d| d.1));
            said.extend(img.texts.iter().map(|t| t.text.clone()));
        }
        let shapes = shape_visual(json!({"source": "builtin"}), json!({}));
        let img = render(&snap(json!([shapes]), lang));
        said.extend(img.texts.iter().map(|t| t.text.clone()));
        assert!(said.len() > 6, "{lang}: {said:?}");
        for e in english {
            assert!(!said.iter().any(|t| t.contains(e)), "{lang}: {e} in {said:?}");
        }
    }
}

/// What GeoNames adds to Natural Earth: small towns, postal codes, its name on the map.
#[test]
fn small_towns_and_postal_codes_are_placed_and_their_source_is_named() {
    let credit = |img: &PageImage| {
        texts(img)
            .iter()
            .any(|t| t == "Made with Natural Earth, GeoNames")
    };
    let of = |category: &str, rows: Value| placed("map", "", &[("Place", "Category", category)], rows);
    let img = of("", json!([["Vannes"], ["Lyon"], ["Gap"]]));
    let (v, l, g) = ["Vannes", "Lyon", "Gap"]
        .map(|n| circle_of(&img, n).unwrap())
        .into();
    assert!(v.0 < l.0 && l.0 < g.0, "west to east: {v:?} {l:?} {g:?}");
    assert!(doubts(&img).is_empty() && credit(&img));
    assert!(!credit(&of("", json!([["Paris"], ["Madrid"]]))));
    // a town of elsewhere beside them is placed, and said to be checked
    let img = of("", json!([["Vannes"], ["Lyon"], ["Nice"], ["Hillside"]]));
    assert_eq!(doubts(&img).len(), 1, "{:?}", doubts(&img));
    assert_eq!(doubts(&img)[0].0, "Hillside");
    let codes = json!([["56000"], ["69001"], ["05000"]]);
    for category in ["PostalCode", ""] {
        let img = of(category, codes.clone());
        let (v2, l2, g2) = ["56000", "69001", "05000"]
            .map(|n| circle_of(&img, n).unwrap())
            .into();
        assert!(v2.0 < l2.0 && l2.0 < g2.0, "{category}: {v2:?} {l2:?} {g2:?}");
        assert!(credit(&img));
    }
}

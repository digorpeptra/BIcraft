//! BIcraft Map (docs/formats/chart-pack.md "Map"): the renderer's drawing against the packaged
//! TypeScript's in every style, light and dark, wide and narrow, and over the same names of places;
//! the marks against `map_golden.json` (`BICRAFT_BLESS=1` rewrites it); the package, which asks for
//! no web access; its moves and its selection under Node; and a map saved and opened again.

use std::collections::BTreeSet;

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{capabilities, find, layout_script, package_bytes};
use bicraft_render::chart_pack::{self, map_data::packed};
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node, package_json, same};
use crate::tempdir::TempDir;

/// The input's names of the columns that are `bound`.
fn names(bound: &[usize]) -> Value {
    let all = ["Place", "Lat", "Lon", "To", "Kind", "Sales"];
    all.iter()
        .enumerate()
        .map(|(i, n)| if bound.contains(&i) { *n } else { "" })
        .collect()
}

fn places(l: &[&str]) -> Value {
    l.iter()
        .enumerate()
        .map(|(i, p)| json!([p, null, null, null, null, (i * 37) % 61 * 1000 + 700]))
        .collect()
}

/// `n` points around six towns, none at the same place.
fn points(n: usize) -> Value {
    let hubs = [
        (48.86, 2.35),
        (45.76, 4.84),
        (43.3, 5.4),
        (50.6, 3.1),
        (40.7, -74.0),
        (-33.9, 151.2),
    ];
    (0..n)
        .map(|i| {
            let (lat, lon) = hubs[i % hubs.len()];
            let (a, b) = (
                (i * 7919 % 1000) as f64 / 400.0 - 1.25,
                (i * 104_729 % 1000) as f64 / 300.0 - 1.6,
            );
            json!([null, lat + a * a.abs(), lon + b * b.abs(), null, null, i % 50 + 1])
        })
        .collect()
}

const WORLD: &[&str] = &[
    "USA",
    "Canada",
    "Brazil",
    "France",
    "DE",
    "India",
    "中国",
    "Japan",
    "Australia",
    "South Africa",
    "Nigeria",
    "Egypt",
    "Russia",
    "Mexico",
    "Argentina",
    "Indonesia",
    "Turkey",
    "Kenya",
    "Spain",
    "Singapore",
    "Fiji",
    "Lesotho",
    "Atlantis",
    "Utopia",
];
const STATES: &[&str] = &[
    "California",
    "Texas",
    "FL",
    "New York",
    "Ohio",
    "Colorado",
    "Nevada",
    "US-UT",
];
const REGIONS: &[&str] = &[
    "Bretagne",
    "Normandie",
    "Occitanie",
    "Corse",
    "Grand Est",
    "Paris",
];

fn case(name: &str, rows: Value, bound: &[usize], options: Value) -> (String, Value, f64, f64) {
    let input = json!({"rows": rows, "names": names(bound), "formats": ["", "", "", "", "", "#,0"],
        "meanings": ["", "", "", "", "", ""], "options": options, "lang": "en", "locale": "en-US",
        "theme": {"colors": []}});
    (name.to_string(), input, 720.0, 440.0)
}

/// Every case: its name, its input and its size.
fn cases() -> Vec<(String, Value, f64, f64)> {
    let flows = |from: &str, to: &[&str]| -> Value {
        to.iter()
            .enumerate()
            .map(|(i, t)| {
                json!([
                    from,
                    null,
                    null,
                    t,
                    if i % 2 == 0 { "Air" } else { "Sea" },
                    900 / (i + 1)
                ])
            })
            .collect()
    };
    let grouped: Value = ["Paris", "Lyon", "Lille", "Nice", "Nantes", "Rennes"]
        .iter()
        .enumerate()
        .map(|(i, p)| json!([p, null, null, null, format!("Kind {}", i % 3), 100 * (i + 1)]))
        .collect();
    let mut l = vec![
        case("light", places(WORLD), &[0, 5], json!({})),
        case("light_legend", grouped.clone(), &[0, 4, 5], json!({})),
        case(
            "light_left",
            grouped.clone(),
            &[0, 4, 5],
            json!({"legendPosition": "Left", "bubbleSize": 160}),
        ),
        case(
            "light_no_value",
            places(REGIONS),
            &[0],
            json!({"seaColor": "#DDE8F0", "landColor": "#FFFFFF"}),
        ),
        case(
            "flows",
            flows("Paris", &["New York", "Tokyo", "Dakar", "São Paulo", "Nowhere"]),
            &[0, 3, 5],
            json!({"mapStyle": "flows"}),
        ),
        case(
            "flows_pacific",
            flows("Tokyo", &["Los Angeles", "Vancouver", "Sydney", "Honolulu"]),
            &[0, 3, 4, 5],
            json!({"mapStyle": "flows"}),
        ),
        case(
            "flows_no_destination",
            places(WORLD),
            &[0, 5],
            json!({"mapStyle": "flows"}),
        ),
        case("areas", places(WORLD), &[0, 5], json!({"mapStyle": "areas"})),
        case(
            "areas_states",
            places(STATES),
            &[0, 5],
            json!({"mapStyle": "areas", "legendPosition": "Bottom"}),
        ),
        case(
            "areas_regions",
            places(REGIONS),
            &[0, 5],
            json!({"mapStyle": "areas", "markColor": "#0E9F84"}),
        ),
        case(
            "areas_continents",
            places(&["Europe", "Africa", "South America"]),
            &[0, 5],
            json!({"mapStyle": "areas"}),
        ),
        case(
            "density",
            points(3000),
            &[1, 2, 5],
            json!({"mapStyle": "density"}),
        ),
        case(
            "density_count",
            points(400),
            &[1, 2, 5],
            json!({"mapStyle": "density", "densityBy": "count", "hexSize": 20}),
        ),
        case(
            "all_negative",
            json!([["Dakar", null, null, null, null, -3]]),
            &[0, 5],
            json!({}),
        ),
        case("one", places(&["Dakar"]), &[0, 5], json!({})),
        case(
            "none_found",
            places(&["Atlantis", "Utopia", "Freedonia", "Ruritania", "Narnia"]),
            &[0, 5],
            json!({}),
        ),
        case(
            "bad_positions",
            json!([
                [null, 95, 10, null, null, 1],
                [null, 45, 10, null, null, -3],
                [null, null, 1, null, null, 2]
            ]),
            &[1, 2, 5],
            json!({}),
        ),
    ];
    let mut more = Vec::new();
    for (name, input, _, _) in &l {
        let mut dark = input.clone();
        dark["theme"]["background"] = json!("#1B1A19");
        dark["options"]["stylePreset"] = json!("bold");
        more.push((format!("{name}_dark"), dark, 720.0, 440.0));
        let mut small = input.clone();
        small["lang"] = json!("fr");
        more.push((format!("{name}_360"), small, 360.0, 300.0));
    }
    // moved by the reader, turned, highlighted by another visual, named by a data category
    let (_, areas, ..) = case("", places(WORLD), &[0, 5], json!({"mapStyle": "areas"}));
    for (name, view) in [
        ("near", [5_200_000, 3_500_000, 6000]),
        ("antimeridian", [9_950_000, 3_000_000, 1500]),
        ("pole", [100, 1, 900]),
    ] {
        let mut v = areas.clone();
        v["view"] = json!(view);
        more.push((format!("view_{name}"), v, 720.0, 440.0));
    }
    let (_, mut rtl, ..) = case(
        "",
        grouped,
        &[0, 4, 5],
        json!({"legendPosition": "Left", "styleDirection": "rtl"}),
    );
    rtl["highlights"] = json!([1, null, 2, null, null, null]);
    more.push(("turned".into(), rtl, 720.0, 440.0));
    let (_, mut georgia, ..) = case("", places(&["Georgia", "75", "Ohio"]), &[0, 5], json!({}));
    georgia["meanings"][0] = json!("StateOrProvince");
    more.push(("states".into(), georgia, 720.0, 440.0));
    let (_, mut beside, ..) = case(
        "",
        json!([
            ["Paris", null, null, null, "France", 1],
            ["Paris", null, null, null, "USA", 2],
            ["Vancouver", null, null, null, "USA", 2]
        ]),
        &[0, 4, 5],
        json!({}),
    );
    beside["meanings"][4] = json!("Country");
    more.push(("beside".into(), beside, 720.0, 440.0));
    l.extend(more);
    l
}

/// The text cards' cases, as the other visuals' (`chart_pack_tests`).
pub(crate) fn text_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let (_, input, w, h) = case(
        "",
        json!([
            ["Paris", null, null, null, "A", 3],
            ["Lyon", null, null, null, "B", 5]
        ]),
        &[0, 4, 5],
        json!({}),
    );
    let (mut set, mut hidden) = (input.clone(), input);
    set["text"] = json!({"labels": {"color": "#C00000", "size": 14}, "legend": {"color": "#336699"}});
    hidden["text"] = json!({"labels": {"show": false}, "legend": {"show": false}});
    vec![
        ("text_map", "map", set, w, h),
        ("text_map_hidden", "map", hidden, w, h),
    ]
}

/// The TypeScript's layouts of `cases` (none without Node).
fn ts(cases: &[(String, Value, f64, f64)]) -> Option<Value> {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the map's TypeScript is not compared (development check)");
        return None;
    }
    let dir = TempDir::new("map-ts");
    let script = format!(
        "var M = {}\nvar fs = require('fs'), out = {{}};\n\
         JSON.parse(fs.readFileSync(process.argv[2], 'utf8')).forEach(function (c) {{\n\
           var o = M.layout('map', c[1], c[2], c[3]);\n\
           out[c[0]] = {{prims: o.prims, hits: o.hits, inks: o.prims.map(M.inkOf)}};\n\
           if (o.view) {{ out[c[0]].view = o.view; }}\n\
           if (o.legend) {{ out[c[0]].legend = o.legend; }}\n\
         }});\nfs.writeFileSync(process.argv[3], JSON.stringify(out));\n",
        layout_script().unwrap()
    );
    let (js, input, out) = (dir.join("map.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&js, script).unwrap();
    std::fs::write(&input, json!(cases).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .arg(&js)
        .arg(&input)
        .arg(&out)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap())
}

fn rust(input: &Value, w: f64, h: f64) -> Value {
    let o = chart_pack::layout("map", input, w, h);
    let mut v = o.json();
    v["inks"] = o.prims.iter().map(|p| p.ink().json()).collect();
    v
}

#[test]
fn the_packaged_map_draws_what_the_renderer_draws() {
    let cases = cases();
    let Some(ts) = ts(&cases) else { return };
    let mut errors = Vec::new();
    for (name, input, w, h) in &cases {
        if let Err(e) = same(&ts[name], &rust(input, *w, *h), name) {
            errors.push(e);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Both look places up alike: names of countries, regions, abbreviations and towns in every
/// language, with and without a data category.
#[test]
fn the_packaged_map_finds_the_places_the_renderer_finds() {
    let sections: Vec<&str> = packed().split("\n\n").collect();
    let mut cases = Vec::new();
    for (section, step) in [(2, 1), (3, 7), (4, 13)] {
        for (c, category) in ["", "Country", "StateOrProvince", "City"].iter().enumerate() {
            let keys: BTreeSet<&str> = sections[section]
                .lines()
                .skip(c)
                .step_by(step)
                .flat_map(|l| l.split('\t').skip(1).flat_map(|k| k.split('|')))
                .filter(|k| !k.is_empty())
                .collect();
            // each place alone: a column's names say what the others mean
            let keys: Vec<&str> = keys.into_iter().collect();
            for (i, some) in keys.chunks(400).take(3).enumerate() {
                let mut rows: Vec<Value> = some
                    .iter()
                    .map(|k| json!([k, null, null, null, null, 1]))
                    .collect();
                rows.push(json!(["Portland, OR, USA", null, null, null, null, 1]));
                rows.push(json!(["PARIS, France", null, null, null, null, 1]));
                let (name, mut input, w, h) = case(
                    &format!("{section}/{category}/{i}"),
                    json!(rows),
                    &[0, 5],
                    json!({"showLabels": false}),
                );
                input["meanings"][0] = json!(category);
                cases.push((name, input, w, h));
            }
        }
    }
    let Some(ts) = ts(&cases) else { return };
    let mut errors = Vec::new();
    let mut found = 0;
    for (name, input, w, h) in &cases {
        let want = rust(input, *w, *h);
        found += want["hits"].as_array().unwrap().len();
        if let Err(e) = same(&ts[name], &want, name) {
            errors.push(e);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    assert!(found > 2000, "{found}");
}

/// Coloured areas at the level of the field: the French departments, by name and by code.
#[test]
fn departments_are_areas_of_their_own() {
    let rows = places(&["Gironde", "FR-75", "Bouches-du-Rhône", "Nord", "Finistère"]);
    let (_, input, w, h) = case("", rows, &[0, 5], json!({"mapStyle": "areas"}));
    let o = chart_pack::layout("map", &input, w, h);
    assert_eq!(o.cuts.note(), None);
    let v = o.json();
    let areas: Vec<&Value> = v["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["rows"].is_array())
        .collect();
    assert_eq!(areas.len(), 5);
    for a in areas {
        assert_eq!(
            v["prims"][a["prim"].as_u64().unwrap() as usize]["t"],
            "poly",
            "{a}"
        );
    }
}

/// The marks and words of a few cases, without the land.
#[test]
fn the_marks_match_the_golden_file() {
    let mut got = serde_json::Map::new();
    for (name, input, w, h) in cases() {
        if name.contains('_') && !name.ends_with("_360") && !name.starts_with("view") {
            continue;
        }
        let v = chart_pack::layout("map", &input, w, h).json();
        let prims = v["prims"].as_array().unwrap();
        let marks: Vec<&Value> = v["hits"]
            .as_array()
            .unwrap()
            .iter()
            .take(12)
            .filter_map(|h| prims.get(h["prim"].as_u64()? as usize))
            .filter(|p| p["points"].as_array().is_none_or(|l| l.len() < 40))
            .collect();
        let words: Vec<&Value> = prims.iter().filter(|p| p["t"] == "text").collect();
        got.insert(name, json!({"marks": marks, "words": words, "view": v["view"]}));
    }
    let got = Value::Object(got);
    let path = std::path::Path::new(crate::ENGINE).join("tests/report/map_golden.json");
    if bicraft_env::var_os("BICRAFT_BLESS").is_some() {
        let mut text = serde_json::to_string(&got).unwrap().replace("},{", "},\n{");
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }
    let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    same(&got, &want, "map").unwrap();
}

fn texts(input: &Value, w: f64, h: f64) -> Vec<String> {
    let v = chart_pack::layout("map", input, w, h).json();
    let l = v["prims"].as_array().unwrap().clone();
    l.iter()
        .filter_map(|p| Some(p["text"].as_str()?.to_string()))
        .collect()
}

#[test]
fn a_place_not_found_is_counted_and_named() {
    let (_, mut input, w, h) = case(
        "",
        places(&["France", "Atlantis", "Utopia", "Atlantis"]),
        &[0, 5],
        json!({}),
    );
    let said = |input: &Value| texts(input, w, h).into_iter().find(|t| t.contains("Atlantis"));
    assert_eq!(
        said(&input).as_deref(),
        Some("Places not found: 2 (Atlantis, Utopia)")
    );
    input["lang"] = json!("fr");
    assert_eq!(
        said(&input).as_deref(),
        Some("Lieux introuvables : 2 (Atlantis, Utopia)")
    );
    // too narrow for the names: the number stays
    let narrow = texts(&input, 170.0, 200.0);
    assert!(narrow.iter().any(|t| t.contains("2")), "{narrow:?}");
    // the note of report.render has them too
    let o = chart_pack::layout("map", &input, w, h);
    assert!(o.cuts.note().unwrap().contains("Atlantis, Utopia"));
}

/// 0, 1, 30 and 50,000 rows: every row is drawn, or what is not is said.
#[test]
fn any_number_of_rows_is_drawn_or_said() {
    for style in ["light", "flows", "areas", "density"] {
        for n in [0usize, 1, 30, 50_000] {
            let rows: Value = if style == "density" {
                points(n)
            } else {
                (0..n)
                    .map(|i| json!([WORLD[i % 22], null, null, WORLD[(i * 5 + 1) % 22], null, i % 90]))
                    .collect()
            };
            let bound: &[usize] = if style == "density" {
                &[1, 2, 5]
            } else {
                &[0, 3, 5]
            };
            let (_, input, w, h) = case("", rows, bound, json!({"mapStyle": style, "still": true}));
            let o = chart_pack::layout("map", &input, w, h);
            let drawn: usize = o.hits.iter().map(|h| h["rows"].as_array().unwrap().len()).sum();
            assert_eq!(drawn, n.min(chart_pack::map::MAX_ROWS), "{style} {n}");
            let note = o.cuts.note().unwrap_or_default();
            assert_eq!(
                note.contains("First rows only: 30,000 / 50,000"),
                n > 30_000,
                "{style} {n}: {note}"
            );
            assert_eq!(note.contains("No values"), n == 0, "{style}: {note}");
        }
    }
}

/// A flow over the 180th meridian goes the short way, and nothing is drawn twice for it.
#[test]
fn a_flow_over_the_pacific_goes_the_short_way() {
    let (_, input, w, h) = case(
        "",
        json!([["Tokyo", null, null, "Los Angeles", null, 5]]),
        &[0, 3, 5],
        json!({"mapStyle": "flows"}),
    );
    let o = chart_pack::layout("map", &input, w, h);
    let v = o.view.clone().unwrap();
    // the middle of the view is in the Pacific, at the turn of the world
    let lon = v.x / chart_pack::map::UNIT * 360.0 - 180.0;
    assert!(lon > 170.0 || lon < -150.0, "{lon}");
    let xs: Vec<f64> = o.json()["prims"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["t"] == "circle")
        .map(|p| p["cx"].as_f64().unwrap())
        .collect();
    assert_eq!(xs.len(), 2);
    assert!(
        xs[0] < xs[1] && xs[1] - xs[0] > w / 2.0 && xs.iter().all(|x| (0.0..w).contains(x)),
        "{xs:?}"
    );
}

/// Read from right to left, the legend turns and the world does not.
#[test]
fn the_world_is_not_turned_with_the_visual() {
    let rows = json!([
        ["Paris", null, null, null, "A", 3],
        ["Lyon", null, null, null, "B", 5]
    ]);
    let (_, mut input, w, h) = case("", rows, &[0, 4, 5], json!({}));
    let places = |input: &Value| -> Vec<Value> {
        let v = chart_pack::layout("map", input, w, h).json();
        let l = v["hits"].as_array().unwrap().clone();
        let at = |h: &Value| v["prims"][h["prim"].as_u64().unwrap() as usize]["cx"].clone();
        l.iter().filter(|h| h["rows"].is_array()).map(at).collect()
    };
    let before = places(&input);
    input["options"]["styleDirection"] = json!("rtl");
    assert_eq!(places(&input), before);
}

/// No word on another, nor out of the visual.
#[test]
fn the_words_of_a_map_are_apart() {
    for (name, input, w, h) in cases() {
        let v = chart_pack::layout("map", &input, w, h).json();
        let boxes: Vec<(f64, f64, f64, f64, String)> = v["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text")
            .map(|p| {
                let (x, y, size) = (
                    p["x"].as_f64().unwrap(),
                    p["y"].as_f64().unwrap(),
                    p["size"].as_f64().unwrap(),
                );
                let t = p["text"].as_str().unwrap().to_string();
                let wide = t.chars().count() as f64 * size * 0.5;
                let x0 = match p["anchor"].as_str().unwrap() {
                    "start" => x,
                    "end" => x - wide,
                    _ => x - wide / 2.0,
                };
                (x0, y - size / 2.0, x0 + wide, y + size / 2.0, t)
            })
            .collect();
        for (i, a) in boxes.iter().enumerate() {
            assert!(
                a.0 > -1.0 && a.2 < w + 1.0 && a.1 > -1.0 && a.3 < h + 1.0,
                "{name}: {a:?}"
            );
            for b in &boxes[i + 1..] {
                assert!(
                    a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1,
                    "{name}: {a:?} on {b:?}"
                );
            }
        }
    }
}

#[test]
fn the_package_asks_for_no_web_access_and_stays_light() {
    let d = find("map").unwrap();
    assert_eq!(capabilities(d)["privileges"], json!([]));
    let pkg = package_bytes(d).unwrap();
    let js = package_json(d.guid, &pkg)["content"]["js"]
        .as_str()
        .unwrap()
        .to_string();
    for call in [
        "fetch(",
        "XMLHttpRequest",
        "WebSocket",
        "sendBeacon",
        "importScripts",
        "new Image",
        "https://",
    ] {
        assert!(!js.contains(call), "{call}");
    }
    eprintln!(
        "BIcraft Map: {} bytes packaged, {} of script",
        pkg.len(),
        js.len()
    );
    assert!(pkg.len() < 900_000, "{}", pkg.len());
}

const MOVES: &str = r##"
var element = new El("div"), host = makeHost("en-US"), r = {};
var cats = [col("Place", "location", ["France", "Spain", "France"])];
cats[0].source.type = { geography: { country: true } };
host.cats = cats;
var v = PLUGIN.create({ element: element, host: host });
v.update({ dataViews: [{ metadata: { columns: [] } }], viewport: { width: 600, height: 400 } });
r.landing = element.all("p").map(function (p) { return p.textContent; });
var dv = dataView(cats, [col("Sales", "value", [5, 7, 6], "0")]);
v.update({ dataViews: [dv], viewport: { width: 600, height: 400 } });
var points = function () { return element.all("circle").filter(function (e) { return e.attrs.tabindex === "0"; }); };
var buttons = function () { return element.all("rect").filter(function (e) { return e.attrs.role === "button"; }); };
var at = function () { return points().map(function (p) { return Math.round(+p.attrs.cx); }); };
var gap = function () { return Math.abs(at()[0] - at()[1]); };
r.labels = points().map(function (p) { return p.attrs["aria-label"]; });
r.buttons = buttons().map(function (b) { return b.attrs["aria-label"]; });
var start = gap();
var svg = function () { return element.all("svg")[0]; };
var scrolled = true;
fire(svg(), "wheel", { deltaY: -200, deltaMode: 0, clientX: 300, clientY: 200, preventDefault: function () { scrolled = false; } });
r.wheel = [gap() / start > 1.9 && gap() / start < 2.1, scrolled];
r.moved_buttons = buttons().map(function (b) { return b.attrs["aria-label"]; });
var before = at();
fire(svg(), "mousedown", { button: 0, clientX: 300, clientY: 200 });
fire(document, "mousemove", { clientX: 340, clientY: 200 });
fire(document, "mouseup", {});
r.drag = Math.abs(at()[0] - before[0] - 40) <= 1;
fire(points()[0], "click");
r.drag_selects = host.sel.length;
fire(points()[0], "click");
r.click_selects = host.sel.map(function (s) { return s.k; });
fire(points()[0], "keydown", { key: "0" });
r.whole = [gap() === start, buttons().length];
fire(points()[0], "keydown", { key: "+" });
r.key = gap() > start * 1.5;
var x = at()[0];
fire(points()[0], "keydown", { key: "ArrowLeft", shiftKey: true });
r.arrow = at()[0] - x > 100;
fire(buttons()[0], "click");
r.button = gap() === start;
// far out, the wheel is the page's
for (var i = 0; i < 12; i++) { fire(svg(), "wheel", { deltaY: 400, deltaMode: 0, clientX: 300, clientY: 200 }); }
scrolled = true;
fire(svg(), "wheel", { deltaY: 400, deltaMode: 0, clientX: 300, clientY: 200, preventDefault: function () { scrolled = false; } });
r.end = scrolled;
// two fingers
fire(buttons()[0], "click");
fire(svg(), "touchstart", { touches: [{ clientX: 250, clientY: 200 }, { clientX: 350, clientY: 200 }] });
fire(svg(), "touchmove", { touches: [{ clientX: 200, clientY: 200 }, { clientX: 400, clientY: 200 }] });
r.pinch = gap() / start > 1.9;
// flows: a curve's pieces fade together, and high contrast draws in its colours
var fc = [col("From", "location", ["Tokyo", "Paris"]), col("To", "destination", ["Los Angeles", "Dakar"])];
var fEl = new El("div"), fh = makeHost("fr-FR"); fh.cats = fc;
PLUGIN.create({ element: fEl, host: fh }).update({ dataViews: [dataView(fc, [], { map: { style: "flows" } })], viewport: { width: 600, height: 400 } });
var bands = fEl.all("polygon").filter(function (e) { return e.attrs.tabindex === "0"; });
fire(bands[0], "click");
r.flow = [bands.length, bands[0].attrs["aria-label"], fEl.all("polyline").filter(function (e) { return e.attrs.opacity === "0.4"; }).length > 5];
var hEl = new El("div"), hh = makeHost("en-US", true); hh.cats = cats;
PLUGIN.create({ element: hEl, host: hh }).update({ dataViews: [dataView(cats, [col("Sales", "value", [5, 7, 6], "0")], { map: { style: "areas" } })], viewport: { width: 600, height: 400 } });
r.contrast = hEl.all("text")[0].attrs.fill;
r.cards = v.getFormattingModel().cards.map(function (k) { return k.uid; });
require("fs").writeFileSync(process.argv[2], JSON.stringify(r));
"##;

#[test]
fn the_packaged_map_moves_and_selects() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the map is not moved (development check)");
        return;
    }
    let d = find("map").unwrap();
    let dir = TempDir::new("map-moves");
    let pkg = package_json(d.guid, &package_bytes(d).unwrap());
    let script = format!(
        "{DOM}\n{}\nvar PLUGIN = {}.default;\n{MOVES}",
        pkg["content"]["js"].as_str().unwrap(),
        d.guid
    );
    let (js, out) = (dir.join("moves.js"), dir.join("out.json"));
    std::fs::write(&js, script).unwrap();
    let o = std::process::Command::new("node")
        .arg(&js)
        .arg(&out)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let want = json!({
        "landing": ["BIcraft Map", "Add fields to Location to draw this visual."],
        "labels": ["Place: France, Sales: 11", "Place: Spain, Sales: 7"],
        "buttons": ["Zoom in", "Zoom out"], "wheel": [true, false],
        "moved_buttons": ["Back to the whole map", "Zoom in", "Zoom out"],
        "drag": true, "drag_selects": 0, "click_selects": ["France", "France"],
        "whole": [true, 2], "key": true, "arrow": true, "button": true, "end": true, "pinch": true,
        "flow": [2, "From: Paris, To: Dakar", true], "contrast": "#FFFF00",
        "cards": ["map", "bubbles", "labels", "legend", "style"]
    });
    assert_eq!(got, want, "{got:#}");
}

/// A map in a report: placed, formatted, drawn, saved as PBIP and as PBIX, opened again: the same.
#[test]
fn a_map_is_saved_and_opened_again_the_same() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [Place = text, To = text, Amount = Int64.Type], {{\"France\", \"Tokyo\", 5}, {\"Spain\", \"Dakar\", 7}, {\"Atlantis\", \"Lima\", 2}})"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (i, style) in ["light", "flows", "areas", "density"].iter().enumerate() {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "bicraftMap", "x": 10 + 620 * (i % 2), "y": 10 + 350 * (i / 2), "width": 600, "height": 340,
                "fields": [{"role": "location", "field": "T[Place]"}, {"role": "destination", "field": "T[To]"}, {"role": "value", "field": "[Total]"}]}),
        )["visual"]
            .clone();
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [
                {"object": "map", "property": "style", "value": style},
                {"object": "map", "property": "color", "value": "#0E9F84"}]}),
        );
    }
    let draw = |s: &mut Session| {
        let r = s
            .execute("report.render", &json!({"page": page, "system_fonts": false}))
            .unwrap();
        let notes = r["pages"][0]["visuals"].to_string();
        assert!(notes.contains("Places not found: 1 (Atlantis)"), "{notes}");
        let png = r["pages"][0]["image"]["base64"].clone();
        assert!(png.as_str().is_some_and(|b| b.len() > 10_000));
        png
    };
    let before = draw(&mut s);
    let options = |s: &Session| -> std::collections::BTreeMap<String, Value> {
        s.snapshot()["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| (v["name"].to_string(), v["chart_pack"].clone()))
            .collect()
    };
    let set = options(&s);
    let styles: BTreeSet<&str> = set
        .values()
        .filter_map(|c| c["options"]["mapStyle"].as_str())
        .collect();
    assert_eq!(styles.len(), 4, "{styles:?}");
    let dir = TempDir::new("map-saved");
    for file in ["shop.pbip", "shop.pbix"] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut again = Session::new();
        run(&mut again, "file.open", json!({"path": path}));
        assert_eq!(options(&again), set, "{file}");
        assert!(draw(&mut again) == before, "{file}: another picture");
    }
}

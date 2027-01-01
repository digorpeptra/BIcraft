//! BIcraft Map (docs/formats/chart-pack.md "Map"): the renderer's drawing against the packaged
//! TypeScript's in every style, light and dark, wide and narrow, and over the same names of places;
//! the marks against `map_golden.json` (`BICRAFT_BLESS=1` rewrites it); the package, which asks for
//! no web access; its moves and its selection under Node; and a map saved and opened again.

use std::collections::BTreeSet;

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{capabilities, find, layout_script, package_bytes};
use bicraft_render::chart_pack::map_own::{self, Given};
use bicraft_render::chart_pack::{self, map_data::packed};
use bicraft_render::spec::Prim;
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

/// `n` points on the atolls of Tuvalu, which no outline shows, and on Malta.
fn islands(n: usize) -> Value {
    let hubs = [(-8.52, 179.19), (-7.1, 177.2), (-6.29, 176.3), (35.9, 14.45)];
    (0..n)
        .map(|i| {
            let (lat, lon) = hubs[i % hubs.len()];
            let (a, b) = ((i * 7919 % 100) as f64 / 2500.0, (i * 1047 % 100) as f64 / 2500.0);
            json!([null, lat + a, lon + b, null, null, i % 9 + 1])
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
    "Lemuria",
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
pub(crate) fn cases() -> Vec<(String, Value, f64, f64)> {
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
            places(&["Lemuria", "Utopia", "Freedonia", "Ruritania", "Narnia"]),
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
    // a land of the reader's own colour, dark in a light report and light in a dark one
    for (name, style, land, background) in [
        ("night_light", "light", "#14232E", ""),
        ("night_flows", "flows", "#14232E", ""),
        ("night_areas", "areas", "#14232E", ""),
        ("day_light", "light", "#F4F1E8", "#1B1A19"),
        ("day_areas", "areas", "#F4F1E8", "#1B1A19"),
    ] {
        let from = l.iter().find(|c| c.0 == style);
        let mut input = from.map(|c| c.1.clone()).unwrap();
        input["options"]["landColor"] = json!(land);
        input["options"]["seaColor"] = json!(if background.is_empty() {
            "#0B141A"
        } else {
            "#DDE8F0"
        });
        if !background.is_empty() {
            input["theme"]["background"] = json!(background);
        }
        more.push((name.into(), input, 720.0, 440.0));
    }
    more.push(("near_bubbles".into(), near_bubbles(), 324.0, 300.0));
    let (_, mut lost, ..) = case(
        "",
        places(&["Punjab", "33", "Lyon", "Lemuria"]),
        &[0, 5],
        json!({}),
    );
    lost["meanings"][0] = json!("StateOrProvince");
    more.push(("namesakes".into(), lost, 720.0, 440.0));
    more.push(("above".into(), springfields(true), 720.0, 440.0));
    for (name, options) in [
        ("own_areas", json!({"mapStyle": "areas"})),
        ("own_light", json!({})),
        (
            "own_equal_earth",
            json!({"mapStyle": "areas", "mapPlan": "equalEarth"}),
        ),
        ("own_globe", json!({"mapPlan": "globe"})),
    ] {
        let (_, mut own, ..) = case("", places(&["north", "South", "B-3", "France"]), &[0, 5], options);
        own["options"]["outlines"] = json!(sales_areas());
        more.push((name.into(), own, 720.0, 440.0));
    }
    l.extend(more);
    l.extend(plan_cases());
    l
}

/// Places whose names say nothing alone, and the country and the state they are in when `above`.
fn springfields(above: bool) -> Value {
    let names = ["Springfield", "Springfield", "Paris", "Paris", "Punjab", "33"];
    let (_, mut input, ..) = case("", places(&names), &[0, 5], json!({"legendPosition": "None"}));
    if above {
        input["within"] = json!([
            {"meaning": "", "values": ["USA", "USA", "France", "USA", "India", "France"]},
            {"meaning": "StateOrProvince", "values": ["Illinois", "Missouri", null, "Texas", null, null]}
        ]);
    }
    input
}

/// Three sales areas that no map of the world knows, the last one inside the first.
fn sales_areas() -> String {
    let given = |keys: &[&str], at, ring: &[(i32, i32)]| Given {
        keys: keys.iter().map(|k| (*k).to_string()).collect(),
        at,
        rings: vec![ring.to_vec()],
    };
    map_own::write(&[
        given(
            &["North", "A-1"],
            (4_700, 45_900),
            &[
                (4_500, 45_750),
                (4_800, 45_720),
                (5_200, 45_760),
                (5_250, 46_050),
                (4_450, 46_100),
            ],
        ),
        given(
            &["South", "A-2"],
            (4_800, 45_500),
            &[
                (4_500, 45_750),
                (4_550, 45_400),
                (5_100, 45_380),
                (5_200, 45_760),
                (4_800, 45_720),
            ],
        ),
        given(
            &["Centre", "B-3"],
            (5_000, 45_900),
            &[(4_950, 45_860), (5_060, 45_860), (5_050, 45_950), (4_940, 45_950)],
        ),
    ])
}

/// Large bubbles close to one another.
fn near_bubbles() -> Value {
    let cities = [
        ("Turin", 80),
        ("Lyon", 95),
        ("Milan", 100),
        ("Genève", 60),
        ("Grenoble", 40),
        ("Nice", 70),
        ("Marseille", 90),
    ];
    let rows: Value = cities
        .iter()
        .map(|(c, v)| json!([c, null, null, null, null, v]))
        .collect();
    case("", rows, &[0, 5], json!({"bubbleSize": 160, "labelCount": 20})).1
}

/// Every style in every plan of the world from three centres, light and dark, wide and narrow; then
/// the other centres, and views the reader moved to.
fn plan_cases() -> Vec<(String, Value, f64, f64)> {
    let flows: Value = [
        ("Tokyo", "Los Angeles"),
        ("Tokyo", "Sydney"),
        ("Paris", "New York"),
        ("Paris", "Tokyo"),
        ("São Paulo", "Dakar"),
        ("Auckland", "Santiago"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (a, b))| json!([a, null, null, b, null, 900 / (i + 1)]))
    .collect();
    let styles = [
        ("light", places(WORLD), vec![0, 5]),
        ("flows", flows, vec![0, 3, 5]),
        ("areas", places(WORLD), vec![0, 5]),
        ("density", points(2000), vec![1, 2, 5]),
    ];
    let mut l = Vec::new();
    for (style, rows, bound) in &styles {
        for plan in ["mercator", "equalEarth", "naturalEarth", "globe"] {
            for (i, center) in ["africa", "americas", "pacific"].iter().enumerate() {
                let options = json!({"mapStyle": style, "mapPlan": plan, "mapCenter": center});
                let (name, mut input, ..) = case(
                    &format!("plan_{style}_{plan}_{center}"),
                    rows.clone(),
                    bound,
                    options,
                );
                if i == 1 {
                    input["theme"]["background"] = json!("#1B1A19");
                    input["options"]["seaColor"] = json!("#12304A");
                }
                let (w, h) = if i == 2 { (360.0, 300.0) } else { (720.0, 440.0) };
                l.push((name, input, w, h));
            }
        }
    }
    for (name, style, options) in [
        ("fair", 2, json!({"fairAreas": true})),
        ("fair_unused", 0, json!({"fairAreas": true})),
        ("data", 0, json!({"mapCenter": "data"})),
        (
            "data_flows",
            1,
            json!({"mapCenter": "data", "mapPlan": "naturalEarth"}),
        ),
        ("auto", 2, json!({"mapPlan": "equalEarth"})),
        ("typed", 1, json!({"centerLongitude": -175.5})),
        (
            "custom",
            2,
            json!({"mapCenter": "custom", "centerLongitude": 179.95, "mapPlan": "naturalEarth"}),
        ),
        ("south", 2, json!({"centerLatitude": -90, "mapPlan": "globe"})),
        (
            "north",
            1,
            json!({"centerLatitude": 80, "centerLongitude": 40, "mapPlan": "globe"}),
        ),
        ("states", 4, json!({"mapStyle": "areas", "mapPlan": "equalEarth"})),
        (
            "regions",
            5,
            json!({"mapStyle": "areas", "mapPlan": "naturalEarth", "mapCenter": "data"}),
        ),
    ] {
        let (rows, bound) = match style {
            4 => (places(STATES), vec![0, 5]),
            5 => (places(REGIONS), vec![0, 5]),
            i => (styles[i].1.clone(), styles[i].2.clone()),
        };
        let mut all = options;
        if let Some((s, ..)) = styles.get(style) {
            all["mapStyle"] = json!(s);
        }
        l.push(case(&format!("plan_{name}"), rows, &bound, all));
    }
    // the density's other looks in every plan, its scales, its steps and its sizes
    for look in ["dots", "halo"] {
        for plan in ["mercator", "equalEarth", "naturalEarth", "globe"] {
            let options = json!({"mapStyle": "density", "densityLook": look, "mapPlan": plan,
                "seaColor": if plan == "globe" { "#DDE8F0" } else { "" }});
            l.push(case(
                &format!("plan_{look}_{plan}"),
                points(2000),
                &[1, 2, 5],
                options,
            ));
        }
    }
    for look in ["tiles", "dots", "halo"] {
        for (i, more) in [
            json!({"densityRamp": "two"}),
            json!({"markColor": "#111111"}),
            json!({"densityRamp": "warm", "densitySteps": 5}),
            json!({"densityRamp": "safe", "legendPosition": "Left"}),
            json!({"densityLow": "#D8F3DC", "densityHigh": "#6A040F", "densityMiddle": "#F4A261"}),
            json!({"densityRamp": "custom", "densitySteps": 9, "hexSize": 25, "haloReach": 90}),
            json!({"densityBy": "count", "legendPosition": "Bottom", "hexSize": 3, "haloReach": 6}),
        ]
        .into_iter()
        .enumerate()
        {
            let mut options = more;
            options["mapStyle"] = json!("density");
            options["densityLook"] = json!(look);
            let rows = if i % 2 == 0 { points(900) } else { islands(200) };
            let (name, mut input, w, h) = case(&format!("plan_scale_{look}_{i}"), rows, &[1, 2, 5], options);
            if i % 3 == 1 {
                input["theme"]["background"] = json!("#1B1A19");
            }
            l.push((name, input, w, h));
        }
    }
    for (plan, view) in [
        ("equalEarth", [5_200_000, 3_600_000, 6000]),
        ("naturalEarth", [9_990_000, 4_000_000, 2500]),
        ("globe", [5_100_000, 3_650_000, 9000]),
        ("globe", [100, 2_600_000, 1600]),
        ("mercator", [9_950_000, 3_000_000, 1500]),
    ] {
        for (style, rows, bound) in &styles {
            let options = json!({"mapStyle": style, "mapPlan": plan, "mapCenter": "pacific"});
            let name = format!("plan_view_{plan}_{}_{style}", view[2]);
            let (name, mut input, w, h) = case(&name, rows.clone(), bound, options);
            input["view"] = json!(view);
            l.push((name, input, w, h));
        }
    }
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
    for (section, step) in [(2, 1), (3, 7), (4, 13), (7, 97)] {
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
    // the postal codes, as they are kept and as people write them
    let written = [
        "SW1A 1AA",
        "sw1a1aa",
        "K1A 0B1",
        "1012 LG",
        "F-75001",
        "FR-75001",
        "L-1111",
        "75001 Paris",
        "75001, France",
        "75 001",
        "10115 Berlin",
        "1000",
        "1000-205",
        "100-0001",
        "12345-6789",
        "L1",
        "A1",
        "4",
    ];
    let codes = &bicraft_render::geonames::postals().all;
    for category in ["PostalCode", "", "City"] {
        for skip in 0..3 {
            let some = codes.iter().skip(skip * 7).step_by(397).map(|c| c.code.as_str());
            let keys: Vec<&str> = written.iter().copied().chain(some).collect();
            let rows: Vec<Value> = keys
                .iter()
                .map(|k| json!([k, null, null, null, null, 1]))
                .collect();
            let (name, mut input, w, h) = case(
                &format!("postal/{category}/{skip}"),
                json!(rows),
                &[0, 5],
                json!({"showLabels": false}),
            );
            input["meanings"][0] = json!(category);
            cases.push((name, input, w, h));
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
        places(&["France", "Lemuria", "Utopia", "Lemuria"]),
        &[0, 5],
        json!({}),
    );
    let said = |input: &Value| texts(input, w, h).into_iter().find(|t| t.contains("Lemuria"));
    assert_eq!(
        said(&input).as_deref(),
        Some("Places not found: 2 (Lemuria, Utopia)")
    );
    input["lang"] = json!("fr");
    assert_eq!(
        said(&input).as_deref(),
        Some("Lieux introuvables : 2 (Lemuria, Utopia)")
    );
    // too narrow for the names: the number stays
    let narrow = texts(&input, 170.0, 200.0);
    assert!(narrow.iter().any(|t| t.contains("2")), "{narrow:?}");
    // the note of report.render has them too
    let o = chart_pack::layout("map", &input, w, h);
    assert!(o.cuts.note().unwrap().contains("Lemuria, Utopia"));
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
    // (half of it is the smaller towns and the postal codes)
    assert!(pkg.len() < 2_000_000, "{}", pkg.len());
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
var inside = new El("div"), cities = [col("City", "location", ["Paris", "Paris"]), col("Country", "within", ["France", "USA"]), col("State", "within", [null, "Texas"])];
host.cats = cities;
var second = PLUGIN.create({ element: inside, host: host });
second.update({ dataViews: [dataView(cities, [col("Sales", "value", [5, 7], "0")])], viewport: { width: 600, height: 400 } });
r.above = inside.all("circle").map(function (e) { return e.attrs["aria-label"]; }).filter(Boolean).sort();
host.cats = cats;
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
// a globe turns under the pointer and with the arrows, and goes back to its centre
var globe = dataView(cats, [col("Sales", "value", [5, 7, 6], "0")], { map: { plan: "globe", center: "africa" } });
v.update({ dataViews: [globe], viewport: { width: 600, height: 400 } });
fire(points()[0], "keydown", { key: "0" });
var from = at()[0], up = +points()[0].attrs.cy;
fire(svg(), "mousedown", { button: 0, clientX: 300, clientY: 200 });
fire(document, "mousemove", { clientX: 340, clientY: 220 });
fire(document, "mouseup", {});
r.globe_drag = at()[0] - from > 15 && +points()[0].attrs.cy - up > 8;
fire(points()[0], "click");
var turned = at()[0];
fire(points()[0], "keydown", { key: "ArrowRight", shiftKey: true });
r.globe_arrow = at()[0] < turned - 30;
fire(points()[0], "keydown", { key: "0" });
r.globe_whole = at()[0] === from;
// coloured areas on the familiar map: true areas are offered, and nothing changes by itself
var slices = function (o) {
    v.update({ dataViews: [dataView(cats, [col("Sales", "value", [5, 7, 6], "0")], { map: o })], viewport: { width: 600, height: 400 } });
    return v.getFormattingModel().cards[0].groups[0].slices;
};
var ids = function (o) { return slices(o).map(function (s) { return s.uid.slice(4); }).filter(function (n) { return /plan|fair|center/.test(n); }); };
var plan = function (o) { return slices(o).filter(function (s) { return s.uid === "map_plan"; })[0].control.properties.value.value; };
host.persistProperties = function (p) { r.persisted = p.merge[0].properties; };
r.rows = [ids({}), ids({ style: "areas" }), ids({ plan: "globe", center: "custom" })];
r.asked = r.persisted === undefined;
r.plans = [plan({ style: "areas" }), plan({ style: "areas", fairAreas: true })];
slices({});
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
// the density: each cell says its number of points and its value, its click selects them, and the pane has the rows in use
var dc = [col("Lat", "latitude", [48.8, 48.9, 40.4]), col("Lon", "longitude", [2.3, 2.4, -3.7])];
var density = function (o, contrast) {
    var el = new El("div"), h = makeHost("en-US", contrast); h.cats = dc;
    var p = PLUGIN.create({ element: el, host: h });
    p.update({ dataViews: [dataView(dc, [col("Sales", "value", [5, 7, 6], "0")], { map: { style: "density" }, density: o })], viewport: { width: 600, height: 400 } });
    var cells = el.all("polygon").filter(function (e) { return e.attrs.tabindex === "0"; });
    fire(cells[0], "click");
    var card = p.getFormattingModel().cards.filter(function (c) { return c.uid === "density"; })[0];
    return {
        labels: cells.map(function (c) { return c.attrs["aria-label"]; }), chosen: h.sel.length, edge: cells[0].attrs.stroke || "",
        cut: el.all("clipPath").length, shapes: el.all("path").filter(function (e) { return e.attrs["fill-rule"] === "evenodd"; }).length,
        rows: card.groups[0].slices.map(function (s) { return s.uid.slice(8); }),
    };
};
r.density = [density({}), density({ look: "dots", ramp: "custom" }), density({ look: "halo", low: "#FFEE00" }), density({ look: "halo" }, true)];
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
        "landing": ["BIcraft Map", "No data yet. This visual is drawn from fields in Location."],
        "above": ["City: Paris, State: (Blank), Country: France, Sales: 5", "City: Paris, State: Texas, Country: USA, Sales: 7"],
        "labels": ["Place: France, Sales: 11", "Place: Spain, Sales: 7"],
        "buttons": ["Zoom in", "Zoom out"], "wheel": [true, false],
        "moved_buttons": ["Back to the whole map", "Zoom in", "Zoom out"],
        "drag": true, "drag_selects": 0, "click_selects": ["France", "France"],
        "whole": [true, 2], "key": true, "arrow": true, "button": true, "end": true, "pinch": true,
        "globe_drag": true, "globe_arrow": true, "globe_whole": true,
        "rows": [["plan", "center"], ["plan", "fairAreas", "center"], ["plan", "center", "centerLongitude", "centerLatitude"]],
        "asked": true, "plans": ["mercator", "equalEarth"], "persisted": {"plan": "equalEarth", "fairAreas": false},
        "flow": [2, "From: Paris, To: Dakar", true], "contrast": "#FFFF00",
        "cards": ["map", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent",
                  "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idNoticeZone", "bubbles", "labels", "legend", "style"]
    });
    let mut got = got;
    let density = got.as_object_mut().unwrap().remove("density").unwrap();
    assert_eq!(got, want, "{got:#}");
    let labels = json!(["Points: 2, Sales: 12", "Points: 1, Sales: 6"]);
    for (i, rows) in [
        json!(["look", "ramp", "steps", "size", "by"]),
        json!(["look", "ramp", "low", "middle", "high", "steps", "size", "by"]),
        json!([
            "look", "ramp", "low", "middle", "high", "steps", "size", "reach", "by"
        ]),
        json!(["look", "ramp", "steps", "size", "reach", "by"]),
    ]
    .iter()
    .enumerate()
    {
        let d = &density[i];
        assert_eq!(
            (&d["labels"], &d["chosen"], &d["rows"]),
            (&labels, &json!(2), rows),
            "{i}: {d:#}"
        );
        // the halo alone is cut, at the coasts; in high contrast its cells say the values
        assert_eq!(d["cut"], if i == 2 { 1 } else { 0 }, "{i}: {d:#}");
        let shapes = d["shapes"].as_u64().unwrap();
        assert!(
            [shapes == 1, shapes == 0, shapes > 20, shapes == 0][i],
            "{i}: {d:#}"
        );
    }
    assert_ne!(density[2]["edge"], "", "the cell chosen has no outline");
}

/// In a PDF each look of the density is shapes, not an image, and the halo keeps its shades.
#[test]
fn a_density_is_vector_in_a_pdf() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [Lat = number, Lon = number, Amount = Int64.Type], {{48.8, 2.3, 5}, {45.7, 4.8, 9}, {43.3, 5.4, 2}})"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftMap", "x": 10, "y": 10, "width": 900, "height": 600,
            "fields": [{"role": "latitude", "field": "T[Lat]"}, {"role": "longitude", "field": "T[Lon]"}, {"role": "value", "field": "[Total]"}]}),
    )["visual"]
        .clone();
    let dir = TempDir::new("map-pdf");
    for (look, least) in [("tiles", 4), ("dots", 5), ("halo", 40)] {
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [
                {"object": "map", "property": "style", "value": "density"},
                {"object": "density", "property": "look", "value": look}]}),
        );
        let path = dir.join(look).with_extension("pdf");
        run(
            &mut s,
            "report.export_pdf",
            json!({"out": path, "system_fonts": false}),
        );
        let info = bicraft_render::pdf_read::inspect(&std::fs::read(&path).unwrap()).unwrap();
        let p = &info.pages[0];
        let shades: BTreeSet<String> = p.fills.iter().map(|c| format!("{c:?}")).collect();
        assert!(
            p.images == 0 && !p.unbalanced_marks && shades.len() >= least,
            "{look}: {} {shades:?}",
            p.images
        );
    }
}

/// The middle of the drawing is the centre that is set, in every plan; a plan or a centre that says
/// what the map does already changes nothing.
#[test]
fn the_centre_is_the_users_choice() {
    let (_, base, w, h) = case("", places(WORLD), &[0, 5], json!({}));
    let with = |options: Value| {
        let mut input = base.clone();
        input["options"] = options;
        chart_pack::layout("map", &input, w, h)
    };
    let middle = |options: Value| with(options).view.unwrap().x / chart_pack::map::UNIT * 360.0 - 180.0;
    for plan in ["mercator", "equalEarth", "naturalEarth", "globe"] {
        for (center, lon) in [("africa", 11.0), ("americas", -90.0), ("pacific", 150.0)] {
            let got = middle(json!({"mapPlan": plan, "mapCenter": center}));
            assert!((got - lon).abs() < 0.001, "{plan} {center}: {got}");
        }
        let got = middle(json!({"mapPlan": plan, "centerLongitude": -33.5}));
        assert!((got + 33.5).abs() < 0.001, "{plan}: {got}");
    }
    let plain = with(json!({})).json();
    let same = json!({"mapPlan": "mercator", "mapCenter": "auto", "fairAreas": false, "centerLatitude": 12});
    assert_eq!(with(same).json(), plain);
    // the switch is of the coloured areas alone
    assert_eq!(with(json!({"fairAreas": true})).json(), plain);
    // on the data: the largest empty span is at the edges
    let pacific = places(&["Japan", "Chile", "New Zealand"]);
    let (_, input, ..) = case("", pacific, &[0, 5], json!({"mapCenter": "data"}));
    let x = chart_pack::layout("map", &input, w, h).view.unwrap().x / chart_pack::map::UNIT * 360.0 - 180.0;
    assert!(x > 170.0 || x < -140.0, "{x}");
}

/// A flow over the edge of a centred map goes on from the other edge, and is one mark; on a globe
/// what is behind it is said.
#[test]
fn a_flow_is_cut_at_the_edge_of_the_world() {
    let rows = json!([["Tokyo", null, null, "Los Angeles", null, 5]]);
    let bands = |options: Value| {
        let (_, input, w, h) = case("", rows.clone(), &[0, 3, 5], options);
        let o = chart_pack::layout("map", &input, w, h);
        let v = o.json();
        let hits: Vec<Value> = v["hits"].as_array().unwrap().clone();
        let marks: Vec<&Value> = hits.iter().filter(|h| h["rows"].is_array()).collect();
        assert!(marks.len() < 2, "{marks:?}");
        let n = marks.first().map_or(0, |m| {
            let first = m["prim"].as_u64().unwrap();
            let more = m["more"].as_array().unwrap().iter().filter_map(Value::as_u64);
            std::iter::once(first)
                .chain(more)
                .map(|p| &v["prims"][p as usize])
                // (the bands are faint; a piece cut at the edge is not one)
                .filter(|p| p["t"] == "poly" && p["opacity"].as_f64().unwrap() < 0.5)
                .count()
        });
        (n, o.cuts.note().unwrap_or_default())
    };
    for plan in ["mercator", "equalEarth", "naturalEarth"] {
        let at = |center: &str| bands(json!({"mapStyle": "flows", "mapPlan": plan, "mapCenter": center}));
        assert_eq!(at("africa").0, 2, "{plan}");
        assert_eq!(at("pacific").0, 1, "{plan}");
    }
    let globe = |lon: i32| {
        bands(json!({"mapStyle": "flows", "mapPlan": "globe", "centerLongitude": lon, "centerLatitude": -20}))
    };
    let (n, note) = globe(0);
    assert_eq!(n, 0);
    assert!(note.contains("On the far side of the globe: 1"), "{note}");
    assert_eq!(globe(-170), (1, String::new()));
    // at the width of a phone, the names are cut, not this number
    let (_, input, ..) = case(
        "",
        places(WORLD),
        &[0, 5],
        json!({"mapPlan": "globe", "mapCenter": "africa"}),
    );
    let said = texts(&input, 360.0, 300.0);
    assert!(
        said.iter()
            .any(|t| t.starts_with("On the far side of the globe: 7 · Places not found: 2")),
        "{said:?}"
    );
}

/// A flow that goes behind a globe stops inside its outline, which shows whole: neither the curve,
/// its round ends and half its width counted, nor the band around it touches the line.
#[test]
fn a_flow_stops_inside_the_outline_of_the_globe() {
    let rows = json!([
        ["Los Angeles", null, null, "Tokyo", null, 9],
        ["Paris", null, null, "Tokyo", null, 4],
        ["Paris", null, null, "Los Angeles", null, 1]
    ]);
    for (center, wide) in [(-100, 7), (-100, 30), (60, 12), (170, 40)] {
        let options = json!({"mapStyle": "flows", "mapPlan": "globe", "centerLongitude": center,
            "flowWidth": wide});
        let (_, input, w, h) = case("", rows.clone(), &[0, 3, 5], options);
        let v = chart_pack::layout("map", &input, w, h).json();
        let prims = v["prims"].as_array().unwrap();
        let points = |p: &Value| -> Vec<(f64, f64)> {
            let l = p["points"].as_array().unwrap();
            l.iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect()
        };
        // the globe: the widest of the drawing, its outline
        let world = prims.iter().filter(|p| p["points"].is_array()).map(points);
        let (x0, x1, y) = world
            .map(|l| {
                let x = |a: f64, b: fn(f64, f64) -> f64| l.iter().fold(a, |m, p| b(m, p.0));
                let y = |a: f64, b: fn(f64, f64) -> f64| l.iter().fold(a, |m, p| b(m, p.1));
                let mid = (y(f64::MAX, f64::min) + y(f64::MIN, f64::max)) / 2.0;
                (x(f64::MAX, f64::min), x(f64::MIN, f64::max), mid)
            })
            .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
            .unwrap();
        let (x, r) = ((x0 + x1) / 2.0, (x1 - x0) / 2.0);
        let mut near = 0;
        for h in v["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["rows"].is_array())
        {
            let more = h["more"].as_array().unwrap().iter();
            for i in more.chain([&h["prim"]]).filter_map(Value::as_u64) {
                let p = &prims[i as usize];
                let (half, l) = match p["t"].as_str().unwrap() {
                    "poly" => (0.0, points(p)),
                    "path" => (p["width"].as_f64().unwrap() / 2.0, points(p)),
                    _ => continue,
                };
                for (px, py) in l {
                    let far = (px - x).hypot(py - y) + half;
                    assert!(far < r - 0.5, "{center} {wide}: {far} of {r}, {p}");
                    near += usize::from(far > r - 3.0);
                }
            }
        }
        assert!(near > 0, "{center}: no flow comes to the edge");
    }
}

/// A report's map takes the country from its own field: two towns of one name are two bubbles, each
/// with its country in its tooltip.
#[test]
fn a_report_says_the_country_of_a_location_in_a_field_of_its_own() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [City = text, Country = text, Amount = Int64.Type], {{\"Cordoba\", \"Spain\", 5}, {\"Cordoba\", \"Argentina\", 7}})"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (i, above) in [false, true].into_iter().enumerate() {
        let mut fields = vec![
            json!({"role": "location", "field": "T[City]"}),
            json!({"role": "value", "field": "[Total]"}),
        ];
        if above {
            fields.push(json!({"role": "within", "field": "T[Country]"}));
        }
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "bicraftMap", "x": 10, "y": 10 + 350 * i, "width": 600, "height": 340, "fields": fields}),
        );
    }
    let r = run(
        &mut s,
        "report.render",
        json!({"page": page, "system_fonts": false}),
    );
    let said: Vec<bool> = r["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.to_string().contains("Places to check: 1 (Cordoba)"))
        .collect();
    assert_eq!(said, [true, false], "{:#}", r["pages"][0]["visuals"]);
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
        json!({"name": "T", "m": "#table(type table [Place = text, To = text, Amount = Int64.Type], {{\"France\", \"Tokyo\", 5}, {\"Spain\", \"Dakar\", 7}, {\"Lemuria\", \"Lima\", 2}})"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let plans = ["mercator", "naturalEarth", "equalEarth", "globe"];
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
                {"object": "map", "property": "plan", "value": plans[i]},
                {"object": "map", "property": "center", "value": "custom"},
                {"object": "map", "property": "centerLongitude", "value": 30 * i},
                {"object": "map", "property": "color", "value": "#0E9F84"}]}),
        );
    }
    let draw = |s: &mut Session| {
        let r = s
            .execute("report.render", &json!({"page": page, "system_fonts": false}))
            .unwrap();
        let notes = r["pages"][0]["visuals"].to_string();
        assert!(notes.contains("Places not found: 1 (Lemuria)"), "{notes}");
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
    let plans: BTreeSet<&str> = set
        .values()
        .filter(|c| c["options"]["centerLongitude"].is_number())
        .filter_map(|c| c["options"]["mapPlan"].as_str())
        .collect();
    assert_eq!(plans.len(), 4, "{plans:?}");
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

/// The corners of the marks of `v`, and what they are.
fn corners(v: &Value) -> Vec<(String, f64, f64, f64)> {
    let mut out = Vec::new();
    for p in v["prims"].as_array().unwrap() {
        let wide = p["width"].as_f64().unwrap_or(0.0);
        for q in p["points"].as_array().into_iter().flatten() {
            let (x, y) = (q[0].as_f64().unwrap(), q[1].as_f64().unwrap());
            out.push((p["t"].as_str().unwrap().to_string(), x, y, wide));
        }
    }
    out
}

/// On a globe, flows and hexagons end at its edge; a place is drawn, or counted as on the far side.
#[test]
fn nothing_goes_over_the_edge_of_a_globe() {
    let mut l = plan_cases();
    l.retain(|c| c.0.starts_with("plan_") && c.0.contains("_globe_") && !c.0.contains("view"));
    assert!(l.len() > 10);
    for (name, mut input, w, h) in l {
        input["options"]["still"] = json!(true);
        let rows = input["rows"].as_array().unwrap().len();
        let o = chart_pack::layout("map", &input, w, h);
        let (v, view) = (o.json(), o.view.clone().unwrap());
        let (r, [ax, ay, aw, ah]) = (view.side / (2.0 * std::f64::consts::PI), view.area);
        for (t, x, y, wide) in corners(&v) {
            let far = (x - ax - aw / 2.0).hypot(y - ay - ah / 2.0);
            // (a round end is half as long as the line is wide; the globe's own outline is thin)
            let end = if wide > 1.0 { wide / 2.0 } else { 0.0 };
            assert!(far + end <= r + 0.05, "{name}: {t} {far} + {end} past {r}");
        }
        if name.contains("light") {
            let drawn: usize = o.hits.iter().map(|h| h["rows"].as_array().unwrap().len()).sum();
            let note = o.cuts.note().unwrap();
            let hidden = note.split("On the far side of the globe: ").nth(1).unwrap();
            let hidden: usize = hidden.split(';').next().unwrap().trim().parse().unwrap();
            // (two of the places are on no map)
            assert_eq!((drawn + hidden, hidden > 3), (rows - 2, true), "{name}: {note}");
        }
    }
}

/// The centre of a cell and its radius, or a dot's.
fn cell_of(p: &Value) -> (f64, f64, f64) {
    if p["t"] == "circle" {
        let n = |k: &str| p[k].as_f64().unwrap();
        return (n("cx"), n("cy"), n("r"));
    }
    let l: Vec<(f64, f64)> = p["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| (q[0].as_f64().unwrap(), q[1].as_f64().unwrap()))
        .collect();
    let (x0, x1) = l
        .iter()
        .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.0), a.1.max(q.0)));
    let (y0, y1) = l
        .iter()
        .fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0, (x1 - x0) / 2.0)
}

/// The three looks of the density, on the world, a country and a small island state, in three sizes and
/// four plans: no mark touches another, each at sea has a point in or beside it, and the marks hold every
/// value in sight once.
#[test]
fn the_marks_of_a_density_never_touch_and_lose_no_value() {
    let france: Value = points(1200)
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 6 < 4)
        .map(|(_, r)| r.clone())
        .collect();
    let tuvalu: Value = islands(80)
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 4 < 3)
        .map(|(_, r)| r.clone())
        .collect();
    let mut errors = Vec::new();
    for (place, rows) in [("world", points(1200)), ("country", france), ("islands", tuvalu)] {
        let all: f64 = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[5].as_f64().unwrap())
            .sum();
        for look in ["tiles", "dots", "halo"] {
            for plan in ["mercator", "equalEarth", "naturalEarth", "globe"] {
                for (w, h) in [(280.0, 220.0), (720.0, 440.0), (1280.0, 720.0)] {
                    let name = format!("{place} {look} {plan} {w}");
                    let options =
                        json!({"mapStyle": "density", "densityLook": look, "mapPlan": plan, "still": true});
                    let (_, input, ..) = case("", rows.clone(), &[1, 2, 5], options);
                    let o = chart_pack::layout("map", &input, w, h);
                    let v = o.json();
                    let hits = v["hits"].as_array().unwrap();
                    let value = |rows: &Value| -> f64 {
                        let rows = rows.as_array().unwrap().iter();
                        rows.map(|r| input["rows"][r.as_u64().unwrap() as usize][5].as_f64().unwrap())
                            .sum()
                    };
                    let mut seen = BTreeSet::new();
                    let mut sum = 0.0;
                    for h in hits {
                        let own = h["value"].as_f64().unwrap();
                        if (own - value(&h["rows"])).abs() > 1e-6
                            || h["n"] != h["rows"].as_array().unwrap().len()
                        {
                            errors.push(format!("{name}: a cell says {own}"));
                        }
                        sum += own;
                        for r in h["rows"].as_array().unwrap() {
                            if !seen.insert(r.as_u64().unwrap()) {
                                errors.push(format!("{name}: row {r} twice"));
                            }
                        }
                    }
                    // (a globe hides its other side, and says so)
                    let hidden = o.cuts.note().is_some_and(|n| n.contains("far side"));
                    if !hidden && sum != all {
                        errors.push(format!("{name}: {sum} of {all}"));
                    }
                    let marks: Vec<(f64, f64, f64)> = hits
                        .iter()
                        .map(|h| {
                            let p = h["more"][0].as_u64().unwrap_or(h["prim"].as_u64().unwrap());
                            cell_of(&v["prims"][p as usize])
                        })
                        .collect();
                    for (i, a) in marks.iter().enumerate() {
                        for b in &marks[i + 1..] {
                            let far = (a.0 - b.0).hypot(a.1 - b.1);
                            // (the halo's cells are not drawn: they may share an edge)
                            let gap = if look == "halo" { -0.05 } else { 0.2 };
                            // (one cut by the edge of the world is no longer round its centre)
                            let cut = plan != "mercator" && look == "tiles" && (a.2 - b.2).abs() > 0.02;
                            if far < a.2 + b.2 + gap && !cut {
                                errors.push(format!("{name}: {a:?} touches {b:?}"));
                            }
                        }
                    }
                }
            }
        }
    }
    errors.truncate(20);
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The tiles are the land: a point at sea by a coast goes to one of them, one far from any land keeps a
/// tile of its own where it is, and a country too small for a tile has one.
#[test]
fn a_point_at_sea_is_never_lost() {
    let tiles = |rows: Value, view: Value| {
        let (_, mut input, w, h) = case(
            "",
            rows,
            &[1, 2, 5],
            json!({"mapStyle": "density", "still": true}),
        );
        input["view"] = view;
        // (the map has the same place whatever the values)
        input["text"] = json!({"legend": {"show": false}});
        chart_pack::layout("map", &input, w, h).json()
    };
    let empty = |v: &Value| -> Vec<(f64, f64, f64)> {
        let bands = v["prims"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["t"] == "bands")
            .unwrap();
        assert!(bands["clip"].as_array().unwrap().is_empty());
        let rings = bands["bands"][0]["rings"].as_array().unwrap();
        rings.iter().map(|r| cell_of(&json!({"points": r}))).collect()
    };
    let world = json!([5_000_000, 4_175_000, 720]);
    // over a cell away from Brittany, and in the middle of the Atlantic
    let (coast, ocean) = ((46.5, -10.0), (30.0, -45.0));
    let v = tiles(
        json!([
            [null, coast.0, coast.1, null, null, 5],
            [null, ocean.0, ocean.1, null, null, 7]
        ]),
        world.clone(),
    );
    let marks: Vec<(f64, f64, f64)> = v["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| cell_of(&v["prims"][h["prim"].as_u64().unwrap() as usize]))
        .collect();
    let area: Vec<f64> = v["view"]["area"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_f64().unwrap())
        .collect();
    let far = |m: &(f64, f64, f64), (lat, lon): (f64, f64)| {
        let up = (std::f64::consts::FRAC_PI_4 + lat.to_radians() / 2.0).tan().ln();
        let y = 0.5 - up / (2.0 * std::f64::consts::PI) - v["view"]["y"].as_f64().unwrap() / 1e7;
        let (x, y) = (
            area[0] + area[2] / 2.0 + lon * 2.0,
            area[1] + area[3] / 2.0 + y * 720.0,
        );
        (x - m.0).hypot(y - m.1)
    };
    // the first moved to another cell than its own, the second did not
    let side = marks[0].2 / 0.88 * 2.0 / 3f64.sqrt();
    assert!(
        far(&marks[0], coast) > side && far(&marks[0], coast) < 4.0 * side,
        "{marks:?}"
    );
    assert!(far(&marks[1], ocean) <= side, "{marks:?}");
    let land = empty(&v);
    // which is one of the land's: it is pale when nothing goes to it
    let none = empty(&tiles(json!([[null, ocean.0, ocean.1, null, null, 7]]), world));
    let on = |m: &(f64, f64, f64)| none.iter().any(|l| (l.0 - m.0).hypot(l.1 - m.1) < 0.1);
    assert_eq!([on(&marks[0]), on(&marks[1])], [true, false], "{marks:?}");
    // the coasts and the borders are not drawn under the tiles
    assert!(v["prims"].as_array().unwrap().iter().all(|p| p["t"] != "path"));
    // Tuvalu, that no outline shows
    let (x, y) = (
        720.0 * (178.0 + 180.0) / 360.0,
        v["view"]["area"][1].as_f64().unwrap(),
    );
    assert!(
        land.iter().any(|l| (l.0 - x).abs() < 12.0 && l.1 > y + 150.0),
        "{x}"
    );
}

/// The halo is cut at the coasts, is nowhere without a point, and shows the smallest value.
#[test]
fn a_halo_is_cut_at_the_coasts_and_shows_every_point() {
    let bands = |rows: Value, options: Value| -> Value {
        let (_, mut input, w, h) = case(
            "",
            rows,
            &[1, 2, 5],
            json!({"mapStyle": "density", "densityLook": "halo"}),
        );
        for (k, v) in options.as_object().unwrap() {
            input["options"][k] = v.clone();
        }
        let v = chart_pack::layout("map", &input, w, h).json();
        let l = v["prims"].as_array().unwrap().iter().find(|p| p["t"] == "bands");
        l.cloned().unwrap()
    };
    let wide = |v: &Value| -> f64 {
        let l = v["bands"][0]["rings"].as_array().unwrap();
        l.iter()
            .map(|r| cell_of(&json!({"points": r})).2)
            .fold(0.0, f64::max)
    };
    // one place far above the other: both have an outline of the lowest band
    let two = json!([
        [null, 47.0, 2.5, null, null, 1],
        [null, 52.0, 20.0, null, null, 100_000]
    ]);
    let v = bands(two.clone(), json!({}));
    assert_eq!(v["bands"][0]["rings"].as_array().unwrap().len(), 2);
    assert!(!v["clip"].as_array().unwrap().is_empty());
    let far = bands(two, json!({"haloReach": 80}));
    assert!(wide(&far) > 1.5 * wide(&v), "{} {}", wide(&far), wide(&v));
}

/// The colours are the user's: the ready-made scales, two or three of one's own, by steps or continuous;
/// the legend shows those of the marks.
#[test]
fn the_colours_of_a_density_are_the_users_choice() {
    for look in ["tiles", "dots", "halo"] {
        let drawn = |options: Value| -> (BTreeSet<String>, Vec<String>, usize) {
            let (_, mut input, w, h) = case(
                "",
                points(6000),
                &[1, 2, 5],
                json!({"mapStyle": "density", "densityLook": look, "still": true}),
            );
            for (k, v) in options.as_object().unwrap() {
                input["options"][k] = v.clone();
            }
            let v = chart_pack::layout("map", &input, w, h).json();
            let prims = v["prims"].as_array().unwrap();
            let fill = |p: &Value| p["fill"].as_str().unwrap().to_string();
            let marks = if look == "halo" {
                let b = prims.iter().find(|p| p["t"] == "bands").unwrap();
                b["bands"].as_array().unwrap().iter().map(fill).collect()
            } else {
                let hits = v["hits"].as_array().unwrap().iter();
                hits.map(|h| {
                    fill(&prims[h["more"][0].as_u64().unwrap_or(h["prim"].as_u64().unwrap()) as usize])
                })
                .collect()
            };
            let key = prims
                .iter()
                .filter(|p| p["t"] == "rect" && p["w"].as_f64().unwrap() < 20.0);
            let texts = prims.iter().filter(|p| p["t"] == "text").count();
            (marks, key.map(fill).collect(), texts)
        };
        let (marks, key, texts) = drawn(json!({}));
        assert!(
            marks.len() > 9 && key.len() > 3 && key.len() == texts,
            "{look}: {key:?}"
        );
        let mut seen = BTreeSet::new();
        for ramp in ["theme", "two", "warm", "safe"] {
            assert!(
                seen.insert(drawn(json!({"densityRamp": ramp})).1),
                "{look} {ramp}"
            );
        }
        // a colour that is nearly black still has as many shades
        assert_eq!(
            drawn(json!({"markColor": "#101010"}))
                .1
                .iter()
                .collect::<BTreeSet<_>>()
                .len(),
            key.len(),
            "{look}"
        );
        let own = json!({"densityLow": "#00FF00", "densityHigh": "#FF0000", "densitySteps": 3});
        let (marks, key, _) = drawn(own.clone());
        assert_eq!(key, ["#00FF00", "#808000", "#FF0000"], "{look}");
        assert_eq!(marks, key.into_iter().collect(), "{look}");
        let mut own = own;
        own["densityMiddle"] = json!("#0000FF");
        assert_eq!(drawn(own).1, ["#00FF00", "#0000FF", "#FF0000"], "{look}");
    }
}

/// A name stands by its own bubble where a side of it allows: Turin's was nearer to Lyon's. Where
/// bubbles are on one another it is still written.
#[test]
fn a_name_is_nearer_to_its_own_bubble_than_to_any_other() {
    let input = near_bubbles();
    let v = chart_pack::layout("map", &input, 324.0, 300.0).json();
    let prims = v["prims"].as_array().unwrap();
    let rows = input["rows"].as_array().unwrap();
    let num = |p: &Value, k: &str| p[k].as_f64().unwrap();
    // each bubble by the name of its row
    let discs: Vec<(&str, f64, f64, f64)> = v["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| {
            let p = &prims[h["prim"].as_u64()? as usize];
            let row = &rows[h["rows"][0].as_u64()? as usize];
            Some((row[0].as_str()?, num(p, "cx"), num(p, "cy"), num(p, "r")))
        })
        .collect();
    assert_eq!(discs.len(), 7);
    let mut named = Vec::new();
    for t in prims.iter().filter(|p| p["t"] == "text") {
        let Some(own) = discs.iter().find(|d| Some(d.0) == t["text"].as_str()) else {
            continue;
        };
        let (x, y) = (num(t, "x"), num(t, "y"));
        // the end of the name nearest to its bubble
        let out = |d: &(&str, f64, f64, f64)| (x - d.1).hypot(y - d.2) - d.3;
        let sure = discs.iter().all(|d| d.0 == own.0 || out(own) <= out(d));
        named.push((own.0, sure));
    }
    for city in ["Turin", "Lyon", "Milan", "Marseille"] {
        assert!(named.contains(&(city, true)), "{city}: {named:?}");
    }
}

/// On a dark land under a light theme (and the other way round), names read on it, and the scale
/// goes from the land's colour to the one furthest from it.
#[test]
fn a_land_of_ones_own_colour_has_the_inks_that_read_on_it() {
    use bicraft_render::look::contrast;
    let all = cases();
    for (name, land) in [
        ("night_light", "#14232E"),
        ("night_areas", "#14232E"),
        ("day_light", "#F4F1E8"),
        ("day_areas", "#F4F1E8"),
    ] {
        let (_, input, w, h) = all.iter().find(|c| c.0 == name).unwrap();
        let v = chart_pack::layout("map", input, *w, *h).json();
        let prims = v["prims"].as_array().unwrap();
        for t in prims.iter().filter(|p| p["halo"].is_string()) {
            let ink = t["fill"].as_str().unwrap();
            assert!(contrast(ink, land) >= 4.5, "{name}: {t}");
            assert!(contrast(ink, t["halo"].as_str().unwrap()) >= 4.5, "{name}: {t}");
        }
        if name.ends_with("areas") {
            // (Japan's value is the greatest drawn, Canada's among the least)
            let mut by_value: Vec<(f64, &str)> = v["hits"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|h| {
                    let p = &prims[h["prim"].as_u64()? as usize];
                    Some((h["value"].as_f64()?, p["fill"].as_str()?))
                })
                .collect();
            by_value.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (least, most) = (by_value[0].1, by_value[by_value.len() - 1].1);
            assert!(
                contrast(most, land) > contrast(least, land),
                "{name}: {least} to {most}"
            );
        }
    }
}

/// A name several regions have, and a department's number alone, are told apart from a name nobody
/// knows.
/// Outlines of one's own take the place of countries: the view is theirs, a location is found by any of
/// their names, an area inside another is seen over it, and a country is no longer found.
#[test]
fn outlines_of_ones_own_are_drawn_and_named() {
    let all = cases();
    let of = |name: &str| {
        let (_, input, w, h) = all.iter().find(|c| c.0 == name).unwrap();
        chart_pack::layout("map", input, *w, *h)
    };
    let out = of("own_areas");
    let note = out.cuts.note().unwrap();
    assert!(note.contains("Places not found: 1 (France)"), "{note}");
    let marks: Vec<&Value> = out.hits.iter().filter(|h| h.get("rows").is_some()).collect();
    assert_eq!(marks.len(), 3);
    // (the box of each area, by its row)
    let boxes: Vec<[f64; 4]> = (0..3)
        .map(|row| {
            let m = marks.iter().find(|h| h["rows"] == json!([row])).unwrap();
            let p = m["prim"].as_u64().unwrap() as usize;
            let Prim::Poly { points, .. } = &out.prims[p] else {
                panic!("no area: {m}");
            };
            points
                .iter()
                .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| {
                    [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
                })
        })
        .collect();
    let (north, south, inside) = (boxes[0], boxes[1], boxes[2]);
    assert!(north[2] - north[0] > 200.0, "the view is not theirs: {north:?}");
    assert!(north[1] < south[1]);
    assert!(inside[0] > north[0] && inside[2] < north[2] && inside[1] > north[1]);
    let prim = |row: i32| marks.iter().find(|h| h["rows"] == json!([row])).unwrap()["prim"].as_u64();
    assert!(prim(2) > prim(0), "the area inside is under the other");
    assert_eq!(
        of("own_light")
            .hits
            .iter()
            .filter(|h| h.get("rows").is_some())
            .count(),
        3
    );
}

/// An author gives a BIcraft Map the areas of a file: they are drawn, kept with the report, and leave with
/// `remove`.
#[test]
fn a_report_takes_outlines_of_ones_own_from_a_file() {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [Area = text, Amount = Int64.Type], {{\"Z1\", 5}, {\"Z2\", 7}, {\"Z9\", 1}})"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftMap", "x": 10, "y": 10, "width": 600, "height": 340,
            "fields": [{"role": "location", "field": "T[Area]"}, {"role": "value", "field": "[Total]"}]}),
    )["visual"]
        .clone();
    let note = |s: &mut Session| {
        let r = s
            .execute("report.render", &json!({"page": page, "system_fonts": false}))
            .unwrap();
        r["pages"][0]["visuals"].to_string()
    };
    assert!(note(&mut s).contains("Places not found: 3"));
    let square = |id: &str, x: f64| {
        json!({"type": "Feature", "id": id, "properties": {"label": format!("Zone {id}")}, "geometry": {"type": "Polygon",
            "coordinates": [[[x, 45.0], [x + 0.5, 45.0], [x + 0.5, 45.5], [x, 45.5], [x, 45.0]]]}})
    };
    let file = json!({"type": "FeatureCollection", "features": [square("Z1", 4.0), square("Z2", 4.5)]});
    let r = run(
        &mut s,
        "shape_map.set_map",
        json!({"page": page, "visual": v, "data": file.to_string(), "key": "id"}),
    );
    assert_eq!((&r["shapes"], &r["changed"]), (&json!(2), &json!(true)));
    assert_eq!(r["matching"]["unmatched"], json!(["Z9"]), "{r:#}");
    assert!(note(&mut s).contains("Places not found: 1 (Z9)"));
    let dir = TempDir::new("map-outlines");
    let path = dir.join("shop.pbix");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert!(note(&mut again).contains("Places not found: 1 (Z9)"));
    run(
        &mut s,
        "shape_map.set_map",
        json!({"page": page, "visual": v, "remove": true}),
    );
    assert!(note(&mut s).contains("Places not found: 3"));
}

/// The country and the region above a location, as a hierarchy's upper levels, tell its namesakes apart.
#[test]
fn the_fields_above_a_location_say_which_place_it_is() {
    let bubbles = |input: &Value| {
        let out = chart_pack::layout("map", input, 720.0, 440.0);
        let marks = out.hits.iter().filter(|h| h.get("rows").is_some()).count();
        (marks, out.cuts.note())
    };
    assert_eq!(bubbles(&springfields(true)), (6, None));
    let (marks, note) = bubbles(&springfields(false));
    assert!(marks < 4, "{marks}");
    let note = note.unwrap();
    assert!(note.contains("(Punjab)") && note.contains("(33)"), "{note}");
}

#[test]
fn a_namesake_and_a_number_alone_say_what_is_missing() {
    let all = cases();
    let (_, input, w, h) = all.iter().find(|c| c.0 == "namesakes").unwrap();
    let note = chart_pack::layout("map", input, *w, *h).cuts.note().unwrap();
    assert!(
        note.contains("Several places of this name, add the country: 1 (Punjab)"),
        "{note}"
    );
    assert!(note.contains("Numbers alone, add the country: 1 (33)"), "{note}");
    assert!(note.contains("Places not found: 2 (Lyon, Lemuria)"), "{note}");
}

/// Russia's two halves overlap at the 180th meridian on the map nobody has set: no line of the sea
/// shows between them.
#[test]
fn no_line_shows_where_a_land_is_cut_at_the_180th_meridian() {
    let all = cases();
    let (_, input, w, h) = all.iter().find(|c| c.0 == "view_antimeridian").unwrap();
    let out = chart_pack::layout("map", input, *w, *h);
    let v = out.json();
    let view = out.view.unwrap();
    // the meridian on the page, and the latitudes of Chukotka
    let (cx, cy) = (
        view.area[0] + view.area[2] / 2.0,
        view.area[1] + view.area[3] / 2.0,
    );
    let unit = chart_pack::map::UNIT;
    let at = cx + (1.0 - view.x / unit) * view.side;
    let y = cy + (0.2466 - view.y / unit) * view.side;
    assert!(at > view.area[0] && at < view.area[0] + view.area[2], "{at}");
    // how many lands hold a place of that latitude
    let over = |x: f64| {
        let holds = |p: &&Value| {
            let Some(l) = p["points"].as_array().filter(|_| p["t"] == "poly") else {
                return false;
            };
            let l: Vec<(f64, f64)> = l
                .iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect();
            l.iter()
                .zip(l.iter().cycle().skip(1))
                .filter(|(a, b)| (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0)
                .count()
                % 2
                == 1
        };
        v["prims"].as_array().unwrap().iter().filter(holds).count()
    };
    assert_eq!((over(at - 5.0), over(at + 5.0)), (1, 1), "land on both sides");
    // the two halves are over one another at the meridian itself
    assert_eq!((over(at - 0.3), over(at + 0.3)), (2, 2));
}

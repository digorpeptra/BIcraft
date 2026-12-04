//! Insert › Icons (G147, `icons.rs`, `docs/formats/icons.md`): `icon.add` inserts a Lucide icon
//! as an image visual whose recoloured SVG is a registered resource, a theme colour resolved
//! under the report's theme; the PBIP and PBIX round trips keep it; bad parameters change
//! nothing; `icon.search` finds icons by English and French words.

use bicraft_report::{Report, Visual};
use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn fails(s: &mut Session, id: &str, params: Value) -> String {
    let before = s.report.clone();
    let dirty = s.report_dirty;
    let err = s
        .execute(id, &params)
        .expect_err(&format!("{id} {params} should fail"));
    assert_eq!(s.report, before, "{id} changed the report although it failed");
    assert_eq!(s.report_dirty, dirty);
    err
}

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn report(s: &Session) -> &Report {
    s.report.as_ref().unwrap()
}

fn find<'a>(r: &'a Report, name: &str) -> &'a Visual {
    r.pages
        .iter()
        .flat_map(|p| &p.visuals)
        .find(|v| v.name == name)
        .unwrap_or_else(|| panic!("no visual {name}"))
}

/// The SVG text of resource item `item`.
fn svg_of(r: &Report, item: &str) -> String {
    let path = format!("StaticResources/RegisteredResources/{item}");
    let res = r
        .resources
        .iter()
        .find(|x| x.path == path)
        .unwrap_or_else(|| panic!("no {path}: {:?}", r.resources));
    String::from_utf8(res.bytes.clone()).unwrap()
}

#[test]
fn an_icon_is_a_recoloured_svg_image_that_round_trips() {
    let mut s = session();
    let main = page(&s);
    let out = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "house", "color": "#118dff", "size": 48, "x": 10, "y": 20}),
    );
    assert_eq!(out["icon"], "house");
    assert_eq!(out["color"], "#118DFF");
    assert_eq!(out["position"]["width"], 48.0);
    let name = out["visual"].as_str().unwrap().to_string();
    let item = out["resource"].as_str().unwrap().to_string();
    assert!(item.starts_with("house") && item.ends_with(".svg"), "{item}");
    let r = report(&s);
    let svg = svg_of(r, &item);
    assert!(
        svg.contains("stroke=\"#118DFF\"") && !svg.contains("currentColor"),
        "{svg}"
    );
    assert!(
        svg.contains("width=\"48\"") && svg.contains("height=\"48\""),
        "{svg}"
    );
    let v = find(r, &name);
    assert_eq!(v.visual_type.as_deref(), Some("image"));
    assert_eq!(
        v.visual_extra["objects"]["general"][0]["properties"]["imageUrl"]["expr"]["ResourcePackageItem"]["ItemName"],
        json!(item)
    );
    assert_eq!(
        v.visual_extra["objects"]["imageScaling"][0]["properties"]["imageScalingType"],
        json!({"expr": {"Literal": {"Value": "'Fit'"}}})
    );
    assert_eq!(
        v.visual_extra["visualContainerObjects"]["general"][0]["properties"]["altText"],
        json!({"expr": {"Literal": {"Value": "'house'"}}})
    );
    let objects = v.visual_extra.clone();
    let dir = TempDir::new("engine-icons");
    for file in ["Shop.pbip", "Shop.pbix"] {
        run(&mut s, "file.save_as", json!({"path": dir.join(file)}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": dir.join(file)}));
        let r = report(&back);
        assert_eq!(svg_of(r, &item), svg, "{file}: the SVG is kept byte for byte");
        let v = find(r, &name);
        assert_eq!(v.visual_extra["objects"], objects["objects"], "{file}");
        assert_eq!(
            v.visual_extra["visualContainerObjects"], objects["visualContainerObjects"],
            "{file}"
        );
        let checked = run(&mut back, "report.validate", json!({}));
        assert_eq!(checked["error_count"], 0, "{file}: {checked:#}");
    }
    assert!(
        dir.join("Shop.Report/StaticResources/RegisteredResources")
            .join(&item)
            .is_file()
    );
}

#[test]
fn a_theme_colour_is_resolved_under_the_report_theme() {
    let mut s = session();
    let main = page(&s);
    run(
        &mut s,
        "theme.set_colors",
        json!({"data_colors": ["#AA3300", "#0055CC"], "foreground": "#102030"}),
    );
    let out = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "chart-column", "theme_color": 3, "stroke_width": 1.5}),
    );
    assert_eq!(out["color"], "#0055CC", "colour 3 is the second data colour");
    let svg = svg_of(report(&s), out["resource"].as_str().unwrap());
    assert!(
        svg.contains("#0055CC") && svg.contains("stroke-width=\"1.5\""),
        "{svg}"
    );
    // no colour: the theme's foreground; the default size
    let out = run(&mut s, "icon.add", json!({"page": main, "icon": "HOME"}));
    assert_eq!(out["icon"], "house", "a former name finds the icon");
    assert_eq!(out["color"], "#102030");
    assert_eq!(out["position"]["width"], 64.0);
}

#[test]
fn bad_icon_parameters_change_nothing() {
    let mut s = session();
    let main = page(&s);
    let e = fails(&mut s, "icon.add", json!({"page": main, "icon": "hous"}));
    assert!(e.contains("close matches") && e.contains("house"), "{e}");
    for p in [
        json!({"page": main, "icon": ""}),
        json!({"page": main, "icon": "house", "color": "blue"}),
        json!({"page": main, "icon": "house", "color": "#112233", "theme_color": 2}),
        json!({"page": main, "icon": "house", "theme_color": -1}),
        json!({"page": main, "icon": "house", "theme_color": 999}),
        json!({"page": main, "icon": "house", "stroke_width": 0}),
        json!({"page": main, "icon": "house", "size": 0}),
        json!({"page": main, "icon": "house", "alt_text": "x".repeat(2000)}),
        json!({"page": "nowhere", "icon": "house"}),
    ] {
        fails(&mut s, "icon.add", p);
    }
}

#[test]
fn icon_search_finds_english_and_french_words() {
    let mut s = session();
    let names = |v: &Value| -> Vec<String> {
        v["icons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap().to_string())
            .collect()
    };
    let en = run(&mut s, "icon.search", json!({"query": "house"}));
    assert_eq!(names(&en).first().map(String::as_str), Some("house"));
    let fr = run(&mut s, "icon.search", json!({"query": "maison", "limit": 500}));
    assert!(names(&fr).contains(&"house".to_string()), "{fr}");
    let fr = run(
        &mut s,
        "icon.search",
        json!({"query": "flèche droite", "limit": 500}),
    );
    assert!(names(&fr).contains(&"arrow-right".to_string()), "{fr}");
    let all = run(&mut s, "icon.search", json!({"limit": 3}));
    assert_eq!(names(&all).len(), 3);
    assert!(all["total"].as_u64().unwrap() > 1000);
    assert!(s.execute("icon.search", &json!({"limit": 0})).is_err());
}

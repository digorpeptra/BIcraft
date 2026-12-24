//! Insert › Icons (G147, `icons.rs`, `docs/formats/icons.md`): `icon.add` inserts a Lucide icon
//! as an image visual whose recoloured SVG is a registered resource, a theme colour resolved
//! under the report's theme; the PBIP and PBIX round trips keep it; bad parameters change
//! nothing; `icon.set` changes an inserted icon in place and a theme change recolours the icons in
//! a theme colour; `icon.search` finds icons by English and French words.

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
fn an_inserted_icon_is_changed_in_place() {
    let mut s = session();
    let main = page(&s);
    let out = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "house", "color": "#118DFF", "stroke_width": 1.5, "x": 30, "y": 40}),
    );
    let (visual, first) = (
        out["visual"].clone(),
        out["resource"].as_str().unwrap().to_string(),
    );
    let name = visual.as_str().unwrap();
    let place = find(report(&s), name).position;
    // the colour alone: the drawing and the line width stay
    let set = run(
        &mut s,
        "icon.set",
        json!({"page": main, "visual": visual, "color": "#AA3300"}),
    );
    assert_eq!(
        (&set["icon"], &set["stroke_width"]),
        (&json!("house"), &json!(1.5))
    );
    let svg = svg_of(report(&s), set["resource"].as_str().unwrap());
    assert!(
        svg.contains("stroke=\"#AA3300\"") && svg.contains("stroke-width=\"1.5\""),
        "{svg}"
    );
    assert_eq!(find(report(&s), name).position, place);
    // the image nothing shows any more is gone
    assert!(
        !report(&s).resources.iter().any(|r| r.path.ends_with(&first)),
        "{:?}",
        report(&s).resources
    );
    // another drawing: its name replaces the default alt text
    run(
        &mut s,
        "icon.set",
        json!({"page": main, "visual": visual, "icon": "arrow-right"}),
    );
    let alt = |s: &Session| {
        find(report(s), name).visual_extra["visualContainerObjects"]["general"][0]["properties"]["altText"]
            ["expr"]["Literal"]["Value"]
            .clone()
    };
    assert_eq!(alt(&s), "'arrow right'");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(alt(&s), "'house'");
    // the author's own alt text stays
    let out = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "house", "alt_text": "Our shops"}),
    );
    run(
        &mut s,
        "icon.set",
        json!({"page": main, "visual": out["visual"], "icon": "store"}),
    );
    let own = find(report(&s), out["visual"].as_str().unwrap());
    assert!(
        own.visual_extra["visualContainerObjects"]
            .to_string()
            .contains("Our shops")
    );
}

#[test]
fn an_icon_in_a_theme_colour_follows_the_theme() {
    let mut s = session();
    let main = page(&s);
    let theme = |s: &mut Session, second: &str| {
        run(
            s,
            "theme.set_colors",
            json!({"data_colors": ["#AA3300", second], "foreground": "#102030"}),
        )
    };
    theme(&mut s, "#0055CC");
    let themed = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "house", "theme_color": 3}),
    );
    let fixed = run(
        &mut s,
        "icon.add",
        json!({"page": main, "icon": "house", "color": "#0055CC"}),
    );
    let shown = |s: &Session, v: &Value| {
        let v = find(report(s), v["visual"].as_str().unwrap());
        let item =
            v.visual_extra["objects"]["general"][0]["properties"]["imageUrl"]["expr"]["ResourcePackageItem"]
                ["ItemName"]
                .as_str()
                .unwrap();
        svg_of(report(s), item)
    };
    let dir = TempDir::new("engine-icons-theme");
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbix")}));
    theme(&mut s, "#00AA44");
    assert!(shown(&s, &themed).contains("stroke=\"#00AA44\""));
    assert!(
        shown(&s, &fixed).contains("stroke=\"#0055CC\""),
        "a hex colour stays"
    );
    // the theme's undo step takes the icon back with it
    run(&mut s, "edit.undo", json!({}));
    assert!(shown(&s, &themed).contains("stroke=\"#0055CC\""));
    run(&mut s, "edit.redo", json!({}));
    // saved over the file that held the old colour, and still following once opened again
    run(&mut s, "file.save", json!({}));
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbip")}));
    for file in ["Shop.pbix", "Shop.pbip"] {
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": dir.join(file)}));
        assert!(shown(&back, &themed).contains("stroke=\"#00AA44\""), "{file}");
        theme(&mut back, "#7700AA");
        assert!(shown(&back, &themed).contains("stroke=\"#7700AA\""), "{file}");
    }
}

#[test]
fn icon_set_refuses_what_is_no_icon() {
    let mut s = session();
    let main = page(&s);
    let svg = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0IiBoZWlnaHQ9IjQiPjxyZWN0IHdpZHRoPSI0IiBoZWlnaHQ9IjQiLz48L3N2Zz4=";
    let image = run(&mut s, "image.add", json!({"page": main, "data": svg}));
    let icon = run(&mut s, "icon.add", json!({"page": main, "icon": "house"}));
    let e = fails(
        &mut s,
        "icon.set",
        json!({"page": main, "visual": image["visual"], "color": "#112233"}),
    );
    assert!(e.contains("not an icon"), "{e}");
    for change in [
        json!({}),
        json!({"icon": "hous"}),
        json!({"color": "blue"}),
        json!({"color": "#112233", "theme_color": 2}),
        json!({"stroke_width": 0}),
    ] {
        let mut p = json!({"page": main, "visual": icon["visual"]});
        p.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        fails(&mut s, "icon.set", p);
    }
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

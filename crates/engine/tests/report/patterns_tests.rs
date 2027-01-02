//! An image of one's own as a fill and as a ground (docs/formats/visual-identity.md "An image of one's
//! own"): kept once in the report, named by the visuals, taken along by a copy, a file, a theme and a saved
//! report, laid once over a page; and the packaged visuals in Chromium beside the renderer.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

pub(crate) fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

pub(crate) fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let rows: Vec<Value> = ["North", "South", "East", "West", "Centre"]
        .iter()
        .enumerate()
        .flat_map(|(i, r)| {
            ["Tea", "Coffee", "Cocoa"].map(|k| json!([r, k, 20 + (i * 17 + k.len() * 13) % 40]))
        })
        .collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Sales", "columns": [{"name": "Region", "type": "text"}, {"name": "Kind", "type": "text"},
            {"name": "Amount", "type": "whole"}], "rows": rows}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

pub(crate) fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

pub(crate) fn add(s: &mut Session, visual_type: &str, x: i32) -> String {
    let page = page(s);
    let mut fields = vec![
        json!({"role": "category", "field": "Sales[Region]"}),
        json!({"role": "value", "field": "[Total]"}),
    ];
    if visual_type.contains("Marimekko") {
        fields.push(json!({"role": "series", "field": "Sales[Kind]"}));
    }
    let out = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": visual_type, "x": x, "y": 0, "width": 600, "height": 400,
            "fields": fields, "force": true}),
    );
    out["visual"].as_str().unwrap().to_string()
}

const RING: &str = "bicraftRing3A7C5E9B1D8F2A6C4E0B7D";

/// An SVG file of a leaf in `color`, `name`.svg.
pub(crate) fn leaf(dir: &TempDir, name: &str, color: &str) -> PathBuf {
    let path = dir.join(format!("{name}.svg"));
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='30'><path d='M4 26 C4 8 20 2 36 4 C34 20 24 28 4 26 Z' fill='{color}'/></svg>"
    );
    std::fs::write(&path, svg).unwrap();
    path
}

fn fill(s: &mut Session, visual: &str, name: &str, file: Option<&Path>) -> Value {
    let page = page(s);
    let mut p = json!({"page": page, "visual": visual, "objects": [
        {"object": "idFills", "property": "kind", "value": "image"},
        {"object": "idFills", "property": "image1", "value": name}]});
    if let Some(f) = file {
        p["images"] = json!([f]);
    }
    run(s, "visual.format", p)
}

/// How many times the report holds an image's text.
fn copies(s: &Session) -> usize {
    let r = s.report.as_ref().unwrap();
    let in_files: usize = r
        .resources
        .iter()
        .map(|f| {
            String::from_utf8_lossy(&f.bytes)
                .matches("data:image/png;name=")
                .count()
        })
        .sum();
    in_files + format!("{:?}", r.pages).matches("data:image/png;name=").count()
}

/// The identities of the visuals the renderer gets.
pub(crate) fn drawn(s: &mut Session) -> Vec<Value> {
    let snap = s.snapshot();
    let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
    l.into_iter().map(|v| v["identity"].clone()).collect()
}

#[test]
fn an_image_is_kept_once_however_many_visuals_name_it() {
    let dir = TempDir::new("patterns-once");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let (a, b) = (add(&mut s, RING, 0), add(&mut s, RING, 620));
    let before = s.report.clone();
    let out = fill(&mut s, &a, "leaf", Some(&file));
    assert_eq!(out["images"][0]["name"], "leaf", "{out}");
    assert!(out["images"][0]["bytes"].as_u64().unwrap() > 100);
    // the same file again, by the name of the file
    fill(&mut s, &b, "leaf.svg", Some(&file));
    assert_eq!(copies(&s), 1);
    let ids = drawn(&mut s);
    for id in &ids {
        assert_eq!(id["fills"]["image1"], "leaf");
        assert!(id["images"]["leaf"]["w"].as_u64().unwrap() > 40, "{id}");
    }
    assert_eq!(ids[0]["images"], ids[1]["images"]);
    assert_eq!(
        s.snapshot_assets()
            .iter()
            .filter(|a| Some(a.id.as_str()) == ids[0]["images"]["leaf"]["id"].as_str())
            .count(),
        1
    );
    let listed = run(&mut s, "identity.list", json!({}))["images"].clone();
    assert!(
        listed[0]["used"] == true && listed.as_array().unwrap().len() == 1,
        "{listed}"
    );
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.report, before);
}

#[test]
fn a_name_without_an_image_and_a_broken_file_change_nothing() {
    let dir = TempDir::new("patterns-refused");
    let bad = dir.join("bad.png");
    std::fs::write(&bad, b"\x89PNG\r\n\x1a\nnothing").unwrap();
    let good = leaf(&dir, "good", "#000000");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let page = page(&s);
    let before = s.report.clone();
    let object = |name: &str| json!([{"object": "idFills", "property": "image1", "value": name}]);
    for (p, why) in [
        (
            json!({"page": page, "visual": v, "objects": object("nobody")}),
            "no image `nobody`",
        ),
        (
            json!({"page": page, "visual": v, "objects": object("bad"), "images": [bad]}),
            "cannot be read",
        ),
        (
            json!({"page": page, "visual": v, "objects": object("x"), "images": ["/nowhere/x.png"]}),
            "cannot read",
        ),
        // the file is read, then the command fails: the image does not stay either
        (
            json!({"page": page, "visual": "gone", "objects": object("good"), "images": [good]}),
            "gone",
        ),
    ] {
        let e = s.execute("visual.format", &p).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
        assert_eq!(s.report, before, "{why}");
    }
    let e = s
        .execute(
            "identity.apply",
            &json!({"settings": {"ground": {"image": "nobody"}}}),
        )
        .unwrap_err();
    assert!(e.contains("no image `nobody`"), "{e}");
}

/// Eight images at most: a ninth takes the place of one nothing uses, and is refused when all are.
#[test]
fn the_report_keeps_eight_images() {
    let dir = TempDir::new("patterns-eight");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    for i in 0..10 {
        let f = leaf(&dir, &format!("l{i}"), &format!("#0000{:02X}", i * 20));
        fill(&mut s, &v, &format!("l{i}"), Some(&f));
    }
    assert_eq!(copies(&s), 8);
    assert!(drawn(&mut s)[0]["images"]["l9"]["h"].is_number());
    for i in 0..2 {
        let settings = json!({"fills": {"kind": "image", "image1": format!("l{}", 2 + i * 4), "image2": format!("l{}", 3 + i * 4),
            "image3": format!("l{}", 4 + i * 4), "image4": format!("l{}", 5 + i * 4)}});
        run(
            &mut s,
            "identity.save",
            json!({"name": format!("Set {i}"), "settings": settings}),
        );
    }
    let f = leaf(&dir, "one more", "#FF0000");
    let p = json!({"page": page(&s), "visual": v, "images": [f], "objects": []});
    let e = s.execute("visual.format", &p).unwrap_err();
    assert!(e.contains("8 images") && e.contains("all in use"), "{e}");
}

#[test]
fn an_image_follows_an_identity_a_copy_a_file_a_theme_and_a_saved_report() {
    let dir = TempDir::new("patterns-follow");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let settings = json!({"fills": {"kind": "image", "image1": "leaf", "imageRepeat": "mirror"}, "ground": {"image": "leaf", "imageOpacity": 20}});
    run(
        &mut s,
        "identity.save",
        json!({"name": "Leaves", "settings": {"names": {"size": 11}}}),
    );
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Leafy", "settings": settings, "images": [file]}),
    );
    let whole = drawn(&mut s)[0].clone();
    assert!(
        whole["images"]["leaf"].is_object() && whole["ground"]["imageOpacity"] == 20.0,
        "{whole}"
    );
    assert_eq!(copies(&s), 1);
    // a new visual has it; another identity and the plain look leave the image at hand
    add(&mut s, RING, 620);
    assert_eq!(drawn(&mut s)[1], whole);
    let at = page(&s);
    run(
        &mut s,
        "identity.save",
        json!({"name": "Kept", "page": at, "visual": v}),
    );
    run(&mut s, "identity.apply", json!({"name": "Night"}));
    run(&mut s, "identity.apply", json!({"name": "Plain"}));
    run(&mut s, "identity.apply", json!({"name": "Kept"}));
    assert_eq!(drawn(&mut s)[0], whole);
    // a file of the identity
    let to = dir.join("kept.json");
    run(&mut s, "identity.export", json!({"name": "Kept", "path": to}));
    let mut other = session();
    add(&mut other, RING, 0);
    run(&mut other, "identity.import", json!({"path": to}));
    run(&mut other, "identity.apply", json!({"name": "Kept"}));
    assert_eq!(drawn(&mut other)[0], whole);
    // a theme
    let theme = dir.join("theme.json");
    run(&mut s, "theme.export", json!({"path": theme}));
    let mut third = session();
    add(&mut third, RING, 0);
    run(&mut third, "theme.import", json!({"path": theme}));
    assert_eq!(drawn(&mut third)[0], whole);
    // a copy of a visual that names it itself, beside another image of the same name
    fill(&mut s, &v, "leaf", None);
    let from = page(&s);
    let clip = run(&mut s, "visual.copy", json!({"page": from, "visual": v}))["clip"].clone();
    let mut fourth = session();
    let own = add(&mut fourth, RING, 0);
    std::fs::create_dir(dir.join("b")).unwrap();
    let red = dir.join("b/leaf.svg");
    std::fs::copy(leaf(&dir, "red", "#FF0000"), &red).unwrap();
    fill(&mut fourth, &own, "leaf", Some(&red));
    let at = page(&fourth);
    run(&mut fourth, "visual.paste", json!({"page": at, "clip": clip}));
    let ids = drawn(&mut fourth);
    assert_eq!(
        (&ids[0]["fills"]["image1"], &ids[1]["fills"]["image1"]),
        (&json!("leaf"), &json!("leaf 2"))
    );
    assert_eq!(ids[1]["images"]["leaf 2"], whole["images"]["leaf"]);
    // a theme put over the report leaves it the images its visuals name
    run(&mut fourth, "theme.set", json!({"theme": {"name": "Bare"}}));
    assert_eq!(drawn(&mut fourth), ids);
    for name in ["r.pbix", "r.pbip"] {
        let path = dir.join(name);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut again = Session::new();
        run(&mut again, "file.open", json!({"path": path}));
        assert_eq!(drawn(&mut again)[0]["images"], whole["images"], "{name}");
    }
}

/// An identity put over another takes back what the one before wrote in the theme, not the images added since.
#[test]
fn another_identity_leaves_the_images_at_hand() {
    let dir = TempDir::new("patterns-another");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    run(&mut s, "identity.apply", json!({"name": "Press"}));
    fill(&mut s, &v, "leaf", Some(&file));
    for name in ["Night", "Plain"] {
        run(&mut s, "identity.apply", json!({"name": name}));
        let kept = run(&mut s, "identity.list", json!({}))["images"].clone();
        assert_eq!(kept[0]["name"], "leaf", "{name}: {kept}");
    }
}

/// A redacted copy keeps pictures and says where: an image in the theme is one of them.
#[test]
fn a_redacted_copy_says_it_holds_an_image() {
    let dir = TempDir::new("patterns-redacted");
    let file = leaf(&dir, "logo", "#117568");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let (from, to) = (dir.join("in.pbix"), dir.join("out.pbix"));
    let told = |s: &mut Session| {
        run(s, "file.save_as", json!({"path": from, "overwrite": true}));
        let out = run(
            s,
            "file.redact",
            json!({"path": from, "out": to, "overwrite": true}),
        );
        out.to_string().contains("a picture is kept as it is")
    };
    assert!(!told(&mut s));
    fill(&mut s, &v, "logo", Some(&file));
    assert!(told(&mut s));
}

#[test]
fn a_page_takes_one_picture_of_the_mosaic() {
    let dir = TempDir::new("patterns-page");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let at = page(&s);
    let p = json!({"page": at, "background_image_path": file, "background_mosaic": {"repeat": "bricks", "size": 80, "opacity": 40}});
    run(&mut s, "page.format", p);
    let r = s.report.as_ref().unwrap();
    let background = &r.pages[0].extra["objects"]["background"][0]["properties"]["image"]["image"];
    assert_eq!(background["scaling"]["expr"]["Literal"]["Value"], "'Fit'");
    let name = background["url"]["expr"]["ResourcePackageItem"]["ItemName"]
        .as_str()
        .unwrap();
    assert!(name.ends_with(".png"), "{name}");
    let png = &r.resources.iter().find(|f| f.path.ends_with(name)).unwrap().bytes;
    let size = bicraft_render::image_size(png).unwrap();
    assert!(
        size.0 >= 1280.0 && (size.0 / size.1 - 1280.0 / 720.0).abs() < 0.01,
        "{size:?}"
    );
    for (m, why) in [
        (json!({"repeat": "often"}), "`repeat` is not"),
        (json!({"ink": "red"}), "`ink` is not"),
        (json!([1]), "`background_mosaic` is"),
    ] {
        let p = json!({"page": at, "background_image_path": file, "background_mosaic": m});
        let e = s.execute("page.format", &p).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    let e = s
        .execute(
            "page.format",
            &json!({"page": at, "background_image": null, "background_mosaic": {}}),
        )
        .unwrap_err();
    assert!(e.contains("give it in"), "{e}");
}

/// The background of the first page: its picture, its size there and how the page's window says it is laid.
fn ground(s: &mut Session) -> (Vec<u8>, (f32, f32), Value) {
    let snap = s.snapshot();
    let laid = snap["report"]["pages"][0]["background_image"]["laid"].clone();
    let r = s.report.as_ref().unwrap();
    let i = &r.pages[0].extra["objects"]["background"][0]["properties"]["image"]["image"];
    let name = i["url"]["expr"]["ResourcePackageItem"]["ItemName"]
        .as_str()
        .unwrap();
    let all: Vec<_> = r
        .resources
        .iter()
        .filter(|f| f.path.contains("RegisteredResources"))
        .collect();
    let images = all
        .iter()
        .filter(|f| f.path.ends_with(".png") || f.path.ends_with(".svg"));
    assert_eq!(images.count(), 1, "the picture before is not left in the file");
    let png = all.iter().find(|f| f.path.ends_with(name)).unwrap().bytes.clone();
    let size = bicraft_render::image_size(&png).unwrap();
    (png, size, laid)
}

/// A page made larger, by its format or by a plan, lays its mosaic again over its new size; the settings are
/// those the window shows, can be changed without the image, and taken away.
#[test]
fn a_mosaic_follows_the_size_of_its_page() {
    let dir = TempDir::new("patterns-relaid");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let at = page(&s);
    let m = json!({"repeat": "bricks", "size": 80});
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_image_path": file, "background_mosaic": m}),
    );
    assert_eq!(ground(&mut s).2, json!({"mosaic": m}));
    let shape = |size: (f32, f32)| size.0 / size.1;
    run(
        &mut s,
        "page.format",
        json!({"page": at, "size": "custom", "width": 1000, "height": 2000}),
    );
    let (tall, size, laid) = ground(&mut s);
    assert!((shape(size) - 0.5).abs() < 0.01, "{size:?}");
    assert_eq!(laid, json!({"mosaic": m}));
    run(
        &mut s,
        "report.apply",
        json!({"spec": {"pages": [{"name": at, "width": 2000, "height": 1000}]}}),
    );
    let (wide, size, _) = ground(&mut s);
    assert!((shape(size) - 2.0).abs() < 0.01, "{size:?}");
    assert_ne!(tall, wide);
    // a saved file keeps what it was laid from
    let pbix = dir.join("laid.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix, "overwrite": true}));
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix}));
    let more = json!({"repeat": "side", "size": 300});
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_mosaic": more}),
    );
    let (other, _, laid) = ground(&mut s);
    assert_eq!(laid, json!({"mosaic": more}));
    assert_ne!(other, wide);
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_mosaic": null}),
    );
    let (leaf, _, laid) = ground(&mut s);
    assert_eq!(leaf, std::fs::read(&file).unwrap(), "the image it was made from");
    assert_eq!(laid, Value::Null);
}

/// An image given as a ground is kept large enough to be drawn once over a whole visual; one of a fill as a tile; and
/// all of them together stay within what a visual is trusted to keep.
#[test]
fn a_ground_keeps_a_larger_picture() {
    let dir = TempDir::new("patterns-ground");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let at = page(&s);
    let put = |s: &mut Session, object: &str, property: &str, name: &str| {
        let file = leaf(&dir, name, "#117568");
        let p = json!({"page": at, "visual": v, "images": [file],
            "objects": [{"object": object, "property": property, "value": name}]});
        run(s, "visual.format", p)["images"][0].clone()
    };
    let ground = put(&mut s, "idGround", "image", "wall");
    let tile = put(&mut s, "idFills", "image1", "leaf");
    assert!(ground["width"].as_u64() > Some(1_200), "{ground}");
    assert_eq!(tile["width"], 512, "{tile}");
    // (a picture as heavy as its pixels)
    let mut state = 7u64;
    for i in 0..4 {
        let mut pm = tiny_skia::Pixmap::new(900, 600).unwrap();
        for p in pm.pixels_mut() {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let b = (state >> 33).to_le_bytes();
            *p = tiny_skia::ColorU8::from_rgba(b[0], b[1], b[2], 255).premultiply();
        }
        let file = dir.join(format!("noise{i}.png"));
        std::fs::write(&file, pm.encode_png().unwrap()).unwrap();
        let p = json!({"page": at, "visual": v, "images": [file],
            "objects": [{"object": "idGround", "property": "image", "value": format!("noise{i}")},
                        {"object": "idFills", "property": format!("image{}", i + 1), "value": format!("noise{i}")}]});
        run(&mut s, "visual.format", p);
    }
    let all = run(&mut s, "identity.list", json!({}))["images"].clone();
    let weight: u64 = all
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["bytes"].as_u64().unwrap())
        .sum();
    assert!(weight <= 720_000, "{all}");
    assert!(all[2]["bytes"].as_u64() > Some(90_000), "{all}");
}

/// A chart of Power BI's over an image: under its gridlines and its bars, over the whole plot and no more; laid as a
/// mosaic, and taken away.
#[test]
fn a_chart_is_drawn_over_the_image_of_its_plot_area() {
    let dir = TempDir::new("patterns-plot");
    let file = dir.join("red.svg");
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='30'><rect width='40' height='30' fill='#FF0000'/></svg>";
    std::fs::write(&file, svg).unwrap();
    let mut s = session();
    let at = page(&s);
    let fields = json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]);
    let red = |s: &mut Session| {
        let png = dir.join("page.png");
        run(s, "report.render", json!({"page": at, "out": png}));
        let pm = tiny_skia::Pixmap::decode_png(&std::fs::read(&png).unwrap()).unwrap();
        let is = |p: &tiny_skia::PremultipliedColorU8| p.red() > 240 && p.green() < 20 && p.blue() < 20;
        pm.pixels().iter().filter(|p| is(p)).count() as f64 / pm.pixels().len() as f64
    };
    for kind in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineChart",
        "areaChart",
        "ribbonChart",
        "waterfallChart",
    ] {
        let p = json!({"page": at, "visual_type": kind, "x": 0, "y": 0, "width": 1280, "height": 720, "fields": fields});
        let v = run(&mut s, "visual.add", p)["visual"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(red(&mut s) < 0.01, "{kind}");
        let p = |more: Value| {
            let mut p = more;
            (p["page"], p["visual"], p["part"]) = (json!(at), json!(v), json!("plot_area"));
            p
        };
        run(&mut s, "image.set", p(json!({"path": file})));
        let whole = red(&mut s);
        assert!(whole > 0.25 && whole < 0.95, "{kind}: {whole}");
        // (see-through, it is no longer red)
        run(&mut s, "image.set", p(json!({"transparency": 70})));
        assert!(red(&mut s) < 0.01, "{kind}");
        run(
            &mut s,
            "image.set",
            p(json!({"transparency": 0, "mosaic": {"size": 200, "gap": 40}})),
        );
        let laid = red(&mut s);
        assert!(laid > 0.05 && laid < whole * 0.9, "{kind}: {laid} of {whole}");
        let snap = s.snapshot();
        let f = &snap["report"]["pages"][0]["visuals"][0]["format"]["plot_area"];
        assert_eq!(f["laid"], json!({"mosaic": {"size": 200, "gap": 40}}), "{kind}");
        run(&mut s, "image.set", p(json!({"remove": true})));
        assert!(red(&mut s) < 0.01, "{kind}");
        let left = &s.report.as_ref().unwrap().resources;
        assert!(
            !left
                .iter()
                .any(|f| f.path.contains("RegisteredResources") && f.path.ends_with("g")),
            "{kind}"
        );
        run(&mut s, "visual.remove", json!({"page": at, "visual": v}));
    }
    let p = json!({"page": at, "visual_type": "pieChart", "x": 0, "y": 0, "width": 400, "height": 300, "fields": fields});
    let v = run(&mut s, "visual.add", p)["visual"].clone();
    let p = json!({"page": at, "visual": v, "part": "plot_area", "path": file});
    let e = s.execute("image.set", &p).unwrap_err();
    assert!(e.contains("pieChart"), "{e}");
}

/// A photo taken with the phone upright: 16 by 8 pixels, its left half black, to be turned a quarter to the
/// right (EXIF orientation 6).
const UPRIGHT: &str = "/9j/4QAiRXhpZgAATU0AKgAAAAgAAQESAAMAAAABAAYAAAAAAAD/4AAQSkZJRgABAQAAAAAAAAD/2wBDAA0JCgsKCA0LCgsODg0P \
     EyAVExISEyccHhcgLikxMC4pLSwzOko+MzZGNywtQFdBRkxOUlNSMj5aYVpQYEpRUk//wAALCAAIABABAREA/8QAFQABAQAAAAAA \
     AAAAAAAAAAAABwj/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oACAEBAAA/ADBTr//Z";

#[test]
fn a_photo_held_upright_is_kept_upright() {
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let p = json!({"page": page(&s), "visual": v, "image_data": [{"name": "photo.jpg", "data": UPRIGHT}],
        "objects": [{"object": "idFills", "property": "kind", "value": "image"},
            {"object": "idFills", "property": "image1", "value": "photo"}]});
    let out = run(&mut s, "visual.format", p);
    let i = &out["images"][0];
    assert_eq!(
        (i["width"].as_u64(), i["height"].as_u64()),
        (Some(8), Some(16)),
        "{out}"
    );
    let at = page(&s);
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_image": UPRIGHT, "background_mosaic": {"repeat": "cover"}}),
    );
    let png = tiny_skia::Pixmap::decode_png(&ground(&mut s).0).unwrap();
    let light = |y: u32| png.pixel(png.width() / 2, y).unwrap().red();
    assert!(light(png.height() / 8) < 60 && light(png.height() * 7 / 8) > 200);
}

// ---------------------------------------------------------------------------------------------
// The packaged visuals in Chromium
// ---------------------------------------------------------------------------------------------

/// A page that draws a packaged visual with the settings a data view gives it, as Power BI does: each case
/// `{guid, js, objects, scale}`; the answer is the picture of each and how long its drawing took.
const PAGE: &str = r##"
const fs = require('fs');
const { chromium } = require('playwright');
(async () => {
  const cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
  const browser = await chromium.launch();
  const out = [];
  for (const c of cases) {
    const ctx = await browser.newContext({ viewport: { width: c.w, height: c.h }, deviceScaleFactor: c.scale });
    const page = await ctx.newPage();
    const asked = [];
    page.on('request', (r) => { if (!/^(data|about|blob):/.test(r.url())) { asked.push(r.url()); } });
    const wrong = [];
    page.on('pageerror', (e) => wrong.push(String(e)));
    await page.setContent('<!doctype html><style>*{margin:0}body{background:#fff}</style><div id="v" style="position:relative;overflow:hidden;width:' + c.w + 'px;height:' + c.h + 'px"></div>');
    await page.evaluate(() => { window.powerbi = {}; });
    await page.addScriptTag({ content: c.js });
    const ms = await page.evaluate(async (c) => {
      const col = (name, role, values) => ({ source: { displayName: name, queryName: 'T.' + name, roles: { [role]: true }, format: role === 'value' ? '0' : '' }, values });
      const id = () => { const b = { withCategory: () => b, withMeasure: () => b, withSeries: () => b, createSelectionId: () => ({ equals: () => false, getSelector: () => ({}) }) }; return b; };
      const host = { locale: 'en-US', createSelectionIdBuilder: id,
        createSelectionManager: () => ({ select: () => Promise.resolve([]), clear: () => Promise.resolve(), getSelectionIds: () => [], registerOnSelectCallback: () => {}, showContextMenu: () => {}, hasSelection: () => false }),
        tooltipService: { enabled: () => false, show() {}, move() {}, hide() {} }, persistProperties() {}, eventService: { renderingStarted() {}, renderingFinished() {}, renderingFailed() {} } };
      const cats = c.cats.map((x) => col(x[0], x[1], x[2]));
      const vals = c.vals.map((x) => col(x[0], x[1], x[2]));
      const dv = { metadata: { columns: cats.concat(vals).map((x) => x.source), objects: c.objects }, categorical: { categories: cats, values: vals } };
      const el = document.getElementById('v');
      const v = window.powerbi.visuals.plugins[c.guid].create({ element: el, host });
      const start = performance.now();
      v.update({ type: 4, dataViews: [dv], viewport: { width: c.w, height: c.h } });
      el.getBoundingClientRect();
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      return performance.now() - start;
    }, c);
    await page.waitForTimeout(150);
    out.push({ png: (await page.screenshot({ path: c.out })) && c.out, ms, asked, wrong });
    await ctx.close();
  }
  await browser.close();
  fs.writeFileSync(process.argv[3], JSON.stringify(out));
})().catch((e) => { console.error(e); process.exit(1); });
"##;

/// Runs [`PAGE`] over `cases`; `None`, with a note, where node or Playwright is missing.
pub(crate) fn in_chromium(dir: &TempDir, cases: &[Value]) -> Option<Vec<Value>> {
    let there = std::process::Command::new("node")
        .args(["-e", "require('playwright')"])
        .output();
    if !there.is_ok_and(|o| o.status.success()) {
        eprintln!("note: no Playwright; the packaged visuals are not drawn in Chromium (development check)");
        return None;
    }
    let (script, input, out) = (dir.join("page.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(&script, PAGE).unwrap();
    std::fs::write(&input, json!(cases).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&script, &input, &out])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    Some(v.as_array().unwrap().clone())
}

/// The script of the package the report holds of visual `guid`.
pub(crate) fn script_of(s: &Session, guid: &str) -> String {
    let files = &s.report.as_ref().unwrap().resources;
    let f = files
        .iter()
        .find(|f| f.path.ends_with(&format!("{guid}.pbiviz.json")));
    let v: Value = serde_json::from_slice(&f.unwrap().bytes).unwrap();
    v["content"]["js"].as_str().unwrap().to_string()
}

/// Numbers that look like chance and are the same every time.
struct Chance(u32);

impl Chance {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (self.0 >> 8) % n.max(1)
    }
}

/// An image drawn at random: blots on a ground that is there or not.
fn at_random(dir: &TempDir, c: &mut Chance, n: usize) -> PathBuf {
    let (w, h) = (20 + c.below(80), 20 + c.below(80));
    let mut color = || format!("#{:02X}{:02X}{:02X}", c.below(256), c.below(256), c.below(256));
    let (ground, a, b, d) = (color(), color(), color(), color());
    let ground = if n.is_multiple_of(2) {
        format!("<rect width='{w}' height='{h}' fill='{ground}'/>")
    } else {
        String::new()
    };
    let (x, y, r) = (c.below(w), c.below(h), 5 + c.below(20));
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>{ground}<circle cx='{x}' cy='{y}' r='{r}' fill='{a}'/>\
         <path d='M0 {h} L{x} 0 L{w} {h} Z' fill='{b}'/><rect x='{}' y='{}' width='12' height='9' fill='{d}'/></svg>",
        w / 2,
        h / 3
    );
    let path = dir.join(format!("r{n}.svg"));
    std::fs::write(&path, svg).unwrap();
    path
}

/// The share of a picture's blocks of `side` pixels whose mean colour is far from the other's.
pub(crate) fn apart(a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap, side: u32) -> f64 {
    let mean = |p: &tiny_skia::Pixmap, x: u32, y: u32| {
        let mut sum = [0f64; 3];
        for j in 0..side {
            for i in 0..side {
                if let Some(c) = p.pixel(x + i, y + j) {
                    for (s, v) in sum.iter_mut().zip([c.red(), c.green(), c.blue()]) {
                        *s += f64::from(v);
                    }
                }
            }
        }
        sum.map(|s| s / f64::from(side * side))
    };
    let (mut far, mut all) = (0u32, 0u32);
    for y in (0..a.height() / side).map(|y| y * side) {
        for x in (0..a.width() / side).map(|x| x * side) {
            let (m, n) = (mean(a, x, y), mean(b, x, y));
            all += 1;
            far += u32::from(m.iter().zip(&n).any(|(m, n)| (m - n).abs() > 26.0));
        }
    }
    f64::from(far) / f64::from(all.max(1))
}

/// The renderer and the packaged visual in Chromium, each way of repeating, on five images drawn at random:
/// a ring and a Marimekko, a ground behind one of them. Nothing is asked of the network.
#[test]
fn the_packaged_visuals_draw_as_the_renderer() {
    let dir = TempDir::new("patterns-chromium");
    let shots = std::env::var("BICRAFT_PATTERN_SHOTS").ok().map(PathBuf::from);
    let mut c = Chance(20_261_231);
    // (in the order a report asks them, with their places in the data)
    let regions = [
        ("Centre", 4),
        ("East", 2),
        ("North", 0),
        ("South", 1),
        ("West", 3),
    ];
    let kinds = ["Cocoa", "Coffee", "Tea"];
    let amount = |i: usize, k: &str| 20 + (i * 17 + k.len() * 13) % 40;
    let mut cases = Vec::new();
    let mut ours = Vec::new();
    for (n, repeat) in ["side", "bricks", "mirror", "whole", "cover"]
        .into_iter()
        .enumerate()
    {
        let file = at_random(&dir, &mut c, n);
        let name = format!("r{n}");
        for (kind, guid) in [
            ("ring", RING),
            ("mekko", "bicraftMarimekko5D7F9B1E3A6C8E0B2D4F6A"),
        ] {
            let mut s = session();
            // (the test's host gives the packages no styles of a base theme, G1490)
            s.report.as_mut().unwrap().theme_collection = Some(json!({}));
            let v = add(&mut s, guid, 0);
            let mut fills =
                json!({"kind": "image", "image1": name, "imageRepeat": repeat, "imageTurn": n * 20});
            let mut ground = json!({});
            if kind == "mekko" {
                fills["imageInk"] = json!("mark");
                fills["imageTurn"] = json!(0);
                fills["imageGap"] = json!(n);
                ground = json!({"image": name, "imageRepeat": repeat, "imageOpacity": 25});
            }
            let mut list = Vec::new();
            for (object, o) in [("idFills", &fills), ("idGround", &ground)] {
                for (k, x) in o.as_object().unwrap() {
                    list.push(json!({"object": object, "property": k, "value": x}));
                }
            }
            let at = page(&s);
            run(
                &mut s,
                "visual.format",
                json!({"page": at, "visual": v, "objects": list, "images": [file]}),
            );
            // the drawing alone, at the corner of a page of its size
            run(
                &mut s,
                "visual.format",
                json!({"page": at, "visual": v, "padding": 0, "border": false}),
            );
            run(
                &mut s,
                "visual.set_title",
                json!({"page": at, "visual": v, "title": {"show": false}}),
            );
            run(
                &mut s,
                "page.format",
                json!({"page": at, "size": "custom", "width": 600, "height": 400}),
            );
            let scale = [1.0, 2.0, 1.25, 1.0, 2.0][n];
            let out = dir.join(format!("{kind}-{repeat}-renderer.png"));
            run(
                &mut s,
                "report.render",
                json!({"page": 0, "out": out, "scale": scale, "badges": false}),
            );
            let theme = run(&mut s, "theme.get", json!({}))["custom"]["theme"].clone();
            let images = theme["visualStyles"]["*"]["*"]["idImages"][0].clone();
            assert!(images["image1"].is_string());
            let (mut cat, mut ser, mut val) = (Vec::new(), Vec::new(), Vec::new());
            for (r, i) in regions {
                if kind == "ring" {
                    cat.push(json!(r));
                    val.push(json!(kinds.iter().map(|k| amount(i, k)).sum::<usize>()));
                    continue;
                }
                for k in kinds {
                    cat.push(json!(r));
                    ser.push(json!(k));
                    val.push(json!(amount(i, k)));
                }
            }
            let mut cats = vec![json!(["Region", "category", cat])];
            if kind == "mekko" {
                cats.push(json!(["Kind", "series", ser]));
            }
            cases.push(json!({"guid": guid, "js": script_of(&s, guid), "w": 600, "h": 400, "scale": scale, "cats": cats,
                "vals": [["Total", "value", val]], "objects": {"idFills": fills, "idGround": ground, "idImages": images},
                "out": dir.join(format!("{kind}-{repeat}-chromium.png"))}));
            ours.push((format!("{kind} {repeat}"), out, scale));
        }
    }
    let Some(theirs) = in_chromium(&dir, &cases) else {
        return;
    };
    let mut wrong = Vec::new();
    for ((name, file, scale), t) in ours.iter().zip(&theirs) {
        assert!(t["wrong"] == json!([]) && t["asked"] == json!([]), "{name}: {t}");
        let read = |p: &Path| tiny_skia::Pixmap::decode_png(&std::fs::read(p).unwrap()).unwrap();
        let theirs = PathBuf::from(t["png"].as_str().unwrap());
        if let Some(d) = &shots {
            std::fs::create_dir_all(d).unwrap();
            for p in [file, &theirs] {
                std::fs::copy(p, d.join(p.file_name().unwrap())).unwrap();
            }
        }
        let (a, b) = (read(file), read(&theirs));
        let far = apart(&b, &a, (8.0 * scale) as u32);
        eprintln!("{name}: {:.1} % of the blocks apart", far * 100.0);
        if far > 0.06 {
            wrong.push(format!("{name}: {:.1} %", far * 100.0));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

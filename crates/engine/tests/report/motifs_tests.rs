//! A small motif over a colour (docs/formats/visual-identity.md "A small motif on a colour"): what the
//! commands take and keep, a logo carried by a copy and a file, a page's background, an older package, and the
//! packaged visuals in Chromium beside the renderer.

use bicraft_engine::Session;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

use crate::patterns_tests::{add, apart, drawn, in_chromium, leaf, page, run, script_of, session};
use crate::tempdir::TempDir;

const RING: &str = "bicraftRing3A7C5E9B1D8F2A6C4E0B7D";
const MEKKO: &str = "bicraftMarimekko5D7F9B1E3A6C8E0B2D4F6A";

fn motif(s: &mut Session, visual: &str, object: &str, motifs: Value) -> Result<Value, String> {
    let page = page(s);
    let mut objects = vec![json!({"object": object, "property": "motifs", "value": motifs})];
    if object == "idFills" {
        objects.push(json!({"object": object, "property": "kind", "value": "motif"}));
    }
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": visual, "objects": objects}),
    )
}

/// The choice visual `i` of the snapshot has in `section`.
fn kept(s: &mut Session, i: usize, section: &str) -> Value {
    let id = drawn(s)[i].clone();
    serde_json::from_str(id[section]["motifs"].as_str().unwrap_or("null")).unwrap()
}

#[test]
fn a_motif_is_named_and_its_drawing_goes_with_it() {
    let mut s = session();
    let v = add(&mut s, RING, 0);
    motif(&mut s, &v, "idFills", json!("sun")).unwrap();
    let l = kept(&mut s, 0, "fills");
    assert_eq!(l["marks"], json!([{"icon": "sun"}]));
    assert!(
        l["art"]["sun"].as_str().is_some_and(|d| d.starts_with('M')),
        "{l}"
    );
    assert!(l["licence"].as_str().unwrap().contains("Lucide"), "{l}");
    motif(
        &mut s,
        &v,
        "idFills",
        json!({"marks": ["wind", {"icon": "sun"}], "of": {"North": "snowflake"}}),
    )
    .unwrap();
    let l = kept(&mut s, 0, "fills");
    let mut art: Vec<&String> = l["art"].as_object().unwrap().keys().collect();
    art.sort();
    assert_eq!(
        art,
        ["snowflake", "sun", "wind"],
        "the drawings in use and no other"
    );
    for wrong in [
        json!("no-such-icon"),
        json!(["sun", "sun", "sun", "sun", "sun"]),
        json!([]),
        json!({"sun": "North"}),
        json!({"image": "gone"}),
        json!(3),
        json!("{"),
    ] {
        let before = s.report.clone();
        assert!(motif(&mut s, &v, "idFills", wrong.clone()).is_err(), "{wrong}");
        assert!(s.report == before, "{wrong}: the report is as it was");
    }
    motif(&mut s, &v, "idFills", Value::Null).unwrap();
    assert_eq!(kept(&mut s, 0, "fills"), Value::Null);
}

#[test]
fn a_logo_is_carried_by_a_copy_and_an_identitys_file() {
    let dir = TempDir::new("motifs-logo");
    let file = leaf(&dir, "logo", "#000000");
    let mut s = session();
    let v = add(&mut s, RING, 0);
    let at = page(&s);
    let settings = json!({"fills": {"kind": "motif", "motifs": {"marks": [{"image": "logo.svg"}]}},
        "ground": {"motifs": {"image": "logo"}}});
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Ours", "settings": settings, "images": [file]}),
    );
    assert_eq!(kept(&mut s, 0, "fills")["marks"], json!([{"image": "logo"}]));
    assert!(drawn(&mut s)[0]["images"]["logo"]["w"].is_number());
    let listed = run(&mut s, "identity.list", json!({}));
    assert_eq!(listed["images"][0]["used"], true, "{listed}");
    // a visual's own choice, copied to a report that has another image of that name
    motif(&mut s, &v, "idFills", json!({"image": "logo"})).unwrap();
    let clip = run(&mut s, "visual.copy", json!({"page": at, "visual": v}))["clip"].clone();
    let mut other = session();
    let w = add(&mut other, RING, 0);
    let to = page(&other);
    let red = TempDir::new("motifs-other");
    let theirs = leaf(&red, "logo", "#C00000");
    run(
        &mut other,
        "visual.format",
        json!({"page": to, "visual": w, "images": [theirs], "objects": [
            {"object": "idGround", "property": "image", "value": "logo"}]}),
    );
    run(&mut other, "visual.paste", json!({"page": to, "clip": clip}));
    let l = kept(&mut other, 1, "fills");
    let name = l["marks"][0]["image"].as_str().unwrap().to_string();
    assert_ne!(name, "logo", "the other report's own stays its own");
    assert!(drawn(&mut other)[1]["images"][&name]["w"].is_number(), "{l}");
}

#[test]
fn a_page_takes_a_motif_in_one_picture() {
    let dir = TempDir::new("motifs-page");
    let file = leaf(&dir, "leaf", "#117568");
    let mut s = session();
    let at = page(&s);
    let picture = |s: &Session| {
        let r = s.report.as_ref().unwrap();
        let i = &r.pages[0].extra["objects"]["background"][0]["properties"]["image"]["image"];
        let name = i["url"]["expr"]["ResourcePackageItem"]["ItemName"]
            .as_str()
            .unwrap();
        let png = &r.resources.iter().find(|f| f.path.ends_with(name)).unwrap().bytes;
        tiny_skia::Pixmap::decode_png(png).unwrap()
    };
    let light = |p: &tiny_skia::Pixmap| {
        let seen = p.pixels().iter().filter(|c| c.alpha() > 0);
        let c = seen.max_by_key(|c| c.alpha()).unwrap().demultiply();
        u32::from(c.red()) + u32::from(c.green()) + u32::from(c.blue())
    };
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_color": "#14213D", "background_motif": "sun"}),
    );
    assert!(light(&picture(&s)) > 700, "white over a dark page");
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_color": "#FFF8EE", "background_image_path": file, "background_motif": {"size": 40}}),
    );
    assert!(
        light(&picture(&s)) < 200,
        "dark over a pale one, whatever the image's colour"
    );
    // the ink goes with the page's colour, the image and its size stay
    run(
        &mut s,
        "page.format",
        json!({"page": at, "background_color": "#14213D"}),
    );
    assert!(light(&picture(&s)) > 700, "white over the page made dark");
    let laid = s.snapshot()["report"]["pages"][0]["background_image"]["laid"].clone();
    assert_eq!(laid, json!({"motif": {"size": 40}}));
    for (p, why) in [
        (
            json!({"background_image": null, "background_motif": {"size": 40}}),
            "one of the two",
        ),
        (
            json!({"background_motif": {"icon": "sun", "sise": 40}}),
            "`sise` is not",
        ),
        (
            json!({"background_motif": {"icon": "sun", "ink": "red"}}),
            "`ink` is not",
        ),
        (
            json!({"background_motif": "sun", "background_image_path": file}),
            "one of the two",
        ),
        (
            json!({"background_motif": "sun", "background_mosaic": {}}),
            "not both",
        ),
    ] {
        let mut p = p;
        p["page"] = json!(at);
        let e = s.execute("page.format", &p).unwrap_err();
        assert!(e.contains(why), "{p}: {e}");
    }
}

/// What a report holds of a package before motifs draws none in Power BI: the renderer draws none either.
#[test]
fn an_older_package_draws_no_motif() {
    let mut s = session();
    let v = add(&mut s, RING, 0);
    motif(&mut s, &v, "idFills", json!("sun")).unwrap();
    assert_eq!(drawn(&mut s)[0]["fills"]["kind"], "motif");
    let r = s.report.as_mut().unwrap();
    let mut changed = 0;
    for f in &mut r.resources {
        if f.path.ends_with(&format!("{RING}.pbiviz.json")) {
            let mut v: Value = serde_json::from_slice(&f.bytes).unwrap();
            v["visual"]["version"] = json!("2.4.10.0");
            f.bytes = serde_json::to_vec(&v).unwrap();
            changed += 1;
        }
    }
    assert_eq!(changed, 1);
    s.report_dirty = true;
    // (the package has the same size: only a new revision has it read again, as after a command)
    s.revision += 1;
    let id = drawn(&mut s)[0].clone();
    assert!(
        id["fills"]["kind"].is_null() && id["fills"]["motifs"].is_null(),
        "{id}"
    );
}

/// The renderer and the packaged visual in Chromium: a ring by value, a Marimekko by colour over a ground of
/// its own, with an icon and with a logo.
#[test]
fn the_packaged_visuals_draw_the_motifs_as_the_renderer() {
    let dir = TempDir::new("motifs-chromium");
    let shots = std::env::var("BICRAFT_PATTERN_SHOTS").ok().map(PathBuf::from);
    let logo = leaf(&dir, "logo", "#117568");
    let regions = [
        ("Centre", 4),
        ("East", 2),
        ("North", 0),
        ("South", 1),
        ("West", 3),
    ];
    let kinds = ["Cocoa", "Coffee", "Tea"];
    let amount = |i: usize, k: &str| 20 + (i * 17 + k.len() * 13) % 40;
    let looks = [
        (
            "ring",
            RING,
            2.0,
            json!({"motifs": {"marks": ["sun"], "of": {"North": "snowflake", "East": "wind"}}}),
            json!({}),
        ),
        (
            "ring-logo",
            RING,
            1.0,
            json!({"motifs": {"image": "logo"}, "motifTurn": 20, "motifInk": "darker"}),
            json!({}),
        ),
        (
            "mekko",
            MEKKO,
            2.0,
            json!({"motifs": ["coffee", "leaf", "cookie"]}),
            json!({"color": "#FFF8EE", "motifs": "leaf"}),
        ),
        (
            "mekko-dark",
            MEKKO,
            1.25,
            json!({"motifs": ["coffee", {"image": "logo"}], "motifRows": "straight", "motifStrength": 60}),
            json!({"color": "#14213D", "motifs": "leaf", "motifWhere": "chart"}),
        ),
    ];
    let (mut cases, mut ours) = (Vec::new(), Vec::new());
    for (name, guid, scale, fills, ground) in looks {
        for with in [true, false] {
            let mut s = session();
            // (the test's host gives the packages no styles of a base theme, G1490)
            s.report.as_mut().unwrap().theme_collection = Some(json!({}));
            let v = add(&mut s, guid, 0);
            let at = page(&s);
            let mut fills = fills.clone();
            fills["kind"] = json!(if with { "motif" } else { "plain" });
            if with {
                // (strong, so that one out of its place is told from the fonts' differences)
                fills["motifStrength"] = json!(100);
            }
            let mut list = Vec::new();
            for (object, o) in [("idFills", &fills), ("idGround", &ground)] {
                for (k, x) in o.as_object().unwrap() {
                    if with || !k.starts_with("motif") {
                        list.push(json!({"object": object, "property": k, "value": x}));
                    }
                }
            }
            run(
                &mut s,
                "visual.format",
                json!({"page": at, "visual": v, "objects": list, "images": [logo]}),
            );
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
            let tag = if with { "" } else { "-without" };
            let out = dir.join(format!("{name}{tag}-renderer.png"));
            run(
                &mut s,
                "report.render",
                json!({"page": 0, "out": out, "scale": scale, "badges": false}),
            );
            ours.push(out);
            if !with {
                continue;
            }
            let theme = run(&mut s, "theme.get", json!({}))["custom"]["theme"].clone();
            let images = theme["visualStyles"]["*"]["*"]["idImages"][0].clone();
            // (the settings as the report keeps them)
            let id = drawn(&mut s)[0].clone();
            let mut ground = id["ground"].clone();
            if let Some(c) = ground.get("color").cloned() {
                ground["color"] = json!({"solid": {"color": c}});
            }
            let mekko = guid == MEKKO;
            let (mut cat, mut ser, mut val) = (Vec::new(), Vec::new(), Vec::new());
            for (r, i) in regions {
                if !mekko {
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
            if mekko {
                cats.push(json!(["Kind", "series", ser]));
            }
            cases.push(json!({"guid": guid, "js": script_of(&s, guid), "w": 600, "h": 400, "scale": scale, "cats": cats,
                "vals": [["Total", "value", val]], "objects": {"idFills": id["fills"], "idGround": ground, "idImages": images},
                "out": dir.join(format!("{name}-chromium.png"))}));
        }
    }
    let Some(theirs) = in_chromium(&dir, &cases) else {
        return;
    };
    let mut wrong = Vec::new();
    let read = |p: &Path| tiny_skia::Pixmap::decode_png(&std::fs::read(p).unwrap()).unwrap();
    for (pair, t) in ours.chunks(2).zip(&theirs) {
        assert!(t["wrong"] == json!([]) && t["asked"] == json!([]), "{t}");
        let theirs = PathBuf::from(t["png"].as_str().unwrap());
        if let Some(d) = &shots {
            std::fs::create_dir_all(d).unwrap();
            for p in [&pair[0], &theirs] {
                std::fs::copy(p, d.join(p.file_name().unwrap())).unwrap();
            }
        }
        // (blocks as small as half a motif: a motif elsewhere or in another ink is seen)
        let (a, b, plain) = (read(&pair[0]), read(&theirs), read(&pair[1]));
        let side = (a.width() / 75).max(4);
        let (far, without) = (apart(&b, &a, side), apart(&b, &plain, side));
        eprintln!(
            "{}: {:.1} % of the blocks apart, {:.1} % without the motifs",
            theirs.display(),
            far * 100.0,
            without * 100.0
        );
        if far > 0.03 || without < far * 2.0 {
            wrong.push(format!("{}: {far} {without}", theirs.display()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

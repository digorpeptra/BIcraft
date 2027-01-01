//! `file.redact {texts, pictures}`: what the report shows gives way to plain texts and pictures of the same
//! size, and nothing else of the copy changes.

use std::path::Path;

use bicraft_engine::Session;
use serde_json::{Value, json};

use super::tests::{base, run, values};
use crate::redact::tests::{all_bytes, contains, left_out, listed};
use crate::tempdir::TempDir;

/// A PNG of one red pixel row, `w` wide: its bytes are looked for in the copy.
fn red(w: u32, h: u32) -> Vec<u8> {
    let pixels = [200u8, 10, 10, 255].repeat((w * h) as usize);
    bicraft_render::png_of(w, &pixels).unwrap()
}

const TEXTS: [&str; 6] = [
    "Merger with Zorba",
    "Tavira's margins",
    "Go to the Zorba page",
    "Zorba seen from afar",
    "Zorba spec title",
    "Quoted 'Zorba' text",
];

/// A report with a text in each place that shows one, a filter, a button that names a bookmark, and a picture
/// in each place that holds one.
fn report(dir: &Path) -> Session {
    let bim = dir.join("base.bim");
    std::fs::write(&bim, base("Rome").to_string()).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": bim}));
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(&mut s, "textbox.add", json!({"page": page, "text": TEXTS[0]}));
    let v = json!({"page": page, "visual_type": "tableEx", "x": 10, "y": 200, "width": 300, "height": 200,
        "title": TEXTS[1], "fields": [{"role": "Values", "field": "Visits[Town]"}]});
    let table = run(&mut s, "visual.add", v)["visual"].clone();
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": table, "alt_text": TEXTS[3]}),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": page, "visual": table, "field": "Visits[Town]", "in": ["Rome"]}),
    );
    let mark = run(&mut s, "bookmark.capture", json!({"display_name": "Start"}))["bookmark"].clone();
    let button = run(&mut s, "button.add", json!({"page": page, "kind": "blank"}))["visual"].clone();
    run(
        &mut s,
        "visual.set_action",
        json!({"page": page, "visual": button, "type": "bookmark", "bookmark": mark, "tooltip": TEXTS[2]}),
    );
    let data = bicraft_env::encode::base64(&red(30, 20));
    run(
        &mut s,
        "image.add",
        json!({"page": page, "data": data, "name": "logo"}),
    );
    let theme = json!({"name": "House", "visualStyles": {"*": {"*": {"background": [{"image":
        {"name": "ground", "scaling": "Fit", "url": format!("data:image/png;base64,{data}")}}]}}}});
    run(&mut s, "theme.set", json!({"theme": theme, "force": true}));
    s
}

fn holds(path: &Path, what: &[u8]) -> bool {
    let wide: Vec<u8> = String::from_utf8_lossy(what)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    all_bytes(path)
        .iter()
        .any(|(_, b)| contains(b, what) || contains(b, &wide))
}

/// What the source shows that the copy must not: each text, the picture's bytes, and its base64.
fn secrets(src: &Path) -> Vec<Vec<u8>> {
    let png = red(30, 20);
    let mut all: Vec<Vec<u8>> = TEXTS
        .iter()
        // (a literal doubles its quotes)
        .filter_map(|t| t.split('\'').next())
        .map(|t| t.as_bytes().to_vec())
        .collect();
    all.push(bicraft_env::encode::base64(&png).into_bytes());
    all.push(png);
    all.retain(|s| holds(src, s));
    all
}

#[test]
fn texts_and_pictures_give_way_to_plain_ones_and_the_figures_stay() {
    let dir = TempDir::new("redact-plain");
    for (from, to) in [("a/Shop.pbix", "red.pbix"), ("b/Shop.pbip", "red/red.pbip")] {
        let (src, out) = (dir.join(from), dir.join(to));
        std::fs::create_dir_all(src.parent().unwrap()).unwrap();
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let mut s = report(&dir);
        run(&mut s, "file.save_as", json!({"path": src}));
        let looked = if from.ends_with("pbip") {
            src.parent().unwrap()
        } else {
            &src
        };
        let told = if from.ends_with("pbip") {
            out.parent().unwrap()
        } else {
            &out
        };
        let all = secrets(looked);
        assert!(all.len() >= 6, "{} are in the source", all.len());
        let asked = |texts: bool, pictures: bool| json!({"path": src, "out": out, "texts": texts, "pictures": pictures, "dry_run": true});
        // without them, each is kept and listed
        let r = run(&mut Session::new(), "file.redact", asked(false, false));
        assert!(
            listed(&r, "picture", "logo") && listed(&r, "report_text", ""),
            "{r}"
        );
        // one without the other
        let r = run(&mut Session::new(), "file.redact", asked(true, false));
        assert!(listed(&r, "picture", "logo") && left_out(&r, "texts") >= 4, "{r}");
        assert_eq!(left_out(&r, "pictures"), 0);
        let mut both = asked(true, true);
        both["dry_run"] = json!(false);
        let r = run(&mut Session::new(), "file.redact", both);
        for s in &all {
            assert!(!holds(told, s), "{} survives", String::from_utf8_lossy(s));
        }
        assert!(left_out(&r, "pictures") >= 2, "{r}");
        assert!(!listed(&r, "picture", ""), "a plain picture is not listed: {r}");
        // the filter keeps its value, so its visual its rows, and the answer says so
        assert_eq!(values(&src), values(&out));
        assert!(holds(told, b"'Rome'") && listed(&r, "report_text", ""), "{r}");
        // the button still goes to its bookmark, and the picture keeps its size
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": out}));
        let problems = |s: &mut Session| run(s, "report.validate", json!({}))["diagnostics"].clone();
        let mut before = Session::new();
        run(&mut before, "file.open", json!({"path": src}));
        assert_eq!(problems(&mut before), problems(&mut back));
        let pictures: Vec<_> = back
            .report
            .as_ref()
            .unwrap()
            .resources
            .iter()
            .filter(|r| r.path.ends_with(".png"))
            .map(|r| bicraft_render::image_size(&r.bytes).unwrap())
            .collect();
        assert_eq!(pictures, [(30.0, 20.0)]);
    }
}

/// The older form of a report (documents kept as texts), and a visual that keeps its settings as one text.
#[test]
fn texts_within_texts_give_way_too() {
    let dir = TempDir::new("redact-plain-old");
    let mut s = report(&dir);
    let src = dir.join("New.pbit");
    run(&mut s, "file.save_as", json!({"path": src}));
    let mut p = bicraft_opc::Package::open(&src).unwrap();
    p.parts.retain(|x| !x.name.starts_with("Report/"));
    let quoted = TEXTS[5].replace('\'', "''");
    let spec = json!({"mark": "bar", "title": {"text": [TEXTS[4]]}, "encoding": {"x": "datum.wanted"}});
    let icon =
        "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'><text>Zorba icon</text></svg>";
    let literal = |t: &str| json!({"expr": {"Literal": {"Value": format!("'{t}'")}}});
    let config = json!({"name": "v1", "singleVisual": {"visualType": "textbox", "objects": {
        "general": [{"properties": {"paragraphs": [{"textRuns": [{"value": TEXTS[0]}]}]}}],
        "spec": [{"properties": {"json": literal(&spec.to_string()), "font": literal("House Sans"),
            "target": literal("v1"), "icon": literal(&icon.replace('\'', "''"))}}]},
        "vcObjects": {"title": [{"properties": {"text": literal(&quoted)}}]}}});
    let layout = json!({"id": 0, "config": "{}", "sections": [{"name": "s1", "displayName": "Page 1", "width": 1280,
        "height": 720, "filters": "[]", "config": "{}", "visualContainers": [{"x": 0, "y": 0, "z": 0, "width": 200,
        "height": 100, "config": config.to_string(), "filters": "[]"}]}]});
    p.put(
        "Report/Layout",
        bicraft_opc::encode_text(&layout.to_string(), bicraft_opc::Encoding::Utf16Le),
        false,
    );
    let old = dir.join("Old.pbit");
    std::fs::write(&old, p.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbit");
    let r = run(
        &mut Session::new(),
        "file.redact",
        json!({"path": old, "out": out, "texts": true, "pictures": true}),
    );
    let p = bicraft_opc::Package::open(&out).unwrap();
    let text = bicraft_opc::decode_text("Layout", &p.get("Report/Layout").unwrap().data)
        .unwrap()
        .0;
    assert!(!text.contains("Zorba"), "{text}");
    // the formula of the spec, the font and the name of the visual are none of its texts
    for kept in ["datum.wanted", "House Sans", "'v1'"] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    let doc: Value = serde_json::from_str(&text).unwrap();
    let config = doc["sections"][0]["visualContainers"][0]["config"]
        .as_str()
        .unwrap();
    let config: Value = serde_json::from_str(config).unwrap();
    let title =
        &config["singleVisual"]["vcObjects"]["title"][0]["properties"]["text"]["expr"]["Literal"]["Value"];
    assert_eq!(title.as_str().unwrap().len(), TEXTS[5].len() + 2, "{title}");
    assert_eq!((left_out(&r, "texts"), left_out(&r, "pictures")), (3, 1), "{r}");
}

//! The built-in Inspiration report (`examples/inspiration.json`, docs/inspiration.md): each of
//! its variants draws, whole, and differs from the visual as it is added; the contents lead to
//! every page; a visual of each page, taken into another report with that report's fields, draws
//! there.
//!
//! What every template must do (replay, validate, save and open again, readable texts) is in
//! `templates_tests.rs` and `templates_checks_tests.rs`.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use tiny_skia::Pixmap;

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_report::{Position, Visual};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn report(lang: &str) -> Session {
    let mut s = Session::new();
    // years later: the examples keep their dates, which their texts name
    let out = run(
        &mut s,
        "template.new",
        json!({"id": "inspiration", "lang": lang, "as_of": "2029-06-15"}),
    );
    assert_eq!(out["shifted_months"], 0);
    s
}

/// The visuals of page `p` but its texts and buttons.
fn variants(s: &Session, p: usize) -> Vec<Visual> {
    let of = |v: &&Visual| !matches!(v.visual_type.as_deref(), None | Some("textbox" | "actionButton"));
    let page = &s.report.as_ref().unwrap().pages[p];
    page.visuals.iter().filter(of).cloned().collect()
}

/// Page `p` drawn: its picture, and each visual's status.
fn draw(s: &mut Session, p: usize, tmp: &TempDir) -> (Pixmap, Value) {
    let png = tmp.path().join("page.png");
    let r = run(
        s,
        "report.render",
        json!({"page": p, "out": png, "system_fonts": false, "badges": false}),
    );
    let pm = Pixmap::decode_png(&std::fs::read(&png).unwrap()).unwrap();
    (pm, r["pages"][0]["visuals"].clone())
}

/// The pixels of a visual under its title.
fn body(pm: &Pixmap, at: &Position) -> Vec<u8> {
    const TITLE: f64 = 26.0;
    let mut out = Vec::new();
    for y in (at.y + TITLE) as u32..(at.y + at.height) as u32 {
        for x in at.x as u32..(at.x + at.width) as u32 {
            let c = pm.pixel(x, y).unwrap();
            out.extend([c.red(), c.green(), c.blue()]);
        }
    }
    out
}

/// Each variant is drawn with data, and what its settings change is seen.
/// One whose settings change nothing would teach a setting that does nothing.
#[test]
fn every_variant_draws_and_differs_from_the_default() {
    draws_and_differs("en", 0);
}

/// The other half of the pages: tests of their own, so that they are drawn side by side.
#[test]
fn every_variant_of_the_other_pages_draws_and_differs_from_the_default() {
    draws_and_differs("en", 1);
}

/// The same report in French: a test of its own, so that the two are drawn side by side.
#[test]
fn every_variant_draws_and_differs_from_the_default_in_french() {
    draws_and_differs("fr", 0);
}

#[test]
fn every_variant_of_the_other_pages_draws_and_differs_from_the_default_in_french() {
    draws_and_differs("fr", 1);
}

/// One page in two, from page 1 or 2.
fn draws_and_differs(lang: &str, half: usize) {
    let tmp = TempDir::new("inspiration");
    let mut idle = Vec::new();
    let mut s = report(lang);
    let pages = s.report.as_ref().unwrap().pages.len();
    for p in (1 + half..pages).step_by(2) {
        let name = s.report.as_ref().unwrap().pages[p].display_name.clone();
        let all = variants(&s, p);
        assert!((3..=5).contains(&all.len()), "{name}: {} variants", all.len());
        let (drawn, status) = draw(&mut s, p, &tmp);
        for v in &all {
            let st = status
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == json!(v.name));
            let st = st.unwrap();
            assert_eq!(
                (&st["status"], &st["data"]),
                (&json!("drawn"), &json!("ok")),
                "{lang} {name}: {st}"
            );
        }
        let looks: Vec<Vec<u8>> = all.iter().map(|v| body(&drawn, &v.position)).collect();
        for (i, a) in looks.iter().enumerate() {
            for (j, b) in looks.iter().enumerate().skip(i + 1) {
                assert!(a != b, "{lang} {name}: variants {} and {} are one", i + 1, j + 1);
            }
        }
        // the same visuals without a setting: their type and fields alone
        let mut plain = s.report.clone();
        for v in &mut plain.as_mut().unwrap().pages[p].visuals {
            if all.iter().any(|a| a.name == v.name) {
                v.visual_extra.shift_remove("objects");
                v.filter_config = None;
                if let Some(q) = v.visual_extra.get_mut("query").and_then(Value::as_object_mut) {
                    q.shift_remove("sortDefinition");
                }
            }
        }
        let kept = std::mem::replace(&mut s.report, plain);
        let (bare, _) = draw(&mut s, p, &tmp);
        s.report = kept;
        for (i, (v, look)) in all.iter().zip(&looks).enumerate() {
            let set = v.visual_extra.contains_key("objects") || v.filter_config.is_some();
            if set && *look == body(&bare, &v.position) {
                idle.push(format!("{lang} {name}, variant {}", i + 1));
            }
        }
    }
    assert!(idle.is_empty(), "settings that change nothing: {idle:#?}");
}

/// The contents have a button for each page, each page one that comes back, and each of BIcraft's
/// own visuals has its page: a new one is added to `examples/inspiration.json`.
#[test]
fn the_contents_lead_to_every_visual() {
    let mut s = report("en");
    let own = run(&mut s, "report.custom_visuals", json!({}));
    let r = s.report.as_ref().unwrap();
    let to = |p: usize| -> BTreeSet<String> {
        let links = r.pages[p].visuals.iter().filter_map(|v| {
            let link = v.visual_extra.get("visualContainerObjects")?.get("visualLink")?;
            let at = link.pointer("/0/properties/navigationSection/expr/Literal/Value")?;
            Some(at.as_str()?.trim_matches('\'').to_string())
        });
        links.collect()
    };
    // a page is under several questions: each of its buttons leads where its text says
    for v in &r.pages[0].visuals {
        let link = "/visualLink/0/properties/navigationSection/expr/Literal/Value";
        let of = v.visual_extra.get("visualContainerObjects");
        let Some(to) = of.and_then(|o| o.pointer(link)?.as_str()) else {
            continue;
        };
        let page = r.pages.iter().find(|p| p.name == to.trim_matches('\'')).unwrap();
        let text = v.visual_extra["objects"]["text"].to_string();
        let name = format!("\"'{}'\"", page.display_name);
        assert!(text.contains(&name), "{name}: {text}");
    }
    let others: BTreeSet<String> = r.pages.iter().skip(1).map(|p| p.name.clone()).collect();
    assert_eq!(to(0), others);
    let shown: BTreeSet<String> = (1..r.pages.len())
        .flat_map(|p| {
            assert_eq!(to(p), BTreeSet::from([r.pages[0].name.clone()]));
            variants(&s, p)
        })
        .filter_map(|v| v.visual_type)
        .collect();
    for v in own["bicraft"].as_array().unwrap() {
        assert!(
            shown.contains(v["guid"].as_str().unwrap()),
            "{} has no page",
            v["display_name"]
        );
    }
}

/// Each ready identity has its page, a whole one: a figure, shares, columns, a line and a histogram,
/// each drawn in its settings (the plain one's are its greys and its one colour).
#[test]
fn each_ready_identity_has_a_page_of_its_own() {
    let mut s = report("en");
    let list = run(&mut s, "identity.list", json!({}));
    let r = s.report.clone().unwrap();
    for i in list["identities"].as_array().unwrap() {
        let name = i["name"].as_str().unwrap();
        let p = r.pages.iter().position(|p| p.display_name == name);
        let p = p.unwrap_or_else(|| panic!("no page in {name}"));
        let all = variants(&s, p);
        for kind in [
            "bicraftCard",
            "bicraftRing",
            "bicraftSpec",
            "bicraftLineArea",
            "bicraftHistogram",
        ] {
            let of = |v: &&Visual| v.visual_type.as_deref().is_some_and(|t| t.starts_with(kind));
            let v = all.iter().find(of).unwrap_or_else(|| panic!("{name}: no {kind}"));
            let own = &v.visual_extra["objects"];
            for section in i["settings"].as_object().unwrap().keys() {
                let object = format!("id{}{}", section[..1].to_uppercase(), &section[1..]);
                // a variant may change a value of the identity, never leave a section out
                let taken = own.get(&object).is_some() || !keys_of(kind).contains(&section.as_str());
                assert!(taken, "{name}, {kind}: no {section}");
            }
            assert!(own.get("idTitle").is_some(), "{name}, {kind}");
        }
    }
}

/// The sections of an identity that a visual of this kind has.
fn keys_of(kind: &str) -> &'static [&'static str] {
    match kind {
        "bicraftCard" => &["title", "values", "names", "ground"],
        "bicraftRing" | "bicraftLineArea" => {
            &["fills", "edges", "title", "values", "names", "ground", "accent"]
        }
        _ => &[
            "fills", "edges", "bars", "title", "values", "names", "ground", "accent",
        ],
    }
}

/// Another report, with none of the names of the Inspiration report's model.
fn elsewhere() -> Session {
    let mut s = Session::new();
    let rows: Vec<Value> = (0..60)
        .map(|i| {
            let day = format!("2026-{:02}-{:02}", i % 12 + 1, i % 27 + 1);
            let doctor = ["Ann", "Bo", "Cy", "Di"][i % 4];
            let up = ["", "Ann", "Bo"][i % 3];
            json!([day, doctor, up, 10 + i * 7 % 13, 3 + i % 5])
        })
        .collect();
    for (id, p) in [
        ("model.new", json!({"name": "Clinic"})),
        (
            "table.enter_data",
            json!({"name": "Consultation", "columns": [{"name": "Held on", "type": "date"}, {"name": "Doctor", "type": "text"},
                    {"name": "Seen with", "type": "text"}, {"name": "Length", "type": "whole"}, {"name": "Room", "type": "whole"}], "rows": rows}),
        ),
        (
            "measure.add",
            json!({"table": "Consultation", "name": "Consultations", "expression": "COUNTROWS(Consultation)"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    s
}

/// The first and the last variant of every page, copied into a report that has none of their
/// fields: with the fields that report offers, each draws there, with nothing left to choose, and
/// the report is the same once saved and opened again.
#[test]
fn a_variant_of_each_visual_is_taken_into_another_report() {
    let tmp = TempDir::new("inspiration-taken");
    let mut from = report("en");
    let mut to = elsewhere();
    let pages = from.report.as_ref().unwrap().pages.len();
    for p in 1..pages {
        let page = from.report.as_ref().unwrap().pages[p].name.clone();
        let title = from.report.as_ref().unwrap().pages[p].display_name.clone();
        let here = run(&mut to, "page.add", json!({"display_name": title}))["page"].clone();
        let all = variants(&from, p);
        for v in [all.first().unwrap(), all.last().unwrap()] {
            let clip = run(&mut from, "visual.copy", json!({"page": page, "visual": v.name}))["clip"].clone();
            // what a person picks: a column of the type asked for, another when two are; a measure
            let mut texts = ["Consultation[Doctor]", "Consultation[Seen with]"].iter().cycle();
            let fields: Vec<Value> = clip["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    let to = match (f["kind"].as_str().unwrap(), f["type"].as_str()) {
                        ("measure", _) => "[Consultations]",
                        (_, Some("date")) => "Consultation[Held on]",
                        (_, Some("number")) => "Consultation[Length]",
                        _ => texts.next().unwrap(),
                    };
                    json!({"from": f["field"], "to": to})
                })
                .collect();
            let out = run(
                &mut to,
                "visual.paste",
                json!({"page": here, "clip": clip, "fields": fields}),
            );
            assert_eq!(out["missing"], json!([]), "{title}: {out}");
            assert_eq!(out["warnings"], json!([]), "{title}: {out}");
        }
        let at = to.report.as_ref().unwrap().pages.len() - 1;
        let (_, status) = draw(&mut to, at, &tmp);
        for st in status.as_array().unwrap() {
            assert_eq!(st["status"], "drawn", "{title}: {st}");
            assert_ne!(st["data"], "not_bound", "{title}: {st}");
        }
    }
    let v = run(&mut to, "report.validate", json!({}));
    assert_eq!(v["error_count"], 0, "{v}");
    let path = tmp.path().join("Clinic.pbip");
    run(&mut to, "file.save_as", json!({"path": path}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    let (a, b) = (to.report.as_ref().unwrap(), again.report.as_ref().unwrap());
    for (x, y) in a.pages.iter().zip(&b.pages) {
        let shown = |p: &bicraft_report::Page| -> Vec<Value> {
            let mut l: Vec<&Visual> = p.visuals.iter().collect();
            l.sort_by(|a, b| a.name.cmp(&b.name));
            l.iter()
                .map(|v| json!([v.name, v.visual_type, v.fields, v.visual_extra.get("objects")]))
                .collect()
        };
        assert_eq!(shown(x), shown(y), "{}", x.display_name);
    }
}

/// A title of the report says what its data shows ("Lyon sells 30% more than Porto"): the condition
/// written beside it in `examples/inspiration.json` (`so`) is true of the model.
#[test]
fn a_title_says_what_the_data_shows() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/inspiration.json");
    let source: Value = serde_json::from_slice(&std::fs::read(source).unwrap()).unwrap();
    let mut s = report("en");
    let (mut told, mut wrong) = (0, Vec::new());
    for p in source["pages"].as_array().unwrap() {
        for v in p["variants"].as_array().unwrap() {
            let Some(so) = v["so"].as_str() else { continue };
            told += 1;
            let query = format!("EVALUATE ROW(\"so\", {so})");
            let r = run(&mut s, "dax.evaluate", json!({"query": query}));
            if r["results"][0]["rows"][0]["[so]"] != true {
                wrong.push(format!("{}: {}: {so}", p["id"], v["title"]["en"]));
            }
        }
    }
    assert!(told > 60, "{told} titles with a condition");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// No text is under 11 px on a page 1280 wide; a narrower page is shown as much larger.
#[test]
fn every_text_is_large_enough_to_read() {
    large_enough("en");
}

#[test]
fn every_text_is_large_enough_to_read_in_french() {
    large_enough("fr");
}

fn large_enough(lang: &str) {
    let tmp = TempDir::new("inspiration-sizes");
    let mut small = Vec::new();
    let mut s = report(lang);
    for p in 0..s.report.as_ref().unwrap().pages.len() {
        let page = &s.report.as_ref().unwrap().pages[p];
        let (name, least) = (page.display_name.clone(), 11.0 * page.width / 1280.0 - 0.05);
        let png = tmp.path().join("page.png");
        let r = run(
            &mut s,
            "report.render",
            json!({"page": p, "out": png, "system_fonts": false, "badges": false, "text_dump": true}),
        );
        let dump: Value =
            serde_json::from_slice(&std::fs::read(png.with_extension("json")).unwrap()).unwrap();
        let texts = r["pages"][0]["texts"]
            .as_array()
            .or_else(|| dump["texts"].as_array());
        for t in texts.unwrap() {
            let (text, size) = (t["t"].as_str().unwrap(), t["size"].as_f64().unwrap());
            if size < least && text.chars().any(char::is_alphanumeric) {
                small.push(format!("{lang} {name}: `{text}` {size:.1} px"));
            }
        }
    }
    assert!(small.is_empty(), "{small:#?}");
}

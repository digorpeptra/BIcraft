//! BIcraft's visuals in the seven languages of their catalogue (G311,
//! `bicraft_render::visual_words`): every phrase their code asks for is in it and every phrase
//! in it is asked for, the packages name their roles and options in each language, and the two
//! drawers (the renderer's Rust, the visuals' TypeScript under Node) lay every golden case out
//! alike in each of them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bicraft_render::{bvis, chart_pack, spec, visual_words};
use serde_json::{Value, json};

use crate::chart_pack_tests::{package_json, same};
use crate::tempdir::TempDir;

/// The files under `dir` whose name ends with `ext`, tests left out: name and text.
fn files(dir: &Path, ext: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if p.is_dir() {
            out.extend(files(&p, ext));
        } else if name.ends_with(ext) && !name.contains("tests") {
            out.push((name, std::fs::read_to_string(&p).unwrap()));
        }
    }
    out
}

/// The texts between quotes right after each `mark` of `src`.
fn quoted_after(src: &str, mark: &str) -> Vec<String> {
    src.split(mark)
        .skip(1)
        .filter(|s| s.starts_with('"'))
        .filter_map(|s| {
            serde_json::Deserializer::from_str(s)
                .into_iter::<String>()
                .next()?
                .ok()
        })
        .collect()
}

/// Every display name of a package's capabilities, at any depth.
fn display_names(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => {
            if let Some(n) = o.get("displayName").and_then(Value::as_str) {
                out.insert(n.to_string());
            }
            o.values().for_each(|x| display_names(x, out));
        }
        Value::Array(l) => l.iter().for_each(|x| display_names(x, out)),
        _ => {}
    }
}

/// The packages: name, `.pbiviz.json`.
pub(crate) fn packages() -> Vec<(&'static str, Value)> {
    use bicraft_engine::{bvis as b, chart_pack as c, spec_visual as s};
    let mut out: Vec<(&str, Value)> = c::VISUALS
        .iter()
        .map(|d| (d.kind, package_json(d.guid, &c::package_bytes(d).unwrap())))
        .collect();
    out.extend(
        b::DEFS
            .iter()
            .map(|d| (d.kind, package_json(d.guid, &b::package_bytes(d.kind).unwrap()))),
    );
    out.push(("spec", package_json(s::SPEC_GUID, &s::package_bytes().unwrap())));
    out
}

/// The catalogue holds the phrases the visuals and their renderer ask for, no fewer and no more.
#[test]
fn the_catalogue_holds_the_phrases_the_visuals_ask_for() {
    let src = Path::new(crate::ENGINE).join("src");
    let render = Path::new(crate::ENGINE).join("../render/src");
    let ts: Vec<(String, String)> = [
        "visual_runtime",
        "spec_visual",
        "bvis",
        "chart_pack",
        "table_pack",
    ]
    .iter()
    .flat_map(|d| files(&src.join(d), ".ts"))
    .collect();
    let mut rust = files(&render, ".rs");
    rust.push((
        "bvis.rs".into(),
        std::fs::read_to_string(src.join("bvis.rs")).unwrap(),
    ));
    rust.extend(files(&src.join("table_pack"), ".rs"));
    // (the table of events made in the model is named in its language)
    rust.push((
        "chart_events.rs".into(),
        std::fs::read_to_string(src.join("chart_events.rs")).unwrap(),
    ));
    let known = visual_words::phrases("fr").unwrap();
    let mut errors = Vec::new();
    for (name, text) in &ts {
        for mark in [
            "L(",
            "word(locale, ",
            "word(this.locale, ",
            "word(lang, ",
            "label: ",
            "this.say(",
            "say(input, ",
            "fault(",
        ] {
            for k in quoted_after(text, mark) {
                if !k.is_empty() && !known.contains_key(&k) {
                    errors.push(format!("{name}: `{k}` is not in the catalogue"));
                }
            }
        }
        // a name given to a card or a control as it is
        for l in text
            .lines()
            .filter(|l| !l.contains("pct(") && !l.trim_start().starts_with("const "))
        {
            let l = l.replace("word(this.locale, ", "word(");
            for k in known.keys().filter(|k| k.starts_with(char::is_uppercase)) {
                if name.ends_with("_visual.ts") && l.contains(&format!(", \"{k}\", ")) {
                    errors.push(format!("{name}: `{k}` is not asked for in the visual's language"));
                }
            }
        }
        if text.contains("fr: \"") || text.contains("startsWith(\"fr\")") {
            errors.push(format!("{name}: a phrase or a rule for French alone"));
        }
    }
    let mut names = BTreeSet::new();
    for (_, p) in packages() {
        display_names(&p["capabilities"], &mut names);
    }
    for k in known.keys() {
        let quoted = json!(k).to_string();
        let numbered = names.iter().any(|n| {
            visual_words::display_name("fr", n) == visual_words::display_name("fr", &k.replace("{0}", "3"))
        });
        if !names.contains(k) && !numbered && !ts.iter().chain(&rust).any(|(_, t)| t.contains(&quoted)) {
            errors.push(format!("`{k}` is in the catalogue and nothing asks for it"));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Each package names its roles and options in the seven languages, and its script carries the
/// phrases of each.
#[test]
fn the_packages_speak_every_language() {
    let mut errors = Vec::new();
    for (kind, p) in packages() {
        let strings = p["stringResources"].as_object().unwrap();
        let cultures: Vec<&str> = visual_words::languages().map(|(_, c)| c).collect();
        let en = strings["en-US"].as_object().unwrap();
        for c in &cultures {
            let l = strings.get(*c).and_then(Value::as_object);
            if l.is_none_or(|l| l.len() != en.len() || l.values().any(|t| t == "")) {
                errors.push(format!("{kind}: {c} does not name every role and option"));
            }
        }
        let js = p["content"]["js"].as_str().unwrap();
        for (lang, _) in visual_words::languages().skip(1) {
            let text = visual_words::word(lang, "Reading direction");
            if !js.contains(text) {
                errors.push(format!("{kind}: no `{text}` in its script ({lang})"));
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Runs `body` under Node with the script `lib` (an expression) as `M` and the cases as `cases`;
/// `None` without Node.
pub(crate) fn node(lib: &str, body: &str, cases: &[Value]) -> Option<Value> {
    let version = std::process::Command::new("node").arg("--version").output();
    if !version.is_ok_and(|o| o.status.success()) {
        eprintln!("note: node is not on the PATH; the TypeScript is not compared (development check)");
        return None;
    }
    let dir = TempDir::new("visual-languages");
    let (script, input, out) = (dir.join("h.js"), dir.join("in.json"), dir.join("out.json"));
    std::fs::write(
        &script,
        format!(
            "var M = {lib};\nvar fs = require('fs');\n\
             var cases = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));\n\
             var out = cases.map(function (c) {{ try {{ {body} }} catch (e) {{ return {{error: String(e && e.message ? e.message : e)}}; }} }});\n\
             fs.writeFileSync(process.argv[3], JSON.stringify(out));\n"
        ),
    )
    .unwrap();
    std::fs::write(&input, json!(cases).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .args([&script, &input, &out])
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    Some(serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap())
}

/// Compares what Node gave with the Rust layouts, by case name.
pub(crate) fn compare(ts: &Value, rust: &[(String, Value)]) {
    let mut errors = Vec::new();
    for (i, (name, want)) in rust.iter().enumerate() {
        if let Err(e) = same(&ts[i], want, name) {
            errors.push(e);
        }
    }
    let n = errors.len();
    errors.truncate(40);
    assert!(errors.is_empty(), "{n} differ:\n{}", errors.join("\n"));
}

/// A layouts' script as an expression.
fn script(js: Result<String, String>) -> String {
    js.unwrap().trim_end().trim_end_matches(';').to_string()
}

/// The languages after English and French, which the golden files hold.
fn others() -> impl Iterator<Item = (&'static str, &'static str)> {
    visual_words::languages().skip(2)
}

#[test]
fn the_chart_pack_draws_alike_in_every_language() {
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    let all = crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases());
    for (name, kind, input, w, h) in all.filter(|c| c.2["lang"] != "fr") {
        for (lang, _) in others() {
            let mut input = input.clone();
            input["lang"] = json!(lang);
            let out = chart_pack::layout(kind, &input, w, h).json_scrolled();
            rust.push((format!("{name} ({lang})"), out));
            cases.push(json!({"kind": kind, "input": input, "w": w, "h": h}));
        }
    }
    let body = "var o = M.layout(c.kind, c.input, c.w, c.h); return {prims: o.prims, hits: o.hits, scroll: o.scroll || [], legend: o.legend};";
    // the table pack's layouts are in a script of their own
    let lib = format!(
        "(function (a, b) {{ return {{layout: function (k, i, w, h) {{ return (/^(card|slicer|matrix)$/.test(k) ? b : a).layout(k, i, w, h); }}}}; }})({}, {})",
        script(bicraft_engine::chart_pack::layout_script()),
        script(bicraft_engine::table_pack::layout_script())
    );
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

#[test]
fn the_chart_visuals_draw_alike_in_every_language() {
    let mut lib = String::from("({");
    for d in bicraft_engine::bvis::DEFS {
        lib.push_str(&format!(
            "{:?}: {},",
            d.kind,
            bicraft_engine::bvis::layout_script(d.kind)
                .unwrap()
                .trim_end()
                .trim_end_matches(';')
        ));
    }
    lib.push_str("})");
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    for (name, kind, data, opts, w, h) in crate::bvis_tests::cases() {
        if data["locale"].as_str().is_some_and(|l| l.starts_with("fr")) {
            continue;
        }
        for (_, culture) in others() {
            let mut data = data.clone();
            data["locale"] = json!(culture);
            let out = bvis::layout_json(kind, &bvis::Data::from_json(&data), &opts, w, h);
            rust.push((format!("{name} ({culture})"), out));
            cases.push(json!({"kind": kind, "data": data, "opts": opts, "w": w, "h": h}));
        }
    }
    let body = "var V = M[c.kind]; var o = {units: [], hits: []}; \
                return V.turn(V.layoutSaid(V.layout, V.dataFromJson(c.data), c.opts, c.w, c.h, o), c.opts, c.data.locale || '', c.w);";
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

#[test]
fn the_spec_visual_draws_alike_in_every_language() {
    let mut cases = Vec::new();
    let mut rust = Vec::new();
    for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
        if data["locale"].as_str().is_some_and(|l| l.starts_with("fr")) {
            continue;
        }
        let Ok(parsed) = spec::parse(&sp) else { continue };
        for (_, culture) in others() {
            let mut data = data.clone();
            data["locale"] = json!(culture);
            rust.push((
                format!("{name} ({culture})"),
                spec::layout_json(&parsed, &spec::SpecData::from_json(&data), w, h),
            ));
            cases.push(json!({"spec": sp, "data": data, "w": w, "h": h}));
        }
    }
    let body = "return M.layout(M.parse(c.spec), M.dataFromJson(c.data), c.w, c.h);";
    let lib = bicraft_engine::spec_visual::layout_script().unwrap();
    if let Some(ts) = node(&lib, body, &cases) {
        compare(&ts, &rust);
    }
}

/// A number written with a column's format string takes the same marks in both drawers, whatever
/// the language.
#[test]
fn formatted_numbers_match_in_every_language() {
    let formats = [
        "#,0",
        "#,0.00",
        "0.0%",
        "#,0.0,,\"M\"",
        "0.00E+00",
        "\\$#,0.00;(\\$#,0.00)",
        // a dynamic format that writes the value out has no digit of it (G345)
        "\"2 h 05\"",
        "\"-\"",
        "#,0;\"neg\"",
        "# ##0 \"€\"",
        "h:mm",
    ];
    let values = [0.0, 0.5, 7.5, -1234.5, 98_765.432, 1_234_567.891, 0.256];
    let mut cases = Vec::new();
    let mut rust: Vec<(String, Value)> = Vec::new();
    for (lang, _) in visual_words::languages() {
        for f in formats {
            for v in values {
                // a Gauge / KPI+ card writes its value with the whole format string
                let input = json!({"rows": [[null, v]], "formats": ["", f], "lang": lang,
                                   "options": {"gaugeStyle": "kpi"}});
                let out = chart_pack::layout("gauge", &input, 900.0, 400.0).json();
                rust.push((format!("{v} as {f} ({lang})"), out["prims"].clone()));
                cases.push(input);
            }
        }
    }
    let lib = bicraft_engine::chart_pack::layout_script().unwrap();
    if let Some(ts) = node(&lib, "return M.layout('gauge', c, 900, 400).prims;", &cases) {
        compare(&ts, &rust);
    }
    let text = |lang: &str| -> BTreeMap<String, ()> {
        rust.iter()
            .filter(|(n, _)| n.starts_with("1234567.891 as #,0.00 ") && n.ends_with(&format!("({lang})")))
            .flat_map(|(_, p)| p.as_array().unwrap().iter())
            .filter_map(|p| p["text"].as_str().map(|t| (t.to_string(), ())))
            .collect()
    };
    for (lang, want) in [
        ("de", "1.234.567,89"),
        ("ja", "1,234,567.89"),
        ("pt", "1.234.567,89"),
    ] {
        assert!(text(lang).contains_key(want), "{lang}: {:?}", text(lang).keys());
    }
}

/// The texts a layout draws.
fn texts(kind: &str, input: &Value, w: f64, h: f64) -> Vec<String> {
    let out = chart_pack::layout(kind, input, w, h).json();
    let l = out["prims"].as_array().unwrap().iter();
    l.filter_map(|p| p["text"].as_str().map(str::to_string)).collect()
}

/// The card, the list slicer and the matrix write their own words, and the marks of their numbers, in
/// the reader's language (G377).
#[test]
fn the_card_the_slicer_and_the_matrix_speak_the_readers_language() {
    for (lang, blank, all, amount) in [
        ("fr", "(Vide)", "Tout sélectionner", "1\u{a0}234,5"),
        ("de", "(Leer)", "Alles auswählen", "1.234,5"),
        ("ja", "(空白)", "すべて選択", "1,234.5"),
    ] {
        assert_eq!(visual_words::word(lang, "(Blank)"), blank);
        let slicer = json!({"rows": [["a"], [null]], "lang": lang, "options": {"selectAll": true}});
        let l = texts("slicer", &slicer, 240.0, 200.0);
        assert!(
            l.contains(&all.to_string()) && l.contains(&blank.to_string()),
            "{lang}: {l:?}"
        );
        let matrix = json!({"body": [{"label": "a", "cells": [1234.5]}], "cols": [{"path": [], "ids": [], "v": 0}],
                            "names": ["Sales"], "formats": ["#,0.0"], "lang": lang});
        let l = texts("matrix", &matrix, 300.0, 200.0);
        assert!(l.contains(&amount.to_string()), "{lang}: {l:?}");
    }
}

/// An axis shortens its numbers with the culture's own suffix when no display unit is set (G311).
#[test]
fn shortened_numbers_take_the_cultures_units() {
    let rows: Value = (0..5).map(|i| json!([i, null, i * 1_000_000, null])).collect();
    for (lang, want) in [
        ("en", "2M"),
        ("fr", "2\u{a0}M"),
        ("de", "2\u{a0}Mio."),
        ("pt", "2\u{a0}mi"),
    ] {
        let input = json!({"rows": rows, "lang": lang, "names": ["Day", "", "Sales", ""]});
        let l = texts("linearea", &input, 600.0, 300.0);
        assert!(l.contains(&want.to_string()), "{lang}: {l:?}");
    }
}

/// Long Japanese and Chinese names, each character as wide as it is high, stay inside the visual (G311).
#[test]
fn wide_characters_stay_inside() {
    const LONG: &str = "東京都千代田区丸の内一丁目九番地一号東京駅前営業所";
    const ZH: &str = "北京市朝阳区建国门外大街甲六号国际贸易中心销售办公室";
    let cards = json!({"rows": [[LONG, 5], [ZH, 7]], "categoryName": "支店", "names": [LONG], "formats": [], "lang": "ja"});
    let slicer =
        json!({"rows": [[LONG], [ZH]], "lang": "ja", "options": {"searchBox": true, "headingText": ZH}});
    let matrix = json!({"body": [{"label": LONG, "cells": [5]}], "cols": [{"path": [ZH], "ids": [0], "v": 0}],
                        "names": [LONG], "formats": [], "rowName": ZH, "lang": "zh"});
    let mekko = json!({"rows": [[LONG, ZH, 5], [ZH, LONG, 6]], "names": [LONG, ZH, LONG], "lang": "ja"});
    let mut errors = Vec::new();
    for (kind, input, w) in [
        ("card", &cards, 180.0),
        ("slicer", &slicer, 180.0),
        ("matrix", &matrix, 260.0),
        ("mekko", &mekko, 400.0),
    ] {
        let out = chart_pack::layout(kind, input, w, 240.0).json();
        let mut wide = 0;
        for p in out["prims"].as_array().unwrap() {
            let Some(t) = p["text"].as_str().filter(|t| !t.is_ascii()) else {
                continue;
            };
            wide += 1;
            let (x, size) = (p["x"].as_f64().unwrap(), p["size"].as_f64().unwrap());
            let len = t.chars().count() as f64 * size;
            let left = match p["anchor"].as_str().unwrap() {
                "start" => x,
                "end" => x - len,
                _ => x - len / 2.0,
            };
            if p["rotate"] == 0.0 && (left < -1.0 || left + len > w + 1.0) {
                errors.push(format!("{kind}: {t} from {left} to {} in {w}", left + len));
            }
        }
        assert!(wide > 0, "{kind} draws no name");
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// What the Spec visual says of a broken spec is in the reader's language, place and values included;
/// the other visuals' packages do not carry these phrases (G311).
#[test]
fn a_broken_spec_is_explained_in_the_readers_language() {
    let pkg = package_json(
        bicraft_engine::spec_visual::SPEC_GUID,
        &bicraft_engine::spec_visual::package_bytes().unwrap(),
    );
    let phrase = visual_words::word("de", "two colours are needed");
    for (kind, p) in packages() {
        let js = p["content"]["js"].as_str().unwrap();
        assert_eq!(js.contains(phrase), kind == "spec", "{kind}");
    }
    let lib = format!(
        "(function () {{ {}\n{}\nvar V = {}.default; return function (spec, locale) {{\n\
           var el = new El('div'), v = V.create({{element: el, host: makeHost(locale)}});\n\
           var dv = dataView([col('C', 'category', ['a'])], [col('N', 'values', [1])], {{spec: {{json: spec}}}});\n\
           v.update({{dataViews: [dv], viewport: {{width: 400, height: 300}}, type: 2}});\n\
           var said = []; (function walk(e) {{ if (e.textContent) {{ said.push(e.textContent); }} e.children.forEach(walk); }})(el);\n\
           return said.join('|');\n\
         }}; }})()",
        crate::chart_pack_tests::DOM,
        pkg["content"]["js"].as_str().unwrap(),
        bicraft_engine::spec_visual::SPEC_GUID,
    );
    let bar = r#"{"marks": [{"type": "bar", "opacity": 7}]}"#;
    let key = r#"{"marks": [{"type": "bar"}], "colour": 1}"#;
    let cases = [(bar, "en-US"), (bar, "de-DE"), (bar, "ja-JP"), (key, "fr-FR")]
        .map(|(spec, locale)| json!({"spec": spec, "locale": locale}));
    let Some(got) = node(&lib, "return M(c.spec, c.locale);", &cases) else {
        return;
    };
    for (i, want) in [
        "The spec cannot be drawn: marks[0].opacity: a number from 0 to 1 is needed",
        "Die Spezifikation kann nicht gezeichnet werden: marks[0].opacity: eine Zahl von 0 bis 1 wird benötigt",
        "仕様を描けません：marks[0].opacity：0から1までの数値が必要です",
        "La spécification ne peut pas être dessinée : spec : clé inconnue `colour` (permises : ",
    ]
    .iter()
    .enumerate()
    {
        assert!(got[i].as_str().is_some_and(|s| s.contains(want)), "{want}: {}", got[i]);
    }
}

/// The previous value and the target are written with their own formats, the difference with the
/// field's: a value in millions does not make the thousands beside it "0.0M".
#[test]
fn a_gauges_reference_keeps_its_own_format() {
    let rows = json!([["2024-01-01", 40000, 40000], ["2024-02-01", 1500000, 40000]]);
    let mut cases = Vec::new();
    for to in ["previous", "target"] {
        cases.push(
            json!({"rows": rows, "formats": ["", "#,0", "#,0"], "names": ["", "V", "T"],
            "own": [null, ["#,0,\"K\"", "#,0.0,,\"M\""], null],
            "options": {"gaugeStyle": "kpi", "compareTo": to}, "lang": "en"}),
        );
    }
    let texts = |v: &Value| -> Vec<String> {
        let prims = v["prims"].as_array().unwrap();
        prims
            .iter()
            .filter_map(|p| p["text"].as_str().map(str::to_string))
            .collect()
    };
    let mut drawn: Vec<Value> = cases
        .iter()
        .map(|c| chart_pack::layout("gauge", c, 700.0, 400.0).json())
        .collect();
    let lib = bicraft_engine::chart_pack::layout_script().unwrap();
    if let Some(ts) = node(&lib, "return M.layout('gauge', c, 700, 400);", &cases) {
        drawn.extend(ts.as_array().unwrap().iter().cloned());
    }
    for (i, d) in drawn.iter().enumerate() {
        let t = texts(d);
        assert!(t.iter().any(|t| t == "1.5M"), "{t:?}");
        assert!(!t.iter().any(|t| t.contains("0.0M")), "{t:?}");
        let want = if i % 2 == 0 {
            "Previous: 40K"
        } else {
            "Target: 40,000"
        };
        assert!(t.iter().any(|t| t == want), "{want}: {t:?}");
        assert!(t.iter().any(|t| t.starts_with("+1,460,000")), "{t:?}");
    }
}

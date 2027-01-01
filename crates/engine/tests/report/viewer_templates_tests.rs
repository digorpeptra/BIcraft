//! The HTML viewer's page against the renderer (G315): the built-in report templates drawn by both, text by text,
//! and the format strings each writes a value with.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Map, Value, json};

/// The differences known and left, by template, visual type and text (`renderer` or `page`): none.
/// (A visual the page shows as the renderer's own picture is compared by that picture's presence.)
const KNOWN: [(&str, &str, &str); 0] = [];

/// Template `id`'s snapshot once its data is in, with its images and the pictures of the visuals the
/// page does not draw, as `bicraft-cli view` publishes it.
pub(crate) fn snapshot_of(id: &str, lang: &str) -> (Value, HashMap<String, Arc<[u8]>>) {
    let mut s = bicraft_engine::Session::new();
    s.execute("template.new", &json!({"id": id, "lang": lang}))
        .unwrap();
    let mut snap = s.snapshot();
    for _ in 0..500 {
        if !bicraft_engine::watch::data_pending(&snap) {
            break;
        }
        s.background_work();
        std::thread::sleep(std::time::Duration::from_millis(20));
        snap = s.snapshot();
    }
    assert!(!bicraft_engine::watch::data_pending(&snap), "{id} {lang}");
    let assets: HashMap<_, _> = s
        .snapshot_assets()
        .into_iter()
        .map(|a| (a.id.clone(), a.bytes.clone()))
        .collect();
    bicraft_engine::view_drawings::add_drawings(&mut snap, &assets);
    (snap, assets)
}

/// The renderer's character widths by weight (one em), which the page measures its texts with here: those
/// of Segoe UI and, in `faces`, those of each other font the report names, with what its pairs add.
fn widths(fonts: &bicraft_render::FontBook, snap: &Value) -> Value {
    let other = "\u{2009}\u{202f}–—‘’“”…€−×▲▼●■·÷≥≤";
    let mut pairs: BTreeSet<[char; 2]> = BTreeSet::new();
    let mut families: BTreeSet<String> = BTreeSet::new();
    written_in(snap, &mut pairs, &mut families);
    let of = |family: &str, italic: bool, w: u16| -> Map<String, Value> {
        let f = bicraft_render::Font::new(family, 100.0).weight(w).italic(italic);
        let em = |t: &str| fonts.measure(&f, t) / 100.0;
        let mut out: Map<String, Value> = (' '..='\u{24f}')
            .chain(other.chars())
            .map(|c| (c.to_string(), json!(em(&c.to_string()))))
            .collect();
        for [a, b] in pairs.iter().filter(|_| family != "Segoe UI") {
            let both = format!("{a}{b}");
            let added = em(&both) - em(&a.to_string()) - em(&b.to_string());
            if added.abs() > 1e-4 {
                out.insert(both, json!(added));
            }
        }
        out
    };
    let weights = |family: &str, italic: bool| {
        let [a, b, c] = [400, 600, 700].map(|w| of(family, italic, w));
        json!({"400": a, "600": b, "700": c})
    };
    let mut out = weights("Segoe UI", false);
    let mut faces = Map::new();
    for list in &families {
        let first = list.split(',').next().unwrap_or("").trim().trim_matches('\'');
        // the weights of Segoe UI are its faces, which the page asks for by weight
        if !first.starts_with("Segoe UI") {
            faces.insert(first.to_string(), weights(list, false));
            faces.insert(format!("italic {first}"), weights(list, true));
        }
    }
    out["faces"] = Value::Object(faces);
    out
}

/// The pairs of characters of every text of `v`, and the lists of fonts it names.
fn written_in(v: &Value, pairs: &mut BTreeSet<[char; 2]>, families: &mut BTreeSet<String>) {
    match v {
        Value::String(t) if t.len() < 400 => {
            let all: Vec<char> = t.chars().chain(['…']).collect();
            pairs.extend(all.array_windows::<2>().copied());
        }
        Value::Array(a) => a.iter().for_each(|x| written_in(x, pairs, families)),
        Value::Object(o) => {
            for (k, x) in o {
                if let (true, Some(f)) = (["font_family", "font_face"].contains(&k.as_str()), x.as_str()) {
                    families.insert(f.to_string());
                }
                written_in(x, pairs, families);
            }
        }
        _ => {}
    }
}

/// The words of a drawing as `word size colour weight`, sorted: lines may break elsewhere.
fn words(runs: impl Iterator<Item = (String, f64, String, u64)>) -> Vec<String> {
    let mut out: Vec<String> = runs
        .flat_map(|(t, px, c, w)| {
            t.split_whitespace()
                .map(|t| format!("{t} {px:.1}px {c} {w}"))
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out
}

/// What `a` has and `b` has not, each as many times as it is missing.
fn beyond(a: &[String], b: &[String]) -> Vec<String> {
    let mut left = b.to_vec();
    a.iter()
        .filter(|x| match left.iter().position(|y| y == *x) {
            Some(i) => {
                left.swap_remove(i);
                false
            }
            None => true,
        })
        .cloned()
        .collect()
}

/// The differences of template `id` in `lang`, and the visuals compared.
fn compare(id: &str, lang: &str) -> (Vec<String>, usize) {
    let (snap, assets) = snapshot_of(id, lang);
    compare_pages((id, lang), &snap, &assets)
}

/// The differences between the pages of `snap` as the page and the renderer draw them.
fn compare_pages(
    (id, lang): (&str, &str),
    snap: &Value,
    assets: &HashMap<String, Arc<[u8]>>,
) -> (Vec<String>, usize) {
    let fonts = bicraft_render::FontBook::bundled_only();
    let Some(out) =
        crate::viewer_page::draw_with_node(&json!([{"snapshot": snap, "widths": widths(&fonts, snap)}]))
    else {
        return (Vec::new(), 0);
    };
    let opts = bicraft_render::RenderOptions {
        system_fonts: false,
        text_dump: true,
        raw: true,
        ..Default::default()
    };
    let (mut diffs, mut n) = (Vec::new(), 0);
    for (i, drawn) in out[0].as_array().unwrap().iter().enumerate() {
        let img = bicraft_render::render_page(snap, i, assets, &fonts, &opts).unwrap();
        for v in &img.visuals {
            let page = &drawn[&v.name];
            let at = format!("{id} {lang} page {} {} {}", i + 1, v.visual_type, v.name);
            if page["error"].is_string() {
                diffs.push(format!("{at}: {}", page["error"]));
                continue;
            }
            // a group, a visual outside the page
            if v.status == "skipped" || (v.texts.is_empty() && page.is_null()) {
                continue;
            }
            // BIcraft's own visuals run in frames of their own, which this drawing has not
            // (`chart_pack_tests` and `table_pack_tests` compare them)
            if page.is_null() && v.visual_type.starts_with("bicraft") {
                continue;
            }
            n += 1;
            if page == "picture" {
                continue;
            }
            let ours = words(img.texts[v.texts.clone()].iter().map(|r| {
                let c = format!("#{:02x}{:02x}{:02x}", r.color.0, r.color.1, r.color.2);
                // Segoe UI has no 500 face: the renderer draws semibold, which the page asks for
                let w = if r.weight == 500 { 600 } else { r.weight };
                (r.text.clone(), f64::from(r.size), c, u64::from(w))
            }));
            let theirs = words(page.as_array().into_iter().flatten().map(|t| {
                (
                    t["text"].as_str().unwrap_or("").to_string(),
                    t["px"].as_f64().unwrap_or(0.0),
                    t["color"].as_str().unwrap_or("").to_string(),
                    t["weight"].as_u64().unwrap_or(0),
                )
            }));
            for (who, l) in [
                ("renderer", beyond(&ours, &theirs)),
                ("page", beyond(&theirs, &ours)),
            ] {
                let l: Vec<String> = l
                    .into_iter()
                    .filter(|t| {
                        let known = |k: &(&str, &str, &str)| {
                            k.0 == id && k.1 == v.visual_type && *t == format!("{who} {}", k.2)
                        };
                        !KNOWN.iter().any(known)
                    })
                    .take(6)
                    .collect();
                if !l.is_empty() {
                    diffs.push(format!("{at}: only the {who} has {l:?}"));
                }
            }
        }
    }
    (diffs, n)
}

/// G315: every text of the built-in report templates, in English and in French, is written by the page
/// as the renderer writes it: the same words, sizes, colours and weights.
#[test]
fn the_page_writes_the_templates_as_the_renderer_does() {
    let mut jobs: Vec<(String, &str)> = bicraft_templates::ids()
        .into_iter()
        .flat_map(|id| [(id.clone(), "en"), (id, "fr")])
        .collect();
    let all = jobs.len();
    let mut done = Vec::new();
    while !jobs.is_empty() {
        let some: Vec<_> = jobs.split_off(jobs.len().saturating_sub(4));
        std::thread::scope(|s| {
            let runs: Vec<_> = some
                .iter()
                .map(|(id, lang)| s.spawn(move || compare(id, lang)))
                .collect();
            done.extend(runs.into_iter().map(|r| r.join().unwrap()));
        });
    }
    let n: usize = done.iter().map(|d| d.1).sum();
    let diffs: Vec<String> = done.into_iter().flat_map(|d| d.0).collect();
    assert!(diffs.is_empty(), "{} differ:\n{}", diffs.len(), diffs.join("\n"));
    // nothing drawn at all without node
    assert!(n == 0 || n > all * 10, "{n} visuals compared");
}

/// A text too long for its place is cut by the page at the letter where the renderer cuts it, in its own
/// font: a title and a subtitle, the figure and the name of a card, a button.
#[test]
fn the_page_cuts_a_text_in_its_font_where_the_renderer_does() {
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("model.new", json!({"name": "Long"}));
    run(
        "table.enter_data",
        json!({"name": "T", "columns": [{"name": "G", "type": "text"}, {"name": "X", "type": "whole"}],
               "rows": [["Amsterdam", 3], ["Wolverhampton", 5]]}),
    );
    let long = "A wide word that no narrow card can hold in one line, whatever its font may be";
    run(
        "measure.add",
        json!({"table": "T", "name": "Something said at length", "expression": format!("\"{long}\"")}),
    );
    run(
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[X])"}),
    );
    run("report.new", json!({"base_theme": "none"}));
    let fonts = [
        "Georgia",
        "Arial",
        "Times New Roman",
        "Courier New",
        "Cambria",
        "Calibri",
    ];
    let chart = json!([{"role": "Category", "field": "T[G]"}, {"role": "Y", "field": "[Total]"}]);
    let card = json!([{"role": "Data", "field": "[Something said at length]"}]);
    for font in fonts {
        run("page.add", json!({"display_name": font}));
        for k in 0..3 {
            for (y, kind, fields) in [(20, "columnChart", &chart), (220, "cardVisual", &card)] {
                run(
                    "visual.add",
                    json!({"page": font, "visual_type": kind, "x": 20 + k * 400, "y": y,
                           "width": 300 + k * 17, "height": 180, "fields": fields}),
                );
            }
            run(
                "button.add",
                json!({"page": font, "kind": "blank", "x": 20 + k * 400, "y": 420, "width": 200 + k * 17, "height": 40}),
            );
        }
    }
    let mut snap = s.snapshot();
    for p in snap["report"]["pages"].as_array_mut().unwrap() {
        let font = p["display_name"].clone();
        let Some(all) = p["visuals"].as_array_mut() else {
            continue;
        };
        for (i, v) in all.iter_mut().enumerate() {
            let (bold, italic) = (i / 3 == 1, i / 3 == 2);
            let of = |size: f64| json!({"show": true, "text": long, "font_family": font, "font_size": size, "bold": bold, "italic": italic});
            v["format"]["title"] = of(14.0);
            v["format"]["subtitle"] = of(11.5);
            if v["type"] == "cardVisual" {
                v["format"]["card"] = json!({"value": of(16.0), "label": of(22.0)});
            }
            if v["type"] == "actionButton" {
                v["format"]["title"] = json!({"show": false});
                v["format"]["button_text"] = of(13.0);
                v["button"] = json!({"text": long, "show_text": true});
            }
        }
    }
    let (diffs, n) = compare_pages(("long texts", "en"), &snap, &HashMap::new());
    assert!(diffs.is_empty(), "{} differ:\n{}", diffs.len(), diffs.join("\n"));
    assert!(n == 0 || n >= fonts.len() * 9, "{n} visuals compared");
}

/// G646: a table and a matrix are written by the page as the renderer writes them: long identifiers with
/// every digit, named number formats, texts among a matrix's values, more columns than 24, more values
/// than four.
#[test]
fn the_page_writes_tables_and_matrices_as_the_renderer_does() {
    for culture in ["en-US", "fr-FR", "de-CH", "ja-JP"] {
        let mut s = bicraft_engine::Session::new();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        run("model.new", json!({"name": "Wide", "culture": culture}));
        let m = r#"#table(type table [G=text, Id=Int64.Type, Day=datetime, X=number], {
            {"a", 9007199254740993, #datetime(2025,3,4,15,30,0), 1234.5},
            {"b", 1234567890123456789, #datetime(2025,11,30,0,0,0), -0.25},
            {"c", 1000000000000001, null, 0}})"#;
        run("table.import", json!({"name": "T", "m": m}));
        let mut fields: Vec<String> = ["G", "Id", "Day"].iter().map(|c| format!("T[{c}]")).collect();
        let formats = [
            "Currency",
            "Percent",
            "Fixed",
            "Standard",
            "General Number",
            "#,0.###",
            "+0.0;-0.0;none",
        ];
        for i in 0..28 {
            let (dax, format) = match i {
                0 => ("MAX(T[Id])", "#,0"),
                1 => ("\"best \" & MAX(T[G])", ""),
                2 => ("MAX(T[Id])", "0"),
                i => ("SUM(T[X])", formats[i % formats.len()]),
            };
            let name = format!("M{i}");
            let p = json!({"table": "T", "name": name, "expression": dax, "format_string": format});
            run("measure.add", p);
            fields.push(format!("[{name}]"));
        }
        // (the page draws no action buttons over a table, as Fluent 2 has them)
        run("report.new", json!({"base_theme": "none"}));
        for (page, kind) in [("Table", "tableEx"), ("Matrix", "pivotTable")] {
            run("page.add", json!({"display_name": page}));
            let fields: Vec<Value> = fields
                .iter()
                .enumerate()
                .filter(|(i, _)| kind == "tableEx" || *i == 0 || *i > 2)
                .map(|(i, f)| {
                    let role = if i == 0 && kind == "pivotTable" {
                        "Rows"
                    } else {
                        "Values"
                    };
                    json!({"role": role, "field": f})
                })
                .collect();
            let p = json!({"page": page, "visual_type": kind, "x": 0, "y": 0, "width": 6000, "height": 300,
                           "fields": fields});
            run("visual.add", p);
        }
        let snap = s.snapshot();
        let (diffs, n) = compare_pages(("tables", culture), &snap, &HashMap::new());
        assert!(diffs.is_empty(), "{} differ:\n{}", diffs.len(), diffs.join("\n"));
        assert!(n == 0 || n >= 2, "{n} visuals compared");
    }
}

/// G315: a value is written with its whole format string, as the renderer writes it: sections,
/// literal text, scaling commas, scientific, and the months' short names of each culture.
#[test]
fn format_strings_are_written_as_the_renderer_does() {
    let numbers = [
        0.0,
        0.004,
        0.125,
        0.9394,
        1.0,
        -0.2,
        -5.0,
        12.5,
        999.995,
        1234.567,
        -1234.5,
        86_400.0,
        2_675_000.0,
        -3.2e9,
    ];
    let formats = [
        "0%",
        "+0.0%;-0.0%;0.0%",
        "#,0;(#,0);\"-\"",
        "#,0,;(#,0,);0",
        "+#,0;−#,0;0",
        "\"€\"#,0.00\"M\"",
        "#,0.0,,\" M€\"",
        "€#,0",
        "+€#,0;−€#,0;€0",
        "0.0\"×\"",
        "#,0\" min\"",
        "\"▲ \"+0.0%;\"▼ \"-0.0%;0.0%",
        "\\$#,0.00;(\\$#,0.00);\\$#,0.00",
        "000 000",
        "0.00E+00",
        "General Number",
        "#,0.###",
        "0.## \"kg\"",
        "\"n/a\"",
        "",
    ];
    let mut cases = Vec::new();
    for culture in ["en-US", "fr-FR", "de-DE", "es-ES"] {
        for f in formats {
            for x in numbers {
                cases.push((culture.to_string(), f, json!(x), "measure", "double"));
            }
        }
    }
    for culture in month_cultures() {
        for f in ["MMM yyyy", "d MMM yy"] {
            for m in 1..=12 {
                let day = json!(format!("2026-{m:02}-09"));
                cases.push((culture.clone(), f, day, "column", "dateTime"));
            }
        }
        // the names of the days and of the months, which a browser writes otherwise in some cultures
        for f in ["dddd d mmmm yyyy", "ddd", "dddd", "mmmm yyyy"] {
            for m in 1..=12 {
                let day = json!(format!("2026-{m:02}-{:02}", m + 1));
                cases.push((culture.clone(), f, day, "column", "dateTime"));
            }
        }
        // the order and the separators of a date, the minus sign and the groups of digits
        for f in ["", "dd/mm/yyyy hh:nn"] {
            let moment = json!("2026-08-09T15:04:05");
            cases.push((culture.clone(), f, moment, "column", "dateTime"));
        }
        for f in ["", "#,0.0", "\\$#,0.00;(\\$#,0.00)", "0.0;-0.0;zero"] {
            for x in [-1_234_567.25, 0.0] {
                cases.push((culture.clone(), f, json!(x), "measure", "double"));
            }
        }
    }
    // the names and the marks each culture's snapshot gives the page: it writes as the renderer whatever
    // release of CLDR its browser follows (G841)
    let mut models: HashMap<String, Value> = HashMap::new();
    for (culture, ..) in &cases {
        models.entry(culture.clone()).or_insert_with(|| {
            let mut s = bicraft_engine::Session::new();
            s.execute("model.new", &json!({"name": "M", "culture": culture}))
                .unwrap();
            s.snapshot()["model"].clone()
        });
    }
    let input: Vec<Value> = cases
        .iter()
        .map(|(c, f, x, kind, ty)| {
            json!({"culture": c, "format": f, "value": x, "kind": kind, "type": ty, "model": models[c]})
        })
        .collect();
    let Some(out) = crate::viewer_page::draw_with_node(&json!([{"formats": input}])) else {
        return;
    };
    let mut diffs = Vec::new();
    for ((culture, f, x, kind, ty), page) in cases.iter().zip(out[0].as_array().unwrap()) {
        // the page writes a narrow no-break space as a plain one
        let plain = |t: &str| t.replace('\u{202f}', "\u{a0}");
        let ours = plain(&bicraft_render::value_text(x, f, kind, ty, culture));
        if plain(page.as_str().unwrap_or("")) != ours {
            diffs.push(format!("{culture} {f:?} of {x}: {ours:?}, the page {page}"));
        }
    }
    assert!(diffs.is_empty(), "{} differ:\n{}", diffs.len(), diffs.join("\n"));
}

/// The cultures of the page's table of short month names.
fn month_cultures() -> Vec<String> {
    let js = crate::viewer_page::script();
    let from = js.find("const MABBR = {").expect("the months' table");
    let table = &js[from..];
    let table = &table[..table.find("\n};").expect("its end")];
    let all: Vec<String> = table
        .lines()
        .skip(1)
        .filter_map(|l| Some(l.trim().strip_prefix('\'')?.split('\'').next()?.to_string()))
        .collect();
    assert!(all.len() > 50, "{} cultures", all.len());
    all
}

/// G315: the picture of a visual the page does not draw has nothing of the page behind it, whose own
/// colour and image are the reader's page's.
#[test]
fn a_visuals_picture_is_transparent_around_its_drawing() {
    let mut s = bicraft_engine::Session::new();
    s.execute("template.new", &json!({"id": "project-portfolio"}))
        .unwrap();
    let mut snap = s.snapshot();
    let gantt = |snap: &Value| -> Value {
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        all.iter().find(|v| v["type"] == "ganttChart").unwrap().clone()
    };
    for _ in 0..500 {
        if !bicraft_engine::watch::data_pending(&snap) {
            break;
        }
        s.background_work();
        std::thread::sleep(std::time::Duration::from_millis(20));
        snap = s.snapshot();
    }
    let assets = s
        .snapshot_assets()
        .into_iter()
        .map(|a| (a.id.clone(), a.bytes.clone()))
        .collect();
    // square, as `image_rgba` reads it
    for v in snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap() {
        v["width"] = json!(128);
        v["height"] = json!(128);
    }
    let pictures = bicraft_engine::view_drawings::add_drawings(&mut snap, &assets);
    let id = gantt(&snap)["drawing"]["asset"].clone();
    let png = pictures
        .iter()
        .find(|a| a.id == id)
        .expect("a picture of the Gantt");
    let rgba = bicraft_render::image_rgba(&png.bytes, 256).unwrap();
    let alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    assert!(alpha.contains(&0), "the page shows through");
    assert!(alpha.contains(&255), "the bars are drawn");
}

/// Identifiers past 2^53 in the headers of a matrix, two of which share the nearest double, are two rows and
/// two columns of the page as of the renderer, each with its own figure (G646); a click sends the digits.
#[test]
fn long_identifiers_are_apart_in_the_headers_of_a_matrix() {
    let mut s = bicraft_engine::Session::new();
    let run = |s: &mut bicraft_engine::Session, id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    };
    run(&mut s, "model.new", json!({"name": "Ids"}));
    let m = "#table(type table [Id = Int64.Type, Side = Int64.Type, Amount = Int64.Type], {\
             {9007199254740992, 9007199254740996, 11}, {9007199254740993, 9007199254740996, 220}, \
             {9007199254740993, 9007199254740997, 3300}, {9007199254740995, 9007199254740997, 44000}})";
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "Total", "expression": "SUM(T[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (y, columns) in [(0, false), (320, true)] {
        let mut fields = json!([{"role": "Rows", "field": "T[Id]"}, {"role": "Values", "field": "[Total]"}]);
        if columns {
            fields
                .as_array_mut()
                .unwrap()
                .push(json!({"role": "Columns", "field": "T[Side]"}));
        }
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "pivotTable", "x": 0, "y": y, "width": 900, "height": 300, "fields": fields}),
        );
    }
    let snap = s.snapshot();
    let (mut diffs, n) = compare_pages(("long ids", "en"), &snap, &HashMap::new());
    // (the Filter button over a matrix is the renderer's alone)
    diffs.retain(|d| !d.ends_with("has [\"(0) 12.0px #242424 400\", \"Filter 12.0px #242424 400\"]"));
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    if n > 0 {
        assert_eq!(n, 2);
        let out = crate::viewer_page::draw_with_node(&json!([{"snapshot": snap}])).unwrap();
        for id in [
            "9007199254740992",
            "9007199254740993",
            "9007199254740995",
            "3,300",
        ] {
            assert!(json!(out).to_string().contains(id), "{id}");
        }
    }
}

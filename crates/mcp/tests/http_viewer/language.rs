//! The reader's language on a server (docs/server/server-mode.md, "The reader's language"): two readers of one
//! report side by side, each in their own; which of the token, the page, the browser and the server
//! decides; and nothing kept for one language given in another.

use super::*;
use bicraft_engine::{Session, UiLanguage};

const FR: &str = "Accept-Language: fr-FR,fr;q=0.9,en;q=0.8\r\n";
const JA: &str = "Accept-Language: ja,en;q=0.5\r\n";

/// The phrases of language `tag`, from the engine's own tables.
fn phrases(tag: &str) -> Value {
    let mut s = Session::new();
    s.ui_language = UiLanguage::parse(tag).unwrap();
    let ui = s.snapshot()["ui"].clone();
    assert_eq!(ui["fallback"], Value::Null, "{tag}");
    ui["strings"].clone()
}

fn said(page: &str) -> String {
    format!("X-Bicraft-Language: {page}\r\n")
}

/// `words.pbip`: a chart of an implicit sum by a column holding a blank, a slicer and one of BIcraft's own
/// visuals; its numbers are written as in German. Returns the names of the first two.
fn words(a: SocketAddr, ed: &str) -> (String, String) {
    let sales = r#"#table({"Region", "Amount"}, {{"East", 1234.5}, {null, 20.25}})"#;
    let column = |name: &str, ty: &str| json!({"table": "Sales", "name": name, "data_type": ty});
    for (id, p) in [
        ("model.new", json!({"name": "Words", "culture": "de-DE"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        ("column.add", column("Region", "string")),
        ("column.add", column("Amount", "double")),
        ("report.new", json!({})),
        ("page.rename", json!({"page": "Page 1", "display_name": "Main"})),
    ] {
        run(a, ed, id, p);
    }
    let add = |ty: &str, (x, y): (u32, u32), fields: Value| {
        let p = json!({"page": "Main", "visual_type": ty, "x": x, "y": y, "width": 600, "height": 300,
                       "fields": fields});
        let v = run(a, ed, "visual.add", p);
        v["visual"].as_str().unwrap().to_string()
    };
    let region = json!({"role": "Category", "field": "Sales[Region]"});
    let amount = json!({"role": "Y", "field": "Sum(Sales[Amount])"});
    let chart = add("clusteredColumnChart", (0, 0), json!([region, amount]));
    let slicer = add(
        "slicer",
        (0, 310),
        json!([{"role": "Values", "field": "Sales[Region]"}]),
    );
    // one of BIcraft's own visuals, whose axis says thousands
    let own = json!([{"role": "category", "field": "Sales[Region]"}, {"role": "values", "field": "Sum(Sales[Amount])"}]);
    add("bicraftSpec", (620, 0), own);
    // and a table, under its buttons
    add(
        "tableEx",
        (620, 310),
        json!([{"role": "Values", "field": "Sales[Region]"}]),
    );
    run(a, ed, "file.save_as", json!({"path": "words.pbip"}));
    (chart, slicer)
}

/// The view's snapshot once every visual has its data.
fn whole(a: SocketAddr, auth: &str, p: &Page) -> Value {
    for _ in 0..100 {
        let snap = state(a, auth, p);
        let waits = snap["report"]["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|p| p["visuals"].as_array().into_iter().flatten())
            .any(|v| v["data"].is_null());
        if !waits {
            return snap;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the visuals never got their data")
}

fn title(snap: &Value, name: &str) -> String {
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let v = visuals.iter().find(|v| v["name"] == name).unwrap();
    v["auto_title"].as_str().unwrap_or_default().to_string()
}

/// The auto title of the chart in the words of `strings`.
fn chart_title(strings: &Value) -> String {
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let sum = text(&strings["aggregations"]["sum"]).replace("{0}", "Amount");
    let t = text(&strings["title_by"]);
    let mut t = t.replace("{v}", &sum).replace("{c}", "Region");
    if let Some(first) = t.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    t
}

/// The PDF a view exports, as text.
fn pdf(a: SocketAddr, auth: &str, p: &Page) -> String {
    let r = interact(a, auth, p, &json!({"action": "export_pdf"}));
    assert_eq!(r.status, 200, "{}", r.text());
    let url = r.json()["result"]["download"].as_str().unwrap().to_string();
    pdf_text(&fetch_export(a, auth, p, &url).body)
}

#[test]
fn two_readers_of_one_report_each_read_their_own_language() {
    let t = tokens();
    let dir = workspace("language-two");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (chart, _) = words(a, &t.editor);
    let readers: Vec<(String, Page, Value, &str)> = [(FR, "fr"), (JA, "ja")]
        .into_iter()
        .map(|(browser, tag)| {
            let auth = format!("{}{browser}", bearer(&t.reader));
            let p = page(a, &auth);
            (auth, p, phrases(tag), tag)
        })
        .collect();
    // turn after turn, so that what one was given would show in the other's
    let mut data = Vec::new();
    for _ in 0..3 {
        for (auth, p, strings, tag) in &readers {
            let snap = whole(a, auth, p);
            assert_eq!(snap["ui"]["strings"], *strings, "{tag}");
            assert_eq!(title(&snap, &chart), chart_title(strings), "{tag}");
            let drawn = &snap["report"]["pages"][0]["visuals"][0]["data"]["rows"];
            data.push(drawn.to_string());
        }
    }
    data.dedup();
    assert_eq!(data.len(), 1, "one report, one set of values: {data:?}");
    // the snapshot kept for a view is the one of its language, and it is built once for each
    let (built, kept) = snapshots(&server);
    for (auth, p, strings, _) in &readers {
        assert_eq!(state(a, auth, p)["ui"]["strings"], *strings);
    }
    assert_eq!(snapshots(&server), (built, kept + 2));

    // the exports: the words in the reader's language, the numbers in the report's
    let texts: Vec<String> = readers.iter().map(|(auth, p, ..)| pdf(a, auth, p)).collect();
    for (i, (_, _, strings, tag)) in readers.iter().enumerate() {
        let other = &readers[1 - i].2;
        for (key, mine) in [
            ("title", chart_title(strings)),
            ("blank", strings["blank"].as_str().unwrap().to_string()),
            ("sort", format!("{} (", strings["sort"].as_str().unwrap())),
            ("filter", format!("{} (", strings["filter"].as_str().unwrap())),
        ] {
            assert!(texts[i].contains(&mine), "{tag} {key} {mine}: {}", texts[i]);
        }
        assert!(!texts[i].contains(&chart_title(other)), "{tag}: {}", texts[i]);
        assert!(!texts[i].contains(other["blank"].as_str().unwrap()), "{tag}");
        assert!(texts[i].contains("1.000"), "{tag}: {}", texts[i]);
        for foreign in ["1,000", "1\u{a0}000", "1\u{202f}000"] {
            assert!(!texts[i].contains(foreign), "{tag}: {}", texts[i]);
        }
    }
}

/// The reader switches the language of the page: the same view, its choices kept, in the other words at
/// once, and back; a picture drawn for one language is not the one of the other.
#[test]
fn a_view_switches_language_and_keeps_what_its_reader_chose() {
    let t = tokens();
    let dir = workspace("language-switch");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (_, slicer) = words(a, &t.editor);
    let rd = format!("{}{FR}", bearer(&t.reader));
    let p = page(a, &rd);
    let pick = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "East"});
    assert_eq!(interact(a, &rd, &p, &pick).status, 200);
    let mut drawings = Vec::new();
    for tag in ["fr", "ja", "fr", "de"] {
        // (the page's choice goes before the browser's)
        let auth = format!("{rd}{}", said(tag));
        let snap = whole(a, &auth, &p);
        assert_eq!(snap["ui"]["strings"], phrases(tag), "{tag}");
        let rows = &snap["report"]["pages"][0]["visuals"][0]["data"]["rows"];
        assert_eq!(rows.as_array().unwrap().len(), 1, "the slicer holds: {rows}");
        let drawn = request(
            a,
            "GET",
            &format!("/w/a/view/api/drawn/0?v={}", p.vid),
            &auth,
            b"",
        );
        assert_eq!(drawn.status, 200, "{}", drawn.text());
        let id = drawn.json()["asset"].as_str().unwrap().to_string();
        let asset = format!("/w/a/view/api/asset/{id}?v={}", p.vid);
        drawings.push((tag, id, request(a, "GET", &asset, &auth, b"").body));
    }
    for (i, (tag, id, png)) in drawings.iter().enumerate() {
        for (other, other_id, other_png) in &drawings[i + 1..] {
            assert_ne!(id, other_id);
            assert_eq!(tag == other, png == other_png, "{tag} and {other}");
        }
    }
}

/// Who decides: the embed token, else the page, else the browser, else the server, else English.
#[test]
fn the_language_comes_from_the_first_who_gives_one() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("language-order");
    let mut c = super::embed::embed_config(&t, &ow, true);
    c.ui_language = Some(UiLanguage::parse("es").unwrap());
    let server = start(&dir, c);
    let a = server.addr();
    words(a, &t.editor);
    let lang = |auth: &str, p: &Page| state(a, auth, p)["ui"]["language"].clone();
    let rd = bearer(&t.reader);
    let p = page(a, &rd);
    let sv = "Accept-Language: sv-SE\r\n";
    for (headers, tag) in [
        (String::new(), "es"),
        // a browser without a language BIcraft writes in leaves it to the server
        (sv.to_string(), "es"),
        (FR.to_string(), "fr-FR"),
        (format!("{FR}{}", said("ja-JP")), "ja-JP"),
        (format!("{FR}{}", said("no such tag")), "en-US"),
    ] {
        assert_eq!(lang(&format!("{rd}{headers}"), &p), tag, "{headers:?}");
    }

    let ask = |lang: Value| {
        let body = json!({"file": "words.pbip", "lang": lang, "export": ["pdf"]});
        super::embed::ask_token(a, &bearer(&ow), &body)
    };
    let r = ask(json!("ja"));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["note"], Value::Null);
    let token = r.json()["token"].as_str().unwrap().to_string();
    let frame = super::embed::embed_view(a, &token);
    let auth = format!("{}{FR}{}", bearer(&token), said("de"));
    let snap = whole(a, &auth, &frame);
    assert_eq!(snap["ui"]["strings"], phrases("ja"));
    let mine = phrases("ja")["blank"].as_str().unwrap().to_string();
    let text = pdf(a, &auth, &frame);
    assert!(text.contains(&mine), "{mine}: {text}");
    // a renewed token of another language goes on with the same view, in it
    let renewed = ask(json!("pt-BR")).json()["token"].as_str().unwrap().to_string();
    let auth = format!("{}{FR}", bearer(&renewed));
    assert_eq!(whole(a, &auth, &frame)["ui"]["strings"], phrases("pt"));

    // a language without phrases is said so, one that is no language is refused
    let r = ask(json!("sv-SE"));
    assert_eq!(r.status, 200);
    assert!(
        r.json()["note"].as_str().unwrap().contains("sv-SE"),
        "{}",
        r.text()
    );
    let long = "x".repeat(4000);
    for bad in [
        json!(""),
        json!("no such tag"),
        json!(7),
        json!(["fr"]),
        json!(long),
    ] {
        assert_eq!(ask(bad.clone()).status, 400, "{bad}");
    }
}

/// The address of a page gives its language, through the redirections too; a hostile one gives English.
#[test]
fn the_address_of_a_page_gives_its_language() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("language-address");
    let server = start(&dir, super::embed::embed_config(&t, &ow, true));
    let a = server.addr();
    let rd = format!("{}{FR}", bearer(&t.reader));
    let open = |query: &str| {
        let r = request(a, "GET", &format!("/w/a/view/?ui=html{query}"), &rd, b"");
        assert_eq!(r.status, 200, "{}", r.text());
        let html = r.text();
        let slots = ["bicraft-language", "bicraft-language-given"];
        slots.map(|name| meta(&html, name))
    };
    assert_eq!(open(""), ["fr-FR", "0"]);
    assert_eq!(open("&lang=ja"), ["ja-JP", "1"]);
    let long = "a".repeat(1500);
    for bad in ["", "%22%3E%3Cscript%3E", "zz_", "%00", "../..", &long] {
        assert_eq!(open(&format!("&lang={bad}")), ["en-US", "1"], "{bad:?}");
    }
    for (from, to) in [
        ("/w/a/view?lang=ja", "/w/a/view/?lang=ja-JP"),
        ("/w/a/view/app?lang=%22", "/w/a/view/app/?lang=en-US"),
        ("/w/a/view/embed?lang=de", "/w/a/view/embed/?lang=de-DE"),
        ("/w/a/view/app", "/w/a/view/app/"),
    ] {
        let r = request(a, "GET", from, &rd, b"");
        assert_eq!(r.status, 308, "{from}");
        assert_eq!(r.header("location").as_deref(), Some(to), "{from}");
    }
}

/// A command sent by the viewer's page is answered in its reader's words, and the workspace's session
/// keeps its own language.
#[test]
fn a_command_of_the_page_answers_in_its_language() {
    let t = tokens();
    let dir = workspace("language-command");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (chart, _) = words(a, &t.editor);
    let shown = |headers: &str| {
        let auth = format!("{}{headers}", bearer(&t.editor));
        let args = json!({"command": "visual.export_data", "params": {"page": "Main", "visual": chart}});
        call_as(a, &auth, "run_command", args).to_string()
    };
    let sum = |tag: &str| {
        let strings = phrases(tag);
        strings["aggregations"]["sum"]
            .as_str()
            .unwrap()
            .replace("{0}", "Amount")
    };
    assert!(shown(&said("fr")).contains(&sum("fr")), "{}", shown(&said("fr")));
    // an agent's `Accept-Language` decides nothing
    assert!(shown(FR).contains(&sum("en")), "{}", shown(FR));
}

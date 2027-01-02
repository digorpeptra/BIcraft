//! The engine's messages in the window's language (G678), on a session that makes everyday mistakes.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use crate::App;
use crate::engine_words::said;
use crate::i18n::Lang;
use crate::shell::Caps;
use crate::tempdir::TempDir;

/// The project `Shop.pbip` in `dir`: `orders.csv` loaded, a second table, a measure and a report
/// with one visual.
fn shop(dir: &Path) -> Session {
    let csv = dir.join("orders.csv");
    std::fs::write(&csv, "Product,Amount\nMug,20\nLamp,30\n").unwrap();
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Shop"}));
    let nav = run("source.navigate", json!({"path": csv}));
    run(
        "source.load",
        json!({"tables": [{"name": "Orders", "m": nav["items"][0]["m"]}], "data_root": nav["data_root"]}),
    );
    run(
        "table.import",
        json!({"name": "Products", "csv": "Product,Family\nMug,Kitchen\nLamp,Light\n"}),
    );
    run(
        "measure.add",
        json!({"table": "Orders", "name": "Total", "expression": "SUM(Orders[Amount])"}),
    );
    run("report.new", json!({}));
    run(
        "visual.add",
        json!({"page": "Page 1", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 120, "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    run("file.save_as", json!({"path": dir.join("Shop.pbip")}));
    s
}

/// The everyday mistakes, a command and its parameters a line, on the session of [`shop`] in `DIR`.
const MISTAKES: &str = include_str!("engine_mistakes.txt");

/// What an answer says: a refusal, or the warnings and errors that come with it.
fn messages(r: Result<Value, String>) -> Vec<String> {
    let v = match r {
        Ok(v) => v,
        Err(e) => return vec![e],
    };
    let list = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let texts = |v: Vec<Value>| v.into_iter().filter_map(|w| w.as_str().map(str::to_string));
    let messages = list("diagnostics").into_iter().map(|d| d["message"].clone());
    let errors = list("items").into_iter().map(|i| i["error"].clone());
    texts(list("warnings"))
        .chain(texts(messages.collect()))
        .chain(texts(errors.collect()))
        .collect()
}

/// The messages of the session that makes [`MISTAKES`], each once.
fn heard(dir: &Path) -> Vec<String> {
    std::fs::write(dir.join("empty.pbix"), "").unwrap();
    std::fs::write(dir.join("notes.pbix"), "These are notes.").unwrap();
    std::fs::write(dir.join("cut.pbix"), b"PK\x03\x04 cut short").unwrap();
    std::fs::write(dir.join("broken.json"), "{\"name\": ").unwrap();
    std::fs::write(dir.join("picture.png"), "x").unwrap();
    let mut s = shop(dir);
    std::fs::create_dir_all(dir.join("folder")).unwrap();
    let at = dir.to_str().unwrap().replace('\\', "\\\\");
    let mut said = Vec::new();
    for line in MISTAKES.lines() {
        let (id, params) = line.split_once(' ').unwrap();
        let params = serde_json::from_str(&params.replace("DIR", &at)).unwrap();
        said.extend(messages(s.execute(id, &params)));
    }
    // a refresh whose file lost a column, then the file
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": dir.join("Shop.pbip")}))
        .unwrap();
    for text in [Some("Product,Price\nMug,20\n"), None] {
        let csv = dir.join("orders.csv");
        match text {
            Some(t) => std::fs::write(csv, t).unwrap(),
            None => std::fs::remove_file(csv).unwrap(),
        }
        said.extend(messages(s.execute("model.refresh", &json!({"data_root": dir}))));
    }
    let mut once = std::collections::BTreeSet::new();
    said.retain(|e| once.insert(e.clone()));
    said
}

/// What people meet when they open, save and refresh, name a field and write a formula is said in
/// every language of the app: a sentence reworded in the engine is reworded here.
#[test]
fn the_messages_of_everyday_mistakes_are_said_in_every_language() {
    let dir = TempDir::new("ui-engine-words");
    let all = heard(dir.path());
    assert!(all.len() > 100, "{}", all.len());
    let mut english = std::collections::BTreeSet::new();
    for l in Lang::all().into_iter().filter(|l| *l != Lang::En) {
        for e in &all {
            // (a formula of several lines goes on without a dash)
            let to = said(l, e);
            let kept = to.lines().zip(e.lines()).enumerate();
            let mut kept = kept.filter(|(i, (_, e))| *i == 0 || e.starts_with('—'));
            if kept.any(|(_, (to, e))| to == e) {
                english.insert(format!("{}: {e}", l.tag()));
            }
        }
    }
    let list: Vec<&str> = english.iter().map(String::as_str).collect();
    assert!(
        list.is_empty(),
        "{} of {}:\n{}",
        list.len(),
        all.len(),
        list.join("\n")
    );
}

/// The names of the rules that the checks of a model and a report give, Microsoft's and BIcraft's, are said in
/// every language: a rule added is said too.
#[test]
fn the_names_of_every_rule_are_said_in_every_language() {
    let dir = TempDir::new("ui-engine-rules");
    let mut s = shop(dir.path());
    let v = s.execute("model.analyze", &json!({"all_rules": true})).unwrap();
    let rules = v["rules"].as_array().unwrap();
    assert!(rules.len() > 90, "{}", rules.len());
    let mut english = Vec::new();
    for l in Lang::all().into_iter().filter(|l| *l != Lang::En) {
        for r in rules {
            let name = r["rule_name"].as_str().unwrap();
            if said(l, name) == name {
                english.push(format!("{}: {name}", l.tag()));
            }
        }
    }
    assert!(english.is_empty(), "{}", english.join("\n"));
}

/// An error of DAX drawn in place of a visual's values is in the window's language.
#[test]
fn a_visuals_dax_error_is_drawn_in_the_windows_language() {
    let error = "measure [Total]: cannot convert value 'a' of type Text to type Number";
    let v = json!({"fields": [{"name": "Total"}], "data": {"status": "error", "reason": error}});
    let told = bicraft_render::without::said(&v, &json!({}), |e| crate::engine_words::in_visual("fr", e));
    let told = told.unwrap();
    assert!(
        told.contains("mesure [Total]") && !told.contains("cannot"),
        "{told}"
    );
    assert_eq!(crate::engine_words::in_visual("en", error), error);
}

fn french(e: &str) -> String {
    said(Lang::Fr, e).into_owned()
}

#[test]
fn names_stay_and_numbers_follow_the_language() {
    let e = "ROW needs a single value here, but this table expression has 1234 columns; multiple \
             columns cannot be converted to a scalar value";
    let fr = french(e);
    assert!(fr.contains(&crate::i18n::grouped(1234, Lang::Fr)), "{fr}");
    assert!(!fr.contains("1234") && fr.contains("ROW"), "{fr}");
    // a name written like a sentence of the engine, or like a parameter, is a name
    for name in ["no table named", "{why}", "a, b; c: d", "x` (tables: `y"] {
        let fr = french(&format!("no table named `{name}`; did you mean `Sales`?"));
        assert!(fr.contains(name) && fr.contains("Sales"), "{fr}");
    }
}

/// A message no phrase says whole stays English, not half of it; the words of a server or of an
/// author stay beside what is known.
#[test]
fn a_message_not_known_shows_in_english() {
    for e in [
        "the moon is not full",
        "the moon is not full; did you mean `Sales`?",
        "table `Sales` has no column `x` on Sundays",
        "",
    ] {
        assert_eq!(french(e), e);
    }
    let fr = french("the source could not be read: the request to http://a.b/ failed: the moon is not full");
    assert!(
        fr.contains("http://a.b/") && fr.ends_with("the moon is not full"),
        "{fr}"
    );
    assert!(!fr.contains("could not be read"), "{fr}");
}

/// The first line's lines (the step, the hint) are said too, the step's formula as it is.
#[test]
fn every_line_of_a_query_error_is_said() {
    let e = "M evaluation error: Expression.Error: The column 'a' of the table wasn't found.\n\
             — at step `Kept`\n— the step's M (line 4): Table.SelectColumns(x, \"a\")";
    let fr = french(e);
    let lines: Vec<&str> = fr.lines().collect();
    assert_eq!(lines.len(), 3, "{fr}");
    assert!(!fr.contains("at step") && !fr.contains("wasn't found"), "{fr}");
    assert!(lines[2].ends_with("Table.SelectColumns(x, \"a\")"), "{fr}");
}

/// The window's own questions still find the refusal they answer.
#[test]
fn a_refusal_the_window_answers_reaches_it_as_the_engine_wrote_it() {
    let refused = |id: &str, e: &str| crate::engine_words::refusal(Lang::Fr, id, e.into());
    let e = "the source could not be read: no PostgreSQL credentials for `db:5432`: enter them in Get data › PostgreSQL \
             database (source.credentials), or set A and B in the shell that runs bicraft; they are kept in \
             memory only, never stored";
    assert_eq!(refused("model.refresh", e), e);
    // elsewhere it is read by a person
    assert!(!refused("source.navigate", e).contains("never stored"));
}

/// Names made to be hard to match cost no more than any other: the text is given up on, not tried
/// in every way.
#[test]
fn a_hostile_message_is_given_up_on() {
    let hostile = [
        // each part reads two ways, a phrase and a path before a message, and none leads anywhere
        "cannot read /a: ".repeat(200) + "x",
        "; did you mean `".repeat(200),
        "], 1:1: ".repeat(400),
        "`; `: ' (tables: [a] {why} ".repeat(120),
        format!("table '{}': x", "'; table '".repeat(300)),
        "{".repeat(3000),
        "x: ".repeat(1200),
        "é".repeat(100_000),
    ];
    let t = std::time::Instant::now();
    for l in Lang::all() {
        for e in &hostile {
            let _ = said(l, e);
        }
    }
    assert!(
        t.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        t.elapsed()
    );
}

/// The app on the shop, in `lang`.
fn app(dir: &TempDir, lang: &str) -> App {
    drop(shop(dir.path()));
    let pbip = dir.path().join("Shop.pbip");
    let path = pbip.clone();
    let shell = engine_shell(Caps::DESKTOP, move || {
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": path})).unwrap();
        s
    });
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(&pbip);
    app
}

fn window(dir: &TempDir, lang: &str) -> Harness<'static, App> {
    let app = app(dir, lang);
    let mut h = super::language_ui_tests::boxes_allowed(app, (640.0, 420.0));
    steps(&mut h, 6);
    h
}

#[test]
fn a_refused_command_is_told_in_the_windows_language() {
    for (lang, english) in [("fr", false), ("en", true)] {
        let dir = TempDir::new("ui-engine-words-window");
        let mut h = window(&dir, lang);
        let call = crate::actions::Call {
            id: "measure.remove",
            params: json!({"name": "Totl"}),
        };
        h.state_mut().run(call, crate::app::Then::Nothing);
        steps(&mut h, 4);
        let told = h.state().error.clone().unwrap();
        assert!(told.contains("Totl") && told.contains("Total"), "{told}");
        assert_eq!(told.contains("did you mean"), english, "{told}");
    }
}

/// The longest messages, in each language and in one read from right to left, wrap inside the
/// smallest window. `BICRAFT_FRAME_SHOTS=DIR` writes what they look like.
#[test]
fn long_messages_fit_in_the_smallest_window() {
    let dir = TempDir::new("ui-engine-words-fit");
    let mut heard = heard(dir.path());
    heard.sort_by_key(|e| std::cmp::Reverse(e.lines().next().unwrap_or_default().len()));
    let arabic = "✕ حذف المقياس: لا يوجد مقياس باسم \"Totl\"؛ هل تقصد \"Total\"؟ لم يتغيّر أي شيء في \
                  النموذج، ويمكنك اختيار اسم آخر من الجدول Orders ثم إعادة المحاولة (3 مقاييس متاحة)";
    let other = TempDir::new("ui-engine-words-fit-window");
    let mut h = window(&other, "fr");
    let mut shown: Vec<(String, String)> = Lang::all()
        .into_iter()
        .filter(|l| !l.needs_face())
        .flat_map(|l| {
            heard
                .iter()
                .take(3)
                .map(move |e| (l.tag().to_string(), format!("✕ {}", said(l, e))))
        })
        .collect();
    shown.push(("ar".into(), arabic.into()));
    for (tag, text) in &shown {
        h.state_mut().error = Some(text.clone());
        steps(&mut h, 2);
        let label = h.get_by(|n| {
            let is = |t: Option<String>| t.is_some_and(|t| t == *text);
            is(n.label()) || is(n.value())
        });
        let r = label.rect();
        assert!(r.left() >= 0.0 && r.right() <= 640.0, "{tag}: {r:?} {text}");
        assert!(r.height() > 20.0, "{tag}: on one line, {r:?} {text}");
    }
    if let Ok(to) = bicraft_env::var("BICRAFT_FRAME_SHOTS") {
        shots(Path::new(&to), &heard, arabic);
    }
}

/// Every message in every language, as text, and pictures of one in German, in Japanese and in Arabic
/// with the system's fonts.
fn shots(to: &Path, heard: &[String], arabic: &str) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    let texts: String = heard
        .iter()
        .flat_map(|e| {
            Lang::all()
                .into_iter()
                .map(move |l| format!("{}: {}\n", l.tag(), said(l, e)))
        })
        .collect();
    std::fs::write(to.join("engine-words.txt"), texts).unwrap();
    let long = heard.iter().find(|e| e.contains("Order` is a reserved")).unwrap();
    let hint = heard.iter().find(|e| e.contains("The closest column")).unwrap();
    let tell = |tag: &str, e: &str| format!("✕ {}", said(Lang::from_tag(tag), e));
    for (name, tag, text) in [
        ("de", "de", tell("de", long)),
        ("ja", "ja", tell("ja", hint)),
        ("ar", "en", arabic.to_string()),
    ] {
        let dir = TempDir::new("ui-engine-words-shots");
        let mut app = app(&dir, tag);
        let mut o = crate::offscreen::Offscreen::new(egui::vec2(900.0, 560.0), 1.0).unwrap();
        for _ in 0..6 {
            o.frame(&mut app);
        }
        app.error = Some(text);
        for (i, font) in [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
        ]
        .iter()
        .enumerate()
        {
            let Ok(bytes) = std::fs::read(font) else { continue };
            let families = [
                egui::FontFamily::Proportional,
                egui::FontFamily::Name("semibold".into()),
            ]
            .into_iter()
            .take(1)
            .map(|family| InsertFontFamily {
                family,
                priority: FontPriority::Lowest,
            })
            .collect();
            let data = egui::FontData::from_owned(bytes);
            o.ctx
                .add_font(FontInsert::new(&format!("shot {i}"), data, families));
        }
        for _ in 0..8 {
            o.frame(&mut app);
        }
        let out = o.frame(&mut app);
        let img = o.draw(&out).unwrap();
        let rgba: Vec<u8> = img.pixels().iter().flat_map(egui::Color32::to_array).collect();
        let size = tiny_skia::IntSize::from_wh(900, 560).unwrap();
        let png = tiny_skia::Pixmap::from_vec(rgba, size)
            .unwrap()
            .encode_png()
            .unwrap();
        std::fs::write(to.join(format!("engine-words-{name}.png")), png).unwrap();
    }
}

/// An undo that could not give a table its rows back says so where errors are said, by the table's name and that of the
/// file that still has them (G478).
#[test]
fn an_undo_without_the_rows_says_it_in_the_window() {
    let dir = TempDir::new("ui-undo-rows");
    let mut s = shop(dir.path());
    let pbix = dir.path().join("Shop.pbix");
    s.execute("file.save_as", &json!({"path": pbix})).unwrap();
    drop(s);
    let path = pbix.clone();
    let shell = engine_shell(Caps::DESKTOP, move || {
        let mut s = Session::new();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("file.open", json!({"path": path}));
        run("table.remove", json!({"name": "Orders", "force": true}));
        run("file.save", json!({}));
        // (no room for the rows, and for the step)
        let held = run("edit.history", json!({}))["bytes"].as_u64().unwrap();
        s.set_history_limits(bicraft_engine::HistoryLimits {
            max_bytes: held as usize - 1,
            ..Default::default()
        });
        s
    });
    let mut app = App::new("fr-FR", shell).with_sync_render();
    app.open_path(&pbix);
    let mut h = super::harness(app, (1400.0, 1000.0));
    steps(&mut h, 10);
    crate::ribbon::invoke(h.state_mut(), "edit.undo", json!({}));
    steps(&mut h, 8);
    let said = h.state().error.clone().unwrap_or_default();
    assert!(
        said.contains("sans leurs lignes") && said.contains(": Orders.") && said.contains("Shop.pbix.bak"),
        "{said}"
    );
}

/// What a service left out of its answer is said under the preview of a query, and in the warnings of a load, in the
/// window's language.
#[test]
fn what_a_service_cuts_is_said_in_the_windows_language() {
    let report = "Salesforce gave only the first 2000 rows of the report `Open deals`: filter the report in Salesforce, \
                  or read its object with Salesforce Objects, to have them all";
    let shared = "Delta Sharing: the table `s.d.t` is read up to the call's row limit, 1000000 rows, and may hold more: \
                  raise rowLimitHint in the options of DeltaSharing.Contents to have them all";
    let graph = "Azure Resource Graph gave 1000 of 2500 records, as the query asks with resultTruncated: set it to \
                 false to have them all";
    let sample = "Google Analytics made the report of property 2001 from a sample, 250 of 1000 events: ask for fewer \
                  days to have them all";
    let search = "FHIR: the server warns about the search of Patient: the parameter `genre` is ignored";
    for (text, french) in [
        (report.to_string(), "premières lignes du rapport"),
        (format!("table 'Deals': {shared}"), "augmentez rowLimitHint"),
        (graph.to_string(), "enregistrements sur"),
        (sample.to_string(), "de la propriété 2001 d'après un échantillon"),
        (search.to_string(), "avertit, pour la recherche de Patient"),
    ] {
        let told = said(Lang::Fr, &text);
        assert!(told.contains(french), "{told}");
        assert_eq!(said(Lang::En, &text), text);
    }
    let p = crate::get_data::preview_of(&json!({"columns": [], "rows": [], "cut": [report]}), 10);
    let h = Harness::new_ui(move |ui| {
        crate::get_data::cut_notes(ui, &p, Lang::Fr, egui::Color32::BLACK);
    });
    h.get_by_label_contains("premières lignes du rapport “Open deals”");
}

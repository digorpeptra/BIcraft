//! The built-in report templates (`template.rs`, `bicraft_templates`, docs/dev/templates.md): every
//! template replays in English and French (and each other layout it has), validates, and saves
//! to a PBIP project and a PBIX that open again; `template.list` lists them all in both
//! languages; `template.new` replaces the session in one step, a new document with nothing to undo; the data's dates move to the
//! last complete month before the date taken as today.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn ids() -> Vec<String> {
    bicraft_templates::ids()
}

#[test]
fn every_template_replays_validates_and_saves_in_both_languages() {
    let tmp = TempDir::new("templates");
    let mut ran = 0;
    for id in ids() {
        let t = bicraft_templates::get(&id, bicraft_templates::Lang::En).unwrap();
        let mut layouts = vec![None];
        layouts.extend(t.variants.iter().map(|v| Some(v.clone())));
        for lang in ["en", "fr"] {
            for variant in &layouts {
                let what = format!("{id} {lang} {variant:?}");
                let mut s = Session::new();
                let out = run(
                    &mut s,
                    "template.new",
                    json!({"id": id, "lang": lang, "variant": variant}),
                );
                assert!(
                    out["pages"].as_array().is_some_and(|p| !p.is_empty()),
                    "{what}: {out}"
                );
                let v = run(&mut s, "model.validate", json!({}));
                assert_eq!(v["valid"], true, "{what}: {v}");
                let v = run(&mut s, "report.validate", json!({}));
                assert_eq!(v["error_count"], 0, "{what}: {v}");
                let pages = s.report.as_ref().unwrap().pages.len();
                let dir = tmp
                    .path()
                    .join(format!("{id}-{lang}-{}", variant.as_deref().unwrap_or("main")));
                std::fs::create_dir_all(&dir).unwrap();
                run(&mut s, "project.new", json!({"dir": dir, "name": "T"}));
                let pbix = dir.join("T.pbix");
                run(&mut s, "file.save_as", json!({"path": pbix}));
                for path in [dir.join("T.pbip"), pbix] {
                    let mut back = Session::new();
                    run(&mut back, "file.open", json!({"path": path}));
                    assert_eq!(
                        back.report.as_ref().unwrap().pages.len(),
                        pages,
                        "{what}: {path:?}"
                    );
                    let v = run(&mut back, "model.validate", json!({}));
                    assert_eq!(v["valid"], true, "{what} {path:?}: {v}");
                }
                ran += 1;
            }
        }
    }
    assert!(ran >= 26, "{ran} templates replayed");
}

/// Desktop draws a chart icon in place of the data of a chart whose box, inside its padding, is
/// small (`desktop/chart_min_size.json`, observed): every line, bar and column chart of the
/// templates, whose themes set no padding, is at least as large as a box it drew.
#[test]
fn every_template_chart_is_large_enough_for_desktop_to_draw() {
    let seen: Value = serde_json::from_str(include_str!("../desktop/chart_min_size.json")).unwrap();
    let mut drawn: Vec<(f64, f64)> = Vec::new();
    for chart in seen["charts"].as_array().unwrap() {
        for b in chart["drawn"].as_array().unwrap() {
            drawn.push((b[0].as_f64().unwrap(), b[1].as_f64().unwrap()));
        }
    }
    let mut charts = 0;
    let mut small = Vec::new();
    for id in ids() {
        let t = bicraft_templates::get(&id, bicraft_templates::Lang::En).unwrap();
        let mut layouts = vec![None];
        layouts.extend(t.variants.iter().map(|v| Some(v.clone())));
        for lang in ["en", "fr"] {
            for variant in &layouts {
                let mut s = Session::new();
                run(
                    &mut s,
                    "template.new",
                    json!({"id": id, "lang": lang, "variant": variant}),
                );
                for page in &s.report.as_ref().unwrap().pages {
                    for v in &page.visuals {
                        let kind = v.visual_type.as_deref().unwrap_or_default();
                        if ![
                            "lineChart",
                            "areaChart",
                            "BarChart",
                            "ColumnChart",
                            "barChart",
                            "columnChart",
                        ]
                        .iter()
                        .any(|k| kind.ends_with(k))
                        {
                            continue;
                        }
                        charts += 1;
                        let (w, h) = (v.position.width, v.position.height);
                        if !drawn.iter().any(|&(dw, dh)| w >= dw && h >= dh) {
                            small.push(format!("{id} {lang} {variant:?}: {kind} {w} x {h}"));
                        }
                    }
                }
            }
        }
    }
    assert!(charts > 100, "{charts} charts read");
    assert!(small.is_empty(), "too small for Desktop: {small:#?}");
}

/// A share none of whose rows is on target is 0 %, not a missing value (G534); one of no row at all has none.
#[test]
fn a_share_with_nothing_on_target_is_zero() {
    // the row furthest from its target, and no row
    for (id, share, late) in [
        ("support", "[Reply within target]", "Ticket[First reply min]"),
        ("care", "[Seen within target %]", "Visit[Minutes to clinician]"),
        ("supply-chain", "[On-time %]", "'PO line'[Actual days]"),
    ] {
        let mut s = Session::new();
        run(&mut s, "template.new", json!({"id": id, "lang": "en"}));
        let q = format!(
            "EVALUATE VAR m = MAX({late}) RETURN ROW(\"off\", CALCULATE({share}, {late} = m), \"none\", CALCULATE({share}, {late} = -1))"
        );
        let r = run(&mut s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"][0].clone();
        assert_eq!(
            (r["[off]"].as_f64(), r["[none]"].is_null()),
            (Some(0.0), true),
            "{id} {share}: {r}"
        );
    }
}

#[test]
fn template_list_lists_every_template_in_each_language() {
    let s = Session::new();
    let mut names = Vec::new();
    for lang in ["en", "fr"] {
        let v = s
            .execute_shared("template.list", &json!({"lang": lang}), None)
            .unwrap();
        let list = v["templates"].as_array().unwrap();
        assert_eq!(list.len(), 20, "{lang}");
        let categories: Vec<&str> = v["categories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        for t in list {
            assert!(!t["name"].as_str().unwrap().is_empty(), "{t}");
            assert!(!t["description"].as_str().unwrap().is_empty(), "{t}");
            assert!(categories.contains(&t["category"].as_str().unwrap()), "{t}");
            assert!(!t["pages"].as_array().unwrap().is_empty(), "{t}");
            let thumb = t["thumbnail"].as_str().unwrap_or("");
            assert!(thumb.starts_with("data:image/png;base64,"), "{}", t["id"]);
        }
        names.push(list.iter().map(|t| t["name"].clone()).collect::<Vec<_>>());
    }
    // the same templates, named in each language
    assert_ne!(names[0], names[1]);
    // and each pictured in it
    for t in bicraft_templates::list(bicraft_templates::Lang::En) {
        assert_ne!(
            bicraft_templates::thumbnail(&t.id, bicraft_templates::Lang::En),
            bicraft_templates::thumbnail(&t.id, bicraft_templates::Lang::Fr),
            "{}",
            t.id
        );
    }
}

#[test]
fn template_new_replaces_the_session_as_one_step() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Mine"}));
    run(&mut s, "report.new", json!({}));
    let before = s.revision;
    let out = run(
        &mut s,
        "template.new",
        json!({"id": "plant", "lang": "fr", "name": "Usine"}),
    );
    assert_eq!(out["model"], "Usine");
    assert_eq!(s.model.as_ref().unwrap().name, "Usine");
    let pages: Vec<String> = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.display_name.clone())
        .collect();
    assert_eq!(json!(pages), out["pages"]);
    assert!(pages.len() > 1);
    // a new, unsaved document
    assert!(s.dirty && s.report_dirty);
    assert!(s.execute("file.save", &json!({})).is_err());
    assert!(s.revision > before);
    // a new document, as model.new starts one: none of the template's steps is left to undo,
    // and the next edit undoes back to the whole template
    assert!(s.execute("edit.undo", &json!({})).is_err());
    let measures = |s: &Session| {
        s.model
            .as_ref()
            .unwrap()
            .tables
            .iter()
            .map(|t| t.measures.len())
            .sum::<usize>()
    };
    let n = measures(&s);
    let table = s.model.as_ref().unwrap().tables[0].name.clone();
    run(
        &mut s,
        "measure.add",
        json!({"table": table, "name": "Extra", "expression": "1"}),
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(measures(&s), n);
    assert_eq!(s.model.as_ref().unwrap().name, "Usine");
    assert_eq!(s.report.as_ref().unwrap().pages.len(), pages.len());
    let mine = |s: &Session| s.model.as_ref().unwrap().name.clone();
    let name = mine(&s);
    // an unknown template or layout changes nothing
    for bad in [
        json!({"id": "nope"}),
        json!({"id": "plant", "variant": "phone"}),
        json!({"id": "plant", "lang": ""}),
    ] {
        assert!(s.execute("template.new", &bad).is_err(), "{bad}");
        assert_eq!(mine(&s), name);
    }
}

/// The last date of Plant's production data and of its date table, and the month number the
/// date table gives that day.
fn plant_dates(s: &mut Session) -> (String, String, i64) {
    let q = "EVALUATE ROW(\"p\", MAX(Production[Date]), \"d\", MAX('Date'[Date]), \
             \"m\", CALCULATE(MAX('Date'[MonthNo]), 'Date'[Date] = MAX(Production[Date])))";
    let r = run(s, "dax.evaluate", json!({"query": q}));
    let row = &r["results"][0]["rows"][0];
    let date = |k: &str| row[k].as_str().unwrap().get(..10).unwrap().to_string();
    (date("[p]"), date("[d]"), row["[m]"].as_i64().unwrap())
}

#[test]
fn a_new_report_shows_data_up_to_the_last_complete_month() {
    let mut s = Session::new();
    // at the template's own date nothing moves
    let own = bicraft_templates::get("plant", bicraft_templates::Lang::En)
        .unwrap()
        .as_of;
    let out = run(&mut s, "template.new", json!({"id": "plant", "as_of": own}));
    assert_eq!(out["shifted_months"], 0);
    let (orig, _, _) = plant_dates(&mut s);

    // months later: the data ends in the month before "today"
    let out = run(
        &mut s,
        "template.new",
        json!({"id": "plant", "lang": "fr", "as_of": "2027-05-10"}),
    );
    assert!(out["shifted_months"].as_i64().unwrap() > 0, "{out}");
    let (last, table_end, month) = plant_dates(&mut s);
    assert!(last > orig, "{last} {orig}");
    assert!(
        last.as_str() < "2027-05-01" && last.as_str() >= "2027-04-01",
        "{last}"
    );
    assert!(table_end >= last, "{table_end} {last}");
    assert_eq!(month, last.get(5..7).unwrap().parse::<i64>().unwrap());
    assert_eq!(out["as_of"].as_str().unwrap(), last);

    // the session's "today" (view.set_as_of) is taken when as_of is left out
    run(&mut s, "view.set_as_of", json!({"as_of": "2027-09-02"}));
    run(&mut s, "template.new", json!({"id": "plant"}));
    let (last, _, _) = plant_dates(&mut s);
    assert!(
        last.as_str() < "2027-09-01" && last.as_str() >= "2027-08-01",
        "{last}"
    );
}

/// The texts drawn on the energy template's "cost and carbon" page in `lang`, at the template's
/// own date.
fn energy_cost_texts(lang: &str) -> Vec<String> {
    let mut s = Session::new();
    let own = bicraft_templates::get("energy", bicraft_templates::Lang::En)
        .unwrap()
        .as_of;
    run(
        &mut s,
        "template.new",
        json!({"id": "energy", "lang": lang, "as_of": own}),
    );
    let r = run(
        &mut s,
        "report.render",
        json!({"page": 1, "system_fonts": false, "text_dump": true}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_french_template_draws_its_charts_numbers_and_dates_in_french() {
    // the visuals format in the model culture: a French template's is French, so the date axes
    // read "janv. 2025" and the data labels "95,2 %", as Desktop draws them in French
    let fr = energy_cost_texts("fr");
    let has = |texts: &[String], f: &dyn Fn(&str) -> bool| texts.iter().any(|t| f(t));
    let decimal_percent = |sep: char| {
        move |t: &str| {
            t.ends_with('%')
                && t.split_once(sep)
                    .is_some_and(|(a, _)| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()))
        }
    };
    assert!(has(&fr, &|t| t.starts_with("janv. ")), "{fr:?}");
    assert!(!has(&fr, &|t| t.starts_with("Jan ")), "{fr:?}");
    assert!(has(&fr, &decimal_percent(',')), "{fr:?}");
    assert!(!has(&fr, &decimal_percent('.')), "{fr:?}");
    // the English template keeps English forms
    let en = energy_cost_texts("en");
    assert!(has(&en, &|t| t.starts_with("Jan ")), "{en:?}");
    assert!(has(&en, &decimal_percent('.')), "{en:?}");
}

/// A grid whose headings are text boxes beside it keeps its columns under them when its page is read from right to left: 21:00
/// stood over midnight's, and the heaviest risks under the lightest (G463).
#[test]
fn a_grid_stays_under_its_headings_from_right_to_left() {
    for (id, marks) in [("care", "value.4"), ("project-portfolio", "value.7")] {
        for lang in ["en", "fr"] {
            let mut s = Session::new();
            run(&mut s, "template.new", json!({"id": id, "lang": lang}));
            let pages: Vec<String> = s
                .report
                .as_ref()
                .unwrap()
                .pages
                .iter()
                .map(|p| p.name.clone())
                .collect();
            for page in pages {
                run(
                    &mut s,
                    "page.set_direction",
                    json!({"page": page, "direction": "rtl"}),
                );
            }
            let snap = s.snapshot();
            let visuals = snap["report"]["pages"].as_array().unwrap().iter();
            let visuals = visuals.flat_map(|p| p["visuals"].as_array().unwrap());
            let (mut grids, mut turned) = (0, 0);
            for v in visuals {
                let rtl = v["rtl"] == true;
                turned += usize::from(rtl);
                if v["spec"].to_string().contains(marks) {
                    grids += 1;
                    assert!(!rtl, "{id} {lang}: {}", v["name"]);
                }
            }
            assert!(grids == 1 && turned > 0, "{id} {lang}: {grids} {turned}");
        }
    }
}

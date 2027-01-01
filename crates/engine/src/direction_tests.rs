//! `page.set_direction`: where the direction is kept, which one wins, what a report without one is
//! drawn as, what `auto` follows, the warning of a save, the annotations of others kept beside it,
//! and `report.extract` and `report.apply`, which carry it.

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A page "Main" with a table `v[0]` and a chart `v[1]` in a model of culture `culture`.
fn report(culture: &str) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M", "culture": culture}));
    let rows = "#table(type table [K = text, N = number], {{\"a\", 1}, {\"b\", 2}})";
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, kind) in [("K", "string"), ("N", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "T", "name": name, "data_type": kind}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let names = [
        ("tableEx", "Values", "Values"),
        ("clusteredColumnChart", "Category", "Y"),
    ]
    .map(|(kind, a, b)| {
        let out = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": kind, "x": if a == b { 0 } else { 400 }, "y": 0,
                   "width": 300, "height": 200, "fields": [{"role": a, "field": "T[K]"},
                                                          {"role": b, "field": "Sum(T[N])"}]}),
        );
        out["visual"].as_str().unwrap().to_string()
    });
    (s, names.to_vec())
}

fn main_page(s: &Session) -> Value {
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    pages
        .iter()
        .find(|p| p["display_name"] == "Main")
        .unwrap()
        .clone()
}

/// Whether the page and each visual of `v` read from right to left in the snapshot.
fn rtl(s: &Session, v: &[String]) -> Vec<bool> {
    let page = main_page(s);
    let of = |name: &String| {
        let list = page["visuals"].as_array().unwrap();
        list.iter().find(|x| x["name"] == json!(name)).unwrap()["rtl"] == true
    };
    std::iter::once(page["rtl"] == true)
        .chain(v.iter().map(of))
        .collect()
}

fn set(s: &mut Session, params: Value) -> Value {
    run(s, "page.set_direction", params)
}

/// The page "Main" as a picture, numbers and generated texts in English.
fn drawn(s: &mut Session) -> Value {
    let params = json!({"page": "Main", "system_fonts": false, "scale": 0.5, "ui_language": "en",
                        "format_culture": "en-US"});
    let mut out = run(s, "report.render", params);
    let png = out["pages"][0]["image"]["base64"].take();
    assert!(png.as_str().is_some_and(|p| !p.is_empty()), "{out}");
    png
}

/// A report without a direction is drawn in Arabic as in English, from left to right: one made in
/// Desktop for such readers is often already turned by hand. `auto` turns it, and `none` takes
/// `auto` away.
#[test]
fn a_report_without_a_direction_is_drawn_as_in_english_whatever_its_language() {
    let (mut en, v) = report("en-US");
    let (mut ar, w) = report("ar-SA");
    let english = drawn(&mut en);
    assert!(drawn(&mut ar) == english, "the Arabic report is drawn otherwise");
    assert_eq!(rtl(&ar, &w), [false, false, false]);
    assert!(save_warning(&ar).is_none());

    let auto = json!({"page": "Main", "direction": "auto"});
    assert_eq!(set(&mut ar, auto.clone())["right_to_left"], json!(true));
    assert_eq!(main_page(&ar)["direction"], json!("auto"));
    assert_eq!(rtl(&ar, &w), [true, true, true]);
    assert!(drawn(&mut ar) != english);
    assert_eq!(set(&mut en, auto)["right_to_left"], json!(false));
    assert_eq!(rtl(&en, &v), [false, false, false]);

    let out = set(&mut ar, json!({"page": "Main", "direction": "none"}));
    assert_eq!(
        (&out["changed"], &out["direction"], &out["right_to_left"]),
        (&json!(true), &json!("none"), &json!(false))
    );
    assert!(main_page(&ar).get("direction").is_none());
    assert!(drawn(&mut ar) == english);
}

#[test]
fn a_visuals_direction_wins_over_its_pages_and_the_pages_over_the_language() {
    let (mut s, v) = report("en-US");
    assert_eq!(rtl(&s, &v), [false, false, false]);
    let page = main_page(&s);
    assert!(page.get("rtl").is_none() && page.get("direction").is_none());

    let out = run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "direction": "rtl"}),
    );
    assert_eq!(
        (&out["changed"], &out["right_to_left"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(rtl(&s, &v), [true, true, true]);
    run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "visual": v[1], "direction": "ltr"}),
    );
    assert_eq!(rtl(&s, &v), [true, true, false]);
    // one undo step each
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(rtl(&s, &v), [true, true, true]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(rtl(&s, &v), [false, false, false]);

    // a visual set to `auto` follows the language, not its page
    let (mut s, v) = report("ar-SA");
    set(
        &mut s,
        json!({"page": "Main", "visual": v[0], "direction": "auto"}),
    );
    assert_eq!(rtl(&s, &v), [false, true, false]);
    set(&mut s, json!({"page": "Main", "direction": "ltr"}));
    assert_eq!(rtl(&s, &v), [false, true, false]);
    // without its own, it follows its page again
    set(
        &mut s,
        json!({"page": "Main", "visual": v[0], "direction": "none"}),
    );
    assert_eq!(rtl(&s, &v), [false, false, false]);
}

/// Several visuals in one step; a name that does not exist changes nothing.
#[test]
fn several_visuals_are_set_in_one_step() {
    let (mut s, v) = report("en-US");
    let params = json!({"page": "Main", "visuals": [v[0], "nothing"], "direction": "rtl"});
    assert!(s.execute("page.set_direction", &params).is_err());
    assert_eq!(rtl(&s, &v), [false, false, false]);
    run(
        &mut s,
        "page.set_direction",
        json!({"page": "Main", "visuals": v, "direction": "rtl"}),
    );
    assert_eq!(rtl(&s, &v), [false, true, true]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(rtl(&s, &v), [false, false, false]);
    let bad = json!({"page": "Main", "direction": "sideways"});
    assert!(s.execute("page.set_direction", &bad).is_err());
}

/// The direction is saved, read again, and gone with `none`; every save says that Power BI Desktop
/// shows the report from left to right, and only then.
#[test]
fn a_project_keeps_the_direction_and_its_save_says_what_desktop_shows() {
    let dir = TempDir::new("direction");
    let (mut s, v) = report("en-US");
    let warned = |out: &Value| {
        let list = out["warnings"].as_array().cloned().unwrap_or_default();
        list.iter()
            .filter_map(Value::as_str)
            .any(|w| w.contains("Power BI Desktop will show this report from left to right"))
    };
    let path = dir.path().join("R.pbip");
    let out = run(&mut s, "file.save_as", json!({"path": path}));
    assert!(!warned(&out), "{out}");
    let set = json!({"page": "Main", "visual": v[0], "direction": "rtl"});
    let out = run(&mut s, "page.set_direction", set);
    let note = out["note"].as_str().unwrap_or_default();
    assert!(note.contains("from left to right"), "{out}");
    let out = run(&mut s, "file.save", json!({}));
    assert!(warned(&out), "{out}");

    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path}));
    assert_eq!(rtl(&back, &v), [false, true, false]);
    let visual = |s: &Session| {
        let r = s.report.as_ref().unwrap();
        let page = r.pages.iter().find(|p| p.display_name == "Main").unwrap();
        page.visuals.iter().find(|x| x.name == v[0]).unwrap().clone()
    };
    assert_eq!(
        visual(&back).extra["annotations"],
        json!([{"name": "BIcraft_Direction", "value": "rtl"}])
    );
    run(
        &mut back,
        "page.set_direction",
        json!({"page": "Main", "visual": v[0], "direction": "none"}),
    );
    assert!(!visual(&back).extra.contains_key("annotations"));
    // `auto` is kept as itself, in a language it turns nothing in too
    run(
        &mut back,
        "page.set_direction",
        json!({"page": "Main", "direction": "auto"}),
    );
    assert!(!warned(&run(&mut back, "file.save", json!({}))));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert_eq!(main_page(&again)["direction"], json!("auto"));
    assert!(!visual(&again).extra.contains_key("annotations"));
}

/// `report.extract` writes the directions set, and `report.apply` puts them back, changes them and
/// takes them away.
#[test]
fn a_spec_carries_the_directions() {
    let (mut s, v) = report("ar-SA");
    let plain = run(&mut s, "report.extract", json!({"page": "Main"}));
    assert!(!plain.to_string().contains("direction"), "{plain}");
    set(&mut s, json!({"page": "Main", "direction": "auto"}));
    set(
        &mut s,
        json!({"page": "Main", "visual": v[1], "direction": "ltr"}),
    );
    let spec = run(&mut s, "report.extract", json!({"page": "Main"}));
    let same = run(&mut s, "report.apply", json!({"spec": spec}));
    assert_eq!(same["change_count"], json!(0), "{same}");
    // a spec that names none leaves them alone
    let same = run(&mut s, "report.apply", json!({"spec": plain}));
    assert_eq!(same["change_count"], json!(0), "{same}");

    // a report without them, and one without the page
    let (mut other, _) = report("ar-SA");
    run(&mut other, "report.apply", json!({"spec": spec, "prune": "all"}));
    assert_eq!(rtl(&other, &v), [true, true, false]);
    let name = spec["pages"][0]["name"].clone();
    let own = json!({"pages": [{"name": name, "direction": "none", "visuals": [
        {"name": v[1], "x": 400, "y": 0, "width": 300, "height": 200, "direction": "rtl"}]}]});
    let out = run(&mut other, "report.apply", json!({"spec": own}));
    assert_eq!(out["changes"][0]["properties"], json!(["direction"]), "{out}");
    assert_eq!(out["changes"][1]["properties"], json!(["direction"]), "{out}");
    assert_eq!(rtl(&other, &v), [false, false, true]);

    let bad = json!({"spec": {"pages": [{"name": name, "direction": "sideways"}]}});
    let e = s.execute("report.apply", &bad).unwrap_err();
    assert!(e.contains("unknown direction"), "{e}");
}

/// A spec of the whole report says that it is turned for Power BI Desktop, when it is, and gives that to
/// another report; one that says nothing of it changes nothing.
#[test]
fn a_spec_carries_the_turn_for_desktop() {
    let (mut s, _) = report("ar-SA");
    let plain = run(&mut s, "report.extract", json!({}));
    run(&mut s, "report.turn_for_desktop", json!({"on": true}));
    let spec = run(&mut s, "report.extract", json!({}));
    assert_eq!(
        (&plain["turn_for_desktop"], &spec["turn_for_desktop"]),
        (&Value::Null, &json!(true))
    );
    for (given, changes) in [(&plain, 0), (&spec, 0)] {
        let out = run(&mut s, "report.apply", json!({"spec": given}));
        assert_eq!(out["change_count"], json!(changes), "{out}");
    }
    let (mut other, _) = report("ar-SA");
    let on = |s: &mut Session| run(s, "report.turn_for_desktop", json!({}))["on"].clone();
    let out = run(
        &mut other,
        "report.apply",
        json!({"spec": {"turn_for_desktop": true}}),
    );
    assert_eq!(
        (&out["change_count"], on(&mut other)),
        (&json!(1), json!(true)),
        "{out}"
    );
    run(
        &mut other,
        "report.apply",
        json!({"spec": {"turn_for_desktop": false}}),
    );
    assert_eq!(on(&mut other), json!(false));
}

/// Another tool's annotations stay, in their order, and a value BIcraft does not know
/// sets nothing.
#[test]
fn other_annotations_are_kept() {
    let theirs = json!({"name": "note", "value": "keep me"});
    let mut page = Page::default();
    page.extra.insert(
        "annotations".into(),
        json!([{"name": ANNOTATION, "value": "sideways"}, theirs]),
    );
    assert_eq!(of_page(&page), NOT_SET);
    set_page(&mut page, "ltr");
    assert_eq!(of_page(&page), "ltr");
    assert_eq!(page.extra["annotations"][0], theirs);
    set_page(&mut page, NOT_SET);
    assert_eq!(page.extra["annotations"], json!([theirs]));
    // hostile shapes
    for bad in [
        json!(3),
        json!([3, null, {"name": ANNOTATION}]),
        json!({"name": ANNOTATION}),
    ] {
        page.extra.insert("annotations".into(), bad);
        assert_eq!(of_page(&page), NOT_SET);
    }
}

/// Desktop leaves the annotations out of a page or visual it copies, and the mark out of a visual
/// it resets: the direction is read from the one left, a new one replaces both and `none` leaves
/// the file as it was.
#[test]
fn a_copy_and_a_visual_reset_in_desktop_keep_the_direction() {
    let (mut s, v) = report("en-US");
    let alt = json!({"page": "Main", "visual": v[0], "alt_text": "Sales"});
    run(&mut s, "visual.format", alt);
    let main = |s: &mut Session| {
        let pages = &mut s.report.as_mut().unwrap().pages;
        let i = pages.iter().position(|p| p.display_name == "Main").unwrap();
        pages.remove(i)
    };
    let before = main(&mut s);
    let mut set = before.clone();
    set_page(&mut set, "rtl");
    set_visual(&mut set.visuals[0], "auto");
    set_visual(&mut set.visuals[1], "ltr");
    let read = |p: &Page| [of_page(p), of_visual(&p.visuals[0]), of_visual(&p.visuals[1])];
    assert_eq!(read(&set), ["rtl", "auto", "ltr"]);

    let mut copy = set.clone();
    copy.extra.shift_remove("annotations");
    let mut reset = set.clone();
    reset.extra.shift_remove("objects");
    for p in &mut copy.visuals {
        p.extra.shift_remove("annotations");
    }
    for p in &mut reset.visuals {
        p.visual_extra.shift_remove("visualContainerObjects");
    }
    assert_eq!(read(&copy), ["rtl", "auto", "ltr"]);
    assert_eq!(read(&reset), ["rtl", "auto", "ltr"]);

    set_page(&mut copy, "ltr");
    assert_eq!(of_page(&copy), "ltr");
    copy.extra.shift_remove("annotations");
    assert_eq!(of_page(&copy), "ltr");

    set_page(&mut set, NOT_SET);
    for p in &mut set.visuals {
        set_visual(p, NOT_SET);
    }
    assert!(set == before, "{set:?}");
}

#[test]
fn cultures_written_from_right_to_left() {
    for name in ["ar-SA", "AR", "he_IL", "fa-IR", "ur", "pa-Arab-PK", "ks"] {
        assert!(bicraft_locale::right_to_left(name), "{name}");
    }
    for name in ["", "en-US", "fr", "pa-IN", "ar-Latn", "arn", "zh-Hans", "é", "-"] {
        assert!(!bicraft_locale::right_to_left(name), "{name}");
    }
}

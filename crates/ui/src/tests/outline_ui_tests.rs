//! What a reader does from the report in words (`crate::outline`, gap G162): selects data points,
//! drills, types a range, a date or a text, and reads on past a list's first items. Each control
//! is used through [`operate`], as the browser's hidden copy does.

use bicraft_engine::Session;
use egui_kittest::Harness;
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::drill_ui_tests::drill_session;
use super::visual_rows_ui_tests::{app_with, session_of, settle};
use crate::App;
use crate::outline::{Described, FieldKind, Operable, operate, outline};
use crate::reading::Chrome;

/// The window on `make`'s report, in the viewer.
fn reader(make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut h = app_with(make);
    h.state_mut().chrome = Chrome::Viewer;
    settle(&mut h);
    h
}

/// The words of the visual whose name `key` holds, on the page shown.
fn words(h: &Harness<'_, App>, visual: &str) -> Described {
    let fonts = crate::pages::font_book();
    let (_, stops) = crate::visual_focus::order(h.state()).unwrap();
    let i = stops.iter().position(|s| s.name == visual).unwrap();
    outline(h.state(), &fonts).visuals.swap_remove(i)
}

fn use_it(h: &mut Harness<'_, App>, action: &Value) {
    operate(h.state_mut(), action.clone());
    steps(h, 4);
    settle(h);
}

fn labels(list: &[Operable]) -> Vec<&str> {
    list.iter().map(|o| o.label.as_str()).collect()
}

fn find(list: &[Operable], label: &str) -> Operable {
    let found = list.iter().find(|o| o.label.contains(label));
    found
        .unwrap_or_else(|| panic!("no {label} in {:?}", labels(list)))
        .clone()
}

/// The filter the page's visual `name` holds, or what its selection is.
fn of(h: &Harness<'_, App>, name: &str, at: &str) -> Value {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    let page = h.state().active_page();
    let all = snap["report"]["pages"][page]["visuals"].as_array().unwrap();
    let v = all.iter().find(|v| v["name"] == name).unwrap();
    v.pointer(at).cloned().unwrap_or(Value::Null)
}

#[test]
fn data_points_are_selected_and_drilled_from_the_words() {
    let mut h = reader(drill_session);
    let chart = words(&h, "chart");
    // a point says what its tooltip does
    let toys = find(&chart.points, "Toys");
    assert!(toys.label.contains("12") && !toys.on, "{}", toys.label);
    assert!(!labels(&chart.levels).iter().any(|l| l.contains("selected point")));

    use_it(&mut h, &toys.action);
    let chart = words(&h, "chart");
    let now = find(&chart.points, "Toys");
    assert!(now.on && now.key == toys.key);
    assert!(!find(&chart.points, "Wheels").on);
    // a second one joins it, and used again it leaves
    use_it(&mut h, &find(&chart.points, "Wheels").action);
    assert!(words(&h, "chart").points.iter().all(|p| p.on));
    // two points: neither is the one to drill into
    let levels = words(&h, "chart").levels;
    assert!(!labels(&levels).iter().any(|l| l.contains("selected point")));
    use_it(&mut h, &find(&chart.points, "Wheels").action);

    let down = find(&words(&h, "chart").levels, "Drill down on the selected point");
    use_it(&mut h, &down.action);
    let chart = words(&h, "chart");
    let all = labels(&chart.points).join("; ");
    assert!(
        all.contains("Ball") && all.contains("Kite") && !all.contains("Bike"),
        "{all}"
    );
    use_it(&mut h, &find(&chart.levels, "Drill up").action);
    assert!(labels(&words(&h, "chart").points).join("; ").contains("Wheels"));

    // through to the page about it
    let point = find(&words(&h, "bars").points, "Toys");
    use_it(&mut h, &point.action);
    let through = find(&words(&h, "bars").levels, "Drill through to Detail");
    use_it(&mut h, &through.action);
    assert_eq!(of(&h, "detail_card", "/data/rows"), json!([[12]]));
}

/// A window that takes no click, or whose access ended, offers and does nothing.
#[test]
fn a_reader_who_may_not_act_has_no_control_in_the_words() {
    let mut h = reader(drill_session);
    let toys = find(&words(&h, "chart").points, "Toys").action;
    h.state_mut().last_action = None;
    h.state_mut().shell.view_only = true;
    let v = words(&h, "chart");
    assert!(v.points.is_empty() && v.levels.is_empty() && v.entry.is_none() && v.more.is_empty());
    h.state_mut().shell.view_only = false;
    for ended in [true, false] {
        h.state_mut().ended = ended;
        h.state_mut().chrome = if ended { Chrome::Viewer } else { Chrome::Full };
        let on = json!({"action": "words_read_on", "what": "points", "visual": "chart", "from": 50});
        for a in [&toys, &on] {
            operate(h.state_mut(), a.clone());
        }
        steps(&mut h, 3);
        assert_eq!(h.state().last_action, None);
        assert_eq!(h.state().words, Default::default());
    }
}

/// Every item of a slicer is reached, those past the snapshot's included, and picked there.
#[test]
fn a_slicers_items_are_read_on_to_the_last() {
    let n = 3000;
    let mut h = reader(move || {
        session_of(
            n,
            &[("s", "listSlicer", json!([{"role": "Values", "field": "Big[N]"}]))],
        )
    });
    let first = words(&h, "s");
    let step = first.items.len();
    assert!(step < 1000 && first.items[0].label == "0");
    assert_eq!(labels(&first.more).len(), 1, "no way back from the first");
    use_it(&mut h, &find(&first.more, "Next").action);
    let second = words(&h, "s");
    assert_eq!(second.items[0].label, step.to_string());
    assert!(
        second.cut.clone().unwrap().contains(&format!("{}", step + 1)),
        "{:?}",
        second.cut
    );
    use_it(&mut h, &find(&second.more, "Previous").action);
    assert_eq!(words(&h, "s"), first);
    // on to the last, whatever the snapshot holds
    let mut seen = first.items.len();
    let mut now = first;
    while let Some(next) = now.more.iter().find(|m| m.label.contains("Next")).cloned() {
        use_it(&mut h, &next.action);
        now = words(&h, "s");
        assert_eq!(now.items[0].label, seen.to_string());
        seen += now.items.len();
    }
    assert_eq!(seen, n);
    let last = now.items.last().unwrap().clone();
    use_it(&mut h, &last.action);
    assert_eq!(of(&h, "s", "/slicer/selected"), json!([n - 1]));
    assert!(words(&h, "s").items.iter().any(|i| i.key == last.key && i.on));
}

/// A slicer in `mode` over Big[N] (or its dates), beside a table of what it leaves.
fn typed(ty: &'static str, column: &'static str, mode: Option<&'static str>) -> Harness<'static, App> {
    reader(move || {
        let field = |c: &str| json!([{"role": "Values", "field": format!("Big[{c}]")}]);
        let mut s = session_of(20, &[]);
        let run =
            |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run(
            &mut s,
            "column.add",
            json!({"table": "Big", "name": "Day", "data_type": "dateTime", "expression": "DATE(2026, 1, 1) + Big[N]"}),
        );
        run(
            &mut s,
            "column.add",
            json!({"table": "Big", "name": "Name", "data_type": "string", "expression": "\"n\" & Big[N]"}),
        );
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        for (x, name, ty, c) in [(20, "s", ty, column), (440, "t", "tableEx", "N")] {
            let r = run(
                &mut s,
                "visual.add",
                json!({"page": page, "visual_type": ty, "x": x, "y": 60, "width": 400, "height": 250, "fields": field(c)}),
            );
            let made = r["visual"].as_str().unwrap().to_string();
            let page = &mut s.report.as_mut().unwrap().pages[0];
            page.visuals.iter_mut().find(|v| v.name == made).unwrap().name = name.into();
        }
        if let Some(mode) = mode {
            run(
                &mut s,
                "visual.format",
                json!({"page": page, "visual": "s", "objects": [{"object": "data", "property": "mode", "value": mode}]}),
            );
        }
        s.dirty = false;
        s.report_dirty = false;
        s
    })
}

/// How many rows the slicer leaves in the table.
fn left(h: &Harness<'_, App>) -> usize {
    of(h, "t", "/data/rows").as_array().map_or(0, Vec::len)
}

#[test]
fn a_range_dates_and_a_text_are_typed_in_the_words() {
    for (ty, column, mode, kind, text, rows) in [
        (
            "slicer",
            "N",
            Some("Between"),
            FieldKind::Number,
            vec!["3", "7,0"],
            5,
        ),
        (
            "slicer",
            "Day",
            Some("Between"),
            FieldKind::Date,
            vec!["2026-01-03", "2026-01-04"],
            2,
        ),
        ("textSlicer", "Name", None, FieldKind::Text, vec!["n1"], 11),
    ] {
        let mut h = typed(ty, column, mode);
        assert_eq!(left(&h), 20, "{column}");
        let e = words(&h, "s").entry.unwrap_or_else(|| panic!("{column}: no box"));
        assert_eq!(e.fields.len(), text.len());
        assert!(e.fields.iter().all(|f| f.kind == kind && !f.label.is_empty()));
        let text: Vec<String> = text.into_iter().map(str::to_string).collect();
        use_it(&mut h, &e.action(&text));
        assert_eq!(left(&h), rows, "{column}: {:?}", h.state().error);
        // the box holds what applies, and Clear takes it off
        let e = words(&h, "s").entry.unwrap();
        assert!(!e.fields[0].value.is_empty(), "{column}");
        use_it(&mut h, &e.clear.action);
        assert_eq!(left(&h), 20, "{column}");
    }
}

#[test]
fn a_relative_date_is_chosen_in_the_words_and_a_text_that_is_no_number_is_refused() {
    let mut h = typed("slicer", "Day", Some("Relative"));
    let e = words(&h, "s").entry.unwrap();
    let FieldKind::Choice(periods) = &e.fields[2].kind else {
        panic!("{:?}", e.fields)
    };
    assert_eq!(periods.len(), crate::app::PERIODS.len());
    let chosen = ["next", "3", "weeks"].map(str::to_string);
    use_it(&mut h, &e.action(&chosen));
    let now: Vec<String> = words(&h, "s")
        .entry
        .unwrap()
        .fields
        .into_iter()
        .map(|f| f.value)
        .collect();
    assert_eq!(now, chosen);

    let mut h = typed("slicer", "N", Some("Between"));
    let e = words(&h, "s").entry.unwrap();
    use_it(&mut h, &e.action(&["three".into(), String::new()]));
    assert_eq!(left(&h), 20);
    let fonts = crate::pages::font_book();
    let said = outline(h.state(), &fonts).message;
    assert!(said.contains("number"), "{said}");
}

/// G1206: the total under a table is in the words, and a row is one data point however many columns it has.
#[test]
fn a_tables_total_is_said_and_its_rows_are_one_point_each() {
    let mut h = reader(|| {
        let fields = json!([{"role": "Values", "field": "Big[N]"},
            {"role": "Values", "field": "Sum(Big[R])"},
            {"role": "Values", "field": "Average(Big[R])"}]);
        session_of(10, &[("t", "tableEx", fields)])
    });
    let t = words(&h, "t");
    let values = t.values.as_ref().unwrap();
    assert_eq!((values.rows.len(), values.totals.len()), (10, 1), "{values:?}");
    assert_eq!(values.totals[0][0], "Total", "{values:?}");
    assert!(!values.totals[0][2].is_empty(), "{values:?}");
    // (the rows in view)
    let mut once = labels(&t.points);
    once.dedup();
    assert!(
        once.len() > 3 && once.len() == t.points.len(),
        "{:?}",
        labels(&t.points)
    );
    let label = &t.points[3].label;
    for c in &values.columns {
        assert!(label.contains(c.as_str()), "{c}: {label}");
    }
    use_it(&mut h, &t.points[3].action);
    let on = words(&h, "t").points;
    assert!(on[3].on && on.iter().filter(|p| p.on).count() == 1);
}

/// G84: the lists of the relative date slicer's box, opened, in every language of the window.
#[test]
fn the_relative_date_box_speaks_the_windows_language() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut h = typed("slicer", "Day", Some("Relative"));
    let spec = {
        let (_, Ok(img)) = h.state().shown.as_ref().unwrap() else {
            panic!("the page is not drawn")
        };
        let popups = img.hits.iter().find_map(|h| match &h.action {
            bicraft_render::hits::HitAction::Popup(s) if h.visual == "s" => Some(s.clone()),
            _ => None,
        });
        popups.expect("a box to open")
    };
    for tag in ["fr", "de", "es", "pt-BR", "ja", "zh-Hans"] {
        let l = crate::i18n::Lang::from_tag(tag);
        assert_ne!(l, crate::i18n::Lang::En, "{tag}");
        let words = |r: &str| {
            [
                crate::outline::range(l, r).to_string(),
                crate::outline::period(l, r).to_string(),
            ]
        };
        for raw in crate::app::RANGES.iter().chain(&crate::app::PERIODS) {
            assert!(words(raw).iter().any(|w| w != raw), "{tag}: {raw}");
        }
        // (the test window has no letters for the others)
        if l.needs_face() {
            continue;
        }
        h.state_mut().lang = l;
        for name in [
            l.t("Before or after today", "Avant ou après aujourd'hui"),
            l.t("Unit of time", "Unité de temps"),
        ] {
            let p = crate::app::Popup::new(spec.clone(), egui::pos2(300.0, 200.0));
            h.state_mut().popup = Some(p);
            steps(&mut h, 3);
            h.get_by_label(name).click();
            steps(&mut h, 3);
            let raw = crate::app::RANGES.iter().chain(&crate::app::PERIODS);
            for raw in raw {
                assert!(h.query_by_label(raw).is_none(), "{tag}: {raw}");
                let shown = h.get_by_label(name).accesskit_node().value();
                assert_ne!(shown.as_deref(), Some(*raw), "{tag}");
            }
            h.state_mut().popup = None;
            steps(&mut h, 3);
        }
    }
}

/// G162: a parameter's slider is set from the words, on one of its steps; a value past its ends says why.
#[test]
fn a_parameters_slider_is_set_from_the_words() {
    let mut h = reader(|| {
        let mut s = session_of(5, &[]);
        let p =
            json!({"name": "Rate", "min": 0, "max": 100, "increment": 10, "default": 20, "add_slicer": true});
        s.execute("parameter.what_if", &p).unwrap();
        s
    });
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let page = snap["report"]["pages"][h.state().active_page()]["visuals"]
        .as_array()
        .unwrap()
        .clone();
    let slicer = page.iter().find(|v| v["type"] == "slicer").unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string();
    let e = words(&h, &slicer).entry.expect("a box for the value");
    assert_eq!(
        (e.fields[0].kind.clone(), e.fields[0].value.as_str()),
        (FieldKind::Number, "20")
    );
    use_it(&mut h, &e.action(&["70".into()]));
    let now = |h: &Harness<'_, App>| words(h, &slicer).entry.unwrap().fields[0].value.clone();
    assert_eq!(now(&h), "70");
    let e = words(&h, &slicer).entry.unwrap();
    use_it(&mut h, &e.action(&["700".into()]));
    assert_eq!(now(&h), "70");
    let said = outline(h.state(), &crate::pages::font_book()).message;
    assert!(said.contains("0 to 100"), "{said}");
}

/// G162: one row of a matrix is expanded and collapsed from the words.
#[test]
fn a_row_of_a_matrix_is_expanded_from_the_words() {
    let mut h = reader(drill_session);
    let open = |h: &Harness<'_, App>| of(h, "matrix", "/data/row_expansion/toggled");
    let expand = find(&words(&h, "matrix").levels, "Expand Wheels");
    use_it(&mut h, &expand.action);
    assert_eq!(open(&h), json!([["Wheels"]]));
    let read = words(&h, "matrix").values.unwrap();
    assert!(
        read.rows.iter().any(|r| r.contains(&"Bike".to_string())),
        "{read:?}"
    );
    let collapse = find(&words(&h, "matrix").levels, "Collapse Wheels");
    use_it(&mut h, &collapse.action);
    assert_eq!(open(&h), json!([]));
    find(&words(&h, "matrix").levels, "Expand Wheels");
}

/// G162: the points a chart has scrolled out of view are reached from the words, and those before them again.
#[test]
fn points_out_of_view_are_scrolled_to_from_the_words() {
    let mut h = reader(|| {
        let mut s = session_of(200, &[]);
        let name = json!({"table": "Big", "name": "Name", "data_type": "string",
                          "expression": "\"n\" & Big[N]"});
        s.execute("column.add", &name).unwrap();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let fields =
            json!([{"role": "Category", "field": "Big[Name]"}, {"role": "Y", "field": "Sum(Big[R])"}]);
        let chart = json!({"page": page, "visual_type": "clusteredBarChart", "x": 20, "y": 60, "width": 400,
                           "height": 250, "fields": fields});
        s.execute("visual.add", &chart).unwrap();
        s.report.as_mut().unwrap().pages[0].visuals[0].name = "c".into();
        s
    });
    let points =
        |h: &Harness<'_, App>| -> Vec<String> { words(h, "c").points.into_iter().map(|p| p.label).collect() };
    let first = points(&h);
    let further = find(&words(&h, "c").points_more, ", further");
    assert!(
        !labels(&words(&h, "c").points_more)
            .iter()
            .any(|l| l.ends_with(", back"))
    );
    use_it(&mut h, &further.action);
    let next = points(&h);
    assert!(
        !next.is_empty() && next.iter().all(|p| !first.contains(p)),
        "{first:?} {next:?}"
    );
    let back = find(&words(&h, "c").points_more, ", back");
    use_it(&mut h, &back.action);
    assert_eq!(points(&h), first);
}

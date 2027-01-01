//! The filters of a page under the thumb (`crate::phone_filters`, `crate::phone_sheet`,
//! `crate::phone_foot`): the pills under the first figure, the sheet and what it stages, the figure its button
//! foretells, the bar at the foot, and what the author locked or hid.

use std::cell::Cell;
use std::rc::Rc;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{steps, wait};
use super::phone_ui_tests::{
    LYING, UPRIGHT, drawn, finger, none_cross, on_server, quick_finger, reader, thumbs, turn_to,
};
use crate::App;
use crate::phone_choices::{Kind, Pick};
use crate::phone_sheet::{Place, What, shown};

/// A page with a figure, a chart, and a choice of each kind: twelve shops, three channels, days, numbers; a
/// card of the page on the region, one of the report its author locked and one they hid.
fn shop() -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..240)
        .map(|i| {
            format!(
                r#"{{#date({}, {}, {}), "Shop {:02}", "{}", "{}", {}}}"#,
                2024 + i / 120,
                i / 10 % 12 + 1,
                i % 28 + 1,
                i % 12,
                ["Store", "Web", "Phone"][i % 3],
                ["North", "South"][i % 2],
                (i * 37) % 100
            )
        })
        .collect();
    let of = r#"type table [Day = date, Shop = text, Channel = text, Region = text, Amount = number]"#;
    let m = format!("#table({of}, {{{}}})", rows.join(", "));
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Shops"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
    );
    for (name, ty) in [
        ("Day", "dateTime"),
        ("Shop", "string"),
        ("Channel", "string"),
        ("Region", "string"),
        ("Amount", "int64"),
    ] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "#,0"}),
    );
    run("report.new", json!({}));
    run("page.add", json!({"display_name": "Second"}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let add = |s: &mut Session, ty: &str, (x, y, w, h): (i32, i32, i32, i32), fields: Value| {
        let p = json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": w, "height": h, "fields": fields});
        s.execute("visual.add", &p).unwrap()["visual"].clone()
    };
    add(
        &mut s,
        "card",
        (40, 40, 300, 160),
        json!([{"role": "Values", "field": "[Total]"}]),
    );
    add(
        &mut s,
        "clusteredBarChart",
        (40, 260, 700, 420),
        json!([{"role": "Category", "field": "Sales[Shop]"}, {"role": "Y", "field": "[Total]"}]),
    );
    for (i, field) in ["Shop", "Channel", "Day", "Amount"].iter().enumerate() {
        let field = format!("Sales[{field}]");
        let at = (800, 40 + 160 * i as i32, 300, 140);
        let v = add(&mut s, "slicer", at, json!([{"role": "Values", "field": field}]));
        if i == 3 {
            s.execute(
                "visual.format",
                &json!({"page": page, "visual": v, "objects": [{"object": "data", "property": "mode", "value": "Between"}]}),
            )
            .unwrap();
        }
    }
    s.execute("page.filter", &json!({"page": page, "field": "Sales[Region]"}))
        .unwrap();
    let locked = json!({"field": "Sales[Amount]", "op": ">=", "value": 1, "locked": true});
    s.execute("report.filter", &locked).unwrap();
    let hidden = json!({"field": "Sales[Shop]", "not_in": ["Shop 11"], "hidden": true});
    s.execute("report.filter", &hidden).unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn tap(h: &mut Harness<'_, App>, label: &str) {
    // (what a screen reader is told in passing is no control)
    let all = h.get_all_by_label(label);
    let of: Vec<Rect> = all
        .filter(|n| n.accesskit_node().role() != Role::Status)
        .map(|n| n.rect())
        .collect();
    assert_eq!(of.len(), 1, "{label}");
    finger(h, of[0].center(), Vec2::ZERO);
}

/// The sheet of the filters, at rest.
fn sheet(h: &mut Harness<'_, App>) {
    let at = foot(h, "Filters");
    finger(h, at, Vec2::ZERO);
    steps(h, 30);
    assert_eq!(shown(h.state()), Some(What::Filters));
}

/// The middle of the button `name` of the bar at the foot.
fn foot(h: &Harness<'_, App>, name: &str) -> Pos2 {
    let size = h.ctx.content_rect().size();
    let bar = Rect::from_min_max(pos2(0.0, size.y - crate::phone_foot::FOOT_H), size.to_pos2());
    let all = drawn(h, bar);
    let found = all.iter().find(|x| x.1.starts_with(name));
    found.unwrap_or_else(|| panic!("no {name}: {all:?}")).2.center()
}

/// The words of the wide button.
fn see(h: &Harness<'_, App>) -> String {
    let all = drawn(h, h.ctx.content_rect());
    all.into_iter()
        .find(|x| x.0 == Role::Button && x.1.starts_with("See "))
        .unwrap()
        .1
}

/// The card's value on the page shown.
fn total(h: &Harness<'_, App>) -> f64 {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let card = all.iter().find(|v| v["type"] == "card").unwrap();
    card["data"]["rows"][0][0].as_f64().unwrap()
}

/// The first figure as the page writes it.
fn figure(h: &Harness<'_, App>) -> String {
    let l = h.state().loaded.as_ref().unwrap();
    let all = l.snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let card = all.iter().find(|v| v["type"] == "card").unwrap();
    bicraft_render::words::figure(&l.snap, card, &crate::pages::font_book(), None).unwrap()
}

/// Waits until the button says a figure for what is staged.
fn foretold(h: &mut Harness<'_, App>) -> String {
    wait(h, "the figure of the button", |h| {
        let s = h.state().phone.filters.sheet.as_ref();
        see(h) != "See the page" && s.is_some_and(|s| !s.figure.waits() || s.picks.is_empty())
    });
    see(h)
}

fn names(h: &Harness<'_, App>) -> Vec<String> {
    let all = h.state().phone.filters.choices.iter();
    all.map(|c| c.name.clone()).collect()
}

#[test]
fn the_pills_stand_under_the_first_figure_and_a_finger_slides_them() {
    let mut h = reader((390.0, 780.0), shop);
    // the slicers and the card of the page; the card its author hid is nowhere, the locked one says its words
    let all = names(&h);
    assert_eq!(all.len(), 6, "{all:?}");
    assert_eq!(all[0], "Amount", "what is in use first: {all:?}");
    let locked = &h.state().phone.filters.choices[0];
    assert!(locked.locked && !locked.clears());
    // no slicer is drawn a second time
    let page = crate::mobile::drawn_of(h.state()).unwrap();
    let types: Vec<&str> = page["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["type"].as_str())
        .collect();
    assert!(!types.contains(&"slicer"), "{types:?}");
    // under the figure, over the chart, nothing drawn on the row
    let placed = h.state().placed.unwrap();
    let row = h.get_by_label("Channel").rect();
    assert!(row.height() >= 43.5, "{row:?}");
    for v in page["report"]["pages"][0]["visuals"].as_array().unwrap() {
        let n = |k: &str| v[k].as_f64().unwrap() as f32 * placed.zoom + placed.rect.min.y;
        let (top, end) = (
            n("y"),
            n("y") + v["height"].as_f64().unwrap() as f32 * placed.zoom,
        );
        if v["type"] == "card" {
            assert!(end <= row.min.y + 1.0, "{end} {row:?}");
        } else {
            assert!(top >= row.max.y - 1.0, "{top} {row:?}");
        }
    }
    // a finger slides the row and neither moves nor turns the page
    let at = row.center();
    finger(&mut h, at, vec2(-100.0, 6.0));
    let now = h.get_by_label("Channel").rect();
    assert!((now.min.x - row.min.x + 100.0).abs() < 3.0, "{row:?} {now:?}");
    assert_eq!(h.state().placed.unwrap().rect, placed.rect);
    assert_eq!(h.state().active_page(), 0);
    assert_eq!(shown(h.state()), None, "a slide is no tap");
    // one that goes down from the row moves the page
    let mut h = reader((390.0, 480.0), shop);
    let top = h.state().placed.unwrap().rect.min.y;
    let at = h.get_by_label("Channel").rect().center();
    finger(&mut h, at, vec2(4.0, -120.0));
    let by = h.state().placed.unwrap().rect.min.y - top;
    assert!((by + 120.0).abs() < 4.0, "{by}");
}

#[test]
fn what_is_chosen_waits_for_the_button_which_says_the_figure_of_the_page() {
    let mut h = reader((390.0, 780.0), shop);
    let before = (total(&h), figure(&h));
    sheet(&mut h);
    assert_eq!(foretold(&mut h), format!("See {}", before.1));
    // two values
    tap(&mut h, "Shop 03");
    tap(&mut h, "Shop 05");
    let said = foretold(&mut h);
    assert_ne!(said, format!("See {}", before.1));
    assert_eq!(
        total(&h),
        before.0,
        "the page took it before the button was touched"
    );
    tap(&mut h, &said);
    wait(&mut h, "the page filtered", |h| total(h) != before.0);
    steps(&mut h, 30);
    assert_eq!(said, format!("See {}", figure(&h)));
    assert_eq!(shown(h.state()), None);
    // both bars left are in sight: the chart has room for them under its title
    let drawn = h.state().shown.as_ref().unwrap().1.as_ref().unwrap().clone();
    let bars = |name: &str| {
        let of = |x: &&bicraft_render::hits::Hit| format!("{:?}", x.action).contains(name);
        drawn.hits.iter().filter(of).count()
    };
    assert!(bars("Shop 03") > 0 && bars("Shop 05") > 0);
    // the pill says it, the bar counts it, and the cross takes it away
    h.get_by_label("Shop: Shop 03 +1");
    h.get_by_label("Filters, 2 in use");
    tap(&mut h, "Clear Shop");
    wait(&mut h, "the slicer cleared", |h| total(h) == before.0);
    assert!(h.query_by_label("Clear Shop").is_none());
}

/// Choices of two filters reach the page together: it goes from what it showed to what the button said,
/// with nothing between.
#[test]
fn several_choices_change_the_page_once() {
    let mut h = reader((390.0, 1500.0), shop);
    let seq = |h: &Harness<'_, App>| {
        let snap = &h.state().loaded.as_ref().unwrap().snap;
        snap["interaction"]["seq"].as_u64().unwrap()
    };
    let before = (total(&h), seq(&h));
    sheet(&mut h);
    tap(&mut h, "Shop 03");
    tap(&mut h, "Shop 05");
    let one = foretold(&mut h);
    tap(&mut h, "Phone");
    let said = foretold(&mut h);
    assert_ne!(one, said, "the second choice says nothing");
    tap(&mut h, &said);
    let mut seen = vec![before.0];
    for _ in 0..60 {
        h.step();
        // (a card may wait for its figure: it shows none meanwhile)
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let card = all.iter().find(|v| v["type"] == "card").unwrap();
        let Some(now) = card["data"]["rows"][0][0].as_f64() else {
            continue;
        };
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    assert_eq!((seen.len(), seq(&h)), (2, before.1 + 1), "{seen:?}");
    assert_eq!(said, format!("See {}", figure(&h)));
}

/// [`shop`] with more on its first page: a slicer of two fields, a what-if parameter's and a text slicer, and
/// a card whose figure all of them change.
fn shop_of_more() -> Session {
    let mut s = shop();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let kind = r#"IF(Sales[Region] = "South", "Beside the sea", "Inland")"#;
    run(
        "column.add",
        json!({"table": "Sales", "name": "Kind", "data_type": "string", "expression": kind}),
    );
    run(
        "parameter.what_if",
        json!({"name": "Rate", "min": 0, "max": 10, "increment": 2, "default": 4}),
    );
    run(
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount]) + 100000 * [Rate Value]"}),
    );
    for (ty, y, fields) in [
        ("slicer", 760, vec!["Sales[Kind]", "Sales[Shop]"]),
        ("textSlicer", 920, vec!["Sales[Channel]"]),
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        run(
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 800, "y": y, "width": 300, "height": 140, "fields": fields}),
        );
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A slicer of several fields, a parameter's value slid and a text to find are pills too, with a control for a
/// thumb each: what the button foretells is what the page then shows, and the pill says it.
#[test]
fn several_fields_a_slid_value_and_a_text_are_chosen_in_the_sheet() {
    type Asked = (&'static str, fn(&mut Harness<'_, App>), &'static str);
    let all: [Asked; 5] = [
        ("Kind, Shop", |h| tap(h, "Inland"), "All but Inland"),
        (
            // a shop of the second level, under its kind
            "Kind, Shop",
            |h| {
                tap(h, "Expand Inland");
                // (the slicer of the shops has one too: the one under the kind)
                let from = h.get_by_label("Collapse Inland").rect().min.y;
                let all = h.get_all_by_label("Shop 04").map(|n| n.rect().center());
                let under = all.filter(|p| p.y > from).min_by(|a, b| a.y.total_cmp(&b.y));
                finger(h, under.unwrap(), Vec2::ZERO);
            },
            "All but Inland / Shop 04",
        ),
        ("Rate", |h| tap(h, "Next value"), "Rate: 6"),
        (
            "Rate",
            |h| {
                // (the handle at 4 of 0 to 10, to the end)
                let step = h.get_by_label("Next value").rect().center().y;
                let all = h.get_all_by_label("To").map(|n| n.rect().center());
                let far = |p: &Pos2| (p.y - step).abs();
                let to = all.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap();
                finger(h, to, vec2(300.0, 0.0));
            },
            "Rate: 10",
        ),
        (
            "Channel",
            |h| {
                h.get_by_label("Text to find").focus();
                h.step();
                h.event(egui::Event::Text("We".into()));
                h.step();
            },
            "\u{201c}We\u{201d}",
        ),
    ];
    for (name, choose, said_after) in all {
        let mut h = reader((390.0, 1500.0), shop_of_more);
        let before = total(&h);
        // (the text slicer has the name of a list: the one of the two that holds a text)
        let of = |h: &Harness<'_, App>| {
            let all = &h.state().phone.filters.choices;
            let texts = all.iter().any(|c| c.name == name && c.kind == Kind::Text);
            let one = all
                .iter()
                .find(|c| c.name == name && (c.kind == Kind::Text) == texts);
            one.unwrap_or_else(|| {
                panic!(
                    "no pill {name}: {:?}",
                    all.iter().map(|c| &c.name).collect::<Vec<_>>()
                )
            })
            .clone()
        };
        let to = of(&h).of;
        let was = format!("See {}", figure(&h));
        crate::phone_sheet::open_filters(h.state_mut(), Some(to));
        steps(&mut h, 30);
        choose(&mut h);
        let picks = h.state().phone.filters.sheet.as_ref().unwrap().picks.len();
        assert_eq!(picks, 1, "{name}: nothing is chosen");
        let said = foretold(&mut h);
        assert_eq!(total(&h), before, "{name}: before the button");
        assert_ne!(said, was, "{name}: nothing was chosen");
        tap(&mut h, &said);
        wait(&mut h, name, |h| total(h) != before);
        steps(&mut h, 20);
        assert_eq!(said, format!("See {}", figure(&h)), "{name}");
        assert_eq!(
            of(&h).pill(crate::i18n::Lang::En).as_deref(),
            Some(said_after),
            "{name}"
        );
    }
}

/// The button says the page's first figure whatever shows it: a KPI (its last step), a multi-row card, BIcraft's
/// own card.
#[test]
fn a_kpi_and_the_other_cards_are_foretold_too() {
    let make = |ty: &'static str| {
        move || {
            let mut s = shop();
            let page = s.report.as_ref().unwrap().pages[0].name.clone();
            let card = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
            let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
            run("visual.remove", json!({"page": page, "visual": card}));
            let fields = match ty {
                "kpi" => {
                    json!([{"role": "Indicator", "field": "[Total]"}, {"role": "TrendLine", "field": "Sales[Day]"}])
                }
                "bicraftCard" => json!([{"role": "values", "field": "[Total]"}]),
                _ => json!([{"role": "Values", "field": "[Total]"}]),
            };
            run(
                "visual.add",
                json!({"page": page, "visual_type": ty, "x": 40, "y": 40, "width": 300, "height": 160, "fields": fields}),
            );
            s.dirty = false;
            s.report_dirty = false;
            s
        }
    };
    for ty in ["kpi", "multiRowCard", "bicraftCard"] {
        let mut h = reader((390.0, 780.0), make(ty));
        let now = |h: &Harness<'_, App>| {
            let snap = &h.state().loaded.as_ref().unwrap().snap;
            let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
            let v = all.iter().find(|v| crate::recompose::says_figure(v)).unwrap();
            bicraft_render::words::figure(snap, v, &crate::pages::font_book(), None).unwrap()
        };
        let before = now(&h);
        sheet(&mut h);
        assert_eq!(foretold(&mut h), format!("See {before}"), "{ty}");
        tap(&mut h, "Shop 03");
        let said = foretold(&mut h);
        assert!(
            said != "See the page" && said != format!("See {before}"),
            "{ty}: {said}"
        );
        tap(&mut h, &said);
        wait(&mut h, "the page filtered", |h| now(h) != before);
        steps(&mut h, 20);
        assert_eq!(said, format!("See {}", now(&h)), "{ty}");
    }
}

#[test]
fn every_kind_of_choice_gives_the_figure_it_foretold() {
    // (each on a window of its own: what is asked, and how the choice is then said)
    type Asked = (&'static str, fn(&mut Harness<'_, App>), &'static str);
    let all: [Asked; 5] = [
        ("Channel", |h| tap(h, "Web"), "All but Web"),
        (
            "Day",
            |h| {
                tap(h, "Quarter");
                tap(h, "Q2 2024");
            },
            "Q2 2024",
        ),
        ("Day", |h| tap(h, "2025"), "2025"),
        (
            "Amount",
            |h| {
                // the line touched near its end: the nearest handle comes there
                let to = h.get_all_by_label("To").next().unwrap().rect().center();
                finger(h, to, vec2(-120.0, 0.0));
            },
            "≤ ",
        ),
        ("Region", |h| tap(h, "North"), "All but North"),
    ];
    for (name, choose, short) in all {
        let mut h = reader((390.0, 780.0), shop);
        let before = total(&h);
        let of = |h: &Harness<'_, App>| {
            let all = &h.state().phone.filters.choices;
            all.iter().find(|c| c.name == name && !c.locked).unwrap().clone()
        };
        // a tap on the pill opens the sheet on that filter
        let to = of(&h).of;
        crate::phone_sheet::open_filters(h.state_mut(), Some(to));
        wait(&mut h, "the values read", |h| of(h).kind != Kind::Said);
        steps(&mut h, 30);
        choose(&mut h);
        let said = foretold(&mut h);
        tap(&mut h, &said);
        wait(&mut h, "the page filtered", |h| total(h) != before);
        steps(&mut h, 20);
        assert_eq!(said, format!("See {}", figure(&h)), "{name}");
        let c = of(&h);
        let now = c.short(&c.now, crate::i18n::Lang::En).unwrap();
        assert!(now.starts_with(short), "{name}: {now}");
    }
}

#[test]
fn clear_takes_everything_away_but_what_is_locked_and_a_sheet_closed_changes_nothing() {
    let mut h = reader((390.0, 780.0), shop);
    let all = total(&h);
    sheet(&mut h);
    tap(&mut h, "Shop 03");
    let said = foretold(&mut h);
    tap(&mut h, &said);
    wait(&mut h, "the page filtered", |h| total(h) != all);
    let some = total(&h);
    steps(&mut h, 30);
    // staged, then left by the cross
    sheet(&mut h);
    tap(&mut h, "Clear");
    foretold(&mut h);
    tap(&mut h, "Close");
    steps(&mut h, 30);
    assert!(h.state().phone.filters.sheet.is_none());
    assert_eq!(total(&h), some);
    sheet(&mut h);
    tap(&mut h, "Clear");
    let said = foretold(&mut h);
    tap(&mut h, &said);
    wait(&mut h, "the page whole again", |h| total(h) == all);
    // the author's condition is still there
    let locked = h.state().phone.filters.choices.iter().find(|c| c.locked);
    assert!(locked.is_some_and(|c| c.now != Pick::All));
}

#[test]
fn the_sheet_is_pulled_whole_and_away_and_the_browsers_back_closes_it() {
    let mut h = reader((390.0, 780.0), shop);
    let (held, pressed) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (a, b) = (Rc::clone(&held), Rc::clone(&pressed));
    h.state_mut().shell.back = Some(crate::phone_visual::Back {
        hold: Box::new(move |on| a.set(on)),
        pressed: Box::new(move || b.replace(false)),
    });
    sheet(&mut h);
    let high = |h: &Harness<'_, App>| h.state().phone.filters.sheet.as_ref().map(|s| (s.place, s.high));
    let half = high(&h).unwrap();
    assert!(half.0 == Place::Half && half.1 < 500.0 && held.get(), "{half:?}");
    // it follows the finger while it is held
    let grip = pos2(195.0, 780.0 - half.1 + 20.0);
    quick_finger(&mut h, grip, true, false);
    quick_finger(&mut h, grip - vec2(0.0, 60.0), false, false);
    let now = high(&h).unwrap().1;
    assert!((now - half.1 - 60.0).abs() < 8.0, "{now} from {half:?}");
    quick_finger(&mut h, grip - vec2(0.0, 260.0), false, true);
    steps(&mut h, 30);
    let whole = high(&h).unwrap();
    assert!(whole.0 == Place::Whole && whole.1 > 700.0, "{whole:?}");
    // down slowly to its half, then away
    let grip = pos2(195.0, 780.0 - whole.1 + 20.0);
    quick_finger(&mut h, grip, true, false);
    for k in 1..=10 {
        quick_finger(&mut h, grip + vec2(0.0, 28.0 * k as f32), false, false);
    }
    steps(&mut h, 20);
    quick_finger(&mut h, grip + vec2(0.0, 280.0), false, true);
    steps(&mut h, 30);
    assert_eq!(high(&h).unwrap().0, Place::Half);
    let grip = pos2(195.0, 780.0 - high(&h).unwrap().1 + 20.0);
    finger(&mut h, grip, vec2(0.0, 330.0));
    steps(&mut h, 30);
    assert!(high(&h).is_none() && !held.get());
    // the browser's back, with nothing of the page left
    sheet(&mut h);
    pressed.set(true);
    steps(&mut h, 30);
    assert!(high(&h).is_none());
    assert!(crate::mobile::drawn(h.state()));
}

#[test]
fn the_foot_holds_the_pages_the_filters_and_what_the_role_may_share() {
    let mut h = reader((390.0, 780.0), shop);
    let at = foot(&h, "Share");
    finger(&mut h, at, Vec2::ZERO);
    steps(&mut h, 30);
    for label in ["Export to PDF", "Print", "Download"] {
        assert!(h.get_by_label(label).rect().height() >= 43.5, "{label}");
    }
    tap(&mut h, "Close");
    steps(&mut h, 30);
    let at = foot(&h, "Pages");
    finger(&mut h, at, Vec2::ZERO);
    steps(&mut h, 30);
    tap(&mut h, "Second");
    wait(&mut h, "the page turned", |h| h.state().active_page() == 1);
    steps(&mut h, 30);
    // the menu has them no more, nor the bar the filters
    h.get_by_label("More").click();
    steps(&mut h, 4);
    assert!(h.query_by_label("Export to PDF").is_none() && h.query_by_label("Download").is_none());
    // what the server gives no file of, and a frame that exports nothing, leave nothing to share
    let mut h = reader((390.0, 780.0), shop);
    h.state_mut().shell.view_only = true;
    let snap = &mut h.state_mut().loaded.as_mut().unwrap().snap;
    std::sync::Arc::make_mut(snap)["source"]["download"] = Value::Null;
    steps(&mut h, 4);
    assert!(h.query_by_label("Share").is_none());
    assert!(names(&h).is_empty(), "a viewer that takes no click has no choice");
    // the report hides its Filters pane from readers: its slicers alone are there
    let make = || {
        let mut s = shop();
        s.execute("report.settings", &json!({"filter_pane_visible": false}))
            .unwrap();
        s
    };
    let h = reader((390.0, 780.0), make);
    assert_eq!(names(&h).len(), 4, "{:?}", names(&h));
}

#[test]
fn no_control_of_a_sheet_crosses_another_and_a_thumb_reaches_each() {
    for lang in crate::i18n::Lang::all().into_iter().filter(|l| !l.needs_face()) {
        for size in [vec2(360.0, 740.0), UPRIGHT, vec2(430.0, 932.0), LYING] {
            let mut h = on_server(lang.tag(), "reader", (size.x, size.y), shop);
            crate::phone_sheet::open_filters(h.state_mut(), None);
            steps(&mut h, 40);
            let what = format!("{} {size:?}", lang.tag());
            let high = h.state().phone.filters.sheet.as_ref().unwrap().high;
            let foot = Rect::from_min_max(pos2(0.0, size.y - 72.0), size.to_pos2());
            let all: Vec<_> = drawn(&h, foot)
                .into_iter()
                .filter(|x| x.0 == Role::Button)
                .collect();
            // (what scrolls under the strip and the bar behind it are not its own)
            let own = |r: &Rect| r.min.y >= foot.min.y + 5.0 && r.height() > 50.0 && r.max.y < size.y - 5.0;
            let of_sheet: Vec<_> = all.iter().filter(|x| own(&x.2)).cloned().collect();
            assert_eq!(of_sheet.len(), 2, "{what}: {all:?}");
            none_cross(&what, &of_sheet, foot);
            thumbs(&what, &of_sheet);
            let body = Rect::from_min_max(pos2(0.0, size.y - high + 60.0), pos2(size.x, size.y - 72.0));
            let within = |r: &Rect| body.contains_rect(*r);
            let all: Vec<_> = h
                .root()
                .children_recursive()
                .filter(|n| {
                    let role = n.accesskit_node().role();
                    matches!(role, Role::Button | Role::CheckBox | Role::RadioButton)
                })
                .map(|n| {
                    (
                        Role::Button,
                        format!("{:?}", n.accesskit_node().label()),
                        n.rect(),
                    )
                })
                .filter(|x| within(&x.2) && x.2.is_positive())
                .collect();
            // (the page and its bar are under the sheet: their controls are not in its lines)
            let mine: Vec<_> = all.into_iter().filter(|x| x.2.height() >= 43.5).collect();
            assert!(mine.len() >= 3, "{what}: {mine:?}");
        }
    }
}

#[test]
fn a_phone_turned_keeps_the_sheet_and_what_is_staged() {
    let mut h = reader((390.0, 780.0), shop);
    sheet(&mut h);
    tap(&mut h, "Shop 03");
    let said = foretold(&mut h);
    turn_to(&mut h, LYING);
    steps(&mut h, 30);
    assert_eq!(shown(h.state()), Some(What::Filters));
    assert_eq!(foretold(&mut h), said);
    let close = h.get_by_label("Close").rect();
    assert!(
        Rect::from_min_size(Pos2::ZERO, LYING).contains_rect(close),
        "{close:?}"
    );
}

#[test]
fn a_page_that_applies_its_slicers_by_a_button_takes_the_sheets_choice_whole() {
    let make = || {
        let mut s = shop();
        s.execute("report.query_reduction", &json!({"slicers": "apply_button"}))
            .unwrap();
        s
    };
    let mut h = reader((390.0, 780.0), make);
    let before = total(&h);
    sheet(&mut h);
    tap(&mut h, "Shop 03");
    let said = foretold(&mut h);
    assert_ne!(said, format!("See {}", figure(&h)));
    tap(&mut h, &said);
    wait(&mut h, "the page filtered", |h| total(h) != before);
    steps(&mut h, 20);
    assert_eq!(said, format!("See {}", figure(&h)));
}

/// The row of pills makes the panel it crosses grow: what stood on a dark panel still does, whole.
#[test]
fn the_panel_the_pills_cross_still_holds_what_stood_on_it() {
    for lang in ["en", "fr"] {
        let h = reader((390.0, 780.0), move || {
            let mut s = Session::new();
            let p = json!({"id": "retail", "as_of": "2026-12-15", "lang": lang});
            s.execute("template.new", &p).unwrap();
            s
        });
        let l = h.state().loaded.as_ref().unwrap();
        let fonts = crate::pages::font_book();
        let before = crate::recompose::snapshot(&l.snap, 0, l.assets.as_ref(), &fonts, &[]).unwrap();
        let after = crate::mobile::drawn_of(h.state()).unwrap();
        assert!(crate::mobile::pills_at(h.state()).is_some());
        let on = |d: &Value| -> Vec<(String, String)> {
            let all = d["report"]["pages"][0]["visuals"].as_array().unwrap();
            let ends = |v: &Value| {
                let y = v["y"].as_f64().unwrap();
                (y, y + v["height"].as_f64().unwrap())
            };
            let is = |v: &Value| v[crate::recompose::PANEL] == json!(true);
            let name = |v: &Value| v["name"].as_str().unwrap().to_string();
            let mut out = Vec::new();
            for p in all.iter().filter(|v| is(v)) {
                for v in all.iter().filter(|v| !is(v)) {
                    let (a, b) = (ends(p), ends(v));
                    if a.0 <= b.0 && b.1 <= a.1 {
                        out.push((name(p), name(v)));
                    }
                }
            }
            out
        };
        assert!(!on(&before).is_empty());
        assert_eq!(on(&before), on(after), "{lang}");
    }
}

/// The page a server draws for a phone while the app is on its way (`bicraft_render::phone_page`) is the one
/// the app then shows: the same pills taken off it, the same places. The app starts it where the reader had
/// scrolled the picture.
#[test]
fn the_page_drawn_ahead_is_the_page_the_app_shows() {
    use bicraft_render::phone_page;
    let template = |id: &'static str| {
        move || {
            let mut s = Session::new();
            s.execute("template.new", &json!({"id": id, "as_of": "2026-12-15"}))
                .unwrap();
            s
        }
    };
    type Make = Box<dyn Fn() -> Session>;
    let made: [(&str, Make); 4] = [
        ("shop", Box::new(shop)),
        ("retail", Box::new(template("retail"))),
        ("supply-chain", Box::new(template("supply-chain"))),
        ("inspiration", Box::new(template("inspiration"))),
    ];
    for (name, make) in made {
        let mut h = reader((390.0, 780.0), make);
        let fonts = crate::pages::font_book();
        let app = h.state();
        let l = app.loaded.as_ref().unwrap();
        let page = app.active_page();
        let (mut slicers, pills) = phone_page::pills(&l.snap, page, &fonts);
        let own = phone_page::has_layout(&l.snap, page);
        let ahead =
            phone_page::for_reader(&l.snap, page, l.assets.as_ref(), &fonts, own, &slicers, pills).unwrap();
        assert_eq!(pills, crate::mobile::pills_at(app).is_some(), "{name}");
        let shown = crate::mobile::drawn_of(app).unwrap();
        let at = format!("/report/pages/{page}");
        assert_eq!(ahead.pointer(&at), shown.pointer(&at), "{name}");
        let mut taken = crate::phone_filters::slicers(app);
        taken.sort();
        slicers.sort();
        assert_eq!(slicers, taken, "{name}");

        let ctx = h.ctx.clone();
        let top = |h: &Harness<'_, App>| match crate::phone::opened(h.state(), &ctx) {
            crate::phone::Opened::Drawn { top, .. } => top,
            other => panic!("{name}: {other:?}"),
        };
        let (bar, before) = (top(&h), h.state().placed.unwrap().rect.min.y);
        assert_eq!(bar, crate::phone::BAR_H, "{name}");
        crate::phone::read_from(h.state_mut(), 60.0);
        steps(&mut h, 3);
        assert_eq!(before - h.state().placed.unwrap().rect.min.y, 60.0, "{name}");
        assert_eq!(top(&h), bar, "{name}");
    }
}

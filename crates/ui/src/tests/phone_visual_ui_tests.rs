//! A report read on a phone (`crate::recompose`, `crate::phone_visual`): a page without a mobile layout is
//! one column a thumb scrolls, a tap opens a visual over the whole screen, a finger slid along it reads its
//! values, and the arrow, a swipe or the browser's back give the page again as it was.

use std::cell::Cell;
use std::rc::Rc;

use bicraft_engine::Session;
use egui::{Rect, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{steps, wait};
use super::phone_ui_tests::{LYING, UPRIGHT, finger, on_server, quick_finger, reader, thumbs, turn_to};
use crate::App;

/// A page of the computer with two figures, a line of two measures, bars and a slicer at its right.
pub(super) fn session() -> Session {
    let mut s = Session::new();
    let rows = r#"#table({"Month", "Shop", "Amount", "Before"}, {{1, "Lyon", 10, 8}, {2, "Lyon", 30, 20}, {3, "Paris", 20, 25}, {4, "Paris", 60, 40}})"#;
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Shop"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [
        ("Month", "int64"),
        ("Shop", "string"),
        ("Amount", "double"),
        ("Before", "double"),
    ] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    for (name, of) in [("Total", "Amount"), ("Earlier", "Before")] {
        run(
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": format!("SUM(Sales[{of}])"), "format_string": "#,0"}),
        );
    }
    run("report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, (x, y, w, h), binds) in [
        (
            "lineChart",
            (40, 300, 700, 380),
            vec![("Category", "Sales[Month]"), ("Y", "[Total]"), ("Y", "[Earlier]")],
        ),
        ("card", (40, 40, 300, 180), vec![("Values", "[Total]")]),
        ("card", (380, 40, 300, 180), vec![("Values", "[Earlier]")]),
        (
            "clusteredBarChart",
            (780, 300, 460, 380),
            vec![("Category", "Sales[Shop]"), ("Y", "[Total]")],
        ),
        ("slicer", (900, 40, 300, 200), vec![("Values", "Sales[Shop]")]),
    ] {
        let p =
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": w, "height": h, "fields": []});
        let v = s.execute("visual.add", &p).unwrap()["visual"].clone();
        for (role, field) in binds {
            s.execute(
                "visual.bind",
                &json!({"page": page, "visual": v, "role": role, "field": field}),
            )
            .unwrap();
        }
        if ty == "lineChart" {
            s.execute(
                "visual.format",
                &json!({"page": page, "visual": v, "background": {"show": false}}),
            )
            .unwrap();
        }
    }
    s.execute("page.add", &json!({"display_name": "Second"})).unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The visuals of the page drawn: their type and place (report pixels), in the order they are read.
fn seen(h: &Harness<'_, App>) -> Vec<(String, String, Rect)> {
    let d = crate::mobile::drawn_of(h.state()).unwrap();
    let all = d["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
    let n = |v: &Value, k: &str| v[k].as_f64().unwrap() as f32;
    all.iter()
        .map(|v| {
            let at = Rect::from_min_size(pos2(n(v, "x"), n(v, "y")), vec2(n(v, "width"), n(v, "height")));
            let of = |k: &str| v[k].as_str().unwrap().to_string();
            (of("type"), of("name"), at)
        })
        .collect()
}

/// Where the middle of the first visual of type `ty` is on screen.
fn place(h: &Harness<'_, App>, ty: &str) -> egui::Pos2 {
    let p = h.state().placed.unwrap();
    let (_, _, at) = seen(h).into_iter().find(|v| v.0 == ty).unwrap();
    p.rect.min + at.center().to_vec2() * p.zoom
}

fn open(h: &mut Harness<'_, App>, ty: &str) {
    let mut at = place(h, ty);
    let foot = h.ctx.content_rect().max.y - 100.0;
    if at.y > foot {
        finger(h, pos2(200.0, 400.0), vec2(0.0, foot - at.y));
        at = place(h, ty);
    }
    finger(h, at, Vec2::ZERO);
    wait(h, "the visual open", |h| {
        crate::phone_visual::shown(h.state(), &h.ctx)
    });
    steps(h, 4);
}

fn read(h: &Harness<'_, App>) -> crate::phone_visual::Read {
    h.state().phone.open.read.clone().unwrap()
}

#[test]
fn a_page_without_a_phone_layout_is_one_column_with_its_figures_first() {
    for w in [360.0, 390.0, 430.0] {
        let h = reader((w, 780.0), session);
        assert!(crate::mobile::drawn(h.state()));
        let drawn = h.state().placed.unwrap();
        assert!((drawn.rect.width() - w).abs() < 1.0, "it fills the width");
        let all = seen(&h);
        let order: Vec<&str> = all.iter().map(|v| v.0.as_str()).collect();
        assert_eq!(
            order,
            ["card", "card", "lineChart", "clusteredBarChart"],
            "{all:?}"
        );
        let page = Rect::from_min_size(egui::Pos2::ZERO, drawn.rect.size() / drawn.zoom);
        for (i, a) in all.iter().enumerate() {
            assert!(page.contains_rect(a.2), "{a:?} is cut by {page:?}");
            for b in &all[i + 1..] {
                assert!(!a.2.intersects(b.2), "{a:?} is over {b:?}");
            }
        }
        // the charts take the whole width
        assert!(all.iter().skip(2).all(|v| v.2.width() > page.width() * 0.9));
    }
}

#[test]
fn nothing_of_the_phones_page_is_in_the_report_nor_in_a_wider_window() {
    let mut h = reader((390.0, 780.0), session);
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let width = |s: &Value| s["report"]["pages"][0]["width"].as_f64();
    assert_eq!(width(&snap), Some(1280.0));
    h.set_size(vec2(601.0, 780.0));
    h.state_mut().shell.touch = false;
    steps(&mut h, 4);
    assert!(!crate::mobile::drawn(h.state()));
    let p = h.state().placed.unwrap();
    assert!(
        (p.rect.width() / p.zoom - 1280.0).abs() < 1.0,
        "the page itself: {p:?}"
    );
}

#[test]
fn the_page_as_on_the_computer_is_one_touch_away_and_keeps_its_taps() {
    let mut h = reader((390.0, 780.0), session);
    h.get_by_label("Mobile layout").click();
    steps(&mut h, 4);
    assert!(!crate::mobile::drawn(h.state()));
    let p = h.state().placed.unwrap();
    finger(&mut h, p.rect.min + vec2(300.0, 500.0) * p.zoom, Vec2::ZERO);
    steps(&mut h, 6);
    assert!(
        !crate::phone_visual::shown(h.state(), &h.ctx),
        "a tap there selects"
    );
}

#[test]
fn a_tap_opens_a_visual_and_a_finger_slid_along_it_reads_each_value() {
    let mut h = reader((390.0, 780.0), session);
    open(&mut h, "lineChart");
    let drawn = h.state().placed.unwrap().rect;
    assert!(drawn.width() > 380.0 && drawn.height() > 400.0, "{drawn:?}");
    // before a finger comes: the last value, with the other line's
    assert!(h.query_all_by_label("60").count() > 0);
    let left = pos2(drawn.min.x + 60.0, drawn.center().y);
    let mut heads = Vec::new();
    for k in 0..=12 {
        quick_finger(&mut h, left + vec2(k as f32 * 25.0, 0.0), k == 0, k == 12);
        heads.push(read(&h).head);
    }
    heads.dedup();
    assert_eq!(heads, ["1", "2", "3", "4"], "each month in turn");
    assert_eq!(read(&h).others, [("Earlier".to_string(), "40".to_string())]);
    // bars are read by their line, wherever the finger is across them
    h.get_by_label("Back to report").click();
    wait(&mut h, "the page", |h| {
        !crate::phone_visual::shown(h.state(), &h.ctx)
    });
    steps(&mut h, 4);
    open(&mut h, "clusteredBarChart");
    let drawn = h.state().placed.unwrap().rect;
    let at = |y: f32| pos2(drawn.max.x - 12.0, drawn.min.y + drawn.height() * y);
    quick_finger(&mut h, at(0.3), true, true);
    let first = read(&h);
    quick_finger(&mut h, at(0.75), true, true);
    let last = read(&h);
    let mut shops = [first.head, last.head];
    shops.sort();
    assert_eq!(shops, ["Lyon", "Paris"]);
}

#[test]
fn the_arrow_a_swipe_and_the_browsers_back_give_the_page_again_where_it_was() {
    let held = Rc::new(Cell::new(false));
    let back = Rc::new(Cell::new(false));
    let mut h = reader((390.0, 500.0), session);
    let (hold, pressed) = (held.clone(), back.clone());
    h.state_mut().shell.back = Some(crate::phone_visual::Back {
        hold: Box::new(move |on| hold.set(on)),
        pressed: Box::new(move || pressed.replace(false)),
    });
    finger(&mut h, pos2(200.0, 420.0), vec2(4.0, -220.0));
    let was = h.state().placed.unwrap();
    for way in ["arrow", "swipe", "back", "escape"] {
        open(&mut h, "lineChart");
        assert!(held.get(), "Back closes it");
        match way {
            "arrow" => h.get_by_label("Back to report").click(),
            "swipe" => finger(&mut h, pos2(8.0, 300.0), vec2(160.0, 6.0)),
            "back" => {
                // the browser has taken its step
                held.set(false);
                back.set(true);
            }
            _ => h.key_press(egui::Key::Escape),
        }
        wait(&mut h, way, |h| !crate::phone_visual::shown(h.state(), &h.ctx));
        steps(&mut h, 4);
        assert!(!held.get(), "{way}: Back leaves the report again");
        let now = h.state().placed.unwrap();
        assert!(
            now.rect.min.distance(was.rect.min) < 1.0,
            "{way}: {now:?} {was:?}"
        );
    }
}

#[test]
fn a_visual_open_stays_open_with_its_value_when_the_phone_is_turned() {
    let mut h = reader((UPRIGHT.x, UPRIGHT.y), session);
    open(&mut h, "lineChart");
    let drawn = h.state().placed.unwrap().rect;
    quick_finger(&mut h, pos2(drawn.min.x + 60.0, drawn.center().y), true, true);
    let value = read(&h);
    let answers = h.state().answers;
    for _ in 0..2 {
        turn_to(&mut h, LYING);
        let lying = h.state().placed.unwrap().rect;
        assert!(crate::phone_visual::shown(h.state(), &h.ctx));
        assert!(lying.width() > LYING.x * 0.7, "it takes the width: {lying:?}");
        let said = h.query_all_by_label(&value.value).next().unwrap().rect();
        assert!(said.max.x <= lying.min.x + 1.0, "the value is at its side");
        assert_eq!(read(&h).head, value.head);
        turn_to(&mut h, UPRIGHT);
        assert_eq!(read(&h).head, value.head);
        assert_eq!(h.state().placed.unwrap().rect, drawn);
    }
    assert_eq!(h.state().answers, answers, "nothing is asked again");
}

#[test]
fn a_visual_open_has_its_table_and_controls_for_a_thumb() {
    for size in [UPRIGHT, LYING] {
        let mut h = on_server("fr-FR", "reader", (UPRIGHT.x, UPRIGHT.y), session);
        open(&mut h, "clusteredBarChart");
        turn_to(&mut h, size);
        let bar = Rect::from_min_size(egui::Pos2::ZERO, vec2(size.x, crate::phone::BAR_H));
        let all = super::phone_ui_tests::drawn(&h, bar);
        super::phone_ui_tests::none_cross("visual", &all, bar);
        thumbs("visual", &all);
        h.get_by_label("Afficher sous forme de tableau").click();
        wait(&mut h, "the table", |h| {
            crate::focus::current(h.state()).is_some_and(|f| f.table)
        });
        steps(&mut h, 3);
        assert!(crate::phone_visual::shown(h.state(), &h.ctx));
        h.get_by_label("Afficher sous forme de tableau").click();
        wait(&mut h, "the visual alone", |h| {
            crate::focus::current(h.state()).is_some_and(|f| !f.table)
        });
    }
}

#[test]
fn a_visual_keeps_the_colour_it_stood_on_and_the_title_written_over_it() {
    let make = || {
        let mut s = session();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let band = json!({"page": page, "shape": "rectangle", "x": 0, "y": 240, "width": 760, "height": 480});
        let band = run("shape.add", band)["visual"].clone();
        run(
            "visual.format",
            json!({"page": page, "visual": band, "objects": [
                {"object": "fill", "property": "show", "value": true},
                {"object": "fill", "property": "fillColor", "value": {"color": "#4A1525"}},
                {"object": "fill", "property": "transparency", "value": 0}
            ]}),
        );
        run(
            "visual.order",
            json!({"page": page, "visual": band, "to": "back"}),
        );
        let title = json!({"page": page, "x": 40, "y": 260, "width": 600, "height": 30, "text": "Sales, month by month"});
        run("textbox.add", title);
        s
    };
    let mut h = reader((390.0, 780.0), make);
    let d = crate::mobile::drawn_of(h.state()).unwrap().clone();
    let all = d["report"]["pages"][0]["visuals"].as_array().unwrap();
    let at = |v: &Value| v["y"].as_f64().unwrap()..v["y"].as_f64().unwrap() + v["height"].as_f64().unwrap();
    let panel = all
        .iter()
        .find(|v| v[crate::recompose::PANEL] == json!(true))
        .unwrap();
    assert_eq!(panel["format"]["background"]["color"], "#4A1525");
    let line = all.iter().find(|v| v["type"] == "lineChart").unwrap();
    assert!(
        at(panel).contains(&at(line).start) && at(panel).contains(&at(line).end),
        "{:?} {:?} {}",
        at(panel),
        at(line),
        line["format"]
    );
    open(&mut h, "lineChart");
    let (bg, text) = crate::phone_visual::ground(h.state());
    assert_eq!(bg, egui::Color32::from_rgb(0x4A, 0x15, 0x25));
    assert!(crate::theme::contrast(bg, text) >= 4.5);
    h.get_by_label("Sales, month by month");
}

#[test]
fn a_phone_layout_keeps_its_places_and_takes_the_colours_of_the_pages_picture() {
    let h = reader((390.0, 780.0), || {
        let mut s = Session::new();
        let p = json!({"id": "care", "as_of": "2026-12-15", "lang": "en"});
        s.execute("template.new", &p).unwrap();
        s
    });
    assert!(crate::mobile::drawn(h.state()));
    let l = h.state().loaded.as_ref().unwrap();
    let own = &l.snap["report"]["pages"][0];
    assert!(
        own["background_image"]["image"].is_object(),
        "a picture for the wide page"
    );
    let drawn = crate::mobile::drawn_of(h.state()).unwrap();
    let p = &drawn["report"]["pages"][0];
    assert!(p["background_image"].is_null());
    let all = p["visuals"].as_array().unwrap();
    let panels = all.iter().filter(|v| v[crate::recompose::PANEL] == json!(true));
    assert!(panels.count() > 0, "the dark side of the page is under its texts");
    for v in own["visuals"].as_array().unwrap() {
        if v["mobile"].is_object() && v["type"].is_string() {
            let there = all.iter().find(|o| o["name"] == v["name"]).unwrap();
            assert_eq!((&there["x"], &there["y"]), (&v["mobile"]["x"], &v["mobile"]["y"]));
        }
    }
}

#[test]
fn a_page_drawn_by_the_window_is_small_first_then_sharp_where_it_is_read() {
    let mut h = reader((390.0, 500.0), session);
    let shown = |h: &Harness<'_, App>| h.state().shown.as_ref().unwrap().0;
    let whole = shown(&h).scale_milli;
    // the browser's screen: dense, and no thread to draw
    h.ctx.set_pixels_per_point(3.0);
    let pages = crate::pages::Pages::in_the_window(crate::pages::font_book());
    h.state_mut().pages = Some(pages);
    h.step();
    h.step();
    let first = shown(&h);
    assert!(first.scale_milli <= whole + 1, "{first:?}");
    let h0 = crate::phone_tiles::count(h.state());
    // a finger moves: no piece is drawn meanwhile
    quick_finger(&mut h, pos2(200.0, 300.0), true, false);
    let held = crate::phone_tiles::count(h.state());
    quick_finger(&mut h, pos2(200.0, 260.0), false, false);
    assert_eq!(crate::phone_tiles::count(h.state()), held);
    quick_finger(&mut h, pos2(200.0, 260.0), false, true);
    steps(&mut h, 30);
    let placed = h.state().placed.unwrap();
    let all = (placed.rect.height() * 3.0 / 384.0).ceil() as usize;
    assert!(all > h0 && crate::phone_tiles::count(h.state()) == all, "{all}");
}

/// A panel several times higher than a piece is drawn to its end: the page made sharp has the colours it has
/// whole.
#[test]
fn a_high_panel_is_whole_when_the_page_is_drawn_in_pieces() {
    let drawn = |pieces: bool| {
        let shell = super::backstage_tests::engine_shell(crate::shell::Caps::DESKTOP, || {
            let mut s = Session::new();
            let p = json!({"id": "retail", "as_of": "2026-12-15", "lang": "en"});
            s.execute("template.new", &p).unwrap();
            s
        });
        let mut app = App::new("en-US", shell).with_sync_render();
        app.chrome = crate::reading::Chrome::Viewer;
        app.open_path(std::path::Path::new("shop.pbip"));
        let mut o = crate::offscreen::Offscreen::new(vec2(390.0, 1200.0), 2.0).unwrap();
        for _ in 0..8 {
            o.frame(&mut app);
        }
        if pieces {
            let pages = crate::pages::Pages::in_the_window(crate::pages::font_book());
            app.pages = Some(pages);
        }
        for _ in 0..24 {
            o.frame(&mut app);
        }
        assert_eq!(crate::phone_tiles::count(&app) > 0, pieces);
        let out = o.frame(&mut app);
        let img = o.draw(&out).unwrap();
        // down the left edge, where nothing is written
        (100..2200)
            .step_by(8)
            .map(|y| img[(6, y)])
            .collect::<Vec<egui::Color32>>()
    };
    let (whole, sharp) = (drawn(false), drawn(true));
    let near = |a: &egui::Color32, b: &egui::Color32| a.r().abs_diff(b.r()) < 24;
    let apart = whole.iter().zip(&sharp).filter(|(a, b)| !near(a, b)).count();
    assert!(apart <= 1, "{apart} of {}", whole.len());
}

#[test]
fn a_slicer_its_author_put_on_the_phones_page_opens_its_values_in_a_sheet() {
    // (on a page laid out again it is a pill, `phone_filters_ui_tests`)
    let mut h = reader((390.0, 780.0), || {
        let mut s = session();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        s.execute("visual.mobile_auto", &json!({"page": page})).unwrap();
        s
    });
    let at = place(&h, "slicer") + vec2(0.0, 12.0);
    finger(&mut h, at, Vec2::ZERO);
    steps(&mut h, 4);
    // (the page under it has one too, smaller)
    let all: Vec<Rect> = h.get_all_by_label("Paris").map(|n| n.rect()).collect();
    let paris = *all.iter().find(|r| r.width() > 300.0).unwrap();
    assert!(paris.height() >= crate::phone::THUMB - 0.5, "{paris:?}");
    finger(&mut h, paris.center(), Vec2::ZERO);
    wait(&mut h, "Paris picked", |h| {
        let l = h.state().loaded.as_ref().unwrap();
        l.snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["slicer"]["selected"] == json!(["Paris"]))
    });
}

#[test]
fn nothing_moves_where_the_system_asks_for_less_motion() {
    for less in [true, false] {
        let mut h = reader((390.0, 780.0), session);
        h.state_mut().shell.less_motion = Some(Box::new(move || less));
        let at = place(&h, "lineChart");
        finger(&mut h, at, Vec2::ZERO);
        wait(&mut h, "open", |h| crate::phone_visual::shown(h.state(), &h.ctx));
        let moves = h.state().phone.open.moves();
        assert_eq!(moves, !less);
    }
}

#[test]
fn a_hostile_page_is_laid_out_or_refused_and_never_ends_the_window() {
    let fonts = crate::pages::font_book();
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    let visuals = [
        json!([]),
        json!([null, 3, "x", {}, {"type": "textbox"}]),
        json!([{"type": "lineChart", "x": 1e300, "y": -1e300, "width": -5, "height": null, "fields": 7, "data": []}]),
        json!([{"name": "a", "parent_group": "b", "type": "card"}, {"name": "b", "parent_group": "a", "type": null}]),
        json!([{"type": "textbox", "x": 0, "y": 0, "width": 1e9, "height": 1e9,
                "text": {"paragraphs": [{"runs": [{"text": "9", "font_size": 1e300}]}, {"runs": 4}, 5]}}]),
        json!([{"type": "slicer", "slicer": 3, "format": "x"}, {"type": "cardVisual", "format": {"card": 3, "padding": 4, "title": 2}}]),
    ];
    for v in visuals {
        for (w, height) in [
            (json!(1280), json!(720)),
            (json!(0), json!(-1)),
            (json!(1e308), json!("x")),
        ] {
            let snap = json!({"report": {"theme": 3, "pages": [{"name": "p", "width": w, "height": height, "visuals": v}]}});
            let mut own = snap.clone();
            crate::recompose::make_room(&mut own, 0);
            if let Some(mut d) = crate::recompose::snapshot(&snap, 0, &assets, &fonts, &[]) {
                crate::recompose::make_room(&mut d, 0);
                let p = &d["report"]["pages"][0];
                assert!(
                    p["height"]
                        .as_f64()
                        .is_some_and(|h| h.is_finite() && h > 0.0 && h < 10_000.0),
                    "{p}"
                );
            }
        }
    }
    assert!(crate::recompose::snapshot(&json!({}), 9, &assets, &fonts, &[]).is_none());
}

/// The picture of the window `size` large, in software, after `set`.
fn picture(size: Vec2, set: impl Fn(&mut App)) -> Vec<egui::Color32> {
    let shell = super::backstage_tests::engine_shell(crate::shell::Caps::DESKTOP, session);
    let mut app = App::new("en-US", shell).with_sync_render();
    app.chrome = crate::reading::Chrome::Viewer;
    app.open_path(std::path::Path::new("shop.pbip"));
    set(&mut app);
    let mut o = crate::offscreen::Offscreen::new(size, 1.0).unwrap();
    for _ in 0..12 {
        o.frame(&mut app);
        set(&mut app);
    }
    let out = o.frame(&mut app);
    o.draw(&out).unwrap().pixels().to_vec()
}

#[test]
fn a_window_wider_than_a_phone_is_the_same_whatever_the_phone_would_do() {
    let still = |_: &mut App| {};
    let phone = |app: &mut App| {
        app.phone.computer = !app.phone.computer;
        app.phone.zoom = Some(3.0);
        if app.loaded.is_some() {
            crate::phone_sheet::toggle(app, crate::phone_sheet::What::Pages);
        }
        app.phone.open.read = Some(crate::phone_visual::Read {
            head: "1".into(),
            name: "Total".into(),
            value: "10".into(),
            ..Default::default()
        });
        app.shell.less_motion = Some(Box::new(|| false));
    };
    for size in [vec2(601.0, 780.0), vec2(1280.0, 800.0)] {
        assert!(picture(size, still) == picture(size, phone), "{size:?}");
    }
    let narrow = vec2(390.0, 780.0);
    assert!(
        picture(narrow, still) != picture(narrow, phone),
        "it does on a phone"
    );
}

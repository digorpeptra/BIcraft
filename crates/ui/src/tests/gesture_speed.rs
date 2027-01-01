//! What the hand waits for (docs/dev/checks.md, "The window by gesture, and the browser app"): the gestures the
//! other speed
//! tests leave out, in the window without a window of [`super`], on the sizes a person meets:
//!
//! - the first picture, a page of 5, 30 and 100 visuals, there and back;
//! - a table and a matrix of [`ROWS`] rows turned by the wheel, the pointer over a dense chart;
//! - a slicer of [`MEMBERS`] members turned and picked;
//! - a page of combo charts with a legend, donuts and waterfalls: opened, its data changed;
//! - a formula typed beside a model of [`TABLES`] tables, that model's diagram, the Format pane;
//! - the theme and the language changed;
//! - the same page in French, Arabic and Japanese, the last two in letters the system's fonts bring.
//!
//! Each gesture gives the time to its result and the frames meanwhile; after each, a window left alone
//! draws nothing. They are part of `cargo xtask ui-speed` (their names hold `speed_ui_tests::`).
//! Role: measure window (ui)

use std::time::Instant;

use bicraft_render::fallback::search;
use bicraft_render::hits::HitAction;
use egui::{Pos2, Vec2};

use super::super::speed_scroll::{caught_up, scroll_view, session as large_report};
use super::super::speed_ui_tests::{Budget, Frames, GATE, Report};
use super::*;
use crate::shell::{FindFaces, Shell};
use crate::theme::Brightness;

/// Rows of the table, of the matrix and of the charts.
const ROWS: usize = 100_000;
/// Members of the slicer.
const MEMBERS: usize = 50_000;
/// Tables of the model a formula is typed beside.
const TABLES: usize = 200;
/// Frames a window left alone may draw in ten seconds after a gesture: the status bar's words on it go
/// once, a few seconds later.
const ALONE: usize = 5;

/// One frame, whole.
fn frame(w: &mut Window) -> Duration {
    let c = w.frame();
    c.pass + c.tessellation
}

/// The time from `act` to `done`, and the frames meanwhile.
fn gesture(
    w: &mut Window,
    r: &mut Report,
    what: &str,
    act: impl FnOnce(&mut Window),
    done: impl Fn(&App) -> bool,
) {
    let b: &Budget = &GATE;
    let t = Instant::now();
    act(w);
    let mut frames = Frames(vec![frame(w)]);
    while !done(&w.app) {
        assert!(t.elapsed() < WAIT, "never: {what} ({:?})", w.app.error);
        std::thread::sleep(Duration::from_millis(1));
        frames.0.push(frame(w));
    }
    r.latency(&format!("{what}: to drawn"), t.elapsed(), b.latency);
    r.frames(&format!("{what}: frames"), &frames, b);
    w.settle();
}

/// [`FRAMES`] frames, each after its `step`; then the window rests.
fn moving(w: &mut Window, r: &mut Report, what: &str, mut step: impl FnMut(&mut Window, usize)) {
    let frames = (0..FRAMES).map(|k| {
        step(w, k);
        frame(w)
    });
    r.frames(what, &Frames(frames.collect()), &GATE);
    w.settle();
}

/// Turns to page `n`.
fn turn(w: &mut Window, r: &mut Report, n: usize, what: &str) {
    let page = w.app.page_names()[n].0.clone();
    gesture(
        w,
        r,
        what,
        |w| w.app.interact(json!({"action": "page", "page": page})),
        move |a| a.active_page() == n && drawn(a, n),
    );
    w.alone("gestures", what, ALONE);
}

/// Pages of 5, 30 and 100 visuals.
fn pages() -> Session {
    let mut s = model(20_000, false);
    for n in [5, 30, 100] {
        if n != 5 {
            s.execute("page.add", &json!({"display_name": format!("{n}")}))
                .unwrap();
        }
        s = visuals_on(s, usize::from(n != 5) + usize::from(n == 100), n);
    }
    s
}

#[test]
fn a_page_is_turned_and_the_window_changes_its_look() {
    let mut r = Report::default();
    let t = Instant::now();
    let mut app = App::new("en-US", shell_of(pages));
    app.tab = Tab::Report;
    let mut w = Window::of(app);
    r.latency(
        "the start screen: first frame",
        t.elapsed() + frame(&mut w),
        GATE.latency,
    );
    gesture(
        &mut w,
        &mut r,
        "a report opened",
        |w| w.app.open_path(Path::new("frames.pbip")),
        |a| drawn(a, 0),
    );
    for (n, visuals) in [(1, 30), (2, 100), (0, 5)] {
        turn(&mut w, &mut r, n, &format!("a page of {visuals} visuals"));
    }
    for (n, visuals) in [(1, 30), (2, 100)] {
        turn(&mut w, &mut r, n, &format!("a page of {visuals} visuals, again"));
    }
    moving(
        &mut w,
        &mut r,
        "100 visuals: the pointer over them",
        over_the_page,
    );

    // the Format pane of the page's first chart
    let page = w.app.page_names()[2].0.clone();
    let chart = {
        let snap = &w.app.loaded.as_ref().unwrap().snap;
        let all = snap["report"]["pages"][2]["visuals"].as_array().unwrap();
        let v = all.iter().find(|v| v["type"] == "clusteredColumnChart").unwrap();
        v["name"].as_str().unwrap().to_string()
    };
    crate::canvas::select(&mut w.app, &page, &[chart]);
    w.settle();
    gesture(
        &mut w,
        &mut r,
        "the Format pane opened",
        |w| w.app.panes.format.tab = crate::format_pane::Tab::Format,
        |a| a.panes.format.own.is_some() && a.calls_pending() == 0,
    );
    moving(&mut w, &mut r, "the Format pane: frames after", |_, _| {});

    for (theme, what) in [
        (Brightness::Dark, "the dark theme"),
        (Brightness::Light, "the light theme"),
    ] {
        gesture(&mut w, &mut r, what, |w| w.app.set_theme(theme), |a| drawn(a, 2));
        w.alone("gestures", what, ALONE);
    }
    for tag in ["fr-FR", "de-DE", "en-US"] {
        let what = format!("the interface in {tag}");
        gesture(
            &mut w,
            &mut r,
            &what,
            |w| w.app.set_language(tag),
            |a| drawn(a, 2) && a.calls_pending() == 0,
        );
        w.alone("gestures", &what, ALONE);
    }
    r.save_and_compare("gestures-pages");
}

/// The wheel over visual `name`, three rows a frame, until its rows are drawn.
fn wheel_over(w: &mut Window, r: &mut Report, what: &str, name: &str) {
    w.until(what, |a| {
        a.calls_pending() == 0 && scroll_view(a, name).is_some_and(|(m, _)| m["count"].as_u64() > Some(2_000))
    });
    w.settle();
    let (m, rect) = scroll_view(&w.app, name).unwrap();
    let at = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    let area = rect.min
        + Vec2::new(
            at("area_x") + at("area_w") / 3.0,
            at("area_y") + at("area_h") / 2.0,
        );
    let placed = w.app.placed.unwrap();
    let step = at("step").max(1.0) * placed.zoom;
    w.hover(placed.rect.min + area.to_vec2() * placed.zoom);
    w.settle();
    moving(w, r, &format!("{what}: the wheel, per frame"), |w, _| {
        w.wheel(-3.0 * step);
    });
    let was = w.app.scroll.get(name).copied().unwrap_or(0);
    gesture(
        w,
        r,
        &format!("{what}: a turn of the wheel"),
        |w| w.wheel(-10.0 * step),
        |a| caught_up(a, name) && a.scroll.get(name).is_some_and(|first| *first > was),
    );
    w.alone("gestures", what, ALONE);
}

#[test]
fn large_visuals_turn_under_the_wheel_and_the_pointer() {
    let mut r = Report::default();
    let mut w = Window::open(|| large_report(ROWS));
    w.settle();
    wheel_over(&mut w, &mut r, "a table of 100,000 rows", "S1");
    turn(&mut w, &mut r, 1, "a matrix of 100,000 rows");
    wheel_over(&mut w, &mut r, "a matrix of 100,000 rows", "S2");
    turn(&mut w, &mut r, 4, "a line of 100,000 points");
    // the whole range is read after the page's own values
    w.until("the line whole", |a| a.calls_pending() == 0);
    w.settle();
    moving(
        &mut w,
        &mut r,
        "a line of 100,000 points: the pointer over it",
        over_the_page,
    );
    w.events.push(Event::PointerGone);
    w.settle();
    w.alone("gestures", "a line of 100,000 points", ALONE);
    r.save_and_compare("gestures-large");
}

#[test]
fn a_slicer_of_many_members_turns_and_answers() {
    let mut r = Report::default();
    let mut w = Window::open(|| large_report(MEMBERS));
    w.settle();
    turn(&mut w, &mut r, 3, "a slicer of 50,000 members");
    wheel_over(&mut w, &mut r, "a slicer of 50,000 members", "S4");
    let item = {
        let (_, Ok(img)) = w.app.shown.as_ref().unwrap() else {
            panic!("the page is not drawn")
        };
        let hit = img.hits.iter().filter(|h| h.visual == "S4").find(
            |h| matches!(&h.action, HitAction::Send { action, .. } if action["action"] == "slicer_toggle"),
        );
        let (x, y, width, height) = hit.unwrap().shape.bounds();
        Pos2::new(x + width / 2.0, y + height / 2.0)
    };
    let placed = w.app.placed.unwrap();
    let at = placed.rect.min + item.to_vec2() * placed.zoom;
    let seq = w.app.loaded.as_ref().unwrap().seq;
    gesture(
        &mut w,
        &mut r,
        "a member picked",
        |w| {
            w.hover(at);
            w.button(at, true);
            w.button(at, false);
        },
        |a| a.loaded.as_ref().is_some_and(|l| l.seq > seq) && drawn(a, 3) && a.calls_pending() == 0,
    );
    w.alone("gestures", "a member picked", ALONE);
    r.save_and_compare("gestures-slicer");
}

/// `s` given, on its page `page`, combo charts with a legend, donuts and waterfalls: of few members, then of 500.
fn charts_that_add_up(mut s: Session, page: usize) -> Session {
    let page = s.report.as_ref().unwrap().pages[page].name.clone();
    let charts = [
        ("lineClusteredColumnComboChart", "Series", "Y2"),
        ("lineStackedColumnComboChart", "Series", "Y2"),
        ("donutChart", "Series", ""),
        ("waterfallChart", "Breakdown", ""),
    ];
    let axes = [
        ("Sales[Region]", "Sales[Qty]", "[Total]"),
        ("Sales[Product]", "Sales[Region]", "[Average]"),
    ];
    for (row, (axis, legend, value)) in (0i64..).zip(axes) {
        for (column, (ty, split, line)) in (0i64..).zip(charts) {
            let mut fields = vec![
                json!({"role": "Category", "field": axis}),
                json!({"role": split, "field": legend}),
                json!({"role": "Y", "field": value}),
            ];
            if !line.is_empty() {
                fields.push(json!({"role": line, "field": "[Units]"}));
            }
            s.execute(
                "visual.add",
                &json!({"page": page, "visual_type": ty, "x": column * 320 + 2, "y": row * 360 + 2,
                        "width": 316, "height": 356, "fields": fields}),
            )
            .unwrap_or_else(|e| panic!("{ty}: {e}"));
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

#[test]
fn combos_donuts_and_waterfalls_are_drawn_and_drawn_again() {
    let mut r = Report::default();
    let mut w = Window::open(|| {
        let mut s = model(ROWS, false);
        s.execute("page.add", &json!({"display_name": "Charts"})).unwrap();
        charts_that_add_up(visuals_on(s, 0, 1), 1)
    });
    w.settle();
    let what = "combos, donuts and waterfalls";
    turn(&mut w, &mut r, 1, what);
    w.shot("combos-donuts-waterfalls");
    turn(&mut w, &mut r, 0, "a page of one visual");
    turn(&mut w, &mut r, 1, &format!("{what}, again"));
    moving(
        &mut w,
        &mut r,
        &format!("{what}: the pointer over them"),
        over_the_page,
    );
    w.events.push(Event::PointerGone);
    w.settle();
    for by in 2..5 {
        let seq = w.app.loaded.as_ref().unwrap().seq;
        gesture(
            &mut w,
            &mut r,
            &format!("{what}: their data times {by}"),
            |w| new_data(w, by),
            |a| a.loaded.as_ref().is_some_and(|l| l.seq > seq) && drawn(a, 1) && a.calls_pending() == 0,
        );
    }
    for theme in [Brightness::Dark, Brightness::Light] {
        gesture(
            &mut w,
            &mut r,
            &format!("{what}: the theme {theme:?}"),
            |w| w.app.set_theme(theme),
            |a| drawn(a, 1),
        );
    }
    w.alone("gestures", what, ALONE);
    r.save_and_compare("gestures-charts");
}

#[test]
fn a_formula_is_typed_beside_a_long_model() {
    let mut r = Report::default();
    let mut w = Window::open(|| {
        let mut s = big_model(TABLES);
        for i in 0..TABLES {
            s.execute(
                "measure.add",
                &json!({"table": format!("T{i}"), "name": format!("Total {i}"),
                        "expression": format!("SUM(T{i}[Amount])")}),
            )
            .unwrap();
        }
        visuals_on(s, 0, 1)
    });
    w.settle();
    let ctx = w.ctx.clone();
    crate::formula::pick(&ctx, Kind::Measure, Some("T0"), "Total 0", true);
    w.until("the measure in the bar", |a| a.formula.text.contains("SUM"));
    w.settle();
    let end = w.app.formula.text.chars().count();
    w.app.formula.cursor_to = Some(end);
    w.settle();
    let typed: Vec<char> = " + CALCULATE ( SUM ( T1[Amount] ), T2[Flag] ) ".chars().collect();
    moving(&mut w, &mut r, "a formula typed, 200 tables", |w, k| {
        if let (0, Some(c)) = (k % 2, typed.get(k / 2)) {
            w.events.push(Event::Text(c.to_string()));
        }
    });
    assert!(w.app.formula.text.contains("CALCULATE"), "{}", w.app.formula.text);
    key(&mut w, egui::Key::Escape);
    w.settle();
    gesture(
        &mut w,
        &mut r,
        "the Model view of 200 tables",
        |w| w.app.show_tab(Tab::Model),
        |a| a.model_view.diagram().is_some_and(|d| d.cards.len() == TABLES),
    );
    let from = w.app.model_view.canvas.max - vec2(30.0, 30.0);
    w.hover(from);
    w.button(from, true);
    moving(&mut w, &mut r, "the Model view of 200 tables: panned", |w, k| {
        w.hover(from - vec2(3.0, 2.0) * k as f32);
    });
    w.button(from, false);
    w.settle();
    w.alone("gestures", "the Model view", ALONE);
    r.save_and_compare("gestures-model");
}

/// The desktop's search of the computer's fonts, for letters the bundled ones lack.
fn with_faces(mut shell: Shell) -> Shell {
    shell.find_faces = Some(FindFaces {
        find: Box::new(|ask, found| {
            std::thread::spawn(move || found(search(&ask, &[], true)));
        }),
        on_server: false,
    });
    shell
}

#[test]
fn the_window_reads_three_scripts() {
    let mut r = Report::default();
    type Doc = fn() -> Session;
    let documents: [(&str, &str, Doc); 3] = [
        ("French", "fr-FR", || page_of(10, model(2_000, false))),
        ("Arabic", "ar-SA", arabic),
        ("Japanese", "ja-JP", || page_of(10, model(2_000, false))),
    ];
    for (name, tag, make) in documents {
        let mut app = App::new(tag, with_faces(shell_of(make)));
        app.tab = Tab::Report;
        let mut w = Window::of(app);
        gesture(
            &mut w,
            &mut r,
            &format!("{name}: a report opened"),
            |w| w.app.open_path(Path::new("frames.pbip")),
            |a| drawn(a, 0) && !a.faces.pending(),
        );
        w.alone("gestures", name, ALONE);
        moving(
            &mut w,
            &mut r,
            &format!("{name}: the pointer over the page"),
            over_the_page,
        );
        gesture(
            &mut w,
            &mut r,
            &format!("{name}: the dark theme"),
            |w| w.app.set_theme(Brightness::Dark),
            |a| drawn(a, 0),
        );
        gesture(
            &mut w,
            &mut r,
            &format!("{name}: the Data view"),
            |w| w.app.show_tab(Tab::Data),
            |a| a.cmd.data.cell(0, 0).is_some(),
        );
        w.alone("gestures", name, ALONE);
    }
    r.save_and_compare("gestures-scripts");
}

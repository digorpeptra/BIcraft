//! What a user waits for in a day's work and [`super::speed_ui_tests`] does not time
//! (docs/dev/checks.md, "What is measured"): opening each built-in template, a report of twenty visuals opened and its
//! pages turned, a visual of a full page dragged and the move undone, a large table turned by the
//! wheel notch by notch, and the searches of the fields and of the commands, letter by letter.
//!
//! Beside each time the pages rendered for it are counted: a count says that work was done twice
//! where the times of two builds are too noisy to.

use std::path::Path;
use std::time::Instant;

use bicraft_engine::Session;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::backstage_tests::page_tab;
use super::speed_ui_tests::{
    Budget, Frames, GATE, Report, big_model, drawn, frame, idle, model, page_visuals, press, shell_of, until,
    visual_at, visual_x, window,
};
use crate::App;
use crate::actions::Call;
use crate::app::{Tab, Then};

/// Fact rows of the reports.
const ROWS: usize = 100_000;
/// Pages of the full report, twenty visuals each.
const PAGES: usize = 4;
/// Tables of the model whose fields are searched, six fields each.
const TABLES: usize = 300;

/// A report of [`PAGES`] pages `D1`… of twenty visuals each, then `T` with one table of every row.
fn full_report() -> Session {
    let mut s = model(ROWS, false);
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute("page.rename", &json!({"page": first, "display_name": "D1"}))
        .unwrap();
    for i in 2..=PAGES {
        s.execute("page.add", &json!({"display_name": format!("D{i}")}))
            .unwrap();
    }
    s.execute("page.add", &json!({"display_name": "T"})).unwrap();
    let pages: Vec<String> = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let (table, full) = pages.split_last().unwrap();
    for page in full {
        for (k, (ty, _, fields)) in page_visuals().into_iter().cycle().take(20).enumerate() {
            let (col, row) = ((k % 5) as i64, (k / 5) as i64);
            s.execute(
                "visual.add",
                &json!({"page": page, "visual_type": ty, "x": 10 + col * 254, "y": 8 + row * 177,
                        "width": 244, "height": 168, "fields": fields}),
            )
            .unwrap_or_else(|e| panic!("{ty}: {e}"));
        }
    }
    s.execute(
        "visual.add",
        &json!({"page": table, "visual_type": "tableEx", "x": 40, "y": 40, "width": 800, "height": 600,
                "fields": [{"role": "Values", "field": "Sales[Id]"}, {"role": "Values", "field": "Sales[Product]"},
                           {"role": "Values", "field": "[Total]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The pages rendered so far, counted by what each was rendered from.
#[derive(Default)]
struct Drawn {
    last: Option<crate::pages::Key>,
    n: usize,
}

impl Drawn {
    fn look(&mut self, a: &App) {
        let now = a.shown.as_ref().map(|(k, _)| *k);
        if now != self.last {
            self.n += 1;
            self.last = now;
        }
    }
}

/// Frames until `done`, counting the page pictures shown meanwhile.
fn watched(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) -> (Frames, usize) {
    let seen = std::cell::RefCell::new(Drawn {
        last: h.state().shown.as_ref().map(|(k, _)| *k),
        n: 0,
    });
    let (_, f) = until(h, what, |a| {
        seen.borrow_mut().look(a);
        done(a)
    });
    (f, seen.into_inner().n)
}

fn undo(h: &mut Harness<'_, App>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
}

/// The full report opened, its pages turned twice, a visual dragged and undone, the table turned.
#[test]
fn a_report_of_twenty_visuals_stays_responsive() {
    let b: &Budget = &GATE;
    let mut r = Report::default();
    let mut app = App::new("en-US", shell_of(full_report));
    app.tab = Tab::Report;
    app.open_path(Path::new("full.pbip"));
    let mut h = window(app);
    until(&mut h, "the full report", |a| a.loaded.is_some());
    let t = Instant::now();
    let (_, n) = watched(&mut h, "its first page with its data", |a| drawn(a, 0));
    r.latency("twenty visuals: opened to drawn", t.elapsed(), b.latency);
    r.count("twenty visuals: opened, pages rendered", n);
    r.memory("twenty visuals: memory after opening");
    idle(&mut h, 5);

    // each page for the first time, then again
    for round in ["first time", "again"] {
        let (mut took, mut frames, mut rendered) = (Vec::new(), Frames::default(), 0);
        for index in [1, 2, 3, 0] {
            let label = format!("D{}", index + 1);
            let tab = page_tab(&h, &label).center();
            h.hover_at(tab);
            frame(&mut h);
            let t = Instant::now();
            press(&mut h, tab, true);
            press(&mut h, tab, false);
            let (f, n) = watched(&mut h, &label, |a| drawn(a, index));
            took.push(t.elapsed());
            frames.0.extend(f.0);
            rendered += n;
            idle(&mut h, 3);
        }
        took.sort();
        r.latency(
            &format!("twenty visuals: page turned, {round}"),
            took[took.len() / 2],
            b.latency,
        );
        r.frames(&format!("twenty visuals: turning, {round}, frames"), &frames, b);
        r.count(
            &format!("twenty visuals: turned, {round}, pages rendered"),
            rendered,
        );
    }

    // a visual dragged, then the move undone, five times
    let (mut drag, mut release, mut undone) = (Frames::default(), Vec::new(), Vec::new());
    let (mut moved_drawn, mut undone_drawn) = (0, 0);
    for _ in 0..5 {
        let (chart, x0, from) = visual_at(h.state(), "clusteredColumnChart");
        h.hover_at(from);
        frame(&mut h);
        press(&mut h, from, true);
        frame(&mut h);
        for k in 1..=60 {
            h.event(Event::PointerMoved(from + vec2(k as f32, k as f32 / 2.0)));
            drag.0.push(frame(&mut h));
        }
        let t = Instant::now();
        press(&mut h, from + vec2(60.0, 30.0), false);
        let (_, n) = watched(&mut h, "the moved visual drawn", |a| {
            visual_x(a, &chart).is_some_and(|x| x != x0) && drawn(a, 0)
        });
        release.push(t.elapsed());
        moved_drawn += n;
        idle(&mut h, 3);
        let t = Instant::now();
        undo(&mut h);
        let (_, n) = watched(&mut h, "the move undone", |a| {
            visual_x(a, &chart) == Some(x0) && drawn(a, 0)
        });
        undone.push(t.elapsed());
        undone_drawn += n;
        idle(&mut h, 3);
    }
    release.sort();
    undone.sort();
    r.frames("twenty visuals: frames of a drag", &drag, b);
    r.latency("twenty visuals: release to drawn", release[2], b.latency);
    r.count("twenty visuals: released, pages rendered", moved_drawn);
    r.latency("twenty visuals: undo to drawn", undone[2], b.latency);
    r.count("twenty visuals: undone, pages rendered", undone_drawn);

    // the table of every row, a notch of the wheel at a time
    let tab = page_tab(&h, "T").center();
    h.hover_at(tab);
    frame(&mut h);
    press(&mut h, tab, true);
    press(&mut h, tab, false);
    until(&mut h, "the table", |a| drawn(a, PAGES) && a.calls_pending() == 0);
    idle(&mut h, 5);
    let (_, _, over) = visual_at(h.state(), "tableEx");
    h.hover_at(over);
    frame(&mut h);
    let mut wheel = Frames::default();
    for _ in 0..200 {
        h.event(Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -120.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        wheel.0.push(frame(&mut h));
    }
    let t = Instant::now();
    until(&mut h, "the rows turned to", |a| {
        !a.scroll.is_empty()
            && a.calls_pending() == 0
            && !a.pages.as_ref().is_some_and(crate::pages::Pages::busy)
    });
    r.frames("table of every row: a notch, frames", &wheel, b);
    r.latency("table of every row: last notch to drawn", t.elapsed(), b.latency);
    r.memory("twenty visuals: memory at the end");
    r.save_and_compare("day-report");
}

/// The fields of a large model and the commands, searched letter by letter.
#[test]
fn the_searches_answer_as_one_types() {
    let b: &Budget = &GATE;
    let mut r = Report::default();
    let mut app = App::new("en-US", shell_of(|| big_model(TABLES)));
    app.tab = Tab::Report;
    app.open_path(Path::new("wide.pbip"));
    let mut h = window(app);
    until(&mut h, "the model", |a| a.loaded.is_some());
    idle(&mut h, 5);
    let typing = |h: &mut Harness<'_, App>, words: &str| {
        let mut f = Frames::default();
        for c in words.chars() {
            h.event(Event::Text(c.to_string()));
            f.0.extend((0..2).map(|_| frame(h)));
        }
        for _ in words.chars() {
            h.key_press(Key::Backspace);
            f.0.extend((0..2).map(|_| frame(h)));
        }
        f
    };
    h.get_by_label("Search the fields").click();
    idle(&mut h, 3);
    let mut fields = typing(&mut h, "amount");
    fields.0.extend(typing(&mut h, "t29").0);
    assert_eq!(h.state().panes.search, "");
    r.frames("search the fields: per frame", &fields, b);
    h.key_press(Key::Escape);
    idle(&mut h, 3);
    let t = Instant::now();
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::P);
    until(&mut h, "the commands", |a| a.palette.is_some());
    frame(&mut h);
    r.latency("search the commands: opened", t.elapsed(), b.latency);
    let mut commands = typing(&mut h, "new page");
    commands.0.extend(typing(&mut h, "export").0);
    assert_eq!(
        h.state().palette.as_ref().map(|p| p.query.as_str()),
        Some(""),
        "the letters went to the search"
    );
    r.frames("search the commands: per frame", &commands, b);
    r.save_and_compare("day-search");
}

/// Each built-in template, from the command to its first page drawn with its data.
#[test]
fn the_templates_open_promptly() {
    let b: &Budget = &GATE;
    let mut r = Report::default();
    let mut app = App::new("en-US", shell_of(|| big_model(1)));
    app.tab = Tab::Report;
    app.open_path(Path::new("empty.pbip"));
    let mut h = window(app);
    until(&mut h, "an empty report", |a| a.loaded.is_some());
    let (mut waits, mut rendered) = (Frames::default(), 0);
    for t in bicraft_templates::list(bicraft_templates::Lang::En) {
        h.hover_at(Pos2::new(1.0, 1.0));
        idle(&mut h, 3);
        let from = Instant::now();
        h.state_mut().run(
            Call {
                id: "template.new",
                params: json!({"id": t.id, "as_of": "2026-12-15"}),
            },
            Then::Nothing,
        );
        let (f, n) = watched(&mut h, &t.id, |a| {
            a.page_names().iter().map(|p| &p.1).eq(t.pages.iter()) && drawn(a, a.active_page())
        });
        r.latency(&format!("template {}: to drawn", t.id), from.elapsed(), b.latency);
        waits.0.extend(f.0);
        rendered += n;
    }
    r.frames("templates: frames while waiting", &waits, b);
    r.count("templates: pages rendered", rendered);
    r.memory("templates: memory at the end");
    r.save_and_compare("day-templates");
}

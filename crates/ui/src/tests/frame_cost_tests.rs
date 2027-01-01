//! What a frame of the window costs (docs/dev/checks.md, "Where the time of a frame goes"), on six
//! documents unlike each other: a page of sixty visuals, the Data view over a table of many rows,
//! the Model view of hundreds of tables, a measure of ten thousand lines in the formula bar, a
//! page and a model written in Arabic, and a report whose data keeps changing.
//!
//! Each runs with no window and no accessibility tree (what `egui_kittest` adds to a frame is not
//! the app's), as [`crate::offscreen`] does, the engine and the pages on their own threads. A
//! frame is timed in two parts: the pass (layout, text and our code) and the tessellation of what
//! it drew. Which part of the pass is text, egui's layout or ours, a sampling profiler says over
//! the same test (`BICRAFT_FRAME_SECS`, docs/dev/checks.md, "Where the time of a frame goes").
//!
//! - `BICRAFT_FRAME_DOCS=sixty,rtl` runs these documents only;
//! - `BICRAFT_FRAME_FULL=1` the sizes of docs/history/benchmarks-log.md (a million rows, five hundred tables, ten
//!   thousand lines) instead of the gate's;
//! - `BICRAFT_FRAME_FILE=PATH` times that file too, as the document `file`: the pointer over its page,
//!   then its pages turned, each from the click to the page drawn with its data (docs/history/benchmarks-log.md,
//!   "A report of a hundred pages");
//! - `BICRAFT_FRAME_SECS=S` repeats each document's activity for S seconds, for a profiler;
//! - `BICRAFT_FRAME_SHOTS=DIR` writes what each document looks like, drawn in software, as PNG:
//!   the same files before and after a change mean that no pixel moved.

use std::path::Path;
use std::time::{Duration, Instant};

use bicraft_engine::Session;
use bicraft_engine::watch::data_pending;
use egui::{
    Color32, Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, Vec2, ViewportId, pos2, vec2,
};
use serde_json::json;

use super::speed_ui_tests::{big_model, drawn, model, ms, page_visuals, shell_of};
use crate::App;
use crate::actions::Call;
use crate::app::{Tab, Then};
use crate::formula::Kind;
use crate::offscreen::Raster;

#[path = "gesture_speed.rs"]
mod gesture_speed_ui_tests;

/// The window, in points (one pixel a point).
const SIZE: Vec2 = vec2(1600.0, 960.0);
/// Rows of the reports.
const ROWS: usize = 20_000;

/// The size of a large document: the gate's, or docs/history/benchmarks-log.md's with `BICRAFT_FRAME_FULL`.
fn size(gate: usize, full: usize) -> usize {
    match bicraft_env::var("BICRAFT_FRAME_FULL") {
        Ok(_) => full,
        Err(_) => gate,
    }
}

/// Tables of the large model.
fn tables() -> usize {
    size(100, 500)
}

/// Lines of the long expression.
fn lines() -> usize {
    size(2_000, 10_000)
}

/// Frames timed for each activity.
const FRAMES: usize = 90;
/// Median pass and tessellation of any activity: a bound a loaded machine keeps, not a target.
const BOUND: Duration = Duration::from_millis(500);
/// The longest wait for a document to settle.
const WAIT: Duration = Duration::from_secs(180);

/// The app's frames with no window: input given event by event, sixty frames a second.
struct Window {
    app: App,
    ctx: egui::Context,
    raster: Raster,
    frames: u64,
    /// Added to the window's clock (a still picture waits for what fades).
    skip: f64,
    events: Vec<Event>,
    out: egui::FullOutput,
}

/// The two parts of one frame.
#[derive(Clone, Copy, Default)]
struct Cost {
    pass: Duration,
    tessellation: Duration,
}

impl Window {
    fn open(make: impl Fn() -> Session + Send + Sync + 'static) -> Window {
        let mut app = App::new("en-US", shell_of(make));
        app.tab = Tab::Report;
        app.open_path(Path::new("frames.pbip"));
        let mut w = Window::of(app);
        w.until("the page with its data", |a| drawn(a, a.active_page()));
        w
    }

    /// `app` before its first frame.
    fn of(app: App) -> Window {
        Window {
            app,
            ctx: egui::Context::default(),
            raster: Raster::default(),
            frames: 0,
            skip: 0.0,
            events: Vec::new(),
            out: egui::FullOutput::default(),
        }
    }

    fn frame(&mut self) -> Cost {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(self.frames as f64 / 60.0 + self.skip),
            predicted_dt: 1.0 / 60.0,
            focused: true,
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
            v.native_pixels_per_point = Some(1.0);
            v.inner_rect = Some(Rect::from_min_size(Pos2::ZERO, SIZE));
            v.focused = Some(true);
        }
        self.frames += 1;
        let app = &mut self.app;
        let t = Instant::now();
        let mut out = self.ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        let pass = t.elapsed();
        let shapes = out.shapes.clone();
        let t = Instant::now();
        std::hint::black_box(self.ctx.tessellate(shapes, out.pixels_per_point));
        let tessellation = t.elapsed();
        self.raster.apply(&mut out.textures_delta);
        self.out = out;
        Cost { pass, tessellation }
    }

    /// When the last frame asked for the next one (`None`: it did not).
    fn next_asked(&self) -> Option<Duration> {
        self.out
            .viewport_output
            .values()
            .map(|v| v.repaint_delay)
            .min()
            .filter(|d| *d < Duration::from_secs(3600))
    }

    /// The frames a window left alone draws in `secs` seconds of its clock, each when the one
    /// before asked for it.
    fn asked_alone(&mut self, secs: f64) -> usize {
        let (mut left, mut n) = (secs, 0);
        while let Some(wait) = self.next_asked().map(|d| d.as_secs_f64().max(1.0 / 60.0)) {
            left -= wait;
            if left < 0.0 {
                break;
            }
            self.skip += wait - 1.0 / 60.0;
            self.frame();
            n += 1;
        }
        n
    }

    /// The frames a window draws and no other: those the last one asked for, and those the page
    /// drawn on its thread wakes it up for, until neither comes for a while. A frame asked for at
    /// once comes a millisecond later.
    fn until_asleep(&mut self) {
        let mut last = Instant::now();
        while last.elapsed() < Duration::from_millis(400) {
            let asked = self.next_asked();
            if asked.is_none() && !self.ctx.has_requested_repaint() {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            self.skip += asked.unwrap_or_default().as_secs_f64().max(0.001) - 1.0 / 60.0;
            self.frame();
            last = Instant::now();
        }
    }

    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let t = Instant::now();
        while !done(&self.app) {
            assert!(t.elapsed() < WAIT, "never: {what} ({:?})", self.app.error);
            self.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Frames until every answer has come and the window asks for no other, or for 200 more (a
    /// caret blinks as long as its text has the keyboard).
    fn settle(&mut self) {
        let t = Instant::now();
        let (mut quiet, mut answered) = (0, 0);
        while quiet < 20 && answered < 200 {
            assert!(t.elapsed() < WAIT, "the answers never come");
            self.frame();
            let waiting = self.app.calls_pending() > 0
                || self.app.pages.as_ref().is_some_and(crate::pages::Pages::busy)
                || self.app.loaded.as_ref().is_none_or(|l| data_pending(&l.snap));
            answered = if waiting { 0 } else { answered + 1 };
            quiet = if waiting || self.next_asked().is_some() {
                0
            } else {
                quiet + 1
            };
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// A window left alone draws `most` frames at most in ten seconds.
    fn alone(&mut self, doc: &str, what: &str, most: usize) {
        let n = self.asked_alone(10.0);
        println!("{doc:<11} {what}: {n} frames in 10 s");
        assert!(n <= most, "{doc}, {what}: {n} frames in 10 s");
    }

    fn hover(&mut self, p: Pos2) {
        self.events.push(Event::PointerMoved(p));
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.events.push(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }

    fn wheel(&mut self, dy: f32) {
        self.events.push(Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, dy),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
    }

    /// The window as it looks now, drawn in software: the PNG `name` of `BICRAFT_FRAME_SHOTS`.
    fn shot(&mut self, name: &str) {
        let Ok(dir) = bicraft_env::var("BICRAFT_FRAME_SHOTS") else {
            return;
        };
        // (a caret that blinks would be there or not)
        self.ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        self.settle();
        let prims = self
            .ctx
            .tessellate(self.out.shapes.clone(), self.out.pixels_per_point);
        let bg = self.ctx.global_style().visuals.panel_fill;
        let img = self
            .raster
            .paint(&prims, 1.0, [SIZE.x as usize, SIZE.y as usize], bg)
            .unwrap();
        let rgba: Vec<u8> = img.pixels().iter().flat_map(Color32::to_array).collect();
        let size = tiny_skia::IntSize::from_wh(SIZE.x as u32, SIZE.y as u32).unwrap();
        let png = tiny_skia::Pixmap::from_vec(rgba, size)
            .unwrap()
            .encode_png()
            .unwrap();
        std::fs::write(Path::new(&dir).join(format!("{name}.png")), png).unwrap();
    }
}

/// A document: its name, how its window is prepared, and frame `k` of the work done in it.
struct Doc {
    name: &'static str,
    /// A text has the keyboard: its caret blinks.
    caret: bool,
    open: fn() -> Window,
    work: fn(&mut Window, usize),
    /// The end of the work (a button released).
    end: fn(&mut Window),
}

fn docs() -> Vec<Doc> {
    vec![
        Doc {
            name: "sixty",
            caret: false,
            open: || Window::open(|| page_of(60, model(ROWS, false))),
            // a visual dragged about the page
            work: |w, k| {
                let from = w.app.placed.unwrap().rect.min + vec2(60.0, 200.0);
                if k == 0 {
                    w.hover(from);
                    w.button(from, true);
                } else {
                    w.hover(from + vec2((k % 200) as f32, (k % 120) as f32));
                }
            },
            // (Escape: the visual goes back, the page stays as it was)
            end: |w| {
                key(w, egui::Key::Escape);
                let p = w.app.placed.unwrap().rect.min;
                w.button(p, false);
            },
        },
        Doc {
            name: "rows",
            caret: false,
            open: || {
                let rows = size(ROWS, 1_000_000);
                let mut w = Window::open(move || page_of(10, model(rows, true)));
                w.app.show_tab(Tab::Data);
                w.until("the first rows", |a| a.cmd.data.cell(0, 0).is_some());
                w
            },
            work: |w, k| {
                if k == 0 {
                    w.hover(pos2(600.0, 600.0));
                }
                w.wheel(if (k / 60).is_multiple_of(2) { -400.0 } else { 400.0 });
            },
            end: |_| {},
        },
        Doc {
            name: "tables",
            caret: false,
            open: || {
                let mut w = Window::open(|| page_of(1, big_model(tables())));
                w.app.show_tab(Tab::Model);
                w.until("the diagram (it draws the first 300 tables, and says so)", |a| {
                    a.model_view.diagram().is_some_and(|d| d.total_tables == tables())
                });
                w
            },
            // the diagram panned
            work: |w, k| {
                let from = w.app.model_view.canvas.max - vec2(30.0, 30.0);
                if k == 0 {
                    w.hover(from);
                    w.button(from, true);
                } else {
                    let back = (k % 120).min(120 - k % 120) as f32;
                    w.hover(from - vec2(3.0, 2.0) * back);
                }
            },
            end: |w| {
                let p = w.app.model_view.canvas.max - vec2(30.0, 30.0);
                w.button(p, false);
            },
        },
        Doc {
            name: "dax",
            caret: true,
            open: || {
                let mut w = Window::open(|| {
                    let mut s = page_of(10, model(1_000, false));
                    let dax: String = (0..lines())
                        .map(|i| format!("{} {i} // line {i}\n", if i == 0 { "" } else { "+" }))
                        .collect();
                    s.execute(
                        "measure.add",
                        &json!({"table": "Sales", "name": "Long", "expression": dax}),
                    )
                    .unwrap();
                    s
                });
                let ctx = w.ctx.clone();
                crate::formula::pick(&ctx, Kind::Measure, Some("Sales"), "Long", true);
                w.until("the whole expression", |a| {
                    a.formula.text.lines().count() >= lines()
                });
                w.app.formula.expanded = true;
                w.settle();
                w.app.formula.cursor_to = Some(12);
                w
            },
            // a character typed every sixth frame, about ten a second
            work: |w, k| {
                if k.is_multiple_of(6) {
                    w.events.push(Event::Text(["1", "+", " "][(k / 6) % 3].into()));
                }
            },
            end: |w| key(w, egui::Key::Escape),
        },
        Doc {
            name: "rtl",
            caret: false,
            open: || Window::open(arabic),
            // the pointer over the visuals, their tooltips following it
            work: over_the_page,
            end: |_| {},
        },
        Doc {
            name: "refreshing",
            caret: false,
            open: || Window::open(|| page_of(10, model(ROWS, false))),
            // new data as soon as the last is there, the pointer over the page
            work: |w, k| {
                if w.app.calls_pending() == 0 {
                    new_data(w, 1 + k % 7);
                }
                over_the_page(w, k);
                // at the window's own pace: a refresh takes several of its frames
                std::thread::sleep(Duration::from_millis(12));
            },
            end: |w| {
                w.settle();
                new_data(w, 8);
            },
        },
    ]
}

/// Every value of the page changes: `Total` times `by`.
fn new_data(w: &mut Window, by: usize) {
    let call = Call {
        id: "measure.set",
        params: json!({"table": "Sales", "name": "Total",
                       "expression": format!("SUM(Sales[Amount]) * {by}")}),
    };
    assert!(w.app.run(call, Then::Nothing));
}

fn key(w: &mut Window, key: egui::Key) {
    w.events.push(Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
}

/// The pointer walks over the page in a zigzag.
fn over_the_page(w: &mut Window, k: usize) {
    let r = w.app.placed.unwrap().rect;
    let at = |k: usize, n: usize| (k % n).min(n - k % n) as f32 / (n / 2) as f32;
    w.hover(r.min + vec2(r.width() * at(k, 180), r.height() * at(k, 74)));
}

/// `s` with an empty report given `n` visuals on its first page, side by side.
fn page_of(n: usize, s: Session) -> Session {
    visuals_on(s, 0, n)
}

/// `s` given `n` visuals on its page `page`, side by side.
fn visuals_on(mut s: Session, page: usize, n: usize) -> Session {
    let page = s.report.as_ref().unwrap().pages[page].name.clone();
    let has_data = s.execute("measure.get", &json!({"name": "Total"})).is_ok();
    let columns = (n as f64).sqrt().ceil() as i64;
    let rows = (n as i64 + columns - 1) / columns;
    let (w, h) = (1280 / columns, 720 / rows);
    for (k, (ty, _, fields)) in page_visuals().into_iter().cycle().take(n).enumerate() {
        let k = k as i64;
        let fields = if has_data { fields } else { json!([]) };
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": ty, "x": k % columns * w + 2, "y": k / columns * h + 2,
                    "width": w - 4, "height": h - 4, "fields": fields}),
        )
        .unwrap_or_else(|e| panic!("{ty}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A model and a page written in Arabic, the page read from right to left: long texts, a table and
/// charts by product, and a model of enough tables and columns to fill the Data pane.
fn arabic() -> Session {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    };
    run(&mut s, "model.new", json!({"name": "مبيعات"}));
    let m = "let n = List.Numbers(1, 2000) in Table.FromColumns({List.Transform(n, each \"منتج رقم \" & \
             Text.From(Number.Mod(_, 60))), List.Transform(n, each _)}, {\"المنتج\", \"المبلغ\"})";
    for i in 0..12 {
        let t = format!("جدول المبيعات {i}");
        run(
            &mut s,
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": m}}),
        );
        for (name, ty) in [("المنتج", "string"), ("المبلغ", "int64")] {
            run(
                &mut s,
                "column.add",
                json!({"table": t, "name": name, "data_type": ty}),
            );
        }
        run(
            &mut s,
            "measure.add",
            json!({"table": t, "name": format!("إجمالي المبيعات {i}"),
                   "expression": format!("SUM('{t}'[المبلغ])")}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": page, "display_name": "نظرة عامة على المبيعات"}),
    );
    let line = "تعرض هذه الصفحة إجمالي المبيعات لكل منتج، مع 25 % من الهدف في عام 2026 (BIcraft).";
    let text = [line; 5].join("\n");
    for i in 0..4 {
        run(
            &mut s,
            "textbox.add",
            json!({"page": page, "x": 10 + i * 316, "y": 10, "width": 306, "height": 230,
                   "text": text}),
        );
    }
    let field = |f: &str| format!("'جدول المبيعات 0'[{f}]");
    for (ty, x, roles) in [
        ("tableEx", 10, ["Values", "Values"]),
        ("clusteredColumnChart", 430, ["Category", "Y"]),
        ("clusteredBarChart", 850, ["Category", "Y"]),
    ] {
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": 250, "width": 410, "height": 460,
                   "fields": [{"role": roles[0], "field": field("المنتج")},
                              {"role": roles[1], "field": "[إجمالي المبيعات 0]"}]}),
        );
    }
    run(
        &mut s,
        "page.set_direction",
        json!({"page": page, "direction": "rtl"}),
    );
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v.get(v.len() / 2).copied().unwrap_or_default()
}

/// The frames of `n` steps of an activity: their medians, the slowest pass, printed.
fn timed(doc: &str, what: &str, n: usize, mut step: impl FnMut(usize) -> Cost) {
    let costs: Vec<Cost> = (0..n).map(&mut step).collect();
    let pass = median(costs.iter().map(|c| c.pass).collect());
    let tess = median(costs.iter().map(|c| c.tessellation).collect());
    let mean = costs.iter().map(|c| c.pass + c.tessellation).sum::<Duration>() / n.max(1) as u32;
    let worst = costs.iter().map(|c| c.pass).max().unwrap_or_default();
    println!(
        "{doc:<11} {what:<6} pass {:>7.3} ms  tessellation {:>7.3} ms  mean frame {:>7.3} ms  slowest pass {:>7.2} ms",
        ms(pass),
        ms(tess),
        ms(mean),
        ms(worst)
    );
    assert!(
        pass + tess < BOUND,
        "{doc}, {what}: a median frame of {:?}",
        pass + tess
    );
}

/// Every document: a settled window asks for no frame and stays so, whatever it shows; the frames
/// drawn all the same (another window passing over it), those under a moving pointer and those of
/// the document's own work stay under a wide bound.
/// The file `BICRAFT_FRAME_FILE` names, when it does (docs/history/benchmarks-log.md, "A report of a hundred pages").
#[test]
fn frames_of_a_file() {
    let Ok(file) = bicraft_env::var("BICRAFT_FRAME_FILE") else {
        println!("BICRAFT_FRAME_FILE is not set: nothing to time");
        return;
    };
    let t = Instant::now();
    let mut w = Window::open(move || {
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": file})).unwrap();
        s
    });
    println!("file: its first page drawn after {:.0} ms", ms(t.elapsed()));
    w.settle();
    timed("file", "still", FRAMES, |_| w.frame());
    timed("file", "moving", FRAMES, |k| {
        over_the_page(&mut w, k);
        w.frame()
    });
    let pages = w.app.page_names();
    let turns = (1..=10).map(|k| {
        let n = k * 7 % pages.len();
        let page = pages[n].0.clone();
        let t = Instant::now();
        w.app.interact(json!({"action": "page", "page": page}));
        w.until("the page turned", |a| a.active_page() == n && drawn(a, n));
        t.elapsed()
    });
    println!("file: a page turned in {:.0} ms", ms(median(turns.collect())));
    timed("file", "still, after", FRAMES, |_| w.frame());
}

#[test]
fn frames_of_six_unlike_documents() {
    let only = bicraft_env::var("BICRAFT_FRAME_DOCS").unwrap_or_default();
    let secs: f64 = bicraft_env::var("BICRAFT_FRAME_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    for d in docs() {
        if !only.is_empty() && !only.split(',').any(|n| n == d.name) {
            continue;
        }
        let mut w = (d.open)();
        w.settle();
        // a caret blinks twice a second; nothing else moves
        let blinks = if d.caret { 40 } else { 0 };
        w.alone(d.name, "idle", blinks);
        w.shot(&format!("{}-1-still", d.name));
        if secs > 0.0 {
            println!("{}: working", d.name);
            let t = Instant::now();
            let mut k = 0;
            while t.elapsed().as_secs_f64() < secs {
                (d.work)(&mut w, k);
                w.frame();
                k += 1;
            }
            println!("{}: {k} frames", d.name);
            continue;
        }
        timed(d.name, "still", FRAMES, |_| w.frame());
        // the pointer over the whole window, chrome and panes too
        timed(d.name, "moving", FRAMES, |k| {
            let x = SIZE.x * k as f32 / FRAMES as f32;
            w.hover(pos2(x, (k * 37 % SIZE.y as usize) as f32));
            w.frame()
        });
        w.events.push(Event::PointerGone);
        w.settle();
        w.shot(&format!("{}-2-after-moving", d.name));
        timed(d.name, "work", FRAMES, |k| {
            (d.work)(&mut w, k);
            w.frame()
        });
        w.settle();
        // (the status bar's words on the last change go once, a few seconds later)
        w.alone(d.name, "idle, in the middle of its work", blinks.max(5));
        // the page of fresh data differs with the machine's pace: only its last state is drawn
        if d.name != "refreshing" {
            w.shot(&format!("{}-3-working", d.name));
        }
        (d.end)(&mut w);
        w.shot(&format!("{}-4-worked", d.name));
    }
}

/// Whatever the rows of the page's visuals hold, a frame costs the same: nothing copies the page or
/// the selected visual to read a few of its properties. (A million values more in the snapshot's
/// data, which nothing reads; copied once a frame they cost many times the whole frame.)
#[test]
fn a_frame_does_not_grow_with_the_data_of_the_page() {
    let mut w = Window::open(|| page_of(10, model(1_000, false)));
    let page = w.app.page_names()[0].0.clone();
    let name = |a: &App| {
        let v = &a.loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][4];
        v["name"].as_str().unwrap().to_string()
    };
    let visual = name(&w.app);
    crate::canvas::select(&mut w.app, &page, &[visual]);
    w.settle();
    let over = w.app.placed.unwrap().rect.center();
    let cost = |w: &mut Window| {
        let passes = (0..15).map(|k| {
            w.hover(over + vec2(k as f32, 0.0));
            w.frame().pass
        });
        median(passes.collect())
    };
    let before = cost(&mut w);
    let l = w.app.loaded.as_mut().unwrap();
    let mut snap = serde_json::Value::clone(&l.snap);
    snap["report"]["pages"][0]["visuals"][4]["data"]["unread"] =
        serde_json::Value::Array((0..1_000_000).map(|i| json!(i.to_string())).collect());
    l.snap = std::sync::Arc::new(snap);
    let after = cost(&mut w);
    println!(
        "a frame: {:.2} ms, with a million values more: {:.2} ms",
        ms(before),
        ms(after)
    );
    assert!(after < before * 3, "{before:?}, then {after:?} with more data");
}

/// A visual held still in the middle of a move or of a resize asks for no frame; the gesture goes on
/// from there, and what a resize draws has caught up with its outline.
#[test]
fn a_visual_held_still_draws_nothing() {
    let mut w = Window::open(|| page_of(4, model(1_000, false)));
    w.settle();
    let pl = w.app.placed.unwrap();
    // the first visual, then its bottom right handle once it is selected
    let inside = pl.rect.min + vec2(200.0, 100.0);
    let corner = pl.rect.min + vec2(638.0, 358.0) * pl.zoom;
    w.hover(inside);
    w.button(inside, true);
    w.button(inside, false);
    w.settle();
    for (from, resize) in [(corner, true), (inside, false)] {
        w.hover(from);
        w.frame();
        w.button(from, true);
        w.frame();
        let mut places = Vec::new();
        for k in 1..=3 {
            // (each move comes sooner after the drawing of the one before than a resize draws again)
            let by = vec2(k as f32 * 9.0, k as f32 * 5.0);
            w.hover(if resize { from - by } else { from + by });
            w.frame();
            w.until_asleep();
            let g = w.app.canvas.gesture.as_ref().expect("the gesture goes on");
            let now = g.now[0].1;
            places.push(now);
            assert!(crate::canvas::status(&w.app).is_some());
            if resize {
                let drawn = crate::canvas::live_rects(&w.app).expect("drawn as it is resized")[0].1;
                assert!(
                    (drawn.max - now.max).length() < 1.5,
                    "{drawn:?} drawn, {now:?} outlined"
                );
            }
            w.alone(if resize { "a resize" } else { "a move" }, "held still", 0);
        }
        assert_ne!(places[0], places[1], "the visual follows the pointer");
        key(&mut w, egui::Key::Escape);
        w.button(from, false);
        w.settle();
    }
}

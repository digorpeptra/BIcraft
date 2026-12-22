//! UI speed over large visuals (docs/ui-perf.md), run by [`super::speed_ui_tests`] on a report of
//! its own over the same data (one value of `Item` per row), so the other scenarios' report stays
//! as it was:
//!
//! - scrolling a table, a matrix, a column chart and a list slicer far past the snapshot's rows,
//!   by dragging the thumb, by the wheel and by the End key, from the input to the rows drawn,
//!   with the frames while waiting;
//! - drawing a line over a continuous axis of every row;
//! - sorting the large table by a text column;
//! - a page of 20 visuals, and its export to PDF.

use std::path::Path;
use std::time::Instant;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::{Event, Key, Modifiers, Pos2, Vec2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::page_tab;
use super::speed_ui_tests::{
    Budget, Frames, Report, drawn, frame, idle, model, page_visuals, press, shell_of, until, window,
};
use crate::App;
use crate::actions::Call;
use crate::app::{Tab, Then};

/// Rows a scroll goes past: beyond the snapshot's 1,000, so windows are read from the engine.
const FAR: usize = 2000;

/// The pages, each with one large visual but the last: (display name, visual type, fields).
fn large_pages() -> Vec<(&'static str, &'static str, Value)> {
    let bound = |pairs: &[(&str, &str)]| {
        Value::Array(
            pairs
                .iter()
                .map(|(role, field)| json!({"role": role, "field": field}))
                .collect(),
        )
    };
    vec![
        (
            "S1",
            "tableEx",
            bound(&[
                ("Values", "Sales[Id]"),
                ("Values", "Sales[Product]"),
                ("Values", "[Total]"),
            ]),
        ),
        (
            "S2",
            "pivotTable",
            bound(&[("Rows", "Sales[Item]"), ("Values", "[Total]")]),
        ),
        (
            "S3",
            "clusteredColumnChart",
            bound(&[("Category", "Sales[Item]"), ("Y", "[Total]")]),
        ),
        ("S4", "listSlicer", bound(&[("Values", "Sales[Item]")])),
        (
            "S5",
            "lineChart",
            bound(&[("Category", "Sales[Id]"), ("Y", "[Total]")]),
        ),
    ]
}

/// The report: a page per [`large_pages`] visual (named after its page, `S1`…), then `S6` with
/// 20 visuals, two of each of [`page_visuals`].
fn session(rows: usize) -> Session {
    let mut s = model(rows, true);
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute("page.rename", &json!({"page": first, "display_name": "S1"}))
        .unwrap();
    let add = |s: &mut Session, page: &str, ty: &str, r: [i64; 4], fields: &Value| {
        let made = s
            .execute(
                "visual.add",
                &json!({"page": page, "visual_type": ty, "x": r[0], "y": r[1], "width": r[2],
                        "height": r[3], "fields": fields}),
            )
            .unwrap_or_else(|e| panic!("{ty}: {e}"));
        made["visual"].as_str().unwrap().to_string()
    };
    for (i, (name, ty, fields)) in large_pages().into_iter().enumerate() {
        if i > 0 {
            s.execute("page.add", &json!({"display_name": name})).unwrap();
        }
        let page = s.report.as_ref().unwrap().pages[i].name.clone();
        let made = add(&mut s, &page, ty, [40, 40, 800, 600], &fields);
        let v = s.report.as_mut().unwrap().pages[i]
            .visuals
            .iter_mut()
            .find(|v| v.name == made)
            .unwrap();
        v.name = name.into();
    }
    s.execute("page.add", &json!({"display_name": "S6"})).unwrap();
    let page = s.report.as_ref().unwrap().pages.last().unwrap().name.clone();
    let visuals: Vec<_> = page_visuals().into_iter().cycle().take(20).collect();
    for (k, (ty, _, fields)) in visuals.into_iter().enumerate() {
        let (col, row) = ((k % 5) as i64, (k / 5) as i64);
        add(
            &mut s,
            &page,
            ty,
            [10 + col * 254, 8 + row * 177, 244, 168],
            &fields,
        );
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The `scroll_view` region of `visual` on the page image shown, and where its bar is (report
/// pixels).
fn scroll_view(a: &App, visual: &str) -> Option<(Value, egui::Rect)> {
    let (_, Ok(img)) = a.shown.as_ref()? else {
        return None;
    };
    img.hits.iter().find_map(|x| match &x.action {
        HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == visual => {
            let (x0, y0, w, h) = x.shape.bounds();
            Some((
                m.clone(),
                egui::Rect::from_min_size(Pos2::new(x0, y0), vec2(w, h)),
            ))
        }
        _ => None,
    })
}

fn number(m: &Value, k: &str) -> usize {
    m[k].as_u64().unwrap_or(0) as usize
}

/// The items of `visual` drawn on the page image shown (their selection or slicer regions).
fn items(a: &App, visual: &str) -> Vec<Value> {
    let Some((_, Ok(img))) = a.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == visual)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => Some(action["point"].clone()),
            HitAction::Send { action, .. } if action["action"] == "slicer_toggle" => {
                Some(action["value"].clone())
            }
            _ => None,
        })
        .collect()
}

/// Whether the image shows the scroll position the app holds, its items on screen.
fn caught_up(a: &App, visual: &str) -> bool {
    scroll_view(a, visual)
        .is_some_and(|(m, _)| number(&m, "first") == a.scroll.get(visual).copied().unwrap_or(0))
        && a.calls_pending() == 0
        && !items(a, visual).is_empty()
}

/// Whether the rows of `visual` past `least` are drawn: the image shows the scroll position the
/// app holds, the window of rows that covers it has been read, and items are on screen.
fn rows_drawn(a: &App, visual: &str, least: usize) -> bool {
    let Some((m, _)) = scroll_view(a, visual) else {
        return false;
    };
    let first = number(&m, "first");
    first >= least
        && a.scroll.get(visual).copied().unwrap_or(0) == first
        && a.calls_pending() == 0
        && a.rows.window_of(visual).is_some_and(|w| w <= first)
        && !items(a, visual).is_empty()
}

/// The screen point of report point `p`.
fn screen(a: &App, p: Pos2) -> Pos2 {
    let pl = a.placed.unwrap();
    pl.rect.min + p.to_vec2() * pl.zoom
}

/// Waits until what is left of a wheel turn is applied and the image shows the app's position.
fn settle(h: &mut Harness<'_, App>, visual: &str) {
    idle(h, 30);
    until(h, "the scroll position drawn", |a| {
        a.calls_pending() == 0
            && scroll_view(a, visual)
                .is_some_and(|(m, _)| number(&m, "first") == a.scroll.get(visual).copied().unwrap_or(0))
    });
}

/// Scrolls `visual` (on page `what` names, its scroll bar's accessible name holding `bar`) far
/// past the snapshot's rows by the thumb, the wheel and the End key.
fn scroll(h: &mut Harness<'_, App>, r: &mut Report, b: &Budget, what: &str, visual: &str, bar: &str) {
    // a matrix counts its body rows once their first window is read
    until(h, &format!("{what}: its scroll bar"), |a| {
        a.calls_pending() == 0 && scroll_view(a, visual).is_some_and(|(m, _)| number(&m, "count") > FAR)
    });
    idle(h, 3);
    let mut waiting = Frames::default();

    // the thumb dragged to six tenths of the track, in one move: a single window is read (drags in
    // several moves are tested in `scroll_moves_ui_tests.rs`)
    let (m, rect) = scroll_view(h.state(), visual).unwrap();
    let across = rect.width() > rect.height();
    let at = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    let along = at("thumb_at") + at("thumb_len") / 2.0;
    let (from, to) = if across {
        (
            Pos2::new(rect.min.x + along, rect.center().y),
            Pos2::new(rect.min.x + rect.width() * 0.6, rect.center().y),
        )
    } else {
        (
            Pos2::new(rect.center().x, rect.min.y + along),
            Pos2::new(rect.center().x, rect.min.y + rect.height() * 0.6),
        )
    };
    let (from, to) = (screen(h.state(), from), screen(h.state(), to));
    h.hover_at(from);
    frame(h);
    press(h, from, true);
    frame(h);
    let t = Instant::now();
    h.event(Event::PointerMoved(to));
    waiting.0.push(frame(h));
    press(h, to, false);
    let (_, f) = until(h, &format!("{what}: rows after the drag"), |a| {
        rows_drawn(a, visual, FAR)
    });
    r.latency(&format!("{what}: thumb drag to drawn"), t.elapsed(), b.latency);
    waiting.0.extend(f.0);

    // a turn of the wheel over the visual from there, of 500 rows or categories: the rows of
    // another window
    settle(h, visual);
    let (m, rect) = scroll_view(h.state(), visual).unwrap();
    let at = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
    let area =
        rect.min + vec2(at("area_x"), at("area_y")) + Vec2::new(at("area_w") / 3.0, at("area_h") / 2.0);
    let delta = 500.0 * at("step").max(1.0) * h.state().placed.unwrap().zoom;
    let was = number(&m, "first");
    let over = screen(h.state(), area);
    h.hover_at(over);
    frame(h);
    let t = Instant::now();
    h.event(Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -delta),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    waiting.0.push(frame(h));
    // egui spreads a turn over several frames
    while h.ctx.input(|i| i.smooth_scroll_delta() != Vec2::ZERO) {
        waiting.0.push(frame(h));
    }
    let (_, f) = until(h, &format!("{what}: rows after the wheel"), |a| {
        caught_up(a, visual) && a.scroll.get(visual).is_some_and(|first| *first > was)
    });
    r.latency(&format!("{what}: wheel to drawn"), t.elapsed(), b.latency);
    waiting.0.extend(f.0);

    // End on the focused scroll bar
    settle(h, visual);
    // the bar, not the tooltip of the same words under the pointer
    h.query_all_by_label_contains(bar)
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::ScrollBar)
        .unwrap_or_else(|| panic!("{what}: no scroll bar {bar}"))
        .focus();
    idle(h, 2);
    let t = Instant::now();
    h.key_press(Key::End);
    let (_, f) = until(h, &format!("{what}: the last rows"), |a| {
        rows_drawn(a, visual, FAR)
            && scroll_view(a, visual)
                .is_some_and(|(m, _)| number(&m, "first") + number(&m, "shown") >= number(&m, "count"))
    });
    r.latency(&format!("{what}: End key to drawn"), t.elapsed(), b.latency);
    waiting.0.extend(f.0);
    r.frames(&format!("{what}: frames while waiting"), &waiting, b);
    idle(h, 3);
}

/// Clicks page tab `label`, the `index`th page.
fn show_page(h: &mut Harness<'_, App>, label: &str, index: usize) -> (Instant, Frames) {
    let tab = page_tab(h, label).center();
    h.hover_at(tab);
    frame(h);
    let t = Instant::now();
    press(h, tab, true);
    press(h, tab, false);
    let (_, f) = until(h, label, |a| drawn(a, index));
    (t, f)
}

/// Runs the scenarios over `rows` rows, adding their measures to `r`.
pub(super) fn run(rows: usize, b: &Budget, r: &mut Report) {
    let mut app = App::new("en-US", shell_of(move || session(rows)));
    app.tab = Tab::Report;
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("large.pbip"));
    let mut h = window(app);
    until(&mut h, "the large report's first page", |a| drawn(a, 0));
    idle(&mut h, 3);

    // --- scrolling far past the snapshot's rows
    scroll(&mut h, r, b, "scroll table", "S1", "Scroll the rows");

    // --- sorting the large table by a text column
    // back to the first rows, where the sorted ones are looked for
    h.state_mut().scroll.remove("S1");
    h.ctx.request_repaint();
    until(&mut h, "the first rows again", |a| {
        scroll_view(a, "S1").is_some_and(|(m, _)| number(&m, "first") == 0)
    });
    idle(&mut h, 3);
    let page = h.state().page_names()[0].0.clone();
    let t = Instant::now();
    h.state_mut().run(
        Call {
            id: "visual.set_sort",
            params: json!({"page": page, "visual": "S1", "field": "Sales[Product]", "direction": "asc"}),
        },
        Then::Nothing,
    );
    // the first row's product is the first in text order (500 products, "Product 0")
    let (_, f) = until(&mut h, "the table sorted by product", |a| {
        a.calls_pending() == 0
            && drawn(a, 0)
            && items(a, "S1")
                .first()
                .is_some_and(|p| p.to_string().contains("\"Product 0\""))
    });
    r.latency("sort table by text: to drawn", t.elapsed(), b.latency);
    r.frames("sort table by text: frames", &f, b);
    idle(&mut h, 3);

    for (label, index, what, bar) in [
        ("S2", 1, "scroll matrix", "Scroll the rows"),
        ("S3", 2, "scroll column chart", "Scroll the categories"),
        ("S4", 3, "scroll list slicer", ": items"),
    ] {
        show_page(&mut h, label, index);
        idle(&mut h, 3);
        scroll(&mut h, r, b, what, label, bar);
    }

    // --- a line over a continuous axis of every row
    let tab = page_tab(&h, "S5").center();
    h.hover_at(tab);
    frame(&mut h);
    let t = Instant::now();
    press(&mut h, tab, true);
    press(&mut h, tab, false);
    // past the snapshot's 1,000 points: the whole range, reduced for drawing
    let (_, f) = until(&mut h, "the line over every row", |a| {
        drawn(a, 4) && a.calls_pending() == 0 && items(a, "S5").len() > 1000
    });
    r.latency("line over every row: click to drawn", t.elapsed(), b.latency);
    r.frames("line over every row: frames", &f, b);
    idle(&mut h, 3);

    // --- a page of 20 visuals, and its export
    let (t, f) = show_page(&mut h, "S6", 5);
    r.latency("page of 20 visuals: click to drawn", t.elapsed(), b.latency);
    r.frames("page of 20 visuals: frames", &f, b);
    idle(&mut h, 3);
    let out = std::env::temp_dir().join(format!("bicraft-ui-speed-{}-{rows}.pdf", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let page = h.state().page_names()[5].0.clone();
    let call = crate::actions::report_export_pdf(&out.to_string_lossy(), json!([page]), false, false, false);
    let t = Instant::now();
    h.state_mut().run(call, Then::Nothing);
    let (_, f) = until(&mut h, "the PDF written", |a| a.calls_pending() == 0);
    r.latency("page of 20 visuals: export to PDF", t.elapsed(), b.latency);
    r.frames("page of 20 visuals: export frames", &f, b);
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&out);
    assert!(size > 1000, "no PDF written ({:?})", h.state().error);
}

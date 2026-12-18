//! A table's rows past the snapshot's (#35, egui_kittest over an engine session): the scroll bar
//! spans the whole result, the End key brings the last row, read from the engine
//! (`visual.rows`) a window at a time, and the app holds at most one window of rows per table
//! however far the reader scrolls.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;
use crate::visual_rows::WINDOW;

/// Big(N) of `n` rows, 0 to `n - 1`; on the page a table `rows` of N, 400 × 250 px.
fn session(n: usize) -> Session {
    let mut s = Session::new();
    let big = format!(r#"Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}})"#);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Rows"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Big", "name": "N", "data_type": "int64"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    let r = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 40, "y": 60, "width": 400, "height": 250,
               "fields": [{"role": "Values", "field": "Big[N]"}]}),
    );
    let made = r["visual"].as_str().unwrap_or_default().to_string();
    if let Some(v) = s
        .report
        .as_mut()
        .and_then(|r| r.pages.first_mut())
        .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
    {
        v.name = "rows".into();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(n: usize) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, move || session(n))).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("rows.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    steps(&mut h, 2);
    h
}

/// Steps until no command waits and the page drawn is the latest.
fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..80 {
        h.step();
        if h.state().calls_pending() == 0 {
            h.step();
            if h.state().calls_pending() == 0 {
                break;
            }
        }
    }
    h.step();
}

/// The table's `scroll_view` region.
fn view(h: &Harness<'_, App>) -> Value {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Value::Null;
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == "rows" => Some(m.clone()),
            _ => None,
        })
        .unwrap_or(Value::Null)
}

/// The N of the table's rows drawn (their selection regions).
fn drawn(h: &Harness<'_, App>) -> Vec<i64> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == "rows")
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => action["point"]
                .as_array()?
                .iter()
                .find_map(|p| p["v"].as_f64().map(|v| v as i64)),
            _ => None,
        })
        .collect()
}

/// The `visual.rows` requests sent.
fn windows_read(h: &Harness<'_, App>) -> usize {
    h.state()
        .sent
        .iter()
        .filter(|c| c.id == crate::visual_rows::COMMAND)
        .count()
}

/// Focuses the table's scroll bar and presses `key`.
fn press(h: &mut Harness<'_, App>, key: Key) {
    let label = h
        .query_all_by_label_contains("Scroll the rows")
        .next()
        .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
        .unwrap_or_else(|| panic!("no scroll bar"));
    h.get_by_label(&label).focus();
    h.step();
    h.step();
    h.key_press(key);
    settle(h);
}

#[test]
fn a_table_of_5000_rows_scrolls_to_its_last_row() {
    let mut h = app(5000);
    // the scroll bar spans every row, though the snapshot gives the first 1,000
    let v = view(&h);
    assert_eq!(v["count"], 5000, "{v}");
    let label = h
        .query_all_by_label_contains("Scroll the rows")
        .next()
        .and_then(|n| n.accesskit_node().label().map(|l| l.to_string()))
        .unwrap_or_default();
    assert!(label.ends_with("/ 5000"), "{label}");
    assert!(drawn(&h).contains(&0), "{:?}", drawn(&h));
    assert_eq!(windows_read(&h), 0);
    // End: the last rows, read from the engine
    press(&mut h, Key::End);
    let v = view(&h);
    let shown = v["shown"].as_u64().unwrap_or(0);
    assert_eq!(v["first"].as_u64(), Some(5000 - shown), "{v}");
    let d = drawn(&h);
    assert!(d.contains(&4999), "{d:?}");
    assert!(!d.contains(&0), "{d:?}");
    assert_eq!(windows_read(&h), 1);
    assert!(h.state().rows.held_rows() <= WINDOW);
    // Home: the snapshot's rows again, the window dropped
    press(&mut h, Key::Home);
    assert!(drawn(&h).contains(&0), "{:?}", drawn(&h));
    assert_eq!(h.state().rows.held_rows(), 0);
}

#[test]
fn the_app_holds_one_window_of_rows_however_far_the_reader_scrolls() {
    let mut h = app(5000);
    let shown = view(&h)["shown"].as_u64().unwrap_or(1) as usize;
    let mut most = 0;
    // every row, a few hundred at a time, to the end
    let mut first = 0;
    while first < 5000 - shown {
        first = (first + 700).min(5000 - shown);
        h.state_mut().scroll.insert("rows".into(), first);
        settle(&mut h);
        let d = drawn(&h);
        assert!(d.contains(&(first as i64)), "{first}: {d:?}");
        most = most.max(h.state().rows.held_rows());
    }
    assert!(most > 0 && most <= WINDOW, "{most}");
}

#[test]
fn the_end_of_100000_rows_reads_one_window_not_the_table() {
    let mut h = app(100_000);
    assert_eq!(view(&h)["count"], 100_000, "{}", view(&h));
    press(&mut h, Key::End);
    let d = drawn(&h);
    assert!(d.contains(&99_999), "{d:?}");
    assert!(h.state().rows.held_rows() <= WINDOW);
    assert_eq!(windows_read(&h), 1);
}

//! A table's rows past the snapshot's (#35, egui_kittest over an engine session): the scroll bar
//! spans the whole result, the End key brings the last row, read from the engine
//! (`visual.rows`) a window at a time, and the app holds at most one window of rows per table
//! however far the reader scrolls.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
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

/// G246: a visual scrolled to rows still being read says so after half a second, keeps saying it
/// through the moves made meanwhile, and stops once they are drawn; the first rows never do.
#[test]
fn a_visual_waiting_for_its_rows_says_so_without_blinking() {
    let words = "Reading the data…";
    let mut h = app(5000);
    let says = |h: &Harness<'_, App>| h.query_by_label(words).is_some();
    let now = |h: &Harness<'_, App>| h.ctx.input(|i| i.time);
    h.state_mut().rows.stalled = true;
    h.state_mut().scroll.insert("rows".into(), 3000);
    h.step();
    let t = now(&h);
    let mut said = false;
    for k in 0..40 {
        // the reader goes on scrolling
        h.state_mut().scroll.insert("rows".into(), 3000 + 40 * k);
        h.step();
        let waited = now(&h) - t;
        if waited < 0.4 {
            assert!(!says(&h), "said after {waited} s");
        }
        assert!(!said || says(&h), "the words went after {waited} s");
        said |= says(&h);
    }
    assert!(said, "nothing said after {} s", now(&h) - t);
    // the rows come
    h.state_mut().rows = crate::visual_rows::Rows::default();
    settle(&mut h);
    steps(&mut h, 80);
    assert!(!says(&h));
    assert!(drawn(&h).contains(&4560), "{:?}", drawn(&h));
}

/// Steps until no command waits and the page drawn is the latest.
pub(super) fn settle(h: &mut Harness<'_, App>) {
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

/// A table scrolled and a cell selected while it shows the values of an earlier session: when the same values come from
/// this one, the rows stay, are not read again, and the cell is still selected. Other values are read.
#[test]
fn a_table_scrolled_stays_where_it_is_when_the_same_values_come() {
    let mut h = app(5000);
    let given = |h: &mut Harness<'_, App>, change: &dyn Fn(&mut Value)| {
        let app = h.state_mut();
        let l = app.loaded.take().unwrap();
        let mut snap = Value::clone(&l.snap);
        change(&mut snap["report"]["pages"][0]["visuals"][0]["data"]);
        app.loaded = Some(crate::source::Loaded {
            snap: std::sync::Arc::new(snap),
            seq: l.seq + 1,
            ..l
        });
        settle(h);
    };
    h.state_mut().scroll.insert("rows".into(), 3000);
    settle(&mut h);
    click_cell(&mut h, 3001, Modifiers::NONE);
    let (rows, read) = (drawn(&h), windows_read(&h));
    assert!(rows.contains(&3000) && read > 0);

    // (the click brought a snapshot: marked, then as this session gives it)
    for earlier in [true, false] {
        given(&mut h, &|d| {
            let d = d.as_object_mut().unwrap();
            match earlier {
                true => d.insert("kept".into(), json!(true)),
                false => d.shift_remove("kept"),
            };
        });
        assert_eq!(drawn(&h), rows);
        assert_eq!(windows_read(&h), read, "the same rows are not read again");
        assert_eq!(h.state().cells.as_ref().map(|s| s.cells.len()), Some(1));
    }

    given(&mut h, &|d| d["rows"][0][0] = json!(-1));
    assert!(windows_read(&h) > read);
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

/// Big(N, R) of `n` rows, N 0 to `n - 1` and R = N div 99; on the page the visuals `visuals`
/// (name, type, fields), 400 × 250 px side by side, each expanded (a matrix's every level).
pub(super) fn session_of(n: usize, visuals: &[(&str, &str, Value)]) -> Session {
    let mut s = Session::new();
    let big = format!(
        r#"Table.AddColumn(Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}), "R", each Number.IntegerDivide([N], 99))"#
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Rows"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
    );
    for c in ["N", "R"] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Big", "name": c, "data_type": "int64"}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    for (k, (name, ty, fields)) in visuals.iter().enumerate() {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 20 + 420 * k, "y": 60, "width": 400, "height": 250,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if *ty == "pivotTable" {
            run(
                &mut s,
                "visual.expand",
                json!({"page": page, "visual": made, "all": true}),
            );
        }
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = (*name).into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app_of(n: usize, visuals: &'static [(&'static str, &'static str, &'static str)]) -> Harness<'static, App> {
    app_with(move || {
        let v: Vec<(&str, &str, Value)> = visuals
            .iter()
            .map(|(name, ty, fields)| (*name, *ty, serde_json::from_str(fields).unwrap_or(Value::Null)))
            .collect();
        session_of(n, &v)
    })
}

/// The app over the session `make` gives, its page drawn and its commands answered.
pub(super) fn app_with(make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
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
    settle(&mut h);
    h
}

const MATRIX: &[(&str, &str, &str)] = &[(
    "m",
    "pivotTable",
    r#"[{"role": "Rows", "field": "Big[R]"}, {"role": "Rows", "field": "Big[N]"}, {"role": "Values", "field": "Sum(Big[N])"}]"#,
)];
const CARD: &[(&str, &str, &str)] = &[(
    "k",
    "multiRowCard",
    r#"[{"role": "Values", "field": "Big[N]"}, {"role": "Values", "field": "Sum(Big[R])"}]"#,
)];
const SLICER: &[(&str, &str, &str)] = &[("s", "listSlicer", r#"[{"role": "Values", "field": "Big[N]"}]"#)];

/// Visual `name`'s `scroll_view` region (down).
fn view_of(h: &Harness<'_, App>, name: &str) -> Value {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Value::Null;
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == name && m["across"] == false => {
                Some(m.clone())
            }
            _ => None,
        })
        .unwrap_or(Value::Null)
}

/// The N of visual `name`'s items drawn: a matrix's leaves and a card's (their selection
/// regions), a slicer's (its items).
fn n_drawn(h: &Harness<'_, App>, name: &str) -> Vec<i64> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == name)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "slicer_toggle" => {
                action["value"].as_f64().map(|v| v as i64)
            }
            HitAction::Send { action, .. } if action["action"] == "select" => {
                let point = action["point"].as_array()?;
                // a matrix's leaf: R and N; a card: N
                let n = if name == "m" { point.get(1) } else { point.first() };
                n.and_then(|p| p["v"].as_f64()).map(|v| v as i64)
            }
            _ => None,
        })
        .collect()
}

/// Focuses the scroll bar whose name holds `what` and presses `key`.
fn press_on(h: &mut Harness<'_, App>, what: &str, key: Key) {
    let label = h
        .query_all_by_label_contains(what)
        .next()
        .map(|n| n.accesskit_node().label().unwrap_or_default().to_string())
        .unwrap_or_else(|| panic!("no scroll bar {what}"));
    h.get_by_label(&label).focus();
    h.step();
    h.step();
    h.key_press(key);
    settle(h);
}

#[test]
fn a_matrix_of_5000_body_rows_scrolls_to_its_last_row() {
    // 4,950 data rows, the snapshot giving 1,000: the matrix reads its body rows (50 regions
    // with their subtotals, 4,950 items) in windows, and its scroll bar spans all 5,000
    let mut h = app_of(4950, MATRIX);
    let v = view_of(&h, "m");
    assert_eq!(v["count"], 5000, "{v}");
    assert!(n_drawn(&h, "m").contains(&0), "{:?}", n_drawn(&h, "m"));
    press_on(&mut h, "Scroll the rows", Key::End);
    let v = view_of(&h, "m");
    let shown = v["shown"].as_u64().unwrap_or(0);
    assert_eq!(v["first"].as_u64(), Some(5000 - shown), "{v}");
    let d = n_drawn(&h, "m");
    assert!(d.contains(&4949), "{d:?}");
    assert!(!d.contains(&0), "{d:?}");
    assert!(h.state().rows.held_rows() <= WINDOW);
    // the last region's row carries its subtotal, the whole region's
    h.state_mut().scroll.insert("m".into(), 4900);
    settle(&mut h);
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        panic!("not drawn");
    };
    let region: i64 = (49 * 99..4950).sum();
    let tips: Vec<String> = img
        .hits
        .iter()
        .filter(|x| x.visual == "m")
        .flat_map(|x| x.tip.iter().map(|(_, t)| t.replace(',', "")))
        .collect();
    assert!(tips.contains(&region.to_string()), "{region}: {tips:?}");
    assert!(h.state().rows.held_rows() <= WINDOW);
}

#[test]
fn a_multi_row_card_and_a_list_slicer_of_3000_items_scroll_to_their_last() {
    for (visuals, name, bar) in [(CARD, "k", "Scroll the cards"), (SLICER, "s", ": items")] {
        let mut h = app_of(3000, visuals);
        let v = view_of(&h, name);
        assert_eq!(v["count"], 3000, "{name}: {v}");
        assert!(n_drawn(&h, name).contains(&0), "{name}: {:?}", n_drawn(&h, name));
        assert_eq!(windows_read(&h), 0, "{name}");
        press_on(&mut h, bar, Key::End);
        let d = n_drawn(&h, name);
        assert!(d.contains(&2999), "{name}: {d:?}");
        assert!(!d.contains(&0), "{name}: {d:?}");
        assert_eq!(windows_read(&h), 1, "{name}");
        assert!(h.state().rows.held_rows() <= WINDOW, "{name}");
    }
}

#[test]
fn the_app_holds_one_window_per_visual_however_far_the_reader_scrolls() {
    const ALL: &[(&str, &str, &str)] = &[MATRIX[0], CARD[0], SLICER[0]];
    let mut h = app_of(4950, ALL);
    let mut most = 0;
    // from past the snapshot's rows of the card and the slicer to the end
    for step in 2..=8usize {
        for name in ["m", "k", "s"] {
            let v = view_of(&h, name);
            let end = v["count"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(v["shown"].as_u64().unwrap_or(0));
            let first = (step * 700).min(end as usize);
            h.state_mut().scroll.insert(name.into(), first);
        }
        settle(&mut h);
        for name in ["m", "k", "s"] {
            assert!(h.state().rows.window_of(name).is_some(), "{step} {name}");
        }
        most = most.max(h.state().rows.held_rows());
    }
    // one window of at most 1,000 rows per visual
    assert!(most > 0 && most <= 3 * WINDOW, "{most}");
    assert!(n_drawn(&h, "k").contains(&4949) || n_drawn(&h, "s").contains(&4949));
}

/// Big(N, K, S, P, D) of 3 × `cats` rows: N 0 to 3 × `cats` − 1, K = "K" and N div 3 on four
/// digits (`cats` categories), S = A, B or C by N mod 3, P = "P" and N mod 2, D the day N div 3
/// after 2020-01-01; on the page the visuals `visuals` (name, type, fields), 400 × 250 px side
/// by side.
fn chart_session(cats: usize, visuals: &[(&str, &str, Value)]) -> Session {
    let mut s = Session::new();
    let big = format!(
        r#"let
            t = Table.FromColumns({{List.Numbers(0, {n})}}, {{"N"}}),
            k = Table.AddColumn(t, "K", each "K" & Text.PadStart(Text.From(Number.IntegerDivide([N], 3)), 4, "0")),
            s = Table.AddColumn(k, "S", each {{"A", "B", "C"}}{{Number.Mod([N], 3)}}),
            p = Table.AddColumn(s, "P", each "P" & Text.From(Number.Mod([N], 2)))
        in Table.AddColumn(p, "D", each Date.AddDays(#date(2020, 1, 1), Number.IntegerDivide([N], 3)))"#,
        n = cats * 3
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Charts"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Big", "partition": {"source_type": "m", "expression": big}}),
    );
    for (c, t) in [
        ("N", "int64"),
        ("K", "string"),
        ("S", "string"),
        ("P", "string"),
        ("D", "dateTime"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Big", "name": c, "data_type": t}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    for (k, (name, ty, fields)) in visuals.iter().enumerate() {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 20 + 420 * k, "y": 60, "width": 400, "height": 250,
                   "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        if let Some(v) = s
            .report
            .as_mut()
            .and_then(|r| r.pages.first_mut())
            .and_then(|p| p.visuals.iter_mut().find(|v| v.name == made))
        {
            v.name = (*name).into();
        }
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn chart_app(
    cats: usize,
    visuals: &'static [(&'static str, &'static str, &'static str)],
) -> Harness<'static, App> {
    let make = move || {
        let v: Vec<(&str, &str, Value)> = visuals
            .iter()
            .map(|(name, ty, fields)| (*name, *ty, serde_json::from_str(fields).unwrap_or(Value::Null)))
            .collect();
        chart_session(cats, &v)
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.prefs.panes.data = false;
    app.prefs.panes.build = false;
    app.prefs.panes.filters = false;
    app.open_path(Path::new("charts.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..40 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    settle(&mut h);
    h
}

const COLUMNS: (&str, &str, &str) = (
    "c",
    "clusteredColumnChart",
    r#"[{"role": "Category", "field": "Big[K]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
);
const BARS: (&str, &str, &str) = (
    "b",
    "clusteredBarChart",
    r#"[{"role": "Category", "field": "Big[K]"}, {"role": "Series", "field": "Big[S]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
);
const WATERFALL: (&str, &str, &str) = (
    "w",
    "waterfallChart",
    r#"[{"role": "Category", "field": "Big[K]"}, {"role": "Breakdown", "field": "Big[P]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
);

/// Chart `name`'s category scroll bar (`scroll_view`, either way).
fn chart_view(h: &Harness<'_, App>, name: &str) -> Value {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Value::Null;
    };
    img.hits
        .iter()
        .find_map(|x| match &x.action {
            HitAction::Menu(m) if m["kind"] == "scroll_view" && x.visual == name => Some(m.clone()),
            _ => None,
        })
        .unwrap_or(Value::Null)
}

/// The categories of chart `name`'s points drawn (their selection regions).
fn cats_drawn(h: &Harness<'_, App>, name: &str) -> Vec<String> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == name)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => action["point"]
                .as_array()?
                .iter()
                .find_map(|p| p["v"].as_str().filter(|v| v.starts_with('K')).map(str::to_string)),
            _ => None,
        })
        .collect()
}

/// The accessible names of the category scroll bars.
fn category_bars(h: &Harness<'_, App>) -> Vec<String> {
    h.query_all_by_label_contains("Scroll the categories")
        .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
        .collect()
}

#[test]
fn a_column_chart_of_5000_categories_scrolls_to_its_last_category() {
    const ONE: &[(&str, &str, &str)] = &[COLUMNS];
    let mut h = chart_app(5000, ONE);
    // the first window of categories is read at once: the scroll bar spans all 5,000
    let v = chart_view(&h, "c");
    assert_eq!(v["count"], 5000, "{v}");
    let bars = category_bars(&h);
    assert!(bars.iter().any(|l| l.ends_with("/ 5000")), "{bars:?}");
    let first = cats_drawn(&h, "c");
    assert!(!first.is_empty());
    // End: the last categories, read from the engine
    press_on(&mut h, "Scroll the categories", Key::End);
    let v = chart_view(&h, "c");
    let shown = v["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{v}");
    assert_eq!(v["first"].as_u64(), Some(5000 - shown), "{v}");
    let bars = category_bars(&h);
    assert!(bars.iter().any(|l| l.ends_with("–5000 / 5000")), "{bars:?}");
    let last = cats_drawn(&h, "c");
    assert!(
        !last.is_empty() && last.iter().all(|k| !first.contains(k)),
        "{last:?}"
    );
    assert!(windows_read(&h) >= 2);
    assert!(h.state().rows.held_rows() <= WINDOW);
}

/// What the page drawn notes of visual `name` (the words under it say the same).
fn note(h: &Harness<'_, App>, name: &str) -> String {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return String::new();
    };
    let v = img.visuals.iter().find(|v| v.name == name);
    v.and_then(|v| v.note.clone()).unwrap_or_default()
}

/// G165: a chart whose categories past the first cannot be read says so where it is drawn.
#[test]
fn a_chart_that_cannot_be_read_further_says_so_on_the_page() {
    const PLAIN: &[(&str, &str, &str)] = &[
        COLUMNS,
        (
            "w",
            "waterfallChart",
            r#"[{"role": "Category", "field": "Big[N]"}, {"role": "Breakdown", "field": "Big[P]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
        ),
    ];
    let h = chart_app(1500, PLAIN);
    let why = h.state().rows.refused("w").unwrap_or_default().to_string();
    assert!(!why.is_empty(), "the waterfall is read further");
    let said = note(&h, "w");
    assert!(
        said.contains("only the first 1000 rows") && said.contains(&why),
        "{said:?}"
    );
    assert_eq!(note(&h, "c"), "");
}

/// G165: a table whose rows are read up to one ends its scroll range there: scrolled past it, the
/// app reads the rows that end on it, once.
#[test]
fn a_table_read_up_to_a_row_ends_there() {
    use crate::visual_rows::{Step, answer};
    let mut h = app(5000);
    h.state_mut().rows.stalled = true;
    h.state_mut().scroll.insert("rows".into(), 4_900);
    h.step();
    let to = 2_500;
    // what `visual.rows` answers of a result it reads up to row 2,500
    let reply = |offset: usize| {
        let rows: Vec<Value> = (offset..to.max(offset))
            .take(WINDOW)
            .map(|n| json!([n]))
            .collect();
        json!({"data": {"status": "ok", "columns": [{"name": "N", "role": "Values", "kind": "column", "data_type": "int64"}],
                        "rows": rows, "offset": offset, "total_rows": 5000, "truncated": true,
                        "unread": {"from": to, "why": "too many rows"}}})
    };
    let mut asked: Vec<Step> = Vec::new();
    for _ in 0..10 {
        while let Some(step) = h.state().rows.asked("rows") {
            asked.push(step.clone());
            answer(h.state_mut(), step.clone(), Ok(reply(step.offset)));
            assert!(asked.len() < 5, "{asked:?}");
        }
        h.step();
    }
    assert_eq!(asked.len(), 2, "{asked:?}");
    let v = view(&h);
    assert_eq!(v["count"], to, "{v}");
    assert_eq!(
        v["first"].as_u64(),
        Some(to as u64 - v["shown"].as_u64().unwrap_or(0)),
        "{v}"
    );
    assert!(drawn(&h).contains(&(to as i64 - 1)), "{:?}", drawn(&h));
    assert!(
        note(&h, "rows").contains("2500 rows of 5000"),
        "{:?}",
        note(&h, "rows")
    );
}

#[test]
fn a_charts_500_small_multiples_scroll_to_the_last() {
    // a column chart of S split by K into 500 multiples (1,500 rows, the snapshot 1,000), its
    // grid one row of 2: its scroll bar spans every multiple and End draws the last, read from
    // the engine
    let mut h = app_with(|| {
        let mut s = chart_session(
            500,
            &[(
                "m",
                "clusteredColumnChart",
                json!([{"role": "Category", "field": "Big[S]"}, {"role": "Y", "field": "Sum(Big[N])"}]),
            )],
        );
        let page = s
            .report
            .as_ref()
            .map(|r| r.pages[0].name.clone())
            .unwrap_or_default();
        s.execute(
            "visual.small_multiples",
            &json!({"page": page, "visual": "m", "field": "Big[K]", "rows": 1, "columns": 2}),
        )
        .unwrap_or_else(|e| panic!("small multiples: {e}"));
        s.dirty = false;
        s.report_dirty = false;
        s
    });
    let v = chart_view(&h, "m");
    assert_eq!(v["unit"], "multiples", "{v}");
    assert_eq!(v["count"], 500, "{v}");
    let first = cats_drawn(&h, "m");
    assert!(first.contains(&"K0000".to_string()), "{first:?}");
    press_on(&mut h, "Scroll the small multiples", Key::End);
    let v = chart_view(&h, "m");
    assert_eq!(v["first"], 498, "{v}");
    let last = cats_drawn(&h, "m");
    assert!(
        last.contains(&"K0499".to_string()) && !last.contains(&"K0000".to_string()),
        "{last:?}"
    );
    // a step scrolls a row of panels, up and down
    press_on(&mut h, "Scroll the small multiples", Key::ArrowUp);
    assert_eq!(chart_view(&h, "m")["first"], 496);
    press_on(&mut h, "Scroll the small multiples", Key::Home);
    press_on(&mut h, "Scroll the small multiples", Key::ArrowDown);
    assert_eq!(chart_view(&h, "m")["first"], 2);
}

#[test]
fn the_app_holds_one_window_per_chart_however_far_the_reader_scrolls() {
    const ALL: &[(&str, &str, &str)] = &[COLUMNS, BARS, WATERFALL];
    let mut h = chart_app(3000, ALL);
    for name in ["c", "b"] {
        assert_eq!(chart_view(&h, name)["count"], 3000, "{name}");
    }
    // the waterfall's steps: more than its categories
    assert!(chart_view(&h, "w")["count"].as_u64().unwrap_or(0) > 3000);
    let mut most = 0;
    // each chart in ten steps from its first category (step) to its last
    for step in 1..=10usize {
        for name in ["c", "b", "w"] {
            let v = chart_view(&h, name);
            let end = v["count"]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(v["shown"].as_u64().unwrap_or(0)) as usize;
            let first = end * step / 10;
            h.state_mut().scroll.insert(name.into(), first);
        }
        settle(&mut h);
        for name in ["c", "b", "w"] {
            assert!(h.state().rows.window_of(name).is_some(), "{step} {name}");
            assert!(!cats_drawn(&h, name).is_empty(), "{step} {name}");
        }
        most = most.max(h.state().rows.held_rows());
    }
    // one window of at most 1,000 categories (a waterfall's steps) per chart
    assert!(most > 0 && most <= 3 * WINDOW, "{most}");
    // each chart reached its end: its scroll bar's last item is in view
    for name in ["c", "b", "w"] {
        let v = chart_view(&h, name);
        let (first, shown) = (v["first"].as_u64().unwrap_or(0), v["shown"].as_u64().unwrap_or(0));
        assert_eq!(Some(first + shown), v["count"].as_u64(), "{name}: {v}");
    }
}

/// The values of chart `name`'s points drawn (their selection regions' first value, as text).
fn points_drawn(h: &Harness<'_, App>, name: &str) -> Vec<String> {
    let Some((_, Ok(img))) = h.state().shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter(|x| x.visual == name)
        .filter_map(|x| match &x.action {
            HitAction::Send { action, .. } if action["action"] == "select" => {
                let v = &action["point"].as_array()?.first()?["v"];
                Some(v.as_str().map_or_else(|| v.to_string(), str::to_string))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_column_chart_over_a_number_axis_draws_its_whole_range() {
    // a continuous axis is not scrolled: the 3,000 numbers past the snapshot's 1,000 rows are
    // read at once and drawn whole, without a scroll bar
    const NUMBERS: &[(&str, &str, &str)] = &[(
        "n",
        "clusteredColumnChart",
        r#"[{"role": "Category", "field": "Big[N]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
    )];
    let h = chart_app(1000, NUMBERS);
    assert!(h.state().rows.refused("n").is_none(), "{}", h.state().status);
    assert!(chart_view(&h, "n").is_null(), "{}", chart_view(&h, "n"));
    let d = points_drawn(&h, "n");
    assert_eq!(d.len(), 3000);
    assert!(d.contains(&"2999".to_string()), "the last category is drawn");
}

#[test]
fn a_line_chart_of_5000_categories_scrolls_to_its_last_category() {
    // a line over a categorical axis: its first window of categories is read at once, its
    // category scroll bar spans all 5,000 and End reaches the last
    const LINE: &[(&str, &str, &str)] = &[(
        "l",
        "lineChart",
        r#"[{"role": "Category", "field": "Big[K]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
    )];
    let mut h = chart_app(5000, LINE);
    let v = chart_view(&h, "l");
    assert_eq!(v["count"], 5000, "{v}");
    let bars = category_bars(&h);
    assert!(bars.iter().any(|l| l.ends_with("/ 5000")), "{bars:?}");
    let first = cats_drawn(&h, "l");
    assert!(!first.is_empty());
    press_on(&mut h, "Scroll the categories", Key::End);
    let v = chart_view(&h, "l");
    let shown = v["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{v}");
    assert_eq!(v["first"].as_u64(), Some(5000 - shown), "{v}");
    let bars = category_bars(&h);
    assert!(bars.iter().any(|l| l.ends_with("–5000 / 5000")), "{bars:?}");
    let last = cats_drawn(&h, "l");
    assert!(last.contains(&"K4999".to_string()), "{last:?}");
    assert!(last.iter().all(|k| !first.contains(k)), "{last:?}");
    assert!(h.state().rows.held_rows() <= WINDOW);
}

#[test]
fn a_line_over_a_date_axis_draws_its_whole_range() {
    // a line over 50,000 days: not scrolled, its whole range read at once and drawn from at most
    // 3,500 points, the last day among them
    const DAYS: &[(&str, &str, &str)] = &[(
        "d",
        "lineChart",
        r#"[{"role": "Category", "field": "Big[D]"}, {"role": "Y", "field": "Sum(Big[N])"}]"#,
    )];
    let h = chart_app(50_000, DAYS);
    assert!(chart_view(&h, "d").is_null(), "{}", chart_view(&h, "d"));
    assert!(h.state().rows.refused("d").is_none(), "{}", h.state().status);
    let d = points_drawn(&h, "d");
    assert!(
        d.len() > 1000 && d.len() <= bicraft_render::MAX_POINTS,
        "{}",
        d.len()
    );
    assert!(
        d.iter().any(|x| x.starts_with("2020-01-01")),
        "the first day is drawn"
    );
    assert!(
        d.iter().any(|x| x.starts_with("2156-11-22")),
        "the last day is drawn"
    );
}

#[test]
fn a_hierarchy_slicer_of_3000_top_level_items_scrolls_to_its_last() {
    // a slicer of K and S under it: its top-level items are read in windows from the first,
    // its scroll bar spans all 3,000, and End reaches the last
    const TREE: &[(&str, &str, &str)] = &[(
        "h",
        "slicer",
        r#"[{"role": "Values", "field": "Big[K]"}, {"role": "Values", "field": "Big[S]"}]"#,
    )];
    let items = |h: &Harness<'_, App>| -> Vec<String> {
        let Some((_, Ok(img))) = h.state().shown.as_ref() else {
            return Vec::new();
        };
        img.hits
            .iter()
            .filter(|x| x.visual == "h")
            .filter_map(|x| match &x.action {
                HitAction::Send { action, .. } if action["action"] == "slicer_toggle" => {
                    action["path"][0].as_str().map(str::to_string)
                }
                _ => None,
            })
            .collect()
    };
    let mut h = chart_app(3000, TREE);
    let v = view_of(&h, "h");
    assert_eq!(v["count"], 3000, "{v}");
    assert!(items(&h).contains(&"K0000".to_string()), "{:?}", items(&h));
    press_on(&mut h, ": items", Key::End);
    let d = items(&h);
    assert!(d.contains(&"K2999".to_string()), "{d:?}");
    assert!(!d.contains(&"K0000".to_string()), "{d:?}");
    assert!(h.state().rows.held_rows() <= WINDOW);
}

// --- a dropdown slicer's list past the snapshot's values (G165) ---------------------------------

/// The app over Big of `n` rows with a classic slicer `d` of N in dropdown mode.
fn dropdown_app(n: usize) -> Harness<'static, App> {
    app_with(move || {
        let mut s = session_of(
            n,
            &[("d", "slicer", json!([{"role": "Values", "field": "Big[N]"}]))],
        );
        let page = s
            .report
            .as_ref()
            .map(|r| r.pages[0].name.clone())
            .unwrap_or_default();
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": "d", "objects": [
                {"object": "data", "property": "mode", "value": "Dropdown"}]}),
        )
        .unwrap_or_else(|e| panic!("visual.format: {e}"));
        s.dirty = false;
        s.report_dirty = false;
        s
    })
}

/// A click on the button of kind `kind` over the table's rows.
fn press_band(h: &mut Harness<'_, App>, kind: &str) {
    let at = {
        let app = h.state();
        let (Some(placed), Some((_, Ok(img)))) = (app.placed, app.shown.as_ref()) else {
            panic!("not drawn");
        };
        let of = |a: &HitAction| matches!(a, HitAction::Popup(p) if p["kind"] == kind);
        let hit = img
            .hits
            .iter()
            .find(|x| x.visual == "rows" && of(&x.action))
            .unwrap_or_else(|| panic!("no {kind} button"));
        let (x, y, w, hh) = hit.shape.bounds();
        placed.rect.min + egui::vec2(x + w / 2.0, y + hh / 2.0) * placed.zoom
    };
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 3);
}

/// The buttons over a table open what they name (G146): Sort its sort menu, whose entries sort it and which Escape
/// closes, Filter the Filters pane.
#[test]
fn the_buttons_over_a_table_sort_and_filter_it() {
    let mut h = app(50);
    press_band(&mut h, "sort");
    h.get_by_label("Sort descending");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_label("Sort descending").is_none(), "still open");
    press_band(&mut h, "sort");
    h.get_by_label("Sort descending").click();
    settle(&mut h);
    assert!(h.query_by_label("Sort descending").is_none(), "still open");
    let sorted = crate::focus::visual_of(h.state(), "rows").map(|v| v["sort"].clone());
    assert_eq!(
        sorted.as_ref().and_then(|s| s.pointer("/0/descending")),
        Some(&json!(true)),
        "{sorted:?}"
    );
    assert!(!h.state().prefs.panes.filters);
    press_band(&mut h, "filters");
    assert!(h.state().prefs.panes.filters);
}

/// A click in the middle of the first region of visual `d` whose action `of` takes.
fn press_first(h: &mut Harness<'_, App>, of: impl Fn(&HitAction) -> bool) -> egui::Rect {
    let r = {
        let app = h.state();
        let (Some(placed), Some((_, Ok(img)))) = (app.placed, app.shown.as_ref()) else {
            panic!("not drawn");
        };
        let hit = img.hits.iter().find(|x| x.visual == "d" && of(&x.action));
        let (x, y, w, hh) = hit.unwrap_or_else(|| panic!("no such region")).shape.bounds();
        let at = placed.rect.min + egui::vec2(x, y) * placed.zoom;
        egui::Rect::from_min_size(at, egui::vec2(w, hh) * placed.zoom)
    };
    h.hover_at(r.center());
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: r.center(),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 3);
    r
}

/// The reader types in the search box of BIcraft's List slicer where it is drawn: the box takes the click, the text and the
/// focus in its place, and the values that hold the text are under it.
#[test]
fn our_slicer_takes_its_search_in_place() {
    let mut h = app_with(|| {
        let field = json!([{"role": "field", "field": "Big[N]"}]);
        let mut s = session_of(120, &[("d", "bicraftListSlicer", field)]);
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let on = json!([{"object": "search", "property": "show", "value": true}]);
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": "d", "objects": on}),
        )
        .unwrap();
        s
    });
    let drawn = press_first(&mut h, |a| matches!(a, HitAction::Popup(_)));
    let typed = h.get_by_label("Search the values").rect();
    assert!(
        (typed.min - drawn.min).length() < 6.0 && (typed.width() - drawn.width()).abs() < 12.0,
        "{typed:?} over {drawn:?}"
    );
    h.event(Event::Text("11".into()));
    steps(&mut h, 3);
    assert_eq!(h.state().popup.as_ref().unwrap().search, "11");
    // (the slicer's own first items stay under the list)
    let found: Vec<i64> = listed(&h).into_iter().filter(|n| *n > 9).collect();
    assert_eq!(found, [11, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119]);
}

/// A click on the header of a value sorts BIcraft's Matrix by it, from its highest, in the report while it is edited; a second
/// click turns the sort.
#[test]
fn a_header_of_our_matrix_sorts_the_report() {
    let mut h = app_with(|| {
        let fields = json!([{"role": "Rows", "field": "Big[R]"}, {"role": "Values", "field": "Sum(Big[N])"}]);
        session_of(300, &[("d", "bicraftMatrix", fields)])
    });
    let sorts = |a: &HitAction| matches!(a, HitAction::Send { action, .. } if action["action"] == "sort" && action["direction"] != "asc");
    press_first(&mut h, sorts);
    settle(&mut h);
    let of = |h: &Harness<'_, App>| {
        crate::focus::visual_of(h.state(), "d").unwrap()["sort"][0]["descending"].clone()
    };
    assert_eq!(of(&h), true);
    let turned = |a: &HitAction| matches!(a, HitAction::Send { action, .. } if action["action"] == "sort" && action["field"] != "Big[R]");
    press_first(&mut h, turned);
    settle(&mut h);
    assert_eq!(of(&h), false);
    let snap = h.state().loaded.as_ref().unwrap();
    assert_eq!(snap.snap["dirty"]["report"], true, "the report was not changed");
}

/// Opens slicer `d`'s list, as a click on its box does.
fn open_list(h: &mut Harness<'_, App>) {
    let spec = {
        let Some((_, Ok(img))) = h.state().shown.as_ref() else {
            panic!("not drawn");
        };
        img.hits
            .iter()
            .find_map(|x| match &x.action {
                HitAction::Popup(p) if x.visual == "d" && p["kind"] == "dropdown" => Some(p.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no dropdown box"))
    };
    h.state_mut().open_popup(spec, egui::pos2(120.0, 120.0));
    settle(h);
}

/// The values of the list's items laid out (its check boxes, their labels' digits).
fn listed(h: &Harness<'_, App>) -> Vec<i64> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
        .filter_map(|n| {
            let label = n.accesskit_node().label().unwrap_or_default();
            if label.is_empty() || !label.chars().all(|c| c.is_ascii_digit() || !c.is_alphanumeric()) {
                return None;
            }
            let digits: String = label.chars().filter(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
        .collect()
}

#[test]
fn a_dropdown_slicers_list_scrolls_past_the_snapshots_values() {
    // 3,000 values, the snapshot giving 1,000: the list scrolls through all of them, those past
    // the snapshot's read in a window
    let mut h = dropdown_app(3000);
    open_list(&mut h);
    let first = listed(&h);
    assert!(first.contains(&0), "{first:?}");
    assert_eq!(windows_read(&h), 0);
    // the wheel over the list, to its end
    h.query_all_by_label("0")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
        .unwrap_or_else(|| panic!("no item 0"))
        .hover();
    h.step();
    for _ in 0..20 {
        h.event(egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Page,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    settle(&mut h);
    let last = listed(&h);
    assert!(last.contains(&2999), "{last:?}");
    assert!(!last.contains(&0), "{last:?}");
    assert!(windows_read(&h) >= 1);
    assert!(h.state().rows.held_rows() <= WINDOW);
}

/// From right to left the list's boxes are at the right of their labels, and a click on a label
/// selects its value as a click on the box does.
#[test]
fn a_turned_dropdown_slicers_list_reads_from_the_right() {
    let mut h = dropdown_app(3);
    let page = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["name"].clone();
    h.state_mut().run(
        crate::actions::Call {
            id: "page.set_direction",
            params: json!({"page": page, "direction": "rtl"}),
        },
        crate::app::Then::Nothing,
    );
    settle(&mut h);
    open_list(&mut h);
    let role = |n: &egui_kittest::Node<'_>| n.accesskit_node().role();
    let check = h
        .query_all_by_label("2")
        .find(|n| role(n) == egui::accesskit::Role::CheckBox)
        .unwrap_or_else(|| panic!("no item 2"))
        .rect();
    let label = h
        .query_all_by_value("2")
        .chain(h.query_all_by_label("2"))
        .find(|n| role(n) == egui::accesskit::Role::Label)
        .unwrap_or_else(|| panic!("no label 2"));
    assert!(
        label.rect().right() <= check.left(),
        "{:?} {check:?}",
        label.rect()
    );
    label.click();
    settle(&mut h);
    // a choice closes the list; opened again, it shows it
    assert!(h.state().popup.is_none());
    open_list(&mut h);
    let on = h
        .query_all_by_label("2")
        .any(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
    assert!(on, "the value is not selected");
}

#[test]
fn a_dropdown_slicers_search_reads_every_value() {
    // past the snapshot's values: the engine searches every value
    let mut h = dropdown_app(3000);
    open_list(&mut h);
    h.get_by_label("Search the values").click();
    h.step();
    h.get_by_label("Search the values").type_text("2999");
    settle(&mut h);
    settle(&mut h);
    assert_eq!(listed(&h), vec![2999]);
    assert!(
        h.state()
            .sent
            .iter()
            .any(|c| c.id == crate::visual_rows::COMMAND && c.params["search"] == "2999"),
        "the search went to the engine"
    );
    // a slicer whose values the snapshot holds filters them in place
    let mut h = dropdown_app(300);
    open_list(&mut h);
    h.get_by_label("Search the values").click();
    h.step();
    h.get_by_label("Search the values").type_text("29");
    settle(&mut h);
    let mut got = listed(&h);
    got.sort_unstable();
    let want: Vec<i64> = (0..300).filter(|n| n.to_string().contains("29")).collect();
    assert_eq!(got, want);
    assert_eq!(windows_read(&h), 0);
}

/// Clicks the first cell of the table's row `row` (with `modifiers`) once drawn; its text.
fn click_cell(h: &mut Harness<'_, App>, row: usize, modifiers: Modifiers) -> String {
    let find = |h: &Harness<'_, App>| {
        let (_, Ok(img)) = h.state().shown.as_ref()? else {
            return None;
        };
        img.hits
            .iter()
            .rev()
            .find(|x| x.visual == "rows" && x.cell.as_ref().is_some_and(|c| c.row == Some(row) && c.col == 0))
            .cloned()
    };
    let hit = find(h).unwrap_or_else(|| panic!("row {row} is not drawn"));
    let placed = h.state().placed.expect("the page is placed");
    let (x, y, w, hh) = hit.shape.bounds();
    let pos = Pos2::new(
        placed.rect.min.x + (x + w / 2.0) * placed.zoom,
        placed.rect.min.y + (y + hh / 2.0) * placed.zoom,
    );
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event_modifiers(
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            },
            modifiers,
        );
        h.step();
    }
    settle(h);
    hit.cell.map(|c| c.text).unwrap_or_default()
}

/// The text the last frame put on the clipboard.
fn clipboard(h: &Harness<'_, App>) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

/// A Shift range of cells over rows scrolled past, never drawn while the selection lasted, is
/// copied whole (G190): Ctrl+C reads the rows the app does not hold (`visual.rows`, drawn off
/// screen) and then puts every selected cell on the clipboard, one line per row.
#[test]
fn a_cell_selection_over_rows_scrolled_past_copies_every_row() {
    let mut h = app(5000);
    let first = click_cell(&mut h, 1, Modifiers::NONE);
    h.state_mut().scroll.insert("rows".into(), 4000);
    settle(&mut h);
    let last = click_cell(&mut h, 4000, Modifiers::SHIFT);
    assert_eq!(h.state().cells.as_ref().map(|s| s.cells.len()), Some(4000));
    let read = windows_read(&h);
    h.event(Event::Copy);
    let mut text = None;
    for _ in 0..400 {
        h.step();
        text = clipboard(&h);
        if text.is_some() {
            break;
        }
    }
    let text = text.expect("the selection was copied");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4000, "{:?}", lines.get(..3));
    assert_eq!(lines.first().copied(), Some(first.as_str()));
    assert_eq!(lines.last().copied(), Some(last.as_str()));
    let blank = lines.iter().filter(|l| l.is_empty()).count();
    assert_eq!(blank, 0, "every selected row copied");
    assert!(windows_read(&h) > read, "the rows not held were read");
    assert!(h.state().status.starts_with("Copied"), "{}", h.state().status);
}

//! The table of a visual shown as a table (`crate::focus_table`, egui_kittest over an engine
//! session): its rows select the visual's data points and cross-filter the page, by pointer and
//! by keyboard; its headers sort the visual, by several columns with Shift, and the sort is
//! removed; it scrolls through every row of the result, past those the snapshot gives; it goes
//! beside or under the visual; and a visual's header shows under the pointer and on the visual
//! the keyboard is on, not only on the selected one.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::{Role, SortDirection};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps, wait};
use super::canvas_ui_tests::click_with;
use super::{click, harness};
use crate::App;
use crate::focus::TABLE_VISUAL;
use crate::shell::Caps;

/// Items(Name, Kind, Qty) of `n` rows (I0000 …, three kinds, Qty the row's number); on the page a
/// column chart `chart` of Qty by Name and Kind, and under it a column chart `kinds` of Qty by
/// Kind.
fn session(n: usize) -> Session {
    let mut s = Session::new();
    let rows: Vec<String> = (0..n)
        .map(|i| format!("{{\"I{i:04}\", \"{}\", {i}}}", ["A", "B", "C"][i % 3]))
        .collect();
    let m = format!(
        "let Source = #table(type table [Name = text, Kind = text, Qty = number], {{{}}}) in Source",
        rows.join(", ")
    );
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Stock"}));
    run(&mut s, "table.import", json!({"name": "Items", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let cat = |f: &str| json!({"role": "Category", "field": f});
    let qty = json!({"role": "Y", "field": "Sum(Items[Qty])"});
    for (name, y, fields) in [
        (
            "chart",
            60,
            json!([cat("Items[Name]"), {"role": "Series", "field": "Items[Kind]"}, qty]),
        ),
        ("kinds", 400, json!([cat("Items[Kind]"), qty])),
    ] {
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "columnChart", "x": 40, "y": y, "width": 500,
                   "height": 280, "fields": fields}),
        );
        let made = r["visual"].as_str().unwrap_or_default().to_string();
        let v = s.report.as_mut().unwrap().pages[0]
            .visuals
            .iter_mut()
            .find(|v| v.name == made)
            .unwrap();
        v.name = name.into();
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
    app.open_path(Path::new("stock.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    wait(&mut h, "the page", |h| h.state().shown.is_some());
    h
}

fn page(h: &Harness<'_, App>) -> String {
    let l = h.state().loaded.as_ref().unwrap();
    l.snap["report"]["pages"][0]["name"].as_str().unwrap().to_string()
}

/// The chart shown as a table.
fn as_table(n: usize) -> Harness<'static, App> {
    let mut h = app(n);
    let page = page(&h);
    let ctx = h.ctx.clone();
    crate::focus::enter(h.state_mut(), &page, "chart", true);
    ctx.request_repaint();
    wait(&mut h, "the table's rows", |h| !rows(h).is_empty());
    h
}

fn visual(h: &Harness<'_, App>, name: &str) -> Value {
    crate::focus::visual_of(h.state(), name)
        .cloned()
        .unwrap_or_default()
}

/// The table's rows in the accessibility tree: their words and whether they are selected.
fn rows(h: &Harness<'_, App>) -> Vec<(String, bool)> {
    h.query_all_by_role(Role::Row)
        .map(|n| {
            let n = n.accesskit_node();
            (n.label().unwrap_or_default(), n.is_selected() == Some(true))
        })
        .collect()
}

/// The row the keyboard is on.
fn rows_on(h: &Harness<'_, App>) -> Option<String> {
    h.query_all_by_role(Role::Row)
        .find(|n| n.is_focused())
        .and_then(|n| n.accesskit_node().label())
}

/// The words of row I`i` (its quantity as the table writes it: 2,499.00).
fn words(i: usize) -> String {
    let qty = match (i / 1000, i % 1000) {
        (0, n) => n.to_string(),
        (k, n) => format!("{k},{n:03}"),
    };
    let kind = ["A", "B", "C"][i % 3];
    format!("Name: I{i:04}, Kind: {kind}, Sum of Qty: {qty}.00")
}

/// The points selected in the chart.
fn points(h: &Harness<'_, App>) -> Vec<Value> {
    let v = visual(h, "chart");
    v.pointer("/interaction/selected/points")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn point(i: usize) -> Value {
    let kind = ["A", "B", "C"][i % 3];
    json!([{"c": 0, "v": format!("I{i:04}")}, {"c": 1, "v": kind}])
}

fn sort(h: &Harness<'_, App>) -> Vec<(String, bool)> {
    crate::focus::current_sorts(&visual(h, "chart"))
}

fn head<'a>(h: &'a Harness<'_, App>, name: &'a str) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ColumnHeader, name)
}

#[test]
fn a_row_selects_its_point_and_cross_filters() {
    let mut h = as_table(6);
    let before = h.state().sent.len();
    assert_eq!(rows(&h).len(), 6);
    let at = h.get_by_role_and_label(Role::Row, &words(2)).rect().center();
    click(&mut h, at);
    steps(&mut h, 4);
    // the chart's own point, the row marked, and said
    assert_eq!(points(&h), [point(2)]);
    let marked =
        |h: &Harness<'_, App>| -> Vec<String> { rows(h).into_iter().filter(|r| r.1).map(|r| r.0).collect() };
    assert_eq!(marked(&h), [words(2)]);
    assert_eq!(h.state().status, "Selected points: 1");
    // Ctrl+click adds one
    let at = h.get_by_role_and_label(Role::Row, &words(4)).rect().center();
    click_with(&mut h, at, Modifiers::COMMAND);
    steps(&mut h, 4);
    assert_eq!(points(&h).len(), 2);
    assert_eq!(marked(&h), [words(2), words(4)]);
    // the page's other visual is filtered by them, as by the chart's columns
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(crate::focus::current(h.state()).is_none());
    let filtered = visual(&h, "kinds");
    assert!(
        filtered["interaction"]["filtered_by"].is_object() || filtered["data"].get("highlights").is_some(),
        "{filtered}"
    );
    // the report did not change
    assert_eq!(h.state().sent.len(), before);
}

#[test]
fn the_keyboard_goes_through_every_row_and_selects() {
    // more rows than the snapshot gives
    let mut h = as_table(2500);
    assert_eq!(rows(&h)[0].0, words(0));
    // one Tab stop, after the headers
    head(&h, "Sum of Qty").focus();
    h.step();
    h.key_press(Key::Tab);
    steps(&mut h, 2);
    let on = |h: &Harness<'_, App>, i: usize| {
        h.query_by_role_and_label(Role::Row, &words(i))
            .is_some_and(|n| n.is_focused())
    };
    assert!(on(&h, 0), "Tab did not reach the rows");
    h.key_press(Key::ArrowDown);
    wait(&mut h, "the second row", |h| on(h, 1));
    // the last row of the whole result, read as the table scrolls to it
    h.key_press(Key::End);
    wait(&mut h, "the last row", |h| on(h, 2499));
    h.key_press(Key::ArrowUp);
    wait(&mut h, "the row before", |h| on(h, 2498));
    h.key_press(Key::PageUp);
    // (the rows are named by their number: a page up is several rows back)
    wait(&mut h, "a page up", |h| {
        rows_on(h).is_some_and(|r| r < words(2497) && r > words(2400))
    });
    h.key_press(Key::Home);
    wait(&mut h, "the first row", |h| on(h, 0));
    h.key_press(Key::End);
    wait(&mut h, "the last row again", |h| on(h, 2499));
    h.key_press(Key::Enter);
    wait(&mut h, "the selection", |h| points(h) == [point(2499)]);
    assert!(on(&h, 2499), "the focus left the row");
    assert_eq!(h.state().status, "Selected points: 1");
    h.key_press(Key::ArrowUp);
    wait(&mut h, "the row before", |h| on(h, 2498));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Space);
    wait(&mut h, "a second point", |h| points(h).len() == 2);
    // no trap: Escape goes back to the report, the focus on the visual
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(crate::focus::current(h.state()).is_none());
    assert_eq!(
        h.ctx.memory(|m| m.focused()),
        Some(crate::visual_focus::id("chart"))
    );
}

#[test]
fn headers_sort_by_several_columns_and_the_sort_is_removed() {
    let mut h = as_table(6);
    let (kind, qty) = ("Items[Kind]".to_string(), "Sum(Items[Qty])".to_string());
    head(&h, "Kind").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), [(kind.clone(), false)]);
    let node = head(&h, "Kind").accesskit_node().sort_direction();
    assert_eq!(node, Some(SortDirection::Ascending));
    // Shift adds the values, descending: kinds in order, the larger quantity first in each
    let at = head(&h, "Sum of Qty").rect().center();
    click_with(&mut h, at, Modifiers::SHIFT);
    steps(&mut h, 4);
    assert_eq!(sort(&h), [(kind.clone(), false), (qty.clone(), true)]);
    let order: Vec<String> = rows(&h).into_iter().map(|r| r.0).collect();
    assert_eq!(order, [3, 0, 4, 1, 5, 2].map(words));
    assert_eq!(
        h.state().status,
        "Sorted by Kind, ascending; Sum of Qty, descending"
    );
    // the same from the keyboard: Shift+Enter turns the direction of a column of the sort
    head(&h, "Sum of Qty").focus();
    h.step();
    h.key_press_modifiers(Modifiers::SHIFT, Key::Enter);
    steps(&mut h, 4);
    assert_eq!(sort(&h), [(kind.clone(), false), (qty, false)]);
    // one undoable command each
    let last = h.state().sent.last().map(|c| (c.id, c.params["then"].clone()));
    assert_eq!(
        last,
        Some((
            "visual.set_sort",
            json!([{"field": "Sum(Items[Qty])", "direction": "asc"}])
        ))
    );
    h.get_by_label("Remove sort").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), []);
    assert!(h.query_by_label("Remove sort").is_none());
    assert!(head(&h, "Kind").accesskit_node().sort_direction().is_none());
}

/// A reader's sort from the headers stays in the view.
#[test]
fn a_readers_headers_sort_the_view_only() {
    let mut h = as_table(6);
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 2);
    let before = h.state().sent.len();
    head(&h, "Sum of Qty").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), [("Sum(Items[Qty])".to_string(), true)]);
    assert_eq!(rows(&h)[0].0, words(5));
    h.get_by_label("Back to the report's sort").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), []);
    assert_eq!(h.state().sent.len(), before);
}

/// More options › Sort axis: Shift+click adds a field, Remove sort takes the sort away.
#[test]
fn the_sort_menu_adds_fields_and_removes_the_sort() {
    let mut h = app(6);
    let page = page(&h);
    crate::canvas::select(h.state_mut(), &page, &["chart".to_string()]);
    steps(&mut h, 3);
    let open = |h: &mut Harness<'_, App>| {
        h.get_by_label("More options").click();
        steps(h, 2);
        let r = h
            .query_by(|n| n.label().is_some_and(|l| l.starts_with("Sort axis")))
            .unwrap()
            .rect();
        h.hover_at(r.center());
        steps(h, 4);
    };
    open(&mut h);
    assert!(h.get_by_label("Remove sort").accesskit_node().is_disabled());
    h.get_by_label("Kind").click();
    steps(&mut h, 4);
    open(&mut h);
    let at = h.get_by_label("Name").rect().center();
    click_with(&mut h, at, Modifiers::SHIFT);
    steps(&mut h, 4);
    assert_eq!(
        sort(&h),
        [
            ("Items[Kind]".to_string(), false),
            ("Items[Name]".to_string(), false)
        ]
    );
    open(&mut h);
    h.get_by_label("Remove sort").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), []);
}

#[test]
fn the_table_goes_beside_the_visual_or_under_it() {
    let mut h = as_table(6);
    let place = |h: &Harness<'_, App>| {
        let img = h.state().shown.as_ref().unwrap().1.as_ref().unwrap();
        let of = |name: &str| {
            img.hits
                .iter()
                .filter(|x| x.visual == name)
                .map(|x| x.shape.bounds())
                .fold((f32::MAX, f32::MAX), |a, b| (a.0.min(b.0), a.1.min(b.1)))
        };
        (of("chart"), of(TABLE_VISUAL))
    };
    let (chart, table) = place(&h);
    assert!(table.1 > chart.1 && table.0 <= chart.0, "{chart:?} {table:?}");
    let on = |h: &Harness<'_, App>, l: &str| {
        h.get_by_label(l).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(on(&h, "Table under the visual"));
    h.get_by_label("Table beside the visual").click();
    steps(&mut h, 4);
    let (chart, table) = place(&h);
    assert!(table.0 > chart.0 && table.1 <= chart.1, "{chart:?} {table:?}");
    assert!(on(&h, "Table beside the visual"));
    assert_eq!(h.state().status, "The table is beside the visual");
    // the rows are where they are drawn
    let at = h.get_by_role_and_label(Role::Row, &words(1)).rect().center();
    click(&mut h, at);
    steps(&mut h, 4);
    assert_eq!(points(&h), [point(1)]);
}

#[test]
fn the_header_shows_under_the_pointer_and_on_keyboard_focus() {
    let mut h = app(6);
    assert!(h.state().cmd.visual.is_none());
    assert!(h.query_by_label("More options").is_none());
    let centre = |h: &Harness<'_, App>, name: &str| {
        let placed = h.state().placed.unwrap();
        let v = visual(h, name);
        let n = |k: &str| v[k].as_f64().unwrap() as f32;
        placed.rect.min + egui::vec2(n("x") + n("width") / 2.0, n("y") + n("height") / 2.0) * placed.zoom
    };
    // under the pointer, nothing selected
    let at = centre(&h, "kinds");
    h.hover_at(at);
    steps(&mut h, 3);
    assert!(h.state().cmd.visual.is_none());
    let more = h.get_by_label("More options").rect();
    // the pointer reaches it, and its menu is that visual's
    h.hover_at(more.center());
    steps(&mut h, 3);
    h.get_by_label("More options").click();
    steps(&mut h, 3);
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.clone()).as_deref(),
        Some("kinds")
    );
    h.get_by_label("Show as a table").click();
    wait(&mut h, "the table", |h| {
        crate::focus::current(h.state()).is_some_and(|f| f.table && f.visual == "kinds")
    });
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    // it goes with the pointer
    crate::canvas::select(h.state_mut(), "", &[]);
    h.hover_at(egui::pos2(2.0, 2.0));
    steps(&mut h, 3);
    assert!(h.query_by_label("More options").is_none());
    // and shows on the visual the keyboard is on
    let id = crate::visual_focus::id("chart");
    h.ctx.memory_mut(|m| m.request_focus(id));
    steps(&mut h, 3);
    let more = h.get_by_label("More options").rect();
    assert!(more.center().y < centre(&h, "chart").y);
}

/// Items by weekday number: a chart of Qty by Kind with a legend of `Part`, four points of six cells.
fn with_legend() -> Session {
    let mut s = Session::new();
    let m = "let Source = #table(type table [Kind = text, Part = text, Qty = number], {{\"A\", \"one\", 1}, {\"A\", \"two\", 2}, {\"B\", \"two\", 3}, {\"C\", \"one\", 4}}) in Source";
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Stock"}));
    run(&mut s, "table.import", json!({"name": "Items", "m": m}));
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "clusteredColumnChart", "x": 40, "y": 60, "width": 500, "height": 280,
               "fields": [{"role": "Category", "field": "Items[Kind]"}, {"role": "Series", "field": "Items[Part]"},
                          {"role": "Y", "field": "Sum(Items[Qty])"}]}),
    );
    s.report.as_mut().unwrap().pages[0].visuals[0].name = "chart".into();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn legend_table() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, with_legend)).with_sync_render();
    app.prefs.panes.data = false;
    app.open_path(Path::new("stock.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    wait(&mut h, "the page", |h| h.state().shown.is_some());
    let page = page(&h);
    let ctx = h.ctx.clone();
    crate::focus::enter(h.state_mut(), &page, "chart", true);
    ctx.request_repaint();
    wait(&mut h, "the table's rows", |h| !rows(h).is_empty());
    h
}

/// G46: the legend in columns, one a series; a value selects its row's point of its series, and a click on
/// the button again gives a row for each point.
#[test]
fn a_legend_is_laid_out_in_columns_when_asked() {
    let mut h = legend_table();
    assert_eq!(rows(&h).len(), 4, "a row for each point");
    h.get_by_label("One column per series").click();
    steps(&mut h, 4);
    let said: Vec<String> = rows(&h).into_iter().map(|r| r.0).collect();
    assert_eq!(
        said.len(),
        3,
        "a row for each category: {said:?} ({})",
        h.state().status
    );
    let row_a = said.iter().find(|r| r.starts_with("Kind: A")).unwrap();
    assert!(
        row_a.contains("one: 1.00") && row_a.contains("two: 2.00"),
        "{row_a}"
    );
    // the value of B under "two", as the renderer drew it
    let at = {
        let pl = h.state().placed.unwrap();
        let img = h.state().shown.as_ref().unwrap().1.as_ref().unwrap();
        let hit = img
            .hits
            .iter()
            .find(|x| x.visual == TABLE_VISUAL && x.cell.as_ref().is_some_and(|c| c.text == "3.00"))
            .expect("the value is drawn");
        let (x, y, w, hh) = hit.shape.bounds();
        pl.rect.min + egui::vec2(x + w / 2.0, y + hh / 2.0) * pl.zoom
    };
    click(&mut h, at);
    steps(&mut h, 4);
    assert_eq!(points(&h), [json!([{"c": 0, "v": "B"}, {"c": 1, "v": "two"}])]);
    // a series' header sorts by the whole of the measure
    head(&h, "two").click();
    steps(&mut h, 4);
    assert_eq!(sort(&h), [("Sum(Items[Qty])".to_string(), true)]);
    h.get_by_label("One column per series").click();
    steps(&mut h, 4);
    assert_eq!(rows(&h).len(), 4);
}

/// G46: a right click on a row, or Shift+F10, opens the menu of the row's point.
#[test]
fn a_row_has_the_menu_of_its_point() {
    let mut h = as_table(6);
    let r = h.get_by_role_and_label(Role::Row, &words(2)).rect();
    let at = egui::pos2(r.min.x + 20.0, r.center().y);
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    steps(&mut h, 4);
    assert_eq!(h.state().cmd.point, Some(point(2)));
    // the items of a data point, and those of a table's cell
    h.get_by_label("Exclude");
    h.get_by_label("Copy value").click();
    steps(&mut h, 3);
    assert_eq!(h.state().status, "Copied");
    // from the keyboard, on another row
    h.get_by_role_and_label(Role::Row, &words(2)).focus();
    steps(&mut h, 2);
    h.key_press(Key::ArrowDown);
    wait(&mut h, "the row after", |h| rows_on(h) == Some(words(3)));
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    steps(&mut h, 4);
    assert_eq!(h.state().cmd.point, Some(point(3)));
    h.get_by_label("Exclude");
}

/// G46: in focus mode the visual's points are reached from the keyboard; Escape leaves them, then the mode.
#[test]
fn the_points_of_a_visual_in_focus_mode_are_reached_from_the_keyboard() {
    let mut h = app(6);
    let page = page(&h);
    crate::focus::enter(h.state_mut(), &page, "chart", false);
    steps(&mut h, 4);
    h.key_press_modifiers(Modifiers::COMMAND, Key::ArrowRight);
    steps(&mut h, 2);
    h.key_press(Key::ArrowRight);
    steps(&mut h, 2);
    let ctx = h.ctx.clone();
    assert_eq!(crate::point_keys::focus(&ctx), Some(("chart".to_string(), 1)));
    h.key_press(Key::Enter);
    steps(&mut h, 4);
    assert_eq!(points(&h).len(), 1);
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(points(&h).is_empty() && crate::focus::current(h.state()).is_some());
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(crate::focus::current(h.state()).is_none());
}

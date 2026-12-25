//! The Data view on an engine session (`data_view.rs`, ROADMAP M11.17): the view switch, the
//! grid paged from `table.rows` and scrolled, sort and filter from a header's menu, the Column
//! tools' pickers running `column.set`, New column and New measure on the formula bar, copy as
//! TSV, a query preview from the Data pane and from Home, See records from a data point, and the
//! same frames in both shells.

use std::path::Path;

use bicraft_engine::Session;
use bicraft_render::fallback::stand_in_each;
use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Event, FontData, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::frame;
use crate::App;
use crate::app::Tab;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// Rows of the Sales table.
const ROWS: usize = 3_000;

/// Sales(Id, Name, Amount, Double = Sales[Amount] * 2) of [`ROWS`] rows made by M; a query
/// `Small`; a column chart of [Total] by Sales[Name].
fn session() -> Session {
    let mut s = Session::new();
    let sales = format!(
        "let n = List.Numbers(1, {ROWS}), t = Table.FromColumns({{n, List.Transform(n, each \"Item \" & \
         Text.From(Number.Mod(_, 7))), List.Transform(n, each Number.Mod(_ * 37, 1000))}}, {{\"Id\", \"Name\", \
         \"Amount\"}}) in t"
    );
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Id", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Name", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Double", "data_type": "double", "expression": "Sales[Amount] * 2"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "expression.add",
            json!({"name": "Small", "expression": "#table({\"A\", \"B\"}, {{1, \"x\"}, {2, \"y\"}})"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "clusteredColumnChart", "x": 40, "y": 40, "width": 600, "height": 400,
                "fields": [{"role": "Category", "field": "Sales[Name]"}, {"role": "Y", "field": "[Total]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn open(caps: Caps) -> Harness<'static, App> {
    open_with(caps, session)
}

fn open_with(caps: Caps, make: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(caps, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 860.0))
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    h
}

/// Steps until `done` holds (the engine answers at once; the window needs a few frames).
fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..200 {
        h.step();
        if done(h.state()) {
            h.step();
            return;
        }
    }
    panic!(
        "never: {what} (error {:?}, view {:?}, status {:?}, sent {:?})",
        h.state().error,
        h.state().cmd.data.error,
        h.state().status,
        h.state()
            .sent
            .iter()
            .rev()
            .take(3)
            .map(|c| c.id)
            .collect::<Vec<_>>()
    );
}

/// Opens the Data view from the view rail and waits for the first page.
fn data_view(h: &mut Harness<'_, App>) {
    h.get_by_label("Data view").click();
    until(h, "the first page", |a| {
        a.tab == Tab::Data && a.cmd.data.row_count.is_some()
    });
}

fn last_params(h: &Harness<'_, App>, id: &str) -> Value {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
        .unwrap_or(Value::Null)
}

fn cell(h: &Harness<'_, App>, r: usize, c: usize) -> Value {
    h.state().cmd.data.cell(r, c).cloned().unwrap_or(Value::Null)
}

#[test]
fn the_data_view_pages_a_table_as_it_scrolls() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    let dv = &h.state().cmd.data;
    assert_eq!(dv.table.as_deref(), Some("Sales"));
    assert_eq!(dv.row_count, Some(ROWS));
    let names: Vec<&str> = dv.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Id", "Name", "Amount", "Double"]);
    assert!(dv.columns[3].calculated);
    // the headers and the first rows, the calculated column computed
    for label in ["Id", "Name", "Amount", "Double", "Sort and filter Name"] {
        h.get_by_label(label);
    }
    assert_eq!(cell(&h, 0, 0), json!(1));
    assert_eq!(cell(&h, 0, 3), json!(74));
    // only one page was asked for
    let pages: Vec<Value> = h
        .state()
        .sent
        .iter()
        .filter(|c| c.id == "table.rows")
        .map(|c| c.params.clone())
        .collect();
    assert_eq!(pages.len(), 1, "{pages:?}");
    assert_eq!(pages[0]["limit"], json!(crate::data_view::PAGE));
    // the status bar has the row count
    let status = crate::data_view::status(h.state()).unwrap();
    assert!(status.contains("3,000 rows"), "{status}");
    // scrolled far down, the pages there are read, not the ones between
    let grid = h.get_by_label("Id").rect().center() + egui::vec2(0.0, 200.0);
    h.hover_at(grid);
    for _ in 0..30 {
        h.event(Event::MouseWheel {
            source: egui::MouseWheelSource::Wheel,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            modifiers: Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        });
        h.step();
    }
    until(&mut h, "the rows scrolled to", |a| {
        let v = &a.cmd.data.visible;
        v.start > 1_000 && a.cmd.data.cell(v.start, 0).is_some()
    });
    let start = h.state().cmd.data.visible.start;
    assert_eq!(cell(&h, start, 0), json!(start + 1));
    let asked = h.state().sent.iter().filter(|c| c.id == "table.rows").count();
    assert!(asked < ROWS / crate::data_view::PAGE, "{asked} pages asked");
}

#[test]
fn a_headers_menu_sorts_and_filters_the_view() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    let rev = h.state().loaded.as_ref().unwrap().snap["revision"].clone();
    h.get_by_label("Sort and filter Name").click();
    steps(&mut h, 3);
    h.get_by_label("Sort descending").click();
    until(&mut h, "the sorted page", |a| {
        a.cmd.data.sort.is_some() && a.cmd.data.cell(0, 1).is_some()
    });
    assert_eq!(
        last_params(&h, "table.rows")["sort"],
        json!({"column": "Name", "descending": true})
    );
    assert_eq!(cell(&h, 0, 1), json!("Item 6"));
    assert_eq!(cell(&h, 0, 0), json!(6));
    // keep one value of Amount... of Name: untick all, tick Item 3, OK
    h.get_by_label("Sort and filter Name").click();
    until(&mut h, "the values", |a| a.cmd.data.values.is_some());
    assert_eq!(last_params(&h, "column.values")["column"], "Name");
    h.get_by_label("(Select all)").click();
    steps(&mut h, 2);
    h.get_by_label("Item 3").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    until(&mut h, "the filtered page", |a| {
        !a.cmd.data.filters.is_empty() && a.cmd.data.row_count.is_some_and(|n| n < ROWS)
    });
    let p = last_params(&h, "table.rows");
    assert_eq!(
        p["filter"],
        json!([{"column": "Name", "values": ["Item 3"]}]),
        "{p}"
    );
    assert_eq!(h.state().cmd.data.row_count, Some(ROWS.div_ceil(7)));
    assert_eq!(cell(&h, 0, 1), json!("Item 3"));
    // view state only: the model is unchanged
    assert_eq!(h.state().loaded.as_ref().unwrap().snap["revision"], rev);
    h.get_by_label("Clear sort and filters").click();
    until(&mut h, "every row again", |a| a.cmd.data.row_count == Some(ROWS));
}

/// Types `text` into the text box labelled `label`.
fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by_label(label).click();
    steps(h, 2);
    h.event(Event::Text(text.into()));
    steps(h, 2);
}

/// The header menu's Text filters and Number filters open the Custom filter window; its tests
/// go to `table.rows` (docs/gaps.md G49).
#[test]
fn a_headers_menu_has_text_and_number_filters() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    // Name: Text filters › Ends with…
    h.get_by_label("Sort and filter Name").click();
    steps(&mut h, 3);
    assert!(h.query_by_label("Number filters").is_none(), "a text column");
    h.get_by_label("Text filters").click();
    // the section opens with an animation
    steps(&mut h, 20);
    h.get_by_label("Ends with…").click();
    steps(&mut h, 3);
    assert!(h.state().cmd.data.menu.is_none(), "the menu closes");
    assert!(h.query_by_label("Custom filter").is_some(), "the window");
    type_into(&mut h, "First test: value", "3");
    h.get_by_label("OK").click();
    until(&mut h, "the filtered page", |a| {
        a.cmd.data.custom.is_none() && a.cmd.data.row_count.is_some_and(|n| n < ROWS)
    });
    let p = last_params(&h, "table.rows");
    assert_eq!(
        p["filter"],
        json!([{"column": "Name", "op": "ends_with", "value": "3"}]),
        "{p}"
    );
    assert_eq!(h.state().cmd.data.row_count, Some(ROWS.div_ceil(7)));
    // Amount: Number filters › Between… (two tests with And), then Or
    h.get_by_label("Sort and filter Amount").click();
    steps(&mut h, 3);
    h.get_by_label("Number filters").click();
    steps(&mut h, 20);
    h.get_by_label("Between…").click();
    steps(&mut h, 3);
    type_into(&mut h, "First test: value", "100");
    type_into(&mut h, "Second test: value", "199,5");
    h.get_by_label("OK").click();
    until(&mut h, "both filters", |a| {
        a.cmd.data.custom.is_none() && a.cmd.data.filters.len() == 2
    });
    let p = last_params(&h, "table.rows");
    assert_eq!(
        p["filter"],
        json!([
            {"column": "Amount", "op": ">=", "value": 100.0},
            {"column": "Amount", "op": "<=", "value": 199.5},
            {"column": "Name", "op": "ends_with", "value": "3"},
        ]),
        "{p}"
    );
    until(&mut h, "the rows", |a| a.cmd.data.cell(0, 2).is_some());
    let a = cell(&h, 0, 2).as_f64().unwrap();
    assert!((100.0..=199.5).contains(&a), "{a}");
    // the same column again: the window opens on the filter set, Or this time
    h.get_by_label("Sort and filter Amount").click();
    steps(&mut h, 3);
    // the section stays open as it was left
    assert!(h.query_by_label("Custom filter…").is_some());
    h.get_by_label("Custom filter…").click();
    steps(&mut h, 3);
    let c = h.state().cmd.data.custom.clone().unwrap();
    assert_eq!(c.first, (">=".to_string(), "100".to_string()));
    assert_eq!(c.second, ("<=".to_string(), "199.5".to_string()));
    h.get_by_label("Or").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    until(&mut h, "the Or filter", |a| a.cmd.data.custom.is_none());
    steps(&mut h, 3);
    let p = last_params(&h, "table.rows");
    assert_eq!(
        p["filter"][0],
        json!({"column": "Amount", "any": [{"op": ">=", "value": 100.0}, {"op": "<=", "value": 199.5}]}),
        "{p}"
    );
    // Cancel changes nothing; Clear sort and filters clears every filter
    h.get_by_label("Sort and filter Name").click();
    steps(&mut h, 3);
    h.get_by_label("Contains…").click();
    steps(&mut h, 3);
    h.get_by_label("Cancel").click();
    steps(&mut h, 3);
    assert!(h.state().cmd.data.custom.is_none());
    assert_eq!(h.state().cmd.data.filters.len(), 2);
    h.get_by_label("Clear sort and filters").click();
    until(&mut h, "every row again", |a| a.cmd.data.row_count == Some(ROWS));
}

#[test]
fn the_column_tools_run_column_set_and_the_formula_bar() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    h.get_by_label("Amount").click();
    steps(&mut h, 3);
    assert_eq!(h.state().cmd.data.column.as_deref(), Some("Amount"));
    assert_eq!(h.state().ribbon_tab, RTab::Table);
    // Data category: City
    combo(&h, "Data category").click();
    steps(&mut h, 2);
    h.get_by_label("City").click();
    until(&mut h, "the category", |a| {
        a.cmd
            .data
            .columns
            .iter()
            .any(|c| c.name == "Amount" && c.data_category.as_deref() == Some("City"))
    });
    let p = last_params(&h, "column.set");
    assert_eq!(
        p,
        json!({"table": "Sales", "name": "Amount", "data_category": "City"})
    );
    // Format: thousands
    combo(&h, "Format").click();
    steps(&mut h, 2);
    h.get_by_label("Thousands (#,0)").click();
    until(&mut h, "the format", |a| {
        a.cmd
            .data
            .columns
            .iter()
            .any(|c| c.name == "Amount" && c.format_string.as_deref() == Some("#,0"))
    });
    // Summarization: average
    combo(&h, "Summarization").click();
    steps(&mut h, 2);
    h.get_by_label("Average").click();
    until(&mut h, "the summarization", |a| {
        a.cmd
            .data
            .columns
            .iter()
            .any(|c| c.name == "Amount" && c.summarize_by.as_deref() == Some("average"))
    });
    // a calculated column goes on the formula bar
    h.get_by_label("Double").click();
    until(&mut h, "the bar", |a| {
        a.formula
            .target
            .as_ref()
            .is_some_and(|t| t.name == "Double" && !t.new)
    });
    // New column: on the bar, committed with column.add (its type from the expression)
    h.get_by_label("New column").click();
    steps(&mut h, 3);
    let t = h.state().formula.target.clone().unwrap();
    assert!(
        t.new && t.kind == crate::formula::Kind::Column && t.table == "Sales",
        "{t:?}"
    );
    h.state_mut().formula.text = "Triple = Sales[Amount] * 3".into();
    assert!(crate::formula::commit(h.state_mut()));
    until(&mut h, "the new column", |a| {
        a.cmd.data.columns.iter().any(|c| c.name == "Triple")
    });
    assert_eq!(
        last_params(&h, "column.add"),
        json!({"table": "Sales", "name": "Triple", "expression": "Sales[Amount] * 3", "force": true})
    );
    let triple = h
        .state()
        .cmd
        .data
        .columns
        .iter()
        .position(|c| c.name == "Triple")
        .unwrap();
    assert_eq!(h.state().cmd.data.columns[triple].data_type, "double");
    assert_eq!(cell(&h, 0, triple), json!(111));
    // New measure: on the bar, in the table shown
    h.get_by_label("Triple").click();
    steps(&mut h, 3);
    h.get_by_label("New measure").click();
    steps(&mut h, 3);
    let t = h.state().formula.target.clone().unwrap();
    assert!(
        t.new && t.kind == crate::formula::Kind::Measure && t.table == "Sales",
        "{t:?}"
    );
}

#[test]
fn cells_are_copied_as_tab_separated_text() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    {
        let dv = &mut h.state_mut().cmd.data;
        dv.sel = Some(((0, 0), (2, 1)));
    }
    let (tsv, missing) = h.state().cmd.data.tsv();
    assert_eq!(tsv, "Id\tName\n1\tItem 1\n2\tItem 2\n3\tItem 3");
    assert_eq!(missing, 0);
    // a click selects a cell, Shift+click extends, Ctrl+C copies
    h.state_mut().cmd.data.sel = None;
    let first = h.get_by_label("Id").rect();
    let at = |row: usize| Pos2::new(first.center().x, first.max.y + 22.0 * row as f32 + 11.0);
    click_at(&mut h, at(0), Modifiers::NONE);
    click_at(&mut h, at(1), Modifiers::SHIFT);
    assert_eq!(h.state().cmd.data.sel, Some(((0, 0), (1, 0))));
    h.event(Event::Copy);
    steps(&mut h, 2);
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    assert!(h.state().status.contains("Copied"), "{}", h.state().status);
    if let Some(t) = copied {
        assert_eq!(t, "Id\n1\n2");
    }
}

/// The grid from the keyboard: the arrows move the cell and the focus with it, past the rows
/// shown too, Shift extends the selection, Ctrl+C copies it, and the live region says the cell.
#[test]
fn the_arrows_walk_the_grid() {
    use egui::Key as K;
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    h.get_by_role_and_label(egui::Role::Row, "1").focus();
    h.state_mut().keyboard.keyboard = true;
    steps(&mut h, 2);
    let end = |h: &Harness<'_, App>| h.state().cmd.data.sel.map(|(_, e)| e);
    assert_eq!(end(&h), Some((0, 0)));
    key(&mut h, K::ArrowRight, Modifiers::NONE);
    steps(&mut h, 2);
    assert_eq!(end(&h), Some((0, 1)));
    assert_eq!(h.state().status, "Name: Item 1");
    let shown = h.state().cmd.data.visible.end;
    for _ in 0..shown + 5 {
        key(&mut h, K::ArrowDown, Modifiers::NONE);
        steps(&mut h, 3);
    }
    assert_eq!(end(&h), Some((shown + 5, 1)), "past the rows first shown");
    assert!(h.state().cmd.data.visible.contains(&(shown + 5)));
    key(&mut h, K::ArrowUp, Modifiers::SHIFT);
    steps(&mut h, 3);
    let r = shown + 5;
    assert_eq!(h.state().cmd.data.sel, Some(((r, 1), (r - 1, 1))));
    h.state_mut().status.clear();
    h.event(Event::Copy);
    steps(&mut h, 1);
    assert!(h.state().status.contains("Copied"), "{}", h.state().status);
}

fn click_at(h: &mut Harness<'_, App>, pos: Pos2, modifiers: Modifiers) {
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
}

#[test]
fn a_query_preview_shows_in_the_grid() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    h.get_by_label("Small, preview the query").click();
    until(&mut h, "the preview", |a| a.cmd.data.stat.is_some());
    let s = h.state().cmd.data.stat.clone().unwrap();
    assert!(s.title.contains("Small"), "{}", s.title);
    assert_eq!(
        s.rows,
        vec![vec![json!(1), json!("x")], vec![json!(2), json!("y")]]
    );
    assert_eq!(last_params(&h, "query.preview"), json!({"name": "Small"}));
    // nothing changed in the model
    assert!(
        !h.state().loaded.as_ref().unwrap().snap["dirty"]["model"]
            .as_bool()
            .unwrap()
    );
    h.get_by_label("Close").click();
    until(&mut h, "the table again", |a| {
        a.cmd.data.stat.is_none() && a.cmd.data.row_count.is_some()
    });
    // Preview query from the palette (G127: the Data pane's click is its button): the view and
    // the pane to pick from
    h.state_mut().show_tab(Tab::Report);
    steps(&mut h, 2);
    crate::palette::choose(h.state_mut(), "query.preview", false);
    steps(&mut h, 3);
    assert_eq!(h.state().tab, Tab::Data);
    assert!(h.state().status.contains("Pick a query"), "{}", h.state().status);
}

/// Opens the shop, right-clicks its chart's first bar and returns the harness and that point.
fn right_click_a_point() -> (Harness<'static, App>, Value) {
    let mut h = open(Caps::DESKTOP);
    let point = right_click(&mut h, &|_| true);
    (h, point)
}

/// Right-clicks the first data point `pick` accepts and returns that point.
fn right_click(h: &mut Harness<'static, App>, pick: &dyn Fn(&Value) -> bool) -> Value {
    let wanted = |a: &Value| a["action"] == "select" && !a["point"].is_null() && pick(&a["point"]);
    until(h, "the chart's data", |a| {
        a.shown.as_ref().is_some_and(|(_, img)| {
            img.as_ref().is_ok_and(|i| {
                i.hits
                    .iter()
                    .any(|x| x.action_for(false).is_some_and(|a| wanted(&a)))
            })
        })
    });
    // the screen position of the first bar
    let (pos, point) = {
        let app = h.state();
        let placed = app.placed.unwrap();
        let (_, img) = app.shown.as_ref().unwrap();
        let hit = img
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|x| x.action_for(false).is_some_and(|a| wanted(&a)))
            .unwrap();
        let (x, y, w, hh) = hit.shape.bounds();
        (
            Pos2::new(
                placed.rect.min.x + (x + w / 2.0) * placed.zoom,
                placed.rect.min.y + (y + hh / 2.0) * placed.zoom,
            ),
            hit.action_for(false).unwrap()["point"].clone(),
        )
    };
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 2);
    assert_eq!(h.state().cmd.point.as_ref(), Some(&point));
    point
}

#[test]
fn see_records_shows_the_rows_behind_a_data_point() {
    let (mut h, point) = right_click_a_point();
    h.get_by_label("See records").click();
    until(&mut h, "the records", |a| a.cmd.data.stat.is_some());
    assert_eq!(h.state().tab, Tab::Data);
    let p = last_params(&h, "visual.records");
    assert_eq!(p["point"], point);
    // the bar's own value column, which the records follow (G49)
    assert!(p["measure"].is_u64(), "{p}");
    let s = h.state().cmd.data.stat.clone().unwrap();
    let category = point[0]["v"].as_str().unwrap().to_string();
    assert!(!s.rows.is_empty());
    let name = s.columns.iter().position(|c| c.name == "Name").unwrap();
    assert!(s.rows.iter().all(|r| r[name] == json!(category)), "{category}");
    let k: usize = category.trim_start_matches("Item ").parse().unwrap();
    assert_eq!(s.rows.len(), (1..=ROWS).filter(|n| n % 7 == k).count());
    assert!(s.note.contains("no other filter applies"), "{}", s.note);
}

/// See records' rows (a grid read once) sort from a header's menu, over the rows read and
/// without a request; Clear sort shows them in the order they were read (docs/gaps.md G49).
#[test]
fn see_records_rows_sort_from_a_headers_menu() {
    let (mut h, _) = right_click_a_point();
    h.get_by_label("See records").click();
    until(&mut h, "the records", |a| a.cmd.data.stat.is_some());
    steps(&mut h, 2);
    let amount = |h: &Harness<'_, App>| -> Vec<f64> {
        let dv = &h.state().cmd.data;
        let c = dv.cols().iter().position(|c| c.name == "Amount").unwrap();
        (0..dv.rows().unwrap())
            .map(|r| dv.cell(r, c).and_then(Value::as_f64).unwrap())
            .collect()
    };
    let read = amount(&h);
    let reads = |h: &Harness<'_, App>| {
        h.state()
            .sent
            .iter()
            .filter(|c| ["visual.records", "table.rows"].contains(&c.id))
            .count()
    };
    let calls = reads(&h);
    let sort = |h: &mut Harness<'_, App>, button: &str| {
        h.get_by_label("Sort Amount").click();
        steps(h, 2);
        h.get_by_label(button).click();
        steps(h, 2);
    };
    sort(&mut h, "Sort descending");
    let down = amount(&h);
    assert!(down.windows(2).all(|w| w[0] >= w[1]), "not descending");
    assert_ne!(down, read, "the rows did not move");
    sort(&mut h, "Sort ascending");
    let up = amount(&h);
    assert!(up.windows(2).all(|w| w[0] <= w[1]), "not ascending");
    sort(&mut h, "Clear sort");
    assert_eq!(amount(&h), read);
    assert_eq!(reads(&h), calls, "a sort sent a request");
}

/// The rows the app holds are sorted by the engine's order of texts, in the model's language, as
/// the Data view of the same values is.
#[test]
fn a_previews_texts_sort_in_the_models_language() {
    fn turkish() -> Session {
        let mut s = session();
        let words =
            "#table({\"W\"}, {{\"ilik\"}, {\"\u{131}\u{15f}\u{131}k\"}, {\"ILIK\"}, {\"zil\"}, {\"çay\"}})";
        s.execute("model.set", &json!({"culture": "tr-TR"})).unwrap();
        s.execute("expression.add", &json!({"name": "Words", "expression": words}))
            .unwrap();
        s
    }
    let mut h = open_with(Caps::DESKTOP, turkish);
    data_view(&mut h);
    h.get_by_label("Words, preview the query").click();
    until(&mut h, "the preview", |a| a.cmd.data.stat.is_some());
    steps(&mut h, 2);
    crate::data_view::set_sort(h.state_mut(), Some(("W".into(), false)));
    let dv = &h.state().cmd.data;
    let got: Vec<&str> = (0..5).filter_map(|r| dv.cell(r, 0)?.as_str()).collect();
    assert_eq!(got, ["çay", "ILIK", "ışık", "ilik", "zil"]);
}

/// A preview of more rows than were read sorts over the whole source: a header's sort reads
/// the source's first rows in that order (`sort`), Clear sort its first rows again (docs/gaps.md
/// G49).
#[test]
fn a_cut_preview_sorts_over_the_whole_source() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    crate::data_view::preview(h.state_mut(), json!({"name": "Sales", "limit": 2}));
    until(&mut h, "the preview", |a| a.cmd.data.stat.is_some());
    steps(&mut h, 2);
    let ids = |h: &Harness<'_, App>| -> Vec<f64> {
        let dv = &h.state().cmd.data;
        let c = dv.cols().iter().position(|c| c.name == "Id").unwrap();
        (0..dv.rows().unwrap())
            .map(|r| dv.cell(r, c).and_then(Value::as_f64).unwrap())
            .collect()
    };
    let read = ids(&h);
    assert!(h.state().cmd.data.stat.as_ref().unwrap().truncated);
    let sort = |h: &mut Harness<'_, App>, button: &str| {
        h.get_by_label("Sort Id").click();
        steps(h, 2);
        h.get_by_label(button).click();
        until(h, "the sorted preview", |a| a.cmd.data.stat.is_some());
        steps(h, 2);
    };
    sort(&mut h, "Sort descending");
    let p = last_params(&h, "query.preview");
    assert_eq!(p["sort"], json!({"column": "Id", "descending": true}), "{p}");
    let down = ids(&h);
    assert_eq!(down.len(), read.len());
    // the source's largest ids, none of which was among the rows read first
    assert!(down.windows(2).all(|w| w[0] >= w[1]), "not descending");
    assert!(
        down.iter().all(|x| read.iter().all(|r| x > r)),
        "{down:?} {read:?}"
    );
    sort(&mut h, "Clear sort");
    assert!(last_params(&h, "query.preview").get("sort").is_none());
    assert_eq!(ids(&h), read);
}

/// The desktop's and the browser's shells draw the same Data view: grid, menu, Column tools.
#[test]
fn the_data_view_draws_the_same_in_both_shells() {
    let mut desktop = open(Caps::DESKTOP);
    let mut browser = open(Caps::BROWSER);
    for h in [&mut desktop, &mut browser] {
        // the Data view without a frame of Home, whose buttons differ by shell (Open, Connect,
        // Quit) and would fill the font atlas in another order
        h.state_mut().show_tab(Tab::Data);
        h.state_mut().ribbon_tab = RTab::Analyze;
        until(h, "the first page", |a| a.cmd.data.row_count.is_some());
        h.get_by_label("Amount").click();
        // the Column tools
        h.state_mut().select_ribbon_tab(RTab::Table);
        steps(h, 4);
    }
    let (a, b) = (frame(&desktop), frame(&browser));
    assert!(!a.0.is_empty());
    assert!(a.0 == b.0, "the meshes differ");
    assert!(a.1 == b.1, "the font atlases differ");
    for h in [&mut desktop, &mut browser] {
        h.get_by_label("Sort and filter Name").click();
        until(h, "the values", |a| a.cmd.data.values.is_some());
        steps(h, 2);
    }
    let (a, b) = (frame(&desktop), frame(&browser));
    assert!(a.0 == b.0, "the meshes differ with the menu open");
}

/// A reader sees the rows and the menus, but the Column tools are greyed.
#[test]
fn a_reader_reads_but_does_not_edit() {
    let mut h = open(Caps::DESKTOP);
    h.state_mut().access = Some("reader".into());
    data_view(&mut h);
    h.get_by_label("Amount").click();
    steps(&mut h, 3);
    let n = combo(&h, "Data category");
    assert!(
        n.accesskit_node().is_disabled(),
        "the picker is enabled for a reader"
    );
    assert_eq!(crate::ribbon::state(h.state(), "table.rows"), Ok(()));
}

/// A Column tools picker: the node of that name right of its label.
fn combo<'a>(h: &'a Harness<'_, App>, label: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_label(label)
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap()
}

/// Every shape of the last frame, groups flattened.
fn shapes(h: &Harness<'_, App>) -> Vec<egui::Shape> {
    fn flat(s: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| flat(s, out)),
            s => out.push(s.clone()),
        }
    }
    let mut out = Vec::new();
    for c in &h.output().shapes {
        flat(&c.shape, &mut out);
    }
    out
}

/// The grid is drawn as Desktop's: on the report surface (`card`, light and dark) without
/// stripes, with a line under every row and between every column, the numbers in `text` (they
/// were in `accent_text`, unreadable in dark); the header stays on `chrome`.
#[test]
fn the_grid_is_white_with_row_and_column_lines() {
    for b in [crate::theme::Brightness::Light, crate::theme::Brightness::Dark] {
        let mut h = open(Caps::DESKTOP);
        h.state_mut().set_theme(b);
        data_view(&mut h);
        steps(&mut h, 2);
        let t = crate::theme::Tokens::of(b);
        let head = h.get_by_label("Id").rect();
        let shapes = shapes(&h);
        // the second row's cell under Id: the topmost fill there is the surface, not a stripe
        let p = egui::pos2(head.center().x, head.max.y + crate::data_view::ROW_H * 1.5);
        let fill = shapes
            .iter()
            .rev()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if r.rect.contains(p) && r.fill.a() > 0 => Some(r.fill),
                _ => None,
            })
            .unwrap();
        assert_eq!(fill, t.card, "{b:?}: the grid's background");
        // the numbers read on it: drawn in `text`, as the other cells
        let num = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(x) if x.galley.text() == "2" && x.pos.y > head.max.y => {
                    x.galley.job.sections.first().map(|s| s.format.color)
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(num, t.text, "{b:?}: the numbers' colour");
        let lines = |vertical: bool| {
            shapes
                .iter()
                .filter(|s| match s {
                    egui::Shape::LineSegment {
                        points: [a, c],
                        stroke,
                    } => {
                        let below = a.y.min(c.y) >= head.max.y - 0.5;
                        let across = a.x.min(c.x) <= p.x && a.x.max(c.x) >= p.x;
                        stroke.color == t.separator
                            && below
                            && if vertical {
                                a.x == c.x
                            } else {
                                a.y == c.y && across
                            }
                    }
                    _ => false,
                })
                .count()
        };
        assert!(lines(false) >= 10, "{b:?}: {} row lines", lines(false));
        assert!(lines(true) >= 4 * 10, "{b:?}: {} column lines", lines(true));
    }
}

/// A long error wraps in a banner of bounded height above the Data view, which lays out below
/// it: neither the Data pane's title nor the grid's header is covered.
#[test]
fn the_error_banner_wraps_and_does_not_cover_the_data_view() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    let msg: String = (0..40).map(|i| format!("word{i} ")).collect::<String>() + "end";
    h.state_mut().error = Some(msg.clone());
    steps(&mut h, 3);
    let banner = h.get_by_label(msg.as_str()).rect();
    assert!(banner.max.x <= 1400.0, "{banner:?}");
    assert!(banner.height() > 30.0, "the message is on one line: {banner:?}");
    let title = h
        .get_all_by_label("Data")
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap()
        .rect();
    let head = h.get_by_label("Id").rect();
    assert!(
        title.min.y >= banner.max.y,
        "the Data title {title:?} under the banner {banner:?}"
    );
    assert!(
        head.min.y >= banner.max.y,
        "the header {head:?} under the banner {banner:?}"
    );
    // a very long message scrolls inside the banner instead of pushing the view off the window
    let long: String = (0..2000).map(|i| format!("w{i} ")).collect();
    h.state_mut().error = Some(long);
    steps(&mut h, 3);
    let head = h.get_by_label("Id").rect();
    assert!(head.min.y < 400.0, "the banner grew to {head:?}");
}

/// Analyze this point (G62) sends the right-clicked point and shows the ranked fields in the
/// answer window.
#[test]
fn analyze_runs_on_the_right_clicked_point() {
    let (mut h, point) = right_click_a_point();
    h.get_by_label("Analyze this point").click();
    until(&mut h, "the analysis", |a| {
        matches!(&a.cmd.result, Some(("visual.analyze", Some(_))))
    });
    assert_eq!(last_params(&h, "visual.analyze")["point"], point);
    let Some((_, Some(Ok(v)))) = h.state().cmd.result.clone() else {
        panic!("no answer: {:?}", h.state().cmd.result);
    };
    // a categorical axis: where the distribution differs; every candidate listed or skipped
    assert_eq!(v["kind"], "distribution", "{v}");
    assert!(v["candidates"].is_array() && v["skipped"].is_array(), "{v}");
}

/// A line chart of Sales[Total] over twelve days, day 7 a spike, Find anomalies on.
fn spike_session() -> Session {
    let mut s = Session::new();
    let sales = "#table(type table [Day = Int64.Type, Amount = number], {{1, 100}, {2, 102}, {3, 99},                  {4, 101}, {5, 103}, {6, 100}, {7, 190}, {8, 98}, {9, 101}, {10, 102}, {11, 100}, {12, 99}})";
    for (id, p) in [
        ("model.new", json!({"name": "Spike"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Day", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": "lineChart", "x": 40, "y": 40, "width": 600, "height": 400,
                    "fields": [{"role": "Category", "field": "Sales[Day]"}, {"role": "Y", "field": "[Total]"}]}),
        )
        .unwrap();
    s.execute(
        "visual.analytics",
        &json!({"page": page, "visual": v["visual"], "lines": [{"kind": "anomaly_detection"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// Explain the anomaly (G56) shows on the right-clicked anomaly only, sends that point and shows
/// the ranked fields in the answer window.
#[test]
fn explain_the_anomaly_runs_on_the_right_clicked_anomaly() {
    let at = |day: i64| move |p: &Value| p[0]["v"].as_i64() == Some(day);
    // an ordinary point: no entry
    let mut h = open_with(Caps::DESKTOP, spike_session);
    right_click(&mut h, &at(3));
    assert!(h.query_by_label("Analyze this point").is_some());
    assert!(h.query_by_label("Explain the anomaly").is_none());
    // the spike: the entry, its point sent
    let mut h = open_with(Caps::DESKTOP, spike_session);
    let point = right_click(&mut h, &at(7));
    h.get_by_label("Explain the anomaly").click();
    until(&mut h, "the explanation", |a| {
        matches!(&a.cmd.result, Some(("visual.explain_anomaly", Some(_))))
    });
    assert_eq!(last_params(&h, "visual.explain_anomaly")["point"], point);
    let Some((_, Some(Ok(v)))) = h.state().cmd.result.clone() else {
        panic!("no answer: {:?}", h.state().cmd.result);
    };
    assert_eq!(v["anomaly"]["at"], 7, "{v}");
    assert!(v["candidates"].is_array() && v["skipped"].is_array(), "{v}");
}

/// The visuals of the snapshot's pages.
fn visual_count(a: &App) -> usize {
    a.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/pages").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .map(|p| p["visuals"].as_array().map_or(0, Vec::len))
        .sum()
}

/// Add the explanation as a visual (G62) sends the right-clicked point; the engine adds the
/// visual, which the next snapshot shows.
#[test]
fn add_the_explanation_runs_on_the_right_clicked_point() {
    // the shop with a two-value column, an explanation a visual can show
    fn with_parity() -> Session {
        let mut s = session();
        s.execute(
            "column.add",
            &json!({"table": "Sales", "name": "Parity", "data_type": "string",
                    "expression": "IF(MOD(Sales[Id], 2) = 0, \"Even\", \"Odd\")"}),
        )
        .unwrap();
        s.dirty = false;
        s
    }
    let mut h = open_with(Caps::DESKTOP, with_parity);
    let point = right_click(&mut h, &|_| true);
    let before = visual_count(h.state());
    h.get_by_label("Add the explanation as a visual").click();
    until(&mut h, "the command sent", |a| {
        a.sent.iter().any(|c| c.id == "visual.add_analysis")
    });
    assert_eq!(last_params(&h, "visual.add_analysis")["point"], point);
    until(&mut h, "a new visual or an error", |a| {
        visual_count(a) > before || a.error.is_some()
    });
    assert_eq!(h.state().error, None);
    assert_eq!(visual_count(h.state()), before + 1);
}

/// A key press with `modifiers`.
fn key(h: &mut Harness<'_, App>, key: egui::Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            },
            modifiers,
        );
        h.step();
    }
}

/// The text the last frame put on the clipboard.
fn copied(h: &Harness<'_, App>) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

/// Clicks the menu item `label` and returns the text its frame put on the clipboard.
fn copy_with(h: &mut Harness<'_, App>, label: &str) -> String {
    h.get_by_label(label).click();
    h.step();
    let text = copied(h).unwrap_or_else(|| panic!("{label} copied nothing"));
    steps(h, 2);
    text
}

/// A right click on a column header selects the column and opens its menu: sort, Copy column,
/// Copy table, and the model's column commands run on that column (Delete column through its
/// form, filled with that column); Shift+F10 on the focused
/// header opens the same menu.
#[test]
fn a_headers_right_click_menu_sorts_copies_and_runs_the_column_commands() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Name")
        .click_secondary();
    steps(&mut h, 3);
    assert_eq!(
        h.state().cmd.data.column.as_deref(),
        Some("Name"),
        "the right click selects it"
    );
    h.get_by_label("Sort descending").click();
    until(&mut h, "the sorted page", |a| {
        a.cmd.data.sort.is_some() && a.cmd.data.cell(0, 1).is_some()
    });
    assert_eq!(h.state().cmd.data.sort, Some(("Name".to_string(), true)));
    assert_eq!(cell(&h, 0, 1), json!("Item 6"));
    // Copy column: the column's rows read, under its name
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Name")
        .click_secondary();
    steps(&mut h, 3);
    let text = copy_with(&mut h, "Copy column");
    let first = text.lines().take(2).collect::<Vec<_>>();
    assert_eq!(first, ["Name", "Item 6"], "{text:.80}");
    // the keyboard: Shift+F10 on the focused header, then Delete runs column.remove on it
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Amount")
        .focus();
    steps(&mut h, 2);
    key(&mut h, egui::Key::F10, Modifiers::SHIFT);
    steps(&mut h, 3);
    assert_eq!(h.state().cmd.data.column.as_deref(), Some("Amount"));
    let remove = crate::registry::find("column.remove")
        .unwrap()
        .text(crate::i18n::Lang::En);
    h.get_by_label(remove).click();
    steps(&mut h, 4);
    // its form, filled with the column right-clicked, confirms it (as the Model view's menu)
    h.get_by_label(super::form_verb(&h)).click();
    steps(&mut h, 4);
    let p = last_params(&h, "column.remove");
    assert_eq!(
        (p["table"].as_str(), p["name"].as_str()),
        (Some("Sales"), Some("Amount")),
        "{p}"
    );
}

/// Clear all filters, on any column's header, keeps the sort.
#[test]
fn a_headers_menu_clears_every_columns_filter() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    let of = |values: Vec<Value>| Some(crate::data_filter::ColFilter::Values(values));
    crate::data_view::set_filter(h.state_mut(), "Name", of(vec![json!("Item 3")]));
    crate::data_view::set_filter(h.state_mut(), "Amount", of(vec![json!(3)]));
    h.state_mut().cmd.data.sort = Some(("Name".into(), true));
    steps(&mut h, 3);
    // a column that is not filtered offers it too
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Id")
        .click_secondary();
    steps(&mut h, 3);
    assert!(h.query_by_label("Clear filter").is_none());
    h.get_by_label("Clear all filters").click();
    until(&mut h, "every row again", |a| a.cmd.data.row_count == Some(ROWS));
    assert!(h.state().cmd.data.filters.is_empty());
    assert_eq!(h.state().cmd.data.sort, Some(("Name".to_string(), true)));
}

/// A cell's right-click menu copies the selection or the whole table read.
#[test]
fn a_cells_menu_copies_the_table() {
    let mut h = open(Caps::DESKTOP);
    data_view(&mut h);
    let first = h.get_by_label("Id").rect();
    let at = Pos2::new(first.center().x, first.max.y + 11.0);
    super::backstage_tests::right_click(&mut h, at);
    steps(&mut h, 2);
    let text = copy_with(&mut h, "Copy table");
    let head = text.lines().take(2).collect::<Vec<_>>();
    assert_eq!(head.first(), Some(&"Id\tName\tAmount\tDouble"), "{text:.80}");
    assert!(
        head.get(1).is_some_and(|r| r.starts_with("1\tItem 1\t")),
        "{text:.80}"
    );
    assert!(text.lines().count() > 2, "every row read");
    assert_eq!(
        h.state().cmd.data.sel,
        Some(((0, 0), (0, 0))),
        "the selection is kept"
    );
}

/// [`session`] with a table and a matrix of [Total] (formatted `#,0.00`) by Sales[Name] beside
/// the chart.
fn tables_session() -> Session {
    let mut s = session();
    s.execute(
        "measure.set",
        &json!({"table": "Sales", "name": "Total", "format_string": "#,0.00"}),
    )
    .unwrap();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (vtype, x, role) in [("tableEx", 660, "Values"), ("pivotTable", 960, "Rows")] {
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": vtype, "x": x, "y": 40, "width": 280, "height": 300,
                    "fields": [{"role": role, "field": "Sales[Name]"}, {"role": "Values", "field": "[Total]"}]}),
        )
        .unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The name of the page's visual of type `vtype`.
fn visual_of(h: &Harness<'_, App>, vtype: &str) -> String {
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == vtype)
        .and_then(|v| v["name"].as_str())
        .unwrap()
        .to_string()
}

/// Right-clicks the first hit of `visual` holding a value (its select action names a measure)
/// and returns it.
fn right_click_value(h: &mut Harness<'static, App>, visual: &str) -> bicraft_render::hits::Hit {
    let wanted = |x: &bicraft_render::hits::Hit| {
        x.visual == visual && x.action_for(false).is_some_and(|a| a["measure"].is_u64())
    };
    until(h, "the value cells", |a| {
        a.shown
            .as_ref()
            .is_some_and(|(_, img)| img.as_ref().is_ok_and(|i| i.hits.iter().any(wanted)))
    });
    let (pos, hit) = {
        let app = h.state();
        let placed = app.placed.unwrap();
        let (_, img) = app.shown.as_ref().unwrap();
        let hit = img
            .as_ref()
            .unwrap()
            .hits
            .iter()
            .find(|x| wanted(x))
            .unwrap()
            .clone();
        let (x, y, w, hh) = hit.shape.bounds();
        (
            Pos2::new(
                placed.rect.min.x + (x + w / 2.0) * placed.zoom,
                placed.rect.min.y + (y + hh / 2.0) * placed.zoom,
            ),
            hit,
        )
    };
    super::backstage_tests::right_click(h, pos);
    steps(h, 2);
    hit
}

/// A value as Copy value copies it (G190): the number a `#,0.00` text shows, without its
/// formatting (`214,071.00` → `214071`).
fn plain(shown: &str) -> String {
    let n: f64 = shown
        .replace(',', "")
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {shown}"));
    n.to_string()
}

/// A table's value right-clicked: Copy value copies the cell's value without its formatting
/// (G190), Copy selection its row under the column names as the cells show it; a matrix's
/// value cell copies its value and its row member; the keyboard's focused point opens the same
/// menu with Shift+F10.
#[test]
fn a_table_and_a_matrix_value_menu_copies_the_value_and_the_selection() {
    let mut h = open_with(Caps::DESKTOP, tables_session);
    let table = visual_of(&h, "tableEx");
    let hit = right_click_value(&mut h, &table);
    let m = hit.action_for(false).unwrap()["measure"].as_u64().unwrap() as usize;
    let (name, total) = (hit.tip[0].1.clone(), hit.tip[m].1.clone());
    assert!(!total.is_empty() && total != name, "{:?}", hit.tip);
    assert!(
        total.contains(',') && total.ends_with(".00"),
        "formatted: {total}"
    );
    assert_eq!(copy_with(&mut h, "Copy value"), plain(&total));
    assert!(h.state().status.contains("Copied"), "{}", h.state().status);
    right_click_value(&mut h, &table);
    assert_eq!(
        copy_with(&mut h, "Copy selection"),
        format!("Name\tTotal\n{name}\t{total}")
    );
    // the chart's bars have no copy items
    let chart = visual_of(&h, "clusteredColumnChart");
    right_click_value(&mut h, &chart);
    h.get_by_label("See records");
    assert!(h.query_by_label("Copy value").is_none());
    key(&mut h, egui::Key::Escape, Modifiers::NONE);
    // a matrix's value cell
    let matrix = visual_of(&h, "pivotTable");
    let hit = right_click_value(&mut h, &matrix);
    let value = hit.tip.last().unwrap().1.clone();
    assert_eq!(copy_with(&mut h, "Copy value"), plain(&value));
    right_click_value(&mut h, &matrix);
    let sel = copy_with(&mut h, "Copy selection");
    assert!(
        sel.starts_with("Name\t") && sel.ends_with(&format!("\t{value}")),
        "{sel}"
    );
    // the keyboard: Ctrl+Right enters the table's points, the arrows reach a value, Shift+F10
    h.state_mut().cmd.visual = Some(crate::ribbon::VisualSel {
        page: h.state().page_names()[0].0.clone(),
        visual: table.clone(),
    });
    steps(&mut h, 3);
    key(&mut h, egui::Key::ArrowRight, Modifiers::COMMAND);
    let targets = crate::point_keys::targets(h.state(), &table);
    let at = targets
        .iter()
        .position(|t| t.action["measure"].is_u64())
        .expect("a value cell");
    for _ in 0..at {
        key(&mut h, egui::Key::ArrowRight, Modifiers::NONE);
    }
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((table.clone(), at)));
    key(&mut h, egui::Key::F10, Modifiers::SHIFT);
    steps(&mut h, 3);
    let total = targets[at]
        .tip
        .iter()
        .find(|(k, _)| k == "Total")
        .unwrap()
        .1
        .clone();
    assert_eq!(copy_with(&mut h, "Copy value"), plain(&total));
}

/// The hit of `visual`'s cell at (`row`, `col`) (`row` `None`: a header) once drawn, and the
/// screen point at its middle.
fn cell_hit(
    h: &mut Harness<'static, App>,
    visual: &str,
    row: Option<usize>,
    col: usize,
) -> (Pos2, bicraft_render::hits::Hit) {
    let wanted = |x: &bicraft_render::hits::Hit| {
        x.visual == visual && x.cell.as_ref().is_some_and(|c| c.row == row && c.col == col)
    };
    until(h, "the cell", |a| {
        a.shown
            .as_ref()
            .is_some_and(|(_, img)| img.as_ref().is_ok_and(|i| i.hits.iter().any(wanted)))
    });
    let app = h.state();
    let placed = app.placed.unwrap();
    let (_, img) = app.shown.as_ref().unwrap();
    let hit = img
        .as_ref()
        .unwrap()
        .hits
        .iter()
        .rev()
        .find(|x| wanted(x))
        .unwrap()
        .clone();
    let (x, y, w, hh) = hit.shape.bounds();
    (
        Pos2::new(
            placed.rect.min.x + (x + w / 2.0) * placed.zoom,
            placed.rect.min.y + (y + hh / 2.0) * placed.zoom,
        ),
        hit,
    )
}

/// Ctrl+C as the shells send it (their copy event): the text that frame put on the clipboard.
fn ctrl_c(h: &mut Harness<'_, App>) -> Option<String> {
    h.event(Event::Copy);
    h.step();
    let text = copied(h);
    steps(h, 2);
    text
}

/// The cells the accessibility tree names as selected, by their names.
fn selected_cells(h: &Harness<'_, App>) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter(|n| {
            let a = n.accesskit_node();
            a.role() == egui::accesskit::Role::Cell && a.is_selected() == Some(true)
        })
        .map(|n| n.accesskit_node().label().unwrap_or_default())
        .collect()
}

/// Copy value on a table's grouping cell copies the cell's text, and so on a matrix's row header
/// and column header (G190).
#[test]
fn copy_value_copies_a_grouping_cell_and_a_matrixs_headers() {
    let mut h = open_with(Caps::DESKTOP, tables_session);
    let table = visual_of(&h, "tableEx");
    let (pos, hit) = cell_hit(&mut h, &table, Some(1), 0);
    let name = hit.cell.unwrap().text;
    assert!(name.starts_with("Item "), "{name}");
    super::backstage_tests::right_click(&mut h, pos);
    steps(&mut h, 2);
    assert_eq!(copy_with(&mut h, "Copy value"), name);
    let matrix = visual_of(&h, "pivotTable");
    for (row, col) in [(Some(2), 0), (None, 1)] {
        let (pos, hit) = cell_hit(&mut h, &matrix, row, col);
        let text = hit.cell.unwrap().text;
        assert!(!text.is_empty());
        super::backstage_tests::right_click(&mut h, pos);
        steps(&mut h, 2);
        assert_eq!(copy_with(&mut h, "Copy value"), text, "{row:?} {col}");
    }
}

/// [`tables_session`] with the table tall enough to draw every row.
fn tall_table_session() -> Session {
    let mut s = tables_session();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let table = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .find(|v| v.visual_type.as_deref() == Some("tableEx"))
        .unwrap()
        .name
        .clone();
    s.execute(
        "visual.move",
        &json!({"page": page, "visuals": [{"visual": table, "height": 600}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// A click, Shift+click and Ctrl+click select a table's cells: outlined and named selected in
/// the accessibility tree; Ctrl+C and the menu's Copy selection copy them as tab-separated text,
/// under the headers when whole columns are selected; a change of the visual's data clears them
/// (G190).
#[test]
fn cells_selected_on_a_table_copy_as_tab_separated_text() {
    let mut h = open_with(Caps::DESKTOP, tall_table_session);
    let table = visual_of(&h, "tableEx");
    let text = |h: &mut Harness<'static, App>, r: usize, c: usize| {
        cell_hit(h, &table, Some(r), c).1.cell.unwrap().text
    };
    let (a, b, c, d) = (
        text(&mut h, 0, 0),
        text(&mut h, 0, 1),
        text(&mut h, 1, 0),
        text(&mut h, 1, 1),
    );
    let (p0, _) = cell_hit(&mut h, &table, Some(0), 0);
    click_at(&mut h, p0, Modifiers::NONE);
    steps(&mut h, 3);
    let (p1, _) = cell_hit(&mut h, &table, Some(1), 1);
    click_at(&mut h, p1, Modifiers::SHIFT);
    steps(&mut h, 3);
    let mut named = selected_cells(&h);
    named.sort();
    let mut want = vec![a.clone(), b.clone(), c.clone(), d.clone()];
    want.sort();
    assert_eq!(named, want);
    assert_eq!(ctrl_c(&mut h), Some(format!("{a}\t{b}\n{c}\t{d}")));
    // the menu on a selected cell copies the same cells
    super::backstage_tests::right_click(&mut h, p0);
    steps(&mut h, 2);
    assert_eq!(copy_with(&mut h, "Copy selection"), format!("{a}\t{b}\n{c}\t{d}"));
    // Ctrl+click takes a cell out: its field stays, empty
    click_at(&mut h, p1, Modifiers::COMMAND);
    steps(&mut h, 3);
    assert_eq!(selected_cells(&h).len(), 3);
    assert_eq!(ctrl_c(&mut h), Some(format!("{a}\t{b}\n{c}\t")));
    // every row of the first column: the header heads it
    let rows = cell_hit(&mut h, &table, Some(0), 0).1.cell.unwrap().rows;
    let (last, _) = cell_hit(&mut h, &table, Some(rows - 1), 0);
    click_at(&mut h, p0, Modifiers::NONE);
    steps(&mut h, 3);
    click_at(&mut h, last, Modifiers::SHIFT);
    steps(&mut h, 3);
    let column = ctrl_c(&mut h).unwrap();
    let lines: Vec<&str> = column.lines().collect();
    assert_eq!(lines.first(), Some(&"Name"), "{column}");
    assert_eq!(lines.len(), rows + 1, "{column}");
    // the visual's data changes (sorted the other way): the selection goes
    let page = h.state().page_names()[0].0.clone();
    h.state_mut().interact(
        json!({"action": "sort", "page": page, "visual": table, "field": "[Total]", "direction": "desc"}),
    );
    until(&mut h, "the selection cleared", |a| a.cells.is_none());
    assert!(selected_cells(&h).is_empty());
}

/// From the keyboard: Ctrl+Right enters the table's points, Shift and the arrows select cells
/// from the focused one, Shift+F10 opens the menu there and Copy selection copies them (G190).
#[test]
fn shift_and_the_arrows_select_a_tables_cells() {
    let mut h = open_with(Caps::DESKTOP, tables_session);
    let table = visual_of(&h, "tableEx");
    let (a, b) = (
        cell_hit(&mut h, &table, Some(0), 0).1.cell.unwrap().text,
        cell_hit(&mut h, &table, Some(1), 0).1.cell.unwrap().text,
    );
    h.state_mut().cmd.visual = Some(crate::ribbon::VisualSel {
        page: h.state().page_names()[0].0.clone(),
        visual: table.clone(),
    });
    steps(&mut h, 3);
    key(&mut h, egui::Key::ArrowRight, Modifiers::COMMAND);
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((table.clone(), 0)));
    key(&mut h, egui::Key::ArrowDown, Modifiers::SHIFT);
    steps(&mut h, 2);
    let mut named = selected_cells(&h);
    named.sort();
    assert_eq!(named, vec![a.clone(), b.clone()]);
    // the visual did not move, the focus stayed on its point
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((table.clone(), 0)));
    key(&mut h, egui::Key::F10, Modifiers::SHIFT);
    steps(&mut h, 3);
    assert_eq!(copy_with(&mut h, "Copy selection"), format!("{a}\n{b}"));
}

/// [`session`] with a second table, Regions, loaded by its own query.
fn two_tables() -> Session {
    let mut s = session();
    s.execute(
        "table.import",
        &json!({"name": "Regions", "m": "#table(type table [Region = text], {{\"E\"}, {\"W\"}})"}),
    )
    .unwrap();
    s.dirty = false;
    s
}

/// Whether column `column` of Sales is hidden in the snapshot.
fn column_hidden(a: &App, column: &str) -> bool {
    a.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .and_then(|ts| ts.iter().find(|t| t["name"] == "Sales"))
        .and_then(|t| t["columns"].as_array())
        .is_some_and(|cs| cs.iter().any(|c| c["name"] == column && c["hidden"] == true))
}

/// The lowest widget labelled `label` (a menu's item, drawn over the view) clicked.
fn click_last(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by_label(label)
        .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .unwrap_or_else(|| panic!("no `{label}`"))
        .click();
    steps(h, 4);
}

/// A header's menu hides its column (`column.set {hidden}`) and opens New group's dialog on it;
/// a column row of the Data pane has Hide (Shift+F10 on the focused row); a table of the Data
/// pane has Edit query, which opens the Power Query editor on that table's query.
#[test]
fn the_headers_and_the_data_panes_menus_hide_group_and_edit_the_query() {
    let mut h = open_with(Caps::DESKTOP, two_tables);
    data_view(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Name")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "Hide");
    until(&mut h, "Name hidden", |a| column_hidden(a, "Name"));
    let p = last_params(&h, "column.set");
    assert_eq!(
        (p["table"].as_str(), p["name"].as_str()),
        (Some("Sales"), Some("Name"))
    );
    // the Data pane's column row, from the keyboard
    h.get_by_label("Amount, column of Sales").focus();
    steps(&mut h, 2);
    key(&mut h, egui::Key::F10, Modifiers::SHIFT);
    steps(&mut h, 3);
    click_last(&mut h, "Hide");
    until(&mut h, "Amount hidden", |a| column_hidden(a, "Amount"));
    // New group: the Groups dialog on the column right-clicked
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Id")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "New group");
    assert!(h.state().cmd.group.is_some(), "the Groups dialog opens");
    h.state_mut().cmd.group = None;
    steps(&mut h, 2);
    // Edit query on Regions: the editor selects Regions' query, not the first one
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Regions")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "Edit query");
    until(&mut h, "the editor on Regions", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| {
            e.selected
                .and_then(|i| e.queries.get(i))
                .is_some_and(|q| q.name == "Regions")
        })
    });
}

/// Include and Exclude on a data point (G166): a table's value right-clicked excludes its row
/// (`visual.exclude` with the point), a chart's bar includes only its category; the visual's
/// rows follow.
#[test]
fn include_and_exclude_filter_the_point_right_clicked() {
    let mut h = open_with(Caps::DESKTOP, tables_session);
    let rows = |h: &Harness<'_, App>, v: &str| -> usize {
        h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == v)
            .and_then(|x| x["data"]["rows"].as_array().map(Vec::len))
            .unwrap_or(0)
    };
    let table = visual_of(&h, "tableEx");
    let before = rows(&h, &table);
    assert!(before > 2, "{before}");
    right_click_value(&mut h, &table);
    let point = h.state().cmd.point.clone().expect("a data point");
    assert!(
        !h.get_by_label("Exclude").accesskit_node().is_disabled(),
        "{:?}",
        crate::ribbon::state(h.state(), "visual.exclude")
    );
    h.get_by_label("Exclude").click();
    until(&mut h, "the exclusion", |a| {
        !a.sent.iter().all(|c| c.id != "visual.exclude")
    });
    steps(&mut h, 4);
    assert_eq!(last_params(&h, "visual.exclude")["point"], point);
    assert_eq!(rows(&h, &table) + 1, before);
    let chart = visual_of(&h, "clusteredColumnChart");
    assert!(rows(&h, &chart) > 1);
    right_click_value(&mut h, &chart);
    h.get_by_label("Include").click();
    until(&mut h, "the inclusion", |a| {
        !a.sent.iter().all(|c| c.id != "visual.include")
    });
    steps(&mut h, 4);
    assert_eq!(rows(&h, &chart), 1);
}

/// A right click on header `column`, then Hide, until the column is hidden.
fn hide_column(h: &mut Harness<'_, App>, column: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, column)
        .click_secondary();
    steps(h, 3);
    click_last(h, "Hide");
    until(h, "the column hidden", |a| column_hidden(a, column));
}

/// Unhide all and Properties in the Data view (G166): a header's menu unhides every hidden
/// column of its table in one `model.set_properties`, so one Undo hides them again (G190), and
/// so does the Data pane's table menu (Shift+F10); Properties shows the Model view with the
/// column, or the table, selected alone.
#[test]
fn the_data_views_menus_unhide_all_and_show_the_properties() {
    let mut h = open_with(Caps::DESKTOP, two_tables);
    data_view(&mut h);
    hide_column(&mut h, "Name");
    hide_column(&mut h, "Id");
    let sent = h.state().sent.len();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Amount")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "Unhide all");
    until(&mut h, "Name and Id shown", |a| {
        !column_hidden(a, "Name") && !column_hidden(a, "Id")
    });
    // the edits sent (the grid's reads of its rows left out)
    let ids: Vec<&str> = h
        .state()
        .sent
        .iter()
        .skip(sent)
        .map(|c| c.id)
        .filter(|id| *id != "table.rows")
        .collect();
    assert_eq!(ids, ["model.set_properties"], "one command");
    // one Undo hides both again
    crate::ribbon::invoke(h.state_mut(), "edit.undo", json!({}));
    until(&mut h, "Name and Id hidden again", |a| {
        column_hidden(a, "Name") && column_hidden(a, "Id")
    });
    crate::ribbon::invoke(h.state_mut(), "edit.redo", json!({}));
    until(&mut h, "Name and Id shown again", |a| {
        !column_hidden(a, "Name") && !column_hidden(a, "Id")
    });
    // the Data pane's table menu, from the keyboard
    hide_column(&mut h, "Name");
    h.get_all_by_label("Sales")
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .expect("the Data pane's Sales")
        .focus();
    steps(&mut h, 2);
    key(&mut h, egui::Key::F10, Modifiers::SHIFT);
    steps(&mut h, 3);
    click_last(&mut h, "Unhide all");
    until(&mut h, "Name shown", |a| !column_hidden(a, "Name"));
    // Properties on Amount's header
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Amount")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "Properties");
    assert_eq!(h.state().tab, Tab::Model);
    assert_eq!(
        h.state().model_view.selection(),
        [crate::model_view::Sel::Column {
            table: "Sales".into(),
            name: "Amount".into()
        }]
    );
    // and on the Data pane's Regions
    data_view(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Regions")
        .click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "Properties");
    assert_eq!(h.state().tab, Tab::Model);
    assert_eq!(
        h.state().model_view.selection(),
        [crate::model_view::Sel::Table("Regions".into())]
    );
}

/// The Data view's Data pane: a column's New quick measure opens the dialog with the column as
/// its base, Rename and Delete from model open their forms on the column (G166); by a right
/// click and by Shift+F10.
#[test]
fn the_data_panes_column_menu_has_quick_measure_rename_and_delete() {
    let mut h = open_with(Caps::DESKTOP, two_tables);
    data_view(&mut h);
    h.get_by_label("Amount, column of Sales").click_secondary();
    steps(&mut h, 3);
    click_last(&mut h, "New quick measure");
    let q = h
        .state()
        .cmd
        .quick
        .as_ref()
        .expect("the quick measure dialog opens");
    assert_eq!(q.fields.get("base"), Some(&json!("Sales[Amount]")));
    h.state_mut().cmd.quick = None;
    steps(&mut h, 2);
    for (label, id) in [
        ("Rename", "column.rename"),
        ("Delete from model", "column.remove"),
    ] {
        h.get_by_label("Amount, column of Sales").focus();
        steps(&mut h, 2);
        key(&mut h, egui::Key::F10, Modifiers::SHIFT);
        steps(&mut h, 3);
        click_last(&mut h, label);
        let form = h
            .state()
            .form
            .as_ref()
            .unwrap_or_else(|| panic!("{label} opens its form"));
        assert_eq!(form.id, id);
        assert_eq!(
            (form.prefill.get("table"), form.prefill.get("name")),
            (Some(&json!("Sales")), Some(&json!("Amount")))
        );
        h.state_mut().form = None;
        steps(&mut h, 2);
    }
}

/// In a table read from right to left (G256) the second column is at the left: Shift+Left adds it to
/// the selection.
#[test]
fn shift_left_selects_the_next_column_from_right_to_left() {
    let mut h = open_with(Caps::DESKTOP, tables_session);
    let table = visual_of(&h, "tableEx");
    let page = h.state().page_names()[0].0.clone();
    let before = cell_hit(&mut h, &table, Some(0), 1).0;
    h.state_mut().run(
        crate::actions::Call {
            id: "page.set_direction",
            params: json!({"page": page, "direction": "rtl"}),
        },
        crate::app::Then::Nothing,
    );
    steps(&mut h, 8);
    let (first, hit) = cell_hit(&mut h, &table, Some(0), 0);
    let (second, next) = cell_hit(&mut h, &table, Some(0), 1);
    assert!(second.x < first.x && second != before);
    h.state_mut().cmd.visual = Some(crate::ribbon::VisualSel {
        page,
        visual: table.clone(),
    });
    steps(&mut h, 3);
    key(&mut h, egui::Key::ArrowRight, Modifiers::COMMAND);
    assert_eq!(crate::point_keys::focus(&h.ctx), Some((table, 0)));
    key(&mut h, egui::Key::ArrowLeft, Modifiers::SHIFT);
    steps(&mut h, 2);
    let named = selected_cells(&h);
    for cell in [hit, next] {
        assert!(named.contains(&cell.cell.unwrap().text), "{named:?}");
    }
}

/// The cell the keyboard reaches is in sight, along the row too.
#[test]
fn the_grid_scrolls_sideways_to_the_cell_reached() {
    fn wide() -> Session {
        let mut s = Session::new();
        let names: Vec<String> = (0..30).map(|i| format!("Column {i:02}")).collect();
        let cells: Vec<String> = (0..30).map(|i| i.to_string()).collect();
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        let csv = format!("{}\n{}\n", names.join(","), cells.join(","));
        s.execute("table.import", &json!({"name": "Wide", "csv": csv}))
            .unwrap();
        s.execute("report.new", &json!({})).unwrap();
        s
    }
    let mut h = open_with(Caps::DESKTOP, wide);
    data_view(&mut h);
    h.get_by_role_and_label(egui::Role::Row, "0").focus();
    h.state_mut().keyboard.keyboard = true;
    steps(&mut h, 2);
    let right = |h: &Harness<'_, App>, c: &str| {
        h.query_all_by_label_contains(c)
            .map(|n| n.rect())
            .filter(|r| r.min.x > 0.0)
            .map(|r| r.max.x)
            .fold(0.0, f32::max)
    };
    assert!(right(&h, "Column 29") > 1400.0, "{}", right(&h, "Column 29"));
    key(&mut h, egui::Key::End, Modifiers::NONE);
    steps(&mut h, 40);
    assert!(right(&h, "Column 29") <= 1400.0, "{}", right(&h, "Column 29"));
}

/// A number wider than its column lost its first digits, so `11.610000000000001` read
/// `610000000000001` (G515): only decimals are cut, with an ellipsis; a number that would lose whole
/// digits or its exponent shows none.
#[test]
fn a_number_wider_than_its_column_is_not_misread() {
    fn wide() -> Session {
        let mut s = session();
        for (name, value) in [
            ("Third", "11.610000000000001"),
            ("Tiny", "1.2345678901234e-30"),
            ("Big", "123456789012345"),
        ] {
            s.execute(
                "column.add",
                &json!({"table": "Sales", "name": name, "data_type": "double", "expression": value}),
            )
            .unwrap();
        }
        s
    }
    let mut h = open_with(Caps::DESKTOP, wide);
    data_view(&mut h);
    for name in ["Third", "Tiny", "Big"] {
        h.state_mut().cmd.data.widths.insert(name.into(), 70.0);
    }
    steps(&mut h, 3);
    let drawn = |name: &str| {
        let head = h.get_by_label(name).rect();
        let cell =
            egui::Rect::from_x_y_ranges(head.x_range(), head.max.y..=head.max.y + crate::data_view::ROW_H);
        shapes(&h)
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(x) if cell.contains(x.pos + x.galley.size() / 2.0) => {
                    assert!(x.pos.x >= cell.min.x, "{name}: starts in its cell");
                    Some(x.galley.text().to_string())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name}: nothing drawn"))
    };
    let third = drawn("Third");
    assert!(third.starts_with("11.61") && third.ends_with('…'), "{third}");
    for name in ["Tiny", "Big"] {
        let t = drawn(name);
        assert!(t.chars().all(|c| c == '#'), "{name}: {t}");
    }
}

/// A text or a date wider than its column was cut without a word, and a Hebrew one lost its first
/// letters (G515): each ends with an ellipsis where it is read last, stays in its cell, and the
/// pointer shows it whole; a text that fits is untouched.
#[test]
fn a_text_wider_than_its_column_says_it_is_cut() {
    const HEBREW: &str = "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd} \u{5de}\u{5d5}\u{5e6}\u{5e8}\u{5d9}\u{5dd}";
    fn wide() -> Session {
        let mut s = session();
        let m = format!(
            "#table({{\"Text\", \"Day\", \"Hebrew\", \"Short\"}}, {{{{\"A long name of a product\", \
             #datetime(2024, 2, 29, 13, 14, 15), \"{HEBREW}\", \"ab\"}}}})"
        );
        s.execute("expression.add", &json!({"name": "Wide", "expression": m}))
            .unwrap();
        s
    }
    let mut h = open_with(Caps::DESKTOP, wide);
    // (no bundled face has the Hebrew letters)
    let letters: Vec<(char, char)> = HEBREW.chars().filter(|c| *c != ' ').map(|c| (c, 'n')).collect();
    h.ctx.add_font(FontInsert {
        name: "letters".into(),
        data: FontData::from_owned(stand_in_each("Letters", &letters).unwrap()),
        families: vec![InsertFontFamily {
            family: egui::FontFamily::Proportional,
            priority: FontPriority::Lowest,
        }],
    });
    steps(&mut h, 2);
    data_view(&mut h);
    h.get_by_label("Wide, preview the query").click();
    until(&mut h, "the preview", |a| a.cmd.data.stat.is_some());
    for name in ["Text", "Day", "Hebrew", "Short"] {
        h.state_mut().cmd.data.widths.insert(name.into(), 70.0);
    }
    steps(&mut h, 3);
    let cell = |h: &Harness<'_, App>, name: &str| {
        let head = h
            .get_by_role_and_label(egui::accesskit::Role::Button, name)
            .rect();
        egui::Rect::from_x_y_ranges(head.x_range(), head.max.y..=head.max.y + crate::data_view::ROW_H)
    };
    let drawn = |name: &str| {
        let cell = cell(&h, name);
        shapes(&h)
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(x) if cell.contains(x.pos + egui::vec2(1.0, x.galley.size().y / 2.0)) => {
                    // (the arrow of the header's menu is not in its button)
                    assert!(x.galley.size().x <= 70.0, "{name}: past its cell");
                    Some(x.galley.rows.iter().map(|r| r.text()).collect::<String>())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name}: nothing drawn"))
    };
    let (text, day, hebrew) = (drawn("Text"), drawn("Day"), drawn("Hebrew"));
    assert!(text.starts_with("A long") && text.ends_with('…'), "{text}");
    assert!(day.starts_with("2024-02") && day.ends_with('…'), "{day}");
    // in the order it is drawn: the mark at the left, the first word kept (egui gives back more
    // characters than a right-to-left word has, so its last one is not compared)
    assert!(hebrew.starts_with('…') && hebrew.contains('\u{5e9}'), "{hebrew}");
    assert_eq!(drawn("Short"), "ab");
    let at = cell(&h, "Text").center();
    h.hover_at(at);
    h.run_steps(60);
    let whole =
        |s: &egui::Shape| matches!(s, egui::Shape::Text(x) if x.galley.text() == "A long name of a product");
    assert!(shapes(&h).iter().any(whole), "no tooltip");
}

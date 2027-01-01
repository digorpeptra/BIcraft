//! The right-click menus of the registry's menu-placed commands (ROADMAP M11): a visual on the
//! canvas, and the model diagram's tables, columns, measures, relationships and background. The
//! page tab's menu is in `page_tabs.rs` ([`crate::page_tabs::MENU`]). Each item runs its command
//! through [`crate::ribbon::invoke`] with the object clicked as parameters, greyed with the
//! reason when the session cannot run it. A table's or matrix's value right-clicked adds Copy
//! value and Copy selection ([`copy_items`]), which put text on the clipboard.
//!
//! Also the visual selection: a click on the page selects the topmost visual under the pointer
//! (the Visual tab appears), a click on nothing clears it, Escape too.

use std::collections::HashMap;

use egui::{Rect, Response, Ui};
use serde_json::Value;

use crate::App;
use crate::i18n::Lang;
use crate::model_view::Sel;
use crate::registry;
use crate::ribbon::{self, VisualSel};
use crate::widgets::Why;

/// The visual's menu.
pub const VISUAL: &[&str] = &[
    "visual.refresh",
    "visual.export_data",
    // a data point's Include and Exclude (the engine's point_filter.rs)
    "visual.include",
    "visual.exclude",
    "visual.records",
    "visual.analyze",
    "visual.add_analysis",
    "visual.explain_anomaly",
    "visual.group_points",
    "textbox.set",
    crate::icon_gallery::SET,
    "visual.set_action",
    "visual.add_event",
    EDIT_EVENT,
    REMOVE_EVENT,
    "visual.set_events",
    "visual.cut",
    "visual.copy",
    "visual.paste",
    "visual.duplicate",
    "visual.remove",
    crate::heat_grid_ui::COMMAND,
    "visual.set_sort",
    crate::fields_dialog::REPLACE,
    "visual.calculation.add",
    "visual.rename_group",
    "view.keep_drill",
    "visual.expand",
    // where the visual's fields come from (`lineage_ui.rs`)
    "model.lineage",
];
/// The visual menu's items shown only on a data point: Include and Exclude.
const POINT_FILTERS: &[&str] = &["visual.include", "visual.exclude"];
/// The empty page's menu.
pub const EMPTY: &[&str] = &["visual.paste"];
/// A table card's menu (a calculation group is a table).
pub const TABLE: &[&str] = &[
    "model.refresh",
    "table.rename",
    "table.entered_data",
    "table.set_refresh_policy",
    "table.remove",
    // BIcraft's own: Desktop shows no partitions (G127)
    "partition.add",
    "partition.set",
    "partition.remove",
    "hierarchy.remove",
    "calculation_group.remove",
    "calculation_item.remove",
];
/// A column row's menu.
pub const COLUMN: &[&str] = &["column.rename", "column.remove", "model.lineage"];
/// A measure row's menu.
pub const MEASURE: &[&str] = &["measure.rename", "measure.remove", "model.lineage"];
/// A relationship line's menu.
pub const RELATIONSHIP: &[&str] = &["relationship.remove"];
/// The diagram background's menu: the model's objects the diagram does not draw.
pub const MODEL: &[&str] = &[
    "expression.rename",
    "expression.remove",
    "role.remove",
    "culture.rename",
    "culture.remove",
];
/// A layout tab's menu (under the model diagram), and its cards' options on the background's.
pub const LAYOUT_TAB: &[&str] = &["diagram.rename", "diagram.remove", "diagram.add", "diagram.set"];

/// Every command id the context menus run (the coverage test reads it).
pub fn ids() -> Vec<&'static str> {
    [
        VISUAL,
        TABLE,
        COLUMN,
        MEASURE,
        RELATIONSHIP,
        MODEL,
        LAYOUT_TAB,
        crate::model_explorer::COMMANDS,
        crate::page_tabs::MENU,
        crate::object_menus::IDS,
        crate::selection_pane::ROW_MENU,
        crate::bookmarks_pane::ROW_MENU,
    ]
    .concat()
}

/// The model diagram menu's items for the selection (`None`: the background).
pub fn model_items(sel: Option<&Sel>) -> &'static [&'static str] {
    match sel {
        Some(Sel::Table(_)) => TABLE,
        Some(Sel::Column { .. }) => COLUMN,
        Some(Sel::Measure { .. }) => MEASURE,
        Some(Sel::Rel(_)) => RELATIONSHIP,
        Some(Sel::Item(_)) => MODEL,
        None => MODEL,
    }
}

/// The topmost visual at report position (`x`, `y`) of the page shown (groups and hidden visuals
/// are not picked).
pub fn visual_at(app: &App, x: f32, y: f32) -> Option<VisualSel> {
    let snap = &app.loaded.as_ref()?.snap;
    let page = snap.pointer(&format!("/report/pages/{}", app.active_page()))?;
    let page_name = page.get("name")?.as_str()?.to_string();
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    page.get("visuals")?
        .as_array()?
        .iter()
        .take(2000)
        .filter(|v| v.get("type").is_some_and(Value::is_string))
        .filter(|v| v.get("hidden").and_then(Value::as_bool) != Some(true))
        .filter(|v| {
            let (Some(vx), Some(vy), Some(w), Some(h)) =
                (num(v, "x"), num(v, "y"), num(v, "width"), num(v, "height"))
            else {
                return false;
            };
            let (x, y) = (f64::from(x), f64::from(y));
            x >= vx && y >= vy && x <= vx + w && y <= vy + h
        })
        .max_by(|a, b| num(a, "z").unwrap_or(0.0).total_cmp(&num(b, "z").unwrap_or(0.0)))
        .and_then(|v| v.get("name")?.as_str())
        .map(|v| VisualSel {
            page: page_name,
            visual: v.to_string(),
        })
}

/// The selected visual's rectangle in report pixels (`None` when it is not on the page shown).
pub(crate) fn visual_rect(app: &App, sel: &VisualSel) -> Option<Rect> {
    let snap = &app.loaded.as_ref()?.snap;
    let page = snap.pointer(&format!("/report/pages/{}", app.active_page()))?;
    if page.get("name")?.as_str()? != sel.page {
        return None;
    }
    let v = page
        .get("visuals")?
        .as_array()?
        .iter()
        .find(|v| v.get("name").and_then(Value::as_str) == Some(sel.visual.as_str()))?;
    let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    let (x, y, w, h) = (n("x")?, n("y")?, n("width")?, n("height")?);
    Some(Rect::from_min_size(
        egui::pos2(x as f32, y as f32),
        egui::vec2(w as f32, h as f32),
    ))
}

/// The page's selection and its menu: a primary or secondary click selects the visual under the
/// pointer (or clears the selection), Ctrl+click adds or removes one, a drag moves, resizes or
/// selects with a rubber band (`crate::canvas`); the selected ones get the `ring` outline, a
/// right click opens their menu (the empty page's: Paste).
pub fn on_page(app: &mut App, ui: &Ui, resp: &Response, rect: Rect, zoom: f32) {
    crate::keyboard::canvas_page(app, resp);
    // the phone canvas has gestures and a menu of its own (crate::mobile); read on a narrow
    // window, it is not edited
    if crate::mobile::drawn(app) {
        // a table's or matrix's cells keep their selection and Copy items there (G190)
        let secondary = resp
            .secondary_clicked()
            .then(|| resp.interact_pointer_pos())
            .flatten()
            .or_else(|| crate::keyboard::menu_key(resp));
        if let Some(pos) = secondary {
            let hit = app.hit_at_screen(pos);
            crate::cell_select::menu_opened(app, hit.as_ref());
            crate::drill::remember_menu_hit(app, hit);
        }
        if app.chrome.reading() {
            // read in the order seen, and opened with Enter as with a tap
            crate::visual_focus::draw(app, ui, rect, zoom);
            crate::phone_visual::keys(app, ui);
        }
        if crate::mobile::editing(app) {
            crate::mobile::on_phone(app, ui, resp, rect, zoom);
        } else if let Some(v) = app
            .drill
            .menu_hit
            .as_ref()
            .filter(|h| h.cell.is_some())
            .map(|h| h.visual.clone())
        {
            crate::keyboard::context_menu(resp, |ui| {
                ui.set_min_width(180.0);
                copy_items(app, ui, &v);
            });
        }
        return;
    }
    // focus mode reads one visual: no drop, move, resize or rubber band (crate::focus)
    let focus = crate::focus::active(app);
    if !focus {
        // each visual takes the keyboard focus, after the page in Tab order
        crate::visual_focus::draw(app, ui, rect, zoom);
        // a field dragged from the Data pane onto a visual
        crate::panes::canvas(app, ui, resp, rect, zoom);
        crate::canvas::pointer(app, ui, resp, rect, zoom);
    }
    // Shift+F10 on the page opens the menu at the selected visual (crate::keyboard)
    let secondary = resp
        .secondary_clicked()
        .then(|| resp.interact_pointer_pos())
        .flatten()
        .or_else(|| crate::keyboard::menu_key(resp));
    if let Some(pos) = secondary {
        let hit = app.hit_at_screen(pos);
        crate::cell_select::menu_opened(app, hit.as_ref());
        crate::drill::remember_menu_hit(app, hit);
        // the menu's Paste puts the clip at the pointer
        app.canvas.menu_at = (zoom > 0.0)
            .then(|| egui::pos2((pos.x - rect.min.x) / zoom, (pos.y - rect.min.y) / zoom))
            .filter(|p| p.x.is_finite() && p.y.is_finite());
        // the data point under the right click, for See records
        (app.cmd.point, app.cmd.points, app.cmd.measure) = match crate::data_view::point_at(app, pos) {
            Some((point, points, measure)) => (Some(point), points, measure),
            // a slice of a pie of several measures: no point, its measure
            None => (None, None, crate::data_view::measure_at(app, pos)),
        };
    }
    // a selection on another page (the page changed) is dropped
    if let Some(sel) = app.cmd.visual.clone()
        && visual_rect(app, &sel).is_none()
    {
        app.cmd.visual = None;
        app.cmd.more.clear();
    }
    if !focus {
        crate::canvas::paint(app, ui, rect, zoom);
        // the Edit interactions mode's icon sets, over the targets
        crate::interactions::overlay(app, ui, rect, zoom);
    }
    // the header before the menu: a right click selects the visual and opens its menu in the
    // same frame, and the area shown first lies under the other (the header took the clicks on
    // the menu items it covered)
    if !header_hidden(app) && !crate::phone_visual::shown(app, ui.ctx()) {
        headers(app, ui, rect, zoom);
    }
    crate::keyboard::context_menu(resp, |ui| data_menu(app, ui));
    crate::export_dialog::show(app, ui.ctx());
}

/// The menu of the visual selected, at the point right-clicked in it (the empty page's: Paste): on the page,
/// and on a row of the data table beside it (`crate::focus_table`).
pub(crate) fn data_menu(app: &mut App, ui: &mut Ui) {
    let ids = if app.cmd.visual.is_some() { VISUAL } else { EMPTY };
    ui.set_min_width(180.0);
    // the reader's drill, expand / collapse and drillthrough entries (drill.rs), Show as a
    // table and Sort axis (focus.rs)
    if let Some(v) = app.cmd.visual.as_ref().map(|s| s.visual.clone()) {
        copy_items(app, ui, &v);
        crate::drill::menu(app, ui, &v);
        crate::focus::menu(app, ui, &v);
    }
    // Edit text only on a text box, Expand or collapse only on a matrix
    let vtype = |want: &str| {
        app.cmd.visual.as_ref().is_some_and(|s| {
            crate::rich::snap_visual(app, &s.page, &s.visual).and_then(|v| {
                v.get("type")
                    .and_then(Value::as_str)
                    .map(|t| t.eq_ignore_ascii_case(want))
            }) == Some(true)
        })
    };
    let textbox = vtype("textbox");
    let action = app.cmd.visual.as_ref().is_some_and(|s| action_on(app, &s.visual));
    let matrix = vtype("pivotTable");
    let table = vtype("tableEx");
    let point = app.cmd.point.is_some();
    // Explain the anomaly only on a point the line's anomaly detection flags
    let anomaly = app.cmd.visual.as_ref().is_some_and(|s| {
        crate::rich::snap_visual(app, &s.page, &s.visual)
            .is_some_and(|v| app.cmd.point.as_ref().is_some_and(|p| is_anomaly(v, p)))
    });
    let icon = icon_selected(app);
    let events = app.cmd.visual.as_ref().is_some_and(|s| events_on(app, &s.visual));
    let grid = crate::heat_grid_ui::selection_fits(app);
    let paused = crate::optimize_ui::paused(app);
    let marked = if events { marked_events(app) } else { Vec::new() };
    let ids: Vec<&'static str> = ids
        .iter()
        .copied()
        // Refresh visual only while the report's visual queries are paused
        .filter(|id| *id != crate::optimize_ui::REFRESH_ONE || paused)
        .filter(|id| *id != "textbox.set" || textbox)
        .filter(|id| *id != "visual.set_action" || action)
        .filter(|id| *id != crate::icon_gallery::SET || icon)
        .filter(|id| !EVENTS.contains(id) || events)
        .filter(|id| *id != "visual.expand" || matrix)
        // a heat grid from a visual of two columns and a value
        .filter(|id| *id != crate::heat_grid_ui::COMMAND || grid)
        // Analyze only on a data point
        .filter(|id| *id != "visual.analyze" || point)
        .filter(|id| *id != "visual.add_analysis" || point)
        .filter(|id| *id != "visual.explain_anomaly" || anomaly)
        // Group data on a chart's data point (the selection, else the point right-clicked);
        // Desktop has none on a table's or a matrix's
        .filter(|id| *id != "visual.group_points" || (point && !matrix && !table))
        // Include and Exclude too
        .filter(|id| !POINT_FILTERS.contains(id) || point)
        // what corrects an event, only on its mark; on the mark of several, each has its own item
        .filter(|id| !MARKED.contains(id) || marked.len() == 1)
        .collect();
    if marked.len() > 1 {
        marked_items(app, ui, &marked);
    }
    run_items_at(app, ui, &ids);
}

/// The texts of a table's or matrix's cell right-clicked: its value without its formatting
/// ([`bicraft_render::hits::GridCell::value`]: a value, a table's grouping cell, a matrix's row
/// header; a cell that shows no data value, such as a column header, gives the text it shows)
/// and its row under the column names, as the cells show them (the tooltip's rows; none on a
/// matrix's column header). `None` on other visuals.
fn copy_texts(vtype: &str, hit: &bicraft_render::hits::Hit) -> Option<(Option<String>, Option<String>)> {
    let matrix = vtype.eq_ignore_ascii_case("pivotTable");
    if !(matrix || vtype.eq_ignore_ascii_case("tableEx")) {
        return None;
    }
    let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
    let value = match &hit.cell {
        Some(c) => Some(clean(c.value.as_deref().unwrap_or(&c.text))),
        None if matrix => hit.tip.last().map(|(_, v)| clean(v)),
        // a table's value cell: the column of its select action's `measure`
        None => hit
            .action_for(false)
            .and_then(|a| a.get("measure").and_then(Value::as_u64))
            .and_then(|m| usize::try_from(m).ok())
            .and_then(|m| hit.tip.get(m))
            .map(|(_, v)| clean(v)),
    };
    let row = (!hit.tip.is_empty()).then(|| row_text(&hit.tip));
    (value.is_some() || row.is_some()).then_some((value, row))
}

/// A row under its columns' names, tab-separated; a text a spreadsheet would run as a formula gets
/// a `'`, as in every table copied ([`crate::cell_select::text`]).
fn row_text(cells: &[(String, String)]) -> String {
    let clean = |s: &str| bicraft_locale::cellformat::unrun_shown(s).replace(['\t', '\n', '\r'], " ");
    let line = |f: &dyn Fn(&(String, String)) -> String| cells.iter().map(f).collect::<Vec<_>>().join("\t");
    format!("{}\n{}", line(&|(k, _)| clean(k)), line(&|(_, v)| clean(v)))
}

/// Copy value and Copy selection, first in a table's or matrix's menu when the right click
/// landed on a cell ([`copy_texts`]): Copy selection copies the cells selected
/// ([`crate::cell_select`]) when there are several, else the row right-clicked; the status bar
/// (a live region) says it was copied. The phone layout's menus show them too
/// ([`crate::mobile`]), where the phone read on a narrow window selects no visual.
pub(crate) fn copy_items(app: &mut App, ui: &mut Ui, visual: &str) {
    let Some(hit) = app.drill.menu_hit.as_ref().filter(|h| h.visual == visual) else {
        return;
    };
    let page = match app.cmd.visual.as_ref() {
        Some(sel) => sel.page.clone(),
        None => match app.page_names().get(app.active_page()) {
            Some((name, ..)) => name.clone(),
            None => return,
        },
    };
    let vtype = crate::rich::snap_visual(app, &page, visual)
        .and_then(|v| v.get("type").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    // a cell of the data table beside a visual is copied as a table's
    let beside =
        crate::focus::current(app).is_some_and(|f| f.table && f.visual == visual) && hit.cell.is_some();
    let vtype = if beside { "tableEx".to_string() } else { vtype };
    let Some((value, row)) = copy_texts(&vtype, hit) else {
        return;
    };
    let cells = crate::cell_select::of(app, visual).is_some_and(|s| s.cells.len() > 1);
    let l = app.lang;
    let mut copied = None;
    if let Some(v) = value
        && ui.button(l.t("Copy value", "Copier la valeur")).clicked()
    {
        copied = Some(v);
    }
    if (cells || row.is_some()) && ui.button(l.t("Copy selection", "Copier la sélection")).clicked() {
        if cells {
            crate::cell_select::copy(app, ui.ctx(), visual);
            ui.close();
        } else {
            copied = row;
        }
    }
    if let Some(text) = copied {
        ui.ctx().copy_text(text);
        app.status = l.t("Copied", "Copié").to_string();
        ui.close();
    }
    ui.separator();
}

/// Runs the item of `ids` clicked in a menu as its button does (Export data opens its dialog).
fn run_items(app: &mut App, ui: &mut Ui, ids: &[&'static str]) {
    if let Some(id) = items(app, ui, ids)
        && let Some(c) = registry::find(id)
    {
        let p = ribbon::prefill(app, c, None);
        ribbon::invoke(app, id, p);
    }
}

/// [`run_items`] for the page's right-click menu: its Paste goes to the pointer.
fn run_items_at(app: &mut App, ui: &mut Ui, ids: &[&'static str]) {
    if let Some(id) = items(app, ui, ids)
        && let Some(c) = registry::find(id)
    {
        app.canvas.paste_at = if id == "visual.paste" {
            app.canvas.menu_at
        } else {
            None
        };
        let mut p = ribbon::prefill(app, c, None);
        if id == ADD_EVENT
            && let Some(date) = event_date(app)
        {
            p["date"] = Value::String(date);
        }
        if MARKED.contains(&id)
            && let [event] = marked_events(app).as_slice()
        {
            of_event(&mut p, id, event);
        }
        ribbon::invoke(app, id, p);
    }
}

/// The items that put events over a curve: on a BIcraft Line / Area+ only.
const EVENTS: &[&str] = &[ADD_EVENT, "visual.set_events"];
const ADD_EVENT: &str = "visual.add_event";
/// What corrects one from its mark.
const MARKED: &[&str] = &[EDIT_EVENT, REMOVE_EVENT];
const EDIT_EVENT: &str = "visual.edit_event";
const REMOVE_EVENT: &str = "visual.remove_event";

/// The events of the mark right-clicked that a table gives with their date.
fn marked_events(app: &App) -> Vec<Value> {
    let hit = app.drill.menu_hit.as_ref().map(|h| &h.action);
    let Some(bicraft_render::hits::HitAction::Menu(m)) = hit else {
        return Vec::new();
    };
    let events = m.get("events").and_then(Value::as_array);
    let dated = |e: &&Value| {
        e.get("date")
            .and_then(Value::as_str)
            .is_some_and(|d| !d.is_empty())
    };
    events.into_iter().flatten().filter(dated).cloned().collect()
}

/// Names event `event` in the parameters `p` of command `id`, with its parts as they are for the one that changes
/// them.
fn of_event(p: &mut Value, id: &str, event: &Value) {
    let part = |k: &str| event.get(k).and_then(Value::as_str).filter(|t| !t.is_empty());
    if let Some(t) = part("title") {
        p["event"] = Value::from(t);
    }
    if let Some(t) = part("date") {
        p["on"] = Value::from(t.get(..10).unwrap_or(t));
    }
    if id == EDIT_EVENT {
        for k in ["date", "title", "end", "kind", "detail", "link"] {
            if let Some(t) = part(k) {
                // (a moment at midnight is a day)
                let day = matches!(k, "date" | "end").then(|| t.split_once("T00:00").map(|d| d.0));
                p[k] = Value::from(day.flatten().unwrap_or(t));
            }
        }
    }
}

/// On the mark of several events, a menu of their titles for each command that corrects one.
fn marked_items(app: &mut App, ui: &mut Ui, events: &[Value]) {
    for id in MARKED {
        let Some(c) = registry::find(id) else { continue };
        let can = ribbon::state(app, id).is_ok();
        ui.add_enabled_ui(can, |ui| {
            ui.menu_button(c.text(app.lang), |ui| {
                for e in events {
                    let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default();
                    let day = text("date").get(..10).unwrap_or_default();
                    if ui.button(format!("{} ({day})", text("title"))).clicked() {
                        let mut p = ribbon::prefill(app, c, None);
                        of_event(&mut p, id, e);
                        ribbon::invoke(app, id, p);
                        ui.close();
                    }
                }
            });
        });
    }
}

/// Whether visual `visual` of the page shown shows events over its curve.
fn events_on(app: &App, visual: &str) -> bool {
    let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    page.and_then(|p| crate::rich::snap_visual(app, &p, visual))
        .and_then(|v| v.pointer("/chart_pack/kind")?.as_str())
        == Some("linearea")
}

/// The date of the curve's point nearest the place right-clicked, for the event added there; `None`
/// on an axis that holds no dates.
fn event_date(app: &App) -> Option<String> {
    let at = app.canvas.menu_at?;
    let (_, Ok(img)) = app.shown.as_ref()? else {
        return None;
    };
    let hit = crate::data_tip::read(img, at)?.hit?;
    let action = hit.action_for(false)?;
    let cells = action.get("point")?.as_array()?;
    cells
        .iter()
        .filter_map(|c| c.get("v")?.as_str())
        .find(|t| bicraft_render::spec::parse_iso(t).is_some())
        .and_then(|t| t.get(..10))
        .map(str::to_string)
}

/// The visual's menu of the header's More options: Show as a table and Sort axis, then its
/// commands.
/// Whether visual `visual` of the page shown takes an action: a button, an image or a shape.
fn action_on(app: &App, visual: &str) -> bool {
    app.page_names()
        .get(app.active_page())
        .and_then(|p| crate::rich::snap_visual(app, &p.0, visual))
        .and_then(|v| {
            v.get("type")
                .and_then(Value::as_str)
                .map(crate::rich::takes_action)
        })
        == Some(true)
}

/// Whether the selected visual is an icon of Insert › Icons.
fn icon_selected(app: &App) -> bool {
    app.cmd
        .visual
        .as_ref()
        .is_some_and(|sel| crate::icon_gallery::icon_on(app, sel).is_some())
}

fn visual_menu(app: &mut App, ui: &mut Ui, visual: &str) {
    ui.set_min_width(180.0);
    crate::focus::menu(app, ui, visual);
    let paused = crate::optimize_ui::paused(app);
    let action = action_on(app, visual);
    let icon = icon_selected(app);
    let events = events_on(app, visual);
    let grid = crate::heat_grid_ui::selection_fits(app);
    let ids: Vec<&'static str> = VISUAL
        .iter()
        .copied()
        .filter(|id| *id != crate::optimize_ui::REFRESH_ONE || paused)
        .filter(|id| *id != "visual.set_action" || action)
        .filter(|id| *id != crate::icon_gallery::SET || icon)
        .filter(|id| !EVENTS.contains(id) || events)
        .filter(|id| !MARKED.contains(id))
        .filter(|id| *id != crate::heat_grid_ui::COMMAND || grid)
        // Include and Exclude act on a data point: its own right click
        .filter(|id| !POINT_FILTERS.contains(id))
        .collect();
    run_items(app, ui, &ids);
}

/// Whether the window is a reader's and the report hides the visual header in reading view
/// (`report.settings {hide_visual_header}`, `hideVisualContainerHeader`): then neither the header's
/// buttons nor its drill icons are drawn; the right-click menu stays, as in the Power BI service.
pub fn header_hidden(app: &App) -> bool {
    app.reads_only()
        && app
            .loaded
            .as_ref()
            .and_then(|l| l.snap.pointer("/report/settings/hide_visual_header"))
            .and_then(Value::as_bool)
            == Some(true)
}

/// The headers of the page's visuals: the selected one's (the visual the keyboard is on is
/// selected, `crate::visual_focus`) and the one's under the pointer.
fn headers(app: &mut App, ui: &Ui, rect: Rect, zoom: f32) {
    // a drag moving or resizing a visual: no header at its old place
    if crate::canvas::moving(app) {
        return;
    }
    if let Some(sel) = app.cmd.visual.clone() {
        header(app, ui, rect, zoom, &sel);
    }
    let id = egui::Id::unique("bicraft-visual-header-hover");
    let under = hovered(app, ui, rect, zoom, id);
    match under.and_then(|sel| Some((header(app, ui, rect, zoom, &sel)?, sel))) {
        Some((place, sel)) => {
            ui.data_mut(|d| d.insert_temp(id, (sel.page, sel.visual, place)));
        }
        None => {
            ui.data_mut(|d| d.remove::<(String, String, Rect)>(id));
        }
    }
}

/// The visual whose header the pointer shows, when it is not the selected one: the topmost visual
/// with fields under it (a text box or a shape shows its header once selected), or the one whose
/// header (kept at `id`) it is on.
fn hovered(app: &App, ui: &Ui, rect: Rect, zoom: f32, id: egui::Id) -> Option<VisualSel> {
    if app.cmd.edit_interactions || zoom <= 0.0 {
        return None;
    }
    let p = ui.ctx().pointer_hover_pos()?;
    let shown = ui.data(|d| d.get_temp::<(String, String, Rect)>(id));
    let sel = match shown {
        Some((page, visual, place)) if place.expand(2.0).contains(p) => VisualSel { page, visual },
        _ => {
            // not through a window, a menu or a list over the page, nor while a button is down
            if !ui.rect_contains_pointer(rect) || app.popup.is_some() || ui.input(|i| i.pointer.any_down()) {
                return None;
            }
            let (page, _, items) = crate::canvas::page_items(app)?;
            let at = ((p - rect.min) / zoom).to_pos2();
            let visual = crate::canvas::hit(&items, at)?.name.clone();
            VisualSel { page, visual }
        }
    };
    let bound = |v: &Value| v.get("fields").and_then(Value::as_array).map(|f| !f.is_empty());
    (app.cmd.visual.as_ref() != Some(&sel)
        && sel.visual != crate::focus::TABLE_VISUAL
        && crate::rich::snap_visual(app, &sel.page, &sel.visual).and_then(bound) == Some(true))
    .then_some(sel)
}

/// The header of visual `sel`: a focus mode button and a More options button (⋯) at its top
/// right, opening the visual's menu, as Power BI's visual header does. Returns its place.
fn header(app: &mut App, ui: &Ui, rect: Rect, zoom: f32, sel: &VisualSel) -> Option<Rect> {
    let r = visual_rect(app, sel)?;
    let screen = Rect::from_min_size(rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    // above the visual's top right; a visual at the page's top keeps it inside its top right, as
    // Power BI's header sits, clear of the title at its top left and of the drill icons
    // (drill.rs) right-aligned there on a drillable visual. A focused visual fills the page: its
    // header goes above the page when there is room, clear of its title.
    // The page may go on past the canvas, zoomed: the header keeps to the part in sight, not over the
    // panes and the ribbon around it.
    let canvas = ui.clip_rect();
    if !canvas.intersects(screen) {
        return None;
    }
    let top = if crate::focus::active(app) {
        canvas.top()
    } else {
        rect.min.y.max(canvas.top())
    };
    let end = screen.right().min(canvas.right());
    // inside the visual, the header keeps to More options alone (it covers the least of the
    // visual); its menu has Focus mode too
    // (as large as a thumb on a phone)
    let phone = crate::phone::reads(app, ui.ctx());
    let (wide, high) = if phone { (94.0, 46.0) } else { (54.0, 24.0) };
    let above = screen.top() - high >= top;
    let (at, pivot) = if above {
        (
            egui::pos2(end - wide, screen.top() - high),
            egui::Align2::LEFT_TOP,
        )
    } else {
        let drill = crate::rich::snap_visual(app, &sel.page, &sel.visual)
            .and_then(|v| v.get("drill").filter(|d| d.is_object()).cloned())
            // (a finger's are at the visual's foot)
            .filter(|_| !crate::drill::by_finger(app, ui.ctx()));
        let roles = drill
            .as_ref()
            .and_then(|d| d.get("roles"))
            .and_then(Value::as_array)
            .is_some_and(|r| r.len() > 1);
        let right = if drill.is_some() {
            let icons = crate::drill::icon_rects(screen)
                .iter()
                .map(|(_, r)| r.left())
                .fold(screen.right(), f32::min);
            // and the "Drill on" button of a matrix with hierarchies on Rows and Columns
            let left = if roles {
                icons.min(crate::drill::role_rect(screen).left())
            } else {
                icons
            };
            left - 2.0
        } else {
            screen.right() - 2.0
        };
        (
            egui::pos2(right.min(end - 2.0).max(rect.min.x), screen.top() + 2.0),
            egui::Align2::RIGHT_TOP,
        )
    };
    let at = egui::pos2(at.x.max(rect.min.x), at.y.max(top));
    let l = app.lang;
    // (one area per visual: the header under the pointer stays the same one once its visual is
    // selected, with the menu it opened)
    let area = egui::Area::new(egui::Id::unique("bicraft-visual-header").with(&sel.visual))
        .pivot(pivot)
        .fixed_pos(at)
        // over the canvas, under every window and menu
        .order(egui::Order::Background)
        .show(ui.ctx(), |ui| {
            if phone {
                crate::phone::thumbs(ui);
            }
            // a card under the buttons: inside the visual they sit over its title and marks
            let t = crate::theme::Tokens::get(ui.ctx());
            egui::Frame::new()
                .fill(t.card)
                .stroke(egui::Stroke::new(1.0, t.card_border))
                .corner_radius(egui::CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if above {
                            crate::focus::header_button(app, ui, sel);
                        }
                        more_options(app, ui, l, sel);
                    });
                });
        });
    Some(area.response.rect)
}

/// The header's More options button and its menu. The three dots are drawn (the UI's fonts have
/// no "⋯" glyph: the button showed as an empty frame).
pub(crate) fn more_options(app: &mut App, ui: &mut Ui, l: Lang, sel: &VisualSel) {
    let b = crate::widgets::icon_toggle(
        ui,
        crate::icons::Icon::More,
        l.t("More options", "Plus d'options"),
        true,
        false,
    );
    // the menu acts on the selected visual: the one whose header it is
    if b.clicked() && app.cmd.visual.as_ref() != Some(sel) {
        crate::canvas::select(app, &sel.page, std::slice::from_ref(&sel.visual));
    }
    let phone = crate::phone::reads(app, ui.ctx());
    egui::Popup::menu(&b).show(|ui| {
        if phone {
            crate::phone::thumbs(ui);
        }
        crate::widgets::menu_body(ui, |ui| visual_menu(app, ui, &sel.visual))
    });
}

/// The menu items `ids` with their state; returns the one clicked (the menu closes).
pub fn items(app: &App, ui: &mut Ui, ids: &[&'static str]) -> Option<&'static str> {
    let mut picked = None;
    for id in ids {
        let Some(c) = registry::find(id) else { continue };
        let st = ribbon::state(app, id);
        if item(ui, c.text(app.lang), &st, app.lang) {
            picked = Some(c.id);
            ui.close();
        }
    }
    picked
}

/// One menu item: its text, greyed with the reason as tooltip.
pub fn item(ui: &mut Ui, text: &str, st: &Result<(), String>, l: Lang) -> bool {
    let r = ui.add_enabled(st.is_ok(), egui::Button::new(text));
    match st {
        Ok(()) => r.clicked(),
        Err(why) => {
            r.why_disabled(crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why));
            false
        }
    }
}

/// The states of the model menu's commands, for the diagram (which has no access to the app).
pub fn model_states(app: &App) -> HashMap<&'static str, Result<(), String>> {
    [
        TABLE,
        COLUMN,
        MEASURE,
        RELATIONSHIP,
        MODEL,
        LAYOUT_TAB,
        crate::model_explorer::COMMANDS,
        crate::object_menus::IDS,
    ]
    .concat()
    .into_iter()
    .map(|id| (id, ribbon::state(app, id)))
    .collect()
}

/// The objects an item of the model menu acts on, for its submenu: the selected table's
/// hierarchies or calculation items, the model's queries, roles and cultures (the snapshot's
/// names, docs/dev/interface.md, "Names and lists for the forms and the panes"). `None`: the item takes the
/// selection itself.
pub fn menu_objects(id: &str, sel: Option<&Sel>, model: &Value) -> Option<Vec<String>> {
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(MAX_SUBMENU)
            .map(str::to_string)
            .collect()
    };
    let table = || {
        let Some(Sel::Table(t)) = sel else { return None };
        model
            .get("tables")?
            .as_array()?
            .iter()
            .find(|x| x.get("name").and_then(Value::as_str) == Some(t.as_str()))
    };
    Some(match id {
        "hierarchy.remove" => strings(table()?.get("hierarchies")),
        "calculation_item.remove" => strings(table()?.get("calculation_items")),
        "expression.rename" | "expression.remove" => strings(model.get("expressions")),
        "role.remove" => strings(model.get("roles")),
        "culture.rename" | "culture.remove" => strings(model.get("cultures")),
        _ => return None,
    })
}

/// Most objects a submenu lists.
const MAX_SUBMENU: usize = 200;

/// The model diagram's menu for the selection; returns the command clicked, with the object
/// picked in its submenu as parameters (`{"name": …}`; an empty object without one).
pub fn model_menu(
    ui: &mut Ui,
    l: Lang,
    sel: Option<&Sel>,
    states: &HashMap<&'static str, Result<(), String>>,
    model: &Value,
) -> Option<(&'static str, Value)> {
    ui.set_min_width(200.0);
    let mut picked = None;
    for id in model_items(sel) {
        let Some(c) = registry::find(id) else { continue };
        let st = states
            .get(id)
            .cloned()
            .unwrap_or_else(|| Err("not available".into()));
        match menu_objects(id, sel, model) {
            // a submenu of the objects it can act on
            Some(names) if st.is_ok() && !names.is_empty() => {
                ui.menu_button(c.text(l), |ui| {
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for n in &names {
                            if ui.button(crate::app::clip(n, 60)).clicked() {
                                picked = Some((c.id, serde_json::json!({ "name": n })));
                                ui.close();
                            }
                        }
                    });
                });
            }
            _ => {
                if item(ui, &item_text(c, l), &st, l) {
                    picked = Some((c.id, item_params(c.id, sel)));
                    ui.close();
                }
            }
        }
    }
    picked
}

/// A menu item's text: the registry's button text, but "Refresh data" for a table's refresh,
/// as in Desktop's table menu.
pub fn item_text(c: &registry::Cmd, l: Lang) -> String {
    match c.id {
        "model.refresh" => refresh_text(l).to_string(),
        _ => c.text(l).to_string(),
    }
}

/// The text of a table's "Refresh data" item.
pub fn refresh_text(l: Lang) -> &'static str {
    l.t("Refresh data", "Actualiser les données")
}

/// The parameters a menu item adds for the selection: a table's refresh names the table.
pub(crate) fn item_params(id: &str, sel: Option<&Sel>) -> Value {
    match (id, sel) {
        ("model.refresh", Some(Sel::Table(t))) => serde_json::json!({ "tables": [t] }),
        // the Incremental refresh dialog for the table
        ("table.set_refresh_policy", Some(Sel::Table(t))) => serde_json::json!({ "table": t }),
        _ => Value::Object(serde_json::Map::new()),
    }
}

/// Whether the data point `point` (`[{c, v}]`) is a row of the visual `v`'s data that its anomaly
/// detection flags (`data.anomalies`).
fn is_anomaly(v: &Value, point: &Value) -> bool {
    let Some(flags) = v.pointer("/data/anomalies/anomaly").and_then(Value::as_array) else {
        return false;
    };
    let Some(rows) = v.pointer("/data/rows").and_then(Value::as_array) else {
        return false;
    };
    let Some(want) = point.as_array().filter(|p| !p.is_empty()) else {
        return false;
    };
    rows.iter().zip(flags).any(|(r, f)| {
        f.as_bool() == Some(true)
            && want.iter().all(|e| {
                let c = e
                    .get("c")
                    .and_then(Value::as_u64)
                    .and_then(|c| usize::try_from(c).ok());
                c.and_then(|c| r.get(c)).is_some_and(|x| Some(x) == e.get("v"))
            })
    })
}

#[cfg(test)]
mod tests {
    use super::row_text;

    #[test]
    fn a_copied_row_holds_no_formula() {
        let cell = |k: &str, v: &str| (k.to_string(), v.to_string());
        let row = [
            cell("=1+1", "=cmd|' /C calc'!A0"),
            cell("Amount", "-1,234.50"),
            cell("City", "Oslo"),
        ];
        assert_eq!(
            row_text(&row),
            "'=1+1\tAmount\tCity\n'=cmd|' /C calc'!A0\t-1,234.50\tOslo"
        );
    }
}

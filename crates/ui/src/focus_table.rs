//! The table beside a visual shown as a table (`crate::focus`, docs/dev/interface.md "The visual header, focus mode
//! and drill"): its column headers and rows as accessible widgets laid over
//! the drawing. A click on a header sorts the visual by that column, a second one turns the
//! direction, Shift+click adds the column to the sort; a click on a row selects its data point
//! as a click on the visual does, Ctrl+click adds it, a right click opens the menu of that point. A
//! legend may be laid out in columns, one a series (`crate::focus`): a click on a value then selects the
//! point of its row and its series. From the keyboard, Tab goes through the
//! headers (Enter sorts, Shift+Enter adds) to the rows, one Tab stop: the arrows, Page Up / Page
//! Down, Home and End go through every row of the result (the table scrolls to it,
//! `crate::visual_scroll::reveal`), Enter or Space selects it, Ctrl+Space adds it. What a sort or
//! a selection did is said in the status bar, the polite live region, once the page shows it.
//! The cells are the renderer's (`Hit::cell`), a selection the row's own `view.interact` action;
//! the row the keyboard is on is view state (egui memory).
//! Role: interact table (ui)

use egui::accesskit::{Role, SortDirection};
use egui::{Context, EventFilter, Id, Key, Modifiers, Rect, Sense, Ui, UiBuilder, WidgetInfo};
use serde_json::Value;

use crate::App;
use crate::focus::{self, TABLE_VISUAL};
use bicraft_locale::collation::TextIdentity;
use bicraft_render::hits::{HitAction, HitShape};

/// The keys a focused row keeps from egui's focus moves (Tab still leaves the rows; Escape goes
/// back to the report, `crate::focus::exit`).
const LOCK: EventFilter = EventFilter {
    tab: false,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: true,
};

/// A column header drawn: its grid column, its text and its place (report pixels).
#[derive(Debug, Clone)]
struct Head {
    col: usize,
    text: String,
    rect: Rect,
}

/// A cell drawn: its column's header and its text.
#[derive(Debug, Clone)]
struct Cell {
    col: usize,
    head: String,
    text: String,
    rect: Rect,
}

/// A body row drawn: its place in the whole result, the rows of that result, the action that
/// selects its data point (none: a visual without grouping fields).
#[derive(Debug, Clone)]
struct Row {
    at: usize,
    count: usize,
    rect: Rect,
    action: Option<Value>,
    cells: Vec<Cell>,
}

/// The row the keyboard is on, and whether its widget still has to take the focus (it was not
/// drawn yet, or the focus moved to it).
#[derive(Debug, Clone, Copy, PartialEq)]
struct At {
    row: usize,
    pending: bool,
}

fn at_id() -> Id {
    Id::unique("bicraft-focus-table-at")
}

fn at(ctx: &Context) -> Option<At> {
    ctx.data(|d| d.get_temp::<At>(at_id()))
}

fn set_at(ctx: &Context, a: Option<At>) {
    ctx.data_mut(|d| match a {
        Some(a) => {
            d.insert_temp(at_id(), a);
        }
        None => {
            d.remove::<At>(at_id());
        }
    });
}

/// The widget id of body row `row` of the table.
pub fn row_id(row: usize) -> Id {
    Id::unique("bicraft-focus-table-row").with(row)
}

/// The widget id of the header of grid column `col`.
pub fn head_id(col: usize) -> Id {
    Id::unique("bicraft-focus-table-head").with(col)
}

/// The headers and body rows of the table drawn on the page shown.
fn drawn(app: &App) -> (Vec<Head>, Vec<Row>) {
    let (mut heads, mut rows) = (Vec::new(), Vec::<Row>::new());
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return (heads, rows);
    };
    for h in img.hits.iter().filter(|h| h.visual == TABLE_VISUAL) {
        let (Some(c), HitShape::Rect { .. }) = (&h.cell, &h.shape) else {
            continue;
        };
        let (x, y, w, hh) = h.shape.bounds();
        let rect = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, hh));
        let Some(at) = c.row else {
            heads.push(Head {
                col: c.col,
                text: c.text.clone(),
                rect,
            });
            continue;
        };
        let cell = Cell {
            col: c.col,
            head: c.head.clone(),
            text: c.text.clone(),
            rect,
        };
        match rows.last_mut().filter(|r| r.at == at) {
            Some(r) => {
                r.rect = r.rect.union(rect);
                r.cells.push(cell);
            }
            None => rows.push(Row {
                at,
                count: c.rows,
                rect,
                action: match &h.action {
                    HitAction::Send { action, .. } => {
                        // the row itself, not the value of one of its cells
                        let mut a = Value::clone(action);
                        if let Some(o) = a.as_object_mut() {
                            o.remove("measure");
                        }
                        Some(a)
                    }
                    _ => None,
                },
                cells: vec![cell],
            }),
        }
    }
    (heads, rows)
}

/// The points selected in visual `visual` of the page shown, each a list of `{c, v}`.
fn selected(app: &App, visual: &str) -> Vec<Value> {
    focus::visual_of(app, visual)
        .and_then(|v| v.pointer("/interaction/selected/points")?.as_array().cloned())
        .unwrap_or_default()
}

/// Whether the row that sends `action` is among the points `chosen`: it has every value of one
/// of them (the renderer's rule, `bicraft_render::hits::Ix::selected`).
fn is_selected(identity: TextIdentity, action: &Value, chosen: &[Value]) -> bool {
    let Some(mine) = action.get("point").and_then(Value::as_array) else {
        return false;
    };
    chosen.iter().filter_map(Value::as_array).any(|p| {
        p.iter().all(|x| {
            mine.iter()
                .find(|y| y.get("c") == x.get("c"))
                .is_none_or(|y| match (x.get("v"), y.get("v")) {
                    (Some(a), Some(b)) => bicraft_render::hits::same(identity, a, b),
                    (a, b) => a == b,
                })
        })
    })
}

/// What a row's node is named: each cell under its header.
fn row_words(r: &Row) -> String {
    r.cells
        .iter()
        .map(|c| format!("{}: {}", c.head, c.text))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Lays the headers and rows of the table over the page (`page` on screen at `zoom`) and runs the
/// one used. Returns whether the pointer is on one.
pub fn controls(app: &mut App, ui: &Ui, page: Rect, zoom: f32) -> bool {
    let ctx = ui.ctx().clone();
    let Some(f) = focus::current(app).filter(|f| f.table) else {
        set_at(&ctx, None);
        if !focus::active(app) {
            give_back(&ctx);
        }
        return false;
    };
    announce(app, &ctx, &f.visual);
    let (heads, rows) = drawn(app);
    if heads.is_empty() && rows.is_empty() {
        return false;
    }
    let l = app.lang;
    let name = crate::visual_focus::label_of(app, &f.visual).unwrap_or_else(|| f.visual.clone());
    let screen = |r: Rect| crate::canvas::to_screen(page, zoom, r);
    let span = heads
        .iter()
        .map(|h| h.rect)
        .chain(rows.iter().map(|r| r.rect))
        .fold(Rect::NOTHING, |a, r| a.union(screen(r)));
    let count = rows.first().map_or(0, |r| r.count);
    let grid_id = Id::unique("bicraft-focus-table");
    let grid = Ui::new(
        ctx.clone(),
        grid_id,
        UiBuilder::new()
            .layer_id(ui.layer_id())
            .max_rect(span)
            .accessibility_role(Role::Grid)
            .accessibility_label(crate::tr!(l, "Data of {name}", "Données de {name}", name)),
    );
    ctx.accesskit_node_builder(grid.unique_id(), |n| {
        n.set_row_count(count.saturating_add(1));
        n.set_column_count(heads.len());
    });
    let on_head = header_cells(app, ui, &grid, &f, &heads, &screen);
    let on_row = body_rows(app, ui, &grid, &f, &rows, &screen);
    on_head || on_row
}

/// The headers: buttons that sort the visual by their column.
fn header_cells(
    app: &mut App,
    ui: &Ui,
    grid: &Ui,
    f: &focus::Focus,
    heads: &[Head],
    screen: &dyn Fn(Rect) -> Rect,
) -> bool {
    let ctx = ui.ctx().clone();
    let l = app.lang;
    let columns = focus::visual_of(app, &f.visual)
        .map(focus::column_fields)
        .unwrap_or_default();
    let from = focus::table_from(app);
    let sorts = focus::visual_of(app, &f.visual)
        .map(focus::current_sorts)
        .unwrap_or_default();
    let allowed = focus::may_sort(app);
    let mut on = false;
    let mut pick: Option<((String, bool), bool)> = None;
    for h in heads {
        let source = from.get(h.col);
        let column = source.map_or(h.col, |f| f.column);
        let field = columns.get(column).cloned().flatten();
        let enabled = field.is_some() && allowed.is_ok();
        let r = screen(h.rect);
        let id = head_id(h.col);
        let resp = grid.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
        let sorted = field
            .as_ref()
            .and_then(|(t, _)| sorts.iter().position(|(s, _)| s == t))
            .and_then(|i| Some((i, sorts.get(i)?.1)));
        resp.widget_info(|| WidgetInfo::labeled(Role::ColumnHeader, enabled, &h.text));
        let place = sorted.map(|(i, desc)| {
            let way = if desc {
                l.t("descending", "décroissant")
            } else {
                l.t("ascending", "croissant")
            };
            if sorts.len() > 1 {
                crate::tr!(
                    l,
                    "Sort {at} of {n}, {way}",
                    "Tri {at} sur {n}, {way}",
                    at = i.saturating_add(1),
                    n = sorts.len(),
                    way
                )
            } else {
                crate::tr!(l, "Sorted, {way}", "Trié, {way}", way)
            }
        });
        let what = match (&allowed, &field) {
            (Err(why), _) => crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why),
            (_, None) => l
                .t(
                    "The visual cannot be sorted by this column",
                    "Le visuel ne peut pas être trié par cette colonne",
                )
                .to_string(),
            // a series' column: the visual sorts by the whole of its measure
            (_, Some((measure, _))) if source.is_some_and(|f| f.series.is_some()) => crate::tr!(
                l,
                "Click to sort by {measure}, all series together; Shift+click to add it to the sort",
                "Cliquez pour trier par {measure}, toutes séries confondues ; Maj+clic pour l'ajouter au tri",
                measure
            ),
            _ => l
                .t(
                    "Click to sort by this column; Shift+click to add it to the sort",
                    "Cliquez pour trier par cette colonne ; Maj+clic pour l'ajouter au tri",
                )
                .to_string(),
        };
        let words = place.into_iter().chain([what]).collect::<Vec<_>>().join(". ");
        ctx.accesskit_node_builder(id, |n| {
            n.set_row_index(0);
            n.set_column_index(h.col);
            n.set_description(words.clone());
            if let Some((_, desc)) = sorted {
                n.set_sort_direction(if desc {
                    SortDirection::Descending
                } else {
                    SortDirection::Ascending
                });
            }
        });
        if resp.has_focus() {
            crate::gantt_ui::focus_ring(ui, r);
        }
        on |= resp.hovered();
        if enabled && resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked()
            && let Some(x) = field
        {
            pick = Some((x, ui.input(|i| i.modifiers.shift)));
        }
        resp.on_hover_text(words);
    }
    if let Some(((field, measure), add)) = pick {
        let next = focus::header_sort(&sorts, &field, measure, add);
        focus::send_sort(app, &ctx, &f.page, &f.visual, &next);
        set_at(&ctx, None);
    }
    on
}

/// `action`, a click on a cell of the table, as one on the visual: its column is the visual's, and a value
/// under a series is the point of that series.
fn on_visual(mut action: Value, from: &[focus::Origin]) -> Value {
    let at = action
        .get("measure")
        .and_then(Value::as_u64)
        .and_then(|m| usize::try_from(m).ok());
    let Some((f, o)) = at.and_then(|m| from.get(m)).zip(action.as_object_mut()) else {
        return action;
    };
    o.insert("measure".into(), Value::from(f.column));
    if let Some((c, v)) = &f.series
        && let Some(point) = o.get_mut("point").and_then(Value::as_array_mut)
    {
        point.push(serde_json::json!({"c": c, "v": v}));
    }
    action
}

/// The menu of row `row` is about to open at `pos` (`None`: from the keyboard): it is that of the visual at
/// the data point of the row, of the cell under the pointer when there is one.
fn point_of_menu(
    app: &mut App,
    f: &focus::Focus,
    row: &Row,
    pos: Option<egui::Pos2>,
    from: &[focus::Origin],
) {
    let under = pos
        .and_then(|p| app.page_at(p))
        .and_then(|(img, p)| img.hit_at(p.x, p.y).cloned())
        .filter(|h| h.visual == TABLE_VISUAL && h.cell.as_ref().is_some_and(|c| c.row == Some(row.at)));
    let action = under
        .as_ref()
        .and_then(|h| h.action_for(false))
        .or_else(|| row.action.clone())
        .map(|a| on_visual(a, from));
    app.cmd.visual = Some(crate::ribbon::VisualSel {
        page: f.page.clone(),
        visual: f.visual.clone(),
    });
    app.cmd.more.clear();
    let of = |k: &str| action.as_ref().and_then(|a| a.get(k)).cloned();
    app.cmd.point = of("point").filter(|p| p.as_array().is_some_and(|p| !p.is_empty()));
    app.cmd.points = None;
    app.cmd.measure = of("measure").filter(|_| app.cmd.point.is_some());
    // the drill entries and Copy value read what is under the pointer
    let hit = under.or_else(|| {
        let (_, Ok(img)) = app.shown.as_ref()? else {
            return None;
        };
        let mine = |h: &&bicraft_render::hits::Hit| {
            h.visual == TABLE_VISUAL && h.cell.as_ref().is_some_and(|c| c.row == Some(row.at))
        };
        img.hits.iter().find(mine).cloned()
    });
    let hit = hit.map(|mut h| {
        h.visual = f.visual.clone();
        if let (HitAction::Send { action: a, .. }, Some(new)) = (&mut h.action, action) {
            *a = std::sync::Arc::new(new);
        }
        h
    });
    crate::drill::remember_menu_hit(app, hit);
}

/// The rows: each a data point of the visual, one Tab stop for all.
fn body_rows(
    app: &mut App,
    ui: &Ui,
    grid: &Ui,
    f: &focus::Focus,
    rows: &[Row],
    screen: &dyn Fn(Rect) -> Rect,
) -> bool {
    let ctx = ui.ctx().clone();
    let now = at(&ctx);
    let chosen = selected(app, &f.visual);
    let from = focus::table_from(app);
    let listening = ctx.accesskit_node_builder(grid.unique_id(), |_| ()).is_some();
    // the Tab stop: the row the keyboard was on, else the first one drawn
    let stop = now
        .and_then(|a| rows.iter().find(|r| r.at == a.row))
        .or(rows.first())
        .map(|r| r.at);
    let mut on = false;
    let identity = crate::data_view::text_identity(app);
    let mut holder: Option<&Row> = None;
    let mut target: Option<Id> = None;
    let mut send: Option<(usize, Value)> = None;
    for row in rows {
        let r = screen(row.rect);
        let id = row_id(row.at);
        let sense = if stop == Some(row.at) {
            Sense::click()
        } else {
            Sense::CLICK
        };
        let resp = grid.interact(r, id, sense);
        let picked = row
            .action
            .as_ref()
            .is_some_and(|a| is_selected(identity, a, &chosen));
        if listening {
            let words = row_words(row);
            resp.widget_info(|| WidgetInfo::selected(Role::Row, true, picked, &words));
            ctx.accesskit_node_builder(id, |n| {
                n.set_selected(picked);
                n.set_row_index(row.at.saturating_add(1));
            });
            let line = Ui::new(
                ctx.clone(),
                id.with("cells"),
                UiBuilder::new()
                    .layer_id(ui.layer_id())
                    .max_rect(r)
                    .accessibility_parent(id),
            );
            for c in &row.cells {
                let cid = id.with(c.col);
                line.interact(screen(c.rect), cid, Sense::hover())
                    .widget_info(|| WidgetInfo::labeled(Role::Cell, true, &c.text));
                ctx.accesskit_node_builder(cid, |n| {
                    n.set_row_index(row.at.saturating_add(1));
                    n.set_column_index(c.col);
                });
            }
        }
        if now.is_some_and(|a| a.pending && a.row == row.at) {
            target = Some(id);
        }
        if resp.has_focus() {
            holder = Some(row);
        }
        on |= resp.hovered();
        if row.action.is_some() && resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            // the cell under the pointer names its value (as a click on the visual's mark does);
            // from the keyboard, the row
            let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
            let under = resp
                .interact_pointer_pos()
                .and_then(|p| app.page_at(p))
                .and_then(|(img, p)| img.hit_at(p.x, p.y).and_then(|h| h.action_for(ctrl)))
                .map(|a| on_visual(a, &from));
            let own = || {
                let mut a = row.action.clone()?;
                a["ctrl"] = Value::Bool(ctrl);
                Some(a)
            };
            if let Some(a) = under.or_else(own) {
                send = Some((row.at, a));
            }
        }
        let by_key = crate::keyboard::menu_key(&resp).is_some();
        if resp.secondary_clicked() || by_key {
            let pos = resp.interact_pointer_pos().filter(|_| !by_key);
            set_at(
                &ctx,
                Some(At {
                    row: row.at,
                    pending: false,
                }),
            );
            point_of_menu(app, f, row, pos, &from);
        }
        crate::keyboard::context_menu(&resp, |ui| crate::menus::data_menu(app, ui));
    }
    if let Some((row, a)) = send {
        set_at(&ctx, Some(At { row, pending: false }));
        crate::point_keys::say_selected(app, &ctx, &f.visual);
        app.interact(a);
        ctx.request_repaint();
    }
    if let Some(id) = target {
        ctx.memory_mut(|m| {
            m.request_focus(id);
            m.set_focus_lock_filter(id, LOCK);
        });
        set_at(&ctx, at(&ctx).map(|a| At { pending: false, ..a }));
    }
    let Some(row) = holder else {
        return on;
    };
    crate::gantt_ui::focus_ring(ui, screen(row.rect));
    ctx.memory_mut(|m| m.set_focus_lock_filter(row_id(row.at), LOCK));
    // a move not drawn yet (the table scrolling to it) goes on from the keyboard's row
    let from = at(&ctx).filter(|a| a.pending).map_or(row.at, |a| a.row);
    let page = rows.len().saturating_sub(1).max(1);
    if let Some(to) = moved(ui, from, row.count, page) {
        set_at(
            &ctx,
            Some(At {
                row: to,
                pending: true,
            }),
        );
        crate::visual_scroll::reveal(app, TABLE_VISUAL, to);
        ctx.request_repaint();
    } else if at(&ctx).is_none_or(|a| !a.pending && a.row != row.at) {
        set_at(
            &ctx,
            Some(At {
                row: row.at,
                pending: false,
            }),
        );
    }
    on
}

/// Where this frame's keys move the keyboard from row `from` of `count`, `page` rows at a time.
fn moved(ui: &Ui, from: usize, count: usize, page: usize) -> Option<usize> {
    let last = count.saturating_sub(1);
    let mut to = from.min(last);
    for (key, by, back) in [
        (Key::ArrowUp, 1, true),
        (Key::ArrowDown, 1, false),
        (Key::PageUp, page, true),
        (Key::PageDown, page, false),
        (Key::Home, count, true),
        (Key::End, count, false),
    ] {
        let n = ui
            .ctx()
            .input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key))
            .saturating_mul(by);
        to = if back {
            to.saturating_sub(n)
        } else {
            to.saturating_add(n).min(last)
        };
    }
    (to != from).then_some(to)
}

fn back_id() -> Id {
    Id::unique("bicraft-focus-table-back")
}

/// Back to the report with the keyboard in the table: the visual takes the focus once the page
/// shows it again ([`give_back`]).
pub fn leave(app: &App, ctx: &Context) {
    let inside = at(ctx).is_some()
        || ctx
            .memory(|m| m.focused())
            .is_some_and(|f| (0..focus::MAX_COLUMNS).any(|c| head_id(c) == f));
    set_at(ctx, None);
    if let Some(f) = focus::current(app).filter(|_| inside) {
        ctx.data_mut(|d| d.insert_temp(back_id(), f.visual));
    }
}

/// Gives the focus to the visual whose table the keyboard left ([`leave`]).
fn give_back(ctx: &Context) {
    let Some(visual) = ctx.data(|d| d.get_temp::<String>(back_id())) else {
        return;
    };
    ctx.data_mut(|d| d.remove::<String>(back_id()));
    if ctx.memory(|m| m.focused()).is_none() {
        ctx.memory_mut(|m| m.request_focus(crate::visual_focus::id(&visual)));
    }
}

/// A sort asked for, said once the page shows it: the snapshot of the page shown when it was.
#[derive(Debug, Clone, Copy)]
struct Sorted(u64);

fn sorted_id() -> Id {
    Id::unique("bicraft-focus-table-sorted")
}

fn shown_seq(app: &App) -> u64 {
    app.shown.as_ref().map_or(0, |(k, _)| k.seq)
}

/// Has the sort said once a newer snapshot shows it ([`announce`]).
pub fn say_sort(app: &App, ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(sorted_id(), Sorted(shown_seq(app))));
}

/// Says the sort of `visual` once the page shows it, and the points selected.
fn announce(app: &mut App, ctx: &Context, visual: &str) {
    crate::point_keys::announce(app, ctx);
    let Some(Sorted(seq)) = ctx.data(|d| d.get_temp::<Sorted>(sorted_id())) else {
        return;
    };
    if shown_seq(app) == seq {
        return;
    }
    ctx.data_mut(|d| d.remove::<Sorted>(sorted_id()));
    let l = app.lang;
    let words = focus::visual_of(app, visual)
        .map(focus::sort_words)
        .unwrap_or_default();
    let list: Vec<String> = words
        .into_iter()
        .map(|(name, desc)| {
            if desc {
                crate::tr!(l, "{name}, descending", "{name}, décroissant", name)
            } else {
                crate::tr!(l, "{name}, ascending", "{name}, croissant", name)
            }
        })
        .collect();
    app.status = if list.is_empty() {
        l.t("No sort of its own", "Aucun tri propre").to_string()
    } else {
        crate::tr!(
            l,
            "Sorted by {fields}",
            "Trié par {fields}",
            fields = list.join("; ")
        )
    };
}

//! A dropdown slicer's open list (the app's popup under the slicer's box, #35). The list draws
//! only the rows in view, so it scrolls through every value of the slicer: those past the
//! snapshot's are read in windows as a list slicer's are (`crate::visual_rows`, the list's first
//! row in view being the slicer's scroll position; a value not read yet is blank until it
//! comes). Its search box filters the values: in place, by their labels, when the snapshot holds
//! every value; through the engine otherwise (`visual.rows {search}`), so the search reaches
//! every value of the slicer and the list then scrolls through the values that match.
//! Role: interact slicer (ui)

use egui::Response;
use serde_json::{Value, json};

use crate::app::{Popup, clip};
use crate::i18n::Lang;
use crate::widgets::{self, Why};

/// What the reader did in the list this frame.
#[derive(Default)]
pub struct Done {
    /// The slicer action to send (an item toggled, "Select all").
    pub send: Option<Value>,
    /// The first row drawn: the focus goes there when the list was opened from the keyboard.
    pub first: Option<Response>,
    /// The first value in view, among all of the slicer's (or the search's matches), when the
    /// slicer reads its values past the snapshot's: the slicer's scroll position.
    pub scrolled: Option<usize>,
}

/// What the app knows of the slicer beside its popup: whether it reads values past the
/// snapshot's, the search the values it holds match (`None`: it holds no window), and why the
/// values that match the search typed could not be read.
pub struct Reads<'a> {
    pub further: bool,
    pub held_search: Option<&'a str>,
    pub refused: Option<&'a str>,
    /// The slicer reads from right to left: so do the rows of its list.
    pub rtl: bool,
}

/// The width of a row read from right to left, the search box's.
const TURNED_WIDTH: f32 = 240.0;

/// A check box (a radio button when `single`) before its label, and whether it was clicked. From right
/// to left the box is at the right, a click on the label counts too, and a label too long is cut.
fn item(ui: &mut egui::Ui, rtl: bool, single: bool, on: bool, text: String) -> (Response, bool) {
    let mut now = on;
    if !rtl {
        let r = if single {
            ui.radio(on, text)
        } else {
            ui.checkbox(&mut now, text)
        };
        let clicked = r.clicked();
        return (r, clicked);
    }
    let size = egui::vec2(TURNED_WIDTH, ui.spacing().interact_size.y);
    let row = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, row, |ui| {
        let r = if single {
            ui.radio(on, "")
        } else {
            ui.add(egui::Checkbox::without_text(&mut now))
        };
        let r = r.accessible_name(&text);
        // the keyboard and a screen reader have the box: the label is for the eye and the pointer
        let label = egui::Label::new(text)
            .truncate()
            .selectable(false)
            .sense(egui::Sense::CLICK);
        let clicked = ui.add(label).clicked();
        let clicked = clicked || r.clicked();
        (r, clicked)
    })
    .inner
}

/// What was done in a row of a slicer of several fields.
enum Did {
    Chosen,
    /// Its arrow: it opens, or closes.
    Open(bool),
}

/// Item `it` of a slicer of several fields, at level `level`: its arrow when it has items under it, then
/// its box; ticked in part, the box has a bar.
fn level_item(
    ui: &mut egui::Ui,
    rtl: bool,
    single: bool,
    it: &Value,
    level: usize,
    l: Lang,
) -> (Response, Option<Did>) {
    let text = clip(it.get("label").and_then(Value::as_str).unwrap_or(""), 120);
    let on = it.get("on").and_then(Value::as_bool).unwrap_or(false);
    let in_part = it.get("state").and_then(Value::as_u64) == Some(2);
    let side = ui.spacing().interact_size.y;
    let layout = if rtl {
        egui::Layout::right_to_left(egui::Align::Center)
    } else {
        egui::Layout::left_to_right(egui::Align::Center)
    };
    let size = egui::vec2(TURNED_WIDTH.max(ui.available_width()), side);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.add_space(16.0 * level.saturating_sub(1) as f32);
        let mut did = None;
        match it.get("open").and_then(Value::as_bool) {
            Some(open) => {
                let (rect, r) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
                let name = crate::slicer_items::arrow_words(l, open, &text);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                if r.has_focus() {
                    crate::gantt_ui::focus_ring(ui, rect);
                }
                let ink = ui.style().interact(&r).fg_stroke;
                arrow(ui.painter(), rect, open, rtl, ink);
                if r.clicked() {
                    did = Some(Did::Open(!open));
                }
            }
            None => ui.add_space(side + ui.spacing().item_spacing.x),
        }
        let mut now = on;
        let r = if single {
            ui.radio(on, text)
        } else {
            ui.add(egui::Checkbox::new(&mut now, text).indeterminate(in_part))
        };
        if r.clicked() {
            did = Some(Did::Chosen);
        }
        (r, did)
    })
    .inner
}

/// The arrow of an item: towards its label while it is closed, down once it is open.
pub fn arrow(p: &egui::Painter, rect: egui::Rect, open: bool, rtl: bool, ink: egui::Stroke) {
    let c = rect.center();
    let at = |x: f32, y: f32| egui::pos2(c.x + x, c.y + y);
    let points = match (open, rtl) {
        (true, _) => [at(-4.0, -2.0), at(0.0, 2.0), at(4.0, -2.0)],
        (false, false) => [at(-2.0, -4.0), at(2.0, 0.0), at(-2.0, 4.0)],
        (false, true) => [at(2.0, -4.0), at(-2.0, 0.0), at(2.0, 4.0)],
    };
    p.line(points.to_vec(), ink);
}

/// The most a phone's sheet gives its rows: the page stays in sight above it, and its title and search are
/// never cut, whatever the keyboard on screen leaves.
fn sheet_height(ui: &egui::Ui) -> f32 {
    let h = ui.ctx().content_rect().height();
    (h * 0.5)
        .min(h - 3.0 * crate::phone::THUMB)
        .max(crate::phone::THUMB)
}

/// One row of the list: an item of the popup's spec, or a value not read yet.
enum Row<'a> {
    Item(&'a Value),
    Blank,
}

/// The list of dropdown slicer popup `p`, inside a group named `group` (a radio group for a
/// single-select slicer).
pub fn list(
    ui: &mut egui::Ui,
    p: &mut Popup,
    group: egui::UiBuilder,
    reads: &Reads<'_>,
    ctrl: bool,
    l: Lang,
) -> Done {
    let mut done = Done::default();
    let single = p.spec.get("single").and_then(Value::as_bool).unwrap_or(false);
    // in the sheet of a phone each row is as wide as it, and as high as a thumb
    let sheet = widgets::thumb(ui);
    let edit = crate::text_box::TextEdit::singleline(&mut p.search)
        .char_limit(200)
        .hint_text(l.t("Search", "Rechercher"))
        .desired_width(match p.over {
            _ if sheet => ui.available_width(),
            Some(o) => o.width().max(120.0),
            None => 240.0,
        });
    let edit = if sheet {
        edit.min_size(egui::Vec2::splat(crate::phone::THUMB))
    } else {
        edit
    };
    let r = ui.add(edit);
    // (over the box the reader clicked: they type at once)
    if p.fresh && p.over.is_some() && !sheet {
        r.request_focus();
    }
    let name = l.t("Search the values", "Rechercher les valeurs");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    let query = p.search.trim().to_string();
    let items: Vec<Value> = p
        .spec
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let n_of = |k: &str| {
        p.spec
            .get(k)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    };
    let offset = n_of("offset").unwrap_or(0);
    let all = n_of("all")
        .unwrap_or(items.len())
        .max(offset.saturating_add(items.len()));
    // the rows: every item, those held at their place; a search over the values held filters
    // them by label, one over every value lists the engine's matches
    let label =
        |it: &Value| bicraft_env::letters::searched(it.get("label").and_then(Value::as_str).unwrap_or(""));
    let engine = reads.further && !query.is_empty();
    let local: Option<Vec<&Value>> = (!reads.further && !query.is_empty()).then(|| {
        let q = bicraft_env::letters::searched(&query);
        items.iter().filter(|it| label(it).contains(&q)).collect()
    });
    if engine && reads.held_search != Some(query.as_str()) {
        match reads.refused {
            Some(why) => ui.label(crate::tr!(
                l,
                "The values could not be searched: {why}",
                "Les valeurs n'ont pas pu être recherchées : {why}",
                why
            )),
            None => ui.label(l.t("Searching every value…", "Recherche parmi toutes les valeurs…")),
        };
        return done;
    }
    let count = match &local {
        Some(found) => found.len(),
        None => all,
    };
    let row_at = |i: usize| match &local {
        Some(found) => found.get(i).map_or(Row::Blank, |it| Row::Item(it)),
        None => i
            .checked_sub(offset)
            .and_then(|k| items.get(k))
            .map_or(Row::Blank, Row::Item),
    };
    if count == 0 && !query.is_empty() {
        ui.label(l.t(
            "No value matches the search.",
            "Aucune valeur ne correspond à la recherche.",
        ));
        return done;
    }
    // "Select all" first (not while searching: it selects every value, not the matches)
    let select_all = p
        .spec
        .get("select_all")
        .filter(|s| s.is_object() && query.is_empty())
        .cloned();
    let lead = usize::from(select_all.is_some());
    if sheet {
        // a tap between two rows is on one of them
        ui.spacing_mut().item_spacing.y = 0.0;
    }
    let height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt((
            "bicraft-dropdown",
            p.spec.get("visual").map(Value::to_string),
            &query,
        ))
        .max_height(if sheet { sheet_height(ui) } else { 320.0 })
        .auto_shrink([!sheet, true])
        .show_rows(ui, height, count.saturating_add(lead), |ui, range| {
            if reads.further && local.is_none() {
                done.scrolled = Some(range.start.saturating_sub(lead));
            }
            let group = if sheet {
                group.layout(egui::Layout::top_down_justified(egui::Align::Min))
            } else {
                group
            };
            ui.scope_builder(group, |ui| {
                for i in range {
                    if i < lead {
                        let Some(sa) = &select_all else { continue };
                        let on = sa.get("on").and_then(Value::as_bool).unwrap_or(false);
                        let text = sa.get("label").and_then(Value::as_str).unwrap_or("Select all");
                        let (r, clicked) = item(ui, reads.rtl, false, on, clip(text, 120));
                        if clicked {
                            done.send = Some(p.action("slicer_select_all", json!({})));
                        }
                        done.first.get_or_insert(r);
                        continue;
                    }
                    let it = match row_at(i - lead) {
                        Row::Item(it) => it,
                        // not read yet: a blank row at its place
                        Row::Blank => {
                            let reading = l.t("Loading…", "Chargement…");
                            ui.add_enabled(false, egui::Checkbox::without_text(&mut false))
                                .accessible_name(l.t("Value", "Valeur"))
                                .why(false, reading);
                            continue;
                        }
                    };
                    let on = it.get("on").and_then(Value::as_bool).unwrap_or(false);
                    let text = it.get("label").and_then(Value::as_str).unwrap_or("");
                    if let Some(path) = it.get("path").and_then(Value::as_array) {
                        // of a slicer of several fields: after its arrow, under the item it belongs to
                        let (r, did) = level_item(ui, reads.rtl, single, it, path.len(), l);
                        match did {
                            Some(Did::Open(open)) => {
                                done.send =
                                    Some(p.action("slicer_open", json!({"path": path, "open": open})));
                            }
                            Some(Did::Chosen) => {
                                let mut said = json!({"path": path, "ctrl": ctrl});
                                if let (Some(o), Some(t)) =
                                    (said.as_object_mut(), it.get("told").and_then(Value::as_object))
                                {
                                    o.extend(t.clone());
                                }
                                done.send = Some(p.action("slicer_toggle", said));
                            }
                            None => {}
                        }
                        done.first.get_or_insert(r);
                        continue;
                    }
                    let (r, clicked) = item(ui, reads.rtl, single, on, clip(text, 120));
                    if clicked {
                        let v = it.get("value").cloned().unwrap_or(Value::Null);
                        done.send = Some(p.action("slicer_toggle", json!({"value": v, "ctrl": ctrl})));
                    }
                    done.first.get_or_insert(r);
                }
            });
        });
    if p.spec.get("cut").and_then(Value::as_bool) == Some(true) {
        ui.label(l.t(
            "Only the first values are listed.",
            "Seules les premières valeurs sont listées.",
        ));
    }
    done
}

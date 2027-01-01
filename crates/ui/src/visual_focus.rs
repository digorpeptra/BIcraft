//! Keyboard focus on the report canvas's visuals (docs/dev/interface.md "Moving the focus"): each visual of the page
//! shown is a focusable widget, visited in the
//! report's tab order (`tabOrder`, the Selection pane's Tab order view), then in reading order
//! (top to bottom, left to right). Tab and Shift+Tab move between them (egui's own focus); the
//! focused visual is selected, as a click selects it, so the canvas keys act on it: the arrows
//! move it (Shift: 10 px, `crate::canvas::keys`), Ctrl+Right enters its data points
//! (`crate::point_keys`), Shift+F10 or the Menu key opens its right-click menu, Delete removes
//! it, Ctrl+C copies it. Escape gives the focus back to the page. Each visual's node in the
//! accessibility tree is a figure named after its title (else its automatic title, else its
//! type), described by its alt text and by whether its values are being updated, selected or not, its
//! place in the order, and read-only when the session cannot move it. View state only: the selection is the click's, a move is `visual.move`.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use egui::accesskit::Role;
use egui::{Context, EventFilter, Id, Rect, Sense, Ui, WidgetInfo};
use serde_json::Value;

use crate::App;
use crate::i18n::Lang;

/// The widget id of visual `name` on the canvas.
pub fn id(name: &str) -> Id {
    Id::unique("bicraft-canvas-visual").with(name)
}

/// A visual the keyboard visits.
#[derive(Debug, Clone)]
pub struct Stop {
    pub name: String,
    /// Its accessible name: the title first.
    pub label: String,
    /// Its alt text, when set; and that its values are those of an earlier session, being updated.
    pub alt: Option<String>,
    /// What is written under it of its amounts past the largest one, or in place of its values when it
    /// has none.
    pub note: Option<String>,
    /// Report pixels.
    pub rect: Rect,
}

/// The order last worked out ([`order`]), and what it is of: the snapshot, the language. The snapshot is not
/// kept for it, and none takes its address meanwhile.
#[derive(Default)]
pub(crate) struct KeptOrder {
    of: Option<(Weak<Value>, Lang)>,
    page: String,
    stops: Arc<[Stop]>,
}

/// The page shown and its visuals in keyboard order: those with a `tabOrder` (0 or more) by it,
/// then the others top to bottom, left to right. Hidden visuals and groups are left out. Worked out once
/// for a snapshot: the page, the scroll bars, the slicers and the report in words ask at every frame.
pub fn order(app: &App) -> Option<(String, Arc<[Stop]>)> {
    let snap = &app.loaded.as_ref()?.snap;
    let is_of = |(s, l): &(Weak<Value>, Lang)| *l == app.lang && std::ptr::eq(s.as_ptr(), Arc::as_ptr(snap));
    if let Ok(kept) = app.stops.try_borrow()
        && kept.of.as_ref().is_some_and(is_of)
    {
        return Some((kept.page.clone(), Arc::clone(&kept.stops)));
    }
    let (page, stops) = ordered(app)?;
    let stops: Arc<[Stop]> = stops.into();
    if let Ok(mut kept) = app.stops.try_borrow_mut() {
        *kept = KeptOrder {
            of: Some((Arc::downgrade(snap), app.lang)),
            page: page.clone(),
            stops: Arc::clone(&stops),
        };
    }
    Some((page, stops))
}

/// [`order`], worked out.
fn ordered(app: &App) -> Option<(String, Vec<Stop>)> {
    let (page, _, items) = crate::canvas::page_items(app)?;
    let l = app.lang;
    let snap = &app.loaded.as_ref()?.snap;
    let visuals: HashMap<&str, &Value> = snap
        .pointer(&format!("/report/pages/{}/visuals", app.active_page()))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| Some((v.get("name")?.as_str()?, v)))
        .collect();
    let text = |v: Option<&&Value>, k: &str| {
        v.and_then(|v| v.get(k))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let mut stops: Vec<(Option<i64>, Stop)> = items
        .iter()
        .filter(|i| i.pickable)
        // (the ground of a page laid out for a phone is nothing to stop on)
        .filter(|i| {
            let v = visuals.get(i.name.as_str());
            v.is_none_or(|v| v.get(crate::recompose::PANEL).is_none())
        })
        .map(|i| {
            let v = visuals.get(i.name.as_str());
            let ty = v.and_then(|v| v.get("type")).and_then(Value::as_str);
            let kind = ty
                .and_then(|t| crate::panes::type_label(t, l))
                .map(str::to_string)
                .or_else(|| ty.map(str::to_string));
            let title = text(v, "title").or_else(|| text(v, "auto_title"));
            let label = match (title, kind) {
                (Some(t), Some(k)) => format!("{t}, {k}"),
                (Some(t), None) => t,
                (None, Some(k)) => k,
                (None, None) => i.name.clone(),
            };
            let updating = v
                .filter(|v| crate::last_state::kept(v))
                .map(|_| l.t("Updating data…", "Mise à jour des données…").to_string());
            let alt: Vec<String> = text(v, "alt_text").into_iter().chain(updating).collect();
            let tab = v
                .and_then(|v| v.get("tab_order"))
                .and_then(Value::as_i64)
                .filter(|t| *t >= 0);
            (
                tab,
                Stop {
                    name: i.name.clone(),
                    label,
                    alt: (!alt.is_empty()).then(|| alt.join(" ")),
                    note: v
                        .and_then(|v| v.get("data"))
                        .and_then(|d| crate::past_currency::said(d, l))
                        .or_else(|| {
                            let words = snap.pointer("/ui/strings").unwrap_or(&Value::Null);
                            bicraft_render::without::said(v?, words, |e| {
                                crate::engine_words::said(l, e).into_owned()
                            })
                        }),
                    rect: i.rect,
                },
            )
        })
        .collect();
    stops.sort_by(|(ta, a), (tb, b)| {
        tb.is_some()
            .cmp(&ta.is_some())
            .then(ta.cmp(tb))
            .then(a.rect.min.y.total_cmp(&b.rect.min.y))
            .then(a.rect.min.x.total_cmp(&b.rect.min.x))
    });
    Some((page, stops.into_iter().map(|(_, s)| s).collect()))
}

/// [`order`] as the page is drawn: on a phone, that of its layout there.
pub fn order_drawn(app: &App) -> Option<(String, Vec<Stop>)> {
    let (page, stops) = order(app)?;
    let mut stops = stops.to_vec();
    if let Some(names) = crate::mobile::names(app) {
        let place = |s: &Stop| names.iter().position(|n| *n == s.name).unwrap_or(usize::MAX);
        stops.sort_by_key(place);
    }
    Some((page, stops))
}

/// The canvas visual that has the keyboard focus (drawn in the last frame).
pub fn focused(app: &App, ctx: &Context) -> Option<String> {
    let f = ctx.memory(|m| m.focused())?;
    app.keyboard
        .prev_visuals
        .iter()
        .chain(&app.keyboard.visuals)
        .find(|(id, _)| *id == f)
        .map(|(_, n)| n.clone())
}

/// Whether widget `id` is one of the canvas's visuals (drawn in the last frame or this one).
pub fn is_visual(app: &App, id: Id) -> bool {
    app.keyboard
        .prev_visuals
        .iter()
        .chain(&app.keyboard.visuals)
        .any(|(v, _)| *v == id)
}

/// The visual the keyboard enters the canvas on: the selected one, else the first in order.
pub fn entry(app: &App) -> Option<Id> {
    let sel = app.cmd.visual.as_ref().map(|v| v.visual.as_str());
    let drawn = &app.keyboard.visuals;
    drawn
        .iter()
        .find(|(_, n)| Some(n.as_str()) == sel)
        .or(drawn.first())
        .map(|(id, _)| *id)
}

/// The accessible name of visual `name` of the page shown.
pub(crate) fn label_of(app: &App, name: &str) -> Option<String> {
    let (_, stops) = order(app)?;
    let stop = stops.iter().find(|s| s.name == name)?;
    Some(stop.label.clone())
}

/// Draws the visuals' focusable widgets over page `page` shown at `zoom` (in keyboard order,
/// after the page's own widget, so Tab goes from the page to the first visual).
pub fn draw(app: &mut App, ui: &Ui, page: Rect, zoom: f32) {
    let Some((page_name, stops)) = order(app) else {
        return;
    };
    let ctx = ui.ctx().clone();
    let sel = crate::canvas::selection(app);
    let read_only = !crate::canvas::editable(app);
    let n = stops.len();
    // a reader is told how to go inside the visual the focus is on: nothing else on the page says it
    let reading = app.chrome.reading();
    let mut entered: Option<(Rect, String)> = None;
    for (k, s) in stops.iter().enumerate() {
        let r = crate::canvas::to_screen(page, zoom, s.rect);
        if !r.is_positive() {
            continue;
        }
        let wid = id(&s.name);
        // focusable only: the page under it keeps the pointer's clicks and drags
        let resp = ui.interact(r, wid, Sense::focusable_noninteractive());
        let mut selected = sel.contains(&s.name);
        if resp.has_focus() {
            // the arrows move the visual and Escape leaves it: egui keeps the focus
            ctx.memory_mut(|m| {
                m.set_focus_lock_filter(
                    wid,
                    EventFilter {
                        tab: false,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
            // the focused visual is the selection (a menu's Escape or a pane may have cleared
            // it); Ctrl+A keeps the others with it
            if (resp.gained_focus() && sel.len() != 1) || !selected {
                crate::canvas::select(app, &page_name, std::slice::from_ref(&s.name));
                selected = true;
            }
        }
        let hint = (reading && resp.has_focus() && crate::point_keys::enters(app, &s.name)).then(|| {
            let words = app.lang.t(
                "Ctrl+Right goes into this visual, Escape comes back to the page",
                "Ctrl+Droite entre dans ce visuel, Échap revient à la page",
            );
            crate::chord_label::label(words, ctx.os())
        });
        if let Some(h) = &hint
            && app.keyboard.keyboard
            && crate::point_keys::focus(&ctx).is_none()
        {
            entered = Some((r, h.clone()));
        }
        resp.widget_info(|| WidgetInfo::selected(Role::Figure, true, selected, &s.label));
        ctx.accesskit_node_builder(wid, |node| {
            node.set_selected(selected);
            if read_only {
                node.set_read_only();
            }
            let said: Vec<&str> = [&s.alt, &s.note, &hint]
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect();
            if !said.is_empty() {
                node.set_description(said.join(". "));
            }
        });
        crate::keyboard::place(&ctx, ui.unique_id(), wid, k, n);
        app.keyboard.visuals.push((wid, s.name.clone()));
    }
    if let Some((at, words)) = entered {
        hint(app, ui, at, words);
    }
    // the focused visual went away (removed, cut, hidden): the focus goes to the page
    if let Some(f) = ctx.memory(|m| m.focused())
        && app.keyboard.prev_visuals.iter().any(|(id, _)| *id == f)
        && !app.keyboard.visuals.iter().any(|(id, _)| *id == f)
        && let Some(p) = app.keyboard.page
    {
        ctx.memory_mut(|m| m.request_focus(p));
    }
}

/// The words of the keys under the focused visual, over its foot when there is no room below: a screen
/// reader has them in the visual's description.
fn hint(app: &App, ui: &Ui, visual: Rect, words: String) {
    let t = crate::theme::Tokens::of(app.prefs.theme);
    let screen = ui.clip_rect().shrink(4.0);
    let text = ui.painter().layout(
        words,
        crate::theme::font(12.0),
        t.text,
        (screen.width() - 16.0).max(1.0),
    );
    let size = text.size() + egui::vec2(16.0, 8.0);
    let top = (visual.max.y + 4.0).min(screen.max.y - size.y);
    let left = visual
        .min
        .x
        .clamp(screen.min.x, (screen.max.x - size.x).max(screen.min.x));
    let plate = Rect::from_min_size(egui::pos2(left, top), size);
    let over = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        Id::unique("bicraft-visual-keys"),
    ));
    let line = egui::Stroke::new(1.0, t.border);
    over.rect(plate, 4.0, t.card, line, egui::StrokeKind::Inside);
    over.galley(plate.min + egui::vec2(8.0, 4.0), text, t.text);
}

/// Escape on a focused visual: the focus goes back to the page and the selection is cleared,
/// as Escape clears it on the page.
pub fn leave(app: &mut App, ctx: &Context) {
    if let Some(p) = app.keyboard.page_prev {
        ctx.memory_mut(|m| m.request_focus(p));
    }
    app.cmd.visual = None;
    app.cmd.more.clear();
}

/// The report page's accessible name: "Report page: <its name>".
pub fn page_label(app: &App) -> String {
    let l = app.lang;
    let active = app.active_page();
    let shown = app
        .page_names()
        .into_iter()
        .nth(active)
        .map(|(_, label, _)| label)
        .unwrap_or_default();
    crate::tr!(l, "Report page: {name}", "Page du rapport : {name}", name = shown)
}

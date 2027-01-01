//! A slicer's items in the accessibility tree and from the keyboard (G173, docs/dev/interface.md
//! "What a screen reader is told"): each item of a list, new list, tile or button
//! slicer that the page shows ("Select all" too) is a check box, or a radio button when the
//! slicer is single select, named after its value with its checked state and its place among the
//! items, inside a group named after the slicer (under the slicer's own node,
//! `crate::visual_focus`). From the focused slicer, Ctrl+Right enters its items
//! (`crate::point_keys`); the arrows move between them (tiles in reading order), Home and End go
//! to the first and the last, Space selects the focused item as a click does, Ctrl+Space adds it
//! as Ctrl+click does, and Escape gives the focus back to the slicer. The focused item holds
//! egui's focus and a ring in the theme's `focus` token; an item past the ones shown scrolls the
//! slicer to it (`crate::visual_scroll::reveal`). An item of several fields with others under it opens with the
//! Right arrow and closes with the Left one. A change made from the keyboard is said in the
//! status bar, the polite live region. The items are the renderer's (`Hit::check`); the focus is
//! view state (egui memory), a selection the click's own `view.interact` action.
//! Role: interact slicer (ui)

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Context, EventFilter, Id, Key, Modifiers, Rect, Sense, Ui, UiBuilder, WidgetInfo};
use serde_json::Value;

use crate::App;
use bicraft_render::hits::{Check, HitAction};

/// Most slicer items laid over a page.
const MAX_ITEMS: usize = 5_000;

/// The keys a focused item keeps from egui's focus moves: the arrows and Escape (Tab still
/// leaves the items).
const LOCK: EventFilter = EventFilter {
    tab: false,
    horizontal_arrows: true,
    vertical_arrows: true,
    escape: true,
};

/// One item drawn on the page shown.
#[derive(Debug, Clone)]
struct Item {
    visual: String,
    check: Check,
    /// Of an item with others under it: the action of its arrow.
    arrow: Option<Value>,
    action: Arc<Value>,
    ctrl: bool,
    /// Report pixels.
    rect: Rect,
}

impl Item {
    /// The action a click sends, with Ctrl or not.
    fn action(&self, ctrl: bool) -> Value {
        let mut a = Value::clone(&self.action);
        if self.ctrl
            && let Some(o) = a.as_object_mut()
        {
            o.insert("ctrl".into(), Value::Bool(ctrl));
        }
        a
    }
}

/// The item the keyboard is on: its slicer, its index among the slicer's items, and whether its
/// widget still has to take the focus (it was not drawn yet, or the focus moved to it).
#[derive(Debug, Clone, PartialEq)]
struct At {
    visual: String,
    index: usize,
    pending: bool,
}

/// A change the keyboard made, said once the page drawn from the next snapshot shows it (`seq`:
/// the snapshot of the page shown when the key was pressed).
#[derive(Debug, Clone, PartialEq)]
struct Said {
    visual: String,
    index: usize,
    seq: u64,
}

fn at_id() -> Id {
    Id::unique("bicraft-slicer-item-at")
}

fn said_id() -> Id {
    Id::unique("bicraft-slicer-item-said")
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

/// The widget id of item `index` of slicer `visual`.
pub fn id(visual: &str, index: usize) -> Id {
    Id::unique("bicraft-slicer-item").with((visual, index))
}

/// The id of the group that holds slicer `visual`'s items.
pub fn group_id(visual: &str) -> Id {
    Id::unique("bicraft-slicer-items").with(visual)
}

/// The slicer items of the page shown, in the order drawn.
fn items(app: &App) -> Vec<Item> {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .filter_map(|h| {
            let check = h.check.clone()?;
            let HitAction::Send { action, ctrl } = &h.action else {
                return None;
            };
            let (x, y, w, hh) = h.shape.bounds();
            Some(Item {
                visual: h.visual.clone(),
                arrow: arrow_of(&check, action),
                check,
                action: action.clone(),
                ctrl: *ctrl,
                rect: Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, hh)),
            })
        })
        .take(MAX_ITEMS)
        .collect()
}

/// The action that opens or closes the item whose click is `toggle`, when it has others under it.
fn arrow_of(check: &Check, toggle: &Value) -> Option<Value> {
    let (_, open) = check.level?;
    let open = open?;
    let of = |k: &str| toggle.get(k).cloned().unwrap_or(Value::Null);
    Some(
        serde_json::json!({"action": "slicer_open", "page": of("page"), "visual": of("visual"),
                            "path": of("path"), "open": !open}),
    )
}

/// Whether [`enter`] finds something in `visual`: items, or a list to open.
pub fn enters(app: &App, visual: &str) -> bool {
    items(app).iter().any(|i| i.visual == visual)
        || app.shown.as_ref().is_some_and(|(_, img)| {
            img.as_ref().is_ok_and(|img| {
                img.hits.iter().any(|hit| {
                    hit.visual == visual
                        && matches!(&hit.action, HitAction::Popup(p)
                            if p.get("kind").and_then(Value::as_str) == Some("dropdown"))
                })
            })
        })
}

/// Ctrl+Right on slicer `visual`: the keyboard enters its items, on the first one shown; a
/// dropdown slicer opens its list, the first item focused. False when it shows none.
pub fn enter(app: &mut App, ctx: &Context, visual: &str) -> bool {
    let Some(first) = items(app)
        .into_iter()
        .filter(|i| i.visual == visual)
        .map(|i| i.check.index)
        .min()
    else {
        return open_dropdown(app, visual);
    };
    set_at(
        ctx,
        Some(At {
            visual: visual.to_string(),
            index: first,
            pending: true,
        }),
    );
    ctx.request_repaint();
    true
}

/// Opens dropdown slicer `visual`'s list under its box, as a click does, from the keyboard.
fn open_dropdown(app: &mut App, visual: &str) -> bool {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return false;
    };
    let Some((spec, (x, y, _, h))) = img.hits.iter().find_map(|hit| match &hit.action {
        HitAction::Popup(p)
            if hit.visual == visual && p.get("kind").and_then(Value::as_str) == Some("dropdown") =>
        {
            Some((p.clone(), hit.shape.bounds()))
        }
        _ => None,
    }) else {
        return false;
    };
    let Some(placed) = app.placed else {
        return false;
    };
    let at = placed.rect.min + egui::vec2(x, y + h) * placed.zoom;
    app.open_popup_from_keys(spec, at);
    true
}

/// What the arrow of item `name` does.
pub fn arrow_words(l: crate::i18n::Lang, open: bool, name: &str) -> String {
    if open {
        crate::tr!(l, "Collapse {name}", "Réduire {name}", name)
    } else {
        crate::tr!(l, "Expand {name}", "Développer {name}", name)
    }
}

/// Lays the slicers' items over the page (`page` on screen at `zoom`) as accessible widgets, and
/// runs the keys of the focused one.
pub fn controls(app: &mut App, ui: &Ui, page: Rect, zoom: f32) {
    let ctx = ui.ctx().clone();
    let all = items(app);
    let now = at(&ctx);
    if all.is_empty() {
        if now.is_some() {
            set_at(&ctx, None);
        }
        return;
    }
    announce(app, &ctx, &all);
    let names = crate::visual_focus::order(app)
        .map(|(_, s)| s)
        .unwrap_or_default();
    let focused = ctx.memory(|m| m.focused());
    let mut visuals: Vec<&str> = Vec::new();
    for i in &all {
        if !visuals.contains(&i.visual.as_str()) {
            visuals.push(&i.visual);
        }
    }
    // the item that holds the focus, and the one the keyboard moved to, drawn this frame
    let mut holder: Option<(Item, Rect)> = None;
    let mut target: Option<Id> = None;
    for v in visuals {
        let mine: Vec<&Item> = all.iter().filter(|i| i.visual == v).collect();
        let span = mine.iter().fold(Rect::NOTHING, |r, i| {
            r.union(crate::canvas::to_screen(page, zoom, i.rect))
        });
        let radio = mine.iter().any(|i| i.check.radio);
        let name = names.iter().find(|s| s.name == v).map_or(v, |s| s.label.as_str());
        let group = Ui::new(
            ctx.clone(),
            group_id(v),
            UiBuilder::new()
                .layer_id(ui.layer_id())
                .max_rect(span)
                .accessibility_parent(crate::visual_focus::id(v))
                .accessibility_role(if radio { Role::RadioGroup } else { Role::Group })
                .accessibility_label(name),
        );
        for i in mine {
            let wid = id(v, i.check.index);
            let current = now
                .as_ref()
                .is_some_and(|a| a.visual == v && a.index == i.check.index);
            // only the keyboard's item takes the focus (Tab passes over the others)
            let sense = if current || focused == Some(wid) {
                Sense::focusable_noninteractive()
            } else {
                Sense::hover()
            };
            let r = crate::canvas::to_screen(page, zoom, i.rect);
            let resp = group.interact(r, wid, sense);
            let c = &i.check;
            let role = if c.radio {
                Role::RadioButton
            } else {
                Role::CheckBox
            };
            resp.widget_info(|| match c.state {
                0 | 1 => WidgetInfo::selected(role, true, c.state == 1, &c.label),
                // "Select all" with some items selected: mixed
                _ => WidgetInfo::labeled(role, true, &c.label),
            });
            if let Some((level, open)) = c.level {
                ctx.accesskit_node_builder(wid, |n| {
                    n.set_level(level);
                    if let Some(open) = open {
                        n.set_expanded(open);
                    }
                });
            }
            crate::keyboard::place(&ctx, group.unique_id(), wid, c.index, c.count);
            if current && now.as_ref().is_some_and(|a| a.pending) {
                target = Some(wid);
            }
            if resp.has_focus() {
                holder = Some(((*i).clone(), r));
            }
        }
    }
    if let Some(wid) = target {
        ctx.memory_mut(|m| {
            m.request_focus(wid);
            m.set_focus_lock_filter(wid, LOCK);
        });
        if let Some(mut a) = now.clone() {
            a.pending = false;
            set_at(&ctx, Some(a));
        }
    }
    let Some((item, r)) = holder else {
        // the focus left the items (Tab, a click, a pane): the keyboard is no longer in them
        if now.as_ref().is_some_and(|a| !a.pending) && target.is_none() {
            set_at(&ctx, None);
        }
        return;
    };
    crate::gantt_ui::focus_ring(ui, r);
    // a move not drawn yet (the slicer scrolling to it) goes on from the keyboard's item
    let from = now
        .filter(|a| a.visual == item.visual)
        .map_or(item.check.index, |a| a.index);
    keys(app, ui, &all, &item, from);
}

/// The keys of the focused item `item`; the arrows, Home and End move from item `from`.
fn keys(app: &mut App, ui: &Ui, all: &[Item], item: &Item, from: usize) {
    let ctx = ui.ctx().clone();
    let wid = id(&item.visual, item.check.index);
    ctx.memory_mut(|m| {
        m.set_focus_lock_filter(wid, LOCK);
    });
    let last = item.check.count.saturating_sub(1);
    let k = item.check.index;
    let mut to = from.min(last);
    let rtl = app.reads_rtl(&item.visual);
    // an item with others under it opens with the arrow that goes in, and closes with the other, as a tree
    if let (Some(arrow), Some((_, Some(open)))) = (&item.arrow, item.check.level) {
        let key = if rtl != open {
            Key::ArrowLeft
        } else {
            Key::ArrowRight
        };
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            app.interact(arrow.clone());
            app.status = arrow_done(app.lang, !open, &item.check.label);
            ctx.request_repaint();
            return;
        }
    }
    for (key, back) in [
        (Key::ArrowLeft, !rtl),
        (Key::ArrowUp, true),
        (Key::ArrowRight, rtl),
        (Key::ArrowDown, false),
    ] {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            to = if back {
                to.saturating_sub(1)
            } else {
                to.saturating_add(1).min(last)
            };
        }
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Home)) {
        to = 0;
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::End)) {
        to = last;
    }
    let add = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Space));
    let pick = !add
        && ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Space) || i.consume_key(Modifiers::NONE, Key::Enter)
        });
    if add || pick {
        ctx.data_mut(|d| {
            d.insert_temp(
                said_id(),
                Said {
                    visual: item.visual.clone(),
                    index: k,
                    seq: shown_seq(app),
                },
            )
        });
        app.interact(item.action(add));
        ctx.request_repaint();
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        set_at(&ctx, None);
        ctx.memory_mut(|m| m.request_focus(crate::visual_focus::id(&item.visual)));
        ctx.request_repaint();
        return;
    }
    if to == from {
        return;
    }
    set_at(
        &ctx,
        Some(At {
            visual: item.visual.clone(),
            index: to,
            pending: true,
        }),
    );
    // an item past the ones shown: the slicer scrolls to its row
    if !all.iter().any(|i| i.visual == item.visual && i.check.index == to) {
        let row = to / item.check.per_row.max(1);
        crate::visual_scroll::reveal(app, &item.visual, row);
    }
    ctx.request_repaint();
}

/// What the keyboard did of item `name`: it is open, or closed.
fn arrow_done(l: crate::i18n::Lang, open: bool, name: &str) -> String {
    if open {
        crate::tr!(l, "{name}: expanded", "{name} : développé", name)
    } else {
        crate::tr!(l, "{name}: collapsed", "{name} : réduit", name)
    }
}

/// The snapshot the page shown was drawn from.
fn shown_seq(app: &App) -> u64 {
    app.shown.as_ref().map_or(0, |(k, _)| k.seq)
}

/// Says through the status bar (the live region) the state of the item the keyboard changed,
/// once the page drawn from a newer snapshot shows it.
fn announce(app: &mut App, ctx: &Context, all: &[Item]) {
    let Some(s) = ctx.data(|d| d.get_temp::<Said>(said_id())) else {
        return;
    };
    if shown_seq(app) == s.seq {
        return;
    }
    ctx.data_mut(|d| d.remove::<Said>(said_id()));
    let Some(i) = all
        .iter()
        .find(|i| i.visual == s.visual && i.check.index == s.index)
    else {
        return;
    };
    let l = app.lang;
    let state = match i.check.state {
        0 => l.t("not selected", "non sélectionné"),
        1 => l.t("selected", "sélectionné"),
        _ => l.t("partly selected", "partiellement sélectionné"),
    };
    app.status = format!("{}: {state}", i.check.label);
    // the focused box says its new state itself
    if ctx.memory(|m| m.has_focus(id(&s.visual, s.index))) {
        app.said_by_focus = Some(app.status.clone());
    }
}

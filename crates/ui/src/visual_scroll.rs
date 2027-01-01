//! The scroll bar of a visual whose items overflow it (#35): a table's or matrix's rows, a
//! multi-row card's cards, a chart's categories (column, bar, line, area, combo charts, a
//! waterfall's steps, a funnel's stages) or its small multiples (by rows of panels), the entries of
//! its legend, a slicer's items, laid as a
//! widget over the drawn page, down or sideways as the renderer drew it. Its thumb drags, a click on its track pages towards the click, the mouse wheel over
//! the visual scrolls its items (the page when they are at their end; a sideways bar takes the
//! sideways wheel and Shift with the wheel, and the plain wheel when the visual has no bar down),
//! and the scroll bar takes the keyboard focus (Tab) with the arrows along it, Page Up / Page
//! Down, Home and End; Page Up / Page Down also scroll the visual itself when it has the focus
//! (`crate::visual_focus`; its arrows move it). A press on the scroll bar scrolls, in the Report
//! view, focus mode, Reading view and on the phone canvas, and never starts a move of the
//! selected visual. The first item shown is the app's view state ([`App::scroll`], drawn by the
//! renderer), never in the file. Every move counts from that position, not from the page image on
//! screen, which shows an older one while the page is drawn again; the thumb is drawn at it at
//! once ([`follow`]). The renderer's hit map says where each scroll bar is
//! (`scroll_view` regions, `bicraft_render::hits::scroll_view`).
//!
//! In Reading view and focus mode, where a drag moves no visual, a finger scrolls the items it is on.
//!
//! An organization chart's tree larger than its visual has a bar along each side it overflows, and
//! is also dragged itself where a drag moves no visual (Reading view, focus mode); a button over
//! the one the renderer draws takes it back to its start (`tree_reset` regions).
//! Role: navigate visual (ui)

use egui::{Color32, Id, Key, Modifiers, Pos2, Rect, Sense, Ui, Vec2};
use serde_json::Value;

use crate::App;
use crate::gantt_ui::{drag_lines, focus_ring};
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use bicraft_render::hits::{Hit, HitAction};

/// Most visuals of a page whose scroll bars are laid over it.
const MAX_BARS: usize = 200;

/// One visual's scroll bar, from its `scroll_view` region (report pixels).
#[derive(Debug, Clone)]
struct Area {
    visual: String,
    /// Where the reader's position is kept in [`App::scroll`] (the visual's name, or its second
    /// position's key for a grid's columns).
    key: String,
    unit: String,
    /// The bar runs sideways.
    across: bool,
    /// A sideways bar in a visual that reads from right to left: the first item is at its right.
    reversed: bool,
    /// The visual's items and their bar (where the wheel scrolls), in report pixels.
    area: Rect,
    /// The first item at the reader's position ([`App::scroll`]: the image can still show an
    /// older one) and the last it can be, the items that fit whole, the items the renderer has
    /// (the scroll range) and the items of the whole result.
    first: usize,
    last: usize,
    shown: usize,
    count: usize,
    all: usize,
    /// An item's length along the bar.
    step: f32,
    /// The items one step scrolls (a row of small multiples' panels; 1 for others).
    per: usize,
    /// The scroll bar's strip, in report pixels; along it, from its start, the track (start and
    /// length) and the thumb as the image shows it.
    bar: Rect,
    track: (f32, f32),
    drawn_at: f32,
    thumb_len: f32,
}

impl Area {
    /// The scroll bar of a chart's legend, beside the chart's own: it scrolls under the pointer
    /// and with its own focus, the chart's under the rest of the visual and with its focus.
    fn of_legend(&self) -> bool {
        self.unit == "entries"
    }

    /// A bar of an organization chart's tree: its items are steps.
    fn of_tree(&self) -> bool {
        self.unit == "tree"
    }

    /// The first item shown after scrolling `by` steps of [`Area::per`] items (negative: up) from
    /// item `from`, within the items given.
    fn scrolled(&self, from: usize, by: i64) -> usize {
        let n = usize::try_from(by.unsigned_abs())
            .unwrap_or(usize::MAX)
            .saturating_mul(self.per.max(1));
        if by < 0 {
            from.min(self.last).saturating_sub(n)
        } else {
            from.saturating_add(n).min(self.last)
        }
    }

    /// The steps a page scrolls: the items shown.
    fn page(&self) -> i64 {
        i64::try_from((self.shown / self.per.max(1)).max(1)).unwrap_or(1)
    }

    /// The track's length the thumb does not take, and the steps beyond the view it stands for.
    fn free(&self) -> (f32, usize) {
        let beyond = if self.of_legend() {
            self.last
        } else {
            self.all.max(self.count).saturating_sub(self.shown)
        };
        ((self.track.1 - self.thumb_len).max(0.0), beyond.max(1))
    }

    /// Where the thumb starts along the strip at the reader's position, as the renderer places it
    /// (`bicraft_render::hits::ScrollView::thumb_at`).
    fn thumb_at(&self) -> f32 {
        let (free, beyond) = self.free();
        let past = (free * (self.first as f32 / beyond as f32)).clamp(0.0, free);
        self.track.0 + if self.reversed { free - past } else { past }
    }

    /// The part of the strip from `at`, `len` long, along the bar (report pixels).
    fn part(&self, at: f32, len: f32) -> Rect {
        let b = self.bar;
        if self.across {
            Rect::from_min_size(Pos2::new(b.min.x + at, b.min.y), Vec2::new(len, b.height()))
        } else {
            Rect::from_min_size(Pos2::new(b.min.x, b.min.y + at), Vec2::new(b.width(), len))
        }
    }

    /// The scroll bar's accessible name: what scrolls and the items in view.
    fn label(&self, l: Lang, name: Option<&str>) -> String {
        let all = self.all.max(self.count);
        if self.of_tree() {
            // its steps are no items: how far it is moved
            let what = if self.across {
                l.t("Move the tree sideways", "Déplacer l'arbre sur le côté")
            } else {
                l.t("Move the tree up or down", "Déplacer l'arbre de haut en bas")
            };
            return format!("{what} {} %", self.first * 100 / self.last.max(1));
        }
        let named;
        let what = match self.unit.as_str() {
            // a slicer's bar is named after the slicer (`name`, its name on the canvas)
            "items" => match name {
                Some(n) => {
                    named = crate::tr!(l, "Scroll {n}: items", "Faire défiler {n} : éléments", n);
                    named.as_str()
                }
                None => l.t("Scroll the items: items", "Faire défiler les éléments : éléments"),
            },
            "cards" => l.t("Scroll the cards: cards", "Faire défiler les cartes : cartes"),
            "columns" => l.t(
                "Scroll the columns: columns",
                "Faire défiler les colonnes : colonnes",
            ),
            "categories" => l.t(
                "Scroll the categories: categories",
                "Faire défiler les catégories : catégories",
            ),
            // a legend is named after its visual, which can have another bar
            "entries" => match name {
                Some(n) => {
                    named = crate::tr!(
                        l,
                        "Scroll the legend of {n}: entries",
                        "Faire défiler la légende de {n} : entrées",
                        n
                    );
                    named.as_str()
                }
                None => l.t("Scroll the legend: entries", "Faire défiler la légende : entrées"),
            },
            "multiples" => l.t(
                "Scroll the small multiples: small multiples",
                "Faire défiler les multiples : multiples",
            ),
            _ => l.t("Scroll the rows: rows", "Faire défiler les lignes : lignes"),
        };
        format!(
            "{what} {}–{} / {all}",
            self.first.saturating_add(1),
            self.first.saturating_add(self.shown).min(all)
        )
    }
}

fn num(m: &Value, k: &str) -> f32 {
    m.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0) as f32
}

fn count(m: &Value, k: &str) -> usize {
    m.get(k)
        .and_then(Value::as_u64)
        .and_then(|x| usize::try_from(x).ok())
        .unwrap_or(0)
}

fn rect_of(h: &Hit) -> Rect {
    let (x, y, w, hh) = h.shape.bounds();
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, hh))
}

/// The scrolling visuals of the page shown.
fn areas(app: &App) -> Vec<Area> {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return Vec::new();
    };
    img.hits
        .iter()
        .take(bicraft_render::hits::MAX_HITS)
        .filter_map(|h| match &h.action {
            HitAction::Menu(m) if m.get("kind").and_then(Value::as_str) == Some("scroll_view") => {
                let bar = rect_of(h);
                let area = Rect::from_min_size(
                    bar.min + Vec2::new(num(m, "area_x"), num(m, "area_y")),
                    Vec2::new(num(m, "area_w").max(1.0), num(m, "area_h").max(1.0)),
                );
                let key = m
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or(&h.visual)
                    .to_string();
                let (shown, count, per) = (
                    count(m, "shown").max(1),
                    count(m, "count"),
                    count(m, "per").max(1),
                );
                // not moved yet: a tree opens on its root (`start`), the others on their first item
                let held = app.scroll.get(&key).copied().unwrap_or(self::count(m, "start"));
                let mut last = match m.get("last") {
                    // a legend: its entries in view change with their names' widths
                    Some(_) => self::count(m, "last"),
                    None => count.saturating_sub(shown).div_ceil(per).saturating_mul(per),
                };
                if app.rows.waits_for_first(&h.visual) {
                    // its scroll range is not known yet: the position held stays
                    last = last.max(held);
                }
                Some(Area {
                    visual: h.visual.clone(),
                    key,
                    unit: m
                        .get("unit")
                        .and_then(Value::as_str)
                        .unwrap_or("rows")
                        .to_string(),
                    across: m.get("across").and_then(Value::as_bool).unwrap_or(false),
                    reversed: m.get("reversed").and_then(Value::as_bool).unwrap_or(false),
                    area,
                    first: held.min(last) / per * per,
                    last,
                    shown,
                    count,
                    all: self::count(m, "all"),
                    step: num(m, "step").max(1.0),
                    per,
                    bar,
                    track: (num(m, "track_at"), num(m, "track_len")),
                    drawn_at: num(m, "thumb_at"),
                    thumb_len: num(m, "thumb_len"),
                })
            }
            _ => None,
        })
        .take(MAX_BARS)
        .collect()
}

/// The presses of `keys` this frame, consumed, repeated ones each.
fn presses(ui: &Ui, keys: &[Key]) -> Vec<Key> {
    ui.ctx().input_mut(|i| {
        keys.iter()
            .flat_map(|k| {
                let n = i
                    .count_and_consume_key(Modifiers::NONE, *k)
                    .saturating_add(i.count_and_consume_key(Modifiers::SHIFT, *k));
                std::iter::repeat_n(*k, n)
            })
            .collect()
    })
}

/// Draws the thumb of scroll bar `a` at the reader's position while the page image on screen still
/// shows an older one, from the image itself: a slice of the track over the old thumb, then the
/// thumb at its new place.
fn follow(app: &App, ui: &Ui, page_rect: Rect, zoom: f32, a: &Area) {
    let Some((_, texture)) = app.texture.as_ref() else {
        return;
    };
    let (from, to) = (a.drawn_at, a.thumb_at());
    let moved = (to - from).abs() * zoom;
    if moved.is_nan() || moved < 0.5 || page_rect.width() <= 0.0 || page_rect.height() <= 0.0 {
        return;
    }
    let screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let uv = |r: Rect| {
        let at = |p: Pos2| ((p - page_rect.min) / page_rect.size()).to_pos2();
        let r = screen(r);
        Rect::from_min_max(at(r.min), at(r.max))
    };
    // the track where the thumb is not: the middle of its longer free side
    let (start, end) = (a.track.0, a.track.0 + a.track.1);
    let (above, below) = (from - start, end - from - a.thumb_len);
    let bare = if above > below {
        start + above / 2.0
    } else {
        end - below / 2.0
    };
    let painter = ui
        .painter()
        .with_clip_rect(screen(a.bar).intersect(ui.clip_rect()));
    // a pixel more on each side: the thumb's smoothed ends
    let (edge, len) = (1.0 / zoom.max(1e-3), a.thumb_len);
    let thumb = |at: f32| a.part(at - edge, len + 2.0 * edge);
    painter.image(
        texture.id(),
        screen(thumb(from)),
        uv(a.part(bare, 0.0)),
        Color32::WHITE,
    );
    painter.image(texture.id(), screen(thumb(to)), uv(thumb(from)), Color32::WHITE);
}

fn bar_id(ui: &Ui, key: &str, k: usize) -> Id {
    ui.scope_id().with(("bicraft-visual-scroll", key, k))
}

/// Lays the button that takes a moved tree back to its start over the one the renderer drew.
/// Returns whether the pointer is on it.
fn tree_reset(app: &mut App, ui: &Ui, bars: &[Area], to_screen: &dyn Fn(Rect) -> Rect) -> bool {
    let Some((_, Ok(img))) = app.shown.as_ref() else {
        return false;
    };
    let buttons: Vec<(String, Rect)> = img
        .hits
        .iter()
        .take(bicraft_render::hits::MAX_HITS)
        .filter(|h| {
            matches!(&h.action, HitAction::Menu(m) if m.get("kind").and_then(Value::as_str) == Some("tree_reset"))
        })
        .map(|h| (h.visual.clone(), to_screen(rect_of(h))))
        .collect();
    let mut on = false;
    let label = app.lang.t("Back to the start", "Revenir au début");
    for (visual, rect) in buttons {
        let id = ui.scope_id().with(("bicraft-tree-reset", &visual));
        let resp = ui.interact(rect, id, Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if resp.has_focus() {
            focus_ring(ui, rect);
        }
        if resp.hovered() {
            on = true;
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            let had = resp.has_focus();
            for (k, a) in bars.iter().enumerate().filter(|(_, a)| a.visual == visual) {
                app.scroll.remove(&a.key);
                if had {
                    // the button goes: the keyboard goes on from the tree's bar
                    ui.memory_mut(|m| m.request_focus(bar_id(ui, &a.key, k)));
                }
            }
            ui.ctx().request_repaint();
        }
    }
    on
}

/// Moves a tree under a drag that starts on it, and the items of any visual under a finger, where a
/// drag moves no visual: in Reading view and focus mode. Returns whether one is moving.
fn items_drag(app: &mut App, ui: &Ui, bars: &[Area], zoom: f32, to_screen: &dyn Fn(Rect) -> Rect) -> bool {
    if !crate::focus::active(app) && crate::canvas::editable(app) {
        return false;
    }
    // the finger moves the page itself (crate::phone)
    if crate::phone::moves(app) {
        return false;
    }
    let mut on = false;
    let mut last: Option<&str> = None;
    // (one finger: two zoom)
    let finger = ui.input(|i| i.any_touches() && i.multi_touch().is_none());
    for a in bars.iter().filter(|a| !a.of_legend()) {
        // the bars of a visual follow each other
        if last == Some(a.visual.as_str()) {
            continue;
        }
        last = Some(&a.visual);
        let own = || bars.iter().filter(|b| b.visual == a.visual && !b.of_legend());
        let id = ui.scope_id().with(("bicraft-items-drag", &a.visual));
        let (pressed, down, pos) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
            )
        });
        if pressed
            && let Some(p) = pos
            && (a.of_tree() || finger)
            && ui.rect_contains_pointer(to_screen(a.area))
            // (a bar is dragged itself)
            && !bars.iter().any(|b| ui.rect_contains_pointer(to_screen(b.bar)))
        {
            let from: Vec<usize> = own().map(|b| b.first).collect();
            ui.data_mut(|d| d.insert_temp(id, (from, p)));
        }
        let Some((from, origin)) = ui.data(|d| d.get_temp::<(Vec<usize>, Pos2)>(id)) else {
            continue;
        };
        if !down {
            ui.data_mut(|d| d.remove::<(Vec<usize>, Pos2)>(id));
            continue;
        }
        if !ui.input(|i| i.pointer.is_decidedly_dragging()) {
            continue;
        }
        on = true;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let by = pos.unwrap_or(origin) - origin;
        for (b, from) in own().zip(from) {
            // the items follow the pointer: what is ahead comes in as it moves back
            let along = if b.across { by.x } else { by.y };
            let back = if b.reversed { along } else { -along };
            let to = b.scrolled(from, (back / (b.step * zoom).max(1e-3)).round() as i64);
            // at their end the items leave the finger to the page
            if to != from {
                crate::phone::take(app);
            }
            if to != b.first {
                app.scroll.insert(b.key.clone(), to);
                ui.ctx().request_repaint();
            }
        }
    }
    on
}

/// Lays the scroll bars of the page's overflowing visuals over the page (`page_rect` on screen at
/// `zoom`) and scrolls the one used. Returns whether the pointer is on one.
pub fn controls(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let l = app.lang;
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let focused_visual = crate::visual_focus::focused(app, ui.ctx());
    let all = areas(app);
    // a visual with a bar down: its sideways bar leaves the plain wheel and Page Up / Down to it
    let has_down = |v: &str| all.iter().any(|a| !a.across && !a.of_legend() && a.visual == v);
    // over a legend that scrolls, the wheel is the legend's
    let over_legend: Vec<&str> = all
        .iter()
        .filter(|a| a.of_legend() && ui.rect_contains_pointer(to_screen(a.area)))
        .map(|a| a.visual.as_str())
        .collect();
    // a slicer's and a legend's scroll bars are named after their visual
    let names = if all.iter().any(|a| a.unit == "items" || a.of_legend()) {
        crate::visual_focus::order(app)
            .map(|(_, s)| s)
            .unwrap_or_default()
    } else {
        std::sync::Arc::default()
    };
    let mut on = tree_reset(app, ui, &all, &to_screen);
    on |= items_drag(app, ui, &all, zoom, &to_screen);
    for (k, a) in all.iter().enumerate() {
        let start = a.first;
        let mut a = a.clone();
        let screen = to_screen(a.bar);
        let id = bar_id(ui, &a.key, k);
        let resp = ui.interact(screen, id, Sense::click_and_drag());
        let name = names
            .iter()
            .find(|s| s.name == a.visual)
            .map(|s| s.label.as_str());
        let label = a.label(l, name);
        resp.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::ScrollBar, true, &label);
            info.value = Some(a.first as f64);
            info
        });
        ui.ctx().accesskit_node_builder(id, |node| {
            node.set_min_numeric_value(0.0);
            node.set_max_numeric_value(a.count.saturating_sub(a.shown) as f64);
            node.set_numeric_value_step(a.per.max(1) as f64);
            node.set_orientation(if a.across {
                egui::accesskit::Orientation::Horizontal
            } else {
                egui::accesskit::Orientation::Vertical
            });
        });
        // in a visual read from right to left, what moves right along the bar goes back
        let ahead: i8 = if a.reversed { -1 } else { 1 };
        let (back, forth) = if a.reversed {
            (Key::ArrowRight, Key::ArrowLeft)
        } else if a.across {
            (Key::ArrowLeft, Key::ArrowRight)
        } else {
            (Key::ArrowUp, Key::ArrowDown)
        };
        if resp.has_focus() {
            focus_ring(ui, screen);
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        vertical_arrows: !a.across,
                        horizontal_arrows: a.across,
                        ..Default::default()
                    },
                )
            });
            for key in presses(
                ui,
                &[back, forth, Key::PageUp, Key::PageDown, Key::Home, Key::End],
            ) {
                let by = match key {
                    k if k == back => -1,
                    k if k == forth => 1,
                    Key::PageUp => -a.page(),
                    Key::PageDown => a.page(),
                    Key::Home => i64::MIN / 2,
                    _ => i64::MAX / 2,
                };
                a.first = a.scrolled(a.first, by);
            }
        } else if focused_visual.as_deref() == Some(a.visual.as_str())
            && !a.of_legend()
            && (!a.across || !has_down(&a.visual))
        {
            // the visual itself has the focus: Page Up / Page Down scroll it (its arrows move it)
            for key in presses(ui, &[Key::PageUp, Key::PageDown]) {
                let by = if key == Key::PageUp { -a.page() } else { a.page() };
                a.first = a.scrolled(a.first, by);
            }
        }
        // the pointer's position and moves along the bar
        let along = |v: egui::Vec2| if a.across { v.x } else { v.y };
        let grab = id.with("grab");
        if resp.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
        {
            ui.data_mut(|d| d.insert_temp(grab, (a.first, along(p.to_vec2()))));
        }
        if (resp.dragged() || resp.drag_stopped())
            && let Some((from, origin)) = ui.data(|d| d.get_temp::<(usize, f32)>(grab))
            && let Some(p) = ui.input(|i| i.pointer.latest_pos())
        {
            // the thumb follows the pointer from where it was pressed: a step per (free track /
            // steps beyond the view) px
            let (free, beyond) = a.free();
            let steps = beyond.div_ceil(a.per.max(1)) as f64;
            let by = f64::from(along(p.to_vec2()) - origin) * f64::from(ahead) * steps
                / f64::from((free * zoom).max(1.0));
            a.first = a.scrolled(from, by.round() as i64);
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            // a click on the track pages towards it; on the thumb it does nothing
            let top = along(screen.min.to_vec2()) + a.thumb_at() * zoom;
            let at = along(p.to_vec2());
            if at < top {
                a.first = a.scrolled(a.first, -a.page() * i64::from(ahead));
            } else if at > top + a.thumb_len * zoom {
                a.first = a.scrolled(a.first, a.page() * i64::from(ahead));
            }
        }
        let dragging = resp.dragged();
        on |= resp.on_hover_text(&label).hovered() || dragging;
        // the mouse wheel over the visual: along the bar; a sideways bar also takes the plain
        // wheel when the visual has no bar down (Shift with the wheel scrolls sideways in egui)
        if ui.rect_contains_pointer(to_screen(a.area))
            && (a.of_legend() || !over_legend.contains(&a.visual.as_str()))
        {
            let d = ui.input(|i| i.smooth_scroll_delta());
            let delta = if a.across && (d.x != 0.0 || (has_down(&a.visual) && !a.of_legend())) {
                d.x * f32::from(ahead)
            } else {
                d.y
            };
            if delta != 0.0 {
                let wheel = ui.scope_id().with(("bicraft-visual-wheel", &a.key, k));
                let by = drag_lines(ui, wheel, -delta, (a.step * zoom).max(1.0));
                // at its end the visual lets the page scroll
                let room = if delta > 0.0 {
                    a.first > 0
                } else {
                    a.first < a.last
                };
                if room {
                    a.first = a.scrolled(a.first, by);
                    ui.ctx().input_mut(|i| {
                        if a.across && d.x != 0.0 {
                            i.smooth_scroll_delta.x = 0.0;
                        } else {
                            i.smooth_scroll_delta.y = 0.0;
                        }
                    });
                }
            }
        }
        if a.first != start {
            app.scroll.insert(a.key.clone(), a.first);
            ui.ctx().request_repaint();
        }
        follow(app, ui, page_rect, zoom, &a);
        if a.key == a.visual {
            reading_note(app, ui, &a, to_screen(a.area));
        }
    }
    on
}

/// Seconds a visual waits for its rows before it says so, and the least time the words stay.
const SAY_AFTER: f64 = 0.5;

/// Says on visual `a` (over its `area` on screen) that the rows the reader scrolled to are being
/// read, once they have been waited for [`SAY_AFTER`]; the words then stay as long at least, so
/// they do not blink, whatever the moves made meanwhile.
fn reading_note(app: &App, ui: &Ui, a: &Area, area: Rect) {
    let id = ui.scope_id().with(("bicraft-visual-reading", &a.key));
    let now = ui.input(|i| i.time);
    let since = ui.data(|d| d.get_temp::<f64>(id));
    let waits = app.rows.waits_for(&a.visual, a.first);
    if since.is_none() && waits {
        ui.data_mut(|d| d.insert_temp(id, now));
    }
    let waited = now - since.unwrap_or(now);
    if !waits && !(SAY_AFTER..2.0 * SAY_AFTER).contains(&waited) {
        if since.is_some() {
            ui.data_mut(|d| d.remove::<f64>(id));
        }
        return;
    }
    let next = if waited < SAY_AFTER {
        SAY_AFTER
    } else {
        2.0 * SAY_AFTER
    };
    if waited < next {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(next - waited));
    }
    if waited < SAY_AFTER {
        return;
    }
    let t = Tokens::of(app.prefs.theme);
    let text = app.lang.t("Reading the data…", "Lecture des données…");
    let words = ui
        .painter()
        .layout_no_wrap(text.to_string(), theme::font(12.0), t.text);
    let r = Rect::from_center_size(area.center(), words.size() + Vec2::new(20.0, 12.0));
    let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    p.rect(
        r,
        4.0,
        t.card,
        egui::Stroke::new(1.0, t.card_border),
        egui::StrokeKind::Inside,
    );
    p.galley(r.center() - words.size() / 2.0, words, t.text);
    let said = ui.interact(r, id, Sense::hover());
    crate::keyboard::live_region(ui.ctx(), said.id, text);
}

/// Scrolls visual `visual`'s items down or up so its scroll item `at` (a slicer's row the
/// keyboard moved to, `crate::slicer_items`) is in view; sideways when its only bar runs
/// sideways (a classic slicer's tiles).
pub fn reveal(app: &mut App, visual: &str, at: usize) {
    let Some(a) = areas(app)
        .into_iter()
        .filter(|a| a.visual == visual)
        .min_by_key(|a| a.across)
    else {
        return;
    };
    let first = if at < a.first {
        at
    } else if at >= a.first.saturating_add(a.shown) {
        at.saturating_add(1).saturating_sub(a.shown)
    } else {
        return;
    };
    app.scroll.insert(a.key, first.min(a.last));
}

/// The ways to what visual `visual`'s drawing has scrolled out of view, past what it shows and before it: each
/// bar's key, its name with the way it goes, whether it goes on, and the first item it shows then.
pub(crate) fn ways(app: &App, visual: &str) -> Vec<(String, String, bool, usize)> {
    let l = app.lang;
    let name = crate::visual_focus::label_of(app, visual);
    let mine = areas(app).into_iter().filter(|a| a.visual == visual);
    mine.flat_map(|a| {
        let what = a.label(l, name.as_deref());
        let on = a.scrolled(a.first, a.page());
        let back = a.scrolled(a.first, a.page().saturating_neg());
        let key = a.key;
        [(true, on), (false, back)]
            .into_iter()
            .filter(move |(_, to)| *to != a.first)
            .map(move |(further, to)| {
                let label = if further {
                    crate::tr!(l, "{what}, further", "{what}, plus loin", what = what)
                } else {
                    crate::tr!(l, "{what}, back", "{what}, en arrière", what = what)
                };
                (key.clone(), label, further, to)
            })
            .collect::<Vec<_>>()
    })
    .collect()
}

/// Before snapshot `next` replaces the shown one: a slicer whose search changed shows its
/// filtered list from the top, so its scroll position is dropped.
pub fn searched(app: &mut App, next: &Value) {
    if app.scroll.is_empty() {
        return;
    }
    let searches = |snap: &Value| -> Vec<(String, String)> {
        snap.pointer("/report/pages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.get("visuals").and_then(Value::as_array))
            .flatten()
            .filter_map(|v| {
                let search = v.pointer("/slicer/search").and_then(Value::as_str).unwrap_or("");
                Some((v.get("name")?.as_str()?.to_string(), search.to_string()))
            })
            .collect()
    };
    let before = app.loaded.as_ref().map(|l| searches(&l.snap)).unwrap_or_default();
    for (name, search) in searches(next) {
        let was = before
            .iter()
            .find(|(n, _)| *n == name)
            .map_or("", |(_, s)| s.as_str());
        if was != search {
            app.scroll.remove(&name);
        }
    }
}

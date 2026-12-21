//! The scroll bar of a visual whose items overflow it (#35): a table's or matrix's rows, a
//! multi-row card's cards, a chart's categories (column, bar, line, area, combo charts, a
//! waterfall's steps) or its small multiples (by rows of panels), a slicer's items, laid as a
//! widget over the drawn page, down or sideways as the renderer drew it. Its thumb drags, a click on its track pages towards the click, the mouse wheel over
//! the visual scrolls its items (the page when they are at their end; a sideways bar takes the
//! sideways wheel and Shift with the wheel, and the plain wheel when the visual has no bar down),
//! and the scroll bar takes the keyboard focus (Tab) with the arrows along it, Page Up / Page
//! Down, Home and End; Page Up / Page Down also scroll the visual itself when it has the focus
//! (`crate::visual_focus`; its arrows move it). A press on the scroll bar scrolls, in the Report
//! view, focus mode, Reading view and on the phone canvas, and never starts a move of the
//! selected visual. The first item shown is the app's view state ([`App::scroll`], drawn by the
//! renderer), never in the file. The renderer's hit map says where each scroll bar is
//! (`scroll_view` regions, `bicraft_render::hits::scroll_view`).
//! Role: navigate visual (ui)

use egui::{Key, Pos2, Rect, Sense, Ui, Vec2};
use serde_json::Value;

use crate::App;
use crate::gantt_ui::{drag_lines, focus_ring, pressed};
use crate::i18n::Lang;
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
    /// The visual's items and their bar (where the wheel scrolls), in report pixels.
    area: Rect,
    /// The first item shown, the items that fit whole, the items the renderer has (the scroll
    /// range) and the items of the whole result.
    first: usize,
    shown: usize,
    count: usize,
    all: usize,
    /// An item's length along the bar.
    step: f32,
    /// The items one step scrolls (a row of small multiples' panels; 1 for others).
    per: usize,
    /// The scroll bar's strip, in report pixels, and its thumb along it, from the strip's start.
    bar: Rect,
    thumb_at: f32,
    thumb_len: f32,
}

impl Area {
    /// The first item shown after scrolling `by` steps of [`Area::per`] items (negative: up),
    /// within the items given.
    fn scrolled(&self, by: i64) -> usize {
        let per = self.per.max(1);
        let last = self
            .count
            .saturating_sub(self.shown)
            .div_ceil(per)
            .saturating_mul(per);
        let first = self.first.min(last);
        let n = usize::try_from(by.unsigned_abs())
            .unwrap_or(usize::MAX)
            .saturating_mul(per);
        if by < 0 {
            first.saturating_sub(n)
        } else {
            first.saturating_add(n).min(last)
        }
    }

    /// The steps a page scrolls: the items shown.
    fn page(&self) -> i64 {
        i64::try_from((self.shown / self.per.max(1)).max(1)).unwrap_or(1)
    }

    /// The scroll bar's length along its axis.
    fn track(&self) -> f32 {
        if self.across {
            self.bar.width()
        } else {
            self.bar.height()
        }
    }

    /// The scroll bar's accessible name: what scrolls and the items in view.
    fn label(&self, l: Lang, name: Option<&str>) -> String {
        let all = self.all.max(self.count);
        let named;
        let what = match self.unit.as_str() {
            // a slicer's bar is named after the slicer (`name`, its name on the canvas)
            "items" => match name {
                Some(n) => {
                    named = format!(
                        "{} {n}: {}",
                        l.t("Scroll", "Faire défiler"),
                        l.t("items", "éléments")
                    );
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
                Some(Area {
                    visual: h.visual.clone(),
                    key: m
                        .get("key")
                        .and_then(Value::as_str)
                        .unwrap_or(&h.visual)
                        .to_string(),
                    unit: m
                        .get("unit")
                        .and_then(Value::as_str)
                        .unwrap_or("rows")
                        .to_string(),
                    across: m.get("across").and_then(Value::as_bool).unwrap_or(false),
                    area,
                    first: count(m, "first"),
                    shown: count(m, "shown").max(1),
                    count: count(m, "count"),
                    all: count(m, "all"),
                    step: num(m, "step").max(1.0),
                    per: count(m, "per").max(1),
                    bar,
                    thumb_at: num(m, "thumb_at"),
                    thumb_len: num(m, "thumb_len"),
                })
            }
            _ => None,
        })
        .take(MAX_BARS)
        .collect()
}

/// Lays the scroll bars of the page's overflowing visuals over the page (`page_rect` on screen at
/// `zoom`) and scrolls the one used. Returns whether the pointer is on one.
pub fn controls(app: &mut App, ui: &Ui, page_rect: Rect, zoom: f32) -> bool {
    let l = app.lang;
    let to_screen = |r: Rect| Rect::from_min_size(page_rect.min + r.min.to_vec2() * zoom, r.size() * zoom);
    let focused_visual = crate::visual_focus::focused(app, ui.ctx());
    let all = areas(app);
    // a visual with a bar down: its sideways bar leaves the plain wheel and Page Up / Down to it
    let has_down = |v: &str| all.iter().any(|a| !a.across && a.visual == v);
    // a slicer's scroll bar is named after the slicer
    let names = if all.iter().any(|a| a.unit == "items") {
        crate::visual_focus::order(app)
            .map(|(_, s)| s)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut on = false;
    for (k, a) in all.iter().enumerate() {
        let start = a.first;
        let mut first = start;
        let screen = to_screen(a.bar);
        let id = ui.scope_id().with(("bicraft-visual-scroll", &a.key, k));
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
        let (back, forth) = if a.across {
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
            let by = match pressed(
                ui,
                &[back, forth, Key::PageUp, Key::PageDown, Key::Home, Key::End],
            ) {
                Some(k) if k == back => -1,
                Some(k) if k == forth => 1,
                Some(Key::PageUp) => -a.page(),
                Some(Key::PageDown) => a.page(),
                Some(Key::Home) => i64::MIN / 2,
                Some(Key::End) => i64::MAX / 2,
                _ => 0,
            };
            if by != 0 {
                first = a.scrolled(by);
            }
        } else if focused_visual.as_deref() == Some(a.visual.as_str()) && (!a.across || !has_down(&a.visual))
        {
            // the visual itself has the focus: Page Up / Page Down scroll it (its arrows move it)
            match pressed(ui, &[Key::PageUp, Key::PageDown]) {
                Some(Key::PageUp) => first = a.scrolled(-a.page()),
                Some(Key::PageDown) => first = a.scrolled(a.page()),
                _ => {}
            }
        }
        // the pointer's position and moves along the bar
        let along = |v: egui::Vec2| if a.across { v.x } else { v.y };
        if resp.dragged() {
            // the thumb follows the pointer: a step per (free track / steps beyond the view) px
            let free = (a.track() - a.thumb_len).max(1.0) * zoom;
            let beyond = a.all.max(a.count).saturating_sub(a.shown).div_ceil(a.per.max(1));
            let per_item = free / beyond.max(1) as f32;
            let by = drag_lines(ui, id, along(resp.drag_delta()), per_item.max(1e-3));
            if by != 0 {
                first = a.scrolled(by);
            }
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            // a click on the track pages towards it; on the thumb it does nothing
            let top = along(screen.min.to_vec2()) + a.thumb_at * zoom;
            let at = along(p.to_vec2());
            if at < top {
                first = a.scrolled(-a.page());
            } else if at > top + a.thumb_len * zoom {
                first = a.scrolled(a.page());
            }
        }
        let dragging = resp.dragged();
        on |= resp.on_hover_text(&label).hovered() || dragging;
        // the mouse wheel over the visual: along the bar; a sideways bar also takes the plain
        // wheel when the visual has no bar down (Shift with the wheel scrolls sideways in egui)
        if ui.rect_contains_pointer(to_screen(a.area)) {
            let d = ui.input(|i| i.smooth_scroll_delta());
            let delta = if a.across && (d.x != 0.0 || has_down(&a.visual)) {
                d.x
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
                    a.first.saturating_add(a.shown) < a.count
                };
                if room {
                    first = a.scrolled(by);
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
        if first != start {
            app.scroll.insert(a.key.clone(), first);
            ui.ctx().request_repaint();
        }
    }
    on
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
    app.scroll
        .insert(a.key, first.min(a.count.saturating_sub(a.shown)));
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

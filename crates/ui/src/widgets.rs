//! The chrome's widgets: ribbon buttons and groups, icon toggles, the primary pill, pills, the
//! tab row, pane sections, the error bar (docs/dev/interface.md, "Widgets and dialogs").
//!
//! Ported from DeckCraft `crates/ui-egui/src/widgets.rs` and `status.rs` @ 0ec0cc5 (MIT OR
//! Apache-2.0, © 2026 ArtCraft Team and the DeckCraft contributors): `bg`, `big_button`,
//! `wrap_label`, `chevron`, `small_button`, `icon_toggle`, `group`, `separator`, `section`,
//! `small_icon`. New for BIcraft: `primary`, `pill`, `tab`, `error_bar`, `card`, `switch`,
//! `ribbon_card`, the groups' names.

use egui::accesskit;
use egui::{Align2, Color32, CornerRadius, Rect, Response, Sense, Stroke, Ui, pos2, vec2};

use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// Height of a ribbon group's buttons.
pub const RIBBON_H: f32 = 66.0;
/// Height of a ribbon group's name, under its buttons.
const CAPTION_H: f32 = 14.0;
/// Height of [`ribbon_card`].
pub const RIBBON_CARD_H: f32 = RIBBON_H + CAPTION_H + 8.0;

fn bg(ui: &Ui, r: &Response, selected: bool, t: &Tokens) -> Option<Color32> {
    if !r.sense.senses_click() {
        return None;
    }
    if selected {
        Some(t.selected)
    } else if r.is_pointer_button_down_on() {
        Some(t.pressed)
    } else if r.hovered() && ui.is_enabled() {
        Some(t.hover)
    } else {
        None
    }
}

fn text_w(ui: &Ui, s: &str, font: egui::FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font, Color32::WHITE).size().x)
}

/// A text of a sentence cut at its controls ([`crate::i18n::around!`]); nothing where the language
/// has no word there.
pub fn words(ui: &mut Ui, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        ui.label(text);
    }
}

/// A large ribbon button: a 32 px icon over a one- or two-line label.
pub fn big_button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> Response {
    big(ui, icon, label, enabled, None)
}

/// A ribbon button that stays pressed while its mode is on (`selected`), big or small.
pub fn toggle_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    selected: bool,
    large: bool,
) -> Response {
    if large {
        big(ui, icon, label, enabled, Some(selected))
    } else {
        let r = small_button(ui, icon, label, enabled, selected);
        switches(&r, selected);
        r
    }
}

/// Row `id` of a tree says whether it is unrolled. AccessKit does not pass that state on to Linux's
/// screen readers, which hear it as the row's description instead.
pub fn unrolled(ctx: &egui::Context, id: egui::Id, open: bool) {
    let linux = ctx.os() == egui::os::OperatingSystem::Nix;
    let l = crate::egui_names::lang(ctx);
    ctx.accesskit_node_builder(id, |n| {
        n.set_expanded(open);
        if linux {
            n.set_description(if open {
                l.t("expanded", "développé")
            } else {
                l.t("collapsed", "réduit")
            });
        }
    });
}

/// What a painted button is to assistive technologies: a button, pressed while it is `on`. One that
/// is off may be no toggle at all (Save, Close): [`switches`] says which are.
fn button_info(enabled: bool, on: bool, name: &str) -> egui::WidgetInfo {
    if on {
        egui::WidgetInfo::selected(egui::Role::Button, enabled, true, name)
    } else {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, name)
    }
}

/// Button `r` switches something on and off under one name: its state is said when it is off too. Not
/// for a button whose name says what the next press does ("Show…", then "Hide…").
pub fn switches(r: &Response, on: bool) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_toggled(on.into()));
}

/// Painted `r` is tab `name` of a strip, shown when `on`: to assistive technologies a tab, selected or
/// not, which is no button pressed or not.
pub(crate) fn is_tab(r: &Response, on: bool, name: &str) {
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, true, name));
    r.ctx.accesskit_node_builder(r.id, |n| n.set_selected(on));
}

fn big(ui: &mut Ui, icon: Icon, label: &str, enabled: bool, toggle: Option<bool>) -> Response {
    let selected = toggle.unwrap_or(false);
    let t = Tokens::get(ui.ctx());
    let font = theme::font(11.0);
    let lines = wrap_label(label);
    let w = lines
        .iter()
        .map(|l| text_w(ui, l, font.clone()))
        .fold(0.0f32, f32::max);
    let w = (w + 10.0).max(40.0);
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, RIBBON_H - 2.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let painter = ui.painter_at(rect.expand(1.0));
    if let Some(c) = bg(ui, &resp, selected, &t) {
        painter.rect_filled(rect, CornerRadius::same(4), c);
    }
    let icon_rect = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 19.0), vec2(30.0, 30.0));
    icons::paint(&painter, icon_rect, icon, t.text, !enabled);
    let col = if enabled { t.text } else { t.disabled };
    let mut y = rect.min.y + 39.0;
    for l in &lines {
        painter.text(
            pos2(rect.center().x, y),
            Align2::CENTER_TOP,
            *l,
            font.clone(),
            col,
        );
        y += 12.5;
    }
    let text = label.replace('\n', " ");
    resp.widget_info(|| match toggle {
        Some(on) => egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &text),
        None => egui::WidgetInfo::labeled(egui::Role::Button, enabled, &text),
    });
    resp
}

/// A large ribbon button that opens a menu: a chevron beside its icon.
pub fn menu_button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> Response {
    let r = big(ui, icon, label, enabled, None);
    let t = Tokens::get(ui.ctx());
    let col = if enabled { t.text_dim } else { t.disabled };
    chevron(
        ui.painter(),
        pos2(r.rect.center().x + 20.0, r.rect.min.y + 20.0),
        3.0,
        col,
    );
    r
}

/// The arrow at the right of a button `height` tall, for its menu.
pub fn split_arrow(ui: &mut Ui, label: &str, height: f32) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(15.0, height), Sense::click());
    if let Some(c) = bg(ui, &resp, false, &t) {
        ui.painter().rect_filled(rect, CornerRadius::same(4), c);
    }
    let y = rect.min.y + (height / 2.0).min(20.0);
    chevron(ui.painter(), pos2(rect.center().x, y), 3.5, t.text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.on_hover_text(label)
}

/// Splits a label on its explicit `\n`, else near the middle when it has several words, or is a long
/// Japanese or Chinese text, which has no spaces ([`split_unspaced`]).
pub fn wrap_label(label: &str) -> Vec<&str> {
    if let Some((a, b)) = label.split_once('\n') {
        return vec![a, b];
    }
    let words: Vec<&str> = label.split(' ').collect();
    if words.len() >= 2 && label.chars().count() > 8 {
        let mut best = 1;
        let mut best_diff = usize::MAX;
        for k in 1..words.len() {
            let a: usize = words.iter().take(k).map(|w| w.chars().count() + 1).sum();
            let b: usize = words.iter().skip(k).map(|w| w.chars().count() + 1).sum();
            let d = a.abs_diff(b);
            if d < best_diff {
                best_diff = d;
                best = k;
            }
        }
        let split_at: usize = words
            .iter()
            .take(best)
            .map(|w| w.len() + 1)
            .sum::<usize>()
            .saturating_sub(1);
        if let (Some(a), Some(b)) = (label.get(..split_at), label.get(split_at + 1..)) {
            return vec![a, b];
        }
    }
    if words.len() == 1
        && let Some((a, b)) = split_unspaced(label)
    {
        return vec![a, b];
    }
    vec![label]
}

/// How a character counts where a text without spaces is split.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Hiragana,
    Katakana,
    Han,
    Other,
}

fn script(c: char) -> Script {
    match c {
        '\u{3041}'..='\u{309f}' => Script::Hiragana,
        '\u{30a0}'..='\u{30ff}' => Script::Katakana,
        '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' => Script::Han,
        _ => Script::Other,
    }
}

/// A long Japanese or Chinese label in two: where a word seems to start (the script changes, but
/// not into hiragana, which ends words), nearest the middle; else at the middle.
fn split_unspaced(label: &str) -> Option<(&str, &str)> {
    let chars: Vec<(usize, char)> = label.char_indices().collect();
    let n = chars.len();
    if n < 7 || !chars.iter().all(|(_, c)| script(*c) != Script::Other) {
        return None;
    }
    let cost = |k: usize, before: char, at: char| {
        let (a, b) = (script(before), script(at));
        let word = a != b && b != Script::Hiragana;
        k.saturating_mul(2).abs_diff(n) + if word { 0 } else { n }
    };
    let (_, at) = chars
        .windows(2)
        .enumerate()
        .filter_map(|(i, w)| match w {
            // a long vowel mark or a small kana never starts a line
            [
                (_, _),
                (
                    _,
                    'ー' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' | 'ッ' | 'ャ' | 'ュ' | 'ョ' | 'っ' | 'ゃ' | 'ゅ'
                    | 'ょ',
                ),
            ] => None,
            [(_, before), (at, c)] => Some((cost(i + 1, *before, *c), *at)),
            _ => None,
        })
        .min()?;
    label.split_at_checked(at)
}

/// A painted chevron (the UI font has no ▾).
pub fn chevron(p: &egui::Painter, c: egui::Pos2, s: f32, col: Color32) {
    p.line_segment(
        [pos2(c.x - s, c.y - s * 0.5), pos2(c.x, c.y + s * 0.5)],
        Stroke::new(1.2, col),
    );
    p.line_segment(
        [pos2(c.x, c.y + s * 0.5), pos2(c.x + s, c.y - s * 0.5)],
        Stroke::new(1.2, col),
    );
}

/// Whether the controls of `ui` are for a thumb ([`crate::phone::thumbs`]).
pub fn thumb(ui: &Ui) -> bool {
    ui.spacing().interact_size.y >= crate::phone::THUMB
}

/// The size of a control `size` large, for a thumb where its place asks for that.
fn sized(ui: &Ui, size: egui::Vec2) -> egui::Vec2 {
    if thumb(ui) {
        size.max(egui::Vec2::splat(crate::phone::THUMB))
    } else {
        size
    }
}

/// A small ribbon button: a 17 px icon and a 12 pt label in one row.
pub fn small_button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool, selected: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = theme::font(12.0);
    let tw = if label.is_empty() {
        0.0
    } else {
        text_w(ui, label, font.clone()) + 5.0
    };
    let (rect, resp) = ui.allocate_exact_size(
        // (an entry of a phone's menu is as wide as it)
        if thumb(ui) && ui.layout().horizontal_justify() {
            vec2(ui.available_width(), crate::phone::THUMB)
        } else {
            sized(ui, vec2(24.0 + tw, 22.0))
        },
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let painter = ui.painter_at(rect);
    if let Some(c) = bg(ui, &resp, selected, &t) {
        painter.rect_filled(rect, CornerRadius::same(4), c);
    }
    icons::paint(
        &painter,
        Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(17.0, 17.0)),
        icon,
        t.text,
        !enabled,
    );
    if !label.is_empty() {
        painter.text(
            pos2(rect.min.x + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            if enabled { t.text } else { t.disabled },
        );
    }
    resp.widget_info(|| button_info(enabled, selected, label));
    resp
}

/// A square icon toggle (24 × 22), labelled by its tooltip.
pub fn icon_toggle(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool, on: bool) -> Response {
    icon_toggle_tinted(ui, icon, tip, enabled, on, None)
}

/// [`icon_toggle`] with its icon in `tint` (a report's colour, e.g. the Filters pane's font and
/// icon colour) instead of the text token.
pub fn icon_toggle_tinted(
    ui: &mut Ui,
    icon: Icon,
    tip: &str,
    enabled: bool,
    on: bool,
    tint: Option<egui::Color32>,
) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(
        sized(ui, vec2(24.0, 22.0)),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let painter = ui.painter_at(rect);
    if let Some(c) = bg(ui, &resp, on, &t) {
        painter.rect_filled(rect, CornerRadius::same(4), c);
    }
    let drawn = if thumb(ui) { 11.0 } else { 3.0 };
    icons::paint(
        &painter,
        rect.shrink(drawn),
        icon,
        tint.unwrap_or(t.text),
        !enabled,
    );
    resp.widget_info(|| button_info(enabled, on, tip));
    resp.on_hover_text(tip)
}

/// An on/off switch (36 × 18, Desktop's Format pane toggles): an accent track with the knob at
/// the right when on. Labelled `label` (a checkbox to assistive technologies).
pub fn switch(ui: &mut Ui, on: bool, enabled: bool, label: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(
        vec2(36.0, 18.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let p = ui.painter();
    let track = match (on, enabled) {
        (true, true) => t.accent,
        (true, false) => t.disabled,
        (false, _) => t.field_bg,
    };
    p.rect_filled(rect, CornerRadius::same(9), track);
    p.rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.0, if on { track } else { t.border }),
        egui::StrokeKind::Inside,
    );
    let x = if on { rect.max.x - 9.0 } else { rect.min.x + 9.0 };
    let knob = if on { t.accent_text } else { t.text_dim };
    p.circle_filled(pos2(x, rect.center().y), 5.5, knob);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, label));
    resp
}

/// A status-bar icon button (26 × 20), DeckCraft's `small_icon`.
pub fn status_icon(ui: &mut Ui, icon: Icon, tip: &str, on: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 20.0), Sense::click());
    if on || resp.hovered() {
        ui.painter()
            .rect_filled(r, CornerRadius::same(4), if on { t.selected } else { t.hover });
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(r.center(), vec2(16.0, 16.0)),
        icon,
        t.text_dim,
        false,
    );
    resp.widget_info(|| button_info(true, on, tip));
    resp.on_hover_text(tip)
}

/// A ribbon group: its contents over its name (`name`, in the UI's language), then a thin
/// vertical separator. Assistive technologies read the name as "Queries (group)".
pub fn group<R>(ui: &mut Ui, l: Lang, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    let font = theme::font(10.5);
    let name_w = text_w(ui, name, font.clone());
    // the contents stand in the middle of a name wider than them (their width: the last frame's)
    let id = ui.scope_id().with(("bicraft-ribbon-group", name));
    let last = ui.data(|d| d.get_temp::<f32>(id));
    let pad = last.map_or(0.0, |w| ((name_w - w) / 2.0).max(0.0));
    let inner = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let r = ui.horizontal_top(|ui| {
                ui.set_min_height(RIBBON_H);
                ui.add_space(pad);
                ui.spacing_mut().item_spacing = vec2(1.0, 1.0);
                ui.horizontal_top(add)
            });
            let w = r.inner.response.rect.width();
            if last.is_none_or(|x| (x - w).abs() > 0.5) {
                ui.data_mut(|d| d.insert_temp(id, w));
                ui.ctx().request_repaint();
            }
            let size = vec2(r.response.rect.width().max(name_w), CAPTION_H);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter()
                .text(rect.center(), Align2::CENTER_CENTER, name, font, t.text_dim);
            resp.widget_info(|| {
                let text = crate::tr!(l, "{name} (group)", "{name} (groupe)", name);
                egui::WidgetInfo::labeled(egui::Role::Group, true, text)
            });
            r.inner.inner
        })
        .inner;
    separator(ui);
    inner
}

/// The ribbon's card, the main window's and the Power Query editor's: one height whatever the
/// tab. Groups wider than it scroll: a thin bar under them shows where the view is, and an arrow
/// at each edge with more beyond scrolls by most of a view.
pub fn ribbon_card(ui: &mut Ui, salt: &str, l: Lang, add: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    let (card, _) = ui.allocate_exact_size(vec2(ui.available_width(), RIBBON_CARD_H), Sense::hover());
    let radius = CornerRadius::same(10);
    ui.painter()
        .rect_filled(card.translate(vec2(0.0, 1.0)), radius, t.card_border);
    ui.painter().rect_filled(card, radius, t.card);
    let inner = Rect::from_min_size(
        pos2(card.min.x + 10.0, card.min.y + 4.0),
        vec2((card.width() - 20.0).max(0.0), RIBBON_H + CAPTION_H),
    );
    let mut cui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
    );
    cui.set_clip_rect(inner.expand2(vec2(0.0, 3.0)).intersect(ui.clip_rect()));
    let to_id = egui::Id::unique((salt, "scroll-to"));
    let mut area = egui::ScrollArea::horizontal()
        .id_salt(salt)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(x) = ui.data_mut(|d| d.remove_temp::<f32>(to_id)) {
        area = area.horizontal_scroll_offset(x);
    }
    let out = area.show(&mut cui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            add(ui);
        });
    });
    let (off, content, view) = (
        out.state.clamped_offset().x,
        out.content_size.x,
        out.inner_rect.width(),
    );
    if content <= view + 1.0 {
        return;
    }
    let track = Rect::from_min_max(
        pos2(inner.min.x, card.max.y - 4.0),
        pos2(inner.max.x, card.max.y - 2.0),
    );
    ui.painter()
        .rect_filled(track, CornerRadius::same(1), t.separator);
    let w = (track.width() * view / content).max(16.0);
    let x = track.min.x + (track.width() - w) * (off / (content - view)).clamp(0.0, 1.0);
    ui.painter().rect_filled(
        Rect::from_min_size(pos2(x, track.min.y), vec2(w, track.height())),
        CornerRadius::same(1),
        t.text_dim,
    );
    let edge = |x: f32, icon: Icon, label: &str, to: f32| {
        let y = inner.min.y + RIBBON_H / 2.0;
        let r = Rect::from_center_size(pos2(x, y), vec2(22.0, 30.0));
        let resp = ui.interact(r, to_id.with(label), Sense::click());
        let fill = if resp.is_pointer_button_down_on() {
            t.pressed
        } else if resp.hovered() || resp.has_focus() {
            t.hover
        } else {
            t.card
        };
        let radius = CornerRadius::same(4);
        ui.painter().rect_filled(r, radius, fill);
        ui.painter()
            .rect_stroke(r, radius, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
        icons::paint(&ui.painter_at(r), r.shrink(3.0), icon, t.text, false);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if resp.on_hover_text(label).clicked() {
            ui.data_mut(|d| d.insert_temp(to_id, to));
        }
    };
    let step = view * 0.8;
    if off > 0.5 {
        edge(
            card.min.x + 14.0,
            Icon::ChevronLeft,
            l.t("Scroll the ribbon left", "Faire défiler le ruban vers la gauche"),
            (off - step).max(0.0),
        );
    }
    if off + view < content - 0.5 {
        edge(
            card.max.x - 14.0,
            Icon::ChevronRight,
            l.t("Scroll the ribbon right", "Faire défiler le ruban vers la droite"),
            (off + step).min(content - view),
        );
    }
}

pub fn separator(ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(13.0, RIBBON_H + CAPTION_H - 4.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.min.y + 6.0),
            pos2(rect.center().x, rect.max.y - 4.0),
        ],
        Stroke::new(1.0, t.separator),
    );
}

/// Two or three rows of small controls stacked in one ribbon column.
pub fn rows<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(1.0, 0.0);
        add(ui)
    })
    .inner
}

/// A collapsible pane section header: chevron, semibold title. Returns the new open state.
pub fn section(ui: &mut Ui, title: &str, open: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    let p = ui.painter();
    let c = pos2(rect.min.x + 8.0, rect.center().y);
    if open {
        chevron(p, c, 3.5, t.text);
    } else {
        p.line_segment(
            [pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y)],
            Stroke::new(1.2, t.text),
        );
        p.line_segment(
            [pos2(c.x + 2.0, c.y), pos2(c.x - 2.0, c.y + 4.0)],
            Stroke::new(1.2, t.text),
        );
    }
    p.text(
        pos2(rect.min.x + 18.0, rect.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::bold(13.0),
        t.text,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, title));
    if resp.clicked() { !open } else { open }
}

/// The primary pill button: amber fill, slate semibold text, radius 13 (DeckCraft's "Present").
/// Disabled: a grey pill with the reason as its tooltip.
pub fn primary(ui: &mut Ui, label: &str, enabled: bool, reason: &str) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = theme::bold(13.0);
    let w = primary_width(ui, label);
    let (rect, resp) = ui.allocate_exact_size(
        vec2(w, 26.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let fill = if !enabled {
        t.hover
    } else if resp.is_pointer_button_down_on() {
        t.accent_pressed
    } else if resp.hovered() {
        t.accent_hover
    } else {
        t.accent
    };
    ui.painter().rect_filled(rect, CornerRadius::same(13), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        if enabled { t.accent_text } else { t.disabled },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if enabled || reason.is_empty() {
        resp
    } else {
        resp.on_hover_text(reason)
    }
}

/// `text` cut with an ellipsis where a drop-down `width` wide ends: egui widens a drop-down to its
/// text, which pushes what stands beside it.
pub fn choice(ui: &Ui, text: &str, width: f32) -> String {
    let room = width - ui.spacing().icon_width - 4.0 * ui.spacing().button_padding.x;
    let font = egui::TextStyle::Button.resolve(ui.style());
    crate::pq_deps::fit_text(ui, text, font, room.max(20.0))
}

/// The reason a greyed control gives: its tooltip, and its description in the accessibility tree.
pub trait Why {
    /// `why`, unless the control is `on`.
    fn why(self, on: bool, why: impl Into<String>) -> Self;
    /// `why`, when the control is greyed by `add_enabled` (or in a greyed part).
    fn why_disabled(self, why: impl Into<String>) -> Self;
    /// Why the command behind the control cannot run (`st`, [`crate::ribbon::state`]).
    fn why_state(self, l: Lang, st: &Result<(), String>) -> Self;
}

impl Why for Response {
    fn why(self, on: bool, why: impl Into<String>) -> Self {
        let why = why.into();
        if on || why.is_empty() {
            return self;
        }
        self.ctx.accesskit_node_builder(self.id, |n| {
            // a greyed part of a dialog: a container has no role of its own to say it with
            if n.role() == accesskit::Role::GenericContainer {
                n.set_role(accesskit::Role::Group);
                n.set_disabled();
            }
            n.set_description(why.as_str());
        });
        // the controls painted here are greyed in an enabled `Ui`
        if self.enabled() {
            self.on_hover_text(why)
        } else {
            self.on_disabled_hover_text(why)
        }
    }

    fn why_disabled(self, why: impl Into<String>) -> Self {
        let on = self.enabled();
        self.why(on, why)
    }

    fn why_state(self, l: Lang, st: &Result<(), String>) -> Self {
        match st {
            Ok(()) => self,
            Err(why) => {
                let why = crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why);
                self.why(false, why)
            }
        }
    }
}

/// The most a dialog's body takes of the window: the rest holds the title, the footer and the
/// margins (also for the dialogs anchored 40 px above the centre).
const DIALOG_CHROME: f32 = 160.0;

/// The app's window beside a dialog: the dialog's own margins, and a little of what it covers.
const DIALOG_SIDES: f32 = 32.0;

/// A window narrower than this may not hold a dialog: its body scrolls sideways too.
const DIALOG_NARROW: f32 = 900.0;

/// A dialog's width: `w`, or what the window has.
pub fn dialog_width(ui: &mut Ui, w: f32) {
    let room = (ui.ctx().content_rect().width() - DIALOG_SIDES).max(200.0);
    ui.set_width(w.min(room));
}

/// How far Page Up and Page Down scroll the area `ui` is in, in the topmost dialog: what it says
/// is reached from the keyboard when no control of it is.
pub fn page_keys(ui: &Ui) {
    let top = ui.memory(|m| m.top_modal_layer());
    if top != Some(ui.layer_id()) || egui::Popup::is_any_open(ui.ctx()) {
        return;
    }
    let pages = ui.input(|i| {
        let n = |k| i.num_presses(k) as f32;
        n(egui::Key::PageUp) - n(egui::Key::PageDown)
    });
    if pages != 0.0 {
        ui.scroll_with_delta(vec2(0.0, pages * ui.clip_rect().height() * 0.8));
    }
}

/// A dialog's body above its [`dialog_footer`]: it scrolls when the window is lower than the
/// dialog, so the title and the buttons stay in sight, and sideways in a window too narrow for
/// what cannot wrap.
pub fn dialog_body<R>(ui: &mut Ui, salt: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let h = (ui.ctx().content_rect().height() - DIALOG_CHROME).max(120.0);
    let narrow = ui.ctx().content_rect().width() < DIALOG_NARROW;
    let w = ui.available_width();
    egui::ScrollArea::new([narrow, true])
        .id_salt(salt)
        .max_height(h)
        // not egui's default window height: the body takes what it needs, up to `h`
        .min_scrolled_height(h)
        .show(ui, |ui| {
            if narrow {
                // texts wrap where the window ends
                ui.set_max_width(w);
            }
            let r = add(ui);
            // after what it holds: a list in it would take the scrolling
            page_keys(ui);
            r
        })
        .inner
}

/// A window lower than this may not hold a long menu.
const MENU_LOW: f32 = 700.0;

/// The items of a menu: in a low window they scroll, so that the last ones are reached.
pub fn menu_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let h = ui.ctx().content_rect().height();
    if h >= MENU_LOW {
        return add(ui);
    }
    let h = (h - 24.0).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-menu-body")
        .max_height(h)
        .min_scrolled_height(h)
        .show(ui, add)
        .inner
}

/// A row of tabs or buttons: it scrolls sideways when the window is narrower than it.
pub fn strip<R>(ui: &mut Ui, salt: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::ScrollArea::horizontal()
        .id_salt(salt)
        .auto_shrink([false, false])
        .show(ui, |ui| ui.horizontal_centered(add).inner)
        .inner
}

/// The buttons at the foot of a pane, under its list: they take at most half of a low pane and
/// scroll there, so that the list keeps its rows.
pub fn pane_foot<R>(ui: &mut Ui, id: &'static str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let h = (ui.available_height() * 0.5).max(48.0);
    egui::Panel::bottom(id)
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(id)
                .auto_shrink([false, true])
                .max_height(h)
                .min_scrolled_height(h)
                .show(ui, add)
                .inner
        })
        .inner
}

/// A dialog's primary button: its label, whether it can run, and why not (its tooltip while
/// disabled).
pub struct Primary<'a> {
    pub label: &'a str,
    pub enabled: bool,
    pub why: &'a str,
}

/// The buttons [`dialog_footer`] drew.
pub struct Footer {
    pub primary: Option<Response>,
    pub cancel: Response,
}

impl Footer {
    /// Whether the primary button was clicked (never while disabled).
    pub fn ok(&self) -> bool {
        self.primary.as_ref().is_some_and(Response::clicked)
    }
}

/// The footer of every dialog (docs/dev/interface.md, "Widgets and dialogs"), under its [`dialog_body`]: `left`'s
/// other
/// actions at the left; at the right the primary button then Cancel (a manager's plain Close,
/// with no primary). Drawn in reading order, so Tab walks it so.
pub fn dialog_footer(
    ui: &mut Ui,
    primary: Option<Primary<'_>>,
    cancel: &str,
    left: impl FnOnce(&mut Ui),
) -> Footer {
    // a wrapped row (the Power Query editor's panels) starts a new line first
    ui.end_row();
    ui.add_space(4.0);
    ui.vertical(|ui| {
        ui.separator();
        let size = vec2(ui.available_width(), 28.0);
        ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
            left(ui);
            let font = egui::TextStyle::Button.resolve(ui.style());
            let cancel_w = (text_w(ui, cancel, font) + 2.0 * ui.spacing().button_padding.x).max(72.0);
            let primary_w = primary
                .as_ref()
                .map_or(0.0, |p| primary_width(ui, p.label) + ui.spacing().item_spacing.x);
            ui.add_space((ui.available_width() - primary_w - cancel_w).max(0.0));
            let primary = primary.map(|p| self::primary(ui, p.label, p.enabled, p.why));
            let cancel = ui.add(egui::Button::new(cancel).min_size(vec2(cancel_w, 26.0)));
            Footer { primary, cancel }
        })
        .inner
    })
    .inner
}

/// How wide [`primary`] draws `label`.
fn primary_width(ui: &Ui, label: &str) -> f32 {
    (text_w(ui, label, theme::bold(13.0)) + 28.0).max(84.0)
}

/// What button `r` acts on, where several of one name stand in a list: read after its name.
pub fn about(r: &Response, what: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_description(what));
}

/// A part of a pane or a dialog under a title drawn above it: assistive technologies read its
/// controls inside a group of that name, which tells two "Remove" buttons apart.
pub fn part<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let group = egui::UiBuilder::new()
        .accessibility_role(accesskit::Role::Group)
        .accessibility_label(name);
    ui.scope_builder(group, add).inner
}

/// A pill: 20 high, 11 pt, an optional leading dot. With `strong`, the text is `text`, else
/// `text_dim`.
pub fn pill(ui: &mut Ui, label: &str, dot: Option<Color32>, strong: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = theme::font(11.0);
    let lead = if dot.is_some() { 12.0 } else { 0.0 };
    let w = text_w(ui, label, font.clone()) + 16.0 + lead;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), t.selected);
    if let Some(c) = dot {
        ui.painter()
            .circle_filled(pos2(rect.min.x + 11.0, rect.center().y), 3.0, c);
    }
    ui.painter().text(
        pos2(rect.min.x + 8.0 + lead, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        if strong { t.text } else { t.text_dim },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
    resp
}

/// A tab of the tab row: semibold with a 3 px accent underline when active, `contextual` text
/// for contextual tabs.
pub fn tab(ui: &mut Ui, label: &str, active: bool, contextual: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let font = if active {
        theme::bold(13.0)
    } else {
        theme::font(13.0)
    };
    let w = text_w(ui, label, theme::bold(13.0)) + 18.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    if resp.hovered() && !active {
        ui.painter()
            .rect_filled(r.shrink2(vec2(2.0, 2.0)), CornerRadius::same(4), t.hover);
    }
    let col = if contextual { t.contextual } else { t.text };
    ui.painter()
        .text(r.center(), Align2::CENTER_CENTER, label, font, col);
    if active {
        let uw = (w - 20.0).max(16.0);
        ui.painter().rect_filled(
            Rect::from_center_size(pos2(r.center().x, r.max.y - 1.0), vec2(uw, 3.0)),
            CornerRadius::same(1),
            t.accent,
        );
    }
    is_tab(&resp, active, label);
    resp
}

/// A card frame (`card` fill, `card_border`, radius 10).
pub fn card(t: &Tokens) -> egui::Frame {
    egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(12))
}

/// The error bar: `err_soft` card with the warning icon, the message and a close button.
/// `bar` tells the window's error bars apart. Returns true when it is closed.
pub fn error_bar(ui: &mut Ui, bar: &str, msg: &str, close_tip: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut close = false;
    egui::Frame::new()
        .fill(t.err_soft)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                icons::paint(ui.painter(), r, Icon::Warning, t.err, false);
                // the message wraps; past ERROR_MAX_H it scrolls inside the bar
                let w = (ui.available_width() - 28.0).max(40.0);
                ui.allocate_ui(vec2(w, ERROR_MAX_H), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("bicraft-error-bar")
                        .max_height(ERROR_MAX_H)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let text = egui::RichText::new(msg).color(t.err_text);
                            // read as it appears, wherever the focus is, and once
                            crate::keyboard::live_place(ui, ("bicraft-error", bar), |ui| {
                                let r = ui.add(egui::Label::new(text).wrap());
                                crate::keyboard::live_region(ui.ctx(), r.id, msg);
                            });
                        });
                });
                let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, CornerRadius::same(4), t.hover);
                }
                icons::paint(ui.painter(), r.shrink(4.0), Icon::Close, t.err_text, false);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close_tip));
                if resp.on_hover_text(close_tip).clicked() {
                    close = true;
                }
            });
        });
    close
}

/// The error bar's message wraps up to this height, then scrolls.
pub const ERROR_MAX_H: f32 = 120.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_wrap_near_the_middle() {
        assert_eq!(wrap_label("Open"), vec!["Open"]);
        assert_eq!(wrap_label("Connect to server"), vec!["Connect", "to server"]);
        assert_eq!(wrap_label("Fit\npage"), vec!["Fit", "page"]);
        assert_eq!(wrap_label(""), vec![""]);
        assert_eq!(wrap_label("Ouvrir dans Power BI Desktop").len(), 2);
    }

    /// Japanese and Chinese have no spaces: a long label is split where a word starts.
    #[test]
    fn labels_without_spaces_wrap_where_a_word_starts() {
        assert_eq!(wrap_label("新しい計算グループ"), vec!["新しい計算", "グループ"]);
        assert_eq!(
            wrap_label("リレーションシップの管理"),
            vec!["リレーションシップの", "管理"]
        );
        assert_eq!(wrap_label("新しい列"), vec!["新しい列"], "short");
        assert_eq!(wrap_label("Sicherheitsrollen"), vec!["Sicherheitsrollen"]);
        // one script only: the middle, but not before a small kana or a long vowel mark
        assert_eq!(wrap_label("数据模型关系管理"), vec!["数据模型", "关系管理"]);
        assert_eq!(wrap_label("クイッメジャー"), vec!["クイッ", "メジャー"]);
    }
}

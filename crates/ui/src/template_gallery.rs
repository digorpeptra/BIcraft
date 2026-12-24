//! File › New's report templates (docs/templates.md): a gallery of cards, one per built-in
//! template (`bicraft_templates`, read here so it shows with no file open), with its first page,
//! its name and a short description, in the window's language; the category buttons above it
//! narrow it. Tab reaches the cards, the arrow keys move between them (the focus moves, with
//! `request_focus`), Enter or Space picks one. Picking one runs `template.new` on the open
//! document, after asking when it has unsaved changes; with no document open, the desktop opens
//! the template in a new tab of its own ([`Origin::Template`]).
//!
//! Role: create report (ui)

use egui::{CornerRadius, Key, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;

use crate::App;
use crate::actions::Call;
use crate::app::{Confirm, Then, clip};
use crate::i18n::Lang;
use crate::source::Origin;
use crate::theme::{self, Tokens};

/// The command a card runs.
pub const COMMAND: &str = "template.new";
/// A card's size, and its thumbnail's (the 16:9 first page).
const CARD_W: f32 = 212.0;
const CARD_H: f32 = 196.0;
const THUMB_W: f32 = 196.0;
const THUMB_H: f32 = 110.0;
const GAP: f32 = 12.0;

fn tlang(l: Lang) -> bicraft_templates::Lang {
    match l {
        Lang::Fr => bicraft_templates::Lang::Fr,
        _ => bicraft_templates::Lang::En,
    }
}

/// The templates shown for `category` (`None`: all).
pub fn shown(l: Lang, category: Option<&str>) -> Vec<bicraft_templates::Template> {
    bicraft_templates::list(tlang(l))
        .into_iter()
        .filter(|t| category.is_none_or(|c| t.category == c))
        .collect()
}

/// Draws the section: its heading, the category buttons and the cards. `category` is the
/// category chosen (UI state of the File view).
pub fn section(app: &mut App, ui: &mut Ui, category: &mut Option<&'static str>) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t("Report templates", "Modèles de rapport"))
            .font(theme::bold(16.0))
            .color(t.text),
    );
    ui.add_space(2.0);
    ui.label(
        RichText::new(l.t(
            "A model with sample data, its measures and a finished report, dated to the last complete month.",
            "Un modèle avec des données d'exemple, ses mesures et un rapport fini, daté du dernier mois complet.",
        ))
        .small()
        .color(t.text_dim),
    );
    ui.add_space(6.0);
    if !crate::parts::ready(ui, l, bicraft_parts::TEMPLATES) {
        ui.add_space(14.0);
        return;
    }
    let before = *category;
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(category.is_none(), l.t("All", "Tous"))
            .clicked()
        {
            *category = None;
        }
        for (id, en, fr) in bicraft_templates::CATEGORIES {
            let name = l.t(en, fr);
            if ui.selectable_label(*category == Some(*id), name).clicked() {
                *category = Some(id);
            }
        }
    });
    let list = shown(l, *category);
    if *category != before {
        // the status bar is the polite live region
        app.status = crate::trn!(
            l,
            list.len(),
            ["{n} template", "{n} templates"],
            ["{n} modèle", "{n} modèles"]
        );
    }
    ui.add_space(8.0);
    let cols = ((ui.available_width() + GAP) / (CARD_W + GAP)).floor().max(1.0) as usize;
    let mut cards = Vec::with_capacity(list.len());
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for tpl in &list {
            let r = card(ui, tpl, &t, tlang(l));
            if r.clicked() {
                picked = Some(tpl.clone());
            }
            cards.push(r);
        }
    });
    // the arrow keys move the focus from card to card
    if let Some(at) = cards.iter().position(egui::Response::has_focus) {
        let n = cards.len();
        let step = ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                Some(1isize)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                Some(-1)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                Some(cols as isize)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Some(-(cols as isize))
            } else {
                None
            }
        });
        if let Some(d) = step {
            let to = (at as isize + d).clamp(0, n as isize - 1) as usize;
            if let Some(r) = cards.get(to) {
                r.request_focus();
                // in reading order, not egui's nearest neighbour, which would move it once more
                ui.ctx().memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
        }
    }
    ui.add_space(14.0);
    if let Some(tpl) = picked {
        pick(app, &tpl.id, &tpl.name);
    }
}

/// One template's card: its first page, its name and description; its accessible name is its
/// name then its description.
fn card(
    ui: &mut Ui,
    tpl: &bicraft_templates::Template,
    t: &Tokens,
    lang: bicraft_templates::Lang,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(CARD_W, CARD_H), Sense::click());
    let label = format!("{}. {}", tpl.name, tpl.description);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    // a card out of view has its place and its name; its picture is read once it is scrolled to
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect.expand(3.0));
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, CornerRadius::same(6), t.hover);
    }
    let thumb = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(THUMB_W, THUMB_H));
    match texture(ui.ctx(), &tpl.id, lang) {
        Some(tex) => {
            p.image(
                tex.id(),
                thumb,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => {
            p.rect_filled(thumb, CornerRadius::same(2), t.chrome);
        }
    }
    p.rect_stroke(
        thumb,
        CornerRadius::same(2),
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );
    let w = rect.width() - 16.0;
    let name = p.layout(clip(&tpl.name, 60), theme::bold(13.0), t.text, w);
    let name_y = thumb.bottom() + 8.0;
    let name_h = name.size().y;
    p.galley(pos2(rect.left() + 8.0, name_y), name, t.text);
    let desc = p.layout(clip(&tpl.description, 110), theme::font(11.0), t.text_dim, w);
    p.galley(pos2(rect.left() + 8.0, name_y + name_h + 3.0), desc, t.text_dim);
    if resp.has_focus() {
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(2.0, t.ring),
            StrokeKind::Inside,
        );
    }
    resp.on_hover_text(tpl.pages.join(" · "))
}

/// Template `id`'s thumbnail in `lang` as a texture (made once, kept in the context's memory).
fn texture(ctx: &egui::Context, id: &str, lang: bicraft_templates::Lang) -> Option<egui::TextureHandle> {
    let key = egui::Id::unique(("bicraft-template-thumb", id, lang.code()));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return Some(t);
    }
    let png = bicraft_templates::thumbnail(id, lang)?;
    let pm = tiny_skia::Pixmap::decode_png(&png).ok()?;
    if pm.width() > 2048 || pm.height() > 2048 {
        return None;
    }
    let img =
        egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
    let t = ctx.load_texture(
        format!("bicraft-template-{id}-{}", lang.code()),
        img,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(key, t.clone()));
    Some(t)
}

/// A card picked: the template replaces the open document (asked first when it has unsaved
/// changes), or, with none open, opens in a new tab where the shell runs sessions of its own.
pub fn pick(app: &mut App, id: &str, name: &str) {
    if !app.has_doc() {
        if app.shell.pick_folder.is_some() {
            let lang = app.ui_tag.clone();
            app.open_origin(Origin::Template {
                id: id.to_string(),
                name: name.to_string(),
                lang,
            });
            app.close_backstage_now = true;
        } else {
            app.error = Some(
                app.lang
                    .t("Open a file first.", "Ouvrez d'abord un fichier.")
                    .to_string(),
            );
        }
        return;
    }
    let dirty = app.doc_tabs().0.get(app.active_doc()).is_some_and(|d| d.1);
    if dirty {
        app.confirm = Some(Confirm::Template {
            id: id.to_string(),
            name: name.to_string(),
        });
    } else {
        create(app, id);
    }
}

/// Runs `template.new` on the open document, in the window's language.
pub fn create(app: &mut App, id: &str) {
    let lang = if app.lang == Lang::Fr { "fr" } else { "en" };
    let call = Call {
        id: COMMAND,
        params: json!({"id": id, "lang": lang}),
    };
    if app.run(call, Then::Nothing) {
        // the unsaved-changes question answers outside the File view, which then sees no flag
        app.backstage = None;
        app.close_backstage_now = true;
    }
}

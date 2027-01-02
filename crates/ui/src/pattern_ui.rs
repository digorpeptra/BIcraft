//! An image of one's own in the Format pane (docs/formats/visual-identity.md "An image of one's own"):
//! the row that names it lists the images the report keeps, the last ones first, with a button to choose a
//! file, and under it a sample of the mosaic as the settings lay it, drawn by the renderer's own code.
//!
//! Role: render visual png (ui)

use std::sync::Arc;

use egui::{ColorImage, TextureHandle, TextureOptions, Ui, Vec2, vec2};
use serde_json::{Map, Value, json};

use crate::i18n::Lang;

/// The sample's size.
const SAMPLE: Vec2 = vec2(216.0, 72.0);

/// An image the report keeps.
#[derive(Clone)]
pub struct Held {
    pub name: String,
    pub id: String,
    pub bytes: Arc<[u8]>,
}

/// The images of the open report (the snapshot's `report.identity.images`), the last kept first.
pub fn held(app: &crate::App) -> Vec<Held> {
    let Some(l) = app.loaded.as_ref() else {
        return Vec::new();
    };
    let list = l
        .snap
        .pointer("/report/identity/images")
        .and_then(Value::as_array);
    let mut out: Vec<Held> = list
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let of = |k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
            let id = of("id")?;
            let bytes: Arc<[u8]> = Arc::from(bicraft_render::Assets::get(&*l.assets, &id)?);
            Some(Held {
                name: of("name")?,
                id,
                bytes,
            })
        })
        .collect();
    out.reverse();
    out
}

/// Whether property `prop` of `object` names an image.
pub fn names_image(object: &str, prop: &str) -> bool {
    bicraft_render::identity::KEYS.iter().any(|k| {
        k.key == prop
            && bicraft_render::identity::names_image(k)
            && bicraft_render::identity::object_of(k.section) == object
    })
}

/// Whether row `prop` of card `object` shows: the settings of an image only once one is asked. `get`: a
/// setting's value.
pub fn shows(object: &str, prop: &str, get: impl Fn(&str) -> Value) -> bool {
    match object {
        "idFills" if prop.starts_with("image") => get("kind") == json!("image"),
        "idGround" if prop.starts_with("image") && prop != "image" => {
            get("image").as_str().is_some_and(|n| !n.is_empty())
        }
        _ => true,
    }
}

/// What a row that names an image gave this frame.
pub enum Picked {
    /// One the report keeps, or none (null).
    Kept(Value),
    /// A file is to be chosen.
    File,
}

/// The list of the report's images and the button to choose a file.
pub fn row(ui: &mut Ui, l: Lang, key: &str, name: &str, cur: &Value, held: &[Held]) -> Option<Picked> {
    let mut out = None;
    let label = l.t("Choose a file…", "Choisir un fichier…");
    let b = ui.small_button("…").on_hover_text(label);
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name} {label}")));
    if b.clicked() {
        out = Some(Picked::File);
    }
    let none = l.t("None", "Aucune");
    let now = cur.as_str().unwrap_or("");
    let shown = if now.is_empty() { none } else { now };
    let r = egui::ComboBox::from_id_salt(("bicraft-pattern", key))
        .selected_text(crate::app::clip(shown, 14))
        .width(90.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(now.is_empty(), none).clicked() && !now.is_empty() {
                out = Some(Picked::Kept(Value::Null));
            }
            for h in held {
                if ui.selectable_label(now == h.name, &h.name).clicked() && now != h.name {
                    out = Some(Picked::Kept(json!(h.name)));
                }
            }
        });
    r.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    out
}

/// Image `h` small and whole, kept while the window shows it.
pub fn small(ctx: &egui::Context, h: &Held) -> Option<TextureHandle> {
    let id = egui::Id::unique(("bicraft-pattern-small", &h.id));
    if let Some(t) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(id)) {
        return t;
    }
    let set = json!({"repeat": "whole"});
    let texture = bicraft_render::pictures::mosaic(&h.bytes, &set, 48.0, 48.0)
        .ok()
        .and_then(|png| tiny_skia::Pixmap::decode_png(&png).ok())
        .map(|pm| {
            let size = [pm.width() as usize, pm.height() as usize];
            let img = ColorImage::from_rgba_premultiplied(size, pm.data());
            ctx.load_texture("bicraft-pattern-small", img, TextureOptions::LINEAR)
        });
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    texture
}

/// The sample last drawn, kept while nothing it shows changes.
#[derive(Clone)]
struct Drawn {
    of: String,
    texture: Option<TextureHandle>,
}

/// What the sample shows: its image and its settings (the tests read it).
#[cfg(test)]
pub fn shown(ctx: &egui::Context) -> Option<String> {
    ctx.data(|d| d.get_temp::<Drawn>(egui::Id::unique("bicraft-pattern-sample")))
        .map(|d| d.of)
}

/// The mosaic of image `h` as the settings `get` gives lay it (`imageSize`…), on `paper`, its stencil in
/// `ink`.
pub fn sample(ui: &mut Ui, l: Lang, h: &Held, get: impl Fn(&str) -> Value, ink: &str, paper: egui::Color32) {
    let mut set = Map::new();
    // (the same names, without what says they are an image's)
    for prop in [
        "imageSize",
        "imageUnit",
        "imageRepeat",
        "imageGap",
        "imageTurn",
        "imageOpacity",
    ] {
        let v = get(prop);
        if !v.is_null() {
            let key = prop.trim_start_matches("image").to_lowercase();
            set.insert(key, v);
        }
    }
    if get("imageInk") == json!("mark") {
        set.insert("ink".into(), json!(ink));
    }
    let set = Value::Object(set);
    let of = format!("{} {set}", h.id);
    let id = egui::Id::unique("bicraft-pattern-sample");
    let kept: Option<Drawn> = ui.data(|d| d.get_temp(id));
    let drawn = match kept.filter(|k| k.of == of) {
        Some(k) => k,
        None => {
            let (w, high) = (f64::from(SAMPLE.x), f64::from(SAMPLE.y));
            let texture = bicraft_render::pictures::mosaic(&h.bytes, &set, w, high)
                .ok()
                .and_then(|png| tiny_skia::Pixmap::decode_png(&png).ok())
                .map(|pm| {
                    let size = [pm.width() as usize, pm.height() as usize];
                    let img = ColorImage::from_rgba_premultiplied(size, pm.data());
                    ui.ctx()
                        .load_texture("bicraft-pattern", img, TextureOptions::LINEAR)
                });
            let d = Drawn { of, texture };
            ui.data_mut(|data| data.insert_temp(id, d.clone()));
            d
        }
    };
    let (rect, resp) = ui.allocate_exact_size(
        SAMPLE.min(ui.available_size_before_wrap().max(vec2(80.0, 72.0))),
        egui::Sense::hover(),
    );
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, paper);
    if let Some(t) = &drawn.texture {
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(rect.width() / SAMPLE.x, 1.0));
        p.image(t.id(), rect, whole, egui::Color32::WHITE);
    }
    let said = crate::tr!(l, "Sample of {name}", "Aperçu de {name}", name = h.name);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &said));
}

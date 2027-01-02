//! A small motif over a colour in the Format pane (docs/formats/visual-identity.md "A small motif on a
//! colour"): the row that says which icons or images are repeated, one for each colour in order or for each
//! value of the visual, the list to choose from, and a sample drawn by the renderer's own code.
//!
//! Role: edit png (ui)

use egui::{ColorImage, TextureHandle, TextureOptions, Ui, vec2};
use serde_json::{Map, Value, json};

use crate::i18n::Lang;
use crate::pattern_ui::Held;
use crate::theme::Tokens;

/// The setting that holds the motifs.
pub const PROP: &str = "motifs";
/// Most icons drawn at once.
const MAX_SHOWN: usize = 96;
/// The sides of the sample.
const SAMPLE: egui::Vec2 = vec2(216.0, 72.0);
/// The settings of the look, as the commands name them.
const LOOKS: [&str; 7] = ["size", "gap", "rows", "turn", "ink", "color", "strength"];

/// Whether property `prop` of `object` holds motifs.
pub fn is(object: &str, prop: &str) -> bool {
    matches!(object, "idFills" | "idGround") && prop == PROP
}

/// Whether row `prop` of card `object` shows: the motifs of the marks once they are asked, how they look once
/// one is chosen; none over a ground that is an image. `get`: a setting's value.
pub fn shows(object: &str, prop: &str, get: impl Fn(&str) -> Value) -> bool {
    if !prop.starts_with("motif") {
        return true;
    }
    match object {
        "idFills" => get("kind") == json!("motif"),
        "idGround" => !get("image").is_string() && (prop == PROP || !list(&get(PROP)).is_empty()),
        _ => true,
    }
}

/// The choice a setting holds: its text, or what was just picked.
fn list(v: &Value) -> Map<String, Value> {
    let v = match v {
        Value::String(t) => serde_json::from_str(t).unwrap_or_default(),
        v => v.clone(),
    };
    let mut out = Map::new();
    for key in ["marks", "of"] {
        if let Some(x) = v.get(key) {
            out.insert(key.into(), x.clone());
        }
    }
    out
}

fn marks(l: &Map<String, Value>) -> Vec<Value> {
    l.get("marks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The name of a motif, an icon's or an image's.
fn name_of(m: &Value) -> &str {
    let of = |k: &str| m.get(k).and_then(Value::as_str);
    of("icon").or_else(|| of("image")).unwrap_or("")
}

/// The choice `cur` with the image `name` as its first motif.
pub fn with_image(cur: &Value, name: &str) -> Value {
    set(list(cur), 0, Some(json!({"image": name})))
}

/// The choice `l` with its `i`-th motif, or without it; null when nothing is left.
fn set(mut l: Map<String, Value>, i: usize, m: Option<Value>) -> Value {
    let mut all = marks(&l);
    match (m, all.get_mut(i)) {
        (Some(m), Some(x)) => *x = m,
        (Some(m), None) => all.push(m),
        (None, Some(_)) => {
            all.remove(i);
        }
        (None, None) => {}
    }
    if all.is_empty() {
        l.shift_remove("marks");
    } else {
        l.insert("marks".into(), Value::Array(all));
    }
    if l.is_empty() {
        Value::Null
    } else {
        Value::Object(l)
    }
}

/// The choice `l` with motif `m` for the value `name`, or without one of its own.
fn for_value(mut l: Map<String, Value>, name: &str, m: Option<Value>) -> Value {
    let mut of = l
        .get("of")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    of.retain(|k, _| !same(k, name));
    if let Some(m) = m {
        of.insert(name.to_string(), m);
    }
    if of.is_empty() {
        l.shift_remove("of");
    } else {
        l.insert("of".into(), Value::Object(of));
    }
    if l.is_empty() {
        Value::Null
    } else {
        Value::Object(l)
    }
}

/// Whether `a` and `b` name one value, as the drawers tell it.
fn same(a: &str, b: &str) -> bool {
    bicraft_render::value_icons::key_of(a) == bicraft_render::value_icons::key_of(b)
}

/// The button whose list gives one value a motif of its own.
fn one_value(
    ui: &mut Ui,
    l: Lang,
    now: &Map<String, Value>,
    held: &[Held],
    values: &[String],
) -> Option<Picked> {
    let mut out = None;
    let b = ui
        .small_button(l.t("For one value…", "Pour une valeur…"))
        .on_hover_text(l.t(
            "Chooses the motif of one value; the others keep theirs",
            "Choisit le motif d'une valeur ; les autres gardent le leur",
        ));
    let id = ui.make_persistent_id("bicraft-motif-value");
    egui::Popup::menu(&b)
        .id(id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let of = |v: &str| {
                let all = now.get("of").and_then(Value::as_object)?;
                all.iter().find(|(k, _)| same(k, v)).map(|(_, m)| m)
            };
            let at = id.with("at");
            let mut i: usize = ui.data(|d| d.get_temp(at)).unwrap_or(0);
            i = i.min(values.len().saturating_sub(1));
            let Some(value) = values.get(i) else { return };
            let said = |v: &str| match of(v) {
                Some(m) => format!("{v}: {}", name_of(m)),
                None => v.to_string(),
            };
            // (a list in the list: a combo box would close it)
            ui.label(l.t("Value", "Valeur"));
            egui::ScrollArea::vertical()
                .id_salt("bicraft-motif-values")
                .max_height(110.0)
                .show(ui, |ui| {
                    for (j, v) in values.iter().enumerate() {
                        if ui
                            .selectable_label(j == i, crate::app::clip(&said(v), 40))
                            .clicked()
                        {
                            ui.data_mut(|d| d.insert_temp(at, j));
                        }
                    }
                });
            ui.separator();
            match choices(ui, l, id, of(value), held, false) {
                Some(Choice::Motif(m)) => out = Some(Picked::Chosen(for_value(now.clone(), value, Some(m)))),
                Some(Choice::None) => out = Some(Picked::Chosen(for_value(now.clone(), value, None))),
                _ => {}
            }
        });
    out
}

/// What the row gave this frame.
pub enum Picked {
    Chosen(Value),
    /// A file is to be chosen.
    File,
}

/// A motif for each of `values` whose words propose one, over the choice `l`.
fn by_value(mut l: Map<String, Value>, values: &[String]) -> Value {
    let of: Map<String, Value> = values
        .iter()
        .filter_map(|v| Some((v.clone(), json!({"icon": bicraft_lucide::propose(v)?.name}))))
        .collect();
    if of.is_empty() {
        return Value::Null;
    }
    l.insert("of".into(), Value::Object(of));
    Value::Object(l)
}

/// The motifs chosen, each a button that opens the list, one more, and those of the values.
pub fn row(
    ui: &mut Ui,
    l: Lang,
    object: &str,
    row: &str,
    cur: &Value,
    held: &[Held],
    values: &[String],
) -> Option<Picked> {
    let now = list(cur);
    let all = marks(&now);
    let most = if object == "idFills" {
        bicraft_render::motif::MAX_MARKS
    } else {
        1
    };
    let mut out = None;
    // (the row is laid from its right end: the first motif comes first, to the eye and to the keyboard)
    let across = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
    ui.with_layout(across, |ui| {
        for i in 0..(all.len() + 1).min(most) {
            let m = all.get(i);
            let label = match m {
                Some(m) => crate::app::clip(name_of(m), 12),
                None if i == 0 => l.t("Choose…", "Choisir…").to_string(),
                None => "+".to_string(),
            };
            let said = match m {
                Some(m) => crate::tr!(
                    l,
                    "Motif {n}: {name}",
                    "Motif {n} : {name}",
                    n = i + 1,
                    name = name_of(m)
                ),
                None => l.t("Add a motif", "Ajouter un motif").to_string(),
            };
            let r = ui.small_button(label).on_hover_text(&said);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{row} {said}")));
            let id = ui.make_persistent_id(("bicraft-motif", object, i));
            egui::Popup::menu(&r)
                .id(id)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    if let Some(p) = choices(ui, l, id, m, held, true) {
                        out = Some(match p {
                            Choice::Motif(m) => Picked::Chosen(set(now.clone(), i, Some(m))),
                            Choice::None => Picked::Chosen(set(now.clone(), i, None)),
                            Choice::File => Picked::File,
                        });
                        ui.close();
                    }
                });
        }
        if object != "idFills" {
            return;
        }
        if !values.is_empty()
            && let Some(p) = one_value(ui, l, &now, held, values)
        {
            out = Some(p);
        }
        if now.contains_key("of") {
            let r = ui.small_button(l.t("Not by value", "Pas par valeur"));
            if r.clicked() {
                let mut left = now.clone();
                left.shift_remove("of");
                out = Some(Picked::Chosen(set(left, usize::MAX, None)));
            }
        } else if !values.is_empty() {
            let r = ui
                .small_button(l.t("One for each value", "Un par valeur"))
                .on_hover_text(l.t(
                    "Finds an icon by the words of each value",
                    "Trouve une icône d'après les mots de chaque valeur",
                ));
            if r.clicked() {
                let v = by_value(now.clone(), values);
                if !v.is_null() {
                    out = Some(Picked::Chosen(v));
                }
            }
        }
    });
    out
}

/// What the list of one motif gave.
pub(crate) enum Choice {
    Motif(Value),
    None,
    File,
}

/// The list of one motif: a search, the icons, the report's images, a file where `files`, none.
pub(crate) fn choices(
    ui: &mut Ui,
    l: Lang,
    id: egui::Id,
    cur: Option<&Value>,
    held: &[Held],
    files: bool,
) -> Option<Choice> {
    ui.set_width(300.0);
    if !crate::parts::ready(ui, l, bicraft_parts::ICONS) {
        return None;
    }
    let mut out = None;
    let mut query: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let label = ui.label(l.t("Search icons", "Rechercher des icônes"));
    ui.add(
        crate::text_box::TextEdit::singleline(&mut query)
            .char_limit(200)
            .desired_width(280.0),
    )
    .labelled_by(label.id);
    let t = Tokens::get(ui.ctx());
    let hex = format!("#{:02X}{:02X}{:02X}", t.text.r(), t.text.g(), t.text.b());
    let hits = bicraft_lucide::search(&query);
    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for icon in hits.iter().take(MAX_SHOWN) {
                let on = cur.is_some_and(|m| m.get("icon") == Some(&json!(icon.name)));
                if crate::icon_gallery::tile(ui, icon, &hex, on).clicked() {
                    out = Some(Choice::Motif(json!({"icon": icon.name})));
                }
            }
        });
    });
    if hits.is_empty() {
        ui.label(l.t(
            "No icon matches these words.",
            "Aucune icône ne correspond à ces mots.",
        ));
    }
    ui.horizontal_wrapped(|ui| {
        for h in held {
            let on = cur.is_some_and(|m| m.get("image") == Some(&json!(h.name)));
            if ui.selectable_label(on, crate::app::clip(&h.name, 20)).clicked() {
                out = Some(Choice::Motif(json!({"image": h.name})));
            }
        }
        if files && ui.button(l.t("Choose a file…", "Choisir un fichier…")).clicked() {
            out = Some(Choice::File);
        }
        if cur.is_some() && ui.button(l.t("No motif", "Aucun motif")).clicked() {
            out = Some(Choice::None);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, query));
    out
}

/// The sample last drawn, kept while nothing it shows changes.
#[derive(Clone)]
struct Drawn {
    of: String,
    texture: Option<TextureHandle>,
}

/// What the sample shows (the tests read it).
#[cfg(test)]
pub fn shown(ctx: &egui::Context) -> Option<String> {
    ctx.data(|d| d.get_temp::<Drawn>(egui::Id::unique("bicraft-motif-sample")))
        .map(|d| d.of)
}

/// The first motif of card `object` as its settings lay it over `paper`; nothing without one.
pub fn sample(ui: &mut Ui, l: Lang, object: &str, held: &[Held], get: impl Fn(&str) -> Value, paper: &str) {
    let now = list(&get(PROP));
    let of = now.get("of").and_then(Value::as_object);
    let first = marks(&now).into_iter().next();
    let Some(m) = first.or_else(|| of?.values().next().cloned()) else {
        return;
    };
    let art = m
        .get("icon")
        .and_then(Value::as_str)
        .and_then(bicraft_lucide::get)
        .and_then(|i| i.outline())
        .unwrap_or_default();
    let image = held.iter().find(|h| m.get("image") == Some(&json!(h.name)));
    if art.is_empty() && image.is_none() {
        return;
    }
    let mut set = Map::new();
    for name in LOOKS {
        let v = get(&bicraft_render::motif::setting_of(name));
        if !v.is_null() {
            set.insert(name.into(), v);
        }
    }
    let section = if object == "idFills" { "fills" } else { "ground" };
    let set = Value::Object(set);
    let of = format!("{section} {m} {set} {paper}");
    let id = egui::Id::unique("bicraft-motif-sample");
    let kept: Option<Drawn> = ui.data(|d| d.get_temp(id));
    let drawn = match kept.filter(|k| k.of == of) {
        Some(k) => k,
        None => {
            let size = (f64::from(SAMPLE.x), f64::from(SAMPLE.y));
            let bytes = image.map(|h| &*h.bytes);
            let texture = bicraft_render::motif::picture(section, &art, bytes, &set, paper, size)
                .ok()
                .and_then(|png| tiny_skia::Pixmap::decode_png(&png).ok())
                .map(|pm| {
                    let size = [pm.width() as usize, pm.height() as usize];
                    let img = ColorImage::from_rgba_premultiplied(size, pm.data());
                    ui.ctx()
                        .load_texture("bicraft-motif", img, TextureOptions::LINEAR)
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
    p.rect_filled(
        rect,
        3.0,
        crate::themes_ui::hex(paper).unwrap_or(egui::Color32::WHITE),
    );
    if let Some(t) = &drawn.texture {
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(rect.width() / SAMPLE.x, 1.0));
        p.image(t.id(), rect, whole, egui::Color32::WHITE);
    }
    let said = crate::tr!(l, "Sample of {name}", "Aperçu de {name}", name = name_of(&m));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &said));
}

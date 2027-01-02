//! The pattern over a page's background in the page's format window, and over the plot of a chart in its image's
//! (docs/formats/visual-identity.md "An image of one's own"): the image laid as a mosaic, or a small motif repeated. The rows are those of a visual's ground
//! (`bicraft_render::identity::KEYS`), in the words of its format pane.
//!
//! Role: edit page (ui)

use egui::Ui;
use serde_json::{Map, Value, json};

use bicraft_render::identity::{KEYS, Key, Kind};
use bicraft_render::visual_words;

use crate::i18n::Lang;
use crate::motif_ui::Choice;
use crate::widgets::Why;

/// The ways to lay the background, as the snapshot names them (`background_image.laid`).
const WAYS: [(&str, &str, &str); 3] = [
    ("", "As it is", "Telle quelle"),
    ("mosaic", "Repeated as a mosaic", "Répétée en mosaïque"),
    ("motif", "A small motif", "Un petit motif"),
];

/// The way `laid` says, and its settings.
fn way(laid: &Value) -> (&str, Map<String, Value>) {
    let Some((k, v)) = laid.as_object().and_then(|o| o.iter().next()) else {
        return ("", Map::new());
    };
    let set = match v {
        Value::String(icon) => Map::from_iter([("icon".to_string(), json!(icon))]),
        v => v.as_object().cloned().unwrap_or_default(),
    };
    (k.as_str(), set)
}

/// The parameters of `page.format` that turn the way `from` into `to`.
pub fn changes(from: &Value, to: &Value) -> Map<String, Value> {
    let mut p = Map::new();
    if from != to {
        for (v, null) in [(from, true), (to, false)] {
            if let Some((k, set)) = v.as_object().and_then(|o| o.iter().next()) {
                p.insert(
                    format!("background_{k}"),
                    if null { Value::Null } else { set.clone() },
                );
            }
        }
    }
    p
}

/// The setting of a command (`size`) a key of the ground (`imageSize`, `motifSize`) is.
fn setting(k: &Key, prefix: &str) -> Option<String> {
    let rest = k.key.strip_prefix(prefix).filter(|_| k.section == "ground")?;
    (!matches!(rest, "" | "s" | "Where")).then(|| rest.to_lowercase())
}

/// What a page's pattern has where the command is told nothing; `None`: worked out from the colours.
fn unset(way: &str, name: &str) -> Option<f64> {
    match name {
        "size" | "opacity" if way == "mosaic" => Some(100.0),
        "size" if way == "motif" => Some(28.0),
        "gap" if way == "motif" => Some(56.0),
        "strength" if way == "motif" => None,
        _ => Some(0.0),
    }
}

/// The rows of a grid that say how the background is laid; `image`: there is an image to lay; `motif`: a small motif
/// may be repeated. Whether a file is to be chosen.
pub fn rows(ui: &mut Ui, l: Lang, laid: &mut Value, image: bool, motif: bool) -> bool {
    let mut file = false;
    let (now, mut set) = way(laid);
    let now = WAYS.iter().find(|w| w.0 == now).unwrap_or(&WAYS[0]);
    let mut next = now.0;
    let name = ui.label(l.t("Pattern", "Motif d'arrière-plan")).id;
    egui::ComboBox::from_id_salt("bicraft-page-ground")
        .selected_text(l.t(now.1, now.2))
        .show_ui(ui, |ui| {
            for (k, en, fr) in WAYS.into_iter().filter(|w| motif || w.0 != "motif") {
                let can = k != "mosaic" || image;
                ui.add_enabled_ui(can, |ui| {
                    ui.selectable_value(&mut next, k, l.t(en, fr)).why(
                        can,
                        l.t("Choose an image first.", "Choisissez d'abord une image."),
                    );
                });
            }
        })
        .response
        .labelled_by(name);
    ui.end_row();
    if next != now.0 {
        set = match next {
            // (without an image to repeat, a motif begins with an icon)
            "motif" if !image => Map::from_iter([("icon".to_string(), json!("star"))]),
            _ => Map::new(),
        };
    }
    if next == "motif" {
        ui.label(l.t("Motif", "Motif"));
        let cur = set.get("icon").map(|i| json!({"icon": i}));
        let label = match set.get("icon").and_then(Value::as_str) {
            Some(i) => crate::app::clip(i, 20),
            None => l.t("The page's image", "L'image de la page").to_string(),
        };
        let b = ui.button(label);
        let id = ui.make_persistent_id("bicraft-page-motif");
        egui::Popup::menu(&b)
            .id(id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                match crate::motif_ui::choices(ui, l, id, cur.as_ref(), &[], true) {
                    Some(Choice::Motif(m)) => {
                        set.insert("icon".into(), m.get("icon").cloned().unwrap_or_default());
                    }
                    Some(Choice::File) => {
                        set.shift_remove("icon");
                        file = true;
                    }
                    Some(Choice::None) => {
                        next = "";
                    }
                    None => return,
                }
                ui.close();
            });
        ui.end_row();
    }
    let prefix = match next {
        "mosaic" => "image",
        "motif" => "motif",
        _ => {
            *laid = Value::Null;
            return file;
        }
    };
    for (k, key) in KEYS.iter().filter_map(|k| Some((k, setting(k, prefix)?))) {
        // (the colour of a motif once it is asked, that of a stencil in place of the texts')
        if next == "motif" && key == "color" && set.get("ink") != Some(&json!("own")) {
            continue;
        }
        let word = visual_words::word(l.tag(), k.name);
        let name = ui.label(word).id;
        let stencil = next == "mosaic" && key == "ink";
        match k.kind {
            Kind::Number(a, b) => {
                let cur = set.get(&key).and_then(Value::as_f64);
                let auto = unset(next, &key);
                let mut n = cur.or(auto).unwrap_or(0.0);
                let mut d = egui::DragValue::new(&mut n).range(a..=b).max_decimals(0);
                if cur.is_none() && auto.is_none() {
                    d = d.custom_formatter(|_, _| l.t("Automatic", "Automatique").to_string());
                }
                if ui.add(d).labelled_by(name).changed() {
                    set.insert(key, json!(n.round()));
                }
            }
            Kind::Choice(list) if !stencil => {
                let cur = set.get(&key).and_then(Value::as_str).unwrap_or("").to_string();
                let first = list.first().map_or("", |c| c.1);
                let shown = list.iter().find(|c| c.0 == cur).map_or(first, |c| c.1);
                egui::ComboBox::from_id_salt(("bicraft-page-ground", k.key))
                    .selected_text(visual_words::word(l.tag(), shown))
                    .show_ui(ui, |ui| {
                        for (v, en) in list {
                            if ui
                                .selectable_label(*v == cur, visual_words::word(l.tag(), en))
                                .clicked()
                            {
                                set.insert(key.clone(), json!(v));
                            }
                        }
                    })
                    .response
                    .labelled_by(name);
            }
            _ => {
                let cur = set.get(&key).and_then(Value::as_str);
                let colour = cur.and_then(crate::themes_ui::hex);
                ui.horizontal(|ui| {
                    let mut c = colour.unwrap_or(egui::Color32::BLACK);
                    if crate::colour_picker::button(ui, &mut c, word, l).changed() {
                        set.insert(
                            key.clone(),
                            json!(format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())),
                        );
                    }
                    if stencil && colour.is_none() {
                        ui.label(l.t("its own", "les siennes"));
                    }
                    if colour.is_some() && ui.small_button(l.t("Default", "Par défaut")).clicked() {
                        set.shift_remove(&key);
                    }
                });
            }
        }
        ui.end_row();
    }
    *laid = json!({next: set});
    file
}

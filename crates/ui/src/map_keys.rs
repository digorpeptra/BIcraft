//! What a shape map's areas can be matched by, listed in the Add a map type form under its `key`
//! field before the map is added (docs/formats/maps.md "Map keys"): once the map chosen has not
//! changed for a moment, `shape_map.properties` reads it, and each property is a line with how many
//! of the visual's locations it matches; a click on it fills `key`.
//!
//! Role: describe map-visual (ui)

use egui::RichText;
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::form::{Form, value};
use crate::i18n::Lang;
use crate::theme::Tokens;

/// The form's command, and the one that reads the properties.
const FORM: &str = "shape_map.set_map";
const READ: &str = "shape_map.properties";
/// Seconds a map stays as it is before it is read: not at each key typed in its path.
const WAIT: f64 = 0.4;

/// The properties of the map an open form names.
#[derive(Debug, Clone, Default)]
pub struct MapKeys {
    /// The map as `shape_map.properties` takes it, and when it was last changed.
    map: Option<(Value, f64)>,
    /// The tag of the run waiting for its answer.
    tag: Option<u64>,
    answer: Option<Result<Value, String>>,
}

/// The map the form names: `None` while it names none.
fn chosen(form: &Form, l: Lang) -> Option<Value> {
    if form.id != FORM || form.input("remove").is_some_and(|i| i.flag == Some(true)) {
        return None;
    }
    let mut out = json!({});
    for name in ["page", "visual", "path", "data", "builtin", "country", "level"] {
        if let Some(v) = value(form.input(name)?, l).ok()? {
            out[name] = v;
        }
    }
    let has = |k: &str| out.get(k).is_some();
    let regions = out.get("builtin").and_then(Value::as_str) == Some("country_regions");
    ((has("path") || has("data") || has("builtin")) && (!regions || has("country"))).then_some(out)
}

/// Reads the properties of the open form's map when it has changed.
pub fn follow(app: &mut App, ctx: &egui::Context) {
    let l = app.lang;
    let now = ctx.input(|i| i.time);
    let Some(form) = &mut app.form else { return };
    let map = chosen(form, l);
    let keys = &mut form.map_keys;
    if keys.map.as_ref().map(|m| &m.0) != map.as_ref() {
        *keys = MapKeys {
            map: map.map(|m| (m, now)),
            ..MapKeys::default()
        };
    }
    let Some((params, since)) = &keys.map else { return };
    if keys.tag.is_some() || keys.answer.is_some() {
        return;
    }
    let left = WAIT - (now - since);
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    let params = params.clone();
    if let Err(why) = crate::ribbon::state(app, READ) {
        if let Some(f) = &mut app.form {
            f.map_keys.answer = Some(Err(why));
        }
        return;
    }
    let tag = app.next_tag();
    if app.run(Call { id: READ, params }, Then::MapKeys)
        && let Some(f) = &mut app.form
    {
        f.map_keys.tag = Some(tag);
    }
}

/// Takes in the answer of [`follow`]'s run (`tag`), unless the map has changed meanwhile.
pub fn answer(app: &mut App, tag: u64, r: Result<Value, String>) {
    if let Some(f) = &mut app.form
        && f.map_keys.tag == Some(tag)
    {
        f.map_keys.tag = None;
        f.map_keys.answer = Some(r);
    }
}

/// The properties under the `key` field, those that match most first; a click puts one in `key`.
pub fn show(ui: &mut egui::Ui, keys: &MapKeys, key: &mut String, t: &Tokens, l: Lang) {
    if keys.map.is_none() {
        return;
    }
    let small = |s: String| RichText::new(s).small();
    let v = match &keys.answer {
        None => {
            ui.label(small(l.t("Reading the map…", "Lecture de la carte…").to_string()).color(t.text_dim));
            return;
        }
        Some(Err(e)) => {
            ui.label(small(format!("✕ {}", clip(e, 300))).color(t.err_text));
            return;
        }
        Some(Ok(v)) => v,
    };
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
    let mut list: Vec<&Value> = v
        .get("properties")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    if list.is_empty() {
        let none = l.t(
            "The areas of this map have no property to match",
            "Les zones de cette carte n'ont aucune propriété à faire correspondre",
        );
        ui.label(small(none.to_string()).color(t.err_text));
        return;
    }
    list.sort_by_key(|p| std::cmp::Reverse(n(p, "matched")));
    let locations = n(v, "locations");
    let head = match locations {
        Some(_) => l.t(
            "Properties of this map, and how many locations each matches",
            "Propriétés de cette carte et nombre d'emplacements que chacune fait correspondre",
        ),
        None => l.t(
            "Properties of this map (the visual has no location yet)",
            "Propriétés de cette carte (le visuel n'a pas encore d'emplacement)",
        ),
    };
    ui.label(small(head.to_string()).color(t.text_dim));
    egui::ScrollArea::vertical()
        .id_salt("map-properties")
        .max_height(130.0)
        .show(ui, |ui| {
            for p in list {
                let name = p.get("name").and_then(Value::as_str).unwrap_or("");
                let samples: Vec<&str> = p
                    .get("samples")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let mut text = clip(name, 40);
                if let (Some(m), Some(of)) = (n(p, "matched"), locations) {
                    text.push_str(" · ");
                    text.push_str(&crate::tr!(
                        l,
                        "{matched} of {locations}",
                        "{matched} sur {locations}",
                        matched = m,
                        locations = of
                    ));
                }
                if !samples.is_empty() {
                    text.push_str(" · ");
                    text.push_str(&clip(&samples.join(", "), 60));
                }
                let on = key.trim() == name;
                if ui.selectable_label(on, text).clicked() {
                    *key = if on { String::new() } else { name.to_string() };
                }
            }
        });
}

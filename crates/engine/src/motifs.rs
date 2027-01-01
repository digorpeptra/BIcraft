//! The small motifs over the plain colour of a mark or a ground (docs/formats/visual-identity.md "A small
//! motif on a colour"), as the commands take them: `fills.motifs` and `ground.motifs` are given as the name
//! of an icon of the Lucide set, one of the report's images, a list of them (one for each colour in order)
//! or `{marks, of: {value: icon}}`, and kept as the text both drawers read, with the drawings in use.
//!
//! Role: edit report png

use bicraft_render::identity::{KEYS, Kind, object_of};
use bicraft_render::motif::MAX_MARKS;
use serde_json::{Map, Value, json};

/// The setting that holds the motifs of a section.
const KEY: &str = "motifs";

/// The settings that hold icons in a text, as `(object, property)`: those beside values too.
pub(crate) fn lists() -> impl Iterator<Item = (String, &'static str)> {
    KEYS.iter()
        .filter(|k| k.kind == Kind::List)
        .map(|k| (object_of(k.section), k.key))
}

/// Takes the motifs out of the settings `id`: those of a visual whose package does not draw them.
pub(crate) fn take_out(id: &mut Value) {
    for section in ["fills", "ground"] {
        if let Some(s) = id.get_mut(section).and_then(Value::as_object_mut) {
            s.retain(|k, v| !k.starts_with("motif") && !(k == "kind" && *v == json!("motif")));
        }
    }
}

/// The choice `v` gives, with its drawings; null takes it away.
fn choice(v: &Value) -> Result<Value, String> {
    let icon = |x: &Value, at: &str| {
        let mut i = crate::value_icons::icon_of(x, at)?;
        if let Some(o) = i.as_object_mut() {
            // (one ink for all: `motifInk`)
            o.shift_remove("color");
        }
        Ok::<Value, String>(i)
    };
    let list = |l: &[Value]| -> Result<Value, String> {
        if l.is_empty() || l.len() > MAX_MARKS {
            return Err(format!(
                "`{KEY}` takes 1 to {MAX_MARKS} motifs, one for each color in order"
            ));
        }
        l.iter()
            .enumerate()
            .map(|(i, x)| icon(x, &format!("{KEY}[{i}]")))
            .collect()
    };
    let mut out = Map::new();
    match v {
        Value::Null => return Ok(Value::Null),
        Value::String(t) if t.trim().is_empty() => return Ok(Value::Null),
        // the text a visual keeps
        Value::String(t) if t.starts_with('{') => {
            let v: Value = serde_json::from_str(t).map_err(|e| format!("`{KEY}`: {e}"))?;
            return choice(&v);
        }
        Value::String(_) => {
            out.insert("marks".into(), list(std::slice::from_ref(v))?);
        }
        Value::Array(l) => {
            out.insert("marks".into(), list(l)?);
        }
        Value::Object(o) if o.contains_key("icon") || o.contains_key("image") => {
            out.insert("marks".into(), list(std::slice::from_ref(v))?);
        }
        Value::Object(o) => {
            match o.get("marks") {
                None | Some(Value::Null) => {}
                Some(Value::Array(l)) => {
                    out.insert("marks".into(), list(l)?);
                }
                Some(x) => {
                    out.insert("marks".into(), list(std::slice::from_ref(x))?);
                }
            }
            if let Some(of) = o.get("of").and_then(Value::as_object) {
                let mut m = Map::new();
                for (value, x) in of {
                    if value.trim().is_empty() || value.chars().any(char::is_control) {
                        return Err(format!("a value of `{KEY}.of` has no name"));
                    }
                    let at = format!("{KEY}.of.{}", value.chars().take(60).collect::<String>());
                    m.insert(value.clone(), icon(x, &at)?);
                }
                if !m.is_empty() {
                    out.insert("of".into(), Value::Object(m));
                }
            }
            if out.is_empty() {
                return Err(format!(
                    "`{KEY}` is the name of an icon (icon.search lists them), {{\"image\": name}}, a list of \
                     them, or {{marks, of: {{value: icon}}}}"
                ));
            }
        }
        _ => {
            return Err(format!(
                "`{KEY}` is the name of an icon, a list of them or an object"
            ));
        }
    }
    let text = crate::value_icons::with_art(out)?.unwrap_or_default();
    serde_json::from_str(&text).map_err(|e| format!("internal: {e}"))
}

/// The motifs the parameters `p` of a command give, `settings` or `objects`, each in its place.
fn places(p: &mut Value) -> Vec<&mut Value> {
    let mut out = Vec::new();
    let Some(o) = p.as_object_mut() else {
        return out;
    };
    for (key, x) in o.iter_mut() {
        match (key.as_str(), x) {
            ("settings", Value::Object(sections)) => {
                for (section, keys) in sections.iter_mut() {
                    if matches!(section.as_str(), "fills" | "ground") {
                        out.extend(keys.get_mut(KEY));
                    }
                }
            }
            ("objects", Value::Array(l)) => {
                for x in l {
                    let of = |k: &str| x.get(k).and_then(Value::as_str).unwrap_or("");
                    if matches!(of("object"), "idFills" | "idGround") && of("property") == KEY {
                        out.extend(x.get_mut("value"));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Makes the motifs in the parameters `p` the choices they mean, whose images can be named again.
pub(crate) fn open(p: &mut Value) -> Result<(), String> {
    for x in places(p) {
        // (a PBIR expression is written as it is)
        if x.get("expr").is_some() || x.get("literal").is_some() {
            continue;
        }
        *x = choice(x)?;
    }
    Ok(())
}

/// The images the opened motifs of `p` name.
pub(crate) fn images(p: &mut Value) -> Vec<&mut Value> {
    places(p)
        .into_iter()
        .flat_map(crate::value_icons::each)
        .filter_map(|x| x.get_mut("image"))
        .collect()
}

/// Puts the motifs of `from`, a copy of `p` whose images were named again, in `p`.
pub(crate) fn put(p: &mut Value, from: &mut Value) {
    for (x, new) in places(p).into_iter().zip(places(from)) {
        *x = new.take();
    }
}

/// Makes them the texts a visual keeps.
pub(crate) fn close(p: &mut Value) {
    for x in places(p) {
        if x.is_object() && x.get("expr").is_none() && x.get("literal").is_none() {
            *x = json!(x.to_string());
        }
    }
}

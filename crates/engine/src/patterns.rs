//! The images of one's own a report keeps as fills and grounds (docs/formats/visual-identity.md "An
//! image of one's own"): each once, a PNG in a `data:` text of the report's theme, among the properties
//! every visual of ours reads (`visualStyles.*.*.idImages`): a packaged visual in Power BI has no other
//! way to the report's files. A setting names one (`fills.image1`, `ground.image`).
//!
//! Role: edit theme png

use std::collections::BTreeSet;

use bicraft_render::identity::{self as drawn, KEYS, Kind};
use bicraft_render::pictures::{self, Tile};
use bicraft_report::{Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::report::report_ref;

/// The format object that holds the images, and its properties: `image1` to `image8`.
pub(crate) const OBJECT: &str = "idImages";
const SLOTS: usize = 8;
/// Most bytes of an image, as a PNG: its text is a third longer, and eight of them stay under the
/// million characters the visuals' developers report a visual to keep.
const MAX_BYTES: usize = 90_000;
/// Most bytes of the image of a ground, which is drawn once over a whole visual and would be soft as small as a tile.
// (its text is under what the packaged visuals read: `MAX_TEXT` of `visual_runtime/pictures.ts`)
const GROUND_BYTES: usize = 290_000;
/// Most bytes of them all, their texts under the same million characters: an image that would pass it is kept smaller.
const ALL_BYTES: usize = 720_000;
/// The bytes left to each place still free, so that a large image never takes the room of the ones after it.
const ROOM: usize = 45_000;
/// Longest name of an image.
const MAX_NAME: usize = 60;
const HEAD: &str = "data:image/png;name=";
const MIDDLE: &str = ";base64,";

/// The property of image `n`, from 0.
fn slot(n: usize) -> String {
    format!("image{}", n.saturating_add(1))
}

/// Declares the images among the format `objects` of a visual (no pane lists them:
/// `crate::chart_pack::cards_of_capabilities`).
pub(crate) fn add_object(objects: &mut Map<String, Value>) {
    let props: Map<String, Value> = (0..SLOTS)
        .map(|n| (slot(n), json!({"displayName": "Image", "type": {"text": true}})))
        .collect();
    objects.insert(
        OBJECT.into(),
        json!({"displayName": "Images of the report", "properties": props}),
    );
}

/// An image the report keeps.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Held {
    pub name: String,
    pub png: Vec<u8>,
}

impl Held {
    /// The text the theme holds.
    fn text(&self) -> String {
        let name = bicraft_env::encode::percent(&self.name, |b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')
        });
        format!("{HEAD}{name}{MIDDLE}{}", bicraft_env::encode::base64(&self.png))
    }

    /// The image of a text the theme, a file or a clipboard holds; `None` for any other text.
    fn of(text: &str) -> Option<Held> {
        if text.len() > GROUND_BYTES.saturating_mul(2) {
            return None;
        }
        let (name, data) = text.strip_prefix(HEAD)?.split_once(MIDDLE)?;
        let name = named(&bicraft_env::encode::unpercent_strict(name)?);
        let png = bicraft_env::encode::unbase64(data)?;
        let good = !name.is_empty()
            && png.len() <= GROUND_BYTES
            && crate::images::sniff(&png).is_some_and(|(mime, size)| {
                mime == "image/png" && size.is_some_and(|(w, h)| w.max(h) <= pictures::MAX_GROUND_SIDE)
            });
        good.then_some(Held { name, png })
    }
}

/// A name as it is kept: that of a file without its extension or the characters a text cannot hold.
fn named(s: &str) -> String {
    let kept: String = s
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\'' | '"' | '/' | '\\') {
                ' '
            } else {
                c
            }
        })
        .take(MAX_NAME)
        .collect();
    kept.trim().to_string()
}

/// The images of a theme's document, in their places.
fn of_doc(doc: &Map<String, Value>) -> Vec<Option<Held>> {
    let entry = ["visualStyles", "*", "*", OBJECT]
        .iter()
        .try_fold(None, |at: Option<&Value>, k| match at {
            None => Some(doc.get(*k)),
            Some(v) => Some(v.get(*k)),
        })
        .flatten()
        .and_then(|l| l.get(0));
    (0..SLOTS)
        .map(|n| Held::of(entry?.get(slot(n))?.as_str()?))
        .collect()
}

/// The images the report keeps.
pub(crate) fn held(r: &Report) -> Vec<Held> {
    crate::theme_edit::custom_doc(r)
        .map(|d| of_doc(&d).into_iter().flatten().collect())
        .unwrap_or_default()
}

/// Writes `all` as the images of a theme's document.
fn put(doc: &mut Map<String, Value>, all: &[Option<Held>]) {
    let props: Map<String, Value> = all
        .iter()
        .enumerate()
        .filter_map(|(n, h)| Some((slot(n), json!(h.as_ref()?.text()))))
        .collect();
    let mut at = &mut *doc;
    for k in ["visualStyles", "*", "*"] {
        if !at.get(k).is_some_and(Value::is_object) {
            if props.is_empty() {
                return;
            }
            at.insert(k.into(), json!({}));
        }
        let Some(next) = at.get_mut(k).and_then(Value::as_object_mut) else {
            return;
        };
        at = next;
    }
    if props.is_empty() {
        at.shift_remove(OBJECT);
    } else {
        at.insert(OBJECT.into(), json!([props]));
    }
}

/// Runs `edit` on a theme's document, whose images it leaves as they were.
pub(crate) fn keeping(doc: &mut Map<String, Value>, edit: impl FnOnce(&mut Map<String, Value>)) {
    let mut edit = Some(edit);
    let all = of_doc(doc);
    if all.iter().all(Option::is_none) {
        if let Some(e) = edit.take() {
            e(doc);
        }
        return;
    }
    if let Some(e) = edit.take() {
        e(doc);
    }
    put(doc, &all);
}

/// The settings that name an image, as `(object, property)`.
fn naming() -> impl Iterator<Item = (String, &'static str)> {
    KEYS.iter()
        .filter(|k| drawn::names_image(k))
        .map(|k| (drawn::object_of(k.section), k.key))
}

/// The images the settings `v` (`{section: {key: value}}`) name, the icons beside values and the small
/// motifs among them.
pub(crate) fn names_of(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for k in KEYS.iter().filter(|k| k.kind == Kind::List) {
        let list = v
            .get(k.section)
            .and_then(|s| s.get(k.key))
            .and_then(Value::as_str);
        out.extend(crate::value_icons::images_of(list.unwrap_or("")));
    }
    out.extend(
        KEYS.iter()
            .filter(|k| drawn::names_image(k))
            .filter_map(|k| v.get(k.section)?.get(k.key)?.as_str().map(str::to_string)),
    );
    out
}

/// The texts of a visual's own settings that name an image, each with what it is given: the name to write
/// in its place, or `None` to leave it.
fn each_own(v: &mut Visual, to: &mut dyn FnMut(&str) -> Option<String>) {
    let Some(objects) = v.visual_extra.get_mut("objects") else {
        return;
    };
    for (object, prop) in naming() {
        let entries = objects.get_mut(&object).and_then(Value::as_array_mut);
        for e in entries.into_iter().flatten() {
            let lit = e.pointer_mut(&format!("/properties/{prop}/expr/Literal/Value"));
            let Some(Value::String(t)) = lit else { continue };
            let name = t.trim_matches('\'').replace("''", "'");
            if let Some(new) = to(&name) {
                *t = format!("'{}'", new.replace('\'', "''"));
            }
        }
    }
    for (object, prop) in crate::motifs::lists() {
        let entries = objects.get_mut(&object).and_then(Value::as_array_mut);
        for e in entries.into_iter().flatten() {
            let lit = e.pointer_mut(&format!("/properties/{prop}/expr/Literal/Value"));
            if let Some(Value::String(t)) = lit {
                let list = t.trim_matches('\'').replace("''", "'");
                if let Some(new) = crate::value_icons::renamed(&list, to) {
                    *t = format!("'{}'", new.replace('\'', "''"));
                }
            }
        }
    }
}

/// The images the visuals name themselves, and those the theme and the identities the report keeps do.
fn used(r: &Report) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for v in r.pages.iter().flat_map(|p| &p.visuals) {
        if v.visual_extra.get("objects").is_some_and(|o| {
            ["idFills", "idGround", "idIcons"]
                .iter()
                .any(|k| o.get(*k).is_some())
        }) {
            each_own(&mut v.clone(), &mut |name| {
                out.insert(name.to_string());
                None
            });
        }
    }
    let doc = crate::theme_edit::custom_doc(r).unwrap_or_default();
    let styles = doc.get("visualStyles").and_then(Value::as_object);
    for style in styles
        .into_iter()
        .flat_map(Map::values)
        .filter_map(|s| s.get("*"))
    {
        for (object, prop) in naming() {
            let name = style.get(&object).and_then(|l| l.get(0)?.get(prop)?.as_str());
            out.extend(name.map(str::to_string));
        }
        for (object, prop) in crate::motifs::lists() {
            let list = style.get(&object).and_then(|l| l.get(0)?.get(prop)?.as_str());
            out.extend(crate::value_icons::images_of(list.unwrap_or("")));
        }
    }
    for i in crate::identity::kept_settings(r) {
        out.extend(names_of(&i));
    }
    out
}

/// Puts images in the report, each under its name or, when another has it, with a number after it; one the
/// report has already stays as it is. The names they have there.
fn add(s: &mut Session, new: Vec<Held>) -> Result<Vec<String>, String> {
    let r = report_ref(s)?;
    let needed = used(r);
    let mut all = crate::theme_edit::custom_doc(r).map_or_else(|| vec![None; SLOTS], |d| of_doc(&d));
    let before = all.clone();
    let mut names: Vec<String> = Vec::new();
    for h in new {
        if let Some(same) = all.iter().flatten().find(|x| x.png == h.png) {
            names.push(same.name.clone());
            continue;
        }
        let taken = |n: &str| {
            all.iter()
                .flatten()
                .any(|x| x.name.to_lowercase() == n.to_lowercase())
        };
        let name = std::iter::once(h.name.clone())
            .chain((2..100).map(|n| format!("{} {n}", h.name)))
            .find(|n| !taken(n))
            .ok_or("too many images of one name")?;
        // a free place, else that of the first image nothing uses
        let at = all.iter().position(Option::is_none).or_else(|| {
            all.iter().position(|x| {
                x.as_ref()
                    .is_some_and(|x| !needed.contains(&x.name) && !names.contains(&x.name))
            })
        });
        let others = all.iter().enumerate().filter(|(i, _)| Some(*i) != at);
        let held: usize = others
            .map(|(_, x)| x.as_ref().map_or(ROOM, |x| x.png.len()))
            .sum();
        let room = ALL_BYTES.saturating_sub(held).max(ROOM);
        let png = match h.png.len() > room {
            true => pictures::brought_down(&h.png, room, pictures::MAX_GROUND_SIDE)?.png,
            false => h.png,
        };
        let place = at.and_then(|i| all.get_mut(i)).ok_or_else(|| {
            format!("the report keeps {SLOTS} images as fills and grounds, all in use: take one out of its visuals first")
        })?;
        *place = Some(Held {
            name: name.clone(),
            png,
        });
        names.push(name);
    }
    if all != before {
        crate::theme_edit::edit(s, true, |doc, _| {
            put(doc, &all);
            Ok(())
        })?;
        s.report_dirty = true;
    }
    Ok(names)
}

/// The images of a file or a clipboard (`{name: text}`, untrusted), checked, that `wanted` names; the others
/// are left out.
fn parse(v: Option<&Value>, wanted: &BTreeSet<String>) -> Vec<Held> {
    let list = v.and_then(Value::as_object).into_iter().flatten().take(SLOTS);
    list.filter(|(name, _)| wanted.contains(*name))
        .filter_map(|(name, x)| {
            let h = Held::of(x.as_str()?)?;
            // read whole, as a file is
            let t = pictures::brought_down(&h.png, GROUND_BYTES, pictures::MAX_GROUND_SIDE).ok()?;
            Some(Held {
                name: named(name),
                png: t.png,
            })
        })
        .collect()
}

/// The images `wanted` names, as a file or a clipboard takes them; none is `null`.
fn texts(r: &Report, wanted: &BTreeSet<String>) -> Value {
    let all: Map<String, Value> = held(r)
        .into_iter()
        .filter(|h| wanted.contains(&h.name))
        .map(|h| (h.name.clone(), json!(h.text())))
        .collect();
    if all.is_empty() {
        Value::Null
    } else {
        Value::Object(all)
    }
}

/// The images the settings `v` name, for their file.
pub(crate) fn for_file(r: &Report, v: &Value) -> Value {
    texts(r, &names_of(v))
}

/// Puts the images of a file in the report; the settings `v` name them as the report does.
pub(crate) fn from_file(s: &mut Session, images: Option<&Value>, v: &mut Value) -> Result<(), String> {
    let new = parse(images, &names_of(v));
    let asked: Vec<String> = new.iter().map(|h| h.name.clone()).collect();
    let names = add(s, new)?;
    for k in KEYS.iter().filter(|k| drawn::names_image(k)) {
        let Some(x) = v.get_mut(k.section).and_then(|s| s.get_mut(k.key)) else {
            continue;
        };
        let at = asked.iter().position(|n| x.as_str() == Some(n));
        if let Some(n) = at.and_then(|i| names.get(i)) {
            *x = json!(n);
        }
    }
    for k in KEYS.iter().filter(|k| k.kind == Kind::List) {
        let Some(x) = v.get_mut(k.section).and_then(|s| s.get_mut(k.key)) else {
            continue;
        };
        let new = crate::value_icons::renamed(x.as_str().unwrap_or(""), &mut |name| {
            let at = asked.iter().position(|n| n == name)?;
            names.get(at).cloned()
        });
        if let Some(t) = new {
            *x = json!(t);
        }
    }
    Ok(())
}

/// The images `visuals` name themselves, for the clipboard.
pub(crate) fn for_clip(r: &Report, visuals: &[Visual]) -> Value {
    let mut wanted = BTreeSet::new();
    for v in visuals {
        each_own(&mut v.clone(), &mut |name| {
            wanted.insert(name.to_string());
            None
        });
    }
    texts(r, &wanted)
}

/// Puts the images of a clipboard in the report; `visuals` name them as the report does. What could not be
/// is said.
pub(crate) fn from_clip(s: &mut Session, images: Option<&Value>, visuals: &mut [Visual]) -> Option<String> {
    let mut wanted = BTreeSet::new();
    for v in visuals.iter_mut() {
        each_own(v, &mut |name| {
            wanted.insert(name.to_string());
            None
        });
    }
    let new = parse(images, &wanted);
    if new.is_empty() {
        return None;
    }
    let asked: Vec<String> = new.iter().map(|h| h.name.clone()).collect();
    let names = match add(s, new) {
        Ok(n) => n,
        Err(e) => return Some(e),
    };
    for v in visuals {
        each_own(v, &mut |name| {
            let i = asked.iter().position(|n| n == name)?;
            names.get(i).cloned()
        });
    }
    None
}

/// The images of the theme there was that the visuals still name, put in the theme `doc` that replaces it.
pub(crate) fn carry(r: &Report, doc: &mut Map<String, Value>) {
    let old = held(r);
    if old.is_empty() {
        return;
    }
    let needed = used(r);
    let mut all = of_doc(doc);
    for h in old.into_iter().filter(|h| needed.contains(&h.name)) {
        if !all.iter().flatten().any(|x| x.name == h.name)
            && let Some(free) = all.iter_mut().find(|x| x.is_none())
        {
            *free = Some(h);
        }
    }
    if all.iter().any(Option::is_some) {
        put(doc, &all);
    }
}

// ---------------------------------------------------------------------------------------------
// Files given with a command
// ---------------------------------------------------------------------------------------------

/// An image file as the report keeps it; `grounds`: the names of those that are to be a ground.
fn read(bytes: &[u8], from: &str, grounds: &[String]) -> Result<(Held, Tile), String> {
    let stem = from.rsplit_once('.').map_or(from, |(s, _)| s);
    let name = Some(named(stem))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "image".into());
    let (most, side) = match grounds.iter().any(|g| same(g, &name)) {
        true => (GROUND_BYTES, pictures::MAX_GROUND_SIDE),
        false => (MAX_BYTES, pictures::MAX_TILE_SIDE),
    };
    let t = pictures::brought_down(bytes, most, side).map_err(|e| format!("`{name}`: {e}"))?;
    let png = t.png.clone();
    Ok((Held { name, png }, t))
}

/// Whether `a`, a name as a command writes it (perhaps the file's), is the image `b`.
fn same(a: &str, b: &str) -> bool {
    let stem = a.rsplit_once('.').map_or(a, |(s, _)| s);
    a.to_lowercase() == b.to_lowercase() || stem.to_lowercase() == b.to_lowercase()
}

/// The images the command `p` gives to a ground.
fn grounds_of(p: &Value) -> Vec<String> {
    let of = p.pointer("/settings/ground/image").and_then(Value::as_str);
    let objects = p.get("objects").and_then(Value::as_array);
    let object = drawn::object_of("ground");
    let named = objects.into_iter().flatten().filter(|x| {
        x.get("object").and_then(Value::as_str) == Some(object.as_str())
            && x.get("property").and_then(Value::as_str) == Some("image")
    });
    let named = named.filter_map(|x| x.get("value")?.as_str());
    of.into_iter().chain(named).map(str::to_string).collect()
}

/// The images a command brings: `images` (paths) and `image_data` (`[{name, data}]`, base64).
fn given(p: &Value) -> Result<Vec<(Held, Tile)>, String> {
    let list = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(l)) if l.len() <= SLOTS => Ok(l.clone()),
        Some(v @ Value::String(_)) => Ok(vec![v.clone()]),
        Some(_) => Err(format!("`{key}` must be a list of {SLOTS} images at most")),
    };
    let mut out = Vec::new();
    let grounds = grounds_of(p);
    for x in list("images")? {
        let path = x.as_str().ok_or("`images` must be a list of paths")?;
        let (bytes, file) = crate::rich::image_file(path)?;
        out.push(read(&bytes, &file, &grounds)?);
    }
    for x in list("image_data")? {
        let of = |k: &str| x.get(k).and_then(Value::as_str);
        let data = of("data").ok_or("`image_data` must be a list of {name, data}, `data` in base64")?;
        let bytes = crate::rich::image_data("image_data", data)?;
        out.push(read(&bytes, of("name").unwrap_or(""), &grounds)?);
    }
    Ok(out)
}

/// Runs a command that may bring images and name them: they are put in the report first, and each setting
/// that names one is given the name it has there. A name no image has is refused. (What
/// fails leaves the report as it was: `Session::execute`.)
pub(crate) fn with_images(
    s: &mut Session,
    p: &Value,
    run: impl FnOnce(&mut Session, &Value) -> Result<Value, String>,
) -> Result<Value, String> {
    let mut p = p.clone();
    let new = given(&p)?;
    crate::motifs::open(&mut p)?;
    // (the motifs name theirs in a choice of their own)
    let mut motifs = p.clone();
    let mut named: Vec<&mut Value> = crate::motifs::images(&mut motifs);
    if let Some(o) = p.as_object_mut() {
        o.shift_remove("images");
        o.shift_remove("image_data");
        for (key, x) in o.iter_mut() {
            match (key.as_str(), x) {
                ("settings", Value::Object(sections)) => {
                    for (section, keys) in sections {
                        for (k, x) in keys.as_object_mut().into_iter().flatten() {
                            if naming().any(|(o, p)| o == drawn::object_of(section) && p == k) {
                                named.push(x);
                            }
                        }
                    }
                }
                ("objects", Value::Array(l)) => {
                    for x in l {
                        let of = |k: &str| x.get(k).and_then(Value::as_str).unwrap_or("");
                        if naming().any(|(o, p)| o == of("object") && p == of("property")) {
                            named.extend(x.get_mut("value"));
                        }
                    }
                }
                // the icons of `visual.icons`
                ("values", Value::Object(l)) => {
                    named.extend(l.values_mut().filter_map(|x| x.get_mut("image")))
                }
                ("others", x @ Value::Object(_)) => named.extend(x.get_mut("image")),
                ("rules", Value::Array(l)) => named.extend(l.iter_mut().filter_map(|x| x.get_mut("image"))),
                _ => {}
            }
        }
    }
    named.retain(|x| x.is_string());
    if new.is_empty() && named.is_empty() {
        crate::motifs::close(&mut p);
        return run(s, &p);
    }
    let there = held(report_ref(s)?);
    for x in &named {
        let asked = x.as_str().unwrap_or("");
        let known = new
            .iter()
            .map(|n| &n.0)
            .chain(&there)
            .any(|h| same(asked, &h.name));
        if !asked.trim().is_empty() && !known {
            let names: Vec<&str> = there.iter().map(|h| h.name.as_str()).collect();
            return Err(format!(
                "no image `{}` in the report (it keeps: {}): give its file in `images`",
                asked.chars().take(MAX_NAME).collect::<String>(),
                if names.is_empty() {
                    "none".into()
                } else {
                    names.join(", ")
                }
            ));
        }
    }
    let told: Vec<(String, Tile)> = new.iter().map(|(h, t)| (h.name.clone(), t.clone())).collect();
    let added = add(s, new.into_iter().map(|n| n.0).collect());
    if let Ok(names) = &added {
        for x in named {
            let asked = x.as_str().unwrap_or("").to_string();
            let brought = told
                .iter()
                .position(|(n, _)| same(&asked, n))
                .and_then(|i| names.get(i));
            if let Some(n) = brought.or_else(|| there.iter().map(|h| &h.name).find(|n| same(&asked, n))) {
                *x = json!(n);
            }
        }
    }
    added.and_then(|names| {
        crate::motifs::put(&mut p, &mut motifs);
        crate::motifs::close(&mut p);
        let mut out = run(s, &p)?;
        if let Some(o) = out.as_object_mut()
            && !told.is_empty()
        {
            let list = names.iter().zip(&told).map(|(name, (_, t))| {
                json!({"name": name, "width": t.width, "height": t.height, "bytes": t.png.len(),
                    "from": {"width": t.from.0, "height": t.from.1}})
            });
            o.insert("images".into(), list.collect());
        }
        Ok(out)
    })
}

/// The images the report keeps, for a listing: `[{name, width, height, bytes, used}]`.
pub(crate) fn list(r: &Report) -> Vec<Value> {
    let needed = used(r);
    held(r)
        .iter()
        .map(|h| {
            let size = crate::images::sniff(&h.png).and_then(|x| x.1).unwrap_or((0, 0));
            json!({"name": h.name, "width": size.0, "height": size.1, "bytes": h.png.len(),
                "used": needed.contains(&h.name)})
        })
        .collect()
}

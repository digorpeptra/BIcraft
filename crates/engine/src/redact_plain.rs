//! What a redacted copy shows in place of the report's pictures and texts, when it is asked to
//! (`file.redact {pictures, texts}`): a plain picture of the same size, a text of the same length. What they
//! replace is not searched for anything: it is not there.
//!
//! Role: edit report png (desktop-compatible)
//!
//! Names stay, since formulas, filters and buttons name things by them; so do the values that a filter, a
//! condition or a colour by value compares with, since the figures depend on them (`data` replaces those
//! of the stored rows). The answer lists both as it does without these options.

use std::path::Path;

use serde_json::Value;

use crate::redact::{is_font, is_picture, is_visual_code, literal, nested_json};
use crate::redact_find::is_credential_name;
use crate::redact_known::Known;
use crate::redact_strip::{Removed, count};

/// Deepest object read.
const MAX_DEPTH: usize = 200;
/// What a text becomes, again and again up to its length.
const FILLER: &str = "text ";
/// Most pixels of a plain picture: a larger one keeps its proportions.
const MAX_PIXELS: u64 = 4_000_000;
/// The size of a picture whose own is not known.
const UNKNOWN: (u32, u32) = (100, 100);
/// The grey of a plain picture.
const GREY: u8 = 0xd9;
/// How a picture kept in a text starts.
const DATA_IMAGE: &str = "data:image/";
/// The start of the plain ones, and of those that the theme names (`crate::patterns`).
const PLAIN_URL: &str = "data:image/png;base64,";
const PLAIN_NAMED_URL: &str = "data:image/png;name=picture;base64,";
const NAMED_URL: &str = "data:image/png;name=";

/// Where a value is compared with the data, or says what is selected: the figures depend on it.
const COMPARED: &[&str] = &[
    "filter",
    "filters",
    "filterConfig",
    "Where",
    "Condition",
    "selector",
    "scopeId",
    "identities",
    "identityValues",
];
/// The names, in the settings of a visual kept as one text, of what it writes on the page.
const SHOWN: &[&str] = &[
    "text",
    "title",
    "subtitle",
    "label",
    "caption",
    "tooltip",
    "description",
    "alttext",
    "placeholder",
    "note",
    "notes",
    "comment",
];

/// A text of as many characters as `s`.
fn filler(s: &str) -> String {
    FILLER.chars().cycle().take(s.chars().count()).collect()
}

/// Whether `s` is a text this module wrote.
pub(crate) fn is_filler(s: &str) -> bool {
    !s.is_empty() && s.chars().eq(FILLER.chars().cycle().take(s.len()))
}

/// The names the objects of a report's document go by, which buttons and bookmarks refer to.
pub(crate) fn references(v: &Value, known: &mut Known, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match v {
        Value::String(s) => {
            if let Some(v) = nested_json(s) {
                references(&v, known, depth.saturating_add(1));
            }
        }
        Value::Array(a) => a
            .iter()
            .for_each(|x| references(x, known, depth.saturating_add(1))),
        Value::Object(o) => {
            for (k, x) in o {
                match x {
                    _ if k == "annotations" => {}
                    Value::String(s) if k == "name" => known.add_name(s),
                    x => references(x, known, depth.saturating_add(1)),
                }
            }
        }
        _ => {}
    }
}

/// Replaces the texts a document of the report shows by others of their length: the runs of its text boxes
/// and the texts its visuals' settings hold. What is known to be harmless stays ([`Known`]): the words of the
/// formats, the names of the file.
pub(crate) fn texts(v: &mut Value, known: &Known, removed: &mut Removed) {
    walk(v, "", "", known, removed, 0);
}

/// `key`: the name `v` is under; `setting`: the property of a visual it is a part of.
fn walk(v: &mut Value, key: &str, setting: &str, known: &Known, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let depth = depth.saturating_add(1);
    match v {
        Value::Array(a) => {
            for x in a {
                let run = (key == "textRuns").then(|| x.get_mut("value")).flatten();
                if let Some(Value::String(s)) = run {
                    replace(s, known, removed);
                }
                walk(x, key, setting, known, removed, depth);
            }
        }
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if COMPARED.contains(&k.as_str())
                    || matches!(k.as_str(), "annotations" | "expression" | "Expression")
                {
                    continue;
                }
                let setting = if key == "properties" { k.as_str() } else { setting };
                match x {
                    Value::String(s) if key == "Literal" && k == "Value" => {
                        // (the name of a font is none of the author's texts, and a credential has its
                        // own placeholder, which the search of the copy knows)
                        let other =
                            setting.to_ascii_lowercase().contains("font") || is_credential_name(setting);
                        if !other {
                            text_literal(s, known, removed);
                        }
                    }
                    Value::String(s) => {
                        // (the older form keeps documents as texts)
                        if let Some(old) = nested_json(s) {
                            let mut new = old.clone();
                            walk(&mut new, k, setting, known, removed, depth);
                            put(s, &old, &new);
                        }
                    }
                    x => walk(x, k, setting, known, removed, depth),
                }
            }
        }
        _ => {}
    }
}

/// `s`, a document kept as a text, when `new` is no longer what it says.
fn put(s: &mut String, old: &Value, new: &Value) {
    if new != old {
        *s = crate::redact_patch::json(s, old, new).unwrap_or_else(|| new.to_string());
    }
}

fn replace(s: &mut String, known: &Known, removed: &mut Removed) {
    if !known.harmless(s) && !s.starts_with(DATA_IMAGE) {
        *s = filler(s);
        count(removed, "texts");
    }
}

/// A text literal of a setting (`'Sales of the year'`), or the settings a visual keeps as one text.
fn text_literal(s: &mut String, known: &Known, removed: &mut Removed) {
    let Some(mut inner) = literal(s) else { return };
    let before = inner.clone();
    if let Some(old) = nested_json(&inner) {
        let mut new = old.clone();
        shown(&mut new, known, removed, 0);
        put(&mut inner, &old, &new);
    } else {
        replace(&mut inner, known, removed);
    }
    if inner != before {
        *s = quoted(&inner);
    }
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The texts on the page in the settings of a visual kept as one text: by their names, as the rest may be a
/// formula or a word of the visual's own.
fn shown(v: &mut Value, known: &Known, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let depth = depth.saturating_add(1);
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| shown(x, known, removed, depth)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                let named = SHOWN.contains(&k.to_ascii_lowercase().as_str());
                match x {
                    Value::String(s) if named => replace(s, known, removed),
                    // (a title of several lines)
                    Value::Array(lines) if named => {
                        for x in lines {
                            match x {
                                Value::String(s) => replace(s, known, removed),
                                x => shown(x, known, removed, depth),
                            }
                        }
                    }
                    x => shown(x, known, removed, depth),
                }
            }
        }
        _ => {}
    }
}

/// The size of a picture, within [`MAX_PIXELS`].
fn size(bytes: &[u8]) -> (u32, u32) {
    let told = crate::images::sniff(bytes).and_then(|(_, size)| size);
    let (w, h) = told
        .or_else(|| {
            let (w, h) = bicraft_render::image_size(bytes)?;
            // (a cast of a float keeps within the type)
            Some((w.round() as u32, h.round() as u32))
        })
        .map_or(UNKNOWN, |(w, h)| (w.max(1), h.max(1)));
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    if pixels <= MAX_PIXELS {
        return (w, h);
    }
    let scale = (MAX_PIXELS as f64 / pixels as f64).sqrt();
    let side = |x: u32| (f64::from(x) * scale).floor().clamp(1.0, MAX_PIXELS as f64) as u32;
    let (w, h) = (side(w), side(h));
    // (one side of a very long picture is its least already)
    let most = |other: u32| u32::try_from(MAX_PIXELS / u64::from(other.max(1))).unwrap_or(u32::MAX);
    (w.min(most(h)), h.min(most(w)))
}

/// A plain PNG of the size of the picture `bytes`.
fn plain_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = size(bytes);
    let mut pixels = tiny_skia::Pixmap::new(w, h)?;
    pixels.fill(tiny_skia::Color::from_rgba8(GREY, GREY, GREY, 255));
    pixels.encode_png().ok()
}

fn plain_svg(bytes: &[u8]) -> Vec<u8> {
    let (w, h) = size(bytes);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"#{GREY:02x}{GREY:02x}{GREY:02x}\"/></svg>"
    )
    .into_bytes()
}

/// The plain picture that takes the place of the part or file `name`: `None` when it is no picture, or
/// one of a custom visual's own. A picture that is no SVG becomes a PNG, whatever its name says: what shows
/// it tells its type from its first bytes.
pub(crate) fn picture(name: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if is_visual_code(name) || is_font(name) {
        return None;
    }
    let svg = Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if svg {
        return Some(plain_svg(bytes));
    }
    // (a part whose name does not say it: its first bytes do)
    (is_picture(name) || crate::images::sniff(bytes).is_some_and(|(mime, _)| mime != "image/svg+xml"))
        .then(|| plain_png(bytes))
        .flatten()
}

/// Whether the part or file `name` is a plain picture already.
pub(crate) fn is_plain_picture(name: &str, bytes: &[u8]) -> bool {
    picture(name, bytes).is_some_and(|p| p == bytes)
}

/// Where the picture of a text that starts with one ends. One that is not in base64 may hold anything: it goes
/// to the end of the text.
fn url_end(s: &str) -> usize {
    let head = s.split_once(',').map_or(s, |(head, _)| head);
    if !head.to_ascii_lowercase().ends_with(";base64") {
        return s.len();
    }
    let start = head.len().saturating_add(1);
    let data = s.get(start..).unwrap_or_default();
    let of_url = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '-' | '_' | '%');
    data.find(|c| !of_url(c))
        .map_or(s.len(), |n| start.saturating_add(n))
}

/// The plain picture that takes the place of the `data:` URL `url`.
fn plain_url(url: &str) -> String {
    let bytes = crate::images::decode_data_url(url).unwrap_or_default();
    let head = if url.starts_with(NAMED_URL) {
        PLAIN_NAMED_URL
    } else {
        PLAIN_URL
    };
    let png = plain_png(&bytes).unwrap_or_default();
    format!("{head}{}", bicraft_env::encode::base64(&png))
}

/// Where the first picture of `s` starts, whatever the case it is written in.
fn first_url(s: &str) -> Option<usize> {
    s.as_bytes()
        .windows(DATA_IMAGE.len())
        .position(|w| w.eq_ignore_ascii_case(DATA_IMAGE.as_bytes()))
}

/// `s` with each picture it holds as a `data:` URL made plain, and their number; `None` without any.
fn plain_urls(s: &str) -> Option<(String, usize)> {
    let mut at = first_url(s)?;
    let (mut out, mut rest, mut n) = (String::new(), s, 0usize);
    loop {
        out.push_str(rest.get(..at)?);
        rest = rest.get(at..)?;
        let end = url_end(rest);
        out.push_str(&plain_url(rest.get(..end)?));
        n = n.saturating_add(1);
        rest = rest.get(end..)?;
        match first_url(rest) {
            Some(next) => at = next,
            None => break,
        }
    }
    out.push_str(rest);
    Some((out, n))
}

/// Makes plain the pictures that the texts of a document hold as `data:` URLs (a theme's, a button's icon).
pub(crate) fn pictures(v: &mut Value, removed: &mut Removed, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let depth = depth.saturating_add(1);
    match v {
        Value::String(s) => {
            if first_url(s).is_none() {
                return;
            }
            if let Some(old) = nested_json(s) {
                let mut new = old.clone();
                pictures(&mut new, removed, depth);
                put(s, &old, &new);
                return;
            }
            let own = literal(s);
            let inner = own.as_deref().unwrap_or(s);
            if let Some(old) = own.as_deref().and_then(nested_json) {
                let (mut new, mut text) = (old.clone(), inner.to_string());
                pictures(&mut new, removed, depth);
                put(&mut text, &old, &new);
                *s = quoted(&text);
            } else if let Some((new, n)) = plain_urls(inner) {
                *s = if own.is_some() { quoted(&new) } else { new };
                let all = removed.entry("pictures").or_insert(0);
                *all = all.saturating_add(n);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| pictures(x, removed, depth)),
        Value::Object(o) => o.values_mut().for_each(|x| pictures(x, removed, depth)),
        _ => {}
    }
}

/// Whether every picture that `s` holds as a `data:` URL is a plain one.
pub(crate) fn only_plain_urls(s: &str) -> bool {
    plain_urls(s).is_none_or(|(new, _)| new == s)
}

/// Whether `s` is a plain picture and nothing else.
pub(crate) fn is_plain_url(s: &str) -> bool {
    s.starts_with(DATA_IMAGE) && url_end(s) == s.len() && only_plain_urls(s)
}

/// A document of the report, as a JSON text, with what was asked replaced.
pub(crate) fn document(
    text: &str,
    known: &Known,
    (wants_texts, wants_pictures): (bool, bool),
    removed: &mut Removed,
) -> Option<String> {
    let old = nested_json(text)?;
    let mut new = old.clone();
    if wants_texts {
        texts(&mut new, known, removed);
    }
    if wants_pictures {
        pictures(&mut new, removed, 0);
    }
    let mut out = text.to_string();
    put(&mut out, &old, &new);
    Some(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_picture_gives_way_to_a_plain_one_of_its_size() {
        let mut p = tiny_skia::Pixmap::new(30, 20).unwrap();
        p.fill(tiny_skia::Color::from_rgba8(200, 10, 10, 255));
        let png = p.encode_png().unwrap();
        for name in ["logo.png", "logo.jpg", "logo0123"] {
            let plain = picture(name, &png).unwrap();
            assert_eq!(size(&plain), (30, 20));
            assert!(plain != png && is_plain_picture(name, &plain) && !is_plain_picture(name, &png));
        }
        let svg =
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"10\"><text>Acme</text></svg>";
        let plain = picture("a.svg", svg).unwrap();
        assert_eq!(size(&plain), (40, 10));
        assert!(is_plain_picture("a.svg", &plain));
        // what does not read as a picture, and sizes only a header says
        assert!(picture("broken.png", b"no picture").is_some_and(|p| size(&p) == UNKNOWN));
        assert!(picture("font.woff", b"wOFF").is_none() && picture("x.bin", b"\x01\x02").is_none());
        for side in [(1u32 << 20, 1u32 << 20), (1 << 20, 1), (3, 1 << 20)] {
            let mut huge = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            huge.extend(side.0.to_be_bytes());
            huge.extend(side.1.to_be_bytes());
            let plain = picture("huge.png", &huge).unwrap();
            let (w, h) = size(&plain);
            assert!(u64::from(w) * u64::from(h) <= MAX_PIXELS && is_plain_picture("huge.png", &plain));
        }
    }

    #[test]
    fn pictures_in_texts_are_found_wherever_they_stand() {
        let url = "data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=";
        let all = [
            url.to_string(),
            format!("'{url}'"),
            format!("url(\"{url}\") no-repeat, url({url})"),
            "DATA:image/svg+xml;utf8,<svg>it's \"Acme\")</svg>".to_string(),
            json!({"icon": format!("'{url}'"), "deep": json!({"a": url}).to_string()}).to_string(),
        ];
        for s in all {
            assert!(!only_plain_urls(&s), "{s}");
            let (mut v, mut removed) = (json!([s]), Removed::new());
            pictures(&mut v, &mut removed, 0);
            let new = v[0].as_str().unwrap();
            assert!(!new.contains("svg") && !new.contains("Acme"), "{new}");
            assert!(removed["pictures"] > 0);
            let (mut again, mut none) = (v.clone(), Removed::new());
            pictures(&mut again, &mut none, 0);
            assert_eq!(again, v, "a plain one stays");
        }
    }
}

//! BIcraft's built-in report templates (docs/dev/templates.md): for each template, in English and
//! French, the engine commands that build its model (synthetic data typed in, measures, a hidden
//! targets table, translations), its theme and its report, with the images its pages show.
//! `template.list` and `template.new` (bicraft-engine) read them here; the app's File › New
//! gallery reads [`list`] and [`thumbnail`] directly, so it shows them with no session open.
//!
//! The files live in `templates/<id>/` (`meta.json`, `en.json`, `fr.json`, optional
//! `<lang>-<variant>.json`, images, `thumb.png`, `thumb-fr.png`); `build.rs` deflates them into two catalogues
//! embedded here and read on first use: the gallery's (metadata and thumbnails) and the batches'.
//!
//! Role: find report (locale)
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::io::Read;
use std::sync::OnceLock;

use serde_json::Value;

/// Each template's `meta.json` and thumbnails; in the browser, once its server has given them
/// (`bicraft_parts::TEMPLATES`).
pub fn packed() -> Option<&'static [u8]> {
    bicraft_parts::embedded!(
        bicraft_parts::TEMPLATES,
        include_bytes!(concat!(env!("OUT_DIR"), "/index.bin"))
    )
}
/// Each template's command batches and images.
static DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/data.bin"));
/// Largest file inflated (the largest batch is under 2 MB).
const MAX_INFLATED: usize = 64 << 20;

/// The categories of the gallery: id, English name, French name.
pub const CATEGORIES: &[(&str, &str, &str)] = &[
    ("showcase", "Showcase", "Vitrine"),
    ("sales", "Sales and marketing", "Ventes et marketing"),
    ("finance", "Finance", "Finance"),
    ("operations", "Operations", "Opérations"),
    ("people", "People", "Ressources humaines"),
    ("public", "Public and non-profit", "Public et associatif"),
    ("ideas", "Ideas", "Idées"),
];

/// The two languages every template is written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Fr,
}

impl Lang {
    /// `en` or `fr`.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fr => "fr",
        }
    }

    /// The model culture of a template in this language: `en-US` or `fr-FR`.
    pub fn culture(self) -> &'static str {
        match self {
            Lang::En => "en-US",
            Lang::Fr => "fr-FR",
        }
    }

    /// The template language of a language tag (`fr`, `fr-FR`, `fr_CA`): French for French,
    /// English for every other well-formed tag; `None` for an empty one.
    pub fn of_tag(tag: &str) -> Option<Lang> {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
        if primary.is_empty() {
            None
        } else if primary.eq_ignore_ascii_case("fr") {
            Some(Lang::Fr)
        } else {
            Some(Lang::En)
        }
    }
}

/// A category's name in `lang` (its id when unknown).
pub fn category_name(id: &str, lang: Lang) -> &str {
    CATEGORIES
        .iter()
        .find(|c| c.0 == id)
        .map_or(id, |c| if lang == Lang::Fr { c.2 } else { c.1 })
}

/// How `template.new` moves a template's dates to the last complete month (`meta.json` `dates`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Dates {
    /// By whole months: reports over the last twelve months or a schedule.
    #[default]
    Months,
    /// By whole weeks, so each day keeps its weekday: reports over the last weeks.
    Weeks,
    /// By whole years, so each month stays itself and a year to date meets the same months of the
    /// year before.
    Years {
        /// The last date the data is written for, past `as_of`: two whole years end there.
        until: String,
        /// The tables whose rows after the last complete month are left out.
        cut: Vec<String>,
        /// The tables that move by whole months all the same (dates to come).
        months: Vec<String>,
    },
    /// Not at all: a report of examples, whose texts name dates of its data.
    Fixed,
}

/// One template, in one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// Its folder name (`retail`).
    pub id: String,
    /// One of [`CATEGORIES`].
    pub category: String,
    /// The last date its data describes (`2026-11-30`): `template.new` moves the data forward
    /// from it.
    pub as_of: String,
    pub dates: Dates,
    /// Text columns that name a quarter (`Lead cohort[Cohort quarter]`: `2026 Q2`), with the
    /// column that sorts each: they move by whole quarters.
    pub quarters: Vec<(String, String, String)>,
    pub name: String,
    pub description: String,
    /// Its pages' names, in order.
    pub pages: Vec<String>,
    /// Other layouts of the same report (`phone`).
    pub variants: Vec<String>,
}

struct Entry {
    path: String,
    start: usize,
    len: usize,
    raw_len: usize,
}

/// Reads a catalogue's index: lines `path \t deflated length \t inflated length`, an empty
/// line, then the deflated files in index order.
fn entries(pack: &'static [u8]) -> Vec<Entry> {
    let (index, body) = match pack.windows(2).position(|w| w == b"\n\n") {
        Some(i) => (pack.get(..i).unwrap_or(&[]), i.saturating_add(2)),
        None if pack.first() == Some(&b'\n') => (&[][..], 1),
        None => return Vec::new(),
    };
    let Ok(index) = std::str::from_utf8(index) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut at = body;
    for line in index.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let [path, len, raw] = f.as_slice() else {
            return Vec::new();
        };
        let (Ok(len), Ok(raw_len)) = (len.parse::<usize>(), raw.parse::<usize>()) else {
            return Vec::new();
        };
        out.push(Entry {
            path: (*path).to_string(),
            start: at,
            len,
            raw_len,
        });
        at = at.saturating_add(len);
    }
    out
}

fn index() -> &'static [Entry] {
    static E: OnceLock<Vec<Entry>> = OnceLock::new();
    match packed() {
        Some(pack) => E.get_or_init(|| entries(pack)),
        None => &[],
    }
}

fn data() -> &'static [Entry] {
    static E: OnceLock<Vec<Entry>> = OnceLock::new();
    E.get_or_init(|| entries(DATA))
}

/// Inflates file `path` of a catalogue.
fn read(pack: &'static [u8], list: &[Entry], path: &str) -> Option<Vec<u8>> {
    let e = list.iter().find(|e| e.path == path)?;
    if e.raw_len > MAX_INFLATED {
        return None;
    }
    let bytes = pack.get(e.start..e.start.checked_add(e.len)?)?;
    let mut out = Vec::with_capacity(e.raw_len);
    flate2::read::DeflateDecoder::new(bytes)
        .take(e.raw_len as u64)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() == e.raw_len).then_some(out)
}

/// Every template's id, in the gallery's order (by category, then name in English).
pub fn ids() -> Vec<String> {
    list(Lang::En).into_iter().map(|t| t.id).collect()
}

/// Every template in `lang`, by category (in [`CATEGORIES`] order) then name.
pub fn list(lang: Lang) -> Vec<Template> {
    let mut out: Vec<Template> = index()
        .iter()
        .filter_map(|e| e.path.strip_suffix("/meta.json"))
        .filter_map(|id| get(id, lang))
        .collect();
    let rank = |c: &str| CATEGORIES.iter().position(|x| x.0 == c).unwrap_or(usize::MAX);
    out.sort_by(|a, b| {
        rank(&a.category)
            .cmp(&rank(&b.category))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Template `id` in `lang`.
pub fn get(id: &str, lang: Lang) -> Option<Template> {
    let raw = read(packed()?, index(), &format!("{id}/meta.json"))?;
    let v: Value = serde_json::from_slice(&raw).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let l = |k: &str| {
        v.get(k)
            .and_then(|x| x.get(lang.code()))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let strings = |x: Option<&Value>| -> Vec<String> {
        x.and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let dates = match v.get("dates") {
        Some(Value::String(w)) if w == "weeks" => Dates::Weeks,
        Some(Value::String(w)) if w == "fixed" => Dates::Fixed,
        Some(d @ Value::Object(_)) => Dates::Years {
            until: d.get("until").and_then(Value::as_str).unwrap_or("").to_string(),
            cut: strings(d.get("cut")),
            months: strings(d.get("months")),
        },
        _ => Dates::Months,
    };
    let quarters = v
        .get("quarters")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let k = |k: &str| q.get(k).and_then(Value::as_str).map(str::to_string);
            Some((k("table")?, k("column")?, k("sort")?))
        })
        .collect();
    Some(Template {
        id: id.to_string(),
        dates,
        quarters,
        category: s("category"),
        as_of: s("as_of"),
        name: l("name"),
        description: l("description"),
        pages: strings(v.get("pages").and_then(|p| p.get(lang.code()))),
        variants: strings(v.get("variants")),
    })
}

/// Template `id`'s thumbnail: its first page in `lang` as a PNG.
pub fn thumbnail(id: &str, lang: Lang) -> Option<Vec<u8>> {
    let name = match lang {
        Lang::En => "thumb.png",
        Lang::Fr => "thumb-fr.png",
    };
    read(packed()?, index(), &format!("{id}/{name}"))
}

/// Template `id`'s command batch in `lang` (a JSON array of `{command, params}`), or the batch of
/// layout `variant`.
pub fn batch(id: &str, lang: Lang, variant: Option<&str>) -> Option<String> {
    let name = match variant {
        Some(v) => format!("{id}/{}-{v}.json", lang.code()),
        None => format!("{id}/{}.json", lang.code()),
    };
    String::from_utf8(read(DATA, data(), &name)?).ok()
}

/// Image `name` of template `id` (a file its batches name).
pub fn file(id: &str, name: &str) -> Option<Vec<u8>> {
    if name.ends_with(".json") || name.contains('/') {
        return None;
    }
    read(DATA, data(), &format!("{id}/{name}"))
}

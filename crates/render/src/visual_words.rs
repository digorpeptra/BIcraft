//! The words BIcraft's own visuals write (format pane, data roles, tooltips, landing page and
//! notes) in the seven languages of the app, and the marks and names of each one's culture: one
//! catalogue by language (`visual_words/<tag>.json`), its keys the English phrases. This renderer
//! reads it, and the engine compiles it into the visuals' TypeScript
//! (`crates/engine/src/visual_runtime.rs` `catalog_ts`), so both write the same words.
//! Role: read text locale

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock, PoisonError};

/// The languages: the short tag the layouts take (`lang`), the culture its numbers and dates
/// follow, and its phrases (none for English, which is the key).
const LANGS: [(&str, &str, &str); 7] = [
    ("en", "en-US", "{}"),
    ("fr", "fr-FR", include_str!("visual_words/fr.json")),
    ("de", "de-DE", include_str!("visual_words/de.json")),
    ("es", "es-ES", include_str!("visual_words/es.json")),
    ("pt", "pt-BR", include_str!("visual_words/pt-BR.json")),
    ("ja", "ja-JP", include_str!("visual_words/ja.json")),
    ("zh", "zh-CN", include_str!("visual_words/zh-Hans.json")),
];

type Phrases = BTreeMap<String, String>;

/// Every language's short tag and its culture, English first.
pub fn languages() -> impl Iterator<Item = (&'static str, &'static str)> {
    LANGS.iter().map(|(l, c, _)| (*l, *c))
}

/// The catalogue's language of a UI language or host locale tag (`pt-PT` is `pt`, `zh-CN` is
/// `zh`), `en` for one it does not have; Chinese in traditional characters is not `zh`, whose
/// phrases are in simplified ones. A region with a culture of its own keeps it beside the language's
/// words: `pt-PT` and `es-MX` write the words of `pt` and `es` and their own marks and dates
/// ([`regions`]). The TypeScript twin is `langOf` in `crates/engine/src/visual_runtime/strings.ts`.
///
/// A reader's language with the culture of the report's numbers and dates ([`reader_lang`]) stays so.
pub fn lang_of(tag: &str) -> &'static str {
    match tag.split_once(NUMBERS) {
        Some((words, culture)) => pair(words_of(words), culture),
        None => {
            let words = words_of(tag);
            if !tag.contains(['-', '_']) {
                return words;
            }
            let tag = tag.trim().replace('_', "-");
            match regions().find(|(l, c)| *l == words && c.eq_ignore_ascii_case(&tag)) {
                Some((_, culture)) => pair(words, culture),
                None => words,
            }
        }
    }
}

/// The cultures of the languages' other regions, each with its language: those of the culture table but
/// the one [`languages`] gives.
pub fn regions() -> impl Iterator<Item = (&'static str, &'static str)> {
    bicraft_locale::Locale::all().iter().filter_map(|c| {
        let (lang, own) = languages().find(|(l, _)| *l == c.language())?;
        (c.name != own && words_of(c.name) == lang).then_some((lang, c.name))
    })
}

/// Between a reader's language and the culture of the report's numbers and dates.
const NUMBERS: char = '+';

/// Language `lang` for the words, and `culture` for the numbers and the dates: a visual of BIcraft's shown
/// by a server to a reader of another language than the report's.
pub(crate) fn reader_lang(lang: &str, culture: &str) -> String {
    format!("{}{NUMBERS}{culture}", words_of(lang))
}

/// The language of the words in a [`reader_lang`]; `None` for a language alone.
pub(crate) fn reader_words(lang: &str) -> Option<&'static str> {
    lang.contains(NUMBERS).then(|| words_of(lang))
}

/// The one text of language `words` with the culture `culture` gives: as many are kept as there are
/// languages and cultures in the tables.
fn pair(words: &'static str, culture: &str) -> &'static str {
    static PAIRS: Mutex<BTreeMap<(&str, &str), &'static str>> = Mutex::new(BTreeMap::new());
    let culture = bicraft_locale::Locale::get(culture).name;
    let mut pairs = PAIRS.lock().unwrap_or_else(PoisonError::into_inner);
    pairs
        .entry((words, culture))
        .or_insert_with(|| Box::leak(format!("{words}{NUMBERS}{culture}").into_boxed_str()))
}

/// The catalogue's language of the words in `tag` ([`lang_of`]).
fn words_of(tag: &str) -> &'static str {
    let tag = tag.split(NUMBERS).next().unwrap_or_default();
    let t = tag.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = t.split('-');
    let first = parts.next().unwrap_or("");
    if first == "zh" && parts.any(|p| matches!(p, "hant" | "tw" | "hk" | "mo")) {
        return "en";
    }
    languages().map(|(l, _)| l).find(|l| *l == first).unwrap_or("en")
}

/// The culture of the numbers and dates written in language `lang` ([`lang_of`]).
pub fn culture_of(lang: &str) -> &'static bicraft_locale::Locale {
    let l = lang_of(lang);
    if let Some((_, culture)) = l.split_once(NUMBERS) {
        return bicraft_locale::Locale::get(culture);
    }
    let name = languages().find(|(x, _)| *x == l).map_or("en-US", |(_, c)| c);
    bicraft_locale::Locale::get(name)
}

fn all() -> &'static BTreeMap<&'static str, Phrases> {
    static ALL: OnceLock<BTreeMap<&'static str, Phrases>> = OnceLock::new();
    ALL.get_or_init(|| {
        LANGS
            .iter()
            .map(|(l, _, text)| (*l, serde_json::from_str(text).unwrap_or_default()))
            .collect()
    })
}

/// The phrases of language `lang` by their English key; none for English.
pub fn phrases(lang: &str) -> Option<&'static BTreeMap<String, String>> {
    all().get(words_of(lang)).filter(|p| !p.is_empty())
}

/// The English text of a key: what is before its context (`Range|axis` is "Range").
pub fn english(key: &str) -> &str {
    key.split_once('|').map_or(key, |(text, _)| text)
}

/// The phrase `key` in language `lang`, its English when the language has none.
pub fn word(lang: &str, key: &'static str) -> &'static str {
    phrases(lang)
        .and_then(|p| p.get(key))
        .map_or_else(|| english(key), String::as_str)
}

/// [`word`] with its `{0}`, `{1}`… replaced by `args`, read once: a `{1}` inside an argument
/// stays as it is.
pub fn fill(lang: &str, key: &'static str, args: &[&str]) -> String {
    filled(word(lang, key), args)
}

fn filled(text: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let arg = after.split_once('}').and_then(|(n, tail)| {
            let i: usize = n.parse().ok()?;
            Some((args.get(i)?, tail))
        });
        match arg {
            Some((a, tail)) => {
                out.push_str(a);
                rest = tail;
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A display name of a visual's capabilities in language `lang`: its phrase, or the phrase of
/// its numbered form (`Series 3` is `Series {0}`); `None` when the catalogue lacks it.
pub fn display_name(lang: &str, name: &str) -> Option<String> {
    let l = words_of(lang);
    let Some(p) = phrases(l) else {
        return (l == "en").then(|| english(name).to_string());
    };
    if let Some(t) = p.get(name) {
        return Some(t.clone());
    }
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let tail = name.get(start..)?;
    let len = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
    let (n, after) = tail.split_at_checked(len)?;
    let key = format!("{}{{0}}{after}", name.get(..start)?);
    p.get(&key).map(|t| filled(t, &[n]))
}

/// The phrase of a format pane given by its English and its French, in language `lang`: a phrase with a
/// context (`Range|axis`) is the one its French is of. `None` when the catalogue lacks it.
pub fn translated(lang: &str, en: &str, fr: &str) -> Option<String> {
    let has = |key: &String| phrases("fr").and_then(|p| p.get(key)).is_some_and(|t| t == fr);
    let of_context = || {
        let all = phrases(lang)?.iter();
        let mut same = all.filter(|(k, _)| k.contains('|') && english(k) == en && has(k));
        same.next().map(|(_, t)| t.clone())
    };
    phrases(lang)?;
    let plain = phrases("fr").is_some_and(|p| p.get(en).is_some_and(|t| t == fr));
    let context = if plain { None } else { of_context() };
    context.or_else(|| display_name(lang, en))
}

/// The months' short names as headings and ticks write them (`Jan`, `janv.`, `1月`).
pub fn month_names(lang: &str) -> &'static [&'static str; 12] {
    let c = culture_of(lang);
    // a culture whose short names are bare numbers (ja) writes its full ones
    if c.months_abbr
        .iter()
        .all(|m| m.bytes().all(|b| b.is_ascii_digit()))
    {
        &c.months
    } else {
        &c.months_abbr
    }
}

/// How language `lang` writes a month and its year, and a month and its day: `{m}` the month's
/// short name, `{y}` the year, `{d}` the day.
pub fn month_patterns(lang: &str) -> (&'static str, &'static str) {
    let culture = culture_of(lang);
    match words_of(culture.name) {
        "en" if culture.day_first() => ("{m} {y}", "{d} {m}"),
        "en" => ("{m} {y}", "{m} {d}"),
        "de" => ("{m} {y}", "{d}. {m}"),
        "ja" | "zh" => ("{y}年{m}", "{m}{d}日"),
        _ => ("{m} {y}", "{d} {m}"),
    }
}

/// Month `m` (1 to 12) with its year `y`, or with its day `d` when `year` is false.
pub(crate) fn month_with(lang: &str, m: i64, n: i64, year: bool) -> String {
    let name = usize::try_from(m - 1)
        .ok()
        .and_then(|i| month_names(lang).get(i))
        .copied()
        .unwrap_or("");
    let (y, d) = month_patterns(lang);
    let (pattern, mark) = if year { (y, "{y}") } else { (d, "{d}") };
    pattern.replace("{m}", name).replace(mark, &n.to_string())
}

/// `s` (a number written with English marks) with the marks of language `lang`'s culture: its
/// decimal and group separators, no separator in a whole part of four digits where the culture
/// leaves it out (es: `1234`, `12.345`).
pub(crate) fn local_marks(s: &str, lang: &str) -> String {
    let d = &culture_of(lang).display;
    let alone = d.min_grouping >= 2
        && s.matches(',').count() == 1
        && s.split_once(',')
            .is_some_and(|(int, _)| int.chars().filter(char::is_ascii_digit).count() == 1);
    s.chars()
        .filter(|c| !(alone && *c == ','))
        .map(|c| match c {
            ',' => d.group,
            '.' => d.decimal,
            c => c,
        })
        .collect()
}

/// `s` (a number with its culture's marks) with the culture's percent sign.
pub(crate) fn percent(s: &str, lang: &str) -> String {
    let p = culture_of(lang).display.percent;
    format!("{}{s}{}", p.prefix, p.suffix)
}

#[cfg(test)]
#[path = "visual_words_tests.rs"]
mod tests;

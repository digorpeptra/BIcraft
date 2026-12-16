//! The order in which Power BI Desktop's engine sorts text values, as a sort key.
//! Role: sort text (desktop-compatible)
//!
//! Read from Power BI Desktop 2.160.1233.0 (Store, 2026-12-15): the CSV export of a table visual
//! sorted by a text column of 90 synthetic values (docs/formats/export-data.md, "Text order").
//! What Desktop did, and what this key reproduces:
//!
//! - a hyphen-minus and an apostrophe count for nothing at first (`-Pedals` sorts as `Pedals`,
//!   `co-op` next to `coop`); between two values that differ only by them, the one without
//!   comes first (`coop`, `co-op`; `its`, `it's`);
//! - other punctuation and symbols come before digits, digits before letters; the ASCII
//!   symbols in code point order, except `+ < = >`, which come after `~`;
//! - digits compare one by one (`10` before `9`);
//! - letters ignore case and accents at first (`école` next to `ecole`, `Ärger` with `a`);
//!   `æ` sorts as `ae`, `œ` as `oe`, `ß` as `ss`, `ø` as `o`; between two values equal so far,
//!   the one without accents or ligatures comes first (`ecole`, `école`; `oeuf`, `Œuf`); accents
//!   compare from the left, a
//!   letter without one first (`eé` before `ée`, `resumé` before `résumé`), acute before grave
//!   before circumflex before diaeresis;
//! - other scripts come after Latin, in code point order (Greek, Cyrillic, Hebrew, Arabic,
//!   Thai), Hangul before the Han ideographs.
//!
//! DAX's `<` and `=` between texts (Power BI Desktop 2.161.732.0, 2026-12-15: 118 texts compared
//! pairwise by queries on its engine) follow [`compare_without_case`]: the same order, with texts
//! that differ only by case equal in every script (`Ωmega` = `ωmega`, `жук` = `ЖУК`), a ligature
//! equal to its letters (`ß` = `ss`, `Œuf` = `oeuf`, where a sort still puts the letters first),
//! an accent, `-` or `'` still a difference (`ecole` < `école`, `coop` < `co-op`).
//!
//! BIcraft's choices where nothing was observed: non-ASCII symbols after the ASCII ones, in code
//! point order; the order of the other accents; kana after Hangul; a last tie broken by code
//! points (so an upper-case letter before its lower case, as `Ωmega` came before `ωmega`).

/// The parts of a key, in the order they are compared.
const SYMBOL: u32 = 0x100;
const OTHER_SYMBOL: u32 = 0x1000;
const DIGIT: u32 = 0x20_0000;
const LATIN: u32 = 0x30_0000;
const OTHER_LETTER: u32 = 0x40_0000;
/// Between the key's levels: below every weight.
const LEVEL: u32 = 0;
/// The secondary weight of a letter without accent.
const PLAIN: u32 = 1;

// accents and ligatures (secondary weights); their order among themselves is BIcraft's
// acute, grave, circumflex, diaeresis in this order: Desktop 2.161.732.0 (ee, eé, eè, ée, èe, êe, ëe)
const ACUTE: u32 = 2;
const GRAVE: u32 = 3;
const CIRCUMFLEX: u32 = 4;
const TILDE: u32 = 5;
const DIAERESIS: u32 = 6;
const RING: u32 = 7;
const CEDILLA: u32 = 8;
const STROKE: u32 = 9;
const CARON: u32 = 10;
const MACRON: u32 = 11;
const BREVE: u32 = 12;
const OGONEK: u32 = 13;
const DOT: u32 = 14;
const DOUBLE_ACUTE: u32 = 15;
/// A ligature after its letters in a sort (`oeuf`, `Œuf`); DAX's `=` takes them for equal
/// ([`compare_without_case`]).
const LIGATURE: u32 = 16;
const VARIANT: u32 = 17;
/// Combining marks (U+0300 to U+036F) weigh this plus their offset.
const COMBINING: u32 = 32;

/// The sort key of `s`: comparing two keys orders their texts as Desktop does. Equal keys
/// mean equal texts.
pub fn sort_key(s: &str) -> Vec<u32> {
    let mut key = sort_key_without_case(s);
    key.push(LEVEL);
    key.extend(s.chars().map(u32::from));
    key
}

/// [`sort_key`] without its last level: texts that differ only by case (`apple`, `Apple`) get
/// equal keys, as the engine takes them for one value.
pub fn sort_key_without_case(s: &str) -> Vec<u32> {
    key_without_case(s, LIGATURE)
}

/// [`sort_key_without_case`] with `ligature` as the secondary weight of a ligature.
fn key_without_case(s: &str, ligature: u32) -> Vec<u32> {
    let mut primary: Vec<u32> = Vec::with_capacity(s.len());
    let mut secondary: Vec<u32> = Vec::with_capacity(s.len());
    let mut ignored: Vec<u32> = Vec::new();
    for (pos, c) in (1u32..).zip(s.chars()) {
        if c == '-' || c == '\'' {
            ignored.push(pos);
            ignored.push(u32::from(c));
            continue;
        }
        if ('\u{300}'..='\u{36f}').contains(&c) {
            // a combining accent marks the letter before it
            let w = COMBINING + (u32::from(c) - 0x300);
            match secondary.last_mut() {
                Some(m) => *m = w,
                None => ignored.extend([pos, u32::from(c)]),
            }
            continue;
        }
        if c.is_ascii() {
            primary.push(weight(c.to_ascii_lowercase()));
            secondary.push(PLAIN);
            continue;
        }
        let (base, mark) = fold(c);
        let mark = if mark == LIGATURE { ligature } else { mark };
        for (i, b) in base.chars().enumerate() {
            primary.push(weight(b));
            secondary.push(if i == 0 { mark } else { PLAIN });
        }
        if base.is_empty() {
            primary.push(weight(c));
            secondary.push(mark);
        }
    }
    let mut key = primary;
    key.push(LEVEL);
    key.extend(secondary);
    key.push(LEVEL);
    key.extend(ignored);
    key
}

/// The primary weight of a character already folded (lower case, no accent).
fn weight(c: char) -> u32 {
    let cp = u32::from(c);
    if c.is_ascii() {
        return match c {
            'a'..='z' => LATIN + (cp - u32::from('a')),
            '0'..='9' => DIGIT + (cp - u32::from('0')),
            // math symbols after `~`
            '+' | '<' | '=' | '>' => SYMBOL + 0x80 + cp,
            _ if c.is_ascii_control() => 1 + cp,
            _ => SYMBOL + cp,
        };
    }
    if c.is_numeric() {
        return DIGIT + 0x10 + cp;
    }
    if !c.is_alphabetic() {
        return OTHER_SYMBOL + cp;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let cp = u32::from(lower);
    // Hangul before the Han ideographs (and the scripts after them)
    let hangul = matches!(cp, 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF);
    let rank = if hangul {
        1
    } else if cp >= 0x2E80 {
        2
    } else {
        0
    };
    OTHER_LETTER + rank * 0x11_0000 + cp
}

/// The primary weight of an ASCII byte, its case ignored: two ASCII texts without `-` or `'`
/// compare as the sequences of their bytes' weights.
pub fn ascii_weight(c: u8) -> u32 {
    weight(char::from(c.to_ascii_lowercase()))
}

/// A non-ASCII `c` as its base letters (lower case) and its secondary weight; an empty base keeps
/// `c`.
fn fold(c: char) -> (&'static str, u32) {
    if c == '\u{130}' {
        // capital I with a dot above
        return ("i", DOT);
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    let (base, mark) = latin(lower);
    if base.is_empty() {
        ("", PLAIN)
    } else {
        (base, mark)
    }
}

/// The Latin-1 and Latin Extended-A lower-case letters with accents or ligatures: their base
/// letters and accent (BIcraft's table, from the letters' names).
fn latin(c: char) -> (&'static str, u32) {
    match c {
        'à' => ("a", GRAVE),
        'á' => ("a", ACUTE),
        'â' => ("a", CIRCUMFLEX),
        'ã' => ("a", TILDE),
        'ä' => ("a", DIAERESIS),
        'å' => ("a", RING),
        'ā' => ("a", MACRON),
        'ă' => ("a", BREVE),
        'ą' => ("a", OGONEK),
        'æ' => ("ae", LIGATURE),
        'ç' => ("c", CEDILLA),
        'ć' => ("c", ACUTE),
        'ĉ' => ("c", CIRCUMFLEX),
        'ċ' => ("c", DOT),
        'č' => ("c", CARON),
        'ď' => ("d", CARON),
        'đ' | 'ð' => ("d", STROKE),
        'è' => ("e", GRAVE),
        'é' => ("e", ACUTE),
        'ê' => ("e", CIRCUMFLEX),
        'ë' => ("e", DIAERESIS),
        'ē' => ("e", MACRON),
        'ĕ' => ("e", BREVE),
        'ė' => ("e", DOT),
        'ę' => ("e", OGONEK),
        'ě' => ("e", CARON),
        'ĝ' => ("g", CIRCUMFLEX),
        'ğ' => ("g", BREVE),
        'ġ' => ("g", DOT),
        'ģ' => ("g", CEDILLA),
        'ĥ' => ("h", CIRCUMFLEX),
        'ħ' => ("h", STROKE),
        'ì' => ("i", GRAVE),
        'í' => ("i", ACUTE),
        'î' => ("i", CIRCUMFLEX),
        'ï' => ("i", DIAERESIS),
        'ĩ' => ("i", TILDE),
        'ī' => ("i", MACRON),
        'ĭ' => ("i", BREVE),
        'į' => ("i", OGONEK),
        'ı' => ("i", VARIANT),
        'ĳ' => ("ij", LIGATURE),
        'ĵ' => ("j", CIRCUMFLEX),
        'ķ' => ("k", CEDILLA),
        'ĸ' => ("k", VARIANT),
        'ĺ' => ("l", ACUTE),
        'ļ' => ("l", CEDILLA),
        'ľ' => ("l", CARON),
        'ŀ' => ("l", DOT),
        'ł' => ("l", STROKE),
        'ñ' => ("n", TILDE),
        'ń' => ("n", ACUTE),
        'ņ' => ("n", CEDILLA),
        'ň' => ("n", CARON),
        'ŉ' | 'ŋ' => ("n", VARIANT),
        'ò' => ("o", GRAVE),
        'ó' => ("o", ACUTE),
        'ô' => ("o", CIRCUMFLEX),
        'õ' => ("o", TILDE),
        'ö' => ("o", DIAERESIS),
        'ø' => ("o", STROKE),
        'ō' => ("o", MACRON),
        'ŏ' => ("o", BREVE),
        'ő' => ("o", DOUBLE_ACUTE),
        'œ' => ("oe", LIGATURE),
        'ŕ' => ("r", ACUTE),
        'ŗ' => ("r", CEDILLA),
        'ř' => ("r", CARON),
        'ß' => ("ss", LIGATURE),
        'ś' => ("s", ACUTE),
        'ŝ' => ("s", CIRCUMFLEX),
        'ş' => ("s", CEDILLA),
        'š' => ("s", CARON),
        'ſ' => ("s", VARIANT),
        'ţ' => ("t", CEDILLA),
        'ť' => ("t", CARON),
        'ŧ' => ("t", STROKE),
        'þ' => ("th", LIGATURE),
        'ù' => ("u", GRAVE),
        'ú' => ("u", ACUTE),
        'û' => ("u", CIRCUMFLEX),
        'ü' => ("u", DIAERESIS),
        'ũ' => ("u", TILDE),
        'ū' => ("u", MACRON),
        'ŭ' => ("u", BREVE),
        'ů' => ("u", RING),
        'ű' => ("u", DOUBLE_ACUTE),
        'ų' => ("u", OGONEK),
        'ŵ' => ("w", CIRCUMFLEX),
        'ý' => ("y", ACUTE),
        'ÿ' => ("y", DIAERESIS),
        'ŷ' => ("y", CIRCUMFLEX),
        'ź' => ("z", ACUTE),
        'ż' => ("z", DOT),
        'ž' => ("z", CARON),
        // the Latin digraphs (`Ǆ`, `ǅ` and `ǆ` lower to `ǆ`): their two letters, as Desktop sorted `Ǆ`
        // between `cop` and `éclair`
        'ǆ' => ("dz", CARON),
        'ǳ' => ("dz", PLAIN),
        'ǉ' => ("lj", PLAIN),
        'ǌ' => ("nj", PLAIN),
        _ => ("", PLAIN),
    }
}

/// Orders two texts as Desktop sorts them ([`sort_key`]).
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    sort_key(a).cmp(&sort_key(b))
}

/// Orders two texts as DAX's `<` and `=` compare them ([`sort_key_without_case`], a ligature
/// weighing as its letters): `Equal` for texts that differ only by case, in any script, and for
/// a ligature and its letters (Power BI Desktop 2.161.732.0, `ß` = `ss`).
pub fn compare_without_case(a: &str, b: &str) -> std::cmp::Ordering {
    key_without_case(a, PLAIN).cmp(&key_without_case(b, PLAIN))
}

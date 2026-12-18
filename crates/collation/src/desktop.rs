//! The order in which Power BI Desktop's engine sorts text values, as a sort key: DAX's `<` and
//! `=` between texts and a stored column's own sort.
//! Role: sort text (desktop-compatible)
//!
//! These keys are those of the default linguistic collation ([`Collation::default`], a model of
//! the default culture), the order BIcraft's PBIX writer also stores in a column's attribute
//! hierarchy: one order for the DAX evaluator and the files (docs/formats/export-data.md, "A
//! stored text column's own sort").
//!
//! Read from Power BI Desktop 2.160.1233.0 (Store, 2026-12-15): the CSV export of a table visual
//! sorted by a text column of 90 synthetic values (docs/formats/export-data.md, "Text order"):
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
//!   compare from the left, a letter without one first (`eé` before `ée`, `resumé` before
//!   `résumé`);
//! - other scripts come after Latin (Greek, Cyrillic, Hebrew, Arabic, Thai), Hangul before the
//!   Han ideographs.
//!
//! DAX's `<` and `=` between texts (Power BI Desktop 2.161.732.0, 2026-12-15 and 2026-12-17: 118,
//! 322 and 164 texts compared pairwise by queries on its engine) follow [`compare_without_case`]:
//! the same order, with texts that differ only by case equal in every script (`Ωmega` = `ωmega`,
//! `жук` = `ЖУК`), a ligature equal to its letters (`ß` = `ss`, `Œuf` = `oeuf`, where a sort
//! still puts the letters first), a letter followed by a combining accent equal to the precomposed
//! letter, U+034F passed over, an accent, `-` or `'` still a difference (`ecole` < `école`,
//! `coop` < `co-op`). The accents' order, several marks on one letter, Greek and Cyrillic: see
//! [`Collation`].
//!
//! A stored column's own sort (`ORDER BY` of the column, a visual sorted by it, its export,
//! `MIN`, `MAX` and `TOPN` of its values) is the same order (2026-12-17, 1,409 texts in a column
//! the engine loaded itself): [`sort_key`] is DAX's key, then the ligature level, then the UTF-16
//! code units. Desktop listed texts equal under `=` (case, a ligature and its letters, a
//! decomposed and a precomposed letter, U+034F) next to each other in an order that changed from
//! one load to the next; the letters before their ligature, then the code units, is BIcraft's
//! order for them (so an upper-case letter before its lower case, as `Ωmega` came before
//! `ωmega`).

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::linguistic::without_expansion;
use crate::{Collation, SortKey};

/// Between the key's levels: below every weight.
const LEVEL: u32 = 0;

fn key(s: &str) -> SortKey {
    Collation::default().sort_key(s)
}

/// The sort key of `s`: comparing two keys orders their texts as a stored column sorts them in
/// Desktop, texts equal under DAX's `=` by the letters before their ligature, then by their
/// UTF-16 code units. Equal keys mean equal texts. The order of [`compare`].
pub fn sort_key(s: &str) -> Vec<u32> {
    let k = key(s);
    let mut out = flat_without_expansions(&k);
    out.push(LEVEL);
    out.extend(k.tertiary.iter().map(|&t| u32::from(t) + 1));
    out.push(LEVEL);
    out.extend(s.encode_utf16().map(u32::from));
    out
}

/// [`sort_key`] without its last two levels: texts that DAX's `=` takes for equal (`apple`,
/// `Apple`; `ß`, `ss`) get equal keys. The order of [`compare_without_case`].
pub fn sort_key_without_case(s: &str) -> Vec<u32> {
    flat_without_expansions(&key(s))
}

/// A [`SortKey`] as one vector that compares as [`SortKey::cmp_without_expansions`]: each level's
/// weights (all above [`LEVEL`]), then [`LEVEL`].
fn flat_without_expansions(k: &SortKey) -> Vec<u32> {
    let mut out = Vec::with_capacity(
        (k.primary.len() * 2)
            .saturating_add(k.secondary.len())
            .saturating_add(k.tertiary.len())
            .saturating_add(k.special.len() * 2)
            .saturating_add(4),
    );
    for &p in &k.primary {
        // the group (above 0) then the value: two weights per element
        out.push(u32::try_from(p >> 32).unwrap_or(u32::MAX));
        out.push(u32::try_from(p & 0xFFFF_FFFF).unwrap_or(u32::MAX));
    }
    out.push(LEVEL);
    out.extend(k.secondary.iter().map(|&s| u32::from(s) + 1));
    out.push(LEVEL);
    out.extend(k.tertiary.iter().map(|&t| u32::from(without_expansion(t)) + 1));
    out.push(LEVEL);
    if k.primary.is_empty() {
        // texts made only of word-sort characters: shorter first
        out.push(
            u32::try_from(k.special.len())
                .unwrap_or(u32::MAX)
                .saturating_add(1),
        );
    }
    for &(position, w) in &k.special {
        out.push(position.saturating_add(1));
        out.push(u32::from(w) + 1);
    }
    out
}

/// The weight of an ASCII character that is neither `-`, `'` nor a control character other than
/// a blank, its case ignored: two texts of such characters ([`is_plain_ascii`]) compare as the
/// sequences of their characters' weights, as [`compare_without_case`] compares them.
pub fn ascii_weight(c: u8) -> u32 {
    static WEIGHTS: OnceLock<Vec<u32>> = OnceLock::new();
    let weights = WEIGHTS.get_or_init(|| {
        (0u8..128)
            .map(|c| {
                let k = key(char::from(c).encode_utf8(&mut [0; 4]));
                match k.primary.first() {
                    // groups and values of ASCII characters are small: one weight keeps their
                    // order
                    Some(&p) => u32::try_from(((p >> 32) << 16) | (p & 0xFFFF)).unwrap_or(u32::MAX),
                    None => 0,
                }
            })
            .collect()
    });
    weights.get(usize::from(c)).copied().unwrap_or(u32::MAX)
}

/// True when every character of `s` has an [`ascii_weight`] that decides alone: ASCII, without
/// `-`, `'` or a control character other than a blank (those are passed over).
pub fn is_plain_ascii(s: &str) -> bool {
    s.bytes().all(|b| {
        b.is_ascii() && b != b'-' && b != b'\'' && (!b.is_ascii_control() || matches!(b, b'\t'..=b'\r'))
    })
}

/// Orders two texts as a stored column sorts them in Desktop ([`sort_key`]): the order of
/// [`Collation::default`]'s `compare`.
pub fn compare(a: &str, b: &str) -> Ordering {
    let (ka, kb) = (key(a), key(b));
    ka.cmp(&kb).then_with(|| a.encode_utf16().cmp(b.encode_utf16()))
}

/// Orders two texts as DAX's `<` and `=` compare them ([`sort_key_without_case`]): `Equal` for
/// texts that differ only by case, in any script, and for a ligature and its letters (Power BI
/// Desktop 2.161.732.0, `ß` = `ss`).
pub fn compare_without_case(a: &str, b: &str) -> Ordering {
    key(a).cmp_without_expansions(&key(b))
}

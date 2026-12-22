//! The order in which Power BI Desktop's engine sorts text values, as a sort key: DAX's `<` and
//! `=` between texts and a stored column's own sort.
//! Role: sort text (desktop-compatible)
//!
//! [`TextOrder`] is that order in a model's language: its keys are those of the language's
//! linguistic collation ([`Collation::for_culture`]), the order BIcraft's PBIX writer also stores
//! in a column's attribute hierarchy: one order for the DAX evaluator, the lists and the files
//! (docs/formats/export-data.md, "A stored text column's own sort"). `=` is the same in every
//! language ([`equal`]).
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
//! 322 and 164 texts compared pairwise by queries on its engine) follow
//! [`TextOrder::compare_without_case`]:
//! the same order, with texts that differ only by case equal in every script (`Ωmega` = `ωmega`,
//! `жук` = `ЖУК`), a ligature equal to its letters (`ß` = `ss`, `Œuf` = `oeuf`, where a sort
//! still puts the letters first), a letter followed by a combining accent equal to the precomposed
//! letter, U+034F passed over, an accent, `-` or `'` still a difference (`ecole` < `école`,
//! `coop` < `co-op`). The accents' order, several marks on one letter, Greek and Cyrillic: see
//! [`Collation`].
//!
//! A stored column's own sort (`ORDER BY` of the column, a visual sorted by it, its export,
//! `MIN`, `MAX` and `TOPN` of its values) is the same order (2026-12-17, 1,409 texts in a column
//! the engine loaded itself): [`TextOrder::sort_key`] is DAX's key, then the ligature level, then the UTF-16
//! code units. Desktop listed texts equal under `=` (case, a ligature and its letters, a
//! decomposed and a precomposed letter, U+034F) next to each other in an order that changed from
//! one load to the next; the letters before their ligature, then the code units, is BIcraft's
//! order for them (so an upper-case letter before its lower case, as `Ωmega` came before
//! `ωmega`).

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::linguistic::without_expansion;
use crate::{Collation, SortKey, Tailoring};

/// Between the key's levels: below every weight.
const LEVEL: u32 = 0;

fn key(s: &str) -> SortKey {
    Collation::default().sort_key(s)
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
/// sequences of their characters' weights, as [`TextOrder::compare_without_case`] compares them in
/// a language that moves none of them.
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

/// The order of texts in a model's language: every order this module gives is asked of it, so that
/// no caller orders texts without saying in which language. DAX's `=` does not depend on it ([`equal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextOrder {
    collation: Collation,
    /// Plain ASCII texts compare by their characters' [`ascii_weight`]s in this language.
    ascii: bool,
    /// The model names a language other than en-US.
    named: bool,
}

impl Default for TextOrder {
    /// The order of a model without a language, en-US's.
    fn default() -> Self {
        TextOrder {
            collation: Collation::Linguistic {
                french_accents: false,
                tailoring: Tailoring::None,
            },
            ascii: true,
            named: false,
        }
    }
}

impl TextOrder {
    /// The order of a model whose `Model.Culture` is `culture`, the one the PBIX writer stores
    /// ([`Collation::for_culture`]).
    pub fn for_culture(culture: Option<&str>) -> TextOrder {
        let culture = culture.map_or("", str::trim);
        if culture.is_empty() || culture.eq_ignore_ascii_case("en-US") {
            return TextOrder::default();
        }
        TextOrder {
            collation: Collation::for_culture(culture),
            ascii: !Tailoring::for_culture(culture).moves_ascii(),
            named: true,
        }
    }

    /// The model names no language, or en-US.
    pub fn is_default(self) -> bool {
        !self.named
    }

    /// True when two texts have the same place in this order exactly when they are [`equal`]:
    /// no letter of the language is one of its own.
    pub fn ties_are_equal(self) -> bool {
        matches!(
            self.collation,
            Collation::Linguistic {
                tailoring: Tailoring::None,
                ..
            }
        )
    }

    /// The sort key of `s`: comparing two keys orders their texts as a stored column sorts them in
    /// Desktop, texts with one place under [`TextOrder::compare_without_case`] by the letters
    /// before their ligature, then by their UTF-16 code units. Equal keys mean equal texts. The
    /// order of [`TextOrder::compare`].
    pub fn sort_key(self, s: &str) -> Vec<u32> {
        let k = self.collation.sort_key(s);
        let mut out = flat_without_expansions(&k);
        out.push(LEVEL);
        out.extend(k.tertiary.iter().map(|&t| u32::from(t) + 1));
        out.push(LEVEL);
        out.extend(s.encode_utf16().map(u32::from));
        out
    }

    /// [`TextOrder::sort_key`] without its last two levels: the order of
    /// [`TextOrder::compare_without_case`].
    pub fn sort_key_without_case(self, s: &str) -> Vec<u32> {
        flat_without_expansions(&self.collation.sort_key(s))
    }

    /// Orders two texts as a stored column sorts them in Desktop ([`TextOrder::sort_key`]).
    pub fn compare(self, a: &str, b: &str) -> Ordering {
        if let Some(o) = self.compare_ascii(a, b) {
            return o.then_with(|| a.cmp(b));
        }
        self.collation.compare(a, b)
    }

    /// Orders two texts as DAX's `<` does ([`TextOrder::sort_key_without_case`]): case ignored in
    /// any script, a ligature as its letters.
    pub fn compare_without_case(self, a: &str, b: &str) -> Ordering {
        self.compare_ascii(a, b).unwrap_or_else(|| {
            let key = |s| self.collation.sort_key(s);
            key(a).cmp_without_expansions(&key(b))
        })
    }

    /// [`TextOrder::compare_without_case`] of two plain ASCII texts ([`is_plain_ascii`]) without
    /// building their keys: they have no accent and nothing passed over, so their characters'
    /// weights decide alone. `None`: other texts, or a language that moves such letters.
    fn compare_ascii(self, a: &str, b: &str) -> Option<Ordering> {
        if !(self.ascii && is_plain_ascii(a) && is_plain_ascii(b)) {
            return None;
        }
        // equal bytes have equal weights: skip the common prefix first
        let (x, y) = (a.as_bytes(), b.as_bytes());
        let p = x.iter().zip(y).take_while(|(c, d)| c == d).count();
        let (x, y) = (x.get(p..).unwrap_or_default(), y.get(p..).unwrap_or_default());
        let w = |c: &u8| ascii_weight(*c);
        Some(x.iter().map(w).cmp(y.iter().map(w)))
    }

    /// The key of `s` in a list of values (the Data view, a slicer, a legend, a matrix's
    /// columns), texts of equal keys then going by code point: a stored column's order. A model
    /// in en-US, or without a language, keeps the order BIcraft lists texts in there: by
    /// lower-case letters, in code point order (G253).
    pub fn listed_key(self, s: &str) -> ListedKey {
        if self.named {
            ListedKey::Language(self.sort_key(s))
        } else {
            ListedKey::Lower(s.to_lowercase())
        }
    }

    /// Orders two texts of a list by their [`TextOrder::listed_key`]s.
    pub fn compare_listed(self, a: &str, b: &str) -> Ordering {
        if self.named {
            self.compare(a, b)
        } else {
            a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
        }
    }
}

/// See [`TextOrder::listed_key`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ListedKey {
    /// The text in lower case.
    Lower(String),
    /// A stored column's sort key.
    Language(Vec<u32>),
}

/// The key of `s` under DAX's `=` between texts, in a model of any language: texts it takes for
/// equal (`apple`, `Apple`; `ß`, `ss`) get equal keys.
pub fn equality_key(s: &str) -> Vec<u32> {
    flat_without_expansions(&key(s))
}

/// DAX's `=` between texts, in a model of any language (Power BI Desktop 2.161.732.0, observed
/// on en-US models; G243): equal but for case, in any script, a ligature equal to its letters.
pub fn equal(a: &str, b: &str) -> bool {
    a == b || TextOrder::default().compare_without_case(a, b).is_eq()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order of two texts compared at once, by their keys and by the collation the PBIX
    /// writer stores, in every language: plain ASCII texts, which take a path of their own, too.
    #[test]
    fn a_language_orders_texts_as_the_writer_stores_them() {
        let words = [
            "", "a", "A", "aa", "AA", "ab", "az", "b", "c", "ch", "cs", "cz", "d", "dz", "dzs", "e", "h",
            "H", "i", "I", "ı", "İ", "j", "l", "lj", "n", "nj", "nz", "o", "s", "sz", "t", "v", "w", "W",
            "x", "y", "z", "Z", "zs", "å", "ä", "é", "ñ", "ö", "š", "ü", "þ", "cote", "côte", "coté", "w-x",
            "wx", "10", "9",
        ];
        let cultures = [
            "en-US", "fr-FR", "es-ES", "sv-SE", "da-DK", "nb-NO", "pl-PL", "cs-CZ", "sk-SK", "tr-TR",
            "ro-RO", "hu-HU", "lt-LT", "lv-LV", "et-EE", "hr-HR", "sl-SI", "is-IS", "de-DE",
        ];
        for culture in cultures {
            let order = TextOrder::for_culture(Some(culture));
            let stored = Collation::for_culture(culture);
            for a in words {
                for b in words {
                    let want = stored.compare(a, b);
                    assert_eq!(order.compare(a, b), want, "{culture}: {a} {b}");
                    assert_eq!(
                        order.sort_key(a).cmp(&order.sort_key(b)),
                        want,
                        "{culture}: {a} {b}"
                    );
                    let key = |s| order.sort_key_without_case(s);
                    let without_case = order.compare_without_case(a, b);
                    assert_eq!(without_case, key(a).cmp(&key(b)), "{culture}: {a} {b}");
                    if order.ties_are_equal() {
                        assert_eq!(without_case.is_eq(), equal(a, b), "{culture}: {a} {b}");
                    }
                }
            }
        }
    }
}

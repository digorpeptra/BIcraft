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

use crate::{Collation, SortKey, Tailoring};

fn key(s: &str) -> SortKey {
    Collation::default().sort_key(s)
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

/// Appends `s` so that the bytes of two texts order as their UTF-16 code units: UTF-8, whose order is
/// the characters', but for U+E000 to U+FFFF, which come after the characters written in two units.
fn push_code_units(s: &str, out: &mut Vec<u8>) {
    let mut from = 0;
    for (at, c) in s.char_indices() {
        if ('\u{E000}'..='\u{FFFF}').contains(&c) {
            out.extend_from_slice(s.as_bytes().get(from..at).unwrap_or_default());
            out.push(u8::MAX);
            from = at;
        }
    }
    out.extend_from_slice(s.as_bytes().get(from..).unwrap_or_default());
}

/// Bytes of the first start of a text [`TextOrder::compare_start`] looks at, and of the last.
const START: usize = 3;
const START_MOST: usize = 48;

/// The order of texts in a model's language: every order this module gives is asked of it, so that
/// no caller orders texts without saying in which language. DAX's `=` does not depend on it ([`equal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextOrder {
    collation: Collation,
    /// Plain ASCII texts compare by their characters' [`ascii_weight`]s in this language.
    ascii: bool,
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
        }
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

    /// The sort key of `s`, as bytes: comparing two keys orders their texts as a stored column sorts them in
    /// Desktop, texts with one place under [`TextOrder::compare_without_case`] by the letters
    /// before their ligature, then by their UTF-16 code units. Equal keys mean equal texts. The
    /// order of [`TextOrder::compare`].
    pub fn sort_key(self, s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        self.sort_key_into(s, &mut out);
        out
    }

    /// Appends the [`TextOrder::sort_key`] of `s` to `out`: the keys of many texts are made in one buffer.
    pub fn sort_key_into(self, s: &str, out: &mut Vec<u8>) {
        self.collation.sort_bytes(s, out);
        push_code_units(s, out);
    }

    /// [`TextOrder::sort_key`] without its last two levels: the order of
    /// [`TextOrder::compare_without_case`].
    pub fn sort_key_without_case(self, s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        self.collation.sort_bytes_without_expansions(s, &mut out);
        out
    }

    /// How `s` compares with a text whose [`TextOrder::sort_key_without_case`] is `key`, when its first characters tell;
    /// `None`: they do not. `room`: a buffer used again.
    ///
    /// The letters' own weights come first in a key, each after those of the letters before it. Those of a start of `s`
    /// are the start of those of `s` when no letters are taken together across the cut, as a language may take `c` and
    /// `h`: it is made before a space or a digit, which no language joins to what comes before.
    pub fn compare_start(self, s: &str, key: &[u8], room: &mut Vec<u8>) -> Option<Ordering> {
        if !matches!(self.collation, Collation::Linguistic { .. }) {
            return None;
        }
        let mut from = START;
        while from < s.len().min(START_MOST) {
            let next = s
                .as_bytes()
                .iter()
                .skip(from)
                .position(|c| matches!(c, b' ' | b'0'..=b'9'));
            let cut = from + next?;
            room.clear();
            self.collation.sort_bytes_without_expansions(s.get(..cut)?, room);
            // (no weight is written as a zero, which ends them)
            let own = room.split(|b| *b == 0).next().unwrap_or(&[]);
            let differ = own.iter().zip(key).find(|(a, b)| a != b);
            if let Some((a, b)) = differ {
                return Some(a.cmp(b));
            }
            from = (cut + 1).saturating_mul(2);
        }
        None
    }

    /// Orders two texts as a stored column sorts them in Desktop ([`TextOrder::sort_key`]).
    pub fn compare(self, a: &str, b: &str) -> Ordering {
        // (the rows of a grouping hold one text again and again)
        if a == b {
            return Ordering::Equal;
        }
        if let Some(o) = self.compare_ascii(a, b) {
            return o.then_with(|| a.cmp(b));
        }
        self.collation.compare(a, b)
    }

    /// Orders two texts as DAX's `<` does ([`TextOrder::sort_key_without_case`]): case ignored in
    /// any script, a ligature as its letters.
    pub fn compare_without_case(self, a: &str, b: &str) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        if let Some(o) = self.compare_ascii(a, b) {
            return o;
        }
        self.collation.by_letters(a, b).then_with(|| {
            let key = |s| self.collation.sort_key(s);
            key(a).cmp_without_expansions(&key(b))
        })
    }

    /// [`TextOrder::compare_without_case`] of two plain ASCII texts ([`is_plain_ascii`]) without
    /// building their keys: they have no accent and nothing passed over, so their characters'
    /// weights decide alone. `None`: other texts, or a language that moves such letters.
    pub fn compare_ascii(self, a: &str, b: &str) -> Option<Ordering> {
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
}

/// A text millions of others are compared with ([`TextOrder::compare_without_case`]): what its characters weigh is told
/// once.
#[derive(Debug, Clone)]
pub struct Bound {
    order: TextOrder,
    text: String,
    /// `None`: it is no ASCII text of characters that decide, or the language moves such letters.
    weights: Option<Weights>,
}

/// See [`Bound`].
#[derive(Debug, Clone)]
struct Weights {
    /// Those of its characters, the ones passed over left out.
    own: Vec<u32>,
    /// None is passed over.
    plain: bool,
    /// More than the weight of each ASCII character, [`PASSED`] for one that is passed over, 0 for the others.
    all: Box<[u32; 256]>,
}

/// Stands for the weight of `-` and `'`, which only tell apart texts of the same letters.
const PASSED: u32 = 1;

impl Bound {
    pub fn new(order: TextOrder, text: &str) -> Bound {
        let mut all = Box::new([0u32; 256]);
        for (c, w) in (0u8..=u8::MAX).zip(all.iter_mut()) {
            if matches!(c, b'-' | b'\'') {
                *w = PASSED;
            } else if c.is_ascii() && is_plain_ascii(char::from(c).encode_utf8(&mut [0; 4])) {
                *w = ascii_weight(c).saturating_add(PASSED).saturating_add(1);
            }
        }
        let of: Vec<u32> = text
            .bytes()
            .map(|c| all.get(usize::from(c)).copied().unwrap_or(0))
            .collect();
        let tells = order.ascii && of.iter().all(|w| *w != 0) && of.iter().any(|w| *w != PASSED);
        let weights = tells.then(|| Weights {
            plain: !of.contains(&PASSED),
            own: of.into_iter().filter(|w| *w != PASSED).collect(),
            all,
        });
        Bound {
            order,
            text: text.to_string(),
            weights,
        }
    }

    /// The place of `text` beside this one.
    pub fn place_of(&self, text: &str) -> Ordering {
        self.weights
            .as_ref()
            .and_then(|w| w.place_of(text.as_bytes()))
            .or_else(|| self.after_the_same_start(text))
            .unwrap_or_else(|| self.order.compare_without_case(text, &self.text))
    }

    /// [`Bound::place_of`] by what comes after the start that both texts have, whatever its letters: long names that differ by
    /// their number. `None`: it does not tell.
    ///
    /// The start is cut before a space or a digit, which no language joins to what comes before
    /// ([`TextOrder::compare_start`]). What is the same weighs the same at every level of the order; the plain ASCII after it weighs
    /// at the first one alone.
    fn after_the_same_start(&self, text: &str) -> Option<Ordering> {
        if !self.order.ascii || !matches!(self.order.collation, Collation::Linguistic { .. }) {
            return None;
        }
        let (x, y) = (text.as_bytes(), self.text.as_bytes());
        let eights = x.as_chunks::<8>().0.iter().zip(y.as_chunks::<8>().0);
        let same = eights.take_while(|(a, b)| a == b).count().saturating_mul(8);
        let rest = x.iter().skip(same).zip(y.iter().skip(same));
        let same = same + rest.take_while(|(a, b)| a == b).count();
        // (where a text ends there is nothing to join)
        let parts = |t: &[u8], at: usize| t.get(at).is_none_or(|c| matches!(c, b' ' | b'0'..=b'9'));
        let cut = (0..=same).rev().find(|at| parts(x, *at) && parts(y, *at))?;
        let (a, b) = (text.get(cut..)?, self.text.get(cut..)?);
        self.order.compare_ascii(a, b)
    }
}

impl Weights {
    /// The place of the text `text`, as soon as a letter tells it: the letters come before all else in the order, each after
    /// those before it. `None`: they do not tell.
    #[inline]
    fn place_of(&self, text: &[u8]) -> Option<Ordering> {
        let (mut own, mut plain, mut some) = (self.own.iter(), self.plain, false);
        for (i, c) in text.iter().enumerate() {
            let w = match self.all.get(usize::from(*c)).copied().unwrap_or(0) {
                0 => return None,
                PASSED => {
                    plain = false;
                    continue;
                }
                w => w,
            };
            some = true;
            // (a text is after its beginning)
            let told = own.next().map_or(Ordering::Greater, |o| w.cmp(o));
            if told.is_ne() {
                // (no language here makes another letter of one and the mark after it: left to the keys all the same)
                let alone = text.get(i.saturating_add(1)).is_none_or(u8::is_ascii);
                return alone.then_some(told);
            }
        }
        match own.next() {
            Some(_) if some || plain => Some(Ordering::Less),
            None if plain => Some(Ordering::Equal),
            _ => None,
        }
    }
}

/// The key of `s` under DAX's `=` between texts, in a model of any language: texts it takes for
/// equal (`apple`, `Apple`; `ß`, `ss`) get equal keys.
pub fn equality_key(s: &str) -> Vec<u8> {
    TextOrder::default().sort_key_without_case(s)
}

/// DAX's `=` between texts, in a model of any language (Power BI Desktop 2.161.732.0, observed
/// on en-US models; G243): equal but for case, in any script, a ligature equal to its letters.
pub fn equal(a: &str, b: &str) -> bool {
    a == b || TextOrder::default().compare_without_case(a, b).is_eq()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text compared with a bound is where the comparison of the two puts it, in every language.
    #[test]
    fn a_bound_places_texts_as_their_comparison() {
        let texts = [
            "",
            "a",
            "A",
            "ab",
            "aB1",
            "abc",
            "a b",
            "a-b",
            "a'b",
            "-ab",
            "ab-",
            "a--b",
            "-",
            "'",
            "--",
            "b-",
            "b-c",
            "a-c",
            "ac",
            "a\u{30a}",
            "ab\u{301}",
            "b\u{301}",
            "a-\u{301}",
            "a\u{1}b",
            "a-é",
            "b",
            "SIN12",
            "sin12",
            "SIN 12",
            "z",
            "Z9",
            "0",
            "10",
            "9",
            "+",
            "_",
            "~",
            "\t",
            "\u{1}a",
            "é",
            "e",
            "eé",
            "aa",
            "å",
            "æ",
            "ae",
            "ß",
            "ss",
            "ch",
            "cz",
            "i",
            "I",
            "ı",
            "жук",
            "é 1",
            "é 2",
            "é 10",
            "É 1",
            "é 1a",
            "é 1é",
            "éb 1",
            "é",
            "é ",
            "e 1",
            "é-1",
            "é 1-2",
            "é 12-",
            "n° 007/1",
            "n° 007/2",
            "n° 007",
            "c 1",
            "c h",
            "ch 1",
            "ch 2",
            "ß 1",
            "ß 2",
            "ss 1",
            "e\u{301}1",
            "e\u{301}2",
            "é12",
            "é1",
            "x 1",
            "x 1\u{301}",
            "x 1\u{301}2",
            "n\u{303}",
            "nz",
            "o",
            "s\u{30c}",
            "sz",
            "t",
            "o\u{308}",
            "a\u{328}",
        ];
        for culture in [
            None,
            Some("nb-NO"),
            Some("es-ES"),
            Some("pl-PL"),
            Some("lv-LV"),
            Some("ro-RO"),
            Some("is-IS"),
            Some("fr-FR"),
            Some("da-DK"),
            Some("tr-TR"),
            Some("cs-CZ"),
        ] {
            let order = TextOrder::for_culture(culture);
            for b in texts {
                let bound = Bound::new(order, b);
                for t in texts {
                    let want = order.compare_without_case(t, b);
                    assert_eq!(bound.place_of(t), want, "{culture:?}: {t:?} beside {b:?}");
                }
            }
        }
    }

    /// The order of two texts compared at once, by their keys and by the collation the PBIX
    /// writer stores, in every language: plain ASCII texts, which take a path of their own, too.
    #[test]
    fn a_language_orders_texts_as_the_writer_stores_them() {
        let words = [
            "",
            "a",
            "A",
            "aa",
            "AA",
            "ab",
            "az",
            "b",
            "c",
            "ch",
            "cs",
            "cz",
            "d",
            "dz",
            "dzs",
            "e",
            "h",
            "H",
            "i",
            "I",
            "ı",
            "İ",
            "j",
            "l",
            "lj",
            "n",
            "nj",
            "nz",
            "o",
            "s",
            "sz",
            "t",
            "v",
            "w",
            "W",
            "x",
            "y",
            "z",
            "Z",
            "zs",
            "å",
            "ä",
            "é",
            "ñ",
            "ö",
            "š",
            "ü",
            "þ",
            "cote",
            "côte",
            "coté",
            "w-x",
            "wx",
            "10",
            "9",
            "\u{1}",
            "\u{2}",
            "a\u{1}",
            "\u{E000}",
            "\u{FFFD}",
            "𠀀",
            "😀",
            "\u{FFFE}",
            "\u{E0001}",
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

    /// What the first characters of a text tell of its place beside a key is what the whole text does, in languages
    /// that take letters together, pass some over or give others a place of their own.
    #[test]
    fn the_start_of_a_text_tells_its_place_or_nothing() {
        let pieces = [
            "a", "aa", "A", "c", "ch", "cs", "d", "dz", "dzs", "e", "é", "e\u{301}", "h", "i", "ı", "l",
            "lj", "n", "ß", "s", "sz", "ü", "z", "å", "ö", "-", "'", " ", " ", " ", "0", "1", "42",
            "\u{301}", "\u{ad}", "œ", "Ω",
        ];
        let mut x = 7u64;
        let mut next = |n: usize| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize % n
        };
        let mut told = 0;
        for culture in [
            "en-US", "fr-FR", "es-ES", "sv-SE", "da-DK", "cs-CZ", "hu-HU", "hr-HR", "tr-TR", "de-DE",
        ] {
            let order = TextOrder::for_culture(Some(culture));
            let mut room = Vec::new();
            for _ in 0..3_000 {
                let mut text = |same: &str| -> String {
                    let more: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
                    same.to_string() + &more
                };
                let start = text("");
                let (a, b) = (text(&start), text(&start));
                let key = order.sort_key_without_case(&b);
                if let Some(o) = order.compare_start(&a, &key, &mut room) {
                    told += 1;
                    assert_eq!(o, order.compare_without_case(&a, &b), "{culture}: {a:?} {b:?}");
                }
            }
        }
        assert!(told > 2_000, "{told}");
    }
}

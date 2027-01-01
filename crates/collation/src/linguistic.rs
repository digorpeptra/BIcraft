//! String collation used to order attribute-hierarchy members and to match relationship keys.
//! Role: sort text (desktop-compatible)
//!
//! A model without an explicit `Model.Collation` sorts strings with the linguistic sort of its
//! culture: case-insensitive, accent-, kana- and width-sensitive, with "word sort" (hyphens and
//! apostrophes only break ties) and, for French cultures, backward accent ordering.
//! [`Collation::Linguistic`] is our own reading of that order, built from black-box observations
//! of the engine: Power BI Desktop 2.158's order of ~580 probe strings per culture (punctuation,
//! symbols, digits, scripts, width and kana, Latin-1 and Latin Extended-A letters;
//! `docs/formats/vertipaq-system-tables.md` §5) and Power BI Desktop 2.161.732.0's own sort of a
//! column of 1,409 texts once it had loaded it (combining marks, several on one letter, marks
//! after no letter, Latin Extended-B and Additional letters, Greek and Cyrillic;
//! `docs/formats/export-data.md`, "A stored text column's own sort"). Elsewhere it is approximate
//! (code point order within a script). The DAX evaluator's text order ([`crate::desktop`]) is the
//! default collation's, so the order BIcraft's writer stores and the one its DAX sorts by are one.
//! Cultures whose alphabet orders some letters on their own ([`Tailoring`]: Spanish ñ, Swedish å
//! ä ö after z, Czech ch after h, Turkish dotless ı, …) follow the engine's order for those
//! letters (`docs/formats/locales.md`, *Collation*).
//! [`Collation::Ordinal`] compares UTF-16 code units.

use std::cmp::Ordering;

/// How strings are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collation {
    /// UTF-16 code-unit order, case-sensitive; two strings are equal only when identical.
    Ordinal,
    /// Windows-like linguistic order (the default collation of a model).
    Linguistic {
        /// Compare accents from the end of the string (French cultures).
        french_accents: bool,
        /// Letters the culture's alphabet orders on their own.
        tailoring: Tailoring,
    },
}

impl Default for Collation {
    fn default() -> Self {
        Collation::Linguistic {
            french_accents: false,
            tailoring: Tailoring::None,
        }
    }
}

pub use crate::tailoring::Tailoring;

impl Collation {
    /// The default collation of a model whose `Model.Culture` is `culture` (e.g. `fr-FR`).
    pub fn for_culture(culture: &str) -> Collation {
        let lang = culture.split(['-', '_']).next().unwrap_or("");
        Collation::Linguistic {
            french_accents: lang.eq_ignore_ascii_case("fr"),
            tailoring: Tailoring::for_culture(culture),
        }
    }

    /// Total order of two strings. Strings that are equal under [`Collation::equivalent`] are
    /// ordered by their UTF-16 code units, so the order is deterministic.
    pub fn compare(&self, a: &str, b: &str) -> Ordering {
        match self {
            Collation::Ordinal => a.encode_utf16().cmp(b.encode_utf16()),
            Collation::Linguistic { .. } => self.by_letters(a, b).then_with(|| {
                self.sort_key(a)
                    .cmp(&self.sort_key(b))
                    .then_with(|| a.encode_utf16().cmp(b.encode_utf16()))
            }),
        }
    }

    /// The order the letters of two texts decide without a key made of either; `Equal`: the keys do.
    pub(crate) fn by_letters(&self, a: &str, b: &str) -> Ordering {
        match self {
            Collation::Linguistic { tailoring, .. } if tailoring.keeps(a) && tailoring.keeps(b) => {
                letters_order(a, b)
            }
            _ => Ordering::Equal,
        }
    }

    /// True when the engine treats `a` and `b` as the same value (same dictionary entry, same
    /// relationship key): for the linguistic collation, equal weights at every level and the
    /// same UTF-16 length (so `"A"` = `"a"`, but `"é"` ≠ `"e\u{301}"` and `"ß"` ≠ `"ss"`).
    pub fn equivalent(&self, a: &str, b: &str) -> bool {
        match self {
            Collation::Ordinal => a == b,
            Collation::Linguistic { .. } => {
                a.encode_utf16().count() == b.encode_utf16().count() && self.sort_key(a) == self.sort_key(b)
            }
        }
    }

    /// A key such that `equivalence_key(a) == equivalence_key(b)` exactly when
    /// [`Collation::equivalent`] holds; usable in hash maps.
    pub fn equivalence_key(&self, s: &str) -> EquivalenceKey {
        match self {
            Collation::Ordinal => EquivalenceKey::Ordinal(s.encode_utf16().collect()),
            Collation::Linguistic { .. } => {
                EquivalenceKey::Linguistic(self.sort_key(s), s.encode_utf16().count())
            }
        }
    }

    /// The multi-level sort key of `s` (linguistic collation; for [`Collation::Ordinal`] the
    /// key holds the code units as primary weights).
    pub fn sort_key(&self, s: &str) -> SortKey {
        match self {
            Collation::Ordinal => SortKey {
                primary: s.encode_utf16().map(u64::from).collect(),
                ..SortKey::default()
            },
            Collation::Linguistic {
                french_accents,
                tailoring,
            } => linguistic_key(s, *french_accents, *tailoring),
        }
    }

    /// Appends to `out` the bytes that order as [`Collation::sort_key`] does: comparing the bytes
    /// of two texts, then their UTF-16 code units, is [`Collation::compare`], and equal bytes mean
    /// equal keys. For sorting many texts: each one's key is made once.
    pub fn sort_bytes(&self, s: &str, out: &mut Vec<u8>) {
        match self {
            Collation::Ordinal => {
                for u in s.encode_utf16() {
                    out.extend_from_slice(&u.to_be_bytes());
                }
            }
            Collation::Linguistic { .. } => self.linguistic_bytes(s, true, out),
        }
    }

    /// The first `most` bytes of [`Collation::sort_bytes`], or all of them when they are fewer: of a
    /// plain text, without making the rest.
    pub fn sort_bytes_start(&self, s: &str, most: usize, out: &mut Vec<u8>) {
        let start = out.len();
        let made = match self {
            // (the letters' own weights come first, each after those before it)
            Collation::Linguistic { tailoring, .. } if s.len() > most / 2 && !tailoring.moves_ascii() => {
                s.is_ascii() && latin_start(s, most, out)
            }
            _ => false,
        };
        if !made {
            self.sort_bytes(s, out);
        }
        out.truncate(start.saturating_add(most));
    }

    /// [`Collation::sort_bytes`] in the order of [`SortKey::cmp_without_expansions`].
    pub(crate) fn sort_bytes_without_expansions(&self, s: &str, out: &mut Vec<u8>) {
        match self {
            Collation::Ordinal => self.sort_bytes(s, out),
            Collation::Linguistic { .. } => self.linguistic_bytes(s, false, out),
        }
    }

    /// The bytes of the key of `s`, its last level (ligatures) only with `expansions`.
    fn linguistic_bytes(&self, s: &str, expansions: bool, out: &mut Vec<u8>) {
        let plain = match self {
            Collation::Linguistic {
                french_accents,
                tailoring,
            } if tailoring.keeps(s) => plain_bytes(s, *french_accents, expansions, out),
            _ => false,
        };
        if !plain {
            self.sort_key(s).bytes(expansions, out);
        }
    }
}

/// Ends a level of the bytes of a key: below every weight, which are written plus one.
const LEVEL_END: u8 = 0;

/// Appends `v` so that the bytes of two numbers order as the numbers, none being a prefix of the
/// other's.
fn push_ordered(v: u32, out: &mut Vec<u8>) {
    if v < 0xE0 {
        out.push(v as u8);
        return;
    }
    if v < 0x1000 {
        out.extend_from_slice(&[0xE0 + (v >> 8) as u8, v as u8]);
        return;
    }
    let bytes = v.to_be_bytes();
    let zeros = (v.leading_zeros() / 8) as usize;
    out.push(0xF0 + (bytes.len() - zeros) as u8);
    out.extend_from_slice(bytes.get(zeros..).unwrap_or_default());
}

/// Appends a primary weight: its group, then its value.
fn push_primary(p: u64, out: &mut Vec<u8>) {
    push_ordered(((p >> 32) as u32).saturating_add(1), out);
    push_ordered(p as u32, out);
}

/// Appends a level of one weight per element, without the zeros at its end: two keys compared there
/// have the same elements, so what is left out is the lowest weight on both sides.
fn push_marks(weights: impl DoubleEndedIterator<Item = u32> + ExactSizeIterator + Clone, out: &mut Vec<u8>) {
    let marked = weights.clone().rposition(|w| w > 0).map_or(0, |i| i + 1);
    for w in weights.take(marked) {
        push_ordered(w + 1, out);
    }
    out.push(LEVEL_END);
}

/// Appends the word-sort characters of a key ([`SortKey::special`]).
fn push_special(no_primary: bool, special: &[(u32, u8)], out: &mut Vec<u8>) {
    if no_primary {
        // texts made only of word-sort characters: shorter first
        push_ordered(index_u32(special.len()).saturating_add(1), out);
    }
    for &(position, w) in special {
        push_ordered(position.saturating_add(1), out);
        push_ordered(u32::from(w) + 1, out);
    }
    out.push(LEVEL_END);
}

/// What a character weighs without tailoring, its primary weights as bytes.
#[derive(Clone, Copy)]
enum Common {
    Ignorable,
    WordSort(u8),
    /// The bytes of its primary weights and how many; how many elements it has, and the accent and
    /// the variant of each.
    Letter([u8; 16], u8, u8, [(u16, u8); 3]),
    /// A combining mark, which weighs with the letter before it.
    Mark,
}

fn common(c: char) -> Common {
    match weights_of(c) {
        Weights::Ignorable => Common::Ignorable,
        Weights::WordSort(w) => Common::WordSort(w),
        Weights::Diacritic(_) => Common::Mark,
        Weights::Elements(elements) => {
            let mut bytes = Vec::with_capacity(16);
            let (mut held, mut marks, mut n) = ([0; 16], [(0, 0); 3], 0u8);
            for (e, mark) in elements.iter().flatten().zip(&mut marks) {
                push_primary(e.primary, &mut bytes);
                *mark = (e.secondary, e.tertiary);
                n += 1;
            }
            for (h, b) in held.iter_mut().zip(&bytes) {
                *h = *b;
            }
            match u8::try_from(bytes.len()) {
                Ok(len) if usize::from(len) <= held.len() => Common::Letter(held, len, n, marks),
                _ => Common::Mark,
            }
        }
    }
}

/// The characters whose weights are kept: Latin with its accents, Greek and Cyrillic, then the
/// punctuation and signs texts of any language are written with (dashes, quotation marks, `…`, `€`).
const LETTERS_END: u32 = 0x530;
const SIGNS: std::ops::Range<u32> = 0x2000..0x2150;

/// What each kept character weighs, those before [`LETTERS_END`] then [`SIGNS`].
fn kept_weights() -> &'static [Common] {
    static KEPT: std::sync::OnceLock<Vec<Common>> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| {
        let codes = (0..LETTERS_END).chain(SIGNS);
        codes.filter_map(char::from_u32).map(common).collect()
    })
}

/// Where `c` is in [`kept_weights`]; past its end for the others.
fn kept_at(c: char) -> usize {
    match u32::from(c) {
        c if c < LETTERS_END => c as usize,
        c if SIGNS.contains(&c) => (c - SIGNS.start + LETTERS_END) as usize,
        _ => usize::MAX,
    }
}

/// The first of `a` and `b` by their letters alone, the first level of their keys, when a culture moves none
/// of their characters ([`Tailoring::keeps`]): each character then weighs the same whatever stands
/// beside it, so what the two texts start with alike is passed over. `Equal`: the next levels decide.
fn letters_order(a: &str, b: &str) -> Ordering {
    let same = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let from = (0..=same)
        .rev()
        .find(|i| a.is_char_boundary(*i) && b.is_char_boundary(*i));
    let from = from.unwrap_or(0);
    let letters = |s| Letters {
        rest: str::get(s, from..).unwrap_or_default().chars(),
        more: [0; 3],
        left: 0,
    };
    letters(a).cmp(letters(b))
}

/// The primary weights of a text no culture's rule applies to.
struct Letters<'a> {
    rest: std::str::Chars<'a>,
    /// The other elements of the character read last, the next one last, and how many they are.
    more: [u64; 3],
    left: usize,
}

impl Iterator for Letters<'_> {
    type Item = u64;

    fn next(&mut self) -> Option<u64> {
        loop {
            if let Some(at) = self.left.checked_sub(1) {
                self.left = at;
                return self.more.get(at).copied();
            }
            if let Weights::Elements(elements) = common_weights(self.rest.next()?) {
                for (slot, e) in self.more.iter_mut().zip(elements.iter().flatten().rev()) {
                    *slot = e.primary;
                    self.left += 1;
                }
            }
        }
    }
}

/// Appends `most` bytes or a few more, those [`plain_bytes`] starts with for the ASCII text `s`.
/// `false`, and `out` as it was: it gives fewer.
fn latin_start(s: &str, most: usize, out: &mut Vec<u8>) -> bool {
    let letters = ascii_letters();
    let start = out.len();
    let end = start.saturating_add(most);
    out.reserve(most.saturating_add(8));
    for b in s.bytes() {
        let Some(letter) = letters.get(usize::from(b)) else {
            break;
        };
        letter.push(out);
        if out.len() >= end {
            return true;
        }
    }
    out.truncate(start);
    false
}

/// What an ASCII character adds to the first level of a key.
#[derive(Clone, Copy, Default)]
struct AsciiLetter {
    bytes: [u8; 4],
    /// How many of them; none for a character that is no letter.
    len: u8,
    /// It is one letter without an accent or a variant, and adds nothing else.
    alone: bool,
}

impl AsciiLetter {
    #[inline]
    fn push(&self, out: &mut Vec<u8>) {
        // (as many bytes whatever it is, then those that count)
        let to = out.len().saturating_add(usize::from(self.len));
        out.extend_from_slice(&self.bytes);
        out.truncate(to);
    }
}

fn ascii_letters() -> &'static [AsciiLetter; 128] {
    static LETTERS: std::sync::OnceLock<[AsciiLetter; 128]> = std::sync::OnceLock::new();
    LETTERS.get_or_init(|| {
        let mut letters = [AsciiLetter::default(); 128];
        for (letter, common) in letters.iter_mut().zip(kept_weights()) {
            if let Common::Letter(bytes, len, n, marks) = common {
                // (two bytes a weight at most: a letter of these is never longer)
                for (to, from) in letter.bytes.iter_mut().zip(bytes) {
                    *to = *from;
                }
                letter.len = *len;
                letter.alone = *n == 1 && marks.first() == Some(&(0, 0));
            }
        }
        letters
    })
}

/// A list that asks for no memory while it is short: a sort makes the keys of millions of texts, few of which
/// have more accents or hyphens.
struct Few<T> {
    few: [T; 16],
    len: usize,
    /// All of them once they are more.
    many: Vec<T>,
}

impl<T: Copy + Default> Few<T> {
    fn new() -> Self {
        Few {
            few: [T::default(); 16],
            len: 0,
            many: Vec::new(),
        }
    }

    fn push(&mut self, item: T) {
        if let Some(slot) = self.few.get_mut(self.len) {
            *slot = item;
            self.len += 1;
            return;
        }
        if self.many.is_empty() {
            self.many.extend_from_slice(&self.few);
        }
        self.many.push(item);
    }

    fn all(&self) -> &[T] {
        if self.many.is_empty() {
            self.few.get(..self.len).unwrap_or_default()
        } else {
            &self.many
        }
    }
}

/// [`Collation::sort_bytes`] of a text without combining marks, in a culture that moves none of its
/// characters ([`Tailoring::keeps`]): the bytes its [`SortKey`] has, without making it (`expansions`:
/// [`SortKey::bytes`]). `false`, and `out` as it was: another text.
fn plain_bytes(s: &str, french_accents: bool, expansions: bool, out: &mut Vec<u8>) -> bool {
    let kept = kept_weights();
    let ascii = ascii_letters();
    let start = out.len();
    // two or three bytes a letter, the text that may follow, the levels' ends
    out.reserve(s.len().saturating_mul(4).saturating_add(8));
    let mut letters = 0u32;
    // the letters with an accent or a variant, and the word-sort characters
    let mut marked = Few::<(u32, u16, u8)>::new();
    let mut special = Few::<(u32, u8)>::new();
    for c in s.chars() {
        if let Some(letter) = ascii.get(c as usize).filter(|l| l.alone) {
            letter.push(out);
            letters = letters.saturating_add(1);
            continue;
        }
        let other;
        let weights = match kept.get(kept_at(c)) {
            Some(w) => w,
            None => {
                other = common(c);
                &other
            }
        };
        match weights {
            Common::Letter(bytes, len, n, marks) => {
                out.extend_from_slice(bytes.get(..usize::from(*len)).unwrap_or_default());
                for (secondary, tertiary) in marks.iter().take(usize::from(*n)) {
                    if (*secondary, *tertiary) != (0, 0) {
                        marked.push((letters, *secondary, *tertiary));
                    }
                    letters = letters.saturating_add(1);
                }
            }
            Common::WordSort(w) => special.push((letters, *w)),
            Common::Ignorable => {}
            Common::Mark => {
                out.truncate(start);
                return false;
            }
        }
    }
    let (marked, special) = (marked.all(), special.all());
    out.push(LEVEL_END);
    let variants = |t: &dyn Fn(u8) -> u8, out: &mut Vec<u8>| {
        push_marked(marked.iter().map(|(at, _, v)| (*at, u32::from(t(*v)))), out);
    };
    if french_accents {
        let last = letters.saturating_sub(1);
        let accents = marked.iter().rev().map(|(at, a, _)| (last - at, u32::from(*a)));
        push_marked(accents, out);
    } else {
        push_marked(marked.iter().map(|(at, a, _)| (*at, u32::from(*a))), out);
    }
    variants(&without_expansion, out);
    push_special(letters == 0, special, out);
    if expansions {
        variants(&|t| t, out);
    }
    true
}

/// [`push_marks`] of a level given by its weights that may not be 0, each with its place.
fn push_marked(weights: impl Iterator<Item = (u32, u32)>, out: &mut Vec<u8>) {
    let mut next = 0u32;
    for (at, w) in weights.filter(|(_, w)| *w > 0) {
        out.resize(out.len() + at.saturating_sub(next) as usize, 1);
        push_ordered(w + 1, out);
        next = at.saturating_add(1);
    }
    out.push(LEVEL_END);
}

/// Hashable equality key, see [`Collation::equivalence_key`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EquivalenceKey {
    Ordinal(Vec<u16>),
    Linguistic(SortKey, usize),
}

/// Multi-level collation key. Ordering compares the levels in turn: base characters, accents,
/// width and kana variants, word-sort characters, then whether a ligature stands for its letters
/// ([`SortKey::cmp_without_expansions`] stops before that last level).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct SortKey {
    /// Level 1: base characters.
    pub primary: Vec<u64>,
    /// Level 2: accents, one per primary element, plus one per combining mark after no letter
    /// (already reversed for French accents).
    pub secondary: Vec<u16>,
    /// Level 3: width, ligature and compatibility variants (case is ignored).
    pub tertiary: Vec<u8>,
    /// Level 4: word-sort characters (hyphens, apostrophes) as (insertion point, weight).
    pub special: Vec<(u32, u8)>,
}

impl SortKey {
    /// The order of DAX's `<` and `=` between texts: [`Ord`] without the tertiary weight that
    /// tells a ligature or expansion from its letters (Power BI Desktop 2.161.732.0: `ß` = `ss`,
    /// `Œuf` = `oeuf` under `=`; docs/formats/export-data.md). Width, kana and superscript
    /// variants still differ.
    pub fn cmp_without_expansions(&self, other: &Self) -> Ordering {
        self.primary
            .cmp(&other.primary)
            .then_with(|| self.secondary.cmp(&other.secondary))
            .then_with(|| {
                self.tertiary
                    .iter()
                    .map(|&t| without_expansion(t))
                    .cmp(other.tertiary.iter().map(|&t| without_expansion(t)))
            })
            .then_with(|| {
                if self.primary.is_empty() && other.primary.is_empty() {
                    // Strings made only of word-sort characters: shorter first.
                    self.special.len().cmp(&other.special.len())
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| self.special.cmp(&other.special))
    }

    /// Appends the bytes that order as the key ([`Collation::sort_bytes`]); without `expansions`,
    /// as [`SortKey::cmp_without_expansions`].
    fn bytes(&self, expansions: bool, out: &mut Vec<u8>) {
        for &p in &self.primary {
            push_primary(p, out);
        }
        out.push(LEVEL_END);
        push_marks(self.secondary.iter().map(|&s| u32::from(s)), out);
        push_marks(
            self.tertiary.iter().map(|&t| u32::from(without_expansion(t))),
            out,
        );
        push_special(self.primary.is_empty(), &self.special, out);
        if !expansions {
            return;
        }
        push_marks(self.tertiary.iter().map(|&t| u32::from(t)), out);
    }
}

/// A tertiary weight without the one marking a ligature or expansion.
pub(crate) fn without_expansion(t: u8) -> u8 {
    if t == T_EXPANSION { 0 } else { t }
}

impl Ord for SortKey {
    /// Texts equal under [`SortKey::cmp_without_expansions`] stay together: the letters before
    /// their ligature (`ss` < `ß` < `ss-`).
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_without_expansions(other)
            .then_with(|| self.tertiary.cmp(&other.tertiary))
    }
}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// ---------------------------------------------------------------------------------------------
// Primary weight groups, in sort order. A primary weight is `(group << 32) | value`.

const G_WHITESPACE: u64 = 1;
const G_PUNCT: u64 = 2;
const G_SYMBOL: u64 = 3;
const G_DIGIT: u64 = 4;
const G_NUMBER_FORM: u64 = 5;
const G_LATIN: u64 = 6;
const G_LATIN_OTHER: u64 = 7;
const G_GREEK: u64 = 8;
const G_CYRILLIC: u64 = 9;
const G_ARMENIAN: u64 = 10;
const G_GEORGIAN: u64 = 11;
const G_KANA: u64 = 12;
const G_HEBREW: u64 = 13;
const G_ARABIC: u64 = 14;
const G_INDIC: u64 = 15;
const G_SOUTHEAST_ASIAN: u64 = 16;
const G_OTHER_LETTER: u64 = 17;
const G_PRIVATE_USE: u64 = 18;
const G_SUPPLEMENTARY: u64 = 19;
const G_HANGUL_JAMO: u64 = 20;
const G_HANGUL: u64 = 21;
const G_CJK: u64 = 22;
const G_CJK_SUPPLEMENTARY: u64 = 23;

fn weight(group: u64, value: u32) -> u64 {
    (group << 32) | u64::from(value)
}

/// Whitespace in sort order (observed).
const WHITESPACE: &[char] = &[' ', '\u{A0}', '\t', '\u{200B}'];

/// Punctuation and symbols in sort order (observed on the engine, default collation).
const PUNCTUATION: &[char] = &[
    '!', '"', '#', '$', '%', '&', '(', ')', '*', ',', '\u{3001}', '.', '\u{3002}', '/', ':', ';', '?', '@',
    '[', '\\', ']', '^', '_', '`', '{', '|', '}', '~', '\u{A1}', '\u{A6}', '\u{A8}', '\u{AF}', '\u{B4}',
    '\u{B8}', '\u{BF}', '\u{2016}', '\u{2017}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}', '\u{201C}',
    '\u{201D}', '\u{201E}', '\u{201F}', '\u{2032}', '\u{2033}', '\u{2036}', '\u{2034}', '\u{2037}',
    '\u{2035}', '\u{2038}', '\u{2039}', '\u{203A}', '\u{A2}', '\u{A3}', '\u{A4}', '\u{A5}', '\u{20AC}', '+',
    '<', '=', '>', '\u{B1}', '\u{AB}', '\u{BB}', '\u{D7}', '\u{F7}', '\u{2211}', '\u{221A}', '\u{25A0}',
    '\u{2192}', '\u{2190}', '\u{2500}', '\u{A7}', '\u{A9}', '\u{AC}', '\u{AE}', '\u{B0}', '\u{B5}', '\u{B6}',
    '\u{B7}', '\u{2025}', '\u{2026}', '\u{2605}', '\u{263A}', '\u{2660}', '\u{266A}', '\u{2020}', '\u{2021}',
    '\u{2022}', '\u{2023}', '\u{2030}', '\u{2031}',
];

/// Word-sort characters in weight order: ignored at the first three levels.
const WORD_SORT: &[char] = &[
    '\'', '-', '\u{2010}', '\u{2011}', '\u{2027}', '\u{2012}', '\u{2013}', '\u{2014}', '\u{2015}',
];

// Diacritic (secondary) weights: 0 for a letter without accent, the weight of each mark a letter
// carries added up. The marks' weights fit the order Power BI Desktop 2.161.732.0 sorted a stored
// column in once it had loaded it itself (2026-12-17: every pair of 28 marks on one letter in both
// orders and sets of three, docs/formats/export-data.md, "A stored text column's own sort"): the
// marks above, acute < grave < dot < circumflex < diaeresis < caron < breve < macron < tilde <
// ring, then ogonek (= acute + grave), cedilla (= acute + dot), double acute (= grave + dot), the
// short stroke overlay (= acute + circumflex), the long solidus (= dot + circumflex), a stroke
// letter (`ø`, `đ`, `ł`), then the hook above, double grave, inverted breve, horn and the marks
// below about `BELOW` each, the perispomeni twice that (= horn + hook) and the ypogegrammeni just
// above. Desktop's order held for `BELOW` from 139 to 149: 144 is BIcraft's pick. The dotless `ı`
// sorts between `i` and `í` (Power BI Desktop 2.158 and 2.161).
const BELOW: u16 = 144;
const D_DOTLESS: u16 = 8;
const D_ACUTE: u16 = 24;
const D_GRAVE: u16 = 26;
const D_DOT: u16 = 28;
const D_CIRCUMFLEX: u16 = 32;
const D_DIAERESIS: u16 = 34;
const D_CARON: u16 = 36;
const D_BREVE: u16 = 38;
const D_MACRON: u16 = 42;
const D_TILDE: u16 = 46;
const D_RING: u16 = 48;
const D_OGONEK: u16 = 50;
const D_CEDILLA: u16 = 52;
const D_DOUBLE_ACUTE: u16 = 54;
const D_SHORT_STROKE: u16 = 56;
const D_LONG_SOLIDUS: u16 = 60;
const D_STROKE: u16 = 62;
/// `ð` right after `đ` (Power BI Desktop 2.158).
const D_ETH: u16 = 63;
const D_HOOK_ABOVE: u16 = BELOW - 15;
/// `ả`, `ẻ`: right after a letter followed by U+0309.
const D_HOOK_ABOVE_LETTER: u16 = D_HOOK_ABOVE + 1;
const D_DOUBLE_GRAVE: u16 = BELOW - 9;
const D_INVERTED_BREVE: u16 = BELOW - 5;
const D_HORN: u16 = BELOW + 15;
const D_DOT_BELOW: u16 = BELOW + 31;
const D_DIAERESIS_BELOW: u16 = BELOW + 33;
const D_RING_BELOW: u16 = BELOW + 35;
const D_COMMA_BELOW: u16 = BELOW + 37;
const D_CIRCUMFLEX_BELOW: u16 = BELOW + 47;
const D_TILDE_BELOW: u16 = BELOW + 53;
const D_MACRON_BELOW: u16 = BELOW + 55;
const D_PERISPOMENI: u16 = 2 * BELOW;
const D_YPOGEGRAMMENI: u16 = 2 * BELOW + 6;
/// The other combining marks of U+0300–U+036F weigh this plus their offset (BIcraft's order: after
/// the observed ones), the marks of the other combining blocks this plus 0x70.
const D_COMBINING: u16 = 2 * BELOW + 16;
// Letters with a variant of their own (BIcraft's order of Power BI Desktop 2.158's observations:
// after the stroke, a letter with a hook (`ƈ`, `ƒ`), the long s, a turned letter, `ŉ`, a circled
// letter), above every sum of marks on one letter.
const D_LETTER_HOOK: u16 = 0x600;
const D_VARIANT: u16 = 0x601;
const D_TURNED: u16 = 0x602;
const D_APOSTROPHE: u16 = 0x603;
const D_CIRCLED: u16 = 0x604;
/// A combining mark after no letter (after `-`, `'`) weighs this plus its weight: after every
/// mark on a letter (Power BI Desktop 2.161.732.0: `x̀` < `x̧` < `'́x` < `-́x`).
const MARK_AFTER: u16 = 0x800;
/// A combining mark at the start of a text weighs this plus its weight: after a mark after `-`.
const MARK_FIRST: u16 = 0x1000;

// Tertiary weights.
const T_WIDE: u8 = 1;
const T_SUPERSCRIPT: u8 = 2;
pub(crate) const T_OTHER_DIGIT: u8 = 3;
const T_EXPANSION: u8 = 4;
const T_HALF_WIDTH: u8 = 0;
const T_KATAKANA: u8 = 5;
const T_HIRAGANA: u8 = 6;

/// A Thai leading vowel with no consonant after it (`กเ`), so it never equals the vowel of `เก`.
const T_LONE_VOWEL: u8 = 7;

/// One collation element.
#[derive(Clone, Copy)]
struct Element {
    primary: u64,
    secondary: u16,
    tertiary: u8,
}

fn element(primary: u64, secondary: u16, tertiary: u8) -> Element {
    Element {
        primary,
        secondary,
        tertiary,
    }
}

/// Steps per Latin letter: the values after a letter hold letters that sort as their own letter
/// right after it (ŋ after n, tailored letters).
pub(crate) const LATIN_STEP: u32 = 16;

/// The primary weight of a Latin letter plus `rank` steps.
pub(crate) fn latin_primary(letter: char, rank: u32) -> u64 {
    let index = u32::from(letter).saturating_sub(u32::from('a'));
    weight(G_LATIN, index * LATIN_STEP + rank)
}

fn latin(letter: char, secondary: u16, tertiary: u8) -> Element {
    element(latin_primary(letter, 0), secondary, tertiary)
}

/// What one character contributes.
#[derive(Clone, Copy)]
enum Weights {
    /// Nothing at any level.
    Ignorable,
    /// A combining mark: adds to the previous element's accent weight.
    Diacritic(u16),
    /// A word-sort character (level 4 only).
    WordSort(u8),
    /// One or more collation elements.
    Elements([Option<Element>; 3]),
}

fn one(e: Element) -> Weights {
    Weights::Elements([Some(e), None, None])
}

fn expansion(letters: &str, tertiary: u8) -> Weights {
    let mut out = [None, None, None];
    for (slot, c) in out.iter_mut().zip(letters.chars()) {
        *slot = Some(latin(c, 0, 0));
    }
    if let Some(Some(first)) = out.first_mut() {
        first.tertiary = tertiary;
    }
    Weights::Elements(out)
}

fn linguistic_key(s: &str, french_accents: bool, tailoring: Tailoring) -> SortKey {
    // (room for all of them at once: a list that grows waits for the allocator, whom other threads ask too)
    let mut chars: Vec<char> = Vec::with_capacity(s.len());
    chars.extend(s.chars());
    let mut key = SortKey {
        primary: Vec::with_capacity(chars.len()),
        secondary: Vec::with_capacity(chars.len()),
        tertiary: Vec::with_capacity(chars.len()),
        special: Vec::new(),
    };
    if tailoring == Tailoring::Thai {
        return thai_key(&chars, french_accents);
    }
    let mut i = 0;
    // whether a combining mark now marks the element before it
    let mut on_letter = false;
    while let Some(&c) = chars.get(i) {
        if let Some((primary, secondary, tertiary, used)) =
            chars.get(i..).and_then(|r| tailoring.element_at(r))
        {
            key.primary.push(primary);
            key.secondary.push(secondary);
            // a contraction (Danish `aa`) sorts after the letter it stands for
            key.tertiary.push(tertiary);
            i += used.max(1);
            on_letter = true;
            continue;
        }
        i += 1;
        let c = tailoring.fold_special(c);
        match common_weights(c) {
            Weights::Ignorable => {}
            Weights::Diacritic(w) => match key.secondary.last_mut() {
                // several marks on one letter add up, in either order (Power BI Desktop
                // 2.161.732.0: `e` + U+0302 + U+0301 = `ế` = `e` + U+0335)
                Some(last) if on_letter => *last = last.saturating_add(w),
                // after no letter, a place of its own above every mark on a letter, higher at
                // the start of the text
                _ => {
                    let place = if i == 1 { MARK_FIRST } else { MARK_AFTER };
                    key.secondary.push(place.saturating_add(w));
                    on_letter = true;
                }
            },
            Weights::WordSort(w) => {
                let position = u32::try_from(key.primary.len()).unwrap_or(u32::MAX);
                key.special.push((position, w));
                on_letter = false;
            }
            Weights::Elements(elements) => {
                on_letter = true;
                for e in elements.into_iter().flatten() {
                    key.primary.push(tailoring.moved_primary(e.primary));
                    // Czech and Slovak: diaeresis and dot accents before the acute (ä < á, ż < ź).
                    let secondary = match (tailoring, e.secondary) {
                        (Tailoring::Czech | Tailoring::Slovak, D_DIAERESIS | D_DOT) => D_DOTLESS,
                        (_, s) => s,
                    };
                    key.secondary.push(secondary);
                    key.tertiary.push(e.tertiary);
                }
            }
        }
    }
    if french_accents {
        key.secondary.reverse();
    }
    key
}

/// The first Cyrillic letters' places in an alphabet of its own ([`Tailoring::Kazakh`]…): below
/// every weight of [`cyrillic_base`], so the letters an alphabet does not name follow it.
pub(crate) fn cyrillic_slot(rank: usize) -> Option<u64> {
    let rank = u32::try_from(rank).ok().filter(|r| *r < 0x400)?;
    Some(weight(G_CYRILLIC, 0x400 + rank))
}

/// The Cyrillic letter a primary weight stands for.
pub(crate) fn cyrillic_letter(primary: u64) -> Option<char> {
    if primary >> 32 != G_CYRILLIC {
        return None;
    }
    let value = u32::try_from(primary & 0xFFFF_FFFF).ok()?;
    ['ґ', 'і']
        .into_iter()
        .find(|c| cyrillic_base(*c) == value)
        .or_else(|| char::from_u32(value / 2))
}

/// The key of a Thai text (CLDR's order): a leading vowel (`เ แ โ ใ ไ`) sorts after the consonant
/// it is written before, and the tone marks and signs U+0E47–U+0E4E weigh as accents of the letter
/// before them, in the order written (from the sixth mark on, as letters). Everything else is the
/// default collation's.
fn thai_key(chars: &[char], french_accents: bool) -> SortKey {
    let leading = |c: char| ('\u{E40}'..='\u{E44}').contains(&c);
    let consonant = |c: char| ('\u{E01}'..='\u{E2E}').contains(&c);
    // a mark's weight added to those its letter has
    let marked = |last: u16, c: char| -> Option<u16> {
        let rank = ('\u{E47}'..='\u{E4E}').position(|m| m == c)? + 1;
        let rank = u16::try_from(rank).ok()?;
        match last.checked_sub(MARK_FIRST) {
            Some(marks) => marks.checked_mul(9)?.checked_add(rank)?.checked_add(MARK_FIRST),
            None if last == 0 => MARK_FIRST.checked_add(rank),
            None => None,
        }
    };
    let single = |key: &mut SortKey, c: char, tertiary: u8| {
        key.primary.push(weight(G_SOUTHEAST_ASIAN, u32::from(c)));
        key.secondary.push(0);
        key.tertiary.push(tertiary);
    };
    let mut key = SortKey::default();
    let mut i = 0;
    // the texts between Thai letters go through the default collation in one piece
    let mut plain = String::new();
    let flush = |plain: &mut String, key: &mut SortKey| {
        if plain.is_empty() {
            return;
        }
        let k = linguistic_key(plain, french_accents, Tailoring::None);
        let base = u32::try_from(key.primary.len()).unwrap_or(u32::MAX);
        key.primary.extend(k.primary);
        key.secondary.extend(k.secondary);
        key.tertiary.extend(k.tertiary);
        key.special
            .extend(k.special.into_iter().map(|(at, w)| (at.saturating_add(base), w)));
        plain.clear();
    };
    while let Some(&c) = chars.get(i) {
        i += 1;
        let next = chars.get(i).copied();
        if leading(c) {
            flush(&mut plain, &mut key);
            if let Some(next) = next.filter(|n| consonant(*n)) {
                single(&mut key, next, 0);
                single(&mut key, c, 0);
                i += 1;
            } else {
                single(&mut key, c, T_LONE_VOWEL);
            }
            continue;
        }
        if ('\u{E47}'..='\u{E4E}').contains(&c) {
            flush(&mut plain, &mut key);
            if let Some(last) = key.secondary.last_mut()
                && let Some(w) = marked(*last, c)
            {
                *last = w;
                continue;
            }
        }
        plain.push(c);
    }
    flush(&mut plain, &mut key);
    key
}

/// The weight of a combining mark: the accent a precomposed letter carrying it weighs as, the
/// observed places of the others, then the rest by code point.
fn diacritic_of_combining(c: char) -> Option<u16> {
    Some(match c {
        '\u{300}' => D_GRAVE,
        '\u{301}' => D_ACUTE,
        '\u{302}' => D_CIRCUMFLEX,
        '\u{303}' => D_TILDE,
        '\u{304}' => D_MACRON,
        '\u{306}' => D_BREVE,
        '\u{307}' => D_DOT,
        '\u{308}' => D_DIAERESIS,
        '\u{309}' => D_HOOK_ABOVE,
        '\u{30A}' => D_RING,
        '\u{30B}' => D_DOUBLE_ACUTE,
        '\u{30C}' => D_CARON,
        '\u{30F}' => D_DOUBLE_GRAVE,
        '\u{311}' => D_INVERTED_BREVE,
        '\u{31B}' => D_HORN,
        '\u{323}' => D_DOT_BELOW,
        '\u{324}' => D_DIAERESIS_BELOW,
        '\u{325}' => D_RING_BELOW,
        '\u{326}' => D_COMMA_BELOW,
        '\u{327}' => D_CEDILLA,
        '\u{328}' => D_OGONEK,
        '\u{32D}' => D_CIRCUMFLEX_BELOW,
        '\u{330}' => D_TILDE_BELOW,
        '\u{331}' => D_MACRON_BELOW,
        '\u{335}' => D_SHORT_STROKE,
        '\u{338}' => D_LONG_SOLIDUS,
        '\u{342}' => D_PERISPOMENI,
        '\u{345}' => D_YPOGEGRAMMENI,
        '\u{300}'..='\u{36F}' => {
            let offset = u16::try_from(u32::from(c).saturating_sub(0x300)).unwrap_or(0);
            D_COMBINING.saturating_add(offset)
        }
        '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' => D_COMBINING + 0x70,
        '\u{FE20}'..='\u{FE2F}' => D_COMBINING + 0x70,
        _ => return None,
    })
}

/// Latin letters with a diacritic or variant: (base letter, accent weight). Lowercase only.
fn latin_variant(c: char) -> Option<(char, u16)> {
    Some(match c {
        'à' => ('a', D_GRAVE),
        'á' => ('a', D_ACUTE),
        'â' => ('a', D_CIRCUMFLEX),
        'ã' => ('a', D_TILDE),
        'ä' => ('a', D_DIAERESIS),
        'å' => ('a', D_RING),
        'ā' => ('a', D_MACRON),
        'ă' => ('a', D_BREVE),
        'ą' => ('a', D_OGONEK),
        'ɐ' => ('a', D_TURNED),
        'ƀ' => ('b', D_STROKE),
        'ç' => ('c', D_CEDILLA),
        'ć' => ('c', D_ACUTE),
        'ĉ' => ('c', D_CIRCUMFLEX),
        'ċ' => ('c', D_DOT),
        'č' => ('c', D_CARON),
        'ƈ' => ('c', D_LETTER_HOOK),
        'ď' => ('d', D_CARON),
        'đ' => ('d', D_STROKE),
        'ð' => ('d', D_ETH),
        'è' => ('e', D_GRAVE),
        'é' => ('e', D_ACUTE),
        'ê' => ('e', D_CIRCUMFLEX),
        'ë' => ('e', D_DIAERESIS),
        'ē' => ('e', D_MACRON),
        'ĕ' => ('e', D_BREVE),
        'ė' => ('e', D_DOT),
        'ę' => ('e', D_OGONEK),
        'ě' => ('e', D_CARON),
        'ə' => ('e', D_TURNED),
        'ƒ' => ('f', D_LETTER_HOOK),
        'ĝ' => ('g', D_CIRCUMFLEX),
        'ğ' => ('g', D_BREVE),
        'ġ' => ('g', D_DOT),
        'ģ' => ('g', D_CEDILLA),
        'ĥ' => ('h', D_CIRCUMFLEX),
        'ħ' => ('h', D_STROKE),
        'ì' => ('i', D_GRAVE),
        'í' => ('i', D_ACUTE),
        'î' => ('i', D_CIRCUMFLEX),
        'ï' => ('i', D_DIAERESIS),
        'ĩ' => ('i', D_TILDE),
        'ī' => ('i', D_MACRON),
        'ĭ' => ('i', D_BREVE),
        'į' => ('i', D_OGONEK),
        'ı' => ('i', D_DOTLESS),
        'ĵ' => ('j', D_CIRCUMFLEX),
        'ķ' => ('k', D_CEDILLA),
        'ĸ' => ('k', D_DOTLESS),
        'ĺ' => ('l', D_ACUTE),
        'ļ' => ('l', D_CEDILLA),
        'ľ' => ('l', D_CARON),
        'ŀ' => ('l', D_DOT),
        'ł' => ('l', D_STROKE),
        'ñ' => ('n', D_TILDE),
        'ń' => ('n', D_ACUTE),
        'ņ' => ('n', D_CEDILLA),
        'ň' => ('n', D_CARON),
        'ŉ' => ('n', D_APOSTROPHE),
        'ò' => ('o', D_GRAVE),
        'ó' => ('o', D_ACUTE),
        'ô' => ('o', D_CIRCUMFLEX),
        'õ' => ('o', D_TILDE),
        'ö' => ('o', D_DIAERESIS),
        'ø' => ('o', D_STROKE),
        'ō' => ('o', D_MACRON),
        'ŏ' => ('o', D_BREVE),
        'ő' => ('o', D_DOUBLE_ACUTE),
        'ơ' => ('o', D_HORN),
        'ŕ' => ('r', D_ACUTE),
        'ŗ' => ('r', D_CEDILLA),
        'ř' => ('r', D_CARON),
        'ś' => ('s', D_ACUTE),
        'ŝ' => ('s', D_CIRCUMFLEX),
        'ş' => ('s', D_CEDILLA),
        'š' => ('s', D_CARON),
        'ſ' => ('s', D_VARIANT),
        'ţ' => ('t', D_CEDILLA),
        'ť' => ('t', D_CARON),
        'ŧ' => ('t', D_STROKE),
        'ù' => ('u', D_GRAVE),
        'ú' => ('u', D_ACUTE),
        'û' => ('u', D_CIRCUMFLEX),
        'ü' => ('u', D_DIAERESIS),
        'ũ' => ('u', D_TILDE),
        'ū' => ('u', D_MACRON),
        'ŭ' => ('u', D_BREVE),
        'ů' => ('u', D_RING),
        'ű' => ('u', D_DOUBLE_ACUTE),
        'ų' => ('u', D_OGONEK),
        'ư' => ('u', D_HORN),
        'ŵ' => ('w', D_CIRCUMFLEX),
        'ý' => ('y', D_ACUTE),
        'ÿ' => ('y', D_DIAERESIS),
        'ŷ' => ('y', D_CIRCUMFLEX),
        'ź' => ('z', D_ACUTE),
        'ż' => ('z', D_DOT),
        'ž' => ('z', D_CARON),
        // Latin Extended-B and Additional letters Power BI Desktop 2.161.732.0 compared
        // (2026-12-17) as a letter with marks: `ạ` weighed as `a` + U+0324, `ả`, `ẻ` and `ệ`
        // apart from their marks
        'ǎ' => ('a', D_CARON),
        'ȧ' => ('a', D_DOT),
        'ạ' => ('a', D_DIAERESIS_BELOW),
        'ả' => ('a', D_HOOK_ABOVE_LETTER),
        'ȁ' => ('a', D_DOUBLE_GRAVE),
        'ȃ' => ('a', D_INVERTED_BREVE),
        'ḁ' => ('a', D_RING_BELOW),
        'ǻ' => ('a', D_RING + D_ACUTE),
        'ḉ' => ('c', D_CEDILLA + D_ACUTE),
        'ȩ' => ('e', D_CEDILLA),
        'ẽ' => ('e', D_TILDE),
        'ẹ' => ('e', D_DOT_BELOW),
        'ẻ' => ('e', D_HOOK_ABOVE_LETTER),
        'ȅ' => ('e', D_DOUBLE_GRAVE),
        'ȇ' => ('e', D_INVERTED_BREVE),
        'ḙ' => ('e', D_CIRCUMFLEX_BELOW),
        'ḛ' => ('e', D_TILDE_BELOW),
        'ế' => ('e', D_CIRCUMFLEX + D_ACUTE),
        // after `ê` followed by U+0323 (their sum)
        'ệ' => ('e', D_CIRCUMFLEX + D_DOT_BELOW + 1),
        _ => return None,
    })
}

/// Lowercase of a single character (identity when the lowercase is not one character).
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        // 'İ' lowercases to "i\u{307}": keep it as i with a dot.
        _ => c,
    }
}

/// [`weights_of`], kept for the characters of [`kept_at`].
fn common_weights(c: char) -> Weights {
    static KEPT: std::sync::OnceLock<Vec<Weights>> = std::sync::OnceLock::new();
    let kept = KEPT.get_or_init(|| {
        let codes = (0..LETTERS_END).chain(SIGNS);
        codes.filter_map(char::from_u32).map(weights_of).collect()
    });
    kept.get(kept_at(c)).copied().unwrap_or_else(|| weights_of(c))
}

fn weights_of(c: char) -> Weights {
    if let Some(i) = WORD_SORT.iter().position(|&w| w == c) {
        return Weights::WordSort(u8::try_from(i + 1).unwrap_or(u8::MAX));
    }
    if let Some(d) = diacritic_of_combining(c).filter(|_| c != '\u{34F}') {
        return Weights::Diacritic(d);
    }
    match c {
        // the combining grapheme joiner counts for nothing (Power BI Desktop 2.161.732.0: `a`
        // U+034F `x` equal to `ax` under `=`, next to it in a column's sort)
        '\u{AD}' | '\u{34F}' | '\u{FEFF}' | '\u{FFFD}' | '\u{200C}' | '\u{200D}' | '\u{2060}' => {
            return Weights::Ignorable;
        }
        '\u{130}' => return one(latin('i', D_DOT, 0)),
        '\u{3000}' => return one(element(weight(G_WHITESPACE, 0), 0, T_WIDE)),
        '\u{2024}' => return weights_of('.'),
        _ => {}
    }
    if let Some(i) = WHITESPACE.iter().position(|&w| w == c) {
        return one(element(weight(G_WHITESPACE, index_u32(i)), 0, 0));
    }
    if let Some(i) = PUNCTUATION.iter().position(|&w| w == c) {
        return one(element(weight(G_PUNCT, index_u32(i)), 0, 0));
    }
    // Full-width ASCII forms: the ASCII character, one tertiary step up.
    if ('\u{FF01}'..='\u{FF5E}').contains(&c) {
        let ascii = char::from_u32(u32::from(c) - 0xFF01 + 0x21).unwrap_or(c);
        return with_tertiary(weights_of(ascii), T_WIDE);
    }
    let cp = u32::from(c);
    if c.is_control() {
        return if c.is_whitespace() {
            one(element(weight(G_WHITESPACE, 0x100 + cp), 0, 0))
        } else {
            Weights::Ignorable
        };
    }
    if c.is_ascii_digit() {
        return one(digit(cp - u32::from('0'), 0, 0));
    }
    if let Some(w) = numeric_weights(c) {
        return w;
    }
    let lower = fold(c);
    if lower.is_ascii_lowercase() {
        return one(latin(lower, 0, 0));
    }
    if let Some((base, d)) = latin_variant(lower) {
        return one(latin(base, d, 0));
    }
    match lower {
        'æ' => return expansion("ae", T_EXPANSION),
        'œ' => return expansion("oe", T_EXPANSION),
        'ß' => return expansion("ss", T_EXPANSION),
        'ĳ' => return expansion("ij", T_EXPANSION),
        'þ' => return expansion("th", T_EXPANSION),
        'ǆ' | 'ǅ' | 'Ǆ' => {
            let mut w = expansion("dz", T_EXPANSION);
            if let Weights::Elements([_, Some(z), _]) = &mut w {
                z.secondary = D_CARON;
            }
            return w;
        }
        'ǳ' | 'ǲ' | 'Ǳ' => return expansion("dz", T_EXPANSION),
        'ǉ' | 'ǈ' | 'Ǉ' => return expansion("lj", T_EXPANSION),
        'ǌ' | 'ǋ' | 'Ǌ' => return expansion("nj", T_EXPANSION),
        '\u{FB00}' => return expansion("ff", T_EXPANSION),
        '\u{FB01}' => return expansion("fi", T_EXPANSION),
        '\u{FB02}' => return expansion("fl", T_EXPANSION),
        '\u{FB03}' => return expansion("ffi", T_EXPANSION),
        '\u{FB04}' => return expansion("ffl", T_EXPANSION),
        '\u{2122}' => return expansion("tm", T_EXPANSION),
        'ŋ' => {
            let n = u32::from('n') - u32::from('a');
            return one(element(weight(G_LATIN, n * LATIN_STEP + 1), 0, 0));
        }
        '\u{AA}' => return one(latin('a', 0, T_SUPERSCRIPT)),
        '\u{BA}' => return one(latin('o', 0, T_SUPERSCRIPT)),
        _ => {}
    }
    // Circled Latin letters.
    if ('\u{24B6}'..='\u{24E9}').contains(&c) {
        let offset = if cp >= 0x24D0 { cp - 0x24D0 } else { cp - 0x24B6 };
        let letter = char::from_u32(u32::from('a') + offset).unwrap_or('a');
        return one(latin(letter, D_CIRCLED, 0));
    }
    if let Some((base, accent)) = greek_cyrillic_variant(lower) {
        return match script_weights(base, base) {
            Weights::Elements([Some(e), None, None]) => one(element(e.primary, accent, e.tertiary)),
            other => other,
        };
    }
    script_weights(c, lower)
}

fn index_u32(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

fn with_tertiary(w: Weights, tertiary: u8) -> Weights {
    match w {
        Weights::Elements(mut es) => {
            for e in es.iter_mut().flatten() {
                e.tertiary = tertiary;
            }
            Weights::Elements(es)
        }
        other => other,
    }
}

/// Digit `d` (0–9) plus a fraction step (0–15) between `d` and `d + 1`.
fn digit(d: u32, fraction: u32, tertiary: u8) -> Element {
    element(weight(G_DIGIT, d * 16 + fraction), 0, tertiary)
}

fn numeric_weights(c: char) -> Option<Weights> {
    let cp = u32::from(c);
    let e = match c {
        '\u{B9}' => digit(1, 0, T_SUPERSCRIPT),
        '\u{B2}' => digit(2, 0, T_SUPERSCRIPT),
        '\u{B3}' => digit(3, 0, T_SUPERSCRIPT),
        '\u{2070}' => digit(0, 0, T_SUPERSCRIPT),
        '\u{2074}'..='\u{2079}' => digit(cp - 0x2070, 0, T_SUPERSCRIPT),
        '\u{2080}'..='\u{2089}' => digit(cp - 0x2080, 0, T_SUPERSCRIPT),
        '\u{BC}' => digit(0, 4, 0),
        '\u{BD}' => digit(0, 8, 0),
        '\u{BE}' => digit(3, 12, 0),
        // Arabic-Indic, extended Arabic-Indic, Devanagari … Thai digits.
        '\u{660}'..='\u{669}' => digit(cp - 0x660, 0, T_OTHER_DIGIT),
        '\u{6F0}'..='\u{6F9}' => digit(cp - 0x6F0, 0, T_OTHER_DIGIT),
        '\u{966}'..='\u{96F}' => digit(cp - 0x966, 0, T_OTHER_DIGIT),
        '\u{E50}'..='\u{E59}' => digit(cp - 0xE50, 0, T_OTHER_DIGIT),
        '\u{2150}'..='\u{218F}' | '\u{2460}'..='\u{24B5}' => element(weight(G_NUMBER_FORM, cp), 0, 0),
        _ => return None,
    };
    Some(one(e))
}

/// Half-width katakana U+FF66–U+FF9D as their full-width katakana.
const HALF_WIDTH_KATAKANA: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";

fn script_weights(c: char, lower: char) -> Weights {
    // Script ranges are matched on the folded character (e.g. the ohm sign is Greek omega).
    let cp = u32::from(lower);
    let lcp = cp;
    let primary = match cp {
        0xFF66..=0xFF9D => {
            let full = usize::try_from(cp - 0xFF66)
                .ok()
                .and_then(|i| HALF_WIDTH_KATAKANA.chars().nth(i))
                .map_or(cp, u32::from);
            return one(element(weight(G_KANA, full), 0, T_HALF_WIDTH));
        }
        0x0370..=0x03FF | 0x1F00..=0x1FFF => weight(G_GREEK, cp),
        0x0400..=0x052F => weight(G_CYRILLIC, cyrillic_base(lower)),
        0x0530..=0x058F => weight(G_ARMENIAN, lcp),
        0x10A0..=0x10FF => weight(G_GEORGIAN, lcp),
        // Hiragana sorts with katakana; the kana type is a tertiary difference.
        0x3041..=0x3096 => {
            return one(element(weight(G_KANA, cp + 0x60), 0, T_HIRAGANA));
        }
        0x30A1..=0x30FA => return one(element(weight(G_KANA, cp), 0, T_KATAKANA)),
        0x0590..=0x05FF => weight(G_HEBREW, cp),
        0x0600..=0x06FF | 0x0750..=0x077F => weight(G_ARABIC, cp),
        0x0900..=0x0DFF => weight(G_INDIC, cp),
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF => weight(G_SOUTHEAST_ASIAN, cp),
        0xE000..=0xF8FF => weight(G_PRIVATE_USE, cp),
        0x1100..=0x11FF => weight(G_HANGUL_JAMO, cp),
        0xAC00..=0xD7AF => weight(G_HANGUL, cp),
        0x2E80..=0x2FDF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => weight(G_CJK, cp),
        0x20000..=0x3FFFF => weight(G_CJK_SUPPLEMENTARY, cp),
        0x10000.. => weight(G_SUPPLEMENTARY, cp),
        _ if c.is_whitespace() => weight(G_WHITESPACE, 0x100 + cp),
        _ if c.is_alphabetic() && cp < 0x0370 => weight(G_LATIN_OTHER, lcp),
        _ if c.is_alphabetic() => weight(G_OTHER_LETTER, lcp),
        _ if c.is_numeric() => weight(G_NUMBER_FORM, cp),
        _ => weight(G_SYMBOL, cp),
    };
    one(element(primary, 0, 0))
}

/// Greek and Cyrillic lower-case letters that sort as another letter with an accent (Power BI
/// Desktop 2.161.732.0: `α` < `ά` < `αβγ`, `ς` = `σ`, `еж` < `ёж` < `жук`, `і` < `ї`): the base
/// letter and the accent's weight. The tonos weighs as an acute accent, the dialytika as a
/// diaeresis.
fn greek_cyrillic_variant(c: char) -> Option<(char, u16)> {
    Some(match c {
        'ά' => ('α', D_ACUTE),
        'έ' => ('ε', D_ACUTE),
        'ή' => ('η', D_ACUTE),
        'ί' => ('ι', D_ACUTE),
        'ό' => ('ο', D_ACUTE),
        'ύ' => ('υ', D_ACUTE),
        'ώ' => ('ω', D_ACUTE),
        'ϊ' | 'ΐ' => ('ι', D_DIAERESIS),
        'ϋ' | 'ΰ' => ('υ', D_DIAERESIS),
        'ς' => ('σ', 0),
        'ё' => ('е', D_DIAERESIS),
        'ѐ' => ('е', D_GRAVE),
        'ѝ' => ('и', D_GRAVE),
        'ї' => ('і', D_DIAERESIS),
        _ => return None,
    })
}

/// Twice the code point, so that a letter can sit right after another: the Ukrainian `ґ` after
/// `г` and `і` after `и`, as Power BI Desktop 2.161.732.0 sorted them (`иод` < `і` < `ї` < `йод`).
fn cyrillic_base(c: char) -> u32 {
    match c {
        'ґ' => u32::from('г') * 2 + 1,
        'і' => u32::from('и') * 2 + 1,
        _ => u32::from(c) * 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(c: Collation, words: &[&str]) -> Vec<String> {
        let mut v: Vec<&str> = words.to_vec();
        v.sort_by(|a, b| c.compare(a, b));
        v.into_iter().map(String::from).collect()
    }

    #[test]
    fn french_accents_are_compared_backward() {
        let fr = Collation::for_culture("fr-FR");
        let en = Collation::for_culture("en-US");
        let words = ["côté", "cote", "coté", "côte"];
        assert_eq!(sorted(fr, &words), ["cote", "côte", "coté", "côté"]);
        assert_eq!(sorted(en, &words), ["cote", "coté", "côte", "côté"]);
    }

    #[test]
    fn case_is_ignored_but_width_is_not() {
        let c = Collation::default();
        assert!(c.equivalent("ABC", "abc"));
        assert!(c.equivalent("Déf", "dÉF"));
        assert!(!c.equivalent("é", "e"));
        assert!(!c.equivalent("ａ", "a"));
        assert!(!c.equivalent("ß", "ss"));
        assert!(!c.equivalent("é", "e\u{301}"));
        assert_eq!(c.equivalence_key("Straße"), c.equivalence_key("STRAßE"));
        assert_ne!(c.equivalence_key("Straße"), c.equivalence_key("Strasse"));
    }

    #[test]
    fn word_sort_breaks_ties_only() {
        let c = Collation::default();
        let words = ["ab-", "a-b", "abc", "'ab", "ab", "a'b", "-ab", "a--b"];
        assert_eq!(
            sorted(c, &words),
            ["ab", "'ab", "-ab", "a'b", "a-b", "a--b", "ab-", "abc"]
        );
        let words = ["co-op", "coop", "co op", "co_op", "cooq"];
        assert_eq!(sorted(c, &words), ["co op", "co_op", "coop", "co-op", "cooq"]);
    }

    #[test]
    fn groups_follow_the_engine() {
        let c = Collation::default();
        let words = ["a", "1", "!", " ", "α", "д", "中", "€", "+", "Ⅳ", "", "-"];
        assert_eq!(
            sorted(c, &words),
            ["", "-", " ", "!", "€", "+", "1", "Ⅳ", "a", "α", "д", "中"]
        );
        let digits = ["2", "10", "1", "01", "½", "¾", "3", "4"];
        assert_eq!(sorted(c, &digits), ["01", "½", "1", "10", "2", "3", "¾", "4"]);
    }

    /// G838: the bytes made from the table of ASCII letters are those of the key, whatever the characters.
    #[test]
    fn the_bytes_of_ascii_texts_are_those_of_their_keys() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let c = Collation::for_culture("en-US");
        for round in 0..2_000 {
            // (every character by itself first; then hyphens enough to outgrow the list on the stack)
            let text: String = if round < 128 {
                char::from(round as u8).to_string()
            } else {
                let hyphens = round % 3 == 0;
                let char_at = |n: usize| {
                    if hyphens && n < 64 {
                        '-'
                    } else {
                        char::from(n as u8)
                    }
                };
                (0..next(120)).map(|_| char_at(next(128))).collect()
            };
            let (mut want, mut got) = (Vec::new(), Vec::new());
            c.sort_key(&text).bytes(true, &mut want);
            c.sort_bytes(&text, &mut got);
            assert_eq!(got, want, "{text:?}");
            let most = 1 + next(80);
            let mut start = Vec::new();
            c.sort_bytes_start(&text, most, &mut start);
            assert_eq!(start, want.get(..most).unwrap_or(&want), "{text:?} {most}");
        }
    }

    #[test]
    fn sort_bytes_order_as_the_keys() {
        let mut texts: Vec<String> = (0u8..128).map(|c| char::from(c).to_string()).collect();
        let words = [
            "", "a", "b", "A", "ab", "a-b", "a'b", "-", "--", "'-", "-'", "z-", "ß", "ss", "é", "e\u{301}",
            "è", "œ", "ａ", "ij", "ñ", "aa", "å", "ı", "I", "ω", "д", "中", "½", "\u{301}", "-\u{301}", "𠀀",
            "\u{1}",
        ];
        for a in words {
            for b in words {
                texts.push(format!("{a}{b}"));
                texts.push(format!("x{a}9{b}-"));
            }
        }
        // positions past one byte
        texts.push(format!("{}-", "a".repeat(300)));
        texts.push(format!("{}-a", "a".repeat(299)));
        texts.push("-".repeat(300));
        for culture in ["en-US", "fr-FR", "da-DK", "tr-TR", "et-EE", "cs-CZ"] {
            for c in [Collation::for_culture(culture), Collation::Ordinal] {
                let bytes = |s: &str| {
                    let mut out = Vec::new();
                    c.sort_bytes(s, &mut out);
                    out
                };
                for t in &texts {
                    for most in [0, 1, 2, 5, 16, 299, 2_000] {
                        let mut start = vec![7];
                        c.sort_bytes_start(t, most, &mut start);
                        let whole = bytes(t);
                        let want = whole.get(..most).unwrap_or(&whole);
                        assert_eq!(start.get(1..), Some(want), "{culture}: {most} bytes of {t:?}");
                    }
                }
                let keys: Vec<_> = texts.iter().map(|t| (c.sort_key(t), bytes(t))).collect();
                for (ka, a) in &keys {
                    for (kb, b) in &keys {
                        assert_eq!(a.cmp(b), ka.cmp(kb), "{culture}: {ka:?} {kb:?}");
                        assert_eq!(a == b, ka == kb, "{culture}: {ka:?} {kb:?}");
                    }
                }
                if c == Collation::Ordinal {
                    continue;
                }
                // without the last level: DAX's `<` and `=`
                let bytes = |s: &str| {
                    let mut out = Vec::new();
                    c.sort_bytes_without_expansions(s, &mut out);
                    out
                };
                let keys: Vec<_> = texts.iter().map(|t| (c.sort_key(t), bytes(t))).collect();
                for (ka, a) in &keys {
                    for (kb, b) in &keys {
                        let want = ka.cmp_without_expansions(kb);
                        assert_eq!(a.cmp(b), want, "{culture}: {ka:?} {kb:?}");
                    }
                }
            }
        }
    }

    /// Two texts compared without their keys, and the bytes of each, against the keys in every
    /// language: letters a language moves, characters whose weights are kept or not, marks after a letter,
    /// after what the two texts start with alike, or after nothing.
    #[test]
    fn texts_compare_as_their_keys_in_every_language() {
        let words = [
            "", "a", "A", "aa", "c", "ch", "d", "dz", "dzs", "n", "w", "y", "z", "ß", "ss", "é", "e", "ä",
            "å", "ñ", "ł", "l", "İ", "I", "ı", "š", "þ", "ʼ", "Ω", "ω", "α", "д", "ж", "ё", "ђ", "і", "เ",
            "ก", "中", "가", "–", "—", "-", "’", "…", "€", "№", "™", " ", "9", "\u{301}", "\u{327}",
            "\u{200D}", "Ａ", "𠀀",
        ];
        let mut texts: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        for w in words {
            texts.push(format!("Site n° 7 – {w}"));
            texts.push(format!("d{w}h"));
            texts.push(format!("{w}s\u{301}"));
        }
        let cultures = [
            "en-US",
            "fr-FR",
            "es-ES",
            "sv-SE",
            "da-DK",
            "nb-NO",
            "pl-PL",
            "cs-CZ",
            "sk-SK",
            "tr-TR",
            "ro-RO",
            "hu-HU",
            "lt-LT",
            "lv-LV",
            "et-EE",
            "hr-HR",
            "sl-SI",
            "is-IS",
            "kk-KZ",
            "sr-Cyrl-RS",
            "th-TH",
        ];
        for culture in cultures {
            let c = Collation::for_culture(culture);
            let order = crate::desktop::TextOrder::for_culture(Some(culture));
            let keyed = |t: &String| {
                let mut bytes = Vec::new();
                c.sort_bytes(t, &mut bytes);
                let key = c.sort_key(t);
                let mut made = Vec::new();
                key.bytes(true, &mut made);
                assert_eq!(bytes, made, "{culture}: {t:?}");
                key
            };
            let keys: Vec<SortKey> = texts.iter().map(keyed).collect();
            for (a, ka) in texts.iter().zip(&keys) {
                for (b, kb) in texts.iter().zip(&keys) {
                    let want = ka.cmp(kb).then_with(|| a.encode_utf16().cmp(b.encode_utf16()));
                    assert_eq!(c.compare(a, b), want, "{culture}: {a:?} {b:?}");
                    let want = ka.cmp_without_expansions(kb);
                    assert_eq!(order.compare_without_case(a, b), want, "{culture}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn ordinal_is_code_unit_order() {
        let c = Collation::Ordinal;
        assert_eq!(sorted(c, &["b", "B", "a", "é"]), ["B", "a", "b", "é"]);
        assert!(!c.equivalent("a", "A"));
    }
}

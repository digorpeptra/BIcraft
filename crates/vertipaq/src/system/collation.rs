//! The identity of a column's stored text values, and the collation (re-exported from
//! `bicraft-collation`) used to order attribute-hierarchy members and to match relationship keys.
//!
//! [`Collation`], [`Tailoring`], [`SortKey`] and [`EquivalenceKey`] live in `bicraft-collation`,
//! shared with the DAX evaluator; this module adds [`TextStorage`], which text values the engine
//! stores as one dictionary entry.

use std::collections::hash_map::{Entry, HashMap};
use std::hash::BuildHasherDefault;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::coded::{Prehashed, ascii_lowered};
use crate::encode::on_threads;
use crate::textpool::TextPool;
use crate::texts::is_kept_whole;
use crate::{CellValue, TextWanted};

use bicraft_collation::TextIdentity;
pub use bicraft_collation::{Alike, Collation, EquivalenceKey, SortKey, Spellings, Tailoring};

/// Which strings count as the same value, as a hashable key: a [`Collation`] (linguistic
/// equivalence) or a [`TextStorage`] (the engine's stored-text identity, which relationship keys
/// follow).
pub trait TextEquivalence {
    /// A key equal for two strings exactly when they are the same value.
    fn text_key(&self, s: &str) -> EquivalenceKey;
}

impl TextEquivalence for Collation {
    fn text_key(&self, s: &str) -> EquivalenceKey {
        self.equivalence_key(s)
    }
}

impl TextEquivalence for TextStorage {
    fn text_key(&self, s: &str) -> EquivalenceKey {
        self.equivalence_key(s)
    }
}

// ---------------------------------------------------------------------------------------------
// Stored text values

/// Characters the engine drops from the end of an imported text value (after removing the
/// characters of [`removed_on_import`]): space, tab, line feed and carriage return. Other blanks
/// (U+00A0, U+2003, U+3000, U+0085, U+200B) are kept.
const TRAILING_BLANKS: &[char] = &[' ', '\t', '\n', '\r'];

/// Characters the engine removes from imported text wherever they are: those XML 1.0 does not
/// allow (U+0000–U+0008, U+000B, U+000C, U+000E–U+001F, U+FFFE, U+FFFF). Tab, line feed and
/// carriage return inside a value are kept; U+007F and U+0085 too.
fn removed_on_import(c: char) -> bool {
    matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')
}

/// The distinct values of a column by code, held as cells or as texts where they were read.
trait Values: Sync {
    fn count(&self) -> usize;
    fn text(&self, code: usize) -> Option<&str>;
    /// The value of `code` as a cell of its own.
    fn cell(&self, code: usize) -> CellValue;
}

impl Values for [CellValue] {
    fn count(&self) -> usize {
        self.len()
    }

    fn text(&self, code: usize) -> Option<&str> {
        match self.get(code) {
            Some(CellValue::Text(s)) => Some(s),
            _ => None,
        }
    }

    fn cell(&self, code: usize) -> CellValue {
        self.get(code).cloned().unwrap_or(CellValue::Null)
    }
}

impl Values for TextPool {
    fn count(&self) -> usize {
        self.len().saturating_add(1)
    }

    fn text(&self, code: usize) -> Option<&str> {
        self.get(code.checked_sub(1)?)
    }

    fn cell(&self, code: usize) -> CellValue {
        self.text(code)
            .map_or(CellValue::Null, |s| CellValue::Text(s.to_string()))
    }
}

/// Texts whose keys a thread makes at a time (few in tests).
const KEYED: usize = if cfg!(test) { 4 } else { 1 << 13 };
/// Shares of the keys looked for at once.
const PARTS: usize = 16;

/// How Analysis Services stores the text values of one column (observed on Power BI Desktop
/// 2.158, see `docs/formats/vertipaq-system-tables.md` §5):
///
/// - values the engine considers equal are one dictionary entry, spelled as the first one
///   loaded: in en-US, strings equal up to ASCII case (`apple` = `APPLE`, but `à` ≠ `À`); in
///   other cultures (observed: fr-FR), strings equivalent under the culture's collation (`à` =
///   `À`, `Ω` = `ω`; accent, width and kana variants stay apart);
/// - imported values (an import partition, e.g. Power Query) lose the control characters XML
///   does not allow, then their trailing spaces, tabs and line breaks, before that comparison
///   (`"y "` then `"Y"` are both stored `"y"`, `"a\u{1}b"` is stored `"ab"`); values computed by
///   DAX (calculated tables and columns) keep their trailing blanks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextStorage {
    identity: TextIdentity,
    imported: bool,
}

impl Default for TextStorage {
    /// The storage of a model without a language, en-US's, for texts already stored.
    fn default() -> Self {
        TextStorage::for_culture("en-US", false)
    }
}

impl TextStorage {
    /// The storage of a column of a model whose culture is `culture` (e.g. `en-US`, `fr-FR`);
    /// `imported`: the column's values come from an import partition (not from DAX).
    pub fn for_culture(culture: &str, imported: bool) -> TextStorage {
        TextStorage {
            identity: TextIdentity::for_culture(Some(culture)),
            imported,
        }
    }

    /// Every distinct string is its own value, stored as given.
    pub fn exact() -> TextStorage {
        TextStorage {
            identity: TextIdentity::Exact,
            imported: false,
        }
    }

    /// The text the engine keeps of `s`: for imported values, without the characters XML does
    /// not allow and without trailing blanks.
    pub fn stored<'a>(&self, s: &'a str) -> std::borrow::Cow<'a, str> {
        use std::borrow::Cow;
        if !self.imported || is_kept_whole(s.as_bytes()) {
            return Cow::Borrowed(s);
        }
        if s.chars().any(removed_on_import) {
            let kept: String = s.chars().filter(|c| !removed_on_import(*c)).collect();
            Cow::Owned(kept.trim_end_matches(TRAILING_BLANKS).to_string())
        } else {
            Cow::Borrowed(s.trim_end_matches(TRAILING_BLANKS))
        }
    }

    /// A key equal for two strings exactly when the engine stores them as one value.
    pub fn equivalence_key(&self, s: &str) -> EquivalenceKey {
        self.identity.key(&self.stored(s))
    }

    /// True when the engine stores `a` and `b` as one value.
    pub fn equivalent(&self, a: &str, b: &str) -> bool {
        self.identity.same(&self.stored(a), &self.stored(b))
    }

    /// Whether two ASCII texts are one value when their bytes are the same (`Some(false)`), or are but for the
    /// case of the letters (`Some(true)`). `None`: a language says it, or a text is changed when it is stored.
    pub fn by_bytes(&self) -> Option<bool> {
        match self.identity {
            _ if self.imported => None,
            TextIdentity::Exact => Some(false),
            TextIdentity::AsciiCase => Some(true),
            TextIdentity::Collation(_) => None,
        }
    }

    /// `text`, to be looked for among texts as they are stored; `None`: some are changed when they are.
    pub fn wanted<'t>(&self, text: &'t str) -> Option<TextWanted<'t>> {
        match self.identity {
            _ if self.imported => None,
            TextIdentity::Collation(c) => c.alike(text).map(|alike| TextWanted::in_language(text, alike)),
            _ => Some(TextWanted::new(text, self.identity == TextIdentity::Exact)),
        }
    }

    /// A hash that texts stored as one have alike, where a language says which are and the letters of `s` tell
    /// ([`Collation::letters_hash`]).
    pub fn letters_hash(&self, s: &str) -> Option<u64> {
        match self.identity {
            TextIdentity::Collation(c) if !self.imported => c.letters_hash(s),
            _ => None,
        }
    }

    /// What tells whether the texts stored as one all hold the letters `sought`, where a language says which are ([`Collation::spellings`]).
    pub fn spellings(&self, sought: &[char]) -> Option<Spellings> {
        match self.identity {
            TextIdentity::Collation(c) if !self.imported => c.spellings(sought),
            _ => None,
        }
    }

    /// Whether values canonical for `self` are canonical for `other` too: the same identity, and
    /// import trimming already done when `other` asks for it.
    pub(crate) fn covers(&self, other: &TextStorage) -> bool {
        self.identity == other.identity && (self.imported || !other.imported)
    }

    /// [`TextStorage::canonicalize`] of a column's distinct values, `None` when it would return
    /// them as they are: no text is copied before one is known to change.
    pub(crate) fn changed(&self, distinct: &[CellValue]) -> Option<Vec<CellValue>> {
        self.changed_in(distinct)
    }

    /// Whether the texts of `texts` are surely as many values, each stored as it is; `false`: two may be one.
    pub fn tells_apart(&self, texts: &TextPool) -> bool {
        self.changed_pool(texts).is_none()
    }

    /// [`TextStorage::tells_apart`] of the distinct texts among `values`.
    pub fn tells_cells_apart(&self, values: &[CellValue]) -> bool {
        self.changed(values).is_none()
    }

    /// [`TextStorage::changed`] of the texts of a pool, the blank first. Texts known to be apart whatever the
    /// case of their letters, and to be stored whole, are not read.
    pub(crate) fn changed_pool(&self, texts: &TextPool) -> Option<Vec<CellValue>> {
        let by_case = matches!(self.identity, TextIdentity::Exact | TextIdentity::AsciiCase);
        if by_case && texts.is_apart() && !(self.imported && texts.is_odd()) {
            return None;
        }
        self.changed_in(texts)
    }

    fn changed_in<V: Values + ?Sized>(&self, distinct: &V) -> Option<Vec<CellValue>> {
        let by = std::hash::RandomState::new();
        let keyed = |s: &str, bytes: &mut Vec<u8>| self.key_hash(s, &by, bytes);
        // the usual column first, of texts stored as they are and apart: equal hashes prove nothing, so
        // where case alone counts a quick one does
        let ascii = self.identity == TextIdentity::AsciiCase;
        // (in a language too, texts of letters that tell by themselves: no key is made of them)
        let by_letters = match self.identity {
            TextIdentity::Collation(c) => self.letters(distinct, &c),
            _ => None,
        };
        let quick = by_letters.is_some();
        let (mut hashes, kept) = if let Some(told) = by_letters {
            told
        } else if ascii {
            self.hashes(distinct, |s, _| ascii_case_hash(s.as_bytes()))
        } else {
            self.hashes(distinct, keyed)
        };
        if kept && all_apart(distinct, &hashes) {
            return None;
        }
        if ascii || quick {
            hashes = self.hashes(distinct, keyed).0;
        }
        let mut changed = !kept;
        // The values equal to one before them, and the first one they equal: each thread looks at the
        // hashes of one remainder.
        let parts = parts_of(distinct.count());
        let repeated = on_threads(parts, |p| self.repeated(distinct, &hashes, (p, parts)));
        let mut same_as: Vec<usize> = (0..distinct.count()).collect();
        for (i, first) in repeated.into_iter().flatten() {
            changed = true;
            if let Some(s) = same_as.get_mut(i) {
                *s = first;
            }
        }
        changed.then(|| {
            same_as
                .iter()
                .map(|&i| match distinct.text(i) {
                    Some(s) => CellValue::Text(self.stored(s).into_owned()),
                    None => distinct.cell(i),
                })
                .collect()
        })
    }

    /// [`TextStorage::hashes`] by [`Collation::letters_hash`]; `None`: some text has none.
    fn letters<V: Values + ?Sized>(&self, distinct: &V, c: &Collation) -> Option<(Vec<u64>, bool)> {
        let lost = AtomicBool::new(false);
        let made = self.hashes(distinct, |s, _| {
            // (once one has none, the others are not read)
            if lost.load(Relaxed) {
                return 0;
            }
            c.letters_hash(s).unwrap_or_else(|| {
                lost.store(true, Relaxed);
                0
            })
        });
        (!lost.into_inner()).then_some(made)
    }

    /// `hash` of each text of `distinct` (0 of another value), given room to work in, and whether they
    /// are all stored as they are.
    fn hashes<V: Values + ?Sized>(
        &self,
        distinct: &V,
        hash: impl Fn(&str, &mut Vec<u8>) -> u64 + Sync,
    ) -> (Vec<u64>, bool) {
        let done = on_threads(distinct.count().div_ceil(KEYED), |b| {
            let from = b.saturating_mul(KEYED);
            let (mut kept, mut bytes) = (true, Vec::new());
            let of = |code| match distinct.text(code) {
                Some(s) => {
                    kept &= self.stored(s).len() == s.len();
                    hash(s, &mut bytes)
                }
                None => 0,
            };
            let codes = from..from.saturating_add(KEYED).min(distinct.count());
            let hashes: Vec<u64> = codes.map(of).collect();
            (hashes, kept)
        });
        let kept = done.iter().all(|(_, kept)| *kept);
        (done.into_iter().flat_map(|(h, _)| h).collect(), kept)
    }

    /// Among the texts of `distinct` whose hash (`hashes`) has the remainder `part.0` by `part.1`, those
    /// stored as one before them, each with the first such one.
    fn repeated<V: Values + ?Sized>(
        &self,
        distinct: &V,
        hashes: &[u64],
        part: (usize, usize),
    ) -> Vec<(usize, usize)> {
        // (the hashes are shared out evenly: room for a little more than a share)
        let share = distinct.count() / part.1.max(1);
        let mut first: HashMap<u64, usize, BuildHasherDefault<Prehashed>> =
            HashMap::with_capacity_and_hasher(share + share / 32, BuildHasherDefault::default());
        // the texts whose hash is another's and whose key is not
        let mut others: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for (i, &h) in hashes.iter().enumerate() {
            if !in_part(h, part) {
                continue;
            }
            let Some(s) = distinct.text(i) else {
                continue;
            };
            let same = |j: usize| distinct.text(j).is_some_and(|t| self.equivalent(t, s));
            match first.entry(h) {
                Entry::Vacant(e) => {
                    e.insert(i);
                }
                Entry::Occupied(e) if same(*e.get()) => out.push((i, *e.get())),
                Entry::Occupied(_) => match others.iter().find(|j| same(**j)) {
                    Some(&j) => out.push((i, j)),
                    None => others.push(i),
                },
            }
        }
        out
    }

    /// A hash equal for two texts with the same [`Self::equivalence_key`], which is not made: threads
    /// that each make lists for every text wait for one another in the allocator. `bytes`: room to
    /// work in.
    fn key_hash(&self, s: &str, by: &std::hash::RandomState, bytes: &mut Vec<u8>) -> u64 {
        use std::hash::{BuildHasher as _, Hasher as _};
        let stored = self.stored(s);
        match self.identity {
            TextIdentity::Exact => by.hash_one(&*stored),
            TextIdentity::AsciiCase => {
                let mut h = by.build_hasher();
                let mut part = [0u8; 64];
                for bytes in stored.as_bytes().chunks(part.len()) {
                    if let Some(part) = part.get_mut(..bytes.len()) {
                        part.copy_from_slice(bytes);
                        part.make_ascii_lowercase();
                        h.write(part);
                    }
                }
                h.finish()
            }
            TextIdentity::Collation(c) => {
                // the key's two parts: the weights, as their bytes, and the length in UTF-16
                bytes.clear();
                c.sort_bytes(&stored, bytes);
                by.hash_one((&*bytes, stored.encode_utf16().count()))
            }
        }
    }

    /// The values as the engine stores them: every text replaced by the stored form of the first
    /// equivalent text of the column. Other values are unchanged.
    pub fn canonicalize(&self, values: &[CellValue]) -> Vec<CellValue> {
        self.canonicalize_by(values, || ())
    }

    /// [`TextStorage::canonicalize`]; `each` is called for every value: what may stop a long column.
    pub fn canonicalize_by(&self, values: &[CellValue], each: impl Fn()) -> Vec<CellValue> {
        let mut first: HashMap<EquivalenceKey, String> = HashMap::new();
        // Exact text → stored text, so repeated values are keyed once.
        let mut seen: HashMap<&str, String> = HashMap::new();
        values
            .iter()
            .inspect(|_| each())
            .map(|v| match v {
                CellValue::Text(s) => {
                    if let Some(c) = seen.get(s.as_str()) {
                        return CellValue::Text(c.clone());
                    }
                    let key = self.equivalence_key(s);
                    let c = first
                        .entry(key)
                        .or_insert_with(|| self.stored(s).into_owned())
                        .clone();
                    seen.insert(s.as_str(), c.clone());
                    CellValue::Text(c)
                }
                other => other.clone(),
            })
            .collect()
    }
}

/// The shares the hashes of `n` values are looked at by.
fn parts_of(n: usize) -> usize {
    if n > KEYED { PARTS } else { 1 }
}

/// Whether `h` is of the share `part.0` of `part.1`.
fn in_part(h: u64, part: (usize, usize)) -> bool {
    (h >> 32) as usize % part.1.max(1) == part.0
}

/// Whether the hashes of the texts of `distinct` all differ: the texts are then apart. `false` may also
/// be two texts of one hash.
fn all_apart<V: Values + ?Sized>(distinct: &V, hashes: &[u64]) -> bool {
    let parts = parts_of(hashes.len());
    let apart = on_threads(parts, |p| {
        let mut own: Vec<u64> = Vec::with_capacity(hashes.len() / parts + KEYED);
        for (i, &h) in hashes.iter().enumerate() {
            if in_part(h, (p, parts)) && distinct.text(i).is_some() {
                own.push(h);
            }
        }
        own.sort_unstable();
        own.windows(2).all(|w| w.first() != w.last())
    });
    apart.into_iter().all(|a| a)
}

/// A hash equal for texts equal up to the case of ASCII letters, eight bytes at a time. Texts of one hash
/// are easy to make: it only tells texts apart, never finds one in a table.
fn ascii_case_hash(text: &[u8]) -> u64 {
    let mix = |h: u64, w: u64| {
        let h = (h ^ ascii_lowered(w)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        h ^ (h >> 32)
    };
    let (words, rest) = text.as_chunks::<8>();
    let h = words
        .iter()
        .fold(text.len() as u64, |h, w| mix(h, u64::from_le_bytes(*w)));
    let last = rest.iter().fold(0u64, |w, &b| (w << 8) | u64::from(b));
    mix(h, last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(values: &[Option<&str>]) -> Vec<CellValue> {
        values
            .iter()
            .map(|v| v.map_or(crate::CellValue::Null, |s| crate::CellValue::Text(s.into())))
            .collect()
    }

    /// A text taken as it is because of its bytes is one nothing is removed from.
    #[test]
    fn a_plain_text_is_stored_as_it_is() {
        let mut plain = 0;
        for c in (0u8..=0x7f).map(char::from).chain(['\u{a0}', 'é', '\u{ffff}']) {
            for s in [
                format!("{c}"),
                format!("a{c}"),
                format!("a{c}b"),
                format!("a long text {c}"),
            ] {
                let kept: String = s.chars().filter(|c| !removed_on_import(*c)).collect();
                let kept = kept.trim_end_matches(TRAILING_BLANKS);
                assert_eq!(TextStorage::for_culture("en-US", true).stored(&s), kept, "{s:?}");
                plain += usize::from(is_kept_whole(s.as_bytes()));
            }
        }
        assert!(plain > 300, "{plain}");
    }

    /// The texts of a language are told apart, by their letters or by their keys, as those that are one say one by one: drawn in
    /// nine languages.
    #[test]
    fn the_texts_of_a_language_are_told_apart_as_their_keys_do() {
        let mut x = 23u64;
        let mut next = |n: usize| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as usize % n
        };
        let letters = [
            &["a", "A", "b", "B", "-", " ", "1"][..],
            &["é", "É", "e", "E", "œ", "Œ", "oe"],
            &["I", "i", "ı", "İ", "x"],
            &["ß", "ss", "ﬁ", "fi", "Ａ", "a"],
            &["ア", "ｱ", "あ", "Ω", "ω", "n"],
            &["s", "ş", "ș", "ŋ", "ń", "Ń"],
        ];
        let cultures = [
            "fr-FR", "de-DE", "es-ES", "it-IT", "pl-PL", "tr-TR", "ro-RO", "ja-JP", "da-DK",
        ];
        let (mut apart, mut same, mut quick) = (0, 0, 0);
        for round in 0..9_000 {
            let storage = TextStorage::for_culture(cultures[round % 9], false);
            let some = letters[next(letters.len())];
            let mut all: Vec<String> = (0..6)
                .map(|_| (0..1 + next(3)).map(|_| some[next(some.len())]).collect())
                .collect();
            all.sort();
            all.dedup();
            let cells: Vec<CellValue> = all.iter().map(|t| CellValue::Text(t.clone())).collect();
            let keys: std::collections::HashSet<_> = all.iter().map(|t| storage.equivalence_key(t)).collect();
            let want = keys.len() == all.len();
            assert_eq!(
                storage.tells_cells_apart(&cells),
                want,
                "{} {all:?}",
                cultures[round % 9]
            );
            apart += usize::from(want);
            same += usize::from(!want);
            if let TextIdentity::Collation(c) = storage.identity {
                quick += usize::from(storage.letters(&cells[..], &c).is_some());
            }
        }
        assert!(
            apart > 1_000 && same > 1_000 && quick > 1_000,
            "{apart} apart, {same} not, {quick} by their letters"
        );
    }

    /// The stored values Power BI Desktop 2.158 returned for our probe strings, loaded through
    /// Power Query (import) and as a calculated table.
    #[test]
    fn stored_text_follows_the_engine() {
        let input = texts(&[
            Some("y "),
            Some("Y"),
            Some("apple"),
            Some("APPLE "),
            Some("x\t"),
            Some("x\u{A0}"),
            Some("àb"),
            Some("Àb"),
            Some("Ω"),
            Some("ω"),
            Some("Ａb"),
            Some("Ab"),
            Some("   "),
            Some(""),
            None,
            Some("c\r\n\u{B}\u{C}"),
            Some("c\u{85}"),
            Some("z\u{3000}"),
            Some(" apple"),
            Some("é"),
            Some("e\u{301}"),
            Some("a\tb"),
            Some("a\u{B}b"),
            Some("c\u{1}x"),
            Some("\u{1}"),
            Some("a\u{FFFF}b\u{0}"),
            Some("c\u{7F}"),
            Some("k\t \r\n"),
        ]);
        let fr = TextStorage::for_culture("fr-FR", true);
        assert_eq!(
            fr.canonicalize(&input),
            texts(&[
                Some("y"),
                Some("y"),
                Some("apple"),
                Some("apple"),
                Some("x"),
                Some("x\u{A0}"),
                Some("àb"),
                Some("àb"),
                Some("Ω"),
                Some("Ω"),
                Some("Ａb"),
                Some("Ab"),
                Some(""),
                Some(""),
                None,
                Some("c"),
                Some("c\u{85}"),
                Some("z\u{3000}"),
                Some(" apple"),
                Some("é"),
                Some("e\u{301}"),
                Some("a\tb"),
                Some("Ab"),
                Some("cx"),
                Some(""),
                Some("Ab"),
                Some("c\u{7F}"),
                Some("k"),
            ])
        );
        // en-US: only ASCII case variants are one value.
        let us = TextStorage::for_culture("en-US", true);
        let out = us.canonicalize(&input);
        assert_eq!(out.get(7), Some(&crate::CellValue::Text("Àb".into())));
        assert_eq!(out.get(9), Some(&crate::CellValue::Text("ω".into())));
        assert_eq!(out.get(1), Some(&crate::CellValue::Text("y".into())));
        // Calculated (DAX) values keep their trailing blanks.
        let calc = TextStorage::for_culture("fr-FR", false);
        let out = calc.canonicalize(&input);
        assert_eq!(out.first(), Some(&crate::CellValue::Text("y ".into())));
        assert_eq!(out.get(1), Some(&crate::CellValue::Text("Y".into())));
        assert_eq!(out.get(4), Some(&crate::CellValue::Text("x\t".into())));
        assert!(TextStorage::exact().canonicalize(&input) == input);
        assert!(us.equivalent("ABC ", "abc"));
        assert!(!TextStorage::for_culture("en-US", false).equivalent("ABC ", "abc"));
    }
}

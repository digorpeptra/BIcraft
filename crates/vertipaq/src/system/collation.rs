//! The identity of a column's stored text values, and the collation (re-exported from
//! `bicraft-collation`) used to order attribute-hierarchy members and to match relationship keys.
//!
//! [`Collation`], [`Tailoring`], [`SortKey`] and [`EquivalenceKey`] live in `bicraft-collation`,
//! shared with the DAX evaluator; this module adds [`TextStorage`], which text values the engine
//! stores as one dictionary entry.

use std::collections::hash_map::{Entry, HashMap};
use std::hash::BuildHasherDefault;

use crate::coded::Prehashed;
use crate::encode::on_threads;

use bicraft_collation::TextIdentity;
pub use bicraft_collation::{Collation, EquivalenceKey, SortKey, Tailoring};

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

/// Whether nothing of `s` is removed on import, as its bytes tell at once for most texts: visible ASCII
/// characters and spaces, the last one no space.
fn is_plain(s: &str) -> bool {
    let b = s.as_bytes();
    b.last() != Some(&b' ') && b.iter().fold(true, |plain, c| plain & (0x20..0x7f).contains(c))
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
        if !self.imported || is_plain(s) {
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

    /// Whether values canonical for `self` are canonical for `other` too: the same identity, and
    /// import trimming already done when `other` asks for it.
    pub(crate) fn covers(&self, other: &TextStorage) -> bool {
        self.identity == other.identity && (self.imported || !other.imported)
    }

    /// [`TextStorage::canonicalize`] of a column's distinct values, `None` when it would return
    /// them as they are: no text is copied before one is known to change.
    pub(crate) fn changed(&self, distinct: &[crate::CellValue]) -> Option<Vec<crate::CellValue>> {
        use crate::CellValue;
        let by = std::hash::RandomState::new();
        let keyed = |s: &str, bytes: &mut Vec<u8>| self.key_hash(s, &by, bytes);
        // the usual column first, of texts stored as they are and apart: equal hashes prove nothing, so
        // where case alone counts a quick one does
        let ascii = self.identity == TextIdentity::AsciiCase;
        let (mut hashes, kept) = if ascii {
            self.hashes(distinct, |s, _| ascii_case_hash(s.as_bytes()))
        } else {
            self.hashes(distinct, keyed)
        };
        if kept && all_apart(distinct, &hashes) {
            return None;
        }
        if ascii {
            hashes = self.hashes(distinct, keyed).0;
        }
        let mut changed = !kept;
        // The values equal to one before them, and the first one they equal: each thread looks at the
        // hashes of one remainder.
        let parts = parts_of(distinct.len());
        let repeated = on_threads(parts, |p| self.repeated(distinct, &hashes, (p, parts)));
        let mut same_as: Vec<usize> = (0..distinct.len()).collect();
        for (i, first) in repeated.into_iter().flatten() {
            changed = true;
            if let Some(s) = same_as.get_mut(i) {
                *s = first;
            }
        }
        changed.then(|| {
            same_as
                .iter()
                .map(|&i| match distinct.get(i) {
                    Some(CellValue::Text(s)) => CellValue::Text(self.stored(s).into_owned()),
                    Some(v) => v.clone(),
                    None => CellValue::Null,
                })
                .collect()
        })
    }

    /// `hash` of each text of `distinct` (0 of another value), given room to work in, and whether they
    /// are all stored as they are.
    fn hashes(
        &self,
        distinct: &[crate::CellValue],
        hash: impl Fn(&str, &mut Vec<u8>) -> u64 + Sync,
    ) -> (Vec<u64>, bool) {
        let done = on_threads(distinct.len().div_ceil(KEYED), |b| {
            let from = b.saturating_mul(KEYED);
            let values = distinct.get(from..from.saturating_add(KEYED).min(distinct.len()));
            let (mut kept, mut bytes) = (true, Vec::new());
            let of = |v: &crate::CellValue| match v {
                crate::CellValue::Text(s) => {
                    kept &= self.stored(s).len() == s.len();
                    hash(s, &mut bytes)
                }
                _ => 0,
            };
            let hashes: Vec<u64> = values.unwrap_or_default().iter().map(of).collect();
            (hashes, kept)
        });
        let kept = done.iter().all(|(_, kept)| *kept);
        (done.into_iter().flat_map(|(h, _)| h).collect(), kept)
    }

    /// Among the texts of `distinct` whose hash (`hashes`) has the remainder `part.0` by `part.1`, those
    /// stored as one before them, each with the first such one.
    fn repeated(
        &self,
        distinct: &[crate::CellValue],
        hashes: &[u64],
        part: (usize, usize),
    ) -> Vec<(usize, usize)> {
        use crate::CellValue;
        // (the hashes are shared out evenly: room for a little more than a share)
        let share = distinct.len() / part.1.max(1);
        let mut first: HashMap<u64, usize, BuildHasherDefault<Prehashed>> =
            HashMap::with_capacity_and_hasher(share + share / 32, BuildHasherDefault::default());
        // the texts whose hash is another's and whose key is not
        let mut others: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for (i, &h) in hashes.iter().enumerate() {
            if !in_part(h, part) {
                continue;
            }
            let Some(CellValue::Text(s)) = distinct.get(i) else {
                continue;
            };
            let same = |j: usize| match distinct.get(j) {
                Some(CellValue::Text(t)) => self.equivalent(t, s),
                _ => false,
            };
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
    pub fn canonicalize(&self, values: &[crate::CellValue]) -> Vec<crate::CellValue> {
        use crate::CellValue;
        let mut first: HashMap<EquivalenceKey, String> = HashMap::new();
        // Exact text → stored text, so repeated values are keyed once.
        let mut seen: HashMap<&str, String> = HashMap::new();
        values
            .iter()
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
fn all_apart(distinct: &[crate::CellValue], hashes: &[u64]) -> bool {
    let parts = parts_of(hashes.len());
    let apart = on_threads(parts, |p| {
        let mut own: Vec<u64> = Vec::with_capacity(hashes.len() / parts + KEYED);
        for (i, &h) in hashes.iter().enumerate() {
            if in_part(h, (p, parts)) && matches!(distinct.get(i), Some(crate::CellValue::Text(_))) {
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
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x80 * LOW;
    let mix = |h: u64, w: u64| {
        // the bytes from A to Z, without a carry from one byte into the next
        let low = w & !HIGH;
        let from_a = low.wrapping_add((0x80 - 0x41) * LOW);
        let past_z = low.wrapping_add((0x80 - 0x5b) * LOW);
        let w = w | ((from_a & !past_z & !w & HIGH) >> 2);
        let h = (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15);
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

    fn texts(values: &[Option<&str>]) -> Vec<crate::CellValue> {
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
                plain += usize::from(is_plain(&s));
            }
        }
        assert!(plain > 300, "{plain}");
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

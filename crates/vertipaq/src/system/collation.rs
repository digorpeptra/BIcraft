//! The identity of a column's stored text values, and the collation (re-exported from
//! `bicraft-collation`) used to order attribute-hierarchy members and to match relationship keys.
//!
//! [`Collation`], [`Tailoring`], [`SortKey`] and [`EquivalenceKey`] live in `bicraft-collation`,
//! shared with the DAX evaluator; this module adds [`TextStorage`], which text values the engine
//! stores as one dictionary entry.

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

/// Which text values of a column the engine stores as one dictionary entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identity {
    /// Only identical strings.
    Exact,
    /// Strings equal up to the case of ASCII letters (en-US).
    AsciiCase,
    /// Strings equivalent under a collation ([`Collation::equivalent`]).
    Collation(Collation),
}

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
    identity: Identity,
    imported: bool,
}

impl TextStorage {
    /// The storage of a column of a model whose culture is `culture` (e.g. `en-US`, `fr-FR`);
    /// `imported`: the column's values come from an import partition (not from DAX).
    pub fn for_culture(culture: &str, imported: bool) -> TextStorage {
        let identity = if culture.trim().eq_ignore_ascii_case("en-US") {
            Identity::AsciiCase
        } else {
            Identity::Collation(Collation::for_culture(culture))
        };
        TextStorage { identity, imported }
    }

    /// Every distinct string is its own value, stored as given.
    pub fn exact() -> TextStorage {
        TextStorage {
            identity: Identity::Exact,
            imported: false,
        }
    }

    /// The text the engine keeps of `s`: for imported values, without the characters XML does
    /// not allow and without trailing blanks.
    pub fn stored<'a>(&self, s: &'a str) -> std::borrow::Cow<'a, str> {
        use std::borrow::Cow;
        if !self.imported {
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
        let stored = self.stored(s);
        let s: &str = &stored;
        match self.identity {
            Identity::Exact => EquivalenceKey::Ordinal(s.encode_utf16().collect()),
            Identity::AsciiCase => EquivalenceKey::Ordinal(
                s.encode_utf16()
                    .map(|u| match u8::try_from(u) {
                        Ok(b) if b.is_ascii_uppercase() => u16::from(b.to_ascii_lowercase()),
                        _ => u,
                    })
                    .collect(),
            ),
            Identity::Collation(c) => c.equivalence_key(s),
        }
    }

    /// True when the engine stores `a` and `b` as one value.
    pub fn equivalent(&self, a: &str, b: &str) -> bool {
        self.equivalence_key(a) == self.equivalence_key(b)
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
        use std::collections::hash_map::{Entry, HashMap};
        // The first value of each key; for each value, the first one it equals.
        let mut first: HashMap<EquivalenceKey, usize> = HashMap::new();
        let mut same_as: Vec<usize> = Vec::with_capacity(distinct.len());
        let mut changed = false;
        for (i, v) in distinct.iter().enumerate() {
            let CellValue::Text(s) = v else {
                same_as.push(i);
                continue;
            };
            changed |= self.stored(s).len() != s.len();
            same_as.push(match first.entry(self.equivalence_key(s)) {
                Entry::Vacant(e) => *e.insert(i),
                Entry::Occupied(e) => {
                    changed = true;
                    *e.get()
                }
            });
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

    /// The values as the engine stores them: every text replaced by the stored form of the first
    /// equivalent text of the column. Other values are unchanged.
    pub fn canonicalize(&self, values: &[crate::CellValue]) -> Vec<crate::CellValue> {
        use crate::CellValue;
        use std::collections::HashMap;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(values: &[Option<&str>]) -> Vec<crate::CellValue> {
        values
            .iter()
            .map(|v| v.map_or(crate::CellValue::Null, |s| crate::CellValue::Text(s.into())))
            .collect()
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

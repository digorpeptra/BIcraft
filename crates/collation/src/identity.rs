//! Which texts of a column the engine takes for one value, in a model's language.
//! Role: match text (desktop-compatible)
//!
//! What was observed on Power BI Desktop is in `docs/formats/vertipaq-system-tables.md` §5: in
//! en-US, texts equal up to the case of ASCII letters; in other cultures, texts equivalent under
//! the culture's collation. `bicraft-vertipaq` stores columns by it, the renderer and the app
//! find a selected or coloured value by it (`docs/dev/text-order.md`).

use crate::{Collation, EquivalenceKey};

/// Which text values of a column the engine stores as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextIdentity {
    /// Only identical strings.
    Exact,
    /// Strings equal up to the case of ASCII letters (en-US).
    AsciiCase,
    /// Strings equivalent under a collation ([`Collation::equivalent`]).
    Collation(Collation),
}

impl Default for TextIdentity {
    /// That of a model without a language, en-US's.
    fn default() -> Self {
        TextIdentity::AsciiCase
    }
}

impl TextIdentity {
    /// The identity of the texts of a model whose culture is `culture`; none is en-US.
    pub fn for_culture(culture: Option<&str>) -> TextIdentity {
        match culture.map(str::trim) {
            None => TextIdentity::AsciiCase,
            Some(c) if c.eq_ignore_ascii_case("en-US") => TextIdentity::AsciiCase,
            Some(c) => TextIdentity::Collation(Collation::for_culture(c)),
        }
    }

    /// A key equal for two strings exactly when they are one value.
    pub fn key(&self, s: &str) -> EquivalenceKey {
        match self {
            TextIdentity::Exact => EquivalenceKey::Ordinal(s.encode_utf16().collect()),
            // (as many code units as bytes: one allocation, no decoding)
            TextIdentity::AsciiCase if s.is_ascii() => {
                EquivalenceKey::Ordinal(s.bytes().map(|b| u16::from(b.to_ascii_lowercase())).collect())
            }
            TextIdentity::AsciiCase => EquivalenceKey::Ordinal(
                s.encode_utf16()
                    .map(|u| match u8::try_from(u) {
                        Ok(b) if b.is_ascii_uppercase() => u16::from(b.to_ascii_lowercase()),
                        _ => u,
                    })
                    .collect(),
            ),
            TextIdentity::Collation(c) => c.equivalence_key(s),
        }
    }

    /// True when `a` and `b` are one value.
    pub fn same(&self, a: &str, b: &str) -> bool {
        a == b
            || match self {
                TextIdentity::Exact => false,
                TextIdentity::AsciiCase => a.eq_ignore_ascii_case(b),
                TextIdentity::Collation(_) => self.key(a) == self.key(b),
            }
    }
}

//! What the disks of Windows, Linux and macOS make of a file name: which names are one file on any of
//! the three ([`key`]), and which characters one of them refuses ([`refused`]). A project made on one
//! system opens on the others, so whatever is named after an object goes by these on every system.
//!
//! macOS compares names by their case folding, without regard to normalisation, and creates no name
//! with an unassigned code point (Apple, "Apple File System Guide", FAQ). Windows and Linux tell
//! apart more names than that.
//!
//! Role: compare path

use std::borrow::Cow;

use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_properties::CodePointMapData;
use icu_properties::props::GeneralCategory;

/// Equal for two names (or paths) that one of the three systems takes for one file: they differ by
/// letter case (`STRASSE`, `straße`) or by how accents are written (`é`, `e` and an accent) alone.
/// Not to be shown, nor written.
pub fn key(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let nfd = DecomposingNormalizerBorrowed::new_nfd();
    let folded: String = nfd.normalize(name).chars().flat_map(fold).collect();
    match nfd.normalize(&folded) {
        Cow::Borrowed(_) => folded,
        Cow::Owned(key) => key,
    }
}

/// The full case folding of `c` (Unicode Standard, section 3.13): what is left of it once in lower,
/// upper, then lower case. The dotless `ı` folds to itself, though its upper case is `I`.
fn fold(c: char) -> impl Iterator<Item = char> {
    let dotless = (c == 'ı').then_some(c);
    let others = (c != 'ı').then_some(c);
    dotless.into_iter().chain(
        others
            .into_iter()
            .flat_map(char::to_lowercase)
            .flat_map(char::to_uppercase)
            .flat_map(char::to_lowercase),
    )
}

/// Whether a disk refuses `c` in a name: what Windows reserves (`< > : " / \ | ? *`), control
/// characters, and code points Unicode has given no character, U+FFFF among them.
pub fn refused(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() || unassigned(c)
}

/// Whether Unicode has given `c` no character (yet, or ever: U+FFFF).
pub fn unassigned(c: char) -> bool {
    !c.is_ascii() && CodePointMapData::<GeneralCategory>::new().get(c) == GeneralCategory::Unassigned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_one_file_have_one_key() {
        for (a, b) in [
            ("Sales", "SALES"),
            ("stra\u{df}e", "STRASSE"),
            ("\u{1e9e}", "ss"),
            ("\u{e9}t\u{e9}", "E\u{301}TE\u{301}"),
            // the marks in another order
            ("a\u{323}\u{302}", "\u{1ead}"),
            ("\u{3a3}\u{391}\u{3a3}", "\u{3c3}\u{3b1}\u{3c2}"),
            ("\u{fb01}n", "FIN"),
            ("\u{212a}", "k"),
            ("\u{ac00}", "\u{1100}\u{1161}"),
            ("\u{1fb3}", "\u{391}\u{3b9}"),
        ] {
            assert_eq!(key(a), key(b), "{a} {b}");
        }
        for (a, b) in [
            ("\u{e9}t\u{e9}", "ete"),
            ("\u{131}", "i"),
            ("\u{130}", "i"),
            ("a\u{200b}", "a"),
            ("a\u{a0}b", "a b"),
            ("\u{65e5}", "\u{672c}"),
        ] {
            assert_ne!(key(a), key(b), "{a} {b}");
        }
    }

    #[test]
    fn characters_no_disk_or_not_every_disk_takes_are_refused() {
        for c in [
            'a',
            ' ',
            '%',
            '\u{e9}',
            '\u{65e5}',
            '\u{1f4c8}',
            '\u{1f970}',
            '\u{200d}',
            '\u{e000}',
        ] {
            assert!(!refused(c), "{c:?}");
        }
        for c in [
            '/',
            ':',
            '\t',
            '\u{85}',
            '\u{ffff}',
            '\u{fdd0}',
            '\u{1fffe}',
            '\u{378}',
        ] {
            assert!(refused(c), "{c:?}");
        }
    }
}

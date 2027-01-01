//! A text as a search reads it ([`searched`]): a reader types a name without its accents or its vowel marks,
//! in small letters, and finds it.
//!
//! Role: sanitize text
//!
//! Only searches read texts so. What is chosen, compared or stored is the text itself. The visual that Power BI
//! draws with BIcraft's code does the same (`searched` of `crates/engine/src/table_pack/slicer.ts`).

use icu_normalizer::DecomposingNormalizerBorrowed;

/// `text` in small letters, without the marks over and under its letters: the accents of Latin, Greek and
/// Cyrillic letters, the vowel marks of Hebrew and Arabic. The forms of the Arabic alef are one letter, and the
/// Latin letters that no mark makes (`ł`, `ø`, `đ`, `ı`, `æ`, `œ`, `ß`) are those one types for them.
///
/// The marks of other scripts stay: they make another letter (`か`, `が`) or are its vowel.
pub fn searched(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let small = text.to_lowercase();
    let nfd = DecomposingNormalizerBorrowed::new_nfd();
    let apart = nfd.normalize(&small);
    let mut out = String::with_capacity(apart.len());
    for c in apart.chars().filter(|c| !is_mark(*c)) {
        match c {
            'ł' => out.push('l'),
            'ø' => out.push('o'),
            'đ' => out.push('d'),
            'ı' => out.push('i'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            // alef wasla; the others are an alef and a mark
            '\u{671}' => out.push('\u{627}'),
            _ => out.push(c),
        }
    }
    out
}

/// Whether `c` is a mark that a search leaves out, or the stroke that only lengthens an Arabic word.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{300}'..='\u{36f}'
        // Hebrew points and accents, not its punctuation (maqaf, paseq, sof pasuq)
        | '\u{591}'..='\u{5bd}' | '\u{5bf}' | '\u{5c1}' | '\u{5c2}' | '\u{5c4}' | '\u{5c5}' | '\u{5c7}'
        // Arabic
        | '\u{610}'..='\u{61a}' | '\u{640}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6dc}'
        | '\u{6df}'..='\u{6e4}' | '\u{6e7}' | '\u{6e8}' | '\u{6ea}'..='\u{6ed}')
}

#[cfg(test)]
mod tests {
    use super::searched;

    #[test]
    fn a_name_is_found_as_it_is_typed_without_its_marks() {
        for (name, typed) in [
            ("Évreux", "evreux"),
            ("Ñandú", "nandu"),
            ("Łódź", "lodz"),
            ("Übergröße", "ubergrosse"),
            ("İstanbul", "istanbul"),
            ("Ελλάδα", "ελλαδα"),
            ("Королёв", "королев"),
            // vowel marks, and the forms of alef
            (
                "\u{645}\u{64e}\u{62f}\u{631}\u{64e}\u{633}\u{629}",
                "\u{645}\u{62f}\u{631}\u{633}\u{629}",
            ),
            ("\u{623}\u{62d}\u{645}\u{62f}", "\u{627}\u{62d}\u{645}\u{62f}"),
            (
                "\u{5e9}\u{5b8}\u{5dc}\u{5d5}\u{5b9}\u{5dd}",
                "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
            ),
        ] {
            assert_eq!(searched(name), typed, "{name}");
            assert!(searched(name).contains(&searched(typed)), "{name}");
        }
        // typed with its accents too
        assert_eq!(searched("évreux"), searched("EVREUX"));
    }

    #[test]
    fn a_mark_that_makes_another_letter_stays() {
        assert_ne!(searched("\u{304c}"), searched("\u{304b}"));
        assert_ne!(searched("\u{915}\u{941}"), searched("\u{915}"));
        // whichever way it is written
        assert_eq!(searched("\u{304c}"), searched("\u{304b}\u{3099}"));
    }
}

//! Which plural form a whole number takes in a language, after the Unicode CLDR's published
//! cardinal rules (<https://www.unicode.org/cldr/charts/latest/supplemental/language_plural_rules.html>),
//! for the languages a catalogue may be written in. `cargo xtask lang` compiles this file too, to
//! know the forms a file needs.
//!
//! Role: infer language

/// The forms of `lang` (a primary subtag, `pt`), in CLDR's order; the last is `other`.
pub fn forms(lang: &str) -> &'static [&'static str] {
    match lang {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" => &["other"],
        "fr" | "es" | "it" | "pt" | "ca" => &["one", "many", "other"],
        "ar" => &["zero", "one", "two", "few", "many", "other"],
        "he" => &["one", "two", "other"],
        "ru" | "uk" | "be" | "pl" => &["one", "few", "many", "other"],
        "cs" | "sk" | "hr" | "sr" | "bs" | "ro" => &["one", "few", "other"],
        _ => &["one", "other"],
    }
}

/// The form `n` takes in `lang`, one of [`forms`].
pub fn form(lang: &str, n: u64) -> &'static str {
    let (tens, hundreds) = (n % 10, n % 100);
    let teen = (11..=14).contains(&hundreds);
    let slavic_few = (2..=4).contains(&tens) && !teen;
    match lang {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" => "other",
        "fr" | "pt" if n < 2 => "one",
        "es" | "it" | "ca" if n == 1 => "one",
        "fr" | "es" | "it" | "pt" | "ca" if n != 0 && n.is_multiple_of(1_000_000) => "many",
        "fr" | "es" | "it" | "pt" | "ca" => "other",
        "ar" => match (n, hundreds) {
            (0, _) => "zero",
            (1, _) => "one",
            (2, _) => "two",
            (_, 3..=10) => "few",
            (_, 11..=99) => "many",
            _ => "other",
        },
        "he" if n == 2 => "two",
        "ru" | "uk" | "be" | "hr" | "sr" | "bs" if tens == 1 && hundreds != 11 => "one",
        "ru" | "uk" | "be" | "hr" | "sr" | "bs" if slavic_few => "few",
        "ru" | "uk" | "be" => "many",
        "hr" | "sr" | "bs" => "other",
        "pl" if n != 1 => {
            if slavic_few {
                "few"
            } else {
                "many"
            }
        }
        "cs" | "sk" if (2..=4).contains(&n) => "few",
        "ro" if n == 0 || (n != 1 && (1..=19).contains(&hundreds)) => "few",
        _ if n == 1 => "one",
        _ => "other",
    }
}

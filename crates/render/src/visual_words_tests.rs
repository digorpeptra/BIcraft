use std::collections::BTreeSet;

use super::*;

/// The `{0}`, `{1}`… of a phrase.
fn placeholders(s: &str) -> BTreeSet<&str> {
    s.split('{')
        .skip(1)
        .filter_map(|p| p.split_once('}').map(|(n, _)| n))
        .collect()
}

/// No file gives a phrase twice: the reader keeps the last one without a word, and a merge of two
/// branches that add the same phrase leaves both.
#[test]
fn no_phrase_is_written_twice() {
    for (l, _, text) in LANGS {
        let mut seen = BTreeSet::new();
        for key in text.lines().filter_map(|x| x.trim().split_once("\": ")) {
            assert!(seen.insert(key.0), "{l}: {}", key.0);
        }
    }
}

/// Every phrase is in every language, none empty, and keeps its placeholders and the spaces at
/// its ends.
#[test]
fn every_language_has_every_phrase() {
    let mut keys: BTreeSet<&str> = BTreeSet::new();
    for (l, _, text) in LANGS {
        let p: Phrases = serde_json::from_str(text).unwrap_or_else(|e| panic!("{l}: {e}"));
        assert_eq!(p.is_empty(), l == "en", "{l}");
        keys.extend(phrases(l).into_iter().flatten().map(|(k, _)| k.as_str()));
    }
    let mut errors = Vec::new();
    for (l, _) in languages().filter(|(l, _)| *l != "en") {
        for k in &keys {
            match phrases(l).and_then(|p| p.get(*k)) {
                None => errors.push(format!("{l}: no `{k}`")),
                Some(t) if t.trim().is_empty() => errors.push(format!("{l}: `{k}` is empty")),
                Some(t) if placeholders(t) != placeholders(k) => {
                    errors.push(format!("{l}: `{k}` and `{t}` do not hold the same places"));
                }
                Some(t) if t.trim() != t => errors.push(format!("{l}: `{t}` has a space at an end")),
                Some(_) => {}
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

#[test]
fn a_tag_gives_its_language() {
    for (tag, lang) in [
        ("fr", "fr"),
        ("fr-FR", "fr"),
        ("fr-SN", "fr"),
        ("DE_at", "de+de-AT"),
        ("pt-PT", "pt+pt-PT"),
        ("zh-Hans", "zh"),
        ("zh-CN", "zh"),
        ("zh-TW", "en"),
        ("zh-Hant-HK", "en"),
        ("frr", "en"),
        ("it-IT", "en"),
        ("", "en"),
    ] {
        assert_eq!(lang_of(tag), lang, "{tag}");
    }
}

/// A region writes the words of its language and its own marks, names and dates.
#[test]
fn a_region_keeps_its_own_marks() {
    for (tag, words, number) in [
        ("es-MX", "es", "1,234.5"),
        ("pt-PT", "pt", "1234,5"),
        ("en-GB", "en", "1,234.5"),
        ("de-CH", "de", "1'234.5"),
    ] {
        assert_eq!(word(tag, "(Blank)"), word(words, "(Blank)"), "{tag}");
        assert_eq!(local_marks("1,234.5", tag), number, "{tag}");
        assert_eq!(lang_of(lang_of(tag)), lang_of(tag));
    }
    // the day comes first in Britain
    let day = |tag: &str| month_with(tag, 3, 5, false);
    assert_eq!((day("en-GB"), day("en-US")), ("5 Mar".into(), "Mar 5".into()));
}

/// A phrase of the format pane comes from the catalogue by its English and its French: two meanings of one
/// English word stay apart, and a numbered name keeps its number.
#[test]
fn a_format_panes_phrase_is_found_by_its_meaning() {
    for l in ["de", "es", "pt-PT", "ja", "zh-Hans"] {
        for (key, fr) in super::phrases("fr").unwrap() {
            if key.contains(['{', '|']) {
                continue;
            }
            assert_eq!(
                super::translated(l, key, fr).as_ref(),
                super::phrases(l).unwrap().get(key),
                "{l} {key}"
            );
        }
        for (key, fr) in super::phrases("fr")
            .unwrap()
            .iter()
            .filter(|(k, _)| k.contains('|'))
        {
            let given = super::translated(l, super::english(key), fr);
            let meant = super::phrases(l)
                .unwrap()
                .iter()
                .filter(|(k, _)| super::english(k) == super::english(key));
            assert!(
                meant.map(|(_, t)| Some(t.clone())).any(|t| t == given),
                "{l} {key} {given:?}"
            );
        }
        assert_ne!(
            super::translated(l, "Series 12", "Série 12"),
            Some("Series 12".into())
        );
    }
    assert_eq!(super::translated("de", "no such phrase", ""), None);
}

#[test]
fn a_phrase_is_filled_and_falls_back_to_english() {
    assert_eq!(word("it", "Range|axis"), "Range");
    assert_eq!(word("de", "not a phrase"), "not a phrase");
    assert_eq!(filled("{0} {1} {0} {2} {", &["{1}", "b"]), "{1} b {1} {2} {");
    assert_eq!(display_name("fr", "Series 12").as_deref(), Some("Série 12"));
    assert_eq!(display_name("fr", "Unknown 12"), None);
}

/// The marks of each culture: the digits stay, Spanish groups from five of them.
#[test]
fn numbers_take_the_culture_marks() {
    for (lang, small, large) in [
        ("en", "1,234.5", "-12,345,678.9"),
        ("fr", "1\u{a0}234,5", "-12\u{a0}345\u{a0}678,9"),
        ("de", "1.234,5", "-12.345.678,9"),
        ("es", "1234,5", "-12.345.678,9"),
        ("pt", "1.234,5", "-12.345.678,9"),
        ("ja", "1,234.5", "-12,345,678.9"),
        ("zh", "1,234.5", "-12,345,678.9"),
    ] {
        assert_eq!(local_marks("1,234.5", lang), small, "{lang}");
        assert_eq!(local_marks("-12,345,678.9", lang), large, "{lang}");
    }
    assert_eq!(local_marks("1,234,567", "es"), "1.234.567");
    assert_eq!(month_with("ja", 3, 2024, true), "2024年3月");
    assert_eq!(month_with("de", 3, 5, false), "5. Mrz");
}

/// A server's reader reads the words in their language and the numbers in the report's culture, once the
/// two are together and through every function that takes a language.
#[test]
fn a_readers_words_go_with_the_reports_numbers() {
    let both = super::reader_lang("fr", "de-CH");
    let lang = super::lang_of(&both);
    assert_eq!(super::lang_of(lang), lang);
    assert_eq!(super::word(lang, "(Blank)"), super::word("fr", "(Blank)"));
    assert_ne!(super::word(lang, "(Blank)"), "(Blank)");
    assert_eq!(super::culture_of(lang).name, "de-CH");
    assert_eq!(
        local_marks("1,234.5", &super::reader_lang("ja", "de-DE")),
        "1.234,5"
    );
    assert_eq!(
        super::month_names(&super::reader_lang("ja", "fr-FR")),
        super::month_names("fr")
    );
    assert_eq!(super::reader_words("fr"), None);
}

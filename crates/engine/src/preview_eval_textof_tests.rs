//! The search of one constant in many texts against the search the evaluator makes in one.

use super::super::text::{position, wild_position};
use super::*;

/// Whether several spellings are looked for at once: the vectors that do it are those of these processors. Elsewhere each text is
/// searched in its turn.
const TOGETHER: bool = cfg!(any(target_arch = "x86_64", target_arch = "aarch64"));

/// Characters a search folds, takes as wildcards or counts by two units.
const LETTERS: &[&str] = &[
    "a",
    "A",
    "b",
    "B",
    "é",
    "É",
    "e\u{301}",
    "Ａ",
    "ａ",
    "ｱ",
    "ｶ",
    "\u{ff9e}",
    "ガ",
    "ア",
    "あ",
    "ß",
    "İ",
    "ı",
    "\u{212a}",
    "k",
    "😀",
    "\u{1f601}",
    "?",
    "*",
    "~",
    " ",
    "Ω",
    "ω",
    "ς",
    "1",
];

#[test]
fn a_text_is_found_where_the_evaluator_finds_it() {
    let mut x = 11u64;
    let mut next = |n: usize| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) as usize % n
    };
    let mut free = |_| Ok(());
    let (mut found, mut ascii) = (0, 0);
    for _ in 0..60_000 {
        // (few letters: they meet)
        let some = [1, 4, LETTERS.len()][next(3)];
        let start = next(LETTERS.len() - some + 1);
        let letters = &LETTERS[start..start + some];
        let mut text = |most: usize| -> String {
            (0..next(most))
                .map(|_| match next(8) {
                    0 => "*",
                    1 => "?",
                    2 => "~",
                    _ => letters[next(some)],
                })
                .collect()
        };
        let (within, find) = (text(14), text(5));
        let from = next(6);
        let (w, f) = (units(&within), units(&find));
        for fold in [true, false] {
            let want = match fold {
                true => wild_position(&w, &f, from, true, &mut free),
                false => position(&w, &f, from, &mut free),
            };
            let got = Finder::new(&find, fold).unwrap().position(&within, from);
            assert_eq!(got, want.unwrap(), "{find:?} in {within:?} from {from}, {fold}");
            found += usize::from(got.is_some_and(|_| !find.is_empty()));
            ascii += usize::from(got.is_some() && within.is_ascii());
        }
    }
    assert!(found > 5_000 && ascii > 2_000, "{found} {ascii}");
}

/// Texts searched together, one after the other in memory with bytes of none between them, are marked as each on its own is,
/// whatever its letters: an occurrence over the end of a text is none of its, and one text may hold several.
#[test]
fn texts_searched_together_are_those_that_hold_it() {
    let mut x = 5u64;
    let mut next = |n: usize| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) as usize % n
    };
    let some: [&[&str]; 9] = [
        &["a", "A", "_"],
        &["1", "_", "2"],
        &["b", "B", "é", "1"],
        &["１", "1", "é", "ｅ"],
        &["k", "K", "\u{212a}", "Ｋ"],
        &["ア", "あ", "ｱ", "カ"],
        &["σ", "Σ", "ς", "😀"],
        &["a", "é", "?", "*", "~"],
        &["ガ", "ｶ", "\u{ff9e}", "x", " ", "\u{3000}"],
    ];
    let (mut marked, mut together, mut beyond, mut wild) = (0, 0, 0, 0);
    for round in 0..20_000 {
        let letters: &[&str] = some[next(some.len())];
        let mut text =
            |most: usize| -> String { (0..next(most)).map(|_| letters[next(letters.len())]).collect() };
        let find = text(7);
        let texts: Vec<String> = (0..12).map(|_| text(9)).collect();
        // (what stands between two texts is looked for too)
        let (between, lead) = (text(3), text(4));
        let (mut all, mut ends) = (lead.clone(), Vec::new());
        for t in &texts {
            all.push_str(&between);
            all.push_str(t);
            ends.push(all.len() as u32);
        }
        // (texts after the last one)
        all.push_str(&find);
        let block = TextBlock {
            all: all.as_bytes(),
            ends: &ends,
            start: lead.len() as u32,
            gap: between.len() as u32,
        };
        let finder = Finder::new(&find, round % 2 == 0).unwrap();
        let mut held = vec![0; texts.len()];
        if !finder.in_texts(block, |i| held[i] += 1) {
            assert!(held.iter().all(|h| *h == 0));
            assert!(
                !TOGETHER || !finder.is_sought() || all.contains(['\u{ff9e}', '\u{ff9f}']),
                "{find:?}"
            );
            continue;
        }
        together += 1;
        beyond += usize::from(!all.is_ascii());
        wild += usize::from(find.contains(['?', '*']) && held.contains(&1));
        for (t, held) in texts.iter().zip(&held) {
            marked += held;
            assert_eq!(
                *held,
                usize::from(finder.position(t, 0).is_some()),
                "{find:?} in {t:?} of {texts:?}"
            );
        }
    }
    assert!(
        together > 10_000 && marked > 10_000 && beyond > 5_000 && wild > 200,
        "{together} together, {marked} marked, {beyond} beyond ASCII, {wild} wild"
    );
}

/// Every character that a search takes for another one is looked for as such in the bytes of many texts.
#[test]
fn every_spelling_of_a_character_is_looked_for() {
    let all: Vec<char> = ('\u{1}'..='\u{FFFF}')
        .filter(|c| !('\u{FF9E}'..='\u{FF9F}').contains(c))
        .collect();
    let table = FOLDED.as_slice();
    let mut by: std::collections::BTreeMap<u32, String> = Default::default();
    for c in &all {
        by.entry(folded_char(table, *c)).or_default().push(*c);
    }
    let mut several = 0;
    for alike in by.values().filter(|s| s.chars().count() > 1) {
        several += 1;
        let texts: Vec<String> = alike.chars().map(|c| format!("é{c}y")).collect();
        let ends: Vec<u32> = texts
            .iter()
            .scan(0, |at, t| {
                *at += t.len() as u32;
                Some(*at)
            })
            .collect();
        let joined = texts.concat();
        let block = TextBlock {
            all: joined.as_bytes(),
            ends: &ends,
            start: 0,
            gap: 0,
        };
        for find in alike.chars().filter(|c| !matches!(c, '?' | '*' | '~')) {
            let finder = Finder::new(&format!("{find}Y"), true).unwrap();
            let mut met = Vec::new();
            let sought = finder.in_texts(block, |i| met.push(i));
            assert_eq!(sought, sought || TOGETHER, "{find:?} is not looked for");
            if !sought {
                continue;
            }
            let want: Vec<usize> = (0..texts.len())
                .filter(|i| finder.position(&texts[*i], 0).is_some())
                .collect();
            assert_eq!(met, want, "{find:?} among {texts:?}");
            assert!(!met.is_empty());
        }
    }
    assert!(several > 1_000, "{several}");
}

/// A letter that a text cut at its marks may have beside ASCII is found as no mark.
#[test]
fn letters_that_stand_apart_are_found_as_no_mark() {
    use crate::preview::store::stands_apart;
    let table = FOLDED.as_slice();
    let mut kept = 0;
    for c in ('\u{80}'..='\u{FFFF}').filter(|c| stands_apart(*c)) {
        let as_found = char::from_u32(folded_char(table, c));
        assert!(
            as_found.is_none_or(|f| !f.is_ascii_punctuation()),
            "{c:?} is found as {as_found:?}"
        );
        kept += 1;
    }
    assert!(kept > 10_000 && !stands_apart('－') && !stands_apart('\u{301}'));
}

/// Of the texts a language takes for one, those said to agree on some letters have them all or none: each character beside those
/// it is one with, as a search finds it.
#[test]
fn spellings_that_agree_hold_the_same_letters() {
    use bicraft_vertipaq::system::TextStorage;
    let mut mixed = 0;
    for culture in [
        "fr-FR",
        "cs-CZ",
        "tr-TR",
        "ro-RO",
        "pl-PL",
        "kk-KZ",
        "sr-Cyrl-RS",
        "th-TH",
        "ja-JP",
    ] {
        let keys = TextStorage::for_culture(culture, false);
        let mut one: std::collections::HashMap<_, Vec<char>> = std::collections::HashMap::new();
        for c in (0..0xFFFF).filter_map(char::from_u32) {
            if keys.letters_hash(&c.to_string()).is_some() {
                one.entry(keys.equivalence_key(&c.to_string()))
                    .or_default()
                    .push(c);
            }
        }
        let folded = |c: char| char::from_u32(fold_unit(c as u16, true).into()).unwrap_or(c);
        for same in one.values() {
            let mut found: Vec<char> = same.iter().map(|c| folded(*c)).collect();
            found.sort_unstable();
            found.dedup();
            if found.len() == 1 {
                continue;
            }
            mixed += 1;
            for sought in found {
                let spellings = keys.spellings(&[sought]).unwrap();
                for c in same.iter().filter(|c| !c.is_ascii()) {
                    assert!(
                        !spellings.agree(c.to_string().as_bytes()),
                        "{culture}: {sought} in {same:?}"
                    );
                }
            }
        }
    }
    assert!(mixed > 5, "{mixed}");
    // (a character that weighs nothing stands anywhere in texts that are one)
    let keys = TextStorage::for_culture("fr-FR", false);
    let spellings = keys.spellings(&['a', 'b']).unwrap();
    assert!(spellings.agree("Été à Paris".as_bytes()) && !spellings.agree("a\u{AD}b".as_bytes()));
}

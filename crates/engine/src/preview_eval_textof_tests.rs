//! The search of one constant in many texts against the search the evaluator makes in one.

use super::super::text::{position, wild_position};
use super::*;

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

/// Texts searched together, one after the other in memory, are marked as each on its own is: an occurrence
/// over the end of a text is none of its, and one text may hold several.
#[test]
fn texts_searched_together_are_those_that_hold_it() {
    let mut x = 5u64;
    let mut next = |n: usize| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) as usize % n
    };
    let (mut marked, mut together) = (0, 0);
    for round in 0..4_000 {
        let letters: &[&str] = [&["a", "A", "_"][..], &["1", "_", "2"], &["b", "B", "é", "1"]][next(3)];
        let mut text =
            |most: usize| -> String { (0..next(most)).map(|_| letters[next(letters.len())]).collect() };
        let find = text(5);
        let texts: Vec<String> = (0..12).map(|_| text(9)).collect();
        let (mut all, mut ends) = (String::new(), Vec::new());
        for t in &texts {
            all.push_str(t);
            ends.push(all.len() as u32);
        }
        let finder = Finder::new(&find, round % 2 == 0).unwrap();
        let mut held = vec![false; texts.len()];
        if !all.is_ascii() || !finder.in_texts(all.as_bytes(), &ends, |i| held[i] = true) {
            assert!(find.is_empty() || !all.is_ascii() || !find.is_ascii());
            continue;
        }
        together += 1;
        for (t, held) in texts.iter().zip(&held) {
            marked += usize::from(*held);
            assert_eq!(
                *held,
                finder.position(t, 0).is_some(),
                "{find:?} in {t:?} of {texts:?}"
            );
        }
    }
    assert!(
        together > 1_000 && marked > 1_000,
        "{together} together, {marked} marked"
    );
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

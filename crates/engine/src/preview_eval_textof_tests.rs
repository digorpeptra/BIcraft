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

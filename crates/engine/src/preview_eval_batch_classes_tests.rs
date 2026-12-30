//! Small numbers of the values of an expression.

use super::*;

/// Texts of every length, some of them the same: one number each, however many there are, and too many are said.
#[test]
fn texts_have_one_number_each() {
    let mut own = Own::new(0);
    let texts = [
        "",
        "a",
        "ab",
        "ba",
        "aba",
        "abcdefgh",
        "abcdefghi",
        "é",
        "a\0",
        "a",
        "abcdefghi",
        "",
    ];
    let made: Vec<u16> = texts
        .iter()
        .map(|t| {
            own.text(t).unwrap();
            *own.numbers.last().unwrap()
        })
        .collect();
    for (a, x) in texts.iter().zip(&made) {
        for (b, y) in texts.iter().zip(&made) {
            assert_eq!(a == b, x == y, "{a:?} {b:?}");
        }
    }
    assert!((0..=MOST.get()).any(|k| own.text(&format!("t{k}")).is_none()));
}

/// Numbers have one number each as well: small whole ones their own while there is no other, then any.
#[test]
fn numbers_have_one_number_each() {
    let small = |v: f64| Own::new(1).small_numbers(&[1.0, v]).unwrap();
    assert!(small(0.0) && small(23.0) && small(f64::from_bits(Numbers::BLANK)));
    let others = [-0.0, 0.5, -1.0, SMALL, f64::NAN, f64::INFINITY];
    assert!(!others.into_iter().any(small));
    let blank = f64::from_bits(Numbers::BLANK);
    let all = [3.0, 0.0, blank, 7.0, 3.0, -0.0, 0.5, 1e9, 0.0, blank, 0.5];
    let mut own = Own::new(0);
    // (the first four are small)
    assert!(own.numbers(&all[..4]).is_some() && own.of == Of::Numbers);
    assert!(own.numbers(&all[4..]).is_some() && own.of == Of::Doubles);
    for (a, x) in all.iter().zip(&own.numbers) {
        for (b, y) in all.iter().zip(&own.numbers) {
            assert_eq!(a.to_bits() == b.to_bits(), x == y, "{a} {b}");
        }
        assert_eq!(a.to_bits() == Numbers::BLANK, *x == 0);
    }
    assert!((0..=MOST.get()).any(|k| own.numbers(&[k as f64 + 0.25]).is_none()));
}

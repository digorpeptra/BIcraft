//! The numbers of a column held one for each row: a comparison with a constant, a range of their ids, holds where the numbers
//! themselves say so.

use super::super::vectors::Rel;
use super::*;

#[test]
fn a_range_of_ids_holds_where_the_numbers_do() {
    let rels = [Rel::Eq, Rel::Ne, Rel::Lt, Rel::Le, Rel::Gt, Rel::Ge];
    let blank = 0u32;
    for (a, b, last) in [
        (-40i64, 7i64, 60u32),
        (0, 1, 3),
        (-1_000_003, 100, 25),
        (5, 2_500, 90),
    ] {
        let ids: Vec<u32> = std::iter::once(blank).chain(ByValue::FIRST..=last).collect();
        for cur in [false, true] {
            let number = |id: u32| match id {
                0 => 0.0,
                id if cur => currency::to_f64(a + b * i64::from(id)),
                id => (a + b * i64::from(id)) as f64,
            };
            // (each number, between two of them, and past both ends)
            let mut limits: Vec<f64> = ids
                .iter()
                .flat_map(|id| [number(*id), number(*id) + 0.00003])
                .collect();
            limits.extend([f64::NEG_INFINITY, -1.0e9, 0.0, -0.0, 1.0e9, f64::INFINITY]);
            for k in limits {
                for rel in rels {
                    let within = Within::of(rel, (a, b), last, cur, k).unwrap();
                    let want: Vec<u8> = ids.iter().map(|id| u8::from(rel.holds(number(*id), k))).collect();
                    let mut got = Vec::new();
                    within.judge(&ids, true, &mut got);
                    assert_eq!(got, want, "{rel:?} {k} over {a} + {b} n, amounts: {cur}");
                    within.judge(&ids[1..], false, &mut got);
                    assert_eq!(got, want[1..], "without a blank: {rel:?} {k}");
                    for (blanks, of) in [(true, &want[..]), (false, &want[1..])] {
                        let same = of.iter().all(|w| *w == of[0]).then(|| of[0] == 1);
                        assert_eq!(within.always(last, blanks), same, "{rel:?} {k}, blanks: {blanks}");
                    }
                }
            }
        }
    }
    assert!(Within::of(Rel::Lt, (0, 1), 9, false, f64::NAN).is_none());
    assert!(Within::of(Rel::Lt, (0, -1), 9, false, 1.0).is_none());
}

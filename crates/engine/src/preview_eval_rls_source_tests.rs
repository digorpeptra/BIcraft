//! The conditions roles send, by themselves.

use super::*;

/// Fewer spans hold the same values, the widest gaps left open.
#[test]
fn spans_are_joined_across_the_smallest_gaps() {
    let of = |v: &[i64]| spans(v.iter().map(|x| CellValue::Int(*x)).collect::<Vec<_>>().iter()).unwrap();
    let all = of(&[1, 2, 3, 10, 12, 100, 101, 500]);
    assert_eq!(all, [(1, 3), (10, 10), (12, 12), (100, 101), (500, 500)]);
    assert_eq!(fewer(all, 3), [(1, 12), (100, 101), (500, 500)]);
    // a number past what a double tells apart is not sent
    assert_eq!(spans([CellValue::Int(1 << 53)].iter()), None);
}

/// What a source is asked for a text beyond ASCII: the text DAX finds equal that it may hold in ASCII. A
/// printable ASCII character counts for one, and equals nothing but itself in another case: what
/// [`bicraft_data::connect::Pred::AnyCase`] keeps among ASCII texts is all DAX does.
#[test]
fn texts_beyond_ascii_have_their_ascii_twin() {
    for (v, twin) in [
        ("straße", Some("strasse")),
        ("ﬁn", Some("fin")),
        ("no\u{ad}rth", Some("north")),
        ("été", None),
        ("plain", None),
    ] {
        assert_eq!(ascii_twin(v).as_deref(), twin, "{v}");
    }
    let same = |a: &str, b: &str| equal_vals(&V::Text(a.into()), &V::Text(b.into())).unwrap();
    for a in (b' '..=b'~').map(char::from) {
        assert!(!same(&format!("x{a}y"), "xy"), "{a:?} counts for nothing");
        for b in (b' '..=b'~').map(char::from) {
            let one = same(&format!("x{a}y"), &format!("x{b}y"));
            assert_eq!(one, a.eq_ignore_ascii_case(&b), "{a:?} {b:?}");
        }
    }
}

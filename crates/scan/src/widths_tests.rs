//! Each loop compiled for wider vectors (`wide.rs`) gives what a plain one gives at every length: none, one lane, a vector and
//! one more, whatever is left past the last whole one; with the extremes of its numbers, blanks, NaN and infinities at any
//! place (G919). `wide_tests.rs` has the long columns.
#![allow(clippy::indexing_slicing)]

use std::sync::Arc;

use bicraft_env::seams::{Draw, with};

use crate::kernel_tests::{Layout, pack_as, pack_ids, splitmix};
use crate::*;

/// Past two vectors of 64 booleans, the most a vector holds.
const LENGTHS: std::ops::RangeInclusive<usize> = 0..=131;

/// `check` on vectors of each width, at each length, with a generator of its own.
fn at_every_width(check: impl Fn(usize, &mut dyn FnMut(u64) -> u64)) {
    for bits in [128, 256, 512] {
        with(Some(Arc::new(Draw::one("scan::wide::BITS", bits))), || {
            for n in LENGTHS {
                let mut at = n as u64 * 1_009;
                check(n, &mut |below: u64| {
                    at += 1;
                    splitmix(at) % below.max(1)
                });
            }
        });
    }
}

#[test]
fn bits_and_counts_of_booleans_at_every_length() {
    at_every_width(|n, next| {
        for most in [1, 2, 9] {
            let ok: Vec<bool> = (0..n).map(|_| next(most) == 0).collect();
            assert_eq!(kept_rows(&ok), ok.iter().filter(|k| **k).count(), "{n}");
            let mut words = vec![u64::MAX; n.div_ceil(64)];
            wide::words_of(&ok, &mut words);
            for (i, k) in ok.iter().enumerate() {
                assert_eq!(words[i / 64] >> (i % 64) & 1 == 1, *k, "{n}, row {i}");
            }
            assert!(
                n % 64 == 0 || words[n / 64] >> (n % 64) == 0,
                "{n}: bits past the last row"
            );
        }
    });
}

/// Ids of fields of every width, read from any row on, and the rows a range, a list or a [`Span`] keeps.
#[test]
fn ids_and_filters_at_every_length() {
    at_every_width(|n, next| {
        for card in [1u32, 3, 14, 60, 250, 4_000, 60_000, 1_000_000, u32::MAX - 9] {
            let codes: Vec<u32> = (0..n)
                .map(|_| match next(9) {
                    0 => 0,
                    1 => card,
                    _ => 1 + next(u64::from(card)) as u32,
                })
                .collect();
            let wide_ids = card > 1_000_000;
            let col = match wide_ids {
                true => pack_ids(&codes, 1_000),
                false => pack_as(&codes, 1_000, Layout::Plain),
            };
            let id = |c: u32| if c == 0 { 2 } else { c + 3 };
            let from = next(n as u64 + 1) as usize;
            let mut ids = vec![7u32; n - from];
            col.fill_ids(from, &mut ids);
            assert!(
                ids.iter()
                    .eq(codes[from..].iter().map(|c| id(*c)).collect::<Vec<_>>().iter()),
                "{n} from {from}"
            );
            let some: Vec<u32> = (0..(n - from) as u32).filter(|_| next(5) == 0).collect();
            let mut got = Vec::new();
            col.gather_ids(from, n - from, &some, &mut got);
            assert!(
                some.iter().map(|r| ids[*r as usize]).eq(got.iter().copied()),
                "{n}, some rows"
            );
            // numbers whose ids follow them: two ends, blanks kept or not
            let (a, b) = (3 + next(u64::from(card)) as u32, 3 + next(u64::from(card)) as u32);
            for ends in [
                (a.min(b), a.max(b)),
                (a.max(b) + 1, a.min(b)),
                (u32::MAX, u32::MAX),
                (0, u32::MAX),
            ] {
                for below in [0, 3] {
                    let sel = Selection {
                        rows: n,
                        spans: vec![Span {
                            ids: &col,
                            ends,
                            below,
                        }],
                        ..Selection::default()
                    };
                    let want: Vec<bool> = codes
                        .iter()
                        .map(|c| (ends.0..=ends.1).contains(&id(*c)) || id(*c) < below)
                        .collect();
                    assert_eq!(mask(&sel, 1), want, "{n} of {card}: {ends:?} and below {below}");
                }
            }
            if wide_ids {
                continue;
            }
            let (lo, hi) = (a.min(b) - 3, a.max(b) - 2);
            for list in [false, true] {
                let allowed: Vec<bool> = (0..=card)
                    .map(|c| {
                        if list {
                            splitmix(u64::from(c)).is_multiple_of(3)
                        } else {
                            (lo..=hi).contains(&c)
                        }
                    })
                    .collect();
                let want: Vec<bool> = codes.iter().map(|c| allowed[*c as usize]).collect();
                for codes in [Col::Packed(&col), Col::Plain(&codes)] {
                    let sel = Selection {
                        rows: n,
                        preds: vec![Pred {
                            codes,
                            allowed: &allowed,
                        }],
                        ..Selection::default()
                    };
                    assert_eq!(mask(&sel, 1), want, "{n} of {card}, list {list}");
                }
            }
        }
    });
}

/// Numbers of every kind, some of them none.
fn number(kind: u64, next: &mut dyn FnMut(u64) -> u64) -> f64 {
    let sign = if next(2) == 0 { 1.0 } else { -1.0 };
    match (kind, next(12)) {
        (_, 0) => -0.0,
        (_, 1) => 0.0,
        (1, 2) => f64::NAN,
        (2, 2) => f64::INFINITY * sign,
        (3, 2) => f64::MAX * sign,
        (3, 3) => f64::from_bits(1) * sign,
        (4, _) => sign * f64::from_bits(next(0x7FE << 52)),
        _ => sign * next(1 << 40) as f64 / 1024.0,
    }
}

#[test]
fn limits_and_sums_of_doubles_at_every_length() {
    let same = |a: f64, b: f64| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
    at_every_width(|n, next| {
        for kind in 0..6 {
            let values: Vec<f64> = (0..n).map(|_| number(kind, next)).collect();
            let (a, b) = (number(5, next), number(5, next));
            for (lo, hi) in [
                (a.min(b), a.max(b)),
                (0.0, f64::INFINITY),
                (f64::NEG_INFINITY, -0.0),
                (1.0, 0.0),
            ] {
                let mut out = vec![true; n];
                let none = values.iter().any(|x| x.is_nan());
                assert_eq!(within(&values, (lo, hi), &mut out), !none, "{n}");
                assert!(
                    none || out.iter().zip(&values).all(|(o, x)| *o == (*x >= lo && *x <= hi)),
                    "{n}: {lo} to {hi}"
                );
            }
            // (one by one, which `exact_tests.rs` holds to the bits of the whole sum)
            let mut one = RealSum::NEW;
            values.iter().for_each(|x| one.add(*x));
            let mut lanes = RealSum::NEW;
            lanes.add_all(&values);
            assert!(
                same(one.value(), lanes.value()),
                "{n}, kind {kind}: {} and {}",
                one.value(),
                lanes.value()
            );
            for cells in [1usize, 3, 300] {
                // (a cell past the last is not counted)
                let of: Vec<u32> = (0..n).map(|_| next(cells as u64 + 1) as u32).collect();
                let mut by_cell = CellSums::new(cells);
                by_cell.add(&of, &values);
                for c in 0..cells {
                    let mut want = RealSum::NEW;
                    let own = of.iter().zip(&values).filter(|(o, _)| **o as usize == c);
                    let rows = own.inspect(|(_, x)| want.add(**x)).count();
                    let (sum, met) = by_cell.sum(c);
                    assert_eq!(met, rows as u64, "{n}, cell {c} of {cells}");
                    assert!(
                        same(sum.value(), want.value()),
                        "{n}, kind {kind}, cell {c} of {cells}"
                    );
                }
            }
        }
    });
}

/// The least and the greatest value, blanks left out, over all the rows and by group.
#[test]
fn ends_at_every_length() {
    at_every_width(|n, next| {
        for card in [1u32, 30, 5_000] {
            let codes: Vec<u32> = (0..n)
                .map(|_| {
                    if next(3) == 0 {
                        0
                    } else {
                        1 + next(u64::from(card)) as u32
                    }
                })
                .collect();
            let col = pack_as(&codes, 1_000, Layout::Plain);
            let ranks: Vec<u32> = (0..=card).map(|c| card - c.max(1)).collect();
            for groups in [1u32, 4] {
                let of: Vec<u32> = (0..n).map(|_| next(u64::from(groups)) as u32).collect();
                let key = Key::new(vec![KeyPart {
                    codes: Col::Plain(&of),
                    lut: None,
                    card: groups as usize,
                }])
                .unwrap();
                let sel = Selection::all(n);
                let by_rank = rank_ends(&sel, &key, &col, &ranks, usize::MAX, None).unwrap();
                let by_id = id_ends(&sel, &key, &col, 3, usize::MAX, None).unwrap();
                for g in 0..groups {
                    let own = codes
                        .iter()
                        .zip(&of)
                        .filter(|(c, o)| **o == g && **c > 0)
                        .map(|(c, _)| *c);
                    let own: Vec<u32> = own.collect();
                    let ends = |e: &Ends| {
                        let g = g as usize;
                        e.seen[g].then(|| (e.codes[e.min[g] as usize], e.codes[e.max[g] as usize]))
                    };
                    let want = own.iter().min().copied().zip(own.iter().max().copied());
                    assert_eq!(ends(&by_id), want, "{n} of {card}, group {g} of {groups}");
                    let ranked =
                        by_rank.seen[g as usize].then(|| (by_rank.min[g as usize], by_rank.max[g as usize]));
                    let want = want.map(|(a, b)| (ranks[b as usize], ranks[a as usize]));
                    assert_eq!(ranked, want, "{n} of {card}, ranks, group {g} of {groups}");
                }
            }
        }
    });
}

//! The first groups of several columns are those that adding up every group one after the other gives.
#![allow(clippy::indexing_slicing)]

use std::collections::HashMap;

use super::*;
use crate::kernel_tests::{Layout, pack_as, splitmix};
use crate::{Col, Pred};

fn drawn(n: usize, salt: u64, card: u32) -> Vec<u32> {
    (0..n)
        .map(|i| (splitmix(i as u64 ^ salt << 32) % u64::from(card)) as u32)
        .collect()
}

/// Every group with its first row, its rows that bring something and their sum, added one row after the other.
fn every(
    cols: &[Vec<u32>],
    keeps: impl Fn(usize) -> bool,
    x: impl Fn(usize) -> Option<i64>,
) -> Vec<(u32, Vec<u32>, u32, i64)> {
    let mut at: HashMap<Vec<u32>, usize> = HashMap::new();
    let mut out: Vec<(u32, Vec<u32>, u32, i64)> = Vec::new();
    for row in (0..cols[0].len()).filter(|r| keeps(*r)) {
        let key: Vec<u32> = cols.iter().map(|c| c[row]).collect();
        let g = *at.entry(key.clone()).or_insert_with(|| {
            out.push((row as u32, key, 0, 0));
            out.len() - 1
        });
        if let Some(x) = x(row) {
            out[g].2 += 1;
            out[g].3 += x;
        }
    }
    out
}

#[test]
fn the_first_groups_are_those_of_every_group_added_up() {
    let n = 150_000;
    for cards in [
        vec![40_000, 9_000],
        vec![3, 5],
        vec![7, 40_000],
        vec![700, 30, 90],
        vec![1 << 20, 1 << 20, 1 << 19],
    ] {
        let cols: Vec<Vec<u32>> = (1..).zip(&cards).map(|(i, c)| drawn(n, i, *c)).collect();
        let parts: Vec<KeyPart<'_>> = cols
            .iter()
            .zip(&cards)
            .map(|(c, card)| KeyPart {
                codes: Col::Plain(c),
                lut: None,
                card: *card as usize,
            })
            .collect();
        // (as an import has them: read by their data ids where these are many)
        let packed: Vec<_> = cols.iter().map(|c| pack_as(c, 40_000, Layout::Plain)).collect();
        let packed: Vec<KeyPart<'_>> = parts
            .iter()
            .zip(&packed)
            .map(|(p, c)| KeyPart {
                codes: Col::Packed(c),
                ..*p
            })
            .collect();
        let of = drawn(n, 9, 1000);
        let few: Vec<bool> = (0..1000).map(|c| c % 97 == 3).collect();
        let most: Vec<bool> = (0..1000).map(|c| c % 9 != 3).collect();
        for allowed in [None, Some(&few), Some(&most)] {
            let mut sel = Selection::all(n);
            sel.preds.extend(allowed.map(|a| Pred {
                codes: Col::Plain(&of),
                allowed: a,
            }));
            let keeps = |r: usize| allowed.is_none_or(|a| a[of[r] as usize]);
            // (one row in seven brings nothing)
            let number = |r: usize| (of[r] % 7 != 1).then(|| i64::from(of[r]) - 300);
            let whole = |from: usize, out: &mut [i64]| {
                for (o, r) in out.iter_mut().zip(from..) {
                    *o = number(r).unwrap_or(Added::NO_WHOLE);
                }
            };
            let real = |from: usize, out: &mut [f64]| {
                for (o, r) in out.iter_mut().zip(from..) {
                    *o = number(r).map_or(f64::from_bits(Added::NO_REAL), |x| x as f64 / 4.0);
                }
            };
            for (what, brings) in [
                None,
                Some(Added::MadeWhole(&whole, (-300, 700))),
                Some(Added::Made(&real)),
            ]
            .into_iter()
            .enumerate()
            {
                let all = every(&cols, keeps, |r| if what == 0 { Some(0) } else { number(r) });
                // (from the largest)
                let place = |s: &Sum| match s {
                    Sum::Rows(n) => Some(u64::from(u32::MAX - n)),
                    Sum::Whole(0, _) | Sum::Real(0, _) => None,
                    Sum::Whole(_, x) => Some((1i64 << 40).wrapping_sub(*x) as u64),
                    Sum::Real(_, x) => Some(((1i64 << 40) - (x * 4.0) as i64) as u64),
                };
                let told = |(_, _, n, x): &(u32, Vec<u32>, u32, i64)| match what {
                    0 => Sum::Rows(*n),
                    1 => Sum::Whole(*n, *x),
                    _ => Sum::Real(*n, *x as f64 / 4.0),
                };
                for take in [1, 100, usize::MAX] {
                    let made = {
                        let brings = brings.as_ref();
                        let among = &[];
                        firsts(
                            &sel,
                            &parts,
                            &Asked {
                                brings,
                                take,
                                then: None,
                                among,
                            },
                            place,
                        )
                        .unwrap()
                    };
                    let mut places: Vec<u64> = all.iter().filter_map(|g| place(&told(g))).collect();
                    places.sort_unstable();
                    let last = places.get(take - 1).copied().unwrap_or(u64::MAX);
                    let want: Vec<_> = all
                        .iter()
                        .filter(|g| place(&told(g)).is_some_and(|p| p <= last))
                        .collect();
                    assert_eq!(made.groups, all.len());
                    let codes: Vec<u32> = want.iter().flat_map(|g| g.1.clone()).collect();
                    assert_eq!(made.codes, codes, "{cards:?} {what} {take}");
                    let sums: Vec<Sum> = want.iter().map(|g| told(g)).collect();
                    assert_eq!(made.sums, sums);
                    // (ties told apart by the last column, from its largest code)
                    let c = cards.len() - 1;
                    let then: Vec<u64> = (0..u64::from(cards[c])).map(|k| u64::MAX - k).collect();
                    let of = |g: &&(u32, Vec<u32>, u32, i64)| Some((place(&told(g))?, then[g.1[c] as usize]));
                    let mut places: Vec<(u64, u64)> = all.iter().filter_map(|g| of(&g)).collect();
                    places.sort_unstable();
                    let last = places.get(take - 1).copied().unwrap_or((u64::MAX, u64::MAX));
                    let few = all.iter().filter(|g| of(g).is_some_and(|p| p <= last));
                    let few: Vec<u32> = few.flat_map(|g| g.1.clone()).collect();
                    // (of few rows beside the codes to put in order, all that tie are given)
                    let kept = (0..n).filter(|r| keeps(*r)).count();
                    let few = match cards[c] as usize <= kept * ROWS_TO_ORDER.get() {
                        true => few,
                        false => codes.clone(),
                    };
                    let asked = Asked {
                        brings: brings.as_ref(),
                        take,
                        then: Some(Then {
                            column: c,
                            places: &|| then.clone(),
                            dear: false,
                        }),
                        among: &[],
                    };
                    assert_eq!(
                        firsts(&sel, &parts, &asked, place).unwrap().codes,
                        few,
                        "{cards:?} {what} {take}"
                    );
                    // (of these groups alone, the same)
                    let asked = Asked {
                        brings: brings.as_ref(),
                        take,
                        then: Some(Then {
                            column: c,
                            places: &|| then.clone(),
                            dear: false,
                        }),
                        among: &[],
                    };
                    assert_eq!(
                        firsts(&sel, &packed, &asked, place).unwrap().codes,
                        few,
                        "packed {cards:?} {what} {take}"
                    );
                    let brings = brings.as_ref();
                    let among = &codes;
                    let again = firsts(
                        &sel,
                        &parts,
                        &Asked {
                            brings,
                            take: usize::MAX,
                            then: None,
                            among,
                        },
                        place,
                    )
                    .unwrap();
                    assert_eq!(
                        (&again.codes, &again.sums, again.groups),
                        (&codes, &sums, want.len())
                    );
                }
            }
        }
    }
}

#[test]
fn numbers_told_apart_are_grouped_by_their_first_rows() {
    for (n, card) in [(0, 1), (900, 40), (150_000, 7), (150_000, 100_000)] {
        // (far from one another)
        let of: Vec<u64> = (0..n as u64).map(|i| splitmix(splitmix(i) % card)).collect();
        let (ids, first) = told_apart(n, |i| of[i]).unwrap();
        let mut met: HashMap<u64, u32> = HashMap::new();
        let mut want = Vec::new();
        for (i, k) in of.iter().enumerate() {
            let next = want.len() as u32;
            let g = *met.entry(*k).or_insert_with(|| {
                want.push(i as u32);
                next
            });
            assert_eq!(ids[i], g);
        }
        assert_eq!(first, want);
    }
}

/// A column that takes long to put in order tells ties apart where many groups tie, as one that takes little; where few do, it is never
/// put in order, and the groups are those of the value alone.
#[test]
fn a_dear_order_is_made_where_many_groups_tie() {
    let n = 200_000usize;
    let (a, b) = (drawn(n, 5, 20_000), drawn(n, 6, 900));
    let part = |codes, card| KeyPart {
        codes: Col::Plain(codes),
        lut: None,
        card,
    };
    let parts = [part(&a, 20_000), part(&b, 900)];
    let sel = Selection::all(n);
    let apart = |from: usize, out: &mut [i64]| {
        for (o, r) in out.iter_mut().zip(from..) {
            *o = splitmix(r as u64) as i64 >> 20;
        }
    };
    let apart = Added::MadeWhole(&apart, (i64::MIN >> 20, i64::MAX >> 20));
    for (brings, ties) in [(None, true), (Some(&apart), false)] {
        let place = |s: &Sum| match s {
            Sum::Rows(n) => Some(u64::from(*n)),
            Sum::Whole(_, x) => Some((*x as u64) ^ (1 << 63)),
            Sum::Real(..) => None,
        };
        let made = std::cell::Cell::new(0usize);
        let places = || {
            made.set(made.get() + 1);
            (0..20_000u64).map(|c| 20_000 - c).collect()
        };
        let ask = |dear: Option<bool>| {
            let then = dear.map(|dear| Then {
                column: 0,
                places: &places,
                dear,
            });
            let asked = Asked {
                brings,
                take: 50,
                then,
                among: &[],
            };
            firsts(&sel, &parts, &asked, place).unwrap()
        };
        let (alone, cheap) = (ask(None), ask(Some(false)));
        assert_eq!(made.replace(0), 1);
        let dear = ask(Some(true));
        assert_eq!(made.get(), usize::from(ties));
        assert!(dear == if ties { cheap.clone() } else { alone.clone() });
        assert_eq!(alone.sums.len() > 10_000, ties);
        assert!(cheap.sums.len() < 200);
    }
}

/// `cargo test --release -p bicraft-scan firsts_micro -- --ignored --nocapture`
#[test]
#[ignore = "a measure, not a check"]
fn firsts_micro() {
    let n: usize = 5_000_000;
    for (a, b) in [(600_000u32, 50_000u32), (600_000, 12), (3000, 12)] {
        let (x, y) = (drawn(n, 1, a), drawn(n, 2, b));
        let part = |c| KeyPart {
            codes: Col::Plain(c),
            lut: None,
            card: 0,
        };
        let parts = [
            KeyPart {
                card: a as usize,
                ..part(&x)
            },
            KeyPart {
                card: b as usize,
                ..part(&y)
            },
        ];
        let whole = |from: usize, out: &mut [i64]| {
            for (o, y) in out.iter_mut().zip(&y[from..]) {
                *o = i64::from(*y);
            }
        };
        let real = |from: usize, out: &mut [f64]| {
            for (o, y) in out.iter_mut().zip(&y[from..]) {
                *o = f64::from(*y) / 7.0;
            }
        };
        for threads in [4, 1] {
            crate::set_threads(Some(threads));
            for (what, brings) in [
                ("rows", None),
                ("whole", Some(Added::MadeWhole(&whole, (0, 1 << 20)))),
                ("real", Some(Added::Made(&real))),
            ] {
                let place = |s: &Sum| match s {
                    Sum::Rows(n) => Some(u64::from(u32::MAX - n)),
                    Sum::Whole(_, x) => Some((1i64 << 40).wrapping_sub(*x) as u64),
                    Sum::Real(_, x) => Some((-*x).to_bits() ^ u64::MAX),
                };
                let asked = Asked {
                    brings: brings.as_ref(),
                    take: 100,
                    then: None,
                    among: &[],
                };
                let mut best = f64::MAX;
                let mut groups = 0;
                for _ in 0..5 {
                    let t = std::time::Instant::now();
                    groups = firsts(&Selection::all(n), &parts, &asked, place).unwrap().groups;
                    best = best.min(t.elapsed().as_secs_f64() * 1e3);
                }
                println!("{a} x {b} {what} {threads} threads: {best:.1} ms, {groups} groups");
            }
        }
        for threads in [4, 1] {
            crate::set_threads(Some(threads));
            let sel = Selection::all(n);
            let read = || Reader::new(&sel, &parts).unwrap();
            let of = |f: &dyn Fn()| {
                let one = || {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1e3
                };
                (0..5).map(|_| one()).fold(f64::MAX, f64::min)
            };
            let every = of(&|| drop(numbered(&sel, &read(), |_, k| k).unwrap()));
            println!("{a} x {b} {threads} threads: every one numbered {every:.1} ms");
        }
        crate::set_threads(None);
    }
}

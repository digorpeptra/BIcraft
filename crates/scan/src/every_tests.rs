//! Every group of several columns, made or folded in one reading, is what adding up its rows one after the other gives.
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

/// What a group adds up to: its rows, those that bring a number, their sum, the least and the greatest.
type Told = (u32, u32, i64, i64, i64);

#[test]
pub(crate) fn every_group_is_what_its_rows_add_up_to() {
    every_group_of(20_000);
}

#[test]
fn every_group_of_many_rows_is_what_they_add_up_to() {
    every_group_of(300_000);
}

fn every_group_of(n: usize) {
    for cards in [
        vec![40_000, 9_000],
        vec![3, 5],
        vec![7, 40_000],
        vec![700, 30, 90],
    ] {
        let cols: Vec<Vec<u32>> = (1..).zip(&cards).map(|(i, c)| drawn(n, i, *c)).collect();
        let packed: Vec<_> = cols.iter().map(|c| pack_as(c, 40_000, Layout::Plain)).collect();
        // (the last column through a table from code to code, as one of a dimension is)
        let lut: Vec<u32> = (0..*cards.last().unwrap()).map(|c| c % 1_000).collect();
        let last = cols.len() - 1;
        let parts: Vec<KeyPart<'_>> = (0..cols.len())
            .map(|c| KeyPart {
                codes: if c == 0 {
                    Col::Packed(&packed[c])
                } else {
                    Col::Plain(&cols[c])
                },
                lut: (c == last).then_some(lut.as_slice()),
                card: cards[c] as usize,
            })
            .collect();
        let code = |c: usize, r: usize| {
            if c == last {
                lut[cols[c][r] as usize]
            } else {
                cols[c][r]
            }
        };
        let of = drawn(n, 9, 1000);
        let few: Vec<bool> = (0..1000).map(|c| c % 97 == 3).collect();
        let most: Vec<bool> = (0..1000).map(|c| c % 9 != 3).collect();
        let none = vec![false; 1000];
        for allowed in [None, Some(&few), Some(&most), Some(&none)] {
            let mut sel = Selection::all(n);
            sel.preds.extend(allowed.map(|a| Pred {
                codes: Col::Plain(&of),
                allowed: a,
            }));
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
            let mut at: HashMap<Vec<u32>, usize> = HashMap::new();
            let mut want: Vec<(Vec<u32>, Told)> = Vec::new();
            for r in (0..n).filter(|r| allowed.is_none_or(|a| a[of[*r] as usize])) {
                let key: Vec<u32> = (0..cols.len()).map(|c| code(c, r)).collect();
                let g = *at.entry(key.clone()).or_insert_with(|| {
                    want.push((key, (0, 0, 0, i64::MAX, i64::MIN)));
                    want.len() - 1
                });
                let t = &mut want[g].1;
                t.0 += 1;
                if let Some(x) = number(r) {
                    *t = (t.0, t.1 + 1, t.2 + x, t.3.min(x), t.4.max(x));
                }
            }
            let (wholes, reals) = (Added::MadeWhole(&whole, (-300, 700)), Added::Made(&real));
            let asked = [
                (&wholes, Together::Sum),
                (&reals, Together::Sum),
                (&wholes, Together::Least),
                (&reals, Together::Most),
            ];
            let is = |g: &Group<'_>, t: &Told| {
                let (n, x, least, most) = (t.1, t.2, t.3, t.4);
                let same = g.sums[0] == Sum::Whole(n, x)
                    && g.sums[1] == Sum::Real(n, x as f64 / 4.0)
                    && (n == 0
                        || g.sums[2] == Sum::Whole(n, least) && g.sums[3] == Sum::Real(n, most as f64 / 4.0));
                same && g.rows == t.0
            };
            for said in [0, 1, 6] {
                for over in [0, 1] {
                    let made = every(
                        &sel,
                        &parts,
                        &asked,
                        said,
                        || 0i64,
                        |s: &mut i64, g, out| {
                            assert!(g.made.iter().all(|m| match m {
                                Made::Whole(n, x) => n.len() == g.rows.len() && x.len() == n.len(),
                                Made::Real(n, x) => n.len() == g.rows.len() && x.len() == n.len(),
                            }));
                            // (all the groups met together, but every third where nothing is said of them)
                            match said {
                                6 => return Ahead::Not,
                                0 => {
                                    let own = g.rows.iter().enumerate().filter(|(i, _)| i % 3 > 0);
                                    *s += own.map(|(_, n)| i64::from(*n)).sum::<i64>();
                                    return Ahead::Folded((0..g.rows.len() as u32).step_by(3).collect());
                                }
                                _ => {}
                            }
                            *s += g.rows.iter().map(|n| i64::from(*n)).sum::<i64>();
                            for n in g.rows {
                                out.extend((0..said as u64).map(|k| u64::from(*n) * 10 + k));
                            }
                            Ahead::Said((over > 0).then(|| g.rows.iter().map(|n| *n > over).collect()))
                        },
                        |s: &mut i64, g, out| {
                            let key: Vec<u32> = (0..cols.len()).map(|c| g.code(c)).collect();
                            assert!(
                                is(g, &want[at[&key]].1),
                                "{key:?} {:?} {:?}",
                                g.sums,
                                want[at[&key]]
                            );
                            *s += i64::from(g.rows);
                            for (k, o) in out.iter_mut().enumerate() {
                                *o = u64::from(g.rows) * 10 + k as u64;
                            }
                            Some(g.rows > over)
                        },
                    )
                    .unwrap();
                    assert_eq!(made.met, want.len());
                    assert_eq!(
                        made.folded.iter().sum::<i64>(),
                        want.iter().map(|w| i64::from(w.1.0)).sum::<i64>()
                    );
                    if said == 0 {
                        continue;
                    }
                    // (in the order of the first rows)
                    let left: Vec<_> = want.iter().filter(|w| w.1.0 > over).collect();
                    assert_eq!(made.kept, left.len());
                    for (i, (key, t)) in left.iter().enumerate() {
                        assert!((0..cols.len()).all(|c| made.codes[c][i] == key[c]));
                        assert!((0..said).all(|k| made.said[k][i] == u64::from(t.0) * 10 + k as u64));
                    }
                }
            }
            assert!(
                every(
                    &sel,
                    &parts,
                    &asked,
                    0,
                    || (),
                    |(), _, _| Ahead::Not,
                    |(), _, _| None
                )
                .is_none()
                    || want.is_empty()
            );
        }
    }
}

/// Milliseconds of a fold over every group, and of the groups themselves, beside the first ones alone.
#[test]
#[ignore = "a measure, not a check"]
fn every_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS").map_or(10_000_000, |v| v.parse().unwrap());
    for cards in [[n as u32 / 2, 60_000], [n as u32 / 20, 1_000]] {
        let cols: Vec<Vec<u32>> = (1..).zip(&cards).map(|(i, c)| drawn(n, i, *c)).collect();
        let packed: Vec<_> = (cols.iter().zip(cards))
            .map(|(c, _)| pack_as(c, 1 << 20, Layout::Plain))
            .collect();
        let parts: Vec<KeyPart<'_>> = (packed.iter().zip(cards))
            .map(|(p, card)| KeyPart {
                codes: Col::Packed(p),
                lut: None,
                card: card as usize,
            })
            .collect();
        let (sel, xs) = (Selection::all(n), drawn(n, 7, 1000));
        let real = |from: usize, out: &mut [f64]| {
            for (o, x) in out.iter_mut().zip(&xs[from..]) {
                *o = f64::from(*x);
            }
        };
        let brings = Added::Made(&real);
        for threads in [4, 1] {
            crate::set_threads(Some(threads));
            for said in [0, 1] {
                let ms: Vec<f64> = (0..4)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        let made = every(
                            &sel,
                            &parts,
                            &[(&brings, Together::Sum)],
                            said,
                            || 0.0f64,
                            |_, _, _| Ahead::Not,
                            |s: &mut f64, g, out| {
                                let Sum::Real(_, x) = g.sums[0] else { return None };
                                *s = s.max(x);
                                out.iter_mut().for_each(|o| *o = x.to_bits());
                                Some(true)
                            },
                        );
                        std::hint::black_box(made.unwrap().met);
                        t.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                println!("{cards:?}, {threads} threads, said {said}: {ms:.0?}");
            }
        }
        crate::set_threads(None);
    }
}

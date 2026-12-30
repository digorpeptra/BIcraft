//! The folds of [`Members`] against naive loops, on random shapes; their micro-bench:
//! `cargo test --release -p bicraft-scan members_micro -- --ignored --nocapture`.

#![allow(clippy::indexing_slicing)]
use std::collections::BTreeMap;
use std::time::Instant;

use super::*;
use crate::kernel_tests::pack_rle;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// `n` codes below `card`; `skew`: most rows hold one code.
fn codes(seed: u64, n: usize, card: u32, skew: bool) -> Vec<u32> {
    (0..n as u64)
        .map(|i| {
            let x = splitmix(seed ^ (i << 20));
            match skew && !x.is_multiple_of(8) {
                true => card / 2,
                false => ((x >> 8) % u64::from(card.max(1))) as u32,
            }
        })
        .collect()
}

fn part(col: &[u32], card: usize) -> KeyPart<'_> {
    KeyPart {
        codes: Col::Plain(col),
        lut: None,
        card,
    }
}

/// Per cell: the pairs, their rows, the sum of their sums, the largest one.
type Cells = BTreeMap<usize, (u64, u64, i64, i64)>;

fn meet(all: &mut Cells, cell: usize, sum: i64, rows: u64) {
    let c = all.entry(cell).or_insert((0, 0, 0, i64::MIN));
    *c = (c.0 + 1, c.1 + rows, c.2 + sum, c.3.max(sum));
}

fn joined(lanes: Vec<Cells>) -> Cells {
    let mut all = Cells::new();
    for (cell, x) in lanes.into_iter().flatten() {
        let c = all.entry(cell).or_insert((0, 0, 0, i64::MIN));
        *c = (c.0 + x.0, c.1 + x.1, c.2 + x.2, c.3.max(x.3));
    }
    all
}

#[test]
fn every_pair_gives_its_sum_to_its_cell_once() {
    for (seed, n, cells, members, skew) in [
        (1, 0, 3, 4, false),
        (2, 1, 1, 1, false),
        (3, 5_000, 1, 40, false),
        (4, 30_000, 400, 20_000, false),
        (5, 30_000, 7, 300_000, true),
        (6, 200_000, 2_000, 9, false),
        (7, 200_000, 365, 1_000_000, false),
        (8, 200_000, 3, 5, true),
    ] {
        let (a, b) = (codes(seed, n, cells, false), codes(seed + 90, n, members, skew));
        let v = codes(seed + 900, n, 50, false);
        let keep: Vec<bool> = (0..n as u64).map(|i| splitmix(i ^ seed) % 5 > 1).collect();
        // (0 stands for a blank)
        let values: Vec<i64> = (0..50).map(|k| if k == 0 { NONE } else { k * k - 400 }).collect();
        for filtered in [false, true] {
            let mut sums: BTreeMap<(u32, u32), (i64, u64)> = BTreeMap::new();
            let mut counts = sums.clone();
            let mut ends = [sums.clone(), sums.clone()];
            for i in (0..n).filter(|i| !filtered || keep[*i]) {
                counts.entry((a[i], b[i])).or_default().1 += 1;
                if v[i] != 0 {
                    let s = sums.entry((a[i], b[i])).or_default();
                    *s = (s.0 + values[v[i] as usize], s.1 + 1);
                    for (of, greatest) in ends.iter_mut().zip([false, true]) {
                        let x = values[v[i] as usize];
                        let e = of.entry((a[i], b[i])).or_insert((x, 0));
                        *e = (if greatest { e.0.max(x) } else { e.0.min(x) }, e.1 + 1);
                    }
                }
            }
            let folded = |of: &BTreeMap<(u32, u32), (i64, u64)>| {
                let mut all = Cells::new();
                of.iter()
                    .for_each(|((c, _), (s, k))| meet(&mut all, *c as usize, *s, *k));
                all
            };
            let sel = Selection {
                rows: n,
                masks: if filtered { vec![&keep] } else { Vec::new() },
                ..Selection::default()
            };
            let pack = |c: &[u32]| pack_rle(c, 7_000);
            let (pa, pv) = (pack(&a), pack(&v));
            let packed = KeyPart {
                codes: Col::Packed(&pa),
                ..part(&a, cells as usize)
            };
            for (key, col) in [
                (part(&a, cells as usize), Col::Plain(&v)),
                (packed, Col::Packed(&pv)),
            ] {
                let by = Members::new(&sel, vec![key], vec![part(&b, members as usize)], n).unwrap();
                // (by place in a compressed column)
                let of: Vec<i64> = match col {
                    Col::Packed(p) => p.lut().iter().map(|c| values[*c as usize]).collect(),
                    Col::Plain(_) => values.clone(),
                };
                let whole = MemberValues::Whole { col, values: &of };
                let got = by.whole(whole, Cells::new, meet).unwrap();
                assert_eq!(joined(got), folded(&sums), "seed {seed}, filtered {filtered}");
                let got = by.whole(MemberValues::Rows, Cells::new, meet).unwrap();
                assert_eq!(joined(got), folded(&counts), "seed {seed}, rows");
                let reals: Vec<f64> = of
                    .iter()
                    .map(|x| if *x == NONE { f64::NAN } else { *x as f64 })
                    .collect();
                let real = |all: &mut Cells, c: usize, x: f64, k: u64| meet(all, c, x as i64, k);
                let got = by
                    .real(
                        col,
                        &reals,
                        Grid::of(reals.iter().copied().filter(|x| !x.is_nan())).unwrap(),
                        Cells::new,
                        real,
                    )
                    .unwrap();
                assert_eq!(joined(got), folded(&sums), "seed {seed}, doubles");
                for (want, greatest) in ends.iter().zip([false, true]) {
                    let got = by.ends(whole, greatest, Cells::new, meet).unwrap();
                    assert_eq!(joined(got), folded(want), "seed {seed}, greatest {greatest}");
                    let got = by.real_ends(col, &reals, greatest, Cells::new, real).unwrap();
                    assert_eq!(
                        joined(got),
                        folded(want),
                        "seed {seed}, greatest double {greatest}"
                    );
                }
            }
        }
    }
}

/// With a member of its own for each row, [`Alone`] gives the cells what [`Members`] does.
#[test]
fn rows_with_a_member_each_are_met_as_the_pairs_are() {
    for (seed, n, cells) in [(1, 0, 3), (2, 1, 1), (3, 5_000, 7), (4, 300_000, 400)] {
        let (a, v) = (codes(seed, n, cells, false), codes(seed + 900, n, 50, false));
        let own: Vec<u32> = (0..n as u32).rev().collect();
        let keep: Vec<bool> = (0..n as u64).map(|i| splitmix(i ^ seed) % 5 > 1).collect();
        let values: Vec<i64> = (0..50).map(|k| if k == 0 { NONE } else { k * k - 400 }).collect();
        let reals: Vec<f64> = (0..50)
            .map(|k| if k == 0 { f64::NAN } else { f64::from(k) - 9.0 })
            .collect();
        let grid = Grid::of(reals.iter().copied().filter(|x| !x.is_nan())).unwrap();
        let pv = pack_rle(&v, 7_000);
        let of: Vec<i64> = pv.lut().iter().map(|c| values[*c as usize]).collect();
        for filtered in [false, true] {
            let sel = Selection {
                rows: n,
                masks: if filtered { vec![&keep] } else { Vec::new() },
                ..Selection::default()
            };
            let key = || vec![part(&a, cells as usize)];
            let pairs = Members::new(&sel, key(), vec![part(&own, n.max(1))], n).unwrap();
            let alone = Alone::new(&sel, key()).unwrap();
            for how in [
                MemberValues::Rows,
                MemberValues::Affine {
                    col: &pv,
                    first: 3,
                    base: -7,
                    step: 5,
                },
                MemberValues::Whole {
                    col: Col::Packed(&pv),
                    values: &of,
                },
            ] {
                let want = joined(pairs.whole(how, Cells::new, meet).unwrap());
                let got = joined(alone.whole(how, Cells::new, meet).unwrap());
                assert_eq!(got, want, "seed {seed}, filtered {filtered}, {how:?}");
                assert!(n < 2 || !want.is_empty());
            }
            let real = |all: &mut Cells, c: usize, x: f64, k: u64| meet(all, c, x as i64, k);
            let col = Col::Plain(&v);
            let want = joined(pairs.real(col, &reals, grid, Cells::new, real).unwrap());
            let got = joined(alone.real(col, &reals, Cells::new, real).unwrap());
            assert_eq!(got, want, "seed {seed}, doubles");
        }
    }
}

#[test]
fn sums_of_doubles_have_the_same_bits_on_any_number_of_threads() {
    let n = 400_000;
    let (a, b, v) = (
        codes(1, n, 12, false),
        codes(2, n, 30_000, true),
        codes(3, n, 1_000, false),
    );
    let values: Vec<f64> = (0..1_000).map(|k| f64::from(k) * 0.1 - 7.3).collect();
    let sel = Selection::all(n);
    let by = Members::new(&sel, vec![part(&a, 12)], vec![part(&b, 30_000)], n).unwrap();
    let run = |threads: usize| {
        crate::set_threads(Some(threads));
        let add = |s: &mut Vec<f64>, c: usize, x: f64, _: u64| s[c] += x / 3.0;
        let got = by.real(
            Col::Plain(&v),
            &values,
            Grid::of(values.iter().copied()).unwrap(),
            || vec![0.0; 16],
            add,
        );
        crate::set_threads(None);
        let bits = |l: Vec<f64>| l.into_iter().map(f64::to_bits).collect::<Vec<_>>();
        got.unwrap().into_iter().map(bits).collect::<Vec<_>>()
    };
    let one = run(1);
    assert!(one == run(3) && one == run(4));
}

#[test]
#[ignore = "a measure, not a check"]
fn members_micro() {
    let n = 10_000_000;
    for (cells, members, skew) in [
        (400, 100_000, false),
        (400, 100_000, true),
        (12, 10_000_000, false),
        (400, 10_000_000, false),
        (2_000, 3_000, false),
    ] {
        let (a, b, v) = (
            codes(1, n, cells, false),
            codes(2, n, members, skew),
            codes(3, n, 100_000, false),
        );
        let (a, b, v) = (
            pack_rle(&a, 1 << 20),
            pack_rle(&b, 1 << 20),
            pack_rle(&v, 1 << 20),
        );
        let of: Vec<i64> = v.lut().iter().map(|c| i64::from(*c) * 100).collect();
        let sel = Selection::all(n);
        let key = |p, card: u32| KeyPart {
            codes: Col::Packed(p),
            lut: None,
            card: card as usize,
        };
        let col = Col::Packed(&v);
        for threads in [4, 1] {
            crate::set_threads(Some(threads));
            let mut best = (f64::MAX, 0);
            for _ in 0..5 {
                let t = Instant::now();
                let by = Members::new(&sel, vec![key(&a, cells)], vec![key(&b, members)], n).unwrap();
                let whole = MemberValues::Whole { col, values: &of };
                let got = by
                    .whole(
                        whole,
                        || vec![(0u64, 0i64); 2_000],
                        |s, c, x, _| {
                            s[c] = (s[c].0 + 1, s[c].1 + x);
                        },
                    )
                    .unwrap();
                let pairs: u64 = got.iter().flatten().map(|x| x.0).sum();
                best = (best.0.min(t.elapsed().as_secs_f64()), pairs);
            }
            println!(
                "{cells} cells, {members} members, skew {skew}, {threads} threads: {:.1} ms, {} pairs",
                best.0 * 1e3,
                best.1
            );
        }
        crate::set_threads(None);
    }
}

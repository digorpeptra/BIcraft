//! Variances ([`variance_of`], [`real_moments`]) against whole numbers small enough for 128 bits, and each way against the
//! other, on random shapes.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::set_threads;

fn random(x: &mut u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x
}

/// Whole numbers whose variance 128 bits hold: the quotient of two numbers rounded once each.
#[test]
fn a_variance_is_that_of_the_exact_sums() {
    let mut x = 0xA11C_E5ED_u64;
    for case in 0..2_000 {
        let n = 1 + random(&mut x) % 40;
        let bits = random(&mut x) % 50;
        let items: Vec<(f64, u64)> = (0..n)
            .map(|_| {
                let v = (random(&mut x) >> (63 - bits)) as i64 - (1 << bits);
                (v as f64, random(&mut x) % 4)
            })
            .collect();
        let of = |f: &dyn Fn(i128) -> i128| -> i128 {
            items.iter().map(|(v, k)| f(*v as i128) * i128::from(*k)).sum()
        };
        let (count, sum, squares) = (of(&|_| 1), of(&|v| v), of(&|v| v * v));
        for sample in [false, true] {
            let got = variance_of(items.iter().copied(), sample);
            if count == 0 {
                assert_eq!(got, None);
                continue;
            }
            let by = count * (count - i128::from(sample));
            let want = (count * squares - sum * sum) as f64 / by as f64;
            assert_eq!(
                got.map(f64::to_bits),
                Some(want.to_bits()),
                "case {case}: {items:?}"
            );
            // (the same moved by a number, and in another unit)
            let moved = items
                .iter()
                .map(|(v, k)| ((v + 2f64.powi(51)) * 2f64.powi(-300), *k));
            let want = want * 2f64.powi(-600);
            assert_eq!(variance_of(moved, sample).map(f64::to_bits), Some(want.to_bits()));
        }
    }
}

/// What is added a block at a time by cell gives the variance of the numbers of each, however far apart they are.
#[test]
fn the_squares_of_many_cells_give_the_variance_of_each() {
    let mut x = 0x5_0A12_u64;
    for case in 0..200 {
        let cells = 1 + (random(&mut x) % 5) as usize * (random(&mut x) % 90) as usize;
        let apart = random(&mut x) % 60;
        let rows = (random(&mut x) % 5_000) as usize;
        let at: Vec<u32> = (0..rows)
            .map(|_| (random(&mut x) % (cells as u64 + 1)) as u32)
            .collect();
        let of: Vec<f64> = (0..rows)
            .map(|_| match random(&mut x) % 20 {
                0 => 0.0,
                _ => {
                    (random(&mut x) as i64) as f64 * 1.1 * 2f64.powi(-((random(&mut x) % (apart + 1)) as i32))
                }
            })
            .collect();
        let mut parts = [CellSquares::new(cells), CellSquares::new(cells)];
        for (i, (at, of)) in at.chunks(1_024).zip(of.chunks(1_024)).enumerate() {
            assert!(parts[i % 2].add(at, of));
        }
        let [mut all, mut other] = parts;
        all.merge(&mut other);
        for cell in 0..cells {
            let own = at.iter().zip(&of).filter(|(c, _)| **c as usize == cell);
            for sample in [false, true] {
                let want = variance_of(own.clone().map(|(_, x)| (*x, 1)), sample);
                let got = all.variance(cell, sample);
                // (that of a sample of one is no number)
                let bits = |v: Option<f64>| v.map(|v| if v.is_nan() { 0 } else { v.to_bits() });
                assert_eq!(bits(got), bits(want), "case {case}, cell {cell} of {cells}");
            }
        }
    }
    let mut none = CellSquares::new(1);
    for odd in [f64::NAN, f64::INFINITY, 1e200, 1e-200] {
        assert!(!none.add(&[0, 0], &[1.0, odd]));
    }
    assert_eq!(none.variance(0, false), None);
}

#[test]
fn both_ways_give_one_variance() {
    let mut x = 0x0DD5_u64;
    for case in 0..500 {
        // (from numbers alike to those that just hold on a grid of 92 bits)
        let apart = random(&mut x) % 40;
        let at = (random(&mut x) % 1_600) as i32 - 850;
        let items: Vec<(f64, u64)> = (0..1 + random(&mut x) % 30)
            .map(|_| {
                let r = random(&mut x);
                let v = (r >> 11) as f64 * 2f64.powi((r % (apart + 1)) as i32 + at - 52);
                (if r & 256 == 0 { v } else { -v }, 1 + random(&mut x) % 1_000_000)
            })
            .collect();
        let grid = Grid::of(items.iter().map(|(v, _)| *v)).unwrap();
        assert!(grid.cut().is_some());
        assert_eq!(
            Grid::of_all(items.iter().map(|(v, _)| *v)),
            Some(grid),
            "case {case}"
        );
        for sample in [false, true] {
            let got = variance_of(items.iter().copied(), sample).unwrap();
            let want = of_any(items.iter().copied(), sample);
            assert_eq!(got.to_bits(), want.to_bits(), "case {case}");
            assert!(got > 0.0 || items.len() == 1 || at < -500);
        }
    }
}

#[test]
fn odd_numbers_have_a_variance_too() {
    let of = |all: &[f64], sample| variance_of(all.iter().map(|x| (*x, 1)), sample).unwrap();
    assert!(of(&[1.0, f64::INFINITY], false).is_nan());
    assert!(of(&[f64::NAN], false).is_nan());
    assert_eq!(of(&[0.1], false), 0.0);
    assert!(of(&[0.1], true).is_nan());
    assert_eq!(of(&[0.0, -0.0], false), 0.0);
    // (a value of no row is none, whatever it is)
    let some = [
        (3.0, 1),
        (f64::NAN, 0),
        (1e300, 0),
        (5.0, 1),
        (f64::INFINITY, 0),
        (0.1, 0),
    ];
    assert_eq!(variance_of(some.into_iter(), false), Some(1.0));
    assert_eq!(variance_of([(f64::NAN, 0)].into_iter(), false), None);
    // (doubles whose sum is past the largest one, and far apart)
    assert_eq!(of(&[f64::MAX, f64::MAX], false), 0.0);
    assert_eq!(of(&[f64::MAX, -f64::MAX], false), f64::INFINITY);
    assert_eq!(of(&[2f64.powi(500), 5e-324], false), 2f64.powi(998));
    // a variance that adding doubles loses: that of 1, 2 and 3 beside a large number
    assert_eq!(of(&[1e15 + 1.0, 1e15 + 2.0, 1e15 + 3.0], true), 1.0);
}

#[test]
fn moments_by_group_are_those_of_the_rows() {
    let mut x = 0x5EED_u64;
    for case in 0..60u64 {
        let rows = [70, 5_000, 150_000][(case % 3) as usize];
        let groups = [1u32, 7, 40_000, 200_000][(random(&mut x) % 4) as usize];
        let card = [5u64, 3_000, 150_000][(random(&mut x) % 3) as usize];
        let kind = random(&mut x) % 4;
        let nums: Vec<Option<f64>> = (0..card)
            .map(|c| {
                let r = random(&mut x);
                let v = match kind {
                    0 => (r % 100_000) as f64,
                    1 => (r % 10_000_000) as f64 / 100.0,
                    2 => (r >> 11) as f64 * 2f64.powi(-53),
                    _ => (r >> 11) as f64 * 2f64.powi((r % 39) as i32 - 80),
                };
                (c > 0 && !r.is_multiple_of(9)).then_some(if r & 16 == 0 { v } else { -v })
            })
            .collect();
        let codes: Vec<u32> = (0..rows).map(|_| (random(&mut x) % card) as u32).collect();
        let by: Vec<u32> = (0..rows)
            .map(|_| (random(&mut x) % u64::from(groups)) as u32)
            .collect();
        let mask: Vec<bool> = (0..rows).map(|_| !random(&mut x).is_multiple_of(5)).collect();
        let mut sel = Selection::all(rows);
        if case % 2 == 1 {
            sel.masks.push(&mask);
        }
        let key = match groups {
            1 => Key::single(),
            _ => Key::new(vec![KeyPart {
                codes: Col::Plain(&by),
                lut: None,
                card: groups as usize,
            }])
            .unwrap(),
        };
        let grid = RealValues::grid(&nums, rows).unwrap();
        let mut want = vec![Moments::default(); groups as usize];
        for row in (0..rows).filter(|r| case % 2 == 0 || mask[*r]) {
            if let Some(v) = nums[codes[row] as usize] {
                want[by[row] as usize].add_times(grid.whole(v), 1);
            }
        }
        let col = Col::Plain(&codes);
        let ways = [
            RealValues::of_codes(grid, &nums),
            RealValues::of_rows(grid, &nums, col).unwrap(),
            // (in four bytes where the numbers are parts of a power of ten)
            RealValues::beside(grid, &nums, col, RealValues::row_bytes(&nums)).unwrap(),
        ];
        for threads in [1, 3] {
            set_threads(Some(threads));
            for values in &ways {
                let got = real_moments(&sel, &key, col, values, 1 << 20).unwrap();
                assert!(got == want, "case {case}, {threads} threads");
                let cut = grid.cut().unwrap();
                let wide = moments_in::<i128>(&sel, &key, (col, values), cut, 1 << 20).unwrap();
                assert!(wide == want, "case {case}, {threads} threads, in 128 bits");
            }
            set_threads(None);
        }
        // the groups of one scan add up to those of another
        let mut all = Moments::default();
        want.iter().for_each(|m| all.merge(m));
        let one = real_moments(&sel, &Key::single(), col, &ways[0], 1 << 20).unwrap();
        assert_eq!(one, [all], "case {case}");
    }
}

/// Numbers of every size, which no grid holds, in cells whose rows several tasks add.
#[test]
fn numbers_far_apart_have_the_variance_of_their_rows() {
    let mut x = 0xFA12_u64;
    let rows: Vec<Option<f64>> = (0..300_000)
        .map(|_| {
            let r = random(&mut x);
            let v = (r >> 11) as f64 * 2f64.powi((r % 1_000) as i32 - 500);
            (!r.is_multiple_of(7)).then_some(if r & 1024 == 0 { v } else { -v })
        })
        .collect();
    let cell = |i: usize| if i.is_multiple_of(5) { 0 } else { i % 3 + 1 };
    for sample in [false, true] {
        let got = variances(rows.len(), |i| rows[i], (cell, 6), sample).unwrap();
        for (c, got) in got.iter().enumerate() {
            let own = (0..rows.len()).filter(|i| cell(*i) == c);
            let want = variance_of(own.filter_map(|i| Some((rows[i]?, 1))), sample);
            assert_eq!(got.map(f64::to_bits), want.map(f64::to_bits), "cell {c}");
        }
        assert!(got[4].is_none() && got[0].is_some());
    }
    assert!(variances(10, |_| Some(1.0), (|i| i, 1_000), false).is_none());
}

/// What the variance of the values of a histogram costs (`--ignored --nocapture`, release).
#[test]
#[ignore = "a measure"]
fn time_of_a_variance() {
    for (what, unit) in [("whole", 1.0), ("billionths", 1e-9)] {
        let mut x = 7u64;
        let items: Vec<(Option<f64>, u64)> = (0..80_000)
            .map(|_| {
                (
                    Some((random(&mut x) % 10_000) as f64 * unit),
                    random(&mut x) % 2 * 9,
                )
            })
            .collect();
        let items = items
            .iter()
            .filter(|(_, n)| *n > 0)
            .filter_map(|(x, n)| Some(((*x)?, *n)));
        let mut took: Vec<_> = (0..41)
            .map(|_| {
                let at = std::time::Instant::now();
                std::hint::black_box(variance_of(items.clone(), false));
                at.elapsed()
            })
            .collect();
        took.sort();
        println!("{what}: {:?}", took[20]);
    }
}

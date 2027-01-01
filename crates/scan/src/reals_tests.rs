//! Sums of doubles by group ([`real_sums`]) against [`RealSum`] row by row, on random shapes.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::{KeyPart, Pred, RealSum, set_threads};

fn random(x: &mut u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x
}

#[test]
fn sums_by_group_are_those_of_the_rows() {
    let mut x = 0x5EED_u64;
    for case in 0..60u64 {
        let rows = [70, 5_000, 200_000][(case % 3) as usize];
        let groups = [1u32, 7, 40_000][(random(&mut x) % 3) as usize];
        let card = [5u64, 3_000, 150_000][(random(&mut x) % 3) as usize];
        // whole numbers, amounts, and values that fill two parts or three
        let bits = random(&mut x) % 5;
        let nums: Vec<Option<f64>> = (0..card)
            .map(|c| {
                let r = random(&mut x);
                let v = match bits {
                    0 => (r % 100_000) as f64,
                    1 => (r % 10_000_000) as f64 / 100.0,
                    2 => (r >> 11) as f64 * 2f64.powi(-53),
                    3 => (r >> 11) as f64 * 2f64.powi((r % 39) as i32 - 80),
                    // (past what two parts hold)
                    _ => (r >> 11) as f64 * 2f64.powi((r % 45) as i32 - 80),
                };
                (c > 0 && !r.is_multiple_of(9)).then_some(if r & 16 == 0 { v } else { -v })
            })
            .collect();
        let codes: Vec<u32> = (0..rows).map(|_| (random(&mut x) % card) as u32).collect();
        let by: Vec<u32> = (0..rows)
            .map(|_| (random(&mut x) % u64::from(groups)) as u32)
            .collect();
        // (most rows kept, or few of them, which are then listed)
        let most = random(&mut x).is_multiple_of(2);
        let kept: Vec<bool> = (0..groups)
            .map(|_| random(&mut x).is_multiple_of(5) != most)
            .collect();
        let mask: Vec<bool> = (0..rows).map(|_| !random(&mut x).is_multiple_of(5)).collect();
        let mut sel = Selection::all(rows);
        if case % 2 == 1 {
            sel.preds.push(Pred {
                codes: Col::Plain(&by),
                allowed: &kept,
            });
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
        let mut want = vec![(RealSum::NEW, 0u64); groups as usize];
        for row in 0..rows {
            let taken = case % 2 == 0 || (kept[by[row] as usize] && mask[row]);
            if let (true, Some(v)) = (taken, nums[codes[row] as usize]) {
                want[by[row] as usize].0.add(v);
                want[by[row] as usize].1 += 1;
            }
        }
        let grid = RealValues::grid(&nums, rows).unwrap();
        let col = Col::Plain(&codes);
        let ways = [
            RealValues::of_codes(grid, &nums),
            RealValues::of_rows(grid, &nums, col).unwrap(),
            RealValues::beside(grid, &nums, col, RealValues::row_form(&nums)).unwrap(),
        ];
        // (whole numbers and amounts take half the room)
        assert_eq!(ways[2].bytes() * 2 == ways[1].bytes(), bits < 2, "case {case}");
        for threads in [1, 3] {
            set_threads(Some(threads));
            for values in &ways {
                let got = real_sums(&sel, &key, col, values, 1 << 20, None).unwrap();
                assert_eq!(got.len(), groups as usize);
                for (g, ((sum, n), (want, rows))) in got.iter().zip(&want).enumerate() {
                    assert_eq!(n, *rows, "case {case}, group {g}");
                    assert_eq!(
                        grid.value(sum).to_bits(),
                        want.value().to_bits(),
                        "case {case}, group {g}"
                    );
                }
                if groups > 7 {
                    let part =
                        real_sums(&sel, &key, col, values, 1 << 20, Some((5, 100, usize::MAX))).unwrap();
                    let want: Vec<_> = got.iter().skip(5).take(100).collect();
                    assert_eq!(part.iter().collect::<Vec<_>>(), want, "case {case}, a range");
                }
            }
            set_threads(None);
        }
    }
}

/// A group of so many rows that the words of its sum are emptied on the way.
#[test]
fn many_rows_of_a_group_do_not_fill_its_words() {
    // (the largest values of a column whose last bit is 91 powers of two below)
    let nums = [None, Some(2f64.powi(38) * ((1u64 << 53) - 1) as f64), Some(1.0)];
    let rows = 2_500_000;
    let codes: Vec<u32> = (0..rows).map(|r| if r == 7 { 2 } else { 1 }).collect();
    let by = vec![1u32; rows];
    let key = Key::new(vec![KeyPart {
        codes: Col::Plain(&by),
        lut: None,
        card: 40_000,
    }])
    .unwrap();
    let mut want = RealSum::NEW;
    want.add_times(nums[1].unwrap(), rows as u64 - 1);
    want.add(1.0);
    let col = Col::Plain(&codes);
    let grid = RealValues::grid(&nums, rows).unwrap();
    set_threads(Some(1));
    for values in [
        RealValues::of_codes(grid, &nums),
        RealValues::of_rows(grid, &nums, col).unwrap(),
    ] {
        let got = real_sums(&Selection::all(rows), &key, col, &values, usize::MAX, None).unwrap();
        assert_eq!(got.get(1).1, rows as u64);
        assert_eq!(grid.value(got.get(1).0).to_bits(), want.value().to_bits());
    }
    set_threads(None);
}

/// Time of a row (`BICRAFT_MICRO_ROWS`, `BICRAFT_SCAN_THREADS`), by groups and by kind of values.
#[test]
#[ignore]
fn reals_micro() {
    let env = |k: &str, or: usize| {
        bicraft_env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(or)
    };
    let rows = env("BICRAFT_MICRO_ROWS", 2_000_000);
    let mut x = 77u64;
    for card in [1_000u64, 9_000, 1 << 20] {
        let nums: Vec<Option<f64>> = (0..card)
            .map(|c| (c > 0).then(|| (random(&mut x) % 100_000_000) as f64 / 100.0))
            .collect();
        let codes: Vec<u32> = (0..rows).map(|_| (random(&mut x) % card) as u32).collect();
        let col = Col::Plain(&codes);
        let grid = RealValues::grid(&nums, rows).unwrap();
        let ways = [
            ("by code", RealValues::of_codes(grid, &nums)),
            ("by row", RealValues::of_rows(grid, &nums, col).unwrap()),
            (
                "in parts",
                RealValues::beside(grid, &nums, col, RealValues::row_form(&nums)).unwrap(),
            ),
        ];
        for groups in [1u64, 10, 60, 1_000, 5_000, 200_000, 1_000_000] {
            // (sixty groups, one of which has nearly all the rows)
            let mut of = |g: u64| match (g, random(&mut x)) {
                (60, r) if !r.is_multiple_of(20) => 0,
                (g, r) => (r / 20 % g) as u32,
            };
            let by: Vec<u32> = (0..rows).map(|_| of(groups)).collect();
            let key = match groups {
                1 => Key::single(),
                _ => Key::new(vec![KeyPart {
                    codes: Col::Plain(&by),
                    lut: None,
                    card: groups as usize,
                }])
                .unwrap(),
            };
            let some: Vec<u32> = (0..rows).map(|_| (random(&mut x) % 23) as u32).collect();
            let kept: Vec<bool> = (0..23).map(|k| k >= 14).collect();
            let part = Selection {
                preds: vec![Pred {
                    codes: Col::Plain(&some),
                    allowed: &kept,
                }],
                ..Selection::all(rows)
            };
            let all = Selection::all(rows);
            let asked = ways
                .iter()
                .flat_map(|w| [(w, (&all, "all")), (w, (&part, "a part"))]);
            for ((way, values), (sel, of)) in asked {
                let best = (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        std::hint::black_box(real_sums(sel, &key, col, values, usize::MAX, None).unwrap());
                        t.elapsed().as_secs_f64()
                    })
                    .fold(f64::MAX, f64::min);
                println!(
                    "{card} values, {groups} groups, {way}, {of}: {:.2} ms, {:.2} ns a row",
                    best * 1e3,
                    best * 1e9 / rows as f64
                );
            }
        }
    }
}

/// The numbers read from the rows are held as those of their codes are; one that is no number, or infinite, is not.
#[test]
fn numbers_read_by_row_are_held_as_those_of_codes() {
    let rows = 150_000usize;
    let number = |i: usize| match i % 1_000 {
        3 => None,
        i => Some(i as f64 * 0.37 - 50.0),
    };
    let codes: Vec<u32> = (0..rows).map(|i| (i * 7_919 % 90_000) as u32).collect();
    for odd in [None, Some(-0.0), Some(f64::INFINITY), Some(f64::NAN)] {
        let mut nums: Vec<Option<f64>> = (0..90_000).map(number).collect();
        if let Some(odd) = odd {
            nums[77] = Some(odd);
        }
        let read = |from: usize, out: &mut [f64]| {
            for (o, c) in out.iter_mut().zip(&codes[from..]) {
                *o = nums[*c as usize].unwrap_or(f64::from_bits(Added::NO_REAL));
            }
        };
        let read = RealValues::of_read(rows, read);
        let of = RealValues::grid(&nums, rows);
        let of = of.map(|grid| RealValues::of_rows(grid, &nums, Col::Plain(&codes)).unwrap());
        assert_eq!(read.is_some(), of.is_some(), "{odd:?}");
        let (Some((read, blank)), Some(of)) = (read, of) else {
            continue;
        };
        assert!(blank);
        let bits = |v: &RealValues| v.by_rows().iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert!(bits(&read) == bits(&of), "{odd:?}");
        assert_eq!(read.keeps_every_row(), odd.is_none());
        assert_eq!((read.most(), read.wholes()), (of.most(), of.wholes()));
    }
}

#[test]
fn a_number_in_parts_is_the_same_number() {
    // (the last ones: not the double nearest to a decimal number, too many parts, no number)
    let odd = [0.1 + 0.2, 1e10 + 0.01, 2f64.powi(-30), f64::INFINITY, f64::NAN];
    let even = [0.0, -0.0, 0.07, -1.1, 19.99, 21_474_836.47, -21_474_836.47];
    let codes: Vec<u32> = (0..even.len() as u32 + 1).collect();
    let col = Col::Plain(&codes);
    let by_code: Vec<Option<f64>> = std::iter::once(None).chain(even.map(Some)).collect();
    assert_eq!(RealValues::row_form(&by_code).bytes(), 4);
    let grid = RealValues::grid(&by_code, codes.len()).unwrap();
    let made = RealValues::beside(grid, &by_code, col, RealValues::row_form(&by_code)).unwrap();
    let mut room = Vec::new();
    let read = made.rows_at(0, codes.len(), &mut room);
    let own: Vec<Option<f64>> = read.iter().map(|x| RealValues::present(*x)).collect();
    // (a zero has no sign there, as in every other form)
    assert_eq!(own, by_code);
    for x in odd {
        let with: Vec<Option<f64>> = by_code.iter().copied().chain([Some(x)]).collect();
        assert_eq!(RealValues::row_form(&with).bytes(), 8, "{x}");
    }
}

/// The numbers of the rows are each in its place where a thread asked for the grid of the values before, as every question on a
/// large table does: under the cuts of the program that the tests draw, the two loops had one name for two sizes (G1363).
#[test]
fn rows_are_in_their_places_after_the_grid_was_asked() {
    use bicraft_env::seams::{Draw, with};
    let rows = 140_000usize;
    let by_code: Vec<Option<f64>> = (0..rows).map(|i| Some(i as f64 / 7.0)).collect();
    let codes: Vec<u32> = (0..rows as u32).collect();
    let right = |v: &RealValues| {
        let own = v.by_rows();
        let wrong = own.iter().zip(&by_code).filter(|(a, b)| Some(**a) != **b);
        (own.len(), wrong.count())
    };
    with(Some(std::sync::Arc::new(Draw::whole())), || {
        for _ in 0..20 {
            let grid = RealValues::grid(&by_code, rows).unwrap();
            let by_code = RealValues::of_rows(grid, &by_code, Col::Plain(&codes)).unwrap();
            assert_eq!(right(&by_code), (rows, 0), "by their codes");
            let read = |from: usize, out: &mut [f64]| {
                out.iter_mut()
                    .enumerate()
                    .for_each(|(k, o)| *o = (from + k) as f64 / 7.0);
            };
            let (as_read, _) = RealValues::of_read(rows, read).unwrap();
            assert_eq!(right(&as_read), (rows, 0), "as they were read");
        }
    });
}

/// Numbers read from the rows take four bytes each in the parts that all of them are whole numbers of, those of the last rows too;
/// one that is in no parts makes them take eight. A few rows are read as all of them are.
#[test]
fn numbers_read_by_row_are_held_in_the_parts_of_all_of_them() {
    let rows = 200_000usize;
    let last = |x: f64| move |i: usize| if i == rows - 3 { x } else { i as f64 - 70_000.0 };
    for (number, bytes) in [
        (&last(5.0) as &(dyn Fn(usize) -> f64 + Sync), 4),
        (&last(0.5), 4),
        (&last(0.123), 4),
        (&last(-0.0), 4),
        (&last(1.0 / 3.0), 8),
        (&last(1e10), 8),
    ] {
        let all: Vec<f64> = (0..rows)
            .map(|i| {
                if i % 1_000 == 3 {
                    RealValues::NONE
                } else {
                    number(i)
                }
            })
            .collect();
        let read = |from: usize, out: &mut [f64]| {
            for (k, o) in out.iter_mut().enumerate() {
                let i = from + k;
                *o = if i % 1_000 == 3 {
                    f64::from_bits(Added::NO_REAL)
                } else {
                    number(i)
                };
            }
        };
        let (made, blank) = RealValues::of_read(rows, read).unwrap();
        let odd = number(rows - 3);
        assert_eq!(made.bytes(), rows * bytes, "{odd}");
        assert!(blank);
        assert_eq!(made.keeps_every_row(), odd.to_bits() != (-0.0f64).to_bits());
        let by_rows = made.by_rows();
        for (r, (x, want)) in by_rows.iter().zip(&all).enumerate() {
            let none = r % 1_000 == 3;
            assert_eq!(
                (RealValues::present(*x).is_none(), *x),
                (none, *want),
                "row {r}, {odd}"
            );
        }
        // (rows that follow one another, some that do not, and one that is not here)
        for (some, here) in [
            ((900..1_100).collect::<Vec<u32>>(), true),
            (vec![1, 3, 2_003, 199_997], true),
            (Vec::new(), true),
            (vec![3, 200_000], false),
        ] {
            let mut out = vec![7.0];
            assert_eq!(made.read_rows(&some, -1.0, &mut out), here);
            let want = some.iter().map(|r| match r % 1_000 {
                0 if !here => -1.0,
                3 => -1.0,
                _ => all[*r as usize],
            });
            let want: Vec<f64> = std::iter::once(7.0).chain(want).collect();
            assert_eq!(out, want, "{odd}, {here}");
        }
    }
}

/// Time to read the numbers of the rows of a block, in eight bytes and in four.
#[test]
#[ignore]
fn read_rows_micro() {
    let rows = 2_000_000usize;
    let nums: Vec<Option<f64>> = (0..rows)
        .map(|i| Some((i * 7_919 % 90_001) as f64 / 100.0))
        .collect();
    let codes: Vec<u32> = (0..rows as u32).collect();
    let grid = RealValues::grid(&nums, rows).unwrap();
    let every: Vec<u32> = (0..BLOCK as u32).collect();
    let some: Vec<u32> = (0..BLOCK as u32).map(|i| i * 2).collect();
    for form in [RowForm::WHOLE, RealValues::row_form(&nums)] {
        let bytes = form.bytes();
        let held = RealValues::beside(grid, &nums, Col::Plain(&codes), form).unwrap();
        for (what, list) in [("all", &every), ("some", &some)] {
            for none in [RealValues::NONE, f64::NAN] {
                let mut list = list.clone();
                let mut out = Vec::new();
                let t = std::time::Instant::now();
                let mut read = 0usize;
                while held.read_rows(&list, none, &mut out) {
                    std::hint::black_box(&out);
                    out.clear();
                    read += list.len();
                    list.iter_mut().for_each(|r| *r += BLOCK as u32);
                }
                let took = t.elapsed().as_secs_f64() * 1e9 / read as f64;
                println!("{bytes} bytes, {what} rows, none {none}: {took:.2} ns a row");
            }
        }
    }
}

/// A number made of its parts by multiplying is the double that the division gives, for the numbers near the ends and many others.
#[test]
fn a_number_of_parts_is_multiplied_as_it_is_divided() {
    let mut x = 0x9A27_u64;
    for parts in Parts::tried() {
        let near = (0..2_000).flat_map(|i| [i, i32::MAX - i, -i, -i32::MAX + i]);
        let drawn = (0..3_000_000).map(|_| (random(&mut x) >> 32) as u32 as i32);
        let held: Vec<u32> = (near.chain(drawn)).map(|n| n as u32 ^ TURN).chain([0]).collect();
        let part = 1.0 / parts.0;
        for h in &held {
            let (a, b) = (parts.number(*h), parts.multiplied(*h, part));
            assert_eq!(a.to_bits(), b.to_bits(), "{h} in {parts:?}");
        }
        let mut made = vec![7.0];
        parts.numbers(&held, RealValues::NONE, &mut made);
        let same = held.iter().zip(&made[1..]);
        assert!(same.clone().count() == held.len() && made.len() == held.len() + 1);
        assert!(
            same.into_iter()
                .all(|(h, x)| parts.number(*h).to_bits() == x.to_bits())
        );
    }
}

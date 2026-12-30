//! The combinations rows hold ([`Combined`]) and the sums of doubles by many groups
//! ([`float_sums`]) against naive loops, on random shapes; their micro-bench:
//! `cargo test --release -p bicraft-scan groups_edges_micro -- --ignored --nocapture`.

#![allow(clippy::indexing_slicing)]
use std::collections::BTreeMap;
use std::time::Instant;

use super::*;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// `n` codes below `card`; `skew`: half of the rows hold one code; `sorted`: ascending.
fn codes(seed: u64, n: usize, card: u32, skew: bool, sorted: bool) -> Vec<u32> {
    let mut out: Vec<u32> = (0..n as u64)
        .map(|i| {
            let x = splitmix(seed ^ i);
            match skew && x.is_multiple_of(2) {
                true => card / 2,
                false => ((x >> 8) % u64::from(card.max(1))) as u32,
            }
        })
        .collect();
    if sorted {
        out.sort_unstable();
    }
    out
}

/// A grouping column: the codes of the rows, the table they are read through, how many it gives.
type Column = (Vec<u32>, Option<Vec<u32>>, usize);

fn check_combined(columns: &[Column], keep: &[bool]) {
    let n = keep.len();
    let packed: Vec<Packed> = columns
        .iter()
        .map(|(c, _, _)| kernel_tests::pack_rle(c, 5_000))
        .collect();
    for as_packed in [false, true] {
        let parts: Vec<KeyPart<'_>> = columns
            .iter()
            .zip(&packed)
            .map(|((c, lut, card), p)| KeyPart {
                codes: if as_packed { Col::Packed(p) } else { Col::Plain(c) },
                lut: lut.as_deref(),
                card: *card,
            })
            .collect();
        let sel = Selection {
            rows: n,
            masks: vec![keep],
            ..Selection::default()
        };
        let kept = keep.iter().filter(|k| **k).count();
        let got = Combined::of(&sel, &parts).expect("fits");
        let code = |r: usize| -> Vec<u32> {
            columns
                .iter()
                .map(|(c, lut, _)| lut.as_ref().map_or(c[r], |l| l[c[r] as usize]))
                .collect()
        };
        // (each with its number, in the order of the first rows, and how many rows hold it)
        let mut want: BTreeMap<Vec<u32>, usize> = BTreeMap::new();
        let mut held: Vec<u32> = Vec::new();
        for r in (0..n).filter(|r| keep[*r]) {
            let next = want.len();
            let i = *want.entry(code(r)).or_insert(next);
            held.resize(want.len(), 0);
            held[i] += 1;
        }
        // (the same in the order of the codes, where there may be a bit for each: a number leads to the first row's)
        let other = Combined::numbered(&sel, &parts, kept).expect("fits");
        assert_eq!((other.len(), other.rows()), (want.len(), kept));
        for (at, (k, first)) in want.iter().enumerate() {
            let own = if other.by_codes() { at } else { *first };
            assert_eq!(other.id(k.iter().copied()), Some(own));
        }
        let order = other.first_rows(&sel);
        assert_eq!(order.is_some(), other.by_codes());
        for (at, (row, own)) in order.into_iter().flatten().enumerate() {
            assert_eq!((want[&code(row as usize)], other.ids()[row as usize]), (at, own));
        }
        assert_eq!((got.len(), got.rows()), (want.len(), kept));
        assert_eq!(got.counts(), Some(held.as_slice()));
        let mut own = Vec::new();
        for (k, i) in &want {
            assert_eq!(got.id(k.iter().copied()), Some(*i));
            got.codes(*i, &mut own);
            assert_eq!(&own, k);
        }
        for r in 0..n {
            let id = got.ids()[r] as usize;
            assert_eq!(id, if keep[r] { want[&code(r)] } else { 0 }, "row {r}");
            // (a combination no row holds, or a code the column has not)
            let mut other = code(r);
            other[0] = (other[0] + 1) % columns[0].2 as u32;
            assert_eq!(got.id(other.iter().copied()), want.get(&other).copied());
            other[0] = columns[0].2 as u32;
            assert_eq!(got.id(other.iter().copied()), None);
        }
    }
}

#[test]
pub(super) fn combinations_are_numbered_in_the_order_of_their_first_rows() {
    for case in 0..12u64 {
        let r = |k: u64| splitmix(case * 31 + k);
        // (past 128 Ki rows the ranges go to the workers)
        let n = [0, 1, 700, 40_000, 140_000][(r(1) % 5) as usize].max((case == 0) as usize * 140_000);
        let columns: Vec<_> = (0..1 + r(2) % 4)
            .map(|c| {
                let card = [1u32, 3, 700, 60_000][(r(10 + c) % 4) as usize];
                let own = codes(r(20 + c), n, card, r(30 + c) % 3 == 0, r(40 + c) % 3 == 0);
                // a lookup to fewer codes, as from a key to its row's city
                let lut = (r(50 + c) % 2 == 0).then(|| codes(r(60 + c), card as usize, 90, false, false));
                let card = if lut.is_some() { 90 } else { card as usize };
                (own, lut, card)
            })
            .collect();
        let out_of = [1, 2, 50][(r(3) % 3) as usize];
        let keep: Vec<bool> = (0..n as u64)
            .map(|i| splitmix(i ^ case).is_multiple_of(out_of))
            .collect();
        check_combined(&columns, &keep);
    }
}

/// One to three rows kept of columns whose combinations need all 64 bits, the greatest of them held.
#[test]
fn a_few_combinations_past_63_bits_are_found() {
    for (columns, card) in [(6, 1_500u32), (4, 60_000)] {
        for n in 1..=5u32 {
            let codes: Vec<u32> = (0..n).map(|i| card - 1 - i).collect();
            let of: Column = (codes, None, card as usize);
            check_combined(&vec![of; columns], &vec![true; n as usize]);
        }
    }
}

#[test]
fn columns_past_64_bits_are_not_numbered() {
    let big = u32::MAX as usize;
    assert!(Combined::fits(&[big, big]));
    assert!(Combined::fits(&[1 << 20, 1 << 11, 1 << 20, 1 << 11]));
    assert!(!Combined::fits(&[big, big, 2]));
    // (no cut in two halves of 32 bits: three numbers read them)
    assert!(Combined::fits(&[1 << 20, 1 << 20, 1 << 20]));
    assert!(!Combined::fits(&[1 << 22, 1 << 22, 1 << 22]));
    assert!(!Combined::fits(&[1 << 33, 2]));
}

#[test]
fn columns_of_many_values_that_no_two_halves_hold_are_numbered_alike() {
    // (told to have far more codes than the rows meet, as the names and birthdays of millions of members)
    let cards: [&[usize]; 4] = [
        &[1 << 20, 1 << 20, 1 << 20],
        &[100_000, 2_500_000, 30_000],
        &[4_096, 4_096, 4_096, 4_096, 4_096],
        &[2, 1 << 20, 9_000, 1 << 20, 500],
    ];
    for (case, cards) in (0u64..).zip(cards) {
        assert_eq!(super::combined::halves(cards), None);
        let r = |k: u64| splitmix(case * 91 + k);
        let n = [150_000usize, 900][(case % 2) as usize];
        let columns: Vec<Column> = (0u64..)
            .zip(cards)
            .map(|(c, card)| (codes(r(c), n, *card as u32, c == 1, case == 2), None, *card))
            .collect();
        for out_of in [1, 2, 40] {
            let keep: Vec<bool> = (0..n as u64)
                .map(|i| splitmix(i ^ r(9)).is_multiple_of(out_of))
                .collect();
            check_combined(&columns, &keep);
        }
    }
}

#[test]
fn double_sums_by_many_groups_have_the_bits_of_the_ordered_scan() {
    for case in 0..10u64 {
        let r = |k: u64| splitmix(case * 57 + k);
        let n = [1usize, 5_000, 70_000, 300_000][(r(1) % 4) as usize].max((case < 2) as usize * 300_000);
        let groups = [1u32, 40, 5_000, 90_000][(r(2) % 4) as usize].max((case == 0) as u32 * 90_000);
        let by = codes(r(3), n, groups, case % 3 == 0, case % 4 == 1);
        let vals = codes(r(4), n, 3_000, false, false);
        // values that do not add up exactly, some whose sums lose the digits of others until they
        // cancel out (so where a morsel ends shows), one in seven blank
        let far = [
            2f64.powi(120),
            -2f64.powi(120),
            2f64.powi(53),
            -2f64.powi(53),
            1.0,
            -3.0,
        ];
        let per_code: Vec<Option<f64>> = (0..3_000u64)
            .map(|c| {
                let x = match far.get((c % 12) as usize) {
                    Some(far) => *far,
                    None => (splitmix(c) as f64) * 1e-13 * if c % 2 == 0 { -1.0 } else { 1e6 },
                };
                (c % 7 != 0).then_some(x)
            })
            .collect();
        let keep: Vec<bool> = (0..n as u64)
            .map(|i| !splitmix(i ^ case).is_multiple_of(5))
            .collect();
        let sel = Selection {
            rows: n,
            masks: if case % 2 == 0 { vec![&keep] } else { Vec::new() },
            ..Selection::default()
        };
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&by),
            lut: None,
            card: groups as usize,
        }])
        .unwrap();
        let want = scan_ordered(&sel, &key, Some(Col::Plain(&vals)), 1, || {
            FloatSums::new(groups as usize, &per_code)
        })
        .unwrap();
        for threads in [1, 3, 8] {
            set_threads(Some(threads));
            // (all the rows at once, then two morsels and one at a time)
            for step in [n, 2 * MORSEL.get(), MORSEL.get()] {
                let got = ordered::by_windows(&sel, &key, Col::Plain(&vals), &per_code, step).unwrap();
                assert_eq!(got.counts, want.counts);
                for (g, x) in got.sums.iter().enumerate() {
                    assert_eq!(x.to_bits(), want.total(g).to_bits(), "case {case}, group {g}");
                }
            }
        }
        set_threads(None);
    }
}

/// Times of both kernels beside those they replace.
#[test]
#[ignore]
fn groups_edges_micro() {
    let n = env_rows("BICRAFT_MICRO_ROWS").unwrap_or(4_000_000);
    let time = |f: &dyn Fn()| {
        let mut t: Vec<f64> = (0..5)
            .map(|_| {
                let s = Instant::now();
                f();
                s.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        t.sort_by(f64::total_cmp);
        t[2]
    };
    let sel = Selection::all(n);
    let vals = codes(5, n, 400_000, false, false);
    let per_code: Vec<Option<f64>> = (0..400_000).map(|c| Some(f64::from(c) * 0.013)).collect();
    println!("{n} rows, {} threads", configured_threads());
    for groups in [12u32, 1_000, 5_000, 20_000, 50_000, 200_000, 1_000_000] {
        let by = codes(3, n, groups, false, false);
        let part = KeyPart {
            codes: Col::Plain(&by),
            lut: None,
            card: groups as usize,
        };
        let key = Key::new(vec![part]).unwrap();
        let states = groups as usize * 24 * morsel_count(n);
        let ordered = (states <= 2 << 30).then(|| {
            time(&|| {
                let threads = threads_for(n, groups as usize * 24);
                scan_ordered(&sel, &key, Some(Col::Plain(&vals)), threads, || {
                    FloatSums::new(groups as usize, &per_code)
                })
                .unwrap();
            })
        });
        let ranged = time(&|| {
            float_sums(&sel, &key, Col::Plain(&vals), &per_code).unwrap();
        });
        let ints: Vec<Option<i64>> = (0..400_000).map(Some).collect();
        let whole = time(&|| {
            scan_groups(&sel, &key, Some(Col::Plain(&vals)), 24, |len| {
                IntSums::new(len, &ints)
            })
            .unwrap();
        });
        println!(
            "doubles by {groups}: a sink per morsel {ordered:.0?} ms, by ranges {ranged:.0} ms; integers {whole:.0} ms"
        );
    }
    for (a, b, c) in [
        (100_000u32, 2_000u32, 1u32),
        (400_000, 2_000, 1_826),
        (12, 60, 1),
        (430, 507, 1),
        (2_000, 5_000, 1),
        (10_000, 3_000, 1),
        (10_000, 7_000, 1),
    ] {
        let cols = [
            codes(1, n, a, false, false),
            codes(2, n, b, false, false),
            codes(3, n, c, false, false),
        ];
        let parts: Vec<KeyPart<'_>> = cols
            .iter()
            .zip([a, b, c])
            .map(|(x, card)| KeyPart {
                codes: Col::Plain(x),
                lut: None,
                card: card as usize,
            })
            .collect();
        let ms = time(&|| {
            Combined::of(&sel, &parts).unwrap();
        });
        let of = Combined::of(&sel, &parts).unwrap();
        println!("{a} x {b} x {c}: {} combinations in {ms:.0} ms", of.len());
    }
}

/// The states of several workers, large enough to be folded by all of them, are the state of one.
#[test]
pub(super) fn large_states_are_those_of_one_worker() {
    let rows = 700_000usize;
    let mut r = 11u64;
    let mut next = |n: usize| {
        r = r
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        ((r >> 33) % n as u64) as u32
    };
    let (groups, card) = (7usize, 9_000usize);
    let g: Vec<u32> = (0..rows).map(|_| next(groups)).collect();
    let v: Vec<u32> = (0..rows).map(|_| next(card)).collect();
    let wide: Vec<u32> = (0..rows).map(|_| next(60_000)).collect();
    let nums: Vec<Option<f64>> = (0..card).map(|i| (i % 5 > 0).then_some(i as f64 / 7.0)).collect();
    let ints: Vec<Option<i64>> = (0..card).map(|i| (i % 5 > 0).then_some(i as i64 - 99)).collect();
    let rank: Vec<u32> = (0..card as u32).rev().collect();
    let all = Selection::all(rows);
    let part = |codes, card| KeyPart {
        codes: Col::Plain(codes),
        lut: None,
        card,
    };
    let (few, many) = (
        Key::new(vec![part(&g, groups)]).unwrap(),
        Key::new(vec![part(&wide, 60_000)]).unwrap(),
    );
    let of = |threads: usize| {
        let col = Some(Col::Plain(v.as_slice()));
        let h = scan(&all, &few, col, threads, || {
            Histogram::new(groups, card, usize::MAX).unwrap()
        })
        .unwrap();
        let t = scan(&all, &many, col, threads, || Tally::new(60_000)).unwrap();
        let f = scan(&all, &many, col, threads, || FirstRow::new(60_000)).unwrap();
        let b = scan(&all, &many, col, threads, || BlankCounts::new(60_000)).unwrap();
        let i = scan(&all, &many, col, threads, || IntSums::new(60_000, &ints)).unwrap();
        let k = scan(&all, &many, col, threads, || Ranks::new(60_000, &rank)).unwrap();
        let d = scan(&all, &few, col, threads, || {
            Distinct::new(groups, card, usize::MAX).unwrap()
        })
        .unwrap();
        // (in the order of the morsels: to the same bits)
        let s = scan_ordered(&all, &many, col, threads, || FloatSums::new(60_000, &nums)).unwrap();
        let sums: Vec<u64> = (0..60_000).map(|g| s.total(g).to_bits()).collect();
        (
            (h.counts, t.counts, t.first, f.0),
            (b.nonblank, b.blank, i.sums, i.counts),
            (k.min, k.max, k.seen, d.bits),
            (sums, s.counts),
        )
    };
    let one = of(1);
    assert!(of(4) == one && of(3) == one);
}

/// The counts of a column whose segments are long, packed or in runs, do not depend on who counts
/// them.
#[test]
pub(super) fn counts_by_pieces_are_the_counts_of_the_rows() {
    // (runs of 1 to 40 rows: long ones and stretches of short ones)
    let codes: Vec<u32> = (0..700_000u32).map(|i| (i / (1 + i / 1000 % 40)) % 300).collect();
    let mut want = vec![0u64; 300];
    codes.iter().for_each(|c| want[*c as usize] += 1);
    let p = super::tests::pack(&codes, 230_000);
    for threads in 1..6 {
        assert_eq!(p.counts_parallel(300, threads), want, "{threads}");
    }
}

/// Rows put together by group, in windows or all at once, reach a sink as those of a plain scan do.
#[test]
pub(super) fn routed_rows_are_those_of_a_plain_scan() {
    let n = 300_000;
    let (a, b, v) = (
        codes(1, n, 5_000, true, false),
        codes(2, n, 7, false, false),
        codes(3, n, 50, false, false),
    );
    let keep: Vec<bool> = (0..n as u64).map(|r| !splitmix(r).is_multiple_of(5)).collect();
    let per_code: Vec<Option<i64>> = (0..50).map(|c| (c % 9 != 0).then_some(c * 3 - 40)).collect();
    let part = |codes, card| KeyPart {
        codes: Col::Plain(codes),
        lut: None,
        card,
    };
    let key = Key::new(vec![part(&a, 5_000), part(&b, 7)]).unwrap();
    let sel = Selection {
        rows: n,
        masks: vec![&keep],
        ..Selection::default()
    };
    let make = || IntSums::new(key.groups(), &per_code);
    let want = scan(&sel, &key, Some(Col::Plain(&v)), 1, make).unwrap();
    for threads in [1, 3] {
        set_threads(Some(threads));
        for (per, most) in [(1, usize::MAX), (1_000, 1 << 20), (usize::MAX >> 1, usize::MAX)] {
            let got = routed::routed_in(&sel, &key, Some(Col::Plain(&v)), (per, most), threads, make);
            let got = got.unwrap();
            assert!(
                got.sums == want.sums && got.counts == want.counts,
                "{threads} {per}"
            );
        }
    }
    set_threads(None);
}

/// States large beside the rows are cut by ranges of groups when every row is read, and are the workers' own
/// under a filter, which may keep few of them.
#[test]
fn a_filtered_scan_is_not_partitioned_for_the_rows_it_drops() {
    set_threads(Some(4));
    let (rows, bytes) = (1 << 21, RANGED_MIN_BYTES.get() - 1);
    let keep = [true];
    let all = Selection::all(rows);
    let some = Selection {
        rows,
        masks: vec![&keep],
        ..Selection::default()
    };
    let whole = whole_states(&all, bytes, usize::MAX);
    let filtered = whole_states(&some, bytes, usize::MAX);
    // (never more than what the states may hold)
    let capped = whole_states(&some, bytes, bytes - 1);
    set_threads(None);
    assert_eq!((whole, filtered, capped), (None, Some(2), None));
}

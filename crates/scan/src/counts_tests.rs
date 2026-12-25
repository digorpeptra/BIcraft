//! The rows per value of each group against a count of the rows one by one, and their time.
#![allow(clippy::indexing_slicing)]

use std::collections::BTreeMap;

use super::super::kernel_tests::splitmix;
use super::super::tests::pack;
use super::super::{KeyPart, set_threads};
use super::*;

/// Rows over several tasks, few and many groups and codes, codes crowded on a few of them, more
/// pairs than 32 bits number, a group without rows.
#[test]
fn value_counts_match_a_naive_count() {
    let mut seed = 11u64;
    let mut next = |n: u64| {
        seed = splitmix(seed);
        seed % n
    };
    for (n, groups, card, crowded) in [
        (0usize, 3u64, 5u64, false),
        (5000, 1, 7, false),
        (150_000, 1, 1 << 22, false),
        (150_000, 40, 90_000, false),
        (150_000, 40, 90_000, true),
        (150_000, 3000, 50, false),
        (150_000, 1 << 20, 1 << 24, true),
    ] {
        let keys: Vec<u32> = (0..n).map(|_| next(groups) as u32).collect();
        let vals: Vec<u32> = (0..n)
            .map(|_| {
                let of = if crowded && next(10) > 0 { 3 } else { card };
                next(of) as u32
            })
            .collect();
        let packed = pack(&vals, 4096);
        let kept: Vec<bool> = (0..n).map(|_| next(10) > 0).collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&keys),
            lut: None,
            card: groups as usize + 1,
        }])
        .unwrap();
        for filtered in [false, true] {
            let mut sel = Selection::all(n);
            if filtered {
                sel.masks.push(&kept);
            }
            let mut want = BTreeMap::new();
            for i in (0..n).filter(|i| !filtered || kept[*i]) {
                *want.entry((keys[i] as usize, vals[i])).or_insert(0u64) += 1;
            }
            let want: Vec<_> = want.into_iter().collect();
            for threads in [1, 3] {
                set_threads(Some(threads));
                let got = value_counts(&sel, &key, Col::Packed(&packed), card as usize).unwrap();
                set_threads(None);
                let of = |g: usize| got.group(g).map(move |(c, k)| ((g, c), k));
                let got: Vec<_> = (0..got.groups()).flat_map(of).collect();
                assert!(
                    got == want,
                    "{n} rows, {groups} groups, {card} codes, {threads} threads"
                );
            }
        }
    }
}

/// `cargo test --release -p bicraft-scan counts_micro -- --ignored --nocapture`: lists beside a
/// histogram, for more or fewer places than rows (`BICRAFT_MICRO_ROWS`, 1 M).
#[test]
#[ignore = "times the kernels"]
fn counts_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    for (groups, card) in [
        (1usize, 1usize << 20),
        (12, 1000),
        (12, 20_000),
        (12, 80_000),
        (12, 200_000),
        (12, 10_000_000),
        (1000, 200),
        (1000, 1000),
        (1000, 4000),
        (1000, 1_000_000),
        (100_000, 40),
        (100_000, 1_000_000),
    ] {
        let keys: Vec<u32> = (0..n)
            .map(|i| (splitmix(i as u64) % groups as u64) as u32)
            .collect();
        let vals: Vec<u32> = (0..n)
            .map(|i| (splitmix(i as u64 ^ 0x9E37) % card as u64) as u32)
            .collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&keys),
            lut: None,
            card: groups,
        }])
        .unwrap();
        let sel = Selection::all(n);
        let time = |f: &mut dyn FnMut()| {
            let mut all: Vec<f64> = (0..7)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            all.sort_by(f64::total_cmp);
            all[3]
        };
        let lists = time(&mut || {
            std::hint::black_box(value_counts(&sel, &key, Col::Plain(&vals), card));
        });
        let slots = groups * card;
        let table = (slots <= 1 << 22).then(|| {
            time(&mut || {
                std::hint::black_box(crate::scan_groups(
                    &sel,
                    &key,
                    Some(Col::Plain(&vals)),
                    card * 8,
                    |len| crate::Histogram::new(len, card, usize::MAX).unwrap(),
                ));
            })
        });
        println!(
            "{groups:>7} groups × {card:>9} codes ({:>7.2} places a row): lists {lists:7.2} ms, histogram {table:7.2?} ms",
            slots as f64 / n as f64
        );
    }
}

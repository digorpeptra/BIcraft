//! Tests of the order of many rows by a key ([`super`]).

use super::*;

/// The same, by a sort.
fn sorted(keys: &[u64], dense: bool) -> Vec<u32> {
    let mut all: Vec<u64> = keys.to_vec();
    all.sort_unstable();
    if dense {
        all.dedup();
    }
    keys.iter()
        .map(|k| all.partition_point(|x| x < k) as u32)
        .collect()
}

/// Keys of many shapes: spread, of few values, far from the others, one alone, in order, the wrong way round, as doubles are.
fn drawn(shape: usize, n: usize) -> Vec<u64> {
    let mut turn = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        turn ^= turn << 13;
        turn ^= turn >> 7;
        turn ^= turn << 17;
        turn
    };
    (0..n as u64)
        .map(|i| match shape {
            0 => next(),
            1 => next() % 7,
            2 => next() % 1_000_003,
            3 if i % 1_000 == 0 => u64::MAX.wrapping_sub(next() % 9),
            3 => next() % 50_000,
            4 => 42,
            5 => i,
            6 => u64::MAX.wrapping_sub(i / 3),
            7 => ((next() % 1_000_000) as f64 / 100.0).to_bits(),
            // (more than half of them one key, as the blanks of a column)
            9 => match next() % 5 {
                0 | 1 => ((next() % 1_000_000) as f64 / 100.0).to_bits(),
                _ => 1 << 62,
            },
            // (in order, runs longer than a share among them; and but for the last row)
            10 => (i / 7).min(n as u64 / 9),
            11 if i.wrapping_add(1) == n as u64 => 0,
            11 => i / 40_000,
            _ => 1u64.wrapping_shl((next() % 64) as u32).wrapping_add(next() % 5),
        })
        .collect()
}

#[test]
fn a_rank_is_the_rows_or_the_keys_before() {
    for shape in 0..12 {
        for n in [0, 1, 2, 25, 1_000, 70_000, 300_000] {
            let keys = drawn(shape, n);
            let key = |i: usize| keys.get(i).copied().unwrap_or(0);
            for (told, dense) in [(Told::Rows, false), (Told::Values, true), (Told::Held, false)] {
                let made = before(n, key, None, told);
                assert!(
                    made == Some(sorted(&keys, dense)),
                    "shape {shape}, {n} rows, {told:?}"
                );
            }
            let mut order: Vec<u32> = (0..n as u32).collect();
            order.sort_by_key(|r| key(*r as usize));
            assert!(
                in_order(n, key) == Some(order),
                "shape {shape}, {n} rows in order"
            );
        }
    }
}

#[test]
fn a_row_that_only_asks_is_not_counted() {
    let n = 100_000;
    for shape in 0..10 {
        let keys = drawn(shape, n);
        let key = |i: usize| keys.get(i).copied().unwrap_or(0);
        let weight = |i: usize| (i % 4) as u32;
        let mut counted: Vec<(u64, u32)> = (0..n)
            .map(|i| (key(i), weight(i)))
            .filter(|(_, w)| *w > 0)
            .collect();
        counted.sort_unstable();
        let mut sums = vec![0u32];
        counted
            .iter()
            .for_each(|(_, w)| sums.push(sums.last().unwrap() + w));
        let at = |k: u64| counted.partition_point(|(x, _)| *x < k);
        let made = before_weighed(n, (key, None), weight, Told::Held).unwrap();
        for (i, m) in made.iter().enumerate() {
            let held = counted.get(at(key(i))).is_some_and(|(x, _)| *x == key(i));
            assert_eq!(
                *m,
                if held {
                    sums.get(at(key(i))).copied().unwrap()
                } else {
                    NOT_HELD
                },
                "shape {shape}, row {i}"
            );
        }
    }
}

/// `cargo test --release -p bicraft-scan placed::tests::timed -- --ignored --nocapture`
#[test]
#[ignore = "times, not answers"]
fn timed() {
    for shape in 0..12 {
        let keys = drawn(shape, 10_000_000);
        let key = |i: usize| keys.get(i).copied().unwrap_or(0);
        for _ in 0..2 {
            before(keys.len(), key, None, Told::Rows);
        }
        let t = std::time::Instant::now();
        before(keys.len(), key, None, Told::Rows);
        let ours = t.elapsed();
        let t = std::time::Instant::now();
        drop(before(keys.len(), key, None, Told::Values));
        let dense = t.elapsed();
        let mut other = keys.clone();
        let t = std::time::Instant::now();
        pool::sort(&mut other);
        println!(
            "shape {shape}: ranks {ours:?}, dense {dense:?}, the keys alone sorted by comparing {:?}",
            t.elapsed()
        );
    }
}

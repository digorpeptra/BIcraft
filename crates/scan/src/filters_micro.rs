//! The micro-bench of a filter and a sum: how many rows the filter keeps, how it is written (a range,
//! a list, two columns), what is summed and by how many groups:
//! `cargo test --release -p bicraft-scan filters_micro -- --ignored --nocapture`
//! (`BICRAFT_MICRO_ROWS`, default 10 M; `BICRAFT_MICRO_ONLY` for the cases whose name holds it,
//! `BICRAFT_MICRO_SECONDS` for how long each runs at least).

#![allow(clippy::indexing_slicing)]
use std::time::Instant;

use super::kernel_tests::{Layout, affine, pack_as, splitmix};
use super::*;

#[test]
#[ignore = "a measure, not a check"]
fn filters_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.replace('_', "").parse().ok())
        .unwrap_or(10_000_000);
    let only = bicraft_env::var("BICRAFT_MICRO_ONLY").unwrap_or_default();
    let seconds: f64 = bicraft_env::var("BICRAFT_MICRO_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.12);
    let column = |salt: u64, card: u64| -> Packed {
        let codes: Vec<u32> = (0..n)
            .map(|i| 1 + ((splitmix(i as u64 ^ salt) >> 7) % card) as u32)
            .collect();
        // (as the encoder writes it: one run of bit-packed ids)
        pack_as(&codes, 1 << 20, Layout::Rle)
    };
    let (item, basket, store) = (column(0x51, 1000), column(0xA5, 10), column(0x77, 50));
    let (amount, price) = (column(0x9E37, (1 << 21) - 8), column(0x3C, 60_000));
    let values: Vec<i64> = (0..60_004i64).map(|i| i * 100 - 7).collect();
    let far: Vec<i64> = (0..60_004i64).map(|i| i * 1_000_000_007).collect();
    let valid: Vec<bool> = (0..60_004usize).map(|i| i >= 3).collect();
    let table = |values| IdValues::Table {
        values,
        valid: &valid,
    };
    let allowed = |card: u32, keep: &dyn Fn(u32) -> bool| -> Vec<bool> {
        (0..=card).map(|c| c > 0 && keep(c - 1)).collect()
    };
    let items = [
        ("range 0.1 %", allowed(1000, &|c| c == 500)),
        ("range 10 %", allowed(1000, &|c| (300..400).contains(&c))),
        ("range 50 %", allowed(1000, &|c| c < 500)),
        ("range 90 %", allowed(1000, &|c| c >= 100)),
        ("list 0.3 %", allowed(1000, &|c| c % 400 == 7)),
        ("list 10 %", allowed(1000, &|c| c % 10 == 3)),
        ("list 90 %", allowed(1000, &|c| c % 10 != 3)),
    ];
    let baskets = [
        ("range 30 % of 10", allowed(10, &|c| c >= 7)),
        ("list 50 % of 10", allowed(10, &|c| c % 2 == 0)),
    ];
    let mut filters: Vec<(String, Vec<Pred<'_>>)> = Vec::new();
    for (name, allowed) in &items {
        let codes = Col::Packed(&item);
        filters.push(((*name).to_string(), vec![Pred { codes, allowed }]));
    }
    for (name, allowed) in &baskets {
        let codes = Col::Packed(&basket);
        filters.push(((*name).to_string(), vec![Pred { codes, allowed }]));
    }
    for (a, b) in [(1usize, 0usize), (2, 0), (3, 1), (5, 1)] {
        let preds = vec![
            Pred {
                codes: Col::Packed(&item),
                allowed: &items[a].1,
            },
            Pred {
                codes: Col::Packed(&basket),
                allowed: &baskets[b].1,
            },
        ];
        filters.push((format!("{} and {}", items[a].0, baskets[b].0), preds));
    }
    let region: Vec<u32> = (0..51u32).map(|c| c % 5).collect();
    let family: Vec<u32> = (0..1001u32).map(|c| c % 50).collect();
    let by = |codes, lut, card| {
        Key::new(vec![KeyPart {
            codes: Col::Packed(codes),
            lut: Some(lut),
            card,
        }])
        .unwrap()
    };
    let keys = [
        ("in all", Key::single()),
        ("by 5", by(&store, &region, 5)),
        ("by 50", by(&item, &family, 50)),
    ];
    let sums = [
        ("whole numbers", vec![(&amount, affine())]),
        ("amounts of a table", vec![(&price, table(&values))]),
        ("wide amounts", vec![(&price, table(&far))]),
        ("two columns", vec![(&amount, affine()), (&basket, affine())]),
    ];
    for t in [1usize, configured_threads()] {
        for (filter, preds) in &filters {
            let sel = Selection {
                spans: Vec::new(),
                rows: n,
                preds: preds.clone(),
                masks: Vec::new(),
                none: false,
                found: None,
                kept: None,
            };
            for (by, key) in &keys {
                for (sum, cols) in &sums {
                    let name = format!("{filter} | {by} | {sum}");
                    if !name.contains(&only) {
                        continue;
                    }
                    let mut times: Vec<f64> = Vec::new();
                    let start = Instant::now();
                    while times.len() < 5 || start.elapsed().as_secs_f64() < seconds {
                        let at = Instant::now();
                        std::hint::black_box(SumScan::new(&sel, key, cols, usize::MAX).on(t).run());
                        times.push(at.elapsed().as_secs_f64() * 1e3);
                    }
                    times.sort_by(f64::total_cmp);
                    println!("{t} | {name} | {:.3} | {:.3}", times[times.len() / 2], times[0]);
                }
            }
        }
    }
}

/// The time a data id takes to be unpacked, for each width: in cache, then from memory.
#[test]
#[ignore = "a measure, not a check"]
fn unpack_micro() {
    let mut out = vec![0u32; BLOCK];
    for width in [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32] {
        let mut line = format!("{width:>2} bits:");
        for (rows, runs) in [(1usize << 16, 200), (1 << 24, 5)] {
            let per = 64 / usize::from(width);
            let words: Vec<u64> = (0..rows / per + 1).map(|i| splitmix(i as u64)).collect();
            let base = if width == 32 { 0 } else { 3 };
            let ids = Ids::Bits { width, base, words };
            let mut best = f64::MAX;
            for _ in 0..runs {
                let at = Instant::now();
                for from in (0..rows).step_by(BLOCK) {
                    ids.fill(from, &mut out);
                    std::hint::black_box(&mut out);
                }
                best = best.min(at.elapsed().as_secs_f64() * 1e9 / rows as f64);
            }
            line += &format!(" {best:.3} ns");
        }
        println!("{line}");
    }
}

//! The loops compiled for wider vectors ([`super`]) give what a plain loop gives, at each width the
//! processor has.

#![allow(clippy::indexing_slicing)]
use std::cell::Cell;

use crate::kernel_tests::{Layout, affine, pack_as, splitmix, sum_by_id_multi};
use crate::*;

thread_local! {
    /// The most bits of the vectors on this thread (a scan of one thread stays on it).
    pub(crate) static BITS: Cell<Option<usize>> = const { Cell::new(None) };
}

/// A list of values of a column of many, asked of each row of a block, whatever the vectors read of it: its table, or its bits.
#[test]
fn a_long_list_is_tested_alike_on_every_vector() {
    // (the last value is one of the list: a code far past it must not be taken for it)
    for len in [600_000usize, 1 << 21, 2_500_000] {
        let table: Vec<bool> = (0..len as u64)
            .map(|c| splitmix(c).is_multiple_of(3) || c + 1 == len as u64)
            .collect();
        let bits = in_bits(&Allowed::new(&table), len);
        // (some past the last one)
        let codes: Vec<u32> = (0..4_096u64)
            .map(|i| (splitmix(i ^ 0x720) % (len as u64 + 5_000)) as u32)
            .chain([len as u32 - 1, len as u32, u32::MAX])
            .collect();
        let want: Vec<bool> = codes
            .iter()
            .map(|c| table.get(*c as usize) == Some(&true))
            .collect();
        for width in [128, 256, 512] {
            BITS.set(Some(width));
            let mut ok = vec![true; codes.len()];
            test_each(&mut ok, &codes, &table, &bits);
            BITS.set(None);
            assert_eq!(ok, want, "{len} on {width} bits");
        }
    }
}

/// The rows a filter keeps, their groups and their sums: conditions that keep from one row to all of
/// them, by a range or a list, over columns of 10 to 100,000 values; small ids, and ids whose sum passes
/// 32 bits within a block; values read from the ids or from a table, blanks among them.
#[test]
fn a_filter_and_a_sum_match_a_naive_loop_on_every_vector() {
    let cases: u64 = bicraft_env::var("BICRAFT_KERNEL_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(48);
    for case in 0..cases {
        let r = |k: u64| splitmix(case.wrapping_mul(7_919).wrapping_add(k));
        let n = 2_048 + (r(1) % 9_000) as usize;
        let seg = [2_048usize, 5_000, 1 << 16][(r(2) % 3) as usize];
        let card = [10u32, 60, 900, 4_000, 60_000, 100_000][(case % 6) as usize];
        let column = |salt: u64, card: u32| -> Vec<u32> {
            (0..n)
                .map(|i| 1 + (splitmix(i as u64 ^ r(salt)) % u64::from(card)) as u32)
                .collect()
        };
        let test = column(3, card);
        let key = column(4, 200);
        let most = [200u32, (1 << 21) - 8, 1 << 25, u32::MAX - 9][(r(5) % 4) as usize];
        // (pack_as makes the table of every code: of the widest ids, the data alone)
        let ids: Vec<u32> = column(6, most)
            .into_iter()
            .map(|x| {
                if splitmix(u64::from(x)).is_multiple_of(9) {
                    0
                } else {
                    x
                }
            })
            .collect();
        let few = column(7, 5_000);
        let (ptest, pkey, pfew) = (
            pack_as(&test, seg, [Layout::Plain, Layout::Mixed][(r(10) % 2) as usize]),
            pack_as(&key, seg, Layout::Mixed),
            pack_as(&few, seg, Layout::Mixed),
        );
        let pids = crate::kernel_tests::pack_ids(&ids, seg);
        let part = [
            1u32,
            card / 900,
            card / 15,
            card / 9,
            card / 2,
            card / 8 * 7,
            card,
        ];
        let part = part[(r(8) % 7) as usize].max(1);
        let list = r(9).is_multiple_of(2);
        let allowed: Vec<bool> = (0..=card)
            .map(|c| {
                c > 0
                    && if list {
                        splitmix(u64::from(c)) % u64::from(card) < u64::from(part)
                    } else {
                        c <= part
                    }
            })
            .collect();
        let values: Vec<i64> = (0..5_004i64).map(|i| i * 1_000_003 - 77).collect();
        let valid: Vec<bool> = (0..5_004usize).map(|i| i >= 3 && i % 13 != 4).collect();
        let sel = Selection {
            spans: Vec::new(),
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&ptest),
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            found: None,
            kept: None,
        };
        let lut: Vec<u32> = (0..201u32).map(|c| c % 7).collect();
        let by = Key::new(vec![KeyPart {
            codes: Col::Packed(&pkey),
            lut: Some(&lut),
            card: 7,
        }])
        .unwrap();
        for (key_of, groups) in [(Key::single(), 1usize), (by, 7)] {
            let mut want = [
                (vec![0i128; groups], vec![0u64; groups]),
                (vec![0i128; groups], vec![0u64; groups]),
            ];
            for i in (0..n).filter(|i| allowed[test[*i] as usize]) {
                let g = if groups == 1 {
                    0
                } else {
                    lut[key[i] as usize] as usize
                };
                if ids[i] != 0 {
                    want[0].0[g] += i128::from(ids[i]) + 3;
                    want[0].1[g] += 1;
                }
                let id = few[i] as usize + 3;
                if valid[id] {
                    want[1].0[g] += i128::from(values[id]);
                    want[1].1[g] += 1;
                }
            }
            let table = IdValues::Table {
                values: &values,
                valid: &valid,
            };
            for bits in [128usize, 256, 512] {
                BITS.set(Some(bits));
                let got = sum_by_id_multi(&sel, &key_of, &[(&pids, affine()), (&pfew, table)], 1).unwrap();
                BITS.set(None);
                for (c, (got, want)) in got.iter().zip(&want).enumerate() {
                    assert_eq!(
                        got, want,
                        "case {case}, {groups} groups, column {c}, {bits} bits, {part} of {card} kept"
                    );
                }
            }
        }
    }
}

/// A table of values kept with its column serves a total, then a sum by thousands of groups whose words
/// would be emptied too often: the same values in two halves of 32 bits.
#[test]
fn a_kept_table_of_wide_values_serves_a_total_then_many_groups() {
    let n = 30_000usize;
    let groups: Vec<u32> = (0..n as u64).map(|i| (splitmix(i) % 5_000) as u32).collect();
    let codes: Vec<u32> = (0..n as u64).map(|i| (splitmix(i ^ 0x5A) % 900) as u32).collect();
    let (by, summed) = (
        pack_as(&groups, 1 << 16, Layout::Plain),
        pack_as(&codes, 1 << 16, Layout::Plain),
    );
    let value = |id: usize| {
        let far = (splitmix(id as u64) % (1 << 37)) as i64 - (1 << 36);
        (id >= 3 && !id.is_multiple_of(17)).then_some(far)
    };
    let table = ValueTable::new(summed.lut().len(), value);
    let key = Key::new(vec![KeyPart {
        codes: Col::Packed(&by),
        lut: None,
        card: 5_000,
    }])
    .unwrap();
    for (key, groups_of) in [(&Key::single(), None), (&key, Some(&groups))] {
        let scan = SumScan::new(
            &Selection::all(n),
            key,
            &[(&summed, IdValues::Kept(&table))],
            usize::MAX,
        )
        .on(1)
        .run()
        .unwrap();
        let mut want = vec![(0i128, 0u64); key.groups()];
        for (i, code) in codes.iter().enumerate() {
            let id = if *code == 0 { 2 } else { *code as usize + 3 };
            if let Some(v) = value(id) {
                let w = &mut want[groups_of.map_or(0, |g| g[i] as usize)];
                *w = (w.0 + i128::from(v), w.1 + 1);
            }
        }
        assert_eq!(scan[0].iter().collect::<Vec<_>>(), want);
    }
    assert!(table.bytes() > summed.lut().len() * 8, "both forms are held");
}

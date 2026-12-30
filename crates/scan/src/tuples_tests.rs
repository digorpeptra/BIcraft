//! The combinations of each group against sets of them.
#![allow(clippy::indexing_slicing)]

use std::collections::BTreeSet;

use super::*;
use crate::kernel_tests::{Layout, pack_as, splitmix};
use crate::{Col, IdTable, Packed, Pred, set_threads};

/// Both ways of counting combinations give what a set of the rows gives: one to three columns, some
/// read through a table of codes, two of them from one column, few and many groups, filters, columns
/// in memory and compressed, on one thread and on four.
#[test]
fn combinations_are_those_of_the_rows() {
    let n = 140_000usize;
    let draw = |card: u32, salt: u64| -> Vec<u32> {
        let of = |i: u64| (splitmix(i ^ (salt << 32)) % u64::from(card)) as u32;
        (0..n as u64).map(of).collect()
    };
    let wide = |card: u32| -> Vec<u32> {
        let of = |c: u64| (splitmix(c ^ 77) % 40) as u32;
        (0..u64::from(card)).map(of).collect()
    };
    for (round, (groups, cards)) in [
        (1u32, [300u32, 7, 40]),
        (30, [5_000, 1, 3]),
        (9_000, [60, 11, 2]),
        (7, [90_000, 800, 40]),
    ]
    .into_iter()
    .enumerate()
    {
        let columns = [draw(groups, 1), draw(cards[0], 2), draw(cards[1], 3)];
        let days = draw(100, 4);
        let layout = [Layout::Plain, Layout::Mixed][round % 2];
        let packed: Vec<_> = columns.iter().map(|c| pack_as(c, 1 << 16, layout)).collect();
        let lut = wide(cards[0]);
        for kept in [100u32, 3, 60] {
            let allowed: Vec<bool> = (0..100u32).map(|d| (d * 37) % 100 < kept).collect();
            let on_days = Pred {
                codes: Col::Plain(&days),
                allowed: &allowed,
            };
            let sel = Selection {
                rows: n,
                preds: Vec::from_iter((kept < 100).then_some(on_days)),
                ..Selection::default()
            };
            for in_memory in [true, false] {
                let col = |i: usize| match in_memory {
                    true => Col::Plain(&columns[i]),
                    false => Col::Packed(&packed[i]),
                };
                let part = |i: usize, lut, card: u32| KeyPart {
                    codes: col(i),
                    lut,
                    card: card as usize,
                };
                let by = part(0, None, groups);
                let (own, other) = (part(1, None, cards[0]), part(2, None, cards[1]));
                let through = part(1, Some(&lut[..]), 40);
                for values in [
                    vec![own],
                    vec![through],
                    vec![other, through],
                    vec![own, other, through],
                ] {
                    let code = |p: &KeyPart<'_>, r: usize| match p.lut {
                        Some(l) => l[p.codes.get(r) as usize],
                        None => p.codes.get(r),
                    };
                    let mut want = vec![BTreeSet::new(); groups as usize];
                    for r in (0..n).filter(|r| allowed[days[*r] as usize]) {
                        let held: Vec<u32> = values.iter().map(|p| code(p, r)).collect();
                        want[columns[0][r] as usize].insert(held);
                    }
                    let want: Vec<usize> = want.iter().map(BTreeSet::len).collect();
                    for threads in [1, 4] {
                        set_threads(Some(threads));
                        let counts = combination_counts(&sel, &[by], &values).expect("counted");
                        let counts: Vec<usize> = counts.iter().map(|c| *c as usize).collect();
                        assert!(counts == want, "{round}, {kept} kept, {} columns", values.len());
                        let key = Key::new(vec![by]).expect("a key");
                        let of = Key::new(values.clone()).filter(|v| v.groups() * groups as usize <= 1 << 28);
                        if let Some(of) = of {
                            let bits = combination_bits(&sel, &key, &of).expect("marked");
                            let bits: Vec<usize> =
                                (0..groups as usize).map(|g| bits.count(g).0 as usize).collect();
                            assert!(bits == want, "{round}, {kept} kept, bits");
                        }
                        set_threads(None);
                    }
                }
            }
        }
    }
}

/// A column of whole numbers far apart, blanks among them, is counted by its ids as by its codes.
#[test]
fn values_far_apart_are_counted_by_their_ids() {
    let n = 140_000usize;
    let id = |v: u64| if v == 0 { 2 } else { 3 + v as u32 * 70_001 };
    let values: Vec<u64> = (0..n as u64).map(|i| splitmix(i) % 9_000).collect();
    let groups: Vec<u32> = (0..n as u64).map(|i| (splitmix(!i) % 5) as u32).collect();
    let ids: Vec<u32> = values.iter().map(|v| id(*v)).collect();
    let held: Vec<u32> = (0..9_000).map(id).collect();
    let table = IdTable::new(&held, |k, _| k as u32);
    assert!(table.is_far());
    let far = Packed::with_ids(pack_as(&ids, 1 << 16, Layout::Plain).segments().to_vec(), table);
    let part = |codes, card| KeyPart {
        codes,
        lut: None,
        card,
    };
    let mut want = vec![BTreeSet::new(); 5];
    for (g, v) in groups.iter().zip(&values) {
        want[*g as usize].insert(*v);
    }
    let want: Vec<u64> = want.iter().map(|s| s.len() as u64).collect();
    let sel = Selection::all(n);
    let by = [part(Col::Plain(&groups), 5)];
    let got = combination_counts(&sel, &by, &[part(Col::Packed(&far), 9_000)]);
    assert_eq!(got, Some(want));
}

/// What counting the combinations costs beside the sorted lists of a distinct count, 10 M rows.
#[test]
#[ignore = "a micro-benchmark, not a check"]
fn combinations_micro() {
    let rows = std::env::var("BICRAFT_MICRO_ROWS").ok();
    let n: usize = rows.and_then(|s| s.parse().ok()).unwrap_or(10_000_000);
    let col = |card: u64, salt: u64| {
        let codes: Vec<u32> = (0..n as u64)
            .map(|i| 1 + (splitmix(i ^ (salt << 40)) % card) as u32)
            .collect();
        pack_as(&codes, 1 << 20, Layout::Plain)
    };
    for (groups, card) in [
        (1_000_000usize, 9_000_000usize),
        (15_000, 500_000),
        (60, 1_200_000),
        (1_000_000, 1_600),
    ] {
        let (by, values) = (col(groups as u64, 1), col(card as u64, 2));
        let part = |p, card: usize| KeyPart {
            codes: Col::Packed(p),
            lut: None,
            card: card + 1,
        };
        let (by, values) = (part(&by, groups), part(&values, card));
        let key = Key::new(vec![by]).expect("a key");
        let sel = Selection::all(n);
        let time = |f: &dyn Fn() -> u64| {
            let mut ms: Vec<(f64, u64)> = (0..7)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let x = f();
                    (t.elapsed().as_secs_f64() * 1e3, x)
                })
                .collect();
            ms.sort_by(|a, b| a.0.total_cmp(&b.0));
            ms[3]
        };
        let counted = time(&|| {
            combination_counts(&sel, &[by], &[values])
                .expect("counted")
                .iter()
                .sum()
        });
        let listed = time(&|| {
            let lists = crate::distinct_lists(&sel, &key, values.codes, card + 1).expect("listed");
            lists.codes.len() as u64
        });
        eprintln!("{groups} groups of {card}: counted {counted:.1?} ms, listed {listed:.1?} ms");
    }
}

//! The numbers of each group, and one selected among them, against the rows sorted one group at a
//! time.
#![allow(clippy::indexing_slicing)]

use super::super::kernel_tests::splitmix;
use super::super::tests::pack;
use super::super::{KeyPart, set_threads};
use super::*;

/// Groups of one row to all of them, more groups than parts, a group without rows, codes without a
/// number, numbers in order, in the other one, crowded on a few.
#[test]
fn the_numbers_of_each_group_and_any_of_them_are_those_of_a_sort() {
    let mut seed = 29u64;
    let mut next = |n: u64| {
        seed = splitmix(seed);
        seed % n
    };
    for (n, groups, card, order) in [
        (0usize, 3u64, 5u64, 0),
        (5000, 1, 4000, 0),
        (150_000, 1, 1 << 20, 0),
        (150_000, 1, 1 << 20, 1),
        (150_000, 2, 1 << 20, 2),
        (150_000, 7, 1 << 20, 3),
        (150_000, 255, 60_000, 0),
        (150_000, 256, 60_000, 0),
        (150_000, 5000, 60_000, 0),
        (150_000, 1 << 17, 3, 0),
    ] {
        let keys: Vec<u32> = (0..n).map(|_| next(groups) as u32).collect();
        let vals: Vec<u32> = (0..n as u64)
            .map(|i| match order {
                1 => i as u32,
                2 => (n as u64 - i) as u32,
                3 if next(10) > 0 => 9,
                _ => next(card) as u32,
            })
            .collect();
        let number = |c: u32| (c % 11 != 5).then(|| i64::from(c) * 3 - 70_000);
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
            let mut want = vec![Vec::new(); groups as usize + 1];
            for i in (0..n).filter(|i| !filtered || kept[*i]) {
                want[keys[i] as usize].extend(number(vals[i]));
            }
            want.iter_mut().for_each(|w| w.sort_unstable());
            for threads in [1, 3] {
                set_threads(Some(threads));
                let got = grouped_values(&sel, &key, Col::Packed(&packed), number).unwrap();
                set_threads(None);
                assert_eq!(got.groups(), want.len());
                assert_eq!(got.len(), want.iter().map(Vec::len).sum::<usize>());
                for (g, w) in want.iter().enumerate() {
                    let mut held = got.group(g).to_vec();
                    for k in [0, w.len() / 3, w.len() / 2, w.len().saturating_sub(1), w.len()] {
                        let of = w.get(k).map(|x| (*x, *w.get(k + 1).unwrap_or(x)));
                        assert_eq!(
                            nth(&held, k),
                            of,
                            "{n} rows, {groups} groups, {order}, {k} of {g}"
                        );
                    }
                    held.sort_unstable();
                    assert!(
                        held == *w,
                        "{n} rows, {groups} groups, group {g}, {threads} threads"
                    );
                }
            }
        }
    }
}

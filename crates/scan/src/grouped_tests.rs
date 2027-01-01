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
        (5000, 0, 4000, 0),
        (150_000, 0, 1 << 20, 2),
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
        // (none: one group of them all)
        let keys: Vec<u32> = (0..n).map(|_| next(groups.max(1)) as u32).collect();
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
                    let mut lists = Vec::new();
                    got.lists(g, &mut lists);
                    let mut held = lists.concat();
                    assert_eq!(got.held(g), held.len());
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

/// A number selected among those of several lists, by every worker where they are many, is that of all of them sorted: lists of
/// unlike lengths, an empty one, numbers in order, crowded on a few, and one where the sample misses the place.
#[test]
fn a_number_among_several_lists_is_that_of_a_sort_of_them_all() {
    let mut seed = 31u64;
    let mut next = |n: u64| {
        seed = splitmix(seed);
        seed % n
    };
    for (lens, order) in [
        (&[700usize, 0, 9, 2_000][..], 0),
        (&[5_000, 1, 0, 40_000], 1),
        (&[300_000], 0),
        (&[1, 290_000, 0, 77_777, 3], 1),
        (&[150_001, 200_003], 2),
        (&[150_001, 200_003], 3),
    ] {
        let n: usize = lens.iter().sum();
        let all: Vec<i64> = (0..n as i64)
            .map(|i| match order {
                1 => i - 1_000,
                2 if next(10) > 0 => 9,
                // (every 21st is small, as every number of a sample of these is)
                3 if i % 21 == 0 => -i,
                _ => next(1 << 40) as i64,
            })
            .collect();
        let mut rest = all.as_slice();
        let lists: Vec<&[i64]> = lens
            .iter()
            .map(|l| {
                let (own, after) = rest.split_at(*l);
                rest = after;
                own
            })
            .collect();
        let mut sorted = all.clone();
        sorted.sort_unstable();
        for threads in [1, 3] {
            set_threads(Some(threads));
            for k in [0, 1, n / 3, n / 2, n * 9 / 10, n - 2, n - 1, n] {
                let want = sorted.get(k).map(|x| (*x, *sorted.get(k + 1).unwrap_or(x)));
                assert_eq!(
                    nth_of(&lists, k),
                    want,
                    "{lens:?}, {order}, {k}, {threads} threads"
                );
            }
            set_threads(None);
        }
    }
}

/// Numbers counted for some rows each: the one of any place is that of the rows written out, whether the sample says where it is or a
/// few numbers have nearly all the rows.
#[test]
fn a_number_counted_for_its_rows_is_that_of_the_rows() {
    let mut seed = 37u64;
    let mut next = |n: u64| {
        seed = splitmix(seed);
        seed % n
    };
    for (codes, heavy) in [(1usize, 1), (900, 1), (200_000, 1), (200_000, 5_000_000)] {
        let items: Vec<Option<(i64, u64)>> = (0..codes)
            .map(|c| {
                let rows = if c % 70_001 == 3 { heavy } else { next(4) };
                (c % 9 != 1 && rows > 0).then(|| (next(1 << 20) as i64 - 5_000, rows))
            })
            .collect();
        let mut sorted: Vec<(i64, u64)> = items.iter().flatten().copied().collect();
        sorted.sort_unstable();
        let all: u64 = sorted.iter().map(|(_, n)| n).sum();
        let want = |k: u64| {
            let mut met = 0;
            let held = sorted.iter().find(|(_, n)| {
                met += n;
                k < met
            });
            held.map(|(x, _)| *x)
        };
        for threads in [1, 3] {
            set_threads(Some(threads));
            for part in [0.0, 0.1, 0.5, 0.99, 1.0] {
                let row = |n: u64| n.checked_sub(1).map(|last| (last as f64 * part) as u64);
                let (rows, two) = nth_counted(codes, |c| items[c], part, row).unwrap();
                assert_eq!(rows, all);
                let own = row(all).map(|k| (want(k).unwrap(), want((k + 1).min(all - 1)).unwrap()));
                assert_eq!(two, own, "{codes} codes, {heavy}, {part}, {threads} threads");
            }
            assert_eq!(nth_counted(codes, |c| items[c], 0.5, |_| None), Some((all, None)));
            set_threads(None);
        }
    }
}

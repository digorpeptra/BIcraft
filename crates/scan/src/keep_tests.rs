//! A column kept to some of its rows holds what those rows held, in their order, whatever its
//! segments are made of.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::{Key, KeyPart, Selection, SumScan};

/// A small generator, seeded.
fn next(r: &mut u64) -> u64 {
    *r = r.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *r;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn packed_ids(ids: &[u32], base: u32, max: u32) -> Ids {
    let mut p = Packer::new(base, max);
    ids.iter().for_each(|i| p.push(*i));
    p.finish()
}

/// A segment of `rows` rows of one of three shapes, and its ids.
fn segment(r: &mut u64, rows: usize, shape: u64) -> (Segment, Vec<u32>) {
    let max = 3 + (next(r) % 5000) as u32;
    let any = |r: &mut u64| 2 + (next(r) % u64::from(max - 1)) as u32;
    let (data, ids) = match shape {
        0 => {
            let ids: Vec<u32> = (0..rows).map(|_| any(r)).collect();
            (SegData::Plain(packed_ids(&ids, 2, max)), ids)
        }
        1 => {
            let ids: Vec<u32> = (0..rows as u32).map(|i| 7 + i).collect();
            (SegData::Plain(Ids::Seq { first: 7 }), ids)
        }
        _ => {
            let (mut runs, mut sub, mut ids) = (Vec::new(), Vec::new(), Vec::new());
            while ids.len() < rows {
                let len = (1 + next(r) as usize % 300).min(rows - ids.len());
                let packed = next(r).is_multiple_of(3);
                let id = any(r);
                runs.push(Run {
                    start: ids.len() as u32,
                    len: len as u32,
                    id: if packed { sub.len() as u32 } else { id },
                    packed,
                });
                for _ in 0..len {
                    let id = if packed { any(r) } else { id };
                    if packed {
                        sub.push(id);
                    }
                    ids.push(id);
                }
            }
            let sub = packed_ids(&sub, 2, max);
            (SegData::Rle { runs, sub }, ids)
        }
    };
    let max_id = ids.iter().copied().max().unwrap_or(2);
    let seg = Segment {
        rows,
        data,
        min_id: 2,
        max_id,
    };
    (seg, ids)
}

fn read(segs: Vec<Segment>) -> Vec<u32> {
    let p = Packed::new(segs, Vec::new());
    (0..p.rows()).map(|i| p.get_id(i)).collect()
}

#[test]
fn kept_segments_hold_the_kept_rows_in_order() {
    let mut r = 0x5eed_0484;
    for round in 0..60 {
        let (mut segs, mut ids) = (Vec::new(), Vec::new());
        for k in 0..4 {
            let rows = 1 + next(&mut r) as usize % 5000;
            let (s, i) = segment(&mut r, rows, (k + round) % 3);
            segs.push(s);
            ids.extend(i);
        }
        // from no row to every row, alone or in blocks as a sorted table's
        let (share, block) = (round % 11, [1, 1, 64, 700][round as usize % 4]);
        let mut keep = false;
        let mask: Vec<bool> = (0..ids.len())
            .map(|i| {
                if i % block == 0 {
                    keep = next(&mut r) % 10 < share;
                }
                keep
            })
            .collect();
        let set = RowSet::of_mask(&mask);
        let want: Vec<u32> = ids
            .iter()
            .zip(&mask)
            .filter(|(_, k)| **k)
            .map(|(i, _)| *i)
            .collect();
        let rows: Vec<usize> = mask
            .iter()
            .enumerate()
            .filter(|(_, k)| **k)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(set.len(), want.len());
        assert_eq!(set.iter().collect::<Vec<_>>(), rows);
        let col = Packed::new(segs, Vec::new());
        let kept = set.segments_of(&col).expect("kept");
        assert_eq!(read(kept), want, "round {round}");
        let codes = set.segments_of_codes(&ids, 2).expect("codes");
        let shifted: Vec<u32> = want.iter().map(|i| i + 2).collect();
        assert_eq!(read(codes), shifted, "round {round}");
    }
}

#[test]
fn a_column_of_other_rows_is_refused() {
    let set = RowSet::of_mask(&[true, false, true]);
    assert!(set.segments_of_codes(&[1, 2], 2).is_none());
    let mut r = 1;
    let (seg, _) = segment(&mut r, 5, 0);
    assert!(set.segments_of(&Packed::new(vec![seg], Vec::new())).is_none());
}

/// Some of the rows of a set, told by their place in it, are a set of the same table's rows.
#[test]
fn some_rows_of_a_set_are_a_set() {
    let mut r = 77u64;
    let mask: Vec<bool> = (0..1000).map(|_| next(&mut r).is_multiple_of(3)).collect();
    let all = RowSet::of_mask(&mask);
    let kept: Vec<bool> = (0..all.len()).map(|_| next(&mut r).is_multiple_of(2)).collect();
    let some = all.among(|i| kept[i]);
    let want: Vec<usize> = all
        .iter()
        .zip(&kept)
        .filter(|(_, k)| **k)
        .map(|(row, _)| row)
        .collect();
    assert_eq!(some.iter().collect::<Vec<_>>(), want);
    assert_eq!((some.rows(), some.len()), (1000, want.len()));
}

/// The sums of a column whose numbers are held one a row are those of the numbers, whatever the filter and
/// however many groups; numbers too far apart are not held so.
#[test]
fn numbers_held_by_row_add_up_to_the_same_sums() {
    let mut r = 0x5eed_0810;
    for (n, values, step, least) in [
        (300_000usize, 90_000u64, 1i64, -40_000i64),
        (150_000, 140_000, 30_011, -7),
        (3_000, 2_900, 3, i64::MIN / 2),
    ] {
        let numbers: Vec<Option<i64>> = (0..values as i64)
            .map(|v| (v % 11 != 0).then(|| least + v * step))
            .collect();
        let codes: Vec<u32> = (0..n).map(|_| (next(&mut r) % values) as u32).collect();
        let value = |c: u32| numbers[c as usize];
        let held = ByValue::new(Col::Plain(&codes), &numbers).expect("within 32 bits");
        for (groups, share) in [(1usize, 1u64), (40, 1), (9_000, 1), (40, 3), (9_000, 90)] {
            let by: Vec<u32> = (0..n).map(|_| (next(&mut r) % groups as u64) as u32).collect();
            let keep: Vec<bool> = (0..n).map(|_| next(&mut r).is_multiple_of(share)).collect();
            let key = Key::new(vec![KeyPart {
                codes: Col::Plain(&by),
                lut: None,
                card: groups,
            }])
            .unwrap();
            let sel = Selection {
                rows: n,
                masks: vec![&keep],
                ..Selection::default()
            };
            let mut want = vec![(0i128, 0u64); groups];
            for i in (0..n).filter(|i| keep[*i]) {
                if let Some(x) = value(codes[i]) {
                    let of = &mut want[by[i] as usize];
                    *of = (of.0 + i128::from(x), of.1 + 1);
                }
            }
            let got = SumScan::new(&sel, &key, &[held.summed()], usize::MAX).run();
            let got: Vec<(i128, u64)> = got.expect("sums")[0].iter().collect();
            assert!(got == want, "{n} rows, {groups} groups, one in {share}");
        }
        // (each row gives back its number, and the ids go up with them)
        for (i, code) in codes.iter().enumerate() {
            assert_eq!(held.get(i), value(*code), "row {i} of {n}");
        }
        assert_eq!(held.blank(), codes.iter().any(|c| value(*c).is_none()));
        assert_eq!(held.line().1, step);
        // (read from the rows, whatever the first of them say of the others, and between ends that no row has)
        let ends = |by: i64| {
            let all = || numbers.iter().flatten();
            (all().min().unwrap() - by, all().max().unwrap() + by)
        };
        for by in [0, 1] {
            let read = |from: usize, out: &mut [i64]| {
                for (o, c) in out.iter_mut().zip(&codes[from..]) {
                    *o = value(*c).unwrap_or(Added::NO_WHOLE);
                }
            };
            let read = ByValue::of_read(n, ends(by), read).expect("within 32 bits");
            for (i, code) in codes.iter().enumerate() {
                assert_eq!(read.get(i), value(*code), "row {i} of {n}, read");
            }
            assert_eq!(read.blank(), held.blank());
        }
        let mut far = numbers.clone();
        far.push(numbers.iter().flatten().min().map(|x| x + (step << 32)));
        assert!(ByValue::new(Col::Plain(&codes), &far).is_none());
    }
}

/// The rows a filter keeps are counted by group the same whether they are few in a block, listed, or many, counted beside the
/// others; in few groups, each block in counters of its own, or in many.
#[test]
fn rows_kept_are_counted_the_same_few_or_many() {
    let mut r = 0x5eed_0913;
    let n = 70_001usize;
    for groups in [2usize, 60, 64, 65, 5_000] {
        let by: Vec<u32> = (0..n).map(|_| (next(&mut r) % groups as u64) as u32).collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&by),
            lut: None,
            card: groups,
        }])
        .unwrap();
        for (kept, of) in [(1u64, 500u64), (1, 5), (1, 2), (99, 100)] {
            let keep: Vec<bool> = (0..n).map(|_| next(&mut r) % of < kept).collect();
            let sel = Selection {
                rows: n,
                masks: vec![&keep],
                ..Selection::default()
            };
            let mut want = vec![0u64; groups];
            by.iter()
                .zip(&keep)
                .filter(|(_, k)| **k)
                .for_each(|(g, _)| want[*g as usize] += 1);
            let got = crate::scan_groups(&sel, &key, None, 8, crate::Counts::new).unwrap();
            assert!(got.0 == want, "{groups} groups, {kept} rows kept of {of}");
        }
    }
}

/// Numbers a hundred apart but for a late one are held all the same, to the unit.
#[test]
fn a_number_between_the_others_is_held_too() {
    let rows = 200_000usize;
    let of = |i: usize| if i == 150_001 { 12_345 } else { i as i64 * 100 };
    let read = |from: usize, out: &mut [i64]| (from..).zip(out).for_each(|(i, o)| *o = of(i));
    let held = ByValue::of_read(rows, (0, (rows as i64 - 1) * 100), read).expect("within 32 bits");
    assert!((0..rows).all(|i| held.get(i) == Some(of(i))));
    // (one of them past 32 bits from another, no step between them)
    let far = |from: usize, out: &mut [i64]| {
        (from..)
            .zip(out)
            .for_each(|(i, o)| *o = if i == 9 { 1 << 40 } else { i as i64 })
    };
    assert!(ByValue::of_read(10, (0, 1 << 40), far).is_none());
}

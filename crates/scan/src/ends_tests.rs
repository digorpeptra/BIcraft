//! The ends by group read from data ids are those of the values, whatever the segments, the filters, the
//! number of groups and of threads.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::{Col, IdTable, Ids, KeyPart, Pred, SegData, Segment};

fn next(r: &mut u64) -> u64 {
    *r ^= *r << 13;
    *r ^= *r >> 7;
    *r ^= *r << 17;
    *r
}

/// Rows in the order of their groups: a block of one group has its values taken together.
#[test]
fn ends_of_groups_in_runs_are_those_of_the_values() {
    let mut r = 0xace_u64;
    let rows = 200_000usize;
    // (groups of 3,000 rows, data ids 3 to 72; one of blanks alone)
    let of: Vec<u32> = (0..rows).map(|i| (i / 3_000) as u32 + 1).collect();
    let ids: Vec<u32> = (0..rows)
        .map(|i| match next(&mut r) % 9 {
            0 => 2,
            _ if i / 3_000 == 7 => 2,
            _ => 3 + (next(&mut r) % 9_000) as u32,
        })
        .collect();
    let col = column(&ids, 65_536);
    let groups = crate::kernel_tests::pack_rle(&of, 65_536);
    let card = rows / 3_000 + 2;
    let key = Key::new(vec![KeyPart {
        codes: Col::Packed(&groups),
        lut: None,
        card,
    }])
    .unwrap();
    let all = Selection::all(rows);
    let codes = *col.lut().iter().max().unwrap() as usize + 1;
    let ranks: Vec<u32> = (0..codes as u32).rev().collect();
    let by_id = id_ends(&all, &key, &col, 3, usize::MAX, None).unwrap();
    let by_rank = rank_ends(&all, &key, &col, &ranks, usize::MAX, None).unwrap();
    for g in 0..card {
        let held = || {
            (0..rows)
                .filter(|i| of[*i] as usize == g && ids[*i] > 2)
                .map(|i| ids[i])
        };
        let (lo, hi) = (
            held().min().map(|id| col.code_of(id)),
            held().max().map(|id| col.code_of(id)),
        );
        let met = by_id.seen[g].then(|| {
            (
                by_id.codes[by_id.min[g] as usize],
                by_id.codes[by_id.max[g] as usize],
            )
        });
        assert_eq!(met, lo.zip(hi), "group {g}");
        let ranked = || held().map(|id| ranks[col.code_of(id) as usize]);
        let met = by_rank.seen[g].then(|| (by_rank.min[g], by_rank.max[g]));
        assert_eq!(met, ranked().min().zip(ranked().max()), "group {g} by rank");
    }
}

/// A column of the ids `ids`, 2 a blank, whose codes are in the order the rows meet the values.
fn column(ids: &[u32], rows_a_segment: usize) -> Packed {
    let mut held = ids.to_vec();
    held.sort_unstable();
    held.dedup();
    let mut code_of = std::collections::HashMap::new();
    for id in ids.iter().filter(|id| **id > 2) {
        let n = code_of.len() as u32 + 1;
        code_of.entry(*id).or_insert(n);
    }
    let lut = IdTable::new(&held, |_, id| code_of.get(&id).copied().unwrap_or(0));
    let segs = ids
        .chunks(rows_a_segment)
        .map(|ids| Segment {
            rows: ids.len(),
            min_id: ids.iter().copied().min().unwrap_or(0),
            max_id: ids.iter().copied().max().unwrap_or(0),
            data: SegData::Plain(Ids::Bits {
                width: 32,
                base: 0,
                words: ids
                    .chunks(2)
                    .map(|p| u64::from(p[0]) | (u64::from(p.get(1).copied().unwrap_or(0)) << 32))
                    .collect(),
            }),
        })
        .collect();
    Packed::with_ids(segs, lut)
}

#[test]
fn ends_by_id_are_those_of_the_values() {
    let mut r = 0x5eed_u64;
    for (case, (rows, groups, far)) in [
        (1_000usize, 1usize, false),
        (200_000, 3, false),
        (200_000, 5, true),
        (300_000, 90_000, false),
        (300_000, 90_000, true),
    ]
    .into_iter()
    .enumerate()
    {
        // (far apart: the ids have places)
        let step = if far { 40_009 } else { 1 };
        let ids: Vec<u32> = (0..rows)
            .map(|_| match next(&mut r) % 5 {
                0 => 2,
                _ => 3 + step * (next(&mut r) % 50_000) as u32,
            })
            .collect();
        let col = column(&ids, 70_000);
        assert_eq!(col.is_far(), far, "case {case}");
        let of: Vec<u32> = (0..rows).map(|_| (next(&mut r) % groups as u64) as u32).collect();
        let keep: Vec<bool> = (0..groups).map(|g| groups == 1 || g % 3 != 1).collect();
        for filtered in [false, true] {
            let mut sel = Selection::all(rows);
            if filtered {
                sel.preds.push(Pred {
                    codes: Col::Plain(&of),
                    allowed: &keep,
                });
            }
            let key = Key::new(vec![KeyPart {
                codes: Col::Plain(&of),
                lut: None,
                card: groups,
            }])
            .unwrap();
            let mut want: Vec<Option<(u32, u32)>> = vec![None; groups];
            for (id, g) in ids.iter().zip(&of) {
                let g = *g as usize;
                if *id > 2 && (!filtered || keep[g]) {
                    let (lo, hi) = want[g].unwrap_or((*id, *id));
                    want[g] = Some((lo.min(*id), hi.max(*id)));
                }
            }
            let ids_of: std::collections::HashMap<u32, u32> =
                ids.iter().map(|id| (col.code_of(*id), *id)).collect();
            let told = |e: &Ends, g: usize| {
                e.seen[g].then(|| (e.codes[e.min[g] as usize], e.codes[e.max[g] as usize]))
            };
            let coded = |w: Option<(u32, u32)>| w.map(|(lo, hi)| (col.code_of(lo), col.code_of(hi)));
            let whole = id_ends(&sel, &key, &col, 3, usize::MAX, None).unwrap();
            for (g, want) in want.iter().enumerate() {
                assert_eq!(
                    told(&whole, g),
                    coded(*want),
                    "case {case}, group {g}, filtered {filtered}"
                );
            }
            assert!(whole.codes.windows(2).all(|c| ids_of[&c[0]] < ids_of[&c[1]]));
            // the same from the ranks of the codes
            let mut order: Vec<u32> = (1..col.lut().iter().max().unwrap() + 1).collect();
            order.sort_unstable_by_key(|code| ids_of[code]);
            let mut ranks = vec![0u32; order.len() + 1];
            for (rank, code) in (0u32..).zip(&order) {
                ranks[*code as usize] = rank;
            }
            let ranked = rank_ends(&sel, &key, &col, &ranks, usize::MAX, None).unwrap();
            for (g, want) in want.iter().enumerate() {
                let got =
                    ranked.seen[g].then(|| (order[ranked.min[g] as usize], order[ranked.max[g] as usize]));
                assert_eq!(got, coded(*want), "case {case}, group {g} by rank");
            }
            // some groups alone
            let (lo, len) = (groups / 3, groups.div_ceil(2));
            let some = id_ends(&sel, &key, &col, 3, 1 << 20, Some((lo, len, 1 << 20))).unwrap();
            for (g, want) in want.iter().enumerate().skip(lo).take(len) {
                assert_eq!(
                    told(&some, g - lo),
                    coded(*want),
                    "case {case}, group {g} of a range"
                );
            }
        }
    }
}

/// The ends of numbers held one a row are the codes of the least and the greatest of each group, in four bytes or in eight.
#[test]
fn ends_of_numbers_by_row_are_those_of_the_values() {
    let mut r = 0xfade_u64;
    for (rows, groups) in [
        (5_000usize, 7usize),
        (300_000, 1),
        (300_000, 40),
        (300_000, 30_000),
    ] {
        let card = rows as u64 / 2;
        for divisor in [100.0, 7.0] {
            let nums: Vec<Option<f64>> = (0..card)
                .map(|c| (c > 0).then(|| (next(&mut r) % 4_000_000) as f64 / divisor - 9_000.0))
                .collect();
            let codes: Vec<u32> = (0..rows).map(|_| (next(&mut r) % card) as u32).collect();
            let by: Vec<u32> = (0..rows).map(|_| (next(&mut r) % groups as u64) as u32).collect();
            let mask: Vec<bool> = (0..rows).map(|_| !next(&mut r).is_multiple_of(5)).collect();
            // (a group without a row)
            let key = Key::new(vec![KeyPart {
                codes: Col::Plain(&by),
                lut: None,
                card: groups + 1,
            }])
            .unwrap();
            let grid = RealValues::grid(&nums, rows).unwrap();
            let col = Col::Plain(&codes);
            let held = RealValues::beside(grid, &nums, col, RealValues::row_form(&nums)).unwrap();
            for filtered in [false, true] {
                let mut sel = Selection::all(rows);
                if filtered {
                    sel.masks.push(&mask);
                }
                let mut want = vec![(f64::INFINITY, f64::NEG_INFINITY); groups + 1];
                for i in (0..rows).filter(|i| !filtered || mask[*i]) {
                    if let Some(x) = nums[codes[i] as usize] {
                        let (least, most) = &mut want[by[i] as usize];
                        (*least, *most) = (least.min(x), most.max(x));
                    }
                }
                for threads in [1, 3] {
                    crate::set_threads(Some(threads));
                    let (least, most) = row_ends(&sel, &key, col, &held, usize::MAX).unwrap();
                    crate::set_threads(None);
                    for (g, (lo, hi)) in want.iter().enumerate() {
                        let of = |code: u32| nums[code as usize];
                        let want = (lo.is_finite().then_some(*lo), hi.is_finite().then_some(*hi));
                        assert_eq!(
                            (of(least[g]), of(most[g])),
                            want,
                            "{rows} rows, group {g} of {groups}"
                        );
                    }
                }
            }
            assert!(
                row_ends(
                    &Selection::all(rows),
                    &key,
                    col,
                    &RealValues::of_codes(grid, &nums),
                    0
                )
                .is_none()
            );
        }
    }
}

/// A worker that met no row of a group leaves the ends that the others found as they are, whichever comes first.
#[test]
fn a_worker_without_a_row_changes_no_end() {
    let numbers = [4.0, -2.5, 9.0];
    let of = |row: usize| numbers[row];
    let none = [(f64::INFINITY, NO_ROW), (f64::NEG_INFINITY, NO_ROW)];
    let state = |rows: &[usize]| {
        let mut made = Reached {
            of,
            ends: vec![none; 2],
        };
        rows.iter().for_each(|row| made.add(0, 0, *row));
        made
    };
    for (first, others) in [
        (&[0, 1, 2][..], [&[][..], &[]]),
        (&[], [&[2, 1], &[0]]),
        (&[1], [&[], &[0, 2]]),
    ] {
        let mut all = state(first);
        all.merge(&others.map(state)).unwrap();
        assert_eq!(all.ends[0], [(-2.5, 1), (9.0, 2)], "{first:?} {others:?}");
        assert_eq!(all.ends[1], none);
    }
}

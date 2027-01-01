//! Ids near one another and far apart, and the scans over them.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::{
    Col, IdValues, Ids, Key, KeyPart, Packed, Pred, Ranks, Run, SegData, Segment, Selection, SumScan,
};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        ((self.0 >> 33) % u64::from(n.max(1))) as u32
    }
}

/// `n` distinct ids up to `max`, in no order, the blank's (2) among them or not.
fn some_ids(r: &mut Rng, n: usize, max: u32) -> Vec<u32> {
    let mut ids: Vec<u32> = Vec::new();
    let mut met = std::collections::HashSet::new();
    if r.below(2) == 0 {
        ids.push(2);
    }
    ids.push(max);
    met.extend(ids.iter().copied());
    while ids.len() < n {
        let id = 3 + r.below(max - 3);
        if met.insert(id) {
            ids.push(id);
        }
    }
    ids
}

/// Ids near one another or far apart have the codes given, the others 0; places ascend with the
/// ids; far apart, the table's size follows the number of ids.
#[test]
fn an_id_has_its_code_wherever_the_others_lie() {
    let mut r = Rng(7);
    for (n, max) in [
        (1, 9),
        (40, 70),
        (3_000, 5_000),
        (2, 1 << 30),
        (900, 1 << 27),
        (5_000, 1 << 21),
        (60_000, 1 << 22),
    ] {
        let ids = some_ids(&mut r, n, max);
        let t = IdTable::new(&ids, |k, id| if id == 2 { 0 } else { k as u32 + 1 });
        let mut sorted: Vec<(u32, u32)> = ids
            .iter()
            .enumerate()
            .map(|(k, id)| (*id, if *id == 2 { 0 } else { k as u32 + 1 }))
            .collect();
        sorted.sort_unstable();
        for (id, code) in &sorted {
            assert_eq!(t.code(*id), *code, "{n} {max} {id}");
            for near in [id - 1, id + 1, id.saturating_add(64)] {
                if sorted.binary_search_by_key(&near, |(i, _)| *i).is_err() {
                    assert_eq!(t.code(near), 0, "{n} {max} {near}");
                }
            }
        }
        assert_eq!(t.code(u32::MAX), 0);
        assert!(sorted.is_sorted_by(|a, b| t.place(a.0) < t.place(b.0)));
        let listed: Vec<(u32, u32)> = t.iter().filter(|(_, c)| *c != 0).collect();
        let valued: Vec<(u32, u32)> = sorted.iter().copied().filter(|(_, c)| *c != 0).collect();
        assert_eq!(listed, valued);
        assert_eq!(
            t.is_far(),
            max as usize >= NEAR_IDS.get() && max as usize / FAR.get() > n
        );
        if t.is_far() {
            assert_eq!(t.codes().len(), sorted.len() + 1);
            // (whatever the range)
            assert!(t.bytes() <= n * 20 + 100, "{n} {max}: {}", t.bytes());
        }
        // the places between two ids are those of the ids held between them
        for _ in 0..200 {
            let (a, b) = (r.below(max + 100), r.below(max + 100));
            let (lo, hi) = (a.min(b), a.max(b));
            let (first, last) = t.places_within(lo, hi);
            let held = |(id, _): &&(u32, u32)| (lo..=hi).contains(id);
            for (id, _) in sorted.iter().filter(held) {
                assert!((first..=last).contains(&t.place(*id)));
            }
            if t.is_far() {
                let n = sorted.iter().filter(held).count() as u32;
                assert_eq!((last + 1).saturating_sub(first), n);
            }
        }
    }
}

/// Rows of the ids `of` in packed and run-length segments of `seg` rows.
fn segments(rows: &[u32], seg: usize) -> Vec<Segment> {
    let words = |ids: &[u32]| -> Vec<u64> {
        ids.chunks(2)
            .map(|c| u64::from(c[0]) | (u64::from(c.get(1).copied().unwrap_or(0)) << 32))
            .collect()
    };
    let bits = |ids: &[u32]| Ids::Bits {
        width: 32,
        base: 0,
        words: words(ids),
    };
    rows.chunks(seg)
        .enumerate()
        .map(|(i, ids)| {
            let data = if i % 2 == 0 {
                SegData::Plain(bits(ids))
            } else {
                let mut runs: Vec<Run> = Vec::new();
                let mut at = 0u32;
                let mut sub: Vec<u32> = Vec::new();
                for same in ids.chunk_by(|a, b| a == b) {
                    if same.len() < 3 {
                        // (in the bit-packed part, beside the packed run before it)
                        match runs.last_mut().filter(|r| r.packed) {
                            Some(r) => r.len += same.len() as u32,
                            None => runs.push(Run {
                                start: at,
                                len: same.len() as u32,
                                id: sub.len() as u32,
                                packed: true,
                            }),
                        }
                        sub.extend(same);
                        at += same.len() as u32;
                        continue;
                    }
                    runs.push(Run {
                        start: at,
                        len: same.len() as u32,
                        id: same[0],
                        packed: false,
                    });
                    at += same.len() as u32;
                }
                SegData::Rle {
                    runs,
                    sub: bits(&sub),
                }
            };
            Segment {
                rows: ids.len(),
                data,
                min_id: *ids.iter().min().unwrap(),
                max_id: *ids.iter().max().unwrap(),
            }
        })
        .collect()
}

/// Every scan over a column whose ids lie far apart gives what it gives over the same codes, one a
/// row: rows and codes, sums by group, distinct values, all with and without a filter.
#[test]
fn scans_of_ids_far_apart_are_those_of_their_codes() {
    let mut r = Rng(11);
    for case in 0..24usize {
        let n = [2usize, 50, 3_000][case % 3];
        let ids = some_ids(&mut r, n, (1 << 26) + case as u32 * 77);
        let table = IdTable::new(&ids, |k, id| if id == 2 { 0 } else { k as u32 + 1 });
        assert!(table.is_far());
        let mut rows: Vec<u32> = Vec::new();
        while rows.len() < 40_000 {
            let id = ids[r.below(n as u32) as usize];
            let again = if case % 2 == 0 {
                1
            } else {
                1 + r.below(3_000) as usize
            };
            rows.extend(std::iter::repeat_n(id, again));
        }
        if case % 4 == 1 {
            rows.sort_unstable();
        }
        let codes: Vec<u32> = rows.iter().map(|id| table.code(*id)).collect();
        let packed = Packed::with_ids(segments(&rows, 9_000), table);
        let card = ids.len() + 1;
        let mut out = vec![0; rows.len()];
        packed.fill(0, &mut out);
        assert_eq!(out, codes);
        assert!((0..rows.len()).step_by(77).all(|i| packed.get(i) == codes[i]));
        let mut counts = vec![0u64; card];
        codes.iter().for_each(|c| counts[*c as usize] += 1);
        assert_eq!(packed.counts(card), counts);

        let quantity: Vec<u32> = (0..rows.len()).map(|_| r.below(50)).collect();
        let worth: Vec<Option<i64>> = (0..50).map(|c| (c != 0).then_some(c * 3 - 20)).collect();
        // one code in three, a range of them, or a single one
        let keep: Vec<bool> = (0..card)
            .map(|c| match case % 5 {
                0 => c % 3 == 0,
                1 => c < card / 2,
                2 => c == card / 2,
                _ => true,
            })
            .collect();
        for filtered in [false, true] {
            // a sum of the column by its own values, their ids read as numbers
            let summed = |bits: Option<u32>| {
                let sel = Selection {
                    rows: rows.len(),
                    preds: match filtered {
                        true => vec![Pred {
                            codes: Col::Packed(&packed),
                            allowed: &keep,
                        }],
                        false => Vec::new(),
                    },
                    ..Selection::default()
                };
                let key = Key::new(vec![KeyPart {
                    codes: Col::Packed(&packed),
                    lut: None,
                    card,
                }])
                .unwrap();
                let vals = IdValues::Affine {
                    first: 3,
                    base: -5,
                    step: 2,
                };
                let scan = SumScan::new(&sel, &key, &[(&packed, vals)], usize::MAX);
                let scan = match bits {
                    Some(b) => scan.on(3).in_ranges(b, 2),
                    None => scan,
                };
                let sums = scan.run().unwrap().pop().unwrap();
                sums.iter().collect::<Vec<(i128, u64)>>()
            };
            let mut want = vec![(0i128, 0u64); card];
            for (id, c) in rows.iter().zip(&codes) {
                if *c != 0 && (!filtered || keep[*c as usize]) {
                    let w = &mut want[*c as usize];
                    *w = (w.0 - 5 + 2 * i128::from(*id), w.1 + 1);
                }
            }
            for bits in [None, Some(6), Some(12)] {
                assert_eq!(summed(bits), want, "case {case} {filtered} {bits:?}");
            }
            let run = |col: Col<'_>| {
                let preds = match filtered {
                    true => vec![Pred {
                        codes: col,
                        allowed: &keep,
                    }],
                    false => Vec::new(),
                };
                let sel = Selection {
                    rows: rows.len(),
                    preds,
                    ..Selection::default()
                };
                let key = Key::new(vec![KeyPart {
                    codes: col,
                    lut: None,
                    card,
                }])
                .unwrap();
                let sums = crate::scan(&sel, &key, Some(Col::Plain(&quantity)), 3, || {
                    crate::IntSums::new(card, &worth)
                })
                .unwrap();
                let all = Key::single();
                let distinct = crate::distinct_bits(&sel, &all, col, card).unwrap();
                (sums.sums, sums.counts, distinct.count(0))
            };
            assert_eq!(
                run(Col::Packed(&packed)),
                run(Col::Plain(&codes)),
                "case {case} {filtered}"
            );
        }
    }
}

/// The places kept beside the ids are those the id table gives, wherever they are read from: whole
/// blocks across segments, chosen rows, runs, and the few rows of a range.
#[test]
fn the_places_kept_are_those_of_the_ids() {
    let mut r = Rng(23);
    for case in 0..12usize {
        let n = [2usize, 60, 3_000][case % 3];
        let ids = some_ids(&mut r, n, (1 << 28) + case as u32 * 77);
        let mut rows: Vec<u32> = Vec::new();
        while rows.len() < 30_000 {
            let again = 1 + r.below([1, 5, 900][case / 3 % 3]) as usize;
            rows.extend(std::iter::repeat_n(ids[r.below(n as u32) as usize], again));
        }
        let table = IdTable::new(&ids, |k, _| k as u32 + 1);
        let want: Vec<u32> = rows.iter().map(|id| table.place(*id)).collect();
        let packed = Packed::with_ids(segments(&rows, 7_000), table);
        let before = packed.clone();
        let bytes = packed.bytes();
        assert!(!packed.is_numbered());
        packed.number();
        assert!(packed.is_numbered());
        assert_eq!(packed.bytes(), bytes);
        for _ in 0..60 {
            let from = r.below(rows.len() as u32) as usize;
            let len = (1 + r.below(crate::BLOCK as u32) as usize).min(rows.len() - from);
            let block = &want[from..from + len];
            let mut out = vec![0; len];
            packed.fill_places(from, &mut out);
            assert_eq!(out, block, "{case} {from} {len}");
            let every = 1 + r.below(40);
            let some: Vec<u32> = (0..len as u32).filter(|k| k % every == 0).collect();
            packed.gather_places(from, len, &some, &mut out);
            assert!(out.iter().zip(&some).all(|(p, k)| *p == block[*k as usize]));
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let all_runs = packed.runs_in(from, from + len, &mut a);
            assert_eq!(all_runs, before.runs_in(from, from + len, &mut b));
            assert!(!all_runs || a == b);
            let lo = 1 + r.below(n as u32);
            if packed.few_within(from, len, (lo, lo + 3), &mut out).is_some() {
                let few = |k: &u32| (lo..=lo + 3).contains(&block[*k as usize]);
                assert_eq!(out, (0..len as u32).filter(few).collect::<Vec<_>>());
            }
        }
    }
}

/// Scans under a filter look for the ids they keep; once they looked for as many as the column has rows, its places are kept, and the
/// next ones give the same.
#[test]
fn ids_looked_for_often_are_numbered() {
    let mut r = Rng(813);
    let ids = some_ids(&mut r, 900, 1 << 28);
    let rows: Vec<u32> = (0..30_000).map(|_| ids[r.below(900) as usize]).collect();
    let packed = Packed::with_ids(segments(&rows, 7_000), IdTable::new(&ids, |k, _| k as u32 + 1));
    let codes: Vec<u32> = rows.iter().map(|id| packed.code_of(*id)).collect();
    let mask: Vec<bool> = (0..rows.len()).map(|i| i % 3 == 0).collect();
    let sel = Selection {
        masks: vec![&mask],
        ..Selection::all(rows.len())
    };
    let ranks: Vec<u32> = (0..=900u32).map(|c| c * 7 % 901).collect();
    let run = |col: Col<'_>| {
        let made = crate::scan(&sel, &Key::new(Vec::new()).unwrap(), Some(col), 1, || {
            Ranks::new(1, &ranks)
        })
        .unwrap();
        (made.min, made.max)
    };
    let want = run(Col::Plain(&codes));
    let mut asked = 0;
    while !packed.is_numbered() {
        assert_eq!(run(Col::Packed(&packed)), want);
        asked += 1;
        assert!(asked < 20, "never numbered");
    }
    assert!(asked > 1, "the first scan reads what it keeps alone");
    assert_eq!(run(Col::Packed(&packed)), want);
}

/// The ids of a block have the codes the table gives each, where the codes follow the ids too, whether
/// the first ids are blanks', a code is missing, or an id is past the table.
#[test]
fn a_block_of_ids_has_the_code_of_each() {
    let after = |blanks: usize, n: u32| -> Vec<u32> { std::iter::repeat_n(0, blanks).chain(1..=n).collect() };
    let mut gap = after(3, 9);
    gap[6] = 0;
    let mut turned = after(3, 9);
    turned.swap(5, 6);
    for codes in [
        after(3, 9),
        after(1, 4),
        after(0, 4),
        after(3, 0),
        Vec::new(),
        gap,
        turned,
    ] {
        let t = IdTable::from(codes.clone());
        let ids: Vec<u32> = (0..20).chain([u32::MAX]).collect();
        let mut block = ids.clone();
        t.places(&mut block);
        t.codes_at(&mut block);
        let each: Vec<u32> = ids
            .iter()
            .map(|id| codes.get(*id as usize).copied().unwrap_or(0))
            .collect();
        assert_eq!(block, each, "{codes:?}");
    }
}

/// A table of ids that follow one another is the one of its codes, short or long enough for every thread.
#[test]
fn a_table_of_following_ids_is_the_one_of_its_codes() {
    for below in [0u32, 1, 2, 7] {
        for len in [0usize, 1, 2, 3, 8, 9, 5_000, 300_000] {
            let codes: Vec<u32> = (0..len as u32).map(|id| id.saturating_sub(below)).collect();
            let following = IdTable::following(below, len);
            assert_eq!(following, IdTable::from(codes.clone()), "{below}, {len}");
            assert_eq!(following.codes(), codes, "{below}, {len}");
        }
    }
}

/// G844: a column whose ids count up says of them, before any entry is written, what one with every entry written does.
#[test]
fn a_table_not_written_says_what_the_written_one_does() {
    let mut r = Rng(11);
    for values in [1u32, 2, 61, 62, 63, 64, 65, 126, 700, 5_000] {
        let ids: Vec<u32> = (0..900).map(|_| 2 + r.below(values + 1)).collect();
        let end = values + 3;
        let of = |table: IdTable| Packed::with_ids(vec![Segment::of_ids(&ids)], table);
        let told = of(IdTable::following(2, end as usize));
        // (no entry says so of it: looked at one by one)
        let mut written = IdTable::from((0..end).map(|id| id.saturating_sub(2)).collect::<Vec<u32>>());
        written.above = None;
        let written = of(written);
        assert_eq!(told.places(), written.places());
        assert_eq!(told.in_order(), written.in_order(), "{values}");
        assert_eq!(told.value_ids(), written.value_ids(), "{values}");
        for code in [0, 1, 2, values, values + 1, u32::MAX] {
            assert_eq!(
                told.place_among_rising(code),
                written.place_among_rising(code),
                "{code} of {values}"
            );
        }
        for id in 0..end + 3 {
            assert_eq!(
                (told.code_of(id), told.code_at(id)),
                (written.code_of(id), written.code_at(id))
            );
        }
        assert!(
            told.lut.codes.get().is_none(),
            "{values}: nothing was written for it"
        );
        assert_eq!(told.lut(), written.lut());
        assert_eq!(told.bytes(), written.bytes());
    }
}

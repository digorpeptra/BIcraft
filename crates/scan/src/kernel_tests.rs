//! The grouped sums ([`SumScan`]): randomized differential tests against a naive
//! loop, and its micro-bench on the shapes of the engine bench's grouped scans (Q03, Q04, Q05,
//! a filtered one): `cargo test --release -p bicraft-scan kernel_micro -- --ignored --nocapture`.

#![allow(clippy::indexing_slicing, clippy::needless_range_loop)]
use std::time::Instant;

use super::*;

pub(super) fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A value-encoded column whose values are its data ids, the ids below 3 blanks.
pub(crate) fn affine() -> IdValues<'static> {
    IdValues::Affine {
        first: 3,
        base: 0,
        step: 1,
    }
}

/// Per group, a sum and a count.
type GroupSums = (Vec<i128>, Vec<u64>);

/// What a scan gave, as [`naive`] gives it.
fn plain(got: Option<Vec<Sums>>) -> Option<Vec<GroupSums>> {
    Some(got?.iter().map(|s| s.iter().unzip()).collect())
}

/// The sums of `cols` by group on `threads` threads.
pub(crate) fn sum_by_id_multi(
    sel: &Selection<'_>,
    key: &Key<'_>,
    cols: &[(&Packed, IdValues<'_>)],
    threads: usize,
) -> Option<Vec<GroupSums>> {
    let got = plain(SumScan::new(sel, key, cols, usize::MAX).on(threads).run());
    // the same with the tables of values made before, as a column keeps them, used by a scan of one
    // group first
    let tables: Vec<Option<ValueTable>> = cols
        .iter()
        .map(|(_, v)| match v {
            IdValues::Table { values, valid } => Some(ValueTable::new(values.len().min(valid.len()), |i| {
                valid[i].then_some(values[i])
            })),
            _ => None,
        })
        .collect();
    let kept: Vec<(&Packed, IdValues<'_>)> = cols
        .iter()
        .zip(&tables)
        .map(|((p, v), t)| (*p, t.as_ref().map_or(*v, IdValues::Kept)))
        .collect();
    let _ = SumScan::new(sel, &Key::single(), &kept, usize::MAX).on(1).run();
    let again = plain(SumScan::new(sel, key, &kept, usize::MAX).on(threads).run());
    assert_eq!(got, again, "tables kept");
    got
}

/// How [`pack_as`] stores a segment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Layout {
    /// Bit-packed.
    Plain,
    /// Hybrid RLE (runs of 4 equal ids and longer, the rest bit-packed).
    Rle,
    /// Alternately bit-packed and hybrid RLE.
    Mixed,
}

/// Data ids `code + 3` (blank, code 0: id 2) in fields of 32 bits, without a code for each: ids as large
/// as they get.
pub(crate) fn pack_ids(codes: &[u32], seg: usize) -> Packed {
    let segs = codes.chunks(seg).map(|chunk| {
        let ids: Vec<u32> = chunk.iter().map(|c| if *c == 0 { 2 } else { c + 3 }).collect();
        let pair = |p: &[u32]| p.iter().rev().fold(0u64, |w, id| w << 32 | u64::from(*id));
        Segment {
            rows: chunk.len(),
            min_id: *ids.iter().min().unwrap(),
            max_id: *ids.iter().max().unwrap(),
            data: SegData::Plain(Ids::Bits {
                width: 32,
                base: 0,
                words: ids.chunks(2).map(pair).collect(),
            }),
        }
    });
    Packed::new(segs.collect(), vec![0])
}

/// `codes` as VertiPaq-like segments of `seg` rows: data id = code + 3 (blank, code 0: id 2).
pub(super) fn pack_as(codes: &[u32], seg: usize, layout: Layout) -> Packed {
    let id = |c: u32| if c == 0 { 2 } else { c + 3 };
    let width = |max: u32| {
        let bits = 32 - max.leading_zeros();
        [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32]
            .into_iter()
            .find(|w| u32::from(*w) >= bits.max(1))
            .unwrap_or(32)
    };
    let bits = |vals: &[u32]| {
        let base = vals.iter().copied().min().unwrap_or(0);
        let w = width(vals.iter().map(|v| v - base).max().unwrap_or(0));
        let per = 64 / usize::from(w);
        let words = vals
            .chunks(per)
            .map(|ch| {
                ch.iter().enumerate().fold(0u64, |acc, (i, v)| {
                    acc | (u64::from(v - base) << (i * usize::from(w)))
                })
            })
            .collect();
        Ids::Bits {
            width: w,
            base,
            words,
        }
    };
    let mut segs = Vec::new();
    for (k, chunk) in codes.chunks(seg.max(1)).enumerate() {
        let ids: Vec<u32> = chunk.iter().map(|c| id(*c)).collect();
        let (min_id, max_id) = (*ids.iter().min().unwrap(), *ids.iter().max().unwrap());
        let rle = match layout {
            Layout::Plain => false,
            Layout::Rle => true,
            Layout::Mixed => k % 2 == 1,
        };
        let data = if !rle {
            SegData::Plain(bits(&ids))
        } else {
            let mut runs: Vec<Run> = Vec::new();
            let mut sub = Vec::new();
            let mut i = 0;
            while i < ids.len() {
                let mut j = i;
                while j < ids.len() && ids[j] == ids[i] {
                    j += 1;
                }
                if j - i >= 4 {
                    runs.push(Run {
                        start: i as u32,
                        len: (j - i) as u32,
                        id: ids[i],
                        packed: false,
                    });
                } else {
                    match runs.last_mut() {
                        Some(r) if r.packed && r.start + r.len == i as u32 => r.len += (j - i) as u32,
                        _ => runs.push(Run {
                            start: i as u32,
                            len: (j - i) as u32,
                            id: sub.len() as u32,
                            packed: true,
                        }),
                    }
                    sub.extend_from_slice(&ids[i..j]);
                }
                i = j;
            }
            if sub.is_empty() {
                sub.push(0);
            }
            SegData::Rle {
                runs,
                sub: bits(&sub),
            }
        };
        segs.push(Segment {
            rows: chunk.len(),
            data,
            min_id,
            max_id,
        });
    }
    let max = codes.iter().copied().max().unwrap_or(0);
    let mut lut = vec![0u32; (max + 4) as usize];
    for c in 1..=max {
        lut[(c + 3) as usize] = c;
    }
    Packed::new(segs, lut)
}

/// `codes` as hybrid RLE segments of `seg` rows (for the other test modules).
pub(crate) fn pack_rle(codes: &[u32], seg: usize) -> Packed {
    pack_as(codes, seg, Layout::Rle)
}

/// Per group, the naive sum and count of `codes` (`vals` read by data id) over the selected rows.
fn naive(
    n: usize,
    selected: &dyn Fn(usize) -> bool,
    group: &dyn Fn(usize) -> usize,
    groups: usize,
    codes: &[u32],
    vals: IdValues<'_>,
) -> GroupSums {
    let mut sums = vec![0i128; groups];
    let mut counts = vec![0u64; groups];
    for i in 0..n {
        if !selected(i) {
            continue;
        }
        let id = if codes[i] == 0 { 2 } else { codes[i] + 3 };
        let g = group(i);
        match vals {
            IdValues::Affine { first, .. } => {
                if id >= first {
                    sums[g] += i128::from(id);
                    counts[g] += 1;
                }
            }
            // (the tests give this loop the values themselves)
            IdValues::Kept(_) => {}
            IdValues::Table { values, valid } => {
                if valid.get(id as usize).copied().unwrap_or(false) {
                    sums[g] += i128::from(values.get(id as usize).copied().unwrap_or(0));
                    counts[g] += 1;
                }
            }
        }
    }
    (sums, counts)
}

/// The interleaved kernel against a naive loop over random shapes: segment sizes that do and do
/// not align with blocks, bit-packed / RLE / mixed segments, value columns with and without blank
/// ids (whole segments without any, so the count-once path runs, and segments with a few), runs
/// of one id across blocks, value tables whose invalid ids are only the blank ids (count-once) or
/// also others, one key / two keys / a key in runs / a key with few or many groups (one or four
/// accumulator copies), with and without a filter (dropped rows to the dummy slot), 1 and 4
/// threads. Deterministic by seed (`BICRAFT_KERNEL_CASES` for more cases, `BICRAFT_FUZZ_SEED`
/// for others).
#[test]
pub(super) fn kernel_matches_a_naive_loop_on_random_shapes() {
    let cases: u64 = bicraft_env::var("BICRAFT_KERNEL_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64);
    let start: u64 = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    for case in (0..cases).map(|k| start.wrapping_add(k)) {
        let r = |k: u64| splitmix(case.wrapping_mul(1_000_003).wrapping_add(k));
        let n = 3_000 + (r(1) % 40_000) as usize;
        let seg = [2048usize, 4096, 5000, 8192, 65536][(r(2) % 5) as usize];
        let layout = [Layout::Plain, Layout::Rle, Layout::Mixed][(r(3) % 3) as usize];
        // groups: few (copies) or many (one copy)
        let card = [3usize, 10, 51, 5000][(r(4) % 4) as usize];
        let key_codes: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(5)) % card as u64) as u32)
            .collect();
        // a column in long runs (a second key, or a value)
        let runs: Vec<u32> = (0..n)
            .map(|i| 1 + ((i / (500 + (r(6) % 4000) as usize)) % 7) as u32)
            .collect();
        // values: blanks in some segments only, or nowhere
        let blanks_every = [0u64, 7, 1000][(r(7) % 3) as usize];
        let dirty_seg = (r(8) % 3) as usize;
        let vals: Vec<u32> = (0..n)
            .map(|i| {
                let x = splitmix(i as u64 ^ r(9));
                if blanks_every > 0 && (i / seg) % 3 == dirty_seg && x.is_multiple_of(blanks_every) {
                    0
                } else {
                    1 + (x % 200) as u32
                }
            })
            .collect();
        let pk = pack_as(&key_codes, seg, layout);
        let pr = pack_as(&runs, seg, layout);
        let pv = pack_as(&vals, seg, layout);
        let max_id = 210usize;
        let small: Vec<i64> = (0..max_id as i64).map(|i| i * 13 - 900).collect();
        let wide: Vec<i64> = (0..max_id as i64).map(|i| (i - 100) * (1 << 52)).collect();
        // invalid ids: the blank ids only, or others too
        let clean: Vec<bool> = (0..max_id).map(|i| i >= 3).collect();
        let holes: Vec<bool> = (0..max_id).map(|i| i >= 3 && i % 11 != 5).collect();
        let lut: Vec<u32> = (0..=card as u32).map(|c| c % 4).collect();
        let key_shape = r(10) % 6;
        type Group<'k> = Box<dyn Fn(usize) -> usize + 'k>;
        let (key, group): (Key<'_>, Group<'_>) = match key_shape {
            0 => (
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pk),
                    lut: None,
                    card: card + 1,
                }])
                .unwrap(),
                Box::new(|i| key_codes[i] as usize),
            ),
            1 => (
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pk),
                    lut: Some(&lut),
                    card: 4,
                }])
                .unwrap(),
                Box::new(|i| lut[key_codes[i] as usize] as usize),
            ),
            2 => (
                Key::new(vec![
                    KeyPart {
                        codes: Col::Packed(&pr),
                        lut: None,
                        card: 8,
                    },
                    KeyPart {
                        codes: Col::Packed(&pk),
                        lut: Some(&lut),
                        card: 4,
                    },
                ])
                .unwrap(),
                Box::new(|i| runs[i] as usize * 4 + lut[key_codes[i] as usize] as usize),
            ),
            3 => (
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pr),
                    lut: None,
                    card: 8,
                }])
                .unwrap(),
                Box::new(|i| runs[i] as usize),
            ),
            4 => (Key::single(), Box::new(|_| 0)),
            // two parts read from one column
            _ => (
                Key::new(vec![
                    KeyPart {
                        codes: Col::Packed(&pk),
                        lut: Some(&lut),
                        card: 4,
                    },
                    KeyPart {
                        codes: Col::Packed(&pk),
                        lut: None,
                        card: card + 1,
                    },
                ])
                .unwrap(),
                Box::new(|i| lut[key_codes[i] as usize] as usize * (card + 1) + key_codes[i] as usize),
            ),
        };
        // the allowed codes: with gaps, one range of them, all of them, or none
        let allowed: Vec<bool> = (0..=card)
            .map(|c| match r(13) % 6 {
                0 => c > card / 3 && c <= card / 3 * 2 + 1,
                1 => c == card / 2,
                2 => true,
                3 => false,
                _ => c % 3 != 1,
            })
            .collect();
        let mask: Vec<bool> = (0..n)
            .map(|i| !splitmix(i as u64 ^ r(11)).is_multiple_of(4))
            .collect();
        // (3: few rows left, by a predicate on another column after the first)
        let filter = r(12) % 4;
        let rare: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(14)) % 40) as u32)
            .collect();
        let prare = pack_as(&rare, seg, layout);
        let rare_allowed: Vec<bool> = (0..41).map(|c| c == 7 || c == 30).collect();
        let sel = Selection {
            rows: n,
            preds: [
                (filter >= 1).then_some(Pred {
                    codes: Col::Packed(&pk),
                    allowed: &allowed,
                }),
                (filter == 3).then_some(Pred {
                    codes: Col::Packed(&prare),
                    allowed: &rare_allowed,
                }),
            ]
            .into_iter()
            .flatten()
            .collect(),
            masks: if filter == 2 { vec![&mask[..]] } else { Vec::new() },
            none: false,
            ..Selection::default()
        };
        let selected = |i: usize| {
            (filter < 1 || allowed[key_codes[i] as usize])
                && (filter != 2 || mask[i])
                && (filter != 3 || rare_allowed[rare[i] as usize])
        };
        let spec: Vec<(&Packed, &[u32], IdValues<'_>)> = vec![
            (&pv, &vals, affine()),
            (&pr, &runs, affine()),
            (
                &pv,
                &vals,
                IdValues::Table {
                    values: &small,
                    valid: &clean,
                },
            ),
            (
                &pv,
                &vals,
                IdValues::Table {
                    values: &wide,
                    valid: &holes,
                },
            ),
            (
                &pr,
                &runs,
                IdValues::Table {
                    values: &small,
                    valid: &holes,
                },
            ),
        ];
        let cols: Vec<(&Packed, IdValues<'_>)> = spec.iter().map(|(p, _, v)| (*p, *v)).collect();
        let groups = key.groups();
        let want: Vec<GroupSums> = spec
            .iter()
            .map(|(_, codes, v)| naive(n, &selected, &group, groups, codes, *v))
            .collect();
        for threads in [1, 4] {
            let got = sum_by_id_multi(&sel, &key, &cols, threads).unwrap();
            for (k, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(
                    g, w,
                    "case {case}: n {n}, seg {seg}, {layout:?}, card {card}, key {key_shape}, filter {filter}, \
                     blanks {blanks_every}, column {k}, {threads} threads"
                );
            }
        }
    }
}

/// Columns in long runs on their own (Q16: a SUMX of a quantity in RLE runs by a foreign key of
/// 1,001 groups): the run column that counts the rows in its own loop (no other column does),
/// two run columns (deltas or adds per row), a run column next to a bit-packed one, runs of
/// blanks, runs ending inside blocks, few and many groups, with and without a filter, 1 and 4
/// threads, against the naive loop.
#[test]
pub(super) fn run_columns_alone_match_a_naive_loop() {
    for case in 0..24u64 {
        let r = |k: u64| splitmix(case.wrapping_mul(7_919).wrapping_add(k));
        let n = 20_000 + (r(1) % 30_000) as usize;
        let seg = [2048usize, 5000, 65536][(r(2) % 3) as usize];
        let card = [5usize, 1001][(case % 2) as usize];
        let key_codes: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(3)) % card as u64) as u32)
            .collect();
        let run_len = 1500 + (r(4) % 5000) as usize;
        // runs of 1..=9, every fourth run blank when the case says so
        let blank_runs = case % 3 == 0;
        let qty: Vec<u32> = (0..n)
            .map(|i| {
                let k = i / run_len;
                if blank_runs && k % 4 == 3 {
                    0
                } else {
                    1 + (k % 9) as u32
                }
            })
            .collect();
        let qty2: Vec<u32> = (0..n)
            .map(|i| 1 + ((i / (run_len / 2 + 700)) % 5) as u32)
            .collect();
        let other: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(5)) % 300) as u32)
            .collect();
        let (pk, pq, pq2, po) = (
            pack_as(&key_codes, seg, Layout::Plain),
            pack_as(&qty, seg, Layout::Rle),
            pack_as(&qty2, seg, Layout::Rle),
            pack_as(&other, seg, Layout::Plain),
        );
        let key = Key::new(vec![KeyPart {
            codes: Col::Packed(&pk),
            lut: None,
            card: card + 1,
        }])
        .unwrap();
        let groups = key.groups();
        let group = |i: usize| key_codes[i] as usize;
        let values: Vec<i64> = (0..320i64).map(|i| i * 7 - 50).collect();
        let valid: Vec<bool> = (0..320usize).map(|i| i >= 3 && i % 13 != 6).collect();
        let affine = affine();
        let table = IdValues::Table {
            values: &values,
            valid: &valid,
        };
        let allowed: Vec<bool> = (0..=card).map(|c| c % 3 != 1).collect();
        let filtered = case % 4 >= 2;
        let sel = Selection {
            rows: n,
            preds: if filtered {
                vec![Pred {
                    codes: Col::Packed(&pk),
                    allowed: &allowed,
                }]
            } else {
                Vec::new()
            },
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let selected = |i: usize| !filtered || allowed[key_codes[i] as usize];
        let sets: Vec<Vec<(&Packed, &[u32], IdValues<'_>)>> = vec![
            vec![(&pq, &qty, affine)],
            vec![(&pq, &qty, table)],
            vec![(&pq, &qty, affine), (&pq2, &qty2, affine)],
            vec![(&pq, &qty, affine), (&pq2, &qty2, table), (&pq, &qty, table)],
            vec![(&pq, &qty, affine), (&po, &other, affine)],
            vec![(&po, &other, table), (&pq, &qty, affine)],
        ];
        for spec in &sets {
            let cols: Vec<(&Packed, IdValues<'_>)> = spec.iter().map(|(p, _, v)| (*p, *v)).collect();
            for threads in [1, 4] {
                let got = sum_by_id_multi(&sel, &key, &cols, threads).unwrap();
                for (k, (_, codes, v)) in spec.iter().enumerate() {
                    let want = naive(n, &selected, &group, groups, codes, *v);
                    assert_eq!(
                        got[k],
                        want,
                        "case {case}: n {n}, seg {seg}, card {card}, filtered {filtered}, column {k} of {}, \
                         {threads} threads",
                        spec.len()
                    );
                }
            }
        }
    }
}

/// When columns in runs are read from the rows another column counts: for a few groups or long
/// runs, never when reading every word costs more than adding every row.
#[test]
fn stretches_only_where_they_save_additions() {
    use super::sums::worth_a_stretch;
    // 36 groups in 4 copies (Q04), by blocks; 1,827 data ids over a morsel, then over a block
    assert!(worth_a_stretch(37 * 4, BLOCK, 1));
    assert!(worth_a_stretch(1_828, MORSEL.get(), 1));
    assert!(!worth_a_stretch(1_828, BLOCK, 1));
    assert!(!worth_a_stretch(37 * 4, 200, 1));
    assert!(!worth_a_stretch(70_000, MORSEL.get(), 3));
    assert!(!worth_a_stretch(37 * 4, BLOCK, 0));
    assert!(!worth_a_stretch(usize::MAX, usize::MAX, usize::MAX));
}

/// Segment statistics: the ids from `first` on and below a limit, exactly (blank ids anywhere in
/// a segment, its largest id, blocks across two segments, past the end).
#[test]
fn ids_within_reads_the_statistics_exactly() {
    let mut codes: Vec<u32> = (0..10_000).map(|i| 1 + (i % 50) as u32).collect();
    codes[7_000] = 0; // one blank in the second segment (rows 4096..8192)
    codes[9_999] = 80; // the largest id in the last segment
    for layout in [Layout::Plain, Layout::Rle, Layout::Mixed] {
        let p = pack_as(&codes, 4096, layout);
        assert!(p.ids_within(0, 4096, 3, 54), "{layout:?}");
        assert!(!p.ids_within(0, 4096, 3, 53), "{layout:?}: id 53 is used");
        assert!(
            !p.ids_within(4000, 4200, 3, usize::MAX),
            "{layout:?}: a blank in the next segment"
        );
        assert!(
            p.ids_within(4000, 4200, 2, usize::MAX),
            "{layout:?}: blank id 2 allowed"
        );
        assert!(p.ids_within(8192, 9000, 3, 84), "{layout:?}");
        assert!(
            !p.ids_within(8192, 9000, 3, 83),
            "{layout:?}: id 83 in the segment"
        );
        assert!(
            !p.ids_within(9000, 20_000, 3, usize::MAX),
            "{layout:?}: past the end"
        );
        assert!(!p.ids_within(0, 100, 4, usize::MAX), "{layout:?}: first above 3");
    }
}

/// A key whose lookup sends codes past its groups, a value column past its table, an empty
/// selection, one group with a filter: no panic, and the naive loop's answer.
#[test]
fn kernel_edges() {
    let n = 9_000usize;
    let key_codes: Vec<u32> = (0..n).map(|i| (i % 13) as u32).collect();
    let vals: Vec<u32> = (0..n).map(|i| 1 + (i % 300) as u32).collect();
    let (pk, pv) = (
        pack_as(&key_codes, 4096, Layout::Plain),
        pack_as(&vals, 4096, Layout::Mixed),
    );
    // a value table shorter than the ids used: ids past it count as blanks
    let values: Vec<i64> = (0..100).collect();
    let valid: Vec<bool> = (0..100).map(|i| i >= 3).collect();
    let mask: Vec<bool> = (0..n).map(|i| i % 3 == 0).collect();
    let sel = Selection {
        rows: n,
        preds: Vec::new(),
        masks: vec![&mask[..]],
        none: false,
        ..Selection::default()
    };
    for key in [
        Key::single(),
        Key::new(vec![KeyPart {
            codes: Col::Packed(&pk),
            lut: None,
            card: 5,
        }])
        .unwrap(),
    ] {
        let groups = key.groups();
        let group = |i: usize| {
            if groups == 1 {
                0
            } else {
                (key_codes[i] as usize).min(4)
            }
        };
        for v in [
            affine(),
            IdValues::Table {
                values: &values,
                valid: &valid,
            },
        ] {
            let got = sum_by_id_multi(&sel, &key, &[(&pv, v)], 4).unwrap();
            assert_eq!(got[0], naive(n, &|i| mask[i], &group, groups, &vals, v));
            let none = Selection {
                none: true,
                ..sel.clone()
            };
            let got = sum_by_id_multi(&none, &key, &[(&pv, v)], 4).unwrap();
            assert_eq!(got[0], (vec![0; groups], vec![0; groups]));
        }
    }
}

/// Sums by many groups, the rows sorted by ranges of groups first, against a naive loop: words
/// numbered by the data ids of the grouping column (each its own group, or several to one group),
/// by the groups (two grouping columns), with and without a filter or a selection that keeps
/// nothing, blanks, value-encoded columns, tables of narrow and wide values, several columns at
/// once, ranges of 64 groups and up, 1 to 16 morsels sorted at a time, 1 and 4 threads.
#[test]
pub(super) fn sums_by_ranges_of_groups_match_a_naive_loop() {
    for case in 0..18u64 {
        let r = |k: u64| splitmix(case.wrapping_mul(15_485_863).wrapping_add(k));
        let n = 150_000 + (r(1) % 150_000) as usize;
        let card = [900usize, 30_000, 200_000][(case % 3) as usize];
        let seg = [5_000usize, 65_536, 1 << 20][(r(2) % 3) as usize];
        let layout = [Layout::Plain, Layout::Mixed][(r(3) % 2) as usize];
        // (skewed: half of the rows in one group)
        let skewed = r(4).is_multiple_of(3);
        let keys: Vec<u32> = (0..n)
            .map(|i| match splitmix(i as u64 ^ r(5)) {
                x if skewed && x >> 63 == 1 => 7,
                x => (x % card as u64) as u32,
            })
            .collect();
        let second: Vec<u32> = (0..n).map(|i| (splitmix(i as u64 ^ r(6)) % 3) as u32).collect();
        let vals: Vec<u32> = (0..n)
            .map(|i| match splitmix(i as u64 ^ r(7)) {
                x if x.is_multiple_of(17) => 0,
                x => 1 + (x % 5_000) as u32,
            })
            .collect();
        let full: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(8)) % 40) as u32)
            .collect();
        let (pk, ps, pv, pf) = (
            pack_as(&keys, seg, layout),
            pack_as(&second, seg, layout),
            pack_as(&vals, seg, layout),
            pack_as(&full, seg, layout),
        );
        let fold: Vec<u32> = (0..card as u32).map(|c| c.wrapping_mul(7) % 500).collect();
        let part = |codes, lut, card| KeyPart {
            codes: Col::Packed(codes),
            lut,
            card,
        };
        type Group<'k> = Box<dyn Fn(usize) -> usize + 'k>;
        let (key, group): (Key<'_>, Group<'_>) = match r(9) % 4 {
            0 | 1 => (
                Key::new(vec![part(&pk, None, card)]).unwrap(),
                Box::new(|i| keys[i] as usize),
            ),
            2 => (
                Key::new(vec![part(&pk, Some(&fold), 500)]).unwrap(),
                Box::new(|i| fold[keys[i] as usize] as usize),
            ),
            _ => (
                Key::new(vec![part(&ps, None, 3), part(&pk, None, card)]).unwrap(),
                Box::new(|i| second[i] as usize * card + keys[i] as usize),
            ),
        };
        let mask: Vec<bool> = (0..n)
            .map(|i| !splitmix(i as u64 ^ r(10)).is_multiple_of(5))
            .collect();
        let few: Vec<bool> = (0..41).map(|c| c == 9).collect();
        let filter = r(11) % 3;
        let sel = Selection {
            rows: n,
            preds: match filter {
                1 => vec![Pred {
                    codes: Col::Packed(&pf),
                    allowed: &few,
                }],
                _ => Vec::new(),
            },
            masks: if filter == 2 { vec![&mask[..]] } else { Vec::new() },
            none: false,
            ..Selection::default()
        };
        let selected = |i: usize| match filter {
            1 => full[i] == 9,
            2 => mask[i],
            _ => true,
        };
        let narrow: Vec<i64> = (0..5_004i64).map(|i| i * 10_000 - 7_000_000).collect();
        let wide: Vec<i64> = (0..5_004i64).map(|i| (i - 2_500) * (1 << 50)).collect();
        let valid: Vec<bool> = (0..5_004usize).map(|i| i >= 3 && i % 11 != 5).collect();
        let table = |values| IdValues::Table {
            values,
            valid: &valid,
        };
        let spec: Vec<(&Packed, &[u32], IdValues<'_>)> = match r(12) % 3 {
            0 => vec![(&pv, &vals, affine())],
            1 => vec![(&pv, &vals, table(&narrow)), (&pf, &full, affine())],
            _ => vec![
                (&pf, &full, affine()),
                (&pv, &vals, table(&wide)),
                (&pv, &vals, affine()),
            ],
        };
        let cols: Vec<(&Packed, IdValues<'_>)> = spec.iter().map(|(p, _, v)| (*p, *v)).collect();
        let groups = key.groups();
        let want: Vec<GroupSums> = spec
            .iter()
            .map(|(_, codes, v)| naive(n, &selected, &group, groups, codes, *v))
            .collect();
        for (bits, chunk, threads) in [(6, 1, 4), (10, 2, 4), (14, 4, 4), (14, 16, 1)] {
            let scan = SumScan::new(&sel, &key, &cols, usize::MAX);
            let got = plain(scan.on(threads).in_ranges(bits, chunk).run()).unwrap();
            assert!(
                got == want,
                "case {case}: ranges of 2^{bits}, {chunk} morsels, {threads} threads"
            );
        }
        let none = Selection {
            none: true,
            ..sel.clone()
        };
        let got = SumScan::new(&none, &key, &cols, usize::MAX).run().unwrap();
        assert!(
            got.iter()
                .all(|s| s.len() == groups && s.iter().all(|x| x == (0, 0)))
        );
    }
}

/// Sums and counts past what a word holds: ids near 2^32 (a word takes 65,535 rows of them), many
/// rows of one group, in one word, in copies, in a run and by ranges of groups; the values of the
/// ids are `base + step × id`.
#[test]
fn words_are_emptied_before_they_overflow() {
    let n = 300_000usize;
    let top = u32::MAX - 15;
    let nibble = |i: usize| (splitmix(i as u64) % 16) as u32;
    let words = |from: usize, rows: usize| {
        (from..from + rows)
            .step_by(16)
            .map(|at| (0..16).fold(0u64, |w, k| w | (u64::from(nibble(at + k)) << (4 * k))))
            .collect::<Vec<u64>>()
    };
    let seg = 1 << 16;
    let segs: Vec<Segment> = (0..n)
        .step_by(seg)
        .map(|at| Segment {
            rows: seg.min(n - at),
            data: SegData::Plain(Ids::Bits {
                width: 4,
                base: top,
                words: words(at, seg.min(n - at)),
            }),
            min_id: top,
            max_id: u32::MAX,
        })
        .collect();
    let big = Packed::new(segs, Vec::new());
    let runs = pack_as(&vec![5u32; n], seg, Layout::Rle);
    let few: Vec<u32> = (0..n).map(|i| 1 + u32::from(i % 1_000 == 0)).collect();
    let many: Vec<u32> = (0..n)
        .map(|i| 1 + (i % 1_000) as u32 * u32::from(i % 9 == 0))
        .collect();
    let (pfew, pmany) = (
        pack_as(&few, seg, Layout::Plain),
        pack_as(&many, seg, Layout::Plain),
    );
    let (base, step) = (-7i64, 1i64 << 40);
    let high = IdValues::Affine { first: 3, base, step };
    let all = Selection::all(n);
    for (codes, packed, card) in [(&few, &pfew, 3usize), (&many, &pmany, 1_001)] {
        let key = Key::new(vec![KeyPart {
            codes: Col::Packed(packed),
            lut: None,
            card,
        }])
        .unwrap();
        let mut want = vec![(vec![0i128; card], vec![0u64; card]); 2];
        for (i, c) in codes.iter().enumerate() {
            let g = *c as usize;
            want[0].0[g] += i128::from(base) + i128::from(step) * i128::from(top + nibble(i));
            want[0].1[g] += 1;
            want[1].0[g] += 8;
            want[1].1[g] += 1;
        }
        let cols = [(&big, high), (&runs, affine())];
        for threads in [1, 4] {
            let scan = || SumScan::new(&all, &key, &cols, usize::MAX).on(threads);
            assert!(
                plain(scan().run()).unwrap() == want,
                "{card} groups, {threads} threads"
            );
            let ranges = plain(scan().in_ranges(8, 2).run()).unwrap();
            assert!(ranges == want, "{card} groups by ranges, {threads} threads");
        }
    }
    // one group: every row in one word
    let got = plain(SumScan::new(&all, &Key::single(), &[(&big, high)], usize::MAX).run()).unwrap();
    let ids: i128 = (0..n).map(|i| i128::from(top + nibble(i))).sum();
    assert_eq!(
        got[0],
        (
            vec![i128::from(base) * n as i128 + i128::from(step) * ids],
            vec![n as u64]
        )
    );
}

/// The sum of more ids than a 64-bit number holds: a file of a few runs can say so many rows
/// (which 32 bits do not count).
#[cfg(target_pointer_width = "64")]
#[test]
fn sums_of_ids_past_64_bits_are_exact() {
    let (rows, segs, id) = (1usize << 31, 3usize, u32::MAX - 1);
    let seg = Segment {
        rows,
        data: SegData::Rle {
            runs: vec![Run {
                start: 0,
                len: 1 << 31,
                id,
                packed: false,
            }],
            sub: Ids::Seq { first: 0 },
        },
        min_id: id,
        max_id: id,
    };
    let col = Packed::new(vec![seg; segs], Vec::new());
    let n = rows * segs;
    let ids = IdValues::Affine {
        first: 3,
        base: 0,
        step: 1,
    };
    let (all, key) = (Selection::all(n), Key::single());
    let got = plain(SumScan::new(&all, &key, &[(&col, ids)], usize::MAX).on(1).run()).unwrap();
    assert_eq!(got[0], (vec![i128::from(id) * n as i128], vec![n as u64]));
}

/// The memory a scan says it holds shrinks with the room it is given: fewer threads, then fewer
/// rows sorted at a time, down to one thread that holds one word per group.
#[test]
fn a_scan_takes_the_room_it_is_given() {
    let n = 400_000usize;
    let keys: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64) % 300_000) as u32)
        .collect();
    let vals: Vec<u32> = (0..n).map(|i| 1 + (i % 100) as u32).collect();
    let (pk, pv) = (
        pack_as(&keys, 1 << 16, Layout::Plain),
        pack_as(&vals, 1 << 16, Layout::Plain),
    );
    let key = Key::new(vec![KeyPart {
        codes: Col::Packed(&pk),
        lut: None,
        card: 300_001,
    }])
    .unwrap();
    set_threads(Some(4));
    let all = Selection::all(n);
    let cols = [(&pv, affine())];
    let free = SumScan::new(&all, &key, &cols, usize::MAX);
    let tight = SumScan::new(&all, &key, &cols, free.bytes() - 1);
    assert!(tight.bytes() < free.bytes());
    let least = SumScan::new(&all, &key, &cols, 0);
    assert!(least.bytes() <= tight.bytes());
    assert!(least.bytes() >= 300_001 * (8 + 12), "{}", least.bytes());
    let want = plain(free.run()).unwrap();
    assert!(plain(tight.run()).unwrap() == want && plain(least.run()).unwrap() == want);
    // amounts of 26 bits through a table: one word a group, whatever the number of groups, and the
    // result keeps them as they are
    let values: Vec<i64> = (0..104i64).map(|i| i * 500_000).collect();
    let valid: Vec<bool> = (0..104).map(|i| i >= 3).collect();
    let table = IdValues::Table {
        values: &values,
        valid: &valid,
    };
    let sums = SumScan::new(&all, &key, &[(&pv, table)], usize::MAX)
        .run()
        .unwrap();
    assert!(sums[0].bytes() < 300_001 * 9, "{}", sums[0].bytes());
    let some: Vec<usize> = (0..300_100).step_by(3).collect();
    let of = some.iter().map(|g| sums[0].get(*g));
    let both = of.fold((0i128, 0u64), |(s, n), x| (s + x.0, n + x.1));
    assert_eq!(sums[0].total(&some), both);
    set_threads(None);
}

/// Totals are held in 64 bits only when no group can pass them: just within, and just past, one group
/// having nearly every row.
#[test]
fn totals_near_64_bits_are_exact() {
    let n = 150_000usize;
    let keys: Vec<u32> = (0..n)
        .map(|i| 1 + if i % 50 == 0 { (i % 9_000) as u32 } else { 0 })
        .collect();
    let vals: Vec<u32> = (0..n).map(|i| 1 + u32::from(i % 1_000 == 0)).collect();
    let (pk, pv) = (
        pack_as(&keys, 1 << 16, Layout::Plain),
        pack_as(&vals, 1 << 16, Layout::Plain),
    );
    let key = Key::new(vec![KeyPart {
        codes: Col::Packed(&pk),
        lut: None,
        card: 9_001,
    }])
    .unwrap();
    let all = Selection::all(n);
    let most = i64::MAX / n as i64;
    for (value, bytes) in [
        (most, 12),
        (-most, 12),
        (most + 1, 24),
        (i64::MAX, 24),
        (i64::MIN, 24),
    ] {
        // (by data id: three more than the code)
        let values = [0, 0, 0, 0, value, 0];
        let valid = [false, false, false, false, true, true];
        let table = IdValues::Table {
            values: &values,
            valid: &valid,
        };
        let mut want = vec![(0i128, 0u64); 9_001];
        for (k, v) in keys.iter().zip(&vals) {
            want[*k as usize].0 += i128::from(values[*v as usize + 3]);
            want[*k as usize].1 += 1;
        }
        for threads in [1, 4] {
            let scan = SumScan::new(&all, &key, &[(&pv, table)], usize::MAX);
            let got = scan.on(threads).in_ranges(9, 1).run().unwrap();
            assert!(got[0].iter().eq(want.iter().copied()), "{value}");
            assert_eq!(got[0].bytes(), 9_001 * bytes, "{value}");
            // (several groups together, one past the last among them)
            let some: Vec<usize> = (0..9_100).step_by(7).collect();
            let of = some.iter().filter_map(|g| want.get(*g));
            let both = of.fold((0i128, 0u64), |(s, n), x| (s + x.0, n + x.1));
            assert_eq!(got[0].total(&some), both, "{value}");
        }
    }
}

/// Throughput of the grouped-sum kernel on the engine bench's shapes, 1 and all threads, best of
/// 5 (`BICRAFT_MICRO_ROWS`, default 10 M; 2^20-row segments like VertiPaq's):
/// - Q03: one value-encoded column (21-bit ids) by a 10-bit foreign key through a lookup to
///   10 groups;
/// - Q04: two columns (one value-encoded, one in long RLE runs) by a foreign key to 36 groups;
/// - Q05: one column by two keys (51 × 10 groups);
/// - Q16-like: a column in long RLE runs by a foreign key of 1,001 groups (a SUMX of quantity
///   times a product attribute);
/// - Q08-like: Q03 filtered on a column at ~67 % selectivity;
/// - table: Q03 with a hash-encoded column (60,000 values) read through a table (Currency-like
///   sums in an i64);
/// - Q15-like: one group under a filter that keeps a range of values, 30 % of the rows, the column
///   value-encoded, then read through a table;
/// - Q09-like: two columns by a foreign key under two filters that keep 1 row in 15 together;
/// - Q10-like: one column by the days of one year, the filter and the grouping on one column;
/// - Q17: one column by customer, a tenth as many as the rows, numbered in no order, the column
///   value-encoded, then read through a table.
#[test]
#[ignore]
fn kernel_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10_000_000);
    let seg = 1 << 20;
    let t0 = Instant::now();
    let fk: Vec<u32> = (0..n).map(|i| 1 + (splitmix(i as u64) % 1000) as u32).collect();
    let date: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x51) % 1096) as u32)
        .collect();
    let store: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x77) % 50) as u32)
        .collect();
    let amount: Vec<u32> = (0..n)
        .map(|i| 1 + ((splitmix(i as u64 ^ 0x9E37) >> 7) % ((1 << 21) - 8)) as u32)
        .collect();
    let qty: Vec<u32> = (0..n).map(|i| 1 + ((i / 3000) % 10) as u32).collect();
    // a hash-encoded amount: 60,000 distinct values read through a table
    let price: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x3C) % 60_000) as u32)
        .collect();
    // a quantity in no order (4 bits a row)
    let basket: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0xA5) % 10) as u32)
        .collect();
    let pbasket = pack_as(&basket, seg, Layout::Plain);
    let customers = (n / 10).max(1);
    let customer: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0xC0) % customers as u64) as u32)
        .collect();
    let pcustomer = pack_as(&customer, seg, Layout::Plain);
    // (7,919 is prime: another customer for each, but where the number of them is a multiple of it)
    let shuffled: Vec<u32> = (0..=customers as u64)
        .map(|c| (c * 7_919 % (customers as u64 + 1)) as u32)
        .collect();
    let by_customer = Key::new(vec![KeyPart {
        codes: Col::Packed(&pcustomer),
        lut: Some(&shuffled),
        card: customers + 1,
    }])
    .unwrap();
    let (pfk, pdate, pstore, pamount, pqty, pprice) = (
        pack_as(&fk, seg, Layout::Plain),
        pack_as(&date, seg, Layout::Plain),
        pack_as(&store, seg, Layout::Plain),
        pack_as(&amount, seg, Layout::Plain),
        pack_as(&qty, seg, Layout::Rle),
        pack_as(&price, seg, Layout::Plain),
    );
    drop((fk, date, store, amount, qty, price, basket, customer));
    println!("rows {n}, built in {:?}", t0.elapsed());
    let cat_lut: Vec<u32> = (0..1001u32).map(|c| c % 10).collect();
    let month_lut: Vec<u32> = (0..1097u32).map(|c| (c / 31) % 36).collect();
    let allowed_qty: Vec<bool> = (0..11).map(|c| c % 3 != 0).collect();
    let values: Vec<i64> = (0..60_004i64).map(|i| i * 100 - 7).collect();
    let valid: Vec<bool> = (0..60_004usize).map(|i| i >= 3).collect();
    let by_cat = Key::new(vec![KeyPart {
        codes: Col::Packed(&pfk),
        lut: Some(&cat_lut),
        card: 10,
    }])
    .unwrap();
    let by_product = Key::new(vec![KeyPart {
        codes: Col::Packed(&pfk),
        lut: None,
        card: 1001,
    }])
    .unwrap();
    let by_month = Key::new(vec![KeyPart {
        codes: Col::Packed(&pdate),
        lut: Some(&month_lut),
        card: 36,
    }])
    .unwrap();
    let by_store_cat = Key::new(vec![
        KeyPart {
            codes: Col::Packed(&pstore),
            lut: None,
            card: 51,
        },
        KeyPart {
            codes: Col::Packed(&pfk),
            lut: Some(&cat_lut),
            card: 10,
        },
    ])
    .unwrap();
    let all = Selection::all(n);
    let filtered = Selection {
        rows: n,
        preds: vec![Pred {
            codes: Col::Packed(&pqty),
            allowed: &allowed_qty,
        }],
        masks: Vec::new(),
        none: false,
        ..Selection::default()
    };
    let pred = |codes, allowed| Pred { codes, allowed };
    let of = |preds| Selection {
        rows: n,
        preds,
        masks: Vec::new(),
        none: false,
        ..Selection::default()
    };
    // 3 baskets of 10; a year of three; that year and 2 categories of 10
    let big_basket: Vec<bool> = (0..11).map(|c| c >= 8).collect();
    let year: Vec<bool> = (0..1097).map(|c| (366..731).contains(&c)).collect();
    let two_cats: Vec<bool> = (0..1001).map(|c| c % 10 == 1 || c % 10 == 2).collect();
    let baskets = of(vec![pred(Col::Packed(&pbasket), &big_basket[..])]);
    let one_year = of(vec![pred(Col::Packed(&pdate), &year[..])]);
    let year_cats = of(vec![
        pred(Col::Packed(&pdate), &year[..]),
        pred(Col::Packed(&pfk), &two_cats[..]),
    ]);
    let none = Key::single();
    let region_lut: Vec<u32> = (0..51u32).map(|c| c % 5).collect();
    let by_region = Key::new(vec![KeyPart {
        codes: Col::Packed(&pstore),
        lut: Some(&region_lut),
        card: 5,
    }])
    .unwrap();
    let day_lut: Vec<u32> = (0..1097u32)
        .map(|c| if (366..731).contains(&c) { c - 365 } else { 0 })
        .collect();
    let by_day = Key::new(vec![KeyPart {
        codes: Col::Packed(&pdate),
        lut: Some(&day_lut),
        card: 366,
    }])
    .unwrap();
    let affine = affine();
    let table = IdValues::Table {
        values: &values,
        valid: &valid,
    };
    type Case<'c> = (
        &'c str,
        &'c Selection<'c>,
        &'c Key<'c>,
        Vec<(&'c Packed, IdValues<'c>)>,
    );
    let cases: Vec<Case<'_>> = vec![
        ("Q03 sum by category", &all, &by_cat, vec![(&pamount, affine)]),
        (
            "Q04 2 sums by month (1 in runs)",
            &all,
            &by_month,
            vec![(&pamount, affine), (&pqty, affine)],
        ),
        (
            "Q05 sum by store x category",
            &all,
            &by_store_cat,
            vec![(&pamount, affine)],
        ),
        (
            "Q08-like filtered, by category",
            &filtered,
            &by_cat,
            vec![(&pamount, affine)],
        ),
        ("table values by category", &all, &by_cat, vec![(&pprice, table)]),
        (
            "Q16-like run column by product",
            &all,
            &by_product,
            vec![(&pqty, affine)],
        ),
        (
            "Q15-like filtered, one group",
            &baskets,
            &none,
            vec![(&pamount, affine)],
        ),
        ("Q15-like, table values", &baskets, &none, vec![(&pprice, table)]),
        (
            "Q09-like 2 filters, 2 sums by region",
            &year_cats,
            &by_region,
            vec![(&pamount, affine), (&pbasket, affine)],
        ),
        (
            "Q10-like a year, by day",
            &one_year,
            &by_day,
            vec![(&pamount, affine)],
        ),
        ("Q17 by customer", &all, &by_customer, vec![(&pamount, affine)]),
        (
            "Q17 by customer, table values",
            &all,
            &by_customer,
            vec![(&pprice, table)],
        ),
    ];
    let more = MoreGroupings::new(n, seg);
    let (keys, by) = (more.keys(), Selection::all(n));
    let mut cases = cases;
    for (name, key, columns) in &keys {
        let all = [&more.amount, &more.price, &more.quantity];
        let read = [affine, table, affine];
        let cols = all.into_iter().zip(read).take(*columns).collect();
        cases.push((*name, &by, key, cols));
    }
    let only = bicraft_env::var("BICRAFT_MICRO_ONLY").unwrap_or_default();
    cases.retain(|c| only.is_empty() || only.split(',').any(|o| c.0.contains(o)));
    let max = configured_threads();
    let time = |f: &mut dyn FnMut()| {
        f();
        let mut best = f64::MAX;
        // at least 15 runs and 0.3 s: the cores parked by a single-threaded case wake up
        let start = Instant::now();
        let mut runs = 0;
        while runs < 15 || start.elapsed().as_secs_f64() < 0.3 {
            let t = Instant::now();
            f();
            best = best.min(t.elapsed().as_secs_f64());
            runs += 1;
        }
        best
    };
    // warm-up: the pool's workers and the clock
    for (_, sel, key, cols) in &cases {
        for _ in 0..5 {
            let _ = SumScan::new(sel, key, cols, usize::MAX).run();
        }
    }
    for t in [1usize, max] {
        for (name, sel, key, cols) in &cases {
            let s = time(&mut || {
                let _ = SumScan::new(sel, key, cols, usize::MAX).on(t).run();
            });
            println!(
                "threads {t:>2}  {name:<36} {:>8.2} ms  {:>7.0} M rows/s",
                s * 1e3,
                n as f64 / s / 1e6
            );
        }
    }
}

/// Groupings unlike the bench's, for [`kernel_micro`]: more keys and columns, keys of unequal weight, rows
/// in the order of their key, and numbers of groups between a few and one for each row.
struct MoreGroupings {
    amount: Packed,
    price: Packed,
    quantity: Packed,
    /// Columns to group by, how many groups each makes, and the group of each data id.
    by: Vec<(Packed, usize, Vec<u32>)>,
}

impl MoreGroupings {
    fn new(n: usize, seg: usize) -> MoreGroupings {
        let column = |salt: u64, distinct: u64| -> Vec<u32> {
            let row = |i: usize| 1 + ((splitmix(i as u64 ^ salt) >> 7) % distinct) as u32;
            (0..n).map(row).collect()
        };
        let plain = |ids: Vec<u32>| pack_as(&ids, seg, Layout::Plain);
        let same = |ids: u32| (0..=ids).collect::<Vec<u32>>();
        // one id in two rows out of three, the others seldom
        let skewed = |ids: Vec<u32>| ids.into_iter().map(|x| if x % 3 == 0 { x } else { 7 });
        let sorted = (0..n).map(|i| 1 + (i / 10) as u32).collect();
        let by = [
            (plain(column(1, 200)), 201, same(200)),
            (plain(column(2, 1_000)), 11, (0..=1_000).map(|c| c % 11).collect()),
            (plain(column(3, 1_826)), 6, (0..=1_826).map(|c| c / 366).collect()),
            (plain(column(4, 5)), 6, same(5)),
            (plain(column(5, 20_000)), 20_001, same(20_000)),
            (plain(column(6, 200_000)), 200_001, same(200_000)),
            (
                plain(skewed(column(7, 200_000)).collect()),
                200_001,
                same(200_000),
            ),
            (plain(sorted), n / 10 + 2, same((n / 10 + 1) as u32)),
            (plain(column(8, n as u64)), n + 1, same(n as u32)),
            (plain(skewed(column(9, 200)).collect()), 201, same(200)),
        ];
        MoreGroupings {
            amount: plain(column(10, (1 << 21) - 8)),
            price: plain(column(11, 60_000)),
            quantity: plain(column(12, 10)),
            by: by.into(),
        }
    }

    /// Each grouping with its name, and how many of the three columns it adds up.
    fn keys(&self) -> Vec<(&'static str, Key<'_>, usize)> {
        let cases: [(&'static str, &[usize], usize); 12] = [
            ("three keys, 13,000 groups", &[0, 1, 2], 1),
            ("four keys, 80,000 groups", &[0, 1, 2, 3], 1),
            ("two keys, 3 columns", &[0, 1], 3),
            ("three keys, 3 columns", &[1, 2, 3], 3),
            ("20,000 groups", &[4], 1),
            ("20,000 groups, 3 columns", &[4], 3),
            ("200,000 groups", &[5], 1),
            ("200,000 groups, 3 columns", &[5], 3),
            ("200,000 groups, skewed", &[6], 1),
            ("a group per 10 rows, in order", &[7], 1),
            ("a group per row", &[8], 1),
            ("skewed store x category", &[9, 1], 1),
        ];
        let key = |by: &[usize]| {
            let part = |k: &usize| {
                let (codes, card, lut) = &self.by[*k];
                KeyPart {
                    codes: Col::Packed(codes),
                    lut: Some(lut),
                    card: *card,
                }
            };
            Key::new(by.iter().map(part).collect()).unwrap()
        };
        cases.map(|(name, by, columns)| (name, key(by), columns)).into()
    }
}

/// Sums by one to five keys whose tables are of every length the loops know and past the longest, over a few
/// groups or many, one or three columns, with and without a filter: a naive loop's.
#[test]
fn sums_by_any_number_of_keys_match_a_naive_loop() {
    // data ids of each key: tables of 4,096, 65,536 and 1,048,576 entries, and one longer
    let lengths = [20usize, 4_095, 4_096, 5_000, 70_000, 1_100_000];
    for case in 0..48u64 {
        let r = |k: u64| splitmix(case.wrapping_mul(7_919).wrapping_add(k));
        let n = 2_000 + (r(1) % 30_000) as usize;
        let seg = [4_096usize, 5_000, 65_536][(r(2) % 3) as usize];
        let keys = 1 + (case % 5) as usize;
        let columns: Vec<(Vec<u32>, Vec<u32>, usize)> = (0..keys as u64)
            .map(|k| {
                let ids = lengths[(r(10 + k) % lengths.len() as u64) as usize];
                let card = [3usize, 7, 40][(r(20 + k) % 3) as usize];
                // (one key in runs now and then)
                let every = if r(30 + k).is_multiple_of(5) { 900 } else { 1 };
                let id = |i: usize| 1 + (splitmix((i / every) as u64 ^ r(40 + k)) % ids as u64) as u32;
                let table = (0..=ids).map(|c| (splitmix(c as u64 ^ r(50 + k)) % card as u64) as u32);
                ((0..n).map(id).collect(), table.collect(), card)
            })
            .collect();
        let packed: Vec<Packed> = columns
            .iter()
            .map(|(ids, ..)| pack_as(ids, seg, Layout::Mixed))
            .collect();
        let parts = packed.iter().zip(&columns).map(|(p, (_, table, card))| KeyPart {
            codes: Col::Packed(p),
            lut: Some(table),
            card: *card,
        });
        let key = Key::new(parts.collect()).unwrap();
        let group = |i: usize| {
            columns.iter().fold(0, |g, (ids, table, card)| {
                g * card + table[ids[i] as usize] as usize
            })
        };
        let values: Vec<Vec<u32>> = (0..if r(3).is_multiple_of(2) { 1 } else { 3 })
            .map(|c| {
                (0..n)
                    .map(|i| (splitmix(i as u64 ^ r(60 + c)) % 900) as u32)
                    .collect()
            })
            .collect();
        let held: Vec<Packed> = values.iter().map(|v| pack_as(v, seg, Layout::Plain)).collect();
        let cols: Vec<_> = held.iter().map(|p| (p, affine())).collect();
        let mask: Vec<bool> = (0..n)
            .map(|i| splitmix(i as u64 ^ r(70)) % 9 < r(71) % 9)
            .collect();
        let sel = Selection {
            masks: if r(4).is_multiple_of(3) {
                vec![&mask[..]]
            } else {
                Vec::new()
            },
            ..Selection::all(n)
        };
        for threads in [1, 4] {
            let sums = SumScan::new(&sel, &key, &cols, usize::MAX)
                .on(threads)
                .run()
                .unwrap();
            for (v, got) in values.iter().zip(&sums) {
                let mut want = vec![(0i128, 0u64); key.groups()];
                for i in (0..n).filter(|i| sel.masks.first().is_none_or(|m| m[*i])) {
                    // (0: the blank)
                    if v[i] != 0 {
                        let w = &mut want[group(i)];
                        *w = (w.0 + i128::from(v[i] + 3), w.1 + 1);
                    }
                }
                assert!(
                    got.iter().eq(want),
                    "case {case}: {keys} keys, {n} rows, {threads} threads"
                );
            }
        }
    }
}

/// Grouped scans through [`scan_groups`], [`scan`] and [`mask`] on the shapes the
/// column-store techniques target (`docs/dev/column-store.md`, "Micro-benches"),
/// median and best of the runs (at least 7 and 1 s per case), all threads
/// (`BICRAFT_MICRO_ROWS`, default 10 M; `BICRAFT_MICRO_ONLY=radix,merge,preds,skip` for a
/// subset):
/// - radix: one group per customer (rows / 10 groups, as Q17), first row and integer sums;
/// - merge: per-worker states of 100 k and 900 k groups (counts, under the 8 MiB radix limit);
/// - preds: two predicates, the less selective first (a 90 % one, then a 10 % one);
/// - skip: a filter on one store of a fact sorted by quantity then store within each 1 Mi-row
///   segment (as VertiPaq orders a segment), and a filter on a customer range (ids > 65,536).
#[test]
#[ignore]
fn groups_micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.replace('_', "").parse().ok())
        .unwrap_or(10_000_000);
    let only = bicraft_env::var("BICRAFT_MICRO_ONLY").unwrap_or_default();
    let want = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
    let seg = 1 << 20;
    let customers = (n / 10).max(1);
    let t0 = Instant::now();
    let cust: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0xC0) % customers as u64) as u32)
        .collect();
    let amount: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x9E37) % 5000) as u32)
        .collect();
    let store: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x77) % 200) as u32)
        .collect();
    let qty: Vec<u32> = (0..n)
        .map(|i| 1 + (splitmix(i as u64 ^ 0x51) % 10) as u32)
        .collect();
    // sorted by quantity then store within each segment
    let mut sorted: Vec<(u32, u32)> = qty.iter().copied().zip(store.iter().copied()).collect();
    for ch in sorted.chunks_mut(seg) {
        ch.sort_unstable();
    }
    let s_store: Vec<u32> = sorted.iter().map(|p| p.1).collect();
    let s_qty: Vec<u32> = sorted.iter().map(|p| p.0).collect();
    drop(sorted);
    // customers in row order (a fact loaded by customer)
    let s_cust: Vec<u32> = (0..n).map(|i| 1 + (i / 10) as u32).collect();
    // the columns live as long as the test: leaked, so the keys borrow them for 'static
    let leak = |p: Packed| -> &'static Packed { Box::leak(Box::new(p)) };
    let pcust = leak(pack_as(&cust, seg, Layout::Plain));
    let pamount = leak(pack_as(&amount, seg, Layout::Plain));
    let pstore = leak(pack_as(&store, seg, Layout::Plain));
    let pqty = leak(pack_as(&qty, seg, Layout::Plain));
    let psstore = leak(pack_as(&s_store, seg, Layout::Mixed));
    let pscust = leak(pack_as(&s_cust, seg, Layout::Plain));
    let psqty = leak(pack_as(&s_qty, seg, Layout::Rle));
    // the stores of the sorted rows, bit-packed (no runs)
    let psstore_bits = leak(pack_as(&s_store, seg, Layout::Plain));
    drop((cust, amount, store, qty, s_store, s_cust, s_qty));
    println!(
        "rows {n}, {customers} customers, built in {:?}, {} threads",
        t0.elapsed(),
        configured_threads()
    );
    let per_code: Vec<Option<i64>> = (0..5004i64).map(|v| (v > 0).then_some(v * 3)).collect();
    let time = |name: &str, f: &mut dyn FnMut() -> usize| {
        let check = f();
        let mut ts = Vec::new();
        let start = Instant::now();
        while ts.len() < 7 || start.elapsed().as_secs_f64() < 1.0 {
            let t = Instant::now();
            std::hint::black_box(f());
            ts.push(t.elapsed().as_secs_f64() * 1e3);
        }
        ts.sort_by(f64::total_cmp);
        println!(
            "{name:<44} median {:>9.2} ms  best {:>9.2} ms  ({} runs, check {check})",
            ts[ts.len() / 2],
            ts[0],
            ts.len()
        );
    };
    let all = Selection::all(n);
    let key_of = |codes: &'static Packed, card: usize| {
        Key::new(vec![KeyPart {
            codes: Col::Packed(codes),
            lut: None,
            card,
        }])
        .unwrap()
    };
    if want("radix") {
        let by_cust = key_of(pcust, customers + 1);
        time("radix: first row by customer", &mut || {
            let f = scan_groups(&all, &by_cust, None, 4, FirstRow::new).unwrap();
            f.0.iter().filter(|r| **r != u32::MAX).count()
        });
        time("radix: integer sums by customer", &mut || {
            let s = scan_groups(&all, &by_cust, Some(Col::Packed(pamount)), 24, |g| {
                IntSums::new(g, &per_code)
            })
            .unwrap();
            s.counts.iter().filter(|c| **c > 0).count()
        });
    }
    if want("merge") {
        for g in [100_000usize, 900_000] {
            // the customer codes folded to `g` groups
            let lut: Vec<u32> = (0..=customers as u32 + 1).map(|c| c % g as u32).collect();
            let lut: &'static [u32] = Box::leak(lut.into_boxed_slice());
            let key = Key::new(vec![KeyPart {
                codes: Col::Packed(pcust),
                lut: Some(lut),
                card: g,
            }])
            .unwrap();
            time(&format!("merge: counts by {g} groups"), &mut || {
                let c = scan_groups(&all, &key, None, 8, Counts::new).unwrap();
                c.0.iter().filter(|x| **x > 0).count()
            });
        }
    }
    if want("preds") {
        let wide: Vec<bool> = (0..202).map(|c| c % 10 != 0).collect();
        let narrow: Vec<bool> = (0..12).map(|c| c == 4).collect();
        let sel = Selection {
            rows: n,
            preds: vec![
                Pred {
                    codes: Col::Packed(pstore),
                    allowed: &wide,
                },
                Pred {
                    codes: Col::Packed(pqty),
                    allowed: &narrow,
                },
            ],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let by_store = key_of(pstore, 201);
        time("preds: 90 % then 10 %, counts by store", &mut || {
            let c = scan(&sel, &by_store, None, configured_threads(), || Counts::new(201)).unwrap();
            c.0.iter().sum::<u64>() as usize
        });
        time("preds: 90 % then 10 %, mask", &mut || {
            mask(&sel, configured_threads()).iter().filter(|x| **x).count()
        });
        // the same predicates on sorted segments: the quantity lies in long runs
        let sel = Selection {
            rows: n,
            preds: vec![
                Pred {
                    codes: Col::Packed(psstore_bits),
                    allowed: &wide,
                },
                Pred {
                    codes: Col::Packed(psqty),
                    allowed: &narrow,
                },
            ],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        time("preds: 90 % then 10 % (in runs), sorted, count", &mut || {
            let c = scan(&sel, &Key::single(), None, configured_threads(), || {
                Counts::new(1)
            })
            .unwrap();
            c.0[0] as usize
        });
    }
    if want("skip") {
        let one: Vec<bool> = (0..202).map(|c| c == 17).collect();
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(psstore),
                allowed: &one,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        time("skip: one store, sorted segments, count", &mut || {
            let c = scan(&sel, &Key::single(), None, configured_threads(), || {
                Counts::new(1)
            })
            .unwrap();
            c.0[0] as usize
        });
        // a range of 1 % of the customers in the middle
        let (lo, hi) = (customers / 2, customers / 2 + customers / 100);
        let range: Vec<bool> = (0..=customers + 1).map(|c| (lo..hi).contains(&c)).collect();
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(pscust),
                allowed: &range,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        time("skip: customer range, ordered fact, count", &mut || {
            let c = scan(&sel, &Key::single(), None, configured_threads(), || {
                Counts::new(1)
            })
            .unwrap();
            c.0[0] as usize
        });
    }
}

/// The rows a scan notes while it filters them are those its filters keep, and the scans that read
/// them in place of the filters give the same: predicates and masks, runs and packed segments,
/// segments no row of which passes, several kernels, tables that end inside a block. A scan
/// that leaves blocks out has not found them.
#[test]
pub(super) fn rows_noted_by_a_scan_filter_the_next_ones() {
    for case in 0..24u64 {
        let r = |k: u64| splitmix(case.wrapping_mul(32_452_843).wrapping_add(k));
        let n = 1 + (r(1) % 300_000) as usize;
        let seg = [3_000usize, 65_536, 1 << 20][(r(2) % 3) as usize];
        let layout = [Layout::Plain, Layout::Mixed][(r(3) % 2) as usize];
        let card = [6u64, 400][(r(4) % 2) as usize];
        // (in order or not: whole segments then lie outside of a range)
        let sorted = r(5).is_multiple_of(2);
        let a: Vec<u32> = (0..n)
            .map(|i| match sorted {
                true => (i as u64 * card / n as u64) as u32,
                false => (splitmix(i as u64 ^ r(6)) % card) as u32,
            })
            .collect();
        let b: Vec<u32> = (0..n).map(|i| (splitmix(i as u64 ^ r(7)) % 9) as u32).collect();
        let vals: Vec<u32> = (0..n)
            .map(|i| 1 + (splitmix(i as u64 ^ r(8)) % 90) as u32)
            .collect();
        let (pa, pb, pv) = (
            pack_as(&a, seg, layout),
            pack_as(&b, seg, layout),
            pack_as(&vals, seg, layout),
        );
        let few = [2u64, 50, 90][(r(9) % 3) as usize];
        let ok_a: Vec<bool> = (0..card).map(|c| splitmix(c ^ r(10)) % 100 < few).collect();
        let ok_b: Vec<bool> = (0..9).map(|c| splitmix(c ^ r(11)) % 100 < 70).collect();
        let mask: Vec<bool> = (0..n)
            .map(|i| !splitmix(i as u64 ^ r(12)).is_multiple_of(5))
            .collect();
        let pred = |codes, allowed| Pred {
            codes: Col::Packed(codes),
            allowed,
        };
        let filters = Selection {
            rows: n,
            preds: vec![pred(&pa, &ok_a[..]), pred(&pb, &ok_b[..])],
            masks: if r(13).is_multiple_of(2) {
                vec![&mask[..]]
            } else {
                Vec::new()
            },
            ..Selection::default()
        };
        let keeps =
            |i: usize| ok_a[a[i] as usize] && ok_b[b[i] as usize] && (filters.masks.is_empty() || mask[i]);
        let key = || {
            Key::new(vec![KeyPart {
                codes: Col::Packed(&pb),
                lut: None,
                card: 9,
            }])
            .unwrap()
        };
        let found = Found::new(n);
        assert!(found.set().is_none());
        let noting = Selection {
            found: Some(&found),
            ..filters.clone()
        };
        let threads = 1 + (r(14) % 4) as usize;
        let first = scan(&noting, &key(), None, threads, || Counts::new(9)).unwrap();
        let set = found.set().unwrap();
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            (0..n).filter(|i| keeps(*i)).collect::<Vec<_>>()
        );
        let known = Selection {
            kept: Some(&set),
            ..filters.clone()
        };
        assert_eq!(
            first.0,
            scan(&known, &key(), None, threads, || Counts::new(9)).unwrap().0
        );
        assert_eq!(mask_of(&filters), mask_of(&known));
        for key in [key(), Key::single()] {
            let sums = |sel| sum_by_id_multi(sel, &key, &[(&pv, affine())], threads).unwrap();
            assert_eq!(sums(&filters), sums(&known), "case {case}");
            let met = |sel| distinct_bits(sel, &key, Col::Packed(&pv), 91).unwrap().bits;
            assert_eq!(met(&filters), met(&known), "case {case}");
        }
        let read: Vec<u32> = (0..n).filter(|i| keeps(*i)).map(|i| vals[i]).collect();
        assert_eq!(set.codes_of(Col::Packed(&pv)).unwrap(), read);
        assert_eq!(set.codes_of(Col::Plain(&vals)).unwrap(), read);
        // half of the blocks only
        let half = Found::new(n);
        for start in (0..n).step_by(BLOCK * 2) {
            half.note(start, &vec![true; BLOCK.min(n - start)], true);
        }
        assert_eq!(half.set().is_some(), n <= BLOCK);
    }
}

fn mask_of(sel: &Selection<'_>) -> Vec<bool> {
    mask(sel, 4)
}

/// A filter on a column of many values, tested by bits of every length its table may have, alone and
/// beside another, keeps the rows a test of each row keeps, whichever column is read first.
#[test]
pub(super) fn filters_on_columns_of_many_values_keep_their_rows() {
    let n = SAMPLED_FROM.get() + 3 * BLOCK + 77;
    let mut x = 9u64;
    let mut next = |most: u64| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (x >> 33) % most
    };
    for card in [60usize, 4_000, 70_000, (1 << 21) + 5, (1 << 23) + 9] {
        let codes: Vec<u32> = (0..n).map(|_| next(card as u64) as u32).collect();
        let few: Vec<u32> = (0..n).map(|_| next(9) as u32).collect();
        for share in [2u64, 50] {
            let allowed: Vec<bool> = (0..card).map(|_| next(share) == 0).collect();
            let some: Vec<bool> = (0..9).map(|c| c % 4 != 1).collect();
            let far = Pred {
                codes: Col::Plain(&codes),
                allowed: &allowed,
            };
            let near = Pred {
                codes: Col::Plain(&few),
                allowed: &some,
            };
            for preds in [vec![far], vec![far, near], vec![near, far]] {
                let want: Vec<u32> = (0..n)
                    .filter(|r| {
                        let both = preds.len() == 1 || some[few[*r] as usize];
                        both && allowed[codes[*r] as usize]
                    })
                    .map(|r| r as u32)
                    .collect();
                let sel = Selection {
                    rows: n,
                    preds,
                    ..Selection::default()
                };
                assert_eq!(rows(&sel, 2), want, "{card} values, one in {share}");
            }
        }
    }
}

/// Rows in the order of their days, some of them dropped by a filter: a block is of one day or of a few in turn, and
/// its rows left are added together, masked or listed.
#[test]
pub(super) fn sums_and_counts_of_rows_in_order_match_a_naive_loop() {
    for case in 0..24u64 {
        let r = |k: u64| splitmix(case.wrapping_mul(7_001).wrapping_add(k));
        let n = 30_000 + (r(1) % 20_000) as usize;
        // days of 200 to 9,000 rows, and a year of several of them
        let (mut days, mut day) = (Vec::with_capacity(n), 0u32);
        while days.len() < n {
            day += 1;
            let len = 200 + (splitmix(r(2) ^ u64::from(day)) % [800, 8_800][(case % 2) as usize]) as usize;
            days.extend(std::iter::repeat_n(day, len.min(n - days.len())));
        }
        let years: Vec<u32> = days.iter().map(|d| 1 + d / 5).collect();
        let kinds: Vec<u32> = (0..n).map(|i| (splitmix(i as u64 ^ r(3)) % 40) as u32).collect();
        let vals: Vec<u32> = (0..n).map(|i| (splitmix(i as u64 ^ r(4)) % 150) as u32).collect();
        let (pd, py) = (pack_rle(&days, 16_384), pack_rle(&years, 16_384));
        let (pk, pv) = (
            pack_as(&kinds, 16_384, Layout::Plain),
            pack_as(&vals, 16_384, Layout::Plain),
        );
        // a filter that keeps one row in forty, or most of them
        let keeps = [1u32, 3, 12, 25, 39][(r(5) % 5) as usize];
        let allowed: Vec<bool> = (0..40).map(|k| k < keeps).collect();
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&pk),
                allowed: &allowed,
            }],
            ..Selection::default()
        };
        let part = |p, card: u32| KeyPart {
            codes: Col::Packed(p),
            lut: None,
            card: card as usize + 1,
        };
        let keys = match case % 3 {
            0 => vec![part(&pd, day)],
            1 => vec![part(&pd, day), part(&py, 1 + day / 5)],
            _ => vec![part(&py, 1 + day / 5)],
        };
        let key = Key::new(keys).unwrap();
        let group = |i: usize| match case % 3 {
            0 => days[i] as usize,
            1 => days[i] as usize * (2 + day as usize / 5) + years[i] as usize,
            _ => years[i] as usize,
        };
        let mut want = vec![(0i128, 0u64); key.groups()];
        let mut rows = vec![0u64; key.groups()];
        for i in (0..n).filter(|i| allowed[kinds[*i] as usize]) {
            rows[group(i)] += 1;
            if vals[i] != 0 {
                want[group(i)].0 += i128::from(vals[i]) * 10 - 70;
                want[group(i)].1 += 1;
            }
        }
        // the value of a data id, computed from it or read from a table
        let (base, step) = (-100i64, 10i64);
        let table: Vec<i64> = (0..160).map(|id| base + step * id).collect();
        let valid: Vec<bool> = (0..160).map(|id| id > 2).collect();
        let read = [
            IdValues::Affine { first: 3, base, step },
            IdValues::Table {
                values: &table,
                valid: &valid,
            },
        ];
        for of in read {
            for threads in [1, 3] {
                let got = SumScan::new(&sel, &key, &[(&pv, of)], usize::MAX)
                    .on(threads)
                    .run()
                    .unwrap();
                let got: Vec<(i128, u64)> = got[0].iter().collect();
                assert_eq!(got, want, "case {case}, {keeps} of 40 kept, {of:?}");
            }
        }
        let got = scan(&sel, &key, None, 2, || Counts::new(key.groups())).unwrap();
        assert_eq!(got.0, rows, "case {case}: rows");
    }
}

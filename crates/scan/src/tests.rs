//! Kernel tests against naive loops, and the kernels' micro-bench (`docs/dev/engine.md`, "Micro-benches"):
//! `cargo test --release -p bicraft-scan micro -- --ignored --nocapture`.

#![allow(clippy::indexing_slicing, clippy::needless_range_loop)]
use std::time::Instant;

use super::kernel_tests::{Layout, affine, pack_as, sum_by_id_multi};
use super::*;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// `n` rows: (fk code 0..=1000, value code 0..=50, high-cardinality code 0..n/10).
fn data(n: usize) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut fk = Vec::with_capacity(n);
    let mut val = Vec::with_capacity(n);
    let mut hi = Vec::with_capacity(n);
    for i in 0..n as u64 {
        let r = splitmix(i);
        fk.push((r % 1001) as u32);
        val.push(((r >> 20) % 51) as u32);
        hi.push(((r >> 40) % (n as u64 / 10).max(1)) as u32);
    }
    (fk, val, hi)
}

/// `codes` kept as VertiPaq-like segments of `seg` rows: data id = code + 3 (blank: 2), every
/// other segment bit-packed, the others hybrid RLE (runs of 4 equal codes and longer, the rest
/// bit-packed in the sub-segment).
pub(super) fn pack(codes: &[u32], seg: usize) -> Packed {
    let id = |c: u32| if c == 0 { 2 } else { c + 3 };
    let width = |max: u32| {
        let bits = 32 - max.leading_zeros();
        [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32]
            .into_iter()
            .find(|w| u32::from(*w) >= bits.max(1))
            .unwrap_or(32)
    };
    let bits = |vals: &[u32], base: u32| {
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
        let data = if k % 2 == 0 {
            SegData::Plain(bits(&ids, 2))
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
            SegData::Rle {
                runs,
                sub: bits(&sub, 2),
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

#[test]
fn packed_columns_read_as_their_codes() {
    // runs and noise
    let codes: Vec<u32> = (0..10_000u32)
        .map(|i| {
            if (i / 50) % 3 == 0 {
                (i / 50) % 7
            } else {
                splitmix(u64::from(i)) as u32 % 40
            }
        })
        .collect();
    for seg in [1, 7, 100, 4096, 20_000] {
        let p = pack(&codes, seg);
        assert_eq!(p.rows(), codes.len());
        for (r, c) in codes.iter().enumerate() {
            assert_eq!(p.get(r), *c, "seg {seg} row {r}");
        }
        for start in [0usize, 1, 49, 2047, 5000, 9990] {
            let mut buf = Vec::new();
            let len = 3000.min(codes.len() - start);
            assert_eq!(
                Col::Packed(&p).block(start, len, &mut buf),
                &codes[start..start + len]
            );
        }
        let mut want = vec![0u64; 41];
        for c in &codes {
            want[*c as usize] += 1;
        }
        assert_eq!(p.counts(41), want);
    }
}

#[test]
fn grouped_scans_match_naive_loops() {
    for n in [0usize, 1, 5_000, 300_000] {
        for packed in [false, true] {
            grouped(n, packed);
        }
    }
}

fn grouped(n: usize, packed: bool) {
    {
        let (fk, val, hi) = data(n);
        let (pfk, pval, phi) = (pack(&fk, 70_000), pack(&val, 65_536), pack(&hi, 100_003));
        let (cfk, cval, chi) = if packed {
            (Col::Packed(&pfk), Col::Packed(&pval), Col::Packed(&phi))
        } else {
            (Col::Plain(&fk), Col::Plain(&val), Col::Plain(&hi))
        };
        // lut: fk code → one of 10 categories (0: blank)
        let lut: Vec<u32> = (0..1001u32)
            .map(|c| if c == 0 { 0 } else { 1 + c % 10 })
            .collect();
        let allowed: Vec<bool> = (0..51).map(|c| c % 3 != 0).collect();
        let mask: Vec<bool> = (0..n).map(|i| i % 7 != 0).collect();
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: cval,
                allowed: &allowed,
            }],
            masks: vec![&mask],
            none: false,
            ..Selection::default()
        };
        let key = Key::new(vec![KeyPart {
            codes: cfk,
            lut: Some(&lut),
            card: 11,
        }])
        .unwrap();
        let per_code: Vec<Option<i64>> = (0..51).map(|c| (c > 0).then_some(c * 3)).collect();
        for threads in [1, 4] {
            let counts = scan(&sel, &key, Some(cval), threads, || Counts::new(11)).unwrap();
            let sums = scan(&sel, &key, Some(cval), threads, || IntSums::new(11, &per_code)).unwrap();
            let distinct = scan(&sel, &key, Some(cval), threads, || {
                Distinct::new(11, 51, 1 << 20).unwrap()
            })
            .unwrap();
            let mut c = vec![0u64; 11];
            let mut s = vec![0i128; 11];
            let mut d = vec![std::collections::HashSet::new(); 11];
            for i in 0..n {
                if !allowed[val[i] as usize] || !mask[i] {
                    continue;
                }
                let g = lut[fk[i] as usize] as usize;
                c[g] += 1;
                if let Some(x) = per_code[val[i] as usize] {
                    s[g] += i128::from(x);
                }
                d[g].insert(val[i]);
            }
            assert_eq!(counts.0, c, "n {n} threads {threads}");
            assert_eq!(sums.sums, s);
            for g in 0..11 {
                assert_eq!(distinct.count(g).0, d[g].len() as u64);
            }
            let m = super::mask(&sel, threads);
            let naive: Vec<bool> = (0..n).map(|i| allowed[val[i] as usize] && mask[i]).collect();
            assert_eq!(m, naive);
        }
        // two parts, high cardinality
        let key2 = Key::new(vec![
            KeyPart {
                codes: cval,
                lut: None,
                card: 51,
            },
            KeyPart {
                codes: chi,
                lut: None,
                card: (n / 10).max(1),
            },
        ])
        .unwrap();
        let groups = key2.groups();
        let got = scan(&Selection::all(n), &key2, None, 4, || Counts::new(groups)).unwrap();
        let mut want = vec![0u64; groups];
        for i in 0..n {
            want[key2.id(&[val[i], hi[i]]).unwrap()] += 1;
        }
        assert_eq!(got.0, want);
        // the radix-partitioned path (1.5 M groups at 300 k rows) gives the same state
        let per_code2: Vec<Option<i64>> = (0..51).map(|c| Some(c * 7 - 20)).collect();
        let a = scan_groups(&Selection::all(n), &key2, Some(cval), 24, |len| {
            IntSums::new(len, &per_code2)
        })
        .unwrap();
        let b = scan(&Selection::all(n), &key2, Some(cval), 1, || {
            IntSums::new(groups, &per_code2)
        })
        .unwrap();
        assert_eq!(a.sums, b.sums);
        assert_eq!(a.counts, b.counts);
        let a = scan_groups(&Selection::all(n), &key2, None, 4, FirstRow::new).unwrap();
        let b = scan(&Selection::all(n), &key2, None, 1, || FirstRow::new(groups)).unwrap();
        assert_eq!(a.0, b.0);
        // routed by windows of rows (lot 4): the same states, whatever the window
        for max_routed in [1usize, 300_000, 3_000_000, usize::MAX] {
            let a = crate::scan_groups_within(&Selection::all(n), &key2, Some(cval), 24, max_routed, |len| {
                IntSums::new(len, &per_code2)
            })
            .unwrap();
            let b = scan(&Selection::all(n), &key2, Some(cval), 1, || {
                IntSums::new(groups, &per_code2)
            })
            .unwrap();
            assert_eq!((a.sums, a.counts), (b.sums, b.counts), "max_routed {max_routed}");
            let a = crate::scan_groups_within(&Selection::all(n), &key2, None, 4, max_routed, FirstRow::new)
                .unwrap();
            let b = scan(&Selection::all(n), &key2, None, 1, || FirstRow::new(groups)).unwrap();
            assert_eq!(a.0, b.0, "max_routed {max_routed}");
            let a = crate::scan_groups_within(&Selection::all(n), &key2, None, 8, max_routed, Counts::new)
                .unwrap();
            assert_eq!(a.0, want, "max_routed {max_routed}");
            assert!(crate::scan_groups_bytes(n, groups, 24, max_routed) >= groups * 24);
        }
        // a list of rows, close together then scattered
        let list: Vec<u32> = (0..n as u32)
            .filter(|r| r % 3 != 0)
            .chain((0..n as u32).rev().step_by(97))
            .collect();
        let a = scan_list(&list, &key2, Some(cval), 4, || IntSums::new(groups, &per_code2)).unwrap();
        let mut want = vec![0i128; groups];
        for r in &list {
            let r = *r as usize;
            want[key2.id(&[val[r], hi[r]]).unwrap()] += i128::from(per_code2[val[r] as usize].unwrap());
        }
        assert_eq!(a.sums, want);
    }
}

/// Groupings by ranges (`docs/dev/memory-and-files.md`, "Groupings by ranges"): the groups of a key scanned a range
/// at a time
/// give each group the state of the whole scan, for every range size (one range, many, ranges
/// of one group, empty ranges past the end), filtered or not, on 1 and 4 threads, radix or not,
/// with the workers' states held to a few bytes; double sums are the same bits.
#[test]
fn grouped_scans_by_ranges_give_each_group_its_whole_state() {
    for n in [0usize, 1, 5_000, 300_000] {
        for packed in [false, true] {
            let (_, val, hi) = data(n);
            let (pval, phi) = (pack(&val, 65_536), pack(&hi, 100_003));
            let (cval, chi) = if packed {
                (Col::Packed(&pval), Col::Packed(&phi))
            } else {
                (Col::Plain(&val), Col::Plain(&hi))
            };
            let allowed: Vec<bool> = (0..51).map(|c| c % 3 != 0).collect();
            let mask: Vec<bool> = (0..n).map(|i| i % 7 != 0).collect();
            let filtered = Selection {
                rows: n,
                preds: vec![Pred {
                    codes: cval,
                    allowed: &allowed,
                }],
                masks: vec![&mask],
                none: false,
                ..Selection::default()
            };
            let key = Key::new(vec![
                KeyPart {
                    codes: cval,
                    lut: None,
                    card: 51,
                },
                KeyPart {
                    codes: chi,
                    lut: None,
                    card: (n / 10).max(1),
                },
            ])
            .unwrap();
            let groups = key.groups();
            let ints: Vec<Option<i64>> = (0..51).map(|c| (c % 5 != 0).then_some(c * 7 - 20)).collect();
            let floats: Vec<Option<f64>> = (0..51)
                .map(|c| (c % 5 != 0).then_some(f64::from(c) * 0.1 + 1e9 * f64::from(c % 3)))
                .collect();
            for sel in [&Selection::all(n), &filtered] {
                for threads in [1usize, 4] {
                    set_threads(Some(threads));
                    let whole =
                        scan_groups(sel, &key, Some(cval), 24, |len| IntSums::new(len, &ints)).unwrap();
                    let first = scan_groups(sel, &key, None, 4, FirstRow::new).unwrap();
                    let counts = scan_groups(sel, &key, None, 8, Counts::new).unwrap();
                    let fl = scan_ordered(sel, &key, Some(cval), threads, || FloatSums::new(groups, &floats))
                        .unwrap();
                    for len in [1usize, 7, 1000, 65_536, groups.div_ceil(3), groups, groups + 5] {
                        if groups.div_ceil(len) > 64 {
                            continue;
                        }
                        let (mut sums, mut cnt, mut rows, mut c2) =
                            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                        let (mut fs, mut fc) = (Vec::new(), Vec::new());
                        let mut lo = 0usize;
                        // one range past the end: empty
                        while lo <= groups {
                            let max_states = if len % 2 == 0 { 1 } else { usize::MAX };
                            let r = scan_groups_range(
                                sel,
                                &key,
                                Some(cval),
                                24,
                                1 << 20,
                                lo,
                                len,
                                max_states,
                                |l| IntSums::new(l, &ints),
                            )
                            .unwrap();
                            let want_len = len.min(groups.saturating_sub(lo));
                            assert_eq!(r.sums.len(), want_len);
                            sums.extend(r.sums);
                            cnt.extend(r.counts);
                            let f = scan_groups_range(
                                sel,
                                &key,
                                None,
                                4,
                                usize::MAX,
                                lo,
                                len,
                                max_states,
                                FirstRow::new,
                            )
                            .unwrap();
                            rows.extend(f.0);
                            let c =
                                scan_groups_range(sel, &key, None, 8, 1, lo, len, max_states, Counts::new)
                                    .unwrap();
                            c2.extend(c.0);
                            let o = scan_ordered_range(sel, &key, Some(cval), threads, lo, len, || {
                                FloatSums::new(want_len, &floats)
                            })
                            .unwrap();
                            fs.extend((0..want_len).map(|g| o.total(g).to_bits()));
                            fc.extend(o.counts);
                            lo += len;
                        }
                        let what = format!("n {n} packed {packed} threads {threads} len {len}");
                        assert_eq!((&sums, &cnt), (&whole.sums, &whole.counts), "{what}");
                        assert_eq!(rows, first.0, "{what}");
                        assert_eq!(c2, counts.0, "{what}");
                        let want: Vec<u64> = (0..groups).map(|g| fl.total(g).to_bits()).collect();
                        assert_eq!(fs, want, "{what}");
                        assert_eq!(fc, fl.counts, "{what}");
                    }
                    // a range starting past the end keeps nothing
                    let r = scan_groups_range(sel, &key, None, 8, 1, groups + 3, 10, 1, Counts::new).unwrap();
                    assert!(r.0.is_empty());
                    assert!(scan_groups_range_bytes(n, 10, 24, 1, 1) <= (1 << 20) + 10 * 24 * 2);
                    set_threads(None);
                }
            }
        }
    }
}

#[test]
fn float_sums_are_compensated() {
    let per_code = vec![None, Some(1e16), Some(1.0), Some(-1e16)];
    let codes: Vec<u32> = vec![1, 2, 2, 2, 3, 0];
    let r = scan(
        &Selection::all(codes.len()),
        &Key::single(),
        Some(Col::Plain(&codes)),
        1,
        || FloatSums::new(1, &per_code),
    )
    .unwrap();
    assert_eq!(r.total(0), 3.0);
    assert_eq!(r.counts, vec![5]);
}

#[test]
fn keys_refuse_too_many_groups() {
    let c = [0u32];
    let p = KeyPart {
        codes: Col::Plain(&c),
        lut: None,
        card: 1 << 20,
    };
    assert!(Key::new(vec![p, p]).is_none());
    assert_eq!(Key::new(vec![p]).unwrap().id(&[(1 << 20) + 1]), None);
}

/// Throughput per kernel and thread count at 1 M rows (`BICRAFT_MICRO_ROWS` to change it).
#[test]
#[ignore]
fn micro() {
    let n: usize = bicraft_env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let (fk, val, hi) = data(n);
    let lut: Vec<u32> = (0..1001u32).map(|c| c % 10).collect();
    let allowed: Vec<bool> = (0..51).map(|c| c % 3 != 0).collect();
    let per_code: Vec<Option<i64>> = (0..51).map(|c| Some(c * 3)).collect();
    let max = configured_threads();
    let mut threads: Vec<usize> = bicraft_env::var("BICRAFT_MICRO_THREADS")
        .ok()
        .map(|v| v.split(',').filter_map(|t| t.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 2, 4, 8, max]);
    threads.retain(|t| *t <= max);
    threads.dedup();
    let time = |f: &mut dyn FnMut()| {
        f();
        let t = Instant::now();
        let reps = 5;
        for _ in 0..reps {
            f();
        }
        t.elapsed().as_secs_f64() / reps as f64
    };
    println!("rows {n}");
    let (pfk, pval) = (pack(&fk, 1 << 20), pack(&val, 1 << 20));
    for t in threads {
        let filtered_p = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&pval),
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let by_cat_p = Key::new(vec![KeyPart {
            codes: Col::Packed(&pfk),
            lut: Some(&lut),
            card: 10,
        }])
        .unwrap();
        let cap = |sink_bytes: usize| t.min(threads_for(n, sink_bytes));
        let filtered = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Plain(&val),
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let by_cat = Key::new(vec![KeyPart {
            codes: Col::Plain(&fk),
            lut: Some(&lut),
            card: 10,
        }])
        .unwrap();
        let by_hi = Key::new(vec![KeyPart {
            codes: Col::Plain(&hi),
            lut: None,
            card: n / 10,
        }])
        .unwrap();
        let all = Selection::all(n);
        let cases: Vec<(&str, f64)> = vec![
            (
                "sum, no filter",
                time(&mut || {
                    scan(&all, &Key::single(), Some(Col::Plain(&val)), cap(24), || {
                        IntSums::new(1, &per_code)
                    });
                }),
            ),
            (
                "sum, filtered, by category (lut)",
                time(&mut || {
                    scan(&filtered, &by_cat, Some(Col::Plain(&val)), cap(240), || {
                        IntSums::new(10, &per_code)
                    });
                }),
            ),
            (
                "sum by customer (n/10 groups)",
                time(&mut || {
                    scan(&all, &by_hi, Some(Col::Plain(&val)), cap(n / 10 * 24), || {
                        IntSums::new(n / 10, &per_code)
                    });
                }),
            ),
            (
                "sum by customer, scan_groups",
                time(&mut || {
                    scan_groups(&all, &by_hi, Some(Col::Plain(&val)), 24, |len| {
                        IntSums::new(len, &per_code)
                    });
                }),
            ),
            (
                "distinct customers by category",
                time(&mut || {
                    scan(&all, &by_cat, Some(Col::Plain(&hi)), cap(n / 8), || {
                        Distinct::new(10, n / 10, 1 << 30).unwrap_or(Distinct::empty(1))
                    });
                }),
            ),
            (
                "packed: sum, no filter",
                time(&mut || {
                    scan(&all, &Key::single(), Some(Col::Packed(&pval)), cap(24), || {
                        IntSums::new(1, &per_code)
                    });
                }),
            ),
            (
                "packed: sum, filtered, by category",
                time(&mut || {
                    scan(&filtered_p, &by_cat_p, Some(Col::Packed(&pval)), cap(240), || {
                        IntSums::new(10, &per_code)
                    });
                }),
            ),
            (
                "packed: sum by id by category",
                time(&mut || {
                    sum_by_id_multi(&all, &by_cat_p, &[(&pval, affine())], t.min(threads_for(n, 240)));
                }),
            ),
            (
                "packed: sum by id, no group",
                time(&mut || {
                    sum_by_id_multi(
                        &all,
                        &Key::single(),
                        &[(&pval, affine())],
                        t.min(threads_for(n, 24)),
                    );
                }),
            ),
            (
                "packed: counts per code",
                time(&mut || {
                    pval.counts_parallel(51, t);
                }),
            ),
            (
                "mask, filtered",
                time(&mut || {
                    super::mask(&filtered, cap(0));
                }),
            ),
        ];
        for (name, s) in cases {
            println!(
                "threads {t:>2}  {name:<34} {:>8.2} ms  {:>7.0} M rows/s",
                s * 1e3,
                n as f64 / s / 1e6
            );
        }
    }
}

#[test]
fn segment_statistics_skip_exactly() {
    // sorted codes: most segments hold no allowed code and are skipped whole
    let n = 400_000usize;
    let codes: Vec<u32> = (0..n).map(|i| 1 + (i / 1000) as u32).collect();
    let card = 1 + n / 1000;
    let p = pack(&codes, 4096);
    let mut allowed = vec![false; card + 1];
    for c in [5usize, 6, 250, 399] {
        allowed[c] = true;
    }
    for col in [Col::Plain(&codes), Col::Packed(&p)] {
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: col,
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let got = scan(&sel, &Key::single(), Some(col), 4, || Counts::new(1)).unwrap();
        assert_eq!(got.0, vec![4000]);
        let rows = super::rows(&sel, 4);
        let want: Vec<u32> = (0..n as u32)
            .filter(|r| allowed[codes[*r as usize] as usize])
            .collect();
        assert_eq!(rows, want);
    }
}

/// Segments whose id range spans more than 65,536 ids, and zones of 64 Ki rows inside a segment
/// of 1 Mi rows (plain and RLE): what the statistics and zone maps skip holds no selected row,
/// the zones' bounds are exact, and the rows and counts are those of a naive filter.
#[test]
fn zone_maps_skip_exactly_whatever_the_id_range() {
    let n = 3 * (1 << 20) + 12_345;
    let seg = 1 << 20;
    // ids rise along the rows (a fact loaded by key), with some noise inside each zone
    let codes: Vec<u32> = (0..n)
        .map(|i| 1 + (i / 4) as u32 + if i % 97 == 0 { 3 } else { 0 })
        .collect();
    let card = codes.iter().copied().max().unwrap() as usize + 1;
    let ranges = [
        (10usize, 20usize),
        (300_000, 300_010),
        (700_000, 701_000),
        (card - 5, card),
    ];
    for rle in [false, true] {
        let p = if rle {
            crate::kernel_tests::pack_rle(&codes, seg)
        } else {
            pack(&codes, seg)
        };
        // the zone maps bound the ids of their rows exactly
        for si in 0..p.segments().len() {
            let (_, first, rows) = p.segment_at(si * seg).unwrap();
            for (z, (lo, hi)) in p.zones(si).iter().enumerate() {
                let a = first + z * crate::packed::ZONE_ROWS;
                let b = (a + crate::packed::ZONE_ROWS).min(first + rows);
                let ids: Vec<u32> = (a..b).map(|r| p.get_id(r)).collect();
                assert_eq!(
                    (*lo, *hi),
                    (*ids.iter().min().unwrap(), *ids.iter().max().unwrap())
                );
            }
        }
        for (lo, hi) in ranges {
            let allowed: Vec<bool> = (0..=card).map(|c| (lo..hi).contains(&c)).collect();
            let sel = Selection {
                rows: n,
                preds: vec![Pred {
                    codes: Col::Packed(&p),
                    allowed: &allowed,
                }],
                masks: Vec::new(),
                none: false,
                ..Selection::default()
            };
            let want: Vec<u32> = (0..n as u32)
                .filter(|r| allowed[codes[*r as usize] as usize])
                .collect();
            assert_eq!(super::rows(&sel, 4), want, "rle {rle} {lo}..{hi}");
            let got = scan(&sel, &Key::single(), None, 4, || Counts::new(1)).unwrap();
            assert_eq!(got.0, vec![want.len() as u64]);
        }
    }
}

/// Predicates in any order (the plan puts the most selective first and stops reading a block
/// once no row is left): the rows of a naive conjunction, with runs, a mask and plain columns.
#[test]
pub(super) fn predicates_in_any_order_select_the_same_rows() {
    let n = 300_000usize;
    // a column in long runs, one that varies on every row, one in memory
    let runs: Vec<u32> = (0..n).map(|i| 1 + ((i / 5000) % 7) as u32).collect();
    let noise: Vec<u32> = (0..n).map(|i| 1 + (splitmix(i as u64) % 50) as u32).collect();
    let plain: Vec<u32> = (0..n).map(|i| 1 + (splitmix(i as u64 ^ 9) % 4) as u32).collect();
    let mask: Vec<bool> = (0..n).map(|i| i % 11 != 0).collect();
    let (pr, pn) = (
        crate::kernel_tests::pack_rle(&runs, 1 << 16),
        pack(&noise, 1 << 16),
    );
    let a_runs: Vec<bool> = (0..9).map(|c| c == 3).collect();
    let a_noise: Vec<bool> = (0..52).map(|c| c % 5 != 0).collect();
    let a_plain: Vec<bool> = (0..6).map(|c| c != 2).collect();
    let preds = [
        Pred {
            codes: Col::Packed(&pr),
            allowed: &a_runs,
        },
        Pred {
            codes: Col::Packed(&pn),
            allowed: &a_noise,
        },
        Pred {
            codes: Col::Plain(&plain),
            allowed: &a_plain,
        },
    ];
    let want: Vec<u32> = (0..n as u32)
        .filter(|r| {
            let r = *r as usize;
            a_runs[runs[r] as usize] && a_noise[noise[r] as usize] && a_plain[plain[r] as usize] && mask[r]
        })
        .collect();
    for order in [[0, 1, 2], [1, 2, 0], [2, 1, 0], [1, 0, 2]] {
        let sel = Selection {
            rows: n,
            preds: order.iter().map(|i| preds[*i]).collect(),
            masks: vec![&mask[..]],
            none: false,
            ..Selection::default()
        };
        assert_eq!(super::rows(&sel, 4), want, "{order:?}");
        let got = scan(&sel, &Key::single(), None, 4, || Counts::new(1)).unwrap();
        assert_eq!(got.0, vec![want.len() as u64], "{order:?}");
    }
}

/// Ids unpacked by blocks are those read one by one: every width, from inside a word, up to inside
/// another, past the words of a cut segment, and with a base that would pass 2^32.
#[test]
fn blocks_of_ids_read_as_their_ids_at_every_width() {
    for bits in [128usize, 256, 512] {
        crate::wide::tests::BITS.set(Some(bits));
        blocks_of_ids_read_as_their_ids();
    }
    crate::wide::tests::BITS.set(None);
}

fn blocks_of_ids_read_as_their_ids() {
    let words: Vec<u64> = (1..=40u64)
        .map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(17))
        .collect();
    for width in 0..=33u8 {
        for base in [0u32, 3, 1 << 31, u32::MAX - 5] {
            let ids = Ids::Bits {
                width,
                base,
                words: words.clone(),
            };
            let per = 64 / usize::from(width.max(1));
            for (from, len) in [
                (0, 300),
                (1, per),
                (per - 1, 2),
                (per, 5 * per + 1),
                (38 * per + 1, 4 * per),
            ] {
                let mut got = vec![7u32; len];
                ids.fill(from, &mut got);
                // (past the words: the base; no id at all at a width no file has)
                let one = |i: usize| ids.get(from + i);
                assert_eq!(
                    got,
                    (0..len).map(one).collect::<Vec<u32>>(),
                    "{width} bits, {base}, {from}"
                );
                let rows: Vec<u32> = (0..len as u32)
                    .filter(|r| r % 3 != 1 || *r == len as u32 - 1)
                    .collect();
                let mut some = Vec::new();
                ids.gather(from, &rows, &mut some);
                let want: Vec<u32> = rows.iter().map(|r| one(*r as usize)).collect();
                assert_eq!(some, want, "{width} bits, {base}, {from}");
            }
        }
    }
}

/// The rows of a range of ids found in the packed words, at each width and each place a block begins in a
/// word, on each kind of vector: those a plain test finds, or none said when they are not few.
#[test]
fn a_range_of_ids_is_found_in_the_packed_words() {
    let mut found = 0usize;
    for width in [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32] {
        let per = 64 / usize::from(width);
        let words: Vec<u64> = (0..400u64).map(kernel_tests::splitmix).collect();
        let most = (u64::MAX >> (64 - width)) as u32;
        let rows = 390 * per;
        for base in [0u32, 5, 1 << 30] {
            let ids = Ids::Bits {
                width,
                base,
                words: words.clone(),
            };
            let seg = Segment {
                rows,
                data: SegData::Plain(ids),
                min_id: 0,
                max_id: u32::MAX,
            };
            let col = Packed::new(vec![seg], vec![0]);
            let top = base.saturating_add(most);
            for (lo, hi) in [
                (base, base),
                (top, top),
                (top, u32::MAX),
                (0, base),
                (base + most / 2, base + most / 2 + most / 40),
                (base + most / 3, base + most / 3 * 2),
                (0, base.saturating_sub(1)),
            ] {
                for (from, len) in [(0, 300), (per - 1, 2), (3 * per + 1, 130), (rows - 90, 90)] {
                    let kept = |r: &u32| (lo..=hi).contains(&col.get_id(from + *r as usize));
                    let want: Vec<u32> = (0..len as u32).filter(kept).collect();
                    for bits in [128usize, 256, 512] {
                        crate::wide::tests::BITS.set(Some(bits));
                        let mut got = Vec::new();
                        if col.few_within(from, len, (lo, hi), &mut got).is_some() {
                            assert_eq!(got, want, "{width} bits, {base}, {lo}..={hi}, {from}, {bits}");
                            found += got.len();
                        }
                        crate::wide::tests::BITS.set(None);
                    }
                }
            }
        }
    }
    assert!(found > 1_000, "{found}");
}

/// The rows one code or a few keep of a small table, in every encoding: a plain test's.
#[test]
fn a_few_ids_of_a_small_table_keep_their_rows() {
    for case in 0..4_000u64 {
        let r = |k: u64| kernel_tests::splitmix(case.wrapping_mul(31).wrapping_add(k));
        let n = 1 + (r(1) % 300) as usize;
        let card = 1 + r(2) % 400;
        let in_order = r(3).is_multiple_of(2);
        let codes: Vec<u32> = (0..n as u64)
            .map(|i| match in_order {
                true => (1 + i % card) as u32,
                false => (kernel_tests::splitmix(i ^ r(4)) % (card + 1)) as u32,
            })
            .collect();
        let layout = [Layout::Plain, Layout::Rle, Layout::Mixed][(r(5) % 3) as usize];
        let col = pack_as(&codes, [64usize, 1 << 16][(r(6) % 2) as usize], layout);
        let (lo, wide) = ((r(7) % (card + 1)) as u32, (r(8) % 3) as u32);
        let allowed: Vec<bool> = (0..=card as u32).map(|c| c >= lo && c <= lo + wide).collect();
        let sel = Selection {
            spans: Vec::new(),
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&col),
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            found: None,
            kept: None,
        };
        let want: Vec<bool> = codes.iter().map(|c| allowed[*c as usize]).collect();
        assert_eq!(
            mask(&sel, 1),
            want,
            "case {case}: {n} rows of {card}, {lo} and {wide} more, {layout:?}"
        );
    }
}

/// A few codes of a large column, near one another or not, keep their rows whatever the ids say of the codes: in
/// their order, in another, far apart, or two of them one code.
#[test]
fn a_few_codes_of_many_keep_their_rows() {
    let mut kept = 0usize;
    for case in 0..600u64 {
        let r = |k: u64| kernel_tests::splitmix(case.wrapping_mul(37).wrapping_add(k));
        let n = 1 + (r(1) % 9_000) as usize;
        let card = 30 + r(2) % 3_000;
        let held: Vec<u32> = (0..n as u64)
            .map(|i| (kernel_tests::splitmix(i ^ r(3)) % (card + 1)) as u32)
            .collect();
        let layout = [Layout::Plain, Layout::Rle, Layout::Mixed][(r(4) % 3) as usize];
        let packed = pack_as(&held, [2_048usize, 5_000][(r(5) % 2) as usize], layout);
        // the code of each value the ids hold
        let shape = r(6) % 5;
        let of = |c: u32| match shape {
            _ if c == 0 => 0,
            0 => c,
            1 => card as u32 + 1 - c,
            // (rising, with ids between that hold none)
            4 if c % 3 != 1 => 0,
            4 => c,
            _ => 1 + (c - 1) / 2 * 2,
        };
        let col = match shape {
            3 => {
                let ids: Vec<u32> = (0..=card as u32)
                    .map(|c| if c == 0 { 2 } else { c + 3 })
                    .collect();
                Packed::with_ids(
                    packed.segments().to_vec(),
                    IdTable::new(&ids, |k, _| of(k as u32)),
                )
            }
            _ => {
                let lut = (0..card as u32 + 4).map(|id| of(id.saturating_sub(3)));
                Packed::new(packed.segments().to_vec(), lut.collect())
            }
        };
        let mut allowed = vec![false; card as usize + 1];
        for k in 0..r(7) % 20 {
            let near = [card, 9][(r(8) % 2) as usize];
            allowed[((r(9) + kernel_tests::splitmix(r(10) ^ k) % near) % (card + 1)) as usize] = true;
        }
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&col),
                allowed: &allowed,
            }],
            ..Selection::default()
        };
        let want: Vec<u32> = (0..n as u32)
            .filter(|i| allowed[of(held[*i as usize]) as usize])
            .collect();
        kept += want.len();
        for threads in [1, 4] {
            assert_eq!(
                rows(&sel, threads),
                want,
                "case {case}: {n} rows of {card}, {shape}, {layout:?}"
            );
        }
    }
    assert!(kept > 10_000, "{kept}");
}

/// Rows are counted by the place of their id, then by its code: id 0 is a place like the others, two ids
/// may hold one code, and the ids the table does not know are blanks.
#[test]
fn rows_are_counted_under_the_codes_of_their_ids() {
    // ids 0 to 7, 4 bits each
    let ids: Vec<u32> = (0..5_003u64)
        .map(|r| (kernel_tests::splitmix(r) % 8) as u32)
        .collect();
    let words = ids
        .chunks(16)
        .map(|w| w.iter().rev().fold(0u64, |word, id| word << 4 | u64::from(*id)))
        .collect();
    let lut = vec![3u32, 1, 0, 2, 2];
    let mut want = vec![0u64; 4];
    for id in &ids {
        want[lut.get(*id as usize).copied().unwrap_or(0) as usize] += 1;
    }
    let seg = Segment {
        rows: ids.len(),
        data: SegData::Plain(Ids::Bits {
            width: 4,
            base: 0,
            words,
        }),
        min_id: 0,
        max_id: 7,
    };
    assert_eq!(Packed::new(vec![seg], lut).counts(4), want);
}

/// A segment made of ids is read as them, in the smallest form: ids that follow one another take nothing, long
/// runs take what the runs do.
#[test]
fn a_segment_of_ids_is_read_as_them() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n) as u32
    };
    let mut forms = [0; 3];
    for case in 0..300usize {
        let rows = [0, 1, 2, 63, 64, 5_000][case % 6];
        let (first, spread) = (
            // (the first ids too, which the statistics count apart)
            next([1 << 20, 3][case / 4 % 2]),
            1 + u64::from(next([2, 200, 70_000, 1 << 31][case % 4])),
        );
        let run = [1, 1, 200][case % 3];
        let mut ids: Vec<u32> = Vec::new();
        while ids.len() < rows {
            let id = match case % 5 {
                0 => first + ids.len() as u32,
                _ => first.saturating_add(next(spread)),
            };
            ids.extend((0..run).map(|_| id));
        }
        ids.truncate(rows);
        let segment = Segment::of_ids(&ids);
        match &segment.data {
            SegData::Plain(Ids::Seq { .. }) => forms[0] += 1,
            SegData::Rle { runs, .. } => {
                forms[1] += 1;
                assert_eq!(runs.len(), ids.chunk_by(|a, b| a == b).count());
            }
            SegData::Plain(Ids::Bits { .. }) => forms[2] += 1,
        }
        assert_eq!(segment.rows, rows);
        if rows > 0 {
            let ends = (*ids.iter().min().unwrap(), *ids.iter().max().unwrap());
            assert_eq!((segment.min_id, segment.max_id), ends);
        }
        // the sum, the rows of each of the first three ids and the largest, added up one by one
        let rows_of = |id| ids.iter().filter(|i| **i == id).count() as u64;
        let want = SegStats {
            sum: ids.iter().map(|id| u64::from(*id)).sum(),
            low: [0, 1, 2].map(rows_of),
            max: ids.iter().max().copied().unwrap_or(0),
        };
        assert_eq!(Packed::segment_stats(&segment), want, "case {case}");
        let mut read = vec![0u32; rows];
        segment.data.fill(0, &mut read);
        assert_eq!(read, ids, "case {case}");
        if rows > 3 {
            let mut some = vec![0u32; rows - 3];
            segment.data.fill(2, &mut some);
            assert_eq!(some, ids[2..rows - 1], "case {case}");
        }
    }
    assert!(forms.iter().all(|n| *n > 10), "{forms:?}");
    // short runs are kept as fields, though the runs would take less: a scan reads these sooner
    let sparse: Vec<u32> = (0..5_000u32)
        .map(|i| if i % 20 == 0 { 100 + i * 200 } else { 2 })
        .collect();
    assert!(matches!(Segment::of_ids(&sparse).data, SegData::Plain(_)));
}

/// Encoding edges: block (2,048) and segment boundaries, RLE runs across blocks, segments of
/// different encodings in one column, an empty segment, consecutive ids, an all-blank column.
#[test]
fn packed_encoding_edges_read_as_their_codes() {
    // ids: 2 blank, codes = id - 2 for ids >= 3 (lut), plus ids that map to the blank code
    let bits = |ids: &[u32], base: u32, w: u8| {
        let per = 64 / usize::from(w);
        let words = ids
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
    let mut want: Vec<u32> = Vec::new();
    // 1. bit-packed, 2,047 rows (a block boundary inside the next segment)
    let a: Vec<u32> = (0..2047u32).map(|i| 3 + i % 37).collect();
    segs.push(Segment {
        rows: a.len(),
        data: SegData::Plain(bits(&a, 2, 6)),
        min_id: 3,
        max_id: 39,
    });
    want.extend(a.iter().map(|i| i - 2));
    // 2. empty segment
    segs.push(Segment {
        rows: 0,
        data: SegData::Plain(bits(&[], 2, 1)),
        min_id: 3,
        max_id: 3,
    });
    // 3. hybrid RLE: a run of 5,000 across two block boundaries, packed runs, a blank run
    let sub_ids: Vec<u32> = (0..300u32).map(|i| 3 + i % 11).collect();
    let runs = vec![
        Run {
            start: 0,
            len: 5000,
            id: 7,
            packed: false,
        },
        Run {
            start: 5000,
            len: 300,
            id: 0,
            packed: true,
        },
        Run {
            start: 5300,
            len: 2100,
            id: 2,
            packed: false,
        },
        Run {
            start: 7400,
            len: 10,
            id: 41,
            packed: false,
        },
    ];
    segs.push(Segment {
        rows: 7410,
        data: SegData::Rle {
            runs,
            sub: bits(&sub_ids, 2, 4),
        },
        min_id: 2,
        max_id: 41,
    });
    want.extend(std::iter::repeat_n(5, 5000));
    want.extend(sub_ids.iter().map(|i| i - 2));
    want.extend(std::iter::repeat_n(0, 2100));
    want.extend(std::iter::repeat_n(39, 10));
    // 4. consecutive ids (XM123)
    segs.push(Segment {
        rows: 30,
        data: SegData::Plain(Ids::Seq { first: 3 }),
        min_id: 3,
        max_id: 32,
    });
    want.extend((3..33u32).map(|i| i - 2));
    // 5. bit-packed at 32 bits with a large base
    let e: Vec<u32> = (0..2049u32).map(|i| 1_000 + i % 3).collect();
    segs.push(Segment {
        rows: e.len(),
        data: SegData::Plain(bits(&e, 1_000, 32)),
        min_id: 1_000,
        max_id: 1_002,
    });
    want.extend(e.iter().map(|i| i - 958));
    let mut lut = vec![0u32; 1_003];
    for id in 3..=41u32 {
        lut[id as usize] = id - 2;
    }
    for id in 1_000..=1_002u32 {
        lut[id as usize] = id - 958;
    }
    let p = Packed::new(segs, lut);
    assert_eq!(p.rows(), want.len());
    for (r, c) in want.iter().enumerate() {
        assert_eq!(p.get(r), *c, "row {r}");
    }
    for start in [0usize, 1, 2046, 2047, 2048, 4095, 7000, want.len() - 5] {
        let len = 4100.min(want.len() - start);
        let mut buf = Vec::new();
        assert_eq!(
            Col::Packed(&p).block(start, len, &mut buf),
            &want[start..start + len],
            "block at {start}"
        );
    }
    let card = 45;
    let mut counts = vec![0u64; card];
    for c in &want {
        counts[*c as usize] += 1;
    }
    assert_eq!(p.counts(card), counts);
    assert_eq!(p.counts_parallel(card, 4), counts);
    // a filtered, grouped scan over it equals the same scan over the plain codes
    let allowed: Vec<bool> = (0..card).map(|c| c % 2 == 1 || c == 0).collect();
    let per_code: Vec<Option<i64>> = (0..card as i64).map(|c| (c > 0).then_some(c * 10 - 7)).collect();
    for col in [Col::Plain(&want), Col::Packed(&p)] {
        let sel = Selection {
            rows: want.len(),
            preds: vec![Pred {
                codes: col,
                allowed: &allowed,
            }],
            masks: Vec::new(),
            none: false,
            ..Selection::default()
        };
        let key = Key::new(vec![KeyPart {
            codes: col,
            lut: None,
            card,
        }])
        .unwrap();
        let got = scan(&sel, &key, Some(col), 3, || IntSums::new(card, &per_code)).unwrap();
        let mut sums = vec![0i128; card];
        for c in &want {
            if allowed[*c as usize]
                && let Some(x) = per_code[*c as usize]
            {
                sums[*c as usize] += i128::from(x);
            }
        }
        assert_eq!(got.sums, sums);
    }
    // an all-blank column
    let blank = Packed::new(
        vec![Segment {
            rows: 5000,
            data: SegData::Rle {
                runs: vec![Run {
                    start: 0,
                    len: 5000,
                    id: 2,
                    packed: false,
                }],
                sub: Ids::Seq { first: 3 },
            },
            min_id: 2,
            max_id: 2,
        }],
        vec![0, 0, 0],
    );
    assert_eq!(blank.counts(1), vec![5000]);
    let mut buf = Vec::new();
    assert!(
        Col::Packed(&blank)
            .block(4000, 1000, &mut buf)
            .iter()
            .all(|c| *c == 0)
    );
}

/// A [`SumScan`] against a naive loop, on columns of long runs, short runs
/// and noise kept as alternately bit-packed and RLE segments: blocks inside one run (one id, one
/// group, all kept or all dropped), groups by runs, by rows and by two columns, value-encoded
/// and table values (small and wide, negative, blank ids), with and without filters.
#[test]
fn sums_by_id_match_a_naive_loop_on_runs() {
    let n = 50_000usize;
    let q: Vec<u32> = (0..n).map(|i| 1 + ((i / 700) % 10) as u32).collect();
    let st: Vec<u32> = (0..n).map(|i| 1 + ((i / 37) % 200) as u32).collect();
    let v: Vec<u32> = (0..n).map(|i| (splitmix(i as u64) % 51) as u32).collect();
    let w: Vec<u32> = (0..n).map(|i| ((i / 3000) % 7) as u32).collect();
    let (pq, pst, pv, pw) = (pack(&q, 8192), pack(&st, 8192), pack(&v, 8192), pack(&w, 8192));
    let mask: Vec<bool> = (0..n)
        .map(|i| !splitmix(i as u64 ^ 7).is_multiple_of(5))
        .collect();
    let allowed_q: Vec<bool> = (0..11).map(|c| c >= 6).collect();
    let q_lut: Vec<u32> = (0..11).map(|c| c % 4).collect();
    // id = code + 3, blank id 2
    let id_of = |c: u32| if c == 0 { 2 } else { c + 3 };
    let max_id = 60usize;
    let small: Vec<i64> = (0..max_id as i64).map(|i| i * 7 - 100).collect();
    let wide: Vec<i64> = (0..max_id as i64).map(|i| (i - 30) * (1 << 50)).collect();
    let valid: Vec<bool> = (0..max_id).map(|i| i % 9 != 4 && i != 2).collect();
    let cols: [(&Packed, &[u32]); 2] = [(&pv, &v), (&pw, &w)];
    for (sel_name, preds, masks) in [
        ("all", false, false),
        ("pred on runs", true, false),
        ("pred and mask", true, true),
    ] {
        let sel = Selection {
            rows: n,
            preds: if preds {
                vec![Pred {
                    codes: Col::Packed(&pq),
                    allowed: &allowed_q,
                }]
            } else {
                Vec::new()
            },
            masks: if masks { vec![&mask[..]] } else { Vec::new() },
            none: false,
            ..Selection::default()
        };
        let selected = |i: usize| (!preds || allowed_q[q[i] as usize]) && (!masks || mask[i]);
        // (name, key, group of row i)
        type Group<'k> = Box<dyn Fn(usize) -> usize + 'k>;
        let keys: Vec<(&str, Key<'_>, Group<'_>)> = vec![
            ("single", Key::single(), Box::new(|_| 0)),
            (
                "stores (runs)",
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pst),
                    lut: None,
                    card: 201,
                }])
                .unwrap(),
                Box::new(|i| st[i] as usize),
            ),
            (
                "quantity through a table (long runs)",
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pq),
                    lut: Some(&q_lut),
                    card: 4,
                }])
                .unwrap(),
                Box::new(|i| q_lut[q[i] as usize] as usize),
            ),
            (
                "values (rows)",
                Key::new(vec![KeyPart {
                    codes: Col::Packed(&pv),
                    lut: None,
                    card: 51,
                }])
                .unwrap(),
                Box::new(|i| v[i] as usize),
            ),
            (
                "quantity x stores",
                Key::new(vec![
                    KeyPart {
                        codes: Col::Packed(&pq),
                        lut: None,
                        card: 11,
                    },
                    KeyPart {
                        codes: Col::Packed(&pst),
                        lut: None,
                        card: 201,
                    },
                ])
                .unwrap(),
                Box::new(|i| q[i] as usize * 201 + st[i] as usize),
            ),
        ];
        for (key_name, key, group) in &keys {
            let groups = key.groups();
            for threads in [1, 4] {
                let spec: Vec<(&Packed, IdValues<'_>)> = vec![
                    (cols[0].0, affine()),
                    (cols[1].0, affine()),
                    (
                        cols[0].0,
                        IdValues::Table {
                            values: &small,
                            valid: &valid,
                        },
                    ),
                    (
                        cols[1].0,
                        IdValues::Table {
                            values: &wide,
                            valid: &valid,
                        },
                    ),
                ];
                let got = sum_by_id_multi(&sel, key, &spec, threads).unwrap();
                for (k, (_, vals)) in spec.iter().enumerate() {
                    let codes = if k % 2 == 0 { &v } else { &w };
                    let mut sums = vec![0i128; groups];
                    let mut counts = vec![0u64; groups];
                    for i in 0..n {
                        if !selected(i) {
                            continue;
                        }
                        let id = id_of(codes[i]);
                        let g = group(i);
                        match vals {
                            IdValues::Affine { first, .. } => {
                                if id >= *first {
                                    sums[g] += i128::from(id);
                                    counts[g] += 1;
                                }
                            }
                            // (the tests give this loop the values themselves)
                            IdValues::Kept(_) => {}
                            IdValues::Table { values, valid } => {
                                if valid[id as usize] {
                                    sums[g] += i128::from(values[id as usize]);
                                    counts[g] += 1;
                                }
                            }
                        }
                    }
                    assert_eq!(
                        got[k],
                        (sums, counts),
                        "{sel_name}, {key_name}, column {k}, {threads} threads"
                    );
                }
            }
        }
    }
}

/// The codes of each group as lists ([`distinct_lists`]), from the rows' groups and codes.
fn lists_of_rows(groups: usize, card: usize, rows: &[(u32, u32)]) -> SparseDistinct {
    let (g, v): (Vec<u32>, Vec<u32>) = rows.iter().copied().unzip();
    let part = KeyPart {
        codes: Col::Plain(&g),
        lut: None,
        card: groups,
    };
    let key = Key::new(vec![part]).unwrap();
    distinct_lists(&Selection::all(rows.len()), &key, Col::Plain(&v), card).unwrap()
}

/// Distinct codes as lists ([`SparseDistinct`]) count as the bitmaps ([`Distinct`]): per group,
/// unions, groups with nothing beside others, coarsened groups, codes past the column's.
#[test]
pub(super) fn sparse_distinct_counts_as_the_bitmaps() {
    let (groups, card) = (300usize, 5_000usize);
    let mut dense = Distinct::new(groups, card, usize::MAX).unwrap();
    let mut rows = Vec::new();
    for i in 0..3_000_000u64 {
        let r = splitmix(i);
        let g = (r % groups as u64) as usize;
        // skewed values, the blank code and a value past the codes (clamped as the bitmaps do)
        let v = match r >> 60 {
            0 => 0,
            1 => card as u32 + 7,
            _ => ((r >> 20) % (1 + (r >> 40) % card as u64)) as u32,
        };
        dense.add(g, v, 0);
        rows.push((g as u32, v));
    }
    let sparse = lists_of_rows(groups, card, &rows);
    assert_eq!(sparse.groups(), groups);
    for g in 0..groups {
        assert_eq!(sparse.count(g), dense.count(g), "group {g}");
    }
    for set in [vec![], vec![3], vec![1, 7, 299], (0..groups).collect::<Vec<_>>()] {
        assert_eq!(
            sparse.count_union(&set, usize::MAX),
            dense.count_union(&set),
            "{set:?}"
        );
    }
    let s = lists_of_rows(5, 10, &[(1, 4), (4, 9), (2, 4), (4, 9)]);
    assert_eq!(s.groups(), 5);
    assert_eq!(
        (s.group(1), s.group(2), s.group(4), s.group(0)),
        (&[4][..], &[4][..], &[9][..], &[][..])
    );
    // coarsened: groups g and g + 150 together
    let map: Vec<usize> = (0..groups).map(|g| g % 150).collect();
    let coarse = sparse.coarsen(&map, 150).unwrap();
    for g in 0..150 {
        assert_eq!(coarse.count(g), dense.count_union(&[g, g + 150]));
    }
    assert!(sparse.coarsen(&map, 10).is_none());
}

/// G237: a union counted with a bitmap is the union counted by sorting its codes, whatever the
/// groups hold: nothing, one code, every code, repeated groups, codes at both ends only, few or
/// many of them, columns whose last bitmap word is full or not.
#[test]
pub(super) fn a_union_counts_the_same_by_bitmap_and_by_sorting() {
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = splitmix(seed);
        (seed % n.max(1) as u64) as usize
    };
    let (mut marked, mut sorted) = (0, 0);
    for round in 0..400 {
        let card = [1, 2, 63, 64, 65, 128, 1_000, 40_000][round % 8];
        let groups = 12;
        let mut rows = Vec::new();
        for g in 0..groups {
            let last = card as u32 - 1;
            let mut add = |c: u32| rows.push((g as u32, c));
            match g {
                0 => {}
                1 => add(next(card) as u32),
                2 => (0..card).for_each(|c| add(c as u32)),
                3 => add(0),
                4 => add(last),
                5 => [0, 1.min(last), last.saturating_sub(1), last]
                    .iter()
                    .for_each(|c| add(*c)),
                // a code past the column's, clamped to the last one
                6 => add(card as u32 + 5),
                _ => (0..next(card / (1 << (g - 6)) + 2)).for_each(|_| add(next(card) as u32)),
            }
        }
        let s = lists_of_rows(groups, card, &rows);
        let words = card.div_ceil(64);
        for _ in 0..30 {
            // the full group in a few sets only; a group may come twice
            let set: Vec<usize> = (0..next(6))
                .map(|_| next(groups))
                .filter(|g| *g != 2 || round % 5 == 0)
                .collect();
            let want = s.count_sorted(&set);
            let mut codes: Vec<u32> = set.iter().flat_map(|g| s.group(*g)).copied().collect();
            codes.sort_unstable();
            codes.dedup();
            assert_eq!(
                want,
                (codes.len() as u64, codes.first() == Some(&0)),
                "{card} {set:?}"
            );
            assert_eq!(s.count_marked(&set, words), Some(want), "{card} {set:?}");
            assert_eq!(s.count_union(&set, usize::MAX), want, "{card} {set:?}");
            // no room for the bitmap
            assert_eq!(s.count_union(&set, words * 8 - 1), want, "{card} {set:?}");
            let n: usize = set.iter().map(|g| s.group(*g).len()).sum();
            if n * BITMAP_UNION.get() >= card {
                marked += 1
            } else {
                sorted += 1
            }
        }
    }
    assert!(
        marked > 100 && sorted > 100,
        "{marked} by bitmap, {sorted} by sorting"
    );
}

/// The codes a filter allows are the same whether they follow one another (tested as a range) or not
/// (as bits), and a column looked up in parallel is the column looked up row by row.
#[test]
pub(super) fn a_column_is_looked_up_as_row_by_row() {
    let card = 1_000u32;
    let rows = 200_000u32;
    let codes: Vec<u32> = (0..rows)
        .map(|r| (r.wrapping_mul(2_654_435_761) >> 7) % card)
        .collect();
    let packed = pack_as(&codes, 70_000, Layout::Mixed);
    for column in [Col::Plain(&codes), Col::Packed(&packed)] {
        let of = |c: u32| c * 3 + 1;
        let expected: Vec<u32> = codes.iter().map(|c| of(*c)).collect();
        assert_eq!(mapped(column, of), expected);
    }
    let kinds: [(&str, &dyn Fn(u32) -> bool); 7] = [
        ("none", &|_| false),
        ("all", &|_| true),
        ("one", &|c| c == 640),
        ("a range from a word's first code", &|c| (64..700).contains(&c)),
        ("a range to a word's last code", &|c| (130..=191).contains(&c)),
        ("the last codes", &|c| c >= 998),
        ("a gap", &|c| (100..300).contains(&c) && c != 191),
    ];
    for (kind, keeps) in kinds {
        let allowed: Vec<bool> = (0..card).map(keeps).collect();
        let expected: Vec<bool> = packed.lut().iter().map(|c| keeps(*c)).collect();
        assert_eq!(allowed_ids(&packed, &allowed), expected, "{kind}");
        // (a dictionary in another order than the codes)
        let of_other = |c: u32| if c == 0 { 0 } else { card - c };
        let other = Packed::new(
            packed.segments().to_vec(),
            packed.lut().iter().map(|c| of_other(*c)).collect(),
        );
        let expected: Vec<bool> = other.lut().iter().map(|c| keeps(*c)).collect();
        assert_eq!(
            allowed_ids(&other, &allowed),
            expected,
            "{kind}, in another order"
        );
        let sel = Selection {
            rows: codes.len(),
            none: false,
            preds: vec![Pred {
                codes: Col::Packed(&packed),
                allowed: &allowed,
            }],
            masks: Vec::new(),
            ..Selection::default()
        };
        let counted = scan_groups(&sel, &Key::new(Vec::new()).unwrap(), None, 8, Counts::new).unwrap();
        let kept = codes.iter().filter(|c| keeps(**c)).count() as u64;
        assert_eq!(counted.0, [kept], "{kind}");
    }
}

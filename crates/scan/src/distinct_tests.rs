//! The distinct counts against sets, and what they and the scans a filter thins cost.
#![allow(clippy::indexing_slicing)]

use super::*;
use crate::kernel_tests::{Layout, pack_as, splitmix};
use crate::{Counts, KeyPart, Packed, Pred, Sink, each_tuple, scan_groups, set_threads};

/// The codes of `n` rows: `card` codes in no order (0: blank), one value in 16 taken by a third of
/// the rows.
fn codes(n: usize, card: u32, salt: u64) -> Vec<u32> {
    let draw = |i: u64| {
        let r = splitmix(i ^ (salt << 32));
        let few = if r >> 62 == 0 { (card / 16).max(1) } else { card };
        (r % u64::from(few)) as u32
    };
    (0..n as u64).map(draw).collect()
}

/// Every way of counting the distinct values of a group finds those a sort of the rows finds: few
/// and many groups and values, bitmaps in one piece or in parts, rows taken in several times,
/// filters that keep few, half or nearly all of the rows, a grouping by the counted column's own
/// values, alone and beside another column, columns in memory and compressed, on one thread and
/// on four.
#[test]
fn distinct_values_are_those_of_the_sorted_rows() {
    let n = 140_000usize;
    let days = codes(n, 1_000, 9);
    let days_packed = pack_as(&days, 1 << 16, Layout::Mixed);
    let shapes = [
        (1u32, 1u32, 1u32),
        (70, 9, 3),
        (5_000, 40, 1),
        (200_000, 7, 300),
        (90_000, 30_000, 2),
        (300, 300, 2_000),
    ];
    for (round, (card, regions, others)) in shapes.into_iter().enumerate() {
        let (own, other) = (codes(n, card, 1), codes(n, others, 2));
        let region: Vec<u32> = (0..u64::from(card))
            .map(|c| (splitmix(c) % u64::from(regions)) as u32)
            .collect();
        let layout = [Layout::Plain, Layout::Mixed][round % 2];
        let (own_packed, other_packed) = (pack_as(&own, 1 << 16, layout), pack_as(&other, 1 << 16, layout));
        for (i, kept) in [1_000u32, 20, 500, 970].into_iter().enumerate() {
            let allowed: Vec<bool> = (0..1_000u32).map(|d| (d * 37) % 1_000 < kept).collect();
            let packed = (round + i) % 3 != 0;
            let (values, by_other, by_day) = match packed {
                true => (
                    Col::Packed(&own_packed),
                    Col::Packed(&other_packed),
                    Col::Packed(&days_packed),
                ),
                false => (Col::Plain(&own), Col::Plain(&other), Col::Plain(&days)),
            };
            let on_days = Pred {
                codes: by_day,
                allowed: &allowed,
            };
            let sel = Selection {
                rows: n,
                preds: Vec::from_iter((kept < 1_000).then_some(on_days)),
                ..Selection::default()
            };
            let through = KeyPart {
                codes: values,
                lut: Some(&region),
                card: regions as usize,
            };
            let beside = KeyPart {
                codes: by_other,
                lut: None,
                card: others as usize,
            };
            let keys = [
                (vec![beside], false),
                (vec![through], true),
                (vec![beside, through], true),
                (vec![through, beside], true),
            ];
            for (k, (parts, reads_own)) in keys.into_iter().enumerate() {
                let key = Key::new(parts).unwrap();
                let kept_rows = (0..n).filter(|r| allowed[days[*r] as usize]);
                let mut want: Vec<(usize, u32)> = kept_rows.map(|r| (key.of_row(r), own[r])).collect();
                want.sort_unstable();
                want.dedup();
                let threads = if (i + k) % 2 == 0 { 4 } else { 1 };
                set_threads(Some(threads));
                let what = format!(
                    "{card} values, {} groups, {kept} kept, {threads} threads",
                    key.groups()
                );
                let lut = if packed { own_packed.lut() } else { &[] };
                let check = |s: &SparseDistinct| {
                    let codes = |g: usize| s.codes_of(g, Some(lut)).into_iter().map(move |c| (g, c));
                    assert!((0..s.groups()).flat_map(codes).eq(want.iter().copied()), "{what}");
                    let blank = |g: usize| want.binary_search(&(g, 0)).is_ok();
                    assert!((0..s.groups()).all(|g| s.count(g).1 == blank(g)), "{what}");
                };
                let listed = distinct_lists(&sel, &key, values, card as usize).unwrap();
                assert_eq!(listed.ids, packed, "{what}");
                check(&listed);
                check(&lists(&sel, &key, values, card as usize, 1 << 16).unwrap());
                let through_own = distinct_own(&sel, &key, values, card as usize, 64 << 20);
                assert_eq!(through_own.is_some(), reads_own, "{what}");
                through_own.iter().for_each(check);
                // (a bitmap per group: a few megabytes of them, no more)
                if key.groups() * card as usize > 1 << 26 {
                    continue;
                }
                let bits = distinct_bits(&sel, &key, values, card as usize).unwrap();
                assert_eq!(bits.ids, packed, "{what}");
                // (a worker's own bitmaps, then parts whatever their size, the rows in three times)
                let whole = marked_in(&sel, &key, values, card as usize, (usize::MAX, n)).unwrap();
                let cut = marked_in(&sel, &key, values, card as usize, (0, 50_000)).unwrap();
                assert!(whole.bits == cut.bits, "{what}");
                let mut held = want.chunk_by(|a, b| a.0 == b.0).peekable();
                for g in 0..key.groups() {
                    let of = held.next_if(|h| h[0].0 == g).unwrap_or(&[]);
                    let count = (of.len() as u64, of.first() == Some(&(g, 0)));
                    assert_eq!(bits.count(g), count, "{what}: group {g}");
                    assert_eq!(cut.count(g), count, "{what}: group {g}");
                }
                // by code again, as the scan of codes gives them
                let codes = bits.by_code(lut, card as usize);
                let scanned = marked(&sel, &key, values, card as usize).unwrap();
                assert!(!codes.ids && codes.bits == scanned.bits, "{what}");
            }
            set_threads(None);
        }
    }
}

/// The codes of several columns in the rows a filter keeps, row after row: few of them, half, nearly
/// all, all and none.
#[test]
fn tuples_are_those_of_the_selected_rows() {
    let n = 20_000usize;
    let (a, b, days) = (codes(n, 50, 1), codes(n, 9_000, 2), codes(n, 1_000, 3));
    let packed = (
        pack_as(&a, 7_000, Layout::Mixed),
        pack_as(&days, 7_000, Layout::Plain),
    );
    for kept in [0u32, 30, 500, 960, 1_000] {
        let allowed: Vec<bool> = (0..1_000u32).map(|d| (d * 37) % 1_000 < kept).collect();
        let sel = Selection {
            rows: n,
            preds: vec![Pred {
                codes: Col::Packed(&packed.1),
                allowed: &allowed,
            }],
            ..Selection::default()
        };
        let mut got = Vec::new();
        each_tuple(&sel, &[Col::Packed(&packed.0), Col::Plain(&b)], |t| {
            got.push((t[0], t[1]))
        });
        let rows = (0..n).filter(|r| allowed[days[*r] as usize]);
        assert!(got.into_iter().eq(rows.map(|r| (a[r], b[r]))), "{kept}");
    }
}

/// A table made in parts holds what one made in order holds.
#[test]
fn a_table_in_parts_is_the_whole_table() {
    let f = |i: usize| splitmix(i as u64) as u32;
    for n in [0, 1_000, 131_072, 131_073, 400_000] {
        for threads in [1, 4] {
            set_threads(Some(threads));
            assert!(pool::table(n, f).into_iter().eq((0..n).map(f)), "{n}");
        }
    }
    set_threads(None);
}

/// Two data ids of one value, or an id 0 that holds one, are counted by code.
#[test]
fn ids_that_share_a_value_are_counted_once() {
    let rows: Vec<u32> = (0..5_000u32).map(|r| r % 40).collect();
    let packed = pack_as(&rows, 1_000, Layout::Plain);
    // (ids: 2 for a blank, then the code plus 3)
    let code_of = |id: usize| packed.lut().get(id).copied().unwrap();
    let one = Packed::new(
        packed.segments().to_vec(),
        (0..packed.lut().len()).map(|id| code_of(id).min(30)).collect(),
    );
    let all = Selection::all(rows.len());
    let count = |p: &Packed| {
        let d = distinct_bits(&all, &Key::single(), Col::Packed(p), 40).unwrap();
        (d.ids, d.count(0))
    };
    assert_eq!(count(&packed), (true, (40, true)));
    assert_eq!(count(&one), (false, (31, true)));
    let shifted = Packed::new(
        packed.segments().to_vec(),
        (0..packed.lut().len()).map(|id| code_of(id).max(1)).collect(),
    );
    assert_eq!(count(&shifted), (false, (39, false)));
}

/// Rows per nanosecond of the scans a filter thins and of the distinct counts, 10 M rows.
#[test]
#[ignore = "a micro-benchmark, not a check"]
fn filtered_micro() {
    let n = std::env::var("BICRAFT_MICRO_ROWS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10_000_000usize);
    let col = |card: u64, salt: u64| -> Packed {
        let codes: Vec<u32> = (0..n as u64)
            .map(|i| 1 + (splitmix(i ^ (salt << 40)) % card) as u32)
            .collect();
        pack_as(&codes, 1 << 20, Layout::Plain)
    };
    let (customers, stores, days, orders) =
        (col(1_000_000, 1), col(200, 2), col(1_826, 3), col(3_300_000, 4));
    let regions: Vec<u32> = (0..201u32).map(|s| if s == 0 { 0 } else { 1 + s % 8 }).collect();
    let only = std::env::var("BICRAFT_MICRO_ONLY").unwrap_or_default();
    let time = |name: &str, f: &dyn Fn() -> u64| {
        if !name.contains(&only) {
            return;
        }
        let mut ms = Vec::new();
        let mut x = 0;
        for _ in 0..15 {
            let t = std::time::Instant::now();
            x = f();
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        ms.sort_by(f64::total_cmp);
        eprintln!("{name:46} {:8.2} ms ({:.2}-{:.2}) = {x}", ms[4], ms[0], ms[8]);
    };
    for threads in [1usize, 4] {
        set_threads(Some(threads));
        eprintln!("-- {threads} threads");
        let by_region = Key::new(vec![KeyPart {
            codes: Col::Packed(&stores),
            lut: Some(&regions),
            card: 9,
        }])
        .unwrap();
        let by_store = Key::new(vec![KeyPart {
            codes: Col::Packed(&stores),
            lut: None,
            card: 201,
        }])
        .unwrap();
        let distinct = |sel: &Selection<'_>, key: &Key<'_>| {
            let d = scan_groups(
                sel,
                key,
                Some(Col::Packed(&customers)),
                1_000_001usize.div_ceil(64) * 8,
                |g| Distinct::new(g, 1_000_001, usize::MAX).unwrap(),
            )
            .unwrap();
            (0..key.groups()).map(|g| d.count(g).0).sum::<u64>()
        };
        time("distinct customers by region", &|| {
            distinct(&Selection::all(n), &by_region)
        });
        time("ids of customers by region", &|| {
            let sel = Selection::all(n);
            let d = distinct_bits(&sel, &by_region, Col::Packed(&customers), 1_000_001).unwrap();
            (0..9).map(|g| d.count(g).0).sum::<u64>()
        });
        for kept in [18u32, 91, 365, 913, 1_643, 1_800] {
            let allowed: Vec<bool> = (0..1_827u32)
                .map(|d| d % 1_827 != 0 && (d * 733) % 1_827 < kept)
                .collect();
            let sel = Selection {
                rows: n,
                preds: vec![Pred {
                    codes: Col::Packed(&days),
                    allowed: &allowed,
                }],
                ..Selection::default()
            };
            let pct = 100 * kept / 1_827;
            time(&format!("distinct customers, {pct} % of the rows"), &|| {
                distinct(&sel, &Key::single())
            });
            time(&format!("rows by store, {pct} % of the rows"), &|| {
                scan_groups(&sel, &by_store, None, 8, Counts::new)
                    .unwrap()
                    .0
                    .iter()
                    .sum()
            });
        }
        let _ = &orders;
        micro_lists(n, &customers, &orders, &time);
    }
    set_threads(None);
}

fn micro_lists(n: usize, customers: &Packed, orders: &Packed, time: &dyn Fn(&str, &dyn Fn() -> u64)) {
    for groups in [1_000_001usize, 50_000, 2_000] {
        let lut: Vec<u32> = (0..1_000_001u32).map(|c| c % groups as u32).collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Packed(customers),
            lut: Some(&lut),
            card: groups,
        }])
        .unwrap();
        let sel = Selection::all(n);
        time(&format!("distinct orders of {groups} groups"), &|| {
            let s = distinct_lists(&sel, &key, Col::Packed(orders), 3_300_001).unwrap();
            s.codes.len() as u64
        });
    }
}

/// Each worker marks bitmaps of its own while merging them costs less than writing the rows to
/// parts: larger ones over more rows, smaller ones once a filter keeps few of them.
#[test]
fn a_workers_own_bitmaps_follow_the_rows() {
    let days = vec![1u32; 1 << 22];
    let allowed: Vec<bool> = (0..100).map(|d| d < 10).collect();
    let few = Selection {
        rows: days.len(),
        preds: vec![Pred {
            codes: Col::Plain(&days),
            allowed: &allowed,
        }],
        ..Selection::default()
    };
    let all = own_bytes(&Selection::all(days.len()));
    assert!(all > own_bytes(&Selection::all(days.len() / 8)));
    assert!(all > own_bytes(&few));
}

/// Bitmaps of groups counted all at once, and merged to fewer groups, are those of the values: few and
/// many groups and values, every group into one or a few, some coarse ones left empty.
#[test]
fn merged_bitmaps_hold_the_values_of_their_groups() {
    for (groups, card, coarse) in [
        (1_500usize, 200_000usize, 1usize),
        (3_000, 700, 40),
        (90_000, 60, 700),
        (5, 9, 3),
    ] {
        let mut fine = Distinct::new(groups, card, usize::MAX).expect("room");
        let map: Vec<usize> = (0..groups as u64)
            .map(|g| splitmix(g) as usize % coarse.div_ceil(2))
            .collect();
        let mut held = vec![std::collections::BTreeSet::new(); groups];
        let mut merged = vec![std::collections::BTreeSet::new(); coarse];
        for i in 0..200_000u64 {
            let (g, v) = (splitmix(i) as usize % groups, splitmix(!i) as usize % card);
            fine.add(g, v as u32, 0);
            held[g].insert(v);
            merged[map[g]].insert(v);
        }
        let of = |s: &std::collections::BTreeSet<usize>| (s.len() as u64, s.contains(&0));
        for threads in [1, 4] {
            set_threads(Some(threads));
            let fine = fine.clone();
            let out = fine.coarsen(&map, coarse, usize::MAX).expect("merged");
            assert!(
                (0..groups).all(|g| fine.count(g) == of(&held[g])),
                "{groups} groups"
            );
            assert!(
                (0..coarse).all(|c| out.count(c) == of(&merged[c])),
                "{groups} to {coarse}"
            );
            set_threads(None);
        }
    }
    let one = Distinct::new(2, 10, usize::MAX).expect("room");
    assert!(
        one.coarsen(&[0, 3], 2, usize::MAX).is_none(),
        "a group past the coarse ones"
    );
}

/// Groups left out of a union add nothing to it, as bitmaps and as lists, whether the lists put together are marked or sorted.
#[test]
fn groups_left_out_add_nothing_to_a_union() {
    for (groups, card, rows) in [
        (50usize, 30usize, 4_000u64),
        (400, 90_000, 6_000),
        (9, 70_000, 60_000),
    ] {
        let coarse = 4;
        let map: Vec<usize> = (0..groups as u64)
            .map(|g| match splitmix(g) % 5 {
                4 => crate::NO_GROUP,
                c => c as usize,
            })
            .collect();
        let mut dense = Distinct::new(groups, card, usize::MAX).expect("room");
        let mut held = vec![std::collections::BTreeSet::new(); groups];
        let mut merged = vec![std::collections::BTreeSet::new(); coarse];
        for i in 0..rows {
            let (g, v) = (splitmix(i) as usize % groups, splitmix(!i) as usize % card);
            dense.add(g, v as u32, 0);
            held[g].insert(v as u32);
            if let Some(m) = merged.get_mut(map[g]) {
                m.insert(v as u32);
            }
        }
        let mut lists = SparseDistinct {
            card,
            offsets: vec![0],
            codes: Vec::new(),
            ids: false,
        };
        for h in &held {
            lists.codes.extend(h);
            lists.offsets.push(lists.codes.len());
        }
        let bits = dense.coarsen(&map, coarse, usize::MAX).expect("merged");
        let lists = lists.coarsen(&map, coarse).expect("merged");
        for (c, want) in merged.iter().enumerate() {
            assert_eq!(
                bits.count(c),
                (want.len() as u64, want.contains(&0)),
                "{groups}: {c}"
            );
            assert!(lists.group(c).iter().eq(want), "{groups}: {c}");
        }
    }
}

/// The groups of each code are those whose bitmap holds it, for as many groups as a word has bits and no
/// more.
#[test]
fn the_groups_of_a_code_are_those_that_hold_it() {
    for (groups, card) in [
        (1usize, 1usize),
        (3, 63),
        (64, 64),
        (10, 65),
        (64, 200_001),
        (65, 10),
    ] {
        let mut d = Distinct::new(groups, card, usize::MAX).unwrap();
        for i in 0..(groups * card / 3 + 1) as u64 {
            let r = splitmix(i) as usize;
            d.add(r % groups, (r / groups % card) as u32, 0);
        }
        let across = d.groups_of_codes();
        assert_eq!(across.is_some(), groups <= 64);
        let holds = |g: usize, c: usize| d.bits[g * d.words() + c / 64] >> (c % 64) & 1;
        for (c, met) in across.iter().flatten().enumerate() {
            let held = (0..groups).fold(0, |all, g| all | holds(g, c) << g);
            assert_eq!(*met, held, "{groups} groups, code {c}");
        }
        assert!(across.is_none_or(|a| a.len() == card));
    }
}

/// Rows in the order of their groups, in no order, and in order but for a few: every way of marking gives
/// the values of each group.
#[test]
fn rows_in_the_order_of_their_groups_are_marked_apart() {
    let n = 400_000usize;
    let (groups, card) = (60usize, 30_000usize);
    for (stray, filtered) in [
        (None, false),
        (Some(1usize), false),
        (Some(90_000), true),
        (None, true),
    ] {
        let own: Vec<u32> = (0..n)
            .map(|i| match stray {
                Some(s) if i % s == 0 => (splitmix(i as u64) % groups as u64) as u32,
                _ => (i * groups / n) as u32,
            })
            .collect();
        let values: Vec<u32> = (0..n as u64)
            .map(|i| (splitmix(i ^ 77) % card as u64) as u32)
            .collect();
        let keep: Vec<bool> = (0..n).map(|i| !filtered || i % 3 == 0).collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&own),
            lut: None,
            card: groups,
        }])
        .unwrap();
        let sel = Selection {
            rows: n,
            masks: vec![&keep],
            ..Selection::default()
        };
        let mut want = Distinct::new(groups, card, usize::MAX).unwrap();
        for i in (0..n).filter(|i| keep[*i]) {
            let at = own[i] as usize * want.words * 64 + values[i] as usize;
            want.bits[at / 64] |= 1 << (at % 64);
        }
        for threads in [2, 4] {
            let apart = marked_apart(&sel, &key, Col::Plain(&values), card, threads).unwrap();
            assert_eq!(apart.is_none(), stray == Some(1), "{stray:?}");
            if let Some(d) = apart {
                assert!(d.bits == want.bits, "{stray:?} {filtered} {threads}");
            }
        }
    }
}

/// The marks of a value for each row, by groups and values as many as those of a month's customers.
/// `cargo test --release -p bicraft-scan marks_micro -- --ignored --nocapture`
#[test]
#[ignore = "a micro-benchmark, not a check"]
fn marks_micro() {
    let n = 10_000_000usize;
    let col = |card: u64, salt: u64, sorted: bool| -> Packed {
        let mut codes: Vec<u32> = (0..n as u64)
            .map(|i| 1 + (splitmix(i ^ (salt << 40)) % card) as u32)
            .collect();
        if sorted {
            codes.sort_unstable();
        }
        pack_as(&codes, 1 << 20, Layout::Plain)
    };
    for (values, groups, sorted) in [
        (1_000_000u64, 60u64, false),
        (1_000_000, 60, true),
        (3_300_000, 13, false),
        (300_000, 1_000, false),
        (10_000_000, 5, false),
        (2_000_000, 200, false),
    ] {
        let (c, g) = (col(values, 1, false), col(groups, 2, sorted));
        for threads in [1usize, 2, 3, 4] {
            set_threads(Some(threads));
            let key = Key::new(vec![KeyPart {
                codes: Col::Packed(&g),
                lut: None,
                card: groups as usize + 1,
            }])
            .unwrap();
            let sel = Selection::all(n);
            let mut ms: Vec<f64> = (0..9)
                .map(|_| {
                    let t = std::time::Instant::now();
                    let d = distinct_bits(&sel, &key, Col::Packed(&c), values as usize + 1).unwrap();
                    std::hint::black_box(&d);
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            eprintln!(
                "{values} values, {groups} groups, sorted {sorted}, {threads} threads: {:.1} ms",
                ms[4]
            );
        }
        set_threads(None);
    }
}

/// G863: the counts of many groups, first asked for by several tasks of one loop at the same time, are given: no
/// task waits for the loop that makes them.
#[test]
fn counts_first_asked_for_by_the_tasks_of_a_loop_do_not_wait() {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (groups, card) = (4_096usize, 4_096u32);
        let values = codes(200_000, card, 5);
        let by: Vec<u32> = (0..values.len()).map(|r| (r % groups) as u32).collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&by),
            lut: None,
            card: groups,
        }]);
        let made = distinct_bits(
            &Selection::all(values.len()),
            &key.unwrap(),
            Col::Plain(&values),
            card as usize,
        )
        .unwrap();
        let alone: Vec<u64> = (0..groups).map(|g| ones(made.group(g))).collect();
        for _ in 0..200 {
            let fresh = made.clone();
            let read = pool::map(64, |t| {
                (0..groups)
                    .skip(t)
                    .step_by(64)
                    .all(|g| fresh.count(g).0 == alone[g])
            });
            assert!(read.is_some_and(|all| all.iter().all(|same| *same)));
        }
        let _ = done.send(());
    });
    let ended = ended.recv_timeout(std::time::Duration::from_secs(60));
    assert!(ended.is_ok(), "the tasks wait for one another");
}

/// The values of each group are those of the rows past what is held or marked at once ([`LISTED_ROWS`], [`MARKED_ROWS`], of the
/// program's own size with `BICRAFT_SCAN_ROWS=34000000`), whose lists are taken up again with the rows that follow: with few
/// groups and with so many that a group and a value take more than 32 bits.
#[test]
fn rows_past_what_is_held_at_once_are_in_their_groups() {
    let rows = bicraft_env::var("BICRAFT_SCAN_ROWS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(40_000usize);
    let card = rows / 30 + 2;
    let values: Vec<u32> = (0..rows as u64)
        .map(|i| (splitmix(i) % card as u64) as u32)
        .collect();
    let sel = Selection::all(rows);
    for groups in [60usize, 1 << 14] {
        let by: Vec<u32> = (0..rows as u64)
            .map(|i| (splitmix(!i) % groups as u64) as u32)
            .collect();
        let key = Key::new(vec![KeyPart {
            codes: Col::Plain(&by),
            lut: None,
            card: groups,
        }])
        .unwrap();
        let mut want: Vec<u64> = by
            .iter()
            .zip(&values)
            .map(|(g, v)| u64::from(*g) << 32 | u64::from(*v))
            .collect();
        want.sort_unstable();
        want.dedup();
        for threads in [1, 4] {
            set_threads(Some(threads));
            let s = distinct_lists(&sel, &key, Col::Plain(&values), card).unwrap();
            let listed = (0..groups).flat_map(|g| {
                s.codes_of(g, None)
                    .into_iter()
                    .map(move |c| (g as u64) << 32 | u64::from(c))
            });
            assert!(
                listed.eq(want.iter().copied()),
                "{groups} groups, {threads} threads"
            );
        }
        if groups < 100 {
            let bits = distinct_bits(&sel, &key, Col::Plain(&values), card).unwrap();
            for (g, held) in want.chunk_by(|a, b| a >> 32 == b >> 32).enumerate() {
                assert_eq!(bits.count(g).0, held.len() as u64, "group {g}");
            }
        }
        set_threads(None);
    }
}

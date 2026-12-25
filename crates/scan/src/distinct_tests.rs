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

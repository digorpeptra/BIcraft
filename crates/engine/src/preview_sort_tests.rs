//! Sorting by keys made once (`preview_sort.rs`) against the stable sort that compares the rows
//! themselves, over generated rows: every type a cell has, blanks, ties, infinities, NaN, texts
//! of several scripts, one to several columns in either direction, sort-by columns.

use std::cmp::Ordering;
use std::collections::HashMap;

use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Value, json};

use super::store::ColData;
use super::{Key, Out, Sorter, cell_json, compare, inject_table, out_key};
use crate::Session;

pub(super) fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Texts of several languages, many equal but for case, an accent, a ligature or punctuation.
pub(super) const TEXTS: [&str; 30] = [
    "", " ", "a", "A", "à", "À", "apple", "Apple", "a-pple", "l'eau", "leau", "coop", "co-op", "cote",
    "côte", "coté", "côté", "Straße", "Strasse", "œuf", "oeuf", "Ωmega", "ωmega", "Жук", "жук", "かな",
    "カナ", "10", "9", "~",
];

fn text(r: u64) -> String {
    let t = TEXTS[(r % 30) as usize];
    match (r >> 8) % 3 {
        0 => t.to_string(),
        n => format!("{t}{}", (r >> 16) % (n * 40)),
    }
}

/// A cell of kind `kind` (7: any).
fn cell(kind: u64, r: u64) -> Out {
    let n = (r >> 8) % 23;
    if r.is_multiple_of(9) {
        return [Out::Blank, Out::Cell(CellValue::Null)][(n % 2) as usize].clone();
    }
    match kind {
        0 | 1 => Out::Cell(CellValue::Text(text(r >> 4))),
        2 => Out::Num([f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0, 1.5][(n % 5) as usize]),
        3 => Out::Cell(CellValue::Int((1i64 << 53) + n as i64)),
        4 => Out::Cell(CellValue::Decimal(n as i64 * 2_500 - 20_000)),
        5 => Out::Cell(CellValue::DateTime(45_000.0 + n as f64 / 4.0)),
        6 => Out::Cell(CellValue::Bool(n.is_multiple_of(2))),
        _ => cell(n % 7, r >> 13),
    }
}

/// The visual's order as it was computed before the keys were made once: each value looked up,
/// copied and given its key for every pair compared.
fn by_comparisons(sorter: &Sorter, rows: &mut [Vec<Out>]) {
    let value = |i: usize, o: &Out| match sorter.keys.get(i).and_then(Option::as_ref) {
        Some(map) => out_key(o, &sorter.texts)
            .and_then(|k| map.get(&k).cloned())
            .unwrap_or_else(|| o.clone()),
        None => o.clone(),
    };
    rows.sort_by(|a, b| {
        for (i, desc) in &sorter.spec {
            let o = compare(sorter.lang, &value(*i, &a[*i]), &value(*i, &b[*i]));
            let o = if *desc { o.reverse() } else { o };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    });
}

/// The rows' own numbers (their last cell), in order.
fn ids(rows: &[Vec<Out>]) -> Vec<String> {
    rows.iter().map(|r| format!("{:?}", r.last())).collect()
}

#[test]
fn a_visuals_rows_sort_as_the_stable_sort_of_their_comparisons() {
    for case in 0..160u64 {
        let seed = splitmix(case);
        let n = [0, 1, 2, 20, 31, 32, 33, 64, 65, 700, 2_500][(case % 11) as usize];
        let width = 1 + seed % 3;
        let kinds: Vec<u64> = (0..width).map(|c| splitmix(seed ^ c) % 8).collect();
        let mut rows: Vec<Vec<Out>> = (0..n)
            .map(|r| {
                let mut row: Vec<Out> = kinds
                    .iter()
                    .enumerate()
                    .map(|(c, k)| cell(*k, splitmix(seed ^ (r << 8) ^ c as u64)))
                    .collect();
                row.push(Out::Num(r as f64));
                row
            })
            .collect();
        // each language's own letters, and accents compared from the end (fr)
        let culture = [None, Some("fr-FR"), Some("tr-TR"), Some("da-DK")][case as usize % 4];
        let texts = TextStorage::for_culture(culture.unwrap_or("en-US"), false);
        // some columns order by another's values, a few of them without one
        let keys = (0..width as usize)
            .map(|c| {
                splitmix(seed ^ 77 ^ c as u64).is_multiple_of(3).then(|| {
                    let mut map: HashMap<Key, Out> = HashMap::new();
                    for (r, row) in rows.iter().enumerate().filter(|(r, _)| r % 5 != 0) {
                        if let Some(k) = out_key(&row[c], &texts) {
                            map.entry(k)
                                .or_insert_with(|| cell(splitmix(seed ^ 5) % 8, splitmix(r as u64)));
                        }
                    }
                    map
                })
            })
            .collect();
        let spec = (0..width as usize)
            .map(|c| (c, splitmix(seed ^ 99 ^ c as u64).is_multiple_of(2)))
            .collect();
        let sorter = Sorter {
            lang: TextOrder::for_culture(culture),
            texts,
            spec,
            keys,
        };
        let mut want = rows.clone();
        by_comparisons(&sorter, &mut want);
        sorter.sort(&mut rows);
        assert_eq!(ids(&rows), ids(&want), "case {case}: {n} rows, kinds {kinds:?}");
    }
}

#[test]
fn a_nan_leaves_the_order_to_the_comparisons() {
    // a NaN compares equal to every number: no order of keys stands for it
    let row = |x: f64, id: u64| vec![Out::Num(x), Out::Num(id as f64)];
    let sorter = Sorter {
        lang: TextOrder::default(),
        texts: TextStorage::default(),
        spec: vec![(0, false)],
        keys: Vec::new(),
    };
    // such comparisons are no total order: past a few rows the standard sort may refuse them,
    // which must stay as it is too
    let sorted = |rows: &[Vec<Out>], sort: &dyn Fn(&mut [Vec<Out>])| {
        let mut rows = rows.to_vec();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sort(&mut rows)));
        ran.is_ok().then(|| ids(&rows))
    };
    let mut answered = 0;
    for case in 0..60u64 {
        let n = [18, 40, 300][(case % 3) as usize];
        let rows: Vec<Vec<Out>> = (0..n)
            .map(|i| match splitmix((case << 16) | i) % 40 {
                0 => row(f64::NAN, i),
                x => row(x as f64, i),
            })
            .collect();
        let want = sorted(&rows, &|r| by_comparisons(&sorter, r));
        answered += usize::from(want.is_some());
        assert_eq!(sorted(&rows, &|r| sorter.sort(r)), want, "case {case}");
    }
    assert!(answered > 20, "{answered} cases sorted");
}

#[test]
fn a_keys_blocks_give_every_row_once() {
    for n in [0usize, 1, 32, 33, 1_000, 10_000] {
        // every key equal, two keys, all different: positions kept among ties
        for keys in [1u64, 2, u64::MAX] {
            let key = |i: usize| splitmix(i as u64) % keys;
            let mut want: Vec<u32> = (0..n as u32).collect();
            want.sort_by_key(|i| key(*i as usize));
            let got = super::sort::sorted(n, |i| Some(key(i)), u64::cmp);
            assert_eq!(got.as_ref(), Some(&want), "{n} rows, {keys} keys");
            let mut rows: Vec<usize> = (0..n).collect();
            super::sort::arrange(&mut rows, want.clone());
            assert!(rows.iter().zip(&want).all(|(a, b)| *a == *b as usize));
        }
    }
    let one_without = super::sort::sorted(500, |i| (i != 499).then_some(i), usize::cmp);
    assert_eq!(one_without, None);
}

/// The keys of a large column take the memory of those no longer needed: only the sampled ones (half of
/// the rows with the blocks of the tests) and a few blocks' are made new, not one a row and a pass, and
/// what a key held before does not show in the order.
#[test]
fn a_sort_makes_its_keys_in_the_memory_of_those_before() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let n = 400 * super::sort::BLOCK;
    let new = AtomicUsize::new(0);
    let key = |i: usize, spare: super::sort::Spare<Vec<u8>>| {
        let mut k = spare.unwrap_or_else(|| {
            new.fetch_add(1, Relaxed);
            Vec::new()
        });
        k.clear();
        k.extend_from_slice(text(splitmix(i as u64)).as_bytes());
        k
    };
    let mut want: Vec<u32> = (0..n as u32).collect();
    want.sort_by_key(|i| key(*i as usize, None));
    let tied: Vec<bool> = (0..n)
        .map(|i| i > 0 && key(want[i] as usize, None) == key(want[i - 1] as usize, None))
        .collect();
    new.store(0, Relaxed);
    let got = super::sort::ordered_reusing(n, key, Vec::cmp);
    assert_eq!(got, want);
    let sorting = new.swap(0, Relaxed);
    assert_eq!(super::sort::ties(&got, key, Vec::cmp), tied);
    let comparing = new.load(Relaxed);
    assert!(
        sorting < n && comparing < n / 2,
        "{sorting} keys made new to sort {n} rows, {comparing} to compare them"
    );
}

#[test]
fn a_columns_distinct_values_come_in_a_stored_columns_order() {
    let values: Vec<CellValue> = (0..900u64)
        .map(|r| match cell(0, splitmix(r)) {
            Out::Cell(v) => v,
            _ => CellValue::Null,
        })
        .collect();
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "V"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "C", "data_type": "string"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    let col = ColData::from_stored(values.clone()).unwrap();
    inject_table(&s, "T", values.len(), vec![("C".to_string(), col)]);
    let mut texts: Vec<String> = values
        .into_iter()
        .filter_map(|v| match v {
            CellValue::Text(t) => Some(t),
            _ => None,
        })
        .collect();
    texts.sort_by(|x, y| TextOrder::default().compare(x, y));
    texts.dedup();
    let want: Vec<Value> = std::iter::once(CellValue::Null)
        .chain(texts.into_iter().map(CellValue::Text))
        .map(|v| cell_json(&v))
        .collect();
    let got = super::distinct_values(&s, "T", "C", 10_000).unwrap().unwrap();
    assert_eq!(got, want);
}

/// Rows in order already, ties included, are left as they are without a key made; one row out of place
/// sorts them all.
#[test]
fn rows_in_order_are_not_given_keys() {
    let made = std::sync::atomic::AtomicUsize::new(0);
    let sort = |rows: &mut Vec<(u32, usize)>| {
        super::sort::sort_by_keys(
            rows,
            |r| {
                made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Some(r.0)
            },
            Ord::cmp,
            |a, b| a.0.cmp(&b.0),
        );
        made.swap(0, std::sync::atomic::Ordering::Relaxed)
    };
    let mut rows: Vec<(u32, usize)> = (0..500).map(|i| (i as u32 / 3, i)).collect();
    let before = rows.clone();
    assert_eq!(sort(&mut rows), 0);
    assert_eq!(rows, before);
    rows.swap(0, 400);
    assert!(sort(&mut rows) > 0);
    assert_eq!(
        rows.iter().map(|r| r.0).collect::<Vec<_>>(),
        before.iter().map(|r| r.0).collect::<Vec<_>>()
    );
}

/// Numbers sorted by what stands for each, whole numbers near one another or far apart, amounts, moments, doubles of any kind with
/// blanks, both zeros, infinities and what is no number: the order and the ties are those of the comparisons.
#[test]
fn numbers_sort_as_their_comparisons_do() {
    use super::sort::{BLOCK, numbers};
    let n = 40 * BLOCK;
    let odd = [
        f64::NAN,
        -0.0,
        0.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        1e300,
        -1.0 / 3.0,
    ];
    let kinds: [&(dyn Fn(u64) -> CellValue + Sync); 9] = [
        &|r| CellValue::Int(r as i64 % 700),
        &|r| CellValue::Int(r as i64),
        &|r| CellValue::Real((r % 3_000) as f64 / 100.0 - 7.0),
        &|r| CellValue::DateTime(45_000.0 + (r % 90_000) as f64 / 86_400.0),
        &|r| CellValue::Decimal((r as i64 % 90_000) - 1_000),
        &|r| CellValue::Decimal(r as i64),
        &|r| CellValue::Decimal(900_000_000_000_000_000 + r as i64 % 900),
        &|r| match r % 9 {
            k if (k as usize) < odd.len() => CellValue::Real(odd[k as usize]),
            _ => CellValue::Real((r >> 9) as f64 / 7.0),
        },
        &|_| CellValue::Null,
    ];
    for (kind, value) in kinds.into_iter().enumerate() {
        let cell = |i: usize| match splitmix(i as u64 * 31 + kind as u64) {
            r if r % 11 == 0 => CellValue::Null,
            r => value(splitmix(r)),
        };
        let key = |i: usize| super::cell_sort_key(TextOrder::default(), &cell(i));
        let mut want: Vec<u32> = (0..n as u32).collect();
        want.sort_by(|a, b| super::compare_keys(&key(*a as usize), &key(*b as usize)));
        let tie = |i: usize| {
            i > 0 && super::compare_keys(&key(want[i] as usize), &key(want[i - 1] as usize)).is_eq()
        };
        let tied: Vec<bool> = (0..n).map(tie).collect();
        let got = numbers(n, |i| super::a_number(&cell(i)));
        assert!(got == Some((want, tied)), "kind {kind}");
    }
    // a text, or a whole number among others, is for the comparisons
    let mixed = |i: usize| {
        if i == n - 1 {
            CellValue::Int(3)
        } else {
            CellValue::Real(i as f64)
        }
    };
    assert!(numbers(n, |i| super::a_number(&mixed(i))).is_none());
    for odd in [0, n - 1] {
        let mixed = |i: usize| {
            if i == odd {
                CellValue::Int(3)
            } else {
                CellValue::Decimal(i as i64)
            }
        };
        assert!(numbers(n, |i| super::a_number(&mixed(i))).is_none());
    }
    assert!(numbers(n, |i| (i != 7).then_some(super::sort::Number::Whole(1))).is_none());
}

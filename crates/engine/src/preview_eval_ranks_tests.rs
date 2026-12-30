//! The first, last and ranked values of a column (`preview_eval_ranks.rs`, `preview_sort.rs`)
//! against the stable sort that compares the values two by two, over generated columns: texts of
//! several scripts equal but for case or an accent, numbers, NaN, infinities, blanks, ties.

use std::cmp::Ordering;

use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::sort_tests::{TEXTS, splitmix};
use super::super::store::{Codes, ColData};
use super::super::{Out, cell_json, compare, inject_table, sort};
use super::V;
use super::ranks::InOrder;
use super::storage_tests::{evaluate, same};
use super::tables::sort_cmp;
use crate::Session;

fn value(kind: u64, r: u64) -> CellValue {
    if r.is_multiple_of(50) {
        return CellValue::Null;
    }
    let n = (r >> 8) % 4_000;
    match kind {
        0 | 1 => {
            let t = TEXTS[(r >> 32) as usize % TEXTS.len()];
            CellValue::Text(format!("{t}{}", n / 4))
        }
        2 if n < 3 => CellValue::Real([f64::NAN, f64::INFINITY, f64::NEG_INFINITY][n as usize]),
        2 => CellValue::Real(n as f64 / 8.0 - 200.0),
        3 => CellValue::DateTime(45_000.0 + n as f64 / 4.0),
        4 => CellValue::Decimal(n as i64 * 2_500 - 20_000),
        _ => CellValue::Int(n as i64 - 1_000),
    }
}

/// `T[C]` holding `values`, `T[G]` the row's number modulo 3 and `T[N]` a number on few rows, in
/// a model of culture `culture`; the column as the model keeps it.
fn table(values: &[CellValue], culture: &str) -> (Session, ColData) {
    let data_type = match values.iter().find(|v| !matches!(v, CellValue::Null)) {
        Some(CellValue::Text(_)) => "string",
        Some(CellValue::DateTime(_)) => "dateTime",
        Some(CellValue::Decimal(_)) => "decimal",
        Some(CellValue::Int(_)) => "int64",
        _ => "double",
    };
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Ranks", "culture": culture})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "C", "data_type": data_type}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "G", "data_type": "int64"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "N", "data_type": "int64"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    // the texts as a column of that culture stores them
    let model = s.model.clone().unwrap();
    let c = ColData::from_stored(crate::datasrc::stored_values(&model, true, values)).unwrap();
    // compressed, as a stored model's: MIN and MAX of the whole column read its dictionary
    let packed = ColData {
        codes: Codes::pack(&c, 65_536),
        ..c.clone()
    };
    let ints = |f: &dyn Fn(usize) -> CellValue| {
        ColData::from_stored((0..values.len()).map(f).collect::<Vec<_>>()).unwrap()
    };
    let columns = vec![
        ("C".to_string(), packed),
        ("G".to_string(), ints(&|r| CellValue::Int(r as i64 % 3))),
        (
            "N".to_string(),
            ints(&|r| match r % 97 {
                5 => CellValue::Int(r as i64),
                _ => CellValue::Null,
            }),
        ),
    ];
    inject_table(&s, "T", values.len(), columns);
    (s, c)
}

fn one(s: &mut Session, e: &str, storage: bool) -> Value {
    let q = format!("EVALUATE ROW(\"v\", {e})");
    let out = evaluate(s, &q, storage).unwrap_or_else(|x| panic!("{q}: {x}"));
    out["results"][0]["rows"][0]["[v]"].clone()
}

fn list(s: &mut Session, table: &str, storage: bool) -> Vec<Value> {
    let q = format!("EVALUATE SELECTCOLUMNS({table}, \"v\", T[C])");
    let out = evaluate(s, &q, storage).unwrap_or_else(|x| panic!("{q}: {x}"));
    let rows = out["results"][0]["rows"].as_array().unwrap().clone();
    rows.into_iter().map(|r| r["[v]"].clone()).collect()
}

/// (a whole number is written with or without its decimals)
fn agree(got: &Value, want: &Value, what: &str) {
    assert!(same(got, want), "{what}\n  got  {got}\n  want {want}");
}

#[test]
fn first_last_and_top_values_are_those_of_a_sort_by_comparisons() {
    let cultures = ["en-US", "fr-FR", "tr-TR", "ja-JP"];
    for case in 0..14u64 {
        let culture = cultures[(case % 4) as usize];
        let lang = TextOrder::for_culture(Some(culture));
        let seed = splitmix(case ^ 0x5EED);
        let n = [0u64, 1, 33, 400, 3_000][(seed % 5).max(case % 5) as usize];
        let kind = case % 7;
        let mut values: Vec<CellValue> = (0..n).map(|r| value(kind, splitmix(seed ^ (r << 9)))).collect();
        if case % 2 == 1 {
            // the first and the last value of the order come last in the column
            let cmp =
                |a: &CellValue, b: &CellValue| compare(lang, &Out::Cell(a.clone()), &Out::Cell(b.clone()));
            let some = || values.iter().filter(|v| !matches!(v, CellValue::Null)).cloned();
            if let (Some(a), Some(b)) = (some().min_by(cmp), some().max_by(cmp)) {
                values.retain(|v| cmp(v, &a).is_ne() && cmp(v, &b).is_ne());
                values.extend([a, b]);
            }
        }
        let n = values.len();
        let (mut s, col) = table(&values, culture);
        // the codes some row holds, in order; the two orders sort them stably
        let held = |keep: &dyn Fn(usize) -> bool| {
            let mut codes: Vec<u32> = col
                .codes
                .iter()
                .enumerate()
                .filter(|(r, _)| keep(*r))
                .map(|(_, c)| *c)
                .collect();
            codes.sort_unstable();
            codes.dedup();
            codes
        };
        let cell = |c: u32| col.values.get(c as usize).cloned().unwrap_or(CellValue::Null);
        // (a query writes the numbers JSON has no form for as texts)
        let shown = |c: Option<u32>| match c.map(cell) {
            Some(CellValue::Real(x)) if x.is_nan() => json!("NaN"),
            Some(CellValue::Real(x)) if x.is_infinite() => {
                json!(if x > 0.0 { "Infinity" } else { "-Infinity" })
            }
            // (and a day with its time)
            c => match c.map_or(Value::Null, |c| cell_json(&c)) {
                Value::String(d) if kind == 3 && !d.contains('T') => json!(format!("{d}T00:00:00")),
                v => v,
            },
        };
        let stored = |mut codes: Vec<u32>| {
            codes.retain(|c| !matches!(cell(*c), CellValue::Null));
            codes.sort_by(|a, b| compare(lang, &Out::Cell(cell(*a)), &Out::Cell(cell(*b))));
            // (NaN is the greatest for `MIN` and `MAX`: Power BI Desktop 2.161.851.0, 2026-12-29)
            codes.sort_by_key(|c| matches!(cell(*c), CellValue::Real(x) if x.is_nan()));
            codes
        };
        let dax = |mut codes: Vec<u32>| {
            codes.sort_by(|a, b| sort_cmp(lang, &V::of_cell(&cell(*a)), &V::of_cell(&cell(*b))));
            codes
        };
        let label = format!("case {case}: {n} rows of kind {kind}");
        for storage in [true, false] {
            // asked again and again: found among the values, then from the ranks
            for round in 0..12 {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let all = stored(held(&|_| true));
                agree(
                    &one(&mut s, "MIN(T[C])", storage),
                    &shown(all.first().copied()),
                    &format!("{label} {round}"),
                );
                agree(
                    &one(&mut s, "MAX(T[C])", storage),
                    &shown(all.last().copied()),
                    &format!("{label} {round}"),
                );
            }
            let some = stored(held(&|r| r % 3 == 1));
            let of = |f: &str| format!("CALCULATE({f}(T[C]), T[G] = 1)");
            agree(
                &one(&mut s, &of("MIN"), storage),
                &shown(some.first().copied()),
                &label,
            );
            agree(
                &one(&mut s, &of("MAX"), storage),
                &shown(some.last().copied()),
                &label,
            );
            // every value, then those of the few rows with a number
            for (e, keep) in [
                ("1", &(|_| true) as &dyn Fn(usize) -> bool),
                ("CALCULATE(SUM(T[N]))", &|r| r % 97 == 5),
            ] {
                let order = dax(held(&|_| true));
                let good = held(keep);
                let hit = |c: &&u32| good.binary_search(c).is_ok();
                let first = one(&mut s, &format!("FIRSTNONBLANK(T[C], {e})"), storage);
                agree(
                    &first,
                    &shown(order.iter().find(hit).copied()),
                    &format!("{label} {e}"),
                );
                let last = one(&mut s, &format!("LASTNONBLANK(T[C], {e})"), storage);
                agree(
                    &last,
                    &shown(order.iter().rev().find(hit).copied()),
                    &format!("{label} {e}"),
                );
            }
            for take in [1usize, 3, 20, 700] {
                for desc in [false, true] {
                    let mut order = held(&|_| true);
                    let cmp = |a: &u32, b: &u32| {
                        let o = sort_cmp(lang, &V::of_cell(&cell(*a)), &V::of_cell(&cell(*b)));
                        if desc { o.reverse() } else { o }
                    };
                    order.sort_by(cmp);
                    if let Some(end) = order.get(take - 1).copied() {
                        order.retain(|c| cmp(c, &end) != Ordering::Greater);
                    }
                    let want = Value::Array(order.iter().map(|c| shown(Some(*c))).collect());
                    let dir = if desc { "DESC" } else { "ASC" };
                    let t = format!("TOPN({take}, VALUES(T[C]), T[C], {dir})");
                    agree(
                        &Value::Array(list(&mut s, &t, storage)),
                        &want,
                        &format!("{label}: {t}"),
                    );
                    let t = format!("TOPN({take}, SUMMARIZECOLUMNS(T[C], \"n\", COUNTROWS(T)), T[C], {dir})");
                    agree(
                        &Value::Array(list(&mut s, &t, storage)),
                        &want,
                        &format!("{label}: {t}"),
                    );
                }
            }
        }
    }
}

#[test]
fn values_given_by_turns_are_those_of_a_whole_sort() {
    for case in 0..60u64 {
        let lang = TextOrder::for_culture([None, Some("fr-FR"), Some("tr-TR")][(case % 3) as usize]);
        let seed = splitmix(case ^ 0x7E57);
        let n = [0usize, 3, 40, 900, 3_000][(case % 5) as usize];
        let values: Vec<V> = (0..n)
            .map(|r| V::of_cell(&value(case % 7, splitmix(seed ^ (r as u64) << 9))))
            .collect();
        for last in [false, true] {
            let order = InOrder::new(lang, n, last, |i| values[i].clone());
            let mut got = Vec::new();
            loop {
                let turn = order.next(got.len());
                if turn.is_empty() {
                    break;
                }
                got.extend(turn);
            }
            let mut want: Vec<usize> = (0..n).collect();
            want.sort_by(|a, b| sort_cmp(lang, &values[*a], &values[*b]));
            if last {
                want.reverse();
            }
            assert_eq!(got, want, "case {case}, last {last}");
        }
    }
}

#[test]
fn the_first_keys_are_those_of_a_whole_sort_with_their_ties() {
    let (mut left, mut all) = (0usize, 0usize);
    let mut cut = 0;
    for case in 0..400u64 {
        let seed = splitmix(case);
        let n = [0, 31, 33, 500, 4_000][(case % 5) as usize];
        let keys = [1, 5, 300, u64::MAX][(seed % 4) as usize];
        let take = (seed >> 8) as usize % 30;
        let key = |i: usize| splitmix(seed ^ i as u64) % keys;
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|i| key(*i));
        let ties: Vec<bool> = (0..n)
            .map(|i| i > 0 && key(order[i]) == key(order[i - 1]))
            .collect();
        let as_codes: Vec<u32> = order.iter().map(|i| *i as u32).collect();
        assert_eq!(sort::ordered(n, key, u64::cmp), as_codes, "case {case}");
        assert_eq!(
            sort::ties(&as_codes, |i, _| key(i), u64::cmp),
            ties,
            "case {case}"
        );
        let made = std::sync::atomic::AtomicUsize::new(0);
        let counted = |i: usize| {
            made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            key(i)
        };
        let Some(got) = sort::first(n, take, counted, u64::cmp) else {
            continue;
        };
        cut += 1;
        // (only the part with all the first keys may have left out one tied with the last)
        let made = made.into_inner();
        assert!(
            keys < u64::MAX || n < 500 || made < 2 * n,
            "case {case}: {made} keys made for {n}"
        );
        let end = key(order[take - 1]);
        let want: Vec<usize> = (0..n).filter(|i| key(*i) <= end).collect();
        assert_eq!(got, want, "case {case}: the first {take} of {n}");
        // (most positions told to come after another without their key)
        let made = std::sync::atomic::AtomicUsize::new(0);
        let counted = |i: usize| {
            made.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            key(i)
        };
        let after = |i: usize, last: &u64| key(i) > *last;
        let got = sort::first_by(n, take, take * 4, (counted, u64::cmp), (key, after));
        assert_eq!(got, Some(want), "case {case}: the first {take} of {n}");
        left += n.saturating_sub(made.into_inner());
        all += n;
    }
    assert!(left > all / 4, "{left} keys of {all} not made");
    assert!(cut > 50, "{cut} cases cut short");
}

/// Keys few beside the threads are read by fewer of them: the first ones are found on any number of
/// threads as on one, never left to a sort of all.
#[test]
fn the_first_of_few_keys_are_found_on_any_number_of_threads() {
    for n in [100, 400, 1_500] {
        let found = |threads: usize| {
            bicraft_scan::set_threads(Some(threads));
            let got = sort::first(n, n / 5, |i| splitmix(i as u64), u64::cmp);
            bicraft_scan::set_threads(None);
            got.expect("no whole sort")
        };
        let alone = found(1);
        for threads in [2, 4, 16, 64] {
            assert_eq!(found(threads), alone, "{n} keys, {threads} threads");
        }
    }
}

/// The ends of a column found once stay with it when the caches are cleared, as its ranks do, and
/// finding them ranks nothing.
#[test]
fn the_ends_of_a_column_are_kept_without_its_ranks() {
    let values: Vec<CellValue> = (0..400).map(|r| value(0, splitmix(r))).collect();
    let (mut s, _) = table(&values, "en-US");
    let kept = |s: &Session| {
        let st = s.preview.lock();
        let (_, t) = st.literal.values().next().unwrap();
        let d = t.as_ref().ok().unwrap().columns["c"].derived.get();
        assert!(d.ranks.get().is_none());
        (d.ends.0.get().is_some(), d.ends.1.get().is_some())
    };
    let first = one(&mut s, "MIN(T[C])", true);
    assert_eq!(kept(&s), (true, false));
    s.execute("dax.clear_cache", &json!({})).unwrap();
    assert_eq!(kept(&s), (true, false));
    assert_eq!(one(&mut s, "MIN(T[C])", true), first);
}

/// The first and last values of some rows come from the values those rows hold: a column is ranked
/// once enough of them were asked for, not by the first.
#[test]
fn the_ends_of_some_rows_rank_nothing_at_first() {
    let values: Vec<CellValue> = (0..2_000).map(|r| value(0, splitmix(r))).collect();
    let (mut s, _) = table(&values, "en-US");
    let ranked = |s: &Session| {
        let st = s.preview.lock();
        let (_, t) = st.literal.values().next().unwrap();
        let d = &t.as_ref().ok().unwrap().columns["c"];
        d.derived.get().ranks.get().is_some()
    };
    for storage in [true, false] {
        let first = one(&mut s, "CALCULATE(MIN(T[C]), T[N] > 0)", storage);
        assert!(first.is_string() && !ranked(&s), "storage {storage}: {first}");
    }
    let asked = |s: &mut Session| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        one(s, "CALCULATE(MAX(T[C]), T[G] = 1)", true)
    };
    let first = asked(&mut s);
    assert!(!ranked(&s));
    for _ in 0..20 {
        assert_eq!(asked(&mut s), first);
    }
    assert!(ranked(&s));
}

/// The first and last values of few rows by group: those of the evaluator without the storage
/// engine, and the column is not ranked for them.
#[test]
fn the_ends_of_few_rows_by_group_rank_those_rows_alone() {
    for case in 0..7u64 {
        let culture = ["en-US", "fr-FR", "tr-TR"][(case % 3) as usize];
        let values: Vec<CellValue> = (0..3_000)
            .map(|r| value(case, splitmix(r ^ (case << 20))))
            .collect();
        let (mut s, _) = table(&values, culture);
        let ends = "\"lo\", MIN(T[C]), \"hi\", MAX(T[C])";
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(T[G], TREATAS({{5, 102, 199}}, T[N]), {ends}) ORDER BY T[G]"),
            // the total folds the groups
            format!(
                "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(T[G], \"all\"), FILTER(ALL(T[N]), T[N] > 1500), {ends}) \
                 ORDER BY [all], T[G]"
            ),
        ] {
            let got = evaluate(&mut s, &q, true).unwrap_or_else(|e| panic!("{q}: {e}"));
            let ranked = {
                let st = s.preview.lock();
                let (_, t) = st.literal.values().next().unwrap();
                t.as_ref().ok().unwrap().columns["c"]
                    .derived
                    .get()
                    .ranks
                    .get()
                    .is_some()
            };
            let want = evaluate(&mut s, &q, false).unwrap();
            agree(&got["results"], &want["results"], &format!("case {case}: {q}"));
            if case == 0 {
                assert!(!ranked, "{q}");
            }
        }
    }
}

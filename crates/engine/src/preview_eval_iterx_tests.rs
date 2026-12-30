//! Row iterators as the items of a grouping (`preview_eval_iterx.rs`): random queries over a
//! random snowflake (unknown and blank keys, blank values, Currency and whole numbers, a chain of
//! many-to-one relationships, an inactive relationship), each run with the reference evaluator
//! and with the storage engine, cold and warm, which must agree; the paths taken are counted so
//! that a silent fall back to the cells one by one shows.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::storage::blocks::blocks_hits;
use super::storage::blocks::vectors::{set_vectors_off, vector_hits};
use super::storage::cells::set_cells_off;
use super::storage::iterx::{iterx_hits, kept_columns, numbered_hits, set_tally_few};
use super::storage_tests::{evaluate, same};
use crate::Session;

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = splitmix(self.0);
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len() as u64) as usize]
    }
}

fn col(values: Vec<CellValue>) -> ColData {
    ColData::from_stored(values).unwrap()
}

fn packed(values: Vec<CellValue>, seg: usize) -> ColData {
    let c = col(values);
    ColData {
        codes: Codes::pack(&c, seg),
        ..c
    }
}

/// `F` (`rows` rows) → `D` (products, with unknown keys) → `G` (groups, a chain), `F` → `S`
/// (stores), and an inactive `F[Alt]` → `S[SKey]`. `big`: Currency values near the top of the
/// range (overflows).
fn snowflake(seed: u64, rows: u64, big: bool) -> Session {
    let mut r = Rng(seed);
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Snow", "culture": "en-US"}))];
    let tables: [(&str, &[(&str, &str)]); 4] = [
        ("G", &[("GKey", "int64"), ("Taux", "int64"), ("GName", "string")]),
        (
            "D",
            &[
                ("DKey", "int64"),
                ("DName", "string"),
                ("GKey", "int64"),
                ("Prix", "decimal"),
                ("Poids", "int64"),
            ],
        ),
        ("S", &[("SKey", "int64"), ("Region", "string")]),
        (
            "F",
            &[
                ("DKey", "int64"),
                ("SKey", "int64"),
                ("Alt", "int64"),
                ("Qty", "int64"),
                ("Amt", "decimal"),
                ("Real", "double"),
            ],
        ),
    ];
    for (t, cols) in tables {
        steps.push((
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ));
        for (c, ty) in cols {
            steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
        }
    }
    for (from, to, active) in [
        ("F[DKey]", "D[DKey]", true),
        ("D[GKey]", "G[GKey]", true),
        ("F[SKey]", "S[SKey]", true),
        ("F[Alt]", "S[SKey]", false),
    ] {
        steps.push((
            "relationship.add",
            json!({"from": from, "to": to, "active": active}),
        ));
    }
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let groups = 2 + r.below(5);
    let products = 5 + r.below(60);
    let stores = 2 + r.below(8);
    let mut g: [Vec<CellValue>; 3] = Default::default();
    for k in 1..=groups {
        g[0].push(CellValue::Int(k as i64));
        g[1].push(if r.below(5) == 0 {
            CellValue::Null
        } else {
            CellValue::Int(r.below(7) as i64 - 2)
        });
        g[2].push(CellValue::Text(format!("G{}", r.below(3))));
    }
    let mut d: [Vec<CellValue>; 5] = Default::default();
    for k in 1..=products {
        d[0].push(CellValue::Int(k as i64));
        d[1].push(CellValue::Text(format!("P{}", r.below(products))));
        // some products in no group, or an unknown one
        d[2].push(match r.below(10) {
            0 => CellValue::Null,
            1 => CellValue::Int(99),
            _ => CellValue::Int(1 + r.below(groups) as i64),
        });
        d[3].push(match r.below(8) {
            0 => CellValue::Null,
            _ if big => CellValue::Decimal(9_000_000_000_000_000_000 - r.below(1000) as i64),
            _ => CellValue::Decimal(r.below(2_000_000) as i64 - 500_000),
        });
        d[4].push(if r.below(6) == 0 {
            CellValue::Null
        } else {
            CellValue::Int(r.below(20) as i64 - 5)
        });
    }
    let mut sv: [Vec<CellValue>; 2] = Default::default();
    for k in 1..=stores {
        sv[0].push(CellValue::Int(k as i64));
        sv[1].push(CellValue::Text(format!("R{}", r.below(3))));
    }
    let seg = [64usize, 1000, 65_536][r.below(3) as usize];
    let mut f: [Vec<CellValue>; 6] = Default::default();
    for _ in 0..rows {
        f[0].push(match r.below(20) {
            0 => CellValue::Null,
            1 => CellValue::Int(1000 + r.below(3) as i64),
            _ => CellValue::Int(1 + r.below(products) as i64),
        });
        f[1].push(CellValue::Int(1 + r.below(stores) as i64));
        f[2].push(CellValue::Int(1 + r.below(stores + 1) as i64));
        f[3].push(if r.below(12) == 0 {
            CellValue::Null
        } else {
            CellValue::Int(r.below(12) as i64 - 2)
        });
        f[4].push(match r.below(10) {
            0 => CellValue::Null,
            _ if big => CellValue::Decimal(9_000_000_000_000_000_000 - r.below(1000) as i64),
            _ => CellValue::Decimal(r.below(500) as i64 * 100 - 10_000),
        });
        f[5].push(if r.below(9) == 0 {
            CellValue::Null
        } else {
            CellValue::Real((r.below(1000) as f64) / 8.0 - 20.0)
        });
    }
    let [a, b, c] = g;
    super::super::inject_table(
        &s,
        "G",
        groups as usize,
        vec![
            ("GKey".into(), col(a)),
            ("Taux".into(), col(b)),
            ("GName".into(), col(c)),
        ],
    );
    let [a, b, c, dd, e] = d;
    super::super::inject_table(
        &s,
        "D",
        products as usize,
        vec![
            ("DKey".into(), col(a)),
            ("DName".into(), col(b)),
            ("GKey".into(), col(c)),
            ("Prix".into(), col(dd)),
            ("Poids".into(), col(e)),
        ],
    );
    let [a, b] = sv;
    super::super::inject_table(
        &s,
        "S",
        stores as usize,
        vec![("SKey".into(), col(a)), ("Region".into(), col(b))],
    );
    let [a, b, c, dd, e, ff] = f;
    super::super::inject_table(
        &s,
        "F",
        rows as usize,
        vec![
            ("DKey".into(), packed(a, seg)),
            ("SKey".into(), packed(b, seg)),
            ("Alt".into(), packed(c, seg)),
            ("Qty".into(), packed(dd, seg)),
            ("Amt".into(), packed(e, seg)),
            ("Real".into(), packed(ff, seg)),
        ],
    );
    s
}

const GROUPS: &[&str] = &[
    "D[DName]",
    "D[DKey]",
    "G[GName]",
    "G[Taux]",
    "S[Region]",
    "F[Qty]",
    "F[SKey]",
];

const BODIES: &[&str] = &[
    "F[Qty] * RELATED(D[Prix])",
    "RELATED(D[Prix]) * F[Qty]",
    "F[Qty] * RELATED(G[Taux])",
    "F[Amt] * RELATED(D[Poids])",
    "F[Qty] * RELATED(D[Poids]) * RELATED(G[Taux])",
    "RELATED(D[Prix]) * RELATED(G[Taux])",
    "RELATED(D[Prix])",
    "F[Amt]",
    "F[Qty]",
    "F[Qty] * F[Qty]",
    "F[Amt] * F[Qty]",
    "F[Real] * RELATED(D[Poids])",
    "F[Qty] * 1.5 + RELATED(D[Poids])",
    "IF(RELATED(G[GName]) = \"G1\", F[Amt])",
    "F[Amt] * RELATED(D[Prix])",
    "RELATED(S[Region]) & F[Qty]",
    "DIVIDE(F[Qty], RELATED(D[Poids]))",
    // (sums whose last digits follow the order of the rows)
    "F[Real] / 3 * RELATED(D[Poids])",
    "DIVIDE(F[Real], RELATED(D[Poids]) * 0.7)",
];

/// Sums and differences of exact products: all Currency, all whole numbers, then of both types
/// (a row with a blank amount is a whole number) and near misses of the path.
const SUMS: &[&str] = &[
    "F[Amt] - F[Qty] * RELATED(D[Prix])",
    "F[Qty] * (RELATED(D[Prix]) - F[Amt])",
    "-(F[Amt] - RELATED(D[Prix])) + F[Amt] * 2",
    "F[Qty] * 3 - F[Amt] * 0 * F[Qty] + F[Amt]",
    "F[Qty] * RELATED(D[Poids]) - F[Qty] * RELATED(G[Taux])",
    "F[Qty] - 2",
    "2 * (F[Qty] - RELATED(D[Poids])) - (F[Qty] - 1) * (RELATED(G[Taux]) + 3)",
    "RELATED(D[Poids]) + RELATED(G[Taux]) + F[Qty] - F[Qty]",
    "0 * F[Qty] + 0 * RELATED(D[Poids])",
    "F[Amt] - F[Qty]",
    "F[Amt] - 1",
    "F[Amt] * RELATED(D[Poids]) + F[Qty] * RELATED(G[Taux]) - 4",
    "F[Amt] - F[Qty] * 0.5",
    "F[Real] - F[Qty]",
    "F[Amt] - F[Amt] * RELATED(D[Prix])",
    "F[Amt] - F[Qty] / 2",
];

const ITERS: &[&str] = &["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"];

const FILTERS: &[&str] = &[
    "TREATAS({\"R0\", \"R2\"}, S[Region])",
    "FILTER(ALL(G[GName]), G[GName] <> \"G2\")",
    "KEEPFILTERS(FILTER(VALUES(F[Qty]), F[Qty] > 2))",
    "TREATAS({1, 2, 3}, D[DKey])",
];

const CALC_FILTERS: &[&str] = &[
    "F[Qty] > 3",
    "D[Poids] < 4",
    "S[Region] = \"R1\"",
    "G[Taux] >= 0",
    "F[Amt] > 0",
    "-1 < F[Qty]",
];

fn define(defs: &[String]) -> String {
    if defs.is_empty() {
        String::new()
    } else {
        format!("DEFINE {} ", defs.join(" "))
    }
}

fn random_query(r: &mut Rng) -> String {
    let mut args: Vec<String> = Vec::new();
    let mut defs: Vec<String> = Vec::new();
    let ng = r.below(3);
    let mut used = Vec::new();
    for _ in 0..ng {
        let g = r.pick(GROUPS);
        if !used.contains(&g) {
            used.push(g);
            args.push(g.to_string());
        }
    }
    if r.below(3) == 0 {
        args.push(r.pick(FILTERS).to_string());
    }
    let items = 1 + r.below(2);
    for i in 0..items {
        let f = r.pick(ITERS);
        let body = if r.below(2) == 0 {
            r.pick(BODIES)
        } else {
            r.pick(SUMS)
        };
        let src = if r.below(4) == 0 {
            format!("FILTER(F, F[Qty] >= {})", r.below(6))
        } else {
            "F".to_string()
        };
        let mut item = format!("{f}({src}, {body})");
        if r.below(4) == 0 {
            item = format!("CALCULATE({item}, {})", r.pick(CALC_FILTERS));
        }
        if r.below(5) == 0 {
            defs.push(format!("MEASURE F[M{i}] = {item}"));
            item = format!("[M{i}]");
        }
        args.push(format!("\"v{i}\", {item}"));
    }
    let mut q = format!("SUMMARIZECOLUMNS({})", args.join(", "));
    match r.below(6) {
        0 => q = format!("CALCULATETABLE({q}, USERELATIONSHIP(F[Alt], S[SKey]))"),
        1 => q = format!("CALCULATETABLE({q}, D[Poids] > 0)"),
        _ => {}
    }
    let order: Vec<&str> = used.clone();
    if order.is_empty() {
        format!("{}EVALUATE {q}", define(&defs))
    } else {
        format!("{}EVALUATE {q} ORDER BY {}", define(&defs), order.join(", "))
    }
}

/// Equal values, doubles to the last bit.
fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            x == y
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| close(a, b)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w)))
        }
        _ => a == b,
    }
}

/// The reference's answer, then the storage engine's cold and warm: all the same (errors too),
/// and the storage engine's answer without this path (the cells one by one): the same exactly.
fn check(s: &mut Session, q: &str) {
    let want = evaluate(s, q, false);
    if let Some(why) = super::batch::plan_differs(s, q, &want, 1e3) {
        panic!("{why}");
    }
    super::storage::iterx::set_iterx_off(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let before = evaluate(s, q, true);
    super::storage::iterx::set_iterx_off(false);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let cold = evaluate(s, q, true);
    let warm = evaluate(s, q, true);
    match (&before, &cold) {
        (Ok(a), Ok(b)) => assert!(a == b, "cells one by one / grouped: {q}\n{a}\n{b}"),
        (Err(_), Err(_)) => {}
        (a, b) => panic!("cells one by one / grouped: {q}\n{a:?}\n{b:?}"),
    }
    for (what, got) in [("cold", &cold), ("warm", &warm)] {
        match (&want, got) {
            (Ok(a), Ok(b)) => {
                if !close(a, b) {
                    let rows = |v: &Value| v["results"][0]["rows"].as_array().cloned().unwrap_or_default();
                    let (ra, rb) = (rows(a), rows(b));
                    let i = ra.iter().zip(&rb).position(|(x, y)| !close(x, y));
                    panic!(
                        "{what} {q}\nrows {} / {}, first difference: reference {:?}, storage {:?}",
                        ra.len(),
                        rb.len(),
                        i.and_then(|i| ra.get(i)),
                        i.and_then(|i| rb.get(i)),
                    );
                }
            }
            (Err(a), Err(b)) => assert_eq!(a, b, "{what} {q}"),
            (a, b) => panic!("{what} {q}\nreference {a:?}\nstorage {b:?}"),
        }
    }
}

#[test]
fn grouped_iterators_match_the_reference_evaluator() {
    let seed = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x5u64);
    let cases: u64 = bicraft_env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(160);
    let before = iterx_hits();
    let mut r = Rng(seed);
    let mut s = snowflake(seed, 2_000, false);
    for i in 0..cases {
        if i % 40 == 39 {
            s = snowflake(r.next(), 500 + r.below(3_000), false);
        }
        let q = random_query(&mut r);
        // (the combinations of each cell sorted, as when cells and combinations are too many)
        set_tally_few(i % 3 == 0);
        check(&mut s, &q);
    }
    set_tally_few(false);
    let after = iterx_hits();
    assert!(
        after.0 > before.0 && after.1 > before.1,
        "both grouped paths taken: {before:?} -> {after:?}"
    );
}

/// A snowflake whose facts are `rows`: a product (1 and 2 are of the group "repeated", 3 of "ordered"), and a
/// decimal number (NaN: a blank).
fn decimals(rows: &[(i64, f64)]) -> Session {
    let s = snowflake(1, 300, false);
    let ints = |v: &[i64]| col(v.iter().map(|x| CellValue::Int(*x)).collect());
    let texts = |v: &[&str]| col(v.iter().map(|x| CellValue::Text((*x).into())).collect());
    super::super::inject_table(
        &s,
        "G",
        2,
        vec![
            ("GKey".into(), ints(&[1, 2])),
            ("Taux".into(), ints(&[1, 1])),
            ("GName".into(), texts(&["repeated", "ordered"])),
        ],
    );
    super::super::inject_table(
        &s,
        "D",
        3,
        vec![
            ("DKey".into(), ints(&[1, 2, 3])),
            ("DName".into(), texts(&["P1", "P2", "P3"])),
            ("GKey".into(), ints(&[1, 1, 2])),
            ("Prix".into(), col(vec![CellValue::Decimal(10_000); 3])),
            ("Poids".into(), ints(&[1, 1, 1])),
        ],
    );
    let n = rows.len();
    let one = |v: i64| packed(vec![CellValue::Int(v); n], 64);
    super::super::inject_table(
        &s,
        "F",
        n,
        vec![
            (
                "DKey".into(),
                packed(rows.iter().map(|(d, _)| CellValue::Int(*d)).collect(), 64),
            ),
            ("SKey".into(), one(1)),
            ("Alt".into(), one(1)),
            ("Qty".into(), one(1)),
            ("Amt".into(), packed(vec![CellValue::Decimal(10_000); n], 64)),
            (
                "Real".into(),
                packed(
                    rows.iter()
                        .map(|(_, x)| {
                            if x.is_nan() {
                                CellValue::Null
                            } else {
                                CellValue::Real(*x)
                            }
                        })
                        .collect(),
                    64,
                ),
            ),
        ],
    );
    s
}

/// Decimals that take each other away: each cell adds its combinations, two products of one weight as one, without
/// losing a small number beside a large one.
#[test]
fn grouped_iterators_keep_what_is_small_beside_what_goes() {
    let (large, small) = (2f64.powi(100), 2f64.powi(-60));
    let mut rows = vec![
        // (the small number comes back by the other product once the ones are gone)
        (1, large),
        (1, small),
        (1, 1.0),
        (1, -1.0),
        (2, small),
        (1, -large),
        (3, large),
        (3, small),
        (3, 1.0),
        (3, -1.0),
        (3, -large),
    ];
    rows.resize(300, (3, 0.0));
    let mut s = decimals(&rows);
    let q =
        "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, F[Real] * RELATED(D[Poids]))) ORDER BY G[GName]";
    let before = iterx_hits();
    check(&mut s, q);
    assert!(iterx_hits().1 > before.1, "the weighted path taken");
}

/// Sums of doubles on vectors are exact, whichever thread adds a row: a small number beside a large one that goes, rows
/// later, is not lost.
#[test]
fn doubles_far_apart_add_up_on_vectors_whoever_adds_them() {
    let (large, small) = (2f64.powi(100), 2f64.powi(-60));
    // (many values, so that the combinations are not evaluated one by one)
    let mut rows: Vec<(i64, f64)> = (0..40_000).map(|i| (3, f64::from(i % 900))).collect();
    for (at, x) in [
        (0, large),
        (1, 1.0),
        (30_000, -1.0),
        (30_001, small),
        (30_002, -large),
    ] {
        rows[at] = (1, x);
    }
    let mut s = decimals(&rows);
    let q = "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, F[Real] * RELATED(D[Poids])), \
             \"y\", AVERAGEX(F, F[Real] * RELATED(D[Poids]))) ORDER BY G[GName]";
    let reference = evaluate(&mut s, q, false).unwrap();
    for threads in [1, 3] {
        let before = vector_hits();
        s.execute("dax.clear_cache", &json!({})).unwrap();
        bicraft_scan::set_threads(Some(threads));
        let got = evaluate(&mut s, q, true).unwrap();
        bicraft_scan::set_threads(None);
        assert_eq!(vector_hits(), before + 2);
        assert_eq!(got, reference, "{threads} threads");
    }
}

/// A column with nearly as many numbers as rows is read by row on vectors: its blanks, the rows a condition keeps, many
/// or few, and those of each cell are the evaluator's.
#[test]
fn numbers_read_by_row_on_vectors_are_the_columns() {
    let value = |i: i32| match i % 11 {
        3 => f64::NAN,
        _ => f64::from(i.wrapping_mul(7_919) % 100_003) / 7.0,
    };
    let rows: Vec<(i64, f64)> = (0..90_000).map(|i| (1 + i64::from(i % 3), value(i))).collect();
    let mut s = decimals(&rows);
    for body in [
        "SUMX(F, F[Real] / 3)",
        "AVERAGEX(F, F[Real] * 1.5)",
        "COUNTX(F, F[Real] * 2)",
        "SUMX(F, IF(F[Real] > 7000, F[Real], 1))",
        "SUMX(FILTER(F, F[Real] > 14100), F[Real] * F[DKey])",
        "SUMX(F, IF(ISBLANK(F[Real]), 0.1, 0))",
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", {body}) ORDER BY G[GName]");
        let reference = evaluate(&mut s, &q, false).unwrap();
        let before = vector_hits();
        let got = evaluate(&mut s, &q, true).unwrap();
        assert_eq!(got, reference, "{q}");
        assert!(vector_hits() > before, "on vectors: {q}");
    }
}

/// A condition on many values is computed with the rows, whether it keeps many of them or few.
#[test]
fn a_condition_on_many_values_is_computed_with_the_rows() {
    // (values enough to be judged with the rows, and a body of few to be evaluated once each)
    let rows: Vec<(i64, f64)> = (0..40_000i32)
        .map(|i| (1 + i64::from(i % 3), f64::from(i % 4_000)))
        .collect();
    let mut s = decimals(&rows);
    let q = |least: u32| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(FILTER(F, F[Real] > {least}), F[DKey] / 7)) ORDER BY G[GName]"
        )
    };
    for least in [900, 3_998] {
        let reference = evaluate(&mut s, &q(least), false).unwrap();
        let before = vector_hits();
        let got = evaluate(&mut s, &q(least), true).unwrap();
        assert_eq!(got, reference);
        assert!(vector_hits() > before, "over {least}");
    }
}

/// An iterator that adds one column in the rows a condition on another keeps aggregates it under that filter, when
/// the values judged are few beside the rows; the same as the evaluator, under slicers too.
#[test]
fn one_column_of_the_rows_a_condition_keeps_is_aggregated_under_it() {
    let rows: Vec<(i64, f64)> = (0..40_000i32)
        .map(|i| (1 + i64::from(i % 3), f64::from(i % 4_000)))
        .collect();
    let mut s = decimals(&rows);
    for f in ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"] {
        for holds in [
            "F[Real] > 900",
            "F[Real] >= 10 && F[Real] < 1200",
            "F[Real] > 9000",
        ] {
            for outer in ["", ", TREATAS({1, 2}, F[DKey])"] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS(G[GName]{outer}, \"x\", {f}(FILTER(F, {holds}), F[DKey]), \"n\", COUNTROWS(F)) \
                     ORDER BY G[GName]"
                );
                let reference = evaluate(&mut s, &q, false).unwrap();
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let before = kept_columns();
                assert_eq!(evaluate(&mut s, &q, true).unwrap(), reference, "{q}");
                assert!(kept_columns() > before, "{q}");
            }
        }
    }
}

/// The same iterators evaluated one cell at a time, as a visual on the canvas and `CALCULATE` do:
/// under the row context's filters, sets of values, `FILTER` arguments, `ALL`, another
/// relationship; divided, which a Currency and a double do not do alike.
#[test]
fn sums_of_products_match_the_reference_in_any_filter_context() {
    let _evaluator = crate::preview::by_evaluator();
    let seed = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x9u64);
    let cases: u64 = bicraft_env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(160);
    const MODIFIERS: &[&str] = &[
        "D[Poids] < 4",
        "F[Qty] IN {1, 2, 5}",
        "D[DKey] IN {1, 2, 3, 7}",
        "KEEPFILTERS(S[Region] = \"R1\")",
        "ALL(D)",
        "ALL(F)",
        "REMOVEFILTERS(S[Region])",
        "FILTER(ALL(F[Qty], F[SKey]), F[Qty] > F[SKey])",
        "FILTER(F, F[Amt] > RELATED(D[Prix]))",
        "USERELATIONSHIP(F[Alt], S[SKey])",
        "CROSSFILTER(F[DKey], D[DKey], NONE)",
        "CROSSFILTER(F[DKey], D[DKey], BOTH)",
        "F[Qty] > 100",
    ];
    let before = iterx_hits();
    let mut r = Rng(seed);
    let mut s = snowflake(seed, 1_500, false);
    for i in 0..cases {
        if i % 40 == 39 {
            s = snowflake(r.next(), 300 + r.below(2_000), false);
        }
        let f = r.pick(&["SUMX", "AVERAGEX", "SUMX", "COUNTX"]);
        let src = r.pick(&["F", "F", "FILTER(F, F[Qty] >= 3)", "FILTER(F, F[Amt] <= 100)"]);
        let body = if r.below(4) == 0 {
            r.pick(BODIES)
        } else {
            r.pick(SUMS)
        };
        let mut item = format!("{f}({src}, {body})");
        if r.below(3) == 0 {
            // a variable's whole number is a constant of the expression
            item = format!("VAR k = {} RETURN {f}({src}, k * ({body}))", r.below(5));
        }
        let mut args = vec![item];
        for _ in 0..r.below(3) {
            args.push(r.pick(MODIFIERS).to_string());
        }
        let mut item = format!("CALCULATE({})", args.join(", "));
        if r.below(3) == 0 {
            item = format!("({item}) / 7");
        }
        let g = r.pick(GROUPS);
        let q = match r.below(3) {
            0 => format!("EVALUATE ROW(\"x\", {item})"),
            1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"x\", {item}) ORDER BY {g}"),
            _ => format!(
                "DEFINE MEASURE F[M] = {item} EVALUATE SUMMARIZECOLUMNS({g}, \"m\", [M]) ORDER BY {g}"
            ),
        };
        check(&mut s, &q);
    }
    assert!(iterx_hits().2 > before.2, "the cells' path taken");
}

/// The sums kept from one query answer the next ones: never those of other terms, of other rows
/// of the table or of another grouping.
#[test]
fn kept_sums_of_products_are_those_of_the_same_terms_and_rows() {
    let mut s = snowflake(13, 2_000, false);
    let mut queries = Vec::new();
    for g in ["D[DKey]", "S[Region]", "G[GName]"] {
        for body in [
            "F[Amt] - F[Qty] * RELATED(D[Prix])",
            "F[Amt] + F[Qty] * RELATED(D[Prix])",
            "F[Amt] - 2 * F[Qty] * RELATED(D[Prix])",
            "F[Amt] - F[Qty] * RELATED(D[Prix]) * RELATED(D[Poids])",
        ] {
            for src in ["F", "FILTER(F, F[Qty] >= 2)", "FILTER(F, F[Qty] >= 5)"] {
                queries.push(format!(
                    "EVALUATE SUMMARIZECOLUMNS({g}, \"x\", SUMX({src}, {body})) ORDER BY {g}"
                ));
                queries.push(format!(
                    "EVALUATE ADDCOLUMNS(VALUES({g}), \"x\", CALCULATE(SUMX({src}, {body}), F[SKey] < 3)) ORDER BY {g}"
                ));
            }
        }
    }
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let kept: Vec<_> = queries.iter().map(|q| evaluate(&mut s, q, true)).collect();
    for (q, got) in queries.iter().zip(kept) {
        let want = evaluate(&mut s, q, false);
        assert_eq!(want.is_ok(), got.is_ok(), "{q}");
        assert!(close(&want.unwrap(), &got.unwrap()), "{q}");
    }
}

/// The shapes the module was written for, each checked to take its path.
#[test]
fn grouped_iterator_shapes_take_their_paths() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = snowflake(7, 3_000, false);
    let products = [
        "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", SUMX(F, F[Qty] * RELATED(D[Prix]))) ORDER BY D[DName]",
        "EVALUATE SUMMARIZECOLUMNS(G[GName], S[Region], \"a\", AVERAGEX(F, F[Qty] * RELATED(D[Prix])), \
         \"c\", COUNTX(F, RELATED(D[Poids]) * F[Qty])) ORDER BY G[GName], S[Region]",
        "EVALUATE SUMMARIZECOLUMNS(D[DKey], \"x\", SUMX(F, F[Qty] * RELATED(D[Poids]) * RELATED(G[Taux]))) ORDER BY D[DKey]",
        "EVALUATE SUMMARIZECOLUMNS(S[Region], TREATAS({\"G0\"}, G[GName]), \"x\", \
         SUMX(FILTER(F, F[Qty] > 3), F[Amt] * RELATED(D[Poids]))) ORDER BY S[Region]",
        "DEFINE MEASURE F[M] = SUMX(F, F[Qty] * RELATED(D[Prix])) \
         EVALUATE SUMMARIZECOLUMNS(D[DName], \"m\", [M]) ORDER BY D[DName]",
        "EVALUATE SUMMARIZECOLUMNS(G[Taux], \"x\", SUMX(F, RELATED(D[Prix]))) ORDER BY G[Taux]",
        "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", CALCULATE(SUMX(F, F[Qty] * RELATED(D[Prix])), F[Qty] > 3, S[Region] = \"R1\")) ORDER BY D[DName]",
        "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", SUMX(F, F[Amt] - F[Qty] * RELATED(D[Prix]))) ORDER BY D[DName]",
        "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", SUMX(F, F[Qty] * (RELATED(D[Poids]) - 1) + 3)) ORDER BY S[Region]",
        // (a constant is in every row: the rows with a value are all the rows)
        "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", AVERAGEX(F, F[Qty] * RELATED(D[Poids]) - 3)) ORDER BY S[Region]",
    ];
    for q in products {
        let before = iterx_hits();
        check(&mut s, q);
        assert!(iterx_hits().0 > before.0, "exact products path: {q}");
    }
    let weighted = [
        "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", MAXX(F, F[Qty] * RELATED(D[Prix]))) ORDER BY D[DName]",
        "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", SUMX(F, F[Real] * RELATED(D[Poids])), \
         \"y\", MINX(F, F[Qty] * 1.5 + RELATED(D[Poids]))) ORDER BY S[Region]",
        "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, IF(RELATED(G[GName]) = \"G1\", F[Amt]))) ORDER BY G[GName]",
        // (few enough for the rows)
        "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", SUMX(F, F[Qty] / 7)) ORDER BY S[Region]",
    ];
    let mut numbered = 0;
    for q in weighted {
        let before = (iterx_hits().1, blocks_hits().1);
        check(&mut s, q);
        // (by blocks when the combinations of values are many beside the rows)
        let after = (iterx_hits().1, blocks_hits().1);
        assert!(after.0 > before.0 || after.1 > before.1, "weighted path: {q}");
        // (too many to count in one table: numbered, or by blocks as above)
        let before = (numbered_hits(), blocks_hits().1);
        // (what vectors compute is no tally)
        set_vectors_off(true);
        set_tally_few(true);
        check(&mut s, q);
        set_tally_few(false);
        set_vectors_off(false);
        numbered += usize::from(numbered_hits() > before.0);
        assert!(
            numbered_hits() > before.0 || blocks_hits().1 > before.1,
            "numbered combinations: {q}"
        );
    }
    assert!(numbered > 0, "no combinations were numbered");
    // one cell at a time: the first scans, the others read it (the rows of `ADDCOLUMNS` are one
    // grouping otherwise, `preview_eval_over.rs`)
    set_cells_off(true);
    let cells = [
        "EVALUATE ADDCOLUMNS(VALUES(D[DName]), \"x\", CALCULATE(SUMX(F, F[Amt] - F[Qty] * RELATED(D[Prix])))) ORDER BY D[DName]",
        "EVALUATE ROW(\"x\", CALCULATE(SUMX(FILTER(F, F[Qty] > 3), F[Amt] - F[Qty] * RELATED(D[Prix])), S[Region] = \"R1\"))",
        "EVALUATE ROW(\"x\", SUMX(F, F[Amt] - F[Qty] * RELATED(D[Prix])))",
        "EVALUATE ADDCOLUMNS(VALUES(S[Region]), \"x\", CALCULATE(SUMX(F, F[Amt] - F[Qty] * RELATED(D[Prix])), \
         USERELATIONSHIP(F[Alt], S[SKey]))) ORDER BY S[Region]",
    ];
    for q in cells {
        let before = iterx_hits();
        check(&mut s, q);
        assert!(iterx_hits().2 > before.2, "one cell's sums of products: {q}");
    }
    set_cells_off(false);
    // a relationship override: the cells one by one
    let q = "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(S[Region], \"x\", SUMX(F, F[Qty] * RELATED(D[Prix]))), \
             USERELATIONSHIP(F[Alt], S[SKey])) ORDER BY S[Region]";
    let before = iterx_hits();
    check(&mut s, q);
    let after = iterx_hits();
    assert_eq!(
        (after.0, after.1),
        (before.0, before.1),
        "USERELATIONSHIP falls back"
    );
    // a CALCULATE filter on a grouping column's table: not from here (`preview_eval_cells.rs`)
    let q = "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", CALCULATE(SUMX(F, F[Qty] * RELATED(D[Prix])), D[Poids] > 2)) ORDER BY D[DName]";
    let before = iterx_hits();
    super::storage::cells::set_cells_off(true);
    check(&mut s, q);
    super::storage::cells::set_cells_off(false);
    let after = iterx_hits();
    assert_eq!(
        (after.0, after.1),
        (before.0, before.1),
        "a filter on the grouping's table falls back"
    );
}

/// Currency products and sums near the top of the range: the reference's overflow errors (or
/// values) exactly, through the fall back.
#[test]
fn grouped_iterators_overflow_as_the_reference() {
    for seed in 0..4 {
        let mut s = snowflake(seed, 400, true);
        for q in [
            "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", SUMX(F, F[Qty] * RELATED(D[Prix]))) ORDER BY D[DName]",
            "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", SUMX(F, F[Amt])) ORDER BY S[Region]",
            "EVALUATE SUMMARIZECOLUMNS(S[Region], \"x\", AVERAGEX(F, F[Amt] * RELATED(D[Poids]))) ORDER BY S[Region]",
            "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, RELATED(D[Prix]))) ORDER BY G[GName]",
            "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, F[Amt] - RELATED(D[Prix]))) ORDER BY G[GName]",
            "EVALUATE SUMMARIZECOLUMNS(G[GName], \"x\", SUMX(F, 0 * (F[Amt] + RELATED(D[Prix])))) ORDER BY G[GName]",
            "EVALUATE ROW(\"x\", SUMX(F, F[Amt] - F[Amt] - RELATED(D[Prix])))",
        ] {
            check(&mut s, q);
        }
    }
}

/// The grouped scans the path reads are cached: new data, a model edit and `dax.clear_cache`
/// The grouped scans the path reads are cached: new data in the dimension, `dax.clear_cache`
/// and a relationship edit all give fresh results.
#[test]
fn grouped_iterators_follow_new_data_and_model_edits() {
    let q =
        "EVALUATE SUMMARIZECOLUMNS(D[DName], \"x\", SUMX(F, F[Qty] * RELATED(D[Prix]))) ORDER BY D[DName]";
    let mut s = snowflake(11, 2_000, false);
    check(&mut s, q);
    let first = evaluate(&mut s, q, true).unwrap();
    // new products and prices in the same session (cached scans and lookup tables kept so far)
    let reprice = |s: &Session, step: i64| {
        let keys = 1..=200i64;
        super::super::inject_table(
            s,
            "D",
            200,
            vec![
                ("DKey".into(), col(keys.clone().map(CellValue::Int).collect())),
                (
                    "DName".into(),
                    col(keys
                        .clone()
                        .map(|k| CellValue::Text(format!("N{}", k % 7)))
                        .collect()),
                ),
                (
                    "GKey".into(),
                    col(keys.clone().map(|_| CellValue::Int(1)).collect()),
                ),
                (
                    "Prix".into(),
                    col(keys.clone().map(|k| CellValue::Decimal(k * step)).collect()),
                ),
                ("Poids".into(), col(keys.map(|_| CellValue::Int(1)).collect())),
            ],
        );
    };
    reprice(&s, 100);
    let second = evaluate(&mut s, q, true).unwrap();
    check(&mut s, q);
    assert!(!same(&first, &second), "new data, new answer");
    reprice(&s, 300);
    let third = evaluate(&mut s, q, true).unwrap();
    check(&mut s, q);
    assert!(!same(&second, &third), "new prices, new answer");
    // a cleared cache, then a relationship made inactive: RELATED no longer resolves
    s.execute("dax.clear_cache", &json!({})).unwrap();
    assert!(same(&evaluate(&mut s, q, true).unwrap(), &third));
    s.execute(
        "relationship.set",
        &json!({"from": "F[DKey]", "to": "D[DKey]", "active": false}),
    )
    .unwrap();
    check(&mut s, q);
}

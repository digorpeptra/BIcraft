//! Distinct counts and counted combinations of columns against the general evaluator, over random
//! models: `COUNTROWS(SUMMARIZE(…))` over one to three columns of the facts and of the tables they are
//! related to, `DISTINCTCOUNT` and `COUNTROWS(VALUES(…))`, by columns of any table, under filters,
//! conditions, roles and with subtotals. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::onecell::conditions_left;
use super::same_tests::{agree, random, session, shown, var, view};
use super::storage::combined::{combined_counts, set_bitmap_bytes};

use super::storage::set_dense_distinct_limit;
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;

const PER_MODEL: u64 = 12;

const FACTS: &[&str] = &[
    "Sales[Prod]",
    "Sales[Date]",
    "Sales[Ship]",
    "Sales[Qty]",
    "Sales[Amount]",
    "Sales[Tag]",
    "Sales[Paid]",
];
const RELATED: &[&str] = &[
    "Prod[Id]",
    "Prod[Name]",
    "Prod[Cat]",
    "Prod[Price]",
    "Cat[Key]",
    "Cat[Name]",
    "Cat[Rank]",
    "Cal[Date]",
    "Cal[Month]",
    "Cal[Year]",
];

fn column(r: &mut Rng) -> &'static str {
    let from = if r.chance(50) { FACTS } else { RELATED };
    r.pick::<&str>(from)
}

/// `n` columns, each once.
fn columns(r: &mut Rng, n: u64) -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    while (out.len() as u64) < n {
        let c = column(r);
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

fn count(r: &mut Rng) -> String {
    let c = match r.below(8) {
        // (a table with a virtual blank row where sales have products it lacks)
        2 => {
            let own = ["Prod[Id]", "Prod[Name]", "Prod[Cat]", "Prod[Price]", "Cat[Name]"];
            let from = r.below(4) as usize;
            let n = 1 + r.below(2) as usize;
            format!(
                "COUNTROWS(SUMMARIZE(Prod, {}))",
                own[from..(from + n).min(5)].join(", ")
            )
        }
        3 => format!(
            "COUNTROWS({}({}))",
            r.pick(&["VALUES", "DISTINCT"]),
            r.pick(RELATED)
        ),
        0 => format!("DISTINCTCOUNT({})", r.pick(FACTS)),
        1 => format!("COUNTROWS(VALUES({}))", column(r)),
        _ => {
            let n = 1 + r.below(3);
            format!("COUNTROWS(SUMMARIZE(Sales, {}))", columns(r, n).join(", "))
        }
    };
    let condition = match r.below(12) {
        0 => "Sales[Qty] > 1",
        1 => "Cal[Month] <= 4",
        2 => "ALL(Prod)",
        3 => "Prod[Price] > 0",
        4 => "USERELATIONSHIP(Sales[Ship], Cal[Date])",
        5 => "Sales",
        _ => return c,
    };
    format!("CALCULATE({c}, {condition})")
}

fn question(r: &mut Rng) -> String {
    let n = r.below(3);
    let by = columns(r, n);
    let mut parts: Vec<String> = match (by.is_empty(), r.chance(35)) {
        (false, true) => {
            let levels = by.iter().enumerate().map(|(i, c)| format!("{c}, \"s{i}\""));
            vec![format!(
                "ROLLUPADDISSUBTOTAL({})",
                levels.collect::<Vec<_>>().join(", ")
            )]
        }
        _ => by.iter().map(|c| (*c).to_string()).collect(),
    };
    if r.chance(35) {
        let filter = *r.pick(&[
            "TREATAS({1, 2, 3}, Cal[Month])",
            "FILTER(ALL(Sales[Qty]), Sales[Qty] <> 2)",
            "FILTER(ALL(Prod[Name]), Prod[Name] <> \"ab\")",
        ]);
        parts.push(filter.to_string());
    }
    for i in 0..1 + r.below(3) {
        parts.push(format!("\"v{i}\", {}", count(r)));
    }
    format!("EVALUATE SUMMARIZECOLUMNS({})", parts.join(", "))
}

#[test]
fn counted_combinations_are_those_the_general_evaluator_lists() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 180);
    let start = var("BICRAFT_FUZZ_SEED", 0x0D15_71C7);
    let counted = combined_counts();
    let mut failures: Vec<String> = Vec::new();
    let mut refused = 0;
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = random(&mut r);
        let mut s = session(&d);
        for k in 0..PER_MODEL {
            let q = question(&mut r);
            view(&mut s, &d, !d.roles.is_empty() && k % 3 != 0);
            let want = evaluate(&mut s, &q, false);
            refused += u64::from(want.is_err());
            failures.extend(super::batch::plan_differs(&s, &q, &want, 0.0));
            // bitmaps, and the rows' combinations told apart
            for bytes in [None, Some(0)] {
                set_bitmap_bytes(bytes);
                set_dense_distinct_limit(bytes.unwrap_or(64 << 20));
                s.execute("dax.clear_cache", &serde_json::json!({}))
                    .expect("cleared");
                let got = evaluate(&mut s, &q, true);
                set_bitmap_bytes(None);
                set_dense_distinct_limit(64 << 20);
                if !agree(&want, &got, false, 0.0) {
                    let (want, got) = (shown(&want), shown(&got));
                    failures.push(format!("seed {seed} question {k} {bytes:?}: {q}\n{want}\n{got}"));
                }
            }
        }
        if failures.len() > 3 {
            break;
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    assert!(refused * 5 < cases, "{refused} refused");
    assert!(combined_counts() > counted);
}

/// The condition of a measure is left to the scan of a distinct count while every cell has the same
/// one; once another is asked for, one scan grouped by its column serves them all. Same answers.
#[test]
fn a_condition_every_cell_shares_is_no_grouping_of_a_distinct_count() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(0x0D15_71C8);
    let count = |qty: u32| format!("CALCULATE(DISTINCTCOUNT(Sales[Date]), Sales[Qty] = {qty})");
    let (one, four) = (vec![count(1)], vec![count(1), count(2), count(3), count(1)]);
    let mut left = [0usize; 2];
    for _ in 0..8 {
        let d = random(&mut r);
        let mut s = session(&d);
        for (n, values) in left.iter_mut().zip([&one, &four]) {
            let named = values.iter().enumerate().map(|(i, v)| format!("\"v{i}\", {v}"));
            let named: Vec<String> = named.collect();
            let q = format!("EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), {})", named.join(", "));
            let want = evaluate(&mut s, &q, false);
            s.execute("dax.clear_cache", &serde_json::json!({}))
                .expect("cleared");
            let before = conditions_left();
            let got = evaluate(&mut s, &q, true);
            assert!(
                agree(&want, &got, false, 0.0),
                "{q}\n{}\n{}",
                shown(&want),
                shown(&got)
            );
            *n += conditions_left() - before;
        }
    }
    let [one, four] = left;
    assert!(one > 0, "the condition was a grouping column");
    assert!(four < 4 * one, "{four} for four conditions, {one} for one");
}

/// The subtotals of a distinct count kept as lists are scans of their own where the lists hold nearly a value
/// a row, and are merged from them where they hold few. Same answers.
#[test]
fn long_lists_of_values_are_not_merged_for_a_subtotal() {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "Lists"}))
        .expect("a model");
    let rows = 6_000u64;
    let of = "SELECTCOLUMNS(GENERATESERIES(1, 6000), \"Own\", MOD([Value] * 7, 6000), \"Few\", MOD([Value], 5), \
              \"A\", MOD([Value], 7), \"B\", MOD([Value], 11))";
    s.execute("table.import", &serde_json::json!({"name": "T", "dax": of}))
        .expect("a table");
    let mut scanned = |c: &str| {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(T[A], \"s1\", T[B], \"s2\"), \"n\", DISTINCTCOUNT(T[{c}]))"
        );
        let want = evaluate(&mut s, &q, false);
        s.execute("dax.clear_cache", &serde_json::json!({}))
            .expect("cleared");
        set_dense_distinct_limit(0);
        let got = s.execute("dax.evaluate", &serde_json::json!({"query": q, "detail": true}));
        set_dense_distinct_limit(64 << 20);
        let read = got
            .as_ref()
            .ok()
            .and_then(|v| v["detail"]["rows_scanned"].as_u64());
        assert!(
            agree(&want, &got, false, 0.0),
            "{}\n{}",
            shown(&want),
            shown(&got)
        );
        read.unwrap_or_else(|| panic!("{got:?}")) / rows
    };
    let (many, few) = (scanned("Own"), scanned("Few"));
    assert!(many > few, "{many} scans for long lists, {few} for short ones");
}

/// A table grouped by one of its columns lists the values in the order its rows meet them, the blank
/// among them where the first blank row is.
#[test]
fn the_blank_is_listed_where_the_rows_first_meet_it() {
    let mut r = Rng(0x0D15_71C9);
    let mut apart: Vec<String> = Vec::new();
    for _ in 0..12 {
        let d = random(&mut r);
        let mut s = session(&d);
        for c in FACTS {
            for q in [
                format!("EVALUATE SUMMARIZE(Sales, {c})"),
                format!("EVALUATE SUMMARIZECOLUMNS({c}, \"n\", COUNTROWS(Sales))"),
                format!("EVALUATE TOPN(3, SUMMARIZECOLUMNS({c}, \"n\", COUNTROWS(Sales)), 1)"),
                format!("EVALUATE ADDCOLUMNS(VALUES({c}), \"n\", CALCULATE(COUNTROWS(Sales)))"),
            ] {
                let want = evaluate(&mut s, &q, false);
                let got = evaluate(&mut s, &q, true);
                if !agree(&want, &got, true, 0.0) {
                    apart.push(format!("{q}\n{}\n{}", shown(&want), shown(&got)));
                }
            }
        }
    }
    assert!(apart.is_empty(), "{} differ\n{}", apart.len(), apart.join("\n\n"));
}

/// Tables by columns whose combinations pass 32 bits in every half, then 64 bits: the workers number them,
/// no list is made row by row on one thread. Same answers, in the same order.
#[test]
fn combinations_of_many_columns_are_listed_without_a_row_by_row_pass() {
    let mut s = crate::Session::new();
    s.execute("model.new", &serde_json::json!({"name": "Wide"}))
        .expect("a model");
    let own = |c: u64| {
        format!(
            "\"C{c}\", IF(MOD([Value], {}) = 0, BLANK(), MOD([Value] * {}, 4999))",
            7 + c,
            2 * c + 3
        )
    };
    let columns: Vec<String> = (0..7).map(own).collect();
    let of = format!(
        "SELECTCOLUMNS(GENERATESERIES(1, 5000), {}, \"Few\", MOD([Value], 3))",
        columns.join(", ")
    );
    s.execute("table.import", &serde_json::json!({"name": "T", "dax": of}))
        .expect("a table");
    let listed = || super::LISTED_ROW_BY_ROW.with(std::cell::Cell::get);
    for n in [3, 5, 7] {
        let by: Vec<String> = (0..n).map(|c| format!("T[C{c}]")).collect();
        let by = by.join(", ");
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS({by}, \"n\", COUNTROWS(T))"),
            format!("EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{1}}, T[Few]), \"n\", SUM(T[C1]))"),
            format!(
                "EVALUATE TOPN(20, SUMMARIZECOLUMNS({by}, \"n\", COUNTROWS(T)), T[C0], ASC, T[C1], ASC, T[C2], ASC)"
            ),
        ] {
            let want = evaluate(&mut s, &q, false);
            s.execute("dax.clear_cache", &serde_json::json!({}))
                .expect("cleared");
            let before = listed();
            let got = evaluate(&mut s, &q, true);
            assert!(
                agree(&want, &got, true, 0.0),
                "{q}\n{}\n{}",
                shown(&want),
                shown(&got)
            );
            assert_eq!(listed(), before, "{q}");
        }
    }
}

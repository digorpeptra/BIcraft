//! What the plan by blocks was corrected in on 2026-12-31, each form drawn at random over models of several tables and compared with
//! the general evaluator: a share of all in the values of `SUMMARIZE` (G1158), one type for a column made in the question (G1057),
//! the rows of a variable under another relationship than where it is defined (G942), pairs of tables that a bridge relates (G986).
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others (`preview_eval_batch_tests.rs`).

use serde_json::json;

use super::super::same_tests::{Draw, several};
use super::run::single_hits;
use super::tests::{Family, by_blocks, compared, two_groups, value};
use crate::Session;

const FILTERS: &[&str] = &[
    "Cat[Rank] > 1",
    "NOT(ISBLANK(Prod[Name]))",
    "Cal[Month] IN {1, 2, 3, 7}",
    "Sales[Qty] > 1",
    "ISBLANK(Info[Grade])",
    "Team[Size] > 1",
];

/// A share of all in a value of `SUMMARIZE`, under a filter that the value sets, or under a row around it.
fn share_in_summarize(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let of = r
        .pick::<&str>(&["Prod", "Cat", "Cal", "Team", "Info"])
        .to_string();
    let frees = r.pick::<&str>(&["ALL", "REMOVEFILTERS", "ALL"]).to_string();
    let freed = match r.chance(30) {
        true => format!("{frees}({k})"),
        false => format!("{frees}({of})"),
    };
    let share = format!("DIVIDE({v}, CALCULATE({v}, {freed}))");
    let set = r.pick::<&str>(FILTERS).to_string();
    let define = format!("DEFINE MEASURE Sales[Of all] = {share}");
    match r.below(5) {
        0 => format!("EVALUATE SUMMARIZE(Sales, {g}, \"a\", CALCULATE({share}, {set}))"),
        1 => format!("EVALUATE SUMMARIZE(Sales, {g}, \"a\", CALCULATE({share}, KEEPFILTERS({set})))"),
        2 => format!(
            "{define} EVALUATE ADDCOLUMNS(VALUES({k}), \"a\", SUMX(SUMMARIZE(Sales, {g}, \"b\", [Of all]), [b]))"
        ),
        3 => format!(
            "{define} EVALUATE CALCULATETABLE(SUMMARIZE(Sales, {g}, \"a\", [Of all], \"b\", CALCULATE([Of all], {set})), {})",
            r.pick::<&str>(FILTERS)
        ),
        _ => format!("{define} EVALUATE SUMMARIZE(Sales, ROLLUP({g}), \"a\", SUMX(VALUES({k}), [Of all]))"),
    }
}

/// A column that a list, or `UNION`, gives numbers of several types.
fn one_type_for_a_column(r: &mut Draw) -> String {
    let number = |r: &mut Draw| {
        r.pick::<&str>(&[
            "2",
            "CURRENCY(3)",
            "2.5",
            "BLANK()",
            "SUM(Sales[Qty])",
            "SUM(Sales[Amount])",
            "SUM(Sales[Weight])",
            "COUNTROWS(Sales)",
        ])
        .to_string()
    };
    let g = r.group();
    let (a, b, c) = (number(r), number(r), number(r));
    let table = match r.below(4) {
        0 | 1 => format!("{{{a}, {b}, {c}}}"),
        2 => format!("SELECTCOLUMNS({{({a}, 1), ({b}, 2)}}, \"Value\", [Value1])"),
        _ => format!("UNION(ROW(\"Value\", {a}), ROW(\"Value\", {b}), ROW(\"Value\", {c}))"),
    };
    let f = r.pick::<&str>(&["SUMX", "MINX", "MAXX", "AVERAGEX"]).to_string();
    match r.chance(50) {
        true => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({f}({table}, [Value] / 7)))"),
        false => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({f}({table}, [Value]) / 7))"),
    }
}

/// The rows of a variable as a filter where another relationship is in use, or the first one again.
fn rows_of_a_variable(r: &mut Draw) -> String {
    let (g, k) = two_groups(r);
    let v = value(r);
    let own = r
        .pick::<&str>(&[
            "Sales[Qty] > 1",
            "Sales[Amount] > 2",
            "ISBLANK(Sales[Tag])",
            "TRUE()",
        ])
        .to_string();
    let table = match r.below(3) {
        0 => "Sales".to_string(),
        1 => format!("FILTER(Sales, {own})"),
        _ => format!("CALCULATETABLE(Sales, {})", r.pick::<&str>(FILTERS)),
    };
    let ship = "USERELATIONSHIP(Sales[Ship], Cal[Date])";
    let first = "USERELATIONSHIP(Sales[Date], Cal[Date])";
    let read = match r.chance(40) {
        true => format!("COUNTROWS(VALUES({k}))"),
        false => v,
    };
    let q = match r.below(4) {
        0 => format!("FILTER(q, {own})"),
        1 => "KEEPFILTERS(q)".to_string(),
        _ => "q".to_string(),
    };
    let (outside, inside) = match r.chance(75) {
        true => (String::new(), ship),
        false => (format!(", {ship}"), first),
    };
    let body = format!("CALCULATE(CALCULATE({read}, {q}), {inside})");
    match r.below(3) {
        0 => format!("DEFINE VAR q = {table} EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", {body})"),
        1 => format!(
            "DEFINE MEASURE Sales[m] = CALCULATE(VAR q = {table} RETURN {body}{outside}) EVALUATE SUMMARIZECOLUMNS({g}, \"a\", [m])"
        ),
        _ => format!(
            "DEFINE MEASURE Sales[m] = CALCULATE(VAR q = {table} RETURN {body}{outside}) EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", [m])"
        ),
    }
}

/// Pairs of a column of the teams, that a relationship of many to many relates to the sales, and another one.
fn pairs_across(r: &mut Draw) -> String {
    let team = r.pick::<&str>(&["Team[Squad]", "Team[Size]"]).to_string();
    let other = r
        .pick::<&str>(&[
            "Sales[Prod]",
            "Sales[Tag]",
            "Prod[Name]",
            "Cat[Name]",
            "Cal[Month]",
        ])
        .to_string();
    let g = r.group();
    let v = value(r);
    let n = r.below(3);
    let pairs = format!(
        "FILTER(CROSSJOIN(ALL({team}), ALL({other})), MOD(LEN({team} & \"\") + 2 * LEN({other} & \"\"), 3) = {n})"
    );
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"a\", CALCULATE({v}, {pairs}))"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({team}, {pairs}, \"a\", {v})"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({other}, {pairs}, \"a\", {v})"),
        3 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({v}, {pairs}))"),
        _ => format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({v})), {pairs})"),
    }
}

const CORRECTED: &[Family] = &[
    ("a share of all in SUMMARIZE", share_in_summarize),
    ("one type for a column", one_type_for_a_column),
    ("the rows of a variable", rows_of_a_variable),
    ("pairs across a bridge", pairs_across),
];

#[test]
fn what_was_corrected_is_answered_as_the_general_evaluator() {
    compared(|r| several(r, false), CORRECTED);
}

#[test]
fn what_was_corrected_held_to_roles_is_answered_as_the_general_evaluator() {
    compared(|r| several(r, true), CORRECTED);
}

/// A visual by the two columns that a filter across a bridge is on, as one filtered by a measure asks: each cell is one of the pairs,
/// and all are read together. Asked one by one, a visual of a few thousand cells ran out of time (G986).
#[test]
fn cells_that_are_the_pairs_of_a_filter_are_read_together() {
    let mut s = Session::new();
    let path = format!("{}/tests/documented/panel.bim", env!("CARGO_MANIFEST_DIR"));
    s.execute("file.open", &json!({"path": path})).unwrap();
    let pairs = "TREATAS({(\"web\", \"p0\"), (\"web\", \"p1\"), (\"phone\", \"p1\")}, Answers[Channel], Panel[Label])";
    let q = format!(
        "EVALUATE SUMMARIZECOLUMNS(Answers[Channel], Panel[Label], {pairs}, \"n\", COUNTROWS(Answers))"
    );
    let _ = single_hits();
    let (got, left) = by_blocks(&mut s, &q);
    assert!(left.is_none() && single_hits().is_empty());
    let got = got.unwrap();
    let mut counts: Vec<i64> = (got["results"][0]["rows"].as_array().unwrap().iter())
        .map(|r| r["[n]"].as_i64().unwrap())
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, [1, 2, 2], "{got}");
}

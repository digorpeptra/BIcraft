//! Questions the plan by blocks answered later than the engine as it was: the cells of a grouping that are only counted, totals
//! running among the values selected.

use serde_json::{Value, json};

use super::super::V;
use super::super::query::with_work_budget;
use super::super::same_tests::{Draw, EXACT, agree, plain, reference, session, several, wider};
use super::super::storage_fuzz::Rng;
use super::blocks::{Node, characters_read};
use super::coverage_tests::model as coverage;
use super::run::counted;
use super::tests::{Family, by_blocks, compared};
use super::text::Op;
use crate::Session;
use crate::tempdir::TempDir;

/// How many cells a grouping keeps, under filters around it and of its own.
fn cells_counted(r: &mut Draw) -> String {
    let by = *r.pick::<&str>(&[
        "Sales[Tag]",
        "Sales[Prod]",
        "Sales[Qty]",
        "Prod[Cat]",
        "Prod[Name]",
        "Cal[Month]",
        "Cal[Year]",
        "Prod[Cat], Sales[Tag]",
    ]);
    let value = |r: &mut Draw| {
        *r.pick::<&str>(&[
            "[Units]",
            "[Lines]",
            "[Amt]",
            "SUM(Sales[Qty])",
            "SUM(Sales[Weight])",
            "MAX(Sales[Date])",
            "MIN(Sales[Tag])",
            "COUNT(Sales[Qty])",
            "AVERAGE(Sales[Weight])",
            "DISTINCTCOUNT(Sales[Tag])",
            "[Units] + 0",
            "SUM(Prod[Price])",
        ])
    };
    let first = value(r);
    let mut values = format!("\"a\", {first}");
    if r.chance(40) {
        values.push_str(&format!(", \"b\", {}", value(r)));
    }
    let own = *r.pick::<&str>(&[
        "",
        "",
        "TREATAS({1, 2, 3}, Sales[Qty]), ",
        "FILTER(ALL(Prod[Cat]), Prod[Cat] <> \"K0\"), ",
    ]);
    let grouping = format!("SUMMARIZECOLUMNS({by}, {own}{values})");
    let table = match r.below(4) {
        0 => grouping,
        1 => format!("CALCULATETABLE({grouping}, Cal[Year] = 2021)"),
        2 => format!("CALCULATETABLE({grouping}, Sales[Qty] > 2, Prod[Cat] <> \"K1\")"),
        _ => format!(
            "CALCULATETABLE(CALCULATETABLE({grouping}, ALL(Cal)), Cal[Month] = 2, Sales[Tag] <> \"ab\")"
        ),
    };
    match r.chance(80) {
        true => format!("EVALUATE ROW(\"n\", COUNTROWS({table}))"),
        false => format!("EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"n\", COUNTROWS({table}))"),
    }
}

/// Running totals among the values selected, by the column or by others, under filters around and beside others.
fn selected_until(r: &mut Draw) -> String {
    let c = *r.pick::<&str>(&[
        "Cal[Date]",
        "Cal[Month]",
        "Sales[Qty]",
        "Prod[Cat]",
        "Sales[Tag]",
        "Prod[Price]",
    ]);
    let op = *r.pick::<&str>(&["<=", "<", ">", ">=", "=", "<>", "=="]);
    let last = match r.below(5) {
        0 => format!("MIN({c})"),
        1 => format!("SELECTEDVALUE({c})"),
        2 => format!("CALCULATE(MAX({c}), ALL(Prod))"),
        _ => format!("MAX({c})"),
    };
    let v = *r.pick::<&str>(&[
        "[Units]",
        "[Lines]",
        "[Amt]",
        "SUM(Sales[Weight])",
        "DISTINCTCOUNT(Sales[Tag])",
        "[YTD]",
        "[Held]",
    ]);
    let filter = match r.chance(70) {
        true => format!("FILTER(ALLSELECTED({c}), {c} {op} {last})"),
        false => format!("FILTER(ALLSELECTED({c}), {last} {op} {c})"),
    };
    let filter = match r.below(5) {
        0 => format!("KEEPFILTERS({filter})"),
        1 => format!("{filter}, Prod[Cat] <> \"K0\""),
        2 => format!("{filter}, ALL(Cal)"),
        _ => filter,
    };
    let x = format!("CALCULATE({v}, {filter})");
    let by = match r.chance(60) {
        true => c,
        false => *r.pick::<&str>(&["Cal[Month]", "Cal[Year], Prod[Cat]", "Sales[Tag]"]),
    };
    let own = *r.pick::<&str>(&[
        "",
        "",
        "TREATAS({1, 2, 3}, Cal[Month]), ",
        "FILTER(ALL(Sales[Qty]), Sales[Qty] > 1), ",
        "TREATAS({\"K0\", \"K1\"}, Prod[Cat]), ",
    ]);
    match r.below(6) {
        0 => format!(
            "EVALUATE ADDCOLUMNS(VALUES({}), \"x\", {x})",
            by.split(", ").next().unwrap_or(by)
        ),
        1 => format!("EVALUATE CALCULATETABLE(ROW(\"x\", {x}), Cal[Month] = 2)"),
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({}, \"s\"), {own}\"x\", {x})",
            by.split(", ").next().unwrap_or(by)
        ),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {own}\"v\", {v}, \"x\", {x})"),
    }
}

/// Totals until a day, or another value, of every row of a table.
fn rows_until(r: &mut Draw) -> String {
    let (t, c) = *r.pick(&[
        ("Cal", "Cal[Date]"),
        ("Cal", "Cal[Month]"),
        ("Cal", "Cal[Date]"),
        ("Cat", "Cat[Name]"),
        ("Prod", "Prod[Price]"),
        ("Team", "Team[Size]"),
        ("Sales", "Sales[Qty]"),
    ]);
    let op = *r.pick::<&str>(&["<=", "<", ">", ">=", "=", "<>", "=="]);
    let last = *r.pick::<&str>(&["MAX", "MIN", "SELECTEDVALUE"]);
    let all = *r.pick::<&str>(&["ALL", "ALLSELECTED"]);
    let v = *r.pick::<&str>(&[
        "[Units]",
        "[Lines]",
        "[Amt]",
        "SUM(Sales[Weight])",
        "DISTINCTCOUNT(Sales[Tag])",
        "MAX(Sales[Date])",
        "COUNTROWS(Cal)",
        "MAX(Cal[Month])",
        "COUNTROWS(Prod)",
        "SUM(Stock[Level])",
        "[YTD]",
    ]);
    let filter = match r.chance(80) {
        true => format!("FILTER({all}({t}), {c} {op} last)"),
        false => format!("FILTER({all}({t}), last {op} {c})"),
    };
    let x = format!("VAR last = {last}({c}) RETURN CALCULATE({v}, {filter})");
    let by = *r.pick::<&str>(&[
        "Cal[Date]",
        "Cal[Month]",
        "Cal[Month], Prod[Cat]",
        "Prod[Cat]",
        "Sales[Tag]",
        "Sales[Qty]",
    ]);
    let own = *r.pick::<&str>(&[
        "",
        "",
        "TREATAS({1, 2, 3}, Cal[Month]), ",
        "TREATAS({\"K0\", \"K1\"}, Prod[Cat]), ",
    ]);
    match r.below(5) {
        0 => format!(
            "EVALUATE ADDCOLUMNS(VALUES({}), \"x\", {x})",
            by.split(", ").next().unwrap_or(by)
        ),
        1 => format!("EVALUATE CALCULATETABLE(ROW(\"x\", {x}), Cal[Month] = 2)"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {own}\"v\", {v}, \"x\", {x})"),
    }
}

/// What is read row by row under days, or members, that are the same for every cell, under other filters on them or not.
fn rows_under_one_list(r: &mut Draw) -> String {
    let v = *r.pick::<&str>(&[
        "SUMX(Sales, Sales[Qty] * 3)",
        "SUMX(Sales, Sales[Qty] + 1)",
        "COUNTROWS(FILTER(Sales, Sales[Qty] > 2))",
        "SUMX(Sales, IF(Sales[Tag] = \"ab\", Sales[Qty], 1))",
        "MAXX(Sales, Sales[Qty] * 2 - 1)",
        "SUMX(VALUES(Sales[Prod]), [Units] + 1)",
        "SUMX(Cal, Cal[Month])",
        "[Units]",
    ]);
    let kept = *r.pick::<&str>(&[
        "SAMEPERIODLASTYEAR(Cal[Date])",
        "DATEADD(Cal[Date], -1, YEAR)",
        "DATESINPERIOD(Cal[Date], DATE(2021, 3, 1), 4, MONTH)",
        "DATESYTD(Cal[Date])",
        "FILTER(VALUES(Cal[Month]), Cal[Month] < 7)",
        "TOPN(2, VALUES(Prod[Cat]), [Units])",
        "TOPN(3, VALUES(Sales[Qty]), Sales[Qty])",
        "FILTER(VALUES(Sales[Prod]), [Units] > 3)",
    ]);
    let kept = match r.below(4) {
        0 => format!("KEEPFILTERS({kept})"),
        1 => format!("{kept}, Sales[Qty] > 1"),
        2 => format!("{kept}, Prod[Cat] <> \"K0\""),
        _ => kept.to_string(),
    };
    let x = format!("CALCULATE({v}, {kept})");
    let by = *r.pick::<&str>(&[
        "Prod[Cat]",
        "Sales[Tag]",
        "Sales[Prod]",
        "Prod[Cat], Sales[Tag]",
        "Cal[Year]",
        "Sales[Qty]",
    ]);
    let own = *r.pick::<&str>(&[
        "",
        "",
        "TREATAS({2021}, Cal[Year]), ",
        "TREATAS({\"K0\", \"K1\"}, Prod[Cat]), ",
    ]);
    match r.below(4) {
        0 => format!("EVALUATE ADDCOLUMNS(SUMMARIZE(Sales, {by}), \"x\", {x})"),
        1 => format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({by}, \"x\", {x}), Cal[Year] = 2021)"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {own}\"v\", {v}, \"x\", {x})"),
    }
}

/// The total of what is selected beside each of the rows of a table, of columns of one table or of several.
fn total_beside_rows(r: &mut Draw) -> String {
    let v = *r.pick::<&str>(&[
        "[Units]",
        "[Lines]",
        "SUM(Sales[Weight])",
        "DISTINCTCOUNT(Sales[Tag])",
        "[YTD]",
    ]);
    let total = *r.pick::<&str>(&[
        "CALCULATE(@, ALLSELECTED())",
        "CALCULATE(@, ALLSELECTED(), Sales[Qty] > 1)",
        "CALCULATE(@ + MAX(Sales[Qty]), ALLSELECTED())",
        "CALCULATE(@, ALLSELECTED(Prod))",
        "CALCULATE(CALCULATE(@, ALLSELECTED()), Prod[Cat] = \"K1\")",
        "VAR q = MAX(Sales[Qty]) RETURN CALCULATE(@ * q, ALLSELECTED())",
    ]);
    let total = total.replace('@', v);
    let by = *r.pick::<&str>(&[
        "Prod[Cat], Sales[Tag]",
        "Prod[Cat], Cal[Month]",
        "Prod[Cat], Cal[Year], Sales[Qty]",
        "Sales[Tag]",
    ]);
    let rows = match r.chance(70) {
        true => format!("SUMMARIZE(Sales, {by})"),
        false => format!("FILTER(SUMMARIZE(Sales, {by}), [Units] > 2)"),
    };
    let x = match r.chance(50) {
        true => format!("DIVIDE({v}, {total})"),
        false => total,
    };
    let q = format!("ADDCOLUMNS({rows}, \"x\", CALCULATE({x}), \"y\", {x})");
    match r.below(3) {
        0 => format!("EVALUATE CALCULATETABLE({q}, Cal[Year] = 2021)"),
        1 => format!("EVALUATE CALCULATETABLE({q}, Sales[Qty] > 1, Prod[Cat] <> \"K0\")"),
        _ => format!("EVALUATE {q}"),
    }
}

pub(super) const LOOSE: &[Family] = &[
    ("total beside rows", total_beside_rows),
    ("rows under one list", rows_under_one_list),
    ("rows until", rows_until),
    ("cells counted", cells_counted),
    ("selected until", selected_until),
];

#[test]
fn answered_later_answers_as_the_general_evaluator() {
    compared(wider, LOOSE);
    compared(plain, LOOSE);
}

#[test]
fn answered_later_with_several_members_answers_as_the_general_evaluator() {
    compared(|r| several(r, false), LOOSE);
}

#[test]
fn answered_later_under_roles_answers_as_the_general_evaluator() {
    compared(|r| several(r, true), LOOSE);
    compared(coverage, LOOSE);
}

/// The members with rows are counted from these, whatever the filters: no value of a cell is made (G963).
#[test]
fn cells_that_are_counted_have_no_value_made() {
    let mut s = session(&plain(&mut Rng(12_050)));
    for (q, taken) in [
        ("SUMMARIZECOLUMNS(Sales[Tag], \"a\", COUNTROWS(Sales))", true),
        (
            "CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Tag], \"a\", [Lines]), Cal[Year] = 2021)",
            true,
        ),
        (
            "SUMMARIZECOLUMNS(Prod[Cat], \"a\", [Lines], \"b\", [Units])",
            true,
        ),
        // (a cell is kept by its value, or by the rows of another table)
        ("SUMMARIZECOLUMNS(Sales[Tag], \"a\", IF([Units] > 2, 1))", false),
        (
            "SUMMARIZECOLUMNS(Prod[Cat], \"a\", [Lines], \"b\", SUM(Prod[Price]))",
            false,
        ),
    ] {
        let q = format!("EVALUATE ROW(\"n\", COUNTROWS({q}))");
        let before = counted();
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert_eq!(counted() > before, taken, "{q}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
    }
}

/// What an expression reads of the texts of its leaves is told in one walk, not one for each leaf: measures one in another
/// that read others twice are thousands of leaves (G957).
#[test]
fn what_is_read_of_texts_is_told_for_all_the_leaves_together() {
    let part = |op, k, n: &[f64]| {
        let n = n.iter().map(|n| Node::Const(V::Num(*n)));
        Node::Op(op, std::iter::once(Node::Leaf(k)).chain(n).collect())
    };
    let node = Node::First(vec![
        part(Op::Left, 0, &[3.0]),
        part(Op::Left, 0, &[5.0]),
        part(Op::Mid, 1, &[2.0, 4.0]),
        part(Op::Left, 2, &[2.0]),
        Node::Leaf(2),
        part(Op::Left, 3, &[]),
    ]);
    assert_eq!(
        characters_read(std::iter::once(&node), 5),
        [Some(5), Some(6), None, Some(1), Some(0)]
    );
}

/// A total that runs until each day is not a list of the days before each day: 3,000 days are 9 million pairs (G982).
#[test]
fn totals_until_a_day_are_no_list_of_pairs() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Days"}));
    let days = "SELECTCOLUMNS(GENERATESERIES(1, 3000), \"d\", [Value], \"m\", INT([Value] / 30))";
    let sold = "SELECTCOLUMNS(GENERATESERIES(1, 9000), \"d\", 1 + MOD([Value], 3000), \"n\", [Value] / 7)";
    for (name, expression) in [("Cal", days), ("Sale", sold)] {
        let made = json!({"source_type": "calculated", "expression": expression});
        run("table.add", json!({"name": name, "partition": made}));
    }
    run("relationship.add", json!({"from": "Sale[d]", "to": "Cal[d]"}));
    let mut each = vec![0.0; 3_001];
    for v in 1..=9_000 {
        each[1 + v % 3_000] += v as f64 / 7.0;
    }
    for rows in ["ALLSELECTED(Cal[d])", "ALL(Cal)", "ALLSELECTED(Cal)"] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Cal[d], \"x\", CALCULATE(SUM(Sale[n]), FILTER({rows}, Cal[d] <= MAX(Cal[d]))))"
        );
        let q = format!("{q} ORDER BY Cal[d]");
        let (got, why) = with_work_budget(1_000_000, || by_blocks(&mut s, &q));
        assert_eq!(why, None, "{q}");
        let got = got.unwrap();
        let (got, mut total) = (got["results"][0]["rows"].as_array().unwrap(), 0.0);
        assert_eq!(got.len(), 3_000, "{q}");
        for (row, sold) in got.iter().zip(&each[1..]) {
            total += sold;
            let told = row["[x]"].as_f64().unwrap();
            assert!((told - total).abs() < 1e-6 * total, "{q}: {row}");
        }
    }
}

/// The days of another period are one list for all the products: it is not written out for each of them, 1,000 products by
/// 2,000 days before (G1028).
#[test]
fn days_that_are_the_same_for_every_cell_are_no_list_of_pairs() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Shop"}));
    let days = "SELECTCOLUMNS(GENERATESERIES(1, 3000), \"d\", DATE(2018, 1, 1) + [Value])";
    let sold = "SELECTCOLUMNS(GENERATESERIES(1, 6000), \"d\", DATE(2018, 1, 1) + 1 + MOD([Value], 3000), \"p\", MOD([Value], 1000), \"n\", [Value])";
    for (name, expression) in [("Cal", days), ("Sale", sold)] {
        let made = json!({"source_type": "calculated", "expression": expression});
        run("table.add", json!({"name": name, "partition": made}));
    }
    run("relationship.add", json!({"from": "Sale[d]", "to": "Cal[d]"}));
    for kept in [
        "DATESINPERIOD(Cal[d], DATE(2020, 1, 1), 2000, DAY)",
        "DATEADD(Cal[d], -1, DAY)",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Sale[p], \"x\", CALCULATE(SUMX(Sale, Sale[n] * 2 + 1), {kept}))"
        );
        let (got, why) = with_work_budget(300_000, || by_blocks(&mut s, &q));
        assert_eq!(why, None, "{q}");
        assert!(got.is_ok(), "{q}: {got:?}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
    }
}

/// G1257: `ALLSELECTED` of a table, where nothing is iterated, leaves a filter on pairs of columns of two tables as it is: it was
/// cut in two, and every pair of a value kept and another was counted.
#[test]
fn what_is_selected_keeps_a_filter_on_pairs_where_nothing_is_iterated() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Shop"}));
    let kinds = "SELECTCOLUMNS(GENERATESERIES(1, 6), \"k\", [Value])";
    let sold = "SELECTCOLUMNS(GENERATESERIES(1, 60), \"k\", 1 + MOD([Value], 6), \"p\", MOD([Value], 5), \"n\", [Value])";
    for (name, expression) in [("Kind", kinds), ("Sale", sold)] {
        let made = json!({"source_type": "calculated", "expression": expression});
        run("table.add", json!({"name": name, "partition": made}));
    }
    run("relationship.add", json!({"from": "Sale[k]", "to": "Kind[k]"}));
    let pairs = "FILTER(CROSSJOIN(VALUES(Kind[k]), VALUES(Sale[p])), MOD(Kind[k] + Sale[p], 2) = 0)";
    let right: i64 = (1..=60).filter(|v| (1 + v % 6 + v % 5) % 2 == 0).sum();
    for back in [
        "ALLSELECTED(Kind)",
        "ALLSELECTED(Kind[k])",
        "ALLSELECTED(Sale[p])",
        "ALLSELECTED()",
    ] {
        let q = format!("EVALUATE ROW(\"x\", CALCULATE(CALCULATE(SUM(Sale[n]), {back}), {pairs}))");
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert_eq!(got.unwrap()["results"][0]["rows"][0]["[x]"], json!(right), "{q}");
    }
    // (in a row, its own filter is taken away, whichever way the rows are added up)
    let of_a_row = "CALCULATE(CALCULATE(SUM(Sale[n]), ALLSELECTED()), Sale[p] > 1)";
    let above: i64 = (1..=60).filter(|v| v % 5 > 1).sum();
    for x in [of_a_row.to_string(), format!("CALCULATE({of_a_row})")] {
        let q = format!("EVALUATE ROW(\"x\", SUMX(ADDCOLUMNS(VALUES(Kind[k]), \"w\", {x}), [w]))");
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert_eq!(
            got.unwrap()["results"][0]["rows"][0]["[x]"],
            json!(6 * above),
            "{q}"
        );
    }
}

/// The total of what is selected is one for all the rows of a table, asked once: it was asked for each combination of columns
/// of several tables, each time under all of them as a filter (G1028).
#[test]
fn the_total_selected_beside_rows_is_asked_once() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
    run("model.new", json!({"name": "Shop"}));
    let kinds = "SELECTCOLUMNS(GENERATESERIES(1, 100), \"k\", [Value], \"g\", MOD([Value], 40))";
    let sold = "SELECTCOLUMNS(GENERATESERIES(1, 4000), \"k\", 1 + MOD([Value], 100), \"p\", MOD([Value], 77), \"n\", [Value])";
    for (name, expression) in [("Kind", kinds), ("Sale", sold)] {
        let made = json!({"source_type": "calculated", "expression": expression});
        run("table.add", json!({"name": name, "partition": made}));
    }
    run("relationship.add", json!({"from": "Sale[k]", "to": "Kind[k]"}));
    let q = "EVALUATE ADDCOLUMNS(SUMMARIZE(Sale, Kind[g], Sale[p]), \"x\", CALCULATE(SUM(Sale[n]), ALLSELECTED()))";
    let (got, why) = with_work_budget(1_000_000, || by_blocks(&mut s, q));
    assert_eq!(why, None);
    let got = got.unwrap();
    let rows = got["results"][0]["rows"].as_array().unwrap();
    assert!(rows.len() > 1_000, "{}", rows.len());
    assert!(
        rows.iter().all(|r| r["[x]"] == json!(4_000 * 4_001 / 2)),
        "{:?}",
        rows.first()
    );
}

/// A table that a query makes too large is refused before it is made, and the error says how large, and what makes it.
#[test]
fn a_table_too_large_says_its_limit_and_what_makes_it() {
    let mut s = session(&wider(&mut Rng(9_650_000)));
    let side = "GENERATESERIES(1, 12000)";
    let q =
        format!("EVALUATE ROW(\"n\", COUNTROWS(CROSSJOIN({side}, SELECTCOLUMNS({side}, \"b\", [Value]))))");
    let why = by_blocks(&mut s, &q)
        .0
        .expect_err("144 million rows are too many");
    assert!(
        why.contains("134217728 rows") && why.contains("CROSSJOIN"),
        "{why}"
    );
}

/// NaN is equal to no number, nor to itself (Power BI Desktop 2.161.851.0, 2026-12-29), whether the list is written where it is
/// looked in or held by a variable.
#[test]
fn nan_is_in_no_list_of_numbers_however_it_is_held() {
    let mut s = session(&wider(&mut Rng(9_660_000)));
    let mut lists = |all: &str, x: &str| {
        let of = |l: &str| {
            format!(
                "EVALUATE VAR L = {all} RETURN ADDCOLUMNS(SELECTCOLUMNS({{1, 3}}, \"n\", [Value]), \"in\", {x} IN {l})"
            )
        };
        let mut asked = |q: &str| by_blocks(&mut s, q).0.unwrap()["results"][0]["rows"].clone();
        let (held, written) = (asked(&of("L")), asked(&of(all)));
        assert_eq!(held, written, "{x} IN {all}");
        [&held[0]["[in]"], &held[1]["[in]"]].map(|v| v.as_bool().unwrap())
    };
    assert_eq!(lists("{0, 2, 4}", "([n] * (0 / 0))"), [false, false]);
    assert_eq!(lists("{0, 1}", "[n]"), [true, false]);
    assert_eq!(lists("{0 / 0, 1}", "[n]"), [true, false]);
    assert_eq!(lists("{BLANK()}", "([n] * (0 / 0))"), [false, false]);
}

/// The same of a value beside others: `(a, b) IN` finds no row by a NaN, whatever the table is and however it is asked.
#[test]
fn nan_is_in_no_row_of_a_table_however_it_is_asked() {
    let mut s = session(&wider(&mut Rng(9_660_000)));
    // (the second of three rows holds NaN)
    let define = "DEFINE TABLE T = SELECTCOLUMNS({1, 2, 3}, \"k\", [Value], \"x\", IF([Value] = 2, 0 / 0, [Value] * 1.5)) \
                  MEASURE T[own] = COUNTROWS(FILTER(T, (T[k], T[x]) IN ALL(T)))";
    let all = [
        "T",
        "ALL(T)",
        "SUMMARIZE(T, T[k], T[x])",
        "{(1, 1.5), (2, 0 / 0), (3, 4.5)}",
        "L",
    ];
    let each = all.map(|t| format!("SUMX(T, IF((T[k], T[x]) IN {t}, T[k]))"));
    let held = all.map(|t| format!("SUMX(T, VAR a = T[k] VAR b = T[x] RETURN IF((a, b) IN {t}, a))"));
    let kept = all.map(|t| format!("SUMX(FILTER(T, (T[k], T[x]) IN {t}), T[k])"));
    let others = [
        "SUMX(T, IF(CONTAINSROW(T, T[k], T[x]), T[k]))",
        "SUMX(T, VAR a = T[k] VAR b = T[x] RETURN IF(CONTAINS(T, T[k], a, T[x], b), a))",
        "CALCULATE(SUM(T[k]), (T[k], T[x]) IN {(1, 1.5), (2, 0 / 0), (3, 4.5)})",
        "SUMX(VALUES(T[k]), T[k] * [own])",
        "SUMX({1, 2, 3}, IF(([Value], IF([Value] = 2, 0 / 0, [Value] * 1.5)) IN T, [Value]))",
        "IF((1, 1.5) IN T, 1) + IF((2, 0 / 0) IN T, 2) + IF((3, 4.5) IN T, 3)",
    ];
    let every = each.iter().chain(&held).chain(&kept).map(String::as_str);
    let mut wrong = Vec::new();
    for x in every.chain(others) {
        let q = format!("{define} EVALUATE VAR L = T RETURN ROW(\"a\", {x})");
        let (planned, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{x}");
        for (way, got) in [("plan", planned), ("evaluator", reference(&mut s, &q))] {
            let got = got.map(|v| v["results"][0]["rows"][0]["[a]"].clone());
            // (1 + 3)
            if got.as_ref().ok().and_then(Value::as_f64) != Some(4.0) {
                wrong.push(format!("{way}: {x}: {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The row context of `TOTALYTD` became filters, as that of the `CALCULATE` it stands for: a measure in it does not take
/// them again, once a filter of its own removed them. Every way gives it, the evaluator too.
#[test]
fn a_total_to_date_is_the_calculate_it_stands_for() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Days"}));
    let days = "SELECTCOLUMNS(GENERATESERIES(0, 2), \"Date\", DATE(2022, 6, 22) + [Value], \"Year\", 2022, \"Week\", 6 + [Value])";
    let sold = "SELECTCOLUMNS({0, 2}, \"Date\", DATE(2022, 6, 22) + [Value], \"n\", 4 - 4 * [Value])";
    for (name, expression) in [("Cal", days), ("Sale", sold)] {
        let made = json!({"source_type": "calculated", "expression": expression});
        run("table.add", json!({"name": name, "partition": made}));
    }
    run(
        "relationship.add",
        json!({"from": "Sale[Date]", "to": "Cal[Date]"}),
    );
    run(
        "measure.add",
        json!({"table": "Sale", "name": "Sold", "expression": "SUM(Sale[n])"}),
    );
    let q = "EVALUATE ADDCOLUMNS(VALUES(Cal[Week]), \"y\", TOTALYTD([Sold], Cal[Date], ALLEXCEPT(Cal, Cal[Year])))";
    let q = format!("{q} ORDER BY Cal[Week]");
    // (sold: 4 the first day, 4 less the third)
    for got in [by_blocks(&mut s, &q).0, reference(&mut s, &q)] {
        let got = got.unwrap();
        let to_date: Vec<f64> = got["results"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["[y]"].as_f64().unwrap_or(f64::NAN))
            .collect();
        assert_eq!(to_date, [4.0, 4.0, 0.0], "{got}");
    }
}

/// The rows of a table are not counted by a calculated column, which may be the one that counts them, or read it: the column
/// `depends on itself` then, and a file is not saved.
#[test]
fn a_calculated_column_that_counts_its_rows_does_not_depend_on_itself() {
    let dir = TempDir::new("counts-its-rows");
    let path = dir.path().join("counted.pbix");
    let rows = "#table(type table [a = Int64.Type], {{5}, {6}, {7}})";
    let asked = |s: &mut Session, want: [f64; 2]| {
        let (got, why) = by_blocks(
            s,
            "EVALUATE SELECTCOLUMNS(T, \"reads\", T[Reads], \"counts\", T[Counts])",
        );
        assert_eq!(why, None);
        let got = got.unwrap()["results"][0]["rows"].clone();
        let row = json!({"[reads]": want[0], "[counts]": want[1]});
        assert_eq!(got, json!([row, row, row]));
    };
    for (counts, n) in [
        ("COUNTROWS(T)", 3.0),
        ("CALCULATE(COUNTROWS(T))", 1.0),
        ("IF(ISEMPTY(T), 8, 9)", 9.0),
    ] {
        let mut s = Session::new();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        let table = json!({"name": "T", "partition": {"source_type": "m", "expression": rows}});
        let made = |name: &str, dax: &str| json!({"table": "T", "name": name, "expression": dax, "data_type": "double"});
        run("model.new", json!({"name": "Counted"}));
        run("table.add", table);
        // (the calculated ones first, the one that reads the count before it)
        run("column.add", made("Reads", "1.0"));
        run("column.add", made("Counts", counts));
        run(
            "column.add",
            json!({"table": "T", "name": "a", "data_type": "int64"}),
        );
        run(
            "column.set",
            json!({"table": "T", "name": "Reads", "expression": "T[Counts] * 2"}),
        );
        asked(&mut s, [2.0 * n, n]);
        // stored, the smallest column there is, then another formula
        s.execute("report.new", &json!({})).unwrap();
        s.execute("file.save_as", &json!({"path": path, "overwrite": true}))
            .unwrap();
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": path})).unwrap();
        asked(&mut s, [2.0 * n, n]);
        let other = json!({"table": "T", "name": "Counts", "expression": format!("{counts} + 1")});
        s.execute("column.set", &other).unwrap();
        asked(&mut s, [2.0 * n + 2.0, n + 1.0]);
    }
}

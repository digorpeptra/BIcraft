//! What the tests of the old evaluator knew of right answers, asked of the plan by blocks (`docs/evaluator-tests.md`): each
//! question has its answer written beside it, worked out from the rows below by a program apart from BIcraft or by hand. They
//! need no evaluator, and stay when it leaves (G1010); [`plan_differs`] is for the tests that still name it, and goes with them.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::same_tests::{
    Answer, Few, agree, apart as differ, gave_up, inject_waiting, run, session, text, unanswered,
};
use super::super::storage_fuzz::Rng;
use super::tests::by_blocks;
use crate::Session;

/// The sales: a day of 2021 or 2022 (its number from the first of January 2021), product, quantity, amount in cents, weight, tag.
type Sale = (i64, i64, Option<i64>, Option<i64>, f64, &'static str);
const SALES: [Sale; 18] = [
    (4, 1, Some(3), Some(3_000), 1.5, "x"),
    (19, 2, Some(5), Some(2_050), 2.0, "y"),
    (33, 1, Some(3), Some(1_200), 0.5, "x"),
    (58, 3, Some(1), Some(725), 4.0, "z"),
    (73, 4, Some(8), Some(6_400), 2.25, "y"),
    (89, 2, None, Some(500), 1.0, "x"),
    (180, 5, Some(2), Some(1_100), 3.0, ""),
    (181, 1, Some(4), Some(1_800), 1.25, "z"),
    (364, 3, Some(6), Some(3_300), 2.0, "y"),
    (369, 1, Some(1), Some(900), 1.0, "x"),
    (395, 6, Some(7), Some(2_100), 0.75, "w"),
    (409, 2, Some(5), Some(4_000), 2.5, "y"),
    (423, 99, Some(2), Some(350), 1.0, "x"),
    (438, 4, Some(8), Some(1_600), 6.0, "v"),
    (489, 3, None, None, 2.0, "z"),
    (546, 5, Some(3), Some(2_700), 4.0, "y"),
    (584, 1, Some(6), Some(6_000), 0.5, "x"),
    (728, 2, Some(1), Some(200), 3.0, "v"),
];

/// The products: number, name, category (blank when empty), price in cents. No sale's product 99 is among them.
const PRODUCTS: [(i64, &str, &str, i64); 6] = [
    (1, "ant", "K1", 200),
    (2, "bee", "K1", 350),
    (3, "cat", "K2", 1_000),
    (4, "dog", "K2", 125),
    (5, "eel", "K3", 400),
    (6, "fox", "", 800),
];

/// The first of January 2021, as a number of days.
const FIRST_DAY: i64 = 44_197;

/// The shop of the sales and the products, over every day of the two years. `seg`: rows of a segment of its columns (0: whole).
fn shop(seg: usize) -> Few {
    let some = |t: &str| match t {
        "" => CellValue::Null,
        t => text(t),
    };
    let amount = |cents: i64| CellValue::Decimal(cents * 100);
    let mut d = Few::new();
    let months = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut day = FIRST_DAY;
    for year in [2021, 2022] {
        for (month, days) in (1..).zip(months) {
            for _ in 0..days {
                let cells = [
                    ("Date", CellValue::DateTime(day as f64)),
                    ("Year", CellValue::Int(year)),
                    ("Month", CellValue::Int(month)),
                ];
                d.row("Cal", &cells);
                day += 1;
            }
        }
    }
    for (id, name, cat, price) in PRODUCTS {
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Name", text(name)),
            ("Cat", some(cat)),
            ("Price", amount(price)),
        ];
        d.row("Prod", &cells);
        // (its one-to-one partner: without one, `Prod` shows a blank row of its own)
        d.row("Info", &[("Id", CellValue::Int(id))]);
    }
    for (day, prod, qty, cents, weight, tag) in SALES {
        let cells = [
            ("Date", CellValue::DateTime((FIRST_DAY + day) as f64)),
            // (without one, the calendar shows a blank row)
            ("Ship", CellValue::DateTime((FIRST_DAY + day) as f64)),
            ("Prod", CellValue::Int(prod)),
            ("Qty", qty.map_or(CellValue::Null, CellValue::Int)),
            ("Amount", cents.map_or(CellValue::Null, amount)),
            ("Weight", CellValue::Real(weight)),
            ("Tag", some(tag)),
        ];
        d.row("Sales", &cells);
    }
    d.0.seg = seg;
    d
}

fn alike(a: &Value, b: &Value) -> bool {
    match (a.as_i64(), b.as_i64(), a.as_f64(), b.as_f64()) {
        (Some(x), Some(y), ..) => x == y,
        (.., Some(x), Some(y)) => (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
        _ => a == b,
    }
}

/// Why the plan's answer to `q` is not `want`, its rows in the order of the columns, or a part of its error.
fn apart(s: &mut Session, q: &str, want: &Value) -> Option<String> {
    let (got, left) = by_blocks(s, q);
    if let Some(why) = left {
        return Some(format!("left by the plan: {why}"));
    }
    let got = match (got, want.as_str()) {
        (Err(e), Some(part)) if e.contains(part) => return None,
        (Err(e), _) => return Some(e),
        (Ok(v), _) => v["results"][0].clone(),
    };
    let names: Vec<&str> = got["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let rows: Vec<Vec<Value>> = got["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| names.iter().map(|n| r[*n].clone()).collect())
        .collect();
    let same = want.as_array().is_some_and(|w| {
        w.len() == rows.len()
            && w.iter().zip(&rows).all(|(w, r)| {
                let w = w.as_array().unwrap();
                w.len() == r.len() && w.iter().zip(r).all(|(w, r)| alike(w, r))
            })
    });
    (!same).then(|| json!(rows).to_string())
}

/// Asks the questions of the shop, with nothing kept and then again, its columns whole and in segments of a few rows, on one
/// thread and on four, and of columns that an import has just read.
fn ask(questions: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (seg, threads, waiting) in [(0, 1, false), (3, 4, false), (0, 4, true)] {
        let d = shop(seg);
        let mut s = session(&d.0);
        for (i, (q, want)) in questions.iter().enumerate() {
            let want = serde_json::from_str(want).unwrap();
            if waiting {
                inject_waiting(&s, &d.0, &mut Rng(i as u64), 1);
            }
            run(&mut s, "dax.clear_cache", json!({}));
            bicraft_scan::set_threads(Some(threads));
            for state in ["cold", "warm"] {
                if let Some(got) = apart(&mut s, q, &want) {
                    wrong.push(format!(
                        "segments {seg}, waiting {waiting}, {state}: {q}\n  {got}\n  want {want}"
                    ));
                    break;
                }
            }
            bicraft_scan::set_threads(None);
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Asks the questions of a model made for them.
fn ask_of(d: &Few, questions: &[(&str, Value)]) {
    let mut s = session(&d.0);
    let wrong: Vec<String> = questions
        .iter()
        .filter_map(|(q, want)| apart(&mut s, q, want).map(|got| format!("{q}\n  {got}\n  want {want}")))
        .collect();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The question `q` of a test that has the evaluator answer ([`super::by_evaluator`]) asked of the plan too, whose answer is to
/// be `want`, the general evaluator's; `Some`: what it is instead. On a thread of its own, so that what the test counts of the
/// evaluator's ways is not the plan's. Nothing is asked where the plan answers the test already.
pub(in crate::preview) fn plan_differs(s: &Session, q: &str, want: &Answer, size: f64) -> Option<String> {
    if super::on() || unanswered(want) {
        return None;
    }
    let p = json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 600_000});
    let ask = || super::super::query::without_time_budget(|| s.execute_shared("dax.evaluate", &p, None));
    let (got, left) = std::thread::scope(|t| t.spawn(|| super::by_plan(ask)).join().unwrap());
    if matches!(&got, Err(e) if e.starts_with("the query is not valid")) || gave_up(want) && got.is_ok() {
        return None;
    }
    let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
    // (which of two errors is said depends on the order of the work)
    let right = got.is_err() && want.is_err() || agree(want, &got, ordered, size);
    if left.is_none() && right {
        return None;
    }
    let (want, got) = differ(want, &got, size);
    Some(format!(
        "{q}\n  the plan, left {left:?}\n  reference {want}\n  got       {got}"
    ))
}

/// Places among all the members, among those a condition keeps, within each group, and of rows that are equal.
#[test]
fn a_place_is_told_among_all_kept_or_equal_members() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Name], "r", RANKX(ALL(Prod[Name]), [Units])) ORDER BY Prod[Name]"#,
            r#"[[null, 7], ["ant", 1], ["bee", 3], ["cat", 4], ["dog", 2], ["eel", 6], ["fox", 4]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Name], Cal[Year], "r", RANKX(ALL(Prod[Name]), [Units])) ORDER BY Cal[Year], Prod[Name]"#,
            r#"[[null, 2021, 6], ["ant", 2021, 1], ["bee", 2021, 4], ["cat", 2021, 3], ["dog", 2021, 2], ["eel", 2021, 5], ["fox", 2021, 6], [null, 2022, 6], ["ant", 2022, 2], ["bee", 2022, 4], ["cat", 2022, 7], ["dog", 2022, 1], ["eel", 2022, 5], ["fox", 2022, 2]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Name], "r", RANKX(FILTER(ALL(Prod[Name]), [Units] > 6), [Units])) ORDER BY Prod[Name]"#,
            r#"[[null, 6], ["ant", 1], ["bee", 3], ["cat", 4], ["dog", 2], ["eel", 6], ["fox", 4]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Name], "n", VAR me = [Units] RETURN COUNTROWS(FILTER(ALL(Prod[Name]), [Units] > me)) + 1, "s", VAR me = [Units] RETURN SUMX(FILTER(ALL(Prod[Name]), [Units] >= me), [Units])) ORDER BY Prod[Name]"#,
            r#"[[null, 7, 65], ["ant", 1, 17], ["bee", 3, 44], ["cat", 4, 58], ["dog", 2, 33], ["eel", 6, 63], ["fox", 4, 58]]"#,
        ),
        (
            r#"DEFINE VAR t = SUMMARIZECOLUMNS(Prod[Cat], Prod[Name], "v", [Units]) EVALUATE ADDCOLUMNS(t, "r", RANK(SKIP, t, ORDERBY([v], DESC), PARTITIONBY(Prod[Cat]))) ORDER BY Prod[Cat], Prod[Name]"#,
            r#"[[null, null, 2, 2], [null, "fox", 7, 1], ["K1", "ant", 17, 1], ["K1", "bee", 11, 2], ["K2", "cat", 7, 2], ["K2", "dog", 16, 1], ["K3", "eel", 5, 1]]"#,
        ),
        (
            r#"DEFINE VAR t = SUMMARIZECOLUMNS(Prod[Cat], Prod[Name], "v", [Units]) EVALUATE SELECTCOLUMNS(FILTER(t, ROWNUMBER(t, ORDERBY([v], ASC), PARTITIONBY(Prod[Cat])) = 1), "c", Prod[Cat], "n", Prod[Name]) ORDER BY [c]"#,
            r#"[[null, null], ["K1", "bee"], ["K2", "cat"], ["K3", "eel"]]"#,
        ),
    ]);
}

/// The first rows of a list, a grouping or a matrix with its totals: ties are kept, a blank comes first, a page is found at its place.
#[test]
fn the_first_rows_are_those_of_the_whole_order() {
    ask(&[
        (
            r#"EVALUATE TOPN(3, SUMMARIZECOLUMNS(Prod[Name], "m", MAX(Sales[Qty])), [m]) ORDER BY [m] DESC, Prod[Name]"#,
            r#"[["dog", 8], ["fox", 7], ["ant", 6], ["cat", 6]]"#,
        ),
        (
            r#"EVALUATE TOPN(4, SELECTCOLUMNS(Sales, "k", Sales[Tag], "p", Sales[Weight]), [k], ASC, [p], DESC) ORDER BY [k], [p] DESC"#,
            r#"[[null, 3], ["v", 6], ["v", 3], ["w", 0.75]]"#,
        ),
        (
            r#"EVALUATE TOPN(4, TOPN(9, SELECTCOLUMNS(Sales, "q", Sales[Qty], "w", Sales[Weight]), [q], DESC, [w], ASC), [q], ASC, [w], DESC) ORDER BY [q] DESC, [w]"#,
            "[[5, 2], [5, 2.5], [4, 1.25], [3, 0.5]]",
        ),
        (
            r#"EVALUATE TOPNSKIP(4, 5, SELECTCOLUMNS(Sales, "q", Sales[Qty], "w", Sales[Weight]), [q], DESC, [w], ASC) ORDER BY [q] DESC, [w]"#,
            "[[5, 2], [5, 2.5], [4, 1.25], [3, 0.5]]",
        ),
        (
            r#"EVALUATE WINDOW(6, ABS, 9, ABS, SELECTCOLUMNS(Sales, "q", Sales[Qty], "w", Sales[Weight]), ORDERBY([q], DESC, [w], ASC)) ORDER BY [q] DESC, [w]"#,
            "[[5, 2], [5, 2.5], [4, 1.25], [3, 0.5]]",
        ),
        (
            r#"EVALUATE TOPN(3, FILTER(SUMMARIZECOLUMNS(Sales[Qty], Sales[Tag], "n", [Units]), [n] > 4), Sales[Qty], ASC, Sales[Tag], ASC) ORDER BY Sales[Qty], Sales[Tag]"#,
            r#"[[3, "x", 6], [5, "y", 10], [6, "x", 6]]"#,
        ),
        (
            "EVALUATE TOPN(3, SUMMARIZE(Sales, Prod[Name], Cal[Month]), Prod[Name], ASC) ORDER BY Prod[Name], Cal[Month]",
            r#"[[null, 2], ["ant", 1], ["ant", 2], ["ant", 7], ["ant", 8]]"#,
        ),
        (
            r#"EVALUATE TOPN(5, SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Year], "t", Cal[Month], "u"), "v", [Units]), [t], DESC, Cal[Year], ASC, [u], DESC, Cal[Month], ASC) ORDER BY [t] DESC, Cal[Year], [u] DESC, Cal[Month]"#,
            "[[null, null, true, true, 65], [2021, null, false, true, 32], [2021, 1, false, false, 8], [2021, 2, false, false, 4], [2021, 3, false, false, 8]]",
        ),
        (
            r#"EVALUATE SELECTCOLUMNS(TOPN(4, Sales, Sales[Qty], DESC, Sales[Amount], ASC), "q", Sales[Qty], "a", Sales[Amount]) ORDER BY [q] DESC, [a]"#,
            "[[8, 16], [8, 64], [7, 21], [6, 33]]",
        ),
        (
            r#"EVALUATE SELECTCOLUMNS(TOPN(4, Sales, Sales[Qty] * 2, DESC, Sales[Amount], ASC), "q", Sales[Qty], "a", Sales[Amount]) ORDER BY [q] DESC, [a]"#,
            "[[8, 16], [8, 64], [7, 21], [6, 33]]",
        ),
    ]);
}

/// The members of each cell: averages of their values, those a condition keeps, their names joined, new and last ones, and the combinations rows hold.
#[test]
fn members_of_each_cell_are_folded_counted_and_joined() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", AVERAGEX(VALUES(Sales[Tag]), [Units])) ORDER BY Cal[Year]"#,
            "[[2021, 8], [2022, 8.25]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 7))) ORDER BY Cal[Year]"#,
            "[[2021, 1], [2022, 3]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(FILTER(VALUES(Sales[Tag]), 11 < [Amt] && [Amt] <= 69), [Amt])) ORDER BY Cal[Year]"#,
            "[[2021, 72.25], [2022, 106]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MINX(DISTINCT(Sales[Tag]), [Units])) ORDER BY Cal[Year]"#,
            "[[2021, 2], [2022, 7]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", AVERAGEX(SUMMARIZE(Sales, Sales[Tag], Prod[Name]), [Units])) ORDER BY Cal[Year]"#,
            "[[2021, 4.571428571428571], [2022, 4.714285714285714]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MAXX(VALUES(Prod[Name]), AVERAGEX(VALUES(Sales[Tag]), [Amt]))) ORDER BY Cal[Year]"#,
            "[[2021, 64], [2022, 69]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(VALUES(Prod[Name]), CALCULATE(COUNTROWS(FILTER(VALUES(Sales[Tag]), [Units] > 3))))) ORDER BY Cal[Year]"#,
            "[[2021, 5], [2022, 4]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", CONCATENATEX(FILTER(ADDCOLUMNS(VALUES(Prod[Name]), "@u", [Units]), [@u] > 4), Prod[Name] & " " & [@u], "|", [@u], DESC, Prod[Name], ASC)) ORDER BY Cal[Year]"#,
            r#"[[2021, "ant 10|dog 8|cat 7|bee 5"], [2022, "dog 8|ant 7|fox 7|bee 6"]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(MIN(Sales[Date]), ALL(Cal)) >= MIN(Cal[Date])))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 2], [2021, 2, 1], [2021, 6, 1], [2022, 1, 1], [2022, 3, 1]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(MAX(Sales[Date]), ALL(Cal)) <= MAX(Cal[Date])))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 6, 1], [2022, 1, 1], [2022, 5, 1], [2022, 7, 1], [2022, 8, 1], [2022, 12, 1]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", COUNTROWS(EXCEPT(VALUES(Sales[Tag]), CALCULATETABLE(VALUES(Sales[Tag]), FILTER(ALL(Cal), Cal[Date] < MIN(Cal[Date])))))) ORDER BY Cal[Year]"#,
            "[[2021, 4], [2022, 2]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", COUNTROWS(SUMMARIZE(Sales, Sales[Prod], Sales[Qty], Sales[Tag]))) ORDER BY Cal[Year]"#,
            "[[2021, 8], [2022, 9]]",
        ),
        (
            r#"EVALUATE ROW("n", COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Qty])), "m", CALCULATE(COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Qty])), Prod[Price] > 3), "none", CALCULATE(COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Qty])), Sales[Qty] = 1000))"#,
            "[[16, 9, null]]",
        ),
        (
            r#"EVALUATE ADDCOLUMNS(VALUES(Prod[Cat]), "a", CALCULATE(DISTINCTCOUNT(Sales[Tag]), Sales[Qty] = 5), "b", CALCULATE(DISTINCTCOUNT(Sales[Tag]), Sales[Qty] = 8), "c", CALCULATE(DISTINCTCOUNT(Sales[Tag]), Sales[Qty] = 5)) ORDER BY Prod[Cat]"#,
            r#"[[null, null, null, null], ["K1", 1, null, 1], ["K2", null, 2, null], ["K3", null, null, null]]"#,
        ),
    ]);
}

/// Periods and days up to one of the cell, the fiscal year and what a slicer moves by a year included.
#[test]
fn periods_and_days_up_to_a_day_add_their_own_sales() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", TOTALYTD([Units], Cal[Date])) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 12], [2021, 3, 20], [2021, 4, 20], [2021, 5, 20], [2021, 6, 22], [2021, 7, 26], [2021, 8, 26], [2021, 9, 26], [2021, 10, 26], [2021, 11, 26], [2021, 12, 32], [2022, 1, 8], [2022, 2, 15], [2022, 3, 23], [2022, 4, 23], [2022, 5, 23], [2022, 6, 23], [2022, 7, 26], [2022, 8, 32], [2022, 9, 32], [2022, 10, 32], [2022, 11, 32], [2022, 12, 33]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], DATESYTD(Cal[Date], "6/30"))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 12], [2021, 3, 20], [2021, 4, 20], [2021, 5, 20], [2021, 6, 22], [2021, 7, 4], [2021, 8, 4], [2021, 9, 4], [2021, 10, 4], [2021, 11, 4], [2021, 12, 10], [2022, 1, 18], [2022, 2, 25], [2022, 3, 33], [2022, 4, 33], [2022, 5, 33], [2022, 6, 33], [2022, 7, 3], [2022, 8, 9], [2022, 9, 9], [2022, 10, 9], [2022, 11, 9], [2022, 12, 10]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -45, DAY))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 9], [2021, 3, 9], [2021, 6, 2], [2021, 7, 6], [2021, 12, 6], [2022, 1, 14], [2022, 2, 14], [2022, 3, 10], [2022, 7, 3], [2022, 8, 6], [2022, 12, 1]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2022, 1, 8], [2022, 2, 4], [2022, 3, 8], [2022, 6, 2], [2022, 7, 4], [2022, 12, 6]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], DATEADD(Cal[Date], 1, MONTH))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 4], [2021, 2, 8], [2021, 5, 2], [2021, 6, 4], [2021, 11, 6], [2021, 12, 8], [2022, 1, 7], [2022, 2, 8], [2022, 6, 3], [2022, 7, 6], [2022, 11, 1]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Amt], LASTNONBLANK(Cal[Date], [Lines]))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 20.5], [2021, 2, 7.25], [2021, 3, 5], [2021, 6, 11], [2021, 7, 18], [2021, 12, 33], [2022, 1, 21], [2022, 2, 3.5], [2022, 3, 16], [2022, 7, 27], [2022, 8, 60], [2022, 12, 2]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date])))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 12], [2021, 3, 20], [2021, 4, 20], [2021, 5, 20], [2021, 6, 22], [2021, 7, 26], [2021, 8, 26], [2021, 9, 26], [2021, 10, 26], [2021, 11, 26], [2021, 12, 32], [2022, 1, 40], [2022, 2, 47], [2022, 3, 55], [2022, 4, 55], [2022, 5, 55], [2022, 6, 55], [2022, 7, 58], [2022, 8, 64], [2022, 9, 64], [2022, 10, 64], [2022, 11, 64], [2022, 12, 65]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], FILTER(ALL(Cal), Cal[Year] = MAX(Cal[Year]) - 1 && Cal[Month] = MAX(Cal[Month])))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2022, 1, 8], [2022, 2, 4], [2022, 3, 8], [2022, 6, 2], [2022, 7, 4], [2022, 12, 6]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", CALCULATE([Units], FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]) && Cal[Date] > EDATE(MAX(Cal[Date]), -3)))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 12], [2021, 3, 20], [2021, 4, 12], [2021, 5, 8], [2021, 6, 2], [2021, 7, 6], [2021, 8, 6], [2021, 9, 4], [2021, 12, 6], [2022, 1, 14], [2022, 2, 21], [2022, 3, 23], [2022, 4, 22], [2022, 5, 8], [2022, 7, 3], [2022, 8, 9], [2022, 9, 9], [2022, 10, 6], [2022, 12, 1]]",
        ),
        (
            r#"DEFINE MEASURE Sales[Run] = VAR last = MAX(Cal[Date]) RETURN CALCULATE([Units], FILTER(ALL(Cal), Cal[Date] <= last)) EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], "v", [Run] - CALCULATE([Run], PREVIOUSMONTH(Cal[Date]))) ORDER BY Cal[Year], Cal[Month]"#,
            "[[2021, 1, 8], [2021, 2, 4], [2021, 3, 8], [2021, 4, 0], [2021, 5, 0], [2021, 6, 2], [2021, 7, 4], [2021, 8, 0], [2021, 9, 0], [2021, 10, 0], [2021, 11, 0], [2021, 12, 6], [2022, 1, 8], [2022, 2, 7], [2022, 3, 8], [2022, 4, 0], [2022, 5, 0], [2022, 6, 0], [2022, 7, 3], [2022, 8, 6], [2022, 9, 0], [2022, 10, 0], [2022, 11, 0], [2022, 12, 1]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Cat], TREATAS({2022}, Cal[Year]), "now", [Units], "before", CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date])), "so far", CALCULATE([Units], DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -200, DAY))) ORDER BY Prod[Cat]"#,
            r#"[[null, 9, null, null], ["K1", 13, 15, 7], ["K2", 8, 15, null], ["K3", 3, 2, 3]]"#,
        ),
        (
            r#"EVALUATE TOPN(3, SUMMARIZECOLUMNS(Cal[Date], Sales[Tag], "v", TOTALYTD([Units], Cal[Date])), Cal[Date], DESC, Sales[Tag], ASC) ORDER BY Cal[Date] DESC, Sales[Tag]"#,
            r#"[["2022-12-31T00:00:00", "v", 9], ["2022-12-31T00:00:00", "w", 7], ["2022-12-31T00:00:00", "x", 9]]"#,
        ),
    ]);
}

/// Rows kept by a value of their cell, of others like them or of the row around, and places in an order.
#[test]
fn conditions_on_rows_read_the_cell_the_row_or_the_order() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", CALCULATE([Amt], FILTER(Sales, Sales[Amount] > AVERAGE(Sales[Amount])))) ORDER BY Cal[Year]"#,
            "[[2021, 127], [2022, 127]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", VAR a = DIVIDE([Amt], [Units]) RETURN CALCULATE(COUNTROWS(Sales), FILTER(Sales, Sales[Amount] > a * 4))) ORDER BY Cal[Year]"#,
            "[[2021, 3], [2022, 3]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", COUNTROWS(FILTER(Sales, CALCULATE([Amt], ALLEXCEPT(Sales, Sales[Tag])) > 70))) ORDER BY Cal[Year]"#,
            "[[2021, 6], [2022, 5]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", CALCULATE([Amt], FILTER(Sales, [Amt] > CALCULATE(AVERAGE(Sales[Amount]), ALL(Sales)) * 1.5))) ORDER BY Cal[Year]"#,
            "[[2021, 64], [2022, 100]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", CALCULATE([Amt], Sales[Qty] > 5 || Sales[Amount] < 8)) ORDER BY Cal[Year]"#,
            "[[2021, 109.25], [2022, 102.5]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(FILTER(Sales, CALCULATE(COUNTROWS(Sales), ALLEXCEPT(Sales, Sales[Prod])) = 2), Sales[Qty] * Sales[Weight])) ORDER BY Cal[Year]"#,
            "[[2021, 24], [2022, 60]]",
        ),
        (
            r#"EVALUATE SELECTCOLUMNS(FILTER(Sales, COUNTROWS(FILTER(Sales, Sales[Prod] = EARLIER(Sales[Prod]) && Sales[Date] < EARLIER(Sales[Date]))) = 1), "p", Sales[Prod], "d", Sales[Weight]) ORDER BY [p]"#,
            "[[1, 0.5], [2, 1], [3, 2], [4, 6], [5, 4]]",
        ),
        (
            r#"EVALUATE FILTER(SELECTCOLUMNS(CROSSJOIN({1, 2, 3}, SELECTCOLUMNS({1, 2, 3}, "y", [Value])), "a", [Value], "b", [y]), ISAFTER([a], 2, ASC, [b], 2, DESC)) ORDER BY [a], [b]"#,
            "[[2, 1], [3, 1], [3, 2], [3, 3]]",
        ),
        (
            r#"EVALUATE FILTER(SELECTCOLUMNS(CROSSJOIN({1, 2, 3}, SELECTCOLUMNS({1, 2, 3}, "y", [Value])), "a", [Value], "b", [y]), ISONORAFTER([a], 2, ASC, [b], 2, DESC)) ORDER BY [a], [b]"#,
            "[[2, 1], [2, 2], [3, 1], [3, 2], [3, 3]]",
        ),
        (
            r#"EVALUATE CALCULATETABLE(ROW("a", COUNTROWS(FILTER(ALL(Prod[Id]), Prod[Id] >= CALCULATE(MIN(Prod[Id]), ALLSELECTED(Prod[Id])) + 1)), "b", COUNTROWS(FILTER(VALUES(Prod[Id]), Prod[Id] >= CALCULATE(MIN(Prod[Id]), ALLSELECTED(Prod[Id])) + 1))), Prod[Id] > 2, Prod[Id] < 6)"#,
            "[[3, 2]]",
        ),
        (
            r#"EVALUATE ROW("v", CALCULATE([Amt], Sales[Qty] <= 4))"#,
            "[[124.75]]",
        ),
        (
            r#"EVALUATE ROW("v", CALCULATE([Amt], Sales[Qty] <= 2))"#,
            "[[37.75]]",
        ),
        (
            r#"EVALUATE ROW("v", CALCULATE([Amt], Sales[Qty] <= 4))"#,
            "[[124.75]]",
        ),
    ]);
}

/// The choices of a slicer one after the other, the one value a filter leaves, and an iterator under filters that differ.
#[test]
fn filters_that_change_or_leave_one_value_answer_for_themselves() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Name], "a", SELECTEDVALUE(Prod[Cat], "-") & "/" & [Units], "b", IF(HASONEVALUE(Prod[Cat]), [Lines], -1)) ORDER BY Prod[Name]"#,
            r#"[[null, "/2", 1], ["ant", "K1/17", 5], ["bee", "K1/11", 4], ["cat", "K2/7", 3], ["dog", "K2/16", 2], ["eel", "K3/5", 2], ["fox", "/7", 1]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Cat], TREATAS({"K1", "K2", "K3"}, Prod[Cat]), "a", CALCULATE(SELECTEDVALUE(Prod[Name], "-"), Prod[Name] <> "ant") & [Lines], "b", CALCULATE(SELECTEDVALUE(Prod[Name], "-"), KEEPFILTERS(Prod[Cat] = "K1")) & [Lines]) ORDER BY Prod[Cat]"#,
            r#"[["K1", "bee9", "-9"], ["K2", "-5", "-5"], ["K3", "eel2", "-2"]]"#,
        ),
        (
            r#"EVALUATE ADDCOLUMNS(GENERATESERIES(1, 7), "a", VAR p = [Value] RETURN CALCULATE(SUMX(Sales, Sales[Qty] * 1.5), Prod[Id] = p, Sales[Qty] > 2), "b", VAR p = [Value] RETURN CALCULATE(SUMX(Sales, Sales[Qty] * 1.5), Prod[Id] = p), "c", VAR p = [Value] RETURN CALCULATE(SUMX(Sales, Sales[Qty] * MOD(p, 3)), Prod[Id] = p)) ORDER BY [Value]"#,
            "[[1, 24, 25.5, 17], [2, 15, 16.5, 22], [3, 9, 10.5, 0], [4, 24, 24, 16], [5, 4.5, 7.5, 10], [6, 10.5, 10.5, 0], [7, null, null, null]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], TREATAS({1, 2}, Sales[Prod]), "v", CALCULATE([Amt], KEEPFILTERS(Sales[Qty] > 2))) ORDER BY Cal[Year]"#,
            "[[2021, 80.5], [2022, 100]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], TREATAS({3, 5}, Sales[Prod]), "v", CALCULATE([Amt], KEEPFILTERS(Sales[Qty] > 2))) ORDER BY Cal[Year]"#,
            "[[2021, 33], [2022, 27]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], TREATAS({4, 6}, Sales[Prod]), "v", CALCULATE([Amt], KEEPFILTERS(Sales[Qty] > 2))) ORDER BY Cal[Year]"#,
            "[[2021, 64], [2022, 37]]",
        ),
        (
            r#"EVALUATE CALCULATETABLE(ROW("v", CALCULATE([Amt], FILTER(KEEPFILTERS(VALUES(Sales[Prod])), AND(Sales[Prod] >= 2, Sales[Prod] < 5)))), Prod[Cat] = "K2")"#,
            "[[120.25]]",
        ),
        (
            r#"EVALUATE CALCULATETABLE(ROW("v", CALCULATE([Amt], FILTER(KEEPFILTERS(VALUES(Sales[Prod])), AND(Sales[Prod] >= 2, Sales[Prod] < 5)))), Cal[Month] = 3)"#,
            "[[85]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", CALCULATE([Units], FILTER(KEEPFILTERS(VALUES(Prod[Name])), SEARCH("e", Prod[Name], 1, 0) >= 1))) ORDER BY Cal[Year]"#,
            "[[2021, 7], [2022, 9]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Prod[Id], TREATAS({1, 2, 3}, Prod[Id]), "a", VAR h = MAX(Prod[Id]) RETURN SUMX(FILTER(ALL(Sales), LEN(Sales[Qty] & "") < h && Sales[Weight] > 2), Sales[Weight]), "b", VAR h = VALUES(Prod[Id]) RETURN COUNTROWS(FILTER(ALL(Sales), NOT ISBLANK(Sales[Amount]) && VALUE(LEFT(Sales[Amount] & "", 1)) IN h))) ORDER BY Prod[Id]"#,
            "[[1, null, 4], [2, 24.75, 4], [3, 24.75, 3]]",
        ),
    ]);
}

/// Numbers and texts made of a row, added, averaged, compared or spread.
#[test]
fn numbers_and_texts_made_of_a_row_are_added_and_compared() {
    ask(&[
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MEDIAN(Sales[Qty])) ORDER BY Cal[Year]"#,
            "[[2021, 3.5], [2022, 4]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", PERCENTILE.INC(Sales[Qty], 0.25)) ORDER BY Cal[Year]"#,
            "[[2021, 2.75], [2022, 1.75]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", STDEV.P(Sales[Qty])) ORDER BY Cal[Year]"#,
            "[[2021, 2.1213203435596424], [2022, 2.5708704751503917]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))) ORDER BY Cal[Year]"#,
            "[[2021, 125.5], [2022, 113]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(Sales, Sales[Amount] - Sales[Qty] * RELATED(Prod[Price]))) ORDER BY Cal[Year]"#,
            "[[2021, 75.25], [2022, 65.5]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MAXX(Sales, Sales[Qty] * RELATED(Prod[Price]))) ORDER BY Cal[Year]"#,
            "[[2021, 60], [2022, 56]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", AVERAGEX(FILTER(Sales, Sales[Qty] > 3), Sales[Qty] * Sales[Weight] - 3)) ORDER BY Cal[Year]"#,
            "[[2021, 8.25], [2022, 14.1875]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", SUMX(Sales, VAR a = IF(Sales[Prod] = 1, Sales[Weight] / 4, Sales[Amount] * 2) RETURN a)) ORDER BY Cal[Year]"#,
            "[[2021, 282.3125], [2022, 219.375]]",
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MAXX(Sales, VAR a = Sales[Tag] & "-" & Sales[Qty] RETURN a)) ORDER BY Cal[Year]"#,
            r#"[[2021, "z-4"], [2022, "z-"]]"#,
        ),
        (
            r#"EVALUATE SUMMARIZECOLUMNS(Cal[Year], "v", MINX(Sales, VAR a = RELATED(Prod[Name]) & Sales[Qty] RETURN a)) ORDER BY Cal[Year]"#,
            r#"[[2021, "ant3"], [2022, "2"]]"#,
        ),
    ]);
}

/// Days that leave one out are no period to move by a year: said so, and no figure.
#[test]
fn days_with_holes_are_not_moved_by_a_year() {
    let mut s = session(&shop(0).0);
    let holes = json!("needs dates that follow each other");
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date])))",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], TREATAS({2, 3}, Cal[Month]), \"v\", CALCULATE([Units], DATEADD(Cal[Date], 1, MONTH)))",
    ] {
        assert_eq!(apart(&mut s, q, &holes), None, "{q}");
    }
}

/// Of 6,000 rows in two groups, each value is on 1,000 of a group: the ranks are 1, 1,001 and 2,001.
#[test]
fn many_equal_rows_have_one_place() {
    let mut d = Few::new();
    for i in 0..6_000i64 {
        let tag = text(["a", "b"][i as usize % 2]);
        d.row("Sales", &[("Tag", tag), ("Qty", CellValue::Int(i % 3))]);
    }
    let p = "DEFINE VAR p = SELECTCOLUMNS(Sales, \"g\", Sales[Tag], \"x\", Sales[Qty]) \
             VAR r = ADDCOLUMNS(p, \"k\", RANK(SKIP, p, ORDERBY([x], DESC), PARTITIONBY([g])), \"d\", RANK(DENSE, p, ORDERBY([x], DESC), PARTITIONBY([g])))";
    ask_of(
        &d,
        &[
            (
                &format!("{p} EVALUATE ROW(\"first\", COUNTROWS(FILTER(r, [k] = 1)), \"sum\", SUMX(r, [k]))"),
                json!([[2_000, 6_006_000]]),
            ),
            (
                &format!(
                    "{p} EVALUATE GROUPBY(r, [g], [k], [d], \"n\", COUNTX(CURRENTGROUP(), [x])) ORDER BY [g], [k]"
                ),
                json!([
                    ["a", 1, 1, 1_000],
                    ["a", 1_001, 2, 1_000],
                    ["a", 2_001, 3, 1_000],
                    ["b", 1, 1, 1_000],
                    ["b", 1_001, 2, 1_000],
                    ["b", 2_001, 3, 1_000]
                ]),
            ),
        ],
    );
}

/// Whole numbers past 2^53 have their last digit, added, multiplied, averaged or ranked; amounts and decimal numbers too large
/// for whole numbers of a double are added all the same.
#[test]
fn large_numbers_keep_their_last_digit() {
    let big = 9_007_199_254_740_992i64;
    let mut d = Few::new();
    for (id, cat, n, w) in [
        (1, "k", big, 1.1e15),
        (2, "k", big + 1, 2.2e15),
        (3, "k", 2, 0.5),
        (4, "l", 5, 1.1e16),
    ] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Cat", text(cat))]);
        d.row("Info", &[("Id", CellValue::Int(id))]);
        let cells = [
            ("Prod", CellValue::Int(id)),
            ("Qty", CellValue::Int(n)),
            ("Weight", CellValue::Real(w)),
        ];
        d.row("Sales", &cells);
    }
    let by = |x: &str| format!("EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"x\", {x}) ORDER BY Prod[Cat]");
    let each = |x: &str| format!("EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"x\", {x}) ORDER BY Prod[Id]");
    let places = json!([[1, 2], [2, 1], [3, 4], [4, 3]]);
    ask_of(
        &d,
        &[
            (
                &by("SUMX(VALUES(Prod[Id]), [Units])"),
                json!([["k", 2 * big + 3], ["l", 5]]),
            ),
            (
                &by("SUMX(Sales, Sales[Qty] * Sales[Prod])"),
                json!([["k", 3 * big + 8], ["l", 20]]),
            ),
            (
                &by("SUMX(Sales, VAR q = Sales[Qty] RETURN q * 3 - Sales[Prod])"),
                json!([["k", 6 * big + 3], ["l", 11]]),
            ),
            (
                &by("MAXX(FILTER(Sales, Sales[Qty] <> Sales[Prod]), Sales[Qty] + 2)"),
                json!([["k", big + 3], ["l", 7]]),
            ),
            (
                &by("SUMX(VALUES(Sales[Prod]), [Mass])"),
                json!([["k", 3_300_000_000_000_000.5], ["l", 1.1e16]]),
            ),
            (&each("RANKX(ALL(Prod[Id]), [Units])"), places.clone()),
            (&each("RANKX(ALLSELECTED(Prod[Id]), [Units] + 0)"), places),
        ],
    );
}

/// Texts that differ by case alone are one, in the first one's spelling; a blank is a group and a key of its own; a value looked
/// for is found among others, and a list of values filters another column.
#[test]
fn texts_and_blanks_group_and_are_looked_up_as_one_value() {
    let mut d = Few::new();
    for (qty, tag, amount) in [
        (0, Some("a"), 1),
        (1, Some("A"), 2),
        (2, None, 4),
        (0, Some("b"), 8),
        (1, None, 16),
        (2, Some("a"), 32),
        (1, Some("a"), 64),
        (0, None, 128),
    ] {
        let cells = [
            ("Qty", CellValue::Int(qty)),
            ("Tag", tag.map_or(CellValue::Null, text)),
            ("Amount", CellValue::Decimal(amount * 10_000)),
        ];
        d.row("Sales", &cells);
    }
    for (id, name, cat) in [(0, "none", "x"), (1, "one", "x"), (2, "two", "y")] {
        let cells = [
            ("Id", CellValue::Int(id)),
            ("Name", text(name)),
            ("Cat", text(cat)),
        ];
        d.row("Prod", &cells);
        d.row(
            "Info",
            &[("Id", CellValue::Int(id)), ("Grade", CellValue::Int(2 - id))],
        );
    }
    ask_of(
        &d,
        &[
            (
                "EVALUATE SUMMARIZE(ADDCOLUMNS(Sales, \"x\", IF(Sales[Qty] > 0, Sales[Tag] & Sales[Qty])), Sales[Qty], [x]) \
                 ORDER BY Sales[Qty], [x]",
                json!([[0, null], [1, "1"], [1, "a1"], [2, "2"], [2, "a2"]]),
            ),
            (
                "EVALUATE TOPN(2, GROUPBY(SELECTCOLUMNS(Sales, \"g\", UPPER(Sales[Tag]) & \"!\", \"n\", 1), [g], \"a\", \
                 SUMX(CURRENTGROUP(), [n])), [a], DESC, [g], ASC) ORDER BY [a] DESC, [g]",
                json!([["A!", 4], ["!", 3]]),
            ),
            (
                "EVALUATE SUMMARIZE(Sales, Sales[Qty], \"q\", SUM(Sales[Amount]), \"n\", COUNTROWS(Sales)) ORDER BY Sales[Qty]",
                json!([[0, 137, 3], [1, 82, 3], [2, 36, 2]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Sales[Qty], \"n\", COUNTROWS(SUMMARIZE(Sales, Sales[Tag], Sales[Amount])), \"t\", \
                 COUNTROWS(SUMMARIZE(Sales, Sales[Tag]))) ORDER BY Sales[Qty]",
                json!([[0, 3, 3], [1, 3, 2], [2, 2, 2]]),
            ),
            (
                "EVALUATE ROW(\"a\", SUMX(Sales, LEN(LOOKUPVALUE(Prod[Name], Prod[Id], Sales[Qty], Prod[Cat], \"x\"))), \"b\", \
                 SUMX(Sales, LOOKUPVALUE(Info[Grade], Info[Id], Sales[Qty] + 1, -9)))",
                json!([[21, -15]]),
            ),
            (
                "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"v\", CALCULATE([Amt], TREATAS(VALUES(Prod[Id]), Sales[Qty]), ALL(Prod))) \
                 ORDER BY Prod[Cat]",
                json!([["x", 219], ["y", 36]]),
            ),
            (
                "EVALUATE ROW(\"least\", MINX(FILTER(Sales, NOT ISBLANK(Sales[Tag])), Sales[Tag] & \"\"), \"greatest\", \
                 MAXX(Sales, Sales[Tag] & \"-\" & Sales[Qty]))",
                json!([["a", "b-0"]]),
            ),
        ],
    );
}

/// A calculated column that asks for the row before of the same customer, whichever way it is written, and one whose error
/// names its row.
#[test]
fn a_calculated_column_reads_the_rows_before_its_own() {
    let model = bicraft_tmsl::read(
        r#"{"name": "m", "model": {"tables": [{"name": "Sub", "columns": [
            {"name": "Who", "dataType": "int64", "sourceColumn": "Who"},
            {"name": "Start", "dataType": "int64", "sourceColumn": "Start"},
            {"name": "End", "dataType": "int64", "sourceColumn": "End"}]}]}}"#,
    )
    .unwrap();
    // (who, start, end; the greatest end of the rows that start before, and of the last of them: two of one day are both the last)
    type Row = (i64, i64, i64, Option<i64>, Option<i64>);
    let rows: [Row; 7] = [
        (1, 10, 40, None, None),
        (2, 5, 6, None, None),
        (1, 20, 25, Some(40), Some(40)),
        (1, 30, 31, Some(40), Some(28)),
        (2, 5, 9, None, None),
        (2, 7, 8, Some(9), Some(9)),
        (1, 20, 28, Some(40), Some(40)),
    ];
    let of = |f: fn(&Row) -> i64| rows.iter().map(|r| CellValue::Int(f(r))).collect();
    let columns = [
        ("Who".to_string(), of(|r| r.0)),
        ("Start".to_string(), of(|r| r.1)),
        ("End".to_string(), of(|r| r.2)),
    ];
    for (dax, last) in [
        (
            "VAR S = Sub[Start] RETURN CALCULATE(MAX(Sub[End]), ALLEXCEPT(Sub, Sub[Who]), Sub[Start] < S)",
            false,
        ),
        (
            "VAR S = Sub[Start] RETURN MAXX(TOPN(1, CALCULATETABLE(Sub, ALLEXCEPT(Sub, Sub[Who]), Sub[Start] < S), \
             Sub[Start], DESC), Sub[End])",
            true,
        ),
        (
            "VAR S = Sub[Start] VAR P = TOPN(1, FILTER(CALCULATETABLE(Sub, ALLEXCEPT(Sub, Sub[Who])), Sub[Start] < S), \
             Sub[Start], DESC) RETURN MAXX(P, Sub[End])",
            true,
        ),
    ] {
        let mut ev = super::super::structural::StructEval::new(None, model.clone(), 10_000);
        ev.provide("Sub", rows.len(), &columns, false).unwrap();
        let before = super::answers();
        let (got, left) = super::by_plan(|| ev.column("Sub", dax));
        assert_eq!((left, super::answers() > before), (None, true), "{dax}");
        let got: Vec<Option<i64>> = got
            .unwrap()
            .iter()
            .map(|v| match v {
                CellValue::Real(x) => Some(*x as i64),
                CellValue::Int(n) => Some(*n),
                _ => None,
            })
            .collect();
        let want: Vec<Option<i64>> = rows.iter().map(|r| if last { r.4 } else { r.3 }).collect();
        assert_eq!(got, want, "{dax}");
    }
}

/// A measure that sixty others read, each twice, is worked out once: its value comes at once instead of never.
#[test]
fn measures_that_read_each_other_twice_have_an_answer() {
    let (mut before, mut last) = (3i64, 4i64);
    let mut defined = String::from("DEFINE MEASURE Sales[M0] = 3 MEASURE Sales[M1] = 4");
    for i in 2..=60i64 {
        (before, last) = (last, last - before + i);
        defined += &format!(
            " MEASURE Sales[M{i}] = CALCULATE([M{}]) - [M{}] + {i}",
            i - 1,
            i - 2
        );
    }
    ask_of(
        &Few::new(),
        &[(&format!("{defined} EVALUATE ROW(\"x\", [M60])"), json!([[last]]))],
    );
}

/// A margin made row by row, and a sum beside its year to date, in a table of a report with its total.
#[test]
fn a_table_of_a_report_adds_its_rows_and_its_total_apart() {
    let mut s = session(&shop(0).0);
    let margin = "SUMX(Sales, Sales[Amount] - Sales[Qty] * RELATED(Prod[Price]))";
    for (id, p) in [
        (
            "measure.add",
            json!({"table": "Sales", "name": "Margin", "expression": margin}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let mut shows = |fields: &[&str], rows: Value, totals: Value| {
        let list: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        let before = super::answers();
        let (d, _) = super::by_plan(|| super::super::cells_tests::shown(&mut s, &json!(list), None, false));
        assert!(super::answers() > before, "{fields:?}: not asked of the plan");
        assert_eq!(d["status"], "ok", "{d}");
        let same = |a: &Value, b: &Value| {
            let (a, b) = (a.as_array().unwrap(), b.as_array().unwrap());
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| alike(a, b))
        };
        let of = d["rows"].as_array().unwrap();
        let want = rows.as_array().unwrap();
        assert!(
            of.len() == want.len() && of.iter().zip(want).all(|(a, b)| same(a, b)),
            "{fields:?}: {}",
            d["rows"]
        );
        assert!(same(&d["totals"], &totals), "{fields:?}: {}", d["totals"]);
    };
    shows(
        &["Prod[Cat]", "[Margin]", "[Units]"],
        json!([
            [null, -31.5, 9],
            ["K1", 124, 28],
            ["K2", 30.25, 23],
            ["K3", 18, 5]
        ]),
        json!([null, 140.75, 65]),
    );
    // (a year to date at the total is that of the last day)
    shows(
        &["Cal[Year]", "[Units]", "[YTD]"],
        json!([[2021, 32, 32], [2022, 33, 33]]),
        json!([null, 65, 33]),
    );
}

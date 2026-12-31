//! What Power BI Desktop 2.161.851.0 answered on 2026-12-28 of numbers, dates and formats
//! (`docs/dev/desktop-session.md`), each question asked in every way of answering, the plan by blocks among them.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::batch::by_plan;
use super::same_tests::{EXACT, Few, agree, all_answers, reference, session, var};
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

/// The value of `dax`, which reads the columns `[x]` of a query of its own when it starts with `EVALUATE`, by each way
/// of answering.
fn told(s: &mut Session, dax: &str) -> Vec<(String, Value)> {
    let q = match dax.starts_with("EVALUATE") {
        true => dax.to_string(),
        false => format!("EVALUATE ROW(\"x\", {dax})"),
    };
    let (plan, left) = by_plan(|| evaluate(s, &q, true));
    assert_eq!(left, None, "{q}");
    let mut all = vec![("plan".to_string(), plan)];
    all.extend(all_answers(s, &q));
    all.into_iter()
        .map(|(way, a)| match a {
            Ok(a) => (way, a["results"][0]["rows"][0]["[x]"].clone()),
            Err(e) => (way, json!(format!("error: {e}"))),
        })
        .collect()
}

/// Each question has the answer beside it, whichever way it is answered.
fn answers(s: &mut Session, all: &[(&str, Value)]) {
    let mut wrong = Vec::new();
    for (dax, want) in all {
        for (way, got) in told(s, dax) {
            let same = match (got.as_f64(), want.as_f64()) {
                (Some(a), Some(b)) => a == b,
                _ => got == *want,
            };
            if !same {
                wrong.push(format!("{way}: {dax}\n    {got}, not {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 13:59:59.7 and the last moment of a day in a column, on two dates.
fn moments() -> Session {
    let mut d = Few::new();
    for (qty, at) in [
        (1, 45_000.0 + 50_399.7 / 86_400.0),
        (2, 45_000.0 + 86_399.7 / 86_400.0),
    ] {
        d.row(
            "Sales",
            &[("Qty", CellValue::Int(qty)), ("Ship", CellValue::DateTime(at))],
        );
    }
    session(&d.0)
}

/// The parts of a moment are those of the second it is in; `FORMAT` writes the nearest second (G871).
#[test]
fn parts_of_a_moment_are_cut_and_its_text_is_rounded() {
    let mut s = moments();
    answers(
        &mut s,
        &[
            ("HOUR(TIME(13, 59, 59) + 0.7 / 86400)", json!(13)),
            ("MINUTE(TIME(13, 59, 59) + 0.7 / 86400)", json!(59)),
            ("SECOND(TIME(13, 59, 59) + 0.7 / 86400)", json!(59)),
            // (a time made of its parts gives them back, though the double nearest it may lie under it)
            (
                "SUMX(GENERATESERIES(0, 59), SECOND(TIME(14, 7, [Value])) - [Value])",
                json!(0),
            ),
            (
                "FORMAT(TIME(13, 59, 59) + 0.7 / 86400, \"hh:nn:ss\")",
                json!("14:00:00"),
            ),
            (
                "VAR t = MIN(Sales[Ship]) RETURN HOUR(t) & \":\" & MINUTE(t) & \":\" & SECOND(t) & \" \" & FORMAT(t, \"hh:nn:ss\")",
                json!("13:59:59 14:00:00"),
            ),
            (
                "CONCATENATEX(Sales, HOUR(Sales[Ship]) & \":\" & MINUTE(Sales[Ship]) & \":\" & SECOND(Sales[Ship]), \" \", Sales[Qty])",
                json!("13:59:59 23:59:59"),
            ),
            (
                "CONCATENATEX(Sales, FORMAT(Sales[Ship], \"hh:nn:ss\"), \" \", Sales[Qty])",
                json!("14:00:00 00:00:00"),
            ),
            ("COUNTROWS(FILTER(Sales, HOUR(Sales[Ship]) = 13))", json!(1)),
        ],
    );
}

/// Amounts that a double does not tell apart are ranked, ordered and compared by their ten-thousandths (G914).
#[test]
fn amounts_are_told_apart_by_their_ten_thousandths() {
    let mut d = Few::new();
    for (qty, units) in [
        (1, 900_000_000_000_000_002),
        (2, 900_000_000_000_000_001),
        (3, 10_000),
    ] {
        d.row(
            "Sales",
            &[
                ("Qty", CellValue::Int(qty)),
                ("Amount", CellValue::Decimal(units)),
            ],
        );
    }
    let mut s = session(&d.0);
    let of = |t: &str, a: &str, x: &str| {
        format!(
            "EVALUATE VAR t = {t} RETURN ROW(\"x\", CONCATENATEX(ADDCOLUMNS(t, \"r\", RANK(SKIP, t, ORDERBY({a}, DESC)), \"x\", {x}), \
             Sales[Qty] & \"=\" & [r] & \"/\" & [x], \" \", Sales[Qty], ASC))"
        )
    };
    let summed = "SUMMARIZECOLUMNS(Sales[Qty], \"a\", SUM(Sales[Amount]))";
    let asked = "ADDCOLUMNS(FILTER(VALUES(Sales[Qty]), Sales[Qty] <= 3), \"a\", \
                 CURRENCY(90000000000000) + CURRENCY(SWITCH(Sales[Qty], 1, 0.0002, 2, 0.0001, -1)))";
    let both = json!("1=1/1 2=2/2 3=3/3");
    answers(
        &mut s,
        &[
            (&of(asked, "[a]", "RANKX(t, [a])"), both.clone()),
            (&of(summed, "[a]", "RANKX(t, [a])"), both.clone()),
            (
                &of("Sales", "Sales[Amount]", "RANKX(t, Sales[Amount])"),
                both.clone(),
            ),
            (
                &of(
                    "VALUES(Sales[Qty])",
                    "Sales[Qty], ASC",
                    "RANKX(ALL(Sales[Qty]), CALCULATE(SUM(Sales[Amount])))",
                )
                .replace("ASC, DESC", "ASC"),
                both,
            ),
            (
                "COUNTROWS(FILTER(Sales, Sales[Amount] = MAX(Sales[Amount])))",
                json!(1),
            ),
            (
                "COUNTROWS(FILTER(Sales, Sales[Amount] < MAX(Sales[Amount])))",
                json!(2),
            ),
            (
                "COUNTROWS(TOPN(1, VALUES(Sales[Qty]), CALCULATE(SUM(Sales[Amount]))))",
                json!(1),
            ),
            (
                "CONCATENATEX(Sales, Sales[Qty], \"\", Sales[Amount], ASC)",
                json!("321"),
            ),
        ],
    );
}

/// An average is the sum divided by the count, of `AVERAGEX` as of `AVERAGE`: of 30 products sold 1 to 30 times at 0.1, the
/// four whose sum is rounded up are the first ones (G560).
#[test]
fn an_average_is_the_sum_by_the_count() {
    let mut d = Few::new();
    for id in 1..=30 {
        d.row("Prod", &[("Id", CellValue::Int(id))]);
        for _ in 0..id {
            d.row(
                "Sales",
                &[("Prod", CellValue::Int(id)), ("Weight", CellValue::Real(0.1))],
            );
        }
    }
    let mut s = session(&d.0);
    answers(
        &mut s,
        &[
            (
                "COUNTROWS(TOPN(1, VALUES(Prod[Id]), CALCULATE(AVERAGE(Sales[Weight])), DESC))",
                json!(4),
            ),
            (
                "COUNTROWS(TOPN(1, VALUES(Prod[Id]), CALCULATE(AVERAGEX(Sales, Sales[Weight])), DESC))",
                json!(4),
            ),
            (
                "COUNTROWS(TOPN(1, VALUES(Prod[Id]), CALCULATE(AVERAGEX(Sales, Sales[Weight] + 0)), DESC))",
                json!(4),
            ),
        ],
    );
}

/// The `IF` of an amount and a whole number is an amount: its sum and its average are, and so is a seventh of them (G656).
#[test]
fn a_branch_beside_an_amount_is_one() {
    let mut d = Few::new();
    for (qty, units) in [(2, 90_000), (9, 30_000)] {
        d.row(
            "Sales",
            &[
                ("Qty", CellValue::Int(qty)),
                ("Amount", CellValue::Decimal(units)),
            ],
        );
    }
    let mut s = session(&d.0);
    answers(
        &mut s,
        &[
            (
                "FORMAT(AVERAGEX(Sales, IF(Sales[Qty] = 2, Sales[Qty], Sales[Amount])) / 7, \"0.000000\", \"en-US\")",
                json!("0.357100"),
            ),
            (
                "AVERAGEX(Sales, SWITCH(Sales[Qty], 2, Sales[Qty], Sales[Amount])) / 7",
                json!(0.3571),
            ),
            (
                "SUMX(Sales, IF(Sales[Qty] = 2, 1, Sales[Amount])) / 7",
                json!(0.5714),
            ),
            // (the same through a column that the question makes)
            (
                "AVERAGEX(SELECTCOLUMNS(Sales, \"x\", IF(Sales[Qty] = 2, Sales[Qty], Sales[Amount])), [x]) / 7",
                json!(0.3571),
            ),
            (
                "AVERAGEX(SELECTCOLUMNS(Sales, \"x\", IF(Sales[Qty] = 2, 0.5, Sales[Amount])), [x]) / 7",
                json!(0.25),
            ),
            // (beside a decimal number an amount is a decimal number)
            (
                "AVERAGEX(Sales, IF(Sales[Qty] = 2, 0.5, Sales[Amount])) / 7",
                json!(0.25),
            ),
        ],
    );
    // (in a variable too, by the plan: the evaluator knows no type there)
    let q = "EVALUATE VAR t = ADDCOLUMNS(Sales, \"x\", IF(Sales[Qty] = 2, 1, Sales[Amount])) RETURN ROW(\"x\", SUMX(t, [x]) / 7)";
    let (plan, _) = by_plan(|| evaluate(&mut s, q, true));
    assert_eq!(plan.unwrap()["results"][0]["rows"][0]["[x]"], json!(0.5714));
}

/// `ALLNOBLANKROW` as a filter leaves out the rows without a match (G545).
#[test]
fn allnoblankrow_as_a_filter_leaves_out_what_has_no_match() {
    let mut d = Few::new();
    for (id, cat) in [(1, 1), (2, 1), (3, 2)] {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(id)), ("Cat", CellValue::Int(cat))],
        );
    }
    for (prod, qty) in [(1, 7), (2, 6), (3, 10), (9, 5)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(prod)), ("Qty", CellValue::Int(qty))],
        );
    }
    let mut s = session(&d.0);
    answers(
        &mut s,
        &[
            ("CALCULATE([Units], ALLNOBLANKROW(Prod))", json!(23)),
            ("CALCULATE([Units], ALLNOBLANKROW(Prod[Id]))", json!(23)),
            ("CALCULATE([Units], ALL(Prod))", json!(28)),
            (
                "CALCULATE(CALCULATE([Units], ALLNOBLANKROW(Prod)), Prod[Id] = 1)",
                json!(23),
            ),
            // (the facts are the many side: no row of theirs is without a match)
            ("CALCULATE([Units], ALLNOBLANKROW(Sales))", json!(28)),
            (
                "SUMX(VALUES(Prod[Id]), CALCULATE([Units], ALLNOBLANKROW(Prod)))",
                json!(92),
            ),
        ],
    );
}

/// The deviation of a sample of one is not a number, that of a population of one is 0, that of none is blank; `ROUND` goes by
/// the digits a number is written with; `RATE` finds the rate of a usual loan (G584, G442).
#[test]
fn numbers_at_their_edges() {
    let mut d = Few::new();
    d.row(
        "Sales",
        &[("Qty", CellValue::Int(1)), ("Weight", CellValue::Real(1.005))],
    );
    let mut s = session(&d.0);
    let mut all = Vec::new();
    for f in ["STDEV.S", "VAR.S"] {
        let x = f.replace('.', "X.");
        for e in [
            format!("{f}(Sales[Qty])"),
            format!("{f}(Sales[Weight])"),
            format!("{x}(Sales, Sales[Qty] * 2)"),
        ] {
            all.push((
                format!("VAR x = {e} RETURN IF(ISBLANK(x), \"blank\", x & \"\")"),
                json!("NaN"),
            ));
        }
        all.push((
            format!("ISBLANK(CALCULATE({f}(Sales[Qty]), Sales[Qty] = 5))"),
            json!(true),
        ));
        all.push((
            format!("{}(Sales[Qty])", f.replace('S', "P").replace("PTDEV", "STDEV")),
            json!(0),
        ));
    }
    for (dax, want) in [
        ("FORMAT(STDEV.S(Sales[Qty]), \"0.0\")", json!("NaN")),
        ("ROUND(1.005, 2)", json!(1.01)),
        ("ROUND(-1.005, 2)", json!(-1.01)),
        ("SUMX(Sales, ROUND(Sales[Weight], 2))", json!(1.01)),
        ("ROUNDUP(0.07, 2)", json!(0.07)),
        ("ROUNDDOWN(0.29, 2)", json!(0.29)),
        ("FLOOR(0.3, 0.1)", json!(0.3)),
        ("QUOTIENT(0.6, 0.2)", json!(2)),
        (
            "FORMAT(RATE(360, -1000, 100000), \"0.000000\", \"en-US\")",
            json!("0.009689"),
        ),
        (
            "FORMAT(-1234567.25, \"#,0.00\", \"ar-SA\")",
            json!("-1,234,567.25"),
        ),
        (
            "FORMAT(DATE(2025, 3, 1), \"Short Date\", \"ar-SA\")",
            json!("01/03/2025"),
        ),
        (
            "FORMAT(-1234567.25, \"#,0.00\", \"ar-MA\")",
            json!("-1,234,567.25"),
        ),
        (
            "FORMAT(DATE(2025, 3, 1), \"Short Date\", \"ar-MA\")",
            json!("01-03-2025"),
        ),
        (
            "FORMAT(-1234567.25, \"#,0.00\", \"he-IL\")",
            json!("-1,234,567.25"),
        ),
        (
            "FORMAT(DATE(2025, 3, 1), \"Short Date\", \"he-IL\")",
            json!("01/03/2025"),
        ),
    ] {
        all.push((dax.to_string(), want));
    }
    let all: Vec<(&str, Value)> = all.iter().map(|(d, w)| (d.as_str(), w.clone())).collect();
    answers(&mut s, &all);
}

/// A few sales whose moments have fractions of a second, whose amounts are neighbours that a double does not tell apart, and whose
/// weights are halves at some decimal.
fn drawn(r: &mut Rng) -> Session {
    let mut d = Few::new();
    for id in 1..=6 {
        let cat = CellValue::Int(id % 3);
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Cat", cat)]);
    }
    let large = r.chance(50);
    for i in 0..40 + r.below(80) as i64 {
        let second = r.below(86_400) as f64;
        let fraction = *r.pick(&[0.0, 0.0, 0.2, 0.499, 0.5, 0.7, 0.9994, 0.9996]);
        let at = 45_000.0 + r.below(3) as f64 + (second + fraction) / 86_400.0;
        let units = match large {
            true => 900_000_000_000_000_000 + r.below(6) as i64 - 3,
            false => r.below(9_000_000) as i64 - 4_000_000,
        };
        let weight = (r.below(4_000) as f64 - 1_500.0) / *r.pick(&[10.0, 200.0, 1_000.0]);
        let mut row = vec![
            ("Prod", CellValue::Int(r.below(8) as i64)),
            ("Qty", CellValue::Int(i % 7)),
            ("Ship", CellValue::DateTime(at)),
            ("Amount", CellValue::Decimal(units)),
            ("Weight", CellValue::Real(weight)),
        ];
        let blank = r.below(12) as usize;
        row.retain(|(n, _)| ["Prod", "Qty", "Ship", "Amount", "Weight"].get(blank) != Some(n));
        d.row("Sales", &row);
    }
    session(&d.0)
}

/// What these answers changed is drawn at random: each question has one answer, whichever way it is given.
#[test]
fn questions_of_moments_amounts_and_averages_have_one_answer() {
    let cases = var("BICRAFT_FUZZ_CASES", 120);
    let start = var("BICRAFT_FUZZ_SEED", 0x0988_0001);
    let mut wrong: Vec<String> = Vec::new();
    for m in 0..cases.div_ceil(12) {
        let mut r = Rng(start.wrapping_mul(1_000).wrapping_add(m));
        let mut s = drawn(&mut r);
        for _ in 0..12 {
            let part = *r.pick::<&str>(&[
                "HOUR(Sales[Ship])",
                "MINUTE(Sales[Ship])",
                "SECOND(Sales[Ship])",
                "FORMAT(Sales[Ship], \"hh:nn:ss\")",
                "FORMAT(Sales[Ship], \"yyyy-mm-dd hh\")",
                "FORMAT(Sales[Ship], \"Short Date\")",
                "ROUND(Sales[Weight], 2)",
                "ROUND(Sales[Weight], 0)",
                "ROUND(Sales[Weight] * 1.1, 1)",
            ]);
            let value = *r.pick::<&str>(&[
                "SUM(Sales[Amount])",
                "MAX(Sales[Amount])",
                "AVERAGE(Sales[Weight])",
                "AVERAGEX(Sales, Sales[Weight])",
                "AVERAGEX(Sales, Sales[Weight] * 3)",
                "AVERAGEX(Sales, 0.1)",
                "AVERAGEX(Sales, IF(Sales[Qty] > 3, Sales[Qty], Sales[Amount])) / 7",
                "SUMX(Sales, SWITCH(Sales[Qty], 1, 5, 2, Sales[Amount], Sales[Qty])) / 7",
                "STDEV.S(Sales[Weight])",
                "VAR.S(Sales[Qty])",
                "STDEVX.S(Sales, Sales[Weight] + 1)",
                "CALCULATE(SUM(Sales[Qty]), ALLNOBLANKROW(Prod))",
                "CALCULATE(SUM(Sales[Qty]), ALLNOBLANKROW(Prod[Cat]))",
                "SUMX(Sales, ROUND(Sales[Weight], 2))",
            ]);
            let key = *r.pick::<&str>(&["Sales[Qty]", "Sales[Prod]", "Prod[Cat]"]);
            let op = *r.pick::<&str>(&["=", "<", ">=", "<>"]);
            let q = match r.below(10) {
                0 => format!("SUMMARIZECOLUMNS({key}, \"x\", {value})"),
                1 => format!("ADDCOLUMNS(VALUES({key}), \"x\", CALCULATE({value}))"),
                2 => format!("TOPN(3, ADDCOLUMNS(VALUES({key}), \"x\", CALCULATE({value})), [x], DESC)"),
                3 => format!("ADDCOLUMNS(VALUES({key}), \"x\", RANKX(ALL({key}), CALCULATE({value})))"),
                4 => format!(
                    "VAR t = SUMMARIZECOLUMNS({key}, \"a\", {value}) RETURN ADDCOLUMNS(t, \"x\", RANK(DENSE, t, ORDERBY([a], DESC)))"
                ),
                5 => format!(
                    "ROW(\"x\", COUNTROWS(FILTER(Sales, Sales[Amount] {op} MAXX(ALL(Sales), Sales[Amount]))))"
                ),
                6 => format!(
                    "ADDCOLUMNS(VALUES({key}), \"x\", CALCULATE(COUNTROWS(Sales), FILTER(ALL(Sales[Amount]), Sales[Amount] {op} MAX(Sales[Amount]))))"
                ),
                7 => format!(
                    "ROW(\"x\", SUMX(Sales, VAR a = Sales[Amount] RETURN COUNTROWS(FILTER(Sales, Sales[Amount] {op} a))))"
                ),
                8 => format!(
                    "SUMMARIZECOLUMNS({key}, \"x\", SUMX(FILTER(VALUES(Prod[Id]), CALCULATE(MAX(Sales[Amount])) {op} MAXX(ALL(Sales), Sales[Amount])), 1))"
                ),
                _ => format!(
                    "GROUPBY(ADDCOLUMNS(Sales, \"p\", {part}), [p], \"x\", COUNTX(CURRENTGROUP(), [p]))"
                ),
            };
            let q = format!("EVALUATE {q}");
            let want = reference(&mut s, &q);
            let (plan, left) = by_plan(|| evaluate(&mut s, &q, true));
            assert_eq!(left, None, "{q}");
            for (way, got) in [("plan", plan), ("engine", evaluate(&mut s, &q, true))] {
                if !agree(&want, &got, false, EXACT) && wrong.len() < 5 {
                    wrong.push(format!("{way}, model {m}: {q}\n  {got:?}\n  not {want:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

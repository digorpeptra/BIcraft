//! Expressions of texts and dates in the plan by blocks: random ones over random models, each of whose values is as
//! the general evaluator's, whichever way it was computed (by value, by set of values or by row).
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::super::same_tests::{EXACT, apart, plain, reference, session, unanswered, var, wider};
use super::super::super::storage_fuzz::Rng;
use super::super::tests::{as_the_reference, by_blocks};

/// A text, of the columns `texts` and `numbers`.
fn text(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(20) {
        return (*r.pick(&[
            "Sales[Tag]",
            "Sales[Tag]",
            "RELATED(Prod[Name])",
            "RELATED(Cat[Name])",
            "FORMAT(Sales[Date], \"yyyy-mm-dd\")",
            "\"a-b 1\"",
            "\"é😀\"",
            "BLANK()",
        ]))
        .to_string();
    }
    let d = depth - 1;
    let k = r.below(5) as i64 - 1;
    match r.below(17) {
        0 => format!("LEFT({}, {})", text(r, d), number(r, d)),
        1 => format!("RIGHT({}, {k})", text(r, d)),
        2 => format!("MID({}, {}, {k})", text(r, d), number(r, d)),
        3 => format!("REPLACE({}, {}, {k}, {})", text(r, d), 1 + r.below(3), text(r, 0)),
        4 => format!("REPT({}, {k})", text(r, d)),
        5 => format!(
            "SUBSTITUTE({}, \"a\", {}, {})",
            text(r, d),
            text(r, 0),
            1 + r.below(2)
        ),
        6 => format!("SUBSTITUTE({}, {}, \"\")", text(r, d), text(r, 0)),
        7 => format!("TRIM(\" \" & {} & \"  \")", text(r, d)),
        8 => format!("UPPER({}) & LOWER({})", text(r, d), text(r, d)),
        9 => format!("CONCATENATE({}, {})", text(r, d), number(r, d)),
        10 => format!("IFERROR({}, {})", text(r, d), text(r, d)),
        11 => format!("IF({}, {}, {})", test(r, d), text(r, d), text(r, d)),
        12 => format!(
            "VAR t = {} VAR n = {} RETURN LEFT(t, 1) & n & t",
            text(r, d),
            number(r, d)
        ),
        13 => format!("COALESCE({}, {})", text(r, d), text(r, d)),
        14 => format!("Sales[Qty] & \"/\" & {}", text(r, d)),
        15 => format!("Sales[Date] & {}", text(r, d)),
        _ => format!("{} & {}", text(r, d), text(r, d)),
    }
}

fn number(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(30) {
        return (*r.pick(&["1", "2", "Sales[Qty]", "Sales[Weight]", "BLANK()"])).to_string();
    }
    let d = depth - 1;
    match r.below(9) {
        0 => format!("LEN({})", text(r, d)),
        1 => format!("SEARCH(\"?\", {}, 1, 1)", text(r, d)),
        2 => format!("FIND(\"b\", {}, {}, 0)", text(r, d), 1 + r.below(2)),
        3 => format!("SEARCH({}, {})", text(r, 0), text(r, d)),
        4 => format!("WEEKNUM(Sales[Date], {})", 1 + r.below(3)),
        5 => format!("WEEKDAY(Sales[Ship], {})", 1 + r.below(3)),
        6 => format!(
            "{}(Sales[Ship] + 0.37)",
            r.pick(&["HOUR", "MINUTE", "SECOND", "DAY", "MONTH", "YEAR", "QUARTER"])
        ),
        7 => format!("IFERROR({}, 1)", number(r, d)),
        _ => format!("({} + {})", number(r, d), number(r, d)),
    }
}

fn test(r: &mut Rng, depth: u32) -> String {
    let op = *r.pick(&["=", "==", "<>", "<", ">="]);
    match r.below(5) {
        0 => format!("EXACT({}, {})", text(r, depth), text(r, depth)),
        1 => format!("CONTAINSSTRINGEXACT({}, {})", text(r, depth), text(r, 0)),
        2 => format!("CONTAINSSTRING({}, \"a*b\")", text(r, depth)),
        3 => format!("ISERROR({})", number(r, depth)),
        _ => format!("{} {op} {}", text(r, depth), text(r, depth)),
    }
}

#[test]
fn texts_are_the_general_evaluators() {
    let cases = var("BICRAFT_FUZZ_CASES", 200);
    let start = var("BICRAFT_FUZZ_SEED", 0x0886);
    let (mut wrong, mut taken, mut answered) = (Vec::new(), 0u64, 0u64);
    let mut left: std::collections::BTreeMap<String, u64> = Default::default();
    for m in 0..cases.div_ceil(20) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        // (the second kind has whole numbers a double does not hold, and texts that are numbers)
        let d = if m % 2 == 0 { plain(&mut r) } else { wider(&mut r) };
        let mut s = session(&d);
        for _ in 0..20 {
            let (a, b) = (text(&mut r, 3), number(&mut r, 2));
            // (an error of a row that is caught leaves the others to be compared; of the others the first is told)
            let (a, b) = match r.below(4) {
                0 => (a, b),
                _ => (format!("IFERROR({a}, \"error\")"), format!("IFERROR({b}, -1)")),
            };
            let p = format!("SELECTCOLUMNS(Sales, \"g0\", {a}, \"g1\", {b}, \"n\", 1)");
            let q = match r.below(4) {
                0 => format!("EVALUATE {p}"),
                1 => format!("DEFINE VAR p = {p} EVALUATE DISTINCT(SELECTCOLUMNS(p, \"g0\", [g0]))"),
                2 => format!("DEFINE VAR p = {p} EVALUATE FILTER(p, {})", test(&mut r, 1)),
                _ => format!(
                    "DEFINE VAR p = {p} EVALUATE GROUPBY(p, [g0], \"a0\", SUMX(CURRENTGROUP(), [n]), \"a1\", MAXX(CURRENTGROUP(), [g1]))"
                ),
            };
            let (got, why) = by_blocks(&mut s, &q);
            if let Some(why) = why {
                *left.entry(why).or_default() += 1;
                continue;
            }
            taken += 1;
            let reference = reference(&mut s, &q);
            if unanswered(&reference) {
                continue;
            }
            answered += u64::from(reference.is_ok());
            if !as_the_reference(&reference, &got, false) {
                let (want, got) = apart(&reference, &got, EXACT);
                wrong.push(format!(
                    "seed {seed}\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
        if wrong.len() >= 3 {
            break;
        }
    }
    println!("taken {taken}, answered {answered} of {cases}; left: {left:#?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(left.is_empty(), "left to the evaluator: {left:#?}");
    assert!(answered * 3 > cases, "{answered} answered of {cases}");
}

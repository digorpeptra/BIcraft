//! Members folded by the plan ([`super::run`]) against the general evaluator: the same question in several
//! wordings, each folded without a list of its pairs; and random folds, their members' values made of a few aggregations,
//! blank or not where a member has no row. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use std::collections::BTreeMap;

use super::super::same_tests::{
    Data, Draw, EXACT, Few, agree, apart, plain, reference, session, unanswered, var,
};
use super::super::storage_fuzz::Rng;
use super::run::{TIMES, folded_hits, left_at};
use super::tests::{by_blocks, only_by_type};

/// Questions of the members of `#`, each in several wordings.
const ASKED: &[&[&str]] = &[
    &[
        "AVERAGEX(VALUES(#), CALCULATE(SUM(Sales[Qty])))",
        "AVERAGEX(VALUES(#), VAR s = CALCULATE(SUM(Sales[Qty])) RETURN s)",
        "AVERAGEX(ADDCOLUMNS(VALUES(#), \"s\", CALCULATE(SUM(Sales[Qty]))), [s])",
        "VAR t = VALUES(#) RETURN AVERAGEX(t, CALCULATE(SUM(Sales[Qty])))",
        "AVERAGEX(FILTER(VALUES(#), NOT(ISBLANK(CALCULATE(SUM(Sales[Qty]))))), CALCULATE(SUM(Sales[Qty])))",
    ],
    &[
        "COUNTROWS(FILTER(VALUES(#), CALCULATE(COUNTROWS(Sales)) > 2))",
        "SUMX(VALUES(#), IF(CALCULATE(COUNTROWS(Sales)) > 2, 1))",
        "COUNTX(VALUES(#), IF(CALCULATE(COUNTROWS(Sales)) > 2, 1))",
        "COUNTROWS(FILTER(ADDCOLUMNS(VALUES(#), \"n\", CALCULATE(COUNTROWS(Sales))), [n] > 2))",
        "VAR t = ADDCOLUMNS(VALUES(#), \"n\", CALCULATE(COUNTROWS(Sales))) RETURN COUNTROWS(FILTER(t, 2 < [n]))",
    ],
    &[
        "VAR w = AVERAGEX(VALUES(#), CALCULATE(SUM(Sales[Amount]))) RETURN COUNTROWS(FILTER(VALUES(#), CALCULATE(SUM(Sales[Amount])) > w))",
        "VAR w = AVERAGEX(VALUES(#), CALCULATE(SUM(Sales[Amount]))) RETURN SUMX(VALUES(#), IF(CALCULATE(SUM(Sales[Amount])) > w, 1))",
        "VAR t = ADDCOLUMNS(VALUES(#), \"s\", CALCULATE(SUM(Sales[Amount]))) VAR w = AVERAGEX(t, [s]) RETURN COUNTROWS(FILTER(t, [s] > w))",
        "VAR w = AVERAGEX(VALUES(#), CALCULATE(SUM(Sales[Amount]))) RETURN COUNTX(FILTER(VALUES(#), w < CALCULATE(SUM(Sales[Amount]))), 1)",
        "VAR w = AVERAGEX(VALUES(#), CALCULATE(SUM(Sales[Amount]))) RETURN COUNTROWS(FILTER(VALUES(#), VAR s = CALCULATE(SUM(Sales[Amount])) RETURN s > w))",
    ],
    &[
        "SUMX(VALUES(#), VAR a = CALCULATE(SUM(Sales[Qty])) VAR n = CALCULATE(COUNTROWS(Sales)) RETURN IF(n > 1, a / n, a * 2))",
        "SUMX(VALUES(#), IF(CALCULATE(COUNTROWS(Sales)) > 1, CALCULATE(SUM(Sales[Qty])) / CALCULATE(COUNTROWS(Sales)), CALCULATE(SUM(Sales[Qty])) * 2))",
        "SUMX(ADDCOLUMNS(VALUES(#), \"a\", CALCULATE(SUM(Sales[Qty])), \"n\", CALCULATE(COUNTROWS(Sales))), IF([n] > 1, [a] / [n], [a] * 2))",
        "SUMX(VALUES(#), CALCULATE(VAR a = SUM(Sales[Qty]) VAR n = COUNTROWS(Sales) RETURN SWITCH(TRUE(), n > 1, a / n, a * 2)))",
        "VAR t = VALUES(#) RETURN SUMX(t, VAR n = CALCULATE(COUNTROWS(Sales)) RETURN IF(NOT(n > 1), CALCULATE(SUM(Sales[Qty])) * 2, CALCULATE(SUM(Sales[Qty])) / n))",
    ],
    &[
        "SUMX(VALUES(#), VAR w = CALCULATE(MAX(Sales[Qty])) RETURN CALCULATE(COUNTROWS(Sales), Sales[Qty] = w))",
        "SUMX(VALUES(#), VAR w = CALCULATE(MAX(Sales[Qty])) RETURN CALCULATE(COUNTROWS(Sales), KEEPFILTERS(Sales[Qty] = w)))",
        "SUMX(ADDCOLUMNS(VALUES(#), \"w\", CALCULATE(MAX(Sales[Qty]))), VAR w = [w] RETURN CALCULATE(COUNTROWS(Sales), Sales[Qty] = w))",
        "SUMX(VALUES(#), VAR w = CALCULATE(MAX(Sales[Qty])) RETURN CALCULATE(COUNTROWS(Sales), w = Sales[Qty]))",
        "VAR t = VALUES(#) RETURN SUMX(t, VAR w = CALCULATE(MAX(Sales[Qty])) VAR n = CALCULATE(COUNTROWS(Sales), Sales[Qty] >= w) RETURN n)",
    ],
    &[
        "MAXX(VALUES(#), DIVIDE(CALCULATE(SUM(Sales[Qty])), CALCULATE(SUM(Sales[Qty]), ALL(#))))",
        "MAXX(VALUES(#), CALCULATE(SUM(Sales[Qty])) / CALCULATE(SUM(Sales[Qty]), REMOVEFILTERS(#)))",
        "VAR a = CALCULATE(SUM(Sales[Qty]), ALL(#)) RETURN MAXX(VALUES(#), DIVIDE(CALCULATE(SUM(Sales[Qty])), a))",
        "MAXX(ADDCOLUMNS(VALUES(#), \"s\", CALCULATE(SUM(Sales[Qty])), \"a\", CALCULATE(SUM(Sales[Qty]), ALL(#))), DIVIDE([s], [a]))",
        "VAR t = VALUES(#) VAR a = CALCULATE(SUM(Sales[Qty]), ALL(#)) RETURN MAXX(t, VAR s = CALCULATE(SUM(Sales[Qty])) RETURN DIVIDE(s, a))",
    ],
    &[
        "SUMX(VALUES(#), CALCULATE(MAXX(VALUES(Sales[Date]), CALCULATE(SUM(Sales[Qty])))))",
        "SUMX(VALUES(#), CALCULATE(MAXX(ADDCOLUMNS(VALUES(Sales[Date]), \"s\", CALCULATE(SUM(Sales[Qty]))), [s])))",
        "SUMX(ADDCOLUMNS(VALUES(#), \"m\", CALCULATE(MAXX(VALUES(Sales[Date]), CALCULATE(SUM(Sales[Qty]))))), [m])",
        "VAR t = VALUES(#) RETURN SUMX(t, VAR m = CALCULATE(MAXX(VALUES(Sales[Date]), CALCULATE(SUM(Sales[Qty])))) RETURN m)",
        "SUMX(VALUES(#), CALCULATE(VAR u = VALUES(Sales[Date]) RETURN MAXX(u, CALCULATE(SUM(Sales[Qty])))))",
    ],
];

/// A question is folded in every wording or, where its model is one the scans do not fold, in none; and gives what
/// the general evaluator does.
#[test]
fn a_fold_does_not_depend_on_its_wording() {
    let (mut wrong, mut asked, mut whole) = (Vec::new(), 0, 0);
    for seed in [1_000, 11_035, 121_039, 202_072] {
        let d: Data = plain(&mut Rng(seed));
        let mut s = session(&d);
        for wordings in ASKED {
            for (member, by) in [
                ("Sales[Tag]", "SUMMARIZECOLUMNS(Cal[Month], \"a\", ?)"),
                ("Prod[Id]", "SUMMARIZECOLUMNS(Cal[Month], \"a\", ?)"),
                ("Sales[Tag]", "ROW(\"a\", ?)"),
            ] {
                let mut left = Vec::new();
                for m in *wordings {
                    let q = format!("EVALUATE {}", by.replace('?', &m.replace('#', member)));
                    let (before, _) = (folded_hits(), left_at());
                    let (got, why) = by_blocks(&mut s, &q);
                    if why.is_some() || folded_hits() == before {
                        left.push(format!("{seed} {q}\n  line {}, {why:?}", left_at()));
                        continue;
                    }
                    let want = reference(&mut s, &q);
                    if !agree(&want, &got, false, EXACT) {
                        wrong.push(format!("{seed} {q}\n  {:?}", apart(&want, &got, EXACT)));
                    }
                }
                asked += 1;
                whole += usize::from(left.is_empty());
                if left.len() < wordings.len() {
                    wrong.extend(left);
                }
            }
        }
    }
    println!("{whole} of {asked} folded in every wording");
    let few = wrong.iter().take(12).cloned().collect::<Vec<_>>().join("\n");
    assert!(wrong.is_empty(), "{} wrong:\n{few}", wrong.len());
    assert!(whole * 2 > asked, "{whole} of {asked}");
}

/// Members' sums taken a whole number of times, added and taken from one another are those of the cell; times a decimal
/// number, they are not: each member's is rounded.
#[test]
fn whole_times_of_sums_are_those_of_the_cell() {
    let mut s = session(&plain(&mut Rng(12_053)));
    for (from_cells, x) in [
        (true, "CALCULATE(SUM(Sales[Amount])) * 2"),
        (
            true,
            "3 * CALCULATE(SUM(Sales[Qty])) - CALCULATE(COUNTROWS(Sales))",
        ),
        (
            true,
            "CALCULATE(SUM(Sales[Amount])) - CALCULATE(SUM(Sales[Amount])) * 4",
        ),
        (false, "CALCULATE(SUM(Sales[Amount])) * 1.37"),
        (false, "CALCULATE(SUM(Sales[Qty])) * 2 + 1"),
        (
            false,
            "CALCULATE(SUM(Sales[Amount])) - CALCULATE(SUM(Sales[Qty]))",
        ),
        (false, "CALCULATE(SUM(Sales[Weight])) * 2"),
        (false, "CALCULATE(MAX(Sales[Qty])) * 2"),
    ] {
        for member in ["Prod[Id]", "Sales[Tag]"] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", SUMX(VALUES({member}), {x}))");
            let before = TIMES.with(std::cell::Cell::get);
            let (got, why) = by_blocks(&mut s, &q);
            assert!(why.is_none(), "{why:?}: {q}");
            assert_eq!(TIMES.with(std::cell::Cell::get) > before, from_cells, "{q}");
            assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
        }
    }
}

/// Decimal numbers that add up past the whole numbers a double holds are added as decimal ones: their type says so, not
/// their values.
#[test]
fn large_decimal_values_are_folded() {
    let mut d = Few(plain(&mut Rng(1_000)));
    for (i, v) in d.cells("Sales", "Weight").iter_mut().enumerate() {
        *v = bicraft_vertipaq::CellValue::Real((i % 11) as f64 * 1.1e15 + 0.5);
    }
    let mut s = session(&d.0);
    let w = "CALCULATE(SUM(Sales[Weight]))";
    for m in [
        format!("SUMX(VALUES(Sales[Tag]), VAR a = {w} VAR n = CALCULATE(COUNTROWS(Sales)) RETURN IF(n > 1, a / n, a * 2))"),
        "SUMX(VALUES(Sales[Tag]), VAR w = CALCULATE(AVERAGE(Sales[Weight])) RETURN CALCULATE(SUM(Sales[Weight]), Sales[Weight] > w))".into(),
        format!("SUMX(VALUES(Sales[Tag]), CALCULATE(MAXX(VALUES(Prod[Id]), {w})))"),
        format!("AVERAGEX(VALUES(Sales[Tag]), COALESCE({w}, 2.5))"),
    ] {
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"a\", {m})"),
            format!("EVALUATE ROW(\"a\", {m})"),
        ] {
            let before = folded_hits();
            let (got, why) = by_blocks(&mut s, &q);
            assert!(why.is_none() && folded_hits() > before, "{q}: {why:?}, line {}", left_at());
            let want = reference(&mut s, &q);
            assert!(agree(&want, &got, false, EXACT), "{q}\n{:?}", apart(&want, &got, EXACT));
        }
    }
}

/// An aggregation of a member's rows, some of them under a filter or beside a number of the member.
fn leaf(r: &mut Draw, k: &str) -> String {
    let x = *r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]);
    let agg = *r.pick(&[
        "SUM",
        "SUM",
        "SUM",
        "AVERAGE",
        "MIN",
        "MAX",
        "COUNT",
        "DISTINCTCOUNT",
    ]);
    let op = *r.pick(&["<", "<=", "=", "==", ">=", ">"]);
    let of = *r.pick(&["AVERAGE", "MIN", "MAX"]);
    let c = r.group();
    match r.below(12) {
        0..=4 => format!("CALCULATE({agg}({x}))"),
        5 | 6 => "CALCULATE(COUNTROWS(Sales))".into(),
        7 => (*r.pick(&["[Units]", "[Net]", "[Mean]"])).into(),
        8 => format!("CALCULATE({agg}({x}), KEEPFILTERS(Sales[Tag] <> \"ab\"))"),
        9 => format!("CALCULATE({agg}({x}), ALL({k}))"),
        10 => format!("CALCULATE({agg}({x}), REMOVEFILTERS({c}))"),
        _ => format!("(VAR w = CALCULATE({of}({x})) RETURN CALCULATE({agg}(Sales[Qty]), {x} {op} w))"),
    }
}

/// What a member gives: a function of a few aggregations, a cell's value and the member itself.
fn function(r: &mut Draw, k: &str, depth: u32) -> String {
    let n = r.below(5);
    if depth == 0 {
        return leaf(r, k);
    }
    let d = depth - 1;
    match r.below(12) {
        0..=2 => leaf(r, k),
        3 => format!("({} + {n})", function(r, k, d)),
        4 => format!(
            "({} {} {})",
            function(r, k, d),
            r.pick(&["+", "-", "*"]),
            function(r, k, d)
        ),
        5 => format!("DIVIDE({}, {})", function(r, k, d), function(r, k, d)),
        6 => format!(
            "IF({} > {n}, {}, {})",
            function(r, k, d),
            function(r, k, d),
            function(r, k, d)
        ),
        7 => format!("IF({} > {n}, {})", function(r, k, d), function(r, k, d)),
        8 => format!("COALESCE({}, {n})", function(r, k, d)),
        9 => format!("(VAR v = {} RETURN IF(v < {n}, v, {n} - v))", function(r, k, d)),
        10 => format!("IF(ISBLANK({k}), {n}, {})", function(r, k, d)),
        _ => format!("IF(ISBLANK({}), {n}, limit)", function(r, k, d)),
    }
}

/// An iterator over the members of a column, whatever the way they are listed.
fn iterator(r: &mut Draw, depth: u32) -> String {
    let k = r.group();
    let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
    let n = r.below(5);
    let op = *r.pick(&["<", "<=", ">", ">", "=", "<>"]);
    let mut list = match r.below(8) {
        0 => format!("DISTINCT({k})"),
        1 => format!("SUMMARIZE(Sales, {k})"),
        _ => format!("VALUES({k})"),
    };
    if r.chance(30) {
        list = format!("FILTER({list}, {} {op} {n})", function(r, k, 1));
    }
    let body = match depth > 0 && r.chance(25) {
        true => {
            let inside = iterator(r, depth - 1);
            match r.below(3) {
                0 => format!("IF(CALCULATE({inside}) > {n}, 1, {n})"),
                _ => format!("CALCULATE({inside})"),
            }
        }
        false => function(r, k, 2),
    };
    match r.below(6) {
        0 => format!("COUNTROWS(FILTER({list}, {body} {op} {n}))"),
        1 => format!("COUNTROWS(FILTER({list}, {body} {op} limit))"),
        2 => format!("{f}(ADDCOLUMNS({list}, \"x\", {body}), [x])"),
        _ => format!("{f}({list}, {body})"),
    }
}

#[test]
fn folds_answer_as_the_general_evaluator() {
    const PER_MODEL: u64 = 24;
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0868_1001);
    let (mut wrong, mut left) = (Vec::new(), BTreeMap::<String, usize>::new());
    let (mut asked, mut folded, mut unknown) = (0u32, 0u32, 0u32);
    let mut lines = BTreeMap::<u32, (usize, String)>::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_mul(1_000).wrapping_add(m);
        let mut r = Rng(seed);
        let d: Data = plain(&mut r);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for i in 0..PER_MODEL {
            let measure = format!("VAR limit = [Units] RETURN {}", iterator(&mut r, 1));
            let (g, h) = (r.group(), r.group());
            let q = match r.below(6) {
                0 => format!("EVALUATE ROW(\"a\", {measure})"),
                1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({measure}))"),
                2 if g != h => format!("EVALUATE SUMMARIZECOLUMNS({g}, {h}, \"a\", {measure})"),
                3 => format!(
                    "EVALUATE SUMMARIZECOLUMNS({g}, TREATAS({{\"ab\", \"x\", BLANK()}}, Sales[Tag]), \"a\", {measure})"
                ),
                _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {measure})"),
            };
            let (before, _) = (folded_hits(), left_at());
            let (got, why) = by_blocks(&mut s, &q);
            asked += 1;
            folded += u32::from(folded_hits() > before);
            if folded_hits() == before {
                lines.entry(left_at()).or_insert((0, q.clone())).0 += 1;
            }
            if let Some(why) = why {
                *left.entry(why.chars().take(90).collect()).or_default() += 1;
                continue;
            }
            let want = reference(&mut s, &q);
            if unanswered(&want) {
                unknown += 1;
            } else if !agree(&want, &got, false, EXACT) && !only_by_type(&mut s, &q, &want, false) {
                let (want, got) = apart(&want, &got, EXACT);
                wrong.push(format!(
                    "seed {seed} query {i}\n  {q}\n  reference {want}\n  got       {got}"
                ));
            }
        }
        if wrong.len() >= var("BICRAFT_FUZZ_FAILURES", 3) as usize {
            break;
        }
    }
    println!(
        "{asked} asked, {folded} folded, {unknown} without a reference; left: {left:#?}\nnot folded, by line: {lines:#?}"
    );
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(left.is_empty(), "left to the evaluator: {left:#?}");
    assert!(
        folded * 4 > asked || !super::tests::ways_are_counted(),
        "{folded} of {asked} folded"
    );
}

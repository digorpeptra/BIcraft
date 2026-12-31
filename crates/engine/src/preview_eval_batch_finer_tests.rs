//! Levels of subtotals added up from finer ones ([`super::run`], `preview_eval_batch_finer.rs`) against the general evaluator:
//! measures that add up over what is rolled up, that depend on none of it, and that do neither; and random ones.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::same_tests::{
    Data, Draw, EXACT, apart, plain, reference, session, unanswered, whole_of_them, wider,
};
use super::super::storage_fuzz::Rng;
use super::joined_tests::measure;
use super::run::finer::from_finer_hits;
use super::tests::{as_the_reference, by_blocks, compared, ways_are_counted};

/// What the rows of a cell add up to, whatever they are grouped by: a value of each row, some rows, those up to a day of the cell.
const ADDED: &[&str] = &[
    "MINX(FILTER(Sales, Sales[Qty] > 1), Sales[Weight] - Sales[Qty])",
    "MAXX(Sales, Sales[Amount] * 2)",
    "SUMX(Sales, Sales[Amount] * Sales[Qty])",
    "COUNTROWS(FILTER(Sales, Sales[Qty] * 2 > Sales[Weight]))",
    "SUMX(Sales, VAR q = Sales[Qty] RETURN CALCULATE(COUNTROWS(Sales), ALLEXCEPT(Sales, Sales[Tag]), Sales[Qty] > q))",
    // (an expression the store does not take)
    "VAR d = MAX(Cal[Date]) RETURN CALCULATE(SUMX(Sales, Sales[Weight] * Sales[Qty] * COUNTROWS(ALL(Prod))), ALL(Cal), Cal[Date] <= d)",
    "VAR d = MAX(Cal[Date]) RETURN CALCULATE(MAX(Sales[Amount]), ALL(Cal), Cal[Date] <= d)",
    "COUNTROWS(FILTER(VALUES(Prod[Id]), CALCULATE(SUM(Sales[Qty])) > 1))",
    "COUNTROWS(FILTER(Prod, CALCULATE(COUNTROWS(Sales)) > 0))",
];

/// What does not add up, asks by what the cells are told, or is left to the store.
const OTHERS: &[&str] = &[
    // (these add up: the store does it, in a scan for each level)
    "SUMX(Sales, Sales[Qty] * Sales[Weight])",
    "AVERAGEX(Sales, Sales[Weight] * 0.1 + Sales[Qty])",
    "VAR d = MAX(Cal[Date]) RETURN CALCULATE(SUMX(Sales, Sales[Weight] * Sales[Qty]), ALL(Cal), Cal[Date] <= d)",
    "VAR d = MAX(Cal[Date]) RETURN CALCULATE(SUM(Sales[Weight]), ALL(Cal), Cal[Date] <= d)",
    "VAR d = MAX(Cal[Date]) RETURN CALCULATE(AVERAGE(Sales[Weight]), ALL(Cal), Cal[Date] <= d)",
    "SUMX(Prod, VAR d = MAX(Cal[Date]) RETURN Prod[Price] * CALCULATE(SUM(Sales[Qty]), ALL(Cal), Cal[Date] <= d))",
    "CALCULATE(SUMX(Sales, Sales[Weight] * Sales[Qty]), ALL(Cal))",
    "MEDIANX(Sales, Sales[Qty] * Sales[Weight])",
    "VAR q = SUM(Sales[Qty]) RETURN SUMX(Sales, Sales[Weight] * 0.1 * q)",
    "VAR q = SUM(Sales[Qty]) RETURN MAXX(Sales, Sales[Weight] - q)",
    "COUNTROWS(FILTER(VALUES(Sales[Tag]), CALCULATE(SUM(Sales[Qty])) > 1))",
    "SUMX(VALUES(Sales[Tag]), CALCULATE(MAX(Sales[Weight])))",
    "SUMX(Sales, IF(ISINSCOPE(Prod[Cat]), Sales[Qty], 1))",
    "SUMX(Sales, IF(ISFILTERED(Prod[Cat]), Sales[Qty], 1))",
    "SUMX(Prod, Prod[Price])",
    // (a table of a variable, made of what is rolled up)
    "VAR l = VALUES(Prod[Id]) RETURN COUNTROWS(FILTER(Sales, NOT (Sales[Qty] IN l)))",
    "VAR l = VALUES(Prod[Cat]) RETURN SUMX(Sales, Sales[Qty] * 0.5 * COUNTROWS(l))",
    "SUMX(Cal, 1)",
    "RANKX(ALL(Prod[Cat]), CALCULATE(SUM(Sales[Qty])))",
    "SUMX(Sales, Sales[Qty] / CALCULATE(SUM(Sales[Qty]), ALL(Prod)))",
    "SUMX(Sales, DIVIDE(Sales[Qty], CALCULATE(COUNTROWS(Sales), ALL(Sales[Qty], Sales[Weight], Sales[Tag], Sales[Amount]))))",
];

const LEVELS: &[&str] = &[
    "ROLLUPADDISSUBTOTAL(Prod[Cat], \"a\", Cal[Month], \"b\")",
    "ROLLUPADDISSUBTOTAL(Cal[Year], \"a\", Prod[Cat], \"b\")",
    "ROLLUPADDISSUBTOTAL(ROLLUPGROUP(Prod[Cat], Cal[Month]), \"a\")",
    "ROLLUPADDISSUBTOTAL(Prod[Cat], \"a\"), ROLLUPADDISSUBTOTAL(Cal[Year], \"b\", Cal[Month], \"c\")",
    "ROLLUPADDISSUBTOTAL(ROLLUPGROUP(Prod[Cat], Prod[Name]), \"a\"), ROLLUPADDISSUBTOTAL(Sales[Tag], \"b\")",
];

#[test]
fn levels_made_of_finer_ones_answer_as_the_general_evaluator() {
    let mut wrong = Vec::new();
    // (which values are numbers told by their column, or added by a scan, depends on the model: each measure is, on one at least)
    let mut made = vec![false; ADDED.len()];
    for seed in [71_003, 71_011, 71_020, 71_042] {
        let mut s = session(&plain(&mut Rng(seed)));
        for (i, m) in ADDED.iter().chain(OTHERS).enumerate() {
            for levels in LEVELS {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({levels}, \"v\", {m}, \"w\", {m} + 1)");
                let before = from_finer_hits();
                let (got, why) = by_blocks(&mut s, &q);
                assert!(why.is_none(), "{why:?}\n{q}");
                if let Some(made) = made.get_mut(i) {
                    *made |= from_finer_hits()[1] > before[1];
                }
                let want = reference(&mut s, &q);
                if !unanswered(&want) && !as_the_reference(&want, &got, false) {
                    let (want, got) = apart(&want, &got, EXACT);
                    wrong.push(format!("{seed} {q}\n  reference {want}\n  got       {got}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    let none = ADDED.iter().zip(&made).filter(|(_, made)| !**made);
    let none: Vec<&str> = none.map(|(m, _)| *m).collect();
    assert!(
        none.is_empty() || !ways_are_counted(),
        "no level is made of another: {none:#?}"
    );
}

/// Cells of two or three columns with the totals of some or all of them.
fn levels(r: &mut Draw) -> String {
    let column = |r: &mut Draw| match r.group() {
        "Sales[Ship]" | "Prod[Id]" | "Sales[Prod]" => "Prod[Cat]",
        c => c,
    };
    let mut by: Vec<&'static str> = Vec::new();
    let most = 2 + r.below(2) as usize;
    while by.len() < most {
        let c = column(r);
        if !by.contains(&c) {
            by.push(c);
        }
    }
    let at = r.below(by.len() as u64) as usize;
    let named = |(i, c): (usize, &&str)| format!("{c}, \"t{i}\"");
    let all: Vec<String> = by.iter().enumerate().map(named).collect();
    let by = match (at, r.below(3)) {
        (0, _) | (_, 0) => format!("ROLLUPADDISSUBTOTAL({})", all.join(", ")),
        (at, 1) => format!(
            "ROLLUPADDISSUBTOTAL({}), ROLLUPADDISSUBTOTAL({})",
            all[..at].join(", "),
            all[at..].join(", ")
        ),
        (at, _) => format!(
            "{}, ROLLUPADDISSUBTOTAL({})",
            by[..at].join(", "),
            all[at..].join(", ")
        ),
    };
    let one = |r: &mut Draw| match r.below(5) {
        0 | 1 => (*r.pick::<&str>(ADDED)).to_string(),
        2 => (*r.pick::<&str>(OTHERS)).to_string(),
        _ => measure(r),
    };
    let (a, b) = (one(r), one(r));
    let filter = match r.chance(30) {
        true => ", TREATAS({1, 2, 3}, Sales[Qty])",
        false => "",
    };
    match r.chance(50) {
        true => format!("EVALUATE SUMMARIZECOLUMNS({by}{filter}, \"a\", {a})"),
        false => format!("EVALUATE SUMMARIZECOLUMNS({by}{filter}, \"a\", {a}, \"b\", {b})"),
    }
}

#[test]
fn levels_drawn_answer_as_the_general_evaluator() {
    let before = from_finer_hits();
    compared(wider, &[("levels", levels)]);
    let now = from_finer_hits();
    // (both ways ran, whatever the seed)
    let ran = now[0] > before[0] && now[1] > before[1];
    assert!(ran || !ways_are_counted(), "{before:?} {now:?}");
}

/// Over a model with inactive and many-to-many relationships, calculation groups and roles.
#[test]
fn levels_of_any_model_answer_as_the_general_evaluator() {
    let model: fn(&mut Rng) -> Data = whole_of_them;
    compared(model, &[("levels", levels)]);
}

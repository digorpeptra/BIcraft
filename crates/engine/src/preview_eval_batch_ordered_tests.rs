//! The rows of a place put in the order of the column compared, and the last value of each cell ([`super::run`],
//! `preview_eval_batch_ordered.rs`), against the general evaluator. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use super::super::same_tests::{
    Data, Draw, EXACT, apart, plain, reference, session, unanswered, whole_of_them, wider,
};
use super::super::storage_fuzz::Rng;
use super::run::{greatest_asked, pass_first, way_hits};
use super::tests::{as_the_reference, by_blocks, compared, ways_are_counted};

/// The places of [`way_hits`].
const ORDERED: usize = 6;
const FIRST: usize = 7;
const SETS: usize = 8;

/// The rows of the same tag, or of all, between limits of each row.
const BETWEEN: &[&str] = &[
    "SUMX(Sales, VAR a = Sales[Amount] RETURN CALCULATE(COUNTROWS(Sales), ALLEXCEPT(Sales, Sales[Tag]), Sales[Amount] > a, Sales[Amount] <= a + 40))",
    "SUMX(Sales, VAR a = Sales[Qty] RETURN CALCULATE(SUM(Sales[Qty]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Qty] >= a, Sales[Qty] < a + 3))",
    "SUMX(Sales, VAR a = Sales[Date] RETURN CALCULATE(MIN(Sales[Date]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Date] > a) - a)",
    "SUMX(Sales, VAR a = Sales[Date] RETURN CALCULATE(MAX(Sales[Date]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Date] < a, Sales[Date] > a - 9) - a)",
    "SUMX(Sales, VAR a = Sales[Date] RETURN CALCULATE(MAX(Sales[Amount]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Date] <= a))",
    "SUMX(Sales, VAR a = Sales[Weight] RETURN CALCULATE(MIN(Sales[Weight]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Weight] > a))",
    "SUMX(Sales, VAR a = Sales[Weight] RETURN CALCULATE(MIN(Sales[Qty]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Weight] > a))",
    "SUMX(Sales, VAR a = Sales[Date] RETURN CALCULATE(AVERAGE(Sales[Amount]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Date] > a))",
    "SUMX(Sales, VAR a = Sales[Date] RETURN CALCULATE(SUM(Sales[Amount]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Date] > a))",
    "SUMX(Sales, VAR a = Sales[Qty] RETURN CALCULATE(COUNT(Sales[Weight]), ALLEXCEPT(Sales, Sales[Tag]), Sales[Qty] > a))",
];

/// The value of the first rows of each cell, and the end where several tie.
const LAST: &[&str] = &[
    "MAXX(TOPN(1, Sales, Sales[Date], DESC), Sales[Qty])",
    "MINX(TOPN(1, Sales, Sales[Date], DESC), Sales[Weight])",
    "MAXX(TOPN(1, Sales, Sales[Qty], ASC), Sales[Amount])",
    // (many rows tie, some without a value)
    "MAXX(TOPN(1, Sales, Sales[Tag], DESC), Sales[Weight])",
    "MINX(TOPN(1, Sales, Sales[Tag], DESC), Sales[Weight])",
    "MINX(TOPN(1, Sales, Sales[Tag], ASC), Sales[Qty])",
    "MAXX(TOPN(1, Sales, Sales[Tag], DESC, Sales[Weight], ASC), Sales[Date])",
    "VAR d = MAX(Cal[Date]) RETURN SUMX(Prod, Prod[Price] * CALCULATE(MAXX(TOPN(1, Sales, Sales[Date], DESC), Sales[Qty]), Cal[Date] <= d))",
    "VAR d = MAX(Cal[Date]) RETURN SUMX(Prod, CALCULATE(MINX(TOPN(1, Sales, Sales[Date], DESC), Sales[Weight]), Cal[Date] <= d))",
];

const CELLS: &[&str] = &[
    "Sales[Tag]",
    "Prod[Cat], Cal[Month]",
    "ROLLUPADDISSUBTOTAL(Prod[Cat], \"a\", Cal[Month], \"b\")",
];

#[test]
fn rows_in_order_answer_as_the_general_evaluator() {
    let mut wrong = Vec::new();
    let mut taken = vec![false; BETWEEN.len() + LAST.len()];
    for seed in [81_003, 81_011, 81_020, 81_042] {
        let mut s = session(&plain(&mut Rng(seed)));
        for (i, m) in BETWEEN.iter().chain(LAST).enumerate() {
            let way = if i < BETWEEN.len() { ORDERED } else { FIRST };
            for cells in CELLS {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({cells}, \"v\", {m})");
                let before = way_hits()[way];
                let (got, why) = pass_first(|| by_blocks(&mut s, &q));
                assert!(why.is_none(), "{why:?}\n{q}");
                taken[i] |= way_hits()[way] > before;
                let want = reference(&mut s, &q);
                if !unanswered(&want) && !as_the_reference(&want, &got, false) {
                    let (want, got) = apart(&want, &got, EXACT);
                    wrong.push(format!("{seed} {q}\n  reference {want}\n  got       {got}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    let left = BETWEEN.iter().chain(LAST).zip(&taken).filter(|(_, t)| !**t);
    let left: Vec<&str> = left.map(|(m, _)| *m).collect();
    assert!(left.is_empty(), "never answered this way: {left:#?}");
}

/// The same with other columns and limits, under filters.
fn drawn(r: &mut Draw) -> String {
    let number = |r: &mut Draw| *r.pick::<&str>(&["Qty", "Weight", "Amount", "Date", "Ship"]);
    let (on, of) = (number(r), number(r));
    let m = match r.chance(60) {
        true => {
            let agg = *r.pick::<&str>(&["MIN", "MAX", "SUM", "COUNT", "AVERAGE"]);
            let kept = *r.pick::<&str>(&[
                "ALLEXCEPT(Sales, Sales[Tag])",
                "ALLEXCEPT(Sales, Sales[Prod])",
                "ALL(Sales)",
                "ALLEXCEPT(Sales, Sales[Tag], Prod[Cat])",
            ]);
            let limits = match r.below(4) {
                0 => format!("Sales[{on}] > a"),
                1 => format!("Sales[{on}] <= a"),
                2 => format!("Sales[{on}] >= a, Sales[{on}] < a + {}", r.below(9)),
                _ => format!("Sales[{on}] < a, Sales[{on}] > a - {}", r.below(9)),
            };
            format!(
                "SUMX(Sales, VAR a = Sales[{on}] RETURN INT(CALCULATE({agg}(Sales[{of}]), {kept}, {limits})))"
            )
        }
        false => {
            let end = *r.pick::<&str>(&["MAXX", "MINX"]);
            let (a, b) = (
                *r.pick::<&str>(&["ASC", "DESC"]),
                *r.pick::<&str>(&["ASC", "DESC"]),
            );
            let more = match r.chance(40) {
                true => format!(", Sales[{}], {b}", number(r)),
                false => String::new(),
            };
            let last = format!("{end}(TOPN(1, Sales, Sales[{on}], {a}{more}), Sales[{of}])");
            match r.chance(50) {
                true => last,
                false => format!(
                    "VAR d = MAX(Cal[Date]) RETURN SUMX(Prod, INT(CALCULATE({last}, Cal[Date] <= d)))"
                ),
            }
        }
    };
    let cells = *r.pick::<&str>(CELLS);
    let filter = match r.chance(30) {
        true => ", TREATAS({1, 2, 3}, Sales[Qty])",
        false => "",
    };
    format!("EVALUATE SUMMARIZECOLUMNS({cells}{filter}, \"v\", {m})")
}

#[test]
fn rows_in_order_drawn_answer_as_the_general_evaluator() {
    let before = way_hits();
    pass_first(|| compared(wider, &[("ordered", drawn)]));
    let now = way_hits();
    assert!(
        now[ORDERED] > before[ORDERED] && now[FIRST] > before[FIRST],
        "{before:?} {now:?}"
    );
}

/// Over a model with inactive and many-to-many relationships, calculation groups and roles.
#[test]
fn rows_in_order_of_any_model_answer_as_the_general_evaluator() {
    let model: fn(&mut Rng) -> Data = whole_of_them;
    compared(model, &[("ordered", drawn)]);
}

/// Rows that began before a day and had not ended by it, or have no end: the days are few, and a scan reads the rows of each.
#[test]
fn rows_between_two_columns_are_read_once_for_each_day() {
    let mut s = session(&plain(&mut Rng(81_011)));
    let mut taken = false;
    for by in CELLS {
        for m in [
            "COUNTROWS(Sales)",
            "SUM(Sales[Weight])",
            "DISTINCTCOUNT(Sales[Tag])",
        ] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, \"v\", VAR d = MAX(Cal[Date]) RETURN CALCULATE({m}, REMOVEFILTERS(Cal), \
                 Sales[Date] <= d, Sales[Ship] >= d || ISBLANK(Sales[Ship])))"
            );
            let before = way_hits()[SETS];
            let (got, why) = by_blocks(&mut s, &q);
            assert_eq!(why, None, "{q}");
            taken |= way_hits()[SETS] > before;
            assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
        }
    }
    assert!(taken || !ways_are_counted());
}

/// The last day of a month is asked once for the month, whatever the tags and the products it is compared for.
#[test]
fn a_filter_that_does_not_reach_a_table_parts_none_of_its_cells() {
    let mut s = session(&plain(&mut Rng(81_003)));
    let mut asked = |by: &str, m: &str| {
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, \"v\", {m})");
        let before = greatest_asked();
        let (got, why) = by_blocks(&mut s, &q);
        assert!(why.is_none() && got.is_ok(), "{why:?} {got:?}");
        greatest_asked() - before
    };
    let one = "CALCULATE(SUM(Sales[Qty]), Cal[Date] <= MAX(Cal[Date]))";
    let days = asked("Cal[Month]", one);
    assert!(days > 0);
    assert_eq!(asked("Sales[Tag], Cal[Month]", one), days);
    let under = asked("Sales[Tag], Cal[Month]", &format!("SUMX(Prod, CALCULATE({one}))"));
    assert!((1..=days).contains(&under), "{under} cells for {days} months");
}

//! Columns that a question defines, of one column of their table, of several and of what its rows lead to, by the plan by
//! blocks and by the general evaluator.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others (`preview_eval_batch_tests.rs`).

use super::super::same_tests::{
    Draw, EXACT, agree, inject, literal, reference, session, several, text_literal, wider,
};
use super::super::storage_fuzz::Rng;
use super::run::onepass::defined::NUMBERED;
use super::tests::{Family, by_blocks, compared, value};
use super::text::classes::bands::BANDED;

const NUMBERS: &[&str] = &[
    "Sales[Qty]",
    "Sales[Amount]",
    "Sales[Amount]",
    "Sales[Weight]",
    "Sales[Weight]",
    "Sales[Prod]",
    "Sales[Date]",
    "RELATED(Prod[Price])",
];

/// A condition on the number `c`.
fn test(r: &mut Draw, c: &str) -> String {
    let op = r.pick::<&str>(&["<", "<=", ">", ">=", "<", "=", "<>", "=="]);
    match r.below(8) {
        0 => format!("ISBLANK({c})"),
        1 => format!("NOT(ISBLANK({c}))"),
        2 => format!("{} {op} {c}", literal(r)),
        3 => format!("{c} > {} && {c} <= {}", literal(r), literal(r)),
        4 => format!("NOT({c} {op} {}) || {c} = {}", literal(r), literal(r)),
        _ => format!("{c} {op} {}", literal(r)),
    }
}

/// What a band is called: a text that another spells in another way, a number, a blank.
fn label(r: &mut Draw) -> String {
    match r.below(9) {
        0 => "BLANK()".into(),
        1 => literal(r),
        _ => text_literal(r),
    }
}

/// An expression in each row of `Sales`.
fn key(r: &mut Draw) -> String {
    let c = r.pick::<&str>(NUMBERS);
    let other = r.pick::<&str>(NUMBERS);
    match r.below(16) {
        0..=3 => {
            let (a, b) = (test(r, c), test(r, c));
            format!(
                "SWITCH(TRUE(), {a}, {}, {b}, {}, {})",
                label(r),
                label(r),
                label(r)
            )
        }
        4 => format!("IF({}, IF({}, \"a\", \"b\"))", test(r, c), test(r, c)),
        5 => test(r, c),
        6 => format!("IF({}, IF({}, \"a\", \"A\"), \"c\")", test(r, c), test(r, other)),
        7 => format!("SWITCH({c}, {}, \"a\", {}, \"b\", \"c\")", literal(r), literal(r)),
        8 => match r.below(5) {
            0 => format!("INT({c} * {}) + 1", literal(r)),
            1 => format!("IF(NOT(ISBLANK({c})), INT({c} / -2.5))"),
            2 => format!("IF({} - {c} < {}, \"a\", \"b\")", literal(r), literal(r)),
            3 => format!("INT({c} + 0.5) & \"\""),
            _ => format!("INT(DIVIDE({c}, {}))", 2 + r.below(3)),
        },
        9 => format!("LEFT(Sales[Tag], {})", 1 + r.below(3)),
        10 => {
            let of = r.pick::<&str>(&["UPPER", "LOWER", "LEN", "TRIM"]);
            format!("{of}(Sales[Tag])")
        }
        11 => {
            let of = r.pick::<&str>(&["YEAR", "MONTH", "DAY", "QUARTER"]);
            format!("{of}(Sales[Date])")
        }
        12 => format!("Sales[Tag] & {c}"),
        13 => format!("{c} + {other}"),
        14 => format!("{c} * {}", literal(r)),
        _ => format!("IF({}, {c}, {})", test(r, c), label(r)),
    }
}

/// A question that makes a key itself.
pub(in super::super) fn defined(r: &mut Draw) -> String {
    let (k, v, w) = (key(r), value(r), value(r));
    let g = r.group();
    let define = format!("DEFINE COLUMN Sales[k] = {k}");
    match r.below(8) {
        0 => format!("{define} EVALUATE ADDCOLUMNS(VALUES(Sales[k]), \"a\", CALCULATE({v}))"),
        1 => format!(
            "{define} COLUMN Sales[l] = Sales[k] & \"\" EVALUATE SUMMARIZECOLUMNS(Sales[l], \"a\", {v})"
        ),
        2 => format!(
            "{define} EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(Sales[k], \"a\", {v}), {})",
            {
                let c = r.pick::<&str>(NUMBERS);
                match c.starts_with("Sales") {
                    true => format!("{c} > {}", literal(r)),
                    false => "Sales[Qty] > 1".into(),
                }
            }
        ),
        3 => format!(
            "{define} EVALUATE GROUPBY(ADDCOLUMNS(Sales, \"@k\", {k}), [@k], \"a\", COUNTX(CURRENTGROUP(), 1))"
        ),
        4 => format!("{define} EVALUATE SUMMARIZE(ADDCOLUMNS(Sales, \"@k\", {k}), [@k])"),
        5 => format!("{define} EVALUATE SUMMARIZECOLUMNS({g}, Sales[k], \"a\", {v}, \"b\", {w})"),
        _ => format!("{define} EVALUATE SUMMARIZECOLUMNS(Sales[k], \"a\", {v}, \"b\", COUNTROWS(Sales))"),
    }
}

/// How many columns were numbered by the values they read, on this thread.
pub(in super::super) fn numbered() -> usize {
    NUMBERED.with(std::cell::Cell::get)
}

const DRAWN: &[Family] = &[("defined", defined)];

#[test]
fn defined_columns_answer_as_the_general_evaluator() {
    NUMBERED.with(|n| n.set(0));
    BANDED.with(|n| n.set(0));
    compared(wider, DRAWN);
    let (numbered, banded) = (
        NUMBERED.with(std::cell::Cell::get),
        BANDED.with(std::cell::Cell::get),
    );
    assert!(
        numbered > 0 && banded > 0,
        "{numbered} numbered, {banded} by bands"
    );
}

#[test]
fn defined_columns_under_roles_answer_as_the_general_evaluator() {
    compared(|r| several(r, true), DRAWN);
}

/// A calculated column that the data does not hold, computed when a question first reads it, is the column that the general
/// evaluator makes of the same expression.
#[test]
fn a_calculated_column_nobody_loaded_is_the_general_evaluators() {
    let mut r = Rng(0x1124_0001);
    let (mut asked, mut answered) = (0, 0);
    for _ in 0..24 {
        let d = wider(&mut r);
        let mut s = session(&d);
        let mut draw = Draw::of(Rng(r.below(1 << 40)), &d);
        for i in 0..8 {
            let (k, name) = (key(&mut draw), format!("made {i}"));
            let of = |c: &str| {
                format!(
                    "SELECTCOLUMNS(SUMMARIZECOLUMNS(Sales[{c}], \"@n\", COUNTROWS(Sales)), \"k\", Sales[{c}], \"n\", [@n])"
                )
            };
            let wanted = reference(
                &mut s,
                &format!("DEFINE COLUMN Sales[own] = {k} EVALUATE {}", of("own")),
            );
            let column = serde_json::json!({"table": "Sales", "name": name, "expression": k});
            if s.execute("column.add", &column).is_err() {
                continue;
            }
            // (an edit of the model reads its data again)
            inject(&s, &d);
            let (mut got, _) = by_blocks(&mut s, &format!("EVALUATE {}", of(&name)));
            asked += 1;
            // (the error of a column is told with its name)
            if wanted.is_err() && got.is_err() {
                continue;
            }
            answered += usize::from(got.is_ok());
            // (the model declares one type, whatever the values are)
            if let (Ok(wanted), Ok(got)) = (&wanted, &mut got) {
                got["results"][0]["columns"] = wanted["results"][0]["columns"].clone();
            }
            assert!(agree(&wanted, &got, false, EXACT), "{k}\n{wanted:?}\n{got:?}");
        }
    }
    assert!(answered * 2 > asked && asked > 90, "{answered} of {asked}");
}

/// Numbers beside a text in one column are numbers to the column made of it: they were read as dates.
#[test]
fn numbers_beside_texts_stay_numbers() {
    fn mixed(r: &mut Draw) -> String {
        let c = r.pick::<&str>(&["Sales[Weight]", "Sales[Qty]", "Sales[Amount]", "Sales[Date]"]);
        let test = test(r, c);
        format!(
            "DEFINE COLUMN Sales[k] = IF({test}, {c}, {}) COLUMN Sales[l] = Sales[k] & \"\" \
             EVALUATE SUMMARIZECOLUMNS(Sales[l], \"n\", COUNTROWS(Sales))",
            label(r)
        )
    }
    compared(wider, &[("mixed", mixed)]);
}

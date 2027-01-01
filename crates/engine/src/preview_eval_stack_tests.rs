//! Measures nested in one another, each written as deep as the parser takes: what runs between two looks at the stack fits in
//! a quarter of what [`super::LOW`] leaves (in half of it on Windows, whose frames are larger). An overflow ends the program
//! of the tests.
//!
//! `BICRAFT_STACK_SHAPE` is the one shape asked, whose answers are then told; `BICRAFT_STACK_BY` what [`super::LOW`] is divided
//! by, and `BICRAFT_STACK_TURNS` how many sizes of a part are tried.

use serde_json::{Value, json};

use super::super::asked_of;
use super::super::same_tests::{inject, of_rows, session};
use super::super::storage_fuzz::Rng;
use super::{MOST, OTHER, SIZES, START, Sizes, TAKEN, walk};
use crate::Session;

/// Runs `f` with these sizes on a stack of one such part, and gives how many more the evaluations took.
fn with_sizes<R>(of: Sizes, f: impl FnOnce() -> R) -> (R, usize) {
    OTHER.with(|o| o.set(of));
    TAKEN.with(|t| t.set(0));
    let r = stacker::grow(of.part, f);
    OTHER.with(|o| o.set(SIZES));
    (r, TAKEN.with(std::cell::Cell::get))
}

/// `of` in `n` pairs of `before` and `after`.
fn nest(before: &str, of: &str, after: &str, n: usize) -> String {
    format!("{}{of}{}", before.repeat(n), after.repeat(n))
}

/// How a measure is written, by the one it reads.
type Shape = fn(&str) -> String;

/// The shapes a measure is written in.
const SHAPES: &[(&str, Shape)] = &[
    ("parentheses", |m| nest("(", m, ")", 125)),
    ("NOT", |m| {
        format!("IF({}, 1, 2)", nest("NOT(", &format!("{m} > 1"), ")", 60))
    }),
    ("IF", |m| nest("IF(TRUE(), ", m, ", 0)", 120)),
    ("IF by a column", |m| {
        nest("IF(MAX(Sales[Qty]) > 1, ", m, ", 0)", 120)
    }),
    ("SWITCH", |m| nest("SWITCH(1, 1, ", m, ", 0)", 120)),
    ("SWITCH by a column", |m| {
        nest("SWITCH(MAX(Sales[Qty]), 1, 0, ", m, ")", 120)
    }),
    ("COALESCE", |m| nest("COALESCE(", m, ", 0)", 120)),
    ("IFERROR", |m| nest("IFERROR(", m, ", 0)", 120)),
    ("DIVIDE", |m| nest("DIVIDE(", m, ", MAX(Sales[Qty]))", 120)),
    ("a sum", |m| nest("(", m, " + 1)", 120)),
    ("VAR", |m| nest("VAR x = 1 RETURN x + ", m, "", 120)),
    ("VAR in VAR", |m| nest("VAR x = ", m, " RETURN x + 1", 120)),
    ("IN", |m| {
        format!(
            "IF({}, 1, 2)",
            nest("1 IN {IF(", &format!("{m} > 1"), ", 1, 2)}", 40)
        )
    }),
    ("CALCULATE", |m| nest("CALCULATE(", m, ", Sales[Qty] > 1)", 120)),
    ("CALCULATE of a table", |m| {
        nest("CALCULATE(", m, ", FILTER(ALL(Sales[Qty]), Sales[Qty] > 1))", 100)
    }),
    ("SUMX", |m| nest("SUMX(VALUES(Sales[Paid]), ", m, ")", 120)),
    ("SUMX of a row", |m| {
        nest("SUMX(VALUES(Sales[Paid]), Sales[Paid] + ", m, ")", 120)
    }),
    ("ADDCOLUMNS", |m| {
        nest("MAXX(ADDCOLUMNS(VALUES(Sales[Paid]), \"z\", ", m, "), [z])", 60)
    }),
    ("CONCATENATEX", |m| {
        nest("LEN(CONCATENATEX(VALUES(Sales[Paid]), ", m, ", \",\"))", 60)
    }),
    ("RANKX", |m| nest("RANKX(ALL(Sales[Paid]), ", m, ")", 100)),
    ("UPPER", |m| nest("LEN(UPPER(", m, "))", 20)),
    ("FILTER", |m| {
        let within = nest("FILTER(", "VALUES(Sales[Paid])", &format!(", {m} > 1)"), 100);
        format!("COUNTROWS({within})")
    }),
    ("TOPN", |m| {
        let within = nest("TOPN(2, ", "VALUES(Sales[Paid])", &format!(", {m})"), 100);
        format!("COUNTROWS({within})")
    }),
    ("UNION", |m| {
        let last = format!("FILTER(VALUES(Sales[Paid]), {m} > 1)");
        format!(
            "COUNTROWS({})",
            nest("UNION(VALUES(Sales[Paid]), ", &last, ")", 100)
        )
    }),
    ("GENERATE", |m| {
        let last = format!("ROW(\"a\", {m})");
        format!("COUNTROWS({})", nest("SELECTCOLUMNS(", &last, ", \"b\", 1)", 100))
    }),
    ("CALCULATETABLE", |m| {
        let last = format!("FILTER(VALUES(Sales[Paid]), {m} > 1)");
        format!(
            "COUNTROWS({})",
            nest("CALCULATETABLE(", &last, ", Sales[Qty] > 1)", 100)
        )
    }),
];

/// A model whose measures `m1` to `m{levels}` each read the one before, written by `shape`.
fn nested(s: &mut Session, shape: Shape, levels: usize) {
    let t = &mut s.model.as_mut().unwrap().tables;
    let t = t.iter_mut().find(|t| t.name == "Sales").unwrap();
    t.measures.retain(|m| !m.name.starts_with("deep"));
    t.measures.extend((0..=levels).map(|i| bicraft_model::Measure {
        name: format!("deep{i}"),
        expression: match i {
            0 => "SUM(Sales[Qty])".to_string(),
            i => shape(&format!("[deep{}]", i - 1)),
        },
        ..Default::default()
    }));
}

fn asked(s: &mut Session, levels: usize) -> Result<Value, String> {
    let q = format!("EVALUATE ROW(\"x\", [deep{levels}])");
    s.execute("dax.evaluate", &json!({"query": q, "timeout_ms": 100}))
}

/// The measures of each shape, by the plan and by the judge, over parts so small that each question meets their end many
/// times, at places drawn by the size of a part.
#[test]
fn what_runs_between_two_looks_fits_many_times() {
    let only = std::env::var("BICRAFT_STACK_SHAPE").ok();
    let turns: usize = std::env::var("BICRAFT_STACK_TURNS").map_or(1, |v| v.parse().unwrap());
    let by: usize =
        std::env::var("BICRAFT_STACK_BY").map_or(if cfg!(windows) { 2 } else { 4 }, |v| v.parse().unwrap());
    let d = of_rows(&mut Rng(0x1194), 40);
    let mut s = session(&d);
    let mut taken = 0;
    for (at, (name, shape)) in SHAPES.iter().enumerate() {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        nested(&mut s, *shape, 24);
        inject(&s, &d);
        for plan in [true, false] {
            for k in 0..turns {
                let of = Sizes {
                    low: SIZES.low / by,
                    part: SIZES.low / by * 2 + (at % 3 + k) * (90 << 10),
                    most: MOST,
                };
                let (r, more) = with_sizes(of, || asked_of(plan, || asked(&mut s, 24)));
                taken += more;
                if only.is_some() {
                    println!("{name} plan={plan} {k}: {more} parts, {:.150}", format!("{r:?}"));
                }
            }
        }
    }
    assert!(only.is_some() || taken > 0, "no question met the end of a part");
}

/// What people ask every day is answered in the stack a command starts with: no part is taken for it.
#[test]
fn everyday_questions_take_no_part() {
    let d = of_rows(&mut Rng(0x1194), 400);
    let mut s = session(&d);
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", [Units], \"b\", [Rate])",
        "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Prod[Name], \"all\"), \"a\", [Units])",
        "EVALUATE TOPN(5, SUMMARIZECOLUMNS(Prod[Name], \"a\", RANKX(ALL(Prod[Name]), [Units])), [a])",
        "EVALUATE ROW(\"a\", SUMX(FILTER(VALUES(Prod[Name]), [Units] > 1), VAR u = [Units] RETURN IF(u > 2, u, [Rate])))",
        "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Prod[Name]), \"a\", DIVIDE([Units], CALCULATE([Units], ALL(Prod)))), Sales[Qty] > 1)",
    ] {
        for plan in [true, false] {
            let start = Sizes { part: START, ..SIZES };
            let ask = || s.execute("dax.evaluate", &json!({"query": q}));
            let (r, taken) = with_sizes(start, || asked_of(plan, ask));
            r.unwrap();
            assert_eq!(taken, 0, "plan: {plan}, {q}");
        }
    }
}

/// Runs `f` where no more than `left` bytes of the stack are left.
fn down_to(left: usize, f: &mut dyn FnMut()) {
    let frame = std::hint::black_box([0u8; 4 << 10]);
    match stacker::remaining_stack().is_some_and(|now| now > left) {
        true => down_to(left, f),
        false => f(),
    }
    std::hint::black_box(frame);
}

/// An evaluation refused another part of the stack goes on near the end of the one it has: what it walks there takes none, where
/// each expression took one and gave it back (G1196). A walk that has no room left still takes one.
#[test]
fn a_walk_near_the_end_of_a_part_takes_none() {
    let taken_with = |left: usize| {
        let mut walks = || (0..100).for_each(|_| walk(|| ()));
        with_sizes(SIZES, || down_to(left, &mut walks)).1
    };
    assert_eq!(taken_with(SIZES.low / 4 * 3), 0);
    assert_eq!(taken_with(SIZES.low / 4), 100);
}

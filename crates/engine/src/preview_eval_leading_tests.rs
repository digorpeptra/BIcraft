//! The parts a grouping is read in for its first rows (`preview_eval_leading.rs`), on data that has each
//! kind of them: the random comparison (`the_first_rows_of_a_grouping_are_those_of_the_whole`) seldom does.

use bicraft_vertipaq::CellValue;

use super::leading::{MOST_TRIES, PARTS};
use super::same_tests::{Few, agree, all_answers, session, text};
use super::storage::fewrows::LED;
use super::storage::numbered::AS_ONE;

/// The answers of `q` over sales of three tags, each with the quantities given, a sale of each: the general
/// evaluator's, then those of the other ways, which read `parts` parts at least between them.
fn first_rows(q: &str, tags: [std::ops::Range<i64>; 3], parts: usize) {
    let mut few = Few::new();
    for (tag, quantities) in ["a", "b", "c"].into_iter().zip(tags) {
        for n in quantities {
            few.row("Sales", &[("Tag", text(tag)), ("Qty", CellValue::Int(n))]);
        }
    }
    let mut s = session(&few.0);
    let before = PARTS.with(std::cell::Cell::get);
    let answers = all_answers(&mut s, q);
    let read = PARTS.with(std::cell::Cell::get) - before;
    let (_, reference) = &answers[0];
    for (way, got) in &answers {
        assert!(
            agree(reference, got, true, 1.0),
            "{q}, {way}:\n  {reference:?}\n  {got:?}"
        );
    }
    assert!(read >= parts, "{q}: {read} parts");
}

fn top(n: usize, way: &str) -> String {
    format!(
        "EVALUATE TOPN({n}, SUMMARIZECOLUMNS(Sales[Tag], Sales[Qty], \"n\", COUNTROWS(Sales)), \
         Sales[Tag], {way}, Sales[Qty], ASC) ORDER BY Sales[Tag] {way}, Sales[Qty] ASC"
    )
}

/// A few rows of `a`, then many of `b` whose quantities come before them: two values that have many rows
/// together are not cut by the next column, as one that has them alone is.
#[test]
fn the_rows_of_two_values_keep_their_order() {
    let _evaluator = crate::preview::by_evaluator();
    first_rows(&top(5, "ASC"), [100..115, 0..70, 0..200], 1);
}

/// The first value has many rows by itself: only its first quantities are read.
#[test]
fn a_value_of_many_rows_is_cut_by_the_next_column() {
    let _evaluator = crate::preview::by_evaluator();
    first_rows(&top(5, "DESC"), [0..15, 0..70, 0..200], 1);
}

/// The first values give too few rows under a condition: more parts are read, up to the last value.
#[test]
fn more_parts_are_read_until_there_are_enough_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let q = "EVALUATE TOPN(5, FILTER(SUMMARIZECOLUMNS(Sales[Qty], Sales[Tag], \"n\", SUM(Sales[Qty])), \
             [n] > 150), Sales[Qty], ASC, Sales[Tag], ASC) ORDER BY Sales[Qty], Sales[Tag]";
    first_rows(q, [0..70, 0..70, 0..200], 2);
}

/// Sales of the first few of many products, each of its own name, the others without any; most sales have no
/// quantity.
fn mostly_without() -> Few {
    let mut few = Few::new();
    for p in 0..200 {
        let name = text(format!("p{:03}", (p * 77) % 200));
        few.row("Prod", &[("Id", CellValue::Int(p + 1)), ("Name", name)]);
    }
    for n in 0..120 {
        let product = ("Prod", CellValue::Int(1 + n % 40));
        let tag = ("Tag", text(if n % 3 == 0 { "a" } else { "b" }));
        match n % 4 {
            0 => few.row("Sales", &[product, tag, ("Qty", CellValue::Int(n % 7))]),
            _ => few.row("Sales", &[product, tag]),
        }
    }
    few
}

/// The first rows by columns of a dimension are those of the members that have a value: the others are not
/// listed.
#[test]
fn members_without_a_value_are_not_listed() {
    let _evaluator = crate::preview::by_evaluator();
    let q = "EVALUATE TOPN(5, SUMMARIZECOLUMNS(Prod[Name], Prod[Id], \"n\", SUM(Sales[Qty])), \
             Prod[Name], ASC, Prod[Id], ASC) ORDER BY Prod[Name], Prod[Id]";
    let few = mostly_without();
    let mut s = session(&few.0);
    let answers = all_answers(&mut s, q);
    for (way, got) in &answers {
        assert!(agree(&answers[0].1, got, true, 1.0), "{way}: {got:?}");
    }
    let asked = serde_json::json!({"query": q, "detail": true});
    let mut s = session(&few.0);
    let v = s.execute("dax.evaluate", &asked).unwrap();
    let requests = v["detail"]["requests"].as_array().unwrap();
    let lists = requests.iter().filter(|r| r["kind"] == "group");
    let listed: u64 = lists.map(|r| r["rows_returned"].as_u64().unwrap()).sum();
    assert!(
        listed < 200,
        "{listed} members listed for the 30 sales that have a value"
    );
}

/// Every aggregation read from a few rows alone is the one of the whole grouping: numbers of each type,
/// texts, blanks, values that are not blank without one, and rows that tie by the order's columns.
#[test]
fn rows_read_alone_give_the_values_of_the_grouping() {
    let _evaluator = crate::preview::by_evaluator();
    let few = mostly_without();
    let values = [
        "SUM(Sales[Qty])",
        "AVERAGE(Sales[Qty])",
        "MIN(Sales[Qty])",
        "MAX(Sales[Tag])",
        "COUNT(Sales[Qty])",
        "COUNTBLANK(Sales[Qty])",
        "DISTINCTCOUNT(Sales[Qty])",
        "DISTINCTCOUNTNOBLANK(Sales[Qty])",
        "[Mass]",
        "[Amt]",
        "DIVIDE([Amt], [Units])",
    ];
    let led = || LED.with(std::cell::Cell::get);
    let before = led();
    let mut s = session(&few.0);
    for value in values {
        for keys in [
            "Prod[Name], ASC, Sales[Tag], DESC",
            "Sales[Tag], ASC, Prod[Name], ASC",
            "Prod[Name], DESC",
        ] {
            for more in [
                "",
                ", \"m\", IGNORE(COUNTROWS(Sales))",
                ", \"m\", SUM(Sales[Qty])",
            ] {
                let q = format!(
                    "EVALUATE TOPN(7, SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"v\", {value}{more}), {keys}) \
                     ORDER BY Prod[Name], Sales[Tag]"
                );
                let answers = all_answers(&mut s, &q);
                for (way, got) in &answers {
                    assert!(
                        agree(&answers[0].1, got, true, 1.0),
                        "{q}, {way}:\n  {:?}\n  {got:?}",
                        answers[0].1
                    );
                }
            }
        }
    }
    assert!(led() > before, "no rows were read alone");
}

/// Columns read through one key are combined for the keys the filters leave, under one filter and then another.
#[test]
fn a_filter_leaves_few_keys_to_combine() {
    let few = mostly_without();
    let mut s = session(&few.0);
    // (a filter in the measure: the rows are not read alone)
    let q = |names: &str| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], Prod[Id], TREATAS({{{names}}}, Prod[Name]), \"n\", \
             CALCULATE(COUNTROWS(Sales), KEEPFILTERS(Sales[Tag] = \"b\"))) ORDER BY Prod[Name], Prod[Id]"
        )
    };
    AS_ONE.with(|n| n.set(0));
    for names in ["\"p000\", \"p077\"", "\"p154\", \"p031\", \"p077\""] {
        let answers = all_answers(&mut s, &q(names));
        for (way, got) in &answers {
            assert!(agree(&answers[0].1, got, true, 1.0), "{names}, {way}: {got:?}");
        }
    }
    let most = AS_ONE.with(std::cell::Cell::get);
    assert!(
        (1..=4).contains(&most),
        "{most} combinations for three products of forty"
    );
}

/// Few of the first names have a sale: the names after them are tried next, in either direction, until there are
/// enough rows or none is left.
#[test]
fn the_next_names_are_tried_when_few_of_the_first_have_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let mut few = Few::new();
    for p in 0..200 {
        let name = text(format!("p{p:03}"));
        few.row("Prod", &[("Id", CellValue::Int(p + 1)), ("Name", name)]);
    }
    for n in 0..400 {
        let product = ("Prod", CellValue::Int(1 + 8 * (n % 25)));
        few.row(
            "Sales",
            &[
                product,
                ("Tag", text(if n % 3 == 0 { "a" } else { "b" })),
                ("Qty", CellValue::Int(n % 7)),
            ],
        );
    }
    let mut s = session(&few.0);
    for (way, n) in [("ASC", 6), ("DESC", 6), ("ASC", 45), ("ASC", 60)] {
        let q = format!(
            "EVALUATE TOPN({n}, SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"n\", SUM(Sales[Qty])), \
             Prod[Name], {way}, Sales[Tag], ASC) ORDER BY Prod[Name] {way}, Sales[Tag]"
        );
        MOST_TRIES.with(|t| t.set(0));
        let answers = all_answers(&mut s, &q);
        for (how, got) in &answers {
            assert!(agree(&answers[0].1, got, true, 1.0), "{q}, {how}: {got:?}");
        }
        let tries = MOST_TRIES.with(std::cell::Cell::get);
        assert!(n > 6 || tries > 1, "{q}: {tries} tries");
    }
}

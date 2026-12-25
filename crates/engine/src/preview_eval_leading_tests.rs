//! The parts a grouping is read in for its first rows (`preview_eval_leading.rs`), on data that has each
//! kind of them: the random comparison (`the_first_rows_of_a_grouping_are_those_of_the_whole`) seldom does.

use bicraft_vertipaq::CellValue;

use super::leading::PARTS;
use super::same_tests::{Few, agree, all_answers, session, text};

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
    first_rows(&top(5, "ASC"), [100..115, 0..70, 0..200], 1);
}

/// The first value has many rows by itself: only its first quantities are read.
#[test]
fn a_value_of_many_rows_is_cut_by_the_next_column() {
    first_rows(&top(5, "DESC"), [0..15, 0..70, 0..200], 1);
}

/// The first values give too few rows under a condition: more parts are read, up to the last value.
#[test]
fn more_parts_are_read_until_there_are_enough_rows() {
    let q = "EVALUATE TOPN(5, FILTER(SUMMARIZECOLUMNS(Sales[Qty], Sales[Tag], \"n\", SUM(Sales[Qty])), \
             [n] > 150), Sales[Qty], ASC, Sales[Tag], ASC) ORDER BY Sales[Qty], Sales[Tag]";
    first_rows(q, [0..70, 0..70, 0..200], 2);
}

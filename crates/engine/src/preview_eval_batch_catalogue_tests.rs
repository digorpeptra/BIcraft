//! Every function of the DAX catalogue asked of the plan by blocks in each place an expression stands: a measure in the
//! cells of a visual, a calculated column, a row of an iterator, a filter. A refusal fails the test, and so does an answer unlike the
//! general evaluator's.
//!
//! `BICRAFT_FUZZ_SHOWN` keeps the functions whose name holds its text.

use std::collections::BTreeMap;

use bicraft_dax::ast::Expr;

use super::super::catalog_tests::{REFUSED, SHAPE, calls, session as catalogue};
use super::super::same_tests::{Answer, EXACT, apart};
use super::super::storage_tests::evaluate;
use super::tests::{as_the_reference, by_blocks};

/// Another value at each call.
const UNEVEN: &[&str] = &["RAND", "RANDBETWEEN", "NOW", "UTCNOW", "SAMPLE"];

/// Functions that name the reader: there is none in the test.
const READER: &[&str] = &["USERNAME", "USERPRINCIPALNAME"];

/// Why some are left still (G868, "What stays with the evaluator"): what is refused for another reason fails the test.
const LEFT: &[&str] = &[
    "SUMMARIZECOLUMNS in a row",
    "SUMMARIZECOLUMNS in a cell",
    "SUMMARIZE with ROLLUP read by another function",
    "rows as a filter under another relationship",
    // the questions about a type
    "ISCURRENCY",
    "ISDECIMAL",
    "ISDOUBLE",
    "ISINT64",
    "ISINTEGER",
    "ISNUMERIC",
    // the rows around the current one
    "INDEX",
    "OFFSET",
    "WINDOW",
];

/// The questions that ask the scalar `x` in each place.
fn places(x: &str) -> Vec<(&'static str, String)> {
    let probe = format!("DEFINE MEASURE Stock[probe] = {x} EVALUATE");
    vec![
        ("alone", format!("{probe} ROW(\"x\", [probe])")),
        (
            "measure",
            format!("{probe} SUMMARIZECOLUMNS(Cal[Year], \"q\", [Q], \"x\", [probe])"),
        ),
        ("column", format!("EVALUATE ADDCOLUMNS(Emp, \"x\", {x})")),
        (
            "iterator",
            format!("EVALUATE ROW(\"x\", CONCATENATEX(Emp, {x}, \"|\", Emp[Id]))"),
        ),
        (
            "filter",
            format!("EVALUATE ROW(\"x\", CALCULATE([Q], FILTER(ALL(Cal[Year]), NOT(ISBLANK({x})))))"),
        ),
    ]
}

/// `call` with its numbers made by the data.
fn from_data(call: &str) -> Option<String> {
    let (Some(Expr::Call { args, .. }), _) = bicraft_dax::parse_expression(call) else {
        return None;
    };
    let numbers = args.iter().flatten().filter(|a| matches!(a, Expr::Number { .. }));
    let spans: Vec<_> = numbers.map(Expr::span).collect();
    let mut text = call.to_string();
    for at in spans.iter().rev() {
        let n = text.get(at.start..at.end)?.to_string();
        text.replace_range(at.start..at.end, &format!("({n} + 0 * COUNTROWS(Stock))"));
    }
    (!spans.is_empty()).then_some(text)
}

fn questions(name: &str, call: &str) -> Vec<(&'static str, String)> {
    if let Some(e) = call.strip_prefix('@') {
        return vec![("visual", format!("{SHAPE}{e} EVALUATE 'V'"))];
    }
    let table = match call.strip_prefix("EVALUATE ") {
        Some(t) => t.to_string(),
        None if name.starts_with("INFO.") => format!("{name}()"),
        None => {
            let mut all = places(call);
            all.extend(from_data(call).into_iter().flat_map(|x| places(&x)));
            return all;
        }
    };
    let mut all = vec![("table", format!("EVALUATE {table}"))];
    // (these are asked of a query alone)
    let counted = !name.starts_with("INFO.") && name != "DETAILROWS" && name != "COLUMNSTATISTICS";
    if counted {
        all.extend(places(&format!("COUNTROWS({table})")));
        all.push((
            "as a filter",
            format!("EVALUATE ADDCOLUMNS(VALUES(Cal[Year]), \"x\", CALCULATE([Q], {table}))"),
        ));
        let row = "EVALUATE SELECTCOLUMNS(GENERATE(VALUES(Cal[Quarter])";
        all.push((
            "of a row",
            format!("{row}, CALCULATETABLE(ROW(\"n\", COUNTROWS({table})))), \"n\", [n])"),
        ));
    }
    all
}

#[test]
fn every_function_is_answered_by_the_plan_in_each_place() {
    let shown = std::env::var("BICRAFT_FUZZ_SHOWN").ok();
    let mut s = catalogue();
    let (mut asked, mut unsure) = (0usize, 0usize);
    let mut left: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut wrong = Vec::new();
    for (name, call) in calls() {
        if REFUSED.iter().any(|(n, _)| *n == name)
            || shown.as_ref().is_some_and(|t| !name.contains(t.as_str()))
        {
            continue;
        }
        for (place, q) in questions(name, call) {
            asked += 1;
            let (got, why): (Answer, _) = by_blocks(&mut s, &q);
            if let Some(why) = why {
                // (what the evaluator does not do either, or the validation of the query stops)
                let reference = evaluate(&mut s, &q, false);
                let none = |e: &String| e.contains("not supported") || e.contains("the query is not valid");
                if reference.as_ref().is_err_and(none) {
                    unsure += 1;
                    continue;
                }
                let error = if reference.is_err() { " (an error)" } else { "" };
                left.entry(why)
                    .or_default()
                    .push(format!("{name}/{place}{error}"));
                if shown.is_some() {
                    println!("{q}\n  {reference:?}");
                }
                continue;
            }
            if UNEVEN.contains(&name) || READER.contains(&name) {
                continue;
            }
            let reference = evaluate(&mut s, &q, false);
            if !as_the_reference(&reference, &got, false) {
                wrong.push(format!(
                    "{name}/{place}: {q}\n  {:?}",
                    apart(&reference, &got, EXACT)
                ));
            }
        }
    }
    let refused: usize = left.values().map(Vec::len).sum();
    println!(
        "{asked} asked, {refused} refused, {unsure} the evaluator does not answer, {} wrong",
        wrong.len()
    );
    let mut told: Vec<_> = left.into_iter().collect();
    told.sort_by_key(|(_, of)| std::cmp::Reverse(of.len()));
    let known = |t: &str| LEFT.iter().any(|why| t.contains(&format!(" {why}: ")));
    let told: Vec<String> = told
        .iter()
        .map(|(why, of)| format!("{} {why}: {}", of.len(), of.join(" ")))
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}\nleft:\n{}",
        wrong.len(),
        wrong.join("\n"),
        told.join("\n")
    );
    println!("left:\n{}", told.join("\n"));
    let new: Vec<&String> = told.iter().filter(|t| !known(t)).collect();
    assert!(
        new.is_empty(),
        "{refused} of {asked} refused, and for reasons not listed:\n{new:#?}"
    );
}

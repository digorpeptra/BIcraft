//! Groups by other columns than those that a filter keeps together (G1494): by day and country under pairs of a country and a year.
//! The judge is written apart, in DAX that lists no group: every row of one table beside every row of the other, those whose own
//! values are a combination kept, then the columns asked for.
//!
//! Role: check filter row

use super::super::same_tests::{Answer, Draw, reference, session, several};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::documented_tests::alike_as_it_is;
use super::tests::{Family, as_the_reference, by_blocks, compared, value};

/// A condition on a row of the columns `cols`, which holds for one value of `of` in about `of`.
fn condition(r: &mut Rng, cols: &[&str], of: u64) -> String {
    let parts = cols.iter().map(|c| match *c {
        "Prod[Name]" | "Prod[Cat]" => format!("LEN({c} & \"\") * {}", 1 + r.below(5)),
        _ => format!("MOD({c}, 7) * {}", 1 + r.below(5)),
    });
    let sum = parts.collect::<Vec<_>>().join(" + ");
    // (a blank is also what the rows without a match lead to, which the judge does not go through)
    let there: Vec<String> = cols.iter().map(|c| format!("NOT ISBLANK({c})")).collect();
    format!("{} && MOD({sum}, {of}) = {}", there.join(" && "), r.below(of))
}

/// The rows of every value of the columns `cols` that the condition `holds` keeps, as a filter.
fn rows_of(r: &mut Rng, cols: &[&str], holds: &str) -> String {
    let each: Vec<String> = cols.iter().map(|c| format!("ALLNOBLANKROW({c})")).collect();
    let all = match each.as_slice() {
        [one] => one.clone(),
        _ => format!("CROSSJOIN({})", each.join(", ")),
    };
    let rows = format!("FILTER({all}, {holds})");
    match r.chance(50) {
        true => format!("TREATAS({rows}, {})", cols.join(", ")),
        false => rows,
    }
}

/// A filter on columns of products and dates together, and the same as a condition on a row of each.
fn kept(r: &mut Rng) -> (String, String) {
    let mut cols = vec![
        *r.pick(&["Prod[Id]", "Prod[Id]", "Prod[Cat]", "Prod[Name]"]),
        *r.pick(&["Cal[Month]", "Cal[Month]", "Cal[Year]"]),
    ];
    if r.chance(35) {
        let more = *r.pick(&["Prod[Cat]", "Cal[Year]"]);
        if !cols.contains(&more) {
            cols.push(more);
        }
    }
    if r.chance(50) {
        cols.reverse();
    }
    let of = 2 + r.below(3);
    let holds = condition(r, &cols, of);
    (rows_of(r, &cols, &holds), holds)
}

/// Columns to group by, one of each table at least.
fn groups(r: &mut Rng) -> Vec<&'static str> {
    let mut by = vec![
        *r.pick(&["Prod[Id]", "Prod[Name]", "Prod[Cat]", "Prod[Price]"]),
        *r.pick(&["Cal[Date]", "Cal[Month]", "Cal[Year]", "Cal[Date]"]),
    ];
    if r.chance(30) {
        let more = *r.pick(&["Prod[Name]", "Cal[Month]", "Cal[Year]", "Prod[Cat]"]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    if r.chance(50) {
        by.reverse();
    }
    by
}

/// A value of every group, which tells nothing of it.
const ALWAYS: &str = "COUNTROWS(ALL(Sales)) + 1";

#[test]
fn the_groups_are_those_whose_own_rows_are_kept_together() {
    let mut wrong: Vec<String> = Vec::new();
    let (mut asked, mut some) = (0, 0);
    for seed in 0..24 {
        let mut r = Rng(0x1494_0000 + seed);
        let d = several(&mut r, false);
        let mut s = session(&d);
        for _ in 0..6 {
            let ((filter, holds), by) = (kept(&mut r), groups(&mut r));
            // (and another filter: on other columns together, one row of each table meets both)
            let more: &[&str] = match r.below(4) {
                0 => &["Prod[Id]"],
                1 => &["Cal[Month]"],
                2 => &["Prod[Cat]", "Cal[Month]"],
                _ => &[],
            };
            let (beside, also) = match more.is_empty() {
                true => (String::new(), String::new()),
                false => {
                    let holds = condition(&mut r, more, 2);
                    (
                        format!(", {}", rows_of(&mut r, more, &holds)),
                        format!(" && {holds}"),
                    )
                }
            };
            let named = by.iter().enumerate().map(|(i, c)| format!("\"g{i}\", {c}"));
            let named = named.collect::<Vec<_>>().join(", ");
            let want = format!(
                "EVALUATE DISTINCT(SELECTCOLUMNS(FILTER(CROSSJOIN(Prod, Cal), ({holds}){also}), {named}, \"a\", {ALWAYS}))"
            );
            let q = format!(
                "EVALUATE SELECTCOLUMNS(SUMMARIZECOLUMNS({}, {filter}{beside}, \"a\", {ALWAYS}), {named}, \"a\", [a])",
                by.join(", ")
            );
            let want = reference(&mut s, &want);
            assert!(want.is_ok(), "the judge: {want:?}");
            some += usize::from(matches!(&want, Ok(v) if v["results"][0]["rows"][0].is_object()));
            let ways: [(&str, Answer); 3] = [
                ("by blocks", by_blocks(&mut s, &q).0),
                ("as it is", evaluate(&mut s, &q, true)),
                ("general", reference(&mut s, &q)),
            ];
            for (way, got) in ways {
                asked += 1;
                if !as_the_reference(&want, &got, false) {
                    wrong.push(format!("{seed} {way}: {q}\n  {got:?}\n  not {want:?}"));
                }
            }
        }
    }
    assert!(some > 60, "{some} answers with a row");
    let first = wrong
        .iter()
        .take(3)
        .map(|w| w.chars().take(3_000).collect::<String>());
    assert!(
        wrong.is_empty(),
        "{} of {asked} wrong:\n{}",
        wrong.len(),
        first.collect::<Vec<_>>().join("\n")
    );
}

/// A question by other columns than those filtered together, with a value that other rows than the group's own may give.
fn beside_pairs(r: &mut Draw) -> String {
    let filter = match r.chance(70) {
        true => kept(r).0,
        false => r
            .pick::<&str>(&[
                "FILTER(SUMMARIZECOLUMNS(Prod[Cat], Cal[Year], \"v\", [Units]), [v] > 3)",
                "FILTER(SUMMARIZE(Sales, Prod[Id], Cal[Year], Cal[Month]), [Units] > 1)",
                "FILTER(SUMMARIZE(Sales, Sales[Tag], Cal[Year]), [Units] > 1)",
                "FILTER(CROSSJOIN(VALUES(Prod[Cat]), VALUES(Cal[Month]), VALUES(Cal[Year])), MOD(LEN(Prod[Cat] & \"\") + Cal[Month], 3) = 1)",
            ])
            .to_string(),
    };
    let by = match r.chance(80) {
        true => groups(r).join(", "),
        false => format!("{}, {}", r.group(), *r.pick(&["Cal[Date]", "Prod[Name]"])),
    };
    let v = value(r);
    let x = match r.below(7) {
        0 => format!("CALCULATE({v}, FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date])))"),
        1 => format!("CALCULATE({v}, FILTER(ALLSELECTED(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))"),
        2 => format!("TOTALYTD({v}, Cal[Date])"),
        3 => format!("CALCULATE({v}, ALL(Prod))"),
        4 => format!("CALCULATE({v}, DATEADD(Cal[Date], -1, MONTH))"),
        5 => ALWAYS.into(),
        _ => v,
    };
    let slicer = *r.pick(&[
        "",
        "",
        ", FILTER(ALLNOBLANKROW(Prod[Id]), MOD(Prod[Id], 7) < 4)",
        ", FILTER(ALLNOBLANKROW(Cal[Month]), Cal[Month] < 7)",
    ]);
    match r.below(5) {
        0 => {
            let (first, rest) = by.split_once(", ").unwrap_or((&by, ""));
            let rest = if rest.is_empty() {
                String::new()
            } else {
                format!("{rest}, ")
            };
            format!(
                "EVALUATE SUMMARIZECOLUMNS({rest}ROLLUPADDISSUBTOTAL({first}, \"s\"), {filter}{slicer}, \"a\", {x})"
            )
        }
        1 => format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({by}, \"a\", {x}), {filter}{slicer})"),
        2 => {
            format!("EVALUATE TOPN(5, SUMMARIZECOLUMNS({by}, {filter}{slicer}, \"a\", {x}), [a], DESC, {by})")
        }
        _ => format!("EVALUATE SUMMARIZECOLUMNS({by}, {filter}{slicer}, \"a\", {x})"),
    }
}

const BESIDE: &[Family] = &[("beside pairs", beside_pairs)];

#[test]
fn groups_beside_pairs_are_those_of_the_general_evaluator() {
    compared(|r| several(r, false), BESIDE);
}

#[test]
fn groups_beside_pairs_held_to_roles_are_those_of_the_general_evaluator() {
    compared(|r| several(r, true), BESIDE);
}

#[test]
fn groups_beside_pairs_are_alike_by_the_engine_as_it_is() {
    alike_as_it_is(beside_pairs);
}

/// Values of each group, listed under a filter on a column of the sales and one of a table they lead to, where another relationship
/// leads to the dates (G1488).
fn turned_under_pairs(r: &mut Draw) -> String {
    let own = *r.pick(&["Sales[Ship]", "Sales[Tag]", "Sales[Qty]"]);
    let led = *r.pick(&["Cal[Date]", "Cal[Month]", "Cal[Date]", "Prod[Name]"]);
    let filter = match r.chance(70) {
        true => format!("FILTER(SUMMARIZE(Sales, {own}, {led}), [Units] > {})", r.below(3)),
        false => format!(
            "FILTER(CROSSJOIN(VALUES({own}), VALUES({led})), MOD(LEN({own} & \"\") + LEN({led} & \"\"), 2) = {})",
            r.below(2)
        ),
    };
    let g = match r.chance(60) {
        true => own,
        false => r.group(),
    };
    let listed = *r.pick(&["Sales[Qty]", "Sales[Tag]", "Sales[Ship]", "Cal[Month]"]);
    let v = value(r);
    let of = match r.below(6) {
        0 => "SUMX(VALUES(Sales[Qty]), Sales[Qty])".to_string(),
        1 => format!("COUNTROWS(VALUES({listed}))"),
        2 => format!("CONCATENATEX(VALUES({listed}), {listed} & \"\", \",\", {listed})"),
        3 => format!("COUNTROWS(SUMMARIZE(Sales, {listed}, Sales[Prod]))"),
        4 => format!("SUMX(VALUES({listed}), CALCULATE({v}))"),
        _ => v,
    };
    let turned = "USERELATIONSHIP(Sales[Ship], Cal[Date])";
    let also = *r.pick(&["", "", ", ALLSELECTED(Cal[Date])", ", ALL(Cal)"]);
    let x = format!("CALCULATE({of}, {turned}{also})");
    match r.below(4) {
        0 => format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), \"a\", {x}), {filter})"),
        1 => format!("EVALUATE CALCULATETABLE(ROW(\"a\", {x}), {filter})"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, {filter}, \"a\", {x})"),
    }
}

#[test]
fn values_by_another_relationship_under_pairs_are_those_of_the_general_evaluator() {
    compared(
        |r| several(r, false),
        &[("turned under pairs", turned_under_pairs)],
    );
}

#[test]
fn values_by_another_relationship_under_pairs_are_alike_by_the_engine_as_it_is() {
    alike_as_it_is(turned_under_pairs);
}

/// The question of G1488, on its own rows.
#[test]
fn the_quantities_of_a_day_sent_are_those_that_the_second_relationship_leads_to() {
    let d = several(&mut Rng(11_026), false);
    let mut s = session(&d);
    let q = "EVALUATE SUMMARIZECOLUMNS(Sales[Ship], FILTER(SUMMARIZE(Sales, Sales[Ship], Cal[Date]), [Units] > 1), \"a\", \
             CALCULATE(SUMX(VALUES(Sales[Qty]), Sales[Qty]), USERELATIONSHIP(Sales[Ship], Cal[Date])))";
    let want = reference(&mut s, q);
    assert!(want.is_ok(), "{want:?}");
    for got in [by_blocks(&mut s, q).0, evaluate(&mut s, q, true)] {
        assert!(as_the_reference(&want, &got, false), "{got:?}\n  not {want:?}");
    }
}

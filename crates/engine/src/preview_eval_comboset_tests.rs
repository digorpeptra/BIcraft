//! Filters on several columns together (`preview_eval_comboset.rs`): a visual that a measure filters keeps
//! the general evaluator's pairs, triples and rows. `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run
//! more or others.

use super::super::together::CODED;
use super::*;

const VALUES: &[&str] = &[
    "SUM(Sales[Amount])",
    "SUM(Sales[Weight])",
    "COUNTROWS(Sales)",
    "MIN(Sales[Ship])",
    "AVERAGE(Sales[Amount])",
    "DISTINCTCOUNT(Sales[Prod])",
    "DISTINCTCOUNT(Prod[Name])",
    "COUNTROWS(Prod)",
    "COUNTROWS(VALUES(Cat[Name]))",
    "MEDIAN(Sales[Weight])",
    "SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))",
    "DIVIDE(SUM(Sales[Qty]), COUNTROWS(Sales))",
    "CALCULATE(SUM(Sales[Qty]), ALL(Prod))",
    "CALCULATE(SUM(Sales[Qty]), REMOVEFILTERS(Sales[Tag]))",
    "CALCULATE(COUNTROWS(Sales), REMOVEFILTERS(Cal))",
    "CALCULATE(SUM(Sales[Amount]), KEEPFILTERS(Sales[Tag] <> \"ab\"))",
    "CALCULATE(COUNTROWS(Sales), ALLSELECTED())",
    "IF(HASONEVALUE(Cat[Name]), SUM(Sales[Qty]), COUNTROWS(Prod))",
];

/// The combinations of a grouping whose values pass a condition, as the filter of another.
fn filtered(r: &mut Draw) -> Part {
    let many = [
        "Cal[Date]",
        "Sales[Ship]",
        "Prod[Id]",
        "Prod[Price]",
        "Sales[Prod]",
    ];
    let mut groups: Vec<&str> = Vec::new();
    while groups.len() < 2 || groups.len() < 3 && r.chance(30) {
        let g = r.group();
        // (a calculation item changes what is counted, not the filter)
        let second = many.contains(&g) && groups.iter().any(|h| many.contains(h));
        if !groups.contains(&g) && !second && !g.starts_with("Calc") && !g.starts_with("Sign") {
            groups.push(g);
        }
    }
    if groups.iter().any(|g| many.contains(g)) {
        groups.truncate(2);
    }
    let value = *r.pick(&[
        "COUNTROWS(Sales)",
        "SUM(Sales[Qty])",
        "SUM(Sales[Amount])",
        "MAX(Sales[Qty])",
    ]);
    let source = format!("SUMMARIZECOLUMNS({}, \"n\", {value})", groups.join(", "));
    let source = match r.chance(50) {
        true => format!("KEEPFILTERS({source})"),
        false => source,
    };
    let op = *r.pick(&[">", ">=", "<", "<>"]);
    let keep = format!("FILTER({source}, [n] {op} {})", r.below(4));
    // the same columns, some of them, or others
    let mut by: Vec<&str> = match r.below(4) {
        0 => vec![groups[0]],
        1 => vec![r.group()],
        _ => groups.clone(),
    };
    if r.chance(20) {
        let g = r.group();
        if !by.contains(&g) && !many.contains(&g) {
            by.push(g);
        }
    }
    let by = by.join(", ");
    // (values the general evaluator computes at once: the filter is what is compared)
    let items: Vec<Part> = (0..1 + r.below(3) as usize)
        .map(|i| item(i, Part::leaf(Kind::Number, *r.pick(VALUES))))
        .collect();
    let pattern = match r.below(3) {
        0 => format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({by}, $), {keep}) ORDER BY {by}"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({by}, {keep}, $) ORDER BY {by}"),
        _ => format!("DEFINE VAR f = {keep} EVALUATE SUMMARIZECOLUMNS({by}, f, $) ORDER BY {by}"),
    };
    Part::new(Kind::Query, &pattern, vec![Part::list(1, items)])
}

#[test]
fn a_filter_on_a_measure_keeps_the_general_evaluators_combinations() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0763_0001);
    let coded = CODED.with(std::cell::Cell::get);
    let mut tally = Tally::default();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let q = filtered(&mut r);
            let secured = !d.roles.is_empty() && k % 3 != 0;
            view(&mut s, &d, secured);
            let why = differs(&mut s, &q.text(), size, &mut tally);
            if why.is_some_and(|w| !super::subtotals::same_refusal(&w, "f")) {
                panic!("seed {seed} query {k}: {}", shrink(&d, q, secured));
            }
        }
    }
    println!(
        "{} answered, {} refused: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    assert!(tally.answered > tally.refused * 2, "{tally:?}");
    let coded = CODED.with(std::cell::Cell::get) - coded;
    assert!(
        coded as u64 > cases,
        "{coded} filters read as codes in {cases} queries"
    );
}

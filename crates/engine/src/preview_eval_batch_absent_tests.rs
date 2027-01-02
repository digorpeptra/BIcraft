//! Members that no row of the facts reaches, counted and filtered by, by the plan by blocks and by the general evaluator (G1427):
//! every table of members, every relationship between them and the facts, and every way to ask whether a member has something.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others, `BICRAFT_FUZZ_ROWS` larger tables (`preview_eval_batch_tests.rs`).

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::same_tests::{Draw, Few, fresh, inject, run, session, several, text, wider};
use super::tests::{Family, compared};

/// A table of members. Those of a table without a key are filters by their rows.
fn members(r: &mut Draw) -> &'static str {
    if r.has_many() && r.chance(65) {
        return r.pick::<&str>(&[
            "Team",
            "Team",
            "Team",
            "ALL(Team)",
            "VALUES(Team[Squad])",
            "VALUES(Team[Tag])",
            "SUMMARIZE(Team, Team[Squad], Team[Size])",
            "Plans",
        ]);
    }
    r.pick::<&str>(&[
        "Prod",
        "ALL(Prod)",
        "VALUES(Prod[Name])",
        "Cat",
        "VALUES(Cat[Name])",
        "Info",
        "Cal",
        "VALUES(Cal[Month])",
        "Stock",
        "VALUES(Sales[Tag])",
        "ALL(Sales[Tag])",
    ])
}

/// What a member has, blank where no row is its own.
fn had(r: &mut Draw, of: &str) -> String {
    let x = r.pick::<&str>(&[
        "SUM(Sales[Qty])",
        "SUM(Sales[Qty])",
        "COUNTROWS(Sales)",
        "MAX(Sales[Weight])",
        "DISTINCTCOUNT(Sales[Prod])",
        "SUM(Stock[Level])",
        "SUMX(Sales, Sales[Qty] * 2)",
    ]);
    match r.below(8) {
        0 => "[Units]".into(),
        1 => "[Lines]".into(),
        2 => "[Held]".into(),
        3 if r.has_many() => "[Aims]".into(),
        4 => format!("CALCULATE({x}, CROSSFILTER(Sales[Prod], Prod[Id], BOTH))"),
        5 => format!("CALCULATE({x}, {of})"),
        _ => format!("CALCULATE({x})"),
    }
}

/// Whether a member has nothing, or the contrary.
fn nothing(r: &mut Draw, of: &str) -> String {
    let x = had(r, of);
    match r.below(9) {
        0..=2 => format!("ISBLANK({x})"),
        3 => format!("{x} = 0"),
        4 => format!("NOT {x}"),
        5 => format!("NOT ISBLANK({x})"),
        6 => format!("VAR v = {x} RETURN v == BLANK() || v < 0"),
        7 => "ISEMPTY(CALCULATETABLE(Sales))".into(),
        _ => format!("{x} + 0 < 1"),
    }
}

fn absent(r: &mut Draw) -> String {
    let m = members(r);
    let test = nothing(r, m);
    let kept = format!("FILTER({m}, {test})");
    let x = match r.below(8) {
        0..=2 => format!("COUNTROWS({kept})"),
        3 => format!("COUNTROWS(EXCEPT({m}, {kept}))"),
        4 => format!("SUMX({m}, IF({test}, 1))"),
        5 => format!("VAR t = {kept} RETURN COUNTROWS(t)"),
        6 => format!("VAR t = {kept} RETURN CALCULATE(SUM(Sales[Qty]), t)"),
        _ => format!("IF(ISEMPTY({kept}), 0, 1)"),
    };
    let (g, k) = (r.group(), r.group());
    // (as often by the very column the relationship is on, which both tables have)
    let g = if r.chance(30) { "Sales[Tag]" } else { g };
    let both = if g == k {
        g.to_string()
    } else {
        format!("{g}, {k}")
    };
    match r.below(8) {
        0 => format!("EVALUATE ROW(\"a\", {x})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))"),
        2 => format!("EVALUATE SUMMARIZECOLUMNS({both}, \"a\", {x})"),
        3 => format!("DEFINE MEASURE Sales[Absent] = {x} EVALUATE SUMMARIZECOLUMNS({g}, \"a\", [Absent])"),
        4 => format!("EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"s\"), \"a\", {x})"),
        // (a visual with a filter on a measure)
        5 => {
            let own = nothing(r, "Sales");
            format!(
                "DEFINE VAR f = FILTER(KEEPFILTERS(VALUES({k})), {own}) EVALUATE SUMMARIZECOLUMNS({g}, f, \"a\", {x})"
            )
        }
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", {x})"),
    }
}

/// A grouping made in each cell under a table that filters it: the rows of a table of the model, which filter what they lead to, or
/// columns, which filter themselves.
fn grouped_under_rows(r: &mut Draw) -> String {
    let mut tables = vec!["Sales", "Sales", "Stock", "Prod", "Info"];
    if r.has_many() {
        tables.extend(["Team", "Plans"]);
    }
    let of = *r.pick::<&str>(&tables);
    let test = match of {
        "Sales" => "Sales[Qty] > 3",
        "Stock" => "Stock[Level] > 2",
        "Prod" => "Prod[Price] > 20",
        "Info" => "Info[Grade] = 1",
        "Team" => "Team[Size] > 1",
        _ => "Plans[Aim] > 1",
    };
    let filter = match r.below(7) {
        0 | 1 => of.to_string(),
        2 => format!("FILTER({of}, FALSE())"),
        3 | 4 => format!("FILTER({of}, {test})"),
        5 => format!("KEEPFILTERS(FILTER({of}, {test}))"),
        _ => "FILTER(ALL(Sales[Qty], Sales[Tag]), Sales[Qty] > 3)".into(),
    };
    let by = r.pick::<&str>(&["Prod[Cat]", "Prod[Name]", "Cat[Name]", "Cal[Year]", "Sales[Tag]"]);
    let v = r.pick::<&str>(&[
        "COUNTROWS(Prod)",
        "COUNTROWS(Cat)",
        "COUNTROWS(Cal)",
        "COUNTROWS(Info)",
        "AVERAGE(Info[Grade])",
        "SUM(Prod[Price])",
        "SUM(Sales[Qty])",
        "[Held]",
    ]);
    let made = format!("SUMMARIZECOLUMNS({by}, {filter}, \"@x\", {v})");
    let x = match r.below(3) {
        0 => format!("SUMX({made}, [@x])"),
        _ => format!("COUNTROWS({made})"),
    };
    let (g, k) = (r.group(), r.group());
    let under = r.pick::<&str>(&[
        "",
        "",
        ", TREATAS({1, 2, 3}, Sales[Qty])",
        ", TREATAS({-99}, Sales[Qty])",
    ]);
    match r.below(4) {
        0 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))"),
        1 if g != k => {
            format!(
                "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"s\", {k}, \"t\"){under}, \"a\", {x})"
            )
        }
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}{under}, \"a\", {x})"),
    }
}

const DRAWN: &[Family] = &[("absent", absent)];
const GROUPED: &[Family] = &[("grouped", grouped_under_rows)];

#[test]
fn members_without_a_row_answer_as_the_general_evaluator() {
    compared(wider, DRAWN);
}

#[test]
fn members_without_a_row_where_rows_lead_to_several() {
    compared(|r| several(r, false), DRAWN);
}

#[test]
fn members_without_a_row_under_roles() {
    compared(|r| several(r, true), DRAWN);
}

#[test]
fn groupings_in_cells_under_rows_answer_as_the_general_evaluator() {
    compared(wider, GROUPED);
}

#[test]
fn groupings_in_cells_under_rows_where_rows_lead_to_several() {
    compared(|r| several(r, false), GROUPED);
}

#[test]
fn groupings_in_cells_under_rows_and_roles() {
    compared(|r| several(r, true), GROUPED);
}

/// Whether a member has nothing is told by as few requests of the store as whether it has little, where the rows that are members are
/// related many-to-many to the facts (G1481): with a key and without, filtered one way and both, members on one row or several.
#[test]
fn nothing_is_judged_by_no_more_requests_than_little() {
    for (key, cross, rows) in [(false, "single", 60), (true, "single", 60), (false, "both", 160)] {
        let mut d = Few::new();
        for k in 0..400 {
            let member = text(format!("t{}", k * 7 % 30));
            d.row("Sales", &[("Tag", member), ("Qty", CellValue::Int(1 + k % 5))]);
        }
        for k in 0..rows {
            let size = if key { k } else { k % 5 };
            let member = text(format!("t{}", k % 40));
            let squad = text(format!("s{}", k % 7));
            d.row(
                "Team",
                &[("Tag", member), ("Squad", squad), ("Size", CellValue::Int(size))],
            );
        }
        let mut s = session(&d.0);
        let ends = json!({"from": "Sales[Tag]", "to": "Team[Tag]", "from_cardinality": "many", "to_cardinality": "many",
                          "cross_filter": cross});
        run(&mut s, "relationship.add", ends);
        inject(&s, &d.0);
        let mut asked = |test: &str| {
            fresh(&mut s);
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", COUNTROWS(FILTER(Team, {test}))) ORDER BY Sales[Tag]"
            );
            let told = run(&mut s, "dax.evaluate", json!({"query": q, "detail": true}));
            let requests = told["detail"]["storage_requests"].as_u64().unwrap();
            (told["results"][0]["rows"].clone(), requests)
        };
        let little: (Value, u64) = asked("CALCULATE(SUM(Sales[Qty])) < 1");
        for test in [
            "ISBLANK(CALCULATE(SUM(Sales[Qty])))",
            "NOT NOT ISBLANK(CALCULATE(SUM(Sales[Qty])))",
            "ISEMPTY(RELATEDTABLE(Sales))",
            "CALCULATE(COUNTROWS(Sales)) = 0",
        ] {
            let nothing = asked(test);
            assert_eq!(nothing.0, little.0, "{test}, key {key}, {cross}");
            assert!(
                nothing.1 <= little.1 + 2,
                "{test}, key {key}, {cross}: {} requests for {}",
                nothing.1,
                little.1
            );
        }
    }
}

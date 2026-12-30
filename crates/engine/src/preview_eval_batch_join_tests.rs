//! Natural joins, `ADDMISSINGITEMS`, cash flows and lines of least squares in the plan by blocks, against the general evaluator:
//! random queries where each cell or row has a table of its own, one side of a join is the same for all, sides are empty, and
//! columns are shared by name, by lineage, or reached by a relationship; and what one of them reads whatever the cells.
//!
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_FAILURES` and `BICRAFT_FUZZ_LEFT` as for
//! `preview_eval_batch_tests.rs`.

use super::super::same_tests::{Draw, plain, whole_of_them, wider};
use super::tests::compared;

/// A side of a join whose columns are among those of the others.
fn side(r: &mut Draw) -> String {
    let t = r.pick::<&str>(&[
        "Sales",
        "Prod",
        "Stock",
        "VALUES(Prod[Id])",
        "VALUES(Prod[Name])",
        "ALL(Prod[Name])",
        "SUMMARIZE(Sales, Prod[Name], Sales[Tag])",
        "SUMMARIZE(Sales, Prod[Id], \"n\", COUNTROWS(Sales))",
        "SUMMARIZECOLUMNS(Prod[Name], Cal[Year], \"u\", [Units])",
        "SELECTCOLUMNS(Sales, Sales[Tag], Prod[Name], \"q\", Sales[Qty] + 0)",
        "SELECTCOLUMNS(Sales, Sales[Tag], \"Q\", RELATED(Prod[Name]))",
        "SELECTCOLUMNS(Prod, Prod[Id], Prod[Name], \"q\", Prod[Id] * 1)",
        "ADDCOLUMNS(VALUES(Prod[Name]), \"Q\", [Units])",
        "TOPN(2, Prod, Prod[Id])",
        "CALCULATETABLE(Sales, ALL(Prod))",
        "CALCULATETABLE(Prod, ALL(Prod))",
    ]);
    match r.below(6) {
        0 => format!("FILTER({t}, FALSE())"),
        1 => format!("CALCULATETABLE({t}, Prod[Id] > {})", r.below(5)),
        _ => t.to_string(),
    }
}

fn join(r: &mut Draw) -> String {
    let f = r.pick::<&str>(&["NATURALINNERJOIN", "NATURALLEFTOUTERJOIN"]);
    let (a, b) = (side(r), side(r));
    match r.below(8) {
        0 => format!("{f}({f}({a}, {b}), {})", side(r)),
        _ => format!("{f}({a}, {b})"),
    }
}

/// A table with the combinations that are missing of it.
fn completed(r: &mut Draw) -> String {
    match r.below(6) {
        0 => "ADDMISSINGITEMS(Prod[Name], SUMMARIZECOLUMNS(Prod[Name], \"u\", [Units]), Prod[Name])".into(),
        1 => "ADDMISSINGITEMS(Prod[Name], Cal[Year], SUMMARIZECOLUMNS(Prod[Name], Cal[Year], \"u\", [Units]), Prod[Name], Cal[Year])"
            .into(),
        2 => "ADDMISSINGITEMS(Prod[Name], SUMMARIZECOLUMNS(Prod[Name], Sales[Tag], \"u\", [Units]), Prod[Name], Sales[Tag])".into(),
        3 => format!(
            "ADDMISSINGITEMS(Prod[Name], SUMMARIZECOLUMNS(Prod[Name], \"u\", [Units]), Prod[Name], FILTER(ALL(Prod[Id]), Prod[Id] > {}))",
            r.below(5)
        ),
        4 => "ADDMISSINGITEMS(Prod[Name], Cal[Year], SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Prod[Name], \"p\", Cal[Year], \"y\"), \"u\", [Units]), \
              ROLLUPISSUBTOTAL(Prod[Name], [p], Cal[Year], [y]))"
            .into(),
        _ => format!(
            "ADDMISSINGITEMS(Sales[Tag], SELECTCOLUMNS(FILTER(Sales, Sales[Qty] > {}), Sales[Tag], \"w\", Sales[Weight]), Sales[Tag])",
            r.below(4)
        ),
    }
}

/// Rows with an amount and a day, or numbers of a line.
fn numbers(r: &mut Draw) -> String {
    let t = r.pick::<&str>(&[
        "Sales",
        "FILTER(Sales, NOT(ISBLANK(Sales[Date])))",
        "TOPN(6, FILTER(Sales, NOT(ISBLANK(Sales[Date]))), Sales[Date], ASC)",
        "CALCULATETABLE(FILTER(Sales, NOT(ISBLANK(Sales[Date]))), ALL(Prod))",
        "SELECTCOLUMNS(FILTER(Sales, NOT(ISBLANK(Sales[Date]))), Sales[Date], Sales[Qty], Sales[Weight], Sales[Amount])",
    ]);
    let paid = r.pick::<&str>(&[
        "Sales[Qty] - 3",
        "Sales[Amount]",
        "Sales[Weight]",
        "IF(Sales[Qty] > 2, 5, -4)",
        "Sales[Tag]",
    ]);
    let rate = r.pick::<&str>(&["0.05", "[Units] / 100", "BLANK()", "DIVIDE(1, 3)", "\"0.1\""]);
    match r.below(6) {
        0 => format!("XNPV({t}, {paid}, Sales[Date], {rate})"),
        1 => format!("XIRR({t}, {paid}, Sales[Date])"),
        2 => format!("XIRR({t}, {paid}, Sales[Date], {rate}, [Units])"),
        3 => format!("XIRR({t}, {paid}, Sales[Date], , -1)"),
        4 => format!("MAXX(LINESTX({t}, {paid}, Sales[Qty]), [Slope1])"),
        _ => format!(
            "SUMX(LINESTX({t}, {paid}, INT(Sales[Date]), Sales[Qty], TRUE()), [Intercept] + [StandardError])"
        ),
    }
}

/// A value in rows, cells or under a filter.
fn placed(r: &mut Draw, x: &str) -> String {
    let g = r.group();
    match r.below(4) {
        0 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({x}))"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"u\", [Lines], \"a\", {x})"),
        2 => format!("EVALUATE ADDCOLUMNS(Prod, \"a\", {x})"),
        _ => format!(
            "EVALUATE ROW(\"a\", {x}, \"b\", CALCULATE({x}, Prod[Id] > {}))",
            r.below(5)
        ),
    }
}

fn tables(r: &mut Draw) -> String {
    let t = match r.below(3) {
        0 => completed(r),
        _ => join(r),
    };
    match r.below(4) {
        0 => format!("EVALUATE {t}"),
        1 => format!("EVALUATE CALCULATETABLE({t}, Prod[Id] > {})", r.below(4)),
        2 => format!(
            "EVALUATE GENERATE(SELECTCOLUMNS(VALUES(Prod[Id]), \"id\", Prod[Id]), CALCULATETABLE(SELECTCOLUMNS({t}, \"k\", 1)))"
        ),
        _ => placed(r, &format!("COUNTROWS({t})")),
    }
}

fn worth(r: &mut Draw) -> String {
    let x = numbers(r);
    // (an error says why there is none)
    let x = match r.chance(70) {
        true => format!("IFERROR({x}, -7)"),
        false => x,
    };
    placed(r, &x)
}

/// A grouping in each cell with filters, subtotals or the cells' own column, and rows of a table that filter another.
fn cells(r: &mut Draw) -> String {
    let g = r.group();
    let h = r.pick::<&str>(&["Prod[Cat]", "Prod[Name]", "Sales[Tag]", "Cal[Year]", "Cal[Month]"]);
    let filter = r.pick::<&str>(&[
        "",
        "",
        ", TREATAS({\"ab\", \"x\"}, Sales[Tag])",
        ", FILTER(ALL(Prod[Id]), Prod[Id] > 1)",
        ", FILTER(VALUES(Cal[Year]), Cal[Year] > 2020)",
        ", NONVISUAL(TREATAS({1, 2, 3}, Prod[Id]))",
        ", FILTER(VALUES(Prod[Name]), [Units] > 2)",
    ]);
    let by = match r.below(4) {
        0 => format!("ROLLUPADDISSUBTOTAL({h}, \"t\")"),
        1 => format!("{g}, {h}"),
        _ => h.to_string(),
    };
    let value = r.pick::<&str>(&[
        "[Units]",
        "COUNTROWS(Sales)",
        "SUM(Sales[Amount])",
        "MAX(Sales[Qty])",
    ]);
    let x = match r.below(5) {
        0 => format!(
            "CALCULATE([Units], FILTER({}, {}))",
            r.pick::<&str>(&["Sales", "Stock", "Prod"]),
            r.pick::<&str>(&["[Units] > 1", "TRUE()", "COUNTROWS(Sales) > 1"])
        ),
        1 => format!("CALCULATE({value}, TOPN({}, Sales, Sales[Qty]))", 1 + r.below(4)),
        2 => format!("COUNTROWS(SUMMARIZECOLUMNS({by}{filter}, \"@x\", {value}))"),
        _ => format!("MAXX(SUMMARIZECOLUMNS({by}{filter}, \"@x\", {value}), [@x])"),
    };
    placed(r, &x)
}

#[test]
fn groupings_in_cells_and_rows_as_filters_answer_as_the_general_evaluator() {
    compared(plain, &[("cells", cells)]);
    compared(whole_of_them, &[("cells", cells)]);
}

#[test]
fn joins_and_completed_tables_answer_as_the_general_evaluator() {
    compared(plain, &[("tables", tables)]);
    compared(whole_of_them, &[("tables", tables)]);
}

#[test]
fn cash_flows_and_lines_answer_as_the_general_evaluator() {
    compared(wider, &[("numbers", worth)]);
}

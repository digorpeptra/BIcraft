//! Natural joins, `ADDMISSINGITEMS`, cash flows and lines of least squares in the plan by blocks, against the general evaluator:
//! random queries where each cell or row has a table of its own, one side of a join is the same for all, sides are empty, and
//! columns are shared by name, by lineage, or reached by a relationship; and what one of them reads whatever the cells.
//!
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_FAILURES` and `BICRAFT_FUZZ_LEFT` as for
//! `preview_eval_batch_tests.rs`.

use super::super::same_tests::{
    Draw, EXACT, agree, filled, inject, of_rows, plain, reference, session, tagged, whole_of_them, wider,
};
use super::super::storage_fuzz::Rng;
use super::run::AMONG;
use super::run::join::UNREAD;
use super::tests::{by_blocks, compared};
use bicraft_vertipaq::CellValue;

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

/// What reads the rows of a join reads some of its columns: the others are not made, and the answer is the same.
#[test]
fn columns_of_a_join_that_nobody_reads_are_not_made() {
    let mut s = session(&plain(&mut Rng(12_053)));
    for (left, x) in [
        (
            true,
            "SUMX(NATURALINNERJOIN(Sales, Prod), Prod[Price] * Sales[Qty])",
        ),
        (true, "COUNTROWS(NATURALLEFTOUTERJOIN(Sales, Prod))"),
        (
            true,
            "MAXX(NATURALLEFTOUTERJOIN(Prod, SUMMARIZE(Sales, Prod[Id], \"n\", COUNTROWS(Sales))), [n])",
        ),
        // (a measure is computed for the whole row)
        (
            false,
            "SUMX(NATURALINNERJOIN(VALUES(Prod[Id]), VALUES(Prod[Id])), [Units])",
        ),
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"v\", {x})");
        let before = UNREAD.with(std::cell::Cell::get);
        let (got, why) = by_blocks(&mut s, &q);
        assert!(why.is_none(), "{why:?}: {q}");
        assert_eq!(UNREAD.with(std::cell::Cell::get) > before, left, "{q}");
        assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
    }
}

/// The texts of the longer side of a join are looked for among those of the shorter, whatever their case and the language of the
/// model; signs that no letter's place tells, by their keys.
#[test]
fn the_texts_of_a_long_side_are_looked_for_among_the_few_of_the_other() {
    for (culture, letters, told) in [
        ("en-US", ["Ab", "aB", "à", "À"], true),
        ("fr-FR", ["Ab", "aB", "à", "À"], true),
        ("fr-FR", ["Ab", "aB", "e\u{301}", "é"], false),
    ] {
        let d = tagged(of_rows(&mut Rng(40_053), 900), |i| match i % 50 {
            7 => String::new(),
            _ => format!("{}{}", letters[i % 4], i / 8),
        });
        let mut s = session(&d);
        s.model.as_mut().unwrap().culture = Some(culture.into());
        inject(&s, &d);
        let long = "SELECTCOLUMNS(Sales, \"k\", Sales[Tag] & \"\", \"q\", Sales[Qty])";
        let few = "SELECTCOLUMNS(TOPN(9, VALUES(Sales[Tag]), Sales[Tag], ASC), \"k\", UPPER(Sales[Tag]) & \"\", \"n\", 1)";
        for join in [
            format!("NATURALINNERJOIN({long}, {few})"),
            format!("NATURALINNERJOIN({few}, {long})"),
            format!("NATURALLEFTOUTERJOIN({long}, {few})"),
        ] {
            let q = format!("EVALUATE ROW(\"n\", COUNTROWS({join}), \"v\", SUMX({join}, [q] * (1 + [n])))");
            let before = AMONG.with(std::cell::Cell::get);
            let (got, why) = by_blocks(&mut s, &q);
            assert!(why.is_none(), "{why:?}: {q}");
            assert_eq!(AMONG.with(std::cell::Cell::get) > before, told, "{culture}: {q}");
            assert!(
                agree(&reference(&mut s, &q), &got, false, EXACT),
                "{culture}: {q}"
            );
        }
    }
}

/// Amounts beside numbers and beside each other, computed a block at a time in tables that the question makes.
#[test]
fn amounts_of_a_made_table_answer_as_the_general_evaluator() {
    // (drawn amounts, some past what is computed by blocks, then small ones with halves to round)
    let drawn = plain(&mut Rng(12_053));
    let small = filled(of_rows(&mut Rng(40_053), 900), "Amount", |i| match i % 11 {
        3 => CellValue::Null,
        _ => CellValue::Decimal(i as i64 * 12_345 - 3_000_001),
    });
    let small = filled(small, "Weight", |i| match i % 13 {
        5 => CellValue::Null,
        _ => CellValue::Real((i % 40) as f64 * 0.125 - 1.0),
    });
    // (and the least amount there is, alone in its group)
    let least = filled(small.clone(), "Amount", |i| {
        CellValue::Decimal(if i == 77 { i64::MIN } else { i as i64 * 3_001 })
    });
    let least = filled(least, "Qty", |i| {
        CellValue::Int(if i == 77 { 99 } else { i as i64 % 4 })
    });
    for d in [drawn, small, least] {
        let mut s = session(&d);
        let t = "SUMMARIZE(Sales, Sales[Tag], Sales[Qty], \"q\", SUM(Sales[Qty]), \"s\", SUM(Sales[Amount]), \"w\", SUM(Sales[Weight]), \"e\", CALCULATE(SUM(Sales[Amount]), Sales[Qty] = 1234))";
        for x in [
            // (an amount that is blank in every row: times another one it is a number)
            "([e] * [s] - ([s] + [s])) / 3.75",
            "([e] * ([w] + 1) - ([s] + [s])) / 3.75",
            "[s] * [w]",
            "[w] * [s] * 3",
            "[s] * [s]",
            "[s] - [s] * 0.37",
            "IF([s] > [w], [s], [s] * 2)",
            "IF([s] * [w] > 7 || [s] = 0, [w], 1)",
            "[s] + CURRENCY(1.25) - [s] * [w]",
            "ROUND([w], 1) + ROUND([w] * 7, -1)",
            "ROUND([s], 1) - ROUND([s] * [w], 6)",
            "ROUND([s] * 3, -1) + INT([s])",
            "INT([w] * 3) - INT([w]) * 2",
            "ROUND([w], BLANK()) * ROUND([w], 2.9)",
            "DATE(1990 + [w], [q], 3 - [q]) - DATE([q], 1, 1)",
        ] {
            // (added up, its members are folded; listed, its rows are computed by blocks)
            let folded = ["SUMX", "MINX", "AVERAGEX"]
                .map(|f| format!("EVALUATE SUMMARIZECOLUMNS(Cal[Year], \"v\", {f}({t}, {x}))"));
            let listed = format!("EVALUATE ADDCOLUMNS({t}, \"x\", {x}, \"y\", 2 * ({x}))");
            for q in folded.into_iter().chain([listed]) {
                let (got, why) = by_blocks(&mut s, &q);
                assert!(why.is_none(), "{why:?}: {q}");
                assert!(agree(&reference(&mut s, &q), &got, false, EXACT), "{q}");
            }
        }
    }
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

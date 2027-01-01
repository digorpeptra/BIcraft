//! What the plan by blocks asked cell by cell, or pair by pair (lot `cells-asked-together`): the wordings of each gap, over
//! tables of the size a tool is given.
//!
//! `asked_together` is the tool that times them: `BICRAFT_LARGE_MEMBERS` (`1000 10000`) members, `BICRAFT_LARGE_ROWS` rows
//! (1,000,000), `BICRAFT_LARGE_SECONDS` (5) at most for each answer, `BICRAFT_LARGE_ONLY` keeps the names that have it.

use std::time::Instant;

use bicraft_vertipaq::CellValue;
use serde_json::json;

use super::super::query::with_work_budget;
use super::super::same_tests::var;
use super::super::storage_fuzz::Rng;
use super::limits_tests::{alike, column, drawn, run};
use super::run::single_hits;
use super::set_by_blocks;
use super::tests::by_blocks;
use crate::Session;

/// The first day of the calendar of [`facts`], as days since 1899-12-30 (2015-01-01).
const FIRST_DAY: i64 = 42_005;

/// `rows` rows of facts of `members` members and as many days as three years have: a whole number, an amount and a decimal number
/// each, a member (`Cust`), a product of 200, a day.
pub(super) fn facts(rows: usize, members: usize) -> Session {
    let mut r = Rng(0x0C31);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Asked", "culture": "en-US"}));
    let days = 1_096;
    type Table<'a> = (&'a str, &'a [(&'a str, &'a str)]);
    let tables: [Table; 4] = [
        (
            "Cust",
            &[
                ("Key", "int64"),
                ("City", "string"),
                ("Name", "string"),
                ("Back", "int64"),
            ],
        ),
        ("Prod", &[("Key", "int64"), ("Kind", "string")]),
        (
            "Cal",
            &[
                ("Date", "dateTime"),
                ("Month", "int64"),
                ("Year", "int64"),
                ("Back", "int64"),
            ],
        ),
        (
            "Sales",
            &[
                ("Cust", "int64"),
                ("Prod", "int64"),
                ("Date", "dateTime"),
                ("Qty", "int64"),
                ("Amount", "decimal"),
                ("Weight", "double"),
            ],
        ),
    ];
    for (name, cols) in tables {
        let from = json!({"source_type": "m", "expression": "#table({}, {})"});
        run(&mut s, "table.add", json!({"name": name, "partition": from}));
        for (c, ty) in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty}),
            );
        }
    }
    for (from, to) in [
        ("Sales[Cust]", "Cust[Key]"),
        ("Sales[Prod]", "Prod[Key]"),
        ("Sales[Date]", "Cal[Date]"),
    ] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, of) in [
        ("Net", "SUM(Sales[Amount])"),
        ("Units", "SUM(Sales[Qty])"),
        ("Mass", "SUM(Sales[Weight])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": of}),
        );
    }
    let whole = |n: usize| (0..n as i64).map(CellValue::Int);
    let text = |p: &'static str, n: usize| (0..n).map(move |k| CellValue::Text(format!("{p}{k:07}")));
    let turn = |rows: usize, n: usize| (0..rows).map(|k| 1 + (k % n) as u32).collect::<Vec<u32>>();
    let dates = || (0..days as i64).map(|d| CellValue::DateTime((FIRST_DAY + d) as f64));
    let cities = (members / 100).clamp(3, 700);
    crate::preview::inject_table(
        &s,
        "Cust",
        members,
        vec![
            ("Key".into(), column(whole(members), turn(members, members))),
            (
                "City".into(),
                column(text("city ", cities), turn(members, cities)),
            ),
            (
                "Name".into(),
                column(text("name ", members), turn(members, members)),
            ),
            ("Back".into(), column(whole(5), turn(members, 5))),
        ],
    );
    crate::preview::inject_table(
        &s,
        "Prod",
        200,
        vec![
            ("Key".into(), column(whole(200), turn(200, 200))),
            ("Kind".into(), column(text("kind ", 12), turn(200, 12))),
        ],
    );
    let by = |n: usize| (0..days).map(|d| 1 + (d / n) as u32).collect::<Vec<u32>>();
    crate::preview::inject_table(
        &s,
        "Cal",
        days,
        vec![
            ("Date".into(), column(dates(), turn(days, days))),
            ("Month".into(), column(whole(36), by(31))),
            ("Year".into(), column((2015..2018).map(CellValue::Int), by(366))),
            ("Back".into(), column(whole(5), turn(days, 5))),
        ],
    );
    let many = rows / 2 + 1;
    let amounts = (0..many as i64).map(|k| CellValue::Decimal(k * 37 - 5_000));
    let weights = (0..many).map(|k| CellValue::Real(k as f64 / 7.0));
    let cols = vec![
        (
            "Cust".into(),
            column(whole(members), drawn(&mut r, rows, members)),
        ),
        ("Prod".into(), column(whole(200), drawn(&mut r, rows, 200))),
        ("Date".into(), column(dates(), drawn(&mut r, rows, days))),
        ("Qty".into(), column(whole(20), drawn(&mut r, rows, 20))),
        ("Amount".into(), column(amounts, drawn(&mut r, rows, many))),
        ("Weight".into(), column(weights, drawn(&mut r, rows, many))),
    ];
    crate::preview::inject_table(&s, "Sales", rows, cols);
    s
}

/// The questions, each by the part of the lot it is of. `{T}` is a tenth of the members.
const ASKED: &[(&str, &str)] = &[
    (
        "G1168b RANK by group, a measure",
        "SUMMARIZECOLUMNS(Cust[Key], Cust[City], \"a\", RANK(SKIP, ALL(Cust[Key], Cust[City]), ORDERBY([Net], DESC), PARTITIONBY(Cust[City])))",
    ),
    (
        "G1168b counted by hand",
        "SUMMARIZECOLUMNS(Cust[Key], \"a\", VAR me = [Net] RETURN COUNTROWS(FILTER(ALL(Cust[Key]), [Net] > me)) + 1)",
    ),
    (
        "G923b a ratio",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE(DIVIDE([Net], [Units]), TOPN(10, SUMMARIZE(Sales, Prod[Kind], Cal[Month]), [Net])))",
    ),
    (
        "G923b decimal numbers",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE([Mass], TOPN(10, SUMMARIZE(Sales, Prod[Kind], Cal[Month]), [Net])))",
    ),
    (
        "G923b a distinct count",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE(DISTINCTCOUNT(Sales[Cust]), TOPN(10, SUMMARIZE(Sales, Prod[Kind], Cal[Month]), [Net])))",
    ),
    (
        "G643a running balance",
        "SUMMARIZECOLUMNS(Cust[City], Cal[Month], \"a\", VAR l = MAX(Cal[Date]) RETURN CALCULATE(SUMX(Sales, Sales[Amount] * RELATED(Prod[Key])), FILTER(ALL(Cal), Cal[Date] <= l)))",
    ),
    (
        "G643a running balance of each member",
        "SUMMARIZECOLUMNS(Cust[Key], Cal[Year], \"a\", VAR l = MAX(Cal[Date]) RETURN CALCULATE(SUMX(Sales, Sales[Amount] * RELATED(Prod[Key])), FILTER(ALL(Cal), Cal[Date] <= l)))",
    ),
    (
        "G643b decimals between limits",
        "ROW(\"a\", SUMX(Sales, VAR d = Sales[Weight] RETURN CALCULATE([Mass], FILTER(ALL(Sales), Sales[Weight] <= d && Sales[Weight] > d - 100))))",
    ),
    (
        "G643b decimals up to each member",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] RETURN CALCULATE([Mass], FILTER(ALL(Cust[Key]), Cust[Key] <= c && Cust[Key] > c - {T}))))",
    ),
    (
        "G846 a share of the group",
        "ROW(\"a\", VAR t = ADDCOLUMNS(SUMMARIZE(Cust, Cust[Key], Cust[City]), \"v\", [Net]) RETURN SUMX(t, DIVIDE([v], SUMX(FILTER(t, Cust[City] = EARLIER(Cust[City])), [v]))))",
    ),
    (
        "G846 a rank of a filtered table",
        "ROW(\"a\", SUMX(SUMMARIZE(Cust, Cust[Key], Cust[City]), VAR g = Cust[City] RETURN RANKX(FILTER(ALL(Cust[Key], Cust[City]), Cust[City] = g), [Net])))",
    ),
    (
        "G846 not in",
        "ROW(\"a\", COUNTROWS(FILTER(VALUES(Cust[Key]), NOT Cust[Key] IN CALCULATETABLE(VALUES(Sales[Cust]), Sales[Qty] > 18, ALL(Cust)))))",
    ),
    (
        "G846 blanks counted",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), IF(ISBLANK([Net]), 1)))",
    ),
    (
        "G846 a window in a measure",
        "SUMMARIZECOLUMNS(Cust[Key], \"a\", CALCULATE([Net], OFFSET(-1, ALL(Cust[Key]), ORDERBY(Cust[Key]))))",
    ),
    (
        "G846 a window over what is shown",
        "ROW(\"a\", SUMX(ADDCOLUMNS(SUMMARIZE(Sales, Cust[Key], Cust[City]), \"r\", RANK(DENSE, SUMMARIZE(Sales, Cust[Key], Cust[City]), ORDERBY([Net], DESC), PARTITIONBY(Cust[City]))), [r]))",
    ),
    (
        "G923a a filter of the cell",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", VAR q = MAX(Cust[Back]) RETURN MAXX(SUMMARIZECOLUMNS(Cal[Month], TREATAS({q}, Sales[Qty]), \"x\", [Net]), [x]))",
    ),
    (
        "G923a under rows",
        "ROW(\"a\", SUMX(Cust, MAXX(CALCULATETABLE(SUMMARIZECOLUMNS(Cal[Year], \"x\", [Net])), [x])))",
    ),
    (
        "G923a under a list",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE(MAXX(SUMMARIZECOLUMNS(Cal[Month], \"x\", [Net]), [x]), TOPN(3, VALUES(Prod[Key]), [Net])))",
    ),
    (
        "G923c a period moved by the row",
        "ROW(\"a\", SUMX(VALUES(Cal[Date]), VAR n = CALCULATE(MAX(Cal[Back])) RETURN CALCULATE([Net], DATEADD(Cal[Date], -n, MONTH))))",
    ),
    (
        "G923c days in a period",
        "ROW(\"a\", SUMX(VALUES(Cal[Date]), VAR d = Cal[Date] VAR n = CALCULATE(MAX(Cal[Back])) RETURN CALCULATE([Net], DATESINPERIOD(Cal[Date], d, -n, MONTH))))",
    ),
    (
        "G923d ALLSELECTED of some columns",
        "SUMMARIZECOLUMNS(Cust[City], Cal[Month], \"a\", CALCULATE([Net], ALLSELECTED(Cust[City])))",
    ),
    (
        "G923d ALLSELECTED of a filter of two",
        "SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE(CALCULATE([Net], ALLSELECTED(Prod[Kind])), TOPN(4, SUMMARIZE(Sales, Prod[Kind], Cal[Year]), [Net])))",
    ),
    (
        "G1094a distinct count of a stretch",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] RETURN CALCULATE(DISTINCTCOUNT(Sales[Prod]), FILTER(ALL(Cust[Key]), Cust[Key] <= c && Cust[Key] > c - {T}))))",
    ),
    (
        "G1094a many values of a stretch",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] RETURN CALCULATE(DISTINCTCOUNT(Sales[Amount]), FILTER(ALL(Cust[Key]), Cust[Key] <= c && Cust[Key] > c - {T}))))",
    ),
    (
        "G1094a median of a stretch",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] RETURN CALCULATE(MEDIAN(Sales[Weight]), FILTER(ALL(Cust[Key]), Cust[Key] <= c && Cust[Key] > c - {T}))))",
    ),
    (
        "G1094b a join, a filter",
        "ROW(\"a\", SUMX(VALUES(Prod[Key]), CALCULATE([Net], NATURALINNERJOIN(Sales, Prod))))",
    ),
    (
        "G1094b a join beside a filter",
        "ROW(\"a\", SUMX(VALUES(Prod[Key]), CALCULATE([Net], NATURALINNERJOIN(Sales, Prod), Sales[Qty] > 0)))",
    ),
    (
        "G1094c a rank by what goes back",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), RANKX(VALUES(Cust[Key]), CALCULATE([Units], ALLSELECTED(Sales[Qty])), [Units])))",
    ),
    (
        "G1094d members shown, a filter",
        "SUMMARIZECOLUMNS(Cust[Key], \"a\", VAR c = MAX(Cust[Key]) RETURN CALCULATE([Net], CALCULATETABLE(FILTER(VALUES(Cust[Key]), Cust[Key] <= c), ALLSELECTED(Cust))))",
    ),
    (
        "G1094d members of each city",
        "ROW(\"a\", SUMX(SUMMARIZE(Cust, Cust[City], Cust[Key]), VAR c = Cust[Key] RETURN CALCULATE([Net], FILTER(CALCULATETABLE(VALUES(Cust[Key]), ALL(Cust[Key])), Cust[Key] <= c))))",
    ),
    (
        "G1094d two numbers",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] VAR m = [Net] RETURN SUMX(FILTER(ALL(Cust[Key]), Cust[Key] < c && [Net] > m), [Net])))",
    ),
    (
        "G1094d texts",
        "ROW(\"a\", SUMX(VALUES(Cust[Name]), VAR c = Cust[Name] RETURN SUMX(FILTER(ALL(Cust[Name]), Cust[Name] <= c), [Net])))",
    ),
    (
        "G1094e a line of all but it",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), VAR c = Cust[Key] RETURN MAXX(LINESTX(FILTER(ALL(Cust[Key]), Cust[Key] <> c), [Net], Cust[Key]), [Slope1])))",
    ),
    (
        "G1094e pairs, one filter",
        "ROW(\"a\", CALCULATE([Net], FILTER(CROSSJOIN(VALUES(Cust[Key]), VALUES(Sales[Qty])), MOD(Cust[Key] + Sales[Qty], 2) = 0)))",
    ),
    (
        "G686b filtered by a measure of two",
        "SUMMARIZECOLUMNS(Prod[Kind], FILTER(SUMMARIZE(Sales, Cust[Key], Prod[Key]), [Units] > 12), \"a\", [Net])",
    ),
    (
        "G758a combinations of each cell",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), CALCULATE(COUNTROWS(SUMMARIZE(Sales, Prod[Key], Cal[Month])))))",
    ),
    (
        "G1036b median of members",
        "SUMMARIZECOLUMNS(Cal[Month], \"a\", MEDIANX(VALUES(Cust[Key]), [Net]))",
    ),
    (
        "G1036b rows numbered",
        "ROW(\"a\", SUMX(ADDCOLUMNS(SUMMARIZE(Sales, Cust[Key], Cal[Month]), \"r\", ROWNUMBER(SUMMARIZE(ALL(Sales), Cust[Key], Cal[Month]), ORDERBY([Net], DESC, Cal[Month]), PARTITIONBY(Cust[Key]))), [r]))",
    ),
];

/// How the time of each question of [`ASKED`] grows with the members, on 1 and all threads, and why cells were asked alone.
#[test]
#[ignore = "a tool: run by name, in release, with BICRAFT_REAL_LIMITS=1 at the build"]
fn asked_together() {
    let rows = var("BICRAFT_LARGE_ROWS", 1_000_000) as usize;
    let ms = var("BICRAFT_LARGE_SECONDS", 5) * 1000;
    let only = std::env::var("BICRAFT_LARGE_ONLY").unwrap_or_default();
    let sizes = std::env::var("BICRAFT_LARGE_MEMBERS").unwrap_or_else(|_| "1000 10000".into());
    let mut stopped = std::collections::HashSet::new();
    for size in sizes.split_whitespace().map(|n| n.parse::<usize>().unwrap()) {
        println!("{size} members, {rows} rows: ms on all threads, then on 1, rows of the answer");
        let mut s = facts(rows, size);
        for (name, q) in ASKED.iter().filter(|(n, _)| n.contains(&only)) {
            if stopped.contains(name) {
                continue;
            }
            let q = q.replace("{T}", &(size / 10).to_string());
            let mut ask = |threads: Option<usize>| {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let p = json!({"query": format!("EVALUATE {q}"), "timeout_ms": ms, "max_rows": 3});
                set_by_blocks(true);
                let from = Instant::now();
                bicraft_scan::set_threads(threads);
                let a = s.execute("dax.evaluate", &p);
                bicraft_scan::set_threads(None);
                let took = from.elapsed().as_secs_f64() * 1e3;
                set_by_blocks(false);
                (a, took)
            };
            // (asked again and again, for a debugger to look at)
            for _ in 0..var("BICRAFT_ASKED_AGAIN", 0) {
                let _ = ask(None);
            }
            super::run::single_hits();
            let first = ask(None);
            let alone = super::run::single_hits();
            // (one stopped is not asked again)
            let (a, many, one) = match first.0.is_err() {
                true => (first.0, first.1, 0.0),
                false => {
                    let (a, many) = ask(None);
                    (a, many, ask(Some(1)).1)
                }
            };
            let end = match &a {
                Ok(v) => v["results"][0]["rows"][0].to_string(),
                Err(e) => {
                    stopped.insert(name);
                    e.clone()
                }
            };
            let end: String = end.chars().take(70).collect();
            println!("{name:<40} {many:>9.1} {one:>9.1}  {end}  {alone:?}");
        }
    }
}

/// (`BICRAFT_ASKED_MOST` is another `most`: what the work of a question is, looked for.)
///
/// Each of `asked` is answered as the general evaluator does over few members, and over many within `most` rows of work, none of its
/// cells asked by itself.
fn asked_at_once(asked: &[&str], (few, many): (&mut Session, &mut Session), most: u64) {
    for q in asked {
        let small = q.replace("{T}", "20");
        single_hits();
        alike(few, &small);
        let q = format!("EVALUATE {}", q.replace("{T}", "700"));
        single_hits();
        let (got, why) = with_work_budget(var("BICRAFT_ASKED_MOST", most), || by_blocks(many, &q));
        assert_eq!(why, None, "{q}");
        assert!(got.is_ok(), "{q}: {got:?}");
        assert_eq!(single_hits(), Default::default(), "{q}");
    }
}

/// A table that is one for every cell is put in order once, whatever tells the cells apart: a rank by group in a measure, rows
/// numbered beside themselves, a rank by what goes back to the filters around.
#[test]
fn a_table_that_is_one_for_every_cell_is_made_once() {
    asked_at_once(
        &[
            "SUMMARIZECOLUMNS(Cust[Key], Cust[City], \"a\", RANK(SKIP, ALL(Cust[Key], Cust[City]), ORDERBY([Net], DESC), PARTITIONBY(Cust[City])))",
            "ADDCOLUMNS(SUMMARIZE(Sales, Cust[Key], Cust[City]), \"a\", RANK(DENSE, SUMMARIZE(Sales, Cust[Key], Cust[City]), ORDERBY([Units], DESC), PARTITIONBY(Cust[City])))",
            "ADDCOLUMNS(SUMMARIZE(Sales, Cust[Key], Cust[City]), \"a\", ROWNUMBER(SUMMARIZE(ALL(Sales), Cust[Key], Cust[City]), ORDERBY([Units], DESC, Cust[Key]), PARTITIONBY(Cust[City])))",
            "ADDCOLUMNS(VALUES(Cust[Key]), \"a\", RANKX(VALUES(Cust[Key]), CALCULATE([Units], ALLSELECTED(Sales[Qty])), [Units]))",
        ],
        (&mut facts(3_000, 150), &mut facts(20_000, 4_000)),
        600_000,
    );
}

/// A filter on columns of several tables, another for each cell, is rows of the one table read, whatever is read of them.
#[test]
fn columns_of_several_tables_filter_every_cell_at_once() {
    let of = |x: &str, t: &str| format!("SUMMARIZECOLUMNS(Cust[City], \"a\", CALCULATE({x}, {t}))");
    let top = "TOPN(5, SUMMARIZE(Sales, Prod[Kind], Cal[Month]), [Net])";
    let mut asked: Vec<String> = [
        "DIVIDE([Net], [Units])",
        "[Mass]",
        "DISTINCTCOUNT(Sales[Cust])",
        "MEDIAN(Sales[Weight])",
        "SUMX(Sales, Sales[Qty] * RELATED(Prod[Key]))",
    ]
    .iter()
    .map(|x| of(x, top))
    .collect();
    asked.push(of("[Mass]", &format!("KEEPFILTERS({top})")));
    asked.push(of(
        "[Mass]",
        "FILTER(CROSSJOIN(VALUES(Prod[Kind]), VALUES(Cal[Year])), [Units] > 40)",
    ));
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(
        &asked,
        (&mut facts(3_000, 300), &mut facts(20_000, 2_000)),
        900_000,
    );
}

/// What each member's wide stretch of the others holds, its different values or their middle, is told from that of the member beside it.
#[test]
fn values_of_a_stretch_follow_those_of_the_one_beside() {
    let of = |x: &str, k: &str| {
        format!(
            "ADDCOLUMNS(VALUES(Cust[Key]), \"a\", VAR c = Cust[Key] RETURN CALCULATE({x}, FILTER(ALL(Cust[Key]), {k})))"
        )
    };
    let (behind, uneven) = (
        "Cust[Key] <= c && Cust[Key] > c - {T}",
        "Cust[Key] <= c + MOD(c * 7919, {T}) && Cust[Key] > c - {T}",
    );
    let (mut even, mut others) = (Vec::new(), Vec::new());
    for x in [
        "DISTINCTCOUNT(Sales[Prod])",
        "DISTINCTCOUNTNOBLANK(Sales[Amount])",
        "MEDIAN(Sales[Weight])",
        "PERCENTILE.INC(Sales[Qty], 0.3)",
    ] {
        even.push(of(x, behind));
        others.push(of(x, uneven));
    }
    let (few, many) = (&mut facts(3_000, 150), &mut facts(20_000, 4_000));
    let even: Vec<&str> = even.iter().map(String::as_str).collect();
    asked_at_once(&even, (few, many), 3_000_000);
    // (stretches of any length go through the order several times; each read whole, those of the amounts are some 660 million)
    let others: Vec<&str> = others.iter().map(String::as_str).collect();
    asked_at_once(&others, (few, many), 100_000_000);
}

/// Decimal numbers between two limits that each of many rows sets are the exact difference of two sums, no row being given to
/// each cell that sees it.
#[test]
fn decimal_numbers_between_limits_are_added_once() {
    let of = |x: &str| {
        format!(
            "ADDCOLUMNS(Sales, \"a\", VAR d = Sales[Weight] RETURN CALCULATE({x}, FILTER(ALL(Sales), Sales[Weight] <= d && Sales[Weight] > d - {{T}})))"
        )
    };
    let asked = [of("[Mass]"), of("AVERAGE(Sales[Weight])")];
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(&asked, (&mut facts(1_500, 50), &mut facts(12_000, 50)), 500_000);
}

/// A grouping in each cell is made for all of them at once where its filters differ by cell, and under rows and lists of values.
#[test]
fn groupings_in_cells_are_made_together_whatever_filters_these() {
    let by_city = |x: &str| format!("SUMMARIZECOLUMNS(Cust[City], \"a\", {x})");
    let asked = [
        by_city(
            "VAR q = MAX(Cust[Back]) RETURN MAXX(SUMMARIZECOLUMNS(Cal[Month], TREATAS({q, q + 7}, Sales[Qty]), \"x\", [Net]), [x])",
        ),
        by_city(
            "CALCULATE(MAXX(SUMMARIZECOLUMNS(Cal[Month], \"x\", [Net]), [x]), TOPN(3, VALUES(Prod[Key]), [Net]))",
        ),
        by_city(
            "CALCULATE(SUMX(SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Cal[Year], \"t\"), \"x\", [Units]), [x] * IF([t], 1000, 1)), TOPN(3, VALUES(Prod[Key]), [Net]))",
        ),
        "ADDCOLUMNS(Cust, \"a\", MAXX(CALCULATETABLE(SUMMARIZECOLUMNS(Cal[Year], \"x\", [Net])), [x]))"
            .to_string(),
    ];
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(
        &asked,
        (&mut facts(3_000, 60), &mut facts(20_000, 2_000)),
        2_000_000,
    );
}

/// Days moved by another number of periods in each row are moved for each different number, not for each row.
#[test]
fn periods_that_move_by_a_number_of_the_row_move_together() {
    let of = |t: &str| {
        format!(
            "ADDCOLUMNS(VALUES(Cal[Date]), \"a\", VAR n = CALCULATE(MAX(Cal[Back])) RETURN CALCULATE([Net], {t}))"
        )
    };
    let asked = [
        of("DATEADD(Cal[Date], -n, MONTH)"),
        of("DATEADD(Cal[Date], IF(n = 2, BLANK(), n), DAY)"),
        of("DATESYTD(Cal[Date], IF(n = 1, \"6-30\", \"12-31\"))"),
        of("PARALLELPERIOD(Cal[Date], -n, QUARTER)"),
        "ADDCOLUMNS(CROSSJOIN(VALUES(Cal[Year]), VALUES(Cust[Back])), \"a\", CALCULATE([Net], DATEADD(Cal[Date], -Cust[Back], YEAR)))".to_string(),
    ];
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(&asked, (&mut facts(3_000, 60), &mut facts(20_000, 60)), 3_000_000);
    // (a number of periods that is an error is that of its rows alone)
    let q = of("DATEADD(Cal[Date], IF(n = 2, VALUE(\"x\"), n), DAY)");
    alike(
        &mut facts(500, 10),
        &q.replace("CALCULATE([Net]", "IFERROR(CALCULATE([Net]")
            .replace(", DAY)))", ", DAY)), -1))"),
    );
}

/// The members before each one that also sold more, those before it by name, and those that a table under other filters keeps are
/// told without a pair of each two.
#[test]
fn members_by_two_numbers_or_by_name_are_not_paired() {
    let of = |x: &str| {
        format!("ADDCOLUMNS(VALUES(Cust[Key]), \"a\", VAR c = Cust[Key] VAR m = [Units] RETURN {x})")
    };
    let two = "FILTER(ALL(Cust[Key]), Cust[Key] < c && [Units] > m)";
    let named = "FILTER(ALL(Cust[Name]), Cust[Name] <= c && Cust[Name] > \"name 0000010\")";
    let asked = [
        of(&format!("SUMX({two}, [Net])")),
        of(&format!("COUNTROWS({two})")),
        of("MAXX(FILTER(ALL(Cust[Key]), Cust[Key] >= c - 900 && Cust[Key] < c && [Units] <= m), [Mass])"),
        format!("ADDCOLUMNS(VALUES(Cust[Name]), \"a\", VAR c = Cust[Name] RETURN SUMX({named}, [Net]))"),
        format!("ADDCOLUMNS(VALUES(Cust[Name]), \"a\", VAR c = Cust[Name] RETURN CALCULATE([Net], {named}))"),
        "SUMMARIZECOLUMNS(Cust[Key], \"a\", VAR c = MAX(Cust[Key]) RETURN CALCULATE([Net], CALCULATETABLE(FILTER(VALUES(Cust[Key]), Cust[Key] <= c), ALL(Cust))))".to_string(),
    ];
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(
        &asked,
        (&mut facts(3_000, 150), &mut facts(20_000, 4_000)),
        1_500_000,
    );
}

/// The rows that a join of the facts with another table has are rows of the facts, marked once for every cell, beside another filter too.
#[test]
fn the_rows_of_a_join_are_marked_once() {
    let of = |x: &str| format!("ADDCOLUMNS(VALUES(Prod[Key]), \"a\", CALCULATE({x}))");
    let asked = [
        of("[Net], NATURALINNERJOIN(Sales, Prod), Sales[Qty] > 0"),
        of("DISTINCTCOUNT(Sales[Cust]), NATURALINNERJOIN(Sales, Prod)"),
        of("[Mass], FILTER(NATURALINNERJOIN(Sales, Prod), Sales[Qty] > 3)"),
    ];
    let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
    asked_at_once(&asked, (&mut facts(400, 60), &mut facts(20_000, 60)), 150_000);
}

/// A visual filtered by a measure of two columns that it does not show is read without writing out the pairs that the measure keeps.
#[test]
fn pairs_kept_by_a_measure_are_not_written_out() {
    let q = "SUMMARIZECOLUMNS(Prod[Kind], FILTER(SUMMARIZE(Sales, Cust[Key], Prod[Key]), [Units] > 12), \"a\", [Net])";
    alike(&mut facts(3_000, 60), q);
    let mut s = facts(20_000, 2_000);
    let written = || super::super::together::WRITTEN.with(std::cell::Cell::get);
    let before = written();
    by_blocks(&mut s, &format!("EVALUATE {q}")).0.unwrap();
    assert_eq!(written(), before, "{q}");
}

/// Rows without a key filter the table on the other side of a many-to-many relationship, and one that they reach by two ways, for every
/// cell at once: the keys that are blank or that the other side does not have included.
#[test]
fn rows_without_a_key_filter_through_many_to_many_and_by_two_ways() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Ways"}));
    // (H and T have no key; the keys 7 and 8 are on one side alone)
    let tables = [
        (
            "H",
            "[c = Int64.Type, g = Int64.Type, a = Int64.Type, b = Int64.Type, q = Int64.Type]",
            "each {Number.Mod(_, 6), if Number.Mod(_, 11) = 0 then null else Number.Mod(_ * 5, 8), Number.Mod(_, 4), Number.Mod(_ * 3, 5), Number.Mod(_, 9)}",
            60,
        ),
        (
            "M",
            "[g = Int64.Type, v = Int64.Type]",
            "each {if Number.Mod(_, 13) = 0 then null else Number.Mod(_ * 7, 9), _}",
            50,
        ),
        ("A", "[a = Int64.Type]", "each {_}", 4),
        ("B", "[b = Int64.Type]", "each {_}", 5),
        (
            "T",
            "[a = Int64.Type, b = Int64.Type, w = Int64.Type]",
            "each {Number.Mod(_, 4), Number.Mod(_ * 2, 5), _}",
            40,
        ),
    ];
    for (name, ty, row, n) in tables {
        let m = format!("#table(type table {ty}, List.Transform({{0..{}}}, {row}))", n - 1);
        run(&mut s, "table.import", json!({"name": name, "m": m}));
    }
    for (from, to, many, both) in [
        ("M[g]", "H[g]", true, false),
        ("H[a]", "A[a]", false, true),
        ("H[b]", "B[b]", false, true),
        ("T[a]", "A[a]", false, false),
        ("T[b]", "B[b]", false, false),
    ] {
        let mut p = json!({"from": from, "to": to});
        if many {
            p["to_cardinality"] = json!("many");
        }
        if both {
            p["cross_filter"] = json!("both");
        }
        run(&mut s, "relationship.add", p);
    }
    for (name, of) in [("V", "SUM(M[v])"), ("W", "SUM(T[w])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "H", "name": name, "expression": of}),
        );
    }
    for of in ["[V]", "[W]", "COUNTROWS(M) + COUNTROWS(T)"] {
        for t in [
            "FILTER(H, H[q] > 2)",
            "TOPN(3, H, H[q], DESC, H[g], ASC, H[a], ASC)",
        ] {
            let q = format!("ADDCOLUMNS(VALUES(H[c]), \"a\", CALCULATE({of}, {t}))");
            alike(&mut s, &q);
            single_hits();
            by_blocks(&mut s, &format!("EVALUATE {q}")).0.unwrap();
            assert_eq!(single_hits(), Default::default(), "{q}");
        }
    }
}

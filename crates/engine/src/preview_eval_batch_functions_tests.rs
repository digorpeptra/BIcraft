//! The functions of whole tables and those written with other operators, in the plan by blocks, against the general evaluator: random
//! queries over the random models of the other comparisons, in the rows of tables, in cells, as filters, and in tables and
//! columns that a query defines.
//!
//! `BICRAFT_FUZZ_CASES`, `BICRAFT_FUZZ_SEED`, `BICRAFT_FUZZ_FAILURES` and `BICRAFT_FUZZ_LEFT` as for
//! `preview_eval_batch_tests.rs`.

use super::super::same_tests::{Draw, plain, wider};
use super::tests::compared;

/// A number, that of the row or of the cell or neither.
fn number(r: &mut Draw, row: bool) -> String {
    match r.below(if row { 7 } else { 5 }) {
        0 => "[Units]".into(),
        1 => "MAX(Sales[Qty])".into(),
        2 => "COUNTROWS(Prod)".into(),
        3 => (*r.pick(&["0", "1", "2", "3", "BLANK()", "2.5"])).into(),
        4 => "SELECTEDVALUE(Prod[Id], 2)".into(),
        5 => "Prod[Id]".into(),
        _ => "Prod[Price]".into(),
    }
}

fn text(r: &mut Draw, row: bool) -> String {
    match r.below(if row { 5 } else { 4 }) {
        0 => "SELECTEDVALUE(Prod[Name])".into(),
        1 => "MAX(Sales[Tag])".into(),
        2 | 3 => (*r.pick(&["\"ab\"", "\"AB\"", "\"x\"", "BLANK()", "\"é\""])).into(),
        _ => "Prod[Name]".into(),
    }
}

/// Rows the functions read, with a text and a number of the model in each.
fn rows(r: &mut Draw) -> &'static str {
    r.pick::<&str>(&[
        "Sales",
        "FILTER(Sales, Sales[Qty] > 1)",
        "SUMMARIZE(Sales, Sales[Tag], Sales[Qty])",
        "CALCULATETABLE(Sales, ALL(Prod))",
        "SELECTCOLUMNS(Sales, Sales[Tag], Sales[Qty])",
    ])
}

/// A value of whole tables, of the model's rows around it (`row`: those of `Prod`) or of its cell.
fn scalar(r: &mut Draw, row: bool) -> String {
    let (n, t) = (number(r, row), text(r, row));
    match r.below(17) {
        0 => format!("CONTAINS({}, Sales[Qty], {n}) * 1", rows(r)),
        1 => format!("CONTAINS({}, Sales[Tag], {t}, Sales[Qty], {n}) * 1", rows(r)),
        2 => format!("CONTAINSROW(VALUES(Sales[Tag]), {t}) * 1"),
        3 => format!("LOOKUPVALUE(Prod[Name], Prod[Id], {n})"),
        4 => format!("LOOKUPVALUE(Prod[Price], Prod[Name], {t}, Prod[Id], {n}, -1)"),
        5 => format!("LOOKUPVALUE(Sales[Qty], Sales[Tag], {t}, \"several\") & \"\""),
        6 => {
            let asc = *r.pick(&["", ", ASC", ", DESC"]);
            format!("RANK.EQ({n}, Sales[Qty]{asc})")
        }
        7 => {
            let f = *r.pick(&["AVERAGEA", "MAXA", "MINA"]);
            let c = *r.pick(&["Sales[Qty]", "Sales[Paid]", "Sales[Tag]", "Sales[Amount]"]);
            format!("{f}({c})")
        }
        8 => {
            let f = *r.pick(&["PERCENTILE.INC", "PERCENTILE.EXC"]);
            format!("IFERROR({f}(Sales[Weight], DIVIDE({n}, 5)), -1)")
        }
        9 => {
            let c = *r.pick(&["Prod[Name]", "Cal[Year]", "Sales[Tag]", "Cat[Name]"]);
            let f = *r.pick(&["HASONEFILTER", "ISCROSSFILTERED", "ISFILTERED"]);
            format!("{f}({c}) * 1")
        }
        10 => format!("(({t}, {n}) IN SUMMARIZE(Sales, Sales[Tag], Sales[Qty])) * 1"),
        11 => format!("({n} IN {{[Units], 2, {}}}) * 1", number(r, row)),
        12 => "NETWORKDAYS(MIN(Sales[Date]), MAX(Sales[Date]), 1, VALUES(Sales[Ship]))".into(),
        13 => "IFERROR(XNPV(SUMMARIZE(FILTER(Sales, NOT(ISBLANK(Sales[Date]))), Sales[Date]), CALCULATE(SUM(Sales[Qty])) - 1, Sales[Date], 0.05), -7)"
            .into(),
        14 => format!("COUNTROWS(FILTERS({}))", r.pick(&["Prod[Name]", "Cal[Year]", "Sales[Tag]"])),
        15 => format!("TOCSV(TOPN(3, VALUES(Prod[Id]), Prod[Id]), {})", r.pick(&["2", "10"])),
        _ => format!("COUNTROWS({})", table(r, row)),
    }
}

/// A table that no other family makes.
fn table(r: &mut Draw, row: bool) -> String {
    let n = number(r, row);
    match r.below(13) {
        0 => format!("GENERATESERIES(1, 1 + ABS({n}), {})", r.pick(&["1", "0.5", "2"])),
        1 => "GENERATEALL(VALUES(Prod[Id]), CALCULATETABLE(SELECTCOLUMNS(Sales, \"q\", Sales[Qty] + 1)))".into(),
        2 => format!("NATURALINNERJOIN({}, Prod)", r.pick(&["Sales", "Stock", "FILTER(Sales, Sales[Qty] > 1)"])),
        3 => "NATURALLEFTOUTERJOIN(SUMMARIZE(Sales, Sales[Tag]), SELECTCOLUMNS(Sales, Sales[Tag], \"w\", Sales[Weight]))".into(),
        4 => format!("SAMPLE({}, VALUES(Prod[Id]), Prod[Id])", 1 + r.below(4)),
        5 => {
            let (n, skip) = (1 + r.below(4), r.below(3));
            let order = *r.pick(&["ASC", "DESC"]);
            format!("TOPNSKIP({n}, {skip}, VALUES(Prod[Id]), Prod[Id], {order})")
        }
        6 => "SUBSTITUTEWITHINDEX(SUMMARIZE(Sales, Sales[Tag], Sales[Qty]), \"i\", VALUES(Sales[Tag]), Sales[Tag], ASC)".into(),
        7 => {
            let f = *r.pick(&["UNION", "EXCEPT", "INTERSECT"]);
            format!("{f}(VALUES(Sales[Tag]), SELECTCOLUMNS({{\"ab\", \"X\", \"zz\"}}, \"v\", [Value]))")
        }
        8 => {
            let f = *r.pick(&["UNION", "EXCEPT", "INTERSECT"]);
            format!("{f}({{1, 2, {n}}}, SELECTCOLUMNS(VALUES(Sales[Qty]), \"q\", Sales[Qty] + 0))")
        }
        9 => "ALLEXCEPT(Sales, Sales[Tag])".into(),
        10 => format!("{{({n}, \"a\"), ({}, \"A\"), (2, \"b\")}}", number(r, row)),
        11 => "CALENDAR(MIN(Sales[Date]), MIN(Sales[Date]) + 3)".into(),
        _ => "ADDMISSINGITEMS(Prod[Name], SUMMARIZECOLUMNS(Prod[Name], \"u\", [Units]), Prod[Name])".into(),
    }
}

/// Values in the rows of a table, in cells, under filters.
fn values(r: &mut Draw) -> String {
    match r.below(4) {
        0 => format!("EVALUATE ADDCOLUMNS(Prod, \"a\", {})", scalar(r, true)),
        1 => {
            let g = r.group();
            format!(
                "EVALUATE ADDCOLUMNS(VALUES({g}), \"a\", CALCULATE({}))",
                scalar(r, false)
            )
        }
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS({}, \"u\", [Lines], \"a\", {})",
            r.pick(&["Prod[Name]", "Cal[Year]", "Sales[Tag]", "Cat[Name]"]),
            scalar(r, false)
        ),
        _ => format!(
            "EVALUATE ROW(\"a\", {}, \"b\", CALCULATE({}, Prod[Id] > 1))",
            scalar(r, false),
            scalar(r, false)
        ),
    }
}

/// Tables: the answer, or what filters.
fn tables(r: &mut Draw) -> String {
    let t = table(r, false);
    match r.below(3) {
        0 => format!("EVALUATE CALCULATETABLE({t}, Prod[Id] > 1)"),
        1 => format!(
            "EVALUATE SELECTCOLUMNS(GENERATE(VALUES(Prod[Name]), ROW(\"n\", CALCULATE(COUNTROWS({t})))), \"n\", [n])"
        ),
        _ => format!("EVALUATE {t}"),
    }
}

/// Tables and columns a query defines, read as the model's are.
pub(super) fn defined(r: &mut Draw) -> String {
    let by = r.pick::<&str>(&["Prod[Name]", "Sales[Tag]", "Cal[Year]"]);
    let column = by.split('[').nth(1).unwrap_or_default().trim_end_matches(']');
    let table = format!("TABLE Own = SUMMARIZECOLUMNS({by}, \"Units\", [Units], \"n\", COUNTROWS(Sales))");
    match r.below(5) {
        0 => format!(
            "DEFINE {table} EVALUATE ADDCOLUMNS(VALUES(Own[{column}]), \"a\", CALCULATE(SUM(Own[Units]) + MAX(Own[n])))"
        ),
        1 => format!(
            "DEFINE VAR low = {} {table} COLUMN Own[more] = Own[Units] + low EVALUATE FILTER(Own, Own[more] > low)",
            r.below(4)
        ),
        // (in the rows of the table, its column goes before the measure of its name)
        2 => format!(
            "DEFINE {table} EVALUATE {}",
            r.pick(&[
                "ADDCOLUMNS(Own, \"a\", [Units] * 2)",
                "ROW(\"a\", SUMX(Own, [Units]), \"b\", COUNTROWS(FILTER(Own, [Units] > 2)))",
                "ADDCOLUMNS(VALUES(Own[Units]), \"a\", [Units])",
            ])
        ),
        3 => format!(
            "DEFINE COLUMN Prod[twice] = Prod[Price] * 2 + COUNTROWS(RELATEDTABLE(Sales)) \
                      EVALUATE SUMMARIZECOLUMNS(Cat[Name], \"t\", SUM(Prod[twice]), \"m\", CALCULATE([Units], Prod[twice] > {}))",
            r.below(9)
        ),
        _ => format!(
            "DEFINE COLUMN Sales[big] = Sales[Qty] > {} EVALUATE SUMMARIZECOLUMNS(Sales[big], \"u\", [Units], \"y\", CALCULATE([Units], ALL(Sales[big])))",
            r.below(4)
        ),
    }
}

/// What a day of a period is worth, and rows picked by their order.
fn balances(r: &mut Draw) -> String {
    let when = *r.pick(&["OPENINGBALANCE", "CLOSINGBALANCE"]);
    let span = *r.pick(&["MONTH", "QUARTER", "YEAR"]);
    let of = *r.pick(&["[Held]", "[Units]", "COUNTROWS(Stock)"]);
    let filter = *r.pick(&["", "", ", Prod[Id] > 1"]);
    let x = format!("{when}{span}({of}, Cal[Date]{filter})");
    match r.below(3) {
        0 => format!("EVALUATE ROW(\"a\", {x})"),
        1 => format!("EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], \"u\", [Units], \"a\", {x})"),
        _ => format!("EVALUATE ADDCOLUMNS(VALUES(Prod[Name]), \"a\", {x})"),
    }
}

/// Places among rows by every clause, and filters over the columns of several tables.
pub(super) fn placed(r: &mut Draw) -> String {
    let relation = *r.pick(&[
        "ALL(Prod[Id], Prod[Name], Prod[Price]), ",
        "SUMMARIZE(ALL(Sales), Sales[Tag], Sales[Qty], Prod[Name]), ",
        "ALL(Prod), ",
        "",
    ]);
    let summed = relation.starts_with("SUM");
    let keys: &[&str] = match summed {
        true => &["Sales[Tag]", "Sales[Qty]", "Prod[Name]", "Sales[Qty] * -1"],
        false => &["Prod[Id]", "Prod[Name]", "Prod[Price]", "Prod[Id]"],
    };
    let mut order = String::new();
    for i in 0..1 + r.below(2) {
        let comma = if i > 0 { ", " } else { "" };
        let how = *r.pick(&["", ", ASC", ", DESC", ", DESC BLANKS LAST", ", ASC BLANKS FIRST"]);
        let how = how.replace(" BLANKS", ", ").replace(",  ", ", ");
        order.push_str(&format!("{comma}{}{how}", r.pick(keys)));
    }
    let part = match r.below(3) {
        0 => format!(", PARTITIONBY({})", r.pick(&keys[..2])),
        _ => String::new(),
    };
    let same = match r.below(5) {
        0 if !relation.is_empty() && !summed => ", MATCHBY(Prod[Id])",
        _ => "",
    };
    let f = *r.pick(&["ROWNUMBER(", "ROWNUMBER(", "RANK(DENSE, ", "RANK(SKIP, "]);
    let x = format!("{f}{relation}ORDERBY({order}){part}{same})");
    let around = if summed {
        "SUMMARIZE(Sales, Sales[Tag], Sales[Qty], Prod[Name])"
    } else {
        "Prod"
    };
    match r.below(4) {
        0 => format!(
            "EVALUATE SUMMARIZECOLUMNS({}, \"u\", [Lines], \"a\", {x})",
            r.pick(keys).replace(" * -1", "")
        ),
        1 => format!("EVALUATE ROW(\"a\", {x})"),
        2 => {
            let t = *r.pick(&[
                "NATURALINNERJOIN(Sales, Prod)",
                "TOPN(3, SUMMARIZE(Sales, Prod[Name], Cal[Year]), Prod[Name], ASC, Cal[Year], ASC)",
                "SELECTCOLUMNS(FILTER(CROSSJOIN(ALL(Prod[Id]), ALL(Sales[Tag])), Prod[Id] > 2), Prod[Id], Sales[Tag])",
            ]);
            let keep = r.chance(40);
            let t = if keep {
                format!("KEEPFILTERS({t})")
            } else {
                t.to_string()
            };
            format!(
                "EVALUATE ADDCOLUMNS(VALUES({}), \"a\", CALCULATE([Units], {t}))",
                r.group()
            )
        }
        _ => format!("EVALUATE ADDCOLUMNS({around}, \"a\", {x})"),
    }
}

#[test]
fn functions_of_whole_tables_answer_as_the_general_evaluator() {
    compared(
        plain,
        &[("values", values), ("tables", tables), ("balances", balances)],
    );
}

#[test]
fn places_by_every_clause_answer_as_the_general_evaluator() {
    compared(plain, &[("placed", placed)]);
}

#[test]
fn tables_a_query_defines_answer_as_the_general_evaluator() {
    compared(wider, &[("defined", defined)]);
}

/// Calculated tables and columns, and the rows of a column the Data view asks for, are those of the evaluator, errors with
/// their row.
#[test]
fn calculated_tables_and_columns_are_the_evaluators() {
    use super::super::structural::StructEval;
    use bicraft_vertipaq::CellValue;
    let model = bicraft_tmsl::read(
        r#"{"name": "m", "model": {"culture": "en-US", "tables": [
            {"name": "Prod", "columns": [{"name": "Id", "dataType": "int64", "sourceColumn": "Id"},
                {"name": "Name", "dataType": "string", "sourceColumn": "Name"}]},
            {"name": "Sales", "columns": [{"name": "Prod", "dataType": "int64", "sourceColumn": "Prod"},
                {"name": "Qty", "dataType": "int64", "sourceColumn": "Qty"}],
             "measures": [{"name": "Units", "expression": "SUM(Sales[Qty])"}]}],
            "relationships": [{"name": "r", "fromTable": "Sales", "fromColumn": "Prod", "toTable": "Prod", "toColumn": "Id"}]}}"#,
    )
    .unwrap();
    let int = |of: fn(i64) -> i64, n: i64| (0..n).map(|i| CellValue::Int(of(i))).collect::<Vec<_>>();
    let names = ["a-1", "B-2", "b", "A-1", "c-9"].map(|t| CellValue::Text(t.into()));
    let evaluator = || {
        let mut e = StructEval::new(None, model.clone(), 1_000_000);
        let prod = [
            ("Id".to_string(), int(|i| i, 5)),
            ("Name".to_string(), names.to_vec()),
        ];
        e.provide("Prod", 5, &prod, false).unwrap();
        let sales = [
            ("Prod".to_string(), int(|i| i % 4, 40)),
            ("Qty".to_string(), int(|i| i * 7 % 11, 40)),
        ];
        e.provide("Sales", 40, &sales, false).unwrap();
        e
    };
    let mut taken = 0u64;
    for (table, column) in [
        ("Prod", "Prod[Id] * 2 + [Units]"),
        ("Prod", "COUNTROWS(RELATEDTABLE(Sales))"),
        ("Prod", "VALUE(MID(Prod[Name], SEARCH(\"-\", Prod[Name]) + 1, 9))"),
        ("Prod", "RANKX(ALL(Prod), [Units])"),
        ("Sales", "RELATED(Prod[Name]) & Sales[Qty]"),
        ("Sales", "LOOKUPVALUE(Prod[Name], Prod[Id], Sales[Qty])"),
    ] {
        let was = evaluator().column(table, column).map(|c| c.to_vec());
        let before = super::answers();
        let (now, _) = super::by_plan(|| evaluator().column(table, column).map(|c| c.to_vec()));
        taken += super::answers() - before;
        // (texts a stored column holds as one are in one spelling there; the evaluator leaves some to the store)
        let one = |c: Result<Vec<CellValue>, String>| {
            c.map(|mut c| {
                super::super::spell_once(
                    c.iter_mut().filter_map(|v| match v {
                        CellValue::Text(t) => Some(t),
                        _ => None,
                    }),
                    &bicraft_vertipaq::system::TextStorage::default(),
                );
                c
            })
        };
        assert_eq!(one(now), one(was), "{table}: {column}");
    }
    for table in [
        "SUMMARIZECOLUMNS(Prod[Name], \"u\", [Units])",
        "ADDCOLUMNS(CALENDAR(DATE(2024, 1, 1), DATE(2024, 1, 9)), \"m\", MONTH([Date]))",
        "{(\"Units\", NAMEOF(Sales[Units]), 0), (\"Names\", NAMEOF(Prod[Name]), 1)}",
        "FILTER(Prod, 1 / 0 > ERROR(\"none\"))",
    ] {
        let rows = |t: Result<super::super::structural::EvalTable, String>| {
            t.map(|t| format!("{:?} {:?}", t.columns, t.sources))
        };
        let was = rows(evaluator().table(table));
        let before = super::answers();
        let (now, _) = super::by_plan(|| rows(evaluator().table(table)));
        taken += super::answers() - before;
        assert_eq!(now, was, "{table}");
    }
    assert_eq!(taken, 10, "each is the plan's");
}

/// The questions the times are taken of: the functions the plan answers since they were added.
const TIMED: &[(&str, &str)] = &[
    (
        "contains",
        "EVALUATE ADDCOLUMNS(VALUES(Prod[Id]), \"a\", CONTAINS(Sales, Sales[Prod], Prod[Id], Sales[Qty], 2))",
    ),
    (
        "contains in cells",
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"a\", CONTAINS(Sales, Sales[Qty], 3) * 1)",
    ),
    (
        "lookup",
        "EVALUATE ROW(\"a\", SUMX(Sales, LOOKUPVALUE(Prod[Price], Prod[Id], Sales[Prod])))",
    ),
    (
        "lookup of the cell",
        "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"a\", LOOKUPVALUE(Prod[Name], Prod[Id], MAX(Sales[Prod])))",
    ),
    (
        "in of two",
        "EVALUATE ROW(\"a\", COUNTROWS(FILTER(Sales, (Sales[Qty], Sales[Tag]) IN {(1, \"ab\"), (2, \"x\")})))",
    ),
    (
        "rank.eq",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"a\", RANK.EQ(MAX(Sales[Qty]), Sales[Qty]))",
    ),
    (
        "averagea",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"a\", AVERAGEA(Sales[Qty]), \"b\", MAXA(Sales[Paid]))",
    ),
    (
        "percentile computed",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"a\", PERCENTILE.INC(Sales[Weight], DIVIDE(1, 3)))",
    ),
    (
        "xnpv",
        "EVALUATE ROW(\"a\", XNPV(FILTER(SUMMARIZE(Sales, Sales[Date]), NOT(ISBLANK(Sales[Date]))), CALCULATE(SUM(Sales[Qty])), DATE(2020, 1, 1) + 0 * Sales[Date], 0.05))",
    ),
    (
        "natural join",
        "EVALUATE ROW(\"a\", COUNTROWS(NATURALINNERJOIN(Sales, Prod)))",
    ),
    (
        "page of a grouping",
        "EVALUATE TOPNSKIP(10, 20, SUMMARIZECOLUMNS(Cal[Date], \"u\", [Units]), Cal[Date], ASC)",
    ),
    (
        "page of rows",
        "EVALUATE TOPNSKIP(10, 20, SELECTCOLUMNS(Sales, Sales[Tag], Sales[Qty], Sales[Date]), Sales[Date], ASC)",
    ),
    (
        "generateall",
        "EVALUATE ROW(\"a\", COUNTROWS(GENERATEALL(VALUES(Cal[Date]), CALCULATETABLE(VALUES(Sales[Tag])))))",
    ),
    (
        "union of others",
        "EVALUATE ROW(\"a\", COUNTROWS(UNION(SELECTCOLUMNS(Sales, \"q\", Sales[Qty]), SELECTCOLUMNS(Stock, \"q\", Stock[Level]))))",
    ),
    (
        "closing balance",
        "EVALUATE SUMMARIZECOLUMNS(Cal[Year], Cal[Month], \"a\", CLOSINGBALANCEMONTH([Units], Cal[Date]))",
    ),
    ("rand", "EVALUATE ROW(\"a\", SUMX(Sales, RAND() * 0))"),
    (
        "filters",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"a\", COUNTROWS(FILTERS(Prod[Id])) + 0 * [Units])",
    ),
    (
        "crossfiltered",
        "EVALUATE SUMMARIZECOLUMNS(Prod[Id], \"a\", ISCROSSFILTERED(Sales[Qty]) * [Units])",
    ),
    (
        "table defined",
        "DEFINE TABLE Own = SUMMARIZECOLUMNS(Cal[Date], Sales[Tag], \"u\", [Units]) EVALUATE SUMMARIZECOLUMNS(Own[Tag], \"s\", SUM(Own[u]))",
    ),
    (
        "column defined",
        "DEFINE COLUMN Sales[big] = Sales[Qty] * 2 + 1 EVALUATE SUMMARIZECOLUMNS(Sales[big], \"u\", [Units])",
    ),
    (
        "row number",
        "EVALUATE ADDCOLUMNS(VALUES(Cal[Date]), \"r\", ROWNUMBER(ALL(Cal[Date]), ORDERBY(Cal[Date])))",
    ),
];

/// Times of [`TIMED`], each way by turns: `BICRAFT_MICRO_ROWS` rows of sales, over the models of `BICRAFT_FUZZ_SEED`.
#[test]
#[ignore = "a micro-bench: run by name, in release"]
fn functions_micro() {
    use super::super::same_tests::{session, var, with_products};
    let rows = var("BICRAFT_MICRO_ROWS", 100_000);
    let d = with_products(var("BICRAFT_FUZZ_SEED", 925), rows);
    let mut s = session(&d);
    drop(d);
    let only = std::env::var("BICRAFT_FUZZ_SHOWN").unwrap_or_default();
    println!("{rows} rows, milliseconds: the engine as it is | the plan");
    for (name, q) in TIMED.iter().filter(|(n, _)| n.contains(only.as_str())) {
        let mut times: [Vec<f64>; 2] = Default::default();
        let (mut left, mut stopped) = (None, [false; 2]);
        // (the first round reads the columns; a long question is asked twice, and stopped at ten seconds)
        for round in 0..6 {
            for (way, times) in times.iter_mut().enumerate() {
                s.execute("dax.clear_cache", &serde_json::json!({})).unwrap();
                let from = std::time::Instant::now();
                let asked = serde_json::json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 10_000});
                let mut ask = || s.execute("dax.evaluate", &asked).is_err();
                let failed = if way == 1 {
                    let (failed, why) = super::by_plan(ask);
                    left = why;
                    failed
                } else {
                    ask()
                };
                if let Some(s) = stopped.get_mut(way) {
                    *s |= failed;
                }
                if round > 0 {
                    times.push(from.elapsed().as_secs_f64() * 1e3);
                }
            }
            if times.iter().flatten().any(|t| *t > 1_000.0) {
                break;
            }
        }
        let median = |t: &mut Vec<f64>| {
            t.sort_by(f64::total_cmp);
            t[t.len() / 2]
        };
        let [is, plan] = &mut times;
        let (is, plan) = (median(is), median(plan));
        let left = left.map_or(String::new(), |w| format!(" LEFT: {w}"));
        let left = format!("{left}{}", if stopped == [false; 2] { "" } else { " stopped" });
        let left = format!("{left}{}", if stopped[1] { " (the plan)" } else { "" });
        println!("{name} | {is:.1} | {plan:.1} | {:.2}{left}", plan / is);
    }
}

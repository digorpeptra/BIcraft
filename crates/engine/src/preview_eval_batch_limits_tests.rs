//! The plan by blocks with the sizes that ship (G1060): what it does past them, on tables large enough, how soon a question
//! stops there, and how much it holds beside what it says.
//!
//! `at_full_size` is the tool that measured both: `BICRAFT_LARGE_ROWS` rows (10,000,000), each question asked whole, then
//! stopped at `BICRAFT_LARGE_STOPS` moments (8) of its time; `BICRAFT_LARGE_ONLY` keeps the questions whose name has it.

use std::sync::Arc;
use std::time::Instant;

use bicraft_env::seams;
use bicraft_vertipaq::CellValue;
use serde_json::json;

use super::super::same_tests::{reference, var};
use super::super::storage_fuzz::Rng;
use super::super::storage_tests::evaluate;
use super::set_by_blocks;
use super::tests::{as_the_reference, by_blocks};
use crate::Session;
use crate::preview::store::{Codes, ColData, Derived};

pub(super) fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
}

/// A column of the values `values` after a blank, `codes` telling which each row holds, stored as a load leaves it.
pub(super) fn column(values: impl Iterator<Item = CellValue>, codes: Vec<u32>) -> ColData {
    let values: Vec<CellValue> = std::iter::once(CellValue::Null).chain(values).collect();
    let plain = ColData {
        codes: Codes::Plain(codes),
        values: values.into(),
        derived: Derived::default(),
    };
    ColData {
        codes: Codes::pack_with(&plain, 1 << 20, 3_000),
        ..plain
    }
}

/// `rows` codes of `n` values, none blank, in no order.
pub(super) fn drawn(r: &mut Rng, rows: usize, n: usize) -> Vec<u32> {
    (0..rows).map(|_| 1 + r.below(n as u64) as u32).collect()
}

/// `rows` sales of `rows / 10` customers, 5,000 products and 1,500 days: amounts and weights nearly all different, notes that
/// a fifth of the rows have of their own.
fn sales(rows: usize) -> Session {
    sales_of(rows, (rows / 10).max(10), 5_000)
}

/// [`sales`] of so many customers and products.
fn sales_of(rows: usize, customers: usize, products: usize) -> Session {
    let mut r = Rng(0x1060);
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Large", "culture": "en-US"}));
    let tables: [(&str, &[(&str, &str)]); 3] = [
        ("Cust", &[("Key", "int64"), ("City", "string")]),
        ("Prod", &[("Key", "int64"), ("Kind", "string")]),
        (
            "Sales",
            &[
                ("Cust", "int64"),
                ("Prod", "int64"),
                ("Day", "int64"),
                ("Qty", "int64"),
                ("Amount", "decimal"),
                ("Weight", "double"),
                ("Note", "string"),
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
    for (from, to) in [("Sales[Cust]", "Cust[Key]"), ("Sales[Prod]", "Prod[Key]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Net", "expression": "SUM(Sales[Amount])"}),
    );
    let whole = |n: usize| (0..n as i64).map(CellValue::Int);
    let text = |p: &'static str, n: usize| (0..n).map(move |k| CellValue::Text(format!("{p}{k}")));
    let turn = |rows: usize, n: usize| (0..rows).map(|k| 1 + (k % n) as u32).collect::<Vec<u32>>();
    let dims = [("Cust", customers, "city ", 700), ("Prod", products, "kind ", 40)];
    for (name, n, prefix, kinds) in dims {
        let second = if name == "Cust" { "City" } else { "Kind" };
        let cols = vec![
            ("Key".to_string(), column(whole(n), turn(n, n))),
            (second.to_string(), column(text(prefix, kinds), turn(n, kinds))),
        ];
        crate::preview::inject_table(&s, name, n, cols);
    }
    let (many, notes) = (rows / 2 + 1, rows / 5 + 1);
    let amounts = (0..many as i64).map(|k| CellValue::Decimal(k * 37 - 5_000));
    let weights = (0..many).map(|k| CellValue::Real(k as f64 / 7.0));
    let cols = vec![
        (
            "Cust".into(),
            column(whole(customers), drawn(&mut r, rows, customers)),
        ),
        (
            "Prod".into(),
            column(whole(products), drawn(&mut r, rows, products)),
        ),
        ("Day".into(), column(whole(1_500), drawn(&mut r, rows, 1_500))),
        ("Qty".into(), column(whole(20), drawn(&mut r, rows, 20))),
        ("Amount".into(), column(amounts, drawn(&mut r, rows, many))),
        ("Weight".into(), column(weights, drawn(&mut r, rows, many))),
        (
            "Note".into(),
            column(text("a note of its own ", notes), drawn(&mut r, rows, notes)),
        ),
    ];
    crate::preview::inject_table(&s, "Sales", rows, cols);
    s
}

/// Questions that go through every operator over the rows of the large table, each by a loop of its own.
const LARGE: &[(&str, &str)] = &[
    (
        "in one column",
        "ROW(\"a\", COUNTROWS(FILTER(Sales, Sales[Weight] * 2 IN SELECTCOLUMNS(Sales, \"w\", Sales[Weight] + 1))))",
    ),
    (
        "in two columns",
        "ROW(\"a\", COUNTROWS(FILTER(Sales, (Sales[Cust], Sales[Day] + 1) IN SELECTCOLUMNS(Sales, \"c\", Sales[Cust], \"d\", Sales[Day]))))",
    ),
    (
        "in with a number that is none",
        "ROW(\"a\", COUNTROWS(FILTER(Sales, (Sales[Qty] / 0 - Sales[Qty] / 0) IN {1, 2})))",
    ),
    (
        "rank of rows",
        "ROW(\"a\", SUMX(ADDCOLUMNS(Sales, \"r\", RANK(DENSE, ALLSELECTED(Sales[Cust], Sales[Day]), ORDERBY(Sales[Day], ASC, Sales[Cust], DESC))), [r]))",
    ),
    (
        "rows numbered",
        "ROW(\"a\", SUMX(ADDCOLUMNS(SUMMARIZE(Sales, Sales[Cust], Sales[Day]), \"r\", ROWNUMBER(SUMMARIZE(ALL(Sales), Sales[Cust], Sales[Day]), ORDERBY(Sales[Day], ASC, Sales[Cust], DESC), PARTITIONBY(Sales[Cust]))), [r]))",
    ),
    (
        "rankx of members",
        "ROW(\"a\", SUMX(ADDCOLUMNS(VALUES(Sales[Cust]), \"r\", RANKX(ALL(Sales[Cust]), [Net])), [r]))",
    ),
    (
        "rankx of expressions",
        "ROW(\"a\", SUMX(VALUES(Sales[Amount]), RANKX(ALL(Sales[Amount]), Sales[Amount] * 1.5)))",
    ),
    (
        "first rows by texts",
        "TOPN(5, SELECTCOLUMNS(Sales, \"n\", Sales[Note] & \"x\", \"w\", Sales[Weight]), [n], DESC, [w], ASC)",
    ),
    (
        "first rows by amounts",
        "TOPN(5, SELECTCOLUMNS(Sales, \"n\", Sales[Amount] * 2, \"w\", Sales[Weight]), [n], DESC, [w], ASC)",
    ),
    (
        "distinct texts made",
        "ROW(\"a\", COUNTROWS(DISTINCT(SELECTCOLUMNS(Sales, \"n\", Sales[Note] & Sales[Qty]))))",
    ),
    (
        "texts joined",
        "ROW(\"a\", LEN(CONCATENATEX(TOPN(1000000, VALUES(Sales[Weight])), Sales[Weight], \",\", Sales[Weight], DESC)))",
    ),
    (
        "a pair of columns grouped",
        "ROW(\"a\", COUNTROWS(GROUPBY(SELECTCOLUMNS(Sales, \"c\", Sales[Cust] + 1, \"d\", Sales[Day]), [c], [d], \"s\", SUMX(CURRENTGROUP(), 1))))",
    ),
    (
        "rows joined",
        "ROW(\"a\", COUNTROWS(NATURALINNERJOIN(SELECTCOLUMNS(Sales, \"k\", Sales[Cust] + 0, \"q\", Sales[Qty]), SELECTCOLUMNS(Cust, \"k\", Cust[Key] + 0, \"c\", Cust[City]))))",
    ),
    (
        "rows left out",
        "ROW(\"a\", COUNTROWS(EXCEPT(SELECTCOLUMNS(Sales, \"w\", Sales[Weight] * 2), SELECTCOLUMNS(Sales, \"w\", Sales[Weight] + 1))))",
    ),
    (
        "percentile of each member",
        "ROW(\"a\", SUMX(VALUES(Cust[City]), CALCULATE(PERCENTILEX.INC(Sales, Sales[Weight] * Sales[Qty], 0.3))))",
    ),
    (
        "median of an expression",
        "ROW(\"a\", MEDIANX(Sales, Sales[Weight] * Sales[Qty]))",
    ),
    (
        "a measure of each customer",
        "ROW(\"a\", SUMX(VALUES(Cust[Key]), IF([Net] > 100, [Net] * 2, CALCULATE(DISTINCTCOUNT(Sales[Day])))))",
    ),
    (
        "rows before each",
        "ROW(\"a\", SUMX(VALUES(Sales[Cust]), VAR c = Sales[Cust] RETURN CALCULATE([Net], FILTER(ALL(Sales[Cust]), Sales[Cust] <= c && Sales[Cust] > c - 5))))",
    ),
    (
        "last value of each customer",
        "ROW(\"a\", SUMX(VALUES(Sales[Cust]), VAR d = CALCULATE(MAX(Sales[Day])) RETURN CALCULATE([Net], Sales[Day] = d)))",
    ),
    (
        "first of ties",
        "ROW(\"a\", COUNTROWS(GENERATE(VALUES(Cust[City]), TOPN(2, SUMMARIZE(RELATEDTABLE(Sales), Sales[Note]), CALCULATE([Net])))))",
    ),
    (
        "a line fitted",
        "ROW(\"a\", SUMX(LINESTX(Sales, Sales[Weight], Sales[Qty]), [Slope1]))",
    ),
    (
        "cash flows",
        "ROW(\"a\", XNPV(SELECTCOLUMNS(Sales, \"v\", Sales[Weight], \"d\", DATE(2020, 1, 1) + Sales[Day]), [v], [d], 0.1))",
    ),
];

/// A figure of this process, in MiB (`VmRSS`, `VmHWM`); 0 where it is not told.
fn told_by_the_system(what: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix(what));
    let kib = line.and_then(|l| {
        l.trim_start_matches(':')
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    });
    kib.unwrap_or(0) >> 10
}

/// How soon each question of [`LARGE`] stops and what it holds, beside what it says it holds.
#[test]
#[ignore = "a tool: run by name, in release, with BICRAFT_REAL_LIMITS=1 at the build"]
fn at_full_size() {
    let rows = var("BICRAFT_LARGE_ROWS", 10_000_000) as usize;
    let stops = var("BICRAFT_LARGE_STOPS", 8);
    let only = std::env::var("BICRAFT_LARGE_ONLY").unwrap_or_default();
    let mut s = sales(rows);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    // (counted from a limit on, which nothing here reaches)
    pool.set_limit(Some(64 << 30));
    s.preview.lock().memory.pool = Some(pool);
    let mut ask = |q: &str, ms: u64| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        pool.reset_peak();
        let (before, counted) = (told_by_the_system("VmRSS"), pool.stats().used);
        let p = json!({"query": format!("EVALUATE {q}"), "max_rows": 1000, "timeout_ms": ms});
        set_by_blocks(true);
        let from = Instant::now();
        let a = s.execute("dax.evaluate", &p);
        let took = from.elapsed().as_millis() as u64;
        set_by_blocks(false);
        let real = told_by_the_system("VmHWM").saturating_sub(before);
        (a, took, real, pool.stats().peak.saturating_sub(counted) >> 20)
    };
    println!("{rows} rows; each question: ms, MiB it took, MiB it counted, most ms past its time");
    for (name, q) in LARGE.iter().filter(|(n, _)| n.contains(&only)) {
        ask(q, 120_000).0.ok();
        let (a, took, real, counted) = ask(q, 120_000);
        let end = match &a {
            Ok(v) => v["results"][0]["rows"][0].to_string(),
            Err(e) => e.clone(),
        };
        let mut late = (0, 0);
        for k in 1..=stops {
            let at = (took * k / (stops + 1)).max(1);
            let (a, took, ..) = ask(q, at);
            if a.is_err() {
                late = late.max((took.saturating_sub(at), at));
            }
        }
        let end: String = end.chars().take(110).collect();
        println!(
            "{name:<30} {took:>7} {real:>6} {counted:>6} {:>6} (at {})  {end}",
            late.0, late.1
        );
    }
}

/// The answers of `q` by the plan, by the engine as it is and by the general evaluator, which are one.
/// What each of many members asks of the others: `{K}` is the column of the members.
const MEMBERS: &[(&str, &str)] = &[
    (
        "rank",
        "SUMX(ADDCOLUMNS(VALUES({K}), \"r\", RANKX(ALL({K}), [Net])), [r])",
    ),
    (
        "rank, dense",
        "SUMX(VALUES({K}), RANKX(ALL({K}), [Net] * 2, , ASC, DENSE))",
    ),
    ("rank of rows", "SUMX(ALL(Cust), RANKX(ALL(Cust), [Net]))"),
    (
        "rank of some",
        "SUMX(VALUES({K}), RANKX(FILTER(ALL({K}), [Net] > 100), [Net]))",
    ),
    (
        "five before, variable",
        "SUMX(VALUES({K}), VAR c = {K} RETURN CALCULATE([Net], FILTER(ALL({K}), {K} >= c - 5 && {K} < c)))",
    ),
    (
        "five before, MAX",
        "SUMX(VALUES({K}), CALCULATE(VAR c = MAX({K}) RETURN CALCULATE([Net], FILTER(ALL({K}), {K} >= c - 5 && {K} < c))))",
    ),
    (
        "five before, conditions",
        "SUMX(VALUES({K}), VAR c = {K} RETURN CALCULATE([Net], {K} >= c - 5, {K} < c))",
    ),
    (
        "five before, EARLIER",
        "SUMX(VALUES({K}), SUMX(FILTER(ALL({K}), {K} >= EARLIER({K}) - 5 && {K} < EARLIER({K})), [Net]))",
    ),
    (
        "five before, TOPN",
        "SUMX(VALUES({K}), VAR c = {K} RETURN CALCULATE([Net], TOPN(5, FILTER(ALL({K}), {K} < c), {K}, DESC)))",
    ),
    (
        "five before, WINDOW",
        "SUMX(VALUES({K}), CALCULATE([Net], WINDOW(-5, REL, -1, REL, ALL({K}), ORDERBY({K}))))",
    ),
    (
        "all before",
        "SUMX(VALUES({K}), VAR c = {K} RETURN CALCULATE([Net], FILTER(ALL({K}), {K} <= c)))",
    ),
    (
        "all before, WINDOW",
        "SUMX(VALUES({K}), CALCULATE([Net], WINDOW(1, ABS, 0, REL, ALL({K}), ORDERBY({K}))))",
    ),
    (
        "all before, average",
        "SUMX(VALUES({K}), VAR c = {K} RETURN AVERAGEX(FILTER(ALL({K}), {K} <= c), [Net]))",
    ),
    (
        "greatest of a tenth",
        "SUMX(VALUES({K}), VAR c = {K} RETURN MAXX(FILTER(ALL({K}), {K} <= c && {K} > c - {T}), [Net]))",
    ),
    (
        "last day of a tenth",
        "SUMX(VALUES({K}), VAR c = {K} RETURN CALCULATE(MAX(Sales[Day]), FILTER(ALL({K}), {K} <= c && {K} > c - {T})))",
    ),
    (
        "count of a tenth",
        "SUMX(VALUES({K}), VAR c = {K} RETURN COUNTROWS(FILTER(ALL({K}), {K} <= c && {K} > c - {T})))",
    ),
    (
        "sum of the larger",
        "SUMX(VALUES({K}), VAR m = [Net] RETURN CALCULATE([Net], FILTER(ALL({K}), [Net] >= m)))",
    ),
    (
        "sum of the larger, SUMX",
        "SUMX(VALUES({K}), VAR m = [Net] RETURN SUMX(FILTER(ALL({K}), [Net] >= m), [Net]))",
    ),
    (
        "sum of the near",
        "SUMX(VALUES({K}), VAR m = [Net] RETURN SUMX(FILTER(ALL({K}), [Net] >= m && [Net] < m + 1), [Net]))",
    ),
];

/// Joins of each of many products with the rows of the facts.
const PRODUCTS: &[(&str, &str)] = &[
    (
        "rows joined, a filter",
        "SUMX(VALUES(Prod[Key]), CALCULATE([Net], NATURALINNERJOIN(Sales, Prod)))",
    ),
    (
        "pairs kept, a filter",
        "SUMX(VALUES(Prod[Key]), CALCULATE([Net], FILTER(CROSSJOIN(VALUES(Prod[Key]), VALUES(Sales[Qty])), MOD(Prod[Key] + Sales[Qty], 2) = 0)))",
    ),
    (
        "pairs of rows, a filter",
        "SUMX(VALUES(Prod[Key]), CALCULATE([Net], FILTER(SUMMARIZE(Sales, Prod[Key], Sales[Day]), Sales[Day] > 700)))",
    ),
    (
        "rows kept by a measure",
        "SUMX(VALUES(Prod[Key]), CALCULATE([Net], FILTER(Sales, [Net] > 1)))",
    ),
    // (the same in the cells of each product, whose tables differ)
    (
        "by cell, rows joined",
        "SUMX(VALUES(Prod[Key]), CALCULATE(CALCULATE([Net], NATURALINNERJOIN(Sales, Prod))))",
    ),
    (
        "by cell, pairs kept",
        "SUMX(VALUES(Prod[Key]), CALCULATE(CALCULATE([Net], FILTER(CROSSJOIN(VALUES(Prod[Key]), VALUES(Sales[Qty])), MOD(Prod[Key] + Sales[Qty], 2) = 0))))",
    ),
    (
        "by cell, pairs of rows",
        "SUMX(VALUES(Prod[Key]), CALCULATE(CALCULATE([Net], FILTER(SUMMARIZE(Sales, Prod[Key], Sales[Day]), Sales[Day] > 700))))",
    ),
    (
        "by cell, all rows by a measure",
        "SUMX(VALUES(Prod[Key]), CALCULATE(CALCULATE([Net], FILTER(ALL(Sales), [Net] > 1))))",
    ),
    (
        "by cell, rows by a measure",
        "SUMX(VALUES(Prod[Key]), CALCULATE(CALCULATE([Net], FILTER(Sales, [Net] > 1))))",
    ),
    (
        "a line for each",
        "SUMX(VALUES(Prod[Key]), MAXX(LINESTX(ALL(Prod[Key]), [Net], Prod[Key]), [Slope1]))",
    ),
    (
        "a line of all but it",
        "SUMX(VALUES(Prod[Key]), VAR c = Prod[Key] RETURN MAXX(LINESTX(FILTER(ALL(Prod[Key]), Prod[Key] <> c), [Net], Prod[Key]), [Slope1]))",
    ),
];

/// How the time of each question of [`MEMBERS`] and [`PRODUCTS`] grows with the members, on 1 and all threads, with the MiB it
/// says it held. `BICRAFT_LARGE_MEMBERS` gives the numbers of members (`1000 10000`), ten rows each and `BICRAFT_LARGE_ROWS` at
/// least; `BICRAFT_LARGE_SECONDS` stops each answer, and a question once stopped is not asked of more members.
#[test]
#[ignore = "a tool: run by name, in release, with BICRAFT_REAL_LIMITS=1 at the build"]
fn by_members() {
    let least = var("BICRAFT_LARGE_ROWS", 1_000_000) as usize;
    let ms = var("BICRAFT_LARGE_SECONDS", 5) * 1000;
    let only = std::env::var("BICRAFT_LARGE_ONLY").unwrap_or_default();
    let sizes = std::env::var("BICRAFT_LARGE_MEMBERS").unwrap_or_else(|_| "1000 10000 100000 1000000".into());
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(64 << 30));
    let mut stopped = std::collections::HashSet::new();
    for size in sizes.split_whitespace().map(|n| n.parse::<usize>().unwrap()) {
        let rows = least.max(size * 10);
        println!("{size} members, {rows} rows: ms on 1 thread and on all, MiB counted, the answer");
        let mut s = sales_of(rows, size, size);
        s.preview.lock().memory.pool = Some(pool);
        for (name, q) in MEMBERS.iter().chain(PRODUCTS).filter(|(n, _)| n.contains(&only)) {
            if stopped.contains(name) {
                continue;
            }
            let q = q
                .replace("{K}", "Sales[Cust]")
                .replace("{T}", &(size / 10).to_string());
            let mut ask = |threads: usize| {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                pool.reset_peak();
                let counted = pool.stats().used;
                let p = json!({"query": format!("EVALUATE ROW(\"a\", {q})"), "timeout_ms": ms});
                set_by_blocks(true);
                let from = Instant::now();
                bicraft_scan::set_threads(Some(threads));
                let a = s.execute("dax.evaluate", &p);
                bicraft_scan::set_threads(None);
                let took = from.elapsed().as_secs_f64() * 1e3;
                set_by_blocks(false);
                (a, took, pool.stats().peak.saturating_sub(counted) >> 20)
            };
            let all = std::thread::available_parallelism().map_or(1, |n| n.get());
            super::run::single_hits();
            ask(all).0.ok();
            // (why some rows were asked one by one)
            let alone = super::run::single_hits();
            let (a, many, held) = ask(all);
            let one = ask(1).1;
            let end = match &a {
                Ok(v) => v["results"][0]["rows"][0].to_string(),
                Err(e) => {
                    stopped.insert(name);
                    e.clone()
                }
            };
            let end: String = end.chars().take(60).collect();
            println!("{name:<26} {one:>9.1} {many:>9.1} {held:>6}  {end}  {alone:?}");
        }
    }
}

pub(super) fn alike(s: &mut Session, q: &str) -> serde_json::Value {
    let q = format!("EVALUATE {q}");
    let (got, why) = by_blocks(s, &q);
    assert_eq!(why, None, "{q}");
    for storage in [true, false] {
        let other = evaluate(s, &q, storage);
        assert!(
            as_the_reference(&other, &got, true),
            "{q}\n  by blocks {got:?}\n  storage {storage}: {other:?}"
        );
    }
    got.unwrap_or_else(|e| panic!("{q}: {e}"))["results"][0]["rows"].clone()
}

/// The items of every calculation group of a model apply, however many groups it has: one filter on each is an item each
/// (<https://learn.microsoft.com/analysis-services/tabular-models/calculation-groups>).
#[test]
fn a_model_of_more_than_64_calculation_groups_is_answered() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Groups"}));
    let m = "#table(type table [k = Int64.Type, q = Int64.Type], {{1, 10}, {2, 20}, {2, 5}})";
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "N", "expression": "SUM(T[q])"}),
    );
    for g in 0..70 {
        run(
            &mut s,
            "calculation_group.add",
            json!({"name": format!("G{g}"), "precedence": g}),
        );
        let of = format!("SELECTEDMEASURE() * 2 + {g}");
        let item = json!({"group": format!("G{g}"), "name": "on", "expression": of});
        run(&mut s, "calculation_item.add", item);
    }
    let one = |s: &mut Session, q: &str| alike(s, &format!("ROW(\"a\", {q})"))[0]["[a]"].as_f64();
    assert_eq!(one(&mut s, "[N]"), Some(35.0));
    assert_eq!(one(&mut s, "CALCULATE([N], G3[Name] = \"on\")"), Some(73.0));
    assert_eq!(one(&mut s, "CALCULATE([N], G69[Name] = \"on\")"), Some(139.0));
    // (the highest precedence first, the lower one within it)
    let two = "CALCULATE([N], G3[Name] = \"on\", G69[Name] = \"on\")";
    assert_eq!(one(&mut s, two), Some(215.0));
    let three = "CALCULATE([N], G2[Name] = \"on\", G64[Name] = \"on\", G69[Name] = \"on\")";
    assert_eq!(
        one(&mut s, three),
        Some(((35.0 * 2.0 + 2.0) * 2.0 + 64.0) * 2.0 + 69.0)
    );
    // (in rows that are under an item each, a group taken away again)
    let rows = alike(
        &mut s,
        "ADDCOLUMNS(VALUES(T[k]), \"a\", CALCULATE([N], G68[Name] = \"on\"), \"b\", \
         CALCULATE(CALCULATE([N], REMOVEFILTERS(G68)), G68[Name] = \"on\")) ORDER BY T[k]",
    );
    assert_eq!(rows[0]["[a]"].as_f64(), Some(88.0), "{rows}");
    assert_eq!(rows[1]["[b]"].as_f64(), Some(25.0), "{rows}");
}

/// What is made of a zero is not what is made of the negative one, where each set of values is computed once: one over each is
/// an infinity of its sign.
#[test]
fn a_zero_and_the_negative_one_are_two_values_to_an_expression() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Zeros"}));
    // (past the sample that tells whether the values come again, of a column too long for each of its values to be one)
    let m = "let r = List.Transform({0..69999}, each {_ - 35000, if Number.Mod(_, 2) = 0 then 1 else -1, \
             \"t\" & Number.ToText(Number.Mod(_, 5))}) in #table(type table [i = Int64.Type, n = number, b = text], r)";
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let rows = alike(
        &mut s,
        "GROUPBY(SELECTCOLUMNS(ADDCOLUMNS(T, \"c\", T[i] * 0 * T[n]), \"v\", (1 / [c]) & T[b]), [v], \"n\", \
         SUMX(CURRENTGROUP(), 1)) ORDER BY [v]",
    );
    assert_eq!(rows.as_array().map(Vec::len), Some(10), "{rows}");
}

/// Amounts are compared by their ten-thousandths in every key of `TOPN`, the least of the type too
/// (`docs/formats/dax-functions.md`).
#[test]
fn amounts_a_ten_thousandth_apart_do_not_tie() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Amounts"}));
    for name in ["Near", "Least"] {
        let from = json!({"source_type": "m", "expression": "#table({}, {})"});
        run(&mut s, "table.add", json!({"name": name, "partition": from}));
        for (c, ty) in [("k", "int64"), ("g", "int64"), ("a", "decimal")] {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty}),
            );
        }
    }
    for (name, first) in [("Near", 9_007_199_254_740_992), ("Least", i64::MIN + 1)] {
        let whole = |n: i64| (0..n).map(CellValue::Int);
        let amounts = (0..4).map(|i| CellValue::Decimal(first + i));
        let cols = vec![
            ("k".to_string(), column(whole(4), vec![1, 2, 3, 4])),
            ("g".to_string(), column(whole(1), vec![1; 4])),
            ("a".to_string(), column(amounts, vec![3, 1, 2, 4])),
        ];
        crate::preview::inject_table(&s, name, 4, cols);
    }
    for t in ["Near", "Least"] {
        for keys in [
            format!("{t}[a], ASC"),
            format!("{t}[g], ASC, {t}[a], ASC"),
            format!("{t}[a] + 0, ASC"),
            format!("{t}[g], ASC, {t}[a] + 0, ASC"),
        ] {
            for (n, last) in [(1, 1.0), (2, 2.0)] {
                let q = format!(
                    "ROW(\"n\", COUNTROWS(TOPN({n}, {t}, {keys})), \"k\", MAXX(TOPN({n}, {t}, {keys}), {t}[k]))"
                );
                let rows = alike(&mut s, &q);
                assert_eq!(rows[0]["[n]"].as_i64(), Some(n), "{q}");
                assert_eq!(rows[0]["[k]"].as_f64(), Some(last), "{q}");
            }
        }
        let made = format!("ROW(\"a\", COUNTROWS(DISTINCT(SELECTCOLUMNS({t}, \"b\", {t}[a] + 0))))");
        assert_eq!(alike(&mut s, &made)[0]["[a]"].as_i64(), Some(4), "{made}");
    }
}

/// The answer of the plan to `q` where the size `name` is `size`.
fn under(s: &mut Session, q: &str, name: &str, size: usize) -> Result<serde_json::Value, String> {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    seams::with(Some(Arc::new(seams::Draw::one(name, size))), || by_blocks(s, q).0)
}

/// Rows that lead to no row of some of the tables around, in more ways than are followed together, are each asked what they lead
/// to: a table related one to one, and as many others as make 32 kinds of rows.
#[test]
fn rows_without_a_match_of_many_kinds_lead_where_they_do() {
    const TABLES: u32 = 5;
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Kinds"}));
    let rows = 1u32 << TABLES;
    let keys = |r: u32| (0..TABLES).map(move |t| if r >> t & 1 == 0 { r % 3 } else { 9 });
    let own: Vec<String> = (0..2 * rows)
        .map(|r| {
            format!(
                "{{{r}, {}}}",
                keys(r % rows)
                    .map(|k| k.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect();
    let names: String = (0..TABLES).map(|t| format!(", k{t} = Int64.Type")).collect();
    let m = format!(
        "#table(type table [id = Int64.Type{names}], {{{}}})",
        own.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let more: Vec<String> = (0..2 * rows)
        .filter(|r| r % 5 != 0)
        .map(|r| format!("{{{r}, {}}}", r % 4))
        .collect();
    let m = format!(
        "#table(type table [id = Int64.Type, g = Int64.Type], {{{}}})",
        more.join(", ")
    );
    run(&mut s, "table.import", json!({"name": "One", "m": m}));
    let one = json!({"from": "T[id]", "to": "One[id]", "from_cardinality": "one", "to_cardinality": "one", "cross_filter": "both"});
    run(&mut s, "relationship.add", one);
    for t in 0..TABLES {
        let m = "#table(type table [k = Int64.Type, n = text], {{0, \"a\"}, {1, \"b\"}, {2, \"a\"}})";
        run(&mut s, "table.import", json!({"name": format!("D{t}"), "m": m}));
        run(
            &mut s,
            "relationship.add",
            json!({"from": format!("T[k{t}]"), "to": format!("D{t}[k]")}),
        );
    }
    let counted: String = (0..TABLES)
        .map(|t| format!(", \"d{t}\", COUNTROWS(VALUES(D{t}[n]))"))
        .collect();
    let q = format!(
        "ADDCOLUMNS(T, \"o\", CALCULATE(COUNTROWS(One)){}) ORDER BY T[id]",
        counted
            .replace("COUNTROWS(", "CALCULATE(COUNTROWS(")
            .replace("[n]))", "[n])))")
    );
    let want = alike(&mut s, &q);
    for size in [1, 15, 16, 31, 32, 64] {
        let got = under(&mut s, &format!("EVALUATE {q}"), "batch::rows::KINDS", size).unwrap();
        assert_eq!(got["results"][0]["rows"], want, "{size}");
    }
}

/// Past the most a question may be, in expressions or in measures under calculation items, it is refused in words that say so, and
/// answered up to there.
#[test]
fn a_question_past_what_is_translated_says_so() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Long"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [q = Int64.Type], {{1}, {2}})"}),
    );
    for i in 0..6 {
        let next = if i == 0 {
            "SUM(T[q])".into()
        } else {
            format!("[M{}] + 1", i - 1)
        };
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": format!("M{i}"), "expression": next}),
        );
    }
    let q = "EVALUATE ROW(\"a\", [M5])";
    for (name, words) in [
        (
            "batch::plan::MOST_READ",
            "an expression too long with the measures it reads",
        ),
        (
            "batch::refer::REFERRED",
            "measures under too many calculation items",
        ),
    ] {
        if name.ends_with("REFERRED") {
            run(&mut s, "calculation_group.add", json!({"name": "G"}));
            let item = json!({"group": "G", "name": "on", "expression": "SELECTEDMEASURE() * 2"});
            run(&mut s, "calculation_item.add", item);
        }
        let told = under(&mut s, q, name, 3).unwrap_err();
        assert!(told.contains(words), "{told}");
        let whole = under(&mut s, q, name, 1 << 16).unwrap();
        assert_eq!(
            whole["results"][0]["rows"][0]["[a]"].as_f64(),
            Some(8.0),
            "{name}"
        );
    }
}

/// A function of whole tables gives the same however many of them are read between two looks at what stops the question.
#[test]
fn tables_read_together_by_a_function_are_each_its_own() {
    let mut s = sales(3_000);
    let line = "VAR s = CALCULATETABLE(Sales) RETURN SUMX(LINESTX(s, Sales[Weight], Sales[Qty]), [Slope1])";
    let q = format!("ADDCOLUMNS(VALUES(Prod[Kind]), \"a\", {line}) ORDER BY Prod[Kind]");
    let want = under(&mut s, &format!("EVALUATE {q}"), "batch::over::TOGETHER", 1 << 22).unwrap();
    assert!(
        want["results"][0]["rows"]
            .as_array()
            .is_some_and(|r| r.len() == 40),
        "{want}"
    );
    for size in [1, 2, 75, 1_000] {
        let got = under(&mut s, &format!("EVALUATE {q}"), "batch::over::TOGETHER", size).unwrap();
        assert_eq!(got["results"], want["results"], "{size}");
    }
}

/// The values of a column that are decoded for a question are among the bytes it says it holds, for as long as it has them.
#[test]
fn the_values_decoded_from_a_column_are_counted() {
    let rows = 200_000;
    let mut s = sales(rows);
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(64 << 30));
    s.preview.lock().memory.pool = Some(pool);
    // (the median reads the values of the column by themselves: a number of eight bytes and whether it is a blank, each)
    for (column, each) in [("Weight", 9), ("Qty", 0)] {
        let before = super::run::DECODED.with(std::cell::Cell::get);
        let q = format!("EVALUATE ROW(\"a\", MEDIANX(Sales, Sales[{column}]))");
        by_blocks(&mut s, &q).0.unwrap();
        let bytes = super::run::DECODED.with(std::cell::Cell::get) - before;
        assert!(bytes >= rows / 2 * each, "{column}: {bytes} bytes");
    }
    assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 0);
}

/// Whole numbers beside amounts in a column that the table iterated makes are amounts, as where the expression is written in the
/// iterator: the average is one, with four decimals. (The engine that leaves divides doubles.)
#[test]
fn a_branch_of_a_column_made_in_the_table_is_an_amount() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Amounts"}));
    let m = "#table(type table [c = Currency.Type, n = Int64.Type], {{1.5, 1}, {null, 1}, {null, 2}})";
    run(&mut s, "table.import", json!({"name": "U", "m": m}));
    let x = "IF(ISBLANK(U[c]), 2, U[c])";
    for (of, want) in [
        (format!("AVERAGEX(U, {x})"), 1.8333),
        (format!("AVERAGEX(ADDCOLUMNS(U, \"x\", {x}), [x])"), 1.8333),
        (format!("AVERAGEX(SELECTCOLUMNS(U, \"x\", {x}), [x])"), 1.8333),
        (
            format!("AVERAGEX(FILTER(ADDCOLUMNS(U, \"x\", {x}), [x] > 0), [x])"),
            1.8333,
        ),
        // (a quotient of an amount is one too; a decimal number beside them makes them decimal)
        (
            "AVERAGEX(ADDCOLUMNS(VALUES(U[n]), \"x\", IF(U[n] = 2, 3, CALCULATE(SUM(U[c])) / 7)), [x])"
                .into(),
            1.6072,
        ),
        (
            "AVERAGEX(ADDCOLUMNS(U, \"x\", IF(ISBLANK(U[c]), U[n] / 2, U[c])), [x]) / 1".into(),
            1.0,
        ),
    ] {
        let q = format!("EVALUATE ROW(\"a\", {of})");
        for a in [reference(&mut s, &q), by_blocks(&mut s, &q).0] {
            assert_eq!(
                a.unwrap()["results"][0]["rows"][0]["[a]"].as_f64(),
                Some(want),
                "{of}"
            );
        }
    }
}

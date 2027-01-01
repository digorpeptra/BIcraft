//! Percentiles, medians, deviations and sums of doubles by group against the evaluator without the
//! storage engine, to the same bits (G490): random facts with ties, blanks, groups of one row or none,
//! infinities, negative zeros, numbers of far magnitudes, whole and Currency numbers; percentiles
//! inclusive and exclusive at 0, at 1, between and out of range, written or computed; cells that add
//! up groups of the scan (running and rolling totals, years to date, sets), running totals of any
//! aggregation in one pass; from cold and from warm.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::storage::{numbers_hits, set_histogram_limit};
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

/// 2023-01-01.
const DAY0: i64 = 44_927;

/// The numbers a model draws from.
#[derive(Debug, Clone, Copy)]
enum Numbers {
    /// A few values, so many ties.
    Few,
    Thirds,
    /// From 1E-9 to 1E17: a sum depends on the order it is added in.
    Mixed,
    /// Infinities and zeros of both signs among a few numbers.
    Edges,
}

fn number(r: &mut Rng, of: Numbers) -> f64 {
    let sign = if r.chance(50) { 1.0 } else { -1.0 };
    match of {
        Numbers::Few => r.below(7) as f64 / 4.0 - 0.5,
        Numbers::Thirds => sign * r.below(100_000) as f64 / 3.0,
        Numbers::Mixed => sign * (1 + r.below(999)) as f64 / 7.0 * 10f64.powi(r.below(24) as i32 - 9),
        Numbers::Edges => *r.pick(&[
            f64::INFINITY,
            f64::NEG_INFINITY,
            -0.0,
            0.0,
            1.5,
            -2.25,
            1e308,
            3.0,
        ]),
    }
}

/// Facts `T` (`Day`, `G`, `H`, `X` double, `C` Currency, `W` whole) and their dates `D`.
fn model(r: &mut Rng) -> (Session, String) {
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    run("model.new", json!({"name": "P", "culture": "en-US"}));
    let source = json!({"source_type": "m", "expression": "#table({}, {})"});
    for (t, columns) in [
        ("D", &[("Date", "dateTime"), ("Month", "int64")][..]),
        (
            "T",
            &[
                ("Day", "dateTime"),
                ("G", "string"),
                ("H", "int64"),
                ("X", "double"),
                ("C", "decimal"),
                ("W", "int64"),
            ][..],
        ),
    ] {
        run("table.add", json!({"name": t, "partition": source}));
        for (c, ty) in columns {
            run("column.add", json!({"table": t, "name": c, "data_type": ty}));
        }
    }
    run(
        "table.set",
        json!({"name": "D", "data_category": "Time", "key_column": "Date"}),
    );
    run("relationship.add", json!({"from": "T[Day]", "to": "D[Date]"}));

    let rows = *r.pick(&[0u64, 1, 2, 40, 300, 700]);
    let days = *r.pick(&[3u64, 40, 90]);
    let groups = *r.pick(&[1u64, 4, 60]);
    let blanks = *r.pick(&[0u64, 5, 40]);
    let numbers = *r.pick(&[
        Numbers::Few,
        Numbers::Thirds,
        Numbers::Thirds,
        Numbers::Mixed,
        Numbers::Mixed,
        Numbers::Edges,
    ]);
    let col = |values: Vec<CellValue>| {
        let c = ColData::from_stored(values).unwrap();
        ColData {
            codes: Codes::pack(&c, 128),
            ..c
        }
    };
    let day = |d: u64| CellValue::DateTime((DAY0 + d as i64) as f64);
    let dates = vec![
        ("Date".to_string(), col((0..days).map(day).collect())),
        (
            "Month".to_string(),
            col((0..days).map(|d| CellValue::Int(1 + d as i64 / 30)).collect()),
        ),
    ];
    super::super::inject_table(&s, "D", days as usize, dates);
    let mut make = |f: &mut dyn FnMut(&mut Rng) -> CellValue, blanks: u64| {
        let of = (0..rows).map(|_| {
            let v = f(r);
            if r.chance(blanks) { CellValue::Null } else { v }
        });
        col(of.collect())
    };
    let facts = vec![
        // (some days have no date)
        ("Day", make(&mut |r| day(r.below(days + 2)), 0)),
        (
            "G",
            make(&mut |r| CellValue::Text(format!("g{}", r.below(groups))), 3),
        ),
        ("H", make(&mut |r| CellValue::Int(r.below(13) as i64), 3)),
        ("X", make(&mut |r| CellValue::Real(number(r, numbers)), blanks)),
        (
            "C",
            make(
                &mut |r| CellValue::Decimal(r.below(900_000) as i64 - 400_000),
                blanks,
            ),
        ),
        (
            "W",
            make(&mut |r| CellValue::Int(r.below(5_000) as i64 - 1_000), blanks),
        ),
    ];
    let facts = facts.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    super::super::inject_table(&s, "T", rows as usize, facts);
    let what = format!("{rows} rows, {days} days, {groups} groups, {blanks} % blank, {numbers:?}");
    (s, what)
}

/// An aggregation in a cell.
fn value(r: &mut Rng) -> String {
    let c = *r.pick(&["T[X]", "T[X]", "T[X]", "T[C]", "T[W]"]);
    let k = *r.pick(&[
        "0",
        "1",
        "0.5",
        "0.9",
        "0.25",
        "0.333",
        "0.02",
        "1 / 3",
        "SELECTEDVALUE(T[H], 5) / 12",
        "BLANK()",
        "1.2",
    ]);
    let way = *r.pick(&["INC", "INC", "EXC"]);
    // (out of a small group's range now and then: an error either way)
    let k = if way == "EXC" && r.chance(80) { "0.5" } else { k };
    let of = match r.below(11) {
        0..=2 => format!("PERCENTILE.{way}({c}, {k})"),
        3 => format!("PERCENTILEX.{way}(T, {c}, {k})"),
        4 => format!("MEDIAN({c})"),
        5 => format!("{}({c})", r.pick(&["STDEV.P", "STDEV.S", "VAR.P", "VAR.S"])),
        6 => format!(
            "{}({c})",
            r.pick(&["MIN", "MAX", "COUNT", "COUNTBLANK", "DISTINCTCOUNT"])
        ),
        7 => "COUNTROWS(T)".to_string(),
        8 => format!("AVERAGE({c})"),
        _ => format!("SUM({c})"),
    };
    let dates = match r.below(14) {
        0 => "FILTER(ALL(D[Date]), D[Date] <= MAX(D[Date]))",
        1 => "FILTER(ALL(D), D[Date] <= MAX(D[Date]))",
        2 => "FILTER(ALLSELECTED(D[Date]), D[Date] <= MAX(D[Date]))",
        7 => "FILTER(ALLSELECTED(D[Date]), ISONORAFTER(D[Date], MAX(D[Date]), DESC))",
        8 => "FILTER(ALL(D[Month]), D[Month] <= MAX(D[Month]))",
        9 => "D[Date] <= MAX(D[Date])",
        // (the days of the facts themselves)
        10 => "FILTER(ALL(T[Day]), T[Day] <= MAX(T[Day]))",
        11 => "FILTER(ALL(T), MAX(T[Day]) >= T[Day])",
        3 => "DATESINPERIOD(D[Date], MAX(D[Date]), -9, DAY)",
        4 => "DATESYTD(D[Date])",
        5 => "D[Month] IN {1, 3}",
        6 => "T[H] > 6",
        _ => return of,
    };
    format!("CALCULATE({of}, {dates})")
}

fn query(r: &mut Rng) -> String {
    let (a, b) = (value(r), value(r));
    match r.below(12) {
        11 => format!("EVALUATE SUMMARIZECOLUMNS(T[Day], \"a\", {a}, \"b\", {b}) ORDER BY T[Day]"),
        0 => format!("EVALUATE ROW(\"a\", {a}, \"b\", {b})"),
        1 => format!(
            "EVALUATE ADDCOLUMNS(VALUES(T[G]), \"a\", CALCULATE({a}), \"b\", CALCULATE({b})) ORDER BY T[G]"
        ),
        2 => format!(
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(T[G], \"t\"), D[Month], \"a\", {a}, \"b\", {b}) \
             ORDER BY [t], T[G], D[Month]"
        ),
        3 => format!("EVALUATE SUMMARIZECOLUMNS(T[G], T[H], \"a\", {a}, \"b\", {b}) ORDER BY T[G], T[H]"),
        4 | 5 => format!("EVALUATE SUMMARIZECOLUMNS(D[Date], \"a\", {a}, \"b\", {b}) ORDER BY D[Date]"),
        // (some dates left out by the visual's own filter)
        9 => format!(
            "EVALUATE SUMMARIZECOLUMNS(D[Date], TREATAS({{2, 3}}, D[Month]), \"a\", {a}, \"b\", {b}) \
             ORDER BY D[Date]"
        ),
        10 => format!(
            "EVALUATE SUMMARIZECOLUMNS(D[Month], T[G], \"a\", {a}, \"b\", {b}) ORDER BY D[Month], T[G]"
        ),
        6 => format!(
            "EVALUATE TOPN(3, SUMMARIZECOLUMNS(T[G], \"a\", {a}, \"b\", {b}), [a], DESC, T[G]) ORDER BY [a] DESC, T[G]"
        ),
        // (an infinity is no JSON number; the sign of a zero)
        7 => format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"a\", 1 / ({a}), \"b\", ({b}) > 1E300) ORDER BY T[G]"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"a\", {a}, \"b\", {b}) ORDER BY T[G]"),
    }
}

#[test]
fn percentiles_deviations_and_sums_of_doubles_are_the_bits_of_the_cells_one_by_one() {
    let env = |key: &str, default: u64| {
        let v = bicraft_env::var(key).ok();
        v.and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let (cases, seed) = (env("BICRAFT_FUZZ_CASES", 240), env("BICRAFT_FUZZ_SEED", 0x490));
    let mut r = Rng(seed);
    let (mut failures, mut errors, mut asked) = (Vec::new(), 0u64, 0u64);
    while asked < cases {
        let small = r.chance(30);
        set_histogram_limit(if small { 64 } else { 1 << 22 });
        let (mut s, what) = model(&mut r);
        for _ in 0..12 {
            let q = query(&mut r);
            asked += 1;
            let reference = evaluate(&mut s, &q, false);
            errors += u64::from(reference.is_err());
            if r.chance(70) {
                s.execute("dax.clear_cache", &json!({})).unwrap();
            }
            for state in ["cold", "warm"] {
                let got = evaluate(&mut s, &q, true);
                if reference != got {
                    failures.push(format!(
                        "seed {seed}, {what}, {state}\n  {q}\n  reference {reference:?}\n  got       {got:?}"
                    ));
                    break;
                }
            }
        }
    }
    set_histogram_limit(1 << 22);
    println!("{asked} asked, {errors} errors");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
    assert!(errors * 4 < asked, "{errors} errors of {asked}");
}

/// A visual by a column of the facts that has blanks: its values, the blank among them where its first row
/// comes, are known without reading the facts for them (G770).
#[test]
fn the_values_of_a_column_with_blanks_are_listed_without_reading_its_rows() {
    let mut seen = 0;
    for seed in 1..12u64 {
        let (mut s, what) = model(&mut Rng(seed));
        let q = "EVALUATE SUMMARIZECOLUMNS(T[G], \"n\", COUNTROWS(T))";
        assert_eq!(evaluate(&mut s, q, false), evaluate(&mut s, q, true), "{what}");
        let counted = evaluate(&mut s, "EVALUATE ROW(\"b\", COUNTBLANK(T[G]))", true).unwrap();
        let blanks = counted
            .pointer("/results/0/rows/0/[b]")
            .is_some_and(Value::is_number);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let v = s
            .execute("dax.evaluate", &json!({"query": q, "detail": true}))
            .unwrap();
        for r in v["detail"]["requests"].as_array().unwrap() {
            if r["kind"] == "group" {
                assert_eq!(r["rows_scanned"], 0, "{what}: {r:#}");
                seen += usize::from(blanks);
            }
        }
    }
    assert!(seen > 0);
}

/// The sum of numbers is the double nearest to it, whatever is lost on the way when they are added one
/// after another, and has no sign when it is zero: in the general evaluator as in a scan, for a total as for
/// groups that add up to it.
#[test]
fn a_sum_of_doubles_is_rounded_once() {
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    run("model.new", json!({"name": "P", "culture": "en-US"}));
    let source = json!({"source_type": "m", "expression": "#table({}, {})"});
    run("table.add", json!({"name": "T", "partition": source}));
    run(
        "column.add",
        json!({"table": "T", "name": "G", "data_type": "int64"}),
    );
    run(
        "column.add",
        json!({"table": "T", "name": "X", "data_type": "double"}),
    );
    // group 1: 1 between two large numbers; 2: zeros below zero; 3: ten times 0.1
    let mut rows = vec![(1, 1e16), (1, 1.0), (1, -1e16), (2, -0.0), (2, -0.0)];
    rows.extend([(3, 0.1); 10]);
    let col = |of: &dyn Fn(&(i64, f64)) -> CellValue| {
        let values: Vec<CellValue> = rows.iter().map(of).collect();
        super::storage_fuzz::col(values)
    };
    let facts = vec![
        ("G".to_string(), col(&|r| CellValue::Int(r.0))),
        ("X".to_string(), col(&|r| CellValue::Real(r.1))),
    ];
    super::super::inject_table(&s, "T", rows.len(), facts);
    let q = "EVALUATE SUMMARIZECOLUMNS(T[G], \"s\", SUM(T[X]), \"x\", SUMX(T, T[X] * 1.0), \"up\", 1 / SUM(T[X]) > 0, \
             \"all\", CALCULATE(SUM(T[X]), ALL(T[G]))) ORDER BY T[G]";
    for fast in [false, true] {
        let v = evaluate(&mut s, q, fast).unwrap();
        let of = |name: &str| -> Vec<serde_json::Value> {
            let rows = v["results"][0]["rows"].as_array().unwrap();
            rows.iter().map(|r| r[name].clone()).collect()
        };
        assert_eq!(of("[s]"), [json!(1.0), json!(0.0), json!(1.0)], "storage {fast}");
        assert_eq!(of("[x]"), of("[s]"), "storage {fast}");
        assert_eq!(of("[up]"), vec![json!(true); 3], "storage {fast}");
        assert_eq!(
            of("[all]"),
            [json!(2.0), json!(2.0), json!(2.0)],
            "storage {fast}"
        );
    }
}

/// The median and the percentiles of one cell, whatever the kind of the numbers, are selected among the numbers of its rows under a filter,
/// and among the rows counted for each value without one: what the evaluator without the storage engine gives.
#[test]
fn one_cell_of_many_values_has_its_median_selected() {
    let rows: Vec<String> = (0..6_000i64)
        .map(|i| {
            let x = i * 7_919 % 5_003;
            let none = i % 211 == 3;
            let or = |v: String| if none { "null".to_string() } else { v };
            let (real, units, whole) = (
                or(format!("{x} / 7")),
                or(format!("{}.{:02}", x / 9, x % 97)),
                or(format!("{}", x - 900)),
            );
            format!("{{{}, {real}, {units}, {whole}}}", i % 50)
        })
        .collect();
    let m = format!(
        "#table(type table [G = Int64.Type, X = number, C = Currency.Type, W = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": "en-US"})),
        ("table.import", json!({"name": "T", "m": m})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    for c in ["X", "C", "W"] {
        for of in [
            format!("MEDIAN(T[{c}])"),
            format!("PERCENTILE.INC(T[{c}], 0.9)"),
            format!("PERCENTILE.EXC(T[{c}], 0.013)"),
            format!("PERCENTILE.INC(T[{c}], 1)"),
        ] {
            // (an even number of rows, an odd one, and all of them)
            for filter in [", T[G] < 30", ", T[G] <> 7", ", T[G] = 99", ""] {
                let q = format!("EVALUATE ROW(\"v\", CALCULATE({of}{filter}))");
                let before = numbers_hits();
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let (got, want) = (evaluate(&mut s, &q, true), evaluate(&mut s, &q, false));
                assert!(got.is_ok(), "{q}: {got:?}");
                assert_eq!(got, want, "{q}");
                let some = filter.contains('<');
                assert!(!some || numbers_hits() > before, "{q}");
            }
        }
    }
}

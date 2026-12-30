//! `FILTER` conditions against values that read no row (`preview_eval_once.rs`): random
//! conditions over a random star (blank, repeated, missing and infinite values, NaN, texts of
//! several scripts, facts of no dimension row), each run with the reference evaluator and with
//! the storage engine, cold and warm, which must agree, errors included.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use super::once::once_hits;
use super::storage::cells::periods::upto::upto_hits;
use super::storage::running::{running_hits, set_running_off};
use super::storage::{set_dense_distinct_limit, set_histogram_limit};
use super::storage_tests::{evaluate, same};
use crate::Session;

pub(super) struct Rng(pub(super) u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    pub(super) fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len() as u64) as usize]
    }
}

const WORDS: &[&str] = &[
    "apple",
    "Apple",
    "APPLE",
    "pomme",
    "Éclair",
    "eclair",
    "éclair",
    "I",
    "i",
    "İ",
    "ı",
    "ß",
    "ss",
    "ωmega",
    "Ωmega",
    "Zebra",
    "ångström",
    "angstrom",
    "co-op",
    "coop",
    "",
    " ",
    "10",
    "9",
    "жук",
    "ЖУК",
    "æon",
    "aeon",
];

/// `D` (`days` rows: a date table with other columns) and `F` (facts, some of no row of `D`).
/// `odd`: `D[Real]` holds NaN too.
fn star(seed: u64, days: u64, culture: &str, odd: bool) -> Session {
    let mut r = Rng(seed);
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Once", "culture": culture}))];
    let tables: [(&str, &[(&str, &str)]); 2] = [
        (
            "D",
            &[
                ("Key", "int64"),
                ("Day", "dateTime"),
                ("Month", "int64"),
                ("Real", "double"),
                ("Amt", "decimal"),
                ("Word", "string"),
                ("Flag", "boolean"),
            ],
        ),
        ("F", &[("DKey", "int64"), ("Day", "dateTime"), ("Qty", "int64")]),
    ];
    for (t, cols) in tables {
        steps.push((
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ));
        for (c, ty) in cols {
            steps.push(("column.add", json!({"table": t, "name": c, "data_type": ty})));
        }
    }
    steps.push(("relationship.add", json!({"from": "F[DKey]", "to": "D[Key]"})));
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    let mut d: [Vec<CellValue>; 7] = Default::default();
    // the days in no order, some missing
    let step = [7u64, 11, 13][r.below(3) as usize];
    for k in 0..days {
        d[0].push(CellValue::Int(k as i64));
        let day = k.wrapping_mul(step) % (days + 1);
        d[1].push(match r.below(30) {
            0 => CellValue::Null,
            _ => CellValue::DateTime(45_000.0 + day as f64),
        });
        d[2].push(CellValue::Int((day / 30) as i64));
        d[3].push(match r.below(16) {
            0 => CellValue::Null,
            1 => CellValue::Real(f64::INFINITY),
            2 => CellValue::Real(f64::NEG_INFINITY),
            3 if odd => CellValue::Real(f64::NAN),
            _ => CellValue::Real(r.below(400) as f64 / 8.0 - 20.0),
        });
        d[4].push(match r.below(9) {
            0 => CellValue::Null,
            _ => CellValue::Decimal(r.below(300) as i64 * 2_500 - 200_000),
        });
        d[5].push(match r.below(12) {
            0 => CellValue::Null,
            // (more than a few values: their columns have paths of their own)
            n if n < 6 => CellValue::Text(format!("{}{}", r.pick(WORDS), r.below(9))),
            _ => CellValue::Text(r.pick(WORDS).to_string()),
        });
        d[6].push(match r.below(5) {
            0 => CellValue::Null,
            n => CellValue::Bool(n > 2),
        });
    }
    let facts = 200 + r.below(1_500);
    let mut f: [Vec<CellValue>; 3] = Default::default();
    // the facts of a part of the days
    let last = 1 + r.below(days);
    for _ in 0..facts {
        f[0].push(match r.below(15) {
            0 => CellValue::Null,
            1 => CellValue::Int(100_000),
            _ => CellValue::Int(r.below(last) as i64),
        });
        f[1].push(CellValue::DateTime(45_000.0 + r.below(days) as f64));
        f[2].push(match r.below(12) {
            0 => CellValue::Null,
            _ => CellValue::Int(r.below(9) as i64),
        });
    }
    let named = |names: &[(&str, &str)], cols: Vec<Vec<CellValue>>| -> Vec<(String, ColData)> {
        names
            .iter()
            .zip(cols)
            .map(|((n, _), v)| {
                let c = ColData::from_stored(v).unwrap();
                (n.to_string(), super::super::as_loaded(c, culture))
            })
            .collect()
    };
    let [dims, fact] = tables;
    super::super::inject_table(&s, "D", days as usize, named(dims.1, d.into()));
    super::super::inject_table(&s, "F", facts as usize, named(fact.1, f.into()));
    s
}

/// A column of `D` and values of its type that read no row; the last ones have no value, or
/// another type.
const VALUES: &[(&str, &[&str])] = &[
    (
        "D[Day]",
        &[
            "MAX(D[Day])",
            "MIN(F[Day])",
            "MAX(F[Day]) - 30",
            "EDATE(MAX(D[Day]), -1)",
            "DATE(2023, 5, 1)",
            "MAXX(FILTER(ALL(D), D[Month] = 2), D[Day])",
            "SELECTEDVALUE(D[Day])",
            "BLANK()",
            "IF(HASONEVALUE(D[Month]), MIN(D[Day]), DATE(2023, 4, 1))",
        ],
    ),
    (
        "D[Month]",
        &[
            "MAX(D[Month])",
            "SELECTEDVALUE(D[Month], 1)",
            "COUNTROWS(FILTER(ALL(D[Month]), D[Month] > 2))",
            "DIVIDE(SUM(D[Month]), COUNTROWS(D))",
            "0",
            "MAX(D[Word])",
        ],
    ),
    (
        "D[Real]",
        &[
            "AVERAGE(D[Real])",
            "MAX(D[Amt])",
            "MEDIAN(D[Month])",
            "MIN(D[Real])",
            "1 / 0",
            "SUM(D[Real]) - SUM(D[Real])",
            "2.5",
        ],
    ),
    (
        "D[Amt]",
        &[
            "MAX(D[Amt]) / 2",
            "AVERAGE(D[Amt])",
            "SUMX(VALUES(D[Month]), D[Month])",
            "MIN(D[Real])",
            "TRUE()",
        ],
    ),
    (
        "D[Word]",
        &[
            "MAX(D[Word])",
            "UPPER(MIN(D[Word]))",
            "SELECTEDVALUE(D[Word], \"i\")",
            "\"APPLE\"",
            "\"ωMEGA\"",
            "LEFT(MAX(D[Word]), 1)",
            "BLANK()",
            "\"\"",
            "MAX(D[Month])",
        ],
    ),
    (
        "D[Flag]",
        &[
            "HASONEVALUE(D[Month])",
            "ISEMPTY(F)",
            "TRUE()",
            "BLANK()",
            "MAX(D[Month])",
        ],
    ),
    (
        "D[Key]",
        &[
            "MAX(F[DKey])",
            "COUNTROWS(D)",
            "DISTINCTCOUNT(F[Qty]) * 20",
            "VALUE(MAX(D[Word]))",
            "[Last]",
            "[Last] - MIN(D[Month])",
            "INT(NOW() - NOW()) + 50",
        ],
    ),
];

const OPS: &[&str] = &["<", "<=", ">", ">=", "=", "<>", "=="];

fn comparison(r: &mut Rng) -> String {
    let (col, values) = VALUES[r.below(VALUES.len() as u64) as usize];
    let (v, op) = (r.pick(values), r.pick(OPS));
    if r.below(4) == 0 {
        format!("{v} {op} {col}")
    } else {
        format!("{col} {op} {v}")
    }
}

fn condition(r: &mut Rng, depth: u64) -> String {
    match r.below(10) {
        0..=3 if depth < 3 => {
            let (a, b) = (condition(r, depth + 1), condition(r, depth + 1));
            format!("({a} {} {b})", r.pick(&["&&", "||"]))
        }
        4 => format!("NOT({})", comparison(r)),
        5 => format!("IF(D[Month] > 1, {}, {})", comparison(r), comparison(r)),
        6 => format!("AND({}, {})", comparison(r), comparison(r)),
        _ => comparison(r),
    }
}

/// The reference's answer, then the storage engine's cold and warm: all the same, errors too.
pub(super) fn check(s: &mut Session, q: &str) -> Result<Value, String> {
    let want = evaluate(s, q, false);
    if let Some(why) = super::batch::plan_differs(s, q, &want, 1e3) {
        panic!("{why}");
    }
    s.execute("dax.clear_cache", &json!({})).unwrap();
    for what in ["cold", "warm"] {
        let got = evaluate(s, q, true);
        match (&want, &got) {
            (Ok(a), Ok(b)) => assert!(same(a, b), "{what} {q}\nreference {a}\nstorage {b}"),
            (Err(a), Err(b)) => assert_eq!(a, b, "{what} {q}"),
            (a, b) => panic!("{what} {q}\nreference {a:?}\nstorage {b:?}"),
        }
    }
    want
}

pub(super) fn env(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

const LAST: &str = "DEFINE MEASURE F[Last] = MAX(F[DKey]) ";

#[test]
fn conditions_against_values_that_read_no_row_match_the_reference() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x3));
    let before = once_hits();
    let mut answered = 0u64;
    let cases = env("BICRAFT_FUZZ_CASES", 150);
    let mut s = star(r.next(), 150, "en-US", false);
    for i in 0..cases {
        if i % 25 == 24 {
            let culture = r.pick(&["en-US", "tr-TR", "sv-SE", "de-DE", "el-GR"]);
            let days = 40 + r.below(160);
            let odd = r.below(3) == 0;
            s = star(r.next(), days, culture, odd);
        }
        let cond = condition(&mut r, 0);
        let src = r.pick(&[
            "ALL(D)",
            "ALL(D)",
            "ALLSELECTED(D)",
            "D",
            "ALLNOBLANKROW(D)",
            "FILTER(ALL(D), D[Month] >= 0)",
            "ALL(D[Key], D[Day], D[Month], D[Real], D[Amt], D[Word], D[Flag])",
        ]);
        let item = match r.below(3) {
            0 => format!("CALCULATE(COUNTROWS(F), FILTER({src}, {cond}))"),
            1 => format!("CONCATENATEX(FILTER({src}, {cond}), D[Key], \",\")"),
            _ => format!("SUMX(FILTER({src}, {cond}), D[Key])"),
        };
        let q = match r.below(4) {
            0 => format!("{LAST}EVALUATE ROW(\"x\", {item})"),
            1 => format!(
                "{LAST}EVALUATE ADDCOLUMNS(VALUES(D[Month]), \"x\", {item}, \"y\", CALCULATE({item}))"
            ),
            2 => format!("{LAST}MEASURE F[M] = {item} EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M])"),
            _ => format!(
                "{LAST}MEASURE F[M] = {item} EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(F[Qty], \"m\", [M]), D[Day] > DATE(2023, 5, 1))"
            ),
        };
        answered += u64::from(check(&mut s, &q).is_ok());
    }
    let after = once_hits();
    assert!(answered * 3 > cases, "most conditions have an answer: {answered}");
    assert!(
        after.0 > before.0 && after.1 > before.1,
        "both paths taken: {before:?} -> {after:?}"
    );
}

/// Every comparison of a column with each of its values, on both sides, through the order of the
/// column (`ALL(D)`) and over its values (`ALL(D[Word])`): texts match a constant as the column
/// stores them and a value computed from data by `=`, a blank is 0, "" or FALSE except for `==`.
#[test]
fn each_comparison_matches_the_reference() {
    for (seed, culture, odd) in [(31, "en-US", false), (32, "tr-TR", true), (33, "sv-SE", false)] {
        let mut s = star(seed, 180, culture, odd);
        for (col, values) in VALUES {
            for v in *values {
                for (src, shown) in [("ALL(D)", "D[Key]"), (&*format!("ALL({col})"), col)] {
                    let items: Vec<String> = OPS
                        .iter()
                        .flat_map(|op| [format!("{col} {op} {v}"), format!("{v} {op} {col}")])
                        .enumerate()
                        .map(|(i, cond)| {
                            format!("\"c{i}\", CONCATENATEX(FILTER({src}, {cond}), {shown}, \",\")")
                        })
                        .collect();
                    let q = format!("{LAST}EVALUATE ROW({})", items.join(", "));
                    check(&mut s, &q).ok();
                }
            }
        }
    }
}

/// Sets of values of one column (`ALL(D[Word])`, `VALUES(D[Key])`, a boolean filter of
/// `CALCULATE`), which have paths of their own.
#[test]
fn conditions_over_a_columns_values_match_the_reference() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x4));
    let cases = env("BICRAFT_FUZZ_CASES", 100);
    let mut s = star(r.next(), 200, "en-US", false);
    for i in 0..cases {
        if i % 25 == 24 {
            let culture = r.pick(&["en-US", "tr-TR", "sv-SE"]);
            s = star(r.next(), 80 + r.below(300), culture, false);
        }
        let (col, values) = VALUES[r.below(VALUES.len() as u64) as usize];
        let one = |r: &mut Rng| format!("{col} {} {}", r.pick(OPS), r.pick(values));
        let cond = match r.below(3) {
            0 => one(&mut r),
            1 => format!("{} && {}", one(&mut r), one(&mut r)),
            _ => format!("{} || {}", one(&mut r), one(&mut r)),
        };
        let filter = match r.below(4) {
            0 => format!("FILTER(ALL({col}), {cond})"),
            1 => format!("FILTER(VALUES({col}), {cond})"),
            2 => format!("KEEPFILTERS(FILTER(VALUES({col}), {cond}))"),
            _ => format!("FILTER(DISTINCT({col}), {cond})"),
        };
        let q = format!(
            "{LAST}MEASURE F[M] = CALCULATE(COUNTROWS(F), {filter}) \
             EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M], \"n\", COUNTROWS({filter}))"
        );
        check(&mut s, &q).ok();
    }
}

/// Variables the condition defines, and columns of outer rows, over tables, columns' values and
/// tuples.
#[test]
fn variables_and_outer_rows_in_a_condition_match_the_reference() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x5));
    let cases = env("BICRAFT_FUZZ_CASES", 120);
    let mut answered = 0u64;
    let mut s = star(r.next(), 150, "en-US", false);
    for i in 0..cases {
        if i % 25 == 24 {
            let culture = r.pick(&["en-US", "tr-TR", "sv-SE"]);
            s = star(r.next(), 70 + r.below(200), culture, false);
        }
        let (col, values) = VALUES[r.below(VALUES.len() as u64) as usize];
        let (op, v) = (r.pick(OPS), r.pick(values));
        // the outer rows hold `F[Qty]`, or `D[Month]` and `F[Qty]`: the rows filtered have their own
        // `D[Month]` over the whole table, and the outer one over the values of another column
        let outer = r.pick(&["F[Qty] * 20", "F[Qty]", "D[Month]", "D[Month] * 30 + F[Qty]"]);
        let cond = match r.below(7) {
            0 => format!("VAR v = {v} RETURN {col} {op} v"),
            1 => format!("VAR v = {v} VAR w = v RETURN {col} {op} w || D[Key] = 3"),
            2 => format!("VAR v = {v} RETURN VAR k = D[Key] RETURN {col} {op} v && k > 4"),
            3 => format!("D[Key] {op} {outer}"),
            4 => format!("VAR k = {outer} RETURN D[Key] {op} k"),
            5 => format!("D[Key] {op} {outer} && {col} {op} {v}"),
            _ => format!("VAR k = D[Key] RETURN k {op} {outer}"),
        };
        let src = match r.below(4) {
            0 => "ALL(D[Key])".to_string(),
            1 => "ALL(D[Key], D[Month])".to_string(),
            2 => format!("ALL({col})"),
            _ => "ALL(D)".to_string(),
        };
        let item = match r.below(3) {
            0 => format!("CALCULATE(COUNTROWS(F), FILTER({src}, {cond}))"),
            1 => format!("COUNTROWS(FILTER({src}, {cond}))"),
            _ => format!("SUMX(FILTER({src}, {cond}), 1 + D[Key])"),
        };
        let rows = r.pick(&[
            "SUMMARIZE(F, D[Month], F[Qty])",
            "SUMMARIZE(F, D[Month], F[Qty])",
            "F",
        ]);
        let q = match r.below(3) {
            0 => format!("{LAST}EVALUATE ROW(\"x\", SUMX({rows}, {item}))"),
            1 => format!("{LAST}EVALUATE ROW(\"x\", MAXX(VALUES(D[Month]), SUMX(VALUES(F[Qty]), {item})))"),
            _ => format!("{LAST}EVALUATE ADDCOLUMNS(SUMMARIZE(F, D[Month], F[Qty]), \"x\", {item})"),
        };
        answered += u64::from(check(&mut s, &q).is_ok());
    }
    assert!(answered * 4 > cases, "{answered} of {cases} have an answer");
}

/// What a condition may not do: evaluate a part no row reaches, keep a value the row changes.
#[test]
fn a_part_is_evaluated_when_reached_and_only_when_no_row_changes_it() {
    let mut s = star(11, 200, "en-US", false);
    let ok = [
        // no key passes the first comparison: the failing conversion is never evaluated
        "FILTER(ALL(D), D[Key] > 100000 && D[Key] > VALUE(\"a\" & MAX(D[Key])))",
        "FILTER(ALL(D), D[Key] >= 0 || ISBLANK(D[Key]) || D[Key] > VALUE(\"a\" & MAX(D[Key])))",
        "FILTER(ALL(D), IF(D[Key] > 100000, D[Key] > VALUE(\"a\" & MAX(D[Key])), D[Key] < 5))",
        "FILTER(ALL(D[Key]), D[Key] > 100000 && D[Key] > VALUE(\"a\" & MAX(D[Key])))",
        // the row's own value: its context transition, an outer row, an iterated column
        "FILTER(ALL(D), D[Key] = CALCULATE(MAX(D[Key])))",
        "FILTER(ALL(D), D[Key] <= [Last])",
        "FILTER(ALL(D), VAR k = D[Key] RETURN COUNTROWS(FILTER(ALL(D), D[Key] < k)) < 7)",
        "FILTER(ALL(D), D[Key] < MAXX(FILTER(ALL(F), F[DKey] = D[Key]), F[DKey] + 1))",
        "FILTER(ALL(D), D[Key] = MAXX(VALUES(D[Month]), D[Key]))",
        "FILTER(ALL(D), VAR k = D[Key] RETURN k < MAX(D[Month]) + 3)",
        "FILTER(ADDCOLUMNS(ALL(D), \"k\", D[Key] * 2), [k] < MAX(D[Key]))",
    ];
    for t in ok {
        let q = format!("{LAST}EVALUATE ROW(\"n\", COUNTROWS({t}), \"k\", CONCATENATEX({t}, D[Key], \",\"))");
        check(&mut s, &q).unwrap_or_else(|e| panic!("{q}: {e}"));
    }
    let failing = [
        "FILTER(ALL(D), D[Key] > VALUE(\"a\" & MAX(D[Key])))",
        "FILTER(ALL(D), D[Key] >= 0 && D[Key] > VALUE(\"a\" & MAX(D[Key])))",
        "FILTER(ALL(D), D[Word] < MAX(D[Key]))",
        "FILTER(ALL(D[Key]), D[Key] > VALUE(\"a\" & MAX(D[Key])))",
    ];
    for t in failing {
        let q = format!("EVALUATE ROW(\"n\", COUNTROWS({t}))");
        assert!(check(&mut s, &q).is_err(), "{q}");
    }
    // caught where the condition catches it, for each row
    let caught =
        "EVALUATE ROW(\"n\", COUNTROWS(FILTER(ALL(D), D[Key] > IFERROR(VALUE(\"a\" & MAX(D[Key])), 20))))";
    assert!(check(&mut s, caught).is_ok());
}

/// The shapes the module was written for take its paths: a value once per cell, rows through the
/// order of the columns.
#[test]
fn running_totals_take_the_paths() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star(12, 300, "en-US", false);
    let by_order = [
        "FILTER(ALL(D), D[Day] <= MAX(D[Day]))",
        "FILTER(ALLSELECTED(D), D[Day] <= MAX(D[Day]))",
        "FILTER(ALL(D), D[Day] <= MAX(D[Day]) && D[Month] = MAX(D[Month]))",
        "FILTER(ALL(D), D[Day] > MAX(D[Day]) - 30 && MAX(D[Day]) >= D[Day])",
        "FILTER(ALL(D), D[Word] < MAX(D[Word]) || D[Day] = MIN(D[Day]))",
        "FILTER(ALL(D), VAR d = MAX(D[Day]) RETURN D[Day] <= d)",
    ];
    for t in by_order {
        let q = format!(
            "DEFINE MEASURE F[M] = CALCULATE(COUNTROWS(F), {t}) EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M])"
        );
        let before = once_hits();
        check(&mut s, &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        assert!(once_hits().1 > before.1, "through the order: {q}");
    }
    let once = [
        "FILTER(ALL(D[Day]), D[Day] <= MAX(D[Day]))",
        "FILTER(ALL(D), YEAR(D[Day]) = YEAR(MAX(D[Day])) && D[Day] <= MAX(D[Day]))",
        "FILTER(ALL(D[Day], D[Month]), YEAR(D[Day]) <= YEAR(MAX(D[Day])) && D[Day] <= MAX(D[Day]))",
    ];
    for t in once {
        let q = format!(
            "DEFINE MEASURE F[M] = CALCULATE(COUNTROWS(F), {t}) EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M])"
        );
        let before = once_hits();
        check(&mut s, &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        let after = once_hits();
        let cells = after.0 - before.0;
        // (cold and warm; a value per part and cell, not per row)
        assert!(cells > 0 && cells < 200, "{cells} evaluations: {q}");
    }
    // comparisons of the columns alone are read for all the cells at once (`preview_eval_upto.rs`)
    let q = "DEFINE MEASURE F[M] = CALCULATE(COUNTROWS(F), FILTER(ALL(D[Day], D[Month]), D[Day] <= MAX(D[Day]))) \
             EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M])";
    let before = upto_hits();
    check(&mut s, q).unwrap_or_else(|e| panic!("{q}: {e}"));
    assert!(upto_hits() > before, "cell by cell: {q}");
}

/// `CALCULATE` under `ALLSELECTED` of every column the rows filter has one value, whatever the row,
/// and a variable that is the row's column is that column: both are read once. The near misses
/// change with the row.
#[test]
fn allselected_and_a_column_variable_are_read_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star(12, 300, "en-US", false);
    let run = |s: &mut Session, t: &str| {
        let q = format!(
            "{LAST}EVALUATE CALCULATETABLE(ROW(\"n\", COUNTROWS({t}), \"k\", SUMX({t}, D[Key])), D[Key] > 40, D[Key] < 260)"
        );
        let before = once_hits();
        check(s, &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        let after = once_hits();
        (after.0 - before.0, after.1 - before.1)
    };
    // (a sum too long to be a tree names `ALLSELECTED` as a short one does)
    let long = format!(
        "FILTER(ALL(D), D[Key] >= CALCULATE(MIN(D[Key]), ALLSELECTED(D)) + 3{})",
        " + 0".repeat(200)
    );
    for t in [
        long.as_str(),
        "FILTER(ALL(D), D[Key] >= CALCULATE(MIN(D[Key]), ALLSELECTED(D)) + 3)",
        "FILTER(VALUES(D[Key]), D[Key] >= CALCULATE(MIN(D[Key]), ALLSELECTED(D[Key])) + 3)",
        "FILTER(D, D[Key] < CALCULATE([Last], ALLSELECTED()))",
        "FILTER(ALL(D[Key]), D[Key] <= CALCULATE(MAX(D[Key]), REMOVEFILTERS(D)) - 9)",
    ] {
        let (parts, _) = run(&mut s, t);
        // (twice in the query, cold then warm)
        assert!(parts > 0 && parts <= 4, "{t}: {parts}");
    }
    for t in [
        "FILTER(ALL(D), VAR k = D[Key] VAR m = MAX(D[Key]) RETURN k <= m)",
        "FILTER(D, VAR m = MIN(D[Key]) VAR k = D[Key] RETURN k > m + 2 && k < 200)",
    ] {
        assert!(run(&mut s, t).1 > 0, "{t}");
    }
    for t in [
        "FILTER(ALL(D), D[Key] >= CALCULATE(MIN(D[Key]), ALLSELECTED(D[Month])))",
        "FILTER(ALL(D[Key], D[Month]), D[Key] >= 30 * CALCULATE(MIN(D[Month]), ALLSELECTED(D[Key])))",
        "FILTER(ALL(D), VAR k = D[Key] VAR m = k + 1 RETURN D[Month] < m)",
        "FILTER(ALL(D), VAR k = D[Key] VAR m = MAX(D[Key]) RETURN CALCULATE(COUNTROWS(D), D[Key] = k) <= m)",
    ] {
        run(&mut s, t);
    }
}

/// `ISAFTER` and `ISONORAFTER` of columns beside values that read no row (over the table, over a
/// column's values, as a boolean filter), and `EARLIER` in the condition of a `FILTER`, take the same
/// ways as comparisons.
#[test]
fn places_in_a_sort_order_and_earlier_rows_match_the_reference() {
    let mut r = Rng(env("BICRAFT_FUZZ_SEED", 0x6));
    let cases = env("BICRAFT_FUZZ_CASES", 160);
    let (mut answered, before) = (0u64, once_hits());
    let mut s = star(r.next(), 150, "en-US", false);
    for i in 0..cases {
        if i % 25 == 24 {
            let culture = r.pick(&["en-US", "tr-TR", "sv-SE"]);
            let odd = r.below(3) == 0;
            s = star(r.next(), 70 + r.below(200), culture, odd);
        }
        let pair = |r: &mut Rng| {
            let (col, values) = VALUES[r.below(VALUES.len() as u64) as usize];
            (
                col,
                format!("{col}, {}, {}", r.pick(values), r.pick(&["ASC", "DESC"])),
            )
        };
        let f = r.pick(&["ISAFTER", "ISONORAFTER"]);
        let ((col, one), (_, two)) = (pair(&mut r), pair(&mut r));
        let item = match r.below(6) {
            0 => format!("CONCATENATEX(FILTER(ALL(D), {f}({one})), D[Key], \",\")"),
            1 => format!("CONCATENATEX(FILTER(ALL(D), {f}({one}, {two}) || D[Month] = 1), D[Key], \",\")"),
            2 => format!("CALCULATE(COUNTROWS(F), FILTER(ALL({col}), {f}({one})))"),
            3 => format!("CALCULATE(COUNTROWS(F), {f}({one}))"),
            4 => format!(
                "SUMX(D, COUNTROWS(FILTER(ALL(D), {col} {} EARLIER({col}) && D[Key] > EARLIER(D[Month]))))",
                r.pick(OPS)
            ),
            _ => format!(
                "SUMX(D, CALCULATE(COUNTROWS(F), FILTER(ALL(D), {f}({col}, EARLIER({col}), {}))))",
                r.pick(&["ASC", "DESC"])
            ),
        };
        let q = match r.below(2) {
            0 => format!("{LAST}EVALUATE ROW(\"x\", {item})"),
            _ => format!("{LAST}MEASURE F[M] = {item} EVALUATE SUMMARIZECOLUMNS(D[Month], \"m\", [M])"),
        };
        answered += u64::from(check(&mut s, &q).is_ok());
    }
    let after = once_hits();
    assert!(answered * 3 > cases, "most conditions have an answer: {answered}");
    // (what follows is how the evaluator finds the places)
    let _evaluator = crate::preview::by_evaluator();
    assert!(
        super::batch::on_by_default() || after.1 > before.1,
        "the columns' order is read: {before:?} -> {after:?}"
    );
    // with an order given or not, a place is found once for each value of a column
    let mut s = star(5, 150, "en-US", false);
    for order in ["", ", DESC", ", ASC, D[Key], 9, DESC"] {
        let before = once_hits().1;
        let q = format!("EVALUATE FILTER(ALL(D), ISONORAFTER(D[Month], MAX(D[Month]) - 1{order}))");
        check(&mut s, &q).expect("rows");
        assert!(once_hits().1 > before, "{q}");
    }
}

/// The distinct values and the median of a period are those of the last cell's, changed by the days
/// that differ: what adding every day together gives, to the bit, for periods that grow, slide,
/// start again and have nothing in common.
#[test]
fn a_running_distinct_count_or_median_changes_the_last_one() {
    let mut wrong = Vec::new();
    let mut kept = 0;
    for seed in [3, 4, 5] {
        let mut s = star(seed, 300, "en-US", false);
        // (what a scan keeps of each day: a bitmap or a count per value, then lists)
        let lists = seed == 4;
        if lists {
            set_dense_distinct_limit(0);
            set_histogram_limit(0);
        }
        for of in [
            "DISTINCTCOUNT(F[Qty])",
            "DISTINCTCOUNT(F[Day])",
            "DISTINCTCOUNTNOBLANK(F[DKey])",
            "MEDIAN(F[Qty])",
            "MEDIAN(F[Day])",
            "MEDIAN(F[DKey])",
        ] {
            for period in [
                "FILTER(ALL(D[Key]), D[Key] <= MAX(D[Key]))",
                "FILTER(ALL(D), D[Key] >= MAX(D[Key]))",
                "FILTER(ALL(D[Key]), D[Key] <= MAX(D[Key]) && D[Key] > MAX(D[Key]) - 40)",
                "FILTER(ALL(D[Key]), INT(D[Key] / 50) = INT(MAX(D[Key]) / 50) && D[Key] <= MAX(D[Key]))",
                "FILTER(ALL(D[Key]), MOD(D[Key], 7) = MOD(MAX(D[Key]), 7))",
            ] {
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS(D[Key], \"v\", CALCULATE({of}, {period})) ORDER BY D[Key]"
                );
                let fresh = |s: &mut Session, off: bool| {
                    set_running_off(off);
                    s.execute("dax.clear_cache", &json!({})).unwrap();
                    let r = evaluate(s, &q, true);
                    set_running_off(false);
                    r
                };
                let afresh = fresh(&mut s, true);
                let before = running_hits();
                let got = fresh(&mut s, false);
                kept += running_hits() - before;
                if afresh.is_err() || afresh != got {
                    wrong.push(format!("seed {seed} {q}"));
                }
            }
        }
        if lists {
            set_dense_distinct_limit(64 << 20);
            set_histogram_limit(1 << 22);
        }
        // (and the evaluator without the storage engine, on one of each)
        for of in ["DISTINCTCOUNT(F[Qty])", "MEDIAN(F[DKey])"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(D[Key], \"v\", CALCULATE({of}, FILTER(ALL(D), D[Key] <= MAX(D[Key]))))"
            );
            check(&mut s, &q).unwrap_or_else(|e| panic!("{q}: {e}"));
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    // most cells of the periods that have something in common
    assert!(kept > 3 * 6 * 3 * 200, "{kept} cells from the last");
}

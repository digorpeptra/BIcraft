//! An error of DAX's is the same whichever way a cell is computed (G597): random arithmetic over
//! whole numbers, Currency, decimal numbers, dates and blanks at the edges of each type, in the
//! rows of an iterator and between aggregations, answered by the general evaluator without the
//! storage engine (the reference), with it, by blocks and one cell after the other, by a visual,
//! and by the row-by-row evaluator behind the visuals. Either every way gives the same error, or
//! every way gives the same number.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use super::batch::own_types;
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

const TOO_LARGE: &str = "the result of a Currency operation is too large or too small";
const BY_ZERO: &str = "division by zero";
const CHART: &str = "clusteredColumnChart";

pub(super) fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

pub(super) fn session(columns: &[(&str, &str)]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Errors"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
    );
    for (name, ty) in columns {
        run(
            &mut s,
            "column.add",
            json!({"table": "T", "name": name, "data_type": ty}),
        );
    }
    s
}

/// A report whose page `Main` holds a visual of type `kind` of `T[G]` and each measure `M0`, `M1`…:
/// a table shows its total, a chart no other cell than its rows'.
pub(super) fn visuals(s: &mut Session, kind: &str, measures: &[String]) -> Vec<Value> {
    for (i, m) in measures.iter().enumerate() {
        run(
            s,
            "measure.add",
            json!({"table": "T", "name": format!("M{i}"), "expression": m}),
        );
    }
    run(s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    run(s, "page.rename", json!({"page": page, "display_name": "Main"}));
    (0..measures.len())
        .map(|i| {
            let (group, value) = match kind {
                "tableEx" => ("Values", "Values"),
                _ => ("Category", "Y"),
            };
            let fields = json!([{"role": group, "field": "T[G]"},
                                {"role": value, "field": format!("[M{i}]")}]);
            let p = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300,
                           "height": 200, "fields": fields});
            run(s, "visual.add", p)["visual"].clone()
        })
        .collect()
}

pub(super) fn inject(s: &Session, columns: Vec<(&str, Vec<CellValue>)>) {
    let rows = columns.first().map_or(0, |c| c.1.len());
    let columns = columns
        .into_iter()
        .map(|(n, v)| (n.to_string(), ColData::from_stored(v).unwrap()))
        .collect();
    super::super::inject_table(s, "T", rows, columns);
}

/// The table `T` of a seed.
pub(super) fn seeded(seed: u64) -> Session {
    let mut r = Rng(seed);
    let s = session(COLUMNS);
    for _ in 0..12 {
        measure(&mut r);
    }
    inject(&s, rows(&mut r).0);
    s
}

/// The data of a visual, by the row-by-row evaluator where it can (`by_row`).
pub(super) fn shown(s: &mut Session, visual: &Value, by_row: bool) -> Value {
    run(s, "dax.clear_cache", json!({}));
    super::super::set_row_by_row_first(by_row);
    let p = json!({"page": "Main", "visual": visual, "limit": 1000});
    let d = super::query::without_time_budget(|| s.execute("visual.rows", &p));
    super::super::set_row_by_row_first(false);
    d.unwrap()["data"].clone()
}

/// The four measures of G597: DAX's error, which the visual names with its measure instead of the
/// number, count or blank it showed.
#[test]
fn a_visual_shows_the_error_dax_gives() {
    let mut s = session(&[("G", "int64"), ("Qty", "int64"), ("Amount", "decimal")]);
    let measures = [
        ("SUMX(T, T[Qty] * T[Amount] * 1E30)", TOO_LARGE, "too_large"),
        ("COUNTX(T, T[Qty] * T[Amount] * 1E30)", TOO_LARGE, "too_large"),
        ("SUM(T[Amount]) * 1E30", TOO_LARGE, "too_large"),
        ("SUM(T[Amount]) / 0", BY_ZERO, "by_zero"),
    ];
    let of = visuals(&mut s, CHART, &measures.map(|m| m.0.to_string()));
    inject(
        &s,
        vec![
            ("G", vec![CellValue::Int(1), CellValue::Int(2)]),
            ("Qty", vec![CellValue::Int(2000); 2]),
            (
                "Amount",
                vec![
                    CellValue::Decimal(20_000),
                    CellValue::Decimal(900_000_000_000_000_000),
                ],
            ),
        ],
    );
    for (i, ((dax, why, cause), v)) in measures.iter().zip(&of).enumerate() {
        for by_row in [false, true] {
            let d = shown(&mut s, v, by_row);
            assert_eq!(d["status"], "error", "{dax}, row by row {by_row}: {d}");
            assert_eq!(d["reason"], format!("the measure [M{i}] fails: {why}"));
            let e = &d["error"];
            assert_eq!(
                (&e["kind"], &e["name"]),
                (&json!("measure"), &json!(format!("M{i}")))
            );
            assert_eq!((&e["why"], &e["cause"]), (&json!(why), &json!(cause)));
            assert!(d.get("rows").is_none(), "{d}");
        }
        let e = evaluate(&mut s, &format!("EVALUATE ROW(\"v\", {dax})"), true).unwrap_err();
        assert_eq!(&e, why, "{dax}");
    }
}

/// Two Currency columns multiplied are a decimal number, past what a Currency holds too; a whole number or a
/// decimal one times a Currency is a Currency, whose total may pass what one holds though each row fits: it is the exact
/// amount, and the visual says so (docs/formats/dax-functions.md, "Past the largest amount"; G820).
#[test]
fn a_product_past_a_currency_is_its_exact_total() {
    let mut s = session(&[("G", "int64"), ("W", "int64"), ("C", "decimal"), ("R", "double")]);
    let cases: [(&str, Result<f64, &str>); 11] = [
        ("SUMX(T, T[C] * T[C])", Ok(4e24)),
        ("SUMX(T, T[C] * T[C] * T[W])", Ok(2e27)),
        ("AVERAGEX(T, T[C] * T[C])", Ok(1e24)),
        ("PRODUCTX(T, T[C])", Ok(1e48)),
        ("SUMX(T, CONVERT(T[C], DOUBLE) * T[W])", Ok(2e15)),
        ("SUMX(T, T[C] / T[C])", Ok(4.0)),
        ("SUM(T[C]) * SUM(T[C])", Ok(1.6e25)),
        ("SUMX(T, T[W] * T[C])", Ok(2e15)),
        ("SUMX(T, T[R] * T[C])", Ok(2.002e15)),
        ("SUMX(T, T[W] * CURRENCY(T[C]) * 1E30)", Err(TOO_LARGE)),
        // (the average fits where the total does not)
        ("AVERAGEX(T, T[W] * T[C])", Ok(5e14)),
    ];
    let of = visuals(&mut s, CHART, &cases.map(|c| c.0.to_string()));
    // a row of T[W] * T[C] is 5 * 10^14, a Currency; four of them are past one
    inject(
        &s,
        vec![
            ("G", vec![CellValue::Int(1); 4]),
            ("W", vec![CellValue::Int(500); 4]),
            ("C", vec![CellValue::Decimal(10_000_000_000_000_000); 4]),
            ("R", vec![CellValue::Real(500.5); 4]),
        ],
    );
    for (i, ((dax, want), v)) in cases.iter().zip(&of).enumerate() {
        let want: Answer = match want {
            Ok(x) => Ok(vec![(1, Some(*x))]),
            Err(e) => Err(e.to_string()),
        };
        let q = format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}])");
        for storage in [false, true] {
            let got = answer(&mut s, &q, storage);
            assert!(
                agree(&want, &got, true),
                "{dax}, storage engine {storage}: {got:?}"
            );
        }
        for by_row in [false, true] {
            let got = seen(&shown(&mut s, v, by_row)).unwrap();
            assert!(agree(&want, &got, true), "{dax}, row by row {by_row}: {got:?}");
        }
    }
}

/// An error in a branch not taken, or in the rows a filter leaves out, is none.
#[test]
fn an_error_nothing_reads_is_not_shown() {
    let mut s = session(&[("G", "int64"), ("C", "decimal")]);
    let of = visuals(
        &mut s,
        CHART,
        &[
            "IF(COUNT(T[C]) > 5, SUMX(T, T[C] * 2000), 7)".into(),
            "IF(SUM(T[C]) = 0, 1, SUM(T[C]) / SUM(T[C]))".into(),
            "IFERROR(SUM(T[C]) * 1E30, -1)".into(),
        ],
    );
    let most = CellValue::Decimal(i64::MAX);
    inject(
        &s,
        vec![
            ("G", vec![CellValue::Int(1), CellValue::Int(2)]),
            ("C", vec![most, CellValue::Decimal(0)]),
        ],
    );
    for (v, want) in of.iter().zip([[7.0, 7.0], [1.0, 1.0], [-1.0, 0.0]]) {
        for by_row in [false, true] {
            let d = shown(&mut s, v, by_row);
            assert_eq!(d["status"], "ok", "{d}");
            let got: Vec<f64> = d["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|r| r[1].as_f64())
                .collect();
            assert_eq!(got, want, "row by row {by_row}");
        }
    }
}

/// A table and a matrix of `T[G]` and the measure `dax`, each group an amount of nearly the largest.
fn totalled(dax: &str) -> (Session, [Value; 2]) {
    let mut s = session(&[("G", "int64"), ("C", "decimal")]);
    let table = visuals(&mut s, "tableEx", &[dax.to_string()]).remove(0);
    let matrix = json!({"page": "Main", "visual_type": "pivotTable", "x": 0, "y": 0, "width": 300,
        "height": 200, "fields": [{"role": "Rows", "field": "T[G]"}, {"role": "Values", "field": "[M0]"}]});
    let matrix = run(&mut s, "visual.add", matrix)["visual"].clone();
    (s, [table, matrix])
}

fn two_groups(s: &Session) {
    inject(
        s,
        vec![
            ("G", vec![CellValue::Int(1), CellValue::Int(2)]),
            ("C", vec![CellValue::Decimal(i64::MAX - 5); 2]),
        ],
    );
}

fn without_totals(s: &mut Session, visuals: &[Value; 2]) {
    for (v, (object, property)) in visuals
        .iter()
        .zip([("total", "totals"), ("subTotals", "rowSubtotals")])
    {
        let set = json!({"page": "Main", "visual": v,
            "objects": [{"object": object, "property": property, "value": false}]});
        run(s, "visual.format", set);
    }
    two_groups(s);
}

/// A total DAX gives an error for is the error of the visual that shows it, not the rows' sum.
#[test]
fn a_total_in_error_is_not_the_sum_of_the_rows() {
    let (mut s, both) = totalled("IF(HASONEVALUE(T[G]), SUM(T[C]), SUM(T[C]) / 0)");
    two_groups(&s);
    for v in &both {
        let d = shown(&mut s, v, false);
        assert_eq!(
            (&d["status"], &d["error"]["why"]),
            (&json!("error"), &json!(BY_ZERO)),
            "{d}"
        );
    }
    // without its total, the rows are
    without_totals(&mut s, &both);
    for v in &both {
        let d = shown(&mut s, v, false);
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(d["rows"].as_array().map(Vec::len), Some(2), "{d}");
    }
}

/// A total past a Currency, of rows that are not, is the true one, and the data names its measure once.
#[test]
fn a_total_past_a_currency_is_the_true_one_and_is_said() {
    let (mut s, both) = totalled("SUM(T[C])");
    two_groups(&s);
    let total = (i64::MAX - 5) as f64 * 2.0 / 10_000.0;
    for (v, at) in both.iter().zip(["/totals/1", "/subtotals/0/data/0/1"]) {
        let d = shown(&mut s, v, false);
        assert_eq!(d.pointer(at).and_then(Value::as_f64), Some(total), "{d}");
        assert_eq!(d["past_currency"], json!(["M0"]), "{d}");
        let said = d["warnings"].as_array().map_or(&[][..], Vec::as_slice);
        assert!(
            said.len() == 1 && said[0].as_str().is_some_and(|w| w.starts_with("M0: Past")),
            "{d}"
        );
    }
}

/// The standard deviation of a Currency column is one where their sum is past a Currency.
#[test]
fn a_deviation_does_not_need_its_sum_to_fit() {
    let mut s = session(&[("G", "int64"), ("C", "decimal")]);
    let near = |n: i64| CellValue::Decimal(8_000_000_000_000_000_000 + n * 100_000_000_000_000_000);
    inject(
        &s,
        vec![
            ("G", vec![CellValue::Int(1), CellValue::Int(2)]),
            ("C", vec![near(-1), near(1)]),
        ],
    );
    for storage in [false, true] {
        let out = evaluate(&mut s, "EVALUATE ROW(\"v\", STDEV.P(T[C]))", storage).unwrap();
        assert_eq!(out["results"][0]["rows"][0]["[v]"].as_f64(), Some(1e13), "{out}");
    }
}

/// `IFERROR` catches what DAX calls an error, not a failure to read the data.
#[test]
fn iferror_catches_no_failure_of_the_data() {
    let mut s = session(&[("G", "int64"), ("C", "decimal")]);
    inject(
        &s,
        vec![("G", vec![CellValue::Int(1)]), ("C", vec![CellValue::Decimal(1)])],
    );
    let q = "EVALUATE ROW(\"v\", IFERROR(COUNTROWS(FILTER(GENERATESERIES(1, 200000), [Value] > 0)), -1))";
    run(&mut s, "dax.memory", json!({"query_budget": 100_000}));
    let e = evaluate(&mut s, q, false).unwrap_err();
    assert!(e.contains("memory"), "{e}");
}

// ---------------------------------------------------------------------------------------------
// the random comparison
// ---------------------------------------------------------------------------------------------

/// The columns: `G` groups; `W` whole, `C` Currency, `R` decimal and `D` a date, at the edges of
/// their type; `S` and `P` a small whole number and a small Currency; `N` mostly blank.
const COLUMNS: &[(&str, &str)] = &[
    ("G", "int64"),
    ("W", "int64"),
    ("C", "decimal"),
    ("R", "double"),
    ("D", "dateTime"),
    ("S", "int64"),
    ("P", "decimal"),
    ("N", "decimal"),
];

fn rows(r: &mut Rng) -> (Vec<(&'static str, Vec<CellValue>)>, bool) {
    let n = 1 + r.below(30);
    let blanks = *r.pick(&[0, 0, 20, 60]);
    // (edges in every row leave few values that are no error)
    let wild = *r.pick(&[0, 5, 30, 100]);
    let mut columns: Vec<(&'static str, Vec<CellValue>)> =
        COLUMNS.iter().map(|c| (c.0, Vec::new())).collect();
    for _ in 0..n {
        for (name, values) in &mut columns {
            let edge = r.chance(wild);
            let blank = *name != "G" && r.chance(if *name == "N" { 80 } else { blanks });
            values.push(match *name {
                _ if blank => CellValue::Null,
                "G" => CellValue::Int(r.below(4) as i64),
                "W" if edge => CellValue::Int(*r.pick(&[
                    i64::MAX,
                    i64::MIN,
                    i64::MIN + 1,
                    (1 << 53) + 1,
                    -(1 << 53) - 1,
                    922_337_203_685_477,
                    922_337_203_685_478,
                    0,
                ])),
                "C" if edge => CellValue::Decimal(*r.pick(&[
                    i64::MAX,
                    i64::MAX - 1,
                    i64::MIN,
                    i64::MIN + 1,
                    (1 << 53) + 1,
                    -(1 << 52) - 1,
                    (1 << 51) + 1,
                    4_611_686_018_427_387_904,
                    0,
                    1,
                ])),
                "R" if edge => {
                    CellValue::Real(*r.pick(&[1e15, -1e15, 922_337_203_685_477.5, 1e19, 0.0, -0.0, 1e-5]))
                }
                "D" if edge => CellValue::DateTime(*r.pick(&[0.0, -1.0, 2_958_465.0, 1.0])),
                "W" | "S" => CellValue::Int(r.below(7) as i64 - 2),
                "R" => CellValue::Real((r.below(33) as f64 - 8.0) / 4.0),
                "D" => CellValue::DateTime(45_000.0 + r.below(400) as f64),
                _ => CellValue::Decimal(r.below(60_001) as i64 - 20_000),
            });
        }
    }
    (columns, wild == 0)
}

/// Three times in four one of Currency, which has errors.
fn column(r: &mut Rng) -> &'static str {
    r.pick::<&str>(&["T[C]", "T[C]", "T[P]", "T[N]", "T[W]", "T[R]", "T[S]", "T[D]"])
}

fn constant(r: &mut Rng) -> &'static str {
    r.pick::<&str>(&[
        "0",
        "1",
        "2",
        "2000",
        "0.5",
        "1.0",
        "3.75",
        "(-1)",
        "922337203685477",
        "922337203685478",
        "9007199254740993",
    ])
}

/// An expression of `atom`s, by every operator.
fn number(r: &mut Rng, depth: u32, atom: &dyn Fn(&mut Rng) -> String) -> String {
    if depth == 0 || r.chance(15) {
        return match r.chance(25) {
            true => constant(r).to_string(),
            false => atom(r),
        };
    }
    let a = number(r, depth - 1, atom);
    let b = number(r, depth - 1, atom);
    match r.below(18) {
        0..=2 => format!("({a} + {b})"),
        3..=5 => format!("({a} - {b})"),
        6..=8 => format!("({a} * {b})"),
        9..=11 => format!("({a} / {b})"),
        12 => format!("DIVIDE({a}, {b})"),
        13 => format!("(- {a})"),
        // (branches of one type: G656)
        14 => format!("IF({a} > {b}, {a}, (- {a}))"),
        // (a whole number in place of a blank is of the first one's type)
        15 if r.below(2) == 0 => format!("COALESCE({a}, 2)"),
        15 => format!("COALESCE({a}, (- {a}))"),
        // (a type taken before the operation around it)
        16 => format!("({a} * CONVERT({b}, DOUBLE))"),
        _ => format!("({a} * CURRENCY({b}))"),
    }
}

fn measure(r: &mut Rng) -> String {
    number(r, r.0 as u32 % 3, &|r| match r.below(10) {
        0..=5 => {
            let f = *r.pick(&[
                "SUM", "SUM", "AVERAGE", "MIN", "MAX", "COUNT", "MEDIAN", "STDEV.P",
            ]);
            // (the deviation of a Currency, rounded, may fall on either side of a half)
            let c = if f == "STDEV.P" { "T[R]" } else { column(r) };
            format!("{f}({c})")
        }
        _ => {
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "PRODUCTX"]);
            let depth = 1 + r.below(2) as u32;
            format!("{f}(T, {})", number(r, depth, &|r| column(r).to_string()))
        }
    })
}

/// What a measure gives: per group, or in all.
type Answer = Result<Vec<(i64, Option<f64>)>, String>;

/// The rows of a query of `G` and `v`, those without a value left out as a visual does.
fn answer(s: &mut Session, q: &str, storage: bool) -> Answer {
    let out = evaluate(s, q, storage)?;
    let rows = out["results"][0]["rows"].as_array().cloned().unwrap_or_default();
    Ok(rows
        .iter()
        .map(|r| (r["T[G]"].as_i64().unwrap_or(-1), r["[v]"].as_f64()))
        .filter(|r| r.1.is_some())
        .collect())
}

/// The rows of a visual (`None`: BIcraft does not evaluate it).
fn seen(d: &Value) -> Option<Answer> {
    Some(match d["status"].as_str()? {
        "ok" => {
            let rows = d["rows"].as_array().cloned().unwrap_or_default();
            // (a number that is not finite has no value in the JSON)
            let mut rows: Vec<(i64, Option<f64>)> = rows
                .iter()
                .map(|r| (r[0].as_i64().unwrap_or(-1), r[1].as_f64()))
                .filter(|r| r.1.is_some())
                .collect();
            rows.sort_by_key(|r| r.0);
            Ok(rows)
        }
        "error" => Err(d["error"]["why"].as_str()?.to_string()),
        _ => return None,
    })
}

/// Whether two answers agree: the same error, or no error; and the same `numbers`, up to the digits
/// a sum of doubles in another order loses.
fn agree(a: &Answer, b: &Answer, numbers: bool) -> bool {
    match (a, b) {
        (Ok(_), Ok(_)) if !numbers => true,
        (Ok(a), Ok(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|((g, x), (h, y))| {
                    let (x, y) = (x.unwrap_or(0.0), y.unwrap_or(0.0));
                    g == h && (x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0))
                })
        }
        (Err(a), Err(b)) => a == b,
        _ => false,
    }
}

/// The cells the random comparison found computed by other rules on one way or another.
#[test]
fn a_type_is_its_expressions_whatever_the_row_holds() {
    let mut s = session(COLUMNS);
    let cases: [(&str, Result<f64, &str>); 6] = [
        // a blank Currency is a Currency: 0 less it too, divided by 0
        ("SUMX(T, (0 - T[C]) / T[C])", Err(BY_ZERO)),
        // and in a column of blanks
        (
            "SUMX(T, (922337203685477 + T[N]) + T[S])",
            Ok(2_767_011_611_056_435.0),
        ),
        // a decimal number without a fraction, past what a Currency holds
        (
            "(9007199254740993 + STDEV.P(T[R])) - MAX(T[P])",
            Ok(9_007_199_254_740_990.0),
        ),
        // the average of whole numbers is decimal, a count is whole
        ("MEDIAN(T[P]) + AVERAGEX(T, 0 - T[S])", Ok(2.5 - 4.0 / 3.0)),
        ("(COUNTX(T, 3.75 * T[S]) - MAX(T[P])) / 4000", Ok(0.0001)),
        // half a unit goes away from 0
        ("MEDIAN(T[C])", Ok(3.8379)),
    ];
    let of = visuals(&mut s, CHART, &cases.map(|c| c.0.to_string()));
    let blank = vec![CellValue::Null; 3];
    let currency = |v: [i64; 3]| v.map(CellValue::Decimal).to_vec();
    let mut c = currency([38_378, 0, 38_379]);
    c[1] = CellValue::Null;
    let columns = vec![
        ("G", vec![CellValue::Int(1); 3]),
        ("W", blank.clone()),
        ("C", c),
        ("R", blank.clone()),
        ("D", blank.clone()),
        ("S", [1, 1, 2].map(CellValue::Int).to_vec()),
        ("P", currency([15_000, 25_000, 25_000])),
        ("N", blank),
    ];
    inject(&s, columns);
    for (i, ((dax, want), v)) in cases.iter().zip(&of).enumerate() {
        let want: Answer = match want {
            Ok(x) => Ok(vec![(1, Some(*x))]),
            Err(e) => Err(e.to_string()),
        };
        let q = format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}])");
        for storage in [false, true] {
            let got = answer(&mut s, &q, storage);
            assert!(
                agree(&want, &got, true),
                "{dax}, storage engine {storage}: {got:?}"
            );
        }
        for by_row in [false, true] {
            let before = super::super::rows_answered();
            let got = seen(&shown(&mut s, v, by_row)).unwrap();
            assert!(agree(&want, &got, true), "{dax}, row by row {by_row}: {got:?}");
            assert_eq!(super::super::rows_answered() > before, by_row, "{dax}");
        }
    }
}

/// A Currency past the largest is the same in a visual as in a query, the true amount or an error, never a visual without a
/// row (G873), whatever it is multiplied by: a blank, 0, a small and a large number.
#[test]
fn a_currency_too_large_is_the_same_in_a_visual_and_a_query() {
    let dax = [
        "((SUM(T[N]) / 922337203685478) * (MAX(T[C]) - 922337203685478))",
        "SUMX(T, T[N] * T[C])",
        "SUM(T[C]) * 1E30",
    ];
    let mut s = session(COLUMNS);
    let of = visuals(&mut s, CHART, &dax.map(str::to_string));
    let currency = CellValue::Decimal;
    let (mut errors, mut numbers) = (0, 0);
    for n in [
        CellValue::Null,
        CellValue::Int(0),
        CellValue::Int(3),
        CellValue::Int(i64::MAX),
    ] {
        for c in [
            CellValue::Null,
            currency(-10_000),
            currency(0),
            currency(i64::MAX),
        ] {
            let blank = vec![CellValue::Null; 2];
            let columns = vec![
                ("G", vec![CellValue::Int(1), CellValue::Int(2)]),
                ("W", blank.clone()),
                ("C", vec![c.clone(), currency(i64::MAX)]),
                ("R", blank.clone()),
                ("D", blank.clone()),
                ("S", blank.clone()),
                ("P", blank),
                ("N", vec![n.clone(), CellValue::Int(1)]),
            ];
            inject(&s, columns);
            run(&mut s, "dax.clear_cache", json!({}));
            for (i, (dax, v)) in dax.iter().zip(&of).enumerate() {
                let q = format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}]) ORDER BY T[G]");
                let want = answer(&mut s, &q, false);
                match &want {
                    Ok(_) => numbers += 1,
                    Err(_) => errors += 1,
                }
                let stored = answer(&mut s, &q, true);
                assert!(
                    agree(&want, &stored, true),
                    "{dax}, {n:?}, {c:?}: {want:?} | {stored:?}"
                );
                for by_row in [false, true] {
                    let d = shown(&mut s, v, by_row);
                    let got = seen(&d);
                    assert!(
                        got.as_ref().is_some_and(|got| agree(&want, got, true)),
                        "{dax}, {n:?}, {c:?}, row by row {by_row}: {want:?} | {got:?} {d}"
                    );
                }
            }
        }
    }
    assert!(errors > 0 && numbers > 0, "{errors} errors, {numbers} numbers");
}

pub(super) fn var(name: &str, or: u64) -> u64 {
    let set = bicraft_env::var(name).ok().and_then(|v| v.parse().ok());
    set.unwrap_or(or)
}

/// The answer of the general evaluator to `q`, which asks for `dax`. What `COALESCE` gives has one type there as well: the `2` of
/// `COALESCE(T[C], 2)` is an amount, and divided by zero an error, where that evaluator leaves it a whole number (G656). The plan is
/// to have its very answer with each result left so; the answer is then that of the plan.
fn typed(s: &mut Session, dax: &str, q: &str, numbers: bool) -> Answer {
    let judged = answer(s, q, false);
    if !dax.contains("COALESCE") {
        return judged;
    }
    let as_is = {
        let _own = own_types();
        answer(s, q, true)
    };
    match agree(&judged, &as_is, numbers) {
        true => answer(s, q, true),
        false => judged,
    }
}

/// What the random comparison found, each way asked: an amount past 64 bits divided by an amount that is zero or blank, an average of
/// amounts whose sum is past 128 bits, and the number that stands in for a blank amount.
#[test]
fn an_amount_of_any_size_divided_by_zero_is_an_error_every_way() {
    let currency = CellValue::Decimal;
    let blank = || vec![CellValue::Null; 2];
    let row = |c: [CellValue; 2], p: [CellValue; 2]| {
        vec![
            ("G", vec![CellValue::Int(1); 2]),
            ("W", blank()),
            ("C", c.to_vec()),
            ("R", vec![CellValue::Real(1e19); 2]),
            ("D", blank()),
            ("S", blank()),
            ("P", p.to_vec()),
            ("N", blank()),
        ]
    };
    let dax = [
        "SUMX(T, (9007199254740993 + T[C]) / T[P])",
        "MINX(T, (9007199254740993 + T[C]) / (T[P] + T[N]))",
        "SUM(T[R]) * 10 * MAX(T[C]) / MIN(T[P])",
        "AVERAGEX(T, T[C] * T[R])",
        "AVERAGEX(T, COALESCE(T[C], 2) / T[P])",
    ];
    let mut s = session(COLUMNS);
    let of = visuals(&mut s, CHART, &dax.map(str::to_string));
    let (one, zero, most) = (currency(10_000), currency(0), currency(i64::MAX));
    let mut wrong = Vec::new();
    for (c, p, want) in [
        // (a divisor that is zero, then a blank one)
        (
            [one.clone(), one.clone()],
            [one.clone(), zero.clone()],
            [Some(BY_ZERO), Some(BY_ZERO), Some(BY_ZERO), None, Some(BY_ZERO)],
        ),
        (
            [one.clone(), one.clone()],
            [one.clone(), CellValue::Null],
            [Some(BY_ZERO), Some(BY_ZERO), None, None, Some(BY_ZERO)],
        ),
        // (the number that stands in for a blank)
        (
            [one.clone(), CellValue::Null],
            [one.clone(), zero],
            [Some(BY_ZERO), Some(BY_ZERO), Some(BY_ZERO), None, Some(BY_ZERO)],
        ),
        // (each row's product is held in 128 bits, and the sum of the two is not)
        (
            [most.clone(), most],
            [one.clone(), one],
            [None, None, Some(TOO_LARGE), Some(TOO_LARGE), None],
        ),
    ] {
        inject(&s, row(c.clone(), p.clone()));
        run(&mut s, "dax.clear_cache", json!({}));
        for (i, ((dax, want), v)) in dax.iter().zip(want).zip(&of).enumerate() {
            let q = format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}])");
            let mut ways = vec![("query", Some(answer(&mut s, &q, true)))];
            for by_row in [false, true] {
                ways.push((
                    if by_row { "by row" } else { "visual" },
                    seen(&shown(&mut s, v, by_row)),
                ));
            }
            for (way, got) in ways {
                let told = got.as_ref().map(|a| a.as_ref().err().map(String::as_str));
                if told != Some(want) {
                    wrong.push(format!("{dax}, {c:?} by {p:?}, {way}: {got:?}, not {want:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_way_gives_the_same_error_for_the_same_cell() {
    const PER_MODEL: u64 = 12;
    let cases = var("BICRAFT_FUZZ_CASES", 600);
    let start = var("BICRAFT_FUZZ_SEED", 0x0597);
    let mut failures = Vec::new();
    let (mut numbers, mut errors, mut by_rows) = (0, 0, 0);
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let mut s = session(COLUMNS);
        let measures: Vec<String> = (0..PER_MODEL).map(|_| measure(&mut r)).collect();
        let of = visuals(&mut s, CHART, &measures);
        let (data, tame) = rows(&mut r);
        inject(&s, data.clone());
        for (i, (dax, visual)) in measures.iter().zip(&of).enumerate() {
            let grouped = format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"v\", [M{i}]) ORDER BY T[G]");
            let each = format!("EVALUATE ADDCOLUMNS(VALUES(T[G]), \"v\", [M{i}]) ORDER BY T[G]");
            let total = format!("EVALUATE ROW(\"v\", [M{i}])");
            // (at the edges a sum of doubles keeps few digits, in an order of its own; dates are texts)
            let numbered = tame && !dax.contains("T[D]");
            let want = typed(&mut s, dax, &grouped, numbered);
            let all = typed(&mut s, dax, &total, numbered);
            match &want {
                Ok(_) => numbers += 1,
                Err(_) => errors += 1,
            }
            let mut check = |way: &str, want: &Answer, got: &Answer| {
                // (of several errors, the row-by-row evaluator may meet another one first)
                let both = way == "by row" && want.is_err() && got.is_err();
                if !both && !agree(want, got, numbered) {
                    failures.push(format!(
                        "seed {seed}, {dax}\n  want  {want:?}\n  {way}  {got:?}\n  {data:?}"
                    ));
                }
            };
            for way in ["cold", "warm"] {
                if way == "cold" {
                    run(&mut s, "dax.clear_cache", json!({}));
                }
                check(way, &want, &answer(&mut s, &grouped, true));
                check(way, &want, &answer(&mut s, &each, true));
                check(way, &all, &answer(&mut s, &total, true));
            }
            for by_row in [false, true] {
                let before = super::super::rows_answered();
                let d = shown(&mut s, visual, by_row);
                by_rows += super::super::rows_answered() - before;
                match seen(&d) {
                    Some(got) => check(if by_row { "by row" } else { "visual" }, &want, &got),
                    None => check("visual", &want, &Err(d["reason"].to_string())),
                }
            }
        }
        if failures.len() > 8 {
            break;
        }
    }
    println!("{numbers} numbers, {errors} errors, {by_rows} by the row-by-row evaluator");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // (each kind often enough for the comparison to mean something)
    assert!(numbers * 4 > cases && errors * 16 > cases && by_rows as u64 * 3 > cases);
}

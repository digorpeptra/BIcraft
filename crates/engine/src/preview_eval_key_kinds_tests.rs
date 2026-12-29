//! Keys of every kind (whole numbers in a row, some way apart and far apart, Currency, dates with
//! times, texts) through every way a query follows them, against the general evaluator: relationships
//! one way and both, an inactive one, many to many, `TREATAS`, `LOOKUPVALUE`, columns no relationship
//! uses, rows of a key the other table lacks and rows without one (G756).
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use bicraft_vertipaq::CellValue;
use serde_json::json;

use super::super::store::{Codes, ColData};
use super::same_tests::{EXACT, agree, apart, reference, run, text, unanswered};
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;

type Columns = Vec<(&'static str, &'static str, Vec<CellValue>)>;

/// The type of the columns of keys, and the key of a number.
type Kind = (&'static str, fn(i64) -> CellValue);

/// The kinds of keys.
const KINDS: [Kind; 7] = [
    ("int64", CellValue::Int),
    ("int64", |k| CellValue::Int(k * 30 - 5_000)),
    ("int64", |k| {
        CellValue::Int(100_000_000 + k * 1_234_577 + (k * k) % 97)
    }),
    ("int64", |k| CellValue::Int(-500_000_000 + k * 1_700_003)),
    ("decimal", |k| CellValue::Decimal(k * 1_340_003 - 7_000_000)),
    ("dateTime", |k| {
        CellValue::DateTime(43_000.0 + k as f64 * 1.37 + (k % 86_400) as f64 / 86_400.0)
    }),
    ("string", |k| text(format!("N-{}", k * 7_919 % 100_003))),
];

struct Model {
    tables: Vec<(&'static str, Columns)>,
    seg: usize,
    /// Whether the facts' key filters the other table too.
    both: bool,
    /// Whether that relationship is active.
    active: bool,
}

fn model(r: &mut Rng) -> Model {
    let (ty, of) = *r.pick(&KINDS);
    let keys = *r.pick(&[1, 5, 60, 400]);
    let rows = *r.pick(&[0, 40, 300, 1_500]);
    let (lost, blank) = (*r.pick(&[0, 5, 30]), *r.pick(&[0, 5, 30]));
    let key = |r: &mut Rng| {
        if r.chance(blank) {
            CellValue::Null
        } else if r.chance(lost) {
            of((keys + r.below(9)) as i64)
        } else {
            of(r.below(keys) as i64)
        }
    };
    let whole = |r: &mut Rng, n: u64| match r.chance(4) {
        true => CellValue::Null,
        false => CellValue::Int(r.below(n) as i64 - 3),
    };
    let label = |r: &mut Rng, of: &str, n: u64| text(format!("{of}{}", r.below(n)));
    // sorted facts are kept as runs
    let mut order: Vec<CellValue> = (0..rows).map(|_| key(r)).collect();
    if r.chance(40) {
        order.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    }
    let many = |r: &mut Rng, n: u64, f: &mut dyn FnMut(&mut Rng) -> CellValue| -> Vec<CellValue> {
        (0..n).map(|_| f(r)).collect()
    };
    let links = r.below(keys * 2 + 1);
    let listed = r.below(keys + 1);
    let tables = vec![
        (
            "F",
            vec![
                ("K", ty, order),
                ("L", ty, many(r, rows, &mut |r| key(r))),
                ("X", ty, many(r, rows, &mut |r| key(r))),
                ("Z", ty, many(r, rows, &mut |r| key(r))),
                (
                    "A",
                    "int64",
                    many(r, rows, &mut |r| CellValue::Int(r.below(5) as i64)),
                ),
                ("V", "int64", many(r, rows, &mut |r| whole(r, 900))),
            ],
        ),
        (
            "D",
            vec![
                ("K", ty, (0..keys).map(|k| of(k as i64)).collect()),
                ("G", "string", many(r, keys, &mut |r| label(r, "g", 6))),
                ("P", "int64", many(r, keys, &mut |r| whole(r, 50))),
            ],
        ),
        (
            "M",
            vec![
                ("K", ty, many(r, links, &mut |r| key(r))),
                ("G", "string", many(r, links, &mut |r| label(r, "m", 4))),
            ],
        ),
        ("U", vec![("K", ty, many(r, listed, &mut |r| key(r)))]),
        (
            "A",
            vec![
                ("K", "int64", (0..5).map(CellValue::Int).collect()),
                ("G", "string", many(r, 5, &mut |r| label(r, "a", 3))),
            ],
        ),
    ];
    Model {
        tables,
        seg: *r.pick(&[0, 50, 256]),
        both: r.chance(30),
        active: r.chance(85),
    }
}

const MEASURES: &[(&str, &str)] = &[
    ("Sum", "SUM(F[V])"),
    ("Rows", "COUNTROWS(F)"),
    ("Later", "CALCULATE([Sum], USERELATIONSHIP(F[L], D[K]))"),
    ("Later rows", "CALCULATE([Rows], USERELATIONSHIP(F[L], D[K]))"),
    ("Listed", "CALCULATE([Sum], TREATAS(VALUES(U[K]), F[X]))"),
    ("Listed also", "CALCULATE([Rows], TREATAS(VALUES(U[K]), F[K]))"),
    ("Same", "CALCULATE([Sum], TREATAS(VALUES(F[K]), F[X]))"),
    (
        "Reached",
        "CALCULATE(COUNTROWS(D), CROSSFILTER(F[K], D[K], BOTH))",
    ),
    ("Weight", "CALCULATE(SUM(D[P]), CROSSFILTER(F[K], D[K], BOTH))"),
    ("Alone", "CALCULATE([Sum], CROSSFILTER(F[K], D[K], NONE))"),
    ("Priced", "SUMX(F, F[V] * RELATED(D[P]))"),
    ("Looked up", "SUMX(F, LOOKUPVALUE(D[P], D[K], F[X]))"),
    ("Listed price", "SUMX(U, LOOKUPVALUE(D[P], D[K], U[K]))"),
    (
        "Looked up or",
        "SUMX(F, F[A] * LOOKUPVALUE(D[P], D[K], F[X], -1))",
    ),
    (
        "Looked up by two",
        "SUMX(F, LOOKUPVALUE(D[P], D[K], F[X], D[G], \"g1\"))",
    ),
    ("Labelled", "SUMX(F, LEN(LOOKUPVALUE(M[G], M[K], F[X])))"),
    (
        "Named",
        "COUNTROWS(FILTER(F, LOOKUPVALUE(D[G], D[K], F[X]) = \"g2\"))",
    ),
    (
        "Listed names",
        "CONCATENATEX(U, LOOKUPVALUE(D[G], D[K], U[K], \"none\"), \"-\", U[K])",
    ),
    ("Members", "COUNTROWS(D)"),
    ("Keys", "DISTINCTCOUNT(F[X])"),
    ("Keys met", "DISTINCTCOUNTNOBLANK(F[K])"),
    ("First", "MIN(F[X])"),
    ("Last", "MAX(F[K])"),
    ("Each", "AVERAGEX(VALUES(F[X]), [Sum])"),
    ("Kept", "CALCULATE([Sum], F[X] > MIN(D[K]))"),
];

const GROUPS: &[&str] = &["D[G]", "D[K]", "A[G]", "M[G]", "F[X]", "F[K]", "F[A]", "M[K]"];

const FILTERS: &[&str] = &[
    "TREATAS({\"g1\", \"g3\"}, D[G])",
    "TREATAS({\"a1\"}, A[G])",
    "TREATAS({\"m1\", \"m2\"}, M[G])",
    "TREATAS(VALUES(U[K]), F[X])",
    "TREATAS(VALUES(U[K]), D[K])",
    "FILTER(ALL(F[X]), F[X] >= MAX(U[K]))",
    "FILTER(ALL(D[P]), D[P] > 20)",
    "FILTER(ALL(F[A]), F[A] < 3)",
    "FILTER(VALUES(D[K]), [Rows] > 2)",
];

fn session(m: &Model) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Keys", "culture": "en-US"}));
    for (t, cols) in &m.tables {
        let source = json!({"source_type": "m", "expression": "#table({}, {})"});
        run(&mut s, "table.add", json!({"name": t, "partition": source}));
        for (c, ty, _) in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": t, "name": c, "data_type": ty}),
            );
        }
    }
    let way = if m.both { "both" } else { "single" };
    for r in [
        json!({"from": "F[K]", "to": "D[K]", "cross_filter": way, "active": m.active}),
        json!({"from": "F[L]", "to": "D[K]", "active": false}),
        json!({"from": "F[A]", "to": "A[K]"}),
        json!({"from": "F[Z]", "to": "M[K]", "from_cardinality": "many", "to_cardinality": "many",
               "cross_filter": "single"}),
    ] {
        run(&mut s, "relationship.add", r);
    }
    for (name, dax) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "F", "name": name, "expression": dax, "force": true}),
        );
    }
    let model = s.model.clone().unwrap();
    for (t, cols) in &m.tables {
        let n = cols.first().map_or(0, |c| c.2.len());
        let cols = cols
            .iter()
            .map(|(c, _, values)| {
                let stored = crate::datasrc::stored_values(&model, true, values);
                let mut col = ColData::from_stored(stored).unwrap();
                if m.seg > 0 {
                    col.codes = Codes::pack(&col, m.seg);
                }
                ((*c).to_string(), col)
            })
            .collect();
        super::super::inject_table(&s, t, n, cols);
    }
    s
}

fn some<'a>(r: &mut Rng, of: &[&'a str], n: u64) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for _ in 0..n {
        let x = *r.pick(of);
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

fn query(r: &mut Rng) -> String {
    let n = r.below(3);
    let groups = some(r, GROUPS, n);
    let names: Vec<&str> = MEASURES.iter().map(|(n, _)| *n).collect();
    let n = 1 + r.below(3);
    let items: Vec<String> = some(r, &names, n)
        .iter()
        .enumerate()
        .map(|(i, m)| format!("\"m{i}\", [{m}]"))
        .collect();
    let n = r.below(3);
    let mut all: Vec<String> = groups.iter().map(ToString::to_string).collect();
    all.extend(some(r, FILTERS, n).iter().map(ToString::to_string));
    all.extend(items);
    let all = all.join(", ");
    match r.below(6) {
        0 if !groups.is_empty() => {
            let by: Vec<String> = groups.iter().map(|g| format!("{g}, ASC")).collect();
            format!(
                "EVALUATE TOPN(7, SUMMARIZECOLUMNS({all}), [m0], DESC, {})",
                by.join(", ")
            )
        }
        _ => format!("EVALUATE SUMMARIZECOLUMNS({all})"),
    }
}

fn var(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

const PER_MODEL: u64 = 8;

/// Cold and warm, the answers of the general evaluator; far apart, the keys were read by their places.
#[test]
fn keys_of_every_kind_answer_as_the_general_evaluator() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x0756_0001);
    let mut wrong = Vec::new();
    let mut answered = 0;
    let mut errors = std::collections::BTreeMap::<String, usize>::new();
    for k in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let mut s = session(&model(&mut r));
        for i in 0..PER_MODEL {
            let q = query(&mut r);
            let reference = reference(&mut s, &q);
            // (nothing to compare with)
            if unanswered(&reference) {
                continue;
            }
            match &reference {
                Ok(_) => answered += 1,
                Err(e) => *errors.entry(e.chars().take(90).collect()).or_default() += 1,
            }
            for way in ["warm", "cold"] {
                if way == "cold" {
                    run(&mut s, "dax.clear_cache", json!({}));
                }
                let got = evaluate(&mut s, &q, true);
                if !agree(&reference, &got, false, EXACT) {
                    let (want, got) = apart(&reference, &got, EXACT);
                    wrong.push(format!(
                        "seed {seed} query {i}, {way}\n  {q}\n  want {want}\n  got  {got}"
                    ));
                    break;
                }
            }
        }
        if wrong.len() > 5 {
            break;
        }
    }
    println!("{answered} answered, errors {errors:#?}");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(answered * 10 >= cases as usize * 8, "{answered}: {errors:#?}");
}

/// Facts of 3,000 keys far apart, a list of 2,000 of them and five groups.
fn many_keys(kind: usize) -> Session {
    let (ty, of) = KINDS[kind];
    let all = |n: i64| (0..n).map(of).collect::<Vec<_>>();
    let whole = |n: i64, f: &dyn Fn(i64) -> i64| (0..n).map(|k| CellValue::Int(f(k))).collect::<Vec<_>>();
    let names = |n: i64, m: i64| (0..n).map(|k| text(format!("g{}", k % m))).collect::<Vec<_>>();
    let tables = vec![
        (
            "F",
            vec![
                ("K", ty, all(3_000)),
                ("L", ty, all(3_000)),
                ("X", ty, all(3_000)),
                ("Z", ty, all(3_000)),
                ("A", "int64", whole(3_000, &|k| k % 5)),
                ("V", "int64", whole(3_000, &|k| k)),
            ],
        ),
        (
            "D",
            vec![
                ("K", ty, all(3_000)),
                ("G", "string", names(3_000, 7)),
                ("P", "int64", whole(3_000, &|k| 2 * k)),
            ],
        ),
        ("M", vec![("K", ty, all(10)), ("G", "string", names(10, 3))]),
        ("U", vec![("K", ty, all(2_000))]),
        (
            "A",
            vec![("K", "int64", whole(5, &|k| k)), ("G", "string", names(5, 5))],
        ),
    ];
    session(&Model {
        tables,
        seg: 256,
        both: false,
        active: true,
    })
}

/// A lookup for each key of a list reads the table once at most, and `TREATAS` matches the values of a
/// list with a column's once for all the cells whose filters do not reach the list.
#[test]
fn a_list_of_keys_is_looked_up_without_reading_the_table_for_each() {
    let _evaluator = crate::preview::by_evaluator();
    for kind in [2, 4, 5, 6] {
        let mut s = many_keys(kind);
        for (q, want) in [
            ("SUMX(U, LOOKUPVALUE(D[P], D[K], U[K]))", 3_998_000),
            ("SUMX(U, LOOKUPVALUE(D[P], D[K], U[K], 1))", 3_998_000),
            (
                "SUMX(U, LOOKUPVALUE(D[P], D[K], U[K], D[G], \"g0\") * 1)",
                570_570,
            ),
        ] {
            super::lookup::made();
            let got = evaluate(&mut s, &format!("EVALUATE ROW(\"v\", {q})"), true).unwrap();
            assert_eq!(got["results"][0]["rows"][0]["[v]"], json!(want), "{kind} {q}");
            assert!(super::lookup::made().0 <= 1, "{kind} {q}");
        }
        let q = "EVALUATE SUMMARIZECOLUMNS(A[G], \"v\", CALCULATE(SUM(F[V]), TREATAS(VALUES(U[K]), F[X])))";
        super::lookup::made();
        let got = evaluate(&mut s, q, true).unwrap();
        assert_eq!(got["results"][0]["rows"].as_array().unwrap().len(), 5);
        assert_eq!(super::lookup::made(), (0, 1), "{kind}");
    }
}

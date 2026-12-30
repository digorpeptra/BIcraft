//! Sets of customers held as dictionary codes, `CALCULATE` and `RANKX` of every customer at once
//! (`preview_eval_tuples.rs`, `preview_eval_sets.rs`, `preview_eval_manyrows.rs`) against the
//! reference evaluator, over generated models: customers without a sale, sales without a
//! customer, blank keys, ties, blank and infinite amounts, names that differ by case or accent,
//! an empty fact.

use bicraft_vertipaq::CellValue;
use serde_json::json;

use super::once_tests::Rng;
use super::storage_tests::{evaluate, same};
use crate::Session;

const NAMES: [&str; 8] = ["Ana", "ana", "Éric", "eric", "Straße", "STRASSE", "ılık", "ILIK"];

const MEASURES: &[(&str, &str)] = &[
    ("CA", "SUM(Ventes[Montant])"),
    ("Qte", "SUM(Ventes[Quantite])"),
    ("Premier", "CALCULATE(MIN(Ventes[Date]), ALL(Calendrier))"),
    ("Premiere", "MIN(Ventes[Date])"),
    (
        "Premier achat",
        "CALCULATE([Premiere], ALLEXCEPT(Ventes, Ventes[ClientKey]))",
    ),
    ("Rang", "RANKX(ALL(Client[ClientKey]), [CA])"),
    (
        "Rang dense",
        "RANKX(ALL(Client[ClientKey], Client[Nom]), [Qte], , ASC, DENSE)",
    ),
];

/// A model of `clients` customers and `rows` sales.
fn sales(rng: &mut Rng, clients: u64, rows: u64, culture: &str, wild: bool) -> Session {
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    run("model.new", json!({"name": "M", "culture": culture}));
    let tables = [
        (
            "Client",
            vec![("ClientKey", "int64"), ("Nom", "string"), ("Segment", "string")],
        ),
        (
            "Calendrier",
            vec![("Date", "dateTime"), ("Annee", "int64"), ("Mois", "int64")],
        ),
        (
            "Ventes",
            vec![
                ("Date", "dateTime"),
                ("ClientKey", "int64"),
                ("Quantite", "int64"),
                ("Montant", "double"),
            ],
        ),
    ];
    for (t, cols) in &tables {
        run(
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for (c, ty) in cols {
            run("column.add", json!({"table": t, "name": c, "data_type": ty}));
        }
    }
    run(
        "relationship.add",
        json!({"from": "Ventes[Date]", "to": "Calendrier[Date]"}),
    );
    run(
        "relationship.add",
        json!({"from": "Ventes[ClientKey]", "to": "Client[ClientKey]"}),
    );
    for (n, e) in MEASURES {
        run(
            "measure.add",
            json!({"table": "Ventes", "name": n, "expression": e}),
        );
    }
    let col = |n: &str, v: Vec<CellValue>| {
        let stored = super::super::store::ColData::from_stored(v).unwrap();
        (n.to_string(), super::super::as_loaded(stored, culture))
    };
    // the keys in no order, so that codes and values differ in theirs
    let key = |k: u64| CellValue::Int(((k * 37) % (clients.max(1) * 2 + 1)) as i64);
    let names = (0..clients)
        .map(|k| match rng.below(12) {
            0 => CellValue::Null,
            n if n < 9 => CellValue::Text(format!("{}{k}", NAMES[(n - 1) as usize])),
            _ => CellValue::Text(NAMES[rng.below(8) as usize].to_string()),
        })
        .collect();
    super::super::inject_table(
        &s,
        "Client",
        clients as usize,
        vec![
            col("ClientKey", (0..clients).map(key).collect()),
            col("Nom", names),
            col(
                "Segment",
                (0..clients)
                    .map(|k| CellValue::Text(format!("S{}", k % 3)))
                    .collect(),
            ),
        ],
    );
    let days = 36u64;
    let day = |d: u64| CellValue::DateTime(45_000.0 + (d * 30) as f64);
    super::super::inject_table(
        &s,
        "Calendrier",
        days as usize,
        vec![
            col("Date", (0..days).map(day).collect()),
            col(
                "Annee",
                (0..days)
                    .map(|d| CellValue::Int(2021 + (d / 12) as i64))
                    .collect(),
            ),
            col(
                "Mois",
                (0..days).map(|d| CellValue::Int((d % 12) as i64 + 1)).collect(),
            ),
        ],
    );
    let mut v: [Vec<CellValue>; 4] = Default::default();
    for _ in 0..rows {
        v[0].push(day(rng.below(days)));
        v[1].push(match rng.below(20) {
            0 => CellValue::Null,
            1 => CellValue::Int(-1 - rng.below(3) as i64),
            _ => key(rng.below(clients.max(1))),
        });
        v[2].push(CellValue::Int(rng.below(4) as i64));
        v[3].push(match rng.below(if wild { 40 } else { 16 }) {
            0 | 1 => CellValue::Null,
            20 => CellValue::Real(f64::INFINITY),
            21 => CellValue::Real(f64::NAN),
            n => CellValue::Real(n as f64 * 12.5 - 40.0),
        });
    }
    let [a, b, c, d] = v;
    super::super::inject_table(
        &s,
        "Ventes",
        rows as usize,
        vec![
            col("Date", a),
            col("ClientKey", b),
            col("Quantite", c),
            col("Montant", d),
        ],
    );
    s
}

/// New and returning customers, over a period of the grouping `g`.
fn period_queries(g: &str) -> Vec<String> {
    [
        // new: bought in the period, never before
        "VAR d = MIN(Calendrier[Date]) VAR avant = CALCULATETABLE(VALUES(Ventes[ClientKey]), \
         ALL(Calendrier), Calendrier[Date] < d) \
         RETURN COUNTROWS(EXCEPT(VALUES(Ventes[ClientKey]), avant))",
        "VAR d = MIN(Calendrier[Date]) VAR avant = CALCULATETABLE(VALUES(Ventes[ClientKey]), \
         ALL(Calendrier), Calendrier[Date] < d) \
         RETURN CALCULATE([CA], INTERSECT(VALUES(Ventes[ClientKey]), avant))",
        "VAR d = MIN(Calendrier[Date]) RETURN COUNTROWS(FILTER(VALUES(Client[ClientKey]), [Premier] >= d))",
        "COUNTROWS(FILTER(VALUES(Ventes[ClientKey]), \
         CALCULATE(MIN(Ventes[Date]), ALL(Calendrier)) >= MIN(Calendrier[Date])))",
        "VAR d = MIN(Calendrier[Date]) VAR t = ADDCOLUMNS(VALUES(Ventes[ClientKey]), \"p\", [Premier achat]) \
         RETURN CALCULATE([CA], FILTER(t, [p] >= d))",
        "COUNTROWS(FILTER(VALUES(Client[ClientKey]), [CA] > 60))",
        "COUNTROWS(FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA], \"q\", [Qte]), [m] > 60 && [q] < 9))",
        "SUMX(FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA]), [m] > 60), [m])",
        "SUMX(FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA] * 2), [m] > 60), [CA] - [m])",
        "CALCULATE([Qte], FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA]), [m] > 60))",
    ]
    .iter()
    .map(|m| format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {m}) ORDER BY {g}"))
    .collect()
}

fn table_queries() -> Vec<String> {
    let mut out: Vec<String> = [
        // sets, against codes, computed values, another column's values and rows of a table
        "EXCEPT(VALUES(Client[ClientKey]), VALUES(Ventes[ClientKey]))",
        "INTERSECT(VALUES(Client[ClientKey]), VALUES(Ventes[ClientKey]))",
        "EXCEPT(ALL(Client[ClientKey]), DISTINCT(Client[ClientKey]))",
        "EXCEPT(ALL(Ventes[ClientKey]), {3, 5, 74, -1, 1000000})",
        "INTERSECT(ALL(Ventes[ClientKey]), {3, 5, 74, -1, BLANK(), 5, \"5\"})",
        "INTERSECT(ALL(Client[Nom]), {\"ANA\", \"éric\", \"strasse\", \"ilik\", BLANK()})",
        "EXCEPT(ALL(Client[Nom]), {\"ANA\", \"éric\", \"strasse\", \"ilik\"})",
        "EXCEPT(VALUES(Client[ClientKey]), FILTER(ALL(Client[ClientKey]), [CA] > 0))",
        "EXCEPT(VALUES(Client[ClientKey]), SELECTCOLUMNS(FILTER(Client, Client[Segment] = \"S1\"), \"k\", Client[ClientKey]))",
        "UNION(EXCEPT(VALUES(Client[ClientKey]), VALUES(Ventes[ClientKey])), VALUES(Ventes[ClientKey]))",
        "EXCEPT(VALUES(Client[ClientKey]), ALL(Client[ClientKey], Client[Nom]))",
        // added columns
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"p\", [Premier], \"a\", [Premier achat], \"m\", [CA])",
        "ADDCOLUMNS(ALL(Client[ClientKey], Client[Nom]), \"m\", [CA], \"q\", [Qte])",
        "ADDCOLUMNS(ALLNOBLANKROW(Client[ClientKey]), \"m\", [CA])",
        "ADDCOLUMNS(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA]), \"n\", [m], \"o\", [Qte])",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"n\", CALCULATE(MIN(Client[Nom])))",
        "FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"m\", [CA]), [m] > 20 && Client[ClientKey] > 50)",
        "FILTER(ADDCOLUMNS(VALUES(Client[Nom]), \"m\", [CA]), [m] > 20 || Client[Nom] = \"ana\")",
        // a column named as a measure hides it
        "FILTER(ADDCOLUMNS(VALUES(Client[ClientKey]), \"CA\", [Qte]), [CA] > 2)",
        "ADDCOLUMNS(ADDCOLUMNS(VALUES(Client[ClientKey]), \"CA\", 3), \"x\", CALCULATE([CA], ALL(Calendrier)))",
        "ADDCOLUMNS(ADDCOLUMNS(VALUES(Client[ClientKey]), \"CA\", 3), \"x\", RANKX(ALL(Client[ClientKey]), [CA]))",
        "ADDCOLUMNS(ADDCOLUMNS(VALUES(Client[ClientKey]), \"CA\", 3), \"x\", [CA])",
        "ROW(\"x\", SUMX(ADDCOLUMNS(VALUES(Client[ClientKey]), \"CA\", 3), [CA]))",
        // filters that replace, remove or keep the row's own
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], ALL(Client)))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], ALL(Ventes)))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Client[ClientKey] = 37))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Client[ClientKey] >= 37))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Client[Segment] = \"S1\"))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], ALLEXCEPT(Client, Client[ClientKey])))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], ALLEXCEPT(Client, Client[Nom])))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Ventes[ClientKey] = 37))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Calendrier[Annee] = 2022, ALL(Calendrier[Mois])))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], KEEPFILTERS(Client[ClientKey] < 40)))",
        // filters that read no row: kept beside the others, over several columns, of a period
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], KEEPFILTERS(Calendrier[Annee] = 2022)))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([Qte], KEEPFILTERS(Client[Segment] = \"S1\")))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], Ventes[Quantite] > 2 || Ventes[Montant] < 50))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], FILTER(Ventes, Ventes[Quantite] > 1)))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], FILTER(ALL(Calendrier[Date]), Calendrier[Date] < MAX(Calendrier[Date]))))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], TREATAS({2, 3}, Ventes[Quantite]), DATESYTD(Calendrier[Date])))",
        // those that read it
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], FILTER(ALL(Ventes[Quantite]), Ventes[Quantite] > MOD(Client[ClientKey], 4))))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], FILTER(ALL(Calendrier[Annee]), [Qte] > 3)))",
        // (the first and the last customer alike, not one between them)
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], FILTER(ALL(Ventes[Quantite]), Ventes[Quantite] > IF(Client[ClientKey] = 20, 4, 1))))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], VALUES(Client[ClientKey])))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA] + [Qte], FILTER(ALL(Calendrier[Date]), Calendrier[Date] < MAX(Ventes[Date]))))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA] + [Qte], FILTER(ALL(Calendrier[Date]), Calendrier[Date] < MAX(Calendrier[Date]))))",
        // ranks
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"r\", [Rang], \"d\", [Rang dense])",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"r\", RANKX(ALL(Client[ClientKey]), [Qte], , DESC, DENSE))",
        "ADDCOLUMNS(VALUES(Client[ClientKey]), \"r\", RANKX(ALL(Client), [Qte], , ASC))",
        "ADDCOLUMNS(VALUES(Client[Nom]), \"r\", [Rang])",
        "FILTER(VALUES(Client[ClientKey]), RANKX(ALL(Client[ClientKey]), [CA]) <= 10)",
        "SUMMARIZECOLUMNS(Client[ClientKey], \"r\", [Rang], \"m\", [CA])",
        "SUMMARIZECOLUMNS(Client[ClientKey], Client[Nom], \"r\", [Rang dense])",
        "SUMMARIZECOLUMNS(Client[ClientKey], Calendrier[Annee], \"r\", [Rang], \"q\", [Qte])",
        "SUMMARIZECOLUMNS(Client[ClientKey], TREATAS({\"S1\"}, Client[Segment]), \"r\", [Rang], \"d\", [Rang dense])",
        "SUMMARIZECOLUMNS(Client[ClientKey], TREATAS({2022}, Calendrier[Annee]), \"r\", [Rang])",
        "SUMMARIZECOLUMNS(Client[Nom], \"r\", [Rang])",
        // the same values read as another column's
        "ROW(\"x\", CALCULATE([CA], TREATAS(VALUES(Ventes[ClientKey]), Client[ClientKey])))",
        "ADDCOLUMNS(TREATAS(ALL(Client[ClientKey]), Ventes[ClientKey]), \"m\", [CA])",
        "ADDCOLUMNS(TREATAS(ALL(Ventes[ClientKey], Ventes[Quantite]), Ventes[Quantite], Ventes[ClientKey]), \"m\", [CA])",
    ]
    .iter()
    .map(|t| format!("EVALUATE {t}"))
    .collect();
    out.push(
        // one table's rows, read as two columns in one query
        "EVALUATE VAR t = ALL(Ventes[Quantite]) RETURN ROW(\"a\", SUMX(TREATAS(t, Ventes[Quantite]), [CA]), \
         \"b\", SUMX(TREATAS(t, Ventes[ClientKey]), [CA]))"
            .to_string(),
    );
    // the same `CALCULATE` in a measure: its filters are evaluated once the row is one
    let inline = "EVALUATE ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE(";
    let measures: Vec<String> = out
        .iter()
        .filter_map(|q| q.strip_prefix(inline)?.strip_suffix("))"))
        .map(|of| {
            format!(
                "DEFINE MEASURE Ventes[Inside] = CALCULATE({of}) \
                 EVALUATE ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", [Inside])"
            )
        })
        .collect();
    assert!(measures.len() > 10);
    out.extend(measures);
    out
}

fn check(s: &mut Session, what: &str, failures: &mut Vec<String>) {
    let queries = ["Calendrier[Annee]", "Calendrier[Mois]", "Client[Segment]"]
        .iter()
        .flat_map(|g| period_queries(g))
        .chain(table_queries());
    for q in queries {
        let want = evaluate(s, &q, false);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        // cold, then with what the first run kept
        for run in ["cold", "warm"] {
            let got = evaluate(s, &q, true);
            let equal = match (&got, &want) {
                (Ok(a), Ok(b)) => same(a, b),
                (Err(a), Err(b)) => a == b,
                _ => false,
            };
            if !equal {
                let cut = |r: &Result<serde_json::Value, String>| {
                    format!("{r:?}").chars().take(300).collect::<String>()
                };
                failures.push(format!(
                    "{what} {run}: {q}\n  got  {}\n  want {}",
                    cut(&got),
                    cut(&want)
                ));
            }
        }
    }
}

#[test]
fn sets_of_customers_are_those_of_the_reference() {
    let mut failures = Vec::new();
    let mut rng = Rng(0x00C0_FFEE);
    for (clients, rows, culture, wild) in [
        (150, 700, "en-US", false),
        (150, 700, "tr-TR", true),
        (90, 60, "de-DE", false),
        (200, 0, "fr-FR", false),
        (20, 80, "en-US", true),
    ] {
        let mut s = sales(&mut rng, clients, rows, culture, wild);
        check(
            &mut s,
            &format!("{clients} customers, {rows} sales, {culture}"),
            &mut failures,
        );
    }
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The rows are built only when something reads them: a set counted, filtered and used as a
/// filter stays codes.
#[test]
fn values_held_as_codes_read_as_rows() {
    use super::super::store::ColData;
    use super::V;
    use super::tuples::Tuples;
    let d = ColData::from_stored(vec![
        CellValue::Text("b".into()),
        CellValue::Null,
        CellValue::Text("a".into()),
    ])
    .unwrap();
    let codes: Vec<u32> = (0..3).map(|r| d.codes.get(r).unwrap()).collect();
    let t = Tuples::of_codes(7, std::sync::Arc::new(d), codes).with(vec![vec![
        V::Num(1.0),
        V::Num(2.0),
        V::Num(3.0),
    ]]);
    let part = t.subset(&[2, 0]);
    let shown = |t: &Tuples| format!("{:?}", t.to_vec());
    assert_eq!(
        part.row(0).map(|r| format!("{r:?}")),
        part.first().map(|r| format!("{r:?}"))
    );
    let rows: Tuples = t.to_vec().into();
    assert_eq!(shown(&part), shown(&rows.subset(&[2, 0])));
    assert_eq!(
        shown(&t.with(vec![vec![V::Blank; 3]])),
        shown(&rows.with(vec![vec![V::Blank; 3]]))
    );
    assert!(t.codes_of(0, 7).is_some() && t.codes_of(0, 8).is_none() && t.codes_of(1, 7).is_none());
}

/// A `CALCULATE` for each customer is one scan for all of them when its filters read no row: a
/// customer at a time, each would be its own.
#[test]
fn a_calculate_whose_filters_read_no_row_is_one_scan_for_every_customer() {
    let _evaluator = crate::preview::by_evaluator();
    let mut rng = Rng(7);
    let mut s = sales(&mut rng, 150, 700, "en-US", false);
    let mut scans = |filters: &str| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let q = format!("EVALUATE ADDCOLUMNS(VALUES(Client[ClientKey]), \"x\", CALCULATE([CA], {filters}))");
        let r = super::query::without_time_budget(|| {
            s.execute("dax.evaluate", &json!({"query": q, "detail": true}))
        });
        r.unwrap()["detail"]["requests"].as_array().map_or(0, Vec::len)
    };
    for filters in [
        "KEEPFILTERS(Calendrier[Annee] = 2022)",
        "Ventes[Quantite] > 2 || Ventes[Montant] < 50",
        "FILTER(Ventes, Ventes[Quantite] > 1)",
        "FILTER(ALL(Calendrier[Date]), Calendrier[Date] < MAX(Calendrier[Date]))",
        "SAMEPERIODLASTYEAR(Calendrier[Date])",
    ] {
        let n = scans(filters);
        assert!((1..20).contains(&n), "{filters}: {n} requests");
    }
}

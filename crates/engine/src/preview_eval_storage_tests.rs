//! The storage engine's micro-bench and exactness tests (`docs/dev/engine.md`, "Micro-benches"): the star
//! schema of the engine bench (`xtask/src/engine_bench.rs`, same generator) built in memory,
//! columns put straight into the preview cache (no file, no CSV, no Desktop), and the bench's
//! queries plus edge cases run with the storage engine and with the reference evaluator (the
//! per-cell path, [`super::set_storage_engine`] off), which must agree.
//!
//! - `cargo test -p bicraft-engine storage_` : exactness at 3 k rows (clean and dirty data);
//! - `cargo test --release -p bicraft-engine storage_micro -- --ignored --nocapture` : time per
//!   query (first run, comparable cold: `dax.clear_cache` before each run, warm) and rows per second at `BICRAFT_MICRO_ROWS` rows (default 1 M), storage engine on, and
//!   off up to `BICRAFT_MICRO_REF_ROWS` (default 100 k); `BICRAFT_SCAN_THREADS` sets the threads,
//!   `BICRAFT_MICRO_ONLY=Q05,Q13` runs some of the queries, `BICRAFT_MICRO_QUERY` others (`;;`
//!   between queries).

use std::time::{Duration, Instant};

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::ColData;
use crate::Session;

const PRODUCTS: u64 = 1_000;
const STORES: u64 = 200;
const CATEGORIES: u64 = 10;
const SUBCATEGORIES: u64 = 50;
const REGIONS: u64 = 8;
const FIRST_YEAR: i64 = 2021;
const YEARS: i64 = 5;
/// Serial of 2021-01-01.
const DAY0: f64 = 44_197.0;

const MEASURES: &[(&str, &str)] = &[
    ("CA", "SUM(Ventes[Montant])"),
    ("Qte", "SUM(Ventes[Quantite])"),
    ("Nb clients", "DISTINCTCOUNT(Ventes[ClientKey])"),
    ("CA YTD", "TOTALYTD([CA], Calendrier[Date])"),
    ("CA N-1", "CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date]))"),
    ("CA Var N-1", "DIVIDE([CA] - [CA N-1], [CA N-1])"),
    ("Part CA", "DIVIDE([CA], CALCULATE([CA], ALL(Produit)))"),
    (
        "Rang produit",
        "IF(HASONEVALUE(Produit[Produit]), RANKX(ALL(Produit[Produit]), [CA]))",
    ),
];

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days() -> i64 {
    (FIRST_YEAR..FIRST_YEAR + YEARS)
        .map(|y| if is_leap(y) { 366 } else { 365 })
        .sum()
}

fn price_cents(p: u64) -> u64 {
    500 + splitmix(p ^ 0xC0FFEE) % 50_000
}

fn text(s: String) -> CellValue {
    CellValue::Text(s)
}

fn int(n: u64) -> CellValue {
    CellValue::Int(n as i64)
}

fn col(values: Vec<CellValue>) -> ColData {
    ColData::from_stored(values).unwrap()
}

/// The bench's star schema with `rows` sales; `dirty`: some sales with an unknown product, a
/// blank amount, customer or quantity.
/// The sales columns are kept compressed (`packed`, as a stored model's are) or in memory.
pub(super) fn star_with(rows: u64, dirty: bool, packed: bool) -> Session {
    star_opts(
        rows,
        dirty,
        packed,
        bicraft_env::var("BICRAFT_MICRO_SORT").is_ok(),
    )
}

/// [`star_with`], the sales of each million rows sorted by quantity then store when `sorted`.
pub(super) fn star_opts(rows: u64, dirty: bool, packed: bool, sorted: bool) -> Session {
    star_products(rows, PRODUCTS, dirty, packed, sorted)
}

/// [`star_opts`] with `products` products.
fn star_products(rows: u64, products: u64, dirty: bool, packed: bool, sorted: bool) -> Session {
    let fact = |c: ColData| -> ColData {
        if packed {
            ColData {
                // sorted as VertiPaq sorts, encoded as it encodes: segments of a million rows,
                // value encoding for many distinct numbers only
                codes: if sorted {
                    super::super::store::Codes::pack_with(&c, 1 << 20, 10_000)
                } else {
                    super::super::store::Codes::pack(&c, 65_536)
                },
                ..c
            }
        } else {
            c
        }
    };
    let mut s = Session::new();
    let mut steps: Vec<(&str, Value)> = vec![("model.new", json!({"name": "Bench", "culture": "en-US"}))];
    let tables: [(&str, &[(&str, &str)]); 4] = [
        (
            "Produit",
            &[
                ("ProduitKey", "int64"),
                ("Produit", "string"),
                ("Categorie", "string"),
                ("SousCategorie", "string"),
                ("PrixCatalogue", "decimal"),
            ],
        ),
        (
            "Magasin",
            &[
                ("MagasinKey", "int64"),
                ("Magasin", "string"),
                ("Region", "string"),
            ],
        ),
        (
            "Calendrier",
            &[
                ("Date", "dateTime"),
                ("Annee", "int64"),
                ("MoisNum", "int64"),
                ("AnneeMois", "int64"),
            ],
        ),
        (
            "Ventes",
            &[
                ("Date", "dateTime"),
                ("ProduitKey", "int64"),
                ("MagasinKey", "int64"),
                ("ClientKey", "int64"),
                ("Quantite", "int64"),
                ("Montant", "decimal"),
            ],
        ),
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
    steps.push((
        "table.set",
        json!({"name": "Calendrier", "data_category": "Time", "key_column": "Date"}),
    ));
    for (from, to) in [
        ("Ventes[Date]", "Calendrier[Date]"),
        ("Ventes[ProduitKey]", "Produit[ProduitKey]"),
        ("Ventes[MagasinKey]", "Magasin[MagasinKey]"),
    ] {
        steps.push(("relationship.add", json!({"from": from, "to": to})));
    }
    for (name, dax) in MEASURES {
        steps.push((
            "measure.add",
            json!({"table": "Ventes", "name": name, "expression": dax}),
        ));
    }
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }

    let mut p: [Vec<CellValue>; 5] = Default::default();
    for k in 1..=products {
        let sub = 1 + splitmix(k ^ 0xAB) % SUBCATEGORIES;
        let cat = 1 + (sub - 1) % CATEGORIES;
        p[0].push(int(k));
        p[1].push(text(format!("P{k:04}")));
        p[2].push(text(format!("Cat{cat:02}")));
        p[3].push(text(format!("Sous{sub:02}")));
        p[4].push(CellValue::Decimal(price_cents(k) as i64 * 100));
    }
    let [a, b, c, d, e] = p;
    super::super::inject_table(
        &s,
        "Produit",
        products as usize,
        vec![
            ("ProduitKey".into(), col(a)),
            ("Produit".into(), col(b)),
            ("Categorie".into(), col(c)),
            ("SousCategorie".into(), col(d)),
            ("PrixCatalogue".into(), col(e)),
        ],
    );
    let mut m: [Vec<CellValue>; 3] = Default::default();
    for k in 1..=STORES {
        let region = 1 + splitmix(k ^ 0x5EED) % REGIONS;
        m[0].push(int(k));
        m[1].push(text(format!("M{k:03}")));
        m[2].push(text(format!("Region{region}")));
    }
    let [a, b, c] = m;
    super::super::inject_table(
        &s,
        "Magasin",
        STORES as usize,
        vec![
            ("MagasinKey".into(), col(a)),
            ("Magasin".into(), col(b)),
            ("Region".into(), col(c)),
        ],
    );
    let n_days = days();
    let mut cal: [Vec<CellValue>; 4] = Default::default();
    for d in 0..n_days {
        let (y, mo, _) = super::ymd(DAY0 as i64 + d);
        cal[0].push(CellValue::DateTime(DAY0 + d as f64));
        cal[1].push(CellValue::Int(y));
        cal[2].push(CellValue::Int(mo));
        cal[3].push(CellValue::Int(y * 100 + mo));
    }
    let [a, b, c, d] = cal;
    super::super::inject_table(
        &s,
        "Calendrier",
        n_days as usize,
        vec![
            ("Date".into(), col(a)),
            ("Annee".into(), col(b)),
            ("MoisNum".into(), col(c)),
            ("AnneeMois".into(), col(d)),
        ],
    );
    let customers = (rows / 10).max(1);
    let mut v: [Vec<CellValue>; 6] = Default::default();
    for k in 1..=rows {
        let r = splitmix(k);
        let r2 = splitmix(r);
        let day = r % n_days as u64;
        let mut product = 1 + (r >> 20) % products;
        let store = 1 + (r >> 40) % STORES;
        let customer = 1 + r2 % customers;
        let qty = 1 + (r2 >> 40) % 10;
        let discount = (r2 >> 50) % 31;
        let amount = qty * price_cents(product) * (100 - discount) / 100;
        let mut amount = CellValue::Decimal(amount as i64 * 100);
        let mut customer = int(customer);
        let mut quantity = int(qty);
        if dirty {
            match k % 97 {
                0 => product = 5_000 + k % 3,
                1 => amount = CellValue::Null,
                2 => customer = CellValue::Null,
                3 => quantity = CellValue::Null,
                _ => {}
            }
        }
        v[0].push(CellValue::DateTime(DAY0 + day as f64));
        v[1].push(int(product));
        v[2].push(int(store));
        v[3].push(customer);
        v[4].push(quantity);
        v[5].push(amount);
    }
    // `BICRAFT_MICRO_SORT`: the rows of each million sorted by quantity then store, as
    // VertiPaq orders a segment (long runs, RLE)
    if sorted {
        let key = |c: &CellValue| match c {
            CellValue::Int(x) => *x,
            _ => i64::MIN,
        };
        let n = v[0].len();
        let mut perm: Vec<usize> = (0..n).collect();
        for chunk in perm.chunks_mut(1 << 20) {
            chunk.sort_by_key(|i| (key(&v[4][*i]), key(&v[2][*i])));
        }
        for c in v.iter_mut() {
            let old = std::mem::take(c);
            *c = perm.iter().map(|i| old[*i].clone()).collect();
        }
    }
    let [a, b, c, d, e, f] = v;
    super::super::inject_table(
        &s,
        "Ventes",
        rows as usize,
        vec![
            ("Date".into(), fact(col(a))),
            ("ProduitKey".into(), fact(col(b))),
            ("MagasinKey".into(), fact(col(c))),
            ("ClientKey".into(), fact(col(d))),
            ("Quantite".into(), fact(col(e))),
            ("Montant".into(), fact(col(f))),
        ],
    );
    s
}

/// The 22 queries of the engine bench.
pub(super) fn bench_queries() -> Vec<(String, String)> {
    let q: Value = serde_json::from_str(include_str!("../../../xtask/engine-bench/queries.json")).unwrap();
    q["queries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| {
            (
                q["id"].as_str().unwrap().to_string(),
                q["dax"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Edge cases of the storage engine's decompositions (blank rows, several filters on a column,
/// fact columns as groups, ALL inside a grouping, every aggregation).
pub(super) fn edge_queries() -> Vec<(String, String)> {
    [
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], Magasin[Region], \"N\", COUNTROWS(Ventes), \
         \"D\", DISTINCTCOUNT(Ventes[ClientKey]), \"DN\", DISTINCTCOUNTNOBLANK(Ventes[ClientKey]), \
         \"Mi\", MIN(Ventes[Montant]), \"Ma\", MAX(Ventes[Date]), \"Av\", AVERAGE(Ventes[Quantite]), \
         \"AvC\", AVERAGE(Ventes[Montant]), \"C\", COUNT(Ventes[Montant]), \"CB\", COUNTBLANK(Ventes[Montant])) \
         ORDER BY Produit[Categorie], Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], Produit[SousCategorie], \"x\", \
         CALCULATE([CA], ALL(Produit[Categorie])), \"y\", [Part CA]) ORDER BY Produit[Categorie], Produit[SousCategorie]",
        "EVALUATE SUMMARIZECOLUMNS(Calendrier[Annee], TREATAS({2022, 2023}, Calendrier[Annee]), \"CA\", [CA], \
         \"Med\", MEDIAN(Ventes[Quantite]), \"Sd\", STDEV.S(Ventes[Quantite])) ORDER BY Calendrier[Annee]",
        "EVALUATE ROW(\"a\", CALCULATE([CA], Ventes[Quantite] = 3), \"b\", CALCULATE([CA], Ventes[Quantite] = 3, \
         Ventes[Quantite] = 4), \"c\", CALCULATE([Nb clients], Produit[Categorie] = \"Cat03\", Magasin[Region] = \"Region2\"))",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[Quantite], \"CA\", [CA], \"Cl\", [Nb clients]) ORDER BY Ventes[Quantite]",
        "EVALUATE ROW(\"s\", SUMX(VALUES(Magasin[Region]), [CA]), \"m\", MAXX(VALUES(Produit[Categorie]), [Qte]))",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"k\", CALCULATE([CA], KEEPFILTERS(Magasin[Region] IN \
         {\"Region1\", \"Region3\"}))) ORDER BY Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"CA\", [CA], \"Lines\", COUNTROWS(Ventes)) ORDER BY Produit[Categorie]",
        "EVALUATE ADDCOLUMNS(VALUES(Calendrier[Annee]), \"CA\", [CA], \"YTD\", CALCULATE([CA YTD], \
         Calendrier[MoisNum] = 6)) ORDER BY Calendrier[Annee]",
        "EVALUATE ROW(\"n\", COUNTROWS(FILTER(Ventes, Ventes[Quantite] > 8)), \"f\", COUNTROWS(Ventes), \
         \"v\", COUNTROWS(VALUES(Ventes[ClientKey])))",
        "EVALUATE ROW(\"s\", SUMX(FILTER(Ventes, Ventes[Quantite] <= 3), Ventes[Montant]), \
         \"a\", AVERAGEX(Ventes, Ventes[Montant]), \"q\", SUMX(Ventes, Ventes[Quantite]), \
         \"aq\", AVERAGEX(FILTER(Ventes, Ventes[Quantite] > 2), Ventes[Quantite]), \
         \"mi\", MINX(Ventes, Ventes[Montant]), \"ma\", MAXX(FILTER(Ventes, Ventes[Quantite] = 4), Ventes[Quantite]), \
         \"c\", COUNTX(Ventes, Ventes[ClientKey]), \"cf\", COUNTX(FILTER(Ventes, Ventes[Quantite] = 9), Ventes[Montant]))",
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"s\", SUMX(FILTER(Ventes, Ventes[Quantite] >= 5), Ventes[Montant]), \
         \"q\", SUMX(Ventes, Ventes[Quantite] * 2)) ORDER BY Produit[Categorie]",
        "EVALUATE ROW(\"a\", COUNTROWS(SUMMARIZECOLUMNS(Ventes[Quantite], \"m\", SUM(Ventes[Montant]))), \
         \"b\", COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]), Produit[Categorie] = \"Cat03\")), \
         \"c\", COUNTROWS(SUMMARIZECOLUMNS(Ventes[Montant], \"q\", SUM(Ventes[Quantite]))), \
         \"d\", COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", COUNTROWS(Ventes)), Ventes[Quantite] > 99)))",
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], Produit[Produit], TREATAS({\"Cat01\", \"Cat02\"}, Produit[Categorie]), \
         \"r\", RANKX(ALL(Produit[Produit]), [CA]), \"s\", RANKX(ALL(Produit[Produit]), SUM(Ventes[Montant])), \
         \"d\", RANKX(ALL(Produit[Produit]), [Qte], , ASC, DENSE), \"t\", RANKX(ALL(Produit), CALCULATE([CA])), \
         \"c\", RANKX(ALL(Produit[Categorie]), [CA])) ORDER BY Produit[Categorie], Produit[Produit]",
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"a\", SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[PrixCatalogue])), \
         \"b\", SUMX(Ventes, RELATED(Produit[PrixCatalogue]) * Ventes[Quantite]), \
         \"c\", SUMX(Ventes, Ventes[Montant] * RELATED(Produit[PrixCatalogue])), \
         \"d\", CALCULATE(SUMX(Ventes, Ventes[Quantite] * RELATED(Magasin[MagasinKey])), Ventes[Quantite] > 4)) \
         ORDER BY Produit[Categorie]",
    ]
    .iter()
    .enumerate()
    .map(|(i, q)| (format!("E{:02}", i + 1), q.to_string()))
    .collect()
}

/// The rows of `q`, by the storage engine or by the general evaluator, whose columns are compressed again
/// afterwards: it unpacks those it reads, and what answers next is asked of them as they were.
pub(super) fn evaluate(s: &mut Session, q: &str, storage: bool) -> Result<Value, String> {
    let r = evaluate_kept(s, q, storage);
    if !storage {
        crate::preview::compress_again(s);
    }
    r
}

/// [`evaluate`], the columns left as the evaluation leaves them.
pub(super) fn evaluate_kept(s: &mut Session, q: &str, storage: bool) -> Result<Value, String> {
    super::set_storage_engine(storage);
    // no wall-clock budget: a correctness test must not fail because the machine is busy
    let r = super::query::without_time_budget(|| {
        s.execute(
            "dax.evaluate",
            &json!({"query": q, "max_rows": 1_000_000, "timeout_ms": 600_000}),
        )
    });
    super::set_storage_engine(true);
    r.map(|mut v| {
        if let Some(o) = v.as_object_mut() {
            o.remove("elapsed_ms");
        }
        v
    })
}

pub(super) fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            x == y
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Products of the star the rankings run on: the reference evaluator computes each product's rank
/// over every product, 15 s a query at the star's 1,000 products. `BICRAFT_RANK_PRODUCTS` sets
/// another number (1,000 in the nightly run, `xtask/src/heavy.rs`).
const RANK_PRODUCTS: u64 = 300;

fn check(rows: u64, dirty: bool) {
    check_with(rows, dirty, true, false);
    check_with(rows, dirty, false, false);
}

/// Every query on a star of `rows` sales: the rankings on one of fewer products
/// ([`RANK_PRODUCTS`]), the others on the bench's.
fn check_with(rows: u64, dirty: bool, packed: bool, sorted: bool) {
    let (ranks, others): (Vec<_>, Vec<_>) = bench_queries()
        .into_iter()
        .chain(edge_queries())
        .partition(|(_, q)| q.contains("RANKX") || q.contains("[Rang produit]"));
    assert!(ranks.len() >= 2 && others.len() > ranks.len());
    check_on(star_opts(rows, dirty, packed, sorted), packed, others);
    let products = env_rows("BICRAFT_RANK_PRODUCTS", RANK_PRODUCTS);
    check_on(
        star_products(rows, products, dirty, packed, sorted),
        packed,
        ranks,
    );
}

fn check_on(mut s: Session, packed: bool, queries: Vec<(String, String)>) {
    let mut failures = Vec::new();
    for (id, q) in queries {
        let reference = evaluate(&mut s, &q, false);
        let got = evaluate(&mut s, &q, true);
        match (&reference, &got) {
            (Ok(r), Ok(g)) if same(r, g) => {}
            // the reference refuses what it cannot do in its budget; the storage engine may answer
            (Err(_), Ok(_)) => {}
            (Err(a), Err(b)) if a == b => {}
            _ => failures.push(format!("{id}: reference {reference:?}\n  storage {got:?}")),
        }
    }
    assert!(
        failures.is_empty(),
        "packed {packed}: {} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn storage_engine_matches_the_reference_evaluator() {
    check(3_000, false);
}

#[test]
fn storage_engine_matches_the_reference_on_dirty_data() {
    check(3_000, true);
}

/// Sorted sales (long runs of one quantity, RLE segments as VertiPaq writes them): the paths
/// that read runs (counts per run, first row per code, dead blocks) agree with the reference.
#[test]
fn storage_engine_matches_the_reference_on_sorted_runs() {
    check_with(3_000, true, true, true);
    check_with(3_000, false, true, true);
}

/// A smoke test of speed for the CI: every bench query on 20 k compressed rows answers, as the
/// reference does, and in a bound wide enough for a debug build (a gross regression, such as a
/// scan per cell, goes over it).
#[test]
fn storage_smoke_bench_queries_answer_in_bounds() {
    let mut s = star_with(20_000, true, true);
    for (id, q) in bench_queries() {
        let got = crate::pace::within(Duration::from_secs(20), || {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            evaluate(&mut s, &q, true).unwrap_or_else(|e| panic!("{id}: {e}"))
        })
        .unwrap_or_else(|e| panic!("{id}: {e}"));
        let warm = crate::pace::within(Duration::from_secs(5), || evaluate(&mut s, &q, true).unwrap())
            .unwrap_or_else(|e| panic!("{id}: warm {e}"));
        assert_eq!(warm, got, "{id}: warm");
    }
}

pub(super) fn env_rows(key: &str, default: u64) -> u64 {
    bicraft_env::var(key)
        .ok()
        .and_then(|v| v.replace('_', "").parse().ok())
        .unwrap_or(default)
}

fn median_ms(s: &mut Session, q: &str, storage: bool, reps: usize) -> Result<f64, String> {
    median_ms_with(s, q, storage, reps, false)
}

/// The median time of `reps` runs; `cold`: the caches emptied before each (`dax.clear_cache`).
pub(super) fn median_ms_with(
    s: &mut Session,
    q: &str,
    storage: bool,
    reps: usize,
    cold: bool,
) -> Result<f64, String> {
    let mut t = Vec::new();
    for _ in 0..reps {
        if cold {
            s.execute("dax.clear_cache", &json!({}))?;
        }
        let start = Instant::now();
        evaluate(s, q, storage)?;
        t.push(start.elapsed().as_secs_f64() * 1e3);
    }
    t.sort_by(f64::total_cmp);
    // `BICRAFT_MICRO_BEST=1`: the best run (steadier on a busy machine), else the median
    if bicraft_env::var("BICRAFT_MICRO_BEST").is_ok() {
        return Ok(t.first().copied().unwrap_or(0.0));
    }
    Ok(t.get(t.len() / 2).copied().unwrap_or(0.0))
}

/// Time per bench query (first run, then the median of 3), storage engine on and, on small
/// data, off.
#[test]
#[ignore]
fn storage_micro() {
    let rows = env_rows("BICRAFT_MICRO_ROWS", 1_000_000);
    let ref_rows = env_rows("BICRAFT_MICRO_REF_ROWS", 100_000);
    let only = bicraft_env::var("BICRAFT_MICRO_ONLY").unwrap_or_default();
    let packed = bicraft_env::var("BICRAFT_MICRO_PLAIN").is_err();
    let t = Instant::now();
    let mut s = star_with(rows, false, packed);
    println!(
        "{rows} rows built in {:.2} s, {} scan threads, sales columns {}",
        t.elapsed().as_secs_f64(),
        bicraft_scan::configured_threads(),
        if packed {
            "packed"
        } else {
            "in memory (BICRAFT_MICRO_PLAIN)"
        }
    );
    println!("query  first ms    cold ms    warm ms   M rows/s (cold)   reference ms");
    let custom: Vec<(String, String)> = bicraft_env::var("BICRAFT_MICRO_QUERY")
        .map(|q| {
            q.split(";;")
                .enumerate()
                .map(|(i, q)| (format!("C{:02}", i + 1), q.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let all: Vec<(String, String)> = if custom.is_empty() {
        bench_queries().into_iter().chain(edge_queries()).collect()
    } else {
        custom
    };
    for (id, q) in all {
        if !only.is_empty() && !only.split(',').any(|o| o == id) {
            continue;
        }
        let start = Instant::now();
        let first = evaluate(&mut s, &q, true).map(|_| start.elapsed().as_secs_f64() * 1e3);
        let reps = env_rows("BICRAFT_MICRO_REPS", 3) as usize;
        let cold = median_ms_with(&mut s, &q, true, reps, true);
        let warm = median_ms(&mut s, &q, true, 3);
        let reference = if rows <= ref_rows {
            median_ms(&mut s, &q, false, 1).map_or_else(|e| format!("refused: {e}"), |m| format!("{m:.2}"))
        } else {
            "-".into()
        };
        let unpacked = super::super::store::UNPACKED.swap(0, std::sync::atomic::Ordering::Relaxed);
        let reference = if unpacked > 0 {
            format!("{reference}   (unpacked {unpacked} rows)")
        } else {
            reference
        };
        match (first, cold, warm) {
            (Ok(f), Ok(c), Ok(w)) => println!(
                "{id}   {f:>9.2} {c:>10.2} {w:>10.2} {:>12.0}      {reference}",
                rows as f64 / c.max(1e-3) / 1e3
            ),
            (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => println!("{id}   refused: {e}"),
        }
    }
}

#[test]
fn storage_engine_keeps_no_result_across_redefined_measures() {
    let mut s = star_with(2_000, false, true);
    let q = |body: &str| {
        format!(
            "DEFINE MEASURE Ventes[X] = {body} EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"X\", [X]) \
             ORDER BY Produit[Categorie]"
        )
    };
    for body in [
        "SUM(Ventes[Montant])",
        "SUM(Ventes[Quantite])",
        "SUM(Ventes[Montant])",
    ] {
        let got = evaluate(&mut s, &q(body), true).unwrap();
        let want = evaluate(&mut s, &q(body), false).unwrap();
        assert!(same(&got, &want), "{body}: {got} / {want}");
    }
}

/// A column holding NaN among many numbers has an order (the sort of its values failed): `MAX`
/// is its largest number, with the storage engine and without it.
#[test]
fn a_column_holding_nan_has_a_largest_number() {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Nan"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "X", "data_type": "double"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    // (a few dozen values: more of them happened to sort without failing)
    let values: Vec<CellValue> = (0..40u32)
        .map(|k| match k % 9 {
            4 => CellValue::Real(f64::NAN),
            _ => CellValue::Real(f64::from(k * 151 % 397)),
        })
        .collect();
    let least = values
        .iter()
        .filter_map(|v| match v {
            CellValue::Real(x) => Some(*x),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    super::super::inject_table(
        &s,
        "T",
        values.len(),
        vec![("X".into(), ColData::from_stored(values).unwrap())],
    );
    for storage in [false, true] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let q = "EVALUATE ROW(\"max\", MAX(T[X]), \"min\", MIN(T[X]))";
        let r = evaluate(&mut s, q, storage).unwrap();
        // (NaN is the greatest: Power BI Desktop 2.161.851.0, 2026-12-29)
        let row = &r["results"][0]["rows"][0];
        assert_eq!(
            (&row["[max]"], &row["[min]"]),
            (&json!("NaN"), &json!(least)),
            "{r}"
        );
    }
}

/// Several columns of a dimension that together have more combinations than a scan can number are
/// numbered by those its rows have: one scan for the fact, for the dimension's own columns, for an
/// iterator and for a cell evaluated alone, with the reference's answers.
#[test]
fn columns_of_one_dimension_are_numbered_together() {
    use super::storage::fused::{fused_groupings, set_most_groups};
    use bicraft_env::seams::{Draw, with};
    let mut s = star_with(4_000, true, true);
    let by = "Produit[Produit], Produit[SousCategorie], Produit[PrixCatalogue]";
    for (items, scans) in [
        ("\"v\", SUM(Ventes[Montant]), \"n\", COUNTROWS(Ventes)", 2),
        ("\"v\", SUM(Produit[PrixCatalogue]), \"n\", COUNTROWS(Produit)", 2),
        (
            "\"v\", MAXX(Ventes, Ventes[Montant] * RELATED(Produit[PrixCatalogue]))",
            1,
        ),
        ("\"v\", DIVIDE(SUM(Ventes[Montant]), COUNTROWS(Produit)) + 0", 2),
        ("\"v\", DISTINCTCOUNT(Ventes[ClientKey]) & \"\"", 1),
    ] {
        let q = format!("EVALUATE SUMMARIZECOLUMNS({by}, {items})");
        let reference = evaluate(&mut s, &q, false).unwrap();
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = fused_groupings();
        set_most_groups(Some(3_000));
        // (the groups of the dimension's own columns, so few, are not made in one reading of its rows)
        let numbered = Draw::one("batch::firsts::LEAST", usize::MAX);
        let got = with(Some(std::sync::Arc::new(numbered)), || evaluate(&mut s, &q, true));
        set_most_groups(None);
        assert!(same(&reference, &got.unwrap()), "{q}");
        assert!(
            fused_groupings() >= before + scans,
            "{q}: {}",
            fused_groupings() - before
        );
    }
}

/// Text functions of a column of many texts, beside a constant, on the worker threads.
#[test]
fn conditions_on_a_part_of_a_text_match_the_reference() {
    let mut s = star_with(4_000, true, true);
    for p in [
        "CONTAINSSTRING(Produit[Produit], \"p00?1\")",
        "CONTAINSSTRINGEXACT(Produit[Produit], \"P001\")",
        "NOT(CONTAINSSTRING(Produit[Produit], BLANK()))",
        "LEFT(Produit[Produit], 3) = \"p02\"",
        "RIGHT(Produit[Produit], 1) IN {\"3\", \"7\"} && LEN(Produit[Produit]) > 4",
        "LEN(Produit[Produit]) = 0 || LEFT(Produit[Produit], 0) = \"\"",
        "LEFT(Produit[Produit], -1) = \"\"",
    ] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", CALCULATE([CA], {p}), \"n\", COUNTROWS(FILTER(ALL(Produit[Produit]), {p})))"
        );
        match evaluate(&mut s, &q, false) {
            Ok(reference) => assert!(same(&reference, &evaluate(&mut s, &q, true).unwrap()), "{p}"),
            Err(_) => assert!(evaluate(&mut s, &q, true).is_err(), "{p}"),
        }
    }
}

/// Values added to the rows of a table, a condition over two of its columns and groups of them read the
/// columns they name; the reference reads every column of every row.
#[test]
fn rows_read_by_column_match_the_reference() {
    let mut s = star_with(4_000, true, true);
    let cond = "Ventes[Montant] > Ventes[Quantite] * RELATED(Produit[PrixCatalogue])";
    for q in [
        format!("ROW(\"n\", COUNTROWS(FILTER(Ventes, {cond})))"),
        format!("GROUPBY(ADDCOLUMNS(FILTER(Ventes, {cond}), \"b\", INT(Ventes[Montant] / 100)), [b], Ventes[Quantite], \"n\", COUNTX(CURRENTGROUP(), 1))"),
        "SELECTCOLUMNS(Ventes, \"d\", Ventes[Date], \"p\", RELATED(Produit[Produit]), \"x\", Ventes[Montant] - Ventes[Quantite])".into(),
        "SUMMARIZE(ADDCOLUMNS(Ventes, \"b\", Ventes[Quantite] > 5), Produit[Categorie], [b])".into(),
        "SELECTCOLUMNS(FILTER(ALL(Produit), Produit[PrixCatalogue] > 50), \"p\", Produit[Produit], \"n\", [CA])".into(),
    ] {
        let q = format!("EVALUATE {q}");
        let reference = evaluate(&mut s, &q, false).unwrap();
        assert!(same(&reference, &evaluate(&mut s, &q, true).unwrap()), "{q}");
    }
}

/// The combinations a table's rows hold, counted from distinct counts the cells share.
#[test]
fn combinations_are_counted_from_distinct_counts() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::combined::combined_counts;
    let mut s = star_with(4_000, true, true);
    let count = "COUNTROWS(SUMMARIZE(Ventes, Ventes[ProduitKey], Ventes[Quantite], Ventes[MagasinKey]))";
    for q in [
        format!("ROW(\"n\", {count})"),
        format!("SUMMARIZECOLUMNS(Magasin[Region], \"n\", {count})"),
        format!(
            "SUMMARIZECOLUMNS(Produit[Categorie], TREATAS({{2022, 2023}}, Calendrier[Annee]), \"n\", {count})"
        ),
        format!("SUMMARIZECOLUMNS(Ventes[Quantite], \"n\", {count})"),
        format!("SUMMARIZECOLUMNS(Produit[ProduitKey], \"n\", {count})"),
        format!(
            "SUMMARIZECOLUMNS(Calendrier[AnneeMois], \"n\", CALCULATE({count}, Produit[PrixCatalogue] > 50))"
        ),
        format!("ROW(\"n\", CALCULATE({count}, Ventes[Quantite] = 1000))"),
    ] {
        let q = format!("EVALUATE {q}");
        let reference = evaluate(&mut s, &q, false).unwrap();
        let before = combined_counts();
        assert!(same(&reference, &evaluate(&mut s, &q, true).unwrap()), "{q}");
        assert!(combined_counts() > before, "{q}");
    }
}

/// A measure with `ALLSELECTED` somewhere in the model leaves the iterations that do not read it as
/// they were: their rows are not spread over the tables they reach.
#[test]
fn allselected_elsewhere_costs_an_iteration_nothing() {
    let work = |s: &mut Session| {
        let q = "EVALUATE GROUPBY(ADDCOLUMNS(FILTER(Ventes, Ventes[Montant] > 100), \"b\", INT(Ventes[Montant])), \
                 [b], \"n\", SUMX(CURRENTGROUP(), Ventes[Montant] * Ventes[Quantite]))";
        let before = super::shadows_made();
        let v = evaluate(s, q, true).unwrap();
        (v, super::shadows_made() - before)
    };
    let mut s = star_with(4_000, false, true);
    let (alone, _) = work(&mut s);
    let part = json!({"table": "Ventes", "name": "Part", "expression": "DIVIDE([CA], CALCULATE([CA], ALLSELECTED(Produit)))"});
    s.execute("measure.add", &part).unwrap();
    let (beside, made) = work(&mut s);
    assert!(same(&alone, &beside));
    assert_eq!(made, 0);
}

/// A condition kept for the next cells is another one when its constant, or the data, changes.
#[test]
fn a_kept_condition_is_the_one_asked() {
    let mut s = star_with(4_000, true, true);
    let q = |n: u32| {
        format!(
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", VAR x = {n} RETURN CALCULATE([CA], \
             LEFT(Produit[Produit], x) = \"P01\", Ventes[ClientKey] <> x))"
        )
    };
    let mut seen = Vec::new();
    for n in [10, 3, 10] {
        let reference = evaluate(&mut s, &q(n), false).unwrap();
        let got = evaluate(&mut s, &q(n), true).unwrap();
        assert!(same(&reference, &got), "{n}");
        seen.push(got["results"][0]["row_count"].clone());
    }
    assert_ne!(seen[0], seen[1]);
}

/// A slicer's condition on a column of many values is looked up by the next query, as long as the values it
/// chooses among are the same ones, and is made again once the caches are emptied.
#[test]
fn a_slicers_condition_is_kept_for_the_next_query() {
    let _evaluator = crate::preview::by_evaluator();
    use super::pred::conditions_made;
    // (the reference in a session of its own: it does not use what the other one keeps)
    let (mut s, mut apart) = (star_with(4_000, true, true), star_with(4_000, true, true));
    let slicer = "FILTER(KEEPFILTERS(VALUES(Produit[Produit])), SEARCH(\"1\", Produit[Produit], 1, 0) >= 1)";
    let by = |c: &str, outer: &str| {
        format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({c}, \"v\", CALCULATE([CA], {slicer})){outer})")
    };
    let narrower = ", Produit[Produit] < \"P02\"";
    let mut made = |q: &str| {
        let reference = evaluate(&mut apart, q, false).unwrap();
        let before = conditions_made();
        let got = evaluate(&mut s, q, true).unwrap();
        assert!(same(&reference, &got), "{q}");
        conditions_made() - before
    };
    assert_eq!(made(&by("Magasin[Region]", "")), 1);
    assert_eq!(made(&by("Magasin[Magasin]", "")), 0);
    assert!(made(&by("Magasin[Region]", narrower)) > 0);
    assert_eq!(made(&by("Magasin[Region]", "")), 0);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let q = by("Magasin[Region]", "");
    let before = conditions_made();
    evaluate(&mut s, &q, true).unwrap();
    assert_eq!(conditions_made() - before, 1);
}

/// A query with a table of its own works a condition on texts out once, though nothing of it is kept for the next (G836).
#[test]
fn a_query_with_its_own_table_finds_its_own_conditions() {
    let _evaluator = crate::preview::by_evaluator();
    use super::pred::conditions_made;
    let (mut s, mut apart) = (star_with(4_000, true, true), star_with(4_000, true, true));
    let slicer = "FILTER(KEEPFILTERS(VALUES(Produit[Produit])), SEARCH(\"1\", Produit[Produit], 1, 0) >= 1)";
    let q = format!(
        "DEFINE TABLE Own = ROW(\"x\", 1) EVALUATE ROW(\"v\", CALCULATE([CA], {slicer}), \"n\", CALCULATE(COUNTROWS(Ventes), {slicer}))"
    );
    let reference = evaluate(&mut apart, &q, false).unwrap();
    for _ in 0..2 {
        let before = conditions_made();
        let got = evaluate(&mut s, &q, true).unwrap();
        assert!(same(&reference, &got), "{got}");
        assert_eq!(conditions_made() - before, 1);
    }
}

/// A deviation of a Currency column of many values is the one of its values taken one by one, by group and in
/// all, rows without a value and groups of one row among them.
#[test]
fn a_deviation_of_currency_is_added_up_by_row() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Amounts"})).unwrap();
    let of = "SELECTCOLUMNS(GENERATESERIES(1, 6000), \"G\", IF([Value] = 6000, 9, MOD([Value], 5)), \"X\", \
              IF(MOD([Value], 7) = 0, BLANK(), CONVERT(MOD([Value] * 7919, 50021) / 100 - 90, CURRENCY)))";
    s.execute("table.import", &json!({"name": "T", "dax": of}))
        .unwrap();
    for f in ["STDEV.P", "STDEV.S", "VAR.P", "AVERAGE"] {
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(T[G], \"d\", {f}(T[X])) ORDER BY T[G]"),
            format!("EVALUATE ROW(\"d\", {f}(T[X]))"),
            format!(
                "EVALUATE SUMMARIZECOLUMNS(T[G], TREATAS({{1, 9}}, T[G]), \"d\", {f}(T[X])) ORDER BY T[G]"
            ),
        ] {
            let mut asked = |q: &str, storage: bool| {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                evaluate(&mut s, q, storage).map(|r| r["results"][0]["rows"].clone())
            };
            // (the deviation of the one amount of the group 9 is an error: Power BI Desktop 2.161.851.0, 2026-12-29)
            let q = match f == "STDEV.S" && q.contains("T[G]") {
                true => {
                    assert!(asked(&q, false).is_err() && asked(&q, true).is_err(), "{q}");
                    q.replace("TREATAS({1, 9}, T[G])", "TREATAS({1, 3}, T[G])")
                        .replace("(T[G], \"d\"", "(T[G], TREATAS({0, 1, 2, 3, 4}, T[G]), \"d\"")
                }
                false => q,
            };
            let (want, got) = (asked(&q, false).unwrap(), asked(&q, true).unwrap());
            assert_eq!(want, got, "{q}");
        }
    }
}

/// The first choice of a slicer that keeps few values is a filter of the scan; another choice makes one scan
/// grouped by the column, which the choices after it read. Same answers.
#[test]
fn a_slicers_first_choice_is_a_filter_and_the_next_ones_share_a_scan() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::FIRST_CHOICES;
    let (mut s, mut apart) = (star_with(4_000, true, true), star_with(4_000, true, true));
    // (fewer cells than ask for a scan of their own)
    let mut ask = |choice: &str| {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Calendrier[Annee], TREATAS({{{choice}}}, Ventes[ProduitKey]), \
             \"v\", CALCULATE([CA], KEEPFILTERS(Ventes[Quantite] > 2)))"
        );
        let want = evaluate(&mut apart, &q, false).unwrap();
        let before = FIRST_CHOICES.with(std::cell::Cell::get);
        let asked = json!({"query": q, "detail": true});
        let got = s.execute("dax.evaluate", &asked).unwrap();
        let rows = |v: &Value| v["results"][0]["rows"].clone();
        assert!(same(&rows(&want), &rows(&got)), "{choice}");
        let read = got["detail"]["rows_scanned"].as_u64().unwrap();
        (FIRST_CHOICES.with(std::cell::Cell::get) - before, read)
    };
    let (first, _) = ask("1, 2");
    let (second, read) = ask("3, 5");
    let (third, reread) = ask("4, 6");
    assert!(first > 0);
    assert_eq!((second, third), (0, 0));
    assert!(read > 0);
    assert_eq!(reread, 0, "the third choice reads the scan of the second");
}

/// A range of a slicer on a column is compared with its values where they are stored when no filter around it
/// reaches its table, and with those that the filters leave when one does. Same answers.
#[test]
fn a_range_under_filters_of_other_tables_reads_the_values_where_they_are() {
    let _evaluator = crate::preview::by_evaluator();
    use super::pred::ALL_COMPARED;
    let mut s = star_with(4_000, true, true);
    let range =
        "FILTER(KEEPFILTERS(VALUES(Ventes[ClientKey])), AND(Ventes[ClientKey] >= 7, Ventes[ClientKey] < 60))";
    let mut compared = |q: &str| {
        let want = evaluate(&mut s, q, false).unwrap();
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = ALL_COMPARED.with(std::cell::Cell::get);
        let got = evaluate(&mut s, q, true).unwrap();
        assert!(same(&want, &got), "{q}");
        ALL_COMPARED.with(std::cell::Cell::get) - before
    };
    let v = format!("\"v\", CALCULATE([CA], {range})");
    // (a table that no relationship leads from)
    let apart = "TREATAS({1, 2}, Apart[Value])";
    let of = "DEFINE TABLE Apart = GENERATESERIES(1, 3)";
    let with = |filter: &str| format!("{of} EVALUATE CALCULATETABLE(ROW({v}), {filter})");
    assert_eq!(compared(&with(apart)), 1);
    assert_eq!(compared(&with("Magasin[Region] = \"R1\"")), 0);
}

/// A column with blanks read from a file has as many values of its own as one without: the shared
/// scans take it too.
#[test]
fn a_blank_in_an_imported_column_leaves_its_values_their_own_keys() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::combined::combined_counts;
    let dir = crate::tempdir::TempDir::new("blank-keys");
    let path = dir.join("m.pbix").display().to_string();
    let rows: Vec<String> = (0..300)
        .map(|i| match i % 7 {
            0 => format!("{{{}, null, \"t{}\"}}", i % 5, i % 11),
            1 => format!("{{{}, {}, null}}", i % 5, i % 13),
            _ => format!("{{{}, {}, \"t{}\"}}", i % 5, i % 13, i % 11),
        })
        .collect();
    let m = format!(
        "#table(type table [A = Int64.Type, B = Int64.Type, C = text], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": "en-US"})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
        ("file.open", json!({"path": path})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let q = "EVALUATE SUMMARIZECOLUMNS(T[A], \"n\", COUNTROWS(SUMMARIZE(T, T[B], T[C])))";
    let reference = evaluate(&mut s, q, false).unwrap();
    let before = combined_counts();
    assert!(same(&reference, &evaluate(&mut s, q, true).unwrap()));
    assert!(combined_counts() > before);
}

/// A slicer that looks for a piece of text under no filter of its table searches the texts of a part together, from
/// their file or written out, and those with accents alone: the same rows.
#[test]
fn a_text_is_looked_for_in_many_at_once() {
    for culture in ["en-US", "fr-FR", "tr-TR"] {
        a_text_is_looked_for_in(culture);
    }
}

fn a_text_is_looked_for_in(culture: &str) {
    use super::pred::SEARCHED_TOGETHER;
    let dir = crate::tempdir::TempDir::new("slicers-whole");
    let path = dir.join("m.pbix").display().to_string();
    let rows: Vec<String> = (0..600)
        .map(|i| {
            let code = match i % 9 {
                0 => "null".to_string(),
                1 => format!("\"Été-{i}x\""),
                2 => format!("\"Ж{i}\""),
                3 => format!("\"１{i}\""),
                _ => format!("\"Id-{}-{i}aB\"", i * 7 % 600),
            };
            let y = match i % 11 {
                0 => "null".to_string(),
                _ => (i * 13 % 600).to_string(),
            };
            format!("{{{}, {code}, {}.5, {y}}}", i % 5, i * 37 % 600)
        })
        .collect();
    let m = format!(
        "#table(type table [A = Int64.Type, Code = text, X = number, Y = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "M", "culture": culture})),
        ("table.import", json!({"name": "T", "m": m})),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
        ("file.open", json!({"path": path})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    // (the texts decoded from their file, then written out, those with accents among them)
    for written in [false, true] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        if written {
            let st = s.preview.lock();
            let codes = st.columns.iter().find(|((_, c), _)| c == "code");
            codes
                .and_then(|(_, d)| d.as_ref().ok())
                .unwrap()
                .values
                .decoded_often();
        }
        let mut asked = |of: &str, holds: &str, outer: &str| {
            let q = format!(
                "EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS(T[A], FILTER(KEEPFILTERS(VALUES(T[{of}])), {holds}), \
             \"n\", COUNTROWS(T), \"x\", SUM(T[X])){outer})"
            );
            let reference = evaluate(&mut s, &q, false).unwrap();
            let before = SEARCHED_TOGETHER.with(std::cell::Cell::get);
            let got = evaluate(&mut s, &q, true).unwrap();
            assert!(same(&reference, &got), "{q}");
            SEARCHED_TOGETHER.with(std::cell::Cell::get) - before
        };
        for holds in [
            "SEARCH(\"1\", T[Code], 1, 0) >= 1",
            "SEARCH(\"5AB\", T[Code], 1, 0) > 0",
            "1 <= SEARCH(\"d-1\", T[Code], 1, 0)",
            "FIND(\"aB\", T[Code], 1, -1) <> -1 && FIND(\"aB\", T[Code], 1, 0) <> 0",
            "FIND(\"ab\", T[Code], 1, BLANK()) > 0",
            "CONTAINSSTRING(T[Code], \"-3\")",
            "NOT CONTAINSSTRINGEXACT(T[Code], \"-3\")",
            "SEARCH(\"1\", T[Code], 1, 3) >= 1",
            "SEARCH(\"1\", T[Code], 1, 0) >= 5",
            "SEARCH(\"1\", T[Code], 4, 0) >= 1",
            "SEARCH(\"é\", T[Code], 1, 0) >= 1",
            "SEARCH(\"\", T[Code], 1, 0) >= 1",
            "SEARCH(\"1?x\", T[Code], 1, 0) >= 1",
            "SEARCH(\"1\", T[Code], 1, 0) = 0",
        ] {
            asked("Code", holds, "");
            asked("Code", holds, ", T[A] = 2");
        }
        for holds in [
            "SEARCH(\"17\", T[Code], 1, 0) >= 1",
            "SEARCH(\"17A\", T[Code], 1, 0) > 0",
            "0 < FIND(\"17\", T[Code], 1, 0)",
        ] {
            assert_eq!(asked("Code", holds, ""), 1, "{holds}");
        }
        for holds in [
            "T[Code] IN {\"id-35-5AB\", \"Id-28-4aB  \", \"ÉTÉ-10X\"}",
            "T[Code] IN {\"id-35-5AB\", \"Id-28-4aB  \", \"nobody\"}",
            "T[Code] IN {\"id-35-5AB\", BLANK()}",
            "T[Code] = \"ID-35-5ab\"",
            "T[Code] <> \"ID-35-5ab\"",
            "T[Code] == \"\"",
            "T[Code] <> \"été-1x\"",
        ] {
            asked("Code", holds, "");
            asked("Code", holds, ", T[A] IN {0, 4}");
        }
        for (of, holds) in [
            ("X", "AND(T[X] >= 20.5, T[X] < 300)"),
            ("X", "T[X] > 17"),
            ("Y", "AND(T[Y] >= 20, T[Y] < 300)"),
            ("Y", "T[Y] < 100"),
        ] {
            asked(of, holds, "");
            asked(of, holds, ", T[A] IN {1, 3}");
        }
        let st = s.preview.lock();
        let codes = st.columns.iter().find(|((_, c), _)| c == "code");
        let codes = codes.and_then(|(_, d)| d.as_ref().ok()).unwrap();
        assert_eq!(codes.values.texts_kept(), written);
    }
}

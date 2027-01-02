//! Report-derived aggregations (`docs/dev/kept-results.md`, "When an aggregation answers"): the derivation, the
//! planner's exactness against the fact (fixed and random queries, cold and warm), and one
//! invalidation test per change that must drop them (data, measure, column, relationship,
//! report visual and filter).

use std::collections::BTreeSet;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::{set_aggregation_config, work_counters};
use super::storage::aggs::{AggConfig, set_test_aggregations};
use super::storage_fuzz::{DAY0, Rng, Spec, big_spec, col, model, packed, query, spec};
use super::storage_tests::evaluate;
use crate::Session;

/// A report over the fuzz model: the shapes the fuzz queries take, as visuals.
fn add_report(s: &mut Session) {
    let run = |s: &mut Session, id: &str, p: Value| -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    };
    run(s, "report.new", json!({}));
    run(
        s,
        "report_measure.add",
        json!({"table": "Ventes", "name": "CA catalogue",
            "expression": "SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[Prix]))"}),
    );
    let visuals: &[(&str, &[&str])] = &[
        (
            "tableEx",
            &[
                "Produit[Categorie]",
                "Magasin[Region]",
                "[CA]",
                "[Qte]",
                "[Lignes]",
            ],
        ),
        (
            "tableEx",
            &["Calendrier[Annee]", "Calendrier[Mois]", "[CA YTD]", "[CA livré]"],
        ),
        (
            "tableEx",
            &["Ventes[Quantite]", "Produit[Categorie]", "[Rang]", "[Part CA]"],
        ),
        (
            "tableEx",
            &[
                "Magasin[MagasinKey]",
                "Calendrier[Annee]",
                "[Qte]",
                "Min(Ventes[Montant])",
            ],
        ),
        ("card", &["[CA catalogue]"]),
        ("tableEx", &["Magasin[Region]", "[Nb clients]"]),
    ];
    for (i, (ty, fields)) in visuals.iter().enumerate() {
        let page = format!("P{i}");
        run(s, "page.add", json!({"display_name": page}));
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        run(
            s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 400, "height": 300, "fields": fields}),
        );
        if i == 0 {
            run(
                s,
                "visual.add",
                json!({"page": page, "visual_type": "slicer", "x": 500, "y": 0, "width": 200, "height": 300,
                    "fields": [{"role": "Values", "field": "Ventes[Quantite]"}]}),
            );
        }
    }
}

fn aggs(s: &mut Session) -> Value {
    s.execute("dax.aggregations", &json!({})).unwrap()
}

/// Waits for the background jobs to end. No query runs meanwhile: each would put them off (they work
/// while the session is idle), on a slow machine for ever.
fn wait_jobs(s: &Session) {
    let since = std::time::Instant::now();
    while !super::storage::aggs::jobs_ended_for_tests(&s.preview.state.0.lock().unwrap()) {
        assert!(since.elapsed().as_secs() < 240, "a background job never ended");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The query with aggregations off then on (cold, then warm), each from emptied caches.
fn both(
    s: &mut Session,
    q: &str,
) -> (
    Result<Value, String>,
    Result<Value, String>,
    Result<Value, String>,
) {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    set_test_aggregations(Some(false), Some(0), true);
    let off = evaluate(s, q, true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    set_test_aggregations(Some(true), Some(0), true);
    // built now (queries never build them: a background job does, after the query)
    s.execute("dax.aggregations", &json!({"build": true})).unwrap();
    let on = evaluate(s, q, true);
    let warm = evaluate(s, q, true);
    (off, on, warm)
}

fn assert_same(s: &mut Session, q: &str, what: &str) -> Value {
    let (off, on, warm) = both(s, q);
    assert_eq!(on, off, "{what}: aggregations differ from the fact: {q}");
    assert_eq!(warm, off, "{what}: warm differs: {q}");
    on.unwrap_or_else(|e| panic!("{what}: {q}: {e}"))
}

fn hits(s: &mut Session) -> u64 {
    aggs(s)["hits"].as_u64().unwrap_or(0)
}

#[test]
fn aggregations_derive_from_visuals_filters_slicers_and_measures() {
    let mut s = model(
        &Spec {
            rows: 500,
            ..big_spec()
        },
        3,
    );
    add_report(&mut s);
    let d = crate::aggs_derive::derive(s.model.as_ref().unwrap(), s.report.as_ref().unwrap());
    let find = |field: &str| {
        d.visuals
            .iter()
            .find(|v| v.to_json().to_string().contains(field))
            .map(|v| v.to_json())
            .unwrap_or_else(|| panic!("no visual with {field}: {:?}", d.visuals))
    };
    // grouping columns, the page's slicer, measures' value columns and facts
    let v = find("'Magasin'[Region]");
    assert!(v["grain"].to_string().contains("'Ventes'[Quantite]"), "{v}"); // the slicer
    assert!(v["values"].to_string().contains("'Ventes'[Montant]"), "{v}");
    assert_eq!(v["facts"], json!(["Ventes"]));
    // time intelligence: the date column is in the grain
    let v = find("'Calendrier'[Mois]");
    assert!(v["grain"].to_string().contains("'Calendrier'[Date]"), "{v}");
    // RANKX over ALL(Produit[Categorie]); ALL(Produit) as a CALCULATE modifier adds nothing
    let v = d
        .visuals
        .iter()
        .map(|v| v.to_json())
        .find(|v| v["grain"] == json!(["'Produit'[Categorie]", "'Ventes'[Quantite]"]))
        .expect("the RANKX visual");
    assert!(v["grain"].to_string().contains("'Produit'[Categorie]"), "{v}");
    // a report measure: SUMX over the fact, RELATED column in the grain, own column a value
    let v = d
        .visuals
        .iter()
        .map(|v| v.to_json())
        .find(|v| v["grain"].to_string().contains("'Produit'[Prix]"))
        .expect("the SUMX card");
    assert!(v["values"].to_string().contains("'Ventes'[Quantite]"), "{v}");
    // DISTINCTCOUNT: a distinct column, not in the grain
    let v = find("'Ventes'[ClientKey]");
    assert_eq!(v["distinct"], json!(["'Ventes'[ClientKey]"]), "{v}");
    assert!(!v["grain"].to_string().contains("ClientKey"), "{v}");
    // deterministic
    let again = crate::aggs_derive::derive(s.model.as_ref().unwrap(), s.report.as_ref().unwrap());
    assert_eq!(again.hash, d.hash);
}

/// Fixed queries of the bench's shapes: answered from aggregations, identical to the fact.
#[test]
fn aggregations_answer_exactly_as_the_fact() {
    for seed in [5u64, 6, 7] {
        let mut r = Rng(seed);
        let sp = spec(&mut r);
        let mut s = model(&sp, seed);
        add_report(&mut s);
        for q in [
            "EVALUATE ROW(\"c\", [CA], \"q\", [Qte], \"n\", COUNTROWS(Ventes))",
            "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"c\", [CA]) ORDER BY Produit[Categorie]",
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], Produit[Categorie], \"c\", [CA], \"q\", [Qte], \"l\", [Lignes]) \
             ORDER BY Magasin[Region], Produit[Categorie]",
            "EVALUATE SUMMARIZECOLUMNS(Calendrier[Annee], Calendrier[Mois], \"y\", [CA YTD], \"l\", [CA livré]) \
             ORDER BY Calendrier[Annee], Calendrier[Mois]",
            "EVALUATE SUMMARIZECOLUMNS(Ventes[Quantite], Produit[Categorie], \"r\", [Rang], \"p\", [Part CA]) \
             ORDER BY Ventes[Quantite], Produit[Categorie]",
            "EVALUATE SUMMARIZECOLUMNS(Magasin[MagasinKey], Calendrier[Annee], \"q\", [Qte], \"m\", MIN(Ventes[Montant]), \
             \"x\", MAX(Ventes[Montant]), \"a\", AVERAGE(Ventes[Montant]), \"k\", COUNT(Ventes[Montant]), \
             \"b\", COUNTBLANK(Ventes[Montant])) ORDER BY Magasin[MagasinKey], Calendrier[Annee]",
            "EVALUATE ROW(\"x\", SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[Prix])))",
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Nb clients]) ORDER BY Magasin[Region]",
            "DEFINE VAR f = TREATAS({\"C01\", \"C02\"}, Produit[Categorie]) EVALUATE SUMMARIZECOLUMNS(Magasin[Region], f, \
             \"c\", [CA]) ORDER BY Magasin[Region]",
            "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], FILTER(KEEPFILTERS(VALUES(Ventes[Quantite])), Ventes[Quantite] > 2), \
             \"c\", [CA]) ORDER BY Produit[Categorie]",
            "EVALUATE ROW(\"c\", SUMX(FILTER(Ventes, Ventes[Quantite] >= 3), Ventes[Montant]))",
            "EVALUATE ROW(\"a\", AVERAGEX(VALUES(Magasin[Region]), [CA]))",
        ] {
            assert_same(&mut s, q, &format!("seed {seed}"));
        }
        let a = aggs(&mut s);
        assert!(
            a["hits"].as_u64().unwrap_or(0) > 0,
            "no scan answered by an aggregation: {a}"
        );
        assert!(a["total_rows"].as_u64().unwrap_or(0) > 0, "{a}");
    }
    set_test_aggregations(None, None, false);
}

/// Random queries (the storage engine's fuzz grammar) with and without aggregations: identical,
/// cold and warm.
#[test]
fn aggregations_fuzz_matches_the_fact() {
    let cases: usize = bicraft_env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120);
    let start: u64 = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0xA66_0001);
    let mut failures = Vec::new();
    let mut done = 0usize;
    let mut answered = 0u64;
    let mut m = 0u64;
    while done < cases && failures.len() < 5 {
        let seed = start.wrapping_add(m);
        m += 1;
        let mut r = Rng(seed);
        let sp = spec(&mut r);
        let mut s = model(&sp, seed);
        add_report(&mut s);
        for _ in 0..24usize.min(cases - done) {
            let q = query(&mut r).text();
            done += 1;
            let (off, on, warm) = both(&mut s, &q);
            if on != off || warm != off {
                failures.push(format!(
                    "seed {seed} model {sp:?}\n  {q}\n  off  {off:?}\n  on   {on:?}\n  warm {warm:?}"
                ));
                break;
            }
        }
        answered += hits(&mut s);
    }
    set_test_aggregations(None, None, false);
    println!("aggregations fuzz: {done} queries, {answered} scans answered by aggregations");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        answered as usize * 2 >= done,
        "too few scans answered by aggregations: {answered}"
    );
}

fn fact_rows(sp: &Spec, seed: u64) -> Vec<(String, super::super::store::ColData)> {
    let mut r = Rng(seed);
    let mut v: [Vec<CellValue>; 8] = Default::default();
    for _ in 0..sp.rows {
        let day = r.below(sp.days);
        v[0].push(CellValue::DateTime(DAY0 + day as f64));
        v[1].push(CellValue::DateTime(DAY0 + day as f64));
        v[2].push(CellValue::Int(1 + r.below(sp.products) as i64));
        v[3].push(CellValue::Int(1 + r.below(sp.stores) as i64));
        v[4].push(CellValue::Int(1 + r.below(sp.customers) as i64));
        v[5].push(CellValue::Int(r.below(9) as i64));
        v[6].push(CellValue::Decimal(r.below(1_000_000) as i64));
        v[7].push(CellValue::Real(r.below(1000) as f64 / 7.0));
    }
    let names = [
        "Date",
        "Livraison",
        "ProduitKey",
        "MagasinKey",
        "ClientKey",
        "Quantite",
        "Montant",
        "Poids",
    ];
    names
        .iter()
        .zip(v)
        .map(|(n, vals)| (n.to_string(), packed(col(vals), 512)))
        .collect()
}

const Q: &str = "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], Magasin[Region], \"c\", [CA], \"q\", [Qte]) \
                 ORDER BY Produit[Categorie], Magasin[Region]";

fn agg_names(s: &mut Session) -> Vec<String> {
    let a = aggs(s);
    a["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| f["aggregations"].as_array().cloned().unwrap_or_default())
        .map(|x| format!("{} {}", x["name"], x["rows"]))
        .collect()
}

fn small() -> (Spec, Session) {
    let sp = Spec {
        rows: 3_000,
        ..big_spec()
    };
    let mut s = model(&sp, 31);
    add_report(&mut s);
    (sp, s)
}

#[test]
fn aggregations_follow_a_data_refresh() {
    let (sp, mut s) = small();
    let before = assert_same(&mut s, Q, "first");
    assert!(hits(&mut s) > 0);
    super::super::inject_table(&s, "Ventes", sp.rows as usize, fact_rows(&sp, 77));
    let after = assert_same(&mut s, Q, "after new data");
    assert_ne!(after, before, "new data: new results");
    assert!(hits(&mut s) > 0, "rebuilt over the new data");
    set_test_aggregations(None, None, false);
}

/// Sums built ahead hold the exact amount past what a Currency does (G820), as the fact gives it.
#[test]
fn aggregations_hold_amounts_past_a_currency() {
    let (sp, mut s) = small();
    let amount = |k: u64| i64::MAX / 3 - k as i64;
    let mut rows = fact_rows(&sp, 78);
    let montant = rows.iter_mut().find(|(n, _)| n == "Montant").unwrap();
    montant.1 = packed(
        col((0..sp.rows).map(|k| CellValue::Decimal(amount(k))).collect()),
        512,
    );
    super::super::inject_table(&s, "Ventes", sp.rows as usize, rows);
    let by_group = assert_same(&mut s, Q, "amounts past a Currency");
    assert_eq!(
        by_group["results"][0]["past_currency"],
        json!(["[c]"]),
        "{by_group}"
    );
    let back = "EVALUATE ROW(\"c\", [CA], \"back\", [CA] - INT([CA] / 1000000000) * 1000000000)";
    let all = assert_same(&mut s, back, "their total");
    let total: i128 = (0..sp.rows).map(|k| i128::from(amount(k))).sum();
    let row = &all["results"][0]["rows"][0];
    assert_eq!(row["[c]"].as_f64(), Some(total as f64 / 10_000.0));
    assert_eq!(
        row["[back]"].as_f64(),
        Some((total % 10_000_000_000_000) as f64 / 10_000.0)
    );
    assert!(hits(&mut s) > 0, "no scan answered by an aggregation");
    set_test_aggregations(None, None, false);
}

#[test]
fn aggregations_follow_a_measure_change() {
    let (_, mut s) = small();
    let before = assert_same(&mut s, Q, "first");
    s.execute(
        "measure.set",
        &json!({"name": "CA", "expression": "SUM(Ventes[Quantite])"}),
    )
    .unwrap();
    let after = assert_same(&mut s, Q, "after measure.set");
    assert_ne!(after, before);
    assert!(hits(&mut s) > 0);
    set_test_aggregations(None, None, false);
}

#[test]
fn aggregations_follow_a_column_change() {
    let (_, mut s) = small();
    assert_same(&mut s, Q, "first");
    let key = aggs(&mut s)["key"].clone();
    // a column of the model changes: the aggregations are keyed again and derived again
    s.execute(
        "column.set",
        &json!({"table": "Ventes", "name": "Montant", "format_string": "0.00", "description": "changed"}),
    )
    .unwrap();
    assert_same(&mut s, Q, "after column.set");
    let a = aggs(&mut s);
    assert_ne!(a["key"], key, "{a}");
    assert!(a["hits"].as_u64().unwrap_or(0) > 0, "{a}");
    set_test_aggregations(None, None, false);
}

#[test]
fn aggregations_follow_a_relationship_change() {
    let (_, mut s) = small();
    let before = assert_same(&mut s, Q, "first");
    s.execute(
        "relationship.set",
        &json!({"from": "Ventes[MagasinKey]", "to": "Magasin[MagasinKey]", "active": false}),
    )
    .unwrap();
    let after = assert_same(&mut s, Q, "after the relationship is made inactive");
    assert_ne!(after, before);
    s.execute(
        "relationship.set",
        &json!({"from": "Ventes[MagasinKey]", "to": "Magasin[MagasinKey]", "active": true, "cross_filter": "both"}),
    )
    .unwrap();
    assert_same(&mut s, Q, "after the relationship is made bidirectional");
    assert_same(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"n\", CALCULATE(COUNTROWS(Magasin), Produit[Categorie] = \"C02\")) \
         ORDER BY Magasin[Region]",
        "a dimension counted through the fact",
    );
    set_test_aggregations(None, None, false);
}

#[test]
fn aggregations_follow_report_visual_and_filter_changes() {
    let (_, mut s) = small();
    assert_same(&mut s, Q, "first");
    let before = agg_names(&mut s);
    assert!(
        !before
            .iter()
            .any(|n| n.contains("[Mois]") && n.contains("[Region]")),
        "{before:?}"
    );
    // a new visual by month and region: the derivation changes, the aggregations follow
    s.execute("page.add", &json!({"display_name": "New"})).unwrap();
    let page = "New".to_string();
    let v = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
            "fields": [{"role": "Values", "field": "Calendrier[Mois]"}, {"role": "Values", "field": "Magasin[Region]"},
                       {"role": "Values", "field": "[Qte]"}]}),
        )
        .unwrap();
    let q = "EVALUATE SUMMARIZECOLUMNS(Calendrier[Mois], Magasin[Region], \"q\", [Qte]) ORDER BY Calendrier[Mois], Magasin[Region]";
    assert_same(&mut s, q, "after visual.add");
    let after = agg_names(&mut s);
    assert_ne!(after, before, "a new visual: aggregations derived again");
    // a visual filter on a fact column: it joins that visual's grain
    let visual = v["visual"].as_str().unwrap().to_string();
    s.execute(
        "visual.filter",
        &json!({"page": page, "visual": visual, "field": "Ventes[Quantite]", "op": ">", "value": 2}),
    )
    .unwrap();
    let q2 = "EVALUATE SUMMARIZECOLUMNS(Calendrier[Mois], Magasin[Region], FILTER(KEEPFILTERS(VALUES(Ventes[Quantite])), \
              Ventes[Quantite] > 2), \"q\", [Qte]) ORDER BY Calendrier[Mois], Magasin[Region]";
    assert_same(&mut s, q2, "after visual.filter");
    let filtered = agg_names(&mut s);
    assert_ne!(filtered, after, "a new filter: aggregations derived again");
    set_test_aggregations(None, None, false);
}

/// Off by `dax.aggregations {enabled: false}`: nothing is answered from them.
#[test]
fn aggregations_can_be_turned_off_for_the_session() {
    let (_, mut s) = small();
    set_test_aggregations(None, Some(0), true);
    s.execute("dax.aggregations", &json!({"enabled": false})).unwrap();
    evaluate(&mut s, Q, true).unwrap();
    let a = aggs(&mut s);
    assert_eq!(a["enabled"], json!(false));
    assert_eq!(a["hits"].as_u64().unwrap_or(0), 0, "{a}");
    let built = s
        .execute("dax.aggregations", &json!({"enabled": true, "build": true}))
        .unwrap();
    assert!(built["total_rows"].as_u64().unwrap_or(0) > 0, "{built}");
    set_test_aggregations(None, None, false);
}

/// A query never builds aggregations: it scans the fact, and a background job builds them after
/// it; later queries use them, with the same results. New data while a job runs: its result is
/// dropped, never served.
#[test]
fn aggregations_build_in_the_background_off_the_query_path() {
    let (sp, mut s) = small();
    // background builds, whatever BICRAFT_AGG_SYNC says
    set_aggregation_config(
        &s,
        AggConfig {
            sync: Some(false),
            ..AggConfig::default()
        },
    );
    set_test_aggregations(Some(true), Some(0), true);
    let first = evaluate(&mut s, Q, true).unwrap();
    // what a server does once the answer is sent
    s.background_work();
    let a = aggs(&mut s);
    assert_eq!(
        a["hits"].as_u64().unwrap_or(0),
        0,
        "the first query is answered by the fact: {a}"
    );
    assert_eq!(a["jobs"].as_u64().unwrap_or(0), 1, "a job started after it: {a}");
    let mut answered = false;
    for _ in 0..60 {
        wait_jobs(&s);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let again = evaluate(&mut s, Q, true).unwrap();
        s.background_work();
        assert_eq!(again, first);
        if hits(&mut s) > 0 {
            answered = true;
            break;
        }
    }
    assert!(
        answered,
        "the background job's aggregations were never used: {}",
        aggs(&mut s)
    );
    // new data while a new job runs: the job is dropped with the old key
    super::super::inject_table(&s, "Ventes", sp.rows as usize, fact_rows(&sp, 78));
    let fresh = evaluate(&mut s, Q, true).unwrap();
    set_test_aggregations(Some(false), Some(0), true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let off = evaluate(&mut s, Q, true).unwrap();
    assert_eq!(fresh, off);
    assert_ne!(fresh, first);
    set_test_aggregations(None, None, false);
}

/// Real-file trial (local only, ignored): `BICRAFT_AGG_TRIAL=<project.pbip>` renders every page's
/// visual data without and with aggregations (built over the project's data, whatever its size)
/// and compares them; prints counts, sizes and times, never the data.
#[test]
#[ignore]
fn aggregations_real_file_trial() {
    let Ok(path) = bicraft_env::var("BICRAFT_AGG_TRIAL") else {
        println!("BICRAFT_AGG_TRIAL is not set: skipped");
        return;
    };
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let limits = crate::SnapshotLimits {
        data_budget_ms: 600_000,
        data_table_rows: usize::MAX,
        ..crate::SnapshotLimits::default()
    };
    let data = |s: &mut Session| -> (Vec<Value>, f64) {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let t = std::time::Instant::now();
        let snap = s.snapshot_with(&limits);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let mut out = Vec::new();
        for p in snap["report"]["pages"].as_array().into_iter().flatten() {
            for v in p["visuals"].as_array().into_iter().flatten() {
                out.push(v["data"].clone());
            }
        }
        (out, ms)
    };
    set_test_aggregations(Some(false), Some(0), false);
    // the first one reads and decodes the data: not compared
    let _ = data(&mut s);
    let (off, off_ms) = data(&mut s);
    set_test_aggregations(Some(true), Some(0), false);
    let built = s.execute("dax.aggregations", &json!({"build": true})).unwrap();
    let (on, on_ms) = data(&mut s);
    let (on_warm, warm_ms) = data(&mut s);
    set_test_aggregations(None, None, false);
    let evaluated = off.iter().filter(|d| !d.is_null()).count();
    let same = off.iter().zip(&on).filter(|(a, b)| a == b).count();
    let same_warm = off.iter().zip(&on_warm).filter(|(a, b)| a == b).count();
    let a = aggs(&mut s);
    let facts = built["facts"].as_array().cloned().unwrap_or_default();
    println!(
        "visuals {} (with data {evaluated}), identical with aggregations {same} (warm {same_warm}); \
         visual requirements {}; facts {}",
        off.len(),
        built["visuals"].as_array().map_or(0, Vec::len),
        facts.len()
    );
    for f in &facts {
        let aggs: Vec<String> = f["aggregations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| {
                format!(
                    "{} grain columns, {} rows, {} bytes, built {}",
                    x["grain"].as_array().map_or(0, Vec::len),
                    x["rows"],
                    x["bytes"],
                    x["built"]
                )
            })
            .collect();
        println!(
            "fact of {} rows: {} visuals, {} uncovered, plan {:.1} ms; aggregations: {aggs:?}",
            f["rows"],
            f["visuals"],
            f["uncovered"].as_array().map_or(0, Vec::len),
            f["plan_ms"].as_f64().unwrap_or(0.0)
        );
    }
    println!(
        "pages data: without {off_ms:.1} ms, with {on_ms:.1} ms (cold), {warm_ms:.1} ms (warm); build {:.1} ms; \
         scans answered by aggregations {} of {}",
        built["build_ms"].as_f64().unwrap_or(0.0),
        a["hits"],
        a["hits"].as_u64().unwrap_or(0) + a["misses"].as_u64().unwrap_or(0)
    );
    assert_eq!(same, off.len(), "visual data differ with aggregations");
}

/// Without aggregations (off, or every fact below the size floor), background work costs
/// nothing: after report edits and queries it takes no lock, synchronizes nothing and hashes no
/// model; with them, a query that wants some makes it work once.
#[test]
fn background_work_is_free_without_aggregations() {
    let (_, mut s) = small();
    set_test_aggregations(None, None, false);
    let page = |s: &mut Session, i: usize| {
        s.execute("page.add", &json!({"display_name": format!("Extra {i}")}))
            .unwrap();
        s.background_work();
    };
    for (on, min_rows) in [(false, Some(0)), (true, Some(usize::MAX))] {
        set_aggregation_config(
            &s,
            AggConfig {
                enabled: Some(on),
                min_rows,
                sync: Some(false),
            },
        );
        s.execute("dax.clear_cache", &json!({})).unwrap();
        evaluate(&mut s, Q, true).unwrap();
        s.background_work();
        let before = work_counters(&s);
        for i in 0..20 {
            page(&mut s, i + if on { 100 } else { 0 });
        }
        let after = work_counters(&s);
        assert_eq!(before.0, 0, "on {on}: background work took the lock");
        assert_eq!(after, before, "on {on}: report edits made background work");
    }
    // on, over a fact above the floor: the query wants aggregations, background work runs once
    set_aggregation_config(
        &s,
        AggConfig {
            enabled: Some(true),
            min_rows: Some(0),
            sync: Some(false),
        },
    );
    s.execute("dax.clear_cache", &json!({})).unwrap();
    evaluate(&mut s, Q, true).unwrap();
    s.background_work();
    s.background_work();
    assert_eq!(work_counters(&s).0, 1, "one query, one round of background work");
}

/// Every built aggregation: (name, id, reused).
fn built_tables(s: &mut Session) -> Vec<(String, u64, bool)> {
    aggs(s)["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| f["aggregations"].as_array().cloned().unwrap_or_default())
        .filter_map(|x| {
            Some((
                x["name"].as_str()?.to_string(),
                x["id"].as_u64()?,
                x["reused"].as_bool().unwrap_or(false),
            ))
        })
        .collect()
}

fn build_now(s: &mut Session) -> Value {
    s.execute("dax.aggregations", &json!({"build": true})).unwrap()
}

/// A report change keeps the aggregations it still selects (same instances, not rebuilt) and
/// builds only the new ones; a removed visual's aggregation goes; a model or data change
/// rebuilds them all. Results stay those of the fact throughout.
#[test]
fn aggregations_are_kept_across_report_changes() {
    let (sp, mut s) = small();
    set_test_aggregations(Some(true), Some(0), true);
    build_now(&mut s);
    let first = built_tables(&mut s);
    assert!(!first.is_empty());
    let ids = |t: &[(String, u64, bool)]| t.iter().map(|x| x.1).collect::<BTreeSet<u64>>();
    let first_ids = ids(&first);

    // a visual by month and region: a new grain
    s.execute("page.add", &json!({"display_name": "New"})).unwrap();
    let v = s
        .execute(
            "visual.add",
            &json!({"page": "New", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
            "fields": [{"role": "Values", "field": "Calendrier[Mois]"}, {"role": "Values", "field": "Magasin[Region]"},
                       {"role": "Values", "field": "[Qte]"}]}),
        )
        .unwrap();
    let report = build_now(&mut s);
    let second = built_tables(&mut s);
    let reused: Vec<_> = second.iter().filter(|x| x.2).collect();
    let fresh: Vec<_> = second.iter().filter(|x| !x.2).collect();
    assert!(!reused.is_empty(), "nothing kept: {report}");
    assert!(!fresh.is_empty(), "the new grain was not built: {report}");
    assert!(
        reused.iter().all(|x| first_ids.contains(&x.1)),
        "kept = the same instances"
    );
    assert!(fresh.iter().all(|x| !first_ids.contains(&x.1)), "new = built now");
    assert_eq!(
        report["built_tables"].as_u64(),
        Some(fresh.len() as u64),
        "{report}"
    );
    assert_eq!(
        report["reused_tables"].as_u64(),
        Some(reused.len() as u64),
        "{report}"
    );
    let q2 = "EVALUATE SUMMARIZECOLUMNS(Calendrier[Mois], Magasin[Region], \"q\", [Qte]) \
              ORDER BY Calendrier[Mois], Magasin[Region]";
    assert_same(&mut s, q2, "the new grain");
    assert_same(&mut s, Q, "a kept grain");
    // the same queries through the kept and new aggregations, warm, without a rebuild
    set_test_aggregations(Some(false), Some(0), true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let off = evaluate(&mut s, q2, true);
    set_test_aggregations(Some(true), Some(0), true);
    let on = evaluate(&mut s, q2, true);
    assert_eq!(on, off);

    // the visual removed: the aggregations only it needed go, the others stay
    let second = built_tables(&mut s);
    let second_ids = ids(&second);
    let visual = v["visual"].as_str().unwrap().to_string();
    s.execute("visual.remove", &json!({"page": "New", "visual": visual}))
        .unwrap();
    let report = build_now(&mut s);
    let third = built_tables(&mut s);
    let names = |t: &[(String, u64, bool)]| t.iter().map(|x| x.0.clone()).collect::<BTreeSet<_>>();
    // kept: those of the second set selected again; built: only grains the second set had not
    // (the planner may merge grains differently once the visual is there)
    let second_names = names(&second);
    assert!(third.iter().any(|x| x.2), "{report}");
    assert!(
        third.iter().all(|x| if x.2 {
            second_ids.contains(&x.1)
        } else {
            !second_names.contains(&x.0)
        }),
        "{report}"
    );
    assert_eq!(names(&third), names(&first), "back to the first set: {report}");
    assert_eq!(
        report["kept_for_reuse"].as_u64(),
        Some(0),
        "the dropped ones are not kept"
    );

    // a model change: every aggregation is rebuilt
    s.execute(
        "column.set",
        &json!({"table": "Ventes", "name": "Montant", "description": "changed"}),
    )
    .unwrap();
    let report = build_now(&mut s);
    let fourth = built_tables(&mut s);
    assert_eq!(report["reused_tables"].as_u64(), Some(0), "{report}");
    assert!(fourth.iter().all(|x| !ids(&third).contains(&x.1)));

    // new data: every aggregation is rebuilt
    super::super::inject_table(&s, "Ventes", sp.rows as usize, fact_rows(&sp, 79));
    let report = build_now(&mut s);
    let fifth = built_tables(&mut s);
    assert_eq!(report["reused_tables"].as_u64(), Some(0), "{report}");
    assert!(fifth.iter().all(|x| !ids(&fourth).contains(&x.1)));
    assert_same(&mut s, Q, "after new data");
    set_test_aggregations(None, None, false);
}

/// The background job keeps the aggregations a report change still selects as well.
#[test]
fn background_jobs_keep_aggregations_across_report_changes() {
    let (_, mut s) = small();
    set_aggregation_config(
        &s,
        AggConfig {
            sync: Some(false),
            ..AggConfig::default()
        },
    );
    set_test_aggregations(Some(true), Some(0), true);
    // waits for the background job of the last query's fact, then returns the report
    let settle = |s: &mut Session| -> Value {
        for _ in 0..60 {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            evaluate(s, Q, true).unwrap();
            s.background_work();
            let a = aggs(s);
            if a["jobs"].as_u64() == Some(0) && a["hits"].as_u64().unwrap_or(0) > 0 {
                return a;
            }
            wait_jobs(s);
        }
        panic!("the background job never finished: {}", aggs(s));
    };
    let first = settle(&mut s);
    assert!(first["built_tables"].as_u64().unwrap_or(0) > 0, "{first}");
    s.execute("page.add", &json!({"display_name": "New"})).unwrap();
    s.execute(
        "visual.add",
        &json!({"page": "New", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
        "fields": [{"role": "Values", "field": "Calendrier[Mois]"}, {"role": "Values", "field": "Magasin[Region]"},
                   {"role": "Values", "field": "[Qte]"}]}),
    )
    .unwrap();
    s.background_work();
    let second = settle(&mut s);
    assert!(second["reused_tables"].as_u64().unwrap_or(0) > 0, "{second}");
    set_test_aggregations(None, None, false);
}

/// Two evaluations of `q` at once on the shared session, standing together at a gate (one
/// holds the main state, the other forks): their answers.
fn at_once(s: &Session, q: &str, gate: &str) -> Vec<Result<Value, String>> {
    let g = super::super::test_gate::Gate::new(gate, 2);
    let text = format!("{q} // gate:{gate}");
    let out: Vec<Result<Value, String>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..2)
            .map(|_| {
                let text = text.as_str();
                sc.spawn(move || {
                    // the session's setting, with the size caps of small test facts lifted
                    set_test_aggregations(None, None, true);
                    s.execute_shared(
                        "dax.evaluate",
                        &json!({"query": text, "max_rows": 1_000_000, "timeout_ms": 600_000}),
                        None,
                    )
                    .map(|mut v| {
                        if let Some(o) = v.as_object_mut() {
                            o.remove("elapsed_ms");
                        }
                        v
                    })
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(!g.timed_out(), "the two evaluations did not run at the same time");
    super::super::test_gate::remove(&g);
    out
}

/// An evaluation running beside the session's answers from the aggregations the session built
/// (the same answers, its hits counted with the session's), and never from aggregations of
/// an older model: after a measure change both answer from the new one.
#[test]
fn forks_answer_from_the_built_aggregations() {
    let (_, mut s) = small();
    // the session's own setting: the threads below see it (the test overrides are per thread)
    set_aggregation_config(
        &s,
        AggConfig {
            enabled: Some(true),
            min_rows: Some(0),
            sync: Some(false),
        },
    );
    let reference = assert_same(&mut s, Q, "first");
    set_test_aggregations(None, None, true);
    // one evaluation alone: the hits it counts
    // (the storage engine's result cache answers a repeated query without the aggregations:
    // emptied before each measured evaluation)
    let clear = |s: &mut Session| s.execute("dax.clear_cache", &json!({})).unwrap();
    let h0 = hits(&mut s);
    clear(&mut s);
    assert_eq!(evaluate(&mut s, Q, true).unwrap(), reference);
    let h1 = hits(&mut s);
    let one = h1 - h0;
    assert!(one > 0, "the query is answered from an aggregation");
    // two at once: what they need is read once for both
    let forks = s.preview.fork_counters().0;
    clear(&mut s);
    for r in at_once(&s, Q, "aggs1") {
        assert_eq!(r.unwrap(), reference);
    }
    assert_eq!(s.preview.fork_counters().0, forks + 1, "one ran on a fork");
    // one on a fork, beside an evaluation that needs none of it: it answers from the aggregations by itself
    clear(&mut s);
    let h2 = hits(&mut s);
    let hold = super::super::test_gate::Gate::new("aggs0", usize::MAX);
    std::thread::scope(|sc| {
        let ask = |q: &str| s.execute_shared("dax.evaluate", &json!({ "query": q }), None);
        let holder = sc.spawn(move || ask("EVALUATE ROW(\"x\", 1) // gate:aggs0"));
        while hold.arrived() == 0 {
            std::thread::yield_now();
        }
        assert_eq!(ask(Q).unwrap()["results"], reference["results"]);
        hold.open();
        holder.join().unwrap().unwrap();
    });
    super::super::test_gate::remove(&hold);
    assert_eq!(s.preview.fork_counters().0, forks + 2, "it ran on a fork");
    // the next evaluation takes the fork's counters over (at once, or from the waiting list)
    evaluate(&mut s, "EVALUATE ROW(\"x\", 1)", true).unwrap();
    let counted = hits(&mut s) - h2;
    assert!(
        counted >= one,
        "the fork answered from the aggregations too: {counted} < {one}"
    );
    // a model change: the aggregations of the old model answer nowhere
    s.execute(
        "measure.set",
        &json!({"name": "CA", "expression": "SUM(Ventes[Quantite])"}),
    )
    .unwrap();
    set_test_aggregations(Some(false), Some(0), true);
    let fact = evaluate(&mut s, Q, true).unwrap();
    set_test_aggregations(None, None, true);
    assert_ne!(fact, reference);
    // built again for the new model, then two at once
    s.execute("dax.aggregations", &json!({"build": true})).unwrap();
    assert_eq!(evaluate(&mut s, Q, true).unwrap(), fact);
    for r in at_once(&s, Q, "aggs2") {
        assert_eq!(r.unwrap(), fact, "after the change");
    }
    set_aggregation_config(&s, AggConfig::default());
    set_test_aggregations(None, None, false);
}

/// The bench's distinct counts under a filter or a grouping on another table (Q07, Q18 at
/// 100 M): a bitmap of the customers met per row of a small aggregation, under the real size
/// rule (the grain region × customer would be close to the fact's size). Identical to the fact,
/// and answered by the aggregations.
#[test]
fn aggregations_count_distinct_values_under_other_filters() {
    let sp = Spec {
        rows: 150_000,
        ..big_spec()
    };
    let mut s = model(&sp, 41);
    add_report(&mut s);
    let run =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run(
        &mut s,
        "report_measure.add",
        json!({"table": "Ventes", "name": "Clients actifs",
            "expression": "COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", [Lignes]), Calendrier[Annee] = 2022))"}),
    );
    run(&mut s, "page.add", json!({"display_name": "Actifs"}));
    run(
        &mut s,
        "visual.add",
        json!({"page": "Actifs", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
            "fields": [{"role": "Values", "field": "[Clients actifs]"}]}),
    );
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Nb clients]) ORDER BY Magasin[Region]",
        "DEFINE VAR f = TREATAS({\"R1\", \"R2\"}, Magasin[Region]) EVALUATE ROW(\"d\", CALCULATE([Nb clients], f))",
        "EVALUATE ROW(\"d\", CALCULATE([Nb clients], Calendrier[Annee] = 2022))",
        // the bench's Q18 (its report card shows the measure)
        "EVALUATE ROW(\"d\", COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", [Lignes]), Calendrier[Annee] = 2022)))",
    ] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        set_test_aggregations(Some(false), Some(0), false);
        let off = evaluate(&mut s, q, true);
        set_test_aggregations(Some(true), Some(0), false);
        build_now(&mut s);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = hits(&mut s);
        let on = evaluate(&mut s, q, true);
        assert_eq!(on, off, "distinct count from the aggregations: {q}");
        assert!(
            hits(&mut s) > before,
            "not answered by an aggregation: {q}\n{}",
            aggs(&mut s)
        );
    }
    let a = aggs(&mut s);
    assert!(a.to_string().contains("(distinct"), "{a}");
    set_test_aggregations(None, None, false);
}

/// A fresh folder for the aggregations kept on disk by one test.
fn kept_dir(name: &str) -> crate::tempdir::TempDir {
    crate::tempdir::TempDir::new(&format!("aggs-{name}"))
}

fn files_in(d: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(d)
        .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Aggregations built by one session are read back by the next one over the same data and model
/// (nothing built again, same answers); a damaged or truncated file, other data, another model or
/// another language make them be built again.
#[test]
fn aggregations_are_kept_between_sessions() {
    use super::storage::aggs::disk::{load, set_test_dir};
    let dir = kept_dir("sessions");
    let sp = Spec {
        rows: 3_000,
        ..big_spec()
    };
    // with rows per code (a real-number column of few values, `MEDIAN`) and a distinct count
    // over the rows where a summed column is not blank
    let session = |sp: &Spec| {
        let mut s = model(sp, 31);
        super::super::inject_table(&s, "Ventes", sp.rows as usize, fact_rows_few_reals(sp, 31));
        add_report(&mut s);
        add_spread_report(&mut s);
        s.execute(
            "measure.add",
            &json!({"table": "Ventes", "name": "Clients payants",
                "expression": "COUNTROWS(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", [Poids total]))"}),
        )
        .unwrap();
        s.execute(
            "visual.add",
            &json!({"page": "Spread", "visual_type": "tableEx", "x": 0, "y": 400, "width": 200, "height": 100,
                "fields": [{"role": "Values", "field": "Magasin[Region]"}, {"role": "Values", "field": "[Clients payants]"}]}),
        )
        .unwrap();
        s
    };
    let report = |s: &mut Session| {
        let a = build_now(s);
        (
            a["built_tables"].as_u64().unwrap_or(0),
            a["reused_tables"].as_u64().unwrap_or(0),
        )
    };
    let qs = [
        Q,
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Nb clients]) ORDER BY Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"m\", [Poids med], \"p\", [Poids total]) ORDER BY Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Clients payants]) ORDER BY Magasin[Region]",
    ];
    let answers = |s: &mut Session| -> Vec<Value> {
        qs.iter()
            .map(|q| {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                evaluate(s, q, true).unwrap()
            })
            .collect()
    };
    set_test_aggregations(Some(true), Some(0), true);
    set_test_dir(Some(dir.to_path_buf()), Some(7));
    // session 1 builds and writes them
    let mut s1 = session(&sp);
    let (built, _) = report(&mut s1);
    assert!(built > 0);
    let want = answers(&mut s1);
    let files = files_in(&dir);
    assert_eq!(files.len(), 1, "one file per fact: {files:?}");
    // session 2 reads them back
    let mut s2 = session(&sp);
    let (built, reused) = report(&mut s2);
    assert_eq!(built, 0, "{}", aggs(&mut s2));
    assert!(reused > 0);
    let h = hits(&mut s2);
    assert_eq!(answers(&mut s2), want);
    assert!(hits(&mut s2) > h, "answered from the kept aggregations");
    let kept = aggs(&mut s2).to_string();
    assert!(
        kept.contains("\"histograms\":[\"'Ventes'[Poids]") && kept.contains("where 'Ventes'[Poids]"),
        "rows per code and conditioned bitmaps read back: {kept}"
    );
    // a damaged byte: dropped, built again, written again
    let f = files.first().unwrap().clone();
    let mut bytes = std::fs::read(&f).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x5a;
    std::fs::write(&f, &bytes).unwrap();
    let mut s3 = session(&sp);
    let (built, reused) = report(&mut s3);
    assert!(built > 0 && reused == 0, "a damaged file is not read");
    assert_eq!(answers(&mut s3), want);
    // truncated: likewise
    let bytes = std::fs::read(&f).unwrap();
    std::fs::write(&f, &bytes[..bytes.len() / 3]).unwrap();
    let mut s4 = session(&sp);
    let (built, _) = report(&mut s4);
    assert!(built > 0, "a truncated file is not read");
    assert_eq!(answers(&mut s4), want);
    // too short to hold a CRC: not read, and removed like the others
    let short = dir.join("short.aggs");
    std::fs::write(&short, b"BC").unwrap();
    assert!(load(&short, 1, &mut |_, _| None).is_none());
    assert!(!short.exists(), "a file of two bytes is removed");
    // other data (another identity): built again
    set_test_dir(Some(dir.to_path_buf()), Some(8));
    let mut s5 = session(&sp);
    let (built, reused) = report(&mut s5);
    assert!(built > 0 && reused == 0);
    // another structure (a relationship made inactive): built again; a measure added is not one
    set_test_dir(Some(dir.to_path_buf()), Some(7));
    let mut s6 = session(&sp);
    s6.execute(
        "measure.add",
        &json!({"table": "Ventes", "name": "Autre", "expression": "SUM(Ventes[Quantite]) * 2"}),
    )
    .unwrap();
    let (built, _) = report(&mut s6);
    assert_eq!(built, 0, "a new measure keeps what was kept");
    let mut s7 = session(&sp);
    s7.execute(
        "relationship.set",
        &json!({"from": "Ventes[MagasinKey]", "to": "Magasin[MagasinKey]", "cross_filter": "both"}),
    )
    .unwrap();
    let (built, reused) = report(&mut s7);
    assert!(built > 0 && reused == 0);
    // a language that orders texts its own way is another structure too
    let in_language = |culture: &str| {
        let mut m = s7.model.clone().unwrap();
        m.culture = Some(culture.to_string());
        super::storage::aggs::structure_hash(&m)
    };
    assert_ne!(in_language("tr-TR"), in_language("en-US"));
    set_test_dir(None, None);
    set_test_aggregations(None, None, false);
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// `Sales`, 2,000 rows of a CSV file, saved in `dir` as a `.pbix` then as a project, which is the one open.
fn sales(dir: &std::path::Path) -> Session {
    let csv = dir.join("sales.csv");
    let rows: String = (0..2_000).map(|i| format!("{},{}\n", i % 7, i % 50)).collect();
    std::fs::write(&csv, format!("Shop,Qty\n{rows}")).unwrap();
    let m = format!(
        "let S = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{{\"Shop\", Int64.Type}}, {{\"Qty\", Int64.Type}}}}) in T",
        csv.display().to_string().replace('\\', "\\\\")
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Computed"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": m, "data_root": dir}),
    );
    run(&mut s, "file.save_as", json!({"path": dir.join("a.pbix")}));
    run(&mut s, "file.save_as", json!({"path": dir.join("p.pbip")}));
    s
}

/// Adds to [`sales`] the calculated column `Worth`, its sum `[Total]`, and a visual of it by shop.
fn add_worth(s: &mut Session, expression: &str) {
    let measure = |name: &str, x: &str| json!({"table": "Sales", "name": name, "expression": x});
    run(s, "measure.add", measure("Rate", "2"));
    run(s, "column.add", measure("Worth", expression));
    run(s, "measure.add", measure("Total", "SUM(Sales[Worth])"));
    run(s, "page.add", json!({"display_name": "P"}));
    run(
        s,
        "visual.add",
        json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 300,
            "fields": [{"role": "Values", "field": "Sales[Shop]"}, {"role": "Values", "field": "[Total]"}]}),
    );
}

const WORTH: &str = "EVALUATE SUMMARIZECOLUMNS(Sales[Shop], \"t\", [Total]) ORDER BY Sales[Shop]";

/// A column computed in the session that reads the day has the values of today in the aggregations built behind too.
#[test]
fn background_jobs_read_the_day_as_the_session_does() {
    let dir = kept_dir("day");
    sales(&dir);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": dir.join("a.pbix")}));
    add_worth(&mut s, "YEAR(TODAY())");
    set_aggregation_config(
        &s,
        AggConfig {
            sync: Some(false),
            ..AggConfig::default()
        },
    );
    set_test_aggregations(Some(true), Some(0), true);
    let first = evaluate(&mut s, WORTH, true).unwrap();
    s.background_work();
    let mut answered = false;
    for _ in 0..60 {
        wait_jobs(&s);
        run(&mut s, "dax.clear_cache", json!({}));
        assert_eq!(evaluate(&mut s, WORTH, true).unwrap(), first);
        s.background_work();
        if hits(&mut s) > 0 {
            answered = true;
            break;
        }
    }
    let a = aggs(&mut s);
    set_test_aggregations(None, None, false);
    assert!(answered, "the aggregations were never used: {a}");
}

/// A column computed in the session is of the model, not of the stored data: another measure under the same formula gives
/// it other values, which nothing kept between sessions may answer for.
#[test]
fn aggregations_of_a_column_computed_here_go_with_the_measure_it_reads() {
    use super::storage::aggs::disk::set_test_dir;
    let dir = kept_dir("computed");
    let mut s = sales(&dir);
    add_worth(&mut s, "Sales[Qty] * [Rate]");
    run(&mut s, "file.save", json!({}));
    set_test_aggregations(Some(true), Some(0), true);
    set_test_dir(Some(dir.join("kept")), None);
    let opened = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": dir.join("p.pbip")}));
        s
    };
    let mut s = opened();
    build_now(&mut s);
    let twice = evaluate(&mut s, WORTH, true).unwrap();
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Rate", "expression": "3"}),
    );
    run(&mut s, "file.save", json!({}));
    let mut s = opened();
    build_now(&mut s);
    let thrice = evaluate(&mut s, WORTH, true).unwrap();
    set_test_aggregations(Some(false), Some(0), true);
    set_test_dir(None, None);
    let want = evaluate(&mut opened(), WORTH, true).unwrap();
    set_test_aggregations(None, None, false);
    assert_ne!(want, twice);
    assert_eq!(thrice, want);
}

/// The files of a project written again under the size and the time they had are other data: what was kept is not theirs.
#[cfg(unix)]
#[test]
fn a_project_written_again_under_its_former_time_is_other_data() {
    let dir = kept_dir("marks");
    drop(sales(&dir));
    let identity = |s: &Session| {
        let mut st = s.preview.lock();
        st.sync(s);
        crate::preview::data_identity(s, &mut st)
    };
    let opened = || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": dir.join("p.pbip")}));
        run(
            &mut s,
            "dax.evaluate",
            json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Sales))"}),
        );
        s
    };
    let (s, known) = (opened(), opened());
    let was = identity(&known).unwrap();
    assert_eq!(identity(&opened()), Some(was));
    let files = crate::preview::project_files(&s);
    assert!(!files.is_empty());
    for f in &files {
        let (bytes, at) = (
            std::fs::read(f).unwrap(),
            std::fs::metadata(f).unwrap().modified().unwrap(),
        );
        std::fs::remove_file(f).unwrap();
        std::fs::write(f, bytes).unwrap();
        let again = std::fs::File::options().append(true).open(f).unwrap();
        again.set_modified(at).unwrap();
    }
    assert!(identity(&opened()).is_some_and(|id| id != was));
    // the session that read the rows before cannot tell whose they are
    assert_eq!(identity(&s), None);
}

/// Two threads that keep the same file at once write each its own, and the last one done stays, whole.
#[test]
fn two_writers_of_one_kept_file_do_not_share_it() {
    use super::storage::aggs::disk::Place;
    let dir = kept_dir("two-writers");
    let place = Place::of(&Session::new(), &dir, 1, 2, "sales");
    place
        .put(|mine| {
            std::fs::write(mine, "the first, begun")?;
            place.put(|other| std::fs::write(other, "the second"))?;
            assert_eq!(std::fs::read_to_string(&place.path)?, "the second");
            assert_eq!(std::fs::read_to_string(mine)?, "the first, begun");
            Ok(())
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(&place.path).unwrap(), "the first, begun");
    assert_eq!(files_in(&dir).len(), 1);
}

/// A file of aggregations damaged anywhere, its CRC-32 made right as no damage does: each question has an answer, never a
/// fault, whatever the numbers in it.
#[test]
fn damaged_aggregations_with_a_right_crc_never_fault() {
    use super::storage::aggs::disk::set_test_dir;
    let dir = kept_dir("right-crc");
    let sp = Spec {
        rows: 600,
        ..big_spec()
    };
    let mut s = model(&sp, 31);
    let facts = || fact_rows_few_reals(&sp, 31);
    super::super::inject_table(&s, "Ventes", sp.rows as usize, facts());
    add_report(&mut s);
    add_spread_report(&mut s);
    set_test_aggregations(Some(true), Some(0), true);
    set_test_dir(Some(dir.to_path_buf()), Some(7));
    build_now(&mut s);
    let [file] = files_in(&dir).try_into().unwrap();
    let good = std::fs::read(&file).unwrap();
    let mut r = Rng(0x0968);
    let cases = std::env::var("BICRAFT_FUZZ_CASES").ok();
    let cases: usize = cases.and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut read = 0;
    for case in 0..cases {
        let mut bad = good.clone();
        for _ in 0..1 + r.below(3) {
            let at = r.below(good.len() as u64 / 8 - 1) as usize * 8;
            // (a number of the file, one near it, or one that lies)
            let n = u64::from_le_bytes(bad[at..at + 8].try_into().unwrap());
            let n = match r.below(4) {
                0 => n ^ 1 << r.below(64),
                1 => n.wrapping_add(1),
                2 => u64::MAX,
                _ => r.below(9),
            };
            bad[at..at + 8].copy_from_slice(&n.to_le_bytes());
        }
        std::fs::write(&file, crate::preview::crc_file::with_its_crc(&bad)).unwrap();
        // the same data once more: what the session holds of its aggregations goes, the file is read
        super::super::inject_table(&s, "Ventes", sp.rows as usize, facts());
        read += usize::from(build_now(&mut s)["reused_tables"].as_u64() > Some(0));
        for q in [
            Q,
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Nb clients])",
            "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"m\", [Poids med], \"p\", [Poids total])",
        ] {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            if let Err(e) = evaluate(&mut s, q, true) {
                assert!(!e.to_string().contains("internal error"), "case {case}, {q}: {e}");
            }
        }
    }
    println!("{read} files read of {cases}");
    assert!(read * 20 > cases, "{read}");
    set_test_dir(None, None);
    set_test_aggregations(None, None, false);
}

/// After a refresh the report's aggregations are built without waiting for a query to want
/// them (a job starts once the answer is sent, and works while the session is idle).
#[test]
fn aggregations_build_eagerly_after_a_refresh() {
    let (_, mut s) = small();
    set_aggregation_config(
        &s,
        AggConfig {
            sync: Some(false),
            ..AggConfig::default()
        },
    );
    set_test_aggregations(Some(true), Some(0), true);
    // what `model.refresh` does once it succeeded, then what a server does after the answer
    s.preview.refreshed();
    s.background_work();
    let a = aggs(&mut s);
    assert!(
        a["jobs"].as_u64().unwrap_or(0) >= 1,
        "no job started after the refresh: {a}"
    );
    // the first query once the job is done is answered by its aggregations
    let mut answered = false;
    for _ in 0..60 {
        wait_jobs(&s);
        let jobs_left = aggs(&mut s)["jobs"].as_u64().unwrap_or(0);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        evaluate(&mut s, Q, true).unwrap();
        s.background_work();
        if hits(&mut s) > 0 {
            answered = true;
            break;
        }
        assert!(jobs_left > 0 || hits(&mut s) > 0, "{}", aggs(&mut s));
    }
    assert!(answered, "{}", aggs(&mut s));
    set_test_aggregations(None, None, false);
}

/// Distinct counts reached through a measure: `COUNTROWS(SUMMARIZECOLUMNS(T[g], "n", [M]))` in a
/// measure the query (or a visual) shows, grouped and filtered on other tables. When `[M]` sums a
/// column with blank values, the groups whose sum is blank are not counted: the bitmaps kept over
/// the rows where that column is not blank answer it. Identical to the fact, and answered by the
/// aggregations where no group is left out.
#[test]
fn aggregations_count_distinct_values_through_a_measure() {
    // (10,000 customers: both bitmaps of the grain fit the size rule, half a byte per fact row)
    let sp = Spec {
        rows: 150_000,
        customers: 10_000,
        ..big_spec()
    };
    let mut s = model(&sp, 43);
    add_report(&mut s);
    let run =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    for (name, dax) in [
        (
            "Clients actifs",
            "COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", [Lignes]), Calendrier[Annee] = 2022))",
        ),
        // `[CA]` sums `Montant`, which has blank values
        (
            "Clients payants",
            "COUNTROWS(SUMMARIZECOLUMNS(Ventes[ClientKey], \"n\", [CA]))",
        ),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Ventes", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "page.add", json!({"display_name": "Clients"}));
    run(
        &mut s,
        "visual.add",
        json!({"page": "Clients", "visual_type": "tableEx", "x": 0, "y": 0, "width": 200, "height": 100,
            "fields": [{"role": "Values", "field": "Magasin[Region]"},
                {"role": "Values", "field": "[Clients actifs]"},
                {"role": "Values", "field": "[Clients payants]"}]}),
    );
    for q in [
        "EVALUATE ROW(\"d\", [Clients actifs])",
        "EVALUATE ROW(\"d\", [Clients payants])",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Clients actifs]) ORDER BY Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"d\", [Clients payants]) ORDER BY Magasin[Region]",
        "DEFINE VAR f = TREATAS({\"R1\", \"R3\"}, Magasin[Region]) EVALUATE ROW(\"d\", CALCULATE([Clients payants], f))",
    ] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        set_test_aggregations(Some(false), Some(0), false);
        let off = evaluate(&mut s, q, true);
        set_test_aggregations(Some(true), Some(0), false);
        build_now(&mut s);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = hits(&mut s);
        let on = evaluate(&mut s, q, true);
        assert!(off.is_ok(), "{q}: {off:?}");
        assert_eq!(on, off, "distinct count through a measure: {q}");
        // (by group under a condition, and where a sum that is blank leaves a group out, the facts are scanned: G1058)
        assert!(
            hits(&mut s) > before || q.contains("payants") || q.contains("Region"),
            "not answered by an aggregation: {q}
{}",
            aggs(&mut s)
        );
    }
    let a = aggs(&mut s);
    assert!(a.to_string().contains("where 'Ventes'[Montant]"), "{a}");
    set_test_aggregations(None, None, false);
}

/// Fact rows whose `Poids` is a real number of few values (some negative, some blank): the
/// storage engine sums it from a histogram per group, which the aggregations can rebuild.
fn fact_rows_few_reals(sp: &Spec, seed: u64) -> Vec<(String, super::super::store::ColData)> {
    let mut rows = fact_rows(sp, seed);
    let mut r = Rng(seed ^ 0x5EED);
    let poids: Vec<CellValue> = (0..sp.rows)
        .map(|_| {
            if r.below(8) == 0 {
                CellValue::Null
            } else {
                CellValue::Real((r.below(37) as f64 - 11.0) / 7.0 + 1.0e-3)
            }
        })
        .collect();
    let quantite: Vec<CellValue> = (0..sp.rows)
        .map(|_| {
            if r.below(10) == 0 {
                CellValue::Null
            } else {
                CellValue::Int(r.below(13) as i64 - 3)
            }
        })
        .collect();
    for (name, c) in rows.iter_mut() {
        if name == "Poids" {
            *c = packed(col(poids.clone()), 4096);
        }
        if name == "Quantite" {
            *c = packed(col(quantite.clone()), 4096);
        }
    }
    rows
}

/// Adds the spread measures and a visual that shows them.
fn add_spread_report(s: &mut Session) {
    let run =
        |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    for (name, dax) in [
        ("Poids med", "MEDIAN(Ventes[Poids])"),
        ("Poids sd", "STDEV.S(Ventes[Poids])"),
        ("Poids var", "VAR.P(Ventes[Poids])"),
        ("Qte med", "MEDIAN(Ventes[Quantite])"),
        ("Qte sdp", "STDEV.P(Ventes[Quantite])"),
        ("Qte var", "VAR.S(Ventes[Quantite])"),
        ("Poids moyen", "AVERAGE(Ventes[Poids])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Ventes", "name": name, "expression": dax}),
        );
    }
    run(s, "page.add", json!({"display_name": "Spread"}));
    let fields: Vec<Value> = [
        "Magasin[Region]",
        "Produit[Categorie]",
        "Calendrier[Annee]",
        "[Poids total]",
        "[Poids moyen]",
        "[Poids med]",
        "[Poids sd]",
        "[Poids var]",
        "[Qte med]",
        "[Qte sdp]",
        "[Qte var]",
    ]
    .iter()
    .map(|f| json!({"role": "Values", "field": f}))
    .collect();
    run(
        s,
        "visual.add",
        json!({"page": "Spread", "visual_type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 300,
            "fields": fields}),
    );
}

/// Real-number sums and averages, `MEDIAN`, `STDEV.S/P` and `VAR.S/P` are answered from the rows
/// per code an aggregation keeps per row, with exactly the scan's results (the same histogram
/// per group, so the same bits): random groupings and filters over random data, cold and warm.
#[test]
fn aggregations_answer_real_sums_and_spread_as_the_fact() {
    const GROUPS: &[&str] = &["Magasin[Region]", "Produit[Categorie]", "Calendrier[Annee]"];
    const ITEMS: &[&str] = &[
        "[Poids total]",
        "[Poids moyen]",
        "[Poids med]",
        "[Poids sd]",
        "[Poids var]",
        "[Qte med]",
        "[Qte sdp]",
        "[Qte var]",
        "SUM(Ventes[Poids])",
        "STDEV.P(Ventes[Poids])",
        "VAR.S(Ventes[Quantite])",
    ];
    let mut answered = 0u64;
    let mut done = 0usize;
    for seed in [101u64, 102, 103] {
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 20_000 + r.below(20_000),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        super::super::inject_table(&s, "Ventes", sp.rows as usize, fact_rows_few_reals(&sp, seed));
        add_report(&mut s);
        add_spread_report(&mut s);
        for _ in 0..12 {
            let mut groups: Vec<&str> = GROUPS.iter().copied().filter(|_| r.below(2) == 0).collect();
            if groups.is_empty() && r.below(2) == 0 {
                groups.push(GROUPS[r.below(GROUPS.len() as u64) as usize]);
            }
            let mut items: Vec<String> = Vec::new();
            for _ in 0..1 + r.below(3) {
                let it = ITEMS[r.below(ITEMS.len() as u64) as usize];
                items.push(format!("\"i{}\", {it}", items.len()));
            }
            let filter = match r.below(4) {
                0 => Some(format!(
                    "TREATAS({{\"R{}\", \"R{}\"}}, Magasin[Region])",
                    1 + r.below(4),
                    1 + r.below(4)
                )),
                1 => Some(format!("TREATAS({{{}}}, Calendrier[Annee])", 2021 + r.below(2))),
                _ => None,
            };
            let q = if groups.is_empty() {
                let row = items.join(", ");
                match &filter {
                    Some(f) => format!(
                        "EVALUATE ROW(\"x\", CALCULATE({}, {f}))",
                        ITEMS[r.below(ITEMS.len() as u64) as usize]
                    ),
                    None => format!("EVALUATE ROW({row})"),
                }
            } else {
                let mut args: Vec<String> = groups.iter().map(|g| g.to_string()).collect();
                if let Some(f) = &filter {
                    args.push(f.clone());
                }
                args.extend(items.iter().cloned());
                format!(
                    "EVALUATE SUMMARIZECOLUMNS({}) ORDER BY {}",
                    args.join(", "),
                    groups.join(", ")
                )
            };
            let before = hits(&mut s);
            assert_same(&mut s, &q, &format!("seed {seed}"));
            answered += hits(&mut s).saturating_sub(before);
            done += 1;
        }
        let a = aggs(&mut s);
        assert!(
            a.to_string().contains("\"histograms\":[\""),
            "no rows per code kept: {a}"
        );
    }
    set_test_aggregations(None, None, false);
    assert!(
        answered as usize * 2 >= done,
        "too few scans answered by aggregations: {answered} of {done} queries"
    );
}

/// A real-number column of many values keeps no rows per code (they would be as many as the
/// fact's rows): its sums stay on the fact, identical.
#[test]
fn aggregations_leave_sums_of_many_real_values_to_the_fact() {
    let sp = Spec {
        rows: 20_000,
        ..big_spec()
    };
    let mut s = model(&sp, 57);
    add_report(&mut s);
    add_spread_report(&mut s);
    for q in [
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"p\", [Poids total], \"m\", [Poids med]) ORDER BY Magasin[Region]",
        "EVALUATE ROW(\"p\", [Poids total], \"s\", [Poids sd])",
    ] {
        assert_same(&mut s, q, "many reals");
    }
    let a = aggs(&mut s);
    let hists: Vec<Value> = a["facts"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|f| f["aggregations"].as_array().cloned().unwrap_or_default())
        .map(|x| x["histograms"].clone())
        .collect();
    assert!(
        hists.iter().all(|h| !h.to_string().contains("Poids")),
        "rows per code kept for a column of many values: {a}"
    );
    set_test_aggregations(None, None, false);
}

/// Nothing is begun in the background while a file is written: it would hold the columns whose room the save needs.
#[test]
fn a_session_is_not_idle_while_it_writes() {
    let p: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    p.set_limit(Some(1 << 20));
    let activity = super::storage::aggs::Activity::default();
    while !activity.is_idle(p) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let writing = p.enter_write();
    assert!(!activity.is_idle(p));
    drop(writing);
    assert!(activity.is_idle(p));
}

/// The aggregations hold none of the columns they were made of: these are let go of for a question or a save that lacks room, and
/// the aggregations answer all the same. Held, they left a session refused the save that one just opened did.
#[test]
fn aggregations_let_go_of_the_columns_they_were_made_of() {
    let sp = Spec {
        rows: 20_000,
        ..big_spec()
    };
    let mut s = model(&sp, 57);
    add_report(&mut s);
    let q = "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"m\", [CA], \"l\", MIN(Ventes[Montant])) ORDER BY Magasin[Region]";
    assert_same(&mut s, q, "answered from the aggregations");
    let a = aggs(&mut s);
    assert!(a.to_string().contains("\"built\":true"), "{a}");
    let st = s.preview.lock();
    let (_, Ok(table)) = &st.literal["ventes"] else {
        panic!("the table has no rows")
    };
    let column = &table.columns["montant"];
    assert_eq!(
        std::sync::Arc::strong_count(column),
        1,
        "held by the session alone"
    );
    drop(st);
    set_test_aggregations(None, None, false);
}

/// The classes of values by several codes are those of the lists of codes, numbered as they are first met: over few
/// codes and over so many that their pairs have no table.
#[test]
fn classes_are_those_of_the_lists_of_codes() {
    use super::storage::aggs::classes_of;
    let mut seed = 7u32;
    let mut draw = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) % below
    };
    for (card, widths) in [
        (0, &[3u32][..]),
        (5, &[]),
        (4_000, &[7, 3]),
        (4_000, &[1, 60_000, 900]),
        (4_000, &[50, 16_000_000, 2, 9]),
    ] {
        let columns: Vec<Vec<u32>> = widths
            .iter()
            .map(|w| (0..card).map(|_| draw(*w)).collect())
            .collect();
        let mut met: Vec<Vec<u32>> = Vec::new();
        let mut of = std::collections::HashMap::new();
        let want: Vec<u32> = (0..card)
            .map(|i| {
                let codes: Vec<u32> = columns.iter().map(|c| c[i]).collect();
                *of.entry(codes.clone()).or_insert_with(|| {
                    met.push(codes);
                    met.len() as u32 - 1
                })
            })
            .collect();
        assert_eq!(classes_of(card, &columns), (want, met.len()), "{card} {widths:?}");
    }
}

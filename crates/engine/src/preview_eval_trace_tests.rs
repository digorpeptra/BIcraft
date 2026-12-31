//! The query detail (`preview_eval_trace.rs`, `dax.evaluate {detail: true}`) on the engine
//! bench's star schema: the column store's requests are listed with their table, columns,
//! filters and rows, a repeat is answered from the cache, and the trace never outlives its query.
//! Only the structure is checked, never a duration.

use serde_json::{Value, json};

use super::storage_tests::star_with;
use crate::Session;

fn detailed(s: &mut Session, q: &str) -> Value {
    let r =
        super::query::without_time_budget(|| s.execute("dax.evaluate", &json!({"query": q, "detail": true})));
    match r {
        Ok(v) => v["detail"].clone(),
        Err(e) => panic!("{q}: {e}"),
    }
}

fn requests(d: &Value) -> Vec<Value> {
    d["requests"].as_array().cloned().unwrap_or_default()
}

/// The request that aggregates `col` (`'Table'[Column]`) at the top level.
fn aggregate_of(d: &Value, col: &str) -> Option<Value> {
    requests(d).into_iter().find(|r| {
        r["kind"] == "aggregate"
            && r["level"] == 0
            && r["columns"]
                .as_array()
                .is_some_and(|c| c.iter().any(|x| x == col))
    })
}

const BY_CATEGORY: &str =
    "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"CA\", [CA]) ORDER BY Produit[Categorie]";

#[test]
fn query_detail_lists_the_column_store_requests() {
    let mut s = star_with(3_000, false, true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let d = detailed(&mut s, BY_CATEGORY);
    let agg = aggregate_of(&d, "'Ventes'[Montant]")
        .unwrap_or_else(|| panic!("no aggregation of the amount: {d:#}"));
    assert_eq!(agg["function"], "SUM");
    assert_eq!(agg["table"], "Ventes");
    assert_eq!(agg["cache"], "miss");
    assert_eq!(agg["answered"], true);
    // grouped by the category, through the product's relationship
    assert!(
        agg["group_by"]
            .as_array()
            .is_some_and(|g| g.iter().any(|x| x == "'Produit'[Categorie]")),
        "{agg:#}"
    );
    // it read the sales and returned one group per category (and the blank one) at most
    let scanned = agg["rows_scanned"].as_u64().unwrap_or(0);
    let returned = agg["rows_returned"].as_u64().unwrap_or(0);
    assert!(scanned >= 3_000, "{agg:#}");
    assert!(returned > 0 && returned < scanned, "{agg:#}");
    // the totals add up: the column store's part fits in the whole, and the rows it handed over
    // are counted
    let (total, storage) = (d["total_ms"].as_f64().unwrap(), d["storage_ms"].as_f64().unwrap());
    assert!(storage <= total, "{d:#}");
    assert!(d["storage_requests"].as_u64().unwrap_or(0) >= 1, "{d:#}");
    assert!(d["rows_scanned"].as_u64().unwrap_or(0) >= scanned, "{d:#}");
    assert!(d["rows_materialized"].as_u64().unwrap_or(0) >= returned, "{d:#}");
}

#[test]
fn query_detail_shows_a_repeat_answered_from_the_cache() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star_with(3_000, false, true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let first = detailed(&mut s, BY_CATEGORY);
    // the same query: its whole grouping is kept, one request answered by the cache
    let again = detailed(&mut s, BY_CATEGORY);
    let kept = requests(&again);
    assert!(
        kept.iter().any(|r| r["kind"] == "table" && r["cache"] == "hit"),
        "{again:#}"
    );
    assert!(again["cache_hits"].as_u64().unwrap_or(0) >= 1, "{again:#}");
    assert_eq!(again["rows_scanned"], 0, "{again:#}");
    assert!(first["rows_scanned"].as_u64().unwrap_or(0) > 0, "{first:#}");
    // another query over the same grouped scan: that scan is a cache hit, no row read again
    let other = detailed(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"Again\", SUM(Ventes[Montant]))",
    );
    let a = aggregate_of(&other, "'Ventes'[Montant]").unwrap_or_else(|| panic!("{other:#}"));
    assert_eq!(a["cache"], "hit", "{other:#}");
    assert_eq!(a["rows_scanned"], 0, "{a:#}");
}

#[test]
fn query_detail_tells_the_general_evaluator_from_the_scans() {
    let mut s = star_with(3_000, false, true);
    let mut asked = |storage: bool| {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        super::set_storage_engine(storage);
        let d = detailed(&mut s, BY_CATEGORY);
        super::set_storage_engine(true);
        d
    };
    let (scans, general) = (asked(true), asked(false));
    let of = |d: &Value, k: &str| d[k].as_u64().unwrap_or_else(|| panic!("{k}: {d:#}"));
    assert_eq!(of(&scans, "rows_one_by_one"), 0, "{scans:#}");
    // the sales once for each category
    assert!(of(&general, "rows_one_by_one") > 3_000, "{general:#}");
    assert!(of(&general, "work_units") > of(&scans, "work_units"));
    // neither is told where the times are not
    let mut held = general;
    super::trace::untimed(&mut held);
    assert!(held.get("rows_one_by_one").is_none() && held.get("work_units").is_none());
}

#[test]
fn query_detail_names_the_filters_pushed_into_a_request() {
    let mut s = star_with(3_000, false, true);
    let d = detailed(
        &mut s,
        "EVALUATE ROW(\"n\", CALCULATE([Nb clients], Produit[Categorie] = \"Cat03\", Magasin[Region] = \"Region2\"))",
    );
    let agg = aggregate_of(&d, "'Ventes'[ClientKey]").unwrap_or_else(|| panic!("{d:#}"));
    assert_eq!(agg["function"], "DISTINCTCOUNT");
    // each filter is in the request: as a filter, or as a column it is grouped by
    let text = format!("{} {}", agg["filters"], agg["group_by"]);
    assert!(text.contains("'Produit'[Categorie]"), "{agg:#}");
    assert!(text.contains("'Magasin'[Region]"), "{agg:#}");
}

#[test]
fn query_detail_names_a_sum_of_products_and_its_scans() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star_with(3_000, false, true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let margin = "SUMX(Ventes, Ventes[Montant] - Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))";
    let sums =
        |d: &Value| -> Vec<Value> { requests(d).into_iter().filter(|r| r["kind"] == "terms").collect() };
    let q = format!("EVALUATE ROW(\"m\", CALCULATE({margin}, Produit[Categorie] = \"Cat03\"))");
    let d = detailed(&mut s, &q);
    let first = sums(&d);
    assert_eq!(first.len(), 1, "{d:#}");
    assert_eq!(first[0]["answered"], true, "{d:#}");
    assert_eq!(first[0]["cache"], "miss", "{d:#}");
    assert_eq!(first[0]["table"], "Ventes");
    let columns = first[0]["columns"].to_string();
    for c in [
        "'Ventes'[Montant]",
        "'Ventes'[Quantite]",
        "'Produit'[PrixCatalogue]",
    ] {
        assert!(columns.contains(c), "{c}: {d:#}");
    }
    // its products are aggregations of their own, listed inside it
    assert!(
        requests(&d)
            .iter()
            .any(|r| r["kind"] == "aggregate" && r["level"] == 1),
        "{d:#}"
    );
    // another category: the sums grouped by category are kept, no sale is read again
    let d = detailed(&mut s, &q.replace("Cat03", "Cat04"));
    let next = sums(&d);
    assert_eq!(next.len(), 1, "{d:#}");
    assert_eq!(next[0]["cache"], "hit", "{d:#}");
    assert_eq!(d["rows_scanned"], 0, "{d:#}");
}

#[test]
fn query_detail_lists_the_scans_of_row_iterators() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star_with(20_000, false, true);
    // a body evaluated once per combination of the values it reads, few beside the rows, for one cell and
    // for a grouping's cells at once (more of them go by blocks)
    let body = "IF(Ventes[Quantite] > 2, 1.5, 0.5)";
    for q in [
        format!("EVALUATE ROW(\"x\", SUMX(Ventes, {body}))"),
        format!("EVALUATE SUMMARIZECOLUMNS(Calendrier[Annee], \"x\", SUMX(Ventes, {body}))"),
    ] {
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let d = detailed(&mut s, &q);
        let it = requests(&d)
            .into_iter()
            .find(|r| r["kind"] == "iterate")
            .unwrap_or_else(|| panic!("{q}: {d:#}"));
        assert_eq!(it["table"], "Ventes", "{it:#}");
        assert!(it["columns"].to_string().contains("'Ventes'[Quantite]"), "{it:#}");
        assert_eq!(it["answered"], true, "{it:#}");
        let scanned = it["rows_scanned"].as_u64().unwrap_or(0);
        let returned = it["rows_returned"].as_u64().unwrap_or(0);
        assert!(scanned >= 20_000 && returned > 0 && returned < scanned, "{it:#}");
        assert!(d["rows_scanned"].as_u64().unwrap_or(0) >= scanned, "{d:#}");
    }
    // a body that is one column: that column's aggregation over the kept rows
    let d = detailed(
        &mut s,
        "EVALUATE ROW(\"x\", MAXX(FILTER(Ventes, Ventes[Quantite] > 2), Ventes[Montant]))",
    );
    let agg = aggregate_of(&d, "'Ventes'[Montant]").unwrap_or_else(|| panic!("{d:#}"));
    assert_eq!(agg["function"], "MAX", "{agg:#}");
    assert!(agg["rows_scanned"].as_u64().unwrap_or(0) >= 20_000, "{agg:#}");
}

#[test]
fn query_detail_is_only_there_when_asked_and_never_outlives_its_query() {
    let mut s = star_with(3_000, false, true);
    let plain =
        super::query::without_time_budget(|| s.execute("dax.evaluate", &json!({"query": BY_CATEGORY})))
            .unwrap();
    assert!(plain.get("detail").is_none());
    // a query that fails while it runs leaves no trace behind
    let failed = super::query::without_time_budget(|| {
        s.execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"x\", ERROR(\"stop\"))", "detail": true}),
        )
    });
    assert!(failed.is_err(), "{failed:?}");
    assert!(s.preview.acquire(&s).trace.is_none());
    let d = detailed(&mut s, BY_CATEGORY);
    assert!(d["requests"].is_array());
    assert!(s.preview.acquire(&s).trace.is_none());
}

/// What the query detail costs when it is on: the bench queries' median time with and without
/// `detail`, cold (`dax.clear_cache` before each run: every request scans) and warm, at
/// `BICRAFT_MICRO_ROWS` rows (default 1 M). BIcraft's own numbers; run
/// with `cargo test --release -p bicraft-engine trace_overhead -- --ignored --nocapture`. The
/// cost when it is off is measured by `storage_micro` against the commit before.
#[test]
#[ignore]
fn trace_overhead() {
    use std::time::Instant;
    let rows = super::storage_tests::env_rows("BICRAFT_MICRO_ROWS", 1_000_000);
    let mut s = star_with(rows, false, true);
    let reps = 7;
    let (mut off_sum, mut on_sum, mut warm_off, mut warm_on) = (0.0, 0.0, 0.0, 0.0);
    for (id, q) in super::storage_tests::bench_queries() {
        let mut time = |detail: bool, cold: bool| -> f64 {
            let mut t: Vec<f64> = (0..reps)
                .map(|_| {
                    if cold {
                        s.execute("dax.clear_cache", &json!({})).unwrap();
                    }
                    let start = Instant::now();
                    let r = s.execute("dax.evaluate", &json!({"query": q, "detail": detail}));
                    assert!(r.is_ok(), "{id}: {r:?}");
                    start.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            t.sort_by(f64::total_cmp);
            t[reps / 2]
        };
        // alternated, so a drift of the machine reaches both
        let (off, on) = (time(false, true), time(true, true));
        let (off2, on2) = (time(false, true), time(true, true));
        let (off, on) = (off.min(off2), on.min(on2));
        let (woff, won) = (time(false, false), time(true, false));
        off_sum += off;
        on_sum += on;
        warm_off += woff;
        warm_on += won;
        println!("{id}: cold off {off:.2} ms, on {on:.2} ms; warm off {woff:.2} ms, on {won:.2} ms");
    }
    println!(
        "total: cold off {off_sum:.1} ms, on {on_sum:.1} ms ({:+.1} %); warm off {warm_off:.1} ms, on {warm_on:.1} ms",
        (on_sum / off_sum - 1.0) * 100.0
    );
}

/// A query with a table of its own reads what was kept of the model's tables, and leaves it for the next one: what it asks
/// of them was scanned again each time. A table that hides one of the model starts from nothing, and has its own figures.
#[test]
fn a_query_with_a_table_of_its_own_answers_from_what_is_kept() {
    let mut s = star_with(3_000, false, true);
    let rows = |s: &mut Session, q: &str| {
        let p = json!({"query": q, "detail": true});
        let v = s.execute("dax.evaluate", &p).unwrap();
        (
            v["results"].clone(),
            v["detail"]["rows_scanned"].as_u64().unwrap(),
        )
    };
    let (want, read) = rows(&mut s, BY_CATEGORY);
    assert!(read > 0);
    let own = |defines: &str| format!("DEFINE {defines} {BY_CATEGORY}");
    for defines in [
        "TABLE U = {1, 2}",
        "TABLE U = {1, 2} TABLE W = FILTER(U, U[Value] > 1)",
    ] {
        let (got, scanned) = rows(&mut s, &own(defines));
        assert_eq!(got, want, "{defines}");
        // (the rows of its own table alone are read)
        assert!(scanned <= 2, "{defines}: {scanned}");
    }
    let (hidden, _) = rows(
        &mut s,
        &own("TABLE Produit = {(1, \"a\")}").replace("Produit[Categorie]", "Produit[Value2]"),
    );
    assert_ne!(hidden, want);
    assert_eq!(rows(&mut s, BY_CATEGORY), (want, 0), "what the session kept");
}

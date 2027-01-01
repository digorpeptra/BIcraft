//! One query's formula-engine memory under a cap (`docs/dev/memory-and-files.md`, "One query's memory"):
//! answers under a
//! cap are the answers without one (a `TOPN` over a large grouping and an `ORDER BY` cut by
//! `max_rows` selected block by block), and a query over its cap is refused with an error naming
//! the part and the cap, after which the session answers as before.

use serde_json::{Value, json};

use super::storage_tests::{evaluate, same, star_with};
use crate::Session;

fn query_budget(s: &mut Session, b: Value) -> Value {
    s.execute("dax.memory", &json!({ "query_budget": b }))
        .unwrap_or_else(|e| panic!("dax.memory: {e}"))
}

fn evaluate_rows(s: &mut Session, q: &str, max_rows: u64) -> Result<Value, String> {
    s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": max_rows, "timeout_ms": 600_000}),
    )
    .map(|mut v| {
        if let Some(o) = v.as_object_mut() {
            o.remove("elapsed_ms");
        }
        v
    })
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// `TOPN` over groupings by customer: ties, directions, several keys, `n` around the row count,
/// filters, `IGNORE`, Desktop's variable form, on a star of `customers` customers.
fn topn_queries(customers: u64) -> Vec<String> {
    let sc = "SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA])";
    let ties = "SUMMARIZECOLUMNS(Ventes[ClientKey], \"M\", MAX(Ventes[Quantite]), \"CA\", [CA])";
    let order = "ORDER BY [CA] DESC, Ventes[ClientKey]";
    let mut q = vec![
        format!("EVALUATE TOPN(501, {sc}, [CA], DESC, Ventes[ClientKey], ASC) {order}"),
        format!("EVALUATE TOPN(7, {sc}, [CA], ASC, Ventes[ClientKey], DESC) ORDER BY [CA], Ventes[ClientKey] DESC"),
        format!("EVALUATE TOPN(3, {sc}, Ventes[ClientKey], DESC) ORDER BY Ventes[ClientKey]"),
        format!("EVALUATE TOPN(5, {ties}, [M]) ORDER BY [M] DESC, Ventes[ClientKey]"),
        format!("EVALUATE TOPN(5, {ties}, [M], ASC) ORDER BY [M], Ventes[ClientKey]"),
        format!("EVALUATE TOPN(9, {ties}, [M], DESC, [CA], DESC, Ventes[ClientKey], ASC) ORDER BY [M] DESC, [CA] DESC"),
        format!("EVALUATE TOPN(1000000, {sc}, [CA], DESC) {order}"),
        format!("EVALUATE TOPN(2.7, {sc}, [CA], DESC) {order}"),
        format!(
            "EVALUATE TOPN(6, SUMMARIZECOLUMNS(Ventes[ClientKey], TREATAS({{2022}}, Calendrier[Annee]), \"CA\", [CA]), \
             [CA], DESC) {order}"
        ),
        "EVALUATE TOPN(8, SUMMARIZECOLUMNS(Ventes[ClientKey], \"Q\", IGNORE(SUM(Ventes[Quantite])), \"CA\", [CA]), \
         [Q], ASC, Ventes[ClientKey], ASC) ORDER BY [Q], Ventes[ClientKey]"
            .to_string(),
        "EVALUATE TOPN(8, SUMMARIZECOLUMNS(Ventes[ClientKey], \"Q\", SUM(Ventes[Quantite]), \"B\", COUNTBLANK(Ventes[Montant])), \
         [B], ASC, Ventes[ClientKey], ASC) ORDER BY [B], Ventes[ClientKey]"
            .to_string(),
        // (the rows of the first values, read alone where there is room)
        "EVALUATE TOPN(20, SUMMARIZECOLUMNS(Ventes[ClientKey], Produit[Produit], \"CA\", [CA]), Ventes[ClientKey], ASC, \
         Produit[Produit], ASC) ORDER BY Ventes[ClientKey], Produit[Produit]"
            .to_string(),
        "EVALUATE TOPN(9, SUMMARIZECOLUMNS(Produit[Produit], Ventes[ClientKey], \"Q\", SUM(Ventes[Quantite])), \
         Produit[Produit], DESC, Ventes[ClientKey], ASC) ORDER BY Produit[Produit] DESC, Ventes[ClientKey]"
            .to_string(),
        "DEFINE VAR __DS0Core = SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) \
         VAR __DS0PrimaryWindowed = TOPN(501, __DS0Core, [CA], 0, Ventes[ClientKey], 1) \
         EVALUATE __DS0PrimaryWindowed ORDER BY [CA] DESC, Ventes[ClientKey]"
            .to_string(),
    ];
    // random sizes and directions over groups with many ties
    let mut seed = 11u64;
    for case in 0..24u64 {
        seed = splitmix(seed ^ case);
        let n = [
            1u64,
            2,
            10,
            100,
            999,
            1000,
            1001,
            customers - 1,
            customers,
            customers + 1,
        ][(seed % 10) as usize];
        let d1 = if (seed >> 8).is_multiple_of(2) {
            "DESC"
        } else {
            "ASC"
        };
        let d2 = if (seed >> 9).is_multiple_of(2) {
            "DESC"
        } else {
            "ASC"
        };
        let item = [
            "MAX(Ventes[Quantite])",
            "[CA]",
            "COUNTROWS(Ventes)",
            "MIN(Ventes[Date])",
        ][((seed >> 12) % 4) as usize];
        q.push(format!(
            "EVALUATE TOPN({n}, SUMMARIZECOLUMNS(Ventes[ClientKey], \"K\", {item}, \"CA\", [CA]), [K], {d1}, Ventes[ClientKey], {d2}) \
             ORDER BY [K] {d1}, Ventes[ClientKey] {d2}"
        ));
    }
    q
}

/// Sales of the star the two tests below group by customer (one customer for ten sales): 10,000,
/// or `BICRAFT_TOPN_ROWS` (30,000 in the nightly run, `xtask/src/heavy.rs`). The caps, ranges and
/// row counts are given for 30,000 sales and follow the size, so as many ranges and blocks are
/// needed at any size, each over fewer rows.
struct Size {
    rows: u64,
}

impl Size {
    fn get() -> Self {
        Self {
            rows: super::storage_tests::env_rows("BICRAFT_TOPN_ROWS", 10_000).clamp(3_000, 300_000),
        }
    }

    fn customers(&self) -> u64 {
        self.rows / 10
    }

    /// `n` at 30,000 sales, in proportion here.
    fn scaled(&self, n: u64) -> u64 {
        n * self.rows / 30_000
    }

    /// A cap of `kib` KiB at 30,000 sales, in proportion here.
    fn cap(&self, kib: u64) -> Value {
        json!(self.scaled(kib * 1024))
    }
}

#[test]
fn topn_over_a_grouping_under_small_caps_gives_the_same_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let size = Size::get();
    let blocks0 = super::topn::GROUPING_BLOCKS.with(std::cell::Cell::get);
    let mut failures = Vec::new();
    let mut answered_small = 0usize;
    for (dirty, packed) in [(false, true), (true, false)] {
        let mut s = star_with(size.rows, dirty, packed);
        let queries = topn_queries(size.customers());
        let reference: Vec<Result<Value, String>> =
            queries.iter().map(|q| evaluate(&mut s, q, true)).collect();
        for cap in [24, 48, 96, 192, 1024, 65_536] {
            query_budget(&mut s, size.cap(cap));
            s.execute("dax.clear_cache", &json!({})).unwrap();
            for (q, r) in queries.iter().zip(&reference) {
                let got = evaluate(&mut s, q, true);
                match (r, &got) {
                    (Ok(a), Ok(b)) if same(a, b) => {
                        if cap != 65_536 {
                            answered_small += 1;
                        }
                    }
                    (Ok(_), Err(e)) if e.contains("query's cap") && cap != 65_536 => {}
                    (Err(a), Err(b)) if a == b => {}
                    _ => failures.push(format!(
                        "cap {cap}K, dirty {dirty}, packed {packed}: {q}\n  {r:?}\n  {got:?}"
                    )),
                }
            }
            let m = query_budget(&mut s, size.cap(cap));
            assert!(m["query"]["peak_bytes"].as_u64().unwrap() > 0, "{m}");
        }
        query_budget(&mut s, Value::Null);
        // back without a cap: the same answers
        for (q, r) in queries.iter().zip(&reference) {
            let got = evaluate(&mut s, q, true);
            assert!(matches!((r, &got), (Ok(a), Ok(b)) if same(a, b)), "{q}: {got:?}");
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
    let blocks = super::topn::GROUPING_BLOCKS.with(std::cell::Cell::get) - blocks0;
    assert!(blocks > 20, "the block path ran {blocks} times");
    assert!(
        answered_small > 40,
        "{answered_small} answers under the small caps"
    );
}

/// Groupings by ranges (`docs/dev/memory-and-files.md`, "Groupings by ranges"): a `TOPN` or an `ORDER BY` cut by
/// `max_rows` over a
/// grouping whose scans' states do not fit is answered a range of groups at a time with the rows
/// of the whole path: forced ranges of 1 to more than every group (blank customers, filters
/// leaving ranges empty, every kind of state: sums, counts, blanks, distinct bitmaps, ranks,
/// histograms), and the ranges the room gives under small caps.
#[test]
fn topn_over_a_grouping_by_ranges_gives_the_same_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let size = Size::get();
    let customers = size.customers();
    let ranges0 = super::topn::GROUPING_RANGES.with(std::cell::Cell::get);
    let set_len = |l: Option<usize>| super::topn::TEST_RANGE_LEN.with(|c| c.set(l));
    let mut failures = Vec::new();
    let mut extra = vec![
        "EVALUATE TOPN(5, SUMMARIZECOLUMNS(Ventes[ClientKey], \"D\", DISTINCTCOUNT(Ventes[ProduitKey]), \"CA\", [CA]), \
         [D], DESC, Ventes[ClientKey], ASC) ORDER BY [D] DESC, Ventes[ClientKey]"
            .to_string(),
        "EVALUATE TOPN(4, SUMMARIZECOLUMNS(Ventes[ClientKey], \"Med\", MEDIAN(Ventes[Quantite]), \"CA\", [CA]), \
         [Med], DESC, [CA], ASC, Ventes[ClientKey], ASC) ORDER BY [Med] DESC, [CA], Ventes[ClientKey]"
            .to_string(),
        "EVALUATE TOPN(6, SUMMARIZECOLUMNS(Ventes[ClientKey], Magasin[Region], \"CA\", [CA]), [CA], DESC, \
         Ventes[ClientKey], ASC, Magasin[Region], ASC) ORDER BY [CA] DESC, Ventes[ClientKey], Magasin[Region]"
            .to_string(),
        format!(
            "EVALUATE TOPN(3, SUMMARIZECOLUMNS(Ventes[ClientKey], FILTER(ALL(Ventes[ClientKey]), Ventes[ClientKey] > {}), \
             \"CA\", [CA]), [CA], ASC) ORDER BY [CA], Ventes[ClientKey]",
            size.scaled(2900)
        ),
    ];
    let mut queries = topn_queries(customers);
    queries.append(&mut extra);
    for (dirty, packed) in [(false, true), (true, false)] {
        let mut s = star_with(size.rows, dirty, packed);
        let reference: Vec<Result<Value, String>> =
            queries.iter().map(|q| evaluate(&mut s, q, true)).collect();
        let orders: Vec<(&str, u64, Value)> = [
            "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) ORDER BY [CA] DESC, Ventes[ClientKey]",
            "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"M\", MAX(Ventes[Quantite]), \"CA\", [CA]) ORDER BY [M], [CA] DESC",
        ]
        .into_iter()
        .flat_map(|q| [1u64, 10, customers - 1].map(|m| (q, m)))
        .map(|(q, m)| (q, m, evaluate_rows(&mut s, q, m).unwrap()))
        .collect();
        // forced ranges (the cap only turns the block path on)
        query_budget(&mut s, size.cap(65_536));
        for len in [
            Some(size.scaled(700) as usize),
            Some(customers as usize + 1),
            None,
        ] {
            set_len(len);
            for cap in [65_536, 96, 48] {
                if len.is_some() && cap != 65_536 {
                    continue;
                }
                query_budget(&mut s, size.cap(cap));
                s.execute("dax.clear_cache", &json!({})).unwrap();
                for (q, r) in queries.iter().zip(&reference) {
                    let got = evaluate(&mut s, q, true);
                    match (r, &got) {
                        (Ok(a), Ok(b)) if same(a, b) => {}
                        (Ok(_), Err(e)) if e.contains("query's cap") && len.is_none() && cap != 65_536 => {}
                        (Err(a), Err(b)) if a == b => {}
                        _ => failures.push(format!(
                            "len {len:?} cap {cap}K dirty {dirty} packed {packed}: {q}\n  {r:?}\n  {got:?}"
                        )),
                    }
                }
                for (q, m, r) in &orders {
                    match evaluate_rows(&mut s, q, *m) {
                        Ok(got) if same(r, &got) => {}
                        Err(e) if e.contains("query's cap") && len.is_none() && cap != 65_536 => {}
                        got => failures.push(format!("len {len:?} cap {cap}K: {q} max_rows {m}: {got:?}")),
                    }
                }
            }
        }
        set_len(None);
        query_budget(&mut s, Value::Null);
    }
    // ranges of one group each, on a smaller star (200 customers)
    let mut s = star_with(2_000, true, true);
    let small: Vec<String> = topn_queries(200).into_iter().take(6).collect();
    let reference: Vec<Result<Value, String>> = small.iter().map(|q| evaluate(&mut s, q, true)).collect();
    query_budget(&mut s, json!("64M"));
    set_len(Some(1));
    for (q, r) in small.iter().zip(&reference) {
        let got = evaluate(&mut s, q, true);
        if !matches!((r, &got), (Ok(a), Ok(b)) if same(a, b)) {
            failures.push(format!("len 1: {q}\n  {r:?}\n  {got:?}"));
        }
    }
    set_len(None);
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures.join("\n")
    );
    let ranges = super::topn::GROUPING_RANGES.with(std::cell::Cell::get) - ranges0;
    assert!(ranges > 500, "{ranges} ranges scanned");
}

/// Under a cap below the grouped scan's states, the ranges the room gives answer what lot 4
/// refused: a `TOPN` by customer equals the uncapped answer, and only a cap too small for one
/// range of one group refuses it.
#[test]
fn a_grouping_whose_states_do_not_fit_is_answered_by_ranges() {
    let _evaluator = crate::preview::by_evaluator();
    let q = "EVALUATE TOPN(501, SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]), [CA], DESC, Ventes[ClientKey], ASC) \
             ORDER BY [CA] DESC, Ventes[ClientKey]";
    // 30,000 customers: their sums take 720 KB (twice while joined)
    let mut s = star_with(300_000, false, true);
    let reference = evaluate(&mut s, q, true).unwrap();
    let ranges0 = super::topn::GROUPING_RANGES.with(std::cell::Cell::get);
    let mut answered = 0;
    for cap in ["1M", "768K", "512K", "384K"] {
        query_budget(&mut s, json!(cap));
        s.execute("dax.clear_cache", &json!({})).unwrap();
        match evaluate(&mut s, q, true) {
            Ok(got) => {
                assert!(same(&reference, &got), "cap {cap}");
                answered += 1;
            }
            Err(e) => {
                eprintln!("cap {cap}: {e}");
                assert!(e.contains("query's cap"), "cap {cap}: {e}");
            }
        }
    }
    let ranges = super::topn::GROUPING_RANGES.with(std::cell::Cell::get) - ranges0;
    assert!(
        answered >= 2 && ranges >= 4,
        "{answered} answered, {ranges} ranges"
    );
    // a few bytes: refused cleanly, then the session answers
    query_budget(&mut s, json!("2K"));
    let e = evaluate(&mut s, q, true).unwrap_err();
    assert!(e.contains("query's cap"), "{e}");
    query_budget(&mut s, Value::Null);
    assert!(same(&reference, &evaluate(&mut s, q, true).unwrap()));
}

#[test]
fn an_order_by_cut_by_max_rows_is_selected_under_a_cap_with_the_same_answer() {
    let mut s = star_with(30_000, true, true);
    let queries = [
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) ORDER BY [CA] DESC, Ventes[ClientKey]",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) ORDER BY Ventes[ClientKey] DESC",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"M\", MAX(Ventes[Quantite]), \"CA\", [CA]) ORDER BY [M], [CA] DESC",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"M\", MAX(Ventes[Quantite])) ORDER BY [M] DESC",
        "DEFINE VAR __DS0Core = SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) EVALUATE __DS0Core ORDER BY [CA]",
    ];
    for max_rows in [1u64, 10, 2999, 1_000_000] {
        for q in queries {
            query_budget(&mut s, Value::Null);
            let reference = evaluate_rows(&mut s, q, max_rows).unwrap();
            for cap in ["64K", "256K", "4M"] {
                query_budget(&mut s, json!(cap));
                s.execute("dax.clear_cache", &json!({})).unwrap();
                // every short cut answers once the grouping's scan fits; every answer once its rows do
                let must = cap == "4M" || (cap == "256K" && max_rows <= 10);
                match evaluate_rows(&mut s, q, max_rows) {
                    Ok(got) => assert!(
                        same(&reference, &got),
                        "{q} max_rows {max_rows} cap {cap}:\n{reference}\n{got}"
                    ),
                    Err(e) => assert!(
                        e.contains("query's cap") && !must,
                        "{q} max_rows {max_rows} cap {cap}: {e}"
                    ),
                }
            }
        }
    }
}

#[test]
fn a_query_over_its_cap_is_refused_and_the_session_goes_on() {
    super::mem::TEST_MIN_HELD.with(|m| m.set(Some(0)));
    let mut s = star_with(20_000, false, true);
    let queries = [
        "EVALUATE FILTER(Ventes, Ventes[Quantite] > 2)",
        "EVALUATE ADDCOLUMNS(VALUES(Ventes[ClientKey]), \"x\", [CA])",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) ORDER BY Ventes[ClientKey]",
        "EVALUATE ROW(\"n\", COUNTROWS(FILTER(Ventes, Ventes[Quantite] > 2 && Ventes[Montant] > 10)))",
    ];
    let reference: Vec<Value> = queries
        .iter()
        .map(|q| evaluate_rows(&mut s, q, 1_000_000).unwrap())
        .collect();
    let m = query_budget(&mut s, json!("16K"));
    assert_eq!(m["query"]["cap"], 16 << 10);
    assert_eq!(m["query"]["cap_source"], "session");
    let mut refused = 0;
    for (q, r) in queries.iter().zip(&reference) {
        match evaluate_rows(&mut s, q, 1_000_000) {
            Ok(v) => assert!(same(r, &v), "{q}"),
            Err(e) => {
                assert!(e.contains("query's cap of 16384 bytes"), "{e}");
                assert!(e.contains(" needs "), "{e}");
                refused += 1;
            }
        }
    }
    assert!(refused >= 3, "{refused} refused");
    let m = query_budget(&mut s, json!("16K"));
    assert!(m["query"]["refused"].as_u64().unwrap() >= 3, "{m}");
    // a cap that holds them: the same answers, the peak within the cap
    let m = query_budget(&mut s, json!("64M"));
    assert_eq!(m["query"]["cap"], 64 << 20);
    for (q, r) in queries.iter().zip(&reference) {
        let v = evaluate_rows(&mut s, q, 1_000_000).unwrap();
        assert!(same(r, &v), "{q}");
        let m = query_budget(&mut s, json!("64M"));
        let peak = m["query"]["last_peak_bytes"].as_u64().unwrap();
        assert!(peak <= 64 << 20, "{m}");
    }
    // no cap: nothing is counted
    let m = query_budget(&mut s, Value::Null);
    assert!(m["query"]["cap"].is_null(), "{m}");
    assert_eq!(m["query"]["cap_source"], "none");
    for (q, r) in queries.iter().zip(&reference) {
        let v = evaluate_rows(&mut s, q, 1_000_000).unwrap();
        assert!(same(r, &v), "{q}");
    }
    super::mem::TEST_MIN_HELD.with(|m| m.set(None));
}

#[test]
fn bad_query_budgets_are_refused() {
    let mut s = star_with(2_000, false, true);
    for bad in [json!(-1), json!("lots"), json!([1]), json!(1.5)] {
        assert!(
            s.execute("dax.memory", &json!({ "query_budget": bad })).is_err(),
            "{bad}"
        );
    }
    let m = query_budget(&mut s, json!("2M"));
    assert_eq!(m["query"]["cap"], 2 << 20);
    let m = query_budget(&mut s, Value::Null);
    assert_eq!(m["query"]["cap_source"], "none");
}

/// `SUMMARIZE` groupings of the star's sales: own and related columns, a key without its row, a
/// filtered table, columns added to the rows, a relationship cut or swapped, `ROLLUP`.
const GROUPINGS: &[&str] = &[
    "SUMMARIZE(Ventes, Ventes[ClientKey], Calendrier[Annee])",
    "SUMMARIZE(Ventes, Produit[Produit], Magasin[Region])",
    "SUMMARIZE(Ventes, Produit[Categorie], Ventes[Montant], Calendrier[AnneeMois])",
    "SUMMARIZE(FILTER(Ventes, Ventes[Quantite] > 5), Ventes[ClientKey], Produit[SousCategorie])",
    "SUMMARIZE(ADDCOLUMNS(Ventes, \"k\", Ventes[Quantite] * 2), [k], Ventes[ClientKey], Magasin[Magasin])",
    "CALCULATETABLE(SUMMARIZE(Ventes, Ventes[ClientKey], Calendrier[MoisNum]), Produit[Categorie] = \"Cat03\")",
    "SUMMARIZE(Ventes, ROLLUP(Ventes[ClientKey], Produit[Categorie]))",
];

/// Runs `q` with the rows of a table capped at `cap`.
fn capped(s: &mut Session, q: &str, cap: usize) -> Result<Value, String> {
    super::tables::set_table_rows_cap(Some(cap));
    let r = evaluate(s, q, true);
    super::tables::set_table_rows_cap(None);
    r
}

#[test]
fn a_grouping_is_refused_exactly_past_its_rows() {
    let _evaluator = crate::preview::by_evaluator();
    for (dirty, packed) in [(true, true), (false, false)] {
        let mut s = star_with(4_000, dirty, packed);
        for g in GROUPINGS {
            let q = format!("EVALUATE {g}");
            let all = evaluate(&mut s, &q, true).unwrap();
            let n = all["results"][0]["row_count"].as_u64().unwrap() as usize;
            assert!(n > 100 && n < 6_000, "{g}: {n} groups");
            assert_eq!(capped(&mut s, &q, n).as_ref(), Ok(&all), "{g}");
            let e = capped(&mut s, &q, n - 1).unwrap_err();
            assert!(
                e.contains("SUMMARIZE() builds more than 2000000 rows"),
                "{g}: {e}"
            );
        }
    }
}

#[test]
fn a_grouping_past_its_limit_is_refused_before_its_rows_are_read() {
    let _evaluator = crate::preview::by_evaluator();
    // the rows as values would not fit this budget: the refusal comes before they are made
    let mut s = star_with(20_000, true, true);
    let whole = |g: &&&str| !g.contains("ADDCOLUMNS") && !g.contains("CALCULATETABLE");
    for g in GROUPINGS.iter().filter(whole) {
        query_budget(&mut s, json!("512K"));
        let q = format!("EVALUATE {g}");
        // the evaluator without the storage engine reads every row
        let e = evaluate(&mut s, &q, false).unwrap_err();
        assert!(e.contains("as values"), "{g}: {e}");
        let e = capped(&mut s, &q, 100).unwrap_err();
        assert!(
            e.contains("SUMMARIZE() builds more than 2000000 rows"),
            "{g}: {e}"
        );
    }
}

#[test]
fn a_groupings_rows_are_grouped_by_their_codes_as_by_their_values() {
    // in the same order, each group with the values of its first row
    let same_groups = |s: &mut Session, g: &str| {
        let q = format!("EVALUATE {g}");
        let by_values = evaluate(s, &q, false).unwrap_or_else(|e| panic!("{g}: {e}"));
        let by_codes = evaluate(s, &q, true).unwrap_or_else(|e| panic!("{g}: {e}"));
        assert!(same(&by_values["results"], &by_codes["results"]), "{g}");
    };
    let rollups = [
        "SUMMARIZE(Ventes, ROLLUP(Produit[Categorie], Magasin[Region]), Calendrier[Annee])",
        "SUMMARIZE(Ventes, ROLLUP(ROLLUPGROUP(Magasin[Region], Produit[Categorie]), Ventes[Quantite]), \
         \"n\", COUNTROWS(Ventes), \"t\", ISSUBTOTAL(Ventes[Quantite]))",
        "SUMMARIZE(FILTER(Ventes, Ventes[Quantite] > 1000000), Produit[Categorie])",
    ];
    for (dirty, packed) in [(true, true), (false, false)] {
        let mut s = star_with(4_000, dirty, packed);
        for g in GROUPINGS.iter().chain(&rollups[..1]) {
            same_groups(&mut s, g);
        }
        // with expressions over each group's rows
        let mut s = star_with(200, dirty, packed);
        for g in GROUPINGS.iter().filter(|g| !g.starts_with("CALCULATETABLE")) {
            let g = g.strip_suffix(')').unwrap_or(g);
            let g = format!("{g}, \"n\", COUNTROWS(Ventes), \"q\", SUM(Ventes[Quantite]))");
            same_groups(&mut s, &g);
        }
        for g in rollups {
            same_groups(&mut s, g);
        }
    }
}

#[test]
fn a_grouping_within_its_limit_needs_no_room_for_its_rows() {
    let mut s = star_with(20_000, true, true);
    for g in [
        "SUMMARIZE(Ventes, Produit[Categorie], Magasin[Region])",
        "SUMMARIZE(Ventes, ROLLUP(Produit[Categorie], Calendrier[Annee]))",
        "SUMMARIZE(Ventes, Produit[Categorie], \"n\", COUNTROWS(Ventes))",
    ] {
        query_budget(&mut s, Value::Null);
        let q = format!("EVALUATE {g}");
        let all = evaluate(&mut s, &q, true).unwrap();
        // the rows as values would not fit
        query_budget(&mut s, json!("1M"));
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let e = evaluate(&mut s, &q, false).unwrap_err();
        assert!(e.contains("as values"), "{g}: {e}");
        let r = evaluate(&mut s, &q, true).unwrap_or_else(|e| panic!("{g}: {e}"));
        assert!(same(&all["results"], &r["results"]), "{g}");
    }
}

/// A table grouped by one of its columns is counted for that column, not for the others.
#[test]
fn groups_of_one_column_need_no_room_for_the_others() {
    let mut s = star_with(20_000, true, true);
    let q = "EVALUATE GROUPBY(Ventes, Ventes[Quantite], \"n\", COUNTX(CURRENTGROUP(), 1))";
    let all = evaluate(&mut s, q, true).unwrap();
    s.execute("dax.clear_cache", &json!({})).unwrap();
    // room for one value of each row, not for the six columns
    query_budget(&mut s, json!("3M"));
    let r = evaluate(&mut s, q, true).unwrap_or_else(|e| panic!("{e}"));
    assert!(same(&all["results"], &r["results"]));
}

/// A question asked of the plan by blocks under a small cap is answered, half of its cells after the other as far as one row
/// alone under its filters, or its error names what did not fit and the cap; the session answers as before after it (G932).
#[test]
fn under_a_cap_the_plan_answers_or_says_what_did_not_fit() {
    let mut s = star_with(20_000, false, true);
    let questions = [
        "EVALUATE SUMMARIZECOLUMNS(Calendrier[Annee], Magasin[Region], \"CA\", [CA], \"n\", COUNTROWS(Ventes)) \
         ORDER BY Calendrier[Annee], Magasin[Region]",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ProduitKey], \"CA\", [CA], \"m\", CALCULATE([CA], ALL(Produit))) \
         ORDER BY Ventes[ProduitKey]",
        "EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"p\", MAXX(VALUES(Calendrier[Annee]), [CA])) ORDER BY Magasin[Region]",
        "EVALUATE ROW(\"n\", COUNTROWS(FILTER(Ventes, Ventes[Quantite] > 2 && Ventes[Montant] > 10)))",
    ];
    let (mut answered, mut refused) = (0, 0);
    for q in questions {
        query_budget(&mut s, Value::Null);
        let want = evaluate(&mut s, q, true).unwrap();
        for cap in [1u64 << 12, 1 << 14, 1 << 15, 1 << 16, 1 << 17, 1 << 18, 1 << 20] {
            query_budget(&mut s, json!(cap));
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let (got, left) = super::batch::by_plan(|| evaluate(&mut s, q, true));
            assert_eq!(left, None, "{cap}: {q}");
            match got {
                Ok(got) => {
                    assert!(same(&got["results"], &want["results"]), "{cap}: {q}");
                    answered += 1;
                }
                Err(e) => {
                    assert!(
                        e.contains("the query needs more memory than its cap"),
                        "{cap}: {q}: {e}"
                    );
                    refused += 1;
                }
            }
        }
        query_budget(&mut s, Value::Null);
        let (got, _) = super::batch::by_plan(|| evaluate(&mut s, q, true));
        assert!(same(&got.unwrap()["results"], &want["results"]), "{q}");
    }
    assert!(
        answered > 8 && refused > 0,
        "{answered} answered, {refused} refused"
    );
}

/// The first cells of a grouping whose list the cap does not hold are those of the whole: the plan by blocks lists them a
/// range at a time, as the evaluator read them (G932).
#[test]
fn the_plan_lists_the_first_cells_by_ranges_under_a_small_cap() {
    let size = Size { rows: 10_000 };
    let mut queries = topn_queries(size.customers());
    // (a measure that takes the filter of the column away sees no range of it, nor does one that divides by the whole)
    queries.push(
        "EVALUATE TOPN(6, SUMMARIZECOLUMNS(Ventes[ClientKey], \"p\", DIVIDE([CA], CALCULATE([CA], ALL(Ventes[ClientKey]))), \
         \"s\", CALCULATE([CA], ALLSELECTED())), [p], DESC, Ventes[ClientKey], ASC) ORDER BY [p] DESC, Ventes[ClientKey]"
            .to_string(),
    );
    // (an answer cut by `max_rows`: the rows shown, and how many there are of all)
    let shown = [
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]) ORDER BY [CA] DESC, Ventes[ClientKey]",
        "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], \"M\", MAX(Ventes[Quantite]), \"CA\", [CA]) ORDER BY [M], [CA] DESC",
        "DEFINE VAR t = SUMMARIZECOLUMNS(Produit[Produit], Ventes[ClientKey], \"Q\", SUM(Ventes[Quantite])) \
         EVALUATE t ORDER BY Produit[Produit] DESC, Ventes[ClientKey]",
    ];
    let mut asked: Vec<(String, u64)> = queries.into_iter().map(|q| (q, 1_000_000)).collect();
    asked.extend(
        shown
            .iter()
            .flat_map(|q| [1, 10, 90].map(|most| (q.to_string(), most))),
    );
    let from = super::batch::ranges_read();
    let (mut answered, mut refused, mut wrong) = (0, Vec::new(), Vec::new());
    for (dirty, packed) in [(false, true), (true, false)] {
        let mut s = star_with(size.rows, dirty, packed);
        for (q, most) in &asked {
            query_budget(&mut s, Value::Null);
            let want = evaluate_rows(&mut s, q, *most).unwrap();
            for cap in [128u64, 256, 512] {
                query_budget(&mut s, json!(cap << 10));
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let (got, left) = super::batch::by_plan(|| evaluate_rows(&mut s, q, *most));
                assert_eq!(left, None, "{cap}: {q}");
                match got {
                    Ok(got) if same(&got["results"], &want["results"]) => answered += 1,
                    Ok(got) => wrong.push(format!("{cap}K, dirty {dirty}: {q}\n  {want}\n  {got}")),
                    // (the rows of the answer itself do not fit)
                    Err(e) if e.contains("query's cap") && e.contains("the answer's") => {}
                    Err(e) if e.contains("query's cap") => refused.push(format!("{cap}K: {q}: {e}")),
                    Err(e) => wrong.push(format!("{cap}K, dirty {dirty}: {q}: {e}")),
                }
            }
        }
    }
    let ranges = super::batch::ranges_read() - from;
    println!(
        "{answered} answered, {ranges} ranges, {} refused:\n{}",
        refused.len(),
        refused.join("\n")
    );
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(ranges > 20, "{ranges} ranges listed");
    assert!(refused.is_empty(), "{} refused", refused.len());
}

/// Thousands of cells for each of which the cap has no room are not asked one by one: some parts are tried, then the error
/// says what did not fit (G960).
#[test]
fn many_cells_without_room_are_refused_before_each_is_scanned() {
    let mut s = star_with(20_000, false, true);
    let q = "EVALUATE SUMMARIZECOLUMNS(Ventes[ClientKey], Ventes[ProduitKey], \"CA\", [CA], \"q\", SUM(Ventes[Quantite]))";
    let mut told = Vec::new();
    let parts = super::batch::parts_made();
    for cap in [600u64 << 10, 700 << 10, 800 << 10, 900 << 10, 1 << 20] {
        query_budget(&mut s, json!(cap));
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let from = super::batch::read_again();
        let (got, _) = super::batch::by_plan(|| evaluate(&mut s, q, true));
        let again = super::batch::read_again() - from;
        println!("{cap}: {again} rows again, {:?}", got.as_ref().err());
        // (the rows of the table for each of its twenty thousand cells would be hundreds of millions)
        assert!(again < 20_000_000, "{cap}: {again} rows read again");
        if let Err(e) = got {
            assert!(
                e.contains("the query needs more memory than its cap"),
                "{cap}: {e}"
            );
            told.push(again);
        }
    }
    // (halved, or since G1003 made by parts of its groups)
    assert!(
        told.iter().any(|again| *again > 0) || super::batch::parts_made() > parts,
        "no cap had it halved nor parted: {told:?}"
    );
}

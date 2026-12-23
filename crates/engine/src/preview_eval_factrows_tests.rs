//! Filters over the rows of a fact table (`preview_eval_factrows.rs`) against the evaluator
//! without the storage engine and against the lists of rows they replace: random star schemas
//! (`preview_eval_storage_fuzz.rs`), random conditions, contexts and measures.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::json;

use super::factrows::{facts_hits, set_facts_off};
use super::storage_fuzz::{Rng, Spec, model, spec};
use super::storage_tests::{evaluate, same};

/// A condition over the rows of `Ventes`: of one column or several, joined or not, arithmetic,
/// through a relationship, with a value read in the filter context, or one the fast path leaves.
fn condition(r: &mut Rng) -> String {
    let n = r.below(9) as i64 - 3;
    match r.below(16) {
        0 | 1 => format!(
            "Ventes[Montant] {} {}",
            r.pick(&[">", "<=", "<>"]),
            r.below(200) * 100
        ),
        2 | 3 => format!("Ventes[Quantite] {} {n}", r.pick(&[">", "<", "=", "<>", ">="])),
        4 => format!("Ventes[Quantite] > {n} && Ventes[Montant] < {}", r.below(20_000)),
        5 => format!(
            "Ventes[Quantite] = {n} || Ventes[MagasinKey] = {}",
            1 + r.below(6)
        ),
        6 => format!("Ventes[Quantite] * Ventes[MagasinKey] > {}", r.below(60)),
        7 => format!("RELATED(Produit[Prix]) > {}", r.below(500)),
        8 => format!("RELATED(Produit[Categorie]) = \"C0{}\"", 1 + r.below(4)),
        9 => "Ventes[Date] <= MAX(Calendrier[Date])".into(),
        10 => format!("Ventes[Date] > MIN(Ventes[Date]) + {}", r.below(90)),
        11 => "ISBLANK(Ventes[ClientKey])".into(),
        12 => "Ventes[Quantite] = BLANK()".into(),
        13 => format!("Ventes[Quantite] IN {{1, {n}}}"),
        // (one of these costs the reference as much as all the others)
        14 if r.chance(20) => format!("[CA] > {}", r.below(20_000)),
        _ => format!(
            "NOT(Ventes[Poids] > {}) && Ventes[Quantite] <> {n}",
            r.below(1 << 30)
        ),
    }
}

/// A filter argument over the rows of `Ventes`.
fn argument(r: &mut Rng) -> String {
    let c = condition(r);
    let table = match r.below(8) {
        0 => format!("FILTER(ALL(Ventes), {c})"),
        1 => format!("FILTER(FILTER(Ventes, {}), {c})", condition(r)),
        2 => format!("FILTER(FILTER(ALL(Ventes), {}), {c})", condition(r)),
        3 => "Ventes".into(),
        _ => format!("FILTER(Ventes, {c})"),
    };
    if r.chance(25) {
        format!("KEEPFILTERS({table})")
    } else {
        table
    }
}

/// A measure under one or two such filters, alone or with what changes the context around them.
fn measure(r: &mut Rng) -> String {
    let base = *r.pick(&[
        "[CA]",
        "[CA]",
        "[Qte]",
        "[Lignes]",
        "[Nb clients]",
        "[Part CA]",
        "[CA livré]",
        "[CA YTD]",
        "COUNTROWS(Produit)",
        "COUNTROWS(VALUES(Produit[Categorie]))",
        "COUNTROWS(VALUES(Magasin[Region]))",
        "MAX(Calendrier[Date])",
        "SUMX(VALUES(Magasin[Region]), [CA])",
        "SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[Prix]))",
        "SUMX(FILTER(Ventes, Ventes[Quantite] > 1), Ventes[Montant])",
    ]);
    let other = *r.pick(&[
        "ALL(Produit)",
        "ALL(Ventes)",
        "ALL(Ventes[Quantite])",
        "ALL(Calendrier)",
        "ALLEXCEPT(Ventes, Produit[Categorie])",
        "USERELATIONSHIP(Ventes[Livraison], Calendrier[Date])",
        "Ventes[Quantite] >= 1",
        "Produit[Categorie] = \"C02\"",
        "KEEPFILTERS(Magasin[Region] = \"R1\")",
        "CROSSFILTER(Ventes[ProduitKey], Produit[ProduitKey], BOTH)",
    ]);
    let f = argument(r);
    match r.below(9) {
        // a condition whose text is the same with another value in it each time
        8 => format!(
            "SUMX({{1, 2, 4}}, VAR q = [Value] RETURN CALCULATE({base}, FILTER(Ventes, Ventes[Quantite] {} q)))",
            r.pick(&[">", "=", "+ Ventes[MagasinKey] <"])
        ),
        0 => format!("CALCULATE({base}, {f}, {other})"),
        1 => format!("CALCULATE(CALCULATE({base}, {other}), {f})"),
        2 => format!("CALCULATE(CALCULATE({base}, {f}), {other})"),
        3 => format!("CALCULATE({base}, {f}, {})", argument(r)),
        4 => format!("CALCULATE(CALCULATE({base}, {}), {f})", argument(r)),
        5 => format!("SUMX(VALUES(Magasin[Region]), CALCULATE({base}, {f}))"),
        _ => format!("CALCULATE({base}, {f})"),
    }
}

fn query(r: &mut Rng) -> String {
    let g = *r.pick(&[
        "Produit[Categorie]",
        "Magasin[Region]",
        "Calendrier[Annee]",
        "Calendrier[Mois]",
        "Ventes[Quantite]",
    ]);
    let m = measure(r);
    match r.below(5) {
        0 => format!("EVALUATE ROW(\"v\", {m})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"v\", {m}) ORDER BY {g}"),
        2 => {
            format!(
                "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), \"v\", {m}), {}) ORDER BY {g}",
                argument(r)
            )
        }
        _ => format!(
            "EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {m}, \"w\", {}) ORDER BY {g}",
            measure(r)
        ),
    }
}

#[test]
fn a_filter_over_a_fact_tables_rows_gives_what_its_list_of_rows_gives() {
    let cases: u64 = bicraft_env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(250);
    let start: u64 = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0xFAC7_0001);
    let (mut answered, mut fast) = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        // (few rows: the reference evaluates a measure in a condition for each row of each cell)
        let sp = Spec {
            rows: 100 + r.below(300),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        for _ in 0..25 {
            let q = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            // the lists of rows, then the path, each with nothing kept from before
            set_facts_off(true);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let lists = evaluate(&mut s, &q, true);
            set_facts_off(false);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let before = facts_hits();
            let got = evaluate(&mut s, &q, true);
            fast += u64::from(facts_hits() > before);
            let warm = evaluate(&mut s, &q, true);
            answered += u64::from(reference.is_ok());
            let agree = |want: &Result<_, _>| match (want, &got) {
                (Ok(a), Ok(b)) => same(a, b),
                (Err(a), Err(b)) => a == b,
                _ => false,
            };
            if !agree(&lists) || (reference.is_ok() && !agree(&reference)) || got != warm {
                failures.push(format!(
                    "seed {seed} {sp:?}\n  {q}\n  reference {reference:?}\n  lists     {lists:?}\n  got       {got:?}\n  warm      {warm:?}"
                ));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{answered} answered, {fast} by the fast path");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // the path must run, else this compares the lists with themselves
    assert!(
        answered * 10 >= cases * 8 && fast * 2 >= cases,
        "{answered} answered, {fast} fast"
    );
}

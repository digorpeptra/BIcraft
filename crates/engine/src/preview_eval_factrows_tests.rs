//! Filters over the rows of a fact table (`preview_eval_factrows.rs`) against the evaluator
//! without the storage engine and against the lists of rows they replace: random star schemas
//! (`preview_eval_storage_fuzz.rs`), random conditions, contexts and measures.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::json;

use bicraft_vertipaq::CellValue;

use super::factrows::{facts_hits, set_facts_off};
use super::storage_fuzz::{DAY0, Rng, Spec, col, model, packed, spec};
use super::storage_tests::{evaluate, same};

/// A condition over the rows of `Ventes`: of one column or several, joined or not, arithmetic,
/// through a relationship, with a value read in the filter context, or one the fast path leaves.
fn condition(r: &mut Rng) -> String {
    let n = r.below(9) as i64 - 3;
    match r.below(20) {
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
        14 if r.chance(30) => per_row(r),
        // several columns with a value read in the filter context: few combinations, then many
        15 => format!("Ventes[Quantite] * Ventes[MagasinKey] > MAX(Calendrier[Mois]) + {n}"),
        16 => format!(
            "Ventes[Quantite] > {n} || Ventes[Montant] > MAX(Ventes[Montant]) / {}",
            1 + r.below(5)
        ),
        17 => format!(
            "Ventes[Montant] * Ventes[Quantite] {} SUM(Ventes[Montant]) / {}",
            r.pick(&[">", "<="]),
            1 + r.below(200)
        ),
        // of one column, but not a comparison of it
        18 => format!("ROUND(Ventes[Poids] / 1000, 0) > {}", r.below(1 << 24)),
        // an error in some rows
        19 => "Ventes[Montant] / Ventes[Quantite] > 10".into(),
        _ => format!(
            "NOT(Ventes[Poids] > {}) && Ventes[Quantite] <> {n}",
            r.below(1 << 30)
        ),
    }
}

/// A condition that holds a measure, or an aggregation in `CALCULATE`: of the row alone.
fn per_row(r: &mut Rng) -> String {
    let n = r.below(20_000);
    match r.below(9) {
        0..=2 => format!("[CA] > {n}"),
        3 => format!("CALCULATE(SUM(Ventes[Quantite])) >= {}", r.below(8)),
        4 => format!("[CA] / [Qte] < {n}"),
        5 => format!("[Lignes] * [CA] > {n} && [Nb clients] = 1"),
        6 => format!(
            "CALCULATE({}(Ventes[Montant])) <> [CA]",
            r.pick(&["AVERAGE", "MIN", "COUNT", "COUNTBLANK", "DISTINCTCOUNTNOBLANK"])
        ),
        7 => "[CA] > Ventes[Quantite] * MAX(Ventes[Quantite]) * 100".into(),
        _ => format!("[Poids total] > {}", r.below(1 << 30)),
    }
}

/// A filter argument over the rows of `Ventes`, or of a table at the one side of a relationship.
fn argument(r: &mut Rng) -> String {
    let c = condition(r);
    if r.chance(12) {
        let c = match r.below(3) {
            0 => format!("Calendrier[Mois] > {}", r.below(12)),
            1 => "Calendrier[Date] <= MAX(Ventes[Date])".into(),
            _ => format!("Calendrier[Mois] + Calendrier[Annee] > {}", 2020 + r.below(16)),
        };
        return format!("FILTER({}, {c})", r.pick(&["Calendrier", "ALL(Calendrier)"]));
    }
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
    match r.below(12) {
        // a table in a variable, read as a filter here, in another relationship state, and as rows
        9 => format!("VAR f = {} RETURN CALCULATE({base}, f)", bare(&f)),
        10 => format!(
            "VAR f = {} RETURN CALCULATE(CALCULATE({base}, f), {other})",
            bare(&f)
        ),
        11 => format!("VAR f = {} RETURN CALCULATE({base}, f) + COUNTROWS(f)", bare(&f)),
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

/// The table of a filter argument.
fn bare(argument: &str) -> &str {
    argument
        .strip_prefix("KEEPFILTERS(")
        .and_then(|a| a.strip_suffix(')'))
        .unwrap_or(argument)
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

/// The answers to `q` of the evaluator without the storage engine, by lists of rows, and by the
/// path (twice), each with nothing kept from before; `Some`: they differ. Counts whether the
/// reference answers and the path runs.
fn differs(s: &mut crate::Session, q: &str, counts: &mut (u64, u64)) -> Option<String> {
    let reference = evaluate(s, q, false);
    set_facts_off(true);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let lists = evaluate(s, q, true);
    set_facts_off(false);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let before = facts_hits();
    let got = evaluate(s, q, true);
    counts.1 += u64::from(facts_hits() > before);
    let warm = evaluate(s, q, true);
    counts.0 += u64::from(reference.is_ok());
    let agree = |want: &Result<_, _>| match (want, &got) {
        (Ok(a), Ok(b)) => same(a, b),
        (Err(a), Err(b)) => a == b,
        _ => false,
    };
    (!agree(&lists) || (reference.is_ok() && !agree(&reference)) || got != warm).then(|| {
        format!(
            "{q}\n  reference {reference:?}\n  lists     {lists:?}\n  got       {got:?}\n  warm      {warm:?}"
        )
    })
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
    let mut counts = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        // (few rows: the reference evaluates a measure in a condition for each row of each cell)
        let sp = Spec {
            rows: 100 + r.below(300),
            // (enough days for a calendar kept as what selects its rows)
            days: 500 + r.below(300),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        for _ in 0..25 {
            let q = query(&mut r);
            if let Some(d) = differs(&mut s, &q, &mut counts) {
                failures.push(format!("seed {seed} {sp:?}\n  {d}"));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    let (answered, fast) = counts;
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

/// `Ventes` made again with rows that are often equal to others, in every column, and dates the
/// calendar may not have.
fn repeat_rows(s: &crate::Session, sp: &Spec, r: &mut Rng) {
    let kinds = 1 + r.below(sp.rows / 2);
    let of: Vec<[CellValue; 8]> = (0..kinds)
        .map(|_| {
            let day = CellValue::DateTime(DAY0 + r.below(sp.days + 60) as f64);
            let some = |r: &mut Rng, v: CellValue| if r.chance(10) { CellValue::Null } else { v };
            [
                day.clone(),
                day,
                CellValue::Int(1 + r.below(sp.products) as i64),
                CellValue::Int(1 + r.below(sp.stores) as i64),
                CellValue::Int(1 + r.below(3) as i64),
                {
                    let v = CellValue::Int(r.below(6) as i64);
                    some(r, v)
                },
                {
                    let v = CellValue::Decimal(r.below(100) as i64 * 1_000_000);
                    some(r, v)
                },
                CellValue::Real(1.5 * r.below(1000) as f64),
            ]
        })
        .collect();
    let mut cols: Vec<Vec<CellValue>> = vec![Vec::new(); 8];
    for _ in 0..sp.rows {
        let row = r.pick(&of).clone();
        for (c, v) in cols.iter_mut().zip(row) {
            c.push(v);
        }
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
    let cols = names.iter().zip(cols);
    let cols = cols
        .map(|(n, v)| (n.to_string(), packed(col(v), sp.seg)))
        .collect();
    super::super::inject_table(s, "Ventes", sp.rows as usize, cols);
}

#[test]
fn a_condition_sees_the_equal_rows_and_the_blank_row() {
    let mut counts = (0u64, 0u64);
    let mut failures = Vec::new();
    for seed in 0xE0A1_0001..0xE0A1_0001 + 6u64 {
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 80 + r.below(150),
            days: 520 + r.below(100),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        repeat_rows(&s, &sp, &mut r);
        for _ in 0..12 {
            let kept = match r.below(4) {
                // (the calendar's blank row passes this)
                0 => format!(
                    "FILTER({}, Calendrier[Mois] < {})",
                    r.pick(&["Calendrier", "ALL(Calendrier)"]),
                    r.below(12)
                ),
                1 => format!("FILTER(ALL(Ventes), {})", per_row(&mut r)),
                _ => format!("FILTER(Ventes, {})", per_row(&mut r)),
            };
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", CALCULATE([CA], {kept})) \
                 ORDER BY Magasin[Region]"
            );
            if let Some(d) = differs(&mut s, &q, &mut counts) {
                failures.push(format!("seed {seed} {sp:?}\n  {d}"));
            }
        }
    }
    println!("{counts:?}");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(counts.1 * 2 >= counts.0, "{counts:?}");
}

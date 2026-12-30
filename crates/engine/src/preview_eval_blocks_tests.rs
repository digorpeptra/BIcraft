//! Row expressions evaluated by blocks (`preview_eval_blocks.rs`) against the evaluator, row by row
//! and with the path off: random star schemas (`preview_eval_storage_fuzz.rs`), random row
//! expressions, iterators and contexts, whose results must be the same bits.
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use serde_json::{Value, json};

use super::storage::blocks::vectors::set_vectors_off;
use super::storage::blocks::{blocks_hits, set_blocks_off};
use super::storage_fuzz::{Rng, Spec, big_spec, model, spec};
use super::storage_tests::evaluate;

/// A row expression over `Ventes`: numbers of every type, blanks, related values, branches, and
/// errors some rows meet (a Currency divided by zero).
fn number(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.chance(20) {
        return match r.below(12) {
            0 | 1 => "Ventes[Quantite]".into(),
            2 | 3 => "Ventes[Montant]".into(),
            4 | 5 => "Ventes[Poids]".into(),
            6 => "RELATED(Produit[Prix])".into(),
            7 => "MONTH(Ventes[Date])".into(),
            8 => "LEN(RELATED(Produit[Categorie]))".into(),
            9 => "BLANK()".into(),
            10 => format!("{}.{}", r.below(4), r.below(100)),
            _ => format!("{}", r.below(5)),
        };
    }
    let d = depth - 1;
    match r.below(18) {
        14 => format!(
            "{}({}, {})",
            r.pick(&[
                "POWER",
                "MOD",
                "ROUNDUP",
                "ROUNDDOWN",
                "TRUNC",
                "QUOTIENT",
                "FLOOR",
                "MROUND"
            ]),
            number(r, d),
            number(r, 0)
        ),
        15 => format!(
            "{}({})",
            r.pick(&["SQRT", "EXP", "LN", "LOG10", "LOG", "TRUNC", "YEAR", "MINUTE"]),
            number(r, d)
        ),
        16 => format!(
            "DATEDIFF(Ventes[Date], Ventes[Livraison] + {}, {})",
            number(r, 0),
            r.pick(&["SECOND", "HOUR", "DAY", "WEEK", "MONTH", "QUARTER", "YEAR"])
        ),
        17 => format!("MONTH(EDATE(Ventes[Livraison], {}))", number(r, d)),
        0..=4 => format!(
            "({} {} {})",
            number(r, d),
            r.pick(&["+", "-", "*", "*", "/"]),
            number(r, d)
        ),
        5 | 6 => format!("DIVIDE({}, {})", number(r, d), number(r, d)),
        7 => format!("DIVIDE({}, {}, {})", number(r, d), number(r, d), number(r, d)),
        8 => format!("IF({}, {}, {})", condition(r, d), number(r, d), number(r, d)),
        9 => format!("IF({}, {})", condition(r, d), number(r, d)),
        10 => format!("ROUND({}, {})", number(r, d), r.below(4) as i64 - 1),
        11 => format!(
            "{}({}, {})",
            r.pick(&["MIN", "MAX", "COALESCE"]),
            number(r, d),
            number(r, d)
        ),
        12 => format!("{}({})", r.pick(&["ABS", "INT", "SIGN", "-"]), number(r, d)),
        _ => format!(
            "SWITCH(Ventes[Quantite], {}, {}, {}, {}, {})",
            r.below(4),
            number(r, d),
            r.below(9),
            number(r, d),
            number(r, d)
        ),
    }
}

fn condition(r: &mut Rng, depth: u32) -> String {
    let d = depth.saturating_sub(1);
    match r.below(9) {
        0 => format!("ISBLANK({})", number(r, d)),
        1 => format!("RELATED(Produit[Categorie]) = \"C0{}\"", 1 + r.below(4)),
        2 if depth > 0 => format!("NOT({})", condition(r, d)),
        3 if depth > 0 => format!("{} && {}", condition(r, d), condition(r, d)),
        4 if depth > 0 => format!("({} || {})", condition(r, d), condition(r, d)),
        5 if depth > 0 => format!("AND({}, {})", condition(r, d), condition(r, d)),
        _ => format!(
            "{} {} {}",
            number(r, d),
            r.pick(&["=", "==", "<>", "<", "<=", ">", ">="]),
            number(r, d)
        ),
    }
}

/// An iterator over `Ventes` the evaluator adds row after row (a `VAR` in its body), or by
/// combinations of values.
fn iterator(r: &mut Rng) -> String {
    let source = if r.chance(30) {
        format!("FILTER(Ventes, {})", condition(r, 1))
    } else {
        "Ventes".into()
    };
    let body = match r.below(7) {
        0 => number(r, 2),
        1 => format!(
            "VAR a = {} VAR b = a - {} RETURN IF(a > b, a, b)",
            number(r, 1),
            number(r, 1)
        ),
        // read in the filter context, once for the whole iteration
        2 => format!("VAR a = {} RETURN a * MAX(Ventes[Quantite])", number(r, 1)),
        // evaluated though the result does not read it: its error is the iterator's
        4 => format!(
            "VAR a = {} VAR b = Ventes[Montant] / Ventes[Quantite] RETURN a",
            number(r, 1)
        ),
        // the name of an outer variable
        3 => format!("VAR q = {} RETURN q + 1", number(r, 2)),
        _ => format!("VAR a = {} RETURN {} + a", number(r, 2), number(r, 1)),
    };
    let f = *r.pick(&["SUMX", "SUMX", "SUMX", "AVERAGEX", "COUNTX", "MINX", "MAXX"]);
    let it = format!("{f}({source}, {body})");
    match r.below(5) {
        0 => format!("CALCULATE({it}, Ventes[Quantite] > {})", r.below(5)),
        1 => format!(
            "CALCULATE({it}, Calendrier[Mois] IN {{1, 2, {}}})",
            3 + r.below(9)
        ),
        2 => format!("VAR q = {} RETURN {it} + 0 * q", r.below(5)),
        _ => it,
    }
}

fn query(r: &mut Rng) -> String {
    let g = *r.pick(&[
        "Produit[Categorie]",
        "Magasin[Region]",
        "Calendrier[Mois]",
        "Ventes[Quantite]",
    ]);
    let m = iterator(r);
    match r.below(4) {
        0 => format!("EVALUATE ROW(\"v\", {m})"),
        1 => format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"v\", CALCULATE({m})) ORDER BY {g}"),
        _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {m}) ORDER BY {g}"),
    }
}

fn setting(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// The answer with nothing kept from before.
fn cleared(s: &mut crate::Session, q: &str) -> Result<Value, String> {
    s.execute("dax.clear_cache", &json!({})).unwrap();
    evaluate(s, q, true)
}

#[test]
fn row_expressions_by_blocks_give_the_bits_of_the_evaluation_row_by_row() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = setting("BICRAFT_FUZZ_CASES", 300);
    let start = setting("BICRAFT_FUZZ_SEED", 0xB10C_0001);
    let (mut answered, mut fast) = (0u64, 0u64);
    let mut failures = Vec::new();
    for m in 0..cases.div_ceil(25) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 500 + r.below(1500),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        for _ in 0..25 {
            let q = query(&mut r);
            let reference = evaluate(&mut s, &q, false);
            failures.extend(super::batch::plan_differs(&s, &q, &reference, 1e3));
            set_blocks_off(true);
            let off = cleared(&mut s, &q);
            set_blocks_off(false);
            // (as arrays of numbers or tagged values, then on vectors)
            set_vectors_off(true);
            let before = blocks_hits();
            let got = cleared(&mut s, &q);
            fast += u64::from(blocks_hits().1 > before.1);
            let warm = evaluate(&mut s, &q, true);
            set_vectors_off(false);
            let on = cleared(&mut s, &q);
            answered += u64::from(reference.is_ok());
            if reference != got || off != got || got != warm || on != got {
                failures.push(format!(
                    "seed {seed} {sp:?}\n  {q}\n  reference {reference:?}\n  off       {off:?}\n  got       {got:?}\n  warm      {warm:?}\n  vectors   {on:?}"
                ));
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{answered} answered, {fast} by blocks");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    // the path must run, else this compares the evaluator with itself
    assert!(
        answered * 10 >= cases * 5 && fast * 4 >= cases,
        "{answered} answered, {fast} by blocks"
    );
}

/// `FILTER` changes no filter context: what the body reads there is read over the rows of the cell, not over
/// those the condition keeps (G773).
#[test]
fn an_aggregation_in_the_body_reads_the_rows_of_the_cell() {
    let sp = Spec {
        rows: 1_500,
        customers: 300,
        seg: 2_048,
        ..big_spec()
    };
    let mut s = model(&sp, 5);
    let rows = "FILTER(Ventes, Ventes[Quantite] <= 2 || Ventes[Quantite] = Ventes[Poids] * 0)";
    for body in [
        "VAR a = Ventes[Quantite] * 0 + 1 RETURN a * MAX(Ventes[Quantite])",
        "Ventes[Quantite] * 0 + COUNTROWS(Ventes)",
        "VAR a = Ventes[Quantite] * 0 + 1 RETURN a * 3",
    ] {
        for f in ["SUMX", "MAXX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"v\", {f}({rows}, {body})) \
                 ORDER BY Produit[Categorie]"
            );
            let reference = evaluate(&mut s, &q, false).unwrap();
            assert_eq!(cleared(&mut s, &q).unwrap(), reference, "{q}");
            // (the condition keeps some of the rows)
            let of_all = cleared(&mut s, &q.replace(rows, "Ventes")).unwrap();
            assert!(f == "MAXX" || reference != of_all, "{q}");
        }
        // one condition, as the filter it is, and the rows of another table's row
        for q in [
            format!(
                "EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"v\", \
                 CALCULATE(SUMX(FILTER(Ventes, Ventes[Quantite] < 2), {body}))) ORDER BY Magasin[Region]"
            ),
            format!(
                "EVALUATE ADDCOLUMNS(VALUES(Produit[Categorie]), \"v\", \
                 SUMX(Produit, SUMX(RELATEDTABLE(Ventes), {body}))) ORDER BY Produit[Categorie]"
            ),
        ] {
            let reference = evaluate(&mut s, &q, false).unwrap();
            assert_eq!(cleared(&mut s, &q).unwrap(), reference, "{q}");
        }
    }
}

#[test]
fn sums_of_doubles_by_blocks_are_the_same_bits_on_any_number_of_threads() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model(&big_spec(), 5);
    let q = "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"v\", \
             SUMX(Ventes, VAR p = Ventes[Poids] / 3 RETURN DIVIDE(p, RELATED(Produit[Prix])))) \
             ORDER BY Produit[Categorie]";
    let before = blocks_hits().1;
    let mut answers = Vec::new();
    for n in [1, 2, 7] {
        bicraft_scan::set_threads(Some(n));
        answers.push(cleared(&mut s, q).unwrap());
    }
    bicraft_scan::set_threads(None);
    assert_eq!(blocks_hits().1, before + 3);
    assert!(answers.iter().all(|a| *a == answers[0]));
}

/// The average of equal values is their exact sum, rounded once, by their count (Power BI Desktop's may differ from the value by
/// the last bit too), also where some of the tasks have no row of the cell: few cells, whose sums each task makes, over the rows
/// of a few days.
#[test]
fn an_average_of_equal_values_by_blocks_is_their_sum_by_their_count() {
    let _evaluator = crate::preview::by_evaluator();
    let sp = Spec {
        rows: 6_000,
        days: 240,
        ..big_spec()
    };
    let mut s = model(&sp, 5);
    // (n times one of these, divided by n, is another double for one n in three from 12 to 39)
    let mut moved = 0usize;
    for x in [7.99, 7.93, 7.82, 7.94, 7.83] {
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Ventes[Quantite], \"v\", \
             AVERAGEX(FILTER(Ventes, DAY(Ventes[Date]) IN {{3, 17}}), \
             VAR a = Ventes[Poids] + Ventes[Quantite] RETURN IF(a > 3, {x}, {x})), \"n\", \
             COUNTX(FILTER(Ventes, DAY(Ventes[Date]) IN {{3, 17}}), 1)) ORDER BY Ventes[Quantite]"
        );
        let before = blocks_hits().1;
        let got = cleared(&mut s, &q).unwrap();
        assert!(blocks_hits().1 > before);
        let rows = got["results"][0]["rows"].as_array().unwrap();
        assert!(rows.len() > 5, "{rows:?}");
        for r in rows {
            let n = r["[n]"].as_f64().unwrap();
            // (one product is rounded once, as the exact sum of the `n` values is)
            assert_eq!(r["[v]"], json!(x * n / n), "{r}");
            moved += usize::from(r["[v]"] != json!(x));
        }
    }
    assert!(moved > 0);
}

/// An iterator over few rows that a condition on several columns keeps adds them one by one, whichever
/// way they are found: a sum of doubles has the same last digits.
#[test]
fn few_rows_kept_are_added_one_by_one() {
    let sp = Spec {
        rows: 6_000,
        days: 240,
        ..big_spec()
    };
    let mut s = model(&sp, 5);
    let mut wrong = Vec::new();
    for f in ["SUMX", "AVERAGEX"] {
        for body in [
            "Ventes[Poids] / 3",
            "Ventes[Quantite] / 7 + Ventes[MagasinKey] / 3",
        ] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Calendrier[Date], \"v\", {f}(FILTER(Ventes, \
                 Ventes[Montant] >= Ventes[Quantite] || MONTH(Ventes[Date]) >= Ventes[Poids]), {body})) \
                 ORDER BY Calendrier[Date]"
            );
            let reference = evaluate(&mut s, &q, false).unwrap();
            if cleared(&mut s, &q).unwrap() != reference {
                wrong.push(q);
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// The first and the last of the texts the rows of each cell make: the texts themselves, the first
/// row's of those that compare equal; a text beside a number is refused as by the evaluator.
#[test]
fn the_least_and_greatest_text_of_each_cell_by_blocks() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        "Ventes[ClientKey] & \"-\" & Ventes[Poids]",
        "RELATED(Produit[Categorie]) & Ventes[Poids] & Ventes[ClientKey]",
        // (of one place in the order, and not the same)
        "IF(Ventes[Poids] > 500, \"é\", \"É\") & (Ventes[ClientKey] - Ventes[ClientKey])",
        "IF(Ventes[Poids] > 900, Ventes[ClientKey] & \"x\")",
        "IF(Ventes[Poids] > 900, Ventes[ClientKey] & \"x\", Ventes[Montant])",
    ] {
        for f in ["MINX", "MAXX"] {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"v\", {f}(Ventes, VAR a = {body} RETURN a)) \
                 ORDER BY Magasin[Region]"
            );
            let reference = evaluate(&mut s, &q, false);
            let before = blocks_hits().1;
            let got = cleared(&mut s, &q);
            let hit = blocks_hits().1 > before;
            if got != reference || hit != reference.is_ok() {
                wrong.push(format!("{q}\n  by blocks: {hit}\n  {reference:?}\n  {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// A block holds numbers as doubles (G286): a value, and a sum, that a double may not hold are the
/// evaluator's, to the last digit.
#[test]
fn whole_numbers_a_double_may_not_hold_keep_their_digits() {
    let mut s = model(&big_spec(), 5);
    let mut wrong = Vec::new();
    for body in [
        // each value
        "VAR a = Ventes[Quantite] RETURN a * 3000000000000001 + 1",
        // only their sum
        "VAR a = Ventes[Quantite] RETURN a * 800000000000001",
    ] {
        for f in ["SUMX", "MAXX"] {
            let q = format!("EVALUATE ROW(\"v\", {f}(Ventes, {body}))");
            set_blocks_off(true);
            let off = cleared(&mut s, &q);
            set_blocks_off(false);
            let got = cleared(&mut s, &q);
            if off.is_err() || got != off {
                wrong.push(format!("{q}\n  off {off:?}\n  got {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Whole numbers and Currency are added by the tasks, other numbers in the order of the rows: cells whose
/// rows go from one to the other, for a few of them or often, have the sums of the evaluator.
#[test]
fn cells_whose_values_change_kind_add_up_as_row_by_row() {
    let _evaluator = crate::preview::by_evaluator();
    let sp = Spec {
        rows: 6_000,
        ..big_spec()
    };
    let mut s = model(&sp, 5);
    let mut wrong = Vec::new();
    for (most, some) in [
        ("Ventes[Quantite] + 1", "Ventes[Poids] / 3"),
        ("Ventes[Montant] * 2", "Ventes[Poids] / 3"),
        ("Ventes[Montant] * 2", "Ventes[Quantite] + 1"),
        ("Ventes[Quantite] + 1", "Ventes[Montant] * 2"),
        ("Ventes[Poids] / 3", "Ventes[Quantite] + 1"),
    ] {
        for when in ["Ventes[ClientKey] = 7", "Ventes[ClientKey] > 7"] {
            for f in ["SUMX", "AVERAGEX", "MAXX", "COUNTX"] {
                for by in ["", "Produit[Categorie], ", "Produit[ProduitKey], "] {
                    let q = format!(
                        "EVALUATE SUMMARIZECOLUMNS({by}\"v\", {f}(Ventes, VAR a = IF({when}, {some}, {most}) \
                         RETURN a))"
                    );
                    let reference = evaluate(&mut s, &q, false).unwrap();
                    let before = blocks_hits().1;
                    let got = cleared(&mut s, &q).unwrap();
                    if got != reference || blocks_hits().1 == before {
                        wrong.push(format!("{q}\n  {reference:?}\n  {got:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

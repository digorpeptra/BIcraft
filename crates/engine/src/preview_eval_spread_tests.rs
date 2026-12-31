//! Standard deviations, variances and medians of columns of many values by many groups
//! (`Acc::Counts` and `Acc::Moments`, `preview_eval_storage.rs`) against the evaluator without the storage engine:
//! random star schemas (`preview_eval_storage_fuzz.rs`), the same bits.

use serde_json::json;

use super::storage::{counts_hits, numbers_hits, set_histogram_limit, squares_hits};
use super::storage_fuzz::{Rng, Spec, model, spec};
use super::storage_tests::evaluate;

#[test]
fn spreads_of_many_values_by_group_are_the_bits_of_the_cells_one_by_one() {
    // (a histogram of a few hundred slots instead of millions)
    set_histogram_limit(1 << 9);
    let (mut asked, mut squared, mut spreads) = (0u64, 0u64, 0u64);
    let (mut medians, mut fast) = (0u64, 0u64);
    let mut failures = Vec::new();
    for seed in 0x59_0001..0x59_0001 + 8u64 {
        let mut r = Rng(seed);
        let sp = Spec {
            rows: 300 + r.below(1000),
            ..spec(&mut r)
        };
        let mut s = model(&sp, seed);
        for _ in 0..12 {
            let one = |r: &mut Rng| {
                let of = format!(
                    "{}({})",
                    r.pick(&[
                        "STDEV.P", "STDEV.S", "VAR.P", "VAR.S", "MEDIAN", "MEDIAN", "MEDIAN"
                    ]),
                    r.pick(&[
                        "Ventes[Montant]",
                        "Ventes[Montant]",
                        "Ventes[Poids]",
                        "Ventes[Quantite]"
                    ])
                );
                match r.below(6) {
                    0 => format!("CALCULATE({of}, Ventes[Quantite] > {})", r.below(6)),
                    // several groups of the scan in a cell
                    1 => format!(
                        "CALCULATE({of}, Calendrier[Mois] IN {{1, 2, {}}})",
                        3 + r.below(9)
                    ),
                    2 => format!("CALCULATE({of}, DATESYTD(Calendrier[Date]))"),
                    _ => of,
                }
            };
            let (a, b) = (one(&mut r), one(&mut r));
            let g = "Magasin[Region], Calendrier[Mois]";
            let q = match r.below(4) {
                0 => "EVALUATE ADDCOLUMNS(VALUES(Produit[Categorie]), \"a\", CALCULATE(A), \"b\", CALCULATE(B)) \
                      ORDER BY Produit[Categorie]"
                    .to_string(),
                1 => "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Magasin[Region], \"t\"), \
                      Calendrier[Annee], \"a\", A, \"b\", B) ORDER BY [t], Magasin[Region], Calendrier[Annee]"
                    .to_string(),
                _ => format!("EVALUATE SUMMARIZECOLUMNS({g}, \"a\", A, \"b\", B) ORDER BY {g}"),
            };
            let q = q
                .replace("A, \"b\"", &format!("{a}, \"b\""))
                .replace("CALCULATE(A)", &format!("CALCULATE({a})"));
            let q = q
                .replace(" B)", &format!(" {b})"))
                .replace("CALCULATE(B)", &format!("CALCULATE({b})"));
            let reference = evaluate(&mut s, &q, false);
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let before = (counts_hits() + numbers_hits(), squares_hits());
            let got = evaluate(&mut s, &q, true);
            asked += 1;
            let median = q.contains("MEDIAN");
            medians += u64::from(median);
            fast += u64::from(median && counts_hits() + numbers_hits() > before.0);
            let spread = q.contains("STDEV") || q.contains("VAR.");
            spreads += u64::from(spread);
            squared += u64::from(spread && squares_hits() > before.1);
            if reference != got {
                failures.push(format!(
                    "seed {seed} {sp:?}\n  {q}\n  reference {reference:?}\n  got       {got:?}"
                ));
            }
        }
    }
    set_histogram_limit(1 << 22);
    println!(
        "{asked} asked, {fast} of {medians} by the values of each group, {squared} of {spreads} by sums of squares"
    );
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(fast * 4 >= medians * 3, "{fast} of {medians}");
    assert!(squared * 4 >= spreads * 3, "{squared} of {spreads}");
}

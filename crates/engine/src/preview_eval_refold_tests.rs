//! Grouped scans read from kept ones (`preview_eval_refold.rs`): over random star models (unknown
//! and blank keys, blanks, Currency, whole numbers, doubles, a relationship filtering both ways), a
//! query by a fine column, then others by coarser ones with filters, must give what the evaluator
//! gives without the storage engine; the folds are counted, so that one never taken shows.

use serde_json::json;

use super::cells_tests::shown;
use super::storage::refold::refolds;
use super::storage_fuzz::{Rng, model, spec};
use super::storage_tests::{evaluate, same};
use crate::Session;

/// Everything a state holds: exact sums, counts, first and last values, what is never folded.
const ITEMS: &str = "\"ca\", [CA], \"q\", [Qte], \"n\", [Lignes], \"lo\", MIN(Ventes[Quantite]), \
     \"hi\", MAX(Ventes[Montant]), \"avg\", AVERAGE(Ventes[Montant]), \"b\", COUNTBLANK(Ventes[Quantite]), \
     \"clients\", [Nb clients], \"kg\", [Poids total]";

/// `q` with the storage engine and what it keeps, against the evaluator without it.
fn agree(s: &mut Session, q: &str) {
    let got = evaluate(s, q, true);
    let want = evaluate(s, q, false);
    let ok = match (&want, &got) {
        (Ok(a), Ok(b)) => same(a, b),
        (a, b) => a == b,
    };
    assert!(ok, "{q}\nwithout the storage engine: {want:?}\nwith it: {got:?}");
}

#[test]
fn a_kept_scan_gives_the_coarser_ones() {
    let cases = std::env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(60usize);
    let mut r = Rng(20_261_223);
    let before = refolds();
    for _ in 0..cases {
        let mut sp = spec(&mut r);
        sp.rows = sp.rows.min(1500);
        let mut s = model(&sp, r.next());
        // a filter both queries have, on a column the fine one may or may not group by
        let base = *r.pick(&[
            "",
            "",
            ", TREATAS({\"C01\", \"C02\"}, Produit[Categorie])",
            ", FILTER(ALL(Ventes[Quantite]), Ventes[Quantite] > 2)",
        ]);
        let fine = *r.pick(&[
            "Calendrier[Date]",
            "Produit[ProduitKey]",
            "Calendrier[Mois]",
            "Calendrier[Annee], Calendrier[Mois]",
            "Magasin[MagasinKey], Calendrier[Mois]",
            "Ventes[Quantite]",
        ]);
        agree(
            &mut s,
            &format!("EVALUATE SUMMARIZECOLUMNS({fine}{base}, {ITEMS})"),
        );
        for _ in 0..4 {
            let groups = *r.pick(&[
                "Calendrier[Mois], ",
                "Calendrier[Annee], ",
                "Calendrier[Mois], Calendrier[Annee], ",
                "Produit[Categorie], ",
                "Magasin[Region], Calendrier[Annee], ",
                "Magasin[Region], ",
                "",
            ]);
            let filter = *r.pick(&[
                "",
                "TREATAS({2021}, Calendrier[Annee]), ",
                "TREATAS({2022, 2023}, Calendrier[Annee]), ",
                "FILTER(ALL(Calendrier[Mois]), Calendrier[Mois] < 5), ",
                "FILTER(ALL(Calendrier[Annee]), Calendrier[Annee] <> 2021), ",
                "TREATAS({\"C01\", \"C03\"}, Produit[Categorie]), ",
                "TREATAS({3, 4}, Ventes[Quantite]), ",
            ]);
            let base = base
                .strip_prefix(", ")
                .map(|b| format!("{b}, "))
                .unwrap_or_default();
            agree(
                &mut s,
                &format!("EVALUATE SUMMARIZECOLUMNS({groups}{base}{filter}{ITEMS})"),
            );
        }
    }
    let folded = refolds() - before;
    assert!(folded > cases, "{folded} folds in {cases} cases");
}

/// A sum beside a measure that reads it by date is not scanned again, wherever it stands, and a
/// measure without dates does not change the order.
#[test]
fn a_sum_beside_its_running_total_is_read_from_it() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(12);
    let mut sp = spec(&mut r);
    (sp.rows, sp.days) = (3000, 800);
    let mut s = model(&sp, 5);
    for (items, folds) in [
        ("\"CA\", [CA], \"YTD\", [CA YTD]", true),
        ("\"YTD\", [CA YTD], \"CA\", [CA]", true),
        (
            "\"CA\", [CA], \"N-1\", [CA] - CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date]))",
            true,
        ),
        (
            "\"Evolution\", DIVIDE([CA] - CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date])), [CA])",
            true,
        ),
        ("\"Qte\", [Qte], \"YTD\", [CA YTD]", false),
        ("\"Qte\", [Qte], \"Part\", [Part CA]", false),
    ] {
        for filter in ["", "TREATAS({2021}, Calendrier[Annee]), "] {
            s.execute("dax.clear_cache", &json!({})).unwrap();
            let before = refolds();
            let q = format!("EVALUATE SUMMARIZECOLUMNS(Calendrier[Mois], {filter}{items})");
            agree(&mut s, &q);
            assert_eq!(refolds() > before, folds, "{q}");
        }
    }
}

/// The same in a visual.
#[test]
fn a_visual_reads_a_sum_from_its_running_total() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(13);
    let mut sp = spec(&mut r);
    (sp.rows, sp.days) = (3000, 800);
    let mut s = model(&sp, 6);
    s.execute("report.new", &json!({})).unwrap();
    s.execute("page.add", &json!({"display_name": "Main"})).unwrap();
    let fields = json!([
        {"role": "Values", "field": "Calendrier[Mois]"},
        {"role": "Values", "field": "[CA]"},
        {"role": "Values", "field": "[CA YTD]"},
    ]);
    let before = refolds();
    let got = shown(&mut s, &fields, None, false);
    assert!(refolds() > before, "{got}");
    super::set_storage_engine(false);
    let want = shown(&mut s, &fields, None, false);
    super::set_storage_engine(true);
    assert_eq!(got["status"], "ok", "{got}");
    assert!(same(&want["rows"], &got["rows"]), "{want}\n{got}");
}

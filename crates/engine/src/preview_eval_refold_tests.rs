//! Grouped scans read from kept ones (`preview_eval_refold.rs`): over random star models (unknown
//! and blank keys, blanks, Currency, whole numbers, doubles, a relationship filtering both ways), a
//! query by a fine column, then others by coarser ones with filters, must give what the evaluator
//! gives without the storage engine; the folds are counted, so that one never taken shows.

use serde_json::{Value, json};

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
fn a_visual_shows_a_sum_beside_its_running_total() {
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
    let got = shown(&mut s, &fields, None, false);
    super::set_storage_engine(false);
    let want = shown(&mut s, &fields, None, false);
    super::set_storage_engine(true);
    assert_eq!(got["status"], "ok", "{got}");
    assert!(same(&want["rows"], &got["rows"]), "{want}\n{got}");
}

/// The choices of slicers, one after the other, over random models: cards and groupings under them give what the
/// evaluator gives without the storage engine in a session of its own, and read the rows for the first ones alone (G960).
#[test]
fn a_slicers_next_choices_read_no_row() {
    let mut r = Rng(20_261_229);
    let (mut read_again, mut asked) = (0, 0);
    for _ in 0..40 {
        let mut sp = spec(&mut r);
        sp.rows = sp.rows.clamp(900, 1500);
        let seed = r.next();
        let (mut s, mut apart) = (model(&sp, seed), model(&sp, seed));
        let by = *r.pick(&["", "Magasin[MagasinKey], "]);
        for k in 0..9u64 {
            // (each click changes one of the slicers; none comes back to what was shown)
            let (year, first) = (2023 + k.div_ceil(2) % 3, 1 + k / 2 % 4);
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS({by}TREATAS({{{year}}}, Calendrier[Annee]), \
                 TREATAS({{\"C0{first}\", \"C0{}\"}}, Produit[Categorie]), \"ca\", [CA], \"n\", [Lignes])",
                first % 4 + 1
            );
            let got = s
                .execute("dax.evaluate", &json!({"query": q, "detail": true}))
                .unwrap();
            let want = evaluate(&mut apart, &q, false).unwrap();
            let rows = |v: &Value| v["results"][0]["rows"].clone();
            assert!(same(&rows(&want), &rows(&got)), "{q}\n{want}\n{got}");
            if k >= 3 {
                asked += 1;
                let requests = got["detail"]["requests"].as_array().unwrap();
                let facts = requests.iter().filter(|x| x["table"] == "Ventes");
                let read: u64 = facts.filter_map(|x| x["rows_scanned"].as_u64()).sum();
                read_again += u64::from(read > 0);
            }
        }
    }
    // (some models have too few rows for a scan by both slicers)
    assert!(
        read_again * 4 <= asked,
        "{read_again} of {asked} questions read the rows again"
    );
}

/// What each kind of visual shows under slicers clicked one choice after the other, the slicers' own columns among those it
/// groups by: what the evaluator gives, no row being read after the first choices, for several sums read at once and for
/// distinct values too (G960).
#[test]
fn every_kind_of_value_follows_a_slicer_without_the_rows() {
    let mut r = Rng(20_270_102);
    let mut sp = spec(&mut r);
    (sp.rows, sp.days) = (40_000, 800);
    let seed = r.next();
    for value in [
        "[CA]",
        "[Qte]",
        "[Lignes]",
        "AVERAGE(Ventes[Montant])",
        "COUNTBLANK(Ventes[Quantite])",
        "[CA] + 2 * [Qte]",
        "DISTINCTCOUNT(Ventes[ProduitKey])",
        "DISTINCTCOUNTNOBLANK(Ventes[Quantite])",
        "DISTINCTCOUNT(Ventes[Date])",
    ] {
        for by in [
            "",
            "Magasin[Region], ",
            "Produit[Categorie], ",
            "Calendrier[Annee], ",
        ] {
            let (mut s, mut apart) = (model(&sp, seed), model(&sp, seed));
            let order = match by.trim_end_matches(", ") {
                "" => String::new(),
                by => format!(" ORDER BY {by}"),
            };
            for k in 0..10u64 {
                let (year, first) = (2021 + k.div_ceil(2) % 3, 1 + k / 2 % 4);
                let q = format!(
                    "EVALUATE SUMMARIZECOLUMNS({by}TREATAS({{{year}}}, Calendrier[Annee]), \
                     TREATAS({{\"C0{first}\", \"C0{}\"}}, Produit[Categorie]), \"v\", {value}){order}",
                    first % 4 + 1
                );
                let asked = json!({"query": q, "detail": true});
                let got = s.execute("dax.evaluate", &asked).unwrap();
                let want = evaluate(&mut apart, &q, false).unwrap();
                let rows = |v: &Value| v["results"][0]["rows"].clone();
                assert!(same(&rows(&want), &rows(&got)), "{q}\n{want}\n{got}");
                let requests = got["detail"]["requests"].as_array().unwrap();
                let facts = requests.iter().filter(|x| x["table"] == "Ventes");
                let read: u64 = facts.filter_map(|x| x["rows_scanned"].as_u64()).sum();
                assert!(
                    k < 3 || read == 0,
                    "choice {k}: {q}\n{read} rows read\n{requests:#?}"
                );
            }
        }
    }
}

/// A visual grouped by a month or a category, under a slicer of another table clicked several times after the other pages of its
/// report were shown, whose scans are kept too: the second choice reads the rows once, not for a scan by every choice and again
/// for its own, and the next ones read none (G1510).
#[test]
fn a_grouped_visual_reads_the_rows_once_for_all_the_choices() {
    let mut r = Rng(20_270_101);
    let mut sp = spec(&mut r);
    sp.rows = 40_000;
    let seed = r.next();
    for by in [
        "Calendrier[Mois]",
        "Calendrier[Annee]",
        "Produit[Categorie]",
        "Calendrier[Annee], Calendrier[Mois]",
    ] {
        let (mut s, mut apart) = (model(&sp, seed), model(&sp, seed));
        for other in [
            "Calendrier[Date]",
            "Produit[Categorie]",
            "Ventes[Quantite]",
            "Calendrier[Annee]",
            "Calendrier[Mois]",
            "Produit[ProduitKey]",
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({other}, \"ca\", [CA])");
            evaluate(&mut s, &q, true).unwrap();
        }
        for (k, regions) in ["R1\", \"R2", "R2\", \"R3", "R1\", \"R3", "R3\", \"R4"]
            .into_iter()
            .enumerate()
        {
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS({by}, TREATAS({{\"{regions}\"}}, Magasin[Region]), \"ca\", [CA])"
            );
            let asked = json!({"query": q, "detail": true});
            let got = s.execute("dax.evaluate", &asked).unwrap();
            let want = evaluate(&mut apart, &q, false).unwrap();
            let rows = |v: &Value| v["results"][0]["rows"].clone();
            assert!(same(&rows(&want), &rows(&got)), "{q}\n{want}\n{got}");
            let requests = got["detail"]["requests"].as_array().unwrap();
            let facts = requests.iter().filter(|x| x["table"] == "Ventes");
            let read: u64 = facts.filter_map(|x| x["rows_scanned"].as_u64()).sum();
            let most = if k < 2 { sp.rows } else { 0 };
            assert!(
                read <= most,
                "choice {k} by {by}: {read} rows read\n{requests:#?}"
            );
        }
    }
}

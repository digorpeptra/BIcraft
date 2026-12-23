//! Composite measures over the cells of a grouping (`preview_eval_cells.rs`): random measures made
//! of sums, ratios, conditions, variables, `CALCULATE` and time intelligence over random star
//! models (unknown and blank keys, blanks, Currency, whole numbers and doubles, a relationship
//! filtering both ways), each evaluated over the cells and cell by cell, which must give the
//! same rows in the same order or the same error; the paths taken are counted, so that a silent
//! fall back shows.

use serde_json::{Value, json};

use super::storage::cells::{cells_hits, set_cells_off};
use super::storage_fuzz::{Rng, Spec, model, spec};
use super::storage_tests::{evaluate, same};
use crate::Session;

fn pick<'a>(r: &mut Rng, xs: &[&'a str]) -> &'a str {
    xs[r.below(xs.len() as u64) as usize]
}

/// The measures added to the star model, and whether every cell of a grouping by a month and a
/// category computes them at once.
const MEASURES: &[(&str, &str, bool)] = &[
    (
        "CA N-1",
        "CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date]))",
        true,
    ),
    ("Evolution", "DIVIDE([CA] - [CA N-1], [CA N-1])", true),
    (
        "Cumul",
        "VAR d = MAX(Calendrier[Date]) RETURN CALCULATE([CA], FILTER(ALL(Calendrier), Calendrier[Date] <= d))",
        true,
    ),
    (
        "Cumul 2",
        "CALCULATE([Qte], FILTER(ALL(Calendrier[Date]), Calendrier[Date] <= MAX(Calendrier[Date])))",
        true,
    ),
    (
        "Niveau",
        "SWITCH(TRUE(), [CA] > 100000, \"Haut\", [CA] > 0, \"moyen\", ISBLANK([CA]), BLANK(), \"BAS\")",
        true,
    ),
    (
        "Marge",
        "[CA] - SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[Prix]))",
        true,
    ),
    (
        "Ecart",
        "IF([CA] > 0, [CA] - CALCULATE([CA], ALL(Produit[Categorie])), -[CA])",
        true,
    ),
    ("CA C01", "CALCULATE([CA], Produit[Categorie] = \"C01\")", true),
    (
        "CA gardé",
        "CALCULATE([CA], KEEPFILTERS(Produit[Categorie] IN {\"C01\", \"C02\"})) + 0",
        true,
    ),
    (
        "Gardé N-1",
        "CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date]), KEEPFILTERS(Produit[Categorie] = \"C01\"))",
        true,
    ),
    (
        "Libellé",
        "\"N° \" & [Qte] & \" / \" & FORMAT([CA], \"#,0.00\")",
        true,
    ),
    (
        "Un ou tout",
        "IF(HASONEVALUE(Produit[Categorie]), [CA], [Qte]) + SELECTEDVALUE(Calendrier[Annee], 7)",
        true,
    ),
    (
        "Part N-1",
        "CALCULATE(DIVIDE([CA], CALCULATE([CA], ALL(Produit))), SAMEPERIODLASTYEAR(Calendrier[Date]))",
        true,
    ),
    ("Livré / CA", "DIVIDE([CA livré], [CA], -1)", true),
    (
        "Part vue",
        "DIVIDE([CA], CALCULATE([CA], ALLSELECTED(Produit)), 0)",
        true,
    ),
    (
        "Vue",
        "IF(ISINSCOPE(Calendrier[Mois]), COALESCE([Qte], 0), ROUND([CA] / 3, 1))",
        true,
    ),
    ("Bornes", "MAX([CA], [Qte]) - MIN([CA], 0) + [Qte] ^ 2", true),
    ("Double", "[Poids total] / [Qte]", true),
    (
        "Seuil",
        "VAR s = [Qte] RETURN IF(s > 3, CALCULATE([CA], ALL(Magasin)) / s, CALCULATE(s, ALL(Produit)))",
        true,
    ),
    (
        "Et ou",
        "IF(([CA] > 0 && [Qte] / 0 > 1) || NOT [Qte] > 2, [Nb clients], [Lignes] - 1)",
        true,
    ),
    (
        "YTD et N-1",
        "[CA YTD] - CALCULATE([CA YTD], DATEADD(Calendrier[Date], -1, YEAR))",
        true,
    ),
    ("Rang produit", "RANKX(ALL(Produit), [CA])", true),
    (
        "Rang serré",
        "RANKX(ALL(Produit[Categorie], Produit[ProduitKey]), [Qte], , ASC, DENSE)",
        true,
    ),
    (
        "Rang N-1",
        "RANKX(ALL(Produit), [CA], CALCULATE([CA], SAMEPERIODLASTYEAR(Calendrier[Date])), DESC, SKIP)",
        true,
    ),
    // what a cell needs depends on the cell itself
    (
        "Grandes ventes",
        "VAR s = [Qte] RETURN CALCULATE([CA], Ventes[Quantite] > s)",
        false,
    ),
    (
        "Moyenne",
        "AVERAGEX(VALUES(Magasin[MagasinKey]), [Evolution])",
        false,
    ),
    // errors in some cells
    ("Débordement", "[CA] * 100000000 * 100000000", false),
    ("Texte + 1", "IF([Qte] > 5, [Niveau] + 1, [CA])", false),
    ("Erreur", "IF([Qte] > 5, ERROR(\"trop\"), [CA])", false),
];

fn star(sp: &Spec, seed: u64) -> Session {
    let mut s = model(sp, seed);
    for (name, dax, _) in MEASURES {
        s.execute(
            "measure.add",
            &json!({"table": "Ventes", "name": name, "expression": dax}),
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    s
}

/// A random expression of the measures.
fn expr(r: &mut Rng, depth: u32) -> String {
    if depth == 0 || r.below(4) == 0 {
        return match r.below(8) {
            0 => "[CA]".into(),
            1 => "[Qte]".into(),
            2 => format!("{}", r.below(9) as i64 - 3),
            3 => "[Part CA]".into(),
            _ => {
                let (name, _, _) = MEASURES[r.below(MEASURES.len() as u64) as usize];
                format!("[{name}]")
            }
        };
    }
    let mut e = || expr(r, depth - 1);
    let (a, b, c) = (e(), e(), e());
    let op = pick(r, &["+", "-", "*", "/", ">", "=", "<>", "&"]);
    let filter = pick(
        r,
        &[
            "ALL(Produit)",
            "ALL(Calendrier)",
            "REMOVEFILTERS(Magasin[Region])",
            "ALLEXCEPT(Produit, Produit[Categorie])",
            "Produit[Categorie] = \"c02\"",
            "KEEPFILTERS(Magasin[Region] = \"R1\")",
            "Calendrier[Annee] = MAX(Calendrier[Annee]) - 1",
            "PREVIOUSMONTH(Calendrier[Date])",
            "DATESYTD(Calendrier[Date])",
            "USERELATIONSHIP(Ventes[Livraison], Calendrier[Date])",
            "VALUES(Magasin[Region])",
            "FILTER(ALL(Magasin), [Qte] > 5)",
            "TREATAS({2022}, Calendrier[Annee])",
        ],
    );
    match r.below(9) {
        0..=2 => format!("({a} {op} {b})"),
        3 => format!("DIVIDE({a}, {b}, {c})"),
        4 => format!("IF({a} > 2, {b}, {c})"),
        5 => format!("(VAR x = {a} VAR y = {b} RETURN IF(ISBLANK(x), y, x {op} y))"),
        6 if depth == 1 => {
            let g = pick(r, GROUPS);
            pick(r, &["IF(HASONEVALUE(#), @)", "(SELECTEDVALUE(#, 3) & @)"])
                .replace('#', g)
                .replace('@', &a)
        }
        6 => format!("COALESCE({a}, {b})"),
        _ => format!("CALCULATE({a}, {filter})"),
    }
}

const GROUPS: &[&str] = &[
    "Produit[Categorie]",
    "Produit[ProduitKey]",
    "Magasin[Region]",
    "Magasin[MagasinKey]",
    "Calendrier[Annee]",
    "Calendrier[Mois]",
    "Calendrier[Date]",
    "Ventes[Quantite]",
];

/// `q` with the cells one by one, then over all of them: the same rows, exact where no double is
/// read, or the same error. Whether it has rows.
fn agree(s: &mut Session, q: &str) -> bool {
    set_cells_off(true);
    let want = evaluate(s, q, true);
    set_cells_off(false);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let got = evaluate(s, q, true);
    let ok = match (&want, &got) {
        (Ok(a), Ok(b)) if q.contains("Poids") || q.contains("Double") => same(a, b),
        (a, b) => a == b,
    };
    assert!(ok, "{q}\ncell by cell: {want:?}\nat once: {got:?}");
    want.is_ok()
}

#[test]
fn composite_cells_agree_with_the_cells_one_by_one() {
    let cases = std::env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(260usize);
    let (shared, mut asked, mut took) = (cells_hits().1, 0, 0);
    let mut r = Rng(20_261_222);
    let mut s = Session::new();
    for case in 0..cases {
        if case % 20 == 0 {
            let mut sp = spec(&mut r);
            sp.rows = sp.rows.min(1500);
            sp.products = sp.products.min(40);
            s = star(&sp, r.next());
            let culture = pick(&mut r, &["en-US", "fr-FR", "tr-TR", "sv-SE"]);
            s.execute("model.set", &json!({"culture": culture})).unwrap();
        }
        let mut groups: Vec<&str> = Vec::new();
        while groups.len() < 1 + (case + 1) % 3 {
            let g = pick(&mut r, GROUPS);
            // a day per product and store is more cells than a test needs
            if !groups.contains(&g) && !(g == "Calendrier[Date]" && !groups.is_empty()) {
                groups.push(g);
            }
        }
        let filter = match r.below(4) {
            0 => ", TREATAS({\"C01\", \"C03\"}, Produit[Categorie])",
            1 => ", FILTER(ALL(Calendrier), Calendrier[Mois] < 5)",
            _ => "",
        };
        let items: Vec<String> = (0..1 + r.below(2))
            .map(|i| format!("\"v{i}\", {}", expr(&mut r, 2)))
            .collect();
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS({}{filter}, {})",
            groups.join(", "),
            items.join(", ")
        );
        let hits = cells_hits().0;
        if agree(&mut s, &q) && groups.len() > 1 {
            asked += items.len();
            took += cells_hits().0 - hits;
        }
    }
    assert!(
        took * 2 > asked && cells_hits().1 > shared,
        "{took} of {asked} at once, {} shared scans",
        cells_hits().1 - shared
    );
}

#[test]
fn the_measures_of_a_report_are_computed_at_once() {
    let sp = Spec {
        rows: 2500,
        products: 60,
        stores: 6,
        customers: 40,
        days: 900,
        seg: 2048,
        both: false,
        orphans: true,
        blanks: true,
    };
    let mut s = star(&sp, 7);
    for (name, _, at_once) in MEASURES {
        for groups in [
            "Calendrier[Mois], Produit[ProduitKey]",
            "Magasin[Region], Produit[ProduitKey]",
            "Calendrier[Annee], Calendrier[Mois], Produit[Categorie]",
        ] {
            let q = format!("EVALUATE SUMMARIZECOLUMNS({groups}, \"v\", [{name}])");
            let before = cells_hits().0;
            agree(&mut s, &q);
            assert_eq!(cells_hits().0 > before, *at_once, "{q}");
        }
    }
}

/// The usual form of a ranking, by the ranked column alone.
#[test]
fn a_ranking_by_its_only_column_is_computed_at_once() {
    let mut r = Rng(31);
    let sp = Spec {
        both: false,
        orphans: true,
        rows: 2000,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 8);
    for key in ["Produit[ProduitKey]", "Produit[Categorie]", "Magasin[Region]"] {
        for filter in ["", "TREATAS({\"C01\", \"C03\"}, Produit[Categorie]), "] {
            for item in [
                format!("IF(HASONEVALUE({key}), RANKX(ALL({key}), [CA]))"),
                format!("SELECTEDVALUE({key}, \"-\") & [Qte]"),
                format!("CALCULATE(SELECTEDVALUE({key}, \"-\"), Magasin[Region] = \"R1\") & [Qte]"),
                // no row of the other categories is left
                format!(
                    "CALCULATE(SELECTEDVALUE({key}, \"-\"), KEEPFILTERS(Produit[Categorie] = \"C01\")) & [Qte]"
                ),
            ] {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({key}, {filter}\"n\", [Lignes], \"v\", {item})");
                let before = cells_hits().0;
                assert!(agree(&mut s, &q), "{q}");
                assert!(cells_hits().0 > before, "{q}");
            }
        }
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The values a table of `fields` shows, with the candidates of a visual capped at `cap`.
pub(super) fn shown(s: &mut Session, fields: &Value, cap: Option<usize>, off: bool) -> Value {
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": fields}),
    )["visual"]
        .clone();
    run(s, "dax.clear_cache", json!({}));
    super::set_candidates_cap(cap);
    super::set_wide(cap.is_some());
    set_cells_off(off);
    let snap = s.snapshot();
    set_cells_off(false);
    super::set_wide(false);
    super::set_candidates_cap(None);
    let data = snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().into_iter().flatten())
        .find(|x| x["name"] == v)
        .map(|x| x["data"].clone())
        .unwrap_or_default();
    run(s, "visual.remove", json!({"page": "Main", "visual": v}));
    data
}

#[test]
fn a_visual_past_the_cap_shows_what_its_cells_give() {
    let mut r = Rng(5);
    let sp = Spec {
        both: false,
        rows: 1500,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 11);
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    for (name, _, at_once) in MEASURES {
        let fields = json!([
            {"role": "Values", "field": "Magasin[Region]"},
            {"role": "Values", "field": "Produit[ProduitKey]"},
            {"role": "Values", "field": format!("[{name}]")},
            {"role": "Values", "field": "[CA]"},
        ]);
        let want = shown(&mut s, &fields, None, true);
        let within = shown(&mut s, &fields, None, false);
        assert_eq!(want, within, "[{name}]");
        // past the cap: the same values, or the refusal
        let past = shown(&mut s, &fields, Some(3), false);
        if *at_once {
            assert_eq!(want["status"], "ok", "[{name}] {want}");
            assert_eq!(want, past, "[{name}]");
        } else if past["status"] == "ok" {
            assert_eq!(want, past, "[{name}]");
        }
    }
}

/// Among 1, 2, 2, 5: a tie shares the place of its first value, `SKIP` counts the values before it
/// and `DENSE` the different ones.
#[test]
fn a_tie_shares_its_place() {
    let among = (vec![1.0, 2.0, 2.0, 5.0], vec![1.0, 2.0, 5.0]);
    let places = |asc, dense| {
        [1.0, 2.0, 5.0].map(|x| match super::rank_among(&among, x, asc, dense) {
            super::V::Num(n) => n,
            _ => 0.0,
        })
    };
    assert_eq!(places(true, false), [1.0, 2.0, 4.0]);
    assert_eq!(places(true, true), [1.0, 2.0, 3.0]);
    assert_eq!(places(false, false), [4.0, 2.0, 1.0]);
    assert_eq!(places(false, true), [3.0, 2.0, 1.0]);
}

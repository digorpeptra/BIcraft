//! Composite measures over the cells of a grouping (`preview_eval_cells.rs`): random measures made
//! of sums, ratios, conditions, variables, `CALCULATE` and time intelligence over random star
//! models (unknown and blank keys, blanks, Currency, whole numbers and doubles, a relationship
//! filtering both ways), each evaluated over the cells and cell by cell, which must give the
//! same rows in the same order or the same error; the paths taken are counted, so that a silent
//! fall back shows.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::storage::cells::over::over_hits;
use super::storage::cells::{CellItem, cells_hits, set_cells_off};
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
        true,
    ),
    (
        "Moyenne",
        "AVERAGEX(VALUES(Magasin[MagasinKey]), [Evolution])",
        true,
    ),
    (
        "Rang vu",
        "RANKX(ALLSELECTED(Produit[Categorie]), DIVIDE([CA], [Qte]))",
        true,
    ),
    (
        "Rang dans",
        "RANKX(FILTER(ALL(Produit[Categorie], Produit[ProduitKey]), Produit[Categorie] = SELECTEDVALUE(Produit[Categorie])), [CA])",
        true,
    ),
    (
        "Meilleur mois",
        "MAXX(FILTER(VALUES(Calendrier[Mois]), [Qte] > 1), [CA] + Calendrier[Mois])",
        true,
    ),
    (
        "Magasins en hausse",
        "COUNTROWS(FILTER(VALUES(Magasin[MagasinKey]), [CA] > [CA N-1]))",
        true,
    ),
    // errors in some cells
    ("Débordement", "[CA] * 1E35", false),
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
    if let Some(why) = super::batch::plan_differs(s, q, &want, 1e3) {
        panic!("{why}");
    }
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
    let _evaluator = crate::preview::by_evaluator();
    let cases = std::env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(160usize);
    let (shared, mut asked, mut took) = (cells_hits().1, 0, 0);
    let seed = std::env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|n| n.parse().ok());
    let mut r = Rng(seed.unwrap_or(20_261_222));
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
    let _evaluator = crate::preview::by_evaluator();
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
        // (by year and not by month alone: the days of one month of several years are refused by `SAMEPERIODLASTYEAR`)
        for groups in [
            "Calendrier[Annee], Produit[ProduitKey]",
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

/// The rows of a table of values, or of a small table, with composite measures: at once, as one by
/// one; with a filter around them, and `ALLSELECTED` in the measure.
#[test]
fn composite_measures_of_a_tables_rows_are_computed_at_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(77);
    let sp = Spec {
        both: false,
        orphans: true,
        rows: 2000,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 9);
    for q in [
        "ADDCOLUMNS(VALUES(Produit[ProduitKey]), \"v\", [Evolution])",
        "ADDCOLUMNS(VALUES(Calendrier[Mois]), \"v\", Calendrier[Mois] * [CA] / [Qte])",
        "ADDCOLUMNS(ALL(Produit[Categorie], Produit[ProduitKey]), \"v\", IF([Qte] > 3, [Part vue], -1))",
        "TOPN(5, VALUES(Produit[ProduitKey]), DIVIDE([CA], [Qte]), ASC, Produit[ProduitKey])",
        "ROW(\"v\", MAXX(Magasin, [CA] - [CA N-1]))",
    ] {
        for q in [
            format!("EVALUATE {q}"),
            format!(
                "EVALUATE CALCULATETABLE({q}, Produit[Categorie] <> \"C01\", Calendrier[Annee] = 2022, Calendrier[Mois] < 9)"
            ),
        ] {
            let before = over_hits()[0];
            assert!(agree(&mut s, &q), "{q}");
            assert!(over_hits()[0] > before, "{q}");
        }
    }
}

/// The products of a category, by category: a product's row has its category, which is left out of
/// the grouping unless a measure tells whether it is filtered.
#[test]
fn a_grouping_column_the_rows_imply_changes_nothing() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(79);
    let sp = Spec {
        both: false,
        rows: 2000,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 12);
    for (body, at_once) in [
        ("[Evolution]", true),
        // (whether the category is filtered is asked in each row's own context)
        (
            "CALCULATE(IF(ISFILTERED(Produit[Categorie]), [CA], [Qte]))",
            false,
        ),
        // the row's category is what is left once its key's filter is removed
        ("CALCULATE([CA] + [Qte], ALL(Produit[ProduitKey]))", true),
    ] {
        for groups in ["Produit[Categorie]", "Produit[Categorie], Calendrier[Annee]"] {
            for src in ["VALUES(Produit[ProduitKey])", "ALL(Produit[ProduitKey])"] {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({groups}, \"v\", SUMX({src}, {body}))");
                let before = over_hits()[1];
                assert!(agree(&mut s, &q), "{q}");
                assert!(over_hits()[1] > before || !at_once, "{q}");
            }
        }
    }
}

/// A column the grouping's own column decides, or not: a product's category, a category's product.
#[test]
fn another_column_of_the_groupings_table_is_read_off_its_rows() {
    let _evaluator = crate::preview::by_evaluator();
    let mut r = Rng(78);
    let sp = Spec {
        both: false,
        orphans: true,
        rows: 2000,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 10);
    for (key, other) in [
        ("Produit[ProduitKey]", "Produit[Categorie]"),
        ("Produit[Categorie]", "Produit[ProduitKey]"),
        ("Calendrier[Date]", "Calendrier[Mois]"),
        ("Calendrier[Annee], Calendrier[Mois]", "Calendrier[Date]"),
    ] {
        for filter in ["", "TREATAS({\"C01\", \"C03\"}, Produit[Categorie]), "] {
            for item in [
                format!("SELECTEDVALUE({other}, [Qte]) & [Qte]"),
                format!("IF(HASONEVALUE({other}), [CA], -1)"),
            ] {
                let q = format!("EVALUATE SUMMARIZECOLUMNS({key}, {filter}\"n\", [Lignes], \"v\", {item})");
                let before = cells_hits().0;
                assert!(agree(&mut s, &q), "{q}");
                assert!(cells_hits().0 > before, "{q}");
            }
        }
    }
}

/// Whether a few cells are computed at once is asked of each measure once: of measures that use one
/// another thirty times, eight deep, every path to the last one was followed.
#[test]
fn measures_used_many_times_are_looked_into_once() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Deep"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "T", "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
    );
    for k in 0..9 {
        let e = match k {
            0 => "1".to_string(),
            k => format!("COALESCE({})", vec![format!("[M{}]", k - 1); 30].join(", ")),
        };
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": format!("M{k}"), "expression": e}),
        );
    }
    let limits = super::super::PreviewLimits {
        rows_per_visual: 10,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: 1_000,
        fallback_rows: 1_000,
        budget: std::time::Duration::from_secs(3600),
        now: 0.0,
        utc_offset: 0.0,
    };
    let mut st = s.preview.acquire(&s);
    let mut ctx = super::super::Ctx {
        s: &s,
        st: &mut st,
        model: s.model.as_ref().unwrap(),
        limits: &limits,
    };
    let mut eng = super::Engine::new(&mut ctx);
    let last = eng.measure_def(None, "M8").unwrap();
    assert!(!eng.iterates_values(CellItem::Measure(&last), &mut HashSet::new(), 0));
}

/// The usual form of a ranking, by the ranked column alone.
#[test]
fn a_ranking_by_its_only_column_is_computed_at_once() {
    let _evaluator = crate::preview::by_evaluator();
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

/// By blocks, a chart with more combinations than are evaluated one by one says what stopped it: DAX's error, as with
/// few of them, and not their number.
#[test]
fn a_chart_past_the_cap_says_the_error_of_its_measure() {
    let mut r = Rng(5);
    let sp = Spec {
        both: false,
        rows: 1500,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 11);
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let failing = "IF(ISBLANK([CA]), BLANK(), ERROR(\"too much\"))";
    let measure = json!({"table": "Ventes", "name": "Failing", "expression": failing});
    run(&mut s, "measure.add", measure);
    run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": [{"role": "Category", "field": "Produit[ProduitKey]"},
                          {"role": "Series", "field": "Magasin[Region]"},
                          {"role": "Y", "field": "[Failing]"}]}),
    );
    let mut said = |cap: Option<usize>| {
        run(&mut s, "dax.clear_cache", json!({}));
        super::set_candidates_cap(cap);
        super::set_wide(cap.is_some());
        let (snap, _) = super::batch::by_plan(|| s.snapshot());
        super::set_wide(false);
        super::set_candidates_cap(None);
        let pages = snap["report"]["pages"].as_array().cloned().unwrap_or_default();
        let visuals = pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default());
        let data: Vec<Value> = visuals.map(|v| v["data"].clone()).collect();
        (data[0]["status"].clone(), data[0]["reason"].clone())
    };
    let (few, past) = (said(None), said(Some(3)));
    assert!(few.1.as_str().is_some_and(|r| r.contains("too much")), "{few:?}");
    assert_eq!(few, past);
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
    let among = super::storage::Ranked::new([2.0, 5.0, 1.0, 2.0].map(|x| (x, 0)).to_vec());
    let places = |asc, dense| {
        [1.0, 2.0, 5.0].map(|x| match super::rank_among(&among, (x, 0), asc, dense) {
            super::V::Num(n) => n,
            _ => 0.0,
        })
    };
    assert_eq!(places(true, false), [1.0, 2.0, 4.0]);
    assert_eq!(places(true, true), [1.0, 2.0, 3.0]);
    assert_eq!(places(false, false), [4.0, 2.0, 1.0]);
    assert_eq!(places(false, true), [3.0, 2.0, 1.0]);
}

/// The values a table lists in each cell are read from one scan of all the cells, and are those of
/// the cells one by one: by a dimension, by a column of the table, by both, in filters, where some
/// rows have no related row or a blank. One aggregation of each value needs no list: its scan by cell and
/// value is folded.
#[test]
fn the_values_of_every_cell_are_listed_from_one_scan() {
    let _evaluator = crate::preview::by_evaluator();
    let listed = || super::storage::LISTED_BY_CELL.with(std::cell::Cell::get);
    let folded = || super::storage::cells::percell::per_cell_hits().0;
    for (dirty, packed) in [(true, true), (true, false), (false, true)] {
        let mut s = super::storage_tests::star_with(66_000, dirty, packed);
        for groups in [
            "Produit[Categorie]",
            "Magasin[Region], Ventes[Quantite]",
            "Ventes[MagasinKey]",
        ] {
            for filter in ["", "TREATAS({1, 2, 7}, Ventes[Quantite]), "] {
                for (item, in_lists) in [
                    (
                        "AVERAGEX(VALUES(Ventes[ProduitKey]), CALCULATE(SUM(Ventes[Montant])))",
                        false,
                    ),
                    (
                        "AVERAGEX(VALUES(Ventes[ProduitKey]), CALCULATE(SUM(Ventes[Montant])) + 1)",
                        true,
                    ),
                    (
                        "SUMX(DISTINCT(Ventes[ClientKey]), CALCULATE(COUNTROWS(Ventes)) + 1)",
                        true,
                    ),
                ] {
                    let q = format!("EVALUATE SUMMARIZECOLUMNS({groups}, {filter}\"v\", {item})");
                    let before = (listed(), folded());
                    let at_once = evaluate(&mut s, &q, true).unwrap();
                    assert_eq!(
                        (listed() > before.0, folded() > before.1),
                        (in_lists, !in_lists),
                        "{q}"
                    );
                    s.execute("dax.clear_cache", &json!({})).unwrap();
                    set_cells_off(true);
                    let one_by_one = evaluate(&mut s, &q, true);
                    set_cells_off(false);
                    assert_eq!(at_once, one_by_one.unwrap(), "{q}");
                    s.execute("dax.clear_cache", &json!({})).unwrap();
                }
            }
        }
    }
}

/// `TOPN` by texts makes the sort key of each row's text once at most, however many times the row is
/// compared, and keeps the rows the general evaluator keeps: over a grouping, one with subtotals and
/// a plain table, upwards and downwards.
#[test]
fn a_selection_by_texts_makes_each_sort_key_once() {
    let mut r = Rng(80);
    let sp = Spec {
        both: false,
        rows: 2000,
        ..spec(&mut r)
    };
    let mut s = star(&sp, 13);
    let keyed = || super::ranks::TEXTS_KEYED.with(std::cell::Cell::get);
    let rolled = "SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Produit[Categorie], \"T\"), \"v\", [Qte])";
    for (rows, by) in [
        (
            "SUMMARIZECOLUMNS(Calendrier[Annee], Produit[Categorie], \"v\", [Qte])",
            "Calendrier[Annee], ASC, Produit[Categorie], DESC",
        ),
        (rolled, "[T], DESC, Produit[Categorie], ASC"),
        (rolled, "Produit[Categorie], DESC"),
    ] {
        let first = keyed();
        for n in [1, 3, 200] {
            let q = format!("EVALUATE TOPN({n}, {rows}, {by})");
            let count = format!("EVALUATE ROW(\"n\", COUNTROWS({rows}))");
            let count = evaluate(&mut s, &count, true).unwrap();
            let count = count["results"][0]["rows"][0]["[n]"].as_u64().unwrap() as usize;
            let want = evaluate(&mut s, &q, false).unwrap();
            let before = keyed();
            assert_eq!(evaluate(&mut s, &q, true).unwrap(), want, "{q}");
            let made = keyed() - before;
            assert!(made <= count, "{q}: {made} keys of {count} rows");
        }
        assert!(keyed() > first, "{rows}, {by}: texts compared as they are");
    }
}

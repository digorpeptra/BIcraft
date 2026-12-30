//! A query of one value ([`super`]): what its scan is grouped by, and its answers beside the
//! reference's.

use serde_json::{Value, json};

use super::super::storage_tests::{evaluate, same, star_with};
use crate::Session;

/// The column store's requests of `q`, with their grouping columns, and its rows.
fn asked(s: &mut Session, q: &str) -> (Vec<Vec<String>>, Value) {
    let v = s
        .execute("dax.evaluate", &json!({"query": q, "detail": true}))
        .unwrap();
    let requests = v["detail"]["requests"].as_array().unwrap();
    let groups = requests.iter().map(|r| {
        let by = r["group_by"].as_array().into_iter().flatten();
        by.map(|c| c.as_str().unwrap().to_string()).collect()
    });
    (groups.collect(), v["results"][0]["rows"].clone())
}

fn card(filter: &str) -> String {
    format!("EVALUATE ROW(\"x\", CALCULATE([CA], {filter}))")
}

/// A card's filter is read with the rows, the same answer as the reference's; another one on the same
/// column has the sums by the column made, which answer the next.
#[test]
fn the_filter_of_a_card_is_not_a_grouping_until_it_changes() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = star_with(4_000, false, true);
    let by_product = |g: &[Vec<String>]| g.iter().flatten().any(|c| c.contains("ProduitKey"));
    for (filter, grouped) in [
        ("Ventes[ProduitKey] <= 100", false),
        ("Ventes[ProduitKey] <= 100", false),
        ("Ventes[ProduitKey] <= 200", true),
        ("Ventes[ProduitKey] = 7", true),
    ] {
        let q = card(filter);
        let (groups, rows) = asked(&mut s, &q);
        assert_eq!(by_product(&groups), grouped, "{filter}: {groups:?}");
        let reference = evaluate(&mut s, &q, false).unwrap();
        assert!(same(&rows, &reference["results"][0]["rows"]), "{filter}: {rows}");
    }
    // a slicer's column, of another table: the sums that answer its other values
    let (groups, _) = asked(&mut s, &card("Produit[Categorie] = \"Cat03\""));
    assert!(
        groups.iter().flatten().any(|c| c.contains("Categorie")),
        "{groups:?}"
    );
    // (the caches emptied, it is the first one again)
    s.execute("dax.clear_cache", &json!({})).unwrap();
    assert!(!by_product(&asked(&mut s, &card("Ventes[ProduitKey] <= 200")).0));
}

/// Two values under two filters of one column share the sums by the column.
#[test]
fn values_under_several_filters_share_a_grouping() {
    let mut s = star_with(4_000, false, true);
    let q =
        "EVALUATE ROW(\"a\", CALCULATE([CA], Ventes[Quantite] = 3) - CALCULATE([CA], Ventes[Quantite] = 4))";
    let (groups, rows) = asked(&mut s, q);
    assert!(
        groups.iter().flatten().any(|c| c.contains("Quantite")),
        "{groups:?}"
    );
    let reference = evaluate(&mut s, q, false).unwrap();
    assert!(same(&rows, &reference["results"][0]["rows"]), "{rows}");
}

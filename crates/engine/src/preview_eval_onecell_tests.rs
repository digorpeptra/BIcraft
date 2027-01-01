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

/// A card under a slicer of a table of many members reads the rows of its members (G728), a bit for each; another choice
/// has the sums by the slicer's column made, which answer the next.
#[test]
fn a_slicer_of_many_members_is_a_filter_of_a_card_until_it_changes() {
    let _evaluator = crate::preview::by_evaluator();
    let mut s = Session::new();
    let rows = |n: u64, of: &dyn Fn(u64) -> String| (0..n).map(of).collect::<Vec<_>>().join(", ");
    let sales = rows(6_000, &|i| format!("{{{}, {}}}", i * 7_919 % 3_001, i % 97));
    let members = rows(3_000, &|k| format!("{{{k}, \"T{}\"}}", k * 31 % 11));
    let m = |columns: &str, rows: &str| format!("#table(type table [{columns}], {{{rows}}})");
    for (id, p) in [
        ("model.new", json!({"name": "M"})),
        (
            "table.import",
            json!({"name": "Sales", "m": m("Member = Int64.Type, Amount = Int64.Type", &sales)}),
        ),
        (
            "table.import",
            json!({"name": "People", "m": m("Member = Int64.Type, Town = text", &members)}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Member]", "to": "People[Member]"}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    for (town, grouped) in [("T3", false), ("T3", false), ("T5", true), ("T9", true)] {
        let q = format!("EVALUATE ROW(\"x\", CALCULATE(SUM(Sales[Amount]), People[Town] = \"{town}\"))");
        let (groups, rows) = asked(&mut s, &q);
        // (the requests before it are of the towns themselves)
        let of_sales = groups.last().unwrap();
        let by_town = of_sales.iter().any(|c| c.contains("Town"));
        assert_eq!(by_town, grouped, "{town}: {groups:?}");
        let reference = evaluate(&mut s, &q, false).unwrap();
        assert!(same(&rows, &reference["results"][0]["rows"]), "{town}: {rows}");
    }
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

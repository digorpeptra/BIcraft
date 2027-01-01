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

/// A card under one filter, then others on the same column, then one of another table: the answers of the reference, whatever the
/// questions before left. (That a second choice makes the sums by the column is G810's.)
#[test]
fn a_card_has_its_own_answer_under_each_filter_in_turn() {
    let mut s = star_with(4_000, false, true);
    for filter in [
        "Ventes[ProduitKey] <= 100",
        "Ventes[ProduitKey] <= 100",
        "Ventes[ProduitKey] <= 200",
        "Ventes[ProduitKey] = 7",
        "Produit[Categorie] = \"Cat03\"",
    ] {
        let q = card(filter);
        let (_, rows) = asked(&mut s, &q);
        let reference = evaluate(&mut s, &q, false).unwrap();
        assert!(same(&rows, &reference["results"][0]["rows"]), "{filter}: {rows}");
    }
}

/// A card under a slicer of a table of many members has its own answer under each choice in turn.
#[test]
fn a_card_has_its_own_answer_under_each_town_of_many_members() {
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
    for town in ["T3", "T3", "T5", "T9"] {
        let q = format!("EVALUATE ROW(\"x\", CALCULATE(SUM(Sales[Amount]), People[Town] = \"{town}\"))");
        let (_, rows) = asked(&mut s, &q);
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

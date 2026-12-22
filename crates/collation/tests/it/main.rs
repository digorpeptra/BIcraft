//! The collation against the orders Power BI Desktop gave, recorded by the engine crate's
//! oracles (crates/engine/tests/desktop/*.json, docs/formats/export-data.md).

use std::cmp::Ordering;

use bicraft_collation::Collation;
use bicraft_collation::desktop::TextOrder;
use serde_json::Value;

fn doc(name: &str) -> Value {
    let path = format!("{}/../engine/tests/desktop/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The texts of `key` (word numbers, 1-based), the blank left out.
fn texts(doc: &Value, key: &str) -> Vec<String> {
    let words = doc["words"].as_array().unwrap();
    doc[key]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| words[n.as_u64().unwrap() as usize - 1].as_str())
        .map(str::to_string)
        .collect()
}

/// `order` with each run of neighbours equal under DAX's `=` sorted by code points: Desktop
/// ordered such texts in no reproducible way, so only the order `=` tells apart is compared.
fn up_to_ties(order: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(order.len());
    let mut run: Vec<String> = Vec::new();
    for t in order {
        if run
            .last()
            .is_some_and(|last| TextOrder::default().compare_without_case(last, t) != Ordering::Equal)
        {
            run.sort();
            out.append(&mut run);
        }
        run.push(t.clone());
    }
    run.sort();
    out.append(&mut run);
    out
}

/// The default collation, which BIcraft's PBIX writer stores a column's sort order in, sorts the
/// 1,409 texts of `daxcol` as Power BI Desktop 2.161.732.0 sorted the column once it had loaded
/// it itself (combining marks one by one and several on one letter, marks after no letter,
/// U+034F, Latin Extended letters, Greek, Cyrillic, ligatures, symbols), texts equal under `=`
/// together; and the DAX evaluator's `sort_key` gives that same order.
#[test]
fn the_default_order_is_desktops_own_sort_of_a_stored_column() {
    let d = doc("dax_text_col.json");
    let desktop_order = texts(&d, "order_by_asc");
    assert!(desktop_order.len() > 1_300);
    let c = Collation::default();
    let mut ours = desktop_order.clone();
    ours.reverse();
    let third = ours.len() / 3;
    ours.rotate_left(third);
    ours.sort_by(|a, b| c.compare(a, b));
    let (ours, want) = (up_to_ties(&ours), up_to_ties(&desktop_order));
    if let Some(at) = ours.iter().zip(&want).position(|(a, b)| a != b) {
        panic!(
            "from {at}:\n  ours    {:?}\n  Desktop {:?}",
            ours.get(at..at + 6),
            want.get(at..at + 6)
        );
    }
    // one order: the DAX evaluator's key sorts as the writer's collation compares
    let mut keyed = desktop_order.clone();
    keyed.sort_by_key(|t| TextOrder::default().sort_key(t));
    let mut compared = desktop_order;
    compared.sort_by(|a, b| c.compare(a, b));
    assert_eq!(keyed, compared);
}

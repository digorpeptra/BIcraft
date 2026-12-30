//! What an operation over every row of a table holds at most, by row: a list of values, one for each row, is
//! some fifty bytes a row, which ends the process on a computer of little memory (G1068).

use serde_json::json;

use super::{Model, opened};

const ROWS: u64 = 2_000_000;

/// The most bytes a row of a table of facts that `steps`, then a save, hold.
fn by_row(what: &str, steps: &[(&str, serde_json::Value)]) -> u64 {
    let (mut s, _dir) = opened(&Model {
        kind: "star".into(),
        seed: 0,
        rows: ROWS,
        questions: Vec::new(),
    });
    bicraft_scan::set_threads(Some(1));
    let held = allocation_counter::measure(|| {
        for (id, p) in steps {
            s.execute(id, p).unwrap();
        }
        s.execute("file.save", &json!({})).unwrap();
    });
    let by_row = held.bytes_max / ROWS;
    println!("{what}: {by_row} bytes a row");
    by_row
}

/// A calculated column over a table of facts, computed as the file is saved: its values once each and a code
/// for each row, whatever the plan by blocks makes them of.
#[test]
fn a_calculated_column_is_not_held_as_a_list_of_values() {
    let p = json!({"table": "Ventes", "name": "Double", "expression": "Ventes[Quantite] * 2"});
    let held = by_row("a column", &[("column.add", p)]);
    assert!(held < 50, "{held} bytes a row");
}

/// A calculated table of as many rows as the facts: its two columns one after the other, not a list of rows.
#[test]
fn a_calculated_table_is_not_held_as_a_list_of_rows() {
    let e = "SELECTCOLUMNS(Ventes, \"q\", Ventes[Quantite], \"d\", Ventes[Quantite] * 2)";
    let p = json!({"name": "Copy", "partition": {"source_type": "calculated", "expression": e}});
    let held = by_row("a table", &[("table.add", p)]);
    assert!(held < 150, "{held} bytes a row");
}

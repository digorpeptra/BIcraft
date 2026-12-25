//! What saving a relationship over whole-number keys far apart takes at most (G652): alone in its
//! binary, since the peak is the whole process's. Linux tells it (`/proc/self/status`); elsewhere the
//! save runs and only its size is checked.

use bicraft_model::{Column, DataType, Partition, Relationship, SemanticModel, Table};
use bicraft_pbix::structural::{Cell, ColumnValues, StructuralData, TableValues};
use bicraft_vertipaq::CodedColumn;

/// The most memory the process has held, in MiB.
fn peak() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let kib: u64 = line.trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kib / 1024)
}

fn table(name: &str) -> Table {
    Table {
        name: name.into(),
        columns: vec![Column {
            name: "Key".into(),
            data_type: DataType::Int64,
            source_column: Some("Key".into()),
            ..Default::default()
        }],
        partitions: vec![Partition {
            name: name.into(),
            mode: Some("import".into()),
            source_type: "m".into(),
            expression: Some("#table({}, {})".into()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn a_save_of_keys_far_apart_takes_what_the_keys_take() {
    let model = SemanticModel {
        name: "Keys".into(),
        tables: vec![table("Customer"), table("Orders")],
        relationships: vec![Relationship {
            name: "00000000-0000-4000-a000-000000000001".into(),
            from_table: "Orders".into(),
            from_column: "Key".into(),
            to_table: "Customer".into(),
            to_column: "Key".into(),
            is_active: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    // 1,000 keys up to 10^8 and 5,000 rows, as the entry's table
    let keys = |rows: i64| (0..rows).map(|i| Cell::Int(1 + (i % 1_000) * 100_003)).collect();
    let values = |name: &str, rows| TableValues {
        name: name.into(),
        columns: vec![ColumnValues {
            name: "Key".into(),
            values: CodedColumn::from_values(keys(rows)).unwrap(),
        }],
    };
    let data = StructuralData {
        tables: vec![values("Customer", 1_000), values("Orders", 5_000)],
        columns: vec![],
        replaced_columns: vec![],
    };
    let before = peak();
    let part = bicraft_pbix::fresh::build_data_model_at(&model, &data, 134_116_992_000_000_000).unwrap();
    let read = bicraft_pbix::read_data_model(&part).unwrap();
    assert_eq!(read.relationships.len(), 1);
    assert!(part.len() < 1 << 20, "{} bytes", part.len());
    if let (Some(before), Some(after)) = (before, peak()) {
        // (an index of 10^8 entries takes 1.4 GB)
        assert!(after - before < 300, "{before} MiB before, {after} at most");
    }
}

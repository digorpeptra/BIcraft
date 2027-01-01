//! Structural saves through the whole PBIX pipeline on a synthetic package (runs everywhere):
//! values -> VertiPaq encoder -> `H$`/`R$` system tables -> storage rows -> ABF -> XPress9, then
//! read back and decoded. The database holds the tables of the Desktop 2.158 schema that the
//! edits touch (docs/formats/abf.md) and nothing else; all content is our own.

use bicraft_model::{Column, DataType, Partition, Relationship, SemanticModel, Table};
use bicraft_opc::Package;
use bicraft_pbix::structural::{
    Again, Cell, ColumnValues, DataModelEditor, PartitionRows, StructuralData, TableValues,
};
use bicraft_pbix::{DATA_MODEL, DataModelLimits, read_model};

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

const NOW: i64 = 134_116_992_000_000_000;

fn editor(pkg: &Package) -> DataModelEditor<'static> {
    DataModelEditor::open(&pkg.get(DATA_MODEL).unwrap().data, &DataModelLimits::default()).unwrap()
}

fn write(pkg: &Package, model: &SemanticModel, data: &StructuralData) -> Package {
    let bytes = editor(pkg).write_at(model, data, Some(NOW + 10)).unwrap();
    // the backup read by ranges, never held: the same part
    let source = &pkg.get(DATA_MODEL).unwrap().data.as_slice();
    let stored = DataModelEditor::open_stored(source, &DataModelLimits::default()).unwrap();
    assert!(!stored.holds_backup());
    assert!(stored.write_at(model, data, Some(NOW + 10)).unwrap() == bytes);
    let mut next = pkg.clone();
    next.put(DATA_MODEL, bytes, true);
    next
}

fn col(name: &str, t: DataType, tag: u32) -> Column {
    Column {
        name: name.into(),
        data_type: t,
        source_column: Some(name.into()),
        lineage_tag: Some(format!("00000000-0000-4000-8000-{tag:012}")),
        ..Default::default()
    }
}

fn table(name: &str, tag: u32, columns: Vec<Column>) -> Table {
    Table {
        name: name.into(),
        lineage_tag: Some(format!("00000000-0000-4000-9000-{tag:012}")),
        columns,
        partitions: vec![Partition {
            name: name.into(),
            mode: Some("import".into()),
            source_type: "m".into(),
            expression: Some(format!("#table({{}}, {{}}) // {name}")),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn values(name: &str, v: Vec<Cell>) -> ColumnValues {
    ColumnValues {
        name: name.into(),
        values: bicraft_vertipaq::CodedColumn::from_values(v).unwrap(),
    }
}

fn text(s: &str) -> Cell {
    Cell::Text(s.into())
}

fn relationship(from: &str, to: &str) -> Relationship {
    Relationship {
        name: "00000000-0000-4000-a000-000000000001".into(),
        from_table: from.into(),
        from_column: "Key".into(),
        to_table: to.into(),
        to_column: "Key".into(),
        is_active: true,
        ..Default::default()
    }
}

#[test]
fn synthetic_pbix_structural_round_trip() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let base = read_model(&pkg).unwrap();
    assert!(base.tables.is_empty());

    // Two tables and a relationship.
    let mut m = base.clone();
    m.tables.push(table(
        "Dim",
        1,
        vec![col("Key", DataType::Int64, 1), col("Name", DataType::String, 2)],
    ));
    m.tables.push(table(
        "Fact",
        2,
        vec![col("Key", DataType::Int64, 3), col("Amount", DataType::Double, 4)],
    ));
    m.relationships.push(relationship("Fact", "Dim"));
    let dim = TableValues {
        name: "Dim".into(),
        columns: vec![
            values("Key", vec![Cell::Int(10), Cell::Int(20), Cell::Int(30)]),
            values("Name", vec![text("b"), text("a"), text("B")]),
        ],
    };
    let fact = TableValues {
        name: "Fact".into(),
        columns: vec![
            values(
                "Key",
                vec![
                    Cell::Int(20),
                    Cell::Int(10),
                    Cell::Int(20),
                    Cell::Int(99),
                    Cell::Null,
                ],
            ),
            values(
                "Amount",
                vec![
                    Cell::Real(1.5),
                    Cell::Real(2.0),
                    Cell::Null,
                    Cell::Real(4.0),
                    Cell::Real(5.0),
                ],
            ),
        ],
    };
    let data = StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![dim.clone(), fact.clone()],
        columns: vec![],
    };
    let p1 = write(&pkg, &m, &data);
    let back = read_model(&p1).unwrap();
    assert_eq!(back.tables.len(), 2);
    assert_eq!(back.relationships.len(), 1);
    let e1 = editor(&p1);
    assert!(e1.changes(&back).is_empty());
    assert_eq!(e1.column_values("Dim", "Key").unwrap(), dim.columns[0].values);
    // "B" is the same dictionary entry as "b" for the engine: it reads back as the first spelling.
    assert_eq!(
        e1.column_values("Dim", "Name").unwrap(),
        vec![text("b"), text("a"), text("b")]
    );
    assert_eq!(e1.column_values("Fact", "Key").unwrap(), fact.columns[0].values);
    assert_eq!(
        e1.column_values("Fact", "Amount").unwrap(),
        fact.columns[1].values
    );

    // Renames, and new data for Fact (its relationship is rebuilt).
    let mut m2 = back.clone();
    let d = m2.tables.iter_mut().find(|t| t.name == "Dim").unwrap();
    d.name = "Dimension".into();
    d.columns.iter_mut().find(|c| c.name == "Name").unwrap().name = "Label".into();
    m2.relationships[0].to_table = "Dimension".into();
    let f = m2.tables.iter_mut().find(|t| t.name == "Fact").unwrap();
    f.partitions[0].expression = Some("#table({}, {}) // v2".into());
    let fact2 = TableValues {
        name: "Fact".into(),
        columns: vec![
            values("Key", vec![Cell::Int(30)]),
            values("Amount", vec![Cell::Real(7.0)]),
        ],
    };
    let ch = editor(&p1).changes(&m2);
    assert_eq!(
        ch.renamed_tables,
        vec![("Dim".to_string(), "Dimension".to_string())]
    );
    assert_eq!(ch.replaced_tables, vec!["Fact".to_string()]);
    let p2 = write(
        &p1,
        &m2,
        &StructuralData {
            replaced_columns: Vec::new(),
            tables: vec![fact2],
            columns: vec![],
        },
    );
    let back2 = read_model(&p2).unwrap();
    assert!(
        back2
            .table("Dimension")
            .and_then(|t| t.columns.iter().find(|c| c.name == "Label"))
            .is_some()
    );
    assert_eq!(back2.relationships.len(), 1);
    assert_eq!(back2.relationships[0].to_table, "Dimension");
    assert_eq!(
        editor(&p2).column_values("Fact", "Key").unwrap(),
        vec![Cell::Int(30)]
    );
    assert_eq!(editor(&p2).column_values("Dimension", "Label").unwrap().len(), 3);

    // Removals: every file the edits added for Fact goes with it.
    let mut m3 = back2.clone();
    m3.relationships.clear();
    m3.tables.retain(|t| t.name != "Fact");
    let p3 = write(&p2, &m3, &StructuralData::default());
    assert_eq!(read_model(&p3).unwrap().tables.len(), 1);
    let abf = bicraft_xpress9::decompress_datamodel(&p3.get(DATA_MODEL).unwrap().data, 1 << 30).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    assert!(abf.files().iter().all(|f| !f.path.contains("Fact")));
    assert!(abf.files().iter().any(|f| f.path.contains("Dim")));
}

/// Tables large enough for their columns to be encoded several at once: each column has its own
/// values, and an error names the column it is in.
#[test]
fn synthetic_pbix_large_tables() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let names = ["Key", "Name", "Amount", "Flag"];
    let types = [
        DataType::Int64,
        DataType::String,
        DataType::Double,
        DataType::Boolean,
    ];
    let mut m = read_model(&pkg).unwrap();
    let mut data = StructuralData::default();
    for (t, name) in ["One", "Two"].iter().enumerate() {
        let by = t as i64 + 1;
        let columns = names.iter().zip(types);
        let columns = columns
            .zip(0..)
            .map(|((n, ty), i)| col(n, ty, 10 * by as u32 + i));
        m.tables.push(table(name, by as u32, columns.collect()));
        // (a column asked for again once it is encoded)
        if let Some(c) = m.tables.last_mut().and_then(|t| t.columns.get_mut(1)) {
            c.sort_by_column = Some("Key".into());
        }
        let rows = || 0..5000i64;
        data.tables.push(TableValues {
            name: (*name).into(),
            columns: vec![
                values("Key", rows().map(|i| Cell::Int(i * by)).collect()),
                values(
                    "Name",
                    rows().map(|i| text(&format!("n{}", i % (7 * by)))).collect(),
                ),
                values(
                    "Amount",
                    rows().map(|i| Cell::Real(i as f64 / 4.0 + by as f64)).collect(),
                ),
                values("Flag", rows().map(|i| Cell::Bool(i % 3 == by - 1)).collect()),
            ],
        });
    }
    let written = editor(&write(&pkg, &m, &data));
    for t in &data.tables {
        for c in &t.columns {
            assert!(
                written.column_values(&t.name, &c.name).unwrap() == c.values,
                "{}[{}]",
                t.name,
                c.name
            );
            let coded = written.column_coded(&t.name, &c.name).unwrap();
            assert!(coded == c.values, "{}[{}] coded", t.name, c.name);
        }
    }
    // the values freed as they are written, one column at a time: the same part
    let freed = editor(&pkg)
        .with_encoding_room(0)
        .into_refreshed(&m, data.clone(), &[], &[], Some(NOW))
        .unwrap();
    assert!(freed.into_vec().unwrap() == editor(&pkg).write_at(&m, &data, Some(NOW)).unwrap());

    data.tables[1].columns[2].values = values("Amount", vec![text("x"); 5000]).values;
    let e = editor(&pkg)
        .write_at(&m, &data, Some(NOW))
        .unwrap_err()
        .to_string();
    assert!(e.contains("'Two'[Amount]"), "{e}");
}

/// The files of the columns and the new part in temporary files, or in memory where those cannot be made: the
/// part is the one written with everything held, whether each table is encoded before the write or by it.
#[test]
fn files_set_aside_make_the_same_part() {
    use bicraft_env::aside::SetAside;
    use std::sync::Arc;

    const ROWS: i64 = 150_000;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    m.tables
        .push(table("Dim", 1, vec![col("Key", DataType::Int64, 1)]));
    let mut fact = table(
        "Fact",
        2,
        vec![
            col("Key", DataType::Int64, 2),
            col("Name", DataType::String, 3),
            col("Amount", DataType::Double, 4),
        ],
    );
    let mut second = fact.partitions[0].clone();
    second.name = "Fact 2".into();
    fact.partitions.push(second);
    m.tables.push(fact);
    m.relationships.push(relationship("Fact", "Dim"));
    let rows = || 0..ROWS;
    let data = StructuralData {
        tables: vec![
            TableValues {
                name: "Dim".into(),
                columns: vec![values("Key", rows().map(|i| Cell::Int(i * 7)).collect())],
            },
            TableValues {
                name: "Fact".into(),
                columns: vec![
                    values("Key", rows().map(|i| Cell::Int(i * 49 % (ROWS * 7))).collect()),
                    values("Name", rows().map(|i| text(&format!("name {i}"))).collect()),
                    values("Amount", rows().map(|i| Cell::Real(i as f64 / 7.0)).collect()),
                ],
            },
        ],
        ..StructuralData::default()
    };
    let parts = [PartitionRows {
        table: "Fact".into(),
        rows: vec![60_000, ROWS as u64 - 60_000],
        refreshed: Vec::new(),
    }];
    let limits = DataModelLimits::default();
    let source = &pkg.get(DATA_MODEL).unwrap().data.as_slice();
    let open = || DataModelEditor::open_stored(source, &limits).unwrap();
    let whole = open().write_partitioned(&m, &data, &parts, Some(NOW)).unwrap();

    let dir = tempdir::TempDir::new("pbix-aside");
    for (at, there) in [(dir.to_path_buf(), true), (dir.join("none"), false)] {
        for early in [false, true] {
            let aside = Arc::new(SetAside::new(at.clone(), 0));
            let mut editor = open().with_set_aside(Arc::clone(&aside), 0);
            let mut data = data.clone();
            if early {
                let mut encoded = Vec::new();
                for t in &mut data.tables {
                    let given = std::mem::replace(
                        t,
                        TableValues {
                            name: t.name.clone(),
                            columns: Vec::new(),
                        },
                    );
                    let name = given.columns.last().unwrap().clone();
                    let counts = if t.name == "Fact" { &parts[0].rows[..] } else { &[] };
                    let (e, left) = editor.encode_table(&m, given, counts, usize::MAX);
                    assert!(
                        e.column(&name.name).unwrap().unwrap() == name.values,
                        "{}",
                        t.name
                    );
                    *t = left;
                    encoded.push(e);
                }
                editor = editor.with_encoded(encoded);
            }
            let part = editor.into_refreshed(&m, data, &parts, &[], Some(NOW)).unwrap();
            assert_eq!(aside.bytes() > 0, there);
            assert!(part.into_vec().unwrap() == whole, "early {early}, there {there}");
        }
    }
}

#[test]
fn synthetic_pbix_structural_refusals() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    m.tables
        .push(table("Dim", 1, vec![col("Key", DataType::Int64, 1)]));
    m.tables
        .push(table("Fact", 2, vec![col("Key", DataType::Int64, 2)]));
    m.relationships.push(relationship("Fact", "Dim"));
    let data = |dim: Vec<Cell>| StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![
            TableValues {
                name: "Dim".into(),
                columns: vec![values("Key", dim)],
            },
            TableValues {
                name: "Fact".into(),
                columns: vec![values("Key", vec![Cell::Int(1)])],
            },
        ],
        columns: vec![],
    };
    let ed = editor(&pkg);
    // Duplicate and blank keys on the "one" side.
    let e = ed
        .write(&m, &data(vec![Cell::Int(1), Cell::Int(1)]))
        .unwrap_err()
        .to_string();
    assert!(e.contains("duplicate"), "{e}");
    let e = ed
        .write(&m, &data(vec![Cell::Int(1), Cell::Null]))
        .unwrap_err()
        .to_string();
    assert!(e.contains("blank"), "{e}");
    // Missing data, and values that do not fit the column type.
    let e = ed.write(&m, &StructuralData::default()).unwrap_err().to_string();
    assert!(e.contains("no data was supplied"), "{e}");
    let mut bad = data(vec![Cell::Int(1)]);
    bad.tables[1].columns[0].values = bicraft_vertipaq::CodedColumn::from_values(vec![text("x")]).unwrap();
    assert!(ed.write(&m, &bad).is_err());
    // One-to-many (the "one" side first) is refused; many-to-many is written.
    m.relationships[0].from_cardinality = Some("one".into());
    m.relationships[0].to_cardinality = Some("many".into());
    let e = ed.write(&m, &data(vec![Cell::Int(1)])).unwrap_err().to_string();
    assert!(e.contains("one-to-many"), "{e}");
}

/// `RelationshipIndexStorage.Flags` of the only relationship of `pkg`.
fn relationship_flags(pkg: &Package) -> i64 {
    let abf = bicraft_xpress9::decompress_datamodel(&pkg.get(DATA_MODEL).unwrap().data, 1 << 30).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    let entry = abf.metadata_entry().unwrap();
    let t = bicraft_metadata::tables_from_sqlitedb_all(abf.data(entry).unwrap()).unwrap();
    let rows = t.rows("RelationshipIndexStorage");
    assert_eq!(rows.len(), 1);
    match rows[0].get("Flags") {
        Some(bicraft_metadata::MetaValue::Integer(f)) => *f,
        other => panic!("Flags: {other:?}"),
    }
}

/// Text keys match as the engine stores them (checked against Desktop 2.158, en-US): only ASCII
/// case merges, so `À` and `à` are two keys of the "one" side; imported keys lose trailing blanks
/// (`"A "` matches `a`). Unmatched and blank "many" keys set the index flag that gives the "one"
/// table its blank row.
#[test]
fn synthetic_pbix_text_relationship_keys() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    assert_eq!(m.culture.as_deref(), Some("en-US"));
    m.tables
        .push(table("Dim", 1, vec![col("Key", DataType::String, 1)]));
    m.tables
        .push(table("Fact", 2, vec![col("Key", DataType::String, 2)]));
    m.relationships.push(relationship("Fact", "Dim"));
    let data = |dim: Vec<Cell>, fact: Vec<Cell>| StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![
            TableValues {
                name: "Dim".into(),
                columns: vec![values("Key", dim)],
            },
            TableValues {
                name: "Fact".into(),
                columns: vec![values("Key", fact)],
            },
        ],
        columns: vec![],
    };
    let dim = || vec![text("À"), text("à"), text("a"), text("Ω"), text("ω")];
    let p = write(&pkg, &m, &data(dim(), vec![text("à"), text("A "), text("ω")]));
    assert_eq!(relationship_flags(&p), 0);
    assert_eq!(
        editor(&p).column_values("Fact", "Key").unwrap(),
        vec![text("à"), text("A"), text("ω")]
    );
    let p = write(&pkg, &m, &data(dim(), vec![text("à"), text("c")]));
    assert_eq!(relationship_flags(&p), 1);
    let p = write(&pkg, &m, &data(dim(), vec![text("à"), Cell::Null]));
    assert_eq!(relationship_flags(&p), 1);
    // Equal once stored: duplicates on the "one" side.
    let e = editor(&pkg)
        .write(&m, &data(vec![text("a"), text("A ")], vec![text("a")]))
        .unwrap_err()
        .to_string();
    assert!(e.contains("duplicate"), "{e}");
}

/// G236: a model written from columns already made canonical is, byte for byte, the one written
/// from their raw texts (which the writer makes canonical itself), in several cultures, with text
/// keys related many-to-one and one-to-one, a sort-by column and a table of two partitions.
#[test]
fn synthetic_pbix_canonical_columns_write_the_same_bytes() {
    use bicraft_pbix::structural::PartitionRows;
    use bicraft_vertipaq::system::TextStorage;
    let words = [
        "a", "A ", "b\t", "B", "é", "É", "e", "Ω", "ω ", "ı", "I", "i", "ch", "CH", "co-op", "coop", "", " ",
        "å", "Å", "z\u{1}",
    ];
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for (round, culture) in ["en-US", "fr-FR", "tr-TR", "sv-SE", "cs-CZ", "en-US", "fr-FR"]
        .into_iter()
        .enumerate()
    {
        let storage = TextStorage::for_culture(culture, true);
        let empty = SemanticModel {
            culture: Some(culture.into()),
            compatibility_level: Some(1606),
            ..Default::default()
        };
        let part = bicraft_pbix::fresh::empty_data_model_at(&empty, NOW).unwrap();
        let ed = DataModelEditor::open(&part, &DataModelLimits::default()).unwrap();
        let mut m = ed.base().clone();
        assert_eq!(m.culture.as_deref(), Some(culture));
        let mut label = col("Label", DataType::String, 2);
        label.sort_by_column = Some("Rank".into());
        m.tables.push(table(
            "Dim",
            1,
            vec![
                col("Key", DataType::String, 1),
                label,
                col("Rank", DataType::Int64, 3),
            ],
        ));
        let mut fact = table(
            "Fact",
            2,
            vec![col("Key", DataType::String, 4), col("Note", DataType::String, 5)],
        );
        let mut p2 = fact.partitions[0].clone();
        p2.name = "P2".into();
        p2.expression = Some("#table({}, {}) // P2".into());
        fact.partitions.push(p2);
        m.tables.push(fact);
        m.relationships.push(relationship("Fact", "Dim"));
        m.tables
            .push(table("Side", 3, vec![col("Key", DataType::String, 6)]));
        m.relationships.push(Relationship {
            name: "00000000-0000-4000-a000-000000000002".into(),
            from_cardinality: Some("one".into()),
            to_cardinality: Some("one".into()),
            cross_filtering_behavior: Some("bothDirections".into()),
            ..relationship("Side", "Dim")
        });
        // keys unique as stored, in their raw spelling
        let keys = |shift: usize| -> Vec<Cell> {
            let mut out: Vec<Cell> = Vec::new();
            for i in 0..words.len() {
                let w = words[(i * 5 + shift) % words.len()];
                let known = |c: &Cell| matches!(c, Cell::Text(t) if storage.equivalent(t, w));
                if !out.iter().any(known) {
                    out.push(text(w));
                }
            }
            out
        };
        let dim = keys(round);
        let n = dim.len();
        let rows = 40 + round;
        let mut some = |n: usize| -> Vec<Cell> {
            (0..n)
                .map(|_| match next(words.len() + 1) {
                    0 => Cell::Null,
                    k => text(words[k - 1]),
                })
                .collect()
        };
        let labels = (0..n).map(|i| text(&format!("L{i} "))).collect();
        let raw = StructuralData {
            replaced_columns: Vec::new(),
            tables: vec![
                TableValues {
                    name: "Dim".into(),
                    columns: vec![
                        values("Key", dim),
                        values("Label", labels),
                        values("Rank", (0..n as i64).rev().map(Cell::Int).collect()),
                    ],
                },
                TableValues {
                    name: "Fact".into(),
                    columns: vec![values("Key", some(rows)), values("Note", some(rows))],
                },
                TableValues {
                    name: "Side".into(),
                    columns: vec![values("Key", keys(round + 3))],
                },
            ],
            columns: vec![],
        };
        let mut canonical = raw.clone();
        for c in canonical.tables.iter_mut().flat_map(|t| &mut t.columns) {
            c.values = std::mem::take(&mut c.values).canonicalize(&storage).unwrap();
            assert!(c.values.is_canonical(&storage));
        }
        let parts = [PartitionRows {
            table: "Fact".into(),
            rows: vec![13, rows as u64 - 13],
            ..PartitionRows::default()
        }];
        let write = |data: &StructuralData| {
            ed.write_partitioned(&m, data, &parts, Some(NOW + 10))
                .unwrap_or_else(|e| panic!("{culture}: {e}"))
        };
        assert!(write(&raw) == write(&canonical), "{culture}: other bytes");
    }
}

/// Regression (G10): columns holding only blanks are written like the engine's (no
/// `.dictionary`, `StorageFileID` 0) and read back as blanks; an int64 column of at most 20 rows
/// per value is value-encoded.
#[test]
fn synthetic_pbix_columns_of_blanks() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    m.tables.push(table(
        "Blanks",
        7,
        vec![
            col("Key", DataType::Int64, 70),
            col("NoInt", DataType::Int64, 71),
            col("NoText", DataType::String, 72),
            col("NoReal", DataType::Double, 73),
        ],
    ));
    let rows = 6;
    let data = StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![TableValues {
            name: "Blanks".into(),
            columns: vec![
                values("Key", (1..=rows).map(Cell::Int).collect()),
                values("NoInt", vec![Cell::Null; 6]),
                values("NoText", vec![Cell::Null; 6]),
                values("NoReal", vec![Cell::Null; 6]),
            ],
        }],
        columns: vec![],
    };
    let p = write(&pkg, &m, &data);
    let e = editor(&p);
    for c in ["NoInt", "NoText", "NoReal"] {
        assert_eq!(e.column_values("Blanks", c).unwrap(), vec![Cell::Null; 6], "{c}");
    }
    assert_eq!(
        e.column_values("Blanks", "Key").unwrap(),
        (1..=rows).map(Cell::Int).collect::<Vec<_>>()
    );
    let back = read_model(&p).unwrap();
    assert!(e.changes(&back).is_empty());
}

/// (system table, column, decoded values).
type SystemColumn = (String, String, Vec<u32>);

/// Every metadata row of `table` in `pkg`'s `metadata.sqlitedb`, and the decoded values of the
/// columns of the system tables whose name starts with `prefix`.
fn storage(pkg: &Package, table: &str, prefix: &str) -> (Vec<bicraft_metadata::MetaRow>, Vec<SystemColumn>) {
    use bicraft_metadata::MetaValue;
    let abf = bicraft_xpress9::decompress_datamodel(&pkg.get(DATA_MODEL).unwrap().data, 1 << 30).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    let t =
        bicraft_metadata::tables_from_sqlitedb_all(abf.data(abf.metadata_entry().unwrap()).unwrap()).unwrap();
    let int = |r: &bicraft_metadata::MetaRow, c: &str| match r.get(c) {
        Some(MetaValue::Integer(i)) => *i,
        _ => 0,
    };
    let text = |r: &bicraft_metadata::MetaRow, c: &str| match r.get(c) {
        Some(MetaValue::Text(s)) => s.clone(),
        _ => String::new(),
    };
    let by_id = |table: &str, id: i64| t.rows(table).iter().find(|r| int(r, "ID") == id).unwrap().clone();
    let path = |file: i64| {
        let f = by_id("StorageFile", file);
        let folder = text(&by_id("StorageFolder", int(&f, "StorageFolderID")), "Path");
        format!("{folder}/{}", text(&f, "FileName")).replace('\\', "/")
    };
    let mut system = Vec::new();
    for st in t
        .rows("Table")
        .iter()
        .filter(|r| text(r, "Name").starts_with(prefix))
    {
        for c in t
            .rows("Column")
            .iter()
            .filter(|c| int(c, "TableID") == int(st, "ID"))
        {
            let cps = t
                .rows("ColumnPartitionStorage")
                .iter()
                .find(|r| int(r, "ColumnStorageID") == int(c, "ColumnStorageID"))
                .unwrap();
            let seg = by_id("SegmentStorage", int(cps, "SegmentStorageID"));
            let idf = abf.read(&path(int(cps, "StorageFileID"))).unwrap();
            let meta = bicraft_vertipaq::parse_idfmeta(abf.read(&path(int(&seg, "StorageFileID"))).unwrap())
                .unwrap();
            let ids =
                bicraft_vertipaq::decode_data_ids(idf, &meta, &bicraft_vertipaq::Limits::default()).unwrap();
            system.push((text(st, "Name"), text(c, "ExplicitName"), ids));
        }
    }
    (t.rows(table).to_vec(), system)
}

fn int_of(r: &bicraft_metadata::MetaRow, c: &str) -> i64 {
    match r.get(c) {
        Some(bicraft_metadata::MetaValue::Integer(i)) => *i,
        other => panic!("{c}: {other:?}"),
    }
}

/// Many-to-many and one-to-one relationships, stored as the engine stores them (Desktop 2.158
/// engine, structural check `rels`): many-to-many without storage (no index, both ends as they
/// are, blanks and duplicates allowed), one-to-one with two indexes (`RelationshipStorage2ID`), one
/// per direction, both ends unique.
#[test]
fn synthetic_pbix_relationship_cardinalities() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    m.tables.push(table(
        "A",
        1,
        vec![col("Key", DataType::Int64, 1), col("V", DataType::Int64, 2)],
    ));
    m.tables.push(table("B", 2, vec![col("Key", DataType::Int64, 3)]));
    m.tables.push(table("C", 3, vec![col("Key", DataType::Int64, 4)]));
    m.tables.push(table("D", 4, vec![col("Key", DataType::Int64, 5)]));
    let mut ab = relationship("A", "B");
    ab.to_cardinality = Some("many".into());
    ab.cross_filtering_behavior = Some("bothDirections".into());
    let mut cd = relationship("C", "D");
    cd.name = "00000000-0000-4000-a000-000000000002".into();
    cd.from_cardinality = Some("one".into());
    cd.to_cardinality = Some("one".into());
    m.relationships = vec![ab, cd];
    let ints = |v: &[Option<i64>]| {
        v.iter()
            .map(|x| x.map_or(Cell::Null, Cell::Int))
            .collect::<Vec<_>>()
    };
    let data = |d: Vec<Cell>| StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![
            TableValues {
                name: "A".into(),
                columns: vec![
                    values("Key", ints(&[Some(1), Some(1), Some(2), None, Some(3)])),
                    values("V", ints(&[Some(10), Some(11), Some(12), Some(13), Some(14)])),
                ],
            },
            TableValues {
                name: "B".into(),
                columns: vec![values("Key", ints(&[Some(2), Some(1), Some(2), None, Some(4)]))],
            },
            TableValues {
                name: "C".into(),
                columns: vec![values("Key", ints(&[Some(3), Some(1), Some(2), Some(4)]))],
            },
            TableValues {
                name: "D".into(),
                columns: vec![values("Key", d)],
            },
        ],
        columns: vec![],
    };
    let p = write(&pkg, &m, &data(ints(&[Some(5), Some(2), Some(3), Some(4)])));
    let back = read_model(&p).unwrap();
    assert!(editor(&p).changes(&back).is_empty());
    assert_eq!(back.relationships.len(), 2);
    let (rels, system) = storage(&p, "Relationship", "R$");
    let by_name = |n: &str| {
        rels.iter()
            .find(|r| matches!(r.get("Name"), Some(bicraft_metadata::MetaValue::Text(s)) if s == n))
            .unwrap()
    };
    let ab = by_name("00000000-0000-4000-a000-000000000001");
    assert_eq!(int_of(ab, "RelationshipStorageID"), 0);
    assert_eq!(int_of(ab, "RelationshipStorage2ID"), 0);
    assert_eq!(int_of(ab, "RefreshedTime"), 31_240_512_000_000_000);
    assert_eq!(int_of(ab, "CrossFilteringBehavior"), 2);
    let cd = by_name("00000000-0000-4000-a000-000000000002");
    assert_ne!(int_of(cd, "RelationshipStorageID"), 0);
    assert_ne!(int_of(cd, "RelationshipStorage2ID"), 0);
    // Two R$ tables, one per direction, named after the table each maps from.
    assert_eq!(system.len(), 2, "{system:?}");
    let forward = system.iter().find(|(t, _, _)| t.starts_with("R$C (")).unwrap();
    let reverse = system.iter().find(|(t, _, _)| t.starts_with("R$D (")).unwrap();
    // C keys 3,1,2,4 (hash ids 3..6) → D rows of 5,2,3,4: 3 → row 2, 1 → none, 2 → row 1, 4 → row 3.
    assert_eq!(forward.2, vec![0, 0, 0, 3, 0, 2, 4]);
    // D keys 5,2,3,4 → C rows: 5 → none, 2 → row 2, 3 → row 0, 4 → row 3.
    assert_eq!(reverse.2, vec![0, 0, 0, 0, 3, 1, 4]);
    assert_eq!(editor(&p).column_values("A", "Key").unwrap().len(), 5);
    // Removing the one-to-one relationship takes both indexes.
    let mut m2 = back.clone();
    m2.relationships.retain(|r| r.name.ends_with('1'));
    let p2 = write(&p, &m2, &StructuralData::default());
    assert!(storage(&p2, "RelationshipStorage", "R$").0.is_empty());
    assert!(storage(&p2, "Relationship", "R$").1.is_empty());
    // A one-to-one end must be unique on both sides.
    let e = editor(&pkg)
        .write(&m, &data(ints(&[Some(5), Some(5), Some(3), Some(4)])))
        .unwrap_err()
        .to_string();
    assert!(e.contains("duplicate"), "{e}");
}

/// User hierarchies: a new table's hierarchy and one added to an existing table, written with the
/// `U$` node table the engine builds (Desktop 2.158 engine, structural check `hier`: same data,
/// same nodes), then removed.
#[test]
fn synthetic_pbix_user_hierarchies() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    let mut g = table(
        "G",
        1,
        vec![
            col("Country", DataType::String, 1),
            col("City", DataType::String, 2),
            col("Year", DataType::Int64, 3),
        ],
    );
    let geo = serde_json::json!({"name": "Geo", "levels": [
        {"name": "Country", "ordinal": 0, "column": "Country"},
        {"name": "City", "ordinal": 1, "column": "City"}]});
    g.extra.insert("hierarchies".into(), serde_json::json!([geo]));
    m.tables.push(g);
    let t = |s: Option<&str>| s.map_or(Cell::Null, text);
    let rows = [
        (Some("France"), Some("Paris"), 2020),
        (Some("France"), Some("Lyon"), 2021),
        (Some("Spain"), Some("Madrid"), 2020),
        (Some("Spain"), Some("Lyon"), 2020),
        (None, Some("Oslo"), 2022),
        (Some("France"), Some("Paris"), 2022),
        (Some("Italy"), None, 2021),
        (Some("france"), Some("Nice"), 2021),
    ];
    let data = StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![TableValues {
            name: "G".into(),
            columns: vec![
                values("Country", rows.iter().map(|r| t(r.0)).collect()),
                values("City", rows.iter().map(|r| t(r.1)).collect()),
                values("Year", rows.iter().map(|r| Cell::Int(r.2)).collect()),
            ],
        }],
        columns: vec![],
    };
    let p = write(&pkg, &m, &data);
    let back = read_model(&p).unwrap();
    assert!(
        editor(&p).changes(&back).is_empty(),
        "{:?}",
        editor(&p).changes(&back)
    );
    let (hs, system) = storage(&p, "HierarchyStorage", "U$");
    assert_eq!(hs.len(), 1);
    let def = match hs[0].get("LevelDefinition") {
        Some(bicraft_metadata::MetaValue::Text(s)) => s.clone(),
        other => panic!("{other:?}"),
    };
    assert!(
        def.starts_with("$Country (") && def.contains(")$0$City (") && def.ends_with(")$4$"),
        "{def}"
    );
    let col = |n: &str| system.iter().find(|(_, c, _)| c == n).unwrap().2.clone();
    // The engine's nodes for these rows: countries (blank, France, Italy, Spain), then their cities.
    assert_eq!(col("MULTI_LEVEL_ID"), vec![2, 3, 5, 4, 6, 4, 7, 3, 2, 4, 5]);
    assert_eq!(col("PARENT_POS"), vec![0, 0, 0, 0, 1, 2, 2, 2, 3, 4, 4]);
    assert_eq!(col("FIRST_CHILD_POS"), vec![5, 6, 9, 10, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(col("CHILD_COUNT"), vec![2, 4, 2, 3, 0, 0, 0, 0, 0, 0, 0]);

    // A hierarchy added to the stored table (levels read from the stored H$ tables), with a
    // level on a value-encoded column.
    let mut m2 = back.clone();
    let g2 = m2.tables.iter_mut().find(|t| t.name == "G").unwrap();
    let hs2 = g2.extra.get_mut("hierarchies").unwrap().as_array_mut().unwrap();
    hs2.push(serde_json::json!({"name": "Time", "levels": [
        {"name": "Y", "ordinal": 0, "column": "Year"},
        {"name": "Town", "ordinal": 1, "column": "City"}]}));
    let ch = editor(&p).changes(&m2);
    assert_eq!(ch.added_hierarchies, vec![("G".to_string(), "Time".to_string())]);
    let p2 = write(&p, &m2, &StructuralData::default());
    let back2 = read_model(&p2).unwrap();
    assert!(editor(&p2).changes(&back2).is_empty());
    let (hs, system) = storage(&p2, "HierarchyStorage", "U$");
    assert_eq!(hs.len(), 2);
    assert_eq!(system.len(), 8);
    // Years 2020, 2021, 2022, then their towns (3, 3, 2): 3 + 8 nodes.
    let time = system
        .iter()
        .find(|(t, c, _)| t.contains("Time") && c == "PARENT_POS")
        .unwrap();
    assert_eq!(time.2, vec![0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3]);

    // Removing a hierarchy takes its U$ table; restructuring one rebuilds it.
    let mut m3 = back2.clone();
    let g3 = m3.tables.iter_mut().find(|t| t.name == "G").unwrap();
    g3.extra.insert(
        "hierarchies".into(),
        serde_json::json!([{"name": "Geo", "levels": [
        {"name": "Town", "ordinal": 0, "column": "City"}]}]),
    );
    let ch = editor(&p2).changes(&m3);
    assert_eq!(ch.removed_hierarchies.len(), 2);
    assert_eq!(ch.added_hierarchies, vec![("G".to_string(), "Geo".to_string())]);
    let p3 = write(&p2, &m3, &StructuralData::default());
    let back3 = read_model(&p3).unwrap();
    assert!(editor(&p3).changes(&back3).is_empty());
    let (hs, system) = storage(&p3, "HierarchyStorage", "U$");
    assert_eq!(hs.len(), 1);
    assert_eq!(system.len(), 4);
    let abf = bicraft_xpress9::decompress_datamodel(&p3.get(DATA_MODEL).unwrap().data, 1 << 30).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    assert_eq!(abf.files().iter().filter(|f| f.path.contains("U$")).count(), 8);

    // A level on a column without an attribute hierarchy is refused.
    let mut bad = back3.clone();
    let gb = bad.tables.iter_mut().find(|t| t.name == "G").unwrap();
    gb.columns
        .iter_mut()
        .find(|c| c.name == "Year")
        .unwrap()
        .extra
        .insert("isAvailableInMdx".into(), serde_json::json!(false));
    gb.extra.insert(
        "hierarchies".into(),
        serde_json::json!([{"name": "Y", "levels": [
        {"name": "Y", "ordinal": 0, "column": "Year"}]}]),
    );
    assert!(editor(&p3).write(&bad, &StructuralData::default()).is_err());
}

/// A new table of two partitions (Desktop 2.158 engine, structural check `parts`): one segment
/// file pair per column and partition named after the partition's position, which is also its
/// `PartitionStorage.DataObjectId` (the engine refuses the image otherwise), row numbers
/// continuing across partitions, one dictionary per column.
#[test]
fn synthetic_pbix_table_of_several_partitions() {
    use bicraft_pbix::structural::PartitionRows;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    let mut t = table(
        "P",
        9,
        vec![col("K", DataType::Int64, 90), col("S", DataType::String, 91)],
    );
    let mut p2 = t.partitions[0].clone();
    p2.name = "P2".into();
    p2.expression = Some("#table({}, {}) // P2".into());
    t.partitions.push(p2);
    m.tables.push(t);
    let data = StructuralData {
        replaced_columns: Vec::new(),
        tables: vec![TableValues {
            name: "P".into(),
            columns: vec![
                values("K", (1..=5).map(Cell::Int).collect()),
                values("S", ["a", "b", "a", "c", "d"].into_iter().map(text).collect()),
            ],
        }],
        columns: vec![],
    };
    let ed = editor(&pkg);
    let e = ed.write(&m, &data).unwrap_err().to_string();
    assert!(e.contains("rows of each"), "{e}");
    let rows = |r: Vec<u64>| {
        [PartitionRows {
            table: "P".into(),
            rows: r,
            ..PartitionRows::default()
        }]
    };
    assert!(
        ed.write_partitioned(&m, &data, &rows(vec![2, 2]), Some(NOW))
            .is_err()
    );
    let bytes = ed
        .write_partitioned(&m, &data, &rows(vec![2, 3]), Some(NOW + 10))
        .unwrap();
    let mut p = pkg.clone();
    p.put(DATA_MODEL, bytes, true);
    let back = read_model(&p).unwrap();
    assert_eq!(back.table("P").unwrap().partitions.len(), 2);
    assert!(editor(&p).changes(&back).is_empty());
    assert_eq!(
        editor(&p).column_values("P", "K").unwrap(),
        (1..=5).map(Cell::Int).collect::<Vec<_>>()
    );
    let (storages, _) = storage(&p, "PartitionStorage", "");
    let mut positions: Vec<(i64, i64)> = storages
        .iter()
        .filter(|r| matches!(r.get("Name"), Some(bicraft_metadata::MetaValue::Text(n)) if n.starts_with('P')))
        .map(|r| (int_of(r, "StoragePosition"), int_of(r, "DataObjectId")))
        .collect();
    positions.sort_unstable();
    assert_eq!(positions, vec![(0, 0), (1, 1)]);
    let abf = bicraft_xpress9::decompress_datamodel(&p.get(DATA_MODEL).unwrap().data, 1 << 30).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    let names: Vec<&str> = abf
        .files()
        .iter()
        .map(|f| f.path.as_str())
        .filter(|f| f.contains(".S ("))
        .collect();
    assert!(
        names.iter().any(|f| f.ends_with(".0.idf")) && names.iter().any(|f| f.ends_with(".1.idf")),
        "{names:?}"
    );
    assert_eq!(names.iter().filter(|f| f.ends_with(".dictionary")).count(), 1);
    // Row numbers continue: the second partition's row-number segment starts at row 2.
    assert_eq!(
        editor(&p)
            .column_values("P", bicraft_metadata::ROW_NUMBER_NAME)
            .unwrap(),
        (0..5).map(Cell::Int).collect::<Vec<_>>()
    );
}

/// `SegmentMapStorage` rows of a package: (`RecordCount`, `SegmentCount`, `Type`).
fn segment_maps(pkg: &Package) -> Vec<(i64, i64, i64)> {
    let (rows, _) = storage(pkg, "SegmentMapStorage", "(none)");
    rows.iter()
        .map(|r| {
            (
                int_of(r, "RecordCount"),
                int_of(r, "SegmentCount"),
                int_of(r, "Type"),
            )
        })
        .collect()
}

/// G50: tables of several segments, with the segment size lowered so the boundaries are cheap to
/// reach: a table that fills its segments exactly, one with a short last segment, runs of equal
/// values and blanks across the boundaries, and a table of two partitions whose first one is one
/// full segment. Every value and row number reads back, with one segment-map row per segment
/// count.
#[test]
fn synthetic_pbix_tables_of_several_segments() {
    use bicraft_pbix::structural::PartitionRows;
    const SEGMENT: u64 = 1000;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    let columns = |tag: u32| {
        vec![
            col("K", DataType::Int64, tag),
            col("S", DataType::String, tag + 1),
            col("A", DataType::Double, tag + 2),
        ]
    };
    let rows_of = |n: i64| {
        vec![
            values("K", (0..n).map(Cell::Int).collect()),
            values("S", (0..n).map(|i| text(&format!("s{}", i / 700))).collect()),
            values(
                "A",
                (0..n)
                    .map(|i| {
                        if i % 997 == 0 || (999..=1001).contains(&i) {
                            Cell::Null
                        } else {
                            Cell::Real((i % 13) as f64 / 4.0)
                        }
                    })
                    .collect(),
            ),
        ]
    };
    // Exactly two segments, three with a short last one, and two partitions (1000 + 1501).
    let sizes = [("Exact", 2000i64), ("Short", 2501), ("Parts", 2501)];
    for (k, (name, _)) in sizes.iter().enumerate() {
        let mut t = table(name, 20 + k as u32, columns(200 + 10 * k as u32));
        if *name == "Parts" {
            let mut p2 = t.partitions[0].clone();
            p2.name = "Parts2".into();
            p2.expression = Some("#table({}, {}) // Parts2".into());
            t.partitions.push(p2);
        }
        m.tables.push(t);
    }
    let data = StructuralData {
        replaced_columns: Vec::new(),
        tables: sizes
            .iter()
            .map(|(name, n)| TableValues {
                name: (*name).into(),
                columns: rows_of(*n),
            })
            .collect(),
        columns: vec![],
    };
    let parts = [PartitionRows {
        table: "Parts".into(),
        rows: vec![1000, 1501],
        ..PartitionRows::default()
    }];
    let bytes = editor(&pkg)
        .with_segment_rows(SEGMENT)
        .write_partitioned(&m, &data, &parts, Some(NOW))
        .unwrap();
    let mut p = pkg.clone();
    p.put(DATA_MODEL, bytes, true);
    let back = read_model(&p).unwrap();
    assert!(editor(&p).changes(&back).is_empty());
    let e = editor(&p);
    for (name, n) in sizes {
        assert_eq!(e.row_count(name).unwrap(), Some(n as u64), "{name}");
        for c in rows_of(n) {
            assert_eq!(
                e.column_values(name, &c.name).unwrap(),
                c.values,
                "{name}[{}]",
                c.name
            );
        }
        assert_eq!(
            e.column_values(name, bicraft_metadata::ROW_NUMBER_NAME).unwrap(),
            (0..n).map(Cell::Int).collect::<Vec<_>>(),
            "{name}"
        );
    }
    let maps = segment_maps(&p);
    // One partition: 2 and 3 segments (type 1); the two partitions: 1 + 2 segments.
    for want in [(2000, 2, 1), (2501, 3, 1), (1000, 1, 3), (1501, 2, 1)] {
        assert!(maps.contains(&want), "{want:?} not in {maps:?}");
    }
}

/// How a stored column is written: 1 with a dictionary, 2 as offsets from its smallest value.
fn dictionary_type(pkg: &Package, table: &str, column: &str) -> i64 {
    let (columns, _) = storage(pkg, "Column", "-");
    let (tables, _) = storage(pkg, "Table", "-");
    let (stored, _) = storage(pkg, "ColumnStorage", "-");
    let (dictionaries, _) = storage(pkg, "DictionaryStorage", "-");
    let named = |r: &bicraft_metadata::MetaRow, c: &str, name: &str| matches!(r.get(c), Some(bicraft_metadata::MetaValue::Text(s)) if s == name);
    let id = int_of(tables.iter().find(|t| named(t, "Name", table)).unwrap(), "ID");
    let column = columns
        .iter()
        .find(|c| int_of(c, "TableID") == id && named(c, "ExplicitName", column))
        .unwrap();
    let of = |rows: &[bicraft_metadata::MetaRow], id: i64| {
        rows.iter().find(|r| int_of(r, "ID") == id).unwrap().clone()
    };
    let column = of(&stored, int_of(column, "ColumnStorageID"));
    int_of(&of(&dictionaries, int_of(&column, "DictionaryStorageID")), "Type")
}

/// The model of a dimension and a fact table by `keys` (each three times in the fact, and `more`),
/// and its data.
fn keyed(base: &SemanticModel, keys: &[i64], more: &[Cell]) -> (SemanticModel, StructuralData) {
    let mut m = base.clone();
    m.tables
        .push(table("Dim", 1, vec![col("Key", DataType::Int64, 1)]));
    m.tables.push(table(
        "Fact",
        2,
        vec![col("Key", DataType::Int64, 3), col("Ref", DataType::Int64, 4)],
    ));
    let one: Vec<Cell> = keys.iter().map(|k| Cell::Int(*k)).collect();
    let many: Vec<Cell> = (0..3)
        .flat_map(|_| one.iter().rev().cloned())
        .chain(more.to_vec())
        .collect();
    let data = StructuralData {
        tables: vec![
            TableValues {
                name: "Dim".into(),
                columns: vec![values("Key", one)],
            },
            TableValues {
                name: "Fact".into(),
                columns: vec![values("Key", many.clone()), values("Ref", many)],
            },
        ],
        columns: vec![],
        replaced_columns: vec![],
    };
    (m, data)
}

/// The relationship's index: the row of the dimension, from 1, of each data id of the fact's key.
fn index_of(pkg: &Package) -> Vec<u32> {
    let (_, system) = storage(pkg, "Table", "R$");
    let [(_, _, index)] = system.as_slice() else {
        panic!("{} indexes", system.len());
    };
    index.clone()
}

/// G652: the many side of a relationship gets a dictionary when its whole-number keys lie far apart,
/// so that the index is as long as the keys, not as the largest; keys near one another are stored as
/// before, and so is a column of no relationship. The same whether the relationship comes with the
/// tables or is added to stored ones, whose rows are then written again.
#[test]
fn synthetic_pbix_keys_far_apart_get_a_dictionary() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let base = read_model(&pkg).unwrap();
    let spread = |step: i64, first: i64| (0..60).map(|i| first + i * step).collect::<Vec<i64>>();
    let more = [Cell::Null, Cell::Int(77), Cell::Null];
    for (keys, far) in [
        (spread(1, 40), false),
        (spread(100, -3_000), false),
        (spread(20_011, 1_000), true),
        (spread(17_000_003, 1_000), true),
        (spread(34_000_001, -1_000_000_007), true),
    ] {
        let (mut m, data) = keyed(&base, &keys, &more);
        let alone = write(&pkg, &m, &data);
        m.relationships.push(relationship("Fact", "Dim"));
        let together = write(&pkg, &m, &data);
        // a relationship over stored columns (the unique end needs a dictionary too)
        let mut stored = read_model(&alone).unwrap();
        stored.relationships.push(relationship("Fact", "Dim"));
        let after = write(&alone, &stored, &StructuralData::default());
        assert_eq!(dictionary_type(&alone, "Fact", "Key"), 2);
        for p in [&together, &after] {
            let e = editor(p);
            for (t, c) in [("Dim", 0), ("Fact", 1)].map(|(t, i)| (t, &data.tables[i].columns[0])) {
                assert_eq!(e.column_values(t, "Key").unwrap(), c.values.to_vec(), "{keys:?}");
            }
            assert_eq!(dictionary_type(p, "Dim", "Key"), 1);
            assert_eq!(
                dictionary_type(p, "Fact", "Key"),
                if far { 1 } else { 2 },
                "{keys:?}"
            );
            assert_eq!(
                dictionary_type(p, "Fact", "Ref"),
                2,
                "a column of no relationship"
            );
            let index = index_of(p);
            // every key finds its row, the one that has none does not
            let mut rows: Vec<u32> = index.iter().copied().filter(|r| *r != 0).collect();
            rows.sort_unstable();
            assert_eq!(rows, (1..=60).collect::<Vec<u32>>(), "{keys:?}");
            assert_eq!(relationship_flags(p), 1);
            if far {
                assert!(index.len() < 100, "{} entries for {keys:?}", index.len());
            }
        }
    }
}

/// Tables encoded one by one before the write, their rows let go of, make the part that values given
/// whole make: relationships, a user hierarchy, a column sorted by another, texts of several spellings,
/// a table of two partitions. What the write does not ask for again is not kept, and each encoded column
/// reads back as the rows it was given.
#[test]
fn tables_encoded_before_the_write_make_the_same_part() {
    use bicraft_pbix::structural::PartitionRows;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let mut m = read_model(&pkg).unwrap();
    let mut dim = table(
        "Dim",
        1,
        vec![
            col("Key", DataType::Int64, 1),
            col("Name", DataType::String, 2),
            col("Rank", DataType::Int64, 3),
            col("Group", DataType::String, 4),
        ],
    );
    dim.columns[1].sort_by_column = Some("Rank".into());
    let levels = serde_json::json!({"name": "Groups", "levels": [
        {"name": "Group", "ordinal": 0, "column": "Group"},
        {"name": "Rank", "ordinal": 1, "column": "Rank"}]});
    dim.extra
        .insert("hierarchies".into(), serde_json::json!([levels]));
    let mut fact = table(
        "Fact",
        2,
        vec![
            col("Key", DataType::Int64, 5),
            col("Amount", DataType::Double, 6),
            col("Note", DataType::String, 7),
        ],
    );
    let mut second = fact.partitions[0].clone();
    second.name = "Second".into();
    fact.partitions.push(second);
    m.tables.extend([dim, fact]);
    m.relationships.push(relationship("Fact", "Dim"));
    let (keys, rows) = (5_000i64, 20_000i64);
    let of = |n: i64, f: &dyn Fn(i64) -> Cell| (0..n).map(f).collect::<Vec<Cell>>();
    let tables = vec![
        TableValues {
            name: "Dim".into(),
            columns: vec![
                values("Key", of(keys, &|i| Cell::Int(i * 7 % keys))),
                values("Name", of(keys, &|i| text(&format!("Name {i}")))),
                values("Rank", of(keys, &|i| Cell::Int(keys - i))),
                values("Group", of(keys, &|i| text(["a", "A", "b"][i as usize % 3]))),
            ],
        },
        TableValues {
            name: "Fact".into(),
            columns: vec![
                values("Key", of(rows, &|i| Cell::Int(i * 31 % (keys + 9)))),
                values(
                    "Amount",
                    of(rows, &|i| match i % 11 {
                        0 => Cell::Null,
                        1 => Cell::Real(-0.0),
                        n => Cell::Real((i % 900 + n) as f64 / 4.0),
                    }),
                ),
                values("Note", of(rows, &|i| text(["x ", "x", "Y", "y"][i as usize % 4]))),
            ],
        },
    ];
    let partitions = [PartitionRows {
        table: "Fact".into(),
        rows: vec![12_345, rows as u64 - 12_345],
        ..PartitionRows::default()
    }];
    let data = StructuralData {
        tables: tables.clone(),
        columns: vec![],
        ..StructuralData::default()
    };
    let whole = editor(&pkg)
        .into_refreshed(&m, data, &partitions, &[], Some(NOW))
        .unwrap();

    let ed = editor(&pkg);
    let (mut encoded, mut left) = (Vec::new(), Vec::new());
    for t in tables {
        let counts = match t.name.as_str() {
            "Fact" => partitions[0].rows.as_slice(),
            _ => &[],
        };
        let (e, rest) = ed.encode_table(&m, t.clone(), counts, 0);
        assert_eq!(e.rows(), t.columns[0].values.len());
        for c in &t.columns {
            let back = e.column(&c.name).unwrap().unwrap();
            for (b, v) in back.iter().zip(c.values.iter()) {
                match (b, v) {
                    // (one spelling a value, without the blanks at its end)
                    (Cell::Text(b), Cell::Text(v)) => assert!(b.eq_ignore_ascii_case(v.trim_end())),
                    (b, v) => assert_eq!(b, v),
                }
            }
            assert_eq!(back.len(), c.values.len());
        }
        left.push(rest);
        encoded.push(e);
    }
    let held = |t: &TableValues| t.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    assert_eq!(held(&left[0]), ["Key", "Rank", "Group"]);
    assert!(held(&left[1]).is_empty(), "{:?}", held(&left[1]));
    let data = StructuralData {
        tables: left,
        columns: vec![],
        ..StructuralData::default()
    };
    let early = ed
        .with_encoded(encoded)
        .into_refreshed(&m, data, &partitions, &[], Some(NOW))
        .unwrap();
    assert!(early == whole, "the tables encoded before make another part");
}

/// A relationship over stored columns writes these again, with their dictionaries, and leaves the files
/// of the other columns of their tables as they are.
#[test]
fn a_new_relationship_leaves_the_other_columns_as_stored() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let base = read_model(&pkg).unwrap();
    let keys: Vec<i64> = (0..60).map(|i| 1_000 + i * 17_000_003).collect();
    let (m, data) = keyed(&base, &keys, &[]);
    let alone = write(&pkg, &m, &data);
    let mut related = read_model(&alone).unwrap();
    related.relationships.push(relationship("Fact", "Dim"));
    let after = write(&alone, &related, &StructuralData::default());
    let files = |pkg: &Package, column: &str| -> Vec<(String, Vec<u8>)> {
        let part = &pkg.get(DATA_MODEL).unwrap().data;
        let (_, bytes) = bicraft_pbix::read_data_model_keeping(part, &DataModelLimits::default()).unwrap();
        let bytes = bytes.unwrap();
        let abf = bicraft_abf::Abf::parse(&bytes).unwrap();
        let of = |f: &&bicraft_abf::FileEntry| f.path.contains("Fact") && f.path.contains(column);
        let files = abf.files().iter().filter(of);
        files
            .map(|f| (f.path.clone(), abf.data(f).unwrap().to_vec()))
            .collect()
    };
    assert!(!files(&alone, "Ref").is_empty());
    assert_eq!(files(&alone, "Ref"), files(&after, "Ref"));
    assert_ne!(files(&alone, "Key"), files(&after, "Key"));
}

/// Keys of each spread (G652) under a relationship drawn in the save that also renames the fact and its
/// key, adds a column and gives another new values, the fact in two partitions: every column reads back,
/// and only those the writer reads again by itself are counted, by the names they have now.
#[test]
fn keys_written_again_beside_other_edits_are_counted_and_read_back() {
    use bicraft_pbix::structural::{NewColumnValues, PartitionRows};
    use std::sync::Mutex;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let base = read_model(&pkg).unwrap();
    for (step, first, far) in [
        (1, 40, false),
        (100, -3_000, false),
        (20_011, 1_000, true),
        (17_000_003, 1_000, true),
        (34_000_001, -1_000_000_007, true),
    ] {
        let keys: Vec<i64> = (0..60).map(|i| first + i * step).collect();
        let (mut m, data) = keyed(&base, &keys, &[Cell::Null, Cell::Int(77)]);
        let fact = &mut m.tables[1];
        let mut second = fact.partitions[0].clone();
        second.name = "Second".into();
        fact.partitions.push(second);
        let counts = [PartitionRows {
            table: "Fact".into(),
            rows: vec![70, 112],
            ..PartitionRows::default()
        }];
        let bytes = editor(&pkg)
            .write_partitioned(&m, &data, &counts, Some(NOW))
            .unwrap();
        let mut stored = pkg.clone();
        stored.put(DATA_MODEL, bytes, true);

        let mut m = read_model(&stored).unwrap();
        let fact = m.tables.iter_mut().find(|t| t.name == "Fact").unwrap();
        fact.name = "Orders".into();
        let named = |t: &Table, name: &str| t.columns.iter().position(|c| c.name == name).unwrap();
        let (key, other) = (named(fact, "Key"), named(fact, "Ref"));
        fact.columns[key].name = "Customer".into();
        fact.columns[other].data_type = DataType::String;
        fact.columns.push(col("Row", DataType::Int64, 5));
        m.relationships.push(Relationship {
            from_column: "Customer".into(),
            ..relationship("Orders", "Dim")
        });
        let new = |column: &str, cell: fn(i64) -> Cell| NewColumnValues {
            table: "Orders".into(),
            column: column.into(),
            values: values(column, (0..182).map(cell).collect()).values,
        };
        let edit = StructuralData {
            columns: vec![new("Row", |i| Cell::Int(i * 7))],
            replaced_columns: vec![new("Ref", |i| Cell::Text(format!("r{}", i % 11)))],
            ..StructuralData::default()
        };
        let told = Mutex::new(Vec::new());
        let count = |t: &str, c: &str, again: Again<'_>| {
            let mut told = told.lock().unwrap();
            match again {
                // (told before it is read, then as it is)
                Again::Rows(n) => told.push((format!("{t}[{c}]"), n as usize)),
                Again::Read(values) => {
                    assert_eq!(told.last().unwrap(), &(format!("{t}[{c}]"), values.len()));
                }
            }
            Ok(())
        };
        let bytes = editor(&stored)
            .with_count(&count)
            .write_at(&m, &edit, Some(NOW + 10))
            .unwrap();
        let mut told = told.into_inner().unwrap();
        told.sort();
        let mut again = vec![("Dim[Key]".to_string(), 60)];
        if far {
            again.push(("Orders[Customer]".to_string(), 182));
        }
        assert_eq!(told, again, "{step}");
        let refused = |_: &str, _: &str, again: Again<'_>| {
            assert!(matches!(again, Again::Rows(_)), "read without room");
            Err("no room".to_string())
        };
        let e = editor(&stored).with_count(&refused).write_at(&m, &edit, None);
        assert_eq!(e.unwrap_err().to_string(), "no room");

        let mut p = stored.clone();
        p.put(DATA_MODEL, bytes, true);
        let e = editor(&p);
        assert!(e.changes(&m).is_empty(), "{:?}", e.changes(&m));
        assert_eq!(e.partition_rows("Orders").unwrap(), Some(vec![70, 112]));
        let read = |t: &str, c: &str| e.column_values(t, c).unwrap();
        assert_eq!(read("Dim", "Key"), data.tables[0].columns[0].values.to_vec());
        assert_eq!(
            read("Orders", "Customer"),
            data.tables[1].columns[0].values.to_vec()
        );
        assert_eq!(read("Orders", "Row"), edit.columns[0].values.to_vec());
        assert_eq!(read("Orders", "Ref"), edit.replaced_columns[0].values.to_vec());
        let mut rows: Vec<u32> = index_of(&p).into_iter().filter(|r| *r != 0).collect();
        rows.sort_unstable();
        assert_eq!(rows, (1..=60).collect::<Vec<u32>>(), "{step}");
    }
}

use bicraft_data::csv::read_csv;

use super::*;
use crate::tempdir::TempDir;
use serde_json::{Value, json};

fn session_with_model() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "M"})).unwrap();
    s
}

#[test]
fn m_literal_round_trips() {
    let csv =
        "Id,Name,Price,When,Ok\n1,\"a \"\"b\"\"\",1.5,2026-01-02,true\n2,#(x),,2026-01-03T10:30:00,false\n";
    let data = read_csv(csv.as_bytes(), &CsvOptions::new()).unwrap();
    let m = m_literal(&data).unwrap();
    let back = bicraft_data::m::load_m(&m, &bicraft_data::Limits::default()).unwrap();
    assert_eq!(back, data);
    assert!(m.contains("#\"Id\" = Int64.Type"));
}

#[test]
fn import_csv_text_adds_a_literal_import_table() {
    let mut s = session_with_model();
    let out = s
        .execute(
            "table.import",
            &json!({"name": "Region", "csv": "Code;Label\n1;North\n2;South\n"}),
        )
        .unwrap();
    assert_eq!(out["rows"], 2);
    assert_eq!(out["replaced"], false);
    let t = s.model.as_ref().unwrap().table("Region").unwrap();
    assert_eq!(t.columns.len(), 2);
    assert_eq!(t.columns[0].data_type, DataType::Int64);
    assert_eq!(t.partitions[0].source_type, "m");
    let loaded = bicraft_data::load_partition(&t.partitions[0], &t.columns).unwrap();
    assert_eq!(loaded.row_count(), 2);
    // A second import of the same name needs replace.
    assert!(
        s.execute("table.import", &json!({"name": "Region", "csv": "Code\n1\n"}))
            .is_err()
    );
    let out = s
        .execute(
            "table.set_data",
            &json!({"name": "region", "csv": "Code,Label,Extra\n3,East,x\n"}),
        )
        .unwrap();
    assert_eq!(out["replaced"], true);
    let t = s.model.as_ref().unwrap().table("Region").unwrap();
    assert_eq!(t.columns.len(), 3);
}

#[test]
fn import_dax_makes_a_calculated_table() {
    let mut s = session_with_model();
    s.execute(
        "table.import",
        &json!({"name": "T", "dax": "DATATABLE(\"K\", INTEGER, \"V\", STRING, {{1, \"x\"}, {2, \"y\"}})"}),
    )
    .unwrap();
    let t = s.model.as_ref().unwrap().table("T").unwrap();
    assert_eq!(t.partitions[0].source_type, "calculated");
    assert_eq!(t.columns[0].source_column.as_deref(), Some("[K]"));
}

#[test]
fn import_rejects_bad_parameters() {
    let mut s = session_with_model();
    assert!(s.execute("table.import", &json!({"name": "T"})).is_err());
    assert!(
        s.execute("table.import", &json!({"name": "T", "csv": "a\n1\n", "m": "x"}))
            .is_err()
    );
    assert!(
        s.execute("table.set_data", &json!({"name": "Nope", "csv": "a\n1\n"}))
            .is_err()
    );
    assert!(
        s.execute(
            "table.import",
            &json!({"name": "T", "csv": "a\n1\n", "types": {"a": "blob"}})
        )
        .is_err()
    );
}

/// Evaluated values converted to the column type one by one (`Unknown`: inferred from them all), as the columns computed
/// are by their different values: what these are compared with.
fn coerce(values: Vec<CellValue>, t: DataType) -> Result<(Vec<CellValue>, DataType), String> {
    let whole = |x: f64| x.fract() == 0.0 && x.abs() < 9.0e15;
    let types: std::collections::BTreeSet<&str> = values
        .iter()
        .filter_map(|v| match v {
            CellValue::Null => None,
            CellValue::Int(_) => Some("int64"),
            CellValue::Real(x) => Some(if whole(*x) { "int64" } else { "double" }),
            CellValue::Decimal(_) => Some("decimal"),
            CellValue::DateTime(_) => Some("dateTime"),
            CellValue::Bool(_) => Some("boolean"),
            CellValue::Text(_) => Some("string"),
        })
        .collect();
    let types: Vec<&str> = types.into_iter().collect();
    let t = match (t, types.as_slice()) {
        (DataType::Unknown, []) => DataType::Int64,
        (DataType::Unknown, [one]) => DataType::from_tmsl(one),
        (DataType::Unknown, ["double", "int64"]) => DataType::Double,
        (DataType::Unknown, _) => return Err("values of mixed types".into()),
        (t, _) => t,
    };
    let mut out = Vec::new();
    for (i, v) in values.into_iter().enumerate() {
        let v = match (t, v) {
            (DataType::Int64, CellValue::Real(x)) if whole(x) => CellValue::Int(x as i64),
            (DataType::Double, CellValue::Int(n)) => CellValue::Real(n as f64),
            (DataType::Double, CellValue::Decimal(n)) => CellValue::Real(n as f64 / 10_000.0),
            (DataType::Decimal, CellValue::Int(n)) => CellValue::Decimal(n * 10_000),
            (DataType::Decimal, CellValue::Real(x)) => CellValue::Decimal((x * 10_000.0).round() as i64),
            (DataType::DateTime, CellValue::Real(x)) => CellValue::DateTime(x),
            (DataType::Boolean, CellValue::Int(n @ (0 | 1))) => CellValue::Bool(n == 1),
            (_, v) => v,
        };
        let fits = match (&v, t) {
            (CellValue::Null, _) => true,
            (CellValue::Int(_), t) => t == DataType::Int64,
            (CellValue::Real(_), t) => t == DataType::Double,
            (CellValue::Decimal(_), t) => t == DataType::Decimal,
            (CellValue::DateTime(_), t) => t == DataType::DateTime,
            (CellValue::Bool(_), t) => t == DataType::Boolean,
            (CellValue::Text(_), t) => t == DataType::String,
        };
        if !fits {
            return Err(format!("row {}: {}", i + 1, bicraft_data::misfit(&v, t)));
        }
        out.push(v);
    }
    Ok((out, t))
}

#[test]
fn coerce_and_infer() {
    let coerce = |values: Vec<CellValue>, t| {
        coerce_typed(CodedColumn::from_values(values).unwrap(), t).map(|(v, t)| (v.to_vec(), t))
    };
    let (v, t) = coerce(vec![CellValue::Real(1.0), CellValue::Null], DataType::Unknown).unwrap();
    assert_eq!(t, DataType::Int64);
    assert_eq!(v, vec![CellValue::Int(1), CellValue::Null]);
    assert!(coerce(vec![CellValue::Real(1.5)], DataType::Int64).is_err());
    assert!(
        coerce(
            vec![CellValue::Int(1), CellValue::Text("a".into())],
            DataType::Unknown
        )
        .is_err()
    );
    let (v, _) = coerce(vec![CellValue::Real(2.5)], DataType::Decimal).unwrap();
    assert_eq!(v, vec![CellValue::Decimal(25_000)]);
}

/// A column of many numbers or texts is converted without a cell being made for each of them, into the values that
/// its rows one by one are; the first row that does not fit is named.
#[test]
fn a_column_of_many_values_is_converted_without_listing_them() {
    use DataType::{Boolean, DateTime, Decimal, Double, Int64, String, Unknown};
    const N: i64 = 70_000;
    let many = |of: &dyn Fn(i64) -> CellValue, last: &[CellValue]| {
        let rows = (0..N)
            .map(of)
            .chain([CellValue::Null])
            .chain(last.iter().cloned());
        rows.chain((0..9).map(of)).collect::<Vec<_>>()
    };
    let (real, text) = (CellValue::Real, |t: &str| CellValue::Text(t.into()));
    let eighth = many(&|i| real(i as f64 / 8.0), &[]);
    let whole = many(&|i| real(i as f64 - 9.5e4), &[]);
    let zeros = many(&|i| real(i as f64), &[real(-0.0)]);
    let broken = many(&|i| real(i as f64), &[real(0.5), real(0.25)]);
    let fine = many(&|i| real(i as f64 / 80_000.0), &[]);
    let int = many(&|i| CellValue::Int(i * 3 - 7), &[]);
    let units = many(&|i| CellValue::Decimal(i * 7), &[]);
    let days = many(&|i| CellValue::DateTime(i as f64 / 2.0), &[]);
    let texts = many(&|i| text(&format!("t{i}")), &[]);
    for rows in [
        &eighth, &whole, &zeros, &broken, &fine, &int, &units, &days, &texts,
    ] {
        let column = CodedColumn::from_slice(rows).unwrap();
        for t in [Unknown, Int64, Double, Decimal, DateTime, Boolean, String] {
            let want = coerce(rows.clone(), t);
            match (coerce_typed(column.clone(), t), want) {
                (Ok((got, a)), Ok((want, b))) => {
                    assert_eq!(a, b);
                    // (of a few units the pool is made cells when it is small)
                    assert!(
                        got.numbers().is_some()
                            || got.pool().is_some()
                            || a == String
                            || got.distinct_len() < 1 << 16
                    );
                    assert_eq!(got, CodedColumn::from_slice(&want).unwrap(), "{t:?}");
                }
                (got, want) => assert_eq!(got.map(|_| ()), want.map(|_| ()), "{t:?}"),
            }
        }
    }
    let few = |v: &[CellValue]| CodedColumn::from_slice(v).unwrap();
    for (values, t) in [
        (few(&[real(0.5), CellValue::Null]), DateTime),
        (few(&[real(2.0)]), Unknown),
        (few(&[CellValue::Null, CellValue::Int(2)]), Boolean),
    ] {
        let rows = coerce(values.to_vec(), t).map(|r| r.0);
        assert_eq!(coerce_coded(values, t).map(|c| c.to_vec()), rows, "{t:?}");
    }
}

/// A computed column's distinct values are converted as its rows are, the first row that does not fit
/// named.
#[test]
fn coded_values_are_coerced_as_their_rows() {
    let rows = vec![
        CellValue::Null,
        CellValue::Int(2),
        CellValue::Real(1.0),
        CellValue::Int(2),
        CellValue::Real(2.0),
        CellValue::Real(0.5),
    ];
    let coded = CodedColumn::from_slice(&rows).unwrap();
    for t in [DataType::Double, DataType::Decimal, DataType::Unknown] {
        let want = coerce(rows.clone(), t).unwrap().0;
        assert_eq!(coerce_coded(coded.clone(), t).unwrap().to_vec(), want, "{t:?}");
    }
    for t in [DataType::Int64, DataType::String] {
        let want = coerce(rows.clone(), t).unwrap_err();
        assert_eq!(coerce_coded(coded.clone(), t).unwrap_err(), want, "{t:?}");
    }
}

/// A save holds the new part and what it reads of the stored one, never the stored backup: over the
/// memory limit it is refused, and with room it writes what it writes without a limit, rows changed or
/// not.
#[test]
fn a_save_over_the_memory_limit_is_refused() {
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let size = part.data.len();
    let backup = bicraft_pbix::structural::backup_size(&part.data).unwrap() as usize;
    let mut model = bicraft_pbix::read_model(&pkg).unwrap();
    model.description = Some("edited".into());
    let write = |model: &SemanticModel, limit: Option<usize>| {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(limit);
        let ld = Load {
            pool: Some(pool),
            ..Load::default()
        };
        let out = written_part(part, model, &ld);
        assert_eq!(pool.stats().used, 0, "every reservation is given back");
        out.map(|bytes| (bytes.into_vec().unwrap(), pool.stats().peak))
    };
    let read = |b: &[u8]| bicraft_pbix::read_data_model(b).unwrap();
    let edited = model.clone();
    // a table with rows of its own
    let mut added = Table {
        name: "Added".into(),
        lineage_tag: Some("0b8f3a3e-1111-4222-8333-444455556666".into()),
        columns: vec![Column {
            name: "a".into(),
            lineage_tag: Some("0b8f3a3e-1111-4222-8333-444455556667".into()),
            data_type: DataType::Int64,
            source_column: Some("a".into()),
            ..Column::default()
        }],
        ..Table::default()
    };
    added.partitions.push(bicraft_model::Partition {
        name: "Added".into(),
        mode: Some("import".into()),
        source_type: "m".into(),
        expression: Some("#table(type table [a = Int64.Type], {{1}, {2}})".into()),
        ..bicraft_model::Partition::default()
    });
    model.tables.push(added);
    for model in [&edited, &model] {
        // without room for reading, then for the new part
        for limit in [size + 1, size * 3] {
            let e = write(model, Some(limit)).unwrap_err();
            assert!(
                e.contains("nothing was written") && e.contains("over the memory limit"),
                "{limit}: {e}"
            );
        }
        let (bytes, peak) = write(model, Some(size * 4)).unwrap();
        assert!(
            peak > size * 2 && peak < size + backup,
            "{peak}: the backup is not held"
        );
        assert_eq!(read(&bytes), read(&write(model, None).unwrap().0));
        assert_eq!(read(&bytes).description.as_deref(), Some("edited"));
        assert_eq!(read(&bytes).tables.len(), model.tables.len());
    }
}

/// A relationship added to stored tables has the column whose keys lie far apart written again, for its
/// dictionary (G652): its rows are held then, and count.
#[test]
fn rows_written_again_for_a_relationship_are_counted() {
    let rows = 200_000usize;
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let mut model = bicraft_pbix::read_model(&pkg).unwrap();
    let table = |name: &str, columns: &[&str], m: String| Table {
        name: name.into(),
        columns: columns
            .iter()
            .map(|c| Column {
                name: (*c).into(),
                data_type: DataType::Int64,
                source_column: Some((*c).into()),
                ..Column::default()
            })
            .collect(),
        partitions: vec![bicraft_model::Partition {
            name: name.into(),
            mode: Some("import".into()),
            source_type: "m".into(),
            expression: Some(m),
            ..bicraft_model::Partition::default()
        }],
        ..Table::default()
    };
    let key = "each Number.Mod(_, 50000) * 2003";
    model.tables.push(table(
        "Far",
        &["Key", "Other"],
        format!(
            "let n = List.Numbers(0, {rows}) in Table.FromColumns({{List.Transform(n, {key}), \
             List.Transform(n, each Number.Mod(_ * 7919, 50000))}}, type table [Key = Int64.Type, Other = Int64.Type])"
        ),
    ));
    model.tables.push(table(
        "Near",
        &["Key"],
        format!(
            "let n = List.Numbers(0, 50000) in Table.FromColumns({{List.Transform(n, {key})}}, \
             type table [Key = Int64.Type])"
        ),
    ));
    let write = |part: &bicraft_opc::Part, model: &SemanticModel, limit: Option<usize>| {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(limit);
        let ld = Load {
            pool: Some(pool),
            ..Load::default()
        };
        let out = written_part(part, model, &ld);
        assert_eq!(pool.stats().used, 0, "every reservation is given back");
        out.map(|bytes| (bytes.into_vec().unwrap(), pool.stats().peak))
    };
    let mut stored = part.clone();
    stored.data = write(part, &model, None).unwrap().0;
    let mut model = bicraft_pbix::read_data_model(&stored.data).unwrap();
    model.description = Some("edited".into());
    let room = Some(1 << 30);
    let (_, edited) = write(&stored, &model, room).unwrap();
    model.relationships.push(bicraft_model::Relationship {
        name: "0b8f3a3e-1111-4222-8333-444455556668".into(),
        from_table: "Far".into(),
        from_column: "Key".into(),
        to_table: "Near".into(),
        to_column: "Key".into(),
        is_active: true,
        ..bicraft_model::Relationship::default()
    });
    let (bytes, related) = write(&stored, &model, room).unwrap();
    assert_eq!(
        bicraft_pbix::read_data_model(&bytes).unwrap().relationships.len(),
        model.relationships.len()
    );
    // (more than the codes of both columns would take: the files, and the work of encoding them)
    assert!(related > edited + rows * 8, "{related} beside {edited}");
    let e = write(&stored, &model, Some(edited + rows * 4)).unwrap_err();
    assert!(
        e.contains("over the memory limit") && e.contains("nothing was written"),
        "{e}"
    );
}

/// G438: a new measure over a large file is saved without its backup: under a limit that does not hold
/// it, and the file reads back with its rows. So is a calculated column.
#[test]
fn a_measure_is_saved_without_holding_the_backup() {
    let mut s = session_with_model();
    let m = "let N = List.Random(150000, 7) in Table.FromColumns({N}, type table [A = number])";
    s.execute("table.import", &json!({"name": "T", "m": m})).unwrap();
    // long texts that compress well: most of the backup, little of the part
    let texts = "let N = List.Numbers(1, 120000), T = List.Transform(N, each Text.Repeat(\"BIcraft \", 60) & Text.From(_)) in Table.FromColumns({T}, type table [B = text])";
    s.execute("table.import", &json!({"name": "U", "m": texts}))
        .unwrap();
    let dir = temp("metadata-alone");
    let path = dir.join("Large.pbix");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let mut s = open(&path);
    let sum = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(T), \"a\", SUM(T[A]), \"b\", MAX(U[B]))"});
    let rows = run(&mut s, "dax.evaluate", sum.clone())["results"][0]["rows"].clone();
    let pkg = Package::open(&path).unwrap();
    let part = pkg.get(bicraft_pbix::DATA_MODEL).unwrap();
    let bytes = part.bytes().unwrap();
    let backup = bicraft_pbix::structural::backup_size(&bytes).unwrap() as usize;
    assert!(part.len() >= crate::preview::ranged_from() as u64);
    assert!(bytes.len() * 4 < backup, "{} of {backup}", bytes.len());
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(backup));
    s.preview.set_memory_pool(pool);
    let edits = [
        (
            "measure.add",
            json!({"table": "T", "name": "Total", "expression": "SUM(T[A])"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "C", "data_type": "int64", "expression": "1"}),
        ),
    ];
    for (id, edit) in edits {
        run(&mut s, id, edit);
        run(&mut s, "file.save", json!({"backup": false}));
        let mut back = open(&path);
        assert_eq!(back.model, s.model, "{id}");
        assert!(back.model.as_ref().unwrap().measure("Total").is_some());
        assert_eq!(
            run(&mut back, "dax.evaluate", sum.clone())["results"][0]["rows"],
            rows
        );
    }
}

#[test]
fn civil_dates() {
    assert_eq!(civil(45_658), (2025, 1, 1));
    assert_eq!(civil(2), (1900, 1, 1));
    let mut m = String::new();
    push_m_value(&mut m, &CellValue::DateTime(45_658.5), false).unwrap();
    assert_eq!(m, "#datetime(2025, 1, 1, 12, 0, 0)");
}

// --- saves into a PBIX ----------------------------------------------------------------------

const SYNTHETIC_METADATA: &[u8] = include_bytes!("../../metadata/tests/fixtures/synthetic_metadata.sqlitedb");

/// A fresh folder per call, removed when the guard drops (see `testsupport/tempdir.rs`).
fn temp(name: &str) -> TempDir {
    TempDir::new(&format!("engine-struct-{name}"))
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    assert_eq!(s.model_error, None);
    s
}

fn stored(path: &Path, table: &str, column: &str) -> Vec<CellValue> {
    let pkg = Package::open(path).unwrap();
    let part = &pkg.get(bicraft_pbix::DATA_MODEL).unwrap().data;
    DataModelEditor::open(part, &Default::default())
        .unwrap()
        .column_values(table, column)
        .unwrap()
}

#[test]
fn imported_table_is_saved_into_a_pbix_with_its_data() {
    let dir = temp("import");
    let path = dir.join("Shop.pbix");
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = open(&path);
    run(
        &mut s,
        "table.import",
        json!({"name": "Targets", "csv": "Code,Label,Goal\n1,North,10.5\n2,South,20\n1,North,1\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Targets", "name": "Total goal", "expression": "SUM(Targets[Goal])"}),
    );
    let out = run(&mut s, "file.save", json!({"backup": false}));
    assert_eq!(out["model_saved"], true);
    assert!(!s.dirty);
    let s2 = open(&path);
    let m = s2.model.as_ref().unwrap();
    assert!(m.table("Targets").is_some());
    assert!(m.measure("Total goal").is_some());
    assert_eq!(
        stored(&path, "Targets", "Label"),
        vec![
            CellValue::Text("North".into()),
            CellValue::Text("South".into()),
            CellValue::Text("North".into())
        ]
    );
    assert_eq!(
        stored(&path, "Targets", "Goal"),
        vec![CellValue::Real(10.5), CellValue::Real(20.0), CellValue::Real(1.0)]
    );

    // New data for the table: replaced in place.
    let mut s3 = open(&path);
    run(
        &mut s3,
        "table.set_data",
        json!({"name": "Targets", "csv": "Code,Label,Goal\n7,East,3\n"}),
    );
    run(&mut s3, "file.save", json!({"backup": false}));
    assert_eq!(stored(&path, "Targets", "Code"), vec![CellValue::Int(7)]);
    assert!(
        open(&path)
            .model
            .as_ref()
            .unwrap()
            .measure("Total goal")
            .is_some()
    );

    // Removing the table writes a model without it.
    let mut s4 = open(&path);
    run(&mut s4, "table.remove", json!({"name": "Targets"}));
    run(&mut s4, "file.save", json!({"backup": false}));
    assert!(open(&path).model.as_ref().unwrap().table("Targets").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Calculated tables and columns evaluated by bicraft's DAX evaluator, saved with their values.
#[test]
fn calculated_objects_are_evaluated_and_saved() {
    let dir = temp("calc");
    let path = dir.join("Calc.pbix");
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = open(&path);
    run(
        &mut s,
        "table.import",
        json!({"name": "Dim", "csv": "K,Name\n1,a\n2,b\n3,c\n"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Dim", "name": "K2", "data_type": "int64", "expression": "Dim[K] * 2"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Big", "partition": {"source_type": "calculated",
               "expression": "FILTER(Dim, Dim[K2] >= 4)"}}),
    );
    // A calculated column of the calculated table, reading a measure through context transition.
    run(
        &mut s,
        "measure.add",
        json!({"table": "Dim", "name": "Total K", "expression": "SUM(Dim[K])"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let mut s2 = open(&path);
    let big = s2.model.as_ref().unwrap().table("Big").unwrap().clone();
    let names: Vec<&str> = big
        .columns
        .iter()
        .filter(|c| !c.is_row_number())
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(names, ["K", "Name", "K2"]);
    assert_eq!(
        stored(&path, "Dim", "K2"),
        vec![CellValue::Int(2), CellValue::Int(4), CellValue::Int(6)]
    );
    assert_eq!(
        stored(&path, "Big", "K"),
        vec![CellValue::Int(2), CellValue::Int(3)]
    );
    // Now a calculated column on the stored calculated table.
    run(
        &mut s2,
        "column.add",
        json!({"table": "Big", "name": "Share", "data_type": "int64",
               "expression": "Big[K] + [Total K]"}),
    );
    run(&mut s2, "file.save", json!({"backup": false}));
    // [Total K] in the row context of Big: context transition filters Dim? No relationship, so
    // the measure sees every Dim row: 1 + 2 + 3.
    assert_eq!(
        stored(&path, "Big", "Share"),
        vec![CellValue::Int(8), CellValue::Int(9)]
    );
    // Table functions: a series, columns added to the rows of a model table.
    let mut s3 = open(&path);
    run(
        &mut s3,
        "table.add",
        json!({"name": "Series", "partition": {"source_type": "calculated",
               "expression": "GENERATESERIES(1, 3)"}}),
    );
    run(
        &mut s3,
        "table.add",
        json!({"name": "Dim Plus", "partition": {"source_type": "calculated",
               "expression": "ADDCOLUMNS(Dim, \"Total\", [Total K], \"Twice\", Dim[K] * 2)"}}),
    );
    run(&mut s3, "file.save", json!({"backup": false}));
    assert_eq!(
        stored(&path, "Series", "Value"),
        vec![CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    // [Total K] with context transition: the row's own K.
    assert_eq!(
        stored(&path, "Dim Plus", "Total"),
        vec![CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    assert_eq!(
        stored(&path, "Dim Plus", "Twice"),
        vec![CellValue::Int(2), CellValue::Int(4), CellValue::Int(6)]
    );
    // Unsupported expressions are refused with the evaluator's reason.
    let mut s3 = open(&path);
    run(
        &mut s3,
        "table.add",
        json!({"name": "Odd", "partition": {"source_type": "calculated",
               "expression": "ADDCOLUMNS(Dim, \"R\", USERCULTURE())"}}),
    );
    let err = s3.execute("file.save", &json!({})).unwrap_err();
    assert!(err.contains("Odd"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn data_column_added_to_an_existing_table_is_refused_with_the_reason() {
    let dir = temp("refuse");
    let path = dir.join("Shop.pbix");
    let bytes = bicraft_pbix::synthetic::pbix(SYNTHETIC_METADATA)
        .unwrap()
        .to_bytes()
        .unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let mut s = open(&path);
    let table = s.model.as_ref().unwrap().tables[0].name.clone();
    run(
        &mut s,
        "column.add",
        json!({"table": table, "name": "Extra", "data_type": "string"}),
    );
    let err = s.execute("file.save", &json!({})).unwrap_err();
    assert!(err.contains("table.set_data"), "{err}");
    assert!(err.contains("nothing was written"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A field parameter as Desktop builds it (a calculated table of `NAMEOF` references, the
/// display column grouped by the fields column, `ParameterMetadata`) is re-evaluated when a
/// measure and a column it names are renamed: the save succeeds, stores the new names spelled
/// as the engine spells them, and keeps the parameter's metadata.
#[test]
fn field_parameter_follows_renames_into_a_pbix() {
    let dir = temp("field-param");
    let path = dir.join("Fields.pbix");
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = open(&path);
    run(
        &mut s,
        "table.import",
        json!({"name": "Dim", "csv": "K,Name
1,a
2,b
"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Dim", "name": "Total", "expression": "SUM(Dim[K])"}),
    );
    let column = |name: &str, source: &str, data_type: &str, extra: Value| {
        let mut c = json!({"type": "calculatedTableColumn", "name": name, "dataType": data_type,
            "isNameInferred": false, "isDataTypeInferred": true, "sourceColumn": source});
        if let (Some(c), Some(extra)) = (c.as_object_mut(), extra.as_object()) {
            c.extend(extra.clone());
        }
        c
    };
    let tmsl = json!({"name": "X", "compatibilityLevel": 1567, "model": {"tables": [{
        "name": "Fields",
        "columns": [
            column("Fields", "[Value1]", "string",
                json!({"relatedColumnDetails": {"groupByColumns": [{"groupingColumn": "Fields Fields"}]}})),
            column("Fields Fields", "[Value2]", "string", json!({"isHidden": true,
                "sortByColumn": "Fields Order", "extendedProperties": [{"type": "json",
                "name": "ParameterMetadata", "value": {"version": 3, "kind": 2}}]})),
            column("Fields Order", "[Value3]", "int64", json!({"isHidden": true})),
        ],
        "partitions": [{"name": "Fields", "source": {"type": "calculated",
            "expression": "{(\"Total\", NAMEOF('Dim'[Total]), 0), (\"Key\", NAMEOF('Dim'[K]), 1)}"}}]
    }]}});
    let fields = bicraft_tmsl::read(&tmsl.to_string()).unwrap().tables.remove(0);
    s.model.as_mut().unwrap().tables.push(fields);
    s.dirty = true;
    // a column that gives a name follows it as well
    run(
        &mut s,
        "column.add",
        json!({"table": "Dim", "name": "Said", "data_type": "string", "expression": "NAMEOF('Dim'[K])"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let text = |v: &[&str]| -> Vec<CellValue> { v.iter().map(|x| CellValue::Text((*x).into())).collect() };
    assert_eq!(
        stored(&path, "Fields", "Fields Fields"),
        text(&["'Dim'[Total]", "'Dim'[K]"])
    );
    let mut s2 = open(&path);
    run(
        &mut s2,
        "measure.rename",
        json!({"name": "Total", "new_name": "Rev]enue"}),
    );
    run(
        &mut s2,
        "column.rename",
        json!({"table": "Dim", "name": "K", "new_name": "Key"}),
    );
    run(&mut s2, "file.save", json!({"backup": false}));
    assert_eq!(
        stored(&path, "Fields", "Fields Fields"),
        text(&["'Dim'[Rev]]enue]", "'Dim'[Key]"])
    );
    assert_eq!(stored(&path, "Fields", "Fields"), text(&["Total", "Key"]));
    let said = stored(&path, "Dim", "Said");
    assert!(
        !said.is_empty() && said.iter().all(|v| *v == text(&["'Dim'[Key]"])[0]),
        "{said:?}"
    );
    let back = open(&path);
    let fields = back.model.as_ref().unwrap().table("Fields").unwrap();
    assert_eq!(
        fields.partitions[0].expression.as_deref(),
        Some("{(\"Total\", NAMEOF('Dim'[Rev]]enue]), 0), (\"Key\", NAMEOF('Dim'[Key]), 1)}")
    );
    let display = fields.columns.iter().find(|c| c.name == "Fields").unwrap();
    assert_eq!(
        display.extra["relatedColumnDetails"]["groupByColumns"][0]["groupingColumn"],
        "Fields Fields"
    );
    let field_col = fields.columns.iter().find(|c| c.name == "Fields Fields").unwrap();
    assert_eq!(field_col.sort_by_column.as_deref(), Some("Fields Order"));
    assert_eq!(
        field_col.extra["extendedProperties"][0]["name"],
        "ParameterMetadata"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Calculated-table columns named after their source column follow its rename into a PBIX, as
/// the engine does (`crate::rename_inferred`); an unnamed `SELECTCOLUMNS` column is `Table_Column`.
#[test]
fn inferred_columns_follow_a_rename_into_a_pbix() {
    let dir = temp("inferred");
    let path = dir.join("Inferred.pbix");
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = open(&path);
    run(
        &mut s,
        "table.import",
        json!({"name": "Dim", "csv": "K,Name
1,a
2,b
"}),
    );
    for (name, expression) in [("C", "Dim"), ("S", "SELECTCOLUMNS(Dim, Dim[K])")] {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "calculated", "expression": expression}}),
        );
    }
    run(&mut s, "file.save", json!({"backup": false}));
    let names = |s: &Session, t: &str| -> Vec<String> {
        s.model
            .as_ref()
            .unwrap()
            .table(t)
            .unwrap()
            .columns
            .iter()
            .filter(|c| !c.is_row_number())
            .map(|c| c.name.clone())
            .collect()
    };
    let mut s2 = open(&path);
    assert_eq!(names(&s2, "S"), ["Dim_K"]);
    run(
        &mut s2,
        "table.add",
        json!({"name": "F", "partition": {"source_type": "calculated", "expression": "FILTER(C, C[K] > 1)"}}),
    );
    run(
        &mut s2,
        "measure.add",
        json!({"table": "C", "name": "Total", "expression": "SUM(C[K])"}),
    );
    run(&mut s2, "file.save", json!({"backup": false}));
    assert_eq!(names(&open(&path), "F"), ["K", "Name"]);
    let mut s3 = open(&path);
    let v = run(
        &mut s3,
        "column.rename",
        json!({"table": "Dim", "name": "K", "new_name": "Key"}),
    );
    assert_eq!(v["inferred_renamed"].as_array().map(Vec::len), Some(3), "{v}");
    run(&mut s3, "file.save", json!({"backup": false}));
    let back = open(&path);
    assert_eq!(names(&back, "C"), ["Key", "Name"]);
    assert_eq!(names(&back, "S"), ["Dim_Key"]);
    assert_eq!(names(&back, "F"), ["Key", "Name"]);
    let m = back.model.as_ref().unwrap();
    assert_eq!(m.measure("Total").unwrap().1.expression, "SUM(C[Key])");
    assert_eq!(
        m.table("C").unwrap().column("Key").unwrap().extra["isNameInferred"],
        true
    );
    assert_eq!(stored(&path, "F", "Key"), vec![CellValue::Int(2)]);
    // Renamed by hand: the name becomes explicit, and the column inferred from it follows.
    let mut s4 = open(&path);
    run(
        &mut s4,
        "column.rename",
        json!({"table": "C", "name": "Name", "new_name": "Label"}),
    );
    run(&mut s4, "file.save", json!({"backup": false}));
    let back = open(&path);
    let m = back.model.as_ref().unwrap();
    assert!(
        m.table("C")
            .unwrap()
            .column("Label")
            .unwrap()
            .extra
            .get("isNameInferred")
            .is_none()
    );
    let f = m.table("F").unwrap().column("Label").unwrap();
    assert_eq!(f.extra["isNameInferred"], true);
    assert_eq!(f.source_column.as_deref(), Some("C[Label]"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The full flow on the local Desktop sample (skipped without `BICRAFT_TESTDATA`): an imported
/// table related to an existing one, a calculated table and a calculated column evaluated by
/// bicraft, a rename; everything reads back with the expected values.
#[test]
fn real_pbix_structural_edits_through_commands() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_TESTDATA").map(std::path::PathBuf::from) else {
        eprintln!("note: BICRAFT_TESTDATA is not set; skipping");
        return;
    };
    let sample = dir.join("sample1/report.pbix");
    if !sample.exists() {
        eprintln!("note: sample1/report.pbix not found; skipping");
        return;
    }
    let work = temp("real");
    let path = work.join("edited.pbix");
    std::fs::copy(&sample, &path).unwrap();
    let mut s = open(&path);
    let m = s.model.clone().unwrap();
    // An int64 "one" end of an existing relationship.
    let (dim, key) = m
        .relationships
        .iter()
        .find_map(|r| {
            let c = m
                .table(&r.to_table)?
                .columns
                .iter()
                .find(|c| c.name == r.to_column)?;
            (c.data_type == DataType::Int64).then(|| (r.to_table.clone(), r.to_column.clone()))
        })
        .expect("an int64 key");
    let keys: Vec<i64> = stored(&path, &dim, &key)
        .into_iter()
        .filter_map(|v| match v {
            CellValue::Int(n) => Some(n),
            _ => None,
        })
        .take(3)
        .collect();
    let csv: String = std::iter::once("K,V\n".to_string())
        .chain(keys.iter().enumerate().map(|(i, k)| format!("{k},{}\n", i + 1)))
        .collect();
    run(&mut s, "table.import", json!({"name": "bicraft T", "csv": csv}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "'bicraft T'[K]", "to": format!("'{dim}'[{key}]")}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": dim, "name": "bicraft x10", "data_type": "int64",
               "expression": format!("'{dim}'[{key}] * 10")}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "bicraft C", "partition": {"source_type": "calculated",
               "expression": format!("FILTER('{dim}', '{dim}'[{key}] <= {})", keys[0])}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "bicraft T", "name": "W", "data_type": "int64",
               "expression": "'bicraft T'[V] + 100"}),
    );
    run(&mut s, "file.save", json!({"backup": false}));
    let s2 = open(&path);
    let m2 = s2.model.as_ref().unwrap();
    assert!(m2.relationships.iter().any(|r| r.from_table == "bicraft T"));
    let c = m2.table("bicraft C").unwrap();
    assert!(c.columns.iter().any(|x| x.name == key));
    let dim_keys = stored(&path, &dim, &key);
    let x10 = stored(&path, &dim, "bicraft x10");
    for (k, x) in dim_keys.iter().zip(&x10) {
        match (k, x) {
            (CellValue::Int(k), CellValue::Int(x)) => assert_eq!(*x, k * 10),
            (CellValue::Null, CellValue::Null) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    let w = stored(&path, "bicraft T", "W");
    assert_eq!(w.first(), Some(&CellValue::Int(101)));
    let _ = std::fs::remove_dir_all(&work);
}

/// A column without an attribute hierarchy reads back from a PBIX as TOM spells the flag
/// (`isAvailableInMdx`) and leaves for a PBIT or a project with that spelling only. The engine's
/// spelling (`isAvailableInMDX`), written by older versions, is still accepted on input.
#[test]
fn available_in_mdx_uses_the_tom_spelling() {
    for key in ["isAvailableInMdx", "isAvailableInMDX"] {
        let dir = temp("mdx");
        let path = dir.join("Shop.pbix");
        let pkg =
            bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
        std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
        let mut s = open(&path);
        run(
            &mut s,
            "table.import",
            json!({"name": "Targets", "csv": "Code,Label\n1,North\n2,South\n"}),
        );
        let label = s
            .model
            .as_mut()
            .unwrap()
            .tables
            .iter_mut()
            .find(|t| t.name == "Targets")
            .unwrap()
            .columns
            .iter_mut()
            .find(|c| c.name == "Label")
            .unwrap();
        label.extra.insert(key.into(), json!(false));
        run(&mut s, "file.save", json!({"backup": false}));
        assert_eq!(
            stored(&path, "Targets", "Label"),
            vec![CellValue::Text("North".into()), CellValue::Text("South".into())]
        );
        let mut s2 = open(&path);
        let targets = s2.model.as_ref().unwrap().table("Targets").unwrap();
        let extra = &targets.columns.iter().find(|c| c.name == "Label").unwrap().extra;
        assert_eq!(extra.get("isAvailableInMdx"), Some(&json!(false)), "{key}");
        assert!(!extra.contains_key("isAvailableInMDX"), "{key}");

        // PBIX → PBIT: DataModelSchema (UTF-16LE TMSL).
        run(&mut s2, "file.save_as", json!({"path": dir.join("Shop.pbit")}));
        let pbit = Package::open(&dir.join("Shop.pbit")).unwrap();
        let schema = &pbit.get("DataModelSchema").unwrap().data;
        let units: Vec<u16> = schema
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let schema = String::from_utf16_lossy(&units);
        assert!(schema.contains("\"isAvailableInMdx\": false"), "{key}");
        assert!(!schema.contains("isAvailableInMDX"), "{key}");

        // PBIX → PBIP, TMDL and TMSL.
        let mut s3 = open(&path);
        run(
            &mut s3,
            "file.save_as",
            json!({"path": dir.join("tmdl").join("Shop.pbip")}),
        );
        let tmdl =
            std::fs::read_to_string(dir.join("tmdl/Shop.SemanticModel/definition/tables/Targets.tmdl"))
                .unwrap();
        assert!(tmdl.contains("isAvailableInMdx: false"), "{key}: {tmdl}");
        assert!(!tmdl.contains("isAvailableInMDX"), "{key}");
        let mut s4 = open(&path);
        run(
            &mut s4,
            "file.save_as",
            json!({"path": dir.join("tmsl").join("Shop.pbip"), "format": "pbip-tmsl"}),
        );
        let bim = std::fs::read_to_string(dir.join("tmsl/Shop.SemanticModel/model.bim")).unwrap();
        assert!(bim.contains("\"isAvailableInMdx\": false"), "{key}");
        assert!(!bim.contains("isAvailableInMDX"), "{key}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `table.import {dax}` beyond literal tables: the DAX evaluator over the model's data (G21).
#[test]
fn import_dax_over_model_data() {
    let mut s = session_with_model();
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Region,Amount\nNorth,10\nSouth,5\nNorth,7\n"}),
    );
    let out = run(
        &mut s,
        "table.import",
        json!({"name": "By region", "dax": "SUMMARIZECOLUMNS(Sales[Region], \"Total\", SUM(Sales[Amount]))"}),
    );
    assert_eq!(out["rows"], 2);
    assert_eq!(out["source_type"], "calculated");
    assert_eq!(
        out["columns"],
        json!([{"name": "Region", "data_type": "string"}, {"name": "Total", "data_type": "int64"}])
    );
    let out = run(
        &mut s,
        "table.import",
        json!({"name": "Big", "dax": "TOPN(1, ADDCOLUMNS(VALUES(Sales[Region]), \"N\", CALCULATE(COUNTROWS(Sales))), [N], DESC)"}),
    );
    assert_eq!(out["rows"], 1);
    // What the evaluator does not support is refused with its reason.
    let err = s
        .execute(
            "table.import",
            &json!({"name": "Odd", "dax": "ADDCOLUMNS(VALUES(Sales[Region]), \"R\", USERCULTURE())"}),
        )
        .unwrap_err();
    assert!(err.starts_with("dax: "), "{err}");
    assert!(s.model.as_ref().unwrap().table("Odd").is_none());
}

/// Connectors are never run: the error names the external source (G21).
#[test]
fn import_m_external_source_is_not_evaluated() {
    let mut s = session_with_model();
    let err = s
        .execute(
            "table.import",
            &json!({"name": "Db", "m": "let S = Sql.Database(\"srv\", \"db\"), T = S{[Schema=\"dbo\", Item=\"t\"]}[Data] in T"}),
        )
        .unwrap_err();
    assert!(err.contains("external source, not evaluated"), "{err}");
    assert!(err.contains("Sql.Database"), "{err}");
    // A PBIX save of a model holding such a table (added as metadata) is refused with the reason;
    // the query is kept as written.
    let dir = temp("external");
    let path = dir.join("Ext.pbix");
    let pkg = bicraft_pbix::synthetic::pbix(&bicraft_pbix::synthetic::storage_database().unwrap()).unwrap();
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = open(&path);
    let query = "let S = Web.Contents(\"https://example.com/a.csv\"), C = Csv.Document(S) in C";
    run(
        &mut s,
        "table.add",
        json!({"name": "Web", "partition": {"source_type": "m", "expression": query}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Web", "name": "Column1", "data_type": "string", "source_column": "Column1"}),
    );
    let err = s.execute("file.save", &json!({"backup": false})).unwrap_err();
    assert!(err.contains("external source, not evaluated"), "{err}");
    let t = s.model.as_ref().unwrap().table("Web").unwrap();
    assert_eq!(t.partitions[0].expression.as_deref(), Some(query));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Folder.Files` under the data root: Desktop's "Combine files" shape (G21).
#[test]
fn import_m_folder_files_under_the_data_root() {
    let dir = temp("folder");
    let data = dir.join("data");
    std::fs::create_dir_all(data.join("2026")).unwrap();
    std::fs::write(data.join("jan.csv"), "Day,Qty\n1,4\n2,5\n").unwrap();
    std::fs::write(data.join("2026").join("feb.csv"), "Day,Qty\n3,6\n").unwrap();
    std::fs::write(data.join("notes.txt"), "not data").unwrap();
    let mut s = session_with_model();
    let m = format!(
        "let Source = Folder.Files(\"{}\"),
            Csv = Table.SelectRows(Source, each [Extension] = \".csv\"),
            Tables = Table.AddColumn(Csv, \"T\", each Table.PromoteHeaders(Csv.Document([Content]))),
            Combined = Table.Combine(Tables[T]),
            Typed = Table.TransformColumnTypes(Combined, {{{{\"Day\", Int64.Type}}, {{\"Qty\", Int64.Type}}}})
        in Typed",
        data.display().to_string().replace('"', "\"\"")
    );
    // Without a data root, file access is refused with the hint.
    let err = s
        .execute("table.import", &json!({"name": "Qty", "m": m}))
        .unwrap_err();
    assert!(err.contains("data_root"), "{err}");
    let out = run(
        &mut s,
        "table.import",
        json!({"name": "Qty", "m": m, "data_root": data.display().to_string()}),
    );
    assert_eq!(out["rows"], 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One stored value as the oracle records it: numbers to 6 decimals, dates as their serial.
fn oracle_text(v: &Value) -> String {
    match v {
        Value::Null => "∅".into(),
        Value::Number(n) => format!("{:.6}", n.as_f64().unwrap_or(f64::NAN)),
        Value::Object(o) => oracle_text(o.get("date").unwrap_or(&Value::Null)),
        Value::String(s) => format!("{s:?}"),
        other => other.to_string(),
    }
}

fn cell_text(c: &CellValue) -> String {
    oracle_text(&match c {
        CellValue::Null => Value::Null,
        CellValue::Int(n) => json!(*n),
        CellValue::Real(x) | CellValue::DateTime(x) => json!(*x),
        CellValue::Decimal(n) => json!(*n as f64 / 10_000.0),
        CellValue::Text(s) => json!(s),
        CellValue::Bool(b) => json!(b),
    })
}

/// Calculated tables as a structural PBIX save materializes them (the DAX evaluator, then the
/// columns a table without declared columns gets: name, data type, source column; the stored
/// values), compared with what the Analysis Services engine of Power BI Desktop 2.158 created
/// for the same calculated tables on the same model (`tests/calc_tables/expected.json`,
/// recorded with the maintainers' development oracles). Expressions the engine refuses must be
/// refused too.
#[test]
fn calculated_tables_match_the_engine() {
    let doc: Value = serde_json::from_str(include_str!("../tests/calc_tables/expected.json")).unwrap();
    let mut base = calc_base();
    if doc["events_loaded"] != json!(true) {
        // The local engine instance could not run the M table: it stayed empty.
        base.tables.retain(|t| t.name != "Events");
    }
    let mut failures = Vec::new();
    for q in doc["probes"].as_array().unwrap() {
        let id = q["id"].as_str().unwrap();
        let expr = q["expression"].as_str().unwrap();
        let mut m = base.clone();
        m.tables.push(Table {
            name: "P".into(),
            partitions: vec![Partition {
                name: "P".into(),
                source_type: "calculated".into(),
                expression: Some(expr.into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut ev = StructEval::new(None, m.clone(), MAX_ROWS);
        let got = ev
            .table(expr)
            .and_then(|r| calculated_table(&mut m, "P", r.columns, &r.sources));
        if q.get("error").is_some() {
            if got.is_ok() {
                failures.push(format!("{id}: the engine refuses it, bicraft evaluates it"));
            }
            continue;
        }
        let (rows, cols) = match got {
            Ok(x) => x,
            Err(e) => {
                failures.push(format!("{id}: {e}"));
                continue;
            }
        };
        let cols = stored_cols(&m, false, cols).unwrap();
        let t = model_table(&m, "P").unwrap();
        let ours: Vec<String> = t
            .columns
            .iter()
            .map(|c| {
                format!(
                    "{}:{}:{}",
                    c.name,
                    c.data_type.as_tmsl().unwrap_or("?"),
                    c.source_column.as_deref().unwrap_or("")
                )
            })
            .collect();
        let theirs: Vec<String> = q["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                format!(
                    "{}:{}:{}",
                    c["name"].as_str().unwrap(),
                    c["dataType"].as_str().unwrap(),
                    c["sourceColumn"].as_str().unwrap()
                )
            })
            .collect();
        let (mut a, mut b) = (ours.clone(), theirs.clone());
        a.sort();
        b.sort();
        if a != b {
            failures.push(format!(
                "{id}: columns\n  bicraft {ours:?}\n  engine   {theirs:?}"
            ));
            continue;
        }
        // Rows, as multisets, in the engine's column order.
        let order: Vec<String> = q["rowColumns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string())
            .collect();
        let mut got_rows: Vec<String> = (0..rows)
            .map(|r| {
                order
                    .iter()
                    .map(|n| {
                        cols.iter()
                            .find(|(c, _)| c.eq_ignore_ascii_case(n))
                            .map_or("<missing>".into(), |(_, v)| cell_text(v.get(r).unwrap()))
                    })
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect();
        let mut want_rows: Vec<String> = q["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                r.as_array()
                    .unwrap()
                    .iter()
                    .map(oracle_text)
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect();
        got_rows.sort();
        want_rows.sort();
        if got_rows != want_rows {
            let diff: Vec<String> = got_rows
                .iter()
                .zip(&want_rows)
                .filter(|(a, b)| a != b)
                .take(3)
                .map(|(a, b)| format!("\n  bicraft {a}\n  engine   {b}"))
                .collect();
            failures.push(format!(
                "{id}: rows ({} vs {}) {}",
                got_rows.len(),
                want_rows.len(),
                diff.join("")
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The import (M) table the calculated-table oracle adds (see docs/dev/dax-oracle.md).
const EVENTS_M: &str =
    "#table(type table [When = date, N = Int64.Type], {{#date(2022, 3, 4), 1}, {#date(2025, 11, 30), 2}})";

/// `tests/table_functions/model.bim` plus the `Events` import table.
fn calc_base() -> SemanticModel {
    let mut m = bicraft_tmsl::read(include_str!("../tests/table_functions/model.bim")).unwrap();
    let col = |name: &str, data_type| Column {
        name: name.into(),
        data_type,
        source_column: Some(name.into()),
        ..Default::default()
    };
    m.tables.push(Table {
        name: "Events".into(),
        columns: vec![col("When", DataType::DateTime), col("N", DataType::Int64)],
        partitions: vec![Partition {
            name: "Events".into(),
            source_type: "m".into(),
            expression: Some(EVENTS_M.into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    m
}

/// `CALENDARAUTO` over the dates of an import (M) table, as Power BI Desktop 2.158 computed the
/// same calculated tables on the same model (Desktop round 4 in docs/formats/data-sources.md).
#[test]
fn calendarauto_over_an_import_table_matches_desktop() {
    for (expr, rows, first, last) in [
        ("CALENDARAUTO()", 1461, 44_562.0, 46_022.0),
        ("CALENDARAUTO(6)", 1826, 44_378.0, 46_203.0),
    ] {
        let mut ev = StructEval::new(None, calc_base(), MAX_ROWS);
        let t = ev.table(expr).unwrap();
        let [(name, _, values)] = t.columns.as_slice() else {
            panic!("{expr}: one column expected")
        };
        assert_eq!(name, "Date");
        assert_eq!(values.len(), rows, "{expr}");
        assert_eq!(values.get(0), Some(&CellValue::DateTime(first)), "{expr}");
        assert_eq!(values.iter().last(), Some(&CellValue::DateTime(last)), "{expr}");
    }
}

/// G136: a chunk of an `m` partition's rows with packed columns (a coded text, whole numbers,
/// currency, doubles and dates as numbers, blanks among them) maps onto the declared columns as
/// its cells do through [`calculated_table_at`]: the same coded columns (rows and distinct
/// values in order) across two chunks, conversions to another type, a source column read by
/// several model columns, and the same error naming the same row of the table.
#[test]
fn packed_chunks_map_onto_the_columns_as_their_cells() {
    use bicraft_data::{ChunkColumn, Values};
    let text = |s: &str| CellValue::Text(s.into());
    let chunk = |first: i64, codes: &[&str]| {
        let names = [text("b"), text("a"), CellValue::Null, text("a"), text("c")];
        let column = |name: &str, data_type, values| ChunkColumn {
            name: name.into(),
            data_type,
            values,
        };
        let blank = vec![false, true, false, false, true];
        Chunk::new(vec![
            column(
                "Name",
                DataType::String,
                Values::Coded(CodedColumn::from_values(names.to_vec()).unwrap()),
            ),
            column(
                "Codes",
                DataType::String,
                Values::Coded(CodedColumn::from_values(codes.iter().map(|c| text(c)).collect()).unwrap()),
            ),
            column(
                "Id",
                DataType::Int64,
                Values::Int {
                    values: (first..first + 5).collect(),
                    blank: blank.clone(),
                },
            ),
            column(
                "Amount",
                DataType::Decimal,
                Values::Decimal {
                    values: vec![12_500, -1, 0, 12_500, 7],
                    blank: Vec::new(),
                },
            ),
            column(
                "Ratio",
                DataType::Double,
                Values::Real {
                    values: vec![0.5, -0.0, 0.0, 2.0, 0.5],
                    blank: Vec::new(),
                },
            ),
            column(
                "Day",
                DataType::DateTime,
                Values::DateTime {
                    values: vec![45_000.0, 45_001.0, 0.0, 45_000.0, 1.0],
                    blank,
                },
            ),
        ])
        .unwrap()
    };
    let col = |name: &str, source: &str, data_type| Column {
        name: name.into(),
        data_type,
        source_column: Some(source.into()),
        ..Default::default()
    };
    let model = |columns| {
        let mut m = SemanticModel::default();
        m.tables.push(Table {
            name: "T".into(),
            columns,
            ..Default::default()
        });
        m
    };
    let columns = vec![
        col("Name", "Name", DataType::String),
        col("Code", "Codes", DataType::Int64),
        col("Id", "Id", DataType::Int64),
        col("Id as number", "id", DataType::Double),
        col("Id as text", "Id", DataType::String),
        col("Amount", "Amount", DataType::Decimal),
        col("Amount as number", "Amount", DataType::Double),
        col("Ratio", "Ratio", DataType::Unknown),
        col("Day", "Day", DataType::DateTime),
        col("Day as text", "Day", DataType::String),
    ];
    // through the cells, as before
    let by_cells = |m: &mut SemanticModel, chunks: &[Chunk]| -> Result<Cols, String> {
        let mut all: JoinedCols = Vec::new();
        let mut rows = 0;
        for c in chunks {
            let result = c
                .clone()
                .into_table()
                .unwrap()
                .into_columns()
                .into_iter()
                .map(|c| (c.name, Some(c.data_type), coded_column(c.values).unwrap()))
                .collect();
            let (n, cols) = calculated_table_at(m, "T", result, &[], rows)?;
            append_cols(&mut all, cols)?;
            rows += n;
        }
        joined_cols(all)
    };
    let by_chunks = |m: &mut SemanticModel, chunks: &[Chunk]| -> Result<Cols, String> {
        let mut all: GrowingCols = Vec::new();
        let mut rows = 0;
        for c in chunks {
            let (n, cols) = chunk_at(m, "T", c.clone(), rows)?;
            append_values(&mut all, cols, bicraft_mem::global())?;
            rows += n;
        }
        finished(all, bicraft_mem::global())
    };
    let chunks = [
        chunk(1, &["1", "2", "2", "", "3"]),
        chunk(6, &["3", "4", "1", "1", "5"]),
    ];
    let mut m = model(columns.clone());
    let expected = by_cells(&mut m, &chunks).unwrap();
    let got = by_chunks(&mut m, &chunks).unwrap();
    assert_eq!(got.len(), expected.len());
    for ((name, a), (n, b)) in got.iter().zip(&expected) {
        assert_eq!(name, n);
        assert_eq!(a.len(), 10, "{name}");
        assert_eq!(a, b, "{name}");
        assert_eq!(a.distinct(), b.distinct(), "{name}");
    }
    // a text that is not a number, in the second chunk: the same error, at the table's row
    let bad = [
        chunk(1, &["1", "2", "2", "", "3"]),
        chunk(6, &["3", "4", "x", "x", "5"]),
    ];
    let expected = by_cells(&mut m, &bad).unwrap_err();
    let got = by_chunks(&mut m, &bad).unwrap_err();
    assert_eq!(got, expected);
    assert!(got.contains("row 8"), "{got}");
    // a source column the chunk does not have
    let mut m = model(vec![col("Gone", "Nope", DataType::Int64)]);
    assert_eq!(
        by_chunks(&mut m, &chunks).unwrap_err(),
        by_cells(&mut m, &chunks).unwrap_err()
    );
}

/// G236: a loaded text column comes out marked canonical for how the model stores it, its values
/// those a mapping of every row gives.
#[test]
fn stored_text_columns_are_marked_canonical() {
    let t = |s: &str| CellValue::Text(s.into());
    for culture in ["en-US", "fr-FR", "tr-TR"] {
        let m = SemanticModel {
            culture: Some(culture.into()),
            ..Default::default()
        };
        for imported in [true, false] {
            let raw = vec![t("a "), t("A"), t("É"), t("é"), CellValue::Null, t("b"), t("a ")];
            let numbers = vec![CellValue::Int(1); raw.len()];
            let want = crate::datasrc::stored_values(&m, imported, &raw);
            let cols = coded(vec![("T".into(), raw), ("N".into(), numbers.clone())]).unwrap();
            let got = stored_cols(&m, imported, cols).unwrap();
            assert!(got[0].1.is_canonical(&crate::datasrc::text_storage(&m, imported)));
            assert_eq!(got[0].1, want);
            assert_eq!(got[1].1, numbers);
        }
    }
}

/// Rows that wait to be numbered together, their values being many, make the columns pushing each row does.
#[test]
fn rows_numbered_together_are_those_read() {
    use bicraft_vertipaq::TextRows;
    let mut seed = 5u64;
    let mut next = |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 24) % n
    };
    let names = ["real", "text"];
    let mut pushed = [CodedColumn::default(), CodedColumn::default()];
    let mut all: GrowingCols = Vec::new();
    let mut waited = false;
    for _ in 0..4 {
        let mut texts = TextRows::default();
        let mut values = Vec::new();
        for _ in 0..70_000 {
            let (real, text) = (next(1 << 34) as f64 / 8.0, format!("t{}", next(2_000_000)));
            assert!(texts.push(&text));
            values.push(real);
            pushed[0].push(CellValue::Real(real)).unwrap();
            pushed[1].push(CellValue::Text(text)).unwrap();
        }
        let rows = [
            Values::Real {
                values,
                blank: Vec::new(),
            },
            Values::Texts(texts),
        ];
        let rows = names.iter().map(|n| n.to_string()).zip(rows).collect();
        append_values(&mut all, rows, bicraft_mem::global()).unwrap();
        waited |= all.iter().all(|(_, c)| c.waiting_bytes() > 0);
    }
    assert!(waited, "no row waited");
    let made = finished(all, bicraft_mem::global()).unwrap();
    for ((name, made), (expected, pushed)) in made.iter().zip(names.iter().zip(&pushed)) {
        assert_eq!(name, expected);
        assert!(made == pushed && made.codes() == pushed.codes(), "{name}");
    }
}

/// The rows of a load stay counted against the memory limit until they are numbered, with what that takes beside them, and
/// nothing is counted once it ends.
#[test]
fn what_numbers_the_rows_of_a_load_is_counted() {
    use bicraft_parquet::write::{Column as PqColumn, File};
    const ROWS: usize = 400_000;
    let dir = TempDir::new("numbering-counted");
    // (many values, far apart)
    let ids = (0..ROWS as i64).map(|i| Some(i * 7_919_000_003 % 1_000_000_000_039));
    let file = dir.path().join("a.parquet");
    let made = File::new()
        .group_rows(50_000)
        .column(PqColumn::int64("Id", ids.collect()));
    std::fs::write(&file, made.to_bytes()).unwrap();
    let limited = || {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        pool.set_limit(Some(1 << 30));
        pool
    };
    let t = Table {
        name: "T".into(),
        columns: vec![Column {
            name: "Id".into(),
            data_type: DataType::Int64,
            source_column: Some("Id".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let m = SemanticModel {
        tables: vec![t.clone()],
        ..Default::default()
    };
    let opts = bicraft_data::SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        ..Default::default()
    };
    let path = file.display().to_string().replace('\\', "/");
    let query = format!("Parquet.Document(File.Contents(\"{path}\"))");
    // (the rows alone)
    let read = limited();
    let mut loading = Loading::new(read);
    let rows = super::load_m_growing(&t, &mut m.clone(), &query, &opts, &mut loading, false);
    assert_eq!(rows.map_err(|e| e.to_string()).unwrap().0, ROWS);
    let pool = limited();
    let cols = super::load_columns(&t, &m, &query, &opts, pool).map_err(|e| e.to_string());
    assert_eq!(cols.unwrap()[0].1.len(), ROWS);
    // (the hash, the place and the part of those that waited, once there were many, beside them)
    let (alone, whole) = (read.stats().peak, pool.stats().peak);
    assert!(whole >= alone + ROWS / 4 * 14, "{alone}, then {whole}");
    assert_eq!(pool.stats().used, 0);
}

/// Large columns are numbered one after the other, small ones together, each once.
#[test]
fn columns_are_numbered_by_turns_that_fit() {
    assert_eq!(
        super::turns(&[10, 500, 20, 400, 30], 100),
        [vec![1], vec![3, 4, 2, 0]]
    );
    assert_eq!(
        super::turns(&[10, 60, 20, 80, 50], 100),
        [vec![3], vec![1], vec![4, 2, 0]]
    );
    assert_eq!(super::turns(&[1, 2, 3], 100), [vec![2, 1, 0]]);
    assert!(super::turns(&[], 100).is_empty());
}

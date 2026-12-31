//! `DeltaLake.Table` (G108) over small tables these tests write: their logs as JSON, their data
//! files and checkpoints by BIcraft's own Parquet writers. None of these results was compared
//! with Power BI Desktop.

use std::sync::Arc;

use bicraft_parquet::Value as P;
use bicraft_parquet::nested::Nested as N;
use bicraft_parquet::write::{Column as C, File, Logical, Unit};
use bicraft_parquet::write_nested::{Field, Kind, Pages, to_bytes};
use serde_json::{Value as J, json};

use crate::{CellValue, Error, Limits, SourceOptions, TableData};

struct Delta {
    dir: crate::tempdir::TempDir,
}

const PROTOCOL: &str = r#"{"protocol":{"minReaderVersion":1,"minWriterVersion":2}}"#;

impl Delta {
    fn new() -> Self {
        let dir = crate::tempdir::TempDir::new("mq-delta");
        std::fs::create_dir_all(dir.join("t/_delta_log")).unwrap();
        Self { dir }
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) -> &Self {
        let path = self.dir.join("t").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        self
    }

    /// The commit of `version`, one action per line.
    fn commit(&self, version: u64, actions: &[J]) -> &Self {
        let lines: Vec<String> = actions.iter().map(J::to_string).collect();
        self.write(&format!("_delta_log/{version:020}.json"), lines.join("\n"))
    }

    /// A data file with a column `Id`.
    fn ids(&self, path: &str, ids: &[i64]) -> &Self {
        let ids = ids.iter().map(|i| Some(*i)).collect();
        self.write(path, File::new().column(C::int64("Id", ids)).to_bytes())
    }

    fn load(&self) -> Result<TableData, Error> {
        self.eval("DeltaLake.Table(Folder.Contents(PATH))", Limits::default())
    }

    fn eval(&self, m: &str, limits: Limits) -> Result<TableData, Error> {
        let opts = SourceOptions {
            limits,
            file_roots: vec![self.dir.to_path_buf()],
            ..SourceOptions::default()
        };
        let path = self.dir.join("t");
        let path = format!("\"{}\"", path.to_str().unwrap().replace('"', "\"\""));
        super::load_m_with(&m.replace("PATH", &path), &opts)
    }

    /// The error the table gives, which must be a refusal or an M error, never rows.
    fn refusal(&self) -> String {
        match self.load() {
            Ok(t) => panic!("{} rows instead of an error", t.row_count()),
            Err(e) => e.to_string(),
        }
    }

    fn sorted_ids(&self) -> Vec<i64> {
        let t = self.load().unwrap();
        let mut ids: Vec<i64> = values(&t, "Id")
            .into_iter()
            .map(|v| match v {
                CellValue::Int(i) => i,
                other => panic!("{other:?}"),
            })
            .collect();
        ids.sort_unstable();
        ids
    }
}

fn values(t: &TableData, column: &str) -> Vec<CellValue> {
    t.column(column).unwrap().values.clone()
}

fn protocol() -> J {
    serde_json::from_str(PROTOCOL).unwrap()
}

/// Reader version 3 with `features`.
fn protocol3(features: &[&str]) -> J {
    json!({"protocol": {"minReaderVersion": 3, "minWriterVersion": 7,
        "readerFeatures": features, "writerFeatures": features}})
}

fn column(name: &str, ty: &str) -> J {
    json!({"name": name, "type": ty, "nullable": true, "metadata": {}})
}

fn metadata(columns: &[J], partitions: &[&str]) -> J {
    configured(columns, partitions, json!({}))
}

fn configured(columns: &[J], partitions: &[&str], configuration: J) -> J {
    let schema = json!({"type": "struct", "fields": columns}).to_string();
    json!({"metaData": {"id": "0", "format": {"provider": "parquet", "options": {}},
        "schemaString": schema, "partitionColumns": partitions, "configuration": configuration}})
}

fn id() -> J {
    metadata(&[column("Id", "long")], &[])
}

fn add(path: &str) -> J {
    add_in(path, json!({}))
}

fn add_in(path: &str, partition: J) -> J {
    json!({"add": {"path": path, "partitionValues": partition, "size": 1,
        "modificationTime": 0, "dataChange": true, "stats": "{\"numRecords\":9}"}})
}

fn remove(path: &str) -> J {
    json!({"remove": {"path": path, "deletionTimestamp": 0, "dataChange": true}})
}

/// The second commit adds a file, replaces another and leaves the replaced one in the folder.
#[test]
fn the_last_version_has_the_files_added_and_not_removed() {
    let t = Delta::new();
    t.ids("a.parquet", &[1, 2])
        .ids("b c.parquet", &[3])
        .ids("d.parquet", &[4]);
    t.ids("not in the log.parquet", &[99]);
    t.commit(0, &[protocol(), id(), add("a.parquet"), add("b%20c.parquet")]);
    assert_eq!(t.sorted_ids(), [1, 2, 3]);
    let info = json!({"commitInfo": {"operation": "WRITE"}});
    t.commit(1, &[info, remove("a.parquet"), add("d.parquet")]);
    assert_eq!(t.sorted_ids(), [3, 4]);
    // what is not a commit or a checkpoint is left alone
    t.write("_delta_log/00000000000000000001.crc", "{}");
    t.write("_delta_log/_last_checkpoint", "not read");
    t.write(
        "_delta_log/00000000000000000000.00000000000000000001.compacted.json",
        "?",
    );
    assert_eq!(t.sorted_ids(), [3, 4]);
    // an escape is decoded in a remove too, and a file may come back
    t.commit(2, &[remove("b%20c%2Eparquet")]);
    assert_eq!(t.sorted_ids(), [4]);
    t.commit(3, &[add("a.parquet")]);
    assert_eq!(t.sorted_ids(), [1, 2, 4]);
}

#[test]
fn partition_columns_are_typed_from_the_log_in_the_schema_order() {
    let t = Delta::new();
    let columns = [
        column("Day", "date"),
        column("Id", "long"),
        column("N", "integer"),
        column("Price", "decimal(10,2)"),
        column("Ok", "boolean"),
        column("At", "timestamp"),
        column("X", "double"),
        column("Name", "string"),
    ];
    let partitions = ["Day", "N", "Price", "Ok", "At", "X", "Name"];
    // a partition column written in the file too: the log's value is the one read
    let file = File::new()
        .column(C::int64("Id", vec![Some(7)]))
        .column(C::text("Name", vec![Some("in the file")]))
        .to_bytes();
    t.write("Day=2026-01-05/a.parquet", &file)
        .ids("none.parquet", &[8]);
    let full = json!({"Day": "2026-01-05", "N": "-3", "Price": "12.50", "Ok": "true",
        "At": "2026-01-05T06:00:00.000000Z", "X": "1.5", "Name": "é"});
    let none = json!({"Day": null, "N": "", "Price": null, "Ok": "", "At": "", "X": null, "Name": ""});
    t.commit(
        0,
        &[
            protocol(),
            metadata(&columns, &partitions),
            add_in("Day=2026-01-05/a.parquet", full),
            add_in("none.parquet", none),
        ],
    );
    let got = t.load().unwrap();
    let names: Vec<&str> = got.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Day", "Id", "N", "Price", "Ok", "At", "X", "Name"]);
    let day = 46_027.0;
    let first = [
        ("Day", CellValue::DateTime(day)),
        ("Id", CellValue::Int(7)),
        ("N", CellValue::Int(-3)),
        ("Ok", CellValue::Bool(true)),
        ("X", CellValue::Real(1.5)),
        ("Name", CellValue::Text("é".into())),
    ];
    for (name, v) in first {
        assert_eq!(values(&got, name)[0], v, "{name}");
        if name != "Id" {
            assert_eq!(values(&got, name)[1], CellValue::Null, "{name}");
        }
    }
    let m = "let t = DeltaLake.Table(Folder.Contents(PATH)) in #table({\"OK\"}, {{
        t{0}[At] = #datetimezone(2026, 1, 5, 6, 0, 0, 0, 0) and t{0}[Price] = 12.5
        and Type.Is(Value.Type(t{0}[Day]), type date)
        and Table.Schema(t)[Kind] = {\"date\", \"number\", \"number\", \"number\", \"logical\",
            \"datetimezone\", \"number\", \"text\"}}})";
    let ok = t.eval(m, Limits::default()).unwrap();
    assert_eq!(values(&ok, "OK"), [CellValue::Bool(true)]);
}

#[test]
fn a_partition_value_that_cannot_be_typed_is_refused() {
    for (ty, value, why) in [
        ("integer", json!("3000000000"), "partition column"),
        ("date", json!("2026-02-30"), "partition column"),
        ("boolean", json!("yes"), "partition column"),
        ("long", json!(4), "partition column"),
        ("timestamp", json!("2026-01-05 06:00:00"), "no time zone"),
        ("binary", json!("\u{e9}"), "binary partition"),
    ] {
        let t = Delta::new();
        t.ids("a.parquet", &[1]);
        let columns = [column("Id", "long"), column("P", ty)];
        let file = add_in("a.parquet", json!({ "P": value }));
        t.commit(0, &[protocol(), metadata(&columns, &["P"]), file]);
        let e = t.refusal();
        assert!(e.contains(why), "{ty}: {e}");
    }
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    let columns = [column("Id", "long"), column("P", "string")];
    t.commit(0, &[protocol(), metadata(&columns, &["P"]), add("a.parquet")]);
    assert!(t.refusal().contains("partition column `P`"));
}

/// A column added to the schema is null in the older files; one of another type is refused.
#[test]
fn the_data_files_are_read_by_the_tables_schema() {
    let t = Delta::new();
    let file = |c: C| File::new().column(c).to_bytes();
    t.ids("old.parquet", &[1]);
    let micros = Logical::Timestamp {
        utc: true,
        unit: Unit::Micros,
    };
    let new = File::new()
        .column(C::text("Name", vec![Some("n")]))
        .column(C::int64("dropped", vec![Some(5)]))
        .column(C::int64("ID", vec![Some(2)]))
        .column(C::int64("At", vec![Some(0)]).logical(micros));
    t.write("new.parquet", new.to_bytes());
    let columns = [
        column("Id", "long"),
        column("Name", "string"),
        column("At", "timestamp"),
        column("Nothing", "void"),
    ];
    t.commit(0, &[protocol(), id(), add("old.parquet")]);
    t.commit(1, &[metadata(&columns, &[]), add("new.parquet")]);
    let got = t.load().unwrap();
    assert_eq!(values(&got, "Id"), [CellValue::Int(1), CellValue::Int(2)]);
    let name = CellValue::Text("n".into());
    assert_eq!(values(&got, "Name"), [CellValue::Null, name]);
    assert_eq!(
        values(&got, "At"),
        [CellValue::Null, CellValue::DateTime(25_569.0)]
    );
    assert_eq!(got.columns().len(), 4);
    t.write("text.parquet", file(C::text("Id", vec![Some("3")])));
    t.commit(2, &[add("text.parquet")]);
    assert!(t.refusal().contains("another type"));
    let t = Delta::new();
    t.ids("a.parquet", &[70_000]);
    t.commit(
        0,
        &[
            protocol(),
            metadata(&[column("Id", "short")], &[]),
            add("a.parquet"),
        ],
    );
    assert!(t.refusal().contains("out of the range"));
}

fn mapped(name: &str, physical: &str, ty: &str) -> J {
    json!({"name": name, "type": ty, "nullable": true, "metadata":
        {"delta.columnMapping.id": 1, "delta.columnMapping.physicalName": physical}})
}

/// Renamed columns keep their physical names in the files and the partition values, when the
/// protocol asks for column mapping; otherwise the property is not read.
#[test]
fn columns_mapped_by_name_are_read_by_their_physical_names() {
    let columns = [mapped("Id", "col-1", "long"), mapped("Area", "col-2", "string")];
    let table = |protocol: J, mode: &str| {
        let t = Delta::new();
        // the display name in the file is another column's
        let file = File::new()
            .column(C::int64("Id", vec![Some(-1)]))
            .column(C::int64("col-1", vec![Some(5)]))
            .to_bytes();
        t.write("a.parquet", file);
        let mode = json!({ "delta.columnMapping.mode": mode });
        let add = add_in("a.parquet", json!({"col-2": "north", "Area": "south"}));
        t.commit(0, &[protocol, configured(&columns, &["Area"], mode), add]);
        t
    };
    let v2 = json!({"protocol": {"minReaderVersion": 2, "minWriterVersion": 5}});
    let read = |t: &Delta| {
        let got = t.load().unwrap();
        (values(&got, "Id")[0].clone(), values(&got, "Area")[0].clone())
    };
    let mapped = (CellValue::Int(5), CellValue::Text("north".into()));
    let plain = (CellValue::Int(-1), CellValue::Text("south".into()));
    assert_eq!(read(&table(v2.clone(), "name")), mapped);
    assert_eq!(read(&table(protocol3(&["columnMapping"]), "name")), mapped);
    assert_eq!(read(&table(v2.clone(), "none")), plain);
    assert_eq!(read(&table(protocol(), "name")), plain);
    assert_eq!(read(&table(protocol3(&["timestampNtz"]), "name")), plain);
    assert!(table(v2, "id").refusal().contains("mapping mode `id`"));
}

#[test]
fn what_the_protocol_asks_and_bicraft_does_not_do_is_refused_by_name() {
    let version = json!({"protocol": {"minReaderVersion": 4, "minWriterVersion": 7}});
    let no_list = json!({"protocol": {"minReaderVersion": 3, "minWriterVersion": 7}});
    let nested = json!({"name": "S", "type": {"type": "struct", "fields": []}, "metadata": {}});
    let csv = json!({"metaData": {"format": {"provider": "csv"}, "schemaString": "{}",
        "partitionColumns": []}});
    for (first, meta, why) in [
        (version, id(), "reader version 4"),
        (no_list, id(), "without its `readerFeatures`"),
        (
            protocol3(&["timestampNtz", "typeWidening"]),
            id(),
            "feature `typeWidening`",
        ),
        (protocol3(&["catalogManaged"]), id(), "feature `catalogManaged`"),
        (protocol(), metadata(&[nested], &[]), "column `S`"),
        (
            protocol(),
            metadata(&[column("V", "variant")], &[]),
            "type `variant`",
        ),
        (protocol(), csv, "format `csv`"),
    ] {
        let t = Delta::new();
        t.commit(0, &[first, meta]);
        let e = t.refusal();
        assert!(e.contains(why), "{why}: {e}");
    }
}

/// A table may support deletion vectors without having one; a live file with one is refused, and
/// a removed one is not in the way.
#[test]
fn a_file_with_a_deletion_vector_is_refused_until_it_is_removed() {
    let t = Delta::new();
    t.ids("a.parquet", &[1, 2]).ids("b.parquet", &[3]);
    t.commit(0, &[protocol3(&["deletionVectors"]), id(), add("a.parquet")]);
    assert_eq!(t.sorted_ids(), [1, 2]);
    let vector = json!({"storageType": "u", "pathOrInlineDv": "ab^-aqEH.", "offset": 1,
        "sizeInBytes": 4, "cardinality": 1});
    let mut with = add("a.parquet");
    with["add"]["deletionVector"] = vector.clone();
    t.commit(1, &[remove("a.parquet"), with]);
    assert!(t.refusal().contains("deletion vector"));
    let mut without = remove("a.parquet");
    without["remove"]["deletionVector"] = vector;
    t.commit(2, &[without, add("b.parquet")]);
    assert_eq!(t.sorted_ids(), [3]);
}

// ---------------------------------------------------------------------------
// Checkpoints.

fn checkpoint_fields() -> Vec<Field> {
    let text = |name| Field::value(name, Kind::Text);
    let vector = vec![text("storageType"), text("pathOrInlineDv")];
    vec![
        Field::group("txn", vec![text("appId"), Field::value("version", Kind::Int64)]),
        Field::group(
            "add",
            vec![
                text("path"),
                Field::map("partitionValues"),
                Field::value("size", Kind::Int64),
                Field::group("deletionVector", vector),
                text("stats"),
            ],
        ),
        Field::group("remove", vec![text("path")]),
        Field::group(
            "metaData",
            vec![
                text("id"),
                Field::group("format", vec![text("provider"), Field::map("options")]),
                text("schemaString"),
                Field::list("partitionColumns"),
                Field::map("configuration"),
            ],
        ),
        Field::group(
            "protocol",
            vec![
                Field::value("minReaderVersion", Kind::Int32),
                Field::list("readerFeatures"),
            ],
        ),
        Field::group("sidecar", vec![text("path")]),
    ]
}

/// A JSON action as the checkpoint's row, under `fields`.
fn nested(v: &J, fields: &[Field]) -> N {
    let group =
        |fields: Vec<(&str, N)>| N::Group(fields.into_iter().map(|(n, v)| (Arc::from(n), v)).collect());
    let one = |f: &Field| {
        let v = &v[f.name.as_str()];
        match (v, &f.kind) {
            (J::Null, _) => N::Null,
            (J::Array(items), _) => {
                let item = |v: &J| group(vec![("element", N::Value(P::Text(v.as_str().unwrap().into())))]);
                group(vec![("list", N::List(items.iter().map(item).collect()))])
            }
            (J::Object(map), Kind::Group(inner)) if inner[0].name == "key_value" => {
                let pair = |(k, v): (&String, &J)| {
                    let v = v.as_str().map_or(N::Null, |v| N::Value(P::Text(v.into())));
                    group(vec![("key", N::Value(P::Text(k.clone()))), ("value", v)])
                };
                group(vec![("key_value", N::List(map.iter().map(pair).collect()))])
            }
            (v, Kind::Group(inner)) => nested(v, inner),
            (v, Kind::Text) => N::Value(P::Text(v.as_str().unwrap().into())),
            (v, _) => N::Value(P::Int(v.as_i64().unwrap())),
        }
    };
    group(fields.iter().map(|f| (f.name.as_str(), one(f))).collect())
}

fn checkpoint(actions: &[J]) -> Vec<u8> {
    let fields = checkpoint_fields();
    let rows: Vec<N> = actions.iter().map(|a| nested(a, &fields)).collect();
    let how = Pages {
        snappy: true,
        dictionary: true,
        v2: false,
    };
    to_bytes(&fields, &rows, how)
}

/// The commits before a checkpoint may be gone; the ones after it are replayed on it.
#[test]
fn a_checkpoint_replaces_the_commits_before_it() {
    let t = Delta::new();
    t.ids("P=x/a.parquet", &[1])
        .ids("P=y/b.parquet", &[2])
        .ids("c.parquet", &[3]);
    let columns = [column("Id", "long"), column("P", "string")];
    let txn = json!({"txn": {"appId": "w", "version": 3}});
    let actions = [
        txn,
        protocol(),
        metadata(&columns, &["P"]),
        add_in("P=x/a.parquet", json!({"P": "x"})),
        add_in("P=y/b.parquet", json!({"P": "y"})),
        remove("gone.parquet"),
    ];
    t.write(
        "_delta_log/00000000000000000010.checkpoint.parquet",
        checkpoint(&actions),
    );
    // an older commit is not read
    t.write("_delta_log/00000000000000000009.json", "expired");
    assert_eq!(t.sorted_ids(), [1, 2]);
    let last = add_in("c.parquet", json!({"P": null}));
    t.commit(11, &[remove("P=x/a.parquet"), last]);
    assert_eq!(t.sorted_ids(), [2, 3]);
    let got = t.load().unwrap();
    assert_eq!(values(&got, "P"), [CellValue::Text("y".into()), CellValue::Null]);
}

#[test]
fn an_empty_partition_map_and_a_deletion_vector_are_read_from_a_checkpoint() {
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    let path = "_delta_log/00000000000000000000.checkpoint.parquet";
    let features = protocol3(&["deletionVectors", "v2Checkpoint"]);
    t.write(
        path,
        checkpoint(&[features.clone(), id(), add("a.parquet"), add("a.parquet")]),
    );
    assert_eq!(t.sorted_ids(), [1]);
    let mut with = add("a.parquet");
    with["add"]["deletionVector"] = json!({"storageType": "i", "pathOrInlineDv": "x"});
    t.write(path, checkpoint(&[features, id(), with]));
    assert!(t.refusal().contains("deletion vector"));
}

/// Checkpoints in parts count only when no part is missing; the newer whole one is read.
#[test]
fn a_checkpoint_in_parts_is_read_when_it_is_whole() {
    let t = Delta::new();
    t.ids("a.parquet", &[1])
        .ids("b.parquet", &[2])
        .ids("c.parquet", &[3]);
    t.write(
        "_delta_log/00000000000000000001.checkpoint.parquet",
        checkpoint(&[protocol(), id(), add("a.parquet")]),
    );
    t.commit(2, &[add("b.parquet")]);
    let part = |i: u32| format!("_delta_log/{:020}.checkpoint.{i:010}.{:010}.parquet", 2, 2);
    t.write(&part(2), checkpoint(&[add("a.parquet"), add("c.parquet")]));
    assert_eq!(t.sorted_ids(), [1, 2]);
    t.write(&part(1), checkpoint(&[protocol(), id()]));
    assert_eq!(t.sorted_ids(), [1, 3]);
}

/// Part of a checkpoint says the table has its version: without the commits up to it, an older version
/// is not given as the last one.
#[test]
fn a_part_of_a_checkpoint_newer_than_the_commits_is_an_error() {
    let t = Delta::new();
    t.ids("a.parquet", &[1]).ids("b.parquet", &[2]);
    t.commit(0, &[protocol(), id(), add("a.parquet")]);
    let part = format!("_delta_log/{:020}.checkpoint.{:010}.{:010}.parquet", 2, 1, 2);
    t.write(&part, checkpoint(&[protocol(), id(), add("a.parquet")]));
    let e = t.load().unwrap_err().to_string();
    assert!(e.contains("the commit of version 1 is missing"), "{e}");
    t.commit(1, &[add("b.parquet")]);
    let e = t.load().unwrap_err().to_string();
    assert!(e.contains("the commit of version 2 is missing"), "{e}");
    t.commit(2, &[remove("a.parquet")]);
    assert_eq!(t.sorted_ids(), [2]);
}

/// Two columns of the schema that name one column of the files: the log is not valid, and neither is
/// read as blanks.
#[test]
fn two_columns_of_one_file_column_are_refused() {
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    let twice = [column("Id", "long"), column("ID", "long")];
    t.commit(0, &[protocol(), metadata(&twice, &[]), add("a.parquet")]);
    let e = t.refusal();
    assert!(e.contains("`ID`"), "{e}");
    let twice = [mapped("A", "Id", "long"), mapped("B", "Id", "long")];
    let by_name = json!({ "delta.columnMapping.mode": "name" });
    let v2 = json!({"protocol": {"minReaderVersion": 2, "minWriterVersion": 5}});
    t.commit(0, &[v2, configured(&twice, &[], by_name), add("a.parquet")]);
    let e = t.refusal();
    assert!(e.contains("`B`"), "{e}");
}

/// A checkpoint named with a UUID, in JSON or Parquet, whose files are in sidecars.
#[test]
fn a_checkpoint_takes_its_files_from_its_sidecars() {
    for extension in ["json", "parquet"] {
        let t = Delta::new();
        t.ids("a.parquet", &[1]).ids("b.parquet", &[2]);
        let side = |name: &str| json!({"sidecar": {"path": name, "sizeInBytes": 1}});
        let actions = [
            protocol3(&["v2Checkpoint"]),
            id(),
            side("one.parquet"),
            side("two.parquet"),
        ];
        let name = format!("_delta_log/{:020}.checkpoint.80a083e8-7026.{extension}", 4);
        if extension == "json" {
            t.write(&name, actions.each_ref().map(J::to_string).join("\n"));
        } else {
            t.write(&name, checkpoint(&actions));
        }
        t.write(
            "_delta_log/_sidecars/one.parquet",
            checkpoint(&[add("a.parquet")]),
        );
        let missing = t.refusal();
        assert!(missing.contains("two.parquet"), "{missing}");
        t.write(
            "_delta_log/_sidecars/two.parquet",
            checkpoint(&[add("b.parquet")]),
        );
        assert_eq!(t.sorted_ids(), [1, 2]);
    }
}

// ---------------------------------------------------------------------------
// Hostile logs.

#[test]
fn a_log_that_contradicts_itself_or_its_folder_is_an_error() {
    let good = |t: &Delta| {
        t.ids("a.parquet", &[1]);
        t.commit(0, &[protocol(), id(), add("a.parquet")]);
        assert_eq!(t.sorted_ids(), [1]);
    };
    let log = |name: &str, text: &str| (format!("_delta_log/{name}"), text.to_string());
    let line = |a: &[J]| a.iter().map(J::to_string).collect::<Vec<_>>().join("\n");
    let commit = |a: &[J]| log("00000000000000000001.json", &line(a));
    let mut no_partition = add("a.parquet");
    no_partition["add"]
        .as_object_mut()
        .unwrap()
        .remove("partitionValues");
    for ((name, text), why) in [
        (
            commit(&[add("none.parquet")]),
            "`none.parquet`, which is not in its folder",
        ),
        (commit(&[add("d/none.parquet")]), "not in its folder"),
        (commit(&[add("../a.parquet")]), "leaves the table's folder"),
        (commit(&[add("x/%2E%2E/a.parquet")]), "leaves the table's folder"),
        (commit(&[remove("./a.parquet")]), "leaves the table's folder"),
        (commit(&[add("/etc/a.parquet")]), "absolute path"),
        (commit(&[add("file:/x/b.parquet")]), "absolute path"),
        (commit(&[remove("s3://b/t/a.parquet")]), "absolute path"),
        (commit(&[add("a%2.parquet")]), "incomplete escape"),
        (commit(&[add("a%FF.parquet")]), "cannot be read"),
        (
            commit(&[remove("a.parquet"), add("a.parquet")]),
            "adds and removes",
        ),
        (commit(&[no_partition]), "without its `partitionValues`"),
        (commit(&[json!({"add": 1})]), "not a record"),
        (commit(&[json!([])]), "not a record"),
        (
            log("00000000000000000001.json", "{}\n{\"add\":{\"path\":"),
            "line 2 of",
        ),
        (log("00000000000000000001.json", ""), "holds no action"),
        (log("00000000000000000002.json", "{}"), "version 1 is missing"),
        (log("09223372036854775807.json", "{}"), "version 1 is missing"),
        (log("99999999999999999999.json", "{}"), "out of range"),
        (log("00000000000000000003.checkpoint.parquet", "PAR1"), "not a"),
    ] {
        let t = Delta::new();
        good(&t);
        t.write(&name, text);
        let e = t.refusal();
        assert!(e.contains(why), "{name} {why}: {e}");
    }
    let t = Delta::new();
    assert!(t.refusal().contains("holds no commit"));
    t.commit(1, &[protocol(), id()]);
    assert!(t.refusal().contains("version 0 is missing"));
    t.commit(0, &[id()]);
    t.commit(1, &[add("a.parquet")]);
    assert!(t.refusal().contains("no `protocol`"));
    t.commit(0, &[protocol()]);
    assert!(t.refusal().contains("no `metaData`"));
}

/// The caps of the evaluation hold over the whole table, not file by file.
#[test]
fn a_table_is_capped_as_a_whole() {
    let t = Delta::new();
    t.ids("a.parquet", &[1; 6]).ids("b.parquet", &[2; 6]);
    t.commit(0, &[protocol(), id(), add("a.parquet"), add("b.parquet")]);
    let load = |limits| t.eval("DeltaLake.Table(Folder.Contents(PATH))", limits);
    let rows = |max_rows| Limits {
        max_rows,
        ..Limits::default()
    };
    assert!(load(rows(12)).is_ok());
    assert!(matches!(load(rows(11)), Err(Error::LimitExceeded(_))));
    // seen before the file's pages are read
    let mut file = std::fs::read(t.dir.join("t/b.parquet")).unwrap();
    file[4..24].fill(0xff);
    t.write("b.parquet", &file);
    assert!(matches!(load(rows(12)), Err(Error::Evaluation { .. })));
    assert!(matches!(load(rows(11)), Err(Error::LimitExceeded(_))));
    t.ids("b.parquet", &[2; 6]);
    // the log's commits together
    let padding = json!({"commitInfo": {"note": "x".repeat(4000)}});
    for v in 1..4 {
        t.commit(v, std::slice::from_ref(&padding));
    }
    let bytes = |max_bytes| Limits {
        max_bytes,
        ..Limits::default()
    };
    assert!(load(bytes(16_000)).is_ok());
    let e = load(bytes(10_000)).unwrap_err().to_string();
    assert!(e.contains("log"), "{e}");
}

/// Changed or cut commits and checkpoints: an answer or an error, never a panic.
#[test]
fn mutated_logs_never_panic() {
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    let actions = [protocol(), id(), add("a.parquet")];
    let text = actions.each_ref().map(J::to_string).join("\n").into_bytes();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };
    for (name, good) in [
        ("_delta_log/00000000000000000000.json", text),
        (
            "_delta_log/00000000000000000000.checkpoint.parquet",
            checkpoint(&actions),
        ),
    ] {
        for i in 0..300 {
            let mut bytes = good.clone();
            for _ in 0..1 + next() % 3 {
                let at = next() % bytes.len();
                bytes[at] = next() as u8;
            }
            if i % 4 == 0 {
                bytes.truncate(next() % bytes.len());
            }
            t.write(name, &bytes);
            // the evaluator reports a panic of its thread as an error
            let e = t.load().err().map(|e| e.to_string());
            assert!(!e.is_some_and(|e| e.contains("aborted")), "{bytes:?}");
        }
        t.write(name, &good);
        assert_eq!(t.sorted_ids(), [1]);
    }
}

// ---------------------------------------------------------------------------
// The function in Power Query.

#[test]
fn the_argument_is_a_listing_as_a_tree_and_no_option_is_read() {
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    t.commit(0, &[protocol(), id(), add("a.parquet")]);
    let error = |m: &str| t.eval(m, Limits::default()).unwrap_err().to_string();
    let e = error("DeltaLake.Table(Folder.Files(PATH))");
    assert!(e.contains("Folder.Contents"), "{e}");
    let e = error("DeltaLake.Table(#table({\"Name\"}, {}))");
    assert!(e.contains("Content"), "{e}");
    assert!(error("DeltaLake.Table(PATH)").contains("Table"));
    let e = error("DeltaLake.Table(Folder.Contents(PATH), [MaxDepth = 1])");
    assert!(e.contains("option `MaxDepth`"), "{e}");
    assert!(
        t.eval("DeltaLake.Table(Folder.Contents(PATH), [])", Limits::default())
            .is_ok()
    );
    // the table's folder taken from its parent's listing
    let m = "DeltaLake.Table(Folder.Contents(PATH & \"/..\"){[Name = \"t\"]}[Content])";
    assert_eq!(t.eval(m, Limits::default()).unwrap().row_count(), 1);
}

/// `DeltaLake.Table` is no source of its own: its folder is, for the list of external connectors
/// and for the privacy firewall, which follows the folder's data into a request.
#[test]
fn the_source_is_the_folder_that_lists_the_table() {
    use crate::privacy::{Level, Privacy, SourceLevel};
    assert_eq!(super::lib::files::external("DeltaLake.Table"), None);
    let t = Delta::new();
    t.ids("a.parquet", &[1]);
    t.commit(0, &[protocol(), id(), add("a.parquet")]);
    t.write("1.csv", "x");
    let path = |p: &str| t.dir.join(p).to_str().unwrap().replace('\\', "/");
    let level = |name: String, level| SourceLevel {
        kind: "file".into(),
        source: crate::privacy::normalize("file", &name),
        level,
    };
    let m = format!(
        "let Rows = DeltaLake.Table(Folder.Contents(\"{0}\")),
            Name = Text.From(Rows{{0}}[Id]),
            Read = File.Contents(\"{0}/\" & Name & \".csv\")
         in #table({{\"A\"}}, {{{{Text.FromBinary(Read)}}}})",
        path("t")
    );
    let run = |folder| {
        let opts = SourceOptions {
            file_roots: vec![t.dir.to_path_buf()],
            privacy: Privacy {
                enforce: true,
                levels: vec![
                    level(path("t"), folder),
                    level(path("t/1.csv"), Level::Organizational),
                ],
                ..Privacy::default()
            },
            ..SourceOptions::default()
        };
        super::load_m_with(&m, &opts)
    };
    // (the steps of one query are one partition: its sources must let data go both ways)
    for other in [Level::Private, Level::Public] {
        let e = run(other).unwrap_err().to_string();
        assert!(e.contains("Formula.Firewall"), "{e}");
    }
    assert!(run(Level::Organizational).is_ok());
}

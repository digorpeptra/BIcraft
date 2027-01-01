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
    assert!(table(v2, "other").refusal().contains("mapping mode `other`"));
}

#[test]
fn what_the_protocol_asks_and_bicraft_does_not_do_is_refused_by_name() {
    let version = json!({"protocol": {"minReaderVersion": 4, "minWriterVersion": 7}});
    let no_list = json!({"protocol": {"minReaderVersion": 3, "minWriterVersion": 7}});
    let nested = json!({"name": "S", "type": {"type": "set", "fields": []}, "metadata": {}});
    let csv = json!({"metaData": {"format": {"provider": "csv"}, "schemaString": "{}",
        "partitionColumns": []}});
    for (first, meta, why) in [
        (version, id(), "reader version 4"),
        (no_list, id(), "without its `readerFeatures`"),
        (
            protocol3(&["timestampNtz", "variantType"]),
            id(),
            "feature `variantType`",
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

/// A deletion vector of the rows `rows` in the form of the protocol, and how many they are: a list, runs or the
/// bits of each block of 65,536 rows, whichever `runs` says and is shorter.
fn vector(rows: &[u32], runs: bool) -> Vec<u8> {
    let mut blocks: Vec<(u16, Vec<u16>)> = Vec::new();
    for row in rows {
        let (key, low) = ((row >> 16) as u16, *row as u16);
        match blocks.last_mut().filter(|b| b.0 == key) {
            Some(b) => b.1.push(low),
            None => blocks.push((key, vec![low])),
        }
    }
    let mut out = Vec::new();
    let mut u32s = |v: &[u32]| v.iter().for_each(|v| out.extend(v.to_le_bytes()));
    // the mark of the form, one bucket, its key
    u32s(&[1_681_511_377, 1, 0, 0]);
    let n = blocks.len() as u32;
    if runs {
        u32s(&[12_347 | (n - 1) << 16]);
        out.extend(vec![0xff; blocks.len().div_ceil(8)]);
    } else {
        u32s(&[12_346, n]);
    }
    for (key, low) in &blocks {
        out.extend(key.to_le_bytes());
        out.extend((low.len() as u16).wrapping_sub(1).to_le_bytes());
    }
    if !runs || blocks.len() >= 4 {
        out.extend(vec![0; blocks.len() * 4]);
    }
    for (_, low) in &blocks {
        if runs {
            let mut spans: Vec<[u16; 2]> = Vec::new();
            for v in low {
                match spans
                    .last_mut()
                    .filter(|s| u32::from(s[0]) + u32::from(s[1]) + 1 == u32::from(*v))
                {
                    Some(s) => s[1] += 1,
                    None => spans.push([*v, 0]),
                }
            }
            out.extend((spans.len() as u16).to_le_bytes());
            spans.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
        } else if low.len() <= 4096 {
            low.iter().for_each(|v| out.extend(v.to_le_bytes()));
        } else {
            let mut bits = vec![0u8; 8192];
            low.iter().for_each(|v| bits[usize::from(*v) / 8] |= 1 << (v % 8));
            out.extend(bits);
        }
    }
    out
}

/// `bytes` in Z85.
fn z85(bytes: &[u8]) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.-:+=^!/*?&<>()[]{}@%$#";
    let mut out = String::new();
    for four in bytes.chunks(4) {
        let mut all = [0; 4];
        all[..four.len()].copy_from_slice(four);
        let n = u32::from_be_bytes(all);
        for power in [85u32.pow(4), 85u32.pow(3), 85 * 85, 85, 1] {
            out.push(char::from(digits[(n / power % 85) as usize]));
        }
    }
    out
}

/// `add` of a file with the rows of `vector` deleted, `n` of them.
fn add_without(path: &str, vector: J, n: usize) -> J {
    let mut add = add(path);
    add["add"]["deletionVector"] = vector;
    add["add"]["deletionVector"]["cardinality"] = json!(n);
    add
}

/// The rows a deletion vector names are left out, whatever file it is in; the rows of the other files stay.
#[test]
fn the_rows_of_a_deletion_vector_are_not_read() {
    let t = Delta::new();
    let ids: Vec<i64> = (0..200_000).collect();
    t.ids("a.parquet", &ids).ids("b.parquet", &[-1]);
    let protocol = protocol3(&["deletionVectors"]);
    t.commit(0, &[protocol, id(), add("a.parquet"), add("b.parquet")]);
    assert_eq!(t.load().unwrap().row_count(), 200_001);
    // few rows of the first block, most of the second, the ends of the third
    let few = [0u32, 7, 8, 9, 65_535];
    let most = (65_536u32..131_072).filter(|r| r % 3 != 0);
    let gone: Vec<u32> = few.into_iter().chain(most).chain([131_072, 199_999]).collect();
    let left: Vec<i64> = [-1]
        .into_iter()
        .chain(
            ids.iter()
                .copied()
                .filter(|i| !gone.contains(&(*i as u32)) || *i < 0),
        )
        .collect();
    for runs in [false, true] {
        let bytes = vector(&gone, runs);
        // in the log
        let inline = json!({"storageType": "i", "pathOrInlineDv": z85(&bytes), "sizeInBytes": bytes.len()});
        // in a file, after another one's
        let mut file = vec![1u8];
        for v in [&vector(&[1], false), &bytes] {
            file.extend((v.len() as u32).to_be_bytes());
            file.extend(v);
            file.extend(crc32fast::hash(v).to_be_bytes());
        }
        let offset = file.len() - bytes.len() - 8;
        let name = "x/deletion_vector_00000000-0000-0000-0000-000000000001.bin";
        t.write(name, &file);
        let at = format!("x{}", z85(&[&[0; 15][..], &[1]].concat()));
        let stored = json!({"storageType": "u", "pathOrInlineDv": at, "offset": offset,
            "sizeInBytes": bytes.len()});
        for vector in [inline, stored.clone()] {
            t.commit(
                1,
                &[
                    remove("a.parquet"),
                    add_without("a.parquet", vector.clone(), gone.len()),
                ],
            );
            assert_eq!(t.sorted_ids(), left, "{runs}");
            // the count it gives is compared
            let one_more = add_without("a.parquet", vector, gone.len() + 1);
            t.commit(1, &[remove("a.parquet"), one_more]);
            assert!(t.refusal().contains("deletion vector"));
        }
        // a byte of the file changed
        file[offset + 30] ^= 1;
        t.write(name, &file);
        t.commit(
            1,
            &[remove("a.parquet"), add_without("a.parquet", stored, gone.len())],
        );
        assert!(t.refusal().contains("deletion vector"));
    }
}

/// A file whose vector names a row it does not have, or one no reader can find, is an error; a file removed with
/// its vector is not in the way.
#[test]
fn a_deletion_vector_that_is_not_its_files_is_an_error() {
    let t = Delta::new();
    t.ids("a.parquet", &[1, 2, 3]).ids("b.parquet", &[4]);
    let bytes = vector(&[1], false);
    let inline =
        |bytes: &[u8]| json!({"storageType": "i", "pathOrInlineDv": z85(bytes), "sizeInBytes": bytes.len()});
    t.commit(
        0,
        &[
            protocol3(&["deletionVectors"]),
            id(),
            add_without("a.parquet", inline(&bytes), 1),
        ],
    );
    assert_eq!(t.sorted_ids(), [1, 3]);
    let anywhere = json!({"storageType": "p", "pathOrInlineDv": "s3://t/v.bin", "sizeInBytes": 4});
    let missing = json!({"storageType": "u", "pathOrInlineDv": z85(&[7; 16]), "sizeInBytes": 4});
    for (vector, why) in [
        (inline(&vector(&[3], false)), "is not the deletion vector"),
        (inline(b"abcd"), "is not the deletion vector"),
        (anywhere, "absolute path"),
        (missing, "not in its folder"),
        (
            json!({"storageType": "u", "pathOrInlineDv": "ab", "sizeInBytes": 4}),
            "a name",
        ),
        (
            json!({"storageType": "z", "pathOrInlineDv": "ab", "sizeInBytes": 4}),
            "stored as `z`",
        ),
    ] {
        let t = Delta::new();
        t.ids("a.parquet", &[1, 2, 3]);
        t.commit(
            0,
            &[
                protocol3(&["deletionVectors"]),
                id(),
                add_without("a.parquet", vector, 1),
            ],
        );
        let e = t.refusal();
        assert!(e.contains(why), "{why}: {e}");
    }
    let mut without = remove("a.parquet");
    without["remove"]["deletionVector"] = inline(&bytes);
    t.commit(1, &[without, add("b.parquet")]);
    assert_eq!(t.sorted_ids(), [4]);
}

/// A field of the schema numbered `id`, whose name in the files is `physical`.
fn numbered(name: &str, physical: &str, id: i32, ty: J) -> J {
    json!({"name": name, "type": ty, "nullable": true, "metadata":
        {"delta.columnMapping.id": id, "delta.columnMapping.physicalName": physical}})
}

fn structure(fields: &[J]) -> J {
    json!({"type": "struct", "fields": fields})
}

fn row(fields: Vec<(&str, N)>) -> N {
    N::Group(fields.into_iter().map(|(n, v)| (Arc::from(n), v)).collect())
}

fn int(i: i64) -> N {
    N::Value(P::Int(i))
}

/// By their numbers, whatever the names in the file: the fields of a struct too. The partition values keep the
/// physical names.
#[test]
fn columns_mapped_by_id_are_read_by_their_numbers() {
    let inner = [
        numbered("X", "x", 12, json!("long")),
        numbered("New", "n", 13, json!("long")),
    ];
    let columns = [
        numbered("Id", "col-1", 1, json!("long")),
        numbered("S", "col-2", 11, structure(&inner)),
        numbered("Later", "Id", 4, json!("long")),
        numbered("Area", "col-5", 5, json!("string")),
    ];
    let mode = json!({"delta.columnMapping.mode": "id"});
    let v2 = json!({"protocol": {"minReaderVersion": 2, "minWriterVersion": 5}});
    let file = |ids: bool| {
        let id = |f: Field, id: i32| if ids { f.numbered(id) } else { f };
        let x = id(Field::value("other", Kind::Int64), 12);
        let fields = [
            id(
                Field::group("Later", vec![id(Field::value("x", Kind::Int64), 99), x]),
                11,
            ),
            id(Field::value("Id", Kind::Int64), 1),
        ];
        let rows = [row(vec![
            ("Later", row(vec![("x", int(-1)), ("other", int(6))])),
            ("Id", int(5)),
        ])];
        to_bytes(&fields, &rows, Pages::default())
    };
    let t = Delta::new();
    t.write("a.parquet", file(true));
    let add = add_in("a.parquet", json!({"col-5": "north"}));
    t.commit(0, &[v2, configured(&columns, &["Area"], mode), add]);
    let m = "let r = DeltaLake.Table(Folder.Contents(PATH)){0} in #table({\"OK\"},
        {{r = [Id = 5, S = [X = 6, New = null], Later = null, Area = \"north\"]}})";
    let ok = t.eval(m, Limits::default()).unwrap();
    assert_eq!(values(&ok, "OK"), [CellValue::Bool(true)]);
    // a file without numbers is not read
    t.write("a.parquet", file(false));
    assert!(t.refusal().contains("have no number"));
}

/// Structs as records, arrays as lists, maps as lists of a key and a value; what the file lacks is null, and a
/// load leaves the columns out.
#[test]
fn nested_columns_are_records_and_lists() {
    let pair = json!({"type": "map", "keyType": "string", "valueType": "long", "valueContainsNull": true});
    let array = |of: J| json!({"type": "array", "elementType": of, "containsNull": true});
    let inner = structure(&[
        column("A", "short"),
        json!({"name": "L", "type": array(json!("string")),
        "metadata": {}}),
        column("Added", "date"),
    ]);
    let nested = |name: &str, ty: J| json!({"name": name, "type": ty, "nullable": true, "metadata": {}});
    let columns = [
        column("Id", "long"),
        nested("S", inner.clone()),
        nested("Rows", array(inner)),
        nested("M", pair),
        nested("None", array(json!("long"))),
    ];
    let fields = || vec![Field::value("A", Kind::Int64), Field::list("L")];
    let mut map = Field::map("M");
    if let Kind::Group(repeated) = &mut map.kind
        && let Kind::Group(pair) = &mut repeated[0].kind
    {
        pair[1].kind = Kind::Int64;
    }
    let file = [
        Field::value("Id", Kind::Int64),
        Field::group("S", fields()),
        Field::list_of("Rows", Field::group("element", fields())),
        map,
    ];
    let text = |t: &str| N::Value(P::Text(t.into()));
    let list = |items: Vec<N>| {
        let one = |v| row(vec![("element", v)]);
        row(vec![("list", N::List(items.into_iter().map(one).collect()))])
    };
    let s = |a: N, l: N| row(vec![("A", a), ("L", l)]);
    let m = row(vec![(
        "key_value",
        N::List(vec![row(vec![("key", text("k")), ("value", int(3))])]),
    )]);
    let rows = [
        row(vec![
            ("Id", int(1)),
            ("S", s(int(4), list(vec![text("a"), N::Null]))),
            (
                "Rows",
                list(vec![s(N::Null, list(vec![])), N::Null, s(int(9), N::Null)]),
            ),
            ("M", m),
        ]),
        row(vec![
            ("Id", int(2)),
            ("S", N::Null),
            ("Rows", N::Null),
            ("M", N::Null),
        ]),
        row(vec![
            ("Id", int(3)),
            ("S", N::Null),
            ("Rows", N::Null),
            ("M", N::Null),
        ]),
    ];
    let t = Delta::new();
    t.write("a.parquet", to_bytes(&file, &rows, Pages::default()));
    // the second row is deleted
    let gone = vector(&[1], false);
    let gone = json!({"storageType": "i", "pathOrInlineDv": z85(&gone), "sizeInBytes": gone.len()});
    t.commit(
        0,
        &[
            protocol3(&["deletionVectors"]),
            metadata(&columns, &[]),
            add_without("a.parquet", gone, 1),
        ],
    );
    let m = "let t = DeltaLake.Table(Folder.Contents(PATH)) in #table({\"OK\"}, {{Table.ToRecords(t) = {
        [Id = 1, S = [A = 4, L = {\"a\", null}, Added = null],
         Rows = {[A = null, L = {}, Added = null], null, [A = 9, L = null, Added = null]},
         M = {[key = \"k\", value = 3]}, None = null],
        [Id = 3, S = null, Rows = null, M = null, None = null]}}})";
    let ok = t.eval(m, Limits::default()).unwrap();
    assert_eq!(values(&ok, "OK"), [CellValue::Bool(true)]);
    let loaded = t.load().unwrap();
    let names: Vec<&str> = loaded.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Id"]);
    // a value out of its type's range, inside too
    let far = [row(vec![("Id", int(1)), ("S", s(int(70_000), N::Null))])];
    t.write("a.parquet", to_bytes(&file, &far, Pages::default()));
    t.commit(0, &[protocol(), metadata(&columns, &[]), add("a.parquet")]);
    let e = t.refusal();
    assert!(e.contains("out of the range"), "{e}");
}

/// A file written before a column was given a wider type is read as the wider one; without the feature, or for
/// another change, it is refused.
#[test]
fn a_file_of_a_narrower_type_is_widened() {
    let columns = |ty: [&str; 5]| -> Vec<J> {
        let names = ["Whole", "Real", "Exact", "At", "Day"];
        names.iter().zip(ty).map(|(n, ty)| column(n, ty)).collect()
    };
    let old = File::new()
        .column(C::int32("Whole", vec![Some(7), None]))
        .column(C::int32("Real", vec![Some(-3), None]))
        .column(C::int64("Exact", vec![Some(9_007_199_254_740_993), None]))
        .column(C::int32("At", vec![Some(1), None]).logical(Logical::Date))
        .to_bytes();
    let wide = [
        "long",
        "double",
        "decimal(22,2)",
        "timestamp_ntz",
        "timestamp_ntz",
    ];
    let t = Delta::new();
    t.write("a.parquet", &old);
    let features = protocol3(&["typeWidening", "timestampNtz"]);
    let day = add_in("a.parquet", json!({"Day": "2026-01-05"}));
    t.commit(
        0,
        &[features.clone(), metadata(&columns(wide), &["Day"]), day.clone()],
    );
    let m = "let t = DeltaLake.Table(Folder.Contents(PATH)) in #table({\"OK\"}, {{
        Text.From(t{0}[Exact]) = \"9007199254740993\" and t{0}[Whole] = 7 and t{0}[Real] = -3
        and t{0}[At] = #datetime(1970, 1, 2, 0, 0, 0) and t{0}[Day] = #datetime(2026, 1, 5, 0, 0, 0)
        and t{1}[Real] = null and t{1}[At] = null and Table.Schema(t)[Kind] =
            {\"number\", \"number\", \"number\", \"datetime\", \"datetime\"}}})";
    let ok = t.eval(m, Limits::default()).unwrap();
    assert_eq!(values(&ok, "OK"), [CellValue::Bool(true)]);
    let not = protocol3(&["timestampNtz"]);
    t.commit(0, &[not, metadata(&columns(wide), &["Day"]), day.clone()]);
    assert!(t.refusal().contains("another type"));
    // a narrower type than the file's, and a change the protocol does not list
    let narrow = ["long", "float", "decimal(22,2)", "timestamp_ntz", "date"];
    t.commit(
        0,
        &[
            features.clone(),
            metadata(&columns(narrow), &["Day"]),
            day.clone(),
        ],
    );
    assert!(t.refusal().contains("another type"));
    let mut changed = columns(wide);
    let change = |from: &str, to: &str| json!({"delta.typeChanges": [{"fromType": from, "toType": to}]});
    changed[0]["metadata"] = change("integer", "long");
    t.commit(0, &[features.clone(), metadata(&changed, &["Day"]), day.clone()]);
    assert_eq!(t.load().unwrap().row_count(), 2);
    changed[0]["metadata"] = change("long", "string");
    t.commit(0, &[features, metadata(&changed, &["Day"]), day]);
    assert!(t.refusal().contains("changed from the type `long` to `string`"));
}

/// A table of twelve files by area and month, with statistics, some rows null and one file with rows deleted.
fn sales() -> Delta {
    let t = Delta::new();
    let columns = [
        column("Area", "string"),
        column("Month", "date"),
        column("Id", "long"),
        column("Amount", "double"),
        column("At", "timestamp_ntz"),
        column("Note", "string"),
    ];
    let mut actions = vec![
        protocol3(&["deletionVectors", "timestampNtz"]),
        metadata(&columns, &["Area", "Month"]),
    ];
    let micros = Logical::Timestamp {
        utc: false,
        unit: Unit::Micros,
    };
    for f in 0..12i64 {
        let ids: Vec<i64> = (0..20).map(|i| f * 20 + i).collect();
        let day = 86_400_000_000i64;
        let file = File::new()
            .group_rows(9)
            .column(C::int64("Id", ids.iter().map(|i| Some(*i)).collect()))
            .column(C::double(
                "Amount",
                ids.iter()
                    .map(|i| (f != 5 && i % 4 != 1).then_some(*i as f64 / 8.0))
                    .collect(),
            ))
            .column(C::int64("At", ids.iter().map(|i| Some(i * day + 1_500)).collect()).logical(micros))
            .column(C::text(
                "Note",
                ids.iter()
                    .map(|i| Some(["a", "b", "zz"][*i as usize % 3]))
                    .collect(),
            ));
        let path = format!("f{f}.parquet");
        t.write(&path, file.to_bytes());
        let area = [Some("north"), Some("south"), None][f as usize % 3];
        let mut add = add_in(
            &path,
            json!({"Area": area, "Month": format!("2026-{:02}-01", f / 3 + 1)}),
        );
        let (first, last) = (f * 20, f * 20 + 19);
        let at = |i: i64| format!("1970-{:02}-{:02}T00:00:00.001", 1 + i / 31, 1 + i % 31);
        let stats = json!({"numRecords": 20,
            "minValues": {"Id": first, "Amount": if f == 5 { J::Null } else { json!(first as f64 / 8.0) },
                "At": if f == 0 { at(0) } else { "1970-01-01T00:00:00.000".into() }, "Note": "a"},
            "maxValues": {"Id": last, "Amount": if f == 5 { J::Null } else { json!(last as f64 / 8.0) },
                "At": if f == 0 { at(19) } else { "1971-01-01T00:00:00.000".into() }, "Note": "z"},
            "nullCount": {"Id": 0, "Amount": if f == 5 { 20 } else { 5 }, "At": 0, "Note": 0}});
        // a file of no statistics
        add["add"]["stats"] = if f == 7 { J::Null } else { json!(stats.to_string()) };
        add["add"]["size"] = json!(1000);
        if f == 4 {
            let gone = vector(&[0, 1, 2, 19], false);
            add["add"]["deletionVector"] = json!({"storageType": "i", "pathOrInlineDv": z85(&gone),
                "sizeInBytes": gone.len(), "cardinality": 4});
        }
        actions.push(add);
    }
    t.commit(0, &actions);
    t
}

/// A filter reads the data files that may have its rows, by their partition and their statistics, and no other: the
/// others can be gone. The rows are those of the whole table filtered.
#[test]
fn a_filter_reads_the_files_that_may_have_its_rows() {
    use super::tests_columns::pieces::compared;
    let t = sales();
    let opts = SourceOptions {
        file_roots: vec![t.dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let path = t.dir.join("t").to_str().unwrap().replace('"', "\"\"");
    let query = |steps: &str| {
        format!("let South = \"south\", T = DeltaLake.Table(Folder.Contents(\"{path}\")) in\n  {steps}")
    };
    for (steps, read) in [
        ("Table.SelectRows(T, each [Area] = \"north\")", vec![0, 3, 6, 9]),
        (
            "Table.SelectRows(T, each South = [Area] and [Id] > 100)",
            vec![7, 10],
        ),
        (
            "Table.SelectRows(T, each [Area] = null and [Month] >= #date(2026, 3, 1))",
            vec![8, 11],
        ),
        (
            "Table.SelectRows(T, each Date.Month([Month]) = 2 or [Area] = null)",
            vec![2, 3, 4, 5, 8, 11],
        ),
        (
            "Table.SelectRows(T, each List.Contains({\"south\"}, [Area]))",
            vec![1, 4, 7, 10],
        ),
        // (the seventh file says nothing of its values)
        ("Table.SelectRows(T, each [Id] = 45)", vec![2, 7]),
        (
            "Table.SelectRows(T, each [Id] < 20 or 219 < [Id])",
            vec![0, 7, 11],
        ),
        (
            "Table.SelectRows(T, each [Id] <= 20 and [Id] <> null)",
            vec![0, 1, 7],
        ),
        (
            "Table.SelectRows(T, each [Amount] >= 0)",
            vec![0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11],
        ),
        (
            "Table.SelectRows(T, each [Amount] <> null)",
            vec![0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 11],
        ),
        ("Table.SelectRows(T, each [Id] = null)", vec![7]),
        (
            "Table.SelectRows(T, each [At] > #datetime(1970, 2, 15, 0, 0, 0))",
            (1..12).collect(),
        ),
        // a moment cut at the millisecond
        (
            "Table.SelectRows(T, each [At] >= #datetime(1970, 1, 20, 0, 0, 0.0015))",
            (0..12).collect(),
        ),
        // texts are cut too; a condition that may raise is evaluated for every row it is for
        ("Table.SelectRows(T, each [Note] = \"zz\")", (0..12).collect()),
        (
            "Table.SelectRows(T, each Text.Length([Note]) > 1 and [Area] = \"north\")",
            (0..12).collect(),
        ),
        (
            "Table.SelectRows(T, each [Area] = \"north\" and Text.Length([Note]) > 1)",
            vec![0, 3, 6, 9],
        ),
        // through other steps, whose columns are others
        (
            "Table.SelectRows(Table.SelectColumns(Table.AddColumn(T, \"X\", each [Id] * 2), {\"X\", \"Area\"}), \
             each [Area] = \"south\" and [X] > 0)",
            vec![1, 4, 7, 10],
        ),
        (
            "Table.SelectRows(Table.SelectRows(T, each [Id] >= 200), each [Area] = \"south\")",
            vec![7, 10],
        ),
        (
            "Table.SelectRows(Table.RenameColumns(T, {{\"Note\", \"Id\"}, {\"Id\", \"Note\"}}), each [Note] > 230)",
            (0..12).collect(),
        ),
        (
            "Table.Group(Table.SelectRows(T, each [Area] = \"north\"), {\"Month\"}, {{\"N\", each List.Sum([Id])}})",
            vec![0, 3, 6, 9],
        ),
        (
            "Table.SelectRows(Table.AddIndexColumn(T, \"N\"), each [Area] = \"north\")",
            (0..12).collect(),
        ),
        ("Table.RemoveColumns(T, {\"Note\", \"Id\"})", (0..12).collect()),
        ("Table.SelectRows(T, each [Area] = \"west\")", vec![]),
    ] {
        let query = query(steps);
        match compared(&query, &opts) {
            Ok(Some((_, true))) => {}
            other => panic!("{steps}: {other:?}"),
        }
        let files: Vec<usize> = read;
        let gone = |f: &usize| t.dir.join(format!("t/f{f}.parquet"));
        let load = || {
            let mut rows = 0;
            let mut sink = |c: crate::Chunk| {
                rows += c.row_count();
                Ok(())
            };
            super::load_m_chunks(&query, &opts, &mut sink).map(|_| ())
        };
        let others: Vec<usize> = (0..12).filter(|f| !files.contains(f)).collect();
        let kept: Vec<Vec<u8>> = others.iter().map(|f| std::fs::read(gone(f)).unwrap()).collect();
        others
            .iter()
            .for_each(|f| std::fs::write(gone(f), b"no").unwrap());
        assert!(load().is_ok(), "{steps}: {:?}", load());
        for (f, bytes) in others.iter().zip(kept) {
            std::fs::write(gone(f), bytes).unwrap();
        }
        // each of those said to be read is
        for f in &files {
            let bytes = std::fs::read(gone(f)).unwrap();
            std::fs::write(gone(f), b"no").unwrap();
            assert!(load().is_err(), "{steps}: file {f} is not read");
            std::fs::write(gone(f), bytes).unwrap();
        }
    }
    // the first rows: the first files
    std::fs::write(t.dir.join("t/f3.parquet"), b"no").unwrap();
    let first = |n| {
        t.eval(
            &format!("Table.FirstN(DeltaLake.Table(Folder.Contents(PATH)), {n})"),
            Limits::default(),
        )
    };
    assert_eq!(first(45).unwrap().row_count(), 45);
    assert!(first(65).is_err());
}

/// Whether the fast path loads `query`, every row of it.
fn is_fast(query: &str, opts: &SourceOptions) -> bool {
    let (query, opts) = (query.to_string(), opts.clone());
    super::on_eval_thread(move || {
        let (main, shared) = super::parsed(&query, &opts)?;
        let mut interp = super::eval::Interp::new(&opts, shared);
        let mut rows = 0;
        let mut sink = |c: crate::Chunk, _: &[usize]| {
            rows += c.row_count();
            Ok(())
        };
        let made = super::fastdelta::try_load_into(&main, &mut interp, &opts, Some(&mut sink), true);
        Ok(made.is_some_and(|made| made.unwrap().1 == rows))
    })
    .unwrap()
}

/// A load whose steps only choose, name and type columns goes file by file through the fast path, partition columns
/// and columns a file lacks too: the values are the evaluator's.
#[test]
fn a_load_goes_file_by_file_through_the_fast_path() {
    use super::tests_columns::pieces::compared;
    let t = Delta::new();
    let columns = [
        mapped("Area", "p", "string"),
        mapped("Id", "i", "long"),
        mapped("Amount", "a", "double"),
        mapped("Day", "d", "date"),
        mapped("Later", "l", "string"),
        mapped("Rank", "r", "integer"),
    ];
    let mode = json!({"delta.columnMapping.mode": "name"});
    let v2 = json!({"protocol": {"minReaderVersion": 2, "minWriterVersion": 5}});
    let mut actions = vec![v2, configured(&columns, &["Area", "Rank"], mode)];
    // small files among larger ones, an empty one, one without `Later`
    for (f, rows) in [3i64, 400, 5, 0, 7, 9, 300, 4].into_iter().enumerate() {
        let of = |from: i64| (0..rows).map(move |i| f as i64 * 1000 + i + from);
        let texts: Vec<String> = of(0).map(|i| format!("text {}", i % 50)).collect();
        let mut file = File::new()
            .group_rows(130)
            .page_rows(40)
            .column(C::double(
                "a",
                of(0).map(|i| (i % 7 != 2).then_some(i as f64 / 4.0)).collect(),
            ))
            .column(C::int64("i", of(0).map(Some).collect()))
            .column(
                C::int32("d", of(0).map(|i| Some(19_000 + i as i32 % 90)).collect()).logical(Logical::Date),
            );
        if f != 2 {
            file = file.column(C::text("l", texts.iter().map(|t| Some(t.as_str())).collect()));
        }
        let path = format!("f{f}.parquet");
        t.write(&path, file.to_bytes());
        let area = ["12", "x", ""][f % 3];
        actions.push(add_in(&path, json!({"p": area, "r": f.to_string()})));
    }
    t.commit(0, &actions);
    let opts = SourceOptions {
        file_roots: vec![t.dir.to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let path = t.dir.join("t").to_str().unwrap().replace('"', "\"\"");
    for (steps, fast) in [
        ("T", true),
        ("Table.SelectColumns(T, {\"Rank\", \"Id\"})", true),
        // (the error of a text that is no number, in every row of its file)
        (
            "Table.TransformColumnTypes(Table.RenameColumns(T, {{\"Area\", \"Id\"}, {\"Id\", \"Area\"}}), \
             {{\"Id\", Int64.Type}, {\"Area\", type text}, {\"Rank\", type number}})",
            true,
        ),
        ("Table.RemoveColumns(T, {\"Later\", \"Amount\"})", true),
        // no column of the files, or another step
        ("Table.SelectColumns(T, {\"Area\"})", false),
        ("Table.Distinct(T, {\"Day\"})", false),
    ] {
        let query = format!("let T = DeltaLake.Table(Folder.Contents(\"{path}\")) in\n  {steps}");
        assert_eq!(is_fast(&query, &opts), fast, "{steps}");
        assert!(
            matches!(compared(&query, &opts), Ok(Some((_, true)))),
            "{steps}: {:?}",
            compared(&query, &opts)
        );
    }
    // rows deleted, a type that is not the table's
    let t = sales();
    let path = t.dir.join("t").to_str().unwrap().replace('"', "\"\"");
    let opts = SourceOptions {
        file_roots: vec![t.dir.to_path_buf()],
        ..SourceOptions::default()
    };
    assert!(!is_fast(
        &format!("DeltaLake.Table(Folder.Contents(\"{path}\"))"),
        &opts
    ));
}

// ---------------------------------------------------------------------------
// Checkpoints.

fn checkpoint_fields() -> Vec<Field> {
    let text = |name| Field::value(name, Kind::Text);
    let whole = |name| Field::value(name, Kind::Int64);
    let vector = vec![
        text("storageType"),
        text("pathOrInlineDv"),
        whole("sizeInBytes"),
        whole("cardinality"),
    ];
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
    t.ids("a.parquet", &[1, 2]);
    let bytes = vector(&[0], true);
    let gone = json!({"storageType": "i", "pathOrInlineDv": z85(&bytes), "sizeInBytes": bytes.len()});
    let with = add_without("a.parquet", gone, 1);
    t.write(path, checkpoint(&[features, id(), with]));
    assert_eq!(t.sorted_ids(), [2]);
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

//! Stable-Rust fuzz smoke tests of the engine's own file readers (M11.36): `.vpax`, `.pbids`,
//! M text, `.pqt`, the CDM `model.json` and a Dataflow's `queryMetadata.json` with its
//! `mashup.pq` (`bicraft_engine::readers`), and the `import_readers` cargo-fuzz target's
//! framing (docs/dev/checks.md, "The smoke tests"). Seeds are the synthetic fixtures under
//! `tests/fixtures/import-sources/` and ZIPs built here. Also the `zip_extract` target: an
//! uploaded archive as `bicraft-cli serve` extracts it (the extractor under small caps, every
//! name through the workspace sandbox), `redact_files` (`file.redact` on damaged
//! files) and `macro_files` (a macro played and undone).

#[path = "../../../testsupport/asked_model.rs"]
mod asked_model;
#[path = "../../../testsupport/macro_files.rs"]
mod macro_files;
#[path = "../../../testsupport/redact_files.rs"]
mod redact_files;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use bicraft_engine::Session;
use bicraft_engine::readers::{Kind, read_bytes, read_manifest_bytes};
use serde_json::{Value, json};

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine"))
        .join("tests/fixtures/import-sources")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut pkg = bicraft_opc::Package::default();
    for (n, d) in parts {
        pkg.put(n, d.to_vec(), false);
    }
    pkg.to_bytes().unwrap()
}

fn vpax_seed() -> Vec<u8> {
    let dax = br#"{"$id":"1","ModelName":"M","Tables":{"$id":"2","$values":[{"$id":"3","TableName":"T","RowsCount":2,"Columns":{"$id":"4","$values":[{"$id":"5","ColumnName":"A","DataType":"Int64","TotalSize":10},{"$id":"6","ColumnName":"B","DataType":"String"}]},"Measures":{"$id":"7","$values":[{"$id":"8","MeasureName":"N","MeasureExpression":"COUNTROWS(T)"}]}}]},"Relationships":{"$id":"9","$values":[{"$id":"10","FromColumn":{"$ref":"5"},"ToColumn":{"$ref":"6"}}]}}"#;
    zip(&[("DaxModel.json", dax)])
}

fn pqt_seed() -> Vec<u8> {
    zip(&[
        ("MashupDocument.pq", &fixture("queries.pq")),
        (
            "MashupMetadata.json",
            br#"{"queriesMetadata":{"Customers":{"loadEnabled":true}}}"#,
        ),
    ])
}

const PBIDS: &str = r#"{"version": "0.1", "connections": [
  {"details": {"protocol": "powerbi-dataflows", "address": {"workspace": "w", "dataflow": "d", "entity": "e",},},},
  {"details": {"protocol": "azure-blobs", "address": {"account": "a", "domain": "b.example", "container": "c"}}, "options": {"x": 1}, "mode": null},
  {"details": {"protocol": "sap-bw-olap", "address": {"server": "s", "systemNumber": "0", "clientId": "1"}}}]}"#;
const CDM: &str = r#"{"name": "M", "culture": "fr-FR", "annotations": [{"name": "a", "value": "b"}],
  "referenceModels": [{"id": "r ", "location": "https://x.example/model.json"}],
  "entities": [{"$type": "LocalEntity", "name": "E", "attributes": [{"name": "I", "dataType": "int64"}, {"name": "D", "dataType": "date"}],
    "partitions": [{"location": "https://x.example/1.csv", "fileFormatSettings": {"columnHeaders": true, "delimiter": ";", "quoteStyle": "QuoteStyle.None"}},
      {"location": "https://x.example/2.csv"}]}, {"$type": "ReferenceEntity", "name": "R", "source": "S", "modelId": "r"}],
  "relationships": [{"fromAttribute": {"entityName": "E", "attributeName": "I"}, "toAttribute": {"entityName": "E", "attributeName": "D"}}],
  "pbi:mashup": {"document": "section S; shared E = 1;", "queryGroups": [{"id": "1", "name": "G", "parentId": "1"}],
    "queriesMetadata": {"E": {"queryGroupId": "1"}}}}"#;
const MANIFEST: &str = r#"{"manifestName": "M", "entities": [
  {"entityName": "E", "entityPath": "local:/E/E.cdm.json/E", "dataPartitions": [{"location": "E/1.csv",
    "exhibitsTraits": [{"traitReference": "is.partition.format.CSV", "arguments": [{"name": "columnHeaders", "value": "true"}]}]},
    {"location": "E/2.parquet", "exhibitsTraits": ["is.partition.format.parquet"]}]},
  {"entityName": "R", "entityPath": "o/N.manifest.cdm.json/R"}],
  "relationships": [{"fromEntity": "E/E.cdm.json/E", "fromEntityAttribute": "I", "toEntity": "E", "toEntityAttribute": "D"}]}"#;
const SCHEMA: &str = r#"{"definitions": [{"entityName": "E", "hasAttributes": [{"name": "I", "dataFormat": "Int64"},
  {"attributeGroupReference": {"members": ["D", {"name": "B", "dataType": "boolean"}]}}, {"name": "X", "entity": {}}]}]}"#;
const SETTINGS: &str = r#"{"name": "F", "fastCombine": true, "queryGroups": [{"id": "1", "name": "A", "parentId": "2"}, {"id": "2", "name": "B", "parentId": "1"}],
  "queriesMetadata": {"A": {"queryName": "A", "queryGroupId": "1", "isHidden": true}}, "connections": [{"kind": "K"}]}"#;
const ATTRIBUTES: &str =
    "[Staging = [Kind = \"x\"]] section S; [Description = \"d\"] shared A = 1; [X] B = (x) => x;";

fn template_seed() -> Vec<u8> {
    zip(&[
        ("Metadata.json", br#"{"Name": "T", "Description": "D"}"#),
        ("MashupDocument.pq", ATTRIBUTES.as_bytes()),
        ("MashupMetadata.json", SETTINGS.as_bytes()),
        ("Other.bin", b"x"),
    ])
}

/// Every reader on one input (the framing of the `import_readers` cargo-fuzz target: the
/// first frame picks the reader, the last one is a Dataflow's M document or a CDM manifest's schema
/// documents).
fn exercise(data: &[u8]) {
    let f = smoke::frames(data, 3);
    let (pick, body, doc) = (f[0], f[1], f[2]);
    let kind = match pick.first().copied().unwrap_or(0) % 7 {
        0 => Kind::Vpax,
        1 => Kind::Pbids,
        2 => Kind::M,
        3 => Kind::Pqt,
        4 | 6 => Kind::Cdm,
        _ => Kind::Dataflow,
    };
    let read = if pick.first().is_some_and(|p| p % 7 == 6) {
        read_manifest_bytes("fuzz", body, doc)
    } else {
        read_bytes(kind, "fuzz", body, Some(doc))
    };
    if let Ok(imp) = read {
        // what is read is a model the TMSL writer and reader accept
        let text = bicraft_tmsl::write(&imp.model);
        assert!(
            bicraft_tmsl::read(&text).is_ok(),
            "{kind:?}: the model does not round-trip"
        );
    }
}

#[test]
fn import_readers() {
    let pick = |k: u8, body: &[u8], doc: &[u8]| smoke::frame(&[&[k], body, doc]);
    let mashup = fixture("dataflow/mashup.pq");
    let seeds = vec![
        pick(0, &vpax_seed(), b""),
        pick(1, &fixture("sales.pbids"), b""),
        pick(2, &fixture("queries.pq"), b""),
        pick(2, &fixture("single.m"), b""),
        pick(3, &pqt_seed(), b""),
        pick(4, &fixture("model.json"), b""),
        pick(5, &fixture("dataflow/queryMetadata.json"), &mashup),
        // G103: the fields and forms the public descriptions add
        pick(1, PBIDS.as_bytes(), b""),
        pick(3, &template_seed(), b""),
        pick(4, CDM.as_bytes(), b""),
        pick(5, SETTINGS.as_bytes(), ATTRIBUTES.as_bytes()),
        pick(6, MANIFEST.as_bytes(), SCHEMA.as_bytes()),
    ];
    smoke::run("import_readers", &seeds, smoke::JSON_DICT, 3000, exercise);
}

/// `file.redact` on a damaged model.bim, template (its settings, its `DataMashup`, a page) and
/// project: the `redact_files` cargo-fuzz target, on pieces of files BIcraft writes.
#[test]
fn redact_files() {
    let dir = tempdir::TempDir::new("engine-fuzz-redact");
    let seeds: Vec<Vec<u8>> = redact_files::seeds(&dir)
        .iter()
        .map(|(pick, body)| smoke::frame(&[&[*pick], body]))
        .collect();
    smoke::run("redact_files", &seeds, smoke::JSON_DICT, 1500, |data| {
        let f = smoke::frames(data, 2);
        redact_files::exercise(f[0].first().copied().unwrap_or(0), f[1], &dir);
    });
}

/// A macro is somebody's file: damaged, it is refused or played whole, and undone whole (the
/// `macro_files` cargo-fuzz target).
#[test]
fn macro_files() {
    let s = std::cell::RefCell::new(macro_files::report());
    smoke::run(
        "macro_files",
        &macro_files::seeds(),
        smoke::JSON_DICT,
        1500,
        |data| {
            macro_files::exercise(data, &mut s.borrow_mut());
        },
    );
}

/// The caps of a fuzzed extraction: small, but an entry can pass 1 MiB (the expansion check).
const ZIP_LIMITS: bicraft_opc::ZipLimits = bicraft_opc::ZipLimits {
    max_entries: 1000,
    max_entry_bytes: 4 << 20,
    max_total_bytes: 8 << 20,
    max_ratio: 1000,
};

/// An uploaded archive as `bicraft-cli serve` extracts it (shared logic with the `zip_extract`
/// cargo-fuzz target): every entry read to its end, every name plain, relative and resolved by
/// the workspace sandbox inside `root`.
fn extract(data: &[u8], root: &bicraft_engine::ServerConfig) {
    let _ = bicraft_opc::for_each_zip_entry(std::io::Cursor::new(data), &ZIP_LIMITS, |entry, r| {
        let name = entry.name.as_str();
        assert!(
            !name.is_empty() && !name.starts_with(['/', '\\']) && !name.contains('\0'),
            "{name:?}"
        );
        assert!(
            name.split(['/', '\\'])
                .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(':')),
            "{name:?}"
        );
        if let Ok(p) = root.resolve(name) {
            assert!(p.starts_with(root.root()), "{name:?} resolved to {}", p.display());
        }
        std::io::copy(r, &mut std::io::sink()).map_err(|e| e.to_string())?;
        Ok(())
    });
}

/// A damaged archive whose zip64 end record declares `count` entries (more than [`ZIP_LIMITS`]
/// allows): the zip crate would reserve room for them all before reading one.
fn zip64_declaring(count: u64) -> Vec<u8> {
    let mut z = vec![0u8; 64];
    let cd = z.len() as u64;
    z.extend_from_slice(b"PK\x01\x02");
    z.resize(z.len() + 42 + 46 * count as usize, 0);
    let eocd64 = z.len() as u64;
    z.extend_from_slice(b"PK\x06\x06");
    z.extend_from_slice(&44u64.to_le_bytes());
    z.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    z.extend_from_slice(&count.to_le_bytes());
    z.extend_from_slice(&count.to_le_bytes());
    z.extend_from_slice(&(eocd64 - cd).to_le_bytes());
    z.extend_from_slice(&cd.to_le_bytes());
    z.extend_from_slice(b"PK\x06\x07");
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&eocd64.to_le_bytes());
    z.extend_from_slice(&1u32.to_le_bytes());
    z.extend_from_slice(b"PK\x05\x06");
    z.extend_from_slice(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    z.extend_from_slice(&[0xff; 8]);
    z.extend_from_slice(&[0, 0]);
    z
}

#[test]
fn zip_extract() {
    let dir = tempdir::TempDir::new("fuzz-smoke-zip");
    let root = bicraft_engine::ServerConfig::new(&dir).unwrap();
    let big: Vec<u8> = vec![b'x'; (1 << 20) + 4096];
    let seeds = vec![
        zip(&[
            ("Sales.pbip", b"{\"version\":\"1.0\"}"),
            ("Sales.Report/definition.pbir", b"{}"),
            ("Sales.SemanticModel/definition/tables/T.tmdl", b"table T\n"),
        ]),
        zip(&[("big.bin", &big)]),
        zip(&[("a/b/c.json", b"[]"), ("A/B/d.json", b"[]")]),
        zip(&[]),
        zip64_declaring(2000),
    ];
    let dict: &[&[u8]] = &[
        b"PK\x03\x04",
        b"PK\x01\x02",
        b"PK\x05\x06",
        b"PK\x06\x06",
        b"PK\x06\x07",
        b"../",
        b"/",
        b"\\",
        b"C:",
        b"\0",
        b"\xff\xff\xff\xff",
    ];
    smoke::run("zip_extract", &seeds, dict, 3000, |data| extract(data, &root));
}

/// A PBIX of two small tables, with every storage encoding a small import has.
fn sample_pbix() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let dir = tempdir::TempDir::new("engine-fuzz-sample");
        let mut s = Session::new();
        let rows: String = (0..200)
            .map(|i| format!("{},R{},{}.5,2026-01-{:02}\n", i % 7, i % 13, i * 3, i % 28 + 1))
            .collect();
        for (id, p) in [
            ("model.new", json!({"name": "Fuzz"})),
            (
                "table.import",
                json!({"name": "Sales", "csv": format!("Key,Region,Amount,Date\n{rows}")}),
            ),
            (
                "table.import",
                json!({"name": "Product", "csv": "Key,Name\n0,Zero\n1,One\n2,Two\n"}),
            ),
            (
                "relationship.add",
                json!({"from": "Sales[Key]", "to": "Product[Key]"}),
            ),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
            ),
            ("report.new", json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let path = dir.join("fuzz.pbix");
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        std::fs::read(path).unwrap()
    })
}

/// The files of the sample's backup, uncompressed.
fn sample_backup() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let pkg = bicraft_opc::Package::read_bytes(sample_pbix()).unwrap();
        bicraft_xpress9::decompress_datamodel(&pkg.require("DataModel").unwrap().data, 1 << 28).unwrap()
    })
}

/// A PBIX whose backup is well formed but holds one damaged file (`metadata.sqlitedb`, a
/// segment, a dictionary, an index…): opened, read, queried, measured. The first frame is the
/// file's place in the backup, the second its bytes. Mirrors the `model_files` cargo-fuzz target.
fn model_files_exercise(dir: &tempdir::TempDir, data: &[u8]) {
    let f = smoke::frames(data, 2);
    let abf = bicraft_abf::Abf::parse(sample_backup()).unwrap();
    let pick = f[0].iter().take(2).fold(0usize, |a, b| a << 8 | usize::from(*b)) % abf.files().len();
    let mut w = abf.to_writer().unwrap();
    if w.replace(&abf.files()[pick].path, f[1].to_vec()).is_err() {
        return;
    }
    let Ok(bytes) = w.finish() else { return };
    let mut pkg = bicraft_opc::Package::read_bytes(sample_pbix()).unwrap();
    pkg.put("DataModel", bytes, true);
    let path = dir.join("fuzz.pbix");
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();
    let mut s = Session::new();
    if s.execute("file.open", &json!({"path": path})).is_err() {
        return;
    }
    for (id, p) in [
        (
            "table.rows",
            json!({"table": "Sales", "sort": {"column": "Region"}, "limit": 50}),
        ),
        (
            "dax.evaluate",
            json!({"query": "EVALUATE SUMMARIZECOLUMNS(Product[Name], Sales[Region], \"t\", [Total])", "timeout_ms": 2000}),
        ),
        ("model.storage_stats", json!({"segments": true})),
        ("model.validate", json!({})),
    ] {
        no_panic(id, s.execute(id, &p));
    }
}

/// `Session::execute` turns a panic into this error, so it must never come back.
fn no_panic(id: &str, r: Result<Value, String>) {
    if let Err(e) = r
        && e.starts_with("internal error")
    {
        panic!("{id}: {e}");
    }
}

#[test]
fn model_files() {
    let dir = tempdir::TempDir::new("engine-fuzz-model-files");
    let abf = bicraft_abf::Abf::parse(sample_backup()).unwrap();
    let seeds: Vec<Vec<u8>> = abf
        .files()
        .iter()
        .enumerate()
        .filter(|(_, f)| f.size < 1 << 17)
        .map(|(i, f)| smoke::frame(&[&(i as u16).to_be_bytes(), abf.data(f).unwrap()]))
        .collect();
    smoke::run("model_files", &seeds, &[], 600, |d| model_files_exercise(&dir, d));
}

/// DAX of any kind asked of a small model with what breaks assumptions. Mirrors the `dax_answers` cargo-fuzz target.
#[test]
fn dax_answers() {
    let seeds: Vec<Vec<u8>> = asked_model::QUESTIONS
        .iter()
        .map(|q| q.as_bytes().to_vec())
        .collect();
    let s = std::cell::RefCell::new(asked_model::model());
    for q in asked_model::QUESTIONS {
        let r = s.borrow_mut().execute("dax.evaluate", &json!({"query": q}));
        // (the item applied within itself, and the function given the least whole number, may say so)
        assert!(!r.as_ref().is_err_and(|e| e.contains("not valid")), "{q}: {r:?}");
    }
    smoke::run("dax_answers", &seeds, asked_model::DICT, 3_000, |d| {
        asked_model::ask(&mut s.borrow_mut(), d)
    });
}

/// The texts and files a person brings to an open report, by the first frame's kind: each given
/// to the command that reads it. Mirrors the `session_texts` cargo-fuzz target.
fn session_texts_exercise(dir: &tempdir::TempDir, data: &[u8]) {
    let f = smoke::frames(data, 2);
    let text = String::from_utf8_lossy(f[1]).into_owned();
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Fuzz"})).unwrap();
    s.execute("table.import", &json!({"name": "T", "csv": "A,B\n1,x\n"}))
        .unwrap();
    s.execute("report.new", &json!({})).unwrap();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let file = |ext: &str| {
        let p = dir.join(format!("fuzz.{ext}"));
        std::fs::write(&p, f[1]).unwrap();
        p
    };
    let (id, params) = match f[0].first().copied().unwrap_or(0) % 9 {
        0 => match serde_json::from_str::<Value>(&text) {
            Ok(clip) => ("visual.paste", json!({"page": page, "clip": clip})),
            Err(_) => return,
        },
        1 => {
            let v = s
                .execute(
                    "visual.add",
                    &json!({"page": page, "visual_type": "shapeMap", "x": 0, "y": 0, "width": 300, "height": 200}),
                )
                .unwrap();
            let name = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
            drop(v);
            (
                "shape_map.set_map",
                json!({"page": page, "visual": name, "data": text}),
            )
        }
        2 => ("theme.import", json!({"path": file("json"), "force": true})),
        3 if text.len().is_multiple_of(2) => ("identity.import", json!({"path": file("json")})),
        3 => ("translations.import", json!({"path": file("csv")})),
        4 => ("project.test", json!({"tests": file("yaml")})),
        5 => ("tmdl.apply", json!({"script": text, "force": true})),
        6 => ("dax.apply_define", json!({"query": text, "force": true})),
        7 => ("file.open", json!({"path": file("bim")})),
        _ => match serde_json::from_str::<Value>(&text) {
            Ok(spec) => ("report.apply", json!({"spec": spec, "force": true})),
            Err(_) => return,
        },
    };
    no_panic(id, s.execute(id, &params));
    let _ = s.snapshot();
}

#[test]
fn session_texts() {
    let dir = tempdir::TempDir::new("engine-fuzz-texts");
    let clip = {
        let mut s = Session::new();
        s.execute("file.open", &{
            let p = dir.join("sample.pbix");
            std::fs::write(&p, sample_pbix()).unwrap();
            json!({"path": p})
        })
        .unwrap();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": "tableEx", "x": 9, "y": 9, "width": 300, "height": 200, "fields": [{"role": "Values", "field": "Sales[Region]"}]}),
        )
        .unwrap();
        let name = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
        s.execute("visual.copy", &json!({"page": page, "visuals": [name]}))
            .unwrap()
            .to_string()
    };
    let bodies: [&str; 9] = [
        &clip,
        r#"{"type":"Topology","transform":{"scale":[1,1],"translate":[0,0]},"arcs":[[[0,0],[4,0],[0,4],[-4,-4]]],"objects":{"a":{"type":"GeometryCollection","geometries":[{"type":"Polygon","id":"x","arcs":[[0]],"properties":{"n":"X"}},{"type":"MultiPolygon","arcs":[[[-1]]]}]}}}"#,
        r##"{"name":"Fuzz","dataColors":["#112233","#445566"],"background":"#FFFFFF","textClasses":{"label":{"fontSize":10,"fontFace":"Arial","color":"#000"}},"visualStyles":{"*":{"*":{"background":[{"show":true,"color":{"solid":{"color":"#fff"}},"transparency":10}]}}}}"##,
        "Kind,Object,Property,Default,fr-FR\nTable,T,Caption,T,\"Ta\"\"ble\"\nColumn,T[A],Caption,A,\u{e9}\n",
        "version: 1\ntests:\n  - name: a\n    dax: EVALUATE {1}\n    expect: [[1]]\n  - {name: b, rules: {naming: {tables: '^[A-Z]'}}}\n",
        "createOrReplace\n\n\ttable T\n\t\tmeasure M = 1\n\t\t\tformatString: 0\n\n\t\tcolumn A\n\t\t\tdataType: string\n\t\t\tsourceColumn: A\n",
        "DEFINE MEASURE T[M] = VAR x = 1 RETURN x FUNCTION F = (a) => a + 1 EVALUATE {[M]}",
        include_str!("../../tmsl/tests/fixtures/sales.bim"),
        r#"{"pages":[{"key":"p","display_name":"P","layout":{"grid":2},"visuals":[{"key":"v","type":"card","fields":[{"role":"Values","field":"T[A]"}]},{"key":"w","type":"slicer","x":1,"y":2,"width":30,"height":40}]}]}"#,
    ];
    let seeds: Vec<Vec<u8>> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| smoke::frame(&[&[i as u8], b.as_bytes()]))
        .collect();
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"- "[..],
        b"? ",
        b": ",
        b"\n  ",
        b"&a",
        b"*a",
        b"!!int ",
        b"\t",
        b"RETURN ",
        b"EVALUATE ",
        b"#FF",
        b"-9e99",
        b"99999999",
    ]);
    smoke::run("session_texts", &seeds, &dict, 1500, |d| {
        session_texts_exercise(&dir, d)
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

//! Fuzz smoke test (M7.3): mutated PBIX/PBIT packages must give `Err` or a model and report, never
//! a panic, a hang or an unbounded allocation. Mirrors the `pbix_package` (ZIP bytes) and
//! `pbix_parts` (part contents, past the ZIP CRC check) cargo-fuzz targets (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::path::Path;

use bicraft_opc::{Encoding, Package, Part, encode_text};
use bicraft_pbix::{inventory, read_model, read_report, synthetic};

const METADATA: &[u8] = include_bytes!("../../metadata/tests/fixtures/synthetic_metadata.sqlitedb");
const BIM: &str = include_str!("../../tmsl/tests/fixtures/sales.bim");
const LAYOUT: &str = include_str!("../../layout-bb/tests/fixtures/shop_layout.json");

fn packages() -> Vec<Package> {
    let pbix = synthetic::pbix(METADATA).unwrap();
    let mut pbit = Package::default();
    pbit.put("Version", encode_text("1.28", Encoding::Utf16Le), false);
    pbit.put("DataModelSchema", encode_text(BIM, Encoding::Utf16Le), false);
    pbit.put("Report/Layout", encode_text(LAYOUT, Encoding::Utf16Le), false);
    let mut pbir = Package::default();
    pbir.put("Version", encode_text("1.28", Encoding::Utf16Le), true);
    let report = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pbir/tests/fixtures/sales.Report");
    for (name, data) in smoke::read_tree(&report) {
        if name.starts_with("definition/") || name.starts_with("StaticResources/") {
            pbir.put(&format!("Report/{name}"), data, true);
        }
    }
    vec![pbix, pbit, pbir]
}

/// Inventory, model and report of a package. Shared logic with both fuzz targets.
fn exercise(pkg: &Package) {
    let _ = inventory(pkg);
    let _ = read_model(pkg);
    let _ = read_report(pkg);
}

#[test]
fn pbix_package() {
    let seeds: Vec<Vec<u8>> = packages().iter().map(|p| p.to_bytes().unwrap()).collect();
    smoke::run("pbix_package", &seeds, &[], 3000, |data| {
        if let Ok(pkg) = Package::read_bytes(data) {
            exercise(&pkg);
        }
    });
}

#[test]
fn pbix_parts() {
    let seeds: Vec<Vec<u8>> = packages()
        .into_iter()
        .map(|p| {
            smoke::pack_docs(
                &p.parts
                    .into_iter()
                    .map(|part| (part.name, part.data))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"DataModel"[..],
        b"DataModelSchema",
        b"Report/Layout",
        b"Report/definition/",
    ]);
    smoke::run("pbix_parts", &seeds, &dict, 3000, |data| {
        let pkg = Package {
            parts: smoke::docs(data)
                .into_iter()
                .map(|(name, data)| Part::new(name, data, true))
                .collect(),
        };
        exercise(&pkg);
    });
}

/// Our own tiny `.pbiviz` packages (the public layout: package.json and
/// resources/<guid>.pbiviz.json), stored and deflated.
/// The `DataMashup` part and its metadata block: what reads is written back byte for byte.
#[test]
fn data_mashup() {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let meta = MashupMetadata {
        xml: b"<LocalPackageMetadataFile/>".to_vec(),
        content: b"PK".to_vec(),
        tail: vec![],
    };
    let part = DataMashup {
        package: b"PK\x03\x04".to_vec(),
        permissions: b"<PermissionList/>".to_vec(),
        metadata: meta.to_bytes().unwrap(),
        bindings: vec![1; 8],
        tail: vec![2],
    };
    let seeds = vec![part.to_bytes().unwrap(), meta.to_bytes().unwrap()];
    smoke::run("data_mashup", &seeds, &[], 3000, |data| {
        if let Ok(p) = DataMashup::read(data) {
            assert_eq!(p.to_bytes().unwrap(), data);
            let _ = MashupMetadata::read(&p.metadata);
        }
        if let Ok(m) = MashupMetadata::read(data) {
            assert_eq!(m.to_bytes().unwrap(), data);
        }
    });
}

fn pbiviz_seeds() -> Vec<Vec<u8>> {
    let guid = "bicraftFuzz0123456789ABCDEF";
    let manifest = format!(
        r#"{{"visual":{{"name":"fuzz","displayName":"Fuzz","guid":"{guid}","version":"1.0.0.0"}},"author":{{"name":"BIcraft"}},"resources":[{{"resourceId":"rId0","sourceType":5,"file":"resources/{guid}.pbiviz.json"}}]}}"#
    );
    let visual = format!(
        r#"{{"visual":{{"guid":"{guid}","displayName":"Fuzz"}},"apiVersion":"5.3.0","capabilities":{{"dataRoles":[{{"name":"v","kind":"Measure"}}]}},"content":{{"js":"var a=1;","css":"","iconBase64":"data:image/png;base64,AA=="}}}}"#
    );
    [false, true]
        .iter()
        .map(|&stored| {
            let mut p = Package::default();
            p.put("package.json", manifest.clone().into_bytes(), stored);
            p.put(
                &format!("resources/{guid}.pbiviz.json"),
                visual.clone().into_bytes(),
                stored,
            );
            p.to_bytes().unwrap()
        })
        .collect()
}

/// The `.pbiviz` reader of `visual.import_custom` (mirrors the `pbiviz_read` cargo-fuzz target).
#[test]
fn pbiviz_read() {
    smoke::run("pbiviz_read", &pbiviz_seeds(), smoke::JSON_DICT, 3000, |data| {
        if let Ok(v) = bicraft_pbix::pbiviz::read_pbiviz(data) {
            assert!(bicraft_pbix::pbiviz::valid_guid(&v.guid));
            assert!(
                v.files
                    .iter()
                    .all(|(n, _)| n == "package.json" || (n.starts_with("resources/") && !n.contains(".."))),
                "a kept file outside package.json and resources/"
            );
        }
    });
}

/// The Power Query document of a package ([MS-QDEFF] framing), its metadata, and the range
/// reader of a package left on disk (parts streamed from it). Mirrors the `mashup_read` and
/// `package_ranges` cargo-fuzz targets.
#[test]
fn mashup_read() {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let mashup = DataMashup {
        package: packages()[0].to_bytes().unwrap(),
        permissions: b"<PermissionList/>".to_vec(),
        metadata: MashupMetadata {
            xml: b"<LocalPackageMetadataFile/>".to_vec(),
            content: b"PK".to_vec(),
            tail: vec![],
        }
        .to_bytes()
        .unwrap(),
        bindings: vec![1, 2, 3],
        tail: vec![],
    };
    smoke::run(
        "mashup_read",
        &[mashup.to_bytes().unwrap()],
        &[],
        20_000,
        |data| {
            if let Ok(m) = DataMashup::read(data) {
                assert_eq!(m.to_bytes().unwrap(), data, "a mashup is written as it was read");
                let _ = MashupMetadata::read(&m.metadata);
            }
        },
    );
}

#[test]
fn package_ranges() {
    let dir = tempdir::TempDir::new("pbix-fuzz-ranges");
    // the model stored uncompressed (read by ranges) and compressed (read as a stream)
    let abf = synthetic::abf(&[("metadata.sqlitedb", METADATA)]).unwrap();
    let mut raw = packages().remove(0);
    raw.put("DataModel", abf, true);
    let seeds: Vec<Vec<u8>> = [packages().remove(0), raw]
        .iter()
        .map(|p| p.to_bytes().unwrap())
        .collect();
    smoke::run("package_ranges", &seeds, &[], 1500, |data| {
        let path = dir.join("fuzz.pbix");
        std::fs::write(&path, data).unwrap();
        let Ok(pkg) = Package::open_deferring_if(&path, &Default::default(), &|_| true) else {
            return;
        };
        for part in &pkg.parts {
            let _ = part.bytes();
        }
        if let Some(part) = pkg.get("DataModel") {
            let _ = bicraft_pbix::large::read_data_model_streamed(part);
            let _ = bicraft_pbix::storage::read_part(part, &|f| f.size < 1 << 20, &Default::default());
        }
        let _ = pkg.to_bytes();
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

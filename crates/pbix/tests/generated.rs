//! Generated reports and models written into packages and read back from their bytes: the same
//! report, the same model, the same bytes (`testsupport/gen_report.rs`, `gen_model.rs`).

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_rows.rs"]
mod gen_rows;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;

use bicraft_diff::{Input, Options};
use bicraft_opc::{Encoding, Package, decode_text, encode_text};
use bicraft_pbix::{DATA_MODEL_SCHEMA, synthetic};
use bicraft_report::Report;

const METADATA: &[u8] = include_bytes!("../../metadata/tests/fixtures/synthetic_metadata.sqlitedb");

fn as_pbir(report: &Report) -> Report {
    let (page, visual) = (
        bicraft_versions::PAGE.url(),
        bicraft_versions::VISUAL_CONTAINER.url(),
    );
    gen_report::as_pbir(report, &page, &visual)
}

/// The package as its bytes read back, which are the same each time.
fn stored(package: &Package) -> Result<Package, String> {
    let bytes = package.to_bytes().map_err(|e| e.to_string())?;
    if package.to_bytes().map_err(|e| e.to_string())? != bytes {
        return Err("two copies of one package differ".into());
    }
    Package::read_bytes(&bytes).map_err(|e| e.to_string())
}

fn identical(before: &Input<'_>, after: &Input<'_>) -> Result<(), String> {
    let d = bicraft_diff::diff(before, after, &Options::default());
    match d.changes.first() {
        None => Ok(()),
        Some(c) => Err(format!(
            "the diff sees a change: {}",
            serde_json::to_string(c).unwrap()
        )),
    }
}

fn report_input(report: &Report) -> Input<'_> {
    Input {
        report: Some(report),
        ..Input::default()
    }
}

#[test]
fn generated_pbir_reports_read_back_equal() {
    let base = synthetic::pbir_pbix(METADATA).unwrap();
    gen_report::run(150, gen_report::PBIR, |report| {
        let (written, _) = bicraft_pbix::write_report(&base, report).map_err(|e| e.to_string())?;
        let package = stored(&written)?;
        let back = bicraft_pbix::read_report(&package).map_err(|e| e.to_string())?;
        gen_report::same(&as_pbir(report), &as_pbir(&back))?;
        identical(&report_input(report), &report_input(&back))?;
        // the report read is saved without a change
        let (again, change) = bicraft_pbix::write_report(&package, &back).map_err(|e| e.to_string())?;
        if !change.is_empty() || again != package {
            return Err(format!("saving the report read changes {change:?}"));
        }
        Ok(())
    });
}

#[test]
fn generated_legacy_reports_read_back_equal() {
    let mut base = synthetic::pbix(METADATA).unwrap();
    let empty = r#"{"config":"{}","layoutOptimization":0,"sections":[]}"#;
    base.put(
        bicraft_pbix::LEGACY_LAYOUT,
        encode_text(empty, Encoding::Utf16Le),
        false,
    );
    let read = bicraft_pbix::read_report(&base).unwrap();
    gen_report::run(100, gen_report::LEGACY, |report| {
        let mut edited = report.clone();
        edited.extra.extend(read.extra.clone());
        edited.resources.clone_from(&read.resources);
        let (written, _) = bicraft_pbix::write_report(&base, &edited).map_err(|e| e.to_string())?;
        let package = stored(&written)?;
        let back = bicraft_pbix::read_report(&package).map_err(|e| e.to_string())?;
        gen_report::same(&gen_report::as_legacy(&edited), &gen_report::as_legacy(&back))?;
        identical(&report_input(&edited), &report_input(&back))?;
        let (again, change) = bicraft_pbix::write_report(&package, &back).map_err(|e| e.to_string())?;
        if !change.is_empty() || again != package {
            return Err(format!("saving the report read changes {change:?}"));
        }
        Ok(())
    });
}

/// The model of a template, in each text encoding a package may hold it.
#[test]
fn generated_template_models_read_back_equal() {
    gen_model::run(100, gen_model::TMSL, |model| {
        for encoding in [
            Encoding::Utf16Le,
            Encoding::Utf16LeBom,
            Encoding::Utf8,
            Encoding::Utf8Bom,
        ] {
            let mut base = Package::default();
            base.put(DATA_MODEL_SCHEMA, encode_text(r#"{"model":{}}"#, encoding), false);
            let written = bicraft_pbix::write_model(&base, model).map_err(|e| e.to_string())?;
            let package = stored(&written)?;
            let part = package.get(DATA_MODEL_SCHEMA).ok_or("no model part")?;
            if decode_text(DATA_MODEL_SCHEMA, &part.data)
                .map_err(|e| e.to_string())?
                .1
                != encoding
            {
                return Err("the part changed its encoding".into());
            }
            let back = bicraft_pbix::read_model(&package).map_err(|e| e.to_string())?;
            gen_model::same(model, &back)?;
        }
        Ok(())
    });
}

/// Found by the generated reports: the files of a report read from a package had the names of their
/// parts (`my%20logo.png`), so no image or theme of such a name was found, the phone layout of a page
/// with an accent in its name was dropped by the next save, and a file BIcraft does not know was
/// written without its line breaks.
#[test]
fn a_reports_files_keep_their_names_and_bytes() {
    let base = synthetic::pbir_pbix(METADATA).unwrap();
    let mut report = bicraft_pbix::read_report(&base).unwrap();
    report.pages[0].name = "\u{dc}bersicht".into();
    report.active_page = Some("\u{dc}bersicht".into());
    let files: [(&str, &[u8]); 3] = [
        ("StaticResources/RegisteredResources/my logo%41.png", b"\xff\x00"),
        (
            "definition/pages/\u{dc}bersicht/visuals/v1/mobile.json",
            br#"{"position":{"x":1,"y":1}}"#,
        ),
        ("definition/future.json", b"{\r\n  \"a\": 1\r\n}\r\n"),
    ];
    for (path, bytes) in files {
        report.resources.push(bicraft_report::Resource {
            path: path.into(),
            bytes: bytes.to_vec(),
        });
    }
    let (written, _) = bicraft_pbix::write_report(&base, &report).unwrap();
    assert!(
        written
            .get("Report/StaticResources/RegisteredResources/my%20logo%2541.png")
            .is_some()
    );
    let mut back = bicraft_pbix::read_report(&stored(&written).unwrap()).unwrap();
    back.pages[0].display_name = "Edited".into();
    let (again, _) = bicraft_pbix::write_report(&written, &back).unwrap();
    let back = bicraft_pbix::read_report(&again).unwrap();
    for (path, bytes) in files {
        let found = back.resources.iter().find(|r| r.path == path);
        assert_eq!(found.map(|r| r.bytes.as_slice()), Some(bytes), "{path}");
    }
}

#[test]
fn part_names_decode_to_paths() {
    use bicraft_pbix::report_path;
    assert_eq!(report_path("a%20b/%C3%A9%25.png"), "a b/\u{e9}%.png");
    assert_eq!(report_path("plain"), "plain");
    assert_eq!(report_path("bad%zz%2"), "bad%zz%2");
    assert_eq!(report_path("%FF"), "%FF");
}

/// A part name that decodes to no path of a folder stays what it is: a report with one still reads.
#[test]
fn part_names_that_are_no_path_stay_escaped() {
    let mut package = synthetic::pbir_pbix(METADATA).unwrap();
    let names = ["a%3Fb.png", "%2E%2E%2Fup.png", "%FF.png", "100%.png"];
    for n in names {
        let name = format!("Report/StaticResources/RegisteredResources/{n}");
        package.put(&name, vec![1], false);
    }
    let report = bicraft_pbix::read_report(&package).unwrap();
    for n in names {
        assert!(
            report
                .resources
                .iter()
                .any(|r| r.path.ends_with(&format!("/{n}"))),
            "{n}"
        );
    }
    let (again, change) = bicraft_pbix::write_report(&package, &report).unwrap();
    assert!(change.is_empty() && again == package, "{change:?}");
}

/// A model written into a `DataModel` built from scratch, metadata and values.
#[test]
fn generated_models_read_back_equal_from_a_data_model() {
    const NOW: i64 = 134_364_379_681_883_581;
    gen_model::run(40, gen_model::STORED, |model| {
        let write = || {
            bicraft_pbix::fresh::build_data_model_at(model, &gen_rows::values(model), NOW)
                .map_err(|e| e.to_string())
        };
        let part = write()?;
        if write()? != part {
            return Err("two DataModels of one model differ".into());
        }
        let back = bicraft_pbix::read_data_model(&part).map_err(|e| e.to_string())?;
        let back = gen_model::as_stored(&back);
        gen_model::same(
            &gen_model::with_tags_of(gen_model::as_stored(model), &back),
            &back,
        )
    });
}

/// A `DataModel` of several chunks, with dictionaries of many pages: its columns, its dictionaries and
/// its chunks are made on several threads.
#[test]
fn a_data_model_does_not_depend_on_the_number_of_threads() {
    use bicraft_pbix::structural::{ColumnValues, StructuralData, TableValues};
    use bicraft_vertipaq::CellValue;

    const NOW: i64 = 134_364_379_681_883_581;
    const ROWS: i64 = 60_000;
    let mut model = gen_model::model(3, gen_model::STORED);
    let mut data = gen_rows::values(&model);
    let column = |name: &str, data_type| bicraft_model::Column {
        name: name.into(),
        data_type,
        source_column: Some(name.into()),
        ..Default::default()
    };
    model.tables.push(bicraft_model::Table {
        name: "Many rows".into(),
        columns: vec![
            column("Text", bicraft_model::DataType::String),
            column("Number", bicraft_model::DataType::Int64),
        ],
        partitions: vec![bicraft_model::Partition {
            name: "p".into(),
            source_type: "m".into(),
            expression: Some("1".into()),
            ..Default::default()
        }],
        ..Default::default()
    });
    let text = |i: i64| CellValue::Text(format!("{:016x} row {i}", i.wrapping_mul(0x1e37_79b9_7f4a_7c15)));
    data.tables.push(TableValues {
        name: "Many rows".into(),
        columns: vec![
            ColumnValues::new("Text", (0..ROWS).map(text).collect()).unwrap(),
            ColumnValues::new(
                "Number",
                (0..ROWS).map(|i| CellValue::Int(i * i % 9973)).collect(),
            )
            .unwrap(),
        ],
    });
    let data: StructuralData = data;
    let part = bicraft_pbix::fresh::build_data_model_at(&model, &data, NOW).unwrap();
    assert!(part.len() > 1 << 20, "{}", part.len());
    let digest = gen_values::digest(&[("DataModel", part)]);
    gen_values::same_on_one_processor("a_data_model_does_not_depend_on_the_number_of_threads", digest);
}

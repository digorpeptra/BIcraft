//! Generated models and reports packed into a PBIT and read back from its bytes: the same model,
//! the same report, the same bytes (`testsupport/gen_model.rs`, `gen_report.rs`). `bicraft-pbix`,
//! which reads packages, is on the same layer: the parts are read here with the crates it uses.

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;

use bicraft_diff::{Input, Options};
use bicraft_model::SemanticModel;
use bicraft_opc::{Package, decode_text};
use bicraft_pbixwriter::{Extras, ReportParts, part, write_pbit, write_pbit_with};
use bicraft_report::Report;

fn as_pbir(report: &Report) -> Report {
    let (page, visual) = (
        bicraft_versions::PAGE.url(),
        bicraft_versions::VISUAL_CONTAINER.url(),
    );
    gen_report::as_pbir(report, &page, &visual)
}

/// The package's bytes, the same each time they are made, and what they read back as.
fn packed(package: impl Fn() -> Result<Package, bicraft_pbixwriter::Error>) -> Result<Package, String> {
    let bytes = || -> Result<Vec<u8>, String> {
        let p = package().map_err(|e| e.to_string())?;
        p.to_bytes().map_err(|e| e.to_string())
    };
    let first = bytes()?;
    if bytes()? != first {
        return Err("two packages of one project differ".into());
    }
    Package::read_bytes(&first).map_err(|e| e.to_string())
}

/// A part name's path: `%XX` decoded.
fn decoded(name: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap());
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).unwrap()
}

fn text(package: &Package, name: &str) -> Result<String, String> {
    let p = package.get(name).ok_or("no such part")?;
    decode_text(name, &p.data)
        .map(|(t, _)| t)
        .map_err(|e| e.to_string())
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

#[test]
fn generated_models_read_back_equal() {
    let report = bicraft_report::Report {
        pages: vec![bicraft_report::Page {
            name: "p".into(),
            ..bicraft_report::Page::default()
        }],
        ..Report::default()
    };
    gen_model::run(150, gen_model::TMSL, |model| {
        let package = packed(|| write_pbit(model, &report))?;
        let back =
            bicraft_tmsl::read(&text(&package, part::DATA_MODEL_SCHEMA)?).map_err(|e| e.to_string())?;
        // a database without a name gets one
        let mut named = model.clone();
        if named.name.trim().is_empty() {
            named.name.clone_from(&back.name);
        }
        gen_model::same(&named, &back)?;
        let input = |model| Input {
            model: Some(model),
            ..Input::default()
        };
        identical(&input(model), &input(&back))
    });
}

#[test]
fn generated_reports_read_back_equal() {
    gen_report::run(150, gen_report::PBIR, |report| {
        if report.pages.is_empty() {
            // refused: Desktop does not open a PBIR report without a page
            return Ok(());
        }
        let package = packed(|| write_pbit(&SemanticModel::default(), report))?;
        let docs: Vec<(String, Vec<u8>)> = package
            .parts
            .iter()
            .filter_map(|p| Some((decoded(p.name.strip_prefix(part::REPORT_PREFIX)?), p.data.clone())))
            .collect();
        let back = bicraft_pbir::read_documents(&docs).map_err(|e| e.to_string())?;
        gen_report::same(&as_pbir(report), &as_pbir(&back))?;
        let input = |report| Input {
            report: Some(report),
            ..Input::default()
        };
        identical(&input(report), &input(&back))
    });
}

/// A legacy layout goes into the package as it is, whatever its texts hold.
#[test]
fn generated_legacy_layouts_are_packed_as_they_are() {
    gen_report::run(80, gen_report::LEGACY, |report| {
        let layout = serde_json::to_string(&gen_report::to_json(report)).unwrap();
        let resources = [("StaticResources/a b/\u{e9}%41.png".to_string(), vec![0xff, 0, 1])];
        let report = ReportParts::Legacy {
            layout: &layout,
            resources: &resources,
        };
        let package = packed(|| write_pbit_with(&SemanticModel::default(), report, &Extras::default()))?;
        if text(&package, part::LEGACY_LAYOUT)? != layout {
            return Err("the layout changed".into());
        }
        let found = package
            .parts
            .iter()
            .find(|p| decoded(&p.name).ends_with("%41.png"));
        match found {
            Some(p) if p.data == resources[0].1 => Ok(()),
            _ => Err("the resource is not in the package".into()),
        }
    });
}

/// Found by the generated reports: a file of the report's `definition/` folder that is no JSON was
/// refused for its byte order mark, which only the documents Desktop reads may not have.
#[test]
fn a_byte_order_mark_is_refused_in_json_documents_only() {
    let docs = |path: &str| {
        let report = gen_report::report(3, gen_report::PBIR);
        assert!(!report.pages.is_empty());
        let mut docs = bicraft_pbir::write_documents(&report);
        docs.push((path.to_string(), b"\xef\xbb\xbf{}".to_vec()));
        docs
    };
    let write = |path: &str| {
        bicraft_pbixwriter::write_pbit_documents(&SemanticModel::default(), &docs(path))
            .map_err(|e| e.to_string())
    };
    assert!(write("definition/notes.md").is_ok());
    assert!(write("definition/other.json").unwrap_err().contains("BOM"));
}

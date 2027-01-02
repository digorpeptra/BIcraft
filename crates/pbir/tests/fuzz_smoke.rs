//! Fuzz smoke test (M7.3): mutated PBIR documents must give `Err` or a report (and validation
//! issues), never a panic, a hang or an unbounded allocation. Mirrors the `pbir_read` cargo-fuzz
//! target (docs/dev/checks.md, "The smoke tests").

use std::path::Path;

#[test]
fn pbir_read() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sales.Report");
    let docs = smoke::read_tree(&dir);
    let mut seeds = vec![smoke::pack_docs(&docs)];
    // The definition files alone, and one page with its visuals: shorter inputs mutate deeper.
    let definition: Vec<_> = docs
        .iter()
        .filter(|d| d.0.starts_with("definition/"))
        .cloned()
        .collect();
    seeds.push(smoke::pack_docs(&definition));
    let page: Vec<_> = docs
        .iter()
        .filter(|d| {
            d.0.contains("f0e1d2c3b4a596877869")
                || d.0.ends_with("report.json")
                || d.0.ends_with("version.json")
        })
        .cloned()
        .collect();
    seeds.push(smoke::pack_docs(&page));
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\"$schema\""[..],
        b"definition/pages/",
        b"/visuals/",
        b"\"visualType\"",
    ]);
    smoke::run("pbir_read", &seeds, &dict, 600, |data| {
        let docs = smoke::docs(data);
        let _ = bicraft_pbir::validate_documents(&docs);
        if let Ok(report) = bicraft_pbir::read_documents(&docs) {
            let _ = bicraft_pbir::check_names(&report);
            let written = bicraft_pbir::write_documents(&report);
            if let Err(e) = bicraft_pbir::read_documents(&written) {
                panic!("written report must read back: {e}");
            }
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

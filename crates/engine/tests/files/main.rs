//! The engine's file tests that need only its public API: saving, converting, diffing, new
//! packages, the PBIP data cache, opening in Desktop, auto-recovery, and the files of
//! `tests/` that compare whole files (the corpus, the layout oracle, real reports). An integration test links
//! the library already built instead of compiling it again under `cfg(test)` (docs/dev/checks.md, "Where engine
//! tests go"). Each file keeps the module path it had inside the crate, so the test names
//! do not change.
//! `#[path = "."]` on an inline module keeps its files next to `main.rs` (a path through the
//! module's missing directory, `module/../file.rs`, does not resolve on Linux).

#[path = "../../../../testsupport/cancelled.rs"]
mod cancelled;
#[path = "../../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../../testsupport/gen_run.rs"]
mod gen_run;
#[path = "../../../../testsupport/gen_values.rs"]
mod gen_values;
/// The folder of `bicraft-engine`: the package of these tests is `crates/engine-tests`.
const ENGINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine");

#[path = "../../../../testsupport/mac_names.rs"]
mod mac_names;
#[path = "../../../../testsupport/pace.rs"]
mod pace;
#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;

mod cancelled_tests;
mod chains_found_tests;
mod chains_tests;
mod checks_broken_tests;
mod checks_good_tests;
mod diagram_tests;
mod disk_tests;
mod edits_with_data_tests;
mod hostile_names_tests;
mod lost_saves_tests;
mod older_versions_tests;
mod save_tests;
mod saves_refused_tests;
mod take_changes_tests;
mod two_programs_tests;
mod undo_saved_tests;
mod while_saving_tests;

#[path = "../corpus.rs"]
mod corpus;
#[path = "../layout_oracle.rs"]
mod layout_oracle;
#[path = "../real_reports.rs"]
mod real_reports;

#[path = "."]
mod cache_abf {
    #[path = "cache_abf_tests.rs"]
    mod cache_abf_tests;
}
#[path = "."]
mod convert {
    #[path = "convert_tests.rs"]
    mod convert_tests;
}
#[path = "."]
mod desktop_open {
    #[path = "desktop_open_tests.rs"]
    mod tests;
}
#[path = "."]
mod diff {
    #[path = "diff_tests.rs"]
    mod diff_tests;
}
#[path = "."]
mod merge {
    #[path = "merge_pairs_tests.rs"]
    mod pairs;
    #[path = "merge_tests.rs"]
    mod tests;
}
#[path = "."]
mod pbix_new {
    #[path = "pbix_new_tests.rs"]
    mod tests;
}
#[path = "."]
mod recovery {
    #[path = "recovery_tests.rs"]
    mod tests;
}
#[path = "."]
mod import_fields {
    #[path = "import_fields_tests.rs"]
    mod tests;
}
#[path = "."]
mod readers {
    #[path = "readers_tests.rs"]
    mod tests;
}
#[path = "."]
mod redact {
    #[path = "redact_tests.rs"]
    pub(crate) mod tests;
}
#[path = "."]
mod redact_known {
    #[path = "redact_cases.rs"]
    pub(crate) mod cases;
    #[path = "redact_plain_tests.rs"]
    mod plain;
    #[path = "redact_known_tests.rs"]
    mod tests;
}
#[path = "."]
mod redact_leaks {
    #[path = "redact_leaks_tests.rs"]
    mod tests;
}
#[path = "."]
mod redact_places {
    #[path = "redact_places_tests.rs"]
    mod tests;
}

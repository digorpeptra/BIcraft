//! The connectors' tests against the scripted servers, in one binary: each one links
//! everything the crate uses again (docs/dev/checks.md, "Few test binaries"). A test is named after its
//! file (`sdmx::…`). `cargo test` runs them all in one process: a file that changes something
//! of the whole process (its clock, its memory limit) is a binary of its own, named in `Cargo.toml`.

#[path = "../../../../testsupport/binaries.rs"]
mod binaries;
#[path = "../dynamics.rs"]
mod dynamics;
#[path = "../everyday_queries.rs"]
mod everyday_queries;
#[path = "../google_analytics.rs"]
mod google_analytics;
#[path = "../google_sheets.rs"]
mod google_sheets;
#[path = "../hdfs.rs"]
mod hdfs;
#[path = "../http_server.rs"]
mod http_server;
#[path = "../odata_services.rs"]
mod odata_services;
#[path = "../outlook.rs"]
mod outlook;
#[path = "../private_ca.rs"]
mod private_ca;
#[path = "../sdmx.rs"]
mod sdmx;
#[path = "../sharepoint_auth.rs"]
mod sharepoint_auth;
#[path = "../smartsheet.rs"]
mod smartsheet;
#[path = "../web_contents.rs"]
mod web_contents;
#[path = "../windows_account.rs"]
mod windows_account;

#[test]
fn every_test_file_is_in_a_binary() {
    binaries::every_test_file_is_in_a_binary(env!("CARGO_MANIFEST_DIR"), "tests");
}

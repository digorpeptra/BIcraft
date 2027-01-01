//! The server's tests over real sockets, in one binary: each one links
//! everything the crate uses again (docs/dev/checks.md, "Few test binaries"). A test is named after its
//! file (`http_tls::…`). `cargo test` runs them all in one process: a file that changes something
//! of the whole process (its clock, its memory limit) is a binary of its own, named in `Cargo.toml`.

#[path = "../../../../testsupport/binaries.rs"]
mod binaries;
#[path = "../http.rs"]
mod http;
#[path = "../http_auth.rs"]
mod http_auth;
#[path = "../http_control.rs"]
mod http_control;
#[path = "../http_metrics.rs"]
mod http_metrics;
#[path = "../http_ops.rs"]
mod http_ops;
#[path = "../http_paths.rs"]
mod http_paths;
#[path = "../http_reach.rs"]
mod http_reach;
#[path = "../http_recovery.rs"]
mod http_recovery;
#[path = "../http_roles.rs"]
mod http_roles;
#[path = "../http_tls.rs"]
mod http_tls;
#[path = "../http_viewer.rs"]
mod http_viewer;
#[path = "../../../../testsupport/idp.rs"]
mod idp;
#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;

#[test]
fn every_test_file_is_in_a_binary() {
    binaries::every_test_file_is_in_a_binary(env!("CARGO_MANIFEST_DIR"), "tests");
}

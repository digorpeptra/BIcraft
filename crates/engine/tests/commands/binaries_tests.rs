//! `crates/engine-tests/Cargo.toml` names the binaries of these files: none is left out.

#[path = "../../../../testsupport/binaries.rs"]
mod binaries;

#[test]
fn every_test_file_is_in_a_binary() {
    binaries::every_test_file_is_in_a_binary(env!("CARGO_MANIFEST_DIR"), "../engine/tests");
}

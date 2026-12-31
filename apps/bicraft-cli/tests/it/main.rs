//! The command line's tests, in one binary: each one links
//! everything the crate uses again (docs/dev/checks.md, "Few test binaries"). A test is named after its
//! file (`serve::…`). `cargo test` runs them all in one process: a file that changes something
//! of the whole process (its clock, its memory limit) is a binary of its own, named in `Cargo.toml`.

#[path = "../../../../testsupport/binaries.rs"]
mod binaries;
#[path = "../ci_test.rs"]
mod ci_test;
#[path = "../cli.rs"]
mod cli;
#[path = "../crash.rs"]
mod crash;
#[path = "../diff.rs"]
mod diff;
#[path = "../import.rs"]
mod import;
#[path = "../misuse/main.rs"]
mod misuse;
#[path = "../own_authority.rs"]
mod own_authority;
#[path = "../serve.rs"]
mod serve;
#[path = "../setup.rs"]
mod setup;
#[path = "../sources_env.rs"]
mod sources_env;
#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../view.rs"]
mod view;
#[path = "../vpax.rs"]
mod vpax;

#[test]
fn every_test_file_is_in_a_binary() {
    binaries::every_test_file_is_in_a_binary(env!("CARGO_MANIFEST_DIR"), "tests");
}

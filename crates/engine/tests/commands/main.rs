//! The engine's command-table tests that need only its public API: the table itself, the
//! command placement in the UI (`command_ui`) and the server-mode roles. An integration test
//! links the library already built instead of compiling it again under `cfg(test)` (docs/dev/checks.md,
//! "Where engine tests go"). Each file keeps the module path it had inside the crate, so the
//! test names do not change.
//! `#[path = "."]` on an inline module keeps its files next to `main.rs` (a path through the
//! module's missing directory, `module/../file.rs`, does not resolve on Linux).

/// The folder of `bicraft-engine`: the package of these tests is `crates/engine-tests`.
const ENGINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine");

#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;

mod binaries_tests;
mod macro_tests;
mod roles_tests;
mod tests;

/// The process's clock is set here: no other test of this binary may read the time of day, since
/// `cargo test` runs them in one process.
#[path = "../local_clock.rs"]
mod local_clock;

#[path = "."]
mod command_ui {
    #[path = "command_ui_tests.rs"]
    mod tests;
}

#[path = "."]
mod undo {
    #[path = "undo_params.rs"]
    mod params;
    #[path = "undo_tests.rs"]
    mod tests;
}

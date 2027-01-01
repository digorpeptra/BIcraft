//! The check that no test file is lost by a crate whose `Cargo.toml` names its test binaries
//! (`autotests = false`: each binary links the crate and all below it again), so that cargo no longer
//! finds a new file of `tests/` by itself (docs/dev/checks.md, "Few test binaries").
//!
//! Not a crate: included with a `#[path]` attribute, as `tempdir.rs`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Every `X.rs` of the folder `tests` (as the `Cargo.toml` of `manifest_dir` writes it) and every
/// `X/main.rs` is a `[[test]]` of that `Cargo.toml`, or a module (`#[path = "../X.rs"]`) of one of those
/// binaries' `main.rs`: otherwise its tests never run.
pub fn every_test_file_is_in_a_binary(manifest_dir: &str, tests: &str) {
    let root = Path::new(manifest_dir);
    let manifest = read(&root.join("Cargo.toml"));
    let binaries: Vec<PathBuf> = manifest
        .lines()
        .filter_map(|l| l.strip_prefix("path = \"")?.strip_suffix('"'))
        .filter(|p| p.starts_with(tests))
        .map(|p| root.join(p))
        .collect();
    let mut held: BTreeSet<PathBuf> = binaries.iter().cloned().collect();
    for b in binaries.iter().filter(|b| b.ends_with("main.rs")) {
        for l in read(b).lines() {
            if let Some(f) = l
                .strip_prefix("#[path = \"../")
                .and_then(|r| r.strip_suffix("\"]"))
            {
                held.insert(root.join(tests).join(f));
            }
        }
    }
    let folder = root.join(tests);
    let mut lost = Vec::new();
    for e in std::fs::read_dir(&folder).unwrap() {
        let p = e.unwrap().path();
        let file = if p.is_dir() { p.join("main.rs") } else { p };
        if file.extension().is_some_and(|x| x == "rs") && file.is_file() && !held.contains(&file) {
            lost.push(file.strip_prefix(root).unwrap().display().to_string());
        }
    }
    assert!(binaries.len() > 1, "no [[test]] read from Cargo.toml");
    assert!(
        lost.is_empty(),
        "no test binary of {manifest_dir}/Cargo.toml holds {lost:?}"
    );
}

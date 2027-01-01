//! No crate asks the system how many processors there are: `BICRAFT_SCAN_THREADS` would not hold what it shares out
//! (G811). It asks `bicraft_env::threads::processors`.

use std::path::{Path, PathBuf};

fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_reader_and_writer_asks_one_place_for_its_threads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for group in ["crates", "apps"] {
        for krate in std::fs::read_dir(root.join(group)).unwrap() {
            let src = krate.unwrap().path().join("src");
            if src.is_dir() {
                sources(&src, &mut files);
            }
        }
    }
    assert!(files.len() > 500, "{} files", files.len());
    let is_test = |p: &Path| {
        let name = p.file_name().unwrap().to_string_lossy();
        name.contains("tests") || p.components().any(|c| c.as_os_str() == "tests")
    };
    let asking: Vec<_> = files
        .iter()
        .filter(|p| !p.ends_with("crates/env/src/threads.rs") && !is_test(p))
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            text.contains("available_parallelism") || text.contains("num_cpus")
        })
        .collect();
    assert!(asking.is_empty(), "{asking:?}");
}

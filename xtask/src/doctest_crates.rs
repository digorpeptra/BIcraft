//! Which libraries have examples in their doc comments to run (G666).
//!
//! Role: check rust-source (test)
//!
//! Cargo starts rustdoc on every library of the workspace, which reads it whole to find, most often, no
//! example at all. A library without any says `doctest = false` in its manifest. [`check`] holds the two
//! together: an example written in such a library would otherwise never run, and nobody would know.

use std::path::{Path, PathBuf};

/// Err with each library whose manifest and doc comments disagree.
pub fn check() -> Result<(), String> {
    let mut wrong = Vec::new();
    for folder in ["crates", "apps"] {
        let folder = crate::root().join(folder);
        let list = std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for krate in list.flatten().map(|e| e.path()) {
            if krate.join("src/lib.rs").is_file() {
                wrong.extend(disagreement(&krate)?);
            }
        }
    }
    if wrong.is_empty() {
        eprintln!("doctests: each library says whether it has examples");
        return Ok(());
    }
    wrong.sort();
    Err(wrong.join("\n"))
}

/// What to change in the manifest of `krate`.
fn disagreement(krate: &Path) -> Result<Option<String>, String> {
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let manifest = krate.join("Cargo.toml");
    let off = turned_off(&read(&manifest)?);
    let mut files = Vec::new();
    sources(&krate.join("src"), &mut files)?;
    let mut example = None;
    for f in files {
        if let Some(line) = example_line(&read(&f)?) {
            example = Some(format!("{}:{line}", f.display()));
            break;
        }
    }
    Ok(match (example, off) {
        (Some(at), true) => Some(format!(
            "{at}: an example that never runs: take `doctest = false` out of {}",
            manifest.display()
        )),
        (None, false) => Some(format!(
            "{}: no example in this library: write `doctest = false` under `[lib]`",
            manifest.display()
        )),
        _ => None,
    })
}

/// Whether the section `[lib]` of a manifest has `doctest = false`.
fn turned_off(manifest: &str) -> bool {
    let mut lib = false;
    manifest.lines().map(str::trim).any(|l| {
        if l.starts_with('[') {
            lib = l == "[lib]";
        }
        lib && l
            .split_once('=')
            .is_some_and(|(k, v)| k.trim() == "doctest" && v.trim().starts_with("false"))
    })
}

fn sources(folder: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for e in std::fs::read_dir(folder)
        .map_err(|e| format!("{}: {e}", folder.display()))?
        .flatten()
    {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    out.sort();
    Ok(())
}

/// The first line that may start an example of a doc comment: a fence that rustdoc takes for Rust, or a
/// paragraph pushed in by four spaces; also a page taken in as a doc comment, which is not read here.
fn example_line(source: &str) -> Option<usize> {
    let (mut fenced, mut blank, mut block) = (None::<&str>, true, false);
    for (i, line) in source.lines().enumerate() {
        let line = line.trim_start();
        block |= line.starts_with("/**") || line.starts_with("/*!");
        let said = line
            .strip_prefix("///")
            .filter(|rest| !rest.starts_with('/'))
            .or_else(|| line.strip_prefix("//!"))
            .or_else(|| block.then(|| line.trim_start_matches(['/', '*', '!', ' '])));
        block &= !line.contains("*/");
        let Some(said) = said else {
            (fenced, blank) = (None, true);
            if line.contains("doc = include_str!") {
                return Some(i + 1);
            }
            continue;
        };
        let text = said.trim();
        let mark = ["```", "~~~"].into_iter().find(|m| text.starts_with(m));
        match (fenced, mark) {
            (Some(open), _) => {
                if text.starts_with(open) {
                    fenced = None;
                }
            }
            (None, Some(open)) => {
                if runs(text.trim_start_matches(['`', '~'])) {
                    return Some(i + 1);
                }
                fenced = Some(open);
            }
            (None, None) if blank && !text.is_empty() && said.starts_with("     ") => return Some(i + 1),
            (None, None) => {}
        }
        blank = text.is_empty();
    }
    None
}

/// Whether rustdoc takes a fence of these words for Rust: every word is one it knows.
fn runs(words: &str) -> bool {
    words.split([',', ' ', '\t']).filter(|w| !w.is_empty()).all(|w| {
        w.starts_with("edition")
            || w.starts_with("ignore-")
            || (w.len() == 5 && w.starts_with('E'))
            || [
                "rust",
                "should_panic",
                "no_run",
                "ignore",
                "compile_fail",
                "standalone_crate",
                "test_harness",
            ]
            .contains(&w)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_example_is_what_rustdoc_would_run() {
        for (source, at) in [
            ("/// A word.\n/// ```\n/// f();\n/// ```\nfn f() {}", Some(2)),
            ("//! ```no_run\n//! f();\n//! ```", Some(1)),
            ("//! Text.\n//!\n//!     f();\n", Some(3)),
            ("#![doc = include_str!(\"../README.md\")]", Some(1)),
            ("/** Words.\n * ```\n * f();\n * ```\n */", Some(2)),
            ("/** Words, in a script. */\nlet a = 1;", None),
            // its closing fence does not open another
            ("//! ```text\n//! a\n//! ```\n//! Words.", None),
            ("//! ```json\n//!\n//!     {}\n//! ```", None),
            // the next lines of an item of a list, and plain comments
            ("//! - one\n//!     and more", None),
            ("// ```\n//// ```\nlet a = \"/// ```\";", None),
        ] {
            assert_eq!(example_line(source), at, "{source}");
        }
    }

    #[test]
    fn the_manifests_word_counts_in_its_own_section() {
        assert!(turned_off("[package]\nname = \"a\"\n\n[lib]\ndoctest = false\n"));
        assert!(!turned_off("[lib]\nname = \"a\"\n[[bin]]\ndoctest = false\n"));
    }
}

//! The `conflicts` step of `cargo xtask ci`: no git conflict marker left in a tracked text file.
//!
//! A line that starts with `<<<<<<<` or `>>>>>>>` (alone or followed by a space) is a marker, and
//! so is a line that is exactly `=======` or starts with `|||||||` between an opening and a closing
//! one (a lone `=======` elsewhere is a Markdown heading underline). The files are the ones
//! `git ls-files` lists, code included, except `plan/` (the maintainers' local notes) and binary
//! files (a NUL byte, or not UTF-8).

use std::path::Path;
use std::process::Command;

pub fn cmd() -> Result<(), String> {
    let root = crate::root();
    let files = tracked(&root)?;
    let mut problems = Vec::new();
    let mut scanned = 0usize;
    for f in &files {
        if f.starts_with("plan/") {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(f)) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            continue;
        };
        scanned += 1;
        for line in markers(text) {
            problems.push(format!("{f}:{line}: git conflict marker"));
        }
    }
    if problems.is_empty() {
        eprintln!("conflicts: {scanned} tracked text files, no conflict marker");
        return Ok(());
    }
    for p in &problems {
        eprintln!("{p}");
    }
    Err(format!(
        "{} git conflict marker(s): finish the merge in those files",
        problems.len()
    ))
}

/// The tracked files, as `git ls-files` prints them (`/` separators).
pub fn tracked(root: &Path) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(out
        .stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}

/// Whether `line` starts with the seven-character marker `m`, alone or before a space.
fn is_marker(line: &str, m: &str) -> bool {
    line.strip_prefix(m)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

/// 1-based numbers of the conflict-marker lines of `text`.
pub fn markers(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut open = false;
    for (i, line) in text.lines().enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if is_marker(line, "<<<<<<<") {
            open = true;
            out.push(i + 1);
        } else if is_marker(line, ">>>>>>>") {
            open = false;
            out.push(i + 1);
        } else if open && (line == "=======" || is_marker(line, "|||||||")) {
            out.push(i + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A conflict as git writes it, built so that this file holds no marker at a line start.
    fn conflict() -> String {
        let (open, mid, close) = ("<".repeat(7), "=".repeat(7), ">".repeat(7));
        format!("fn a() {{}}\n{open} HEAD\nlet x = 1;\n{mid}\nlet x = 2;\n{close} feat/x\n")
    }

    #[test]
    fn a_conflict_is_found_with_its_lines() {
        assert_eq!(markers(&conflict()), [2, 4, 6]);
        assert_eq!(markers(&conflict().replace('\n', "\r\n")), [2, 4, 6]);
    }

    #[test]
    fn heading_underlines_and_quoted_markers_pass() {
        let mid = "=".repeat(7);
        assert!(markers(&format!("Title\n{mid}\n\ntext")).is_empty());
        assert!(markers(&format!("    {}\n`{}`", "<".repeat(7), ">".repeat(7))).is_empty());
        assert!(markers(&format!("{}x\n", "<".repeat(8))).is_empty());
    }
}

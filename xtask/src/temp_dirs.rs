//! `cargo xtask temp-dirs` (a step of `cargo xtask ci`): temporary folders come from the guards
//! that remove them, `testsupport/tempdir.rs` in tests and examples and `bicraft_env::scratch` in
//! the shipped code. A direct call of the standard library's `temp_dir` fails the check, except
//! the uses of [`EXCEPTIONS`], each with its reason; an entry that no longer applies fails too.
//!
//! Role: check folder

use std::collections::BTreeMap;

/// A file that may call `temp_dir` itself (`*`: one folder of any name), how many times, and why.
const EXCEPTIONS: &[(&str, usize, &str)] = &[
    ("testsupport/tempdir.rs", 1, "the tests' guard"),
    ("crates/env/src/scratch.rs", 1, "the shipped code's guard"),
    (
        "crates/env/src/files.rs",
        1,
        "the lock files of the paths being written, a fixed number, never removed",
    ),
    (
        "testsupport/smoke.rs",
        1,
        "a failing input kept to be replayed, under a fixed name",
    ),
    (
        "crates/engine/src/export_pdf.rs",
        1,
        "the print folder: another application reads the PDF after BIcraft; old ones go at a print",
    ),
    (
        "crates/engine/src/preview_memory.rs",
        1,
        "spill files: unlinked (Unix) or deleted on close (Windows) by the system",
    ),
    (
        "fuzz/src/lib.rs",
        2,
        "an empty folder of a fixed name and one for the process: libFuzzer ends without destructors",
    ),
    (
        "crates/engine/examples/cancel_bench.rs",
        1,
        "makes nothing there: it lists what a cancelled command left",
    ),
    ("xtask/src/bench.rs", 1, "its own guard removes it"),
    ("xtask/src/conc_bench.rs", 1, "removed at the end of the command"),
    ("xtask/src/load.rs", 1, "removed at the end of the command"),
    (
        "xtask/src/deploy/smoke.rs",
        1,
        "removed on success, kept on a failure to be read",
    ),
    (
        "xtask/src/deploy/kind.rs",
        1,
        "removed by the command's `Cleanup`",
    ),
    (
        "xtask/src/deploy/controller_smoke.rs",
        1,
        "removed by the command's `Cleanup`",
    ),
];

pub fn cmd() -> Result<(), String> {
    let root = crate::root();
    let mut found = BTreeMap::new();
    let mut scanned = 0usize;
    for f in crate::conflicts::tracked(&root)? {
        if !f.ends_with(".rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(&f)) else {
            continue;
        };
        scanned += 1;
        let lines = calls(&text);
        if !lines.is_empty() {
            found.insert(f, lines);
        }
    }
    let problems = problems(&found);
    if problems.is_empty() {
        eprintln!("temp-dirs: {scanned} source files, every temporary folder has a guard");
        return Ok(());
    }
    for p in &problems {
        eprintln!("{p}");
    }
    Err(format!("{} temporary folder problem(s)", problems.len()))
}

/// 1-based numbers of the lines of `text`, comments aside, that name the standard library's
/// `temp_dir` (a function of the same name elsewhere is not one).
fn calls(text: &str) -> Vec<usize> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            let l = l.trim_start();
            !l.starts_with("//")
                && (l.contains(concat!("env::", "temp_dir"))
                    || (l.starts_with("use std::") && l.contains("env") && l.contains("temp_dir")))
        })
        .map(|(i, _)| i + 1)
        .collect()
}

/// Whether `path` is the one `pattern` names; its `*` stands for one folder.
fn matches(pattern: &str, path: &str) -> bool {
    let (a, b) = (pattern.split('/'), path.split('/'));
    a.clone().count() == b.clone().count() && a.zip(b).all(|(p, s)| p == "*" || p == s)
}

fn problems(found: &BTreeMap<String, Vec<usize>>) -> Vec<String> {
    let mut out = Vec::new();
    for (file, lines) in found {
        let allowed = EXCEPTIONS
            .iter()
            .find(|(p, _, _)| matches(p, file))
            .map_or(0, |(_, n, _)| *n);
        if lines.len() > allowed {
            let at: Vec<String> = lines.iter().map(usize::to_string).collect();
            out.push(format!(
                "{file}:{}: a direct `temp_dir` ({allowed} allowed): use `TempDir` or `TempPath` of \
                 testsupport/tempdir.rs in a test, `bicraft_env::scratch::Scratch` in the shipped code",
                at.join(",")
            ));
        }
    }
    for (pattern, n, _) in EXCEPTIONS {
        let most = found
            .iter()
            .filter(|(f, _)| matches(pattern, f))
            .map(|(_, l)| l.len())
            .max()
            .unwrap_or(0);
        if most < *n {
            out.push(format!(
                "xtask/src/temp_dirs.rs: `{pattern}` has {most} use(s), not {n}: update the exception"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_direct_call_in_a_test_is_refused_and_a_listed_one_is_not() {
        let call = concat!("let d = std::env::", "temp_dir().join(\"x\");\n");
        assert_eq!(calls(call), [1]);
        assert_eq!(calls(concat!("use std::env::{self, ", "temp_dir};\n")), [1]);
        assert_eq!(calls(&format!("// {call}/// {call}")), [0usize; 0]);
        assert_eq!(
            calls("let d = temp_dir(\"name\");\nfn temp_dir(n: &str) {}\n"),
            [0usize; 0]
        );

        // every exception used as listed: nothing to say
        let mut found: BTreeMap<String, Vec<usize>> = EXCEPTIONS
            .iter()
            .map(|(p, n, _)| (p.replace('*', "opc"), (1..=*n).collect()))
            .collect();
        assert!(problems(&found).is_empty(), "{:?}", problems(&found));
        // a new call, in a new file and in a listed one
        found.insert("crates/ui/src/tests/x_tests.rs".into(), vec![7]);
        found.insert("crates/abf/tests/fuzz_smoke.rs".into(), vec![3, 9]);
        let p = problems(&found);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p.iter()
                .any(|l| l.starts_with("crates/ui/src/tests/x_tests.rs:7:"))
        );
        assert!(
            p.iter()
                .any(|l| l.starts_with("crates/abf/tests/fuzz_smoke.rs:3,9:"))
        );
        // an exception no longer used
        found.retain(|f, _| f == "testsupport/tempdir.rs");
        assert_eq!(problems(&found).len(), EXCEPTIONS.len() - 1);
    }
}

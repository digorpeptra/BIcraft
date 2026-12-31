//! The order of the gate's tests on a computer: those of the crates that changed first, then those of the
//! crates above them, then the others (`cargo xtask ci`, docs/dev/checks.md "What changed first").
//!
//! Role: order command (test)
//!
//! It is an order and nothing else: every test runs, in the same run. What the changes touch is a guess (a file
//! read by a test of another crate is not seen), so a wrong one costs time to the first failure, never a test.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The branches a change is measured from: the one that shares the most with the work wins.
const BASES: &[&str] = &["origin/main", "main", "origin/next", "next"];

/// A package: its name, its folder, and the folders its test binaries are in when they are outside it.
struct Package {
    name: String,
    dir: PathBuf,
    tests: BTreeSet<PathBuf>,
}

fn read_packages(metadata: &Value) -> Vec<Package> {
    let path = |v: &Value| {
        v.as_str()
            .and_then(|p| Path::new(p).parent())
            .map(Path::to_path_buf)
    };
    let list = metadata["packages"].as_array().into_iter().flatten();
    list.filter_map(|p| {
        let dir = path(&p["manifest_path"])?;
        let targets = p["targets"].as_array().into_iter().flatten();
        let tests = targets
            .filter_map(|t| path(&t["src_path"]))
            .filter(|d| !d.starts_with(&dir))
            .collect();
        Some(Package {
            name: p["name"].as_str()?.to_string(),
            dir,
            tests,
        })
    })
    .collect()
}

/// The packages that hold `files` (paths from `root`). A file in no package (the workspace's own, what several
/// tests share) names none.
fn holders(files: &[String], root: &Path, packages: &[Package]) -> BTreeSet<String> {
    let depth = |p: &Path| p.components().count();
    files
        .iter()
        .filter_map(|f| {
            let file = root.join(f);
            packages
                .iter()
                .flat_map(|p| p.tests.iter().chain([&p.dir]).map(move |d| (d, &p.name)))
                .filter(|(d, _)| file.starts_with(d))
                .max_by_key(|(d, _)| depth(d))
                .map(|(_, name)| name.clone())
        })
        .collect()
}

fn git(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(crate::root())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The files that differ from `since`, or from the nearest of [`BASES`], those not committed yet among them. `None` without
/// git or without any of these branches (a machine of GitHub has one commit).
pub(crate) fn changed_files(since: Option<&str>) -> Option<Vec<String>> {
    let bases = since.map_or(BASES.to_vec(), |b| vec![b]);
    let near = bases
        .iter()
        .filter_map(|b| {
            let base = git(&["merge-base", "HEAD", b])?.trim().to_string();
            let since = git(&["rev-list", "--count", &format!("{base}..HEAD")])?;
            Some((since.trim().parse::<u64>().ok()?, base))
        })
        .min()?;
    let mut names = git(&["diff", "--name-only", "-z", &near.1])?;
    names.push_str(&git(&["ls-files", "--others", "--exclude-standard", "-z"])?);
    Some(
        names
            .split('\0')
            .filter(|n| !n.is_empty())
            .map(String::from)
            .collect(),
    )
}

/// `config` (`.config/nextest.toml`) with the tests of `changed` before all, then those of the crates above
/// them. The first setting that a test matches is the one it gets: these come before the file's own.
fn with_order(config: &str, changed: &BTreeSet<String>) -> String {
    let any = |of: &str| {
        let each: Vec<_> = changed.iter().map(|n| format!("{of}({n})")).collect();
        each.join(" | ")
    };
    let rule = |filter: String, priority: u8| {
        format!("[[profile.ci.overrides]]\nfilter = '{filter}'\npriority = {priority}\n\n")
    };
    let order = rule(any("package"), 90) + &rule(any("rdeps"), 80);
    let at = config.find("[[profile.ci.overrides]]").unwrap_or(config.len());
    let (before, after) = config.split_at(at);
    format!("{before}{order}{after}")
}

/// The nextest configuration that runs what changed first; `None` when nothing tells what did, or nothing did.
pub fn config(since: Option<&str>) -> Result<Option<PathBuf>, String> {
    let Some(files) = changed_files(since) else {
        // (a branch named by hand that git does not know is a mistake to say)
        return since.map_or(Ok(None), |b| {
            Err(format!("ci: git finds no `{b}` that this work comes from"))
        });
    };
    let metadata = crate::metadata()?;
    let changed = holders(&files, &crate::root(), &read_packages(&metadata));
    if changed.is_empty() {
        return Ok(None);
    }
    let names: Vec<&str> = changed.iter().map(String::as_str).collect();
    eprintln!(
        "first, the tests of {}, then of the crates above",
        names.join(", ")
    );
    let own = crate::root().join(".config/nextest.toml");
    let text = std::fs::read_to_string(&own).map_err(|e| format!("{}: {e}", own.display()))?;
    let target = metadata["target_directory"]
        .as_str()
        .ok_or("cargo metadata: no target_directory")?;
    let out = Path::new(target).join("nextest-changed-first.toml");
    std::fs::create_dir_all(target)
        .and_then(|()| std::fs::write(&out, with_order(&text, &changed)))
        .map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn packages() -> Vec<Package> {
        let package = |name: &str, dir: &str, src: &str| {
            json!({"name": name, "manifest_path": format!("/w/{dir}/Cargo.toml"),
                "targets": [{"src_path": format!("/w/{src}")}]})
        };
        read_packages(&json!({"packages": [
            package("engine", "crates/engine", "crates/engine/src/lib.rs"),
            package("engine-tests", "crates/engine-tests", "crates/engine/tests/files/main.rs"),
            package("scan", "crates/scan", "crates/scan/src/lib.rs"),
        ]}))
    }

    #[test]
    fn a_changed_file_names_the_crate_that_builds_it() {
        let of = |f: &str| {
            let names = holders(&[f.to_string()], Path::new("/w"), &packages());
            names.into_iter().collect::<Vec<_>>().join(",")
        };
        assert_eq!(of("crates/engine/src/a/b.rs"), "engine");
        // the engine's integration tests are built by a package of their own
        assert_eq!(of("crates/engine/tests/files/save.rs"), "engine-tests");
        assert_eq!(of("crates/scan/Cargo.toml"), "scan");
        assert_eq!(of("Cargo.lock"), "");
    }

    /// The order is added to the file's settings, before them, and takes none away.
    #[test]
    fn the_order_leaves_the_other_settings() {
        let own = std::fs::read_to_string(crate::root().join(".config/nextest.toml")).unwrap();
        let changed = BTreeSet::from(["scan".to_string(), "model".to_string()]);
        let text = with_order(&own, &changed);
        let at = |t: &str| text.find(t).unwrap_or_else(|| panic!("no {t}"));
        assert!(
            at("filter = 'package(model) | package(scan)'") < at("filter = 'rdeps(model) | rdeps(scan)'")
        );
        let first_own = own.split("[[profile.ci.overrides]]\n").nth(1).unwrap();
        assert!(at("rdeps(model)") < at(first_own));
        let without: String = text
            .lines()
            .filter(|l| own.contains(l))
            .map(|l| format!("{l}\n"))
            .collect();
        assert!(own.lines().all(|l| without.contains(l)));
    }
}

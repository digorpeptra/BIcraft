//! The parts the gate's tests are shared out in, one GitHub machine each (`cargo xtask ci test --part NAME`,
//! docs/dev/checks.md "The tests in parts").
//!
//! Role: group command (test)
//!
//! A part is some packages of the workspace, so that its machine compiles only those and what is below them:
//! one build archived for all the machines would have every one wait for the whole build first. What runs in
//! all the parts together is what runs without them:
//!
//! - one part holds every package that no other names, so a new crate is in it without a word here;
//! - `cargo` turns on the features that the packages it builds ask for: alone, a part's crates would be
//!   compiled with fewer than in the whole workspace, and a test behind a feature would be gone unseen.
//!   [`arguments`] names the ones that are missing.

use std::collections::{BTreeMap, BTreeSet};

/// One machine's share of the tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub name: &'static str,
    /// Empty for the part of everything the others do not name.
    pub packages: &'static [&'static str],
    /// `(n, of)`: the `n`th of `of` machines that share these packages.
    pub slice: Option<(u8, u8)>,
}

pub const PARTS: &[Part] = &[
    Part {
        name: "engine-1",
        packages: &["bicraft-engine"],
        slice: Some((1, 2)),
    },
    Part {
        name: "engine-2",
        packages: &["bicraft-engine"],
        slice: Some((2, 2)),
    },
    Part {
        name: "engine-tests",
        packages: &["bicraft-engine-tests"],
        slice: None,
    },
    // the crates above the engine; the scan kernel's tests beside them, since `cargo` turns a feature on
    // only in a crate that is built here or named by one that is
    Part {
        name: "apps",
        packages: &[
            "bicraft-cli",
            "bicraft-desktop",
            "bicraft-lsp",
            "bicraft-mcp",
            "bicraft-scan",
            "bicraft-ui",
            "bicraft-web",
            "xtask",
        ],
        slice: None,
    },
    // the crates below the engine, which this machine does not compile
    Part {
        name: "rest",
        packages: &[],
        slice: None,
    },
];

pub fn find(name: &str) -> Result<&'static Part, String> {
    PARTS.iter().find(|p| p.name == name).ok_or_else(|| {
        let names: Vec<_> = PARTS.iter().map(|p| p.name).collect();
        format!("ci: no part `{name}` (there are {})", names.join(", "))
    })
}

/// The `cargo` arguments that select the packages of `part`.
fn packages(part: &Part) -> Vec<String> {
    let each = |flag: &str, names: BTreeSet<&str>| -> Vec<String> {
        names
            .iter()
            .flat_map(|n| [flag.to_string(), (*n).to_string()])
            .collect()
    };
    if part.packages.is_empty() {
        let mut args = vec!["--workspace".to_string()];
        let named = PARTS.iter().flat_map(|p| p.packages).copied().collect();
        args.extend(each("--exclude", named));
        args
    } else {
        each("-p", part.packages.iter().copied().collect())
    }
}

/// Whether the doctests run in `part`: all of them in one, that of the crates above the engine, which has
/// compiled every library but those few that nothing uses.
pub fn holds_doctests(part: &Part) -> bool {
    part.packages.contains(&"bicraft-cli")
}

type Features = BTreeMap<String, BTreeSet<String>>;

/// The features of each crate of the workspace in the output of `cargo tree --prefix none -f '{p}|{f}'`.
fn read_features(tree: &str) -> Features {
    let mut out = Features::new();
    for line in tree.lines() {
        let Some((package, features)) = line.split_once('|') else {
            continue;
        };
        let name = package.split(' ').next().unwrap_or_default();
        // (a crate of the workspace is named with its folder)
        if !package.contains(" (") || !(name.starts_with("bicraft-") || name == "xtask") {
            continue;
        }
        // (`(*)` after a crate whose dependencies were listed above)
        let features = features.trim_end().trim_end_matches("(*)").trim();
        out.entry(name.to_string())
            .or_default()
            .extend(features.split(',').filter(|f| !f.is_empty()).map(String::from));
    }
    out
}

/// `crate/feature` for each feature that a crate of `part` has in `whole` and not in `part`.
fn missing(whole: &Features, part: &Features) -> Vec<String> {
    let of = |(name, own): (&String, &BTreeSet<String>)| -> Vec<String> {
        let all = whole.get(name).cloned().unwrap_or_default();
        all.difference(own).map(|f| format!("{name}/{f}")).collect()
    };
    part.iter().flat_map(of).collect()
}

fn features_of(selection: &[String]) -> Result<Features, String> {
    let mut c = crate::cargo();
    c.args([
        "tree",
        // (GitHub's workflows ask for colours, which would be read as part of a feature)
        "--color",
        "never",
        "-e",
        "normal,build,dev",
        "--prefix",
        "none",
        "-f",
        "{p}|{f}",
    ]);
    c.args(selection);
    let out = c.output().map_err(|e| format!("cargo tree: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo tree: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(read_features(&String::from_utf8_lossy(&out.stdout)))
}

/// The `cargo` arguments that build the tests of `part` as a build of the whole workspace does: its
/// packages, and the features the others would have turned on.
pub fn arguments(part: &Part) -> Result<Vec<String>, String> {
    let whole = features_of(&["--workspace".to_string()])?;
    let mut args = packages(part);
    let add = missing(&whole, &features_of(&args)?);
    if !add.is_empty() {
        args.extend(["--features".to_string(), add.join(",")]);
        let left = missing(&whole, &features_of(&args)?);
        if !left.is_empty() {
            return Err(format!(
                "ci: part `{}` stays without {}",
                part.name,
                left.join(", ")
            ));
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each package is on the machines of one part, and all its slices are there.
    #[test]
    fn the_parts_share_out_every_test_once() {
        let rest = PARTS.iter().filter(|p| p.packages.is_empty()).count();
        assert_eq!(rest, 1, "one part holds what the others do not name");
        let mut slices: BTreeMap<&[&str], Vec<(u8, u8)>> = BTreeMap::new();
        for p in PARTS {
            slices
                .entry(p.packages)
                .or_default()
                .push(p.slice.unwrap_or((1, 1)));
        }
        for (packages, s) in &slices {
            let whole: Vec<_> = (1..=s[0].1).map(|n| (n, s[0].1)).collect();
            assert_eq!(*s, whole, "{packages:?}");
        }
        let mut seen = BTreeSet::new();
        for name in slices.keys().copied().flatten() {
            assert!(seen.insert(name), "{name} is in two parts");
        }
    }

    /// A part left out of the workflow is a part nobody runs, on a gate that stays green.
    #[test]
    fn the_workflow_runs_every_part() {
        let path = crate::root().join(".github/workflows/tests.yml");
        let text = std::fs::read_to_string(&path).unwrap();
        let line = text
            .lines()
            .find_map(|l| l.trim().strip_prefix("part: ["))
            .expect("the list of the parts");
        let listed: Vec<_> = line.trim_end_matches(']').split(',').map(str::trim).collect();
        assert_eq!(listed, PARTS.iter().map(|p| p.name).collect::<Vec<_>>());
    }

    /// The doctests run once, whatever the parts become.
    #[test]
    fn one_part_runs_the_doctests() {
        assert_eq!(PARTS.iter().filter(|p| holds_doctests(p)).count(), 1);
    }

    #[test]
    fn a_part_gets_the_features_the_workspace_turns_on() {
        let whole = read_features(
            "bicraft-engine v1.0.0 (/w/engine)|fake-endpoints\nbicraft-scan v1.0.0 (/w/scan)|count-work,drawn-seams (*)\n\
             serde v1.0.0|derive\nxtask v1.0.0 (/w/xtask)|",
        );
        let part =
            read_features("bicraft-engine v1.0.0 (/w/engine)|\nbicraft-scan v1.0.0 (/w/scan)|drawn-seams");
        assert_eq!(
            missing(&whole, &part),
            ["bicraft-engine/fake-endpoints", "bicraft-scan/count-work"]
        );
        assert!(missing(&whole, &whole).is_empty());
    }
}

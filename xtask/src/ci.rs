//! `cargo xtask ci`: the gate (docs/dev/checks.md, "The gate"), and `cargo xtask heavy`, its nightly complement.
//!
//! The gate runs in groups so the GitHub jobs can run them side by side:
//!
//! - `lint`: fmt --check, conflicts (no git conflict marker), layers, docs, module-docs (every
//!   non-test module has its `//!` role line and Role line), temp-dirs (temporary folders come from the
//!   guards that remove them), messages (errors' texts can be read), assets, lang (the
//!   interface's catalogue files), profiles, clippy -D warnings, a check of the cargo-fuzz targets;
//! - `test`: the tests, with cargo-nextest when it is installed (`cargo test` otherwise), then
//!   the doctests; the heavy tests of [`crate::heavy`] are left out;
//! - `webui`: the wasm32 check of the browser app.
//!
//! `cargo xtask ci` alone runs all three. Every step prints its duration in the summary. The tests of
//! what changed run first ([`crate::first`]); GitHub's machines share them out ([`crate::parts`]).

use std::time::{Duration, Instant};

use crate::{cargo, first, heavy, parts, run, work_counts};

/// The cargo-nextest version CI installs (`.config/nextest.toml` recommends the same).
pub const NEXTEST_VERSION: &str = "0.9.150";

type StepFn = fn(&Options) -> Result<(), String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Lint,
    Test,
    Webui,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Options {
    lint: bool,
    test: bool,
    webui: bool,
    /// Force `cargo test` even when cargo-nextest is installed.
    no_nextest: bool,
    /// One machine's share of the tests, instead of all.
    part: Option<&'static parts::Part>,
    /// The branch that what changed is measured from ([`first`]).
    since: Option<String>,
    /// Only the tests of this nextest filter, and no doctest.
    only: Option<String>,
}

const STEPS: &[(&str, Group, StepFn)] = &[
    ("fmt", Group::Lint, |_| {
        crate::run_cargo(&["fmt", "--all", "--", "--check"])
    }),
    ("conflicts", Group::Lint, |_| crate::conflicts::cmd()),
    ("layers", Group::Lint, |_| crate::cmd_layers()),
    ("docs", Group::Lint, |_| crate::docs_check::cmd()),
    ("module-docs", Group::Lint, |_| crate::codemap::modules::cmd(&[])),
    ("temp-dirs", Group::Lint, |_| crate::temp_dirs::cmd()),
    ("messages", Group::Lint, |_| crate::messages::cmd(&[])),
    ("assets", Group::Lint, |_| crate::assets::cmd()),
    ("lang", Group::Lint, |_| crate::lang::cmd(&["--check".into()])),
    ("profiles", Group::Lint, |_| {
        crate::profiles::check()?;
        crate::doctest_crates::check()
    }),
    ("clippy", Group::Lint, |_| {
        crate::run_cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--all-features",
            "--",
            "-D",
            "warnings",
        ])
    }),
    // `fuzz/` is its own workspace, outside the clippy step: check that its targets still compile
    // against the crates and that its lock file still matches them (docs/dev/checks.md, "The cargo-fuzz targets").
    ("fuzz", Group::Lint, |_| {
        crate::run_cargo(&[
            "check",
            "--manifest-path",
            "fuzz/Cargo.toml",
            "--all-targets",
            "--locked",
        ])
    }),
    ("test", Group::Test, test),
    ("doctests", Group::Test, doctests),
    ("webui", Group::Webui, |_| crate::webui::check()),
];

pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let mut value = || {
            let v = args.next().cloned();
            v.ok_or_else(|| format!("ci: `{a}` needs a value"))
        };
        match a.as_str() {
            "--part" => o.part = Some(parts::find(&value()?)?),
            "--only" => o.only = Some(value()?),
            "--since" => o.since = Some(value()?),
            "lint" => o.lint = true,
            "test" => o.test = true,
            "webui" => o.webui = true,
            "all" => (o.lint, o.test, o.webui) = (true, true, true),
            "--no-nextest" => o.no_nextest = true,
            other => {
                return Err(format!(
                    "ci: unknown argument `{other}` (expected lint, test, webui, all, --part NAME, --only FILTER, --since BRANCH or --no-nextest)"
                ));
            }
        }
    }
    if !(o.lint || o.test || o.webui) {
        (o.lint, o.test, o.webui) = (true, true, true);
    }
    if o.no_nextest && (o.part.is_some() || o.only.is_some()) {
        return Err("ci: --part and --only need cargo-nextest".into());
    }
    Ok(o)
}

fn selected(o: &Options, g: Group) -> bool {
    match g {
        Group::Lint => o.lint,
        Group::Test => o.test,
        Group::Webui => o.webui,
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let o = parse(args)?;
    let steps: Vec<_> = STEPS.iter().filter(|(_, g, _)| selected(&o, *g)).collect();
    let total = Instant::now();
    let mut done: Vec<(&str, Duration)> = Vec::new();
    for (name, _, f) in &steps {
        eprintln!("\n=== ci: {name} ===");
        let start = Instant::now();
        let result = f(&o);
        let took = start.elapsed();
        if let Err(e) = result {
            println!("\nCI summary:");
            for (d, t) in &done {
                println!("  ok    {d:<9} {}", secs(*t));
            }
            println!("  FAIL  {name:<9} {}: {e}", secs(took));
            for (n, _, _) in steps.iter().skip(done.len() + 1) {
                println!("  skip  {n}");
            }
            return Err(format!("ci failed at `{name}`"));
        }
        done.push((name, took));
    }
    println!("\nCI summary:");
    for (d, t) in &done {
        println!("  ok    {d:<9} {}", secs(*t));
    }
    println!("all {} steps passed in {}", done.len(), secs(total.elapsed()));
    Ok(())
}

fn secs(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 60 {
        format!("{}m{:02}s", s / 60, s % 60)
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
}

/// Whether `cargo nextest` runs here.
pub fn nextest_installed() -> bool {
    cargo()
        .args(["nextest", "--version"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn use_nextest(no_nextest: bool) -> bool {
    if no_nextest {
        return false;
    }
    if nextest_installed() {
        return true;
    }
    eprintln!(
        "note: cargo-nextest is not installed (cargo install cargo-nextest --version {NEXTEST_VERSION} --locked); \
         running the tests with cargo test"
    );
    false
}

/// What a nextest run builds: every target but the examples. They hold no test, each would link
/// its crate and all those below it, and clippy (`--all-targets`) checks that they compile.
const TEST_TARGETS: &[&str] = &["--lib", "--bins", "--tests"];

/// A cargo command that runs tests. They neither fill nor read the caches of the person whose machine
/// it is: what a slow load left there answered the next run of a test that waits for that load. And a
/// visual has a minute instead of five seconds: on a busy machine its refusal was compared with data.
fn test_cargo() -> std::process::Command {
    let mut c = cargo();
    test_env(&mut c);
    c
}

/// The environment of [`test_cargo`].
pub(crate) fn test_env(c: &mut std::process::Command) {
    for cache in [
        "BICRAFT_TABLE_CACHE",
        "BICRAFT_AGG_CACHE",
        "BICRAFT_REFRESH_CACHE",
    ] {
        c.env(cache, "off");
    }
    c.env("BICRAFT_VISUAL_SECONDS", "60");
    // thousands of projects are written, which no power cut concerns: a save does not wait for the disk
    c.env("BICRAFT_TEST_UNSYNCED", "1");
}

/// The workspace tests without the heavy ones, or one part of them.
fn test(o: &Options) -> Result<(), String> {
    let nextest = use_nextest(o.no_nextest);
    if !nextest && (o.part.is_some() || o.only.is_some()) {
        return Err("--part and --only need cargo-nextest".into());
    }
    if nextest {
        let mut filter = heavy::exclude_filter();
        let mut what = "<not heavy>".to_string();
        if let Some(only) = &o.only {
            filter = format!("({filter}) & ({only})");
            what = format!("{what} & {only}");
        }
        let mut c = test_cargo();
        c.args(["nextest", "run"]);
        let selection = match o.part {
            Some(p) => {
                // (`--lib` is refused where no package has a library; `--tests` is every target with tests)
                c.arg("--tests");
                parts::arguments(p)?
            }
            None => {
                c.args(TEST_TARGETS);
                vec!["--workspace".to_string()]
            }
        };
        c.args(&selection);
        c.args(["--profile", "ci", "--no-tests", "warn", "-E", &filter]);
        match o.part {
            Some(parts::Part {
                slice: Some((n, of)), ..
            }) => {
                c.args(["--partition", &format!("slice:{n}/{of}")]);
            }
            Some(_) => {}
            None => {
                if let Some(order) = first::config(o.since.as_deref())? {
                    c.arg("--config-file").arg(order);
                }
            }
        }
        let what = format!("cargo nextest run {} --profile ci -E {what}", selection.join(" "));
        run(c, &what)
    } else {
        let mut args: Vec<String> = ["test", "--workspace", "--", "--quiet"]
            .map(String::from)
            .to_vec();
        args.extend(heavy::skip_args());
        let mut c = test_cargo();
        c.args(&args);
        run(c, "cargo test --workspace -- --skip <heavy>")
    }
}

/// nextest does not run doctests; `cargo test` (the fallback) already did.
fn doctests(o: &Options) -> Result<(), String> {
    if !use_nextest(o.no_nextest) {
        eprintln!("doctests: run by cargo test above");
        return Ok(());
    }
    if o.only.is_some() {
        eprintln!("doctests: none with --only");
        return Ok(());
    }
    if o.part.is_some_and(|p| !parts::holds_doctests(p)) {
        eprintln!("doctests: in another part");
        return Ok(());
    }
    crate::run_cargo(&["test", "--workspace", "--doc", "--", "--quiet"])
}

/// `cargo xtask heavy [--list | --filter-out | --part N/M]`: the heavy tests only, then the desktop's
/// screenshot tests when a GPU adapter is there (docs/dev/checks.md, "The nightly run", nightly workflow). `--part`
/// runs one
/// share of it ([`heavy::share`]). `--list` prints them; `--filter-out` prints the nextest filter of every other test (the MSRV job of ci.yml
/// runs nextest itself).
pub fn cmd_heavy(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--filter-out") {
        println!("{}", heavy::exclude_filter());
        return Ok(());
    }
    if args.iter().any(|a| a == "--list") {
        for t in heavy::HEAVY {
            println!(
                "{}  {}\n    heavy: {}\n    gate: {}",
                t.package, t.test, t.why, t.covered_by
            );
        }
        for r in heavy::LONG_RUNS {
            let env: Vec<String> = r.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!("{}  {}  ({})", r.package, r.filter, env.join(" "));
        }
        return Ok(());
    }
    let (runs, rest) = match args {
        [] => heavy::share(1, 1),
        [flag, part] if flag == "--part" => part
            .split_once('/')
            .and_then(|(n, of)| Some((n.parse().ok()?, of.parse().ok()?)))
            .filter(|&(n, of)| (1..=of).contains(&n))
            .map(|(n, of)| heavy::share(n, of))
            .ok_or_else(|| format!("heavy: `{part}` is no part (expected N/M, as 1/3)"))?,
        _ => {
            return Err(format!(
                "heavy: unknown arguments `{}` (expected --list, --filter-out or --part N/M)",
                args.join(" ")
            ));
        }
    };
    if !nextest_installed() {
        return Err(format!(
            "heavy: needs cargo-nextest (cargo install cargo-nextest --version {NEXTEST_VERSION} --locked)"
        ));
    }
    let mut failed = Vec::new();
    if rest && !heavy::HEAVY.is_empty() {
        let mut c = test_cargo();
        c.args(["nextest", "run", "--workspace"]);
        c.args(TEST_TARGETS);
        c.args(["--profile", "heavy", "-E", &heavy::include_filter()]);
        if let Err(e) = run(c, "cargo nextest run --workspace --profile heavy -E <heavy>") {
            failed.push(e);
        }
    }
    for r in &runs {
        let mut c = test_cargo();
        c.envs(r.env.iter().copied());
        // `--workspace` with a package filter, not `-p`: the build is the gate's (same features),
        // so it is compiled once for all the runs.
        let filter = format!("package({}) & ({})", r.package, r.filter);
        c.args(["nextest", "run", "--workspace"]);
        c.args(TEST_TARGETS);
        c.args(["--profile", "heavy", "-E", &filter]);
        let env: Vec<String> = r.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let what = format!("{} cargo nextest run --workspace -E '{filter}'", env.join(" "));
        if let Err(e) = run(c, &what) {
            failed.push(e);
        }
    }
    if !rest {
        println!("heavy: {} long run(s) asked, {} failed", runs.len(), failed.len());
        return told(&failed);
    }
    // (after the tests: a build of its own)
    let instructions = work_counts::counted_instructions(false).unwrap_or_else(|e| {
        failed.push(e);
        "the engine's instructions grew".into()
    });
    let gpu = match gpu_shots() {
        Ok(GpuShots::Passed) => "the desktop's screenshot tests passed",
        Ok(GpuShots::Skipped) => "gpu-shots skipped (no GPU adapter)",
        Err(e) => {
            failed.push(e);
            "the desktop's screenshot tests failed"
        }
    };
    if failed.is_empty() {
        println!(
            "heavy: {} heavy test(s) and {} long run(s) passed; {instructions}; {gpu}",
            heavy::HEAVY.len(),
            runs.len()
        );
    }
    told(&failed)
}

/// An error that names the runs that failed, if any.
fn told(failed: &[String]) -> Result<(), String> {
    if failed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "heavy: {} run(s) failed:\n  {}",
        failed.len(),
        failed.join("\n  ")
    ))
}

/// What `gpu-shots` did.
enum GpuShots {
    Passed,
    Skipped,
}

/// The desktop app's screenshot tests (`bicraft-desktop --features gpu-tests`, about 130 tests
/// drawn with wgpu), when wgpu finds an adapter here. They build first (a build failure is a
/// failure); then `tests::gpu_adapter_probe` runs alone, and when it fails the step is skipped
/// with a note instead of failing on a machine without a GPU or a software adapter. Eight tests
/// at a time (`.config/nextest.toml`, test group `wgpu`). `--workspace` with a package filter,
/// as the long runs: the build is mostly the heavy run's.
fn gpu_shots() -> Result<GpuShots, String> {
    const ARGS: [&str; 8] = [
        "nextest",
        "run",
        "--workspace",
        "--features",
        "bicraft-desktop/gpu-tests",
        "--profile",
        "heavy",
        "-E",
    ];
    let mut c = cargo();
    c.args(ARGS).arg("package(bicraft-desktop)").arg("--no-run");
    run(
        c,
        "cargo nextest run --workspace --features bicraft-desktop/gpu-tests --no-run",
    )?;
    let probe = cargo()
        .args(ARGS)
        .arg("package(bicraft-desktop) & test(=tests::gpu_adapter_probe)")
        .output()
        .is_ok_and(|o| o.status.success());
    if !probe {
        println!("gpu-shots: skipped, no GPU adapter");
        return Ok(GpuShots::Skipped);
    }
    let mut c = cargo();
    c.args(ARGS).arg("package(bicraft-desktop)");
    run(
        c,
        "cargo nextest run --workspace --features bicraft-desktop/gpu-tests --profile heavy -E 'package(bicraft-desktop)'",
    )?;
    Ok(GpuShots::Passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn no_group_means_all() {
        let o = parse(&[]).unwrap();
        assert!(o.lint && o.test && o.webui && !o.no_nextest);
        assert_eq!(parse(&args(&["all"])).unwrap(), o);
    }

    #[test]
    fn groups_select_their_steps() {
        let o = parse(&args(&["lint"])).unwrap();
        let names: Vec<_> = STEPS
            .iter()
            .filter(|(_, g, _)| selected(&o, *g))
            .map(|(n, _, _)| *n)
            .collect();
        assert_eq!(
            names,
            [
                "fmt",
                "conflicts",
                "layers",
                "docs",
                "module-docs",
                "temp-dirs",
                "messages",
                "assets",
                "lang",
                "profiles",
                "clippy",
                "fuzz"
            ]
        );
        let o = parse(&args(&["test", "--no-nextest"])).unwrap();
        assert!(o.test && !o.lint && !o.webui && o.no_nextest);
    }

    #[test]
    fn unknown_arguments_are_errors() {
        assert!(parse(&args(&["--heavy"])).is_err());
        assert!(parse(&args(&["tests"])).is_err());
        assert!(parse(&args(&["test", "--part"])).is_err());
        assert!(parse(&args(&["test", "--part", "none"])).is_err());
    }

    #[test]
    fn durations_read_well() {
        assert_eq!(secs(Duration::from_millis(1500)), "1.5s");
        assert_eq!(secs(Duration::from_secs(125)), "2m05s");
    }

    /// A save of a published program waits for the disk: only tests ask for the feature that lets it not.
    #[test]
    fn only_tests_may_leave_their_files_to_the_system() {
        let metadata = crate::metadata().unwrap();
        let mut asked = Vec::new();
        for p in metadata["packages"].as_array().unwrap() {
            for d in p["dependencies"].as_array().unwrap() {
                let on = d["features"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f == "unsynced-tests");
                if on {
                    asked.push(p["name"].as_str().unwrap());
                    assert_eq!(d["kind"], "dev", "{}", p["name"]);
                }
            }
            let through = p["features"].to_string().contains("unsynced-tests");
            assert!(!through || p["name"] == "bicraft-env", "{}", p["name"]);
        }
        assert!(!asked.is_empty(), "no test asks for it");
    }
}

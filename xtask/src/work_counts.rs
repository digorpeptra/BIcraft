//! `cargo xtask work-counts`: what some sixty questions cost the DAX evaluator, against the reviewed
//! counts (docs/dev/checks.md, "The engine's work, counted").
//!
//! - without option: the test of the ordinary suite, `work_counts` of `bicraft-engine-tests`;
//! - `--accept`: writes what the questions cost now in `counts.txt`, for a reviewer to read;
//! - `--instructions`: counts the processor's instructions for each question in an optimised build,
//!   under valgrind's callgrind, against `instructions.txt` (`--accept` writes it). The nightly run
//!   does it too ([`crate::ci::cmd_heavy`]). Linux with valgrind only: elsewhere it says so.
//!   Another compiler or processor family writes other instructions: they are then not compared.
//!
//! Role: measure query (cli)

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

const USAGE: &str = "usage: cargo xtask work-counts [--instructions] [--accept]";

const FOLDER: &str = "crates/engine/tests/work_counts";

/// The function of the test that answers a question, and nothing else. Its whole name: callgrind writes
/// a file after each call for no other pattern.
const COUNTED: &str = "work_counts::answered_and_counted";

/// Instructions over which a question costs more: a tenth, and more than these.
const SLACK: u64 = 200_000;

pub fn cmd(args: &[String]) -> Result<(), String> {
    let (mut accept, mut instructions) = (false, false);
    for a in args {
        match a.as_str() {
            "--accept" => accept = true,
            "--instructions" => instructions = true,
            _ => return Err(format!("work-counts: unknown argument `{a}`\n{USAGE}")),
        }
    }
    if instructions {
        println!("{}", counted_instructions(accept)?);
        return Ok(());
    }
    let mut c = crate::cargo();
    c.args(["test", "-p", "bicraft-engine-tests", "--test", "work_counts"]);
    c.args(["--", "--nocapture"]);
    if accept {
        c.env("BICRAFT_WORK_COUNTS", "accept");
    }
    crate::run(c, "cargo test -p bicraft-engine-tests --test work_counts")
}

/// The instructions of each question against `instructions.txt`, or written there; what was done, in
/// words.
pub fn counted_instructions(accept: bool) -> Result<String, String> {
    let there = |c: &mut Command| {
        c.stdout(Stdio::null()).stderr(Stdio::null());
        c.status().is_ok_and(|s| s.success())
    };
    if !cfg!(target_os = "linux") || !there(Command::new("valgrind").arg("--version")) {
        return Ok("instructions not counted (Linux with valgrind only)".into());
    }
    let test = built()?;
    let dir = bicraft_env::scratch::Scratch::new("work-instructions").map_err(|e| e.to_string())?;
    let dir = dir.path();
    let mut c = Command::new("valgrind");
    c.args(["--tool=callgrind", "--collect-atstart=no"]);
    c.arg(format!("--toggle-collect={COUNTED}"));
    c.arg(format!("--dump-after={COUNTED}"));
    c.arg(format!("--callgrind-out-file={}", dir.join("out").display()));
    // (alone: the other tests of that program have limits of time, which valgrind's pace goes past, and would be counted too)
    c.arg(test).args([
        "--exact",
        "no_question_costs_a_tenth_more_than_the_reviewed_counts",
    ]);
    c.env("BICRAFT_WORK_COUNTS", "instructions");
    c.current_dir(crate::root().join("crates/engine-tests"));
    crate::run(c, "valgrind --tool=callgrind work_counts")?;

    let folder = crate::root().join(FOLDER);
    let read = |name: &str| {
        let p = folder.join(name);
        std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))
    };
    // (the file the test reads: that of the engine it asks)
    let old = bicraft_env::var("BICRAFT_BATCH").is_ok_and(|v| v == "0");
    let names = questions(&read(if old { "counts.txt" } else { "counts_by_blocks.txt" })?);
    let now = dumped(dir, names.len())?;
    let by = compiler()?;
    if accept {
        let p = folder.join("instructions.txt");
        std::fs::write(&p, written(&by, &names, &now)).map_err(|e| format!("{}: {e}", p.display()))?;
        return Ok(format!("instructions of {} questions written", names.len()));
    }
    let was = read("instructions.txt")?;
    if !was.lines().any(|l| l == format!("by {by}")) {
        return Ok(format!(
            "instructions not compared: counted by another compiler than {by}"
        ));
    }
    let red = costs_more(&was, &names, &now);
    if red.is_empty() {
        return Ok(format!(
            "no question of {} takes a tenth more instructions",
            names.len()
        ));
    }
    Err(format!(
        "work-counts: {} questions take over a tenth more instructions than {FOLDER}/instructions.txt \
         says:\n  {}\nIf the change is worth it: cargo xtask work-counts --instructions --accept",
        red.len(),
        red.join("\n  ")
    ))
}

/// The test built as the programs are but for the link-time optimisation, with the names of its
/// functions; its path.
fn built() -> Result<PathBuf, String> {
    let mut c = crate::cargo();
    c.args(["test", "--release", "--no-run", "-p", "bicraft-engine-tests"]);
    c.args(["--test", "work_counts", "--message-format=json"]);
    c.env("CARGO_PROFILE_RELEASE_STRIP", "false");
    c.env("CARGO_PROFILE_RELEASE_LTO", "off");
    c.env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "8");
    eprintln!("$ cargo test --release --no-run -p bicraft-engine-tests --test work_counts");
    let out = c
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err("work-counts: the test does not build".into());
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| m["target"]["name"] == "work_counts")
        .find_map(|m| m["executable"].as_str().map(PathBuf::from))
        .ok_or_else(|| "work-counts: cargo names no test binary".into())
}

/// `rustc 1.99.1 (…) x86_64`: what the instructions depend on beside the source.
fn compiler() -> Result<String, String> {
    let out = Command::new("rustc")
        .arg("--version")
        .output()
        .map_err(|e| format!("rustc: {e}"))?;
    let version = String::from_utf8_lossy(&out.stdout);
    Ok(format!("{} {}", version.trim(), std::env::consts::ARCH))
}

/// The questions of a file of counts in its order, each under its model.
fn questions(counts: &str) -> Vec<String> {
    let mut model = "";
    let mut all = Vec::new();
    for l in counts.lines() {
        if let Some(title) = l.strip_prefix("== ") {
            model = title.split(' ').next().unwrap_or(title);
        } else if !model.is_empty()
            && !l.starts_with(' ')
            && let Some((name, _)) = l.split_once(':')
        {
            all.push(format!("{model}, {name}"));
        }
    }
    all
}

/// The instructions of the `n` questions, from the file callgrind wrote after each.
fn dumped(dir: &Path, n: usize) -> Result<Vec<u64>, String> {
    let of = |i: usize| {
        let p = dir.join(format!("out.{i}"));
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        text.lines()
            .find_map(|l| l.strip_prefix("totals: ")?.trim().parse().ok())
            .ok_or_else(|| format!("{}: no total", p.display()))
    };
    if dir.join(format!("out.{}", n + 1)).exists() {
        return Err(format!("work-counts: more answers than the {n} questions"));
    }
    (1..=n).map(of).collect()
}

fn written(by: &str, names: &[String], now: &[u64]) -> String {
    let mut out = format!(
        "# The processor's instructions for each question of counts_by_blocks.txt, by cargo xtask work-counts\n\
         # --instructions --accept (docs/dev/checks.md, \"The engine's work, counted\").\nby {by}\n\n"
    );
    for (name, n) in names.iter().zip(now) {
        out.push_str(&format!("{name}: {n}\n"));
    }
    out
}

/// The questions that take over a tenth more instructions than `was` says. Questions of one name are
/// told apart by their order.
fn costs_more(was: &str, names: &[String], now: &[u64]) -> Vec<String> {
    let mut known: Vec<(&str, u64)> = was
        .lines()
        .filter_map(|l| l.rsplit_once(": "))
        .filter_map(|(name, n)| Some((name, n.parse().ok()?)))
        .collect();
    let mut red = Vec::new();
    for (name, now) in names.iter().zip(now) {
        let Some(at) = known.iter().position(|(k, _)| k == name) else {
            red.push(format!("{name}: {now}, never counted"));
            continue;
        };
        let (_, was) = known.remove(at);
        if *now > was.saturating_add((was / 10).max(SLACK)) {
            let times = *now as f64 / was.max(1) as f64;
            red.push(format!("{name}: {was} before, {now} after ({times:.2} times)"));
        }
    }
    red
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_red_by_its_own_count() {
        let counts = "# a: b\n\n== star seed 0 rows 9\n\nQ1 x: fast scans 1\n    EVALUATE a: b\n\
                      two:\n    EVALUATE T\ntwo: fast scans 2\n    EVALUATE U\n";
        let names = questions(counts);
        assert_eq!(names, ["star, Q1 x", "star, two", "star, two"]);
        let was = written("rustc", &names, &[10_000_000, 20_000_000, 90_000_000]);
        assert!(costs_more(&was, &names, &[10_900_000, 20_000_000, 90_000_000]).is_empty());
        let red = costs_more(&was, &names, &[10_000_000, 30_000_000, 90_000_000]);
        assert_eq!(red.len(), 1);
        assert!(red[0].starts_with("star, two: 20000000 before"), "{red:?}");
    }
}

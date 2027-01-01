//! `cargo xtask ui-speed --base REV [--runs N] [--same-suite] [--clean]`: the UI speed suite
//! (`crates/ui/src/tests/speed_ui_tests.rs`, docs/dev/checks.md, "Comparing two builds") of an earlier commit
//! against the
//! working tree's.
//! Role: compare number (cli)
//!
//! Both are built in release, each in its own folder under `<target>/ui-speed`: the commit's
//! sources are checked out there (`git read-tree` into an index of their own, which rewrites only
//! the files that changed, so a later run of the same commit builds nothing), the working tree is
//! built as it is. Their tests then run one at a time, the two builds taking turns, each saving
//! its measures (`BICRAFT_UI_BENCH_OUT`). The table gives each measure's median and range on
//! both sides and the ratio of the medians; a measure is marked only when the two ranges do not
//! overlap and the medians are more than [`APART`] apart. A measure only the working tree has is
//! "new", one only the commit has is "gone". With `--same-suite` the commit's window is driven by the
//! working tree's tests ([`SUITE_FILES`]), so a gesture it had no test for is compared too. `--clean` removes `<target>/ui-speed`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

/// Medians this far apart, as a share of the base's, can be marked.
const APART: f64 = 0.10;
/// Runs of each side when `--runs` is not given.
const RUNS: usize = 3;
/// The tests of the suite in the library's test binary.
const SUITE: &str = "speed_ui_tests::";

/// The files of the suite in `crates/ui/src/tests`, which `--same-suite` gives the base. They name few
/// of the app's own items, so they build over a release or two.
const SUITE_FILES: [&str; 4] = [
    "speed_ui_tests.rs",
    "speed_scroll.rs",
    "frame_cost_tests.rs",
    "gesture_speed.rs",
];

/// The measures of one side's runs, by "run | name".
type Measures = BTreeMap<String, Vec<f64>>;

/// One side's runs of one measure.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stat {
    median: f64,
    min: f64,
    max: f64,
    runs: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Only the working tree has the measure.
    New,
    /// Only the base has it.
    Gone,
    Slower,
    Faster,
    /// Nothing to say: the ranges overlap, the medians are close, or one side ran once.
    Same,
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    name: String,
    base: Option<Stat>,
    head: Option<Stat>,
    verdict: Verdict,
}

fn stat(values: &[f64]) -> Option<Stat> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(f64::total_cmp);
    let (min, max) = (*v.first()?, *v.last()?);
    let mid = v.len() / 2;
    let median = if v.len() % 2 == 1 {
        *v.get(mid)?
    } else {
        (*v.get(mid.checked_sub(1)?)? + *v.get(mid)?) / 2.0
    };
    Some(Stat {
        median,
        min,
        max,
        runs: v.len(),
    })
}

fn verdict(base: Option<Stat>, head: Option<Stat>) -> Verdict {
    let (Some(b), Some(h)) = (base, head) else {
        return match (base, head) {
            (None, Some(_)) => Verdict::New,
            (Some(_), None) => Verdict::Gone,
            _ => Verdict::Same,
        };
    };
    // one run has no range to overlap, so it says nothing
    let apart = b.runs > 1
        && h.runs > 1
        && (h.min > b.max || b.min > h.max)
        && (h.median - b.median).abs() > b.median.abs() * APART;
    match apart {
        false => Verdict::Same,
        true if h.median > b.median => Verdict::Slower,
        true => Verdict::Faster,
    }
}

/// Every measure of either side, in name order.
fn compare(base: &Measures, head: &Measures) -> Vec<Row> {
    let mut names: Vec<&String> = base.keys().chain(head.keys()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let b = base.get(name).and_then(|v| stat(v));
            let h = head.get(name).and_then(|v| stat(v));
            Row {
                name: name.clone(),
                base: b,
                head: h,
                verdict: verdict(b, h),
            }
        })
        .collect()
}

fn number(x: f64) -> String {
    if x >= 100.0 {
        format!("{x:.0}")
    } else {
        format!("{x:.1}")
    }
}

fn cell(s: Option<Stat>) -> String {
    match s {
        Some(s) => format!("{} ({}–{})", number(s.median), number(s.min), number(s.max)),
        None => "-".to_string(),
    }
}

/// The table: milliseconds (MiB where the name says so), medians and ranges.
fn table(rows: &[Row]) -> String {
    let wide = rows
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0)
        .max(7);
    let mut out = format!(
        "{:<wide$}  {:>24}  {:>24}  {:>6}  mark\n",
        "measure", "base", "working tree", "ratio"
    );
    for r in rows {
        let ratio = match (r.base, r.head) {
            (Some(b), Some(h)) if b.median > 0.0 => format!("{:.2}", h.median / b.median),
            _ => "-".to_string(),
        };
        let mark = match r.verdict {
            Verdict::New => "new",
            Verdict::Gone => "gone",
            Verdict::Slower => "SLOWER",
            Verdict::Faster => "faster",
            Verdict::Same => "",
        };
        out.push_str(&format!(
            "{:<wide$}  {:>24}  {:>24}  {ratio:>6}  {mark}\n",
            r.name,
            cell(r.base),
            cell(r.head)
        ));
    }
    out
}

/// Adds the measures of a saved run (`{"run": .., "measures": {name: value}}`) to `all`.
fn add_saved(all: &mut Measures, saved: &Value) {
    let run = saved["run"].as_str().unwrap_or("?");
    for (name, v) in saved["measures"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_f64() {
            all.entry(format!("{run} | {name}")).or_default().push(v);
        }
    }
}

struct Args {
    base: Option<String>,
    runs: usize,
    same_suite: bool,
    clean: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        base: None,
        runs: RUNS,
        same_suite: false,
        clean: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--base" => a.base = Some(it.next().ok_or("--base needs a commit")?.clone()),
            "--runs" => {
                a.runs = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|n| (1..=50).contains(n))
                    .ok_or("--runs needs a number from 1 to 50")?;
            }
            "--same-suite" => a.same_suite = true,
            "--clean" => a.clean = true,
            other => return Err(format!("ui-speed: unknown argument `{other}`")),
        }
    }
    if a.base.is_none() && !a.clean {
        return Err("usage: cargo xtask ui-speed --base REV [--runs 3] [--same-suite] [--clean]".into());
    }
    Ok(a)
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let a = parse(args)?;
    let meta = crate::metadata()?;
    let target = meta["target_directory"]
        .as_str()
        .ok_or("cargo metadata: no target_directory")?;
    let dir =
        std::path::absolute(Path::new(target).join("ui-speed")).map_err(|e| format!("{target}: {e}"))?;
    if a.clean && dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        println!("removed {}", dir.display());
    }
    let Some(base) = a.base else {
        return Ok(());
    };
    run(&dir, &base, a.runs, a.same_suite)
}

/// One build of the suite: its sources, its test binary and the tests in it.
struct Side {
    label: &'static str,
    source: PathBuf,
    binary: PathBuf,
    tests: Vec<String>,
}

fn run(dir: &Path, base: &str, runs: usize, same_suite: bool) -> Result<(), String> {
    let source = dir.join("base-source");
    let sha = check_out(dir, &source, base)?;
    println!("base {base} is {sha}");
    if same_suite {
        give_suite(&crate::root(), &source)?;
        println!("base driven by the working tree's suite");
    }
    let sides = [
        build("base", &source, &dir.join("base"))?,
        build("head", &crate::root(), &dir.join("head"))?,
    ];
    let out = dir.join("runs");
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut tests: Vec<&String> = sides.iter().flat_map(|s| &s.tests).collect();
    tests.sort();
    tests.dedup();
    let mut measures = [Measures::new(), Measures::new()];
    let mut failed = Vec::new();
    for n in 1..=runs {
        for (t, test) in tests.iter().enumerate() {
            for (side, all) in sides.iter().zip(measures.iter_mut()) {
                if !side.tests.contains(test) {
                    continue;
                }
                println!("run {n}/{runs}, {}: {test}", side.label);
                let stem = format!("{}-{n}-{t}", side.label);
                match one(side, test, &out.join(&stem)) {
                    Ok(saved) => add_saved(all, &saved),
                    Err(e) => {
                        eprintln!("  {e}");
                        failed.push(format!("{} run {n} of {test}: {e}", side.label));
                    }
                }
            }
        }
    }
    let [b, h] = &measures;
    let rows = compare(b, h);
    let text = table(&rows);
    println!("\n{text}");
    let file = out.join("table.txt");
    std::fs::write(&file, &text).map_err(|e| format!("{}: {e}", file.display()))?;
    println!(
        "base {sha}, {runs} runs each; table and logs in {}",
        out.display()
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("some runs failed:\n{}", failed.join("\n")))
    }
}

/// The sources of commit `rev` in `source`; its full hash.
fn check_out(dir: &Path, source: &Path, rev: &str) -> Result<String, String> {
    let git = |args: &[&str], index: Option<&Path>| {
        let mut c = Command::new("git");
        c.current_dir(crate::root()).args(args);
        if let Some(index) = index {
            c.env("GIT_INDEX_FILE", index);
        }
        let out = c.output().map_err(|e| format!("git: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    };
    let commit = format!("{rev}^{{commit}}");
    let sha = git(&["rev-parse", "--verify", "--end-of-options", &commit], None)?;
    std::fs::create_dir_all(source).map_err(|e| format!("{}: {e}", source.display()))?;
    let tree = format!("--work-tree={}", source.display());
    git(
        &[&tree, "read-tree", "--reset", "-u", &sha],
        Some(&dir.join("base.index")),
    )?;
    // (a file `give_suite` replaced in an earlier run is the commit's again)
    git(
        &[&tree, "checkout-index", "--force", "--all"],
        Some(&dir.join("base.index")),
    )?;
    Ok(sha)
}

/// The suite of the sources in `from`, given to those in `to`.
fn give_suite(from: &Path, to: &Path) -> Result<(), String> {
    for name in SUITE_FILES {
        let file = Path::new("crates/ui/src/tests").join(name);
        std::fs::copy(from.join(&file), to.join(&file)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

/// `bicraft-ui`'s library tests of the sources in `source`, built in release into `target`.
fn build(label: &'static str, source: &Path, target: &Path) -> Result<Side, String> {
    println!("building {label} in {}", target.display());
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(source)
        .args(["test", "--release", "-p", "bicraft-ui", "--lib", "--no-run"])
        .args(["--message-format=json-render-diagnostics", "--target-dir"])
        .arg(target)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!("building {label} failed: {}", out.status));
    }
    let binary = test_binary(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| format!("{label}: no test binary of bicraft-ui built"))?;
    let listed = Command::new(&binary)
        .arg("--list")
        .output()
        .map_err(|e| format!("{}: {e}", binary.display()))?;
    let tests: Vec<String> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|l| l.strip_suffix(": test"))
        .filter(|t| t.contains(SUITE))
        .map(str::to_string)
        .collect();
    if tests.is_empty() {
        return Err(format!("{label}: the build has no speed tests ({SUITE})"));
    }
    Ok(Side {
        label,
        source: source.to_path_buf(),
        binary,
        tests,
    })
}

/// The test binary among cargo's JSON messages.
fn test_binary(messages: &str) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "bicraft_ui")
        .find_map(|m| m["executable"].as_str().map(PathBuf::from))
}

/// Runs one test of `side`'s build; the measures it saved (`<stem>.json`, its output in
/// `<stem>.log`).
fn one(side: &Side, test: &str, stem: &Path) -> Result<Value, String> {
    let json = stem.with_extension("json");
    let log = stem.with_extension("log");
    let out = Command::new(&side.binary)
        // as cargo runs it: in the crate's folder
        .current_dir(side.source.join("crates").join("ui"))
        .args([test, "--exact", "--test-threads", "1", "--nocapture"])
        .env("BICRAFT_UI_BENCH_OUT", &json)
        .env_remove("BICRAFT_UI_BASELINE")
        .output()
        .map_err(|e| format!("{}: {e}", side.binary.display()))?;
    let mut text = out.stdout;
    text.extend(out.stderr);
    std::fs::write(&log, text).map_err(|e| format!("{}: {e}", log.display()))?;
    if !out.status.success() {
        return Err(format!("failed, see {}", log.display()));
    }
    let saved = std::fs::read_to_string(&json).map_err(|e| format!("{}: {e}", json.display()))?;
    serde_json::from_str(&saved).map_err(|e| format!("{}: {e}", json.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measures(v: &[(&str, &[f64])]) -> Measures {
        v.iter().map(|(k, v)| (k.to_string(), v.to_vec())).collect()
    }

    fn marked(base: &[f64], head: &[f64]) -> Verdict {
        compare(&measures(&[("m", base)]), &measures(&[("m", head)]))[0].verdict
    }

    #[test]
    fn a_measure_is_marked_only_when_the_ranges_part_and_the_medians_are_apart() {
        assert_eq!(marked(&[10.0, 11.0, 12.0], &[14.0, 15.0, 16.0]), Verdict::Slower);
        assert_eq!(marked(&[14.0, 15.0, 16.0], &[10.0, 11.0, 12.0]), Verdict::Faster);
        // medians far apart but the ranges meet
        assert_eq!(marked(&[10.0, 11.0, 30.0], &[20.0, 25.0, 26.0]), Verdict::Same);
        // ranges apart but the medians within a tenth
        assert_eq!(
            marked(&[100.0, 101.0, 102.0], &[104.0, 105.0, 106.0]),
            Verdict::Same
        );
    }

    #[test]
    fn a_measure_one_side_lacks_is_new_or_gone() {
        let base = measures(&[("old", &[1.0, 1.0]), ("both", &[1.0, 1.0])]);
        let head = measures(&[("both", &[1.0, 1.0]), ("added", &[1.0, 1.0])]);
        let rows = compare(&base, &head);
        let of = |n: &str| rows.iter().find(|r| r.name == n).unwrap().verdict;
        assert_eq!(of("added"), Verdict::New);
        assert_eq!(of("old"), Verdict::Gone);
        assert_eq!(of("both"), Verdict::Same);
    }

    #[test]
    fn zero_is_compared_without_a_ratio() {
        assert_eq!(marked(&[0.0, 0.0], &[0.0, 0.0]), Verdict::Same);
        assert_eq!(marked(&[0.0, 0.0], &[3.0, 4.0]), Verdict::Slower);
        assert_eq!(marked(&[3.0, 4.0], &[0.0, 0.0]), Verdict::Faster);
        let text = table(&compare(
            &measures(&[("m", &[0.0, 0.0])]),
            &measures(&[("m", &[3.0, 4.0])]),
        ));
        assert!(!text.contains("inf") && !text.contains("NaN"), "{text}");
    }

    #[test]
    fn the_suite_given_to_an_earlier_commit_is_whole() {
        // a file of the suite renamed or added would leave the base without its tests, or unbuilt
        let tests = crate::root().join("crates/ui/src/tests");
        let read = |name: &str| std::fs::read_to_string(tests.join(name)).unwrap();
        for name in SUITE_FILES {
            for of in read(name).lines().filter_map(|l| l.strip_prefix("#[path = \"")) {
                let file = of.trim_end_matches("\"]");
                assert!(SUITE_FILES.contains(&file), "{name} brings {file}");
            }
        }
        let asked = ["--base", "v1", "--same-suite"].map(String::from);
        assert!(parse(&asked).is_ok_and(|a| a.same_suite));
    }

    #[test]
    fn one_run_marks_nothing() {
        assert_eq!(marked(&[10.0], &[100.0]), Verdict::Same);
        assert_eq!(marked(&[10.0, 11.0], &[100.0]), Verdict::Same);
    }

    #[test]
    fn saved_runs_are_told_apart_by_their_report() {
        let mut all = Measures::new();
        add_saved(&mut all, &serde_json::json!({"run": "a", "measures": {"m": 1.5}}));
        add_saved(&mut all, &serde_json::json!({"run": "b", "measures": {"m": 2.5}}));
        add_saved(&mut all, &serde_json::json!({"run": "a", "measures": {"m": 3.5}}));
        assert_eq!(all["a | m"], vec![1.5, 3.5]);
        assert_eq!(all["b | m"], vec![2.5]);
    }
}

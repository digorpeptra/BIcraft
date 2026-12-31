//! `cargo xtask bench everyday`: how long BIcraft takes to do what a user does, the figures of docs/benchmarks.md.
//! Role: measure report memory (cli)
//!
//! The report is the one of `cargo xtask readers`: a sales table of `--rows` rows, three small tables, four
//! pages of cards, charts, tables and slicers. It is made from CSV files, then, each in a fresh process whose
//! home folder is empty (`acts.rs`):
//!
//! - a reader: the report opened (its file out of the system's memory, on Linux), the other pages
//!   shown for the first time, a slicer clicked three times;
//! - an author: a formula changed, the report saved, every page exported to one PDF;
//! - a refresh of every table, and the page after it.
//!
//! The engine and the renderer are called as the app's window calls them: only the page shown is computed, and
//! an act that shows a page ends when that page is drawn. A visual without its figures fails the bench.
//! The start of the window and the time of the screen are not in it. `--runs` rounds, medians, the
//! fastest and the slowest told.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

#[cfg(feature = "bench")]
mod acts;

use super::{Scratch, machine_info, wait_quiet, write_file};
use crate::engine_bench::{median, plain_dir};

pub const USAGE: &str = "\
usage: cargo xtask bench everyday [--rows 100000,1000000,10000000] [--runs 5] [--dir DIR] [--json PATH]
                                  [--quiet-wait MINUTES]
  --rows        rows of the report's sales table, one report for each (100 million: 10 GB of disk)
  --runs        times each act is done; the median, the fastest and the slowest are told
  --dir         an existing folder for the files, removed at the end (default: the system's temporary folder)
  --quiet-wait  minutes to wait for an idle machine before each report (default 30)";

const REPORT: &str = "report.pbix";
/// What the author and the refresh write in.
const COPY: &str = "copy.pbix";

#[derive(Debug, PartialEq)]
struct Options {
    rows: Vec<u64>,
    runs: usize,
    dir: Option<PathBuf>,
    json: Option<PathBuf>,
    quiet_wait: Duration,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        rows: vec![100_000, 1_000_000, 10_000_000],
        runs: 5,
        dir: None,
        json: None,
        quiet_wait: Duration::from_secs(30 * 60),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().ok_or_else(|| format!("{a}\n\n{USAGE}"))?;
        let number = |v: &str| {
            let n = v.trim().parse::<u64>().ok();
            n.ok_or_else(|| format!("{a}: not a number: {v}"))
        };
        match a.as_str() {
            "--rows" => {
                o.rows = v.split(',').map(number).collect::<Result<_, _>>()?;
                if o.rows.iter().any(|n| !(1_000..=1_000_000_000).contains(n)) {
                    return Err("--rows: from 1000 to 1000000000".into());
                }
            }
            "--runs" => {
                let n = usize::try_from(number(v)?).ok();
                o.runs = n
                    .filter(|n| (1..=100).contains(n))
                    .ok_or("--runs: from 1 to 100")?;
            }
            "--dir" => o.dir = Some(PathBuf::from(v)),
            "--json" => o.json = Some(PathBuf::from(v)),
            "--quiet-wait" => o.quiet_wait = Duration::from_secs(number(v)?.saturating_mul(60)),
            _ => return Err(format!("unknown argument `{a}`\n\n{USAGE}")),
        }
    }
    Ok(o)
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    #[cfg(feature = "bench")]
    {
        if let [one, part, dir] = args
            && one == "one"
        {
            return one_part(part, Path::new(dir));
        }
        run(&parse(args)?)
    }
    #[cfg(not(feature = "bench"))]
    {
        parse(args)?;
        let mut c = crate::cargo();
        c.args([
            "run",
            "--release",
            "--quiet",
            "-p",
            "xtask",
            "--features",
            "bench",
        ]);
        c.args(["--", "bench", "everyday"]).args(args);
        crate::run(
            c,
            "cargo run --release -p xtask --features bench -- bench everyday",
        )
    }
}

/// The version and the commit measured.
fn version() -> String {
    let manifest = std::fs::read_to_string(crate::root().join("Cargo.toml")).unwrap_or_default();
    let version = manifest.lines().find_map(|l| l.strip_prefix("version = "));
    let commit = super::command_line("git", &["rev-parse", "--short", "HEAD"]);
    format!(
        "BIcraft {} (commit {})",
        version.unwrap_or("?").trim_matches('"'),
        commit.as_deref().unwrap_or("?")
    )
}

fn run(o: &Options) -> Result<(), String> {
    let machine = machine_info();
    println!(
        "{}\n{} ({} threads), {}\n",
        version(),
        machine["cpu"].as_str().unwrap_or("?"),
        machine["threads"],
        machine["os"].as_str().unwrap_or("?")
    );
    let mut sizes = Vec::new();
    for rows in &o.rows {
        let work = match &o.dir {
            Some(d) => Scratch::within(&plain_dir(d)?)?,
            None => Scratch::new()?,
        };
        let quiet = wait_quiet(o.quiet_wait);
        let acts = one_size(&plain_dir(&work.0)?, *rows, o.runs)?;
        println!(
            "{}",
            table(*rows, &acts, quiet.as_ref().err().map(String::as_str))
        );
        sizes.push(
            json!({"rows": rows, "machine": quiet.unwrap_or_else(|e| format!("BUSY: {e}")),
            "acts": acts.iter().map(Act::json).collect::<Vec<_>>()}),
        );
    }
    if let Some(path) = &o.json {
        let all = json!({"version": version(), "machine": machine, "runs": o.runs, "sizes": sizes});
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        write_file(path, text.as_bytes())?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The parts
// ---------------------------------------------------------------------------------------------

/// What a user does, and what each time of it was: seconds, or megabytes.
#[derive(Debug, Default)]
struct Act {
    name: String,
    unit: String,
    samples: Vec<f64>,
}

impl Act {
    fn json(&self) -> Value {
        json!({"act": self.name, "unit": self.unit, "samples": self.samples})
    }
}

fn note(acts: &mut Vec<Act>, name: &str, unit: &str, value: f64) {
    match acts.iter_mut().find(|a| a.name == name) {
        Some(a) => a.samples.push(value),
        None => acts.push(Act {
            name: name.to_string(),
            unit: unit.to_string(),
            samples: vec![value],
        }),
    }
}

/// The measures of one report, `runs` times each.
fn one_size(dir: &Path, rows: u64, runs: usize) -> Result<Vec<Act>, String> {
    crate::engine_bench::generate(dir, rows, crate::engine_bench::default_customers(rows))?;
    let (report, copy) = (dir.join(REPORT), dir.join(COPY));
    let mut acts = Vec::new();
    for round in 1..=runs {
        eprintln!("{rows} rows, round {round} of {runs}");
        child("make", dir, &mut acts)?;
        if cfg!(target_os = "linux") {
            crate::open_bench::evict(&report)?;
        }
        child("read", dir, &mut acts)?;
        for part in ["change", "refresh"] {
            std::fs::copy(&report, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
            child(part, dir, &mut acts)?;
        }
    }
    Ok(acts)
}

/// Does `part` in a process of its own, which finds nothing kept by another.
fn child(part: &str, dir: &Path, acts: &mut Vec<Act>) -> Result<(), String> {
    let home = dir.join("home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = std::process::Command::new(exe);
    c.args(["bench", "everyday", "one", part]).arg(dir);
    for name in [
        "HOME",
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        c.env(name, &home);
    }
    let out = c.output().map_err(|e| format!("{part}: {e}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{part}: {}: {}", out.status, said.trim()));
    }
    let said: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("{part}: {e}"))?;
    for a in said.as_array().map(Vec::as_slice).unwrap_or_default() {
        let samples = a["samples"].as_array().map(Vec::as_slice).unwrap_or_default();
        let (name, unit) = (
            a["act"].as_str().unwrap_or("?"),
            a["unit"].as_str().unwrap_or("?"),
        );
        for v in samples.iter().filter_map(Value::as_f64) {
            note(acts, name, unit, v);
        }
    }
    Ok(())
}

#[cfg(feature = "bench")]
fn one_part(part: &str, dir: &Path) -> Result<(), String> {
    let (part, dir) = (part.to_string(), dir.to_path_buf());
    // (the stack the command line gives its own work)
    let acts = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(move || acts::part(&part, &dir))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "the part panicked".to_string())??;
    println!("{}", Value::Array(acts.iter().map(Act::json).collect()));
    Ok(())
}

/// A page of a snapshot, refused when the data of a visual is in another state than `allowed`: a page
/// left blank by a wrong click would be fast, and no measure.
fn with_figures(page: &Value, allowed: &[&str]) -> Result<(), String> {
    let visuals = page["visuals"].as_array().map(Vec::as_slice).unwrap_or_default();
    for v in visuals {
        let state = v["data_state"]["state"].as_str().unwrap_or("not told");
        if !allowed.contains(&state) {
            return Err(format!("{} shows no figures: {state}", v["name"]));
        }
    }
    if visuals.is_empty() {
        return Err("no visual".into());
    }
    Ok(())
}

fn largest(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

// ---------------------------------------------------------------------------------------------
// The table
// ---------------------------------------------------------------------------------------------

fn table(rows: u64, acts: &[Act], busy: Option<&str>) -> String {
    let mut out = format!("## {rows} rows\n\n");
    if let Some(why) = busy {
        out += &format!("BUSY MACHINE ({why}): not figures to publish.\n\n");
    }
    out += "| Act | Median | Fastest | Slowest |\n|---|---:|---:|---:|\n";
    for a in acts {
        let cell = |v: f64| match a.unit.as_str() {
            "MB" => format!("{v:.0} MB"),
            _ => format!("{v:.3} s"),
        };
        let least = a.samples.iter().copied().fold(f64::INFINITY, f64::min);
        out += &format!(
            "| {} | {} | {} | {} |\n",
            a.name,
            cell(median(&a.samples).unwrap_or(0.0)),
            cell(least),
            cell(largest(&a.samples))
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_option_is_said() {
        let of = |l: &[&str]| parse(&l.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        let o = of(&["--rows", "1000, 20000", "--runs", "2"]).unwrap();
        assert_eq!((o.rows, o.runs), (vec![1_000, 20_000], 2));
        for wrong in [
            &["--rows", "10"][..],
            &["--runs", "0"],
            &["--runs"],
            &["--else", "1"],
        ] {
            assert!(of(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_page_with_a_visual_left_blank_is_no_measure() {
        let page = |states: &[&str]| {
            let l: Vec<Value> = states
                .iter()
                .map(|s| json!({"name": "v", "data_state": {"state": s}}))
                .collect();
            json!({"visuals": l})
        };
        assert!(with_figures(&page(&["ok", "ok"]), &["ok"]).is_ok());
        assert!(with_figures(&page(&["ok", "blank_values"]), &["ok"]).is_err());
        assert!(with_figures(&json!({"visuals": [{"name": "v"}]}), &["ok"]).is_err());
        assert!(with_figures(&page(&[]), &["ok"]).is_err());
    }
}

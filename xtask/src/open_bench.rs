//! `cargo xtask open-bench`: BIcraft's speed and memory beside other open source projects
//! (DuckDB, Polars, DataFusion, pandas; PBIXRay for the data of a `.pbix`) on the engine bench's
//! synthetic star schema (oracles/open-bench/RESULTS.md).
//!
//! `all` does everything in `--work DIR`: a Python virtual environment with the pinned rivals
//! (`oracles/open-bench/requirements.txt`), the release `bicraft-cli`, the data of each size, the
//! measures (`DIR/r<N>/results.json`) and the tables (`DIR/report.md`); `report` writes the tables
//! again from the measures. What it measures:
//!
//! - **load**: `Ventes` from CSV and from Parquet into columns in memory, a fresh process per run,
//!   the file out of the page cache (cold) or in it (warm); a row count and sums of every column
//!   are compared. BIcraft's `build` row does more: CSV to a compressed `.pbix` on disk;
//! - **query**: the data in memory, one process per system, each query once untimed, then
//!   `--runs` timed runs. BIcraft's caches of answers are emptied before each run
//!   (`dax.clear_cache`); its repeats answered by them are a row of their own;
//! - **start**: a fresh process, the data file out of the page cache, to the first answer: BIcraft
//!   opens the `.pbix`, the rivals query the Parquet file;
//! - **pbix**: `Ventes` read out of the `.pbix` into columns, by BIcraft and by PBIXRay.
//!
//! A time counts only when the system's answer is the one most systems gave ([`agreeing`]).
//! Linux only: the page cache is emptied with `dd` and peak memory is read from `/proc`.
//!
//! Role: measure query table (cli)

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::engine_bench::{Mcp, eval_params, median, num, opt, peak_rss, read_json, result_sets, str_of};

const USAGE: &str = "\
usage: cargo xtask open-bench <step>   (Linux; oracles/open-bench/RESULTS.md)
  all --work DIR [--rows 1000000,10000000] [--runs 5] [--parts load,build,query,start,pbix]
      [--quiet-wait MINUTES]      sets the rivals up in DIR/venv, builds bicraft-cli, makes the
                                  data, measures and writes DIR/report.md; --parts measures
                                  again only these and keeps the other results
  report --work DIR               DIR/report.md again from DIR/r*/results.json";

/// The queries (`xtask/engine-bench/queries.json`) every side expresses, with a short name.
const QUERIES: &[(&str, &str)] = &[
    ("Q01", "Total of a column"),
    ("Q03", "Sum by category (1 join)"),
    ("Q04", "Two sums by month (1 join)"),
    ("Q05", "Sum by store and category (2 joins, 2,000 groups)"),
    ("Q06", "Distinct customers"),
    ("Q07", "Distinct customers by region (1 join)"),
    ("Q09", "Two filters, sums by region (3 joins)"),
    ("Q10", "Running total by month of 2024"),
    ("Q13", "Rank of 1,000 products"),
    ("Q14", "Top 10 products"),
    ("Q15", "Sum under a filter on the fact"),
    ("Q16", "Sum of quantity × joined price"),
    ("Q17", "Top 501 customers (one group per customer)"),
    ("Q18", "Distinct customers of 2024"),
    ("Q21", "Fact filter, sum by subcategory"),
];
/// The queries BIcraft answers without reading a row once the columns are decoded, from what it
/// keeps with each column (its segments' statistics, the size of its dictionary):
/// `dax.clear_cache` keeps both, so these times are no scan's and are compared with none
/// (docs/storage-engine.md).
const PRECOMPUTED: &[&str] = &["Q01", "Q06"];
/// The queries of the `start` part.
const START: &[&str] = &["Q03", "Q05", "Q06", "Q10", "Q15", "Q17"];

const BICRAFT: &str = "bicraft";
/// BIcraft's repeated queries, answered from its caches: shown, never compared.
const CACHED: &str = "bicraft-cached";
/// The rivals of `load` and `query`; `start` leaves out `duckdb-plain`, whose tables stay in the
/// file as `duckdb`'s do.
const RIVALS: &[&str] = &["duckdb", "duckdb-plain", "polars", "datafusion", "pandas"];

const PARTS: &[&str] = &["load", "build", "query", "start", "pbix"];

fn label(system: &str) -> &str {
    match system {
        BICRAFT => "BIcraft",
        CACHED => "BIcraft, repeated (cached)",
        "duckdb" => "DuckDB",
        "duckdb-plain" => "DuckDB, uncompressed",
        "polars" => "Polars",
        "datafusion" => "DataFusion",
        "pandas" => "pandas",
        "pbixray" => "PBIXRay",
        other => other,
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.first().copied() {
        Some("all" | "one") if !cfg!(target_os = "linux") => {
            Err("open-bench measures on Linux only (page cache, /proc)".into())
        }
        Some("all" | "one") if !cfg!(feature = "bench") => {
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
            c.args(["--", "open-bench"]).args(args);
            crate::run(c, "cargo run --release -p xtask --features bench -- open-bench")
        }
        Some("all") => all(&a),
        Some("one") => one(a.get(1..).unwrap_or(&[])),
        Some("report") => write_report(&work_dir(&a)?),
        _ => Err(USAGE.into()),
    }
}

fn work_dir(a: &[&str]) -> Result<PathBuf, String> {
    let dir = Path::new(opt(a, "--work").ok_or("--work DIR is required")?);
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    crate::engine_bench::plain_dir(dir)
}

// ---------------------------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------------------------

struct Bench {
    work: PathBuf,
    /// The release `bicraft-cli`.
    bin: PathBuf,
    /// This program, for BIcraft's in-process readers.
    xtask: PathBuf,
    runs: usize,
}

fn all(a: &[&str]) -> Result<(), String> {
    let work = work_dir(a)?;
    let sizes: Vec<u64> = opt(a, "--rows")
        .unwrap_or("1000000,10000000")
        .split(',')
        .map(|n| n.parse().map_err(|e| format!("--rows {n}: {e}")))
        .collect::<Result<_, _>>()?;
    let parts: Vec<&str> = opt(a, "--parts").map_or_else(|| PARTS.to_vec(), |p| p.split(',').collect());
    if let Some(p) = parts.iter().find(|p| !PARTS.contains(p)) {
        return Err(format!("unknown part `{p}` ({})", PARTS.join(", ")));
    }
    let runs = num(a, "--runs")?.unwrap_or(5).clamp(1, 100);
    let quiet = Duration::from_secs(num(a, "--quiet-wait")?.unwrap_or(30).saturating_mul(60));

    let xtask = std::env::current_exe().map_err(|e| e.to_string())?;
    let bench = Bench {
        bin: xtask.with_file_name("bicraft-cli"),
        xtask,
        work,
        runs: usize::try_from(runs).map_err(|e| e.to_string())?,
    };
    crate::run_cargo(&["build", "--release", "-p", "bicraft-cli"])?;
    bench.setup_rivals()?;
    for rows in sizes {
        let dir = bench.work.join(format!("r{rows}"));
        bench.data(&dir, rows)?;
        let file = dir.join("results.json");
        let mut results = read_json(&file).unwrap_or_else(|_| json!({}));
        results["rows"] = json!(rows);
        results["runs"] = json!(bench.runs);
        results["machine"] = machine();
        results["versions"] = bench.driver(&["versions"])?;
        results["versions"]["bicraft"] = json!(command_text(&bench.bin, &["--version"]));
        results["files"] = file_sizes(&dir);
        for part in &parts {
            // the build part makes the `.pbix` the later ones read
            let state = crate::bench::wait_quiet(quiet).unwrap_or_else(|why| format!("BUSY MACHINE: {why}"));
            eprintln!("{rows} rows, {part} ({state})");
            let mut measured = match *part {
                "load" => bench.loads(&dir)?,
                "build" => bench.builds(&dir)?,
                "query" => bench.queries(&dir)?,
                "start" => bench.starts(&dir)?,
                _ => bench.pbix(&dir)?,
            };
            measured["machine_state"] = json!(state);
            results[*part] = measured;
            let text = serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?;
            crate::engine_bench::write(&file, &text)?;
        }
    }
    write_report(&bench.work)
}

fn command_text(program: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

fn machine() -> Value {
    let field = |file: &str, key: &str| {
        let text = std::fs::read_to_string(file).ok()?;
        let line = text.lines().find(|l| l.starts_with(key))?;
        Some(line.split_once(':')?.1.trim().to_string())
    };
    json!({
        "cpu": field("/proc/cpuinfo", "model name"),
        "threads": threads(),
        "memory": field("/proc/meminfo", "MemTotal"),
        "kernel": command_text(Path::new("uname"), &["-sr"]),
        "rustc": command_text(Path::new("rustc"), &["--version"]),
        "governor": std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
            .ok().map(|s| s.trim().to_string()),
    })
}

const CSV: &str = "Ventes.csv";
/// The fact as pyarrow writes it by default (Snappy, dictionaries): the file every side reads.
const PARQUET: &str = "Ventes-arrow.parquet";
const PBIX: &str = "bench.pbix";

fn file_sizes(dir: &Path) -> Value {
    let size = |n: &str| std::fs::metadata(dir.join(n)).map(|m| m.len()).ok();
    json!({CSV: size(CSV), PARQUET: size(PARQUET), PBIX: size(PBIX)})
}

/// Drops the clean pages of a file from the page cache (GNU `dd`'s `nocache`, no privilege).
fn evict(file: &Path) -> Result<(), String> {
    let mut c = Command::new("dd");
    c.arg(format!("of={}", file.display()));
    c.args([
        "oflag=nocache",
        "conv=notrunc,fdatasync",
        "count=0",
        "status=none",
    ]);
    let status = c.stdin(Stdio::null()).status().map_err(|e| format!("dd: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("dd: {status} on {}", file.display()))
    }
}

/// Reads a file to the end, so that it is in the page cache.
fn warm(file: &Path) -> Result<(), String> {
    let e = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut f = std::fs::File::open(file).map_err(e)?;
    std::io::copy(&mut f, &mut std::io::sink()).map_err(e)?;
    Ok(())
}

/// The JSON a measuring process prints, or its error.
fn json_of(mut c: Command, what: &str) -> Result<Value, String> {
    let out = c.output().map_err(|e| format!("{what}: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let last = stderr.trim().lines().last().unwrap_or("no message");
        return Err(format!("{what}: {}: {last}", out.status));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{what}: {e}"))
}

impl Bench {
    fn python(&self) -> PathBuf {
        self.work.join("venv").join("bin").join("python")
    }

    fn setup_rivals(&self) -> Result<(), String> {
        let scripts = crate::root().join("oracles").join("open-bench");
        if !scripts.is_dir() {
            return Err("oracles/open-bench is missing (it is not part of the public tree)".into());
        }
        if !self.python().is_file() {
            let mut c = Command::new("python3");
            c.args(["-m", "venv"]).arg(self.work.join("venv"));
            crate::run(c, "python3 -m venv")?;
        }
        let mut c = Command::new(self.python());
        c.args([
            "-m",
            "pip",
            "install",
            "--quiet",
            "--disable-pip-version-check",
            "-r",
        ]);
        c.arg(scripts.join("requirements.txt"));
        crate::run(c, "pip install -r oracles/open-bench/requirements.txt")
    }

    fn driver_command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(self.python());
        c.arg(crate::root().join("oracles").join("open-bench").join("driver.py"));
        c.args(args).env("BENCH_THREADS", threads().to_string());
        c
    }

    fn driver(&self, args: &[&str]) -> Result<Value, String> {
        json_of(self.driver_command(args), &args.join(" "))
    }

    /// BIcraft's in-process readers (`open-bench one`).
    fn own(&self, args: &[&str]) -> Result<Value, String> {
        let mut c = Command::new(&self.xtask);
        c.args(["open-bench", "one"]).args(args);
        json_of(c, &args.join(" "))
    }

    /// The engine bench's files, the fact as pyarrow writes it in Parquet, and the `.pbix`.
    fn data(&self, dir: &Path, rows: u64) -> Result<(), String> {
        if !dir.join("Ventes.csv").is_file() {
            let args = [
                "gen",
                "--rows",
                &rows.to_string(),
                "--out",
                &dir.display().to_string(),
            ]
            .map(String::from);
            crate::engine_bench::cmd(&args)?;
        }
        if !dir.join(PARQUET).is_file() {
            let path = |n: &str| dir.join(n).display().to_string();
            self.driver(&["rewrite", &path(CSV), &path(PARQUET)])?;
        }
        if !dir.join(PBIX).is_file() {
            self.build(dir)?;
        }
        Ok(())
    }

    /// `bicraft-cli run --file build.json`: seconds and peak memory.
    fn build(&self, dir: &Path) -> Result<Value, String> {
        let t = Instant::now();
        let mut child = Command::new(&self.bin)
            .args(["run", "--file"])
            .arg(dir.join("build.json"))
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.bin.display()))?;
        let mut peak = 0u64;
        let status = loop {
            // the kernel keeps the peak: the last reading before the end is enough
            peak = peak.max(peak_rss(child.id()).unwrap_or(0));
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        if !status.success() {
            return Err(format!("bicraft-cli run: {status}"));
        }
        Ok(json!({"load_s": t.elapsed().as_secs_f64(), "peak_mb": mb(peak)}))
    }

    fn builds(&self, dir: &Path) -> Result<Value, String> {
        let runs: Vec<Value> = (0..self.runs)
            .map(|_| {
                warm(&dir.join(CSV))?;
                self.build(dir)
            })
            .collect::<Result<_, String>>()?;
        Ok(json!({BICRAFT: summary(&runs)}))
    }

    /// `--runs` runs of one reader, each in a process of its own, on a cold or a warm file.
    fn reads(&self, file: &Path, cold: bool, read: &dyn Fn() -> Result<Value, String>) -> Value {
        let mut runs = Vec::new();
        for _ in 0..self.runs {
            let ready = if cold { evict(file) } else { warm(file) };
            match ready.and_then(|()| read()) {
                Ok(v) => runs.push(v),
                Err(e) => {
                    eprintln!("  {e}");
                    return json!({"error": e});
                }
            }
        }
        summary(&runs)
    }

    fn loads(&self, dir: &Path) -> Result<Value, String> {
        let mut out = json!({});
        for (format, name) in [("csv", CSV), ("parquet", PARQUET)] {
            let file = dir.join(name);
            let path = file.display().to_string();
            for (state, cold) in [("cold", true), ("warm", false)] {
                let mut systems = json!({});
                systems[BICRAFT] = self.reads(&file, cold, &|| self.own(&[format, &path]));
                for s in RIVALS {
                    systems[*s] = self.reads(&file, cold, &|| self.driver(&["load", s, format, &path]));
                }
                mark(&mut systems, "checksum");
                out[format!("{format}-{state}")] = systems;
            }
        }
        Ok(out)
    }

    fn pbix(&self, dir: &Path) -> Result<Value, String> {
        let file = dir.join(PBIX);
        let path = file.display().to_string();
        let mut out = json!({});
        for (state, cold) in [("cold", true), ("warm", false)] {
            let mut systems = json!({});
            systems[BICRAFT] = self.reads(&file, cold, &|| self.own(&["pbix", &path]));
            systems["pbixray"] = self.reads(&file, cold, &|| self.driver(&["pbix", &path]));
            mark(&mut systems, "checksum");
            out[state] = systems;
        }
        Ok(out)
    }

    fn queries(&self, dir: &Path) -> Result<Value, String> {
        let mut by_query: Vec<Value> = QUERIES.iter().map(|_| json!({})).collect();
        let mut memory = json!({});
        memory[BICRAFT] = self.own_queries(&dir.join(PBIX), &mut by_query)?;
        for s in RIVALS {
            eprintln!("  {s}");
            let folder = dir.display().to_string();
            let r = self.driver(&["query", s, &folder, &self.runs.to_string()])?;
            memory[*s] = json!({"peak_mb": r["peak_mb"], "load_peak_mb": r["load_peak_mb"]});
            let answers = r["queries"].as_array().cloned().unwrap_or_default();
            for ((id, _), slot) in QUERIES.iter().zip(&mut by_query) {
                let answer = answers.iter().find(|q| str_of(q, "id") == *id);
                slot[*s] = answer.map_or_else(|| json!({"error": "not run"}), timed);
            }
        }
        let mut out = json!({"memory": memory});
        for ((id, _), mut systems) in QUERIES.iter().zip(by_query) {
            mark(&mut systems, "rows");
            out[*id] = systems;
        }
        Ok(out)
    }

    /// BIcraft's queries over one MCP session, aggregations derived from a report off; returns
    /// the session's memory.
    fn own_queries(&self, pbix: &Path, by_query: &mut [Value]) -> Result<Value, String> {
        let mut m = Mcp::start(&self.bin, false)?;
        let (_, opened) = m.command("file.open", json!({"path": pbix.display().to_string()}))?;
        opened.map_err(|e| format!("file.open: {e}"))?;
        for ((id, _), slot) in QUERIES.iter().zip(by_query) {
            let params = eval_params(&dax(id)?, 600_000);
            let (first, answer) = m.command("dax.evaluate", params.clone())?;
            let rows = match answer {
                Ok(v) => rows_of(&v),
                Err(e) => {
                    slot[BICRAFT] = json!({"error": e});
                    continue;
                }
            };
            let mut runs = Vec::new();
            for _ in 0..self.runs {
                m.command("dax.clear_cache", json!({}))?.1?;
                let (s, r) = m.command("dax.evaluate", params.clone())?;
                r?;
                runs.push(s);
            }
            let mut repeated = Vec::new();
            for _ in 0..self.runs {
                let (s, r) = m.command("dax.evaluate", params.clone())?;
                r?;
                repeated.push(s);
            }
            slot[BICRAFT] = timed(&json!({"first_s": first, "runs_s": runs, "rows": rows}));
            slot[CACHED] = timed(&json!({"runs_s": repeated, "rows": rows}));
        }
        let peak = m.peak_memory()["peak_working_set"].as_u64();
        m.close();
        Ok(json!({"peak_mb": peak.map(mb)}))
    }

    fn starts(&self, dir: &Path) -> Result<Value, String> {
        let (pbix, parquet) = (dir.join(PBIX), dir.join(PARQUET));
        let folder = dir.display().to_string();
        let mut out = json!({});
        for id in START {
            eprintln!("  {id}");
            let mut systems = json!({});
            systems[BICRAFT] = self.reads(&pbix, true, &|| self.own_start(&pbix, id));
            for s in RIVALS.iter().filter(|s| **s != "duckdb-plain") {
                systems[*s] = self.reads(&parquet, true, &|| {
                    let t = Instant::now();
                    let mut v = self.driver(&["start", s, id, &folder])?;
                    v["load_s"] = json!(t.elapsed().as_secs_f64());
                    Ok(v)
                });
            }
            mark(&mut systems, "rows");
            out[*id] = systems;
        }
        Ok(out)
    }

    fn own_start(&self, pbix: &Path, id: &str) -> Result<Value, String> {
        let t = Instant::now();
        let mut m = Mcp::start(&self.bin, false)?;
        m.command("file.open", json!({"path": pbix.display().to_string()}))?
            .1?;
        let v = m.command("dax.evaluate", eval_params(&dax(id)?, 600_000))?.1?;
        let seconds = t.elapsed().as_secs_f64();
        let peak = m.peak_memory()["peak_working_set"].as_u64();
        m.close();
        Ok(json!({"load_s": seconds, "peak_mb": peak.map(mb), "rows": rows_of(&v)}))
    }
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 20)
}

fn dax(id: &str) -> Result<String, String> {
    crate::engine_bench::queries()?
        .iter()
        .find(|q| str_of(q, "id") == id)
        .map(|q| str_of(q, "dax").to_string())
        .ok_or_else(|| format!("no query {id}"))
}

/// The rows of the first result set of a `dax.evaluate` answer.
fn rows_of(answer: &Value) -> Value {
    result_sets(answer)
        .pointer_mut("/0/rows")
        .map_or(Value::Null, Value::take)
}

/// Several one-process runs as one measure: every time, the highest peak, the last answer. Runs
/// whose answers differ from one another are an error.
fn summary(runs: &[Value]) -> Value {
    let times: Vec<f64> = runs.iter().filter_map(|r| r["load_s"].as_f64()).collect();
    let peak = runs
        .iter()
        .filter_map(|r| r["peak_mb"].as_f64())
        .fold(0.0, f64::max);
    let mut out = json!({"runs_s": times, "median_s": median(&times), "peak_mb": peak});
    let work: Vec<f64> = runs.iter().filter_map(|r| r["work_s"].as_f64()).collect();
    if !work.is_empty() {
        out["work_s"] = json!(work);
    }
    for key in ["checksum", "rows"] {
        let Some(first) = runs.first().and_then(|r| r.get(key)) else {
            continue;
        };
        if runs.iter().any(|r| !same(first, &r[key])) {
            return json!({"error": "its answers differ from run to run"});
        }
        out[key] = first.clone();
    }
    out
}

/// A query's measure with its median.
fn timed(q: &Value) -> Value {
    let times: Vec<f64> = q["runs_s"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let mut out = q.clone();
    out["median_s"] = json!(median(&times));
    out
}

// ---------------------------------------------------------------------------------------------
// Answers
// ---------------------------------------------------------------------------------------------

/// The same answer: the same rows in the same order, numbers within 1e-9 relative (most systems
/// sum doubles, BIcraft fixed decimals).
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()),
            _ => false,
        },
        _ => a == b,
    }
}

/// Which answers belong to the largest group of equal ones; none when two groups tie, since
/// neither is then known to be right.
fn agreeing(answers: &[&Value]) -> Vec<bool> {
    let groups: Vec<Vec<bool>> = answers
        .iter()
        .map(|a| answers.iter().map(|b| same(a, b)).collect())
        .collect();
    let size = |g: &Vec<bool>| g.iter().filter(|x| **x).count();
    let largest = groups.iter().map(size).max().unwrap_or(0);
    let mut best = groups.into_iter().filter(|g| size(g) == largest);
    let first = best.next().unwrap_or_default();
    if best.all(|g| g == first) {
        first
    } else {
        vec![false; answers.len()]
    }
}

/// Marks each system of a case whose answer (`key`) is not the common one, and drops the answers.
fn mark(systems: &mut Value, key: &str) {
    let Some(map) = systems.as_object_mut() else {
        return;
    };
    // the cached repeats are not one more voice
    let names: Vec<String> = map
        .iter()
        .filter(|(n, v)| n.as_str() != CACHED && v.get(key).is_some())
        .map(|(n, _)| n.clone())
        .collect();
    let answers: Vec<&Value> = names
        .iter()
        .filter_map(|n| map.get(n).and_then(|v| v.get(key)))
        .collect();
    let verdicts = agreeing(&answers);
    for (name, ok) in names.iter().zip(verdicts) {
        if !ok && let Some(v) = map.get_mut(name) {
            eprintln!("  {name}: different answer");
            v["different"] = v.get(key).cloned().unwrap_or(Value::Null);
        }
    }
    for v in map.values_mut().filter_map(Value::as_object_mut) {
        v.remove(key);
    }
}

// ---------------------------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------------------------

/// The time that counts: a median whose answer is the common one.
fn counted(measure: &Value) -> Option<f64> {
    if measure.get("different").is_some() {
        return None;
    }
    measure["median_s"].as_f64()
}

/// A cell: the median and the range, or why no time counts.
fn cell(measure: &Value) -> String {
    if measure.is_null() {
        return "–".into();
    }
    if measure.get("error").is_some() {
        return "failed".into();
    }
    let Some(m) = counted(measure) else {
        return "different answer".into();
    };
    let runs: Vec<f64> = measure["runs_s"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let low = runs.iter().copied().fold(f64::INFINITY, f64::min);
    let high = runs.iter().copied().fold(0.0, f64::max);
    let (unit, scale, digits) = if m < 0.01 {
        ("ms", 1e3, 1)
    } else if m < 1.0 {
        ("ms", 1e3, 0)
    } else {
        ("s", 1.0, 2)
    };
    format!(
        "{:.digits$} {unit} ({:.digits$}–{:.digits$})",
        m * scale,
        low * scale,
        high * scale
    )
}

/// BIcraft beside the fastest of the others; within 10 % they are level.
fn verdict(systems: &Value, others: &[&str]) -> String {
    let best = others
        .iter()
        .filter_map(|s| counted(&systems[*s]).map(|t| (t, *s)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match (counted(&systems[BICRAFT]), best) {
        (Some(own), Some((t, s))) if own > 0.0 && t > 0.0 => {
            if own.max(t) < own.min(t) * 1.1 {
                return format!("level with {}", label(s));
            }
            let (word, ratio) = if own <= t {
                ("faster", t / own)
            } else {
                ("slower", own / t)
            };
            format!("×{ratio:.1} {word} than {}", label(s))
        }
        _ => "–".into(),
    }
}

/// A table with one line per case and one column per system.
fn table(md: &mut String, first: &str, columns: &[&str], cases: &[(String, &Value)]) {
    let names: Vec<&str> = columns.iter().map(|c| label(c)).collect();
    let _ = writeln!(
        md,
        "| {first} | {} | BIcraft beside the fastest |",
        names.join(" | ")
    );
    let _ = writeln!(md, "|---|{}---|", "---:|".repeat(columns.len()));
    let others: Vec<&str> = columns
        .iter()
        .copied()
        .filter(|c| *c != BICRAFT && *c != CACHED)
        .collect();
    for (name, systems) in cases {
        let cells: Vec<String> = columns.iter().map(|c| cell(&systems[*c])).collect();
        let _ = writeln!(
            md,
            "| {name} | {} | {} |",
            cells.join(" | "),
            verdict(systems, &others)
        );
    }
    md.push('\n');
}

/// The queries' table with no comparison on the lines of [`PRECOMPUTED`].
fn without_precomputed(table: &str) -> String {
    let mut out = String::new();
    for line in table.lines() {
        let precomputed = PRECOMPUTED.iter().any(|q| line.starts_with(&format!("| {q} ")));
        match line.trim_end_matches(" |").rsplit_once(" | ") {
            Some((cells, _)) if precomputed => {
                let _ = writeln!(out, "{cells} | not compared: precomputed |");
            }
            _ => {
                let _ = writeln!(out, "{line}");
            }
        }
    }
    out
}

/// The `start` measures with the rivals' own work alone (`work_s`).
fn work_only(systems: &Value) -> Value {
    let mut out = systems.clone();
    for v in out.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
        if let Some(work) = v.get("work_s").cloned() {
            let times: Vec<f64> = work
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_f64)
                .collect();
            v["median_s"] = json!(median(&times));
            v["runs_s"] = work;
        }
    }
    out
}

fn megabytes(measure: &Value) -> String {
    measure["peak_mb"]
        .as_f64()
        .map_or("–".into(), |m| format!("{m:.0} MB"))
}

fn report(r: &Value) -> String {
    let mut md = String::new();
    let rows = r["rows"].as_u64().unwrap_or(0);
    let _ = writeln!(md, "## {} M rows\n", rows / 1_000_000);
    let _ = writeln!(md, "Machine: `{}`. Versions: `{}`.", r["machine"], r["versions"]);
    let _ = writeln!(md, "Files (bytes): `{}`.\n", r["files"]);

    let everyone: Vec<&str> = std::iter::once(BICRAFT).chain(RIVALS.iter().copied()).collect();
    let _ = writeln!(md, "### Queries, data in memory, no cached answer\n");
    let cases: Vec<(String, &Value)> = QUERIES
        .iter()
        .map(|(id, name)| (format!("{id} {name}"), &r["query"][*id]))
        .collect();
    let mut columns = everyone.clone();
    columns.push(CACHED);
    let mut queries = String::new();
    table(&mut queries, "Query", &columns, &cases);
    md.push_str(&without_precomputed(&queries));

    let _ = writeln!(md, "### From a file to the first answer (cold)\n");
    let started: Vec<&str> = everyone
        .iter()
        .copied()
        .filter(|s| *s != "duckdb-plain")
        .collect();
    let cases: Vec<(String, &Value)> = QUERIES
        .iter()
        .filter(|(id, _)| START.contains(id))
        .map(|(id, name)| (format!("{id} {name}"), &r["start"][*id]))
        .collect();
    table(&mut md, "Query", &started, &cases);
    let _ = writeln!(
        md,
        "The same runs with the start of Python and the libraries' imports left out of the rivals' \
         times (BIcraft's are whole):\n"
    );
    let without: Vec<(String, Value)> = cases.iter().map(|(n, v)| (n.clone(), work_only(v))).collect();
    let cases: Vec<(String, &Value)> = without.iter().map(|(n, v)| (n.clone(), v)).collect();
    table(&mut md, "Query", &started, &cases);

    let _ = writeln!(md, "### Loading the fact into columns in memory\n");
    let cases: Vec<(String, &Value)> = ["csv-cold", "csv-warm", "parquet-cold", "parquet-warm"]
        .iter()
        .map(|k| ((*k).to_string(), &r["load"][*k]))
        .collect();
    table(&mut md, "File", &everyone, &cases);
    let _ = writeln!(
        md,
        "BIcraft, CSV files to a compressed `.pbix` on disk: {}, peak {}.\n",
        cell(&r["build"][BICRAFT]),
        megabytes(&r["build"][BICRAFT])
    );

    let _ = writeln!(md, "### The fact out of a `.pbix`\n");
    let cases: Vec<(String, &Value)> = ["cold", "warm"]
        .iter()
        .map(|k| ((*k).to_string(), &r["pbix"][*k]))
        .collect();
    table(&mut md, "File", &[BICRAFT, "pbixray"], &cases);

    let _ = writeln!(md, "### Peak memory of the process\n");
    let names: Vec<&str> = everyone.iter().map(|s| label(s)).collect();
    let _ = writeln!(md, "| What | {} | PBIXRay |", names.join(" | "));
    let _ = writeln!(md, "|---|{}", "---:|".repeat(everyone.len() + 1));
    let mut line = |what: &str, systems: &Value| {
        let cells: Vec<String> = everyone
            .iter()
            .chain(&["pbixray"])
            .map(|s| megabytes(&systems[*s]))
            .collect();
        let _ = writeln!(md, "| {what} | {} |", cells.join(" | "));
    };
    line("Load from CSV", &r["load"]["csv-warm"]);
    line("Load from Parquet", &r["load"]["parquet-warm"]);
    line("Every query, load included", &r["query"]["memory"]);
    line("The fact out of a `.pbix`", &r["pbix"]["warm"]);
    md
}

fn write_report(work: &Path) -> Result<(), String> {
    let mut sizes: Vec<(u64, Value)> = std::fs::read_dir(work)
        .map_err(|e| format!("{}: {e}", work.display()))?
        .filter_map(|e| read_json(&e.ok()?.path().join("results.json")).ok())
        .map(|r| (r["rows"].as_u64().unwrap_or(0), r))
        .collect();
    sizes.sort_by_key(|(rows, _)| *rows);
    let md: Vec<String> = sizes.iter().map(|(_, r)| report(r)).collect();
    let path = work.join("report.md");
    crate::engine_bench::write(&path, &md.join("\n"))?;
    eprintln!("{}", path.display());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// BIcraft's readers, in a process of their own
// ---------------------------------------------------------------------------------------------

#[cfg(not(feature = "bench"))]
fn one(_args: &[&str]) -> Result<(), String> {
    Err("open-bench one needs the bench feature".into())
}

/// The types the rivals' readers infer.
#[cfg(feature = "bench")]
const TYPES: &[(&str, &str)] = &[
    ("Date", "type date"),
    ("ProduitKey", "Int64.Type"),
    ("MagasinKey", "Int64.Type"),
    ("ClientKey", "Int64.Type"),
    ("Quantite", "Int64.Type"),
    ("Montant", "type number"),
];

/// `csv FILE`, `parquet FILE` (a Power Query import whose columns are kept in memory) or
/// `pbix FILE` (the stored columns): seconds, peak memory, checksum.
#[cfg(feature = "bench")]
fn one(args: &[&str]) -> Result<(), String> {
    use bicraft_data::CellValue;
    let (Some(kind), Some(path)) = (args.first(), args.get(1)) else {
        return Err("one: csv|parquet|pbix FILE".into());
    };
    let path = Path::new(path);
    let mut sums = Sums::default();
    let t = Instant::now();
    let (load_s, peak) = if *kind == "pbix" {
        let pkg = bicraft_opc::Package::open(path).map_err(|e| e.to_string())?;
        let part = pkg
            .require(bicraft_pbix::DATA_MODEL)
            .and_then(|p| p.bytes())
            .map_err(|e| e.to_string())?;
        let limits = bicraft_pbix::DataModelLimits::default();
        let editor =
            bicraft_pbix::structural::DataModelEditor::open(&part, &limits).map_err(|e| e.to_string())?;
        let columns: Vec<Vec<CellValue>> = TYPES
            .iter()
            .map(|(name, _)| editor.column_values("Ventes", name).map_err(|e| e.to_string()))
            .collect::<Result<_, String>>()?;
        let done = (t.elapsed().as_secs_f64(), crate::csv_bench::peak_mb());
        sums.rows = columns.first().map_or(0, Vec::len);
        columns.iter().flatten().for_each(|v| sums.add(v));
        done
    } else {
        let m = if *kind == "csv" {
            crate::engine_bench::m_csv(path, TYPES)
        } else {
            let p = path.display().to_string().replace('"', "\"\"");
            format!("Parquet.Document(File.Contents(\"{p}\"))")
        };
        let chunks = import(&m, path)?;
        let done = (t.elapsed().as_secs_f64(), crate::csv_bench::peak_mb());
        for chunk in &chunks {
            sums.rows = sums.rows.saturating_add(chunk.row_count());
            for c in chunk.columns() {
                (0..chunk.row_count())
                    .filter_map(|i| c.values.get(i))
                    .for_each(|v| sums.add(&v));
            }
        }
        done
    };
    let checksum = json!([sums.rows, sums.ints, sums.amount, sums.days]);
    println!(
        "{}",
        json!({"load_s": load_s, "peak_mb": peak, "checksum": checksum})
    );
    Ok(())
}

/// The table an M query gives, as the columns a refresh receives, all kept in memory.
#[cfg(feature = "bench")]
fn import(m: &str, file: &Path) -> Result<Vec<bicraft_data::Chunk>, String> {
    use bicraft_data::{Limits, SourceOptions, m::Chunked};
    let opts = SourceOptions {
        limits: Limits {
            max_bytes: usize::MAX / 2,
            max_rows: usize::MAX / 2,
            max_steps: u64::MAX / 2,
            max_millis: 0,
            ..Limits::default()
        },
        file_roots: file.parent().map(Path::to_path_buf).into_iter().collect(),
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let mut chunks = Vec::new();
    let mut sink = |c: bicraft_data::Chunk| {
        chunks.push(c);
        Ok(())
    };
    match bicraft_data::m::load_m_chunks(m, &opts, &mut sink).map_err(|e| e.to_string())? {
        Chunked::Streamed { .. } => Ok(chunks),
        Chunked::Whole(c) => Ok(vec![c]),
    }
}

/// The checksum of the fact, as `driver.py` makes it: rows, the whole numbers, the amounts, the
/// dates in days since 1970-01-01.
#[cfg(feature = "bench")]
#[derive(Default)]
struct Sums {
    rows: usize,
    ints: i64,
    amount: f64,
    days: f64,
}

#[cfg(feature = "bench")]
impl Sums {
    fn add(&mut self, v: &bicraft_data::CellValue) {
        use bicraft_data::CellValue;
        match v {
            CellValue::Int(i) => self.ints = self.ints.saturating_add(*i),
            CellValue::Real(x) => self.amount += x,
            CellValue::Decimal(d) => self.amount += *d as f64 / 1e4,
            // the serial counts from 1899-12-30
            CellValue::DateTime(d) => self.days += d - 25_569.0,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_the_same_up_to_the_rounding_of_doubles_only() {
        let a = json!([["Cat01", 1_000_000.0], ["Cat02", 5]]);
        assert!(same(&a, &json!([["Cat01", 1_000_000.000_000_1], ["Cat02", 5.0]])));
        assert!(!same(&a, &json!([["Cat01", 1_000_000.01], ["Cat02", 5]])));
        assert!(!same(&a, &json!([["Cat02", 5], ["Cat01", 1_000_000.0]])));
        assert!(!same(&a, &json!([["Cat01", 1_000_000.0]])));
    }

    #[test]
    fn a_time_counts_only_with_the_answer_most_systems_gave() {
        let mut systems = json!({
            "bicraft": {"median_s": 1.0, "rows": [[1]]},
            "duckdb": {"median_s": 2.0, "rows": [[1]]},
            "polars": {"median_s": 0.1, "rows": [[2]]},
        });
        mark(&mut systems, "rows");
        assert_eq!(counted(&systems["polars"]), None);
        // the wrong answer's shorter time is not the one BIcraft is compared with
        assert!(verdict(&systems, &["duckdb", "polars"]).contains("faster than DuckDB"));

        // one against one: nobody is known to be right
        let mut two = json!({
            "bicraft": {"median_s": 1.0, "rows": [[1]]},
            "duckdb": {"median_s": 2.0, "rows": [[2]]},
        });
        mark(&mut two, "rows");
        assert_eq!(verdict(&two, &["duckdb"]), "–");
    }

    #[test]
    fn a_precomputed_answer_is_not_shown_as_a_win() {
        let mut results = json!({"rows": 1_000_000, "query": {}});
        for q in ["Q01", "Q03"] {
            results["query"][q] = json!({"bicraft": {"median_s": 1.0}, "duckdb": {"median_s": 2.0}});
        }
        let md = report(&results);
        let line = |q: &str| md.lines().find(|l| l.starts_with(&format!("| {q} "))).unwrap();
        assert!(line("Q03").contains("faster"), "{}", line("Q03"));
        assert!(!line("Q01").contains("faster"), "{}", line("Q01"));
    }

    #[test]
    fn a_loss_is_said_as_plainly_as_a_win() {
        let systems =
            json!({"bicraft": {"median_s": 3.0}, "duckdb": {"median_s": 1.0}, "polars": {"median_s": 2.0}});
        let said = verdict(&systems, &["duckdb", "polars"]);
        assert!(said.contains("slower than DuckDB"), "{said}");
    }
}

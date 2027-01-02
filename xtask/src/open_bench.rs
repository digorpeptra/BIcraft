//! `cargo xtask open-bench`: BIcraft's speed and memory beside other open source projects
//! (DuckDB, Polars, DataFusion, pandas; PBIXRay for the data of a `.pbix`) on the engine bench's
//! synthetic star schema (oracles/open-bench/RESULTS.md).
//!
//! `all` does everything in `--work DIR`: a Python virtual environment with the pinned rivals
//! (`oracles/open-bench/requirements.txt`), the release `bicraft-cli`, the data of each size, the
//! measures (`DIR/r<N>/results.json`) and the tables (`DIR/report.md`); `report` writes the tables
//! again from the measures. `--threads N` keeps every system on N processors (`taskset`) and
//! writes `results-tN.json`; `--base DIR` measures the `bicraft-cli` and `xtask` of an earlier
//! version (built there by hand) as one more column, compared with no rival. The systems take
//! turns, one run each per round, so that a slow moment of the machine falls on all of them, and
//! those whose runs spread more than [`SPREAD`] run again ([`turns`]). What it measures:
//!
//! - **load**: `Ventes` from CSV and from Parquet into columns in memory, a fresh process per run,
//!   the file out of the page cache (cold) or in it (warm); a row count and sums of every column
//!   are compared. BIcraft's `build` row does more: CSV to a compressed `.pbix` on disk;
//! - **query**: the data in memory, `--runs` rounds of one process per system; in each process
//!   every query runs once untimed, then [`REPEATS`] times, whose median is the round's time.
//!   BIcraft's caches of answers are emptied before each run (`dax.clear_cache`); its repeats
//!   answered by them are a row of their own;
//! - **start**: a fresh process, the data file out of the page cache, to the first answer: BIcraft
//!   opens the `.pbix`, the rivals query the Parquet file, and DuckDB its own database file too;
//! - **pbix**: `Ventes` read out of the `.pbix` into columns, by BIcraft and by PBIXRay;
//! - **unseen** (only when named in `--parts`): the drawn models and questions of
//!   `engine-bench unseen` ([`unseen`]).
//!
//! `set` measures one set of data whole, a drawn seed or a real one, loading and memory counted beside
//! the questions ([`whole`]); `join` makes one table of the sets of one machine or several ([`grand`]);
//! `grown` says what a larger size costs ([`large`]), `shared` asks for several people at once ([`shared`]).
//!
//! A time counts only when the system's answer is the one most systems gave ([`agreeing`]).
//! Linux only: the page cache is emptied with `dd` and peak memory is read from `/proc`.
//!
//! Role: measure query table (cli)

#[path = "open_bench/added.rs"]
mod added;
#[path = "open_bench/cold.rs"]
mod cold;
#[path = "open_bench/composed.rs"]
mod composed;
#[path = "open_bench/database.rs"]
mod database;
#[path = "open_bench/grand.rs"]
mod grand;
#[path = "open_bench/large.rs"]
mod large;
#[path = "open_bench/shared.rs"]
mod shared;
#[path = "open_bench/unseen.rs"]
mod unseen;
#[path = "open_bench/whole.rs"]
mod whole;

use std::cmp::Reverse;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::engine_bench::{Mcp, eval_params, median, num, opt, peak_rss, read_json, result_sets, str_of};
use crate::engine_unseen::sql::Dialect;

const USAGE: &str = "\
usage: cargo xtask open-bench <step>   (Linux; oracles/open-bench/RESULTS.md)
  all --work DIR [--rows 1000000,10000000] [--runs 7] [--parts load,build,query,start,pbix]
      [--threads N] [--base DIR] [--quiet-wait MINUTES]
                                  sets the rivals up in DIR/venv, builds bicraft-cli, makes the
                                  data, measures and writes DIR/report.md; --parts measures
                                  again only these and keeps the other results; --threads:
                                  processors every system may use; --base: the bicraft-cli and
                                  xtask (--features bench) of an earlier version, one more column
  all --work DIR --parts unseen --seed S [--rows N,N] [--runs 5] [--threads N] [--only K1,K2]
      [--timeout-ms 30000] [--memory-mb 3000] [--keep] [--dates | --lists] [--base DIR]
      [--bin EXE] [--rivals duckdb,datafusion,polars] [--cores 1,2,4 [--seen 4]]
                                  the drawn models of engine-bench unseen and their questions, asked
                                  of every engine, or of DuckDB and those of --rivals; goes on where it
                                  stopped; alone in --parts;
                                  --dates: questions of measures over other days instead;
                                  --lists: the lists of rows of a fact alone (DIR/lists-tN);
                                  --bin: a release bicraft-cli built already;
                                  --cores: each model asked again with these numbers of threads and
                                  as many processors, or --seen of them (DIR/cores-tN; the tables are
                                  written by oracles/open-bench/cores.py)
  report --work DIR               DIR/report.md again from DIR/r*/results*.json
  set --work DIR --set SEED|weather|scenes|flights [--rows 10000000] [--sample N]
      [--threads N] [--only K1,K2] [--timeout-ms 30000] [--bin EXE] [--every-text-twice]
      [--questions all|older|new|composed [--seed S]] [--drop-data] [--pieces]
      [--files-only]
                                  one set whole, everything counted (METHOD.md): loading, memory, every
                                  model and question, each engine's own file; results in
                                  DIR/sets/<set>, one file for each model; goes on where it stopped.
                                  --files-only: makes the files, load.json and ask.json of each model for
                                  the example import_bench of bicraft-engine, and measures nothing.
                                  A set stays whole on one machine; several sets go to several alike.
                                  --sample: one row of a real set's facts in N; its data are kept in
                                  DIR/data for the next build of the engine, unless --drop-data.
                                  --questions: of a drawn seed, the older ones (sixteen models), the
                                  forms added since (METHOD.md, rules 41 to 46), or both, the default;
                                  the older ones open each file cold for one question, not three.
                                  composed: twenty questions a model put together from pieces (COMPOSED.md), no form
                                  known beforehand, over a drawn set or, with a --seed, a real one; no file is made or opened for them
                                  On 4 cores expect some 40 minutes for a seed at 10 M rows and the
                                  older questions, 100 for the added ones, 130 for both, its files made
                                  (6 minutes of them), 5 for `scenes`; at 100,000 rows 4 for the older
                                  ones, 11 for the added
                                  From 40 M rows on, name the models with --only: their files are made by
                                  pieces (--pieces: at any size), the older questions are asked unless
                                  --questions says otherwise, two rounds are run, three where two engines are near.
                                  Three models at 100 M rows: 50 minutes on 4 cores, 15 GB of disk
  grown DIR/sets/S-10000000 DIR/sets/S-100000000
                                  how much longer each engine takes at the larger size of a seed
  shared --work DIR --set SEED|weather|scenes|flights --only K1,K2 [--rows 10000000] [--sample N]
      [--askers 1,4,16] [--seconds 20] [--threads N] [--bin EXE] [--before EXE]
                                  several askers at once, one engine after the other, each through the same
                                  questions in an order of its own; results in DIR/shared/<set>.
                                  Three models: 20 minutes.
                                  --before: an earlier bicraft-cli in the rivals' place, the two by turns;
                                  results in DIR/shared-before/<set>
  cold --work DIR --set SEED [--rows 10000000] [--only K1,K2] [--threads N] [--bin EXE]
                                  the files of a set opened cold alone (METHOD.md, rules 41 to 43); results in
                                  DIR/cold/<set>, the engines' own files kept beside the data for the next build
  database --work DIR --set SEED|weather --only K1,K2 [--rows N] [--sample N] [--port 55432] [--server-data DIR]
                                  the same tables loaded from a PostgreSQL server that the run makes and starts on this machine
                                  (its package installed, run as root), results in DIR/sets/<set>/database
  join DIR/sets/A DIR/sets/B ... [--out FILE] [--partial]
                                  the table of everything; refuses sets of unlike machines, builds,
                                  engines, harness or settings, and a set not measured to its end";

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
/// (docs/dev/kept-results.md, "What the key of a result says").
const PRECOMPUTED: &[&str] = &["Q01", "Q06"];
/// The queries of the `start` part.
const START: &[&str] = &["Q03", "Q05", "Q06", "Q10", "Q15", "Q17"];

const BICRAFT: &str = "bicraft";
/// BIcraft's repeated queries, answered from its caches: shown, never compared.
const CACHED: &str = "bicraft-cached";
/// The earlier BIcraft of `--base`: shown, never compared with the rivals.
const BASE: &str = "bicraft-base";
/// The widest spread, (longest − shortest) / median, that is not run again.
const SPREAD: f64 = 0.1;
/// How many times a system with a wide spread is measured in all; the last measure is the one
/// kept, whatever it says.
const ATTEMPTS: usize = 3;
/// Timed runs of a query in one process.
const REPEATS: usize = 3;
/// The rivals of `load` and `query`; `start` leaves out `duckdb-plain`, whose tables stay in the
/// file as `duckdb`'s do.
const RIVALS: &[&str] = &["duckdb", "duckdb-plain", "polars", "datafusion", "pandas"];

/// DuckDB over its own database file: in the part `start` only.
const DUCKDB_FILE: &str = "duckdb-file";

const PARTS: &[&str] = &["load", "build", "query", "start", "pbix"];
/// The part with models and questions of its own.
const UNSEEN: &str = "unseen";

fn label(system: &str) -> &str {
    match system {
        BICRAFT => "BIcraft",
        CACHED => "BIcraft, repeated (cached)",
        BASE => "BIcraft, base",
        "duckdb" => "DuckDB",
        "duckdb-plain" => "DuckDB, uncompressed",
        DUCKDB_FILE => "DuckDB, its own file",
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
        Some("all" | "one" | "loads") if !cfg!(target_os = "linux") => {
            Err("open-bench measures on Linux only (page cache, /proc)".into())
        }
        Some("set" | "shared" | "cold" | "database") if !cfg!(target_os = "linux") => {
            Err("open-bench measures on Linux only (page cache, /proc)".into())
        }
        // (the data of ten million rows are written by this program: an hour unoptimised)
        Some("set" | "shared" | "cold" | "database") if cfg!(debug_assertions) => {
            let mut c = crate::cargo();
            c.args(["run", "--release", "--quiet", "-p", "xtask", "--", "open-bench"]);
            c.args(args);
            crate::run(c, "cargo run --release -p xtask -- open-bench")
        }
        Some("set") => set(&a),
        Some("shared") => several(&a),
        Some("cold") => {
            print!("{}", whole_set(&a)?.run_cold()?);
            Ok(())
        }
        Some("database") => from_database(&a),
        Some("grown") => match a.get(1..) {
            Some([small, large]) => {
                print!("{}", large::report(small, large)?);
                Ok(())
            }
            _ => Err(USAGE.into()),
        },
        Some("join") => {
            let mut rest = a.get(1..).unwrap_or(&[]).iter();
            let (mut dirs, mut out, mut partial) = (Vec::new(), None, false);
            while let Some(arg) = rest.next() {
                match *arg {
                    "--out" => out = rest.next(),
                    "--partial" => partial = true,
                    dir => dirs.push(dir),
                }
            }
            let md = grand::join(&dirs, partial)?;
            match out {
                Some(file) => crate::engine_bench::write(Path::new(file), &md),
                None => {
                    print!("{md}");
                    Ok(())
                }
            }
        }
        // (the drawn questions of a binary built already need no crate of the workspace)
        Some("all" | "one" | "loads") if !cfg!(feature = "bench") && opt(&a, "--bin").is_none() => {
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
        Some("loads") => loads(a.get(1..).unwrap_or(&[])),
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
    /// BIcraft, then the one of `--base`.
    own: Vec<Own>,
    runs: usize,
}

/// One version of BIcraft.
struct Own {
    name: &'static str,
    /// The release `bicraft-cli`.
    bin: PathBuf,
    /// Its `xtask` with the bench feature, for the in-process readers.
    xtask: PathBuf,
    /// The file it writes and reads, in the data's folder.
    pbix: &'static str,
}

fn all(a: &[&str]) -> Result<(), String> {
    let work = work_dir(a)?;
    let sizes: Vec<u64> = opt(a, "--rows")
        .unwrap_or("1000000,10000000")
        .split(',')
        .map(|n| n.parse().map_err(|e| format!("--rows {n}: {e}")))
        .collect::<Result<_, _>>()?;
    let parts: Vec<&str> = opt(a, "--parts").map_or_else(|| PARTS.to_vec(), |p| p.split(',').collect());
    let drawn = parts == [UNSEEN];
    if let Some(p) = parts.iter().find(|p| !PARTS.contains(p) && !drawn) {
        return Err(format!(
            "unknown part `{p}` ({}, or {UNSEEN} alone)",
            PARTS.join(", ")
        ));
    }
    let runs = num(a, "--runs")?
        .unwrap_or(if drawn { 5 } else { 7 })
        .clamp(1, 100);
    let quiet = Duration::from_secs(num(a, "--quiet-wait")?.unwrap_or(30).saturating_mul(60));

    let xtask = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut own = vec![Own {
        name: BICRAFT,
        bin: xtask.with_file_name("bicraft-cli"),
        xtask,
        pbix: PBIX,
    }];
    if let Some(dir) = opt(a, "--base") {
        let dir = crate::engine_bench::plain_dir(Path::new(dir))?;
        own.push(Own {
            name: BASE,
            bin: dir.join("bicraft-cli"),
            xtask: dir.join("xtask"),
            pbix: "bench-base.pbix",
        });
    }
    let bench = Bench {
        own,
        work,
        runs: usize::try_from(runs).map_err(|e| e.to_string())?,
    };
    let mut bench = bench;
    match (opt(a, "--bin"), bench.own.first_mut()) {
        (Some(bin), Some(own)) if drawn => own.bin = PathBuf::from(bin),
        (Some(_), _) => return Err(format!("--bin goes with --parts {UNSEEN}")),
        _ => crate::run_cargo(&["build", "--release", "-p", "bicraft-cli"])?,
    }
    bench.setup_rivals()?;
    let pinned = num(a, "--threads")?;
    if let Some(n) = pinned {
        pin(usize::try_from(n).map_err(|e| e.to_string())?)?;
    }
    if drawn {
        let plan = bench.unseen(a)?;
        for rows in sizes {
            let state = crate::bench::wait_quiet(quiet).unwrap_or_else(|why| format!("BUSY MACHINE: {why}"));
            eprintln!("{rows} rows, {UNSEEN}, seed {} ({state})", plan.seed);
            plan.run(rows)?;
        }
        return write_report(&bench.work);
    }
    for rows in sizes {
        let dir = bench.work.join(format!("r{rows}"));
        bench.data(&dir, rows)?;
        let file = dir.join(pinned.map_or("results.json".into(), |n| format!("results-t{n}.json")));
        let mut results = read_json(&file).unwrap_or_else(|_| json!({}));
        results["rows"] = json!(rows);
        results["runs"] = json!(bench.runs);
        results["machine"] = machine();
        results["versions"] = bench.driver(&["versions"])?;
        for own in &bench.own {
            results["versions"][own.name] = json!(command_text(&own.bin, &["--version"]));
        }
        results["files"] = file_sizes(&dir);
        for part in &parts {
            // the build part makes the `.pbix` the later ones read
            let state = crate::bench::wait_quiet(quiet).unwrap_or_else(|why| format!("BUSY MACHINE: {why}"));
            eprintln!("{rows} rows, {part} ({state})");
            let before = stolen();
            let mut measured = match *part {
                "load" => bench.loads(&dir)?,
                "build" => bench.builds(&dir)?,
                "query" => bench.queries(&dir)?,
                "start" => bench.starts(&dir)?,
                _ => bench.pbix(&dir)?,
            };
            measured["machine_state"] = json!(state);
            measured["stolen_percent"] = json!(stolen_percent(before, stolen()));
            results[*part] = measured;
            let text = serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?;
            crate::engine_bench::write(&file, &text)?;
        }
    }
    write_report(&bench.work)
}

/// `open-bench set`.
fn set(a: &[&str]) -> Result<(), String> {
    let out = whole_set(a)?.run()?;
    eprintln!("cargo xtask open-bench join {}", out.display());
    Ok(())
}

/// `open-bench shared`.
fn several(a: &[&str]) -> Result<(), String> {
    let count = |n: &str| n.trim().parse().map_err(|e| format!("--askers {n}: {e}"));
    let askers = match opt(a, "--askers") {
        Some(all) => all.split(',').map(count).collect::<Result<Vec<usize>, _>>()?,
        None => shared::ASKERS.to_vec(),
    };
    if askers.iter().any(|n| !(1..=64).contains(n)) {
        return Err("--askers: from 1 to 64".into());
    }
    let shared = shared::Shared {
        askers,
        time: Duration::from_secs(num(a, "--seconds")?.unwrap_or(20).max(1)),
        before: opt(a, "--before").map(PathBuf::from),
        whole: whole_set(a)?,
    };
    print!("{}", shared::report(&shared.run()?)?);
    Ok(())
}

/// `open-bench database`.
fn from_database(a: &[&str]) -> Result<(), String> {
    let port = num(a, "--port")?.unwrap_or(55_432);
    let d = database::Database {
        port: u16::try_from(port).map_err(|e| format!("--port: {e}"))?,
        data: PathBuf::from(opt(a, "--server-data").unwrap_or("/var/lib/postgresql/open-bench")),
        whole: whole_set(a)?,
    };
    print!("{}", database::report(&[&d.run()?.display().to_string()])?);
    Ok(())
}

/// The set that the options name, its engines ready.
fn whole_set(a: &[&str]) -> Result<whole::Whole, String> {
    let work = work_dir(a)?;
    let of = whole::Of::parse(opt(a, "--set").ok_or("--set SEED, weather, scenes or flights is required")?)?;
    let bin = match opt(a, "--bin") {
        Some(bin) => PathBuf::from(bin),
        None => {
            crate::run_cargo(&["build", "--release", "-p", "bicraft-cli"])?;
            let xtask = std::env::current_exe().map_err(|e| e.to_string())?;
            xtask.with_file_name("bicraft-cli")
        }
    };
    let bench = Bench {
        own: vec![Own {
            name: BICRAFT,
            bin,
            xtask: PathBuf::new(),
            pbix: PBIX,
        }],
        work,
        runs: whole::ROUNDS.0,
    };
    bench.setup_rivals()?;
    if let Some(n) = num(a, "--threads")? {
        pin(usize::try_from(n).map_err(|e| e.to_string())?)?;
    }
    let mut plan = bench.unseen(&["--seed", "0"])?;
    plan.only = opt(a, "--only")
        .map(|s| s.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    plan.timeout = Duration::from_millis(num(a, "--timeout-ms")?.unwrap_or(30_000));
    let every_text_twice = a.contains(&"--every-text-twice");
    let rows = num(a, "--rows")?.unwrap_or(10_000_000);
    // (a hundred million rows and several askers have the thirty questions they were measured with)
    let shared = a.first() == Some(&"shared");
    let default = if shared || large::is(rows) { "older" } else { "all" };
    let asked = added::Asked::parse(opt(a, "--questions").unwrap_or(default))?;

    let mut versions = bench.driver(&["versions"])?;
    versions[BICRAFT] = json!(command_text(&plan.bin, &["--version"]));
    let machine = machine();
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
    let (harness, data) = harness(&plan.scripts)?;
    let about = json!({
        "cpu": machine["cpu"], "threads": machine["threads"], "memory_gb": (whole::memory_mb() / 1024.0).round(),
        "machine_id": boot.trim(), "machine": machine, "versions": versions, "harness": harness, "data": data,
        "settings": {"rounds": [whole::ROUNDS.0, whole::ROUNDS.1], "timeout_ms": plan.timeout.as_millis(), "every_text_twice": every_text_twice,
            "questions": asked.name()},
        "disk": cold::probe(&plan)?,
    });
    let files_only = a.contains(&"--files-only");
    if !files_only {
        let state = crate::bench::wait_quiet(Duration::from_secs(300))
            .unwrap_or_else(|why| format!("BUSY MACHINE: {why}"));
        eprintln!("{state}");
        if large::is(rows) {
            large::end_alone()?;
        }
    }
    let real = matches!(of, whole::Of::Real(_));
    Ok(whole::Whole {
        plan,
        of,
        rows,
        sample: num(a, "--sample")?.unwrap_or(1).max(1),
        asked,
        compose_seed: match (asked, num(a, "--seed")?) {
            (_, Some(seed)) => seed,
            (added::Asked::Composed, None) if real => {
                return Err("--questions composed over a real set needs --seed".into());
            }
            _ => 0,
        },
        every_text_twice,
        drop_data: a.contains(&"--drop-data"),
        files_only,
        pieces: a.contains(&"--pieces"),
        about,
    })
}

/// What says that two programs measure alike, and that they make the same data: the sums of their sources
/// and scripts.
fn harness(scripts: &Path) -> Result<(String, String), String> {
    let read = |names: &[&str]| -> Result<String, String> {
        let one = |n: &&str| std::fs::read_to_string(scripts.join(n)).map_err(|e| format!("{n}: {e}"));
        names.iter().map(one).collect()
    };
    let sum = |texts: &[&str]| {
        let bytes = texts.iter().flat_map(|t| t.bytes()).filter(|b| *b != b'\r');
        let fnv = |h: u64, b: u8| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        format!("{:016x}", bytes.fold(0xcbf2_9ce4_8422_2325, fnv))
    };
    let models = include_str!("engine_unseen/models.rs");
    let ours = [
        include_str!("open_bench.rs"),
        include_str!("open_bench/unseen.rs"),
        include_str!("open_bench/whole.rs"),
        include_str!("open_bench/added.rs"),
        include_str!("open_bench/cold.rs"),
        include_str!("open_bench/large.rs"),
        include_str!("engine_unseen/asks.rs"),
        include_str!("engine_unseen/forms.rs"),
        include_str!("engine_unseen/compose.rs"),
        include_str!("engine_unseen/compose_sql.rs"),
        include_str!("engine_unseen/ground.rs"),
        include_str!("engine_unseen/sql.rs"),
        include_str!("engine_unseen/forms_sql.rs"),
        models,
    ];
    let real = [
        "real.py",
        "real/weather.txt",
        "real/scenes.txt",
        "real/flights.txt",
    ];
    let theirs = read(&["unseen.py", "driver.py", "pagecache.py", "requirements.txt"])? + &read(&real)?;
    // (the rest of these scripts asks the engines: the files stay good when it changes)
    let made: String = ["unseen.py", "real.py"]
        .iter()
        .map(|n| {
            Ok(read(&[n])?
                .split("# --- end of what makes the files")
                .next()
                .unwrap_or("")
                .to_string())
        })
        .collect::<Result<_, String>>()?;
    let mut all = ours.to_vec();
    all.push(&theirs);
    Ok((sum(&all), sum(&[models, &made])))
}

fn command_text(program: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

/// The numbers of threads of `--cores`, each with the processors its engines see (`--seen`, else as
/// many).
fn cores(a: &[&str]) -> Result<Vec<(usize, usize)>, String> {
    let all = threads();
    let seen = num(a, "--seen")?;
    let mut found = Vec::new();
    for n in opt(a, "--cores").into_iter().flat_map(|t| t.split(',')) {
        let threads: usize = n.trim().parse().map_err(|e| format!("--cores {n}: {e}"))?;
        let seen = match seen {
            Some(s) => usize::try_from(s).map_err(|e| e.to_string())?,
            None => threads,
        };
        if threads == 0 || seen < threads || seen > all {
            return Err(format!("--cores {n}, {seen} processors: this machine has {all}"));
        }
        found.push((threads, seen));
    }
    Ok(found)
}

/// Keeps this process, and every process it starts, on the last `n` processors.
fn pin(n: usize) -> Result<(), String> {
    let all = threads();
    let first = all
        .checked_sub(n)
        .filter(|_| n > 0)
        .ok_or_else(|| format!("--threads {n}: this machine has {all}"))?;
    let mut c = Command::new("taskset");
    c.args(["-a", "-c", "-p", &format!("{first}-{}", all.saturating_sub(1))]);
    c.arg(std::process::id().to_string()).stdout(Stdio::null());
    crate::run(c, "taskset")
}

/// Processor time so far, in ticks: all of it, and what the host gave to other guests.
fn stolen() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let cpu: Vec<u64> = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .filter_map(|v| v.parse().ok())
        .collect();
    Some((cpu.iter().sum(), *cpu.get(7)?))
}

fn stolen_percent(before: Option<(u64, u64)>, after: Option<(u64, u64)>) -> Option<f64> {
    let ((t0, s0), (t1, s1)) = (before?, after?);
    let total = t1.checked_sub(t0).filter(|t| *t > 0)?;
    Some(100.0 * s1.saturating_sub(s0) as f64 / total as f64)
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
pub(crate) fn evict(file: &Path) -> Result<(), String> {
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

/// One measured run of a system: a JSON value with `load_s`.
type Run<'a> = Box<dyn Fn() -> Result<Value, String> + 'a>;

/// `runs` rounds in which every system runs once, each round starting with the next one; then the
/// systems whose runs spread more than [`SPREAD`] take turns again, [`ATTEMPTS`] times in all.
fn turns(runs: usize, systems: &[(&str, Run)]) -> Value {
    let mut out = json!({});
    let mut left: Vec<&(&str, Run)> = systems.iter().collect();
    for attempt in 1..=ATTEMPTS {
        let mut measured: Vec<Result<Vec<Value>, String>> = left.iter().map(|_| Ok(Vec::new())).collect();
        for round in 0..runs {
            for turn in 0..left.len() {
                let i = (turn + round) % left.len();
                let (Some((name, run)), Some(slot)) = (left.get(i), measured.get_mut(i)) else {
                    continue;
                };
                if let Ok(done) = slot {
                    match run() {
                        Ok(v) => done.push(v),
                        Err(e) => {
                            eprintln!("  {name}: {e}");
                            *slot = Err(e);
                        }
                    }
                }
            }
        }
        for ((name, _), runs) in left.iter().zip(measured) {
            out[*name] = runs.map_or_else(|e| json!({"error": e}), |r| summary(&r));
            out[*name]["attempts"] = json!(attempt);
        }
        left.retain(|(name, _)| wide(&out[*name]));
        if left.is_empty() {
            break;
        }
    }
    out
}

/// (longest − shortest) / median of a measure's runs.
fn spread(measure: &Value) -> Option<f64> {
    let runs = seconds(&measure["runs_s"]);
    let median = median(&runs).filter(|m| *m > 0.0)?;
    let low = runs.iter().copied().fold(f64::INFINITY, f64::min);
    let high = runs.iter().copied().fold(0.0, f64::max);
    Some((high - low) / median)
}

fn wide(measure: &Value) -> bool {
    spread(measure).is_some_and(|s| s > SPREAD)
}

fn seconds(runs: &Value) -> Vec<f64> {
    runs.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect()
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

    /// The part [`UNSEEN`], from its own options.
    fn unseen(&self, a: &[&str]) -> Result<unseen::Plan, String> {
        let only = opt(a, "--only").map(|s| s.split(',').map(str::to_string).collect());
        let rivals = match opt(a, "--rivals") {
            Some(names) => unseen::rivals(names)?,
            None => Dialect::ALL.to_vec(),
        };
        Ok(unseen::Plan {
            rivals,
            bin: self.own.first().ok_or("no bicraft-cli")?.bin.clone(),
            python: self.python(),
            scripts: crate::root().join("oracles").join("open-bench"),
            work: self.work.clone(),
            seed: num(a, "--seed")?.ok_or("--parts unseen: --seed is required")?,
            runs: self.runs,
            threads: threads(),
            cores: cores(a)?,
            seen: None,
            only: only.unwrap_or_default(),
            timeout: Duration::from_millis(num(a, "--timeout-ms")?.unwrap_or(30_000)),
            keep: a.contains(&"--keep"),
            dates: a.contains(&"--dates"),
            lists: a.contains(&"--lists"),
            base: self.own.get(1).map(|o| o.bin.clone()),
            memory: num(a, "--memory-mb")?.unwrap_or(3_000).saturating_mul(1 << 20),
            helper: "unseen.py",
            env: Vec::new(),
        })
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
    fn own(own: &Own, args: &[&str]) -> Result<Value, String> {
        let mut c = Command::new(&own.xtask);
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
        for own in &self.own {
            if !dir.join(own.pbix).is_file() {
                Self::build(own, dir)?;
            }
        }
        Ok(())
    }

    /// `bicraft-cli run --file build.json`: seconds and peak memory. Each version writes a file of
    /// its own.
    fn build(own: &Own, dir: &Path) -> Result<Value, String> {
        let mut commands = dir.join("build.json");
        if own.pbix != PBIX {
            let text = std::fs::read_to_string(&commands).map_err(|e| format!("build.json: {e}"))?;
            commands = dir.join(format!("{}.json", own.pbix));
            crate::engine_bench::write(&commands, &text.replace(PBIX, own.pbix))?;
        }
        let t = Instant::now();
        let mut child = Command::new(&own.bin)
            .args(["run", "--file"])
            .arg(&commands)
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", own.bin.display()))?;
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
        let file = dir.join(CSV);
        let systems: Vec<(&str, Run)> = self
            .own
            .iter()
            .map(|own| Self::reader(own.name, &file, false, move || Self::build(own, dir)))
            .collect();
        Ok(turns(self.runs, &systems))
    }

    /// One system's reader of a file, the file out of the page cache (`cold`) or in it.
    fn reader<'a>(
        name: &'a str,
        file: &'a Path,
        cold: bool,
        read: impl Fn() -> Result<Value, String> + 'a,
    ) -> (&'a str, Run<'a>) {
        let run = move || {
            if cold { evict(file) } else { warm(file) }?;
            read()
        };
        (name, Box::new(run))
    }

    fn loads(&self, dir: &Path) -> Result<Value, String> {
        let mut out = json!({});
        for (format, name) in [("csv", CSV), ("parquet", PARQUET)] {
            let file = dir.join(name);
            let path = file.display().to_string();
            let path = path.as_str();
            for (state, cold) in [("cold", true), ("warm", false)] {
                eprintln!("  {format} {state}");
                let own = self
                    .own
                    .iter()
                    .map(|own| Self::reader(own.name, &file, cold, move || Self::own(own, &[format, path])));
                let rivals = RIVALS
                    .iter()
                    .map(|s| Self::reader(s, &file, cold, move || self.driver(&["load", s, format, path])));
                let mut systems = turns(self.runs, &own.chain(rivals).collect::<Vec<_>>());
                mark(&mut systems, "checksum");
                out[format!("{format}-{state}")] = systems;
            }
        }
        Ok(out)
    }

    fn pbix(&self, dir: &Path) -> Result<Value, String> {
        let file = dir.join(PBIX);
        let path = file.display().to_string();
        let path = path.as_str();
        let mut out = json!({});
        for (state, cold) in [("cold", true), ("warm", false)] {
            let mut readers: Vec<(&str, Run)> = self
                .own
                .iter()
                .map(|own| Self::reader(own.name, &file, cold, move || Self::own(own, &["pbix", path])))
                .collect();
            readers.push(Self::reader("pbixray", &file, cold, || {
                self.driver(&["pbix", path])
            }));
            let mut systems = turns(self.runs, &readers);
            mark(&mut systems, "checksum");
            out[state] = systems;
        }
        Ok(out)
    }

    /// Rounds of one process per system, which runs every query; the systems with a wide spread
    /// take turns again, and only their wide cases are replaced.
    fn queries(&self, dir: &Path) -> Result<Value, String> {
        let folder = dir.display().to_string();
        let mut names: Vec<&str> = self.own.iter().map(|o| o.name).collect();
        names.extend(RIVALS);
        let mut out = json!({"memory": {}});
        for attempt in 1..=ATTEMPTS {
            let mut rounds: Vec<Vec<Value>> = names.iter().map(|_| Vec::new()).collect();
            for round in 0..self.runs {
                eprintln!("  attempt {attempt}, round {}: {}", round + 1, names.join(", "));
                for turn in 0..names.len() {
                    let i = (turn + round) % names.len();
                    let (Some(name), Some(slot)) = (names.get(i), rounds.get_mut(i)) else {
                        continue;
                    };
                    slot.push(match self.own.iter().find(|o| o.name == *name) {
                        Some(own) => Self::own_queries(own, dir)?,
                        None => self.driver(&["query", name, &folder, &REPEATS.to_string()])?,
                    });
                }
            }
            for (name, rounds) in names.iter().zip(&rounds) {
                keep_rounds(&mut out, name, rounds, attempt);
            }
            names.retain(|n| QUERIES.iter().any(|(id, _)| wide(&out[*id][*n])));
            if names.is_empty() {
                break;
            }
        }
        for (id, _) in QUERIES {
            mark(&mut out[*id], "rows");
        }
        Ok(out)
    }

    /// Every query over one MCP session, aggregations derived from a report off, in the shape of
    /// the driver's `query`; the repeats answered by the caches are in `repeated_s`.
    fn own_queries(own: &Own, dir: &Path) -> Result<Value, String> {
        let mut m = Mcp::start(&own.bin, false)?;
        let pbix = dir.join(own.pbix).display().to_string();
        let (_, opened) = m.command("file.open", json!({"path": pbix}))?;
        opened.map_err(|e| format!("file.open: {e}"))?;
        let mut queries = Vec::new();
        for (id, _) in QUERIES {
            let params = eval_params(&dax(id)?, 600_000);
            let (first, answer) = m.command("dax.evaluate", params.clone())?;
            let rows = match answer {
                Ok(v) => rows_of(&v),
                Err(e) => {
                    queries.push(json!({"id": id, "error": e}));
                    continue;
                }
            };
            let (mut runs, mut repeated) = (Vec::new(), Vec::new());
            for _ in 0..REPEATS {
                m.command("dax.clear_cache", json!({}))?.1?;
                let (s, r) = m.command("dax.evaluate", params.clone())?;
                r?;
                runs.push(s);
            }
            for _ in 0..REPEATS {
                let (s, r) = m.command("dax.evaluate", params.clone())?;
                r?;
                repeated.push(s);
            }
            queries.push(
                json!({"id": id, "first_s": first, "runs_s": runs, "repeated_s": repeated, "rows": rows}),
            );
        }
        let peak = m.peak_memory()["peak_working_set"].as_u64();
        m.close();
        Ok(json!({"queries": queries, "peak_mb": peak.map(mb)}))
    }

    fn starts(&self, dir: &Path) -> Result<Value, String> {
        let parquet = dir.join(PARQUET);
        let folder = dir.display().to_string();
        let database = dir.join("bench.duckdb");
        self.driver(&["duckdb-file", &folder])?;
        let mut out = json!({});
        for id in START {
            eprintln!("  {id}");
            let files: Vec<PathBuf> = self.own.iter().map(|own| dir.join(own.pbix)).collect();
            let own = self.own.iter().zip(&files).map(|(own, pbix)| {
                Self::reader(own.name, pbix, true, move || Self::own_start(own, pbix, id))
            });
            let folder = folder.as_str();
            let rivals = started().map(|s| {
                let file = if s == DUCKDB_FILE { &database } else { &parquet };
                Self::reader(s, file, true, move || {
                    let t = Instant::now();
                    let mut v = self.driver(&["start", s, id, folder])?;
                    v["load_s"] = json!(t.elapsed().as_secs_f64());
                    Ok(v)
                })
            });
            let mut systems = turns(self.runs, &own.chain(rivals).collect::<Vec<_>>());
            mark(&mut systems, "rows");
            out[*id] = systems;
        }
        Ok(out)
    }

    fn own_start(own: &Own, pbix: &Path, id: &str) -> Result<Value, String> {
        let t = Instant::now();
        let mut m = Mcp::start(&own.bin, false)?;
        let work = Instant::now();
        m.command("file.open", json!({"path": pbix.display().to_string()}))?
            .1?;
        let v = m.command("dax.evaluate", eval_params(&dax(id)?, 600_000))?.1?;
        let (seconds, work) = (t.elapsed().as_secs_f64(), work.elapsed().as_secs_f64());
        let peak = m.peak_memory()["peak_working_set"].as_u64();
        m.close();
        Ok(json!({"load_s": seconds, "work_s": work, "peak_mb": peak.map(mb), "rows": rows_of(&v)}))
    }
}

/// The rivals of the part `start`.
fn started() -> impl Iterator<Item = &'static str> {
    let from_parquet = RIVALS.iter().copied().filter(|s| *s != "duckdb-plain");
    std::iter::once(DUCKDB_FILE).chain(from_parquet)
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

/// Puts one system's rounds of the `query` part in the results: a query's runs are the rounds'
/// medians. After the first attempt, only the cases with a wide spread are replaced.
fn keep_rounds(out: &mut Value, name: &str, rounds: &[Value], attempt: usize) {
    let peak = rounds
        .iter()
        .filter_map(|r| r["peak_mb"].as_f64())
        .fold(0.0, f64::max);
    let known = out["memory"][name]["peak_mb"].as_f64().unwrap_or(0.0);
    out["memory"][name] = json!({"peak_mb": peak.max(known)});
    for (id, _) in QUERIES {
        if attempt > 1 && !wide(&out[*id][name]) {
            continue;
        }
        let answers: Vec<&Value> = rounds
            .iter()
            .filter_map(|r| r["queries"].as_array()?.iter().find(|q| str_of(q, "id") == *id))
            .collect();
        let failed = answers.iter().find_map(|q| q.get("error"));
        let measure = |key: &str| {
            let runs: Vec<Value> = answers
                .iter()
                .map(|q| json!({"load_s": median(&seconds(&q[key])), "rows": q["rows"]}))
                .collect();
            let mut m = match failed {
                Some(e) => json!({"error": e}),
                None if runs.is_empty() => json!({"error": "not run"}),
                None => summary(&runs),
            };
            m["attempts"] = json!(attempt);
            m
        };
        out[*id][name] = measure("runs_s");
        if name == BICRAFT {
            out[*id][CACHED] = measure("repeated_s");
        }
    }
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
    // the cached repeats and the earlier BIcraft are not one more voice
    let names: Vec<String> = map
        .iter()
        .filter(|(n, v)| ![CACHED, BASE].contains(&n.as_str()) && v.get(key).is_some())
        .map(|(n, _)| n.clone())
        .collect();
    let answers: Vec<&Value> = names
        .iter()
        .filter_map(|n| map.get(n).and_then(|v| v.get(key)))
        .collect();
    let mut verdicts = agreeing(&answers);
    let mut names = names.clone();
    if let Some(base) = map.get(BASE).and_then(|v| v.get(key)) {
        let right = answers.iter().zip(&verdicts).find(|(_, ok)| **ok);
        verdicts.push(right.is_some_and(|(a, _)| same(a, base)));
        names.push(BASE.into());
    }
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

/// A cell: the median and the range, or why no time counts; `~` marks a spread that stayed wide.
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
    let runs = seconds(&measure["runs_s"]);
    let mark = if wide(measure) { " ~" } else { "" };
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
        "{:.digits$} {unit} ({:.digits$}–{:.digits$}){mark}",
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
        .filter(|c| ![BICRAFT, CACHED, BASE].contains(c))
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

/// The `start` measures with each system's own work alone (`work_s`).
fn work_only(systems: &Value) -> Value {
    let mut out = systems.clone();
    for v in out.as_object_mut().into_iter().flat_map(|m| m.values_mut()) {
        if let Some(work) = v.get("work_s").cloned() {
            v["median_s"] = json!(median(&seconds(&work)));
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
    let threads = r["machine"]["threads"].as_u64().unwrap_or(0);
    let _ = writeln!(md, "## {} M rows, threads: {threads}\n", rows / 1_000_000);
    let _ = writeln!(md, "Machine: `{}`. Versions: `{}`.", r["machine"], r["versions"]);
    let _ = writeln!(md, "Files (bytes): `{}`.\n", r["files"]);

    let base = r["versions"].get(BASE).map(|_| BASE);
    let own: Vec<&str> = std::iter::once(BICRAFT).chain(base).collect();
    let everyone: Vec<&str> = own.iter().chain(RIVALS).copied().collect();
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
    let started: Vec<&str> = own.iter().copied().chain(started()).collect();
    let cases: Vec<(String, &Value)> = QUERIES
        .iter()
        .filter(|(id, _)| START.contains(id))
        .map(|(id, name)| (format!("{id} {name}"), &r["start"][*id]))
        .collect();
    table(&mut md, "Query", &started, &cases);
    let _ = writeln!(
        md,
        "The same runs, each system's own work: Python's start and the libraries' imports left out of \
         the rivals' times, the start of the process out of BIcraft's:\n"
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
    for own in &own {
        let _ = writeln!(
            md,
            "{}, CSV files to a compressed `.pbix` on disk: {}, peak {}.\n",
            label(own),
            cell(&r["build"][*own]),
            megabytes(&r["build"][*own])
        );
    }

    let _ = writeln!(md, "### The fact out of a `.pbix`\n");
    let cases: Vec<(String, &Value)> = ["cold", "warm"]
        .iter()
        .map(|k| ((*k).to_string(), &r["pbix"][*k]))
        .collect();
    let mut columns = own.clone();
    columns.push("pbixray");
    table(&mut md, "File", &columns, &cases);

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
    let folder = |dir: &Path| std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()));
    let mut sizes: Vec<((u64, Reverse<u64>), Value)> = folder(work)?
        .filter_map(|e| folder(&e.ok()?.path()).ok())
        .flatten()
        .filter_map(|e| {
            let file = e.ok()?;
            let name = file.file_name();
            let results = name.to_str().is_some_and(|n| n.starts_with("results"));
            let r = results.then(|| read_json(&file.path()).ok())??;
            let threads = r["machine"]["threads"].as_u64().unwrap_or(0);
            Some(((r["rows"].as_u64().unwrap_or(0), Reverse(threads)), r))
        })
        .collect();
    sizes.sort_by_key(|(order, _)| *order);
    let mut md: Vec<String> = sizes.iter().map(|(_, r)| report(r)).collect();
    md.extend(unseen::report(work)?);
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

#[cfg(not(feature = "bench"))]
fn loads(_args: &[&str]) -> Result<(), String> {
    Err("open-bench loads needs the bench feature".into())
}

/// `loads {"files": […], "types": [[column, M type], …], "columns": […]}`: one load of files by
/// `oracles/open-bench/loading.py`, as it is written in Power Query: seconds, peak memory, checksum.
#[cfg(feature = "bench")]
fn loads(args: &[&str]) -> Result<(), String> {
    use bicraft_data::CellValue;
    let asked: Value =
        serde_json::from_str(args.first().copied().unwrap_or_default()).map_err(|e| format!("loads: {e}"))?;
    let texts = |v: &Value| -> Vec<String> {
        let all = v.as_array().into_iter().flatten();
        all.filter_map(Value::as_str).map(String::from).collect()
    };
    let pairs: Vec<Vec<String>> = asked["types"]
        .as_array()
        .into_iter()
        .flatten()
        .map(texts)
        .collect();
    let types: Vec<(&str, &str)> = pairs
        .iter()
        .filter_map(|p| Some((p.first()?.as_str(), p.get(1)?.as_str())))
        .collect();
    let (files, columns) = (texts(&asked["files"]), texts(&asked["columns"]));
    let quoted = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let one = |file: &String| {
        if file.ends_with(".csv") {
            crate::engine_bench::m_csv(Path::new(file), &types).replace("QuoteStyle.None", "QuoteStyle.Csv")
        } else {
            format!("Parquet.Document(File.Contents({}))", quoted(file))
        }
    };
    let read: Vec<String> = files.iter().map(one).collect();
    let mut m = match read.as_slice() {
        [one] => one.clone(),
        all => format!("Table.Combine({{{}}})", all.join(", ")),
    };
    if columns.len() < types.len() {
        let names: Vec<String> = columns.iter().map(|c| quoted(c)).collect();
        let kept = format!("{{{}}}", names.join(", "));
        // the step the editor adds after the others
        m = match m.rsplit_once("\nin\n    ") {
            Some((steps, last)) if files.len() == 1 => {
                format!("{steps},\n    Kept = Table.SelectColumns({last}, {kept})\nin\n    Kept")
            }
            _ => format!("Table.SelectColumns({m}, {kept})"),
        };
    }
    let t = Instant::now();
    let chunks = import(&m, Path::new(files.first().ok_or("loads: no file")?))?;
    let (seconds, peak) = (t.elapsed().as_secs_f64(), crate::csv_bench::peak_mb());
    let mut sums = vec![0f64; columns.len() + 1];
    for chunk in &chunks {
        let rows = chunk.row_count();
        sums[0] += rows as f64;
        for (c, sum) in chunk.columns().iter().zip(sums.iter_mut().skip(1)) {
            let timed = types.contains(&(c.name.as_str(), "type datetime"));
            for v in (0..rows).filter_map(|i| c.values.get(i)) {
                *sum += match v {
                    CellValue::Int(i) => i as f64,
                    CellValue::Real(x) => x,
                    CellValue::Decimal(d) => d as f64 / 1e4,
                    CellValue::Bool(b) => f64::from(u8::from(b)),
                    CellValue::Text(t) => t.len() as f64,
                    // days, or milliseconds for a date with its time, since 1970-01-01
                    CellValue::DateTime(d) if timed => ((d - 25_569.0) * 86_400_000.0).round(),
                    CellValue::DateTime(d) => d - 25_569.0,
                    _ => 0.0,
                };
            }
        }
    }
    println!(
        "{}",
        json!({"s": seconds, "mb": peak, "chunks": chunks.len(), "sum": sums})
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
    fn engines_are_never_told_more_threads_than_the_processors_they_see() {
        let all = threads();
        let past = all.saturating_add(1).to_string();
        assert_eq!(cores(&["--cores", "1"]), Ok(vec![(1, 1)]));
        assert_eq!(
            cores(&["--cores", "1", "--seen", &all.to_string()]),
            Ok(vec![(1, all)])
        );
        assert_eq!(cores(&["--seed", "7"]), Ok(Vec::new()));
        for refused in [
            vec!["--cores", "2", "--seen", "1"],
            vec!["--cores", "0"],
            vec!["--cores", "1,x"],
            vec!["--cores", past.as_str()],
            vec!["--cores", "1", "--seen", past.as_str()],
        ] {
            assert!(cores(&refused).is_err(), "{refused:?}");
        }
    }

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
    fn systems_take_turns_and_only_the_unsteady_run_again() {
        let order = std::cell::RefCell::new(String::new());
        let system = |name: &'static str, unsteady: usize| {
            let (order, calls) = (&order, std::cell::Cell::new(0));
            let run = move || {
                order.borrow_mut().push_str(name);
                calls.set(calls.get() + 1);
                let late = calls.get() <= unsteady && calls.get() % 2 == 0;
                Ok(json!({"load_s": if late { 2.0 } else { 1.0 }}))
            };
            (name, Box::new(run) as Run)
        };
        let out = turns(3, &[system("a", 0), system("b", 3), system("c", 0)]);
        assert_eq!(*order.borrow(), "abcbcacabbbb");
        assert!(!wide(&out["b"]), "{out}");
        assert_eq!(out["b"]["attempts"], 2);
        assert_eq!(out["a"]["attempts"], 1);
    }

    #[test]
    fn the_earlier_bicraft_has_no_vote_and_is_no_rival() {
        let mut systems = json!({
            "bicraft": {"median_s": 1.0, "rows": [[1]]},
            "bicraft-base": {"median_s": 0.1, "rows": [[1]]},
            "duckdb": {"median_s": 2.0, "rows": [[2]]},
            "polars": {"median_s": 3.0, "rows": [[2]]},
            "pandas": {"median_s": 4.0, "rows": [[3]]},
        });
        mark(&mut systems, "rows");
        assert_eq!(counted(&systems["bicraft"]), None);
        assert_eq!(counted(&systems["bicraft-base"]), None);
        assert!(counted(&systems["duckdb"]).is_some());

        let mut md = String::new();
        let fast = json!({"bicraft": {"median_s": 1.0}, "bicraft-base": {"median_s": 0.1},
            "duckdb": {"median_s": 2.0}});
        table(&mut md, "Q", &[BICRAFT, BASE, "duckdb"], &[("Q03".into(), &fast)]);
        assert!(md.contains("faster than DuckDB"), "{md}");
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

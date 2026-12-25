//! Dev aid: what queries really allocate beside what the memory limit counts (G750).
//!
//! ```text
//! BICRAFT_MEMORY_LIMIT=8G cargo run --release -p bicraft-engine --example memory_count -- FILE QUERIES.json [ID…]
//! ```
//!
//! `QUERIES.json` is a list of `{"id", "dax"}`, as `cargo xtask engine-bench unseen gen` writes it. The kept
//! answers are forgotten before each query. For each: the most bytes allocated while it ran, with
//! what was reserved at that moment, and both once it has answered; what the program holds before
//! the first query is taken off. A line whose two numbers are more than a tenth apart, and more
//! than 16 MiB, ends with `<`.
//!
//! A limit has to be set, high enough to change nothing: without one nothing is counted.

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bicraft_engine::Session;
use serde_json::{Value, json};

#[global_allocator]
static ALLOCATED: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

/// Bytes apart that are looked at.
const APART: usize = 16 << 20;

/// The most allocated since it was last taken, and what was reserved then.
static MOST: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(0), AtomicUsize::new(0));
static DONE: AtomicBool = AtomicBool::new(false);

fn now() -> (usize, usize) {
    (ALLOCATED.allocated(), bicraft_mem::global().stats().used)
}

/// Looks at both counts until the end (only it writes [`MOST`] while a query runs).
fn watch() {
    while !DONE.load(Ordering::Relaxed) {
        let (allocated, reserved) = now();
        if allocated > MOST.0.load(Ordering::Relaxed) {
            MOST.0.store(allocated, Ordering::Relaxed);
            MOST.1.store(reserved, Ordering::Relaxed);
        }
        std::thread::sleep(Duration::from_micros(50));
    }
}

fn mb(bytes: usize) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

fn apart(allocated: usize, reserved: usize) -> bool {
    let d = allocated.abs_diff(reserved);
    d > APART && d > allocated / 10
}

fn run(file: &str, queries: &str, only: &[String]) -> Result<bool, String> {
    if bicraft_mem::global().limit().is_none() {
        return Err("set BICRAFT_MEMORY_LIMIT: nothing is counted without a limit".into());
    }
    let text = std::fs::read_to_string(queries).map_err(|e| format!("{queries}: {e}"))?;
    let queries: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("{queries}: {e}"))?;
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": file}))?;
    let base = ALLOCATED.allocated();
    let mut agree = true;
    println!(
        "{:.0} MB before the first query; allocated / reserved, MB",
        mb(base)
    );
    for q in &queries {
        let of = |k: &str| q.get(k).and_then(Value::as_str).unwrap_or_default();
        let id = of("id");
        if !only.is_empty() && !only.iter().any(|o| id.ends_with(o.as_str())) {
            continue;
        }
        s.execute("dax.clear_cache", &json!({}))?;
        MOST.0.store(0, Ordering::Relaxed);
        let said = s.execute(
            "dax.evaluate",
            &json!({"query": of("dax"), "max_rows": 1_000_000, "timeout_ms": 120_000}),
        );
        let (most, then) = (MOST.0.load(Ordering::Relaxed), MOST.1.load(Ordering::Relaxed));
        let failed = said.is_err();
        drop(said);
        let (kept, counted) = now();
        let (most, kept) = (most.max(kept).saturating_sub(base), kept.saturating_sub(base));
        let bad = apart(most, then) || apart(kept, counted);
        agree &= !bad;
        println!(
            "{id:<12} most {:7.1} / {:7.1}   kept {:7.1} / {:7.1}{}{}",
            mb(most),
            mb(then),
            mb(kept),
            mb(counted),
            if failed { "  refused" } else { "" },
            if bad { "  <" } else { "" }
        );
    }
    Ok(agree)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(file), Some(queries)) = (args.first(), args.get(1)) else {
        eprintln!("usage: memory_count FILE QUERIES.json [ID…]");
        return ExitCode::from(2);
    };
    let watching = std::thread::spawn(watch);
    let done = run(file, queries, args.get(2..).unwrap_or_default());
    DONE.store(true, Ordering::Relaxed);
    let _ = watching.join();
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

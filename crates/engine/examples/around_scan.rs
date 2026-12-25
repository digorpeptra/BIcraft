//! Dev aid: what a question costs beside its scan (G784).
//!
//! ```text
//! cargo run --release -p bicraft-engine --example around_scan -- FILE QUERIES.json \
//!     [--reps 15] [--page] [--warm] [--even MS] [ID…]
//! ```
//!
//! `QUERIES.json` is a list of `{"id", "dax"}`, as `cargo xtask engine-bench unseen gen` writes it. Each question
//! runs once to read its columns, then `reps` times with the kept answers forgotten before each
//! (`--warm`: kept). A line has the medians, in microseconds: the whole call up to its JSON text; the
//! part before the evaluation starts and after it ends (parsing, binding, writing the text); the
//! requests to the column store; the rest of the evaluation; then the requests and rows scanned.
//! `--page` asks all the questions one after the other, the kept answers forgotten before the first
//! alone, and gives the time of the whole page. The last line adds the lines up.
//! `--even MS` asks each question for that long and prints nothing: under a profiler, a question then
//! weighs as much as another. `BICRAFT_SCAN_THREADS` sets the threads.

use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

fn median(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}

struct Plan {
    reps: usize,
    page: bool,
    warm: bool,
    even: Option<u64>,
    only: Vec<String>,
}

fn ask(s: &mut Session, dax: &str, detail: bool) -> Result<(f64, Value), String> {
    let p = json!({"query": dax, "timeout_ms": 120_000, "detail": detail});
    let start = Instant::now();
    let text = s.execute_text("dax.evaluate", &p)?;
    let took = start.elapsed().as_secs_f64() * 1e6;
    let v = if detail {
        serde_json::from_str(&text).map_err(|e| e.to_string())?
    } else {
        Value::Null
    };
    Ok((took, v))
}

fn forget(s: &mut Session) -> Result<(), String> {
    s.execute("dax.clear_cache", &json!({})).map(|_| ())
}

fn run(file: &str, queries: &str, plan: &Plan) -> Result<(), String> {
    let text = std::fs::read_to_string(queries).map_err(|e| format!("{queries}: {e}"))?;
    let queries: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("{queries}: {e}"))?;
    let of = |q: &Value, k: &str| q.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let asked: Vec<(String, String)> = queries
        .iter()
        .map(|q| (of(q, "id"), of(q, "dax")))
        .filter(|(id, _)| plan.only.is_empty() || plan.only.iter().any(|o| id.ends_with(o.as_str())))
        .collect();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": file}))?;
    let mut fine = Vec::new();
    for (id, dax) in &asked {
        match ask(&mut s, dax, false) {
            Ok(_) => fine.push((id, dax)),
            Err(e) => println!("{id:<14} refused: {}", e.chars().take(160).collect::<String>()),
        }
    }
    if plan.page {
        let mut all = Vec::new();
        for _ in 0..plan.reps {
            forget(&mut s)?;
            let mut page = 0.0;
            for (_, dax) in &fine {
                page += ask(&mut s, dax, false)?.0;
            }
            all.push(page);
        }
        println!("page of {:<4} {:9.0} µs", fine.len(), median(all));
        return Ok(());
    }
    if let Some(ms) = plan.even {
        for (_, dax) in &fine {
            let start = Instant::now();
            while start.elapsed().as_millis() < u128::from(ms) {
                forget(&mut s)?;
                ask(&mut s, dax, false)?;
            }
        }
        return Ok(());
    }
    println!(
        "{:<14} {:>9} {:>8} {:>8} {:>8} {:>5} {:>10}",
        "question", "whole", "around", "store", "rest", "reqs", "rows"
    );
    let mut sums = [0.0; 4];
    for (id, dax) in &fine {
        let mut whole = Vec::new();
        let mut parts = [Vec::new(), Vec::new(), Vec::new()];
        let mut last = Value::Null;
        for i in 0..plan.reps.saturating_mul(2) {
            if !plan.warm {
                forget(&mut s)?;
            }
            // (the detail costs a little itself: the whole is timed without it)
            let (took, v) = ask(&mut s, dax, i % 2 == 1)?;
            if i % 2 == 0 {
                whole.push(took);
                continue;
            }
            let d = v.get("detail").cloned().unwrap_or_default();
            let ms = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0) * 1e3;
            for (p, n) in parts
                .iter_mut()
                .zip([took - ms("total_ms"), ms("storage_ms"), ms("evaluation_ms")])
            {
                p.push(n);
            }
            last = d;
        }
        let whole = median(whole);
        let [around, store, rest] = parts.map(median);
        for (t, n) in sums.iter_mut().zip([whole, around, store, rest]) {
            *t += n;
        }
        let count = |k: &str| last.get(k).and_then(Value::as_u64).unwrap_or(0);
        println!(
            "{id:<14} {whole:9.0} {around:8.0} {store:8.0} {rest:8.0} {:5} {:10}",
            count("storage_requests"),
            count("rows_scanned")
        );
    }
    let [whole, around, store, rest] = sums;
    println!("{:<14} {whole:9.0} {around:8.0} {store:8.0} {rest:8.0}", "all");
    Ok(())
}

fn main() -> ExitCode {
    let mut plan = Plan {
        reps: 15,
        page: false,
        warm: false,
        even: None,
        only: Vec::new(),
    };
    let mut files = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--page" => plan.page = true,
            "--warm" => plan.warm = true,
            "--even" => plan.even = args.next().and_then(|n| n.parse().ok()),
            "--reps" => plan.reps = args.next().and_then(|n| n.parse().ok()).unwrap_or(15).max(1),
            _ if files.len() < 2 => files.push(a),
            _ => plan.only.push(a),
        }
    }
    let [file, queries] = files.as_slice() else {
        eprintln!("usage: around_scan FILE QUERIES.json [--reps N] [--page] [--warm] [ID…]");
        return ExitCode::from(2);
    };
    match run(file, queries, &plan) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

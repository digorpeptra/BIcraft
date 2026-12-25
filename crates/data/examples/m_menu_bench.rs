//! Dev aid: the steps the Power Query editor's menus write, over tables given as Parquet files (G248).
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_menu_bench -- DIR STEPS [whole|preview|rows|same] [NAME…]
//! ```
//!
//! `STEPS` is a text file, a query a line: `name|file|expression`, `Source` in the expression being the
//! table of `DIR/file.parquet` and `Other` that of `DIR/c.parquet`. `whole` times the expression alone, its
//! sources read before; `rows` does so row by row (`SourceOptions::by_rows`); `preview` times its first
//! 1,000 rows from nothing; `same` compares the values of both ways on the first 20,000 rows. An evaluation
//! is stopped after 15 seconds. The peak is the process' (Linux), started over for each query; `BICRAFT_MEMORY_LIMIT` bounds what each takes, as on a server.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use bicraft_data::m::{StepReuse, StepStore, load_m_with};
use bicraft_data::{Limits, SourceOptions};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("m_menu_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let [dir, steps, rest @ ..] = args else {
        return Err("DIR STEPS [whole|preview|rows|same] [NAME…]".into());
    };
    let how = rest.first().map_or("whole", String::as_str);
    let only = rest.get(1..).unwrap_or_default();
    let text = std::fs::read_to_string(steps).map_err(|e| format!("{steps}: {e}"))?;
    let opts = SourceOptions {
        file_roots: vec![PathBuf::from(dir)],
        culture: Some("en-US".into()),
        limits: Limits {
            max_millis: 15_000,
            max_steps: u64::MAX,
            max_rows: 100_000_000,
            max_bytes: 4 << 30,
            ..Limits::default()
        },
        by_rows: how == "rows",
        ..SourceOptions::default()
    };
    // `BICRAFT_MEMORY_LIMIT` bounds what an evaluation takes, as a server's does
    bicraft_mem::watch_evaluations();
    let mut kept: Option<(String, Arc<StepStore>)> = None;
    for line in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let mut parts = line.splitn(3, '|');
        let (Some(name), Some(file), Some(step)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("not `name|file|expression`: {line}"));
        };
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        let read = |f: &str| format!("Parquet.Document(File.Contents(\"{f}.parquet\"))");
        let of = |cut: &str, body: &str| {
            format!(
                "let Source = {}{cut}, Other = {} in {body}",
                if cut.is_empty() {
                    read(file)
                } else {
                    format!("Table.FirstN({}", read(file))
                },
                read("c"),
            )
        };
        let mut opts = opts.clone();
        if how == "same" {
            let query = of(", 20000)", step);
            let columns = load_m_with(&query, &opts);
            opts.by_rows = true;
            let same = format!("{columns:?}") == format!("{:?}", load_m_with(&query, &opts));
            println!("{name:<16} {}", if same { "same" } else { "DIFFERENT" });
            continue;
        }
        let query = if how == "preview" {
            of("", &format!("Table.FirstN({step}, 1000)"))
        } else {
            if kept.as_ref().is_none_or(|(f, _)| f != file) {
                drop(kept.take());
                let store = Arc::new(StepStore::new(64 << 30));
                opts.reuse = Some(StepReuse::new(Arc::clone(&store)));
                let both = "#table({\"n\"}, {{Table.RowCount(Source) + Table.RowCount(Other)}})";
                load_m_with(&of("", both), &opts).map_err(|e| e.to_string())?;
                kept = Some((file.to_owned(), store));
            }
            opts.reuse = kept.as_ref().map(|(_, s)| StepReuse::new(Arc::clone(s)));
            of("", &format!("#table({{\"n\"}}, {{{{Table.RowCount({step})}}}})"))
        };
        // the peak starts over at what is held now
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let held = memory("VmRSS:");
        let start = Instant::now();
        let done = load_m_with(&query, &opts);
        let seconds = start.elapsed().as_secs_f64();
        let error = done.err().map(|e| e.to_string()).unwrap_or_default();
        println!(
            "{name:<16} {file} {seconds:>7.3} s  {held:>6} + {:>6} MiB  {error}",
            memory("VmHWM:").saturating_sub(held)
        );
    }
    Ok(())
}

/// A line of this process' status, in MiB (0 elsewhere than on Linux).
fn memory(line: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let kib = s.lines().find_map(|l| l.strip_prefix(line))?;
            kib.trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
        .unwrap_or(0)
        / 1024
}

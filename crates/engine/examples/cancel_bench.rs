//! Dev aid (G1103): how long a command goes on once it is cancelled, by kind and size, and what it leaves.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example cancel_bench -- DIR ROWS [PAGES] [SEED:TIMES] [KIND…]
//! ```
//!
//! Makes in `DIR/ROWS` a table of `ROWS` rows, a project, a `.pbix` and a report of `PAGES` pages (8), runs each
//! kind of `testsupport/cancelled.rs` whole, then cancels it at 10, 30, 50, 70 and 90 % of that time, or at `TIMES` moments drawn from `SEED`. Every file and what
//! the session holds are compared with those of before, and what is left in the temporary folder is listed. The
//! numbers are indicative: they measure this machine in its current state.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[path = "../../../testsupport/cancelled.rs"]
mod cancelled;
use cancelled::{KINDS, drawn, make, start};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("cancel_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let usage = "usage: cancel_bench DIR ROWS [PAGES] [SEED:TIMES] [KIND…]";
    let dir = Path::new(args.first().ok_or(usage)?);
    let rows = args.get(1).and_then(|n| n.parse::<usize>().ok()).ok_or(usage)?;
    let pages = args.get(2).and_then(|n| n.parse::<usize>().ok()).unwrap_or(8);
    // `SEED:TIMES`: at so many drawn moments
    let moments = args.get(3).and_then(|m| {
        let (seed, times) = m.split_once(':')?;
        Some((seed.parse::<u64>().ok()?, times.parse::<usize>().ok()?))
    });
    let asked: Vec<&String> = args.iter().skip(if moments.is_some() { 4 } else { 3 }).collect();
    let made = dir.join(rows.to_string());
    if !made.join("project").is_dir() {
        std::fs::create_dir_all(&made).map_err(|e| e.to_string())?;
        make(&made, rows, pages)?;
    }
    let temporary = || -> Vec<String> {
        let list = std::fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten();
        let mut l: Vec<String> = list
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        l.retain(|n| n.starts_with("bicraft") && n != "bicraft-locks");
        l
    };
    println!("{rows} rows, {pages} pages; seconds from the cancellation to the end");
    let work = dir.join("work");
    let kinds = || {
        KINDS
            .iter()
            .filter(|k| asked.is_empty() || asked.iter().any(|a| a == *k))
    };
    if let Some((seed, times)) = moments {
        for (kind, seed) in kinds().zip(seed..) {
            let there = temporary();
            let d = drawn(kind, &made, &work, seed, times)?;
            std::thread::sleep(Duration::from_millis(50));
            let left = temporary().into_iter().filter(|n| !there.contains(n));
            println!(
                "{kind:<24} seed {seed}: {} stopped, {} done before, {:.2} at most, left: {:?}",
                d.stopped,
                d.done,
                d.longest.as_secs_f64(),
                d.left.into_iter().chain(left).collect::<Vec<_>>()
            );
        }
        return Ok(());
    }
    for kind in kinds() {
        let mut s = start(kind, &made, &work)?;
        let t = Instant::now();
        s.session
            .execute(s.command.0, &s.command.1)
            .map_err(|e| format!("{kind}: {e}"))?;
        let whole = t.elapsed();
        drop(s);
        let mut line = format!("{kind:<24} whole {:>6.2}", whole.as_secs_f64());
        let mut all = Vec::new();
        for part in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let mut s = start(kind, &made, &work)?;
            let there = temporary();
            let (e, left) = s.cancelled(whole.mul_f64(part), &work)?;
            line += &match (e.after, &e.result) {
                (None, _) => "   ended".to_string(),
                (Some(d), Ok(_)) => format!(" {:>6.2}+", d.as_secs_f64()),
                (Some(d), Err(_)) => format!(" {:>6.2} ", d.as_secs_f64()),
            };
            all.extend(left);
            std::thread::sleep(Duration::from_millis(50));
            all.extend(temporary().into_iter().filter(|n| !there.contains(n)));
        }
        println!(
            "{line}{}",
            if all.is_empty() {
                String::new()
            } else {
                format!("  LEFT: {all:?}")
            }
        );
    }
    println!("(+: it went on to its end)");
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

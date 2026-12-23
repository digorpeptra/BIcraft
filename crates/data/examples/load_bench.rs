//! Dev aid: one load of a CSV or Parquet file into columns kept in memory, as a refresh receives
//! them (`load_m_chunks`): seconds, processor time, peak memory and a checksum of the values.
//!
//! ```text
//! cargo run --release -p bicraft-data --example load_bench -- Ventes.csv|Ventes.parquet
//! ```
//!
//! The file is the engine bench's `Ventes` (`cargo xtask engine-bench gen --rows N --out DIR`), or
//! a Parquet file of the same columns. One load per process, so the peak is the load's own; run
//! two builds in turn to compare them. The row, step, time and size caps are lifted.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

use bicraft_data::m::{Chunked, load_m_chunks};
use bicraft_data::{CellValue, Chunk, Limits, SourceOptions};

const TYPES: &str = "{{\"Date\", type date}, {\"ProduitKey\", Int64.Type}, {\"MagasinKey\", Int64.Type}, \
     {\"ClientKey\", Int64.Type}, {\"Quantite\", Int64.Type}, {\"Montant\", type number}}";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|p| run(Path::new(p))) {
        Some(Ok(())) => ExitCode::SUCCESS,
        Some(Err(e)) => {
            eprintln!("load_bench: {e}");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("load_bench FILE.csv|FILE.parquet");
            ExitCode::FAILURE
        }
    }
}

fn run(path: &Path) -> Result<(), String> {
    let file = path.display().to_string().replace('"', "\"\"");
    let query = if path.extension().is_some_and(|e| e == "csv") {
        format!(
            "let Source = Csv.Document(File.Contents(\"{file}\"), [Delimiter = \",\", Encoding = 65001, \
             QuoteStyle = QuoteStyle.None]), Headers = Table.PromoteHeaders(Source, [PromoteAllScalars \
             = true]), Typed = Table.TransformColumnTypes(Headers, {TYPES}, \"en-US\") in Typed"
        )
    } else {
        format!("Parquet.Document(File.Contents(\"{file}\"))")
    };
    let opts = SourceOptions {
        limits: Limits {
            max_bytes: usize::MAX / 2,
            max_rows: usize::MAX / 2,
            max_steps: u64::MAX / 2,
            max_millis: 0,
            ..Limits::default()
        },
        file_roots: path.parent().map(Path::to_path_buf).into_iter().collect(),
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let mut chunks: Vec<Chunk> = Vec::new();
    let start = Instant::now();
    let mut sink = |c: Chunk| {
        chunks.push(c);
        Ok(())
    };
    if let Chunked::Whole(c) = load_m_chunks(&query, &opts, &mut sink).map_err(|e| e.to_string())? {
        chunks = vec![c];
    }
    let seconds = start.elapsed().as_secs_f64();
    let (cpu, peak) = usage().unwrap_or((f64::NAN, f64::NAN));
    let rows: usize = chunks.iter().map(Chunk::row_count).sum();
    let (mut ints, mut amount, mut days, mut blanks) = (0i64, 0f64, 0f64, 0usize);
    for chunk in &chunks {
        for c in chunk.columns() {
            for v in (0..chunk.row_count()).filter_map(|i| c.values.get(i)) {
                match v {
                    CellValue::Int(i) => ints = ints.saturating_add(i),
                    CellValue::Real(x) => amount += x,
                    CellValue::DateTime(d) => days += d,
                    CellValue::Null => blanks += 1,
                    _ => {}
                }
            }
        }
    }
    println!(
        "{seconds:.3} s, cpu {cpu:.2} s, peak {peak:.0} MB, {} chunks, {rows} rows, checksum {ints} \
         {amount:.2} {days} {blanks}",
        chunks.len()
    );
    Ok(())
}

/// This process' processor time in seconds and peak memory in MiB.
fn usage() -> Option<(f64, f64)> {
    if cfg!(windows) {
        let query = format!(
            "$p = Get-Process -Id {}; '' + $p.TotalProcessorTime.Ticks + ' ' + $p.PeakWorkingSet64",
            std::process::id()
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-Command", &query])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (ticks, peak) = text.trim().split_once(' ')?;
        Some((
            ticks.parse::<f64>().ok()? / 1e7,
            peak.parse::<f64>().ok()? / f64::from(1u32 << 20),
        ))
    } else {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
        let peak = peak.trim().trim_end_matches("kB").trim().parse::<f64>().ok()? / 1024.0;
        // user and system time, in hundredths of a second (fields 14 and 15 of `proc_pid_stat`)
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
        let mut ticks = || fields.next().and_then(|f| f.parse::<f64>().ok());
        Some(((ticks()? + ticks()?) / 100.0, peak))
    }
}

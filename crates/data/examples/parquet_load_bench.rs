//! Dev aid: the Parquet fast path against the CSV one, and the reader alone, on the same rows
//! (G136).
//!
//! ```text
//! cargo run --release -p bicraft-data --example parquet_load_bench -- [ROWS] [DIR]
//! ```
//!
//! Writes `Ventes.parquet` (BIcraft's own Parquet writer: a date, two `INT32` keys, a
//! `DECIMAL(18, 2)`, a dictionary-encoded text with repeats, a double) and `Ventes.csv` (the
//! same rows, typed by a `Table.TransformColumnTypes` step) into `DIR` (a temporary folder,
//! removed at the end, when omitted), then loads each through the fast path of a refresh's shape (`load_m_chunks`, the
//! chunks' columns packed where they can be), dropping every chunk the sink receives;
//! `parquet load (cells)` takes the chunks one cell per row (`load_m_chunked`), as before
//! G136's packed chunks; `parquet reader` decodes the file with no load at all, as `Value`s per
//! cell, and `parquet typed reader` into the typed buffers the fast path converts. One untimed
//! warm-up, then three timed runs per case; prints the median. The numbers are indicative: they
//! measure this machine in its current state.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::Write as _;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use bicraft_data::m::{load_m_chunked, load_m_chunks};
use bicraft_data::{Chunk, Limits, SourceOptions, TableData};
use bicraft_parquet::write::{Column, Encoding, File, Logical};
use bicraft_parquet::{Budget, Caps, FileSource, Reader};

const RUNS: usize = 3;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("parquet_load_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let rows = match args.first().map(String::as_str) {
        None => 1_000_000,
        Some(n) => n.parse::<usize>().map_err(|_| format!("not a row count: {n}"))?,
    };
    // without a folder given, one of its own, removed at the end
    let given = args.get(1).map(std::path::PathBuf::from);
    let own = given.is_none().then(|| tempdir::TempDir::new("bench"));
    let dir = given
        .or_else(|| own.as_ref().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let parquet = dir.join("Ventes.parquet");
    let csv = dir.join("Ventes.csv");
    write_parquet(&parquet, rows)?;
    write_csv(&csv, rows)?;
    for p in [&parquet, &csv] {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        println!("{}: {} MB", p.display(), size >> 20);
    }
    let opts = SourceOptions {
        file_roots: vec![dir.clone()],
        culture: Some("en-US".into()),
        limits: Limits {
            max_rows: rows.saturating_add(1),
            ..Limits::default()
        },
        ..SourceOptions::default()
    };
    println!(
        "{rows} rows, {} threads, {RUNS} runs",
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
    );
    let parquet_query = format!(
        "let\n    Source = Parquet.Document(File.Contents(\"{p}\")),\n    \
         Typed = Table.TransformColumnTypes(Source, {{{{\"Montant\", Currency.Type}}}})\nin\n    Typed",
        p = m_quote(&parquet.display().to_string())
    );
    let csv_query = format!(
        "let\n    Source = Csv.Document(File.Contents(\"{p}\"), [Delimiter = \",\", Encoding = \
         65001, QuoteStyle = QuoteStyle.None]),\n    Headers = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]),\n    Typed = Table.TransformColumnTypes(Headers, \
         {{{{\"Id\", Int64.Type}}, {{\"Quantite\", Int64.Type}}, {{\"Montant\", Currency.Type}}, \
         {{\"Libelle\", type text}}, {{\"Date\", type date}}, {{\"Ratio\", type number}}}}, \
         \"en-US\")\nin\n    Typed",
        p = m_quote(&csv.display().to_string())
    );
    time(&parquet_query, &opts, "parquet load", rows, true)?;
    time(&parquet_query, &opts, "parquet load (cells)", rows, false)?;
    time(&csv_query, &opts, "csv load", rows, true)?;
    time_reader(&parquet, "parquet reader", rows, false)?;
    time_reader(&parquet, "parquet typed reader", rows, true)?;
    Ok(())
}

/// Three timed runs after a warm-up: the median, the shortest and the longest.
fn timed(mut run: impl FnMut() -> Result<(), String>) -> Result<(Duration, Duration, Duration), String> {
    run()?;
    let mut times = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        run()?;
        times.push(start.elapsed());
    }
    times.sort_unstable();
    let median = times.get(times.len() / 2).copied().unwrap_or_default();
    Ok((
        median,
        times.first().copied().unwrap_or_default(),
        times.last().copied().unwrap_or_default(),
    ))
}

fn report(name: &str, (median, min, max): (Duration, Duration, Duration)) {
    println!(
        "{name}: {:.3} s median ({:.3}–{:.3} s)",
        median.as_secs_f64(),
        min.as_secs_f64(),
        max.as_secs_f64()
    );
}

fn time(query: &str, opts: &SourceOptions, name: &str, rows: usize, packed: bool) -> Result<(), String> {
    let mut seen = 0usize;
    let times = timed(|| {
        seen = load(query, opts, packed)?;
        Ok(())
    })?;
    if seen != rows {
        return Err(format!("{name}: loaded {seen} rows"));
    }
    report(name, times);
    Ok(())
}

fn time_reader(path: &std::path::Path, name: &str, rows: usize, typed: bool) -> Result<(), String> {
    let times = timed(|| read_only(path, rows, typed))?;
    report(name, times);
    Ok(())
}

/// Loads the query through the chunked path, counting the rows and keeping none: with
/// `packed`, as a refresh takes the chunks (`load_m_chunks`, packed columns), else one cell per
/// row (`load_m_chunked`).
fn load(query: &str, opts: &SourceOptions, packed: bool) -> Result<usize, String> {
    let mut rows = 0usize;
    if packed {
        let mut sink = |t: Chunk| {
            rows = rows.saturating_add(t.row_count());
            Ok(())
        };
        load_m_chunks(query, opts, &mut sink).map_err(|e| e.to_string())?;
    } else {
        let mut sink = |t: TableData| {
            rows = rows.saturating_add(t.row_count());
            Ok(())
        };
        load_m_chunked(query, opts, &mut sink).map_err(|e| e.to_string())?;
    }
    Ok(rows)
}

/// Decodes every row group, as the fast path does, and keeps none of the values.
fn read_only(path: &std::path::Path, rows: usize, typed: bool) -> Result<(), String> {
    let src = FileSource::open(path).map_err(|e| e.to_string())?;
    let caps = Caps::default();
    let mut reader = Reader::open(src, &caps).map_err(|e| e.to_string())?;
    let groups = reader.groups().to_vec();
    let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut seen = 0usize;
    for (i, n) in groups.iter().enumerate() {
        if typed {
            reader
                .read_group_typed(i, *n, &mut budget)
                .map_err(|e| e.to_string())?;
        } else {
            reader.read_group(i, *n, &mut budget).map_err(|e| e.to_string())?;
        }
        seen = seen.saturating_add(*n);
    }
    if seen != rows {
        return Err(format!("read {seen} rows"));
    }
    Ok(())
}

fn m_quote(s: &str) -> String {
    s.replace('"', "\"\"")
}

fn write_parquet(path: &std::path::Path, rows: usize) -> Result<(), String> {
    let mut ids: Vec<Option<i32>> = Vec::with_capacity(rows);
    let mut quantities: Vec<Option<i32>> = Vec::with_capacity(rows);
    let mut amounts: Vec<Option<i64>> = Vec::with_capacity(rows);
    let mut labels: Vec<String> = Vec::with_capacity(rows);
    let mut dates: Vec<Option<i32>> = Vec::with_capacity(rows);
    let mut ratios: Vec<Option<f64>> = Vec::with_capacity(rows);
    for i in 0..rows {
        let row = i64::try_from(i).map_err(|_| "row index")?;
        ids.push(i32::try_from(i).ok());
        quantities.push(Some(i32::try_from(i % 10).unwrap_or(0)));
        amounts.push(Some((i % 100_000) as i64 * 125 - 50_000_000));
        labels.push(format!("Produit {}", i % 50));
        let (y, m, d) = (2020 + row % 4, 1 + row % 12, 1 + row % 28);
        let day = bicraft_locale::calendar::serial_from_civil(y, m, d) - 25_569;
        dates.push(i32::try_from(day).ok());
        ratios.push(Some((i % 1_000) as f64 / 8.0));
    }
    let labels: Vec<Option<&str>> = labels.iter().map(|s| Some(s.as_str())).collect();
    let bytes = File::new()
        .group_rows(1_048_576)
        .page_rows(65_536)
        .column(Column::int32("Id", ids))
        .column(Column::int32("Quantite", quantities))
        .column(Column::int64("Montant", amounts).logical(Logical::Decimal {
            scale: 2,
            precision: 18,
        }))
        .column(Column::text("Libelle", labels).encoding(Encoding::Dictionary))
        .column(Column::int32("Date", dates).logical(Logical::Date))
        .column(Column::double("Ratio", ratios))
        .to_bytes();
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_csv(path: &std::path::Path, rows: usize) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut w = std::io::BufWriter::with_capacity(1 << 20, file);
    w.write_all(b"Id,Quantite,Montant,Libelle,Date,Ratio\n")
        .map_err(|e| e.to_string())?;
    for i in 0..rows {
        let row = i64::try_from(i).map_err(|_| "row index")?;
        let (y, m, d) = (2020 + row % 4, 1 + row % 12, 1 + row % 28);
        let amount = (i % 100_000) as i64 * 125 - 50_000_000;
        let sign = if amount < 0 { "-" } else { "" };
        let cents = amount.unsigned_abs();
        writeln!(
            w,
            "{i},{},{sign}{}.{:02},Produit {},{y}-{m:02}-{d:02},{}.{:03}",
            i % 10,
            cents / 100,
            cents % 100,
            i % 50,
            (i % 1_000) / 8,
            (i % 8) * 125,
        )
        .map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}

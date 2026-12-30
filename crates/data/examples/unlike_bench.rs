//! Dev aid: one load of a query's file as a refresh receives it (`load_m_chunks`), for files that do
//! not look like our own: seconds, processor time, peak memory, rows and values; with a second
//! argument, the values themselves, for another program to compare with another reader's. `coded` is
//! what a refresh then takes to map them onto the table's columns and put them in its coded columns, a
//! thread a column.
//!
//! ```text
//! cargo run --release -p bicraft-data --example unlike_bench -- FILE.m [VALUES]
//! cargo run --release -p bicraft-data --example unlike_bench -- FILE.csv [VALUES]
//! ```
//!
//! `FILE.m` may read the files of its folder; a `FILE.csv` is read as `table.import {csv}` reads it, the
//! types of its columns found from its values. One load per process, so the peak is the load's own;
//! `taskset -c 0` gives the times on one thread. The row, step, time and size caps are lifted. What
//! prints is one line of JSON; `"by"` says whether the rows came in chunks (a fast path) or from the
//! evaluator, and `kinds` how each column of the first chunk is held.
//!
//! `VALUES` holds, for each column in turn, a line `name<TAB>type<TAB>rows`, then a tag per row (`N`
//! blank, `I` whole number, `D` ten-thousandths, `R` double, `T` date serial, `B` true or false, `S`
//! text), then eight bytes per row (little endian: the number, the double's bits, a text's length),
//! then the length of the texts in eight bytes and the texts end to end.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use bicraft_data::csv::{CsvOptions, read_csv};
use bicraft_data::m::{Chunked, load_m_chunks};
use bicraft_data::{CellValue, Chunk, Limits, SourceOptions, Values, conform_chunk};
use bicraft_model::Column;
use bicraft_vertipaq::CodedColumn;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first() {
        Some(query) => run(Path::new(query), args.get(1).map(Path::new)),
        None => Err("usage: unlike_bench FILE.m [VALUES]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run(query: &Path, values: Option<&Path>) -> Result<(), String> {
    let limits = Limits {
        max_bytes: usize::MAX / 8,
        max_rows: usize::MAX / 2,
        max_steps: u64::MAX / 2,
        max_millis: 0,
        ..Limits::default()
    };
    let direct = query.extension().is_some_and(|e| e == "csv");
    let text = if direct {
        String::new()
    } else {
        std::fs::read_to_string(query).map_err(|e| e.to_string())?
    };
    let opts = SourceOptions {
        limits,
        file_roots: query.parent().map(Path::to_path_buf).into_iter().collect(),
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let mut chunks: Vec<Chunk> = Vec::new();
    let start = Instant::now();
    let mut sink = |c: Chunk| {
        chunks.push(c);
        Ok(())
    };
    let whole = if direct {
        let bytes = std::fs::read(query).map_err(|e| e.to_string())?;
        let mut how = CsvOptions::new();
        how.limits = limits;
        Some(read_csv(&bytes, &how).map_err(|e| e.to_string())?.into())
    } else {
        match load_m_chunks(&text, &opts, &mut sink).map_err(|e| e.to_string())? {
            Chunked::Whole(c) => Some(c),
            Chunked::Streamed { .. } => None,
        }
    };
    let seconds = start.elapsed().as_secs_f64();
    let by = if whole.is_some() { "evaluator" } else { "chunks" };
    if let Some(c) = whole {
        chunks = vec![c];
    }
    let (cpu, peak) = usage().unwrap_or_default();
    let rows: usize = chunks.iter().map(Chunk::row_count).sum();
    let columns = chunks.first().map_or(0, |c| c.columns().len());
    let kinds: Vec<&str> = chunks
        .first()
        .into_iter()
        .flat_map(Chunk::columns)
        .map(|c| kind(&c.values))
        .collect();
    let coded = coded(&chunks)?;
    println!(
        "{{\"s\": {seconds:.4}, \"coded\": {coded:.4}, \"cpu\": {cpu:.2}, \"peak_mb\": {peak:.0}, \"rows\": {rows}, \
         \"columns\": {columns}, \"chunks\": {}, \"by\": \"{by}\", \"kinds\": {kinds:?}}}",
        chunks.len()
    );
    match values {
        Some(path) => write_values(&chunks, path).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

/// The seconds taken to append the chunks to one coded column each, on as many threads as there are
/// processors.
fn coded(chunks: &[Chunk]) -> Result<f64, String> {
    let first = chunks.first().map_or(&[][..], Chunk::columns);
    let model: Vec<Column> = first
        .iter()
        .map(|c| Column {
            name: c.name.clone(),
            data_type: c.data_type,
            ..Column::default()
        })
        .collect();
    let chunks = chunks.to_vec();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let start = Instant::now();
    let mut columns: Vec<Vec<Values>> = first.iter().map(|_| Vec::new()).collect();
    for c in chunks {
        let c = conform_chunk(c, &model).map_err(|e| e.to_string())?;
        for (parts, c) in columns.iter_mut().zip(c.into_columns()) {
            parts.push(c.values);
        }
    }
    let left = std::sync::Mutex::new(columns);
    std::thread::scope(|s| {
        let work = || -> Result<(), String> {
            while let Some(parts) = left.lock().map_err(|e| e.to_string())?.pop() {
                let mut column = CodedColumn::default();
                for p in parts {
                    p.append_to(&mut column).map_err(|e| e.to_string())?;
                }
            }
            Ok(())
        };
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        workers
            .into_iter()
            .try_for_each(|w| w.join().map_err(|_| "a thread panicked".to_string())?)
    })?;
    Ok(start.elapsed().as_secs_f64())
}

fn kind(v: &Values) -> &'static str {
    match v {
        Values::Cells(_) => "cells",
        Values::Coded(_) | Values::Indexed(_) => "coded",
        Values::Texts(_) => "texts",
        Values::Kept(_) => "kept",
        Values::Int { .. } => "int",
        Values::Decimal { .. } => "decimal",
        Values::Real { .. } => "real",
        Values::DateTime { .. } => "datetime",
    }
}

fn write_values(chunks: &[Chunk], path: &Path) -> std::io::Result<()> {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let Some(first) = chunks.first() else {
        return Ok(());
    };
    let rows: usize = chunks.iter().map(Chunk::row_count).sum();
    for (i, column) in first.columns().iter().enumerate() {
        writeln!(out, "{}\t{:?}\t{rows}", column.name, column.data_type)?;
        let (mut tags, mut numbers, mut texts) = (Vec::new(), Vec::new(), Vec::new());
        for v in chunks
            .iter()
            .filter_map(|c| c.columns().get(i))
            .flat_map(|c| (0..c.values.len()).filter_map(|row| c.values.get(row)))
        {
            let (tag, bits) = match v {
                CellValue::Null => (b'N', 0),
                CellValue::Int(n) => (b'I', n.cast_unsigned()),
                CellValue::Decimal(n) => (b'D', n.cast_unsigned()),
                CellValue::Real(x) => (b'R', x.to_bits()),
                CellValue::DateTime(x) => (b'T', x.to_bits()),
                CellValue::Bool(b) => (b'B', u64::from(b)),
                CellValue::Text(t) => {
                    texts.extend_from_slice(t.as_bytes());
                    (b'S', t.len() as u64)
                }
            };
            tags.push(tag);
            numbers.extend_from_slice(&bits.to_le_bytes());
        }
        out.write_all(&tags)?;
        out.write_all(&numbers)?;
        out.write_all(&(texts.len() as u64).to_le_bytes())?;
        out.write_all(&texts)?;
    }
    out.flush()
}

/// This process' processor time in seconds and peak memory in MiB (Linux).
fn usage() -> Option<(f64, f64)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let peak = status.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
    let peak = peak.trim().trim_end_matches("kB").trim().parse::<f64>().ok()? / 1024.0;
    // user and system time, in hundredths of a second (fields 14 and 15 of `proc_pid_stat`)
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let mut ticks = || fields.next().and_then(|f| f.parse::<f64>().ok());
    Some(((ticks()? + ticks()?) / 100.0, peak))
}

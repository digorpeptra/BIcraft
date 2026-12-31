//! Dev aid: queries refreshed or previewed over files of many rows, whose steps put them together: files of a
//! folder, queries appended, merges and groups (G1074).
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_stream_bench -- DIR ROWS [RUNS] [rows|sum] [NAME…]
//! ```
//!
//! Writes its files to `DIR` (`ROWS` rows in a folder of 100 CSV files, in one CSV file and in one Parquet file),
//! then evaluates each query from its files `RUNS` times (3): as a refresh takes it (`load_m_chunks`, each chunk
//! dropped), or its first 1,000 rows as the editor shows them. The median, the peak of the process' memory over what
//! it held (Linux), and whether the rows were streamed. `rows`: row by row (`SourceOptions::by_rows`); `sum`: with a
//! checksum of the rows, which takes time and memory of its own. `BICRAFT_SCAN_THREADS` limits the threads.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use bicraft_data::m::{Chunked, load_m_chunks, load_m_with};
use bicraft_data::{Chunk, Limits, SourceOptions};
use bicraft_parquet::write::{Column, Encoding, File, Logical};

// that of the programs
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Files of the folder.
const PARTS: usize = 100;
/// Rows of the preview.
const FIRST: usize = 1_000;

/// A name, and a query of `Sales`, `SalesP` (Parquet), `Clients` (100,000 rows), `Orders` (a quarter of the rows),
/// `Few` (1,000 rows) and `Combined`; one that begins with `preview` is asked for its first rows.
const QUERIES: &[(&str, &str)] = &[
    ("combine", "Combined"),
    (
        "combine-column",
        r#"Table.TransformColumnTypes(Table.AddColumn(Combined, "Net", each [Amount] * 0.8), {{"Net", type number}})"#,
    ),
    (
        "combine-group",
        r#"Table.Group(Combined, {"Client", "Region"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}})"#,
    ),
    (
        "append",
        r#"Table.Combine({Table.SelectRows(Sales, each [Qty] > 4), Table.RenameColumns(SalesP, {{"Note", "Remark"}})})"#,
    ),
    (
        "column",
        r#"Table.AddColumn(Sales, "Size", each if [Amount] > 900 then "Large" else [Region], type text)"#,
    ),
    (
        "group",
        r#"Table.Group(Sales, {"Client"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Mean", each List.Average([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}, {"Last", each List.Max([Day]), type nullable date}})"#,
    ),
    (
        "group-many",
        r#"Table.Group(SalesP, {"Id"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}})"#,
    ),
    (
        "group-parquet",
        r#"Table.Group(SalesP, {"Region", "Day"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Clients", each List.Count(List.Distinct([Client])), Int64.Type}})"#,
    ),
    (
        "group-median",
        r#"Table.Group(SalesP, {"Client"}, {{"Median", each List.Median([Amount]), type nullable number}})"#,
    ),
    (
        "distinct",
        r#"Table.Distinct(Table.SelectColumns(Sales, {"Client", "Region"}))"#,
    ),
    (
        "merge-small",
        r#"Table.ExpandTableColumn(Table.NestedJoin(Sales, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "C", {"Name", "Segment"}, {"Name", "Segment"})"#,
    ),
    (
        "merge-large",
        r#"Table.ExpandTableColumn(Table.NestedJoin(SalesP, {"Id"}, Orders, {"Id"}, "O", JoinKind.Inner), "O", {"Price"}, {"Price"})"#,
    ),
    (
        "merge-few",
        r#"Table.ExpandTableColumn(Table.NestedJoin(Few, {"Id"}, Sales, {"Id"}, "S", JoinKind.LeftOuter), "S", {"Client", "Amount"}, {"Client", "Amount"})"#,
    ),
    (
        "merge-full",
        r#"Table.ExpandTableColumn(Table.NestedJoin(SalesP, {"Id"}, Orders, {"Id"}, "O", JoinKind.FullOuter), "O", {"Id", "Price"}, {"OrderId", "Price"})"#,
    ),
    (
        "merge-anti",
        r#"Table.RemoveColumns(Table.NestedJoin(SalesP, {"Id"}, Orders, {"Id"}, "O", JoinKind.LeftAnti), {"O"})"#,
    ),
    (
        "merge-group",
        r#"Table.Group(Table.ExpandTableColumn(Table.NestedJoin(Sales, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "C", {"Segment"}, {"Segment"}), {"Segment", "Region"}, {{"Sum", each List.Sum([Amount]), type nullable number}})"#,
    ),
    (
        "sort",
        r#"Table.Sort(SalesP, {{"Amount", Order.Descending}, {"Id", Order.Ascending}})"#,
    ),
    ("sort-text", r#"Table.Sort(SalesP, {"Note", "Client"})"#),
    ("reverse", "Table.ReverseRows(SalesP)"),
    (
        "rank",
        r#"Table.AddRankColumn(SalesP, "Rank", {{"Amount", Order.Descending}})"#,
    ),
    (
        "fill-up",
        r#"Table.FillUp(Table.AddColumn(SalesP, "Last", each if [Qty] = 9 then [Note] else null, type text), {"Last"})"#,
    ),
    (
        "pivot",
        r#"Table.Pivot(Table.SelectColumns(SalesP, {"Id", "Region", "Amount"}), {"North", "South", "East"}, "Region", "Amount", List.Sum)"#,
    ),
    (
        "group-first",
        r#"Table.Group(SalesP, {"Id"}, {{"Middle", each List.Median([Amount]), type nullable number}, {"Notes", each Text.Combine([Note]), type nullable text}})"#,
    ),
    ("distinct-many", r#"Table.Distinct(SalesP, {"Id"})"#),
    (
        "join-full",
        r#"Table.Join(SalesP, {"Id"}, Table.RenameColumns(Orders, {{"Id", "OrderId"}}), {"OrderId"}, JoinKind.FullOuter)"#,
    ),
    (
        "merge-larger",
        r#"Table.ExpandTableColumn(Table.NestedJoin(Orders, {"Id"}, SalesP, {"Id"}, "S", JoinKind.LeftOuter), "S", {"Client", "Amount", "Note"}, {"Client", "Amount", "Note"})"#,
    ),
    (
        "preview-sort",
        r#"Table.Sort(SalesP, {{"Amount", Order.Descending}, {"Id", Order.Ascending}})"#,
    ),
    (
        "preview-sort-csv",
        r#"Table.Sort(Sales, {{"Amount", Order.Descending}, {"Id", Order.Ascending}})"#,
    ),
    (
        "preview-sort-files",
        r#"Table.Sort(Combined, {{"Amount", Order.Descending}, {"Id", Order.Ascending}})"#,
    ),
    (
        "preview-group",
        r#"Table.Group(SalesP, {"Client"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}})"#,
    ),
    (
        "preview-group-csv",
        r#"Table.Group(Sales, {"Client"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}})"#,
    ),
    (
        "preview-distinct",
        r#"Table.Distinct(Table.SelectColumns(SalesP, {"Region", "Day"}))"#,
    ),
    (
        "preview-merge",
        r#"Table.ExpandTableColumn(Table.NestedJoin(Sales, {"Id"}, Orders, {"Id"}, "O", JoinKind.LeftOuter), "O", {"Price"}, {"Price"})"#,
    ),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("m_stream_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn query(name: &str, body: &str) -> String {
    let types = r#"{{"Id", Int64.Type}, {"Client", type text}, {"Region", type text}, {"Amount", type number}, {"Qty", Int64.Type}, {"Day", type date}, {"Note", type text}}"#;
    let csv = |file: &str, types: &str| {
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{file}\"), [Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.None]), [PromoteAllScalars = true]), {types})"
        )
    };
    let body = match name.starts_with("preview") {
        true => format!("Table.FirstN({body}, {FIRST})"),
        false => body.to_string(),
    };
    // only what the query names, as a model's query would hold
    let steps = [
        (
            "SalesP",
            "Parquet.Document(File.Contents(\"sales.parquet\"))".to_string(),
        ),
        ("Sales", csv("sales.csv", types)),
        (
            "Clients",
            csv(
                "clients.csv",
                r#"{{"Client", type text}, {"Name", type text}, {"Segment", type text}}"#,
            ),
        ),
        (
            "Orders",
            csv("orders.csv", r#"{{"Id", Int64.Type}, {"Price", type number}}"#),
        ),
        ("Few", csv("few.csv", r#"{{"Id", Int64.Type}}"#)),
        (
            "Combined",
            format!(
                "let F = (p) => let S = Csv.Document(p, [Delimiter = \",\", Columns = 7, Encoding = 65001, QuoteStyle = QuoteStyle.None]), H = Table.PromoteHeaders(S, [PromoteAllScalars = true]) in H, Folder = Folder.Files(\"parts\"), Visible = Table.SelectRows(Folder, each [Attributes]?[Hidden]? <> true), A = Table.AddColumn(Visible, \"Transform File\", each F([Content])), R = Table.RenameColumns(A, {{\"Name\", \"Source.Name\"}}), K = Table.SelectColumns(R, {{\"Source.Name\", \"Transform File\"}}), E = Table.ExpandTableColumn(K, \"Transform File\", Table.ColumnNames(F(Folder{{0}}[Content]))) in Table.TransformColumnTypes(E, {})",
                types.replacen("{{", "{{\"Source.Name\", type text}, {", 1)
            ),
        ),
    ];
    let mut out = String::from("let ");
    for (step, e) in steps {
        let named = |c: char| !c.is_alphanumeric();
        if body.split(named).any(|w| w == step) {
            out.push_str(&format!("{step} = {e}, "));
        }
    }
    out.push_str(&format!("Result = {body} in Result"));
    out
}

fn run(args: &[String]) -> Result<(), String> {
    let [dir, rows, rest @ ..] = args else {
        return Err("DIR ROWS [RUNS] [rows|sum] [NAME…]".into());
    };
    let rows: usize = rows.parse().map_err(|_| "ROWS: a number")?;
    let runs: Option<usize> = rest.first().and_then(|s| s.parse().ok());
    let rest = rest.get(usize::from(runs.is_some())..).unwrap_or_default();
    let by_rows = rest.first().is_some_and(|a| a == "rows");
    let sum = rest.first().is_some_and(|a| a == "sum");
    let only = rest.get(usize::from(by_rows || sum)..).unwrap_or_default();
    let dir = PathBuf::from(dir).join(rows.to_string());
    write_files(&dir, rows).map_err(|e| format!("{}: {e}", dir.display()))?;
    let opts = SourceOptions {
        file_roots: vec![dir],
        culture: Some("en-US".into()),
        limits: Limits {
            max_millis: 0,
            max_steps: u64::MAX,
            max_rows: 200_000_000,
            max_bytes: 8 << 30,
            ..Limits::default()
        },
        by_rows,
        ..SourceOptions::default()
    };
    let asked = QUERIES
        .iter()
        .filter(|(name, _)| only.is_empty() || only.iter().any(|o| o == name));
    if only.len() != 1 {
        // a process each: what one query took and gave back is not the next one's
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        for (name, _) in asked {
            let mut args = args.get(..args.len() - only.len()).unwrap_or_default().to_vec();
            args.push((*name).to_string());
            let done = std::process::Command::new(&me).args(&args).status();
            done.map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    for (name, body) in asked {
        let text = query(name, body);
        let (mut times, mut peak, mut told) = (Vec::new(), 0, String::new());
        for _ in 0..runs.unwrap_or(3) {
            // the peak starts over at what is held now
            let _ = std::fs::write("/proc/self/clear_refs", "5");
            let held = memory("VmRSS:");
            let start = Instant::now();
            told = match load(&text, &opts, name.starts_with("preview"), sum) {
                Ok(told) => told,
                Err(e) => e.to_string(),
            };
            times.push(start.elapsed().as_secs_f64());
            peak = peak.max(memory("VmHWM:").saturating_sub(held));
        }
        times.sort_by(f64::total_cmp);
        let median = times.get(times.len() / 2).copied().unwrap_or(0.0);
        println!("{name:<18} {median:>7.3} s  {peak:>6} MiB  {told}");
    }
    Ok(())
}

/// How many rows `text` gives, how they came, and, when `sum`, a checksum of them whatever their chunks.
fn load(text: &str, opts: &SourceOptions, preview: bool, sum: bool) -> Result<String, bicraft_data::Error> {
    let (mut rows, mut all) = (0usize, 0u64);
    let mut take = |c: Chunk| -> Result<(), bicraft_data::Error> {
        let n = c.row_count();
        if sum {
            all = all.wrapping_add(checksum(c, rows)?);
        }
        rows += n;
        Ok(())
    };
    let mut way = "preview";
    if preview {
        take(load_m_with(text, opts)?.into())?;
    } else {
        match load_m_chunks(text, opts, &mut take)? {
            Chunked::Streamed { .. } => way = "streamed",
            Chunked::Whole(c) => {
                way = "whole";
                rows = c.row_count();
                all = if sum { checksum(c, 0)? } else { 0 };
            }
        }
    }
    Ok(match sum {
        true => format!("{rows} rows, {way}, {all:016x}"),
        false => format!("{rows} rows, {way}"),
    })
}

/// The checksum of a chunk whose first row is the table's row `first`: those of the chunks of a table add up to
/// the table's.
fn checksum(c: Chunk, first: usize) -> Result<u64, bicraft_data::Error> {
    let mut all = 0u64;
    for (i, c) in c.into_table()?.columns().iter().enumerate() {
        for (row, v) in c.values.iter().enumerate() {
            let mut h = DefaultHasher::new();
            (i, first + row, format!("{v:?}")).hash(&mut h);
            all = all.wrapping_add(h.finish());
        }
    }
    Ok(all)
}

/// The files the queries read, unless they are there.
fn write_files(dir: &Path, rows: usize) -> std::io::Result<()> {
    if dir.join("done").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir.join("parts"))?;
    const REGIONS: [&str; 5] = ["North", "South", "East", "West", "Centre"];
    let day = |i: usize| (2020 + i % 6, 1 + i % 12, 1 + i % 28);
    // a step without a period shorter than the file
    let mixed = |i: usize| i.wrapping_mul(2_654_435_761) >> 7;
    let line = |out: &mut dyn std::io::Write, i: usize| {
        let x = mixed(i);
        let (y, m, d) = day(x);
        writeln!(
            out,
            "{i},C{:06},{},{}.{:02},{},{y}-{m:02}-{d:02},a{}-{}-c{}",
            x % 100_000,
            REGIONS.get(x % 5).unwrap_or(&""),
            x % 1000,
            x % 100,
            x % 10,
            x % 9,
            x % 1000,
            x % 77,
        )
    };
    let new = |name: &str| std::fs::File::create(dir.join(name)).map(std::io::BufWriter::new);
    const NAMES: &str = "Id,Client,Region,Amount,Qty,Day,Note";
    let mut all = new("sales.csv")?;
    writeln!(all, "{NAMES}")?;
    for i in 0..rows {
        line(&mut all, i)?;
    }
    for part in 0..PARTS {
        let mut out = new(&format!("parts/part{part:03}.csv"))?;
        writeln!(out, "{NAMES}")?;
        for i in part * (rows / PARTS)..(part + 1) * (rows / PARTS) {
            line(&mut out, i)?;
        }
    }
    let mut out = new("clients.csv")?;
    writeln!(out, "Client,Name,Segment")?;
    for i in 0..100_000 {
        writeln!(out, "C{i:06},Client {i},S{}", i % 7)?;
    }
    let mut out = new("orders.csv")?;
    writeln!(out, "Id,Price")?;
    for i in 0..rows / 4 {
        writeln!(out, "{},{}.5", i * 5, i % 300)?;
    }
    let mut out = new("few.csv")?;
    writeln!(out, "Id")?;
    for i in 0..1_000 {
        writeln!(out, "{}", mixed(i) % rows)?;
    }
    drop((all, out));
    let texts = |of: &dyn Fn(usize) -> String| -> Vec<String> { (0..rows).map(|i| of(mixed(i))).collect() };
    let column = |name: &str, texts: &[String], e: Encoding| {
        Column::text(name, texts.iter().map(|t| Some(t.as_str())).collect()).encoding(e)
    };
    let serial = |x: usize| {
        let (y, m, d) = day(x);
        let n = bicraft_locale::calendar::serial_from_civil(y as i64, m as i64, d as i64) - 25_569;
        i32::try_from(n).ok()
    };
    let region = |x: usize| REGIONS.get(x % 5).unwrap_or(&"").to_string();
    let bytes = File::new()
        .group_rows(1 << 20)
        .page_rows(1 << 16)
        .column(Column::int64("Id", (0..rows).map(|i| Some(i as i64)).collect()))
        .column(column(
            "Client",
            &texts(&|x| format!("C{:06}", x % 100_000)),
            Encoding::Dictionary,
        ))
        .column(column("Region", &texts(&region), Encoding::Dictionary))
        .column(Column::double(
            "Amount",
            (0..rows)
                .map(|i| Some((mixed(i) % 1000) as f64 + (mixed(i) % 100) as f64 / 100.0))
                .collect(),
        ))
        .column(Column::int64(
            "Qty",
            (0..rows).map(|i| Some((mixed(i) % 10) as i64)).collect(),
        ))
        .column(Column::int32("Day", (0..rows).map(|i| serial(mixed(i))).collect()).logical(Logical::Date))
        .column(column(
            "Note",
            &texts(&|x| format!("a{}-{}-c{}", x % 9, x % 1000, x % 77)),
            Encoding::Plain,
        ))
        .to_bytes();
    std::fs::write(dir.join("sales.parquet"), bytes)?;
    std::fs::write(dir.join("done"), "")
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

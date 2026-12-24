//! Dev aid: one load of a file into columns kept in memory, as a refresh receives them
//! (`load_m_chunks`): seconds, processor time, peak memory and a checksum of the values; then the
//! seconds a refresh takes to put them in the model's coded columns, a thread a column.
//!
//! ```text
//! cargo run --release -p bicraft-data --example load_bench -- FILE
//! cargo run --release -p bicraft-data --example load_bench -- import FILE.csv
//! cargo run --release -p bicraft-data --example load_bench -- rows N [FILE.m]
//! cargo run --release -p bicraft-data --example load_bench -- query FILE.m
//! ```
//!
//! `FILE` is the engine bench's `Ventes` (`cargo xtask engine-bench gen --rows N --out DIR`), or
//! the same columns as a Parquet file, a JSON list of records, a workbook's sheet `Ventes`, or the
//! table `Ventes` of a SQLite (`.sqlite`) or DuckDB (`.duckdb`) file; `import` reads a CSV file as
//! `table.import {csv}` does, `rows` the N rows of a connector that answers with rows of
//! values (with `FILE.m`, a query over them as its step `Source`), and `query` evaluates a query that may read the files of its folder. One load per process, so the peak is the load's own; run
//! two builds in turn to compare them. The row, step, time and size caps are lifted.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Instant;

use bicraft_data::connect::{
    Arg, ConnectError, Connector, Connectors, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteType,
    RemoteValue, Source,
};
use bicraft_data::csv::{CsvOptions, read_csv};
use bicraft_data::m::{Chunked, load_m_chunks};
use bicraft_data::{CellValue, Chunk, Limits, SourceOptions, Values};
use bicraft_vertipaq::CodedColumn;

const TYPES: &str = "{{\"Date\", type date}, {\"ProduitKey\", Int64.Type}, {\"MagasinKey\", Int64.Type}, \
     {\"ClientKey\", Int64.Type}, {\"Quantite\", Int64.Type}, {\"Montant\", type number}}";

/// A connector whose one table is generated rows, handed over as rows of values.
struct Rows(usize);

const ROW_COLUMNS: [(&str, RemoteType); 6] = [
    ("Date", RemoteType::Date),
    ("ProduitKey", RemoteType::Int64),
    ("ClientKey", RemoteType::Int64),
    ("Quantite", RemoteType::Int64),
    ("Montant", RemoteType::Double),
    ("Ville", RemoteType::Text),
];

impl Connector for Rows {
    fn name(&self) -> &'static str {
        "sql"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Sql.Database"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(Rows(self.0)))
    }
}

impl Source for Rows {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(vec![NavEntry {
            name: "Ventes".into(),
            kind: "Table".into(),
            leaf: true,
            fields: vec![("Schema".into(), "dbo".into()), ("Item".into(), "Ventes".into())],
        }])
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(columns())
    }
    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let mut all = Vec::new();
        self.fetch_chunked(q, max_rows, &mut |mut c| {
            all.append(&mut c.rows);
            Ok(())
        })?;
        Ok(RemoteRows {
            columns: columns(),
            rows: all,
        })
    }
    fn fetch_chunked(
        &mut self,
        _: &RemoteQuery,
        _: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let row = |i: usize| {
            let n = i.wrapping_mul(7919);
            vec![
                RemoteValue::Date {
                    year: 2023 + (n % 3) as i32,
                    month: 1 + (n % 12) as u8,
                    day: 1 + (n % 28) as u8,
                },
                RemoteValue::Int((n % 2000) as i64),
                RemoteValue::Int((n % 100_003) as i64),
                RemoteValue::Int((n % 10) as i64),
                RemoteValue::Double((n % 99_991) as f64 / 100.0),
                RemoteValue::Text(format!("Ville {}", n % 500)),
            ]
        };
        for from in (0..self.0).step_by(65_536) {
            chunk(RemoteRows {
                columns: columns(),
                rows: (from..(from + 65_536).min(self.0)).map(row).collect(),
            })?;
        }
        Ok(())
    }
}

fn columns() -> Vec<RemoteColumn> {
    ROW_COLUMNS
        .iter()
        .map(|(name, ty)| RemoteColumn {
            name: (*name).to_string(),
            ty: *ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        })
        .collect()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["import", file] => import(Path::new(file)),
        ["rows", n] => rows(n, "Source"),
        ["rows", n, file] => std::fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|q| rows(n, &q)),
        ["query", file] => std::fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|q| load(&q, &beside(Path::new(file)))),
        [file] => run(Path::new(file)),
        _ => Err("FILE | import FILE.csv | rows N [FILE.m] | query FILE.m".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("load_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn limits() -> Limits {
    Limits {
        max_bytes: usize::MAX / 2,
        max_rows: usize::MAX / 2,
        max_steps: u64::MAX / 2,
        max_millis: 0,
        ..Limits::default()
    }
}

fn import(path: &Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let opts = CsvOptions {
        limits: limits(),
        ..CsvOptions::new()
    };
    let start = Instant::now();
    let table = read_csv(&bytes, &opts).map_err(|e| e.to_string())?;
    report(start, &[table.into()]);
    Ok(())
}

fn rows(n: &str, query: &str) -> Result<(), String> {
    let n = n.parse().map_err(|_| "how many rows?".to_string())?;
    let mut connectors = Connectors::new();
    connectors.push(std::sync::Arc::new(Rows(n)));
    load(
        &format!(
            "let Source = Sql.Database(\"srv\", \"db\"){{[Schema=\"dbo\", Item=\"Ventes\"]}}[Data] in {query}"
        ),
        &SourceOptions {
            limits: limits(),
            connectors,
            ..SourceOptions::default()
        },
    )
}

fn run(path: &Path) -> Result<(), String> {
    let file = path.display().to_string().replace('"', "\"\"");
    let odbc = |driver: &str, schema: &str| {
        format!(
            "Odbc.DataSource(\"Driver={{{driver}}};Database={file}\", [HierarchicalNavigation = \
             false]){{[Name = \"Ventes\"{schema}]}}[Data]"
        )
    };
    let query = match path.extension().and_then(|e| e.to_str()) {
        Some("csv") => format!(
            "let Source = Csv.Document(File.Contents(\"{file}\"), [Delimiter = \",\", Encoding = 65001, \
             QuoteStyle = QuoteStyle.None]), Headers = Table.PromoteHeaders(Source, [PromoteAllScalars \
             = true]), Typed = Table.TransformColumnTypes(Headers, {TYPES}, \"en-US\") in Typed"
        ),
        Some("json") => format!(
            "let Source = Json.Document(File.Contents(\"{file}\")), Records = Table.FromRecords(Source), \
             Typed = Table.TransformColumnTypes(Records, {TYPES}, \"en-US\") in Typed"
        ),
        Some("xlsx") => format!(
            "let Source = Excel.Workbook(File.Contents(\"{file}\"), null, true), Sheet = \
             Source{{[Item=\"Ventes\",Kind=\"Sheet\"]}}[Data], Headers = Table.PromoteHeaders(Sheet, \
             [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Headers, {TYPES}, \
             \"en-US\") in Typed"
        ),
        Some("sqlite") => odbc("SQLite3 ODBC Driver", ""),
        Some("duckdb") => odbc("DuckDB Driver", ""),
        _ => format!("Parquet.Document(File.Contents(\"{file}\"))"),
    };
    load(&query, &beside(path))
}

/// The options that let a query read the files beside `path`.
fn beside(path: &Path) -> SourceOptions {
    SourceOptions {
        limits: limits(),
        file_roots: path.parent().map(Path::to_path_buf).into_iter().collect(),
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    }
}

fn load(query: &str, opts: &SourceOptions) -> Result<(), String> {
    let mut chunks: Vec<Chunk> = Vec::new();
    let start = Instant::now();
    let mut sink = |c: Chunk| {
        chunks.push(c);
        Ok(())
    };
    if let Chunked::Whole(c) = load_m_chunks(query, opts, &mut sink).map_err(|e| e.to_string())? {
        chunks = vec![c];
    }
    report(start, &chunks);
    Ok(())
}

fn report(start: Instant, chunks: &[Chunk]) {
    let seconds = start.elapsed().as_secs_f64();
    let (cpu, peak) = usage().unwrap_or((f64::NAN, f64::NAN));
    let rows: usize = chunks.iter().map(Chunk::row_count).sum();
    let (mut ints, mut amount, mut days, mut blanks) = (0i64, 0f64, 0f64, 0usize);
    // the texts in the order of the rows
    let mut texts = 0u64;
    for chunk in chunks {
        for c in chunk.columns() {
            for v in (0..chunk.row_count()).filter_map(|i| c.values.get(i)) {
                match v {
                    CellValue::Int(i) => ints = ints.saturating_add(i),
                    CellValue::Real(x) => amount += x,
                    CellValue::DateTime(d) => days += d,
                    CellValue::Null => blanks += 1,
                    CellValue::Text(t) => {
                        texts = t
                            .bytes()
                            .fold(texts, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
                    }
                    _ => {}
                }
            }
        }
    }
    let cells = chunks
        .iter()
        .flat_map(Chunk::columns)
        .filter(|c| matches!(c.values, Values::Cells(_)))
        .count();
    println!(
        "{seconds:.3} s, coded {:.3} s, cpu {cpu:.2} s, peak {peak:.0} MB, {} chunks, {cells} columns of \
         cells, {rows} rows, checksum {ints} {amount:.2} {days} {blanks} {texts:x}",
        coded(chunks),
        chunks.len()
    );
}

/// The seconds taken to append the chunks to one coded column each.
fn coded(chunks: &[Chunk]) -> f64 {
    let width = chunks.first().map_or(0, |c| c.columns().len());
    let columns: Vec<Vec<Values>> = (0..width)
        .map(|i| chunks.iter().map(|c| c.columns()[i].values.clone()).collect())
        .collect();
    let start = Instant::now();
    std::thread::scope(|s| {
        for parts in columns {
            s.spawn(move || {
                let mut column = CodedColumn::default();
                for p in parts {
                    p.append_to(&mut column).unwrap();
                }
            });
        }
    });
    start.elapsed().as_secs_f64()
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

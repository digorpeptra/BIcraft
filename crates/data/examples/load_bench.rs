//! Dev aid: one load of a file into columns kept in memory, as a refresh receives them
//! (`load_m_chunks`): seconds, processor time, peak memory and a checksum of the values; then the
//! seconds a refresh takes to put them in the model's coded columns, a thread a column.
//!
//! ```text
//! cargo run --release -p bicraft-data --example load_bench -- FILE
//! cargo run --release -p bicraft-data --example load_bench -- import FILE.csv
//! cargo run --release -p bicraft-data --example load_bench -- rows N [any] [FILE.m]
//! cargo run --release -p bicraft-data --example load_bench -- query FILE.m
//! cargo run --release -p bicraft-data --example load_bench -- model FILE.m
//! cargo run --release -p bicraft-data --example load_bench -- asked FILE.m
//! ```
//!
//! `FILE` is the engine bench's `Ventes` (`cargo xtask engine-bench gen --rows N --out DIR`), or
//! the same columns as a Parquet file, a JSON list of records, a workbook's sheet `Ventes`, or the
//! table `Ventes` of a SQLite (`.sqlite`) or DuckDB (`.duckdb`) file; `import` reads a CSV file as
//! `table.import {csv}` does, `rows` the N rows of a connector that answers with rows of
//! values (`any`: its columns say no type; with `FILE.m`, a query over them as its step
//! `Source`), and `query` evaluates a query that may read the files of its folder. One load per process, so the peak is the load's own; run
//! two builds in turn to compare them. The row, step, time and size caps are lifted.
//!
//! `model` takes the query's rows as far as a refresh does: into coded columns while they are read,
//! then encoded, the hierarchy of each column built (`bicraft-pbix` writes and checks them
//! after). It gives the seconds of both and a hash of everything encoded, by which two builds are
//! compared.
//!
//! `asked` takes them as far as the first question about a table just imported does: into columns that hold the
//! code of each row in four bytes. It gives the seconds to read them, then to number those that waited, and a
//! hash of the codes and the values.

use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use bicraft_data::connect::{
    Arg, ConnectError, Connector, Connectors, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteType,
    RemoteValue, Source,
};
use bicraft_data::csv::{CsvOptions, read_csv};
use bicraft_data::m::{Chunked, load_m_chunks};
use bicraft_data::{CellValue, Chunk, DataType, Limits, SourceOptions, Values};
use bicraft_vertipaq::encode::{EncodeOptions, encode_coded_on};
use bicraft_vertipaq::system::{
    AttributeHierarchyOptions, Collation, TextStorage, build_attribute_hierarchy_with, build_text_hierarchy,
    text_places,
};
use bicraft_vertipaq::{CodedColumn, EncodingKind, GrowingColumn, LogicalType};

/// What the programs allocate with.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const TYPES: &str = "{{\"Date\", type date}, {\"ProduitKey\", Int64.Type}, {\"MagasinKey\", Int64.Type}, \
     {\"ClientKey\", Int64.Type}, {\"Quantite\", Int64.Type}, {\"Montant\", type number}}";

/// A connector whose one table is generated rows, handed over as rows of values, its columns of
/// their type or of none.
struct Rows {
    rows: usize,
    typed: bool,
}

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
        Ok(Box::new(Rows {
            rows: self.rows,
            typed: self.typed,
        }))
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
    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() { &["Schema", "Item"] } else { &[] }
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(columns(self.typed))
    }
    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let mut all = Vec::new();
        self.fetch_chunked(q, max_rows, &mut |mut c| {
            all.append(&mut c.rows);
            Ok(())
        })?;
        Ok(RemoteRows {
            columns: columns(self.typed),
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
        for from in (0..self.rows).step_by(65_536) {
            chunk(RemoteRows {
                columns: columns(self.typed),
                rows: (from..(from + 65_536).min(self.rows)).map(row).collect(),
            })?;
        }
        Ok(())
    }
}

fn columns(typed: bool) -> Vec<RemoteColumn> {
    ROW_COLUMNS
        .iter()
        .map(|(name, ty)| RemoteColumn {
            name: (*name).to_string(),
            ty: if typed { *ty } else { RemoteType::Any },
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
        ["rows", n] => rows(n, true, None),
        ["rows", n, "any"] => rows(n, false, None),
        ["rows", n, "any", file] => rows(n, false, Some(file)),
        ["rows", n, file] => rows(n, true, Some(file)),
        ["query", file] => std::fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|q| load(&q, &beside(Path::new(file)))),
        ["model", file] => std::fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|q| model(&q, &beside(Path::new(file)))),
        ["asked", file] => std::fs::read_to_string(file)
            .map_err(|e| e.to_string())
            .and_then(|q| asked(&q, &beside(Path::new(file)))),
        [file] => run(Path::new(file)),
        _ => Err(
            "FILE | import FILE.csv | rows N [any] [FILE.m] | query FILE.m | model FILE.m | asked FILE.m"
                .into(),
        ),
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

/// `n` generated rows, of their type or of none, through the query of `file` when there is one.
fn rows(n: &str, typed: bool, file: Option<&str>) -> Result<(), String> {
    let n = n.parse().map_err(|_| "how many rows?".to_string())?;
    let query = match file {
        Some(file) => std::fs::read_to_string(file).map_err(|e| e.to_string())?,
        None => "Source".to_string(),
    };
    let mut connectors = Connectors::new();
    connectors.push(std::sync::Arc::new(Rows { rows: n, typed }));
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

/// `chunk`'s rows after those of `all`, a thread a column when they are many, as a refresh does.
fn append(all: &mut Vec<(DataType, GrowingColumn)>, chunk: Chunk) {
    let cells = chunk.row_count() * chunk.columns().len();
    if all.is_empty() {
        let empty = |c: &bicraft_data::ChunkColumn| (c.data_type, GrowingColumn::default());
        *all = chunk.columns().iter().map(empty).collect();
    }
    let pairs = all.iter_mut().zip(chunk.into_columns());
    let one = |i: usize, column: &mut GrowingColumn, values: Values| {
        let start = Instant::now();
        values.grow(column, false, &on_pool).unwrap();
        APPENDED[i % APPENDED.len()].fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    };
    if cells < 1 << 18 {
        pairs
            .enumerate()
            .for_each(|(i, ((_, column), c))| one(i, column, c.values));
        return;
    }
    std::thread::scope(|s| {
        for (i, ((_, column), c)) in pairs.enumerate() {
            s.spawn(move || one(i, column, c.values));
        }
    });
}

fn on_pool(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    bicraft_scan::pool::run(n, task)
}

/// The columns, the rows that waited numbered, as a refresh does.
fn numbered(all: Vec<(DataType, GrowingColumn)>) -> Vec<(DataType, CodedColumn)> {
    let made: Vec<Mutex<Option<CodedColumn>>> = all.iter().map(|_| Mutex::default()).collect();
    let (types, columns): (Vec<_>, Vec<_>) = all.into_iter().unzip();
    bicraft_scan::pool::each(columns, |i, column: GrowingColumn| {
        let start = Instant::now();
        *made[i].lock().unwrap() = Some(column.finish(&on_pool).unwrap());
        APPENDED[i % APPENDED.len()].fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
    });
    let made = made.into_iter().map(|c| c.into_inner().unwrap().unwrap());
    types.into_iter().zip(made).collect()
}

/// The nanoseconds each column took to be put after its former rows (the first columns).
static APPENDED: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];

fn model(query: &str, opts: &SourceOptions) -> Result<(), String> {
    let mut all = Vec::new();
    let start = Instant::now();
    let mut sink = |c: Chunk| {
        append(&mut all, c);
        Ok(())
    };
    let done = load_m_chunks(query, opts, &mut sink).map_err(|e| e.to_string())?;
    if let Chunked::Whole(c) = done {
        all.clear();
        append(&mut all, c);
    }
    let read = start.elapsed().as_secs_f64();
    let mut all = numbered(all);
    let loaded = start.elapsed().as_secs_f64();
    let load_peak = usage().map_or(f64::NAN, |u| u.1);
    if std::env::var_os("COLUMNS_TOO").is_some() {
        for (i, (_, c)) in all.iter().enumerate() {
            let s = APPENDED[i % APPENDED.len()].load(Relaxed) as f64 / 1e9;
            println!("  column {i}: {s:.3} s coded, {} distinct", c.distinct_len() - 1);
        }
        if std::env::var_os("LOADED_ONLY").is_some() {
            println!("{loaded:.3} s ({read:.3} read), peak {load_peak:.0} MB");
            return Ok(());
        }
    }
    all.iter_mut().for_each(|(_, c)| c.shrink_to_fit());
    let rows = all.first().map_or(0, |(_, c)| c.len());
    let start = Instant::now();
    // those of the most distinct values first, as many at once as there are threads
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(all[i].1.distinct_len()));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let distinct: Vec<usize> = all.iter().map(|(_, c)| c.distinct_len() - 1).collect();
    let all: Vec<_> = all.into_iter().map(|c| std::sync::Mutex::new(Some(c))).collect();
    let (all, order, next) = (&all, &order, &next);
    let mut hashes: Vec<(usize, u64, f64)> = std::thread::scope(|s| {
        let lane = move || {
            let mut done = Vec::new();
            while let Some(&i) = order.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let start = Instant::now();
                let (data_type, column) = all[i].lock().unwrap().take().unwrap();
                let hash = encoded(data_type, column);
                done.push((i, hash, start.elapsed().as_secs_f64()));
            }
            done
        };
        let lanes: Vec<_> = (0..threads).map(|_| s.spawn(lane)).collect();
        lanes.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    let encoded = start.elapsed().as_secs_f64();
    hashes.sort_unstable_by_key(|(i, ..)| *i);
    if std::env::var_os("COLUMNS_TOO").is_some() {
        for (i, hash, seconds) in &hashes {
            println!(
                "  column {i}: {seconds:.3} s, {} distinct, {hash:016x}",
                distinct[*i]
            );
        }
    }
    let hash = hashes.iter().fold(0u64, |h, (_, one, _)| {
        (h.rotate_left(7) ^ one).wrapping_mul(0x0100_0000_01b3)
    });
    let (cpu, peak) = usage().unwrap_or((f64::NAN, f64::NAN));
    println!(
        "{loaded:.3} s, encoded {encoded:.3} s, cpu {cpu:.2} s, peak {peak:.0} MB ({load_peak:.0} loaded), {} \
         columns, {rows} rows, checksum {hash:016x}",
        hashes.len()
    );
    Ok(())
}

fn asked(query: &str, opts: &SourceOptions) -> Result<(), String> {
    let mut all: Vec<(DataType, GrowingColumn)> = Vec::new();
    let start = Instant::now();
    let mut sink = |c: Chunk| {
        if all.is_empty() {
            let empty = |c: &bicraft_data::ChunkColumn| (c.data_type, GrowingColumn::default());
            all = c.columns().iter().map(empty).collect();
        }
        let pairs = all.iter_mut().zip(c.into_columns()).collect();
        bicraft_scan::pool::each(pairs, |i, (to, c): (&mut (DataType, GrowingColumn), _)| {
            let start = Instant::now();
            c.values.grow(&mut to.1, false, &on_pool).unwrap();
            APPENDED[i % APPENDED.len()].fetch_add(start.elapsed().as_nanos() as u64, Relaxed);
        });
        Ok(())
    };
    if let Chunked::Whole(_) = load_m_chunks(query, opts, &mut sink).map_err(|e| e.to_string())? {
        return Err("the query is not read by columns".into());
    }
    let read = start.elapsed().as_secs_f64();
    let read_cpu = usage().map_or(f64::NAN, |u| u.0);
    let mut columns = Vec::new();
    for (_, c) in numbered(all) {
        let (distinct, rows) = (c.distinct_len(), c.codes().len());
        let (values, codes) = c.into_parts();
        // (the evaluator holds them so)
        let codes = codes.into_flat().unwrap_or_else(|codes| {
            bicraft_scan::pool::filled(codes.len(), |from, out| codes.copy_to(from, out))
        });
        columns.push((distinct, rows, (values, codes)));
    }
    let done = start.elapsed().as_secs_f64();
    let (cpu, peak) = usage().unwrap_or((f64::NAN, f64::NAN));
    let mut hash = 0u64;
    let mut add = |n: u64| hash = (hash.rotate_left(7) ^ n).wrapping_mul(0x0100_0000_01b3);
    for (i, (distinct, _, (values, codes))) in columns.iter().enumerate() {
        codes.iter().for_each(|c| add(u64::from(*c)));
        let text = match values {
            bicraft_vertipaq::Parts::Cells(v) => format!("{v:?}"),
            bicraft_vertipaq::Parts::Texts(t) => format!("{:?}", t.cells()),
            bicraft_vertipaq::Parts::Numbers(n) => format!("{:?}", n.cells()),
        };
        text.bytes().for_each(|b| add(u64::from(b)));
        if std::env::var_os("COLUMNS_TOO").is_some() {
            let s = APPENDED[i % APPENDED.len()].load(Relaxed) as f64 / 1e9;
            println!("  column {i}: {s:.3} s, {distinct} distinct");
        }
    }
    let rows = columns.first().map_or(0, |c| c.1);
    println!(
        "{done:.3} s ({read:.3} read), cpu {cpu:.2} s ({read_cpu:.2} read), peak {peak:.0} MB, {} columns, {rows} rows, \
         checksum {hash:016x}",
        columns.len()
    );
    Ok(())
}

/// A hash of the files of a column and of its hierarchy.
fn encoded(data_type: DataType, mut column: CodedColumn) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let logical = match data_type {
        DataType::Int64 => LogicalType::Int64,
        DataType::Double => LogicalType::Double,
        DataType::Decimal => LogicalType::Decimal,
        DataType::DateTime => LogicalType::DateTime,
        DataType::Boolean => LogicalType::Boolean,
        _ => LogicalType::String,
    };
    let mut at = Instant::now();
    let many = column.distinct_len() > 1 << 19;
    let mut stage = |name: &str| {
        if std::env::var_os("COLUMNS_TOO").is_some() && many {
            println!("    {name} {:.3} s", at.elapsed().as_secs_f64());
        }
        at = Instant::now();
    };
    let text = TextStorage::for_culture("en-US", true);
    if logical == LogicalType::String {
        column = column.canonicalize(&text).unwrap();
    }
    stage("canonical");
    let run = |n: usize, task: &(dyn Fn(usize) + Sync)| {
        (0..n).for_each(task);
        true
    };
    let options = EncodeOptions::default();
    let enc = encode_coded_on(&column, logical, &options, &run).unwrap();
    stage("files");
    let blank = column.first_row(0).is_some();
    let h = if let Some(texts) = column.pool() {
        let places = text_places(texts, &Collation::for_culture("en-US"));
        build_text_hierarchy(texts, places, blank).unwrap()
    } else {
        let pairs = enc.ids.iter().zip(column.distinct()).skip(usize::from(!blank));
        let mut entries: Vec<(u32, CellValue)> = pairs.map(|(id, v)| (*id, v.clone())).collect();
        // values stored as one (0 and -0) have one id
        if !entries.is_sorted_by(|a, b| a.0 < b.0) {
            let mut seen = std::collections::HashSet::new();
            entries.retain(|(id, _)| seen.insert(*id));
        }
        stage("entries");
        let options = AttributeHierarchyOptions {
            sort_by: None,
            id_to_pos: enc.stats.kind == EncodingKind::Hash,
        };
        build_attribute_hierarchy_with(&entries, &Collation::for_culture("en-US"), &options).unwrap()
    };
    stage("hierarchy");
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (enc.idf, enc.idfmeta, enc.dictionary, enc.hidx, h.members()).hash(&mut hash);
    hash.finish()
}

fn report(start: Instant, chunks: &[Chunk]) {
    let seconds = start.elapsed().as_secs_f64();
    let (cpu, peak) = usage().unwrap_or((f64::NAN, f64::NAN));
    let rows: usize = chunks.iter().map(Chunk::row_count).sum();
    let (mut ints, mut amount, mut days, mut blanks) = (0i64, 0f64, 0f64, 0usize);
    // the texts in the order of the rows, and every value in the order of its column's
    let mut texts = 0u64;
    let mut each: Vec<u64> = Vec::new();
    for chunk in chunks {
        each.resize(chunk.columns().len(), 0);
        for (c, each) in chunk.columns().iter().zip(&mut each) {
            for v in (0..chunk.row_count()).filter_map(|i| c.values.get(i)) {
                let bits = match &v {
                    CellValue::Null => 1,
                    CellValue::Bool(b) => 2 + u64::from(*b),
                    CellValue::Int(i) | CellValue::Decimal(i) => (*i as u64).rotate_left(8) ^ 5,
                    CellValue::Real(x) | CellValue::DateTime(x) => x.to_bits(),
                    CellValue::Text(t) => t.len() as u64,
                };
                *each = (each.rotate_left(5) ^ bits).wrapping_mul(0x517c_c1b7_2722_0a95);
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
         cells, {rows} rows, checksum {ints} {amount:.2} {days} {blanks} {texts:x} {:x}",
        coded(chunks),
        chunks.len(),
        each.iter().fold(0u64, |h, one| h.rotate_left(9) ^ one)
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

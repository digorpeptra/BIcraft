//! `cargo xtask bench recent gen|run`: the speed of features that so far had only functional
//! tests (docs/dev/benches.md, *Recent features*): PostgreSQL in DirectQuery and
//! import, refresh per connector, the Power Query editor's step preview and column profile, and
//! the PDF and data exports.
//!
//! - `gen --rows N --out DIR`: the engine bench's star schema (`engine-bench gen`: `Ventes` N rows,
//!   `Produit` 1,000, seeded), plus `Ventes.parquet`, `Ventes.json` and `Ventes.xlsx` with the
//!   same rows (the last two when N fits a worksheet), `postgres.sql`, which loads `Ventes` and
//!   `Produit` into a PostgreSQL database (`cd DIR && psql -d DB -f postgres.sql`), and
//!   `mysql.sql`, the same for MySQL (`cd DIR && mysql --local-infile=1 -D DB < mysql.sql`), and
//!   `sqlserver.sql`, for SQL Server (`sqlcmd -d DB -v DIR=FOLDER -i sqlserver.sql`, FOLDER being where the
//!   server itself finds the CSV files).
//! - `run --data DIR [--pg HOST:PORT/DB] [--mysql HOST:PORT/DB] [--sqlserver HOST:PORT/DB] [--runs 5]
//!   [--filter TEXT] [--json PATH]`: each case in a fresh process (`one`), so its peak memory is its own: one
//!   untimed warm-up, then `--runs` timed runs, median, minimum and maximum; a case fails when a
//!   timed run is far faster than its warm-up, so did not redo its work (`check_runs` in
//!   bench.rs), or a refresh loaded no rows. `navigate.excel`, whose process keeps what it
//!   learnt of the sheet, runs each time in a process of its own. The PostgreSQL cases
//!   run with `--pg` only, the MySQL ones with `--mysql` only, the SQL Server ones with
//!   `--sqlserver` only; credentials come from `BICRAFT_POSTGRESQL_USER` / `_PASSWORD`,
//!   `BICRAFT_MYSQL_USER` / `_PASSWORD` and `BICRAFT_SQLSERVER_USER` / `_PASSWORD`, the
//!   certificate check from `…_CA_FILE` or `…_TRUST_SERVER_CERTIFICATE`, as for the engine.
//!   Each case first waits up to `--quiet-wait` minutes (30) for a quiet machine: no compiler,
//!   linker or test runner running and the CPU under 15 % over 10 s (`bench::wait_quiet`); a case
//!   that started on a busy machine, or saw a build start, says `BUSY MACHINE` in its note and
//!   `busy` in its JSON (a DirectQuery case took 20 s beside other agents' builds on
//!   2026-12-08, 2 s on a quiet machine).
//!
//! Every case drives the engine through `Session::execute`, as the CLI, the MCP server and the
//! app do; only the command (or, for DirectQuery, the snapshot that evaluates the visual) is
//! timed, its setup is not.

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use bicraft_engine::{Session, SnapshotLimits};
use serde_json::{Value, json};

pub const USAGE: &str = "\
usage: cargo xtask bench recent <step>   (docs/dev/benches.md, Recent features)
  gen --rows N --out DIR          star schema CSV files, Ventes.parquet, Ventes.json and
                                  Ventes.xlsx (up to 1,048,575 rows), postgres.sql (load with psql
                                  from DIR), mysql.sql (load with mysql --local-infile=1 from DIR),
                                  sqlserver.sql (load with sqlcmd -v DIR=the folder as the server sees it)
  extra --out DIR                 Ventes.parquet, mysql.sql and sqlserver.sql from an existing DIR/Ventes.csv
  run --data DIR [--pg HOST:PORT/DB] [--mysql HOST:PORT/DB] [--sqlserver HOST:PORT/DB]
      [--app BIN_DIR] [--runs 5] [--filter TEXT] [--json PATH] [--quiet-wait MINUTES] [--list]
                                  every case in a fresh process: warm-up, then medians; --app:
                                  the folder of the release bicraft and bicraft-cli (startup
                                  cases; startup.pbix opens DIR/bench.pbix); each case waits up
                                  to --quiet-wait minutes (30) for a quiet machine, and one run
                                  beside other builds is marked BUSY MACHINE";

/// The fact's columns and their M types (the engine bench's `Ventes`).
const VENTES: &[(&str, &str)] = &[
    ("Date", "type date"),
    ("ProduitKey", "Int64.Type"),
    ("MagasinKey", "Int64.Type"),
    ("ClientKey", "Int64.Type"),
    ("Quantite", "Int64.Type"),
    ("Montant", "Currency.Type"),
];
const PRODUIT: &[(&str, &str)] = &[
    ("ProduitKey", "Int64.Type"),
    ("Produit", "type text"),
    ("Categorie", "type text"),
    ("SousCategorie", "type text"),
    ("PrixCatalogue", "Currency.Type"),
];
const MAGASIN: &[(&str, &str)] = &[
    ("MagasinKey", "Int64.Type"),
    ("Magasin", "type text"),
    ("Region", "type text"),
];

/// Most data rows a worksheet holds (1,048,576 rows, one for the headers).
const SHEET_ROWS: u64 = 1_048_575;
/// Long enough for the 10 M-row cases.
const TIMEOUT_MS: u64 = 600_000;

/// The cases, in the order `run` runs them: (name, what it needs).
const CASES: &[(&str, Need)] = &[
    ("navigate.csv", Need::Files),
    ("navigate.excel", Need::Excel),
    ("navigate.pg", Need::Pg),
    ("navigate.mysql", Need::MySql),
    ("preview.pg", Need::Pg),
    ("refresh.csv", Need::Files),
    ("refresh.excel", Need::Excel),
    ("refresh.json", Need::Json),
    ("refresh.parquet", Need::Parquet),
    ("refresh.pg", Need::Pg),
    ("refresh.mysql", Need::MySql),
    ("dq.pg.grouped", Need::Pg),
    ("dq.pg.rows", Need::Pg),
    ("dq.pg.sumx", Need::Pg),
    ("dq.pg.related", Need::Pg),
    ("dq.pg.filter", Need::Pg),
    ("dq.mysql.grouped", Need::MySql),
    ("dq.mysql.rows", Need::MySql),
    ("dq.mysql.sumx", Need::MySql),
    ("dq.mysql.related", Need::MySql),
    ("dq.mysql.filter", Need::MySql),
    ("dq.sqlserver.grouped", Need::SqlServer),
    ("dq.sqlserver.rows", Need::SqlServer),
    ("dq.sqlserver.sumx", Need::SqlServer),
    ("dq.sqlserver.related", Need::SqlServer),
    ("dq.sqlserver.filter", Need::SqlServer),
    ("editor.csv.first", Need::Files),
    ("editor.csv.middle", Need::Files),
    ("editor.csv.last", Need::Files),
    ("editor.pg.first", Need::Pg),
    ("editor.pg.middle", Need::Pg),
    ("editor.pg.last", Need::Pg),
    ("profile.csv", Need::Files),
    ("profile.pg", Need::Pg),
    ("export.pdf", Need::Files),
    ("export.data.csv", Need::Files),
    ("export.data.xlsx", Need::Files),
    ("export.data.measure", Need::Files),
    ("export.data.measure_sorted", Need::Files),
    ("export.data.measure_iterator", Need::Files),
    ("export.data.measure_iterator_xlsx", Need::Files),
    ("export.data.measure_conditions", Need::Files),
    ("export.data.measure_time", Need::Files),
    ("export.data.measure_time_crossed", Need::Files),
    ("export.data.measure_time_sorted", Need::Files),
    ("interact.slicer", Need::Files),
    ("startup.empty", Need::App),
    ("startup.pbix", Need::AppPbix),
];

/// The cases whose work the process keeps for the next run, which a fresh session does not
/// clear: each run is the first one of a process of its own ([`cold_case`]). `navigate.excel`:
/// the sheet's used range, kept per part's content for the whole process (G138).
const COLD: &[&str] = &["navigate.excel"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    Files,
    Excel,
    Json,
    Parquet,
    Pg,
    MySql,
    SqlServer,
    App,
    AppPbix,
}

fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let rest = args.get(1..).unwrap_or(&[]);
    match args.first().map(String::as_str) {
        Some("gen") => gen_data(rest),
        Some("extra") => {
            let out = opt(rest, "--out").ok_or("extra: --out is required")?;
            let dir = crate::engine_bench::plain_dir(Path::new(out))?;
            write_parquet(&dir)?;
            write_mysql_sql(&dir)?;
            write_sqlserver_sql(&dir)
        }
        Some("run") => run(rest),
        Some("one") => one(rest),
        _ => Err(USAGE.into()),
    }
}

// ---------------------------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------------------------

fn gen_data(args: &[String]) -> Result<(), String> {
    let rows_text = opt(args, "--rows").ok_or("gen: --rows is required")?;
    let rows: u64 = rows_text.parse().map_err(|e| format!("--rows: {e}"))?;
    let out = opt(args, "--out").ok_or("gen: --out is required")?;
    let a: Vec<String> = ["gen", "--rows", rows_text, "--out", out]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    crate::engine_bench::cmd(&a)?;
    let dir = crate::engine_bench::plain_dir(Path::new(out))?;
    let t0 = Instant::now();
    write_parquet(&dir)?;
    let written = if rows <= SHEET_ROWS {
        write_json(&dir)?;
        write_xlsx(&dir)?;
        "Ventes.parquet, Ventes.json, Ventes.xlsx, postgres.sql, mysql.sql, sqlserver.sql"
    } else {
        eprintln!("{rows} rows: no Ventes.json or Ventes.xlsx (more than a worksheet holds)");
        "Ventes.parquet, postgres.sql, mysql.sql, sqlserver.sql"
    };
    write_postgres_sql(&dir)?;
    write_mysql_sql(&dir)?;
    write_sqlserver_sql(&dir)?;
    eprintln!(
        "{written} in {} ({:.1} s)",
        dir.display(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

/// The fields of each data line of `Ventes.csv`.
fn ventes_lines(dir: &Path, mut each: impl FnMut(&[&str]) -> Result<(), String>) -> Result<(), String> {
    let path = dir.join("Ventes.csv");
    let f = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    for (i, line) in BufReader::with_capacity(1 << 20, f).lines().enumerate() {
        let line = line.map_err(|e| format!("{}: {e}", path.display()))?;
        if i == 0 || line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != VENTES.len() {
            return Err(format!(
                "{}: line {} has {} fields",
                path.display(),
                i + 1,
                fields.len()
            ));
        }
        each(&fields)?;
    }
    Ok(())
}

/// `Ventes.json`: a list of records, the date as text, the numbers as numbers.
fn write_json(dir: &Path) -> Result<(), String> {
    let path = dir.join("Ventes.json");
    let f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut w = BufWriter::with_capacity(1 << 20, f);
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    w.write_all(b"[").map_err(err)?;
    let mut first = true;
    let mut s = String::with_capacity(160);
    ventes_lines(dir, |f| {
        s.clear();
        if !first {
            s.push_str(",\n");
        }
        first = false;
        s.push('{');
        for (k, ((name, _), v)) in VENTES.iter().zip(f).enumerate() {
            if k > 0 {
                s.push(',');
            }
            if k == 0 {
                let _ = write!(s, "\"{name}\":\"{v}\"");
            } else {
                let _ = write!(s, "\"{name}\":{v}");
            }
        }
        s.push('}');
        w.write_all(s.as_bytes()).map_err(err)
    })?;
    w.write_all(b"]\n").map_err(err)?;
    w.flush().map_err(err)
}

/// `Ventes.parquet`: BIcraft's own Parquet writer, uncompressed, one row group per 1,048,576 rows,
/// pages of 65,536 rows: `Date` an `INT32` `DATE`, the keys and `Quantite` `INT32`, `Montant` an
/// `INT64` `DECIMAL(18, 2)`.
fn write_parquet(dir: &Path) -> Result<(), String> {
    use bicraft_parquet::write::{Column, File, Logical};
    let mut cols: [Vec<Option<i32>>; 5] = Default::default();
    let mut montant: Vec<Option<i64>> = Vec::new();
    ventes_lines(dir, |f| {
        let date = f.first().copied().unwrap_or_default();
        let mut ymd = date.split('-').map(|p| p.parse::<i64>().unwrap_or(1));
        let (y, m, d) = (
            ymd.next().unwrap_or(1),
            ymd.next().unwrap_or(1),
            ymd.next().unwrap_or(1),
        );
        // Parquet counts days from 1970-01-01, the serial from 1899-12-30 (25,569 days before)
        let days = bicraft_locale::calendar::serial_from_civil(y, m, d) - 25_569;
        cols[0].push(i32::try_from(days).ok());
        for (k, col) in cols.iter_mut().enumerate().skip(1) {
            col.push(f.get(k).and_then(|v| v.parse().ok()));
        }
        let cents = f.get(5).and_then(|v| {
            let (units, frac) = v.split_once('.').unwrap_or((v, ""));
            let frac = format!("{frac:0<2}");
            format!("{units}{}", frac.get(..2)?).parse::<i64>().ok()
        });
        montant.push(cents);
        Ok(())
    })?;
    let mut file = File::new().page_rows(65_536);
    for ((name, _), v) in VENTES.iter().zip(cols) {
        let c = Column::int32(name, v);
        file = file.column(if *name == "Date" {
            c.logical(Logical::Date)
        } else {
            c
        });
    }
    file = file.column(Column::int64("Montant", montant).logical(Logical::Decimal {
        scale: 2,
        precision: 18,
    }));
    let path = dir.join("Ventes.parquet");
    std::fs::write(&path, file.to_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Column letters of a 0-based index (A … Z, AA …).
fn col_letters(mut i: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    out.reverse();
    String::from_utf8_lossy(&out).into_owned()
}

/// `Ventes.xlsx`: one sheet `Ventes`, a header row of inline strings, dates as serial numbers in
/// a date format, the other values as numbers.
fn write_xlsx(dir: &Path) -> Result<(), String> {
    use zip::write::SimpleFileOptions;
    let mut sheet = Vec::with_capacity(64 << 20);
    sheet.extend_from_slice(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet \
          xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\">",
    );
    for (k, (name, _)) in VENTES.iter().enumerate() {
        let _ = write!(
            sheet,
            "<c r=\"{}1\" t=\"inlineStr\"><is><t>{name}</t></is></c>",
            col_letters(k)
        );
    }
    sheet.extend_from_slice(b"</row>");
    let mut r = 1u64;
    ventes_lines(dir, |f| {
        r += 1;
        let _ = write!(sheet, "<row r=\"{r}\">");
        for (k, v) in f.iter().enumerate() {
            let c = col_letters(k);
            if k == 0 {
                let mut ymd = v.split('-').map(|p| p.parse::<i64>().unwrap_or(1));
                let (y, m, d) = (
                    ymd.next().unwrap_or(1),
                    ymd.next().unwrap_or(1),
                    ymd.next().unwrap_or(1),
                );
                let serial = bicraft_locale::calendar::serial_from_civil(y, m, d);
                let _ = write!(sheet, "<c r=\"{c}{r}\" s=\"1\"><v>{serial}</v></c>");
            } else {
                let _ = write!(sheet, "<c r=\"{c}{r}\"><v>{v}</v></c>");
            }
        }
        sheet.extend_from_slice(b"</row>");
        Ok(())
    })?;
    sheet.extend_from_slice(b"</sheetData></worksheet>");
    let parts: [(&str, &[u8]); 6] = [
        (
            "[Content_Types].xml",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types \
              xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default \
              Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
              <Default Extension=\"xml\" ContentType=\"application/xml\"/><Override \
              PartName=\"/xl/workbook.xml\" \
              ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
              <Override PartName=\"/xl/worksheets/sheet1.xml\" \
              ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\
              <Override PartName=\"/xl/styles.xml\" \
              ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>",
        ),
        (
            "_rels/.rels",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships \
              xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship \
              Id=\"rId1\" \
              Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
              Target=\"xl/workbook.xml\"/></Relationships>",
        ),
        (
            "xl/workbook.xml",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook \
              xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
              xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>\
              <sheet name=\"Ventes\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships \
              xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship \
              Id=\"rId1\" \
              Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" \
              Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" \
              Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" \
              Target=\"styles.xml\"/></Relationships>",
        ),
        (
            "xl/styles.xml",
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet \
              xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\">\
              <font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"1\"><fill>\
              <patternFill patternType=\"none\"/></fill></fills><borders count=\"1\"><border/></borders>\
              <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/>\
              </cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" \
              borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"14\" fontId=\"0\" fillId=\"0\" borderId=\"0\" \
              xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>",
        ),
        ("xl/worksheets/sheet1.xml", &sheet),
    ];
    let path = dir.join("Ventes.xlsx");
    let f = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = zip::ZipWriter::new(BufWriter::new(f));
    let o = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let err = |e: String| format!("{}: {e}", path.display());
    for (name, bytes) in parts {
        z.start_file(name, o).map_err(|e| err(e.to_string()))?;
        z.write_all(bytes).map_err(|e| err(e.to_string()))?;
    }
    z.finish().map_err(|e| err(e.to_string()))?;
    Ok(())
}

/// `postgres.sql`: `public.ventes` and `public.produit` with the CSV files' column names, loaded
/// with psql's client-side copy from the folder psql runs in.
fn write_postgres_sql(dir: &Path) -> Result<(), String> {
    let sql = "\
DROP TABLE IF EXISTS public.ventes;
DROP TABLE IF EXISTS public.produit;
CREATE TABLE public.produit (\"ProduitKey\" integer PRIMARY KEY, \"Produit\" text, \"Categorie\" text,
  \"SousCategorie\" text, \"PrixCatalogue\" numeric(19,4));
CREATE TABLE public.ventes (\"Date\" date, \"ProduitKey\" integer, \"MagasinKey\" integer,
  \"ClientKey\" integer, \"Quantite\" integer, \"Montant\" numeric(19,4));
\\copy public.produit FROM 'Produit.csv' WITH (FORMAT csv, HEADER true)
\\copy public.ventes FROM 'Ventes.csv' WITH (FORMAT csv, HEADER true)
ANALYZE public.produit;
ANALYZE public.ventes;
";
    std::fs::write(dir.join("postgres.sql"), sql).map_err(|e| format!("postgres.sql: {e}"))
}

/// `mysql.sql`: `ventes` and `produit` with the CSV files' column names, loaded with the mysql
/// client's local file load from the folder it runs in (the server needs `local_infile=1`).
fn write_mysql_sql(dir: &Path) -> Result<(), String> {
    let sql = "\
DROP TABLE IF EXISTS ventes;
DROP TABLE IF EXISTS produit;
CREATE TABLE produit (ProduitKey int PRIMARY KEY, Produit text, Categorie text, SousCategorie text,
  PrixCatalogue decimal(19,4));
CREATE TABLE ventes (`Date` date, ProduitKey int, MagasinKey int, ClientKey int, Quantite int,
  Montant decimal(19,4));
LOAD DATA LOCAL INFILE 'Produit.csv' INTO TABLE produit FIELDS TERMINATED BY ',' \
OPTIONALLY ENCLOSED BY '\"' LINES TERMINATED BY '\\n' IGNORE 1 LINES;
LOAD DATA LOCAL INFILE 'Ventes.csv' INTO TABLE ventes FIELDS TERMINATED BY ',' \
LINES TERMINATED BY '\\n' IGNORE 1 LINES;
ANALYZE TABLE produit, ventes;
";
    std::fs::write(dir.join("mysql.sql"), sql).map_err(|e| format!("mysql.sql: {e}"))
}

/// `sqlserver.sql`: the same in the schema `dbo`. The server reads the CSV files itself, in the folder `sqlcmd`
/// is told (`-v DIR=…`).
fn write_sqlserver_sql(dir: &Path) -> Result<(), String> {
    let sql = "\
DROP TABLE IF EXISTS dbo.ventes;
DROP TABLE IF EXISTS dbo.produit;
CREATE TABLE dbo.produit (ProduitKey int PRIMARY KEY, Produit nvarchar(200), Categorie nvarchar(200),
  SousCategorie nvarchar(200), PrixCatalogue decimal(19,4));
CREATE TABLE dbo.ventes ([Date] date, ProduitKey int, MagasinKey int, ClientKey int, Quantite int,
  Montant decimal(19,4));
BULK INSERT dbo.produit FROM '$(DIR)/Produit.csv'
  WITH (FORMAT = 'CSV', FIRSTROW = 2, ROWTERMINATOR = '0x0a');
BULK INSERT dbo.ventes FROM '$(DIR)/Ventes.csv'
  WITH (FORMAT = 'CSV', FIRSTROW = 2, ROWTERMINATOR = '0x0a', TABLOCK);
UPDATE STATISTICS dbo.produit;
UPDATE STATISTICS dbo.ventes;
";
    std::fs::write(dir.join("sqlserver.sql"), sql).map_err(|e| format!("sqlserver.sql: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Runner
// ---------------------------------------------------------------------------------------------

fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--list") {
        for (name, _) in CASES {
            println!("{name}");
        }
        return Ok(());
    }
    let data = opt(args, "--data").ok_or("run: --data DIR is required")?;
    let data = crate::engine_bench::plain_dir(Path::new(data))?;
    let pg = opt(args, "--pg");
    let mysql = opt(args, "--mysql");
    let sqlserver = opt(args, "--sqlserver");
    let app = opt(args, "--app");
    let runs = opt(args, "--runs").unwrap_or("5");
    let filter = opt(args, "--filter").map(str::to_ascii_lowercase);
    let quiet_wait: u64 = opt(args, "--quiet-wait")
        .unwrap_or("30")
        .parse()
        .map_err(|e| format!("--quiet-wait: {e}"))?;
    let quiet_wait = std::time::Duration::from_secs(quiet_wait.saturating_mul(60));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for (name, need) in CASES {
        if filter.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        let missing = match need {
            Need::Pg if pg.is_none() => Some("no --pg"),
            Need::MySql if mysql.is_none() => Some("no --mysql"),
            Need::SqlServer if sqlserver.is_none() => Some("no --sqlserver"),
            Need::Parquet if !data.join("Ventes.parquet").is_file() => Some("no Ventes.parquet"),
            Need::Excel if !data.join("Ventes.xlsx").is_file() => Some("no Ventes.xlsx"),
            Need::Json if !data.join("Ventes.json").is_file() => Some("no Ventes.json"),
            Need::App | Need::AppPbix if app.is_none() => Some("no --app"),
            Need::AppPbix if !data.join("bench.pbix").is_file() => Some("no bench.pbix"),
            _ => None,
        };
        if let Some(why) = missing {
            eprintln!("{name}: skipped ({why})");
            continue;
        }
        let one = |runs: &str| -> Result<Value, String> {
            let mut c = Command::new(&exe);
            c.args(["bench", "recent", "one", "--case", name, "--runs", runs]);
            c.arg("--data").arg(&data);
            if let Some(pg) = pg {
                c.args(["--pg", pg]);
            }
            if let Some(mysql) = mysql {
                c.args(["--mysql", mysql]);
            }
            if let Some(sqlserver) = sqlserver {
                c.args(["--sqlserver", sqlserver]);
            }
            if let Some(app) = app {
                c.args(["--app", app]);
            }
            let out = c.output().map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out.stdout);
            Ok(match text.lines().last().map(serde_json::from_str::<Value>) {
                Some(Ok(v)) => v,
                _ => {
                    json!({"case": name, "error": format!("{} {}", text.trim(), String::from_utf8_lossy(&out.stderr).trim())})
                }
            })
        };
        let quiet = crate::bench::wait_quiet(quiet_wait);
        let mut v = if COLD.contains(name) {
            cold_case(name, runs, one)?
        } else {
            one(runs)?
        };
        // a figure taken beside other builds is flagged, never passed for a quiet one
        let after = crate::bench::builds_running();
        let busy = match (&quiet, after.is_empty()) {
            (Err(why), _) => Some(why.clone()),
            (Ok(_), false) => Some(format!("builds started during the case: {}", after.join(", "))),
            (Ok(_), true) => None,
        };
        v["machine"] = json!(quiet.as_ref().unwrap_or_else(|e| e));
        if let Some(why) = busy {
            let note = v["note"].as_str().unwrap_or_default().to_string();
            v["note"] = json!(format!("BUSY MACHINE ({why}); {note}"));
            v["busy"] = json!(why);
        }
        eprintln!("{v}");
        results.push(v);
    }
    eprintln!(
        "\n| Case | Median | Min | Max | Warm-up | Peak memory | Note |\n|---|---:|---:|---:|---:|---:|---|"
    );
    for v in &results {
        let s = |k: &str| v[k].as_f64().map_or("-".to_string(), crate::bench::fmt_secs);
        eprintln!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            v["case"].as_str().unwrap_or("?"),
            s("median_s"),
            s("min_s"),
            s("max_s"),
            s("warmup_s"),
            v["peak_mb"]
                .as_f64()
                .map_or("-".to_string(), |m| format!("{m:.0} MB")),
            v["note"].as_str().or(v["error"].as_str()).unwrap_or("")
        );
    }
    let summary = json!({"data": data, "pg": pg.is_some(), "mysql": mysql.is_some(), "sqlserver": sqlserver.is_some(), "machine": crate::bench::machine_info(),
        "cases": results});
    if let Some(path) = opt(args, "--json") {
        let text = serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
    }
    Ok(())
}

/// A [`COLD`] case: `runs` + 1 processes that each time its first run only (`one --runs 0`),
/// the first process standing for the warm-up; the peak is the largest of the processes'.
fn cold_case(
    name: &str,
    runs: &str,
    mut one: impl FnMut(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    let n: usize = runs.parse().map_err(|e| format!("--runs: {e}"))?;
    let (mut warm, mut secs, mut peak, mut note) = (None, Vec::new(), None::<f64>, Value::Null);
    for i in 0..=n.max(1) {
        let v = one("0")?;
        let Some(t) = v["warmup_s"].as_f64() else {
            return Ok(v);
        };
        eprintln!("  process {i}: {}", crate::bench::fmt_secs(t));
        if i == 0 {
            warm = Some(t);
        } else {
            secs.push(t);
        }
        if let Some(p) = v["peak_mb"].as_f64() {
            peak = Some(peak.map_or(p, |q| q.max(p)));
        }
        note = v["note"].clone();
    }
    let warm = warm.unwrap_or_default();
    if let Err(e) = crate::bench::check_runs(warm, &secs) {
        return Ok(json!({"case": name, "error": e}));
    }
    secs.sort_by(f64::total_cmp);
    Ok(json!({
        "case": name,
        "runs": secs.len(),
        "warmup_s": warm,
        "median_s": secs.get(secs.len() / 2),
        "min_s": secs.first(),
        "max_s": secs.last(),
        "samples_s": secs,
        "peak_mb": peak,
        "note": format!("a process per run; {}", note.as_str().unwrap_or("")),
    }))
}

/// One case in this process: a warm-up, then the timed runs; prints one JSON line.
fn one(args: &[String]) -> Result<(), String> {
    let case = opt(args, "--case").ok_or("one: --case is required")?;
    let data = PathBuf::from(opt(args, "--data").ok_or("one: --data is required")?);
    let runs: usize = opt(args, "--runs")
        .unwrap_or("5")
        .parse()
        .map_err(|e| format!("--runs: {e}"))?;
    let server = |name: &str| -> Result<Option<Pg>, String> {
        match opt(args, name) {
            Some(p) => {
                let (server, db) = p
                    .rsplit_once('/')
                    .ok_or_else(|| format!("{name}: expected HOST:PORT/DATABASE"))?;
                Ok(Some(Pg {
                    server: server.to_string(),
                    db: db.to_string(),
                }))
            }
            None => Ok(None),
        }
    };
    let pg = server("--pg")?;
    let mysql = server("--mysql")?;
    let sqlserver = server("--sqlserver")?;
    let work = data.join(format!("work-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let ctx = Ctx {
        data,
        work: work.clone(),
        pg,
        mysql,
        sqlserver,
        app: opt(args, "--app").map(PathBuf::from),
    };
    let result = run_case(&ctx, case, runs);
    let _ = std::fs::remove_dir_all(&work);
    let mut v = result?;
    v["case"] = json!(case);
    v["peak_mb"] = json!(crate::csv_bench::peak_mb());
    println!("{v}");
    Ok(())
}

/// A database server (`--pg`, `--mysql`, `--sqlserver`).
struct Pg {
    server: String,
    db: String,
}

struct Ctx {
    data: PathBuf,
    work: PathBuf,
    pg: Option<Pg>,
    mysql: Option<Pg>,
    sqlserver: Option<Pg>,
    /// The folder of the release `bicraft` and `bicraft-cli` binaries (`--app`).
    app: Option<PathBuf>,
}

impl Ctx {
    fn root(&self) -> String {
        self.data.display().to_string()
    }

    fn pg(&self) -> Result<&Pg, String> {
        self.pg.as_ref().ok_or_else(|| "this case needs --pg".to_string())
    }

    fn mysql(&self) -> Result<&Pg, String> {
        self.mysql
            .as_ref()
            .ok_or_else(|| "this case needs --mysql".to_string())
    }

    fn sqlserver(&self) -> Result<&Pg, String> {
        self.sqlserver
            .as_ref()
            .ok_or_else(|| "this case needs --sqlserver".to_string())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.data.join(name)
    }
}

/// One warm-up, then `runs` runs of `f`, which returns the seconds it timed and a note; with
/// `runs` 0, the warm-up alone (a [`COLD`] case's process).
fn timed(runs: usize, mut f: impl FnMut(usize) -> Result<(f64, String), String>) -> Result<Value, String> {
    let (warm, warm_note) = f(0)?;
    eprintln!("  warm-up {}", crate::bench::fmt_secs(warm));
    if runs == 0 {
        return Ok(json!({"runs": 0, "warmup_s": warm, "note": warm_note}));
    }
    let mut secs = Vec::with_capacity(runs);
    let mut note = String::new();
    for i in 1..=runs.max(1) {
        let (t, n) = f(i)?;
        eprintln!("  run {i}: {} {n}", crate::bench::fmt_secs(t));
        secs.push(t);
        note = n;
    }
    crate::bench::check_runs(warm, &secs)?;
    secs.sort_by(f64::total_cmp);
    Ok(json!({
        "runs": secs.len(),
        "warmup_s": warm,
        "median_s": secs.get(secs.len() / 2),
        "min_s": secs.first(),
        "max_s": secs.last(),
        "samples_s": secs,
        "note": note,
    }))
}

fn exec(s: &mut Session, id: &str, p: Value) -> Result<Value, String> {
    s.execute(id, &p).map_err(|e| format!("{id}: {e}"))
}

/// Times one command.
fn time_exec(s: &mut Session, id: &str, p: Value) -> Result<(f64, Value), String> {
    let t0 = Instant::now();
    let r = exec(s, id, p)?;
    Ok((t0.elapsed().as_secs_f64(), r))
}

fn m_quote(s: &str) -> String {
    s.replace('"', "\"\"")
}

fn type_list(cols: &[(&str, &str)]) -> String {
    cols.iter()
        .map(|(c, t)| format!("{{\"{c}\", {t}}}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The import query of `Ventes` from one source (`csv`, `excel`, `json`, `parquet`, `pg`,
/// `mysql`, `sqlserver`).
fn ventes_m(ctx: &Ctx, source: &str) -> Result<String, String> {
    let file = |n: &str| m_quote(&ctx.file(n).display().to_string());
    Ok(match source {
        "csv" => crate::engine_bench::m_csv(&ctx.file("Ventes.csv"), VENTES),
        "excel" => format!(
            "let\n    Source = Excel.Workbook(File.Contents(\"{}\"), null, true),\n    \
             Ventes_Sheet = Source{{[Item=\"Ventes\",Kind=\"Sheet\"]}}[Data],\n    \
             Headers = Table.PromoteHeaders(Ventes_Sheet, [PromoteAllScalars=true]),\n    \
             Typed = Table.TransformColumnTypes(Headers, {{{}}})\nin\n    Typed",
            file("Ventes.xlsx"),
            type_list(VENTES)
        ),
        "json" => format!(
            "let\n    Source = Json.Document(File.Contents(\"{}\")),\n    \
             Records = Table.FromRecords(Source),\n    \
             Typed = Table.TransformColumnTypes(Records, {{{}}}, \"en-US\")\nin\n    Typed",
            file("Ventes.json"),
            type_list(VENTES)
        ),
        "parquet" => format!(
            "let\n    Source = Parquet.Document(File.Contents(\"{}\")),\n    \
             Typed = Table.TransformColumnTypes(Source, {{{{\"Montant\", Currency.Type}}}})\nin\n    Typed",
            file("Ventes.parquet")
        ),
        "pg" => pg_m(ctx.pg()?, "ventes"),
        "mysql" => mysql_m(ctx.mysql()?, "ventes"),
        "sqlserver" => sqlserver_m(ctx.sqlserver()?, "ventes"),
        other => return Err(format!("unknown source {other}")),
    })
}

/// The Navigator's query of a PostgreSQL table.
fn pg_m(pg: &Pg, table: &str) -> String {
    format!(
        "let\n    Source = PostgreSQL.Database(\"{}\", \"{}\"),\n    \
         public_{table} = Source{{[Schema=\"public\",Item=\"{table}\"]}}[Data]\nin\n    public_{table}",
        m_quote(&pg.server),
        m_quote(&pg.db)
    )
}

/// The Navigator's query of a MySQL table.
fn mysql_m(my: &Pg, table: &str) -> String {
    format!(
        "let\n    Source = MySQL.Database(\"{}\", \"{}\"),\n    \
         t_{table} = Source{{[Schema=\"{}\",Item=\"{table}\"]}}[Data]\nin\n    t_{table}",
        m_quote(&my.server),
        m_quote(&my.db),
        m_quote(&my.db)
    )
}

/// The Navigator's query of a SQL Server table, whose port follows a comma.
fn sqlserver_m(server: &Pg, table: &str) -> String {
    format!(
        "let\n    Source = Sql.Database(\"{}\", \"{}\"),\n    \
         dbo_{table} = Source{{[Schema=\"dbo\",Item=\"{table}\"]}}[Data]\nin\n    dbo_{table}",
        m_quote(&server.server.replace(':', ",")),
        m_quote(&server.db)
    )
}

fn connectors(source: &str) -> Value {
    match source {
        "pg" => json!(["postgresql"]),
        "mysql" => json!(["mysql"]),
        "sqlserver" => json!(["sqlserver"]),
        _ => json!([]),
    }
}

/// A model with `Ventes` from `source` and `Produit` (and `Magasin`, from the files) related to
/// it, with the measures the visuals use.
fn star_model(s: &mut Session, ctx: &Ctx, source: &str, magasin: bool) -> Result<(), String> {
    let root = ctx.root();
    exec(s, "model.new", json!({"name": "Recent", "culture": "en-US"}))?;
    exec(
        s,
        "table.import",
        json!({"name": "Ventes", "m": ventes_m(ctx, source)?, "data_root": root,
               "allow_connectors": connectors(source)}),
    )?;
    let produit = match source {
        "pg" => pg_m(ctx.pg()?, "produit"),
        "mysql" => mysql_m(ctx.mysql()?, "produit"),
        "sqlserver" => sqlserver_m(ctx.sqlserver()?, "produit"),
        _ => crate::engine_bench::m_csv(&ctx.file("Produit.csv"), PRODUIT),
    };
    exec(
        s,
        "table.import",
        json!({"name": "Produit", "m": produit, "data_root": root, "allow_connectors": connectors(source)}),
    )?;
    exec(
        s,
        "relationship.add",
        json!({"from": "Ventes[ProduitKey]", "to": "Produit[ProduitKey]"}),
    )?;
    if magasin {
        exec(
            s,
            "table.import",
            json!({"name": "Magasin", "m": crate::engine_bench::m_csv(&ctx.file("Magasin.csv"), MAGASIN),
                   "data_root": root}),
        )?;
        exec(
            s,
            "relationship.add",
            json!({"from": "Ventes[MagasinKey]", "to": "Magasin[MagasinKey]"}),
        )?;
    }
    for (name, dax) in [
        ("Total", "SUM(Ventes[Montant])"),
        ("Qte", "SUM(Ventes[Quantite])"),
        ("Lignes", "COUNTROWS(Ventes)"),
        // not sent to the source (an `ISBLANK` per row; an `IF` of a comparison is sent since
        // 2026-12-09): the fact's rows are read back
        (
            "Total rows",
            "SUMX(Ventes, IF(NOT ISBLANK(Ventes[Quantite]), Ventes[Montant]))",
        ),
        // sent as `SUM(Quantite * Montant)` in the `GROUP BY` (G141)
        ("Total SUMX", "SUMX(Ventes, Ventes[Quantite] * Ventes[Montant])"),
        // a filter argument on the fact's own column, which the row-by-row evaluator keeps the
        // rows of (G142)
        (
            "Total grosses",
            "CALCULATE(SUM(Ventes[Montant]), Ventes[Quantite] >= 2)",
        ),
        // a condition on a group's aggregated values, and `RELATED` in an iterator over the
        // fact, which the row-by-row evaluator streams too (G142)
        ("Prix moyen si", "IF([Total] > 100, [Total] / [Qte])"),
        (
            "Total catalogue",
            "SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[PrixCatalogue]))",
        ),
        // the rows an iterator takes are filtered: a `WHERE`, or a condition in the sum (G141)
        (
            "Total filtre",
            "SUMX(FILTER(Ventes, Ventes[Quantite] >= 2), Ventes[Quantite] * Ventes[Montant])",
        ),
        // time intelligence over the fact's date column: the general evaluator's values for an
        // export's first rows (G142)
        ("Total YTD", "TOTALYTD([Total], Ventes[Date])"),
        (
            "Total an passe",
            "CALCULATE([Total], SAMEPERIODLASTYEAR(Ventes[Date]))",
        ),
    ] {
        exec(
            s,
            "measure.add",
            json!({"table": "Ventes", "name": name, "expression": dax}),
        )?;
    }
    Ok(())
}

/// The first page's name.
fn first_page(s: &Session) -> Result<String, String> {
    s.report
        .as_ref()
        .and_then(|r| r.pages.first())
        .map(|p| p.name.clone())
        .ok_or_else(|| "the report has no page".to_string())
}

fn add_visual(s: &mut Session, page: &str, ty: &str, r: [i64; 4], fields: Value) -> Result<String, String> {
    let v = exec(
        s,
        "visual.add",
        json!({"page": page, "visual_type": ty, "x": r[0], "y": r[1], "width": r[2], "height": r[3],
               "fields": fields}),
    )?;
    v["visual"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("visual.add answered {v}"))
}

/// The data of visual `name` in a snapshot.
fn visual_data(snap: &Value, name: &str) -> Option<Value> {
    snap["report"]["pages"].as_array()?.iter().find_map(|p| {
        p["visuals"]
            .as_array()?
            .iter()
            .find(|v| v["name"] == name && !v["data"].is_null())
            .map(|v| v["data"].clone())
    })
}

fn run_case(ctx: &Ctx, case: &str, runs: usize) -> Result<Value, String> {
    eprintln!("{case}");
    let parts: Vec<&str> = case.split('.').collect();
    match parts.as_slice() {
        ["navigate", src] => navigate(ctx, src, runs),
        ["preview", "pg"] => {
            let mut s = Session::new();
            exec(&mut s, "model.new", json!({"name": "Recent"}))?;
            let m = pg_m(ctx.pg()?, "ventes");
            timed(runs, |_| {
                let (t, r) = time_exec(
                    &mut s,
                    "query.preview",
                    json!({"expression": m, "allow_connectors": ["postgresql"], "timeout_ms": TIMEOUT_MS}),
                )?;
                Ok((t, format!("{} rows shown", r["row_count"])))
            })
        }
        ["refresh", src] => refresh(ctx, src, runs),
        ["dq", source, path] => direct_query(ctx, source, path, runs),
        ["editor", src, step] => editor(ctx, src, step, runs),
        ["profile", src] => profile(ctx, src, runs),
        ["export", "pdf"] => export_pdf(ctx, runs),
        ["export", "data", "measure"] => export_measure(ctx, false, runs),
        ["export", "data", "measure_sorted"] => export_measure(ctx, true, runs),
        ["export", "data", "measure_iterator"] => export_iterator(ctx, "csv", ITERATORS, runs),
        ["export", "data", "measure_iterator_xlsx"] => export_iterator(ctx, "xlsx", ITERATORS, runs),
        ["export", "data", "measure_conditions"] => export_iterator(ctx, "csv", CONDITIONS, runs),
        ["export", "data", "measure_time"] => export_iterator(ctx, "csv", TIME, runs),
        ["export", "data", "measure_time_crossed"] => export_general(ctx, false, runs),
        ["export", "data", "measure_time_sorted"] => export_general(ctx, true, runs),
        ["export", "data", format] => export_data(ctx, format, runs),
        ["interact", "slicer"] => interact_slicer(ctx, runs),
        ["startup", what] => startup(ctx, what, runs),
        _ => Err(format!("unknown case `{case}` (run --list)")),
    }
}

/// `source.navigate`: the Navigator's listing.
fn navigate(ctx: &Ctx, src: &str, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Recent"}))?;
    let p = match src {
        "csv" => json!({"path": ctx.file("Ventes.csv"), "data_root": ctx.root()}),
        "excel" => json!({"path": ctx.file("Ventes.xlsx"), "data_root": ctx.root()}),
        "pg" => {
            let pg = ctx.pg()?;
            json!({"kind": "postgresql", "server": pg.server, "database": pg.db})
        }
        "mysql" => {
            let my = ctx.mysql()?;
            json!({"kind": "mysql", "server": my.server, "database": my.db})
        }
        other => return Err(format!("navigate: unknown source {other}")),
    };
    timed(runs, |_| {
        let (t, r) = time_exec(&mut s, "source.navigate", p.clone())?;
        let items = r["items"].as_array().map_or(0, Vec::len);
        let errors = r["items"]
            .as_array()
            .map_or(0, |i| i.iter().filter(|x| !x["error"].is_null()).count());
        Ok((t, format!("{items} items, {errors} with an error")))
    })
}

/// `model.refresh {tables: [Ventes], full: true}` of a PBIX whose `Ventes` reads `src`: without
/// `full`, every run after the warm-up would reuse its rows, the source being unchanged (G126).
fn refresh(ctx: &Ctx, src: &str, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, src, false)?;
    exec(&mut s, "report.new", json!({}))?;
    let pbix = ctx.work.join(format!("refresh-{src}.pbix"));
    exec(
        &mut s,
        "file.save_as",
        json!({"path": pbix, "overwrite": true, "data_root": ctx.root(),
               "empty_tables": src == "pg" || src == "mysql"}),
    )?;
    timed(runs, |_| {
        let (t, r) = time_exec(
            &mut s,
            "model.refresh",
            json!({"tables": ["Ventes"], "full": true, "allow_connectors": connectors(src),
                   "data_root": ctx.root()}),
        )?;
        crate::bench::refreshed_rows(&r, "Ventes")?;
        let rows: Vec<String> = r["tables"]
            .as_array()
            .map(|ts| {
                ts.iter()
                    .map(|t| format!("{} {}", t["table"].as_str().unwrap_or("?"), t["rows"]))
                    .collect()
            })
            .unwrap_or_default();
        Ok((
            t,
            format!(
                "{}; phases_ms {}; {} bytes",
                rows.join(", "),
                r["phases_ms"],
                r["bytes"]
            ),
        ))
    })
}

/// A DirectQuery table visual (`Produit[Categorie]`, a sum of `Ventes[Montant]`, a visual filter
/// `Ventes[Quantite] >= 3`) read live from `source`: `grouped` with `[Total]` (`SUM`, sent to
/// the server as a `GROUP BY`), `rows` with `[Total rows]` (the same value through an `ISBLANK`
/// per row, which is not sent, so the fact's rows are read back and summed in BIcraft), `sumx` with
/// `[Total SUMX]` (`SUMX` of `Quantite * Montant`, sent as a `GROUP BY` since G141), `related` with `[Total catalogue]` (a `SUMX` that reads
/// `RELATED(Produit[PrixCatalogue])`, sent as a join), `filter` with `[Total filtre]` (a `SUMX` over a `FILTER`).
fn direct_query(ctx: &Ctx, source: &str, path: &str, runs: usize) -> Result<Value, String> {
    let measure = match path {
        "grouped" => "[Total]",
        "rows" => "[Total rows]",
        "sumx" => "[Total SUMX]",
        "related" => "[Total catalogue]",
        "filter" => "[Total filtre]",
        other => return Err(format!("dq: unknown path {other}")),
    };
    let mut s = Session::new();
    star_model(&mut s, ctx, source, false)?;
    for t in ["Ventes", "Produit"] {
        exec(
            &mut s,
            "table.set_storage_mode",
            json!({"table": t, "mode": "directQuery"}),
        )?;
    }
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let visual = add_visual(
        &mut s,
        &page,
        "tableEx",
        [10, 10, 600, 400],
        json!([{"role": "Values", "field": "Produit[Categorie]"}, {"role": "Values", "field": measure}]),
    )?;
    exec(
        &mut s,
        "visual.filter",
        json!({"page": page, "visual": visual, "field": "Ventes[Quantite]", "op": ">=", "value": 3}),
    )?;
    let limits = SnapshotLimits {
        data_budget_ms: TIMEOUT_MS,
        ..SnapshotLimits::default()
    };
    timed(runs, |_| {
        // bumps the sources' epoch: the rows and groups are read again
        exec(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": connectors(source), "max_rows": 50_000_000}),
        )?;
        let t0 = Instant::now();
        let snap = s.snapshot_with(&limits);
        let t = t0.elapsed().as_secs_f64();
        let d = visual_data(&snap, &visual).ok_or("the visual was not evaluated")?;
        if d["status"] != "ok" {
            return Err(format!("the visual: {d}"));
        }
        // each table read: its path, the rows the source returned, the time it took and the
        // statements sent
        let tables: Vec<String> = d["direct_query"]["tables"]
            .as_array()
            .map(|ts| {
                ts.iter()
                    .map(|t| {
                        format!(
                            "{} {} {} rows {} ms {}",
                            t["table"].as_str().unwrap_or("?"),
                            t["path"].as_str().unwrap_or("?"),
                            t["rows"],
                            t["ms"],
                            t["queries"]
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok((
            t,
            format!(
                "{} groups shown; {}",
                d["rows"].as_array().map_or(0, Vec::len),
                tables.join("; ")
            ),
        ))
    })
}

/// The editor's query: source, typed table, a filter (the edited step), a custom column, a sort.
fn editor_query(ctx: &Ctx, src: &str) -> Result<(String, &'static str, &'static str), String> {
    Ok(match src {
        "csv" => (
            format!(
                "let\n    Source = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001, \
                 QuoteStyle=QuoteStyle.None]),\n    \
                 #\"Promoted Headers\" = Table.PromoteHeaders(Source, [PromoteAllScalars=true]),\n    \
                 #\"Changed Type\" = Table.TransformColumnTypes(#\"Promoted Headers\", {{{}}}, \"en-US\"),\n    \
                 #\"Filtered Rows\" = Table.SelectRows(#\"Changed Type\", each [Quantite] >= 3),\n    \
                 #\"Added Custom\" = Table.AddColumn(#\"Filtered Rows\", \"Prix\", each [Montant] / [Quantite], type number),\n    \
                 #\"Sorted Rows\" = Table.Sort(#\"Added Custom\", {{{{\"Montant\", Order.Descending}}}})\nin\n    \
                 #\"Sorted Rows\"",
                m_quote(&ctx.file("Ventes.csv").display().to_string()),
                type_list(VENTES)
            ),
            "#\"Changed Type\"",
            "Changed Type",
        ),
        "pg" => {
            let pg = ctx.pg()?;
            (
                format!(
                    "let\n    Source = PostgreSQL.Database(\"{}\", \"{}\"),\n    \
                     public_ventes = Source{{[Schema=\"public\",Item=\"ventes\"]}}[Data],\n    \
                     #\"Filtered Rows\" = Table.SelectRows(public_ventes, each [Quantite] >= 3),\n    \
                     #\"Added Custom\" = Table.AddColumn(#\"Filtered Rows\", \"Prix\", each [Montant] / [Quantite], type number),\n    \
                     #\"Sorted Rows\" = Table.Sort(#\"Added Custom\", {{{{\"Montant\", Order.Descending}}}})\nin\n    \
                     #\"Sorted Rows\"",
                    m_quote(&pg.server),
                    m_quote(&pg.db)
                ),
                "public_ventes",
                "public_ventes",
            )
        }
        other => return Err(format!("editor: unknown source {other}")),
    })
}

/// The editor after a step edit: `query.edit_step` changes the filter's bound (3 or 4, so each
/// run previews a new query), then `query.preview` of the first step, the edited (middle) step or
/// the last step; both commands are timed.
fn editor(ctx: &Ctx, src: &str, which: &str, runs: usize) -> Result<Value, String> {
    let (base, prev, _) = editor_query(ctx, src)?;
    let step = match which {
        "first" => "Source",
        "middle" => "Filtered Rows",
        "last" => "Sorted Rows",
        other => return Err(format!("editor: unknown step {other}")),
    };
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Recent", "culture": "en-US"}))?;
    timed(runs, |i| {
        let t0 = Instant::now();
        let r = exec(
            &mut s,
            "query.edit_step",
            json!({"expression": base, "step": "Filtered Rows",
                   "formula": format!("Table.SelectRows({prev}, each [Quantite] >= {})", 3 + i % 2)}),
        )?;
        let expr = r["expression"]
            .as_str()
            .ok_or_else(|| format!("query.edit_step answered {r}"))?
            .to_string();
        let edit = t0.elapsed().as_secs_f64();
        let p = exec(
            &mut s,
            "query.preview",
            json!({"expression": expr, "step": step, "data_root": ctx.root(),
                   "allow_connectors": connectors(src), "timeout_ms": TIMEOUT_MS}),
        )?;
        Ok((
            t0.elapsed().as_secs_f64(),
            format!(
                "edit {}, {} rows shown, {} columns",
                crate::bench::fmt_secs(edit),
                p["row_count"],
                p["columns"].as_array().map_or(0, Vec::len)
            ),
        ))
    })
}

/// `query.profile {full: true}` of the typed table: every row profiled.
fn profile(ctx: &Ctx, src: &str, runs: usize) -> Result<Value, String> {
    let (base, _, typed) = editor_query(ctx, src)?;
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Recent", "culture": "en-US"}))?;
    timed(runs, |_| {
        let (t, r) = time_exec(
            &mut s,
            "query.profile",
            json!({"expression": base, "step": typed, "full": true, "data_root": ctx.root(),
                   "allow_connectors": connectors(src), "timeout_ms": TIMEOUT_MS}),
        )?;
        Ok((
            t,
            format!("{} rows profiled, truncated {}", r["rows"], r["truncated"]),
        ))
    })
}

/// The eight visuals of each export page (1280 × 720).
fn page_visuals() -> Vec<(&'static str, [i64; 4], Value)> {
    let by = |cat: &str, val: &str| json!([{"role": "Category", "field": cat}, {"role": "Y", "field": val}]);
    vec![
        (
            "card",
            [10, 10, 300, 100],
            json!([{"role": "Values", "field": "[Total]"}]),
        ),
        (
            "card",
            [320, 10, 300, 100],
            json!([{"role": "Values", "field": "[Lignes]"}]),
        ),
        (
            "tableEx",
            [630, 10, 640, 340],
            json!([{"role": "Values", "field": "Produit[SousCategorie]"}, {"role": "Values", "field": "[Total]"},
                   {"role": "Values", "field": "[Qte]"}]),
        ),
        (
            "pivotTable",
            [10, 120, 610, 230],
            json!([{"role": "Rows", "field": "Magasin[Region]"}, {"role": "Columns", "field": "Produit[Categorie]"},
                   {"role": "Values", "field": "[Total]"}]),
        ),
        (
            "clusteredColumnChart",
            [10, 360, 410, 350],
            by("Produit[Categorie]", "[Total]"),
        ),
        ("lineChart", [430, 360, 410, 350], by("Ventes[Date]", "[Qte]")),
        ("pieChart", [850, 360, 200, 350], by("Magasin[Region]", "[Qte]")),
        (
            "clusteredBarChart",
            [1060, 360, 210, 350],
            by("Produit[Categorie]", "[Lignes]"),
        ),
    ]
}

/// The import model from the CSV files with a report of 10 pages of [`page_visuals`].
fn export_session(ctx: &Ctx) -> Result<Session, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", true)?;
    exec(&mut s, "report.new", json!({}))?;
    let mut pages = vec![first_page(&s)?];
    for i in 2..=10 {
        let r = exec(&mut s, "page.add", json!({"display_name": format!("Page {i}")}))?;
        let name = r["page"]
            .as_str()
            .or(r["name"].as_str())
            .ok_or_else(|| format!("page.add answered {r}"))?;
        pages.push(name.to_string());
    }
    for page in &pages {
        for (ty, r, fields) in page_visuals() {
            add_visual(&mut s, page, ty, r, fields)?;
        }
    }
    Ok(s)
}

/// `report.export_pdf` of every page, cold (`dax.clear_cache` before each run, untimed).
fn export_pdf(ctx: &Ctx, runs: usize) -> Result<Value, String> {
    let mut s = export_session(ctx)?;
    let out = ctx.work.join("export.pdf");
    timed(runs, |_| {
        exec(&mut s, "dax.clear_cache", json!({}))?;
        let (t, r) = time_exec(&mut s, "report.export_pdf", json!({"out": out}))?;
        let pages = r["pages"].as_array().cloned().unwrap_or_default();
        let visuals: usize = pages
            .iter()
            .map(|p| p["visuals"].as_array().map_or(0, Vec::len))
            .sum();
        let not_drawn: usize = pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
            .filter(|v| v["status"] != "drawn")
            .count();
        Ok((
            t,
            format!(
                "{} pages, {visuals} visuals ({not_drawn} not drawn), {} bytes",
                pages.len(),
                r["bytes"]
            ),
        ))
    })
}

/// `visual.export_data` of a table visual of every `Ventes` column (about one row per fact row),
/// cold.
fn export_data(ctx: &Ctx, format: &str, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", false)?;
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let fields: Vec<Value> = VENTES
        .iter()
        .map(|(c, _)| json!({"role": "Values", "field": format!("Ventes[{c}]")}))
        .collect();
    let visual = add_visual(&mut s, &page, "tableEx", [10, 10, 1200, 700], json!(fields))?;
    let out = ctx.work.join(format!("export.{format}"));
    timed(runs, |_| {
        exec(&mut s, "dax.clear_cache", json!({}))?;
        let (t, r) = time_exec(
            &mut s,
            "visual.export_data",
            json!({"visual": visual, "page": page, "out": out, "format": format}),
        )?;
        Ok((
            t,
            format!(
                "{} of {} rows written (limit {}), {} bytes",
                r["rows"], r["total_rows"], r["limit"], r["bytes"]
            ),
        ))
    })
}

/// `visual.export_data` to CSV of a table visual with a measure, cold: `Ventes[Date]`,
/// `Ventes[ClientKey]` and `[Total]` in its own order (about one row per fact row, G142), or with
/// `sorted`, `Ventes[ClientKey]` and `[Total]` sorted by `[Total]`, largest first.
fn export_measure(ctx: &Ctx, sorted: bool, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", false)?;
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let mut fields = vec![json!({"role": "Values", "field": "Ventes[ClientKey]"})];
    if !sorted {
        fields.insert(0, json!({"role": "Values", "field": "Ventes[Date]"}));
    }
    fields.push(json!({"role": "Values", "field": "[Total]"}));
    let visual = add_visual(&mut s, &page, "tableEx", [10, 10, 1200, 700], json!(fields))?;
    if sorted {
        exec(
            &mut s,
            "visual.set_sort",
            json!({"page": page, "visual": visual, "field": "[Total]", "direction": "desc"}),
        )?;
    }
    let out = ctx.work.join("export.measure.csv");
    timed(runs, |_| {
        exec(&mut s, "dax.clear_cache", json!({}))?;
        let (t, r) = time_exec(
            &mut s,
            "visual.export_data",
            json!({"visual": visual, "page": page, "out": out}),
        )?;
        Ok((
            t,
            format!(
                "{} of {} rows written (limit {}), {} bytes",
                r["rows"], r["total_rows"], r["limit"], r["bytes"]
            ),
        ))
    })
}

/// An iterator and a `CALCULATE` with a filter argument over the fact (`export_iterator`).
const ITERATORS: [&str; 2] = ["[Total SUMX]", "[Total grosses]"];
/// An `IF` over a group's aggregated values and `RELATED` in an iterator (`export_iterator`).
const CONDITIONS: [&str; 2] = ["[Prix moyen si]", "[Total catalogue]"];
/// Time intelligence over the fact's date column, which only the general evaluator computes
/// (`export_iterator`, G142).
const TIME: [&str; 2] = ["[Total YTD]", "[Total an passe]"];

/// `visual.export_data` to `format` of a table visual of two `measures` over the fact, cold:
/// `Ventes[Date]`, `Ventes[ClientKey]` and the measures in its own order (about one group per
/// fact row, G142).
fn export_iterator(ctx: &Ctx, format: &str, measures: [&str; 2], runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", false)?;
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let fields = json!([
        {"role": "Values", "field": "Ventes[Date]"},
        {"role": "Values", "field": "Ventes[ClientKey]"},
        {"role": "Values", "field": measures[0]},
        {"role": "Values", "field": measures[1]},
    ]);
    let visual = add_visual(&mut s, &page, "tableEx", [10, 10, 1200, 700], fields)?;
    let out = ctx.work.join(format!("export.iterator.{format}"));
    timed(runs, |_| {
        exec(&mut s, "dax.clear_cache", json!({}))?;
        let (t, r) = time_exec(
            &mut s,
            "visual.export_data",
            json!({"visual": visual, "page": page, "out": out, "format": format}),
        )?;
        Ok((
            t,
            format!(
                "{} of {} rows written (limit {}), {} bytes",
                r["rows"], r["total_rows"], r["limit"], r["bytes"]
            ),
        ))
    })
}

/// `visual.export_data` to CSV of a table visual with a measure only the general evaluator
/// computes, cold (G142): `crossed`, `Ventes[Date]`, `Produit[Produit]` and `[Total YTD]` in its
/// own order (each date crossed with each product: the fact's and the dimension's grouping
/// columns); else `sorted`, `Ventes[ClientKey]`, `[Total]` and `[Total YTD]` sorted by
/// `[Total]`, largest first.
fn export_general(ctx: &Ctx, sorted: bool, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", false)?;
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let fields: Vec<&str> = if sorted {
        vec!["Ventes[ClientKey]", "[Total]", "[Total YTD]"]
    } else {
        vec!["Ventes[Date]", "Produit[Produit]", "[Total YTD]"]
    };
    let fields: Vec<Value> = fields
        .into_iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let visual = add_visual(&mut s, &page, "tableEx", [10, 10, 1200, 700], json!(fields))?;
    if sorted {
        exec(
            &mut s,
            "visual.set_sort",
            json!({"page": page, "visual": visual, "field": "[Total]", "direction": "desc"}),
        )?;
    }
    let out = ctx.work.join("export.general.csv");
    timed(runs, |_| {
        exec(&mut s, "dax.clear_cache", json!({}))?;
        let (t, r) = time_exec(
            &mut s,
            "visual.export_data",
            json!({"visual": visual, "page": page, "out": out}),
        )?;
        Ok((
            t,
            format!(
                "{} of {} rows written (limit {}), {} bytes",
                r["rows"], r["total_rows"], r["limit"], r["bytes"]
            ),
        ))
    })
}

/// A slicer change on a page of a slicer (`Produit[Categorie]`) and the seven visuals of
/// [`page_visuals`] after the cards' first: `view.interact {slicer_set}` with another category
/// each run (so no visual's answer is cached), then the snapshot that recomputes every visual
/// of the page; both timed.
fn interact_slicer(ctx: &Ctx, runs: usize) -> Result<Value, String> {
    let mut s = Session::new();
    star_model(&mut s, ctx, "csv", true)?;
    exec(&mut s, "report.new", json!({}))?;
    let page = first_page(&s)?;
    let slicer = add_visual(
        &mut s,
        &page,
        "slicer",
        [10, 10, 300, 100],
        json!([{"role": "Values", "field": "Produit[Categorie]"}]),
    )?;
    let mut visuals = Vec::new();
    for (ty, r, fields) in page_visuals().into_iter().skip(1) {
        visuals.push(add_visual(&mut s, &page, ty, r, fields)?);
    }
    let limits = SnapshotLimits {
        data_budget_ms: TIMEOUT_MS,
        ..SnapshotLimits::default()
    };
    // the page drawn once before the first change, as the app shows it
    let _ = s.snapshot_with(&limits);
    timed(runs, |i| {
        let t0 = Instant::now();
        exec(
            &mut s,
            "view.interact",
            json!({"action": "slicer_set", "page": page, "visual": slicer,
                   "values": [format!("Cat{:02}", 1 + i % 10)]}),
        )?;
        let snap = s.snapshot_with(&limits);
        let t = t0.elapsed().as_secs_f64();
        let done = visuals
            .iter()
            .filter(|v| visual_data(&snap, v).is_some_and(|d| d["status"] == "ok"))
            .count();
        if done != visuals.len() {
            return Err(format!("{done} of {} visuals computed", visuals.len()));
        }
        Ok((t, format!("{done} visuals recomputed")))
    })
}

fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// The private memory of process `pid` in MiB: private bytes on Windows, private pages of
/// `smaps_rollup` on Linux.
fn private_mb(pid: u32) -> Option<f64> {
    if cfg!(windows) {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Process -Id {pid}).PrivateMemorySize64"),
            ])
            .output()
            .ok()?;
        let bytes: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(bytes / f64::from(1u32 << 20))
    } else {
        let s = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).ok()?;
        let kb: f64 = s
            .lines()
            .filter(|l| l.starts_with("Private_"))
            .filter_map(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
            .sum();
        Some(kb / 1024.0)
    }
}

fn median(v: &mut [f64]) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The desktop app from launch: the first frame (the control channel answers its first request
/// only once the window has drawn a frame), then, with `pbix` (`DIR/bench.pbix`), the file's page
/// drawn with its data (`ui.wait`: every bound visual computed). Then the private memory once
/// idle (`ui.wait`, two seconds more). The app runs with its own settings folders (`APPDATA`,
/// `LOCALAPPDATA`, `XDG_CONFIG_HOME` in the scratch folder) and is ended after each run. Timed:
/// the first frame (`empty`) or the page drawn (`pbix`).
fn startup(ctx: &Ctx, what: &str, runs: usize) -> Result<Value, String> {
    let app = ctx.app.as_ref().ok_or("this case needs --app")?;
    let exe = app.join(exe_name("bicraft"));
    let cli = app.join(exe_name("bicraft-cli"));
    let pbix = match what {
        "empty" => None,
        "pbix" => Some(ctx.file("bench.pbix")),
        other => return Err(format!("startup: unknown case {other}")),
    };
    let home = ctx.work.join("app-home");
    let ask = |file: &Path, method: &str| -> Result<bool, String> {
        let o = Command::new(&cli)
            .arg("ui")
            .arg("--control")
            .arg(file)
            .arg(method)
            .output()
            .map_err(|e| format!("{}: {e}", cli.display()))?;
        Ok(o.status.success())
    };
    let (mut firsts, mut mems) = (Vec::new(), Vec::new());
    let mut v = timed(runs, |i| {
        std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let file = ctx.work.join(format!("control-{i}.json"));
        let mut c = Command::new(&exe);
        c.args(["--control", "0", "--control-file"]).arg(&file);
        if let Some(p) = &pbix {
            c.arg(p);
        }
        c.env("APPDATA", &home)
            .env("LOCALAPPDATA", &home)
            .env("XDG_CONFIG_HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let t0 = Instant::now();
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", exe.display()))?;
        let result = (|| {
            let first = loop {
                if t0.elapsed().as_secs() > 120 {
                    return Err("no first frame within 120 s".to_string());
                }
                if file.is_file() && ask(&file, "methods")? {
                    break t0.elapsed().as_secs_f64();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            if !ask(&file, "ui.wait")? {
                return Err("ui.wait failed".to_string());
            }
            let drawn = t0.elapsed().as_secs_f64();
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok((first, drawn, private_mb(child.id())))
        })();
        let _ = child.kill();
        let _ = child.wait();
        let (first, drawn, mem) = result?;
        if i > 0 {
            firsts.push(first);
            mems.extend(mem);
        }
        let t = if pbix.is_some() { drawn } else { first };
        Ok((
            t,
            format!(
                "first frame {}, idle {}, private memory {}",
                crate::bench::fmt_secs(first),
                crate::bench::fmt_secs(drawn),
                mem.map_or("?".to_string(), |m| format!("{m:.0} MB"))
            ),
        ))
    })?;
    v["first_frame_median_s"] = json!(median(&mut firsts));
    v["idle_private_mb_median"] = json!(median(&mut mems));
    let _ = std::fs::remove_dir_all(&home);
    Ok(v)
}

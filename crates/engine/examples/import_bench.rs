//! Dev aid: what the first steps on CSV files cost (G236, G261): `table.import {csv}`, the checks of
//! `relationship.add` on tables never saved, and a refresh that reads a table back from storage.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example import_bench -- gen ROWS DIR
//! cargo run --release -p bicraft-engine --example import_bench -- import DIR
//! cargo run --release -p bicraft-engine --example import_bench -- relate DIR
//! cargo run --release -p bicraft-engine --example import_bench -- recompute DIR [RUNS]
//! ```
//!
//! `gen` writes `sales.csv` (ROWS rows of seven columns, a text of its own in each) and
//! `clients.csv` (a tenth of them). One measure per process, so that two builds can be run in turn
//! and the peak is the measure's own. The numbers are indicative: they measure this machine in its
//! current state.

use std::fmt::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["gen", rows, dir] => generate(rows, Path::new(dir)),
        ["import", dir] => import(Path::new(dir)),
        ["relate", dir] => relate(Path::new(dir)),
        ["recompute", dir] => recompute(Path::new(dir), 1),
        ["recompute", dir, runs] => {
            let runs = runs.parse().map_err(|_| format!("not a run count: {runs}"));
            runs.and_then(|n| recompute(Path::new(dir), n))
        }
        _ => Err("gen ROWS DIR | import DIR | relate DIR | recompute DIR [RUNS]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("import_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn generate(rows: &str, dir: &Path) -> Result<(), String> {
    let rows: usize = rows.parse().map_err(|_| format!("not a row count: {rows}"))?;
    let clients = (rows / 10).max(1);
    let mut sales = String::from("Order,Date,ClientKey,City,Quantity,Amount,Note\n");
    for i in 0..rows {
        let n = i.wrapping_mul(7919);
        let _ = writeln!(
            sales,
            "{},{}-{:02}-{:02},{},Ville {},{},{}.{:02},Order note {n:08}",
            i + 1,
            2023 + n % 3,
            1 + n % 12,
            1 + n % 28,
            1 + n % clients,
            n % 500,
            n % 10,
            n % 9973,
            n % 100,
        );
    }
    let mut dim = String::from("ClientKey,Name,Segment\n");
    for i in 0..clients {
        let _ = writeln!(dim, "{},Client {i:07},Segment {}", i + 1, i % 7);
    }
    let write = |name: &str, text: String| {
        let path = dir.join(name);
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    write("sales.csv", sales)?;
    write("clients.csv", dim)
}

fn report(what: &str, start: Instant, answer: &Value) {
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let peak = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let line = s.lines().find_map(|l| l.strip_prefix("VmHWM:"))?;
            line.trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
        .map_or(0, |kb| kb / 1024);
    println!("{what} {ms:.0} ms, peak {peak} MB, {answer}");
}

fn import(dir: &Path) -> Result<(), String> {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Bench"}))?;
    let start = Instant::now();
    let out = s.execute(
        "table.import",
        &json!({"name": "Sales", "csv": dir.join("sales.csv")}),
    )?;
    report("import", start, &out["rows"]);
    Ok(())
}

/// A session whose two tables read their CSV files, nothing saved.
fn linked(dir: &Path) -> Result<Session, String> {
    let query = |file: &str, types: &str| {
        let path = dir.join(file).display().to_string().replace('"', "\"\"");
        format!(
            "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Encoding = 65001, \
             QuoteStyle = QuoteStyle.None]), Headers = Table.PromoteHeaders(Source, [PromoteAllScalars \
             = true]), Typed = Table.TransformColumnTypes(Headers, {{{types}}}, \"en-US\") in Typed"
        )
    };
    let sales = query(
        "sales.csv",
        "{\"Order\", Int64.Type}, {\"Date\", type date}, {\"ClientKey\", Int64.Type}, {\"City\", type \
         text}, {\"Quantity\", Int64.Type}, {\"Amount\", type number}, {\"Note\", type text}",
    );
    let clients = query(
        "clients.csv",
        "{\"ClientKey\", Int64.Type}, {\"Name\", type text}, {\"Segment\", type text}",
    );
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Bench"}))?;
    for (name, m) in [("Sales", sales), ("Clients", clients)] {
        s.execute("table.import", &json!({"name": name, "m": m, "data_root": dir}))?;
    }
    Ok(s)
}

fn relate(dir: &Path) -> Result<(), String> {
    let mut s = linked(dir)?;
    let ends = json!({"from": "Sales[ClientKey]", "to": "Clients[ClientKey]"});
    let start = Instant::now();
    let out = s.execute("relationship.add", &ends)?;
    report("relate", start, &out);
    Ok(())
}

fn recompute(dir: &Path, runs: usize) -> Result<(), String> {
    let pbix = dir.join("recompute.pbix");
    let mut s = linked(dir)?;
    let ends = json!({"from": "Sales[ClientKey]", "to": "Clients[ClientKey]"});
    s.execute("relationship.add", &ends)?;
    let column = json!({"table": "Sales", "name": "Segment", "expression": "RELATED(Clients[Segment])"});
    s.execute("column.add", &column)?;
    s.execute("file.save_as", &json!({"path": pbix}))?;
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbix, "data_root": dir}))?;
    for _ in 0..runs {
        let start = Instant::now();
        let out = s.execute("model.refresh", &json!({"tables": ["Clients"], "full": true}))?;
        report("recompute", start, &json!([out["phases_ms"], out["tables"]]));
    }
    Ok(())
}

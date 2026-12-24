//! Dev aid: what orders and groups the texts of a large column (G233, G253).
//!
//! ```text
//! cargo run --release -p bicraft-engine --example text_order_bench -- [ROWS]
//! ```
//!
//! A table of `ROWS` rows (1,000,000), one distinct text each, three in eight with an accent, in an
//! en-US then in a fr-FR model, is read from a CSV file made in the temporary folder; each line is
//! one command run once on a session that has ordered nothing yet. The numbers are indicative: they
//! measure this machine in its current state.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

fn main() -> ExitCode {
    let rows = std::env::args().nth(1).and_then(|n| n.parse().ok());
    match run(rows.unwrap_or(1_000_000)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("text_order_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

const FIRST: [&str; 8] = ["Martin", "Élodie", "Anna", "Zoé", "Karl", "Inès", "Paul", "Ruth"];

fn run(rows: u64) -> Result<(), String> {
    let mut csv = String::from("Word,G,H\n");
    for r in 0..rows {
        let h = r.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let h = (h ^ (h >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let name = FIRST.get((h >> 61) as usize).copied().unwrap_or_default();
        writeln!(
            csv,
            "{name} {:x} {r},{},h{}",
            (h >> 32) & 0xFF_FFFF,
            r % 300,
            h % 200
        )
        .map_err(|e| e.to_string())?;
    }
    let dir = bicraft_env::scratch::Scratch::new("text-order").map_err(|e| e.to_string())?;
    let path = dir.path().join("words.csv");
    std::fs::write(&path, csv).map_err(|e| e.to_string())?;
    ["en-US", "fr-FR"].iter().try_for_each(|c| orders(c, &path))
}

fn orders(culture: &str, csv: &std::path::Path) -> Result<(), String> {
    let row = |e: &str| json!({"query": format!("EVALUATE ROW(\"x\", {e})"), "timeout_ms": 600_000});
    let steps: [(&str, &str, Value); 6] = [
        (
            "Data view sort",
            "table.rows",
            json!({"table": "T", "columns": ["Word"], "sort": {"column": "Word"}, "limit": 10}),
        ),
        (
            "list of values",
            "column.values",
            json!({"table": "T", "column": "Word"}),
        ),
        (
            "MIN of a tenth of the rows",
            "dax.evaluate",
            row("CALCULATE(MIN(T[Word]), T[G] < 30)"),
        ),
        (
            "MIN by group",
            "dax.evaluate",
            row("SUMX(SUMMARIZECOLUMNS(T[G], \"m\", MIN(T[Word])), LEN([m]))"),
        ),
        (
            "ORDER BY",
            "dax.evaluate",
            json!({"query": "EVALUATE VALUES(T[Word]) ORDER BY T[Word] & \"\"", "max_rows": 10,
                   "timeout_ms": 600_000}),
        ),
        (
            "SUMMARIZE, 60,000 groups",
            "dax.evaluate",
            row("COUNTROWS(SUMMARIZE(T, T[G], T[H]))"),
        ),
    ];
    let mut s = Session::new();
    let mut run = |id: &str, p: &Value| s.execute(id, p).map_err(|e| format!("{id}: {e}"));
    run("model.new", &json!({"name": "Bench", "culture": culture}))?;
    let m = format!(
        "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\"), \
         [Delimiter=\",\", Encoding=65001])), {{{{\"Word\", type text}}, {{\"G\", Int64.Type}}, \
         {{\"H\", type text}}}})",
        csv.display()
    );
    let root = csv.parent();
    run("table.import", &json!({"name": "T", "m": m, "data_root": root}))?;
    // the columns decoded, no text compared
    run(
        "dax.evaluate",
        &row("DISTINCTCOUNT(T[Word]) + DISTINCTCOUNT(T[G]) + DISTINCTCOUNT(T[H])"),
    )?;
    for (what, id, p) in &steps {
        let t = Instant::now();
        run(id, p)?;
        println!("{culture} {what}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(())
}

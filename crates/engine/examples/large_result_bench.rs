//! Dev aid: visuals whose result has millions of rows, read a window at a time (G165).
//!
//! ```text
//! cargo run --release -p bicraft-engine --example large_result_bench -- CASE [ROWS]
//! ```
//!
//! `CASE`: `table`, `running` (a running sum), `percent` (percent of the grand total), `colours`
//! (a background by colour scale), `matrix` (regions of 100 items, expanded), `columns` (a column
//! chart of as many text categories), `legend` (the same with a legend of 97 values), `line` (a line
//! over a number axis), `facts` (columns of the facts with three measures, sorted by one of them; then exported).
//! The data are `ROWS` rows
//! (3,000,000) made in Power Query. Each line is one command: its time, and the process's peak
//! memory so far (Linux). One case a run, so that a peak is its own; the numbers are indicative:
//! they measure this machine in its current state.

use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let case = args.first().map_or("table", String::as_str);
    let rows = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(3_000_000);
    match run(case, rows) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("large_result_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The process's peak resident memory, in MB; 0 where `/proc` does not say it.
fn peak() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|t| {
            let line = t.lines().find(|l| l.starts_with("VmHWM:"))?.to_string();
            line.split_whitespace().nth(1)?.parse::<u64>().ok()
        })
        .map_or(0, |kb| kb / 1024)
}

/// Runs a command and says how long it took.
fn step(s: &mut Session, what: &str, id: &str, p: Value) -> Result<Value, String> {
    let t = Instant::now();
    let r = s.execute(id, &p).map_err(|e| format!("{id}: {e}"))?;
    println!(
        "{what:<34} {:>8.2} s   peak {:>6} MB",
        t.elapsed().as_secs_f64(),
        peak()
    );
    Ok(r)
}

fn run(case: &str, rows: u64) -> Result<(), String> {
    let mut s = Session::new();
    // a text category a row
    let text = matches!(case, "columns" | "legend");
    let m = format!(
        r#"let
            n = Table.FromColumns({{List.Numbers(0, {rows})}}, {{"N"}}),
            r = Table.AddColumn(n, "R", each Number.IntegerDivide([N], 100)),
            y = Table.AddColumn(r, "Y", each Number.Mod([N], 97))
        in {}"#,
        if text {
            r#"Table.AddColumn(y, "K", each "K" & Text.PadStart(Text.From([N]), 8, "0"))"#
        } else {
            "y"
        }
    );
    let quiet = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).map_err(|e| format!("{id}: {e}"));
    quiet(&mut s, "model.new", json!({"name": "Large"}))?;
    let part = json!({"source_type": "m", "expression": m});
    quiet(&mut s, "table.add", json!({"name": "Big", "partition": part}))?;
    let text = text.then_some(("K", "string"));
    for (name, kind) in [("N", "int64"), ("R", "int64"), ("Y", "int64")]
        .into_iter()
        .chain(text)
    {
        let p = json!({"table": "Big", "name": name, "data_type": kind});
        quiet(&mut s, "column.add", p)?;
    }
    quiet(&mut s, "report.new", json!({}))?;
    quiet(&mut s, "page.add", json!({"display_name": "Main"}))?;
    let field = |role: &str, f: &str| json!({"role": role, "field": f});
    let sum = "Sum(Big[Y])";
    let (kind, fields) = match case {
        "matrix" => (
            "pivotTable",
            vec![
                field("Rows", "Big[R]"),
                field("Rows", "Big[N]"),
                field("Values", sum),
            ],
        ),
        "columns" => (
            "clusteredColumnChart",
            vec![field("Category", "Big[K]"), field("Y", sum)],
        ),
        "legend" => (
            "columnChart",
            vec![
                field("Category", "Big[K]"),
                field("Series", "Big[Y]"),
                field("Y", sum),
            ],
        ),
        "facts" => {
            for (name, dax) in [
                ("M1", "SUMX(Big, Big[Y] * 1.25)"),
                ("M2", "DIVIDE(SUM(Big[Y]), COUNTROWS(Big))"),
                ("M3", "DIVIDE(SUM(Big[Y]), CALCULATE(SUM(Big[Y]), ALL(Big)))"),
            ] {
                let p = json!({"table": "Big", "name": name, "expression": dax});
                quiet(&mut s, "measure.add", p)?;
            }
            let columns = ["N", "R", "Y"].map(|c| field("Values", &format!("Big[{c}]")));
            let measures = ["M1", "M2", "M3"].map(|m| field("Values", &format!("[{m}]")));
            ("tableEx", columns.into_iter().chain(measures).collect())
        }
        "line" => ("lineChart", vec![field("Category", "Big[N]"), field("Y", sum)]),
        "table" | "running" | "percent" | "colours" => {
            ("tableEx", vec![field("Values", "Big[N]"), field("Values", sum)])
        }
        other => return Err(format!("unknown case `{other}`")),
    };
    let made = quiet(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 400, "height": 300,
               "fields": fields}),
    )?;
    let v = made["visual"].clone();
    match case {
        "facts" => quiet(
            &mut s,
            "visual.set_sort",
            json!({"page": "Main", "visual": v, "field": "[M1]"}),
        )?,
        "running" => quiet(
            &mut s,
            "visual.calculation.add",
            json!({"page": "Main", "visual": v, "name": "Running", "expression": "RUNNINGSUM([Sum of Y])"}),
        )?,
        "percent" => quiet(
            &mut s,
            "visual.show_value_as",
            json!({"page": "Main", "visual": v, "role": "Values", "index": 1, "as": "percent_of_grand_total"}),
        )?,
        "colours" => quiet(
            &mut s,
            "visual.conditional",
            json!({"page": "Main", "visual": v, "target": "background", "series": sum,
                   "rule": {"gradient": {"field": sum, "min": "#F8696B", "max": "#63BE7B"}}}),
        )?,
        "matrix" => quiet(
            &mut s,
            "visual.expand",
            json!({"page": "Main", "visual": v, "all": true}),
        )?,
        _ => Value::Null,
    };
    step(
        &mut s,
        "the data read, its rows counted",
        "table.rows",
        json!({"table": "Big", "limit": 1}),
    )?;
    let at = rows.saturating_sub(1_000);
    for (what, offset) in [
        ("first window", 0),
        ("the last rows", at),
        ("a window in the middle", rows / 2),
        ("the last rows again, 10 back", at.saturating_sub(10)),
    ] {
        let p = json!({"page": "Main", "visual": v, "offset": offset});
        let d = step(&mut s, what, "visual.rows", p)?["data"].take();
        let count = |k: &str| d.get(k).cloned().unwrap_or(Value::Null);
        let given = d["rows"].as_array().map_or(0, Vec::len);
        println!(
            "    {} {} rows, total {}, body {}, categories {}, last {}",
            d["status"],
            given,
            count("total_rows"),
            count("body"),
            d["categories"]["all"],
            d["rows"]
                .as_array()
                .and_then(|r| r.last())
                .unwrap_or(&d["reason"]),
        );
        if !d["unread"].is_null() {
            println!("    unread {}", d["unread"]);
        }
    }
    if case == "facts" {
        let p = json!({"page": "Main", "visual": v});
        let d = step(&mut s, "exported", "visual.export_data", p)?;
        println!("    {} of {} rows", d["rows"], d["total_rows"]);
    }
    Ok(())
}

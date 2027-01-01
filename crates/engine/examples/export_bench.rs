//! Dev aid: the data behind a visual, exported (G1114): what each measure costs, by rows, in Import and in
//! DirectQuery, over the same tables of a PostgreSQL server.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example export_bench -- MODE ROWS WHAT [MEASURE,…]
//! ```
//!
//! `MODE`: `import` or `directquery`. `ROWS`: the rows of the fact, a table `sales_ROWS` of the server.
//! `WHAT`: `csv` or `xlsx` (the underlying data of a line by day), `table-csv` or `table-xlsx` (a table of the
//! fact's own columns with the measures, as it is shown), `records` (See records of the line), `rows` (a window of
//! the table). `MEASURE`: names of [`MEASURES`]; all of them when none is given. The server is that of
//! `BICRAFT_BENCH_SERVER` (`host:port`), its user in `BICRAFT_POSTGRESQL_USER`; its tables are made by the
//! statements of [`TABLES`], which `sql ROWS` prints, drawn by the number of `BICRAFT_BENCH_SEED`. `BICRAFT_BENCH_OUT`
//! names the file the export is written to.
//!
//! ```text
//! export_bench steps FILE.json
//! ```
//!
//! `FILE.json`: a list of `{"command": …, "params": …}`, run one after the other in one session; each whose `timed` is
//! true is told with its time, and the peak of the memory once it is done. The visual `it` is the last one added.

use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

/// The tables of the server, `{n}` the rows of the fact.
const TABLES: &str = "\
CREATE TABLE IF NOT EXISTS product AS SELECT i AS product_id, 'Product '||lpad(i::text,3,'0') AS name, 'Category '||(i%8) AS category FROM generate_series(1,100) i;
CREATE TABLE IF NOT EXISTS customer AS SELECT i AS customer_id, 'Customer '||i AS customer, 'Region '||(i%12) AS region FROM generate_series(1,5000) i;
CREATE TABLE IF NOT EXISTS calendar AS SELECT d::date AS day, extract(year from d)::int AS year, extract(month from d)::int AS month FROM generate_series('2023-01-01'::date,'2025-12-31'::date,'1 day') d;
CREATE TABLE IF NOT EXISTS sales_{n} AS SELECT i AS line, '2023-01-01'::date + (hashint4(i+{seed}) & 1023) AS day, 1+(hashint4(i*7+{seed})&1048575)%100 AS product_id, 1+(hashint4(i*13+{seed})&1048575)%5000 AS customer_id, 1+(hashint4(i*17+{seed})&1048575)%9 AS qty, (((hashint4(i*19+{seed})&1048575)%20000)/100.0)::numeric(19,4) AS price, (ARRAY['Shop','Web','Phone'])[1+(hashint4(i*23+{seed})&1048575)%3] AS channel FROM generate_series(1,{n}) i;
";

/// The measures a report has beside the one drawn.
const MEASURES: &[(&str, &str)] = &[
    ("Units", "SUM(Sales[qty])"),
    ("Amount", "SUMX(Sales, Sales[qty] * Sales[price])"),
    ("Orders", "COUNTROWS(Sales)"),
    ("Clients", "DISTINCTCOUNT(Sales[customer_id])"),
    ("Mean", "DIVIDE([Amount], [Units])"),
    ("Target", "100"),
    ("Everything", "CALCULATE([Units], ALL(Sales))"),
    ("Share", "DIVIDE([Units], CALCULATE([Units], ALL(Sales)))"),
    (
        "Names",
        "CONCATENATEX(ALL('Product'[name]), 'Product'[name], \", \")",
    ),
    ("Label", "IF([Units] > 5, \"many\", \"few\")"),
    ("Web", "CALCULATE([Units], Sales[channel] = \"Web\")"),
    ("To Date", "TOTALYTD([Units], 'Calendar'[day])"),
    (
        "Last Month",
        "CALCULATE([Units], DATEADD('Calendar'[day], -1, MONTH))",
    ),
    ("Rank", "RANKX(ALL('Product'[name]), [Units])"),
    ("All Products", "CALCULATE([Units], REMOVEFILTERS('Product'))"),
    ("Best", "MAXX(VALUES('Product'[name]), [Units])"),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    if let (Some("sql"), Some(n)) = (arg(0), arg(1)) {
        let seed = std::env::var("BICRAFT_BENCH_SEED").unwrap_or_else(|_| "0".into());
        println!("{}", TABLES.replace("{n}", n).replace("{seed}", &seed));
        return ExitCode::SUCCESS;
    }
    let done = match (arg(0), arg(1), arg(2)) {
        (Some("steps"), Some(file), None) => steps(file),
        (Some(mode), Some(rows), Some(what)) => run(mode, rows, what, arg(3)),
        _ => Err("MODE ROWS WHAT [MEASURE,…]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("export_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The process's peak resident memory, in MB; 0 where `/proc` does not say it.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|l| l.starts_with("VmHWM:"));
    line.and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

fn ask(s: &mut Session, id: &str, p: Value) -> Result<Value, String> {
    s.execute(id, &p).map_err(|e| format!("{id}: {e}"))
}

/// The commands of the file `path`, one after the other.
fn steps(path: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let all: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    let mut s = Session::new();
    let mut last = Value::Null;
    for step in &all {
        let id = step["command"].as_str().unwrap_or_default();
        let mut params = step["params"].clone();
        if params["visual"] == json!("it") {
            params["visual"] = last.clone();
        }
        let t = Instant::now();
        let told = ask(&mut s, id, params);
        let took = t.elapsed().as_secs_f64();
        if step["timed"] != json!(true) {
            let told = told?;
            if id == "visual.add" {
                last = told["visual"].clone();
            }
            continue;
        }
        // (what is refused takes its time too)
        let told = match told {
            Ok(v) => {
                json!({"rows": v["rows"], "total_rows": v["total_rows"], "bytes": v["bytes"], "warnings": v["warnings"]})
            }
            Err(e) => json!({"refused": e}),
        };
        println!("{took:.3}\t{}\t{told}", peak());
    }
    Ok(())
}

/// A table of the model, its name at the server, and its columns, each with its type.
type Held = (&'static str, String, &'static [(&'static str, &'static str)]);

fn run(mode: &str, rows: &str, what: &str, only: Option<&str>) -> Result<(), String> {
    let server = std::env::var("BICRAFT_BENCH_SERVER").unwrap_or_else(|_| "localhost:5432".into());
    let mut s = Session::new();
    ask(&mut s, "model.new", json!({"name": "Shop"}))?;
    let tables: [Held; 4] = [
        (
            "Sales",
            format!("sales_{rows}"),
            &[
                ("line", "int64"),
                ("day", "dateTime"),
                ("product_id", "int64"),
                ("customer_id", "int64"),
                ("qty", "int64"),
                ("price", "decimal"),
                ("channel", "string"),
            ],
        ),
        (
            "Product",
            "product".into(),
            &[
                ("product_id", "int64"),
                ("name", "string"),
                ("category", "string"),
            ],
        ),
        (
            "Customer",
            "customer".into(),
            &[
                ("customer_id", "int64"),
                ("customer", "string"),
                ("region", "string"),
            ],
        ),
        (
            "Calendar",
            "calendar".into(),
            &[("day", "dateTime"), ("year", "int64"), ("month", "int64")],
        ),
    ];
    for (name, source, columns) in tables {
        let m = format!(
            "let Source = PostgreSQL.Database(\"{server}\", \"postgres\"), T = Source{{[Schema=\"public\", Item=\"{source}\"]}}[Data] in T"
        );
        let part = json!({"source_type": "m", "expression": m});
        ask(&mut s, "table.add", json!({"name": name, "partition": part}))?;
        for (column, kind) in columns {
            let p = json!({"table": name, "name": column, "data_type": kind, "source_column": column});
            ask(&mut s, "column.add", p)?;
        }
        if mode == "directquery" {
            let p = json!({"table": name, "mode": "directQuery"});
            ask(&mut s, "table.set_storage_mode", p)?;
        }
    }
    for (from, to) in [
        ("Sales[day]", "Calendar[day]"),
        ("Sales[product_id]", "Product[product_id]"),
        ("Sales[customer_id]", "Customer[customer_id]"),
    ] {
        ask(&mut s, "relationship.add", json!({"from": from, "to": to}))?;
    }
    let mut kept: Vec<&str> = Vec::new();
    for (name, dax) in MEASURES {
        if only.is_none_or(|o| o.split(',').any(|m| m == *name)) {
            kept.push(name);
        }
        // (a measure not asked for is hidden: the export leaves it out)
        let hidden = !kept.contains(name);
        let p = json!({"table": "Sales", "name": name, "expression": dax, "hidden": hidden});
        ask(&mut s, "measure.add", p)?;
    }
    ask(&mut s, "report.new", json!({}))?;
    ask(
        &mut s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    )?;
    ask(&mut s, "page.add", json!({"display_name": "Main"}))?;
    let first = kept.first().copied().unwrap_or("Units");
    let field = |role: &str, f: &str| json!({"role": role, "field": f});
    let measure = |m: &&str| field("Values", &format!("Sales[{m}]"));
    let columns = [
        "line",
        "day",
        "product_id",
        "customer_id",
        "qty",
        "price",
        "channel",
    ];
    let (kind, fields) = match what {
        "table-csv" | "table-xlsx" | "rows" => {
            let own = columns.iter().map(|c| field("Values", &format!("Sales[{c}]")));
            ("tableEx", own.chain(kept.iter().map(measure)).collect::<Vec<_>>())
        }
        _ => (
            "lineChart",
            vec![
                field("Category", "Calendar[day]"),
                field("Y", &format!("Sales[{first}]")),
            ],
        ),
    };
    let made = ask(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 400, "height": 300, "fields": fields}),
    )?;
    let visual = made["visual"].clone();
    let t = Instant::now();
    let mut _held = None;
    if mode == "directquery" {
        let allow = json!({"allow_connectors": ["postgresql"], "max_rows": 2_000_000});
        ask(&mut s, "view.set_direct_query", allow)?;
    } else {
        let dir = bicraft_env::scratch::Scratch::new("export-bench").map_err(|e| e.to_string())?;
        let pbix = dir.path().join("shop.pbix");
        ask(
            &mut s,
            "file.save_as",
            json!({"path": pbix, "format": "pbix", "empty_tables": true}),
        )?;
        ask(
            &mut s,
            "model.refresh",
            json!({"allow_connectors": ["postgresql"]}),
        )?;
        // (what is asked reads the file)
        _held = Some(dir);
    }
    println!(
        "{mode} {rows}: ready {:.2} s, peak {} MB",
        t.elapsed().as_secs_f64(),
        peak()
    );
    let out = std::env::var("BICRAFT_BENCH_OUT").ok();
    let t = Instant::now();
    let told = match what {
        "records" => ask(
            &mut s,
            "visual.records",
            json!({"page": "Main", "visual": visual, "limit": 10_000}),
        ),
        "rows" => ask(
            &mut s,
            "visual.rows",
            json!({"page": "Main", "visual": visual, "offset": 0}),
        ),
        _ => {
            let (kind, format) = match what.split_once('-') {
                Some((_, f)) => ("summarized", f),
                None => ("underlying", what),
            };
            let out = out.clone().unwrap_or_else(|| format!("export_bench.{format}"));
            let p = json!({"page": "Main", "visual": visual, "kind": kind, "format": format, "out": out});
            ask(&mut s, "visual.export_data", p)
        }
    };
    let took = t.elapsed().as_secs_f64();
    let mut told = told?;
    for long in ["columns", "data", "rows", "query"] {
        if told[long].is_array() || told[long].is_object() {
            told[long] = json!("…");
        }
    }
    println!(
        "{what} {}: {took:.3} s, peak {} MB",
        only.unwrap_or("all"),
        peak()
    );
    println!("    {told}");
    Ok(())
}

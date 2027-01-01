//! A page whose slicers are clicked one choice after the other (`docs/dev/memory-and-files.md`, "A slicer clicked
//! again"): how long each visual takes, and how many rows of the facts it reads, at the first choices and at the next ones.
//! `cargo run --release -p bicraft-engine --example slicer_bench -- FILE.pbix [ROWS]` makes FILE of synthetic rows when
//! it is not there.
//!
//! Role: measure query session (cli)
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

/// The visuals of the page: `{}` stands for what its slicers keep.
const PAGE: &[(&str, &str)] = &[
    ("card: sum", "SUMMARIZECOLUMNS({} \"v\", SUM(Sales[Amount]))"),
    (
        "card: rows and average",
        "SUMMARIZECOLUMNS({} \"n\", COUNTROWS(Sales), \"a\", AVERAGE(Sales[Amount]))",
    ),
    (
        "card: customers",
        "SUMMARIZECOLUMNS({} \"c\", DISTINCTCOUNT(Sales[Customer]))",
    ),
    (
        "columns by region",
        "SUMMARIZECOLUMNS(Sales[Region], {} \"v\", SUM(Sales[Amount])) ORDER BY Sales[Region]",
    ),
    (
        "line and last year's",
        "SUMMARIZECOLUMNS(Dates[Month], {} \"v\", SUM(Sales[Amount]), \"p\", CALCULATE(SUM(Sales[Amount]), SAMEPERIODLASTYEAR(Dates[Date]))) ORDER BY Dates[Month]",
    ),
    (
        "table by category and region",
        "SUMMARIZECOLUMNS(Products[Category], Sales[Region], {} \"v\", SUM(Sales[Amount]), \"q\", SUM(Sales[Qty])) ORDER BY Products[Category], Sales[Region]",
    ),
];

/// Those of a slicer on a table with a fifth as many rows as the facts: a town of a thousand, then some segments of forty.
const LARGE: &[(&str, &str)] = &[
    (
        "one town: sum",
        "SUMMARIZECOLUMNS({town} \"v\", SUM(Sales[Amount]))",
    ),
    (
        "one town: by region",
        "SUMMARIZECOLUMNS(Sales[Region], {town} \"v\", SUM(Sales[Amount])) ORDER BY Sales[Region]",
    ),
    (
        "segments: sum",
        "SUMMARIZECOLUMNS({segments} \"v\", SUM(Sales[Amount]))",
    ),
    (
        "segments: by region",
        "SUMMARIZECOLUMNS(Sales[Region], {segments} \"v\", SUM(Sales[Amount])) ORDER BY Sales[Region]",
    ),
    (
        "segments: customers",
        "SUMMARIZECOLUMNS({segments} \"c\", DISTINCTCOUNT(Sales[Customer]))",
    ),
];

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn make(path: &Path, rows: u64) {
    let dir = path.parent().unwrap();
    let mut csv = String::from("Day,Product,Customer,Region,Qty,Amount\n");
    let mut x = 7u64;
    for _ in 0..rows {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let r = x >> 20;
        let (day, product, customer) = (45_292 + r % 1461, r / 1461 % 5_000, r / 91 % (rows / 5).max(1));
        let (region, qty, amount) = (r / 13 % 8, r / 17 % 9 + 1, r / 1009 % 2000);
        writeln!(csv, "{day},{product},{customer},R{region},{qty},{amount}").unwrap();
    }
    std::fs::write(dir.join("slicer-sales.csv"), csv).unwrap();
    let products: String = (0..5_000u64).map(|k| format!("{k},C{}\n", k * 7 % 12)).collect();
    std::fs::write(
        dir.join("slicer-products.csv"),
        format!("Product,Category\n{products}"),
    )
    .unwrap();
    let customers: String = (0..(rows / 5).max(1))
        .map(|k| format!("{k},T{},S{}\n", k * 31 % 1_009, k * 17 % 41))
        .collect();
    std::fs::write(
        dir.join("slicer-customers.csv"),
        format!("Customer,Town,Segment\n{customers}"),
    )
    .unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Bench"}));
    for (name, columns) in [
        (
            "Sales",
            &["Day", "Product", "Customer", "Region", "Qty", "Amount"][..],
        ),
        ("Products", &["Product", "Category"][..]),
        ("Customers", &["Customer", "Town", "Segment"][..]),
    ] {
        let kind = |c: &str| match c {
            "Region" | "Category" | "Town" | "Segment" => ("type text", "string"),
            "Day" => ("type date", "dateTime"),
            _ => ("Int64.Type", "int64"),
        };
        let types: Vec<String> = (columns.iter())
            .map(|c| match *c {
                // (written as a day's number)
                "Day" => "{\"Day\", Int64.Type}".into(),
                c => format!("{{\"{c}\", {}}}", kind(c).0),
            })
            .collect();
        let days = match name {
            "Sales" => ", D = Table.TransformColumnTypes(T, {{\"Day\", type date}}) in D",
            _ => " in T",
        };
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{}}}){days}",
            dir.join(format!("slicer-{}.csv", name.to_lowercase())).display(),
            types.join(", ")
        );
        let source = json!({"source_type": "m", "expression": m});
        run(&mut s, "table.add", json!({"name": name, "partition": source}));
        for c in columns {
            let p = json!({"table": name, "name": c, "data_type": kind(c).1, "source_column": c});
            run(&mut s, "column.add", p);
        }
    }
    let dates = "ADDCOLUMNS(CALENDAR(DATE(2024, 1, 1), DATE(2027, 12, 31)), \"Year\", YEAR([Date]), \"Month\", YEAR([Date]) * 100 + MONTH([Date]))";
    run(
        &mut s,
        "table.add",
        json!({"name": "Dates", "partition": {"source_type": "calculated", "expression": dates}}),
    );
    for (c, ty) in [("Date", "dateTime"), ("Year", "int64"), ("Month", "int64")] {
        let p = json!({"table": "Dates", "name": c, "data_type": ty, "source_column": format!("[{c}]")});
        // (a calculated table may have its columns already)
        let _ = s.execute("column.add", &p);
    }
    for (from, to) in [
        ("Sales[Product]", "Products[Product]"),
        ("Sales[Day]", "Dates[Date]"),
        ("Sales[Customer]", "Customers[Customer]"),
    ] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    run(&mut s, "file.save_as", json!({"path": path, "data_root": dir}));
}

/// What the slicers keep at click `k`: a year or two, some categories; each click changes one of them.
fn choice(k: usize) -> String {
    let (year, from) = (2025 + k.div_ceil(2) % 3, k / 2 % 9);
    format!(
        "TREATAS({{{year}}}, Dates[Year]), TREATAS({{\"C{from}\", \"C{}\"}}, Products[Category]),",
        from + 2
    )
}

/// `q` as asked at click `k`.
fn asked(q: &str, k: usize) -> String {
    let segments: Vec<String> = (0..6).map(|i| format!("\"S{}\"", (k * 5 + i * 7) % 41)).collect();
    q.replace("{}", &choice(k))
        .replace(
            "{town}",
            &format!("TREATAS({{\"T{}\"}}, Customers[Town]),", 17 * (k + 1)),
        )
        .replace(
            "{segments}",
            &format!("TREATAS({{{}}}, Customers[Segment]),", segments.join(", ")),
        )
}

/// The milliseconds that `q` takes, its rows, and those of the facts it reads (told where `detail`).
fn ask(s: &mut Session, q: &str, detail: bool) -> (f64, Value, u64) {
    let p = json!({"query": format!("EVALUATE {q}"), "timeout_ms": 600_000, "detail": detail});
    let t = Instant::now();
    let v = run(s, "dax.evaluate", p);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let requests = v["detail"]["requests"].as_array().into_iter().flatten();
    let read = requests.filter_map(|r| r["rows_scanned"].as_u64()).sum();
    (ms, v["results"].clone(), read)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let path = Path::new(a.get(1).expect("FILE.pbix"));
    if !path.exists() {
        make(path, a.get(2).and_then(|v| v.parse().ok()).unwrap_or(5_000_000));
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let (clicks, warm) = (18usize, 6usize);
    // the columns read once, so that the first click is not that of a file just opened
    for (_, q) in PAGE.iter().chain(LARGE) {
        ask(&mut s, &asked(q, 0), false);
    }
    println!("| visual | first clicks ms | next clicks ms | rows read a click, first | next | wrong |");
    let mut page = [0.0f64; 2];
    for (i, (name, q)) in PAGE.iter().chain(LARGE).enumerate() {
        let (mut ms, mut read, mut wrong) = ([const { Vec::new() }; 2], [0u64; 2], 0usize);
        // (timed without the detail, then read with it, on an empty cache both)
        for detail in [false, true] {
            run(&mut s, "dax.clear_cache", json!({}));
            let mut shown = Vec::new();
            for k in 0..clicks {
                let (took, rows, scanned) = ask(&mut s, &asked(q, k), detail);
                let late = usize::from(k >= warm);
                match detail {
                    true => read[late] += scanned,
                    false => ms[late].push(took),
                }
                shown.push(rows);
            }
            if detail {
                for (k, rows) in shown.iter().enumerate() {
                    run(&mut s, "dax.clear_cache", json!({}));
                    wrong += usize::from(ask(&mut s, &asked(q, k), false).1 != *rows);
                }
            }
        }
        let mid = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let [first, next] = &mut ms;
        let (first, next) = (mid(first), mid(next));
        if i < PAGE.len() {
            page[0] += first;
            page[1] += next;
        }
        println!(
            "| {name} | {first:.2} | {next:.2} | {} | {} | {wrong} |",
            read[0] / warm as u64,
            read[1] / (clicks - warm) as u64
        );
    }
    println!("| the page | {:.1} | {:.1} | | | |", page[0], page[1]);
}

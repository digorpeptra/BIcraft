//! Questions asked at once on one session, from an empty cache (`docs/server/web-deployment.md`, "Concurrency on one
//! workspace"): how long each waits, and whether its answer is the one it has alone.
//! `cargo run --release -p bicraft-engine --example readers_bench -- FILE.pbix [ROWS] [WAVES]` makes FILE of synthetic
//! rows when it is not there; `BICRAFT_BATCH=1` asks the plan by blocks, `BICRAFT_SCAN_THREADS` and `taskset` give fewer
//! processors.
//!
//! Role: measure query session (cli)
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Barrier;
use std::time::Instant;

use bicraft_engine::{ServedRoles, Session, served_roles};
use serde_json::{Value, json};

const PAGE: &[&str] = &[
    "ROW(\"t\", SUM(Sales[Amount]), \"n\", COUNTROWS(Sales), \"c\", DISTINCTCOUNT(Sales[Customer]))",
    "SUMMARIZECOLUMNS(Products[Category], \"t\", SUM(Sales[Amount])) ORDER BY Products[Category]",
    "SUMMARIZECOLUMNS(Sales[Region], \"t\", SUM(Sales[Amount]), \"q\", SUM(Sales[Qty])) ORDER BY Sales[Region]",
    "SUMMARIZECOLUMNS(Sales[Day], \"t\", SUM(Sales[Amount])) ORDER BY Sales[Day]",
    "SUMMARIZECOLUMNS(Products[Category], Sales[Region], \"d\", DISTINCTCOUNT(Sales[Customer])) ORDER BY Products[Category], Sales[Region]",
    "TOPN(10, SUMMARIZECOLUMNS(Sales[Product], \"t\", SUM(Sales[Amount])), [t], DESC, Sales[Product]) ORDER BY [t] DESC, Sales[Product]",
    "SUMMARIZECOLUMNS(Products[Category], \"w\", SUMX(Sales, Sales[Qty] * RELATED(Products[Price]))) ORDER BY Products[Category]",
    "ROW(\"f\", CALCULATE(SUM(Sales[Amount]), Products[Category] = \"C3\", Sales[Qty] > 5))",
    "SUMMARIZECOLUMNS(Sales[Region], \"m\", MEDIAN(Sales[Amount]), \"a\", AVERAGE(Sales[Qty])) ORDER BY Sales[Region]",
    "ROW(\"n\", COUNTROWS(FILTER(VALUES(Sales[Customer]), CALCULATE(SUM(Sales[Amount])) > 6000)))",
    "ADDCOLUMNS(VALUES(Products[Category]), \"r\", RANKX(ALL(Products[Category]), CALCULATE(SUM(Sales[Amount])))) ORDER BY Products[Category]",
    "TOPN(10, SUMMARIZECOLUMNS(Sales[Customer], \"t\", SUM(Sales[Amount])), [t], DESC, Sales[Customer]) ORDER BY [t] DESC, Sales[Customer]",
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
        let (day, product, customer) = (r % 730, r / 730 % 20_000, r / 91 % 200_000);
        let (region, qty, amount) = (r / 13 % 8, r / 17 % 9 + 1, r / 1009 % 2000);
        writeln!(csv, "{day},{product},{customer},R{region},{qty},{amount}").unwrap();
    }
    std::fs::write(dir.join("bench-sales.csv"), csv).unwrap();
    let products: String = (0..20_000u64)
        .map(|k| format!("{k},C{},{}\n", k * 7 % 12, k % 90 + 1))
        .collect();
    std::fs::write(
        dir.join("bench-products.csv"),
        format!("Product,Category,Price\n{products}"),
    )
    .unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Bench"}));
    let sales = ["Day", "Product", "Customer", "Region", "Qty", "Amount"];
    for (name, columns) in [
        ("Sales", &sales[..]),
        ("Products", &["Product", "Category", "Price"][..]),
    ] {
        let text = |c: &str| c == "Region" || c == "Category";
        let types: Vec<String> = (columns.iter())
            .map(|c| {
                format!(
                    "{{\"{c}\", {}}}",
                    if text(c) { "type text" } else { "Int64.Type" }
                )
            })
            .collect();
        let m = format!(
            "let S = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(S), T = Table.TransformColumnTypes(H, {{{}}}) in T",
            dir.join(format!("bench-{}.csv", name.to_lowercase())).display(),
            types.join(", ")
        );
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for c in columns {
            let ty = if text(c) { "string" } else { "int64" };
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Product]", "to": "Products[Product]"}),
    );
    run(&mut s, "role.add", json!({"name": "Most"}));
    let filter = json!({"role": "Most", "table": "Sales", "filter_expression": "Sales[Region] <> \"R3\""});
    run(&mut s, "role.set_filter", filter);
    run(&mut s, "file.save_as", json!({"path": path, "data_root": dir}));
}

fn ask(s: &Session, q: usize, role: bool) -> (f64, Value) {
    let _roles = role.then(|| {
        served_roles(Some(ServedRoles {
            roles: vec!["Most".into()],
            user: "reader@test".into(),
            custom_data: None,
        }))
    });
    let p = json!({"query": format!("EVALUATE {}", PAGE[q % PAGE.len()]), "timeout_ms": 600_000});
    let t = Instant::now();
    let v = s.execute_shared("dax.evaluate", &p, None).unwrap();
    (t.elapsed().as_secs_f64() * 1e3, v["results"].clone())
}

/// Megabytes the process held at most since the last call.
fn peak() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = status.lines().find_map(|l| l.strip_prefix("VmHWM:"));
    let kb = kb.and_then(|l| l.trim().trim_end_matches(" kB").parse::<f64>().ok());
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    kb.unwrap_or(0.0) / 1024.0
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let path = Path::new(a.get(1).expect("FILE.pbix"));
    let of = |i: usize, or: u64| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(or);
    if !path.exists() {
        make(path, of(2, 2_000_000));
    }
    let waves = of(3, 6) as usize;
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let tmp = json!({"table": "Sales", "name": "Tmp", "expression": "0"});
    run(&mut s, "measure.add", tmp);
    println!("| who | at once | median ms | 95th ms | longest ms | a wave ms | peak MB | wrong |");
    for role in [false, true] {
        let right: Vec<Value> = (0..PAGE.len()).map(|q| ask(&s, q, role).1).collect();
        for n in [1usize, 4, 12, 40] {
            // (one alone asks each question, as twelve do)
            let waves = if n == 1 { PAGE.len() * 2 } else { waves };
            let (mut all, mut wrong, mut whole) = (Vec::new(), 0usize, Vec::new());
            peak();
            for w in 0..waves {
                run(&mut s, "dax.clear_cache", json!({}));
                if role {
                    // (the states of roles have caches of their own)
                    let e = json!({"name": "Tmp", "expression": (n * 1000 + w).to_string()});
                    run(&mut s, "measure.set", e);
                }
                let (s, right, together) = (&s, &right, &Barrier::new(n));
                let t = Instant::now();
                let got: Vec<(f64, bool)> = std::thread::scope(|sc| {
                    let one = |i: usize| {
                        let q = (i + w * if n == 1 { 1 } else { 5 }) % PAGE.len();
                        sc.spawn(move || {
                            together.wait();
                            let (ms, v) = ask(s, q, role);
                            (ms, v == right[q])
                        })
                    };
                    let hs: Vec<_> = (0..n).map(one).collect();
                    hs.into_iter().map(|h| h.join().unwrap()).collect()
                });
                whole.push(t.elapsed().as_secs_f64() * 1e3);
                wrong += got.iter().filter(|(_, ok)| !ok).count();
                all.extend(got.into_iter().map(|(ms, _)| ms));
            }
            all.sort_by(f64::total_cmp);
            whole.sort_by(f64::total_cmp);
            let at = |p: usize| all[(all.len() * p / 100).min(all.len() - 1)];
            println!(
                "| {} | {n} | {:.1} | {:.1} | {:.1} | {:.0} | {:.0} | {wrong} |",
                if role { "a role" } else { "everybody" },
                at(50),
                at(95),
                all[all.len() - 1],
                whole[whole.len() / 2],
                peak()
            );
        }
    }
    // a short question asked while the heaviest runs
    let mut short = Vec::new();
    for _ in 0..20 {
        run(&mut s, "dax.clear_cache", json!({}));
        ask(&s, 2, false);
        std::thread::scope(|sc| {
            let heavy = sc.spawn(|| ask(&s, 4, false));
            std::thread::sleep(std::time::Duration::from_millis(5));
            short.push(ask(&s, 7, false).0);
            heavy.join().unwrap();
        });
    }
    short.sort_by(f64::total_cmp);
    println!(
        "a short question behind a heavy one: median {:.1} ms, longest {:.1} ms",
        short[10], short[19]
    );
}

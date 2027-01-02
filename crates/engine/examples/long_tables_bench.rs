//! Dev aid: long tables of a page in many orders (G1176): how long each takes to show its first rows, or what it is refused for,
//! and the same once more, asked for a window further down.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example long_tables_bench -- FILE.pbix ROWS [WORD…]
//! ```
//!
//! `FILE.pbix` is written when it is not there: `ROWS` sales of four years, 100,000 customers and 2,000 products, drawn with a fixed
//! seed. Each table of [`TABLES`] whose name holds one of the `WORD`s (all of them without a word) is asked of a session of its own,
//! which has just opened the file. With `dax` among the words, its first rows are asked by a query instead. A word that begins with
//! `EVALUATE` is a query of its own: asked of the file just opened, then the median of five times with nothing kept from one to the
//! next; with `in-turn`, each is asked once, one after the other in one session.
//!
//! `several` among the words, when the file is written, adds to it: `Kind`, two or three kinds of each product, related many-to-many to
//! the sales; `Back`, a fifth as many returns of the same tables; and `Visit`, a tenth as many visits of `Guest`, four times as many
//! guests of long names.

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::{Session, SnapshotLimits};
use serde_json::{Value, json};

const DAYS: u64 = 1_461;
const CUSTOMERS: u64 = 100_000;
const PRODUCTS: u64 = 2_000;

const MEASURES: &[(&str, &str)] = &[
    ("Units", "SUM(Sales[Qty])"),
    ("Price", "AVERAGE(Sales[Tarif])"),
    ("Amount", "SUMX(Sales, Sales[Qty] * Sales[Tarif])"),
    (
        "Margin",
        "DIVIDE(SUM(Sales[Tarif]) - SUM(Sales[Cost]), SUM(Sales[Tarif]))",
    ),
    ("Mean", "DIVIDE([Amount], [Units])"),
];

/// Its name, its columns and values, and the field it is sorted by, `-` before it from the largest.
type Table = (&'static str, &'static [&'static str], &'static str);

const DCP: [&str; 3] = ["Cal[Date]", "Cust[Name]", "Prod[Name]"];

const TABLES: &[Table] = &[
    ("columns units", &[DCP[0], DCP[1], DCP[2], "[Units]"], "Cal[Date]"),
    ("least average", &[DCP[0], DCP[1], DCP[2], "[Price]"], "[Price]"),
    (
        "largest average",
        &[DCP[0], DCP[1], DCP[2], "[Price]"],
        "-[Price]",
    ),
    ("least sum", &[DCP[0], DCP[1], DCP[2], "[Units]"], "[Units]"),
    ("largest sum", &[DCP[0], DCP[1], DCP[2], "[Units]"], "-[Units]"),
    ("least amount", &[DCP[0], DCP[1], DCP[2], "[Amount]"], "[Amount]"),
    (
        "largest amount",
        &[DCP[0], DCP[1], DCP[2], "[Amount]"],
        "-[Amount]",
    ),
    ("least ratio", &[DCP[0], DCP[1], DCP[2], "[Mean]"], "[Mean]"),
    ("largest ratio", &[DCP[0], DCP[1], DCP[2], "[Mean]"], "-[Mean]"),
    ("least margin", &[DCP[0], DCP[1], DCP[2], "[Margin]"], "[Margin]"),
    (
        "least units and",
        &[DCP[0], DCP[1], DCP[2], "[Units]", "[Price]"],
        "[Units]",
    ),
    (
        "least beside",
        &[DCP[0], DCP[1], DCP[2], "[Units]", "[Price]"],
        "[Price]",
    ),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.as_slice() {
        [file, rows, words @ ..] => run(Path::new(file), rows, words),
        _ => Err("FILE.pbix ROWS [WORD…]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("long_tables_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn ask(s: &mut Session, id: &str, p: &Value) -> Result<Value, String> {
    s.execute(id, p).map_err(|e| format!("{id}: {e}"))
}

/// A number drawn from `state`.
fn draw(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
}

/// Writes the file `to`, `rows` sales.
fn made(to: &Path, rows: u64, several: bool) -> Result<(), String> {
    let told = |e: std::io::Error| e.to_string();
    let dir = bicraft_env::scratch::Scratch::new("long-tables").map_err(told)?;
    let at = |name: &str| dir.path().join(name);
    let file = |name: &str| -> Result<std::io::BufWriter<std::fs::File>, String> {
        Ok(std::io::BufWriter::new(
            std::fs::File::create(at(name)).map_err(told)?,
        ))
    };
    let mut state = 20_270_101;
    let mut f = file("sales.csv")?;
    writeln!(f, "Day,Customer,Product,Qty,Tarif,Cost").map_err(told)?;
    for _ in 0..rows {
        let (day, customer) = (draw(&mut state) % DAYS, draw(&mut state) % CUSTOMERS);
        let (product, qty) = (draw(&mut state) % PRODUCTS, 1 + draw(&mut state) % 20);
        let price = 100 + draw(&mut state) % 99_900;
        let cost = price * (40 + draw(&mut state) % 50) / 100;
        writeln!(
            f,
            "{day},{},{},{qty},{}.{:02},{}.{:02}",
            customer + 1,
            product + 1,
            price / 100,
            price % 100,
            cost / 100,
            cost % 100
        )
        .map_err(told)?;
    }
    f.flush().map_err(told)?;
    for (name, n) in [("Cust", CUSTOMERS), ("Prod", PRODUCTS)] {
        let mut f = file(&format!("{name}.csv"))?;
        writeln!(f, "Id,Name").map_err(told)?;
        for i in 1..=n {
            writeln!(f, "{i},{name} {:06}", i * 7_919 % (n + 1)).map_err(told)?;
        }
        f.flush().map_err(told)?;
    }
    if several {
        let mut f = file("kind.csv")?;
        writeln!(f, "Product,Kind").map_err(told)?;
        for product in 1..=PRODUCTS {
            for k in 0..2 + draw(&mut state) % 2 {
                writeln!(f, "{product},Kind {:03}", (product * 7 + k * 31) % 200).map_err(told)?;
            }
        }
        f.flush().map_err(told)?;
        let mut f = file("back.csv")?;
        writeln!(f, "Day,Customer,Product,Given").map_err(told)?;
        for _ in 0..rows / 5 {
            let (day, customer) = (draw(&mut state) % DAYS, draw(&mut state) % CUSTOMERS);
            let (product, given) = (draw(&mut state) % PRODUCTS, 1 + draw(&mut state) % 5);
            writeln!(f, "{day},{},{},{given}", customer + 1, product + 1).map_err(told)?;
        }
        f.flush().map_err(told)?;
        let guests = rows / 10 * 4;
        let (mut f, mut g) = (file("visit.csv")?, file("guest.csv")?);
        writeln!(f, "Guest,Nights").map_err(told)?;
        for _ in 0..rows / 10 {
            let (guest, nights) = (1 + draw(&mut state) % guests, 1 + draw(&mut state) % 9);
            writeln!(f, "{guest},{nights}").map_err(told)?;
        }
        writeln!(g, "Id,Name,Town").map_err(told)?;
        for i in 1..=guests {
            let long = "the guest whose name is written in full with the street and the floor of a house";
            writeln!(
                g,
                "{i},{long} {:08},Town {:04}",
                i * 7_919 % (guests + 1),
                i % 5_000
            )
            .map_err(told)?;
        }
        f.flush().map_err(told)?;
        g.flush().map_err(told)?;
    }
    let mut s = Session::new();
    ask(&mut s, "model.new", &json!({"name": "Long"}))?;
    let root = dir.path();
    let typed = |file: &str, types: &str| {
        let path = at(file).display().to_string();
        format!(
            "let T = Table.PromoteHeaders(Csv.Document(File.Contents(\"{path}\"), [Delimiter=\",\", Encoding=65001])), \
             U = Table.TransformColumnTypes(T, {{{types}}}, \"en-US\") in U"
        )
    };
    let sales = typed(
        "sales.csv",
        "{\"Day\", Int64.Type}, {\"Customer\", Int64.Type}, {\"Product\", Int64.Type}, {\"Qty\", Int64.Type}, \
         {\"Tarif\", Currency.Type}, {\"Cost\", Currency.Type}",
    );
    let calendar = format!(
        "let D = List.Numbers(0, {DAYS}), T = Table.FromList(D, Splitter.SplitByNothing(), {{\"Id\"}}), \
         A = Table.AddColumn(T, \"Date\", each Date.AddDays(#date(2021, 1, 1), [Id]), type date), \
         U = Table.TransformColumnTypes(A, {{{{\"Id\", Int64.Type}}}}) in U"
    );
    let own = "{\"Id\", Int64.Type}, {\"Name\", type text}";
    for (name, m) in [
        ("Sales", sales),
        ("Cust", typed("Cust.csv", own)),
        ("Prod", typed("Prod.csv", own)),
        ("Cal", calendar),
    ] {
        ask(
            &mut s,
            "table.import",
            &json!({"name": name, "m": m, "data_root": root}),
        )?;
    }
    for (from, to) in [("Day", "Cal"), ("Customer", "Cust"), ("Product", "Prod")] {
        let p = json!({"from": format!("Sales[{from}]"), "to": format!("{to}[Id]")});
        ask(&mut s, "relationship.add", &p)?;
    }
    if several {
        let whole = |names: &[&str]| -> String {
            let typed = names.iter().map(|n| format!("{{\"{n}\", Int64.Type}}"));
            typed.collect::<Vec<_>>().join(", ")
        };
        for (name, file, types) in [
            (
                "Kind",
                "kind.csv",
                format!("{}, {{\"Kind\", type text}}", whole(&["Product"])),
            ),
            (
                "Back",
                "back.csv",
                whole(&["Day", "Customer", "Product", "Given"]),
            ),
            ("Visit", "visit.csv", whole(&["Guest", "Nights"])),
            (
                "Guest",
                "guest.csv",
                format!(
                    "{}, {{\"Name\", type text}}, {{\"Town\", type text}}",
                    whole(&["Id"])
                ),
            ),
        ] {
            let p = json!({"name": name, "m": typed(file, &types), "data_root": root});
            ask(&mut s, "table.import", &p)?;
        }
        for (from, to, many) in [
            ("Sales[Product]", "Kind[Product]", true),
            ("Back[Day]", "Cal[Id]", false),
            ("Back[Customer]", "Cust[Id]", false),
            ("Back[Product]", "Prod[Id]", false),
            ("Visit[Guest]", "Guest[Id]", false),
        ] {
            let mut p = json!({"from": from, "to": to});
            if many {
                p["to_cardinality"] = json!("many");
            }
            ask(&mut s, "relationship.add", &p)?;
        }
    }
    for (name, dax) in MEASURES {
        let p = json!({"table": "Sales", "name": name, "expression": dax});
        ask(&mut s, "measure.add", &p)?;
    }
    ask(&mut s, "report.new", &json!({}))?;
    ask(
        &mut s,
        "file.save_as",
        &json!({"path": to, "format": "pbix", "data_root": root}),
    )?;
    Ok(())
}

/// The times of the query `q` over `file`.
fn asked(file: &Path, q: &str) -> Result<(), String> {
    let mut s = Session::new();
    ask(&mut s, "file.open", &json!({"path": file}))?;
    let (mut times, mut rows) = (Vec::new(), Value::Null);
    for _ in 0..6 {
        ask(&mut s, "dax.clear_cache", &json!({}))?;
        let t = Instant::now();
        rows = ask(&mut s, "dax.evaluate", &json!({"query": q}))?["results"][0]["rows"].clone();
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let first = times.remove(0);
    times.sort_by(f64::total_cmp);
    let told = rows.as_array().map_or(0, Vec::len);
    println!(
        "{first:.0} ms, then {:.1}\t{told} rows, first {}\t{q}",
        times[2], rows[0]
    );
    Ok(())
}

fn run(file: &Path, rows: &str, words: &[String]) -> Result<(), String> {
    if !file.exists() {
        let t = Instant::now();
        let several = words.iter().any(|w| w == "several");
        made(file, rows.parse().map_err(|_| "ROWS")?, several)?;
        println!("written in {:.1} s", t.elapsed().as_secs_f64());
    }
    let words: Vec<&String> = words.iter().filter(|w| *w != "several").collect();
    let dax = words.iter().any(|w| *w == "dax");
    let queries: Vec<&String> = (words.iter().copied())
        .filter(|w| w.starts_with("EVALUATE"))
        .collect();
    if words.iter().any(|w| *w == "in-turn") {
        let mut s = Session::new();
        ask(&mut s, "file.open", &json!({"path": file}))?;
        let begun = Instant::now();
        for q in queries {
            let t = Instant::now();
            ask(&mut s, "dax.evaluate", &json!({"query": q}))?;
            println!("{:.0} ms\t{q}", t.elapsed().as_secs_f64() * 1e3);
        }
        println!("{:.0} ms in all", begun.elapsed().as_secs_f64() * 1e3);
        return Ok(());
    }
    if !queries.is_empty() {
        return queries.into_iter().try_for_each(|q| asked(file, q));
    }
    for (name, fields, sort) in TABLES {
        if words.iter().any(|w| *w != "dax") && !words.iter().any(|w| name.contains(w.as_str())) {
            continue;
        }
        let mut s = Session::new();
        ask(&mut s, "file.open", &json!({"path": file}))?;
        let list: Vec<Value> = fields
            .iter()
            .map(|f| match f.strip_prefix('[') {
                Some(m) => json!({"role": "Values", "field": format!("Sales[{m}")}),
                None => json!({"role": "Values", "field": f}),
            })
            .collect();
        ask(&mut s, "page.add", &json!({"display_name": "Main"}))?;
        let page = json!("Main");
        let p = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 900, "height": 600, "fields": list});
        let v = ask(&mut s, "visual.add", &p)?["visual"].clone();
        if dax {
            let (by, way) = match sort.strip_prefix('-') {
                Some(by) => (by, "DESC"),
                None => (*sort, "ASC"),
            };
            let list: Vec<String> = fields
                .iter()
                .map(|f| match f.starts_with('[') {
                    true => format!("\"{}\", {f}", f.trim_matches(['[', ']'])),
                    false => (*f).to_string(),
                })
                .collect();
            let q = format!(
                "EVALUATE TOPN(502, SUMMARIZECOLUMNS({}), {by}, {way}) ORDER BY {by} {way}",
                list.join(", ")
            );
            let t = Instant::now();
            let told = ask(&mut s, "dax.evaluate", &json!({"query": q}))?;
            let took = t.elapsed().as_secs_f64();
            println!("{name}, by a query\t{took:.2}\t{}", told["results"][0]["rows"][0]);
            continue;
        }
        let (by, way) = match sort.strip_prefix('-') {
            Some(by) => (by, "desc"),
            None => (*sort, "asc"),
        };
        let by = match by.strip_prefix('[') {
            Some(m) => format!("Sales[{m}"),
            None => by.to_string(),
        };
        let p = json!({"page": page, "visual": v, "field": by, "direction": way});
        ask(&mut s, "visual.set_sort", &p)?;
        let limits = SnapshotLimits {
            data_budget_ms: 600_000,
            validate: false,
            ..SnapshotLimits::default()
        };
        let t = Instant::now();
        let snap = s.snapshot_with(&limits);
        let took = t.elapsed().as_secs_f64();
        let page_of = |v: &Value| v.as_array().and_then(|p| p.last()).cloned().unwrap_or_default();
        let data = page_of(&page_of(&snap["report"]["pages"])["visuals"])["data"].clone();
        let told = |d: &Value| match d["rows"].as_array() {
            Some(rows) => format!(
                "{} rows, first {}",
                rows.len(),
                rows.first().unwrap_or(&Value::Null)
            ),
            None => format!("{} {}", d["status"], d["reason"]),
        };
        let p = json!({"page": page, "visual": v, "offset": 2_000, "limit": 200});
        let t = Instant::now();
        let window = match s.execute("visual.rows", &p) {
            Ok(w) => told(&w["data"]),
            Err(e) => e.to_string(),
        };
        let then = t.elapsed().as_secs_f64();
        println!("{name}\t{took:.2}\t{}\t{then:.2}\t{window}", told(&data));
        std::io::stdout().flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

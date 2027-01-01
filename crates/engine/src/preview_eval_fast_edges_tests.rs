//! The edges of the fast paths (`docs/dev/engine.md`, "Limits of a request"): a retail model unlike the
//! engine bench's star (snowflaked products, two facts, blanks, missing keys, long calendars), and
//! pairs of queries that differ by one thing, whose times should be close.
//!
//! - `cargo test --release -p bicraft-engine edges_micro -- --ignored --nocapture`: each query of
//!   `preview_eval_edges.txt` (or of the file `BICRAFT_EDGES_FILE`), cold and warm, beside the
//!   first of its family, on the data of `BICRAFT_EDGES_DATA` (several: `,` between them; see
//!   [`shape`]). `BICRAFT_EDGES_ONLY=sum,rank` keeps some families, `BICRAFT_MICRO_ROWS` sets the
//!   rows (default 1 M), `BICRAFT_MICRO_REPS` the runs (default 3, the median is given).
//! - the other tests: each query of the file, on small data of every shape, gives the answer of
//!   the evaluator without the storage engine.

use std::time::Instant;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData, Derived};
use super::held::LISTED;
use super::storage_fuzz::{DAY0, Rng};
use super::storage_tests::{env_rows, evaluate, same};
use super::topn::GROUPING_TOPS;
use crate::Session;

/// The queries, one a line: `family | what changes | query`; the first of a family is what the
/// others are compared with. `@top g ; items ; key ; filters` is the query of a table visual: its
/// first 501 rows in the order of `key`, descending. `@visual fields` is a table on the page, whose
/// first 100 rows are read.
const QUERIES: &str = include_str!("preview_eval_edges.txt");

/// What a retail model is made of. One field changed at a time shows what a path asks for.
#[derive(Debug, Clone)]
struct Shape {
    rows: usize,
    seed: u64,
    years: i64,
    products: u32,
    customers: u32,
    stores: u32,
    /// The rows follow the dates.
    by_date: bool,
    /// One row of each measured column is blank.
    one_blank: bool,
    /// Rows out of 100 whose measured columns are blank.
    blanks: u64,
    /// A product, a customer and a day of the facts are missing from the dimensions.
    missing: bool,
    /// The amounts are doubles.
    doubles: bool,
    /// The quantities are decimals.
    decimals: bool,
}

/// The shape named `name`, over `rows` sales.
fn shape(name: &str, rows: usize) -> Shape {
    let base = Shape {
        rows,
        seed: 7,
        years: 5,
        products: 2_000,
        customers: (rows / 10).max(5) as u32,
        stores: 300,
        by_date: false,
        one_blank: false,
        blanks: 0,
        missing: false,
        doubles: false,
        decimals: false,
    };
    match name {
        "base" => base,
        "bydate" => Shape {
            by_date: true,
            ..base
        },
        "oneblank" => Shape {
            one_blank: true,
            ..base
        },
        "blanks" => Shape { blanks: 30, ..base },
        "missing" => Shape {
            missing: true,
            ..base
        },
        "calendar" => Shape { years: 41, ..base },
        "products" => Shape {
            products: 9_000,
            ..base
        },
        "doubles" => Shape {
            doubles: true,
            ..base
        },
        "decimals" => Shape {
            decimals: true,
            ..base
        },
        "customers" => Shape {
            customers: (rows / 3).max(5) as u32,
            ..base
        },
        "all" => Shape {
            years: 41,
            products: 9_000,
            blanks: 5,
            missing: true,
            doubles: true,
            decimals: true,
            ..base
        },
        other => panic!("no shape named {other}"),
    }
}

/// A column of `n` rows, the value of row `i` being `value(k)` for `k = of(i)` below `card`
/// (`None`: blank); two `k` are two values. Packed as a stored column when `seg` is not 0.
fn made(
    n: usize,
    seg: usize,
    card: usize,
    mut of: impl FnMut(usize) -> Option<u32>,
    value: impl Fn(u32) -> CellValue,
) -> ColData {
    let mut code_of = vec![0u32; card];
    let mut values = vec![CellValue::Null];
    let codes: Vec<u32> = (0..n)
        .map(|i| {
            let Some(k) = of(i) else {
                return 0;
            };
            let slot = &mut code_of[k as usize];
            if *slot == 0 {
                *slot = values.len() as u32;
                values.push(value(k));
            }
            *slot
        })
        .collect();
    let c = ColData {
        codes: Codes::Plain(codes),
        values: values.into(),
        derived: Derived::default(),
    };
    if seg == 0 {
        return c;
    }
    ColData {
        codes: Codes::pack_with(&c, seg, 10_000),
        ..c
    }
}

fn text(s: String) -> CellValue {
    CellValue::Text(s)
}

fn num(x: u32) -> CellValue {
    CellValue::Int(i64::from(x))
}

/// A hash of `x` drawn for `what`.
fn draw(seed: u64, what: u64, x: u64) -> u64 {
    Rng(seed ^ what.wrapping_mul(0x9E37_79B9) ^ x.wrapping_mul(0xD6E8_FEB8_6659_FD93)).next()
}

type Tables<'a> = &'a [(&'a str, &'a [(&'a str, &'a str)])];

fn declare(
    s: &mut Session,
    tables: Tables<'_>,
    rels: &[(&str, &str, Value)],
    measures: &[(&str, &str, &str)],
) {
    let mut run = |id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    };
    run("model.new", json!({"name": "Edges", "culture": "en-US"}));
    for (t, cols) in tables {
        run(
            "table.add",
            json!({"name": t, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for (c, ty) in *cols {
            run("column.add", json!({"table": t, "name": c, "data_type": ty}));
        }
        if *t == "Date" {
            run(
                "table.set",
                json!({"name": "Date", "data_category": "Time", "key_column": "Date"}),
            );
        }
    }
    for (from, to, more) in rels {
        let mut p = json!({"from": from, "to": to});
        if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
            p.extend(more.clone());
        }
        run("relationship.add", p);
    }
    for (t, name, dax) in measures {
        run(
            "measure.add",
            json!({"table": t, "name": name, "expression": dax}),
        );
    }
}

fn put(s: &Session, table: &str, rows: usize, cols: Vec<(&str, ColData)>) {
    let cols = cols.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    super::super::inject_table(s, table, rows, cols);
}

/// The calendar from 2021-01-01 over `years`, or ending in 2025 when longer than 5 years.
fn calendar(s: &Session, first: i64, days: u32) {
    let n = days as usize;
    let day = |i: usize| super::ymd(first + i as i64);
    let col = |of: &dyn Fn(usize) -> u32| made(n, 0, 1_000_000, |i| Some(of(i)), num);
    put(
        s,
        "Date",
        n,
        vec![
            (
                "Date",
                made(
                    n,
                    0,
                    n,
                    |i| Some(i as u32),
                    |k| CellValue::DateTime(first as f64 + f64::from(k)),
                ),
            ),
            ("Year", col(&|i| day(i).0 as u32)),
            (
                "Quarter",
                col(&|i| (day(i).0 * 10 + (day(i).1 - 1) / 3 + 1) as u32),
            ),
            ("Month", col(&|i| (day(i).0 * 100 + day(i).1) as u32)),
            ("MonthNo", col(&|i| day(i).1 as u32)),
        ],
    );
}

const SEG: usize = 1 << 20;

/// The retail model of `sh`.
fn retail(sh: &Shape) -> Session {
    let mut s = Session::new();
    let amount = if sh.doubles { "double" } else { "decimal" };
    let qty = if sh.decimals { "double" } else { "int64" };
    declare(
        &mut s,
        &[
            (
                "Date",
                &[
                    ("Date", "dateTime"),
                    ("Year", "int64"),
                    ("Quarter", "int64"),
                    ("Month", "int64"),
                    ("MonthNo", "int64"),
                ],
            ),
            ("Cat", &[("CatKey", "int64"), ("Cat", "string")]),
            (
                "Sub",
                &[("SubKey", "int64"), ("Sub", "string"), ("CatKey", "int64")],
            ),
            (
                "Product",
                &[
                    ("ProductKey", "int64"),
                    ("Product", "string"),
                    ("Color", "string"),
                    ("Family", "string"),
                    ("SubKey", "int64"),
                    ("List", "decimal"),
                    ("Cost", "double"),
                ],
            ),
            (
                "Customer",
                &[
                    ("CustomerKey", "int64"),
                    ("Customer", "string"),
                    ("City", "string"),
                    ("Country", "string"),
                    ("Segment", "string"),
                ],
            ),
            (
                "Store",
                &[("StoreKey", "int64"), ("Store", "string"), ("Region", "string")],
            ),
            (
                "Sales",
                &[
                    ("Date", "dateTime"),
                    ("Ship", "dateTime"),
                    ("ProductKey", "int64"),
                    ("CustomerKey", "int64"),
                    ("StoreKey", "int64"),
                    ("OrderNo", "int64"),
                    ("Status", "string"),
                    ("Channel", "string"),
                    ("Qty", qty),
                    ("Amount", amount),
                    ("Price", "double"),
                    ("Discount", "double"),
                ],
            ),
            (
                "Returns",
                &[
                    ("Date", "dateTime"),
                    ("ProductKey", "int64"),
                    ("StoreKey", "int64"),
                    ("Back", "int64"),
                    ("Refund", amount),
                ],
            ),
        ],
        &[
            ("Sales[Date]", "Date[Date]", json!({})),
            ("Sales[Ship]", "Date[Date]", json!({"active": false})),
            ("Sales[ProductKey]", "Product[ProductKey]", json!({})),
            ("Sales[CustomerKey]", "Customer[CustomerKey]", json!({})),
            ("Sales[StoreKey]", "Store[StoreKey]", json!({})),
            ("Product[SubKey]", "Sub[SubKey]", json!({})),
            ("Sub[CatKey]", "Cat[CatKey]", json!({})),
            ("Returns[Date]", "Date[Date]", json!({})),
            ("Returns[ProductKey]", "Product[ProductKey]", json!({})),
            ("Returns[StoreKey]", "Store[StoreKey]", json!({})),
        ],
        &[
            ("Sales", "Sum", "SUM(Sales[Amount])"),
            ("Sales", "Units", "SUM(Sales[Qty])"),
            ("Sales", "Buyers", "DISTINCTCOUNT(Sales[CustomerKey])"),
            ("Sales", "Orders", "DISTINCTCOUNT(Sales[OrderNo])"),
            ("Returns", "Refunds", "SUM(Returns[Refund])"),
            ("Sales", "Net", "[Sum] - [Refunds]"),
            ("Sales", "Avg price", "DIVIDE([Sum], [Units])"),
            ("Sales", "YTD", "TOTALYTD([Sum], 'Date'[Date])"),
            (
                "Sales",
                "LY",
                "CALCULATE([Sum], SAMEPERIODLASTYEAR('Date'[Date]))",
            ),
            ("Sales", "Growth", "DIVIDE([Sum] - [LY], [LY])"),
            ("Sales", "Share", "DIVIDE([Sum], CALCULATE([Sum], ALL(Product)))"),
        ],
    );
    let first = DAY0 as i64 + 5 * 365 + 1 - ((sh.years * 1461 + 3) / 4);
    let days = (DAY0 as i64 + 5 * 365 + 1 - first) as u32;
    calendar(&s, first, days);
    let (cats, subs) = (12u32, 120u32);
    let all = |n: u32, v: &dyn Fn(u32) -> CellValue| made(n as usize, 0, n as usize, |i| Some(i as u32), v);
    put(
        &s,
        "Cat",
        cats as usize,
        vec![
            ("CatKey", all(cats, &num)),
            ("Cat", all(cats, &|k| text(format!("Category {k}")))),
        ],
    );
    put(
        &s,
        "Sub",
        subs as usize,
        vec![
            ("SubKey", all(subs, &num)),
            ("Sub", all(subs, &|k| text(format!("Subcategory {k}")))),
            (
                "CatKey",
                made(subs as usize, 0, cats as usize, |i| Some(i as u32 % cats), num),
            ),
        ],
    );
    let p = sh.products;
    let sub = |i: usize| (draw(sh.seed, 1, i as u64) % u64::from(subs)) as u32;
    let list = |k: u32| 100 + draw(sh.seed, 2, u64::from(k)) % 90_000;
    put(
        &s,
        "Product",
        p as usize,
        vec![
            ("ProductKey", all(p, &num)),
            ("Product", all(p, &|k| text(format!("Product {k:05}")))),
            (
                "Color",
                made(
                    p as usize,
                    0,
                    10,
                    |i| Some((draw(sh.seed, 3, i as u64) % 10) as u32),
                    |k| text(format!("Color {k}")),
                ),
            ),
            (
                "Family",
                made(
                    p as usize,
                    0,
                    cats as usize,
                    |i| Some(sub(i) % cats),
                    |k| text(format!("Family {k}")),
                ),
            ),
            (
                "SubKey",
                made(p as usize, 0, subs as usize, |i| Some(sub(i)), num),
            ),
            (
                "List",
                made(
                    p as usize,
                    0,
                    90_100,
                    |i| Some(list(i as u32) as u32),
                    |k| CellValue::Decimal(i64::from(k) * 100),
                ),
            ),
            (
                "Cost",
                made(
                    p as usize,
                    0,
                    90_100,
                    |i| Some(list(i as u32) as u32),
                    |k| CellValue::Real(f64::from(k) * 0.0061),
                ),
            ),
        ],
    );
    let c = sh.customers;
    let of = |what: u64, n: u32| {
        let seed = sh.seed;
        move |i: usize| Some((draw(seed, what, i as u64) % u64::from(n)) as u32)
    };
    put(
        &s,
        "Customer",
        c as usize,
        vec![
            ("CustomerKey", all(c, &num)),
            ("Customer", all(c, &|k| text(format!("Customer {k:07}")))),
            (
                "City",
                made(c as usize, 0, 2_000, of(4, 2_000), |k| text(format!("City {k}"))),
            ),
            (
                "Country",
                made(
                    c as usize,
                    0,
                    40,
                    |i| of(4, 2_000)(i).map(|x| x % 40),
                    |k| text(format!("Country {k}")),
                ),
            ),
            (
                "Segment",
                made(c as usize, 0, 5, of(5, 5), |k| text(format!("Segment {k}"))),
            ),
        ],
    );
    put(
        &s,
        "Store",
        sh.stores as usize,
        vec![
            ("StoreKey", all(sh.stores, &num)),
            ("Store", all(sh.stores, &|k| text(format!("Store {k}")))),
            (
                "Region",
                made(sh.stores as usize, 0, 8, of(6, 8), |k| {
                    text(format!("Region {k}"))
                }),
            ),
        ],
    );
    // the facts are of the calendar's last five years at most, some past its end when keys miss
    let n = sh.rows;
    let miss = |i: usize, m: usize| sh.missing && i % 211 == m;
    let day = |i: usize, n: usize| {
        if sh.by_date {
            (i as u64 * u64::from(days) / n as u64) as u32
        } else {
            (draw(sh.seed, 10, i as u64) % u64::from(days)) as u32
        }
    };
    let date = |k: u32| CellValue::DateTime(first as f64 + f64::from(k));
    let key = |what: u64, n: u32, m: usize| {
        move |i: usize| {
            Some(if miss(i, m) {
                n
            } else {
                (draw(sh.seed, what, i as u64) % u64::from(n)) as u32
            })
        }
    };
    let blank = |i: usize| (sh.one_blank && i == n / 2) || draw(sh.seed, 30, i as u64) % 100 < sh.blanks;
    let d = days as usize;
    let money = |k: u32| {
        if sh.doubles {
            CellValue::Real(f64::from(k) * 0.01 + 0.001)
        } else {
            CellValue::Decimal(i64::from(k) * 100)
        }
    };
    let amount_of = |i: usize| (draw(sh.seed, 20, i as u64) % 400_000) as u32;
    let orders = (n / 3).max(1);
    put(
        &s,
        "Sales",
        n,
        vec![
            (
                "Date",
                made(
                    n,
                    SEG,
                    d + 1,
                    |i| Some(if miss(i, 1) { days } else { day(i, n) }),
                    date,
                ),
            ),
            (
                "Ship",
                made(
                    n,
                    SEG,
                    d + 9,
                    |i| Some(day(i, n) + 1 + (draw(sh.seed, 11, i as u64) % 7) as u32),
                    date,
                ),
            ),
            ("ProductKey", made(n, SEG, p as usize + 1, key(12, p, 2), num)),
            ("CustomerKey", made(n, SEG, c as usize + 1, key(13, c, 3), num)),
            (
                "StoreKey",
                made(n, SEG, sh.stores as usize, key(14, sh.stores, usize::MAX), num),
            ),
            (
                "OrderNo",
                made(n, SEG, orders, of(15, orders as u32), |k| num(500_000 + k)),
            ),
            (
                "Status",
                made(n, SEG, 5, of(16, 5), |k| text(format!("Status {k}"))),
            ),
            (
                "Channel",
                made(n, SEG, 3, of(17, 3), |k| text(format!("Channel {k}"))),
            ),
            (
                "Qty",
                made(
                    n,
                    SEG,
                    10,
                    |i| if blank(i) { None } else { of(18, 10)(i) },
                    |k| {
                        if sh.decimals {
                            CellValue::Real(f64::from(k + 1) * 0.5)
                        } else {
                            num(k + 1)
                        }
                    },
                ),
            ),
            (
                "Amount",
                made(
                    n,
                    SEG,
                    400_000,
                    |i| if blank(i) { None } else { Some(amount_of(i)) },
                    money,
                ),
            ),
            (
                "Price",
                made(
                    n,
                    SEG,
                    400_000,
                    |i| if blank(i) { None } else { of(19, 400_000)(i) },
                    |k| CellValue::Real(f64::from(k) * 0.013 + 0.37),
                ),
            ),
            (
                "Discount",
                made(n, SEG, 31, of(21, 31), |k| CellValue::Real(f64::from(k) * 0.01)),
            ),
        ],
    );
    let m = (n / 10).max(1);
    put(
        &s,
        "Returns",
        m,
        vec![
            ("Date", made(m, SEG, d, |i| Some(day(i * 7 % m, m)), date)),
            ("ProductKey", made(m, SEG, p as usize, of(22, p), num)),
            (
                "StoreKey",
                made(m, SEG, sh.stores as usize, of(23, sh.stores), num),
            ),
            ("Back", made(m, SEG, 5, of(24, 5), |k| num(k + 1))),
            ("Refund", made(m, SEG, 90_000, of(25, 90_000), money)),
        ],
    );
    s
}

/// The query `line` stands for (see [`QUERIES`]).
fn query(line: &str) -> String {
    let Some(rest) = line.strip_prefix("@top ") else {
        return line.to_string();
    };
    let mut parts = rest.split(';').map(str::trim);
    let (groups, items, key) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    let filters: String = parts
        .filter(|p| !p.is_empty())
        .map(|p| format!("{p}, "))
        .collect();
    format!(
        "DEFINE VAR __core = SUMMARIZECOLUMNS({groups}, {filters}{items}) \
         VAR __top = TOPN(501, __core, {key}, 0) EVALUATE __top ORDER BY {key} DESC"
    )
}

thread_local! {
    /// The tables on the page, by their line.
    static SHOWN: std::cell::RefCell<Vec<(String, Value)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Adds the report whose page holds the tables of the `@visual` lines among `all`.
fn page<'a>(s: &mut Session, all: impl Iterator<Item = &'a str>) {
    s.execute("report.new", &json!({})).unwrap();
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let mut shown = Vec::new();
    for q in all.filter(|q| q.starts_with("@visual ")) {
        let fields: Vec<Value> = q["@visual ".len()..]
            .split(',')
            .map(|f| json!({"role": "Values", "field": f.trim()}))
            .collect();
        let p = json!({
            "page": page, "visual_type": "tableEx", "fields": fields,
            "x": 0, "y": 0, "width": 300, "height": 200
        });
        let v = s.execute("visual.add", &p).unwrap()["visual"].clone();
        let rows = json!({"page": page, "visual": v, "offset": 0, "limit": 100});
        shown.push((q.to_string(), rows));
    }
    SHOWN.with(|x| x.replace(shown));
}

/// The answer of `q`, a query or a table on the page ([`QUERIES`]).
fn ask(s: &mut Session, q: &str, timeout_ms: u32) -> Result<Value, String> {
    if !q.starts_with("@visual ") {
        return s.execute(
            "dax.evaluate",
            &json!({"query": q, "max_rows": 1000, "timeout_ms": timeout_ms}),
        );
    }
    let p = SHOWN.with(|x| x.borrow().iter().find(|(l, _)| l == q).map(|(_, p)| p.clone()));
    let data = s.execute("visual.rows", &p.unwrap_or_default())?["data"].clone();
    match data["status"].as_str() {
        Some("ok") => Ok(data),
        _ => Err(data["reason"].as_str().unwrap_or("not shown").to_string()),
    }
}

/// (family, what changes, query) of each line of `all`.
fn read(all: &str) -> Vec<(String, String, String)> {
    all.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut p = l.splitn(3, '|').map(str::trim);
            let mut next = || p.next().unwrap_or_default().to_string();
            let (family, change, q) = (next(), next(), next());
            (family, change, query(&q))
        })
        .collect()
}

/// `q` once, and what it asked of the column store: its requests by kind, columns, grouping and
/// cache, with their number and time.
fn paths(s: &mut Session, q: &str) -> String {
    let r = s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": 1000, "timeout_ms": 60_000, "detail": true}),
    );
    let Ok(v) = r else {
        return String::new();
    };
    let d = &v["detail"];
    let mut kinds: Vec<(String, usize, f64)> = Vec::new();
    for r in d["requests"].as_array().into_iter().flatten() {
        let word = |k: &str| r[k].as_str().unwrap_or("").to_string();
        let list = |k: &str| {
            let v = r[k].as_array().into_iter().flatten();
            v.filter_map(Value::as_str).collect::<Vec<_>>().join(",")
        };
        let filters = r["filters"].as_array().map_or(0, Vec::len);
        let k = format!(
            "{} {} {} [{}] by [{}] {filters} filters {}",
            word("kind"),
            word("function"),
            word("table"),
            list("columns"),
            list("group_by"),
            word("cache")
        );
        let ms = r["ms"].as_f64().unwrap_or(0.0);
        match kinds.iter_mut().find(|(x, _, _)| *x == k) {
            Some((_, n, t)) => {
                *n += 1;
                *t += ms;
            }
            None => kinds.push((k, 1, ms)),
        }
    }
    let list: Vec<String> = kinds
        .iter()
        .map(|(k, n, t)| format!("\n      {n} x {k}: {t:.1} ms"))
        .collect();
    format!(
        "      in all {} ms, column store {} ms{}",
        d["total_ms"],
        d["storage_ms"],
        list.concat()
    )
}

/// The median time of `q` in ms, cold and warm; one run of those over two seconds.
fn times(s: &mut Session, q: &str, reps: usize) -> Result<(f64, f64), String> {
    let mut one = |cold: bool| -> Result<f64, String> {
        let mut t = Vec::new();
        for _ in 0..reps {
            if cold {
                s.execute("dax.clear_cache", &json!({}))?;
            }
            let start = Instant::now();
            ask(s, q, 30_000)?;
            t.push(start.elapsed().as_secs_f64() * 1e3);
            if t.last().is_some_and(|x| *x > 2_000.0) {
                break;
            }
        }
        t.sort_by(f64::total_cmp);
        Ok(t.get(t.len() / 2).copied().unwrap_or(0.0))
    };
    one(true)?;
    Ok((one(true)?, one(false)?))
}

#[test]
#[ignore = "micro-bench: cargo test --release -p bicraft-engine edges_micro -- --ignored --nocapture"]
fn edges_micro() {
    let rows = env_rows("BICRAFT_MICRO_ROWS", 1_000_000) as usize;
    let reps = env_rows("BICRAFT_MICRO_REPS", 3) as usize;
    let data = bicraft_env::var("BICRAFT_EDGES_DATA").unwrap_or_else(|_| "base".into());
    let only = bicraft_env::var("BICRAFT_EDGES_ONLY").unwrap_or_default();
    let show = bicraft_env::var("BICRAFT_EDGES_PATHS").is_ok();
    let own = bicraft_env::var("BICRAFT_EDGES_FILE")
        .ok()
        .map(|f| std::fs::read_to_string(f).expect("the file of queries"));
    let all = read(own.as_deref().unwrap_or(QUERIES));
    for name in data.split(',') {
        let t = Instant::now();
        let mut s = retail(&shape(name, rows));
        page(&mut s, all.iter().map(|(_, _, q)| q.as_str()));
        println!(
            "== {name}: {rows} rows made in {:.1} s",
            t.elapsed().as_secs_f64()
        );
        let mut base = (String::new(), 0.0, 0.0);
        for (family, change, q) in &all {
            if !only.is_empty() && !only.split(',').any(|o| o == family) {
                continue;
            }
            match times(&mut s, q, reps) {
                Ok((cold, warm)) => {
                    if base.0 != *family {
                        base = (family.clone(), cold, warm);
                    }
                    let x = cold / base.1.max(0.01);
                    let mark = if x >= 3.0 { "  <<<" } else { "" };
                    println!("{name}|{family}|{change}|{cold:.1}|{warm:.1}|x{x:.1}{mark}");
                }
                Err(e) => println!("{name}|{family}|{change}|refused: {e}  <<<"),
            }
            if show {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                println!("{}", paths(&mut s, q));
            }
        }
    }
}

/// The first row where two answers differ.
fn differ(a: &Result<Value, String>, b: &Result<Value, String>) -> Option<String> {
    let (x, y) = match (a, b) {
        (Ok(x), Ok(y)) => (x, y),
        (a, b) => return (a != b).then(|| format!("{a:?} instead of {b:?}").chars().take(600).collect()),
    };
    if same(x, y) {
        return None;
    }
    let rows = |v: &Value| {
        let rows = v["results"][0]["rows"].as_array().or(v["rows"].as_array());
        rows.cloned().unwrap_or_default()
    };
    let (x, y) = (rows(x), rows(y));
    let at = (0..x.len().max(y.len())).find(|i| match (x.get(*i), y.get(*i)) {
        (Some(a), Some(b)) => !same(a, b),
        _ => true,
    })?;
    let (n, m) = (x.len(), y.len());
    Some(format!(
        "{n} rows instead of {m}; row {at}: {:?} instead of {:?}",
        x.get(at).map(Value::to_string),
        y.get(at).map(Value::to_string)
    ))
}

/// Every query of the file whose family is one of `families` on small data of the shape `name`,
/// against the evaluator without the storage engine: cold, warm, and once more after all the
/// others, from what they left in the caches.
fn check(name: &str, families: &[&str]) {
    let rows = env_rows("BICRAFT_EDGES_ROWS", 240) as usize;
    let mut sh = shape(name, rows);
    (sh.years, sh.products, sh.customers, sh.stores) = (3, 40, 30, 6);
    let mut s = retail(&sh);
    let all = read(QUERIES);
    page(&mut s, all.iter().map(|(_, _, q)| q.as_str()));
    let answer = |s: &mut Session, q: &str, storage: bool| {
        if !q.starts_with("@visual ") {
            return evaluate(s, q, storage);
        }
        super::set_storage_engine(storage);
        let r = super::query::without_time_budget(|| ask(s, q, 0));
        super::set_storage_engine(true);
        r
    };
    let mut wrong = Vec::new();
    let mut wants = Vec::new();
    let of = |(f, _, _): &(String, String, String)| families.contains(&f.as_str());
    for (family, change, q) in all.into_iter().filter(of) {
        let want = answer(&mut s, &q, false);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        for warm in [false, true] {
            let got = answer(&mut s, &q, true);
            if let Some(why) = differ(&got, &want) {
                wrong.push(format!("{name}, {family}: {change}, warm {warm}: {why}"));
            }
        }
        wants.push((family, change, q, want));
    }
    assert!(
        wants.iter().any(|(.., w)| w.is_ok()),
        "no query of {families:?} was answered"
    );
    for round in 0..2 {
        for (family, change, q, want) in &wants {
            if let Some(why) = differ(&answer(&mut s, q, true), want) {
                wrong.push(format!(
                    "{name}, {family}: {change}, after the others, {round}: {why}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

const GROUPED: &[&str] = &["sum", "cols", "rows", "dist", "filter", "comp", "vis"];
const ITERATED: &[&str] = &["iter", "over", "rank", "fact"];
const DATED: &[&str] = &["time", "run"];

#[test]
fn edges_of_groupings_give_the_general_answer() {
    check("base", GROUPED);
}

#[test]
fn edges_of_groupings_give_the_general_answer_on_unlike_data() {
    check("all", GROUPED);
}

#[test]
fn edges_of_iterators_give_the_general_answer() {
    check("base", ITERATED);
}

#[test]
fn edges_of_iterators_give_the_general_answer_on_unlike_data() {
    check("all", ITERATED);
}

#[test]
fn edges_of_periods_give_the_general_answer() {
    check("missing", DATED);
}

#[test]
fn edges_of_periods_give_the_general_answer_on_unlike_data() {
    check("all", DATED);
}

/// Passes over the `rows` sales that the cold query `q` made: the rows of the sales its requests
/// read, those answered from another scan apart.
fn passes(s: &mut Session, rows: usize, q: &str) -> Result<f64, String> {
    s.execute("dax.clear_cache", &json!({}))?;
    let v = s.execute(
        "dax.evaluate",
        &json!({"query": q, "max_rows": 1000, "timeout_ms": 600_000, "detail": true}),
    )?;
    let requests = v["detail"]["requests"].as_array().into_iter().flatten();
    let read: f64 = requests
        .filter(|r| {
            r["level"] == 0 && r["table"] == "Sales" && (r["cache"] == "none" || r["cache"] == "miss")
        })
        .filter_map(|r| r["rows_scanned"].as_f64())
        .sum();
    Ok(read / rows as f64)
}

/// The queries of `families` that read the sales more than `most` times, or are refused.
fn many_passes(s: &mut Session, rows: usize, families: &[&str], most: f64) -> Vec<String> {
    let mut out = Vec::new();
    for (family, change, q) in read(QUERIES) {
        if !families.contains(&family.as_str()) {
            continue;
        }
        match passes(s, rows, &q) {
            Ok(n) if n <= most => {}
            Ok(n) => out.push(format!("{family}: {change}: {n:.0} passes")),
            Err(e) => out.push(format!("{family}: {change}: {e}")),
        }
    }
    out
}

/// One thing more in a query must not make it read the facts once per cell: each query of the
/// file reads them a few times, however many cells it has.
#[test]
fn no_edge_reads_the_facts_once_per_cell() {
    // (enough rows that reading them again costs more than folding a kept scan)
    let mut sh = shape("base", 30_000);
    (sh.products, sh.customers, sh.stores) = (200, 300, 20);
    let mut s = retail(&sh);
    let slow = many_passes(
        &mut s,
        sh.rows,
        &["sum", "cols", "rows", "dist", "filter", "comp", "iter", "rank"],
        12.0,
    );
    // (no filter table over columns of two tables; one pass per region; a function of two columns
    // is read row by row for each family)
    let known = [
        "two columns together",
        "both directions",
        "days to ship, DATEDIFF",
    ];
    let slow: Vec<String> = slow
        .into_iter()
        .filter(|x| !known.iter().any(|k| x.contains(k)))
        .collect();
    assert!(slow.is_empty(), "{}", slow.join("\n"));
}

/// The rank of each member of a table under each member of another, for sums of every kind, averages and
/// counts, is the general evaluator's when the groups of each are read off one scan by both; so with rows of no
/// member and blanks.
#[test]
fn ranks_under_each_member_of_another_column_are_read_off_one_scan() {
    let _evaluator = crate::preview::by_evaluator();
    let read = || super::storage::families::FAMILIES.with(std::cell::Cell::get);
    for name in ["base", "blanks", "missing", "doubles"] {
        let mut sh = shape(name, 1_000);
        (sh.products, sh.customers, sh.stores) = (90, 80, 10);
        let mut s = retail(&sh);
        let before = read();
        for m in ["[Sum]", "AVERAGE(Sales[Price])", "COUNTROWS(Sales)", "[Units]"] {
            for (ranked, by) in [
                ("Product[Product]", "Product[Family]"),
                ("Product[Product]", "Store[Region]"),
                ("Customer[Customer]", "Product[Family]"),
                ("Customer[City]", "Store[Region]"),
            ] {
                let q = format!(
                    "DEFINE MEASURE Sales[m] = {m} EVALUATE SUMMARIZECOLUMNS({ranked}, {by}, \"r\", \
                     RANKX(ALL({ranked}), [m])) ORDER BY {ranked}, {by}"
                );
                let mut rows = |fast, cells_off| {
                    super::storage::cells::set_cells_off(cells_off);
                    let v = evaluate(&mut s, &q, fast);
                    super::storage::cells::set_cells_off(false);
                    v.unwrap()["results"][0]["rows"].take()
                };
                let want = rows(false, false);
                for cells_off in [false, true] {
                    let got = rows(true, cells_off);
                    assert!(
                        same(&want, &got),
                        "{name}, cells off {cells_off}: {q}\n{want}\n{got}"
                    );
                }
            }
        }
        assert!(read() > before, "{name}: no scan by both was read");
    }
}

/// A product's own average of doubles and those it is ranked among come from one scan: added another way, their
/// last bits differ, and a product ranks after itself.
#[test]
fn ranks_by_an_average_of_doubles_compare_sums_added_one_way() {
    let mut sh = shape("base", 5_000);
    (sh.products, sh.customers, sh.stores) = (90, 80, 10);
    let mut s = retail(&sh);
    for (ranked, by) in [
        ("Product[Product]", "Product[Family]"),
        ("Customer[Customer]", "Product[Family]"),
    ] {
        let q = format!(
            "DEFINE MEASURE Sales[m] = AVERAGE(Sales[Price]) EVALUATE SUMMARIZECOLUMNS({ranked}, {by}, \"r\", \
             RANKX(ALL({ranked}), [m])) ORDER BY {ranked}, {by}"
        );
        let mut rows = |fast| evaluate(&mut s, &q, fast).unwrap()["results"][0]["rows"].take();
        let (want, got) = (rows(false), rows(true));
        assert!(same(&want, &got), "{q}\n{want}\n{got}");
    }
}

/// The first rows of a grouping whose first values have far fewer groups than there may be: more of them are
/// read until there are enough rows, and a value that looks past its cell's rows still sees them all.
#[test]
fn the_first_rows_of_sparse_groups_are_all_found() {
    let mut sh = shape("base", 3_000);
    (sh.products, sh.customers, sh.stores) = (300, 400, 10);
    let mut s = retail(&sh);
    let all = "CALCULATE([Sum], ALLSELECTED(Customer), ALLSELECTED(Product), ALLSELECTED(Store))";
    // (one customer of ten: a product has a few of the groups it could have)
    let one = "TOPN(40, ALL(Customer[Customer]), Customer[Customer], ASC)";
    for v in [
        "[Sum]",
        "DIVIDE([Sum], [Units])",
        &format!("DIVIDE([Sum], {all})"),
        // (blank in most of the groups that have rows)
        "IF([Units] > 7, [Sum])",
    ] {
        for (by, other, order, one) in [
            ("Product[Product]", "Store[Store]", "ASC", one),
            ("Product[Product]", "Store[Store]", "DESC", one),
            ("Customer[Customer]", "Store[Store]", "ASC", "ALL(Product)"),
            ("Customer[Customer]", "Store[Store]", "DESC, [v]", "ALL(Product)"),
            // (a product has one key, of the many each of its rows could have)
            ("Product[Product]", "Sales[ProductKey]", "ASC", "ALL(Store)"),
        ] {
            let q = format!(
                "EVALUATE TOPN(20, SUMMARIZECOLUMNS({by}, {other}, {one}, \"v\", {v}), {by}, {order}, {other}, ASC) \
                 ORDER BY {by}, {other}"
            );
            // (a direction follows each key of `TOPN`)
            let q = q.replace("[v], ", "[v], ASC, ");
            let mut rows = |fast| evaluate(&mut s, &q, fast).unwrap()["results"][0]["rows"].take();
            let (want, got) = (rows(false), rows(true));
            assert!(got.as_array().is_some_and(|rows| !rows.is_empty()), "{q}");
            assert!(same(&want, &got), "{q}\n{want}\n{got}");
        }
    }
}

/// Measures side by side that differ by a constant filter share a scan of the facts, whatever
/// the cells.
#[test]
fn constant_filters_side_by_side_share_a_scan() {
    let mut sh = shape("base", 30_000);
    (sh.products, sh.customers, sh.stores) = (200, 300, 20);
    let mut s = retail(&sh);
    let six = read(QUERIES)
        .into_iter()
        .filter(|(_, c, _)| c.contains("side by side"));
    let mut seen = 0;
    for (_, change, q) in six.filter(|(f, _, _)| f == "filter") {
        let n = passes(&mut s, sh.rows, &q).unwrap();
        assert!(n < 6.0, "{change}: {n} passes for six filters");
        seen += 1;
    }
    assert_eq!(seen, 2);
}

/// A calendar of 41 years has more days than any set of codes was folded for: periods still share
/// one scan of the facts by date.
#[test]
fn periods_of_a_long_calendar_share_a_scan() {
    let mut sh = shape("calendar", 125_000);
    (sh.products, sh.customers) = (50, 100);
    let mut s = retail(&sh);
    let slow = many_passes(&mut s, sh.rows, &["time"], 12.0);
    assert!(slow.is_empty(), "{}", slow.join("\n"));
}

/// 8,000 customers by 8,000 products are more combinations than any query lists: those of 500
/// sales are listed from the sales.
#[test]
fn a_grouping_past_any_crossing_lists_what_the_facts_hold() {
    use bicraft_env::seams::{Draw, with};
    use std::sync::Arc;
    let mut sh = shape("base", 500);
    (sh.products, sh.customers) = (8_000, 8_000);
    let mut s = retail(&sh);
    let listed = LISTED.with(std::cell::Cell::get);
    // (not with the sums, in one reading of the facts)
    let listed_first = Arc::new(Draw::one("batch::firsts::LEAST", usize::MAX));
    let one = |s: &mut Session, q: &str| -> Value {
        let made = with(Some(Arc::clone(&listed_first)), || evaluate(s, q, true));
        made.unwrap()["results"][0]["rows"][0].clone()
    };
    let got = one(
        &mut s,
        "DEFINE VAR t = SUMMARIZECOLUMNS(Customer[Customer], Customer[City], Product[Product], \
         \"v\", [Sum], \"w\", [Avg price]) \
         EVALUATE ROW(\"n\", COUNTROWS(t), \"v\", SUMX(t, [v]))",
    );
    let want = one(
        &mut s,
        "EVALUATE ROW(\"n\", COUNTROWS(SUMMARIZE(Sales, Customer[Customer], Product[Product])), \"v\", [Sum])",
    );
    assert_eq!(got, want);
    // (what counts and adds up its rows may do without the list; the table has it)
    one(
        &mut s,
        "EVALUATE SUMMARIZECOLUMNS(Customer[Customer], Customer[City], Product[Product], \
         \"v\", [Sum], \"w\", [Avg price])",
    );
    assert!(LISTED.with(std::cell::Cell::get) > listed);
}

/// A table of details (`SUMMARIZE` of the facts, no value) under `TOPN` is listed from the codes of
/// its columns: its rows are never built, and those kept are the general evaluator's, ties too.
#[test]
fn details_of_the_facts_are_listed_from_their_codes() {
    let _evaluator = crate::preview::by_evaluator();
    let mut sh = shape("missing", 2_000);
    (sh.products, sh.customers, sh.stores) = (60, 90, 7);
    let mut s = retail(&sh);
    // (by the groups' codes, or by the first rows of the facts alone)
    let tops = || GROUPING_TOPS.with(std::cell::Cell::get) + super::storage::rowlist::rowlist_hits();
    let of = |n: usize, by: &str, keys: &str| format!("EVALUATE TOPN({n}, SUMMARIZE(Sales, {by}), {keys})");
    let with = |rows: &str, keys: &str| {
        format!(
            "DEFINE VAR t = ADDCOLUMNS(SUMMARIZE(Sales, {rows}), \"v\", [Sum], \"w\", [Refunds]) EVALUATE TOPN(9, t, {keys})"
        )
    };
    for q in [
        of(7, "Customer[Customer], Product[Product]", "Customer[Customer], 1"),
        of(7, "Customer[City], Sales[Status]", "Customer[City], 0"),
        of(
            9,
            "Sales[Price], Store[Store]",
            "Sales[Price], 0, Store[Store], 1",
        ),
        of(4, "Sales[Qty], Sales[Channel]", "Sales[Channel], 1"),
        of(
            40,
            "Customer[City], Sales[Status]",
            "Customer[City], 1, Sales[Status], 0",
        ),
        of(5_000, "'Date'[Date], Product[Color]", "'Date'[Date], 0"),
        "EVALUATE TOPN(6, SUMMARIZECOLUMNS(Customer[City], Customer[Customer]), Customer[City], 0)"
            .to_string(),
        with("Product[Product], Store[Store]", "[v], 0"),
        with("Product[Product], Store[Store]", "[w], 1, Product[Product], 1"),
        with("Store[Region], 'Date'[Month]", "'Date'[Month], 0"),
    ] {
        let want = evaluate(&mut s, &q, false);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let before = tops();
        let got = evaluate(&mut s, &q, true);
        assert_eq!(differ(&got, &want), None, "{q}");
        assert!(want.is_ok(), "{q}: {want:?}");
        assert!(tops() > before, "{q}: every row was read");
    }
}

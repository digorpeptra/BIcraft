//! G10 and G141 against a real PostgreSQL and a real MySQL or MariaDB, only when their
//! `BICRAFT_POSTGRESQL_TEST_SERVER` or `BICRAFT_MYSQL_TEST_SERVER` (`host:port`), user and password
//! variables are set (a note and nothing else otherwise), over the star schema named by
//! `BICRAFT_DQ_TEST_SCHEMA` in database `BICRAFT_POSTGRESQL_TEST_DATABASE` (on MySQL the schema is
//! the database): `sales`, `returns`, `product`, `customer` and `caldate`, which the tests only read.
//! [`live_schema_is_written`] writes the statements that create and fill it.

use super::*;

/// The model's tables: their names, the source's, and the columns (model name, type, source's).
type Cols = &'static [(&'static str, &'static str, &'static str)];
const TABLES: &[(&str, &str, Cols)] = &[
    (
        "Sales",
        "sales",
        &[
            ("Id", "int64", "id"),
            ("DateKey", "int64", "datekey"),
            ("ShipKey", "int64", "shipkey"),
            ("OrderDate", "dateTime", "orderdate"),
            ("ProductId", "int64", "product_id"),
            ("CustomerId", "int64", "customer_id"),
            ("Region", "string", "region"),
            ("Qty", "int64", "qty"),
            ("Price", "double", "price"),
            ("Amount", "decimal", "amount"),
        ],
    ),
    // a second fact, related to the products and the days, not to the customers nor the seasons
    (
        "Returns",
        "returns",
        &[
            ("Id", "int64", "id"),
            ("DateKey", "int64", "datekey"),
            ("ProductId", "int64", "product_id"),
            ("Reason", "string", "reason"),
            ("Qty", "int64", "qty"),
            ("Cost", "decimal", "cost"),
        ],
    ),
    (
        "Product",
        "product",
        &[
            ("Id", "int64", "id"),
            ("Name", "string", "name"),
            ("Category", "string", "category"),
            ("Rate", "double", "rate"),
            ("Pack", "int64", "packsize"),
            // a name every quote of the two servers is in
            ("Odd ]'\"", "string", "od\"d `]n'ame"),
        ],
    ),
    (
        "Customer",
        "customer",
        &[
            ("Id", "int64", "id"),
            ("Name", "string", "name"),
            ("Country", "string", "country"),
            ("Segment", "string", "segment"),
        ],
    ),
    (
        "Calendar",
        "caldate",
        &[
            ("DateKey", "int64", "datekey"),
            ("Day", "dateTime", "day"),
            ("Year", "int64", "year"),
            ("Month", "int64", "month"),
            ("MonthName", "string", "monthname"),
        ],
    ),
    // the same days, related to the sales by their date
    (
        "Season",
        "caldate",
        &[
            ("Day", "dateTime", "day"),
            ("Year", "int64", "year"),
            ("Month", "int64", "month"),
        ],
    ),
];

const MEASURES: &[(&str, &str)] = &[
    ("Sales Amount", "SUM(Sales[Amount])"),
    ("Units", "SUM(Sales[Qty])"),
    ("Orders", "COUNTROWS(Sales)"),
    ("Clients", "DISTINCTCOUNT(Sales[CustomerId])"),
    ("Turnover", "SUMX(Sales, Sales[Qty] * Sales[Price])"),
    ("Priced", "SUMX(Sales, Sales[Qty] * RELATED(Product[Rate]))"),
    (
        "East",
        "SUMX(FILTER(Sales, Sales[Region] = \"east\"), Sales[Qty])",
    ),
    (
        "Shipped",
        "CALCULATE(SUM(Sales[Qty]), USERELATIONSHIP(Sales[ShipKey], Calendar[DateKey]))",
    ),
    ("Mean", "AVERAGE(Sales[Price])"),
    ("Best", "MAX(Sales[Amount])"),
    ("Last", "MAX(Sales[OrderDate])"),
    ("Unit Price", "DIVIDE([Sales Amount], [Units])"),
    ("Basket", "DIVIDE(SUM(Sales[Amount]), COUNTROWS(Sales))"),
    ("Margin", "[Turnover] - [Sales Amount]"),
    ("Or Zero", "[Units] + 0"),
    ("Label", "IF([Units] > 100, \"many\", \"few\")"),
    (
        "Sales East",
        "CALCULATE([Sales Amount], Sales[Region] = \"east\")",
    ),
    ("Bikes", "CALCULATE([Units], Product[Category] = \"bikes\")"),
    (
        "Share",
        "DIVIDE([Sales Amount], CALCULATE([Sales Amount], ALL(Product)))",
    ),
    ("Everything", "CALCULATE([Units], ALL(Product))"),
    (
        "Share Region",
        "DIVIDE([Units], CALCULATE([Units], REMOVEFILTERS(Sales[Region])))",
    ),
    (
        "Last Year",
        "CALCULATE([Sales Amount], SAMEPERIODLASTYEAR(Calendar[Day]))",
    ),
    ("To Date", "TOTALYTD([Sales Amount], Calendar[Day])"),
    (
        "Growth",
        "VAR p = CALCULATE([Sales Amount], DATEADD(Calendar[Day], -1, YEAR)) RETURN DIVIDE([Sales Amount] - p, p)",
    ),
];

struct Server {
    connector: &'static str,
    function: &'static str,
    server: String,
    database: String,
    schema: String,
}

fn servers() -> Vec<Server> {
    let schema = std::env::var("BICRAFT_DQ_TEST_SCHEMA").unwrap_or_else(|_| "star".into());
    let mut out = Vec::new();
    if let Ok(server) = std::env::var("BICRAFT_POSTGRESQL_TEST_SERVER") {
        out.push(Server {
            connector: "postgresql",
            function: "PostgreSQL.Database",
            server,
            database: std::env::var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|_| "postgres".into()),
            schema: schema.clone(),
        });
    }
    if let Ok(server) = std::env::var("BICRAFT_MYSQL_TEST_SERVER") {
        out.push(Server {
            connector: "mysql",
            function: "MySQL.Database",
            server,
            database: schema.clone(),
            schema,
        });
    }
    if out.is_empty() {
        eprintln!("note: no BICRAFT_POSTGRESQL_TEST_SERVER or BICRAFT_MYSQL_TEST_SERVER: skipped");
    }
    out
}

/// A session over the star schema of `v`, its tables in DirectQuery or, with `import`, imported.
fn star(v: &Server, dir: &TempDir, import: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Live"}));
    for (name, source, cols) in TABLES {
        let m = format!(
            "let\n    Source = {}(\"{}\", \"{}\"),\n    T = Source{{[Schema=\"{}\", Item=\"{source}\"]}}[Data]\nin\n    T",
            v.function, v.server, v.database, v.schema
        );
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for (c, ty, src) in *cols {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": src}),
            );
        }
        if !import {
            run(
                &mut s,
                "table.set_storage_mode",
                json!({"table": name, "mode": "directQuery"}),
            );
        }
    }
    for (from, to, active) in [
        ("Sales[DateKey]", "Calendar[DateKey]", true),
        ("Sales[ShipKey]", "Calendar[DateKey]", false),
        ("Sales[ProductId]", "Product[Id]", true),
        ("Sales[OrderDate]", "Season[Day]", true),
        ("Sales[CustomerId]", "Customer[Id]", true),
        ("Returns[ProductId]", "Product[Id]", true),
        ("Returns[DateKey]", "Calendar[DateKey]", true),
    ] {
        run(
            &mut s,
            "relationship.add",
            json!({"from": from, "to": to, "active": active}),
        );
    }
    for (name, expr) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expr}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Live"}));
    if import {
        run(
            &mut s,
            "model.refresh",
            json!({"allow_connectors": [v.connector]}),
        );
    } else {
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": [v.connector], "max_rows": 20_000_000}),
        );
    }
    s
}

/// Adds a table visual of `fields` under `filters`: its name.
fn show(s: &mut Session, fields: &[String], filters: &[Value]) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let v = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
               "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    for f in filters {
        let mut f = f.clone();
        f["page"] = json!("Main");
        f["visual"] = json!(v);
        run(s, "visual.filter", f);
    }
    v
}

fn answer_of(s: &Session, visual: &str) -> Value {
    let limits = crate::SnapshotLimits {
        data_budget_ms: 300_000,
        ..crate::SnapshotLimits::default()
    };
    let snap = s.snapshot_with(&limits);
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == visual {
                return v["data"].clone();
            }
        }
    }
    Value::Null
}

/// What each measure sends, by category and year and as a total, printed with the time of each of
/// `BICRAFT_DQ_TEST_RUNS` evaluations (1), the source read again for each; `BICRAFT_DQ_TEST_ONLY`
/// keeps the measures whose name holds it.
#[test]
fn live_queries_sent() {
    let runs: usize = std::env::var("BICRAFT_DQ_TEST_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let only = std::env::var("BICRAFT_DQ_TEST_ONLY").unwrap_or_default();
    for v in servers() {
        let dir = TempDir::new("dq-live");
        let mut s = star(&v, &dir, false);
        for by in [
            &["Product[Category]", "Calendar[Year]"][..],
            &["Customer[Name]"],
            &[],
        ] {
            for (m, _) in MEASURES.iter().filter(|(m, _)| m.contains(&only)) {
                let fields: Vec<String> = by
                    .iter()
                    .map(|f| (*f).to_string())
                    .chain([format!("[{m}]")])
                    .collect();
                let name = show(&mut s, &fields, &[]);
                let (mut times, mut d) = (Vec::new(), Value::Null);
                for _ in 0..runs {
                    run(
                        &mut s,
                        "view.set_direct_query",
                        json!({"allow_connectors": [v.connector], "max_rows": 20_000_000}),
                    );
                    let t0 = std::time::Instant::now();
                    d = answer_of(&s, &name);
                    times.push(t0.elapsed().as_millis());
                }
                run(&mut s, "visual.remove", json!({"page": "Main", "visual": name}));
                println!(
                    "## {} {fields:?} {times:?} ms {} {} because {}",
                    v.connector, d["status"], d["reason"], d["direct_query"]["rows_because"]
                );
                for t in d["direct_query"]["tables"].as_array().into_iter().flatten() {
                    println!("   {} {} rows {}", t["table"], t["path"], t["rows"]);
                    if t["table"] == "Sales" || t["path"] == "rows" {
                        println!("     {}", t["queries"]);
                    }
                }
            }
        }
    }
}

/// How long visuals of two dimensions, under a measure filter, under a top N filter and of two
/// facts take, and what the sales sent, printed for each of `BICRAFT_DQ_TEST_RUNS` evaluations (1),
/// the source read again for each ([`live_queries_sent`] times the measures).
#[test]
fn live_visuals_timed() {
    let runs: usize = std::env::var("BICRAFT_DQ_TEST_RUNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1);
    let cases: [(&[&str], Value); 6] = [
        (&["Product[Category]", "Calendar[Year]", "[Units]"], Value::Null),
        (&["Customer[Country]", "Calendar[Year]", "[Units]"], Value::Null),
        (&["Season[Year]", "[Units]", "[Orders]"], Value::Null),
        (
            &["Sales[CustomerId]", "[Units]"],
            json!({"field": "[Units]", "op": ">", "value": 1400}),
        ),
        (
            &["Calendar[Year]", "[Units]"],
            json!({"field": "Customer[Name]", "top": 10, "by": "[Units]"}),
        ),
        (&["Product[Category]", "[Units]", "[Sent Back]"], Value::Null),
    ];
    for v in servers() {
        let dir = TempDir::new("dq-live");
        let mut s = star(&v, &dir, false);
        run(
            &mut s,
            "measure.add",
            json!({"table": "Returns", "name": "Sent Back", "expression": "SUM(Returns[Qty])"}),
        );
        for (fields, filter) in &cases {
            let fields: Vec<String> = fields.iter().map(|f| (*f).to_string()).collect();
            let under: Vec<Value> = Some(filter)
                .filter(|f| !f.is_null())
                .cloned()
                .into_iter()
                .collect();
            let name = show(&mut s, &fields, &under);
            let (mut times, mut d) = (Vec::new(), Value::Null);
            for _ in 0..runs {
                run(
                    &mut s,
                    "view.set_direct_query",
                    json!({"allow_connectors": [v.connector], "max_rows": 20_000_000}),
                );
                let t0 = std::time::Instant::now();
                d = answer_of(&s, &name);
                times.push(t0.elapsed().as_millis());
            }
            run(&mut s, "visual.remove", json!({"page": "Main", "visual": name}));
            println!(
                "## {} {fields:?} {filter} {times:?} ms {} {} because {} top {}",
                v.connector,
                d["status"],
                d["reason"],
                d["direct_query"]["rows_because"],
                d["direct_query"]["top_n"]
            );
            for t in d["direct_query"]["tables"].as_array().into_iter().flatten() {
                println!("   {} {} rows {} {}", t["table"], t["path"], t["rows"], t["ms"]);
                if t["table"] == "Sales" {
                    println!("     {}", t["queries"]);
                }
            }
        }
    }
}

/// With `BICRAFT_DQ_TEST_WRITE=DIR`, writes `DIR/postgres.sql` and `DIR/mysql.sql`, which create
/// and fill the star schema with `BICRAFT_DQ_TEST_ROWS` sales (20,000): blanks, negatives, texts
/// that differ by case or trailing spaces, quotes, and keys no dimension row has.
#[test]
fn live_schema_is_written() {
    use std::fmt::Write as _;
    let Ok(dir) = std::env::var("BICRAFT_DQ_TEST_WRITE") else {
        eprintln!("note: BICRAFT_DQ_TEST_WRITE is unset: skipped");
        return;
    };
    let rows: usize = std::env::var("BICRAFT_DQ_TEST_ROWS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_000);
    let schema = std::env::var("BICRAFT_DQ_TEST_SCHEMA").unwrap_or_else(|_| "star".into());
    let regions = [
        "East", "east", "EAST", "East ", "West", "west", "North", "South", "é", "É", "O'Brien", "a\"b",
        "--x;",
    ];
    let categories = ["Bikes", "bikes", "Caps", "Gloves", "Hats ", "Hats"];
    let countries = ["FR", "DE", "fr", "US", "ES"];
    // a value, or NULL about once in `every`
    let or_null = |r: &mut Rng, every: usize, v: String| if r.below(every) == 0 { "NULL".into() } else { v };
    let text = |t: &str| format!("'{}'", t.replace('\'', "''"));
    let day = |n: usize| bicraft_locale::calendar::civil_from_serial(44_562 + i64::try_from(n).unwrap());
    let key = |(y, m, d): (i64, i64, i64)| format!("{y:04}{m:02}{d:02}");
    let mut r = Rng(20_261_223);
    let mut tables: Vec<(&str, &str, Vec<String>)> = vec![
        (
            "product",
            "id int primary key, name varchar(50), category varchar(50), rate double precision, packsize int, ODD varchar(60)",
            Vec::new(),
        ),
        (
            "customer",
            "id int primary key, name varchar(50), country varchar(20), segment varchar(5)",
            Vec::new(),
        ),
        (
            "caldate",
            "datekey int primary key, day date unique, year int, month int, monthname varchar(5)",
            Vec::new(),
        ),
        (
            "returns",
            "id int primary key, datekey int, product_id int, reason varchar(20), qty int, cost decimal(19,4)",
            Vec::new(),
        ),
        (
            "sales",
            "id int primary key, datekey int, shipkey int, orderdate date, product_id int, customer_id int, region varchar(20), qty int, price double precision, amount decimal(19,4)",
            Vec::new(),
        ),
    ];
    for i in 1..=500 {
        let c = *r.pick(&categories);
        let category = or_null(&mut r, 7, text(c));
        let rate = format!("{}", f64::from(u32::try_from(r.below(33)).unwrap()) / 8.0 - 1.0);
        let rate = or_null(&mut r, 6, rate);
        let odd = or_null(&mut r, 3, text(&format!("{c}\"'`]")));
        tables[0]
            .2
            .push(format!("{i},'P{i:04}',{category},{rate},{},{odd}", 1 + i % 7));
    }
    for i in 1..=800 {
        let c = *r.pick(&countries);
        let country = or_null(&mut r, 6, text(c));
        tables[1].2.push(format!(
            "{i},'Customer {i}',{country},'{}'",
            r.pick(&["A", "B", "C"])
        ));
    }
    for i in 0..1096 {
        let (y, m, d) = day(i);
        tables[2].2.push(format!(
            "{},'{y:04}-{m:02}-{d:02}',{y},{m},'M{m:02}'",
            key((y, m, d))
        ));
    }
    for i in 1..=rows {
        let n = r.below(1096);
        let ((y, m, d), ship) = (day(n), day((n + r.below(30)).min(1095)));
        let region = *r.pick(&regions);
        let region = or_null(&mut r, 14, text(region));
        let qty = (i64::try_from(r.below(43)).unwrap() - 3).to_string();
        let qty = or_null(&mut r, 20, qty);
        let price = f64::from(u32::try_from(r.below(8080)).unwrap()) / 8.0 - 10.0;
        let price = or_null(&mut r, 25, price.to_string());
        let units = i64::try_from(r.below(5_050_000)).unwrap() - 50_000;
        let sign = if units < 0 { "-" } else { "" };
        let amount = format!("{sign}{}.{:04}", units.abs() / 10_000, units.abs() % 10_000);
        let amount = or_null(&mut r, 30, amount);
        // products 501 to 505 are no row of `product`
        let (product, customer) = (1 + r.below(505), 1 + r.below(800));
        tables[4].2.push(format!(
            "{i},{},{},'{y:04}-{m:02}-{d:02}',{product},{customer},{region},{qty},{price},{amount}",
            key((y, m, d)),
            key(ship)
        ));
    }
    for i in 1..=rows / 4 {
        let reason = *r.pick(&["Broken", "broken", "Late", "Wrong ", "Wrong", "é"]);
        let reason = or_null(&mut r, 9, text(reason));
        let qty = (1 + r.below(9)).to_string();
        let qty = or_null(&mut r, 20, qty);
        let units = r.below(900_000);
        let cost = or_null(&mut r, 25, format!("{}.{:04}", units / 10_000, units % 10_000));
        let (day, product) = (key(day(r.below(1096))), 1 + r.below(505));
        tables[3]
            .2
            .push(format!("{i},{day},{product},{reason},{qty},{cost}"));
    }
    for (file, start, odd) in [
        (
            "postgres.sql",
            format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path={schema};\n"
            ),
            "\"od\"\"d `]n'ame\"",
        ),
        (
            "mysql.sql",
            format!(
                "DROP DATABASE IF EXISTS {schema}; CREATE DATABASE {schema} CHARACTER SET utf8mb4; USE {schema}; SET NAMES utf8mb4;\n"
            ),
            "`od\"d ``]n'ame`",
        ),
    ] {
        let mut out = start;
        for (name, columns, values) in &tables {
            writeln!(out, "CREATE TABLE {name}({});", columns.replace("ODD", odd)).unwrap();
            for part in values.chunks(1000) {
                writeln!(out, "INSERT INTO {name} VALUES ({});", part.join("),(")).unwrap();
            }
        }
        std::fs::write(std::path::Path::new(&dir).join(file), out).unwrap();
    }
}

/// A small generator (xorshift): the same visuals on every run of one seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n.max(1)).unwrap()).unwrap()
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// `v` with its texts in lower case and its rows in one order: which spelling of a value is shown,
/// and so where it sorts, is the first one the source sends.
fn spelt(v: &Value) -> Value {
    match v {
        Value::String(t) => json!(t.to_lowercase()),
        Value::Array(a) => json!(a.iter().map(spelt).collect::<Vec<_>>()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let mut v = spelt(v);
                    if k == "rows"
                        && let Some(rows) = v.as_array_mut()
                    {
                        let texts = |r: &Value| {
                            let cells = r.as_array().cloned().unwrap_or_default();
                            json!(cells.iter().filter(|c| !c.is_f64()).collect::<Vec<_>>()).to_string()
                        };
                        rows.sort_by_key(texts);
                    }
                    (k.clone(), v)
                })
                .collect(),
        ),
        _ => v.clone(),
    }
}

/// A random measure: leaves of Sales under arithmetic, conditions, filters and time intelligence.
fn random_measure(r: &mut Rng, depth: usize) -> String {
    const LEAVES: &[&str] = &[
        "SUM(Sales[Amount])",
        "SUM(Sales[Qty])",
        "[Units]",
        "[Sales Amount]",
        "COUNTROWS(Sales)",
        "AVERAGE(Sales[Price])",
        "MIN(Sales[Qty])",
        "MAX(Sales[Amount])",
        "COUNT(Sales[Price])",
        "DISTINCTCOUNT(Sales[Region])",
        "SUMX(Sales, Sales[Qty] * Sales[Price])",
        "SUMX(FILTER(Sales, Sales[Region] = \"EAST\"), Sales[Qty])",
        "[Unit Price]",
    ];
    if depth == 0 {
        return (*r.pick(LEAVES)).to_string();
    }
    let a = random_measure(r, depth - 1);
    let b = random_measure(r, depth - 1);
    match r.below(23) {
        0 => format!("{a} + {b}"),
        1 => format!("{a} - ({b})"),
        2 => format!("({a}) * 2"),
        3 | 4 => format!("DIVIDE({a}, {b})"),
        5 => format!("DIVIDE({a}, {b}, 0)"),
        6 => format!("IF(({a}) > ({b}), {a})"),
        7 => format!("IF(ISBLANK({a}), 0, {b})"),
        8 => format!("VAR x = {a} VAR y = {b} RETURN x - y"),
        9 => format!("CALCULATE({a}, Sales[Region] = \"east\")"),
        10 => format!("CALCULATE({a}, Product[Category] IN {{\"bikes\", \"Hats\"}})"),
        11 => format!("CALCULATE({a}, ALL(Product))"),
        12 => format!("DIVIDE({a}, CALCULATE({a}, ALL(Product[Category])))"),
        13 => format!("CALCULATE({a}, SAMEPERIODLASTYEAR(Calendar[Day]))"),
        14 => format!("TOTALYTD({a}, Calendar[Day])"),
        15 => format!("CALCULATE({a}, FILTER(ALL(Calendar), Calendar[Day] <= MAX(Calendar[Day])))"),
        16 => format!("SUMX(VALUES(Product[Category]), CALCULATE({a}))"),
        17 => format!("CALCULATE({a}, KEEPFILTERS(Sales[Qty] >= -1))"),
        18 => format!("COUNTROWS(FILTER(Sales, Sales[Qty] > 2)) - {a}"),
        19 => format!("CALCULATE({a}, Product[Odd ]]'\"] <> \"BIKES\"\"'`]\\\")"),
        20 => format!("CALCULATE({a}, DATEADD(Season[Day], -1, MONTH))"),
        21 => format!("CALCULATE({a}, REMOVEFILTERS(Sales[Region]), Calendar[Year] = 2023)"),
        _ => format!("COALESCE({a}, {b}, -1)"),
    }
}

/// Random visuals of random measures under random filters, answered from the source's groups:
/// the values of the same tables imported.
#[test]
fn live_answers_are_those_of_the_data_imported() {
    const FIELDS: &[&str] = &[
        "Product[Category]",
        "Product[Pack]",
        "Product[Odd ]]'\"]",
        "Calendar[Year]",
        "Calendar[Month]",
        "Season[Year]",
        "Season[Month]",
        "Customer[Country]",
        "Customer[Segment]",
        "Sales[Region]",
        "Sales[Qty]",
    ];
    let filters = [
        json!({"field": "Sales[Region]", "in": ["east", "O'Brien"]}),
        json!({"field": "Sales[Region]", "op": "<>", "value": "West"}),
        json!({"field": "Sales[Qty]", "op": "<", "value": 0}),
        json!({"field": "Sales[Qty]", "op": ">=", "value": 5}),
        json!({"field": "Sales[OrderDate]", "op": ">=", "value": "2023-05-17"}),
        json!({"field": "Calendar[Year]", "in": [2022, 2024]}),
        json!({"field": "Season[Month]", "op": "<", "value": 7}),
        json!({"field": "Calendar[Day]", "op": "<", "value": "2023-03-01"}),
        json!({"field": "Product[Category]", "in": ["hats", "Bikes"]}),
        json!({"field": "Product[Category]", "op": "=", "value": null}),
        json!({"field": "Product[Category]", "op": "<>", "value": "bikes"}),
        json!({"field": "Customer[Country]", "op": "=", "value": "fr"}),
        json!({"field": "Product[Pack]", "op": "<=", "value": 3}),
    ];
    let count: usize = std::env::var("BICRAFT_DQ_TEST_CASES")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(40);
    let seed: u64 = std::env::var("BICRAFT_DQ_TEST_SEED")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_261_223);
    compare_random(seed, count, &|r, case| {
        let mut fields: Vec<String> = Vec::new();
        for _ in 0..r.below(4) {
            let f = (*r.pick(FIELDS)).to_string();
            if !fields.contains(&f) {
                fields.push(f);
            }
        }
        let mut texts = Vec::new();
        for k in 0..=r.below(2) {
            let (name, depth) = (format!("R{case}_{k}"), r.below(3));
            let e = random_measure(r, depth);
            fields.push(format!("[{name}]"));
            texts.push((name, e));
        }
        let mut under: Vec<Value> = Vec::new();
        for _ in 0..r.below(3) {
            let f = r.pick(&filters).clone();
            if !under.iter().any(|u| u["field"] == f["field"]) {
                under.push(f);
            }
        }
        Case {
            fields,
            measures: texts,
            under,
        }
    });
}

/// The dynamic formats of measures (G345) come from the source's groups with the values: those of the
/// same tables imported, by row, and in the visual's own context.
#[test]
fn live_formats_are_those_of_the_data_imported() {
    let formats = [
        ("Units", r##"IF(SELECTEDMEASURE() > 10000, "#,0, ""k""", "#,0")"##),
        (
            "Sales Amount",
            r##"IF(SELECTEDVALUE(Calendar[Year]) = 2023, "$#,0", IF([Units] > 20000, "#,0.0,, ""M€""", "#,0 ""€"""))"##,
        ),
        (
            "Unit Price",
            r##"VAR p = CALCULATE(SELECTEDMEASURE(), ALL(Product)) RETURN IF(SELECTEDMEASURE() > p, "0.00 ""over""", "0.00 ""under""")"##,
        ),
        (
            "Turnover",
            r##"SWITCH(SELECTEDVALUE(Product[Category]), "bikes", "0 ""b""", "Caps", "0 ""c""", IF(HASONEVALUE(Sales[Region]), "0 ""r""", BLANK()))"##,
        ),
    ];
    let by: [&[&str]; 5] = [
        &[],
        &["Product[Category]"],
        &["Product[Category]", "Calendar[Year]"],
        &["Sales[Region]", "Calendar[Year]"],
        &["Customer[Country]"],
    ];
    for v in servers() {
        let (d1, d2) = (TempDir::new("dq-live"), TempDir::new("dq-live"));
        let (mut dq, mut import) = (star(&v, &d1, false), star(&v, &d2, true));
        for s in [&mut dq, &mut import] {
            for (name, f) in &formats {
                let p = json!({"table": "Sales", "name": name, "format_string_definition": f});
                run(s, "measure.set", p);
            }
        }
        let filter = json!({"field": "Sales[Qty]", "op": ">=", "value": 5});
        let mut seen = std::collections::BTreeSet::new();
        for (m, _) in &formats {
            for by in by {
                for under in [&[][..], std::slice::from_ref(&filter)] {
                    let mut fields: Vec<String> = by.iter().map(|f| (*f).to_string()).collect();
                    fields.push(format!("[{m}]"));
                    // each row's members with its value's format, and that of the total
                    let of = |s: &mut Session| {
                        let name = show(s, &fields, under);
                        let d = answer_of(s, &name);
                        run(s, "visual.remove", json!({"page": "Main", "visual": name}));
                        assert!(
                            d["status"] == "ok" && d["formats_reason"].is_null(),
                            "{fields:?}: {d}"
                        );
                        let f = &d["formats"];
                        let text = |i: &Value| {
                            i.as_u64()
                                .and_then(|i| f["texts"].get(usize::try_from(i).unwrap()))
                                .cloned()
                                .unwrap_or_default()
                        };
                        let column = &f["columns"][0];
                        let mut rows: Vec<(String, Value)> = Vec::new();
                        for (k, r) in d["rows"].as_array().unwrap().iter().enumerate() {
                            let members = &r.as_array().unwrap()[..by.len()];
                            rows.push((spelt(&json!(members)).to_string(), text(&column["rows"][k])));
                        }
                        rows.sort_by(|a, b| a.0.cmp(&b.0));
                        (rows, text(&column["total"]), d)
                    };
                    let (a, b) = (of(&mut dq), of(&mut import));
                    assert_eq!((&a.0, &a.1), (&b.0, &b.1), "{} {fields:?} {under:?}", v.connector);
                    let read = a.2["direct_query"]["tables"].as_array().unwrap();
                    let sales = read.iter().find(|t| t["table"] == "Sales").unwrap();
                    assert_eq!(sales["path"], "aggregate", "{fields:?}: {}", a.2["direct_query"]);
                    seen.extend(a.0.iter().map(|r| r.1.to_string()));
                }
            }
        }
        assert!(seen.len() >= 9, "{seen:?}");
    }
}

/// A random visual: its fields, the measures added for it (name, expression) and its filters.
struct Case {
    fields: Vec<String>,
    measures: Vec<(String, String)>,
    under: Vec<Value>,
}

/// `count` visuals `next` makes, on each server: the answers of the tables in DirectQuery are those
/// of the same tables imported. How many of them the source grouped, filtered by a value and cut
/// to a top N, by server.
fn compare_random(
    seed: u64,
    count: usize,
    next: &dyn Fn(&mut Rng, usize) -> Case,
) -> Vec<(&'static str, usize, usize, usize)> {
    let mut found = Vec::new();
    for v in servers() {
        let (d1, d2) = (TempDir::new("dq-live"), TempDir::new("dq-live"));
        let (mut dq, mut import) = (star(&v, &d1, false), star(&v, &d2, true));
        let mut r = Rng(seed);
        let (mut grouped, mut failed) = (0usize, Vec::new());
        let (mut kept, mut cut, mut refused) = (0usize, 0usize, 0usize);
        for case in 0..count {
            let Case {
                fields,
                measures: texts,
                under,
            } = next(&mut r, case);
            for (name, e) in &texts {
                for s in [&mut dq, &mut import] {
                    run(
                        s,
                        "measure.add",
                        json!({"table": "Sales", "name": name, "expression": e}),
                    );
                }
            }
            // the dimensions joined, then related here; a top N of few values asked too
            dq.direct_query.joined = case % 2 == 1;
            dq.direct_query.sent = case % 3 != 0;
            let ask = |s: &mut Session| {
                let name = show(s, &fields, &under);
                let d = answer_of(s, &name);
                run(s, "visual.remove", json!({"page": "Main", "visual": name}));
                d
            };
            let (a, b) = (ask(&mut dq), ask(&mut import));
            let read = a["direct_query"]["tables"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let of = |name: &str| read.iter().find(|t| t["table"] == name).cloned();
            let sales = of("Sales").or_else(|| of("Returns")).unwrap_or_default();
            grouped += usize::from(sales["path"] == "aggregate");
            kept += usize::from(sales["queries"].to_string().contains("bicraft_groups"));
            cut += usize::from(!a["direct_query"]["top_n"].is_null());
            // past the caps of the evaluator (combinations, time), which each path meets elsewhere
            if a["status"] != "ok" || b["status"] != "ok" {
                refused += 1;
                println!(
                    "{}: {fields:?} {texts:?}: {} / {}",
                    v.connector, a["reason"], b["reason"]
                );
                continue;
            }
            if !same(&spelt(&values(&a)), &spelt(&values(&b))) {
                // the rows one has and the other has not, of answers with the same columns
                let rows = |d: &Value| spelt(&values(d))["rows"].as_array().cloned().unwrap_or_default();
                let (x, y) = (rows(&a), rows(&b));
                let only = |x: &[Value], y: &[Value]| -> Vec<Value> {
                    x.iter()
                        .filter(|r| !y.iter().any(|o| same(o, r)))
                        .take(5)
                        .cloned()
                        .collect()
                };
                failed.push(format!(
                    "case {case} {} {fields:?} {texts:?} {under:?}\n dq {} rows, alone {:?}\n im {} rows, alone \
                     {:?}\n {}",
                    sales["path"],
                    x.len(),
                    only(&x, &y),
                    y.len(),
                    only(&y, &x),
                    sales["queries"]
                ));
            } else if sales["path"] != "aggregate" {
                println!(
                    "{}: rows for {fields:?} {texts:?}: {} {}",
                    v.connector, a["reason"], a["direct_query"]["rows_because"]
                );
            }
        }
        println!(
            "{}: {grouped} of {count} from groups, {kept} filtered and {cut} cut at the source",
            v.connector
        );
        found.push((v.connector, grouped, kept, cut));
        assert!(
            failed.is_empty(),
            "{} of {count}\n{}",
            failed.len(),
            failed.join("\n")
        );
        assert!(refused * 5 <= count, "{refused} of {count} not answered");
    }
    found
}

/// Visuals of Sales and of its returns, with filters on measures and aggregations and top N
/// filters: the values of the same tables imported, some of those filters applied by the source.
#[test]
fn live_filters_on_values_and_two_facts_are_those_of_the_data_imported() {
    const FIELDS: &[&str] = &[
        "Product[Category]",
        "Product[Id]",
        "Product[Name]",
        "Product[Pack]",
        "Calendar[Year]",
        "Calendar[Month]",
        "Season[Year]",
        "Customer[Name]",
        "Customer[Segment]",
        "Sales[Region]",
        "Sales[ProductId]",
        "Sales[CustomerId]",
        "Sales[DateKey]",
    ];
    const RETURNS: &[&str] = &[
        "SUM(Returns[Cost])",
        "COUNTROWS(Returns)",
        "[Sales Amount] - SUM(Returns[Cost])",
        "DIVIDE(SUM(Returns[Qty]), [Units])",
        "CALCULATE(SUM(Returns[Qty]), Returns[Reason] = \"broken\")",
        "CALCULATE(COUNTROWS(Returns), ALL(Product)) - [Orders]",
        "TOTALYTD(SUM(Returns[Cost]), Calendar[Day])",
        "AVERAGE(Returns[Qty]) + 0",
        "DISTINCTCOUNT(Returns[ProductId]) - DISTINCTCOUNT(Sales[ProductId])",
    ];
    const VALUES: &[&str] = &[
        "[Units]",
        "[Orders]",
        "[Sales Amount]",
        "[Best]",
        "[Turnover]",
        "[Unit Price]",
        "[Last Year]",
        "Sum(Sales[Qty])",
        "Avg(Sales[Price])",
        "Max(Sales[Amount])",
        "CountNonNull(Sales[Qty])",
    ];
    let columns = [
        json!({"field": "Calendar[Year]", "op": "=", "value": 2023}),
        json!({"field": "Calendar[Year]", "in": [2022, 2024]}),
        json!({"field": "Product[Category]", "in": ["hats", "Bikes"]}),
        json!({"field": "Sales[Region]", "op": "=", "value": "South"}),
        json!({"field": "Sales[Qty]", "op": ">=", "value": 5}),
        json!({"field": "Returns[Reason]", "op": "<>", "value": "late"}),
    ];
    let env = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let count = usize::try_from(env("BICRAFT_DQ_TEST_CASES").unwrap_or(40)).unwrap();
    let seed = env("BICRAFT_DQ_TEST_SEED").unwrap_or(20_261_224);
    let found = compare_random(seed, count, &|r, case| {
        // one group a row, under a bound on one aggregate
        if case % 3 == 1 {
            let by = *r.pick(&[
                "Sales[CustomerId]",
                "Sales[DateKey]",
                "Customer[Name]",
                "Product[Id]",
            ]);
            let (value, bounds) = *r.pick(&[
                ("[Units]", [250.0, 480.5, 700.0]),
                ("[Orders]", [18.0, 25.5, 40.0]),
                ("Sum(Sales[Amount])", [2_000.0, 6_000.5, 10_000.0]),
                ("[Best]", [450.0, 490.25, 503.0]),
                ("[Turnover]", [90_000.0, 250_000.5, -100.0]),
            ]);
            let op = *r.pick(&[">", ">=", "<", "<=", "="]);
            let mut under = vec![json!({"field": value, "op": op, "value": *r.pick(&bounds)})];
            if r.below(2) == 0 {
                under.push(columns[3 * r.below(2)].clone());
            }
            return Case {
                fields: vec![by.into(), (*r.pick(VALUES)).into()],
                measures: Vec::new(),
                under,
            };
        }
        let mut fields: Vec<String> = Vec::new();
        for _ in 0..=r.below(2) {
            let f = (*r.pick(FIELDS)).to_string();
            if !fields.contains(&f) {
                fields.push(f);
            }
        }
        let mut measures = Vec::new();
        if r.below(3) == 0 {
            measures.push((format!("F{case}"), (*r.pick(RETURNS)).to_string()));
            if r.below(4) == 0 {
                fields.push("Returns[Reason]".into());
            }
        } else if r.below(3) == 0 {
            measures.push((format!("F{case}"), random_measure(r, 1)));
        }
        fields.extend(measures.iter().map(|(n, _)| format!("[{n}]")));
        for _ in 0..=r.below(2) {
            let f = (*r.pick(VALUES)).to_string();
            if !fields.contains(&f) {
                fields.push(f);
            }
        }
        let mut under: Vec<Value> = Vec::new();
        let mut add = |f: Value| {
            if !under.iter().any(|u: &Value| u["field"] == f["field"]) {
                under.push(f);
            }
        };
        if r.below(3) > 0 {
            let op = *r.pick(&[">", ">=", "<", "<=", "=", "<>"]);
            let value = *r.pick(&[-3.0, 0.0, 1.0, 12.5, 40.0, 300.0, 700.0, 5000.0, 20_000.0]);
            add(json!({"field": *r.pick(VALUES), "op": op, "value": value}));
        }
        if r.below(2) == 0 {
            let column = *r.pick(&[
                "Customer[Name]",
                "Product[Name]",
                "Product[Category]",
                "Sales[CustomerId]",
                "Sales[DateKey]",
                "Sales[Region]",
                "Product[Id]",
            ]);
            add(
                json!({"field": column, "top": 1 + r.below(12), "by": *r.pick(VALUES),
                       "direction": *r.pick(&["top", "top", "bottom"])}),
            );
        }
        if r.below(2) == 0 {
            // the last is on the returns, which the others do not read
            let returns = measures.iter().any(|(_, e)| e.contains("Returns"));
            add(r.pick(&columns[..columns.len() - usize::from(!returns)]).clone());
        }
        Case {
            fields,
            measures,
            under,
        }
    });
    if count >= 40 {
        for (connector, grouped, kept, cut) in found {
            assert!(
                grouped > count / 2 && kept > 0 && cut > 0,
                "{connector}: {grouped} {kept} {cut}"
            );
        }
    }
}

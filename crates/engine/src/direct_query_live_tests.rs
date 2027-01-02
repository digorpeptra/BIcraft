//! G10, G141 and G482 against a real PostgreSQL, MySQL or MariaDB, SQL Server, ClickHouse, Trino, Spark, Hive and Impala, only
//! when their `BICRAFT_POSTGRESQL_TEST_SERVER`, `BICRAFT_MYSQL_TEST_SERVER`,
//! `BICRAFT_SQLSERVER_TEST_SERVER`, `BICRAFT_CLICKHOUSE_TEST_SERVER`,
//! `BICRAFT_STARBURST_TEST_SERVER`, `BICRAFT_HIVELLAP_TEST_SERVER`, `BICRAFT_IMPALA_TEST_SERVER` or `BICRAFT_SPARK_TEST_SERVER` (`host:port`; `BICRAFT_SPARK_TEST_HTTP_SERVER` a URL), user and password variables are set (a note and
//! nothing else otherwise), over the star schema named by `BICRAFT_DQ_TEST_SCHEMA` in database
//! `BICRAFT_POSTGRESQL_TEST_DATABASE` or `BICRAFT_SQLSERVER_TEST_DATABASE` (on MySQL and ClickHouse the
//! schema is the database, on Trino it is one of the catalog `memory`): `sales`, `returns`,
//! `product`, `customer` and `caldate`, and `odd` with its difficult values, which the tests only
//! read. [`live_schema_is_written`] writes the statements that create and fill it.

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
    // blanks, empty texts, trailing spaces, cases and accents, moments before 1900 and with
    // fractions, 64-bit whole numbers, decimals of 38 digits
    (
        "Odd",
        "odd",
        &[
            ("Id", "int64", "id"),
            ("ProductId", "int64", "product_id"),
            ("Code", "string", "code"),
            ("Flag", "boolean", "flag"),
            ("Day", "dateTime", "day"),
            ("Moment", "dateTime", "moment"),
            ("Big", "int64", "big"),
            ("Wide", "double", "wide"),
            ("Money", "decimal", "money"),
            ("Ratio", "double", "ratio"),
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

/// A server: its connector, the M expression of its call, and that of its table `{t}` read from
/// `Source`.
struct Server {
    connector: &'static str,
    source: String,
    table: String,
}

impl Server {
    /// The query of the table named `table` at the source.
    fn query(&self, table: &str) -> String {
        format!(
            "let\n    Source = {},\n    T = {}\nin\n    T",
            self.source,
            self.table.replace("{t}", table)
        )
    }
}

fn servers() -> Vec<Server> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let schema = var("BICRAFT_DQ_TEST_SCHEMA").unwrap_or_else(|| "star".into());
    let item = format!("Source{{[Schema=\"{schema}\", Item=\"{{t}}\"]}}[Data]");
    let mut out = Vec::new();
    if let Some(server) = var("BICRAFT_POSTGRESQL_TEST_SERVER") {
        let database = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
        out.push(Server {
            connector: "postgresql",
            source: format!("PostgreSQL.Database(\"{server}\", \"{database}\")"),
            table: item.clone(),
        });
    }
    if let Some(server) = var("BICRAFT_MYSQL_TEST_SERVER") {
        out.push(Server {
            connector: "mysql",
            source: format!("MySQL.Database(\"{server}\", \"{schema}\")"),
            table: item.clone(),
        });
    }
    if let Some(server) = var("BICRAFT_SQLSERVER_TEST_SERVER") {
        let database = var("BICRAFT_SQLSERVER_TEST_DATABASE").unwrap_or_else(|| "tempdb".into());
        out.push(Server {
            connector: "sqlserver",
            source: format!("Sql.Database(\"{server}\", \"{database}\")"),
            table: item.clone(),
        });
    }
    let by_name = |names: &[(&str, &str)]| {
        let step = |(name, kind): &(&str, &str)| format!("{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data]");
        format!("Source{}", names.iter().map(step).collect::<String>())
    };
    if let Some(server) = var("BICRAFT_CLICKHOUSE_TEST_SERVER") {
        let (host, port) = server.split_once(':').unwrap();
        out.push(Server {
            connector: "clickhouse",
            source: format!("ClickHouse.Database(\"{host}\", {port})"),
            table: by_name(&[(&schema, "Database"), ("{t}", "Table")]),
        });
    }
    if let Some(server) = var("BICRAFT_STARBURST_TEST_SERVER") {
        let (host, port) = server.split_once(':').unwrap();
        out.push(Server {
            connector: "starburst",
            source: format!("StarburstPresto.Contents(\"{host}\", {port})"),
            table: by_name(&[("memory", "Database"), (&schema, "Schema"), ("{t}", "Table")]),
        });
    }
    // (one server, over TCP and over HTTP)
    for (variable, connector, source) in [
        ("SPARK_TEST_SERVER", "spark", "ApacheSpark.Tables(\"{}\", 0)"),
        ("SPARK_TEST_HTTP_SERVER", "spark", "ApacheSpark.Tables(\"{}\", 2)"),
    ] {
        if let Some(server) = var(&format!("BICRAFT_{variable}")) {
            out.push(Server {
                connector,
                source: source.replace("{}", &server),
                table: item.clone(),
            });
        }
    }
    if let Some(server) = var("BICRAFT_HIVELLAP_TEST_SERVER") {
        out.push(Server {
            connector: "hivellap",
            source: format!("ApacheHiveLLAP.Database(\"{server}\", \"{schema}\", HiveProtocol.Standard)"),
            table: by_name(&[("{t}", "Table")]),
        });
    }
    if let Some(server) = var("BICRAFT_IMPALA_TEST_SERVER") {
        out.push(Server {
            connector: "impala",
            source: format!("Impala.Database(\"{server}\")"),
            table: by_name(&[(&schema, "Schema"), ("{t}", "Table")]),
        });
    }
    if out.is_empty() {
        eprintln!(
            "note: no BICRAFT_POSTGRESQL_TEST_SERVER, BICRAFT_MYSQL_TEST_SERVER, \
             BICRAFT_SQLSERVER_TEST_SERVER, BICRAFT_CLICKHOUSE_TEST_SERVER, \
             BICRAFT_STARBURST_TEST_SERVER, BICRAFT_SPARK_TEST_SERVER, BICRAFT_HIVELLAP_TEST_SERVER nor \
             BICRAFT_IMPALA_TEST_SERVER: skipped"
        );
    }
    out
}

/// A session over the star schema of `v`, its tables in DirectQuery or, with `import`, imported.
fn star(v: &Server, dir: &TempDir, import: bool) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Live"}));
    for (name, source, cols) in TABLES {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": v.query(source)}}),
        );
        for (c, ty, src) in *cols {
            // (no name of Impala holds a grave accent)
            let src = match *src {
                "od\"d `]n'ame" if v.connector == "impala" => "odd",
                src => src,
            };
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
        ("Odd[ProductId]", "Product[Id]", true),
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

/// One visual by hand, `BICRAFT_DQ_TEST_VISUAL` (`{"fields": […], "measures": [[name, expression], …],
/// "under": [filter, …]}`): its rows in DirectQuery and imported, printed, and what was sent.
#[test]
fn live_visual_by_hand() {
    let Ok(text) = std::env::var("BICRAFT_DQ_TEST_VISUAL") else {
        return;
    };
    let of: Value = serde_json::from_str(&text).unwrap();
    let texts = |v: &Value| -> Vec<String> {
        let list = v.as_array().into_iter().flatten();
        list.map(|x| x.as_str().unwrap_or_default().to_string()).collect()
    };
    for v in servers() {
        for imported in [false, true] {
            let dir = TempDir::new("dq-live");
            let mut s = star(&v, &dir, imported);
            for m in of["measures"].as_array().into_iter().flatten() {
                let m = texts(m);
                run(
                    &mut s,
                    "measure.add",
                    json!({"table": "Sales", "name": m[0], "expression": m[1]}),
                );
            }
            let under = of["under"].as_array().cloned().unwrap_or_default();
            let name = show(&mut s, &texts(&of["fields"]), &under);
            let d = answer_of(&s, &name);
            println!(
                "## {} imported {imported}: {} {}\n{}\n{}",
                v.connector, d["status"], d["reason"], d["rows"], d["direct_query"]
            );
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
    // `{T}` and `{D}` stand for what a dialect writes before a text and a date or a moment
    let text = |t: &str| format!("{{T}}'{}'", t.replace('\'', "''"));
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
        (
            "odd",
            "id int primary key, product_id int, code varchar(20), flag boolean, day date, moment timestamp(6), big bigint, wide decimal(38,10), money decimal(19,4), ratio double precision",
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
            "{},{{D}}'{y:04}-{m:02}-{d:02}',{y},{m},'M{m:02}'",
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
            "{i},{},{},{{D}}'{y:04}-{m:02}-{d:02}',{product},{customer},{region},{qty},{price},{amount}",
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
    // ClickHouse's dates start in 1900, MySQL's `datetime` in 1000
    let days = [
        "1000-01-01",
        "1582-10-15",
        "1899-12-29",
        "1899-12-31",
        "1900-01-01",
        "1900-03-01",
        "1969-12-31",
        "2000-02-29",
        "2023-01-05",
        "2024-02-29",
        "9999-12-31",
    ];
    let times = [
        "00:00:00",
        "00:00:00.001",
        "11:59:59.999",
        "12:30:15.25",
        "23:59:59.998",
    ];
    let codes = [
        "", " ", "a", "A", "a ", " a", "é", "É", "e\u{301}", "ß", "ss", "O'Brien", "\"q\"", "1", "01", "%",
        "_", "x\ty", "null",
    ];
    let whole = [
        "-9223372036854775808",
        "9223372036854775807",
        "9007199254740993",
        "-9007199254740993",
        "0",
        "5",
        "-5",
        "2147483648",
    ];
    let wide = [
        "9999999999999999999999999.9999999999",
        "-1234567890123456789012345.0123456789",
        "0.0000000001",
        "0",
        "5",
        "5.0000000001",
        "-5",
    ];
    let money = ["99999999999.9999", "-0.0001", "0.0001", "0", "5", "12.3456"];
    let ratio = ["0.1", "0.2", "0.3", "-2.5", "0", "5", "1e15", "1e-10"];
    for i in 1..=rows.min(3_000) {
        let of = |r: &mut Rng, from: &[&str]| {
            let v = (*r.pick(from)).to_string();
            or_null(r, 9, v)
        };
        let product = 1 + r.below(505);
        let code = text(r.pick::<&str>(&codes));
        let code = or_null(&mut r, 9, code);
        let flag = of(&mut r, &["{Y}", "{N}"]);
        let day = format!("{{D}}'{}'", r.pick(&days));
        let day = or_null(&mut r, 9, day);
        let moment = format!("{{M}}'{} {}'", r.pick(&days), r.pick(&times));
        let moment = or_null(&mut r, 9, moment);
        let (big, wide, money) = (of(&mut r, &whole), of(&mut r, &wide), of(&mut r, &money));
        let ratio = of(&mut r, &ratio);
        tables[5].2.push(format!(
            "{i},{product},{code},{flag},{day},{moment},{big},{wide},{money},{ratio}"
        ));
    }
    // file, how it starts, the odd column's name, the types it names otherwise, what stands for
    // `{T}`, `{D}`, `{M}`, `{Y}` and `{N}`
    /// The types of Spark, Hive and Impala.
    const OF_HIVE: &[(&str, &str)] = &[
        (" primary key", ""),
        (" unique", ""),
        ("double precision", "double"),
        ("varchar(50)", "string"),
        ("varchar(60)", "string"),
        ("varchar(20)", "string"),
        ("varchar(5)", "string"),
        ("timestamp(6)", "timestamp"),
    ];
    type Files<'a> = [(&'a str, String, &'a str, &'a [(&'a str, &'a str)], [&'a str; 5]); 8];
    let files: Files<'_> = [
        (
            "postgres.sql",
            format!(
                "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; SET search_path={schema};\n"
            ),
            "\"od\"\"d `]n'ame\"",
            &[],
            ["", "", "", "true", "false"],
        ),
        (
            "mysql.sql",
            format!(
                "DROP DATABASE IF EXISTS {schema}; CREATE DATABASE {schema} CHARACTER SET utf8mb4; USE {schema}; SET NAMES utf8mb4;\n"
            ),
            "`od\"d ``]n'ame`",
            &[("timestamp(6)", "datetime(6)")],
            ["", "", "", "true", "false"],
        ),
        (
            "sqlserver.sql",
            format!("IF SCHEMA_ID('{schema}') IS NULL EXEC('CREATE SCHEMA {schema}');\nGO\n"),
            "[od\"d `]]n'ame]",
            &[
                ("varchar(", "nvarchar("),
                ("boolean", "bit"),
                ("timestamp(6)", "datetime2(7)"),
            ],
            ["N", "", "", "1", "0"],
        ),
        (
            "clickhouse.sql",
            format!("DROP DATABASE IF EXISTS {schema};\nCREATE DATABASE {schema};\n"),
            "`od\"d \\`]n'ame`",
            &[
                ("id int primary key", "id Int32"),
                ("datekey int primary key", "datekey Int32"),
                (" unique", ""),
                ("varchar(50)", "Nullable(String)"),
                ("varchar(60)", "Nullable(String)"),
                ("varchar(20)", "Nullable(String)"),
                ("varchar(5)", "Nullable(String)"),
                ("bigint", "Nullable(Int64)"),
                (" int", " Nullable(Int32)"),
                ("double precision", "Nullable(Float64)"),
                ("boolean", "Nullable(Bool)"),
                ("day date", "day Nullable(Date32)"),
                ("orderdate date", "orderdate Nullable(Date32)"),
                ("timestamp(6)", "Nullable(DateTime64(6))"),
                ("decimal(19,4)", "Nullable(Decimal(19,4))"),
                ("decimal(38,10)", "Nullable(Decimal(38,10))"),
            ],
            ["", "", "", "true", "false"],
        ),
        (
            "trino.sql",
            format!("CREATE SCHEMA IF NOT EXISTS memory.{schema};\n"),
            "\"od\"\"d `]n'ame\"",
            &[
                (" primary key", ""),
                (" unique", ""),
                ("double precision", "double"),
            ],
            ["", "DATE ", "TIMESTAMP ", "true", "false"],
        ),
        (
            "spark.sql",
            format!("DROP DATABASE IF EXISTS {schema} CASCADE;\nCREATE DATABASE {schema};\n"),
            "`od\"d ``]n'ame`",
            OF_HIVE,
            ["", "DATE ", "TIMESTAMP ", "true", "false"],
        ),
        (
            "hive.sql",
            format!("DROP DATABASE IF EXISTS {schema} CASCADE;\nCREATE DATABASE {schema};\n"),
            "`od\"d ``]n'ame`",
            OF_HIVE,
            ["", "DATE ", "TIMESTAMP ", "true", "false"],
        ),
        (
            "impala.sql",
            format!("DROP DATABASE IF EXISTS {schema} CASCADE;\nCREATE DATABASE {schema};\n"),
            // (it has no way to write a grave accent in a name)
            "`odd`",
            OF_HIVE,
            ["", "DATE ", "{M}", "true", "false"],
        ),
    ];
    for (file, start, odd, types, marks) in files {
        let mut out = start;
        let (server, trino, clickhouse, spark) = (
            file == "sqlserver.sql",
            file == "trino.sql",
            file == "clickhouse.sql",
            ["spark.sql", "hive.sql", "impala.sql"].contains(&file),
        );
        let impala = file == "impala.sql";
        let end = if server { ";\nGO" } else { ";" };
        for (name, columns, values) in &tables {
            let mut columns = columns.replace("ODD", odd);
            for (from, to) in types {
                columns = columns.replace(from, to);
            }
            let name = match (server || clickhouse || spark, trino) {
                // (`returns` is a word of Impala's own)
                (true, _) if spark => format!("{schema}.`{name}`"),
                (true, _) => format!("{schema}.{name}"),
                (_, true) => format!("memory.{schema}.{name}"),
                _ => (*name).to_string(),
            };
            if server || trino {
                writeln!(out, "DROP TABLE IF EXISTS {name}{end}").unwrap();
            }
            let engine = if clickhouse {
                " ENGINE = MergeTree ORDER BY tuple()"
            } else {
                ""
            };
            writeln!(out, "CREATE TABLE {name}({columns}){engine}{end}").unwrap();
            for part in values.chunks(if server { 100 } else { 1000 }) {
                let mut rows = part.join(if server { "),\n(" } else { "),(" });
                // a date before ClickHouse's own is no date there, nor a moment before 1400 one of Impala
                if clickhouse || impala {
                    for day in [
                        "1000-01-01",
                        "1582-10-15",
                        "1899-12-29",
                        "1899-12-31",
                        "9999-12-31",
                    ] {
                        rows = rows.replace(&format!("'{day}"), "'1950-06-07");
                    }
                }
                // two texts side by side are one there: a quote is `\'`
                if spark {
                    rows = rows.replace("O''Brien", "O\\'Brien").replace("\"''`", "\"\\'`");
                }
                for (mark, with) in ["{T}", "{D}", "{M}", "{Y}", "{N}"].iter().zip(marks) {
                    rows = rows.replace(mark, with);
                }
                // (Impala has no constant of a moment)
                if impala {
                    let mut parts = rows.split("{M}'");
                    let mut made = parts.next().unwrap_or_default().to_string();
                    for part in parts {
                        let (moment, rest) = part.split_once('\'').unwrap();
                        write!(made, "CAST('{moment}' AS timestamp){rest}").unwrap();
                    }
                    rows = made;
                }
                writeln!(out, "INSERT INTO {name} VALUES ({rows}){end}").unwrap();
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
        // dates, amounts beside other numbers and columns of texts, row by row
        "SUMX(FILTER(Sales, Sales[OrderDate] >= dt\"2023-05-17\"), Sales[Qty])",
        "COUNTROWS(FILTER(Sales, NOT(Sales[OrderDate] < DATE(2023, 5, 17))))",
        "SUMX(FILTER(Sales, RELATED(Calendar[Day]) <> DATE(2022, 1, 3)), Sales[Amount])",
        "SUMX(Sales, IF(Sales[Qty] > 2, Sales[Amount], Sales[Qty]) + 1)",
        "AVERAGEX(Sales, SWITCH(Sales[Qty], 1, Sales[Amount], 2, 7, -Sales[Amount]) * Sales[Qty])",
        "MINX(Sales, IF(Sales[Qty] > 2, Sales[Amount], Sales[Price]))",
        "MAXX(Sales, Sales[Qty] - Sales[Amount])",
        "AVERAGEX(Sales, Sales[Amount] + Sales[Price])",
        "COUNTROWS(FILTER(Sales, RELATED(Product[Name]) <> RELATED(Customer[Name])))",
        "COUNTROWS(FILTER(Sales, Sales[Region] > RELATED(Product[Category])))",
        "SUMX(FILTER(Sales, RELATED(Customer[Name]) > \"m\"), Sales[Qty])",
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

/// The first rows of a list asked of the server are those of the table read whole: the same number of rows, the same values of
/// the column they are in the order of, and each row one of the table's. With the time of each (G1114).
#[test]
fn live_first_rows_are_those_of_the_table() {
    let filters = [
        "",
        "Sales[Qty] > 5",
        "Product[Category] = \"bikes\"",
        "Calendar[Year] = 2023, Sales[Qty] >= 10",
        "Customer[Country] IN {\"FR\", \"DE\"}, TREATAS({\"East\", \"west\", \"é\"}, Sales[Region])",
        "FILTER(ALL(Sales[OrderDate]), Sales[OrderDate] >= DATE(2022, 3, 1) && Sales[OrderDate] < DATE(2022, 4, 1))",
    ];
    for v in servers() {
        let dirs = (TempDir::new("dq-live"), TempDir::new("dq-live"));
        let (mut s, mut whole) = (star(&v, &dirs.0, false), star(&v, &dirs.1, false));
        s.direct_query.counted = true;
        whole.direct_query.rows_only = true;
        let mut first = 0;
        for f in filters {
            let of = match f {
                "" => "Sales".to_string(),
                f => format!("CALCULATETABLE(Sales, {f})"),
            };
            for (key, way) in [
                ("", ""),
                ("Id", "DESC"),
                ("Amount", "ASC"),
                ("Amount", "DESC"),
                ("Price", "DESC"),
                ("Qty", "ASC"),
                ("OrderDate", "DESC"),
            ] {
                let order = match key {
                    "" => String::new(),
                    key => format!(" ORDER BY Sales[{key}] {way}"),
                };
                let p = |n: usize| json!({"query": format!("EVALUATE {of}{order}"), "max_rows": n});
                let t0 = std::time::Instant::now();
                let got = run(&mut s, "dax.evaluate", p(1000));
                let took = t0.elapsed().as_millis();
                let t0 = std::time::Instant::now();
                let want = run(&mut whole, "dax.evaluate", p(100_000));
                let read = t0.elapsed().as_millis();
                let (got, tables) = (&got["results"][0], &got["direct_query"]["tables"]);
                let want = &want["results"][0];
                assert_eq!(got["row_count"], want["row_count"], "{} {f} {order}", v.connector);
                let rows = |d: &Value| d["rows"].as_array().unwrap().clone();
                let (a, b) = (rows(got), rows(want));
                let named = format!("Sales[{key}]");
                if !key.is_empty() {
                    let keys = |rows: &[Value]| {
                        rows.iter()
                            .take(1000)
                            .map(|r| r[&named].clone())
                            .collect::<Vec<_>>()
                    };
                    assert_eq!(keys(&a), keys(&b), "{} {f} {order}", v.connector);
                }
                // (a text under several spellings is the first of those read)
                let spelt = |r: &Value| r.to_string().to_lowercase();
                let all: std::collections::HashSet<String> = b.iter().map(spelt).collect();
                let all_read = b.len() < 100_000;
                assert!(
                    !all_read || a.iter().all(|r| all.contains(&spelt(r))),
                    "{f} {order}"
                );
                let sales = tables
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|t| t["table"] == "Sales")
                    .unwrap();
                let few = sales["rows"].as_u64().unwrap() <= 1000;
                first += usize::from(few);
                println!(
                    "{} {took} ms, {read} for the whole, {} rows of {}: {f}{order}",
                    v.connector, sales["rows"], got["row_count"]
                );
            }
        }
        assert!(first >= 35, "{}: {first} asked of the source", v.connector);
    }
}

/// The first rows of a visual exported from the first groups that the server sends are those of every group: with the time of each
/// (G1114). `BICRAFT_DQ_TEST_EXPORTED`: how many rows (2,000).
#[test]
fn live_exports_ask_for_the_first_groups() {
    let rows = std::env::var("BICRAFT_DQ_TEST_EXPORTED").ok();
    let rows = rows.and_then(|n| n.parse().ok()).unwrap_or(2_000);
    let filter = json!({"field": "Calendar[Year]", "op": "=", "value": 2023});
    for v in servers() {
        let dirs = (TempDir::new("dq-live"), TempDir::new("dq-live"));
        let (mut s, mut whole) = (star(&v, &dirs.0, false), star(&v, &dirs.1, false));
        whole.direct_query.rows_only = true;
        let (mut first, mut compared) = (0, 0);
        for (sort, direction) in [
            ("Calendar[Day]", "asc"),
            ("Calendar[Day]", "desc"),
            ("Customer[Id]", "asc"),
            ("Product[Id]", "desc"),
            ("[Sales Amount]", "desc"),
        ] {
            for under in [&[][..], std::slice::from_ref(&filter)] {
                let mut told = Vec::new();
                for s in [&mut s, &mut whole] {
                    let fields = [
                        "Calendar[Day]",
                        "Product[Id]",
                        "Customer[Id]",
                        "[Units]",
                        "[Sales Amount]",
                        "[Unit Price]",
                        "[Mean]",
                    ];
                    let name = show(s, &fields.map(str::to_string), under);
                    let p = json!({"page": "Main", "visual": name, "field": sort, "direction": direction});
                    run(s, "visual.set_sort", p);
                    let report = s.report.as_ref().unwrap();
                    let holds = |p: &&bicraft_report::Page| p.visuals.iter().any(|x| x.name == name);
                    let page = report.pages.iter().find(holds).unwrap();
                    let visual = page.visuals.iter().find(|x| x.name == name).unwrap();
                    let t0 = std::time::Instant::now();
                    let d = crate::preview::export_rows(s, report, page, visual, false, rows);
                    let ms = t0.elapsed().as_millis();
                    assert_eq!(d["status"], "ok", "{d}");
                    run(s, "visual.remove", json!({"page": "Main", "visual": name}));
                    told.push((d, ms));
                }
                let ((a, ms), (b, read)) = (&told[0], &told[1]);
                let (x, y) = (a["rows"].as_array().unwrap(), b["rows"].as_array().unwrap());
                let what = format!("{} by {sort} {direction}, {} filters", v.connector, under.len());
                assert!(a["stopped_after_s"].is_null(), "{what}");
                // (every row read may take longer than an export has: the rows it holds then are the first)
                let late = !b["stopped_after_s"].is_null();
                assert!(x.len() == y.len() || late && !y.is_empty(), "{what}");
                compared += usize::from(!late && sort == "[Sales Amount]");
                for (x, y) in x.iter().zip(y) {
                    assert!(same(x, y), "{what}: {x} {y}");
                }
                let tables = a["direct_query"]["tables"].as_array().unwrap();
                let sent = tables.iter().find(|t| t["table"] == "Sales").unwrap()["rows"].clone();
                first += usize::from(a["total_rows"].is_null() && sent.as_u64().unwrap() < 2 * rows as u64);
                println!(
                    "{what}: {ms} ms, {read} for the whole{}, {sent} groups sent",
                    if late { ", stopped" } else { "" }
                );
            }
        }
        assert!(first > 0 && compared > 0, "{}: {first} {compared}", v.connector);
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
            let sales = ["Sales", "Returns", "Odd"].iter().find_map(|t| of(t));
            let sales = sales.unwrap_or_default();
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
            let (mut p, mut q) = (spelt(&values(&a)), spelt(&values(&b)));
            // a total past the time the evaluator gives it, on a busy machine, says so instead
            let late = |d: &Value| {
                d["totals_reason"]
                    .to_string()
                    .contains("longer than the preview allows")
            };
            if late(&p) || late(&q) {
                println!("{}: no total for {fields:?} {texts:?} in time", v.connector);
                for d in [&mut p, &mut q].into_iter().filter_map(Value::as_object_mut) {
                    d.remove("totals");
                    d.remove("totals_reason");
                }
            }
            if !same(&p, &q) {
                // the rows one has and the other has not, of answers with the same columns
                let rows = |d: &Value| d["rows"].as_array().cloned().unwrap_or_default();
                let (x, y) = (rows(&p), rows(&q));
                let only = |x: &[Value], y: &[Value]| -> Vec<Value> {
                    x.iter()
                        .filter(|r| !y.iter().any(|o| same(o, r)))
                        .take(5)
                        .cloned()
                        .collect()
                };
                // and what else differs
                let keys = p.as_object().into_iter().chain(q.as_object()).flatten();
                let apart: std::collections::BTreeMap<_, _> = keys
                    .filter(|(k, _)| *k != "rows" && !same(&p[k.as_str()], &q[k.as_str()]))
                    .map(|(k, _)| (k, (p[k.as_str()].to_string(), q[k.as_str()].to_string())))
                    .collect();
                failed.push(format!(
                    "case {case} {} {fields:?} {texts:?} {under:?} {apart:?}\n dq {} rows, alone {:?}\n im {} \
                     rows, alone {:?}\n {}",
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

/// Visuals of the difficult values ([`live_schema_is_written`]'s `odd`): empty texts, texts of spaces, unlike by
/// case or accent, moments before 1900 and to the millisecond, 64-bit whole numbers, decimals of 38
/// digits, as members, under aggregations and conditions of measures, and under filters: those of
/// the same table imported. No condition names a text another value equals by DAX's `=` alone (`é` and
/// `É`, `ß` and `ss`): there the two differ on purpose (docs/formats/model-objects.md, "Composite
/// measures from the groups").
#[test]
fn live_difficult_values_are_those_of_the_data_imported() {
    const FIELDS: &[&str] = &[
        "Odd[Code]",
        "Odd[Code]",
        "Odd[Flag]",
        "Odd[Day]",
        "Odd[Moment]",
        "Odd[Big]",
        "Odd[Money]",
        "Odd[Wide]",
        "Product[Category]",
        "Product[Pack]",
    ];
    const VALUES: &[&str] = &[
        "COUNTROWS(Odd)",
        "COUNT(Odd[Code])",
        "COUNTBLANK(Odd[Code])",
        "DISTINCTCOUNT(Odd[Code])",
        "DISTINCTCOUNT(Odd[Moment])",
        "DISTINCTCOUNT(Odd[Big])",
        "MIN(Odd[Day])",
        "MAX(Odd[Moment])",
        "MIN(Odd[Code])",
        "MAX(Odd[Code])",
        "MIN(Odd[Big])",
        "MAX(Odd[Big])",
        "SUM(Odd[Money])",
        "AVERAGE(Odd[Money])",
        "MAX(Odd[Wide])",
        "MIN(Odd[Ratio])",
        "CALCULATE(COUNTROWS(Odd), Odd[Code] = \"a\")",
        "CALCULATE(COUNTROWS(Odd), Odd[Code] = \"\")",
        "CALCULATE(COUNTROWS(Odd), Odd[Code] <> \"O'Brien\")",
        "CALCULATE(COUNTROWS(Odd), ISBLANK(Odd[Code]))",
        "CALCULATE(COUNTROWS(Odd), Odd[Code] IN {\"null\", \"01\", BLANK()})",
        "CALCULATE(COUNTROWS(Odd), Odd[Day] < DATE(1900, 1, 1))",
        "CALCULATE(SUM(Odd[Money]), Odd[Moment] >= DATE(1969, 12, 31) + TIME(11, 59, 59))",
        "CALCULATE(COUNTROWS(Odd), Odd[Flag] = TRUE())",
        "CALCULATE(COUNTROWS(Odd), Odd[Big] > 5)",
        "CALCULATE(COUNTROWS(Odd), Odd[Wide] >= 5)",
        "SUMX(Odd, Odd[Money] * Odd[ProductId])",
        "SUMX(FILTER(Odd, Odd[Code] <> \"a\"), Odd[Money])",
        "SUMX(Odd, IF(Odd[Flag], Odd[Money], 0))",
        "SUMX(FILTER(Odd, Odd[Code] > \"b\"), Odd[Money])",
        "COUNTROWS(FILTER(Odd, Odd[Money] <= 0))",
    ];
    let filters = [
        json!({"field": "Odd[Code]", "in": ["a", ""]}),
        json!({"field": "Odd[Code]", "op": "=", "value": null}),
        json!({"field": "Odd[Code]", "op": "<>", "value": "A"}),
        json!({"field": "Odd[Code]", "in": ["x\ty", "%", " a"]}),
        json!({"field": "Odd[Flag]", "op": "=", "value": true}),
        json!({"field": "Odd[Day]", "op": "<", "value": "1970-01-01"}),
        json!({"field": "Odd[Day]", "op": ">=", "value": "2000-02-29"}),
        json!({"field": "Odd[Moment]", "op": "<=", "value": "1969-12-31"}),
        json!({"field": "Odd[Big]", "op": ">", "value": 0}),
        json!({"field": "Odd[Money]", "op": "<", "value": 5}),
        json!({"field": "Odd[Wide]", "op": ">=", "value": 5}),
        json!({"field": "Product[Category]", "in": ["hats", "Bikes"]}),
    ];
    let env = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let count = usize::try_from(env("BICRAFT_DQ_TEST_CASES").unwrap_or(40)).unwrap();
    let seed = env("BICRAFT_DQ_TEST_SEED").unwrap_or(20_261_225);
    compare_random(seed, count, &|r, case| {
        let mut fields: Vec<String> = Vec::new();
        for _ in 0..r.below(3) {
            let f = (*r.pick(FIELDS)).to_string();
            if !fields.contains(&f) {
                fields.push(f);
            }
        }
        let mut measures = Vec::new();
        for k in 0..=r.below(2) {
            let name = format!("O{case}_{k}");
            fields.push(format!("[{name}]"));
            measures.push((name, (*r.pick(VALUES)).to_string()));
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
            measures,
            under,
        }
    });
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

#[path = "direct_query_visuals_tests.rs"]
mod visuals_tests;

/// G1042: a relationship on texts under a collation of Turkish of a real SQL Server, whose capital of `i` is `İ`: a visual
/// over the live tables shows what one over the same rows imported does. It makes its two tables in `tempdb`.
#[test]
fn live_keys_of_a_turkish_collation_meet_as_imported() {
    let Some(v) = servers().into_iter().find(|v| v.connector == "sqlserver") else {
        return;
    };
    let (call, _) = v.source.rsplit_once(')').unwrap();
    let allow = json!(["sqlserver"]);
    let mut statements = Session::new();
    run(&mut statements, "model.new", json!({"name": "Sql"}));
    let mut count = 0;
    let mut sql = |text: &str| {
        count += 1;
        let m = format!("{call}, [Query=\"{text}; SELECT 1 AS ok\"])");
        let params = json!({"name": format!("T{count}"), "m": m, "allow_connectors": allow});
        run(&mut statements, "table.import", params);
    };
    for (kind, collation) in [("varchar(20)", "Turkish_BIN2"), ("nvarchar(20)", "Turkish_CI_AS")] {
        sql(&format!(
            "SET NOCOUNT ON; DROP TABLE IF EXISTS dbo.bicraft_dq_fact, dbo.bicraft_dq_town; \
             CREATE TABLE dbo.bicraft_dq_fact (k {kind} COLLATE {collation}, n int); \
             CREATE TABLE dbo.bicraft_dq_town (k {kind} COLLATE {collation}, area int); \
             INSERT INTO dbo.bicraft_dq_fact VALUES (N'izmir', 1), (N'IZMIR', 2), (N'İZMİR', 4), (N'bursa', 8), \
             (N'BURSA', 16), (N'ızmır', 32), (NULL, 64); \
             INSERT INTO dbo.bicraft_dq_town VALUES (N'Izmir', 1), (N'İzmir', 2), (N'Bursa', 3)"
        ));
        let answers: Vec<Vec<Value>> = [false, true]
            .map(|import| {
                let dir = TempDir::new("dq-turkish");
                let mut s = Session::new();
                run(&mut s, "model.new", json!({"name": "Live"}));
                for (name, source, other) in [
                    ("Fact", "bicraft_dq_fact", ("N", "n")),
                    ("Town", "bicraft_dq_town", ("Area", "area")),
                ] {
                    let m = format!(
                        "let\n    Source = {},\n    T = Source{{[Schema=\"dbo\", Item=\"{source}\"]}}[Data]\nin\n    T",
                        v.source
                    );
                    let partition = json!({"source_type": "m", "expression": m});
                    run(&mut s, "table.add", json!({"name": name, "partition": partition}));
                    for (c, ty, src) in [("K", "string", "k"), (other.0, "int64", other.1)] {
                        let column = json!({"table": name, "name": c, "data_type": ty, "source_column": src});
                        run(&mut s, "column.add", column);
                    }
                    if !import {
                        let mode = json!({"table": name, "mode": "directQuery"});
                        run(&mut s, "table.set_storage_mode", mode);
                    }
                }
                run(&mut s, "relationship.add", json!({"from": "Fact[K]", "to": "Town[K]"}));
                let sum = json!({"table": "Fact", "name": "Sum", "expression": "SUM(Fact[N])"});
                run(&mut s, "measure.add", sum);
                run(&mut s, "report.new", json!({}));
                run(&mut s, "page.add", json!({"display_name": "Main"}));
                run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Live"}));
                let (command, params) = match import {
                    true => ("model.refresh", json!({"allow_connectors": allow})),
                    false => ("view.set_direct_query", json!({"allow_connectors": allow})),
                };
                run(&mut s, command, params);
                let fields = ["Town[Area]", "Fact[K]"].map(|by| vec![by.to_string(), "[Sum]".to_string()]);
                let town = json!({"field": "Town[K]", "op": "=", "value": "izmir"});
                let under = [vec![], vec![town]];
                let mut out = Vec::new();
                for fields in &fields {
                    for filters in &under {
                        let visual = show(&mut s, fields, filters);
                        let data = answer_of(&s, &visual);
                        assert!(data["rows"].is_array(), "{data}");
                        // (each way gives the spelling it met first)
                        out.push(spelt(&data["rows"]));
                    }
                }
                out
            })
            .into();
        assert_eq!(answers[0], answers[1], "{kind} {collation}: live, then imported");
    }
    sql("DROP TABLE IF EXISTS dbo.bicraft_dq_fact, dbo.bicraft_dq_town");
}

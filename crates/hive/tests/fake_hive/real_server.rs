//! Checks against real HiveServer2 servers, each only when its variable is set
//! (docs/formats/hiveserver2.md, *Tested*; the scripts of `oracles/real-servers/` start them and print the
//! variables): a Spark Thrift server over TCP (`BICRAFT_SPARK_TEST_SERVER`, `host:port`) and over HTTP
//! (`BICRAFT_SPARK_TEST_HTTP_SERVER`, a URL), Hive (`BICRAFT_HIVELLAP_TEST_SERVER` and `_HTTP_SERVER`) and
//! Impala (`BICRAFT_IMPALA_TEST_SERVER`), with the product's `_USER`, `_PASSWORD`, `_CA_FILE` and `_ENCRYPT`.
//! The tables they need are made in the database `default`, from values written here, and dropped at the end.

use super::*;
use bicraft_data::TableData;
use bicraft_data::connect::Connectors;
use std::time::Instant;

#[path = "../../../../testsupport/folding.rs"]
mod folding;

struct Real {
    flavor: Flavor,
    /// The arguments of the connector call.
    args: String,
    http: bool,
    user: String,
    password: String,
    settings: Settings,
}

fn servers() -> Vec<Real> {
    let mut out = Vec::new();
    for flavor in [Flavor::Spark, Flavor::HiveLlap, Flavor::Impala] {
        let var = |n: &str| std::env::var(flavor.env_var(n)).ok().filter(|v| !v.is_empty());
        for (http, name) in [(false, "TEST_SERVER"), (true, "TEST_HTTP_SERVER")] {
            let Some(server) = var(name) else { continue };
            out.push(Real {
                flavor,
                args: match (flavor, http) {
                    (Flavor::Spark, false) => format!("\"{server}\", SparkProtocol.Standard"),
                    (Flavor::Spark, true) => format!("\"{server}\", SparkProtocol.HTTP"),
                    (Flavor::HiveLlap, false) => format!("\"{server}\", \"default\", HiveProtocol.Standard"),
                    (Flavor::HiveLlap, true) => format!("\"{server}\", \"default\", HiveProtocol.HTTP"),
                    _ => format!("\"{server}\""),
                },
                http,
                user: var("USER").unwrap_or_default(),
                password: var("PASSWORD").unwrap_or_default(),
                settings: Settings::from_env(flavor).unwrap(),
            });
        }
    }
    if out.is_empty() {
        eprintln!(
            "note: no BICRAFT_SPARK_TEST_SERVER, BICRAFT_HIVELLAP_TEST_SERVER or BICRAFT_IMPALA_TEST_SERVER: skipped"
        );
    }
    out
}

impl Real {
    fn options(&self) -> SourceOptions {
        self.options_with(&self.password, self.settings.clone())
    }

    fn options_with(&self, password: &str, settings: Settings) -> SourceOptions {
        // (no user: Impala's anonymous access)
        let signed = credential(&self.user, password).filter(|c| !c.user.is_empty());
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(HiveConnector::new(
            self.flavor,
            Arc::new(move |_| Ok(signed.clone())),
            settings,
        )));
        SourceOptions {
            connectors,
            ..SourceOptions::default()
        }
    }

    fn source(&self) -> String {
        format!("{}({})", self.flavor.function(), self.args)
    }

    fn steps(&self, name: &str, kind: &str) -> String {
        match self.flavor {
            Flavor::Spark => format!("Source{{[Schema=\"default\",Item=\"{name}\"]}}[Data]"),
            Flavor::Impala => format!(
                "Source{{[Name=\"default\",Kind=\"Schema\"]}}[Data]{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data]"
            ),
            _ => format!("Source{{[Name=\"{name}\",Kind=\"{kind}\"]}}[Data]"),
        }
    }

    fn m(&self, name: &str, kind: &str, then: &str) -> String {
        format!(
            "let Source = {}, T = {} in {then}",
            self.source(),
            self.steps(name, kind)
        )
    }

    fn load(&self, m: &str) -> Result<TableData, bicraft_data::Error> {
        load_m_with(m, &self.options())
    }

    /// The rows of a native query.
    fn sql(&self, statement: &str) -> Result<TableData, bicraft_data::Error> {
        let text = statement
            .replace('"', "\"\"")
            .replace("#(", "#(#)(")
            .replace('\n', "#(lf)")
            .replace('\t', "#(tab)");
        self.load(&format!("Value.NativeQuery({}, \"{text}\")", self.source()))
    }

    /// Runs a statement that answers no rows.
    fn run(&self, statement: &str) {
        if let Err(e) = self.sql(statement)
            && !e.to_string().contains("returned no rows")
        {
            panic!("{}: {statement}: {e}", self.flavor.product());
        }
    }
}

/// Runs the statements of the file `BICRAFT_HIVE_TEST_SQL`, one a line: the star schema that
/// `crates/engine/src/direct_query_live_tests.rs` writes for its visuals.
#[test]
fn statements_of_a_file() {
    let Ok(path) = std::env::var("BICRAFT_HIVE_TEST_SQL") else {
        eprintln!("note: BICRAFT_HIVE_TEST_SQL is unset: skipped");
        return;
    };
    let text = std::fs::read_to_string(path).unwrap();
    for srv in servers() {
        for line in text.split(";\n").filter(|l| !l.trim().is_empty()) {
            srv.run(line);
        }
    }
}

/// G1307: random queries over difficult tables give, folded, what they give over the rows imported.
#[test]
fn folded_queries_are_those_of_the_rows_imported() {
    for srv in servers() {
        // (the statements are the same over both transports)
        if srv.http {
            continue;
        }
        folding::check(&folding::Server {
            dialect: match srv.flavor {
                Flavor::Spark => folding::Dialect::Spark,
                Flavor::Impala => folding::Dialect::Impala,
                _ => folding::Dialect::Hive,
            },
            options: srv.options(),
            source: srv.source(),
            table: &|t| srv.steps(t, "Table"),
            name: &|t| format!("default.{t}"),
            run: &|statement| srv.run(statement),
        });
    }
}

/// G1307: every type at its edges, a view beside tables, a large text, over each transport.
#[test]
fn every_type_is_read_as_the_server_shows_it() {
    for srv in servers() {
        let at = |what: &str| format!("bicraft_{what}_{}", if srv.http { "http" } else { "tcp" });
        let (table, view) = (at("types"), at("types_view"));
        srv.run(&format!("DROP VIEW IF EXISTS {view}"));
        srv.run(&format!("DROP TABLE IF EXISTS {table}"));
        let double = |x: &str| format!("CAST('{x}' AS double)");
        // (Spark keeps `char` for a table's column only)
        srv.run(&format!(
            "CREATE TABLE {table} (id int, ti tinyint, si smallint, big bigint, f float, d double, nan double, \
             wide decimal(38,0), small decimal(38,38), ok boolean, name string, padded char(5), vc varchar(9), \
             first_day date, last_day date, moment timestamp)"
        ));
        srv.run(&format!(
            "INSERT INTO {table} SELECT CAST(1 AS int), CAST(-128 AS tinyint), CAST(32767 AS smallint), \
             CAST('-9223372036854775808' AS bigint), CAST(1.5 AS float), {}, {}, \
             CAST('-99999999999999999999999999999999999999' AS decimal(38,0)), \
             CAST('0.00000000000000000000000000000000000001' AS decimal(38,38)), \
             true, 'é日本😀 \\'\"\\\\', CAST('ab' AS char(5)), CAST('v ' AS varchar(9)), \
             CAST('0001-01-01' AS date), CAST('9999-12-31' AS date), CAST('1850-02-28 23:59:59.999999' AS timestamp)",
            double("-1.5e300"),
            double("NaN"),
        ));
        srv.run(&format!(
            "INSERT INTO {table} SELECT CAST(2 AS int), NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, '', NULL, NULL, \
             NULL, NULL, NULL"
        ));
        srv.run(&format!("CREATE VIEW {view} AS SELECT id, name FROM {table}"));
        let t = srv
            .load(&srv.m(&table, "Table", "Table.Sort(T, {{\"id\", Order.Ascending}})"))
            .unwrap();
        assert_eq!(t.row_count(), 2);
        let first = |c: &str| t.column(c).unwrap().values[0].clone();
        let text = |s: &str| CellValue::Text(s.into());
        assert_eq!(first("ti"), CellValue::Int(-128));
        assert_eq!(first("si"), CellValue::Int(32767));
        assert_eq!(first("big"), CellValue::Int(i64::MIN));
        assert_eq!(first("f"), CellValue::Real(1.5));
        assert_eq!(first("d"), CellValue::Real(-1.5e300));
        assert!(matches!(first("nan"), CellValue::Real(x) if x.is_nan()));
        assert_eq!(first("wide"), CellValue::Real(-1e38));
        assert_eq!(first("small"), CellValue::Real(1e-38));
        assert_eq!(first("ok"), CellValue::Bool(true));
        assert_eq!(first("name"), text("é日本😀 '\"\\"));
        assert_eq!(first("padded"), text("ab   "));
        assert_eq!(first("vc"), text("v "));
        let said = srv
            .load(&srv.m(
                &table,
                "Table",
                "Table.FromRecords({[a = DateTime.ToText(T{[id=1]}[moment], \"yyyy-MM-dd HH:mm:ss.fff\"), \
                 b = Date.ToText(T{[id=1]}[first_day], \"yyyy-MM-dd\"), c = Date.ToText(T{[id=1]}[last_day], \"yyyy-MM-dd\")]})",
            ))
            .unwrap();
        for (c, v) in [
            ("a", "1850-02-28 23:59:59.999"),
            ("b", "0001-01-01"),
            ("c", "9999-12-31"),
        ] {
            assert_eq!(said.column(c).unwrap().values, [text(v)], "{c}");
        }
        for c in t.columns().iter().filter(|c| c.name != "id" && c.name != "name") {
            assert_eq!(c.values[1], CellValue::Null, "{}", c.name);
        }
        assert_eq!(t.column("name").unwrap().values[1], text(""));

        let v = srv.load(&srv.m(&view, "View", "T")).unwrap();
        assert_eq!(v.row_count(), 2);
        let listed = srv
            .load(&format!(
                "let Source = {}{} in Table.SelectRows(Table.RemoveColumns(Source, {{\"Data\"}}), \
                 each Text.EndsWith([Name], \"{table}\") or Text.EndsWith([Name], \"{view}\"))",
                srv.source(),
                if srv.flavor == Flavor::Impala {
                    "{[Name=\"default\",Kind=\"Schema\"]}[Data]"
                } else {
                    ""
                }
            ))
            .unwrap();
        let mut kinds: Vec<String> = (0..listed.row_count())
            .map(|i| {
                format!(
                    "{:?} {:?}",
                    listed.column("Name").unwrap().values[i],
                    listed.column("Kind").unwrap().values[i]
                )
            })
            .collect();
        kinds.sort();
        assert_eq!(
            kinds,
            [
                format!("{:?} {:?}", text(&table), text("Table")),
                format!("{:?} {:?}", text(&view), text("View"))
            ]
        );

        // what only a native query makes: the texts of the types M has none for
        if srv.flavor == Flavor::Spark {
            let t = srv
                .sql(
                    "SELECT array(1, null) AS a, map('k', 'é') AS m, named_struct('x', 1) AS s, X'00ff' AS b, \
                     interval '2' day AS days, interval '3' month AS months, \
                     timestamp_ntz'2020-01-01 00:00:00.123456' AS plain, cast(null as void) AS nothing, \
                     'a\nb' AS `odd ``name\"`",
                )
                .unwrap();
            let first = |c: &str| t.column(c).unwrap().values[0].clone();
            for (c, v) in [
                ("a", "[1,null]"),
                ("m", "{\"k\":\"é\"}"),
                ("s", "{\"x\":1}"),
                ("days", "2 00:00:00.000000000"),
                ("months", "0-3"),
                ("odd `name\"", "a\nb"),
            ] {
                assert_eq!(first(c), text(v), "{c}");
            }
            assert_eq!(t.left_out(), ["b"]);
            assert_eq!(first("nothing"), CellValue::Null);
            assert!(t.date_kind(5).is_some(), "{:?}", first("plain"));
        }
        srv.run(&format!("DROP VIEW {view}"));
        srv.run(&format!("DROP TABLE {table}"));

        // a large text, whole
        let long = srv
            .sql(&format!("SELECT repeat('é😀', {}) AS long", 100_000))
            .unwrap();
        assert_eq!(
            long.column("long").unwrap().values,
            [text(&"é😀".repeat(100_000))]
        );
    }
}

/// G1307: a million rows, every one of them, over each transport.
#[test]
fn a_million_rows_are_read() {
    for srv in servers() {
        // (each server's way to make rows from none)
        let digits = "(SELECT 0 AS d UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 \
                      UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9)";
        let started = Instant::now();
        let t = srv
            .sql(&format!(
                "SELECT n + 1 AS id, concat('name ', CAST(n % 1000 AS string)) AS name, \
                 CAST((n % 1000) / 8 AS decimal(18,4)) AS amount FROM \
                 (SELECT a.d + 10*b.d + 100*c.d + 1000*e.d + 10000*f.d + 100000*g.d AS n FROM {digits} a \
                 CROSS JOIN {digits} b CROSS JOIN {digits} c CROSS JOIN {digits} e CROSS JOIN {digits} f \
                 CROSS JOIN {digits} g) x"
            ))
            .unwrap();
        println!(
            "{} {}: a million rows in {:?}",
            srv.flavor.product(),
            if srv.http { "over HTTP" } else { "over TCP" },
            started.elapsed()
        );
        assert_eq!(t.row_count(), 1_000_000);
        let sum: i64 = t
            .column("id")
            .unwrap()
            .values
            .iter()
            .map(|v| match v {
                CellValue::Int(n) => *n,
                other => panic!("{other:?}"),
            })
            .sum();
        assert_eq!(sum, 500_000_500_000);
    }
}

/// The page `path` of the web server at `status`.
fn page(status: &str, path: &str) -> String {
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
    let mut a = agent.get(format!("{status}{path}")).call().unwrap();
    a.body_mut().read_to_string().unwrap()
}

/// How many statements the server runs: of Spark and Impala their status page says it, Hive a statement.
fn running(srv: &Real) -> usize {
    let status = || {
        let name = if srv.http {
            "TEST_HTTP_STATUS"
        } else {
            "TEST_STATUS"
        };
        std::env::var(srv.flavor.env_var(name)).unwrap()
    };
    match srv.flavor {
        Flavor::Spark => {
            let api = "/api/v1/applications";
            let apps = page(&status(), api);
            let id = apps.split("\"id\" : \"").nth(1).unwrap();
            let id = id.split('"').next().unwrap();
            let jobs = page(&status(), &format!("{api}/{id}/jobs?status=running"));
            jobs.matches("\"jobId\"").count()
        }
        Flavor::Impala => {
            let all = page(&status(), "/queries?json");
            // (those in flight come first, then those that ended)
            let on = all.split("\"completed_queries\"").next().unwrap();
            on.matches(MARK).count()
        }
        _ => {
            // (it does not say their text, nor itself)
            let on = srv.sql("SHOW PROCESSLIST").unwrap();
            let states = &on.column("State").unwrap().values;
            states
                .iter()
                .filter(|s| **s == CellValue::Text("RUNNING".into()))
                .count()
        }
    }
}

/// What the slow statement is known by.
const MARK: &str = "bicraft_slow";

/// A statement past its command timeout, and one whose user gives it up, end on the server too.
fn stops(srv: &Real) {
    let slow = match srv.flavor {
        Flavor::Spark => {
            "SELECT count(*) AS n FROM range(100000000) a CROSS JOIN range(100000000) b WHERE a.id % 7 < b.id % 5"
        }
        _ => {
            srv.run("DROP TABLE IF EXISTS bicraft_slow");
            srv.run("DROP TABLE IF EXISTS bicraft_ten");
            srv.run("CREATE TABLE bicraft_ten (v INT) STORED AS PARQUET");
            srv.run("INSERT INTO bicraft_ten VALUES (0), (1), (2), (3), (4), (5), (6), (7), (8), (9)");
            srv.run(
                "CREATE TABLE bicraft_slow STORED AS PARQUET AS SELECT a.v + b.v AS v FROM bicraft_ten a CROSS JOIN \
                 bicraft_ten b CROSS JOIN bicraft_ten c CROSS JOIN bicraft_ten d",
            );
            "SELECT count(*) AS n FROM bicraft_slow a CROSS JOIN bicraft_slow b CROSS JOIN bicraft_slow c \
             WHERE a.v * b.v < c.v"
        }
    };
    let m = format!("Value.NativeQuery({}, \"{slow}\")", srv.source());
    let ended = |how: &str| {
        let started = Instant::now();
        while running(srv) > 0 {
            assert!(
                started.elapsed() < Duration::from_secs(8),
                "{how}: the server still runs it"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    let short = Settings {
        command_timeout: Duration::from_secs(4),
        ..srv.settings.clone()
    };
    let e = load_m_with(&m, &srv.options_with(&srv.password, short))
        .unwrap_err()
        .to_string();
    assert!(e.contains("did not finish within 4 s"), "{e}");
    ended("past its time");

    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let raise = Arc::clone(&flag);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while running(srv) == 0 {
                std::thread::sleep(Duration::from_millis(100));
            }
            raise.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let _stop = bicraft_env::deadline::stop_with(vec![flag]);
        srv.load(&m).unwrap_err();
    });
    ended("given up");
    if srv.flavor != Flavor::Spark {
        srv.run("DROP TABLE bicraft_slow");
        srv.run("DROP TABLE bicraft_ten");
    }
}

/// G1307: a statement past its time is stopped, a wrong password, a certificate nobody signed, a table that
/// is not there and a statement with a mistake are said, over each transport.
#[test]
fn stops_and_refusals_are_told() {
    for srv in servers() {
        stops(&srv);
        let e = srv
            .load(&srv.m("bicraft_not_there", "Table", "T"))
            .unwrap_err()
            .to_string();
        println!("no table: {e}");
        let e = srv.sql("SELEC 1").unwrap_err().to_string();
        println!("a mistake: {e}");
        assert!(e.contains("error") && !e.contains("\n\tat "), "{e}");
        if srv.password.is_empty() {
            continue;
        }
        let m = format!("Value.NativeQuery({}, \"SELECT 1 AS a\")", srv.source());
        let wrong = "not-the-Passw0rd";
        let e = load_m_with(&m, &srv.options_with(wrong, srv.settings.clone()))
            .unwrap_err()
            .to_string();
        println!("a wrong password: {e}");
        assert!(e.contains("refused the sign-in") && !e.contains(wrong), "{e}");
        if srv.settings.encrypt {
            let unknown = Settings {
                extra_roots: Vec::new(),
                ..srv.settings.clone()
            };
            let e = load_m_with(&m, &srv.options_with(&srv.password, unknown))
                .unwrap_err()
                .to_string();
            println!("an unknown certificate: {e}");
            assert!(e.to_lowercase().contains("certificate"), "{e}");
        }
    }
}

/// G1307: texts filtered, grouped and joined at the source are those of the rows: of unlike cases, with spaces at their end,
/// of a `CHAR`, which a server fills with spaces, and, on Spark, under a collation that finds unlike texts equal.
#[test]
fn texts_are_compared_as_those_of_the_rows() {
    for srv in servers() {
        let what = format!("{:?}{}", srv.flavor, if srv.http { " over HTTP" } else { "" });
        let spark = srv.flavor == Flavor::Spark;
        let (loose, using) = if spark {
            (" COLLATE UNICODE_CI", "USING PARQUET")
        } else {
            ("", "STORED AS PARQUET")
        };
        srv.run("DROP TABLE IF EXISTS bicraft_texts");
        srv.run(&format!(
            "CREATE TABLE bicraft_texts (id INT, s STRING, v VARCHAR(6), c CHAR(6), d CHAR(3), k STRING{loose}) {using}"
        ));
        let texts = ["a", "A", "a ", "\u{e9}", "e", "", "it''s", "x%", "\u{1F600}"];
        let rows = texts.iter().enumerate().map(|(i, t)| {
            let (short, t) = (t.chars().take(1).collect::<String>(), t.replace("''", "\\'"));
            format!("({i}, '{t}', CAST('{t}' AS VARCHAR(6)), CAST('{t}' AS CHAR(6)), CAST('{short}' AS CHAR(3)), '{t}')")
        });
        let rows: Vec<String> = rows
            .chain(["(99, NULL, NULL, NULL, NULL, NULL)".to_string()])
            .collect();
        srv.run(&format!("INSERT INTO bicraft_texts VALUES {}", rows.join(", ")));
        let (mut wrong, mut folded) = (Vec::new(), Vec::new());
        for column in ["s", "v", "c", "d", "k"] {
            for step in [
                "Table.SelectRows(T, each [$] = \"a\")",
                "Table.SelectRows(T, each [$] = \"a     \")",
                "Table.SelectRows(T, each [$] <> \"a\")",
                "Table.SelectRows(T, each List.Contains({\"a\", \"\u{e9}\", \"it's\", \"a  \"}, [$]))",
                "Table.SelectRows(T, each [$] = \"\")",
                "Table.Group(T, {\"$\"}, {{\"n\", each Table.RowCount(_)}})",
                "Table.Group(T, {\"id\"}, {{\"n\", each List.Sum(Table.TransformRows(_, each \
                 if List.Contains({\"a\", \"x%\"}, [$]) then [id] else null))}})",
                "Table.Group(Table.ExpandTableColumn(Table.NestedJoin(T, {\"$\"}, Table.SelectRows(T, each [s] <> null), \
                 {\"s\"}, \"j\", JoinKind.LeftOuter), \"j\", {\"id\"}, {\"other\"}), {\"id\"}, {{\"n\", each List.Sum([other])}})",
            ] {
                let step = step.replace('$', column);
                let of = |buffer: &str| {
                    let t = srv.m("bicraft_texts", "Table", "T");
                    let m = format!("let T = {buffer}({t}) in {step}");
                    let sent = bicraft_data::m::folding::probe(&m, &srv.options()).map(|p| p.native);
                    let shown = match srv.load(&m) {
                        Ok(t) => {
                            let row = |r: usize| {
                                t.columns()
                                    .iter()
                                    .map(|c| format!("{:?}", c.values[r]))
                                    .collect::<Vec<_>>()
                            };
                            let mut rows: Vec<String> =
                                (0..t.row_count()).map(|r| row(r).join(" ")).collect();
                            rows.sort();
                            rows.join("\n")
                        }
                        Err(e) => e.to_string(),
                    };
                    (shown, sent.unwrap())
                };
                let ((source, sent), (rows, _)) = (of(""), of("Table.Buffer"));
                folded.extend(sent.is_some().then_some(column));
                if source != rows {
                    wrong.push(format!("{what}, {step}\n sent {sent:?}\n{source}\n rows\n{rows}"));
                }
            }
        }
        srv.run("DROP TABLE bicraft_texts");
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        let of = |c: &str| folded.iter().filter(|f| **f == c).count();
        println!(
            "{what}: {} of 8 steps sent of a string, {} of a char",
            of("s"),
            of("c")
        );
        assert!(of("s") == 8 && of("v") == 8, "{what}: {folded:?}");
        assert!(
            !spark || of("k") == 0,
            "a collated text compared at the source: {folded:?}"
        );
    }
}

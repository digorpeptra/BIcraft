//! The Spark, Impala and Hive LLAP connectors end to end against the scripted fake HiveServer2 server
//! (src/fake.rs): SASL `PLAIN` frames on TCP with and without TLS, bare messages (`NOSASL`),
//! Thrift over HTTP and HTTPS with basic authentication; sessions, asynchronous statements and
//! their polls, rows over several fetches, every mapped type, both navigation shapes, folding
//! into the SELECT sent, server errors and refused sign-ins as M errors. No real cluster is
//! involved.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, SourceOptions};
use bicraft_hive::fake::{self, Col, FakeServer, Mode, Reply, Script};
use bicraft_hive::types::id;
use bicraft_hive::{
    AZURE_HIVE_LLAP_FUNCTION, Credential, Flavor, HIVE_LLAP_FUNCTION, HiveConnector, IMPALA_FUNCTION,
    Password, SPARK_FUNCTION, Settings, pem_certificates,
};

#[path = "fake_hive/real_server.rs"]
mod real_server;

const USER: &str = "analyst";
const PASSWORD: &str = "Sp4rk-s3cret!";
const SALES: &str = "SELECT * FROM `shop`.`sales` LIMIT 0";

fn sales_columns() -> Vec<Col> {
    vec![
        Col::new("id", id::INT),
        Col::new("city", id::STRING),
        Col::decimal("amount", 10, 2),
        Col::new("day", id::DATE),
    ]
}

fn sales_rows(n: usize) -> Vec<Vec<Option<String>>> {
    (1..=n)
        .map(|i| {
            vec![
                Some(i.to_string()),
                if i == 2 { None } else { Some(format!("city {i}")) },
                Some(format!("{i}.50")),
                Some(format!("2026-01-{i:02}")),
            ]
        })
        .collect()
}

/// The fake's answers: the `sales` table (5 rows) and every type in one row and a null row.
fn answer(sql: &str) -> Reply {
    if sql == SALES {
        return Reply::Rows {
            columns: sales_columns(),
            rows: Vec::new(),
        };
    }
    // (the types of Spark as it writes them: one of its texts has a collation)
    if let Some(table) = sql.strip_prefix("DESCRIBE QUERY SELECT * FROM ") {
        let city = match table {
            "`shop`.`sales`" => "string",
            _ => "string collate UNICODE_CI",
        };
        let types = [
            ("id", "bigint"),
            ("city", city),
            ("amount", "double"),
            ("day", "date"),
        ];
        return Reply::Rows {
            columns: vec![
                Col::new("col_name", id::STRING),
                Col::new("data_type", id::STRING),
            ],
            rows: types
                .map(|(n, t)| vec![Some(n.to_string()), Some(t.to_string())])
                .to_vec(),
        };
    }
    if sql.contains("FROM `shop`.`sales`") {
        let mut rows = sales_rows(5);
        if sql.ends_with(" WHERE `id` >= 3") {
            rows.drain(..2);
        }
        return Reply::Rows {
            columns: sales_columns(),
            rows,
        };
    }
    if sql == "SELECT every_type" {
        let columns = vec![
            Col::new("b", id::BOOLEAN),
            Col::new("t", id::TINYINT),
            Col::new("s", id::SMALLINT),
            Col::new("i", id::INT),
            Col::new("g", id::BIGINT),
            Col::new("f", id::FLOAT),
            Col::new("d", id::DOUBLE),
            Col::decimal("m", 38, 4),
            Col::new("str", id::STRING),
            Col::new("vc", id::VARCHAR),
            Col::new("ch", id::CHAR),
            Col::new("dt", id::DATE),
            Col::new("ts", id::TIMESTAMP),
            Col::new("bin", id::BINARY),
            Col::new("nul", id::NULL),
            Col::array("arr"),
            Col::new("iv", id::INTERVAL_DAY_TIME),
        ];
        let t = |s: &str| Some(s.to_string());
        let full = vec![
            t("true"),
            t("-128"),
            t("-32768"),
            t("2147483647"),
            t("-9000000000"),
            t("1.5"),
            t("-0.25"),
            t("-12345.6789"),
            t("Zoë 😀"),
            t("v"),
            t("c  "),
            t("2026-12-13"),
            t("2026-12-13 07:08:09.123456789"),
            t("00ff10"),
            None,
            t("[1,2]"),
            t("1 02:03:04.000000000"),
        ];
        return Reply::Rows {
            columns,
            rows: vec![full, vec![None; 17]],
        };
    }
    if sql == "SELECT broken" {
        return Reply::error(10001, "42S02", "Table not found: nope");
    }
    if sql == "SELECT later" {
        return Reply::FailLater(
            "Error while compiling statement: FAILED\n\n\tat org.example.Operation.run(Operation.scala:43)\n\t\
             at java.base/java.lang.Thread.run(Thread.java:1583)\nCaused by: org.example.ParseException"
                .into(),
        );
    }
    if sql == "SELECT garbage" {
        return Reply::Raw(vec![0x80, 0x01, 0x00, 0x02, 0x7F, 0xFF, 0xFF, 0xFF]);
    }
    Reply::error(40000, "42000", &format!("the fake cannot run `{sql}`"))
}

fn tables() -> [(&'static str, &'static str, &'static str); 4] {
    [
        ("default", "notes", "TABLE"),
        ("shop", "sales", "TABLE"),
        ("shop", "recent", "VIEW"),
        ("stock", "items", "TABLE"),
    ]
}

fn start(mode: Mode, tls: bool) -> FakeServer {
    let mut script = Script::new(mode, USER, PASSWORD, Arc::new(answer)).tables(&tables());
    script.tls = tls;
    script.polls = 2;
    fake::start(script).unwrap()
}

fn settings(tls: bool) -> Settings {
    Settings {
        encrypt: tls,
        extra_roots: pem_certificates(fake::CA_PEM).unwrap(),
        ..Settings::default()
    }
}

fn credential(user: &str, password: &str) -> Option<Credential> {
    Some(Credential {
        user: user.into(),
        password: Password::new(password),
    })
}

fn connector(flavor: Flavor, tls: bool, cred: Option<Credential>) -> Arc<HiveConnector> {
    Arc::new(HiveConnector::new(
        flavor,
        Arc::new(move |_| Ok(cred.clone())),
        settings(tls),
    ))
}

fn spark(srv: &FakeServer, tls: bool, protocol: f64, options: Vec<(&str, Arg)>) -> Box<dyn Source> {
    let c = connector(Flavor::Spark, tls, credential(USER, PASSWORD));
    let opts = Arg::Record(options.into_iter().map(|(n, v)| (n.to_string(), v)).collect());
    c.open(
        SPARK_FUNCTION,
        &[Arg::Text(srv.server()), Arg::Number(protocol), opts],
    )
    .unwrap()
}

fn table(path: &[&str]) -> RemoteQuery {
    RemoteQuery {
        table: path.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }
}

fn native(
    s: &mut Box<dyn Source>,
    sql: &str,
) -> Result<bicraft_data::connect::RemoteRows, bicraft_data::connect::ConnectError> {
    let q = bicraft_data::connect::NativeQuery {
        query: sql.into(),
        parameters: Arg::Null,
        fold: false,
    };
    let mut t = s.native_query(&[], &q)?.ok_or_else(|| {
        bicraft_data::connect::ConnectError::new(ConnectErrorKind::Unsupported, "no native query")
    })?;
    t.fetch(&RemoteQuery::default(), 1000)
}

/// The rows of `shop.sales` read through `s`, checked against the fake's.
fn check_sales(rows: &bicraft_data::connect::RemoteRows) {
    assert_eq!(
        rows.columns
            .iter()
            .map(|c| (c.name.as_str(), c.ty))
            .collect::<Vec<_>>(),
        [
            ("id", RemoteType::Int32),
            ("city", RemoteType::Text),
            ("amount", RemoteType::Decimal),
            ("day", RemoteType::Date)
        ]
    );
    assert_eq!(rows.rows.len(), 5);
    assert_eq!(
        rows.rows[1],
        [
            RemoteValue::Int(2),
            RemoteValue::Null,
            RemoteValue::Decimal("2.50".into()),
            RemoteValue::Date {
                year: 2026,
                month: 1,
                day: 2
            }
        ]
    );
}

#[test]
fn spark_standard_signs_in_over_sasl_with_tls_and_fetches_in_batches() {
    let srv = start(Mode::Sasl, true);
    let mut s = spark(&srv, true, 0.0, vec![("BatchSize", Arg::Number(2.0))]);
    let list = s.list(&[]).unwrap();
    let names: Vec<_> = list
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.fields.clone()))
        .collect();
    assert_eq!(names.len(), 4);
    assert_eq!(
        names[1],
        (
            "shop.sales",
            "Table",
            vec![
                ("Schema".to_string(), "shop".to_string()),
                ("Item".to_string(), "sales".to_string())
            ]
        )
    );
    assert_eq!(names[2].1, "View");
    let rows = s.fetch(&table(&["shop.sales"]), 1000).unwrap();
    check_sales(&rows);
    let seen = srv.seen();
    assert_eq!(seen.logins, [USER]);
    assert_eq!(seen.users, [USER]);
    assert!(
        seen.configuration.contains(&(
            "set:hiveconf:hive.resultset.use.unique.column.names".into(),
            "false".into()
        )),
        "{:?}",
        seen.configuration
    );
    assert_eq!(seen.statements[0], SALES);
    assert_eq!(
        seen.statements[1..],
        [
            "DESCRIBE QUERY SELECT * FROM `shop`.`sales`",
            "SELECT `id`, `city`, `amount`, `day` FROM `shop`.`sales`"
        ]
    );
    // 5 rows in batches of 2: 2, 2, 1, then the empty one that ends the read
    assert_eq!(
        seen.fetches.iter().rev().take(4).copied().collect::<Vec<_>>(),
        [2, 2, 2, 2]
    );
    assert!(
        seen.polls >= 4,
        "two RUNNING answers per statement: {}",
        seen.polls
    );
    assert!(seen.closed_operations >= 3);
    drop(s);
    assert_eq!(srv.seen().closed_sessions, 1);
}

#[test]
fn every_type_maps_to_its_m_type_with_nulls() {
    let srv = start(Mode::Sasl, false);
    let mut s = spark(&srv, false, 0.0, vec![]);
    let r = native(&mut s, "SELECT every_type").unwrap();
    let types: Vec<RemoteType> = r.columns.iter().map(|c| c.ty).collect();
    use RemoteType::*;
    assert_eq!(
        types,
        [
            Logical, Int8, Int16, Int32, Int64, Single, Double, Decimal, Text, Text, Text, Date, DateTime,
            Binary, Any, Text, Text
        ]
    );
    let comparable: Vec<bool> = r.columns.iter().map(|c| c.comparable).collect();
    assert_eq!(
        comparable,
        [
            true, true, true, true, true, false, true, true, true, true, false, true, false, false, false,
            false, false
        ]
    );
    assert_eq!(
        r.rows[0],
        [
            RemoteValue::Logical(true),
            RemoteValue::Int(-128),
            RemoteValue::Int(-32768),
            RemoteValue::Int(2147483647),
            RemoteValue::Int(-9000000000),
            RemoteValue::Double(1.5),
            RemoteValue::Double(-0.25),
            RemoteValue::Decimal("-12345.6789".into()),
            RemoteValue::Text("Zoë 😀".into()),
            RemoteValue::Text("v".into()),
            RemoteValue::Text("c  ".into()),
            RemoteValue::Date {
                year: 2026,
                month: 12,
                day: 13
            },
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 13,
                millis: 25_689_123
            }
            .finer(4567),
            RemoteValue::Binary(vec![0x00, 0xFF, 0x10]),
            RemoteValue::Null,
            RemoteValue::Text("[1,2]".into()),
            RemoteValue::Text("1 02:03:04.000000000".into()),
        ]
    );
    assert!(r.rows[1].iter().all(|v| *v == RemoteValue::Null));
}

#[test]
fn impala_anonymous_uses_bare_messages_and_navigates_databases() {
    let srv = start(Mode::NoSasl, true);
    let c = connector(Flavor::Impala, true, None);
    let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
    let dbs: Vec<_> = s
        .list(&[])
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.kind, e.leaf))
        .collect();
    assert_eq!(
        dbs,
        [
            ("default".into(), "Schema".into(), false),
            ("shop".into(), "Schema".into(), false),
            ("stock".into(), "Schema".into(), false)
        ]
    );
    let shop: Vec<_> = s
        .list(&["shop".into()])
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.kind))
        .collect();
    assert_eq!(
        shop,
        [("sales".into(), "Table".into()), ("recent".into(), "View".into())]
    );
    check_sales(&s.fetch(&table(&["shop", "sales"]), 1000).unwrap());
    let seen = srv.seen();
    assert!(seen.logins.is_empty(), "no SASL sign-in");
    assert_eq!(seen.users, [""]);
    assert!(seen.configuration.is_empty());
    assert_eq!(seen.table_patterns, ["shop"]);
    // a missing table names itself
    let e = s.fetch(&table(&["shop", "nope"]), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("shop.nope"), "{}", e.message);
}

#[test]
fn impala_with_a_password_signs_in_over_sasl() {
    let srv = start(Mode::Sasl, true);
    let c = connector(Flavor::Impala, true, credential(USER, PASSWORD));
    let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
    check_sales(&s.fetch(&table(&["shop", "sales"]), 1000).unwrap());
    assert_eq!(srv.seen().logins, [USER]);
}

/// Impala joins no `NaN` with another, nor `-0.0` with `0.0`, which are one key for the evaluator.
#[test]
fn impala_joins_no_doubles() {
    let srv = start(Mode::NoSasl, true);
    let source = |flavor, function, args: &[Arg]| connector(flavor, true, None).open(function, args).unwrap();
    let server = Arg::Text(srv.server());
    let impala = source(Flavor::Impala, IMPALA_FUNCTION, std::slice::from_ref(&server));
    assert!(!impala.joins_types(RemoteType::Double, RemoteType::Int64));
    assert!(impala.joins_types(RemoteType::Int64, RemoteType::Int64));
    let spark = source(Flavor::Spark, SPARK_FUNCTION, &[server, Arg::Number(0.0)]);
    assert!(spark.joins_types(RemoteType::Double, RemoteType::Double));
}

/// Impala says nothing of a password it does not take.
#[test]
fn a_server_that_hangs_up_on_a_password_refused_it() {
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer));
    script.silent = true;
    let srv = fake::start(script).unwrap();
    let c = connector(Flavor::Impala, true, credential(USER, "another"));
    let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
}

/// Impala sends a long answer in several frames.
#[test]
fn an_answer_in_several_frames_is_read_whole() {
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer)).tables(&tables());
    script.frame = 7;
    let srv = fake::start(script).unwrap();
    let c = connector(Flavor::Impala, true, credential(USER, PASSWORD));
    let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
    check_sales(&s.fetch(&table(&["shop", "sales"]), 1000).unwrap());
}

/// Impala goes on with the statement of a connection that is gone: its session is closed first, when the time is
/// over, in the middle of an answer or between two, and when the user gives up.
#[test]
fn a_session_the_server_would_keep_is_closed_before_its_connection() {
    for (held, stopped) in [(0, false), (400, false), (0, true), (400, true)] {
        let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer));
        script.polls = u32::MAX;
        script.held = Duration::from_millis(held);
        let srv = fake::start(script).unwrap();
        let c = HiveConnector::new(
            Flavor::Impala,
            Arc::new(|_| Ok(credential(USER, PASSWORD))),
            Settings {
                command_timeout: Duration::from_millis(if stopped { 60_000 } else { 1_100 }),
                ..settings(true)
            },
        );
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::scope(|scope| {
            if stopped {
                scope.spawn(|| {
                    while srv.seen().polls == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    flag.store(true, std::sync::atomic::Ordering::Relaxed);
                });
            }
            let _stop = bicraft_env::deadline::stop_with(vec![Arc::clone(&flag)]);
            let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
            native(&mut s, "SELECT every_type").unwrap_err();
        });
        assert_eq!(
            srv.seen().closed_sessions,
            1,
            "held {held} ms, stopped: {stopped}"
        );
    }
}

#[test]
fn spark_http_sends_each_message_with_basic_authentication() {
    for tls in [false, true] {
        let srv = start(Mode::Http, tls);
        let mut s = spark(
            &srv,
            tls,
            2.0,
            vec![("HierarchicalNavigation", Arg::Logical(true))],
        );
        let dbs = s.list(&[]).unwrap();
        assert_eq!(dbs.len(), 3, "tls {tls}");
        check_sales(&s.fetch(&table(&["shop", "sales"]), 1000).unwrap());
        let seen = srv.seen();
        assert_eq!(seen.refused, 0, "tls {tls}");
        assert_eq!(seen.logins, [USER], "tls {tls}");
        assert_eq!(seen.statements.len(), 3, "tls {tls}");
    }
}

#[test]
fn a_query_loads_through_the_evaluator() {
    let srv = start(Mode::Sasl, false);
    let c = connector(Flavor::Spark, false, credential(USER, PASSWORD));
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c);
    let opts = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = format!(
        "let\n    Source = ApacheSpark.Tables(\"{}\", 0),\n    sales = Source{{[Schema=\"shop\",Item=\"sales\"]}}[Data],\n    \
         kept = Table.SelectRows(sales, each [id] >= 3)\nin\n    kept",
        srv.server()
    );
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(
        t.column("id").unwrap().values,
        [CellValue::Int(3), CellValue::Int(4), CellValue::Int(5)]
    );
    let seen = srv.seen();
    assert!(
        seen.statements
            .iter()
            .any(|q| q.ends_with("FROM `shop`.`sales` WHERE `id` >= 3")),
        "{:?}",
        seen.statements
    );
}

/// `ApacheHiveLLAP.Database(server, database, transport)` on each transport and
/// `AzureHiveLLAP.Database(server, database)` over HTTP list the call's database only, read its
/// tables, and open their session in it.
#[test]
fn hive_llap_lists_its_database_on_each_transport() {
    let cases = [
        (Flavor::HiveLlap, Mode::Sasl, Some(1.0)),
        (Flavor::HiveLlap, Mode::Http, Some(2.0)),
        (Flavor::AzureHiveLlap, Mode::Http, None),
    ];
    for (flavor, mode, transport) in cases {
        let srv = start(mode, true);
        let c = connector(flavor, true, credential(USER, PASSWORD));
        let mut args = vec![Arg::Text(srv.server()), Arg::Text("shop".into())];
        args.extend(transport.map(Arg::Number));
        let mut s = c.open(flavor.function(), &args).unwrap();
        let listed: Vec<_> = s
            .list(&[])
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.kind, e.leaf))
            .collect();
        assert_eq!(
            listed,
            [
                ("sales".into(), "Table".into(), true),
                ("recent".into(), "View".into(), true)
            ],
            "{flavor:?}"
        );
        check_sales(&s.fetch(&table(&["sales"]), 1000).unwrap());
        // a table of another database is not under this one
        let e = s.fetch(&table(&["items"]), 10).unwrap_err();
        assert!(e.message.contains("shop.items"), "{}", e.message);
        let seen = srv.seen();
        assert_eq!(seen.logins, [USER], "{flavor:?}");
        assert_eq!(seen.table_patterns, ["shop"], "{flavor:?}");
        for kv in [
            ("use:database", "shop"),
            ("set:hiveconf:hive.resultset.use.unique.column.names", "false"),
        ] {
            assert!(
                seen.configuration.contains(&(kv.0.into(), kv.1.into())),
                "{flavor:?}: {:?}",
                seen.configuration
            );
        }
    }
    assert_eq!(Flavor::HiveLlap.function(), HIVE_LLAP_FUNCTION);
    assert_eq!(Flavor::AzureHiveLlap.function(), AZURE_HIVE_LLAP_FUNCTION);
    // the transports are the values Desktop's parameter type allows (Power BI Desktop
    // 2.160.1233.0, data/tests/desktop/shared_constants.json); any other number is refused
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../data/tests/desktop/shared_constants.json")).unwrap();
    let allowed: Vec<f64> = doc["allowed_values"]["ApacheHiveLLAP.Database thriftTransport"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_f64)
        .collect();
    let tried: Vec<f64> = cases.iter().filter_map(|c| c.2).collect();
    assert_eq!(tried, allowed);
    let c = connector(Flavor::HiveLlap, true, credential(USER, PASSWORD));
    for transport in [0.0, 3.0] {
        let args = [
            Arg::Text("localhost:1".into()),
            Arg::Text("shop".into()),
            Arg::Number(transport),
        ];
        let e = c.open(HIVE_LLAP_FUNCTION, &args).err().unwrap();
        assert!(
            e.to_string().contains("HiveProtocol.Standard (1)"),
            "{transport}: {e}"
        );
    }
}

/// A server that sends its answer one byte at a time, each well within the read timeout, is
/// stopped by the statement's command timeout instead of holding the query.
#[test]
fn a_slow_drip_answer_stops_at_the_command_timeout() {
    let srv = start(Mode::Sasl, true);
    let port = bicraft_data::wire::fake::drip_proxy(srv.port, 16 << 10, Duration::from_millis(20)).unwrap();
    let c = HiveConnector::new(
        Flavor::Spark,
        Arc::new(|_| Ok(credential(USER, PASSWORD))),
        Settings {
            command_timeout: Duration::from_secs(1),
            ..settings(true)
        },
    );
    let mut s = c
        .open(
            SPARK_FUNCTION,
            &[
                Arg::Text(format!("127.0.0.1:{port}")),
                Arg::Number(0.0),
                Arg::Record(vec![]),
            ],
        )
        .unwrap();
    let padded = format!("SELECT * FROM `shop`.`sales` /* {} */", "x".repeat(32 << 10));
    let e = native(&mut s, &padded).unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

/// A server that holds its status answers back, as real ones do, leaves the time of a statement to pass in the
/// middle of one: that is said, and the statement cancelled, or its connection closed over TCP.
#[test]
fn a_statement_past_its_time_is_said_and_stopped_while_the_server_holds_its_answer() {
    for mode in [Mode::Sasl, Mode::Http] {
        let mut script = Script::new(mode, USER, PASSWORD, Arc::new(answer));
        script.polls = u32::MAX;
        script.held = Duration::from_secs(3);
        let srv = fake::start(script).unwrap();
        let c = HiveConnector::new(
            Flavor::Spark,
            Arc::new(|_| Ok(credential(USER, PASSWORD))),
            Settings {
                command_timeout: Duration::from_secs(1),
                ..settings(true)
            },
        );
        let protocol = if mode == Mode::Http { 2.0 } else { 0.0 };
        let mut s = c
            .open(SPARK_FUNCTION, &[Arg::Text(srv.server()), Arg::Number(protocol)])
            .unwrap();
        let e = native(&mut s, "SELECT every_type").unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{mode:?}: {e:?}");
        assert!(e.message.contains("did not finish within 1 s"), "{mode:?}: {e:?}");
        drop(s);
        let seen = srv.seen();
        if mode == Mode::Http {
            assert_eq!(
                (seen.canceled_operations, seen.closed_sessions),
                (1, 1),
                "{seen:?}"
            );
        }
    }
}

/// Hive answers the names a statement gives in lower case: the columns have those of the query all the same.
#[test]
fn names_a_server_answers_in_lower_case_are_the_query_s() {
    let group =
        "SELECT `id`, COUNT(*) AS `Rows Of Id`, SUM(`amount`) AS `Total` FROM `shop`.`sales` GROUP BY `id`";
    let answer = move |sql: &str| {
        if sql != group {
            return answer(sql);
        }
        Reply::rows(
            &[
                Col::new("id", id::INT),
                Col::new("Rows Of Id", id::BIGINT),
                Col::decimal("Total", 38, 2),
            ],
            &[&[Some("3"), Some("2"), Some("7.50")]],
        )
    };
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer)).tables(&tables());
    script.tls = false;
    script.lower_names = true;
    let srv = fake::start(script).unwrap();
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(connector(Flavor::Spark, false, credential(USER, PASSWORD)));
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = format!(
        "Table.Group(ApacheSpark.Tables(\"{}\", 0){{[Schema=\"shop\",Item=\"sales\"]}}[Data], {{\"id\"}}, \
         {{{{\"Rows Of Id\", each Table.RowCount(_), Int64.Type}}, {{\"Total\", each List.Sum([amount]), type number}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options).unwrap();
    assert_eq!(srv.seen().statements.last().map(String::as_str), Some(group));
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "Rows Of Id", "Total"]);
    assert_eq!(t.columns()[2].values, [CellValue::Real(7.5)]);
}

/// A server without a table: a key matches no row, rather than a column being missing.
#[test]
fn a_server_without_tables_has_no_row_for_a_key() {
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer));
    script.tls = false;
    let srv = fake::start(script).unwrap();
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(connector(Flavor::Spark, false, credential(USER, PASSWORD)));
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = format!(
        "ApacheSpark.Tables(\"{}\", 0){{[Schema=\"shop\",Item=\"sales\"]}}[Data]",
        srv.server()
    );
    let e = load_m_with(&m, &options).unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}

#[test]
fn server_errors_become_data_source_errors() {
    let srv = start(Mode::Sasl, false);
    let mut s = spark(&srv, false, 0.0, vec![]);
    let e = native(&mut s, "SELECT broken").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert_eq!(e.message, "Spark: error 10001 (42S02): Table not found: nope");
    let e = native(&mut s, "SELECT later").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    // (without the stack of the server's program)
    assert!(
        e.message.ends_with("Error while compiling statement: FAILED"),
        "{}",
        e.message
    );
    let e = native(&mut s, "SELECT garbage").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network);
    // more rows than allowed
    let e = s.fetch(&table(&["shop.sales"]), 3).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    // an old server is refused before any statement
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer));
    script.tls = false;
    script.protocol = 4;
    let old = fake::start(script).unwrap();
    let mut s = spark(&old, false, 0.0, vec![]);
    let e = native(&mut s, "SELECT every_type").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("V5"), "{}", e.message);
}

#[test]
fn wrong_passwords_are_refused_on_every_transport() {
    for (mode, protocol) in [(Mode::Sasl, 0.0), (Mode::Http, 2.0)] {
        let srv = start(mode, false);
        let c = connector(Flavor::Spark, false, credential(USER, "wrong"));
        let mut s = c
            .open(SPARK_FUNCTION, &[Arg::Text(srv.server()), Arg::Number(protocol)])
            .unwrap();
        let e = s.list(&[]).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{mode:?}: {}", e.message);
        assert!(!e.message.contains("wrong"), "{}", e.message);
        assert_eq!(srv.seen().refused, 1, "{mode:?}");
    }
    // Spark has no anonymous access
    let srv = start(Mode::Sasl, false);
    let c = connector(Flavor::Spark, false, None);
    let mut s = c
        .open(SPARK_FUNCTION, &[Arg::Text(srv.server()), Arg::Number(0.0)])
        .unwrap();
    assert_eq!(s.list(&[]).unwrap_err().kind, ConnectErrorKind::Credentials);
    // a certificate from an unknown CA is refused unless trusted
    let srv = start(Mode::Sasl, true);
    let c = Arc::new(HiveConnector::new(
        Flavor::Spark,
        Arc::new(|_| Ok(credential(USER, PASSWORD))),
        Settings::default(),
    ));
    let mut s = c
        .open(SPARK_FUNCTION, &[Arg::Text(srv.server()), Arg::Number(0.0)])
        .unwrap();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network);
    assert!(e.message.contains("BICRAFT_SPARK_CA_FILE"), "{}", e.message);
}

/// What Power BI Desktop 2.160.1233.0 wrote and showed for each connector against BIcraft's fake
/// servers (data/tests/desktop/connector_navigator.json, docs/formats/desktop-connectors.md).
fn recorded(connector: &str) -> serde_json::Value {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../../data/tests/desktop/connector_navigator.json")).unwrap();
    all["connectors"][connector].clone()
}

/// The catalogue of the recordings: `default.sales`, the view `default.v_sales`, `ops.events`.
fn desktop_fake(mode: Mode) -> FakeServer {
    let answer = |sql: &str| {
        if sql.contains("`default`.`sales`") || sql.contains("`default`.`v_sales`") {
            let rows = if sql.ends_with("LIMIT 0") {
                Vec::new()
            } else {
                sales_rows(3)
            };
            return Reply::Rows {
                columns: sales_columns(),
                rows,
            };
        }
        Reply::error(40000, "42000", &format!("the fake cannot run `{sql}`"))
    };
    let mut script = Script::new(mode, USER, PASSWORD, Arc::new(answer)).tables(&[
        ("default", "sales", "TABLE"),
        ("default", "v_sales", "VIEW"),
        ("ops", "events", "TABLE"),
    ]);
    script.tls = false;
    fake::start(script).unwrap()
}

fn desktop_options(flavor: Flavor) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(connector(flavor, false, credential(USER, PASSWORD)));
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// BIcraft's Spark Navigator writes the query Desktop wrote for `default.sales`, names the items
/// as Desktop showed them (the table alone in `default`), and that query loads.
#[test]
fn spark_navigator_writes_what_desktop_wrote() {
    for (connector, mode, http) in [("spark", Mode::Sasl, false), ("spark_http", Mode::Http, true)] {
        let r = recorded(connector);
        let srv = desktop_fake(mode);
        let opts = desktop_options(Flavor::Spark);
        let (items, truncated) = bicraft_data::m::navigate::spark(&srv.server(), http, false, &opts).unwrap();
        assert!(!truncated);
        let mut got: Vec<(String, String)> = items.iter().map(|i| (i.name.clone(), i.kind.clone())).collect();
        let mut want: Vec<(String, String)> = serde_json::from_value(r["items"].clone()).unwrap();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{connector}");
        let m = r["m"]
            .as_str()
            .unwrap()
            .replace(r["server"].as_str().unwrap(), &srv.server());
        let sales = items.iter().find(|i| i.name == "sales").unwrap();
        assert_eq!(sales.m, m, "{connector}");
        let t = load_m_with(&m, &opts).unwrap();
        assert_eq!(t.row_count(), 3, "{connector}");
    }
}

/// With hierarchical navigation, BIcraft's Spark Navigator lists what Desktop drew in its folders
/// (one per database) and writes the query Desktop wrote for `default.sales`
/// (`HierarchicalNavigation=true`, the database as a `Schema`), and that query loads.
#[test]
fn hierarchical_spark_navigator_writes_what_desktop_wrote() {
    let r = recorded("spark_hierarchical");
    let srv = desktop_fake(Mode::Sasl);
    let opts = desktop_options(Flavor::Spark);
    let (items, truncated) = bicraft_data::m::navigate::spark(&srv.server(), false, true, &opts).unwrap();
    assert!(!truncated);
    let mut got: Vec<(String, String)> = items.iter().map(|i| (i.name.clone(), i.kind.clone())).collect();
    let folders: std::collections::BTreeMap<String, Vec<(String, String)>> =
        serde_json::from_value(r["folders"].clone()).unwrap();
    let mut want: Vec<(String, String)> = folders
        .iter()
        .flat_map(|(db, items)| items.iter().map(move |(n, k)| (format!("{db}.{n}"), k.clone())))
        .collect();
    got.sort();
    want.sort();
    assert_eq!(got, want);
    let m = r["m"]
        .as_str()
        .unwrap()
        .replace(r["server"].as_str().unwrap(), &srv.server());
    let sales = items.iter().find(|i| i.name == "default.sales").unwrap();
    assert_eq!(sales.m, m);
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(t.row_count(), 3);
}

/// BIcraft's Impala Navigator writes the query Desktop wrote for `default.sales` (its options
/// record of nulls, the database as a `Schema`), and that query loads.
#[test]
fn impala_navigator_writes_what_desktop_wrote() {
    let r = recorded("impala");
    let srv = desktop_fake(Mode::Sasl);
    let opts = desktop_options(Flavor::Impala);
    let (items, truncated) = bicraft_data::m::navigate::impala(&srv.server(), &opts).unwrap();
    assert!(!truncated);
    let m = r["m"]
        .as_str()
        .unwrap()
        .replace(r["server"].as_str().unwrap(), &srv.server());
    let sales = items.iter().find(|i| i.name == "default.sales").unwrap();
    assert_eq!(sales.m, m);
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(t.row_count(), 3);
}

/// An Impala query BIcraft wrote before its databases became `Schema`s still finds its database.
#[test]
fn an_impala_database_is_still_found_by_kind_database() {
    let srv = desktop_fake(Mode::Sasl);
    let m = format!(
        "let\n    Source = Impala.Database(\"{}\", [Implementation=\"2.0\"]),\n    \
         default_Database = Source{{[Name=\"default\",Kind=\"Database\"]}}[Data],\n    \
         sales_Table = default_Database{{[Name=\"sales\",Kind=\"Table\"]}}[Data]\nin\n    sales_Table",
        srv.server()
    );
    let t = load_m_with(&m, &desktop_options(Flavor::Impala)).unwrap();
    assert_eq!(t.row_count(), 3);
}

/// An ODBC connection string naming the Simba Spark driver with a host other than a Databricks
/// workspace's runs through the Spark connector: `Odbc.DataSource` is
/// `ApacheSpark.Tables(host:port, SparkProtocol.Standard)`'s flat navigation table, its tables
/// folded as the connector's own; `Odbc.Query` runs the statement at its root; a password in the
/// string is refused, never shown, and the HTTP transport (Databricks only) refused.
#[test]
fn odbc_connection_strings_of_the_spark_driver_run_through_the_connector() {
    let srv = start(Mode::Sasl, false);
    let c = connector(Flavor::Spark, false, credential(USER, PASSWORD));
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c);
    let opts = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs =
        format!("Driver={{Simba Spark ODBC Driver}};Host={host};Port={port};ThriftTransport=1;AuthMech=3");
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    sales = Source{{[Schema=\"shop\",Item=\"sales\"]}}[Data],\n    \
         kept = Table.SelectRows(sales, each [id] >= 3)\nin\n    kept"
    );
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(
        t.column("id").unwrap().values,
        [CellValue::Int(3), CellValue::Int(4), CellValue::Int(5)]
    );
    assert!(
        srv.seen()
            .statements
            .iter()
            .any(|q| q.ends_with("FROM `shop`.`sales` WHERE `id` >= 3")),
        "{:?}",
        srv.seen().statements
    );
    let t = load_m_with(
        &format!("Odbc.Query(\"{cs}\", \"SELECT * FROM `shop`.`sales`\")"),
        &opts,
    )
    .unwrap();
    assert_eq!(t.row_count(), 5);
    let before = srv.seen().statements.len();
    let e = load_m_with(&format!("Odbc.DataSource(\"{cs};UID=u;PWD=Hunter2\")"), &opts).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e = load_m_with(
        &format!("Odbc.DataSource(\"Driver={{Simba Spark ODBC Driver}};Host={host};ThriftTransport=2;HTTPPath=/cliservice\")"),
        &opts,
    )
    .unwrap_err();
    assert!(e.to_string().contains("Databricks"), "{e}");
    assert_eq!(srv.seen().statements.len(), before);
}

fn odbc_options(c: Arc<HiveConnector>) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c);
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// An ODBC connection string naming Cloudera's Impala driver runs through the Impala connector:
/// `Odbc.DataSource` is `Impala.Database(host:port)`'s tree of databases, Get data's listing names
/// each table `database.table`; `Odbc.Query` runs the statement at its root; a password in the
/// string is refused and never shown, the `Schema` keyword (a session default `Impala.Database`
/// does not take) and a missing host named.
#[test]
fn odbc_connection_strings_of_the_impala_driver_run_through_the_connector() {
    let srv = start(Mode::NoSasl, false);
    let opts = odbc_options(connector(Flavor::Impala, false, None));
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("Driver={{Cloudera ODBC Driver for Impala}};Host={host};Port={port};AuthMech=0");
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    shop = Source{{[Name=\"shop\",Kind=\"Schema\"]}}[Data],\n    \
         sales = shop{{[Name=\"sales\",Kind=\"Table\"]}}[Data],\n    \
         kept = Table.SelectRows(sales, each [id] >= 3)\nin\n    kept"
    );
    let t = load_m_with(&m, &opts).unwrap();
    assert_eq!(
        t.column("id").unwrap().values,
        [CellValue::Int(3), CellValue::Int(4), CellValue::Int(5)]
    );
    let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
    let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
        panic!("{target:?}");
    };
    let (items, _) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &opts).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        ["default.notes", "shop.sales", "shop.recent", "stock.items"]
    );
    assert_eq!(load_m_with(&items[1].m, &opts).unwrap().row_count(), 5);
    let t = load_m_with(
        &format!("Odbc.Query(\"{cs}\", \"SELECT * FROM `shop`.`sales`\")"),
        &opts,
    )
    .unwrap();
    assert_eq!(t.row_count(), 5);
    let before = srv.seen().statements.len();
    for (bad, says) in [
        (format!("{cs};UID=u;PWD=Hunter2"), "credential"),
        (format!("{cs};Schema=shop"), "`schema`"),
        (
            "Driver={Simba Impala ODBC Driver 64-bit};Port=21050".to_string(),
            "server (host=…)",
        ),
        // Kerberos (the first AuthMech wins, so a string of its own)
        (
            format!("Driver={{Cloudera ODBC Driver for Impala}};Host={host};AuthMech=1"),
            "AuthMech",
        ),
    ] {
        let e = load_m_with(&format!("Odbc.DataSource(\"{bad}\")"), &opts).unwrap_err();
        let e = e.to_string();
        assert!(e.contains(says) && !e.contains("Hunter2"), "{bad}: {e}");
    }
    assert_eq!(srv.seen().statements.len(), before);
}

/// An ODBC connection string naming Cloudera's Hive driver runs through the Hive LLAP connector on
/// both transports: `Odbc.DataSource` is `ApacheHiveLLAP.Database(host:port, schema, transport)`'s
/// tables of the database `Schema` names (the session opened in it), Get data lists them by
/// name; `Odbc.Query` runs the statement there; a client key password in the string is refused
/// and never shown, and the HTTP transport without its path named.
#[test]
fn odbc_connection_strings_of_the_hive_driver_run_through_the_connector() {
    for (mode, transport) in [(Mode::Sasl, 1), (Mode::Http, 2)] {
        let srv = start(mode, false);
        let opts = odbc_options(connector(Flavor::HiveLlap, false, credential(USER, PASSWORD)));
        let server = srv.server();
        let authority = server
            .trim_start_matches("http://")
            .trim_end_matches("/cliservice");
        let (host, port) = authority.rsplit_once(':').unwrap();
        let mut cs = format!(
            "Driver={{Cloudera ODBC Driver for Apache Hive}};Host={host};Port={port};Schema=shop;\
             HiveServerType=2;ThriftTransport={transport};AuthMech=3"
        );
        if transport == 2 {
            cs.push_str(";HTTPPath=cliservice");
        }
        let t = load_m_with(
            &format!("Odbc.DataSource(\"{cs}\"){{[Name=\"sales\",Kind=\"Table\"]}}[Data]"),
            &opts,
        )
        .unwrap();
        assert_eq!(t.row_count(), 5, "{mode:?}");
        let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
        let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
            panic!("{target:?}");
        };
        let (items, _) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &opts).unwrap();
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["sales", "recent"], "{mode:?}");
        let t = load_m_with(
            &format!("Odbc.Query(\"{cs}\", \"SELECT * FROM `shop`.`sales`\")"),
            &opts,
        )
        .unwrap();
        assert_eq!(t.row_count(), 5, "{mode:?}");
        let seen = srv.seen();
        assert_eq!(seen.logins.first().map(String::as_str), Some(USER), "{mode:?}");
        assert!(
            seen.configuration
                .contains(&("use:database".into(), "shop".into())),
            "{mode:?}: {:?}",
            seen.configuration
        );
        let before = seen.statements.len();
        let e = load_m_with(
            &format!("Odbc.DataSource(\"{cs};ClientPrivateKeyPassword={{Hunter2}}\")"),
            &opts,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("credential") && !e.contains("Hunter2"), "{e}");
        let e = load_m_with(
            &format!(
                "Odbc.DataSource(\"Driver={{Cloudera ODBC Driver for Apache Hive}};Host={host};ThriftTransport=2\")"
            ),
            &opts,
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("httppath=…"), "{e}");
        assert_eq!(srv.seen().statements.len(), before);
    }
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// Sources of one question, each with a connector of its own, ask the server for a table once between them.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = start(Mode::Sasl, false);
    told::a_question_describes_a_table_once(
        &|told, right| {
            let password = if right { PASSWORD } else { "not the password" };
            let c = Arc::try_unwrap(connector(Flavor::Spark, false, credential(USER, password)))
                .ok()
                .unwrap()
                .with_told(told);
            c.open(SPARK_FUNCTION, &[Arg::Text(srv.server()), Arg::Number(0.0)])
                .unwrap()
        },
        &["shop.sales"],
        &|| srv.seen().statements.len() + srv.seen().table_patterns.len(),
    );
}

/// Impala answers a fetch whose rows are not ready in time with none, and says that more come.
#[test]
fn a_fetch_without_rows_yet_is_not_the_end() {
    let mut script = Script::new(Mode::Sasl, USER, PASSWORD, Arc::new(answer)).tables(&tables());
    script.idle = true;
    let srv = fake::start(script).unwrap();
    let c = connector(Flavor::Impala, true, credential(USER, PASSWORD));
    let mut s = c.open(IMPALA_FUNCTION, &[Arg::Text(srv.server())]).unwrap();
    check_sales(&s.fetch(&table(&["shop", "sales"]), 1000).unwrap());
}

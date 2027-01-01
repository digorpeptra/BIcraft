//! The ClickHouse connector against the scripted fake HTTP server: sign-in, navigation, types,
//! folded statements, errors, and the bounds that stop an answer that never ends or arrives a
//! byte at a time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_clickhouse::fake::{self, FakeServer, Reply, Script};
use bicraft_clickhouse::{ClickHouseConnector, Credential, FUNCTION, Password, Settings};
use bicraft_data::SourceOptions;
use bicraft_data::connect::Connectors;
use bicraft_data::connect::{
    Arg, CmpOp, ConnectErrorKind, Connector, Literal, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};
use serde_json::{Value, json};

#[path = "fake_clickhouse/real_server.rs"]
mod real_server;

const USER: &str = "reader";
const PASSWORD: &str = "ch-s3cret";

fn answer(q: &str) -> Reply {
    if q == bicraft_clickhouse::sql::DATABASES {
        return Reply::rows(&[("name", "String")], &[vec![json!("shop")], vec![json!("web")]]);
    }
    if q.starts_with("SELECT name, engine FROM system.tables WHERE database = 'shop'") {
        return Reply::rows(
            &[("name", "String"), ("engine", "String")],
            &[
                vec![json!("orders"), json!("MergeTree")],
                vec![json!("recent"), json!("View")],
            ],
        );
    }
    let cols = [
        ("id", "UInt32"),
        ("name", "LowCardinality(Nullable(String))"),
        ("big", "UInt64"),
        ("amount", "Decimal(18, 4)"),
        ("day", "Date32"),
        ("at", "DateTime64(3, 'UTC')"),
        ("ok", "Bool"),
        ("f", "Nullable(Float64)"),
        ("tags", "Array(String)"),
    ];
    if q == "SELECT * FROM `shop`.`orders` LIMIT 0" {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT `id`, `name`, `big`") && q.contains("FROM `shop`.`orders`") {
        return Reply::rows(
            &cols,
            &[
                vec![
                    json!(1),
                    json!("a"),
                    json!("18446744073709551615"),
                    json!("12.3400"),
                    json!("1950-02-03"),
                    json!("2026-01-05 10:20:30.125"),
                    json!(true),
                    json!("nan"),
                    json!(["x", "y"]),
                ],
                vec![
                    json!(2),
                    Value::Null,
                    json!("0"),
                    json!("-0.5000"),
                    json!("2026-12-13"),
                    json!("1970-01-01 00:00:00.000"),
                    json!(false),
                    Value::Null,
                    json!([]),
                ],
            ],
        );
    }
    // the hostile tables' columns, without rows
    if q.ends_with(" LIMIT 0") && !q.contains("`missing`") {
        let ty = if q.contains("`wide`") { "String" } else { "UInt8" };
        return Reply::rows(&[("x", ty)], &[]);
    }
    if q.contains("`missing`") {
        return Reply::error(60, "UNKNOWN_TABLE", "Table shop.missing does not exist");
    }
    if q.contains("`broken`") {
        return Reply::Broken {
            columns: vec![("x".into(), "UInt8".into())],
            rows: vec![vec![json!(1)]],
            text: "Code: 395. DB::Exception: Value passed to 'throwIf' function is non-zero. (FUNCTION_THROW_IF_VALUE_IS_NON_ZERO)\n".into(),
        };
    }
    if q.contains("`endless`") {
        return Reply::Endless {
            columns: vec![("x".into(), "UInt8".into())],
            row: vec![json!(7)],
        };
    }
    if q.contains("`drip`") {
        return Reply::Drip {
            reply: Box::new(Reply::rows(&[("x", "UInt8")], &vec![vec![json!(1)]; 200])),
            gap: Duration::from_millis(20),
        };
    }
    if q.contains("`wide`") {
        return Reply::rows(&[("x", "String")], &vec![vec![json!("x".repeat(4096))]; 1000]);
    }
    Reply::error(62, "SYNTAX_ERROR", &format!("the fake cannot run `{q}`"))
}

fn server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

fn plain() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn connector(password: &str, settings: Settings) -> ClickHouseConnector {
    let password = password.to_string();
    ClickHouseConnector::new(
        Arc::new(move |_host: &str| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&password),
            })
        }),
        settings,
    )
}

fn open(c: &ClickHouseConnector, srv: &FakeServer, extra: Vec<Arg>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text("127.0.0.1".into()), Arg::Number(f64::from(srv.port()))];
    args.extend(extra);
    c.open(FUNCTION, &args).unwrap()
}

fn table(name: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec!["shop".into(), name.into()],
        ..Default::default()
    }
}

/// A comparison with a date outside ClickHouse's own, and a join of keys it has no common type
/// for, are left to the evaluator.
#[test]
fn what_clickhouse_does_not_compare_is_not_folded() {
    let srv = server();
    let source = open(&connector(PASSWORD, plain()), &srv, vec![]);
    let date = |year| Literal::Date {
        year,
        month: 1,
        day: 1,
    };
    let before = |value| Pred::Compare {
        column: "day".into(),
        op: CmpOp::Lt,
        value,
    };
    assert!(source.folds_filter(&before(date(1900))) && source.folds_filter(&before(date(2299))));
    assert!(!source.folds_filter(&before(date(1899))) && !source.folds_filter(&before(date(2300))));
    let list = Pred::In {
        column: "day".into(),
        values: vec![date(2020), date(1)],
    };
    assert!(!source.folds_filter(&Pred::And(vec![Pred::NotNull("day".into()), list])));
    use RemoteType::{Decimal, Double, Int32, Int64};
    for (a, b, joins) in [
        (Double, Double, true),
        (Double, Int32, true),
        (Int64, Decimal, true),
        (Double, Int64, false),
        (Decimal, Double, false),
    ] {
        assert_eq!(source.joins_types(a, b), joins, "{a:?} {b:?}");
        assert_eq!(source.joins_types(b, a), joins, "{b:?} {a:?}");
    }
}

#[test]
fn signs_in_navigates_and_reads_every_type() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    let mut root = open(&c, &srv, vec![]);
    let dbs = root.list(&[]).unwrap();
    assert_eq!(
        dbs.iter()
            .map(|e| (e.name.as_str(), e.kind.as_str()))
            .collect::<Vec<_>>(),
        [("shop", "Database"), ("web", "Database")]
    );
    let tables = root.list(&["shop".into()]).unwrap();
    assert_eq!(
        tables
            .iter()
            .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
            .collect::<Vec<_>>(),
        [("orders", "Table", true), ("recent", "View", true)]
    );
    let cols = root.columns(&["shop".into(), "orders".into()]).unwrap();
    let tys: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert_eq!(
        tys,
        [
            RemoteType::Int64,
            RemoteType::Text,
            RemoteType::Decimal,
            RemoteType::Decimal,
            RemoteType::Date,
            RemoteType::DateTime,
            RemoteType::Logical,
            RemoteType::Double,
            RemoteType::Text
        ]
    );
    let rows = root.fetch(&table("orders"), 10).unwrap();
    assert_eq!(rows.rows.len(), 2);
    let r0 = &rows.rows[0];
    assert_eq!(r0[0], RemoteValue::Int(1));
    assert_eq!(r0[2], RemoteValue::Decimal("18446744073709551615".into()));
    assert_eq!(r0[3], RemoteValue::Decimal("12.3400".into()));
    assert_eq!(
        r0[4],
        RemoteValue::Date {
            year: 1950,
            month: 2,
            day: 3
        }
    );
    assert_eq!(
        r0[5],
        RemoteValue::DateTime {
            year: 2026,
            month: 1,
            day: 5,
            millis: 37_230_125
        }
    );
    assert_eq!(r0[6], RemoteValue::Logical(true));
    assert!(matches!(r0[7], RemoteValue::Double(x) if x.is_nan()));
    assert_eq!(r0[8], RemoteValue::Text("[\"x\",\"y\"]".into()));
    assert_eq!(rows.rows[1][1], RemoteValue::Null);
    // more rows than asked for
    let e = root.fetch(&table("orders"), 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");

    let seen = srv.seen();
    assert!(
        seen.sign_ins.iter().all(|(u, ok)| u == USER && *ok),
        "{:?}",
        seen.sign_ins
    );
    for t in &seen.targets {
        for want in [
            "default_format=JSONCompactEachRowWithNamesAndTypes",
            "join_use_nulls=1",
            "prefer_column_name_to_alias=1",
        ] {
            assert!(t.contains(want), "{want} {t}");
        }
        assert!(!t.contains(PASSWORD));
    }
    assert!(
        seen.queries
            .iter()
            .any(|q| q.starts_with("SELECT `id`, `name`, `big`, `amount`"))
    );
}

#[test]
fn folds_filters_and_a_database_argument() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    let mut root = open(&c, &srv, vec![Arg::Text("shop".into())]);
    assert_eq!(root.list(&[]).unwrap().len(), 1);
    let q = RemoteQuery {
        filter: vec![Pred::Compare {
            column: "name".into(),
            op: CmpOp::Eq,
            value: Literal::Text("a".into()),
        }],
        limit: Some(5),
        ..table("orders")
    };
    let text = root.native(&q).unwrap().unwrap();
    assert!(
        text.ends_with("FROM `shop`.`orders` WHERE `name` = 'a' LIMIT 5"),
        "{text}"
    );
    root.fetch(&q, 10).unwrap();
    assert!(srv.seen().targets.iter().all(|t| t.contains("database=shop")));
}

#[test]
fn sign_in_and_sql_errors() {
    let srv = server();
    let wrong = connector("nope", plain());
    let e = open(&wrong, &srv, vec![]).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("516") && !e.message.contains("nope"), "{e}");

    let c = connector(PASSWORD, plain());
    let mut root = open(&c, &srv, vec![]);
    let e = root.columns(&["shop".into(), "missing".into()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("Code: 60"), "{e}");
    let e = root.fetch(&table("broken"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("395"), "{e}");
    // the default is HTTPS: the fake speaks plain HTTP, so nothing is sent in clear
    let tls = connector(PASSWORD, Settings::default());
    let before = srv.seen().queries.len();
    assert!(open(&tls, &srv, vec![]).list(&[]).is_err());
    assert_eq!(srv.seen().queries.len(), before);
}

#[test]
fn hostile_answers_are_bounded() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    // rows that never end stop at the row cap
    let started = Instant::now();
    let e = open(&c, &srv, vec![]).fetch(&table("endless"), 1000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert!(started.elapsed() < Duration::from_secs(10));
    // … and at the byte cap when no row cap is near
    let small = connector(
        PASSWORD,
        Settings {
            max_response_bytes: 64 << 10,
            ..plain()
        },
    );
    let e = open(&small, &srv, vec![])
        .fetch(&table("endless"), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    let e = open(&small, &srv, vec![])
        .fetch(&table("wide"), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    // an answer sent a byte at a time stops at the command timeout
    let slow = connector(
        PASSWORD,
        Settings {
            command_timeout: Duration::from_secs(1),
            ..plain()
        },
    );
    let started = Instant::now();
    let e = open(&slow, &srv, vec![]).fetch(&table("drip"), 1000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e}");
    assert!(e.message.contains("CommandTimeout"), "{e}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

/// An ODBC connection string naming ClickHouse's driver runs through the connector:
/// `Odbc.DataSource` is `ClickHouse.Database(host, port, database)` navigated to the database the
/// string names, its tables read as the connector's own; `Odbc.Query` is refused (the connector
/// runs no native statement), a password in the string refused and never shown, and a missing
/// port named.
#[test]
fn odbc_connection_strings_of_the_clickhouse_driver_run_through_the_connector() {
    let srv = server();
    let c = Arc::new(connector(PASSWORD, plain()));
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c);
    let o = bicraft_data::SourceOptions {
        connectors,
        ..bicraft_data::SourceOptions::default()
    };
    let load = |m: &str| bicraft_data::m::load_m_with(m, &o);
    let cs = format!(
        "Driver={{ClickHouse ODBC Driver (Unicode)}};Host=127.0.0.1;Port={};Database=shop;Timeout=30",
        srv.port()
    );
    let t = load(&format!(
        "Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})"
    ))
    .unwrap();
    let names = &t.column("Name").unwrap().values;
    assert_eq!(
        names,
        &[
            bicraft_data::CellValue::Text("orders".into()),
            bicraft_data::CellValue::Text("recent".into())
        ]
    );
    let t = load(&format!(
        "Odbc.DataSource(\"{cs}\"){{[Name=\"orders\",Kind=\"Table\"]}}[Data]"
    ))
    .unwrap();
    assert_eq!(t.row_count(), 2);
    assert!(srv.seen().targets.iter().all(|t| t.contains("database=shop")));
    let before = srv.seen().targets.len();
    let e = load(&format!("Odbc.Query(\"{cs}\", \"SELECT 1\")")).unwrap_err();
    assert!(e.to_string().contains("native SQL statement"), "{e}");
    let e = load(&format!("Odbc.DataSource(\"{cs};PWD=Hunter2\")")).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e =
        load("Odbc.DataSource(\"Driver={ClickHouse ODBC Driver (Unicode)};Host=127.0.0.1\")").unwrap_err();
    assert!(e.to_string().contains("port=…"), "{e}");
    assert_eq!(srv.seen().targets.len(), before);
}

/// A statement nobody waits for any more is stopped on its server, by its own id, asked again while the server does not
/// know it; one that ends by itself, or in error, is not.
#[test]
fn a_statement_given_up_is_stopped_at_the_server() {
    let kills = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let asked = Arc::clone(&kills);
    let slow = move |q: &str| {
        if q.starts_with("KILL QUERY") {
            // (the first comes before the statement has begun)
            let known = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0;
            let rows = known.then(|| vec![json!("waiting")]);
            return Reply::rows(&[("kill_status", "String")], &Vec::from_iter(rows));
        }
        if q.contains("'slow'") {
            std::thread::sleep(Duration::from_secs(3));
        }
        answer(q)
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(slow))).unwrap();
    let c = connector(PASSWORD, plain());
    let read = |q: &RemoteQuery| open(&c, &srv, vec![]).fetch(q, 10);
    assert!(read(&table("orders")).is_ok() && read(&table("broken")).is_err());
    assert_eq!(kills.load(std::sync::atomic::Ordering::SeqCst), 0);
    let q = RemoteQuery {
        filter: vec![Pred::Compare {
            column: "name".into(),
            op: CmpOp::Eq,
            value: Literal::Text("slow".into()),
        }],
        ..table("orders")
    };
    let (r, on) = bicraft_data::wire::fake::cancelled_after(Duration::from_millis(300), || read(&q));
    assert!(r.is_err() && on < Duration::from_secs(2), "{on:?} {r:?}");
    let seen = srv.seen();
    let at = seen.queries.iter().position(|q| q.contains("'slow'")).unwrap();
    let id = seen.targets[at]
        .split("query_id=")
        .nth(1)
        .and_then(|t| t.split('&').next());
    let kill = format!("KILL QUERY WHERE query_id = '{}' ASYNC", id.unwrap());
    assert_eq!(seen.queries[at + 1..], [kill.clone(), kill]);
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// Sources of one question, each with a connector of its own, ask the server for a table once between them.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = server();
    told::a_question_describes_a_table_once(
        &|told, right| {
            let password = if right { PASSWORD } else { "not the password" };
            open(&connector(password, plain()).with_told(told), &srv, vec![])
        },
        &["shop", "orders"],
        &|| srv.seen().queries.len(),
    );
}

/// An error in the middle of an answer is asked not to come as a row of it; a server too old to know that setting is
/// asked without it.
#[test]
fn an_error_is_never_asked_as_a_row() {
    const SETTING: &str = "http_write_exception_in_output_format";
    for unknown in [None, Some(SETTING)] {
        let mut script = Script::new(USER, PASSWORD, Arc::new(answer));
        script.unknown_setting = unknown;
        let srv = fake::start(script).unwrap();
        let mut s = open(&connector(PASSWORD, plain()), &srv, vec![]);
        s.fetch(&table("orders"), 1000).unwrap();
        s.fetch(&table("orders"), 1000).unwrap();
        let told = |t: &String| t.contains(&format!("&{SETTING}=0"));
        let targets = srv.seen().targets;
        match unknown {
            None => assert!(targets.iter().all(told), "{targets:?}"),
            // (told once)
            Some(_) => assert_eq!(targets.iter().filter(|t| told(t)).count(), 1, "{targets:?}"),
        }
    }
}

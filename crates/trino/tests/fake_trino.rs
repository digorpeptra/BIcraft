//! The Starburst connector against the scripted fake Trino coordinator: sign-in, `nextUri`
//! paging, navigation, types, folded statements, errors, and the bounds that stop pages that
//! never end, arrive a byte at a time or grow too large, each stopped query cancelled.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::SourceOptions;
use bicraft_data::connect::Connectors;
use bicraft_data::connect::{
    Arg, CmpOp, ConnectErrorKind, Connector, Literal, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};
use bicraft_trino::fake::{self, FakeServer, Reply, Script};
use bicraft_trino::{AAD_FUNCTION, Credential, FUNCTION, Password, Settings, StarburstConnector, Token};
use serde_json::{Value, json};

#[path = "fake_trino/real_server.rs"]
mod real_server;

const USER: &str = "reader";
const PASSWORD: &str = "sb-s3cret";

fn answer(q: &str) -> Reply {
    if q == bicraft_trino::sql::CATALOGS {
        return Reply::rows(
            &[("Catalog", "varchar(6)")],
            &[vec![json!("hive")], vec![json!("system")], vec![json!("tpch")]],
        );
    }
    if q.starts_with("SELECT schema_name FROM \"tpch\".\"information_schema\".\"schemata\"") {
        return Reply::rows(&[("schema_name", "varchar")], &[vec![json!("sf1")]]);
    }
    if q.starts_with("SELECT table_name, table_type FROM \"tpch\".\"information_schema\".\"tables\"")
        && q.contains("table_schema = 'sf1'")
    {
        return Reply::rows(
            &[("table_name", "varchar"), ("table_type", "varchar")],
            &[
                vec![json!("orders"), json!("BASE TABLE")],
                vec![json!("recent"), json!("VIEW")],
            ],
        );
    }
    let cols = [
        ("id", "integer"),
        ("name", "varchar(20)"),
        ("big", "bigint"),
        ("amount", "decimal(18,4)"),
        ("day", "date"),
        ("at", "timestamp(3)"),
        ("atz", "timestamp(3) with time zone"),
        ("ok", "boolean"),
        ("f", "double"),
        ("bin", "varbinary"),
        ("tags", "array(varchar)"),
        ("t", "time(3)"),
    ];
    if q.starts_with("SELECT column_name, data_type FROM \"tpch\".\"information_schema\".\"columns\"") {
        if q.contains("table_name = 'missing'") {
            return Reply::rows(&[("column_name", "varchar"), ("data_type", "varchar")], &[]);
        }
        let ty = if q.contains("table_name = 'wide'") {
            "varchar"
        } else {
            "integer"
        };
        let rows: Vec<Vec<Value>> = if q.contains("table_name = 'orders'") {
            cols.iter().map(|(n, t)| vec![json!(n), json!(t)]).collect()
        } else {
            vec![vec![json!("x"), json!(ty)]]
        };
        return Reply::rows(&[("column_name", "varchar"), ("data_type", "varchar")], &rows);
    }
    if q.starts_with("SELECT \"id\", \"name\", \"big\"") && q.contains("FROM \"tpch\".\"sf1\".\"orders\"") {
        let row = |i: i64| {
            vec![
                json!(i),
                if i == 2 { Value::Null } else { json!("a") },
                json!(9_223_372_036_854_775_807i64),
                json!("12.3400"),
                json!("1950-02-03"),
                json!("2026-01-05 10:20:30.125"),
                json!("2026-01-05 10:20:30.125 +01:00"),
                json!(true),
                json!("NaN"),
                json!("AAEC/w=="),
                json!(["x", "y"]),
                json!("23:59:58.999"),
            ]
        };
        return Reply::Rows {
            columns: cols.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect(),
            rows: (1..=5).map(row).collect(),
            per_page: 2,
        };
    }
    if q.contains("\"broken\"") {
        return Reply::error("DIVISION_BY_ZERO", "Division by zero");
    }
    if q.contains("\"endless\"") {
        return Reply::Endless {
            columns: vec![("x".into(), "integer".into())],
            row: vec![json!(7)],
        };
    }
    if q.contains("\"stalled\"") {
        return Reply::Stalled;
    }
    if q.contains("\"drip\"") {
        return Reply::Drip {
            reply: Box::new(Reply::rows(&[("x", "integer")], &vec![vec![json!(1)]; 200])),
            gap: Duration::from_millis(20),
        };
    }
    if q.contains("\"foreign\"") {
        return Reply::Foreign;
    }
    if q.contains("\"busy\"") {
        return Reply::Busy {
            times: 2,
            reply: Box::new(Reply::rows(&[("x", "integer")], &[vec![json!(4)]])),
        };
    }
    if q.contains("\"wide\"") {
        return Reply::Rows {
            columns: vec![("x".into(), "varchar".into())],
            rows: vec![vec![json!("x".repeat(4096))]; 1000],
            per_page: 1000,
        };
    }
    Reply::error("SYNTAX_ERROR", &format!("the fake cannot run `{q}`"))
}

fn server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

/// Plain HTTP to the fake, the password sent anyway (tests only).
fn plain() -> Settings {
    Settings {
        encrypt: false,
        password_over_http: true,
        ..Settings::default()
    }
}

fn connector(password: &str, settings: Settings) -> StarburstConnector {
    let password = password.to_string();
    StarburstConnector::new(
        Arc::new(move |_host: &str| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&password),
            })
        }),
        settings,
    )
}

fn open(c: &StarburstConnector, srv: &FakeServer, options: Option<Arg>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text("127.0.0.1".into()), Arg::Number(f64::from(srv.port()))];
    args.extend(options);
    c.open(FUNCTION, &args).unwrap()
}

fn table(name: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec!["tpch".into(), "sf1".into(), name.into()],
        ..Default::default()
    }
}

#[test]
fn signs_in_pages_navigates_and_reads_every_type() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    let mut root = open(&c, &srv, None);
    let names = |l: Vec<bicraft_data::connect::NavEntry>| {
        l.into_iter()
            .map(|e| (e.name, e.kind, e.leaf))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(root.list(&[]).unwrap()),
        [
            ("hive".into(), "Database".into(), false),
            ("system".into(), "Database".into(), false),
            ("tpch".into(), "Database".into(), false)
        ]
    );
    assert_eq!(
        names(root.list(&["tpch".into()]).unwrap()),
        [("sf1".into(), "Schema".into(), false)]
    );
    assert_eq!(
        names(root.list(&["tpch".into(), "sf1".into()]).unwrap()),
        [
            ("orders".into(), "Table".into(), true),
            ("recent".into(), "View".into(), true)
        ]
    );
    let cols = root
        .columns(&["tpch".into(), "sf1".into(), "orders".into()])
        .unwrap();
    let tys: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert_eq!(
        tys,
        [
            RemoteType::Int32,
            RemoteType::Text,
            RemoteType::Int64,
            RemoteType::Decimal,
            RemoteType::Date,
            RemoteType::DateTime,
            RemoteType::DateTimeZone,
            RemoteType::Logical,
            RemoteType::Double,
            RemoteType::Binary,
            RemoteType::Text,
            RemoteType::Time
        ]
    );
    // five rows over three pages, after the queued page
    let rows = root.fetch(&table("orders"), 10).unwrap();
    assert_eq!(rows.rows.len(), 5);
    let r0 = &rows.rows[0];
    assert_eq!(r0[0], RemoteValue::Int(1));
    assert_eq!(r0[2], RemoteValue::Int(i64::MAX));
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
        r0[6],
        RemoteValue::DateTimeZone {
            year: 2026,
            month: 1,
            day: 5,
            millis: 37_230_125,
            offset_minutes: 60
        }
    );
    assert_eq!(r0[7], RemoteValue::Logical(true));
    assert!(matches!(r0[8], RemoteValue::Double(x) if x.is_nan()));
    assert_eq!(r0[9], RemoteValue::Binary(vec![0, 1, 2, 255]));
    assert_eq!(r0[10], RemoteValue::Text("[\"x\",\"y\"]".into()));
    assert_eq!(r0[11], RemoteValue::Time { millis: 86_398_999 });
    assert_eq!(rows.rows[1][1], RemoteValue::Null);
    // more rows than asked for: stopped and cancelled
    let before = srv.seen().cancels.len();
    let e = root.fetch(&table("orders"), 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert_eq!(srv.seen().cancels.len(), before + 1);

    let seen = srv.seen();
    assert!(
        seen.requests
            .iter()
            .all(|r| r.user == USER && r.authorization == Some(true) && r.source == bicraft_trino::SOURCE)
    );
    let gets = seen.requests.iter().filter(|r| r.method == "GET").count();
    assert!(gets >= 4, "{:#?}", seen.requests);
    assert!(seen.requests.iter().all(|r| !r.target.contains(PASSWORD)));
    assert!(
        seen.queries
            .iter()
            .any(|q| q.starts_with("SELECT \"id\", \"name\", \"big\", \"amount\""))
    );
}

#[test]
fn a_catalog_option_folds_filters_and_retries_a_busy_server() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    let catalog = Arg::Record(vec![("Catalog".into(), Arg::Text("tpch".into()))]);
    let mut root = open(&c, &srv, Some(catalog));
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
        text.ends_with("FROM \"tpch\".\"sf1\".\"orders\" WHERE \"name\" = 'a' LIMIT 5"),
        "{text}"
    );
    root.fetch(&q, 10).unwrap();
    let seen = srv.seen();
    assert!(seen.requests.iter().filter(|r| r.method == "POST").all(
        |r| r.catalog.as_deref() == Some("tpch")
                // dates and times come with all their digits, not rounded to the millisecond
                && r.capabilities.as_deref() == Some("PARAMETRIC_DATETIME")
    ));
    // two 503 answers, then the page
    let rows = root.fetch(&table("busy"), 10).unwrap();
    assert_eq!(rows.rows, vec![vec![RemoteValue::Int(4)]]);
}

/// Trino matches no `NaN` with another, which the evaluator does: two `double` keys are not joined
/// there, one with a whole number is.
#[test]
fn two_double_keys_are_not_joined_at_the_source() {
    let source = open(&connector(PASSWORD, plain()), &server(), None);
    assert!(!source.joins_types(RemoteType::Double, RemoteType::Double));
    assert!(source.joins_types(RemoteType::Double, RemoteType::Int64));
    assert!(source.joins_types(RemoteType::Text, RemoteType::Text));
}

#[test]
fn sign_in_and_query_errors() {
    let srv = server();
    let wrong = connector("nope", plain());
    let e = open(&wrong, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("401") && !e.message.contains("nope"), "{e}");

    let c = connector(PASSWORD, plain());
    let mut root = open(&c, &srv, None);
    let e = root
        .columns(&["tpch".into(), "sf1".into(), "missing".into()])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    let e = root.fetch(&table("broken"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("DIVISION_BY_ZERO"), "{e}");
    // a next page on another host is not followed (nor cancelled there): the statement and
    // its queued page only
    root.columns(&table("foreign").table).unwrap();
    let before = srv.seen().requests.len();
    let e = root.fetch(&table("foreign"), 10).unwrap_err();
    assert!(e.message.contains("another address"), "{e}");
    assert_eq!(srv.seen().requests.len(), before + 2);

    // a password over plain HTTP is refused before anything is sent
    let clear = connector(
        PASSWORD,
        Settings {
            encrypt: false,
            ..Settings::default()
        },
    );
    let before = srv.seen().requests.len();
    let e = open(&clear, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("HTTPS"), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
    // the default is HTTPS: the fake speaks plain HTTP, so no user or password reaches it in
    // clear (it reads the TLS handshake as a request without headers)
    let tls = connector(PASSWORD, Settings::default());
    assert!(open(&tls, &srv, None).list(&[]).is_err());
    let seen = srv.seen();
    assert!(
        seen.requests
            .get(before..)
            .unwrap_or_default()
            .iter()
            .all(|r| r.user.is_empty() && r.authorization.is_none()),
        "{:#?}",
        seen.requests
    );
}

/// A throwaway access token the fake accepts (never shown: tests check it stays out of errors).
const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.e30.fake-entra";

/// A connector whose token provider gives `token` for the fake's host.
fn with_token(token: &'static str) -> StarburstConnector {
    connector("not-the-password", plain()).with_tokens(Arc::new(move |host: &str| {
        (host == "127.0.0.1").then(|| Token::new(token))
    }))
}

fn open_aad(c: &StarburstConnector, srv: &FakeServer, options: Option<Arg>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text("127.0.0.1".into()), Arg::Number(f64::from(srv.port()))];
    args.extend(options);
    c.open(AAD_FUNCTION, &args).unwrap()
}

#[test]
fn starburst_aad_signs_in_with_the_token_and_sets_the_role() {
    let mut script = Script::new(USER, PASSWORD, Arc::new(answer));
    script.token = Some(TOKEN.into());
    let srv = fake::start(script).unwrap();
    let c = with_token(TOKEN);
    let options = Arg::Record(vec![
        ("Catalog".into(), Arg::Text("tpch".into())),
        ("Role".into(), Arg::Text("analyst".into())),
    ]);
    let mut root = open_aad(&c, &srv, Some(options));
    // lists (the catalog alone), previews and loads
    assert_eq!(root.list(&[]).unwrap().len(), 1);
    assert_eq!(root.list(&["tpch".into(), "sf1".into()]).unwrap().len(), 2);
    assert_eq!(root.columns(&table("orders").table).unwrap().len(), 12);
    assert_eq!(root.fetch(&table("orders"), 10).unwrap().rows.len(), 5);

    let seen = srv.seen();
    // the token alone signs in: no user name, no password
    assert!(
        seen.requests
            .iter()
            .all(|r| r.bearer && r.authorization == Some(true) && r.user.is_empty()),
        "{:#?}",
        seen.requests
    );
    // SET ROLE first, then the role the coordinator named on every later statement
    assert_eq!(
        seen.queries.first().map(String::as_str),
        Some("SET ROLE \"analyst\"")
    );
    let posts: Vec<_> = seen.requests.iter().filter(|r| r.method == "POST").collect();
    assert!(posts.len() > 2, "{posts:#?}");
    assert_eq!(posts.first().and_then(|r| r.role.as_deref()), None);
    assert!(
        posts
            .iter()
            .skip(1)
            .all(|r| r.role.as_deref() == Some("system=ROLE{analyst}")),
        "{posts:#?}"
    );
    assert_eq!(
        seen.queries.iter().filter(|q| q.starts_with("SET ROLE")).count(),
        1
    );

    // without a token for the host, the user name and password sign in
    let none = connector(PASSWORD, plain()).with_tokens(Arc::new(|_: &str| None));
    let before = srv.seen().requests.len();
    open_aad(&none, &srv, None).list(&[]).unwrap();
    let seen = srv.seen();
    let later = seen.requests.get(before..).unwrap_or_default();
    assert!(!later.is_empty() && later.iter().all(|r| !r.bearer && r.user == USER));
    // StarburstPresto.Contents never sends a token
    let before = seen.requests.len();
    open(&c, &srv, None).list(&[]).unwrap_err();
    let seen = srv.seen();
    assert!(
        seen.requests
            .get(before..)
            .unwrap_or_default()
            .iter()
            .all(|r| !r.bearer)
    );
}

#[test]
fn starburst_aad_errors_never_show_the_token() {
    let mut script = Script::new(USER, PASSWORD, Arc::new(answer));
    script.token = Some(TOKEN.into());
    let srv = fake::start(script).unwrap();
    // a token the coordinator refuses
    let wrong = with_token("eyJ0eXAiOiJKV1QifQ.e30.wrong-token");
    let e = open_aad(&wrong, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(
        e.message.contains("401") && !e.message.contains("wrong-token"),
        "{e}"
    );
    // a sign-in the caller cannot give (expired): its reason, nothing sent
    let expired = connector(PASSWORD, plain()).with_tokens(Arc::new(|_: &str| {
        Some(Err("the Entra sign-in has expired".into()))
    }));
    let before = srv.seen().requests.len();
    let e = open_aad(&expired, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("expired"), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
    // a token over plain HTTP is refused before anything is sent
    let clear = StarburstConnector::new(
        Arc::new(|_: &str| Err("no password".into())),
        Settings {
            encrypt: false,
            ..Settings::default()
        },
    )
    .with_tokens(Arc::new(|_: &str| Some(Token::new(TOKEN))));
    let e = open_aad(&clear, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("HTTPS") && !e.message.contains(TOKEN), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
    // undocumented ExtraConnectionString keys are refused by name
    let extra = Arg::Record(vec![(
        "ExtraConnectionString".into(),
        Arg::Text("AllowSelfSignedServerCert=1;KrbServiceName=trino".into()),
    )]);
    let args = [
        Arg::Text("127.0.0.1".into()),
        Arg::Number(f64::from(srv.port())),
        extra,
    ];
    let e = wrong.open(AAD_FUNCTION, &args).err().unwrap();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{e}");
    assert!(
        e.message.contains("KrbServiceName") && e.message.contains(AAD_FUNCTION),
        "{e}"
    );
}

#[test]
fn hostile_answers_are_bounded_and_cancelled() {
    let srv = server();
    let c = connector(PASSWORD, plain());
    // pages that never end stop at the row cap
    let started = Instant::now();
    let e = open(&c, &srv, None).fetch(&table("endless"), 100).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(srv.seen().cancels.len(), 1);
    // … and at the byte cap when no row cap is near
    let small = connector(
        PASSWORD,
        Settings {
            max_response_bytes: 64 << 10,
            ..plain()
        },
    );
    let e = open(&small, &srv, None)
        .fetch(&table("endless"), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    let e = open(&small, &srv, None)
        .fetch(&table("wide"), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert_eq!(srv.seen().cancels.len(), 3);
    // pages without rows that never end, and a page sent a byte at a time, stop at the command
    // timeout
    let slow = connector(
        PASSWORD,
        Settings {
            command_timeout: Duration::from_secs(1),
            ..plain()
        },
    );
    for t in ["stalled", "drip"] {
        let started = Instant::now();
        let e = open(&slow, &srv, None).fetch(&table(t), 1000).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Network, "{t}: {e}");
        assert!(e.message.contains("command timeout"), "{t}: {e}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{t}: {:?}",
            started.elapsed()
        );
    }
    assert_eq!(srv.seen().cancels.len(), 5, "{:#?}", srv.seen().cancels);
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
            open(&connector(password, plain()).with_told(told), &srv, None)
        },
        &["tpch", "sf1", "orders"],
        &|| srv.seen().queries.len(),
    );
}

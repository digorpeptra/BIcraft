//! The PostgreSQL connector end to end against the scripted fake server (src/fake.rs): TLS after
//! `SSLRequest`, the sign-in methods, navigation, folding into the SELECT sent, binary and text
//! values, native queries, errors as M errors, hostile answers. No real PostgreSQL is needed;
//! `real_server_opt_in` runs against one only when `BICRAFT_POSTGRESQL_TEST_SERVER` is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, ColumnChunks, ConnectErrorKind, Connector, Handed, RemoteQuery, RemoteValue,
};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_postgres::fake::{self, FakeServer, Method, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Credential, Password, Pool, PostgresConnector, Settings, sql, tls};

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

const ORDERS: &str = "\"public\".\"orders\"";

fn orders_columns() -> Vec<(&'static str, u32)> {
    vec![
        ("id", oid::INT4),
        ("day", oid::DATE),
        ("qty", oid::INT2),
        ("amount", oid::NUMERIC),
        ("city", oid::TEXT),
        ("stamp", oid::TIMESTAMPTZ),
        ("tag", oid::UUID),
        ("raw", oid::BYTEA),
        ("doc", oid::JSONB),
        ("ratio", oid::FLOAT8),
        ("flag", oid::BOOL),
        ("big", oid::INT8),
        ("span", oid::INTERVAL),
    ]
}

fn orders() -> Reply {
    Reply::rows(
        &orders_columns(),
        &[
            &[
                Some("1"),
                Some("2026-01-05"),
                Some("3"),
                Some("12.50"),
                Some("Paris"),
                Some("2026-12-02 13:45:30.25+00"),
                Some("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
                Some("\\x00ff"),
                Some("{\"a\": 1}"),
                Some("0.5"),
                Some("t"),
                Some("-9000000000"),
                Some("1 day"),
            ],
            &[
                Some("2"),
                Some("1999-12-31"),
                Some("1"),
                Some("-3.25"),
                None,
                None,
                None,
                None,
                None,
                None,
                Some("f"),
                None,
                None,
            ],
        ],
    )
}

fn objects() -> Reply {
    Reply::rows(
        &[
            ("nspname", oid::NAME),
            ("relname", oid::NAME),
            ("relkind", oid::TEXT),
        ],
        &[
            &[Some("public"), Some("orders"), Some("r")],
            &[Some("public"), Some("recent"), Some("v")],
            &[Some("sales"), Some("targets"), Some("p")],
        ],
    )
}

/// The catalog's foreign keys: a two-column key of `public.orders` to `sales.targets` (in key
/// order), a key to and a key from `other.hidden`, which is not listed, and a row with a NULL.
fn foreign_keys() -> Reply {
    let name = |n: &'static str| (n, oid::NAME);
    Reply::rows(
        &[
            name("conname"),
            name("nspname"),
            name("relname"),
            name("attname"),
            name("nspname"),
            name("relname"),
            name("attname"),
        ],
        &[
            &[
                Some("orders_hidden"),
                Some("public"),
                Some("orders"),
                Some("id"),
                Some("other"),
                Some("hidden"),
                Some("id"),
            ],
            &[
                Some("orders_target"),
                Some("public"),
                Some("orders"),
                Some("city"),
                Some("sales"),
                Some("targets"),
                Some("region"),
            ],
            &[
                Some("orders_target"),
                Some("public"),
                Some("orders"),
                Some("day"),
                Some("sales"),
                Some("targets"),
                Some("day"),
            ],
            &[
                Some("hidden_orders"),
                Some("other"),
                Some("hidden"),
                Some("order_id"),
                Some("public"),
                Some("orders"),
                Some("id"),
            ],
            &[
                None,
                Some("public"),
                Some("recent"),
                Some("id"),
                Some("public"),
                Some("orders"),
                Some("id"),
            ],
        ],
    )
}

fn all_orders() -> String {
    let cols: Vec<String> = orders_columns().iter().map(|(n, _)| format!("\"{n}\"")).collect();
    format!("SELECT {} FROM {ORDERS}", cols.join(", "))
}

const FOLDED: &str = "SELECT \"id\", \"qty\" FROM \"public\".\"orders\" WHERE \"qty\" >= 2 AND \"day\" >= make_date(2026, 1, 1) \
     AND \"city\" COLLATE \"C\" = 'Paris' ORDER BY \"qty\" DESC NULLS LAST, \"id\" ASC NULLS FIRST LIMIT 2";

/// A native query with its parameters' placeholders (`native_query_parameters_are_bound`).
const BOUND: &str = "SELECT 42 AS n, 'é' AS t, now() AS ts WHERE $1 = 7 AND '@id' <> $2";

/// The answers of the fake `sales` database.
fn answer(q: &str) -> Reply {
    match q {
        s if s == sql::OBJECTS => objects(),
        s if s == sql::FOREIGN_KEYS => foreign_keys(),
        s if s == sql::columns(ORDERS) || s == all_orders() => orders(),
        s if s == all_orders().replace(", \"raw\"", "") => match orders() {
            Reply::Rows {
                mut columns,
                mut rows,
            } => {
                columns.remove(7);
                rows.iter_mut().for_each(|r| {
                    r.remove(7);
                });
                Reply::Rows { columns, rows }
            }
            other => other,
        },
        FOLDED => Reply::rows(
            &[("id", oid::INT4), ("qty", oid::INT2)],
            &[&[Some("1"), Some("3")]],
        ),
        s if s == "SELECT 42 AS n, 'é' AS t, now() AS ts" || s.contains(BOUND) => Reply::rows(
            &[("n", oid::INT4), ("t", oid::TEXT), ("ts", oid::TIMESTAMPTZ)],
            &[&[Some("42"), Some("é"), Some("2026-12-02 10:00:00+01")]],
        ),
        "SELECT 1/0" => Reply::Error("22012".into(), "division by zero".into()),
        "SELECT huge" => Reply::Raw(vec![b'D', 0x7F, 0xFF, 0xFF, 0xFF]),
        "SELECT garbage" => Reply::Raw(b"?\0\0\0\x04".to_vec()),
        _ => Reply::Error("42P01".into(), format!("relation in `{q}` does not exist")),
    }
}

fn start(method: Method, tls: bool) -> FakeServer {
    fake::start(Script {
        method,
        tls,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap()
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<PostgresConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(PostgresConnector::new(
        Arc::new(move |_| {
            Ok(Credential {
                user: u.clone(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

fn trusted() -> Settings {
    Settings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..Settings::default()
    }
}

fn connector(user: &str, password: &str) -> Arc<PostgresConnector> {
    connector_with(user, password, trusted())
}

fn options(c: &Arc<PostgresConnector>) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// Desktop's navigation query of `public.orders`, then `body`.
fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = PostgreSQL.Database(\"{}\", \"sales\"),\n    public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector(USER, PASSWORD)))
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

#[test]
fn desktop_navigation_query_loads_a_table_in_binary() {
    let srv = start(Method::Scram, true);
    // a binary column does not load into a model table: it is removed (folded)
    let t = load(
        &srv,
        ",\n    NoRaw = Table.RemoveColumns(public_orders, {\"raw\"})\nin\n    NoRaw",
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    assert_eq!(col(&t, "big"), [CellValue::Int(-9_000_000_000), CellValue::Null]);
    assert_eq!(t.column("amount").unwrap().data_type, DataType::Double);
    assert_eq!(col(&t, "amount"), [CellValue::Real(12.5), CellValue::Real(-3.25)]);
    // 2026-01-05 is OLE day 46027, 1999-12-31 is 36525
    assert_eq!(t.column("day").unwrap().data_type, DataType::DateTime);
    assert_eq!(
        col(&t, "day"),
        [CellValue::DateTime(46_027.0), CellValue::DateTime(36_525.0)]
    );
    assert_eq!(
        col(&t, "tag")[0],
        CellValue::Text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".into())
    );
    assert_eq!(col(&t, "doc")[0], CellValue::Text("{\"a\": 1}".into()));
    assert_eq!(col(&t, "flag"), [CellValue::Bool(true), CellValue::Bool(false)]);
    assert_eq!(col(&t, "ratio")[0], CellValue::Real(0.5));
    // an interval is read as its text
    assert_eq!(col(&t, "span")[0], CellValue::Text("1 day".into()));
    assert_eq!(col(&t, "city")[1], CellValue::Null);
    let seen = srv.seen();
    assert_eq!(seen.logins, [(USER.to_string(), "sales".to_string(), true)]);
    assert_eq!(seen.auth, ["ok Scram"]);
    // one connection: the listing (simple query), the columns (described only), the rows
    assert_eq!(seen.queries, [sql::OBJECTS]);
    assert_eq!(
        seen.prepared,
        [sql::columns(ORDERS), all_orders().replace(", \"raw\"", "")]
    );
    // every column in binary, but the interval in text
    let mut want = vec![1i16; 12];
    want[11] = 0;
    assert_eq!(seen.formats, [want]);
}

#[test]
fn common_steps_fold_into_one_select() {
    let srv = start(Method::Scram, true);
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(public_orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [city] = \"Paris\"),\n    \
         Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
         Sorted = Table.Sort(Cols, {{\"id\", Order.Ascending}}),\n    \
         Resorted = Table.Sort(Sorted, {\"qty\", Order.Descending}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().prepared.last().unwrap(), FOLDED);
}

#[test]
fn navigation_table_and_native_query() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let m = format!(
        "Table.RemoveColumns(PostgreSQL.Database(\"{}\", \"sales\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("public.orders".into()),
            CellValue::Text("public.recent".into()),
            CellValue::Text("sales.targets".into())
        ]
    );
    assert_eq!(
        col(&t, "Kind"),
        [
            CellValue::Text("Table".into()),
            CellValue::Text("View".into()),
            CellValue::Text("Table".into())
        ]
    );
    // a native query: a simple query sent as written, values in text, the filter local
    let m = format!(
        "Table.SelectRows(PostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT 42 AS n, 'é' AS t, now() AS ts\"]), each [n] > 0)",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(col(&t, "t"), [CellValue::Text("é".into())]);
    assert_eq!(
        srv.seen().queries.last().unwrap(),
        "SELECT 42 AS n, 'é' AS t, now() AS ts"
    );
}

#[test]
fn native_query_parameters_are_bound() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let db = format!("PostgreSQL.Database(\"{}\", \"sales\")", srv.server());
    let q = "SELECT 42 AS n, 'é' AS t, now() AS ts WHERE";
    // M text `O'Brien "q" \ end`: quotes and a backslash
    let who = r#""O'Brien ""q"" \ end""#;
    let sent = r#"O'Brien "q" \ end"#;
    for (query, params, opts, filter) in [
        (
            format!("{q} @id = 7 AND '@id' <> @who"),
            format!("[who = {who}, id = 7]"),
            "",
            false,
        ),
        (
            format!("{q} $1 = 7 AND '@id' <> $2"),
            format!("{{7, {who}}}"),
            "",
            false,
        ),
        // folded: the steps over the query sent with its parameters bound
        (
            format!("{q} @id = 7 AND '@id' <> @who"),
            format!("[id = 7, who = {who}]"),
            ", [EnableFolding = true]",
            true,
        ),
    ] {
        let native = format!("Value.NativeQuery({db}, \"{query}\", {params}{opts})");
        let m = if filter {
            format!("Table.SelectRows({native}, each [n] > 0)")
        } else {
            native
        };
        let t = load_m_with(&m, &options(&c)).unwrap();
        assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
        let seen = srv.seen();
        let prepared = seen.prepared.last().unwrap();
        assert!(prepared.contains(BOUND), "{prepared}");
        assert_eq!(filter, prepared != BOUND, "{prepared}");
        // the values travel apart from the text, unchanged; the number typed, the text not
        assert_eq!(
            seen.bound.last().unwrap(),
            &[Some("7".to_string()), Some(sent.to_string())]
        );
        assert_eq!(seen.param_types.last().unwrap(), &[oid::INT4, 0]);
        assert!(
            !seen
                .queries
                .iter()
                .chain(&seen.prepared)
                .any(|t| t.contains("Brien"))
        );
    }
    // a marker without its parameter is refused before anything is sent
    let m = format!("Value.NativeQuery({db}, \"SELECT $2\", {{1}})");
    let e = load_m_with(&m, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("$2"), "{e}");
}

/// `Tables.GetRelationships` over the database's navigation table: the foreign keys among its
/// tables, multi-column keys in key order, read in one catalog query.
#[test]
fn relationships_are_the_foreign_keys_among_the_navigated_tables() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let m = format!(
        "let\n    Source = PostgreSQL.Database(\"{}\", \"sales\"),\n    \
         R = Tables.GetRelationships(Source),\n    \
         Joined = Table.TransformColumns(R, {{{{\"FromColumns\", each Text.Combine(_, \",\")}}, \
         {{\"ToColumns\", each Text.Combine(_, \",\")}}}})\nin\n    Joined",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let text = |s: &str| CellValue::Text(s.into());
    assert_eq!(col(&t, "FromTable"), [text("public.orders")]);
    assert_eq!(col(&t, "FromColumns"), [text("city,day")]);
    assert_eq!(col(&t, "ToTable"), [text("sales.targets")]);
    assert_eq!(col(&t, "ToColumns"), [text("region,day")]);
    assert_eq!(
        srv.seen()
            .queries
            .iter()
            .filter(|q| *q == sql::FOREIGN_KEYS)
            .count(),
        1
    );
    // a table a step changed is not the table whose keys the catalog gives
    let m = format!(
        "let\n    Source = PostgreSQL.Database(\"{}\", \"sales\"),\n    \
         Firsts = Table.TransformColumns(Source, {{\"Data\", each Table.FirstN(_, 1)}})\nin\n    \
         Tables.GetRelationships(Firsts)",
        srv.server()
    );
    let r = load_m_with(&m, &options(&c));
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("as navigated")),
        "{r:?}"
    );
}

#[test]
fn every_sign_in_method() {
    let q = |srv: &FakeServer| {
        format!(
            "PostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT 42 AS n, 'é' AS t, now() AS ts\"])",
            srv.server()
        )
    };
    for (method, tls) in [
        (Method::Scram, true),
        (Method::Md5, true),
        (Method::Cleartext, true),
        (Method::Trust, true),
        (Method::Scram, false),
        (Method::Md5, false),
    ] {
        let srv = start(method, tls);
        let settings = Settings {
            encrypt: tls,
            ..trusted()
        };
        let t = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, settings))).unwrap();
        assert_eq!(col(&t, "n"), [CellValue::Int(42)], "{method:?}");
        assert_eq!(srv.seen().auth, [format!("ok {method:?}")]);
        assert_eq!(srv.seen().logins[0].2, tls);
    }
}

#[test]
fn refused_sign_ins_and_connections() {
    let q = |srv: &FakeServer| {
        format!(
            "PostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT 1\"])",
            srv.server()
        )
    };
    // a wrong password: a credentials error `try` does not catch, without the password
    for method in [Method::Scram, Method::Md5, Method::Cleartext] {
        let srv = start(method, true);
        let e = load_m_with(
            &format!("try Table.RowCount({}) otherwise null", q(&srv)),
            &options(&connector(USER, "wrong-pw")),
        )
        .unwrap_err();
        let text = e.to_string();
        assert!(
            matches!(e, Error::Connector(_)) && text.contains("28P01"),
            "{method:?}: {text}"
        );
        assert!(!text.contains("wrong-pw"));
        assert_eq!(srv.seen().auth, ["refused"]);
    }
    // the password in clear text over an unencrypted connection is never sent
    let srv = start(Method::Cleartext, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let e = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, plain))).unwrap_err();
    assert!(e.to_string().contains("clear text"), "{e}");
    assert!(srv.seen().cleartext.is_empty());
    // a server without TLS, while encryption is asked for
    let srv = start(Method::Scram, false);
    let e = load_m_with(&q(&srv), &options(&connector(USER, PASSWORD))).unwrap_err();
    assert!(e.to_string().contains("encrypted"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a certificate of an unknown CA
    let srv = start(Method::Scram, true);
    let e = load_m_with(
        &q(&srv),
        &options(&connector_with(USER, PASSWORD, Settings::default())),
    )
    .unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    // ... accepted when the certificate is trusted on purpose
    let any = Settings {
        trust_server_certificate: true,
        ..Settings::default()
    };
    let e = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, any))).unwrap_err();
    assert!(e.to_string().contains("42P01"), "{e}");
    // no credentials
    let none = Arc::new(PostgresConnector::new(
        Arc::new(|_| Err("no credentials for this server".into())),
        trusted(),
    ));
    let e = load_m_with(&q(&srv), &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    // a closed port
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let q3 = format!("PostgreSQL.Database(\"127.0.0.1:{port}\", \"sales\", [Query=\"SELECT 1\"])");
    assert!(load_m_with(&q3, &options(&connector(USER, PASSWORD))).is_err());
}

#[test]
fn server_errors_are_catchable_m_errors() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let m = format!(
        "let r = try Table.RowCount(PostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT 1/0\"])) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    assert_eq!(
        col(&t, "message"),
        [CellValue::Text("PostgreSQL: 22012: division by zero".into())]
    );
}

/// A source of the fake database, outside the evaluator.
fn source(srv: &FakeServer, query: Option<&str>) -> Box<dyn bicraft_data::connect::Source> {
    let mut args = vec![Arg::Text(srv.server()), Arg::Text("sales".into())];
    if let Some(q) = query {
        args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
    }
    connector(USER, PASSWORD)
        .open("PostgreSQL.Database", &args)
        .unwrap()
}

#[test]
fn row_caps_and_hostile_answers_are_errors() {
    let srv = start(Method::Scram, true);
    // more rows than asked for: the cap is BIcraft's; `Execute` asks for every row (a row count
    // there would keep PostgreSQL from planning the query in parallel)
    let mut s = source(&srv, None);
    let q = RemoteQuery {
        table: vec!["public.orders".into()],
        ..RemoteQuery::default()
    };
    let e = s.fetch(&q, 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    assert_eq!(srv.seen().limits, [0]);
    // the connection stays usable after the cap
    let r = s.fetch(&q, 10).unwrap();
    assert_eq!(r.rows.len(), 2);
    assert_eq!(
        r.rows[0][1],
        RemoteValue::Date {
            year: 2026,
            month: 1,
            day: 5
        }
    );
    assert_eq!(r.rows[0][7], RemoteValue::Binary(vec![0, 255]));
    // a native query with more rows than the cap
    let mut s = source(&srv, Some(&all_orders()));
    assert_eq!(
        s.fetch(&RemoteQuery::default(), 1).unwrap_err().kind,
        ConnectErrorKind::Limit
    );
    // a message announcing 2 GiB, and an unknown message: errors, never a panic or an allocation
    let mut s = source(&srv, Some("SELECT huge"));
    assert_eq!(
        s.fetch(&RemoteQuery::default(), 10).unwrap_err().kind,
        ConnectErrorKind::Limit
    );
    let mut s = source(&srv, Some("SELECT garbage"));
    let e = s.fetch(&RemoteQuery::default(), 10).unwrap_err();
    assert!(e.message.contains("unexpected message"), "{}", e.message);
}

/// The sources of connectors sharing a pool hand their idle connection to the next source of
/// the same server, database and credentials: one sign-in for several queries, an empty query
/// before each reuse. A native query signs in on its own, a connection stopped in the middle of
/// an answer is not reused, and other credentials never get it.
#[test]
fn sources_sharing_a_pool_sign_in_once() {
    let srv = start(Method::Scram, true);
    let pool = Pool::default();
    let with_pool = |password: &str| {
        let p = password.to_string();
        PostgresConnector::new(
            Arc::new(move |_| {
                Ok(Credential {
                    user: USER.into(),
                    password: Password::new(&p),
                })
            }),
            trusted(),
        )
        .with_pool(pool.clone())
    };
    let open = |c: &PostgresConnector, query: Option<&str>| {
        let mut args = vec![Arg::Text(srv.server()), Arg::Text("sales".into())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("PostgreSQL.Database", &args).unwrap()
    };
    let q = RemoteQuery {
        table: vec!["public.orders".into()],
        ..RemoteQuery::default()
    };
    // a connector per evaluation, as the engine makes them, all on the session's pool
    for _ in 0..3 {
        let c = with_pool(PASSWORD);
        assert_eq!(open(&c, None).fetch(&q, 10).unwrap().rows.len(), 2);
    }
    assert_eq!(srv.seen().logins.len(), 1);
    assert_eq!(srv.seen().empty_queries, 2);
    assert_eq!(pool.idle_count(), 1);

    let c = with_pool(PASSWORD);
    let native = open(&c, Some("SELECT 42 AS n, 'é' AS t, now() AS ts"))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    assert_eq!(native.rows.len(), 1);
    assert_eq!(srv.seen().logins.len(), 2);
    assert_eq!(pool.idle_count(), 1);

    // the row cap stops the read in the middle of the answer: that connection is dropped
    let e = open(&c, None).fetch(&q, 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    assert_eq!(pool.idle_count(), 0);
    open(&c, None).fetch(&q, 10).unwrap();
    assert_eq!(srv.seen().logins.len(), 3);
    assert_eq!(pool.idle_count(), 1);

    // another password signs in itself (and is refused), the idle connection stays
    let wrong = with_pool("not-the-password");
    let e = open(&wrong, None).fetch(&q, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert_eq!(srv.seen().logins.len(), 4);
    assert_eq!(pool.idle_count(), 1);
}

/// A pooled connection whose server stopped answering without closing it (its liveness check
/// never answered) is dropped after the pool's short check bound, not the connection's command
/// timeout, and a new connection answers.
#[test]
fn a_silent_pooled_connection_is_replaced_within_the_check_bound() {
    let srv = fake::start(Script {
        silent_checks: true,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let c = PostgresConnector::new(
        Arc::new(|_| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            command_timeout: Duration::from_secs(30),
            ..trusted()
        },
    )
    .with_pool(Pool::with_check_timeout(Duration::from_millis(200)));
    let args = [Arg::Text(srv.server()), Arg::Text("sales".into())];
    let q = RemoteQuery {
        table: vec!["public.orders".into()],
        ..RemoteQuery::default()
    };
    let fetch = || {
        c.open("PostgreSQL.Database", &args)
            .unwrap()
            .fetch(&q, 10)
            .unwrap()
    };
    assert_eq!(fetch().rows.len(), 2);
    let started = Instant::now();
    assert_eq!(fetch().rows.len(), 2);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(srv.seen().empty_queries, 1);
    assert_eq!(srv.seen().logins.len(), 2);
}

/// G139: rows are handed over in chunks as they arrive, the same rows `fetch` returns; a chunk
/// the receiver refuses stops the read, and the next query opens a new connection.
#[test]
fn rows_stream_in_chunks() {
    const N: usize = bicraft_data::connect::CHUNK_ROWS + 5;
    let many = Arc::new(|q: &str| {
        if q == "SELECT n" {
            Reply::Rows {
                columns: vec![("n".into(), oid::INT4)],
                rows: (0..N).map(|i| vec![Some(i.to_string())]).collect(),
            }
        } else {
            answer(q)
        }
    });
    let srv = fake::start(Script {
        method: Method::Scram,
        tls: true,
        ..Script::new(USER, PASSWORD, many)
    })
    .unwrap();
    let mut s = source(&srv, Some("SELECT n"));
    let whole = s.fetch(&RemoteQuery::default(), N).unwrap();
    let mut sizes = Vec::new();
    let mut rows = Vec::new();
    s.fetch_chunked(&RemoteQuery::default(), N, &mut |c| {
        assert_eq!(c.columns, whole.columns);
        sizes.push(c.rows.len());
        rows.extend(c.rows);
        Ok(())
    })
    .unwrap();
    assert_eq!(sizes, [bicraft_data::connect::CHUNK_ROWS, 5]);
    assert_eq!(rows, whole.rows);
    // a folded query (extended protocol): no rows past the cap, one chunk here
    let mut s = source(&srv, None);
    let q = RemoteQuery {
        table: vec!["public.orders".into()],
        ..RemoteQuery::default()
    };
    let mut got = Vec::new();
    s.fetch_chunked(&q, 10, &mut |c| {
        got.push(c);
        Ok(())
    })
    .unwrap();
    assert_eq!(got, [s.fetch(&q, 10).unwrap()]);
    // refused in the middle of the answer: that connection is not used again
    let mut s = source(&srv, Some("SELECT n"));
    let before = srv.seen().logins.len();
    let refused = s.fetch_chunked(&RemoteQuery::default(), N, &mut |_| {
        Err(bicraft_data::connect::ConnectError::new(
            ConnectErrorKind::DataSource,
            "no",
        ))
    });
    assert_eq!(refused.unwrap_err().message, "no");
    assert_eq!(s.fetch(&RemoteQuery::default(), N).unwrap().rows.len(), N);
    assert_eq!(srv.seen().logins.len(), before + 2);
}

/// The columns and rows of the fake table `public.g139`: every type the connector reads straight
/// and a few it does not, blanks, repeated and new text, decimals within and past currency.
fn g139() -> Reply {
    const N: usize = bicraft_data::connect::CHUNK_ROWS + 7;
    let columns = vec![
        ("id".to_string(), oid::INT4),
        ("big".into(), oid::INT8),
        ("qty".into(), oid::INT2),
        ("amount".into(), oid::NUMERIC),
        ("city".into(), oid::TEXT),
        ("code".into(), oid::VARCHAR),
        ("day".into(), oid::DATE),
        ("at".into(), oid::TIMESTAMP),
        ("ratio".into(), oid::FLOAT8),
        ("flag".into(), oid::BOOL),
        ("tag".into(), oid::UUID),
        ("stamp".into(), oid::TIMESTAMPTZ),
        ("doc".into(), oid::JSONB),
    ];
    let amounts = [
        "12.50",
        "-3.25",
        "0.0001",
        "123456.78901",
        "0",
        "99999999999999.9999",
        "-0.5",
    ];
    let cities = ["Paris", "Lyon", "", "Zürich", "Paris"];
    let days = [
        "2026-01-05",
        "1899-12-30",
        "2024-02-29",
        "9999-12-31",
        "0001-01-01",
    ];
    let rows = (0..N)
        .map(|i| {
            let blank = |n: usize, v: String| (i % n != 0).then_some(v);
            vec![
                Some(i.to_string()),
                blank(17, (i as i64 * 1_000_003 - 5_000_000_000_000).to_string()),
                Some((i % 300).to_string()),
                blank(13, amounts[i % amounts.len()].to_string()),
                blank(11, cities[i % cities.len()].to_string()),
                Some(format!("c{}", i % 97)),
                blank(7, days[i % days.len()].to_string()),
                blank(5, format!("2026-12-02 13:45:{:02}.{:03}", i % 60, i % 1000)),
                Some(format!("{}", i as f64 / 8.0)),
                Some(if i % 3 == 0 { "t" } else { "f" }.to_string()),
                blank(19, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".to_string()),
                blank(23, "2026-12-02 13:45:30.25+00".to_string()),
                blank(2, format!("{{\"n\": {}}}", i % 5)),
            ]
        })
        .collect();
    Reply::Rows { columns, rows }
}

/// G139: a folded query (values in binary) and a native one (in text) decoded straight into
/// the columns load the table the evaluator loads (`Table.Buffer`): every type, blanks, row
/// order, across chunks; the typed columns arrive packed, and a hostile answer is the same error
/// as when the rows are handed over.
#[test]
fn rows_decoded_into_columns_load_as_the_general_path() {
    let srv = fake::start(Script {
        method: Method::Scram,
        tls: true,
        ..Script::new(
            USER,
            PASSWORD,
            Arc::new(|q: &str| {
                if q == sql::OBJECTS {
                    Reply::rows(
                        &[
                            ("nspname", oid::NAME),
                            ("relname", oid::NAME),
                            ("relkind", oid::TEXT),
                        ],
                        &[&[Some("public"), Some("g139"), Some("r")]],
                    )
                } else if q.contains("\"public\".\"g139\"") || q == "SELECT g139" {
                    g139()
                } else if q == "SELECT bad" {
                    Reply::rows(&[("n", oid::INT4)], &[&[Some("1")], &[Some("x")]])
                } else {
                    answer(q)
                }
            }),
        )
    })
    .unwrap();
    let opts = options(&connector(USER, PASSWORD));
    let show = |t: &TableData| {
        t.columns()
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{} {:?} {:?} {:?}", c.name, c.data_type, t.date_kind(i), c.values))
            .collect::<Vec<_>>()
    };
    for source in [
        format!(
            "PostgreSQL.Database(\"{}\", \"sales\"){{[Schema=\"public\",Item=\"g139\"]}}[Data]",
            srv.server()
        ),
        format!(
            "PostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT g139\"])",
            srv.server()
        ),
    ] {
        let direct = load_m_with(&format!("let t = {source} in t"), &opts).unwrap();
        let general = load_m_with(&format!("let t = {source} in Table.Buffer(t)"), &opts).unwrap();
        assert_eq!(direct.row_count(), bicraft_data::connect::CHUNK_ROWS + 7);
        assert_eq!(show(&direct), show(&general), "{source}");
    }
    // the folded query's values arrive by column, packed where they load straight
    let mut s = source(&srv, None);
    let q = RemoteQuery {
        table: vec!["public.g139".into()],
        ..RemoteQuery::default()
    };
    let mut sizes = Vec::new();
    let mut packed = Vec::new();
    let mut take = |h: Handed| {
        if let Handed::Columns(c) = h {
            sizes.push(c.row_count());
            packed = (0..c.columns().len()).map(|i| c.is_packed(i)).collect();
        }
        Ok(())
    };
    let mut out = ColumnChunks::new(1 << 20, &mut take);
    s.fetch_columns(&q, 1 << 20, &mut out).unwrap();
    assert_eq!(sizes, [bicraft_data::connect::CHUNK_ROWS, 7]);
    // all but the timestamp with a zone (the general path)
    assert_eq!(
        packed,
        [
            true, true, true, true, true, true, true, true, true, true, true, false, true
        ]
    );
    // hostile answers: the same error as when the rows are handed over
    for (query, cap) in [
        ("SELECT huge", 10),
        ("SELECT garbage", 10),
        ("SELECT bad", 10),
        ("SELECT g139", 5),
    ] {
        let rows = source(&srv, Some(query))
            .fetch_chunked(&RemoteQuery::default(), cap, &mut |_| Ok(()))
            .unwrap_err();
        let mut ignore = |_: Handed| Ok(());
        let mut out = ColumnChunks::new(1 << 20, &mut ignore);
        let columns = source(&srv, Some(query))
            .fetch_columns(&RemoteQuery::default(), cap, &mut out)
            .unwrap_err();
        assert_eq!(
            (columns.kind, &columns.message),
            (rows.kind, &rows.message),
            "{query}"
        );
    }
}

/// A value with a zone as the UTC instant it stands for (text answers use the session's time
/// zone, binary ones UTC).
fn utc(v: &RemoteValue) -> RemoteValue {
    match v {
        RemoteValue::DateTimeZone {
            year,
            month,
            day,
            millis,
            offset_minutes,
        } => {
            let days = bicraft_locale::calendar::days_from_civil(
                i64::from(*year),
                i64::from(*month),
                i64::from(*day),
            );
            let ms = days * 86_400_000 + i64::from(*millis) - i64::from(*offset_minutes) * 60_000;
            RemoteValue::Int(ms)
        }
        other => other.clone(),
    }
}

/// Against a real PostgreSQL, only when `BICRAFT_POSTGRESQL_TEST_SERVER` (host or host:port) and
/// `BICRAFT_POSTGRESQL_USER` / `BICRAFT_POSTGRESQL_PASSWORD` are set; optionally
/// `BICRAFT_POSTGRESQL_TEST_DATABASE` (default `postgres`) and the settings of
/// [`Settings::from_env`] (`BICRAFT_POSTGRESQL_TRUST_SERVER_CERTIFICATE=1` for a self-signed
/// certificate, `BICRAFT_POSTGRESQL_ENCRYPT=0` for a server without TLS). It creates the table
/// `public.bicraft_live_types` in that database and drops it at the end: point it at a test
/// database.
#[test]
fn real_server_opt_in() {
    let Ok(server) = std::env::var("BICRAFT_POSTGRESQL_TEST_SERVER") else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER is unset; the real PostgreSQL test is skipped");
        return;
    };
    let (Ok(user), Ok(password)) = (
        std::env::var(bicraft_postgres::USER_ENV),
        std::env::var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_USER / _PASSWORD are unset; the real PostgreSQL test is skipped");
        return;
    };
    let db = std::env::var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|_| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let open = |query: Option<&str>| {
        let mut args = vec![Arg::Text(server.clone()), Arg::Text(db.clone())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("PostgreSQL.Database", &args).unwrap()
    };
    let values = "1::int2 AS s, 2::int4 AS i, 3000000000::int8 AS b, 12.3400::numeric AS n, \
                  -0.000120::numeric AS n2, 123456789012345678901234567890.5::numeric AS n3, 0.5::float4 AS r, \
                  0.25::float8 AS d, true AS t, 'é'::text AS x, 'v'::varchar(5) AS v, 'c'::char(3) AS c, \
                  DATE '2026-12-02' AS dt, DATE '1999-12-31' AS dt0, TIMESTAMP '2026-12-02 10:20:30.123' AS ts, \
                  TIMESTAMPTZ '2026-12-02 10:20:30+02' AS tz, TIME '10:20:30.5' AS tm, \
                  'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid AS u, '\\x00ff'::bytea AS by, \
                  '{\"a\": 1}'::json AS j, '{\"a\": 1}'::jsonb AS jb, NULL::int4 AS z, \
                  '1 day'::interval AS iv";
    // a table of every type, created by a native query (several statements in one simple query)
    let setup = format!(
        "DROP TABLE IF EXISTS public.bicraft_live_types; CREATE TABLE public.bicraft_live_types AS SELECT {values}; SELECT 1 AS ok"
    );
    open(Some(&setup)).fetch(&RemoteQuery::default(), 1).unwrap();
    // text format: a native query (simple query)
    let text = open(Some("SELECT * FROM public.bicraft_live_types"))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    // binary format: the table through navigation (extended query)
    let mut nav = open(None);
    let table = RemoteQuery {
        table: vec!["public.bicraft_live_types".into()],
        ..RemoteQuery::default()
    };
    let binary = nav.fetch(&table, 10).unwrap();
    assert_eq!(text.columns, binary.columns);
    let a: Vec<RemoteValue> = text.rows[0].iter().map(utc).collect();
    let b: Vec<RemoteValue> = binary.rows[0].iter().map(utc).collect();
    for ((x, y), c) in a.iter().zip(&b).zip(&text.columns) {
        assert_eq!(x, y, "column {}", c.name);
    }
    eprintln!(
        "columns: {:?}",
        text.columns.iter().map(|c| (&c.name, c.ty)).collect::<Vec<_>>()
    );
    eprintln!("row: {:?}", binary.rows[0]);
    // folded steps through the evaluator
    let m = format!(
        "let S = PostgreSQL.Database(\"{server}\", \"{db}\"), T = S{{[Schema=\"public\",Item=\"bicraft_live_types\"]}}[Data], \
         F = Table.SelectRows(T, each [i] = 2 and [x] = \"é\" and [dt] >= #date(2026, 1, 1)), \
         C = Table.SelectColumns(F, {{\"i\", \"b\", \"x\"}}) in C"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "b"), [CellValue::Int(3_000_000_000)]);
    let native = nav
        .native(&RemoteQuery {
            columns: Some(vec!["i".into()]),
            limit: Some(1),
            ..table.clone()
        })
        .unwrap();
    eprintln!("native: {native:?}");
    open(Some("DROP TABLE public.bicraft_live_types; SELECT 1 AS ok"))
        .fetch(&RemoteQuery::default(), 1)
        .unwrap();
}

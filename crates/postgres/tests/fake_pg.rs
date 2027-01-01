//! The PostgreSQL connector end to end against the scripted fake server (src/fake.rs): TLS after
//! `SSLRequest`, the sign-in methods, navigation, folding into the SELECT sent, binary and text
//! values, native queries, errors as M errors, hostile answers. No real PostgreSQL is needed;
//! `real_server_opt_in` runs against one only when `BICRAFT_POSTGRESQL_TEST_SERVER` is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, ColumnChunks, ConnectErrorKind, Connector, Handed, Literal, Pred, RemoteQuery, RemoteValue,
};
use bicraft_data::m::folding::{Folding, probe};
use bicraft_data::m::load_m_with;
use bicraft_data::wire::fake::cancelled_after;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_postgres::fake::{self, FakeServer, Method, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Credential, Password, Pool, PostgresConnector, Settings, sql, tls};

#[path = "fake_pg/data_virtuality.rs"]
mod data_virtuality;
#[path = "fake_pg/netezza.rs"]
mod netezza;

#[path = "../../../testsupport/folding.rs"]
mod folding;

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

/// Azure Database for PostgreSQL (G21): `AzurePostgreSQL.Database` runs as `PostgreSQL.Database`
/// over TLS, a `user@server` login goes as typed, and an Azure server (by its function or its
/// `*.postgres.database.azure.com` name) is never reached without TLS: no password, hash or
/// login goes out in clear.
#[test]
fn azure_servers_run_over_tls_only() {
    let srv = fake::start(Script {
        method: Method::Cleartext,
        ..Script::new("reader@pg-shop", PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!(
        "Table.RemoveColumns(AzurePostgreSQL.Database(\"{}\", \"sales\"){{[Schema=\"public\",Item=\"orders\"]}}[Data], {{\"raw\"}})",
        srv.server()
    );
    let t = load_m_with(&q, &options(&connector("reader@pg-shop", PASSWORD))).unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(
        srv.seen().logins,
        [("reader@pg-shop".to_string(), "sales".to_string(), true)]
    );
    // TLS turned off on the server and in bicraft: refused before any connection
    let plain_srv = start(Method::Md5, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let port = plain_srv.port;
    for q in [
        format!(
            "PostgreSQL.Database(\"pg-shop.postgres.database.azure.com:{port}\", \"sales\", [Query=\"SELECT 1\"])"
        ),
        format!(
            "AzurePostgreSQL.Database(\"{}\", \"sales\", [Query=\"SELECT 1\"])",
            plain_srv.server()
        ),
    ] {
        let e = load_m_with(&q, &options(&connector_with(USER, PASSWORD, plain.clone()))).unwrap_err();
        assert!(e.to_string().contains("encrypted connections only"), "{q}: {e}");
    }
    assert!(plain_srv.seen().logins.is_empty() && plain_srv.seen().auth.is_empty());
}

/// Azure HorizonDB (G21): `AzureHorizonDB.Database` lists the database's tables and views as
/// `PostgreSQL.Database` does and loads one through the Navigator's query, signing in with
/// SCRAM-SHA-256 over TLS; its one documented option (`CommandTimeout`) passes, PostgreSQL's
/// `Query` is refused, and a HorizonDB server (by its function or its `*.horizondb.azure.com`
/// name) is never reached without TLS.
#[test]
fn azure_horizondb_runs_as_postgresql_over_tls_only() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let source = format!(
        "AzureHorizonDB.Database(\"{}\", \"sales\", [CommandTimeout=#duration(0, 0, 5, 0)])",
        srv.server()
    );
    let nav = load_m_with(
        &format!("Table.RemoveColumns({source}, {{\"Data\"}})"),
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&nav, "Name"),
        [
            CellValue::Text("public.orders".into()),
            CellValue::Text("public.recent".into()),
            CellValue::Text("sales.targets".into())
        ]
    );
    let m = format!(
        "let\n    Source = {source},\n    public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data],\n    \
         Kept = Table.RemoveColumns(public_orders, {{\"raw\"}})\nin\n    Kept"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(t.row_count(), 2);
    assert!(srv.seen().logins.iter().all(|(_, db, tls)| db == "sales" && *tls));
    assert!(
        srv.seen().auth.iter().all(|a| a == "ok Scram"),
        "{:?}",
        srv.seen().auth
    );
    let e = load_m_with(
        &format!(
            "AzureHorizonDB.Database(\"{}\", \"sales\", [Query=\"SELECT 1\"])",
            srv.server()
        ),
        &options(&c),
    )
    .unwrap_err();
    assert!(e.to_string().contains("CommandTimeout only"), "{e}");
    // TLS turned off in bicraft: refused before any connection, by function or by name
    let plain_srv = start(Method::Md5, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let port = plain_srv.port;
    for q in [
        format!("AzureHorizonDB.Database(\"{}\", \"sales\")", plain_srv.server()),
        format!(
            "PostgreSQL.Database(\"shop.rw.abc123.westeurope.horizondb.azure.com:{port}\", \"sales\", [Query=\"SELECT 1\"])"
        ),
    ] {
        let e = load_m_with(&q, &options(&connector_with(USER, PASSWORD, plain.clone()))).unwrap_err();
        assert!(e.to_string().contains("encrypted connections only"), "{q}: {e}");
    }
    assert!(plain_srv.seen().logins.is_empty() && plain_srv.seen().auth.is_empty());
}

/// The fake `dev` database of an Amazon Redshift server: Redshift's listing (`SVV_TABLES`), the
/// orders table's columns and, for any statement folded over it, its id and city.
fn redshift_answer(q: &str) -> Reply {
    match q {
        s if s == sql::REDSHIFT_OBJECTS => Reply::rows(
            &[
                ("table_schema", oid::TEXT),
                ("table_name", oid::TEXT),
                ("table_type", oid::TEXT),
            ],
            &[
                &[Some("public"), Some("orders"), Some("BASE TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
                &[Some("spectrum"), Some("events"), Some("EXTERNAL TABLE")],
            ],
        ),
        s if s == sql::columns(ORDERS) => orders(),
        s if s.starts_with("SELECT \"id\", \"city\" FROM \"public\".\"orders\"") => Reply::rows(
            &[("id", oid::INT4), ("city", oid::TEXT)],
            &[&[Some("1"), Some("a\\b")]],
        ),
        _ => Reply::Error("42P01".into(), format!("relation in `{q}` does not exist")),
    }
}

/// Amazon Redshift (G21): `AmazonRedshift.Database` navigates by schema then table (`Name`), as
/// Power Query's connector writes, over TLS; a folded filter is sent in Redshift's dialect (a
/// date cast from text, a backslash as `CHR(92)`, text through the `COLLATE` function: never
/// `make_date`, `COLLATE "C"` or `E'…'`), every value asked for in text format; and a Redshift
/// server is never reached without TLS.
#[test]
fn amazon_redshift_runs_over_tls_in_its_dialect() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(redshift_answer))).unwrap();
    let c = connector(USER, PASSWORD);
    let source = format!(
        "AmazonRedshift.Database(\"{}\", \"dev\", [Implementation=\"2.0\"])",
        srv.server()
    );
    let schemas = load_m_with(
        &format!("Table.RemoveColumns({source}, {{\"Data\"}})"),
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&schemas, "Name"),
        [
            CellValue::Text("public".into()),
            CellValue::Text("spectrum".into())
        ]
    );
    let m = format!(
        "let\n    Source = {source},\n    public = Source{{[Name=\"public\"]}}[Data],\n    \
         orders1 = public{{[Name=\"orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(orders1, each [day] >= #date(2026, 1, 1) and [city] = \"a\\b\"),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"city\"}})\nin\n    Cols"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "city"), [CellValue::Text("a\\b".into())]);
    let seen = srv.seen();
    assert!(
        seen.logins.iter().all(|(_, d, tls)| d == "dev" && *tls),
        "{:?}",
        seen.logins
    );
    let sent = seen.prepared.last().cloned().unwrap_or_default();
    assert!(
        sent.contains("CAST('2026-01-01' AS DATE)")
            && sent.contains("COLLATE(\"city\", 'case_sensitive') = ('a' || CHR(92) || 'b')"),
        "{sent}"
    );
    for gated in ["make_date", "COLLATE \"C\"", "E'"] {
        assert!(
            seen.prepared.iter().all(|q| !q.contains(gated)),
            "{gated}: {sent}"
        );
    }
    assert!(
        seen.formats.iter().flatten().all(|f| *f == 0),
        "{:?}",
        seen.formats
    );
    // TLS off in bicraft: refused before any connection, by function or by host name
    let plain_srv = start(Method::Md5, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let port = plain_srv.port;
    for q in [
        format!("AmazonRedshift.Database(\"{}\", \"dev\")", plain_srv.server()),
        format!(
            "PostgreSQL.Database(\"shop.ab12.eu-west-1.redshift.amazonaws.com:{port}\", \"dev\", [Query=\"SELECT 1\"])"
        ),
        format!(
            "AmazonRedshift.Database(\"wg.1234.us-east-1.redshift-serverless.amazonaws.com:{port}\", \"dev\")"
        ),
    ] {
        let e = load_m_with(&q, &options(&connector_with(USER, PASSWORD, plain.clone()))).unwrap_err();
        assert!(e.to_string().contains("encrypted connections only"), "{q}: {e}");
    }
    assert!(plain_srv.seen().logins.is_empty() && plain_srv.seen().auth.is_empty());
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

/// A server that sends its answer one byte at a time, each well within the read timeout, is
/// stopped by the statement's command timeout instead of holding the query.
#[test]
fn a_slow_drip_answer_stops_at_the_command_timeout() {
    let srv = fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(|q| answer(q.split(" /*").next().unwrap_or(q))),
    ))
    .unwrap();
    let port = bicraft_data::wire::fake::drip_proxy(srv.port, 16 << 10, Duration::from_millis(20)).unwrap();
    let c = connector_with(
        USER,
        PASSWORD,
        Settings {
            command_timeout: Duration::from_secs(1),
            ..trusted()
        },
    );
    let padded = format!(
        "SELECT 42 AS n, 'é' AS t, now() AS ts /* {} */",
        "x".repeat(32 << 10)
    );
    let args = [
        Arg::Text(format!("127.0.0.1:{port}")),
        Arg::Text("sales".into()),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("PostgreSQL.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

/// A statement whose command is cancelled is cancelled on its server, by the key it gave at sign-in and as
/// encrypted as the statement was; one that ends by itself is not.
#[test]
fn a_cancelled_statement_is_cancelled_on_its_server() {
    for tls in [true, false] {
        let srv = fake::start(Script {
            tls,
            endless: Some("pg_sleep".into()),
            ..Script::new(USER, PASSWORD, Arc::new(answer))
        })
        .unwrap();
        let settings = Settings {
            encrypt: tls,
            ..trusted()
        };
        let c = connector_with(USER, PASSWORD, settings);
        let fetch = |sql: &str| {
            let args = [
                Arg::Text(srv.server()),
                Arg::Text("sales".into()),
                Arg::Record(vec![("Query".into(), Arg::Text(sql.into()))]),
            ];
            let mut s = c.open("PostgreSQL.Database", &args)?;
            s.fetch(&RemoteQuery::default(), 10)
        };
        assert!(fetch("SELECT 42 AS n, 'é' AS t, now() AS ts").is_ok());
        assert!(srv.seen().cancels.is_empty());
        let (r, on) = cancelled_after(Duration::from_millis(300), || fetch("SELECT pg_sleep(3600)"));
        assert!(r.unwrap_err().message.contains("cancelled by the client"));
        assert!(on < Duration::from_secs(2), "{on:?}");
        // (asked again: this server says nothing of it)
        let cancels = srv.seen().cancels;
        assert!(!cancels.is_empty());
        for c in cancels {
            assert_eq!(c, (vec![0, 0, 0, 1, 0, 0, 0, 2], tls));
        }
    }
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

/// Sources of one question, each with a connector of its own, ask the server for a table once between them; an error is
/// asked again, and another account asks for itself.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = start(Method::Scram, true);
    let told = bicraft_data::told::Told::default();
    let read = |password: &str, told: Option<&bicraft_data::told::Told>, table: &str| {
        let p = password.to_string();
        let c = PostgresConnector::new(
            Arc::new(move |_| {
                Ok(Credential {
                    user: USER.into(),
                    password: Password::new(&p),
                })
            }),
            trusted(),
        )
        .with_told(told.cloned());
        let args = [Arg::Text(srv.server()), Arg::Text("sales".into())];
        let mut source = c.open("PostgreSQL.Database", &args).unwrap();
        let q = RemoteQuery {
            table: vec![table.into()],
            ..RemoteQuery::default()
        };
        source.fetch(&q, 10).map(|r| r.rows.len())
    };
    let sent = |f: &dyn Fn()| {
        let asked = || srv.seen().queries.len() + srv.seen().prepared.len();
        let before = asked();
        f();
        asked() - before
    };
    let rows = read(PASSWORD, None, "public.orders").unwrap();
    let alone = sent(&|| assert_eq!(read(PASSWORD, None, "public.orders").unwrap(), rows));
    let first = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "public.orders").unwrap(), rows));
    assert_eq!(first, alone);
    let next = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "public.orders").unwrap(), rows));
    assert_eq!(next, 1, "the rows alone");
    // (the list of the tables is known, the columns are not there)
    for _ in 0..2 {
        let failed = sent(&|| assert!(read(PASSWORD, Some(&told), "public.recent").is_err()));
        assert_eq!(failed, 1);
    }
    let e = read("not-the-password", Some(&told), "public.orders").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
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
    const N: usize = bicraft_data::connect::CHUNK_ROWS * 3 + 7;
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
        assert_eq!(direct.row_count(), bicraft_data::connect::CHUNK_ROWS * 3 + 7);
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
    assert_eq!(
        sizes.iter().sum::<usize>(),
        bicraft_data::connect::CHUNK_ROWS * 3 + 7
    );
    assert!(
        sizes
            .iter()
            .all(|n| *n > 0 && *n <= bicraft_data::connect::CHUNK_ROWS)
    );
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

/// G855: a query that ends with a type step is streamed, and loads what the evaluator loads: every type to
/// every other, numbers no currency holds or rounds, texts that are no number, blanks, another culture.
#[test]
fn a_type_step_over_a_table_is_streamed_and_loads_as_the_general_path() {
    let srv = fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(|q: &str| {
            if q == sql::OBJECTS {
                let columns = ["nspname", "relname", "relkind"].map(|n| (n, oid::TEXT));
                return Reply::rows(&columns, &[&[Some("public"), Some("g139"), Some("r")]]);
            }
            let Reply::Rows { columns, mut rows } = g139() else {
                return answer(q);
            };
            rows.truncate(1_200);
            Reply::Rows { columns, rows }
        }),
    ))
    .unwrap();
    let opts = options(&connector(USER, PASSWORD));
    let table = format!(
        "PostgreSQL.Database(\"{}\", \"sales\"){{[Schema=\"public\",Item=\"g139\"]}}[Data]",
        srv.server()
    );
    let show =
        |c: &bicraft_data::ColumnData, kind| format!("{} {:?} {kind:?} {:?}", c.name, c.data_type, c.values);
    let names = [
        "id", "big", "qty", "amount", "city", "code", "day", "at", "ratio", "flag", "tag", "stamp", "doc",
    ];
    let types = [
        "Currency.Type",
        "Int64.Type",
        "type number",
        "Percentage.Type",
        "type text",
        "type date",
        "type datetime",
        "type logical",
    ];
    // each column to a type of its own, and to each type in turn
    for turn in 0..types.len() {
        let list: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, n)| format!("{{\"{n}\", {}}}", types[(i + turn) % types.len()]))
            .collect();
        let culture = if turn % 2 == 0 { "" } else { ", \"fr-FR\"" };
        let step = |of: &str| {
            format!(
                "let t = {table}, k = Table.TransformColumnTypes({of}, {{{}}}{culture}) in k",
                list.join(", ")
            )
        };
        let whole = load_m_with(&step("Table.Buffer(t)"), &opts).unwrap();
        let mut got: Vec<bicraft_data::ColumnData> = Vec::new();
        let mut take = |c: bicraft_data::Chunk| {
            let t = c.into_table()?;
            if got.is_empty() {
                got = t.columns().to_vec();
            } else {
                for (g, c) in got.iter_mut().zip(t.columns()) {
                    g.values.extend(c.values.iter().cloned());
                }
            }
            Ok(())
        };
        let read = bicraft_data::m::load_m_chunks(&step("t"), &opts, &mut take).unwrap();
        let bicraft_data::m::Chunked::Streamed { columns, rows } = read else {
            panic!("turn {turn}: evaluated whole");
        };
        assert_eq!(rows, 1_200);
        for (i, (g, w)) in got.iter().zip(whole.columns()).enumerate() {
            assert!(
                show(g, columns.date_kind(i)) == show(w, whole.date_kind(i)),
                "turn {turn}: {} {}",
                w.name,
                list[i]
            );
        }
        assert_eq!(got.len(), whole.columns().len());
    }
    // a column that is not there is the evaluator's to report
    let missing = format!("let t = {table} in Table.TransformColumnTypes(t, {{{{\"none\", type text}}}})");
    let mut ignore = |_: bicraft_data::Chunk| Ok(());
    let said = bicraft_data::m::load_m_chunks(&missing, &opts, &mut ignore).unwrap_err();
    assert_eq!(said, load_m_with(&missing, &opts).unwrap_err());
}

/// An answer of many rows, which several threads decode, ends as one decoded in turn: with the error of
/// a row far into it, at the cap, or when the receiver refuses a chunk; the connection is used again
/// where it was.
#[test]
fn many_rows_end_as_those_read_in_turn() {
    const CHUNK: usize = bicraft_data::connect::CHUNK_ROWS;
    const N: usize = CHUNK * 3;
    let srv = fake::start(Script {
        method: Method::Scram,
        tls: true,
        ..Script::new(
            USER,
            PASSWORD,
            Arc::new(|q: &str| {
                if q == sql::OBJECTS {
                    return Reply::rows(
                        &[
                            ("nspname", oid::NAME),
                            ("relname", oid::NAME),
                            ("relkind", oid::TEXT),
                        ],
                        &[
                            &[Some("public"), Some("late"), Some("r")],
                            &[Some("public"), Some("many"), Some("r")],
                        ],
                    );
                }
                let bad = q.contains("\"late\"");
                if !bad && !q.contains("\"many\"") {
                    return answer(q);
                }
                let id = "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11";
                Reply::Rows {
                    columns: vec![("n".into(), oid::INT4), ("id".into(), oid::UUID)],
                    rows: (0..N)
                        .map(|i| {
                            let id = if bad && i > CHUNK * 2 { "a0" } else { id };
                            vec![Some(i.to_string()), Some(id.to_string())]
                        })
                        .collect(),
                }
            }),
        )
    })
    .unwrap();
    let table = |name: &str| RemoteQuery {
        table: vec![format!("public.{name}")],
        ..RemoteQuery::default()
    };
    for (name, cap, kind) in [
        ("late", N, ConnectErrorKind::DataSource),
        ("many", N - 1, ConnectErrorKind::Limit),
    ] {
        let mut s = source(&srv, None);
        let rows = s.fetch_chunked(&table(name), cap, &mut |_| Ok(())).unwrap_err();
        let mut s = source(&srv, None);
        let mut ignore = |_: Handed| Ok(());
        let mut out = ColumnChunks::new(1 << 20, &mut ignore);
        let columns = s.fetch_columns(&table(name), cap, &mut out).unwrap_err();
        assert_eq!(
            (columns.kind, &columns.message),
            (rows.kind, &rows.message),
            "{name}"
        );
        assert_eq!(columns.kind, kind, "{name}");
        assert!(kind != ConnectErrorKind::DataSource || columns.message.contains("`id`"));
        assert_eq!(s.fetch(&table("many"), N).unwrap().rows.len(), N);
    }
    // every row once and in order, up to the chunk refused
    let mut s = source(&srv, None);
    let mut next = 0usize;
    let mut take = |h: Handed| {
        let Handed::Columns(c) = h else { return Ok(()) };
        next += c.row_count();
        if next > CHUNK * 2 {
            return Err(bicraft_data::connect::ConnectError::new(
                ConnectErrorKind::Network,
                "no",
            ));
        }
        Ok(())
    };
    let mut out = ColumnChunks::new(1 << 20, &mut take);
    let refused = s.fetch_columns(&table("many"), N, &mut out).unwrap_err();
    assert_eq!(refused.message, "no");
    assert!(out.failed());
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

/// No PostgreSQL text holds a NUL character: a comparison with one is the evaluator's, not a
/// statement the connector cannot write.
#[test]
fn a_comparison_with_a_nul_character_is_not_folded() {
    let args = [Arg::Text("pg.example.com".into()), Arg::Text("sales".into())];
    let source = connector(USER, PASSWORD)
        .open("PostgreSQL.Database", &args)
        .unwrap();
    let list = |texts: &[&str]| Pred::In {
        column: "city".into(),
        values: texts.iter().map(|t| Literal::Text((*t).into())).collect(),
    };
    assert!(source.folds_filter(&list(&["Paris", "\\"])));
    assert!(!source.folds_filter(&Pred::And(vec![list(&["Paris"]), list(&["Paris", "a\0"])])));
}

/// G482: texts a nondeterministic collation finds equal (`word`, the second column) are told apart:
/// M groups and filters them itself, a DirectQuery visual under `COLLATE "C"`. A server that
/// refuses the listing that says so is asked the plain one.
#[test]
fn texts_equal_under_their_collation_are_told_apart() {
    for refused in [false, true] {
        let srv = fake::start(Script::new(
            USER,
            PASSWORD,
            Arc::new(move |q: &str| match q {
                s if s == sql::OBJECTS && refused => {
                    Reply::Error("42883".into(), "function to_jsonb(record) does not exist".into())
                }
                s if s == sql::OBJECTS || s == sql::PLAIN_OBJECTS => {
                    let loose = (s == sql::OBJECTS).then_some("2");
                    let columns = ["nspname", "relname", "relkind", "loose"].map(|n| (n, oid::TEXT));
                    Reply::rows(&columns, &[&[Some("public"), Some("words"), Some("r"), loose]])
                }
                _ => Reply::rows(&[("id", oid::INT8), ("word", oid::TEXT), ("tag", oid::TEXT)], &[]),
            }),
        ))
        .unwrap();
        let c = connector(USER, PASSWORD);
        let sent = |body: &str, stored_text: bool| {
            let words = format!(
                "PostgreSQL.Database(\"{}\", \"sales\"){{[Schema=\"public\",Item=\"words\"]}}[Data]",
                srv.server()
            );
            let opts = SourceOptions {
                stored_text,
                ..options(&c)
            };
            let p = probe(&body.replace('@', &words), &opts).unwrap();
            (p.folding == Folding::Folded).then(|| p.native.unwrap())
        };
        let groups =
            |key: &str| format!("Table.Group(@, {{\"{key}\"}}, {{{{\"n\", each Table.RowCount(_)}}}})");
        let filter = "Table.SelectRows(@, each [word] = \"a\")";
        assert!(sent(&groups("tag"), false).is_some());
        assert_eq!(sent(&groups("word"), false).is_some(), refused);
        assert_eq!(sent(filter, false).is_some(), refused);
        let grouped = sent(&groups("word"), true).unwrap();
        assert_eq!(
            grouped.contains("GROUP BY \"word\" COLLATE \"C\""),
            !refused,
            "{grouped}"
        );
        assert!(
            sent(filter, true)
                .unwrap()
                .contains("\"word\" COLLATE \"C\" = 'a'")
        );
    }
}

/// G482: the same of a statement of the user's own that later steps fold over: the server is asked which columns such a
/// collation orders.
#[test]
fn texts_of_a_native_query_are_told_apart() {
    for loose in [true, false] {
        let srv = fake::start(Script::new(
            USER,
            PASSWORD,
            Arc::new(move |q: &str| match q {
                sql::LOOSE_COLUMNS => {
                    // (the fake says each column by its place, of the table 0)
                    let rows: &[&[Option<&str>]] = if loose { &[&[Some("0"), Some("2")]] } else { &[] };
                    Reply::rows(&[("t", oid::TEXT), ("c", oid::TEXT)], rows)
                }
                _ => Reply::rows(&[("id", oid::INT8), ("word", oid::TEXT), ("tag", oid::TEXT)], &[]),
            }),
        ))
        .unwrap();
        let c = connector(USER, PASSWORD);
        let folds = |body: &str| {
            let query = format!(
                "Value.NativeQuery(PostgreSQL.Database(\"{}\", \"sales\"), \"SELECT * FROM words\", null, \
                 [EnableFolding = true])",
                srv.server()
            );
            let p = probe(&body.replace('@', &query), &options(&c)).unwrap();
            p.folding == Folding::Folded
        };
        let groups =
            |key: &str| format!("Table.Group(@, {{\"{key}\"}}, {{{{\"n\", each Table.RowCount(_)}}}})");
        assert!(folds(&groups("tag")) && folds(&groups("id")));
        assert_eq!(folds(&groups("word")), !loose);
        assert_eq!(folds("Table.SelectRows(@, each [word] = \"a\")"), !loose);
    }
}

/// The same on the server of [`real_server_opt_in`]: steps over a statement of the user's own give what they give over its
/// rows, whether a column is a table's or computed.
#[test]
fn steps_over_a_native_query_of_a_real_server_are_those_of_its_rows() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let run = |statement: &str| {
        let query = Arg::Record(vec![(
            "Query".into(),
            Arg::Text(format!("{statement}; SELECT 1 AS ok")),
        )]);
        let args = [Arg::Text(server.clone()), Arg::Text(db.clone()), query];
        let mut source = c.open("PostgreSQL.Database", &args).unwrap();
        source.fetch(&RemoteQuery::default(), 1).unwrap();
    };
    run(
        "DROP TABLE IF EXISTS bicraft_loose; DROP COLLATION IF EXISTS bicraft_loose_ci; \
         CREATE COLLATION bicraft_loose_ci (provider = icu, locale = 'und-u-ks-level2', deterministic = false); \
         CREATE TABLE bicraft_loose (id int, word text COLLATE bicraft_loose_ci, tag text); \
         INSERT INTO bicraft_loose VALUES (1, 'a', 'x'), (2, 'A', 'X'), (3, 'b', 'x'), (4, NULL, NULL), (5, 'B', 'x')",
    );
    let native = format!(
        "Value.NativeQuery(PostgreSQL.Database(\"{server}\", \"{db}\"), \"SELECT id, word, word || '' AS made, tag \
         FROM bicraft_loose\", null, [EnableFolding = true])"
    );
    let shown = |m: &str| match load_m_with(m, &options(&c)) {
        Ok(t) => {
            let rows = (0..t.row_count()).map(|r| {
                let cells = t.columns().iter().map(|c| format!("{:?}", c.values[r]));
                cells.collect::<Vec<_>>().join(" ")
            });
            let mut rows: Vec<String> = rows.collect();
            rows.sort();
            rows.join("\n")
        }
        Err(e) => e.to_string(),
    };
    let mut wrong = Vec::new();
    for column in ["word", "made", "tag"] {
        for step in [
            "Table.Group(T, {\"$\"}, {{\"n\", each Table.RowCount(_)}})",
            "Table.Distinct(Table.SelectColumns(T, {\"$\"}))",
            "Table.SelectRows(T, each [$] = \"a\" or [$] = \"x\")",
            "Table.SelectRows(T, each List.Contains({\"a\", \"X\"}, [$]))",
        ] {
            let of = |t: &str| shown(&format!("let T = {t} in {}", step.replace('$', column)));
            let (folded, rows) = (of(&native), of(&format!("Table.Buffer({native})")));
            if folded != rows {
                wrong.push(format!("{column} {step}\n folded\n{folded}\n rows\n{rows}"));
            }
        }
    }
    let step = format!("Table.Group({native}, {{\"tag\"}}, {{{{\"n\", each Table.RowCount(_)}}}})");
    let folds = probe(&step, &options(&c)).unwrap().folding == Folding::Folded;
    run("DROP TABLE bicraft_loose; DROP COLLATION bicraft_loose_ci");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(folds, "a column of the usual collation is grouped at the source");
}

/// Behind a pooler that gives its connections to one client after another, a load signs in and reads the rows of its own
/// statement, never those of the statement somebody else left there.
#[test]
fn a_pooler_that_shares_its_connections_gives_the_rows_asked_for() {
    let theirs = |q: &str| match q {
        "SELECT 'somebody else' AS theirs" => {
            Reply::rows(&[("theirs", oid::TEXT)], &[&[Some("somebody else")]])
        }
        q => answer(q),
    };
    let srv = fake::start(Script {
        pooler: true,
        ..Script::new(USER, PASSWORD, Arc::new(theirs))
    })
    .unwrap();
    let t = load(&srv, "\nin\n    public_orders").unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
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

/// G482: random queries over difficult tables give, folded, what they give over the rows imported,
/// on the server and database of [`real_server_opt_in`], where it makes and drops the tables
/// `public.bicraft_fold_a`, `_b` and `_c` and the collation `public.bicraft_fold_ci`.
#[test]
fn folded_queries_of_a_real_server_are_those_of_its_rows_imported() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let run = |statement: &str| {
        let query = Arg::Text(format!("{statement}; SELECT 1 AS ok"));
        let args = [
            Arg::Text(server.clone()),
            Arg::Text(db.clone()),
            Arg::Record(vec![("Query".into(), query)]),
        ];
        let mut source = c.open("PostgreSQL.Database", &args).unwrap();
        if let Err(e) = source.fetch(&RemoteQuery::default(), 1) {
            panic!("{statement}: {}", e.message);
        }
    };
    folding::check(&folding::Server {
        dialect: folding::Dialect::Postgres,
        options: options(&c),
        source: format!("PostgreSQL.Database(\"{server}\", \"{db}\")"),
        table: &|t| format!("Source{{[Schema=\"public\",Item=\"{t}\"]}}[Data]"),
        name: &|t| format!("public.{t}"),
        run: &run,
    });
}

// ---------------------------------------------------------------------------------------------
// Vertica (G21): `Vertica.Database` over Vertica's derivative of the protocol, against the fake's
// Vertica mode.

/// The columns of `public.orders` on the fake Vertica server (PostgreSQL types, written as
/// Vertica's type ids by the fake).
fn vertica_orders_columns() -> Vec<(&'static str, u32)> {
    vec![
        ("id", oid::INT8),
        ("day", oid::DATE),
        ("amount", oid::NUMERIC),
        ("city", oid::VARCHAR),
        ("stamp", oid::TIMESTAMPTZ),
        ("raw", oid::BYTEA),
        ("flag", oid::BOOL),
        ("ratio", oid::FLOAT8),
    ]
}

fn vertica_orders() -> Reply {
    Reply::rows(
        &vertica_orders_columns(),
        &[
            &[
                Some("1"),
                Some("2026-01-05"),
                Some("12.50"),
                Some("Paris"),
                Some("2026-12-02 13:45:30.25+00"),
                Some("a\\\\\\000\\377"),
                Some("t"),
                Some("0.5"),
            ],
            &[
                Some("2"),
                Some("1999-12-31"),
                Some("-3.25"),
                None,
                None,
                None,
                Some("f"),
                None,
            ],
        ],
    )
}

/// The fake `vdb` database of a Vertica server: Vertica's catalogue listing, the orders table's
/// columns (no rows: `LIMIT 0`) and rows, a statement folded over it (its id and city), a table
/// whose description answers endless rows, and an error for anything else.
fn vertica_answer(q: &str) -> Reply {
    match q {
        s if s == sql::VERTICA_OBJECTS => Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("?column?", oid::VARCHAR),
            ],
            &[
                &[Some("public"), Some("orders"), Some("TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
                &[Some("public"), Some("endless"), Some("TABLE")],
                &[Some("store"), Some("items"), Some("TABLE")],
            ],
        ),
        s if s == sql::columns(ORDERS) => match vertica_orders() {
            Reply::Rows { columns, .. } => Reply::Rows {
                columns,
                rows: Vec::new(),
            },
            other => other,
        },
        // every column, or some of them, in the order the statement names them
        s if s.starts_with("SELECT \"") && s.ends_with(&format!(" FROM {ORDERS}")) => {
            let list = s
                .trim_start_matches("SELECT ")
                .trim_end_matches(&format!(" FROM {ORDERS}"));
            let Reply::Rows { columns, rows } = vertica_orders() else {
                unreachable!()
            };
            let picked: Vec<usize> = list
                .split(", ")
                .filter_map(|c| columns.iter().position(|(n, _)| format!("\"{n}\"") == c))
                .collect();
            Reply::Rows {
                columns: picked.iter().map(|i| columns[*i].clone()).collect(),
                rows: rows
                    .iter()
                    .map(|r| picked.iter().map(|i| r[*i].clone()).collect())
                    .collect(),
            }
        }
        s if s.starts_with("SELECT \"id\", \"city\" FROM \"public\".\"orders\"") => Reply::rows(
            &[("id", oid::INT8), ("city", oid::VARCHAR)],
            &[&[Some("1"), Some("a\\b")]],
        ),
        // a server that answers a description with rows, without end
        s if s == sql::columns("\"public\".\"endless\"") => {
            let mut out = fake::vertica_row_description(&[("n".into(), oid::INT8)]);
            for _ in 0..200_000 {
                out.extend(fake::data_row(&[Some(b"1".to_vec())]));
            }
            Reply::Raw(out)
        }
        _ => Reply::Error("42V01".into(), format!("Relation in `{q}` does not exist")),
    }
}

fn vertica_server(method: Method, tls: bool) -> FakeServer {
    fake::start(Script {
        method,
        tls,
        vertica: true,
        ..Script::new(USER, PASSWORD, Arc::new(vertica_answer))
    })
    .unwrap()
}

fn vertica_connector(password: &str, settings: Settings) -> Arc<PostgresConnector> {
    let p = password.to_string();
    Arc::new(PostgresConnector::vertica(
        Arc::new(move |_| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

/// `Vertica.Database` navigated by schema then table (`Name`, `Kind`), as an ODBC-based
/// connector's Navigator writes it.
fn vertica_m(srv: &FakeServer, body: &str) -> String {
    format!(
        "let\n    Source = Vertica.Database(\"{}\", \"vdb\"),\n    \
         public_Schema = Source{{[Name=\"public\",Kind=\"Schema\"]}}[Data],\n    \
         orders_Table = public_Schema{{[Name=\"orders\",Kind=\"Table\"]}}[Data]{body}",
        srv.server()
    )
}

/// Vertica (G21): Vertica's startup message (the fixed version 3.5, the version asked for, each
/// statement committing, no complex types), its SHA-512 sign-in over TLS, the schemas then the
/// tables of its catalogue, a table read from Vertica's row descriptions and text values, a filter
/// folded in Vertica's dialect (a date cast from text, a backslash as `CHR(92)`, the column as it
/// is), a sort left to the evaluator, simple queries only.
#[test]
fn vertica_navigates_signs_in_and_reads_text_values() {
    let srv = vertica_server(Method::Sha512, true);
    let c = vertica_connector(PASSWORD, trusted());
    let schemas = load_m_with(
        &format!(
            "Table.RemoveColumns(Vertica.Database(\"{}\", \"vdb\"), {{\"Data\"}})",
            srv.server()
        ),
        &options(&c),
    )
    .unwrap();
    assert_eq!(
        col(&schemas, "Name"),
        [CellValue::Text("public".into()), CellValue::Text("store".into())]
    );
    assert_eq!(col(&schemas, "Kind")[0], CellValue::Text("Schema".into()));

    let t = load_m_with(
        &vertica_m(
            &srv,
            ",\n    NoRaw = Table.RemoveColumns(orders_Table, {\"raw\"}),\n    \
             Sorted = Table.Sort(NoRaw, {{\"city\", Order.Ascending}})\nin\n    Sorted",
        ),
        &options(&c),
    )
    .unwrap();
    // the sort ran in the evaluator: nulls first
    assert_eq!(col(&t, "id"), [CellValue::Int(2), CellValue::Int(1)]);
    assert_eq!(col(&t, "amount"), [CellValue::Real(-3.25), CellValue::Real(12.5)]);
    assert_eq!(
        col(&t, "day"),
        [CellValue::DateTime(36_525.0), CellValue::DateTime(46_027.0)]
    );
    assert_eq!(col(&t, "flag"), [CellValue::Bool(false), CellValue::Bool(true)]);
    assert_eq!(col(&t, "ratio")[1], CellValue::Real(0.5));
    assert_eq!(col(&t, "city")[0], CellValue::Null);

    let mut s = c
        .open(
            "Vertica.Database",
            &[Arg::Text(srv.server()), Arg::Text("vdb".into())],
        )
        .unwrap();
    let q = RemoteQuery {
        table: vec!["public".into(), "orders".into()],
        ..RemoteQuery::default()
    };
    let r = s.fetch(&q, 10).unwrap();
    // the escape format: a doubled backslash, octal bytes
    assert_eq!(r.rows[0][5], RemoteValue::Binary(vec![b'a', b'\\', 0, 255]));
    assert_eq!(
        r.rows[0][4],
        RemoteValue::DateTimeZone {
            year: 2026,
            month: 12,
            day: 2,
            millis: 49_530_250,
            offset_minutes: 0
        }
    );
    assert!(
        !s.folds_sort()
            && s.native_query(
                &[],
                &bicraft_data::connect::NativeQuery {
                    query: "select 1".into(),
                    parameters: Arg::Null,
                    fold: false,
                }
            )
            .is_err()
    );

    let m = vertica_m(
        &srv,
        ",\n    Rows = Table.SelectRows(orders_Table, each [day] >= #date(2026, 1, 1) and [city] = \"a\\b\"),\n    \
         Cols = Table.SelectColumns(Rows, {\"id\", \"city\"})\nin\n    Cols",
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "city"), [CellValue::Text("a\\b".into())]);

    let seen = srv.seen();
    assert!(seen.prepared.is_empty(), "{:?}", seen.prepared);
    let sent = seen.queries.last().cloned().unwrap_or_default();
    assert!(
        sent.contains("\"day\" >= CAST('2026-01-01' AS DATE)")
            && sent.contains("\"city\" = ('a' || CHR(92) || 'b')"),
        "{sent}"
    );
    for q in &seen.queries {
        assert!(!q.contains("ORDER BY \"city\""), "{q}");
        assert!(!q.contains("make_date") && !q.contains("COLLATE"), "{q}");
    }
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls)| u == USER && d == "vdb" && *tls),
        "{:?}",
        seen.logins
    );
    assert!(seen.auth.iter().all(|a| a == "ok Sha512"), "{:?}", seen.auth);
    let start = &seen.vertica_startups[0];
    let params = &start.params;
    assert_eq!(
        (start.fixed, start.asked),
        (3 << 16 | 5, bicraft_postgres::proto::VERTICA_PROTOCOL)
    );
    let param = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(param("user"), Some(USER));
    assert_eq!(param("database"), Some("vdb"));
    assert_eq!(param("autocommit"), Some("on"));
    assert_eq!(
        param("protocol_features"),
        Some("{\"request_complex_types\":false}")
    );
    // nothing of the machine is sent
    assert!(param("client_os_hostname").is_none() && param("client_pid").is_none());
}

/// Vertica's sign-ins: its MD5 hash, the password in clear text inside TLS only; a wrong
/// password a credentials error; a server error a catchable `DataSource.Error` named after
/// Vertica; options other than the two Learn documents refused.
#[test]
fn vertica_sign_ins_errors_and_options() {
    for (method, tls) in [
        (Method::HashMd5, false),
        (Method::Cleartext, true),
        (Method::Md5, true),
    ] {
        let srv = vertica_server(method, tls);
        let settings = if tls {
            trusted()
        } else {
            Settings {
                encrypt: false,
                ..Settings::default()
            }
        };
        let t = load_m_with(
            &vertica_m(
                &srv,
                "\nin\n    #table({\"n\"}, {{Table.RowCount(orders_Table)}})",
            ),
            &options(&vertica_connector(PASSWORD, settings)),
        );
        assert!(t.is_ok(), "{method:?}: {t:?}");
        assert_eq!(srv.seen().auth, [format!("ok {method:?}")]);
    }
    // the password in clear text over plain TCP is never sent
    let srv = vertica_server(Method::Cleartext, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let e = load_m_with(
        &vertica_m(&srv, "\nin\n    orders_Table"),
        &options(&vertica_connector(PASSWORD, plain)),
    )
    .unwrap_err();
    assert!(e.to_string().contains("clear text"), "{e}");
    assert!(srv.seen().cleartext.is_empty());
    // a wrong password
    let srv = vertica_server(Method::Sha512, true);
    let mut s = vertica_connector("wrong", trusted())
        .open(
            "Vertica.Database",
            &[Arg::Text(srv.server()), Arg::Text("vdb".into())],
        )
        .unwrap();
    assert_eq!(s.list(&[]).unwrap_err().kind, ConnectErrorKind::Credentials);
    assert_eq!(srv.seen().auth, ["refused"]);
    // a server error, a catchable M error named after Vertica
    let m = format!(
        "let r = try Table.RowCount(Vertica.Database(\"{}\", \"vdb\"){{[Name=\"store\",Kind=\"Schema\"]}}[Data]{{[Name=\"items\",Kind=\"Table\"]}}[Data]) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&vertica_connector(PASSWORD, trusted()))).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    let message = format!("{:?}", col(&t, "message"));
    assert!(message.contains("Vertica: 42V01: Relation in"), "{message}");
    let mut s = vertica_connector(PASSWORD, trusted())
        .open(
            "Vertica.Database",
            &[Arg::Text(srv.server()), Arg::Text("vdb".into())],
        )
        .unwrap();
    let e = s.columns(&["public".into(), "nope".into()]).unwrap_err();
    assert!(
        e.message.starts_with("Vertica: no table or view"),
        "{}",
        e.message
    );

    // options
    let c = vertica_connector(PASSWORD, trusted());
    let open = |o: Arg| {
        c.open(
            "Vertica.Database",
            &[Arg::Text("vdb.example.com".into()), Arg::Text("vdb".into()), o],
        )
        .map(|_| ())
    };
    let rec = |n: &str, v: Arg| Arg::Record(vec![(n.into(), v)]);
    assert!(open(rec("CommandTimeout", Arg::Duration(60_000))).is_ok());
    assert!(open(rec("ConnectionTimeout", Arg::Duration(30_000))).is_ok());
    assert!(open(rec("CommandTimeout", Arg::Duration(5))).is_err());
    assert!(open(rec("Query", Arg::Text("select 1".into()))).is_err());
    assert!(open(Arg::Text("x".into())).is_err());
    assert!(
        c.open(
            "Vertica.Database",
            &[Arg::Text("vdb".into()), Arg::Text(String::new())]
        )
        .is_err()
    );
    assert!(c.handles("Vertica.Database") && !c.handles("PostgreSQL.Database"));
    assert_eq!(c.name(), "vertica");
    assert!(!connector(USER, PASSWORD).handles("Vertica.Database"));
}

/// A Vertica server answering a table's description with endless rows is stopped at the first
/// row (a description has none), fast; one dripping its answer is stopped by the command
/// timeout.
#[test]
fn vertica_hostile_answers_are_bounded() {
    let srv = vertica_server(Method::Sha512, true);
    let mut s = vertica_connector(PASSWORD, trusted())
        .open(
            "Vertica.Database",
            &[Arg::Text(srv.server()), Arg::Text("vdb".into())],
        )
        .unwrap();
    let start = Instant::now();
    let e = s.columns(&["public".into(), "endless".into()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(start.elapsed() < Duration::from_secs(5));

    let port = bicraft_data::wire::fake::drip_proxy(srv.port, 16 << 10, Duration::from_millis(20)).unwrap();
    let c = vertica_connector(
        PASSWORD,
        Settings {
            command_timeout: Duration::from_secs(1),
            ..trusted()
        },
    );
    // a filter long enough to start the drip
    let long = "x".repeat(32 << 10);
    let m = format!(
        "let\n    Source = Vertica.Database(\"127.0.0.1:{port}\", \"vdb\"),\n    \
         public_Schema = Source{{[Name=\"public\",Kind=\"Schema\"]}}[Data],\n    \
         orders_Table = public_Schema{{[Name=\"orders\",Kind=\"Table\"]}}[Data],\n    \
         Rows = Table.SelectRows(orders_Table, each [city] = \"{long}\"),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"city\"}})\nin\n    Cols"
    );
    let start = Instant::now();
    let e = load_m_with(&m, &options(&c)).unwrap_err();
    assert!(
        e.to_string().contains("the statement did not finish within"),
        "{e}"
    );
    assert!(start.elapsed() < Duration::from_secs(30));
}

/// An ODBC connection string naming psqlODBC's driver runs through the connector: `Odbc.DataSource`
/// is the database's navigation table, navigated and folded as `PostgreSQL.Database`'s, and `Odbc.Query` runs
/// the statement as `Value.NativeQuery` would.
#[test]
fn odbc_connection_strings_of_psqlodbc_run_through_the_connector() {
    let srv = start(Method::Scram, true);
    let c = connector(USER, PASSWORD);
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!(
        "Driver={{PostgreSQL Unicode(x64)}};Servername={host};Port={port};Database=sales;SSLMode=verify-full;Description=x"
    );
    let m = format!("Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})");
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(col(&t, "Name")[0], CellValue::Text("public.orders".into()));
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    \
         T = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(T, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [city] = \"Paris\"),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"id\", Order.Ascending}}}}),\n    \
         Resorted = Table.Sort(Sorted, {{\"qty\", Order.Descending}}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().prepared.last().unwrap(), FOLDED);
    let q = "SELECT 42 AS n, 'é' AS t, now() AS ts";
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{q}\")"), &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    let native = load_m_with(
        &format!("Value.NativeQuery(PostgreSQL.Database(\"{server}\", \"sales\"), \"{q}\")"),
        &options(&c),
    )
    .unwrap();
    assert_eq!(t.columns().len(), native.columns().len());
    // a password in the connection string is refused, never shown
    let e = load_m_with(&format!("Odbc.DataSource(\"{cs};PWD=Hunter2\")"), &options(&c)).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
}

/// An ODBC connection string naming Vertica's driver runs through the Vertica connector:
/// `Odbc.DataSource` is `Vertica.Database(server:port, database)`'s schemas, navigated by `Name`
/// and `Kind`, Get data's listing naming each table `schema.table`; `Odbc.Query` is refused (Learn
/// documents no native query for Vertica), a password in the string refused and never shown, a
/// missing database named.
#[test]
fn odbc_connection_strings_of_the_vertica_driver_run_through_the_connector() {
    let srv = vertica_server(Method::Sha512, true);
    let o = options(&vertica_connector(PASSWORD, trusted()));
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("Driver=Vertica;Servername={host};Port={port};Database=vdb;SSLMode=require");
    let t = load_m_with(
        &format!(
            "Table.SelectColumns(Odbc.DataSource(\"{cs}\"){{[Name=\"public\",Kind=\"Schema\"]}}[Data]\
             {{[Name=\"orders\",Kind=\"Table\"]}}[Data], {{\"id\"}})"
        ),
        &o,
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
    let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
        panic!("{target:?}");
    };
    let (items, _) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &o).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        ["public.orders", "public.recent", "public.endless", "store.items"]
    );
    assert!(srv.seen().logins.iter().all(|(u, d, _)| u == USER && d == "vdb"));
    let before = srv.seen().queries.len();
    for (bad, says) in [
        (format!("Odbc.Query(\"{cs}\", \"SELECT 1\")"), "native query"),
        (
            format!("Odbc.DataSource(\"{cs};UID={USER};PWD=Hunter2\")"),
            "credential",
        ),
        (
            format!("Odbc.DataSource(\"Driver=Vertica;Servername={host};Port={port}\")"),
            "database=…",
        ),
    ] {
        let e = load_m_with(&bad, &o).unwrap_err().to_string();
        assert!(e.contains(says) && !e.contains("Hunter2"), "{bad}: {e}");
    }
    assert_eq!(srv.seen().queries.len(), before);
}

// ---------------------------------------------------------------------------------------------
// A large table read by several connections
// ---------------------------------------------------------------------------------------------

/// Pages of a range, and rows on each page of the table the fake server has.
const RANGE: usize = 4_096;
const PER_PAGE: usize = 3;

/// The tests that read a large table, one after the other: they share the connections a process may open.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the fake server refuses.
#[derive(Clone, Copy, PartialEq)]
enum Refuses {
    Nothing,
    Snapshots,
    Joins,
    /// A value of the third range does not decode.
    Value,
}

/// A server with the table `public.large` of `pages` pages, that the catalogue says to have `listed`.
fn large(pages: usize, listed: Option<&'static str>, refuses: Refuses) -> FakeServer {
    let error = |code: &str| Reply::Error(code.into(), "no".into());
    fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(move |q: &str| {
            if q == sql::OBJECTS {
                let columns = ["nspname", "relname", "relkind", "loose", "pages"].map(|n| (n, oid::TEXT));
                let mut columns = columns.to_vec();
                columns[4].1 = oid::INT4;
                return Reply::rows(
                    &columns,
                    &[&[Some("public"), Some("large"), Some("r"), None, listed]],
                );
            }
            if q.contains("pg_export_snapshot") {
                if refuses == Refuses::Snapshots {
                    return error("0A000");
                }
                let pages = pages.to_string();
                return Reply::rows(
                    &[("s", oid::TEXT), ("p", oid::INT8)],
                    &[&[Some("0003-1"), Some(&pages)]],
                );
            }
            if q.contains("SET TRANSACTION SNAPSHOT") {
                return if refuses == Refuses::Joins {
                    error("22023")
                } else {
                    assert!(q.contains("'0003-1'"), "{q}");
                    Reply::rows(&[("ok", oid::INT4)], &[&[Some("1")]])
                };
            }
            if q.starts_with("ROLLBACK") {
                return Reply::rows(&[("ok", oid::INT4)], &[&[Some("1")]]);
            }
            let page = |after: &str| -> Option<usize> {
                let at = q.split(after).nth(1)?;
                at.split(',').next()?.parse().ok()
            };
            let from = page(">= '(").unwrap_or(0);
            let to = page("< '(").unwrap_or(pages);
            let value = |row: usize| {
                let bad = refuses == Refuses::Value && row == RANGE * PER_PAGE * 2 + 5;
                Some(
                    if bad {
                        "a0"
                    } else {
                        "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"
                    }
                    .to_string(),
                )
            };
            Reply::Rows {
                columns: vec![("n".into(), oid::INT4), ("id".into(), oid::UUID)],
                rows: if q.contains("LIMIT 0") {
                    Vec::new()
                } else {
                    (from * PER_PAGE..to * PER_PAGE)
                        .map(|i| vec![Some(i.to_string()), value(i)])
                        .collect()
                },
            }
        }),
    ))
    .unwrap()
}

/// The numbers of the rows of `public.large`, as the load gets them.
fn numbers(srv: &FakeServer) -> Result<Vec<CellValue>, Error> {
    let body = format!(
        "let S = PostgreSQL.Database(\"{}\", \"db\") in S{{[Schema=\"public\",Item=\"large\"]}}[Data]",
        srv.server()
    );
    let t = load_m_with(&body, &options(&connector(USER, PASSWORD)))?;
    Ok(col(&t, "n").to_vec())
}

/// Each page is asked for once, in one snapshot, and the rows come in the table's order; the connections
/// are those the server gives, and one reads it all when there is no snapshot to share.
#[test]
fn a_large_table_is_read_by_ranges_of_its_pages_in_order() {
    let _alone = alone();
    let pages = RANGE * 4 + 9;
    let whole: Vec<CellValue> = (0..pages * PER_PAGE).map(|i| CellValue::Int(i as i64)).collect();
    // (this machine may have one processor, which reads by one connection)
    let several = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
    for (listed, refuses) in [
        (Some("20000"), Refuses::Nothing),
        // never analysed: its size is asked for
        (Some("-1"), Refuses::Nothing),
        (Some("20000"), Refuses::Joins),
        (Some("20000"), Refuses::Snapshots),
        // a small table, and one that has no pages to range over (a view, a server before 14)
        (Some("12"), Refuses::Nothing),
        (None, Refuses::Nothing),
    ] {
        let srv = large(pages, listed, refuses);
        assert!(numbers(&srv).unwrap() == whole, "{listed:?}");
        let seen = srv.seen();
        let ran: Vec<&String> = seen.prepared.iter().filter(|q| !q.contains("LIMIT 0")).collect();
        let ranges = ran.iter().filter(|q| q.contains("ctid <")).count();
        let ranged = several && refuses != Refuses::Snapshots && matches!(listed, Some("20000" | "-1"));
        assert_eq!(ranges, if ranged { 4 } else { 0 }, "{ran:?}");
        let joined = seen
            .queries
            .iter()
            .filter(|q| q.contains("SET TRANSACTION SNAPSHOT"))
            .count();
        assert_eq!(joined > 0, ranged, "{:?}", seen.queries);
    }
}

/// A value that does not decode is the error one connection gives, whichever range has it.
#[test]
fn an_error_in_a_range_is_the_reads() {
    let _alone = alone();
    let pages = RANGE * 4 + 9;
    let messages = [Some("20000"), None].map(|listed| {
        let srv = large(pages, listed, Refuses::Value);
        numbers(&srv).unwrap_err().to_string()
    });
    assert!(messages[0].contains("`id`"), "{messages:?}");
    assert_eq!(messages[0], messages[1]);
}

/// The database of [`real_server_opt_in`], where it makes and drops `public.bicraft_pages`: a table that
/// others change while it is read is read as it was at one moment, by several connections as by one.
#[test]
fn a_table_that_changes_is_read_as_it_was_at_one_moment() {
    let _alone = alone();
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let run = |statement: &str| {
        let args = [
            Arg::Text(server.clone()),
            Arg::Text(db.clone()),
            Arg::Record(vec![(
                "Query".into(),
                Arg::Text(format!("{statement}; SELECT 1 AS ok")),
            )]),
        ];
        let mut source = c.open("PostgreSQL.Database", &args).unwrap();
        source.fetch(&RemoteQuery::default(), 1).unwrap();
    };
    const ROWS: usize = 700_000;
    run("DROP TABLE IF EXISTS public.bicraft_pages");
    run(&format!(
        "CREATE TABLE public.bicraft_pages AS SELECT i::int8 AS id, 100::int8 AS held, \
         CASE WHEN i % 7 = 0 THEN NULL ELSE (i / 100.0)::numeric(18, 4) END AS n, i / 7.0::float8 AS x, \
         CASE WHEN i % 5 = 0 THEN NULL ELSE 'text ' || (i % 1000) END AS t, i % 2 = 0 AS b, \
         DATE '1990-01-01' + i % 20000 AS d, TIMESTAMP '2024-01-01' + i * interval '1 second' AS ts, \
         repeat('p', 60) AS pad FROM generate_series(1, {ROWS}) AS s(i)"
    ));
    let m = |steps: &str| {
        format!(
            "let S = PostgreSQL.Database(\"{server}\", \"{db}\"), T = S{{[Schema=\"public\",Item=\"bicraft_pages\"]}}[Data] in {steps}"
        )
    };
    let load = |steps: &str| load_m_with(&m(steps), &options(&c)).unwrap();
    // a query whose last rows are asked for has it read by one connection
    let whole = format!(
        "PostgreSQL.Database(\"{server}\", \"{db}\", [Query=\"SELECT * FROM public.bicraft_pages OFFSET 0\"])"
    );
    let (several, one) = (load("T"), load_m_with(&whole, &options(&c)).unwrap());
    for name in ["id", "held", "n", "x", "t", "b", "d", "ts", "pad"] {
        assert!(col(&several, name) == col(&one, name), "column {name}");
    }
    run("CREATE UNIQUE INDEX ON public.bicraft_pages (id)");
    let stop = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        // what moves from a row to another, far from it, leaves the sum as it was: each move is a transaction, and
        // hundreds end between the first connection's and the last one's
        scope.spawn(|| {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let moves = format!(
                    "DO $$ BEGIN PERFORM set_config('synchronous_commit', 'off', false); \
                     FOR i IN 1..3000 LOOP UPDATE public.bicraft_pages \
                     SET held = held + CASE WHEN id <= {half} THEN 1000 ELSE -1000 END \
                     WHERE id IN (1 + (i * 7919) % {half}, {ROWS} - (i * 7919) % {half}); COMMIT; END LOOP; END $$",
                    half = ROWS / 2
                );
                let args = [
                    Arg::Text(server.clone()),
                    Arg::Text(db.clone()),
                    Arg::Record(vec![("Query".into(), Arg::Text(moves))]),
                ];
                let mut source = c.open("PostgreSQL.Database", &args).unwrap();
                // (it has run, and says it returned no rows)
                let said = source.fetch(&RemoteQuery::default(), 1).unwrap_err();
                assert!(said.message.contains("returned no rows"), "{}", said.message);
            }
        });
        let sums: Vec<(usize, i64)> = (0..6)
            .map(|_| {
                // (connections signed in anew: the last one begins well after the first)
                let c = connector_with(&user, &password, Settings::from_env().unwrap());
                let t = load_m_with(&m("T"), &options(&c)).unwrap();
                let held = col(&t, "held").iter().map(|v| match v {
                    CellValue::Int(i) => *i,
                    _ => 0,
                });
                (held.len(), held.sum())
            })
            .collect();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(sums, vec![(ROWS, 100 * ROWS as i64); 6]);
    });
    run("DROP TABLE public.bicraft_pages");
}

// ---------------------------------------------------------------------------------------------
// Filtered and partitioned tables, views and queries read by several connections
// ---------------------------------------------------------------------------------------------

/// How the server of [`viewed`] differs from one whose view is read by ranges.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Odd {
    Nothing,
    /// Row security on the table under the view.
    Guarded,
    /// A function the view calls gives two connections two values.
    Volatile,
    /// The filter is answered by an index.
    Indexed,
    /// The connection is cut in the middle of a range.
    Cut,
    /// A pooler has no more connections to give: the others wait for one.
    Short,
}

/// A server with the view `public.kept` over `s.base`, partitioned in two tables of [`RANGE`] pages and a half.
fn viewed(odd: Odd) -> FakeServer {
    const EACH: usize = RANGE + RANGE / 2;
    let text = |n: &str| (n.to_string(), oid::TEXT);
    let rows = |columns: Vec<(String, u32)>, rows: Vec<Vec<Option<String>>>| Reply::Rows { columns, rows };
    let some = |cells: &[&str]| -> Vec<Option<String>> {
        cells.iter().map(|c| (*c != "-").then(|| c.to_string())).collect()
    };
    let network = fake::Network::default();
    let cut = network.clone();
    let answer = Arc::new(move |q: &str| {
        if q == sql::OBJECTS {
            let columns = ["nspname", "relname", "relkind", "loose", "pages"]
                .map(text)
                .to_vec();
            return rows(columns, vec![some(&["public", "kept", "v", "-", "-"])]);
        }
        if q.contains("pg_export_snapshot") {
            return rows(vec![text("s")], vec![some(&["0003-1"])]);
        }
        if q.contains("SET LOCAL") || q.contains("SET TRANSACTION SNAPSHOT") || q.starts_with("ROLLBACK") {
            return rows(vec![("ok".into(), oid::INT4)], vec![some(&["1"])]);
        }
        if q.contains("::regclass::oid") {
            let mut columns = ["s", "n", "k", "g", "h", "p", "v", "c"].map(text).to_vec();
            (columns[3].1, columns[4].1, columns[5].1) = (oid::BOOL, oid::BOOL, oid::INT8);
            if q.contains("kept") {
                let view = " SELECT base.n,\n    lower(base.t) AS t\n   FROM s.base\n  WHERE base.n >= 0;";
                return rows(
                    columns,
                    vec![some(&["public", "kept", "v", "f", "f", "0", view, "n, t"])],
                );
            }
            assert!(q.contains("'s.base'"), "{q}");
            let guarded = if odd == Odd::Guarded { "t" } else { "f" };
            let each = EACH.to_string();
            return rows(
                columns,
                vec![
                    some(&["s", "base", "p", guarded, "f", "0", "-", "n, t"]),
                    some(&["s", "late", "r", "f", "t", &each, "-", "-"]),
                    some(&["s", "early", "r", "f", "t", &each, "-", "-"]),
                ],
            );
        }
        if q.contains("provolatile") {
            assert!(q.contains("ARRAY['lower']"), "{q}");
            let unlike = if odd == Odd::Volatile { "1" } else { "0" };
            return rows(vec![("n".into(), oid::INT8)], vec![some(&[unlike])]);
        }
        if q.starts_with("EXPLAIN") {
            let how = if odd == Odd::Indexed {
                "Index Scan"
            } else {
                "Seq Scan"
            };
            let scan = |t: &str| {
                format!(
                    r#"{{"Node Type":"{how}","Parent Relationship":"Member","Schema":"s","Relation Name":"{t}"}}"#
                )
            };
            let plan = format!(
                r#"[{{"Plan":{{"Node Type":"Append","Plans":[{},{}]}}}}]"#,
                scan("early"),
                scan("late")
            );
            return rows(vec![text("QUERY PLAN")], vec![vec![Some(plan)]]);
        }
        let page = |after: &str| -> Option<usize> { q.split(after).nth(1)?.split(',').next()?.parse().ok() };
        let (from, to) = match (page(">= '("), page("< '(")) {
            (Some(from), to) => (from, to.unwrap_or(EACH)),
            (None, _) => (0, 2 * EACH),
        };
        let first = if q.contains("\"late\"") { EACH } else { 0 };
        if odd == Odd::Cut && first > 0 && from > 0 {
            cut.cut();
        }
        rows(
            vec![("n".into(), oid::INT4), text("t")],
            if q.contains("LIMIT 0") {
                Vec::new()
            } else {
                (first + from..first + to)
                    .map(|i| vec![Some(i.to_string()), Some(format!("t{i}"))])
                    .collect()
            },
        )
    });
    fake::start(Script {
        network,
        endless: (odd == Odd::Short).then(|| "SET TRANSACTION SNAPSHOT".into()),
        ..Script::new(USER, PASSWORD, answer)
    })
    .unwrap()
}

/// A view is read by ranges of the pages of the tables under it, in the order the server reads them, when its rows are
/// theirs; else by one connection, with the same rows. A connection cut in a range fails the load; one that a pooler
/// makes wait for its turn is not waited for.
#[test]
fn a_view_is_read_by_ranges_of_the_tables_under_it() {
    let _alone = alone();
    let several = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
    let whole: Vec<CellValue> = (0..2 * (RANGE + RANGE / 2))
        .map(|i| CellValue::Int(i as i64))
        .collect();
    for odd in [
        Odd::Nothing,
        Odd::Guarded,
        Odd::Volatile,
        Odd::Indexed,
        Odd::Cut,
        Odd::Short,
    ] {
        let srv = viewed(odd);
        let body = format!(
            "let S = PostgreSQL.Database(\"{}\", \"db\"), T = S{{[Schema=\"public\",Item=\"kept\"]}}[Data] in \
             Table.SelectRows(T, each [n] >= 0)",
            srv.server()
        );
        let begun = Instant::now();
        let got = load_m_with(&body, &options(&connector(USER, PASSWORD)));
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "{odd:?}: {:?}",
            begun.elapsed()
        );
        let seen = srv.seen();
        let ranges = seen
            .prepared
            .iter()
            .filter(|q| q.contains("ctid >="))
            .collect::<Vec<_>>();
        if odd == Odd::Cut && several {
            assert!(got.is_err(), "half a table");
            continue;
        }
        assert!(col(&got.unwrap(), "n") == whole.as_slice(), "{odd:?}");
        assert_eq!(
            !ranges.is_empty(),
            several && matches!(odd, Odd::Nothing | Odd::Short),
            "{odd:?}: {ranges:?}"
        );
        for q in ranges {
            assert!(q.contains("lower(base.t) AS t") && q.contains(" AS base"), "{q}");
        }
    }
}

/// The database of [`real_server_opt_in`], where it makes and drops the schema `bicraft_parts`: what several connections
/// read of filtered and partitioned tables, views and queries is what one reads, value by value.
#[test]
fn parts_of_a_real_server_are_the_rows_one_connection_reads() {
    let _alone = alone();
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let run = |statement: &str| {
        let text = format!("{statement}; SELECT 1 AS ok");
        let query = Arg::Record(vec![("Query".into(), Arg::Text(text))]);
        let args = [Arg::Text(server.clone()), Arg::Text(db.clone()), query];
        let mut source = c.open("PostgreSQL.Database", &args).unwrap();
        source.fetch(&RemoteQuery::default(), 1).unwrap();
    };
    run("DROP SCHEMA IF EXISTS bicraft_parts CASCADE; CREATE SCHEMA bicraft_parts");
    run(
        "CREATE TABLE bicraft_parts.whole AS SELECT i::int8 AS id, i % 900 AS k, DATE '2020-01-01' + i % 1000 AS d, \
         'Text ' || i % 5000 AS t, (i / 7.0)::numeric(14, 3) AS n, repeat('p', 80) AS pad FROM generate_series(1, 700000) i",
    );
    run(
        "CREATE TABLE bicraft_parts.parted (id int8, k int, d date, t text, n numeric(14, 3), pad text) PARTITION BY RANGE (d)",
    );
    // (a partition whose columns are in another order, made before the one it follows)
    run("CREATE TABLE bicraft_parts.p2 (pad text, n numeric(14, 3), t text, d date, k int, id int8)");
    run(
        "ALTER TABLE bicraft_parts.parted ATTACH PARTITION bicraft_parts.p2 FOR VALUES FROM ('2021-01-01') TO ('2022-01-01')",
    );
    run(
        "CREATE TABLE bicraft_parts.p1 PARTITION OF bicraft_parts.parted FOR VALUES FROM ('2020-01-01') TO ('2021-01-01')",
    );
    run("CREATE TABLE bicraft_parts.p3 PARTITION OF bicraft_parts.parted DEFAULT PARTITION BY LIST (k)");
    run("CREATE TABLE bicraft_parts.p3a PARTITION OF bicraft_parts.p3 FOR VALUES IN (1, 2, 3)");
    run("CREATE TABLE bicraft_parts.p3b PARTITION OF bicraft_parts.p3 DEFAULT");
    run("INSERT INTO bicraft_parts.parted SELECT * FROM bicraft_parts.whole");
    run(
        "CREATE VIEW bicraft_parts.v AS SELECT id, upper(t) AS name, n * 2 AS twice, d FROM bicraft_parts.parted WHERE k <> 5",
    );
    run("CREATE VIEW bicraft_parts.vv AS SELECT w.name, w.id FROM bicraft_parts.v w WHERE w.twice > 10");
    run("CREATE VIEW bicraft_parts.asked AS SELECT id, now() AS at FROM bicraft_parts.whole");
    run("ANALYZE");
    let table = |t: &str, step: &str| {
        format!(
            "let S = PostgreSQL.Database(\"{server}\", \"{db}\"), T = S{{[Schema=\"bicraft_parts\",Item=\"{t}\"]}}[Data] in {step}"
        )
    };
    let query = |q: &str| {
        let q = q.replace('"', "\"\"");
        format!("let S = PostgreSQL.Database(\"{server}\", \"{db}\", [Query=\"{q}\"]) in S")
    };
    let parted = |m: &str| {
        let before = bicraft_postgres::reads_by_parts();
        let t = load_m_with(m, &options(&c)).unwrap();
        (t, bicraft_postgres::reads_by_parts() - before)
    };
    // (ranges of pages are read since version 14)
    let version = col(
        &parted(&query("SELECT current_setting('server_version_num')::int4 AS v")).0,
        "v",
    )
    .to_vec();
    if !matches!(version.as_slice(), [CellValue::Int(v)] if *v >= 140_000) {
        eprintln!("note: a server before version 14 is read by one connection: {version:?}");
        run("DROP SCHEMA bicraft_parts CASCADE");
        return;
    }
    let several = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
    let filtered = "Table.SelectRows(T, each [k] > 100)";
    // (`OFFSET 0` keeps the rows and is not understood as rows of the table's pages)
    for (m, one, by_parts) in [
        (
            table("whole", filtered),
            "SELECT * FROM bicraft_parts.whole WHERE k > 100",
            true,
        ),
        (table("parted", "T"), "SELECT * FROM bicraft_parts.parted", true),
        (
            table("parted", "Table.SelectRows(T, each [d] >= #date(2021, 1, 1))"),
            "SELECT * FROM bicraft_parts.parted WHERE d >= '2021-01-01'",
            true,
        ),
        (table("v", "T"), "SELECT * FROM bicraft_parts.v", true),
        (
            table("vv", "Table.SelectColumns(T, {\"id\", \"name\"})"),
            "SELECT id, name FROM bicraft_parts.vv",
            true,
        ),
        (
            query("SELECT x.id, round(x.n) AS \"N\" FROM bicraft_parts.whole x WHERE x.t <> 'Text 7'"),
            "SELECT x.id, round(x.n) AS \"N\" FROM bicraft_parts.whole x WHERE x.t <> 'Text 7'",
            true,
        ),
        (
            query("SELECT id, (SELECT max(k) FROM bicraft_parts.p1) AS m FROM bicraft_parts.whole"),
            "SELECT id, (SELECT max(k) FROM bicraft_parts.p1) AS m FROM bicraft_parts.whole",
            false,
        ),
        (
            table("asked", "Table.SelectColumns(T, {\"id\"})"),
            "SELECT id FROM bicraft_parts.asked",
            false,
        ),
    ] {
        let (got, parts) = parted(&m);
        assert_eq!(parts > 0, several && by_parts, "{one}");
        let want = load_m_with(
            &query(&format!(
                "SET max_parallel_workers_per_gather = 0; {one} OFFSET 0"
            )),
            &options(&c),
        )
        .unwrap();
        assert_eq!(got.row_count(), want.row_count(), "{one}");
        for (a, b) in got.columns().iter().zip(want.columns()) {
            assert!(a.name == b.name && a.values == b.values, "{} of {one}", a.name);
        }
    }
    // an index that answers the filter is used, and a table others may not see whole is read as the server says
    run("CREATE INDEX ON bicraft_parts.whole (id); ANALYZE bicraft_parts.whole");
    let (got, parts) = parted(&table("whole", "Table.SelectRows(T, each [id] < 50)"));
    assert_eq!((got.row_count(), parts), (49, 0));
    run("ALTER TABLE bicraft_parts.parted ENABLE ROW LEVEL SECURITY");
    assert_eq!(parted(&table("v", "T")).1, 0);
    run("DROP SCHEMA bicraft_parts CASCADE");
}

/// The database of [`real_server_opt_in`], where it makes and drops the schema `bicraft_beside`: tables read side by side
/// by connectors of their own give each its own rows, behind a pooler with fewer connections than readers too.
#[test]
fn tables_of_a_real_server_read_side_by_side_keep_their_rows() {
    let _alone = alone();
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let ask = |c: &PostgresConnector, sql: Option<&str>, q: &RemoteQuery| {
        let mut args = vec![Arg::Text(server.clone()), Arg::Text(db.clone())];
        args.extend(
            sql.map(|s| Arg::Record(vec![("Query".into(), Arg::Text(format!("{s}; SELECT 1 AS ok")))])),
        );
        c.open("PostgreSQL.Database", &args)
            .and_then(|mut s| s.fetch(q, 10))
            .map(|r| r.rows)
    };
    let own = || connector_with(&user, &password, Settings::from_env().unwrap());
    let run = |sql: &str| ask(&own(), Some(sql), &RemoteQuery::default()).unwrap();
    run("DROP SCHEMA IF EXISTS bicraft_beside CASCADE; CREATE SCHEMA bicraft_beside");
    for i in 0..8 {
        run(&format!(
            "CREATE TABLE bicraft_beside.t{i} AS SELECT {i}::int8 AS n"
        ));
    }
    std::thread::scope(|scope| {
        for i in 0..8 {
            let (ask, own) = (&ask, &own);
            scope.spawn(move || {
                let table = RemoteQuery {
                    table: vec![format!("bicraft_beside.t{i}")],
                    ..RemoteQuery::default()
                };
                let c = own();
                for _ in 0..40 {
                    assert_eq!(ask(&c, None, &table).unwrap(), [[RemoteValue::Int(i)]], "t{i}");
                }
            });
        }
    });
    run("DROP SCHEMA bicraft_beside CASCADE");
}

/// A statement whose caller leaves is given up at once, and the server is asked to stop it; one that ends by itself is not.
#[test]
fn a_statement_given_up_is_stopped_at_the_server() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let left = Arc::new(AtomicBool::new(false));
    let raised = Arc::clone(&left);
    let slow = move |q: &str| {
        // (it runs until its caller leaves, and well after)
        if q.contains("987") {
            let began = Instant::now();
            while !raised.load(Ordering::Relaxed) && began.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_secs(3));
        }
        answer(q)
    };
    let srv = fake::start(Script {
        method: Method::Trust,
        tls: true,
        ..Script::new(USER, PASSWORD, Arc::new(slow))
    })
    .unwrap();
    let stops = || srv.seen().cancels.len();
    let _watch = bicraft_env::deadline::stop_with(vec![Arc::clone(&left)]);
    load(&srv, "\nin\n    public_orders").unwrap();
    assert_eq!(stops(), 0);
    let began = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            left.store(true, Ordering::Relaxed);
        });
        let steps = ",\n    F = Table.SelectRows(public_orders, each [qty] = 987)\nin\n    F";
        let e = load(&srv, steps).unwrap_err();
        assert!(!e.to_string().contains(PASSWORD), "{e}");
    });
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "waited for the answer: {:?} {:?}",
        began.elapsed(),
        srv.seen().queries
    );
    // (asked again: this server says nothing of it)
    assert!(stops() > 1, "{:?}", srv.seen());
}

/// Statements of a real server ([`real_server_opt_in`]) stopped at moments all along them, silent or sending rows: each
/// ends at once, the server runs none of them any more, and the next statement of the same connector is answered.
#[test]
fn a_statement_of_a_real_server_stops_at_any_moment() {
    let _alone = alone();
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_POSTGRESQL_TEST_SERVER"),
        var(bicraft_postgres::USER_ENV),
        var(bicraft_postgres::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_POSTGRESQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_POSTGRESQL_TEST_DATABASE").unwrap_or_else(|| "postgres".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let ask = |sql: &str, most: usize| {
        let query = Arg::Record(vec![("Query".into(), Arg::Text(sql.into()))]);
        let args = [Arg::Text(server.clone()), Arg::Text(db.clone()), query];
        let mut source = c.open("PostgreSQL.Database", &args)?;
        source.fetch(&RemoteQuery::default(), most)
    };
    let running = "SELECT count(*) AS n FROM pg_stat_activity WHERE state = 'active' \
                   AND query LIKE '%bicraft_stop%' AND pid <> pg_backend_pid()";
    for sql in [
        "SELECT 'bicraft_stop' AS t, pg_sleep(60)::text AS s",
        "SELECT 'bicraft_stop' AS t, a, b FROM generate_series(1, 100000) a, generate_series(1, 100000) b",
    ] {
        for after in (0..24).map(|i| Duration::from_millis(i * i / 2)) {
            let (r, on) = cancelled_after(after, || ask(sql, usize::MAX));
            let e = r.map(|t| t.rows.len()).unwrap_err();
            assert!(e.message.contains("cancelled by the client"), "{after:?}: {e:?}");
            assert!(on < Duration::from_secs(2), "{after:?}: {on:?}");
            assert_eq!(ask("SELECT 42 AS n", 10).unwrap().rows.len(), 1);
        }
        // (the server takes a moment to end what it was asked to)
        let begun = Instant::now();
        while ask(running, 10).unwrap().rows != [[RemoteValue::Int(0)]] {
            assert!(begun.elapsed() < Duration::from_secs(5), "still running: {sql}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A server without a table: a key matches no row, rather than a column being missing.
#[test]
fn a_server_without_tables_has_no_row_for_a_key() {
    let srv = fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(|q: &str| match q {
            sql::OBJECTS => Reply::rows(&["nspname", "relname", "relkind"].map(|n| (n, oid::TEXT)), &[]),
            q => answer(q),
        }),
    ))
    .unwrap();
    let e = load(&srv, "\nin\n    public_orders").unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}

//! The SQL Server connector end to end against the scripted fake TDS server (src/fake.rs):
//! TLS inside PRELOGIN, LOGIN7, navigation, folding into the SELECT sent, native queries, types,
//! errors as M errors. No real SQL Server is needed; `real_server_opt_in` runs against one only
//! when `BICRAFT_SQLSERVER_TEST_SERVER` is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, Connectors, RemoteQuery};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_sqlserver::fake::{self, FakeServer, Script, tok};
use bicraft_sqlserver::{Credential, Password, Pool, Settings, SqlServerConnector, sql, tls};

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

const ORDERS_COLUMNS: &str = "SELECT TOP (0) * FROM [dbo].[Orders]";

fn orders_meta(status_type: &[u8]) -> Vec<u8> {
    tok::columns(&[
        ("id", tok::INT),
        ("day", tok::DATE),
        ("qty", tok::INT),
        ("amount", tok::DECIMAL),
        ("status", status_type),
        ("city", tok::NVARCHAR),
    ])
}

fn orders_rows() -> Vec<u8> {
    let mut t = orders_meta(tok::NVARCHAR);
    for (id, day, qty, cents, status, city) in [
        (1, 739_620, 3, 1250, Some("open"), Some("Paris")),
        (2, 739_647, 1, -325, Some("closed"), None),
        (3, 739_615, 5, 10_000, None, Some("Lyon")),
    ] {
        t.extend_from_slice(&tok::row(&[
            &tok::int(Some(id)),
            &tok::date(day),
            &tok::int(Some(qty)),
            &tok::decimal(cents),
            &tok::nvarchar(status),
            &tok::nvarchar(city),
        ]));
    }
    t
}

fn objects() -> Vec<u8> {
    let mut t = tok::columns(&[
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("type", tok::NVARCHAR),
    ]);
    for (s, o, k) in [
        ("dbo", "Orders", "U "),
        ("dbo", "Recent", "V "),
        ("sales", "Targets", "U "),
    ] {
        t.extend_from_slice(&tok::row(&[
            &tok::nvarchar(Some(s)),
            &tok::nvarchar(Some(o)),
            &tok::nvarchar(Some(k)),
        ]));
    }
    t
}

/// The catalog's foreign keys: a two-column key of `dbo.Orders` to `sales.Targets` (in key
/// order) and a key of `dbo.Orders` to itself.
fn foreign_keys() -> Vec<u8> {
    let mut t = tok::columns(&[
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
        ("name", tok::NVARCHAR),
    ]);
    for (k, c, (rs, ro), rc) in [
        ("FK_Orders_Targets", "city", ("sales", "Targets"), "city"),
        ("FK_Orders_Targets", "day", ("sales", "Targets"), "day"),
        ("FK_Orders_Self", "parent", ("dbo", "Orders"), "id"),
    ] {
        let cells = [k, "dbo", "Orders", c, rs, ro, rc].map(|v| tok::nvarchar(Some(v)));
        let cells: Vec<&[u8]> = cells.iter().map(Vec::as_slice).collect();
        t.extend_from_slice(&tok::row(&cells));
    }
    t
}

/// The answers of the fake `Sales` database.
fn answer(sql: &str) -> Option<Vec<u8>> {
    let all = "SELECT [id], [day], [qty], [amount], CAST([status] AS nvarchar(50)) AS [status], [city] FROM [dbo].[Orders]";
    Some(match sql {
        s if s == sql::objects(None) => objects(),
        s if s == sql::foreign_keys(None) || s == sql::foreign_keys(Some("Sales")) => foreign_keys(),
        ORDERS_COLUMNS => orders_meta(tok::VARCHAR),
        s if s == all => orders_rows(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC" =>
        {
            let mut t = tok::columns(&[("id", tok::INT), ("qty", tok::INT)]);
            t.extend_from_slice(&tok::row(&[&tok::int(Some(1)), &tok::int(Some(3))]));
            t
        }
        "SELECT 42 AS n, N'é' AS t" => {
            let mut t = tok::columns(&[("n", tok::INT), ("t", tok::NVARCHAR)]);
            t.extend_from_slice(&tok::row(&[&tok::int(Some(42)), &tok::nvarchar(Some("é"))]));
            t
        }
        "SELECT name FROM sys.databases WHERE HAS_DBACCESS(name) = 1 ORDER BY name" => {
            let mut t = tok::columns(&[("name", tok::NVARCHAR)]);
            for d in ["master", "Sales"] {
                t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some(d))]));
            }
            t
        }
        s if s == sql::objects(Some("Sales")) => objects(),
        "SELECT TOP (0) * FROM [Sales].[dbo].[Orders]" => orders_meta(tok::NVARCHAR),
        "SELECT TOP (1) [id], [day], [qty], [amount], [status], [city] FROM [Sales].[dbo].[Orders]" => {
            let mut t = orders_meta(tok::NVARCHAR);
            t.extend_from_slice(&tok::row(&[
                &tok::int(Some(9)),
                &tok::date(739_620),
                &tok::int(None),
                &tok::decimal(1),
                &tok::nvarchar(None),
                &tok::nvarchar(Some("x")),
            ]));
            t
        }
        "SELECT 1/0" => {
            let mut t = tok::columns(&[("", tok::INT)]);
            t.extend_from_slice(&tok::error(8134, 16, "Divide by zero error encountered."));
            t
        }
        _ => return None,
    })
}

fn server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

fn connector(user: &str, password: &str, trusted: bool) -> Arc<SqlServerConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    let settings = Settings {
        extra_roots: if trusted {
            tls::pem_certificates(fake::CA_PEM).unwrap()
        } else {
            Vec::new()
        },
        ..Settings::default()
    };
    Arc::new(SqlServerConnector::new(
        Arc::new(move |_| {
            Ok(Credential::Sql {
                user: u.clone(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

fn options(c: &Arc<SqlServerConnector>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = Sql.Database(\"{}\", \"Sales\"),\n    dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector(USER, PASSWORD, true)))
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

#[test]
fn desktop_navigation_query_loads_a_table() {
    let srv = server();
    let t = load(&srv, "\nin\n    dbo_Orders").unwrap();
    assert_eq!(t.row_count(), 3);
    assert_eq!(
        col(&t, "id"),
        [CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    // decimal is Decimal.Type, Power BI's "decimal number" (a double)
    assert_eq!(t.column("amount").unwrap().data_type, DataType::Double);
    assert_eq!(
        col(&t, "amount"),
        [
            CellValue::Real(12.5),
            CellValue::Real(-3.25),
            CellValue::Real(100.0)
        ]
    );
    assert_eq!(t.column("day").unwrap().data_type, DataType::DateTime);
    // 2026-01-05 is OLE day 46027
    assert_eq!(col(&t, "day")[0], CellValue::DateTime(46_027.0));
    assert_eq!(
        col(&t, "status"),
        [
            CellValue::Text("open".into()),
            CellValue::Text("closed".into()),
            CellValue::Null
        ]
    );
    let seen = srv.seen();
    assert_eq!(seen.logins, [(USER.to_string(), "Sales".to_string())]);
    // one connection: the listing, the columns (varchar cast to nvarchar), the rows
    assert_eq!(seen.batches.len(), 3);
    assert_eq!(seen.batches[0], sql::objects(None));
    assert_eq!(seen.batches[1], ORDERS_COLUMNS);
    assert!(seen.batches[2].contains("CAST([status] AS nvarchar(50)) AS [status]"));
}

#[test]
fn common_steps_fold_into_one_select() {
    let srv = server();
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
         Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
         Sorted = Table.Sort(Cols, {{\"id\", Order.Ascending}}),\n    \
         Resorted = Table.Sort(Sorted, {\"qty\", Order.Descending}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    let seen = srv.seen();
    assert_eq!(
        seen.batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );
}

#[test]
fn steps_that_do_not_fold_run_locally() {
    let srv = server();
    // text equality does not fold (SQL Server's collations and trailing blanks differ from M);
    // the sort after FirstN and the sort on text do not fold either
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(dbo_Orders, each [city] = \"Paris\" or [city] = null),\n    \
         Sorted = Table.Sort(Rows, {\"city\", Order.Descending})\nin\n    Sorted",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    let last = srv.seen().batches.last().cloned().unwrap();
    assert!(!last.contains("WHERE") && !last.contains("ORDER BY"), "{last}");
}

#[test]
fn native_query_and_databases_navigation() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let m = format!(
        "Table.SelectRows(Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 42 AS n, N'é' AS t\"]), each [n] > 0)",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(col(&t, "t"), [CellValue::Text("é".into())]);
    // the native query is sent as written, the filter runs locally
    assert_eq!(srv.seen().batches, ["SELECT 42 AS n, N'é' AS t"]);

    let m = format!(
        "let\n    Source = Sql.Databases(\"{}\"),\n    Sales = Source{{[Name=\"Sales\"]}}[Data],\n    \
         T = Sales{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data],\n    Top = Table.FirstN(T, 1)\nin\n    Top",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(9)]);
    assert_eq!(col(&t, "qty"), [CellValue::Null]);
    let m = format!(
        "Table.SelectColumns(Sql.Databases(\"{}\"), {{\"Name\", \"Kind\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [CellValue::Text("master".into()), CellValue::Text("Sales".into())]
    );
    // the navigation table of a database: Name, Data, Schema, Item, Kind
    let m = format!(
        "Table.RemoveColumns(Sql.Database(\"{}\", \"Sales\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("Orders".into()),
            CellValue::Text("Recent".into()),
            CellValue::Text("sales.Targets".into())
        ]
    );
    assert_eq!(col(&t, "Kind")[1], CellValue::Text("View".into()));
}

/// `Tables.GetRelationships` over a database's tables: the foreign keys among them, a
/// multi-column key in key order and a key of a table to itself, as `Sql.Database`,
/// `Sql.Databases` and hierarchical navigation name the tables; a key to a table outside the
/// set is left out.
#[test]
fn relationships_are_the_foreign_keys_among_the_navigated_tables() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let relationships = |tables: &str| {
        let m = format!(
            "let\n    R = Tables.GetRelationships({tables}),\n    \
             Joined = Table.TransformColumns(R, {{{{\"FromColumns\", each Text.Combine(_, \",\")}}, \
             {{\"ToColumns\", each Text.Combine(_, \",\")}}}})\nin\n    Joined",
        );
        let t = load_m_with(&m, &options(&c)).unwrap();
        let texts = |name: &str| -> Vec<String> {
            col(&t, name)
                .iter()
                .map(|v| match v {
                    CellValue::Text(s) => s.to_string(),
                    other => format!("{other:?}"),
                })
                .collect()
        };
        (
            texts("FromTable"),
            texts("FromColumns"),
            texts("ToTable"),
            texts("ToColumns"),
        )
    };
    let both = (
        vec!["Orders".to_string(), "Orders".to_string()],
        vec!["city,day".to_string(), "parent".to_string()],
        vec!["sales.Targets".to_string(), "Orders".to_string()],
        vec!["city,day".to_string(), "id".to_string()],
    );
    let server = srv.server();
    assert_eq!(
        relationships(&format!("Sql.Database(\"{server}\", \"Sales\")")),
        both
    );
    assert_eq!(
        relationships(&format!("Sql.Databases(\"{server}\"){{[Name=\"Sales\"]}}[Data]")),
        both
    );
    // the schema `dbo` alone: the key to `sales.Targets` leaves the set
    let one = (
        vec!["Orders".to_string()],
        vec!["parent".to_string()],
        vec!["Orders".to_string()],
        vec!["id".to_string()],
    );
    assert_eq!(
        relationships(&format!(
            "Sql.Database(\"{server}\", \"Sales\", [HierarchicalNavigation=true]){{[Name=\"dbo\"]}}[Data]"
        )),
        one
    );
    let batches = srv.seen().batches;
    assert!(batches.contains(&sql::foreign_keys(None)), "{batches:?}");
    assert!(batches.contains(&sql::foreign_keys(Some("Sales"))), "{batches:?}");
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
    let c = SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            command_timeout: Duration::from_secs(1),
            ..Settings::default()
        },
    );
    let padded = format!("SELECT 42 AS n, N'é' AS t /* {} */", "x".repeat(32 << 10));
    let args = [
        Arg::Text(format!("127.0.0.1,{port}")),
        Arg::Text("Sales".into()),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("Sql.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

#[test]
fn server_errors_are_catchable_m_errors() {
    let srv = server();
    let c = connector(USER, PASSWORD, true);
    let m = format!(
        "let r = try Table.RowCount(Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 1/0\"])) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    assert_eq!(
        col(&t, "message"),
        [CellValue::Text(
            "Microsoft SQL: Divide by zero error encountered.".into()
        )]
    );
    let m = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT * FROM nope\"])",
        srv.server()
    );
    match load_m_with(&m, &options(&c)) {
        Err(e) => assert!(
            e.to_string().contains("Microsoft SQL: Invalid object name"),
            "{e}"
        ),
        Ok(_) => panic!("loaded a missing table"),
    }
}

#[test]
fn refused_logins_and_connections() {
    let srv = server();
    let q = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 42 AS n, N'é' AS t\"])",
        srv.server()
    );
    // a wrong password: a credentials error, which `try` does not catch, without the password
    let e = load_m_with(
        &format!("try Table.RowCount({q}) otherwise null"),
        &options(&connector(USER, "wrong", true)),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(
        matches!(e, Error::Connector(_)) && text.contains("Login failed for user 'reader'"),
        "{text}"
    );
    assert!(!text.contains("wrong"));
    // a certificate of an unknown CA
    let e = load_m_with(&q, &options(&connector(USER, PASSWORD, false))).unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    // a server without encryption
    let plain = fake::start(Script {
        encryption: 0x02,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q2 = format!(
        "Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 1\"])",
        plain.server()
    );
    let e = load_m_with(&q2, &options(&connector(USER, PASSWORD, true))).unwrap_err();
    assert!(e.to_string().contains("encrypted"), "{e}");
    assert!(plain.seen().logins.is_empty());
    // Windows authentication on a server that takes SQL logins only
    let e = load_m_with(&q, &options(&with(Credential::Windows))).unwrap_err();
    // elsewhere than Windows there is no current Windows user, so it is refused before sign-in
    let expected = if cfg!(windows) {
        "Login failed"
    } else {
        "needs Windows"
    };
    assert!(e.to_string().contains(expected), "{e}");
    // no credentials
    let none = Arc::new(SqlServerConnector::new(
        Arc::new(|_| Err("no credentials for this server".into())),
        Settings::default(),
    ));
    let e = load_m_with(&q, &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    // a closed port
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let q3 = format!("Sql.Database(\"127.0.0.1,{port}\", \"Sales\", [Query=\"SELECT 1\"])");
    assert!(load_m_with(&q3, &options(&connector(USER, PASSWORD, true))).is_err());
}

/// Against a real SQL Server, only when `BICRAFT_SQLSERVER_TEST_SERVER` (and
/// `BICRAFT_SQLSERVER_USER`, `BICRAFT_SQLSERVER_PASSWORD`, optionally
/// `BICRAFT_SQLSERVER_TEST_DATABASE`, default `master`) are set.
#[test]
fn real_server_opt_in() {
    let Ok(server) = std::env::var("BICRAFT_SQLSERVER_TEST_SERVER") else {
        eprintln!("note: BICRAFT_SQLSERVER_TEST_SERVER is unset; the real SQL Server test is skipped");
        return;
    };
    let (Ok(user), Ok(password)) = (
        std::env::var(bicraft_sqlserver::USER_ENV),
        std::env::var(bicraft_sqlserver::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_SQLSERVER_USER / _PASSWORD are unset; the real SQL Server test is skipped");
        return;
    };
    let db = std::env::var("BICRAFT_SQLSERVER_TEST_DATABASE").unwrap_or_else(|_| "master".into());
    let settings = Settings::from_env().unwrap();
    let c = Arc::new(SqlServerConnector::new(
        Arc::new(move |_| {
            Ok(Credential::Sql {
                user: user.clone(),
                password: Password::new(&password),
            })
        }),
        settings,
    ));
    let m = format!(
        "Sql.Database(\"{server}\", \"{db}\", [Query=\"SELECT CAST(1 AS int) AS i, CAST(2 AS bigint) AS b, \
         CAST(1.5 AS decimal(9,2)) AS d, CAST('é' AS varchar(5)) AS v, N'ü' AS n, CAST('2026-11-18' AS date) AS dt, \
         CAST('2026-11-18T10:20:30.123' AS datetime2(3)) AS dt2, CAST('10:20:30' AS time) AS t, NEWID() AS g\"])"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "i"), [CellValue::Int(1)]);
    assert_eq!(col(&t, "n"), [CellValue::Text("ü".into())]);
    let m = format!("Table.FirstN(Sql.Database(\"{server}\", \"{db}\"), 5)");
    load_m_with(&m, &options(&c)).unwrap();
}

/// A connector logging in with `c`, trusting the fake server's CA.
fn with(c: Credential) -> Arc<SqlServerConnector> {
    Arc::new(SqlServerConnector::new(
        Arc::new(move |_| Ok(c.clone())),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Settings::default()
        },
    ))
}

const ANSWER_QUERY: &str = "[Query=\"SELECT 42 AS n, N'é' AS t\"]";

/// The sources of connectors sharing a pool hand their idle connection to the next source of
/// the same server, database and login: one login for several queries, a `SELECT 1` before
/// each reuse. A native query logs in on its own; a connection stopped in the middle of an
/// answer or left after a server error is not reused; another password or another access
/// token never gets it; and a pooled connection the server closed is replaced by a new one.
#[test]
fn sources_sharing_a_pool_sign_in_once() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t.starts_with("eyJ.good"))),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let pool = Pool::default();
    let with_pool = |c: Credential| {
        SqlServerConnector::new(
            Arc::new(move |_| Ok(c.clone())),
            Settings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..Settings::default()
            },
        )
        .with_pool(pool.clone())
    };
    let login = |password: &str| Credential::Sql {
        user: USER.into(),
        password: Password::new(password),
    };
    let token = |t: &str| Credential::AccessToken(Password::new(t));
    let open = |c: &SqlServerConnector, server: &FakeServer, query: Option<&str>| {
        let mut args = vec![Arg::Text(server.server()), Arg::Text("Sales".into())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("Sql.Database", &args).unwrap()
    };
    let q = RemoteQuery {
        table: vec!["Orders".into()],
        ..RemoteQuery::default()
    };
    // a connector per evaluation, as the engine makes them, all on the session's pool
    for _ in 0..3 {
        let c = with_pool(login(PASSWORD));
        assert_eq!(open(&c, &srv, None).fetch(&q, 10).unwrap().rows.len(), 3);
    }
    assert_eq!(srv.seen().logins.len(), 1);
    assert_eq!(srv.seen().pings, 2);
    assert_eq!(pool.idle_count(), 1);

    let c = with_pool(login(PASSWORD));
    let native = open(&c, &srv, Some("SELECT 42 AS n, N'é' AS t"))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    assert_eq!(native.rows.len(), 1);
    assert_eq!(srv.seen().logins.len(), 2);
    assert_eq!(pool.idle_count(), 1);

    // the row cap stops the read in the middle of the answer: that connection is dropped
    let e = open(&c, &srv, None).fetch(&q, 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    assert_eq!(pool.idle_count(), 0);
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(srv.seen().logins.len(), 3);
    assert_eq!(pool.idle_count(), 1);

    // a server error (the view's columns are not there): that connection does not go back
    let view = RemoteQuery {
        table: vec!["Recent".into()],
        ..RemoteQuery::default()
    };
    let e = open(&c, &srv, None).fetch(&view, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert_eq!(pool.idle_count(), 0);
    assert_eq!(srv.seen().logins.len(), 3);

    // another password logs in itself (and is refused); the idle connection stays
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(pool.idle_count(), 1);
    let wrong = with_pool(login("not-the-password"));
    let e = open(&wrong, &srv, None).fetch(&q, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert_eq!(srv.seen().logins.len(), 5);
    assert_eq!(pool.idle_count(), 1);

    // a token's connection is reused while the token is the same, never by another token
    for _ in 0..2 {
        let c = with_pool(token("eyJ.good-1"));
        open(&c, &srv, None).fetch(&q, 10).unwrap();
    }
    assert_eq!(srv.seen().logins.len(), 6);
    let c = with_pool(token("eyJ.good-2"));
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(srv.seen().logins.len(), 7);
    assert_eq!(
        srv.seen().auth,
        ["sql", "sql", "sql", "sql", "refused", "token", "token"]
    );
    assert_eq!(pool.idle_count(), 3);

    // a server that closes a connection after the three batches of a query (the listing, the
    // columns, the rows): the pooled one fails its check (unanswered) and a new connection
    // answers
    let closing = fake::start(Script {
        close_after: Some(3),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let c = with_pool(login(PASSWORD));
    for _ in 0..2 {
        assert_eq!(open(&c, &closing, None).fetch(&q, 10).unwrap().rows.len(), 3);
    }
    assert_eq!(closing.seen().logins.len(), 2);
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
    let c = SqlServerConnector::new(
        Arc::new(|_| {
            Ok(Credential::Sql {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            command_timeout: Duration::from_secs(30),
            ..Settings::default()
        },
    )
    .with_pool(Pool::with_check_timeout(Duration::from_millis(200)));
    let args = [Arg::Text(srv.server()), Arg::Text("Sales".into())];
    let q = RemoteQuery {
        table: vec!["Orders".into()],
        ..RemoteQuery::default()
    };
    let fetch = || c.open("Sql.Database", &args).unwrap().fetch(&q, 10).unwrap();
    assert_eq!(fetch().rows.len(), 3);
    let started = Instant::now();
    assert_eq!(fetch().rows.len(), 3);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(srv.seen().pings, 1);
    assert_eq!(srv.seen().logins.len(), 2);
}

#[test]
fn entra_access_token_login_through_fedauth() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == "eyJ.token-for-azure-sql.sig")),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let t = load_m_with(
        &q,
        &options(&with(Credential::AccessToken(Password::new(
            "eyJ.token-for-azure-sql.sig",
        )))),
    )
    .unwrap();
    assert_eq!(t.row_count(), 1);
    let seen = srv.seen();
    assert_eq!(seen.auth, ["token"]);
    // the server's FEDAUTHREQUIRED is echoed; no login name or password travels
    assert_eq!(seen.fedauth_echo, [true]);
    assert_eq!(seen.logins, [(String::new(), "Sales".to_string())]);
    // a refused token: a credentials error that never shows the token
    let e = load_m_with(
        &q,
        &options(&with(Credential::AccessToken(Password::new("expired-token-xyz")))),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(
        matches!(e, Error::Connector(_)) && text.contains("Login failed"),
        "{text}"
    );
    assert!(!text.contains("expired-token-xyz"), "{text}");
    assert_eq!(srv.seen().auth, ["token", "refused"]);
}

#[test]
fn windows_login_with_a_domain_account_over_ntlm() {
    let srv = fake::start(Script {
        windows: Some(fake::WindowsLogin::Account {
            domain: "CONTOSO".into(),
            user: "ada".into(),
        }),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let account = |user: &str| Credential::WindowsAccount {
        domain: Some("CONTOSO".into()),
        user: user.into(),
        password: Password::new("pw-ntlm"),
    };
    let t = load_m_with(&q, &options(&with(account("ada")))).unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().auth, [r"windows CONTOSO\ada"]);
    let e = load_m_with(&q, &options(&with(account("bob")))).unwrap_err();
    assert!(e.to_string().contains("Login failed"), "{e}");
    assert!(!e.to_string().contains("pw-ntlm"));
}

/// The signed-in Windows user, through Windows' own SSPI on both sides (NTLM on this machine).
#[cfg(windows)]
#[test]
fn windows_login_as_the_signed_in_user() {
    let srv = fake::start(Script {
        windows: Some(fake::WindowsLogin::ThisMachine),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!("Sql.Database(\"{}\", \"Sales\", {ANSWER_QUERY})", srv.server());
    let t = load_m_with(&q, &options(&with(Credential::Windows))).unwrap();
    assert_eq!(t.row_count(), 1);
    let auth = srv.seen().auth;
    assert!(
        auth.len() == 1 && auth[0].starts_with("windows ") && auth[0].contains('\\'),
        "{} logins seen",
        auth.len()
    );
}

/// `CommonDataService.Database`, Power Query's Dataverse connector, over the environment's TDS
/// endpoint: a login other than a Microsoft Entra token is refused before anything is sent; with
/// a token, the flat list of tables, a navigated table whose steps fold into one `SELECT`, a
/// native query, and a native query that writes refused before it is sent.
#[test]
fn dataverse_signs_in_with_entra_only_and_reads_its_tables() {
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == "eyJ.token-for-dataverse.sig")),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let source = format!("CommonDataService.Database(\"{}\")", srv.server());
    let list = format!("Table.RemoveColumns({source}, {{\"Data\"}})");
    // a SQL Server login is refused before any connection
    let sql_login = Credential::Sql {
        user: USER.into(),
        password: Password::new(PASSWORD),
    };
    let e = load_m_with(&list, &options(&with(sql_login))).unwrap_err();
    assert!(e.to_string().contains("Microsoft Entra ID"), "{e}");
    assert!(srv.seen().logins.is_empty() && srv.seen().auth.is_empty());

    let c = with(Credential::AccessToken(Password::new(
        "eyJ.token-for-dataverse.sig",
    )));
    let t = load_m_with(&list, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("Orders".into()),
            CellValue::Text("Recent".into()),
            CellValue::Text("sales.Targets".into())
        ]
    );
    let seen = srv.seen();
    // the token's login, to the environment's default database
    assert_eq!(seen.auth, ["token"]);
    assert_eq!(seen.logins, [(String::new(), String::new())]);

    // Desktop's navigation step, the common steps folded
    let m = format!(
        "let\n    Source = CommonDataService.Database(\"{}\", [CreateNavigationProperties=false]),\n    \
         dbo_Orders = Source{{[Schema=\"dbo\",Item=\"Orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(dbo_Orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1)),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(
        srv.seen().batches.last().unwrap(),
        "SELECT TOP (2) [id], [qty] FROM [dbo].[Orders] WHERE [qty] >= 2 AND [day] >= DATEFROMPARTS(2026, 1, 1) ORDER BY [qty] DESC, [id] ASC"
    );

    // a read runs as written; a write is refused before it is sent
    let native = |q: &str| {
        load_m_with(
            &format!("Value.NativeQuery({source}, \"{q}\", null, [EnableFolding=true])"),
            &options(&c),
        )
    };
    let t = native("SELECT 42 AS n, N'é' AS t").unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    let sent = srv.seen().batches.len();
    let e = native("DELETE FROM [dbo].[Orders]").unwrap_err();
    assert!(e.to_string().contains("read-only"), "{e}");
    assert_eq!(srv.seen().batches.len(), sent);

    // the environment must be named; Learn's one option is taken, others are refused
    for bad in [
        "CommonDataService.Database()".to_string(),
        "CommonDataService.Database(\"https://org.crm.dynamics.com/\")".to_string(),
        format!(
            "CommonDataService.Database(\"{}\", [Query=\"SELECT 1\"])",
            srv.server()
        ),
    ] {
        assert!(load_m_with(&bad, &options(&c)).is_err(), "{bad}");
    }
}

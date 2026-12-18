//! Data Virtuality's connector (G21) end to end against the scripted fake PostgreSQL server: the
//! Navigator and the M it writes, a table read over simple queries, what folds and what stays in
//! the evaluator, the default port, the password kept out of errors, the options.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::CellValue;
use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, NativeQuery};
use bicraft_data::m::load_m_with;
use bicraft_postgres::fake::{self, FakeServer, Method, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Credential, DATAVIRTUALITY_FUNCTION, Password, PostgresConnector, Settings, sql};

use super::{USER, col, options, trusted};

const PASSWORD: &str = "dv-s3cret!";
const ORDERS: &str = "\"dwh\".\"orders\"";

fn orders_columns() -> Vec<(String, u32)> {
    [
        ("id", oid::INT4),
        ("day", oid::DATE),
        ("qty", oid::INT2),
        ("amount", oid::NUMERIC),
        ("city", oid::VARCHAR),
        ("flag", oid::BOOL),
    ]
    .iter()
    .map(|(n, o)| (n.to_string(), *o))
    .collect()
}

fn orders_rows() -> Vec<Vec<Option<String>>> {
    let row = |cells: [Option<&str>; 6]| cells.iter().map(|c| c.map(str::to_string)).collect();
    vec![
        row([
            Some("1"),
            Some("2026-01-05"),
            Some("3"),
            Some("12.50"),
            Some("Paris"),
            Some("t"),
        ]),
        row([
            Some("2"),
            Some("1999-12-31"),
            Some("1"),
            Some("-3.25"),
            None,
            Some("f"),
        ]),
        row([
            Some("3"),
            Some("2026-02-01"),
            Some("5"),
            Some("7.00"),
            Some("Lyon"),
            Some("t"),
        ]),
    ]
}

/// The fake `datavirtuality` virtual database: its `information_schema` listing, the orders
/// table's description (`LIMIT 0`: no rows) and, for any other statement over it, the columns it
/// names (or all) and every row, up to its `LIMIT`. The fake does not filter: what the evaluator
/// keeps after a folded filter is what the server sent.
fn answer(q: &str) -> Reply {
    if q == sql::DATAVIRTUALITY_OBJECTS {
        return Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("table_type", oid::VARCHAR),
            ],
            &[
                &[Some("dwh"), Some("orders"), Some("BASE TABLE")],
                &[Some("dwh"), Some("recent"), Some("VIEW")],
                &[Some("views"), Some("sales"), Some("VIEW")],
            ],
        );
    }
    let from = format!(" FROM {ORDERS}");
    let Some((list, rest)) = q.strip_prefix("SELECT ").and_then(|s| s.split_once(&from)) else {
        return Reply::Error("42P01".into(), format!("Group does not exist: `{q}`"));
    };
    let columns = orders_columns();
    let picked: Vec<usize> = if list == "*" {
        (0..columns.len()).collect()
    } else {
        list.split(", ")
            .filter_map(|c| columns.iter().position(|(n, _)| format!("\"{n}\"") == c))
            .collect()
    };
    let limit = rest
        .rsplit_once(" LIMIT ")
        .and_then(|(_, n)| n.parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    Reply::Rows {
        columns: picked.iter().map(|i| columns[*i].clone()).collect(),
        rows: orders_rows()
            .iter()
            .take(limit)
            .map(|r| picked.iter().map(|i| r[*i].clone()).collect())
            .collect(),
    }
}

fn server(method: Method, tls: bool) -> FakeServer {
    fake::start(Script {
        method,
        tls,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap()
}

fn connector(password: &str, settings: Settings) -> Arc<PostgresConnector> {
    let p = password.to_string();
    Arc::new(PostgresConnector::data_virtuality(
        Arc::new(move |_| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

/// The Navigator of the fake virtual database: by schema, then table or view, each item's M
/// `DataVirtuality.Database(server, database)` then `Name`/`Kind` steps; an item's M loads the
/// table over simple queries only, after a startup naming the user, the database and UTF-8 only,
/// inside TLS.
#[test]
fn data_virtuality_navigator_writes_m_that_loads_over_simple_queries() {
    let srv = server(Method::Scram, true);
    let c = connector(PASSWORD, trusted());
    let (items, stopped) =
        bicraft_data::m::navigate::datavirtuality(&srv.server(), "datavirtuality", &options(&c)).unwrap();
    assert!(!stopped);
    let names: Vec<(&str, &str)> = items.iter().map(|i| (i.name.as_str(), i.kind.as_str())).collect();
    assert_eq!(
        names,
        [
            ("dwh.orders", "Table"),
            ("dwh.recent", "View"),
            ("views.sales", "View")
        ]
    );
    let m = &items[0].m;
    for part in [
        format!(
            "Source = DataVirtuality.Database(\"{}\", \"datavirtuality\")",
            srv.server()
        ),
        "dwh_Schema = Source{[Name=\"dwh\",Kind=\"Schema\"]}[Data]".to_string(),
        "orders_Table = dwh_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&part), "{part}\n{m}");
    }

    let t = load_m_with(m, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "id"),
        [CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    assert_eq!(col(&t, "amount")[1], CellValue::Real(-3.25));
    assert_eq!(col(&t, "day")[1], CellValue::DateTime(36_525.0));
    assert_eq!(col(&t, "city")[1], CellValue::Null);
    assert_eq!(col(&t, "flag")[0], CellValue::Bool(true));

    let seen = srv.seen();
    assert!(seen.prepared.is_empty(), "{:?}", seen.prepared);
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls)| u == USER && d == "datavirtuality" && *tls),
        "{:?}",
        seen.logins
    );
    for params in &seen.startup_params {
        let names: Vec<&str> = params.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["user", "database", "client_encoding"], "{params:?}");
    }
}

/// What folds into the statement sent: the columns, a date and number filter (the date cast from
/// text, never `make_date`) and the row limit. A text comparison, a sort and a grouping stay in
/// the evaluator, which gets the right rows even though the fake server filters nothing; no
/// native query.
#[test]
fn data_virtuality_folds_what_its_sql_settles_and_keeps_text_local() {
    let srv = server(Method::Md5, true);
    let c = connector(PASSWORD, trusted());
    let source = format!(
        "let\n    Source = DataVirtuality.Database(\"{}\", \"datavirtuality\"),\n    \
         dwh_Schema = Source{{[Name=\"dwh\",Kind=\"Schema\"]}}[Data],\n    \
         orders_Table = dwh_Schema{{[Name=\"orders\",Kind=\"Table\"]}}[Data],\n    ",
        srv.server()
    );
    let m = format!(
        "{source}Rows = Table.SelectRows(orders_Table, each [day] >= #date(2026, 1, 1) and [qty] > 1),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"day\"}}),\n    Top = Table.FirstN(Cols, 2)\nin\n    Top"
    );
    load_m_with(&m, &options(&c)).unwrap();
    let sent = srv.seen().queries.last().cloned().unwrap_or_default();
    assert!(
        sent.starts_with(&format!("SELECT \"id\", \"day\" FROM {ORDERS} WHERE "))
            && sent.contains("\"day\" >= CAST('2026-01-01' AS DATE)")
            && sent.contains("\"qty\" > 1")
            && sent.ends_with(" LIMIT 2"),
        "{sent}"
    );

    // the fake ignores WHERE: only the evaluator's own filter keeps Paris alone
    let m = format!(
        "{source}Rows = Table.SelectRows(orders_Table, each [city] = \"Paris\"),\n    \
         Sorted = Table.Sort(Rows, {{{{\"id\", Order.Descending}}}}),\n    \
         Grouped = Table.Group(Sorted, {{\"city\"}}, {{{{\"n\", Table.RowCount, Int64.Type}}}})\nin\n    Grouped"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "city"), [CellValue::Text("Paris".into())]);
    assert_eq!(col(&t, "n"), [CellValue::Int(1)]);
    let seen = srv.seen();
    for q in seen.queries.iter().filter(|q| q.contains(ORDERS)) {
        for gated in ["Paris", "ORDER BY", "GROUP BY", "COLLATE", "make_date", "E'"] {
            assert!(!q.contains(gated), "{gated}: {q}");
        }
    }
    assert!(seen.prepared.is_empty(), "{:?}", seen.prepared);

    let mut s = c
        .open(
            DATAVIRTUALITY_FUNCTION,
            &[Arg::Text(srv.server()), Arg::Text("datavirtuality".into())],
        )
        .unwrap();
    assert!(!s.folds_sort() && !s.folds_group() && !s.folds_join() && !s.folds_text_order());
    let native = NativeQuery {
        query: "select 1".into(),
        parameters: Arg::Null,
        fold: false,
    };
    assert!(s.native_query(&[], &native).is_err());
}

/// A server named without a port is reached on 35433, the port Learn gives; a refused sign-in is
/// a credentials error, and neither it, a server error nor a network error holds the password;
/// the options record must be empty.
#[test]
fn data_virtuality_default_port_password_and_options() {
    // nothing listens on 127.0.0.1:35433: the error names the port tried
    let short = Settings {
        connect_timeout: Duration::from_secs(3),
        ..trusted()
    };
    let mut s = connector(PASSWORD, short)
        .open(
            DATAVIRTUALITY_FUNCTION,
            &[Arg::Text("127.0.0.1".into()), Arg::Text("datavirtuality".into())],
        )
        .unwrap();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network);
    assert!(e.message.contains("127.0.0.1:35433"), "{}", e.message);
    assert!(
        !e.message.contains(PASSWORD),
        "the network error holds the password"
    );

    // a wrong password: a credentials error without the password tried or the right one
    let srv = server(Method::Scram, true);
    let wrong = "dv-wrong-Pa55";
    let mut s = connector(wrong, trusted())
        .open(
            DATAVIRTUALITY_FUNCTION,
            &[Arg::Text(srv.server()), Arg::Text("datavirtuality".into())],
        )
        .unwrap();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    let shown = format!("{e:?} {}", e.message);
    assert!(
        !shown.contains(wrong) && !shown.contains(PASSWORD),
        "the credentials error holds a password"
    );
    assert_eq!(srv.seen().auth, ["refused"]);

    // a server error: a catchable M error named after Data Virtuality, without the password
    let m = format!(
        "let r = try Table.RowCount(DataVirtuality.Database(\"{}\", \"datavirtuality\"){{[Name=\"views\",Kind=\"Schema\"]}}[Data]{{[Name=\"sales\",Kind=\"View\"]}}[Data]) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector(PASSWORD, trusted()))).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    let message = format!("{:?}", col(&t, "message"));
    assert!(message.contains("Data Virtuality: 42P01:"), "{message}");
    assert!(!message.contains(PASSWORD), "the server error holds the password");

    // options: none documented, so only null or an empty record
    let c = connector(PASSWORD, trusted());
    let open = |args: Vec<Arg>| c.open(DATAVIRTUALITY_FUNCTION, &args).map(|_| ());
    let (srv_arg, db) = (
        Arg::Text("dv.example.com".into()),
        Arg::Text("datavirtuality".into()),
    );
    assert!(open(vec![srv_arg.clone(), db.clone(), Arg::Null]).is_ok());
    assert!(open(vec![srv_arg.clone(), db.clone(), Arg::Record(Vec::new())]).is_ok());
    let e = open(vec![
        srv_arg.clone(),
        db.clone(),
        Arg::Record(vec![("CommandTimeout".into(), Arg::Duration(60_000))]),
    ])
    .unwrap_err();
    assert!(e.message.contains("`CommandTimeout`"), "{}", e.message);
    assert!(open(vec![srv_arg.clone(), db.clone(), Arg::Text("x".into())]).is_err());
    assert!(open(vec![srv_arg.clone(), Arg::Text(" ".into())]).is_err());
    assert!(open(vec![Arg::Text("a b".into()), db]).is_err());
    assert!(c.handles(DATAVIRTUALITY_FUNCTION) && !c.handles("PostgreSQL.Database"));
    assert_eq!(c.name(), "datavirtuality");
    assert!(!super::connector(USER, PASSWORD).handles(DATAVIRTUALITY_FUNCTION));
}

//! IBM Netezza's connector (G21) end to end against the scripted fake Netezza server
//! (src/fake/netezza.rs): the handshake, TLS, the sign-ins, flat and hierarchical navigation, a
//! table's types read from binary records, folding, errors and hostile answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteValue};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, SourceOptions};
use bicraft_postgres::fake::netezza::{self as nzfake, Col, FakeServer, Method, Reply, Script};
use bicraft_postgres::netezza::NetezzaConnector;
use bicraft_postgres::nz_proto::op;
use bicraft_postgres::{Credential, Password, Settings, sql};

use super::{USER, col, trusted};

const PASSWORD: &str = "nz-s3cret!";
const ORDERS: &str = "\"ADMIN\".\"ORDERS\"";

fn orders_columns() -> Vec<(&'static str, Col)> {
    vec![
        ("ID", Col::Int4),
        ("DAY", Col::Date),
        ("QTY", Col::Int1),
        ("AMOUNT", Col::Numeric(12, 2)),
        ("BIG", Col::Numeric(30, 3)),
        ("CITY", Col::Varchar),
        ("CODE", Col::Char(4)),
        ("NOTE", Col::NVarchar),
        ("STAMP", Col::Timestamp),
        ("RATIO", Col::Float8),
        ("FLAG", Col::Bool),
        ("N8", Col::Int8),
        ("SMALL", Col::Int2),
        ("CLOCK", Col::Time),
    ]
}

fn orders_rows() -> Vec<Vec<Option<String>>> {
    let row = |cells: &[Option<&str>]| cells.iter().map(|c| c.map(str::to_string)).collect();
    vec![
        row(&[
            Some("1"),
            Some("2026-01-05"),
            Some("3"),
            Some("12.50"),
            Some("-123456789012345678901.250"),
            Some("Café"),
            Some("AB"),
            Some("日本"),
            Some("2026-12-02 13:45:30.25"),
            Some("0.5"),
            Some("t"),
            Some("-9000000000"),
            Some("-7"),
            Some("13:45:30"),
        ]),
        row(&[
            Some("2"),
            Some("1999-12-31"),
            Some("-1"),
            Some("-3.25"),
            None,
            None,
            None,
            Some("x"),
            None,
            None,
            Some("f"),
            None,
            None,
            None,
        ]),
    ]
}

/// The columns a `SELECT` names, picked from `ORDERS`, and its `LIMIT`.
fn orders_answer(q: &str) -> Reply {
    let columns: Vec<(String, Col)> = orders_columns()
        .into_iter()
        .map(|(n, c)| (n.to_string(), c))
        .collect();
    let list = q
        .trim_start_matches("SELECT ")
        .split(" FROM ")
        .next()
        .unwrap_or_default();
    let picked: Vec<usize> = if list == "*" {
        (0..columns.len()).collect()
    } else {
        list.split(", ")
            .filter_map(|c| columns.iter().position(|(n, _)| format!("\"{n}\"") == c))
            .collect()
    };
    let limit = q
        .rsplit_once(" LIMIT ")
        .and_then(|(_, n)| n.trim().parse::<usize>().ok())
        .unwrap_or(usize::MAX);
    Reply::Records {
        columns: picked.iter().map(|i| columns[*i].clone()).collect(),
        rows: orders_rows()
            .iter()
            .take(limit)
            .map(|r| picked.iter().map(|i| r[*i].clone()).collect())
            .collect(),
    }
}

/// A record description of one fixed `INT8` field whose offset lies past every record.
fn broken() -> Reply {
    let mut out = nzfake::frame(b'T', &nzfake::row_description(&[("N".into(), Col::Int8)]));
    let mut x = nzfake::dbos_description(&[("N".into(), Col::Int8)]);
    // the field's offset (the fourth word of its entry, after the 9-word header)
    let at = 9 * 4 + 3 * 4;
    x[at..at + 4].copy_from_slice(&4000i32.to_be_bytes());
    out.extend(nzfake::frame(b'X', &x));
    out.extend(nzfake::record_message(&[0u8; 12]));
    out.extend(nzfake::frame(b'C', b"SELECT\0"));
    out.extend(nzfake::frame(b'Z', &[]));
    Reply::Raw(out)
}

fn answer(q: &str) -> Reply {
    match q {
        s if s == sql::NETEZZA_OBJECTS => Reply::text(
            &[
                ("SCHEMA", Col::Varchar),
                ("TABLENAME", Col::Varchar),
                ("?COLUMN?", Col::Varchar),
            ],
            &[
                &[Some("ADMIN"), Some("BROKEN"), Some("TABLE")],
                &[Some("ADMIN"), Some("ENDLESS"), Some("TABLE")],
                &[Some("ADMIN"), Some("ORDERS"), Some("TABLE")],
                &[Some("ADMIN"), Some("RECENT"), Some("VIEW")],
                &[Some("STORE"), Some("ITEMS"), Some("TABLE")],
            ],
        ),
        s if s.contains("FROM \"ADMIN\".\"BROKEN\"") => broken(),
        // rows without end, each a record
        s if s.contains("FROM \"ADMIN\".\"ENDLESS\"") => {
            let cols = [("N".to_string(), Col::Int8)];
            let mut out = nzfake::frame(b'T', &nzfake::row_description(&cols));
            out.extend(nzfake::frame(b'X', &nzfake::dbos_description(&cols)));
            let rec = nzfake::record_message(&nzfake::record(&cols, &[Some("1".into())]));
            for _ in 0..200_000 {
                out.extend_from_slice(&rec);
            }
            Reply::Raw(out)
        }
        s if s.contains(&format!("FROM {ORDERS}")) => orders_answer(s),
        _ => Reply::Error(format!("Relation in `{q}` does not exist")),
    }
}

fn server(method: Method, tls: bool, version: i16) -> FakeServer {
    nzfake::start(Script {
        method,
        tls,
        version,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap()
}

fn connector(password: &str, settings: Settings) -> Arc<NetezzaConnector> {
    let p = password.to_string();
    Arc::new(NetezzaConnector::new(
        Arc::new(move |_| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&p),
            })
        }),
        settings,
    ))
}

fn options(c: &Arc<NetezzaConnector>) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

fn plain() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

/// `Netezza.Database` navigated flat, by schema and item (the default navigation), then `body`.
fn flat_m(srv: &FakeServer, body: &str) -> String {
    format!(
        "let\n    Source = Netezza.Database(\"{}\", \"sales\"),\n    \
         ORDERS = Source{{[Schema=\"ADMIN\",Item=\"ORDERS\"]}}[Data]{body}",
        srv.server()
    )
}

fn open(c: &NetezzaConnector, srv: &FakeServer) -> Box<dyn bicraft_data::connect::Source> {
    c.open(
        "Netezza.Database",
        &[Arg::Text(srv.server()), Arg::Text("sales".into())],
    )
    .unwrap()
}

/// The handshake (version 6, the database in upper case, only-secured TLS, the client's
/// information without host or user name), the SHA-256 sign-in, the drivers' setup statements
/// under command number -1 then queries numbered from 1, the flat Navigator of the catalogue's
/// text rows, a table's values from binary records (integers of each width, numerics of one and
/// four words, Latin-1 and UTF-8 text, a padded `CHAR`, dates, times and timestamps, nulls), and
/// a filter and a row limit folded in Netezza's dialect, the sort left to the evaluator.
#[test]
fn netezza_navigates_signs_in_and_reads_records() {
    let srv = server(Method::Sha256, true, 6);
    let c = connector(PASSWORD, trusted());
    let nav = load_m_with(
        &format!(
            "Table.RemoveColumns(Netezza.Database(\"{}\", \"sales\"), {{\"Data\"}})",
            srv.server()
        ),
        &options(&c),
    )
    .unwrap();
    assert_eq!(col(&nav, "Name")[2], CellValue::Text("ADMIN.ORDERS".into()));
    assert_eq!(col(&nav, "Kind")[3], CellValue::Text("View".into()));
    assert_eq!(col(&nav, "Schema")[4], CellValue::Text("STORE".into()));

    let mut s = open(&c, &srv);
    let r = s
        .fetch(
            &RemoteQuery {
                table: vec!["ADMIN.ORDERS".into()],
                ..RemoteQuery::default()
            },
            10,
        )
        .unwrap();
    let row = &r.rows[0];
    assert_eq!(row[0], RemoteValue::Int(1));
    assert_eq!(
        row[1],
        RemoteValue::Date {
            year: 2026,
            month: 1,
            day: 5
        }
    );
    assert_eq!(row[2], RemoteValue::Int(3));
    assert_eq!(row[3], RemoteValue::Decimal("12.50".into()));
    assert_eq!(row[4], RemoteValue::Decimal("-123456789012345678901.250".into()));
    assert_eq!(row[5], RemoteValue::Text("Café".into()));
    assert_eq!(row[6], RemoteValue::Text("AB  ".into()));
    assert_eq!(row[7], RemoteValue::Text("日本".into()));
    assert_eq!(
        row[8],
        RemoteValue::DateTime {
            year: 2026,
            month: 12,
            day: 2,
            millis: 49_530_250
        }
    );
    assert_eq!(row[9], RemoteValue::Double(0.5));
    assert_eq!(row[10], RemoteValue::Logical(true));
    assert_eq!(row[11], RemoteValue::Int(-9_000_000_000));
    assert_eq!(row[12], RemoteValue::Int(-7));
    assert_eq!(row[13], RemoteValue::Time { millis: 49_530_000 });
    let second = &r.rows[1];
    assert_eq!(second[2], RemoteValue::Int(-1));
    assert_eq!(second[3], RemoteValue::Decimal("-3.25".into()));
    assert!(second[4..7].iter().all(|v| *v == RemoteValue::Null), "{second:?}");
    assert_eq!(second[7], RemoteValue::Text("x".into()));
    // the column types come from the row description
    let ty = |n: &str| r.columns.iter().find(|c| c.name == n).map(|c| c.ty);
    use bicraft_data::connect::RemoteType as T;
    assert_eq!(
        [ty("QTY"), ty("AMOUNT"), ty("STAMP"), ty("CODE"), ty("NOTE")],
        [
            Some(T::Int8),
            Some(T::Decimal),
            Some(T::DateTime),
            Some(T::Text),
            Some(T::Text)
        ]
    );
    assert!(!s.folds_sort() && !s.folds_group());

    let m = flat_m(
        &srv,
        ",\n    Rows = Table.SelectRows(ORDERS, each [DAY] >= #date(2026, 1, 1) and [CITY] <> \"a\\b\"),\n    \
         Cols = Table.SelectColumns(Rows, {\"ID\", \"CITY\"}),\n    \
         Top = Table.FirstN(Cols, 1),\n    \
         Sorted = Table.Sort(Top, {{\"ID\", Order.Descending}})\nin\n    Sorted",
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(1)]);
    assert_eq!(col(&t, "CITY"), [CellValue::Text("Café".into())]);

    let seen = srv.seen();
    let sent = seen.queries.last().map(|(_, q)| q.clone()).unwrap_or_default();
    assert!(
        sent.starts_with("SELECT \"ID\", \"CITY\" FROM \"ADMIN\".\"ORDERS\"")
            && sent.contains("\"DAY\" >= CAST('2026-01-01' AS DATE)")
            && sent.contains("('a' || CHR(92) || 'b')")
            && sent.ends_with("LIMIT 1"),
        "{sent}"
    );
    // the sort ran in the evaluator: no table statement orders its rows
    assert!(
        seen.queries
            .iter()
            .all(|(_, q)| !q.contains(ORDERS) || !q.contains("ORDER BY")),
        "{:?}",
        seen.queries
    );
    // the setup statements of each connection under -1, then 1, 2, …
    let commands: Vec<i32> = seen.queries.iter().map(|(n, _)| *n).collect();
    assert_eq!(&commands[..3], [-1, -1, 1], "{:?}", seen.queries);
    assert_eq!(seen.queries[0].1, "set nz_encoding to 'utf8'");
    assert!(seen.versions.iter().all(|v| *v == 6));
    assert!(
        seen.databases.iter().all(|d| d == "SALES"),
        "{:?}",
        seen.databases
    );
    assert!(seen.levels.iter().all(|l| *l == 3));
    assert!(seen.users.iter().all(|u| u == USER));
    assert!(seen.auth.iter().all(|a| a == "ok sha256"), "{:?}", seen.auth);
    // the password itself never travels: its salted hash does
    assert!(
        seen.answers
            .iter()
            .all(|a| !a.contains(PASSWORD) && a.len() == 43)
    );
    assert_eq!(
        seen.information[..10],
        [
            op::USER,
            op::APPNAME,
            op::CLIENT_OS,
            op::CLIENT_HOST_NAME,
            op::CLIENT_OS_USER,
            op::PROTOCOL,
            op::REMOTE_PID,
            op::CLIENT_TYPE,
            op::VARLENA_64BIT,
            op::CLIENT_DONE
        ]
    );
}

/// `HierarchicalNavigation = true` lists the schemas then their tables and views; the
/// options Learn documents are read (`NormalizeDatabaseName = false` keeps the name as typed),
/// others refused; an older server's handshake version is taken (4: no 64-bit lengths; 3: no
/// client names); MD5 over plain TCP when encryption is off.
#[test]
fn netezza_hierarchy_options_and_versions() {
    let srv = server(Method::Md5, false, 4);
    let c = connector(PASSWORD, plain());
    let src = format!(
        "Netezza.Database(\"{}\", \"Sales\", [HierarchicalNavigation = true, NormalizeDatabaseName = false, \
         CreateNavigationProperties = false, CommandTimeout = #duration(0, 0, 5, 0)])",
        srv.server()
    );
    let schemas = load_m_with(&format!("Table.RemoveColumns({src}, {{\"Data\"}})"), &options(&c)).unwrap();
    assert_eq!(
        col(&schemas, "Name"),
        [CellValue::Text("ADMIN".into()), CellValue::Text("STORE".into())]
    );
    assert_eq!(col(&schemas, "Kind")[0], CellValue::Text("Schema".into()));
    let m = format!(
        "let\n    Source = {src},\n    ADMIN_Schema = Source{{[Name=\"ADMIN\",Kind=\"Schema\"]}}[Data],\n    \
         ORDERS_Table = ADMIN_Schema{{[Name=\"ORDERS\",Kind=\"Table\"]}}[Data]\nin\n    \
         #table({{\"n\"}}, {{{{Table.RowCount(ORDERS_Table)}}}})"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(2)]);
    let seen = srv.seen();
    assert_eq!(seen.versions[..2], [6, 4]);
    assert!(
        seen.databases.iter().all(|d| d == "Sales"),
        "{:?}",
        seen.databases
    );
    assert!(seen.levels.iter().all(|l| *l == 1));
    assert!(seen.auth.iter().all(|a| a == "ok md5"), "{:?}", seen.auth);
    assert!(seen.information.contains(&op::APPNAME) && !seen.information.contains(&op::VARLENA_64BIT));

    let old = server(Method::Sha256, true, 3);
    let mut s = open(&connector(PASSWORD, trusted()), &old);
    assert_eq!(s.list(&[]).unwrap().len(), 5);
    assert!(!old.seen().information.contains(&op::APPNAME));

    for bad in ["[Query = \"select 1\"]", "[HierarchicalNavigation = 1]", "\"x\""] {
        let e = load_m_with(
            &format!("Netezza.Database(\"{}\", \"sales\", {bad})", srv.server()),
            &options(&c),
        )
        .unwrap_err();
        assert!(e.to_string().contains("Netezza.Database"), "{bad}: {e}");
    }
}

/// A wrong password is a credentials error that never repeats it; the password in clear text is
/// never sent over plain TCP; a Kerberos sign-in is refused with the reason; a server without
/// TLS is refused when encryption is on; a server error is a catchable `DataSource.Error` and the
/// connection stays usable; no native query.
#[test]
fn netezza_refusals_and_errors() {
    let srv = server(Method::Sha256, true, 6);
    let mut s = open(&connector("wrong-pass", trusted()), &srv);
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("password authentication failed") && !e.message.contains("wrong-pass"));
    assert_eq!(srv.seen().auth, ["refused"]);

    let clear = server(Method::Cleartext, false, 6);
    let e = open(&connector(PASSWORD, plain()), &clear).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(clear.seen().answers.is_empty());
    let clear_tls = server(Method::Cleartext, true, 6);
    assert!(
        open(&connector(PASSWORD, trusted()), &clear_tls)
            .list(&[])
            .is_ok()
    );

    let krb = server(Method::Kerberos, true, 6);
    let e = open(&connector(PASSWORD, trusted()), &krb).list(&[]).unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::Unsupported && e.message.contains("Kerberos"),
        "{e:?}"
    );

    let no_tls = server(Method::Sha256, false, 6);
    let e = open(&connector(PASSWORD, trusted()), &no_tls)
        .list(&[])
        .unwrap_err();
    assert!(
        e.message.contains("does not accept encrypted connections"),
        "{e:?}"
    );
    assert!(no_tls.seen().answers.is_empty());

    let c = connector(PASSWORD, trusted());
    let mut s = open(&c, &srv);
    let e = s
        .fetch(
            &RemoteQuery {
                table: vec!["STORE.ITEMS".into()],
                ..RemoteQuery::default()
            },
            10,
        )
        .unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::DataSource && e.message.starts_with("Netezza: ERROR:"),
        "{e:?}"
    );
    assert_eq!(s.list(&[]).unwrap().len(), 5);
    let t = load_m_with(
        &flat_m(
            &srv,
            "\nin\n    #table({\"n\"}, {{try Table.RowCount(Source{[Schema=\"STORE\",Item=\"ITEMS\"]}[Data]) otherwise -1}})",
        ),
        &options(&c),
    )
    .unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(-1)]);
    assert!(
        s.native_query(
            &[],
            &bicraft_data::connect::NativeQuery {
                query: "select 1".into(),
                parameters: Arg::Null,
                fold: false,
            }
        )
        .is_err()
    );
}

/// Hostile answers are bounded: a record whose field lies past its end is the query's error
/// and the connection is reused; rows past the row limit stop the read; a message longer than
/// the cap is refused without reading it.
#[test]
fn netezza_hostile_answers_are_bounded() {
    let srv = server(Method::Sha256, true, 6);
    let c = connector(PASSWORD, trusted());
    let mut s = open(&c, &srv);
    let q = |t: &str| RemoteQuery {
        table: vec![t.into()],
        ..RemoteQuery::default()
    };
    let e = s.fetch(&q("ADMIN.BROKEN"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(s.fetch(&q("ADMIN.ORDERS"), 10).is_ok());
    let start = Instant::now();
    let e = s.fetch(&q("ADMIN.ENDLESS"), 1000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(start.elapsed() < Duration::from_secs(10));

    let small = connector(
        PASSWORD,
        Settings {
            max_message_bytes: 64,
            ..trusted()
        },
    );
    let e = open(&small, &srv).fetch(&q("ADMIN.ORDERS"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
}

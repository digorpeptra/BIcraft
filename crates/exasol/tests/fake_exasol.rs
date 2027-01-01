//! The Exasol connector end to end against the scripted fake server (src/fake.rs): TLS, plain TCP
//! and certificate fingerprints, the WebSocket handshake, the RSA sign-in, navigation, folding into
//! the SELECT sent, every mapped type, native statements, rows over several fetches, SQL errors
//! as M errors, and hostile servers (endless and dripping answers, oversized frames, endless
//! heartbeats). No real Exasol server is involved.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_exasol::fake::{self, Col, FakeServer, Reply, Script};
use bicraft_exasol::{Credential, ExasolConnector, Password, Settings, sql, tls};

#[path = "fake_exasol/real_server.rs"]
mod real_server;

const USER: &str = "REPORTER";
const PASSWORD: &str = "Exa-s3cret!é";
const ORDERS: &str = "\"SHOP\".\"ORDERS\"";

fn orders_columns() -> Vec<Col> {
    vec![
        Col::decimal("ID", 18, 0),
        Col::of("DAY", "DATE"),
        Col::decimal("AMOUNT", 9, 2),
        Col::varchar("CITY"),
        Col::of("STAMP", "TIMESTAMP"),
        Col::of("FLAG", "BOOLEAN"),
        Col::decimal("BIG", 36, 0),
        Col::of("RATIO", "DOUBLE"),
        Col::new("CODE", r#"{"type":"CHAR","size":2,"characterSet":"ASCII"}"#),
        Col::new(
            "LOCALSTAMP",
            r#"{"type":"TIMESTAMP WITH LOCAL TIME ZONE","withLocalTimeZone":true}"#,
        ),
        Col::new(
            "SPAN",
            r#"{"type":"INTERVAL DAY TO SECOND","precision":2,"fraction":3}"#,
        ),
        Col::new("MONTHS", r#"{"type":"INTERVAL YEAR TO MONTH","precision":2}"#),
        Col::new("HASH", r#"{"type":"HASHTYPE","size":16}"#),
    ]
}

fn orders_rows() -> Vec<Vec<String>> {
    let t = |s: &str| s.to_string();
    vec![
        vec![
            t("1"),
            t("\"2026-01-05\""),
            t("\"12.50\""),
            t("\"Zoë 😀\""),
            t("\"2026-12-02 13:45:30.250000\""),
            t("true"),
            t("123456789012345678901234567890"),
            t("0.5"),
            t("\"ab\""),
            t("\"1999-12-31 23:59:59.000000\""),
            t("\"+04 03:02:01.000\""),
            t("\"+01-02\""),
            t("\"0123456789abcdef0123456789abcdef\""),
        ],
        vec![
            t("2"),
            t("null"),
            t("-3.25"),
            t("null"),
            t("null"),
            t("false"),
            t("null"),
            t("null"),
            t("null"),
            t("null"),
            t("null"),
            t("null"),
            t("null"),
        ],
    ]
}

fn names() -> Vec<String> {
    orders_columns().iter().map(|c| c.name.clone()).collect()
}

fn select_of(names: &[String]) -> String {
    let cols: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("SELECT {} FROM {ORDERS}", cols.join(", "))
}

const FOLDED: &str = "SELECT \"ID\", \"AMOUNT\" FROM \"SHOP\".\"ORDERS\" WHERE \"ID\" >= 2 AND \"DAY\" >= DATE'2026-01-01' \
     AND (\"ID\" <> 5 OR \"ID\" IS NULL) ORDER BY \"AMOUNT\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST LIMIT 2";

const NATIVE: &str = "SELECT 42 AS N, 'é' AS T";

/// Many rows: several fetches.
const MANY: &str = "SELECT N FROM MANY";
const MANY_ROWS: usize = 2500;

fn objects() -> Reply {
    Reply::rows(
        &[
            Col::varchar("TABLE_SCHEMA"),
            Col::varchar("TABLE_NAME"),
            Col::varchar("'TABLE'"),
        ],
        &[
            &["\"SHOP\"", "\"ORDERS\"", "\"TABLE\""],
            &["\"SHOP\"", "\"RECENT\"", "\"VIEW\""],
            &["\"STOCK\"", "\"ITEMS\"", "\"TABLE\""],
        ],
    )
}

/// The answers of the fake server.
fn answer(q: &str) -> Reply {
    match q {
        s if s == sql::OBJECTS => objects(),
        s if s == sql::columns(ORDERS) => Reply::Rows {
            columns: orders_columns(),
            rows: vec![],
        },
        s if s == select_of(&names()) => Reply::Rows {
            columns: orders_columns(),
            rows: orders_rows(),
        },
        FOLDED => Reply::rows(
            &[Col::decimal("ID", 18, 0), Col::decimal("AMOUNT", 9, 2)],
            &[&["2", "\"-3.25\""]],
        ),
        NATIVE => Reply::rows(&[Col::decimal("N", 2, 0), Col::varchar("T")], &[&["42", "\"é\""]]),
        MANY => Reply::Rows {
            columns: vec![Col::varchar("N")],
            rows: (0..MANY_ROWS)
                .map(|i| vec![format!("\"row {i:0>300}\"")])
                .collect(),
        },
        "INSERT INTO T VALUES (1)" => Reply::Count(1),
        // a hostile answer: rows of no columns
        "SELECT NOTHING" => Reply::Rows {
            columns: vec![],
            rows: vec![vec![]; 5],
        },
        "SELECT ENDLESS" => Reply::Endless,
        "SELECT PONGS" => Reply::Pongs,
        // a frame that announces 2^62 bytes
        "SELECT HUGE" => {
            let mut b = vec![0x81, 127];
            b.extend_from_slice(&(1u64 << 62).to_be_bytes());
            Reply::Raw(b)
        }
        _ => Reply::error("42000", "object SHOP.NOTHERE not found [line 1, column 15]"),
    }
}

fn script() -> Script {
    Script::new(USER, PASSWORD, Arc::new(answer))
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<ExasolConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(ExasolConnector::new(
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

fn connector() -> Arc<ExasolConnector> {
    connector_with(USER, PASSWORD, trusted())
}

fn options(c: &Arc<ExasolConnector>) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// The navigation query of `SHOP.ORDERS`, then `body`.
fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = Exasol.Database(\"{}\", \"Yes\"),\n    \
         SHOP_Schema = Source{{[Name=\"SHOP\",Kind=\"Schema\"]}}[Data],\n    \
         ORDERS_Table = SHOP_Schema{{[Name=\"ORDERS\",Kind=\"Table\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector()))
}

fn source_on(c: &Arc<ExasolConnector>, server: &str, encrypted: &str) -> Box<dyn Source> {
    c.open(
        "Exasol.Database",
        &[Arg::Text(server.into()), Arg::Text(encrypted.into())],
    )
    .unwrap()
}

/// `q` run as a native statement on `server`.
fn native_on(
    c: &Arc<ExasolConnector>,
    server: &str,
    encrypted: &str,
    q: &str,
) -> Result<bicraft_data::connect::RemoteRows, bicraft_data::connect::ConnectError> {
    let nq = bicraft_data::connect::NativeQuery {
        query: q.into(),
        parameters: Arg::Null,
        fold: false,
    };
    let mut root = source_on(c, server, encrypted);
    let mut t = root.native_query(&[], &nq)?.unwrap();
    t.fetch(&RemoteQuery::default(), 100_000)
}

fn native(
    srv: &FakeServer,
    q: &str,
) -> Result<bicraft_data::connect::RemoteRows, bicraft_data::connect::ConnectError> {
    native_on(&connector(), &srv.server(), "Yes", q)
}

fn orders_query() -> RemoteQuery {
    RemoteQuery {
        table: vec!["SHOP".into(), "ORDERS".into()],
        ..RemoteQuery::default()
    }
}

#[test]
fn the_rsa_sign_in_and_a_wrong_password_refused() {
    let srv = fake::start(script()).unwrap();
    let r = native(&srv, NATIVE).unwrap();
    assert_eq!(
        r.rows,
        [vec![RemoteValue::Int(42), RemoteValue::Text("é".into())]]
    );
    let seen = srv.seen();
    assert_eq!(seen.versions, [3]);
    assert_eq!(seen.logins, [USER]);
    assert_eq!(seen.auth, ["ok"]);
    // auto-commit and the command timeout as the statement timeout
    assert_eq!(seen.attributes, [r#"{"autocommit":true,"queryTimeout":600}"#]);
    // the source said goodbye when it was dropped
    assert_eq!(seen.disconnects, 1);

    let wrong = connector_with(USER, "not-the-password", trusted());
    let e = native_on(&wrong, &srv.server(), "Yes", NATIVE).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("authentication failed"), "{e:?}");
    assert!(!e.message.contains("not-the-password"));
    assert_eq!(srv.seen().auth, ["ok", "refused"]);
    assert!(srv.seen().queries.len() == 1);
}

#[test]
fn every_mapped_type_reads_with_its_nulls() {
    let srv = fake::start(script()).unwrap();
    let r = source_on(&connector(), &srv.server(), "Yes")
        .fetch(&orders_query(), 10)
        .unwrap();
    use RemoteType as T;
    let ty: Vec<_> = r.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        ty,
        [
            ("ID", T::Int64),
            ("DAY", T::Date),
            ("AMOUNT", T::Decimal),
            ("CITY", T::Text),
            ("STAMP", T::DateTime),
            ("FLAG", T::Logical),
            ("BIG", T::Decimal),
            ("RATIO", T::Double),
            ("CODE", T::Text),
            ("LOCALSTAMP", T::DateTime),
            ("SPAN", T::Text),
            ("MONTHS", T::Text),
            ("HASH", T::Text),
        ]
    );
    assert_eq!(
        r.rows[0],
        [
            RemoteValue::Int(1),
            RemoteValue::Date {
                year: 2026,
                month: 1,
                day: 5
            },
            RemoteValue::Decimal("12.50".into()),
            RemoteValue::Text("Zoë 😀".into()),
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 2,
                millis: 49_530_250,
            },
            RemoteValue::Logical(true),
            RemoteValue::Decimal("123456789012345678901234567890".into()),
            RemoteValue::Double(0.5),
            RemoteValue::Text("ab".into()),
            RemoteValue::DateTime {
                year: 1999,
                month: 12,
                day: 31,
                millis: 86_399_000
            },
            RemoteValue::Text("+04 03:02:01.000".into()),
            RemoteValue::Text("+01-02".into()),
            RemoteValue::Text("0123456789abcdef0123456789abcdef".into()),
        ]
    );
    let second = &r.rows[1];
    assert_eq!(second[2], RemoteValue::Decimal("-3.25".into()));
    assert_eq!(second[5], RemoteValue::Logical(false));
    for (i, v) in second.iter().enumerate() {
        if ![0, 2, 5].contains(&i) {
            assert_eq!(*v, RemoteValue::Null, "column {i}");
        }
    }
}

#[test]
fn navigation_folding_and_the_model_load() {
    let srv = fake::start(script()).unwrap();
    let t = load(&srv, "\nin\n    ORDERS_Table").unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(
        t.column("ID").unwrap().values,
        [CellValue::Int(1), CellValue::Int(2)]
    );
    assert_eq!(
        t.column("CITY").unwrap().values,
        [CellValue::Text("Zoë 😀".into()), CellValue::Null]
    );
    let seen = srv.seen();
    assert_eq!(
        seen.queries,
        [
            sql::OBJECTS.to_string(),
            sql::columns(ORDERS),
            select_of(&names())
        ]
    );

    let srv = fake::start(script()).unwrap();
    let t = load(
        &srv,
        ",\n    Kept = Table.SelectRows(ORDERS_Table, each [ID] >= 2 and [DAY] >= #date(2026, 1, 1) and [ID] <> 5),\n    \
         Two = Table.SelectColumns(Kept, {\"ID\", \"AMOUNT\"}),\n    \
         Sorted = Table.Sort(Two, {{\"AMOUNT\", Order.Descending}, {\"ID\", Order.Ascending}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().queries.last().map(String::as_str), Some(FOLDED));

    // Value.NativeQuery on the server's node runs the statement as written
    let srv = fake::start(script()).unwrap();
    let m = format!(
        "let\n    Source = Exasol.Database(\"{}\", \"Yes\"),\n    \
         Native = Value.NativeQuery(Source, \"{NATIVE}\", null, [EnableFolding=false])\nin\n    Native",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector())).unwrap();
    assert_eq!(t.column("N").unwrap().values, [CellValue::Int(42)]);
    assert_eq!(srv.seen().queries, [NATIVE]);

    let mut s = source_on(&connector(), &srv.server(), "Yes");
    let list = |s: &mut Box<dyn Source>, path: &[String]| -> Vec<(String, String)> {
        s.list(path)
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.kind))
            .collect()
    };
    let pair = |n: &str, k: &str| (n.to_string(), k.to_string());
    assert_eq!(
        list(&mut s, &[]),
        [pair("SHOP", "Schema"), pair("STOCK", "Schema")]
    );
    assert_eq!(
        list(&mut s, &["SHOP".into()]),
        [pair("ORDERS", "Table"), pair("RECENT", "View")]
    );
    let all = select_of(&names());
    assert_eq!(s.native(&orders_query()).unwrap().as_deref(), Some(all.as_str()));
    assert!(s.columns(&["SHOP".into()]).is_err());
}

#[test]
fn rows_over_several_fetches_then_the_handle_is_closed() {
    let srv = fake::start(script()).unwrap();
    let r = native(&srv, MANY).unwrap();
    assert_eq!(r.rows.len(), MANY_ROWS);
    assert_eq!(
        r.rows.last(),
        Some(&vec![RemoteValue::Text(format!("row {:0>300}", MANY_ROWS - 1))])
    );
    let seen = srv.seen();
    // the answer held 1000 rows, each fetch at most 1000 more, from where the last stopped
    assert_eq!(seen.fetches, [(1, 1000, 5 << 20), (1, 2000, 5 << 20)]);
    assert_eq!(seen.closes, 1);
    let mut root = source_on(&connector(), &srv.server(), "Yes");
    let nq = bicraft_data::connect::NativeQuery {
        query: MANY.into(),
        parameters: Arg::Null,
        fold: false,
    };
    let e = root
        .native_query(&[], &nq)
        .unwrap()
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
}

#[test]
fn heartbeats_and_fragments_between_answers_are_read_through() {
    let srv = fake::start(Script {
        ping: true,
        fragment: 7,
        ..script()
    })
    .unwrap();
    let r = native(&srv, NATIVE).unwrap();
    assert_eq!(r.rows.len(), 1);
    // each ping before an answer got its pong (the server reads the last one, the disconnect's,
    // no more): the login, the sign-in and the statement
    assert_eq!(srv.seen().pongs, 3);
}

#[test]
fn errors_are_m_errors() {
    let srv = fake::start(script()).unwrap();
    let e = native(&srv, "SELECT * FROM SHOP.NOTHERE").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert_eq!(
        e.message,
        "Exasol: SQL error 42000: object SHOP.NOTHERE not found [line 1, column 15]"
    );
    let e = native(&srv, "INSERT INTO T VALUES (1)").unwrap_err();
    assert!(e.message.contains("returned no rows"), "{e:?}");
    let e = native(&srv, "SELECT NOTHING").unwrap_err();
    assert!(e.message.contains("without columns"), "{e:?}");
    // a garbled answer is a protocol error, never a panic
    let raw = fake::start(Script {
        answer: Arc::new(|_| Reply::Raw(vec![0xFF; 40])),
        ..script()
    })
    .unwrap();
    assert!(native(&raw, NATIVE).is_err());
    // a server that does not complete the WebSocket handshake right
    let bad = fake::start(Script {
        bad_accept: true,
        ..script()
    })
    .unwrap();
    let e = native(&bad, NATIVE).unwrap_err();
    assert!(e.message.contains("Sec-WebSocket-Accept"), "{e:?}");
}

/// Servers that never end their answer stop at a bound the client sets: the message cap for
/// endless continuations and an oversized frame, the control-frame bound for endless
/// heartbeats, the command timeout for an answer sent a byte at a time.
#[test]
fn hostile_servers_stop_fast() {
    let srv = fake::start(script()).unwrap();
    let small = connector_with(
        USER,
        PASSWORD,
        Settings {
            max_reply_bytes: 1 << 20,
            ..trusted()
        },
    );
    let started = Instant::now();
    let e = native_on(&small, &srv.server(), "Yes", "SELECT ENDLESS").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    let e = native_on(&small, &srv.server(), "Yes", "SELECT HUGE").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    let e = native(&srv, "SELECT PONGS").unwrap_err();
    assert!(e.message.contains("control frames"), "{e:?}");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );

    let srv = fake::start(Script {
        answer: Arc::new(|q| answer(q.split(" /*").next().unwrap_or(q))),
        ..script()
    })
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
    let padded = format!("{NATIVE} /* {} */", "x".repeat(32 << 10));
    let e = native_on(&c, &format!("127.0.0.1:{port}"), "Yes", &padded).unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

#[test]
fn plain_tcp_fingerprints_and_host_lists() {
    let plain = fake::start(Script {
        tls: false,
        ..script()
    })
    .unwrap();
    let r = native_on(&connector(), &plain.server(), "No", NATIVE).unwrap();
    assert_eq!(r.rows.len(), 1);
    // TLS against a plain server fails: nothing is sent in clear by mistake
    // (each side waits for the other: the connection's time is what ends it)
    let hasty = connector_with(
        USER,
        PASSWORD,
        Settings {
            connect_timeout: Duration::from_secs(2),
            ..trusted()
        },
    );
    assert!(native_on(&hasty, &plain.server(), "Yes", NATIVE).is_err());

    let srv = fake::start(script()).unwrap();
    // the test CA is not trusted: refused, with the settings that accept it
    let untrusted = connector_with(USER, PASSWORD, Settings::default());
    let e = native_on(&untrusted, &srv.server(), "Yes", NATIVE).unwrap_err();
    assert!(e.message.contains("BICRAFT_EXASOL_CA_FILE"), "{e:?}");
    // the certificate's fingerprint replaces the chain check
    let pinned = format!("127.0.0.1/{}:{}", fake::fingerprint(), srv.port);
    assert!(native_on(&untrusted, &pinned, "Yes", NATIVE).is_ok());
    let wrong = format!("127.0.0.1/{}:{}", "0".repeat(64), srv.port);
    assert!(native_on(&untrusted, &wrong, "Yes", NATIVE).is_err());
    // the first host that accepts the connection is used
    let hosts = format!("127.0.0.2,127.0.0.1:{}", srv.port);
    assert!(native_on(&connector(), &hosts, "Yes", NATIVE).is_ok());
}

/// An ODBC connection string naming Exasol's driver runs through the Exasol connector:
/// `Odbc.DataSource` is `Exasol.Database(exahost, "Yes")`'s schemas, navigated by `Name` and
/// `Kind`, Get data's listing naming each table `schema.table`; `Odbc.Query` runs the statement at
/// the root; a password in the string is refused and never shown, `EXASCHEMA` (a session default
/// `Exasol.Database` does not take) and a missing host named.
#[test]
fn odbc_connection_strings_of_the_exasol_driver_run_through_the_connector() {
    let srv = fake::start(script()).unwrap();
    let o = options(&connector());
    let cs = format!("DRIVER={{Exasol Driver}};EXAHOST={}", srv.server());
    let t = load_m_with(
        &format!(
            "Odbc.DataSource(\"{cs}\"){{[Name=\"SHOP\",Kind=\"Schema\"]}}[Data]{{[Name=\"ORDERS\",Kind=\"Table\"]}}[Data]"
        ),
        &o,
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
    let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
        panic!("{target:?}");
    };
    let (items, _) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &o).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["SHOP.ORDERS", "SHOP.RECENT", "STOCK.ITEMS"]);
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{NATIVE}\")"), &o).unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().queries.last().unwrap(), NATIVE);
    let before = srv.seen().queries.len();
    for (bad, says) in [
        (format!("{cs};EXAUID={USER};EXAPWD=Hunter2"), "credential"),
        (format!("{cs};EXASCHEMA=SHOP"), "`exaschema`"),
        ("DRIVER={Exasol};Description=x".to_string(), "exahost=…"),
    ] {
        let e = load_m_with(&format!("Odbc.DataSource(\"{bad}\")"), &o)
            .unwrap_err()
            .to_string();
        assert!(e.contains(says) && !e.contains("Hunter2"), "{bad}: {e}");
    }
    assert_eq!(srv.seen().queries.len(), before);
}

/// A statement nobody waits for any more is aborted on its cluster; one that ends by itself is not.
#[test]
fn a_statement_given_up_is_aborted_at_the_cluster() {
    let slow = |q: &str| {
        // (an answer to a connection that is closed would take what it still says away, on Windows)
        if q.contains("987") { Reply::Runs } else { answer(q) }
    };
    for encrypted in ["Yes", "No"] {
        let srv = fake::start(Script {
            tls: encrypted == "Yes",
            ..Script::new(USER, PASSWORD, Arc::new(slow))
        })
        .unwrap();
        let read = |q: &str| native_on(&connector(), &srv.server(), encrypted, q);
        read(NATIVE).unwrap();
        let (r, on) =
            bicraft_data::wire::fake::cancelled_after(Duration::from_millis(500), || read("SELECT 987 AS N"));
        assert!(r.is_err() && on < Duration::from_secs(2), "{on:?} {r:?}");
        let begun = Instant::now();
        while srv.seen().aborts == 0 && begun.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(srv.seen().aborts, 1, "encrypted: {encrypted}");
    }
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// Sources of one question, each with a connector of its own, ask the server for a table once between them.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = fake::start(script()).unwrap();
    told::a_question_describes_a_table_once(
        &|told, right| {
            let password = if right { PASSWORD } else { "not the password" };
            let c = Arc::try_unwrap(connector_with(USER, password, trusted()))
                .ok()
                .unwrap()
                .with_told(told);
            c.open(
                "Exasol.Database",
                &[Arg::Text(srv.server()), Arg::Text("Yes".into())],
            )
            .unwrap()
        },
        &["SHOP", "ORDERS"],
        &|| srv.seen().queries.len(),
    );
}

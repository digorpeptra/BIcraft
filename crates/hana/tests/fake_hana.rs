//! The SAP HANA connector end to end against the scripted fake server (src/fake.rs): TLS and plain
//! TCP, the initialization and both SCRAM sign-ins (the server's own proof checked), navigation,
//! folding into the SELECT sent, every mapped type, native statements, rows over several
//! fetches, SQL errors as M errors, LOBs refused, HANA Cloud hosts refused without TLS. No real
//! SAP HANA server is involved.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_hana::auth::{SCRAMPBKDF2SHA256, SCRAMSHA256};
use bicraft_hana::fake::{self, Col, FakeServer, Reply, Script, ServerProof};
use bicraft_hana::proto::{OptValue, option};
use bicraft_hana::types::code;
use bicraft_hana::{Credential, HanaConnector, Password, Settings, sql, tls};

const USER: &str = "REPORTER";
const PASSWORD: &str = "Hana-s3cret!";
const ORDERS: &str = "\"SHOP\".\"ORDERS\"";

fn orders_columns() -> Vec<Col> {
    vec![
        Col::new("ID", code::INT).not_null(),
        Col::new("DAY", code::DAYDATE),
        Col::new("QTY", code::SMALLINT),
        Col::decimal("AMOUNT", 9, 2),
        Col::new("CITY", code::NVARCHAR),
        Col::new("STAMP", code::LONGDATE),
        Col::new("FLAG", code::BOOLEAN),
        Col::new("BIG", code::BIGINT),
        Col::new("RAW", code::VARBINARY),
        Col::new("RATIO", code::DOUBLE),
        Col::new("TM", code::SECONDTIME),
        Col::new("CODE", code::VARCHAR),
        Col::new("TINY", code::TINYINT),
        Col::new("SEC", code::SECONDDATE),
        Col::new("OLDDAY", code::DATE),
        Col::new("OLDTM", code::TIME),
        Col::new("OLDSTAMP", code::TIMESTAMP),
        Col::new("R4", code::REAL),
    ]
}

fn orders_rows() -> Vec<Vec<Option<String>>> {
    let t = |s: &str| Some(s.to_string());
    vec![
        vec![
            t("1"),
            t("2026-01-05"),
            t("3"),
            t("12.50"),
            t("Zoë 😀"),
            t("2026-12-02 13:45:30.2501234"),
            t("true"),
            t("-9000000000"),
            t("00ff"),
            t("0.5"),
            t("10:20:30"),
            t("ab"),
            t("255"),
            t("1999-12-31 23:59:59"),
            t("2000-02-29"),
            t("08:09:10.500"),
            t("2026-12-02 13:45:30.250"),
            t("1.5"),
        ],
        vec![
            t("2"),
            None,
            t("1"),
            t("-3.25"),
            None,
            None,
            t("false"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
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

const FOLDED: &str = "SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\" WHERE \"QTY\" >= 2 AND \"DAY\" >= DATE'2026-01-01' \
     AND (\"ID\" <> 5 OR \"ID\" IS NULL) ORDER BY \"QTY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST LIMIT 2";

const NATIVE: &str = "SELECT 42 AS N, 'é' AS T FROM DUMMY";

/// Many rows: several fetches.
const MANY: &str = "SELECT N FROM MANY";
const MANY_ROWS: usize = 2500;

fn objects() -> Reply {
    let c = |n: &str| Col::new(n, code::NVARCHAR).not_null();
    Reply::rows(
        &[c("SCHEMA_NAME"), c("TABLE_NAME"), Col::new("KIND", code::VARCHAR)],
        &[
            &[Some("SHOP"), Some("ORDERS"), Some("TABLE")],
            &[Some("SHOP"), Some("RECENT"), Some("VIEW")],
            &[Some("STOCK"), Some("ITEMS"), Some("TABLE")],
        ],
    )
}

/// A view with large objects.
const RECENT: &str = "\"SHOP\".\"RECENT\"";

const LARGE: &str = "SELECT LARGE";

/// Large objects longer than what a row holds of them, short, empty and null.
fn large() -> Reply {
    let text = |t: &str| Some(t.to_string());
    let mut rows: Vec<Vec<Option<String>>> = [1usize, 20, 200, 5_000]
        .iter()
        .map(|n| {
            vec![
                text(&"Zoë 5€ 😀 ".repeat(*n)),
                text(&"plain ".repeat(*n)),
                text(&"00FF80".repeat(*n)),
            ]
        })
        .collect();
    rows.push(vec![None; 3]);
    rows.push(vec![text(""); 3]);
    let columns = vec![
        Col::new("NOTE", code::NCLOB),
        Col::new("DOC", code::CLOB),
        Col::new("RAW", code::BLOB),
    ];
    Reply::Rows { columns, rows }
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
        s if s == select_of(&without_raw()) => Reply::Rows {
            columns: no_raw(orders_columns()),
            rows: orders_rows().into_iter().map(no_raw).collect(),
        },
        FOLDED => Reply::rows(
            &[
                Col::new("ID", code::INT).not_null(),
                Col::new("QTY", code::SMALLINT),
            ],
            &[&[Some("1"), Some("3")]],
        ),
        NATIVE => Reply::rows(
            &[
                Col::new("N", code::INT).not_null(),
                Col::new("T", code::NVARCHAR).not_null(),
            ],
            &[&[Some("42"), Some("é")]],
        ),
        MANY => Reply::Rows {
            columns: vec![Col::new("N", code::NVARCHAR)],
            rows: (0..MANY_ROWS)
                .map(|i| vec![Some(format!("row {i:0>300}"))])
                .collect(),
        },
        s if s == sql::columns(RECENT) => Reply::rows(
            &[
                Col::new("ID", code::INT),
                Col::new("DOC", code::BLOB),
                Col::new("NOTE", code::NCLOB),
            ],
            &[],
        ),
        "SELECT \"ID\" FROM \"SHOP\".\"RECENT\"" => {
            Reply::rows(&[Col::new("ID", code::INT)], &[&[Some("7")]])
        }
        LARGE => large(),
        "SELECT \"ID\", \"NOTE\" FROM \"SHOP\".\"RECENT\"" => Reply::rows(
            &[Col::new("ID", code::INT), Col::new("NOTE", code::NCLOB)],
            &[&[Some("7"), Some("né")]],
        ),
        "SELECT SHAPE" => Reply::rows(&[Col::new("AREA", code::ST_GEOMETRY)], &[]),
        // a hostile answer: rows of no columns
        "SELECT NOTHING" => Reply::Rows {
            columns: vec![],
            rows: vec![vec![]; 5],
        },
        _ => Reply::error(
            259,
            "HY000",
            "invalid table name:  Could not find table/view NOTHERE in schema SHOP",
        ),
    }
}

fn script() -> Script {
    Script::new(USER, PASSWORD, Arc::new(answer))
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<HanaConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(HanaConnector::new(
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

fn connector() -> Arc<HanaConnector> {
    connector_with(USER, PASSWORD, trusted())
}

fn options(c: &Arc<HanaConnector>) -> SourceOptions {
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
        "let\n    Source = SapHana.Database(\"{}\", [Implementation=\"2.0\"]),\n    \
         SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector()))
}

fn source_with(c: &Arc<HanaConnector>, srv: &FakeServer, query: Option<&str>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text(srv.server())];
    if let Some(q) = query {
        args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
    }
    c.open("SapHana.Database", &args).unwrap()
}

fn native(
    srv: &FakeServer,
    q: &str,
) -> Result<bicraft_data::connect::RemoteRows, bicraft_data::connect::ConnectError> {
    source_with(&connector(), srv, Some(q)).fetch(&RemoteQuery::default(), 100_000)
}

fn orders_query() -> RemoteQuery {
    RemoteQuery {
        table: vec!["SHOP.ORDERS".into()],
        ..RemoteQuery::default()
    }
}

#[test]
fn both_scram_methods_sign_in_and_a_wrong_password_is_refused() {
    for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
        let srv = fake::start(Script { method, ..script() }).unwrap();
        let r = native(&srv, NATIVE).unwrap();
        assert_eq!(
            r.rows,
            [vec![RemoteValue::Int(42), RemoteValue::Text("é".into())]]
        );
        let seen = srv.seen();
        assert_eq!(seen.logins, [USER]);
        assert_eq!(seen.auth, ["ok"], "{method}");
        assert_eq!(
            seen.offered,
            [vec![SCRAMPBKDF2SHA256.to_string(), SCRAMSHA256.to_string()]]
        );
        // the statement carries the session the connect reply opened
        assert_eq!(seen.sessions, [fake::SESSION]);
        assert!(
            seen.options
                .contains(&(option::DATA_FORMAT_VERSION2, OptValue::Int(4)))
        );

        let wrong = connector_with(USER, "not-the-password", trusted());
        let e = source_with(&wrong, &srv, Some(NATIVE))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(e.message.contains("authentication failed"), "{e:?}");
        assert!(!e.message.contains("not-the-password"));
        assert_eq!(srv.seen().auth, ["ok", "refused"]);
    }
}

#[test]
fn a_server_without_the_right_proof_is_refused_before_any_statement() {
    for proof in [ServerProof::Wrong, ServerProof::Missing] {
        let srv = fake::start(Script {
            server_proof: proof,
            ..script()
        })
        .unwrap();
        let e = native(&srv, NATIVE).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{proof:?}: {e:?}");
        assert!(e.message.contains("could not be authenticated"), "{e:?}");
        // the server accepted the client's proof, but no statement was sent to it
        let seen = srv.seen();
        assert_eq!(seen.auth, ["ok"], "{proof:?}");
        assert!(seen.queries.is_empty(), "{proof:?}: {:?}", seen.queries);
    }
}

#[test]
fn every_mapped_type_reads_with_its_nulls() {
    let srv = fake::start(script()).unwrap();
    let r = source_with(&connector(), &srv, None)
        .fetch(&orders_query(), 10)
        .unwrap();
    use RemoteType as T;
    let ty: Vec<_> = r.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        ty,
        [
            ("ID", T::Int32),
            ("DAY", T::Date),
            ("QTY", T::Int16),
            ("AMOUNT", T::Decimal),
            ("CITY", T::Text),
            ("STAMP", T::DateTime),
            ("FLAG", T::Logical),
            ("BIG", T::Int64),
            ("RAW", T::Binary),
            ("RATIO", T::Double),
            ("TM", T::Time),
            ("CODE", T::Text),
            ("TINY", T::Int16),
            ("SEC", T::DateTime),
            ("OLDDAY", T::Date),
            ("OLDTM", T::Time),
            ("OLDSTAMP", T::DateTime),
            ("R4", T::Single),
        ]
    );
    let stamp = RemoteValue::DateTime {
        year: 2026,
        month: 12,
        day: 2,
        millis: 49_530_250,
    };
    assert_eq!(
        r.rows[0],
        [
            RemoteValue::Int(1),
            RemoteValue::Date {
                year: 2026,
                month: 1,
                day: 5
            },
            RemoteValue::Int(3),
            RemoteValue::Decimal("12.50".into()),
            RemoteValue::Text("Zoë 😀".into()),
            stamp.clone().finer(1234),
            RemoteValue::Logical(true),
            RemoteValue::Int(-9_000_000_000),
            RemoteValue::Binary(vec![0, 0xFF]),
            RemoteValue::Double(0.5),
            RemoteValue::Time { millis: 37_230_000 },
            RemoteValue::Text("ab".into()),
            RemoteValue::Int(255),
            RemoteValue::DateTime {
                year: 1999,
                month: 12,
                day: 31,
                millis: 86_399_000
            },
            RemoteValue::Date {
                year: 2000,
                month: 2,
                day: 29
            },
            RemoteValue::Time { millis: 29_350_500 },
            stamp,
            RemoteValue::Double(1.5),
        ]
    );
    let second = &r.rows[1];
    assert_eq!(second[3], RemoteValue::Decimal("-3.25".into()));
    assert_eq!(second[6], RemoteValue::Logical(false));
    for (i, v) in second.iter().enumerate() {
        if ![0, 2, 3, 6].contains(&i) {
            assert_eq!(*v, RemoteValue::Null, "column {i}");
        }
    }
}

#[test]
fn navigation_folding_and_the_model_load() {
    let srv = fake::start(script()).unwrap();
    // a binary column does not load into a model table: it is removed (folded)
    let t = load(
        &srv,
        ",\n    NoRaw = Table.RemoveColumns(SHOP_ORDERS, {\"RAW\"})\nin\n    NoRaw",
    )
    .unwrap();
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
            select_of(&without_raw())
        ]
    );
    // the result sets the server left open were closed
    assert_eq!(seen.closes, 3);

    let srv = fake::start(script()).unwrap();
    let t = load(
        &srv,
        ",\n    Kept = Table.SelectRows(SHOP_ORDERS, each [QTY] >= 2 and [DAY] >= #date(2026, 1, 1) and [ID] <> 5),\n    \
         Two = Table.SelectColumns(Kept, {\"ID\", \"QTY\"}),\n    \
         Sorted = Table.Sort(Two, {{\"QTY\", Order.Descending}, {\"ID\", Order.Ascending}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().queries.last().map(String::as_str), Some(FOLDED));

    // Value.NativeQuery on the server's node runs the statement as written
    let srv = fake::start(script()).unwrap();
    let m = format!(
        "let\n    Source = SapHana.Database(\"{}\", [Implementation=\"2.0\"]),\n    \
         Native = Value.NativeQuery(Source, \"{NATIVE}\", null, [EnableFolding=false])\nin\n    Native",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector())).unwrap();
    assert_eq!(t.column("N").unwrap().values, [CellValue::Int(42)]);
    assert_eq!(srv.seen().queries, [NATIVE]);

    let mut s = source_with(&connector(), &srv, None);
    let list = s.list(&[]).unwrap();
    let names: Vec<_> = list.iter().map(|e| (e.name.as_str(), e.kind.as_str())).collect();
    assert_eq!(
        names,
        [
            ("SHOP.ORDERS", "Table"),
            ("SHOP.RECENT", "View"),
            ("STOCK.ITEMS", "Table")
        ]
    );
    let all = select_of(&self::names());
    assert_eq!(s.native(&orders_query()).unwrap().as_deref(), Some(all.as_str()));
}

fn without_raw() -> Vec<String> {
    no_raw(names())
}

/// `v` (one item per column of ORDERS) without the item of `RAW`.
fn no_raw<T>(v: Vec<T>) -> Vec<T> {
    v.into_iter()
        .zip(names())
        .filter(|(_, n)| n != "RAW")
        .map(|(x, _)| x)
        .collect()
}

#[test]
fn rows_over_several_fetches_and_closed_result_sets() {
    for close_at_end in [false, true] {
        let srv = fake::start(Script {
            block: 1000,
            close_at_end,
            ..script()
        })
        .unwrap();
        let r = native(&srv, MANY).unwrap();
        assert_eq!(r.rows.len(), MANY_ROWS);
        assert_eq!(
            r.rows.last(),
            Some(&vec![RemoteValue::Text(format!("row {:0>300}", MANY_ROWS - 1))])
        );
        let seen = srv.seen();
        assert_eq!(seen.fetches, 2);
        assert_eq!(seen.closes, usize::from(!close_at_end));
        let e = source_with(&connector(), &srv, Some(MANY))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit);
    }
}

#[test]
fn errors_and_refused_types_are_m_errors() {
    let srv = fake::start(script()).unwrap();
    let e = native(&srv, "SELECT * FROM SHOP.NOTHERE").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(
        e.message
            .starts_with("SAP HANA: SQL error 259 (HY000): invalid table name"),
        "{e:?}"
    );
    let e = native(&srv, "SELECT SHAPE").unwrap_err();
    assert!(e.message.contains("a spatial value (ST_GEOMETRY)"), "{e:?}");
    let e = native(&srv, "SELECT NOTHING").unwrap_err();
    assert!(e.message.contains("without columns"), "{e:?}");
    // a garbled answer is a protocol error, never a panic
    let raw = fake::start(Script {
        answer: Arc::new(|_| Reply::Raw(vec![0xFF; 40])),
        ..script()
    })
    .unwrap();
    assert!(native(&raw, NATIVE).is_err());
}

/// A server that answers a table's description (`LIMIT 0`) with rows, fetch after fetch: the
/// description stops at the first row instead of reading them all.
#[test]
fn a_description_answered_with_rows_stops_at_its_first_row() {
    let srv = fake::start(Script {
        answer: Arc::new(|q| {
            if q == sql::columns(ORDERS) {
                Reply::Rows {
                    columns: orders_columns(),
                    rows: vec![orders_rows().swap_remove(1); 5000],
                }
            } else {
                answer(q)
            }
        }),
        ..script()
    })
    .unwrap();
    let e = source_with(&connector(), &srv, None)
        .fetch(&orders_query(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert_eq!(srv.seen().fetches, 0);
}

/// A server that sends its answer one byte at a time, each well within the read timeout, is
/// stopped by the statement's command timeout instead of holding the query.
#[test]
fn a_slow_drip_answer_stops_at_the_command_timeout() {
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
    let args = [
        Arg::Text(format!("127.0.0.1:{port}")),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("SapHana.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

#[test]
fn plain_tcp_when_turned_off_but_never_to_hana_cloud() {
    let srv = fake::start(Script {
        tls: false,
        ..script()
    })
    .unwrap();
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let c = connector_with(USER, PASSWORD, plain.clone());
    let r = source_with(&c, &srv, Some(NATIVE))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    // TLS against a plain server fails: nothing is sent in clear by mistake
    assert!(native(&srv, NATIVE).is_err());

    let refuse = |host: &str| {
        c.open("SapHana.Database", &[Arg::Text(host.into())])
            .map(|_| ())
            .unwrap_err()
    };
    for host in [
        "abc123.hana.prod-eu10.hanacloud.ondemand.com:443",
        "X.HANACLOUD.ONDEMAND.COM",
    ] {
        let e = refuse(host);
        assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
        assert!(
            e.message.contains("SAP HANA Cloud") && e.message.contains("TLS"),
            "{e:?}"
        );
    }
    // with TLS the same host is accepted (the connection opens only when rows are read)
    assert!(
        connector()
            .open(
                "SapHana.Database",
                &[Arg::Text("abc.hanacloud.ondemand.com:443".into())]
            )
            .is_ok()
    );
}

/// An ODBC connection string naming SAP HANA's `HDBODBC` driver runs through the SAP HANA
/// connector: `Odbc.DataSource` is `SapHana.Database(serverNode)`'s navigation table, its tables
/// read as the connector's own; `Odbc.Query` runs the statement as the `Query` option does; a key
/// store password in the string is refused and never shown, a tenant name (`databaseName`) and a
/// missing serverNode named.
#[test]
fn odbc_connection_strings_of_the_hana_driver_run_through_the_connector() {
    let srv = fake::start(script()).unwrap();
    let o = options(&connector());
    let cs = format!(
        "driver={{HDBODBC}};serverNode={};encrypt=TRUE;sslValidateCertificate=TRUE",
        srv.server()
    );
    let t = load_m_with(
        &format!(
            "Table.RemoveColumns(Odbc.DataSource(\"{cs}\"){{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data], {{\"RAW\"}})"
        ),
        &o,
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{NATIVE}\")"), &o).unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().queries.last().unwrap(), NATIVE);
    let before = srv.seen().queries.len();
    for (bad, says) in [
        (format!("{cs};sslKeyStorePassword=Hunter2"), "credential"),
        (format!("{cs};databaseName=T1"), "`databasename`"),
        ("driver={HDBODBC32};encrypt=TRUE".to_string(), "servernode=…"),
    ] {
        let e = load_m_with(&format!("Odbc.DataSource(\"{bad}\")"), &o)
            .unwrap_err()
            .to_string();
        assert!(e.contains(says) && !e.contains("Hunter2"), "{bad}: {e}");
    }
    assert_eq!(srv.seen().queries.len(), before);
}

/// Large objects come whole, whatever the server cuts them in: a character of two units at the edge of a piece too.
#[test]
fn large_objects_are_read_by_pieces() {
    let Reply::Rows { rows, .. } = large() else {
        unreachable!()
    };
    for (piece, close_at_end) in [(333, false), (1_000_000, true)] {
        let srv = fake::start(Script {
            piece,
            close_at_end,
            ..script()
        })
        .unwrap();
        let got = native(&srv, LARGE).unwrap();
        assert_eq!(got.rows.len(), rows.len());
        for (got, sent) in got.rows.iter().zip(&rows) {
            let text = |c: &Option<String>| c.clone().map_or(RemoteValue::Null, RemoteValue::Text);
            let raw = sent[2].as_ref().map_or(RemoteValue::Null, |h| {
                RemoteValue::Binary([0, 255, 128].repeat(h.len() / 6))
            });
            assert!(*got == [text(&sent[0]), text(&sent[1]), raw], "{}", got.len());
        }
        assert!(srv.seen().pieces > 0);
    }
    // past the largest value: said, not cut
    let srv = fake::start(script()).unwrap();
    let settings = Settings {
        max_value_bytes: 2_000,
        ..trusted()
    };
    let e = source_with(&connector_with(USER, PASSWORD, settings), &srv, Some(LARGE))
        .fetch(&RemoteQuery::default(), 100)
        .unwrap_err();
    assert!(e.message.contains("longer than 2000 bytes"), "{e:?}");
}

/// A table with large objects loads: the one of bytes is left out, said.
#[test]
fn a_table_with_large_objects_loads_its_other_columns() {
    let srv = fake::start(script()).unwrap();
    let load = |body: &str| {
        let m = format!(
            "let T = SapHana.Database(\"{}\", [Implementation=\"2.0\"]){{[Schema=\"SHOP\",Item=\"RECENT\"]}}[Data] in {body}",
            srv.server()
        );
        load_m_with(&m, &options(&connector()))
    };
    let t = load("T").unwrap();
    assert_eq!((t.row_count(), t.left_out()), (1, &["DOC".to_string()][..]));
    assert_eq!(
        t.column("NOTE").unwrap().values,
        [bicraft_data::CellValue::Text("né".into())]
    );
    assert_eq!(
        load("Table.RemoveColumns(T, {\"NOTE\"})")
            .unwrap()
            .columns()
            .len(),
        1
    );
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
            c.open("SapHana.Database", &[Arg::Text(srv.server())]).unwrap()
        },
        &["SHOP.ORDERS"],
        &|| srv.seen().queries.len(),
    );
}

/// A server without a table: a key matches no row, rather than a column being missing.
#[test]
fn a_server_without_tables_has_no_row_for_a_key() {
    let none = |q: &str| match q {
        sql::OBJECTS => Reply::rows(
            &["SCHEMA_NAME", "TABLE_NAME", "KIND"].map(|n| Col::new(n, code::NVARCHAR).not_null()),
            &[],
        ),
        q => answer(q),
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(none))).unwrap();
    let e = load(&srv, "\nin\n    SHOP_ORDERS").unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}

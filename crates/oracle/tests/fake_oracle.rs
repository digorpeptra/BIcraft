//! The Oracle connector end to end against the scripted fake server (src/fake.rs): plain TCP and
//! TLS, the listener's refusal and redirect, the O5LOGON sign-in with the 12c and 11g verifiers
//! (the server's proof checked), navigation flat and by schema, folding into the SELECT sent,
//! every mapped type at TTC field versions of 19c and 23ai, repeated values sent as bit vectors,
//! rows over several fetches with their cursors closed, native statements, server errors (also
//! after a break marker) as M errors, LOBs refused. No real Oracle server is involved.

use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, Error, SourceOptions, TableData};
use bicraft_oracle::auth;
use bicraft_oracle::fake::{self, Col, FakeServer, Reply, Script, ServerProof};
use bicraft_oracle::proto::ccap;
use bicraft_oracle::types::ora;
use bicraft_oracle::{Credential, OracleConnector, Password, Settings, sql, tls};

#[path = "fake_oracle/real_server.rs"]
mod real_server;

const USER: &str = "REPORTER";
const PASSWORD: &str = "0racle-s3cret!";
const ORDERS: &str = "\"SHOP\".\"ORDERS\"";

fn orders_columns() -> Vec<Col> {
    vec![
        Col::new("ID", ora::NUMBER),
        Col::new("DAY", ora::DATE),
        Col::new("AMOUNT", ora::NUMBER),
        Col::new("CITY", ora::VARCHAR),
        Col::national("LABEL"),
        Col::new("STAMP", ora::TIMESTAMP),
        Col::new("ZONED", ora::TIMESTAMP_TZ),
        Col::new("RATIO", ora::BINARY_DOUBLE),
        Col::new("R4", ora::BINARY_FLOAT),
        Col::new("RAW", ora::RAW),
        Col::new("CODE", ora::CHAR),
        Col::new("FLAG", ora::BOOLEAN),
        Col::always_null("NOTHING"),
    ]
}

fn orders_rows() -> Vec<Vec<Option<String>>> {
    let t = |s: &str| Some(s.to_string());
    vec![
        vec![
            t("1"),
            t("2026-01-05 00:00:00"),
            t("12.5"),
            t("Zoë 😀"),
            t("Ünïcode"),
            t("2026-12-02 13:45:30.25"),
            t("2026-12-02 15:45:30.25 +02:00"),
            t("0.5"),
            t("1.5"),
            t("00ff"),
            t("ab"),
            t("true"),
            None,
        ],
        vec![
            t("2"),
            None,
            t("-3.25"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            t("false"),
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

const FOLDED: &str = "SELECT \"ID\", \"AMOUNT\" FROM \"SHOP\".\"ORDERS\" WHERE \"AMOUNT\" >= 2 \
     AND (\"ID\" <> 5 OR \"ID\" IS NULL) ORDER BY \"AMOUNT\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST \
     FETCH FIRST 2 ROWS ONLY";

const NATIVE: &str = "SELECT 42 AS N, 'é' AS T FROM DUAL";

/// Many rows: several fetches.
const MANY: &str = "SELECT N FROM MANY";
const MANY_ROWS: usize = 1234;

fn objects() -> Reply {
    let c = |n: &str| Col::new(n, ora::VARCHAR);
    Reply::rows(
        &[c("OWNER"), c("TABLE_NAME"), c("KIND")],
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

/// Large objects longer than a packet, short, repeated and null, beside values of other types.
fn large() -> Reply {
    let text = |t: &str| Some(t.to_string());
    let mut rows: Vec<Vec<Option<String>>> = [1usize, 20, 20, 9_000, 3]
        .iter()
        .map(|n| {
            vec![
                text("12.5"),
                text(&"Zoë 5€ ".repeat(*n)),
                text(&"Zoë 😀 ".repeat(*n)),
                text("né"),
                text(&"00FF80".repeat(*n)),
            ]
        })
        .collect();
    rows.push(vec![None; 5]);
    let columns = vec![
        Col::new("N", ora::NUMBER),
        Col::new("DOC", ora::CLOB),
        Col::national_large("NOTE"),
        Col::new("T", ora::VARCHAR),
        Col::new("RAW", ora::BLOB),
    ];
    Reply::Rows { columns, rows }
}

/// The answers of the fake server.
fn answer(q: &str) -> Reply {
    match q {
        s if s == sql::objects() => objects(),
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
            &[Col::new("ID", ora::NUMBER), Col::new("AMOUNT", ora::NUMBER)],
            &[&[Some("1"), Some("12.5")]],
        ),
        NATIVE => Reply::rows(
            &[Col::new("N", ora::NUMBER), Col::new("T", ora::VARCHAR)],
            &[&[Some("42"), Some("é")]],
        ),
        MANY => Reply::Rows {
            columns: vec![Col::new("N", ora::VARCHAR), Col::new("SAME", ora::NUMBER)],
            rows: (0..MANY_ROWS)
                .map(|i| vec![Some(format!("row {i:0>300}")), Some("7".into())])
                .collect(),
        },
        s if s == sql::columns(RECENT) => Reply::rows(
            &[
                Col::new("ID", ora::NUMBER),
                Col::new("DOC", ora::BLOB),
                Col::new("NOTE", ora::CLOB),
            ],
            &[],
        ),
        "SELECT \"ID\" FROM \"SHOP\".\"RECENT\"" => {
            Reply::rows(&[Col::new("ID", ora::NUMBER)], &[&[Some("7")]])
        }
        LARGE => large(),
        "SELECT \"ID\", \"NOTE\" FROM \"SHOP\".\"RECENT\"" => Reply::rows(
            &[Col::new("ID", ora::NUMBER), Col::new("NOTE", ora::CLOB)],
            &[&[Some("7"), Some("né")]],
        ),
        "SELECT SPAN" => Reply::rows(&[Col::new("D", ora::INTERVAL_DS)], &[]),
        _ => Reply::error(942, "ORA-00942: table or view does not exist"),
    }
}

fn script() -> Script {
    Script::new(USER, PASSWORD, Arc::new(answer))
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<OracleConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(OracleConnector::new(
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

fn connector() -> Arc<OracleConnector> {
    connector_with(USER, PASSWORD, trusted())
}

fn options(c: &Arc<OracleConnector>) -> SourceOptions {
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
        "let\n    Source = Oracle.Database(\"{}\"),\n    \
         SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data]{body}",
        srv.server(false)
    );
    load_m_with(&m, &options(&connector()))
}

fn source_with(c: &Arc<OracleConnector>, server: &str, query: Option<&str>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text(server.into())];
    if let Some(q) = query {
        args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
    }
    c.open("Oracle.Database", &args).unwrap()
}

fn native(
    srv: &FakeServer,
    q: &str,
) -> Result<bicraft_data::connect::RemoteRows, bicraft_data::connect::ConnectError> {
    source_with(&connector(), &srv.server(false), Some(q)).fetch(&RemoteQuery::default(), 100_000)
}

fn orders_query() -> RemoteQuery {
    RemoteQuery {
        table: vec!["SHOP.ORDERS".into()],
        ..RemoteQuery::default()
    }
}

#[test]
fn both_verifiers_sign_in_and_a_wrong_password_is_refused() {
    for verifier in [auth::VERIFIER_12C, auth::VERIFIER_11G_1] {
        let srv = fake::start(Script {
            verifier,
            service: Some("FAKEPDB".into()),
            ..script()
        })
        .unwrap();
        let r = native(&srv, NATIVE).unwrap();
        assert_eq!(
            r.rows,
            [vec![
                RemoteValue::Decimal("42".into()),
                RemoteValue::Text("é".into())
            ]]
        );
        let seen = srv.seen();
        assert_eq!(seen.services, ["FAKEPDB"]);
        assert_eq!(seen.logins, [USER]);
        assert_eq!(seen.auth, ["ok"], "{verifier:#x}");

        let wrong = connector_with(USER, "not-the-password", trusted());
        let e = source_with(&wrong, &srv.server(false), Some(NATIVE))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(e.message.contains("ORA-01017"), "{e:?}");
        assert!(!e.message.contains("not-the-password") && !e.message.contains(PASSWORD));
        assert_eq!(srv.seen().auth, ["ok", "refused"]);
    }
    // a verifier BIcraft does not compute is refused by name, before any password is sent
    let srv = fake::start(Script {
        verifier: 0x0939,
        ..script()
    })
    .unwrap();
    let e = native(&srv, NATIVE).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{e:?}");
    assert!(srv.seen().auth.is_empty());
}

#[test]
fn a_server_without_the_right_proof_is_refused_before_any_statement() {
    let srv = fake::start(Script {
        server_proof: ServerProof::Wrong,
        ..script()
    })
    .unwrap();
    let e = native(&srv, NATIVE).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("could not prove"), "{e:?}");
    let seen = srv.seen();
    assert_eq!(seen.auth, ["ok"]);
    assert!(seen.queries.is_empty(), "{:?}", seen.queries);
}

#[test]
fn the_listener_refuses_an_unknown_service_and_redirects_are_followed() {
    let srv = fake::start(Script {
        service: Some("OTHER".into()),
        ..script()
    })
    .unwrap();
    let e = native(&srv, NATIVE).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
    assert!(
        e.message.contains("FAKEPDB") && e.message.contains("ORA-12514"),
        "{e:?}"
    );

    let srv = fake::start(Script {
        redirect: true,
        ..script()
    })
    .unwrap();
    assert_eq!(native(&srv, NATIVE).unwrap().rows.len(), 1);
    assert_eq!(
        srv.seen().services.len(),
        2,
        "the connect packet went again after the redirect"
    );
}

#[test]
fn tls_for_tcps_servers() {
    let srv = fake::start(Script {
        tls: true,
        ..script()
    })
    .unwrap();
    let r = source_with(&connector(), &srv.server(true), Some(NATIVE))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap();
    assert_eq!(r.rows.len(), 1);
    // without the test CA the certificate is not trusted, and nothing is signed in
    let untrusted = connector_with(USER, PASSWORD, Settings::default());
    assert!(
        source_with(&untrusted, &srv.server(true), Some(NATIVE))
            .fetch(&RemoteQuery::default(), 10)
            .is_err()
    );
    // a plain connection to a TLS server fails
    assert!(native(&srv, NATIVE).is_err());
    assert_eq!(srv.seen().auth, ["ok"]);
}

#[test]
fn every_mapped_type_reads_with_its_nulls() {
    for (field_version, dedupe, ncharset) in [
        (ccap::FIELD_VERSION_19_1_EXT_1, false, 2000),
        (ccap::FIELD_VERSION_23_4, true, 873),
        (ccap::FIELD_VERSION_12_2, true, 2000),
    ] {
        let srv = fake::start(Script {
            field_version,
            dedupe,
            ncharset,
            ..script()
        })
        .unwrap();
        let r = source_with(&connector(), &srv.server(false), None)
            .fetch(&orders_query(), 10)
            .unwrap();
        assert_eq!(srv.seen().field_versions, [field_version]);
        use RemoteType as T;
        let ty: Vec<_> = r.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
        assert_eq!(
            ty,
            [
                ("ID", T::Decimal),
                ("DAY", T::DateTime),
                ("AMOUNT", T::Decimal),
                ("CITY", T::Text),
                ("LABEL", T::Text),
                ("STAMP", T::DateTime),
                ("ZONED", T::DateTimeZone),
                ("RATIO", T::Double),
                ("R4", T::Single),
                ("RAW", T::Binary),
                ("CODE", T::Text),
                ("FLAG", T::Logical),
                ("NOTHING", T::Text),
            ]
        );
        assert_eq!(
            r.rows[0],
            [
                RemoteValue::Decimal("1".into()),
                RemoteValue::DateTime {
                    year: 2026,
                    month: 1,
                    day: 5,
                    millis: 0
                },
                RemoteValue::Decimal("12.5".into()),
                RemoteValue::Text("Zoë 😀".into()),
                RemoteValue::Text("Ünïcode".into()),
                RemoteValue::DateTime {
                    year: 2026,
                    month: 12,
                    day: 2,
                    millis: 49_530_250
                },
                RemoteValue::DateTimeZone {
                    year: 2026,
                    month: 12,
                    day: 2,
                    millis: 56_730_250,
                    offset_minutes: 120
                },
                RemoteValue::Double(0.5),
                RemoteValue::Double(1.5),
                RemoteValue::Binary(vec![0, 0xFF]),
                RemoteValue::Text("ab".into()),
                RemoteValue::Logical(true),
                RemoteValue::Null,
            ]
        );
        let second = &r.rows[1];
        assert_eq!(second[2], RemoteValue::Decimal("-3.25".into()));
        assert_eq!(second[11], RemoteValue::Logical(false));
        for (i, v) in second.iter().enumerate() {
            if ![0, 2, 11].contains(&i) {
                assert_eq!(*v, RemoteValue::Null, "column {i}");
            }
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
        t.column("CITY").unwrap().values,
        [CellValue::Text("Zoë 😀".into()), CellValue::Null]
    );
    let seen = srv.seen();
    assert_eq!(
        seen.queries,
        [sql::objects(), sql::columns(ORDERS), select_of(&without_raw())]
    );
    // each finished query's cursor is closed with the next call (the last one stays until then)
    assert_eq!(seen.closed.len(), 2, "{:?}", seen.closed);

    let srv = fake::start(script()).unwrap();
    let t = load(
        &srv,
        ",\n    Kept = Table.SelectRows(SHOP_ORDERS, each [AMOUNT] >= 2 and [ID] <> 5),\n    \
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
        "let\n    Source = Oracle.Database(\"{}\"),\n    \
         Native = Value.NativeQuery(Source, \"{NATIVE}\", null, [EnableFolding=false])\nin\n    Native",
        srv.server(false)
    );
    let t = load_m_with(&m, &options(&connector())).unwrap();
    assert_eq!(t.row_count(), 1);
    assert_eq!(srv.seen().queries, [NATIVE]);

    let mut s = source_with(&connector(), &srv.server(false), None);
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

#[test]
fn hierarchical_navigation_lists_schemas_then_their_tables() {
    let srv = fake::start(script()).unwrap();
    let c = connector();
    let mut s = c
        .open(
            "Oracle.Database",
            &[
                Arg::Text(srv.server(false)),
                Arg::Record(vec![("HierarchicalNavigation".into(), Arg::Logical(true))]),
            ],
        )
        .unwrap();
    let root: Vec<_> = s
        .list(&[])
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.kind, e.leaf))
        .collect();
    assert_eq!(
        root,
        [
            ("SHOP".to_string(), "Schema".to_string(), false),
            ("STOCK".to_string(), "Schema".to_string(), false)
        ]
    );
    let shop: Vec<_> = s
        .list(&["SHOP".into()])
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(shop, ["ORDERS", "RECENT"]);
    let m = format!(
        "let\n    Source = Oracle.Database(\"{}\", [HierarchicalNavigation=true]),\n    \
         SHOP = Source{{[Schema=\"SHOP\"]}}[Data],\n    \
         ORDERS = SHOP{{[Name=\"ORDERS\"]}}[Data],\n    \
         NoRaw = Table.RemoveColumns(ORDERS, {{\"RAW\"}})\nin\n    NoRaw",
        srv.server(false)
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(t.row_count(), 2);
}

#[test]
fn rows_over_several_fetches_and_closed_cursors() {
    for dedupe in [false, true] {
        let srv = fake::start(Script {
            block: 500,
            dedupe,
            ..script()
        })
        .unwrap();
        let r = native(&srv, MANY).unwrap();
        assert_eq!(r.rows.len(), MANY_ROWS);
        assert_eq!(
            r.rows.last(),
            Some(&vec![
                RemoteValue::Text(format!("row {:0>300}", MANY_ROWS - 1)),
                RemoteValue::Decimal("7".into())
            ])
        );
        assert!(
            r.rows
                .iter()
                .all(|row| row[1] == RemoteValue::Decimal("7".into()))
        );
        assert_eq!(srv.seen().fetches, 2);
        let e = source_with(&connector(), &srv.server(false), Some(MANY))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit);
    }
}

#[test]
fn errors_and_refused_types_are_m_errors() {
    for marker_errors in [false, true] {
        let srv = fake::start(Script {
            marker_errors,
            ..script()
        })
        .unwrap();
        let c = connector();
        let mut s = source_with(&c, &srv.server(false), Some("SELECT * FROM SHOP.NOTHERE"));
        let e = s.fetch(&RemoteQuery::default(), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::DataSource);
        assert!(
            e.message
                .starts_with("Oracle: ORA-00942: table or view does not exist"),
            "{e:?}"
        );
        // the session goes on after the error (a new connection after a marker, here the same)
        assert_eq!(native(&srv, NATIVE).unwrap().rows.len(), 1);
        if marker_errors {
            assert_eq!(srv.seen().resets, 1);
        }
    }
    let srv = fake::start(script()).unwrap();
    let e = native(&srv, "SELECT SPAN").unwrap_err();
    assert!(e.message.contains("INTERVAL DAY TO SECOND"), "{e:?}");
    // a garbled answer is a protocol error, never a panic
    let raw = fake::start(Script {
        answer: Arc::new(|_| Reply::Raw(vec![0xFF; 40])),
        ..script()
    })
    .unwrap();
    assert!(native(&raw, NATIVE).is_err());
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

/// Large objects come whole in their rows, over several fetches, the server sending a repeated value once or not.
#[test]
fn large_objects_are_read_in_their_rows() {
    let Reply::Rows { rows, .. } = large() else {
        unreachable!()
    };
    for (block, dedupe) in [(2, true), (100, false)] {
        let srv = fake::start(Script {
            block,
            dedupe,
            ..script()
        })
        .unwrap();
        let got = native(&srv, LARGE).unwrap();
        assert_eq!(got.rows.len(), rows.len());
        for (got, sent) in got.rows.iter().zip(&rows) {
            let text = |i: usize| sent[i].clone().map_or(RemoteValue::Null, RemoteValue::Text);
            let number = sent[0].clone().map_or(RemoteValue::Null, RemoteValue::Decimal);
            let raw = sent[4].as_ref().map_or(RemoteValue::Null, |h| {
                RemoteValue::Binary([0, 255, 128].repeat(h.len() / 6))
            });
            assert!(*got == [number, text(1), text(2), text(3), raw]);
        }
    }
}

/// A table with large objects loads: the one of bytes is left out, said.
#[test]
fn a_table_with_large_objects_loads_its_other_columns() {
    let srv = fake::start(script()).unwrap();
    let load = |body: &str| {
        let m = format!(
            "let T = Oracle.Database(\"{}\"){{[Schema=\"SHOP\",Item=\"RECENT\"]}}[Data] in {body}",
            srv.server(false)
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
            c.open("Oracle.Database", &[Arg::Text(srv.server(false))])
                .unwrap()
        },
        &["SHOP.ORDERS"],
        &|| srv.seen().queries.len(),
    );
}

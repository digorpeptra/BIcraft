//! The Db2 connector end to end against the scripted fake DRDA server (src/fake.rs): TLS, the
//! exchange of attributes and the sign-in, navigation, folding into the SELECT sent, the types in
//! both byte orders, native statements, SQL errors as M errors, rows spread over query blocks,
//! hostile answers. No real Db2 server is involved.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ConnectErrorKind, Connector, Connectors, RemoteQuery, RemoteType, RemoteValue, Source,
};
use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_db2::ddm::{self, Ddm, cp, dss};
use bicraft_db2::fake::{self, Col, FakeServer, Reply, Script};
use bicraft_db2::types::sqltype;
use bicraft_db2::{Credential, Db2Connector, Password, Settings, sql, tls};

#[path = "fake_db2/real_server.rs"]
mod real_server;

const USER: &str = "db2inst1";
const PASSWORD: &str = "s3cret!";
const DATABASE: &str = "SAMPLE";
const ORDERS: &str = "\"SHOP\".\"ORDERS\"";

fn orders_columns() -> Vec<Col> {
    vec![
        Col::new("ID", sqltype::INTEGER).not_null(),
        Col::new("DAY", sqltype::DATE),
        Col::new("QTY", sqltype::SMALL),
        Col::decimal("AMOUNT", 9, 2),
        Col::new("CITY", sqltype::VARCHAR),
        Col::new("STAMP", sqltype::TIMESTAMP),
        Col::new("FLAG", sqltype::BOOLEAN),
        Col::new("BIG", sqltype::BIGINT),
        Col::new("RAW", sqltype::VARCHAR).ccsid(0),
        Col::new("RATIO", sqltype::FLOAT),
        Col::new("TM", sqltype::TIME),
        Col::new("CODE", sqltype::CHAR).length(4),
        Col::new("NOTE", sqltype::VARGRAPH),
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
            t("Paris"),
            t("2026-12-02-13.45.30.250000"),
            t("true"),
            t("-9000000000"),
            t("00ff"),
            t("0.5"),
            t("10.20.30"),
            t("ab"),
            t("Zoë"),
        ],
        vec![
            t("2"),
            t("1999-12-31"),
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
        ],
    ]
}

/// `ORDERS` with only the columns named.
fn orders_of(names: &[&str]) -> Reply {
    let cols = orders_columns();
    let idx: Vec<usize> = names
        .iter()
        .map(|n| cols.iter().position(|c| c.name == *n).unwrap())
        .collect();
    Reply::Rows {
        columns: idx.iter().map(|i| cols[*i].clone()).collect(),
        rows: orders_rows()
            .into_iter()
            .map(|r| idx.iter().map(|i| r[*i].clone()).collect())
            .collect(),
    }
}

fn objects() -> Reply {
    let c = |n: &str| Col::new(n, sqltype::VARCHAR).not_null();
    Reply::rows(
        &[
            c("TABSCHEMA"),
            c("TABNAME"),
            Col::new("TYPE", sqltype::CHAR).length(1).not_null(),
        ],
        &[
            &[Some("SHOP"), Some("ORDERS"), Some("T")],
            &[Some("SHOP"), Some("RECENT"), Some("V")],
            &[Some("STOCK"), Some("ITEMS"), Some("T")],
        ],
    )
}

fn names() -> Vec<String> {
    orders_columns().iter().map(|c| c.name.clone()).collect()
}

fn select_of(names: &[String]) -> String {
    let cols: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("SELECT {} FROM {ORDERS}", cols.join(", "))
}

fn without_raw() -> Vec<String> {
    names().into_iter().filter(|n| n != "RAW").collect()
}

const FOLDED: &str = "SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\" WHERE \"QTY\" >= 2 AND \"DAY\" >= DATE('2026-01-01') \
     AND (\"ID\" <> 5 OR \"ID\" IS NULL) ORDER BY \"QTY\" DESC NULLS LAST, \"ID\" ASC NULLS FIRST FETCH FIRST 2 ROWS ONLY";

const NATIVE: &str = "SELECT 42 AS N, 'é' AS T FROM SYSIBM.SYSDUMMY1";

/// Many rows: more than one query block.
const MANY: &str = "SELECT N FROM MANY";
const MANY_ROWS: usize = 3000;

/// A view with a large object.
const RECENT: &str = "\"SHOP\".\"RECENT\"";

const ITEMS: &str = "\"STOCK\".\"ITEMS\"";

const ALL_ITEMS: &str = "SELECT \"KEPT\", \"N\" FROM \"STOCK\".\"ITEMS\"";
const KEPT_ITEMS: &str = "SELECT \"KEPT\", \"N\" FROM \"STOCK\".\"ITEMS\" WHERE \"KEPT\" = TRUE";

fn items_columns() -> Vec<Col> {
    ["KEPT", "N"].map(|n| Col::new(n, sqltype::SMALL)).to_vec()
}

const LARGE: &str = "SELECT LARGE";

/// Texts and bytes longer than a block, short, empty and null.
fn large() -> Reply {
    let text = |t: &str| Some(t.to_string());
    let mut rows: Vec<Vec<Option<String>>> = (0..40)
        .map(|i| {
            let t = "Zoë 5€ ".repeat(i * 30 + 1);
            vec![text(&i.to_string()), text(&t), text("00FF"), text(&t)]
        })
        .collect();
    rows.push(vec![text("40"), None, None, text("")]);
    rows.push(vec![text("41"), text(""), text(""), text("x")]);
    let columns = vec![
        Col::new("ID", sqltype::INTEGER).not_null(),
        Col::new("DOC", sqltype::CLOB),
        Col::new("RAW", sqltype::BLOB),
        Col::new("WIDE", sqltype::DBCLOB).not_null(),
    ];
    Reply::Rows { columns, rows }
}

/// The answers of the fake `SAMPLE` database.
fn answer(q: &str) -> Reply {
    let all = names();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    match q {
        s if s == sql::OBJECTS_LUW => objects(),
        s if s == sql::columns(ORDERS) => match orders_of(&all) {
            Reply::Rows { columns, .. } => Reply::Rows {
                columns,
                rows: vec![],
            },
            other => other,
        },
        s if s == select_of(&names()) => orders_of(&all),
        s if s == sql::booleans("SHOP", "ORDERS").unwrap() => {
            Reply::rows(&[Col::new("COLNAME", sqltype::VARCHAR)], &[])
        }
        // a BOOLEAN as Db2 11.5.8 describes and sends it to this client: a SMALLINT
        s if s == sql::columns(ITEMS) => Reply::rows(&items_columns(), &[]),
        s if s == sql::booleans("STOCK", "ITEMS").unwrap() => {
            Reply::rows(&[Col::new("COLNAME", sqltype::VARCHAR)], &[&[Some("KEPT")]])
        }
        ALL_ITEMS => Reply::rows(
            &items_columns(),
            &[
                &[Some("1"), Some("1")],
                &[Some("0"), Some("0")],
                &[None, Some("0")],
            ],
        ),
        KEPT_ITEMS => Reply::rows(&items_columns(), &[&[Some("1"), Some("1")]]),
        s if s == select_of(&without_raw()) => {
            let without: Vec<&str> = all.iter().copied().filter(|n| *n != "RAW").collect();
            orders_of(&without)
        }
        FOLDED => Reply::rows(
            &[
                Col::new("ID", sqltype::INTEGER).not_null(),
                Col::new("QTY", sqltype::SMALL),
            ],
            &[&[Some("1"), Some("3")]],
        ),
        NATIVE => Reply::rows(
            &[
                Col::new("N", sqltype::INTEGER).not_null(),
                Col::new("T", sqltype::VARCHAR).not_null(),
            ],
            &[&[Some("42"), Some("é")]],
        ),
        MANY => Reply::Rows {
            columns: vec![Col::new("N", sqltype::VARCHAR).length(100)],
            rows: (0..MANY_ROWS)
                .map(|i| vec![Some(format!("row {i:0>60}"))])
                .collect(),
        },
        s if s == sql::columns(RECENT) => Reply::rows(
            &[
                Col::new("ID", sqltype::INTEGER).not_null(),
                Col::new("DOC", sqltype::BLOB),
            ],
            &[],
        ),
        "SELECT \"ID\" FROM \"SHOP\".\"RECENT\"" => {
            Reply::rows(&[Col::new("ID", sqltype::INTEGER).not_null()], &[&[Some("7")]])
        }
        LARGE => large(),
        "SELECT BAD" => Reply::error(-104, "42601", "BAD;SELECT;<select_list>"),
        _ => Reply::error(-204, "42704", "SHOP.NOTHERE"),
    }
}

fn script() -> Script {
    Script::new(USER, PASSWORD, DATABASE, Arc::new(answer))
}

fn start() -> FakeServer {
    fake::start(script()).unwrap()
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<Db2Connector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(Db2Connector::new(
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

fn connector(user: &str, password: &str) -> Arc<Db2Connector> {
    connector_with(user, password, trusted())
}

fn options(c: &Arc<Db2Connector>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// Desktop's navigation query of `SHOP.ORDERS`, then `body`.
fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = DB2.Database(\"{}\", \"sample\"),\n    SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector(USER, PASSWORD)))
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

/// A source of the fake database, outside the evaluator.
fn source(srv: &FakeServer, query: Option<&str>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text(srv.server()), Arg::Text(DATABASE.into())];
    if let Some(q) = query {
        args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
    }
    connector(USER, PASSWORD).open("DB2.Database", &args).unwrap()
}

fn orders_query() -> RemoteQuery {
    RemoteQuery {
        table: vec!["SHOP.ORDERS".into()],
        ..RemoteQuery::default()
    }
}

#[test]
fn desktop_navigation_query_loads_every_type() {
    let srv = start();
    // a binary column does not load into a model table: it is removed (folded)
    let t = load(
        &srv,
        ",\n    NoRaw = Table.RemoveColumns(SHOP_ORDERS, {\"RAW\"})\nin\n    NoRaw",
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(col(&t, "ID"), [CellValue::Int(1), CellValue::Int(2)]);
    assert_eq!(col(&t, "QTY"), [CellValue::Int(3), CellValue::Int(1)]);
    assert_eq!(col(&t, "BIG"), [CellValue::Int(-9_000_000_000), CellValue::Null]);
    assert_eq!(col(&t, "AMOUNT"), [CellValue::Real(12.5), CellValue::Real(-3.25)]);
    // 2026-01-05 is OLE day 46027, 1999-12-31 is 36525
    assert_eq!(t.column("DAY").unwrap().data_type, DataType::DateTime);
    assert_eq!(
        col(&t, "DAY"),
        [CellValue::DateTime(46_027.0), CellValue::DateTime(36_525.0)]
    );
    assert_eq!(col(&t, "FLAG"), [CellValue::Bool(true), CellValue::Bool(false)]);
    assert_eq!(
        col(&t, "CITY"),
        [CellValue::Text("Paris".into()), CellValue::Null]
    );
    assert_eq!(col(&t, "NOTE")[0], CellValue::Text("Zoë".into()));
    assert_eq!(col(&t, "RATIO")[0], CellValue::Real(0.5));
    assert_ne!(col(&t, "STAMP")[0], CellValue::Null);
    assert_ne!(col(&t, "TM")[0], CellValue::Null);
    let seen = srv.seen();
    assert_eq!(seen.logins, [(USER.to_string(), DATABASE.to_string())]);
    assert_eq!(seen.auth, ["ok"]);
    assert!(seen.collections.iter().all(|c| c == "NULLID"));
    // one connection: the listing, the columns (described only), the rows
    assert_eq!(
        seen.queries,
        [
            sql::OBJECTS_LUW.to_string(),
            sql::columns(ORDERS),
            sql::booleans("SHOP", "ORDERS").unwrap(),
            select_of(&without_raw())
        ]
    );
    assert!(seen.commits >= 2);
}

#[test]
fn every_value_reads_at_the_source_in_both_byte_orders() {
    for (little, unicode) in [(true, true), (false, false), (false, true)] {
        let srv = fake::start(Script {
            little,
            unicode,
            ..script()
        })
        .unwrap();
        let r = source(&srv, None).fetch(&orders_query(), 10).unwrap();
        let ty: Vec<_> = r.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
        use RemoteType as T;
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
                ("NOTE", T::Text),
            ]
        );
        let row = &r.rows[0];
        assert_eq!(row[3], RemoteValue::Decimal("12.50".into()), "{little}");
        assert_eq!(r.rows[1][3], RemoteValue::Decimal("-3.25".into()));
        assert_eq!(row[7], RemoteValue::Int(-9_000_000_000));
        assert_eq!(row[8], RemoteValue::Binary(vec![0, 0xFF]));
        assert_eq!(row[9], RemoteValue::Double(0.5));
        assert_eq!(
            row[5],
            RemoteValue::DateTime {
                year: 2026,
                month: 12,
                day: 2,
                millis: 49_530_250
            }
        );
        assert_eq!(row[10], RemoteValue::Time { millis: 37_230_000 });
        // CHAR keeps its padding at the source
        assert_eq!(row[11], RemoteValue::Text("ab  ".into()));
        assert_eq!(row[12], RemoteValue::Text("Zoë".into()));
        assert_eq!(r.rows[1][4], RemoteValue::Null);
        // text is never compared at the source (collations differ)
        assert!(!r.columns[4].comparable && r.columns[0].comparable);
        assert_eq!(srv.seen().auth, ["ok"]);
    }
}

#[test]
fn common_steps_fold_into_one_select() {
    let srv = start();
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(SHOP_ORDERS, each [QTY] >= 2 and [DAY] >= #date(2026, 1, 1) and [ID] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {\"ID\", \"QTY\"}),\n    \
         Sorted = Table.Sort(Cols, {{\"ID\", Order.Ascending}}),\n    \
         Resorted = Table.Sort(Sorted, {\"QTY\", Order.Descending}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
}

/// Db2 for Linux, UNIX and Windows describes a `BOOLEAN` as a `SMALLINT` (seen on 11.5.8), which a logical
/// column of the model refused: the catalog tells it from the others.
#[test]
fn a_boolean_sent_as_a_number_is_logical() {
    let srv = start();
    let items = |step: &str| {
        let m = format!(
            "let S = DB2.Database(\"{}\", \"sample\"), T = S{{[Schema=\"STOCK\",Item=\"ITEMS\"]}}[Data] in {step}",
            srv.server()
        );
        let t = load_m_with(&m, &options(&connector(USER, PASSWORD)));
        t.unwrap_or_else(|e| panic!("{e}: {:#?}", srv.seen().queries))
    };
    let t = items("T");
    let kept = [CellValue::Bool(true), CellValue::Bool(false), CellValue::Null];
    assert_eq!(col(&t, "KEPT"), kept);
    assert_eq!(col(&t, "N")[0], CellValue::Int(1));
    let t = items("Table.SelectRows(T, each [KEPT] = true)");
    assert_eq!(col(&t, "KEPT"), &kept[..1]);
    assert_eq!(srv.seen().queries.last().unwrap(), KEPT_ITEMS);
}

#[test]
fn navigation_table_and_native_query() {
    let srv = start();
    let c = connector(USER, PASSWORD);
    let m = format!(
        "Table.RemoveColumns(DB2.Database(\"{}\", \"sample\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("SHOP.ORDERS".into()),
            CellValue::Text("SHOP.RECENT".into()),
            CellValue::Text("STOCK.ITEMS".into())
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
    // a native query: sent as written, the filter local
    let m = format!(
        "Table.SelectRows(DB2.Database(\"{}\", \"sample\", [Query=\"{NATIVE}\"]), each [N] > 0)",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "N"), [CellValue::Int(42)]);
    assert_eq!(col(&t, "T"), [CellValue::Text("é".into())]);
    assert_eq!(srv.seen().queries.last().unwrap(), NATIVE);
    // another package collection is used for the statements
    let m = format!(
        "DB2.Database(\"{}\", \"sample\", [Query=\"{NATIVE}\", PackageCollection=\"mycoll\"])",
        srv.server()
    );
    load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(srv.seen().collections.last().unwrap(), "MYCOLL");
}

#[test]
fn rows_spread_over_query_blocks_and_explicit_closes() {
    for implicit_close in [true, false] {
        let srv = fake::start(Script {
            // a block shorter than a row: every row spans blocks
            block: 50,
            implicit_close,
            ..script()
        })
        .unwrap();
        let r = source(&srv, Some(MANY))
            .fetch(&RemoteQuery::default(), MANY_ROWS)
            .unwrap();
        assert_eq!(r.rows.len(), MANY_ROWS);
        assert_eq!(
            r.rows[MANY_ROWS - 1][0],
            RemoteValue::Text(format!("row {:0>60}", MANY_ROWS - 1))
        );
        let seen = srv.seen();
        assert!(seen.continues > MANY_ROWS, "{}", seen.continues);
        assert_eq!(seen.closes, usize::from(!implicit_close));
        // rows in chunks: the same rows
        let mut got = Vec::new();
        source(&srv, Some(MANY))
            .fetch_chunked(&RemoteQuery::default(), MANY_ROWS, &mut |c| {
                got.extend(c.rows);
                Ok(())
            })
            .unwrap();
        assert_eq!(got, r.rows);
    }
    // more rows than asked for
    let srv = start();
    let e = source(&srv, Some(MANY))
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
}

/// A server that never ends a query, answering each continuation with an empty query block:
/// the client stops at the first empty block instead of asking again forever.
#[test]
fn a_query_that_never_ends_is_refused() {
    let srv = fake::start(Script {
        endless: true,
        ..script()
    })
    .unwrap();
    let c = connector_with(
        USER,
        PASSWORD,
        Settings {
            command_timeout: Duration::from_secs(2),
            ..trusted()
        },
    );
    let args = [
        Arg::Text(srv.server()),
        Arg::Text(DATABASE.into()),
        Arg::Record(vec![("Query".into(), Arg::Text(NATIVE.into()))]),
    ];
    let e = c
        .open("DB2.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("without data or end"), "{e:?}");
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
        Arg::Text(DATABASE.into()),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("DB2.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

#[test]
fn refused_sign_ins_and_connections() {
    let q = |srv: &FakeServer| {
        format!(
            "DB2.Database(\"{}\", \"sample\", [Query=\"{NATIVE}\"])",
            srv.server()
        )
    };
    // a wrong password: a credentials error `try` does not catch, without the password
    let srv = start();
    let e = load_m_with(
        &format!("try Table.RowCount({}) otherwise null", q(&srv)),
        &options(&connector(USER, "wrong-pw")),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(matches!(e, Error::Connector(_)), "{text}");
    assert!(text.contains("password is not valid"), "{text}");
    assert!(!text.contains("wrong-pw"));
    let e = source(&srv, Some(NATIVE))
        .fetch(&RemoteQuery::default(), 10)
        .err();
    assert!(e.is_none(), "the right password signs in: {e:?}");
    let wrong = connector(USER, "wrong-pw")
        .open(
            "DB2.Database",
            &[Arg::Text(srv.server()), Arg::Text(DATABASE.into())],
        )
        .unwrap()
        .fetch(&orders_query(), 10)
        .unwrap_err();
    assert_eq!(wrong.kind, ConnectErrorKind::Credentials, "{}", wrong.message);
    assert_eq!(srv.seen().auth, ["refused", "ok", "refused"]);
    // a server without the user id and password mechanism
    let srv = fake::start(Script {
        mechanisms: vec![9],
        ..script()
    })
    .unwrap();
    let e = load_m_with(&q(&srv), &options(&connector(USER, PASSWORD))).unwrap_err();
    assert!(srv.seen().logins.is_empty(), "{e}");
    // a server below SQL application manager level 7
    let srv = fake::start(Script { sqlam: 6, ..script() }).unwrap();
    assert!(load_m_with(&q(&srv), &options(&connector(USER, PASSWORD))).is_err());
    assert!(srv.seen().logins.is_empty());
    // a database the server does not have
    let srv = start();
    let m = format!(
        "DB2.Database(\"{}\", \"other\", [Query=\"{NATIVE}\"])",
        srv.server()
    );
    let e = load_m_with(&m, &options(&connector(USER, PASSWORD))).unwrap_err();
    assert!(e.to_string().contains("RDBNFNRM"), "{e}");
    // a certificate of an unknown CA
    let srv = start();
    let e = load_m_with(
        &q(&srv),
        &options(&connector_with(USER, PASSWORD, Settings::default())),
    )
    .unwrap_err();
    assert!(e.to_string().contains("TLS"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // ... accepted when the certificate is trusted on purpose
    let any = Settings {
        trust_server_certificate: true,
        ..Settings::default()
    };
    let t = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, any))).unwrap();
    assert_eq!(t.row_count(), 1);
    // no credentials
    let none = Arc::new(Db2Connector::new(
        Arc::new(|_| Err("no credentials for this server".into())),
        trusted(),
    ));
    let e = load_m_with(&q(&srv), &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    // a closed port
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let q3 = format!("DB2.Database(\"127.0.0.1:{port}\", \"sample\", [Query=\"{NATIVE}\"])");
    assert!(load_m_with(&q3, &options(&connector(USER, PASSWORD))).is_err());
}

#[test]
fn server_errors_are_catchable_m_errors() {
    let srv = start();
    let c = connector(USER, PASSWORD);
    let m = format!(
        "let r = try Table.RowCount(DB2.Database(\"{}\", \"sample\", [Query=\"SELECT BAD\"])) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    let CellValue::Text(message) = &col(&t, "message")[0] else {
        panic!("no message");
    };
    assert!(
        message.contains("SQLCODE -104") && message.contains("42601"),
        "{message}"
    );
    // a table that is not in the catalog
    let mut s = source(&srv, None);
    let e = s
        .fetch(
            &RemoteQuery {
                table: vec!["SHOP.NOTHERE".into()],
                ..RemoteQuery::default()
            },
            10,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    // the view is listed but its columns cannot be described: an SQL error, and the source
    // signs in again for the next query
    let view = RemoteQuery {
        table: vec!["SHOP.RECENT".into()],
        ..RemoteQuery::default()
    };
    let e = s.fetch(&view, 10).unwrap_err();
    assert!(e.message.contains("SQLCODE -204"), "{}", e.message);
    assert_eq!(s.fetch(&orders_query(), 10).unwrap().rows.len(), 2);
}

/// Large objects come whole, each in its row, whatever the blocks cut, and an answer of more of them than the largest reply
/// is read: a row's are held, not a block's.
#[test]
fn large_objects_are_read_a_row_at_a_time() {
    let Reply::Rows { rows, .. } = large() else {
        unreachable!()
    };
    for (little, block) in [(true, 7), (false, 50), (true, 32_000)] {
        let srv = fake::start(Script {
            little,
            block,
            ..script()
        })
        .unwrap();
        let settings = Settings {
            max_reply_bytes: 60_000,
            ..trusted()
        };
        let args = [
            Arg::Text(srv.server()),
            Arg::Text(DATABASE.into()),
            Arg::Record(vec![("Query".into(), Arg::Text(LARGE.into()))]),
        ];
        let got = connector_with(USER, PASSWORD, settings)
            .open("DB2.Database", &args)
            .unwrap()
            .fetch(&RemoteQuery::default(), 100)
            .unwrap();
        assert_eq!(got.rows.len(), rows.len());
        for (got, sent) in got.rows.iter().zip(&rows) {
            let text = |c: &Option<String>| c.clone().map_or(RemoteValue::Null, RemoteValue::Text);
            let raw = match sent[2].as_deref() {
                None => RemoteValue::Null,
                Some("") => RemoteValue::Binary(vec![]),
                Some(_) => RemoteValue::Binary(vec![0, 255]),
            };
            assert_eq!(got[1..], [text(&sent[1]), raw, text(&sent[3])]);
        }
    }
    let srv = fake::start(Script {
        lose_object: true,
        ..script()
    })
    .unwrap();
    let e = source(&srv, Some(LARGE))
        .fetch(&RemoteQuery::default(), 100)
        .unwrap_err();
    assert!(e.message.contains("large object"), "{}", e.message);
}

/// One DSS of `kind` with `data`, as a hostile server's answer.
fn frame(kind: u8, data: &[u8]) -> Vec<u8> {
    ddm::frame(kind, 0, 1, data)
}

fn object(code: u16, data: Vec<u8>) -> Vec<u8> {
    Ddm { cp: code, data }.encode()
}

#[test]
fn hostile_answers_are_errors() {
    let hostile: Vec<(&str, Vec<u8>)> = vec![
        // no 0xD0 marker
        ("SELECT MARK", vec![0, 10, 0xAA, 2, 0, 1, 0, 4, 0x24, 0x11]),
        // a segment announcing a continuation that never comes
        ("SELECT CONT", {
            let mut b = frame(dss::OBJECT, &object(cp::SQLDARD, vec![0xFF, 0xFF, 0, 0]));
            b[0] |= 0x80;
            b
        }),
        // an object longer than its structure
        ("SELECT LONG", frame(dss::OBJECT, &[0x7F, 0xFF, 0x24, 0x11, 0, 0])),
        // an extended length of a nonsense size
        (
            "SELECT EXT",
            frame(dss::OBJECT, &[0x80, 0x05, 0x24, 0x11, 1, 0, 0, 0, 0]),
        ),
        // a description announcing 65 535 columns
        (
            "SELECT WIDE",
            frame(dss::OBJECT, &object(cp::SQLDARD, vec![0xFF, 0xFF, 0xFF, 0xFF])),
        ),
        // a description cut in the middle of a column
        ("SELECT CUT", {
            let mut d = fake::sqldard(true, &[Col::new("A", sqltype::INTEGER)]);
            d.truncate(d.len() - 5);
            frame(dss::OBJECT, &object(cp::SQLDARD, d))
        }),
        // a reply without any description
        ("SELECT NONE", frame(dss::REPLY, &object(cp::ENDUOWRM, vec![]))),
    ];
    let answers: Vec<(String, Vec<u8>)> = hostile.iter().map(|(q, b)| (q.to_string(), b.clone())).collect();
    let srv = fake::start(Script {
        answer: Arc::new(move |q: &str| match answers.iter().find(|(a, _)| a == q) {
            Some((_, b)) => Reply::Framed(b.clone()),
            None => answer(q),
        }),
        ..script()
    })
    .unwrap();
    let want = [
        "0xD0 marker",
        "ended early",
        "message ended early",
        "invalid extended length",
        "65535 columns",
        "message ended early",
        "no description",
    ];
    for ((q, _), want) in hostile.iter().zip(want) {
        let e = source(&srv, Some(q))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap_err();
        assert!(e.message.contains(want), "{q}: {}", e.message);
    }
    // the server still answers good queries
    assert_eq!(
        source(&srv, Some(NATIVE))
            .fetch(&RemoteQuery::default(), 10)
            .unwrap()
            .rows
            .len(),
        1
    );
}

const IFX_DATABASE: &str = "stores";
const IFX_FOLDED: &str = "SELECT FIRST 2 id, qty FROM shop.orders WHERE qty >= 2 AND sold >= MDY(1, 1, 2026) \
     AND (id <> 5 OR id IS NULL) ORDER BY qty DESC, id ASC";

fn ifx_columns() -> Vec<Col> {
    vec![
        Col::new("id", sqltype::INTEGER).not_null(),
        Col::new("sold", sqltype::DATE),
        Col::new("qty", sqltype::SMALL),
        Col::decimal("amount", 9, 2),
        Col::new("City Name", sqltype::VARCHAR),
    ]
}

/// The answers of the fake Informix `stores` database: `systables`, then `shop.orders`.
fn ifx_answer(q: &str) -> Reply {
    let c = |n: &str| Col::new(n, sqltype::CHAR).length(32).not_null();
    let all = "SELECT id, sold, qty, amount, \"City Name\" FROM shop.orders";
    match q {
        s if s == sql::OBJECTS_INFORMIX => Reply::rows(
            &[
                c("owner"),
                c("tabname"),
                Col::new("tabtype", sqltype::CHAR).length(1),
            ],
            &[
                &[Some("shop"), Some("orders"), Some("T")],
                &[Some("shop"), Some("recent"), Some("V")],
            ],
        ),
        "SELECT * FROM shop.orders" => Reply::rows(&ifx_columns(), &[]),
        s if s == all => Reply::rows(
            &ifx_columns(),
            &[
                &[
                    Some("1"),
                    Some("2026-01-05"),
                    Some("3"),
                    Some("12.50"),
                    Some("Lyon"),
                ],
                &[Some("2"), None, Some("1"), Some("-3.25"), None],
            ],
        ),
        IFX_FOLDED => Reply::rows(
            &[
                Col::new("id", sqltype::INTEGER).not_null(),
                Col::new("qty", sqltype::SMALL),
            ],
            &[&[Some("1"), Some("3")]],
        ),
        _ => Reply::error(-206, "42S02", "nothere"),
    }
}

fn ifx_connector() -> Arc<Db2Connector> {
    Arc::new(Db2Connector::informix(
        Arc::new(|_| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        trusted(),
    ))
}

#[test]
fn informix_navigation_loads_and_folds_in_its_sql() {
    let srv = fake::start(Script::informix(
        USER,
        PASSWORD,
        IFX_DATABASE,
        Arc::new(ifx_answer),
    ))
    .unwrap();
    let c = ifx_connector();
    // the navigation table, read from systables
    let m = format!(
        "Table.RemoveColumns(Informix.Database(\"{}\", \"stores\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("shop.orders".into()),
            CellValue::Text("shop.recent".into())
        ]
    );
    assert_eq!(
        col(&t, "Kind"),
        [CellValue::Text("Table".into()), CellValue::Text("View".into())]
    );
    assert_eq!(srv.seen().queries, [sql::OBJECTS_INFORMIX]);
    // the navigation step: lower-case names unquoted, others quoted
    let nav = format!(
        "let\n    Source = Informix.Database(\"{}\", \"stores\"),\n    orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data]",
        srv.server()
    );
    let t = load_m_with(&format!("{nav}\nin\n    orders"), &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    assert_eq!(col(&t, "sold")[1], CellValue::Null);
    assert_eq!(col(&t, "City Name")[0], CellValue::Text("Lyon".into()));
    assert_eq!(
        srv.seen().queries.last().unwrap(),
        "SELECT id, sold, qty, amount, \"City Name\" FROM shop.orders"
    );
    // the common steps fold into Informix's SELECT (the fake refuses Db2's constructs)
    let t = load_m_with(
        &format!(
            "{nav},\n    Rows = Table.SelectRows(orders, each [qty] >= 2 and [sold] >= #date(2026, 1, 1) and [id] <> 5),\n    \
             Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
             Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top"
        ),
        &options(&c),
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), IFX_FOLDED);
    let seen = srv.seen();
    // the database keeps its case; Informix's errors name Informix
    assert!(seen.logins.iter().all(|(u, d)| u == USER && d == IFX_DATABASE));
    let e = c
        .open(
            "Informix.Database",
            &[
                Arg::Text(srv.server()),
                Arg::Text(IFX_DATABASE.into()),
                Arg::Record(vec![("Query".into(), Arg::Text("SELECT nothing".into()))]),
            ],
        )
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.starts_with("Informix: SQLCODE -206"), "{}", e.message);
    // Db2's SQL is refused by the Informix fake
    assert!(fake::not_informix(FOLDED) && !fake::not_informix(IFX_FOLDED));
}

/// A request DSS of `object`, then its single reply's objects.
fn exchange(io: &mut std::net::TcpStream, corr: u16, object: Vec<u8>) -> Vec<(u16, Vec<u8>)> {
    use std::io::Write;
    io.write_all(&ddm::frame(dss::REQUEST, 0, corr, &object)).unwrap();
    let d = ddm::read_dss(io, 1 << 20).unwrap();
    assert_eq!(d.corr, corr);
    ddm::objects(&d.data)
        .unwrap()
        .into_iter()
        .map(|(c, b)| (c, b.to_vec()))
        .collect()
}

/// Without TLS, the fake speaks DRDA on the bare connection, and it ends a unit of work rolled
/// back (`RDBRLLBCK`, which Power BI Desktop's Db2 client sends after its sign-in,
/// docs/formats/desktop-connectors.md) with `ENDUOWRM` and a rolled-back disposition.
#[test]
fn a_plain_fake_answers_a_rollback() {
    let srv = fake::start(Script {
        tls: false,
        ..script()
    })
    .unwrap();
    let mut io = std::net::TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    io.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let excsat = Ddm::new(cp::EXCSAT).encode();
    assert_eq!(exchange(&mut io, 1, excsat)[0].0, cp::EXCSATRD);
    let reply = exchange(&mut io, 2, Ddm::new(cp::RDBRLLBCK).encode());
    let (code, data) = &reply[0];
    assert_eq!(*code, cp::ENDUOWRM);
    let disposition = ddm::objects(data)
        .unwrap()
        .into_iter()
        .find(|(c, _)| *c == 0x2115)
        .map(|(_, b)| b.to_vec());
    assert_eq!(disposition, Some(vec![2]), "rolled back");
    assert_eq!(srv.seen().rollbacks, 1);
    assert!(srv.seen().unsupported.is_empty());
}

/// An ODBC connection string naming IBM's Db2 driver runs through the connector:
/// `Odbc.DataSource` is `DB2.Database(hostname:port, database)`'s navigation table, its tables
/// folded as the connector's own; `Odbc.Query` runs the statement as the `Query` option does; a
/// password in the string is refused, never shown, and a missing database named.
#[test]
fn odbc_connection_strings_of_the_db2_driver_run_through_the_connector() {
    let srv = start();
    let c = connector(USER, PASSWORD);
    let o = options(&c);
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!(
        "DRIVER={{IBM DB2 ODBC DRIVER}};Hostname={host};Port={port};Database=sample;Protocol=TCPIP;Security=SSL"
    );
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data],\n    \
         Rows = Table.SelectRows(SHOP_ORDERS, each [QTY] >= 2 and [DAY] >= #date(2026, 1, 1) and [ID] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {{\"ID\", \"QTY\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"ID\", Order.Ascending}}}}),\n    \
         Resorted = Table.Sort(Sorted, {{\"QTY\", Order.Descending}}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top"
    );
    let t = load_m_with(&m, &o).unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{NATIVE}\")"), &o).unwrap();
    assert_eq!(col(&t, "N"), [CellValue::Int(42)]);
    assert_eq!(srv.seen().queries.last().unwrap(), NATIVE);
    let before = srv.seen().queries.len();
    let e = load_m_with(&format!("Odbc.DataSource(\"{cs};UID={USER};PWD=Hunter2\")"), &o).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e = load_m_with(
        &format!("Odbc.DataSource(\"DRIVER={{IBM DB2 ODBC DRIVER}};Hostname={host};Port={port}\")"),
        &o,
    )
    .unwrap_err();
    assert!(e.to_string().contains("database=…"), "{e}");
    assert_eq!(srv.seen().queries.len(), before);
}

/// An ODBC connection string naming IBM's Informix driver runs through the Informix connector:
/// `Odbc.DataSource` is `Informix.Database(host:service, database)`'s navigation table, its tables
/// read as the connector's own; `Odbc.Query` runs the statement as the `Query` option does; a
/// password in the string is refused and never shown, a missing or named (not numbered) service
/// and a missing database named.
#[test]
fn odbc_connection_strings_of_the_informix_driver_run_through_the_connector() {
    let srv = fake::start(Script::informix(
        USER,
        PASSWORD,
        IFX_DATABASE,
        Arc::new(ifx_answer),
    ))
    .unwrap();
    let o = options(&ifx_connector());
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!(
        "DRIVER={{IBM INFORMIX ODBC DRIVER}};HOST={host};SERVICE={port};SERVER=ol_stores;DATABASE={IFX_DATABASE}"
    );
    let t = load_m_with(
        &format!("Odbc.DataSource(\"{cs}\"){{[Schema=\"shop\",Item=\"orders\"]}}[Data]"),
        &o,
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    let all = "SELECT id, sold, qty, amount, \"\"City Name\"\" FROM shop.orders";
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{all}\")"), &o).unwrap();
    assert_eq!(col(&t, "City Name")[0], CellValue::Text("Lyon".into()));
    assert_eq!(
        srv.seen().queries.last().unwrap(),
        "SELECT id, sold, qty, amount, \"City Name\" FROM shop.orders"
    );
    assert!(srv.seen().logins.iter().all(|(_, d)| d == IFX_DATABASE));
    let before = srv.seen().queries.len();
    for (bad, says) in [
        (format!("{cs};UID={USER};PWD=Hunter2"), "credential"),
        (
            format!("DRIVER={{IBM INFORMIX ODBC DRIVER}};HOST={host};DATABASE={IFX_DATABASE}"),
            "service=…",
        ),
        (
            format!("DRIVER={{IBM INFORMIX ODBC DRIVER}};HOST={host};SERV=turbo;DB={IFX_DATABASE}"),
            "port number",
        ),
        (
            format!("DRIVER={{IBM INFORMIX ODBC DRIVER}};HOST={host};SERVICE={port}"),
            "database=…",
        ),
    ] {
        let e = load_m_with(&format!("Odbc.DataSource(\"{bad}\")"), &o)
            .unwrap_err()
            .to_string();
        assert!(e.contains(says) && !e.contains("Hunter2"), "{bad}: {e}");
    }
    assert_eq!(srv.seen().queries.len(), before);
}

/// A table with a large object of bytes loads without it, said.
#[test]
fn a_table_with_a_large_object_loads_its_other_columns() {
    let srv = start();
    let m = format!(
        "DB2.Database(\"{}\", \"sample\"){{[Schema=\"SHOP\",Item=\"RECENT\"]}}[Data]",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector(USER, PASSWORD))).unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(7)]);
    assert_eq!(t.left_out(), ["DOC"]);
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// Sources of one question, each with a connector of its own, ask the server for a table once between them.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = start();
    told::a_question_describes_a_table_once(
        &|told, right| {
            let password = if right { PASSWORD } else { "not the password" };
            let c = Arc::try_unwrap(connector(USER, password))
                .ok()
                .unwrap()
                .with_told(told);
            c.open(
                "DB2.Database",
                &[Arg::Text(srv.server()), Arg::Text(DATABASE.into())],
            )
            .unwrap()
        },
        &["SHOP.ORDERS"],
        &|| srv.seen().queries.len(),
    );
}

/// An answer that the server ends in the middle of a row is an error, not the rows before it.
#[test]
fn an_answer_that_ends_within_a_row_is_an_error() {
    let srv = fake::start(Script { cut: 3, ..script() }).unwrap();
    let got = source(&srv, Some(MANY)).fetch(&RemoteQuery::default(), MANY_ROWS);
    let e = got.map(|r| r.rows.len()).unwrap_err();
    assert!(e.message.contains("ended early"), "{e:?}");
}

/// A server without a table: a key matches no row, rather than a column being missing.
#[test]
fn a_server_without_tables_has_no_row_for_a_key() {
    let none = |q: &str| match q {
        sql::OBJECTS_LUW => Reply::rows(
            &["TABSCHEMA", "TABNAME", "TYPE"].map(|n| Col::new(n, sqltype::VARCHAR).not_null()),
            &[],
        ),
        q => answer(q),
    };
    let srv = fake::start(Script::new(USER, PASSWORD, DATABASE, Arc::new(none))).unwrap();
    let e = load(&srv, "\nin\n    SHOP_ORDERS").unwrap_err().to_string();
    assert!(e.contains("The key didn't match any rows"), "{e}");
}

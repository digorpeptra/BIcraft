//! The MySQL connector end to end against the scripted fake server (src/fake.rs): TLS after
//! `SSLRequest`, the sign-in methods and switches, navigation, folding into the SELECT sent, the
//! types, native statements and their parameters bound to prepared statements (binary rows),
//! errors as M errors, hostile answers. No real MySQL is needed;
//! `real_server_opt_in` runs against one only when `BICRAFT_MYSQL_TEST_SERVER` is set.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, ColumnChunks, ConnectErrorKind, Connector, Handed, NativeQuery, RemoteQuery, RemoteValue,
};
use bicraft_data::m::load_m_with;
use bicraft_data::wire::fake::cancelled_after;
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData};
use bicraft_mysql::fake::{self, Bound, Col, FakeServer, Method, Reply, Script};
use bicraft_mysql::types::{field, flag};
use bicraft_mysql::{Credential, MySqlConnector, Password, Pool, Settings, sql, tls};

#[path = "../../../testsupport/folding.rs"]
mod folding;
#[path = "fake_mysql/mariadb_server.rs"]
mod mariadb_server;

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

const ORDERS: &str = "`shop`.`orders`";

fn orders_columns() -> Vec<Col> {
    vec![
        Col::new("id", field::LONG),
        Col::new("day", field::DATE),
        Col::new("qty", field::SHORT).unsigned(),
        Col::new("amount", field::NEWDECIMAL),
        Col::new("city", field::VAR_STRING),
        Col::new("stamp", field::DATETIME),
        Col::new("flag", field::TINY).length(1),
        Col::new("big", field::LONGLONG),
        Col::new("ubig", field::LONGLONG).unsigned(),
        Col::new("raw", field::VAR_STRING).binary(),
        Col::new("doc", field::JSON).binary(),
        Col::new("ratio", field::DOUBLE),
        Col::new("bits", field::BIT).unsigned().length(1),
        Col::new("mask", field::BIT).unsigned().length(12),
        Col::new("tm", field::TIME),
        Col::new("yr", field::YEAR).unsigned(),
        Col::new("size", field::STRING).length(4),
    ]
}

fn orders_rows() -> Vec<Vec<Option<Vec<u8>>>> {
    let t = |s: &str| Some(s.as_bytes().to_vec());
    vec![
        vec![
            t("1"),
            t("2026-01-05"),
            t("3"),
            t("12.50"),
            t("Paris"),
            t("2026-12-02 13:45:30.250000"),
            t("1"),
            t("-9000000000"),
            t("18446744073709551615"),
            Some(vec![0, 0xFF]),
            t("{\"a\": 1}"),
            t("0.5"),
            Some(vec![1]),
            Some(vec![0x01, 0x02]),
            t("10:20:30"),
            t("2026"),
            t("big"),
        ],
        vec![
            t("2"),
            t("1999-12-31"),
            t("1"),
            t("-3.25"),
            None,
            t("0000-00-00 00:00:00"),
            t("0"),
            None,
            None,
            None,
            None,
            None,
            Some(vec![0]),
            None,
            None,
            None,
            None,
        ],
    ]
}

/// `orders` with only the columns named.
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
    let c = |n: &str| Col::new(n, field::VAR_STRING);
    Reply::rows(
        &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
        &[
            &[Some("shop"), Some("orders"), Some("BASE TABLE")],
            &[Some("shop"), Some("recent"), Some("VIEW")],
            &[Some("stock"), Some("items"), Some("BASE TABLE")],
        ],
    )
}

/// The catalog's foreign keys: a two-column key of `shop.orders` to `stock.items` of another
/// database (in key order) and a key of `shop.orders` to itself.
fn foreign_keys() -> Reply {
    let c = |n: &str| Col::new(n, field::VAR_STRING);
    let row = |k: &'static str, col: &'static str, to: &'static [&'static str; 2], to_col: &'static str| {
        [
            Some(k),
            Some("shop"),
            Some("orders"),
            Some(col),
            Some(to[0]),
            Some(to[1]),
            Some(to_col),
        ]
    };
    Reply::rows(
        &[
            c("CONSTRAINT_NAME"),
            c("TABLE_SCHEMA"),
            c("TABLE_NAME"),
            c("COLUMN_NAME"),
            c("REFERENCED_TABLE_SCHEMA"),
            c("REFERENCED_TABLE_NAME"),
            c("REFERENCED_COLUMN_NAME"),
        ],
        &[
            &row("fk_items", "item_id", &["stock", "items"], "id"),
            &row("fk_items", "shop_id", &["stock", "items"], "shop"),
            &row("fk_parent", "parent_id", &["shop", "orders"], "id"),
        ],
    )
}

fn names() -> Vec<String> {
    orders_columns().iter().map(|c| c.name.clone()).collect()
}

fn all_orders() -> String {
    let cols: Vec<String> = names().iter().map(|n| format!("`{n}`")).collect();
    format!("SELECT {} FROM {ORDERS}", cols.join(", "))
}

const FOLDED: &str = "SELECT `id`, `qty` FROM `shop`.`orders` WHERE `qty` >= 2 AND (`day` >= DATE '2026-01-01' AND TO_DAYS(`day`) >= 366) \
     AND (`id` <> 5 OR `id` IS NULL) ORDER BY `qty` DESC, `id` ASC LIMIT 2";

const NATIVE: &str = "SET @x = 1; SELECT 42 AS n, 'é' AS t; SELECT 2 AS other";

/// A native query with its parameters' markers turned into `?`
/// (`native_query_parameters_are_bound_to_a_prepared_statement`).
const BOUND: &str = "SELECT 42 AS n, 'é' AS t FROM DUAL WHERE ? = 7 AND '@id' <> ?";

/// A statement answered with [`every_type`]: as text (`COM_QUERY`), and prepared with one
/// parameter (binary rows).
const EVERY_TEXT: &str = "SELECT every";
const EVERY_BOUND: &str = "SELECT every WHERE ?";

/// A column of every type the text path reads, with a row of values, a row of zero dates and
/// limits, and a row of nulls.
fn every_type() -> Reply {
    let c = Col::new;
    let columns = vec![
        c("tb", field::TINY).length(1),
        c("ti", field::TINY).length(4),
        c("tu", field::TINY).unsigned().length(3),
        c("sm", field::SHORT),
        c("su", field::SHORT).unsigned(),
        c("md", field::INT24),
        c("i", field::LONG),
        c("iu", field::LONG).unsigned(),
        c("bg", field::LONGLONG),
        c("bu", field::LONGLONG).unsigned(),
        c("f", field::FLOAT),
        c("db", field::DOUBLE),
        c("dc", field::NEWDECIMAL),
        c("dt", field::DATE),
        c("ts", field::DATETIME),
        c("tp", field::TIMESTAMP),
        c("tm", field::TIME),
        c("yr", field::YEAR).unsigned(),
        c("v", field::VAR_STRING),
        Col {
            flags: flag::ENUM,
            ..c("e", field::STRING)
        },
        c("vb", field::VAR_STRING).binary(),
        c("bl", field::BLOB),
        c("bb", field::BLOB).binary(),
        c("b1", field::BIT).unsigned().length(1),
        c("b12", field::BIT).unsigned().length(12),
        c("b64", field::BIT).unsigned().length(64),
        c("j", field::JSON).binary(),
        c("g", field::GEOMETRY).binary(),
        c("nl", field::NULL),
    ];
    let t = |s: &str| Some(s.as_bytes().to_vec());
    let b = |v: &[u8]| Some(v.to_vec());
    let rows = vec![
        vec![
            t("2"),
            t("-128"),
            t("255"),
            t("-32768"),
            t("65535"),
            t("-8388608"),
            t("-2147483648"),
            t("4294967295"),
            t("-9223372036854775808"),
            t("18446744073709551615"),
            t("0.1"),
            t("0.30000000000000004"),
            t("-12345.6780"),
            t("2026-12-02"),
            t("2026-12-02 13:45:30.250000"),
            t("2026-12-02 13:45:30"),
            t("10:20:30.5"),
            t("2026"),
            t("héllo 'q' \\ \"x\""),
            t("medium"),
            b(&[0, 0xFF]),
            t("a long text"),
            b(&[1, 0, 2]),
            b(&[1]),
            b(&[0x01, 0x02]),
            b(&[0xFF; 8]),
            t("{\"a\": 1}"),
            b(&[1, 2, 3]),
            None,
        ],
        vec![
            t("0"),
            t("127"),
            t("0"),
            t("32767"),
            t("0"),
            t("8388607"),
            t("2147483647"),
            t("0"),
            t("9223372036854775807"),
            t("0"),
            t("-2.5"),
            t("1e300"),
            t("0.00"),
            t("0000-00-00"),
            t("0000-00-00 00:00:00"),
            t("1970-01-01 00:00:01"),
            t("00:00:00"),
            t("1901"),
            t(""),
            t(""),
            b(&[]),
            t(""),
            b(&[]),
            b(&[0]),
            b(&[0, 0]),
            b(&[0; 8]),
            t("[]"),
            b(&[]),
            None,
        ],
        vec![None; 29],
    ];
    Reply::Rows { columns, rows }
}

/// A binary result set of one `LONG` column whose row is `row` (hostile answers).
fn binary_answer(row: &[u8]) -> Reply {
    let mut out = fake::Out::new(1);
    out.packet(&[1]);
    out.packet(&fake::column_definition(&Col::new("a", field::LONG)));
    out.packet(&fake::eof(2));
    out.packet(row);
    out.packet(&fake::eof(2));
    Reply::Raw(out.bytes)
}

/// The answers of the fake `shop` database.
fn answer(q: &str) -> Reply {
    let all: Vec<String> = names();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    match q {
        s if s == sql::OBJECTS || s == sql::OBJECTS_ONE => objects(),
        s if s == sql::FOREIGN_KEYS => foreign_keys(),
        s if s == sql::columns(ORDERS) => match orders_of(&all) {
            Reply::Rows { columns, .. } => Reply::Rows {
                columns,
                rows: vec![],
            },
            other => other,
        },
        s if s == all_orders() => orders_of(&all),
        s if s == all_orders().replace(", `raw`", "") => {
            let without: Vec<&str> = all.iter().copied().filter(|n| *n != "raw").collect();
            orders_of(&without)
        }
        FOLDED => Reply::rows(
            &[
                Col::new("id", field::LONG),
                Col::new("qty", field::SHORT).unsigned(),
            ],
            &[&[Some("1"), Some("3")]],
        ),
        NATIVE => Reply::Many(vec![
            Reply::Ok,
            Reply::rows(
                &[Col::new("n", field::LONGLONG), Col::new("t", field::VAR_STRING)],
                &[&[Some("42"), Some("é")]],
            ),
            Reply::rows(&[Col::new("other", field::LONGLONG)], &[&[Some("2")]]),
        ]),
        BOUND => Reply::rows(
            &[Col::new("n", field::LONGLONG), Col::new("t", field::VAR_STRING)],
            &[&[Some("42"), Some("é")]],
        ),
        s if s == sql::columns(&sql::derived(BOUND)) => Reply::Rows {
            columns: vec![Col::new("n", field::LONGLONG), Col::new("t", field::VAR_STRING)],
            rows: vec![],
        },
        s if s == format!("SELECT `n` FROM {}", sql::derived(BOUND)) => {
            Reply::rows(&[Col::new("n", field::LONGLONG)], &[&[Some("42")]])
        }
        "SELECT ?, ?, ?, ?" | "SELECT '?', ?" => {
            Reply::rows(&[Col::new("a", field::LONGLONG)], &[&[Some("1")]])
        }
        EVERY_TEXT | EVERY_BOUND => every_type(),
        // hostile binary rows: a value cut short, a byte after the values, a value for a NULL
        // column, a row without its header; a column type without a binary layout
        "SELECT ? cut" => binary_answer(&[0, 0, 5, 0]),
        "SELECT ? tail" => binary_answer(&[0, 0, 5, 0, 0, 0, 9]),
        "SELECT ? head" => binary_answer(&[1, 0, 5, 0, 0, 0]),
        "SELECT ? null" => Reply::rows(&[Col::new("a", field::NULL)], &[&[Some("1")]]),
        "SELECT ? odd" => Reply::rows(&[Col::new("a", 20)], &[&[Some("1")]]),
        "SELECT 1" => Reply::rows(&[Col::new("1", field::LONGLONG)], &[&[Some("1")]]),
        "SELECT 1/0x" => Reply::error(1064, "42000", "You have an error in your SQL syntax"),
        "DO 1" => Reply::Ok,
        // a packet announcing 16 MiB that never comes, then nothing
        "SELECT huge" => Reply::Raw(vec![0xFF, 0xFF, 0xFF, 1]),
        // a packet out of sequence
        "SELECT order" => Reply::Raw(vec![1, 0, 0, 7, 1]),
        // a request for a local file
        "SELECT local" => Reply::Raw(vec![
            12, 0, 0, 1, 0xFB, b'/', b'e', b't', b'c', b'/', b'p', b'a', b's', b's', b'w', b'd',
        ]),
        // a column count of 2^32
        "SELECT wide" => Reply::Raw(vec![9, 0, 0, 1, 0xFE, 0, 0, 0, 0, 1, 0, 0, 0]),
        // a row with more values than columns
        "SELECT extra" => {
            let mut out = fake::Out::new(1);
            out.packet(&[1]);
            out.packet(&fake::column_definition(&Col::new("a", field::LONG)));
            out.packet(&fake::eof(2));
            out.packet(&[1, b'1', 1, b'2']);
            out.packet(&fake::eof(2));
            Reply::Raw(out.bytes)
        }
        _ => Reply::error(1146, "42S02", &format!("Table in `{q}` doesn't exist")),
    }
}

fn start_with(method: Method, tls: bool, switch: bool) -> FakeServer {
    fake::start(Script {
        method,
        tls,
        switch,
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap()
}

fn start(method: Method, tls: bool) -> FakeServer {
    start_with(method, tls, false)
}

fn connector_with(user: &str, password: &str, settings: Settings) -> Arc<MySqlConnector> {
    let (u, p) = (user.to_string(), password.to_string());
    Arc::new(MySqlConnector::new(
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

fn connector(user: &str, password: &str) -> Arc<MySqlConnector> {
    connector_with(user, password, trusted())
}

fn options(c: &Arc<MySqlConnector>) -> SourceOptions {
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// Desktop's navigation query of `shop.orders`, then `body`.
fn load(srv: &FakeServer, body: &str) -> Result<TableData, Error> {
    let m = format!(
        "let\n    Source = MySQL.Database(\"{}\", \"shop\"),\n    shop_orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data]{body}",
        srv.server()
    );
    load_m_with(&m, &options(&connector(USER, PASSWORD)))
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

#[test]
fn desktop_navigation_query_loads_every_type() {
    let srv = start(Method::CachingFast, true);
    // a binary column does not load into a model table: it is removed (folded)
    let t = load(
        &srv,
        ",\n    NoRaw = Table.RemoveColumns(shop_orders, {\"raw\"})\nin\n    NoRaw",
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    assert_eq!(col(&t, "id"), [CellValue::Int(1), CellValue::Int(2)]);
    assert_eq!(col(&t, "qty"), [CellValue::Int(3), CellValue::Int(1)]);
    assert_eq!(col(&t, "big"), [CellValue::Int(-9_000_000_000), CellValue::Null]);
    assert_eq!(t.column("amount").unwrap().data_type, DataType::Double);
    assert_eq!(col(&t, "amount"), [CellValue::Real(12.5), CellValue::Real(-3.25)]);
    // 2026-01-05 is OLE day 46027, 1999-12-31 is 36525
    assert_eq!(t.column("day").unwrap().data_type, DataType::DateTime);
    assert_eq!(
        col(&t, "day"),
        [CellValue::DateTime(46_027.0), CellValue::DateTime(36_525.0)]
    );
    // a zero DATETIME reads as null
    assert_ne!(col(&t, "stamp")[0], CellValue::Null);
    assert_eq!(col(&t, "stamp")[1], CellValue::Null);
    // TINYINT(1) and BIT(1) are logical, BIT(12) a whole number
    assert_eq!(col(&t, "flag"), [CellValue::Bool(true), CellValue::Bool(false)]);
    assert_eq!(col(&t, "bits"), [CellValue::Bool(true), CellValue::Bool(false)]);
    assert_eq!(col(&t, "mask")[0], CellValue::Int(258));
    assert_eq!(col(&t, "yr")[0], CellValue::Int(2026));
    assert_eq!(col(&t, "doc")[0], CellValue::Text("{\"a\": 1}".into()));
    assert_eq!(col(&t, "size")[0], CellValue::Text("big".into()));
    assert_eq!(col(&t, "ratio")[0], CellValue::Real(0.5));
    assert_eq!(col(&t, "city")[1], CellValue::Null);
    assert_ne!(col(&t, "tm")[0], CellValue::Null);
    let seen = srv.seen();
    assert_eq!(seen.logins.len(), 1);
    let (user, db, encrypted, caps) = seen.logins[0].clone();
    assert_eq!((user.as_str(), db.as_str(), encrypted), (USER, "shop", true));
    // never LOAD DATA LOCAL
    assert_eq!(caps & bicraft_mysql::proto::cap::LOCAL_FILES, 0);
    assert_eq!(seen.auth, ["ok CachingFast"]);
    // one connection: the listing, the columns (no rows), their collations, the rows
    assert_eq!(
        seen.queries,
        [
            sql::OBJECTS.to_string(),
            sql::columns(ORDERS),
            sql::collations("shop", "orders"),
            all_orders().replace(", `raw`", "")
        ]
    );
}

#[test]
fn every_value_reads_at_the_source() {
    let srv = start(Method::CachingFast, true);
    let mut s = connector(USER, PASSWORD)
        .open(
            "MySQL.Database",
            &[Arg::Text(srv.server()), Arg::Text("shop".into())],
        )
        .unwrap();
    let q = RemoteQuery {
        table: vec!["shop.orders".into()],
        ..RemoteQuery::default()
    };
    let r = s.fetch(&q, 10).unwrap();
    let ty: Vec<_> = r.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    use bicraft_data::connect::RemoteType as T;
    assert_eq!(
        ty,
        [
            ("id", T::Int32),
            ("day", T::Date),
            ("qty", T::Int32),
            ("amount", T::Decimal),
            ("city", T::Text),
            ("stamp", T::DateTime),
            ("flag", T::Logical),
            ("big", T::Int64),
            ("ubig", T::Decimal),
            ("raw", T::Binary),
            ("doc", T::Text),
            ("ratio", T::Double),
            ("bits", T::Logical),
            ("mask", T::Int64),
            ("tm", T::Time),
            ("yr", T::Int16),
            ("size", T::Text),
        ]
    );
    let row = &r.rows[0];
    assert_eq!(row[3], RemoteValue::Decimal("12.50".into()));
    assert_eq!(row[8], RemoteValue::Decimal("18446744073709551615".into()));
    assert_eq!(row[9], RemoteValue::Binary(vec![0, 0xFF]));
    assert_eq!(
        row[5],
        RemoteValue::DateTime {
            year: 2026,
            month: 12,
            day: 2,
            millis: 49_530_250
        }
    );
    assert_eq!(row[14], RemoteValue::Time { millis: 37_230_000 });
    // text is never compared at the source (case-insensitive collations)
    assert!(!r.columns[4].comparable && r.columns[0].comparable);
}

#[test]
fn common_steps_fold_into_one_select() {
    let srv = start(Method::CachingFast, true);
    let t = load(
        &srv,
        ",\n    Rows = Table.SelectRows(shop_orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [id] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {\"id\", \"qty\"}),\n    \
         Sorted = Table.Sort(Cols, {{\"id\", Order.Ascending}}),\n    \
         Resorted = Table.Sort(Sorted, {\"qty\", Order.Descending}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top",
    )
    .unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
}

#[test]
fn navigation_table_and_native_query() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    let m = format!(
        "Table.RemoveColumns(MySQL.Database(\"{}\", \"shop\"), {{\"Data\"}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("shop.orders".into()),
            CellValue::Text("shop.recent".into()),
            CellValue::Text("stock.items".into())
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
    // ReturnSingleDatabase lists the connection's database only
    let m = format!(
        "Table.RemoveColumns(MySQL.Database(\"{}\", \"shop\", [ReturnSingleDatabase = true]), {{\"Data\"}})",
        srv.server()
    );
    load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(srv.seen().queries.last().unwrap(), sql::OBJECTS_ONE);
    // a native query: sent as written, its first result set, the filter local
    let m = format!(
        "Table.SelectRows(MySQL.Database(\"{}\", \"shop\", [Query=\"{NATIVE}\"]), each [n] > 0)",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    assert_eq!(col(&t, "t"), [CellValue::Text("é".into())]);
    assert_eq!(srv.seen().queries.last().unwrap(), NATIVE);
}

#[test]
fn native_query_parameters_are_bound_to_a_prepared_statement() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    let db = format!("MySQL.Database(\"{}\", \"shop\")", srv.server());
    let q = "SELECT 42 AS n, 'é' AS t FROM DUAL WHERE";
    // a text with quotes and backslashes arrives as it is, never in the query's text
    let who = "O'Brien \\ \"x\" \\'";
    let m_who = who.replace('"', "\"\"");
    let want = [
        Bound {
            ty: field::LONGLONG,
            value: Some(7i64.to_le_bytes().to_vec()),
        },
        Bound {
            ty: field::VAR_STRING,
            value: Some(who.as_bytes().to_vec()),
        },
    ];
    for (query, params) in [
        (
            format!("{q} @id = 7 AND '@id' <> @who"),
            format!("[id = 7, who = \"{m_who}\"]"),
        ),
        (format!("{q} ? = 7 AND '@id' <> ?"), format!("{{7, \"{m_who}\"}}")),
    ] {
        let m = format!("Value.NativeQuery({db}, \"{query}\", {params})");
        let t = load_m_with(&m, &options(&c)).unwrap();
        assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
        assert_eq!(col(&t, "t"), [CellValue::Text("é".into())]);
        let seen = srv.seen();
        assert_eq!(seen.queries.last().unwrap(), BOUND);
        assert_eq!(seen.bound.last().unwrap(), &want);
    }
    // each statement is closed after its answer
    let seen = wait_closed(&srv, srv.seen().bound.len());
    assert_eq!(seen.closed, seen.bound.len());
    // a value of each kind, a null among them
    let m = format!("Value.NativeQuery({db}, \"SELECT ?, ?, ?, ?\", {{null, true, 0.5, #binary({{1, 2}})}})");
    load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(
        srv.seen().bound.last().unwrap(),
        &[
            Bound {
                ty: field::NULL,
                value: None
            },
            Bound {
                ty: field::TINY,
                value: Some(vec![1])
            },
            Bound {
                ty: field::DOUBLE,
                value: Some(0.5f64.to_le_bytes().to_vec())
            },
            Bound {
                ty: field::BLOB,
                value: Some(vec![1, 2])
            },
        ]
    );
    // steps folded over the query: its columns and the folded statement are prepared too, with
    // the same values
    let m = format!(
        "Table.SelectColumns(Value.NativeQuery({db}, \"{q} ? = 7 AND '@id' <> ?\", {{7, \"{m_who}\"}}, \
         [EnableFolding = true]), {{\"n\"}})"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    let seen = wait_closed(&srv, srv.seen().bound.len());
    assert_eq!(
        seen.queries.last().unwrap(),
        &format!("SELECT `n` FROM {}", sql::derived(BOUND))
    );
    assert!(seen.queries.contains(&sql::columns(&sql::derived(BOUND))));
    assert_eq!(seen.bound.len(), seen.closed);
    assert!(seen.bound.iter().rev().take(2).all(|b| b == &want));
    // without parameters the query goes as text
    let before = srv.seen().bound.len();
    let m = format!("Value.NativeQuery({db}, \"SELECT 1\", [])");
    load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(srv.seen().bound.len(), before);
    assert_eq!(srv.seen().queries.last().unwrap(), "SELECT 1");
    // as many `?` as parameters, checked before anything is sent
    let m = format!("Value.NativeQuery({db}, \"SELECT ?\", {{1, 2}})");
    let e = load_m_with(&m, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("markers"), "{e}");
    // a server that counts other placeholders: the statement closed, the query refused
    let closed = srv.seen().closed;
    let m = format!("Value.NativeQuery({db}, \"SELECT '?', ?\", {{1}})");
    let e = load_m_with(&m, &options(&c)).unwrap_err();
    assert!(e.to_string().contains("counts 2 parameters"), "{e}");
    assert_eq!(wait_closed(&srv, closed + 1).closed, closed + 1);
}

/// What the server saw once it has taken `closed` statement closes (or after 5 s): a
/// `COM_STMT_CLOSE` has no answer, so the client goes on before the server has read it.
fn wait_closed(srv: &FakeServer, closed: usize) -> fake::Seen {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let seen = srv.seen();
        if seen.closed >= closed || Instant::now() > deadline {
            return seen;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The binary rows of a prepared statement decode to the same columns and values as the text
/// rows of the same answer, through each way rows are read (all at once, and into columns).
#[test]
fn binary_rows_decode_as_text_rows() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    let open = || {
        c.open(
            "MySQL.Database",
            &[Arg::Text(srv.server()), Arg::Text("shop".into())],
        )
        .unwrap()
    };
    let mut text = source(&srv, Some(EVERY_TEXT));
    let mut db = open();
    let mut bound = db
        .native_query(
            &[],
            &NativeQuery {
                query: EVERY_BOUND.into(),
                parameters: Arg::List(vec![Arg::Number(1.0)]),
                fold: false,
            },
        )
        .unwrap()
        .unwrap();
    let a = text.fetch(&RemoteQuery::default(), 10).unwrap();
    let b = bound.fetch(&RemoteQuery::default(), 10).unwrap();
    assert_eq!(a.rows.len(), 3);
    assert_eq!(a, b);
    assert_eq!(srv.seen().queries.last().unwrap(), EVERY_BOUND);
    // loaded by the evaluator (values decoded into their columns; a model column holds no
    // binary value)
    let server = srv.server();
    let load = |source: String| {
        load_m_with(
            &format!("Table.RemoveColumns({source}, {{\"vb\", \"bb\", \"g\"}})"),
            &options(&c),
        )
        .unwrap()
    };
    let t = load(format!(
        "MySQL.Database(\"{server}\", \"shop\", [Query = \"{EVERY_TEXT}\"])"
    ));
    let u = load(format!(
        "Value.NativeQuery(MySQL.Database(\"{server}\", \"shop\"), \"{EVERY_BOUND}\", {{1}})"
    ));
    assert_eq!(t.row_count(), 3);
    assert_eq!(t, u);
}

#[test]
fn hostile_binary_answers_are_errors() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    for (q, want) in [
        ("SELECT ? cut", "cut short"),
        ("SELECT ? tail", "more values"),
        ("SELECT ? head", "0x00"),
        ("SELECT ? null", "binary row has a value"),
        ("SELECT ? odd", "binary values"),
        ("SELECT ? missing", "1146"),
    ] {
        let mut db = c
            .open(
                "MySQL.Database",
                &[Arg::Text(srv.server()), Arg::Text("shop".into())],
            )
            .unwrap();
        let mut s = db
            .native_query(
                &[],
                &NativeQuery {
                    query: q.into(),
                    parameters: Arg::List(vec![Arg::Number(1.0)]),
                    fold: false,
                },
            )
            .unwrap()
            .unwrap();
        let e = s.fetch(&RemoteQuery::default(), 10).unwrap_err();
        assert!(e.message.contains(want), "{q}: {}", e.message);
    }
}

/// `Tables.GetRelationships` over the navigation table: the foreign keys among its tables, a
/// multi-column key in key order and a key of a table to itself, read in one catalog query.
#[test]
fn relationships_are_the_foreign_keys_among_the_navigated_tables() {
    let srv = start(Method::CachingFast, true);
    let m = format!(
        "let\n    Source = MySQL.Database(\"{}\", \"shop\"),\n    \
         R = Tables.GetRelationships(Source),\n    \
         Joined = Table.TransformColumns(R, {{{{\"FromColumns\", each Text.Combine(_, \",\")}}, \
         {{\"ToColumns\", each Text.Combine(_, \",\")}}}})\nin\n    Joined",
        srv.server()
    );
    let t = load_m_with(&m, &options(&connector(USER, PASSWORD))).unwrap();
    let text = |s: &str| CellValue::Text(s.into());
    assert_eq!(col(&t, "FromTable"), [text("shop.orders"), text("shop.orders")]);
    assert_eq!(
        col(&t, "FromColumns"),
        [text("item_id,shop_id"), text("parent_id")]
    );
    assert_eq!(col(&t, "ToTable"), [text("stock.items"), text("shop.orders")]);
    assert_eq!(col(&t, "ToColumns"), [text("id,shop"), text("id")]);
    assert_eq!(
        srv.seen()
            .queries
            .iter()
            .filter(|q| *q == sql::FOREIGN_KEYS)
            .count(),
        1
    );
}

#[test]
fn every_sign_in_method() {
    let q = |srv: &FakeServer| {
        format!(
            "MySQL.Database(\"{}\", \"shop\", [Query=\"SELECT 1\"])",
            srv.server()
        )
    };
    for (method, tls, switch) in [
        (Method::CachingFast, true, false),
        (Method::CachingFull, true, false),
        (Method::Native, true, false),
        (Method::Clear, true, false),
        (Method::CachingFast, true, true),
        (Method::Native, true, true),
        (Method::CachingFast, false, false),
        (Method::Native, false, false),
        (Method::Native, false, true),
    ] {
        let srv = start_with(method, tls, switch);
        let settings = Settings {
            encrypt: tls,
            ..trusted()
        };
        let t = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, settings))).unwrap();
        assert_eq!(col(&t, "1"), [CellValue::Int(1)], "{method:?}");
        let seen = srv.seen();
        assert_eq!(seen.auth, [format!("ok {method:?}")], "{method:?} {switch}");
        assert_eq!(seen.logins[0].2, tls);
        // the password itself only for the full paths, inside TLS
        assert_eq!(
            seen.cleartext.is_empty(),
            !matches!(method, Method::CachingFull | Method::Clear)
        );
    }
}

#[test]
fn refused_sign_ins_and_connections() {
    let q = |srv: &FakeServer| {
        format!(
            "MySQL.Database(\"{}\", \"shop\", [Query=\"SELECT 1\"])",
            srv.server()
        )
    };
    // a wrong password: a credentials error `try` does not catch, without the password
    for method in [
        Method::CachingFast,
        Method::CachingFull,
        Method::Native,
        Method::Clear,
    ] {
        let srv = start(method, true);
        let e = load_m_with(
            &format!("try Table.RowCount({}) otherwise null", q(&srv)),
            &options(&connector(USER, "wrong-pw")),
        )
        .unwrap_err();
        let text = e.to_string();
        assert!(
            matches!(e, Error::Connector(_)) && text.contains("1045 (28000)"),
            "{method:?}: {text}"
        );
        assert!(!text.contains("wrong-pw"));
        assert_eq!(srv.seen().auth, ["refused"]);
    }
    // the password itself over an unencrypted connection is never sent
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    for method in [Method::CachingFull, Method::Clear] {
        let srv = start(method, false);
        let e = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, plain.clone()))).unwrap_err();
        assert!(e.to_string().contains("unencrypted"), "{e}");
        assert!(!srv.seen().cleartext.iter().any(|p| p.contains(PASSWORD)));
    }
    // a server without TLS, while encryption is asked for
    let srv = start(Method::CachingFast, false);
    let e = load_m_with(&q(&srv), &options(&connector(USER, PASSWORD))).unwrap_err();
    assert!(e.to_string().contains("encrypted"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a certificate of an unknown CA
    let srv = start(Method::CachingFast, true);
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
    let t = load_m_with(&q(&srv), &options(&connector_with(USER, PASSWORD, any))).unwrap();
    assert_eq!(t.row_count(), 1);
    // no credentials
    let none = Arc::new(MySqlConnector::new(
        Arc::new(|_| Err("no credentials for this server".into())),
        trusted(),
    ));
    let e = load_m_with(&q(&srv), &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    // a closed port
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let q3 = format!("MySQL.Database(\"127.0.0.1:{port}\", \"shop\", [Query=\"SELECT 1\"])");
    assert!(load_m_with(&q3, &options(&connector(USER, PASSWORD))).is_err());
}

/// Azure Database for MySQL (G21): `AzureDatabaseForMySQL.Database` runs as `MySQL.Database`
/// over TLS, a `user@server` login goes as typed, and an Azure server (by its function or its
/// `*.mysql.database.azure.com` name) is never reached without TLS: no password or scramble goes
/// out in clear.
#[test]
fn azure_servers_run_over_tls_only() {
    let srv = fake::start(Script {
        method: Method::Clear,
        switch: true,
        ..Script::new("reader@my-shop", PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let q = format!(
        "Table.RemoveColumns(AzureDatabaseForMySQL.Database(\"{}\", \"shop\"){{[Schema=\"shop\",Item=\"orders\"]}}[Data], {{\"raw\"}})",
        srv.server()
    );
    let t = load_m_with(&q, &options(&connector("reader@my-shop", PASSWORD))).unwrap();
    assert_eq!(t.row_count(), 2);
    let seen = srv.seen();
    assert_eq!(
        (seen.logins[0].0.as_str(), seen.logins[0].2),
        ("reader@my-shop", true)
    );
    // TLS turned off on the server and in bicraft: refused before any connection
    let plain_srv = start(Method::Native, false);
    let plain = Settings {
        encrypt: false,
        ..Settings::default()
    };
    let port = plain_srv.port;
    for q in [
        format!(
            "MySQL.Database(\"my-shop.mysql.database.azure.com:{port}\", \"shop\", [Query=\"SELECT 1\"])"
        ),
        format!(
            "AzureDatabaseForMySQL.Database(\"{}\", \"shop\", [Query=\"SELECT 1\"])",
            plain_srv.server()
        ),
    ] {
        let e = load_m_with(&q, &options(&connector_with(USER, PASSWORD, plain.clone()))).unwrap_err();
        assert!(e.to_string().contains("encrypted connections only"), "{q}: {e}");
    }
    assert!(plain_srv.seen().logins.is_empty() && plain_srv.seen().auth.is_empty());
}

/// MariaDB (G21): `MariaDB.Contents` runs over the MySQL client against the fake's MariaDB mode
/// (a `5.5.5-…-MariaDB` greeting, `CLIENT_MYSQL` cleared and MariaDB's own capabilities offered,
/// a client asking for any of them refused). Without a database it signs in without one and
/// lists the databases, then a database's tables and views, by `Name` and `Kind`; with one (the
/// argument, or `server;database`) that database's; a table's steps fold into one `SELECT`.
#[test]
fn mariadb_contents_runs_over_the_mysql_client() {
    let shop_only = |q: &str| {
        if q != sql::OBJECTS_ONE {
            return answer(q);
        }
        let c = |n: &str| Col::new(n, field::VAR_STRING);
        Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
            &[
                &[Some("shop"), Some("orders"), Some("BASE TABLE")],
                &[Some("shop"), Some("recent"), Some("VIEW")],
            ],
        )
    };
    let srv = fake::start(Script {
        method: Method::Native,
        mariadb: true,
        ..Script::new(USER, PASSWORD, Arc::new(shop_only))
    })
    .unwrap();
    let (u, p) = (USER.to_string(), PASSWORD.to_string());
    let c = Arc::new(MySqlConnector::mariadb(
        Arc::new(move |server: &str| {
            assert!(!server.contains(';'), "{server}");
            Ok(Credential {
                user: u.clone(),
                password: Password::new(&p),
            })
        }),
        trusted(),
    ));
    assert!(c.handles("MariaDB.Contents") && !c.handles("MySQL.Database"));
    assert!(!connector(USER, PASSWORD).handles("MariaDB.Contents"));
    let o = options(&c);
    let server = srv.server();
    let text = |s: &str| CellValue::Text(s.into());
    // no database: the databases, then one database's tables and views
    let t = load_m_with(
        &format!("Table.RemoveColumns(MariaDB.Contents(\"{server}\"), {{\"Data\"}})"),
        &o,
    )
    .unwrap();
    assert_eq!(col(&t, "Name"), [text("shop"), text("stock")]);
    assert_eq!(col(&t, "Kind"), [text("Database"), text("Database")]);
    let shop = format!("MariaDB.Contents(\"{server}\"){{[Name=\"shop\",Kind=\"Database\"]}}[Data]");
    let t = load_m_with(&format!("Table.RemoveColumns({shop}, {{\"Data\"}})"), &o).unwrap();
    assert_eq!(col(&t, "Name"), [text("orders"), text("recent")]);
    assert_eq!(col(&t, "Kind"), [text("Table"), text("View")]);
    // a table's steps fold into one SELECT, whichever way the database is named
    for source in [
        shop,
        format!("MariaDB.Contents(\"{server}\", \"shop\")"),
        format!("MariaDB.Contents(\"{server};shop\", null, false)"),
    ] {
        let m = format!(
            "let\n    Source = {source},\n    orders = Source{{[Name=\"orders\",Kind=\"Table\"]}}[Data],\n    \
             Rows = Table.SelectRows(orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [id] <> 5),\n    \
             Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
             Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
             Top = Table.FirstN(Sorted, 2)\nin\n    Top"
        );
        let t = load_m_with(&m, &o).unwrap_or_else(|e| panic!("{source}: {e}"));
        assert_eq!(col(&t, "id"), [CellValue::Int(1)], "{source}");
        assert_eq!(srv.seen().queries.last().unwrap(), FOLDED, "{source}");
    }
    // two different databases, a database that is not text
    for bad in [
        format!("MariaDB.Contents(\"{server};shop\", \"stock\")"),
        format!("MariaDB.Contents(\"{server}\", 1)"),
        format!("MariaDB.Contents(\"{server}\", \"shop\", \"yes\")"),
    ] {
        assert!(load_m_with(&bad, &o).is_err(), "{bad}");
    }
    let seen = srv.seen();
    // browsing signs in without a database (no CLIENT_CONNECT_WITH_DB), the others with theirs;
    // every sign-in succeeded, so none asked for a MariaDB capability
    let with_db = bicraft_mysql::proto::cap::CONNECT_WITH_DB;
    assert!(
        seen.logins
            .iter()
            .any(|(_, d, tls, caps)| d.is_empty() && *tls && caps & with_db == 0),
        "{:?}",
        seen.logins
    );
    assert!(
        seen.logins
            .iter()
            .any(|(_, d, _, caps)| d == "shop" && caps & with_db != 0)
    );
    assert!(
        !seen.auth.is_empty() && seen.auth.iter().all(|a| a == "ok Native"),
        "{:?}",
        seen.auth
    );
}

/// SingleStore (G21): `SingleStoreODBC.Contents(server, database)` runs over the MySQL client
/// (SingleStore is wire-compatible with MySQL), lists the database's tables and views by `Name`
/// and `Kind`, folds a table's steps into one SELECT in that database; a DSN, an option and a
/// missing credential are errors, the last before any connection.
#[test]
fn singlestore_contents_runs_over_the_mysql_client() {
    let shop_only = |q: &str| {
        if q != sql::OBJECTS_ONE {
            return answer(q);
        }
        let c = |n: &str| Col::new(n, field::VAR_STRING);
        Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
            &[
                &[Some("shop"), Some("orders"), Some("BASE TABLE")],
                &[Some("shop"), Some("recent"), Some("VIEW")],
            ],
        )
    };
    let srv = fake::start(Script {
        method: Method::Native,
        ..Script::new(USER, PASSWORD, Arc::new(shop_only))
    })
    .unwrap();
    let c = connector(USER, PASSWORD);
    assert!(c.handles("SingleStoreODBC.Contents"));
    let o = options(&c);
    let server = srv.server();
    let text = |s: &str| CellValue::Text(s.into());
    let source = format!("SingleStoreODBC.Contents(\"{server}\", \"shop\")");
    let t = load_m_with(&format!("Table.RemoveColumns({source}, {{\"Data\"}})"), &o).unwrap();
    assert_eq!(col(&t, "Name"), [text("orders"), text("recent")]);
    assert_eq!(col(&t, "Kind"), [text("Table"), text("View")]);
    let m = format!(
        "let\n    Source = {source},\n    orders = Source{{[Name=\"orders\",Kind=\"Table\"]}}[Data],\n    \
         Rows = Table.SelectRows(orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [id] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top"
    );
    let t = load_m_with(&m, &o).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
    assert!(
        srv.seen().logins.iter().all(|(_, d, tls, _)| d == "shop" && *tls),
        "{:?}",
        srv.seen().logins
    );
    for (bad, why) in [
        (
            "SingleStoreODBC.Contents(\"DSN=shop\", \"shop\")".to_string(),
            "ODBC data source",
        ),
        (
            format!("SingleStoreODBC.Contents(\"{server}\", \"shop\", [Query=\"SELECT 1\"])"),
            "option `Query`",
        ),
    ] {
        let e = load_m_with(&bad, &o).unwrap_err();
        assert!(e.to_string().contains(why), "{bad}: {e}");
    }
    // no credentials: a credentials error, and nothing reaches the server
    let logins = srv.seen().logins.len();
    let none = Arc::new(MySqlConnector::new(
        Arc::new(|server: &str| Err(format!("no credentials for `{server}`"))),
        trusted(),
    ));
    let e = load_m_with(&m, &options(&none)).unwrap_err();
    assert!(e.to_string().contains("no credentials"), "{e}");
    assert_eq!(srv.seen().logins.len(), logins);
}

#[test]
fn server_errors_are_catchable_m_errors() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    let m = format!(
        "let r = try Table.RowCount(MySQL.Database(\"{}\", \"shop\", [Query=\"SELECT 1/0x\"])) in #table({{\"reason\", \"message\"}}, {{{{r[Error][Reason], r[Error][Message]}}}})",
        srv.server()
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "reason"), [CellValue::Text("DataSource.Error".into())]);
    assert_eq!(
        col(&t, "message"),
        [CellValue::Text(
            "MySQL: 1064 (42000): You have an error in your SQL syntax".into()
        )]
    );
}

/// A source of the fake database, outside the evaluator.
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
    let padded = format!("{NATIVE} /* {} */", "x".repeat(32 << 10));
    let args = [
        Arg::Text(format!("127.0.0.1:{port}")),
        Arg::Text("shop".into()),
        Arg::Record(vec![("Query".into(), Arg::Text(padded))]),
    ];
    let e = c
        .open("MySQL.Database", &args)
        .unwrap()
        .fetch(&RemoteQuery::default(), 10)
        .unwrap_err();
    assert!(e.message.contains("the statement did not finish within"), "{e:?}");
}

/// A statement whose command is cancelled is ended on its server by its connection's number; one that ends
/// by itself is not.
#[test]
fn a_cancelled_statement_is_killed_on_its_server() {
    let srv = fake::start(Script {
        endless: Some("SLEEP".into()),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    let kills = || {
        let sent = srv.seen().queries;
        sent.into_iter()
            .filter(|q| q.starts_with("KILL"))
            .collect::<Vec<_>>()
    };
    assert!(
        source(&srv, Some(NATIVE))
            .fetch(&RemoteQuery::default(), 10)
            .is_ok()
    );
    assert!(kills().is_empty());
    let (r, on) = cancelled_after(Duration::from_millis(300), || {
        source(&srv, Some("SELECT SLEEP(3600)")).fetch(&RemoteQuery::default(), 10)
    });
    assert!(r.unwrap_err().message.contains("cancelled by the client"));
    assert!(on < Duration::from_secs(2), "{on:?}");
    assert_eq!(kills(), [format!("KILL CONNECTION {}", fake::CONNECTION_ID)]);
}

fn source(srv: &FakeServer, query: Option<&str>) -> Box<dyn bicraft_data::connect::Source> {
    let mut args = vec![Arg::Text(srv.server()), Arg::Text("shop".into())];
    if let Some(q) = query {
        args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
    }
    connector(USER, PASSWORD).open("MySQL.Database", &args).unwrap()
}

#[test]
fn row_caps_and_hostile_answers_are_errors() {
    let srv = start(Method::CachingFast, true);
    // more rows than asked for
    let mut s = source(&srv, None);
    let q = RemoteQuery {
        table: vec!["shop.orders".into()],
        ..RemoteQuery::default()
    };
    assert_eq!(s.fetch(&q, 1).unwrap_err().kind, ConnectErrorKind::Limit);
    // the source reconnects after the cap
    assert_eq!(s.fetch(&q, 10).unwrap().rows.len(), 2);
    // a statement without a result set
    let mut s = source(&srv, Some("DO 1"));
    let e = s.fetch(&RemoteQuery::default(), 10).unwrap_err();
    assert!(e.message.contains("no rows"), "{}", e.message);
    // hostile answers: errors, never a panic, a hang or a large allocation
    for (q, want) in [
        ("SELECT huge", "ended early"),
        ("SELECT order", "out of order"),
        ("SELECT local", "local file"),
        ("SELECT wide", "column count"),
        ("SELECT extra", "more values"),
    ] {
        let mut s = source(&srv, Some(q));
        let e = s.fetch(&RemoteQuery::default(), 10).unwrap_err();
        assert!(e.message.contains(want), "{q}: {}", e.message);
    }
}

/// The sources of connectors sharing a pool hand their idle connection to the next source of
/// the same server, database and credentials: one sign-in for several queries, a `COM_PING`
/// before each reuse. A native statement signs in on its own; a connection stopped in the
/// middle of an answer or left after a server error is not reused; other credentials never get
/// it; and a pooled connection the server closed is replaced by a new one.
#[test]
fn sources_sharing_a_pool_sign_in_once() {
    let srv = start(Method::CachingFast, true);
    let pool = Pool::default();
    let with_pool = |password: &str| {
        let p = password.to_string();
        MySqlConnector::new(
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
    let open = |c: &MySqlConnector, server: &FakeServer, query: Option<&str>| {
        let mut args = vec![Arg::Text(server.server()), Arg::Text("shop".into())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("MySQL.Database", &args).unwrap()
    };
    let q = RemoteQuery {
        table: vec!["shop.orders".into()],
        ..RemoteQuery::default()
    };
    // a connector per evaluation, as the engine makes them, all on the session's pool
    for _ in 0..3 {
        let c = with_pool(PASSWORD);
        assert_eq!(open(&c, &srv, None).fetch(&q, 10).unwrap().rows.len(), 2);
    }
    assert_eq!(srv.seen().logins.len(), 1);
    assert_eq!(srv.seen().pings, 2);
    assert_eq!(pool.idle_count(), 1);

    let c = with_pool(PASSWORD);
    let native = open(&c, &srv, Some(NATIVE))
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
        table: vec!["shop.recent".into()],
        ..RemoteQuery::default()
    };
    let e = open(&c, &srv, None).fetch(&view, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert_eq!(pool.idle_count(), 0);
    assert_eq!(srv.seen().logins.len(), 3);

    // another password signs in itself (and is refused); the idle connection stays
    open(&c, &srv, None).fetch(&q, 10).unwrap();
    assert_eq!(pool.idle_count(), 1);
    let wrong = with_pool("not-the-password");
    let e = open(&wrong, &srv, None).fetch(&q, 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert_eq!(srv.seen().logins.len(), 5);
    assert_eq!(pool.idle_count(), 1);

    // a server that closes a connection after the four statements of a query (the listing,
    // the columns, their collations, the rows): the pooled one fails its ping (unanswered) and
    // a new connection answers
    let closing = fake::start(Script {
        close_after: Some(4),
        ..Script::new(USER, PASSWORD, Arc::new(answer))
    })
    .unwrap();
    for _ in 0..2 {
        assert_eq!(open(&c, &closing, None).fetch(&q, 10).unwrap().rows.len(), 2);
    }
    assert_eq!(closing.seen().logins.len(), 2);
}

/// Sources of one question, each with a connector of its own, ask the server for a table once between them; an error is
/// asked again, and another account asks for itself.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    // (the server says the collations of the orders, which [`answer`] does not know)
    let of_orders = |q: &str| match q {
        q if q == sql::collations("shop", "orders") => Reply::rows(
            &["COLUMN_NAME", "CHARACTER_SET_NAME", "COLLATION_NAME"].map(|n| Col::new(n, field::VAR_STRING)),
            &[&[Some("city"), Some("utf8mb4"), Some("utf8mb4_bin")]],
        ),
        q => answer(q),
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(of_orders))).unwrap();
    let told = bicraft_data::told::Told::default();
    let read = |password: &str, told: Option<&bicraft_data::told::Told>, table: &str| {
        let p = password.to_string();
        let c = MySqlConnector::new(
            Arc::new(move |_| {
                Ok(Credential {
                    user: USER.into(),
                    password: Password::new(&p),
                })
            }),
            trusted(),
        )
        .with_told(told.cloned());
        let args = [Arg::Text(srv.server()), Arg::Text("shop".into())];
        let mut source = c.open("MySQL.Database", &args).unwrap();
        let q = RemoteQuery {
            table: vec![table.into()],
            ..RemoteQuery::default()
        };
        source.fetch(&q, 10).map(|r| r.rows.len())
    };
    let sent = |f: &dyn Fn()| {
        let before = srv.seen().queries.len();
        f();
        srv.seen().queries.len() - before
    };
    let rows = read(PASSWORD, None, "shop.orders").unwrap();
    let alone = sent(&|| assert_eq!(read(PASSWORD, None, "shop.orders").unwrap(), rows));
    let first = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "shop.orders").unwrap(), rows));
    assert_eq!(first, alone);
    let next = sent(&|| assert_eq!(read(PASSWORD, Some(&told), "shop.orders").unwrap(), rows));
    assert_eq!(next, 1, "the rows alone");
    // (the list of the tables is known, the columns are not there)
    for _ in 0..2 {
        let failed = sent(&|| assert!(read(PASSWORD, Some(&told), "shop.recent").is_err()));
        assert_eq!(failed, 1);
    }
    let e = read("not-the-password", Some(&told), "shop.orders").unwrap_err();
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
    let c = MySqlConnector::new(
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
    let args = [Arg::Text(srv.server()), Arg::Text("shop".into())];
    let q = RemoteQuery {
        table: vec!["shop.orders".into()],
        ..RemoteQuery::default()
    };
    let fetch = || c.open("MySQL.Database", &args).unwrap().fetch(&q, 10).unwrap();
    assert_eq!(fetch().rows.len(), 2);
    let started = Instant::now();
    assert_eq!(fetch().rows.len(), 2);
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(srv.seen().pings, 1);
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
                columns: vec![Col::new("n", field::LONG)],
                rows: (0..N).map(|i| vec![Some(i.to_string().into_bytes())]).collect(),
            }
        } else {
            answer(q)
        }
    });
    let srv = fake::start(Script {
        method: Method::CachingFast,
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

/// The columns and rows of the fake table `shop.g139`: every type the connector reads straight
/// and a few it does not, blanks, repeated and new text, decimals within and past currency.
fn g139() -> Reply {
    const N: usize = bicraft_data::connect::CHUNK_ROWS + 7;
    let columns = vec![
        Col::new("id", field::LONG),
        Col::new("big", field::LONGLONG),
        Col::new("qty", field::SHORT).unsigned(),
        Col::new("amount", field::NEWDECIMAL),
        Col::new("city", field::VAR_STRING),
        Col::new("day", field::DATE),
        Col::new("at", field::DATETIME),
        Col::new("ratio", field::DOUBLE),
        Col::new("flag", field::TINY).length(1),
        Col::new("ubig", field::LONGLONG).unsigned(),
        Col::new("t", field::TIME),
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
        "0000-00-00",
    ];
    let rows = (0..N)
        .map(|i| {
            let blank = |n: usize, v: String| (i % n != 0).then(|| v.into_bytes());
            vec![
                Some(i.to_string().into_bytes()),
                blank(17, (i as i64 * 1_000_003 - 5_000_000_000_000).to_string()),
                Some((i % 300).to_string().into_bytes()),
                blank(13, amounts[i % amounts.len()].to_string()),
                blank(11, cities[i % cities.len()].to_string()),
                blank(7, days[i % days.len()].to_string()),
                blank(5, format!("2026-12-02 13:45:{:02}.{:03}", i % 60, i % 1000)),
                Some(format!("{}", i as f64 / 8.0).into_bytes()),
                Some(if i % 3 == 0 { "1" } else { "0" }.as_bytes().to_vec()),
                blank(19, "18446744073709551615".to_string()),
                blank(23, "13:45:30".to_string()),
            ]
        })
        .collect();
    Reply::Rows { columns, rows }
}

/// G139: values decoded straight into the columns load the table the evaluator loads
/// (`Table.Buffer`): every type, blanks, row order, across chunks; the typed columns arrive
/// packed, and a hostile answer (invalid UTF-8, a number that does not parse, a row of more
/// values than columns, a broken packet) is the same error as when the rows are handed over.
#[test]
fn rows_decoded_into_columns_load_as_the_general_path() {
    let srv = fake::start(Script {
        method: Method::CachingFast,
        tls: true,
        ..Script::new(
            USER,
            PASSWORD,
            Arc::new(|q: &str| match q {
                "SELECT g139" => g139(),
                "SELECT utf8" => Reply::Rows {
                    columns: vec![Col::new("t", field::VAR_STRING)],
                    rows: vec![vec![Some(b"ok".to_vec())], vec![Some(vec![0xC3, 0x28])]],
                },
                "SELECT nan" => Reply::rows(&[Col::new("n", field::LONG)], &[&[Some("1")], &[Some("1.5")]]),
                _ => answer(q),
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
    let source_m = format!(
        "MySQL.Database(\"{}\", \"shop\", [Query=\"SELECT g139\"])",
        srv.server()
    );
    let direct = load_m_with(&format!("let t = {source_m} in t"), &opts).unwrap();
    let general = load_m_with(&format!("let t = {source_m} in Table.Buffer(t)"), &opts).unwrap();
    assert_eq!(direct.row_count(), bicraft_data::connect::CHUNK_ROWS + 7);
    assert_eq!(show(&direct), show(&general));
    // the values arrive by column, packed where they load straight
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
    source(&srv, Some("SELECT g139"))
        .fetch_columns(&RemoteQuery::default(), 1 << 20, &mut out)
        .unwrap();
    assert_eq!(sizes, [bicraft_data::connect::CHUNK_ROWS, 7]);
    // all but the TIME (the general path)
    assert_eq!(
        packed,
        [true, true, true, true, true, true, true, true, true, true, false]
    );
    // hostile answers: the same error as when the rows are handed over
    for (query, cap) in [
        ("SELECT huge", 10),
        ("SELECT order", 10),
        ("SELECT wide", 10),
        ("SELECT extra", 10),
        ("SELECT utf8", 10),
        ("SELECT nan", 10),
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

/// A `UNION ALL` of `TINYINT(1)` columns has the width 4 in the servers' answers: its columns are
/// read as `logical` all the same, those of `Table.Combine`; a `TINYINT` stays a number.
#[test]
fn a_unions_logical_columns_stay_logical() {
    let columns = || {
        vec![
            Col::new("flag", field::TINY).length(1),
            Col::new("tiny", field::TINY).length(4),
        ]
    };
    let answer = move |q: &str| {
        if q.contains(" UNION ALL ") {
            let columns = columns().into_iter().map(|c| c.length(4)).collect::<Vec<_>>();
            Reply::rows(&columns, &[&[Some("1"), Some("1")], &[None, Some("5")]])
        } else if q == sql::columns(ORDERS) {
            Reply::rows(&columns(), &[])
        } else {
            answer(q)
        }
    };
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
    let t = load(&srv, ",\n    T = Table.Combine({shop_orders, shop_orders}) in T").unwrap();
    assert_eq!(col(&t, "flag"), [CellValue::Bool(true), CellValue::Null]);
    assert_eq!(col(&t, "tiny"), [CellValue::Int(1), CellValue::Int(5)]);
    // by column, as a model load reads it, and row by row, as a later step does
    let t = load(
        &srv,
        ",\n    T = Table.Combine({shop_orders, shop_orders}), N = Table.AddColumn(T, \"n\", each [flag]) in N",
    )
    .unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Bool(true), CellValue::Null]);
}

/// Against a real MySQL, only when `BICRAFT_MYSQL_TEST_SERVER` (host or host:port) and
/// `BICRAFT_MYSQL_USER` / `BICRAFT_MYSQL_PASSWORD` are set; optionally
/// `BICRAFT_MYSQL_TEST_DATABASE` (default `bicraft_test`, which must exist) and the settings of
/// [`Settings::from_env`] (`BICRAFT_MYSQL_TRUST_SERVER_CERTIFICATE=1` for a self-signed
/// certificate, `BICRAFT_MYSQL_ENCRYPT=0` for a server without TLS). It creates the table
/// `bicraft_live_types` in that database and drops it at the end: point it at a test database.
#[test]
fn real_server_opt_in() {
    let Ok(server) = std::env::var("BICRAFT_MYSQL_TEST_SERVER") else {
        eprintln!("note: BICRAFT_MYSQL_TEST_SERVER is unset; the real MySQL test is skipped");
        return;
    };
    let (Ok(user), Ok(password)) = (
        std::env::var(bicraft_mysql::USER_ENV),
        std::env::var(bicraft_mysql::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_MYSQL_USER / _PASSWORD are unset; the real MySQL test is skipped");
        return;
    };
    let db = std::env::var("BICRAFT_MYSQL_TEST_DATABASE").unwrap_or_else(|_| "bicraft_test".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let open = |query: Option<&str>| {
        let mut args = vec![Arg::Text(server.clone()), Arg::Text(db.clone())];
        if let Some(q) = query {
            args.push(Arg::Record(vec![("Query".into(), Arg::Text(q.into()))]));
        }
        c.open("MySQL.Database", &args).unwrap()
    };
    // a table of every type, created by a native query (several statements)
    let setup = "DROP TABLE IF EXISTS bicraft_live_types; \
        CREATE TABLE bicraft_live_types (i INT, ti TINYINT, tb TINYINT(1), su SMALLINT UNSIGNED, \
        mi MEDIUMINT, iu INT UNSIGNED, b BIGINT, bu BIGINT UNSIGNED, d DECIMAL(30,4), f FLOAT, \
        db DOUBLE, dt DATE, ts DATETIME(3), tz TIMESTAMP(6) NULL, tm TIME, y YEAR, \
        c CHAR(3), v VARCHAR(10), tx TEXT, bn VARBINARY(4), bl BLOB, b1 BIT(1), b12 BIT(12), \
        j JSON, e ENUM('small','big'), st SET('a','b'), z INT) DEFAULT CHARSET = utf8mb4; \
        INSERT INTO bicraft_live_types VALUES (2, -7, 1, 65535, -8388608, 4294967295, \
        3000000000, 18446744073709551615, 12.3400, 0.5, 0.25, '2026-12-02', \
        '2026-12-02 10:20:30.123', '2026-12-02 10:20:30.5', '10:20:30', 2026, 'c', 'é', 'long', \
        X'00FF', X'0102', b'1', b'000100000010', '{\"a\": 1}', 'big', 'a,b', NULL); \
        SELECT 1 AS ok";
    open(Some(setup)).fetch(&RemoteQuery::default(), 1).unwrap();
    let mut nav = open(None);
    let table = RemoteQuery {
        table: vec![format!("{db}.bicraft_live_types")],
        ..RemoteQuery::default()
    };
    let r = nav.fetch(&table, 10).unwrap();
    eprintln!(
        "columns: {:?}",
        r.columns.iter().map(|c| (&c.name, c.ty)).collect::<Vec<_>>()
    );
    eprintln!("row: {:?}", r.rows[0]);
    use bicraft_data::connect::RemoteType as T;
    let want = [
        T::Int32,
        T::Int8,
        T::Logical,
        T::Int32,
        T::Int32,
        T::Int64,
        T::Int64,
        T::Decimal,
        T::Decimal,
        T::Single,
        T::Double,
        T::Date,
        T::DateTime,
        T::DateTime,
        T::Time,
        T::Int16,
        T::Text,
        T::Text,
        T::Text,
        T::Binary,
        T::Binary,
        T::Logical,
        T::Int64,
        T::Text,
        T::Text,
        T::Text,
        T::Int32,
    ];
    let got: Vec<T> = r.columns.iter().map(|c| c.ty).collect();
    assert_eq!(got, want);
    let row = &r.rows[0];
    assert_eq!(row[7], RemoteValue::Decimal("18446744073709551615".into()));
    assert_eq!(row[8], RemoteValue::Decimal("12.3400".into()));
    assert_eq!(row[17], RemoteValue::Text("é".into()));
    assert_eq!(row[19], RemoteValue::Binary(vec![0, 0xFF]));
    assert_eq!(row[22], RemoteValue::Int(258));
    assert_eq!(row[26], RemoteValue::Null);
    // folded steps through the evaluator
    let m = format!(
        "let S = MySQL.Database(\"{server}\", \"{db}\"), T = S{{[Schema=\"{db}\",Item=\"bicraft_live_types\"]}}[Data], \
         F = Table.SelectRows(T, each [i] = 2 and [dt] >= #date(2026, 1, 1) and [v] = \"é\"), \
         G = Table.Group(F, {{\"y\"}}, {{{{\"n\", each Table.RowCount(_), Int64.Type}}, {{\"s\", each List.Sum([b]), Int64.Type}}}}) in G"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "s"), [CellValue::Int(3_000_000_000)]);
    let native = nav
        .native(&RemoteQuery {
            columns: Some(vec!["i".into()]),
            limit: Some(1),
            ..table.clone()
        })
        .unwrap();
    eprintln!("native: {native:?}");
    open(Some("DROP TABLE bicraft_live_types; SELECT 1 AS ok"))
        .fetch(&RemoteQuery::default(), 1)
        .unwrap();
}

/// An ODBC connection string naming MySQL Connector/ODBC's driver runs through the connector: `Odbc.DataSource`
/// is the database's navigation table, navigated and folded as `MySQL.Database`'s, and `Odbc.Query` runs
/// the statement as `Value.NativeQuery` would.
#[test]
fn odbc_connection_strings_of_mysql_connector_odbc_run_through_the_connector() {
    let srv = start(Method::CachingFast, true);
    let c = connector(USER, PASSWORD);
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!(
        "Driver={{MySQL ODBC 26.10 Driver}};SERVER={host};Port={port};Database=shop;SSLMode=REQUIRED;Description=x"
    );
    let m = format!("Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})");
    let t = load_m_with(&m, &options(&c)).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Name", "Schema", "Item", "Kind"]);
    assert_eq!(col(&t, "Name")[0], CellValue::Text("shop.orders".into()));
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    \
         T = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data],\n    \
         Rows = Table.SelectRows(T, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [id] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"id\", Order.Ascending}}}}),\n    \
         Resorted = Table.Sort(Sorted, {{\"qty\", Order.Descending}}),\n    \
         Top = Table.FirstN(Resorted, 2)\nin\n    Top"
    );
    let t = load_m_with(&m, &options(&c)).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
    let q = NATIVE;
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{q}\")"), &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    let native = load_m_with(
        &format!("Value.NativeQuery(MySQL.Database(\"{server}\", \"shop\"), \"{q}\")"),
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

/// An ODBC connection string naming MariaDB Connector/ODBC's driver runs through the MariaDB
/// connector: `Odbc.DataSource` is `MariaDB.Contents(server, database)`'s navigation table, its
/// tables found by `Name` and `Kind` and folded, and `Odbc.Query` runs the statement as
/// `Value.NativeQuery` would; a password in the string is refused, never shown.
#[test]
fn odbc_connection_strings_of_mariadb_connector_odbc_run_through_the_connector() {
    let shop_only = |q: &str| {
        if q != sql::OBJECTS_ONE {
            return answer(q);
        }
        let c = |n: &str| Col::new(n, field::VAR_STRING);
        Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
            &[
                &[Some("shop"), Some("orders"), Some("BASE TABLE")],
                &[Some("shop"), Some("recent"), Some("VIEW")],
            ],
        )
    };
    let srv = fake::start(Script {
        method: Method::Native,
        mariadb: true,
        ..Script::new(USER, PASSWORD, Arc::new(shop_only))
    })
    .unwrap();
    let (u, p) = (USER.to_string(), PASSWORD.to_string());
    let c = Arc::new(MySqlConnector::mariadb(
        Arc::new(move |_: &str| {
            Ok(Credential {
                user: u.clone(),
                password: Password::new(&p),
            })
        }),
        trusted(),
    ));
    let o = options(&c);
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("Driver={{MariaDB ODBC 3.1 Driver}};SERVER={host};Port={port};DB=shop;ForceTLS=1");
    let text = |s: &str| CellValue::Text(s.into());
    let t = load_m_with(
        &format!("Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})"),
        &o,
    )
    .unwrap();
    assert_eq!(col(&t, "Name"), [text("orders"), text("recent")]);
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    orders = Source{{[Name=\"orders\",Kind=\"Table\"]}}[Data],\n    \
         Rows = Table.SelectRows(orders, each [qty] >= 2 and [day] >= #date(2026, 1, 1) and [id] <> 5),\n    \
         Cols = Table.SelectColumns(Rows, {{\"id\", \"qty\"}}),\n    \
         Sorted = Table.Sort(Cols, {{{{\"qty\", Order.Descending}}, {{\"id\", Order.Ascending}}}}),\n    \
         Top = Table.FirstN(Sorted, 2)\nin\n    Top"
    );
    let t = load_m_with(&m, &o).unwrap();
    assert_eq!(col(&t, "id"), [CellValue::Int(1)]);
    assert_eq!(srv.seen().queries.last().unwrap(), FOLDED);
    let t = load_m_with(&format!("Odbc.Query(\"{cs}\", \"{NATIVE}\")"), &o).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(42)]);
    // no database to run a statement in; a password in the string, refused and never shown
    let bare = format!("Driver={{MariaDB ODBC 3.1 Driver}};SERVER={host};Port={port}");
    let e = load_m_with(&format!("Odbc.Query(\"{bare}\", \"{NATIVE}\")"), &o).unwrap_err();
    assert!(e.to_string().contains("names no database"), "{e}");
    let e = load_m_with(&format!("Odbc.DataSource(\"{cs};PWD=Hunter2\")"), &o).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
}

/// G482: random queries over difficult tables give, folded, what they give over the rows imported,
/// on the server and database of [`real_server_opt_in`] (MySQL or MariaDB), where it makes and
/// drops the tables `bicraft_fold_a`, `_b` and `_c`.
#[test]
fn folded_queries_of_a_real_server_are_those_of_its_rows_imported() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_MYSQL_TEST_SERVER"),
        var(bicraft_mysql::USER_ENV),
        var(bicraft_mysql::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_MYSQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_MYSQL_TEST_DATABASE").unwrap_or_else(|| "bicraft_test".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let ask = |statement: &str| {
        let query = Arg::Text(statement.to_string());
        let args = [
            Arg::Text(server.clone()),
            Arg::Text(db.clone()),
            Arg::Record(vec![("Query".into(), query)]),
        ];
        let mut source = c.open("MySQL.Database", &args).unwrap();
        match source.fetch(&RemoteQuery::default(), 1) {
            Ok(rows) => rows.rows,
            Err(e) => panic!("{statement}: {}", e.message),
        }
    };
    let version = format!("{:?}", ask("SELECT VERSION() AS v"));
    folding::check(&folding::Server {
        dialect: if version.contains("MariaDB") {
            folding::Dialect::MariaDb
        } else {
            folding::Dialect::MySql
        },
        options: options(&c),
        source: format!("MySQL.Database(\"{server}\", \"{db}\")"),
        table: &|t| format!("Source{{[Schema=\"{db}\",Item=\"{t}\"]}}[Data]"),
        name: &|t| format!("`{db}`.`{t}`"),
        run: &|statement| drop(ask(&format!("{statement}; SELECT 1 AS ok"))),
    });
}

/// G612, G482: a zero date, or one whose month or day is zero, null for M, counts, groups, compares and sorts as a null
/// where a real server holds one.
#[test]
fn zero_dates_of_a_real_server_are_nulls() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_MYSQL_TEST_SERVER"),
        var(bicraft_mysql::USER_ENV),
        var(bicraft_mysql::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_MYSQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_MYSQL_TEST_DATABASE").unwrap_or_else(|| "bicraft_test".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let setup = "SET SESSION sql_mode = ''; DROP TABLE IF EXISTS bicraft_zero_dates; \
        CREATE TABLE bicraft_zero_dates (id INT, g INT, d DATE, t DATETIME, s TIMESTAMP NULL); \
        INSERT INTO bicraft_zero_dates VALUES (1, 1, 0, 0, 0), (2, 1, '2026-01-05', '2026-01-05 10:00:00', \
        '2026-01-05 10:00:00'), (3, 2, 0, 0, 0), (4, 2, NULL, NULL, NULL), (5, 3, '1999-12-31', \
        '1999-12-31 00:00:00', '1999-12-31 00:00:00'), (6, 3, '2020-00-10', '2020-00-10 08:00:00', NULL), \
        (7, 1, '2035-05-00', '2035-05-00 00:00:00', NULL), (8, 4, '2035-00-00', '2035-00-00 00:00:00', NULL); \
        SELECT 1 AS ok";
    let args = |query: &str| {
        let query = Arg::Record(vec![("Query".into(), Arg::Text(query.into()))]);
        [Arg::Text(server.clone()), Arg::Text(db.clone()), query]
    };
    let ask = |query: &str| {
        let mut source = c.open("MySQL.Database", &args(query)).unwrap();
        source.fetch(&RemoteQuery::default(), 10).unwrap()
    };
    ask(setup);
    let mut wrong = Vec::new();
    for column in ["d", "t", "s"] {
        for step in [
            "Table.Group(T, {\"g\"}, {{\"lo\", each List.Min([$])}, {\"hi\", each List.Max([$])}, {\"n\", each List.NonNullCount([$])}})",
            "Table.Group(T, {\"$\"}, {{\"n\", each Table.RowCount(_)}})",
            "Table.SelectRows(T, each [$] = null)",
            "Table.SelectRows(T, each [$] <> null)",
            "Table.SelectRows(T, each [d] < #date(2020, 1, 1))",
            "Table.SelectRows(T, each [d] <> #date(1999, 12, 31))",
            "Table.SelectRows(T, each [d] > #date(2020, 1, 1))",
            "Table.SelectRows(T, each [d] >= #date(1999, 12, 31) and [g] < 9)",
            "Table.SelectColumns(Table.FirstN(Table.Sort(T, {{\"$\", Order.Ascending}}), 6), {\"$\"})",
            "Table.SelectColumns(Table.FirstN(Table.Sort(T, {{\"$\", Order.Descending}}), 3), {\"$\"})",
        ] {
            let of = |rows: &str| {
                let m = format!(
                    "let S = MySQL.Database(\"{server}\", \"{db}\"), \
                     T = {rows}(S{{[Schema=\"{db}\",Item=\"bicraft_zero_dates\"]}}[Data]), R = {} in R",
                    step.replace('$', column)
                );
                let t = load_m_with(&m, &options(&c)).map_err(|e| e.to_string())?;
                let mut rows: Vec<String> = (0..t.row_count())
                    .map(|r| {
                        let cells = t.columns().iter().map(|c| format!("{:?}", c.values[r]));
                        cells.collect::<Vec<_>>().join(" ")
                    })
                    .collect();
                rows.sort();
                Ok::<_, String>(rows)
            };
            let (folded, imported) = (of(""), of("Table.Buffer"));
            if folded != imported {
                wrong.push(format!(
                    "{column} {step}\n  folded   {folded:?}\n  imported {imported:?}"
                ));
            }
        }
    }
    ask("DROP TABLE bicraft_zero_dates; SELECT 1 AS ok");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
        method: Method::CachingFast,
        tls: true,
        ..Script::new(USER, PASSWORD, Arc::new(slow))
    })
    .unwrap();
    let stops = || {
        srv.seen()
            .queries
            .iter()
            .filter(|q| q.starts_with("KILL CONNECTION "))
            .count()
    };
    let _watch = bicraft_env::deadline::stop_with(vec![Arc::clone(&left)]);
    load(&srv, "\nin\n    shop_orders").unwrap();
    assert_eq!(stops(), 0);
    let began = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            left.store(true, Ordering::Relaxed);
        });
        let steps = ",\n    F = Table.SelectRows(shop_orders, each [qty] = 987)\nin\n    F";
        let e = load(&srv, steps).unwrap_err();
        assert!(!e.to_string().contains(PASSWORD), "{e}");
    });
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "waited for the answer: {:?} {:?}",
        began.elapsed(),
        srv.seen().queries
    );
    assert_eq!(stops(), 1, "{:?}", srv.seen());
}

/// Statements of a real server ([`real_server_opt_in`]) stopped at moments all along them, silent or sending rows: each
/// ends at once, the server runs none of them any more, and the next statement of the same connector is answered.
#[test]
fn a_statement_of_a_real_server_stops_at_any_moment() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_MYSQL_TEST_SERVER"),
        var(bicraft_mysql::USER_ENV),
        var(bicraft_mysql::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_MYSQL_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let db = var("BICRAFT_MYSQL_TEST_DATABASE").unwrap_or_else(|| "bicraft_test".into());
    let c = connector_with(&user, &password, Settings::from_env().unwrap());
    let ask = |sql: &str, most: usize| {
        let query = Arg::Record(vec![("Query".into(), Arg::Text(sql.into()))]);
        let args = [Arg::Text(server.clone()), Arg::Text(db.clone()), query];
        let mut source = c.open("MySQL.Database", &args)?;
        source.fetch(&RemoteQuery::default(), most)
    };
    let running = "SELECT COUNT(*) AS n FROM information_schema.PROCESSLIST \
                   WHERE INFO LIKE '%bicraft_stop%' AND ID <> CONNECTION_ID()";
    let ten = "(SELECT 1 AS i UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 \
               UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9 UNION ALL SELECT 10)";
    let many = (0..9)
        .map(|i| format!("{ten} t{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    for sql in [
        // (it computes: MariaDB sees by itself that the caller of a `SLEEP` has left)
        "SELECT 'bicraft_stop' AS t, BENCHMARK(4000000000, MD5('x')) AS s".to_string(),
        format!("SELECT 'bicraft_stop' AS t, t0.i, t1.i AS j FROM {many}"),
    ] {
        for after in (0..24).map(|i| Duration::from_millis(i * i / 2)) {
            let (r, on) = cancelled_after(after, || ask(&sql, usize::MAX));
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

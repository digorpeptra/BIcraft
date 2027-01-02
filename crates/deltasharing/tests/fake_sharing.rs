//! `DeltaSharing.Contents` against the scripted fake sharing server of `src/fake.rs`: the
//! navigation of shares, schemas and tables (paged), a table read across several Parquet files
//! written by `bicraft-parquet`'s writer, the row limit (`rowLimitHint`, sent as `limitHint`),
//! partition columns, the token sent to the server and never to a pre-signed URL, a wrong token
//! refused and never shown, and the refusals and bounds (the Delta response format, a type BIcraft
//! does not read, an answer that never ends, a repeated page token, an answer that is not JSON).

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteType, RemoteValue, Source,
};
use bicraft_deltasharing::fake::{self, FakeServer, File, Hostile, Script, Table};
use bicraft_deltasharing::{DeltaSharingConnector, Settings, Token};
use bicraft_parquet::write;

// the fake server's token only
const TOKEN: &str = "fake-delta-sharing-token-0001";

fn connector(token: &str, settings: Settings) -> DeltaSharingConnector {
    let t = token.to_string();
    DeltaSharingConnector::new(
        Arc::new(move |_: &str| Token::new(&t).ok_or_else(|| "no token".to_string())),
        settings,
    )
}

fn settings() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn open(c: &DeltaSharingConnector, srv: &FakeServer, row_limit: Option<f64>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text(srv.endpoint())];
    if let Some(n) = row_limit {
        args.push(Arg::Record(vec![("rowLimitHint".into(), Arg::Number(n))]));
    }
    c.open(bicraft_deltasharing::FUNCTION, &args).unwrap()
}

fn path(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| s.to_string()).collect()
}

fn fetch(src: &mut dyn Source, p: &[&str], limit: Option<u64>) -> Result<RemoteRows, ConnectError> {
    src.fetch(
        &RemoteQuery {
            table: path(p),
            limit,
            ..RemoteQuery::default()
        },
        1_000_000,
    )
}

/// A file of `id` (long) and `name` (string) rows.
fn orders_file(name: &str, ids: &[i64]) -> File {
    let names: Vec<String> = ids.iter().map(|i| format!("order {i}")).collect();
    let bytes = write::File::new()
        .column(write::Column::int64("id", ids.iter().map(|i| Some(*i)).collect()))
        .column(write::Column::text(
            "name",
            names.iter().map(|n| Some(n.as_str())).collect(),
        ))
        .column(write::Column::double(
            "amount",
            ids.iter().map(|i| Some(*i as f64 / 2.0)).collect(),
        ))
        .to_bytes();
    File::new(name, bytes)
}

fn orders() -> Table {
    Table::new(
        "sales",
        "eu",
        "orders",
        &[("id", "long"), ("name", "string"), ("amount", "double")],
    )
    .file(orders_file("part-0.parquet", &[1, 2]))
    .file(orders_file("part-1.parquet", &[3]))
    .file(orders_file("part-2.parquet", &[4, 5]))
}

fn script() -> Script {
    let mut sc = Script::new(
        TOKEN,
        vec![
            orders(),
            Table::new("sales", "eu", "returns", &[("id", "long")]),
            Table::new("sales", "us", "orders", &[("id", "long")]),
            Table::new("hr", "people", "staff", &[("id", "long")]),
        ],
    );
    sc.page_size = 1;
    sc
}

#[test]
fn navigation_lists_shares_schemas_and_tables_page_by_page() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings());
    let mut src = open(&c, &srv, None);
    let names = |e: Vec<bicraft_data::connect::NavEntry>| -> Vec<(String, String, bool)> {
        e.into_iter().map(|e| (e.name, e.kind, e.leaf)).collect()
    };
    assert_eq!(
        names(src.list(&[]).unwrap()),
        [
            ("sales".into(), "Share".into(), false),
            ("hr".into(), "Share".into(), false)
        ]
    );
    let schemas = names(src.list(&path(&["sales"])).unwrap());
    assert_eq!(
        schemas.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
        ["eu", "us"]
    );
    assert!(schemas.iter().all(|s| s.1 == "Schema" && !s.2));
    let tables = names(src.list(&path(&["sales", "eu"])).unwrap());
    assert_eq!(
        tables,
        [
            ("orders".into(), "Table".into(), true),
            ("returns".into(), "Table".into(), true)
        ]
    );
    assert!(src.list(&path(&["sales", "eu", "orders"])).is_err());
    let e = src.list(&path(&["nope"])).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    let seen = srv.seen().requests;
    assert!(seen.iter().all(|r| r.authorized), "{seen:?}");
    // one item per page: the second page was asked by its token
    assert!(
        seen.iter()
            .any(|r| r.query.iter().any(|(k, v)| k == "pageToken" && v == "p1"))
    );
    assert_eq!(
        src.lookup(&path(&["sales"]), "eu", Some("Schema"))
            .unwrap()
            .map(|e| e.kind),
        Some("Schema".to_string())
    );
}

#[test]
fn a_table_reads_every_file_without_sending_the_token_to_them() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings());
    let mut src = open(&c, &srv, None);
    let cols = src.columns(&path(&["sales", "eu", "orders"])).unwrap();
    let types: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert_eq!(types, [RemoteType::Int64, RemoteType::Text, RemoteType::Double]);
    let rows = fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap();
    let ids: Vec<RemoteValue> = rows.rows.iter().map(|r| r[0].clone()).collect();
    assert_eq!(ids, (1..=5).map(RemoteValue::Int).collect::<Vec<_>>());
    assert_eq!(rows.rows[2][1], RemoteValue::Text("order 3".into()));
    assert_eq!(rows.rows[4][2], RemoteValue::Double(2.5));
    let seen = srv.seen().requests;
    let files: Vec<_> = seen.iter().filter(|r| r.path.starts_with("/files/")).collect();
    assert_eq!(files.len(), 3, "{seen:?}");
    assert!(files.iter().all(|r| !r.bearer), "{files:?}");
    assert!(
        seen.iter()
            .filter(|r| !r.path.starts_with("/files/"))
            .all(|r| r.bearer && r.authorized)
    );
    // a column selection keeps its order
    let picked = src
        .fetch(
            &RemoteQuery {
                table: path(&["sales", "eu", "orders"]),
                columns: Some(vec!["amount".into(), "id".into()]),
                ..RemoteQuery::default()
            },
            100,
        )
        .unwrap();
    assert_eq!(picked.rows[0], [RemoteValue::Double(0.5), RemoteValue::Int(1)]);
    // the evaluator's row cap is an error, not a silent cut
    let e = src
        .fetch(
            &RemoteQuery {
                table: path(&["sales", "eu", "orders"]),
                ..RemoteQuery::default()
            },
            4,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
}

#[test]
fn the_row_limit_is_sent_as_limit_hint_and_stops_the_files() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings());
    let mut src = open(&c, &srv, Some(2.0));
    let rows = fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap();
    assert_eq!(rows.rows.len(), 2);
    let seen = srv.seen().requests;
    let query = seen.iter().find(|r| r.method == "POST").unwrap();
    assert!(query.path.ends_with("/orders/query"), "{query:?}");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&query.body).unwrap()["limitHint"],
        2
    );
    // the first file holds the two rows: the others are never fetched
    assert_eq!(seen.iter().filter(|r| r.path.starts_with("/files/")).count(), 1);

    // Table.FirstN below the row limit asks for fewer rows
    let srv = fake::start(script()).unwrap();
    let mut src = open(&c, &srv, None);
    let rows = fetch(src.as_mut(), &["sales", "eu", "orders"], Some(3)).unwrap();
    assert_eq!(rows.rows.len(), 3);
    let body = srv
        .seen()
        .requests
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap()
        .body;
    assert!(body.contains("\"limitHint\":3"), "{body}");
    // without rowLimitHint, Learn's default Row Limit is the hint
    let srv = fake::start(script()).unwrap();
    let mut src = open(&c, &srv, None);
    fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap();
    let body = srv
        .seen()
        .requests
        .into_iter()
        .find(|r| r.method == "POST")
        .unwrap()
        .body;
    assert!(body.contains("\"limitHint\":1000000"), "{body}");
}

/// The call's row limit cuts a table: it is told, unless the query asked for no more rows.
#[test]
fn a_table_past_the_row_limit_says_so() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings());
    let orders = ["sales", "eu", "orders"];
    let mut src = open(&c, &srv, Some(2.0));
    fetch(src.as_mut(), &orders, None).unwrap();
    let said = src.cut().concat();
    assert!(said.contains("2 rows") && said.contains("rowLimitHint"), "{said}");
    fetch(src.as_mut(), &orders, Some(1)).unwrap();
    assert!(src.cut().is_empty());
    let mut src = open(&c, &srv, None);
    fetch(src.as_mut(), &orders, None).unwrap();
    assert!(src.cut().is_empty());
}

#[test]
fn partition_columns_take_each_files_values() {
    let file = |name: &str, n: &[i64]| {
        File::new(
            name,
            write::File::new()
                .column(write::Column::int64("n", n.iter().map(|v| Some(*v)).collect()))
                .column(
                    write::Column::int32("day", n.iter().map(|v| Some(*v as i32)).collect())
                        .logical(write::Logical::Date),
                )
                .to_bytes(),
        )
    };
    let t = Table::new(
        "sales",
        "eu",
        "by_region",
        &[
            ("n", "long"),
            ("region", "string"),
            ("day", "date"),
            ("year", "integer"),
        ],
    )
    .partitioned_by("region")
    .partitioned_by("year")
    .file(
        file("a.parquet", &[1, 2])
            .partition("region", Some("north"))
            .partition("year", Some("2026")),
    )
    .file(
        file("b.parquet", &[3])
            .partition("region", Some(""))
            .partition("year", None),
    );
    let srv = fake::start(Script::new(TOKEN, vec![t])).unwrap();
    let c = connector(TOKEN, settings());
    let mut src = open(&c, &srv, None);
    let rows = fetch(src.as_mut(), &["sales", "eu", "by_region"], None).unwrap();
    assert_eq!(
        rows.rows,
        [
            vec![
                RemoteValue::Int(1),
                RemoteValue::Text("north".into()),
                RemoteValue::Date {
                    year: 1970,
                    month: 1,
                    day: 2
                },
                RemoteValue::Int(2026)
            ],
            vec![
                RemoteValue::Int(2),
                RemoteValue::Text("north".into()),
                RemoteValue::Date {
                    year: 1970,
                    month: 1,
                    day: 3
                },
                RemoteValue::Int(2026)
            ],
            vec![
                RemoteValue::Int(3),
                RemoteValue::Null,
                RemoteValue::Date {
                    year: 1970,
                    month: 1,
                    day: 4
                },
                RemoteValue::Null
            ],
        ]
    );
    // a partition value that is not of its column's type is a source error naming the column
    let bad = Table::new("s", "c", "t", &[("n", "long"), ("year", "integer")])
        .partitioned_by("year")
        .file(file("a.parquet", &[1]).partition("year", Some("twenty")));
    let srv = fake::start(Script::new(TOKEN, vec![bad])).unwrap();
    let mut src = open(&c, &srv, None);
    let e = fetch(src.as_mut(), &["s", "c", "t"], None).unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::DataSource && e.message.contains("`year`"),
        "{e:?}"
    );
}

#[test]
fn a_wrong_token_is_refused_and_never_shown() {
    const WRONG: &str = "wrong-delta-sharing-token-9";
    let srv = fake::start(script()).unwrap();
    let c = connector(WRONG, settings());
    let mut src = open(&c, &srv, None);
    let e = src.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(
        e.message.contains("HTTP 401") && e.message.contains("source.credentials"),
        "{e}"
    );
    // the server repeats the token it was given: the error masks it
    assert!(!e.message.contains(WRONG), "{e}");
    assert!(!format!("{c:?}").contains(WRONG));
    let e = fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap_err();
    assert!(!e.message.contains(WRONG), "{e}");
    assert!(srv.seen().requests.iter().all(|r| !r.authorized));
    // no token at all: refused before any request
    let none = DeltaSharingConnector::new(
        Arc::new(|_: &str| Err("no token for this server".to_string())),
        settings(),
    );
    let srv = fake::start(script()).unwrap();
    let e = open(&none, &srv, None).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(srv.seen().requests.is_empty());
}

#[test]
fn refusals_by_name() {
    // the Delta response format (deletion vectors, column mapping)
    let mut sc = script();
    sc.hostile = Some(Hostile::DeltaFormat);
    let srv = fake::start(sc).unwrap();
    let c = connector(TOKEN, settings());
    let mut src = open(&c, &srv, None);
    let e = fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::Unsupported && e.message.contains("Delta response format"),
        "{e:?}"
    );
    // a Delta type BIcraft does not read, named with its column
    let mut t = Table::new("s", "c", "t", &[("id", "long")]);
    t.schema_string = r#"{"type":"struct","fields":[{"name":"id","type":"long","nullable":true,"metadata":{}},{"name":"tags","type":{"type":"array","elementType":"string","containsNull":true},"nullable":true,"metadata":{}}]}"#.into();
    let srv = fake::start(Script::new(TOKEN, vec![t])).unwrap();
    let mut src = open(&c, &srv, None);
    let e = src.columns(&path(&["s", "c", "t"])).unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::Unsupported
            && e.message.contains("`tags`")
            && e.message.contains("`array`"),
        "{e:?}"
    );
    // plain HTTP unless allowed; options Learn does not document
    let https = connector(TOKEN, Settings::default());
    assert!(
        https
            .open(bicraft_deltasharing::FUNCTION, &[Arg::Text(srv.endpoint())])
            .is_err()
    );
    for opt in ["predicateHints", "startingVersion", "version"] {
        let e = c
            .open(
                bicraft_deltasharing::FUNCTION,
                &[
                    Arg::Text(srv.endpoint()),
                    Arg::Record(vec![(opt.into(), Arg::Number(1.0))]),
                ],
            )
            .err()
            .unwrap();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{opt}");
    }
}

#[test]
fn hostile_answers_are_bounded() {
    let c = connector(
        TOKEN,
        Settings {
            max_answer_bytes: 64 << 10,
            max_pages: 20,
            ..settings()
        },
    );
    for (h, kind) in [
        (Hostile::Endless, ConnectErrorKind::Limit),
        (Hostile::SameToken, ConnectErrorKind::Network),
        (Hostile::Garbage, ConnectErrorKind::Network),
    ] {
        let mut sc = script();
        sc.hostile = Some(h);
        let srv = fake::start(sc).unwrap();
        let mut src = open(&c, &srv, None);
        let e = if h == Hostile::Endless {
            fetch(src.as_mut(), &["sales", "eu", "orders"], None).unwrap_err()
        } else {
            src.list(&[]).unwrap_err()
        };
        assert_eq!(e.kind, kind, "{h:?}: {e}");
    }
}

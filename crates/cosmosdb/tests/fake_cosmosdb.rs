//! The Azure Cosmos DB connector against the scripted fake server: the master-key token, the
//! databases, collections and documents tables, paging by continuation, typed documents, errors,
//! and the bounds that stop hostile answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bicraft_cosmosdb::fake::{self, FakeServer, Hostile, Script};
use bicraft_cosmosdb::{AccountKey, CosmosDbConnector, Settings};
use bicraft_data::connect::{
    Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteType, RemoteValue,
};
use serde_json::json;

fn key_text() -> String {
    base64::engine::general_purpose::STANDARD
        .encode(b"a test key of the fake Cosmos DB account, not a secret")
}

fn script() -> Script {
    let orders = vec![
        json!({"id": "1", "customer": {"name": "Ann", "vip": true}, "lines": [{"sku": "A", "qty": 2}], "total": 12.5, "_rid": "x", "_ts": 1765000000}),
        json!({"id": "2", "customer": {"name": "Bo"}, "lines": [], "total": 7, "note": null}),
        json!({"id": "3", "total": 18446744073709551615u64}),
    ];
    let mut s = Script::new(
        &key_text(),
        vec![
            (
                "Sales EU".into(),
                vec![("Orders".into(), orders), ("Empty".into(), Vec::new())],
            ),
            ("HR".into(), Vec::new()),
        ],
    );
    s.page_size = 1;
    s
}

fn settings() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn connector(key: &str, settings: Settings) -> CosmosDbConnector {
    let k = AccountKey::new(key).unwrap();
    CosmosDbConnector::new(Arc::new(move |_: &str| Ok(k.clone())), settings)
}

fn fetch(c: &CosmosDbConnector, args: Vec<Arg>) -> Result<RemoteRows, bicraft_data::connect::ConnectError> {
    let mut s = c.open("DocumentDB.Contents", &args)?;
    assert!(s.root_is_table());
    s.fetch(&RemoteQuery::default(), 100_000)
}

fn text(v: &RemoteValue) -> &str {
    match v {
        RemoteValue::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

fn names(rows: &RemoteRows) -> Vec<&str> {
    rows.columns.iter().map(|c| c.name.as_str()).collect()
}

fn nested(v: &RemoteValue) -> RemoteRows {
    match v {
        RemoteValue::Rows(l) => l.0.rows(100_000).unwrap(),
        other => panic!("not a table: {other:?}"),
    }
}

fn t(s: &str) -> Arg {
    Arg::Text(s.into())
}

fn field<'a>(r: &'a RemoteValue, name: &str) -> &'a RemoteValue {
    match r {
        RemoteValue::Record(f) => &f.iter().find(|(n, _)| n == name).unwrap().1,
        other => panic!("not a record: {other:?}"),
    }
}

#[test]
fn navigates_databases_collections_and_documents() {
    let server: FakeServer = fake::start(script()).unwrap();
    let c = connector(&key_text(), settings());
    let dbs = fetch(&c, vec![t(&server.url())]).unwrap();
    assert_eq!(names(&dbs), ["id", "Collections"]);
    let ids: Vec<&str> = dbs.rows.iter().map(|r| text(&r[0])).collect();
    // two pages of one database each
    assert_eq!(ids, ["Sales EU", "HR"]);
    let colls = nested(&dbs.rows[0][1]);
    assert_eq!(names(&colls), ["db_id", "id", "Documents"]);
    assert_eq!(text(&colls.rows[1][0]), "Sales EU");
    assert_eq!(text(&colls.rows[1][1]), "Empty");
    let docs = nested(&colls.rows[0][2]);
    assert_eq!(names(&docs), ["Document"]);
    assert_eq!(docs.rows.len(), 3);
    let d = &docs.rows[0][0];
    assert_eq!(text(field(field(d, "customer"), "name")), "Ann");
    assert_eq!(*field(field(d, "customer"), "vip"), RemoteValue::Logical(true));
    assert_eq!(*field(d, "total"), RemoteValue::Double(12.5));
    assert_eq!(*field(d, "_ts"), RemoteValue::Int(1_765_000_000));
    match field(d, "lines") {
        RemoteValue::List(l) => assert_eq!(*field(&l[0], "qty"), RemoteValue::Int(2)),
        other => panic!("{other:?}"),
    }
    assert_eq!(*field(&docs.rows[1][0], "note"), RemoteValue::Null);
    // past 64 bits: a floating-point number
    assert!(matches!(field(&docs.rows[2][0], "total"), RemoteValue::Double(_)));
    assert!(nested(&colls.rows[1][2]).rows.is_empty());

    // the requests: the documents read by one query, followed across three pages
    let seen = server.seen();
    assert!(seen.requests.iter().all(|r| r.authorized));
    let queries: Vec<_> = seen
        .requests
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("Orders"))
        .collect();
    assert_eq!(queries.len(), 3);
    assert_eq!(queries[0].path, "/dbs/Sales EU/colls/Orders/docs");
    assert!(queries[0].body.contains("SELECT * FROM root"));
    assert_eq!(queries[0].continuation, None);
    assert_eq!(queries[2].continuation.as_deref(), Some("+RID:2"));
}

#[test]
fn database_and_collection_arguments() {
    let server = fake::start(script()).unwrap();
    let c = connector(&key_text(), settings());
    let colls = fetch(&c, vec![t(&server.url()), t("Sales EU")]).unwrap();
    assert_eq!(colls.rows.len(), 2);
    let docs = fetch(&c, vec![t(&server.url()), t("Sales EU"), t("Orders"), Arg::Null]).unwrap();
    assert_eq!(docs.rows.len(), 3);
    // the empty options record
    assert!(
        fetch(
            &c,
            vec![t(&server.url()), t("HR"), Arg::Null, Arg::Record(vec![])]
        )
        .unwrap()
        .rows
        .is_empty()
    );
    // a database or collection the account does not hold: a catchable source error
    let e = fetch(&c, vec![t(&server.url()), t("Nope")]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{}", e.message);
    let e = fetch(&c, vec![t(&server.url()), t("HR"), t("Nope")]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{}", e.message);
}

#[test]
fn a_wrong_key_is_a_credential_error_and_never_shown() {
    let server = fake::start(script()).unwrap();
    let wrong = base64::engine::general_purpose::STANDARD.encode(b"another key");
    let e = fetch(&connector(&wrong, settings()), vec![t(&server.url())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("401"), "{}", e.message);
    assert!(!e.message.contains(&wrong) && !e.message.contains(&key_text()));
    // no key at all
    let c = CosmosDbConnector::new(Arc::new(|_: &str| Err("no key".to_string())), settings());
    let e = fetch(&c, vec![t(&server.url())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(server.seen().requests.iter().all(|r| !r.authorized));
}

#[test]
fn refusals() {
    let c = connector(&key_text(), Settings::default());
    // plain HTTP while HTTPS is required, before any connection
    let e = fetch(&c, vec![t("http://127.0.0.1:9/")]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    for args in [
        vec![t("https://a.documents.azure.com/dbs/x")],
        vec![t("https://a.documents.azure.com"), Arg::Null, t("c")],
        vec![
            t("https://a.documents.azure.com"),
            t("d"),
            t("c"),
            Arg::Record(vec![("Query".into(), t("SELECT 1"))]),
        ],
    ] {
        let e = fetch(&c, args.clone()).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{args:?}");
    }
    // the v2 function's options: Learn's three, each checked
    let v2 = |o: Vec<(&str, Arg)>| {
        c.open(
            "CosmosDB.Contents",
            &[
                t("https://a.documents.azure.com"),
                Arg::Record(o.into_iter().map(|(n, v)| (n.to_string(), v)).collect()),
            ],
        )
        .map(|_| ())
    };
    assert!(
        v2(vec![
            ("NUMBER_OF_RETRIES", t("10")),
            ("ENABLE_AVERAGE_FUNCTION_PASSDOWN", t("0")),
            ("ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS", Arg::Number(1.0)),
        ])
        .is_ok()
    );
    for bad in [
        vec![("NUMBER_OF_RETRIES", t("-1"))],
        vec![("NUMBER_OF_RETRIES", t("2.5"))],
        vec![("NUMBER_OF_RETRIES", t("1000"))],
        vec![("ENABLE_AVERAGE_FUNCTION_PASSDOWN", t("yes"))],
        vec![("ENABLE_SORT_PASSDOWN_FOR_MULTIPLE_COLUMNS", Arg::Number(2.0))],
        vec![("Query", t("SELECT 1"))],
    ] {
        let e = v2(bad.clone()).map(|_| ()).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{bad:?}");
    }
    assert!(
        c.open(
            "CosmosDB.Contents",
            &[t("https://a.documents.azure.com"), Arg::Null, Arg::Null]
        )
        .is_err()
    );
}

/// The v2 connector's navigation table and container tables.
fn v2_open(c: &CosmosDbConnector, args: Vec<Arg>) -> Box<dyn bicraft_data::connect::Source> {
    let s = c.open("CosmosDB.Contents", &args).unwrap();
    assert!(!s.root_is_table());
    s
}

fn table(db: &str, coll: &str) -> Vec<String> {
    vec![db.to_string(), coll.to_string()]
}

#[test]
fn v2_lists_databases_and_containers_and_reads_documents_as_columns() {
    let server = fake::start(script()).unwrap();
    let c = connector(&key_text(), settings());
    let mut s = v2_open(&c, vec![t(&server.url())]);
    let dbs = s.list(&[]).unwrap();
    let shown: Vec<(&str, &str, bool)> = dbs
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
        .collect();
    assert_eq!(
        shown,
        [("Sales EU", "Database", false), ("HR", "Database", false)]
    );
    let colls = s.list(&["Sales EU".to_string()]).unwrap();
    let shown: Vec<(&str, &str, bool)> = colls
        .iter()
        .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
        .collect();
    assert_eq!(shown, [("Orders", "Table", true), ("Empty", "Table", true)]);

    // the columns: the scalar properties of the documents, in the order they first appear;
    // `customer` (an object) and `lines` (an array) are left out
    let cols = s.columns(&table("Sales EU", "Orders")).unwrap();
    let shown: Vec<(&str, RemoteType)> = cols.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        shown,
        [
            ("id", RemoteType::Text),
            ("total", RemoteType::Double),
            ("_rid", RemoteType::Text),
            ("_ts", RemoteType::Int64),
            ("note", RemoteType::Any),
        ]
    );
    let rows = s
        .fetch(
            &RemoteQuery {
                table: table("Sales EU", "Orders"),
                ..RemoteQuery::default()
            },
            1000,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 3);
    assert_eq!(rows.rows[0][1], RemoteValue::Double(12.5));
    assert_eq!(rows.rows[1][2], RemoteValue::Null);

    // a selection, a null test and a row limit run on the rows read
    let q = RemoteQuery {
        table: table("Sales EU", "Orders"),
        columns: Some(vec!["total".into(), "id".into()]),
        filter: vec![bicraft_data::connect::Pred::IsNull("_rid".into())],
        limit: Some(1),
        ..RemoteQuery::default()
    };
    let r = s.fetch(&q, 1000).unwrap();
    assert_eq!(names(&r), ["total", "id"]);
    assert_eq!(
        r.rows,
        [vec![RemoteValue::Double(7.0), RemoteValue::Text("2".into())]]
    );
    assert!(server.seen().requests.iter().all(|r| r.authorized));
}

#[test]
fn v2_reads_the_schema_from_the_first_thousand_documents_and_a_limit_from_the_first_pages() {
    let mut docs: Vec<serde_json::Value> = (0..1500).map(|i| json!({"id": i.to_string(), "n": i})).collect();
    // a property only past the sample is not a column
    docs[1200] = json!({"id": "late", "n": 1, "late": true});
    let mut s = Script::new(&key_text(), vec![("Db".into(), vec![("Big".into(), docs)])]);
    s.page_size = 500;
    let server = fake::start(s).unwrap();
    let c = connector(&key_text(), settings());
    let mut src = v2_open(&c, vec![t(&server.url())]);
    let cols = src.columns(&table("Db", "Big")).unwrap();
    assert_eq!(
        names(&RemoteRows {
            columns: cols,
            rows: vec![]
        }),
        ["id", "n"]
    );
    // two pages of 500 make the sample: the third is not read
    assert_eq!(server.seen().requests.len(), 2);
    let q = RemoteQuery {
        table: table("Db", "Big"),
        limit: Some(10),
        ..RemoteQuery::default()
    };
    assert_eq!(src.fetch(&q, 100_000).unwrap().rows.len(), 10);
    assert_eq!(server.seen().requests.len(), 3);
    let all = RemoteQuery {
        table: table("Db", "Big"),
        ..RemoteQuery::default()
    };
    assert_eq!(src.fetch(&all, 100_000).unwrap().rows.len(), 1500);
    assert_eq!(src.fetch(&all, 1000).unwrap_err().kind, ConnectErrorKind::Limit);
}

#[test]
fn v2_number_of_retries_bounds_the_retries_of_408_412_and_429() {
    let st = Settings {
        retry: bicraft_data::retry::Retry {
            max_retries: 5,
            max_wait: Duration::from_secs(2),
            max_total: Duration::from_secs(5),
            first_backoff: Duration::from_millis(10),
        },
        ..settings()
    };
    let c = connector(&key_text(), st);
    let opts = |n: &str| Arg::Record(vec![("NUMBER_OF_RETRIES".into(), t(n))]);
    for status in [408, 412, 429] {
        let mut s = script();
        s.throttle = Some((usize::MAX, Some(1)));
        s.throttle_status = status;
        let server = fake::start(s).unwrap();
        let e = v2_open(&c, vec![t(&server.url()), opts("2")])
            .list(&[])
            .unwrap_err();
        assert!(
            e.message.contains(&status.to_string()) && e.message.contains("retried 2 times"),
            "{}",
            e.message
        );
        // the request and two retries
        assert_eq!(server.seen().requests.len(), 3, "{status}");
    }
    // NUMBER_OF_RETRIES = 0: no retry; without it, the settings' (here 5)
    let mut s = script();
    s.throttle = Some((usize::MAX, Some(1)));
    s.throttle_status = 408;
    let server = fake::start(s).unwrap();
    assert!(v2_open(&c, vec![t(&server.url()), opts("0")]).list(&[]).is_err());
    assert_eq!(server.seen().requests.len(), 1);
    assert!(v2_open(&c, vec![t(&server.url())]).list(&[]).is_err());
    assert_eq!(server.seen().requests.len(), 7);
    // the v1 function retries 429 only: a 408 is the error at once
    assert!(fetch(&c, vec![t(&server.url())]).is_err());
    assert_eq!(server.seen().requests.len(), 8);
}

#[test]
fn v2_a_wrong_key_is_a_credential_error_and_never_shown() {
    let server = fake::start(script()).unwrap();
    let wrong = base64::engine::general_purpose::STANDARD.encode(b"another key");
    let e = v2_open(&connector(&wrong, settings()), vec![t(&server.url())])
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(!e.message.contains(&wrong) && !e.message.contains(&key_text()));
}

#[test]
fn hostile_answers_are_bounded() {
    for (hostile, kind) in [
        (Hostile::Endless, ConnectErrorKind::Limit),
        (Hostile::HugeLength, ConnectErrorKind::Limit),
        (Hostile::SameContinuation, ConnectErrorKind::Network),
        (Hostile::Garbage, ConnectErrorKind::Network),
    ] {
        let mut s = script();
        s.hostile = Some(hostile);
        let server = fake::start(s).unwrap();
        let st = Settings {
            max_page_bytes: 1 << 20,
            ..settings()
        };
        let started = Instant::now();
        let e = fetch(&connector(&key_text(), st), vec![t(&server.url())]).unwrap_err();
        assert_eq!(e.kind, kind, "{hostile:?}: {}", e.message);
        assert!(started.elapsed() < Duration::from_secs(60), "{hostile:?}");
    }
    // the row cap and the page cap
    let server = fake::start(script()).unwrap();
    let c = connector(&key_text(), settings());
    let mut s = c
        .open(
            "DocumentDB.Contents",
            &[t(&server.url()), t("Sales EU"), t("Orders")],
        )
        .unwrap();
    let e = s.fetch(&RemoteQuery::default(), 2).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    let st = Settings {
        max_pages: 2,
        ..settings()
    };
    let e = fetch(
        &connector(&key_text(), st),
        vec![t(&server.url()), t("Sales EU"), t("Orders")],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
}

#[test]
fn throttled_requests_are_retried_within_bounds() {
    let retry = |max_retries: u32| bicraft_data::retry::Retry {
        max_retries,
        max_wait: Duration::from_secs(2),
        max_total: Duration::from_secs(5),
        first_backoff: Duration::from_millis(40),
    };
    let st = |max_retries: u32| Settings {
        retry: retry(max_retries),
        ..settings()
    };
    // two throttled answers naming their wait: waited at least that long, then the rows
    let mut s = script();
    s.throttle = Some((2, Some(500)));
    let server = fake::start(s).unwrap();
    let started = Instant::now();
    let dbs = fetch(&connector(&key_text(), st(5)), vec![t(&server.url())]).unwrap();
    assert_eq!(dbs.rows.len(), 2);
    assert!(started.elapsed() >= Duration::from_millis(1000));
    assert_eq!(server.seen().requests.len(), 4);
    // no wait named: a backoff, then the rows
    let mut s = script();
    s.throttle = Some((1, None));
    let server = fake::start(s).unwrap();
    assert!(fetch(&connector(&key_text(), st(5)), vec![t(&server.url())]).is_ok());
    assert_eq!(server.seen().requests.len(), 3);
    // always throttled: the bound reached, the error says so
    let mut s = script();
    s.throttle = Some((usize::MAX, Some(1)));
    let server = fake::start(s).unwrap();
    let e = fetch(&connector(&key_text(), st(3)), vec![t(&server.url())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{}", e.message);
    assert!(
        e.message.contains("429") && e.message.contains("retried 3 times"),
        "{}",
        e.message
    );
    assert_eq!(server.seen().requests.len(), 4);
    // a wait longer than the bound: the error at once, naming it
    let mut s = script();
    s.throttle = Some((usize::MAX, Some(60_000)));
    let server = fake::start(s).unwrap();
    let e = fetch(&connector(&key_text(), st(3)), vec![t(&server.url())]).unwrap_err();
    assert!(e.message.contains("wait 60 s"), "{}", e.message);
    assert_eq!(server.seen().requests.len(), 1);
}

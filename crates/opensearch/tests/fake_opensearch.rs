//! The OpenSearch connector against the scripted fake cluster: the index list, a read across
//! cursor pages, types, sign-in with basic authentication and AWS Signature Version 4 (the fake
//! recomputes each signature), a wrong secret refused, secrets kept out of errors, a row limit
//! that closes its cursor, and the bounds that stop a cursor that never ends. Then the
//! Elasticsearch dialect against the same fake in its Elasticsearch mode: the index list, a read
//! across cursor pages with the cursor closed, types, `keyColumnName`, Basic sign-in, a wrong
//! password refused and kept out of errors.

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectErrorKind, Connector, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};
use bicraft_opensearch::fake::{self, Auth, FakeServer, Index, Script};
use bicraft_opensearch::{
    AMAZON_FUNCTION, AccessKey, Credential, ElasticsearchConnector, FUNCTION, OpenSearchConnector, Password,
    Settings, elastic,
};
use serde_json::{Value, json};

const USER: &str = "reader";
const PASSWORD: &str = "os-pass-for-tests";
const KEY_ID: &str = "AKIAFAKEOPENSEARCH01";
const SECRET: &str = "fake-secret-of-the-opensearch-tests";
const TOKEN: &str = "fake-session-token-of-the-opensearch-tests";

fn indexes() -> Vec<Index> {
    let rows: Vec<Vec<Value>> = (1..=7)
        .map(|i: i64| {
            let city = if i == 3 { Value::Null } else { json!("Paris") };
            vec![
                json!(format!("k{i}")),
                json!(i * 1_000_000_000_000),
                json!(i),
                json!(i as f64 / 4.0),
                json!(i % 2 == 0),
                json!(format!("2026-01-0{i} 10:20:30.125")),
                json!({ "city": city }),
                city,
                json!({"lat": 1, "lon": 2}),
                json!("10.0.0.1"),
            ]
        })
        .collect();
    vec![
        Index::new(
            "sales-2026.01",
            &[
                ("code", "keyword"),
                ("big", "long"),
                ("qty", "integer"),
                ("price", "float"),
                ("paid", "boolean"),
                ("at", "timestamp"),
                ("address", "object"),
                ("address.city", "text"),
                ("where", "geo_point"),
                ("ip", "ip"),
            ],
            &rows,
        ),
        Index::new("sales_2026", &[("other", "keyword")], &[]),
        Index::new("salesX2026", &[("wrong", "keyword")], &[]),
    ]
}

fn start(auth: Auth) -> FakeServer {
    fake::start(Script::new(indexes(), auth)).unwrap()
}

fn settings() -> Settings {
    Settings {
        credentials_over_http: true,
        fetch_size: 3,
        ..Settings::default()
    }
}

fn connector(credential: Credential) -> OpenSearchConnector {
    OpenSearchConnector::new(Arc::new(move |_| Ok(credential.clone())), settings())
}

fn open(c: &OpenSearchConnector, function: &str, port: u16) -> Box<dyn Source> {
    c.open(
        function,
        &[
            Arg::Text("127.0.0.1".into()),
            Arg::Number(f64::from(port)),
            Arg::Logical(false),
        ],
    )
    .unwrap()
}

fn table(name: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec![name.into()],
        ..RemoteQuery::default()
    }
}

#[test]
fn indexes_are_listed_and_read_across_cursor_pages() {
    let server = start(Auth::None);
    let c = connector(Credential::Anonymous);
    let mut s = open(&c, FUNCTION, server.port());
    let names: Vec<String> = s.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["sales-2026.01", "sales_2026", "salesX2026"]);
    // the `_` of the LIKE pattern matches `salesX2026` too: only the index's own fields count
    let cols = s.columns(&["sales_2026".into()]).unwrap();
    assert_eq!(cols.len(), 1);
    let cols = s.columns(&["sales-2026.01".into()]).unwrap();
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    // the object field is read through its sub-field
    assert!(
        !names.contains(&"address") && names.contains(&"address.city"),
        "{names:?}"
    );
    let types: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert!(
        types.contains(&RemoteType::Any),
        "the geo_point field is listed as any"
    );
    let q = RemoteQuery {
        columns: Some(
            ["code", "big", "qty", "price", "paid", "at", "address.city", "ip"]
                .map(String::from)
                .to_vec(),
        ),
        ..table("sales-2026.01")
    };
    let rows = s.fetch(&q, 1000).unwrap();
    assert_eq!(rows.rows.len(), 7, "every page is read");
    let seen = server.seen();
    assert!(
        seen.pages.len() >= 2,
        "the rows came over several cursor pages: {seen:?}"
    );
    let first = rows.rows.first().unwrap();
    assert_eq!(first.first(), Some(&RemoteValue::Text("k1".into())));
    assert_eq!(first.get(1), Some(&RemoteValue::Int(1_000_000_000_000)));
    assert_eq!(first.get(4), Some(&RemoteValue::Logical(false)));
    assert!(matches!(
        first.get(5),
        Some(RemoteValue::DateTime { year: 2026, .. })
    ));
    assert_eq!(rows.rows.get(2).and_then(|r| r.get(6)), Some(&RemoteValue::Null));
    assert_eq!(
        rows.columns.iter().map(|c| c.ty).collect::<Vec<_>>(),
        [
            RemoteType::Text,
            RemoteType::Int64,
            RemoteType::Int32,
            RemoteType::Single,
            RemoteType::Logical,
            RemoteType::DateTime,
            RemoteType::Text,
            RemoteType::Text
        ]
    );
    assert!(seen.closed.is_empty(), "a cursor read to its end is not closed");
}

#[test]
fn a_type_bicraft_does_not_read_is_refused_by_name() {
    let server = start(Auth::None);
    let c = connector(Credential::Anonymous);
    let mut s = open(&c, AMAZON_FUNCTION, server.port());
    let e = s.fetch(&table("sales-2026.01"), 1000).unwrap_err();
    assert!(
        e.message.contains("geo_point") && e.message.contains("where"),
        "{}",
        e.message
    );
    // refused from the columns, before any row is asked for
    assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{}", e.message);
    let queries = server.seen().queries;
    assert!(!queries.iter().any(|q| q.starts_with("SELECT")), "{queries:?}");
    let e = s.fetch(&table("missing"), 1000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{}", e.message);
}

#[test]
fn a_row_limit_and_null_tests_fold_and_the_cursor_is_closed() {
    let server = start(Auth::None);
    let c = connector(Credential::Anonymous);
    let mut s = open(&c, FUNCTION, server.port());
    let q = RemoteQuery {
        columns: Some(vec!["code".into(), "address.city".into()]),
        filter: vec![Pred::NotNull("address.city".into())],
        limit: Some(2),
        ..table("sales-2026.01")
    };
    let rows = s.fetch(&q, 1000).unwrap();
    assert_eq!(rows.rows.len(), 2);
    assert!(rows.rows.iter().all(|r| r.get(1) != Some(&RemoteValue::Null)));
    let seen = server.seen();
    let sql = seen.queries.last().unwrap();
    assert!(sql.ends_with("WHERE `address.city` IS NOT NULL"), "{sql}");
    assert_eq!(
        seen.closed.len(),
        1,
        "the cursor left open by the limit is closed: {seen:?}"
    );
    // more rows than the caller takes: a limit error, the cursor closed
    let e = s
        .fetch(
            &RemoteQuery {
                columns: q.columns.clone(),
                ..table("sales-2026.01")
            },
            5,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    assert_eq!(server.seen().closed.len(), 2);
}

#[test]
fn basic_sign_in_is_sent_and_a_wrong_password_refused_without_showing_it() {
    let server = start(Auth::Basic {
        user: USER.into(),
        password: PASSWORD.into(),
    });
    let good = connector(Credential::Basic {
        user: USER.into(),
        password: Password::new(PASSWORD),
    });
    let mut s = open(&good, FUNCTION, server.port());
    assert_eq!(s.list(&[]).unwrap().len(), 3);
    let wrong = "a-wrong-password";
    let bad = connector(Credential::Basic {
        user: USER.into(),
        password: Password::new(wrong),
    });
    let e = open(&bad, FUNCTION, server.port()).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{}", e.message);
    assert!(
        !e.message.contains(wrong) && !e.message.contains(PASSWORD),
        "{}",
        e.message
    );
    // no credential: refused too
    let e = open(&connector(Credential::Anonymous), FUNCTION, server.port())
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    // a password never goes over plain HTTP unless the settings allow it
    let strict = OpenSearchConnector::new(
        Arc::new(|_| {
            Ok(Credential::Basic {
                user: USER.into(),
                password: Password::new(PASSWORD),
            })
        }),
        Settings::default(),
    );
    let e = open(&strict, FUNCTION, server.port()).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{}", e.message);
    assert_eq!(server.seen().sign_ins.iter().filter(|ok| **ok).count(), 1);
}

#[test]
fn aws_signature_version_4_is_checked_and_a_wrong_secret_refused() {
    let server = start(Auth::Aws {
        id: KEY_ID.into(),
        secret: SECRET.into(),
        region: "eu-west-3".into(),
    });
    let signed = |secret: &str, region: Option<&str>| {
        connector(Credential::Aws {
            key: AccessKey::new(KEY_ID, secret, Some(TOKEN)).unwrap(),
            region: region.map(String::from),
        })
    };
    let good = signed(SECRET, Some("eu-west-3"));
    let mut s = open(&good, AMAZON_FUNCTION, server.port());
    assert_eq!(s.list(&[]).unwrap().len(), 3);
    let rows = s
        .fetch(
            &RemoteQuery {
                columns: Some(vec!["code".into()]),
                ..table("sales-2026.01")
            },
            1000,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 7, "the cursor pages are signed too");
    let seen = server.seen();
    assert!(seen.sign_ins.iter().all(|ok| *ok), "{seen:?}");
    assert!(
        seen.authorizations
            .iter()
            .all(|a| a.contains("/eu-west-3/es/aws4_request"))
    );
    assert!(seen.authorizations.iter().all(|a| !a.contains(SECRET)));
    let wrong = "another-secret-entirely";
    let e = open(&signed(wrong, Some("eu-west-3")), AMAZON_FUNCTION, server.port())
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{}", e.message);
    assert!(
        !e.message.contains(wrong) && !e.message.contains(SECRET) && !e.message.contains(TOKEN),
        "{}",
        e.message
    );
    // a wrong region is a wrong signature; no region at all on a local host is an error first
    let e = open(&signed(SECRET, Some("us-east-1")), AMAZON_FUNCTION, server.port())
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    let e = open(&signed(SECRET, None), AMAZON_FUNCTION, server.port())
        .list(&[])
        .unwrap_err();
    assert!(e.message.contains("region"), "{}", e.message);
}

#[test]
fn a_cursor_that_never_ends_stops_at_the_page_cap() {
    let mut script = Script::new(indexes(), Auth::None);
    script.raw = Some(Arc::new(|body: &str| {
        body.contains("\"cursor\"")
            .then(|| (200, r#"{"datarows":[["x"]],"cursor":"again"}"#.to_string()))
    }));
    let server = fake::start(script).unwrap();
    let c = OpenSearchConnector::new(
        Arc::new(|_| Ok(Credential::Anonymous)),
        Settings {
            fetch_size: 1,
            max_pages: 20,
            ..Settings::default()
        },
    );
    let mut s = open(&c, FUNCTION, server.port());
    let e = s
        .fetch(
            &RemoteQuery {
                columns: Some(vec!["code".into()]),
                ..table("sales-2026.01")
            },
            1_000_000,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    assert!(server.seen().sign_ins.len() <= 21, "the pages stop at the cap");
}

// ------------------------------------------------------------------------------------------------
// Elasticsearch

const ES_PASSWORD: &str = "es-pass-for-tests";

/// An Elasticsearch cluster: Elasticsearch's mapping types, ISO 8601 datetimes, an object field
/// flattened by SHOW COLUMNS and a nested one.
fn es_indexes() -> Vec<Index> {
    let rows: Vec<Vec<Value>> = (1..=7)
        .map(|i: i64| {
            vec![
                json!(format!("k{i}")),
                json!(format!("text {i}")),
                json!(i * 1_000_000_000_000),
                json!(i),
                json!(i % 100),
                json!(i % 10),
                json!(i as f64 / 8.0),
                json!(i as f64 / 4.0),
                json!(0.5),
                json!(12.25),
                json!(i % 2 == 0),
                json!(format!("2026-02-0{i}T10:20:30.125Z")),
                json!("10.0.0.1"),
                Value::Null,
                if i == 3 { Value::Null } else { json!("Lyon") },
                Value::Null,
                json!("x"),
            ]
        })
        .collect();
    vec![
        Index::new(
            "logs-2026",
            &[
                ("code", "keyword"),
                ("message", "text"),
                ("big", "long"),
                ("qty", "integer"),
                ("small", "short"),
                ("tiny", "byte"),
                ("ratio", "double"),
                ("price", "float"),
                ("half", "half_float"),
                ("scaled", "scaled_float"),
                ("paid", "boolean"),
                ("at", "datetime"),
                ("ip", "ip"),
                ("address", "object"),
                ("address.city", "keyword"),
                ("items", "nested"),
                ("items.sku", "keyword"),
            ],
            &rows,
        ),
        Index::new("metrics", &[("v", "long")], &[]),
    ]
}

fn es_connector(credential: Credential) -> ElasticsearchConnector {
    ElasticsearchConnector::new(Arc::new(move |_| Ok(credential.clone())), settings())
}

fn es_open(c: &ElasticsearchConnector, port: u16) -> Box<dyn Source> {
    c.open(
        elastic::FUNCTION,
        &[Arg::Text(format!("http://127.0.0.1:{port}")), Arg::Null],
    )
    .unwrap()
}

const ES_READ: [&str; 14] = [
    "code",
    "message",
    "big",
    "qty",
    "small",
    "tiny",
    "ratio",
    "price",
    "half",
    "scaled",
    "paid",
    "at",
    "ip",
    "address.city",
];

#[test]
fn elasticsearch_indexes_are_listed_and_read_across_cursor_pages() {
    let server = fake::start(Script::elasticsearch(es_indexes(), Auth::None)).unwrap();
    let c = es_connector(Credential::Anonymous);
    let mut s = es_open(&c, server.port());
    let names: Vec<String> = s.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["logs-2026", "metrics"]);
    let cols = s.columns(&["logs-2026".into()]).unwrap();
    let names: Vec<&str> = cols.iter().map(|c| c.name.as_str()).collect();
    assert!(
        !names.contains(&"address") && names.contains(&"address.city"),
        "the object field is read through its sub-field: {names:?}"
    );
    let read: Vec<String> = ES_READ.iter().map(|c| c.to_string()).collect();
    let q = RemoteQuery {
        columns: Some(read),
        ..table("logs-2026")
    };
    let rows = s.fetch(&q, 1000).unwrap();
    assert_eq!(rows.rows.len(), 7, "every page is read");
    let seen = server.seen();
    assert!(seen.pages.len() >= 2, "several cursor pages: {seen:?}");
    assert!(
        seen.queries.iter().all(|q| !q.contains('`')),
        "Elasticsearch names are double-quoted: {:?}",
        seen.queries
    );
    assert!(seen.closed.is_empty(), "a cursor read to its end is not closed");
    assert_eq!(
        rows.columns.iter().map(|c| c.ty).collect::<Vec<_>>(),
        [
            RemoteType::Text,
            RemoteType::Text,
            RemoteType::Int64,
            RemoteType::Int32,
            RemoteType::Int16,
            RemoteType::Int8,
            RemoteType::Double,
            RemoteType::Single,
            RemoteType::Single,
            RemoteType::Double,
            RemoteType::Logical,
            RemoteType::DateTime,
            RemoteType::Text,
            RemoteType::Text,
        ]
    );
    let first = rows.rows.first().unwrap();
    assert_eq!(first.get(2), Some(&RemoteValue::Int(1_000_000_000_000)));
    assert_eq!(
        first.get(11),
        Some(&RemoteValue::DateTime {
            year: 2026,
            month: 2,
            day: 1,
            millis: ((10 * 60 + 20) * 60 + 30) * 1000 + 125
        })
    );
    assert_eq!(rows.rows.get(2).and_then(|r| r.get(13)), Some(&RemoteValue::Null));

    // a row limit stops early: the cursor left open is closed at /_sql/close
    let rows = s
        .fetch(
            &RemoteQuery {
                columns: Some(vec!["code".into()]),
                limit: Some(4),
                ..table("logs-2026")
            },
            1000,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 4);
    assert_eq!(server.seen().closed.len(), 1, "{:?}", server.seen());
}

#[test]
fn elasticsearch_nested_fields_are_refused_by_name_and_key_column_name_is_refused() {
    let server = fake::start(Script::elasticsearch(es_indexes(), Auth::None)).unwrap();
    let c = es_connector(Credential::Anonymous);
    let mut s = es_open(&c, server.port());
    let e = s
        .fetch(
            &RemoteQuery {
                columns: Some(vec!["items.sku".into()]),
                ..table("logs-2026")
            },
            1000,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{}", e.message);
    assert!(
        e.message.contains("items.sku") && e.message.contains("nested"),
        "{}",
        e.message
    );
    let e = s.fetch(&table("missing"), 1000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{}", e.message);
    // the document identifier: refused with the reason, before any request
    let before = server.seen().sign_ins.len();
    let e = c
        .open(
            elastic::FUNCTION,
            &[
                Arg::Text(format!("http://127.0.0.1:{}", server.port())),
                Arg::Text("ID".into()),
            ],
        )
        .err()
        .unwrap();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("_id"), "{}", e.message);
    assert_eq!(server.seen().sign_ins.len(), before);
}

#[test]
fn elasticsearch_basic_sign_in_and_a_wrong_password_refused_without_showing_it() {
    let server = fake::start(Script::elasticsearch(
        es_indexes(),
        Auth::Basic {
            user: USER.into(),
            password: ES_PASSWORD.into(),
        },
    ))
    .unwrap();
    let good = es_connector(Credential::Basic {
        user: USER.into(),
        password: Password::new(ES_PASSWORD),
    });
    assert_eq!(es_open(&good, server.port()).list(&[]).unwrap().len(), 2);
    let wrong = "a-wrong-es-password";
    let bad = es_connector(Credential::Basic {
        user: USER.into(),
        password: Password::new(wrong),
    });
    let e = es_open(&bad, server.port()).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{}", e.message);
    assert!(
        e.message.contains("kind: elasticsearch")
            && !e.message.contains(wrong)
            && !e.message.contains(ES_PASSWORD),
        "{}",
        e.message
    );
    let e = es_open(&es_connector(Credential::Anonymous), server.port())
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    // an AWS key is not an Elasticsearch sign-in
    let aws = es_connector(Credential::Aws {
        key: AccessKey::new(KEY_ID, SECRET, None).unwrap(),
        region: None,
    });
    let e = es_open(&aws, server.port()).list(&[]).unwrap_err();
    assert!(
        e.kind == ConnectErrorKind::Credentials
            && e.message.contains("not with an AWS key")
            && !e.message.contains(SECRET),
        "{}",
        e.message
    );
    assert_eq!(server.seen().sign_ins.iter().filter(|ok| **ok).count(), 1);
}

//! The Azure Resource Graph connector against the scripted fake endpoint: the bearer token, the
//! scopes, paging by skip token, typed columns, a throttled answer, a result the service cannot
//! page, errors and refusals, and the bounds that stop hostile answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteType, RemoteValue,
};
use bicraft_resourcegraph::fake::{self, FakeServer, Hostile, Script};
use bicraft_resourcegraph::{ResourceGraphConnector, Settings, Token};
use serde_json::{Value, json};

/// The fake endpoint's token: no secret.
const TOKEN: &str = "fake-resource-graph-test-token";

fn script() -> Script {
    let mut s = Script::new(
        TOKEN,
        &[
            ("name", "string"),
            ("cores", "integer"),
            ("load", "number"),
            ("running", "boolean"),
            ("created", "datetime"),
            ("properties", "object"),
        ],
        vec![
            vec![
                json!("vm1"),
                json!(4),
                json!(0.5),
                json!(true),
                json!("2026-12-15T09:30:05.25Z"),
                json!({"osType": "Linux", "zones": ["1"]}),
            ],
            vec![
                json!("vm2"),
                json!(8),
                json!(1),
                json!(false),
                Value::Null,
                json!("text"),
            ],
            vec![
                json!("vm3"),
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
                Value::Null,
            ],
        ],
    );
    s.page_size = 1;
    s
}

fn settings(srv: &FakeServer) -> Settings {
    Settings {
        endpoint: srv.url(),
        encrypt: false,
        max_throttle_wait: Duration::from_secs(2),
        ..Settings::default()
    }
}

fn connector(token: &str, settings: Settings) -> ResourceGraphConnector {
    let t = Token::new(token).unwrap();
    ResourceGraphConnector::new(Arc::new(move || Ok(t.clone())), settings)
}

fn t(s: &str) -> Arg {
    Arg::Text(s.into())
}

fn all_rows() -> Arg {
    Arg::Record(vec![("resultTruncated".into(), Arg::Logical(false))])
}

fn fetch(c: &ResourceGraphConnector, args: Vec<Arg>) -> Result<RemoteRows, ConnectError> {
    let mut s = c.open("AzureResourceGraph.Query", &args)?;
    assert!(s.root_is_table());
    s.fetch(&RemoteQuery::default(), 100_000)
}

#[test]
fn pages_and_typed_columns() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let q = t("Resources | project name, cores, load, running, created, properties");
    let rows = fetch(&c, vec![q.clone(), Arg::Null, Arg::Null, Arg::Null, all_rows()]).unwrap();
    let types: Vec<RemoteType> = rows.columns.iter().map(|c| c.ty).collect();
    assert_eq!(
        types,
        [
            RemoteType::Text,
            RemoteType::Int64,
            RemoteType::Double,
            RemoteType::Logical,
            RemoteType::DateTime,
            RemoteType::Any
        ]
    );
    // three pages of one record, linked by skip tokens
    assert_eq!(rows.rows.len(), 3);
    let seen = srv.seen().requests;
    assert_eq!(seen.len(), 3);
    assert!(seen.iter().all(|r| r.authorized));
    assert!(seen[0].body["options"].get("$skipToken").is_none());
    assert_eq!(seen[1].body["options"]["$skipToken"], "skip:1");
    assert_eq!(seen[2].body["options"]["$skipToken"], "skip:2");
    let first = &rows.rows[0];
    assert_eq!(first[1], RemoteValue::Int(4));
    assert_eq!(first[2], RemoteValue::Double(0.5));
    assert_eq!(first[3], RemoteValue::Logical(true));
    assert!(matches!(
        first[4],
        RemoteValue::DateTime {
            year: 2026,
            month: 12,
            day: 15,
            ..
        }
    ));
    let RemoteValue::Record(props) = &first[5] else {
        panic!("{:?}", first[5])
    };
    assert_eq!(
        props[0],
        ("osType".to_string(), RemoteValue::Text("Linux".into()))
    );
    // an `object` column keeps a scalar as itself
    assert_eq!(rows.rows[1][5], RemoteValue::Text("text".into()));
    assert_eq!(rows.rows[2][1], RemoteValue::Null);

    // resultTruncated true (the default): the first page only
    let before = srv.seen().requests.len();
    let rows = fetch(&c, vec![q]).unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(srv.seen().requests.len(), before + 1);
}

#[test]
fn scopes_reach_the_body() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let q = t("Resources | project name");
    fetch(&c, vec![q.clone()]).unwrap();
    fetch(&c, vec![q.clone(), t("Subscription"), t("sub-a, sub-b")]).unwrap();
    fetch(&c, vec![q.clone(), t("management group"), Arg::Null, t("mg-1")]).unwrap();
    let seen = srv.seen().requests;
    let tenant = &seen[0].body;
    assert!(tenant.get("subscriptions").is_none() && tenant.get("managementGroups").is_none());
    assert_eq!(seen[1].body["subscriptions"], json!(["sub-a", "sub-b"]));
    assert!(seen[1].body.get("managementGroups").is_none());
    assert_eq!(seen[2].body["managementGroups"], json!(["mg-1"]));
    assert!(seen[2].body.get("subscriptions").is_none());
    assert_eq!(seen[2].body["options"]["$top"], 1000);
}

#[test]
fn refusals_send_nothing() {
    let srv = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let q = t("Resources");
    for bad in [
        vec![q.clone(), t("Resource group")],
        vec![q.clone(), t("Subscription")],
        vec![q.clone(), t("Tenant"), t("sub-a")],
        vec![q.clone(), Arg::Null, t("sub-a"), t("mg-1")],
        vec![
            q.clone(),
            Arg::Null,
            Arg::Null,
            Arg::Null,
            Arg::Record(vec![("authorizationScopeFilter".into(), t("AtScopeExact"))]),
        ],
    ] {
        let e = fetch(&c, bad).err().unwrap();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{e}");
    }
    // plain HTTP without the settings' consent
    let strict = connector(
        TOKEN,
        Settings {
            encrypt: true,
            ..settings(&srv)
        },
    );
    assert!(fetch(&strict, vec![q]).is_err());
    assert!(srv.seen().requests.is_empty());
}

#[test]
fn credentials_and_service_errors() {
    let srv = fake::start(script()).unwrap();
    // the endpoint refuses the token: a credentials error that names the sign-in, not the token
    let wrong = connector("another-token", settings(&srv));
    let e = fetch(&wrong, vec![t("Resources")]).err().unwrap();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("source.sign_in"), "{e}");
    assert!(!e.message.contains("another-token"), "{e}");
    // no token at all: the provider's reason, before any request
    let before = srv.seen().requests.len();
    let none = ResourceGraphConnector::new(Arc::new(|| Err("sign in first".into())), settings(&srv));
    let e = fetch(&none, vec![t("Resources")]).err().unwrap();
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ConnectErrorKind::Credentials, "sign in first")
    );
    assert_eq!(srv.seen().requests.len(), before);
    // a refused query: a catchable data source error with the service's details
    let c = connector(TOKEN, settings(&srv));
    let e = fetch(&c, vec![t("invalid | query")]).err().unwrap();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("InvalidQuery"), "{e}");
}

#[test]
fn throttled_requests_wait_or_fail() {
    // two throttled answers that reset within a second: retried, then the rows
    let mut sc = script();
    sc.throttle = Some((2, "00:00:01".into()));
    let srv = fake::start(sc).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let rows = fetch(&c, vec![t("Resources | project name")]).unwrap();
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(srv.seen().requests.len(), 3);
    // a reset farther away than the settings wait: an error naming it, no retry
    let mut sc = script();
    sc.throttle = Some((100, "00:05:00".into()));
    let srv = fake::start(sc).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let e = fetch(&c, vec![t("Resources")]).err().unwrap();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e}");
    assert!(e.message.contains("429") && e.message.contains("00:05:00"), "{e}");
    assert_eq!(srv.seen().requests.len(), 1);
}

#[test]
fn a_result_that_cannot_be_paged_is_not_cut_silently() {
    let mut sc = script();
    sc.no_paging = true;
    let srv = fake::start(sc).unwrap();
    let c = connector(TOKEN, settings(&srv));
    // all rows asked: the service returned 1 of 3 without a skip token
    let e = fetch(
        &c,
        vec![t("Resources"), Arg::Null, Arg::Null, Arg::Null, all_rows()],
    )
    .err()
    .unwrap();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("1 of 3"), "{e}");
    // the default (truncated) result is the documented first page
    assert_eq!(fetch(&c, vec![t("Resources")]).unwrap().rows.len(), 1);
}

#[test]
fn bounds_stop_hostile_answers() {
    let rows = |n: usize| (0..n).map(|i| vec![json!(format!("vm{i}"))]).collect::<Vec<_>>();
    // the row cap, across pages
    let mut sc = Script::new(TOKEN, &[("name", "string")], rows(5));
    sc.page_size = 2;
    let srv = fake::start(sc).unwrap();
    let c = connector(TOKEN, settings(&srv));
    let mut s = c
        .open(
            "AzureResourceGraph.Query",
            &[t("Resources"), Arg::Null, Arg::Null, Arg::Null, all_rows()],
        )
        .unwrap();
    let e = s.fetch(&RemoteQuery::default(), 3).err().unwrap();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert!(e.message.contains("more than 3 rows"), "{e}");
    for hostile in [
        Hostile::Endless,
        Hostile::HugeLength,
        Hostile::SameToken,
        Hostile::Garbage,
    ] {
        let mut sc = Script::new(TOKEN, &[("name", "string")], rows(5));
        sc.page_size = 2;
        sc.hostile = Some(hostile);
        let srv = fake::start(sc).unwrap();
        let c = connector(
            TOKEN,
            Settings {
                max_page_bytes: 1 << 20,
                request_timeout: Duration::from_secs(20),
                ..settings(&srv)
            },
        );
        let started = Instant::now();
        let e = fetch(
            &c,
            vec![t("Resources"), Arg::Null, Arg::Null, Arg::Null, all_rows()],
        )
        .err()
        .unwrap_or_else(|| panic!("{hostile:?} gave rows"));
        assert!(started.elapsed() < Duration::from_secs(30), "{hostile:?}");
        assert!(
            matches!(e.kind, ConnectErrorKind::Limit | ConnectErrorKind::Network),
            "{hostile:?}: {e}"
        );
    }
}

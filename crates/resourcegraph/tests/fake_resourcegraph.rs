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
    // and it says that it is the first page only
    let mut first = c.open("AzureResourceGraph.Query", &[t("Resources")]).unwrap();
    first.fetch(&RemoteQuery::default(), 100).unwrap();
    assert!(first.cut().unwrap().contains("1 of 3"), "{:?}", first.cut());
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

/// `AzureCostManagement.Tables` against the scripted Cost Management endpoint: the Navigator, a
/// table read across pages with its typed columns, the scope and the date range in the URL, a
/// throttled answer, refused tokens and hostile answers.
mod cost_management {
    use super::*;
    use bicraft_resourcegraph::cost::{self, CostManagementConnector};
    use bicraft_resourcegraph::fake::cost as fake_cost;

    const ACCOUNT: &str = "/providers/Microsoft.Billing/billingAccounts/100";
    const PROFILE: &str = "/providers/Microsoft.Billing/billingAccounts/a:b_2019-05-31/billingProfiles/P-1";

    fn transactions(n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| {
                json!({"eventDate": format!("2026-01-{:02}T00:00:00Z", i + 1), "quantity": i, "billingMonth": 20260101,
                       "description": format!("order {i}"), "amount": "12.5"})
            })
            .collect()
    }

    fn server(script: fake_cost::Script) -> (fake_cost::FakeServer, CostManagementConnector) {
        let srv = fake_cost::start(script).unwrap();
        let s = Settings {
            endpoint: srv.url(),
            encrypt: false,
            max_throttle_wait: Duration::from_secs(2),
            ..Settings::default()
        };
        let t = Token::new(TOKEN).unwrap();
        (
            srv,
            CostManagementConnector::new(Arc::new(move || Ok(t.clone())), s),
        )
    }

    fn dates(start: (i32, u8, u8), end: (i32, u8, u8)) -> Arg {
        let d = |(year, month, day): (i32, u8, u8)| Arg::Date { year, month, day };
        Arg::Record(vec![("startDate".into(), d(start)), ("endDate".into(), d(end))])
    }

    fn args(scope: &str, value: &str, months: f64, options: Arg) -> Vec<Arg> {
        vec![t(scope), t(value), Arg::Number(months), options]
    }

    fn table(name: &str) -> RemoteQuery {
        RemoteQuery {
            table: vec![name.to_string()],
            ..RemoteQuery::default()
        }
    }

    #[test]
    fn the_navigator_lists_learns_tables_by_scope() {
        let (srv, c) = server(fake_cost::Script::new(TOKEN));
        let mut s = c
            .open(cost::FUNCTION, &args("Enrollment Number", "100", 3.0, Arg::Null))
            .unwrap();
        let account = s.list(&[]).unwrap();
        let names: Vec<&str> = account.iter().map(|e| e.name.as_str()).collect();
        assert!(names.contains(&"Balance summary") && names.contains(&"RI usage details"));
        assert!(!names.contains(&"Charges"), "{names:?}");
        let details = account.iter().find(|e| e.name == "RI usage details").unwrap();
        assert_eq!(
            details.fields,
            vec![("Key".to_string(), "riusagedetails".to_string())]
        );
        let mut p = c
            .open(
                cost::FUNCTION,
                &args("Manually Input Scope", PROFILE, 3.0, Arg::Null),
            )
            .unwrap();
        let profile: Vec<String> = p.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
        assert!(
            profile.contains(&"Charges".to_string()) && !profile.contains(&"Balance summary".to_string())
        );
        // the columns are known, and an empty preview asks nothing
        assert!(!s.columns(&["RI transactions".to_string()]).unwrap().is_empty());
        let none = s
            .fetch(
                &RemoteQuery {
                    limit: Some(0),
                    ..table("RI transactions")
                },
                10,
            )
            .unwrap();
        assert!(none.rows.is_empty() && !none.columns.is_empty());
        assert!(srv.seen().requests.is_empty());
    }

    #[test]
    fn a_table_reads_across_pages_with_the_scope_and_range_in_the_url() {
        let mut script = fake_cost::Script::new(TOKEN).list("reservationTransactions", transactions(5));
        script.page_size = 2;
        let (srv, c) = server(script);
        let mut s = c
            .open(
                cost::FUNCTION,
                &args(
                    "Enrollment Number",
                    "100",
                    0.0,
                    dates((2026, 1, 1), (2026, 1, 31)),
                ),
            )
            .unwrap();
        let rows = s.fetch(&table("RI transactions"), 100).unwrap();
        assert_eq!(rows.rows.len(), 5);
        let seen = srv.seen().requests;
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen.iter().all(|(target, ok)| *ok && target.starts_with(ACCOUNT)));
        assert!(seen[0].0.contains("api-version=2026-06-01"));
        assert!(
            seen[0].0.contains(
                "properties%2FeventDate%20ge%202026-01-01%20AND%20properties%2FeventDate%20le%202026-01-31"
            ),
            "{}",
            seen[0].0
        );
        let col = |n: &str| rows.columns.iter().position(|c| c.name == n).unwrap();
        assert_eq!(rows.columns[col("eventDate")].ty, RemoteType::DateTime);
        let last = &rows.rows[4];
        assert!(matches!(
            last[col("eventDate")],
            RemoteValue::DateTime { day: 5, .. }
        ));
        assert_eq!(last[col("quantity")], RemoteValue::Double(4.0));
        assert_eq!(last[col("amount")], RemoteValue::Double(12.5));
        assert_eq!(last[col("billingMonth")], RemoteValue::Int(20_260_101));
        // read once: a second read and a projection ask nothing more
        let names = s
            .fetch(
                &RemoteQuery {
                    columns: Some(vec!["description".into()]),
                    ..table("RI transactions")
                },
                100,
            )
            .unwrap();
        assert_eq!(names.rows[0], vec![RemoteValue::Text("order 0".into())]);
        assert_eq!(srv.seen().requests.len(), 3);
        // a limit stops the paging once its rows are read
        let mut s = c
            .open(cost::FUNCTION, &args("Enrollment Number", "100", 2.0, Arg::Null))
            .unwrap();
        let first = s
            .fetch(
                &RemoteQuery {
                    limit: Some(2),
                    ..table("RI transactions")
                },
                100,
            )
            .unwrap();
        assert_eq!(first.rows.len(), 2);
        assert_eq!(srv.seen().requests.len(), 4);
    }

    #[test]
    fn the_scope_chooses_how_the_range_is_sent() {
        let script = fake_cost::Script::new(TOKEN)
            .list(
                "reservationDetails",
                vec![json!({"usageDate": "2026-02-01", "usedHours": 3})],
            )
            .list(
                "balances",
                vec![json!({"currency": "EUR", "beginningBalance": 10})],
            )
            .list(
                "budgets",
                vec![json!({"amount": 5, "timePeriod": {"startDate": "2026-01-01"}})],
            );
        let (srv, c) = server(script);
        let range = || dates((2026, 2, 1), (2026, 2, 28));
        let mut p = c
            .open(
                cost::FUNCTION,
                &args("Manually Input Scope", PROFILE, 0.0, range()),
            )
            .unwrap();
        assert_eq!(p.fetch(&table("RI usage details"), 10).unwrap().rows.len(), 1);
        let mut a = c
            .open(cost::FUNCTION, &args("enrollment number", "100", 0.0, range()))
            .unwrap();
        assert_eq!(a.fetch(&table("RI usage details"), 10).unwrap().rows.len(), 1);
        let balance = a.fetch(&table("Balance summary"), 10).unwrap();
        assert_eq!(balance.rows.len(), 1);
        let budgets = a.fetch(&table("Budgets"), 10).unwrap();
        assert!(matches!(budgets.rows[0][3], RemoteValue::Record(_)));
        let seen: Vec<String> = srv.seen().requests.into_iter().map(|(t, _)| t).collect();
        assert!(seen[0].starts_with(PROFILE), "{}", seen[0]);
        assert!(
            seen[0].ends_with("&startDate=2026-02-01&endDate=2026-02-28"),
            "{}",
            seen[0]
        );
        assert!(seen[1].starts_with(ACCOUNT));
        assert!(
            seen[1].contains("$filter=properties%2FusageDate%20ge%202026-02-01"),
            "{}",
            seen[1]
        );
        // tables without a range send none
        assert!(
            !seen[2].contains("2026-02-01") && !seen[3].contains("2026-02-01"),
            "{seen:?}"
        );
    }

    #[test]
    fn a_throttled_answer_is_retried_or_named() {
        let mut script = fake_cost::Script::new(TOKEN).list("budgets", vec![json!({"amount": 1})]);
        script.throttle = Some((2, 0));
        let (srv, c) = server(script);
        let mut s = c
            .open(cost::FUNCTION, &args("Enrollment Number", "100", 1.0, Arg::Null))
            .unwrap();
        assert_eq!(s.fetch(&table("Budgets"), 10).unwrap().rows.len(), 1);
        assert_eq!(srv.seen().requests.len(), 3);
        // a wait longer than the settings allow is an error naming it
        let mut script = fake_cost::Script::new(TOKEN).list("budgets", vec![json!({"amount": 1})]);
        script.throttle = Some((1, 600));
        let (srv, c) = server(script);
        let mut s = c
            .open(cost::FUNCTION, &args("Enrollment Number", "100", 1.0, Arg::Null))
            .unwrap();
        let started = Instant::now();
        let e = s.fetch(&table("Budgets"), 10).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(30));
        assert_eq!(e.kind, ConnectErrorKind::Network);
        assert!(
            e.message.contains("HTTP 429") && e.message.contains("600 s"),
            "{}",
            e.message
        );
        assert_eq!(srv.seen().requests.len(), 1);
    }

    #[test]
    fn the_token_is_in_no_error() {
        let (_srv, c) = server(fake_cost::Script::new("another-token").list("budgets", vec![]));
        let mut s = c
            .open(cost::FUNCTION, &args("Enrollment Number", "100", 1.0, Arg::Null))
            .unwrap();
        let e = s.fetch(&table("Budgets"), 10).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials);
        assert!(e.message.contains("HTTP 401"), "{}", e.message);
        assert!(!e.message.contains(TOKEN) && !format!("{e:?}").contains(TOKEN));
        for hostile in [
            fake_cost::Hostile::OffBase,
            fake_cost::Hostile::SameLink,
            fake_cost::Hostile::Garbage,
        ] {
            let mut script = fake_cost::Script::new(TOKEN).list("budgets", vec![json!({"amount": 1})]);
            script.hostile = Some(hostile);
            let (_srv, c) = server(script);
            let mut s = c
                .open(cost::FUNCTION, &args("Enrollment Number", "100", 1.0, Arg::Null))
                .unwrap();
            let e = s.fetch(&table("Budgets"), 10).unwrap_err();
            assert!(!e.message.contains(TOKEN), "{hostile:?}: {}", e.message);
        }
        // refused calls send nothing
        let (srv, c) = server(fake_cost::Script::new(TOKEN));
        for bad in [
            args("Billing Profile Id", "P-1", 1.0, Arg::Null),
            args("Manually Input Scope", "/subscriptions/x", 1.0, Arg::Null),
            args("Enrollment Number", "100", 121.0, Arg::Null),
        ] {
            assert!(c.open(cost::FUNCTION, &bad).is_err(), "{bad:?}");
        }
        assert!(srv.seen().requests.is_empty());
    }
}

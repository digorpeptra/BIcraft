//! The Salesforce connector against the scripted fake REST server: the bearer token and the
//! instance found through userinfo, navigation, typed columns, paging by `nextRecordsUrl`, row
//! limits and null tests, reports, errors, and the bounds that stop pages that never end, an
//! answer that arrives a byte at a time and an instance that is not HTTPS.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{
    Arg, ConnectErrorKind, Connector, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};
use bicraft_salesforce::fake::{self, FakeServer, Object, Report, Script};
use bicraft_salesforce::{OBJECTS, REPORTS, SalesforceConnector, Settings, Token};
use serde_json::json;

const TOKEN: &str = "00Dfake!salesforce-token";

const ACCOUNT: [(&str, &str); 9] = [
    ("Id", "id"),
    ("Name", "string"),
    ("Industry", "picklist"),
    ("NumberOfEmployees", "int"),
    ("AnnualRevenue", "currency"),
    ("IsActive__c", "boolean"),
    ("CreatedDate", "datetime"),
    ("LastActivityDate", "date"),
    ("BillingAddress", "address"),
];

fn accounts(n: usize) -> Vec<serde_json::Value> {
    (0..n)
        .map(|i| {
            json!({
                "Id": format!("001A{i:011}"), "Name": format!("Account {i}"), "Industry": if i % 2 == 0 { json!("Energy") } else { json!(null) },
                "NumberOfEmployees": i * 10, "AnnualRevenue": 1250.5, "IsActive__c": i % 2 == 0,
                "CreatedDate": "2024-02-29T23:59:59.000+0000", "LastActivityDate": "2025-01-31",
                "BillingAddress": {"city": "Lyon", "latitude": 45.76},
            })
        })
        .collect()
}

fn script(n: usize) -> Script {
    let mut hidden = Object::new("AccountHistory", &[("Id", "id")], vec![]);
    hidden.queryable = false;
    let report = Report::new(
        "00OA0000001abcD",
        "Pipeline by stage",
        &[
            ("OPPORTUNITY_NAME", "Opportunity Name", "string"),
            ("AMOUNT", "Amount", "currency"),
            ("CLOSE_DATE", "Close Date", "date"),
            ("PROBABILITY", "Probability (%)", "percent"),
        ],
        vec![
            vec![
                json!("Big deal"),
                json!({"amount": 5000.0, "currency": null}),
                json!("2026-03-31"),
                json!(90),
            ],
            vec![json!("Small deal"), json!(null), json!(null), json!(10)],
        ],
    );
    let mut summary = Report::new(
        "00OA0000002abcD",
        "By owner",
        &[("OWNER", "Owner", "string")],
        vec![],
    );
    summary.format = "SUMMARY".into();
    Script::new(
        TOKEN,
        vec![
            Object::new("Account", &ACCOUNT, accounts(n)),
            hidden,
            Object::new("Contact", &[("Id", "id"), ("Email", "email")], vec![]),
        ],
        vec![report, summary],
    )
}

fn connector(token: &str, settings: Settings) -> SalesforceConnector {
    let t = token.to_string();
    SalesforceConnector::new(Arc::new(move |_| Token::new(&t)), settings)
}

fn open(server: &FakeServer, function: &str, token: &str, settings: Settings) -> Box<dyn Source> {
    let opts = Arg::Record(vec![("ApiVersion".into(), Arg::Number(48.0))]);
    connector(token, settings)
        .open(function, &[Arg::Text(server.login_url()), opts])
        .unwrap()
}

fn query(table: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec![table.to_string()],
        columns: None,
        filter: vec![],
        sort: vec![],
        limit: None,
        group: None,
        joins: vec![],
        union: vec![],
        having: vec![],
        join_limits: vec![],
        wide_sums: false,
        ..Default::default()
    }
}

#[test]
fn a_rejected_or_missing_token_is_a_credentials_error_that_never_shows_it() {
    let server = fake::start(script(1)).unwrap();
    let mut s = open(&server, OBJECTS, "wrong-token-value", Settings::default());
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(e.message.contains("INVALID_SESSION_ID"), "{e}");
    assert!(!e.message.contains("wrong-token-value"));
    // the first request is the userinfo endpoint of the login URL
    assert_eq!(server.seen().requests[0].1, "/services/oauth2/userinfo");

    let none = SalesforceConnector::new(Arc::new(|_| Err("no sign-in".into())), Settings::default());
    let mut s = none.open(OBJECTS, &[Arg::Text(server.login_url())]).unwrap();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ConnectErrorKind::Credentials, "no sign-in")
    );
}

#[test]
fn objects_list_by_api_name_and_read_typed_columns() {
    let server = fake::start(script(2)).unwrap();
    let mut s = open(&server, OBJECTS, TOKEN, Settings::default());
    let names: Vec<String> = s.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Account", "Contact"], "queryable objects only");
    assert!(s.lookup(&[], "Account", None).unwrap().is_some_and(|e| e.leaf));

    let rows = s.fetch(&query("Account"), 100).unwrap();
    let types: Vec<RemoteType> = rows.columns.iter().map(|c| c.ty).collect();
    assert_eq!(
        types,
        [
            RemoteType::Text,
            RemoteType::Text,
            RemoteType::Text,
            RemoteType::Int64,
            RemoteType::Double,
            RemoteType::Logical,
            RemoteType::DateTimeZone,
            RemoteType::Date,
            RemoteType::Record,
        ]
    );
    assert_eq!(rows.rows.len(), 2);
    let first = &rows.rows[0];
    assert_eq!(first[1], RemoteValue::Text("Account 0".into()));
    assert_eq!(first[4], RemoteValue::Double(1250.5));
    assert_eq!(first[5], RemoteValue::Logical(true));
    assert_eq!(
        first[6],
        RemoteValue::DateTimeZone {
            year: 2024,
            month: 2,
            day: 29,
            millis: 86_399_000,
            offset_minutes: 0
        }
    );
    assert_eq!(rows.rows[1][2], RemoteValue::Null);
    assert!(matches!(&first[8], RemoteValue::Record(f) if f.len() == 2));
    let seen = server.seen();
    assert_eq!(
        seen.soql,
        [
            "SELECT Id, Name, Industry, NumberOfEmployees, AnnualRevenue, IsActive__c, CreatedDate, LastActivityDate, BillingAddress FROM Account"
        ]
    );
    // every request after userinfo goes to the instance under the asked API version
    assert!(
        seen.requests
            .iter()
            .skip(1)
            .all(|(_, t)| t.starts_with("/services/data/v48.0/")),
        "{seen:?}"
    );
    assert!(seen.signed.iter().all(|s| *s));
}

#[test]
fn a_query_reads_every_page_by_next_records_url() {
    let mut sc = script(5);
    sc.page_records = 2;
    let server = fake::start(sc).unwrap();
    let mut s = open(&server, OBJECTS, TOKEN, Settings::default());
    let mut q = query("Account");
    q.columns = Some(vec!["Name".into()]);
    let rows = s.fetch(&q, 100).unwrap();
    let names: Vec<RemoteValue> = rows.rows.into_iter().flatten().collect();
    assert_eq!(names.len(), 5);
    assert_eq!(names[4], RemoteValue::Text("Account 4".into()));
    let pages = server
        .seen()
        .requests
        .iter()
        .filter(|(_, t)| t.contains("/query"))
        .count();
    assert_eq!(pages, 3);
    assert!(server.seen().query_options.iter().all(|o| o == "batchSize=2000"));
    // more rows than the caller takes is a size error
    let e = s.fetch(&q, 3).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
}

#[test]
fn row_limits_fold_and_null_tests_filter_locally() {
    let server = fake::start(script(6)).unwrap();
    let mut s = open(&server, OBJECTS, TOKEN, Settings::default());
    let mut q = query("Account");
    q.columns = Some(vec!["Name".into()]);
    q.limit = Some(2);
    assert_eq!(s.fetch(&q, 100).unwrap().rows.len(), 2);
    assert_eq!(
        s.native(&q).unwrap().as_deref(),
        Some("SELECT Name FROM Account LIMIT 2")
    );

    // a null test reads the column it tests, keeps the matching rows, then the limit
    q.filter = vec![Pred::NotNull("Industry".into())];
    let rows = s.fetch(&q, 100).unwrap();
    assert_eq!(rows.columns.len(), 1);
    assert_eq!(
        rows.rows,
        [
            vec![RemoteValue::Text("Account 0".into())],
            vec![RemoteValue::Text("Account 2".into())]
        ]
    );
    q.filter = vec![Pred::IsNull("Industry".into())];
    let rows = s.fetch(&q, 100).unwrap();
    assert_eq!(
        rows.rows,
        [
            vec![RemoteValue::Text("Account 1".into())],
            vec![RemoteValue::Text("Account 3".into())]
        ]
    );
    assert_eq!(
        server.seen().soql,
        [
            "SELECT Name FROM Account LIMIT 2",
            "SELECT Name, Industry FROM Account",
            "SELECT Name, Industry FROM Account"
        ]
    );
}

#[test]
fn reports_list_by_name_and_run_their_detail_rows() {
    let server = fake::start(script(0)).unwrap();
    let mut s = open(&server, REPORTS, TOKEN, Settings::default());
    let names: Vec<String> = s.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["By owner", "Pipeline by stage"]);
    assert_eq!(server.seen().soql, ["SELECT Id, Name FROM Report ORDER BY Name"]);
    let rows = s.fetch(&query("Pipeline by stage"), 100).unwrap();
    let cols: Vec<(&str, RemoteType)> = rows.columns.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        cols,
        [
            ("Opportunity Name", RemoteType::Text),
            ("Amount", RemoteType::Double),
            ("Close Date", RemoteType::Date),
            ("Probability (%)", RemoteType::Double),
        ]
    );
    assert_eq!(
        rows.rows[0],
        [
            RemoteValue::Text("Big deal".into()),
            RemoteValue::Double(5000.0),
            RemoteValue::Date {
                year: 2026,
                month: 3,
                day: 31
            },
            RemoteValue::Double(90.0),
        ]
    );
    assert_eq!(rows.rows[1][1], RemoteValue::Null);
    assert!(
        server
            .seen()
            .requests
            .iter()
            .any(|(_, t)| t == "/services/data/v48.0/analytics/reports/00OA0000001abcD?includeDetails=true")
    );
    // only tabular reports are read; a missing report is a catchable error
    let e = s.fetch(&query("By owner"), 100).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("tabular"), "{e}");
    let e = s.fetch(&query("Nope"), 100).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
}

/// Salesforce runs a report up to 2,000 rows: what it left out is told, unless the query asked for no more.
#[test]
fn a_report_that_salesforce_cuts_says_so() {
    let mut sc = script(0);
    sc.reports[0].all_data = false;
    let server = fake::start(sc).unwrap();
    let mut s = open(&server, REPORTS, TOKEN, Settings::default());
    assert!(s.cut().is_empty());
    s.fetch(&query("Pipeline by stage"), 100).unwrap();
    let said = s.cut().concat();
    assert!(
        said.contains("first 2 rows of the report `Pipeline by stage`"),
        "{said}"
    );
    let mut first = query("Pipeline by stage");
    first.limit = Some(1);
    s.fetch(&first, 100).unwrap();
    assert!(s.cut().is_empty());
    let whole = fake::start(script(0)).unwrap();
    let mut s = open(&whole, REPORTS, TOKEN, Settings::default());
    s.fetch(&query("Pipeline by stage"), 100).unwrap();
    assert!(s.cut().is_empty());
}

#[test]
fn source_errors_are_catchable_and_unsupported_folds_are_refused() {
    let server = fake::start(script(1)).unwrap();
    let mut s = open(&server, OBJECTS, TOKEN, Settings::default());
    let e = s.fetch(&query("Missing__c"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("NOT_FOUND"), "{e}");
    let mut q = query("Account");
    q.sort = vec![bicraft_data::connect::SortKey {
        column: "Name".into(),
        descending: false,
    }];
    assert_eq!(s.fetch(&q, 10).unwrap_err().kind, ConnectErrorKind::Unsupported);
    assert_eq!(
        s.list(&["Account".into()]).unwrap_err().kind,
        ConnectErrorKind::Unsupported
    );
}

#[test]
fn endless_pages_drips_and_a_plain_http_instance_are_stopped() {
    let mut sc = script(1);
    sc.endless = true;
    let server = fake::start(sc).unwrap();
    let settings = Settings {
        max_pages: 20,
        ..Settings::default()
    };
    let mut s = open(&server, OBJECTS, TOKEN, settings);
    let e = s.fetch(&query("Account"), 100).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");

    let mut sc = script(1);
    sc.drip = Some(Duration::from_millis(30));
    let server = fake::start(sc).unwrap();
    let settings = Settings {
        command_timeout: Duration::from_secs(1),
        ..Settings::default()
    };
    let mut s = open(&server, OBJECTS, TOKEN, settings);
    let started = std::time::Instant::now();
    let e = s.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e}");
    assert!(started.elapsed() < Duration::from_secs(10));

    // the token goes only to an https instance (or a loopback one when the login URL is)
    let mut sc = script(1);
    sc.instance = Some("http://salesforce.example.com/services/data/v{version}/".into());
    let server = fake::start(sc).unwrap();
    let mut s = open(&server, OBJECTS, TOKEN, Settings::default());
    let e = s.list(&[]).unwrap_err();
    assert!(e.message.contains("not an https URL"), "{e}");
    assert_eq!(server.seen().requests.len(), 1);
}

//! The BigQuery connector against the scripted fake REST server: the bearer token, navigation
//! over paged listings, types, folded statements, paging and polling, errors, and the bounds
//! that stop pages that never end, a job that never completes, an answer that arrives a byte at
//! a time and an oversized answer; and `GoogleBigQueryAad.Database`, its Entra token exchanged
//! at the fake STS.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_bigquery::fake::{self, FakeServer, Reply, Script, Table};
use bicraft_bigquery::{BigQueryConnector, FUNCTION, FUNCTION_AAD, Settings, Token, sts};
use bicraft_data::connect::{
    Arg, CmpOp, ConnectErrorKind, Connector, Literal, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};
use serde_json::json;

const TOKEN: &str = "ya29.fake-bigquery-token";

const ORDERS: [(&str, &str); 9] = [
    ("id", "INTEGER"),
    ("name", "STRING"),
    ("amount", "NUMERIC"),
    ("day", "DATE"),
    ("at", "TIMESTAMP"),
    ("ok", "BOOLEAN"),
    ("f", "FLOAT"),
    ("raw", "BYTES"),
    ("local", "DATETIME"),
];

fn answer(q: &str) -> Reply {
    if q.starts_with("SELECT `id`, `name`, `amount`") && q.contains("FROM `proj-1`.`shop`.`orders`") {
        return Reply::rows(
            &ORDERS,
            &[
                vec![
                    Some("1"),
                    Some("a"),
                    Some("12.340000000"),
                    Some("1950-02-03"),
                    Some("1.700000000125E9"),
                    Some("true"),
                    Some("NaN"),
                    Some("AQID"),
                    Some("2026-01-05T10:20:30.5"),
                ],
                vec![
                    Some("2"),
                    None,
                    Some("-0.5"),
                    None,
                    None,
                    Some("false"),
                    Some("2.5"),
                    None,
                    None,
                ],
            ],
        );
    }
    if q.contains("`five`") {
        let rows: Vec<Vec<Option<&str>>> = ["1", "2", "3", "4", "5"].iter().map(|n| vec![Some(*n)]).collect();
        return Reply::rows(&[("x", "INT64")], &rows);
    }
    if q.contains("`nested`") {
        return Reply::Rows {
            fields: json!([{"name": "r", "type": "RECORD", "mode": "REPEATED",
                            "fields": [{"name": "k", "type": "STRING"}, {"name": "n", "type": "INT64"}]}]),
            rows: vec![vec![json!([{"v": {"f": [{"v": "a"}, {"v": "1"}]}}])]],
        };
    }
    if q.contains("`endless`") {
        return Reply::EndlessPages;
    }
    if q.contains("`never`") {
        return Reply::NeverComplete;
    }
    if q.contains("`drip`") {
        return Reply::Drip {
            reply: Box::new(Reply::rows(&[("x", "INT64")], &vec![vec![Some("1")]; 200])),
            gap: Duration::from_millis(20),
        };
    }
    if q.contains("`wide`") {
        let big = "x".repeat(4096);
        return Reply::Rows {
            fields: json!([{"name": "x", "type": "STRING"}]),
            rows: vec![vec![json!(big)]; 1000],
        };
    }
    if q.contains("`garbage`") {
        return Reply::Raw {
            status: 200,
            body: "<html>not json</html>".into(),
        };
    }
    Reply::error(
        400,
        "invalidQuery",
        &format!("Syntax error: the fake cannot run `{q}`"),
    )
}

fn tables() -> Vec<Table> {
    let mut v = vec![Table::new("proj-1", "shop", "orders", &ORDERS)];
    let mut view = Table::new("proj-1", "shop", "recent", &[("id", "INTEGER")]);
    view.kind = "VIEW".into();
    v.push(view);
    for t in ["five", "endless", "never", "drip", "wide", "garbage"] {
        let ty = if t == "wide" { "STRING" } else { "INT64" };
        v.push(Table::new("proj-1", "shop", t, &[("x", ty)]));
    }
    v.push(Table::new("proj-1", "shop", "nested", &[("r", "RECORD")]));
    v.push(Table::new("proj-2", "web", "hits", &[("x", "INT64")]));
    v
}

fn script() -> Script {
    let mut s = Script::new(TOKEN, &["proj-1", "proj-2"], tables(), Arc::new(answer));
    // every listing takes several pages
    s.list_page = 1;
    s
}

fn settings(server: &FakeServer) -> Settings {
    Settings {
        api_root: server.root(),
        poll_initial: Duration::from_millis(5),
        poll_max: Duration::from_millis(20),
        ..Settings::default()
    }
}

fn connector(token: &str, settings: Settings) -> BigQueryConnector {
    let token = token.to_string();
    BigQueryConnector::new(
        Arc::new(move || Token::new(&token).ok_or_else(|| "no token".to_string())),
        settings,
    )
}

fn open(c: &BigQueryConnector, args: &[Arg]) -> Box<dyn Source> {
    c.open(FUNCTION, args).unwrap()
}

fn path(p: &[&str]) -> Vec<String> {
    p.iter().map(|s| s.to_string()).collect()
}

fn query(table: &str) -> RemoteQuery {
    RemoteQuery {
        table: path(&["proj-1", "shop", table]),
        ..Default::default()
    }
}

#[test]
fn the_token_goes_in_the_bearer_header_and_a_wrong_one_is_a_credentials_error() {
    let server = fake::start(script()).unwrap();
    let c = connector("ya29.wrong", settings(&server));
    let e = open(&c, &[]).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(!e.message.contains("ya29.wrong"), "{e}");
    let c = connector(TOKEN, settings(&server));
    let mut src = open(&c, &[]);
    assert!(!src.list(&[]).unwrap().is_empty());
    let seen = server.seen();
    assert_eq!(seen.signed.first(), Some(&false));
    assert!(seen.signed.iter().skip(1).all(|s| *s), "{seen:?}");
}

#[test]
fn navigation_lists_projects_datasets_and_tables_over_pages() {
    let server = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&server));
    let mut src = open(&c, &[]);
    let names = |v: Vec<bicraft_data::connect::NavEntry>| -> Vec<(String, String)> {
        v.into_iter().map(|e| (e.name, e.kind)).collect()
    };
    assert_eq!(
        names(src.list(&[]).unwrap()),
        vec![
            ("proj-1".into(), "Database".into()),
            ("proj-2".into(), "Database".into())
        ]
    );
    assert_eq!(
        names(src.list(&path(&["proj-2"])).unwrap()),
        vec![("web".into(), "Schema".into())]
    );
    let t = names(src.list(&path(&["proj-1", "shop"])).unwrap());
    assert!(t.contains(&("orders".into(), "Table".into())), "{t:?}");
    assert!(t.contains(&("recent".into(), "View".into())), "{t:?}");
    // each listing was read a page per item (list_page = 1), following nextPageToken
    let seen = server.seen();
    assert!(
        seen.requests
            .iter()
            .any(|(m, t)| m == "GET" && t.contains("/tables?") && t.contains("pageToken=l3")),
        "{:?}",
        seen.requests
    );
    let e = src.lookup(&[], "proj-1", None).unwrap().unwrap();
    assert!(!e.leaf);
    assert!(
        src.lookup(&path(&["proj-1"]), "shop", Some("Table"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn rows_are_typed_and_the_folded_query_runs_in_the_billing_project() {
    let server = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&server));
    let billing = Arg::Record(vec![("BillingProject".into(), Arg::Text("bill-9".into()))]);
    let mut src = open(&c, &[billing]);
    let cols = src.columns(&path(&["proj-1", "shop", "orders"])).unwrap();
    let types: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert_eq!(
        types,
        vec![
            RemoteType::Int64,
            RemoteType::Text,
            RemoteType::Decimal,
            RemoteType::Date,
            RemoteType::DateTimeZone,
            RemoteType::Logical,
            RemoteType::Double,
            RemoteType::Binary,
            RemoteType::DateTime,
        ]
    );
    let q = RemoteQuery {
        filter: vec![Pred::Compare {
            column: "id".into(),
            op: CmpOp::Ge,
            value: Literal::Int(1),
        }],
        ..query("orders")
    };
    let r = src.fetch(&q, 10).unwrap();
    assert_eq!(r.rows.len(), 2);
    let first = &r.rows[0];
    assert_eq!(first[0], RemoteValue::Int(1));
    assert_eq!(first[2], RemoteValue::Decimal("12.34".into()));
    assert_eq!(
        first[4],
        RemoteValue::DateTimeZone {
            year: 2023,
            month: 11,
            day: 14,
            millis: 80_000_125,
            offset_minutes: 0
        }
    );
    assert!(matches!(first[6], RemoteValue::Double(d) if d.is_nan()));
    assert_eq!(first[7], RemoteValue::Binary(vec![1, 2, 3]));
    assert_eq!(r.rows[1][1], RemoteValue::Null);
    let seen = server.seen();
    let (project, sql) = seen.queries.last().unwrap();
    assert_eq!(project, "bill-9");
    assert!(
        sql.ends_with("FROM `proj-1`.`shop`.`orders` WHERE `id` >= 1"),
        "{sql}"
    );
    // a nested repeated record loads as JSON text
    let r = src.fetch(&query("nested"), 10).unwrap();
    assert_eq!(r.rows[0][0], RemoteValue::Text(r#"[{"k":"a","n":1}]"#.into()));
    // without BillingProject, the first project listed pays
    let mut src = open(&c, &[]);
    src.fetch(&query("five"), 10).unwrap();
    assert_eq!(server.seen().queries.last().unwrap().0, "proj-1");
}

#[test]
fn a_job_is_polled_until_complete_and_read_page_by_page() {
    let mut s = script();
    s.pending = 3;
    s.page_rows = 2;
    let server = fake::start(s).unwrap();
    let c = connector(TOKEN, settings(&server));
    let mut src = open(&c, &[]);
    let mut chunks = 0;
    let mut got = Vec::new();
    src.fetch_chunked(&query("five"), 10, &mut |rows| {
        chunks += 1;
        got.extend(rows.rows);
        Ok(())
    })
    .unwrap();
    assert!(chunks >= 1);
    let want: Vec<Vec<RemoteValue>> = (1..=5).map(|n| vec![RemoteValue::Int(n)]).collect();
    assert_eq!(got, want);
    let seen = server.seen();
    let polls = seen
        .requests
        .iter()
        .filter(|(m, t)| m == "GET" && t.contains("/queries/job_"))
        .count();
    // three polls before completion, then two more pages
    assert_eq!(polls, 5, "{:?}", seen.requests);
    assert!(seen.requests.iter().any(|(_, t)| t.contains("pageToken=o4")));
    // the row cap stops a longer answer
    let e = src.fetch(&query("five"), 4).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
}

#[test]
fn api_errors_become_catchable_errors() {
    let server = fake::start(script()).unwrap();
    let c = connector(TOKEN, settings(&server));
    let mut src = open(&c, &[]);
    let e = src.columns(&path(&["proj-1", "shop", "missing"])).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("Not found: Table"), "{e}");
    let e = src
        .fetch(
            &RemoteQuery {
                limit: Some(1),
                ..query("recent")
            },
            10,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("Syntax error"), "{e}");
    let e = src.fetch(&query("garbage"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e}");
}

#[test]
fn hostile_answers_stop_at_their_bounds_fast() {
    let server = fake::start(script()).unwrap();
    // pages that never end: the page cap
    let c = connector(
        TOKEN,
        Settings {
            max_pages: 50,
            ..settings(&server)
        },
    );
    let started = Instant::now();
    let e = open(&c, &[]).fetch(&query("endless"), 1_000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    // a job that never completes, and an answer a byte at a time: the command timeout
    for table in ["never", "drip"] {
        let c = connector(
            TOKEN,
            Settings {
                command_timeout: Duration::from_millis(800),
                ..settings(&server)
            },
        );
        let started = Instant::now();
        let e = open(&c, &[]).fetch(&query(table), 1_000).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Network, "{table}: {e}");
        assert!(e.message.contains("CommandTimeout"), "{table}: {e}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{table}: {:?}",
            started.elapsed()
        );
    }
    // listings whose tokens never end: the page cap
    let mut s = script();
    s.endless_listing = true;
    let endless = fake::start(s).unwrap();
    let c = connector(
        TOKEN,
        Settings {
            max_pages: 30,
            ..settings(&endless)
        },
    );
    let e = open(&c, &[]).list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    // an answer larger than a response may be
    let c = connector(
        TOKEN,
        Settings {
            max_response_bytes: 256 << 10,
            ..settings(&server)
        },
    );
    let e = open(&c, &[]).fetch(&query("wide"), 10_000).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
}

#[test]
fn plain_http_goes_to_loopback_only() {
    let c = connector(
        TOKEN,
        Settings {
            api_root: "http://bigquery.example.com/bigquery/v2/".into(),
            ..Settings::default()
        },
    );
    assert!(c.open(FUNCTION, &[]).is_err());
}

/// A Microsoft Entra access token as the fake STS expects it: a JWT whose payload names the
/// tenant `tenant-1` (`{"tid":"tenant-1","aud":"api://bq"}`).
const ENTRA: &str = "eyJhbGciOiJSUzI1NiJ9.eyJ0aWQiOiJ0ZW5hbnQtMSIsImF1ZCI6ImFwaTovL2JxIn0.c2lnbmVk";
const AUDIENCE: &str = "//iam.googleapis.com/locations/global/workforcePools/bq-pool/providers/entra";

fn entra_script(audience: &str) -> Script {
    let mut s = script();
    s.sts = Some(fake::Sts {
        subject_token: ENTRA.into(),
        audience: audience.into(),
    });
    s
}

fn entra_connector(server: &FakeServer, entra: Option<&str>) -> BigQueryConnector {
    let entra = entra.map(str::to_string);
    connector(
        "ya29.unused-google-token",
        Settings {
            sts_url: server.sts_url(),
            ..settings(server)
        },
    )
    .with_entra(Arc::new(move || {
        entra
            .as_deref()
            .and_then(Token::new)
            .ok_or_else(|| "no Microsoft Entra token: sign in".to_string())
    }))
}

fn aad_args(billing: &str, audience: Option<&str>) -> Vec<Arg> {
    let mut args = vec![Arg::Text(billing.into())];
    if let Some(a) = audience {
        args.push(Arg::Record(vec![(
            "BYOID_AudienceUri".into(),
            Arg::Text(a.into()),
        )]));
    }
    args
}

#[test]
fn the_entra_token_is_exchanged_once_and_the_google_token_reads_the_navigator_and_a_table() {
    let server = fake::start(entra_script(AUDIENCE)).unwrap();
    let c = entra_connector(&server, Some(ENTRA));
    assert!(c.handles(FUNCTION_AAD));
    let mut src = c.open(FUNCTION_AAD, &aad_args("bill-7", Some(AUDIENCE))).unwrap();
    let projects: Vec<String> = src.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(projects, ["proj-1", "proj-2"]);
    let t: Vec<String> = src
        .list(&path(&["proj-1", "shop"]))
        .unwrap()
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert!(t.contains(&"five".to_string()), "{t:?}");
    let r = src.fetch(&query("five"), 10).unwrap();
    assert_eq!(r.rows.len(), 5);
    let seen = server.seen();
    // one exchange for the source, with RFC 8693's fields as Google's STS takes them
    assert_eq!(seen.exchanges.len(), 1, "{:?}", seen.requests);
    let (fields, authorization) = &seen.exchanges[0];
    assert!(!authorization, "the exchange carries no Authorization header");
    let field = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
    assert_eq!(
        field("grant_type"),
        "urn:ietf:params:oauth:grant-type:token-exchange"
    );
    assert_eq!(
        field("requested_token_type"),
        "urn:ietf:params:oauth:token-type:access_token"
    );
    assert_eq!(
        field("subject_token_type"),
        "urn:ietf:params:oauth:token-type:jwt"
    );
    assert_eq!(field("scope"), "https://www.googleapis.com/auth/cloud-platform");
    assert_eq!(field("audience"), AUDIENCE);
    assert_eq!(field("subject_token"), ENTRA);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(field("options")).unwrap(),
        json!({"userProject": "bill-7"})
    );
    // every API request carried the exchanged Google token, and the query ran in billingProject
    assert!(
        !seen.signed.is_empty() && seen.signed.iter().all(|s| *s),
        "{seen:?}"
    );
    assert_eq!(seen.queries.last().unwrap().0, "bill-7");
}

#[test]
fn without_an_audience_the_default_names_the_entra_tenant() {
    let server = fake::start(entra_script(&sts::default_audience("tenant-1"))).unwrap();
    let c = entra_connector(&server, Some(ENTRA));
    let mut src = c.open(FUNCTION_AAD, &aad_args("bill-7", None)).unwrap();
    src.list(&[]).unwrap();
    assert_eq!(
        server.seen().exchanges[0].0.get("audience").map(String::as_str),
        Some("//iam.googleapis.com/locations/global/workforcePools/powerquery-tenant-1/providers/azuread")
    );
}

#[test]
fn a_refused_exchange_is_a_credentials_error_that_names_neither_token() {
    // the STS trusts another provider: the exchange is refused, and no API request is sent
    let server = fake::start(entra_script(
        "//iam.googleapis.com/locations/global/workforcePools/other/providers/x",
    ))
    .unwrap();
    let c = entra_connector(&server, Some(ENTRA));
    let e = c
        .open(FUNCTION_AAD, &aad_args("bill-7", Some(AUDIENCE)))
        .unwrap()
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(
        e.message.contains("Security Token Service") && e.message.contains("invalid_target"),
        "{e}"
    );
    assert!(!e.message.contains(ENTRA) && !e.message.contains(TOKEN), "{e}");
    assert!(server.seen().requests.is_empty());
    // a token the STS cannot verify: refused, its text in no message
    let server = fake::start(entra_script(AUDIENCE)).unwrap();
    let c = entra_connector(&server, Some("eyJ.other-entra-token.sig"));
    let e = c
        .open(FUNCTION_AAD, &aad_args("bill-7", Some(AUDIENCE)))
        .unwrap()
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(
        e.message.contains("invalid_grant") && !e.message.contains("other-entra-token"),
        "{e}"
    );
}

#[test]
fn without_an_entra_credential_the_source_fails_before_any_request() {
    let server = fake::start(entra_script(AUDIENCE)).unwrap();
    let c = entra_connector(&server, None);
    let e = c
        .open(FUNCTION_AAD, &aad_args("bill-7", Some(AUDIENCE)))
        .unwrap()
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    let seen = server.seen();
    assert!(seen.requests.is_empty() && seen.exchanges.is_empty(), "{seen:?}");
    // the function's arguments are checked before anything else
    for bad in [
        vec![],
        vec![Arg::Null],
        vec![
            Arg::Text("b".into()),
            Arg::Record(vec![("BillingProject".into(), Arg::Text("b".into()))]),
        ],
        vec![
            Arg::Text("b".into()),
            Arg::Record(vec![(
                "BYOID_AudienceUri".into(),
                Arg::Text("https://evil.example/".into()),
            )]),
        ],
    ] {
        assert!(c.open(FUNCTION_AAD, &bad).is_err(), "{bad:?}");
    }
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// The sources of one question list the projects and describe a table once between them; the next question asks again.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let server = fake::start(script()).unwrap();
    told::a_question_describes_a_table_once(
        &|told, right| {
            let token = if right { TOKEN } else { "ya29.wrong" };
            open(&connector(token, settings(&server)).with_told(told), &[])
        },
        &["proj-1", "shop", "orders"],
        // (the rows of a query come in pages)
        &|| {
            server
                .seen()
                .requests
                .iter()
                .filter(|r| !r.1.contains("/queries/"))
                .count()
        },
    );
}

/// No `NaN` is equal to another there, and two are one key for the evaluator: such a join reads the tables.
#[test]
fn two_double_keys_are_not_joined_at_the_source() {
    let server = fake::start(script()).unwrap();
    let source = open(&connector(TOKEN, settings(&server)), &[]);
    assert!(!source.joins_types(RemoteType::Double, RemoteType::Double));
    assert!(source.joins_types(RemoteType::Int64, RemoteType::Double));
}

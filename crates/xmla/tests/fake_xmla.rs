//! The Analysis Services connector against the scripted fake XML for Analysis endpoint: the
//! credential sent, the database listing (`Discover`), a DAX statement's typed rowset
//! (`Execute`), the request's properties, a SOAP fault and an exception as data-source errors, a
//! refused credential, and the bounds that stop an answer too large, never ending or silent.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteType, RemoteValue, Source};
use bicraft_xmla::fake::{self, FakeServer, Reply, Request, Script};
use bicraft_xmla::{Credential, Secret, Settings, XmlaConnector};

const USER: &str = "analyst";
const PASSWORD: &str = "fake-xmla-password";
const DAX: &str = "EVALUATE SUMMARIZECOLUMNS('Sales'[Region], \"Total\", [Total])";

fn answer(r: &Request) -> Reply {
    if r.method == "Discover" && r.request_type == "DBSCHEMA_CATALOGS" {
        return Reply::rowset(
            &[("CATALOG_NAME", "xsd:string"), ("DESCRIPTION", "xsd:string")],
            &[vec!["Sales", ""], vec!["Finance & Risk", "x"]],
        );
    }
    if r.method != "Execute" || r.property("Format") != "Tabular" || r.property("Catalog") != "Sales" {
        return Reply::Fault {
            code: 1,
            text: format!("the fake cannot answer {r:?}"),
        };
    }
    match r.statement.as_str() {
        DAX => Reply::Rowset {
            columns: vec![
                ("Sales[Region]".into(), Some("xsd:string".into())),
                ("[Total]".into(), Some("xsd:double".into())),
                ("[Count]".into(), Some("xsd:long".into())),
                ("[Amount]".into(), Some("xsd:decimal".into())),
                ("Sales[At]".into(), Some("xsd:dateTime".into())),
                ("Sales[Ok]".into(), Some("xsd:boolean".into())),
            ],
            rows: vec![
                vec![
                    Some("Nord <&> Est".into()),
                    Some("1.5E3".into()),
                    Some("9007199254740993".into()),
                    Some("12.3400".into()),
                    Some("2026-01-05T10:20:30.125".into()),
                    Some("true".into()),
                ],
                vec![None, Some("-INF".into()), None, None, None, Some("false".into())],
            ],
        },
        "EVALUATE bad" => Reply::Fault {
            code: 3_238_658_052,
            text: "Query (1, 10) The syntax for 'bad' is incorrect.".into(),
        },
        "EVALUATE gone" => Reply::Exception {
            text: "The 'gone' table was not found.".into(),
        },
        "EVALUATE endless" => Reply::Endless {
            columns: vec![("[x]".into(), Some("xsd:long".into()))],
            row: vec![Some("1".into())],
        },
        "EVALUATE stall" => Reply::Stall,
        "EVALUATE html" => Reply::Raw {
            status: 500,
            body: "<html>Internal Server Error</html>".into(),
        },
        _ => Reply::Fault {
            code: 2,
            text: "unknown statement".into(),
        },
    }
}

fn server() -> FakeServer {
    fake::start(Script::basic(USER, PASSWORD, Arc::new(answer))).unwrap()
}

fn connector(credential: Credential, settings: Settings) -> XmlaConnector {
    XmlaConnector::new(
        Arc::new(move |_: &str| Ok(credential.clone())),
        Settings {
            encrypt: false,
            ..settings
        },
    )
}

fn basic() -> Credential {
    Credential::basic(USER, PASSWORD).unwrap()
}

fn query_source(c: &XmlaConnector, url: &str, statement: &str, timeout_ms: Option<i64>) -> Box<dyn Source> {
    let mut opts = vec![("Query".to_string(), Arg::Text(statement.into()))];
    if let Some(ms) = timeout_ms {
        opts.push(("CommandTimeout".into(), Arg::Duration(ms)));
    }
    c.open(
        "AnalysisServices.Database",
        &[
            Arg::Text(url.into()),
            Arg::Text("Sales".into()),
            Arg::Record(opts),
        ],
    )
    .unwrap()
}

fn whole() -> RemoteQuery {
    RemoteQuery::default()
}

#[test]
fn databases_are_listed_with_basic_sign_in() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let mut src = c
        .open("AnalysisServices.Databases", &[Arg::Text(srv.url())])
        .unwrap();
    assert!(srv.seen().is_empty(), "open reaches no server");
    let names: Vec<String> = src.list(&[]).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["Sales", "Finance & Risk"]);
    let seen = srv.seen();
    let [s] = seen.as_slice() else { panic!("{seen:?}") };
    assert!(s.authorized && s.path == "/olap/msmdpump.dll", "{s:?}");
    assert_eq!(
        s.request.soap_action,
        "\"urn:schemas-microsoft-com:xml-analysis:Discover\""
    );
    // clear text XML both ways ([MS-SSAS] 2.1.2)
    assert_eq!(s.request.negotiation, "0,0,0,0,0");
    // a database's cubes are not listed
    let e = src.list(&["Sales".to_string()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("Query"), "{e:?}");
}

#[test]
fn a_dax_statement_gives_a_typed_rowset() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let mut src = query_source(&c, &srv.url(), DAX, Some(90_000));
    assert!(src.root_is_table());
    let cols = src.columns(&[]).unwrap();
    let types: Vec<(&str, RemoteType)> = cols.iter().map(|c| (c.name.as_str(), c.ty)).collect();
    assert_eq!(
        types,
        [
            ("Sales[Region]", RemoteType::Text),
            ("[Total]", RemoteType::Double),
            ("[Count]", RemoteType::Int64),
            ("[Amount]", RemoteType::Decimal),
            ("Sales[At]", RemoteType::DateTime),
            ("Sales[Ok]", RemoteType::Logical),
        ]
    );
    let rows = src.fetch(&whole(), 100).unwrap();
    assert_eq!(rows.columns, cols);
    assert_eq!(
        rows.rows[0],
        [
            RemoteValue::Text("Nord <&> Est".into()),
            RemoteValue::Double(1500.0),
            RemoteValue::Int(9_007_199_254_740_993),
            RemoteValue::Decimal("12.3400".into()),
            RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: 37_230_125
            },
            RemoteValue::Logical(true),
        ]
    );
    assert_eq!(rows.rows[1][0], RemoteValue::Null);
    assert_eq!(rows.rows[1][1], RemoteValue::Double(f64::NEG_INFINITY));
    let seen = srv.seen();
    // the columns asked once (schema only), then the rows
    let contents: Vec<&str> = seen.iter().map(|s| s.request.property("Content")).collect();
    assert_eq!(contents, ["Schema", "SchemaData"]);
    assert!(
        seen.iter()
            .all(|s| s.request.statement == DAX && s.request.property("Timeout") == "90")
    );
    assert_eq!(src.native(&whole()).unwrap().as_deref(), Some(DAX));
    assert!(
        src.fetch(&whole(), 1)
            .is_err_and(|e| e.kind == ConnectErrorKind::Limit)
    );
}

#[test]
fn faults_and_exceptions_are_data_source_errors() {
    let srv = server();
    let c = connector(basic(), Settings::default());
    let e = query_source(&c, &srv.url(), "EVALUATE bad", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("The syntax for 'bad' is incorrect"), "{e:?}");
    let e = query_source(&c, &srv.url(), "EVALUATE gone", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("'gone' table was not found"), "{e:?}");
    // an error page that is not a SOAP fault is the network's
    let e = query_source(&c, &srv.url(), "EVALUATE html", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
}

#[test]
fn a_refused_or_missing_credential_is_a_credentials_error() {
    let srv = server();
    for credential in [
        Credential::basic(USER, "wrong").unwrap(),
        Credential::Anonymous,
        Credential::Token(Secret::token("not-a-token").unwrap()),
    ] {
        let c = connector(credential, Settings::default());
        let e = query_source(&c, &srv.url(), DAX, None)
            .fetch(&whole(), 10)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(
            !e.message.contains("wrong") && !e.message.contains("not-a-token"),
            "{e:?}"
        );
    }
    assert!(srv.seen().iter().all(|s| !s.authorized));
    // none at all: no request is sent
    let none = XmlaConnector::new(
        Arc::new(|_: &str| Err("no credentials".into())),
        Settings::default(),
    );
    let n = srv.seen().len();
    let e = query_source(&none, &srv.url(), DAX, None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    // a password is never sent over plain HTTP
    let plain = srv.url().replacen("https://", "http://", 1);
    let c = connector(basic(), Settings::default());
    let e = query_source(&c, &plain, DAX, None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("HTTPS"), "{e:?}");
    assert_eq!(srv.seen().len(), n);
    // a bearer token the endpoint expects is let in
    let tok = fake::start(Script::bearer("eyJ.fake.token", Arc::new(answer))).unwrap();
    let c = connector(
        Credential::Token(Secret::token("eyJ.fake.token").unwrap()),
        Settings::default(),
    );
    assert_eq!(
        query_source(&c, &tok.url(), DAX, None)
            .fetch(&whole(), 10)
            .unwrap()
            .rows
            .len(),
        2
    );
}

#[test]
fn answers_are_bounded() {
    let srv = server();
    // too many bytes: an answer that never ends stops at the byte cap
    let c = connector(
        basic(),
        Settings {
            max_response_bytes: 1 << 20,
            ..Settings::default()
        },
    );
    let t = Instant::now();
    let e = query_source(&c, &srv.url(), "EVALUATE endless", None)
        .fetch(&whole(), usize::MAX)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(30));
    // silence: the command timeout ends the request
    let c = connector(
        basic(),
        Settings {
            command_timeout: Duration::from_secs(2),
            ..Settings::default()
        },
    );
    let t = Instant::now();
    let e = query_source(&c, &srv.url(), "EVALUATE stall", None)
        .fetch(&whole(), 10)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
    assert!(e.message.contains("timeout"), "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(30));
}

//! The Azure Data Explorer connector against the scripted fake Kusto REST server: the bearer
//! token, navigation, types, folded KQL, a query argument, request properties, errors (HTTP,
//! partial failures, errors among the rows), and the bounds that stop an answer that never ends
//! or arrives a byte at a time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    AggFn, Aggregate, Arg, CmpOp, ConnectErrorKind, Connector, Grouping, Literal, Pred, RemoteQuery,
    RemoteType, RemoteValue, SortKey, Source,
};
use bicraft_kusto::fake::{self, FakeServer, Reply, Script};
use bicraft_kusto::{KustoConnector, Settings, Token};
use serde_json::{Value, json};

const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJub25lIn0.fake-kusto-token";

const COLS: [(&str, &str); 9] = [
    ("id", "long"),
    ("n", "int"),
    ("name", "string"),
    ("amount", "decimal"),
    ("at", "datetime"),
    ("ok", "bool"),
    ("f", "real"),
    ("span", "timespan"),
    ("bag", "dynamic"),
];

fn rows() -> Vec<Vec<Value>> {
    vec![
        vec![
            json!(9_007_199_254_740_993_i64),
            json!(7),
            json!("a"),
            json!("12.3400"),
            json!("2026-01-05T10:20:30.1250000Z"),
            json!(true),
            json!("NaN"),
            json!("1.02:03:04.5000000"),
            json!({"k": [1, 2]}),
        ],
        vec![
            Value::Null,
            Value::Null,
            json!(""),
            Value::Null,
            Value::Null,
            json!(false),
            json!(-0.5),
            Value::Null,
            Value::Null,
        ],
    ]
}

fn answer(db: &str, q: &str, mgmt: bool) -> Reply {
    if mgmt && q == ".show databases" {
        return Reply::rows(
            &[("DatabaseName", "string"), ("PrettyName", "string")],
            &[vec![json!("Shop"), json!("")], vec![json!("Logs"), json!("")]],
        );
    }
    if mgmt && q == ".show tables" && db == "Shop" {
        return Reply::rows(
            &[
                ("TableName", "string"),
                ("DatabaseName", "string"),
                ("Folder", "string"),
            ],
            &[
                vec![json!("Orders"), json!("Shop"), json!("")],
                vec![json!("Big Table"), json!("Shop"), json!("x")],
            ],
        );
    }
    if mgmt {
        return Reply::error("BadRequest", &format!("the fake cannot run `{q}`"));
    }
    // the set statements of AdditionalSetStatements come first
    let q = q.strip_prefix("set query_datascope=hotcache;\n").unwrap_or(q);
    if q == "['Orders']\n| take 0" || q == "Orders | where id > 0\n| take 0" {
        return Reply::rows(&COLS, &[]);
    }
    if q.starts_with("['Orders']") || q.starts_with("Orders | where id > 0") {
        return Reply::rows(&COLS, &rows());
    }
    if q.ends_with("| take 0") && !q.contains("['missing']") {
        return Reply::rows(&[("x", "long")], &[]);
    }
    if q.contains("['progressive']") {
        return Reply::Progressive {
            columns: vec![("x".into(), "long".into())],
            rows: vec![vec![json!(1)], vec![json!(2)], vec![json!(3)]],
        };
    }
    if q.contains("['missing']") {
        return Reply::error(
            "General_BadRequest",
            "Semantic error: 'missing' could not be resolved.",
        );
    }
    if q.contains("['partial']") {
        return Reply::Partial {
            columns: vec![("x".into(), "long".into())],
            rows: vec![vec![json!(1)]],
            code: "LimitsExceeded".into(),
            message: "Query result set has exceeded the internal record count limit (E_QUERY_RESULT_SET_TOO_LARGE).".into(),
        };
    }
    if q.contains("['broken']") {
        return Reply::Broken {
            columns: vec![("x".into(), "long".into())],
            rows: vec![vec![json!(1)]],
            code: "Internal".into(),
            message: "the node running the query went away".into(),
        };
    }
    if q.contains("['endless']") {
        return Reply::Endless {
            columns: vec![("x".into(), "long".into())],
            row: vec![json!(7)],
        };
    }
    if q.contains("['drip']") {
        return Reply::Drip {
            reply: Box::new(Reply::rows(&[("x", "long")], &vec![vec![json!(1)]; 200])),
            gap: Duration::from_millis(20),
        };
    }
    if q.contains("['wide']") {
        return Reply::rows(&[("x", "string")], &vec![vec![json!("x".repeat(4096))]; 1000]);
    }
    Reply::error("General_BadRequest", &format!("the fake cannot run `{q}`"))
}

fn server() -> FakeServer {
    fake::start(Script::new(TOKEN, Arc::new(answer))).unwrap()
}

fn plain() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn connector(token: &str, settings: Settings) -> KustoConnector {
    let token = token.to_string();
    KustoConnector::new(Arc::new(move |_key: &str| Token::new(&token)), settings)
}

fn open(c: &KustoConnector, srv: &FakeServer, function: &str, extra: Vec<Arg>) -> Box<dyn Source> {
    let mut args = vec![Arg::Text(format!("http://{}/", srv.cluster()))];
    args.extend(extra);
    c.open(function, &args).unwrap()
}

fn table(name: &str) -> RemoteQuery {
    RemoteQuery {
        table: vec!["Shop".into(), name.into()],
        ..Default::default()
    }
}

#[test]
fn bearer_token_navigation_and_every_type() {
    let srv = server();
    let c = connector(TOKEN, plain());
    let mut root = open(&c, &srv, "AzureDataExplorer.Databases", vec![]);
    let dbs = root.list(&[]).unwrap();
    assert_eq!(
        dbs.iter()
            .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
            .collect::<Vec<_>>(),
        [("Shop", "Database", false), ("Logs", "Database", false)]
    );
    let tables = root.list(&["Shop".into()]).unwrap();
    assert_eq!(
        tables.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Orders", "Big Table"]
    );
    let cols = root.columns(&["Shop".into(), "Orders".into()]).unwrap();
    let tys: Vec<RemoteType> = cols.iter().map(|c| c.ty).collect();
    assert_eq!(
        tys,
        [
            RemoteType::Int64,
            RemoteType::Int32,
            RemoteType::Text,
            RemoteType::Decimal,
            RemoteType::DateTime,
            RemoteType::Logical,
            RemoteType::Double,
            RemoteType::Text,
            RemoteType::Text
        ]
    );
    let got = root.fetch(&table("Orders"), 10).unwrap();
    assert_eq!(got.rows.len(), 2);
    let r0 = &got.rows[0];
    assert_eq!(r0[0], RemoteValue::Int(9_007_199_254_740_993));
    assert_eq!(r0[3], RemoteValue::Decimal("12.3400".into()));
    assert_eq!(
        r0[4],
        RemoteValue::DateTime {
            year: 2026,
            month: 1,
            day: 5,
            millis: 37_230_125
        }
    );
    assert!(matches!(r0[6], RemoteValue::Double(x) if x.is_nan()));
    assert_eq!(r0[7], RemoteValue::Text("1.02:03:04.5000000".into()));
    assert_eq!(r0[8], RemoteValue::Text("{\"k\":[1,2]}".into()));
    assert_eq!(got.rows[1][0], RemoteValue::Null);
    assert_eq!(got.rows[1][2], RemoteValue::Text(String::new()));
    let e = root.fetch(&table("Orders"), 1).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");

    let seen = srv.seen();
    assert!(seen.requests.iter().all(|r| r.authorized), "{seen:?}");
    let mgmt: Vec<_> = seen
        .requests
        .iter()
        .filter(|r| r.path == "/v1/rest/mgmt")
        .collect();
    assert_eq!(mgmt.len(), 2, "the listings are cached: {seen:?}");
    assert!(mgmt[0].db.is_empty() && mgmt[1].db == "Shop");
    assert!(
        seen.requests
            .iter()
            .filter(|r| r.path == "/v2/rest/query")
            .all(|r| r.db == "Shop")
    );
    assert!(seen.requests.iter().all(|r| r.request_id.starts_with("bicraft;")));
}

#[test]
fn folds_kql_a_query_argument_and_options() {
    let srv = server();
    let c = connector(TOKEN, plain());
    let opts = Arg::Record(vec![
        ("MaxRows".into(), Arg::Number(500.0)),
        ("NoTruncate".into(), Arg::Null),
        (
            "AdditionalSetStatements".into(),
            Arg::Text("set query_datascope=hotcache".into()),
        ),
        ("Timeout".into(), Arg::Duration(90_000)),
        ("ClientRequestIdPrefix".into(), Arg::Text("PowerBI;".into())),
    ]);
    let mut db = open(
        &c,
        &srv,
        "Kusto.Contents",
        vec![Arg::Text("Shop".into()), Arg::Null, opts],
    );
    assert_eq!(
        db.list(&[])
            .unwrap()
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>(),
        ["Orders", "Big Table"]
    );
    let q = RemoteQuery {
        table: vec!["Orders".into()],
        columns: Some(vec!["name".into(), "id".into()]),
        filter: vec![Pred::Compare {
            column: "name".into(),
            op: CmpOp::Eq,
            value: Literal::Text("a".into()),
        }],
        sort: vec![SortKey {
            column: "id".into(),
            descending: false,
        }],
        limit: Some(5),
        ..Default::default()
    };
    let text = db.native(&q).unwrap().unwrap();
    assert_eq!(
        text,
        "set query_datascope=hotcache;\n['Orders']\n| where ['name'] == 'a'\n| top 5 by ['id'] asc nulls first\n| project ['name'], ['id']"
    );
    db.fetch(&q, 10).unwrap();
    let last = srv.seen().requests.last().cloned().unwrap();
    assert_eq!(last.csl, text);
    let props: Value = serde_json::from_str(&last.properties).unwrap();
    assert_eq!(props["Options"]["truncationmaxrecords"], 500, "{props}");
    assert_eq!(props["Options"]["servertimeout"], "00:01:30", "{props}");
    assert!(props["Options"].get("notruncation").is_none(), "{props}");
    assert!(last.request_id.starts_with("PowerBI;bicraft;"), "{last:?}");

    // a query argument is the table, the later steps run over it
    let mut native = open(
        &c,
        &srv,
        "AzureDataExplorer.Contents",
        vec![
            Arg::Text("Shop".into()),
            Arg::Text("Orders | where id > 0".into()),
        ],
    );
    assert!(native.root_is_table() && native.root_folds());
    let grouped = RemoteQuery {
        group: Some(Grouping {
            keys: vec!["ok".into()],
            aggregates: vec![Aggregate {
                name: "total".into(),
                function: AggFn::Sum("id".into()),
            }],
        }),
        ..Default::default()
    };
    let text = native.native(&grouped).unwrap().unwrap();
    assert!(
        text.starts_with("Orders | where id > 0\n| summarize ['bicraft_kusto_a0'] = sum(['id'])"),
        "{text}"
    );
    let all = native.fetch(&RemoteQuery::default(), 10).unwrap();
    assert_eq!(all.rows.len(), 2);
}

#[test]
fn token_and_service_errors() {
    let srv = server();
    let wrong = connector("not-the-token", plain());
    let e = open(&wrong, &srv, "AzureDataExplorer.Databases", vec![])
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");
    assert!(
        e.message.contains("Unauthorized") && !e.message.contains("not-the-token"),
        "{e}"
    );
    let none = KustoConnector::new(Arc::new(|_| Err("no token for this cluster".into())), plain());
    let e = open(&none, &srv, "AzureDataExplorer.Databases", vec![])
        .list(&[])
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e}");

    let c = connector(TOKEN, plain());
    let mut root = open(&c, &srv, "AzureDataExplorer.Databases", vec![]);
    let e = root.columns(&["Shop".into(), "missing".into()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(e.message.contains("could not be resolved"), "{e}");
    let e = root.fetch(&table("partial"), 10).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e}");
    assert!(
        e.message.contains("E_QUERY_RESULT_SET_TOO_LARGE") || e.message.contains("MaxRows"),
        "{e}"
    );
    let e = root.fetch(&table("broken"), 10).unwrap_err();
    assert!(e.message.contains("Internal"), "{e}");
    let p = root.fetch(&table("progressive"), 10).unwrap();
    assert_eq!(p.rows.len(), 3);
    // the default is HTTPS: the fake speaks plain HTTP, so the token is never sent in clear
    let tls = connector(TOKEN, Settings::default());
    let before = srv.seen().requests.len();
    assert!(
        open(&tls, &srv, "AzureDataExplorer.Databases", vec![])
            .list(&[])
            .is_err()
    );
    assert_eq!(srv.seen().requests.len(), before);
}

#[test]
fn hostile_answers_are_bounded() {
    let srv = server();
    let c = connector(TOKEN, plain());
    // rows that never end stop at the row cap
    let started = Instant::now();
    let e = open(&c, &srv, "AzureDataExplorer.Databases", vec![])
        .fetch(&table("endless"), 1000)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e}");
    assert!(started.elapsed() < Duration::from_secs(10));
    // … and at the byte cap when no row cap is near
    let small = connector(
        TOKEN,
        Settings {
            max_response_bytes: 64 << 10,
            ..plain()
        },
    );
    for t in ["endless", "wide"] {
        let e = open(&small, &srv, "AzureDataExplorer.Databases", vec![])
            .fetch(&table(t), usize::MAX)
            .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Limit, "{t}: {e}");
    }
    // an answer sent a byte at a time stops at the command timeout
    let slow = connector(
        TOKEN,
        Settings {
            command_timeout: Duration::from_secs(1),
            ..plain()
        },
    );
    let started = Instant::now();
    let e = open(&slow, &srv, "AzureDataExplorer.Databases", vec![])
        .fetch(&table("drip"), 1000)
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e}");
    assert!(e.message.contains("timeout"), "{e}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

/// `AzureDataExplorer.KqlDatabase(queryUri, database)`, a Fabric KQL database: the database's
/// tables, then a table read with the database's name on every query.
#[test]
fn kql_database_reads_a_fabric_kql_database_by_its_query_uri() {
    let srv = server();
    let c = connector(TOKEN, plain());
    // the evaluator hands the call to the connector that claims it
    assert!(c.handles(bicraft_kusto::KQL_DATABASE));
    let mut db = open(
        &c,
        &srv,
        bicraft_kusto::KQL_DATABASE,
        vec![Arg::Text("Shop".into())],
    );
    let tables = db.list(&[]).unwrap();
    assert_eq!(
        tables.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["Orders", "Big Table"]
    );
    let rows = db
        .fetch(
            &RemoteQuery {
                table: vec!["Orders".into()],
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(rows.rows.len(), 2);
    let seen = srv.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.db == "Shop"),
        "{seen:?}"
    );
}

/// A query nobody waits for any more is cancelled on its cluster, by its own id; one that ends by itself is not.
#[test]
fn a_query_given_up_is_cancelled_at_the_cluster() {
    let slow = |db: &str, q: &str, mgmt: bool| {
        if q.contains("slow") {
            std::thread::sleep(Duration::from_secs(3));
        }
        answer(db, q, mgmt)
    };
    let srv = fake::start(Script::new(TOKEN, Arc::new(slow))).unwrap();
    let c = connector(TOKEN, plain());
    let prefix = Arg::Record(vec![("ClientRequestIdPrefix".into(), Arg::Text("a\"b;".into()))]);
    let args = vec![Arg::Text("Shop".into()), Arg::Null, prefix];
    let read = |q: &RemoteQuery| open(&c, &srv, "AzureDataExplorer.Contents", args.clone()).fetch(q, 10);
    let orders = RemoteQuery {
        table: vec!["Orders".into()],
        ..Default::default()
    };
    read(&orders).unwrap();
    let cancels = || {
        let seen = srv.seen().requests;
        let of = |q: &fake::Request| q.csl.starts_with(".cancel").then(|| q.csl.clone());
        (seen.iter().filter_map(of).collect::<Vec<_>>(), seen)
    };
    assert_eq!(cancels().0, [""; 0]);
    let q = RemoteQuery {
        filter: vec![Pred::Compare {
            column: "name".into(),
            op: CmpOp::Eq,
            value: Literal::Text("slow".into()),
        }],
        ..orders
    };
    let (r, on) = bicraft_data::wire::fake::cancelled_after(Duration::from_millis(300), || read(&q));
    assert!(r.is_err() && on < Duration::from_secs(2), "{on:?} {r:?}");
    let (sent, seen) = cancels();
    let id = &seen
        .iter()
        .find(|q| q.path.contains("query") && q.csl.contains("slow"))
        .unwrap()
        .request_id;
    assert!(id.starts_with("a\"b;bicraft;"), "{id}");
    assert_eq!(sent, [format!(".cancel query \"{}\"", id.replace('"', "\\\""))]);
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// The sources of one question describe a table once between them; the next question asks again.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let srv = server();
    told::a_question_describes_a_table_once(
        &|told, right| {
            let token = if right { TOKEN } else { "ey.not-the-token" };
            let c = connector(token, plain()).with_told(told);
            open(&c, &srv, "AzureDataExplorer.Databases", vec![])
        },
        &["Shop", "Orders"],
        &|| srv.seen().requests.len(),
    );
}

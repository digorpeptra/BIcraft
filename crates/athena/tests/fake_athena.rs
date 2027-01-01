//! The Amazon Athena connector against the fake endpoint of `bicraft_athena::fake`, which checks
//! every request's AWS Signature Version 4: navigation (catalogs, databases, tables and views,
//! paged), a query read across result pages with its columns typed, a failed query's reason, a
//! refused secret, the bounds on polls and pages, and secrets kept out of every error. The DSN is
//! an `odbc.ini` written for each test.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bicraft_athena::fake::{self, Catalog, Column, FakeServer, Hostile, Script, Table};
use bicraft_athena::{AccessKey, AthenaConnector, FUNCTION, Settings};
use bicraft_data::connect::{
    Arg, CmpOp, ConnectErrorKind, Connector, Literal, Pred, RemoteQuery, RemoteType, RemoteValue, Source,
};

const KEY_ID: &str = "AKIAFAKEATHENA00001";
const SECRET: &str = "fake/athena+secret=for-tests";

fn s(t: &str) -> Option<String> {
    Some(t.to_string())
}

fn sales() -> Vec<Catalog> {
    let orders = Table {
        name: "orders".into(),
        columns: vec![
            Column::new("id", "bigint"),
            Column::typed("customer", "string", "varchar"),
            Column::typed("amount", "decimal(10,2)", "decimal"),
            Column::new("day", "date"),
            Column::new("paid", "boolean"),
            Column::typed("tags", "array<string>", "array(varchar)"),
        ],
        rows: (1..=5)
            .map(|i| {
                vec![
                    s(&i.to_string()),
                    if i == 3 { None } else { s(&format!("c{i}")) },
                    s(&format!("{i}.50")),
                    s(&format!("2026-12-0{i}")),
                    s(if i % 2 == 0 { "true" } else { "false" }),
                    s("[a, b]"),
                ]
            })
            .collect(),
        fails: None,
        view: false,
    };
    let recent = Table {
        name: "recent".into(),
        view: true,
        columns: vec![
            Column::new("id", "bigint"),
            Column::typed("raw", "binary", "varbinary"),
        ],
        rows: vec![vec![s("7"), s("AA==")]],
        ..Table::default()
    };
    let broken = Table {
        name: "broken".into(),
        columns: vec![Column::new("id", "bigint")],
        fails: Some(format!("HIVE_BAD_DATA: bad row near {SECRET}")),
        ..Table::default()
    };
    vec![
        (
            "AwsDataCatalog".into(),
            vec![
                ("sales".into(), vec![orders, recent, broken]),
                ("logs".into(), Vec::new()),
            ],
        ),
        ("lake".into(), Vec::new()),
    ]
}

/// A unique `odbc.ini` with the DSN `Sales` on `srv`, its access key `secret`.
fn odbc_ini(srv: &FakeServer, secret: &str) -> tempdir::TempPath {
    let path = tempdir::TempPath::new("athena", "odbc.ini");
    let text = format!(
        "[ODBC Data Sources]\nSales=Amazon Athena ODBC (x64)\n\n[Sales]\nAwsRegion=us-east-1\nWorkgroup=analysts\n\
         S3OutputLocation=s3://results/bicraft/\nAuthenticationType=IAM Credentials\nUID={KEY_ID}\nPWD={secret}\n\
         EndpointOverride={}\n",
        srv.endpoint()
    );
    std::fs::write(&path, text).unwrap();
    path
}

fn settings(ini: &Path) -> Settings {
    Settings {
        encrypt: false,
        odbc_ini: Some(ini.to_path_buf()),
        poll_interval: Duration::from_millis(1),
        max_poll_interval: Duration::from_millis(5),
        query_timeout: Duration::from_secs(5),
        ..Settings::default()
    }
}

/// A source over `script`'s endpoint, the DSN holding `dsn_secret`, the caller's key `given`.
fn open(script: Script, dsn_secret: &str, given: Option<AccessKey>) -> (FakeServer, Box<dyn Source>) {
    let srv = fake::start(script).unwrap();
    let ini = odbc_ini(&srv, dsn_secret);
    let c = AthenaConnector::new(Arc::new(move |_: &str| Ok(given.clone())), settings(&ini));
    let source = c.open(FUNCTION, &[Arg::Text("Sales".into())]).unwrap();
    (srv, source)
}

fn table(t: &str) -> Vec<String> {
    vec!["AwsDataCatalog".into(), "sales".into(), t.into()]
}

#[test]
fn navigation_lists_catalogs_databases_and_tables_page_by_page() {
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.page_size = 1;
    let (srv, mut src) = open(script, SECRET, None);
    let catalogs = src.list(&[]).unwrap();
    assert_eq!(
        catalogs
            .iter()
            .map(|e| (e.name.as_str(), e.kind.as_str()))
            .collect::<Vec<_>>(),
        [("AwsDataCatalog", "Database"), ("lake", "Database")]
    );
    let dbs = src.list(&["AwsDataCatalog".into()]).unwrap();
    assert_eq!(
        dbs.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["sales", "logs"]
    );
    assert!(dbs.iter().all(|e| e.kind == "Schema" && !e.leaf));
    let tables = src.list(&["AwsDataCatalog".into(), "sales".into()]).unwrap();
    assert_eq!(
        tables
            .iter()
            .map(|e| (e.name.as_str(), e.kind.as_str(), e.leaf))
            .collect::<Vec<_>>(),
        [
            ("orders", "Table", true),
            ("recent", "View", true),
            ("broken", "Table", true)
        ]
    );
    let seen = srv.seen();
    // one page per item, each signed for the DSN's region and sent to its workgroup
    assert!(seen.count("ListDataCatalogs") >= 2 && seen.count("ListTableMetadata") >= 3);
    assert!(
        seen.requests
            .iter()
            .all(|r| r.authorized && r.region == "us-east-1")
    );
    assert!(seen.requests.iter().all(|r| r.body["WorkGroup"] == "analysts"));
    let cols = src.columns(&table("orders")).unwrap();
    assert_eq!(cols.first().map(|c| c.ty), Some(RemoteType::Int64));
    assert!(
        src.list(&["AwsDataCatalog".into(), "sales".into(), "orders".into()])
            .is_err()
    );
}

#[test]
fn a_query_reads_every_result_page_typed() {
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.result_page_size = 2;
    script.running_polls = 3;
    let (srv, mut src) = open(script, SECRET, None);
    let q = RemoteQuery {
        table: table("orders"),
        columns: Some(
            ["id", "customer", "amount", "day", "paid"]
                .map(String::from)
                .to_vec(),
        ),
        ..RemoteQuery::default()
    };
    let rows = src.fetch(&q, 100).unwrap();
    // the header row is not a row; five rows over three pages
    assert_eq!(rows.rows.len(), 5);
    assert_eq!(
        rows.rows.first().unwrap(),
        &vec![
            RemoteValue::Int(1),
            RemoteValue::Text("c1".into()),
            RemoteValue::Decimal("1.50".into()),
            RemoteValue::Date {
                year: 2026,
                month: 12,
                day: 1
            },
            RemoteValue::Logical(false),
        ]
    );
    assert_eq!(rows.rows.get(2).and_then(|r| r.get(1)), Some(&RemoteValue::Null));
    let seen = srv.seen();
    assert!(seen.count("GetQueryResults") >= 3);
    assert!(seen.count("GetQueryExecution") > 3);
    let start = seen
        .requests
        .iter()
        .find(|r| r.operation == "StartQueryExecution")
        .unwrap();
    assert_eq!(
        start.body["ResultConfiguration"]["OutputLocation"],
        "s3://results/bicraft/"
    );
    assert_eq!(start.body["QueryExecutionContext"]["Database"], "sales");
    // a filter and a row limit fold into the SELECT
    let q = RemoteQuery {
        filter: vec![Pred::Compare {
            column: "id".into(),
            op: CmpOp::Gt,
            value: Literal::Int(1),
        }],
        limit: Some(2),
        ..q
    };
    let rows = src.fetch(&q, 100).unwrap();
    assert_eq!(rows.rows.len(), 2);
    let sql = srv.seen().queries.last().cloned().unwrap();
    assert!(
        sql.contains("WHERE \"id\" > 1") && sql.ends_with("LIMIT 2"),
        "{sql}"
    );
    // more rows than allowed: a limit error
    let all = RemoteQuery {
        limit: None,
        filter: Vec::new(),
        ..q
    };
    assert_eq!(src.fetch(&all, 4).unwrap_err().kind, ConnectErrorKind::Limit);
}

#[test]
fn an_unread_type_is_refused_by_name() {
    let (_srv, mut src) = open(Script::new(KEY_ID, SECRET, sales()), SECRET, None);
    let e = src
        .fetch(
            &RemoteQuery {
                table: table("orders"),
                ..RemoteQuery::default()
            },
            100,
        )
        .unwrap_err();
    assert!(
        e.message.contains("`tags`") && e.message.contains("array(varchar)"),
        "{}",
        e.message
    );
}

#[test]
fn a_failed_query_shows_its_reason_without_the_secret() {
    let (_srv, mut src) = open(Script::new(KEY_ID, SECRET, sales()), SECRET, None);
    let e = src
        .fetch(
            &RemoteQuery {
                table: table("broken"),
                ..RemoteQuery::default()
            },
            100,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("HIVE_BAD_DATA"), "{}", e.message);
    assert!(!e.message.contains(SECRET), "{}", e.message);
}

#[test]
fn a_wrong_secret_is_refused_and_never_shown() {
    let wrong = "wrong/secret+of-the-dsn";
    let (srv, mut src) = open(Script::new(KEY_ID, SECRET, sales()), wrong, None);
    let e = src.list(&[]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("InvalidSignatureException"), "{}", e.message);
    assert!(
        !e.message.contains(wrong) && !e.message.contains(SECRET),
        "{}",
        e.message
    );
    assert!(srv.seen().requests.iter().all(|r| !r.authorized));
    // the key the caller gives wins over the DSN's
    let given = AccessKey::new(KEY_ID, SECRET, None).unwrap();
    let (_srv, mut src) = open(Script::new(KEY_ID, SECRET, sales()), wrong, Some(given));
    assert!(src.list(&[]).is_ok());
}

#[test]
fn a_session_token_is_signed() {
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.session_token = Some("FwoGZXIvYXdzEFAKETOKEN".into());
    let given = AccessKey::new(KEY_ID, SECRET, Some("FwoGZXIvYXdzEFAKETOKEN")).unwrap();
    let (_srv, mut src) = open(script.clone(), SECRET, Some(given));
    assert!(src.list(&[]).is_ok());
    // without it, refused
    let (_srv, mut src) = open(script, SECRET, None);
    assert_eq!(src.list(&[]).unwrap_err().kind, ConnectErrorKind::Credentials);
}

#[test]
fn hostile_answers_are_bounded() {
    let q = RemoteQuery {
        table: table("recent"),
        ..RemoteQuery::default()
    };
    // a query that never finishes: stopped at the poll bound
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.hostile = Some(Hostile::NeverDone);
    let srv = fake::start(script).unwrap();
    let ini = odbc_ini(&srv, SECRET);
    let mut st = settings(&ini);
    st.max_polls = 5;
    let c = AthenaConnector::new(Arc::new(|_: &str| Ok(None)), st);
    let mut src = c.open(FUNCTION, &[Arg::Text("sales".into())]).unwrap();
    let e = src.fetch(&q, 10).unwrap_err();
    assert!(e.message.contains("did not finish"), "{}", e.message);
    assert_eq!(srv.seen().count("GetQueryExecution"), 5);
    assert_eq!(srv.seen().count("StopQueryExecution"), 1);
    // a next page that never changes
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.hostile = Some(Hostile::SameToken);
    let (_srv, mut src) = open(script, SECRET, None);
    assert!(src.list(&[]).unwrap_err().message.contains("NextToken"));
    assert!(src.fetch(&q, 10).is_err());
    // results that are not JSON
    let mut script = Script::new(KEY_ID, SECRET, sales());
    script.hostile = Some(Hostile::Garbage);
    let (_srv, mut src) = open(script, SECRET, None);
    assert!(src.fetch(&q, 10).unwrap_err().message.contains("GetQueryResults"));
}

#[test]
fn a_missing_dsn_or_role_is_refused_before_any_request() {
    let srv = fake::start(Script::new(KEY_ID, SECRET, sales())).unwrap();
    let ini = odbc_ini(&srv, SECRET);
    let c = AthenaConnector::new(Arc::new(|_: &str| Ok(None)), settings(&ini));
    let e = c.open(FUNCTION, &[Arg::Text("Missing".into())]).err().unwrap();
    assert!(e.message.contains("`Missing` was not found"), "{}", e.message);
    let e = c
        .open(
            FUNCTION,
            &[
                Arg::Text("Sales".into()),
                Arg::Text("arn:aws:iam::1:role/r".into()),
            ],
        )
        .err()
        .unwrap();
    assert!(e.message.contains("Entra ID"), "{}", e.message);
    // a plain-HTTP endpoint needs encryption turned off
    let mut st = settings(&ini);
    st.encrypt = true;
    let c = AthenaConnector::new(Arc::new(|_: &str| Ok(None)), st);
    assert!(c.open(FUNCTION, &[Arg::Text("Sales".into())]).is_err());
    assert!(srv.seen().requests.is_empty());
}

/// A table with a binary column, whose values BIcraft does not read, loads without it, said.
#[test]
fn a_table_with_a_binary_column_loads_the_others() {
    let srv = fake::start(Script::new(KEY_ID, SECRET, sales())).unwrap();
    let ini = odbc_ini(&srv, SECRET);
    let mut connectors = bicraft_data::connect::Connectors::new();
    connectors.push(Arc::new(AthenaConnector::new(
        Arc::new(|_: &str| Ok(None)),
        settings(&ini),
    )));
    let opts = bicraft_data::SourceOptions {
        connectors,
        ..Default::default()
    };
    let m = "let S = AmazonAthena.Databases(\"Sales\"), \
             C = S{[Name=\"AwsDataCatalog\"]}[Data], D = C{[Name=\"sales\"]}[Data] in \
             D{[Name=\"recent\"]}[Data]";
    let t = bicraft_data::m::load_m_with(m, &opts).unwrap();
    assert_eq!((t.row_count(), t.left_out()), (1, &["raw".to_string()][..]));
}

#[path = "../../../testsupport/told.rs"]
mod told;

/// The sources of one question list a database's tables once between them; the next question asks again.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let days = Table {
        name: "days".into(),
        columns: vec![Column::new("id", "bigint"), Column::new("day", "date")],
        rows: vec![vec![s("7"), s("2026-12-01")]],
        ..Table::default()
    };
    let tables = vec![("AwsDataCatalog".into(), vec![("sales".into(), vec![days])])];
    let srv = fake::start(Script::new(KEY_ID, SECRET, tables)).unwrap();
    let ini = odbc_ini(&srv, SECRET);
    told::a_question_describes_a_table_once(
        &|told, right| {
            let key = (!right).then(|| AccessKey::new(KEY_ID, "not-the-secret", None).unwrap());
            let c = AthenaConnector::new(Arc::new(move |_: &str| Ok(key.clone())), settings(&ini));
            let c = c.with_told(told);
            c.open(FUNCTION, &[Arg::Text("Sales".into())]).unwrap()
        },
        &["AwsDataCatalog", "sales", "days"],
        // (a query is asked for its state and its pages too)
        &|| {
            let seen = srv.seen();
            seen.queries.len() + seen.count("ListTableMetadata")
        },
    );
}

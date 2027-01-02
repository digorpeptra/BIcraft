//! The connector against a local fake account (`testsupport/fake_snowflake.rs`), through the M
//! evaluator: the navigation query Power BI Desktop writes, polling, partitions, folding, types,
//! errors. The last test runs against a real account when `BICRAFT_SNOWFLAKE_LIVE_DIR` is set.

#[path = "../../../testsupport/fake_snowflake.rs"]
mod fake_snowflake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, Connector as _, Connectors};
use bicraft_data::{CellValue, DataType, Error, SourceOptions, TableData, m::load_m_with};
use bicraft_snowflake::{Settings, SnowflakeConnector, Token};
use fake_snowflake::{Account, FakeServer, FakeTable};
use serde_json::json;

const HOST: &str = "test-acct.snowflakecomputing.com";
const TOKEN: &str = "test-pat-not-a-secret-1234";

fn orders() -> FakeTable {
    FakeTable::new(
        &[
            ("ID", "fixed", Some(18), Some(0)),
            ("D", "date", None, None),
            ("AMOUNT", "fixed", Some(12), Some(2)),
            ("STATUS", "text", None, None),
            ("BIG", "fixed", Some(38), Some(0)),
            ("LOADED", "timestamp_ntz", None, Some(9)),
            ("RATIO", "real", None, None),
            ("OK", "boolean", None, None),
        ],
        vec![
            vec![
                json!("1"),
                json!("20458"),
                json!("-12.50"),
                json!("ok"),
                json!("12345678901234567890"),
                json!("1767607200.000000000"),
                json!("0.25"),
                json!("true"),
            ],
            vec![
                json!("2"),
                json!("20485"),
                json!("1200.00"),
                json!(null),
                json!("7"),
                json!(null),
                json!("NaN"),
                json!("false"),
            ],
            vec![
                json!("3"),
                json!("20453"),
                json!("0.01"),
                json!("rejected"),
                json!(null),
                json!("1767225599.999999999"),
                json!(null),
                json!(null),
            ],
        ],
    )
}

fn account() -> Account {
    let mut tables = std::collections::HashMap::new();
    tables.insert("SALES.PUBLIC.ORDERS".to_string(), orders());
    tables.insert("SALES.PUBLIC.V_STATUS".to_string(), {
        let mut t = FakeTable::new(
            &[("STATUS", "text", None, None), ("N", "fixed", Some(18), Some(0))],
            vec![vec![json!("ok"), json!("1")]],
        );
        t.kind = "VIEW".into();
        t
    });
    tables.insert(
        "SALES.STAGING.RAW".to_string(),
        FakeTable::new(
            &[("X", "variant", None, None)],
            vec![vec![json!("{\n  \"a\": 1\n}")]],
        ),
    );
    Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        ..Account::default()
    }
}

fn settings() -> Settings {
    Settings {
        poll_initial: Duration::from_millis(5),
        poll_max: Duration::from_millis(20),
        retry_delay: Duration::from_millis(1),
        max_wait: Duration::from_secs(10),
        ..Settings::default()
    }
}

fn connector(server: &FakeServer, token: Option<&str>, settings: Settings) -> Arc<SnowflakeConnector> {
    let token = token.map(str::to_string);
    let provider = Arc::new(move || {
        token
            .as_deref()
            .and_then(Token::new)
            .ok_or_else(|| "no Snowflake token: set BICRAFT_SNOWFLAKE_TOKEN".to_string())
    });
    Arc::new(
        SnowflakeConnector::new(provider, settings)
            .with_test_endpoint(HOST, &server.base)
            .unwrap(),
    )
}

fn options(c: &Arc<SnowflakeConnector>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    SourceOptions {
        connectors,
        culture: Some("en-US".into()),
        shared: vec![(
            "Server".into(),
            format!("\"{HOST}\" meta [IsParameterQuery=true, Type=\"Text\"]"),
        )],
        ..SourceOptions::default()
    }
}

/// The navigation query Desktop's Snowflake connector writes, then `steps` over `T`.
fn query(table: &str, steps: &str) -> String {
    format!(
        "let\n    Source = Snowflake.Databases(Server, \"COMPUTE_WH\", [Role = \"ANALYST\", Implementation = \"2.0\"]),\n    \
         SALES_Database = Source{{[Name = \"SALES\", Kind = \"Database\"]}}[Data],\n    \
         PUBLIC_Schema = SALES_Database{{[Name = \"PUBLIC\", Kind = \"Schema\"]}}[Data],\n    \
         T = PUBLIC_Schema{{[Name = \"{table}\", Kind = \"Table\"]}}[Data]{steps}\nin\n    R"
    )
}

fn col<'t>(t: &'t TableData, name: &str) -> &'t [CellValue] {
    &t.column(name).unwrap().values
}

#[test]
fn desktop_navigation_loads_through_the_sql_api() {
    let server = FakeServer::start(Account {
        pending_polls: 3,
        partition_rows: 2,
        gzip: true,
        ..account()
    });
    let c = connector(&server, Some(TOKEN), settings());
    let t = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c)).unwrap();
    assert_eq!(t.row_count(), 3);
    let types: Vec<DataType> = t.columns().iter().map(|c| c.data_type).collect();
    assert_eq!(
        types,
        [
            DataType::Int64,
            DataType::DateTime,
            DataType::Double,
            DataType::String,
            DataType::Double,
            DataType::DateTime,
            DataType::Double,
            DataType::Boolean,
        ]
    );
    assert_eq!(
        col(&t, "ID"),
        [CellValue::Int(1), CellValue::Int(2), CellValue::Int(3)]
    );
    // 2026-01-05
    assert_eq!(col(&t, "D")[0], CellValue::DateTime(46_027.0));
    assert_eq!(col(&t, "STATUS")[1], CellValue::Null);
    assert_eq!(col(&t, "LOADED")[0], CellValue::DateTime(46_027.0 + 10.0 / 24.0));
    // 23:59:59.999… stays on its day
    match col(&t, "LOADED")[2] {
        CellValue::DateTime(x) => assert!(x > 46_022.999 && x < 46_023.0, "{x}"),
        ref v => panic!("{v:?}"),
    }
    assert!(matches!(col(&t, "RATIO")[1], CellValue::Real(x) if x.is_nan()));
    assert_eq!(
        col(&t, "OK"),
        [CellValue::Bool(true), CellValue::Bool(false), CellValue::Null]
    );

    // Lookups by name and kind need no listing: one statement.
    assert_eq!(
        server.statements(),
        ["SELECT * FROM \"SALES\".\"PUBLIC\".\"ORDERS\""]
    );
    let reqs = server.requests();
    for r in &reqs {
        assert_eq!(
            r.header("authorization"),
            Some(format!("Bearer {TOKEN}").as_str())
        );
        assert_eq!(
            r.header("x-snowflake-authorization-token-type"),
            Some("PROGRAMMATIC_ACCESS_TOKEN")
        );
    }
    // Polls (HTTP 202), then the second partition, gzip-compressed.
    assert!(
        reqs.iter()
            .filter(|r| r.method == "GET" && !r.path.contains('?'))
            .count()
            >= 3
    );
    assert!(
        reqs.iter()
            .any(|r| r.method == "GET" && r.path.ends_with("?partition=1"))
    );
    let post = reqs.iter().find(|r| r.method == "POST").unwrap().json();
    assert_eq!(post["warehouse"], "COMPUTE_WH");
    assert_eq!(post["role"], "ANALYST");
    assert_eq!(post["timeout"], 10);
    assert!(post.get("bindings").is_none());
    let log = c.take_log();
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].rows, log[0].host.as_str()), (3, HOST));
}

#[test]
fn listings_and_filters_fold_into_bound_sql() {
    let server = FakeServer::start(account());
    server.set(|a| {
        a.filtered.insert(
            "(\"STATUS\" <> ? OR \"STATUS\" IS NULL) AND \"D\" >= TO_DATE(?, 'YYYY-MM-DD') AND \"ID\" < ?|rejected|2026-01-01|3"
                .into(),
            vec![0, 1],
        );
    });
    let c = connector(&server, Some(TOKEN), settings());
    // The schema listed by name (the shape of a filtered navigation), then a folded selection,
    // filter and limit.
    let q = "let S = Snowflake.Databases(Server, \"COMPUTE_WH\"),\n    \
             P = S{[Name = \"SALES\", Kind = \"Database\"]}[Data]{[Name = \"PUBLIC\", Kind = \"Schema\"]}[Data],\n    \
             T = Table.SelectRows(P, each [Name] = \"ORDERS\"){0}[Data],\n    \
             C = Table.SelectColumns(T, {\"ID\", \"D\", \"STATUS\"}),\n    \
             F = Table.SelectRows(C, each [STATUS] <> \"rejected\" and [D] >= #date(2026, 1, 1) and [ID] < 3),\n    \
             R = Table.FirstN(F, 10)\nin R";
    let t = load_m_with(q, &options(&c)).unwrap();
    assert_eq!(t.row_count(), 2);
    let st = server.statements();
    assert_eq!(st.len(), 3, "{st:?}");
    assert!(
        st[0].starts_with(
            "SELECT TABLE_NAME, TABLE_TYPE FROM \"SALES\".INFORMATION_SCHEMA.TABLES WHERE TABLE_SCHEMA = ?"
        ),
        "{st:?}"
    );
    assert_eq!(st[1], "SELECT * FROM \"SALES\".\"PUBLIC\".\"ORDERS\" LIMIT 0");
    assert_eq!(
        st[2],
        "SELECT \"ID\", \"D\", \"STATUS\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\" WHERE (\"STATUS\" <> ? OR \"STATUS\" IS NULL) \
         AND \"D\" >= TO_DATE(?, 'YYYY-MM-DD') AND \"ID\" < ? LIMIT 10"
    );
    let posts: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| r.json())
        .collect();
    assert_eq!(
        posts[0]["bindings"],
        json!({"1": {"type": "TEXT", "value": "PUBLIC"}})
    );
    assert!(posts[0].get("role").is_none());
    assert_eq!(
        posts[2]["bindings"],
        json!({
            "1": {"type": "TEXT", "value": "rejected"},
            "2": {"type": "TEXT", "value": "2026-01-01"},
            "3": {"type": "FIXED", "value": "3"},
        })
    );
    // The navigation tables: databases and schemas from SHOW (their `name` column), views kept.
    let q = "let S = Snowflake.Databases(Server, \"COMPUTE_WH\"), \
             D = Table.SelectColumns(S, {\"Name\", \"Kind\"}), \
             P = S{[Name = \"SALES\"]}[Data], \
             U = P{[Name = \"PUBLIC\"]}[Data], \
             R = Table.Combine({D, Table.SelectColumns(P, {\"Name\", \"Kind\"}), Table.SelectColumns(U, {\"Name\", \"Kind\"})}) in R";
    let t = load_m_with(q, &options(&c)).unwrap();
    let names: Vec<(String, String)> = (0..t.row_count())
        .map(|i| match (&col(&t, "Name")[i], &col(&t, "Kind")[i]) {
            (CellValue::Text(n), CellValue::Text(k)) => (n.to_string(), k.to_string()),
            other => panic!("{other:?}"),
        })
        .collect();
    let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    };
    assert_eq!(
        names,
        pairs(&[
            ("SALES", "Database"),
            ("PUBLIC", "Schema"),
            ("STAGING", "Schema"),
            ("ORDERS", "Table"),
            ("V_STATUS", "View"),
        ])
    );
    let st = server.statements();
    assert!(st.contains(&"SHOW DATABASES LIMIT 10000".to_string()), "{st:?}");
    assert!(
        st.contains(&"SHOW SCHEMAS IN DATABASE \"SALES\" LIMIT 10000".to_string()),
        "{st:?}"
    );
}

/// A statement whose answer is lost is sent again under the same id, by which Snowflake does not run it twice.
#[test]
fn a_statement_sent_again_keeps_its_id() {
    let server = FakeServer::start(Account {
        lose_first: 1,
        ..account()
    });
    let c = connector(&server, Some(TOKEN), settings());
    load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c)).unwrap();
    let posts: Vec<String> = (server.requests().into_iter())
        .filter(|r| r.method == "POST")
        .map(|r| r.path)
        .collect();
    assert_eq!(posts[1], format!("{}&retry=true", posts[0]));
    assert!(posts[2..].iter().all(|p| !p.starts_with(&posts[0])), "{posts:?}");
}

/// The service lists 10,000 names at most: the next ones are asked for after the last of them.
#[test]
fn every_name_of_a_long_listing_comes() {
    let mut a = account();
    let it = a.tables["SALES.PUBLIC.ORDERS"].clone();
    for i in 0..20_000 {
        a.tables.insert(format!("MANY.it's {i:05}\\.T"), it.clone());
    }
    let server = FakeServer::start(a);
    let c = connector(&server, Some(TOKEN), settings());
    let q = "let S = Snowflake.Databases(Server, \"COMPUTE_WH\"){[Name = \"MANY\"]}[Data], \
             N = List.Distinct(S[Name]) in #table({\"n\", \"last\"}, {{List.Count(N), List.Last(N)}})";
    let t = load_m_with(q, &options(&c)).unwrap();
    assert!(
        matches!(&col(&t, "last")[0], CellValue::Text(n) if **n == *"it's 19999\\"),
        "{:?}",
        col(&t, "last")
    );
    assert!(format!("{:?}", col(&t, "n")[0]).contains("20000"));
}

#[test]
fn every_snowflake_type_loads() {
    let mut a = account();
    a.tables.insert(
        "SALES.PUBLIC.TYPES".into(),
        FakeTable::new(
            &[
                ("T", "time", None, Some(9)),
                ("TZ", "timestamp_tz", None, Some(9)),
                ("LTZ", "timestamp_ltz", None, Some(9)),
                ("B", "binary", None, None),
                ("V", "variant", None, None),
            ],
            vec![vec![
                json!("49510.5"),
                json!("1767620710.000000000 1500"),
                json!("1767620710.000000000"),
                json!("48690A"),
                json!("[1, 2]"),
            ]],
        ),
    );
    let server = FakeServer::start(a);
    let c = connector(&server, Some(TOKEN), settings());
    let q = query(
        "TYPES",
        ",\n    A = Table.AddColumn(T, \"Off\", each DateTimeZone.ZoneHours([TZ])),\n    \
         L = Table.AddColumn(A, \"Hex\", each Binary.ToText([B], BinaryEncoding.Hex)),\n    \
         R = Table.RemoveColumns(L, {\"B\"})",
    );
    let t = load_m_with(&q, &options(&c)).unwrap();
    assert_eq!(col(&t, "V"), [CellValue::Text("[1, 2]".into())]);
    // 1500 - 1440: UTC+01:00
    assert_eq!(col(&t, "Off"), [CellValue::Int(1)]);
    assert_eq!(col(&t, "Hex"), [CellValue::Text("48690a".into())]);
    assert!(
        matches!(col(&t, "T")[0], CellValue::DateTime(x) if (x.fract() - 49_510.5 / 86_400.0).abs() < 1e-9)
    );
    // An unparsable value is a DataSource.Error naming the column and row.
    server.set(|a| {
        a.tables.get_mut("SALES.PUBLIC.TYPES").unwrap().rows[0][0] = json!("noon");
    });
    let c = connector(&server, Some(TOKEN), settings());
    let r = load_m_with(&q, &options(&c));
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("column `T`, row 1")),
        "{r:?}"
    );
}

#[test]
fn sql_errors_are_catchable_data_source_errors() {
    let server = FakeServer::start(account());
    let c = connector(&server, Some(TOKEN), settings());
    let missing = query("NOPE", ",\n    R = T");
    let r = load_m_with(&missing, &options(&c));
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "DataSource.Error" && message.contains("002003") && message.contains("does not exist")),
        "{r:?}"
    );
    let caught = query(
        "NOPE",
        ",\n    N = try Table.RowCount(T) otherwise -1,\n    R = #table({\"n\"}, {{N}})",
    );
    let t = load_m_with(&caught, &options(&c)).unwrap();
    assert_eq!(col(&t, "n"), [CellValue::Int(-1)]);
    // A folded selection of an unknown column is an error, not a silent empty column.
    let r = load_m_with(
        &query(
            "ORDERS",
            ",\n    R = Table.FirstN(Table.SelectColumns(T, {\"ID\"}), 1)",
        )
        .replace("\"ID\"}", "\"id\"}"),
        &options(&c),
    );
    assert!(matches!(&r, Err(Error::Evaluation { .. })), "{r:?}");
}

/// A service signs in with its user and a key file: the rows come, and a refusal shows no token.
#[test]
fn a_user_signs_in_with_a_private_key() {
    use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
    let key = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048).unwrap();
    let der: Pkcs8V1Der<'_> = key.as_der().unwrap();
    let dir = tempdir::TempDir::new("snowflake-key");
    let file = dir.join("etl.p8");
    let pem = bicraft_env::encode::base64(der.as_ref());
    std::fs::write(
        &file,
        format!("-----BEGIN PRIVATE KEY-----\n{pem}\n-----END PRIVATE KEY-----\n"),
    )
    .unwrap();
    let account_name = HOST.split('.').next().unwrap().to_uppercase();
    let server = FakeServer::start(Account {
        key_user: Some(format!("{account_name}.ETL_USER")),
        ..account()
    });
    let signs_in_as = |user: &'static str| {
        let file = file.clone();
        let c = SnowflakeConnector::new(Arc::new(move || Token::from_key_file(user, &file)), settings());
        Arc::new(c.with_test_endpoint(HOST, &server.base).unwrap())
    };
    let rows = load_m_with(
        &query("ORDERS", ",\n    R = T"),
        &options(&signs_in_as("etl_user")),
    );
    assert!(!col(&rows.unwrap(), "ID").is_empty());
    let refused = load_m_with(
        &query("ORDERS", ",\n    R = T"),
        &options(&signs_in_as("somebody")),
    );
    let Err(Error::Connector(m)) = &refused else {
        panic!("{refused:?}")
    };
    assert!(m.contains("key pair") && !m.contains("eyJ"), "{m}");
}

#[test]
fn credentials_are_never_shown() {
    let server = FakeServer::start(account());
    let wrong = "wrong-pat-value-5678";
    let c = connector(&server, Some(wrong), settings());
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
    let Err(Error::Connector(m)) = &r else {
        panic!("{r:?}")
    };
    assert!(
        m.contains("HTTP 401") && m.contains("BICRAFT_SNOWFLAKE_TOKEN"),
        "{m}"
    );
    assert!(!format!("{r:?}").contains(wrong));
    // `try` does not turn a credentials error into fallback data.
    let q = query("ORDERS", ",\n    R = try T otherwise #table({\"x\"}, {})");
    assert!(matches!(load_m_with(&q, &options(&c)), Err(Error::Connector(_))));
    // No token at all: no request is made.
    let server = FakeServer::start(account());
    let c = connector(&server, None, settings());
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
    assert!(
        matches!(&r, Err(Error::Connector(m)) if m.contains("BICRAFT_SNOWFLAKE_TOKEN")),
        "{r:?}"
    );
    assert!(server.requests().is_empty());
}

#[test]
fn throttling_is_retried_and_long_statements_cancelled() {
    let server = FakeServer::start(Account {
        throttle_first: 2,
        ..account()
    });
    let c = connector(&server, Some(TOKEN), settings());
    assert_eq!(
        load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c))
            .unwrap()
            .row_count(),
        3
    );
    let busy = FakeServer::start(Account {
        throttle_first: 100,
        ..account()
    });
    let c = connector(
        &busy,
        Some(TOKEN),
        Settings {
            retries: 1,
            ..settings()
        },
    );
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
    assert!(
        matches!(&r, Err(Error::Connector(m)) if m.contains("HTTP 429")),
        "{r:?}"
    );
    assert_eq!(busy.requests().len(), 2);

    let slow = FakeServer::start(Account {
        never_finish: true,
        ..account()
    });
    let c = connector(
        &slow,
        Some(TOKEN),
        Settings {
            max_wait: Duration::from_millis(150),
            ..settings()
        },
    );
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
    assert!(
        matches!(&r, Err(Error::Connector(m)) if m.contains("cancelled")),
        "{r:?}"
    );
    assert!(
        slow.requests()
            .iter()
            .any(|r| r.method == "POST" && r.path.ends_with("/cancel"))
    );
}

/// A server that answers each result partition slowly cannot stretch the reading of a result
/// past the statement's longest wait.
#[test]
fn slow_partitions_stop_at_the_statement_deadline() {
    let server = FakeServer::start(Account {
        partition_rows: 1,
        partition_delay: Duration::from_millis(400),
        ..account()
    });
    let c = connector(
        &server,
        Some(TOKEN),
        Settings {
            max_wait: Duration::from_millis(300),
            ..settings()
        },
    );
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
    assert!(
        matches!(&r, Err(Error::Connector(m)) if m.contains("was not read within")),
        "{r:?}"
    );
}

#[test]
fn hosts_and_arguments_are_checked_before_any_request() {
    let server = FakeServer::start(account());
    let c = connector(&server, Some(TOKEN), settings());
    for call in [
        "Snowflake.Databases(\"evil.example\", \"COMPUTE_WH\")",
        "Snowflake.Databases(\"test-acct.snowflakecomputing.com/x\", \"COMPUTE_WH\")",
        "Snowflake.Databases(Server, \"\")",
        "Snowflake.Databases(Server, \"COMPUTE_WH\", [Role = 1])",
        "Snowflake.Databases(Server, \"COMPUTE_WH\", 1)",
    ] {
        let q = format!(
            "let S = {call} in S{{[Name = \"SALES\", Kind = \"Database\"]}}[Data]{{[Name = \"PUBLIC\", Kind = \"Schema\"]}}[Data]{{[Name = \"ORDERS\", Kind = \"Table\"]}}[Data]"
        );
        let r = load_m_with(&q, &options(&c));
        assert!(matches!(&r, Err(Error::UnsupportedSource(_))), "{call}: {r:?}");
    }
    assert!(server.requests().is_empty());
}

#[test]
fn rows_beyond_the_cap_are_refused() {
    let server = FakeServer::start(account());
    let c = connector(&server, Some(TOKEN), settings());
    let mut o = options(&c);
    o.limits.max_rows = 2;
    let r = load_m_with(&query("ORDERS", ",\n    R = T"), &o);
    assert!(matches!(&r, Err(Error::LimitExceeded(_))), "{r:?}");
}

/// One run against a real account: `BICRAFT_SNOWFLAKE_LIVE_DIR` names a folder with the files
/// `account`, `warehouse` and `pat` (one value each). Skipped (with a note) when unset.
#[test]
fn live_account_reads_the_sample_nation_table() {
    let Some(dir) = bicraft_env::var_os("BICRAFT_SNOWFLAKE_LIVE_DIR") else {
        eprintln!("note: BICRAFT_SNOWFLAKE_LIVE_DIR is unset; the live Snowflake test is skipped");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let read = |name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|e| panic!("live folder: `{name}` cannot be read ({})", e.kind()))
    };
    let (account, warehouse) = (read("account"), read("warehouse"));
    let pat = dir.join("pat");
    let provider = Arc::new(move || Token::from_file(&pat));
    let c = Arc::new(SnowflakeConnector::new(provider, Settings::default()));
    let mut connectors = Connectors::new();
    connectors.push(c.clone());
    let o = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let nation = format!(
        "Snowflake.Databases(\"{account}.snowflakecomputing.com\",\"{warehouse}\"){{[Name=\"SNOWFLAKE_SAMPLE_DATA\",Kind=\"Database\"]}}[Data]{{[Name=\"TPCH_SF1\",Kind=\"Schema\"]}}[Data]{{[Name=\"NATION\",Kind=\"Table\"]}}[Data]"
    );
    let t = load_m_with(&nation, &o).unwrap_or_else(|e| panic!("live Snowflake query failed: {e}"));
    assert_eq!(t.row_count(), 25);
    let types: Vec<(String, DataType)> = t
        .columns()
        .iter()
        .map(|c| (c.name.clone(), c.data_type))
        .collect();
    // NUMBER(38,0) is wider than an Int64: an exact decimal, a Double in the model.
    assert_eq!(
        types,
        [
            ("N_NATIONKEY".to_string(), DataType::Double),
            ("N_NAME".into(), DataType::String),
            ("N_REGIONKEY".into(), DataType::Double),
            ("N_COMMENT".into(), DataType::String),
        ]
    );
    // A listing and a folded filter with bind variables: the five nations of region 1, France.
    let q = format!(
        "let N = {nation}, \
         F = Table.SelectRows(N, each [N_REGIONKEY] = 1), \
         G = Table.SelectRows(N, each [N_NAME] = \"FRANCE\"), \
         S = Table.SelectRows(Snowflake.Databases(\"{account}.snowflakecomputing.com\",\"{warehouse}\"){{[Name=\"SNOWFLAKE_SAMPLE_DATA\",Kind=\"Database\"]}}[Data]{{[Name=\"TPCH_SF1\",Kind=\"Schema\"]}}[Data], each [Name] = \"NATION\") \
         in #table({{\"f\", \"g\", \"s\"}}, {{{{Table.RowCount(F), Table.RowCount(G), Table.RowCount(S)}}}})"
    );
    let t = load_m_with(&q, &o).unwrap_or_else(|e| panic!("live Snowflake query failed: {e}"));
    assert_eq!(col(&t, "f"), [CellValue::Int(5)]);
    assert_eq!(col(&t, "g"), [CellValue::Int(1)]);
    assert_eq!(col(&t, "s"), [CellValue::Int(1)]);
    let log = c.take_log();
    assert!(
        log.iter().any(|e| e.sql.contains("WHERE \"N_NAME\" = ?")),
        "{:?}",
        log.iter().map(|e| &e.sql).collect::<Vec<_>>()
    );
}

/// An ODBC connection string naming Snowflake's driver runs through the connector:
/// `Odbc.DataSource` is `Snowflake.Databases(server, warehouse, [Role])` navigated to the
/// database and schema the string names, its tables folded as the connector's own; `Odbc.Query`
/// runs the statement in that database and schema; a token in the string is refused, never
/// shown, and a missing warehouse is named.
#[test]
fn odbc_connection_strings_of_the_snowflake_driver_run_through_the_connector() {
    let server = FakeServer::start(account());
    let c = connector(&server, Some(TOKEN), settings());
    let o = options(&c);
    let cs = format!(
        "Driver={{Snowflake ODBC}};Server={HOST};Warehouse=COMPUTE_WH;Role=ANALYST;Database=SALES;Schema=PUBLIC;tracing=0"
    );
    let t = load_m_with(
        &format!("Table.RemoveColumns(Odbc.DataSource(\"{cs}\"), {{\"Data\"}})"),
        &o,
    )
    .unwrap();
    assert_eq!(
        col(&t, "Name"),
        [
            CellValue::Text("ORDERS".into()),
            CellValue::Text("V_STATUS".into())
        ]
    );
    let m = format!(
        "let\n    Source = Odbc.DataSource(\"{cs}\"),\n    T = Source{{[Name=\"ORDERS\",Kind=\"Table\"]}}[Data],\n    \
         R = Table.FirstN(Table.SelectColumns(T, {{\"ID\"}}), 2)\nin\n    R"
    );
    let t = load_m_with(&m, &o).unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(1), CellValue::Int(2)]);
    assert_eq!(
        server.statements().last().unwrap(),
        "SELECT \"ID\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\" LIMIT 2"
    );
    let t = load_m_with(
        &format!("Odbc.Query(\"{cs}\", \"SELECT * FROM SALES.PUBLIC.ORDERS\")"),
        &o,
    )
    .unwrap();
    assert_eq!(t.row_count(), 3);
    let post = server
        .requests()
        .iter()
        .rev()
        .find(|r| r.method == "POST")
        .unwrap()
        .json();
    assert_eq!(
        (
            &post["database"],
            &post["schema"],
            &post["warehouse"],
            &post["role"]
        ),
        (
            &json!("SALES"),
            &json!("PUBLIC"),
            &json!("COMPUTE_WH"),
            &json!("ANALYST")
        )
    );
    let before = server.requests().len();
    let e = load_m_with(&format!("Odbc.DataSource(\"{cs};token=Hunter2\")"), &o).unwrap_err();
    assert!(
        e.to_string().contains("credential") && !e.to_string().contains("Hunter2"),
        "{e}"
    );
    let e = load_m_with(
        &format!("Odbc.DataSource(\"Driver=SnowflakeDSIIDriver;Server={HOST}\")"),
        &o,
    )
    .unwrap_err();
    assert!(e.to_string().contains("warehouse=…"), "{e}");
    assert_eq!(server.requests().len(), before);
}

/// Get data's ODBC listing of Snowflake's driver: without a database, every database's schemas'
/// tables, named `database.schema.table`, each `m` a `{[Name, Kind]}[Data]` step per level over
/// `Odbc.DataSource` that loads; with the database and schema, that schema's tables alone.
#[test]
fn odbc_get_data_lists_the_snowflake_tree() {
    let server = FakeServer::start(account());
    let c = connector(&server, Some(TOKEN), settings());
    let o = options(&c);
    let cs = format!("Driver={{Snowflake ODBC}};Server={HOST};Warehouse=COMPUTE_WH");
    let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
    let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
        panic!("{target:?}");
    };
    let (items, truncated) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &o).unwrap();
    assert!(!truncated);
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "SALES.PUBLIC.ORDERS",
            "SALES.PUBLIC.V_STATUS",
            "SALES.STAGING.RAW"
        ]
    );
    let orders = &items[0];
    assert!(
        orders.m.contains("Odbc.DataSource(")
            && orders
                .m
                .contains(r#"Source{[Name="SALES",Kind="Database"]}[Data]"#)
            && orders.m.contains(r#"{[Name="PUBLIC",Kind="Schema"]}[Data]"#),
        "{}",
        orders.m
    );
    let t = load_m_with(&format!("Table.FirstN({}, 2)", orders.m), &o).unwrap();
    assert_eq!(col(&t, "ID"), [CellValue::Int(1), CellValue::Int(2)]);
    // the string's database and schema: that schema's tables, by name
    let cs = format!("{cs};Database=SALES;Schema=STAGING");
    let target = bicraft_data::m::odbc_drivers::target_of(&cs).unwrap();
    let bicraft_data::m::odbc_drivers::Listing::Tree(levels) = target.listing else {
        panic!("{target:?}");
    };
    let (items, _) = bicraft_data::m::navigate::odbc_tree(&cs, levels, &o).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["RAW"]);
}

/// Loads from `server`, cancelled once it has a request that `is` one of these; how long the load went on after
/// that, and the number of cancellations the server was then sent.
fn cancelled_once(server: &FakeServer, is: impl Fn(&fake_snowflake::Req) -> bool) -> (Duration, usize) {
    let settings = Settings {
        max_wait: Duration::from_secs(600),
        ..settings()
    };
    let comes = |is: &dyn Fn(&fake_snowflake::Req) -> bool| {
        let begun = std::time::Instant::now();
        while !server.requests().iter().any(is) {
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "left running: {:?}",
                server.requests()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let c = connector(server, Some(TOKEN), settings);
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let raised = std::sync::Arc::clone(&flag);
    let loading = std::thread::spawn(move || {
        let _ends = bicraft_env::deadline::stop_with(vec![flag]);
        let r = load_m_with(&query("ORDERS", ",\n    R = T"), &options(&c));
        (r.is_err(), std::time::Instant::now())
    });
    comes(&is);
    let at = std::time::Instant::now();
    raised.store(true, std::sync::atomic::Ordering::SeqCst);
    let (failed, ended) = loading.join().unwrap();
    assert!(failed);
    let cancels = |r: &fake_snowflake::Req| r.method == "POST" && r.path.ends_with("/cancel");
    comes(&cancels);
    // (a second one would follow at once)
    std::thread::sleep(Duration::from_millis(100));
    let sent = server.requests().iter().filter(|r| cancels(r)).count();
    (ended.saturating_duration_since(at), sent)
}

/// A statement whose command is cancelled is cancelled on its server, long before it would give it up.
#[test]
fn a_statement_of_a_cancelled_command_is_cancelled() {
    let server = FakeServer::start(Account {
        never_finish: true,
        ..account()
    });
    // once the server is asked how the statement goes: it has one to cancel
    let (on, cancels) = cancelled_once(&server, |r| r.method == "GET" && r.path.contains("/statements/"));
    assert!(on < Duration::from_secs(2), "{on:?}");
    assert_eq!(cancels, 1);
}

/// So is one whose server had not said its handle yet, for which nobody waits meanwhile.
#[test]
fn a_statement_cancelled_before_it_is_answered_is_cancelled() {
    let server = FakeServer::start(Account {
        never_finish: true,
        submit_delay: Duration::from_secs(3),
        ..account()
    });
    let (on, cancels) = cancelled_once(&server, |r| r.method == "POST");
    assert!(on < Duration::from_secs(2), "{on:?}");
    assert_eq!(cancels, 1);
}

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../../../testsupport/told.rs"]
mod told;

/// Sources of one question, each with a connector of its own, ask the server for a table once between them.
#[test]
fn sources_of_a_question_ask_for_a_table_once() {
    let server = FakeServer::start(account());
    told::a_question_describes_a_table_once(
        &|told, right| {
            let password = "not-the-token";
            let token = if right { TOKEN } else { password };
            let c = Arc::try_unwrap(connector(&server, Some(token), settings()))
                .ok()
                .unwrap()
                .with_told(told);
            c.open(
                "Snowflake.Databases",
                &[Arg::Text(HOST.into()), Arg::Text("COMPUTE_WH".into())],
            )
            .unwrap()
        },
        &["SALES", "PUBLIC", "ORDERS"],
        &|| server.statements().len(),
    );
}

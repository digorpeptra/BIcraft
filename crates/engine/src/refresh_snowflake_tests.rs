//! `model.refresh` and `query.preview` over a fake Snowflake account
//! (`testsupport/fake_snowflake.rs`): the connector is registered by `allow_connectors:
//! ["snowflake"]`, its statements are reported, and a missing token stops before any request.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

#[path = "../../../testsupport/fake_snowflake.rs"]
pub(crate) mod fake_snowflake;
use fake_snowflake::{Account, FakeServer, FakeTable};

const HOST: &str = "engine-acct.snowflakecomputing.com";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn account() -> Account {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("AMOUNT", "fixed", Some(12), Some(2)),
            ],
            vec![vec![json!("1"), json!("10.50")], vec![json!("2"), json!("-0.50")]],
        ),
    );
    Account {
        token: "engine-snowflake-pat-0000".into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        partition_rows: 1,
        ..Account::default()
    }
}

const QUERY: &str = "let\n    Source = Snowflake.Databases(\"engine-acct.snowflakecomputing.com\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
     SALES_Database = Source{[Name = \"SALES\", Kind = \"Database\"]}[Data],\n    \
     PUBLIC_Schema = SALES_Database{[Name = \"PUBLIC\", Kind = \"Schema\"]}[Data],\n    \
     ORDERS_Table = PUBLIC_Schema{[Name = \"ORDERS\", Kind = \"Table\"]}[Data],\n    \
     Types = Table.TransformColumnTypes(ORDERS_Table, {{\"ID\", Int64.Type}, {\"AMOUNT\", type number}})\nin\n    Types";

fn project(dir: &TempDir) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Snow"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Orders", "partition": {"source_type": "m", "expression": QUERY}}),
    );
    for (name, ty) in [("ID", "int64"), ("AMOUNT", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Orders", "name": name, "data_type": ty, "source_column": name}),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Snow"}));
    s
}

fn connect(s: &mut Session, server: &FakeServer, token: Option<&'static str>) {
    s.snowflake_test_endpoint = Some((
        HOST.into(),
        server.base.clone(),
        bicraft_snowflake::Settings {
            poll_initial: Duration::from_millis(5),
            poll_max: Duration::from_millis(20),
            retry_delay: Duration::from_millis(1),
            ..bicraft_snowflake::Settings::default()
        },
    ));
    s.snowflake_token_source = Some(SnowflakeTokenSource(Arc::new(move || {
        token
            .and_then(bicraft_snowflake::Token::new)
            .ok_or_else(|| "no Snowflake token: set BICRAFT_SNOWFLAKE_TOKEN".to_string())
    })));
}

#[test]
fn snowflake_tables_refresh_and_preview() {
    let dir = TempDir::new("engine-refresh-snowflake");
    let server = FakeServer::start(Account {
        pending_polls: 1,
        ..account()
    });
    let mut s = project(&dir);
    connect(&mut s, &server, Some("engine-snowflake-pat-0000"));
    let r = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["snowflake"]}),
    );
    assert_eq!(r["connectors"], json!(["snowflake"]), "{r}");
    assert_eq!(r["tables"][0]["rows"], 2, "{r}");
    // (its rows are streamed as a .pbix's are: the columns are asked first)
    let sql: Vec<&Value> = r["tables"][0]["statements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| &x["sql"])
        .collect();
    assert_eq!(
        sql,
        [
            "SELECT * FROM \"SALES\".\"PUBLIC\".\"ORDERS\" LIMIT 0",
            "SELECT * FROM \"SALES\".\"PUBLIC\".\"ORDERS\""
        ]
    );
    assert_eq!(r["tables"][0]["statements"][0]["host"], HOST);
    let v = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Orders), \"t\", SUM(Orders[AMOUNT]))"}),
    );
    let text = v.to_string();
    assert!(text.contains("10") && text.contains('2'), "{text}");

    // The preview registers the same connector from the same allow list.
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": QUERY, "allow_connectors": ["snowflake"]}),
    );
    assert!(p.to_string().contains("10.5"), "{p}");
}

#[test]
fn a_missing_snowflake_token_stops_before_any_request() {
    let dir = TempDir::new("engine-refresh-snowflake-token");
    let server = FakeServer::start(account());
    let mut s = project(&dir);
    connect(&mut s, &server, None);
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["snowflake"]}))
        .unwrap_err();
    assert!(e.contains("BICRAFT_SNOWFLAKE_TOKEN"), "{e}");
    assert!(server.requests().is_empty());
    // Without the allow list the query is not run at all.
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("allow_connectors"), "{e}");
}

#[test]
fn a_token_entered_for_the_host_comes_before_the_environments() {
    let dir = TempDir::new("engine-refresh-snowflake-stored");
    let server = FakeServer::start(account());
    let mut s = project(&dir);
    connect(&mut s, &server, Some("env-token-not-this-account"));
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["snowflake"]}))
        .unwrap_err();
    assert!(e.contains("401"), "{e}");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "snowflake", "server": HOST, "token": "engine-snowflake-pat-0000"}),
    );
    let r = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["snowflake"]}),
    );
    assert_eq!(r["tables"][0]["rows"], 2, "{r}");
}

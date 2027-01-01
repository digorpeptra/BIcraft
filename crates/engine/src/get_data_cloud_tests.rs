//! Get data › Snowflake and Databricks (G58) over the fake account and warehouse
//! (`testsupport/fake_snowflake.rs`, `testsupport/fake_databricks.rs`): `source.credentials`
//! keeps a token for the host, `source.navigate` lists the tables and views with the navigation
//! query Desktop writes, and that query previews and loads with the stored token before the
//! environment's.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;
use crate::refresh::snowflake_tests::fake_snowflake::{self, Account};
use crate::refresh::tests::fake_databricks::{self, Warehouse};
use crate::refresh::{SnowflakeTokenSource, TestEndpoint, TokenSource};
use crate::tempdir::TempDir;

const SF_HOST: &str = "nav-acct.snowflakecomputing.com";
const SF_TOKEN: &str = "nav-snowflake-pat-0000";
const DB_HOST: &str = "dbc-nav.cloud.databricks.com";
const DB_TOKEN: &str = "nav-databricks-token-0000";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn names(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap().to_string())
        .collect()
}

fn item<'v>(v: &'v Value, name: &str) -> &'v Value {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == name)
        .unwrap_or_else(|| panic!("no item {name}: {v}"))
}

fn snowflake_session(server: &fake_snowflake::FakeServer) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Nav"}));
    s.snowflake_test_endpoint = Some((
        SF_HOST.into(),
        server.base.clone(),
        bicraft_snowflake::Settings {
            poll_initial: Duration::from_millis(5),
            poll_max: Duration::from_millis(20),
            retry_delay: Duration::from_millis(1),
            ..bicraft_snowflake::Settings::default()
        },
    ));
    // the environment's token is not the account's: only the stored one is accepted
    s.snowflake_token_source = Some(SnowflakeTokenSource(Arc::new(|| {
        bicraft_snowflake::Token::new("env-token-not-this-account").ok_or_else(|| "none".to_string())
    })));
    s
}

fn account() -> Account {
    let t = |kind: &str| {
        let mut t = fake_snowflake::FakeTable::new(
            &[("ID", "fixed", Some(18), Some(0)), ("NAME", "text", None, None)],
            vec![vec![json!("1"), json!("pen")], vec![json!("2"), json!("ink")]],
        );
        t.kind = kind.to_string();
        t
    };
    let mut tables = std::collections::HashMap::new();
    tables.insert("SALES.PUBLIC.ORDERS".to_string(), t("BASE TABLE"));
    tables.insert("SALES.PUBLIC.RECENT".to_string(), t("VIEW"));
    tables.insert("HR.STAFF.PEOPLE".to_string(), t("BASE TABLE"));
    tables.insert("SALES.INFORMATION_SCHEMA.TABLES".to_string(), t("VIEW"));
    Account {
        token: SF_TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        ..Account::default()
    }
}

#[test]
fn snowflake_navigator_lists_previews_and_loads_with_the_stored_token() {
    let server = fake_snowflake::FakeServer::start(account());
    let mut s = snowflake_session(&server);
    let nav = json!({"kind": "snowflake", "server": SF_HOST, "warehouse": "COMPUTE_WH", "role": "ANALYST"});
    // without the stored token the environment's is sent and refused
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(e.contains("401"), "{e}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "snowflake", "server": SF_HOST, "token": SF_TOKEN}),
    );
    assert_eq!(c["stored"], true);
    assert!(!c.to_string().contains(SF_TOKEN));
    let v = run(&mut s, "source.navigate", nav);
    assert_eq!(
        names(&v),
        ["HR.STAFF.PEOPLE", "SALES.PUBLIC.ORDERS", "SALES.PUBLIC.RECENT"],
        "INFORMATION_SCHEMA is left out: {v}"
    );
    assert_eq!(v["allow_connectors"], json!(["snowflake"]));
    assert_eq!(item(&v, "SALES.PUBLIC.RECENT")["kind"], "View");
    let m = item(&v, "SALES.PUBLIC.ORDERS")["m"].as_str().unwrap().to_string();
    for step in [
        "Source = Snowflake.Databases(\"nav-acct.snowflakecomputing.com\", \"COMPUTE_WH\", [Role=\"ANALYST\", Implementation=\"2.0\"])",
        "SALES_Database = Source{[Name=\"SALES\",Kind=\"Database\"]}[Data]",
        "PUBLIC_Schema = SALES_Database{[Name=\"PUBLIC\",Kind=\"Schema\"]}[Data]",
        "ORDERS_Table = PUBLIC_Schema{[Name=\"ORDERS\",Kind=\"Table\"]}[Data]",
    ] {
        assert!(m.contains(step), "{step} in {m}");
    }
    // only one database when it is named
    let one = run(
        &mut s,
        "source.navigate",
        json!({"kind": "snowflake", "server": SF_HOST, "warehouse": "COMPUTE_WH", "database": "HR"}),
    );
    assert_eq!(names(&one), ["HR.STAFF.PEOPLE"]);
    // the query previews and loads through the connector, still with the stored token
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["snowflake"]}),
    );
    assert_eq!(p["row_count"], 2, "{p}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["snowflake"]}),
    );
    let bearer = format!("Bearer {SF_TOKEN}");
    let reqs = server.requests();
    let ok = reqs
        .iter()
        .filter(|r| r.header("authorization") == Some(bearer.as_str()))
        .count();
    assert!(ok > 3, "{ok} of {} requests", reqs.len());
    // cleared, the environment's token is back and refused
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "snowflake", "server": SF_HOST, "clear": true}),
    );
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": m, "allow_connectors": ["snowflake"]}),
        )
        .unwrap_err();
    assert!(e.contains("401"), "{e}");
}

fn warehouse() -> Warehouse {
    let t = |kind: &str| {
        let mut t = fake_databricks::FakeTable::new(
            &[("id", "BIGINT", "bigint"), ("label", "STRING", "string")],
            vec![vec![json!("1"), json!("a")], vec![json!("2"), json!("b")]],
        );
        t.kind = kind.to_string();
        t
    };
    let mut tables = std::collections::HashMap::new();
    tables.insert("main.shop.orders".to_string(), t("MANAGED"));
    tables.insert("main.shop.recent".to_string(), t("VIEW"));
    tables.insert("samples.tpch.nation".to_string(), t("MANAGED"));
    Warehouse {
        token: DB_TOKEN.into(),
        warehouse_id: "0123abcd".into(),
        tables,
        ..Warehouse::default()
    }
}

/// A result over what the workspace sends in its own answers (G1308): read through its cloud storage on the
/// user's computer unless turned off, by the command or for the workspace; on a server only when asked.
#[test]
fn databricks_results_past_the_limit_come_through_cloud_storage_unless_turned_off() {
    let mut wh = warehouse();
    wh.inline_fails = true;
    let server = fake_databricks::FakeServer::start(wh);
    let mut s = {
        let mut s = Session::new();
        s.fake_databricks_endpoint(DB_HOST, &server.base);
        run(&mut s, "model.new", json!({"name": "Large"}));
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "databricks", "server": DB_HOST, "token": DB_TOKEN}),
        );
        s
    };
    let m = format!(
        "let S = DatabricksMultiCloud.Catalogs(\"{DB_HOST}\", \"/sql/1.0/warehouses/0123abcd\"), \
         T = S{{[Name=\"main\",Kind=\"Database\"]}}[Data]{{[Name=\"shop\",Kind=\"Schema\"]}}[Data]\
         {{[Name=\"orders\",Kind=\"Table\"]}}[Data] in T"
    );
    let ways = |links: Option<bool>| {
        let allow = json!(["databricks"]);
        let mut all = vec![
            (
                "query.preview",
                json!({"expression": m, "allow_connectors": allow}),
            ),
            (
                "source.load",
                json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": allow}),
            ),
            (
                "table.import",
                json!({"name": "Orders", "m": m, "allow_connectors": allow, "load": true, "replace": true}),
            ),
            ("model.refresh", json!({"allow_connectors": allow, "hold": true})),
        ];
        for (_, p) in &mut all {
            if let Some(on) = links {
                p["external_links"] = json!(on);
            }
        }
        all
    };
    for (id, p) in ways(None) {
        run(&mut s, id, p);
    }
    // turned off by the command: only those that read more than a few rows meet the limit
    for (id, p) in ways(Some(false)) {
        if id == "source.load" {
            continue;
        }
        let e = s.execute(id, &p).unwrap_err();
        assert!(e.contains("external_links") && e.contains(DB_HOST), "{id}: {e}");
    }
    // or for the workspace, which the command overrides; no token is needed for it
    let set = |s: &mut Session, on: bool| {
        run(
            s,
            "source.credentials",
            json!({"kind": "databricks", "server": DB_HOST, "external_links": on}),
        )
    };
    assert_eq!(set(&mut s, false)["stored"], true);
    let shown = run(&mut s, "source.settings", json!({}));
    let row = shown["sources"].as_array().unwrap();
    let row = row.iter().find(|r| r["kind"] == "databricks").unwrap();
    assert_eq!(
        (&row["external_links"], &row["credential"]),
        (&json!(false), &json!("token"))
    );
    let refresh = |s: &mut Session, links| {
        let (id, p) = ways(links).pop().unwrap();
        s.execute(id, &p)
    };
    assert!(refresh(&mut s, None).is_err());
    refresh(&mut s, Some(true)).unwrap();
    set(&mut s, true);
    refresh(&mut s, None).unwrap();

    // a server, whose users give no credentials nor choices: not by itself
    let dir = TempDir::new("databricks-links");
    let config = crate::ServerConfig::new(dir.path()).unwrap().allow_network(true);
    let mut s = Session::server(config);
    s.fake_databricks_endpoint(DB_HOST, &server.base);
    s.token_source = Some(TokenSource(Arc::new(|| {
        bicraft_databricks::Token::new(DB_TOKEN).ok_or_else(|| "none".to_string())
    })));
    run(&mut s, "model.new", json!({"name": "Large"}));
    let (id, p) = ways(None).remove(0);
    assert!(s.execute(id, &p).unwrap_err().contains("external_links"));
    let (id, p) = ways(Some(true)).remove(0);
    run(&mut s, id, p);
}

#[test]
fn databricks_navigator_lists_previews_and_loads_with_the_stored_token() {
    let server = fake_databricks::FakeServer::start(warehouse());
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Nav"}));
    s.test_endpoint = Some(TestEndpoint {
        host: DB_HOST.into(),
        base: server.base.clone(),
        settings: bicraft_databricks::Settings {
            poll_initial: Duration::from_millis(5),
            poll_max: Duration::from_millis(20),
            retry_delay: Duration::from_millis(1),
            ..bicraft_databricks::Settings::default()
        },
    });
    s.token_source = Some(TokenSource(Arc::new(|| {
        bicraft_databricks::Token::new("env-token-not-this-workspace").ok_or_else(|| "none".to_string())
    })));
    let path = "/sql/1.0/warehouses/0123abcd";
    let nav = json!({"kind": "databricks", "server": DB_HOST, "http_path": path});
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(e.contains("401"), "{e}");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "databricks", "server": format!("https://{DB_HOST}/"), "token": DB_TOKEN}),
    );
    let v = run(&mut s, "source.navigate", nav);
    assert_eq!(
        names(&v),
        ["main.shop.orders", "main.shop.recent", "samples.tpch.nation"],
        "{v}"
    );
    assert_eq!(item(&v, "main.shop.recent")["kind"], "View");
    assert_eq!(v["allow_connectors"], json!(["databricks"]));
    let m = item(&v, "main.shop.orders")["m"].as_str().unwrap().to_string();
    for step in [
        "Source = DatabricksMultiCloud.Catalogs(\"dbc-nav.cloud.databricks.com\", \"/sql/1.0/warehouses/0123abcd\", [Catalog=null, Database=null, EnableAutomaticProxyDiscovery=null])",
        "main_Database = Source{[Name=\"main\",Kind=\"Database\"]}[Data]",
        "shop_Schema = main_Database{[Name=\"shop\",Kind=\"Schema\"]}[Data]",
        "orders_Table = shop_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]",
    ] {
        assert!(m.contains(step), "{step} in {m}");
    }
    let one = run(
        &mut s,
        "source.navigate",
        json!({"kind": "databricks", "server": DB_HOST, "http_path": path, "database": "samples"}),
    );
    assert_eq!(names(&one), ["samples.tpch.nation"]);
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["databricks"]}),
    );
    assert_eq!(p["row_count"], 2, "{p}");
    // Data source settings lists the host with its token (never the token itself)
    let st = run(&mut s, "source.settings", json!({}));
    let row = st["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "databricks")
        .unwrap_or_else(|| panic!("{st}"));
    assert_eq!(row["credential"], "token");
    assert!(!st.to_string().contains(DB_TOKEN));
    // a refused parameter or host stops before any request
    let before = server.requests().len();
    for p in [
        json!({"kind": "databricks", "server": DB_HOST, "http_path": "/sql/protocolv1/o/1/2"}),
        json!({"kind": "databricks", "server": "evil.example/x", "http_path": path}),
        json!({"kind": "databricks", "server": DB_HOST, "http_path": path, "warehouse": "W"}),
        json!({"kind": "snowflake", "server": "evil.example", "warehouse": "W"}),
        json!({"kind": "snowflake", "server": SF_HOST}),
        json!({"kind": "postgresql", "server": "h", "database": "d", "warehouse": "W"}),
    ] {
        assert!(s.execute("source.navigate", &p).is_err(), "{p}");
    }
    assert_eq!(server.requests().len(), before);
}

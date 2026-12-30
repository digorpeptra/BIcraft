//! DirectQuery tables read from their sources (`view.set_direct_query`, `preview_dq.rs`) over a
//! fake Snowflake account (`testsupport/fake_snowflake.rs`, synthetic rows): a visual evaluates
//! from the source with the columns it needs selected, its filters fold into the statement where
//! that cannot change the answer, the row cap refuses, a connector not allowed keeps "not
//! evaluated: DirectQuery" without any request, and a refresh reads the source again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::Session;
use crate::refresh::SnowflakeTokenSource;
use crate::tempdir::TempDir;

use crate::refresh::snowflake_tests::fake_snowflake::{Account, FakeServer, FakeTable};

const HOST: &str = "dq-acct.snowflakecomputing.com";
const TOKEN: &str = "dq-snowflake-pat-0000";

/// The statement the visuals' whole-table reads send (the model's columns: EXTRA is left out).
const SELECT: &str = "SELECT \"ID\", \"QTY\", \"REGION\", \"AMOUNT\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\"";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// ORDERS: four rows; `QTY >= 3` keeps rows 1 and 3 (scripted: the fake answers a WHERE clause
/// from its script).
fn account() -> Account {
    let mut tables = HashMap::new();
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("QTY", "fixed", Some(18), Some(0)),
                ("REGION", "text", None, None),
                ("AMOUNT", "fixed", Some(12), Some(2)),
                ("EXTRA", "text", None, None),
            ],
            vec![
                vec![json!("1"), json!("1"), json!("North"), json!("10.00"), json!("x")],
                vec![json!("2"), json!("5"), json!("North"), json!("20.00"), json!("x")],
                vec![json!("3"), json!("2"), json!("South"), json!("30.00"), json!("x")],
                vec![json!("4"), json!("7"), json!("South"), json!("40.00"), json!("x")],
            ],
        ),
    );
    let mut filtered = HashMap::new();
    filtered.insert("\"QTY\" >= ?|3".to_string(), vec![1, 3]);
    Account {
        token: TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        filtered,
        ..Account::default()
    }
}

const QUERY: &str = "let\n    Source = Snowflake.Databases(\"dq-acct.snowflakecomputing.com\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
     SALES_Database = Source{[Name = \"SALES\", Kind = \"Database\"]}[Data],\n    \
     PUBLIC_Schema = SALES_Database{[Name = \"PUBLIC\", Kind = \"Schema\"]}[Data],\n    \
     ORDERS_Table = PUBLIC_Schema{[Name = \"ORDERS\", Kind = \"Table\"]}[Data]\nin\n    ORDERS_Table";

/// A PBIP project with the DirectQuery table Orders, a measure that removes filters, and a page
/// with two tables: amounts by region, and the same under the visual filter QTY >= 3.
fn project(dir: &TempDir, server: &FakeServer) -> (Session, String, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Dq"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Orders", "partition": {"source_type": "m", "expression": QUERY}}),
    );
    for (name, ty) in [
        ("ID", "int64"),
        ("QTY", "int64"),
        ("REGION", "string"),
        ("AMOUNT", "double"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Orders", "name": name, "data_type": ty, "source_column": name}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Orders", "name": "Share", "expression":
               "DIVIDE(SUM(Orders[AMOUNT]), CALCULATE(SUM(Orders[AMOUNT]), ALL(Orders)))"}),
    );
    run(
        &mut s,
        "table.set_storage_mode",
        json!({"table": "Orders", "mode": "directQuery"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut add = |fields: Value| {
        run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let all = add(
        json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "Sum(Orders[AMOUNT])"}]),
    );
    let big = add(
        json!([{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "Sum(Orders[AMOUNT])"}]),
    );
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": big, "field": "Orders[QTY]", "op": ">=", "value": 3}),
    );
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Dq"}));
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
    s.snowflake_token_source = Some(SnowflakeTokenSource(Arc::new(|| {
        bicraft_snowflake::Token::new(TOKEN).ok_or_else(|| "no token".to_string())
    })));
    // these tests are about the row path: the grouped one is `direct_query_agg_tests.rs`'s
    s.direct_query.rows_only = true;
    (s, all, big)
}

/// The rows of a source are held as those of a load: their codes compressed, their many values typed.
#[test]
fn the_rows_of_a_source_are_held_as_a_load_holds_them() {
    use crate::preview::held_tests::{column, held};
    let dir = TempDir::new("engine-dq-held");
    let mut account = account();
    let orders = account.tables.get_mut("SALES.PUBLIC.ORDERS").unwrap();
    orders.rows = (1..=200)
        .map(|i| {
            let (name, amount) = (format!("Region {}", i % 40), format!("{i}.25"));
            vec![
                json!(i.to_string()),
                json!("1"),
                json!(name),
                json!(amount),
                json!("x"),
            ]
        })
        .collect();
    let server = FakeServer::start(account);
    let (mut s, _, _) = project(&dir, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    for (name, values) in [
        ("ID", "numbers"),
        ("QTY", "one by one"),
        ("REGION", "texts"),
        ("AMOUNT", "numbers"),
    ] {
        let c = column(&s, "Orders", name);
        assert_eq!(c.rows(), 200);
        let (packed, kind, _) = held(&c);
        assert_eq!((packed, kind), (true, values), "[{name}]");
    }
}

/// The data of visual `visual` once a snapshot evaluated it.
fn data(s: &Session, visual: &str) -> Value {
    for _ in 0..50 {
        let snap = s.snapshot();
        for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
            for v in p["visuals"].as_array().cloned().unwrap_or_default() {
                if v["name"] == visual && !v["data"].is_null() {
                    return v["data"].clone();
                }
            }
        }
    }
    panic!("visual {visual} was not evaluated")
}

/// Region → amount, from a two-column table's rows.
fn amounts(d: &Value) -> Vec<(String, f64)> {
    assert_eq!(d["status"], "ok", "{d}");
    let mut out: Vec<(String, f64)> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r[0].as_str().unwrap().to_string(), r[1].as_f64().unwrap()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn a_direct_query_table_is_read_from_its_source_with_its_filters_folded() {
    let dir = TempDir::new("engine-dq-visual");
    let server = FakeServer::start(account());
    let (mut s, all, big) = project(&dir, &server);

    // Not allowed: as before, and nothing reaches the source.
    let d = data(&s, &all);
    assert_eq!(d["status"], "unavailable", "{d}");
    let reason = d["reason"].as_str().unwrap();
    assert!(reason.contains("not evaluated: DirectQuery"), "{reason}");
    assert!(reason.contains("view.set_direct_query"), "{reason}");
    let e = s
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Orders))"}),
        )
        .unwrap_err();
    assert!(e.contains("not evaluated: DirectQuery"), "{e}");
    assert!(server.requests().is_empty(), "{:?}", server.statements());

    let r = run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    assert_eq!(r["tables"][0]["table"], "Orders", "{r}");
    assert_eq!(r["tables"][0]["queried"], true, "{r}");

    // The whole table, the columns the visual needs only (G141).
    let d = data(&s, &all);
    assert_eq!(
        amounts(&d),
        [("North".to_string(), 30.0), ("South".to_string(), 70.0)],
        "{d}"
    );
    assert_eq!(d["direct_query"]["live"], true, "{d}");
    assert_eq!(d["direct_query"]["tables"][0]["table"], "Orders", "{d}");
    assert!(
        server
            .statements()
            .iter()
            .any(|q| q == "SELECT \"REGION\", \"AMOUNT\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\""),
        "{:?}",
        server.statements()
    );

    // The visual filter goes to the source; the answer is the one over every row.
    let d = data(&s, &big);
    assert_eq!(
        amounts(&d),
        [("North".to_string(), 20.0), ("South".to_string(), 40.0)],
        "{d}"
    );
    let filtered =
        "SELECT \"QTY\", \"REGION\", \"AMOUNT\" FROM \"SALES\".\"PUBLIC\".\"ORDERS\" WHERE \"QTY\" >= ?"
            .to_string();
    assert!(
        server.statements().contains(&filtered),
        "{:?}",
        server.statements()
    );
    assert_eq!(
        d["direct_query"]["tables"][0]["filters_sent"][0], "[#\"QTY\"] >= 3",
        "{d}"
    );
    // a model edit evaluates the visual again from the rows kept (once waited on its own lock)
    run(
        &mut s,
        "measure.add",
        json!({"table": "Orders", "name": "Count", "expression": "COUNTROWS(Orders)"}),
    );
    assert_eq!(amounts(&data(&s, &big)).len(), 2);
    assert_eq!(
        server.statements().iter().filter(|q| **q == filtered).count(),
        1,
        "{:?}",
        server.statements()
    );

    // DAX queries read it too, and say so.
    let v = run(
        &mut s,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Orders), \"t\", SUM(Orders[AMOUNT]))"}),
    );
    assert_eq!(v["direct_query"]["live"], true, "{v}");
    let text = v["results"].to_string();
    assert!(text.contains('4') && text.contains("100"), "{text}");
}

#[test]
fn a_measure_that_removes_filters_reads_the_whole_table() {
    let dir = TempDir::new("engine-dq-share");
    let server = FakeServer::start(account());
    let (mut s, _, big) = project(&dir, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let share = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Orders[REGION]"}, {"role": "Values", "field": "[Share]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": share, "field": "Orders[QTY]", "op": ">=", "value": 3}),
    );
    run(&mut s, "visual.remove", json!({"page": "Main", "visual": big}));
    let d = data(&s, &share);
    let got = amounts(&d);
    // shares of the whole table's 100, the filter QTY >= 3 applied here
    assert_eq!(
        got,
        [("North".to_string(), 0.2), ("South".to_string(), 0.4)],
        "{d}"
    );
    assert!(
        server.statements().iter().all(|q| !q.contains("WHERE")),
        "{:?}",
        server.statements()
    );
}

#[test]
fn more_rows_than_the_cap_are_refused() {
    let dir = TempDir::new("engine-dq-cap");
    let server = FakeServer::start(account());
    let (mut s, all, _) = project(&dir, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"], "max_rows": 3}),
    );
    let d = data(&s, &all);
    assert_eq!(d["status"], "error", "{d}");
    assert!(
        d["reason"]
            .as_str()
            .unwrap()
            .contains("too many rows for DirectQuery evaluation"),
        "{d}"
    );
    let e = s
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Orders))"}),
        )
        .unwrap_err();
    assert!(e.contains("too many rows for DirectQuery evaluation"), "{e}");
    // with the cap raised, the same table reads
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"], "max_rows": 4}),
    );
    assert_eq!(amounts(&data(&s, &all)).len(), 2);
}

#[test]
fn refresh_reads_the_source_again() {
    let dir = TempDir::new("engine-dq-refresh");
    let server = FakeServer::start(account());
    let (mut s, _, _) = project(&dir, &server);
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let count = |server: &FakeServer| server.statements().iter().filter(|q| *q == SELECT).count();
    let q = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(Orders))"});
    run(&mut s, "dax.evaluate", q.clone());
    assert_eq!(count(&server), 1);
    // kept for the session
    run(&mut s, "dax.evaluate", q.clone());
    assert_eq!(count(&server), 1);
    let r = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["snowflake"]}),
    );
    assert_eq!(r["skipped"][0]["table"], "Orders", "{r}");
    run(&mut s, "dax.evaluate", q.clone());
    assert_eq!(count(&server), 2, "{:?}", server.statements());
    // turning the connector off stops reading the source
    run(&mut s, "view.set_direct_query", json!({"allow_connectors": []}));
    let e = s.execute("dax.evaluate", &q).unwrap_err();
    assert!(e.contains("not evaluated: DirectQuery"), "{e}");
    assert_eq!(count(&server), 2);
}

/// The checks of the Problems pane run after each edit: they read the rows the session holds, never a
/// DirectQuery table's from its source.
#[test]
fn the_checks_of_a_model_ask_the_source_nothing() {
    let dir = TempDir::new("engine-dq-checks");
    let server = FakeServer::start(account());
    let (mut s, _, _) = project(&dir, &server);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Orders", "name": "In the west",
               "expression": "CALCULATE(COUNTROWS(Orders), Orders[REGION] = \"West\")"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Region", "csv": "Region\nNorth\nSouth\n"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Orders[REGION]", "to": "Region[Region]"}),
    );
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": ["snowflake"]}),
    );
    let before = server.statements();
    let found = run(&mut s, "model.analyze", json!({}));
    assert_eq!(server.statements(), before, "{found}");
}

#[test]
fn hostile_settings_are_errors() {
    let mut s = Session::new();
    for p in [
        json!({}),
        json!({"allow_connectors": "nope"}),
        json!({"allow_connectors": [1]}),
        json!({"allow_connectors": ["snowflake"], "max_rows": 0}),
        json!({"allow_connectors": ["snowflake"], "max_rows": -1}),
        json!({"allow_connectors": ["snowflake"], "max_rows": 1e12}),
        json!({"allow_connectors": [], "other": 1}),
    ] {
        assert!(s.execute("view.set_direct_query", &p).is_err(), "{p}");
    }
    assert!(s.direct_query.allow.is_empty());
}
